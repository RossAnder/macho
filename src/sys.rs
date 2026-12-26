//! Linux system calls, made directly: macho links no libc. Wrappers return `None` (or
//! zero) on any error, because every probe that uses them fails soft anyway.

use core::arch::asm;
use core::ffi::CStr;
use core::mem::MaybeUninit;

use crate::arena::Arena;

#[cfg(target_arch = "x86_64")]
mod nr {
    pub const READ: usize = 0;
    pub const WRITE: usize = 1;
    pub const MMAP: usize = 9;
    pub const IOCTL: usize = 16;
    pub const UNAME: usize = 63;
    pub const GETUID: usize = 102;
    pub const GETPPID: usize = 110;
    pub const GETDENTS64: usize = 217;
    pub const CLOCK_GETTIME: usize = 228;
    pub const EXIT_GROUP: usize = 231;
    pub const OPENAT: usize = 257;
    pub const STATX: usize = 332;
}

#[cfg(target_arch = "aarch64")]
mod nr {
    pub const READ: usize = 63;
    pub const WRITE: usize = 64;
    pub const MMAP: usize = 222;
    pub const IOCTL: usize = 29;
    pub const UNAME: usize = 160;
    pub const GETUID: usize = 174;
    pub const GETPPID: usize = 173;
    pub const GETDENTS64: usize = 61;
    pub const CLOCK_GETTIME: usize = 113;
    pub const EXIT_GROUP: usize = 94;
    pub const OPENAT: usize = 56;
    pub const STATX: usize = 291;
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
compile_error!("macho makes raw system calls, and knows them for x86_64 and aarch64 only");

/// Makes system call `n`. The kernel returns a negated errno in -4095..=-1 on failure.
///
/// # Safety
/// The arguments must be valid for the call: pointers to memory of the size and
/// mutability it expects.
#[cfg(target_arch = "x86_64")]
unsafe fn syscall(n: usize, a: [usize; 6]) -> isize {
    let ret;
    // SAFETY: the caller vouches for the arguments; the kernel clobbers rcx and r11.
    unsafe {
        asm!(
            "syscall",
            inlateout("rax") n as isize => ret,
            in("rdi") a[0], in("rsi") a[1], in("rdx") a[2], in("r10") a[3], in("r8") a[4], in("r9") a[5],
            lateout("rcx") _, lateout("r11") _,
            options(nostack),
        );
    }
    ret
}

/// Makes system call `n`. The kernel returns a negated errno in -4095..=-1 on failure.
///
/// # Safety
/// The arguments must be valid for the call: pointers to memory of the size and
/// mutability it expects.
#[cfg(target_arch = "aarch64")]
unsafe fn syscall(n: usize, a: [usize; 6]) -> isize {
    let ret;
    // SAFETY: the caller vouches for the arguments.
    unsafe {
        asm!(
            "svc 0",
            in("x8") n,
            inlateout("x0") a[0] as isize => ret,
            in("x1") a[1], in("x2") a[2], in("x3") a[3], in("x4") a[4], in("x5") a[5],
            options(nostack),
        );
    }
    ret
}

fn ok(ret: isize) -> Option<usize> {
    usize::try_from(ret).ok()
}

const AT_FDCWD: isize = -100;

/// Joins `parts` into a path, or `None` if one of them contains a NUL.
pub fn path(arena: &mut Arena, parts: &[&[u8]]) -> Option<&'static CStr> {
    let len: usize = parts.iter().map(|part| part.len()).sum();
    let path = arena.take(len + 1)?;
    let mut at = 0;
    for part in parts {
        path[at..at + part.len()].copy_from_slice(part);
        at += part.len();
    }
    path[len] = 0;
    CStr::from_bytes_with_nul(path).ok()
}

const LOW_BITS: u64 = 0x0101_0101_0101_0101;
const HIGH_BITS: u64 = 0x8080_8080_8080_8080;

/// The eight bytes from `at` on, as a little-endian word.
fn word_at(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(*bytes[at..].first_chunk().unwrap())
}

/// The high bit of each zero byte in `word`. Bytes above the lowest zero may be flagged
/// too, so only that lowest one is exact.
fn zero_bytes(word: u64) -> u64 {
    word.wrapping_sub(LOW_BITS) & !word & HIGH_BITS
}

