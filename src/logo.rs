//! Logos as small pixel bitmaps, drawn with block characters that hold several pixels to
//! a terminal cell.
//!
//! Each logo is drawn twice, to cover the same cells: in `logos/<name>.txt` with
//! sextants, two pixels by three to a cell, and in `logos/half/<name>.txt` with half
//! blocks, one by two, for terminals that may not have sextants. In both, `.` is empty
//! and `1`–`9` index into the logo's `colors`, which are ANSI palette indices so the art
//! follows the terminal theme. A cell has room for two colours, or for one beside empty
//! pixels. The built-in logos carry their own lighting in the bitmap (`shaded: false`). In
//! shaded logos, normal colours 1–7 dither into their bright twins down the height of
//! their slot instead.

/// The blank columns left of a logo, which build.rs draws into each row, and between it
/// and the text beside it.
pub const MARGIN: &str = "  ";
pub const GAP: &str = "   ";

pub struct Logo {
    pub name: &'static str,
    /// os-release `ID` values this logo stands for.
    ids: &'static [&'static str],
    pub(crate) colors: &'static [u8],
    // The bitmap is drawn by `draw`, which only build.rs and the tests compile. The
    // binary carries what build.rs drew (and tells the crate so with this cfg), so the
    // bitmaps stay out of it.
    #[cfg(any(test, not(prerendered)))]
    pub(crate) shaded: bool,
    /// In the order of `Blocks`.
    #[cfg(any(test, not(prerendered)))]
    pub(crate) art: [&'static str; 2],
}

/// The characters a logo is drawn with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Blocks {
    Half,
    Sextant,
}

/// Terminals, by process name or `TERM`, that draw sextants themselves. In any other they
/// come from a font, which may lack them. tmux hides the terminal it runs in, which is
/// taken to be one of these.
const DRAW_SEXTANTS: &[&[u8]] = &[
    b"alacritty",
    b"foot",
    b"ghostty",
    b"gnome-terminal",
    b"kgx",
    b"kitty",
    b"ptyxis",
    b"tmux",
    b"tmux-256color",
    b"wezterm",
    b"xterm-ghostty",
    b"xterm-kitty",
];

impl Blocks {
    /// The finest blocks to expect of a terminal known by any of `names`.
    pub fn shown_by(names: [Option<&[u8]>; 2]) -> Self {
        if names.iter().flatten().any(|name| DRAW_SEXTANTS.contains(name)) {
            Self::Sextant
        } else {
            Self::Half
        }
    }
}

macro_rules! logo {
    ($name:literal, ids: $ids:expr, colors: $colors:expr) => {
        logo!($name, ids: $ids, colors: $colors, shaded: true)
    };
    ($name:literal, ids: $ids:expr, colors: $colors:expr, shaded: $shaded:expr) => {
        Logo {
            name: $name,
            ids: &$ids,
            colors: &$colors,
            #[cfg(any(test, not(prerendered)))]
            shaded: $shaded,
            #[cfg(any(test, not(prerendered)))]
            art: [
                include_str!(concat!("../logos/half/", $name, ".txt")),
                include_str!(concat!("../logos/", $name, ".txt")),
            ],
        }
    };
}

const FALLBACK: &str = "linux";

/// A static, so that a logo can be told by its address.
pub(crate) static LOGOS: &[Logo] = &[
    logo!("arch", ids: ["arch", "archarm"], colors: [4, 12, 15], shaded: false),
    logo!("alpine", ids: ["alpine"], colors: [4, 0, 7, 8, 12, 15], shaded: false),
    logo!("debian", ids: ["debian"], colors: [1, 3, 15], shaded: false),
    logo!("endeavouros", ids: ["endeavouros"], colors: [1, 3, 4, 15], shaded: false),
    logo!("fedora", ids: ["fedora"], colors: [4, 0, 12, 15], shaded: false),
    logo!("nixos", ids: ["nixos"], colors: [4, 12, 15], shaded: false),
    logo!("ubuntu", ids: ["ubuntu"], colors: [1, 0, 3, 15], shaded: false),
    logo!("void", ids: ["void"], colors: [2, 0, 10, 15], shaded: false),
    logo!("linux", ids: [], colors: [3, 0, 1, 7, 8, 15], shaded: false),
    logo!("windows", ids: [], colors: [4, 0, 1, 2, 3, 8, 12, 15], shaded: false),
    logo!("egg", ids: [], colors: [3, 0, 1, 7, 8, 15], shaded: false),
];

