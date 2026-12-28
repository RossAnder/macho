//! Draws every logo at compile time, coloured and plain, as whole rows of a fetch. The
//! art never changes between runs, so macho copies it out of the binary instead of
//! drawing it on every start. The drawing code is the real one, compiled into this
//! script from `src/`.
//!
//! The rows repeat themselves a great deal, so they are stored as codes, a byte each, for
//! pieces of text that all of them share: a sixth of the size, and as quick to copy out.
//!
//! It also passes the link flags for macho's own runtime (see `src/rt.rs`) here rather
//! than in `.cargo/config.toml`, which `cargo install` ignores.

extern crate alloc;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::path::PathBuf;

#[allow(dead_code)]
#[path = "src/term.rs"]
mod term;

#[allow(dead_code)]
#[path = "src/logo.rs"]
mod logo;

#[path = "src/draw.rs"]
mod draw;

/// The text in a piece, whose last byte is its length: a piece is copied whole, 16 bytes
/// at a time, whatever it holds.
const PIECE_TEXT: usize = 15;

/// The code that ends a row, which is never a piece's.
const END_OF_ROW: u8 = u8::MAX;

/// A logo's lines as rows of a fetch, each on a new line at the margin, split into escape
/// sequences and characters.
fn rows(art: &draw::Art) -> Vec<Vec<String>> {
    (0..art.lines.len())
        .filter_map(|i| art.lines.line(i))
        .map(|line| {
            let mut row = Vec::new();
            let mut rest = &["\n", logo::MARGIN, line].concat()[..];
            while let Some(c) = rest.chars().next() {
                let len =
                    if c == '\x1b' { rest.find('m').expect("an SGR sequence") + 1 } else { c.len_utf8() };
                row.push(rest[..len].to_owned());
                rest = &rest[len..];
            }
            row
        })
        .collect()
}

/// Joins the pair of neighbours that occurs most often into one piece, over and over
/// (byte pair encoding), and leaves `rows` at the point where they and the pieces they
/// use take the least room.
fn join_pieces(rows: &mut Vec<Vec<String>>) {
    let size = |rows: &[Vec<String>]| {
        let pieces: BTreeSet<&String> = rows.iter().flatten().collect();
        let codes: usize = rows.iter().map(Vec::len).sum();
        (pieces.len() <= usize::from(END_OF_ROW)).then_some(codes + pieces.len() * (PIECE_TEXT + 1))
    };
    let mut joined = rows.clone();
    loop {
        let mut pairs = BTreeMap::new();
        for pair in joined.iter().flat_map(|row| row.windows(2)) {
            if pair[0].len() + pair[1].len() <= PIECE_TEXT {
                *pairs.entry((pair[0].clone(), pair[1].clone())).or_insert(0) += 1;
            }
        }
        let Some(((a, b), _)) = pairs.into_iter().filter(|&(_, n)| n > 1).max_by_key(|&(_, n)| n) else {
            return;
        };
        for row in &mut joined {
            let mut i = 1;
            while i < row.len() {
                if row[i - 1] == a && row[i] == b {
                    row[i - 1] += &b;
                    row.remove(i);
                }
                i += 1;
            }
        }
        if size(&joined).is_some_and(|new| size(rows).is_none_or(|old| new < old)) {
            rows.clone_from(&joined);
        }
    }
}

/// Every logo drawn with `blocks`: the pieces, and each logo's width, number of rows, and
/// rows in colour and plain, in the order of `LOGOS`.
fn drawn(blocks: logo::Blocks) -> String {
    let art: Vec<_> =
        logo::LOGOS.iter().flat_map(|l| [true, false].map(|color| l.render(blocks, color))).collect();
    let mut all: Vec<_> = art.iter().flat_map(rows).collect();
    join_pieces(&mut all);

    let pieces: BTreeSet<&String> = all.iter().flatten().collect();
    assert!(pieces.len() <= usize::from(END_OF_ROW), "the logos use too many colour pairs to code in a byte");
    let code = |piece| pieces.iter().position(|&p| p == piece).expect("every piece is listed") as u8;
    let mut rows = all.iter().map(|row| row.iter().map(code).chain([END_OF_ROW]).collect::<Vec<u8>>());

    let mut src = String::from("Drawn { pieces: &[\n");
    for piece in &pieces {
        let mut bytes = [0; PIECE_TEXT + 1];
        bytes[..piece.len()].copy_from_slice(piece.as_bytes());
        bytes[PIECE_TEXT] = piece.len() as u8;
        let _ = writeln!(src, "    {bytes:?}, // {piece:?}");
    }
    src.push_str("], logos: &[\n");
    for (l, art) in logo::LOGOS.iter().zip(art.chunks(2)) {
        let height = art[0].lines.len();
        let [color, plain] = [(); 2].map(|()| rows.by_ref().take(height).flatten().collect::<Vec<u8>>());
        let _ = writeln!(
            src,
            "    DrawnLogo {{ width: {}, height: {height}, color: &{color:?}, plain: &{plain:?} }}, // {}",
            art[0].width, l.name,
        );
    }
    src + "] },\n"
}

fn main() {
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR")).join("art.rs");
    // What `src/render.rs` calls `DRAWN`.
    let src = logo::Blocks::ALL.map(drawn).concat();
    std::fs::write(out, format!("[\n{src}]\n")).expect("OUT_DIR is writable");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        // rustc links musl's own crt1.o into musl targets, and its `_start` clashes with ours.
        if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("musl") {
            println!(
                "cargo::error=macho needs no libc, so build it for the gnu target (drop `--target {}`); the binary is static either way",
                std::env::var("TARGET").unwrap_or_default()
            );
        }
        for arg in ["-nostartfiles", "-nostdlib", "-static"] {
            println!("cargo::rustc-link-arg-bins={arg}");
        }
        // Fewer segments for the kernel to map at each start, and fewer first touches
        // to fault in. Nothing here applies RELRO (that is the loader's job, or libc's),
        // and code kept apart from constants only pads the file. Then two parts that nothing
        // reads: an ID to match the binary with debug files, and an index for unwinding.
        // Every linker takes all four.
        for arg in
            ["-Wl,-z,norelro", "-Wl,-z,noseparate-code", "-Wl,--build-id=none", "-Wl,--no-eh-frame-hdr"]
        {
            println!("cargo::rustc-link-arg-bins={arg}");
        }
    }
    // The art is drawn, so the crate can leave the bitmaps out (see `src/logo.rs`).
    println!("cargo::rustc-cfg=prerendered");
    for path in ["build.rs", "logos", "src/draw.rs", "src/logo.rs", "src/term.rs"] {
        println!("cargo::rerun-if-changed={path}");
    }
}