/// The index of the first `byte` in `hay`, looked for eight bytes at a time.
pub fn find_byte(hay: &[u8], byte: u8) -> Option<usize> {
    let splat = u64::from(byte) * LOW_BITS;
    let Some(last) = hay.len().checked_sub(8) else {
        return hay.iter().position(|&b| b == byte);
    };
    // Whole words, then one that ends with `hay` and may overlap the word before it.
    let mut at = 0;
    loop {
        let word = at.min(last);
        let found = zero_bytes(word_at(hay, word) ^ splat);
        if found != 0 {
            return Some(word + (found.trailing_zeros() / 8) as usize);
        }
        if at >= last {
            return None;
        }
        at += 8;
    }
}

/// Calls `found` with each position in `hay`, from `at` on, where byte `a` is followed by
/// byte `b`, and with a few where it is not. Returns where it stopped, short of the end.
type PairScan = fn(hay: &[u8], at: usize, a: u8, b: u8, found: &mut dyn FnMut(usize)) -> usize;

#[cfg(target_arch = "x86_64")]
const PAIR_SCAN: PairScan = pairs_sse2;
#[cfg(not(target_arch = "x86_64"))]
const PAIR_SCAN: PairScan = pairs_swar;

/// Sixty-four positions a step, with the SSE2 every x86-64 processor has.
#[cfg(target_arch = "x86_64")]
fn pairs_sse2(hay: &[u8], mut at: usize, a: u8, b: u8, found: &mut dyn FnMut(usize)) -> usize {
    use core::arch::x86_64::{
        _mm_and_si128, _mm_cmpeq_epi8, _mm_loadu_si128, _mm_movemask_epi8, _mm_or_si128, _mm_set1_epi8,
    };
    // SAFETY: every x86-64 processor has SSE2.
    let (a, b) = unsafe { (_mm_set1_epi8(a as i8), _mm_set1_epi8(b as i8)) };
    while let Some(step) = hay.get(at..at + 65) {
        // SAFETY: as above, and the last of the 16-byte loads starts at 49, so all of them
        // lie inside `step`.
        let mut mask = unsafe {
            let pairs = |i| {
                let p = step.as_ptr().add(i);
                let (first, second) = (_mm_loadu_si128(p.cast()), _mm_loadu_si128(p.add(1).cast()));
                _mm_and_si128(_mm_cmpeq_epi8(first, a), _mm_cmpeq_epi8(second, b))
            };
            // Written out, because a loop over the four is not unrolled at `opt-level = "s"`.
            let (p, q, r, s) = (pairs(0), pairs(16), pairs(32), pairs(48));
            // The pair is rare, so nearly every step ends at this one test.
            if _mm_movemask_epi8(_mm_or_si128(_mm_or_si128(p, q), _mm_or_si128(r, s))) == 0 {
                0
            } else {
                let bits = |pairs| u64::from(_mm_movemask_epi8(pairs) as u32);
                bits(p) | bits(q) << 16 | bits(r) << 32 | bits(s) << 48
            }
        };
        while mask != 0 {
            found(at + mask.trailing_zeros() as usize);
            mask &= mask - 1;
        }
        at += 64;
    }
    at
}

/// Eight positions a step, in plain integer arithmetic.
#[cfg(any(test, not(target_arch = "x86_64")))]
fn pairs_swar(hay: &[u8], mut at: usize, a: u8, b: u8, found: &mut dyn FnMut(usize)) -> usize {
    let (a, b) = (u64::from(a) * LOW_BITS, u64::from(b) * LOW_BITS);
    while at + 9 <= hay.len() {
        let mut mask = zero_bytes(word_at(hay, at) ^ a) & zero_bytes(word_at(hay, at + 1) ^ b);
        while mask != 0 {
            found(at + (mask.trailing_zeros() / 8) as usize);
            mask &= mask - 1;
        }
        at += 8;
    }
    at
}

