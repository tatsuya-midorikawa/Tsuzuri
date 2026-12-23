# GB18: `lhs |> f a` の `a` が `lhs` より先に評価されて別の値になるか解放済みのメモリを読み、`Drop` を持つ値を中に持つ値がトラップより先に解放される

| 項目 | 内容 |
| --- | --- |
| ID | GB18 |
| 分類 | 不具合（メモリ安全性と評価順序。ループの融合が、パイプの左辺を先に束縛しない誤りと、間の文が実行する `drop` を見落とす誤り） |
| 優先度 | P0（`\|>` の左辺と右辺が同じ変数を使うだけの安全なコードが、診断なしに別の値を返すか、解放済みのメモリを読む） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW12](../_perfs/PW12-wave12-memory-safety-and-wrong-results-found-by-lean-and-fstar-models.md) |
| 関連 | GA72（間の文が、P の読む値を先にムーブする不具合）・GA73（間の文の `return`・`break`・`continue` が、P のトラップを飛ばす不具合）・[GA63](GA63-fusion-law-soundness.md)・PR71・PR43・PR52 |
| 親 | [PW12](../_perfs/PW12-wave12-memory-safety-and-wrong-results-found-by-lean-and-fstar-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（B は Lean 4 のモデルの網羅的な探索で、A はその検証の実行で見つけた。どちらも、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1・2 の修正は、GA63・GA72・GA73 の不具合を防ぐ修正と一緒に、ソースの複製に当てて試した。`suite_stdlib` の 380 件のテストと、足した回帰テストは通った。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様どおりの値・トラップ・解放の順に戻す修正で、言語の意味も文書の約束も変えない） |
| 影響 | 配列を作る式か、配列を 1 回だけ読む関数を `lhs \|> f a` の形で書いたコード（A）と、配列を作る式とその配列を読むループの間で、利用者の `Drop` を持つ値を中に持つ値を捨てるコード（B）。`-O1`〜`-O3`（既定を含む）の `tsuzuri run`・`tsuzuri build`。native と wasm32。ただし、wasm32 の既定のヒープでは伸びるビルダーを融合しないので、A の再現プログラムは native だけで起きる。std の関数を通る形は `tsuzuri build` だけ。`-O0`、`--backend fast`、`TSUZURI_SIMPLIFY=off` では起きない |
| 主な影響ファイル | `src/fusion_law.rs`（`match_producer`、`match_producer_call`、`try_fuse_consumer_call`、`find_single_consumer_call`）, `src/effects.rs`（`function_disjoint_from`、`expr_disjoint_with_env`）, `tests/fusion_law.rs`, `tests/features.mjs`, `tests/fixtures/fusion_order/Main.tz`（新規）, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

ループの融合（`src/fusion_law.rs`、PR71）は、配列 `t` を作る側（P。`new [T] (n, f)` か、`Vec` に push するループ）と、`t` を 1 回だけ読むループ（本体を K と書きます）を、`t` を作らない 1 つのループにまとめます。2 つのループの間に書いた文（以下「間の文」）は、まとめたループの前に置かれるので（2096 行と 2291 行）、P より先に実行されます。

次の 2 つの誤りがあります。ファイル名のない行番号は `src/fusion_law.rs` のもので、どれも HEAD `53d32133` で数えました。

| 再現プログラム | 既定・`-O1`・`-O2`・`-O3` | `-O0`・`--backend fast`（正しい） | wasm32 の `-O3` |
| --- | --- | --- | --- |
| A | `36` | `39` | `39` |
| B | `unlock 9` を出力してから、`integer division by zero` でトラップ | 何も出力せずに、同じトラップ | 確かめていない |

どちらも `tsuzuri run Main.tz` の結果です。`tsuzuri build` で作った実行ファイルでも同じです。wasm32 の列は、`main` の代わりに計算の関数を `export def` にして呼んだ値です。Linux と Windows では確かめていません。

### A. `lhs |> f a` の `a` か、`a` の中で作る配列が、`lhs` より先に評価される

```text
// `|>` の左辺が c を 11 にしてから、右辺が c を読む
def next :: ref mut i64 -> [i64] = \c ->
    deref c = deref c + 1
    [1, 2, 3]

def below :: i64 -> ref [i64] -> [i64] = \limit xs ->
    let mut b = Vec.empty()
    for x in xs do
        if x < limit then Vec.push_mut (x + limit) (ref mut b)
    Vec.to_array b

def main :: unit -> i32 = \() ->
    let mut c = 10
    let t = next (ref mut c) |> below c
    let mut s = 0
    for y in t do
        s = s + y
    do! IO.puts $"{s}"
    0
```

- 期待する結果と根拠: `39`（12 + 13 + 14）です。`docs/language/05-control-and-expressions.md` の「式と評価順序」: 「パイプライン演算子 `a |> f` は、まず左辺 `a` を評価した後に右辺 `f` を評価し、関数 `f` に対して単一の引数として `a` を適用します」。既定の `36` は、増やす前の `c` を渡した値です。

- 原因: 融合は、`lhs |> f a` を実引数の並び `[a, lhs]` に直してから、関数の本体を展開します。左辺を先に評価するには、最後の実引数の束縛を、ほかの実引数の束縛より前に置く必要があります。次の 3 か所のうち、正しく置くのは、2 つ目が、`lhs` 自身が融合する配列のときだけです。
  - `match_producer_call`（999 行）: `t` を作る式がパイプのとき。`match_producer`（967 行）が作った `[a, lhs]` の順のまま束縛し（1020〜1043 行）、`t` を作るループの前に置きます。上のプログラムは、この形です。
  - `try_fuse_consumer_call`（722 行）: 融合する配列を、`t` を読む関数の実引数として直接書いたとき。パイプなら、融合する配列の束縛を先頭へ移します（827〜837 行）。配列が左辺ではなく `a` の中にあるときも先頭へ移すので、`lhs` が後になります。
  - `find_single_consumer_call`（1494 行）: 先に束縛した `t` を読む関数を、パイプで呼ぶとき。`is_pipe` を使わずに、`[a, lhs]` の順のまま束縛します（1595・1611 行）。

- 同じ原因のほかの形:
  - `Array.filter` でも起きます。`next` を上と同じにした次のプログラムは、`tsuzuri build` で作ると、`3` のはずが `1` を出力します。`tsuzuri run` は std の関数を展開しないので、正しく動きます。

```text
def next :: ref mut i64 -> [i64] = \c ->
    deref c = deref c + 1
    [1, 2, 3]

def main :: Array<string> -> i32 = \args ->
    let mut c = 2 + args.length
    let s = next (ref mut c) |> Array.filter (\x -> x < c) |> Array.sum
    do! IO.puts $"{s}"
    0
```

  - 左辺がトラップし、右辺が抜ける形: `pick (ref xs) 7 |> shift (if d == 0 then return -1 else d)` は、`index out of bounds` でトラップするはずが、`d` が 0 のとき -1 を返します。`pick` は 3 個の要素を持つ `xs` の `xs[7]` を読み、`shift k` は各要素に `k` を足した配列を作ります。wasm32 の `-O3` でも同じです。
  - 両辺がトラップする形: `pick (ref xs) 7 |> shift (100 / d)` で `d` が 0 のとき、左辺の `index out of bounds` ではなく、右辺の `integer division by zero` が報告されます。

  - `t` を読む関数の側: 次の `weighted 1` は、`c` を 1 と読んでから 11 に変えるので 6 のはずですが、既定では 66 です（`try_fuse_consumer_call`）。`owned 4` は 4016 のはずですが、`len v` が先に `v` を解放するので、既定では実行のたびに違う数になり、AddressSanitizer が heap-use-after-free を報告します（`find_single_consumer_call`。`ref t` の代わりに `table n` のような呼び出しを直接書いても同じ）。

```text
def next :: ref mut i64 -> [i64] = \c ->
    deref c = deref c + 10
    [1, 2, 3]

def below :: i64 -> ref [i64] -> [i64] = \limit xs ->
    let mut b = Vec.empty()
    for x in xs do
        if x < limit then Vec.push_mut x (ref mut b)
    Vec.to_array b

def weigh :: own [i64] -> i64 -> i64 = \t k ->
    let mut s = 0
    for y in t do
        s = s + y * k
    s

def weighted :: i64 -> i64 = \n ->
    let mut c = n
    c |> weigh (below 100 (next (ref mut c)))

def len :: own Vec<i64> -> i64 = \v -> Vec.len (ref v)

def total :: ref Vec<i64> -> i64 = \v ->
    let mut s = 0
    for x in v do
        s = s + x
    s

def sum3 :: ref [i64] -> i64 -> i64 -> i64 = \t a b ->
    let mut s = a * 1000 + b
    for y in t do
        s = s + y
    s

def owned :: i64 -> i64 = \n ->
    let v = Vec.of_array (new [i64] (n, \i -> i + 1))
    let t = new [i64] (n, \i -> i)
    total (ref v) |> sum3 (ref t) (len v)

def main :: unit -> i32 = \() ->
    do! IO.puts $"{weighted 1} {owned 4}"
    0
```

  `|>` を使わない `below c (ref (next (ref mut c)))` は、引数を左から評価するので `36` が正しく、今もそうなります。

### B. 利用者の `Drop` を持つ値を中に持つ値が、P のトラップより先に解放される

```text
record Lock { id: i64 }
instance Drop<Lock> {
    fn drop l = Debug.print $"unlock {l.id}"
}
record Door { lock: Lock, width: i64 }

def spend :: i64 -> i64 = \n ->
    let door = Door { lock: Lock { id: 9 }, width: 3 }
    let t = new [i64] (n, \i -> 100 / (i - 2))
    let w = { let gone = door; gone.width }
    let mut s = 0
    for y in t do
        s = s + y * w
    s

def main :: unit -> i32 = \() ->
    Debug.print $"{spend 4}"
    0
```

- 期待する結果と根拠: トラップだけが報告され、`unlock 9` は出力されないはずです。`docs/language/03-types-and-memory.md` の「利用者定義の解放（Drop）」: 「プログラムがトラップ（パニック）した際はスタックアンワインドは行われず、未実行の `drop` が実行されることはありません。」 トラップしたときには、`door` はまだ解放されていません。

- 原因: 利用者の `drop` を実行する式は、効果 `UserDrop` を持つとして E3 で拒否されます。`src/effects.rs` の `expr_disjoint_with_env` は、それを `expr.ty.has_user_drop`（4980 行）で調べます。`has_user_drop`（`src/check.rs` の 963 行）は、その型自身に `Drop` の実装があるときだけ真になります。`Door` には実装がなく、中の `Lock` にあるので、見落とされます。関数の引数の検査（`function_disjoint_from`、4768 行）も同じです。関数ごとの効果の要約は、中の型も調べる `holds_user_drop`（`src/check.rs` の 973 行）と同じ範囲を数えるので、`door` を関数に渡す形と `Owned.drop door` は、今も正しく動きます。

- 同じ原因のほかの形:
  - `Lock` を 2 つ持つ配列を、同じようにブロックの中へムーブする形。`unlock 1` と `unlock 2` が、トラップより先に出力されます。
  - 型に `Lock` が現れない値の形。`let lock = Lock { id: 9 }` の後に `let f = Owned.function (\(u: i64) -> lock.id + u)` と書き、間の文で `Owned.drop f` を実行するか、`f` をブロックの中へムーブするか、`own Owned.Function<i64, i64>` を受け取る関数に渡すと、`unlock 9` がトラップより先に出力されます。`let d: dyn Display = Dyn.of (Lock { id: 9 })` の `Owned.drop d` とブロックの中へのムーブも同じです。`holds_user_drop` も、これらの値では偽になります。

### 見つけ方

融合の手順と、仕様から書いたインタプリターを Lean 4 で書き、2 つのループの小さいプログラム 906,372 個を列挙して、7 通りの入力で結果を比べました。融合されたのは 630,668 個です。そのうち、B だけが原因で結果が変わるものは 8 個でした。融合のほかの不具合も含めてすべての条件を直した規則では、0 個になります。A は、このモデルが扱わない形です。途中で抜ける式をパイプの引数に置いて見つけました。A の `t` を読む関数の側の形と、B の型に `Lock` が現れない形は、レビューでソースを読んで見つけました。

B の反例と、「進め方」2 の規則が結果を変えないことの証明は、[GB18-appendix-model.md](GB18-appendix-model.md) にあります。同じモデルは、GA72 の欠陥 1 と GA73 の欠陥 1 の反例も含みます。

## 進め方

1. **A**: パイプのとき、最後の実引数（左辺）から作った束縛を、ほかの実引数の束縛より前に移します。左辺の束縛が作られる前の束縛の数を覚えておき、`rotate_left` でその数だけ回せば、ほかの束縛の順は変わりません。3 か所とも直します。
   - `match_producer_call`: パイプから呼ばれたかどうかを、`match_producer` から引数で渡します。
   - `try_fuse_consumer_call`: 827〜837 行の、融合する配列を先頭へ移す処理をやめ、左辺を先頭へ移します。融合する配列が左辺でないときは、移した数だけ `t_setup_idx` をずらします。
   - `find_single_consumer_call`: 使っていない `is_pipe`（1595 行）で、同じように並べ替えます。

2. **B**: `src/effects.rs` の 4980 行と 4768 行の `has_user_drop` を、「値を解放すると、利用者の `drop` を実行しうるか」を調べる関数に変えます。`Type::stores_some`（`src/check.rs` の 987 行）で、`runs_on_drop`（1019 行）が真になる型を中に持つかを調べます。ただし、`Type::Function` は除きます。ふつうの関数値は `Drop` を持つ値を捕捉できないので（`E1005`）、除いても漏れません。除かないと、利用者の `Drop` があるプログラムでは、K か間の文にクロージャがある組がすべて融合されなくなります。
   - `holds_user_drop` では足りません。`Owned.Function` と `dyn` の値が捕捉した `Lock` を数えないからです。
   - この 2 つの関数を使うのは融合だけなので、`@no_trap` などの効果の検査は変わりません。
   - この変更で、K か間の文が `door.width` のように、そうした値のフィールドを読むだけの組も、融合されなくなります。値は変わりません。`let w = door.width` を P より前に書けば、融合されます。読むだけの形を区別するには、式がその値を消費するかどうかを型と別に調べる必要があるので、ここでは区別しません。

3. 回帰テストを足します。`tsuzuri test` は、オーバーフローを数えるために融合を実行しないので、`.tz` のテストでは見つかりません。
   - `tests/features.mjs` の suite `fusion_order` と `tests/fixtures/fusion_order/Main.tz`（新規）: `cases` に、`main` の中身を関数にした A（39）、A の `weighted`（6）と `owned`（4016）を入れる。`traps` に、A の左辺がトラップする 2 つの形を入れる。native と wasm32 の `-O0`・`-O3` で実行される。`owned` は、解放済みのメモリを読んだ値が実行のたびに変わるので、`TSUZURI_ASAN=1` を付けた実行でも確かめる。
   - `tests/fusion_law.rs`: B の `spend` と、`Owned.Function` の形が融合されないことを、`emit_test_ir` の IR で確かめる（`fn_body` に `@tz.alloc(` がある）。受け入れ条件の `piped` が融合されることも、同じように確かめる（`@tz.alloc(` がない）。

4. `docs/architecture/04-ownership-and-lowering.md` の「配列」の PR71 の段落に、間の文が利用者の `drop` を実行しうるときの条件と、パイプの左辺を先に束縛することを書き、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

5. 性能への影響は、`examples/` と `benchmarks/` のプログラムの `tsuzuri build <Main.tz> --emit llvm` の出力を、修正の前後で比べて確かめます。1・2 を、GA72 と GA73 の不具合を防ぐ修正と一緒に試したときは、57 個のうち 49 個が同じでした。残りの 8 個は、そのとき試した GA73 の側の修正が、確保の大きさの検査を間の文の前へ移すものだったので、行の順だけが変わりました（GA73 の「進め方」は検査を移しません）。行の数と `@tz.alloc(` の数は変わりませんでした。

GA72 と GA73 が足す条件は、`find_single_consumer_call` などが作った束縛の並びを調べます。A は並びの順を直すので、どちらが先でも構いません。GA72 と GA73 だけでは、A の 5 つのプログラムも B も直りません。`src/fusion_law.rs` は、融合のほかの不具合のチケットも変えるので、1 つずつマージします。

## 受け入れ条件

- [ ] A の `Main.tz` は、`tsuzuri run` の既定・`-O0`・`-O1`・`-O2`・`-O3`・`--backend fast` で `39` を、`weighted 1` と `owned 4` のプログラムは `6 4016` を出力する。`Array.filter` のプログラムは、`tsuzuri build` の既定・`-O0`・`-O3` で作った実行ファイルで `3` を出力する。`d` が 0 のとき、`pick` の 2 つの形は、どちらも `index out of bounds` でトラップする。
- [ ] `owned 1000` は 2000000 を、native と wasm32 の `-O0`・`-O3` で返す。`TSUZURI_ASAN=1 node tests/features.mjs target/debug/tsuzuri fusion_order` で、AddressSanitizer の報告がない。
- [ ] B の `Main.tz` は、`tsuzuri run` の同じ設定で、`unlock` で始まる行を出力せずに、`integer division by zero` でトラップする。`Lock` の配列、`Owned.Function`、`dyn Display` の形も同じ。
- [ ] 正しい融合が残る。次の `Keep.tz` を `tsuzuri build Keep.tz --emit llvm -o keep.ll` でビルドすると、`piped` の IR に `@tz.alloc(` がない（HEAD `53d32133` でもない）。実行すると `5` を出力する。

```text
// パイプの右辺に、読むだけの実引数がある
def below :: i64 -> ref [i64] -> [i64] = \limit xs ->
    let mut b = Vec.empty()
    for x in xs do
        if x < limit then Vec.push_mut x (ref mut b)
    Vec.to_array b
def piped :: ref [i64] -> i64 -> i64 = \xs k ->
    let t = xs |> below (k * 2)
    let mut s = 0
    for y in t do
        s = s + y
    s

def main :: unit -> i32 = \() ->
    let xs = [5, 6, 7]
    do! IO.puts $"{piped (ref xs) 3}"
    0
```

- [ ] `--emit llvm` の出力で `@tz.alloc(` を含む行が、`benchmarks/layout/Main.tz` は 10 行、`benchmarks/apps/Main.tz` は 55 行のまま変わらない（HEAD `53d32133` で数えた）。
- [ ] `cargo nextest run --locked --test suite_stdlib fusion_law::`、`node tests/features.mjs target/debug/tsuzuri fusion_order`、`node scripts/gen-docs.mjs --check` が通る。

## 対象外

- 間の文が、P の読む値をムーブするか解放する不具合。GA72 の欠陥 1 で扱う。
- 間の文の `break`・`continue`・`return`。GA73 の欠陥 1 で扱う。K と P の中のものは、GA73 の欠陥 2・3、[GA63](GA63-fusion-law-soundness.md) の欠陥 2・3、GD68 で扱う。
- まとめたループを囲む関数やブロックが持つ値の解放が、呼び出し元の残りの文の後まで遅れる不具合。GB86 で扱う。
- 間の文が、`Drop` を持つ値を捕捉したふつうの関数値を捨てる形。GC35 で扱う。
