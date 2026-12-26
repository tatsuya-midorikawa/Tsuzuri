# GA79: コンパイル時評価（`src/const_machine.rs`）が、`Vec` を持つ局所変数を `match`・`if let`・`for` で読んだ後の再使用と、`Vec` を持たない値で作った局所変数のフィールド・要素への `Vec` を持つ値の代入を、実行時には動くのに `E1026` で拒否する

| 項目 | 内容 |
| --- | --- |
| ID | GA79 |
| 分類 | 不具合（コンパイル時評価が正しいプログラムを拒否する。診断の文言も原因を示さない） |
| 優先度 | P2（型検査と所有権検査を通り実行時に動く `const def` が定数からは評価できないが、誤った値の定数は作られず、書き換えで回避できる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW19](../_perfs/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 関連 | [D26](_completed/D26-const-def-vec-string-and-static-automata.md)（局所 `Vec` を追加したチケット）, [D22](_completed/D22-const-def-in-place-mutation-and-pure-builtins.md)（フィールド・要素への代入を追加したチケット）, [GA65](_completed/GA65-const-machine-fill-return-and-utf8-mask.md)（同じ `src/const_machine.rs` の別の欠陥） |
| 親 | [PW19](../_perfs/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（`docs/language.md:1208-1218` に書かれた動作へ合わせる修正で、仕様の文言は変えない） |
| 影響 | `const` の初期化式から呼ばれる `const def` のうち、`Vec` を含む局所変数（`Vec` そのもの、`Vec` を含むタプル・レコード・union・配列）を `match`・`if let`・`for` などで読んだ後にもう一度使うものと、`Vec` を含まない値（`Maybe.None` など）で作った `let mut` 局所変数のフィールド・要素へ `Vec` を含む値を代入するもの。同じ `const def` を実行時に呼ぶだけのプログラムは影響を受けない |
| 主な影響ファイル | `src/const_machine.rs`（`Run::eval` の `K::Match`・`K::ForEach`、`Run::assign_into_eval`）, `tests/const_eval.rs` |
| 再現 | 「現状」を参照 |

## 現状

コンパイル時評価器は、局所変数の値を 2 通りの表現で持ちます（`src/const_machine.rs:76-100` の `EvalValue`）。

- 凍結表現: `EvalValue::Expr`。リテラルの木 1 個で、`Vec` を含みません。
- 混在表現: `EvalValue::Vec` と、`Vec` を含む部品を持つ `EvalValue::Tuple`・`Record`・`Array`・`Construct`。

集約を作る `aggregate_array`・`aggregate_tuple`・`aggregate_record`・`aggregate_construct`（`:1229-1376`）は、部品がすべて凍結表現なら凍結表現を返します（`:1238`、`:1271`、`:1305`、`:1343-1369`）。どちらの表現になるかは、型ではなく、値を作った時点の部品で決まります。次の 2 件は、この 2 つの表現の扱いが原因です。

再現はすべて、HEAD `e01404da` の `target/debug/tsuzuri`（`tsuzuri 2026.12.22+stable.1`、macOS arm64）で、プログラムを 1 個ずつ別のディレクトリに `Main.tz` として置き、そのディレクトリで実行した結果です。

### 欠陥 1: 局所変数の読み取りが、`match`・`if let`・`for` の対象でも変数をムーブ済みにする（`src/const_machine.rs:629-645`）

- `Run::eval` の `K::Local` の arm（`:629-645`）では、凍結表現の値は複製されます（`:640-643`）。混在表現の値は `std::mem::replace(slot, EvalValue::Moved)` で取り出され、変数には `EvalValue::Moved` が残ります（`:636-639`）。この arm には、その読み取りが実行時にムーブになるかどうかの情報がありません。
- `K::Match`（`:773-776`）は、照合対象の式を `Task::Eval(&m.value)` で評価します。対象が局所変数そのものだと上の arm を通り、取り出された値は `subject`（`:1881-1896`）で `match` の隠しローカルに束縛されるので、元の変数は `Moved` のままです。`if let`・`while let`・`let ... else`・分解 `let` も `match` として検査されるので（`src/syntax.rs:3387-3410` の `MatchOrigin`）、同じ経路を通ります。
- `K::ForEach`（`:757-771`）がソースを取り出さずに読むのは、ソースの型が `Vec` のときだけです（`:759-767`、`Task::EachPlaceStart`）。`Vec` を含む配列は `Task::Eval(source)`（`:770`）で評価され、ムーブ済みになります。
- 次にその変数を読むと、`:632`（値の読み取り）や `:2078`（`resolve_place_ref`）から `moved_error`（`:445-456`）が呼ばれます。`moved_error` は関数の所有権検査をやり直し、検査が通ると `unsupported(span)`（`:380-386`）を返します。そのため診断は `E1026`（kind `const_operation_not_allowed`）になり、位置は `match` ではなく後続の使用を指します。
- フィールドや要素を通した読み取り（`b.tag`、`xs[i]`、`Vec.len (ref v)`）では、`read_place`（`:2230-2348`）が複製を返し（`Vec` は `Rc` ハンドルの複製、`:2291-2293`）、変数はムーブ済みになりません。

最小の再現:

```text
const def peek :: i64 -> i64
fn peek n =
    let mut v: Vec<i64> = Vec.empty()
    Vec.push_mut n (ref mut v)
    let t = (v, 5)
    let k = match t with | (_, m) -> m
    let (w, _) = t
    k + Vec.len (ref w)

const C: i64 = peek 3
Debug.print C
```

コマンド: `target/debug/tsuzuri run Main.tz -O0`

観測した結果（終了コード 1）:

```text
./Main.tz:7:18: error[E1026]: this operation is not allowed in a const def; move it to a runtime def
  7 |     let (w, _) = t
    |                  ^
```

`target/debug/tsuzuri check Main.tz --json` は、`"code":"E1026"`、`"kind":"const_operation_not_allowed"`、7 行 18 列を報告します。

期待する結果は `6` です。最後の 2 行を `Debug.print (peek 3)` に替えた、定数を持たないプログラムは `6` を出力します。仕様の根拠は次のとおりです。

- `docs/language.md:1210`（「本体に書けるもの」の「束縛と制御」の「使えるもの」）: 「`if`、`match`（パターンとガード。active pattern は関数の呼び出しなので使えません）、`while`、範囲の `for`、配列・`Vec`・共有スライス・文字列の `for`」。同じ行の「使えないもの」は「局所 `let mut` 以外への代入」だけです。
- `docs/language.md:1208`（「値」の「使えるもの」）: 「局所 `Vec<T>`（`const def` 実行フレーム内でのみ保持でき、`Vec.to_array` で凍結してから返却する）」。
- `docs/language.md:1214`: 「ループの変数、`match` の束縛、再代入および局所 `let mut` 要素・フィールド更新の意味は実行時と同じです」。
- `docs/language.md:1216`: 「同じ `const def` を実行時に呼んだ結果と、定数の値が一致することが契約です。」
- `docs/language.md:6554`: 「`match` は一致させる値を読むだけで、`string` などの非 Copy の値を取り出して束縛するパターンを書いたときだけムーブになります」。
- `docs/language.md:1242`: 評価中の `E1026` は「評価中の trap、循環、資源上限の超過」です。観測した `E1026` はどれにも当たりません。

検証者は、最小の再現のほかに、次のテンプレートの `<本体>` の行を各形の行に置き換えたプログラムを実行しました。実行時の値は、最後の 2 行を `Debug.print (f 3)` に替えたプログラムの出力です。

```text
record Box { items: Vec<i64>, tag: i64 }

const def f :: i64 -> i64
fn f n =
    let mut v: Vec<i64> = Vec.empty()
    Vec.push_mut n (ref mut v)
<本体>

const C: i64 = f 3
Debug.print C
```

各形の本体です。`//` の行は形の名前で、プログラムには入れません。

```text
// tuple_match_twice
    let t = (v, 5)
    let k = match t with | (_, m) -> m
    let k2 = match t with | (_, m) -> m + 1
    k + k2

// record_match
    let b = Box { items: v, tag: 5 }
    let k = match b with | Box { tag: m } -> m
    k + Vec.len (ref b.items)

// maybe_match
    let mv: Maybe<Vec<i64>> = Maybe.Some v
    let k = match mv with | Maybe.Some _ -> 1 | Maybe.None -> 0
    let k2 = match mv with | Maybe.Some x -> Vec.len (ref x) | Maybe.None -> 0
    k + k2

// vec_match_wild
    let k = match v with | _ -> 5
    k + Vec.len (ref v)

// if_let
    let mv: Maybe<Vec<i64>> = Maybe.Some v
    let k = if let Maybe.Some _ = mv then 1 else 0
    let k2 = match mv with | Maybe.Some x -> Vec.len (ref x) | Maybe.None -> 0
    k + k2

// loop_match
    let t = (v, 5)
    let mut s = 0
    for i in 0 ..< 3 do
        s = s + (match t with | (_, m) -> m)
    s

// for_array_of_vec
    let a = [v]
    let mut s = 0
    for x in a do
        s = s + Vec.len (ref x)
    s + a.length

// guard_fail
    let t = (v, 5)
    let k = match t with
            | (_, m) when m > 100 -> 1
            | _ -> 2
    let (w, _) = t
    k + Vec.len (ref w)

// let_wild
    let t = (v, 5)
    let (_, m) = t
    let (w, _) = t
    m + Vec.len (ref w)

// let_else
    let mv: Maybe<Vec<i64>> = Maybe.Some v
    let Maybe.Some _ = mv else return 0
    let k2 = match mv with | Maybe.Some x -> Vec.len (ref x) | Maybe.None -> 0
    k2 + 1

// while_let
    let mv: Maybe<Vec<i64>> = Maybe.Some v
    let mut i = 0
    while let Maybe.Some _ = mv do
        i = i + 1
        if i >= 2 then break else ()
    let k2 = match mv with | Maybe.Some x -> Vec.len (ref x) | Maybe.None -> 0
    i + k2

// arm_reads_local
    let b = Box { items: v, tag: 5 }
    match b with
    | Box { tag: m } -> m + Vec.len (ref b.items)

// arm_mutates_local
    let k = match v with | _ -> { Vec.push_mut 9 (ref mut v); 5 }
    k + Vec.len (ref v)

// ctl_place_match
    let b = Box { items: v, tag: 5 }
    let k = match b.tag with | m -> m
    k + Vec.len (ref b.items)

// ctl_frozen_tuple
    let t = (n, 5)
    let k = match t with | (_, m) -> m
    let (w, _) = t
    k + w - 2

// ctl_for_vec
    let mut s = 0
    for x in v do
        s = s + x
    s + Vec.len (ref v)
```

`target/debug/tsuzuri run Main.tz -O0` の結果です。定数の列の `E1026` は、すべて `this operation is not allowed in a const def; move it to a runtime def` です。

| 形 | 実行した人 | 定数（`const C: i64 = f 3`） | 実行時（`Debug.print (f 3)`） |
| --- | --- | --- | --- |
| `tuple_match_twice` | 検証者 | 9:20 で `E1026` | `11` |
| `record_match` | 検証者 | 9:9 で `E1026` | `6` |
| `maybe_match` | 検証者 | 9:20 で `E1026` | `2` |
| `vec_match_wild` | 検証者 | 8:9 で `E1026` | `6` |
| `if_let` | 検証者 | 9:20 で `E1026` | `2` |
| `loop_match` | 検証者 | 10:24 で `E1026` | `15`（未使用の `i` に `W1001` の警告が出る） |
| `for_array_of_vec` | 検証者 | 11:9 で `E1026` | `2` |
| `guard_fail` | 検証者 | 11:18 で `E1026` | `3` |
| `let_wild` | 起票時に追加 | 9:18 で `E1026` | `6` |
| `let_else` | 起票時に追加 | 9:20 で `E1026` | `2` |
| `while_let` | 起票時に追加 | 9:30 で `E1026` | `3` |
| `arm_reads_local` | 起票時に追加 | 9:29 で `E1026` | `6` |
| `arm_mutates_local` | 起票時に追加 | 7:59 で `E1026` | `7` |
| `ctl_place_match`（対照） | 検証者 | `6` | `6` |
| `ctl_frozen_tuple`（対照） | 検証者 | `6` | `6` |
| `ctl_for_vec`（対照） | 検証者 | `4` | `4` |

起きる条件と起きない条件:

- 起きるのは、混在表現の局所変数そのものを `match` の照合対象か `for` のソース（型が `Vec` 以外）にし、その後で同じ変数を読む場合です。後続の読み取りは、ループの次の回（`loop_match`、`while_let`）、arm の本体（`arm_reads_local`、`arm_mutates_local`）、ガードが偽になった後（`guard_fail`）でも同じです。
- `match` の後で変数を使わなければ受理されます（`tuple_match_twice` の後ろ 2 行を `k + 1` に替えると、定数も実行時も `6`。起票時に実行）。
- 最小の再現の 6 行目を `let k = 5` に替えると、定数も実行時も `6` です。照合対象がフィールド（`ctl_place_match`）、`Vec` を含まないタプル（`ctl_frozen_tuple`）、型が `Vec` のソースの `for`（`ctl_for_vec`）は受理されます。
- パターンが `Vec` を束縛して取り出す場合（最小の再現の 6 行目を `let k = match t with | (w0, m) -> m + Vec.len (ref w0)` に替える）は、`const def` のままでも、1 行目を `def` にして最後の 2 行を `Debug.print (peek 3)` に替えても、所有権検査が 7:18 で `E1012`（`use of moved or partially moved value 't'`）を報告します。これは正しい拒否です。
- 回避の書き方は限られます。`match ref t with` は `const def` では 6:19 で `E1026`（`a borrow is not allowed in a const def; read the value directly`）になり、タプルの要素 `t.1` は `E0002` です。
- 最小の再現と表の 16 形（対照の 3 形を含む）は、定数のプログラムも実行時のプログラムも、`-O0` と `-O3` で同じ結果でした。最小の再現は、`check Main.tz --json` の `--target native`・`wasm32`・`wasm64` で同じ診断でした。ほかのホストとバックエンドでは実行していません。

### 欠陥 2: 凍結表現の局所変数のフィールド・要素への代入が、右辺にも凍結表現を要求する（`src/const_machine.rs:2599-2661`）

- `assign_place`（`:2530-2582`）は、代入先の局所変数のスロットと、フィールド・添字の段の並びを `assign_into_eval`（`:2585-2776`）へ渡します。段が残っていなければ `*slot = rhs`（`:2596`）で、どの表現の値も入ります。
- スロットが凍結表現のとき（`:2600`）は、最初に `rhs.into_frozen(target_span)?`（`:2601`）が呼ばれます。`into_frozen`（`:154-163`）は、凍結表現でない値に `E1026`（kind `const_unbuildable_type`、`a const value cannot contain a Vec; freeze it with Vec.to_array`）を返します。この文言は、定数の最終値に `Vec` が残った場合（`Machine::run` の `:407-409`）のためのものです。
- 凍結表現のスロットを混在表現に変える処理がないので、`Holder { slot: Maybe.None, n: 1 }` や `new [Maybe<Vec<i64>>](2, \_ -> Maybe.None)` のように `Vec` を含まない値で作った局所変数には、`Vec` を含む値をフィールド・要素へ代入できません。混在表現のスロット（`Record` `:2697-2716`、`Tuple` `:2717-2749`、`Array` `:2750-2773`）は、段をたどって `:2596` に着くので、同じ型の同じ代入が受理されます。
- `Vec` の要素（`:2662-2696`）は要素のスロットで同じ関数を呼ぶので、凍結表現の要素（`Vec.push_mut` で入れた `Holder { slot: Maybe.None, n: 1 }`）でも同じ結果になります。
- 局所変数全体への代入（`Task::Assign`、`:483-488`）と、レコード更新式（`K::RecordUpdate`、`:1093-1148`）は、新しい値を作るので影響を受けません。

最小の再現:

```text
record Holder { slot: Maybe<Vec<i64>>, n: i64 }

const def fill :: i64 -> i64
fn fill n =
    let mut v: Vec<i64> = Vec.empty()
    Vec.push_mut n (ref mut v)
    let mut h = Holder { slot: Maybe.None, n: 1 }
    h.slot = Maybe.Some v
    match h.slot with
    | Maybe.Some w -> Vec.len (ref w) + h.n
    | Maybe.None -> 0

const C: i64 = fill 3
Debug.print C
```

コマンド: `target/debug/tsuzuri run Main.tz -O0`

観測した結果（終了コード 1）:

```text
./Main.tz:8:5: error[E1026]: a const value cannot contain a Vec; freeze it with Vec.to_array
  8 |     h.slot = Maybe.Some v
    |     ^
```

`target/debug/tsuzuri check Main.tz --json` は、`"code":"E1026"`、`"kind":"const_unbuildable_type"`、8 行 5 列を報告します。

期待する結果は `2` です。最後の 2 行を `Debug.print (fill 3)` に替えたプログラムは `2` を出力します。仕様の根拠は、欠陥 1 で挙げた `docs/language.md:1208`・`:1214`・`:1216`・`:1242` と、次の 2 つです。

- `docs/language.md:1210`（「束縛と制御」の「使えるもの」）: 「`let mut` への再代入および局所 `let mut` をルートとする配列・固定長配列・`Vec` 要素／レコードフィールドへの代入・複合代入（`arr[i] = v`、`v[i] = x`、`grid[y][x] += 1`、`rec.f = v` 等）」。代入する値についての条件はありません。
- `docs/language.md:1211`（「配列・`Vec`」の「使えないもの」）: `Vec` についての制限は「`Vec` を `const`／`const def` の引数や最終結果として使用すること」だけです。再現の `Vec` は `const def` のフレームから出ません（結果の型は `i64`）。

検証者は、次のテンプレートの `<本体>` の行を、欠陥 1 と同じ書き方で各形の行に置き換えたプログラムも実行しました。

```text
record Holder { slot: Maybe<Vec<i64>>, n: i64 }
record Outer { inner: Holder, k: i64 }

const def fill :: i64 -> i64
fn fill n =
    let mut v: Vec<i64> = Vec.empty()
    Vec.push_mut n (ref mut v)
<本体>

const C: i64 = fill 3
Debug.print C
```

```text
// array_elem
    let mut a: [Maybe<Vec<i64>>] = new [Maybe<Vec<i64>>](2, \_ -> Maybe.None)
    a[1] = Maybe.Some v
    match a[1] with
    | Maybe.Some w -> Vec.len (ref w) + a.length
    | Maybe.None -> 0

// vec_element_record
    let mut hs: Vec<Holder> = Vec.empty()
    Vec.push_mut (Holder { slot: Maybe.None, n: 1 }) (ref mut hs)
    hs[0].slot = Maybe.Some v
    match hs[0].slot with
    | Maybe.Some w -> Vec.len (ref w) + hs[0].n
    | Maybe.None -> 0

// nested_field
    let mut g = Outer { inner: Holder { slot: Maybe.None, n: 1 }, k: 7 }
    g.inner.slot = Maybe.Some v
    match g.inner.slot with
    | Maybe.Some w -> Vec.len (ref w) + g.inner.n
    | Maybe.None -> 0

// fixed_array_elem
    let mut fa: [Maybe<Vec<i64>>; 2] = FixedArray.init (\_ -> Maybe.None)
    fa[0] = Maybe.Some v
    match fa[0] with
    | Maybe.Some w -> Vec.len (ref w) + 2
    | Maybe.None -> 0

// array_2d
    let mut g: [[Maybe<Vec<i64>>]] = new [[Maybe<Vec<i64>>]](2, \_ -> new [Maybe<Vec<i64>>](2, \_ -> Maybe.None))
    g[1][0] = Maybe.Some v
    match g[1][0] with
    | Maybe.Some w -> Vec.len (ref w) + g.length
    | Maybe.None -> 0

// array_of_record
    let mut hs: [Holder] = new [Holder](2, \_ -> Holder { slot: Maybe.None, n: 1 })
    hs[1].slot = Maybe.Some v
    match hs[1].slot with
    | Maybe.Some w -> Vec.len (ref w) + hs[0].n
    | Maybe.None -> 0

// ctl_whole_local
    let mut m: Maybe<Vec<i64>> = Maybe.None
    m = Maybe.Some v
    match m with
    | Maybe.Some w -> Vec.len (ref w) + 1
    | Maybe.None -> 0

// ctl_record_update_expr
    let h = Holder { slot: Maybe.None, n: 1 }
    let h2 = { h with slot = Maybe.Some v }
    match h2.slot with
    | Maybe.Some w -> Vec.len (ref w) + h2.n
    | Maybe.None -> 0

// ctl_record_built_with_vec
    let mut u: Vec<i64> = Vec.empty()
    let mut h = Holder { slot: Maybe.Some v, n: 1 }
    h.slot = Maybe.Some u
    match h.slot with
    | Maybe.Some w -> Vec.len (ref w) + h.n
    | Maybe.None -> 0

// ctl_assign_none
    let mut h = Holder { slot: Maybe.None, n: 1 }
    h.slot = Maybe.None
    h.n = 4
    match h.slot with
    | Maybe.Some w -> Vec.len (ref w) + h.n
    | Maybe.None -> h.n + Vec.len (ref v)
```

`target/debug/tsuzuri run Main.tz -O0` の結果です。定数の列の `E1026` は、すべて `a const value cannot contain a Vec; freeze it with Vec.to_array` です。

| 形 | 実行した人 | 定数（`const C: i64 = fill 3`） | 実行時（`Debug.print (fill 3)`） |
| --- | --- | --- | --- |
| `array_elem` | 検証者 | 9:5 で `E1026` | `3` |
| `vec_element_record` | 検証者 | 10:5 で `E1026` | `2` |
| `nested_field` | 検証者 | 9:5 で `E1026` | `2` |
| `fixed_array_elem` | 起票時に追加 | 9:5 で `E1026` | `3` |
| `array_2d` | 起票時に追加 | 9:5 で `E1026` | `3` |
| `array_of_record` | 起票時に追加 | 9:5 で `E1026` | `2` |
| `ctl_whole_local`（対照） | 検証者 | `2` | `2` |
| `ctl_record_update_expr`（対照） | 検証者 | `2` | `2` |
| `ctl_record_built_with_vec`（対照） | 検証者 | `1` | `1` |
| `ctl_assign_none`（対照） | 検証者 | `5` | `5` |

起きる条件と起きない条件:

- 起きるのは、代入先のパスの途中にあるスロット（局所変数、または `Vec` の要素）が凍結表現で、右辺が混在表現の場合です。パスが 2 段（`nested_field`、`array_2d`、`array_of_record`）でも同じです。
- 代入先が `Vec` を含む値で作られている場合（`ctl_record_built_with_vec`）、右辺が `Vec` を含まない場合（`ctl_assign_none`）、局所変数全体へ代入する場合（`ctl_whole_local`）、レコード更新式を使う場合（`ctl_record_update_expr`）は受理されます。`ctl_record_built_with_vec` と最小の再現は、型も代入も同じで、代入前のフィールドの値だけが違います。
- 回避するには、`h.slot = Maybe.Some v` を `h = { h with slot = Maybe.Some v }` と書きます（定数も実行時も `2`。起票時に実行）。診断の文言が勧める `Vec.to_array` は、`Vec` のまま持つ値には使えません。
- 最小の再現と表の 10 形（対照の 4 形を含む）は、定数のプログラムも実行時のプログラムも、`-O0` と `-O3` で同じ結果でした。最小の再現は、`check Main.tz --json` の `--target native`・`wasm32`・`wasm64` で同じ診断でした。ほかのホストとバックエンドでは実行していません。

### 形式モデルでの反例

Lean 4 のモデル（`ConstEval2.lean`）と F* のモデル（`ConstEvalF2.fst`）は、`K::Local` の読み取り（`:629-645`）、場所を通した読み取り（`:2230-2348`）、`assign_into_eval` の 1 段の代入（`:2585-2776`）を書き写し、実行時の規則と比べます。`cexStore` は `t = (v, 5)` を持つフレーム、`cexProg` は `match t with | (_, m) -> m` の後に `let (w, _) = t` を実行するプログラム、`holderNone` は `Holder { slot: Maybe.None, n: 1 }`、`someVec` は `Maybe.Some v` です。

```text
theorem cex_inspect_spec_accepts :
    (specRun (absStore cexStore) cexProg).isSome = true
theorem cex_inspect_impl_rejects :
    (match implRun cexStore cexProg with | .error .unsupported => true | _ => false) = true
theorem cex_assign_vec_into_frozen :
    (match implAssign holderNone 0 someVec with | .error .unbuildable => true | _ => false) = true
```

```text
let inspect_then_move_is_a_counterexample (si:istore) (ss:sstore) (x y:nat)
  : Lemma (requires sim si ss /\ ILive? (si x) /\ not (snd (ILive?._0 (si x))))
          (ensures Some? (spec_run ss [Inspect x; MoveTo x y]) /\
                   impl_run si [Inspect x; MoveTo x y] == Err Unsupported)
let every_vec_into_frozen_is_a_counterexample (target:cell) (i:nat) (rhs:cell)
  : Lemma (requires Agg? (fst target) /\ snd target /\ not (snd rhs) /\ i < LT.length (Agg?._0 (fst target)))
          (ensures impl_assign target i rhs == Err Unbuildable /\
                   Some? (spec_assign (fst target) i (fst rhs)))
```

評価器が最後まで評価できたときは、実行時もそのプログラムを受理し、値が一致することが証明されています（F* の `run_sound` は任意のフレームと任意の文の列、`assign_sound` は代入の両方の arm、Lean の `impl_sound_bounded` は局所変数 3 個・4 文以下のプログラム 54,241 個）。そのため、この 2 件は正しいプログラムを拒否するだけで、誤った値の定数を作りません。凍結表現の局所変数の読み取りがフレームを変えないこと（`readLocal_frozen_keeps_frame`）と、右辺が凍結表現の代入と混在表現のスロットへの代入が添字の範囲内で成功すること（`implAssign_frozen_complete`、`implAssign_mixed_complete`）も証明されています。

モデルは `match`・`if let`・`for` を 1 つの文 `inspect` で表し、代入は 1 段だけを扱います。構文ごとの形、2 段のパス、`Vec` の要素は、上の実コンパイラでの実行で確認しました。

## 進め方

1. **`match` の照合対象を場所として読みます（欠陥 1、`src/const_machine.rs:773-776`）**
   - `K::Match` の arm で、`Self::place_of(&m.value)` が `Some((_, steps, Read::Value))` を返すとき（照合対象が局所変数そのもの、または局所変数からのフィールド・ペイロード・要素の連なり）は、`Task::Eval(&m.value)` の代わりに `Task::Place(&m.value)` を積み、`steps` の `Step::Index` ごとに `Task::Eval(bound_inner(index))` を積みます（`eval_projection` の `:2056-2061` と同じ並び）。それ以外の照合対象（一時値）は今のまま `Task::Eval` で評価します。
   - `read_place`（`:2230-2348`）は局所変数を残して複製を返します。`Vec` は `Rc` ハンドルの複製で予算を引かず（`:2291-2293`）、混在表現の集約は `size()` を予算から引きます（`:2295-2301`）。フィールドなどが照合対象の `match` は既にこの経路（`:915-924`）を通るので、動作が変わるのは局所変数そのものが照合対象の場合だけです。
   - パターンが `Vec` を束縛して取り出す `match` では、後続の変数の使用を所有権検査が `E1012` で拒否するので、評価器が変数を残しても値は変わりません。`Vec` のバッファは `Rc` で共有され、更新のときに `Rc::make_mut` で複製されます（`vec_make_mut` の `:3323-3333`、`assign_into_eval` の `:2673-2680`）。
2. **`for` のソースを場所として読みます（欠陥 1、`:757-771`）**
   - `K::ForEach` の `else` 側（`:768-770`）で、ソースが `place_of` で `Read::Value` の場所に解決できるときは、`Task::EachStart(expression)` の後に `Task::Place(source)` と添字の評価を積みます。`each_start`（`:1670-1700`）は、場所の読み取りが返す凍結表現の配列・文字列、`EvalValue::Vec`、`EvalValue::Array` を今のコードで受け取れます。
3. **ムーブ済みになる読み取りを確認します（欠陥 1）**
   - 手順 1・2 の後で `K::Local` の arm（`:629-645`）を通る混在表現の読み取りが、所有権検査がムーブとして扱うもの（`let y = x`、集約の部品、`return`、代入の右辺）だけであることを確認します。ムーブにならない読み取りが残っていれば、同じく `Task::Place` で読みます。
4. **凍結表現のスロットを、パスに沿って混在表現に変えてから代入します（欠陥 2、`:2599-2661`）**
   - `assign_into_eval` の `EvalValue::Expr(local)` の arm で、`rhs` が凍結表現のときは今の処理（リテラルの木を書き換える）を使います。
   - `rhs` が混在表現のときは、`local.expr` の最上位のノードを 1 段だけ混在表現に変えます。`TypedExprKind::Record` は `EvalValue::Record`、`Tuple` は `EvalValue::Tuple`、`Array` は `EvalValue::Array` にし、子は `EvalValue::expr(Value::measured(child))` にします（`K::RecordUpdate` が凍結表現のレコードを開く `:1125-1136` と同じ作り方）。`depth` には元の `local.depth` を入れます。ほかのノードには、今と同じ `unsupported(target_span)` を返します。
   - 変えたスロットで `assign_into_eval` をもう一度呼びます。既存の `Record`・`Tuple`・`Array` の arm（`:2697-2773`）が次の段へ進み、段が残っていれば同じ変換をくり返し、最後に `*slot = rhs`（`:2596`）で値が入ります。`depth` は既存の arm が更新します。`Vec` の要素（`:2662-2696`）も同じ関数を通るので、この修正で直ります。
   - `Machine::run` の最終値の検査（`:407-409`）と、シグネチャの `Vec` を拒否する検査（`src/const_rules.rs`）は変えません。
5. **回帰テストを `tests/const_eval.rs`（`suite_frontend` の `const_eval` モジュール）に追加します**
   - 「現状」の欠陥 1 の最小の再現と 13 形、欠陥 2 の最小の再現と 6 形を、それぞれ定数として `analyze_with_edition` と `entry_int`（`tests/const_eval.rs:21-33`）で評価し、表の実行時の値と比べます。
   - 対照の 7 形の値が変わらないことを確認します。
   - `Vec` を束縛して取り出すパターンの後の使用が、`def` でも `const def` でも `E1012` のままであることを確認します（既存の `tests/const_eval.rs:756-762` と同じ書き方）。
   - `vec_match_wild` の `match` を 1,000 回のループに入れた `const def` が、予算（`docs/language.md:1235` の 1,048,576）の中で評価できることを確認します。
   - 2 つの最小の再現に `Debug.print (peek 3)`・`Debug.print (fill 3)` を足し、定数と実行時の値が同じ出力になることを `-O0` と `-O3` で確認します。
6. **文書は変更しません**。`docs/language.md:1208-1218` は修正後の動作を既に述べているので、`docs/language/*.md` と `tsuzuri-docs` はそのままにし、変更しない理由を PR の説明に書きます。

## 受け入れ条件

- [ ] 欠陥 1 の最小の再現が、`target/debug/tsuzuri run Main.tz -O0` と `-O3` で `6` を出力します。
- [ ] 欠陥 1 の 13 形（`tuple_match_twice` から `arm_mutates_local` まで）が定数として受理され、出力が表の実行時の値（`11`、`6`、`2`、`6`、`2`、`15`、`2`、`3`、`6`、`2`、`3`、`6`、`7`）と一致します。
- [ ] 欠陥 2 の最小の再現が、`target/debug/tsuzuri run Main.tz -O0` と `-O3` で `2` を出力します。
- [ ] 欠陥 2 の 6 形（`array_elem` から `array_of_record` まで）が定数として受理され、出力が表の実行時の値（`3`、`2`、`2`、`3`、`3`、`2`）と一致します。
- [ ] 対照の 7 形（`ctl_place_match`、`ctl_frozen_tuple`、`ctl_for_vec`、`ctl_whole_local`、`ctl_record_update_expr`、`ctl_record_built_with_vec`、`ctl_assign_none`）の定数の値が `6`、`6`、`4`、`2`、`2`、`1`、`5` のままです。
- [ ] 欠陥 1 の最小の再現の 6 行目を `let k = match t with | (w0, m) -> m + Vec.len (ref w0)` に替えたプログラムが、`const def` のままでも、1 行目を `def` にして最後の 2 行を `Debug.print (peek 3)` に替えても、7:18 の `E1012` になります。
- [ ] 2 つの最小の再現が、`target/debug/tsuzuri check Main.tz --json` の `--target native`・`wasm32`・`wasm64` で診断を出しません。
- [x] `vec_match_wild` の `match` を 1,000 回のループに入れた `const def` を呼ぶ定数が、`E1026` にならずに評価できます。
- [x] `cargo nextest run --locked --test suite_frontend const_eval` が、追加した回帰テストと既存のテスト（`const_eval_rejects_vec_escape_limits_traps_and_invalid_borrows` を含む）で通ります。
- [x] `cargo nextest run --locked --test suite_frontend const_fuzz` が通ります。

## 対象外

- `Utf8String.of_str` の定数評価が孤立サロゲートを U+FFFD に置き換える欠陥は、[GA78](GA78-const-utf8string-of-str-lone-surrogate.md) で扱います。
- 利用者向けリファレンスが定数から呼べると書いている関数をコンパイラが拒否する不一致は、[GA88](GA88-docs-mismatches-range-flags-generics-example-const-callable.md) で扱います。
- `Task::Fill` が `return` の境界を積まない欠陥と、`Utf8StringValidateDetail` の負値のマスクは、[GA65](_completed/GA65-const-machine-fill-return-and-utf8-mask.md) で扱います。
- `moved_error` と `into_frozen` の診断の文言は変えません。修正後は、この 2 つの文言が「現状」のプログラムに出なくなります。評価器の内部エラー用の文言を別に設けるかどうかは、診断の変更として別に判断します。
- `match` で取り出した `Vec` を更新するときの予算の消費は変えません。`let mut state = (v, 0)` を作り、ループの各回で `let (acc0, j) = state`、`let mut acc = acc0`、`Vec.push_mut i (ref mut acc)`、`state = (acc, j + 1)` を実行する `const def` は、1,400 回では評価でき、1,500 回では `E1026`（`const evaluation exceeds the compiler limit`）になります（`Vec.push_mut` だけのループは 3,000 回で評価できます。起票時に実行）。`subject` が束縛した隠しローカルは `match` の後もフレームに残り（`:1886-1887`）、`vec_make_mut` は `Rc::strong_count` が 2 以上のときに要素数を予算から引いて複製します（`:3328-3332`）。この動作は修正の前からあります。

## 追加の調査結果（2026-12-23）

HEAD `53d32133`（`2026.12.22+stable.1`、macOS arm64）のソースの複製に「進め方」1・2・4 をそのまま実装して試しました。

### 「進め方」1 だけでは、今は受理される定数が予算を超える

```text
const def run :: i64 -> i64 = \n ->
    let mut v: Vec<i64> = Vec.empty()
    for i in 0 ..< 2000 do Vec.push_mut i (ref mut v)
    let mut state = (v, 0i64)
    for _ in 0 ..< n do
        let (acc, count) = state
        state = (acc, count + 1)
    let (acc, count) = state
    count + Vec.len (ref acc)

const TOTAL: i64 = run 1000

def main :: unit -> i32 = \() ->
    do! IO.puts $"{TOTAL}"
    0
```

HEAD では `3000` を表示します。「進め方」1 の後は、6 行 28 桁の `state` で `E1026`（`const evaluation exceeds the compiler limit`）になります。「対象外」にある、`Vec.push_mut` を 1,400 回実行する `const def` も、受理されなくなります。

今は `state` の値を取り出すだけなので、照合対象の読み取りは予算から何も引きません。`read_place` は、混在表現の集約を複製するときに `size()` を引きます（`src/const_machine.rs` の 2295〜2301 行）。`size()` は `Vec` の要素も数えますが（126 行）、`Vec` の複製は `Rc` のハンドルを 1 つ増やすだけで、要素は複製しません。

`read_place` で引く数を、実際に複製するノードの数（`size()` と同じ数え方で、`Vec` だけは要素を見ずに 1 と数える）に変えると、上の 2 つの定数は今と同じ値になりました。欠陥 1・2 の 21 個の再現プログラムは表の実行時の値に、対照の 7 形は今の値になり、`suite_frontend` の `const_eval` と `const_fuzz` も通りました。
`size()` を使うほかの 3 か所（3410・3419・3431 行。`Vec` の要素を配列へ複製する処理など）は変えません。

### 追加する受け入れ条件

- [x] 上のプログラムが、今と同じく `3000` を表示する。（`tests/const_eval.rs` の `ga79_vec_holding_locals_in_match_for_and_field_assign` で確認済み）
- [x] 「対象外」にある、`(v, 0)` を分解して `Vec.push_mut` を実行するループが、今と同じく 1,400 回で受理される。（同上で確認済み）

## 実装と検証（2026-12-26）

- 実装:
  - `src/const_machine.rs` に `EvalValue::clone_size`（`Vec` は要素を数えず `1` と数える）と `Run::push_read_value`（`place_of` が `Read::Value` で解決できるなら `Task::Place` を積む）を追加。
  - `Run::eval` の `K::Match` と `K::ForEach`（`Vec` 以外）を `self.push_read_value(...)` に切り替え、照合対象や `for` ソースの読み取りで混在表現の局所変数が `Moved` にならないように修正。
  - `Run::read_place` の `(Read::Value, other)` の予算消費を `other.size()` から `other.clone_size()` に変更し、2,000 要素 `Vec` のタプル分解ループおよび 1,400 回 `Vec.push_mut` ループの予算消費を維持。
  - `Run::assign_into_eval` の `EvalValue::Expr(local)` の腕で、`rhs` が凍結表現でない場合に `Record` / `Tuple` / `Array` の最上位を 1 段だけ混在表現（`EvalValue::Record` / `Tuple` / `Array`）へ昇格させて再帰するように修正。
  - `tests/const_eval.rs` に `ga79_vec_holding_locals_in_match_for_and_field_assign`（欠陥 1 の最小再現と 13 形、欠陥 2 の最小再現と 6 形、対照 7 形、`E1012` の 2 形、1,000 回 `vec_match_wild`、2,000 要素タプル 1,000 回分解、1,400 回 `Vec.push_mut`）を追加。
- 検証:
  - `cargo fmt --all -- --check`: 通過
  - `cargo clippy --locked --workspace --lib --bins -- -D warnings`: 通過
  - `cargo nextest run --locked --test suite_frontend -E 'test(const_eval::) | test(const_fuzz::)'`: 15 passed, 632 skipped（0 failed）
  - 備考: CLI 手動実行（`tsuzuri run` / `check --json --target wasm32|wasm64`）は Lane 方針により統合・CI へ委譲。
- 文書: `docs/language.md:1208-1218` と `tsuzuri-docs` は修正後の動作を既に記述しているため変更なし。
- 変更ファイル: `src/const_machine.rs`, `tests/const_eval.rs`, `_features/_completed/GA79-const-eval-vec-holding-locals-false-e1026.md`