/// Counts the non-overlapping occurrences of `needle` in `hay`, and returns the count
/// with the end of the last one. `rare` is the offset in `needle` of a pair of bytes
/// that seldom occurs in the text: `scan` looks for that pair alone, and the whole
/// needle is compared only where it turns up.
fn count_in(hay: &[u8], needle: &[u8], rare: usize, scan: PairScan) -> (usize, usize) {
    let (a, b) = (needle[rare], needle[rare + 1]);
    let (mut count, mut end) = (0, 0);
    let mut check = |pair: usize| {
        let start = pair - rare;
        if start >= end && hay.get(start..start + needle.len()) == Some(needle) {
            count += 1;
            end = start + needle.len();
        }
    };
    let mut at = scan(hay, rare, a, b, &mut check);
    while at + 1 < hay.len() {
        if hay[at] == a && hay[at + 1] == b {
            check(at);
        }
        at += 1;
    }
    (count, end)
}

/// An open file descriptor. Nothing closes one: a fetch opens a dozen files and exits
/// within microseconds, and the kernel closes them all on exit at no extra cost.
pub struct Fd(usize);

impl Fd {
    pub fn open(path: &CStr) -> Option<Self> {
        // SAFETY: `path` is NUL-terminated and outlives the call; flags 0 is O_RDONLY.
        ok(unsafe { syscall(nr::OPENAT, [AT_FDCWD as usize, path.as_ptr() as usize, 0, 0, 0, 0]) }).map(Self)
    }

    /// One `read` into `buf`. Returns how many bytes it brought.
    fn read(&self, buf: &mut [u8]) -> Option<usize> {
        // SAFETY: `buf` is valid for writes of its length.
        ok(unsafe { syscall(nr::READ, [self.0, buf.as_mut_ptr() as usize, buf.len(), 0, 0, 0]) })
    }

    /// Maps the first `len` bytes of the file, read-only, until the process exits. They
    /// are the page cache's own, so nothing is copied; but if another process truncates
    /// the file while it is being read, the kernel ends this one with SIGBUS. That is why
    /// only package databases are mapped, which are replaced by renaming a new file over
    /// the old one.
    fn map(&self, len: usize) -> Option<&'static [u8]> {
        const PROT_READ: usize = 1;
        const MAP_PRIVATE: usize = 2;
        // SAFETY: a new mapping touches no existing memory.
        let ret = unsafe { syscall(nr::MMAP, [0, len, PROT_READ, MAP_PRIVATE, self.0, 0]) };
        // SAFETY: the mapping is `len` bytes long and is never unmapped.
        ok(ret).map(|addr| unsafe { core::slice::from_raw_parts(addr as *const u8, len) })
    }
}

/// Reads the first `max` bytes of a file, in one `read`. Proc and sys files report a size
/// of 0, but deliver everything that fits.
pub fn read_start(arena: &mut Arena, path: &CStr, max: usize) -> Option<&'static mut [u8]> {
    let len = Fd::open(path)?.read(arena.scratch(max))?;
    arena.take(len)
}

const STREAM: usize = 16384;

/// The first line that `matches` in a file of any size, which is read through a buffer of
/// `STREAM` bytes. Lines longer than that are skipped.
pub fn find_line(
    arena: &mut Arena,
    path: &CStr,
    mut matches: impl FnMut(&[u8]) -> bool,
) -> Option<&'static [u8]> {
    let fd = Fd::open(path)?;
    let buf = arena.take(STREAM)?;
    let (mut len, mut overlong) = (0, false);
    loop {
        let read = fd.read(&mut buf[len..]).unwrap_or(0);
        len += read;
        let mut start = 0;
        while start < len {
            let end = match find_byte(&buf[start..len], b'\n') {
                Some(i) => start + i,
                // The file's last line need not end with a newline.
                None if read == 0 => len,
                None => break,
            };
            if !overlong && matches(&buf[start..end]) {
                return Some(&buf[start..end]);
            }
            overlong = false;
            start = end + 1;
        }
        if read == 0 {
            return None;
        }
        buf.copy_within(start..len, 0);
        len -= start;
        if len == buf.len() {
            len = 0;
            overlong = true;
        }
    }
}

/// Counts the non-overlapping occurrences of `needle` in a file of any size. `rare` is
/// the offset in `needle` of a pair of bytes that is uncommon in the file (see `count_in`).
///
/// The file's size is asked for first: where there is no file, which is the usual
/// answer for another distribution's package database, that is cheaper than a failed
/// `open`. A small file is then read once, and a bigger one is mapped, so that it is
/// searched where it lies in the page cache instead of being copied out through
/// hundreds of reads.
pub fn count_in_file(arena: &mut Arena, path: &CStr, needle: &[u8], rare: usize) -> usize {
    let Some(size) = stat(path).map(|st| st.size) else { return 0 };
    let Some(fd) = Fd::open(path) else { return 0 };
    if size > STREAM
        && let Some(whole) = fd.map(size)
    {
        return count_in(whole, needle, rare, PAIR_SCAN).0;
    }
    count_streamed(arena, &fd, needle, rare)
}

