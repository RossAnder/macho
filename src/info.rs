//! System information, read straight from `/proc`, `/sys` and the environment.
//!
//! Nothing here spawns a process: every field is a handful of syscalls at most.
//! Each probe is independent and fails soft, so a missing source just drops a line.
//!
//! Text stays as the bytes it arrived in. Nothing a fetch does with it needs UTF-8,
//! and checking it would cost more than reading it.

use core::ffi::CStr;

use crate::arena::Arena;
use crate::num::{self, Decimal};
use crate::sys;

pub const ARCH: &str = if cfg!(target_arch = "x86_64") { "x86_64" } else { "aarch64" };

/// What a fetch shows. The text lives for the rest of the process: it is the
/// environment's own, or sits in the arena.
pub struct System {
    pub user: &'static [u8],
    pub host: &'static [u8],
    /// The distribution's name, without the architecture.
    pub os: Option<&'static [u8]>,
    /// os-release's `ID`, and its `ID_LIKE` list, most specific first.
    pub os_id: &'static [u8],
    pub os_id_like: &'static [u8],
    pub kernel: Option<&'static [u8]>,
    pub uptime_secs: Option<u64>,
    /// Each package manager with its count, which is 0 where there is nothing to show.
    pub packages: [(&'static str, usize); 6],
    pub shell: Option<&'static [u8]>,
    pub desktop: Option<Desktop>,
    pub terminal: Option<&'static [u8]>,
    pub cpu: Option<Cpu>,
    pub memory: Option<Memory>,
}

pub struct Desktop {
    pub name: &'static [u8],
    /// `wayland` or `x11`.
    pub session: Option<&'static str>,
}

pub struct Cpu {
    pub name: &'static [u8],
    pub threads: Option<usize>,
}

pub struct Memory {
    pub used_kib: u64,
    pub total_kib: u64,
}

impl System {
    pub fn gather(arena: &mut Arena) -> Self {
        let os = os_release(arena);
        let (shell, terminal) = shell_and_terminal(arena);
        let uts = sys::uname(arena);
        Self {
            user: user(arena),
            host: host(arena, uts.as_ref().map(sys::Uname::nodename)),
            os: os.name,
            os_id: os.id,
            os_id_like: os.id_like,
            kernel: uts.as_ref().map(sys::Uname::release).filter(|k| !k.is_empty()),
            uptime_secs: sys::uptime_secs(),
            packages: packages(arena),
            shell,
            desktop: desktop(),
            terminal,
            cpu: cpu(arena),
            memory: memory(arena),
        }
    }
}

/// An environment variable that is set to something.
fn var(key: &str) -> Option<&'static [u8]> {
    sys::var(key).filter(|v| !v.is_empty())
}

fn user(arena: &mut Arena) -> &'static [u8] {
    var("USER").or_else(|| var("LOGNAME")).or_else(|| user_from_passwd(arena)).unwrap_or(b"user")
}

fn user_from_passwd(arena: &mut Arena) -> Option<&'static [u8]> {
    let uid = Decimal::new(sys::getuid().into());
    let mut fields = |line: &[u8]| line.split(|&b| b == b':').nth(2) == Some(uid.as_bytes());
    sys::find_line(arena, c"/etc/passwd", &mut fields)?.split(|&b| b == b':').next()
}

fn host(arena: &mut Arena, node: Option<&'static [u8]>) -> &'static [u8] {
    node.filter(|n| !n.is_empty() && *n != b"(none)")
        .or_else(|| {
            let name = sys::read_start(arena, c"/etc/hostname", 256)?.trim_ascii();
            (!name.is_empty()).then_some(name)
        })
        .or_else(|| var("HOSTNAME"))
        .unwrap_or(b"localhost")
}

#[derive(Default)]
struct OsRelease<'a> {
    name: Option<&'a [u8]>,
    id: &'a [u8],
    id_like: &'a [u8],
}

