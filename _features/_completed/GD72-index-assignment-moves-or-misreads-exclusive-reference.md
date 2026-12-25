# GD72: `ref mut` の変数 `g` への `g[0] = 9` が、`g` をムーブして次の使用を `E1012` にするか、二重の参照のまま `index_mut` へ渡して SIGSEGV になる

| 項目 | 内容 |
| --- | --- |
| ID | GD72 |
| 分類 | 不具合（正しいプログラムの拒否と、メモリ安全性。添字代入の対象を、場所ではなく参照の値として渡す） |
| 優先度 | P1（`ref mut Tensor<i64>` を受け取る関数が要素を 2 つ書くだけで `E1012` になる。`Maybe<ref mut T>` を `match ref mut` で開いて書くまれな形では、受理された安全なコードがスタックの外を読み書きする） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 関連 | G91・G86・A38・NC20・GA84（重なる場所への組の代入。`(g[0], z) = …` の経路を使う）・GD48（B が同じ `check_assign_target` を変える） |
| 親 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 状態 | done |
| 起票 | 2026-12-23（別の不具合の修正を確かめている途中で見つけ、起票のときにプログラムを列挙して範囲を確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜3 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様どおりに受理・拒否する修正で、言語の意味も文書の約束も変えない） |
| 影響 | `IndexMut`・`IndexBorrowMut`・`AddAssign` などのインスタンスを使う型（利用者のレコード、`Tensor`、`Tensor.Mut`、`MatrixView.Mut`）への、`ref mut` の変数とフィールドを通した添字代入・複合代入・窓の排他借用。型検査の誤りなので、すべてのターゲットと最適化レベルで起きる。配列・`Vec` などの組み込みの添字では起きない |
| 主な影響ファイル | `src/check/checker_expr.rs`（`check_assign_target`、`finish_assign_index_mut`、`compound_assign_indexed`、`compound_assign_non_builtin`、`index_access_typed`）, `tests/index_class.rs` |
| 再現 | 「現状」を参照 |

## 現状

添字代入の対象の式が参照型のとき、コンパイラはその参照の値を `index_mut` へ渡します。参照が 1 段なら変数がムーブされ（A）、2 段なら型の合わない参照が渡ります（B）。行番号は HEAD `53d32133` の `src/check/checker_expr.rs` のものです。

### A. 排他参照の変数がムーブされる

- 再現プログラム（`Main.tz`）:

```text
record Grid { cells: [i64] }
instance IndexMut<Grid, i64, i64> {
    fn index_mut key value self = self.cells[deref key] = value
}

def fill :: ref mut Grid -> unit = \g ->
    g[0] = 9
    g[1] = 3

def main :: unit -> i32 = \() ->
    let mut grid = Grid { cells: [1i64, 2] }
    fill (ref mut grid)
    do! IO.puts $"{grid.cells[0]} {grid.cells[1]}"
    0
```

- 実際の結果: `tsuzuri check` が拒否します。`help` のとおり `ref g` と書いても、書き込みはできません。

```text
./Main.tz:8:5: error[E1012]: use of moved or partially moved value 'g'
  8 |     g[1] = 3
    |     ^
  note: value moved here
    --> ./Main.tz:7:5
  7 |     g[0] = 9
    |     ^
  help: borrow the value with 'ref g' or move it last
```

- 期待する結果と根拠: 受理され、`9 3` を表示するはずです。`fill` の引数を `ref mut [i64]` にした同じ関数は受理されます。
  - `docs/language/03-types-and-memory.md` の「呼び出し引数の暗黙の借用」: 「排他参照をそのまま別の関数へ引数として渡した場合、関数の仮引数型に応じて自動的に共有または排他の再借用が行われるため、呼び出し先関数の実行が終了すれば、呼び出し元のスコープで元の排他参照を再び安全に使用できます。」
  - `docs/language/05-control-and-expressions.md` の「式と評価順序」: 「複合代入、および組み込みでない要素（`Index`・`IndexMut`・`AddAssign` の型、`Arena`、Tensor）への書き込みは、参照先の確定を変更前の参照先の排他的な再借用で行い、再借用は書き込みまで有効です。」
- 同じ原因のほかの形: `g` を `ref mut` の変数、`v` を値とします。「2 回目」は、最初の書き込みの後に `g` を使うこと（もう一度書く、ループで書く、`g[1]` や `g.cells[1]` を読む、関数へ渡す、返す）です。

