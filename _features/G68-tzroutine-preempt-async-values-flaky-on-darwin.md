# G68: `tests/tzroutine_runtime.c` の `preempt_async_values` が、darwin-arm64 の runner で非同期の停止を 1 回も観測せずに失敗する

| 項目 | 内容 |
| --- | --- |
| ID | G68 |
| 優先度 | P2（`main` の `targets (darwin-arm64, suites)` が、直近の 25 回の実行のうち 2 回この検査だけで赤になった。PR の CI でも同じ job が赤になりうる。赤い job は AGENTS.md の規則でマージを止める） |
| 規模 | S（検査の前提「6 個の tzroutine のどれかが少なくとも 1 回止められる」を、負荷の高い runner でも成り立つ形にする） |
| 依存 | [TZ10](_completed/TZ10-preemption.md) |
| 後続 | – |
| 状態 | todo |
| 起票 | 2026-12-06（[M12](_completed/M12-gpu-presentation-to-window.md) の CI を待つ間に、`main` の G63 のマージ（`5ab7c70a`）の `targets.yml` の実行 47623799058 で発見。G63 は tzroutine のランタイムと検査を変えていない） |
| 承認 | 不要（テストだけの修正。ランタイムの動作は変えない） |
| 主な影響ファイル | `tests/tzroutine_runtime.c`（`test_preempt_async_values`）、`tests/tzroutine_runtime.mjs` |

## 現状

- 失敗した 2 回（どちらも `TSUZURI_MAXPROCS=4`、`preempt_async_values`）:
  - 2026-12-06、`main` の `5ab7c70a`、`tzroutine-objc-O3`（実行 47623799058、job 146000579350）。
  - 2026-12-04、`main` の `7db98867`、`tzroutine-guarded`。

```text
AssertionError [ERR_ASSERTION]: …/tzroutine-objc-O3 preempt_async_values {"TSUZURI_MAXPROCS":"4"}
tests/tzroutine_runtime.c:3748: check failed: atomic_load(&tzr_async.yielded) > before
```

- `test_preempt_async_values` は、レジスターに値を持ち続ける 4,000 万回のループ（`async_mix`）を 6 個の tzroutine で回し、結果が主スレッドの計算と一致することを確かめた後、`tzr_async.yielded` が増えたこと（少なくとも 1 回、非同期に止められたこと）を求める。値の一致の検査は、止められたカーネルがあって初めて意味を持つ（コメントのとおり）。
- ループの長さは固定で、止める側（sysmon の時間切れと信号）の時刻とは無関係に終わる。runner が遅い・混んでいると、ループが短く見えるのではなく、信号が安全な区間に届く前に各 tzroutine が終わる組み合わせがありうる。値の一致の検査は 2 回とも通っている（失敗は最後の `CHECK` だけ）。

## 進め方

1. 止められた回数が 0 のときだけ、同じ計算を上限付きで繰り返す（例: 最大 8 回、毎回結果の一致を確かめる）。上限まで 0 なら今のとおり失敗にする。ループの長さを延ばすだけの修正は、遅い runner での実行時間を増やすので採らない。
2. 繰り返した回数を出力の行に足し、CI の記録から頻度を読めるようにする。
3. `node tests/tzroutine_runtime.mjs target/release/tsuzuri` を macOS で、負荷をかけた状態（ほかのビルドと並行）で複数回通す。

## 受け入れ条件

- [ ] 止められた回数が 0 の回があっても、上限までに止められれば成功し、値の一致の検査は毎回行う。
- [ ] `targets (darwin-arm64, suites)` の `main` の実行で、この検査による失敗がなくなる（起票後 20 回で確かめる）。
