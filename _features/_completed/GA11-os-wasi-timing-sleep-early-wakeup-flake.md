# GA11: `tests/os.mjs` の WASI `timing` 検査が Linux CI で 50 ms 未満の早期起床により不安定に失敗する

| 項目 | 内容 |
| --- | --- |
| ID | GA11 |
| 優先度 | P3（Linux CI の `ci.yml` `suites (2/4)` および `targets.yml` `linux-arm64, suites` で変更と無関係に断続的に失敗し、ジョブの再実行が必要になる） |
| 規模 | S（`src/runtime/os-wasi.c` の `poll_oneoff` スリープループまたは `tests/os.mjs:1968` の計測条件を確認して修正） |
| 依存 | – |
| 後続 | – |
| 関連 | [G96](G96-os-suite-posix-and-wasi-not-run-in-ci.md)（`tests/os.mjs` を CI に組み込んだチケット） |
| 状態 | done（2026-12-13。`src/runtime/os-wasi.c` の `tsuzuri_os_sleep` で開始時の単調クロック `clock_time_get(MONOTONIC)` を記録し、残余ナノ秒で `poll_oneoff` を再試行するループ（`EINTR` 再試行・符号なしオーバーフロー防止・非回復エラー即時返却）を導入して POSIX `nanosleep` と同等の下限待機を保証。`tests/os.mjs` に 20 反復の WASI 短時間スリープ検査および決定的早期起床・`EINTR` 検証を追加） |
| 起票 | 2026-12-12（バッチトレイン 16（PR #297）の CI 検証および `main` ベースライン（`48701270285`）で複数回発生したため分離起票） |
| 承認 | 不要（テストのフレークまたは WASI スリープ下限の不具合修正） |
| 主な影響ファイル | `src/runtime/os-wasi.c`, `tests/os.mjs` |

## 現状

- `tests/os.mjs:1968` の WASI `timing` アサーション `assert.ok(BigInt(timed[0].slice("elapsed:".length)) >= 50_000_000n, timed[0])` が、Linux CI（`linux-x64`・`linux-arm64`）で 50 ms より 0.1〜0.7 ms 短い実測値で断続的に失敗する。
- 確認された発生記録:
  - `main`（`434b917f`、`Tsuzuri CI` run `48701270285`、`suites (2/4)`）: `AssertionError [ERR_ASSERTION]: elapsed:49421114`
  - PR #297（`08710cab`、`Tsuzuri targets` run `48859024873`、`linux-arm64, suites`）: `AssertionError [ERR_ASSERTION]: elapsed:49327004`
  - PR #297（`c33369f1`、`Tsuzuri CI` run `48874783735`、`suites (2/4)`）: `AssertionError [ERR_ASSERTION]: elapsed:49889200`（同一コミットの `--failed` 再実行では通過）
- 原因の見立て: Node.js の WASI preview1 実装の `poll_oneoff`（相対タイムアウト待機）がミリ秒単位のタイマー丸めやクロック差により要求時間よりわずかに早く返却することがあり、`src/runtime/os-wasi.c` の `tsuzuri_os_sleep` が 1 回の `poll_oneoff` で即座に戻ると、単調時計（`clock_time_get`）の差分が `50_000_000 ns` をわずかに下回る。

## 進め方

1. `src/runtime/os-wasi.c` の `tsuzuri_os_sleep` の実装を確認し、`clock_time_get(MONOTONIC)` で期限（`start + duration`）到達まで残余時間で `poll_oneoff` を再待機すべきか（POSIX `nanosleep` と同様の下限保証）、あるいはテスト側の許容条件を見直すべきかを判断する。
2. ランタイム側で下限を保証するなら、`tsuzuri_os_sleep` が常に要求ミリ秒以上経過してから戻ることを `tests/os.mjs` で確認する。

## 受け入れ条件

- [x] Linux CI（`linux-x64`・`linux-arm64`）で `node tests/os.mjs <tsuzuri>` の WASI `timing` アサーションが早期起床で失敗しない。
- [x] ネイティブ（POSIX・Windows）および WASI の `Time.sleep_ms` 契約と矛盾しない。

## 対象外

- Node.js WASI ホスト自身のタイマー精度の引き上げ。
