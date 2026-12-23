# GB45: `Maybe { }` と `Result { }` のブロックは、捕捉した `Arc` の所有者の数と `Drop` の動く時点が、同じ処理を `Maybe.map` や自作のビルダーで書いたときと違う

| 項目 | 内容 |
| --- | --- |
| ID | GB45 |
| 分類 | 不具合（観測できる値と、解放の時点。ビルダーの操作をインライン展開する条件の漏れ） |
| 優先度 | P2（メモリ安全性には影響せず、どの経路でも同じ結果になる。違いが見えるのは、`Arc.strong_count`・`Arc.try_unwrap` の結果を使うプログラムと、`Drop` の本体が動く時点だけである） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | PM29・PR65・PR66・PM09 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。D1 の既定案の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 要承認: D1（仕様に合わせて展開をやめるか、今の動作を仕様に書くか。既定案では、`Arc` などを持ったまま `return!` で自分を呼ぶ `Maybe { }`・`Result { }` の再帰が、深さに比例してスタックを使うようになる） |
| 影響 | 標準の `Maybe { }` と `Result { }`。最適化レベル、`--backend fast`、ターゲットによらず同じ結果になる |
| 主な影響ファイル | `src/llvm_ce_inline.rs`（`inline_std_sync_ces`、`extract_inlineable_closure`）, `src/llvm_io_direct.rs`（`watches`、`seen_to_drop`）, `tests/computations.rs`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

`src/llvm_ce_inline.rs`（PM29）は、標準の `Maybe` と `Result` のビルダーの操作を `match` に置き換え、継続のラムダの本体を呼び出し側へ埋め込みます。このとき、関数値の環境の複製と、関数の呼び出しの境界がなくなります。同じ種類の最適化（PR65 と PR66）は、この違いを観測できる値があるときは動きませんが、PM29 にはその条件がありません。行番号は HEAD `53d32133` のものです。

### A. 捕捉した `Arc` の所有者の数が違う

- 再現プログラム（`Main.tz`）:

```text
def with_block :: own Maybe<i64> -> Maybe<i64> = \source ->
    let shared = Arc.new 5i64
    Maybe {
        let! x = source
        return (match Arc.try_unwrap shared with | Ok value -> value + x | Error _ -> 0)
    }

def with_call :: own Maybe<i64> -> Maybe<i64> = \source ->
    let shared = Arc.new 5i64
    Maybe.map (\x -> match Arc.try_unwrap shared with | Ok value -> value + x | Error _ -> 0) source

def main :: unit -> i32 = \() ->
    Debug.print $"block {Maybe.or 100 (with_block (Some 1))}"
    Debug.print $"call {Maybe.or 100 (with_call (Some 1))}"
    0
```

- 実際の結果: `tsuzuri run Main.tz` の既定・`-O0`・`-O1`・`-O2`・`-O3`・`-O0 --backend fast` のすべてで、`block 6`、`call 0` を表示します。
- 期待する結果と根拠: どちらも 0 のはずです。関数値は繰り返し呼べるので、捕捉した `Arc` を消費する本体には複製が渡ります。所有者は 2 つ以上になり、`Arc.try_unwrap` は失敗します。
  - `docs/language/04-computation-and-concurrency.md` の「構文・評価順序・所有権」: 「生成される継続クロージャや遅延本体は、通常の再利用可能なファーストクラス関数値です。」
  - `docs/language/01-overview-and-declarations.md` の「匿名関数と捕捉」: 「関数値の複製は `Arc.share` と同じく所有者を増やします」。「`Rc`・`Arc`（弱参照を含む）、`Drop` を実装した値、（中略）のどれかを扱うプログラムでは、最後の呼び出しも上の規則に従います。複製を省くと、解放の時点や `Arc.strong_count` の値が変わるからです。」

- 同じ原因のほかの形: `std/Maybe.tc` の操作を写した自作のビルダー `Own.tc` を使うと、仕様どおりに関数値を呼びます。ブロックが捕捉した `Arc` の、`Arc.strong_count` の値は次のようになります。

| ブロックの本体 | `Maybe { }` | `Own { }` |
| --- | --- | --- |
| `let! x = a` の後で、`shared` を関数へムーブして数える | 1 | 3 |
| `let! x = a`、`let! y = b` の後で、`shared` を関数へムーブして数える | 1 | 4 |
| `let! x = a` の後で、`Arc.strong_count (ref shared)` を読む | 1 | 2 |

  `Drop` を実装した値を `Arc` に入れて捕捉し、本体の途中で消費すると、`Maybe { }` ではそこで `Drop` が動き、`Own { }` と `Maybe.map` では本体が終わった後に動きます。`Result { }` でも同じです。`Drop` を実装した値そのものは、関数値に捕捉できません（`E1005`）。

### B. `return!` で自分を呼ぶと、`Drop` が再帰の前に動く

- 再現プログラム（`Main.tz`）:

```text
record Level { depth: i64 }
instance Drop<Level> { fn drop level = Debug.print $"leave {level.depth}" }

def rec descend :: i64 -> Maybe<i64> = \n -> Maybe {
    let! x = if n == 0 then None else Some n
    let level = Level { depth: x }
    return! descend (level.depth - 1)
}

def main :: unit -> i32 = \() ->
    Debug.print $"{Maybe.is_none (descend 2)}"
    0
```