fn os_release(arena: &mut Arena) -> OsRelease<'static> {
    const MAX: usize = 8192;
    [c"/etc/os-release", c"/usr/lib/os-release"]
        .into_iter()
        .find_map(|path| sys::read_start(arena, path, MAX).filter(|text| text.len() < MAX))
        .map(|text| parse_os_release(text))
        .unwrap_or_default()
}

fn parse_os_release(text: &[u8]) -> OsRelease<'_> {
    let (mut pretty, mut name, mut id, mut like) = (None, None, None, None);
    let mut rest = text;
    while !rest.is_empty() {
        let end = sys::find_byte(rest, b'\n').unwrap_or(rest.len());
        let line = &rest[..end];
        rest = rest.get(end + 1..).unwrap_or_default();
        // The file is a list of shell assignments, so nothing surrounds the `=`.
        let (key, field): (&[u8], _) = match line {
            [b'P', ..] => (b"PRETTY_NAME=", &mut pretty),
            [b'N', ..] => (b"NAME=", &mut name),
            [b'I', b'D', b'=', ..] => (b"ID=", &mut id),
            [b'I', ..] => (b"ID_LIKE=", &mut like),
            _ => continue,
        };
        let Some(mut value) = line.strip_prefix(key).map(<[u8]>::trim_ascii_end) else { continue };
        while let [b'"' | b'\'', inner @ ..] | [inner @ .., b'"' | b'\''] = value {
            value = inner;
        }
        *field = Some(value);
    }
    OsRelease {
        name: pretty.filter(|n| !n.is_empty()).or(name),
        id: id.unwrap_or_default(),
        id_like: like.unwrap_or_default(),
    }
}

fn packages(arena: &mut Arena) -> [(&'static str, usize); 6] {
    let home = sys::var("HOME").unwrap_or_default();
    [
        ("pacman", count_dirs(arena, c"/var/lib/pacman/local")),
        // A status line ends this way for every package that is installed, whether it is
        // wanted, held or on its way out.
        ("dpkg", sys::count_in_file(arena, c"/var/lib/dpkg/status", b" ok installed\n", 1)),
        // Each package's record has one `P:` line, after its checksum.
        ("apk", sys::count_in_file(arena, c"/lib/apk/db/installed", b"\nP:", 0)),
        ("xbps", xbps(arena)),
        ("flatpak", {
            let user = sys::path(arena, &[home, b"/.local/share/flatpak/app"]);
            count_dirs(arena, c"/var/lib/flatpak/app") + user.map_or(0, |path| count_dirs(arena, path))
        }),
        // Each element of a `nix profile` manifest lists its store paths.
        ("nix", {
            let manifest = sys::path(arena, &[home, b"/.nix-profile/manifest.json"]);
            manifest.map_or(0, |path| sys::count_in_file(arena, path, b"\"storePaths\"", 6))
        }),
    ]
}

fn count_dirs(arena: &mut Arena, path: &CStr) -> usize {
    let Some(st) = sys::stat(path).filter(|st| st.is_dir) else { return 0 };
    // A directory's link count is 2 + its subdirectories on most filesystems, which
    // saves listing it. btrfs always reports 1, so fall back to counting entries.
    if let Some(subdirs) = st.nlink.checked_sub(2) {
        return subdirs as usize;
    }
    let mut count = 0;
    sys::for_each_entry(arena, path, &mut |name, kind| {
        count += usize::from(kind == sys::DT_DIR && name != b"." && name != b"..");
    });
    count
}

fn xbps(arena: &mut Arena) -> usize {
    // Such as `pkgdb-0.38.plist`; a longer name than fits is no database of xbps's.
    let (mut name, mut len) = ([0; 32], 0);
    sys::for_each_entry(arena, c"/var/db/xbps", &mut |entry, _| {
        if len == 0
            && entry.starts_with(b"pkgdb-")
            && entry.ends_with(b".plist")
            && let Some(room) = name.get_mut(..entry.len())
        {
            room.copy_from_slice(entry);
            len = entry.len();
        }
    });
    if len == 0 {
        return 0;
    }
    let pkgdb = sys::path(arena, &[b"/var/db/xbps/", &name[..len]]);
    pkgdb.map_or(0, |path| sys::count_in_file(arena, path, b"<string>installed</string>", 7))
}

const SHELLS: &[&[u8]] = &[
    b"bash", b"zsh", b"fish", b"sh", b"dash", b"ksh", b"mksh", b"oksh", b"tcsh", b"csh", b"nu", b"elvish",
    b"xonsh", b"ion", b"yash", b"pwsh", b"murex", b"oil", b"osh",
];

/// Processes that sit between a shell and its terminal without being either.
const PASSTHROUGH: &[&[u8]] = &[b"sudo", b"doas", b"su", b"run0", b"login", b"script", b"env", b"nohup"];

struct Proc {
    name: &'static [u8],
    ppid: u32,
}

fn proc_info(arena: &mut Arena, pid: u32) -> Option<Proc> {
    let pid = Decimal::new(pid.into());
    let path = sys::path(arena, &[b"/proc/", pid.as_bytes(), b"/stat"])?;
    // Enough for the fields up to the parent's pid: the ones before it are a pid and a
    // name of at most 64 bytes.
    let stat: &[u8] = sys::read_start(arena, path, 128)?;
    // `comm` is parenthesised and may itself contain spaces or parens.
    let open = sys::find_byte(stat, b'(')?;
    let close = stat.iter().rposition(|&b| b == b')')?;
    // Then the state and the parent's pid, which the space after it shows to be whole.
    let mut fields = stat[close + 1..].split(|&b| b == b' ').filter(|f| !f.is_empty());
    let ppid = fields.nth(1).filter(|_| fields.next().is_some())?;
    Some(Proc { name: normalise_comm(stat.get(open + 1..close)?), ppid: num::parse(ppid)?.try_into().ok()? })
}

fn proc_name(arena: &mut Arena, pid: u32) -> Option<&'static [u8]> {
    let pid = Decimal::new(pid.into());
    let path = sys::path(arena, &[b"/proc/", pid.as_bytes(), b"/comm"])?;
    let comm: &[u8] = sys::read_start(arena, path, 128)?;
    Some(normalise_comm(comm.strip_suffix(b"\n").unwrap_or(comm)))
}

