# GD99: 定数や `const` パラメーターと同じ名前のローカル変数があると、`f::<K>` が実行時変数の `E1005` にならず、隠れた定数の値で特殊化され、同じ式の中の 2 つの `K` が別の値になる

| 項目 | 内容 |
| --- | --- |
| ID | GD99 |
| 分類 | 不具合（型検査。仕様が `E1005` とするプログラムの受理）と、名前の規則についての仕様の矛盾 |
| 優先度 | P3（定数か `const` パラメーターと同じ名前のローカル変数があるときだけ起き、メモリの安全性には影響せず、ローカル変数の名前を変えれば避けられるため） |
| 規模 | S |
| 依存 | – |
| 関連 | [A49](_completed/A49-const-generic-function-specialization.md)（`::<...>` の `const` 実引数と、実行時変数の `E1005` を追加したチケット）, [A45](_completed/A45-fixed-array-const-expr-length-and-byte-limit.md)（局所型注釈の長さの定数式）, [D06](_completed/D06-compile-time-constants.md)（定数の導入。値の名前をローカル変数、関数、定数の順に探すと決めた）, [GC07](GC07-language-reference-contradictions.md)（文書と実装の食い違いをまとめて直す。`docs/language.md:1151` は表に入っていない）, [GC39](GC39-fix-certain-edits-punned-field-and-renamed-builtin.md)（B で、ローカル変数と `const` パラメーターを調べて改名の修正案を出すかを決める。変える関数は別で、どちらを先に直してもよい） |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 要承認: ローカル変数が定数と `const` パラメーターを隠せるかの決定。`docs/language.md:1151` は同名のローカル変数を `E1001` とするが、`docs/language.md:4058`・`TYP-019` と `tsuzuri-docs` の `docs/expressions/pattern-matching.md:72` は同名の新しい束縛を認めている。案 A（推奨）: 隠すのを認め、`::<...>` の中の隠れた名前だけを `E1005` にし、1151 行目を直す。案 B: 案 A に加えて、局所型注釈の中の隠れた名前も `E1005` にする。案 C: 同名のローカル変数を `E1001` にする。`::<K>` を受理しないことは、どの案でも同じ |
| 影響 | 定数か `const` パラメーターと同じ名前のローカル変数（`let`、仮引数、ラムダの引数、`for` の変数、パターンの束縛）が見える場所で、その名前を `関数名::<...>` の `const` 実引数に書くプログラム |
| 主な影響ファイル | `src/polymorph.rs`（`reject_runtime_local_in_const_arg`）, `tests/fixed_arrays.rs`, `tests/constants.rs`, `docs/language/01-overview-and-declarations.md`, `docs/language/05-control-and-expressions.md`, `docs/stability.md`, `tsuzuri-docs` の `docs/types/generics.md`・`docs/expressions/functions.md`・`docs/expressions/bindings-and-values.md` |
| 再現 | 「現状」を参照 |

## 現状

### 欠陥 1: `::<K>` の検査が、定数を隠しているローカル変数を報告しない（`src/polymorph.rs:3927-3974`）

値の位置と `const` 実引数の位置で、名前を探す範囲が違います。

- 値の位置: `Checker::name`（`src/check/checker_expr.rs`）は、ローカル変数（`:15397-15399`）、`const` パラメーター（`:15400-15419`）、関数と定数の順に探します。
- `const` 実引数の位置: `bind_scoped_const_params`（`src/const_type_expr.rs:1000-1072`）が `const` パラメーターの名前を置き換え、`resolve_named_const_or_param_mode`（`:909-996`）が定数を探します。どちらもローカル変数を調べません。
- ローカル変数を報告するのは `reject_runtime_local_in_const_arg` だけです。その条件（`src/polymorph.rs:3934-3937`）は、「`const` パラメーターでなく、定数でもなく、ローカル変数である」ときに限るので、定数か `const` パラメーターを隠しているローカル変数は報告されません。

再現プログラム（`Main.tz`）:

```text
def add<const N: i64> :: i64 -> i64
fn add x = x + N
def g<const K: i64> :: i64 -> i64
fn g r =
    let K = r * 100
    add::<K> 1 + K

Debug.print (g::<7> 5)
```

