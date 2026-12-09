# G68: `tests/tzroutine_runtime.c` の `preempt_async_values` が、darwin-arm64 の runner で非同期の停止を 1 回も観測せずに失敗する

| 項目 | 内容 |
| --- | --- |
| ID | G68 |
| 優先度 | P2（`main` の `targets (darwin-arm64, suites)` が、直近の 25 回の実行のうち 2 回この検査だけで赤になった。この検査を足した 2026-11-04 以降では、darwin-arm64 の tzroutine の段の 213 回の実行のうち 5 回この検査で失敗し、そのうち 2 回は PR の CI だった（「発生の記録」）。赤い job は AGENTS.md の規則でマージを止める） |
| 規模 | S（検査の前提「6 個の tzroutine のどれかが少なくとも 1 回止められる」を、負荷の高い runner でも成り立つ形にする） |
| 依存 | [TZ10](TZ10-preemption.md) |
| 後続 | – |
| 状態 | done（2026-12-09。停止の観測が 0 回の場合に限り、同一の計算を最大 8 回まで再試行し、値の一致は毎回検査する。試行回数を出力行に含める。末尾の「実装と検証（2026-12-09）」） |
| 起票 | 2026-12-06（[M12](M12-gpu-presentation-to-window.md) の CI を待つ間に、`main` の G63 のマージ（`5ab7c70a`）の `targets.yml` の実行 47623799058 で発見。G63 は tzroutine のランタイムと検査を変えていない） |
| 承認 | 不要（テストだけの修正。ランタイムの動作は変えない） |
| 主な影響ファイル | `tests/tzroutine_runtime.c`（`test_preempt_async_values`）、`tests/tzroutine_runtime.mjs` |

## 現状

- 失敗した 5 回（すべて `TSUZURI_MAXPROCS=4`、`preempt_async_values`。行番号はその時点の `tests/tzroutine_runtime.c`）:
  - 2026-12-06、PR #230 の `42c3d034`、`arch -x86_64` の `tzroutine-x86_64`（Rosetta 2。実行 47633522115、job 146031267261）。
  - 2026-12-06、`main` の `5ab7c70a`、`tzroutine-objc-O3`（実行 47623799058、job 146000579350）。
  - 2026-12-04、`main` の `7db98867`、`tzroutine-guarded`（実行 47373626941、job 145218269150）。
  - 2026-11-29、`main` の `6fc927a2`、`tzroutine-objc-O3`（実行 46208292049、job 141175946254。2877 行）。
  - 2026-11-27、PR #150 の `9ca5a832`、`arch -x86_64` の `tzroutine-x86_64`（実行 45999888714、job 140508771890。2766 行）。

```text
AssertionError [ERR_ASSERTION]: …/tzroutine-objc-O3 preempt_async_values {"TSUZURI_MAXPROCS":"4"}
tests/tzroutine_runtime.c:3748: check failed: atomic_load(&tzr_async.yielded) > before
```

- `test_preempt_async_values` は、レジスターに値を持ち続ける 4,000 万回のループ（`async_mix`）を 6 個の tzroutine で回し、結果が主スレッドの計算と一致することを確かめた後、`tzr_async.yielded` が増えたこと（少なくとも 1 回、非同期に止められたこと）を求める。値の一致の検査は、止められたカーネルがあって初めて意味を持つ（コメントのとおり）。
- ループの長さは固定で、止める側（sysmon の時間切れと信号）の時刻とは無関係に終わる。runner が遅い・混んでいると、ループが短く見えるのではなく、信号が安全な区間に届く前に各 tzroutine が終わる組み合わせがありうる。値の一致の検査は 5 回とも通っている（失敗は最後の `CHECK` だけ）。

### 発生の記録（2026-12-06 の追記）

`targets.yml` の 2026-11-04（この検査を足した `c4ead01c`）以降の実行を GitHub Actions の API で数えた。darwin-arm64 の job で tzroutine の段（`tzroutine, Channel and select`）が成功か失敗で終わったのは 213 回で、job の名前は `targets (darwin-arm64)` が 36 回、`targets (darwin-arm64, suites)` が 177 回である（再実行の 16 回を含む）。段が失敗した 6 回のログを読んだ。

- この検査の失敗は 5 回（約 2.3%）である。残る 1 回は別の検査で、2026-11-24 の PR の実行 45341178686 の `pseudo_reenters_runtime`（`TSUZURI_MAXPROCS=1`、`tsuzuri_tz_chan_send(c, &i, 1) == TZR_OK`）だった。
- build ごとには、`tzroutine-objc-O3` が 2 回、`arch -x86_64` の `tzroutine-x86_64`（Rosetta 2）が 2 回、`tzroutine-guarded` が 1 回である。arm64 のネイティブの build に限らず、Rosetta 2 で動かす x86_64 の build でも起きている。

