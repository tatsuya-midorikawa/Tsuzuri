# GC66: `const def` がレコードか配列の中の `Vec` に `Vec.push_mut` で深い値を入れると、入れ子 128 の上限が働かず、40,000 段でコンパイラがスタックオーバーフローで異常終了する

| 項目 | 内容 |
| --- | --- |
| ID | GC66 |
| 分類 | 不具合（コンパイラの異常終了。定数評価の資源上限の検査漏れ） |
| 優先度 | P2（コンパイラが診断を出さずに終わる。ただし、定数の中で値を 30,000 段より深く入れ子にするプログラムだけで起きる。それより浅いと、128 の上限を超えた値が受理される） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW19](../_perfs/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 関連 | D22・D26・PB53（同じ `depth` の持ち方を変える。後に入れるほうが、もう一方の規則に合わせる） |
| 親 | [PW19](../_perfs/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（定数評価の別の不具合を確かめている途中で、ソースを読んで見つけた。起票のときに再現プログラムを作り直し、もう一度実行して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（仕様に書いてある上限を、検査から漏れていた形にも当てはめる） |
| 影響 | `const` の評価。`check`・`build`・`run` のどれでも、ターゲットによらず起きる |
| 主な影響ファイル | `src/const_machine.rs`（`mut_vec_call`、`resolve_place_mut_vec`）, `tests/constants.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
record Kids { items: Vec<Tree> }
union Tree = Leaf | Node of Kids

const def nest :: i64 -> i64 = \n ->
    let mut node = Kids { items: Vec.empty() }
    for _ in 0 ..< n do
        let mut next = Kids { items: Vec.empty() }
        Vec.push_mut (Node node) (ref mut next.items)
        node = next
    n

const DEPTH: i64 = nest 40000

def main :: unit -> i32 = \() ->
    do! IO.puts $"{DEPTH}"
    0
```

- 実際の結果: `tsuzuri check Main.tz` が次の出力で異常終了します（終了コード 134）。`tsuzuri build Main.tz --target wasm32` も同じです。

```text
$ tsuzuri check Main.tz

thread 'main' has overflowed its stack
fatal runtime error: stack overflow, aborting
```

`nest` の引数を変えると、43・2,000・10,000・30,000 はどれも受理され、`tsuzuri run` がその数を表示します。1 段につき、値はレコード・`Vec`・`Node` の 3 段の入れ子になるので、43 で 128 を超えています。

- 期待する結果と根拠: 43 以上は `E1026` になるはずです。`docs/language/01-overview-and-declarations.md` の「コンパイル時に評価する関数（`const def`）」は、資源上限に「値の入れ子 128」を挙げ、「評価器は Rust の再帰を使わないので、再帰の深さでコンパイラの stack を使い切ることはありません。超過は `E1026`」と書いています。
  同じ鎖を次の 2 つの形で書くと、上限が働きます。
  - ループの中を `let mut items: Vec<Tree> = Vec.empty()`、`Vec.push_mut (Node node) (ref mut items)`、`node = Kids { items: items }` にすると、42 は受理、43 は `E1026`。
  - `next` を `Kids { items: Vec.of_array [Leaf] }` にして `next.items[0] = Node node` と代入すると、60 は `E1026`。
- 原因（行番号は HEAD `53d32133` の `src/const_machine.rs` のもの）: 評価器は、レコード・タプル・配列の値に深さ `depth` を、`Vec` に要素の最大の深さ `max_elem_depth` を持たせ、値を組み立てるときに 128 と比べます。
  - `mut_vec_call`（2778 行）は、レコードや配列の中の `Vec` を取り出し、`vec_push_into`（3335 行）で要素を足して、元の場所に戻します（2892 行）。このとき、変数からその `Vec` までの途中にあるレコード・タプル・配列の `depth` を直しません。
  - 上のプログラムの `next` の `depth` は、空の `Vec` を持つ 2 のままです。次の周の `Node node` は 3 段と数えられるので、`vec_push_into` の `1 + item_depth > MAX_NESTING`（3342 行）は真になりません。要素への代入（`assign_into_eval`、2585 行）は、途中の `depth` を直しています。
  - 深い値ができると、値の木をたどる再帰がスタックを使い切ります。`EvalValue` の `size`、`clone`、破棄は再帰で木をたどります。どれが先に使い切るかは確かめていません。
- 同じ原因のほかの形: `next.items |> Vec.push (Node node)` と書く形と、配列の要素の `Vec` に足す形（`Vec.push_mut (Node node) (ref mut next[0])`）も、2,000 段を受理します。`mut_vec_call` が処理するほかの組み込み（`Vec.extend_slice` など）は Copy の要素だけを受け取るので、この鎖は作れません。
- 見つけ方: 定数評価器のソースで、`depth` を直す場所と直さない場所を比べて見つけました。モデルの反例ではないので、付録はありません。

## 進め方

どちらの規則もソースを読んで決めたもので、修正として試してはいません。

1. `mut_vec_call` で `Vec` を戻すときに、変数からその `Vec` までの途中の値の深さを引き上げます。
   - `steps` の長さを `n`、戻す `Vec` の深さ（`1 + max_elem_depth`）を `d` とすると、`i` 番目（0 から数える）の値の深さは `n - i + d` 以上です。レコード・タプル・配列では `depth = max(depth, n - i + d)`、`Vec` では `max_elem_depth = max(max_elem_depth, n - i - 1 + d)` にします。
   - この関数が処理する組み込みは要素を足すだけなので、深さは下がりません。引き上げるだけなら、1 回の手数は `steps` の長さで済みます。兄弟の要素を全部見て計算し直す案は、要素の多い配列への追加が 2 乗の時間になるので採りません。
2. 引き上げた後の変数全体の深さ（`n + d`）が `MAX_NESTING` を超えたら、`limit(span)`（`E1026`）を返します。`assign_place` の `steps.len() + rhs.depth() > MAX_NESTING`（2544 行）と同じ判定です。
3. `tests/constants.rs` の `bounds_const_def_calls_steps_and_values` に、再現プログラムの 42（受理）、43 と 40,000（`E1026`）、`next.items |> Vec.push (Node node)` の形と配列の要素の形（2,000 段で `E1026`）を足します。

## 受け入れ条件

- [ ] 再現プログラムの `tsuzuri check` が、`Vec.push_mut` の行の `E1026` と終了コード 1 で終わる。
- [ ] `nest` の引数が 42 なら受理されて `tsuzuri run` が `42` を表示し、43 なら `E1026` になる。`next.items |> Vec.push (Node node)` と書いても同じになる。
- [ ] 「同じ原因のほかの形」の、配列の要素の `Vec` に足す形が、2,000 段で `E1026` になる。
- [ ] 浅い値の追加は今のまま受理される。次のプログラムが `499500` を表示する。

```text
record Row { cells: Vec<i64> }

const def total :: i64 -> i64 = \n ->
    let mut row = Row { cells: Vec.empty() }
    for i in 0 ..< n do Vec.push_mut i (ref mut row.cells)
    let mut sum = 0
    for i in 0 ..< n do sum = sum + row.cells[i]
    sum

const DEPTH: i64 = total 1000

def main :: unit -> i32 = \() ->
    do! IO.puts $"{DEPTH}"
    0
```

- [x] `cargo nextest run --locked --test suite_frontend const_eval:: constants::` が通る。

## 実装と検証（2026-12-26）

- 実装:
  - `src/const_machine.rs` の `Run::resolve_place_mut_vec` に `raise_depth: Option<usize>` を追加し、要素追加成功時に `steps` に沿った途中の `Record` / `Tuple` / `Array` の `depth` を `max(depth, (steps.len() - i) + d)` に、`Vec` の `max_elem_depth` を `max(max_elem_depth, (steps.len() - i) + d - 1)` に引き上げるように修正。
  - `Run::mut_vec_call` で `new_vec_depth = 1 + target_vec.max_elem_depth` に対し `steps.len() + new_vec_depth > MAX_NESTING` を検査し、超過時は `target_vec` を戻してから `limit(span)`（`E1026`）を返すように修正。
  - `tests/constants.rs` の `bounds_const_def_calls_steps_and_values` に `Edition::E2028` ヘルパーで、`Vec.push_mut (Node node) (ref mut next.items)`（42 受理、43・40,000 `E1026`）、`next.items |> Vec.push (Node node)`（42 受理、43・2,000 `E1026`）、配列要素の `Vec`（2,000 `E1026`）、浅い値の追加（`total 1000` が `499500`）を追加。
- 検証:
  - `cargo fmt --all -- --check`: 通過
  - `cargo clippy --locked --workspace --lib --bins -- -D warnings`: 通過
  - `cargo nextest run --locked --test suite_frontend -E 'test(const_eval::) | test(constants::)'`: 52 件中 51 件通過、失敗した `constants::bounds_const_def_calls_steps_and_values` の edition / pipe 構文修正後に再実行し 1 passed, 0 failed（合計 52 passed）。
  - 備考: CLI 手動実行（`tsuzuri check` / `run`）は Lane 方針により統合・CI へ委譲。
- 気づき（別チケット候補）: `ref mut next.items |> Vec.push_mut (Node node)` および `(ref mut next.items) |> Vec.push_mut (Node node)` が `src/const_rules.rs` の `validate_local_place_chain` で `E1026`（`const_assignment_target`）となる（本チケットでは `Vec.push` パイプ形式をテスト。必要なら別チケットで調査）。
- 文書: 仕様変更なし（既存の入れ子 128 上限への適合修正）。
- 変更ファイル: `src/const_machine.rs`, `tests/constants.rs`, `_features/_completed/GC66-const-def-nested-vec-push-skips-nesting-limit.md`

## 対象外

- 上限の 128 を変えること。
- 要素への代入のたびに深さを計算し直す時間（PB53）。
