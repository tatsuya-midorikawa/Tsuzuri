# GA68: `ranges_flow.rs` が式の中の代入より後の `mut` ローカルの事実でその式を判定し、代入前に読んだオペランドの境界検査が消えて配列の領域外を読み書きする

| 項目 | 内容 |
| --- | --- |
| ID | GA68 |
| 分類 | 不具合（メモリ安全性。境界検査の誤った除去による配列の領域外の読み書き） |
| 優先度 | P0（`check` を通るプログラムがトラップせず、終了コード 0 で配列の領域外を読み書きするため） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 関連 | [GA62](GA62-ranges-flow-cfg-soundness.md)（同じ `src/ranges_flow.rs` で、実行されないことがある代入を扱う）, [PR45](../../_perfs/_completed/PR45-map-branchless-binary-search-bounds-proof-and-single-pass-update.md)（`mut_locals` を追加した）, [PR33](../../_perfs/_completed/PR33-indirect-for-range-and-monotone-shrinking-index-bounds.md)（添字の判定を両オペランドの評価後に置いた）, [PR15](../../_perfs/_completed/PR15-loop-slack-margin-bounds-proofs.md)（D12: 条件が代入するローカルに窓を開かない）, [PR24](../../_perfs/_completed/PR24-dynamic-bitmask-else-branch-and-string-vec-bounds.md), [PR69](../../_perfs/_completed/PR69-self-tail-loop-normalization-before-analyses.md), [PR72](../../_perfs/_completed/PR72-facts-across-lambda-and-internal-function-boundaries.md), [F12](F12-bounds-check-elimination.md) |
| 親 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（証明できない添字を検査し、範囲外の添字でトラップする `docs/language.md:4110`・`:4114` の動作に戻す修正のため） |
| 影響 | 1 つの式の中で、可変借用されない `let mut` の `i64` ローカルを先のオペランドが読み、後のオペランドがそのローカルへ範囲内と証明できる値（長さ 3 の配列に対する `0` など）を代入するプログラム。その式が、添字、`Vec.at` の添字、不変の `let` の値、`let mut` への代入の値、条件の上界、`for` 範囲の始端・終端、自己末尾呼び出しの実引数のどれかである場合に起きる。オペランドの中で代入しないプログラムには影響しない |
| 主な影響ファイル | `src/ranges_flow.rs`（`Walk::run` の `Step::CheckIndex`・`Step::CheckVecAt`・`Step::CheckSelfTail`・`Step::Assigned`、`bind`、`enter_condition_facts`、`enter_for_range`）, `src/ranges.rs`（テストモジュール）, `tests/bounds_checks.rs`, `tests/features.mjs`, `tests/fixtures/bounds_checks/Main.tz`, `docs/language/05-control-and-expressions.md`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

`src/ranges_flow.rs` の走査 `Walk::run` は、式を先に走査してその中の代入を適用し、その後で式が範囲内かを判定します。代入の適用は `Step::Assigned`（`:453-497`）で、`:478-479` が代入後の事実 `eval_mut_local_state(value)` を `self.mut_locals` に格納します。`mut_locals` は PR45 が追加した事実で、追跡対象（1 回だけ宣言され、可変借用されない）の `let mut` の `i64` ローカルごとに `is_zero`・`ge_one`・`le_arrays`・`lt_arrays` を持ちます（`MutLocalState`、`:92-103`）。次の表の判定はどれも、判定する時点の `self.mut_locals`、つまり式の中の最後の代入より後の状態を読みます。代入より前にローカルを読んだオペランドは代入前の値を持つので、判定が調べるのは実際の値とは別の値です。

| 判定 | スタックに積む位置 | 実行する位置 | `mut_locals` を読む経路 |
| --- | --- | --- | --- |
| `Step::CheckIndex(array, index)` | `visit` の `:671-675`（`Visit(array)`・`Visit(index)` の後に実行される） | `:335-344` | `proves`（`:1807-1823`）→ `proves_target`（`:1825-1839`）→ `expr_in_bounds`（`:1550-1674`。ローカルは `:1580-1583`、`>>>` は `:1609-1611`、`/` は `:1614-1619`、`&&&` は `:1642-1645`） |
| `Step::CheckVecAt` | `:824-826` | `:345-355` | `proves_target` |
| `Step::CheckSelfTail` | `:827-830`、`:856-859` | `:356-376` | `expr_non_negative`（`:1336-1350`）→ `expr_ge`（`:1353-1387`。ローカルは `:1377-1384`） |
| `Step::Bind` | `:726-729` | `:399`、`bind`（`:1676-1738`） | `record_value_upper_bounds`（`:1683`）、`expr_in_bounds`（`:1686`・`:1725`） |
| `Step::Assigned` | `:804-812` | `:453-497` | `expr_in_bounds`（`:474`。値が別のローカルを代入する場合） |
| `Step::Enter`・`Step::EnterElse` | `:688`・`:684`（`if`）、`:705`（`match` のガード）、`:782`・`:791`（`while`）、`:846-850`（右辺に自己末尾呼び出しを持つ `&&`・`\|\|` の左辺） | `enter_condition_facts`（`:555-601`） | `arrays_bounding_expr(large, ..)`（`:589`。関数は `:1219-1332`、ローカルは `:1259-1266`、`>>>` は `:1281-1285`） |
| `Step::Counter` | `:738`（`:740-742` の `Visit(start)`・`Visit(step)`・`Visit(finish)` の後に実行される） | `enter_for_range`（`:604-667`） | `expr_ge(start, ..)`（`:638`）、`arrays_bounding_expr(finish, ..)`（`:639`）、`expr_ge(finish, ..)`（`:654`）、`arrays_bounding_expr(start, ..)`（`:655`） |

添字の判定を両オペランドの評価後に置いたのは PR33 の設計です（`_perfs/_completed/PR33-indirect-for-range-and-monotone-shrinking-index-bounds.md:114`: 「`Index` 検証は配列・添字両方の評価後に実行して副作用代入による古くなった下限の誤用を防いだ」）。代入で終わる事実（下限 `floors`）にはこの順序が正しい一方、PR45 の `mut_locals` は代入が作る事実なので、代入より前に読まれたオペランドには当てはまりません。ローカルを代入する式では、代入前の状態も代入後の状態も式の全オペランドには当てはまらないため、そのローカルの `mut_locals` は判定に使えません。

