//! Lays the logo and the info column side by side.

use crate::info::{ARCH, Cpu, Desktop, Memory, System};
use crate::logo::{Blocks, GAP, LOGOS, Logo, MARGIN};
use crate::num::Decimal;
use crate::output::Output;
use crate::term::fg_code;
use crate::wrap::{Breaks, char_index, chars};

const RESET: &str = "\x1b[0m";
const DIM: &str = "\x1b[2m";
const GREY: &str = "\x1b[90m";

/// The line under the user and host, as long as it can usefully get.
const RULE: &[u8] = "────────────────────────────────────────────────────────────────".as_bytes();

/// A row of swatches for eight palette colours, each as wide as `SWATCH`.
macro_rules! swatches {
    ($($code:literal)*) => {
        concat!($("\x1b[", $code, "m███ ",)*)
    };
}

const SWATCH: &str = "███ ";

/// The width of a key and the space after it.
const KEY: usize = 9;

/// The narrowest column that lines are broken to fit. In a narrower one little would be
/// left of them, so there the terminal wraps them as it does any text.
const NARROWEST: usize = KEY + 8;

/// The normal colours above their bright counterparts.
const PALETTE: [&str; 2] = [swatches!(30 31 32 33 34 35 36 37), swatches!(90 91 92 93 94 95 96 97)];

/// Every logo as `build.rs` drew it with one kind of block.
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

/// In the order of `Blocks`.
static DRAWN: [Drawn; 2] = include!(concat!(env!("OUT_DIR"), "/art.rs"));

fn drawn(logo: &Logo, blocks: Blocks) -> &'static DrawnLogo {
    let at = LOGOS.iter().position(|l| core::ptr::eq(l, logo));
    at.and_then(|at| DRAWN[blocks as usize].logos.get(at)).expect("build.rs draws every logo")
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
/// other. In a terminal of `columns`, long lines continue on the column's next row.
pub fn compose(
    to: &mut Output,
    sys: &System,
    logo: &Logo,
    blocks: Blocks,
    color: bool,
    columns: Option<usize>,
) {
    let art = drawn(logo, blocks);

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

    let mut out = Out::new(to, color, fg_code(logo.accent()));
    out.blank = MARGIN.len() + usize::from(art.width);
    out.room = columns
        .and_then(|columns| columns.checked_sub(out.blank + GAP.len()))
        .filter(|&room| room >= NARROWEST)
        .unwrap_or(usize::MAX);

    // The rows are counted before any is written, because their number places the art.
    let info_height: usize = lines.iter().map(|&line| out.measure(line, sys)).sum();
    let art_height = usize::from(art.height);
    let height = art_height.max(info_height);
    let info_top = (height - info_height) / 2;
    out.above = (height - art_height) / 2;
    out.codes = if color { art.color } else { art.plain }.iter();
    out.pieces = DRAWN[blocks as usize].pieces;

    (0..info_top).for_each(|_| out.start_row());
    for &line in lines {
        out.measure(line, sys);
        out.start_row();
        if !matches!(line, Line::Blank) {
            out.raw(GAP);
            write_line(&mut out, line, sys);
        }
    }
    (info_top + info_height..height).for_each(|_| out.start_row());
    out.raw("\n\n");
}

#[derive(Clone, Copy)]
enum Style {
    Code(&'static str),
    BoldAccent,
}

/// An output, and the styling for it. Styling is left out of a plain fetch, so callers
/// never branch on colour.
struct Out<'a, 'b> {
    to: &'a mut Output<'b>,
    color: bool,
    /// The escape sequence for the logo's accent colour, such as `\x1b[34m`.
    accent: [u8; 5],
    /// The style of the text being pushed, to take up again after a break.
    style: Style,

    /// The art's rows still to come and the pieces they are made of, how many blank rows
    /// precede them, and their width.
    codes: core::slice::Iter<'static, u8>,
    pieces: &'static [[u8; 16]],
    above: usize,
    blank: usize,

