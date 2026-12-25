# GC24: `65536 * 65536 > 0` のように `i64` の被演算子がない比較を含む定数が、配列の長さと `::<B>` の引数では、値として使うときと違う値になる

| 項目 | 内容 |
| --- | --- |
| ID | GC24 |
| 分類 | 不具合（誤った値。型の位置で使う定数を、リテラルの型を決めずに 64 ビットで計算する） |
| 優先度 | P1（同じ名前の定数が、配列の長さと `const` 引数では別の値になり、診断が出ない。起きるのは、比較の計算が `i32` の範囲を超えるときだけで、添字の境界検査は残るのでメモリは壊れない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) |
| 関連 | A45・A49 |
| 親 | [PW14](../../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。修正を当てた複製で、`suite_stdlib`（380 件）と `suite_frontend`（635 件）が通った。ほかのテストは実行していない） |
| 承認 | 不要（型の決まらない整数リテラルは `i32` という仕様に合わせる修正で、値として使ったときの値は変わらない） |
| 影響 | `bool` か `i64` の `const` のうち、比較を含み、その両辺に `i64` の被演算子がないもの。それを `[T; N]` の長さ、`f::<B>` の引数、型の中の式で使うとき。評価は型検査の前に 1 回だけ行われるので、native と wasm32 の全最適化レベル、`--backend fast` で同じ結果になる |
| 主な影響ファイル | `src/const_type_expr.rs`（`fast_eval_expr`）, `tests/fixed_arrays.rs`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
// `i32` の 65536 * 65536 は 0 に折り返すので、比較は偽
const BIG: bool = 65536 * 65536 > 0
const N: i64 = if 65536 * 65536 > 0 then 3 else 5

def pick<const FLAG: bool> :: unit -> i64
fn pick _unit = if FLAG then 1 else 0

def main :: unit -> i32 = \() ->
    let xs: [i64; N] = FixedArray.init (\i -> i)
    do! IO.puts $"BIG = {BIG}, pick::<BIG> = {pick::<BIG> ()}"
    do! IO.puts $"N = {N}, xs.length = {xs.length}"
    0
```

- 実際の結果: `tsuzuri check` は受理します。1 行の中で、同じ定数が 2 つの値になります。

```text
$ tsuzuri run Main.tz
BIG = false, pick::<BIG> = 1
N = 5, xs.length = 3
```

`-O0`、`-O3`、`--backend fast`、AddressSanitizer、wasm32 の `-O0`・`-O3` でも同じです。`xs[N - 1]` は、長さ 3 の配列の添字 4 として `index out of bounds` でトラップします。Linux と Windows では確かめていません。

- 期待する結果と根拠: `pick::<BIG>` は 0、`xs.length` は 5 です。
  - `docs/language/06-numerics-recursion-abi.md` の「数値仕様」: 「文脈から型を一意に特定できない場合、サフィックスなし整数リテラルの既定型は `i32` となります。」
  - `docs/language/01-overview-and-declarations.md` の「コンパイル時定数」: 「整数演算はビット幅に応じて厳密に折り返し処理され、ビットシフト量はビット幅に合わせてマスクされます。」
  - 同じ章の「関数のコンパイル時定数パラメーターと明示特殊化」は、`::<...>` に「トップレベル `const` 定数」を渡せると書いています。`docs/language/05-control-and-expressions.md` の「固定長配列 `[T; N]`」は、長さを「コンパイル時に非負整数へ評価される `i64` 型の `const` 定数」と書いています。型の位置では別の値になるとは、どこにも書いていません。

- 原因（行番号は HEAD `53d32133` のもの）:

定数の値は、2 つの場所で別々に計算されます。値として使う定数は、型検査の後に `src/constants.rs` が、型の付いた式で計算します。型の位置で使う定数は、型検査の前に値が要るので、`src/const_type_expr.rs` の `pre_evaluate_type_constants`（1832 行）が、構文木のまま `fast_eval_expr`（1363 行）で計算し、`Names::const_scalars` に入れます。`fast_eval_expr` が `FastEvalOutcome::Defer` を返した定数だけは、`evaluate_deferred_via_subcheck` が型検査して値を求めます。2 つの値を比べる処理はありません。

`fast_eval_expr` は、整数をすべて 64 ビットで計算します。定数の宣言の型が `i64` なら、算術の被演算子も `i64` なので正しい値です。しかし、比較（1482〜1519 行）の両辺の型は、定数の型では決まりません。両辺に `i64` の被演算子がなければ、リテラルは `i32` になります。`fast_eval_expr` は、この場合も両辺を 64 ビットで計算して、その結果を返します。

- 同じ原因のほかの形: `def pick<const FLAG: bool> :: unit -> bool` の `pick::<B> ()` と、値 `B` を比べた結果です（`const A: i64 = 5`）。

| `B` の初期化式 | `pick::<B> ()` | `B` |
| --- | --- | --- |
| `2 ** 40 > 1000` | true | false |
| `1 <<< 32 == 1` | false | true |
| `-65536 * 65536 < 0` | true | false |
| `2147483647 + 1 > 0` | true | false |
| `(if A > 3 then 65536 else 1) * 65536 > 0`（`A` は条件にあるだけで、`*` の被演算子ではない） | true | false |
| `A > 0 && 2 ** 40 > 1000` | true | false |
| `POWER`（`const POWER: bool = 2 ** 40 > 1000` の別名） | true | false |
| `if 65536 * 65536 > 0 then A > 100 else A > 3` | false | true |
| `(A > 3) == (65536 * 65536 > 0)`（`bool` どうしの比較の中に、`i64` の被演算子がない比較がある） | true | false |

別のモジュールの定数と、型の別名の中の定数でも同じです。`Config.tz` に `const BIG: bool = 65536 * 65536 > 0` を書くと、`Main.tz` の `pick::<Config.BIG> ()` は `true`、値の `Config.BIG` は `false` です。
`const LOCAL: bool = 65536 * 65536 > 0` を使う `type Row = [i64; (if LOCAL then 3 else 5)]` の長さは、`LOCAL` が `false` なのに 3 になります。

`i32` では起きないトラップで、正しいプログラムが拒否される形もあります。`i32` の指数は 0 なので、`ONE` は `true` です。`pick::<ONE> ()` を消すと受理され、`true` を出力します。

```text
const ONE: bool = 2 ** (0 - 65536 * 65536) == 1

def pick<const FLAG: bool> :: unit -> bool
fn pick _unit = FLAG

def main :: unit -> i32 = \() ->
    do! IO.puts $"{ONE} {pick::<ONE> ()}"
    0
```

```text
$ tsuzuri check Main.tz
./Main.tz:1:19: error[E1026]: const power trapped on a negative exponent; use a nonnegative exponent
```

次の形は、今も 2 つの値が一致します。

- `i64` の被演算子が 1 つでもある比較: `65536 * 65536 > 0i64`、`BASE * 65536 > 0`（`const BASE: i64 = 65536`）、`2 ** A > 1000`、`1 <<< 32i64 == 1`、`(if A > 3 then 1 else 0i64) * 65536 * 65536 > 0`。シフト量、指数、`if` の分岐の `i64` も、両辺の型を `i64` に決めます。
- `Defer` になる式: `not (65536 * 65536 <= 0)`、ほかの型の定数を含む `SMALL * 65536 > 0`（`const SMALL: i32 = 65536`）。

- 見つけ方: `fast_eval_expr` と、リテラルの既定の型で計算する定義を Lean 4 で書き、`(a op b) cmp c` の形の比較を全部比べました（演算 11 個、比較 6 個、`a`・`b`・`c` は境界値を含む 16 個のリテラル）。`i64` の被演算子がない 270,336 個では 12,984 個で値が違い、`c` を `i64` の定数にした 270,336 個では違いがありませんでした。このうち 2,632 個（違いを予測したもの 616 個を含む）をコンパイラの `-O0` と `-O3` で実行し、すべて予測どおりでした。
  反例の核と、「進め方」1 の規則がすべての式で仕様と同じ値になる証明は、付録の [GC24-appendix-model.md](GC24-appendix-model.md) にあります。

## 進め方

1. `src/const_type_expr.rs` の `fast_eval_expr` の比較の分岐（1482〜1519 行）で、**両辺を評価する前に**、どちらかの辺に `i64` の被演算子があるかを調べます。なければ `FastEvalOutcome::Defer` を返し、値を型検査に任せます。
   - 「`i64` の被演算子がある」を、構文木をたどる関数で決めます。接尾辞 `i64` の整数リテラルと、`i64` と宣言した名前付きの定数（`names.const_scalar` で引き、`declared_scalar_sort` が `I64` のもの）で真です。束縛のない `Block`、単項の `-`・`+`・`~~~`、二項の算術・ビット・シフト演算の両辺、`if` の 2 つの分岐は、中を調べます。`if` の条件、比較、それ以外の式は偽です。
   - 迷う形は偽にします。偽なら `Defer` になり、値は型検査が決めるので、誤った値にはなりません。
   - 調べる順序を逆にすると（評価してから型を調べると）、上の `ONE` のように、64 ビットの計算だけで起きるトラップがエラーになります。
   - 比較の中の比較は、`i64` の被演算子として数えません。数えると、`(A > 3) == (65536 * 65536 > 0)` の左辺の `A` で全体を先に計算してしまいます。
   - `bool` どうしの比較（`WIDE == true`）も `Defer` になります。1502〜1516 行の `bool` の分岐は使われなくなるので消します。
   - この規則を当てたコンパイラで、「現状」のすべての形の `pick::<B> ()` と `B` が一致し、`i64` の被演算子がある形と、今も `Defer` になる形の値は変わりませんでした。`Defer` になった定数を、ほかの定数、型の別名、レコードのフィールドの長さ、`const` 引数から参照するプログラムも、同じ値で受理されました。
2. `Defer` の定数は、プログラム全体で 1 回の `evaluate_deferred_via_subcheck` にまとめて評価されます。`const A: i64 = 5` の後の `const B: bool = A > 3`（今は `fast_eval_expr` だけで決まる）と `not (A <= 3)`（今も `Defer`）の `tsuzuri check` の user 時間は、0.05〜0.07 秒と 0.06〜0.08 秒でした。修正の後も、`i64` の被演算子がある比較は `fast_eval_expr` で決まります。
3. `tests/fixed_arrays.rs` の `a49_const_generic_function_specialization_pruning_and_e2e`（1514 行）の後に、次を確かめるテストを足します: 上の表の 9 つの定数、`Config.BIG`、`Row` で、型の位置の値と `B` が等しい、`N` を長さに使う配列の長さが 5、`ONE` のプログラムが受理されて `true true` になる、`i64` の被演算子がある 5 つの形の値が今と同じ。
4. `docs/architecture/03-frontend-and-types.md` の「固定長配列」の、先行評価を説明する段落に、「比較は、`i64` の被演算子があるときだけ 64 ビットで先に計算し、ほかは型検査した値を使う」を足し、`node scripts/gen-docs.mjs` を実行します。`docs/language/` の文は変えません。

## 受け入れ条件

- [x] 上の再現プログラムが、既定の設定、`-O0`、`--backend fast`、wasm32（ビルド検証）で `BIG = false, pick::<BIG> = 0` と `N = 5, xs.length = 5` を出力する。
- [x] 「同じ原因のほかの形」の表の 9 つの定数で、`pick::<B> ()` が `B` と等しい。`pick::<Config.BIG> ()` が `false` に、`Row` の長さが 5 になる。
- [x] `ONE` のプログラムが受理され、`true true` を出力する。
- [x] `i64` の被演算子がある 5 つの形と、`not (…)`、`SMALL * 65536 > 0` の値が、修正の前と同じで、`pick::<B> ()` と `B` が等しい。
- [x] 別のモジュールの定数（`pick::<Config.WIDE> ()`）と、型の別名の中の定数（`type Row = [i64; (if LOCAL then 3 else 5)]`）で、`Defer` に変わる比較（例: `const WIDE: bool = 1 + 1 == 2`）が、今と同じく受理され、値と一致する。
- [x] `cargo test --locked --test suite_stdlib fixed_arrays` と `cargo test --locked --test suite_frontend` が通る（`suite_stdlib` 全体 T2 は統合 Phase 2 で実行）。

## 対象外

- 型の中に直接書いた式（`[i64; (if 65536 * 65536 > 0 then 16 else 8)]`、`pick::<(2 ** 40 > 1000)> ()`）のリテラルの型は変えません。この式には値として使う場面がなく、今は全体を `i64` で計算します。仕様はリテラルの型を書いていません。
- 型の位置の式で、別のモジュールの定数や、選ばれない分岐のトラップが拒否される問題は [GC33.md](../GC33-type-level-constant-expressions-rejected.md) で直します。

## 実装と検証（2026-12-24）

- **変更内容**:
  - `src/const_type_expr.rs`: 構文木走査ヘルパー `has_i64_operand`（`i64` 接尾辞リテラルまたは `declared_scalar_sort == Some(ExpectedConstSort::I64)` な定数。束縛のない `Block`・単項 `-`/`+`/`~~~`・二項算術/ビット/シフト両辺・`if` の両分岐のみを再帰走査し、`if` の条件・比較・その他は `false`）を追加。`fast_eval_expr` の比較分岐で両辺を評価する前に `!has_i64_operand(left) && !has_i64_operand(right)` なら `FastEvalOutcome::Defer` を返すよう変更し、到達不能になった `bool` どうしの比較分岐を削除。
  - `docs/architecture/03-frontend-and-types.md`: `### 固定長配列` のみに先行評価の比較規則を追記。
  - テスト追加: `tests/fixed_arrays.rs`（`gc24_type_level_const_comparisons_default_to_i32`）。
- **検証結果（T0/T1）**:
  - 再現確認（修正前 HEAD）: `gc24_type_level_const_comparisons_default_to_i32` が `const ONE: bool = 2 ** (0 - 65536 * 65536) == 1` の `E1026` で失敗することを確認。
  - `cargo fmt --all -- --check`: OK
  - `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: OK
  - `cargo test --locked --test suite_stdlib fixed_arrays`: 23 passed; 0 failed
  - `cargo test --locked --test suite_frontend`: 636 passed; 0 failed
  - ワークスペース全体 T2（`suite_stdlib` 全体含む）は統合 Phase 2 で実行予定。
- **変更ファイル**: `src/const_type_expr.rs`, `tests/fixed_arrays.rs`, `docs/architecture/03-frontend-and-types.md`, `_features/_completed/GC24-type-level-const-comparisons-evaluated-at-64-bits.md`, `_features/_completed/GC24-appendix-model.md`
