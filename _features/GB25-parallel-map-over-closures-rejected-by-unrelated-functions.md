# GB25: 関数値の配列を `Parallel.map_ref` で呼ぶ関数が、同じモジュールに無関係な関数を足すと `E1013` になる

| 項目 | 内容 |
| --- | --- |
| ID | GB25 |
| 分類 | 不具合（正しいプログラムの拒否。`Parallel` がコールバックに渡す要素の、借用の事実の誤り） |
| 優先度 | P3（モジュールにまれな組み合わせの関数があるときだけ起き、`Array.mapr` などで回避できる。誤ったコードは受理しない。変えていない関数にエラーが出るので、原因が分かりにくい） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 関連 | A31 |
| 親 | [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 状態 | todo |
| 起票 | 2026-12-23（借用と並行処理を組み合わせたプログラムの列挙で見つけ、別の担当が最初から再現して原因を直した。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、原因を確かめた担当がソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様が挙げる借用だけを足すようにする修正で、言語の意味も文書の約束も変えない） |
| 影響 | 関数値の配列を渡す `Parallel.map`・`Parallel.map_ref`。借用検査の誤りなので、すべての経路とターゲットに共通 |
| 主な影響ファイル | `src/ownership/checker_body.rs`（`E::Parallel` の検査）, `tests/parallel.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）: `total` は、上の 3 つの関数を使いません。

```text
def register :: own (unit -> i64) -> ref mut [(unit -> i64)..] -> unit = \f slots -> Array.write 0 f slots
def background :: unit -> i64 = \() -> Job.wait (Job.spawn (Owned.function (\() -> 5i64)))
def wrapped :: own ((unit -> i64) -> (unit -> i64)) -> own (unit -> i64) -> i64 = \wrap f -> { let g = wrap f; g () }
def total :: i64 -> i64 = \n ->
    let steps = [\() -> n, \() -> n + 1]
    let results = Parallel.map_ref (\step -> (deref step) ()) (ref steps)
    Array.sum (ref results)

def main :: unit -> i32 = \() ->
    do! IO.puts (total 20)
    0
```

- 実際の結果: `total` が拒否されます（`note` と `help` は省きました）。

```text
$ tsuzuri check Main.tz
./Main.tz:5:5: error[E1013]: 'steps' keeps a borrow of a part of itself, and the parts of a value are dropped in the order of their declarations: the borrowed part may be gone when a Drop.drop of a part dropped after it uses the borrow
  5 |     let steps = [\() -> n, \() -> n + 1]
    |     ^
```

| 変えたところ | 結果 |
| --- | --- |
| `register`・`background`・`wrapped` のどれか 1 つを消す | 受理（どれを消しても `41`） |
| `Parallel.map_ref` を、逐次の `Array.mapr` に変える | 受理（`41`） |
| `Parallel.map (\step -> step ()) (ref steps)` に変える | 同じ `E1013` |

- 期待する結果と根拠: 受理され、`41`（20 + 21）を出力するはずです。`steps` の関数が捕捉するのは `i64` の `n` だけで、コールバックは要素を 1 回呼ぶだけです。
  判定がモジュール全体の関数に依存すること自体は、`docs/language/03-types-and-memory.md` の「関数の結果が持つ借用」に書かれています。関数値へ格納する関数がモジュールにあるときは、「そうした関数値でありうる型（…）の呼び出しでは関数値の環境が借用する場所へも関数値と引数の借用を足し」ます。
  しかし、この呼び出しで足すべき借用はありません。関数値は借用を持たず、引数は `()` です。検査が足しているのは、`Parallel.map_ref` が要素を貸すための `steps` の借用です。
- 原因（行番号は HEAD `53d32133` のもの）: 中身の見えない関数値を呼ぶときの規則 `apply_opaque`（`src/ownership/checker_body.rs`）は、関数値への参照を通した呼び出しでは、その参照自身の借用を足しません。
  6676〜6678 行のコメントも「The code of the function value gets its own environment, not the reference to the function value that the call goes through」と書いています。参照を通したかどうかは、引数の印 `Arg::lent` で決まります。
  逐次の `Array.mapr` などは、`builtin_stores` がコールバックの引数に `lent: true` を付けます（7029 行）。`Parallel` の検査は、11425 行と 11427 行で `Arg::of(None, others)` を渡し、式がないので `lent` は `false` です。
  そのため、`(deref step) ()` が `steps` への借用を `steps` の中に格納しうるとみなされます。3 つの関数は、この格納を調べる条件をそろえるだけです。`register` が書き込みの事実を、`wrapped` が「`unit -> i64` の関数値は格納しうる」という事実を、`background` が「破棄で借用を読みうる」という事実を作ります。
- 同じ原因のほかの形: `unit -> i64` の関数値へ実際に格納する関数があるときは、`register` と `wrapped` がなくても拒否されます。次の `keeper` と `background` だけがあるモジュールでも、`total` は同じ `E1013` になります。`Array.mapr` を使えば受理されます。

```text
def keeper :: ref Mutex<[unit -> i64]> -> own (unit -> i64) -> i64 = \cell f ->
    let keep: unit -> i64 = \() -> { Mutex.with_lock cell (\s -> Array.write 0 f (ref mut (deref s)[0..])); 1 }
    keep ()
```

- 見つけ方: 関数値を渡す方法と、それを残す書き方を組み合わせたプログラムを列挙し、1 つずつ検査した判定と、100 個を 1 つのモジュールにまとめた判定を比べました。単独では受理される 36 個が、まとめると拒否されました。モデルは使っていないので、付録はありません。

## 進め方

1. `E::Parallel` の検査で、`Parallel` がコールバックに渡す要素の `Arg`（11425 行の `merged` と、11427 行の `Arg::of(None, others)`）に、`builtin_stores` と同じく `lent: true` を付けます。`init_with_worker` の `merged` には、今も付いています。`Arg::of(Some(…))` で式を渡す引数（`shared`）は、式の型から印が決まるので変えません。
   - `wrapped` のような関数を「格納しうる」に数えない案（`src/ownership/call_facts.rs` の `staged_types`）は採りません。`keeper` の形が直りません。
2. 確かめた結果: 1 の修正を当てたコンパイラでは、現状と同じ構成のプログラムが `41` を出力し、`keeper` と `Parallel.map` の形も受理されました。要素を残す逐次のコールバックは拒否されたままです。ほかの修正と一緒に当てた複製で、`suite_ownership` の 487 個は通りました。`suite_concurrency` で失敗した 1 個（162 個中）は、一緒に当てた `Routine.scope` の修正に対するものです。
   `Parallel` のコールバックは、借用を捕捉すると別の検査で拒否されます。要素の関数値が持つ借用は、`lent` のときも `contents_value` で足されます。
3. 回帰テストを `tests/parallel.rs` に足します。「現状」のプログラム、`Parallel.map` の形、`keeper` の形を受理して実行するテストと、受け入れ条件の拒否されるプログラムのテストです。
4. 言語仕様と `tsuzuri-docs` は変えません。

## 受け入れ条件

- [ ] 「現状」の `Main.tz`、`Parallel.map` に変えた形、`register` と `wrapped` の代わりに `keeper` を置いた形が受理され、`-O0` と `-O3` で `41` を出力する。
- [ ] 要素への参照を捕捉した関数を外のセルに残す次のプログラムが、今と同じくコールバックの位置（3:35）の `E1013`（`parallel callbacks and values cannot retain borrowed environments`）になる。

```text
def total :: ref Arc<Mutex<[unit -> i64]>> -> i64 = \slot ->
    let steps = [\() -> 5i64, \() -> 6i64]
    let counts = Parallel.map_ref (\step -> { Mutex.with_lock (Arc.get slot) (\s -> Array.write 0 (\() -> (deref step) () + 1) (ref mut (deref s)[0..])); 1i64 }) (ref steps)
    Array.sum (ref counts)

def main :: unit -> i32 = \() ->
    let slot = Arc.new (Mutex.create [\() -> 0i64])
    do! IO.puts (total (ref slot))
    0
```

- [ ] `cargo nextest run --locked --test suite_concurrency` と `cargo nextest run --locked --test suite_ownership` が通る。

## 対象外

- 仕様が書いている、モジュール全体の事実を使う安全側の規則そのもの。
- 高階関数の 2 つの呼び出しを同じものとみなす誤り（GC46）。関係のない関数で判定が変わる、別の原因である。