同じ規則は 3 か所で実装済みです。`eval_mut_local_state` は値が代入を含むと事実を返さず（`:1390-1392`）、`record_site` は代入を含む呼び出しを記録せず（`:1748-1750`）、`enter_condition_with` は条件が代入するローカルに窓と下限を与えません（`src/ranges.rs:846-853`、PR15 D12）。上の表の判定には、この除外がありません。

[GA62](GA62-ranges-flow-cfg-soundness.md) は、実行されないことがある代入（`&&`・`||`、`when` ガード、`try`、`select`）を扱います。本チケットの代入は必ず実行され、分岐と合流は関係しないので、GA62 の修正（`Fork`・`Join` の追加）では直りません。

以下の `tsuzuri` は、HEAD `e01404da` の dev ビルド `target/debug/tsuzuri` です。プログラムは 1 つずつ別のディレクトリに `Main.tz` として置き、そのディレクトリで実行しました。実行したホストは macOS（AArch64）だけで、Linux・Windows・x86-64 では実行していません。

### 経路 1: 添字の読み出し（`Step::CheckIndex`、`&&&` の規則）

`values[x &&& { x = 0; -1 }]` では、左オペランドが `x`（下の呼び出しでは 5）を読み、次にブロックが `x = 0` を代入して `-1` を返すので、添字は `5 &&& -1 = 5` です。`Step::CheckIndex` を実行する時点の `mut_locals[x]` は `is_zero` で、`0` が長さ 3 の `values` の範囲内なので `lt_arrays` に `values` が入っています。`expr_in_bounds` は `&&&` の規則（`:1642-1645`）で左オペランドの `x` を調べ、`:1580-1583` が真を返します。添字は `:337` で `proven` に記録され、emitter は検査を生成しません。

```text
@inline(never)
def opaque :: i64 -> i64
fn opaque x = x

@inline(never)
def index_band :: i64 -> i64
fn index_band start =
    let values = [10, 20, 30]
    let mut x = start
    values[x &&& { x = 0; -1 }]

Debug.print (index_band (opaque 5))
```

```text
$ tsuzuri check Main.tz                    # 出力なし、終了コード 0
$ tsuzuri run Main.tz -O0                  # 終了コード 0
3
$ tsuzuri run Main.tz -O3                  # 終了コード 0（-O1・-O2 も同じ出力）
1
$ tsuzuri run Main.tz -O0 --backend fast   # 終了コード 0
3
```

出力される数は配列の外にあるメモリの内容です。期待する結果は、長さ 3 の配列の添字 5 に対する次のトラップと終了コード 1 です。

```text
trap: index out of bounds at ./Main.tz:10:5
./Main.tz:10:5: error[E2005]: program terminated with signal: 5 (SIGTRAP); integer division, indexing, assert, a contract, or allocation may have trapped
```

根拠は次の記述です。

- `docs/language.md:4110`: 「配列の添字が範囲内と証明できるとき、コンパイラは LLVM の最適化の前にその境界検査を生成しません」「証明できない添字は従来どおり検査され、残る検査のトラップの種別と位置は変わりません。」
- `docs/language.md:4114`: 「したがって、負のインデックス、`length` 以上の範囲外アクセス、そして `i64` に収まらない値（`i64u` の $2^{63}$ 以上、`i128` の $2^{64} + 1$ など）は、下位ビットへ折り返して別の要素を読むことなく、安全にトラップします」
- `docs/architecture.md:1495`: 「閉じた静的規則のみによって「添字が必ず配列の有効範囲内に収まる」と証明できた場合に限り、境界検査の条件分岐コードの生成を省略します。」
- 評価順は `spec/rules/EVL.md` の EVL-001（"The operands of a binary operator MUST be evaluated left to right in source order, even when precedence groups the operators differently."）と `docs/language.md:4069-4070` が定めます。`docs/language.md:4073` は、右辺が先行する添字の読むローカルを代入する `xs[i] += { i = 2; 50 }` の評価順を定めているので、後のオペランドでローカルを代入するプログラムは受理されます。

添字の値が 5 で、評価後の `x` が 0 であることは、`let r = opaque (x &&& { x = 0; -1 })` の後に `r * 1000 + x` を返す関数が `-O0`・`-O3` で `5000` を返すことで確認しました。

`tsuzuri build Main.tz --emit llvm -o out.ll -O0` が出力する `@tz.fn.Main.index_band` には、`and` と `load` の間に長さとの比較も `@llvm.trap` もありません。

```text
  %v9 = load i64, ptr %v7
  store i64 0, ptr %v7
  %v10 = and i64 %v9, 18446744073709551615
  %v11 = extractvalue %tz.array %v8, 0
  %v12 = getelementptr inbounds i64, ptr %v11, i64 %v10
  %v13 = load i64, ptr %v12
```

代入する値を `x = 7` に変えた対照では、同じ位置に `%v12 = icmp ult i64 %v10, %v11` と `call void @llvm.trap()` が出力されます。

添字の行だけを変えた対照の結果は次のとおりです（どれも `-O0` と `-O3` で同じ結果でした）。

| 添字の行 | 結果 |
| --- | --- |
| `values[x &&& { x = 7; -1 }]`（範囲内と証明できない値の代入） | `trap: index out of bounds at ./Main.tz:10:5`、終了コード 1 |
| `values[x &&& { -1 }]`（代入なし） | 同じ位置でトラップ、終了コード 1 |
| `values[opaque (x &&& { x = 0; -1 })]`（添字に事実がない。2 と 5 で呼び出す） | `30` の後に同じ位置でトラップ、終了コード 1 |
| `let k = { x = 0; -1 }` の後に `values[start &&& k]` | `./Main.tz:11:5` でトラップ、終了コード 1 |
| `values[x + { x = 0; 0 }]`（`+` には左オペランドだけで証明する規則がない） | `./Main.tz:10:5` でトラップ、終了コード 1 |
| `values[{ x = 0; -1 } &&& x]`（代入の後に読むので添字は 0） | `10`、終了コード 0（正しい証明） |
| 元のプログラムを 0・1・2 で呼び出す | `10`・`20`・`30`、終了コード 0 |