コマンドは `target/debug/tsuzuri run Main.tz -O0`（`tsuzuri 2026.12.22+stable.1`）です。

- 実際の結果: 標準エラー出力（`Debug.print` の出力先）に `508` が出て、終了コード 0 で終わります。1 つ目の `K` は `const` パラメーターの 7、2 つ目の `K` はローカル変数の 500 です（`(1 + 7) + 500`）。
- 期待する結果: 6:11 の `E1005` で拒否されます。5 行目と 6 行目の `K` を `v` に変えると、今のコンパイラも次の診断を出します。

```text
./Main.tz:6:11: error[E1005]: runtime variable 'v' cannot be passed as a compile-time const argument; pass a literal, a 'const' binding, or an outer const parameter
```

- 根拠: `docs/language.md:1489` は「実行時変数を `const` 実引数に渡した場合は `E1005`」と定めます。`docs/language.md:1151` の「同名の関数やローカル変数との衝突は `E1001`」に従う場合は、5 行目が `E1001` です。どちらの規則でも、このプログラムは受理されません。

`run Main.tz -O3` と `run Main.tz -O0 --backend fast` も `508` を出力し、`check Main.tz`（ネイティブ、`--target wasm32`、`--target wasm64`）は何も出力せずに終了コード 0 で終わります。実行したのは macOS arm64 だけで、Linux と Windows では実行していません。

次の表の形も受理されます。どれも `-O0` と `-O3` で同じ結果でした。`add` は再現プログラムと同じ関数で、S3 以降は先頭に `const K: i64 = 7` があります。

| 番号 | プログラム | 今の結果 |
| --- | --- | --- |
| S1 | 再現プログラムの `g` を `fn g K = add::<K> 1 + K` にする（仮引数） | `13` |
| S2 | 再現プログラムの `g` の本体で `let f: i64 -> i64 = \K -> add::<K> 1 + K` の `f r` を返す（ラムダの引数） | `13` |
| S3 | `def g :: i64 -> i64`<br>`fn g r =`<br>`    let K = r * 100`<br>`    add::<K> 1 + K`<br>`Debug.print (g 5)` | `508` |
| S4 | S3 の `add::<K>` を `add::<(K + 1)>` にする | `509` |
| S5 | `const TWO: i64 = 2` を足し、S3 の `add::<K>` を `add::<(K * TWO)>` にする | `515` |
| S6 | S3 の本体を `let f = add::<K>` と `f 1 + K` にする（関数値） | `508` |
| S7 | `def g :: Maybe<i64> -> i64`<br>`fn g m = match m with`<br>`    \| Some K -> add::<K> 0 + K`<br>`    \| None -> 0`<br>`Debug.print (g (Some 500))` | `507` |
| S8 | `let K = 500`<br>`Debug.print (add::<K> 1 + K)`（トップレベル） | `508` |
| S9 | `const B: bool = true`<br>`def pick<const F: bool> :: i64 -> i64`<br>`fn pick x = if F then x else 0 - x`<br>`def g :: i64 -> i64`<br>`fn g r =`<br>`    let B = r > 100`<br>`    if B then 0 else pick::<B> r`<br>`Debug.print (g 5)` | `5`（ローカル変数の `B` は `false`、定数の `B` は `true`） |
| S10 | S3 の最後の式を `add::<K> 1` にする | `8` と、`W1001`（`unused local 'K'; …`） |

### 決める必要がある点: 定数と同じ名前のローカル変数を認めるか

文書の記述は一致していません。

| 場所 | 記述 |
| --- | --- |
| `docs/language.md:1151` | 「定数は関数と同一の値名前空間に属するため、同名の関数やローカル変数との衝突は `E1001` エラーとなります。」 |
| `docs/language.md:4058`、`spec/rules/TYP.md` の `TYP-019` | 同じスコープで同じ名前の新しい束縛を宣言し、既存の「変数」や名前を隠すことを認める。定数には触れていない |
| `tsuzuri-docs` の `docs/expressions/pattern-matching.md:72` | パターンの識別子は「たとえ同名の `const` 定数がスコープ内に存在していても」「新しい変数束縛」になる |
| `tsuzuri-docs` の `docs/expressions/bindings-and-values.md:213` | 「同名の関数や定数との重複は `E1001` です。」ローカル変数には触れていない |
| [D06](_completed/D06-compile-time-constants.md) の設計 | 名前をローカル変数、関数、定数の順に探す。`E1001` は定数と関数の名前の重複だけ |
| `docs/architecture.md:1474` | 型の中の長さの名前を、定数、型宣言の長さパラメーター、関数の暗黙の長さパラメーターの順に解決する。ローカル変数には触れていない |

