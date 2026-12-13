---
description: 'Benchmark report synchronization: always include benchmarks/algorithm suites (9 languages x 5 metrics) when updating benchmarks/results.html and benchmarks/results.md.'
applyTo: 'benchmarks/**'
---
## Benchmark report synchronization (`benchmarks/algorithm`)

- Whenever updating or regenerating [benchmarks/results.md](../../benchmarks/results.md) or [benchmarks/results.html](../../benchmarks/results.html), include every benchmark suite under [benchmarks/algorithm/](../../benchmarks/algorithm/) (run via `node benchmarks/run-algorithm.mjs target/release/tsuzuri --metrics target/perf/latest-algorithm`).
- Reflect all 9 languages (`Tsuzuri`, `C`, `C++`, `Rust`, `Go`, `Zig`, `C#`, `JavaScript`, `Python`) and all 5 evaluation dimensions (`処理速度`, `メモリ`, `SLOC`, `ビルド速度`, `バイナリサイズ`) in both `benchmarks/results.md` and `benchmarks/results.html` (`WORKLOADS` `suite: "algorithm"` and `ALGO_DATA` `#sec-algo`), as well as [benchmarks/algorithm/README.md](../../benchmarks/algorithm/README.md).