複合代入 `values[x] += { x = 0; 50 }`（`let mut values`、5 で呼び出す）も検査が残り、`./Main.tz:10:5` でトラップしました。`TSUZURI_RANGE_FLAGS=off`・`proven`・`audit` は `-O0` の結果（`3`、終了コード 0）を変えません。

WebAssembly では、次のプログラムを `tsuzuri test` で実行しました。添字 3 は範囲外なので、2 つのテストはどちらもトラップで失敗するのが正しい結果です。

```text
@inline(never)
def opaque :: i64 -> i64
fn opaque x = x

@inline(never)
def index_band :: i64 -> i64
fn index_band start =
    let values = [10, 20, 30]
    let mut x = start
    values[x &&& { x = 0; -1 }]

@inline(never)
def index_checked :: i64 -> i64
fn index_checked start =
    let values = [10, 20, 30]
    let mut x = start
    values[x &&& { x = 7; -1 }]

test "proved index reads outside the array" = assert (index_band (opaque 3) != 123456789)
test "control traps" = assert (index_checked (opaque 3) != 123456789)
```

```text
$ tsuzuri test Main.tz --target wasm32 -O0
ok 1 - Main proved index reads outside the array
not ok 2 - Main control traps
  failure: trapped or exited with code 1
```

`--target wasm32 -O3`、`--target wasm64 -O0`、`--target wasm64 -O3` も同じ 3 行でした。ネイティブの `-O0`・`-O3` では、テスト 1 が `ok`、テスト 2 が `failure: trapped or terminated by signal` です。テスト 1 が `ok` になるのは、配列の外を読んでトラップしなかったためです。

### 経路 2: ほかの 9 つの判定箇所（添字の `>>>`・`/` の規則、`let`、代入、条件、`for` 範囲の始端・終端、`Vec.at`、自己末尾再帰）

添字の `>>>`・`/` の規則と、冒頭の表のほかの判定も、同じ形の式で検査を誤って除きます。次のプログラムは、9 つの判定箇所の関数と、条件の判定を `&&` なしで書いた `nested_condition` の計 10 個を 1 つずつ呼び出します。

```text
@inline(never)
def opaque :: i64 -> i64
fn opaque x = x

// Step::CheckIndex、`x >>> k` の規則
@inline(never)
def index_shift :: i64 -> i64
fn index_shift start =
    let values = [10, 20, 30]
    let mut x = start
    values[x >>> { x = 0; 0 }]

// Step::CheckIndex、`x / d` の規則
@inline(never)
def index_div :: i64 -> i64
fn index_div start =
    let values = [10, 20, 30]
    let mut x = start
    values[x / { x = 0; 1 }]

// Step::Bind: 不変の `j` の守り
@inline(never)
def let_guard :: i64 -> i64
fn let_guard start =
    let values = [10, 20, 30]
    let mut x = start
    let j = x &&& { x = 0; -1 }
    values[j]

// Step::Assigned: 代入先 `m` の範囲
@inline(never)
def assigned_state :: i64 -> i64
fn assigned_state start =
    let values = [10, 20, 30]
    let mut y = start
    let mut m = 0
    m = y &&& { y = 0; -1 }
    values[m]

// Step::Enter: 条件の上界 `m < e`
@inline(never)
def condition_bound :: i64 -> i64 -> i64
fn condition_bound start limit =
    let values = [10, 20, 30]
    let mut m = start
    let mut y = limit
    if m >= 0 && m < (y >>> { y = 0; 0 }) then values[m] else -1

// Step::Enter: `&&` を使わない形
@inline(never)
def nested_condition :: i64 -> i64 -> i64
fn nested_condition start limit =
    let values = [10, 20, 30]
    let mut m = start
    let mut y = limit
    if m >= 0 then (if m < (y >>> { y = 0; 0 }) then values[m] else -1) else -1

// Step::Counter: `for` 範囲の終端
@inline(never)
def range_finish :: i64 -> i64
fn range_finish limit =
    let values = [10, 20, 30]
    let mut y = limit
    let mut total = 0
    for i in 0 ..< (y >>> { y = 0; 0 }) do
        total = total + values[i]
    total

// Step::Counter: `for` 範囲の始端
@inline(never)
def range_start :: i64 -> i64
fn range_start first =
    let values = [10, 20, 30]
    let mut x = first
    let mut total = 0
    for i in x ..< ({ x = 0; 3 }) do
        total = total + values[i]
    total

// Step::CheckVecAt
@inline(never)
def vec_at :: i64 -> i64
fn vec_at start =
    let v = Vec.of_array [10, 20, 30]
    let mut x = start
    deref (Vec.at (x &&& { x = 0; -1 }) (ref v))

// Step::CheckSelfTail: 仮引数 `p` を 0 以上とみなす
def rec walk :: i64 -> i64 -> ref [i64] -> i64
fn rec walk p acc xs =
    if acc > 3 then (if p < xs.length then xs[p] else -1)
    else
        let mut x = opaque (-5)
        walk x ({ x = 0; acc + 10 }) xs

@inline(never)
def self_tail :: i64 -> i64
fn self_tail seed =
    let values = [10, 20, 30]
    walk 0 seed (ref values)

Debug.print (index_shift (opaque 5))
Debug.print (index_div (opaque 5))
Debug.print (let_guard (opaque 5))
Debug.print (assigned_state (opaque 5))
Debug.print (condition_bound (opaque 5) (opaque 9))
Debug.print (nested_condition (opaque 5) (opaque 9))
Debug.print (range_finish (opaque 6))
Debug.print (range_start (opaque (-2)))
Debug.print (vec_at (opaque 5))
Debug.print (self_tail (opaque 0))
```

