# F24: 分岐予測ヒント組み込み `Bool.likely` / `Bool.unlikely`（`@llvm.expect.i1` 下降）

| 項目 | 内容 |
| --- | --- |
| ID | F24 |
| 優先度 | P3（DFA キャッシュミス・SIMD 偽陽性確認・UTF-8 非 ASCII 分岐など、トラップではないユーザー定義スローパスをホットループ外へ追い出す） |
| 規模 | S |
| 依存 | [D12](D12-intrinsic-declaration-duplicates.md), ([PR18](../../_perfs/_completed/PR18-trap-guard-and-cold-branch-weights.md)) |
| 後続 | – |
| 関連 | [F18](../F18-inline-and-cold-attributes.md), [D24](../D24-branchless-select-and-periodic-repeat-copy.md), [PR23](../../_perfs/_completed/PR23-vec-push-hot-cold-split-and-single-check.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roc-regex` との DFA ホットループ比較で「未コンパイル遷移の遅延生成」「SIMD ヒット稀発分岐」の基本ブロック配置制御が必要になった分析から起票） |
| 承認 | 確定（`Bool.likely :: bool -> bool` / `Bool.unlikely :: bool -> bool` を `std/Bool.tz` 不要の組み込みモジュール `Bool` として登録し、`@llvm.expect.i1` へ下降する方針を確定） |
| 改善する劣位 | [PR18](../../_perfs/_completed/PR18-trap-guard-and-cold-branch-weights.md) はコンパイラ自動のトラップガードと `@cold` 関数呼び出し枝のみを対象としており、通常のインライン条件（例: `if Bool.unlikely (next == UNCOMPILED) then ...` や `if Bool.likely (b < 128ubyte) then ...`）の確率を LLVM に伝える手段がない |
| 主な影響ファイル | `src/check.rs`, `src/check/builtins.rs`, `crates/tsuzuri-stdlib/src/lib.rs`, `src/effects.rs`, `src/pinned_rules.rs`, `src/constants.rs`, `src/const_rules.rs`, `src/const_machine.rs`, `src/prove_smt.rs`, `src/call_specialization.rs`, `src/llvm/emitter_builtins.rs`, `src/llvm.rs`, `tests/constants.rs`, `tests/integer_wrapping.rs`, `docs/language/05-control-and-expressions.md`, `docs/architecture/05-llvm-wasm-and-abi.md` |

## 目的

[PR18](../../_perfs/_completed/PR18-trap-guard-and-cold-branch-weights.md) が「対象外: ユーザー向け `likely` / `unlikely` 組み込みの追加（言語表面を増やすため別チケットとする）」として切り出した言語機能として、**意味論（値・評価順序・短絡評価）を 1 bit も変えずに基本ブロック配置とジャンプ方向だけを誘導する `Bool.likely` / `Bool.unlikely`** を追加する。

※両辺を無条件評価して `select` 命令を作る [D24](../D24-branchless-select-and-periodic-repeat-copy.md)（`Int.select`）とは役割が正反対であり、**「スローパスの本体（遅延 DFA 状態構築・UTF-8 マルチバイトデコード・Teddy 候補検証）を絶対に投機実行したくない短絡 `if` / `while` 分岐」** でホットループの fallthrough 直線化を担う。

## 現状

- Lazy DFA の 1 バイト遷移ループでは：
  ```tsuzuri
  let mut next = dfa.trans[state + (b as i64)]
  if Bool.unlikely (next == UNCOMPILED) then
      next = compile_transition (ref mut dfa) state b
  ```
  のように、99.999% の反復では通過しないがトラップでも `@cold` 単独関数呼び出しでもない（あるいは前後に変数更新を伴う）分岐がループ中心に現れる。
- ヒントがない場合、LLVM は通常の `if` に等確率前後の重みを置くため、`compile_transition` 準備ブロックがループ本体の命令キャッシュラインの真ん中に配置されたり、ホット側が条件分岐ジャンプ側（taken branch）になったりして、1 バイトあたり 1〜2 サイクルのフロントエンドストールを生む。

## 仕様（案）

- **1. 公開シグネチャ（D-59 準拠：1 引数の純粋恒等関数）**:
  - `Bool.likely :: bool -> bool`（入力 `b` をそのまま返し、コンパイラに `b == true` の期待を伝える）
  - `Bool.unlikely :: bool -> bool`（入力 `b` をそのまま返し、コンパイラに `b == false` の期待を伝える）
  - 純粋・`@no_alloc`・`@no_trap` であり、`const def` 内でも恒等関数としてそのまま評価可能とする！
- **2. LLVM IR への下降**:
  - `-O0` でも `-O3` でも意味論は完全な恒等写像であり、`declare i1 @llvm.expect.i1(i1, i1)` を用いて：
    - `Bool.likely x` → `%r = call i1 @llvm.expect.i1(i1 %x, i1 true)`
    - `Bool.unlikely x` → `%r = call i1 @llvm.expect.i1(i1 %x, i1 false)`
    へ下降する（LLVM の `LowerExpectIntrinsic` パスが `if` / `while` / `&&` / `||` の `br` 命令へ `!prof !{!"branch_weights", ...}` を自動伝播させるため、`Bool.likely a && Bool.unlikely b` のような論理演算合成も LLVM 標準の規則で自然に動作する！）。
  - `@llvm.expect.i1` の宣言は [D12](D12-intrinsic-declaration-duplicates.md) の重複除去機構を通し、`Bool.likely` / `Bool.unlikely` を呼ばない翻訳単位には宣言を一切出力しない（既存 IR の決定性維持）。

## 設計

1. `Int`・`Bytes` と同様に `std/Bool.tz` を増設せず組み込みモジュール `Bool`（`RESERVED_MODULES` に `"Bool"` を追加）として `Builtin::BoolLikely`（`Bool.likely`）・`Builtin::BoolUnlikely`（`Bool.unlikely`）を登録する。
2. `src/call_specialization.rs`（`wrapping_builtin`）と `src/llvm/emitter_builtins.rs`（`wrapping_call`・`emit_bool_expect`）により直接呼び出し・パイプライン・`$builtin` ラッパー（高階関数渡し）のすべてを `@llvm.expect.i1` へ下降し、`src/constants.rs`・`src/const_rules.rs`・`src/const_machine.rs` で `const` 恒等評価、`src/prove_smt.rs` で SMT 恒等変換を許可する。
3. 分割章ドキュメント（`docs/language/05-control-and-expressions.md`・`docs/architecture/05-llvm-wasm-and-abi.md`）を更新する。

## テスト計画

- `Bool.likely true == true`、`Bool.likely false == false`、`Bool.unlikely true == true`、`Bool.unlikely false == false`、およびパイプライン `cond |> Bool.unlikely`・高階関数渡し `Array.map Bool.likely xs`・`const X: bool = Bool.likely true` が全ホスト＋WASM（`-O0` / `-O3`）で動作することを検証する。
- `--emit llvm-ir` テストで `@llvm.expect.i1(i1 ..., i1 true/false)` が出力され、未使用ファイルには出力されないこと、および `opt -passes='function(lower-expect)'` 通過時に `branch_weights` メタデータへ変換されることを検証する。

## 受け入れ条件

- [x] `Bool.likely` / `Bool.unlikely` が全ターゲット・`const def`・高階関数位置で正しく動作し、`@llvm.expect.i1` へ下降する。
- [x] 未使用コードの生成 IR を 1 byte も変えず、`D12` 宣言重複検査に合格する。
- [x] `tests/std_argument_order.rs`・`docs/language.md`・`Tsuzuri-Reference` が更新されている。

## 対象外

- トラップガードや `@cold` 関数への自動重み付与（[PR18](../../_perfs/_completed/PR18-trap-guard-and-cold-branch-weights.md) の範囲）。
- 両辺を評価するブランチレス値選択（[D24](../D24-branchless-select-and-periodic-repeat-copy.md) の範囲）。