    /// The cells a row of the info column has, or `usize::MAX` if lines are not broken.
    room: usize,
    /// While set, text goes to `breaks` and not to the output.
    measuring: bool,
    /// Where the current line breaks, how many of the breaks have been made, and how many
    /// characters of the line have been pushed.
    breaks: Breaks,
    made: usize,
    at: usize,
    /// The blanks before the later rows of a broken line.
    indent: usize,
}

impl<'a, 'b> Out<'a, 'b> {
    fn new(to: &'a mut Output<'b>, color: bool, accent: u8) -> Self {
        Self {
            to,
            color,
            accent: [0x1b, b'[', b'0' + accent / 10, b'0' + accent % 10, b'm'],
            style: Style::Code(RESET),
            codes: [].iter(),
            pieces: &[],
            above: 0,
            blank: 0,
            room: usize::MAX,
            measuring: false,
            breaks: Breaks::new(usize::MAX),
            made: 0,
            at: 0,
            indent: 0,
        }
    }

    /// Finds the breaks in `line`, ready to write it, and returns how many rows it takes.
    fn measure(&mut self, line: Line, sys: &System) -> usize {
        if self.room == usize::MAX {
            return 1;
        }
        self.indent = if matches!(line, Line::Field(..)) { KEY } else { 0 };
        self.breaks = Breaks::new(self.room - self.indent);
        (self.made, self.at) = (0, 0);
        self.measuring = true;
        write_line(self, line, sys);
        self.measuring = false;
        1 + self.breaks.found().len()
    }

    /// Pushes text that is part of a line, and may be broken.
    fn push(&mut self, text: impl AsRef<[u8]>) {
        self.push_bytes(text.as_ref());
    }

    #[inline(never)]
    fn push_bytes(&mut self, mut text: &[u8]) {
        if self.measuring {
            return self.breaks.add(text);
        }
        while let Some(&next) = self.breaks.found().get(self.made)
            && let Some(end) = char_index(text, next - self.at)
        {
            self.raw(&text[..end]);
            self.break_row();
            self.made += 1;
            let rest = &text[end..];
            text = rest.strip_prefix(b" ").unwrap_or(rest);
            self.at = next + rest.len() - text.len();
        }
        self.raw(text);
        if self.made < self.breaks.found().len() {
            self.at += chars(text);
        }
    }

    /// Pushes text that takes no part in where a line breaks.
    fn raw(&mut self, text: impl AsRef<[u8]>) {
        self.raw_bytes(text.as_ref());
    }

    #[inline(never)]
    fn raw_bytes(&mut self, text: &[u8]) {
        if !self.measuring {
            self.to.push(text);
        }
    }

    /// Goes on to the next row in the middle of a line.
    fn break_row(&mut self) {
        let style = self.style;
        self.style(Style::Code(RESET));
        self.start_row();
        self.blanks(GAP.len() + self.indent);
        self.style(style);
    }

    /// Starts a row with the logo's next one, or with blanks above and below the logo.
    fn start_row(&mut self) {
        if self.above == 0 && !self.codes.as_slice().is_empty() {
            return self.art_row();
        }
        self.above = self.above.saturating_sub(1);
        self.raw("\n");
        self.blanks(self.blank);
    }

    #[inline(never)]
    fn blanks(&mut self, count: usize) {
        (0..count).for_each(|_| self.raw(" "));
    }

    fn art_row(&mut self) {
        while let Some(piece) = self.codes.next().and_then(|&code| self.pieces.get(usize::from(code))) {
            self.to.push_piece(piece);
        }
    }

    fn num(&mut self, n: u64) {
        self.push(Decimal::new(n).as_bytes());
    }

    fn style(&mut self, style: Style) {
        self.style = style;
        if !self.color {
            return;
        }
        match style {
            Style::Code(sequence) => self.raw(sequence),
            // Such as `\x1b[1;34m`.
            Style::BoldAccent => {
                let [.., tens, units, _] = self.accent;
                self.raw([0x1b, b'[', b'1', b';', tens, units, b'm']);
            }
        }
    }

    fn styled(&mut self, style: Style, text: &[u8]) {
        self.style(style);
        self.push(text);
        self.style(Style::Code(RESET));
    }

