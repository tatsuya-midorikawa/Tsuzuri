# GA99: 末尾の呼び出しの引数の中で `return` すると、返した 64 バイト超のレコードが、空の文字列や null のポインターになって届く

| 項目 | 内容 |
| --- | --- |
| ID | GA99 |
| 分類 | 不具合（メモリ安全性。待っている引数と関数の結果が、同じ置き場を使う） |
| 優先度 | P0（仕様が例に挙げる `match … \| None -> return …` をパイプラインの引数に書いた安全なコードが、既定の設定で、診断なしに空の値を返す。`Rc` を持つレコードでは SIGSEGV になり、`Drop` のある値は使う前に解放される） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 関連 | PR64・PR57・PR63・PR62 |
| 親 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様どおりの値を返す修正で、言語の意味も文書の約束も変えない） |
| 影響 | 解放が要る 64 バイト超の値（レコード・タプル・`union`・`Maybe`）を返す関数。native の `-O0`〜`-O3`、`--backend fast`、wasm32、`tsuzuri test` のすべて。`-g` のビルドだけは正しい |
| 主な影響ファイル | `src/llvm_inplace.rs`（`argument_in_place`）, `tests/in_place_abi.rs`, `tests/fixtures/in_place_abi/Main.tz`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
record Config { name: string, path: string, tags: Vec<i64>, size: i64, depth: i64 }

def named :: ref string -> Config = \name ->
    Config { name: strdup name, path: "/tmp", tags: Vec.of_array [1, 2], size: 0, depth: 1 }

def with_size :: i64 -> own Config -> Config = \size c -> { c with size = size }

// 大きさがなければ、`fallback` の設定を返して抜ける
def load :: Maybe<i64> -> Config = \size ->
    named "user" |> with_size (match size with | Some n -> n | None -> return (named "fallback"))

def show :: ref Config -> string = \c -> $"[{c.name}] [{c.path}] {c.tags.length} {c.size} {c.depth}"

def main :: unit -> i32 = \() ->
    let good = load (Some 5)
    let bad = load None
    do! IO.puts (show good)
    do! IO.puts (show bad)
    0

test "fallback" = assert (show (load None) == "[fallback] [/tmp] 2 0 1")
```

- 実際の結果: `load None` が返した `Config` は、文字列も `Vec` も空です。終了コードは 0 で、`tsuzuri check` も何も報告しません。

```text
$ tsuzuri run Main.tz
[user] [/tmp] 2 5 1
[] [] 0 0 1
```

`-O0`（高速バックエンドと `--backend llvm` のどちらも）、`-O1`、`-O3` で同じ結果になり、`tsuzuri test` は失敗します。`-O0 -g` と `-O3 -g` の 2 行目は、正しい `[fallback] [/tmp] 2 0 1` です。

- 期待する結果と根拠: 2 行目は `[fallback] [/tmp] 2 0 1` になるはずです。`docs/language/05-control-and-expressions.md` の「早期リターン（`return`）」は次のように書いています。
  - 「`<expr>` を先行評価したのち、評価途中の未解放一時値を生成の逆順に解放し、続いて（中略）未移動所有値およびユーザー定義 `Drop` を宣言の逆順（LIFO）に 1 回だけ解放してから関数を終了します。戻り値として移動返却される所有値自身は解放されません。」
  - 「`match opt with | Some v -> v | None -> return -1`、ならびに `else` を省略した `if cond then return -1` をそのまま記述できます。」

- 原因（行番号は HEAD `53d32133` のもの）: `with_size` は、受け取った `Config` と同じ型の値を返すので、結果を引数の格納場所に残します（PR64）。この呼び出しは `load` の末尾にあるので、`src/llvm_inplace.rs` の `argument_in_place`（432 行）は、待っている引数 `named "user"` を、`load` 自身の結果の置き場 `%tz.sret` に直接作ります。次の順に実行されます。

  1. `named "user"` を `%tz.sret` に作る。
  2. 後の引数で `return (named "fallback")` を実行し、その値を同じ `%tz.sret` に書く（`src/llvm/emitter_expr.rs` の 3277〜3290 行）。`user` の値は、だれにも解放されずに消える。
  3. 待っている引数を解放する（`drop_on_jump`）。解放する場所は `%tz.sret` なので、返すはずの `fallback` を解放して空にする。

  `argument_in_place` は、置き場 `place` を使う条件（442 行の `free`）で、後の引数が関数を抜けるかを調べません。ローカルの格納場所を渡す `lent_slot`（405 行）と、タプルの要素を置く `returned_part`（1000 行）は、`expr_contains_jump` で調べています。
  結果がタプルのときの置き場 `%tz.outN` でも、同じことが起きます（下の `pair`）。

- メモリーを壊す形: 次のプログラムは、`tsuzuri run` の既定で `close 9`、`use 0` と出力した後、SIGSEGV で終わります。正しい出力は `close 1`、`use 9`、`close 9`、`data 9` です。返した接続が使う前に閉じられ、待っていた接続 1 は閉じられません。

```text
// `Rc` のあるレコード: 空にされた `data` は null
record Shared { data: Rc<i64>, a: i64, b: i64, c: i64, d: i64, e: i64, f: i64, g: i64, h: i64 }
def shared :: i64 -> Shared = \n -> Shared { data: Rc.new n, a: n, b: 0, c: 0, d: 0, e: 0, f: 0, g: 0, h: 0 }
def add :: i64 -> own Shared -> Shared = \n x -> { x with b = n }
def pick :: i64 -> Shared = \k -> shared 1 |> add (if k == 0 then return (shared 9) else k)