/// Starts of names that go by another: the kernel keeps 15 bytes of a name, so the longer
/// ones arrive cut short.
const ALIASES: [(&[u8], &[u8]); 6] = [
    (b"gnome-terminal-", b"gnome-terminal"), // -server
    (b"wezterm-", b"wezterm"),               // -gui, -mux-server
    (b"footclient", b"foot"),
    (b"ptyxis-agent", b"ptyxis"),
    (b"urxvtd", b"urxvt"),
    (b"sshd", b"ssh"), // and sshd-session
];

fn normalise_comm(comm: &[u8]) -> &[u8] {
    let mut name = comm;
    while let [b'.', rest @ ..] = name {
        name = rest;
    }
    let name = name.strip_suffix(b"-wrapped").unwrap_or(name);
    let name = name.split(|&b| b == b':').next().unwrap_or(name); // "tmux: server"
    ALIASES.iter().find(|(start, _)| name.starts_with(start)).map_or(name, |&(_, known_as)| known_as)
}

/// Walks up the process tree: the first shell ancestor is the shell, and the first
/// real process above it is the terminal. Anything below the shell (e.g. `cargo run`)
/// is ignored.
fn shell_and_terminal(arena: &mut Arena) -> (Option<&'static [u8]>, Option<&'static [u8]>) {
    let is_init = |name: &[u8]| matches!(name, b"systemd" | b"init");
    let mut shell = None;
    let mut terminal = None;
    let mut pid = sys::getppid();

    for _ in 0..16 {
        if pid <= 1 {
            break;
        }
        // Above the shell the walk usually ends at the next process, which needs only its
        // name: `comm` is cheaper for the kernel to produce than `stat`.
        if shell.is_some() {
            let Some(name) = proc_name(arena, pid) else { break };
            if !SHELLS.contains(&name) && !PASSTHROUGH.contains(&name) {
                if !is_init(name) {
                    terminal = Some(name);
                }
                break;
            }
        }
        let Some(proc) = proc_info(arena, pid) else { break };
        if SHELLS.contains(&proc.name) {
            shell.get_or_insert(proc.name);
        } else if shell.is_some() && !PASSTHROUGH.contains(&proc.name) {
            if !is_init(proc.name) {
                terminal = Some(proc.name);
            }
            break;
        }
        pid = proc.ppid;
    }

    let shell = shell.or_else(|| var("SHELL").map(basename));
    let terminal = terminal.or_else(|| var("TERM_PROGRAM")).or_else(|| var("TERM"));
    (shell, terminal)
}