## 進め方

1. 止められた回数が 0 のときだけ、同じ計算を上限付きで繰り返す（例: 最大 8 回、毎回結果の一致を確かめる）。上限まで 0 なら今のとおり失敗にする。ループの長さを延ばすだけの修正は、遅い runner での実行時間を増やすので採らない。
2. 繰り返した回数を出力の行に足し、CI の記録から頻度を読めるようにする。
3. `node tests/tzroutine_runtime.mjs target/release/tsuzuri` を macOS で、負荷をかけた状態（ほかのビルドと並行）で複数回通す。

## 受け入れ条件

- [x] 止められた回数が 0 の回があっても、上限までに止められれば成功し、値の一致の検査は毎回行う。
- [ ] `targets (darwin-arm64, suites)` の `main` の実行で、この検査による失敗がなくなる（起票後 20 回で確かめる）。（完了の時点では観測できない。マージ後の `main` の通常の実行で観測する。`(attempt N of 8)` で N が 2 以上の行は再試行の頻度の記録であり、失敗ではない。上限の 8 回まで停止が 0 回で失敗した場合は、新しいチケットにする）

## 実装と検証（2026-12-09）

### 実装

- `tests/tzroutine_runtime.c` の `test_preempt_async_values`: 6 個の tzroutine の起動、合流、値の照合、`tzr_async.yielded` の増分の取得を 1 回の試行とし、増分が 0 の場合に限り最大 8 回（`ATTEMPTS`）まで再試行する。値の照合（整数 2 語と浮動小数点 2 語のビット一致）は試行ごとに実行する。8 回とも増分が 0 の場合は `CHECK(stops > 0)` で従来どおり失敗する。ループの長さ（4,000 万回）は変更していない。
- 出力行は `preempt async values: <停止回数> stops (attempt <試行回数> of 8)` である。停止回数は、成功した試行の増分である。
- `tests/tzroutine_runtime.mjs` の `execute`: 標準出力に `(attempt N of M)`（N が 2 以上）の行がある場合、プログラム、引数、環境変数とともにその行を出力する。全 build（`-O0`・`-O3`、`tzroutine-guarded`、`tzroutine-x86_64`、`tzroutine-objc-*`、sanitizer）に共通の 1 箇所であり、CI の記録を `attempt` で検索すれば再試行の頻度が分かる。1 回目で停止を観測した実行は、従来どおり何も出力しない。
- ランタイム（`src/runtime/`）は変更していない。

### 検証（darwin-arm64、10 コア、Apple clang 21.0.0）

- `node tests/tzroutine_runtime.mjs` を 2 回実行し、2 回とも `tzroutine runtime: 1038 runs passed` だった（2 回目は、ほかのセッションのビルドと並行で、load average が 100 を超えていた）。再試行の行は出力されなかった。
- 再試行の経路の確認（`target/scratch/` に置いた複製を一時的に書き換えた。リポジトリのファイルには残していない）:
  - 1・2 回目の増分を 0 とみなす複製: `preempt async values: 15 stops (attempt 3 of 8)` を出力して成功した。
  - 増分を常に 0 とみなす複製: 8 回の試行の後、`check failed: stops > 0` で終了コード 1 になった（`-O3`、`TSUZURI_MAXPROCS=4` で 1.8 秒）。
  - `.mjs` の正規表現は、`(attempt 3 of 8)` と `(attempt 10 of 12)` の行に一致し、`(attempt 1 of 8)`、`not built`、`Phase 1 only (SME)` の行には一致しない。
- 負荷下の反復: `yes > /dev/null` を 20 個並行させた状態で、`-O3`、`-O3 -DTZR_OBJC_POOLS`、`-O2 -DTZ_STACK_GUARD` の各 build の `preempt_async_values`（`TSUZURI_MAXPROCS=4`）を 40 回ずつ、合計 120 回実行した。120 回とも 1 回目の試行で停止を観測した。停止が 0 回の試行は、手元では再現していない。
- `-O1 -g -fsanitize=address,undefined` の build と `-O0` の build でも、この検査は 1 回目の試行で成功した。
- 未検証: `arch -x86_64` の `tzroutine-x86_64` は、この機械に Rosetta 2 がないため実行していない（`-arch x86_64 -O2` のコンパイルは `-Werror` で成功した）。Linux と Windows は CI で検証する（Windows と ThreadSanitizer の build はこの検査を含まない）。