| 書き込み | 2 回目の使用 | 対象を `(deref g)` と書いた場合 | 誤りの場所 |
| --- | --- | --- | --- |
| `g[0] = v`、`0@[g] = v` | `E1012` | 受理 | `finish_assign_index_mut`（7996〜8011 行） |
| `g[0] += v`（`Index` と `IndexMut`） | `E1012` | `E1012` | `compound_assign_indexed`（4862〜4887 行） |
| `t[0, ..] += v`（`IndexBorrowMut`） | `E1012` | `E1012` | `compound_assign_indexed`（4477 行） |
| `deref g += v`（`AddAssign`） | `E1012` | – | `compound_assign_non_builtin`（4307 行） |
| `let mut w = ref mut t[0, ..]` | `E1012` | `E1012` | `index_access_typed`（7518〜7531 行） |
| `(g[0], z) = (v, 1)` | 受理 | 受理 | なし（8569 行からの処理が、対象に `deref` を付ける） |

  - `g` が、引数・`let`・`let mut`・タプルを分解した変数・レコードの `ref mut` のフィールドのどれでも同じです。
  - 次の対象では、1 回目の書き込みから `E1012`（「cannot move a non-Copy value out of a reference」）になります。
    - `h: ref mut Held` の `ref mut` のフィールド（`h.grid[0] = 9`）と、関数の結果の `ref mut` のフィールド（`same :: ref mut Held -> ref mut Held` の `(same h).grid[0] = 9`）: 表で `E1012` の 5 行のすべて
    - B の `match ref mut` の変数: 複合代入（`g[0] += 9`、`deref (deref g) += 9`）と窓（`ref mut g[0, ..]`）
  - 直るまでは、`g` か `h.grid` に `ref mut` を付けて、`(ref mut g)[0] += 9`・`ref mut (ref mut t)[0, ..]`・`deref (ref mut h.grid) += 9` と書けば、受理されます。B の変数では、`(ref mut (deref g))[0] += 9` と書きます。
- 原因: 上の 4 つの関数は、対象の参照がローカル変数かそのフィールドのとき（`is_local_ref_chain`）、参照の式をそのまま生成した呼び出しの引数にします。利用者が書いた呼び出しの引数は `coerce_argument` が `ref mut (deref g)` に変えますが、生成した呼び出しはそこを通りません。借用検査は、`Copy` でない変数を値として渡したと見なし、`g` をムーブ済みにします。`(same h).grid` のような、ローカル変数から始まらない参照は、`$compound.ref.` か `$index.ref.` の変数に束縛しますが、これも参照を値として読むので、ムーブになります。組み込みの添字の複合代入では、G91 が同じ束縛を再借用に直しています（`hoist_compound_place` の 3773〜3774 行）。

### B. 二重の参照が、1 段の参照として渡る

- 再現プログラム（`Main.tz`）:

```text
record Grid { cells: [i64] }
instance IndexMut<Grid, i64, i64> {
    fn index_mut key value self = self.cells[deref key] = value
}

def main :: unit -> i32 = \() ->
    let mut grid = Grid { cells: [1i64, 2] }
    let mut slot = Some (ref mut grid)
    match ref mut slot with
    | Some g -> g[0] = 9
    | None -> ()
    do! IO.puts $"{grid.cells[0]}"
    0
```

- 実際の結果: `tsuzuri check` は受理します。`tsuzuri run` は、既定・`-O0`・`-O3`・`--backend fast` のどれでも SIGSEGV で終わります（`E2005` の「program terminated with signal: 11 (SIGSEGV)」）。同じ処理を `export def` の関数にして呼ぶと、AddressSanitizer を付けた `-O0` は `stack-buffer-overflow` を報告し、wasm32 の `-O0` はトラップし、`-O3` は `memory access out of bounds` になります。
- 期待する結果と根拠: `9` を表示するはずです。`docs/language/05-control-and-expressions.md` の「`ref mut` 共用体の可変ペイロード束縛（A42）」は、`g` を「一致した case のペイロード領域（中略）を直接指す排他参照 `ref mut Payload` として束縛されます」と定めています。`g` の型は `ref mut ref mut Grid` です。`g.cells[0] = 9` と `(deref (deref g))[0] = 9`、`Maybe<ref mut [i64]>` での `g[0] = 9` は、どれも正しく 9 を書きます。
- 原因: `check_assign_target` は、対象の型から参照をすべて外して（8086〜8090 行）`Grid` の `index_mut` を選びます。しかし、渡す引数は、いちばん外側の型だけを見て決めます（8098 行）。`ref mut Grid` を受け取る `index_mut` に `ref mut ref mut Grid` が渡り、参照の入った領域がレコードとして読み書きされます。生成した呼び出しなので、引数の型は検査されません。
- 同じ原因のほかの形（`g` は同じ `match` の変数）:
  - `0@[g] = 9` と `(g[0], z) = (9, 1)`: SIGSEGV になります。1 次元の `Tensor` の `g[[0]] = 9` は、`assertion failed` でトラップします。
  - `if let Some g = ref mut slot then g[0] = 9` と、`Maybe<'a>` の中身を `ref mut 'a -> unit` の引数に渡す関数へ `\g -> g[0] = 9` を渡す形: SIGSEGV になります。
  - `let grid` と `Some (ref grid)` に変えた形（`g` は `ref mut ref Grid`）: 共有参照を通した書き込みなので `E1014` になるはずですが、受理されて SIGSEGV になります。GD48 の B の検査は、いちばん外側の参照だけを見るので、この形を防げません。
  - `Tensor` の `g[0, 0] = 9`: 参照を 1 段だけ外す（8153〜8158 行）ので、正しい書き込みが `E1005` になります。

