//! Lays the logo and the info column side by side.

use crate::info::{ARCH, Cpu, Desktop, Memory, System};
use crate::logo::{GAP, LOGOS, Logo, MARGIN};
use crate::num::Decimal;
use crate::output::Output;
use crate::term::fg_code;

const RESET: &str = "\x1b[0m";
const DIM: &str = "\x1b[2m";
const GREY: &str = "\x1b[90m";

/// The line under the user and host, as long as it can usefully get.
const RULE: &[u8] = "────────────────────────────────────────────────────────────────".as_bytes();

/// A row of swatches for eight palette colours.
macro_rules! swatches {
    ($($code:literal)*) => {
        concat!($("\x1b[", $code, "m███ ",)* "\x1b[0m")
    };
}

/// The normal colours above their bright counterparts.
const PALETTE: [&str; 2] = [swatches!(30 31 32 33 34 35 36 37), swatches!(90 91 92 93 94 95 96 97)];

/// Every logo as `build.rs` drew it.
struct Drawn {
    /// Text that recurs in the logos: up to 15 bytes, and how many in the last.
    pieces: &'static [[u8; 16]],
    /// In the order of `LOGOS`.
    logos: &'static [DrawnLogo],
}

struct DrawnLogo {
    /// In cells, without the margin.
    width: u8,
    height: u8,
    /// Each row, from its newline and margin on, as indices into `pieces`, and then an
    /// index past their end.
    color: &'static [u8],
    plain: &'static [u8],
}

static DRAWN: Drawn = include!(concat!(env!("OUT_DIR"), "/art.rs"));

fn drawn(logo: &Logo) -> &'static DrawnLogo {
    let at = LOGOS.iter().position(|l| core::ptr::eq(l, logo));
    at.and_then(|at| DRAWN.logos.get(at)).expect("build.rs draws every logo")
}

/// A line of the info column.
#[derive(Clone, Copy)]
enum Line<'a> {
    Title,
    Rule,
    /// A key, padded to the width of the longest and then a space, and its value.
    Field(&'static str, Value<'a>),
    Blank,
    Swatches(&'static str),
}

