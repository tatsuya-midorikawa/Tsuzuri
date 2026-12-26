# GD98: 型引数に書いた名前の積 `Row<(A * B)>`・`fix64<(A * B)>` で、`src/check.rs` が積の値の前に因子を 1 つずつ長さやスケールの範囲で検査し、値が範囲内の正しい積を `E1005`・`E1010`・`E1003` で拒否する

| 項目 | 内容 |
| --- | --- |
| ID | GD98 |
| 分類 | 不具合（型検査。正しいプログラムの拒否） |
| 優先度 | P3（因子が負か上限を超え、積の値が範囲内になるプログラムだけで起き、積を名前付きの `const` に書けば避けられるため） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 関連 | [A45](_completed/A45-fixed-array-const-expr-length-and-byte-limit.md)（括弧付きの長さと、積を読む腕を追加したチケット）, [D15](_completed/D15-fixed-point-decimal-primitives.md)（`fix64<S>` のスケール）, [GD85](_completed/GD85-type-alias-parenthesized-length-parameter-substitution.md)（括弧付きの長さを持つ型別名に同じ形の積を渡すと、別名のパラメーターが置き換わらない欠陥を直す）, [GC33](_completed/GC33-type-level-constant-expressions-rejected.md)（型の中の定数式の欠陥を直す。`resolve_length` と `resolve_fixed_scale` の最後にある式全体の検査を前提にする）, [GD82](_completed/GD82-type-alias-length-constant-resolved-in-using-module.md)（型別名の右辺に書いた積の因子を、宣言元の定数の値に置き換える。置き換えた因子も `resolve_length` の `Tuple` の腕を通る）。どれも、先に直す順序の制約はない |
| 親 | [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（`docs/language.md:4264`・`:4285` が定める範囲の規則に合わせる修正で、言語仕様は変えない） |
| 影響 | 型別名・レコード・union の長さ引数か、`fix64`・`fix128` のスケールに、名前だけの積（`(A * B)`、`(A * B * C)`、`(A * (B * C))`）を書き、因子のどれかが負か上限（長さは 65,536、スケールは 18 か 38）を超え、積の値は範囲内になるプログラム |
| 主な影響ファイル | `src/check.rs`（`resolve_length`、`resolve_fixed_scale`）, `tests/fixed_arrays.rs`, `tests/fixed_point.rs` |
| 再現 | 「現状」を参照 |

## 現状

### 欠陥 1: 積の因子が、長さやスケールとして検査される（`src/check.rs:11471-11481`・`:11602-11612`）

型引数の構文解析（`src/parser.rs:4705-4710`）は、型として読める括弧を型として読みます。そのため、名前だけの積 `<(A * B)>` は `TypeExprKind::Tuple` になります。`resolve_length`（`:11376-11514`）の `Tuple` の腕（`:11471-11481`）が、この形を積に戻します。

- この腕は、因子を `resolve_length` の再帰で変換します（`:11472`・`:11474`）。`Named` の腕（`:11406-11428`）は、定数の値が負なら `E1005`、65,536 を超えれば `E1010` を返すので、積を計算する前に拒否されます。`Length` の腕（`:11383-11394`）も同じ上限を検査します。
- 積の値の検査は、その後ろ（`:11491-11512`）にあります。
- `resolve_fixed_scale`（`:11517-11635`）の `Tuple` の腕（`:11602-11612`）も同じ形で、因子を 1 つずつスケールの範囲（`fix64` は 0〜18、`fix128` は 0〜38）で検査します。
- `[ubyte; (A * B)]` と、`+ 0` などほかの演算を含む `<(A * B + 0)>` は `ConstExpr` として読まれ、式全体の値だけが検査されます。`f::<(A * B)>` の因子を変換する `resolve_const_arg`（`src/const_type_expr.rs:1108-1118`）にも、範囲の検査はありません。

再現プログラム（`Main.tz`）:

```text
const NEG2: i64 = 0 - 2
const NEG3: i64 = 0 - 3
type Row<const N: i64> = [ubyte; N]

let x: Row<(NEG2 * NEG3)> = FixedArray.init (\_ -> 0ubyte)
Debug.print x.length
```

コマンドは `target/debug/tsuzuri run Main.tz -O0`（`tsuzuri 2026.12.22+stable.1`）です。

- 実際の結果: 終了コード 1 で、標準エラー出力に次の診断が出ます。

```text
./Main.tz:5:13: error[E1005]: constant 'NEG2' evaluates to -2, which is negative; a fixed array length must be at least 0
```

- 期待する結果: 標準エラー出力（`Debug.print` の出力先）に `6` が出て、終了コード 0 で終わります。
- 根拠:
  - `docs/language.md:4285`: 「使用側では型引数の位置に長さ（整数リテラル、`i64` 定数、括弧付き定数整数式、外側の長さパラメーター）を書きます」
  - `docs/language.md:4264`: 「負の値へ評価される定数・定数式や `i64` 以外の定数は `E1005`」、「65,536（`MAX_FIXED_ARRAY_LENGTH`）を超える要素数 … は `E1010`」。範囲は、式の因子ではなく、式の値についての規則です。`NEG2 * NEG3` の値は 6 です。

同じ診断が、`run Main.tz -O3`、`run Main.tz -O0 --backend fast`、`check Main.tz`（ネイティブ、`--target wasm32`、`--target wasm64`）でも出ました。実行したのは macOS arm64 だけで、Linux と Windows では実行していません。

次の表のプログラムは、先頭に次の宣言を付けて `-O0` と `-O3` で実行しました。結果は 2 つの最適化レベルで同じでした。

```text
const NEG1: i64 = 0 - 1
const NEG2: i64 = 0 - 2
const NEG3: i64 = 0 - 3
const ZERO: i64 = 0
const TWO: i64 = 2
const THREE: i64 = 3
const TWENTY: i64 = 20
const BIG: i64 = 70000
const HALF: i64 = 1 <<< 32
const FLAG: bool = true
type Row<const N: i64> = [ubyte; N]
```

P1〜P10 は、修正後に受理されるプログラムです。「期待する結果」は、積に `+ 0` を付けて式として読ませたプログラムの、今のコンパイラでの出力です。

| 番号 | プログラム | 今の結果 | 期待する結果 |
| --- | --- | --- | --- |
| P1 | `record Grid<const N: i64> { cells: [ubyte; N] }`<br>`def f :: Grid<(BIG * ZERO)> -> i64`<br>`fn f g = g.cells.length`<br>`Debug.print (f (Grid { cells: [] }))` | `E1010`（`fixed array length 70000 exceeds …`） | `0` |
| P2 | `let x: Row<(NEG2 * THREE * NEG1)> = FixedArray.init (\_ -> 0ubyte)`<br>`Debug.print x.length` | `E1005`（`constant 'NEG2' …`） | `6` |
| P3 | P2 の型を `Row<(NEG2 * (THREE * NEG1))>` にする | `E1005`（`constant 'NEG2' …`） | `6` |
| P4 | P2 の型を `Row<(HALF * HALF)>` にする | `E1010`（`fixed array length 4294967296 exceeds …`） | `0`（`i64` の乗算は折り返す） |
| P5 | `def h<const A: i64> :: unit -> Row<(A * NEG3)>`<br>`fn h _ = FixedArray.init (\_ -> 0ubyte)`<br>`Debug.print (h::<(0 - 2)> ()).length` | `E1005`（`constant 'NEG3' …`） | `6` |
| P6 | `type Zero<const N: i64> = Row<(N * ZERO)>`<br>`let x: Zero<70000> = FixedArray.init (\_ -> 0ubyte)`<br>`Debug.print x.length` | `E1010`（`fixed array length 70000 exceeds …`） | `0` |
| P7 | P6 の `Zero<70000>` を `Zero<(TWO - 5)>` にする | `E1005`（`fixed array length evaluates to -3, …`） | `0` |
| P8 | `let x: fix64<(NEG1 * NEG2)> = 1.25`<br>`Debug.print x` | `E1003`（`scale -1 is out of range for fix64<S>; …`） | `1.25` |
| P9 | `let x: fix64<(TWENTY * ZERO)> = 2.0`<br>`Debug.print x` | `E1003`（`scale 20 is out of range for fix64<S>; …`） | `2` |
| P10 | P8 の `fix64` を `fix128` にする | `E1003`（`scale -1 is out of range for fix128<S>; …`） | `1.25` |

`docs/language.md:6145` は、スケールに書けるものとしてリテラル・定数・スケールパラメーターを挙げ、括弧付きの式には触れていません。実装は `fix64<(TWO * THREE)>` と `fix64<(NEG1 * NEG2 + 0)>` を受理し、P8〜P10 だけを因子の範囲で拒否するので、長さと同じ規則にそろえます。

R1〜R4 は、修正後も同じコードで拒否されるプログラムです。メッセージの数値が、因子の値から積の値に変わります。R1 と R3 は、定数の名前を書いた文面も、式の値を書いた文面に変わります。「修正後」は、`+ 0` を付けたプログラムの今の診断です。

| 番号 | プログラム | 今の結果 | 修正後 |
| --- | --- | --- | --- |
| R1 | P2 の型を `Row<(NEG2 * THREE)>` にする | `E1005`（`constant 'NEG2' evaluates to -2, …`） | `E1005`（`fixed array length evaluates to -6, which is negative; a fixed array length must be at least 0`） |
| R2 | P2 の型を `Row<(BIG * TWO)>` にする | `E1010`（`fixed array length 70000 exceeds …`） | `E1010`（`fixed array length 140000 exceeds 65536 elements; use '[T]' for larger arrays`） |
| R3 | P5 の最後の行を `Debug.print (h::<5> ()).length` にする | `E1005`（`constant 'NEG3' …`、宣言の位置） | `E1005`（`fixed array length evaluates to -15, …`、呼び出しの位置） |
| R4 | P8 の型を `fix64<(NEG1 * TWO)>` にする | `E1003`（`scale -1 is out of range …`） | `E1003`（`scale -2 is out of range for fix64<S>; expected S in 0..=18`） |

Q1〜Q12 の結果は、修正の後も変わってはいけません。

| 番号 | プログラム | 結果 |
| --- | --- | --- |
| Q1 | P2 の型を `[ubyte; (NEG2 * NEG3)]` にする | `6` |
| Q2 | P2 の型を `Row<(TWO * THREE)>` にする | `6` |
| Q3 | `def h :: [ubyte; N] -> [ubyte; M] -> Row<(N * M)>`<br>`fn h _ _ = FixedArray.init (\_ -> 0ubyte)`<br>`let a: [ubyte; 2] = [0, 0]`<br>`let b: [ubyte; 3] = [0, 0, 0]`<br>`Debug.print (h a b).length` | `6`（宣言のない名前は、暗黙の長さパラメーター） |
| Q4 | `def h<const A: i64, const B: i64> :: unit -> Row<(A * B)>`<br>`fn h _ = FixedArray.init (\_ -> 0ubyte)`<br>`Debug.print (h::<(0 - 2), (0 - 3)> ()).length` | `6` |
| Q5 | `def g<const K: i64> :: unit -> i64`<br>`fn g _ = K`<br>`Debug.print (g::<(NEG2 * NEG3)> ())` | `6` |
| Q6 | 別のモジュール `Lib.tz` に `const TWO: i64 = 2` を置き、P2 の型を `Row<(Lib.TWO * Lib.TWO)>` にする | `4` |
| Q7 | P2 の型を `Row<(NEG2)>` にする | `E1005`（`constant 'NEG2' evaluates to -2, …`） |
| Q8 | P2 の型を `Row<(TWO * i64)>` にする | `E1004`（`expected a length, found the type 'i64'`） |
| Q9 | P2 の型を `Row<(TWO * [i64])>` にする | `E1004`（`expected a length, such as '3', …`） |
| Q10 | P2 の型を `Row<(FLAG * TWO)>` にする | `E1005`（`constant 'FLAG' cannot be a length; …`） |
| Q11 | P2 の型を `Row<(TWO * Foo.X)>` にする（`Foo` はない） | `E1002`（`unknown constant 'Foo.X'; a length is …`） |
| Q12 | P8 の型を `fix64<(TWO * [i64])>` にする | `E1003`（`invalid scale for fix64<S>; …`） |

Q6 の定数を負の値 `Lib.NEG2`・`Lib.NEG3` にした `Row<(Lib.NEG2 * Lib.NEG3)>` も、`E1005`（`constant 'Lib.NEG2' …`）で拒否されます。この形では `+ 0` を付ける回避策が使えません。式の中の修飾した定数名が `E1002` になるためです（[GC33](_completed/GC33-type-level-constant-expressions-rejected.md) の C）。

### 形式モデルでの反例

`implProduct` は `resolve_length` の `Tuple` の腕、`specProduct` は積の値だけを検査する仕様のモデルです。Lean 4（`ConstTypeExpr.lean`）です。

```text
theorem cex_product_factor_checked_as_length :
    implProduct (-2) (-3) = .err .e1005 ∧ specProduct (-2) (-3) = .ok 6
theorem cex_product_factor_too_long :
    implProduct 70000 0 = .err .e1010 ∧ specProduct 70000 0 = .ok 0
```

F*（`ConstTypeExpr.fst`）です。

```text
let cex_product_factor_checked_as_length () : Lemma
  (impl_product (-2) (-3) == E1005 /\ spec_product (-2) (-3) == LOk 6
   /\ impl_product 70000 0 == E1010 /\ spec_product 70000 0 == LOk 0)
let product_sound (a b:int) : Lemma (LOk? (impl_product a b) ==> impl_product a b == spec_product a b)
```

因子がどちらも 0〜65,536 なら、実装と仕様の結果が一致することを証明しました（`product_agrees_on_lengths`）。`product_sound` は、実装が受理した積の長さが正しいことを示します。モデルの積は 2 因子で、桁あふれのない整数です。スケールはモデルに含まれていません。

## 進め方

1. **`resolve_length` の因子では、範囲を検査しないようにします**（`src/check.rs`）。本体を、引数 `ranged: bool` を足した `resolve_length_operand` に移し、`resolve_length` は `ranged = true` で呼ぶだけの関数にします。`ranged` が `false` のときの違いは次の 4 つです。
   - `Named` の腕の `I64(val)`（`:11407-11428`）: 範囲を検査せず、`const_type_expr::encode_i64(val)` を返します。`Type::Length(val as u64)` は、負の値を長さとして表せません。
   - `Length` の腕（`:11383-11394`）: 65,536 の上限を検査しません。因子が `Length` になるのは、P6 のように型別名の引数が置き換えられたときです。`i64::try_from` に失敗する値は、`src/const_type_expr.rs:603-609` と同じ `E1009`（`integer literal is out of range for 'i64'`）にします。`concrete_i64`（`src/const_type_expr.rs:44-55`）は `i64` を超える `Length` を値として読めないので、そのまま渡すと積が計算されずに残ります。
   - `Tuple` の腕（`:11471-11481`）: `ranged` の値に関係なく、因子を `ranged = false` で変換します。P3 の内側の積も因子なので、範囲を検査しません。
   - `check_immediate_trap`（`:11490`）の後: `ranged` が `false` なら、範囲を検査せずに `Ok(resolved)` を返します。`check_immediate_trap` は残します。
2. **`resolve_fixed_scale` も同じ方法で分けます**。`Named` の腕の `I64(val)`（`:11550-11561`）、`Length` の腕（`:11526-11537`）、`Tuple` の腕（`:11602-11612`）、`check_immediate_trap`（`:11623`）の後の範囲の検査が対象です。
3. **次の方法は取りません**。
   - 因子の変換に `resolve_const_arg` を使う方法。この関数は宣言のない名前を認めないので、Q3 が `E1002` になります。型を因子に書いた Q9 と Q12 のコードも変わります。
   - 構文解析で、名前だけの積を `ConstExpr` として読む方法。型引数の位置では、`(A * B)` がタプル型か長さの積かは、型の宣言を見るまで決まりません。[GC33](_completed/GC33-type-level-constant-expressions-rejected.md) の C を直す前にこの方法を取ると、Q6 も `E1002` になります。
4. **範囲を超える長さが受理されないことを確かめます**。決まった値の積は、式全体の検査（`:11491-11512`）が検査します。R3 と Q4 のように、呼び出しで値が決まる積は、`validate_evaluated_lengths`（`src/const_type_expr.rs:1136-1248`）が検査します。Q4 の引数を `(0 - 2), 3` にすると、今も `E1005`（`fixed array length evaluates to -6, …`）になります。
5. **テストを足します**。
   - `tests/fixed_arrays.rs`（`tests/suite_stdlib.rs` の `mod fixed_arrays`）の `integer_constants_name_lengths`（`:941`）の隣に、新しいテストを置きます。再現プログラムと P1〜P7 は、積を値のリテラルに書き換えたプログラム（P1 は `Grid<0>`、P5 は戻り値を `Row<6>`、P6 と P7 は `Row<0>`）と `llvm::emit_target`（`llvm::Entry::Console`）の結果が一致することを、`wasm` が `false` と `true` の両方で確かめます。今のコンパイラでも、積に `+ 0` を付けたプログラムとリテラルのプログラムの IR は、`build --emit llvm` の `-O0` で、ネイティブ（macOS arm64）と wasm32 のどちらも一致しました。R1〜R3 と Q7〜Q11 は、コードとメッセージ全体を比べます。Q1〜Q5 は、受理されることを確かめます。Q6 は `tsuzuri::analyze_modules` で 2 つのモジュールを渡します。
   - `tests/fixed_point.rs`（`tests/suite_numeric.rs` の `mod fixed_point`）の `accepts_all_valid_scales_and_rejects_invalid_arity_or_scale`（`:43`）に、P8〜P10 の型を使う関数の受理と、R4・Q12 の `FixedPointScaleOutOfRange` を足します。
6. **文書は変えません**。`docs/language.md:4264`・`:4285` の記述は、修正後の動作と一致します。プルリクエストの説明に、更新が要るページがないことを書きます。

## 受け入れ条件

- [ ] 再現プログラムが `6` を、P1〜P10 が「期待する結果」の値を、`tsuzuri run Main.tz -O0` と `-O3` で標準エラー出力へ書き、標準出力が空、終了コード 0 で終わる。
- [ ] R1〜R4 が、「修正後」の列のコードとメッセージで拒否される。
- [ ] Q1〜Q12 が、`tsuzuri run Main.tz -O0` と `-O3` で表と同じ結果になる。
- [ ] P6 の `Zero<70000>` を `Zero<9223372036854775808>` にしたプログラムが `E1009` で拒否される（今は `E1010`）。
- [ ] `cargo nextest run --locked --test suite_stdlib fixed_arrays::`、`cargo nextest run --locked --test suite_numeric fixed_point::`、`cargo nextest run --locked --test suite_types type_aliases::` が、足したテストを含めて、既存の期待値を変えずに通る。
- [ ] `cargo nextest run --locked --workspace` と `node scripts/check-pr-ready.mjs` が通る。

## 対象外

- 括弧付きの長さを持つ型別名（`type Padded<const N: i64> = [ubyte; (N + 4)]`）に `Padded<(A * B)>` を渡すと、別名のパラメーターが置き換わらない欠陥。[GD85](_completed/GD85-type-alias-parenthesized-length-parameter-substitution.md) で扱います。GD85 は `src/const_type_expr.rs` の置き換えを直し、`resolve_length` を変えません。
- 式の中の修飾した定数名と、選ばれない分岐のトラップ。[GC33](_completed/GC33-type-level-constant-expressions-rejected.md) の C と B で扱います。
- 型の中の定数式の比較。[GC24](_completed/GC24-type-level-const-comparisons-evaluated-at-64-bits.md) と [GD79](GD79-type-level-comparison-operand-sort.md) で扱います。
- 丸括弧で始まる型引数を 2 回読む構文解析の時間。[PR94](../_perfs/PR94-exponential-parenthesized-type-arguments.md) で扱います。PR94 の後も、名前だけの積は `Tuple` のままです。
- `Simd.alignr` のオフセットの短絡評価。[GD97](GD97-simd-alignr-offset-folder-evaluates-both-operands.md) で扱います。