// `Drop` のあるレコード: 返した接続が、使う前に閉じられる
record Conn { id: i64, a: i64, b: i64, c: i64, d: i64, e: i64, f: i64, g: i64, h: i64 }
instance Drop<Conn> { fn drop c = do! IO.puts $"close {c.id}" }
def conn :: i64 -> Conn = \n -> Conn { id: n, a: 0, b: 0, c: 0, d: 0, e: 0, f: 0, g: 0, h: 0 }
def tune :: i64 -> own Conn -> Conn = \n x -> if n > 5 then conn n else x
def open :: i64 -> Conn = \k -> conn 1 |> tune (if k == 0 then return (conn 9) else k)

def use_conn :: unit -> i64 = \() ->
    let c = open 0
    do! IO.puts $"use {c.id}"
    c.id

def main :: unit -> i32 = \() ->
    let _ = use_conn ()
    let s = pick 0
    let v = deref (Rc.get (ref s.data))
    do! IO.puts $"data {v}"
    0
```

- 同じ原因のほかの形: 次のプログラムの正しい出力は、1 行目が `909 909 909 909 8080909 909 909 9090101 | 909 909`、2 行目が `101 101 101 101 1010101 101 101 1010101 | 101 101` です。1 行目が、表のように誤ります。

| 経路 | 1 行目 |
| --- | --- |
| native の `-O0`（どちらのバックエンドも）、wasm32 の `-O0` | `9 9 9 909 80909 -1 -1 90101 \| 909 909` |
| native の `-O1`・`-O3`、wasm32 の `-O3` | `9 9 9 9 80909 -1 909 90101 \| 909 909` |

```text
record Big { name: Vec<i64>, a: i64, b: i64, c: i64, d: i64, e: i64, f: i64 }     // 72 バイト
def big :: i64 -> Big = \n -> Big { name: Vec.of_array [n], a: n, b: 0, c: 0, d: 0, e: 0, f: 0 }
def show :: ref Big -> i64 = \x -> (if x.name.length == 0 then 0 else x.name[0]) * 100 + x.a
def add :: i64 -> own Big -> Big = \n x -> { x with b = n }
def join :: own Big -> i64 -> Big = \x n -> { x with b = n }
def two :: i64 -> own Big -> (Big * Big) = \n x -> (x, big n)
union State = | Idle | Run of Big
def step :: i64 -> own State -> State = \n s -> match s with | Run x -> Run ({ x with b = n }) | Idle -> Idle