/// Counts through a fixed buffer: one `read` for a small file, which is all it takes
/// to see its end, and as many as it takes for a file that would not map.
fn count_streamed(arena: &mut Arena, fd: &Fd, needle: &[u8], rare: usize) -> usize {
    let buf = arena.scratch(STREAM);
    let (mut count, mut len) = (0, 0);
    loop {
        let read = fd.read(&mut buf[len..]).unwrap_or(0);
        len += read;
        let (found, end) = count_in(&buf[..len], needle, rare, PAIR_SCAN);
        count += found;
        // A regular file reads short only at its end.
        if read == 0 || len < buf.len() {
            return count;
        }
        // Carrying the last `needle.len() - 1` bytes finds matches across reads, and that
        // tail is too short to hold a match already counted.
        let tail = len.saturating_sub(needle.len() - 1).max(end);
        buf.copy_within(tail..len, 0);
        len -= tail;
    }
}

/// Calls `f` with the name and `d_type` of each entry in a directory.
pub fn for_each_entry(arena: &mut Arena, path: &CStr, f: &mut dyn FnMut(&[u8], u8)) {
    let Some(fd) = Fd::open(path) else { return };
    // Filling 8 KB at a time lists a large btrfs directory a tenth faster than 4 KB, and
    // more gains nothing.
    let buf = arena.scratch(8192);
    loop {
        // SAFETY: `buf` is valid for writes of its length, which is all the kernel asks of it.
        let ret = unsafe { syscall(nr::GETDENTS64, [fd.0, buf.as_mut_ptr() as usize, buf.len(), 0, 0, 0]) };
        let Some(n) = ok(ret).filter(|&n| n > 0) else { return };
        // linux_dirent64: ino u64, off i64, reclen u16, type u8, then the NUL-terminated name.
        let mut entries = &buf[..n];
        while let Some(&[a, b, kind, ref name @ ..]) = entries.get(16..) {
            f(&name[..find_byte(name, 0).unwrap_or(name.len())], kind);
            entries = entries.get(usize::from(u16::from_ne_bytes([a, b]))..).unwrap_or_default();
        }
    }
}

pub const DT_DIR: u8 = 4;

pub struct Stat {
    pub nlink: u32,
    pub is_dir: bool,
    pub size: usize,
}

pub fn stat(path: &CStr) -> Option<Stat> {
    #[repr(C, align(8))]
    struct Statx(MaybeUninit<[u8; 256]>);
    const WANTED: usize = 1 | 4 | 0x200; // STATX_TYPE, STATX_NLINK and STATX_SIZE
    let mut buf = Statx(MaybeUninit::uninit());
    // SAFETY: `path` is NUL-terminated and `buf` is a struct statx's size and alignment.
    let ret = unsafe {
        syscall(
            nr::STATX,
            [AT_FDCWD as usize, path.as_ptr() as usize, 0, WANTED, buf.0.as_mut_ptr() as usize, 0],
        )
    };
    ok(ret)?;
    // SAFETY: the kernel filled the whole struct.
    let buf = unsafe { buf.0.assume_init_ref() };
    // struct statx: stx_nlink is a u32 at byte 16, stx_mode a u16 at byte 28 and stx_size
    // a u64 at byte 40.
    let nlink = u32::from_ne_bytes(buf[16..20].try_into().ok()?);
    let mode = u16::from_ne_bytes(buf[28..30].try_into().ok()?);
    let size = u64::from_ne_bytes(buf[40..48].try_into().ok()?);
    Some(Stat { nlink, is_dir: mode & 0o170000 == 0o040000, size: usize::try_from(size).ok()? })
}

