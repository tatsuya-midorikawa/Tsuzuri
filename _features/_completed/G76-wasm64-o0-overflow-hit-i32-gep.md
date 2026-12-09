# G76: `tsuzuri test --target wasm64 -O0` で `@tsuzuri_overflow_hit` の `i32` GEP が `memory64` 検証に失敗する

| 項目 | 内容 |
| --- | --- |
| ID | G76 |
| 優先度 | P2（`wasm64` ターゲットのデバッグ最適化 `-O0` テストランナー生成コードが WebAssembly モジュール検証で拒否される） |
| 規模 | S |
| 依存 | [G74](G74-features-suites-not-run-in-ci.md) |
| 後続 | – |
| 関連 | [F11](F11-wasm-memory-limit.md), [A23](A23-integer-overflow-intent.md), [G18](G18-bench-coverage.md) |
| 状態 | done |
| 起票 | 2026-12-08（G74 における `wasm64` CI 経路検証時、`tests/wasm64.mjs` の `tsuzuri test --target wasm64 -O0` 段のみが失敗することから分離起票） |
| 承認 | 不要（`wasm64` ポインタ幅に整合する GEP インデックス型へのバグ修正） |
| 改善する劣位 | `src/llvm_overflow.rs` の `@tsuzuri_overflow_hit` が `getelementptr inbounds i8, ptr @tsuzuri_overflow_hits, i32 %index` を出力するため、`wasm64` の `-O0`（FastISel）で `memory64` の `i32.load8_u` に `i32` アドレスオペランドを渡す不正な WebAssembly バイトコードが生成される |
| 主な影響ファイル | `src/llvm_overflow.rs`, `src/llvm.rs`, `tests/wasm64.mjs`, `.github/workflows/ci.yml` |

## 目的

`wasm64` ターゲットの `-O0` においても `@tsuzuri_overflow_hit` が 64-bit アドレス幅に整合する正当な WebAssembly バイトコードを生成し、`tests/wasm64.mjs` 全段を CI で通過させる。

## 現状

- `tsuzuri build --target wasm64`（`-O0` / `-O3`）および `tsuzuri test --target wasm64 -O3` は通過する。
- 一方 `tsuzuri test --target wasm64 -O0` では、オーバーフローカバレッジ記録用ヘルパー `@tsuzuri_overflow_hit`（`src/llvm_overflow.rs`）内の `i32` インデックス `getelementptr` が LLVM WebAssembly FastISel により `i64` ゼロ拡張なしで下降され、`WebAssembly.compile` 検証エラーとなる。

## 仕様（案）

- `src/llvm_overflow.rs` の `@tsuzuri_overflow_hit` で `%index` をポインタ幅（または `zext i32 %index to i64`）へ拡張してから `getelementptr` に渡す。
- 修正後、`.github/workflows/ci.yml` の `wasm64` ステップに `node tests/wasm64.mjs target/debug/tsuzuri` を追加する。

## テスト計画

- `node tests/wasm64.mjs target/debug/tsuzuri` が `-O0`・`-O3` ともに通過することを確認する。

## 受け入れ条件

- [x] `tsuzuri test --target wasm64 -O0` が正当な `memory64` WebAssembly モジュールを生成して通過する。
- [x] `tests/wasm64.mjs` が CI で実行・通過する。

## 対象外

- オーバーフロー検査自体の意味論変更。

## 実装サマリー

- `src/llvm_overflow.rs`・`src/llvm.rs`: LLVM WebAssembly バックエンドの FastISel（`-O0`）は同一基本ブロック内の動的 `getelementptr` オペランド幅をターゲットのポインタ幅（`wasm32` は `i32`、`wasm64` は `i64`）と一致させる必要があるため、`Report::runtime(wasm, memory64)` に `globals.memory64` を渡し、`wasm64` 時のみ `%offset = zext i32 %index to i64` でゼロ拡張した `i64 %offset` を `@tsuzuri_overflow_hit` の `getelementptr` に渡すよう修正した（`wasm32` の出力 IR は不変）。あわせて `wasm32`／`wasm64` 双方の出力 IR を検証する単体テストを追加した。
- `tests/wasm64.mjs`: `-O0`・`-O3` 双方で `--overflow-report` 付き `wasm64` ビルドの `@tsuzuri_overflow_hit`（ヒット地点・未ヒット地点・上限および負値境界）と、オーバーフロー発生テストを含む `tsuzuri test --target wasm64` の報告出力を検証するアサーションを追加した。
- `.github/workflows/ci.yml`: `suites` ジョブ（スライス 3）の `WebAssembly memory64 / wasm64 (G74, G76)` ステップに `node tests/wasm64.mjs target/debug/tsuzuri` を追加した。
