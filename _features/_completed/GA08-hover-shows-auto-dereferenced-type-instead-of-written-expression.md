# GA08: ホバーが、書いた式の型ではなく、暗黙の参照外しの後の型を表示する箇所が増えた

| 項目 | 内容 |
| --- | --- |
| ID | GA08 |
| 優先度 | P3（エディタのホバーの型の表示だけが違う。型検査、補完、定義への移動、参照の検索は正しい） |
| 規模 | S（`src/semantic.rs` の `index_function` の、同じ Span の節の扱い。数行と検査） |
| 依存 | – |
| 後続 | [GA10](../GA10-omitted-pipe-topic-hover-shadows-left-hand-side.md)（現状 (3) を分離） |
| 関連 | [A58](A58-pipe-topic-borrows-immutable-place.md), [GA02](GA02-pipe-topic-place-stage-hover-shows-root-variable.md)（受け入れ条件 1。同じ Span の暗黙の `Borrow` を索引から外した変更） |
| 状態 | done |
| 起票 | 2026-12-11（バッチトレイン 13 の後の、統合後の `main` の検証レビューで発見。2 つの観点のレビューが報告し、それぞれ反証の検証で再現した。A58・GA02 の変更に起因し、トレインのチケットの範囲外なので、分離して起票） |
| 承認 | 不要（ホバーは、その位置に書いた式の型を表示する） |
| 主な影響ファイル | `src/semantic.rs`, `tests/lsp.rs`, `docs/architecture/04-ownership-and-lowering.md`（索引から外す節の一覧を書いた 1 文） |

## 現状

再現は 2026-12-11、win32-x64。`main` の `9a4e40dc` と、その直前の `7e2fa907` の言語サーバーへ `textDocument/hover` を送った。

### (1) 参照型の式を、検査が再借用する位置

```text
record Bag { label: string, count: i64 }
record Holder {r} { slot: ref {r} Maybe<Bag>, n: i64 }
def run :: i64 =
    let m = Maybe.Some (Bag { label: "opt", count: 4 })
    let h = Holder { slot: ref m, n: 1 }
    let a = h.slot?.label
    let b = h.slot |?> $.count
    let d = (ref m)?.count
    let e = Maybe.default_value 0 ((ref m) |?> $.label.length)
    (match a with | Maybe.Some t -> t.length | Maybe.None -> 0) + Maybe.default_value 0 b + Maybe.default_value 0 d + e + h.n
```

- `h.slot?.label` と `h.slot |?> $.count` の `slot`、`(ref m)?.count` と `(ref m) |?> …` の `ref` のホバー: `7e2fa907` は `ref Maybe<Main.Bag>`、`9a4e40dc` は `Maybe<Main.Bag>` である。フィールドの宣言は `ref Maybe<Bag>` で、書いた式は `ref m` である。
- 参照型のフィールドを、読み取りか `ref` の仮引数へ渡す位置でも同じである（`count_of h.inner` が `ref Main.Bag` から `Main.Bag` になった）。
- 変わっていないもの: 単独の局所（`r?.count`）と、明示の `(ref x)` の実引数。
- 留意点（反証の検証による）: 新しい表示は、同じ式を `.` の前に書いた場合（`h.inner.label`）に、どちらのコンパイラも以前から表示していた型と同じである。また `7e2fa907` の `ref …` は、挿入された再借用の型で、値型のフィールドでは誤っていた（`Maybe<Bag>` のフィールドの `h.opt?.count` が `ref Maybe<Main.Bag>` と表示されていた。これは同じ変更で直っている）。古い表示を保証する契約の文は無い。

### (2) `Rc`・`Arc` 型の `$` に、暗黙の参照外しが続く位置

- `whole: Maybe<Rc<Bag>>` の `whole |?> $.count` の `$`: `7e2fa907` は `Rc<Main.Bag>`、`9a4e40dc` は `Main.Bag` である（退行）。
- `record Shelf { rc: Rc<Bag>, n: i64 }` の `shelf.rc |> pad $.label 1` の `$`: `9a4e40dc` は `Main.Bag` である。段へ流れる値の型は `Rc<Main.Bag>` である（`7e2fa907` は `shelf: Main.Shelf` で、GA02 が直した表示。GA02 の受け入れ条件 1 を満たしていない）。
- `first: Maybe<Rc<Link>>` の `first |?> $.next |?> $.value` の 1 つ目の `$`: `9a4e40dc` は `Main.Link` である（`7e2fa907` はこのプログラムを拒否する）。
- 条件: `$` の型が `Rc<T>` か `Arc<T>` で、その場所が単独の局所でなく（レコードのフィールド、`|?>` のペイロード）、その `$` に暗黙の参照外し（フィールド参照、添字）が続く。同じ `$` を丸ごと渡す位置（`rc_count $`）と、束縛の段は、`Rc<Main.Bag>` を表示する。

### (3) `$` を省略した内側の `|?>` の左辺の `$`（A58 の前から）

- `nested: Maybe<Maybe<string>>` の `nested |?> ($ |?> len)` の 1 つ目の `$`: どちらのコンパイラも `string` を表示する。その `$` の型は `Maybe<string>` である。`nested |?> ($ |?> $.length)` と書くと、`9a4e40dc` は `Maybe<string>` を表示する（レビューの報告による。反証の検証は行っていない）。

### 原因の見立て（レビューの読解による）

