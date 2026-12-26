//! The macho binary: the process entry point and panic handler around [`macho::run`].
//! build.rs links it without libc's startup files (see `rt`).

// `test = false` keeps it out of `cargo test`, but `clippy --all-targets` still checks
// it as a test, with std.
#![cfg_attr(not(test), no_std)]
#![cfg_attr(not(test), no_main)]

#[cfg(not(test))]
mod rt;