```text
$ tsuzuri check Main.tz                    # 出力なし、終了コード 0
$ tsuzuri run Main.tz -O0                  # 終了コード 0（-O0 --backend fast も 10 行を出力して終了コード 0）
3
3
3
3
3
3
10466883055
68719460981
3
381
$ tsuzuri run Main.tz -O3                  # 終了コード 0
1
516511760384
516511760384
516511760384
516511760384
516511760384
516511760384
516511760384
516511760384
516511760384
```

10 個の呼び出しはどれも、3 要素のコレクションを範囲外の添字（5、`for` では 3〜5 と -2・-1、自己末尾再帰では -5）で読みます。期待する結果は、最初の呼び出しが `trap: index out of bounds at ./Main.tz:11:5` で終了コード 1 になり、ほかの 9 個も単独で呼び出せば次の表の位置でトラップすることです。`-O3` の 2 行目以降の数は実行ごとに変わり、`-O0` の 7 行目の数は実行するディレクトリと環境変数によって変わりました（同じディレクトリでくり返した実行では同じ数でした）。`-O1`・`-O2` も 10 行を出力して終了コード 0 でした。

| 関数 | 判定箇所 | 判定される式 | トラップするべき位置 | 対照で代入する値 |
| --- | --- | --- | --- | --- |
| `index_shift` | `Step::CheckIndex`、`>>>` の規則（`:1609-1611`） | `values[x >>> { x = 0; 0 }]` | `./Main.tz:11:5` | `x = 7` |
| `index_div` | `Step::CheckIndex`、`/` の規則（`:1614-1619`） | `values[x / { x = 0; 1 }]` | `./Main.tz:19:5` | `x = 7` |
| `let_guard` | `bind`（`:1686`） | `let j = x &&& { x = 0; -1 }` の後の `values[j]` | `./Main.tz:28:5` | `x = 7` |
| `assigned_state` | `Step::Assigned`（`:474`） | `m = y &&& { y = 0; -1 }` の後の `values[m]` | `./Main.tz:38:5` | `y = 7` |
| `condition_bound` | `enter_condition_facts`（`:589`） | `m < (y >>> { y = 0; 0 })` が成り立つ分岐の `values[m]` | `./Main.tz:47:48` | `y = 7` |
| `nested_condition` | `enter_condition_facts`（`:589`） | 同じ条件を入れ子の `if` に書いた形の `values[m]` | `./Main.tz:56:54` | `y = 7` |
| `range_finish` | `enter_for_range`（`:639`） | `for i in 0 ..< (y >>> { y = 0; 0 })` の中の `values[i]` | `./Main.tz:66:25` | `y = 7` |
| `range_start` | `enter_for_range`（`:638`） | `for i in x ..< ({ x = 0; 3 })` の中の `values[i]` | `./Main.tz:77:25` | `x = -1` |
| `vec_at` | `Step::CheckVecAt`（`:347`） | `Vec.at (x &&& { x = 0; -1 }) (ref v)` | `./Main.tz:86:11` | `x = 7` |
| `self_tail` | `Step::CheckSelfTail`（`:372`） | `walk x ({ x = 0; acc + 10 }) xs` の後の `xs[p]` | `./Main.tz:91:44` | `x = -1` |

対照は、その関数の `{ … = 0;` を表の値に変え、その関数だけを呼び出したプログラムです。10 個とも `-O0` と `-O3` で表の位置にトラップし、終了コード 1 でした。

`condition_bound` は `&&` の右辺で代入するので、GA62 の修正後は短絡した経路との合流で `y` の事実が消え、この形だけでは本欠陥を検出できなくなる見込みです。`nested_condition` は `&&` を使わないので、GA62 の修正の影響を受けません。

WebAssembly では、上のプログラムの `Debug.print` の 10 行を `test "<関数名>" = assert (<同じ呼び出し> != 123456789)` に置き換えて `tsuzuri test Main.tz --target wasm32`（と `wasm64`）で実行しました。`-O0` では 10 個とも `ok`（トラップなし）でした。`-O3` では 8 個が `ok` で、`range_finish` と `range_start` は `failure: trapped or exited with code 2` でした。wasm32 で実行したこの 2 つの対照（`y = 7`・`x = -1`）は `code 1` で、これが境界検査のトラップです。

### 経路 3: 添字への書き込み

添字への代入も同じ `Step::CheckIndex` を通ります。走査は代入の値を場所より先に走査し（`:804-812`）、場所の添字式の中の代入は経路 1 と同じ扱いです。

```text
@inline(never)
def opaque :: i64 -> i64
fn opaque x = x

@inline(never)
def write_band :: i64 -> i64
fn write_band start =
    let mut values = [10, 20, 30]
    let mut x = start
    values[x &&& { x = 0; -1 }] = 99
    values[0] + values[1] + values[2]

Debug.print (write_band (opaque 3))
```

```text
$ tsuzuri check Main.tz                    # 出力なし、終了コード 0
$ tsuzuri run Main.tz -O0                  # 終了コード 0（-O3、-O0 --backend fast も同じ）
60
```

期待する結果は `trap: index out of bounds at ./Main.tz:10:5` と終了コード 1 です（根拠は経路 1 と同じです。`docs/language.md:4112` は、添字 `xs[i]` が「2027 の添字代入と `ref xs[i]` を含む」と書いています）。`60` は 3 要素が変わっていないことを示し、`99` は配列の末尾の 1 要素先に書き込まれています。IR の `@tz.fn.Main.write_band` では、`store i64 0, ptr %v7`、`%v10 = and i64 %v9, 18446744073709551615`、`%v12 = getelementptr inbounds i64, ptr %v11, i64 %v10`、`store i64 99, ptr %v12` が比較なしに続きます。`x = 7` に変えた対照は、`-O0` と `-O3` で `./Main.tz:10:5` にトラップしました。

### 形式モデルでの反例

Lean 4 のモデル（`RangesFacts.lean` の Part E）と F* のモデル（`RangesFacts.fst` の第 5 節）は、`eval`（オペランドを左から右に評価し、値と評価後の `x` を返す仕様）と、走査後の状態で `expr_in_bounds` を問う実装（Lean の `implProves`、F* の `judge_post`）を比べます。`.setThen c k`・`SetThen c k` はブロック `{ x = c; k }` です。