- 検査が挿入する `Borrow(Dereference(x))`、`autoderef_read` の `Dereference`、`Rc.get`・`Arc.get` の `Call` は、オペランドと同じ Span を持つ。`index_function` は、同じ Span の `Cast`・`SaturatingIndex` と（A58 から）`Borrow` を索引から外すが、`Dereference` と `Call` は外さない。同じ Span・同じ優先度の項目が並ぶと、`SemanticIndex::at` は先の項目（挿入された節）を返す。局所の項目は優先度が高いので、単独の局所では起きない。
- 一覧へ単純に足す修正はできない: 同じ `expressions` が補完の受け手（`index.receivers`）にも使われ、`Rc<Bag>` の受け手のドット補完は、`Bag` 型の `Dereference` の項目に依っている（A58 の検査が `rc.` の補完を見ている）。

## 進め方

1. `tests/lsp.rs` に、(1)・(2)・(3) の位置のホバーを検査として書き、今の結果を記録する。
2. 暗黙の参照外しの節（`Dereference`、同じ Span の `Borrow` の上の `Rc.get`・`Arc.get` の `Call` と、その組み込みの callee）のホバーの項目が、オペランドの項目より先に選ばれないようにする（項目の優先度を下げるか、ホバーの項目だけを作らない。補完の受け手の情報は残す）。
3. (3) は、構文解析が、省略された `$` に左辺の Span を与えることに由来する。同じ修正で直らなければ、原因を記録して、扱いを決める。
4. `docs/architecture/` の、索引から外す節の一覧の文（`Cast` と `SaturatingIndex` だけを挙げている）を、実装に合わせる。

## 受け入れ条件

- [x] (1) の 4 つの位置のホバーが、書いた式の型（`ref Maybe<Main.Bag>`）を表示する。値型のフィールド（`h.opt?.count`）は `Maybe<Main.Bag>` のままである。
- [x] (2) の 3 つの `$` のホバーが、`Rc<…>` の型を表示する。
- [x] `bag.`・`outer.inner.`・`rc.` のドット補完と、GA02 のホバーの結果が変わらない（`cargo nextest run --locked --test suite_tooling`）。

## 対象外

- `.` の前の受け手のホバー（`h.inner.label` の `inner` が `Main.Bag` と表示される、以前からの動作）。直すかどうかは、手順 2 の方式が決まってから判断する。

## 実装と検証（2026-12-11、バッチトレイン 15）

- `src/semantic.rs`: `implicit_dereference` を足した。オペランドと同じ Span の `Dereference`（`reborrow_operand` の再借用と `autoderef_read` の参照外し）と、callee が同じ Span の `Rc.get`・`Arc.get` の `Call`（`autoderef_read`）を、検査が挿入した暗黙の参照外しとみなす。`index_function` は、それらの項目の優先度を 2 にして（同じ Span に書いた式の項目は 0 か 1）、ホバーがその位置に書いた式を選ぶようにした。項目は `expressions` に残すので、`.` の補完の受け手（`index.receivers`）は変わらない。暗黙の `Call` の組み込みの callee は走査しない（項目を作らない。callee は組み込みなので、移動先・参照・受け手を持たない）。
- `docs/architecture/04-ownership-and-lowering.md`: 索引から外す節の 1 文を、`Cast`・`SaturatingIndex`・`Borrow` と、暗黙の参照外しの扱いに合わせた。
- 現状 (3) は、この修正では直らない（`nested |?> ($ |?> len)` の 1 つ目の `$` は `string` のまま）。原因は、構文解析が省略した `$` に左辺の Span を与えることで、左辺が単独の局所でない `|?>` 一般に及ぶ（`h.slot |?> count_of` の `slot` が `ref Main.Bag`、`p.opt |?> count_of` の `opt` が `ref Main.Bag`）ことを確かめた。暗黙の参照外しとは別の原因なので、[GA10](../GA10-omitted-pipe-topic-hover-shadows-left-hand-side.md) へ分離した。
- 対象外の「`.` の前の受け手のホバー」: 同じ規則の結果として、`w.inner.label` の `inner`（`inner: ref Bag`）のホバーは、修正の前の `Main.Bag` から、書いた式の型の `ref Main.Bag` になった（手で確かめた。承認の「その位置に書いた式の型を表示する」と一致するので、このまま採る）。
- [GA07](../GA07-pipe-topic-copy-inner-nodes-have-empty-diagnostic-spans.md) との関係: GA07 は `$` の複製の内側の節（`Dereference` のオペランドの連鎖、`Rc.get`・`Arc.get` の `Call` と `Borrow`）に `$` の Span を与える予定である。その節のうち `Dereference` と `Rc.get`・`Arc.get` の `Call` は、この規則で既に優先度が下がるので、GA07 はこの規則を戻す必要が無い。GA07 が足すのは、`Local`・`Field`・`UnionPayload` の内側の節をホバーから外す印である。
- 検査: `tests/lsp.rs` の `ga08_hover_shows_written_type_under_implicit_dereference`（(1) の 4 つの位置と値型のフィールド、(2) の 3 つの `$`）。修正の前は `h.slot?.label` の `slot` で失敗し、修正の後に通過する。`cargo nextest run --locked --test suite_tooling` の 550 件（`a58_pipe_topic_hover_definition_and_rename` のホバーと `bag.`・`outer.inner.`・`rc.` の補完、GA06 の検査を含む）が通過する。
