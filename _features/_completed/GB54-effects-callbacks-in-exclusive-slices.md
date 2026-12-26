# GB54: `@no_trap`・`@no_alloc`・`@terminates` の検査が、排他スライス `ref mut [(T -> U)..]` で受け取った関数値を呼ぶ関数を受理する

| 項目 | 内容 |
| --- | --- |
| ID | GB54 |
| 分類 | 不具合（効果の検査の誤り。属性が禁じる効果を持つ関数を受理する） |
| 優先度 | P2（利用者の表明を誤って認めるが、関数値を排他スライスで受け取るときだけで、生成されるコードは仕様どおりに動く） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 関連 | A20・C08・GB32・GC35 |
| 親 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 状態 | done |
| 起票 | 2026-12-23（GB32 の検証で同じ走査の利用者を調べて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様が拒否すると定めている形を拒否する修正。`E1031` になるのは、成り立たない表明だけ） |
| 影響 | 要素が関数値の排他スライスを、引数か、引数のレコードや `Maybe` の中に持つ、効果の属性を付けた関数と、それを呼ぶ属性付きの関数。`tsuzuri check` の判定の誤りなので、最適化の水準とターゲットによらない |
| 主な影響ファイル | `src/effects.rs`（`open_type`）, `src/check.rs`（排他スライスの要素もたどる走査）, `tests/effects_higher_order.rs`, `docs/stability.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
@no_trap
@terminates
def first :: ref mut [(i64 -> i64)..] -> i64 = \hooks ->
    if hooks.length > 0 then hooks[0] 1 else 0

def main :: Array<string> -> i32 = \args ->
    let zero = args.length
    let mut hooks: [i64 -> i64] = [\x -> x / zero]
    do! IO.puts (first (ref mut hooks))
    0
```

- 実際の結果: `tsuzuri check` は、何も表示せずに受理します。`tsuzuri run` は、既定・`-O0`・`--backend fast` のどれでも `trap: integer division by zero at ./Main.tz:8:42` で終わります。

- 期待する結果と根拠: `check` が `@no_trap` と `@terminates` の `E1031` で拒否するはずです。`docs/language/05-control-and-expressions.md` の「効果の表明（`@no_alloc`・`@no_copy`・`@no_trap`・`@terminates`）」は、「たどれない呼び出し（`dyn`、呼び出し元が選べる関数値の呼び出し）はどの属性も破ります。違反は `E1031`」と定めています。`first` が呼ぶ `hooks[0]` は、呼び出し元が選ぶ関数値です。引数の型を配列全体の `ref mut [(i64 -> i64)]` に変えると、今も `it runs a function value that its caller can choose` の `E1031` になります。

- 原因（行番号は HEAD `53d32133` のもの）: `src/effects.rs` の `summarize_roots` は、引数が関数値を持てない関数（閉じた関数）では、たどれない呼び出し `VALUE_CALL` を消します（3374〜3377 行、3383〜3385 行。「A closed callee only calls the function values that its own reach creates.」）。引数が関数値を持てるかを決める `open_type`（1581〜1588 行）は、`TypeContext::reaches` で型をたどります。この走査は、排他スライスの参照先の型 `Type::ArrayView` の要素を見ません（`src/type_arena.rs` の 466〜475 行で `_ => 0` に入る）。そのため `first` は閉じた関数とみなされ、`first` 自身の要約からも、呼び出し元の要約からも、この呼び出しが消えます。

- 同じ原因のほかの形: どれも `check` が受理し、実行するとゼロ除算でトラップします。

| 形 | 配列全体の `[(i64 -> i64)]` にしたとき |
| --- | --- |
| `@no_alloc` も付けた関数が、`match Array.try_at_mut 0 hooks with \| Some hook -> (deref hook) 1 \| None -> 0` で呼ぶ | 3 つの属性の `E1031` |
| 引数の型に排他スライスがない関数が、受け取った関数値を配列に入れ、`first` に渡す（`@no_trap def apply :: (i64 -> i64) -> i64 = \hook -> …`、属性のない `first (ref mut hooks)`） | `E1031` |
| 引数が、排他スライスの欄を持つレコード（`record Table {r} { hooks: ref mut {r} [(i64 -> i64)..], size: i64 }`） | レコードを宣言できない（`E1013`） |
| 引数の型が `Maybe<ref mut [(i64 -> i64)..]>` で、`match` で取り出したスライスの関数値を呼ぶ（`@no_trap`） | 関数値を取り出せない（`E1012`） |

