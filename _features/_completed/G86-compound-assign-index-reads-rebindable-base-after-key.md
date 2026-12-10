# G86: 添字の複合代入 `t[k] op= e` が、付け替えできる参照越しのコンテナを、キーの後に読む

| 項目 | 内容 |
| --- | --- |
| ID | G86 |
| 優先度 | P2（文書の評価順序「ベース、次にキー」に反して、キーの式が参照を付け替えると、付け替えた先のコンテナを更新する。単純代入 `t[k] = e` は同じ式で付け替える前のコンテナに書くので、`=` と `op=` で書き込み先が食い違う。メモリー安全性は破れない） |
| 規模 | S（複合代入のベースの巻き上げの判定を、付け替えできる参照の `deref` で「単純」としない形にする） |
| 依存 | – |
| 後続 | [G88](../G88-exclusive-reborrow-through-record-field-not-tracked.md), [G89](../G89-compound-assign-key-evaluates-without-shared-guard-on-base.md), [G90](../G90-compound-assign-rhs-or-later-key-changes-earlier-index.md), [G91](../G91-compound-assign-through-record-held-reference-moves-the-reference.md)（実装とレビューで見つけた既存の動作と、残した形） |
| 関連 | [A56](A56-postfix-at-lookup-operators.md)（独立レビューで発見。A56 は `key@[container]` の同じ形を `E1005` で拒否する） |
| 状態 | done |
| 起票 | 2026-12-10（バッチトレイン 12 の A56 の独立レビューで発見。角括弧の経路は A56 が変えていない既存の動作なので、分離して起票） |
| 承認 | 不要（文書が定めている評価順序に実装を合わせる） |
| 主な影響ファイル | `src/check/checker_expr.rs`, `tests/index_class.rs`, `tests/compound_assignment.rs` |

## 現状

- `docs/language.md` の複合代入の規則: 「対象の場所 `p` の部分式を 1 回だけ評価し（添字の中はベース、次にキーの成分を左から右）」。
- 再現（darwin-arm64、`-O0`・`-O3` とも同じ結果。2026-12-09 に `main` からビルドした binary と、バッチトレイン 12 の統合ブランチの binary の両方）:

```tsuzuri
def main :: unit -> i32 = \() ->
    let mut xs = [1, 2, 3]
    let mut ys = [4, 5, 6]
    let mut r = ref mut xs
    (deref r)[{ r = ref mut ys; 0 }] += 50
    do! IO.writeln ($"{xs[0]} {ys[0]}")
    0
```

- 出力は `1 54`（キーの後に `deref r` を読み、`ys` を更新する）。規則どおりなら、ベース `deref r`（`xs`）を先に定めるので `51 4` になる。
- 同じ式の単純代入 `(deref r)[{ r = ref mut ys; 0 }] = 50` の出力は `50 4`（`xs` に書く）で、こちらは「右辺、ベース、キー」の順のとおりである。
- 原因の見立て（確かめていない）: 複合代入は、単純でないベースを局所に巻き上げてからキーを評価する。`let mut` の参照の `deref` は「単純」と判定されて巻き上げられず、キーの後で読まれる。A56 の独立レビューが、`key@[container]` の書き込みで同じ判定（`is_mut_target_simple_or_d9`）による逆順の評価を見つけ、A56 では不変の連鎖だけを単純とする判定（`is_simple_index_place`）に替えた。
- 所有権検査は、この形を受理する（キーが `r` を付け替えることと、`deref r` への書き込みは、順に行えば両立する）。どちらの順でも、書き込む先は生きている配列で、境界検査も行われる。

## 進め方

1. 上の再現を `tests/index_class.rs` か `tests/compound_assignment.rs` に、`-O0`・`-O3` の実行のテストとして書き、失敗を記録する。フィールドを挟む形（`(deref r).items[...] op= e`、`rh.items[...] op= e`）と、要素のフィールドへの複合代入（`(deref r)[...].a op= e`）も足す。
2. 複合代入のベースの巻き上げの判定を、キーが付け替えうる参照の `deref` を単純としない形にする。キーに作用が無い場合（定数、不変の局所だけを読む式）の生成 IR は変えない。
3. 文書の規則は変えない（実装を合わせる）。

## 受け入れ条件

- [x] 手順 1 のテストが、修正の前に失敗し、修正の後に通過する（native と WebAssembly、`-O0`・`-O3`）。
- [x] キーに作用が無い複合代入の生成 IR が、修正の前後で一致する。

## 対象外

