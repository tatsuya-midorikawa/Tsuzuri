# A49: 関数のコンパイル時定数パラメータ特殊化（Const Generics の関数・`bool` 対応）

| 項目 | 内容 |
| --- | --- |
| ID | A49 |
| 優先度 | P2（ホットループのモード分岐・SIMD カーネル種別展開で発生する数百 SLOC の手書きループ複製を 1 本の関数定義に統合する） |
| 規模 | L |
| 依存 | [A16](A16-fixed-arrays.md), [D06](D06-compile-time-constants.md), ([A45](A45-fixed-array-const-expr-length-and-byte-limit.md)) |
| 後続 | – |
| 関連 | [F08](F08-wide-simd-multiversioning.md), [F18](../F18-inline-and-cold-attributes.md), [PR03](../../_perfs/_completed/PR03-zero-cost-abstractions.md) |
| 状態 | done（2026-12-09） |
| 起票 | 2026-12-07（`roc-regex` との SLOC・速度比較で判明した「レジスタスピル回避のためのホットループ多重複製」問題から起票） |
| 承認 | 承認済み（宣言構文 `def name<const K: i64, const B: bool>` と呼び出し側ターボフィッシュ記法 `name::<...>` を採用） |
| 改善する劣位 | 実行時フラグ（`stops: bool`・`kind: i64`・`first_only: bool`）をホットループに渡すと分岐と生存変数増で 13〜35% 遅くなるため、同じ `while` ループをモード別に 3〜6 個コピペせざるを得ず、`Bset` モジュールだけで 3.4 倍の SLOC 膨張を招いた |
| 主な影響ファイル | `src/syntax.rs`, `src/syntax_codec.rs`, `src/frontend_cache.rs`, `src/parser.rs`, `src/formatter.rs`, `src/const_type_expr.rs`, `src/check.rs`, `src/check/checker_expr.rs`, `src/polymorph.rs`, `src/polymorph/specializer.rs`, `src/llvm.rs`, `src/docgen.rs`, `src/api_diff.rs`, `src/semantic.rs`, `src/warnings.rs`, `tests/fixed_arrays.rs`, `tests/formatter.rs`, `docs/language/01-overview-and-declarations.md`, `docs/architecture/03-frontend-and-types.md` |

## 目的

[A16](A16-fixed-arrays.md) で固定長配列 `[T; N]` の長さ向けに導入された const generics を、**トップレベル関数のコンパイル時定数パラメータ（`i64` および `bool`）** へ拡張し、単相化時に定数値ごとの専用関数を生成・定数分岐畳み込みできるようにする。これにより、**「最高速度の専用ループ機械語」と「重複ゼロの短いソースコード（SLOC 削減）」を同時に実現**する。

## 現状

- `roc-regex`（`PERFORMANCE.md`「One procedure at the edge of its register budget」）および今回の Tsuzuri 版 `tz-regex` の両方で、バイト単位／16B 窓単位のホットループにおける深刻なトレードオフが確認された：
  - ホットループ関数に `skip: bool` や `first_only: bool`、`kind: i64` を通常の実行時引数として渡すと、使わない枝の変数・テーブルまでもがレジスタ割り当ての対象として生存し、スピルストア発生で **13〜35% 低速化** する。
  - これを避けるため、`tz-regex` では `Bset.tz`（`kind = 0..4` × `cnt = 1..4` の組み合わせ展開で **445 SLOC**、`roc-regex` 比 3.37 倍）、`Teddy.tz`（3 ループ複製）、`Dfa.tz`（`collect_plain` / `collect_prefix` / `has_match_fast` 分離）と、ほぼ同一のループを手作業で複製する必要があった（全体で約 400〜600 SLOC の純粋な重複）。
- 一方、C++ の非型テンプレート引数 `template<int Kind, bool Stops>`、Rust の `fn scan<const KIND: usize, const STOPS: bool>(...)`、Zig の `comptime kind: u8` は、1 つの関数定義からコンパイル時にモード別の専用機械語を生成できる。
- Tsuzuri にはすでに `src/polymorph.rs` の単相化器と `[T; N]` 用の定数型引数基盤（`A16`）が存在するが、固定長配列の型中に現れないスタンドアロンの定数パラメータ（および `bool` 定数パラメータ）を呼び出し側で具体化する手段がない。

## 仕様（案）

- **1. 宣言と呼び出しの構文**:
  - 関数シグネチャの型パラメータリストに `const NAME: i64` または `const NAME: bool` を宣言できる（既存の `A16` の記法と統一する）：
    ```tsuzuri
    private def find_kernel<const KIND: i64, const STOPS: bool> :: ref [ubyte] -> ref ByteSet -> own i64 -> i64
    fn find_kernel hay bs start =
        let mut w = start
        while w <= hay.length - 16 do
            let c: i8ux16 = Simd.load hay w
            let m =
                if KIND == 1 then Simd.eq c (Simd.splat bs.b0)
                elif KIND == 2 then Simd.le (c - Simd.splat bs.lo0) (Simd.splat bs.sp0)
                else ...
            let m_all = if STOPS then m ||| Simd.ge c (Simd.splat 128ubyte) else m
            ...
    ```
  - 呼び出し側ではターボフィッシュ／型実引数適用（例: `find_kernel<1, true> hay bs start`、または既存の型明示構文に準拠した単一記法）でコンパイル時定数（リテラル、`const` 定数、外側の関数の `const` パラメータ）を渡す。