/// What `uname` reports: six NUL-terminated fields of 65 bytes.
pub struct Uname(&'static [u8]);

impl Uname {
    fn field(&self, i: usize) -> &'static [u8] {
        let field = &self.0[i * 65..(i + 1) * 65];
        &field[..find_byte(field, 0).unwrap_or(field.len())]
    }

    pub fn nodename(&self) -> &'static [u8] {
        self.field(1)
    }

    /// The kernel release.
    pub fn release(&self) -> &'static [u8] {
        self.field(2)
    }
}

pub fn uname(arena: &mut Arena) -> Option<Uname> {
    let buf = arena.take(6 * 65)?;
    // SAFETY: `buf` is a struct utsname's size.
    ok(unsafe { syscall(nr::UNAME, [buf.as_mut_ptr() as usize, 0, 0, 0, 0, 0]) })?;
    Some(Uname(buf))
}

/// Seconds since boot, suspend included: the clock behind `/proc/uptime`.
pub fn uptime_secs() -> Option<u64> {
    const CLOCK_BOOTTIME: usize = 7;
    let mut ts = [0i64; 2];
    // SAFETY: `ts` is a 64-bit struct timespec.
    ok(unsafe { syscall(nr::CLOCK_GETTIME, [CLOCK_BOOTTIME, ts.as_mut_ptr() as usize, 0, 0, 0, 0]) })?;
    u64::try_from(ts[0]).ok()
}

pub fn getppid() -> u32 {
    // SAFETY: getppid takes no arguments and cannot fail.
    unsafe { syscall(nr::GETPPID, [0; 6]) as u32 }
}

pub fn getuid() -> u32 {
    // SAFETY: getuid takes no arguments and cannot fail.
    unsafe { syscall(nr::GETUID, [0; 6]) as u32 }
}

/// The width of the terminal that `fd` is, or `None` if it is something else or does not
/// know its width.
pub fn columns(fd: usize) -> Option<usize> {
    const TIOCGWINSZ: usize = 0x5413;
    // `struct winsize`: rows, columns, and the same in pixels.
    let mut size = [0u16; 4];
    // SAFETY: the kernel writes a `struct winsize`, which `size` has the layout of.
    ok(unsafe { syscall(nr::IOCTL, [fd, TIOCGWINSZ, size.as_mut_ptr() as usize, 0, 0, 0]) })?;
    (size[1] > 0).then_some(size[1].into())
}

/// Writes all of `bytes`, giving up on the first error (such as a closed pipe).
pub fn write_all(fd: usize, mut bytes: &[u8]) {
    while !bytes.is_empty() {
        // SAFETY: `bytes` is valid for reads of its length.
        let Some(n) = ok(unsafe { syscall(nr::WRITE, [fd, bytes.as_ptr() as usize, bytes.len(), 0, 0, 0]) })
        else {
            return;
        };
        bytes = &bytes[n..];
    }
}

pub fn exit(code: i32) -> ! {
    // SAFETY: exit_group ends the process and never returns.
    unsafe { syscall(nr::EXIT_GROUP, [code as usize, 0, 0, 0, 0, 0]) };
    unreachable!("exit_group returned")
}

/// The environment block: NULL-terminated pointers to `KEY=value` C strings.
static mut ENVP: *const *const u8 = core::ptr::null();

/// # Safety
/// `envp` must be the process's environment block, which lives as long as the process.
#[cfg_attr(test, allow(dead_code))]
pub unsafe fn init_env(envp: *const *const u8) {
    // SAFETY: called once at startup, before anything reads ENVP.
    unsafe { ENVP = envp };
}

/// An environment variable's raw value, which may be empty.
#[cfg(not(test))]
pub fn var(key: &str) -> Option<&'static [u8]> {
    let key = key.as_bytes();
    // SAFETY: ENVP is set at startup and its strings live as long as the process.
    let mut entry = unsafe { ENVP };
    if entry.is_null() {
        return None;
    }
    // SAFETY: the block ends with a NULL pointer and each entry with a NUL. Matching
    // stops at the first differing byte, and an entry's NUL differs from every key byte,
    // so no read passes the end of an entry.
    unsafe {
        loop {
            let s = *entry;
            if s.is_null() {
                return None;
            }
            entry = entry.add(1);
            // Nearly every entry differs in its first byte, so test that before looping.
            if *s != key[0] {
                continue;
            }
            let mut i = 1;
            while i < key.len() && *s.add(i) == key[i] {
                i += 1;
            }
            if i == key.len() && *s.add(i) == b'=' {
                return Some(CStr::from_ptr(s.add(i + 1).cast()).to_bytes());
            }
        }
    }
}