- `key@[container] op= e`（A56 で、キー、コンテナ、右辺の順として定義済み）。
- 一時配列への `(arr "c")?[say "k" 1]` が `E1013` になること（A55 の `?[` の借用の扱い。別に判断する）。

## 決定事項（実装時、2026-12-10）

- **原因の確定**: 原因は 2 つの補助関数にある。(a) 組み込みの型の複合代入（`hoist_compound_place`）は、作用を持つキーを `$compound.idx.` の生成束縛へ先に下げ、ベースの `deref r`（`r` が局所）を場所に残す。(b) 組み込みでない要素への書き込み（`hoist_index_mut_place`。`AddAssign` の要素、組み込みコンテナの要素である `IndexMut`・`Arena`・Tensor）は、キーを `$index.key.`・`$compound.key.` の生成束縛か呼び出しの引数として先に評価し、局所の参照の連鎖の `deref` を場所に残す。どちらも、残した場所がキーの後に読まれる。
- **D1 判定の条件**: 「キーが作用を持つか」ではなく、「キーが、場所の `deref` が読む参照の保持場所（`r`、`cell.items`）またはそれを含む場所（`cell`）へ代入するか、それを排他借用するか」（`key_redirects_place`）で判定する。理由: 固定は排他的な再借用なので（D2）、作用の有無で判定すると、参照を変更せずに参照経由でコンテナを読むだけの、作用を持つキー（`(deref r)[f r.length] += 1`）が新しく `E1014` になる。この条件なら、型付き IR と LLVM IR が変わるのは、修正前に逆順で評価されていたプログラムだけである。
- **D2 固定の方法**: 参照の再借用（`ref mut (deref r)` と同じ木。排他スライスは全体の排他スライス）を `$index.pin.` の生成束縛としてキーの前に置く（`pin_reference`。レビュー後の修正で、値の巻き上げと共用だった `$compound.ref.`・`$index.ref.` から専用の名前に替えた）。参照の move（`$compound.ref. = r`）は採らない: キーが実行時に参照を変更しない経路で、`r` が move 済みのまま残る。
- **D3 範囲**: チケットの題は複合代入だが、(b) の補助関数は単純代入（要素が `IndexMut` の `(deref r)[{ r = ref mut gs; 1 }][n] = 9`、`(deref r)[n][{ r = ref mut fs; 3 }] = 8`）、組み込みコンテナの要素である `Arena` の要素への書き込み、Tensor のウィンドウの `ref mut` と共用で、同じ欠陥により逆順だった（修正前は `gs` 側へ書き込み、`Arena` は別の arena のハンドルでトラップ）。同じ補助関数の同じ原因なので、この修正に含めた。参照が直接指す `Arena`（`(deref ra)[key]`・`rg.nodes[key]`）は、土台が単純なので最初の修正では巻き上げを通らず逆順のままだった。レビュー後の修正（D6）で含めた。
- **D4 残る制限（文書に記載）**: 固定は排他的な再借用で、書き込みまで有効である。そのため、参照を変更するキーを持つ式では、(1) キーが参照を変更する**前に**同じ参照経由でコンテナを読む（`(deref r)[{ let n = r.length; r = ref mut ys; n - 1 }] += 1`。修正前は受理して逆順で評価していた。組み込みの単純代入 `=` は共有のガードなので受理する）、(2) 参照を変更した後のキーの残りと右辺が、変更前のコンテナを所有者の名前で読む・書く・置換する・move する、(3) キーが参照またはそれを保持するレコードを move する（参照を新しい値へ移すレコード更新 `cell = { cell with tag = 1 }` を含む）、(4) キーが変更前の参照先の排他的な再借用を代入する（`s = ref mut s[1..]`）、(5) 参照が同じ所有者の複数の場所を指しうる、がすべて `E1014` になる。(2)〜(5) は単純代入でも `E1014` で、`=` と `op=` が一致する。変更の後のその参照経由の読み取りは受理する。(1) を単純代入と同じ扱いにするには、所有権検査に「キーの間は共有、書き込みで排他」の予約付きの借用が要るので、このチケットでは行わない。
- **D5 変更しない動作**: `Index`・`IndexMut` の型のコンテナを `let mut` の参照から直接添字する書き込み（`(deref r)[{ r = ref mut other; 0 }] += 1`）は、A38 の D9 の守りにより従来どおり `E1014`（評価順が逆になることはない）。この守りは `Index`・`IndexMut` の生成関数の呼び出しにだけあり、通常の関数 `Arena.at_mut` には無い（D6）。
- **仕様との関係**: 評価順序の規則は変えていない。D4 の `E1014` と、`=`・`op=` の更新対象が一致することを、`docs/language/05-control-and-expressions.md` の複合代入の規則の直後に追記した。