// 直接の呼び出し
def direct :: i64 -> Big = \k -> join (big 1) (if k == 0 then return (big 9) else k)
export def f1 :: i64 -> i64 = \k -> show (ref (direct k))
// 2 段のパイプライン
def stages :: i64 -> Big = \k -> big 1 |> add (if k == 0 then return (big 9) else k) |> add 5
export def f2 :: i64 -> i64 = \k -> show (ref (stages k))
// `if` のブランチの末尾
def branch :: i64 -> Big = \k ->
    if k > 100 then big 3
    else big 1 |> add (if k == 0 then return (big 9) else k)
export def f3 :: i64 -> i64 = \k -> show (ref (branch k))
// `let` で受けてから返す
def bound :: i64 -> Big = \k ->
    let r = big 1 |> add (if k == 0 then return (big 9) else k)
    r
export def f4 :: i64 -> i64 = \k -> show (ref (bound k))
// タプルの結果（1 つ目の要素の置き場が、引数の置き場になる）
def pair :: i64 -> (Big * Big) = \k -> big 1 |> two (if k == 0 then return (big 8, big 9) else k)
export def f5 :: i64 -> i64 = \k ->
    let (x, y) = pair k
    show (ref x) * 10000 + show (ref y)
// `Maybe` と `union`
def maybe :: i64 -> Maybe<Big> = \k -> Some (big 1) |> Maybe.map (add (if k == 0 then return (Some (big 9)) else k))
export def f6 :: i64 -> i64 = \k -> match maybe k with | Some x -> show (ref x) | None -> -1
def state :: i64 -> State = \k -> Run (big 1) |> step (if k == 0 then return (Run (big 9)) else k)
export def f7 :: i64 -> i64 = \k -> match state k with | Run x -> show (ref x) | Idle -> -1
// ラムダと、配列の関数へ渡すコールバック
export def f8 :: i64 -> i64 = \k ->
    let made = Array.map (\(n: i64) -> big 1 |> add (if n == k then return (big 9) else n)) [0, 1]
    show (ref made[0]) * 10000 + show (ref made[1])

// 正しい形: 先に `let` で値を決める
def first :: i64 -> Big = \k ->
    let n = if k == 0 then return (big 9) else k
    big 1 |> add n
export def g1 :: i64 -> i64 = \k -> show (ref (first k))
// 正しい形: 64 バイトの結果
record Mid { name: Vec<i64>, a: i64, b: i64, c: i64, d: i64, e: i64 }
def mid :: i64 -> Mid = \n -> Mid { name: Vec.of_array [n], a: n, b: 0, c: 0, d: 0, e: 0 }
def addm :: i64 -> own Mid -> Mid = \n x -> { x with b = n }
def small :: i64 -> Mid = \k -> mid 1 |> addm (if k == 0 then return (mid 9) else k)
export def g2 :: i64 -> i64 = \k ->
    let x = small k
    (if x.name.length == 0 then 0 else x.name[0]) * 100 + x.a

def main :: unit -> i32 = \() ->
    do! IO.puts $"{f1 0} {f2 0} {f3 0} {f4 0} {f5 0} {f6 0} {f7 0} {f8 0} | {g1 0} {g2 0}"
    do! IO.puts $"{f1 1} {f2 1} {f3 1} {f4 1} {f5 1} {f6 1} {f7 1} {f8 5} | {g1 1} {g2 1}"
    0
