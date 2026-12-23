# GB27: 末尾呼び出しにそのまま渡す 64 バイト超の仮引数が、後の引数の `return` で抜けると、最初ではなく最後に解放される

| 項目 | 内容 |
| --- | --- |
| ID | GB27 |
| 分類 | 不具合（`Drop` の実行順の誤り） |
| 優先度 | P3（どの値も 1 回だけ解放され、解放した値を読むこともない。`Drop` の副作用の順だけが、レコードの大きさによって変わる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | PR57・PR63・PR64・PM09 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルと実行結果の比較で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様どおりの順に直す修正で、言語の意味も文書の約束も変えない） |
| 影響 | 解放が要る 64 バイト超の `own` の仮引数を、自分の位置にそのまま渡す末尾呼び出しで、後の引数の `return` が実行されたとき。自己末尾呼び出しは、すべてのレベル、`-g`、`--backend fast`、wasm32。別の関数への保証された末尾呼び出しは、native の `-g` 以外（`-g` と wasm32 では、普通の呼び出しになるので正しい） |
| 主な影響ファイル | `src/llvm/emitter_expr.rs`（`emit_self_tail_jump`、`guaranteed_call`）, `tests/in_place_abi.rs`, `tests/fixtures/in_place_abi/Main.tz` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
record Mark { id: i64 }
instance Drop<Mark> { fn drop m = do! IO.puts $"  drop {m.id}" }

// 64 バイトを超えるので、ポインターで受ける
record Big { mark: Mark, a: i64, b: i64, c: i64, d: i64, e: i64, f: i64, g: i64, h: i64 }
def big :: i64 -> Big = \id -> Big { mark: Mark { id }, a: 0, b: 0, c: 0, d: 0, e: 0, f: 0, g: 0, h: 0 }

// 自己末尾呼び出し
def rec walk :: own Big -> own Big -> i64 -> i64 = \kept other n ->
    let _local = Mark { id: 3 }
    if n == 0 then kept.a
    else walk kept (if n == 1 then return 7 else other) (n - 1)

// 別の関数への、保証された末尾呼び出し
def rec ping :: own Big -> own Big -> i64 -> i64
def and pong :: own Big -> own Big -> i64 -> i64
fn rec ping kept other n =
    let _local = Mark { id: 3 }
    if n == 0 then kept.a
    else pong kept (if n == 1 then return 7 else other) (n - 1)
and pong kept other n = if n == 0 then other.a else ping kept other (n - 1)

// 対照: 末尾ではない呼び出し
def plain :: own Big -> own Big -> i64 -> i64 = \kept other n -> kept.a + other.a + n
def once :: own Big -> own Big -> i64 -> i64 = \kept other n ->
    let _local = Mark { id: 3 }
    let r = plain kept (if n == 1 then return 7 else other) (n - 1)
    r + 1

def main :: unit -> i32 = \() ->
    do! IO.puts "once"
    let a = once (big 1) (big 2) 1
    do! IO.puts "walk"
    let b = walk (big 1) (big 2) 1
    do! IO.puts "ping"
    let c = ping (big 1) (big 2) 1
    do! IO.puts $"{a} {b} {c}"
    0
