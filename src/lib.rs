//! macho's internals, split from the binary so tests can run with std. This is not a
//! stable API.
//!
//! Nothing here links std, `alloc` or libc: `sys` talks to the kernel directly, `arena`
//! hands out memory, and the binary supplies the process entry point and panic handler.

#![cfg_attr(not(test), no_std)]

#[cfg(test)]
extern crate alloc;

pub mod arena;
#[cfg(test)]
mod draw;
mod info;
mod logo;
mod num;
mod output;
mod render;
pub mod sys;
mod term;
mod wrap;

use arena::Arena;
use output::Output;

const SUCCESS: i32 = 0;
const FAILURE: i32 = 1;

const HELP: &str = "\
macho — a small, fast system fetch

usage: macho [options]

  -l, --logo <name>   use a specific logo (see --list-logos)
      --list-logos    print the available logos
  -h, --help          show this help
  -V, --version       show the version

Colour is disabled when NO_COLOR is set.
";

/// Runs macho with its arguments (not including the program name) and returns the exit
/// status. `arena` holds what a fetch reads, and then its text. A closed pipe
/// (`macho | head`) ends the process by SIGPIPE, as for a C tool.
pub fn run<'a>(mut args: impl Iterator<Item = &'a [u8]>, arena: &mut Arena) -> i32 {
    let mut forced_logo = None;
    while let Some(arg) = args.next() {
        match arg {
            b"-l" | b"--logo" => match args.next() {
                Some(name) => forced_logo = Some(name),
                None => return fail(arena, &[b"--logo needs a name (see --list-logos)"]),
            },
            b"--list-logos" => {
                let mut out = Output::new(1, arena.scratch(usize::MAX));
                for name in logo::names() {
                    out.push(name.as_bytes());
                    out.push(b"\n");
                }
                out.flush();
                return SUCCESS;
            }
            b"-h" | b"--help" => {
                sys::write_all(1, HELP.as_bytes());
                return SUCCESS;
            }
            b"-V" | b"--version" => {
                sys::write_all(1, concat!("macho ", env!("CARGO_PKG_VERSION"), "\n").as_bytes());
                return SUCCESS;
            }
            _ => match arg.strip_prefix(b"--logo=") {
                Some(name) => forced_logo = Some(name),
                None => return fail(arena, &[b"unknown argument '", arg, b"' (try --help)"]),
            },
        }
    }

    // A logo that does not exist is refused before anything is read for it.
    let forced_logo = match forced_logo.map(|name| logo::by_name(name).ok_or(name)) {
        Some(Err(name)) => return fail(arena, &[b"unknown logo '", name, b"' (try --list-logos)"]),
        Some(Ok(logo)) => Some(logo),
        None => None,
    };
    let sys = info::System::gather(arena);
    let logo = forced_logo.unwrap_or_else(|| logo::detect(sys.os_id, sys.os_id_like));
    let color = sys::var("NO_COLOR").is_none_or(<[u8]>::is_empty);
    let mut out = Output::new(1, arena.scratch(usize::MAX));
    let blocks = logo::Blocks::shown_by([sys.terminal, sys::var("TERM")]);
    render::compose(&mut out, &sys, logo, blocks, color, sys::columns(1));
    out.flush();
    SUCCESS
}

/// Reports an error, whose parts are written as they are: an argument need not be UTF-8.
fn fail(arena: &mut Arena, msg: &[&[u8]]) -> i32 {
    let mut out = Output::new(2, arena.scratch(usize::MAX));
    out.push(b"macho: ");
    msg.iter().for_each(|part| out.push(part));
    out.push(b"\n");
    out.flush();
    FAILURE
}