fn basename(path: &[u8]) -> &[u8] {
    path.rsplit(|&b| b == b'/').next().unwrap_or(path)
}

fn desktop() -> Option<Desktop> {
    let name = var("XDG_CURRENT_DESKTOP")
        .or_else(|| var("XDG_SESSION_DESKTOP"))
        .or_else(|| var("DESKTOP_SESSION"))
        .map(|value| {
            // XDG_CURRENT_DESKTOP may list several ("GNOME:ubuntu"); DESKTOP_SESSION may be a path.
            let first = value.split(|&b| b == b':').next().unwrap_or(value);
            match basename(first) {
                b"KDE" | b"plasma" => &b"KDE Plasma"[..],
                name => name,
            }
        })
        .or_else(|| {
            [
                ("HYPRLAND_INSTANCE_SIGNATURE", "Hyprland"),
                ("NIRI_SOCKET", "niri"),
                ("SWAYSOCK", "sway"),
                ("I3SOCK", "i3"),
            ]
            .into_iter()
            .find(|(key, _)| sys::var(key).is_some())
            .map(|(_, name)| name.as_bytes())
        })?;
    let session = match var("XDG_SESSION_TYPE") {
        Some(b"wayland") => Some("wayland"),
        Some(b"x11") => Some("x11"),
        _ => None,
    };
    Some(Desktop { name, session })
}

fn cpu(arena: &mut Arena) -> Option<Cpu> {
    let name = match cpu_brand(arena) {
        Some(brand) => clean_cpu_name(brand),
        None => cpu_from_proc(arena)?,
    };
    Some(Cpu { name, threads: online_cpus(arena) })
}

/// The brand string straight from the processor: no syscalls at all.
#[cfg(target_arch = "x86_64")]
fn cpu_brand(arena: &mut Arena) -> Option<&'static mut [u8]> {
    use core::arch::x86_64::__cpuid;

    if __cpuid(0x8000_0000).eax < 0x8000_0004 {
        return None;
    }
    let brand = arena.take(48)?;
    for (leaf, text) in (0x8000_0002..).zip(brand.as_chunks_mut::<16>().0) {
        let r = __cpuid(leaf);
        for (reg, text) in [r.eax, r.ebx, r.ecx, r.edx].iter().zip(text.as_chunks_mut().0) {
            *text = reg.to_le_bytes();
        }
    }
    // The string is padded with NULs, and some start with spaces.
    let len = sys::find_byte(brand, 0).unwrap_or(brand.len());
    let brand = &mut brand[..len];
    (!brand.trim_ascii().is_empty()).then_some(brand)
}

#[cfg(not(target_arch = "x86_64"))]
fn cpu_brand(_: &mut Arena) -> Option<&'static mut [u8]> {
    None
}

fn cpu_from_proc(arena: &mut Arena) -> Option<&'static [u8]> {
    // A model sits in the first processor's block, so one read is enough and spares
    // the kernel from formatting every core.
    let text = sys::read_start(arena, c"/proc/cpuinfo", 4096)?;
    let cores = if cfg!(target_arch = "aarch64") { arm_cores(arena, text) } else { None };
    let model = text.split_mut(|&b| b == b'\n').find_map(|line| {
        let colon = sys::find_byte(line, b':')?;
        matches!(line[..colon].trim_ascii(), b"model name" | b"Hardware" | b"Model")
            .then(|| &mut line[colon + 1..])
    });
    model.map(clean_cpu_name).or(cores)
}

