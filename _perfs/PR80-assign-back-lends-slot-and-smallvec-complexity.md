# PR80: `v = SmallVec.set i x v` のように結果を同じ変数へ代入すると、`O(1)` と書かれた操作が 1 回ごとにインライン容量 N 個分のメモリを 2 回以上複製する

| 項目 | 内容 |
| --- | --- |
| ID | PR80 |
| 分類 | 性能（その場で更新できる呼び出しの前後に、値全体の複製が残る。計算量の記載の誤り） |
| 優先度 | P3（結果は正しく、費用は定数 N で抑えられる。N = 1024 では、1 回の `set` が `set_mut` の約 450 倍の命令を実行する） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW15](PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | C18・PR62・PR63・PR64 |
| 親 | [PW15](PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（計算量の記載を測定と生成コードで確かめて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。同じ変数への代入の形で値全体の複製をなくし、`O(1)` の記載を残す。`clone`・`of_slice`・`of_array` の記載は `O(n + k)` に直す |
| 影響 | 64 バイトを超え、解放が要る値（大きい N の `SmallVec`、固定長配列を持つレコードなど）を `v = f .. v` で更新するループと、`SmallVec.clone`・`of_slice`・`of_array`。値は変わらない |
| 主な影響ファイル | `src/llvm/emitter_expr.rs`（`TypedExprKind::Assign`）, `src/llvm_drop_plan.rs`（`Planner::fill`）, `src/llvm_inplace.rs`（`lent_slot`）, `std/SmallVec.tz`, `tests/in_place_abi.rs`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`。要素は 3 個のままで、N だけを変える）:

```text
def owned :: own SmallVec<i64, N> -> own i64 -> i64 = \start count ->
    let mut v = start
    for i in 0 ..< count do v = SmallVec.set (i % 3) i v
    deref (SmallVec.at 0 (ref v))

def in_place :: own SmallVec<i64, N> -> own i64 -> i64 = \start count ->
    let mut v = start
    for i in 0 ..< count do SmallVec.set_mut (i % 3) i (ref mut v)
    deref (SmallVec.at 0 (ref v))

def rec tail :: own i64 -> own i64 -> own SmallVec<i64, N> -> i64 = \i count v ->
    if i == count then deref (SmallVec.at 0 (ref v))
    else tail (i + 1) count (SmallVec.set (i % 3) i v)

def push_pop :: own SmallVec<i64, N> -> own i64 -> i64 = \start count ->
    let mut v = start
    for i in 0 ..< count do
        let (rest, _) = SmallVec.pop (SmallVec.push i v)
        v = rest
    SmallVec.len (ref v)

def cloned :: own SmallVec<i64, N> -> own i64 -> i64 = \start count ->
    let mut v = start
    let mut sum = 0
    for i in 0 ..< count do
        SmallVec.set_mut 0 i (ref mut v)
        let copy = SmallVec.clone (ref v)
        sum = sum + deref (SmallVec.at (i % 3) (ref copy))
    sum

def run :: string -> own SmallVec<i64, N> -> own i64 -> i64 = \form start count ->
    match form with
    | "set" -> owned start count
    | "set_mut" -> in_place start count
    | "push_pop" -> push_pop start count
    | "clone" -> cloned start count
    | _ -> tail 0 count start

def main :: [string] -> i32 = \args ->
    let count = Maybe.get (Parse.parse args[2])
    let small: SmallVec<i64, 16> = SmallVec.of_array [1, 2, 3]
    let large: SmallVec<i64, 1024> = SmallVec.of_array [1, 2, 3]
    let result = if args[1] == "16" then run (ref args[0]) small count else run (ref args[0]) large count
    do! IO.puts $"{result}"
    0
```

- 実際の結果: `tsuzuri build Main.tz -O3 -o main` の後、`/usr/bin/time -l ./main set 1024 1100000` の「instructions retired」から、回数を 100000 にした値を引き、1,000,000 で割った、1 回あたりの命令数です。

| 操作（1 つ目の引数） | 記載の計算量 | N = 16 | N = 1024 |
| --- | --- | --- | --- |
| `v = SmallVec.set ...`（`set`） | $O(1)$ | 51 | 3,149 |
| `SmallVec.set_mut`（`set_mut`） | $O(1)$ | 7 | 6 |
| 末尾呼び出しの引数の `SmallVec.set`（`tail`） | $O(1)$ | 9 | 9 |
| `SmallVec.push` と `SmallVec.pop`（`push_pop`） | 償却 $O(1)$ と $O(1)$ | 49 | 3,149 |
| `SmallVec.clone`（`clone`） | $O(n)$、$n$ は 3 | 8 | 1,568 |

`SmallVec` に限りません。`string` と `[i64; 1024]` を持つレコードを `state = step i state` で更新するループも、1 回に約 3,130 命令を実行します（フィールドへの直接の代入では約 7 命令）。
同じレコードの次の形も、1 回に 3,130〜3,140 命令です。

- 呼び出しを重ねる: `state = state |> step i |> step (i + 1)`
- 分岐の中で呼ぶ: `state = if i % 2 == 0 then step i state else step (i + 1) state`
- 別の変数を経由する: `let next = step i state` の後の `state = next`

- 期待する結果と根拠: N を変えても、`set`・`push`・`pop`・`clone` の命令数がほぼ同じになるはずです。`std/SmallVec.tz` の `@complexity` は、`set`（380 行）と `pop`（349 行）が `O(1)`、`push`（289 行）が `amortized O(1), worst O(n)`、`clone`（227 行）が `O(n)` です。
  この表を載せた `tsuzuri-docs/docs/stdlib/collections/small-vec.md` の「計算量」は、「$k$ はインライン容量 `N`（`empty` と `with_fill` は `N` 個のインラインスロットを初期化します）」と書き、この 2 つだけを $O(k)$ としています。

- 原因（行番号は HEAD `53d32133` のもの）:
  1. `v = f .. v`: `f` は引数の格納場所をその場で更新します（PR64）。しかし、呼び出し元は `v` の格納場所を貸さず、`v` から一時の格納場所へ、そこから別の一時の格納場所へ、そこから `v` へと、値全体を 3 回複製します（`--emit llvm` の N = 1024 の `owned` のループに、8,232 バイトを複製する `llvm.memcpy` が 3 個ある。`-O3` の実行ファイルのループには `memcpy` の呼び出しが 2 個残る）。
     貸さないのは、`src/llvm_drop_plan.rs` の `Planner::fill`（803 行）が、代入で上書きされる変数の move をすべて `written_over` に入れるからです。`dead_after` が偽になり、`free_slot`（`src/llvm_forward.rs:293`）と `lent_slot`（`src/llvm_inplace.rs:405`）が何も返しません。
     この判定は、別の値が後で入る変数を守るためのものですが、ここで入るのは、その呼び出しの結果です。残りの 2 回の複製は、`TypedExprKind::Assign`（`src/llvm/emitter_expr.rs:3448`）が結果を値として受け取り、`v` に書くためのものです。
  2. `clone`（`std/SmallVec.tz:234`）は `inline: values.inline` で N 個のスロットを全部複製します。`of_slice` と `of_array`（87・100 行。記載は `O(n)`）も、`empty` と同じく N 個のスロットを初期化します。

- 見つけ方: 測定と `--emit llvm` の出力です。モデルは使っていません。

## 決定事項

- **D1**（既定案）: 代入の形はコンパイラで直し、`O(1)` の記載を残します。`clone`・`of_slice`・`of_array` の記載は `O(n + k)` に直します。固定長配列のスロットは必ず初期化するので、標準ライブラリのコードだけでは N に比例する処理をなくせません。
- **D2**: コンパイラは変えず、所有値を受け取って返す `set`・`push`・`pop`・`clear` の記載も `O(k)` にします。末尾呼び出しと `let` の連鎖では N に比例しないので、実際より悪い記載になります。

## 進め方

1. `TypedExprKind::Assign` に、結果をその場に残す経路を足します。代入先がローカル変数の全体 `v` で、右辺が規約を持つ直接の呼び出し（`call_by_convention`）で、結果と対になる引数（`updated_argument`）が `v` そのもののとき（引数がまた規約を持つ呼び出しなら、内側へ順にたどって `v` に着くとき）、`v` の格納場所を引数に渡し、結果の書き戻しも古い値の解放もしません。これで 3 回の複製がすべてなくなります【推定】。`if`・`match` の分岐の中の呼び出しと、それ以外の代入は今のままにします。
   - 解放計画には、「この move の後にこの格納場所へ書くのは、この代入だけか」を答える、`dead_after` とは別の判定を足します。`dead_after` を緩めると、`let w = v` の後に `v` へ代入する形で、`w` の値が上書きされます【推定】。
   - `lent_slot` のほかの条件（後の引数にジャンプがない、ほかの引数が `v` の格納場所を指さない、`try` の中ではない、動的なローカルではない）は、そのまま適用します。
   - 呼び出しの前に `v` の格納場所をゼロで消さないこと、呼び出しの後の `v` を、解放計画と `moved_slots` が値のある変数として扱うことを確かめます。どちらかを誤ると、解放漏れか二重解放になります。格納場所を渡した後に `v` が動的なローカルに変わったときは、`src/llvm_forward.rs` の `giver` と同じく、引き継ぎを使わずに本体を出力し直します。
2. `std/SmallVec.tz` の 3 つの `@complexity` を `O(n + k)` に直し、`tsuzuri-docs` の `small-vec.md` の表を作り直します。同じページに、`let (rest, last) = SmallVec.pop v` の後の `v = rest` は値全体を複製するので、大きい N のループでは `pop_mut` を使うと書きます。
3. 回帰テストを `tests/in_place_abi.rs` に足します。`v = f .. v` と `v = v |> f |> g` のループの IR に、値全体の `llvm.memcpy` がないこと、確保と解放の回数が合うことを確かめます。貸さない形（`try` の中、`-g`、後の引数に `return` がある形）と、ほかの引数が先に `v` を読む形（`v = f (g (ref v)) v`）の値と解放の順序も入れます。
4. `docs/architecture/04-ownership-and-lowering.md` の「引数の格納場所に結果を返す（PR64）」の「呼び出し元」に、代入の形を書き足します。

## 受け入れ条件

- [ ] 「現状」と同じ測り方で、`set 1024` と、N = 1024 で `v = v |> SmallVec.set (i % 3) i |> SmallVec.set 1 i` を繰り返すループの 1 回あたりの命令数が、`set 16` の 2 倍以内になる。`set_mut` と `tail` の命令数は増えない。
- [ ] `tsuzuri build Main.tz -O3 --emit llvm -o main.ll` の N = 1024 の `owned` に、`llvm.memcpy` がない。
- [ ] 5 つの形の出力が修正の前後で同じである（回数 100000 で、`set`・`set_mut`・`tail` は 99999、`push_pop` は 3、`clone` は 1666849998）。
- [ ] 手順 3 の貸さない形と、先に `v` を読む形が、native と wasm32 の `-O0`・`-O3` で、修正の前と同じ値を返し、同じ順に解放する。AddressSanitizer のエラーもない。
- [ ] `cargo nextest run --locked --test suite_codegen` と `cargo nextest run --locked --test suite_stdlib small_vec::` が通る。

## 対象外

- `let (rest, last) = SmallVec.pop v` の後の `v = rest` に残る複製。別の変数からの代入（`let next = f v` の後の `v = next` も同じ）で、別の解析が要る。
- 右辺が `if`・`match` で、分岐の中で `f v` を呼ぶ形の複製。
- 未初期化の要素を持てる固定長配列。`clone` と `of_slice` を `O(n)` にするには要るが、言語の機能の追加になる。