- 実際の結果: どの最適化レベルでも、`leave 2`、`leave 1`、`true` の順に表示します。
- 期待する結果と根拠: `leave 1`、`leave 2`、`true` の順のはずです。`return! e` は `Maybe.ReturnFrom e` で、`Maybe.Bind` に渡すラムダの中にあります。`Drop` を早く動かせるのは、「関数自身の直接の呼び出しが関数の最終結果となる「末尾呼び出し（tail call）」である場合」だけです（`docs/language/06-numerics-recursion-abi.md` の「再帰とスタック」）。同じ節は、`IO { ... }` の最後の `return!` だけを例外に挙げ、その例外からも、`Arc` や `Drop` を実装した値を扱う場合を除いています。`Maybe` と `Result` の記述はありません。
  `(if n == 0 then None else Some n) |> Maybe.bind (\x -> …)` と書くと、期待する順になります。

### 原因

`inline_std_sync_ces`（95 行）は、プログラムがどの値を扱うかを調べずに、すべての関数を書き換えます。

- A: `stage_closure_captures`（219 行）は、捕捉した値を環境の複製ではなくムーブで本体へ渡します。
- B: `rewrite` の `SyncOp::ReturnFrom` の分岐（542 行）は、`ReturnFrom` の呼び出しを外します。自分への呼び出しが関数の末尾に置かれるので、PM09 のループになり、ローカルの値はジャンプの前に解放されます。

PR65 と PR66 は、`src/llvm_io_direct.rs` の `watches`（419 行）で、参照カウント、`Drop` を実装した値、Objective-C・COM のオブジェクトを扱うプログラムかどうかを先に調べます（PR65 の D4、PR66 の D7）。

### 見つけ方

標準のビルダーの展開を Lean 4 で書き、所有者の数を読む 3 文までのブロック 1,828 個を列挙しました。904 個で所有者の数が仕様と違い、ほかの違いはありませんでした。コンパイラの結果は、すべてモデルと一致しました。

## 決定事項

- **D1**（既定案）: 仕様に合わせます。解放の時点や所有者の数を観測できる値が関わる継続は、展開しません。PR65 の D4 と PR66 の D7 で同じ違いを観測できる値について決めた扱いと揃い、標準のビルダーと、同じ操作を持つ自作のビルダーの動作が同じになります。
  代わりに、該当するブロックには関数値の環境の確保と複製が戻り、`return!` の再帰は深さに比例してスタックを使います。1 回ごとに `Arc.new` の値を持って `return!` で自分を呼ぶ関数は、今は 1,000,000 回でも終わりますが、修正を当てたコンパイラでは `trap: stack overflow` になりました（10,000 回は終わりました）。
  代案は、コードを変えずに、「標準の `Maybe` と `Result` のブロックは、継続を関数値にせず、呼び出し側の制御フローとして実行する」と仕様に書くことです。性能は変わりませんが、`Maybe { }` の意味が、展開規則の表と自作のビルダーから外れます。

## 進め方

1. `inline_std_sync_ces` の先頭で `io_direct::watches(module)` を 1 回求めます。偽なら、今と同じように展開します。真のとき、`extract_inlineable_closure` は、次のどちらかに当たる継続に `None` を返します。
   - 捕捉のどれかの型が `io_direct::seen_to_drop` に当たる（A）。`seen_to_drop` は `pub(super)` にします。関数値の環境は型から分からないので、関数値の捕捉も当たります。
   - 書き換えている関数が、仮引数、本体、本体が作るラムダのどれかに `seen_to_drop` の値を持ち、継続の本体がその関数を呼ぶ（B）。継続が関数のまま残れば、中の `return!` も展開されません。`Delay` が返す関数値はコンパイラが作るものなので、この値に数えません。

2. `tests/computations.rs` に、上の A と B のプログラム、A の表の 3 つの形（`Maybe` と `Result`）を足し、native と wasm32 の `-O0` と `-O3` で確かめます。`watches` が真のプログラムでも、`Arc` や `Drop` を実装した値を持たない関数の IR に `@tz.fn.Maybe.Bind` の呼び出しがないことも確かめます。

3. `docs/architecture/04-ownership-and-lowering.md` の PM29 の段落に条件を書き、`node scripts/gen-docs.mjs` を実行します。言語仕様は変えません。D1 で代案を選んだときは、1 と 2 の代わりに、`docs/language/04-computation-and-concurrency.md` の「コンピュテーション式の性能」、`docs/language/06-numerics-recursion-abi.md` の「再帰とスタック」、`tsuzuri-docs` の `Maybe` と `Result` のページに、今の動作を書きます。

## 受け入れ条件

D1 で既定案を選んだときの条件です。

- [ ] A の `Main.tz` は、`tsuzuri run` の既定・`-O0`・`-O3`・`-O0 --backend fast` で `block 0`、`call 0` を表示する。
- [ ] B の `Main.tz` は、同じ 4 通りで `leave 1`、`leave 2`、`true` の順に表示する。
- [ ] A の表の 3 つの形は、`Maybe { }` でも 3・4・2 を返す。
- [ ] `Arc` や `Drop` を実装した値を持たない関数の、1 回ごとに文字列を作る `return!` の再帰は、同じプログラムのほかの関数が `Arc` を使っていても、1,000,000 回を native の `-O0` と `-O3` で終える。
- [ ] `watches` が偽のプログラムの IR は変わらない。`tests/fixtures/maybe_result` の `-O3 --emit llvm` の出力が、修正の前後で 1 バイトも変わらない。
- [ ] `cargo nextest run --locked --test suite_frontend computations::` が通る。

## 対象外

- `try` の中のブロックで `@checked` の例外が捕まること（GB31）。同じ `extract_inlineable_closure` に条件を足すので、1 つずつマージする。
- `Maybe.bind` へ自分自身を渡す再帰がループに変わること（GB34）。簡約器で起きる別の誤りである。
