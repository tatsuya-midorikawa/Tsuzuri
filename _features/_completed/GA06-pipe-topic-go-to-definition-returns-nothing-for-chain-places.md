# GA06: 場所の段の `$` からの定義への移動が、場所が単独の局所でないとき、何も返さない

| 項目 | 内容 |
| --- | --- |
| ID | GA06 |
| 優先度 | P3（エディタの「定義へ移動」だけが失われる。ホバー、参照の検索、名前の変更、型検査の結果は正しい） |
| 規模 | S（`src/semantic.rs` の `index_function` の 1 か所と、検査） |
| 依存 | – |
| 後続 | – |
| 関連 | [A58](A58-pipe-topic-borrows-immutable-place.md)（決定 D4 の、内側の節の長さ 0 の Span）, [GA02](GA02-pipe-topic-place-stage-hover-shows-root-variable.md)（受け入れ条件 3 と進め方 2）, [GA07](../GA07-pipe-topic-copy-inner-nodes-have-empty-diagnostic-spans.md)（同じ長さ 0 の Span に由来する診断の範囲） |
| 状態 | done |
| 起票 | 2026-12-11（バッチトレイン 13 の後の、統合後の `main` の検証レビューで発見。2 つの観点のレビューが独立に報告し、それぞれ反証の検証で再現した。A58・GA02 の変更に起因し、トレインのチケットの範囲外なので、分離して起票） |
| 承認 | 要（`|?>` のペイロードの場所の段の `$` の移動先を、根の変数の宣言にするか、段の左辺にするか。`|>` の連鎖は、GA02 の進め方 2 のとおり根の変数の宣言である）→ 根の変数の宣言に決定（下の「決定」。2026-12-11、自律判断の委任による） |
| 主な影響ファイル | `src/semantic.rs`, `tests/lsp.rs`, `docs/architecture/02-build-cache-and-platform.md` |

## 現状

- 再現（2026-12-11、win32-x64。`main` の `9a4e40dc` と、その直前の `7e2fa907`。言語サーバー `tsuzuri lsp` へ `textDocument/definition` を送る）:

```text
record Bag { label: string, count: i64 }
def pad :: string -> i64 -> i64 = \s k -> s.length + k
def len :: string -> i64 = \s -> s.length
def run :: i64 =
    let bag = Bag { label: "world", count: 3 }
    let m = Maybe.Some (Bag { label: "opt", count: 4 })
    let whole = Maybe.Some (Rc.new (Bag { label: "cd", count: 2 }))
    let nested = Maybe.Some (Maybe.Some "deep")
    let a = bag.label |> pad $ 20
    let b = Maybe.default_value 0 (m |?> pad $.label 13)
    let c = Maybe.default_value 0 (whole |?> $.count)
    let d = Maybe.default_value 0 (nested |?> ($ |?> len))
    a + b + c + d + bag.count
def generic :: (ref 'a -> i64) -> 'a -> i64 = \g x -> x |> g (ref $)
```

| 位置（行:列） | `$` | `7e2fa907` | `9a4e40dc` |
| --- | --- | --- | --- |
| 9:30 | `bag.label \|> pad $ 20` | `bag` の宣言（5:9〜5:12） | null |
| 10:46 | `m \|?> pad $.label 13` | 段の左辺の `m` | null |
| 11:46 | `whole \|?> $.count` | 段の左辺の `whole` | null |
| 14:67 | `x \|> g (ref $)`（総称の読み取りの仮引数） | 仮引数 `x` | null |