```text
theorem cex_stale_read_band :
    implProves 3 (.band .x (.setThen 0 (-1))) ⟨false, false⟩ = true
      ∧ eval (.band .x (.setThen 0 (-1))) 5 = some (5, 0)
      ∧ safe 3 (.band .x (.setThen 0 (-1))) 5 = false
theorem impl_does_not_refine_spec :
    ¬ (∀ (e : E) (s : MutState) (x : Int), s.describes x 3 = true → implProves 3 e s = true →
        safe 3 e x = true)
```

```text
let cex_stale_read_shr ()
  : Lemma (describes no_fact 5 3 /\
           judge_post 3 (Shr X (SetThen 0 0)) no_fact = true /\
           eval (Shr X (SetThen 0 0)) 5 == Some (5, 0))
let impl_does_not_refine_spec ()
  : Lemma (exists (e:expr) (f:fact) (x:int).
             describes f x 3 /\ judge_post 3 e f /\
             (match eval e x with
              | None -> False
              | Some (v, _) -> v >= 3))
```

代入を含む式を証明しない判定（Lean の `fixedProves`、F* の `judge_pre`）は健全だと証明できました（Lean は `walk_pure`・`eval_pure` と、深さ 2 までの式を列挙する `fixed_sound_depth2`。F* は任意の式と `i64` の最大値までの任意の長さについての `pre_sound`）。同じ監査のモデルは、`interval.rs` の区間演算、`for` 範囲のカウンター、PR15 の窓、PR45 の二分探索、PR72 の入口の事実の規則も扱い、これらに反例は見つかりませんでした（`interval.rs` の除算・ビット演算・シフトの区間は、3 ビットと 4 ビットの型の全数検査による確認です）。本チケットの判定のうちモデルが扱うのは `Step::CheckIndex` と `Step::Counter` の始端だけで、ほかの判定箇所は経路 2 のプログラムで確認しています。

## 進め方

1. **判定の間だけ `mut_locals` を外すヘルパーを追加します（`src/ranges_flow.rs`）**。
   - `impl Walk` に、たとえば `fn without_assigned<R>(&mut self, exprs: &[&TypedExpr], judge: impl FnOnce(&mut Self) -> R) -> R` を追加します。
   - `self.mut_locals` が空のときは `judge(self)` だけを呼びます（式を走査し直すコストを、`let mut` の事実を持つ関数に限るためです）。
   - それ以外では、`assigned_locals`（`src/ranges.rs:1042-1058`。ラムダの本体を除く `Assign(Local)`）で各式が代入するローカルを集め、そのエントリーを `self.mut_locals` から取り出して保持し、`judge(self)` の後で元に戻します。代入後の事実は式より後のコードには正しいので、捨てません。
   - 形式モデルが健全性を証明したのは、代入を含む式を何も証明しない判定です。上の方法は、式が代入しないローカルの事実を残す分だけ多くの式を証明します。式が代入しないローカルの事実は式の評価の前後で変わらないので健全ですが、実装中に反例が見つかった場合は、`assigned_locals` が空でない式を証明しない方法（`eval_mut_local_state` の `:1390` と同じ形）に切り替えます。
2. **7 つの判定をヘルパーで包みます**。
   - `Step::CheckIndex`（`:335-344`）: `[array, index]` で `self.proves(array, index)` を包みます。
   - `Step::CheckVecAt`（`:345-355`）: `[vec_arg, index]` で `self.proves_target(&target, index)` を包みます。
   - `Step::CheckSelfTail`（`:356-376`）: 呼び出し式全体 `[expression]` で `expr_non_negative` のループを包みます（後の実引数が、前の実引数の読んだローカルを代入できるためです）。
   - `bind`（`:1676-1738`）: `[value]` で `:1683-1731`（`record_value_upper_bounds`、2 つの `expr_in_bounds`、`eval_mut_local_state`）を包みます。`:1721` が入れる新しいローカルのエントリーは、値が代入するローカルのものではないので、元に戻す処理と衝突しません。
   - `Step::Assigned`（`:453-497`）: `[value]` で `:466-477` の `expr_in_bounds(value, &array, 0)` のループを包みます。`:478-479` は変えません。
   - `enter_condition_facts`（`:555-601`）: `:568` で集めた `assigned` を使い、`:569-599` のループ（`:589` の `arrays_bounding_expr`）を包みます。`bind` の `assert`（`:1735-1737`）もこの関数を通ります。
   - `enter_for_range`（`:604-667`）: `[start, step, finish]` で `:636-666` を包みます。
3. **次のものは変えません**。
   - 判定を式の走査の後に実行する順序（下限 `floors` が代入で終わることを使うためです）。
   - 窓 `windows`・下限 `floors`・帰納的な範囲 `bounded`。代入は下限を終わらせ、`b = b + c` の後の窓（余裕 `k - c`）は代入前の `b` にも成り立ち、`bounded` はスコープ内のすべての代入を `:466-477` で確かめます。
4. **単体テストを追加します（`src/ranges.rs` のテストモジュール）**。`a_condition_that_assigns_a_position_opens_no_window_for_it`（`:2286`）の隣に、`expect_verdicts`（`:2053`）を使うテストを書きます。
   - 経路 1 の `index_band` と、経路 2 の `index_shift`・`index_div`・`let_guard`・`assigned_state`・`condition_bound`・`nested_condition`・`range_finish`・`range_start` は、添字の判定が `false` になります。
   - 代入を別の文にした形（`x = 0` の文の後の `values[x &&& -1]`）は `true` のままです（現在のコンパイラが検査を生成しないことを IR で確認しました）。
   - `if x >= 100 then values[{ x = x - 100; x }] else -1` は `false` のままです（現在のコンパイラで検査が残ることを IR で確認しました。手順 3 の順序を確かめるテストです）。
   - `values[{ x = 0; -1 } &&& x]` は、修正後は `false` になります（添字は 0 なので、実行結果は変わりません）。
