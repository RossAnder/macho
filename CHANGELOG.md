# Changelog

Notable changes to macho, following [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)
and [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- System fetch: user and host, OS, kernel, uptime, packages (pacman, dpkg, apk, xbps,
  flatpak, nix), shell, window manager, terminal, CPU and memory, read without
  spawning processes.
- On Arm, where the kernel gives no CPU model, the cores are named from their codes,
  such as `Neoverse N1` or `Cortex-A55 + Cortex-A76`.
- Pixel logos in the terminal's own palette, lit from the top left and shaded with
  checkerboard dither, chosen from `os-release` `ID`/`ID_LIKE` or with `--logo`, and
  listed with `--list-logos`. None is wider than 36 columns, which leaves room for the
  text beside it in an 80-column terminal. They are drawn with sextants, six pixels to a
  cell, in tmux and in terminals known to draw those themselves, and with half blocks in
  any other.
- In a terminal, a line too long for the space beside the logo continues below itself
  there, rather than running into the logo.
- `NO_COLOR` support.
- An Arch package, in `packaging/macho-git`.
- A static binary that links neither the standard library nor libc, for x86-64 and
  aarch64 Linux. On x86-64 it is 45 KB (2026-12-28, `cargo build --release`): the drawn
  logos are coded as pieces of text they share, one block of memory stands in for an
  allocator, and a release build reports a panic without its message.
- Logos are drawn with as few colour changes as their pixels allow, swapping a glyph for
  its inverse instead of switching colours.
- Package databases of any size are counted quickly: a large dpkg, apk or xbps
  database is mapped and searched in place rather than read through a buffer, which
  cuts a fetch over a 3.5 MB dpkg status file from 1.7 ms to 0.3 ms.
- dpkg counts every installed package, including those on hold.
- A fetch is put together in one buffer and written with one `write`, and the probes
  work on bytes, without allocating or checking UTF-8.

[Unreleased]: https://github.com/RossAnder/macho/commits/master