    fn dim(&mut self, text: &str) {
        self.styled(Style::Code(DIM), text.as_bytes());
    }

    /// A key in the accent colour, and the space after it.
    fn key(&mut self, key: &str) {
        if !self.color {
            return self.raw(key);
        }
        let mut label = *b"\x1b[00m        \x1b[0m ";
        label[..5].copy_from_slice(&self.accent);
        label[5..13].copy_from_slice(&key.as_bytes()[..8]);
        self.raw(label);
    }
}

fn write_line(out: &mut Out, line: Line, sys: &System) {
    match line {
        Line::Title => {
            out.styled(Style::BoldAccent, sys.user);
            out.dim("@");
            out.styled(Style::BoldAccent, sys.host);
        }
        Line::Rule => {
            out.style(Style::Code(GREY));
            let mut cells = (chars(sys.user) + 1 + chars(sys.host)).min(out.room);
            while cells > 0 {
                let run = cells.min(RULE.len() / '─'.len_utf8());
                out.raw(&RULE[..run * '─'.len_utf8()]);
                cells -= run;
            }
            out.style(Style::Code(RESET));
        }
        Line::Field(key, value) => {
            out.key(key);
            write_value(out, value);
        }
        Line::Blank => {}
        Line::Swatches(row) => {
            let fit = (out.room / chars(SWATCH.as_bytes())).min(8);
            out.raw(&row.as_bytes()[..row.len() / 8 * fit]);
            out.raw(RESET);
        }
    }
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
    out.style(Style::Code(match percent {
        0..=59 => "\x1b[32m",
        60..=84 => "\x1b[33m",
        _ => "\x1b[31m",
    }));
    out.num(percent);
    out.push("%");
    out.style(Style::Code(RESET));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rendered(f: impl FnOnce(&mut Out)) -> String {
        pushed(|to| f(&mut Out::new(to, false, 34)))
    }

    fn composed(sys: &System, logo: &Logo, blocks: Blocks, color: bool) -> String {
        composed_in(sys, logo, blocks, color, None)
    }

    fn composed_in(sys: &System, logo: &Logo, blocks: Blocks, color: bool, columns: Option<usize>) -> String {
        pushed(|to| compose(to, sys, logo, blocks, color, columns))
    }

    /// Every way to draw a logo.
    fn styles() -> impl Iterator<Item = (Blocks, bool)> {
        Blocks::ALL.into_iter().flat_map(|blocks| [(blocks, false), (blocks, true)])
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
    fn drawn_rows(logo: &Logo, blocks: Blocks, color: bool) -> Vec<String> {
        let art = drawn(logo, blocks);
        let mut codes = if color { art.color } else { art.plain }.iter();
        let mut row = || {
            rendered(|out| {
                out.codes = codes.clone();
                out.pieces = DRAWN[blocks as usize].pieces;
                out.art_row();
                codes = out.codes.clone();
            })
        };
        let rows = (0..art.height).map(|_| row().strip_prefix('\n').unwrap().to_owned()).collect();
        assert_eq!(codes.len(), 0, "{} has rows left over", logo.name);
        rows
    }

    #[test]
    fn drawn_logos_match_the_renderer() {
        for logo in LOGOS {
            for (blocks, color) in styles() {
                let (rows, live) = (drawn_rows(logo, blocks, color), logo.render(blocks, color));
                assert_eq!(usize::from(drawn(logo, blocks).width), live.width, "{}", logo.name);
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
        for piece in DRAWN.iter().flat_map(|drawn| drawn.pieces) {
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
            for (blocks, color) in styles() {
                let art = drawn_rows(logo, blocks, color);
                let blank = " ".repeat(MARGIN.len() + usize::from(drawn(logo, blocks).width));
                let text = composed(&system(), logo, blocks, color);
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
        let width = MARGIN.len() + usize::from(drawn(logo, Blocks::Half).width) + GAP.len();
        let text = composed(&bare, logo, Blocks::Half, false);
        let beside: Vec<String> = text.lines().map(|row| row.chars().skip(width).collect()).collect();
        let shown: Vec<&str> =
            beside.iter().map(|line| line.trim()).filter(|line| !line.is_empty()).collect();
        assert_eq!(shown, ["ross@spïke", "──────────"]);
    }

    #[test]
    fn long_names_get_a_rule_as_long() {
        let sys = System { user: &[b'u'; 70], host: &[b'h'; 70], ..system() };
        let text = composed(&sys, crate::logo::by_name(b"egg").unwrap(), Blocks::Half, false);
        assert_eq!(text.matches('─').count(), 141);
    }

    /// The info column of a fetch, once the art beside it has been checked and cut off.
    fn column(text: &str, logo: &Logo, blocks: Blocks, color: bool) -> Vec<String> {
        let mut art = drawn_rows(logo, blocks, color).into_iter().map(|row| visible(&row)).peekable();
        let width = MARGIN.len() + usize::from(drawn(logo, blocks).width);
        let column = visible(text.strip_prefix('\n').unwrap().strip_suffix("\n\n").unwrap())
            .split('\n')
            .map(|row| {
                let (beside, line) = row.split_at(char_index(row.as_bytes(), width).unwrap_or(row.len()));
                if art.next_if(|art| art == beside).is_none() {
                    assert_eq!(beside, " ".repeat(width), "{}", logo.name);
                }
                line.strip_prefix(GAP).unwrap_or(line).to_owned()
            })
            .collect();
        assert_eq!(art.next(), None, "{} is cut short", logo.name);
        column
    }

    #[test]
    fn long_lines_continue_beside_the_art() {
        let sys = System {
            host: b"ip-172-31-22-14.eu-west-1.compute.internal",
            os: Some(b"Fedora Linux 43 (Workstation Edition)"),
            ..system()
        };
        let logo = crate::logo::by_name(b"fedora").unwrap();
        let os_end = " ".repeat(KEY) + "Edition) " + ARCH;
        for (blocks, color) in styles() {
            let text = composed_in(&sys, logo, blocks, color, Some(80));
            let mut shown = column(&text, logo, blocks, color);
            shown.retain(|line| !line.is_empty() && !line.starts_with('█'));
            assert_eq!(
                shown,
                [
                    "ross@ip-172-31-22-14.eu-west-1.compute.in",
                    "ternal",
                    &"─".repeat(41),
                    "os       Fedora Linux 43 (Workstation",
                    &os_end,
                    "kernel   6.17.1-arch1-1",
                    "uptime   1d 1h 1m",
                    "packages 1065 pacman · 12 flatpak",
                    "shell    fish",
                    "wm       niri (wayland)",
                    "cpu      AMD Ryzen 7 3700X (16)",
                    "memory   8.5 / 31.3 GiB 27%",
                ]
            );
        }
        // The style that the break interrupted is taken up again after it.
        assert!(composed_in(&sys, logo, Blocks::Half, true, Some(80)).contains("   \x1b[1;34mternal\x1b[0m"));
    }

    #[test]
    fn no_row_is_wider_than_the_terminal() {
        let sys = System { os: Some(b"Fedora Linux 43 (Workstation Edition)"), ..system() };
        for logo in LOGOS {
            for (blocks, color) in styles() {
                let narrowest = MARGIN.len() + usize::from(drawn(logo, blocks).width) + GAP.len() + NARROWEST;
                for columns in narrowest..120 {
                    let text = composed_in(&sys, logo, blocks, color, Some(columns));
                    let widest = visible(&text).lines().map(|row| row.chars().count()).max().unwrap();
                    assert!(widest <= columns, "{} is {widest} wide in {columns}", logo.name);
                    column(&text, logo, blocks, color);
                }
                let unbroken = composed(&sys, logo, blocks, color);
                assert_eq!(composed_in(&sys, logo, blocks, color, Some(120)), unbroken);
                assert_eq!(composed_in(&sys, logo, blocks, color, Some(narrowest - 1)), unbroken);
            }
        }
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
        assert!(PALETTE[1].starts_with("\x1b[90m███ \x1b[91m") && PALETTE[1].ends_with("\x1b[97m███ "));
    }
}
