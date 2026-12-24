# PB53: `const def` の中の表で、要素を浅い値に置き換える代入（`table[i] = None` など）を繰り返すと、`tsuzuri check` の時間が要素数の 2 乗で増える

| 項目 | 内容 |
| --- | --- |
| ID | PB53 |
| 分類 | 性能（コンパイル時間。定数の評価器が、要素の代入のたびに表全体を走査する） |
| 優先度 | P3（結果は正しく、再現プログラムは 5,000 要素まで 0.4 秒以内に終わる。20,000 要素では、逆向きの代入なら 0.07 秒の検査に 4.8 秒かかる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW24](PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 関連 | D11・D22・D26・GA79（同じ `assign_into_eval` の `Expr` の分岐を変える） |
| 親 | [PW24](PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 状態 | todo |
| 起票 | 2026-12-23（評価器のソースで、予算に数えない走査を探して見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。修正を当てた複製で、`suite_stdlib`（380 件）と `suite_frontend`（635 件）が通った。ほかのテストは実行していない） |
| 承認 | 不要（受理するプログラムと、定数の値は変わらない） |
| 影響 | 定数の計算に使う `const def` で、配列・固定長配列・タプル・レコードの要素かフィールドに代入するか、`Vec.truncate` を使うプログラムの、`check`・`build`・`run` の時間。コンパイルしたプログラムの速度と、定数の値は変わらない |
| 主な影響ファイル | `src/const_machine.rs`（`assign_into_eval`、`EvalValue`、入れ子の上限の検査）, `tests/constants.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
const def clear_table :: i64 -> i64 = \n ->
    let mut table = new [Maybe<i64>] (n, \i -> Some i)
    for i in 0 ..< n do table[i] = None
    table.length

const LENGTH: i64 = clear_table 20000

def main :: unit -> i32 = \() ->
    do! IO.puts $"{LENGTH}"
    0
```

- 実際の結果: `/usr/bin/time -p tsuzuri check Main.tz` の `user`（CPU 時間）です。要素数を 2 倍にすると、時間は 2.6〜3.8 倍になります。`None` で始めて `Some i` を代入するプログラムは、評価する式の数が同じでも、ほとんど増えません。

| 要素数 | 2,500 | 5,000 | 10,000 | 20,000 |
| --- | --- | --- | --- | --- |
| `Some i` を `None` に置き換える | 0.14 秒 | 0.36 秒 | 1.24 秒 | 4.77 秒 |
| `None` を `Some i` に置き換える | 0.05 秒 | 0.07 秒 | 0.07 秒 | 0.07 秒 |

- 期待する結果と根拠: 要素 1 個の代入の時間が、表の大きさに比例しないことです。仕様は代入の計算量を書いていませんが、次の 2 つから欠陥と判断しました。
  - `docs/language/01-overview-and-declarations.md` の「コンパイル時に評価する関数（`const def`）」: 「資源上限は、評価全体で 1 つの予算（1,048,576。評価する式 1 個と、値 1 個の複製ごとにその値のノード数を引きます）」。この走査は予算から引かれないので、予算が評価の時間を抑えません。同じ形のループは 95,000 要素でも受理されるので、その検査には 100 秒ほどかかります【推定】。
  - D11 は、同じ評価器の 2 乗の遅さ（12,800 定数で 2.7 秒）を直しています。

- 原因（行番号は HEAD `53d32133` のもの）: 評価器は、値の入れ子の上限 128（`MAX_NESTING`）を検査するために、値ごとに `size` と `depth` を持ちます。`src/const_machine.rs` の `assign_into_eval` は、代入のたびに `depth` を正確な値に直します。

```text
} else if steps.len() + old_depth == local.depth {     // 2657: 新しい要素は、古い要素より浅い
    local.depth = measure(&local.expr).1;              // 2658: 表の全ノードを走査する
}
```

  古い要素が表の中で最も深い要素の 1 つで、新しい要素がそれより浅いときに、2658 行が表全体を走査します。すべての要素が同じ深さの表では、代入のたびにこの条件が成り立ちます。表の先頭に、代入しない深い要素 `Some (Some 1)` を 1 個置くと条件が成り立たなくなり、10,000 要素の `Some None` から `None` への置き換えは、1.23 秒から 0.06 秒になります。

- 同じ原因のほかの形（`user` の CPU 時間）:

| 代入 | 5,000 要素 | 10,000 要素 |
| --- | --- | --- |
| 隣どうしの交換（`Some i` と `None` が交互に並ぶ表） | 0.22 秒 | 0.65 秒 |
| 1 個の `Some 7` を端から端まで動かす（`table[i] = None` と `table[i + 1] = Some 7`） | 0.18 秒 | 0.46 秒 |
| レコードのフィールド（`table[i].owner = None`） | 0.93 秒 | 3.18 秒 |
| 入れ子の配列の行（`table[i] = []`。元の行は `[i]`） | 0.38 秒 | 1.31 秒 |

  `Vec` を含む配列・タプル・レコードの分岐（2714・2747・2771 行）は、代入のたびに全要素の `depth` の最大値を求めます。`Vec.truncate`（4485 行）と `Vec.pop`（4450 行）の `recompute_depth` も同じです。1 要素あたりの処理が軽いので、遅さは小さめです（`[Vec<i64>]` への代入は 10,000 要素で 0.20 秒、20,000 要素で 0.47 秒。`Vec.truncate` で 1 個ずつ減らすループは 20,000 要素で 0.37 秒、40,000 要素で 1.30 秒）。`Vec` の要素への代入の分岐（2691〜2694 行）は、深さを上限として持ち、下げないので、一定の時間で終わります。
- 見つけ方: 評価器のソースから、予算に数えない走査を探し、代入の向きだけを変えたプログラムの時間を比べました。モデルは使っていないので、付録はありません。

## 進め方

1. `src/const_machine.rs` で、`depth`（`Vec` では `max_elem_depth`）の意味を「正確な深さ」から「深さの上限」に変え、代入では下げないようにします。
   - `Expr` の分岐は `local.depth = local.depth.max(steps.len() + rhs.depth)` だけにし、2655〜2659 行の走査を消します。`Record`・`Tuple`・`Array` の分岐は `*depth = (*depth).max(1 + 代入した子の depth())` にします。`VecPop`・`VecTruncate`・`VecSplice` の分岐の `recompute_depth`（4450・4485・4630 行）もやめ、`VecSplice` では追加した要素の深さとの最大値にします。
   - 上限が 128 を超えて拒否する直前にだけ、値を走査して正確な深さを求め、値に書き戻してから判定します。この処理を 1 つの関数にまとめ、`aggregate_array`（1235 行）・`aggregate_tuple`（1268 行）・`aggregate_record`（1302 行）・`aggregate_construct`（1340 行）・`assign_place`（2544 行）・`vec_push_into`（3342 行）・`vec_insert_items`（3367 行）・`VecSet`（4544 行）・`VecSplice`（4624 行）の検査で使います。走査は `measure` と同じ作業列で書き、再帰を使いません。仕様の同じ節が「評価器は Rust の再帰を使わないので、再帰の深さでコンパイラの stack を使い切ることはありません。」と書いているからです。
   - 評価の結果（409 行の `into_frozen`）は、`Value::measured` で正確な深さにします。`src/constants.rs` の `charge`（1079 行）が、定数を展開する場所の深さにこの値を足して 128 と比べるからです。この走査は、直後の `charge` が引くノード数と同じ大きさです。
   - 128 段に近い値を作らないプログラムでは、深さを求める表全体の走査は、評価の最後の 1 回だけになります。
   - この修正を当てたコンパイラ（最適化を下げた開発用のビルド）では、「現状」のすべてのプログラムの検査が 0.12 秒以内に、95,000 要素の再現プログラムも 0.16 秒で終わりました。
   - 次の 2 つの案は採りません。走査を予算から引く案は、今は受理される 1,000 要素の再現プログラムを `E1026` にします。最も深い要素の個数を数える案は、1 個の `Some` を動かす形で、代入のたびの走査が残ります。
2. `tests/constants.rs` の `bounds_const_def_calls_steps_and_values`（879 行）に、次のプログラムを足します。`cleared` の `table` は、代入の前が 126 段、後が 2 段で、今は受理されて `10` を表示します。上限だけで判定すると、`once_deep ()` か `TABLE` を使う 8 つの行が、どれも誤って `E1026` になります。

```text
union Tree = Leaf | Node of [Tree]
record Holder { tree: Maybe<Tree> }

const def wrap :: i64 -> Tree -> Tree = \levels tree ->
    let mut result = tree
    for _ in 0 ..< levels do result = Node [result]
    result

const def cleared :: unit -> [Tree] = \() ->
    let mut table = [wrap 62 Leaf, Leaf]
    table[0] = Leaf
    table

const def once_deep :: unit -> Maybe<Tree> = \() -> Some (Node (cleared ()))

const def every_check :: unit -> i64 = \() ->
    let list = [once_deep ()]
    let (_, one) = (once_deep (), 1)
    let _holder = Holder { tree: once_deep () }
    let _nested = Some (once_deep ())
    let mut slots: [Maybe<Tree>] = [None]
    slots[0] = once_deep ()
    let mut items: Vec<Maybe<Tree>> = Vec.empty()
    Vec.push_mut (once_deep ()) (ref mut items)
    items = Vec.set 0 (once_deep ()) items
    list.length + one + slots.length + Vec.len (ref items)

const COUNT: i64 = every_check ()
const TABLE: [Tree] = cleared ()

def main :: unit -> i32 = \() ->
    let count = COUNT + (1 + (1 + (1 + (1 + TABLE.length))))
    do! IO.puts $"{count}"
    0
```

3. 時間は手元で計測し、CI に時間の合否は置きません（`AGENTS.md` の方針）。

## 受け入れ条件

- [ ] 20,000 要素の再現プログラムの `tsuzuri check` の CPU 時間が、`Some i` と `None` を入れ替えたプログラムの 2 倍以下になり、`tsuzuri run` の出力は `20000` のままである。
- [ ] 「同じ原因のほかの形」の表の 4 つは 5,000 要素と 10,000 要素、`[Vec<i64>]` への代入は 10,000 要素と 20,000 要素、`Vec.truncate` は 20,000 要素と 40,000 要素で比べ、どれも要素数を 2 倍にしたときの CPU 時間が 2 倍以下である。
- [ ] 「進め方」2 のプログラムが受理され、`10` を表示する。`table[0] = Leaf` の行を消すと、128 段を超える最初の行（`[once_deep ()]`）で `E1026` になる。
- [ ] 同じプログラムで `once_deep ()` か `TABLE` を使う 8 つの行は、1 つだけ残しても、`table[0] = Leaf` があれば受理され、なければ `E1026` になる。
- [ ] `cargo nextest run --locked --test suite_frontend` が、期待値を変えずに通る。

## 対象外

- 予算の数え方（評価する式と複製）と、上限の値（1,048,576 と 128）は変えません。
- `Vec` を含まない値で作った変数の要素に `Vec` を含む値を代入すると拒否される不具合は、GA79 で直します。GA79 の修正の後は、`[Maybe<Vec<i64>>]` の表への代入も `Array` の分岐を通ります。後に入れるほうが、この分岐の `depth` を「進め方」1 の規則に合わせます。
- レコードや配列の中の `Vec` を `Vec.push_mut` で深くすると、外側の `depth` が更新されず、入れ子の上限が検査されない不具合（`mut_vec_call`、2778〜2897 行）は、別の欠陥です。