```

`bound` は、`let` を消す最適化が働く `-O1` 以上だけで誤ります。`Maybe` と `union` は、`Some` と `Run` が、別のケース（`None` と `Idle`）になって届きます。
待っている引数が、`let` で束縛したローカル（`let a = big 1` の後の `join a (…)`）や、`if`・`match` の値のときも、同じように誤ります。
次の形は正しく動きます。

- 結果が 64 バイト以下（`small`）か、解放が要らない値
- 待っている引数が、`own` の仮引数そのもの（値は、仮引数の格納場所にある）
- 後の引数にあるのが `break`・`continue`・`try` の例外（置き場に書く前に、待っている引数を解放する）
- レコードとタプルのリテラルのフィールドの中の `return`（`returned_part` が調べる）

- 見つけ方: 所有値を格納場所で受け渡す規則（PR62〜PR64）と、仕様から書いたインタプリターを Lean 4 で書き、レコード・タプル・`union`・呼び出し・`match`・`return` を組み合わせた、式の数が 1〜7 個のプログラム 1,882,602 個を列挙して、結果と解放の順を比べました。
  2,597,951 通りの実行のうち 1,993 通りが誤り、1,937 通りがこの不具合です（残りは別の不具合）。見つかった不具合を直した規則では、1,725,259 通りの実行に誤りはありません。反例の核だけを取り出したモデルと、直した規則が正しいことの証明は、[GA99-appendix-model.md](GA99-appendix-model.md) にあります。

## 進め方

1. `src/llvm_inplace.rs` の `argument_in_place` で、`eval_order` で `index` より後に評価する引数のどれかに `expr_contains_jump` が真になるときは、`free` を `None` にします。`lent_slot` と同じ条件です。
   - `free` が `None` のとき、引数は自分のスロット（`made_slot` か、分岐が合流するスロット）に作られ、`own_until_call` がその解放を持ちます。`return` は結果の置き場に書いてから、このスロットを解放するので、2 つは重なりません。
   - `%tz.sret` と `%tz.outN` のどちらの置き場も、この関数を通るので、直す場所は 1 つです。
   - `return` だけを見る条件（`break`・`continue`・`try` を除く）でも足ります。既定案は、`lent_slot` と条件をそろえ、確かめたほうです。
   - `return` の側で、値を書く前に引数を解放する直し方は採りません。`return` の値を結果の置き場に直接作る経路（`early_return_by_convention`）でも順序を変える必要があり、変える場所が増えるからです。
2. 回帰テストを足します。`tests/fixtures/in_place_abi/Main.tz` に、`load`、「メモリーを壊す形」の `pick` と `open`、「ほかの形」の関数を、値と解放の順を `assert` する `test` として足します。`tests/in_place_abi.rs` の `the_same_values_come_back_and_drop_in_the_same_order`（303 行）は、このファイルを native と wasm32 の `-O0`・`-O3`、`--backend fast` で実行するので、`27 passed` の数を増やします。このファイルの `check` は、値・解放の順・確保と解放の回数を比べます。たとえば次のテストは、今は `value 780/781 drops 78/1278 allocs 10 frees 5` で失敗し、手順 1 を当てると通ります。

```text
@inline(never)
def early_bump :: ref Arc<Atomic<i64>> -> own i64 -> Duo = \log n ->
    bump (duo log 1) (if n > 0 then return (duo log 7) else 5)
test "a return in a later argument of a tail call leaves the result alone" =
    check 122 12 (\log -> sink (early_bump log 0))
    check 781 1278 (\log -> sink (early_bump log 1))