1151 行目の「やローカル変数」は、2026-10-06 のコミット `0116bf27` で文章を書き直したときに入りました。実装は、定数と関数の重複を `E1001` にしますが、定数とローカル変数の重複は報告しません。

局所型注釈の長さとスケールも、隠れた定数を読みます。定数でない名前のローカル変数 `v` を `[i64; v]` に書くと、`E1005` ではなく `E1015`（`type annotation mentions a variable absent from this function's signature`）になります。この位置のローカル変数の扱いを定める記述は、上の表のほかに見つかっていません。

次の表は、今受理されるプログラムと、案ごとの結果です。案の列は規則から決めたもので、実装して確かめたものではありません。

| 番号 | プログラム | 今の結果 | 案 A | 案 B | 案 C |
| --- | --- | --- | --- | --- | --- |
| L1 | `def h<const K: i64> :: i64 -> i64`<br>`fn h r =`<br>`    let K = r * 100`<br>`    let a: [i64; K] = FixedArray.init (\i -> i)`<br>`    a.length * 1000 + K`<br>`Debug.print (h::<7> 5)` | `7500` | 同じ | `E1005` | `E1001` |
| L2 | `const K: i64 = 7`<br>`let K = 500`<br>`let a: [i64; K] = FixedArray.init (\i -> i)`<br>`Debug.print (a.length, K)` | `(7, 500)` | 同じ | `E1005` | `E1001` |
| L3 | `def f :: [i64; N] -> i64`<br>`fn f a =`<br>`    let N = a.length`<br>`    let b: [i64; N] = FixedArray.init (\i -> a[i] * 2)`<br>`    b[N - 1]`<br>`let v: [i64; 3] = [1, 2, 3]`<br>`Debug.print (f v)` | `6` | 同じ | `E1005` | `E1001` |
| V1 | `const W: i64 = 3`<br>`def f :: i64 -> i64`<br>`fn f W = W + 1`<br>`let W = W * 2`<br>`Debug.print (f 2, W)` | `(3, 6)` | 同じ | 同じ | `E1001` |
| V2 | `const W: i64 = 3`<br>`let r = match Maybe.Some 5 with`<br>`    \| Some W -> W`<br>`    \| None -> 0`<br>`for W in 0 ..< 2 do`<br>`    Debug.print W`<br>`Debug.print r` | `0`、`1`、`5` | 同じ | 同じ | `E1001` |
| V3 | `def g<const K: i64> :: [i64; K] -> i64`<br>`fn g K = K.length`<br>`let v: [i64; 3] = [1, 2, 3]`<br>`Debug.print (g::<3> v)` | `3` | 同じ | 同じ | `E1001` |

推奨は案 A です。`docs/language.md:1489` が `E1005` と定める形だけを拒否し、L1〜L3 と V1〜V3 の結果を変えません。案 B は、1 つのスコープで名前の意味が 1 つになりますが、ローカル変数の値と長さが同じ L3 のようなプログラムも拒否します。案 C は、`tsuzuri-docs` の `pattern-matching.md:72` と矛盾し、定数の名前を束縛に使うプログラムをすべて拒否します。

`std/`・`examples/`・`benchmarks/`・`tests/fixtures/`・`tests/conformance/` の 808 個のソースを正規表現で調べた範囲では、同じファイルの定数・`const` パラメーター・長さパラメーターと同じ名前のローカル変数はありませんでした。`tests/*.rs` の中のソースは調べていません。

### 形式モデルでの反例

`implTypePos` は今の `const` 実引数の位置、`specTypePos` は値の位置と同じ順に名前を探し、実行時変数を `E1005` にする規則、`valuePos` は値の位置のモデルです。3 つの値は順に、ローカル変数、`const` パラメーター、定数です。

Lean 4（`ConstTypeExpr2.lean`）です。