/// Names each kind of core in an Arm `/proc/cpuinfo`, such as `Cortex-A55 + Cortex-A76`.
/// The kernel gives no model there, only the codes of every core's designer and part.
fn arm_cores(arena: &mut Arena, cpuinfo: &[u8]) -> Option<&'static [u8]> {
    let names = arena.scratch(128);
    let (mut designer, mut len) = (&b""[..], 0);
    for line in cpuinfo.split(|&b| b == b'\n') {
        let Some(colon) = sys::find_byte(line, b':') else { continue };
        let value = line[colon + 1..].trim_ascii();
        match line[..colon].trim_ascii() {
            b"CPU implementer" => designer = value,
            b"CPU part" => {
                let Some(name) = arm_core(designer, value).map(str::as_bytes) else { continue };
                if names[..len].split(|&b| b == b'+').any(|known| known.trim_ascii() == name) {
                    continue;
                }
                let plus: &[u8] = if len == 0 { b"" } else { b" + " };
                let end = len + plus.len() + name.len();
                let Some(room) = names.get_mut(len..end) else { break };
                room[..plus.len()].copy_from_slice(plus);
                room[plus.len()..].copy_from_slice(name);
                len = end;
            }
            _ => {}
        }
    }
    if len == 0 { None } else { arena.take(len).map(|names| &*names) }
}

/// The 64-bit cores Linux is likely to meet, by the codes util-linux's `lscpu-arm.c` lists.
/// Apple's go by their chip, which has two kinds of its own.
fn arm_core(designer: &[u8], part: &[u8]) -> Option<&'static str> {
    Some(match (designer, part) {
        (b"0x41", b"0xd02") => "Cortex-A34",
        (b"0x41", b"0xd04") => "Cortex-A35",
        (b"0x41", b"0xd03") => "Cortex-A53",
        (b"0x41", b"0xd05") => "Cortex-A55",
        (b"0x41", b"0xd07") => "Cortex-A57",
        (b"0x41", b"0xd06") => "Cortex-A65",
        (b"0x41", b"0xd08") => "Cortex-A72",
        (b"0x41", b"0xd09") => "Cortex-A73",
        (b"0x41", b"0xd0a") => "Cortex-A75",
        (b"0x41", b"0xd0b") => "Cortex-A76",
        (b"0x41", b"0xd0e") => "Cortex-A76AE",
        (b"0x41", b"0xd0d") => "Cortex-A77",
        (b"0x41", b"0xd41") => "Cortex-A78",
        (b"0x41", b"0xd42") => "Cortex-A78AE",
        (b"0x41", b"0xd4b") => "Cortex-A78C",
        (b"0x41", b"0xd8f") => "Cortex-A320",
        (b"0x41", b"0xd46") => "Cortex-A510",
        (b"0x41", b"0xd80") => "Cortex-A520",
        (b"0x41", b"0xd47") => "Cortex-A710",
        (b"0x41", b"0xd4d") => "Cortex-A715",
        (b"0x41", b"0xd81") => "Cortex-A720",
        (b"0x41", b"0xd87") => "Cortex-A725",
        (b"0x41", b"0xd44") => "Cortex-X1",
        (b"0x41", b"0xd4c") => "Cortex-X1C",
        (b"0x41", b"0xd48") => "Cortex-X2",
        (b"0x41", b"0xd4e") => "Cortex-X3",
        (b"0x41", b"0xd82") => "Cortex-X4",
        (b"0x41", b"0xd85") => "Cortex-X925",
        (b"0x41", b"0xd4a") => "Neoverse E1",
        (b"0x41", b"0xd0c") => "Neoverse N1",
        (b"0x41", b"0xd49") => "Neoverse N2",
        (b"0x41", b"0xd8e") => "Neoverse N3",
        (b"0x41", b"0xd40") => "Neoverse V1",
        (b"0x41", b"0xd4f") => "Neoverse V2",
        (b"0x41", b"0xd84") => "Neoverse V3",
        (b"0x51", b"0x001" | b"0x002") => "Qualcomm Oryon",
        (b"0x61", b"0x022" | b"0x023") => "Apple M1",
        (b"0x61", b"0x024" | b"0x025") => "Apple M1 Pro",
        (b"0x61", b"0x028" | b"0x029") => "Apple M1 Max",
        (b"0x61", b"0x032" | b"0x033") => "Apple M2",
        (b"0x61", b"0x034" | b"0x035") => "Apple M2 Pro",
        (b"0x61", b"0x038" | b"0x039") => "Apple M2 Max",
        (b"0x6d", b"0xd49") => "Azure Cobalt 100",
        (b"0xc0", b"0xac3" | b"0xac4") => "AmpereOne",
        _ => return None,
    })
}

