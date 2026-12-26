# Benchmarks

Wall-clock time to print one fetch, from `scripts/bench.sh` on 2026-12-26. Each
tool runs with its default configuration and its output discarded; the second
fastfetch row limits it to the fields macho prints, for a like-for-like comparison.

- **Machine:** AMD Ryzen 7 3700X 8-Core Processor, 16 threads, governor `powersave`
- **System:** Arch Linux, Linux 7.4.0-5-cachyos
- **Method:** `hyperfine --shell=none --warmup 20 --min-runs 50`
- **Versions:** macho 0.1.0 (release build), fastfetch 2.73.1, microfetch 1.2.3, macchina 6.4.0, pfetch, neofetch 7.1.0

| Tool | Mean [ms] | Min [ms] | Relative | Instructions |
|:---|---:|---:|---:|---:|
| **macho** | 0.17 ± 0.01 | 0.14 | 1.0× | 0.03 M |
| microfetch | 0.18 ± 0.01 | 0.14 | 1.1× | 0.04 M |
| macchina | 29.2 ± 0.7 | 28.1 | 175.0× | 217.27 M |
| fastfetch (macho's fields) | 43.9 ± 0.6 | 43.0 | 263.5× | 92.65 M |
| fastfetch | 47.2 ± 0.5 | 46.3 | 283.0× | 101.20 M |
| pfetch | 66.5 ± 0.5 | 65.8 | 399.0× | 251.86 M |
| neofetch | 180.0 ± 1.0 | 177.0 | 1079.0× | 512.53 M |

Timings move with the machine, the package count and the page cache, so read the
ratios rather than the absolutes; instructions retired (from perf counters, where
hyperfine can read them) barely move between runs. Run `scripts/bench.sh` for your own.