```text
theorem cex_shadowed_const_read_in_type_position :
    implTypePos ⟨some 500, some 7, none⟩ = .constant 7 ∧
    specTypePos ⟨some 500, some 7, none⟩ = .e1005 ∧
    valuePos ⟨some 500, some 7, none⟩ = .runtime 500
```

F*（`ConstTypeExpr2.fst`）です。

```text
let cex_shadowed_top_level_const ()
  : Lemma (impl_type_pos shadowed_top == Constant 7 /\ spec_type_pos shadowed_top == E1005)
```

同じ名前のローカル変数がなければ、3 つの結果が一致することを証明しました（Lean 4 の `type_position_agrees_without_local`、F* の `impl_type_pos` の型）。モデルは `::<...>` と局所型注釈を区別しないので、案 A と案 B のどちらを選ぶかの根拠にはなりません。

## 進め方

手順 1 は、案 A と案 B で同じです。手順 2 以降は、案 A の場合の手順です。

1. **`reject_runtime_local_in_const_arg` で、ローカル変数を先に調べます**（`src/polymorph.rs:3933-3948`）。`check_name` の条件を、`!name.contains(['.', ':']) && self.local(name).is_some()` にします。定数か `const` パラメーターを隠している場合は、同じ `E1005` に、`local 'K' hides the constant of the same name; rename the local` のような help を付けます。`is_scoped_const` と `const_scalar` の検査は、この help を付けるかの判定に使います。
   - この関数は `const` パラメーターの実引数だけに呼ばれる（`:3850-3852`）ので、型の実引数は変わりません（U5）。
   - `self.local` は、その位置で見えるスコープだけを調べるので、ローカル変数の宣言より前（`let` の右辺を含みます）と、ブロック、ラムダ、`match` の腕の外では、今と同じように定数が使われます（U1〜U4、U6、U7）。
2. **型注釈の解決は変えません**。`annotation`（`:4162-4193`）と `resolve_length`・`resolve_fixed_scale`（`src/check.rs`）は、そのままにします。
3. **文書を直します**。
   - `docs/language/01-overview-and-declarations.md:1151` の「同名の関数やローカル変数との衝突は `E1001` エラーとなります。」を、「同名の関数や定数との衝突は `E1001` エラーとなります。ローカル変数、仮引数、パターンの束縛は、同じ名前の定数や `const` パラメーターを隠せます。」に変えます。
   - 同じファイルの 1489 行目の「実行時変数を `const` 実引数に渡した場合は `E1005`」に、「（同じ名前の定数や `const` パラメーターを隠しているローカル変数を含みます）」を足します。
   - `docs/language/05-control-and-expressions.md` の「固定長配列 `[T; N]`」に、「型注釈の中の長さとスケールの名前は、ローカル変数を調べずに、定数と長さパラメーターから解決されます。」を足します。
   - `node scripts/gen-docs.mjs` で `docs/language.md` を作り直します。
   - `docs/stability.md` の「既知の例外」に、S1〜S10 の形が受理から `E1005` に変わることと、ローカル変数の名前を変える直し方を書きます。
   - `tsuzuri-docs` の `docs/types/generics.md:152`・`docs/expressions/functions.md:113`・`docs/expressions/bindings-and-values.md:213` に、上と同じ内容を足します。
4. **テストを足します**。
   - `tests/fixed_arrays.rs`（`tests/suite_stdlib.rs` の `mod fixed_arrays`）の `a49_const_generic_function_specialization_pruning_and_e2e`（`:1514`）の拒否の表（`:1626` から）に、再現プログラムと S1〜S10 を足します。`E1005` と、メッセージの `runtime variable 'K' cannot be passed as a compile-time const argument`（S9 は `'B'`）を確かめます。
   - 同じファイルに、U1〜U7 と L1・L3 が受理されることを確かめるテストを足します。
   - `tests/constants.rs`（`tests/suite_frontend.rs` の `mod constants`）の `validates_unused_constants_cycles_and_value_names`（`:92`）に、V1 と V2 の受理を足します。定数と関数の重複を `E1001` にする行（`:107-108`）は変えません。

U1〜U7 は、今も修正後も同じ結果になるプログラムです。`add` は再現プログラムと同じ関数です。

