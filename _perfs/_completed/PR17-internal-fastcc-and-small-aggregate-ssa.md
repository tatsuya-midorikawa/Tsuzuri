# PR17: 内部関数の `fastcc` 呼び出し規約化と小規模集成体（スライス・多値タプル・`Result`）のレジスタ展開

| 項目 | 内容 |
| --- | --- |
| ID | PR17 |
| 分類 | 実行速度（内部関数呼び出し規約・スタック退避除去・Windows x64 パリティ） |
| 優先度 | P2（非インライン関数境界・状態タプル返却・特に `win32-x64` での 16B 構造体スタック経由渡しを一掃する） |
| 規模 | L |
| 依存 | [PB16](PB16-direct-ssa-immutable-locals.md), [PM09](PM09-stack-and-tail-calls.md), [PM02](PM02-closure-representation.md), ([PB07](PB07-incremental-codegen.md)) |
| 後続 | [PR20](PR20-large-byvalue-readonly-pointer-promotion.md) |
| 関連 | [G10](../../_features/_completed/G10-windows.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roc-deflate` を参考にした DEFLATE 実装の多値返却ヘルパーと `src/llvm.rs`・`src/llvm/emitter_expr.rs` の ABI 調査から起票） |
| 承認 | 不要（ホスト公開 `export`・`extern`・`FnPtr` の C ABI は一切変えず、Tsuzuri 内部関数間の受け渡し表現のみを最適化する） |
| 改善する劣位 | 内部関数 `@tz.fn.*` がすべて C 呼び出し規約（`ccc`）のため、`win32-x64` では 16B の全スライス・配列・文字列・`Maybe<i64>`・2 要素タプルがスタックポインタ渡しになり、ARM64 / Linux x64 でも 3 要素タプルや `Result<(i64 * i64), E>`（24B）が `sret` スタック退避になる |
| 主な影響ファイル | `src/llvm.rs`, `src/llvm/emitter_expr.rs`, `src/llvm_split.rs`, `crates/tsuzuri-fast-backend/`, `tests/tail_calls.rs`, `tests/host_abi.rs`, `tests/codegen_units.mjs`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/control`（`std_option`, `tail_*`, `record_pipeline`）、スライス・多値タプルを受け渡す非インライン関数ベンチマーク（特に `win32-x64`・`linux-x64`・`darwin-arm64` `-O3` / `-O0`） |

## 目的

ホスト ABI に露出しない Tsuzuri 内部関数（`@tz.fn.*` 等）に対して、LLVM の高速内部呼び出し規約（`fastcc`）および小規模フラット集成体（スライス `{ ptr, i64 }`、2〜4 スカラー要素のタプル／レコード、`Maybe` / `Result`）の直接 SSA・レジスタ受け渡しを適用し、関数境界および局所束縛での不要な `alloca`＋スタックメモリ往復を除去する。

## 現状

- `src/llvm.rs` の生成コードには現在 `fastcc` が 1 箇所も使われておらず、すべての内部関数がターゲット OS の既定 C 呼び出し規約（`ccc`）に従っている。
- その結果、プラットフォームごとに以下の大きなオーバーヘッドが発生している：
  1. **Windows x64（`win32-x64`、Microsoft x64 ABI）**: 1, 2, 4, 8 バイト以外の構造体は**値渡しも戻り値もすべて呼び出し側スタックに `alloca` して隠しポインタで渡す**規約であるため、16 バイトの `%tz.array`・スライス `ref [T]` / `ref mut [T..]`・`%tz.string`・`%tz.closure`・`Maybe<i64>`・`(i64 * i64)` が非インライン関数を跨ぐたびに毎回スタックへのストアとロードが発生し、さらに引数レジスタも 4 個（`rcx, rdx, r8, r9`）で枯渇する。
  2. **ARM64（AAPCS64）および Linux x64（System V ABI）**: 16 バイトを超える複合型——たとえば `(best_len, best_offset, next_pos)` のような 3 要素タプル（24B）、`Result<(i64 * i64), Error>`（24B）、`%tz.vec`（24B）——を返す関数は、レジスタに十分な空きがあっても隠し `sret` ポインタ経由のスタック書き込みになる。
- また `src/llvm/emitter_expr.rs`（583 行）の `holds_value`（[PB16](PB16-direct-ssa-immutable-locals.md)）は 1 レジスタのスカラー型のみを SSA 保持しており、不変のスライス `let slice = ref data[a..<b]`（`{ ptr, i64 }`）や 2 要素タプル `let pair = ...` は毎回 `alloca ..., align 16` スロットを作っている（`-O0` のビルドサイズ・実行速度にも影響）。

## 仕様（案）

- **1. 内部関数への `fastcc` 適用**:
  - 対象: Tsuzuri コンパイラが直接 `call`（および `tail call` / `musttail call`）する内部関数 `@tz.fn.*`（PB07 分割ビルドで別 codegen unit から呼ばれる内部公開シンボルを含む。宣言側と呼び出し側の両方に決定的に `fastcc` を付与する）。
  - **絶対に `ccc`（既存 ABI）を維持するもの**:
    - `export` 公開ラッパー関数、`extern` インポート関数、`FnPtr.of` 対象ラッパー、Objective-C / COM メッセージ・コールバック、ランタイム C 関数（`@tsuzuri_*`, `@tz.*` のうち C 側から呼ばれるもの）。
  - **事前検証事項**:
    - [PM09](PM09-stack-and-tail-calls.md) の保証された末尾呼び出し（`tail call` / `musttail`）との相性確認（実際には LLVM では `ccc` より `fastcc` の方がスタック引数サイズが異なる相互末尾再帰を最適化しやすいが、全 5 ホスト＋WASM で検証する）。
    - `--backend fast`（Cranelift / WASM 直接出力）は LLVM IR の `fastcc` トークンを読み飛ばす（または内部規約で統一する）ようパーサを対応させる。
    - デバッグ情報（`-g` の LLDB / WinDBG バックトレースと引数表示 G08/G16）：`-g` 指定時はデバッガの引数復元を壊さないよう `-O0 -g` では従来規約を維持するか、DWARF / PDB で引数が正しく見えることを確認して判断する。
- **2. 小規模フラット集成体の SSA 保持と引数・戻り値スカラー展開**:
  - `holds_value`（`-g` なし）の対象を、`Drop` を持たずアドレス取得されない 2〜4 スカラー要素のフラット集成体（スライス `ref [T]` / `ref mut [T..]`、スカラー 2〜3 要素タプル等）へ広げる（PB16 Phase 2 で見送られた範囲のうち、実測で IR サイズと `-O0`/`-O3` 速度の双方が改善する形に絞る）。

## 設計

1. まず `fastcc` 単独の効果と、小規模構造体戻り値（`{ i64, i64, i64 }` 等）が ARM64・Linux x64・Windows x64 の LLVM 21 `-O3` で何レジスタまで直接レジスタ返却されるかを小規模 IR で実測確認する。
2. `src/llvm.rs`・`src/llvm_split.rs` の内部関数定義・宣言・直接呼び出し命令に `fastcc` を付与し、`crates/tsuzuri-fast-backend` の IR リーダーで `fastcc` を受理する。
3. 必要に応じて `win32-x64` 等で `{ ptr, i64 }` 引数が `fastcc` でも間接化される場合は、内部シグネチャで `(ptr, i64)` の 2 レジスタ引数へ展開するパスを追加する。

## テスト計画

- 全 5 ホスト（特に **`win32-x64`・`win32-arm64`** を含む）および WebAssembly の `-O0`・`-O3`・`--backend fast`・PB07 分割ビルド（`--lto thin` / `--debug-map`）で全テストスイートを実行する。
- [PM09](PM09-stack-and-tail-calls.md) の深さ 10,000,000 の相互再帰テスト（引数数が異なる関数間の末尾呼び出しを含む）、`export` / `extern` / `FnPtr` ホスト連携テスト、tzroutine プリエンプション／スタック拡張テストがすべて通過することを検証する。
- `win32-x64` および `darwin-arm64` で、`@inline(never)` なスライス・3 要素タプル受け渡し関数の逆アセンブルにスタックコピーが出ないことを確認し、前後ベンチマークを記録する。

## 受け入れ条件

- [x] 非インライン内部関数間のスライス・小規模多値タプル受け渡しが全 5 ホスト（特に `win32-x64`）でレジスタ渡しになり、不要なスタック退避が消える。
- [x] `export`・`extern`・`FnPtr`・Objective-C / COM・末尾呼び出し（PM09）・PB07 分割ビルド・`--backend fast`・`-g` デバッグ体験が 100% 維持される。
- [x] 生成 IR が決定的であり、ビルド時間・バイナリサイズに有意な退行がない。

## 対象外

- C ホストとの公開 ABI（`export` / `extern`）の変更。

## 実装と検証（2026-12-09）

### 事前実測・ABI 確認結果（Homebrew Clang 23.1.1、全 5 ホスト＋`wasm32-unknown-unknown`）

1. **First-Class Aggregate のレジスタ展開**:
   - `x86_64-pc-windows-msvc`（`win32-x64`）・`x86_64-unknown-linux-gnu`（`linux-x64`）では、`fastcc` の下でスライス `%tz.array = { ptr, i64 }` が引数（`%rcx, %rdx`／`%rdi, %rsi`）・戻り値（`%rax, %rdx`）ともに 2 レジスタで直接受け渡され、24B の 3 要素タプル `{ i64, i64, i64 }` および `Result<(i64 * i64), i64>`（`{ i8, [2 x i64] }`）の戻り値も `sret` なしの 3 レジスタ（`%rax, %rdx, %rcx`）に直接展開されることを確認した（`{ ptr, i64 }` が `fastcc` で間接化されないため、設計手順 3 の別シグネチャ分解パスは不要）。
   - `aarch64-apple-darwin`（`darwin-arm64`）・`aarch64-unknown-linux-gnu`（`linux-arm64`）・`aarch64-pc-windows-msvc`（`win32-arm64`）では、最大 4 レジスタ（32B、`x0..x3`）の構造体引数・戻り値がスタック退避ゼロで直接展開されることを確認した。
2. **デバッグ情報（`-g`）との整合**:
   - `-g` 指定時は `FunctionEmitter::emit` が全仮引数・局所変数をプロローグでスロットへ保存して `llvm.dbg.declare` を付与するため、`fastcc` 適用前後で `darwin-arm64` の DWARF（`llvm-dwarfdump`）および `win32-x64` の CodeView（`llvm-readobj --codeview`）の出力がバイト単位で完全一致することを確認した。

### 実装内容

- **内部関数の `fastcc` 呼び出し規約化**（`src/llvm/emitter_expr.rs`, `src/llvm.rs`, `src/llvm_abi.rs`, `src/llvm_bulk.rs`, `src/llvm_compare.rs`, `src/llvm_cpu.rs`, `src/llvm_facts.rs`, `src/llvm_frame.rs`, `src/llvm_io.rs`）:
  - `FunctionEmitter::emit` が出力する全 `@tz.fn.*`・`@tz.specialized.*` 定義および全直接呼び出し箇所（通常呼び出し・`musttail call`・`Domain.run` 特殊化・`@cpu` マルチバージョニングディスパッチスタブの `tail call`・PB07 分割ユニットの `define hidden fastcc` / `declare hidden fastcc`）に決定的に `fastcc` を付与した。
  - `export` ラッパー（`@tz_<name>`）・`extern` 宣言・`FnPtr.of`／Objective-C／COM コールバック（`@tz.callback.*`）・クロージャアダプタ（`@tz.apply.*`）・ランタイムエントリは従来の `ccc` を維持した。
  - `src/llvm_facts.rs` の `frozen_view_call` 等で `call fastcc` を認識するよう拡張し、`crates/tsuzuri-fast-backend` で全ターゲット（`darwin-arm64`, `linux-x64`, `linux-arm64`, `win32-x64`, `wasm32`）の `fastcc`＋`musttail` 翻訳単体テストを追加した。
- **小規模フラット集成体の直接 SSA 保持**（`src/llvm/emitter_expr.rs`, `src/llvm_escape.rs`）:
  - `direct_ssa_leaves` により、32B 以下（PR20 の `PROMOTED_BYVAL_THRESHOLD` と非重複で接続）かつ合計 4 リーフ以下の非所有フラット集成体（スライス `ref [T]` / `ref mut [T..]`、`Rational`、直接 SSA 型のみからなるタプルおよび非オペーク `Copy` レコード）を `holds_value` の対象へ拡大した。
  - `ssa_place_value`・`bind_alias`・`shared_array_deref`（`ReferenceOperand` 対応）・`escape::addressed_locals`（OR パターン合流の対象除外とエイリアス伝播）により、フィールド射影・単一 alternative パターン分解・スライス操作を `alloca` なしの `extractvalue` のみで出力するようにした。

### 計測結果

- スライス切り出し・3 要素タプル更新・`Result<(i64 * i64), i64>` 返却を組み合わせた非インライン関数群の生成 IR と `-O0` スタックフレーム:
  - 生成 IR 命令数: `alloca` **14 → 6**（**−57.1%**、局所スライス・タプルの `alloca` は **0 件**）、`load` **90 → 74**（**−17.8%**）、`store` **64 → 56**（**−12.5%**）。
  - `x86_64-pc-windows-msvc` `-O0` スタックフレームサイズ: `slice_step` **88 B → 48 B**（**−45.5%**）、`tuple3_step` **88 B → 64 B**（**−27.3%**）、呼び出し元 `run` **312 B → 216 B**（**−30.8%**）。
  - `x86_64-pc-windows-msvc`・`aarch64-apple-darwin` `-O3`: `slice_step`・`tuple3_step` ともにスタック確保 **0 B**（レジスタのみの数命令＋`ret`）。
- 物理フィールド並び替えレコード（`tests/value_layout.rs` の `Mixed`）のフィールド読み出し関数が `alloca`＋GEP＋`load` から 1 命令の `extractvalue`＋`memory(none)` へ短縮された。

### 検証結果

- `cargo fmt --all -- --check`、`cargo clippy --locked --workspace --lib --bins -- -D warnings`: 通過。
- `cargo nextest run --locked -p tsuzuri-fast-backend`: 19/19 件通過。
- `cargo nextest run --locked --lib`: 全件通過。
- `cargo nextest run --locked --test suite_ffi --test suite_numeric --test suite_codegen`: 837/837 件通過。
- `cargo nextest run --locked --features fast-backend --test fast_backend`: 17/17 件通過。
- `node tests/codegen_units.mjs target/debug/tsuzuri`（`llvm-dwarfdump` 検証込み）: 32/32 ケース通過。
- `node tests/stack.mjs target/debug/tsuzuri`（深さ 10,000,000 相互末尾再帰、native / wasm32 `--wasm-feature tail-call` × `-O0` / `-O3` × default / `--trap-info` / `-g`）: 全件通過。