```

- 実際の結果（`tsuzuri run Main.tz`。`-O0`・`-O0 --backend llvm`・`-O1`・`-O3` も同じ）: 解放の順は、`once` が 1・3・2、`walk` と `ping` が 3・2・1 です。`-O0 -g` では、`ping` だけが 1・3・2 になります。
- 期待する結果と根拠: 3 つとも 1・3・2。`kept` は、`return` のときには評価を終えた引数なので、ローカル変数 3 と、まだ仮引数の `other`（2）より先に解放されます。`docs/language/05-control-and-expressions.md` の「for / while」: 「順序は、まだ解放していない式の一時値（評価を終えた引数など）を作った逆の順に解放し、次に抜けるスコープの変数を内側から束縛の逆順に解放します」。「早期リターン（`return`）」の節も同じ順を書いています。
  同じプログラムでも、`Big` から `g` と `h` を消して 56 バイトにすると、3 つとも 1・3・2 になります。レコードの大きさで順が変わる理由は、仕様にありません。`h` だけを消した 64 バイトの版は、`walk` と `ping` が 3・2・1 です。`Drop` のある `Mark` には、解放したかどうかの印が 1 バイト加わるので（IR では `{ i64, i8 }`）、しきい値の 64 バイトを超えるためです。

- 原因（行番号は HEAD `53d32133` のもの）: ポインターで受けた仮引数を、同じ位置にそのまま渡すとき、次の 2 か所は、値を動かさずにポインターだけを渡します。仮引数は「まだ関数のもの」のままなので、後の引数の `return` は、これを待っている引数としてではなく、仮引数として最後に解放します。
  - `src/llvm/emitter_expr.rs` の `emit_self_tail_jump`（2241 行）の、`OwnedMove` のアーム（2343〜2358 行）
  - 同じファイルの `guaranteed_call`（2159 行）の、`Passed::Forwarded` にする条件（2194〜2200 行）

  どちらも、後の引数にジャンプがあるかを調べません。`emit_self_tail_jump` のすぐ上の `left`（2309〜2311 行）は、同じ理由で `expr_contains_jump` を調べています。

- 見つけ方: 引数を渡す規則のモデル（Lean 4）を実際のコンパイラーと比べるために、引数の途中で抜けるプログラムを実行して見つけました。モデルは末尾呼び出しを扱わないので、付録はありません。

## 進め方

1. 上の 2 か所の条件に、`!arguments[index + 1..].iter().any(Self::expr_contains_jump)` を足します。条件が偽のときは、すぐ下にある既存の経路（値を読み出して一時値にし、次の周か呼び出し先の格納場所へ書く）に進み、一時値は `return` の前に、作った逆の順に解放されます。
   ジャンプのない末尾呼び出しは今の経路のままなので、`dfa_fwd_loop` のように仮引数をそのまま渡すループは、値を複写しません。後の引数にジャンプがあるループでは、1 周ごとに、値の読み出しと書き込みが 1 回ずつ増えます。`-O3` では、これも最適化で消えることがあります。5 つの `Vec` を持つ 128 バイトのレコードを、後の引数に `return` があるまま 3 億周渡すループでは、直す前も後も約 0.2 秒でした。
2. `tests/fixtures/in_place_abi/Main.tz` に、`walk` と `ping` の形を、解放の順を記録して `assert` する `test` として足し、`tests/in_place_abi.rs` の `the_same_values_come_back_and_drop_in_the_same_order`（303 行）の `27 passed` の数を増やします。このテストは、native と wasm32 の `-O0`・`-O3` と `--backend fast` で実行されます。`walk` の形は次のとおりです。今は解放の順が `53412` になって失敗し、手順 1 を当てると通ります。

```text
@inline(never)
def rec early_walk :: ref Arc<Atomic<i64>> -> own Duo -> own Duo -> own i64 -> i64 = \log kept other n ->
    let _local = bag log 5
    if n == 0 then look (ref kept)
    else early_walk log kept (if n == 1 then return 77 else other) (n - 1)
test "a parameter that a tail call passes on is a finished argument for a later return" =
    check 77 12534 (\log -> early_walk log (duo log 1) (duo log 3) 1)
```

## 受け入れ条件

- [ ] `Main.tz` を `tsuzuri run` の既定、`-O0`、`-O0 --backend llvm`、`-O1`、`-O3`、`-O0 -g` で実行すると、`once`・`walk`・`ping` の後に、どれも `drop 1`、`drop 3`、`drop 2` がこの順に出力され、最後の行が `7 7 7` になる。`Big` から `g` と `h` を消した 56 バイトの版は、今と同じくこの順のままである。
- [ ] `Main.tz` の `(if n == 1 then return 7 else other)` を 3 か所とも `other` に変えたプログラムの `-O0 --emit llvm` の出力が、修正の前後で 1 バイトも変わらない。
- [ ] `cargo nextest run --locked --test suite_codegen in_place_abi::`、`cargo nextest run --locked --test suite_codegen tail_recursion::`、`cargo nextest run --locked --test suite_codegen slot_forwarding::` が通る。

## 対象外

- 末尾の呼び出しの引数の中の `return` で、返す値そのものが壊れる不具合。原因と直す関数が違うので、GA99 で直す。