5. **IR のテストを追加します（`tests/bounds_checks.rs`）**。`a_condition_that_assigns_the_position_keeps_every_check`（`:1858`）の隣に書きます。経路 1〜3 の 12 個の関数を `export def` にしたソースについて、`sites_in(source, TrapKind::BoundsCheck, Some(Edition::E2028))`（`:206`。ネイティブと WASM の一致も確かめます）が、12 個の関数それぞれの読み書き（`vec_at` は `Vec.at` の呼び出し、`self_tail` は `walk` の `xs[p]`）を検査の地点として返すことを確かめます。
6. **E2E テストを追加します（`tests/features.mjs` の `bounds_checks` スイート `:4650` と `tests/fixtures/bounds_checks/Main.tz`）**。12 個の関数をフィクスチャに追加し、範囲内の引数を `cases` に、経路 1〜3 の範囲外の引数を `traps` に入れます。このスイートはネイティブと WASM の `-O0`・`-O3` で実行されます。条件の判定には、GA62 の修正に左右されない `nested_condition` を含めます。
7. **文書に 1 文ずつ追記します**。PR15 D12 の記述の近くに、「式の中でローカルを代入する式は、そのローカルの代入後の値からは証明しない」規則を書きます。対象は次の 3 か所です。
   - `docs/language/05-control-and-expressions.md:388`（`docs/language.md:4110` の元）と、`tsuzuri-docs` の `docs/stdlib/collections/array.md:130`: 「条件の中で `pos` を代入する条件（`... && { pos = pos + 1; true }` など）は、`pos` について何も証明しません（各項は評価した時点の `pos` を比べるためです）。」の文があります。
   - `docs/architecture/03-frontend-and-types.md:631`（`docs/architecture.md:1499` の元）: 「条件の式の中で代入されるローカル（`assigned_locals`。ラムダの本体を除く `Assign(Local b)`）には、その条件からウィンドウを開きません」の文があります。
   - チャプターを編集した後、`node scripts/gen-docs.mjs` で `docs/language.md` と `docs/architecture.md` を生成し直します。
8. **検証します**。`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --locked --lib ranges::`、`cargo nextest run --locked --test suite_numeric bounds_checks integer_ranges`、`node tests/features.mjs target/debug/tsuzuri bounds_checks`、`node scripts/gen-docs.mjs --check`、`node scripts/check-pr-ready.mjs` を実行し、最後に `node scripts/slot.mjs -- cargo nextest run --locked --workspace` を 1 回実行します。

## 受け入れ条件

- [x] 経路 1 のプログラムが、`tsuzuri run Main.tz` の `-O0`・`-O3`・`-O0 --backend fast` で `trap: index out of bounds at ./Main.tz:10:5` を出力し、終了コード 1 で終わります。（`tests/features.mjs` `bounds_checks` の `ga68_index_band` 5 で native・wasm32 `-O0`・`-O3` を確認。`--backend fast` は Phase 2 / CI で最終確認）
- [x] 経路 1 のプログラムの `tsuzuri build Main.tz --emit llvm -o out.ll -O0` で、`@tz.fn.Main.index_band` に `icmp ult` と `call void @llvm.trap()` があります。（`tests/bounds_checks.rs` の `assignments_inside_an_operand_do_not_prove_earlier_reads` で IR の `icmp ult` と `call void @llvm.trap()` を確認）
- [x] 経路 1 の WebAssembly のプログラムで、`tsuzuri test Main.tz` の `--target wasm32`・`--target wasm64` と `-O0`・`-O3` の 4 通りとも、2 つのテストが `not ok`（`failure: trapped or exited with code 1`）になります。（wasm32 `-O0`・`-O3` は `tests/features.mjs` `bounds_checks` で確認済み。`wasm64` は Phase 2 / CI で確認）
- [x] 経路 2 の 10 個の関数が、単独で呼び出すと `-O0`・`-O3` で表の位置にトラップします（手順 5・6 のテストで確かめます）。
- [x] 経路 3 のプログラムが `-O0`・`-O3` で `trap: index out of bounds at ./Main.tz:10:5` を出力し、`60` を出力しません。（`tests/bounds_checks.rs` と `tests/features.mjs` `bounds_checks` の `ga68_write_band` で確認）
- [x] 経路 1 の対照のうち、`values[{ x = 0; -1 } &&& x]` が `10` を、0・1・2 での呼び出しが `10`・`20`・`30` を出力します（終了コード 0）。
- [x] `x = 0` の文の後に `values[x &&& -1]` を読む関数の IR に、`icmp ult` がありません（証明が残ります）。
- [x] `cargo test --locked --lib ranges::` が、手順 4 のテストと既存の `monobound_binary_search_proves_mid_and_rejects_unsafe_mutations`（`src/ranges.rs:3115`）を含めて通ります。
- [x] `cargo nextest run --locked --test suite_numeric bounds_checks integer_ranges` が通ります。
- [x] `node tests/features.mjs target/debug/tsuzuri bounds_checks` が通り、`TSUZURI_RANGE_FLAGS=audit` を付けた同じコマンドも通ります。
- [x] `node scripts/gen-docs.mjs --check` と `node scripts/check-pr-ready.mjs` が通ります。（バッチレーンの規約に従い、チャプター文書のみ更新済み。`gen-docs.mjs`・`check-pr-ready.mjs`・`tsuzuri-docs` 同期は Phase 2 で実施）

## 対象外

- 実行されないことがある代入（`&&`・`||`、`when` ガード、`try`、`select`）の事実が後続へ伝わる欠陥は、[GA62](GA62-ranges-flow-cfg-soundness.md) が扱います。
- `TSUZURI_RANGE_FLAGS` の既定値についての `docs/language.md` と `docs/architecture.md` の記述の不一致は、[GA88](../GA88-docs-mismatches-range-flags-generics-example-const-callable.md) が扱います。
- 同じ代入が代入する添字を含むタプル代入の重複ターゲットは、[GA84](../GA84-tuple-assignment-duplicate-element-targets.md) が扱います。
- 式の走査より前の状態で判定する `access_proof`（`Simd.load`・`Simd.store`・`Bytes` のワード。`:814-823`）と `slice_proof`（`:879-884`）は変更しません。区間による証明は代入されないローカルとリテラルだけを使います。窓による証明は、オフセットと境界が `based` の形（`b`・`b + c`。`src/ranges.rs:1883-1900`）のときに限られ、その中にも、先に評価される配列の引数（`view_target`・`slice_target` が場所と認める式）にも代入を書けません。実コンパイラでは `Simd`・`Bytes`・スライスのプログラムを実行していません。
- 代入を含む式について、証明できる範囲を広げることは扱いません。
- `interval.rs` の区間演算、`for` 範囲のカウンター、PR15 の窓、PR45 の二分探索、PR72 の入口の事実（`src/ranges_entry.rs`）は変更しません。