## 実装と検証（2026-12-10）

- **実装**（`src/check/checker_expr.rs`）: `key_redirects_place`（キーの中の `Assign`・排他の `Borrow` の対象が、場所の `deref` が読む参照の保持場所か、その接頭辞か）、`pin_reference`（再借用の生成束縛）、`is_exclusive_local_ref_chain` を追加。`hoist_compound_place`・`hoist_index_mut_place` に `pinned` 引数を足し、添字の段で `pinned || key_redirects_place(キー, ベース)` を内側へ渡し、`deref` の段で `pinned` かつ排他参照の局所の連鎖のときだけ `pin_reference` を使う。`hoist_index_mut_place` の呼び出し元 6 か所は、ベースの後に評価する最上位のキーについて同じ判定を渡す（`key@[container]` はキーが先なので `false`）。
- **テスト**:
  - `tests/compound_assignment.rs`: `index_target_is_read_before_a_key_that_redirects_its_reference`（`-O0`・`-O3` の実行。`(deref r)[…]`、`(deref r).items[…]`、`rh.items[…]`、`(deref r)[…].a`、入れ子の添字、排他スライス、レコードが持つ参照、`AddAssign` の要素）、`only_a_redirecting_key_pins_the_reference_of_an_index_target`（参照を変更しないキーでは固定の束縛が 0 個、変更するキーでは 2 個。変更の後の読み取りは受理、前の読み取りは `E1014`）。
  - `tests/index_class.rs`: `index_mut_base_is_read_before_a_key_that_redirects_its_reference`（`-O0`・`-O3` の実行。組み込みコンテナの要素である `IndexMut` の複合代入と単純代入、`Arena`、Tensor のウィンドウ・要素・`ref mut` ウィンドウ）。
  - `tests/features.mjs` の `compound_assignment`（fixture `tests/fixtures/compound_assignment/Main.tz` の `redirected_index_base`）: native と WebAssembly、`-O0`・`-O3`。
  - 期待値は、規則「ベース、次にキー」から手計算した（コンパイラの出力を写していない）。
- **修正前の失敗**: `src/check/checker_expr.rs` の変更だけを退避して、上の Rust のテスト 3 件を実行: 3 件とも失敗（出力 `1 54 12 …`、固定の束縛 0 個）。修正前の binary での `node tests/features.mjs <修正前> compound_assignment` は native `-O0` の `tz_redirected_index_base() == 5104720551055104` で失敗。WebAssembly（wasm32、`-O0`・`-O3`）は、同じ fixture を修正前の binary でビルドして Node.js で実行し、`154027501550154`（逆順）を確認。
- **修正後**:
  - `cargo fmt --all -- --check`: 差分なし。`cargo clippy --workspace --lib --bins -- -D warnings`: 警告なし。
  - `cargo nextest run --locked --test suite_frontend --test suite_types`: 1140 tests run: 1140 passed, 0 skipped（うち新しいテスト 3 件。1 回目の全体実行は、新しいテスト 1 件が関数名の検索の誤りで失敗し、テストを直して再実行した）。
  - `node tests/features.mjs target/debug/tsuzuri compound_assignment`: `native/WASM at O0/O3 passed`（27 cases）。wasm32 の `redirected_index_base` は `-O0`・`-O3` とも `5104720551055104`。