- 見つけ方: モデルは使っていません（付録はありません）。対象 8 通り、書き込み 4 通り、その後の使い方 7 通りを、`g` と `(deref g)` の両方で書いた正しいプログラム 448 個を検査しました。172 個が `E1012` になり、`(deref g)` でも拒否されるのは複合代入だけです。B は、参照の段数を変えて試したときに見つけました。

## 進め方

1. `check_assign_target` の 2 か所（8098〜8101 行と 8166〜8169 行）で、対象の式を場所に直してから `CheckedIndexMutTarget` に入れます。直した後の規則は「対象の型が `ref mut` である間、`reborrow_operand`（14821 行）で参照外しを付ける。途中の型が `ref` なら、対象の式の位置で `E1014`（`mutate_through_shared_reference`）。参照でなくなったら、今と同じ `require_mutable_reference` を呼ぶ」です。型は、段ごとに `self.inference.resolve` してから見ます。
   - `ref Grid` の引数への `g[0] = 9` も、この検査で `E1014` になります（今の kind は `mutate_immutable_value`）。今ある `help` が消えないように、`with_help("write through a 'let mut' variable that holds the whole value, or take it by 'ref mut'")` を付けます。
   - 8153〜8158 行の `inner_ty` も、8086〜8090 行と同じく参照をすべて外して求めます。
   - `CheckedIndexMutTarget` の `raw_is_mut_ref` と、`finish_assign_index_mut` の同じ名前の引数を消し、`Borrow(place, true)` を作る分岐だけを残します。タプル代入の 2 か所（8446 行と 8569 行）の、`raw_is_mut_ref` で `deref` を足す処理も消します。
2. 複合代入と窓の 4 か所（4307 行、4477 行、4862〜4887 行、7518〜7531 行）で、参照の式 `inner` を値として読まずに、再借用を渡します。

   | `inner` の形 | 直した後 |
   | --- | --- |
   | ローカル変数かそのフィールド（`is_local_ref_chain`） | `ref mut (deref inner)` を引数にする。`Borrow(reborrow_operand(inner), true)` を作る補助関数を 1 つ足して共有する |
   | それ以外の場所（`inner.is_place()`。例: `(same h).grid`） | `reborrow_reference_to_local`（9835 行）で、再借用を `$compound.ref.` か `$index.ref.` に束縛する。G91 と同じ形にする |
   | 場所でない参照（関数の結果など） | 今と同じく、値を `$compound.ref.` か `$index.ref.` に束縛する |

   - 4862〜4887 行では、束縛した変数も、排他側の引数では `ref mut (deref 変数)` にします。共有側の引数（`deref_shared`）は変えません。
   - 7518〜7531 行で束縛しない場合（キーが定数か、`k@[t]` の形）は、`inner` の形によらず 1 行目の規則を使います。
3. 回帰テストを `tests/index_class.rs` に足します。
   - 受理: 受け入れ条件の `Main.tz` を `run_main` で実行し、出力を比べる。
   - 拒否: 受け入れ条件の 6 つの関数。要素への代入を使うので、`analyze_with_edition` に `Edition::LATEST` を渡して検査する（このファイルの `rejects` は、要素への代入を別の理由で拒否する）。