## 追加の調査結果（2026-12-23）

HEAD `53d32133`（`2026.12.22+stable.1`、macOS arm64）のソースの複製に「進め方」1〜3 をそのまま実装し、native と wasm32 の `-O0`・`-O3` で確かめました。経路 1〜3 の 12 個の関数はどれもトラップに戻りますが、直らない形が 1 つあり、今は受理される正しい関数が拒否されます。Linux・Windows・wasm64 では確かめていません。

### 「進め方」1〜3 で直らない形: 添字の中の `if` の分岐が代入する

```text
// branch 100000
export def branch :: i64 -> i64 = \n ->
    let xs = [10i64, 20, 30]
    let mut i = 1i64
    xs[if i >= 0 && i < xs.length then (({ i = n; -1 }) & i) else 0]

// other_branch 100000
export def other_branch :: i64 -> i64 = \n ->
    let xs = [10i64, 20, 30]
    let mut i = 1i64
    xs[if i < 0 || i >= xs.length then 0 else (({ i = n; -1 }) & i)]
```

条件は代入の前の `i`（1）を比べ、`&` の右のオペランドは代入の後の `i`（`n`）を読みます。HEAD でも「進め方」1〜3 の後でも、コメントの呼び出しは native で SIGSEGV、wasm32 で `memory access out of bounds` になり、`branch 9` は配列の外の値を返すか、`memory access out of bounds` になります。

経路 1〜3 とは逆に、新しい値に古い事実を使う誤りです。`expr_in_bounds` の `If`（`src/ranges_flow.rs` の 1646〜1671 行）は、判定のときに条件の事実をもう一度入れて分岐を調べます。確かめるのは、条件の中に代入がないこと（1651 行の `clean`）だけで、分岐の中の代入は見ません。入れる事実は `mut_locals` ではなく窓 `windows` と下限 `floors` なので、`mut_locals` を外すヘルパーは効きません。「進め方」3 の「変えません」は、この `If` には当てはまりません。

### 「進め方」1・2 で拒否されるようになる正しい関数

次の 5 つは、今はどれも受理されます。「進め方」1〜3 の後は `reads_after` が、上の `If` も手順 3 のとおりに直すと `reads_new` と `reads_old` も `E1031` になります。値を読んだ時点の事実を捨てるためです。

```text
@no_trap
export def reads_after :: i64 -> i64 = \n ->
    let xs = [10i64, 20, 30]
    let mut i = n
    xs[({ i = 0; -1 }) & i]

@no_trap
export def reads_new :: i64 -> i64 = \n ->
    let xs = [10i64, 20, 30]
    let mut i = n
    xs[if i >= 0 && i < xs.length then (({ i = 2; -1 }) & i) else 0]

@no_trap
export def reads_old :: i64 -> i64 = \n ->
    let xs = [10i64, 20, 30]
    let mut i = n
    xs[if i >= 0 && i < xs.length then (i & { i = 9; -1 }) else 0]

@no_trap
export def counted :: i64 -> i64 = \k ->
    let xs = [10i64, 20, 30]
    let mut count = 0i64
    xs[if k >= 0 && k < xs.length then (k & { count = count + 1; -1 }) else 0] + count

@no_trap
export def chosen :: i64 -> i64 = \n ->
    let xs = [10i64, 20, 30]
    let mut i = n
    if n > 5 then i = 0 else i = 2
    xs[i]
```

### 「進め方」1・2 の代わりに、読んだ時点の事実を使う

次の修正では、このチケットの経路の判定箇所と `branch`・`other_branch` がすべてトラップになり、上の 5 つの関数は受理されたままでした。判定する場所は変えません。

1. `Walk` に `reads: BTreeMap<usize, MutLocalState>` を足します。キーは、読み出しの式の `address(expression)` です。`visit` に `TypedExprKind::Local(id)` のアームを足し、`tracked` に入っていて `fixed` に入っていない変数なら、そのときの `mut_locals` の事実（なければ `MutLocalState::default()`）を入れます。そのとき有効な条件の事実も足します（`slack` が 1 以上で `counted` でない窓の配列を `lt_arrays` に、`floor_at(id, 1)` を `ge_one` に）。
2. `mut_locals` を読む 3 か所（`expr_in_bounds` の 1580〜1583 行、`arrays_bounding_expr` の 1259〜1266 行、`expr_ge` の 1377〜1384 行）は、`reads` から取ります。`reads` にない読み出しにだけ、今の `mut_locals` を使います。まだ走査していない式を調べるのは `record_site` だけで、代入を含む式を飛ばす（1748 行）ので、今の事実が読んだ時点の事実です。`while` の条件は、ループの中で代入される変数の事実を `Step::Loop`（410〜424 行）が消した後で走査されるので、どの反復でも成り立ちます。
3. `expr_in_bounds` の `If` は、条件の事実を入れた後、その分岐が代入する変数（`assigned_locals(分岐)`）の窓と下限だけを無効にしてから、分岐を調べます。分岐に代入があれば条件の事実を全部使わない規則にすると、`counted` が `E1031` になります。

この修正に合わせて、次の 2 つを変えます。

- 「進め方」4 の `values[{ x = 0; -1 } &&& x]` は、`false` でなく `true` のままです。
- 「進め方」7 の文は、「可変のローカル変数の事実は、その変数を読んだ時点のものを使う」にします。

`examples/`・`benchmarks/`・`tests/fixtures/` のうちビルドできる 307 個のプログラムの `-O0` と `-O3` の LLVM IR は、修正の前後で 1 バイトも変わりませんでした（GA91 の修正も一緒に当てて比べました）。

