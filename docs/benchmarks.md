# Benchmarks

Wall-clock time to print one fetch, from `scripts/bench.sh` on 2026-12-02. Each
tool runs with its default configuration and its output discarded; the second
fastfetch row limits it to the fields macho prints, for a like-for-like comparison.

- **Machine:** AMD Ryzen 7 3700X 8-Core Processor, 16 threads, governor `powersave`
- **System:** Arch Linux, Linux 7.3.6-3-cachyos
- **Method:** `hyperfine --shell=none --warmup 20 --min-runs 50`
- **Versions:** macho 0.1.0 (release build), fastfetch 2.72.0, microfetch 1.2.3, macchina 6.4.0, pfetch, neofetch 7.1.0

| Tool | Mean [ms] | Min [ms] | Relative | Instructions |
|:---|---:|---:|---:|---:|
| **macho** | 0.15 ± 0.02 | 0.13 | 1.0× | 0.03 M |
| microfetch | 0.16 ± 0.02 | 0.14 | 1.1× | 0.04 M |
| macchina | 27.2 ± 0.5 | 26.2 | 179.5× | 196.70 M |
| fastfetch (macho's fields) | 43.1 ± 0.5 | 42.4 | 284.6× | 92.24 M |
| fastfetch | 46.6 ± 0.6 | 45.7 | 307.6× | 100.75 M |
| pfetch | 65.5 ± 0.5 | 64.6 | 431.8× | 249.60 M |
| neofetch | 180.3 ± 1.1 | 178.4 | 1189.4× | 513.65 M |

Timings move with the machine, the package count and the page cache, so read the
ratios rather than the absolutes; instructions retired (from perf counters, where
hyperfine can read them) barely move between runs. Run `scripts/bench.sh` for your own.