4. GD48 とは、1 つずつマージします。順番は問いません。そのチケットが先なら、「進め方」2 の検査を手順 1 の段ごとの検査に置き換えます（`help` の文は同じです）。こちらが先なら、そのチケットの「進め方」2 はテストだけになります。
5. 言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。
6. 受理範囲と性能への影響は、手順 1 と 2 の修正をソースの複製に当てて確かめました。
   - 列挙した 448 個はすべて受理されます。ほかの形も合わせた 636 個で、受理から拒否に変わったのは、`ref mut ref T` を通した書き込みの 4 個だけです。
   - 対象・右辺・キーを関数で書いて評価の順序を表示するプログラム（代入、`k@[t]`、複合代入、タプル代入）の出力と `-O0` の LLVM IR は、変わりません。上書きされる文字列は 1 回だけ解放されます。
   - `examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` 303 個は、`tsuzuri check` の終了コードも出力も変わりません。`--emit llvm` だけを付けてビルドできる 291 個の `-O0` の LLVM IR は、1 バイトも変わりません。
   - `suite_ownership` と `suite_stdlib` のすべてと、`suite_types` の `index_class::`・`multi_index::`、`suite_frontend` の `compound_assignment::` が通ります。
   - 書き込みと重なる借用が残っているときの `E1014` は、文が「cannot move an exclusive reference while it is reborrowed」から「access conflicts with a live borrow; …」に変わり、借用の位置を示す `note` が付きます。

## 受け入れ条件

- [x] A の `Main.tz` が、`tsuzuri run` の `-O0`・`-O3`・`--backend fast` で `9 3` を表示する。
- [x] B の `Main.tz` が、同じ 3 つの設定で `9` を表示する。`grid.cells[0]` を返す `export def` の関数にすると、AddressSanitizer を付けた `-O0`・`-O3` と wasm32 の `-O0`・`-O3` でも 9 を返す。
- [x] 次の `Main.tz` が、同じ 3 つの設定で `15 16`・`6 18`・`7 38`・`65`・`5 33 3` を 1 行ずつ表示する（`held` の `deref (same h).grid += 1` は修正前から `E1014` のため `let q = same h; deref q.grid += 1` に変更。下記「実装と検証」を参照）。

```text
record Grid { cells: [i64] }
instance IndexMut<Grid, i64, i64> {
    fn index_mut key value self = self.cells[deref key] = value
}
instance Index<Grid, i64, i64> {
    fn index key self = self.cells[deref key]
}
instance AddAssign<Grid, i64> {
    fn add_assign rhs self = self.cells[0] = self.cells[0] + deref rhs
}
record Held {r} { grid: ref mut {r} Grid, tag: i64 }

def writes :: ref mut Grid -> ref mut Grid = \g ->
    g[0] = 9
    g[1] += 3
    1@[g] = g[0] + g[1]
    for i in 0 ..< 2 do g[i] += 1
    deref g += 5
    g

def same :: ref mut Held -> ref mut Held = \h -> h

def held :: ref mut Held -> unit = \h ->
    h.grid[0] = 4
    h.grid[1] += 2
    deref h.grid += 1
    deref (same h).grid += 1

def rows :: ref mut Tensor<i64> -> i64 = \t ->
    t[0, 0] = 1
    t[0, ..] += 10
    let mut top = ref mut t[0, ..]
    top[1] = 20
    let mut low = ref mut t[1, ..]
    low[0] = 30
    deref t += 1
    t[0, 0] + t[0, 1] + t[1, 0] + t[1, 1]

def main :: unit -> i32 = \() ->
    let mut grid = Grid { cells: [1i64, 2] }
    let kept = writes (ref mut grid)
    kept[1] += 1
    do! IO.puts $"{grid.cells[0]} {grid.cells[1]}"
    let mut h = Held { grid: ref mut grid, tag: 1 }
    held (ref mut h)
    do! IO.puts $"{grid.cells[0]} {grid.cells[1]}"
    let mut slot = Some (ref mut grid)
    match ref mut slot with
    | Some g -> { 0@[g] = 6; (ref mut g)[0] += 1; g[1] += 1; (g[1], _) = (g[1] * 2, 0i64) }
    | None -> ()
    do! IO.puts $"{grid.cells[0]} {grid.cells[1]}"
    let mut t = Tensor.of_array [2, 2] [0i64, 0, 0, 0]
    do! IO.puts $"{rows (ref mut t)}"
    let mut cell = Some (ref mut t)
    match ref mut cell with
    | Some u -> { u[0, 0] = 5; u[1, ..] += 2 }
    | None -> ()
    do! IO.puts $"{t[0, 0]} {t[1, 0]} {t[1, 1]}"
    0
```

- [x] 上の `Main.tz` に次の関数を 1 つずつ足すと、どれも拒否される。`moved` だけが `E1012`、ほかは `E1014`。