- **IR の一致**（受け入れ条件 2）: 修正前後の binary で `--emit llvm -O0` の出力を、native と wasm32 について比較し、全て byte 単位で一致: fixture の `compound_assignment`・`compound_assignment_2028`・`index_order`・`in_place_writes`・`arena`・`mutable_slices`・`tensor_operators`・`multi_index`（16 ファイル）と、`let mut` の参照越しで定数・局所・算術・呼び出し・ブロックのキーを使い、参照を変更しないプログラム（2 ファイル）。
- **チケットから外れた判断**: D1（判定を作用の有無でなく参照の変更にした）、D3（単純代入・`Arena`・Tensor のウィンドウも同じ補助関数なので含めた）、D4（`E1014` になる形を文書に追記した。「文書の規則は変えない」の範囲内で、規則そのものは不変）。WebAssembly の回帰テストのため、影響ファイルの一覧に無い `tests/features.mjs` と fixture に 1 ケースを足した。
- **更新した文書**: `docs/language/05-control-and-expressions.md`（複合代入の規則の直後に 1 段落）、`docs/architecture/04-ownership-and-lowering.md`（添字の評価順の段落に、固定の不変条件）。`docs/language.md`・`docs/architecture.md` の再生成は、バッチトレインの統合時に行う。`Tsuzuri-Reference` は `docs/expressions/operators.md` の「式の評価順序と基底変更の禁止」に同じ内容の追記が要る。
- **変更したファイル**: `src/check/checker_expr.rs`、`tests/compound_assignment.rs`、`tests/index_class.rs`、`tests/features.mjs`、`tests/fixtures/compound_assignment/Main.tz`、`docs/language/05-control-and-expressions.md`、`docs/architecture/04-ownership-and-lowering.md`、このチケット。
- **見つけたが直していない既存の不具合**（別のチケットで扱う。どれも修正の前後で同じ動作）:
  - 組み込みの型の複合代入は、キーの評価中にベースへ共有のガードを置かない（`zs[grow (ref mut zs)] += 50`、`xs[{ xs = [9, 9, 9]; 0 }] += 50` を受理する。単純代入は `E1014`）。
  - 右辺が添字の局所や参照を変更すると、読み取りと書き込みで別の要素を使う（`xs[i] += { i = 2; 50 }` は `xs[0]` を読み `xs[2]` へ書く。`(deref r)[0] += { r = ref mut ys; 50 }` は `xs[0]` を読み `ys[0]` へ書く）。
  - 後のキーが、前の添字の局所を変更すると、前の添字が後で読まれる（`grid[j][{ j = 1; 0 }] += 70` は `grid[1][0]` を更新する）。
  - レコードが持つ排他参照越しの複合代入が、参照をレコードから move する（`(deref h.items)[h.tag] += 50` の後、`h.items` の使用が `E1012`）。
  - 所有権検査が、レコードのフィールドの排他参照の再借用（`let q = ref mut (deref cell.items)`）が生きている間の、レコード全体の排他借用（`poke (ref mut cell)`）を受理する（局所の参照 `r` の同じ形は `E1014`）。

## レビュー後の修正（2026-12-10、fixup）

独立レビューが、修正の前後の binary でプログラムを実行して見つけた点への対応。メモリー安全性を破る受理は見つかっていない。