pub fn by_name(name: &[u8]) -> Option<&'static Logo> {
    LOGOS.iter().find(|l| same_name(l.name, name))
}

#[inline(never)]
fn same_name(known: &str, name: &[u8]) -> bool {
    known.as_bytes().eq_ignore_ascii_case(name)
}

pub fn names() -> impl Iterator<Item = &'static str> {
    LOGOS.iter().map(|l| l.name)
}

/// Picks the logo for os-release's `ID`, or else for the first entry of its `ID_LIKE`
/// list that has one, falling back to Tux.
pub fn detect(id: &[u8], id_like: &[u8]) -> &'static Logo {
    core::iter::once(id)
        .chain(id_like.split(u8::is_ascii_whitespace))
        .find_map(|id| LOGOS.iter().find(|l| l.ids.iter().any(|known| same_name(known, id))))
        .or_else(|| by_name(FALLBACK.as_bytes()))
        .expect("the fallback logo is in the table")
}

impl Logo {
    /// The colour used to accent text alongside this logo.
    pub fn accent(&self) -> u8 {
        self.colors[0]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_colour_slot_is_defined() {
        for logo in LOGOS {
            let digits = logo.art.iter().flat_map(|art| art.bytes()).filter(u8::is_ascii_digit);
            let max = digits.max().unwrap_or(b'1');
            assert!(usize::from(max - b'0') <= logo.colors.len(), "{} uses an undefined colour", logo.name);
        }
    }

    #[test]
    fn every_logo_leaves_room_for_the_info_column() {
        for logo in LOGOS {
            let [half, sextant] = Blocks::ALL.map(|blocks| {
                let art = logo.render(blocks, false);
                (art.width, art.lines.len())
            });
            assert!(half.0 <= 36 && half.1 <= 16, "{} is too large", logo.name);
            assert_eq!(half, sextant, "{} changes size with its blocks", logo.name);
        }
    }

    #[test]
    fn sextants_go_only_to_terminals_expected_to_draw_them() {
        assert_eq!(Blocks::shown_by([Some(b"alacritty"), Some(b"alacritty")]), Blocks::Sextant);
        assert_eq!(Blocks::shown_by([Some(b"ssh"), Some(b"xterm-kitty")]), Blocks::Sextant);
        assert_eq!(Blocks::shown_by([Some(b"tmux"), Some(b"screen-256color")]), Blocks::Sextant);
        assert_eq!(Blocks::shown_by([Some(b"ssh"), Some(b"tmux-256color")]), Blocks::Sextant);
        assert_eq!(Blocks::shown_by([Some(b"ssh"), Some(b"xterm-256color")]), Blocks::Half);
        assert_eq!(Blocks::shown_by([Some(b"xterm"), Some(b"xterm-256color")]), Blocks::Half);
        assert_eq!(Blocks::shown_by([Some(b"linux"), Some(b"linux")]), Blocks::Half);
        assert_eq!(Blocks::shown_by([None, None]), Blocks::Half);
    }

    #[test]
    fn detection_prefers_id_then_id_like() {
        assert_eq!(detect(b"cachyos", b"arch").name, "arch");
        assert_eq!(detect(b"endeavouros", b"arch").name, "endeavouros");
        assert_eq!(detect(b"linuxmint", b"ubuntu debian").name, "ubuntu");
        assert_eq!(detect(b"Ubuntu", b"").name, "ubuntu");
        assert_eq!(detect(b"plan9", b"").name, FALLBACK);
        assert_eq!(detect(b"", b"").name, FALLBACK);
    }
}
