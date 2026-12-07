# G74: CI が `tests/features.mjs` のスイートの約 7 割と WebAssembly simd128・wasm64 の実行を行わない

| 項目 | 内容 |
| --- | --- |
| ID | G74 |
| 優先度 | P2（`features.mjs` だけが確かめる native と WebAssembly（`-O0`／`-O3`）の実行・参照値の照合・`TSUZURI_TEST_WASM_SIMD=1` の経路が、CI で退行を検出しない） |
| 規模 | M |
| 依存 | – |
| 後続 | – |
| 関連 | [G73](_completed/G73-wasm-simd128-mask8x32-any-all-llvm21.md), [D25](_completed/D25-simd-byte-search-memchr-memmem.md), [C16](_completed/C16-vec-extend-from-within-and-word-push.md), [G70](_completed/G70-batch-train-workflow-and-ci-sharding.md) |
| 状態 | todo |
| 起票 | 2026-12-07（バッチトレイン 3 のセルフレビューで、D25 の `bytes_search` と C16 の `vec_extend_words` のスイートがどのワークフローでも実行されず、チケットの「ほかのホストは CI の `features.mjs` で確かめる」が成り立たないことから起票） |
| 承認 | 不要（CI の実行範囲を文書の T3 の説明に合わせる変更。言語・生成コードは変えない） |
| 改善する劣位 | `.github/workflows/` は `tests/features.mjs` のスイートを名前で 1 つずつ実行するが、定義された 109 スイートのうち 33 しか名前がない（2026-12-07 の `main` + バッチトレイン 3。`bytes`・`bytes_search`・`vec_views`・`vec_extend_words`・`bounds_checks`・`simd`・`json`・`string_library` などの 76 スイートはどのワークフローでも実行されない）。`TSUZURI_TEST_WASM_SIMD=1`（WebAssembly simd128 の実行）と wasm64 の実行も CI にない。`AGENTS.md` の T3 は「every suite, every platform」と書いている |
| 主な影響ファイル | `.github/workflows/ci.yml`（`suites` のジョブ）、`.github/workflows/targets.yml`、`tests/features.mjs`、`AGENTS.md`・`README.md`（検証の段の説明） |

## 目的

`tests/features.mjs` のすべてのスイートを CI のどれかのジョブで実行し、WebAssembly simd128（`TSUZURI_TEST_WASM_SIMD=1`）と wasm64 の経路も CI で確かめる。新しいスイートを足したときに CI へ載せ忘れないようにする。

## 現状

- 次の手順で数えた（2026-12-07）: `tests/features.mjs` の最上位のスイートの名前（109 個）と、`.github/workflows/*.yml` の `features.mjs <bin> <suite>` の `<suite>`（33 個）を比べると、76 個がどのワークフローにもない。
- Rust のテスト（`cargo nextest`）は `tests/features.mjs` を呼ばない（`tests/*.rs` の言及はコメントだけ）。`tests/bytes.rs` などの Rust のテストは native と simd128 なしの wasm32 で実行するが、`features.mjs` の参照値（JavaScript・BigInt）との照合、`TSUZURI_TEST_WASM_SIMD=1`、wasm64 は含まない。
- C16・D25 のチケットの検証の記述は、この事実に合わせて「CI の `cargo nextest` で確かめる。`features.mjs` の当該スイートと simd128・wasm64 は手元だけ」に直した（バッチトレイン 3）。

## 仕様（案）

- CI の `suites` のジョブ（`ci.yml`）または `targets.yml` に、`features.mjs` の全スイートを実行する段を足す（時間が長ければスイートの一覧を分けて既存の並列のグループに割り当てる。名前の一覧を手で持たず、`features.mjs` の側でスイートの一覧を出力して全件を回す形が望ましい）。
- SIMD・バイト列のスイート（`simd`・`bytes`・`bytes_search` など）は `TSUZURI_TEST_WASM_SIMD=1` でも実行する。wasm64 は Node.js 24 のあるジョブで実行する（既存の wasm64 の扱いに合わせる）。
- 新しいスイートが CI に載っていないと失敗する検査（`features.mjs` の一覧とワークフローの対応）を、`scripts/check-pr-ready.mjs` か CI の lint に足す。

## テスト計画

- 追加した段で全スイートが通ることを、`ci:full` のラベルの PR で確かめる（失敗するスイートがあれば、原因ごとに別のチケットにする）。
- スイートを 1 つ足してワークフローに載せないとき、上の検査が失敗することを確かめる。

## 受け入れ条件

- [ ] `tests/features.mjs` のすべてのスイートが CI のどれかのジョブで実行される。
- [ ] `TSUZURI_TEST_WASM_SIMD=1` と wasm64 の実行が CI にある。
- [ ] スイートの載せ忘れを検出する検査がある。
- [ ] `AGENTS.md`・`README.md` の検証の段の説明が実際の CI と一致する。

## 対象外

- 各スイートの内容の変更（実行して見つかった失敗は別のチケットで扱う）。