/// Tests run under std's runtime, which never hands us the environment block.
#[cfg(test)]
pub fn var(key: &str) -> Option<&'static [u8]> {
    use std::os::unix::ffi::OsStringExt;
    std::env::var_os(key).map(|v| &*v.into_vec().leak())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;
    use std::fs;

    fn arena() -> Arena {
        Arena::new(vec![0; 64 * 1024].leak())
    }

    fn c(path: &std::path::Path) -> CString {
        CString::new(path.to_str().unwrap()).unwrap()
    }

    #[test]
    fn reads_keep_the_start_of_a_file() {
        let path = std::env::temp_dir().join(format!("macho-sys-{}", std::process::id()));
        for len in [0, 10, 100, 101] {
            fs::write(&path, "x".repeat(len)).unwrap();
            assert_eq!(
                read_start(&mut arena(), &c(&path), 100).unwrap(),
                "x".repeat(len.min(100)).as_bytes()
            );
        }
        fs::remove_file(path).unwrap();
        assert!(read_start(&mut arena(), c"/proc/meminfo", 256).unwrap().starts_with(b"MemTotal:"));
        assert!(read_start(&mut arena(), c"/nonexistent/macho", 256).is_none());
    }

    #[test]
    fn bytes_are_found_where_a_plain_search_finds_them() {
        let text: Vec<u8> = (0..300u32).map(|i| b"abcdefg\n"[(i * 7 % 13 % 8) as usize]).collect();
        for start in 0..40 {
            for end in start..text.len().min(start + 40) {
                let hay = &text[start..end];
                for byte in [b'a', b'g', b'\n', b'z', 0] {
                    assert_eq!(find_byte(hay, byte), hay.iter().position(|&b| b == byte), "{hay:?} {byte}");
                }
            }
        }
        // A byte one below the needle must not be mistaken for it by the borrow trick.
        assert_eq!(find_byte(b"\x01\x01\x01\x01\x01\x01\x01\x00\x01", 0), Some(7));
        assert_eq!(find_byte(&[0x80; 20], 0), None);
    }

    /// The count `str::matches` would give.
    fn plain_count(hay: &[u8], needle: &[u8]) -> (usize, usize) {
        let (mut count, mut end, mut at) = (0, 0, 0);
        while at + needle.len() <= hay.len() {
            if hay[at..].starts_with(needle) {
                (count, end, at) = (count + 1, at + needle.len(), at + needle.len());
            } else {
                at += 1;
            }
        }
        (count, end)
    }

    #[test]
    fn counting_matches_a_plain_search() {
        // Random text over a few letters, so needles occur, overlap and straddle the
        // scanners' steps at every alignment.
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for round in 0..4000 {
            let len = (next() % 200) as usize;
            let hay: Vec<u8> = (0..len).map(|_| b"aab\n"[(next() % 4) as usize]).collect();
            let needle: &[u8] = [&b"ab"[..], b"aa", b"aba", b"\naab", b"aaaa", b"b\nab\na"][round % 6];
            for rare in 0..needle.len() - 1 {
                let expected = plain_count(&hay, needle);
                assert_eq!(count_in(&hay, needle, rare, pairs_swar), expected, "{hay:?} {needle:?} {rare}");
                assert_eq!(count_in(&hay, needle, rare, PAIR_SCAN), expected, "{hay:?} {needle:?} {rare}");
            }
        }
    }

    #[test]
    fn files_count_the_same_read_mapped_or_streamed() {
        let path = std::env::temp_dir().join(format!("macho-stream-{}", std::process::id()));
        let p = &c(&path);
        // A file within the buffer, then one long enough to be mapped, and to cross several
        // refills when streamed, with matches straddling them.
        for packages in [3, 5000] {
            let text: String =
                (0..packages).map(|i| format!("P:pkg{i}\nV:1.{i}\n<string>installed</string>\n")).collect();
            fs::write(&path, &text).unwrap();
            assert_eq!(text.len() > STREAM, packages > 3);
            let mut lines = 0;
            let none = find_line(&mut arena(), p, |l| {
                lines += usize::from(l.starts_with(b"P:"));
                false
            });
            assert_eq!((none, lines), (None, packages));
            let last = format!("P:pkg{}", packages - 1);
            assert_eq!(find_line(&mut arena(), p, |l| l == last.as_bytes()), Some(last.as_bytes()));
            for (needle, rare, expected) in [
                (&b"<string>installed</string>"[..], 7, packages),
                (b"\nP:", 0, packages - 1),
                (b"V:1.2\n", 3, 1),
                (b"nowhere", 0, 0),
            ] {
                assert_eq!(
                    count_in_file(&mut arena(), p, needle, rare),
                    expected,
                    "{needle:?} in {packages}"
                );
                let fd = Fd::open(p).unwrap();
                assert_eq!(count_streamed(&mut arena(), &fd, needle, rare), expected, "{needle:?} streamed");
            }
        }
        fs::remove_file(path).unwrap();
        assert_eq!(count_in_file(&mut arena(), c"/nonexistent/macho", b"ab", 0), 0);
    }

    #[test]
    fn lines_too_long_for_the_buffer_are_skipped() {
        let path = std::env::temp_dir().join(format!("macho-lines-{}", std::process::id()));
        fs::write(&path, ["short", &"x".repeat(3 * STREAM), "", "last"].join("\n")).unwrap();
        let mut seen = Vec::new();
        find_line(&mut arena(), &c(&path), |line| {
            seen.push(line.to_vec());
            false
        });
        fs::remove_file(path).unwrap();
        assert_eq!(seen, [&b"short"[..], b"", b"last"]);
    }

    #[test]
    fn paths_join_and_refuse_nul() {
        let mut arena = arena();
        assert_eq!(path(&mut arena, &[b"/proc/", b"42", b"/stat"]), Some(c"/proc/42/stat"));
        assert_eq!(path(&mut arena, &[b"a\0b"]), None);
        assert_eq!(path(&mut arena, &[&[b'x'; 64 * 1024]]), None);
    }

    #[test]
    fn directories_list_and_stat() {
        let mut names = Vec::new();
        for_each_entry(&mut arena(), c"/proc/self", &mut |name, kind| {
            names.push((String::from_utf8_lossy(name).into_owned(), kind))
        });
        assert!(names.iter().any(|(n, k)| n == "task" && *k == DT_DIR));
        assert!(names.iter().any(|(n, _)| n == "stat"));
        let st = stat(c"/proc/self/task").unwrap();
        assert!(st.is_dir && st.nlink >= 2);
        assert!(!stat(c"/proc/self/stat").unwrap().is_dir);
        let exe = std::env::current_exe().unwrap();
        assert_eq!(stat(&c(&exe)).unwrap().size as u64, fs::metadata(&exe).unwrap().len());
    }

    #[test]
    fn only_a_terminal_with_a_size_has_columns() {
        use std::os::fd::AsRawFd;

        let open = |path| std::fs::File::options().read(true).write(true).open(path).unwrap();
        assert_eq!(columns(open("/dev/null").as_raw_fd() as usize), None);
        let terminal = open("/dev/ptmx");
        let fd = terminal.as_raw_fd() as usize;
        assert_eq!(columns(fd), None);
        let mut stty = std::process::Command::new("stty");
        assert!(stty.args(["cols", "123"]).stdin(terminal.try_clone().unwrap()).status().unwrap().success());
        assert_eq!(columns(fd), Some(123));
    }

    #[test]
    fn uname_and_uptime_match_proc() {
        let uts = uname(&mut arena()).unwrap();
        let proc = |p| fs::read_to_string(p).unwrap().trim().to_owned();
        assert_eq!(uts.nodename(), proc("/proc/sys/kernel/hostname").as_bytes());
        assert_eq!(uts.release(), proc("/proc/sys/kernel/osrelease").as_bytes());
        let uptime: f64 = proc("/proc/uptime").split(' ').next().unwrap().parse().unwrap();
        assert!((uptime_secs().unwrap() as f64 - uptime).abs() <= 1.0);
        assert_eq!(getppid(), std::os::unix::process::parent_id());
        let status = proc("/proc/self/status");
        let uid = status.lines().find_map(|l| l.strip_prefix("Uid:")).unwrap().split_whitespace().next();
        assert_eq!(Some(getuid().to_string().as_str()), uid);
    }
}