| 番号 | プログラム | 結果 |
| --- | --- | --- |
| U1 | `const W: i64 = 3`<br>`def f :: i64 -> i64`<br>`fn f r =`<br>`    let a = add::<W> r`<br>`    let W = r * 1000`<br>`    a + W`<br>`Debug.print (f 2)` | `2005` |
| U2 | U1 の本体を `let a = { let W = r * 1000; W }` と `add::<W> a` にする | `2003` |
| U3 | `const K: i64 = 7`<br>`def g :: i64 -> i64`<br>`fn g r =`<br>`    let f = \K -> K + 1`<br>`    f r + add::<K> 1`<br>`Debug.print (g 5)` | `14` |
| U4 | `def f :: [i64; N] -> i64`<br>`fn f a = add::<N> a[0]`<br>`let v: [i64; 3] = [1, 2, 3]`<br>`Debug.print (f v)` | `4` |
| U5 | `def id2<'a> :: 'a -> 'a`<br>`fn id2 x = x`<br>`def f :: i64 -> i64`<br>`fn f i64 = id2::<i64> i64`<br>`Debug.print (f 2)`（型の名前を仮引数に使う） | `2` |
| U6 | `const K: i64 = 7`<br>`let K = add::<K> 1`<br>`Debug.print K`（束縛の右辺） | `8` |
| U7 | `const K: i64 = 7`<br>`def g :: Maybe<i64> -> i64`<br>`fn g m = match m with`<br>`    \| Some K -> K`<br>`    \| None -> add::<K> 0`<br>`Debug.print (g None, g (Some 1))`（別の腕の束縛） | `(7, 1)` |

U4 の本体を `let N = a.length` と `add::<N> a[0]` にすると、今は `4` と `W1001`（`unused local 'N'`）になり、修正後は `E1005` になります。`let N` の行を消すと U4 になり、結果は同じ `4` です。

案 B を選んだときは、`annotation` でも、長さとスケールの名前にローカル変数があれば同じ `E1005` を返します。`let W: [i64; W] = …` の注釈は、`W` を束縛する前に解決されるので、今と同じように受理します（今の結果は、`FixedArray.init (\i -> i + 2)` の `W[2]` が `4`）。案 C を選んだときは、`E1001` を出す場所を、`let`、仮引数、ラムダの引数、`for`、パターンのすべてに足し、`pattern-matching.md:72` を直します。

## 受け入れ条件

案 A の場合の条件です。

- [ ] 再現プログラムが、`tsuzuri run Main.tz -O0` で 6:11 の `E1005` になり、終了コード 1 で終わる。
- [ ] S1〜S10 が `E1005` で拒否される。
- [ ] U1〜U7、L1〜L3、V1〜V3 が、`tsuzuri run Main.tz -O0` と `-O3` で表の値を標準エラー出力へ書き、終了コード 0 で終わる。
- [ ] `cargo nextest run --locked --test suite_stdlib fixed_arrays::` と `cargo nextest run --locked --test suite_frontend constants::` が、足したテストを含めて通る。
- [ ] `node scripts/gen-docs.mjs --check` が通り、`docs/language.md` の「コンパイル時定数」に「ローカル変数との衝突」が残っていない。
- [ ] `tsuzuri-docs` で変えたページが、`node scripts/check-docs.mjs` で通る。
- [ ] `cargo nextest run --locked --workspace` と `node scripts/check-pr-ready.mjs` が通る。

## 対象外

- 型の中の定数式の評価と、式の中の修飾した定数名。[GC33](GC33-type-level-constant-expressions-rejected.md)・[GC24](GC24-type-level-const-comparisons-evaluated-at-64-bits.md)・[GD79](GD79-type-level-comparison-operand-sort.md) で扱います。どれもローカル変数との関係は扱いません。
- 型別名の右辺の定数名が、使う側のモジュールで解決される欠陥。[GD82](GD82-type-alias-length-constant-resolved-in-using-module.md) で扱います。
- 積の因子を 1 つずつ長さとして検査する欠陥。[GD98](GD98-type-argument-product-factors-checked-as-lengths.md) で扱います。
- 定数でない名前のローカル変数を局所型注釈の長さに書いたときの `E1015` のコードとメッセージ。拒否されるので、このチケットでは変えません。
- ローカル変数どうしの隠蔽の警告 `W1004`。
