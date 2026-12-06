# PR17: 内部関数の `fastcc` 呼び出し規約化と小規模集成体（スライス・多値タプル・`Result`）のレジスタ展開

| 項目 | 内容 |
| --- | --- |
| ID | PR17 |
| 分類 | 実行速度（内部関数呼び出し規約・スタック退避除去・Windows x64 パリティ） |
| 優先度 | P2（非インライン関数境界・状態タプル返却・特に `win32-x64` での 16B 構造体スタック経由渡しを一掃する） |
| 規模 | L |
| 依存 | [PB16](_completed/PB16-direct-ssa-immutable-locals.md), [PM09](_completed/PM09-stack-and-tail-calls.md), [PM02](_completed/PM02-closure-representation.md), ([PB07](_completed/PB07-incremental-codegen.md)) |
| 後続 | – |
| 関連 | [G10](../_features/_completed/G10-windows.md) |
| 状態 | todo |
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
- また `src/llvm/emitter_expr.rs`（583 行）の `holds_value`（[PB16](_completed/PB16-direct-ssa-immutable-locals.md)）は 1 レジスタのスカラー型のみを SSA 保持しており、不変のスライス `let slice = ref data[a..<b]`（`{ ptr, i64 }`）や 2 要素タプル `let pair = ...` は毎回 `alloca ..., align 16` スロットを作っている（`-O0` のビルドサイズ・実行速度にも影響）。

## 仕様（案）

- **1. 内部関数への `fastcc` 適用**:
  - 対象: Tsuzuri コンパイラが直接 `call`（および `tail call` / `musttail call`）する内部関数 `@tz.fn.*`（PB07 分割ビルドで別 codegen unit から呼ばれる内部公開シンボルを含む。宣言側と呼び出し側の両方に決定的に `fastcc` を付与する）。
  - **絶対に `ccc`（既存 ABI）を維持するもの**:
    - `export` 公開ラッパー関数、`extern` インポート関数、`FnPtr.of` 対象ラッパー、Objective-C / COM メッセージ・コールバック、ランタイム C 関数（`@tsuzuri_*`, `@tz.*` のうち C 側から呼ばれるもの）。
  - **事前検証事項**:
    - [PM09](_completed/PM09-stack-and-tail-calls.md) の保証された末尾呼び出し（`tail call` / `musttail`）との相性確認（実際には LLVM では `ccc` より `fastcc` の方がスタック引数サイズが異なる相互末尾再帰を最適化しやすいが、全 5 ホスト＋WASM で検証する）。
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
- [PM09](_completed/PM09-stack-and-tail-calls.md) の深さ 10,000,000 の相互再帰テスト（引数数が異なる関数間の末尾呼び出しを含む）、`export` / `extern` / `FnPtr` ホスト連携テスト、tzroutine プリエンプション／スタック拡張テストがすべて通過することを検証する。
- `win32-x64` および `darwin-arm64` で、`@inline(never)` なスライス・3 要素タプル受け渡し関数の逆アセンブルにスタックコピーが出ないことを確認し、前後ベンチマークを記録する。

## 受け入れ条件

- [ ] 非インライン内部関数間のスライス・小規模多値タプル受け渡しが全 5 ホスト（特に `win32-x64`）でレジスタ渡しになり、不要なスタック退避が消える。
- [ ] `export`・`extern`・`FnPtr`・Objective-C / COM・末尾呼び出し（PM09）・PB07 分割ビルド・`--backend fast`・`-g` デバッグ体験が 100% 維持される。
- [ ] 生成 IR が決定的であり、ビルド時間・バイナリサイズに有意な退行がない。

## 対象外

- C ホストとの公開 ABI（`export` / `extern`）の変更。