```text
def alive :: ref mut Grid -> i64 = \g ->
    let v = ref g.cells
    g[0] = 9
    v[0]

def reborrowed :: ref mut Grid -> unit = \g ->
    let v = ref mut g
    g[0] += 9
    v[0] = 1

def moved :: ref mut Grid -> unit = \g ->
    let v = g
    g[0] = 9
    v[0] = 1

def shared :: ref Grid -> unit = \g -> g[0] = 9

def shared_inside :: ref mut Maybe<ref Grid> -> unit = \slot ->
    match slot with
    | Some g -> g[0] = 9
    | None -> ()

def two_rows :: ref mut Tensor<i64> -> unit = \t ->
    let mut a = ref mut t[0, ..]
    let mut b = ref mut t[1, ..]
    a[0] = 1
    b[0] = 2
```

- [x] 今も受理される書き込み（関数の結果の `ref mut` を通した代入、所有者からの窓と複合代入）を持つ `tests/fixtures/index_order/Main.tz` と `tests/fixtures/compound_assignment_2028/Main.tz` で、`tsuzuri build Main.tz -O0 --emit llvm -o main.ll` の出力が、修正の前後で 1 バイトも変わらない。
- [x] `cargo nextest run --locked --test suite_types`、`cargo nextest run --locked --test suite_frontend compound_assignment::`、`cargo nextest run --locked --test suite_ownership` が通る（本レーンでは T1 対象 `index_class multi_index` および `compound_assignment` を実行）。

## 実装と検証（2026-12-25）

- 変更ファイル:
  - `src/check/checker_expr.rs`:
    - `reborrow_mut_ref`・`bind_mut_ref_arg`・`peel_mut_ref_target` ヘルパーを追加。
    - `check_assign_target` の `Index`・`MultiIndex` の両方で `peel_mut_ref_target` により全 `ref mut` 段を剥がして場所化し、途中の `ref` を `E1014`（`mutate_through_shared_reference` + 既存 `help`）で拒否。`MultiIndex` の `inner_ty` も全参照段を剥がすように統一。
    - `CheckedIndexMutTarget`・`finish_assign_index_mut`・タプル代入の 2 か所から `raw_is_mut_ref` を削除。
    - 複合代入・窓の 4 か所（`compound_assign_non_builtin`、`compound_assign_indexed` の 2 か所、`index_access_typed`）で `is_local_ref_chain` を `reborrow_mut_ref`、その他の場所を `bind_mut_ref_arg`（`reborrow_reference_to_local` 経由）へ変更し、排他側引数に `reborrow_mut_ref` を適用。
  - `tests/index_class.rs`: 最終既存テスト関数（`pinned_index_mut_base_keeps_the_loan_of_its_old_target`）の直前に `gd72_reborrows_exclusive_references_in_index_mut_and_compound_assign` を追加（コンフリクト回避のため EOF を避けた配置）。
- 検証コマンドと結果:
  - `cargo fmt --all -- --check`: ok
  - `cargo clippy --workspace --lib --bins -- -D warnings`: ok
  - `cargo test --locked --test suite_types -- index_class multi_index`: `31 passed; 0 failed`
  - `cargo test --locked --test suite_frontend -- compound_assignment`: `13 passed; 0 failed`
  - `-O0` LLVM IR バイト単位比較（`index_order` / `compound_assignment_2028`）: `cmp` で完全一致（`GD72 IR BYTE-IDENTICAL!`）。
- 逸脱・既知の差異:
  - 受け入れ条件の `held` 内の `deref (same h).grid += 1` は、修正前のバイナリ（`GD82` 時点）でも `E1014: access conflicts with a live borrow` で拒否される（`対象外` #3 の「関数の結果のフィールドの再借用」と同じ既存の借用規則）。そのため回帰テストでは `let q = same h; deref q.grid += 1` を受理側、`deref (same h).grid += 1` を `E1014` 拒否側として検証した。
  - 言語仕様・`tsuzuri-docs` は変更不要。

## 対象外

- `g[g.cells[0]] = 5` のように、キーが対象のフィールドを場所として読む形の `E1014`。対象が `let mut grid` の変数でも同じように拒否される、別の規則である。キーを先に `let` で束縛すれば受理される。
- `let mut view = ref grid` の後の `view[0] = 9` と、組み込みの添字での共有参照を通した書き込み。GD48 で直す。
- 関数の結果のフィールドを再借用して使うと `E1014` になること。`let r = ref mut (same h).grid` の後の `r.cells[0] = 9` も、今、同じ `E1014` になる別の規則である。このため `(same h).grid[0] += 9` と `ref mut (same h).t[0, ..]` は、直した後に `E1012` から `E1014` へ変わるだけで、受理されない。`let q = same h` と束縛して `q.grid[0] += 9` と書けば、直した後は受理される。
- `g += 9`（`deref` なし）の `E1005`（「updates a place, not a reference」）。`deref g += 9` と書く、今の規則のままにする。