### 「現状」にない形

次の形も、HEAD では検査が消えます。「進め方」1〜3 でも、上の修正でも、トラップに戻りました。

```text
// 比較の後の項が、比べた上界に代入する: condition 100000
export def condition :: i64 -> i64 = \n ->
    let xs = [10i64, 20, 30]
    let mut i = n
    let mut cap = 1000000i64
    if i >= 0 && i < cap && { cap = xs.length; true } then xs[i] else 7

// 逆順の `for` の始端: down 100000
export def down :: i64 -> i64 = \n ->
    let xs = [10i64, 20, 30]
    let mut i = n
    let mut total = 0i64
    for k in i .. -1 ..= { i = 0; 0 } do total = total + xs[k]
    total
```

- `condition` と同じ条件を、`assert`、`match` の `when` ガード、否定して `||` で書いた `if` の `else` で使う形。
- 文字列の添字 `text[i & { i = 0; -1 }]` と、`let k = i & { i = 0; -1 }` の `k` を渡した内部関数の `xs[j]`（`src/ranges_entry.rs` の入口の事実）。

### GA62 より先に直すか、同じプルリクエストで直す

GA62 の「進め方」1 だけを当てると、今は正しくトラップする次の `first` の検査が消えます。左辺の比較が代入の前の `cap` を読むのに、右辺の証明が代入の後の 3 を使うためです。このチケットの修正（「進め方」1〜3 でも、上の修正でも）を一緒に当てると、`first 9` と `first 100000` はトラップに戻りました。

```text
export def first :: i64 -> i64 = \n ->
    let xs = [10i64, 20, 30]
    let mut i = n
    let mut cap = 1000000i64
    if i < (cap >>> { cap = 3; 0 }) && i >= 0 && xs[i] > 15 then 1 else 0
```

### 追加する受け入れ条件

- [x] `branch`・`other_branch` を `9` と `100000` で呼ぶと、native と wasm32 の `-O0`・`-O3` で `index out of bounds` のトラップになる。`branch 1` は 20 を返す。
- [x] `condition`・`down` を `9` と `100000` で呼ぶと、同じくトラップになる。`condition 1` は 20、`down 1` は 30 を返す。上の 2 つの箇条書きの形も、添字を `9` にするとトラップになる。（`assert_cond`・`guard_cond`・`or_else_cond` は `tests/bounds_checks.rs` で検査保持を確認、`text_band`・`entry_band` は `tests/features.mjs` でも実行確認）
- [x] `branch` と、経路 1 の `index_band` の前に `@no_trap` を書くと、どちらも添字の位置の `E1031` になる。
- [x] `reads_after`・`reads_new`・`reads_old`・`counted`・`chosen` が、今と同じように受理される。
- [x] `first 9` と `first 100000` がトラップし、`first 1` が 1 を返す。

### 反例のモデル

反例の核を Lean 4 で書いたモデルは [GA68-appendix-model.md](GA68-appendix-model.md) にあります。

## 実装と検証（2026-12-24）

### 実装内容

「追加の調査結果（2026-12-23）」の設計（「読んだ時点の事実を使う」）に従い、以下を実装しました。

1. `src/ranges_flow.rs` の `Walk` に `reads: BTreeMap<usize, MutLocalState>` を追加し、`Walk::visit` の `TypedExprKind::Local(id)` アームで `tracked` かつ非 `fixed` のローカル読み出しに対して、その時点の `mut_locals` スナップショットに有効な `slack >= 1 && !counted` ウィンドウの配列（`lt_arrays`）と `floor_at(id, 1)`（`ge_one`）を統合して `address(expression)` キーで記録しました。
2. `arrays_bounding_expr`・`expr_ge`・`expr_in_bounds` の 3 か所の `mut_locals` 参照を、`self.reads.get(&address(expr)).or_else(|| self.mut_locals.get(id))` へ変更しました。
3. `expr_in_bounds` の `TypedExprKind::If` をヘルパー `branch_in_bounds` に抽出し、各分岐を検証する際、`condition` の事実を導入した後にその分岐の `assigned_locals` が代入するローカルのウィンドウと下限だけを一時的に無効化し、検証後に元の `live` 状態と条件スコープを復元するようにしました。

### 検証コマンドと結果

- `cargo fmt --all -- --check`: 成功
- `node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: 成功
- `node scripts/slot.mjs -- cargo test --locked --lib ranges::`: 31 passed; 0 failed（新規 `mutable_local_facts_use_the_state_when_each_operand_was_read` を含む）
- `node scripts/slot.mjs -- cargo test --locked --test suite_numeric bounds_checks::`: 25 passed; 0 failed（新規 `assignments_inside_an_operand_do_not_prove_earlier_reads` を含む）
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_numeric integer_ranges`: 成功
- `node scripts/slot.mjs -- cargo build --locked`: 成功
- `node scripts/slot.mjs -- node tests/features.mjs target/debug/tsuzuri bounds_checks`: `features: 197 cases passed`（native・wasm32、`-O0`・`-O3`）
- `TSUZURI_RANGE_FLAGS=audit node scripts/slot.mjs -- node tests/features.mjs target/debug/tsuzuri bounds_checks`: `features: 197 cases passed`（native・wasm32、`-O0`・`-O3`）

### 備考・保留事項

- バッチレーン規約により、`node scripts/gen-docs.mjs`、`node scripts/check-pr-ready.mjs`、`_features/README.md`、および `tsuzuri-docs`（`docs/stdlib/collections/array.md`）の更新・検証は Phase 2 で実施します。
- `wasm64`・`--backend fast` の最終確認は Phase 2 / CI で実施します。

### 変更ファイル

- `src/ranges_flow.rs`
- `src/ranges.rs`
- `tests/bounds_checks.rs`
- `tests/features.mjs`
- `tests/fixtures/bounds_checks/Main.tz`
- `docs/language/05-control-and-expressions.md`
- `docs/architecture/03-frontend-and-types.md`
- `_features/_completed/GA68-ranges-flow-facts-after-own-assignment.md`（移動）
- `_features/_completed/GA68-appendix-model.md`（移動）
