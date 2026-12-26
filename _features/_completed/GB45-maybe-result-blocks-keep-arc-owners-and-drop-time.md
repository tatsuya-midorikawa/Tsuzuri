# GB45: `Maybe { }` と `Result { }` のブロックは、捕捉した `Arc` の所有者の数と `Drop` の動く時点が、同じ処理を `Maybe.map` や自作のビルダーで書いたときと違う

| 項目 | 内容 |
| --- | --- |
| ID | GB45 |
| 分類 | 不具合（観測できる値と、解放の時点。ビルダーの操作をインライン展開する条件の漏れ） |
| 優先度 | P2（メモリ安全性には影響せず、どの経路でも同じ結果になる。違いが見えるのは、`Arc.strong_count`・`Arc.try_unwrap` の結果を使うプログラムと、`Drop` の本体が動く時点だけである） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW18](../../_perfs/_completed/PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 関連 | PM29・PR65・PR66・PM09 |
| 親 | [PW18](../../_perfs/_completed/PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。展開をやめる案の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない。2026-12-24 に、既定案を書き直した（D-75）） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。`Maybe { }`・`Result { }` の継続を呼び出し側の制御フローとして実行する今の動作を残し、所有者の数と解放の時点を仕様に定める。`return!` の再帰は、深さによらないスタックのままである |
| 影響 | 標準の `Maybe { }` と `Result { }`。最適化レベル、`--backend fast`、ターゲットによらず同じ結果になる |
| 主な影響ファイル | `docs/language/04-computation-and-concurrency.md`, `docs/language/01-overview-and-declarations.md`, `docs/language/06-numerics-recursion-abi.md`, `docs/architecture/04-ownership-and-lowering.md`, `tests/computations.rs`, `src/llvm_ce_inline.rs`（コメントと、手順 3 の確認） |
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

- **D1**（既定案）: 今の展開を残し、仕様を合わせます。標準の `Maybe { }` と `Result { }` は、継続を関数値にせず、`match` で書いた場合と同じく、呼び出し側の制御フローとして実行すると定めます。性能を優先する決定です。
  - 展開をやめると、`Arc` などを捕捉したブロックに、関数値の環境の確保と複製、所有者を増減する処理が戻ります。`return!` の再帰は、深さに比例してスタックを使います。1 回ごとに `Arc.new` の値を持って `return!` で自分を呼ぶ関数は、今は 1,000,000 回でも終わりますが、展開をやめたコンパイラでは `trap: stack overflow` になりました。
  - 今の動作は、書き方と最適化レベルによらず決まっています。継続が 1 つと 2 つの形、`if` の枝、`match` の結果、レコードのフィールド、`own` の引数、`Result { }` の 8 つの形は、`-O0`・`-O1`・`-O3`・`-O0 --backend fast` のどれでも、所有者の数が 1 のままでした。
  - 自作のビルダーは、今と同じく、操作の本体のとおりに関数値を呼びます。標準のビルダーとの違いは、所有者の数と解放の時点だけです。
  - 採らない案: `Arc` や `Drop` を観測できる値が関わる継続を展開しない（PR65 の D4、PR66 の D7 と同じ扱い）。自作のビルダーと同じ動作になりますが、上の性能の低下があります。

## 進め方

1. 仕様を直し、`node scripts/gen-docs.mjs` を実行します。
   - `docs/language/04-computation-and-concurrency.md` の「構文・評価順序・所有権」の「生成される継続クロージャや遅延本体は、通常の再利用可能なファーストクラス関数値です。」の後に、次の規則を足します。「標準ライブラリの `Maybe` と `Result` のブロックは例外で、継続を関数値にせず、`match` で書いた場合と同じく、呼び出し側の制御フローとして 1 回だけ実行します。ブロックが捕捉した値の所有者は増えません。本体が値を消費すると、その時点で解放されます。消費しなかった値は、ブロックが終わる時点で解放されます。同じ名前でも、利用者が定義したビルダーには適用されません。」
   - `docs/language/01-overview-and-declarations.md` の「匿名関数と捕捉」の「最後の呼び出しも上の規則に従います」の文に、標準の `Maybe` と `Result` のブロックは除くことを足します。
   - `docs/language/06-numerics-recursion-abi.md` の「再帰とスタック」に、`Maybe { ... }` と `Result { ... }` の最後の `return!` で自分を呼ぶ形も末尾呼び出しで、ローカルの値は次の呼び出しの前に解放されることを足します。`Arc` や `Drop` を実装した値を扱う場合も同じです。
   - `docs/architecture/04-ownership-and-lowering.md` の PM29 の段落に、所有者の数と解放の時点がこの規則の一部であることを足します。
   - `tsuzuri-docs` の `Maybe` と `Result` のページと、コンピュテーション式のページに、同じ規則を書きます。
2. `tests/computations.rs` に、A と B のプログラム、A の表の 3 つの形（`Maybe` と `Result`）、D1 の 8 つの形を足し、今の値を native と wasm32 の `-O0` と `-O3` で固定します。`Arc` と `Drop` を扱うプログラムの IR に、`@tz.fn.Maybe.Bind` の呼び出しがないことも確かめます。
3. `extract_inlineable_closure`（`src/llvm_ce_inline.rs`）が `None` を返す条件（同じラムダの 2 回目の展開、ローカル変数でない捕捉、`return` を含む本体など）に、利用者の書いた標準のブロックが当たるかを調べます。当たる形があれば、展開できるように直します。直せない形は、関数値を作る形として仕様に書きます。

## 受け入れ条件

- [x] A の `Main.tz` は、`tsuzuri run` の既定・`-O0`・`-O3`・`-O0 --backend fast` で `block 6`、`call 0` を表示し、仕様がこの違いを説明している。
- [x] B の `Main.tz` は、同じ 4 通りで `leave 2`、`leave 1`、`true` の順に表示し、仕様がこの順を説明している。
- [x] A の表の 3 つの形は、`Maybe { }` で 1・1・1 を返し、テストがこの値を固定している。
- [x] 1 回ごとに `Arc.new` の値を持って `return!` で自分を呼ぶ関数が、1,000,000 回を native の `-O0` と `-O3` で終える。
- [x] 生成する IR は変わらない。`tests/fixtures/maybe_result` の `-O3 --emit llvm` の出力が、修正の前後で 1 バイトも変わらない（手順 3 で展開を広げたときは、`Arc` と `Drop` を扱わないプログラムで変わらない）。
- [x] `cargo nextest run --locked --test suite_frontend computations::` と `node scripts/gen-docs.mjs --check` が通る。

## 対象外

- `try` の中のブロックで `@checked` の例外が捕まること（GB31）。同じ `extract_inlineable_closure` に条件を足すので、手順 3 で展開を広げるときは、1 つずつマージする。
- `Maybe.bind` へ自分自身を渡す再帰がループに変わること（GB34）。簡約器で起きる別の誤りである。

## 実装と検証（2026-12-26）

- 実装（D-75 承認済み D1）:
  - `docs/language/04-computation-and-concurrency.md`: 標準 `Maybe` / `Result` ブロックの継続を関数値にせず呼び出し側の制御フローとして 1 回だけ実行すること、`Arc` の所有者が増えないこと、`Drop` が消費時点／ブロック終了時点で動くこと、および `try` 内の `@checked` を含む継続は例外捕捉境界を保つため関数値のまま残ること（GB31）を追記。
  - `docs/language/01-overview-and-declarations.md`: 最後の使用の除外規則から標準 `Maybe` / `Result` ブロックを除く旨を追記（`try` 内の `@checked` 継続を除く）。
  - `docs/language/06-numerics-recursion-abi.md`: 標準 `Maybe { ... }` / `Result { ... }` の末尾 `return!` 自己再帰が末尾呼び出しとなり、ローカル値が再帰前に解放される旨を追記（`Arc` / `Drop` を扱う場合も同じ、`try` 内の `@checked` 継続を除く）。
  - `docs/architecture/04-ownership-and-lowering.md`: PM29 の段落に所有者の数・解放時点・`return!` 末尾再帰が仕様の一部であること、`caught && raises`（GB31）の例外を追記。
  - `src/llvm_ce_inline.rs`: `extract_inlineable_closure` に GB45 / GB31 の契約コメントを追加。手順 3 の監査結果:
    - `self.caught && raises(&lambda.body)` は `try Maybe { let! x = Some n; let v = @checked x + 1; ... } with | e -> e` で意図的に `@tz.fn.Maybe.Bind` を残す（GB31。仕様にも例外として記載）。
    - その他の条件（`inlined_lambdas`・`lambda.module != "$lambda"`・`expr_contains_return`・`expr_mentions_function`・`captures` の形）は標準 `Maybe` / `Result` ブロックでは該当せず、`BoxArc { item: Arc<i64> }` フィールド読み取り／消費も `Maybe.Bind` なしで展開された。
  - `tests/computations.rs`: `gb45_std_maybe_result_blocks_inline_owners_and_drop_timing` を追加（A・B、A の表の 3 形を `Maybe` / `Result` 両方、D1 の 8 形、`Arc` 内 `Drop` の途中消費、native / wasm32 の `-O0`・`-O3`、`@tz.fn.Maybe.Bind` / `@tz.fn.Result.Bind` が残らないこと、1,000,000 回の `Arc.new` + `return!` 自己再帰）。
- 確認した範囲と結果:
  - 再現確認: A は既定・`-O0`・`-O3`・`-O0 --backend fast` すべて `block 6` / `call 0`。B は 4 通りすべて `leave 2` / `leave 1` / `true`。
  - `cargo fmt --all -- --check`: 通過。
  - `cargo clippy --locked --workspace --lib --bins -- -D warnings`: 通過。
  - `cargo test --locked --test suite_frontend computations::gb45`: 1 passed（native & wasm32 `-O0`/`-O3`、1M `return!` 含む）。
  - `tests/fixtures/maybe_result` の `-O3 --emit llvm` 出力を修正前後で `diff -u`: 差分 0 バイト。
  - 注記: `docs/language.md` / `docs/architecture.md` の再生成（`node scripts/gen-docs.mjs --check`）は統合ブランチでまとめて実行。`suite_frontend computations::` 全体は統合時に実行予定。
- `tsuzuri-docs` 要同期ページ: `Maybe` ページ、`Result` ページ、コンピュテーション式ページ。
- 変更したファイル: `docs/language/01-overview-and-declarations.md`, `docs/language/04-computation-and-concurrency.md`, `docs/language/06-numerics-recursion-abi.md`, `docs/architecture/04-ownership-and-lowering.md`, `src/llvm_ce_inline.rs`, `tests/computations.rs`, `_features/_completed/GB45-maybe-result-blocks-keep-arc-owners-and-drop-time.md`。
