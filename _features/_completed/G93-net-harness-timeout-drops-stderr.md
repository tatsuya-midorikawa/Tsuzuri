# G93: `tests/net.mjs` の `execute` が、子プロセスの時間切れのときに標準出力と標準エラーを報告しない

| 項目 | 内容 |
| --- | --- |
| ID | G93 |
| 優先度 | P3（検査の結果は変わらない。停止した検査の原因が、CI のログから分からなくなる） |
| 規模 | S（`tests/net.mjs` の `execute` の数行） |
| 依存 | – |
| 後続 | – |
| 関連 | [G87](../G87-net-pr26-keepalive-flaky-on-linux-x64-ci.md)（調査中に発見。期限超過を再試行する形に変える場合に、同時に必要になる） |
| 状態 | done |
| 起票 | 2026-12-10（バッチトレイン 13 の G87 の手順 1 で発見。G87 の変更は `pr26-keepalive` のプログラムに限ったので、共有の `execute` は分離して起票） |
| 承認 | 不要（検査の報告だけの修正） |
| 主な影響ファイル | `tests/net.mjs` |

## 現状

- `tests/net.mjs` の `execute` は、`spawnSync` に 900 秒の `timeout` を渡し、直後に `assert.ifError(result.error)` を呼ぶ。時間切れのとき、`result.error`（`ETIMEDOUT`）で先に失敗するので、`result.stdout` と `result.stderr` は失敗のメッセージに入らない。
- 停止した検査（待機が終わらないプログラム）は、段階の印を標準エラーに出していても、CI のログには `spawnSync … ETIMEDOUT` だけが残る。
- G87 の作業で、`pr26-keepalive` の旧プログラムが終端を無限に読み続ける場合を、手元（Windows、時間切れを 15 秒にした複製）で確かめた: メッセージは `spawnSync … ETIMEDOUT` だけだった。`pr26-keepalive` は専用の `keepalive` を使う形に変えたが、ほかのプログラムは `execute` のままである。

## 進め方

1. `execute` で、`result.error` があるときも、コマンド・`result.status`・`result.signal`・標準出力・標準エラーをメッセージに含めて失敗させる。
2. 停止するプログラムを短い `timeout` で実行する検査を 1 つ足し、メッセージに標準エラーが入ることを確かめる（時間に依存しない形: 停止は無限の待機で作る）。

## 受け入れ条件

- [x] 時間切れの失敗のメッセージに、子プロセスの標準出力と標準エラーが入っている。
- [x] `node tests/net.mjs <tsuzuri>` の成功する実行の結果が変わらない。

## 対象外

- 900 秒の期限の短縮。
- ほかの `.mjs` の同じ形の関数（必要なら、ここでの形を確かめてから別に判断する）。

## 実装と検証（2026-12-11）

- `tests/net.mjs` の `execute` を更新し、`result.error` 発生時（`ETIMEDOUT`・`ENOENT` 等）および終了コード非 0 時の失敗メッセージに、実行コマンド・`result.status`・`result.signal`・`result.error`・標準出力・標準エラーを出力する構成に変更した。標準出力・標準エラーは `Buffer`・`string`・`null` のいずれでも UTF-8 文字列へ安全に変換する。
- `tests/net.mjs` の `portable` ブロックに決定論的検査 `g93-timeout` を追加した。事前にウォーム実行したバイナリでループバックの `Net.bind` 直後に標準出力（待受ポート番号）と標準エラー（段階識別子）を出力して `Net.accept listener Maybe.None` で無限待機させ、`timeout: 2_000` の `execute` が `ETIMEDOUT`・コマンド・`status`・`signal`・標準出力・標準エラーを含む例外を送出すること、およびタイムアウト後に待受ソケットが閉鎖され孤児プロセスが残存しないことを検証した（あわせて `Buffer` 出力時と `ENOENT` による `null` 出力時も検証）。
- darwin-arm64 で `node scripts/slot.mjs -- cargo build --locked --bin tsuzuri` および `node scripts/slot.mjs -- node tests/net.mjs target/debug/tsuzuri`（全 7 ブロック: `address`・`resolve`・`sockets`・`tzroutine`・`portable`・`alloc`・`runtime`）が通過することを確認した。