/// Counts CPUs from a kernel range list such as `0-7,16-23`.
fn online_cpus(arena: &mut Arena) -> Option<usize> {
    let list: &[u8] = sys::read_start(arena, c"/sys/devices/system/cpu/online", 256)?;
    // The list ends with a newline, unless the buffer cut it short.
    count_cpus(list.strip_suffix(b"\n")?)
}

fn count_cpus(list: &[u8]) -> Option<usize> {
    list.split(|&b| b == b',').try_fold(0, |total, range| {
        let (lo, hi) = match sys::find_byte(range, b'-') {
            Some(dash) => (&range[..dash], &range[dash + 1..]),
            None => (range, range),
        };
        let cpus = num::parse(hi)?.checked_sub(num::parse(lo)?)?;
        Some(total + usize::try_from(cpus).ok()? + 1)
    })
}

/// Strips a brand string down to the model, in place, and returns what is left.
fn clean_cpu_name(name: &mut [u8]) -> &[u8] {
    let mut end = name.len();
    for noise in [&b"(R)"[..], b"(r)", b"(TM)", b"(tm)", b" CPU", b" Processor"] {
        end = remove_all(&mut name[..end], noise);
    }
    // Drop marketing tails: "@ 3.60GHz", "with Radeon Graphics".
    for tail in [&b" @"[..], b" with "] {
        end = find(&name[..end], tail).unwrap_or(end);
    }
    // Close the words up to one space apart, leaving out the core count ("16-Core").
    let (mut len, mut at) = (0, 0);
    while at < end {
        let word = name[at..end].iter().position(u8::is_ascii_whitespace).unwrap_or(end - at);
        if word > 0 && !name[at..at + word].ends_with(b"-Core") {
            if len > 0 {
                name[len] = b' ';
                len += 1;
            }
            name.copy_within(at..at + word, len);
            len += word;
        }
        at += word + 1;
    }
    &name[..len]
}

/// Where `needle` first occurs in `haystack`. Looking for its first byte skips the set-up
/// of a general substring search, which dominates on strings this short.
fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    let mut from = 0;
    while let Some(i) = sys::find_byte(haystack.get(from..)?, needle[0]) {
        if haystack[from + i..].starts_with(needle) {
            return Some(from + i);
        }
        from += i + 1;
    }
    None
}

/// Removes every `needle` from `s`, in place and in one pass, as `str::replace` would, and
/// returns the length of what is left.
fn remove_all(s: &mut [u8], needle: &[u8]) -> usize {
    let (mut from, mut len) = (0, s.len());
    while let Some(i) = find(&s[from..len], needle) {
        from += i;
        s.copy_within(from + needle.len()..len, from);
        len -= needle.len();
    }
    len
}

fn memory(arena: &mut Arena) -> Option<Memory> {
    // Both fields are in the first three lines, and the lines are 28 bytes long.
    parse_meminfo(sys::read_start(arena, c"/proc/meminfo", 256)?)
}

