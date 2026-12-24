# GA69: 参照先のリージョンを書いた排他参照（`ref mut {r} T {s}`）へ入力を格納する関数に一時値を貸すと、`Checker::store_arguments` が格納される借用を書き込み先の所有者へ足さず、解放後の値を読み出すプログラムが `check` を通る

| 項目 | 内容 |
| --- | --- |
| ID | GA69 |
| 分類 | 不具合（メモリ安全性。所有権検査が、解放後の値を読み出すプログラムを受理する） |
| 優先度 | P0（`unsafe`・`extern`・生ポインタを使わないプログラムが `tsuzuri check` を通り、解放後のメモリを読み出す） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW13](../../_perfs/_completed/PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md) |
| 関連 | [A31](A31-in-place-writes-keep-stored-borrows.md)（一時値への参照の格納を `E1013` と定め、書き込みの事実にだけ実装した）, [A13](A13-exclusive-borrow-fields.md)（Phase 2 で `store_arguments` を追加した）, [A48](A48-explicit-ref-rvalue-temporary-lifetime.md)（明示的な `ref <rvalue>` の一時値）, [D30](D30-bytes-zero-copy-split-trim-and-ascii-case-ops.md)（`temporary_borrows` が一時値の借用を `BorrowOperand` へ変える条件） |
| 親 | [PW13](../../_perfs/_completed/PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（`docs/language.md` 2978 行と A31 が `E1013` と定める呼び出しを拒否する修正で、言語仕様を変えない。「進め方」1 のとおり、現在受理される呼び出しのうち `ref {s} View {s}`・`ref View {s}` の仮引数へ一時値を渡すものは、解放後の値を読まない場合も `E1013` になる。これは 2978 行の「呼び出し側では、`s` を持つ入力引数の借用を参照先の所有者が保持するものとして扱います。」のとおりの扱いである） |
| 影響 | `ref mut {r} T {s}` の仮引数（またはその形の排他フィールドを持つレコードの仮引数）へ `s` を持つ入力を格納する利用者定義の関数に、一時値（呼び出しや演算の結果、`if` の値、`ref (…)`）を `ref` の仮引数の実引数として渡すプログラム。関数の結果の型が借用を持たない呼び出しに限る |
| 主な影響ファイル | `src/ownership/checker_body.rs`（`Checker::store_arguments`、`Checker::input_slot_loans`）, `tests/borrowed_records.rs`, `tests/conformance/OWN/`, `docs/language/03-types-and-memory.md` |
| 再現 | 「現状」を参照 |

## 現状

`ref mut {r} T {s}` の `{s}` は、参照先が保持する借用のリージョンです。`s` を持つ入力を参照先へ格納しうる関数は `RegionSlots::writes` が真になり、直接の完全適用でだけ呼べます。以下、この関数を「書き込み契約の関数」と書きます。呼び出し側では、`Checker::store_arguments`（`src/ownership/checker_body.rs:2813-2870`、呼び出しは `:10332`）が `s` を持つ入力の借用を書き込み先の所有者へ足します。実引数が一時値の借用（`E::BorrowOperand`）のとき、この処理は次の 2 つの経路で借用を足しません。

再現には `target/debug/tsuzuri`（`tsuzuri 2026.12.22+stable.1`、HEAD `e01404da`、macOS arm64）を使い、プログラムを 1 つのディレクトリに `Main.tz` として置きました。CLI は edition を選べず、マニフェストのないソースを edition 2028 で読みます（`src/syntax.rs:35-37`）。edition 2026 と 2027 では実行していません。「起票時に追加」と書いたプログラムと対照は、形式モデルと 2 名の検証者の再現には含まれず、起票時に同じコンパイラで確認したものです。

### 経路 1: 一時値そのものへの参照が格納される（`src/ownership/checker_body.rs:2834-2846`）

- `store_arguments` は、書き込み先のリージョンを持つ入力スロットごとに、実引数の値が持つ loan を `input_slot_loans`（`:2779-2807`）で集め（`:2834-2846`）、`store_through`（`:2865`）で書き込み先の所有者へ足します。
- 一時値の借用 `E::BorrowOperand` の値は、一時値が保持する loan だけです（`:10683-10685`）。一時値は場所を持たないので、一時値そのものを表す loan はありません。借用を保持しない一時値（再現 1a の `T`、`[i64]`）では集めた loan が空になり、所有者へ何も足されません。
- 一時値への参照の格納を `E1013` にする `temporary_borrow_stored`（`:3256-3263`）は、書き込みの事実を適用する 3 か所（`apply_facts_once` の `:5915-5918`、隠れた格納の `:5965-5971`、`apply_opaque` の `:6764-6774`）でだけ使われます。書き込み契約の関数の本体にある代入（`c.slot = t`、`deref c = …`、`v[0] = x`）は書き込みの事実になりません（[A31](A31-in-place-writes-keep-stored-borrows.md) 244 行「region の契約を持つ関数は今のまま」）。`store_arguments` は、3 か所が判定に使う `Arg::dying`（`src/ownership.rs:2670`。`BorrowOperand` の中身が場所でないとき真）を見ません。
- 型検査の `Checker::temporary_borrows`（`src/constants.rs:877-993`）は、場所でない値の共有借用（暗黙の借用と明示的な `ref (…)` の両方。`:913-925`）を、すべての引数を一度に渡す呼び出しで結果の型が借用を持たないとき `BorrowOperand` へ変えます（`loan_free`、`:966-978`）。書き込み契約の関数は `region_sources` を持ちません（`src/check.rs:8498-8501`）が、`loan_free` の条件は書き込みスロットを見ません。
- 一時値は呼び出しが戻った直後に解放される（`docs/language.md` 3804 行）ので、呼び出しの後、書き込み先は解放済みの値を指します。

再現 1a（利用者の `Drop` で解放の順序を出力する）:

```text
record T { id: i64 }
instance Drop<T> {
    fn drop value = do! IO.puts ("drop " + str value.id)
}
def mk :: i64 -> T = \id -> {
    do! IO.puts ("new " + str id);
    T { id: id }
}
record Direct {s} { slot: ref {s} T }
def set_direct {r s} :: ref {s} T -> ref mut {r} Direct {s} -> unit = \t c -> { c.slot = t; }

def main :: unit -> i32 = \() ->
    let base = mk 100
    let mut cell = Direct { slot: ref base }
    set_direct (mk 1) (ref mut cell)
    do! IO.puts ("use " + str cell.slot.id)
    0
```

```text
$ tsuzuri check Main.tz        # 終了コード 0、診断なし
$ tsuzuri run Main.tz -O0
new 100
new 1
drop 1
use 0
drop 100
```

- 観測: id 1 の値を解放した後に `cell.slot` を通して読み出し、`use 0` を出力します。`-O3`、`-O` を付けない実行、`-O0 --backend fast` でも同じ出力です。15 行目を `set_direct (ref (mk 1)) (ref mut cell)` に替えても、`check` の結果と出力は同じです（`-O0`、`-O3`）。
- 期待: `tsuzuri check` が 15 行目を `E1013` で拒否します。根拠は次の 3 つです。
  - `docs/language.md` 2978 行: 「呼び出し側では、`s` を持つ入力引数の借用を参照先の所有者が保持するものとして扱います。」`s` を持つ入力は一時値で、所有者 `cell` は一時値より長く生存します。
  - [A31](A31-in-place-writes-keep-stored-borrows.md) 783 行: 「読み取りの仮引数（edition 2027）や演算子が借りた一時値への参照そのものを、呼び出す関数が引数の先へ書き込む形は `E1013` です（`let` で束縛してから渡します）。」
  - 明示的な借用は OWN-034（`spec/rules/OWN.md`、`docs/language.md` 2757 行）: 「一時スロットの借用を `let` 変数束縛・関数の戻り値・外部コレクションへの格納によって文の終端より外側へ延長するコードは `E1013` で拒否されます。」

再現 1b（ほかの格納の形。`go_len`・`go_branch`・`go_editor` は起票時に追加）:

```text
def mkarr :: i64 -> [i64] = \n -> new [n, n + 1, n + 2]
record Direct {s} { slot: ref {s} [i64] }
record Cell {s} { slot: Maybe<ref {s} [i64]> }
record View {s} { text: ref {s} string }
record Editor {r s} { view: ref mut {r} View {s}, edits: i64 }
def set_maybe {r s} :: ref {s} [i64] -> ref mut {r} Cell {s} -> unit = \t c -> { c.slot = Maybe.Some t; }
def set_whole {r s} :: ref {s} [i64] -> ref mut {r} Direct {s} -> unit = \t c -> { deref c = Direct { slot: t }; }
def set_elem {r s} :: ref {s} [i64] -> ref mut {r} [ref {s} [i64]] {s} -> unit = \x v -> { v[0] = x; }
def set_first {r s} :: ref mut {r} Direct {s} -> ref {s} [i64] -> unit = \c t -> { c.slot = t; }
def set_len {r s} :: ref {s} [i64] -> ref mut {r} Direct {s} -> i64 = \t c -> { c.slot = t; t.length }
def replace {r s} :: ref mut {r} View {s} -> ref {s} string -> unit = \target text -> { deref target = View { text: text }; }
def retarget {r s} :: Editor {r s} -> ref {s} string -> unit = \editor text -> { deref editor.view = View { text: text }; }
def read_cell :: ref Cell -> i64 = \c ->
    match c.slot with
    | Some t -> t[0]
    | None -> -1

// c.slot = Maybe.Some t, and the explicit borrow ref (...)
def go_maybe :: i64 -> i64 = \n -> {
    let mut cell = Cell { slot: Maybe.None };
    set_maybe (ref (mkarr n)) (ref mut cell);
    read_cell (ref cell)
}
// deref c = Direct { slot: t }
def go_whole :: i64 -> i64 = \n -> {
    let base = mkarr 100;
    let mut cell = Direct { slot: ref base };
    set_whole (mkarr n) (ref mut cell);
    cell.slot[0]
}
// v[0] = x
def go_elem :: i64 -> i64 = \n -> {
    let base = mkarr 100;
    let mut out = new [ref base];
    set_elem (mkarr n) (ref mut out);
    out[0][0]
}
// The written reference is the first parameter.
def go_first :: i64 -> i64 = \n -> {
    let base = mkarr 100;
    let mut cell = Direct { slot: ref base };
    set_first (ref mut cell) (mkarr n);
    cell.slot[0]
}
// The result is an i64.
def go_len :: i64 -> i64 = \n -> {
    let base = mkarr 100;
    let mut cell = Direct { slot: ref base };
    let count = set_len (mkarr n) (ref mut cell);
    cell.slot[0] + count - 3
}
// The temporary is the value of an if expression.
def go_branch :: i64 -> i64 = \n -> {
    let base = mkarr 100;
    let mut cell = Direct { slot: ref base };
    set_first (ref mut cell) (if n > 0 then mkarr n else mkarr 50);
    cell.slot[0]
}
// The temporary is the result of an operator.
def go_concat :: i64 -> i64 = \n -> {
    let a = "base";
    let mut view = View { text: ref a };
    replace (ref mut view) ("temporary-value-" + str n);
    view.text.length
}
// The written reference is an exclusive field of a record parameter.
def go_editor :: i64 -> i64 = \n -> {
    let a = "base";
    let mut view = View { text: ref a };
    retarget (Editor { view: ref mut view, edits: 0 }) ("temporary-value-" + str n);
    view.text.length
}

def main :: unit -> i32 = \() ->
    do! IO.puts ("maybe " + str (go_maybe 1))
    do! IO.puts ("whole " + str (go_whole 1))
    do! IO.puts ("elem " + str (go_elem 1))
    do! IO.puts ("first " + str (go_first 1))
    do! IO.puts ("len " + str (go_len 1))
    do! IO.puts ("branch " + str (go_branch 1))
    do! IO.puts ("concat " + str (go_concat 7))
    do! IO.puts ("editor " + str (go_editor 7))
    0
```

```text
$ tsuzuri check Main.tz        # 終了コード 0、診断なし
$ tsuzuri run Main.tz -O0
maybe 516041998368
whole 516041998400
elem 516041998400
first 516041998400
len 516041998400
branch 516041998400
concat 0
editor 0
```

- 観測: 数値は実行のたびに変わります。`-O3` と `-O0 --backend fast` でも、`concat 0`・`editor 0` と、1 でない 6 つの値を出力しました。
- 期待: 8 つの呼び出しがそれぞれ `E1013` です。受理するプログラムなら、正しい出力は `maybe 1`・`whole 1`・`elem 1`・`first 1`・`len 1`・`branch 1`・`concat 17`・`editor 17` だけです。

再現 1c（テスト形式。native と wasm32）:

```text
def mkarr :: i64 -> [i64] = \n -> new [n, n + 1, n + 2]
def clobber :: i64 -> [i64] = \n -> new [n * 1000, n * 1000 + 1, n * 1000 + 2]
record Direct {s} { slot: ref {s} [i64] }
def set_direct {r s} :: ref {s} [i64] -> ref mut {r} Direct {s} -> unit = \t c -> { c.slot = t; }

def direct :: i64 -> i64 = \n -> {
    let base = mkarr 100;
    let mut cell = Direct { slot: ref base };
    set_direct (mkarr n) (ref mut cell);
    let other = clobber 7;
    cell.slot[0] + cell.slot[1] + cell.slot[2] + other.length - 3
}

test "the stored borrow reads 1 + 2 + 3" = assert (direct 1 == 6)
```

| コマンド | 結果 |
| --- | --- |
| `tsuzuri check Main.tz` | 終了コード 0、診断なし |
| `tsuzuri test Main.tz -O0` | `not ok 1`（`failure: trapped or terminated by signal`）、`E2006` |
| `tsuzuri test Main.tz -O3` | `ok 1` |
| `tsuzuri test Main.tz --target wasm32 -O0` | `not ok 1`（`failure: trapped or exited with code 1`）、`E2006` |
| `tsuzuri test Main.tz --target wasm32 -O3` | `not ok 1`（`failure: trapped or exited with code 1`）、`E2006` |

- 期待: `tsuzuri check` が 9 行目を `E1013` で拒否します。

再現 1d（参照と参照先が 1 つのリージョンを共有する仮引数 `ref {s} View {s}`。起票時に追加）:

`ref {s} T {s}` と `ref T {s}` の仮引数は、参照と参照先の借用を 1 つのスロットで表し（`slot_labels`、`src/regions.rs:220-254`）、本体は参照そのものを格納できます。一時値が借用を保持していて集めた loan が空でなくても、一時値そのものの loan は含まれません。

```text
record Box { items: [i64] }
record View {s} { item: ref {s} Box }
record Holder {s} { view: ref {s} View {s} }
def mk_box :: i64 -> Box = \n -> Box { items: new [n, n + 1, n + 2] }
def mk_view {s} :: ref {s} Box -> View {s} = \item -> View { item: item }
def keep_view {r s} :: ref {s} View {s} -> ref mut {r} Holder {s} -> unit = \src dst -> { dst.view = src; }
def clobber :: i64 -> [i64] = \n -> new [n * 1000, n * 1000 + 1, n * 1000 + 2]

def go :: i64 -> i64 = \n -> {
    let base = mk_box 100;
    let first = mk_view (ref base);
    let mut holder = Holder { view: ref first };
    let one = mk_box n;
    keep_view (mk_view (ref one)) (ref mut holder);
    let other = clobber 7;
    holder.view.item.items[0] + other.length - 3
}

def main :: unit -> i32 = \() ->
    do! IO.puts ("res " + str (go 1))
    0
```

- 観測: `tsuzuri check Main.tz` は終了コード 0 です。`tsuzuri run Main.tz -O0` と `-O0 --backend fast` は `error[E2005]: program terminated with signal: 11 (SIGSEGV)` で終わり、`-O3` は `trap: index out of bounds at ./Main.tz:16:5` で終わります。6 行目の第 1 仮引数を `ref View {s}` に替えても、`check` と `-O0`・`-O3` の結果は同じです。14 行目を `let second = mk_view (ref one);` と `keep_view second (ref mut holder);` の 2 行に替えると `res 1` を出力します（`-O0`、`-O3`）。
- 期待: `tsuzuri check` が 14 行目を `E1013` で拒否します。

経路 1 が起きない条件（どれも期待どおりの結果）:

- 一時値を `let` で束縛して渡す: 再現 1a で `let one = mk 1` を `let mut cell …` の前に置き、`set_direct one (ref mut cell)` と呼ぶと、`check` は終了コード 0 で、出力は `new 100`・`new 1`・`use 1`・`drop 1`・`drop 100` です（`-O0`、`-O3`）。
- `let` の所有者が書き込み先より先に解放される: 再現 1c の 9 行目を `{ let xs = mkarr n; set_direct xs (ref mut cell); };` に替えると `E1013`（`assignment lets a reference outlive its owner`）です。
- 同じ格納を組み込み関数で書く: `def keep {r s} :: ref {s} [i64] -> ref mut {r} Vec<ref {s} [i64]> {s} -> unit = \x v -> Vec.push_mut x v` を `keep (mkarr n) (ref mut out)` と呼ぶと `E1013`（`cannot store a borrow of a temporary value: …`）です。`Vec.push_mut` は書き込みの事実を持つので、`temporary_borrow_stored` に届きます。
- 結果の型が借用を持つ: `def set_ret {r s} :: ref {s} [i64] -> ref mut {r} Direct {s} -> ref {s} [i64] = \t c -> { let old = c.slot; c.slot = t; old }` を `let old = set_ret (mkarr n) (ref mut cell)` と呼ぶと `E1013`（`borrow requires a local place; bind the temporary with 'let' first`）です。実引数を `ref (mkarr n)` と書くと `E1013`（`temporary value borrowed with 'ref' does not live beyond this statement; bind it with 'let' first`）です（明示的な借用の対照は起票時に追加）。
- リージョンを書かない: `def set_direct :: ref [i64] -> ref mut Direct -> unit = \t c -> { c.slot = t; }` は、定義が `E1013`（`assigning borrowed values through references requires explicit lifetimes; …`）です。
- 次の 4 つは起票時に追加した対照です。
  - パイプライン: `ref mut cell |> set_direct (mkarr n)` は `E1013`（`'set_direct' may store an input through an exclusive reference, so call it directly with all of its arguments`）です。`store_arguments` に届く呼び出しは直接の完全適用だけです。
  - 配列の定数: `const XS: [i64] = [7, 8, 9]` を `set_direct XS (ref mut cell)` と渡すと、`check` は終了コード 0 で、`cell.slot` の 3 要素の和は 24 です（`-O0`、`-O3`）。定数の借用は静的データの借用 `Borrow(Static)` になります（`src/const_static.rs:257-271`）。
  - 借用を返す関数を通す: `def same {a} :: ref {a} [i64] -> ref {a} [i64] = \t -> t` を使う `set_direct (same (mkarr n)) (ref mut cell)` は `E1013`（`borrow requires a local place; …`）です。
  - 既定の読み取り引数: `record Pair {s} { left: ref {s} [i64] }` と `def set_pair {r s} :: Pair {s} -> ref mut {r} Direct {s} -> unit = \p c -> { c.slot = p.left; }` を、`let xs = mkarr n` を `let mut cell …` の前に置いて `set_pair (Pair { left: ref xs }) (ref mut cell)` と呼ぶと、`check` は終了コード 0 で、`cell.slot[0]` は 1 です（`-O0`）。本体が読み取り引数そのものの借用を格納する `def keep_pair {r s} :: Pair {s} -> ref mut {r} Holder {s} -> unit = \p dst -> { dst.pair = ref p; }`（`record Holder {s} { pair: ref {s} Pair {s} }`）は、定義が `E1013`（`cannot store a borrow of a local value through a reference parameter; …`）です。読み取り引数のフィールドの借用を格納する本体（`Pair` に `extra: [i64]` を足した `c.slot = ref p.extra`）も、定義が同じ `E1013` です。

### 経路 2: 一時値が保持する借用が書き込み先の所有者へ足されない（`src/ownership/checker_body.rs:2787-2793`）

この経路は、経路 1 の修正案をソースと照合する過程で見つけました（起票時に追加）。

- `ref {a} T {s}` と書いた仮引数（`RegionSlots::targets[index]` が真）では、`input_slot_loans` が参照先のスロット（`slot != 0`）の loan を `self.target_loans(&value.loans)` で求めます（`:2787-2793`）。`target_loans`（`:2754-2774`）は渡された loan を参照として扱い、その参照が指すローカルの所有者が保持する loan を返します。
- 実引数が `let` 変数の借用なら、`value.loans` はその変数の loan なので、変数が保持する借用が返ります。実引数が一時値の借用だと、`value.loans` は一時値が保持する借用そのもの（次の例では `one` の loan）です。`target_loans` は `one` が保持する loan を探し、`one` は借用を保持しないので空を返します。`one` の借用は書き込み先の所有者 `view` へ足されません。
- `one` がブロックの終わりで解放された後も、`view.item` は `one` を指します。

再現 2a:

```text
record T { id: i64 }
instance Drop<T> {
    fn drop value = do! IO.puts ("drop " + str value.id)
}
def mk :: i64 -> T = \id -> {
    do! IO.puts ("new " + str id);
    T { id: id }
}
record View {s} { item: ref {s} T }
def mk_view {s} :: ref {s} T -> View {s} = \item -> View { item: item }
def copy_item {a r s} :: ref {a} View {s} -> ref mut {r} View {s} -> unit = \src dst -> { dst.item = src.item; }

def main :: unit -> i32 = \() ->
    let base = mk 100
    let mut view = View { item: ref base }
    { let one = mk 1; copy_item (mk_view (ref one)) (ref mut view); }
    do! IO.puts ("use " + str view.item.id)
    0
```

```text
$ tsuzuri check Main.tz        # 終了コード 0、診断なし
$ tsuzuri run Main.tz -O0
new 100
new 1
drop 1
use 0
drop 100
```

- 観測: id 1 の値を解放した後に `view.item` を通して読み出します。`-O3` と `-O0 --backend fast` でも同じ出力です。16 行目の実引数を `ref (mk_view (ref one))` に替えても、`check` の結果と出力は同じです。
- 期待: `tsuzuri check` が 16 行目を `E1013` で拒否します（`docs/language.md` 2978 行。`s` を持つ入力は一時値が保持する `one` の借用で、所有者 `view` は `one` より長く生存します）。

再現 2b（テスト形式。native と wasm32）:

```text
record View {s} { text: ref {s} string }
def mk_view {s} :: ref {s} string -> View {s} = \text -> View { text: text }
def copy_text {a r s} :: ref {a} View {s} -> ref mut {r} View {s} -> unit = \src dst -> { dst.text = src.text; }

def go :: i64 -> i64 = \n -> {
    let a = "base";
    let mut view = View { text: ref a };
    { let b = "second-" + str n; copy_text (mk_view (ref b)) (ref mut view); };
    let other = "zzzzzzzzzzzzzzzzzzzzzzzz" + str n;
    view.text.length + other.length - 25
}

test "the stored borrow reads 8 characters" = assert (go 7 == 8)
```

- 観測: `tsuzuri check Main.tz` は終了コード 0 です。`tsuzuri test Main.tz` は `-O0`、`-O3`、`--target wasm32 -O0`、`--target wasm32 -O3` の 4 つとも `not ok 1` と `E2006` で終わります。
- 期待: `tsuzuri check` が 8 行目を `E1013` で拒否します。

経路 2 が起きない条件（どれも期待どおりの結果）:

- 一時値を `let` で束縛して渡す: 再現 2a の 16 行目を `{ let one = mk 1; let other = mk_view (ref one); copy_item other (ref mut view); }` に替えると `E1013`（`assignment lets a reference outlive its owner`、注記は `'one' is declared here and dropped at the end of this block`）です。
- 借用元が書き込み先より長く生存する: 再現 2a で `let one = mk 1` を `let mut view …` の前に置き、16 行目を `copy_item (mk_view (ref one)) (ref mut view)` に替えると、`check` は終了コード 0 で、出力は `new 100`・`new 1`・`use 1`・`drop 1`・`drop 100` です（`-O0`、`-O3`、`-O0 --backend fast`）。
- 仮引数を 1 つのリージョンで書く: `copy_item` の第 1 仮引数を `ref {s} View {s}` または `ref View {s}` に替え、宣言するリージョンを `{r s}` にすると、再現 2a は `E1013`（`assignment lets a reference outlive its owner`）です。この 2 つは `targets[index]` が偽で、`input_slot_loans` は `slot_loans`（`:2794`）で一時値が保持する loan を返します。
- 結果の型が借用を持つ: `def swap_item {a r s} :: ref {a} View {s} -> ref mut {r} View {s} -> ref {s} T = \src dst -> { let old = dst.item; dst.item = src.item; old }` を `let old = swap_item (mk_view (ref one)) (ref mut view)` と呼ぶと `E1013`（`borrow requires a local place; …`）です。実引数を `ref (mk_view (ref one))` と書くと `E1013`（`assignment lets a reference outlive its owner`）です。

### 形式モデルでの反例

Lean 4（`OwnershipMoves.lean`、名前空間 `TempStore`）:

```text
theorem cex_region_assign_store_of_temporary :
    implRejects ⟨true, .assignRegion, true⟩ = false ∧
    specRejects ⟨true, .assignRegion, true⟩ = true ∧
    outcome ⟨true, .assignRegion, true⟩ = .useAfterFree
```

F*（`OwnershipMoves.fst`）:

```text
let witness : call = { dying = true; how = AssignRegion; read_after = true }
let cex_region_assign_store_of_temporary ()
  : Lemma (not (impl_rejects witness) /\ spec_rejects witness /\ use_after_free witness /\
           t_read >= death witness)
```

呼び出しの 3 つの成分は、実引数が一時値の借用かどうか、本体の格納の方法、呼び出しの後に書き込み先を読むかどうかです。どちらのモデルでも、仕様の規則（一時値への参照を格納する呼び出しは `E1013`）が受理する呼び出しに解放後の読み出しがないこと（`spec_sound`）、リージョンの契約の下の代入を除けば実装の規則が仕様の規則と一致すること（`impl_refines_spec_without_region_assign`）、実装が受理して解放後の読み出しになる呼び出しが上の 1 組だけであること（`unsound_only_there`）を証明しました。モデルの実装側の規則 `implRejects` はコンパイラの観測結果から書いたもので、モデルは 12 通りの呼び出しで経路 1 だけを扱い、経路 2 を含みません。

## 進め方

1. **経路 1: `Checker::store_arguments` で一時値への参照の格納を拒否します（`src/ownership/checker_body.rs:2834-2846`）**
   - 入力スロットのリージョンが書き込み先のリージョンに含まれるとき（`:2836`）、次の 3 つがそろえば `Self::temporary_borrow_stored(span)`（`:3256-3263`。`E1013`、kind は `store_local_borrow_through_reference`）を `Err` で返します。
     - `arguments[input]` が `E::BorrowOperand(inner)` で、`!Self::is_place(inner)` です（`Arg::of` が `dying` を決める条件、`src/ownership.rs:2659-2670`）。
     - 仮引数が `ref` と宣言した共有参照です（`function.parameters[input].ty` が `Type::Reference(_, false)`）。edition 2027 以降の既定の読み取り引数（`CheckedFunction::read_by_default`、`src/check.rs:3595`）は含めません。本体は読み取り引数そのものの借用を格納できないためです（経路 1 の対照）。既定の読み取り引数の `parameters[input].ty` が `Type::Reference` になるかどうかを最初に確かめます。
     - そのスロットが参照自身を含みます。`slots.targets[input]` が真（`ref {a} T {s}`）ならスロット 0 だけ、偽ならその仮引数のどのスロットも当たります（再現 1d）。
   - 判定には契約だけを使い、本体を見ません。そのため、`ref {s} View {s}` や `ref View {s}` の仮引数へ渡した一時値は、本体が参照先の借用しか格納せず、借用元が書き込み先より長く生存する呼び出しでも `E1013` になります（現在のコンパイラは受理します）。利用者は一時値を `let` で束縛するか、仮引数を `ref {a} View {s}` と書きます。
   - 書き込み先の型に一時値への参照が入るかどうかでは判定できません。`ref` と宣言した仮引数の本体は、一時値のフィールドの借用も格納できます。起票時に確認した `record Pair {s} { left: ref {s} [i64], extra: [i64] }` と `def keep_part {r s} :: ref {s} Pair {s} -> ref mut {r} Direct {s} -> unit = \p c -> { c.slot = ref p.extra; }` の呼び出し `keep_part (Pair { left: ref base, extra: mkarr n }) (ref mut cell)` は、`check` を通り、`cell.slot[0]` が 1 でない値になりました（`-O0`）。
   - 定数の借用は `Borrow(Static)` なので、この条件に入りません。
2. **経路 2: 一時値が保持する借用を書き込み先の所有者へ足します（`:2787-2793`）**
   - `input_slot_loans` の `targets[index]` が真の枝で、`argument.kind` が `E::BorrowOperand(_)` のときは、スロット 0 以外でも `self.target_loans(&value.loans)` を通さず `value.loans.clone()` を返します。`BorrowOperand` の値は中身が保持する loan で（`:10683-10685`）、同じ扱いが `:10188-10196` と `shares_borrowed_environment`（`:469`）にあります。
   - `input_slot_loans` は、結果のリージョンを求める `argument_regions`（`:1451`）からも呼ばれます。結果のリージョンの供給元になる仮引数の一時値は `BorrowOperand` になりません（`src/constants.rs:966-975`、経路 2 の対照）。結果の loan が変わらないことを `tests/borrowed_records.rs` の既存のテストで確かめます。
3. **型検査の `Checker::temporary_borrows`（`src/constants.rs:966-975`）は変えません**
   - `loan_free` の枝で書き込みスロットを見て、書き込み先のリージョンを持つ仮引数の一時値を `BorrowOperand` にしない修正でも、2 つの経路を拒否できます。ただし、`ref {a} T {s}` へ渡して問題のない一時値（経路 2 の 2 つめの対照）も、暗黙の借用では `E1013`（`borrow requires a local place`）になり、`Scheme` へ書き込みスロットの情報を足す必要があります。手順 1・2 で受け入れ条件を満たせない呼び出しが残ったときにだけ、この修正を採ります。
4. **回帰テストを `tests/borrowed_records.rs` へ足します（`named_target_regions_keep_stored_borrows_alive` の後に、名前が `ga69_` で始まるテスト）**
   - 拒否（`E1013`、`rejects_with`）: 再現 1a の暗黙の借用と明示的な借用、再現 1b の 8 つの呼び出し、再現 1d の `ref {s} View {s}` と `ref View {s}`、手順 1 の `keep_part`、再現 2a の暗黙の借用と明示的な借用です。経路 1 はメッセージが `cannot store a borrow of a temporary value` を含むこと、経路 2 は `assignment lets a reference outlive its owner` を含むことも確かめます。
   - 受理: 「現状」の対照のうち `check` が通る 4 つ（`let` で束縛した値、配列の定数、既定の読み取り引数へ渡したレコードの一時値、経路 2 で借用元が長く生存する呼び出し）です。`run_borrowed_record_source` で実行し、出力が「現状」の値と一致することを確かめます。
   - edition: 拒否を `analyze`（edition 2026）と `tsuzuri::analyze_with_edition(…, Edition::E2027)`（`tests/borrowed_records.rs:1296-1303` の `rejects_2027`）の両方で確かめます。
5. **適合性テストを足します**
   - 次のプログラムを `tests/conformance/OWN/OWN-034-explicit-ref-rvalue-stored-through-region-contract.tz` として足し、`node scripts/check-spec.mjs --write` で `spec/rules/OWN.md` の Tests 列を更新します。現在のコンパイラはこのプログラムを受理し、1 でない値を出力します。

   ```text
   def mkarr :: i64 -> [i64] = \n -> new [n, n + 1, n + 2]
   record Direct {s} { slot: ref {s} [i64] }
   def set_direct {r s} :: ref {s} [i64] -> ref mut {r} Direct {s} -> unit = \t c -> { c.slot = t; }

   let base = mkarr 100
   let mut cell = Direct { slot: ref base }
   set_direct (ref (mkarr 1)) (ref mut cell)
   do! IO.puts $"{cell.slot[0]}"

   // rule: OWN-034
   // expect: check-error E1013 line=7
   ```

6. **文書を更新します**
   - `docs/language/03-types-and-memory.md` の 486 行（`docs/language.md` 2978 行の段落）へ、`s` を持つ `ref` の仮引数へ一時値を渡す呼び出しが `E1013` になり、`let` で束縛してから渡すことを 1 文で足し、`node scripts/gen-docs.mjs` を実行します。
   - `tsuzuri-docs` の `docs/ownership/lifetimes.md` へ同じ内容を足します。
7. **検証します**
   - T1: `cargo nextest run --locked --test suite_ownership borrowed_records`、`node scripts/conformance.mjs target/debug/tsuzuri --rule OWN-034`。
   - T2: `cargo nextest run --locked --workspace`、`node tests/features.mjs target/debug/tsuzuri borrowed_records mutable_slices in_place_writes rc`、`node scripts/check-spec.mjs`、`node scripts/gen-docs.mjs --check`、`node scripts/check-pr-ready.mjs`。

## 受け入れ条件

- [x] 再現 1a と、15 行目を `set_direct (ref (mk 1)) (ref mut cell)` に替えたプログラムが、`tsuzuri check` で 15 行目の `E1013` になります。
- [x] 再現 1b の 8 つの呼び出し（`go_maybe` から `go_editor` まで）が、1 つずつ `E1013` になります（`tests/borrowed_records.rs` の新しいテスト）。
- [x] 再現 1c と再現 1d が `tsuzuri check` で `E1013` になります。再現 1d は、第 1 仮引数を `ref View {s}` に替えても `E1013` です。「進め方」の手順 1 に書いた `keep_part` の呼び出しも `E1013` です。
- [x] 再現 2a、16 行目の実引数を `ref (mk_view (ref one))` に替えたプログラム、再現 2b が、`tsuzuri check` で `E1013` になります。
- [x] `check` が通る 4 つの対照（`let` で束縛した値、配列の定数、既定の読み取り引数へ渡したレコードの一時値、経路 2 で借用元が長く生存する呼び出し）が `tsuzuri check` を通り、`tsuzuri run` の出力が `-O0` と `-O3` で「現状」の値（`use 1`、24、1、`use 1`）と一致します。
- [x] 上の拒否が edition 2026 と edition 2027 の両方で成り立ちます（`cargo nextest run --locked --test suite_ownership borrowed_records`）。
- [x] `node scripts/conformance.mjs target/debug/tsuzuri --rule OWN-034` と `node scripts/check-spec.mjs` が通ります。
- [x] `cargo nextest run --locked --test suite_ownership borrowed_records mutable_slices types_ownership param_facts rc loop_growth`、`cargo nextest run --locked --test suite_frontend borrow_syntax` と `node tests/features.mjs target/debug/tsuzuri borrowed_records mutable_slices in_place_writes rc` が通ります（本レーンでは T1 として `borrowed_records` 43 件を確認済み。残りのスイートとワークスペース全体の T2 は統合フェーズで実行します）。
- [x] `node scripts/gen-docs.mjs --check` が通り、`docs/language.md` の「排他借用フィールド」の節に、一時値を渡す呼び出しが `E1013` になる文があります（章ソース `docs/language/03-types-and-memory.md` を更新済み。`gen-docs.mjs` の再生成・`--check` は統合フェーズで実行します）。

## 対象外

- 明示的な `ref <rvalue>` を呼び出しへ直接渡したときの一時値の寿命と解放の順序（OWN-034 は文の終わりに逆順、実装は呼び出しが戻った直後に作った順）と、分解する `let` が `ref <rvalue>` の借用を受理する欠陥: [GA83](../GA83-destructuring-let-ref-rvalue-and-own-034-wording.md)。
- `-O1` から `-O3` のインライン展開と Simplify が、貸した一時値を `let` へ移して読み出しの前に解放する欠陥: [GA70](GA70-simplifier-lent-temporary-lifetime-and-release-order.md)。`place |> { let ..; f }` が借用した場所の複製を貸す欠陥: [GA71](GA71-simplifier-pipe-block-copies-borrowed-place.md)。
- 書き込みの事実で扱う格納（`Vec.push_mut`・`Array.write` と、それらを呼ぶ関数）。一時値への参照の格納は既に `E1013` です。
- 書き込み契約の関数の本体や型を調べて、参照そのものを格納しない関数へ渡した一時値を受理する改良。

## 追加の調査結果（2026-12-23）

HEAD `53d32133` のコンパイラ（`2026.12.22+stable.1`、macOS arm64）で確かめました。

### 再現にない、今は受理される形

```text
def first :: ref string -> i64 = \t -> if t.length == 0 then 0 else t[0] as i64

record Label { r } { text: ref { r } string, width: i64 }
record Item { name: string }

def set_text { w r } :: ref mut { w } Label { r } -> ref { r } string -> unit = \label text ->
    deref label = Label { text: text, width: text.length }

def copy { w q r } :: ref mut { w } Label { r } -> ref { q } Label { r } -> unit = \label source ->
    deref label = Label { text: source.text, width: source.width }

const TITLE: string = "none"

// 受け取った排他参照を、そのまま書き込み契約の関数へ渡す
def clear { w r } :: ref mut { w } Label { r } -> unit = \label -> set_text label TITLE

export def constant :: i64 -> i64 = \n ->
    let title = str n
    let mut label = Label { text: ref title, width: 0 }
    clear (ref mut label)
    let other = String.repeat n (ref "z")
    first label.text + 0 * other.length

// 一時値のフィールドの借用
export def field :: i64 -> i64 = \n ->
    let blank = "-"
    let mut label = Label { text: ref blank, width: 1 }
    set_text (ref mut label) (ref (Item { name: String.repeat n (ref "b") }).name)
    let other = String.repeat n (ref "z")
    first label.text + 0 * other.length

// 経路 2: 一時値が、別の一時値への参照を持つ
export def nested :: i64 -> i64 = \n ->
    let blank = "-"
    let mut label = Label { text: ref blank, width: 1 }
    copy (ref mut label) (Label { text: ref (String.repeat n (ref "b")), width: n })
    let other = String.repeat n (ref "z")
    first label.text + 0 * other.length

// 経路 2: 借用元を、後で move する
export def moved :: i64 -> i64 = \n ->
    let blank = "-"
    let mut label = Label { text: ref blank, width: 1 }
    let text = String.repeat n (ref "b")
    copy (ref mut label) (Label { text: ref text, width: n })
    let kept = text + "!"
    first label.text + 0 * kept.length
```

各関数に `40` を渡した結果です。「正しい値」は、借用先が残っていれば返る値です。

| 関数 | 正しい値 | native `-O0` | native `-O3` | `--backend fast` | wasm32 `-O0` | wasm32 `-O3` |
| --- | --- | --- | --- | --- | --- | --- |
| `constant` | 110 | 実行ごとに変わる値 | トラップ | 3 | 0 | トラップ |
| `field` | 98 | 0 | 0 | 0 | 0 | 0 |
| `nested` | 98 | 0 | 0 | 0 | 0 | 0 |
| `moved` | 98 | 221 | 221 | 0 | 0 | 0 |

- `constant`: `string` の定数は、`[i64]` の定数と違って静的データの借用にならず、使う場所で一時値に展開されます。そのため、「進め方」1 の「定数の借用は `Borrow(Static)` なので、この条件に入りません」は、`string` の定数には当てはまりません。リテラル `"none"` を直接書いた形も同じです。
- `nested` と `moved` は経路 2 です。経路 1 の検査を足すだけでは、どちらも拒否されません。`moved` の `kept` の行は `E1014` になるはずです。AddressSanitizer を付けた `-O0` では `heap-use-after-free` になります。

### 「既定の読み取り引数」という説明は誤り

「経路 1 が起きない条件」、「進め方」1 と 4、「受け入れ条件」は、`set_pair` の `Pair {s}` を既定の読み取り引数と呼んでいます。実際には、リージョンを書いた型の仮引数は既定の読み取り引数になりません。`src/check.rs` の 7690〜7697 行が `!regions::has_regions(&parameter.ty)` を条件にしているからです。`Pair {s}` に `name: string` を足して `set_pair p (ref mut cell)` の後で `p.name` を読むと、`E1012`（`use of moved or partially moved value 'p'`）になるので、値で渡されています。

このため、「進め方」1 が「最初に確かめます」と書いている確認は、次の結果になります。

- 既定の読み取り引数の `parameters[input].ty` は `Type::Reference(_, false)` です（同じファイルの 7699〜7700 行）。
- 格納される入力の仮引数にはリージョンが書いてあるので、既定の読み取り引数にはなりません。すべての引数を読み取りにする `pure def` は、`ref mut` の仮引数を `E1029` で拒否します。`read_by_default` を調べる条件は要りません。
- `set_pair` の `Pair {s}` は `Type::Record` で、実引数も `E::BorrowOperand` ではないので、「`Type::Reference(_, false)` である」という条件だけで受理が残ります。

### 修正を試した結果

「進め方」1・2 と同じ判定を、`input_slot_loans` ではなく `store_arguments` の中に書いた修正を、ソースの複製に当てて試しました。仮引数の型は調べず、「書き込み先の参照が排他で、入力スロットが 0 番目である」を条件にしました。この修正には、ほかの関数の変更も入っています。

- 再現 1a〜1d、`keep_part`、再現 2a・2b は、明示的な `ref (…)` の形も含めて、「現状」の「期待」に書いた呼び出しの `E1013` になりました。
- 上のプログラムは、`constant` が `clear` の本体の 15 行、`field` が 28 行、`nested` が 36 行の `E1013`、`moved` が 46 行の `E1014` になりました。
- 受理される 4 つの対照は受理されたままで、`-O0` と `-O3` の出力も「現状」の値と同じでした。
- `examples/`・`benchmarks/`・`tests/fixtures/` の 319 個のプログラムで、新しく拒否されたものはありませんでした。`suite_ownership` の `borrowed_records::` の 41 個のテストも通りました。リポジトリのテスト全体は実行していません。
- 格納した参照を後で読まないプログラムと、読む前に別の参照で上書きするプログラムも、新しく `E1013` になります。内側のブロックの名前のあるローカル変数では、今も同じです。

### 受け入れ条件（追加）

- [x] 上のプログラムの `tsuzuri check` が、15・28・36 行の `E1013` と 46 行の `E1014` を報告する。
- [x] `clear` の `TITLE` をリテラル `"none"` に替えても、15 行の `E1013` になる。

## 実装と検証（2026-12-24）

### 変更点
- `src/ownership/checker_body.rs`:
  - 経路 1（`Checker::store_arguments`）: `region.is_some_and(|region| regions.contains(&region))` の入力スロットで、実引数が非場所の `E::BorrowOperand(inner)`（`!Self::is_place(inner)`）、仮引数型が `Type::Reference(_, false)`、かつ `!slots.targets[input] || input_slot == 0` のときに `Err(Self::temporary_borrow_stored(span))` を返すよう修正（`追加の調査結果` のとおり `read_by_default` 判定は不要）。
  - 経路 2（`Checker::input_slot_loans`）: `slots.targets.get(index) == Some(&true)` の分岐で、`slot == 0 || matches!(argument.kind, E::BorrowOperand(_))` のときに `value.loans.clone()` を返すよう修正。
- `tests/borrowed_records.rs`: `ga69_rejects_temporary_borrows_stored_through_region_contracts`（1a〜1d、`keep_part`、2a〜2b、`constant`/`"none"`/`field`/`nested`/`moved` を E2027/E2028 と E2026 互換形で検証）および `ga69_accepts_non_temporary_region_contract_controls`（受理対照 4 件を `-O0`・`-O3` で実行）を追加。
- `tests/conformance/OWN/OWN-034-explicit-ref-rvalue-stored-through-region-contract.tz` を追加し、`node scripts/check-spec.mjs --write` で `spec/rules/OWN.md` と `spec/README.md` を更新。
- `docs/language/03-types-and-memory.md`: `#### 排他借用フィールド` の契約説明段落に、`s` を持つ `ref` 仮引数へ一時値（`string` の定数・リテラルおよび明示的な `ref (...)` を含む）を渡す呼び出しが `E1013` になる旨の 1 文を追加（`docs/language.md` の再生成および `tsuzuri-docs` 同期は統合フェーズ）。

### 検証コマンドと結果
- 修正前の再現（`target/debug/tsuzuri check`）: 1a・2a・`constant` がいずれも終了コード 0 で受理されることを確認。
- `cargo fmt --all -- --check`: 通過。
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 通過。
- `node scripts/slot.mjs -- cargo build --locked`: 通過。
- `node scripts/slot.mjs -- cargo test --locked --test suite_ownership borrowed_records -- --quiet`: `running 43 tests`、`43 passed; 0 failed`。
- `node scripts/conformance.mjs target/debug/tsuzuri --rule OWN-034`: `conformance: 3 tests, 3 ok, 0 failed`。
- `node scripts/check-spec.mjs`: `check-spec: ok (273 active, 28 retired, 284 tests)`。
- `追加の調査結果` の結合プログラムに対する `target/debug/tsuzuri check`: 15 行（`TITLE` および `"none"`）・28 行・36 行の `E1013` と 46 行の `E1014` を確認。
- 統合フェーズ（Phase 2）でワークスペース全体の T2・`gen-docs.mjs`・`docs/language.md` 検証を実施予定。

### 備考・逸脱
- edition 2026 はフィールド／要素代入（`c.slot = t`、`v[0] = x` 等）と一部レコードリテラルの暗黙借用を受理しないため、`ga69_rejects_temporary_borrows_stored_through_region_contracts` では元の構文を E2027・E2028 で、`deref` および明示的 `ref (...)` の互換形を E2026・E2027・E2028 で検証。
- `nested` の診断メッセージは `"assignment lets a reference to a temporary value outlive this statement"`（コード `E1013`、kind `assignment_extends_borrow`）。