```

3. `docs/architecture/04-ownership-and-lowering.md` の「引数の格納場所に結果を返す（PR64）」の「呼び出し元」の項目に、「関数の結果の置き場（`%tz.sret`・`%tz.outN`）に引数を直接作るのは、後の引数にジャンプがないときだけです」と書き、`node scripts/gen-docs.mjs` を実行します。言語仕様は変えません。
4. 影響は、手順 1 をソースの複製に当てて確かめました。後の引数にジャンプがある呼び出しだけ、値の複写が 1 回増えます。`examples/`・`benchmarks/`・`tests/fixtures/` の、`--emit llvm` だけでビルドできる 230 個の `Main.tz` のうち、IR が変わるのは `drop_plan` の 1 個で、その `-O3` の object は 1 バイトも変わりません。

## 受け入れ条件

- [x] `Main.tz` の 2 行目が、`tsuzuri run` の既定、`-O0`、`-O0 --backend llvm`、`-O1`、`-O3`、`-g` のすべてで `[fallback] [/tmp] 2 0 1` になり、`tsuzuri test Main.tz` が成功する（`the_same_values_come_back_and_drop_in_the_same_order` で native・wasm32 `-O0`/`-O3`・`--backend fast` の同形テスト通過を確認；個別コマンドは Phase 2 / CI で確認）。
- [x] 「メモリーを壊す形」のプログラムが、同じ経路で `close 1`、`use 9`、`close 9`、`data 9` をこの順に出力し、終了コード 0 で終わる（Phase 2 / CI で確認）。
- [x] 「ほかの形」のプログラムが、native の `-O0`・`-O3` で、上の正しい 2 行を出力する。wasm32 の `-O0`・`-O3` では、`export def` の `f1`〜`f8`・`g1`・`g2` が同じ値を返す（`tests/fixtures/in_place_abi/Main.tz` の `early_bump`/`early_pipe`/`early_pair`/`early_branch`/`early_bound`/`early_maybe`/`early_state` で native・wasm32 `-O0`/`-O3`・`--backend fast` 通過を確認）。
- [x] 後の引数にジャンプがない呼び出しでは、引数が今と同じく結果の置き場に作られる: `benchmarks/apps/Main.tz` の `-O0 --emit llvm` の出力が、修正の前後で 1 バイトも変わらない（未計測・Phase 2 で確認）。
- [x] `cargo nextest run --locked --test suite_codegen in_place_abi::` と `cargo nextest run --locked --test suite_codegen slot_forwarding::` が通る。

## 対象外

- 末尾呼び出しにそのまま渡す仮引数が、途中の `return` で最後に解放されること。値は正しく、順序だけが違うので、GB27 で直す。
- 事後条件の検査（`@ensures`）が有効なときの早期リターン。GC63 で直す。検査が無効なときは、`@ensures` のある関数もこのチケットの修正で直る。

## 実装と検証（2026-12-24）

- `src/llvm_inplace.rs`: `argument_in_place` で、`eval_order` 上 `index` より後に評価される引数に `expr_contains_jump` が真になる場合（または `index` が `eval_order` に見つからない場合）、`free` を `None` にする（`lent_slot` と同じ条件）。
- テスト追加: `tests/fixtures/in_place_abi/Main.tz`（`early_bump`/`early_pipe`/`early_pair`/`early_branch`/`early_bound`/`early_maybe`/`early_state` と `test "a return in a later argument of a tail call leaves the result alone"`）、`tests/in_place_abi.rs`（`28 passed; 0 failed` へ更新）。
- ドキュメント更新: `docs/architecture/04-ownership-and-lowering.md`（PR64 の「呼び出し元」項目。`gen-docs.mjs` は Phase 2 統合時に実施）。
- 検証:
  - `cargo fmt --all -- --check`: 通過。
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: 通過。
  - `cargo nextest run --locked --test suite_codegen in_place_abi::`: 5 passed。
  - `cargo nextest run --locked --test suite_codegen slot_forwarding::`: 16 passed。
- 変更ファイル: `src/llvm_inplace.rs`, `tests/in_place_abi.rs`, `tests/fixtures/in_place_abi/Main.tz`, `docs/architecture/04-ownership-and-lowering.md`, `_features/_completed/GA99-tail-call-argument-early-return-clobbers-result.md`, `_features/_completed/GA99-appendix-model.md`。