#[derive(Clone, Copy)]
enum Value<'a> {
    Text(&'a [u8]),
    Os(&'a [u8]),
    Uptime(u64),
    Packages(&'a [(&'static str, usize)]),
    Desktop(&'a Desktop),
    Cpu(&'a Cpu),
    Memory(&'a Memory),
}

/// Pushes the whole fetch: the art and the info column side by side, each centred on the
/// other.
pub fn compose(to: &mut Output, sys: &System, logo: &Logo, color: bool) {
    let art = drawn(logo);

    let fields = [
        ("os       ", sys.os.map(Value::Os)),
        ("kernel   ", sys.kernel.map(Value::Text)),
        ("uptime   ", sys.uptime_secs.map(Value::Uptime)),
        ("packages ", sys.packages.iter().any(|&(_, n)| n > 0).then_some(Value::Packages(&sys.packages))),
        ("shell    ", sys.shell.map(Value::Text)),
        ("wm       ", sys.desktop.as_ref().map(Value::Desktop)),
        ("terminal ", sys.terminal.map(Value::Text)),
        ("cpu      ", sys.cpu.as_ref().map(Value::Cpu)),
        ("memory   ", sys.memory.as_ref().map(Value::Memory)),
    ];
    // The lines are listed before any is written, because their number places the art.
    let mut lines = [Line::Blank; 2 + 9 + 3];
    let mut count = 0;
    let mut add = |line| {
        lines[count] = line;
        count += 1;
    };
    add(Line::Title);
    add(Line::Rule);
    fields.into_iter().for_each(|(key, value)| value.into_iter().for_each(|v| add(Line::Field(key, v))));
    if color {
        add(Line::Blank);
        PALETTE.into_iter().for_each(|row| add(Line::Swatches(row)));
    }
    let lines = &lines[..count];

    let art_height = usize::from(art.height);
    let height = art_height.max(lines.len());
    let art_top = (height - art_height) / 2;
    let info_top = (height - lines.len()) / 2;

    let mut out = Out::new(to, color, fg_code(logo.accent()));
    let mut codes = if color { art.color } else { art.plain }.iter();
    for row in 0..height {
        if (art_top..art_top + art_height).contains(&row) {
            out.art_row(&mut codes);
        } else {
            out.push("\n");
            (0..MARGIN.len() + usize::from(art.width)).for_each(|_| out.push(" "));
        }
        match row.checked_sub(info_top).and_then(|i| lines.get(i)) {
            Some(Line::Blank) | None => {}
            Some(&line) => {
                out.push(GAP);
                write_line(&mut out, line, sys);
            }
        }
    }
    out.push("\n\n");
}

/// An output, and the styling for it. Styling is left out of a plain fetch, so callers
/// never branch on colour.
struct Out<'a, 'b> {
    to: &'a mut Output<'b>,
    color: bool,
    /// The escape sequence for the logo's accent colour, such as `\x1b[34m`.
    accent: [u8; 5],
}

impl<'a, 'b> Out<'a, 'b> {
    fn new(to: &'a mut Output<'b>, color: bool, accent: u8) -> Self {
        Self { to, color, accent: [0x1b, b'[', b'0' + accent / 10, b'0' + accent % 10, b'm'] }
    }

    fn push(&mut self, text: impl AsRef<[u8]>) {
        self.to.push(text.as_ref());
    }

    /// The next row of a logo, whose codes it takes from `codes`.
    fn art_row(&mut self, codes: &mut core::slice::Iter<u8>) {
        while let Some(piece) = codes.next().and_then(|&code| DRAWN.pieces.get(usize::from(code))) {
            self.to.push_piece(piece);
        }
    }

    fn num(&mut self, n: u64) {
        self.push(Decimal::new(n).as_bytes());
    }

    fn style(&mut self, sequence: impl AsRef<[u8]>) {
        if self.color {
            self.push(sequence);
        }
    }

    fn dim(&mut self, text: &str) {
        self.style(DIM);
        self.push(text);
        self.style(RESET);
    }

    /// The start of a bold run in the accent colour: `\x1b[1;34m`.
    fn bold_accent(&mut self) {
        let [.., tens, units, _] = self.accent;
        self.style([0x1b, b'[', b'1', b';', tens, units, b'm']);
    }

    /// A key in the accent colour, and the space after it.
    fn key(&mut self, key: &str) {
        if !self.color {
            return self.push(key);
        }
        let mut label = *b"\x1b[00m        \x1b[0m ";
        label[..5].copy_from_slice(&self.accent);
        label[5..13].copy_from_slice(&key.as_bytes()[..8]);
        self.push(label);
    }
}

fn write_line(out: &mut Out, line: Line, sys: &System) {
    match line {
        Line::Title => {
            out.bold_accent();
            out.push(sys.user);
            out.style(RESET);
            out.dim("@");
            out.bold_accent();
            out.push(sys.host);
            out.style(RESET);
        }
        Line::Rule => {
            out.style(GREY);
            let mut cells = chars(sys.user) + 1 + chars(sys.host);
            while cells > 0 {
                let run = cells.min(RULE.len() / '─'.len_utf8());
                out.push(&RULE[..run * '─'.len_utf8()]);
                cells -= run;
            }
            out.style(RESET);
        }
        Line::Field(key, value) => {
            out.key(key);
            write_value(out, value);
        }
        Line::Blank => {}
        Line::Swatches(row) => out.push(row),
    }
}

/// The number of characters in UTF-8 `text`: every byte but the continuation bytes.
fn chars(text: &[u8]) -> usize {
    text.iter().filter(|&&b| b & 0xc0 != 0x80).count()
}

fn write_value(out: &mut Out, value: Value) {
    match value {
        Value::Text(text) => out.push(text),
        Value::Os(name) => {
            out.push(name);
            out.push(" ");
            out.push(ARCH);
        }
        Value::Uptime(secs) => write_uptime(out, secs),
        Value::Packages(packages) => write_packages(out, packages),
        Value::Desktop(desktop) => {
            out.push(desktop.name);
            if let Some(session) = desktop.session {
                out.push(" (");
                out.push(session);
                out.push(")");
            }
        }
        Value::Cpu(cpu) => {
            out.push(cpu.name);
            if let Some(threads) = cpu.threads {
                out.push(" (");
                out.num(threads as u64);
                out.push(")");
            }
        }
        Value::Memory(mem) => write_memory(out, mem),
    }
}

fn write_packages(out: &mut Out, packages: &[(&str, usize)]) {
    let mut first = true;
    for &(manager, count) in packages.iter().filter(|&&(_, count)| count > 0) {
        if !first {
            out.dim(" · ");
        }
        first = false;
        out.num(count as u64);
        out.push(" ");
        out.dim(manager);
    }
}

fn write_uptime(out: &mut Out, secs: u64) {
    let (days, hours, mins) = (secs / 86_400, secs / 3_600 % 24, secs / 60 % 60);
    if days > 0 {
        out.num(days);
        out.push("d ");
    }
    if days > 0 || hours > 0 {
        out.num(hours);
        out.push("h ");
    }
    out.num(mins);
    out.push("m");
}

fn write_memory(out: &mut Out, mem: &Memory) {
    // Tenths of a GiB, rounded, in integer arithmetic.
    let gib10 = |kib: u64| (kib * 10 + (1 << 19)) >> 20;
    let percent = mem.used_kib * 100 / mem.total_kib.max(1);
    for (i, tenths) in [gib10(mem.used_kib), gib10(mem.total_kib)].into_iter().enumerate() {
        out.push(if i == 0 { "" } else { " / " });
        out.num(tenths / 10);
        out.push(".");
        out.num(tenths % 10);
    }
    out.push(" GiB ");
    // Green, then yellow, then red as memory fills.
    out.style(match percent {
        0..=59 => "\x1b[32m",
        60..=84 => "\x1b[33m",
        _ => "\x1b[31m",
    });
    out.num(percent);
    out.push("%");
    out.style(RESET);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rendered(f: impl FnOnce(&mut Out)) -> String {
        pushed(|to| f(&mut Out::new(to, false, 34)))
    }

    fn composed(sys: &System, logo: &Logo, color: bool) -> String {
        pushed(|to| compose(to, sys, logo, color))
    }

    fn pushed(f: impl FnOnce(&mut Output)) -> String {
        let mut buf = vec![0; 64 * 1024];
        let mut to = Output::new(1, &mut buf);
        f(&mut to);
        String::from_utf8(to.text().to_vec()).unwrap()
    }

    fn system() -> System {
        System {
            user: b"ross",
            host: b"sp\xc3\xafke",
            os: Some(b"Arch Linux"),
            os_id: b"arch",
            os_id_like: b"",
            kernel: Some(b"6.17.1-arch1-1"),
            uptime_secs: Some(90_061),
            packages: [("pacman", 1065), ("dpkg", 0), ("apk", 0), ("xbps", 0), ("flatpak", 12), ("nix", 0)],
            shell: Some(b"fish"),
            desktop: Some(Desktop { name: b"niri", session: Some("wayland") }),
            terminal: None,
            cpu: Some(Cpu { name: b"AMD Ryzen 7 3700X", threads: Some(16) }),
            memory: Some(Memory { used_kib: 8_912_896, total_kib: 32_822_444 }),
        }
    }

    /// `text` as a terminal shows it: without its escape sequences.
    fn visible(text: &str) -> String {
        let mut shown = String::new();
        let mut rest = text;
        while let Some(at) = rest.find('\x1b') {
            shown.push_str(&rest[..at]);
            rest = &rest[at..];
            rest = &rest[rest.find('m').unwrap() + 1..];
        }
        shown + rest
    }

    /// A drawn logo's rows as text, each without its newline.
    fn drawn_rows(logo: &Logo, color: bool) -> Vec<String> {
        let art = drawn(logo);
        let mut codes = if color { art.color } else { art.plain }.iter();
        let rows = (0..art.height)
            .map(|_| rendered(|out| out.art_row(&mut codes)).strip_prefix('\n').unwrap().to_owned())
            .collect();
        assert_eq!(codes.len(), 0, "{} has rows left over", logo.name);
        rows
    }

    #[test]
    fn drawn_logos_match_the_renderer() {
        for logo in LOGOS {
            for color in [true, false] {
                let (rows, live) = (drawn_rows(logo, color), logo.render(color));
                assert_eq!(usize::from(drawn(logo).width), live.width, "{}", logo.name);
                assert_eq!(rows.len(), live.lines.len(), "{}", logo.name);
                for (i, row) in rows.iter().enumerate() {
                    let line = live.lines.line(i).unwrap();
                    assert_eq!(*row, [MARGIN, line].concat(), "{} line {i}", logo.name);
                }
            }
        }
    }

    #[test]
    fn pieces_hold_the_text_they_claim() {
        for piece in DRAWN.pieces {
            let text = &piece[..usize::from(piece[15])];
            assert!(!text.is_empty() && str::from_utf8(text).is_ok(), "{piece:?}");
        }
    }

    #[test]
    fn the_info_column_sits_beside_the_art() {
        let os = "os       Arch Linux ".to_owned() + ARCH;
        let info = [
            "ross@spïke",
            "──────────",
            &os,
            "kernel   6.17.1-arch1-1",
            "uptime   1d 1h 1m",
            "packages 1065 pacman · 12 flatpak",
            "shell    fish",
            "wm       niri (wayland)",
            "cpu      AMD Ryzen 7 3700X (16)",
            "memory   8.5 / 31.3 GiB 27%",
        ]
        .map(|line| line.to_string());
        let swatches = ["".to_owned(), "███ ".repeat(8), "███ ".repeat(8)];

        for logo in LOGOS {
            for color in [false, true] {
                let art = drawn_rows(logo, color);
                let blank = " ".repeat(MARGIN.len() + usize::from(drawn(logo).width));
                let text = composed(&system(), logo, color);
                let rows: Vec<&str> =
                    text.strip_prefix('\n').unwrap().strip_suffix("\n\n").unwrap().split('\n').collect();
                let expected: Vec<&String> = info.iter().chain(swatches.iter().filter(|_| color)).collect();
                assert_eq!(rows.len(), art.len().max(expected.len()), "{}", logo.name);

                // Each row is a row of the art, or as many blanks, and then the gap and
                // its line of the column, if it has one.
                let art_top = (rows.len() - art.len()) / 2;
                let info_top = (rows.len() - expected.len()) / 2;
                for (i, row) in rows.iter().enumerate() {
                    let drawn = i.checked_sub(art_top).and_then(|i| art.get(i)).unwrap_or(&blank);
                    let drawn = visible(drawn);
                    let line =
                        i.checked_sub(info_top).and_then(|i| expected.get(i)).filter(|l| !l.is_empty());
                    let shown = match line {
                        Some(line) => drawn + GAP + line,
                        None => drawn,
                    };
                    assert_eq!(visible(row), shown, "{} row {i}", logo.name);
                }
                assert_eq!(text.contains('\x1b'), color);
            }
        }
    }

    #[test]
    fn missing_fields_drop_their_lines() {
        let bare = System {
            os: None,
            kernel: None,
            uptime_secs: None,
            packages: [("pacman", 0); 6],
            shell: None,
            desktop: None,
            cpu: None,
            memory: None,
            ..system()
        };
        let logo = crate::logo::by_name(b"egg").unwrap();
        let width = MARGIN.len() + usize::from(drawn(logo).width) + GAP.len();
        let text = composed(&bare, logo, false);
        let beside: Vec<String> = text.lines().map(|row| row.chars().skip(width).collect()).collect();
        let shown: Vec<&str> =
            beside.iter().map(|line| line.trim()).filter(|line| !line.is_empty()).collect();
        assert_eq!(shown, ["ross@spïke", "──────────"]);
    }

    #[test]
    fn long_names_get_a_rule_as_long() {
        let sys = System { user: &[b'u'; 70], host: &[b'h'; 70], ..system() };
        let text = composed(&sys, crate::logo::by_name(b"egg").unwrap(), false);
        assert_eq!(text.matches('─').count(), 141);
    }

    #[test]
    fn uptime_drops_leading_zero_units() {
        assert_eq!(rendered(|out| write_uptime(out, 59)), "0m");
        assert_eq!(rendered(|out| write_uptime(out, 3_660)), "1h 1m");
        assert_eq!(rendered(|out| write_uptime(out, 90_061)), "1d 1h 1m");
    }

    #[test]
    fn memory_rounds_to_tenths_of_a_gib() {
        let mem = Memory { used_kib: 8_912_896, total_kib: 32_822_444 };
        assert_eq!(rendered(|out| write_memory(out, &mem)), "8.5 / 31.3 GiB 27%");
    }

    #[test]
    fn packages_join_with_dots() {
        let packages = [("pacman", 1065), ("dpkg", 0), ("flatpak", 12)];
        assert_eq!(rendered(|out| write_packages(out, &packages)), "1065 pacman · 12 flatpak");
    }

    #[test]
    fn colour_wraps_text_without_changing_it() {
        let text = pushed(|to| {
            let mut out = Out::new(to, true, 34);
            write_line(&mut out, Line::Title, &system());
            out.push("|");
            out.key("os       ");
        });
        assert_eq!(
            text,
            "\x1b[1;34mross\x1b[0m\x1b[2m@\x1b[0m\x1b[1;34mspïke\x1b[0m|\x1b[34mos      \x1b[0m "
        );
        assert_eq!(rendered(|out| out.key("os       ")), "os       ");
        assert_eq!(PALETTE[0].matches("███ ").count(), 8);
        assert!(
            PALETTE[1].starts_with("\x1b[90m███ \x1b[91m") && PALETTE[1].ends_with("\x1b[97m███ \x1b[0m")
        );
    }
}
