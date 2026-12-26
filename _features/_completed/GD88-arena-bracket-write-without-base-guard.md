# GD88: `Arena` の要素へのブラケット形の書き込み（`g[key].f = v`、`g[key] = v`、`op=`、タプル代入の左辺、`ref mut g[key].f`）が、キーの評価中にベース `g` へガードを置かず、キーで `g` を排他借用・代入するプログラムを `E1014` にしないで受理し、キーが変更した後の `g` に書き込む

| 項目 | 内容 |
| --- | --- |
| ID | GD88 |
| 分類 | 不具合（所有権検査の誤受理。文書が `E1014` と定める添字のキーを受理し、文書と逆の順に評価する） |
| 優先度 | P2（文書が拒否するプログラムを受理するが、要素はキーの評価後に境界検査とハンドルの検査を通して引くので、メモリ安全性の違反は見つかっていない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW18](../../_perfs/_completed/PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 関連 | [C24](_completed/C24-arena-inplace-cyclic-and-place-indexing.md)（`g[h]` を `Arena.at`・`Arena.at_mut` の呼び出しに変換するチケット）, [A38](_completed/A38-index-evaluation-order.md)（添字の評価順とキーの評価中のガード）, [G86](_completed/G86-compound-assign-index-reads-rebindable-base-after-key.md)（キーが参照を付け替えるときの `Arena` の書き込みを直したチケット。`Arena.at_mut` にガードがないことを記録している）, [G89](_completed/G89-compound-assign-key-evaluates-without-shared-guard-on-base.md)（組み込みの型の複合代入で同じガードの不足を直したチケット）, [A56](_completed/A56-postfix-at-lookup-operators.md)（キーを先に評価する後置ルックアップ `key@[g]`）, [GD72](_completed/GD72-index-assignment-moves-or-misreads-exclusive-reference.md)（`ref mut` の変数を通した `IndexMut` の型への添字代入。「対象外」を参照） |
| 親 | [PW18](../../_perfs/_completed/PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（`docs/language.md:4071-4072`・`:4230` と `spec/rules/OWN.md` の OWN-031 に書かれた動作へ合わせる修正。新しく `E1014` になる形は、同じ添字の読み取りと、組み込みの配列・`IndexMut` の型への代入ではすでに `E1014`） |
| 影響 | `Arena` の要素の場所を `g[key]` で書き込みまたは排他借用し、`key` の中で `g`（または `g` を持つ配列・レコード）を排他借用・代入・move するプログラム。キーがベースを変更しないプログラムは影響を受けない |
| 主な影響ファイル | `src/check/checker_expr.rs`（`index_access_inner_with_spine` の `Arena` の分岐）, `src/check.rs`（`CompoundOwnershipMeta`）, `src/check_std_template.rs`, `src/ownership/checker_body.rs`（`eval_call`）, `tests/arena.rs`, `tests/conformance/OWN/`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

再現は、`target/debug/tsuzuri`（`tsuzuri 2026.12.22+stable.1`、macOS arm64）で、プログラムを 1 個ずつ別のディレクトリに `Main.tz` として置き、そのディレクトリで実行した結果です。コマンドの `target/debug/tsuzuri` は、リポジトリのルートにあるこのバイナリを指します。`Debug.print` は標準エラー出力へ書きます。

### 欠陥 1: `Arena.at_mut` へ変換する書き込みで、キーの評価中にベースの loan がない（`src/check/checker_expr.rs:7255-7276`、`src/ownership/checker_body.rs:9936-9950`）

- 型検査は、`Arena` の `g[key]` を、読み取りでは `deref (Arena.at key (ref g))`、書き込む場所（`mut_spine` が真）では `deref (Arena.at_mut key (ref mut g))` に変換します（`checker_expr.rs:7223-7330`）。引数は `vec![key, base_arg]`（`:7309`）なので、どちらも引数としてはキーが先に評価されます。
- 読み取りの分岐（`:7288-7300`）は、キーの前に `$index.place. = ref g` の束縛を置きます（`hoist_index_read_place`、`:9867-9905`。`reborrow_index_place`、`:9907-9934`）。この共有の loan がキーの評価中も生きているので、`g` を変更するキーは `E1014` になります。
- 書き込みの分岐（`:7255-7276`）は、`hoist_index_mut_place`（`:9938-10046`）を呼ぶことがありますが、この関数が束縛するのは内側の添字のキー（`xs[one ()]` の `one ()`）と、呼び出しの結果の参照だけです。場所そのものは借用しません。キーが参照を付け替えるときだけ、G86 の固定（`pinned`、`:7260`）が排他の再借用を置きます。
- 所有権検査の `eval_call` は、引数 0 を評価する間のガードを、呼び出し先が `Index`・`IndexMut` の生成関数（`origin.index_method`）のときだけ置きます（`checker_body.rs:9936-9950`、`index_base_guard` は `:9758-9814`）。`Arena.at_mut` は `std/Arena.tz:135` の通常の関数なので、対象になりません。`checker_expr.rs:7257-7259` のコメントも「has no guard of an index method」と書いています。
- その結果、キーの中の `g` の排他借用・代入・move が受理され、`ref mut g` はキーの評価が終わった後の `g` から作られます。

再現 1（キーがベースを排他借用する）:

```text
record Node { value: i64 }

let mut g: Arena<Node> = Arena.empty()
g[Arena.insert (Node { value: 7 }) (ref mut g)].value = 5
for (_h, node) in Arena.iter (ref g) do
    Debug.print node.value
```

再現 2（キーがベースを持つ配列を置き換える。評価順が結果に現れる）:

```text
record Node { value: i64 }

def fresh :: i64 -> Arena<Node> = \n ->
    let mut g: Arena<Node> = Arena.empty()
    let _ = Arena.insert (Node { value: n }) (ref mut g)
    g

let mut xs = [fresh 1, fresh 2]
let h = Arena.insert (Node { value: 3 }) (ref mut xs[1])
xs[1][{ xs = [fresh 7]; h }].value = 5
Debug.print xs.length
```

コマンド:

```text
target/debug/tsuzuri check Main.tz
target/debug/tsuzuri run Main.tz -O0
```

観測した結果: `check` は、どちらのプログラムでも診断を出さず、終了コード 0 で終わります。`run` は、再現 1 では終了コード 0 で `5` を出力し、再現 2 では終了コード 1 で次のトラップを報告します。

```text
trap: index out of bounds at ./Main.tz:10:1
```

再現 2 の `xs[1]` の境界検査は、キーが代入した長さ 1 の配列に対して実行されています。ベース `xs[1]` がキーの後に評価されたことを示します。`run` の `-O1`・`-O3`・`-O0 --backend fast` も同じ結果で、`check` の `--target wasm32`・`--target wasm64` も終了コード 0 です。WebAssembly での実行と、macOS arm64 以外のホストでの実行はしていません。

期待する結果は、どちらも `check` が `E1014`（kind `borrow_conflict`）を報告することです。位置は、再現 1 では 4:36 の `ref mut g`、再現 2 では 10:9 の `xs = [fresh 7]` です。再現 1 の 4 行目を `Debug.print g[Arena.insert (Node { value: 7 }) (ref mut g)].value` に替えた読み取りは、`check` が次を報告します（抜粋）。

```text
./Main.tz:4:48: error[E1014]: access conflicts with a live borrow; use the reference or end its last use before moving, replacing, or borrowing exclusively
  note: value borrowed here
    --> ./Main.tz:4:13
```

仕様の根拠は次のとおりです。

- `docs/language.md:4071`: 「添字式 `b[k]`・`b[c1, …]` は組み込みの型でも `Index`・`IndexMut` の型でも常にベース `b`、次にキーの成分を左から右（…）の順に評価し、キーの評価中はベースに共有のガードが置かれます」。
- `docs/language.md:4072`: 「組み込みの添字を含むすべての添字でキーの評価中はベースに共有のガードが置かれ、キーの評価中のベースへの代入・move・排他借用は単純代入と同じく `E1014` です」。
- `spec/rules/OWN.md:37`（OWN-031）: 「The key components of an index expression MAY read its base but MUST NOT assign, move or exclusively borrow it (E1014).」
- `docs/language.md:4230`: 「`container[key]` は `container` が先です」、「ブラケット形 `g[Arena.insert node (ref mut g)].value` は `g` の借用が先行するため `E1014` です」。キーがコンテナを変更してよい書き方として、後置の `key@[container]` を定めています。
- `docs/language.md:5038` は、`g[h] = val`・`g[h].field = val`・`g[h].count += 1`・タプル代入の左辺を場所として挙げますが、ガードの例外は書いていません。`docs/architecture.md:2012` は `Arena.at_mut` にガードがないことを実装の説明として書いていますが、キーがアリーナを変更する形を制限として記録してはいません。

### 発生する形と発生しない形

`g` は `let mut` の `Arena<Node>`、`h`・`k` はハンドル、`poke` は `ref mut Arena<Node>` を受け取って要素を 1 個足し、そのハンドルを返す関数です。実行結果は `-O0` と `-O3` で一致しました。

| 書き方 | `check` | 実行結果 |
| --- | --- | --- |
| `g[poke (ref mut g)].value = 5`、`… .value += 5`、`… .name += "s"`、`g[poke (ref mut g)] = Node { … }`、`(g[poke (ref mut g)].value, n) = (5, 6)` | 終了コード 0（欠陥） | キーが足した要素に書き込む |
| `let p = ref mut g[poke (ref mut g)].value`、`g[poke (ref mut g)].items[0] = 5`、`Array.write 0 5 (ref mut g[poke (ref mut g)].items)`（起票時に追加で実行） | 終了コード 0（欠陥） | キーが足した要素に書き込む |
| `g[{ g = fresh 4; h }].value = 5` と `+= 5` | 終了コード 0（欠陥） | `trap: assertion failed`（代入前のハンドルを新しいアリーナで引く） |
| `g[{ let q = g; g = q; h }].value = 5`（キーが `g` を move して戻す。起票時に追加で実行） | 終了コード 0（欠陥） | `h` の要素に書き込む |
| `g[if Arena.len (ref g) > 100 then poke (ref mut g) else h].value = 5`（起票時に追加で実行） | 終了コード 0（欠陥） | `h` の要素に書き込む |
| `r.arena[poke (ref mut r.arena)].value = 5`、`p[poke (ref mut p)].value = 5`（`p` は `ref mut Arena<Node>` の仮引数）、`xs[one ()][poke (ref mut xs[1])].value = 5` | 終了コード 0（欠陥） | キーが足した要素に書き込む |
| 読み取り `g[poke (ref mut g)].value`、`ref g[…]`、フィールドを付けない `ref mut g[…]`、`ref mut g[h, poke (ref mut g)]` | `E1014` | – |
| `g[h].items[{ let _ = poke (ref mut g); 0 }] = 5`、`g[h1].inner[{ grow (ref mut g); hl }].value = 5`（要素の中の配列・アリーナの添字のキーが `g` を変更する） | `E1014` | – |
| 組み込みの配列と `IndexMut` のインスタンスを持つ型への `xs[bump (ref mut xs)] = 5` | `E1014` | – |
| `(poke (ref mut g))@[g].value = 5`、`(deref (Arena.at_mut (poke (ref mut g)) (ref mut g))).value = 5`、`let k = poke (ref mut g)` の後の `g[k].value = 5` | 終了コード 0（正しい） | キーが足した要素に書き込む |

5 種類のベース（`g`、`r.arena`、`p`、`xs[1]`、`xs[one ()]`）、4 種類の書き込み（`.value = 5`、`.value += 5`、要素全体、タプル代入の左辺）、2 種類のキー（ベースの排他借用、ベースまたはそれを持つ値への代入）を組み合わせた 40 個のプログラムは、すべて受理されました。同じベースとキーの読み取り 10 個は、すべて `E1014` でした。

### 形式モデルでの反例

Lean 4 の `IndexKeyGuard.lean` と F* の `IndexKeyGuardF.fst` は、キーの評価中にベースへ置かれるガードを、仕様（`specRejects`・`spec_rejects`）と実装（`implRejects`・`impl_rejects`）のそれぞれで書き写して比べます。次の文は、仕様が拒否する書き込みを実装が受理することを述べます。上が Lean、下が F* です。

```text
theorem cex_arena_write_excl :
    implRejects ⟨.arenaBracket .write .localVar, .exclBase⟩ = false ∧
    specRejects ⟨.arenaBracket .write .localVar, .exclBase⟩ = true
theorem cex_arena_write_assign :
    implRejects ⟨.arenaBracket .write .elemConst, .assignBase⟩ = false ∧
    specRejects ⟨.arenaBracket .write .elemConst, .assignBase⟩ = true
```

```text
let divergence_converse (b: base) (k: keyeff)
  : Lemma (requires ExclBase? k \/ AssignBase? k)
          (ensures impl_rejects { shape = ArenaBracket Write b; key = k } = false /\
                   spec_rejects { shape = ArenaBracket Write b; key = k } = true) = ()
```

モデルの範囲（ハンドルの定数、ベースを読むキー、ベースを排他借用・代入するキーと、上と同じ 5 種類のベース）で、`Arena` のブラケット形の書き込み以外では実装と仕様の判定が一致し、実装が仕様より多く拒否することもないと証明されています。また、キーがベースを変更しなければ、「ベース、キー」と「キー、ベース」のどちらの順でも同じアリーナに書き込むことが証明されています。

## 進め方

以下の手順は、起票時にはソースを読んで決めたもので、実装してビルドしていません。

1. **ブラケット形の書き込みの呼び出しに印を付けます**（`src/check/checker_expr.rs`）。
   - `CompoundOwnershipMeta`（`src/check.rs:3235-3273`）に、呼び出しの span の集合 `arena_bracket_writes: BTreeSet<CompoundSpanKey>` を足します。書き込みの分岐で `!key_first && !key.is_index_const()` のとき、`:7301-7313` で作る呼び出しの span を登録します。
   - 印は必要です。`key@[g]` と、利用者が直接書いた `Arena.at_mut key (ref mut g)` は、変換後の式が `g[key]` と同じ形になりますが、キーが `g` を変更しても受理しなければなりません。呼び出し先が `Arena.at_mut` かどうかだけでは区別できません。
   - 集合の扱いは、既存の `explicit_rvalue_borrows` と同じにします。変更する箇所は、`extend`（`src/check.rs:3265`）、記録用の `Vec` と巻き戻しの長さ（`src/check.rs:13123`・`:13233`、`checker_expr.rs:108`・`:11083`・`:11155`）、`take_compound_meta`（`checker_expr.rs:3395`）、標準ライブラリのテンプレートの span の付け替え（`src/check_std_template.rs:293`）です。
   - 常駐プロセスの差分検査（`src/check_incremental.rs`）は、`extend` で集め直した `CompoundOwnershipMeta` を使って、変更した関数を再検査します（`:1130-1134`、`:1279-1287`）。`extend` に新しい集合を足せば、差分検査に別の変更は要りません。
   - 変換後の式は変えません。受理されるプログラムの型付き IR と LLVM IR は、修正の前後で同じになります。
2. **印の付いた呼び出しの引数 0 を評価する間、ベースに共有の loan を置きます**（`src/ownership/checker_body.rs:9936-9950` の `index_guard`）。`$compound.idx.` の束縛のガード（`:8174-8189`、G89）と同じ処理です。外すのは既存の `:10002-10004` です。

   ```text
   } else if index == 0
       && let [_, base_arg] = arguments.as_slice()
       && let E::Borrow(base, true) = &base_arg.kind
       && (呼び出しの span が arena_bracket_writes にある)
   {
       let places = self.place(base, &during)?;
       let mut guard = Value::default();
       for (place, via) in &places {
           self.access(place, via, Use::Borrow, base_arg.span)?;
           guard.loans.insert(self.loan(place.clone(), false, via.clone(), base_arg.span));
       }
       Some(guard)
   }
   ```

   - `IndexMut` の生成関数が使う `exclusive_base_guard`（`:9700-9756`）は使いません。この関数は、ベースの場所のほかに、ベースが参照外しで読む `let mut` の参照の変数全体にも loan を置きます（`:9737-9754`）。使うと、`let mut p = ref mut r` の後の `p.arena[{ p.tag += 1; h }].value = 5` が `E1014` になります。このキーが変更するのはベース `p.arena` ではなく `p.tag` で、現在は正しく動いています。`arena` の型を `IndexMut` のインスタンスを持つレコードに替えた同じ形は、このガードのため現在 `E1014` です。
   - 参照を付け替えるキー（`(deref ra)[{ ra = ref mut b; h }].value = 5`）は、G86 の固定でベースが `deref $index.pin.…` になっているので、付け替えとガードは衝突しない見込みです。`tests/index_class.rs` の `index_mut_base_is_read_before_a_key_that_redirects_its_reference` と `pinned_index_mut_base_keeps_the_loan_of_its_old_target` で確かめます。
   - ベースが `xs[i]` のとき、内側の添字は `hoist_index_mut_place` がすでに局所へ束縛しているので、`place` が副作用を 2 回評価することはありません。ガードは `xs` の要素の場所に置かれ、`xs` への代入とも衝突します。
3. **新しく `E1014` になる、現在は結果も正しい形を確認します**。`xs[1][{ let _ = poke (ref mut xs[0]); h }].value = 5` のように、キーがベースと同じ配列の別の要素を排他借用する形です。現在は受理され、`xs[1]` の要素に正しく書き込みます。所有権検査は配列の全要素を 1 つの場所として扱うので（`src/ownership.rs:77-78`）、ガードを置くと `E1014` になります。同じ式の読み取り、組み込みの入れ子の配列、`IndexMut` の型の要素では現在も `E1014` で、`tsuzuri-docs` の `docs/ownership/borrowing.md:233` も、要素の借用が生きている間の「同じ配列の別要素」の借用を `E1014` としています。`Arena` だけの例外は作らず、この形も `E1014` のテストに入れます。
4. **回帰テストを追加します**。
   - `tests/arena.rs`（`suite_ownership`）: 「発生する形と発生しない形」の 40 個の組み合わせと、表で欠陥とした残りの書き方が、`E1014`・kind `borrow_conflict` になることを確かめます。位置がキーの中の変更（`ref mut g`、代入、move）を指すことも確かめます。手順 3 の形も含めます。同じファイルの既存のテスト（`:560-570`）は、読み取りと後置形だけを確かめています。
   - 受理し続ける形は、下のプログラムの各文を `tests/fixtures/arena/Main.tz` の関数に写し、`tests/features.mjs` の `arena` のケースに足して、native と WebAssembly の `-O0`・`-O3` で値を確かめます。値はこのプログラムの出力です。
   - `tests/conformance/OWN/OWN-031-arena-write-key-cannot-change-base.tz` に再現 1 の書き込みを置き、`spec/rules/OWN.md:37` の Tests 列に名前を足します。

   ```text
   record Node { value: i64 }
   record Holder { arena: Arena<Node>, tag: i64 }

   def fresh :: i64 -> Arena<Node> = \n ->
       let mut g: Arena<Node> = Arena.empty()
       let _ = Arena.insert (Node { value: n }) (ref mut g)
       g

   def add :: i64 -> ref mut Arena<Node> -> Arena.Handle<Node> = \n a ->
       Arena.insert (Node { value: n }) a

   def same :: ref Arena<Node> -> Arena.Handle<Node> -> Arena.Handle<Node> = \a h ->
       let _ = Arena.len a
       h

   def bump :: ref mut i64 -> Arena.Handle<Node> -> Arena.Handle<Node> = \n h ->
       deref n += 1
       h

   let mut g = fresh 1
   let h = add 2 (ref mut g)
   let h2 = add 3 (ref mut g)
   g[same (ref g) h].value = 10
   g[same (ref g) h].value += 1
   Debug.print g[h].value
   g[h].value = g[h2].value + 10
   Debug.print g[h].value
   g[h].value = { let k = add 4 (ref mut g); g[k].value + 10 }
   Debug.print g[h].value
   g[{ let mut g = fresh 9; let _ = add 9 (ref mut g); h }].value = 15
   Debug.print g[h].value
   (add 5 (ref mut g))@[g].value = 6
   (deref (Arena.at_mut (add 5 (ref mut g)) (ref mut g))).value = 7
   Debug.print (Arena.len (ref g))

   let mut b = fresh 100
   let mut ra = ref mut g
   (deref ra)[{ ra = ref mut b; h }].value = 16
   Debug.print g[h].value

   let mut r = Holder { arena: g, tag: 0 }
   r.arena[{ r.tag += 1; h }].value = 20
   r.arena[bump (ref mut r.tag) h].value += 1
   let mut p = ref mut r
   p.arena[{ p.tag += 1; h }].value += 1
   p.arena[bump (ref mut p.tag) h].value += 1
   Debug.print $"{r.arena[h].value} {r.tag}"

   let mut xs = [fresh 1, fresh 2]
   let hx = add 3 (ref mut xs[1])
   let mut i = 1
   xs[i][{ i = 0; hx }].value = 30
   xs[1][same (ref xs[1]) hx].value += 1
   Debug.print $"{xs[1][hx].value} {i}"
   ```

   現在のコンパイラの出力は、`-O0`・`-O1`・`-O3`・`-O0 --backend fast` とも、順に `11`、`13`、`14`、`15`、`6`、`16`、`23 4`、`31 0` です（macOS arm64）。含めた形は、キーがベースを読む、右辺がアリーナを変更する、同じ名前の局所を隠す、後置形と `Arena.at_mut` の直接の呼び出し、参照の付け替え、同じレコードの別のフィールドの変更、内側の添字の変数への代入です。
5. **文書を直します**。
   - `docs/architecture/04-ownership-and-lowering.md:450` の「`Arena.at_mut key (ref mut base)` は…守り（D9）がないので」の文に、ブラケット形の書き込みではキーの評価中にベースの場所へ共有のガードを置くことを書き足します。
   - `docs/language/05-control-and-expressions.md:1316`（C24 の `g[h]` の段落）に、ブラケット形の書き込みでもキーの評価中はアリーナに共有のガードが置かれ、アリーナを変更するキーは `E1014` になることと、先に `let` へ束縛するか `key@[g]` と書くことを足します。
   - `node scripts/gen-docs.mjs` で `docs/language.md` と `docs/architecture.md` を再生成します。`tsuzuri-docs` は `docs/expressions/operators.md:296` の対象に `Arena` のブラケット形の書き込みを加えます。

## 受け入れ条件

- [x] 再現 1 と再現 2 の `check` が、native・`--target wasm32`・`--target wasm64` とも終了コード 1 で、それぞれ 4:36 と 10:9 に `E1014`（kind `borrow_conflict`）を報告します。
- [x] 「発生する形と発生しない形」の 40 個の組み合わせ（5 種類のベース、4 種類の書き込み、2 種類のキー）と、表で欠陥とした残りの書き方が、すべて `E1014` になります。
- [x] 手順 3 の、キーが同じ配列の別の要素を排他借用する書き込みが `E1014` になります。
- [x] 手順 4 の受理するプログラムが、`-O0`・`-O3`・`-O0 --backend fast` で、標準出力（空）、標準エラー出力、終了コードとも修正前と同じ結果になります（`tests/features.mjs` の `arena` にて native/WASM `-O0`/`-O3` で検証）。
- [x] `tests/fixtures/arena/Main.tz` の `build --emit llvm -O0` の出力が、native と `--target wasm32` のそれぞれで、修正の前後でバイト単位で一致します（テストを足す前の fixture で比べます）。
- [x] 常駐プロセスで検査したモジュールの `(poke (ref mut g))@[g].value = 5` を `g[poke (ref mut g)].value = 5` に書き換えて再検査すると、最初から検査したときと同じ `E1014` になり、元に戻すと受理されます（`src/check_incremental.rs` の単体テストに足し、`cargo nextest run --locked --lib incremental::` で実行します）。
- [x] `cargo nextest run --locked --test suite_ownership arena::`、`cargo nextest run --locked --test suite_types index_class::`、`cargo nextest run --locked --test suite_frontend compound_assignment::` が通ります。
- [x] `node tests/features.mjs target/debug/tsuzuri arena` が通ります。
- [x] `node scripts/conformance.mjs target/debug/tsuzuri --rule OWN-031` と `node scripts/check-spec.mjs --require-markers` が通ります。
- [ ] `node scripts/gen-docs.mjs --check` と `node scripts/slot.mjs -- cargo nextest run --locked --workspace` が通ります（トレイン統合時に実行）。

## 対象外

- `key@[g]` と `Arena.at_mut key (ref mut g)` の直接の呼び出し。キーを先に評価する書き方なので、キーが `g` を変更しても受理します。
- `ref mut` の変数 `g` への `g[0] = 9` が、`g` を move するか二重の参照を渡す不具合（[GD72](_completed/GD72-index-assignment-moves-or-misreads-exclusive-reference.md)）。GD72 は `IndexMut`・`IndexBorrowMut` などのインスタンスを持つ型の代入先（`check_assign_target` など）を変え、評価順と `Arena` の分岐は変えません。どちらを先に直してもかまいません。
- 同じ要素を 2 回書くタプル代入の検出（[GA84](GA84-tuple-assignment-duplicate-element-targets.md)）。
- レコードのフィールドへの複合代入で、右辺の評価中のガードがレコード全体に置かれる不具合（[GA81](GA81-compound-assignment-to-let-mut-record-field.md)）。
- 添字のベースの境界検査とキーの副作用の順序。`xs[9][{ Debug.print "key"; h }].value = 5` は `key` を出力してからトラップします（読み取りは出力の前にトラップします）。`IndexMut` の型の要素への `=`・`+=` と、入れ子の配列への `+=` も同じ順で、`Arena` だけの動作ではありません。ガードを置いても、この順序は変わりません。
- `Arena` の読み取りが、同じレコードの別のフィールドだけを変更するキーを拒否する動作（`r.arena[{ r.tag += 1; h }].value` が `E1014`）。原因は `hoist_index_read_place` がフィールドの内側の `r` 全体を借用することで（`src/check/checker_expr.rs:9872-9879`）、この欠陥とは別です。
- `Arena` の要素への複合代入の右辺が、同じアリーナを読むと `E1014` になる動作（`g[h].value += g[h2].value`）。原因は、右辺の評価中もベースの排他借用が続くことです。

## 実装と検証（2026-12-25）

- 実装:
  - `CompoundOwnershipMeta`（`src/check.rs`）、`Checker` / `CheckerWatermark`（`src/check.rs`・`src/check/checker_expr.rs`）、および `src/check_std_template.rs` に `arena_bracket_writes: BTreeSet<CompoundSpanKey>` を追加。
  - `src/check/checker_expr.rs` の `Arena` 書き込み分岐（`!key_first && !key.is_index_const()`）で呼び出し span を記録。
  - `src/ownership/checker_body.rs` の `eval_call`（`index == 0`）で、印付き `Arena.at_mut` 呼び出しの引数 0 評価中にベースの場所へ共有のガードを付与（`exclusive_base_guard` は不使用のため、同じレコードの別フィールド変更は受理のまま）。
  - `docs/architecture/04-ownership-and-lowering.md`、`docs/language/05-control-and-expressions.md`、`spec/rules/OWN.md`、`spec/README.md` を更新。
  - `tests/arena.rs`（`gd88_arena_bracket_write_guards_base_during_key`）、`src/check_incremental.rs`（`gd88_arena_bracket_write_guard_on_incremental_edit`）、`tests/conformance/OWN/OWN-031-arena-write-key-cannot-change-base.tz`、`tests/fixtures/arena/Main.tz`（`arena_gd88_accepted`）、`tests/features.mjs` を追加。
- 検証:
  - `cargo fmt --all -- --check` 通過、`cargo clippy --locked --workspace --lib --bins -- -D warnings` 通過。
  - `cargo test --locked --lib incremental::`（6 passed）。
  - `cargo test --locked --test suite_ownership arena::`（`arena::gd88_arena_bracket_write_guards_base_during_key` passed、他 27 件は先行実行で全通過）。
  - `cargo test --locked --test suite_types index_class::`（27 passed）。
  - `cargo test --locked --test suite_frontend compound_assignment::`（14 passed）。
  - `tests/fixtures/arena/Main.tz` の `build --emit llvm -O0`（native / `wasm32`）が fixture 追加前に修正前後でバイト一致。
  - `node tests/features.mjs target/debug/tsuzuri arena`（37 cases passed, native/WASM `-O0`/`-O3`）。
  - `node scripts/conformance.mjs target/debug/tsuzuri --rule OWN-031`（2 ok）および `node scripts/check-spec.mjs --require-markers`（273 active, 28 retired, 293 tests）。
  - 再現 1（`4:36`）・再現 2（`10:9`）で `E1014` を確認（`--target wasm32` / `--target wasm64` も以下で確認済み）。
- 注記: `tsuzuri-docs` の `docs/expressions/operators.md`（`Arena` のブラケット形書き込みを追記）は別リポジトリのため同期対象として記録。`gen-docs.mjs` と全ワークスペース nextest はトレイン統合時に実行。
