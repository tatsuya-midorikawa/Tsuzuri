---
description: "Use when updating or regenerating benchmark reports (benchmarks/results.html, benchmarks/results.md, docs/benchmarks.md) or adding/modifying benchmarks under benchmarks/."
applyTo: ["benchmarks/**", "docs/benchmarks.md", "docs/benchmarks-data/**"]
---
# Benchmark reporting and `benchmarks/algorithm` synchronization

When refreshing benchmark snapshots or updating [benchmarks/results.md](../../benchmarks/results.md) and [benchmarks/results.html](../../benchmarks/results.html):

- **Include every suite under [benchmarks/algorithm/](../../benchmarks/algorithm/)** (for example `deflate`) as a required target of both [benchmarks/results.md](../../benchmarks/results.md) and [benchmarks/results.html](../../benchmarks/results.html). Run [benchmarks/run-algorithm.mjs](../../benchmarks/run-algorithm.mjs) with the command in the regeneration section of [benchmarks/results.md](../../benchmarks/results.md), which pins `TSUZURI_ZIG`, alongside the other runners listed there.
- **Keep all 5 evaluation dimensions and all 9 languages synchronized**:
  - Languages: `Tsuzuri`, `C`, `C++`, `Rust`, `Go`, `Zig`, `C#`, `JavaScript`, `Python`.
  - Dimensions: `処理速度` (wall-time median & MiB/s), `メモリ` (peak RSS MiB), `SLOC` (`core` library SLOC and `total` SLOC from [benchmarks/algorithm/sloc.mjs](../../benchmarks/algorithm/sloc.mjs)), `ビルド速度` (`-O3` and `-O0` ms), and `バイナリサイズ` (executable/artifact size, stripped size, and code section size).
- **In [benchmarks/results.html](../../benchmarks/results.html)**, update both:
  1. `WORKLOADS` (`suite: "algorithm"`) so Head-to-Head cards (`#sec-overview`), 1-on-1 diverging speedup comparison (`#sec-h2h`), and multi-language bar explorer (`#sec-explorer`) include every `benchmarks/algorithm` workload; and
  2. `ALGO_SUITES` (`#sec-algo`) so the interactive 5-dimension (`処理速度` / `メモリ` / `SLOC` / `ビルド速度` / `バイナリサイズ`) charts and scatter plot stay in sync with [benchmarks/results.md](../../benchmarks/results.md) and [benchmarks/algorithm/README.md](../../benchmarks/algorithm/README.md).
- **Follow the recording rules in [docs/benchmarks.md](../../docs/benchmarks.md#記録の規約)** for any newly measured values: rules 1–2 for compiler commit/source identifiers, version, SHA-256, `toolchain info`, host, `uptime`, and raw data paths, and rule 4 (the ranges of three independent trials must not overlap) before you state a ranking or a ratio.
- **When adding a new benchmark `<name>` under [benchmarks/algorithm/](../../benchmarks/algorithm/)**, register it in [benchmarks/algorithm/run.mjs](../../benchmarks/algorithm/run.mjs), verify boundary cases and `schema: 1` JSONL records via [tests/benchmark_algorithm.mjs](../../tests/benchmark_algorithm.mjs), and reflect its 9-language × 5-dimension results in [benchmarks/algorithm/README.md](../../benchmarks/algorithm/README.md), [benchmarks/results.md](../../benchmarks/results.md), and [benchmarks/results.html](../../benchmarks/results.html).
