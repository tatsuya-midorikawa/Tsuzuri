# GB16: 関数の結果やリテラルに `?[k]`・`k?@[…]` を使うと、要素が `Copy` でも `E1013` になる

| 項目 | 内容 |
| --- | --- |
| ID | GB16 |
| 分類 | 不具合（正しいプログラムの拒否。オプショナル添字の変換が、一時値を早く終わらせる） |
| 優先度 | P2（`(digits 345)?[1]` のような普通の式が拒否され、診断はプログラムにない代入を説明する。先に `let` で束縛すれば回避できる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW18](../../_perfs/_completed/PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 関連 | A55・A56・A54 |
| 親 | [PW18](../../_perfs/_completed/PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルで作った無作為な式のプログラムで見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（仕様どおりに受理する修正で、言語の意味も文書の約束も変えない） |
| 影響 | 配列・固定長配列・`Vec`・リストの一時値への `?[k]` と `k?@[…]`。型検査での変換の誤りなので、すべての経路とターゲットに共通 |
| 主な影響ファイル | `src/check/checker_expr.rs`（`optional_index_base_borrow`、`optional_index_with_base`、`optional_index_typed_pair`）, `tests/index_class.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def digits :: i64 -> [i64] = \n -> [n / 100, n / 10 % 10, n % 10]

def main :: unit -> i32 = \() ->
    do! IO.puts (Maybe.or (-1) ((digits 345)?[1]))
    0
```

- 実際の結果: 拒否されます。

```text
$ tsuzuri check Main.tz
./Main.tz:4:33: error[E1013]: assignment lets a reference to a temporary value outlive this statement
  4 |     do! IO.puts (Maybe.or (-1) ((digits 345)?[1]))
    |                                 ^
  note: value borrowed here
    --> ./Main.tz:4:32
  4 |     do! IO.puts (Maybe.or (-1) ((digits 345)?[1]))
    |                                ^
  help: bind the borrowed value with 'let' in a scope that outlives the variable keeping the reference
```

- 期待する結果と根拠: 受理され、`4` を出力するはずです。`(digits 345)[1]`、`(Some (digits 345))?[1]`、`Array.try_item 1 (ref (digits 345))`、`let all = digits 345` の後の `all?[1]` は、今も `4` になります。
  - `docs/language/05-control-and-expressions.md` の「オプショナルチェイニング」は、「まず `expr` を 1 回評価します」「`expr` が非 `Maybe` 型ならそのまま対象コレクションとします」と書き、結果は「範囲内では `T: Copy` なら `Maybe<T>`」です。`expr` を変数に限る文はなく、`Maybe<i64>` は借用を持ちません。
  - `docs/language/03-types-and-memory.md` の「Ownership / Borrowing」は、値式の `ref expr` を「包含する最小の文（…）の終端まで生存する匿名一時スロットへ自動的に束縛され」と決めています。
- 原因（行番号は HEAD `53d32133` のもの）: `optional_index_base_borrow`（`src/check/checker_expr.rs` の 14215 行から）は、`base?[key]` を次のブロックに変えます。

```text
{ let $opt.base = ref base; let $opt.idx = key; if 範囲内 then Some $opt.base[$opt.idx] else None }
```

  `base` が一時値のとき、その値は `let $opt.base = …` の文に属し、文の終わりで破棄されます（`src/ownership/checker_body.rs` の 8290〜8291 行の `finish_stmt_temps`）。`$opt.base` は後で使われるので、8522〜8545 行の検査が `E1013` にします。
  同じ関数は、`base` が場所でないときに `explicit_rvalue_borrows` へ登録しています（14221〜14225 行）。一時値も受理するつもりだったと考えられます【推定】。`Maybe` の値は `build_maybe_match` が先に変数へ束縛するので、受理されます。
- 同じ原因のほかの形: 次の式も、同じ `E1013` になります（`numbers` は `[i64]` を返す関数、`box` は `[i64]` のフィールド `xs` を持つレコードを返す関数）。
  - `[7, 8]?[k]`、`[|7, 8|]?[k]`、`(Vec.of_array [7, 8])?[k]`、`(3 |> numbers)?[k]`、`(if k > 0 then numbers 3 else numbers 4)?[k]`、`(box 3).xs?[k]`
  - `k?@[numbers 3]`、`(numbers 3)?[Some k]`
  - 参照外しを通した一時値: `(ref (numbers 3))?[k]`、`(Rc.new (numbers 3))?[k]`、`(Arc.new (numbers 3))?[k]`、`(Rc.new (box 3)).xs?[k]`
  - 要素が一時値の外への共有参照の配列: `[ref s, ref s]?[k]`（`s` は `string` のローカル変数。参照は `Copy` で、結果は `s` だけを借りる）
- 見つけ方: 評価順序を調べる Lean 4 のモデルから無作為に作った 400 個のプログラムのうち、`(…)?@[[a, 4]]` を含む 4 個が拒否されました。モデルは原因の説明に使わないので、付録はありません。

## 進め方

1. `base` が一時値から始まるときは、ブロックの `let` の代わりに、腕が 1 つの `match` に変えます。`match` の対象の一時値は、腕の評価が終わるまで生きています。

```text
match ref base with | $opt.base -> { let $opt.idx = key; if 範囲内 then Some $opt.base[$opt.idx] else None }
```

   - 「一時値から始まる」とは、`base` が場所でない（`is_place` が偽）か、`base` の参照外し・フィールド・`Rc.get`／`Arc.get` の引数をたどると、場所でない式の `Borrow` に行き着くことです。変数、参照を返す関数の呼び出し、`const` の定数は、今のブロックのままにします。定数は `is_place` が偽ですが、一時値ではなく、`NUMS?[k]`（`const NUMS: [i64; 3] = [5i64, 6, 7]`）は今も受理されます。`optional_index_base_borrow` と同じく `constants::constant_id` で見分けます。
   - ブロックを作るのは `optional_index_with_base` と `optional_index_typed_pair` の 2 か所です。どちらも同じ補助関数で組み立てます。評価の順（`base` が先、`key` が後。`?@[` では逆）は変わりません。
   - この形を手で書いた `match ref (numbers 3) with | b -> if 0 <= k && k < b.length then Some b[k] else None` は、今も受理されます。`ref (deref (ref (numbers 3)))`、`ref (deref (Rc.get (ref (Rc.new (numbers 3)))))`、`ref (box 3).xs` を対象にした形も受理されます。
   - 先に値を束縛する案（`let $opt.value = base; let $opt.base = ref $opt.value`）は採りません。`(ref (numbers 3))?[k]` と `(Rc.new (numbers 3))?[k]` では、`base` が参照の先の場所なので、値を取り出せません。
2. 結果が一時値の借用を持つ形（要素が `Copy` でない配列、`Map`・`HashMap` の `Maybe<ref V>`）は、直した後も `E1013` のはずです【推定】。配列を対象に手で書いた `match` では、文言が「temporary value borrowed with 'ref' does not live beyond this statement; bind it with 'let' first」になります。今の文言より原因に合うので、そのまま使います。
3. 回帰テストを `tests/index_class.rs` に足します。「同じ原因のほかの形」を受理して値を確かめるテストと、手順 2 の形を拒否するテストです。
4. 言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

## 受け入れ条件

- [x] `Main.tz` が、`-O0`・`-O3`・`-O0 --backend fast` で `4` を出力する。`?[1]` を `?[9]` に変えると `-1` を出力する。
- [x] 「同じ原因のほかの形」の 13 個の式がすべて受理され、`k = 1` で 2 番目の要素の `Some` を、`k = 9` で `None` を返す。
- [x] `def words :: i64 -> [string] = \n -> [$"{n}", "x"]` の `(words 3)?[k]` と、`(Map.insert 1i64 5i64 (Map.empty()))?[k]` が、`E1013` のままである。
- [x] 今も受理される `NUMS?[k]`（上の定数）、`all?[k]`（変数）、`(Some (numbers 3))?[k]` が、`k = 1` で `Some 6`・`Some 4`・`Some 4` を、`k = 9` で `None` を返す（`all` は `numbers 3` を束縛した変数、`numbers n` は `[n, n + 1, n + 2]`）。
- [x] `cargo nextest run --locked --test suite_types index_class::` が通る。

## 対象外

- 要素が `Copy` でない一時値の検索を、同じ文の中で使う形（`match (words 3)?[k] with | Some v -> v.length | …`）の受理。結果の `Maybe<ref T>` が一時値の借用を持つので、今と同じく拒否する。

## 実装と検証（2026-12-25）

- 実装した変更:
  - `src/check/checker_expr.rs`: `optional_index_starts_at_temp`（`Field`・`BorrowOperand`・`ReferenceOperand`・`Dereference`・`Rc.get`／`Arc.get`・`Borrow(_, false)` をたどり、`through_deref` を経ない非場所・非定数を判定）と `wrap_optional_index_base` を追加。一時値から始まる場合は `TypedExprKind::Block` の代わりに、隠し対象 `$opt.match.` から `base_ref_local` を腕の束縛として受け取る単一腕 `TypedExprKind::Match` で包み（`eval_match` が `subject` の loan を消去しても `base_ref_local` が借用を保持する）、`optional_index_typed_pair` と `optional_index_with_base` の両方から共通利用する。
  - `tests/index_class.rs`: `gb16_optional_index_of_temporary_values` を追加（`Main.tz` の `-O0`・`-O3`・`-O0 --backend fast` で `4` / `-1`、13 個の一時値形式と定数・変数・`Maybe` 対照の `k = 1` / `k = 9` を `-O0`・`-O3` で実行確認、非 `Copy` 配列と `Map` の `E1013` 維持）。
- 実行したコマンドと結果:
  - `cargo fmt --all -- --check`: 成功
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: 成功
  - `node scripts/slot.mjs -- cargo nextest run --locked --test suite_types index_class:: --profile ci`: `27 passed, 611 skipped`
- 文書の更新: 不要（既存の言語仕様どおりの動作への修正）。
