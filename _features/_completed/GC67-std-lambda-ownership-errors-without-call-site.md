# GC67: `Seq.of_iter` のように、標準ライブラリの関数の中のラムダで所有権エラーが見つかると、利用者の呼び出しの位置がどこにも示されない

| 項目 | 内容 |
| --- | --- |
| ID | GC67 |
| 分類 | 不具合（診断。位置の欠落） |
| 優先度 | P2（エラーのどこにも利用者のファイルの位置がなく、直す場所が分からない。拒否すること自体は正しい） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW18](../../_perfs/_completed/PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 関連 | GA27・GA86（捕捉した変数への書き込みの `note` と `help`） |
| 親 | [PW18](../../_perfs/_completed/PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 状態 | done |
| 起票 | 2026-12-23（標準ライブラリの別の不具合を確かめている途中で、実行で見つけた。起票のときに再現プログラムを作り直し、もう一度実行して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（コード・kind・主のメッセージと、受理するプログラムは変えない） |
| 影響 | ラムダの本体で見つかる、`E1014` などの所有権検査のエラーの位置と `note`。`check`・`build`・`run`・`lsp` に共通 |
| 主な影響ファイル | `src/ownership.rs`（`instance_call_site`、`first_call`）, `tests/diagnostics.rs` |
| 再現 | 「現状」を参照 |

## 現状

行番号は HEAD `53d32133` のものです。

- 再現プログラム（`Main.tz`）:

```text
// 自分のバッファを貸し出す反復子
record Lend { buf: [i64], count: i64 }

instance Iterator<Lend, ref i64> {
    fn next self =
        if self.count == 0 then Maybe.None
        else
            self.count = self.count - 1
            Maybe.Some (ref self.buf[0])
}

def main :: unit -> i32 = \() ->
    let first = Seq.next (Seq.of_iter (Lend { buf: [1], count: 3 }))
    0
```

- 実際の結果: 利用者のファイルの位置が 1 つも出ません。

```text
$ tsuzuri check Main.tz
std/Seq.tz:95:47: error[E1014]: access conflicts with a live borrow; use the reference or end its last use before moving, replacing, or borrowing exclusively
  95 |       | Maybe.Some value -> Maybe.Some (current, value)
    |                                         ^
  note: value mutably borrowed here
    --> std/Seq.tz:94:33
  94 |             match Iterator.next (ref mut current) with
    |                                 ^
  help: end the borrow before this access: stop using 'value' first, or move this access after its last use
```

- 期待する結果と根拠: 位置は、利用者の `Seq.of_iter (...)` の式になるはずです。`docs/language/07-diagnostics.md` の「診断」は「std の総称関数の具体化の中で所有権検査が見つけたエラー（lending の反復子に `Iter.last` を使うなど）は、その関数を使う利用者の呼び出しの式の位置に出ます。」と書いています。`first` の行を `let last = Iter.last (Lend { buf: [1], count: 3 })` に変えると、`./Main.tz:13:16` のエラーになり、`note` は「reported inside 'Iter.last', which this call uses as 'Main.Lend -> Maybe<ref i64>'」です。
- 原因: 検査のとき、ラムダの本体は `$lambda.<番号>` という別の関数になっています。`src/ownership.rs` の `instance_call_site`（1157 行）は、エラーのある関数から呼び出し元をさかのぼります。しかし、`first_call`（1196 行）が使う場所と見なすのは、直接の呼び出しとパイプラインだけです。ラムダは、それを作る `E::Closure(番号, …)` の式にしか現れないので、最初の 1 段で見つからず、エラーは元のままになります。
- 同じ原因のほかの形: 利用者の総称関数の中のラムダでも、呼び出しの `note` が付きません。関数の名前に `.$mono.` があるかどうかの判定（1160 行）を、`$lambda.<番号>` は通らないからです。次の関数を、同じ `Lend` の値 `lend` で `stepper (ref lend)` と呼ぶと、`used with these types by this call` の `note` が出ません。同じ本体を、ラムダを返さない総称関数に書くと出ます。

```text
def stepper :: Iterator<'it, 'a> => ref 'it -> ('it -> Maybe<('it * 'a)>) = \_ -> \iterator ->
    let mut current = iterator
    match Iterator.next (ref mut current) with
    | Maybe.Some value -> Maybe.Some (current, value)
    | Maybe.None -> Maybe.None
```

- 見つけ方: 別の不具合の対照として書いたプログラムのエラーを読んで見つけました。モデルの反例ではないので、付録はありません。

## 進め方

次の手順はソースを読んで決めたもので、修正として試してはいません。

1. `instance_call_site` の始めで、関数がラムダ（モジュール名が `$lambda` か `$once`）の間、その番号の `E::Closure` を含む関数にさかのぼります。段数の上限は、今の呼び出しの探索と同じ 16 にします。見つけた名前のある関数を、今の `id` の代わりに使い、`std` の判定、`.$mono.` の判定、呼び出し元の探索、`note` に書く名前と型をすべてその関数で決めます。`$lambda.<番号>` のままにすると、`note` に内部の名前が出ます。
   エラーのときだけ探索するので、検査に通るプログラムの時間は変わりません。
2. `tests/diagnostics.rs` の `ga27_ownership_error_in_std_instantiation_points_at_the_user_call` に、`Seq.of_iter` の形と `stepper` の形を足します。

## 受け入れ条件

- [x] `Main.tz` の `tsuzuri check` が、`./Main.tz` の `Seq.of_iter (Lend { buf: [1], count: 3 })` の位置の `E1014` になる。`note` に `std/Seq.tz` の位置と「reported inside 'Seq.of_iter', which this call uses as '…'」（`…` は具体化した型）が、`help` に「the standard library function cannot be used with these types here」が出て、`$lambda` はどこにも出ない。
- [x] `stepper` の形のエラーは、位置が変わらず、`stepper (ref lend)` を指す `used with these types by this call` の `note` が付く。
- [x] `cargo nextest run --locked --test suite_frontend diagnostics::` が通る。

## 対象外

- 捕捉した変数への書き込みの `E1014` が、`let mut` の宣言を「'mut' なしで宣言」と説明すること（GA86）。
- `Seq.of_iter` が、自分のバッファを貸し出す反復子を受け取れるようにすること。
- 同じ位置の診断が内部の名前を表示する、ほかの形（GD44）。

## 実装と検証（2026-12-26）

- 実装: `src/ownership.rs` の `instance_call_site` の冒頭で、モジュール名が `$lambda` または `$once` の関数を `enclosing_closure_owner` により最大 16 段まで `E::Closure` を含む名前付き関数へさかのぼり、その関数に対して `std` 判定・`.$mono.` 判定・呼び出し元探索・`note` の名前と型生成を行うようにした（16 段を超えてもラムダのままなら変更せず戻る）。エラー発生時のみ実行されるため、通過するプログラムへの実行時・検査時の費用は増えない。
- テスト: `tests/diagnostics.rs` の `ga27_ownership_error_in_std_instantiation_points_at_the_user_call` に `Seq.of_iter`（`std` ラムダ）と `stepper`（利用者総称関数のラムダ）の検証を追加。
- 文書: 既存の `docs/language/07-diagnostics.md` の記述に合致する修正のため、仕様文書および `tsuzuri-docs` の変更は不要。
- 変更ファイル: `src/ownership.rs`, `tests/diagnostics.rs`, `_features/_completed/GC67-std-lambda-ownership-errors-without-call-site.md`