- null になる範囲: `$` が指す場所が、単独の局所の節でないとき。フィールドの連鎖（`bag.label`、`outer.inner.label`、`r: ref Bag` の `r.label`、読み取りの仮引数のフィールド、`rc.label`）、自動で参照外しされる総称の読み取りの仮引数、所有の不変の `Maybe<T>` に対する `|?>` の場所の段のすべて。
- 変わっていないもの: 単独の `let` の局所・`own` の仮引数・パターンの束縛の `$`（宣言へ移動）。束縛の段の `$`（左辺へ移動）。左辺の名前からの移動、参照の検索、名前の変更。`$` の上のホバー（段へ流れる値の型。GA02 の意図どおり）。
- 契約: `|>` の連鎖は、GA02 の受け入れ条件 3（定義への移動の結果が変わらない。チェック済み）と、進め方 2（定義への移動は根の変数）に反する。`|?>` の段は、A58 の受け入れ条件（右辺の `$` で定義への移動が機能する。チェック済み）に反する。`rc.label |> pad $ 26` は、`7e2fa907` が拒否するプログラムなので、退行ではないが、同じ受け入れ条件に含まれる。
- 原因の見立て（レビューの読解による）: `rewrite_pipe_topic_tree`（`instantiate_pipe_topic` から呼ばれる）が、`$` の複製の根の `Local` に長さ 0 の Span を与える。`src/semantic.rs` の `index_function` は、長さ 0 の節を索引に入れない。`$` の位置に残る項目（`Field`・`Dereference`・`UnionPayload`）は、移動先（`target`）が `None` になる。
- `tests/lsp.rs` の `a58_pipe_topic_hover_definition_and_rename` は、定義への移動を左辺の `s` と `bag` からだけ要求し、`$` からは要求していない。

## 進め方

1. `tests/lsp.rs` の上の検査に、`$` からの定義への移動（連鎖、入れ子の連鎖、`Rc` 越し、`|?>`、総称の仮引数）を加え、今の結果を記録する。
2. `index_function` で、`$` の複製の最も外側の節の項目に、連鎖の根の `Local` の宣言の Span を移動先として与える（`$` の複製だけに限り、通常の `a.b` の項目は `None` のままにする）。ホバーの内容と優先度は変えない。
3. `|?>` の段の移動先を、承認の決定のとおりにする。

## 受け入れ条件

- [x] 上の表の 4 つの位置で、定義への移動が、決めた移動先を返す。
- [x] `$` の上のホバー、参照の検索、名前の変更の結果が変わらない（`cargo nextest run --locked --test suite_tooling`）。

## 対象外

- 束縛の段の `$`（今のまま、左辺へ移動する）。

## 決定（2026-12-11）

- `|?>` のペイロードの場所の段の `$` も、`|>` の連鎖と同じく、場所の根の変数の宣言へ移動する（`m |?> pad $.label 13` の `$` は `let m` の `m`）。理由: (1) A58 の場所の段では、`$` は複製ではなく場所そのものなので、`|>` と `|?>` で移動先の規則を分ける理由が無い。(2) 単独の局所の `|>` の段（`s |> f $`）は既に宣言へ移動しており、同じ規則になる。(3) 段の左辺は同じ行に見えているが、宣言は離れた位置にあり、移動の価値がある。束縛の段の `$`（左辺へ移動）は変えない（対象外のとおり）。

## 実装と検証（2026-12-11、バッチトレイン 15）

- `src/semantic.rs`: `pipe_topic_root` を足し、`index_function` の項目の移動先（`target`）が無い節で、その節から「同じ Span の暗黙の節（`Dereference`・`Borrow`・`Rc.get`／`Arc.get` の `Call`）」と「その下の長さ 0 の Span の節」だけをたどって着く `Local` の宣言を移動先にする。`$` の複製（A58 D4）の最も外側の節がこれに当たり、書いた連鎖 `a.b` の節は、内側の節が自分の Span を持つので当たらない。ホバーの内容と優先度は変えない。
- [GA07](../GA07-pipe-topic-copy-inner-nodes-have-empty-diagnostic-spans.md) との関係: GA07 は内側の節の一部に `$` の Span を与える予定である。`pipe_topic_root` は、根の `Local` が長さ 0 の Span でも `$` の Span でも同じ移動先を返すので、GA07 の後もこの規則を戻す必要は無い。
- `docs/architecture/02-build-cache-and-platform.md`: 場所の段の `$` のホバーと定義ジャンプの規則の 1 文を足した。
- 検査: `tests/lsp.rs` の `ga06_pipe_topic_definition_from_place_stage_dollar`（表の 4 つの位置と、入れ子の連鎖 `outer.inner.label`、`ref Bag` の仮引数の `r.label`、入れ子の `|?>` の `$` の計 7 位置）。修正の前は `$ 20` で `null` を返して失敗し、修正の後に通過する。`cargo nextest run --locked --test suite_tooling` の既存の `a58_pipe_topic_hover_definition_and_rename`（ホバー・参照・名前の変更・補完）も通過する。
