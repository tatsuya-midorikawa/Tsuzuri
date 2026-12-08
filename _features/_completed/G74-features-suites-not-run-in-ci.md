# G74: CI が `tests/features.mjs` のスイートの約 7 割と WebAssembly simd128・wasm64 の実行を行わない

| 項目 | 内容 |
| --- | --- |
| ID | G74 |
| 優先度 | P2（`features.mjs` だけが確かめる native と WebAssembly（`-O0`／`-O3`）の実行・参照値の照合・`TSUZURI_TEST_WASM_SIMD=1` の経路が、CI で退行を検出しない） |
| 規模 | M |
| 依存 | – |
| 後続 | – |
| 関連 | [G73](G73-wasm-simd128-mask8x32-any-all-llvm21.md), [D25](D25-simd-byte-search-memchr-memmem.md), [C16](C16-vec-extend-from-within-and-word-push.md), [G70](G70-batch-train-workflow-and-ci-sharding.md) |
| 状態 | done |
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

- [x] `tests/features.mjs` のすべてのスイートが CI のどれかのジョブで実行される。
- [x] `TSUZURI_TEST_WASM_SIMD=1` と wasm64 の実行が CI にある。
- [x] スイートの載せ忘れを検出する検査がある。
- [x] `AGENTS.md`・`README.md` の検証の段の説明が実際の CI と一致する。

## 対象外

- 各スイートの内容の変更（実行して見つかった失敗は別のチケットで扱う）。

## 実装と検証（2026-12-08）

### 実装

- `tests/features.mjs`: `suiteNames`・`parseShard`・`selectShard`・`parseFeatureArgs` を公開し、CLI オプション `--list`（定義済みスイート名一覧の出力）および `--shard K/N`（ラウンドロビン分割 `position % N === K - 1`）、複数スイート名の一括指定、未知スイート名・不正シャード指定のエラー終了を実装した。
- `.github/workflows/ci.yml`: `suites` ジョブのマトリクスを `slice: [1, 2, 3, 4]`・`slices: [4]` へ拡張し、全スライス共通ステップとして `node tests/features.mjs target/debug/tsuzuri --shard ${{ matrix.slice }}/${{ matrix.slices }}` を実行することで全 111 スイート（および今後の追加スイート）を手動列挙なしで網羅した。あわせて `slice == 2` に WebAssembly `simd128`（`TSUZURI_TEST_WASM_SIMD=1` による `bytes`・`bytes_search`・`bytes_ascii`・`byte_writer`・`array_bytes`・`vec_extend_words`・`string_library`・`text_class`・`regex`・`regex_text`・`json`・`cbor` 実行、および既存の `simd.mjs`・`wasm_simd.mjs`）と `wasm64`（`wasm_heap.mjs wasm32`・`wasm_heap.mjs wasm64`・`wasm_memory.mjs`・`TSUZURI_TEST_WASM_TARGET=wasm64` による `vec`・`vec_views`・`vec_extend_words`・`bytes`・`bytes_search`・`bytes_ascii`・`byte_writer`・`string_library`・`simd`・`json`、および `wasm64`＋`simd128` 併用）を追加し、既存の単独 `.mjs` スイート群を 4 スライスへ均等配分した。
- `.github/workflows/targets.yml`: macOS ランナー枠を消費しない `linux-arm64`（`group == 'suites'`）にリリースビルドでの `simd.mjs`・`wasm_simd.mjs`・`TSUZURI_TEST_WASM_SIMD=1`・`TSUZURI_TEST_WASM_TARGET=wasm64` 実行を追加し、`wasm_heap.mjs` を明示的な `wasm32`／`wasm64` 指定に変更した。
- `tests/platforms.mjs`・`scripts/check-pr-ready.mjs`・`tests/check_pr_ready.mjs`: ワークフロー横断で `tests/features.mjs` の全スイート網羅・`TSUZURI_TEST_WASM_SIMD=1` 実行・`wasm64` 実行・未知スイート名不在・シャード欠落不在を検査する `checkFeatureSuiteCoverage` と負例の回帰テストを追加し、`tests/features.mjs` 変更時にも `check-pr-ready.mjs` が `tests/platforms.mjs` を選択するよう接続した。
- `AGENTS.md`・`README.md`・`.github/instructions/ci.instructions.md`: T3 および `ci.yml` `suites (1..4)`・`features.mjs`・`platforms.mjs` の記述を実態と一致させた。

### 検証および別チケット分離対象の記録

- `node tests/platforms.mjs`・`node tests/check_pr_ready.mjs`・`node scripts/check-cli-docs.mjs`: 通過。
- `tests/features.mjs` 全 111 スイート実行確認、`TSUZURI_TEST_WASM_SIMD=1` 実行確認、`TSUZURI_TEST_WASM_TARGET=wasm64`・`wasm_heap.mjs both`・`wasm_memory.mjs` 実行確認: Linux x64 / wasm32 / wasm64 経路すべて通過。
- 仕様の「失敗は原因ごとに別のチケットにする」に従い、今回検出した既存不具合 2 件（本チケットの対象外）を記録する:
  1. Windows ホスト限定: `tests/features.mjs` の `bytes` スイート（`inspect` 行 4096・`bytesChecks` 行 5892）が `@llvm.trap()` を固定検査するため、Windows MSVC で `llvm::windows_abi` が置換する `@tz.trap.fail(i32 0)` と不一致になる（Linux・macOS・WebAssembly では通過）。
  2. `tsuzuri test --target wasm64 -O0`: `src/llvm_overflow.rs` の `@tsuzuri_overflow_hit` が `getelementptr inbounds i8, ptr @tsuzuri_overflow_hits, i32 %index` を出力するため、`-O0` の WebAssembly FastISel が `memory64` の `i32.load8_u` に `i32` オペランドを渡す不正バイトコードを生成し `tests/wasm64.mjs` の `test -O0` 段で検証失敗する（`-O3` および `tsuzuri build --target wasm64` は通過）。