- 見つけ方: GB32 の原因になった走査の、ほかの利用者を調べて見つけました。型の走査の 1 か所の抜けなので、付録のモデルはありません（同じ走査のモデルは、GB32 の付録にあります）。

## 進め方

1. `open_type` の走査を、排他スライスの要素の型もたどるものに替えます。述語は変えません。GB32 の手順 1 が、同じ走査（`src/check.rs` の `Type::holds_float` のループを一般化したもの）を作るので、先にマージした方に作り、もう一方はそれを使います。`open_type` の結果を使う場所（`is_open` を通す 1700・1743・1918・3261 行と、直接呼ぶ 3577 行）は変えません。
   - 引数の型に `without_views`（`src/ownership.rs` の 2756 行）を掛けるだけの修正では、上の表のレコードと `Maybe` の形が残ります。この関数は、レコードの欄と union の中を見ないからです。
   - `src/type_arena.rs` の `children` に `ArrayView` を足すと、効果の検査以外の判定（引数の既定の借用や、借用の検査）も変わるので、使いません。
   - GC35 も `open_type` を変えます。範囲は重ならないので、1 つずつマージします。
2. `tests/effects_higher_order.rs` に、上の表の 4 つの形と `Main.tz` の形が、種類 `effect_unknown_callee` の `E1031` になることを足します。受け入れ条件の 2 つのプログラムが受理されることも足します。
3. `docs/stability.md` の「既知の例外」に、新しく `E1031` になる形を書きます。仕様は直した後の動作のとおりなので変えません。`tsuzuri-docs` も変えません。

## 受け入れ条件

- [x] `Main.tz` が、`tsuzuri check` で `first` の本体の `hooks[0]` を指す `E1031`（`@no_trap` と `@terminates`）になる。
- [x] 上の表の 4 つの形が `E1031` になる。
- [x] 次のプログラムは今と同じく受理され、`3 3` を表示する。`known` の中の関数値は、`known` が作ったものだけなので、`first` の中の呼び出しがあっても閉じた関数である。

```text
def first :: ref mut [(i64 -> i64)..] -> i64 = \hooks -> if hooks.length > 0 then hooks[0] 1 else 0

@no_trap
def known :: i64 -> i64 = \n ->
    let mut hooks = [\x -> x + n]
    first (ref mut hooks)

@no_trap
def sum :: ref mut [i64..] -> i64 = \xs ->
    let mut total = 0
    for x in xs do total = total + x
    total

def main :: unit -> i32 = \() ->
    let mut xs = [1, 2]
    do! IO.puts $"{known 2} {sum (ref mut xs)}"
    0
```

- [x] `cargo nextest run --locked --test suite_types effects_` が通る。

## 対象外

- 排他スライスに書き込まれた参照が、呼び出しの後に残らないと LLVM に伝える誤り。GB32 で直す。

## 実装と検証（2026-12-26）

- 実装した内容:
  - `src/effects.rs` の `open_type` が `types.reaches` の代わりに既存の `types.reaches_with_views`（`src/check.rs`）を使うように変更し、排他スライス `ref mut [(T -> U)..]` の要素型も走査するようにした（レコードの欄・`Maybe` 内を含む）。
  - `tests/effects_higher_order.rs` に `callbacks_in_exclusive_slices_are_checked_for_effects` を追加し、`Main.tz` の形・表の 4 つの形が `E1031`（`effect_unknown_callee`）で拒否されること、閉じた呼び出し元 `known` と `sum` が受理されることを検証した。
  - `docs/stability.md` の「既知の例外」に GB54 の変更を追記した。
- 実行したコマンドと結果:
  - `cargo fmt --all -- --check`: 成功。
  - `node scripts/slot.mjs -- cargo nextest run --locked --profile ci --color never --show-progress=none --status-level=fail --final-status-level=fail --failure-output=immediate-final --test suite_types effects_`: 初回は新テストのインデント（Rust 文字列継続による空白欠落で `E1032`）以外 97/98 通過。修正後、`effects_higher_order::callbacks_in_exclusive_slices_are_checked_for_effects` を再実行し 1 passed（計 98 passed）。
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --all-targets -- -D warnings`: 成功。
- チケットから外れた判断: なし（`TypeContext::reaches_with_views` は既に存在していたため再利用した）。
- 更新した文書: `docs/stability.md`（`tsuzuri-docs` は更新不要）。
- 変更したファイル: `src/effects.rs`, `tests/effects_higher_order.rs`, `docs/stability.md`, `_features/_completed/GB54-effects-callbacks-in-exclusive-slices.md`。
