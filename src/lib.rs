//! macho's internals, split from the binary so tests can run with std. This is not a
//! stable API.
//!
//! Nothing here links std or libc: `sys` talks to the kernel directly, and the binary
//! supplies the process entry point, allocator and panic handler.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod bump;
#[cfg(test)]
mod draw;
mod info;
mod logo;
mod num;
mod render;
pub mod sys;
mod term;

use alloc::vec::Vec;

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
/// status. A closed pipe (`macho | head`) ends the process by SIGPIPE, as for a C tool.
pub fn run<'a>(mut args: impl Iterator<Item = &'a [u8]>) -> i32 {
    let mut forced_logo = None;
    while let Some(arg) = args.next() {
        match arg {
            b"-l" | b"--logo" => match args.next() {
                Some(name) => forced_logo = Some(name),
                None => return fail(&[b"--logo needs a name (see --list-logos)"]),
            },
            b"--list-logos" => {
                let mut names = Vec::new();
                for name in logo::names() {
                    names.extend_from_slice(name.as_bytes());
                    names.push(b'\n');
                }
                sys::write_all(1, &names);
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
                None => return fail(&[b"unknown argument '", arg, b"' (try --help)"]),
            },
        }
    }

    // A logo that does not exist is refused before anything is read for it.
    let forced_logo = match forced_logo.map(|name| logo::by_name(name).ok_or(name)) {
        Some(Err(name)) => return fail(&[b"unknown logo '", name, b"' (try --list-logos)"]),
        Some(Ok(logo)) => Some(logo),
        None => None,
    };
    let sys = info::System::gather();
    let logo = forced_logo.unwrap_or_else(|| logo::detect(sys.os_id, sys.os_id_like));
    let color = sys::var("NO_COLOR").is_none_or(<[u8]>::is_empty);
    render::print(1, &sys, logo, color);
    SUCCESS
}

/// Reports an error, whose parts are written as they are: an argument need not be UTF-8.
fn fail(msg: &[&[u8]]) -> i32 {
    sys::write_all(2, &[b"macho: ", &msg.concat()[..], b"\n"].concat());
    FAILURE
}