/// Reads the totals from the start of `/proc/meminfo`. Only whole lines count: the
/// last one may have been cut off mid-number.
fn parse_meminfo(info: &[u8]) -> Option<Memory> {
    let (mut total_kib, mut available) = (None, None);
    let mut rest = info;
    while let Some(end) = sys::find_byte(rest, b'\n') {
        let line = &rest[..end];
        rest = &rest[end + 1..];
        let Some(colon) = sys::find_byte(line, b':') else { continue };
        let field = match &line[..colon] {
            b"MemTotal" => &mut total_kib,
            b"MemAvailable" => &mut available,
            _ => continue,
        };
        let value = line[colon + 1..].trim_ascii_start();
        *field = num::parse(&value[..value.iter().position(|b| !b.is_ascii_digit()).unwrap_or(value.len())]);
        if total_kib.is_some() && available.is_some() {
            break;
        }
    }
    let (total_kib, available) = (total_kib?, available?);
    Some(Memory { used_kib: total_kib.saturating_sub(available), total_kib })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arena() -> Arena {
        Arena::new(vec![0; 64 * 1024].leak())
    }

    fn cleaned(raw: &str) -> String {
        String::from_utf8(clean_cpu_name(&mut raw.as_bytes().to_vec()).to_vec()).unwrap()
    }

    #[test]
    fn cpu_names_lose_marketing_noise() {
        assert_eq!(cleaned("AMD Ryzen 9 7950X 16-Core Processor"), "AMD Ryzen 9 7950X");
        assert_eq!(cleaned("Intel(R) Core(TM) i7-8700K CPU @ 3.70GHz"), "Intel Core i7-8700K");
        assert_eq!(
            cleaned("AMD Ryzen 7 7840U w/ Radeon 780M Graphics"),
            "AMD Ryzen 7 7840U w/ Radeon 780M Graphics"
        );
        assert_eq!(cleaned("AMD Ryzen 5 5600G with Radeon Graphics"), "AMD Ryzen 5 5600G");
        assert_eq!(
            cleaned("  Intel(R) Xeon(R)   Platinum 8375C CPU @ 2.90GHz "),
            "Intel Xeon Platinum 8375C"
        );
        assert_eq!(cleaned(""), "");
    }

    #[test]
    fn cpu_name_cleaning_matches_str_replace() {
        fn reference(raw: &str) -> String {
            let mut name = raw.to_owned();
            for noise in ["(R)", "(r)", "(TM)", "(tm)", " CPU", " Processor"] {
                name = name.replace(noise, "");
            }
            for tail in [" @", " with "] {
                if let Some(i) = name.find(tail) {
                    name.truncate(i);
                }
            }
            name.split_whitespace().filter(|w| !w.ends_with("-Core")).collect::<Vec<_>>().join(" ")
        }
        // Random strings from the characters the patterns are made of, to hit overlaps
        // and matches that removals create.
        let alphabet: Vec<char> = "()RrTMtm CPUProcesr@wih-x".chars().collect();
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        for _ in 0..20_000 {
            let len = (seed >> 59) as usize;
            let s: String = (0..len)
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    alphabet[(seed % alphabet.len() as u64) as usize]
                })
                .collect();
            assert_eq!(cleaned(&s), reference(&s), "{s:?}");
        }
    }

    #[test]
    fn arm_cores_are_named_by_their_codes() {
        let named = |codes: &[(&str, &str)]| {
            let cpuinfo: String = codes
                .iter()
                .enumerate()
                .map(|(cpu, (designer, part))| {
                    format!(
                        "processor\t: {cpu}\nBogoMIPS\t: 50.00\nFeatures\t: fp asimd\nCPU implementer\t: {designer}\n\
                         CPU architecture: 8\nCPU variant\t: 0x3\nCPU part\t: {part}\nCPU revision\t: 1\n\n"
                    )
                })
                .collect();
            arm_cores(&mut arena(), cpuinfo.as_bytes()).map(|names| str::from_utf8(names).unwrap())
        };
        assert_eq!(named(&[("0x41", "0xd0c"); 4]), Some("Neoverse N1"));
        let (little, big) = (("0x41", "0xd05"), ("0x41", "0xd0b"));
        assert_eq!(named(&[little, little, big, big, little]), Some("Cortex-A55 + Cortex-A76"));
        assert_eq!(named(&[("0x61", "0x022"), ("0x61", "0x023")]), Some("Apple M1"));
        // The same part is another core from another designer.
        assert_eq!(named(&[("0x6d", "0xd49")]), Some("Azure Cobalt 100"));
        assert_eq!(named(&[("0x41", "0xfff"), ("0x99", "0xd0c")]), None);
        assert_eq!(named(&[]), None);
    }

    #[test]
    fn cpu_lists_count_every_range() {
        assert_eq!(count_cpus(b"0"), Some(1));
        assert_eq!(count_cpus(b"0-15"), Some(16));
        assert_eq!(count_cpus(b"0-7,16-23,31"), Some(17));
        assert_eq!(count_cpus(b""), None);
        assert_eq!(count_cpus(b"7-0"), None);
    }

    #[test]
    fn comm_names_are_normalised() {
        assert_eq!(normalise_comm(b".kitty-wrapped"), b"kitty");
        assert_eq!(normalise_comm(b"tmux: server"), b"tmux");
        assert_eq!(normalise_comm(b"gnome-terminal-"), b"gnome-terminal");
        assert_eq!(normalise_comm(b"sshd-session"), b"ssh");
        assert_eq!(normalise_comm(b"ptyxis-agent"), b"ptyxis");
        assert_eq!(normalise_comm(b"alacritty"), b"alacritty");
    }

    #[test]
    fn this_process_has_a_name_and_a_parent() {
        let me = proc_info(&mut arena(), std::process::id()).unwrap();
        assert_eq!(me.ppid, std::os::unix::process::parent_id());
        let comm = std::fs::read_to_string("/proc/self/comm").unwrap();
        assert_eq!(me.name, normalise_comm(comm.trim_end().as_bytes()));
        assert_eq!(proc_name(&mut arena(), std::process::id()), Some(me.name));
    }

    #[test]
    fn os_release_fields_are_unquoted() {
        let os = parse_os_release(
            b"NAME=\"Linux Mint\"\nID=linuxmint\n# a comment\n\nID_LIKE=\"ubuntu debian\"\nPRETTY_NAME='Linux Mint 22'\nVERSION_ID=22",
        );
        assert_eq!(os.name, Some(&b"Linux Mint 22"[..]));
        assert_eq!((os.id, os.id_like), (&b"linuxmint"[..], &b"ubuntu debian"[..]));

        let os = parse_os_release(b"PRETTY_NAME=\"\"\nNAME=Void \r\nID=\"void\"\nBUILD_ID=rolling\n");
        assert_eq!(os.name, Some(&b"Void"[..]));
        assert_eq!((os.id, os.id_like), (&b"void"[..], &b""[..]));

        let os = parse_os_release(b"");
        assert_eq!((os.name, os.id), (None, &b""[..]));
    }

    #[test]
    fn memory_comes_from_whole_lines_only() {
        let info = b"MemTotal:       32775192 kB\nMemFree:         1067716 kB\nMemAvailable:   25340484 kB\nBuffers:  ";
        let mem = parse_meminfo(info).unwrap();
        assert_eq!((mem.total_kib, mem.used_kib), (32_775_192, 32_775_192 - 25_340_484));
        // A number that the read cut short is not a number to trust.
        assert!(parse_meminfo(&info[..info.len() - 20]).is_none());
        assert!(parse_meminfo(b"MemTotal:       32775192 kB\n").is_none());
        let live = memory(&mut arena()).unwrap();
        assert!(live.total_kib > 0 && live.used_kib <= live.total_kib);
    }

    #[test]
    fn count_dirs_counts_subdirectories_only() {
        let dir = std::env::temp_dir().join(format!("macho-dirs-{}", std::process::id()));
        let c = |p: std::path::PathBuf| std::ffi::CString::new(p.to_str().unwrap()).unwrap();
        for sub in ["a", "b", "c"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        std::fs::write(dir.join("file"), "").unwrap();
        assert_eq!(count_dirs(&mut arena(), &c(dir.clone())), 3);
        assert_eq!(count_dirs(&mut arena(), &c(dir.join("file"))), 0);
        assert_eq!(count_dirs(&mut arena(), c"/nonexistent/macho"), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn arch_matches_std() {
        assert_eq!(ARCH, std::env::consts::ARCH);
    }
}