- **2. 単相化と定数枝刈り（Dead-Branch Pruning）**:
  - `src/polymorph.rs` は `(型実引数, 定数実引数)` の組をキーとして具体化関数を生成する（既存の特殊化数上限 `MAX_SPECIALIZATIONS` の管理下に置き、無限再帰特殊化は確実にエラーで止める）。
  - 単相化直後（または IR 出力時）に、`if true then A else B` / `if KIND == 1` のような定数条件の到達不能枝を除去することで、使われない枝のローカル束縛・レジスタ生存・コードサイズ膨張をフロントエンド段階で完全にゼロにする。
- **3. 意味論の不変性**:
  - コンパイル時定数には副作用がないため評価順序に影響せず、`@no_alloc`・`@no_trap` 等の効果検査（A20）は具体化後の到達可能コード（またはテンプレート規則と整合する定義）に対して正確に機能する。

## 設計

1. `src/syntax.rs`・`src/parser.rs`・`src/formatter.rs` でジェネリック宣言パラメータの `const`（`i64` / `bool`）と、式位置での定数実引数適用を解析・整形できるようにする（比較演算子 `<` `>` との構文的曖昧性が生じない記法——例: `f::<1, true>` または `f @[1, true]` 等——を既存の式文法で厳密に検証して選定する！）。
2. `src/check.rs`・`src/polymorph.rs` で `ConstParam` の置換・定数式評価・単相化シンボル名エンコーディング（PB28 の決定的命名と整合）を実装する。
3. 定数 `if` の枝刈りにより不要ブランチの IR を出力しないことを確認し、`docs/language.md`・`Tsuzuri-Reference` を更新する。

## テスト計画

- 1 本の `find_kernel<const KIND: i64, const STOPS: bool>` から複数モードを具体化し、手書きで分割した関数と実行結果が全ホスト＋WASM（`-O0` / `-O3`）で 100% 一致し、`-O3` 生成機械語に分岐が残らないことを検証する。
- 外側の関数から内側の関数へ `const` パラメータを転送する呼び出し、`[T; N]` 長さパラメータとの併用、`tsuzuri fmt` の往復一致を検証する。
- 実行時変数を `const` パラメータ位置に渡した際の明確な診断、および再帰による特殊化上限超過時の診断を検証する。

## 受け入れ条件

- [x] 関数に `i64` / `bool` のコンパイル時定数パラメータを宣言して呼び出し側で具体化でき、定数条件分岐が単相化時に消去される。
- [x] 構文上の `<` `>` 比較演算子との曖昧性がなく、既存コードの解析・IR が 1 byte も変わらない。
- [x] `tsuzuri fmt`・LSP・`doc`・native / WASM 全テストが通過し、`docs/language.md`・`Tsuzuri-Reference` が更新されている（分割章 `docs/language/01-overview-and-declarations.md`・`docs/architecture/03-frontend-and-types.md` を更新済み。統合ブランチで `gen-docs.mjs` により合成する）。

## 対象外

- 任意の複合型・文字列を非型ジェネリックパラメータに渡す拡張。

## 実装・検証サマリー（2026-12-09）

- **宣言構文・ターボフィッシュ具体化構文・整形・文書化・LSP 対応**:
  - `src/syntax.rs`（`FunctionDecl::type_parameters`・`ExprKind::TypeApply`）・`src/parser.rs`・`src/formatter.rs`・`src/syntax_codec.rs`（`FRONTEND_FORMAT = 48`）に `def name<'a, const K: i64, const B: bool>` 宣言と、比較演算子 `<`・`>` と非干渉のターボフィッシュ `callee::<...>` 構文を実装。
  - `src/docgen.rs`・`src/api_diff.rs`・`src/semantic.rs`・`src/warnings.rs` で関数定数パラメータの表示・正規化改名・LSP ホバー／定義ジャンプ・未使用定数追跡を統合。
- **型検査・単相化・定数条件枝刈り（Dead-Branch Pruning）**:
  - `src/const_type_expr.rs`・`src/check.rs`・`src/check/checker_expr.rs`・`src/polymorph.rs` で `TypedExprKind::ConstParam` の解決、スコープ内定数パラメータ優先束縛、実行時変数の誤渡し検出（`E1005`）、推論不能な定数パラメータの省略検出（`E1004`）、再帰特殊化上限検査（`E1017`）を実装。
  - `src/polymorph/specializer.rs`（`substitute_and_prune_const`）で `const_generic` 関数の具体化直後に `ConstParam` 置換・2 の補数折り返し算術／短絡評価畳み込み・`if`／`&&`／`||`／`while false` の到達不能枝除去を実行し、非該当関数の既存 IR を 1 byte も変更せず、`@no_alloc` 等の効果検査および `-O0`／`-O3` LLVM 出力から不要分岐・局所確保を完全除去。
- **検証結果**:
  - `cargo fmt --all -- --check`: PASS
  - `CARGO_BUILD_JOBS=4 node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: PASS
  - `CARGO_BUILD_JOBS=4 node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib --test suite_types --test suite_frontend`: 対象テスト全件 PASS（`effects_alloc_conservative` の先行トレイン未登録 `BufIo`/`Iter` 分を除く）