- **D6 参照が直接指す `Arena`（レビュー A1、修正）**: `(deref ra)[{ ra = ref mut b; ha }].value += 50`（`= 50`、`rg.nodes[…]` も）が、最初の修正の後もキーを先に評価していた（`ha` を `b` で引いてトラップ。キーが `hb` なら `b` を黙って更新）。原因: `Arena.at_mut key (ref mut base)` はキーを先に取る通常の関数で、D9 の守りが無く、土台が単純（`deref r`・`r.nodes`）なときは巻き上げを通らない。修正: `Arena` の書き込みの経路で、キーが参照を変更するとき（`key_redirects_place`）は、土台が単純でも `hoist_index_mut_place` で固定する。読み取り（`let v = (deref ra)[…].value`）は元からベースが先。
- **D7 別名を通した変更（レビュー A2、未修正）**: `let c = ref mut cell` の後の `(deref cell.items)[0][{ c.items = ref mut ds; 0 }] += 50`（要素が `IndexMut`）は受理され、`ds` を更新する（同じ式の `= 50` は `E1014`）。`key_redirects_place` が場所を経路で比べるためである。レビューの案（`deref` を通る代入で、型が保持場所と同じものを変更とみなす）を実装して実験した: この例は `=` と同じ `E1014` になったが、別のレコードの同じ型のフィールドへの代入を持ち、保持場所経由でコンテナを読むキー（`(deref cell.items)[0][{ o.items = ref mut es; cell.items.length - 1 }] += 50`・`= 50`。`o` は別のレコードへの参照）が、修正前は受理されて正しく動いていたのに `E1014` になった。型だけでは別名かどうかを決められないので、実装を取り下げた。所有権検査が複合代入のキーの前に土台を借用すれば（単純代入と同じ判定）解決するので、右辺・後のキーの問題と合わせて後続のチケット（G90）で扱う。
- **D8 固定との衝突の診断（レビュー B1、修正）**: 固定は利用者に見えない生成束縛なので、`cannot move an exclusive reference while it is reborrowed` に手がかりが無かった（`cell = { cell with tag = cell.tag + 1 }` をキーに持つ式。要素が `IndexMut` の単純代入・複合代入は、最初の修正の前は受理して正しく動いていた。組み込みの要素の単純代入は元から `E1014`）。所有権検査が `$index.pin.` の束縛の loan に help を登録し（既存の `compound_guard_help`）、その loan との衝突（`access conflicts with a live borrow`）と、再借用中の排他参照の move（2 か所を `moved_while_reborrowed` にまとめた）に付ける: `the index target is fixed before its key, which assigns the reference that the target is read through or a value that holds it; compute the key into a 'let' first`。変更前のコンテナを所有者の名前で触る衝突（D4 の (2)）は、固定の親の loan との衝突として報告されるので、この help は付かない（既定の help のまま）。
- **D9 `Borrow` の分岐のテスト（レビュー D(2)、追加しない）**: `key_redirects_place` の排他借用の分岐を通る `(deref cell.items)[{ let c = ref mut cell; c.items = ref mut ds; 0 }] += 50` は `51 4` を出力するが、受理は所有権検査の既知の穴（G88: フィールドの排他参照の再借用中の、レコード全体の排他借用）に依る。G88 の修正で `E1014` に変わるので、テストにしない。
- **文書**: `docs/language/05-control-and-expressions.md` の段落を、実装と同じ幅に書き直した（D4 の (1)〜(5)、参照が直接指す `Arena`、D7 の既知の制限、help）。`docs/architecture/04-ownership-and-lowering.md` に、`Arena.at_mut` の扱い、経路の比較による例外（D7）、固定の安全性が `$index.pin.` の loan に依ること、help の登録を追記した。
- **テスト**（fixup で追加・変更）:
  - `tests/index_class.rs` の `index_mut_base_is_read_before_a_key_that_redirects_its_reference`: 参照が直接指す `Arena` の書き込み 4 件（`+=`・`=`・`rg.nodes[…]` は `51 9`・`121 9`、別の arena のハンドルはトラップして `b` を更新しない）。
  - `tests/index_class.rs` の `pinned_index_mut_base_keeps_the_loan_of_its_old_target`（新規）: 変更前の所有者の置換が `E1014`（`IndexMut` の要素、生きている Tensor のウィンドウ、生きている `Arena` の要素の `ref mut`、参照が直接指す `Arena`）、レコード更新のキーの help。
  - `tests/compound_assignment.rs` の `only_a_redirecting_key_pins_the_reference_of_an_index_target`: 固定の個数を `$index.pin.` で数える（`if` の中の変更を含めて 3 個）。`E1014` の組: 変更前の読み取り、変更後の所有者の名前での読み取り（キー・右辺、`=`・`op=`）、所有者の置換・move、排他スライス、レコードが持つ参照。help の組: `s = ref mut s[1..]`、参照の move、レコード更新。
  - `tests/compound_assignment.rs` の `index_target_is_read_before_a_key_that_redirects_its_reference`: `if`・`match` の中で参照を変更するキー（`51 72 4 5`）。
- **fixup の前の失敗**: `src/` の fixup の変更だけを退避して G86 のテスト 4 件を実行: 4 tests run: 1 passed, 3 failed（通過したのは、fixup が `if`・`match` のキーの行を足しただけの `index_target_is_read_before_a_key_that_redirects_its_reference`。この 2 行は最初の修正だけで通る）。
- **fixup の後**:
  - `cargo fmt --all -- --check`: 差分なし。`cargo clippy --workspace --lib --bins -- -D warnings`: 警告なし。
  - `cargo nextest run --locked --test suite_frontend --test suite_types`: 1141 tests run: 1141 passed, 0 skipped（最初の修正の 1140 件に、新しいテスト 1 件）。
  - `node tests/features.mjs target/debug/tsuzuri compound_assignment`: `native/WASM at O0/O3 passed`（27 cases）。
  - IR の一致: fixup の前（最初の修正）と後の binary で `--emit llvm -O0` を native・wasm32 で比較し、byte 単位で一致: fixture 8 件（16 ファイル）と、`let mut` の参照越しの組み込みの配列・`IndexMut` の要素・参照が直接指す `Arena` で参照を変更しないキー（定数・局所・算術・呼び出し・ブロック）のプログラム（2 ファイル）。
  - 最後の編集の後に、上の検査をすべて実行し直した。
- **残っている既知の形**（後続のチケット）:
  - D7 の別名を通した変更（呼び出しへ下げる経路の複合代入が、変更後のコンテナを更新する）。
  - D4 の (1)（参照を変更する前の読み取りが、複合代入と組み込みでない要素への書き込みでは `E1014`）と、レコード更新のキー（D8。`IndexMut` の要素では、最初の修正の前は受理していた）。
  - D9 の形と、`(deref cell.items)[0][tick (ref mut cell)] += 50` は、G88 の穴に依って受理される。
  - 上の「見つけたが直していない既存の不具合」の 5 件。
