# GD20: 参照先の借用をほかの変数に残した後で、排他参照を持つレコードを関数に渡しても拒否されず、残した借用が解放後の配列を読む

| 項目 | 内容 |
| --- | --- |
| ID | GD20 |
| 分類 | 不具合（メモリ安全性。借用検査が、排他参照を値として渡すときに、残っている共有の借用を調べる条件の抜け） |
| 優先度 | P1（排他参照をフィールドに持つレコードを使う安全なコードが検査を通り、既定の設定で解放後の使用になる。参照先の一部の借用を先にどこかへ残していなければ起きない） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 関連 | A31・A47・G88 |
| 親 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様どおりに拒否する修正で、言語の意味も文書の約束も変えない） |
| 影響 | 排他参照を持つレコード、`let mut` の排他参照、排他参照を選ぶ `if` を関数の引数に書くコード。検査の誤りなので、native と wasm32 のすべての最適化レベルと `--backend fast` で起きる |
| 主な影響ファイル | `src/ownership/checker_body.rs`（`eval_call`、`eval_piped_arguments`、`E::Binary` のパイプライン、`reborrows_stored_exclusive`、`shared_borrow_of_exclusive`、`apply_facts_once`、新しい `exclusive_argument`）, `tests/mutable_slices.rs`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

再現プログラム（`Main.tz`）です。

```text
record Doc { prices: [i64], rev: i64 }
record Cursor { r } { doc: ref mut { r } Doc, at: i64 }

def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

// `doc.prices[0]` の借用を `seen` に書き込む
def note :: ref mut Doc -> ref mut [ref i64..] -> unit = \doc seen -> Array.write 0 (ref doc.prices[0]) seen

// `c` が持つ参照の先の `prices` を空にし、古い配列を解放する
def finish :: own Cursor -> unit = \c -> c.doc.prices = []

def main :: unit -> i32 = \() ->
    let mut doc = Doc { prices: numbers 10, rev: 0 }
    let zero = 0i64
    let mut seen = [ref zero]
    let c = Cursor { doc: ref mut doc, at: 0 }
    note c.doc (ref mut seen[0..])
    finish c
    let other = numbers 900
    do! IO.puts $"{deref seen[0]} {other.length}"
    0
```

- 実際の結果: `tsuzuri check` は受理します。`tsuzuri run` は、既定・`-O0`・`-O3`・`--backend fast` のどれでも `900 20` を表示します。`seen[0]` は、解放された `doc.prices` の場所に作られた `other` の先頭を読んでいます。
- 期待する結果と根拠: `finish c` が `E1014` になるはずです。`docs/language/03-types-and-memory.md` は、次のように定めています。
  - 「呼び出し引数の暗黙の借用」: 「貸し出された再借用参照が生存している期間中は、元の排他参照自身を直接使用したり他の場所へ move したりすることはできません。」
  - 「排他借用フィールド」: 「排他的な再借用が生存している間は、同じ参照先への別経路のアクセス、レコード（またはそれを含む外側のレコード等）全体の借用（`ref mut counter`・`ref counter`・暗黙の共有借用）、およびレコードの move が拒否され（`E1014`。」
- 対照: `finish c` を `c.doc.prices = []` に替えると、同じ行の 5 列で正しく `E1014` になります。排他参照を `let r = ref mut doc` に束縛し、`note r …` の後で `wipe r`（`def wipe :: ref mut Doc -> unit`）を呼ぶ形も拒否されます。
- 原因: 借用が残ることは記録されています。`note` の呼び出しで、`seen` は `doc.prices[0]` の共有の借用を持ちます。見落とすのは、`c` を渡す所の検査です。
  - 残した借用は、`shared_copy`（`src/ownership/checker_body.rs` の 4830〜4873 行）が作る複製で、親の借用（`parents`）を持ちません。コメント（4820〜4829 行）は「a later access through the variable that reaches the copied place conflicts with the copy itself」を理由にしています。変数を通して参照先に触れれば、複製とぶつかるので拒否される、という前提です。
  - `wipe r` は、型検査が `wipe (ref mut (deref r))` に直すので、参照先への排他のアクセスとして検査され、この前提が成り立ちます。
  - `finish c` は、`c` の move です。move の検査 `moved_while_reborrowed`（1515〜1536 行。7246 行から呼ばれます）は、move する値の借用を **親に持つ** 借用だけを探します。複製は親を持たないので見つからず、`finish` は、受け取った参照を通して自由に書き込めます。
  - `ref mut c` の検査（`check_reborrowed_holder` が使う `reborrows_stored_exclusive`、2106〜2118 行）も、親だけを調べるので、同じように見落とします。

### 同じ原因のほかの形

「現状」の `finish c` の行を次のように替えても、受理されて `900 20` を表示します。

| 替え方 | 渡すもの |
| --- | --- |
| `c \|> finish` | パイプラインの左辺 |
| `1 \|> finish c`（`def finish :: own Cursor -> i64 -> unit = \c _n -> …`） | パイプラインの右辺の引数 |
| `let f = finish` と `f c` | 関数値の引数 |
| `(finish >> (\() -> ())) c` | 合成した関数の引数 |
| `finish (Cursor { doc: c.doc, at: 1 })` | 参照を入れ直したレコード |
| `finish2 (c, 1)`（`def finish2 :: own (Cursor * i64) -> unit = \pair -> match pair with \| (c, _) -> finish c` と空行を `main` の前に足す） | 参照を持つタプル |
| `let mut c = …` と `finish (ref mut c)`、または `finish c`（`def finish :: ref mut Cursor -> unit`） | レコードの排他の借用 |

レコードを使わなくても、排他参照を `let mut` に束縛し、引数に `if` を書くと起きます（`900 20`）。`match` でも同じです。`let r = …` にすると、残した借用が親を持つので、`E1014`（`cannot move an exclusive reference while it is reborrowed`）になります。

```text
record Doc { prices: [i64], rev: i64 }

def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

// `doc.prices[0]` の借用を `seen` に書き込む
def note :: ref mut Doc -> ref mut [ref i64..] -> unit = \doc seen -> Array.write 0 (ref doc.prices[0]) seen

// `doc.prices` を空にし、古い配列を解放する
def wipe :: ref mut Doc -> unit = \doc -> doc.prices = []

def main :: unit -> i32 = \() ->
    let mut doc = Doc { prices: numbers 10, rev: 0 }
    let zero = 0i64
    let mut seen = [ref zero]
    let mut r = ref mut doc
    note r (ref mut seen[0..])
    wipe (if seen.length > 0 then r else r)
    let other = numbers 900
    do! IO.puts $"{deref seen[0]} {other.length}"
    0
```

借用を、参照先の値そのものの中に残す形もあります。`watch` は、`page.prices[0]` の借用を持つ関数を `page.cell` に入れます。次のプログラムは `900` を表示します。この形では、`let r` でも起きます。

```text
record Page { cell: Mutex<[unit -> i64]>, prices: [i64] }

def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

def zero :: unit -> i64 = \() -> 0

// `page.prices[0]` の借用を持つ関数を、同じ `page` の `cell` に入れる
def watch :: ref mut Page -> unit = \page ->
    let first = ref page.prices[0]
    Mutex.with_lock (ref page.cell) (\slot -> Array.write 0 (\() -> deref first) slot)

def flush :: ref mut Page -> i64 = \page ->
    page.prices = []
    let other = numbers 900
    Mutex.with_lock (ref page.cell) (\slot -> slot[0] ()) + 0 * other[0]

def main :: unit -> i32 = \() ->
    let mut page = Page { cell: Mutex.create [zero], prices: numbers 10 }
    let r = ref mut page
    watch r
    do! IO.puts $"{flush (if r.prices.length > 0 then r else r)}"
    0
```

別の関数がレコードを受け取り、借用を残してから返す形では、残した借用の記録も誤っています。次のプログラムは `900 20` を表示します。

```text
record Doc { prices: [i64], rev: i64 }
record Cursor { r } { doc: ref mut { r } Doc, at: i64 }

def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

// `doc.prices[0]` の借用を `seen` に書き込む
def note :: ref mut Doc -> ref mut [ref i64..] -> unit = \doc seen -> Array.write 0 (ref doc.prices[0]) seen

def noted { r } :: own Cursor { r } -> ref mut [ref { r } i64..] -> Cursor { r } = \c seen -> { note c.doc seen; c }

// `c` が持つ参照の先の `prices` を空にし、古い配列を解放する
def finish :: own Cursor -> unit = \c -> c.doc.prices = []

def main :: unit -> i32 = \() ->
    let mut doc = Doc { prices: numbers 10, rev: 0 }
    let zero = 0i64
    let mut seen = [ref zero]
    let c = noted (Cursor { doc: ref mut doc, at: 0 }) (ref mut seen[0..])
    finish c
    let other = numbers 900
    do! IO.puts $"{deref seen[0]} {other.length}"
    0
```

`noted` は `c` を値で受け取るので、`note c.doc seen` が残す共有の借用を、`shared_borrow_of_exclusive`（4812 行）が「排他参照の先の共有の借用」と見なしません（引数の型が `ref mut` のときだけ真）。
そのため、呼び出し元は、`seen` に共有の複製ではなく `doc` の排他の借用そのものを入れます。同じ借用が `c` にもあるので、`c` を通した書き込みとぶつかりません。`finish c` を `c.doc.prices = []` に替えた形も、受理されて `900 20` を表示します。

「現状」・`if`・`cell` の形を AddressSanitizer を付けて `-O0` と `-O3` でビルドすると、どれも `heap-use-after-free` になります。wasm32 の `-O0` と `-O3` では 900 を返します。

### 見つけ方

拒否されるプログラムの排他参照を、同じ意味の別の書き方（`if`、`match`、レコードのフィールド）に替えて、判定が変わるものを探しました。
その後、参照の持ち方 6 種類、借用を残す場所 2 種類、残す部分 3 種類、後の使い方 16 種類の組み合わせ 318 個を Lean 4 で列挙しました。今の規則は 148 個を受理し、そのうち 123 個が誤りです。誤りは、残した借用が親を持たず、後の使い方が move かレコードの借用のものと、ちょうど一致します。
実際のコンパイラの判定も 318 個すべてで一致し、123 個は実行で、AddressSanitizer の `heap-use-after-free`（74 個）か誤った値（49 個）になりました。
反例の核だけを取り出したモデルと、直した規則の証明は、[GD20-appendix-model.md](GD20-appendix-model.md) にあります。

## 進め方

1. **排他の借用を持つ引数を、`ref mut (deref r)` と同じアクセスとして検査する**。新しい `exclusive_argument` を作り、引数の値を `held` に入れる直前に呼びます。呼ぶ場所は、`eval_call`（10242 行）、`eval_piped_arguments`（132 行）、`E::Binary` のパイプラインの左辺（11474〜11600 行）の 3 つです。
   - 引数を渡した先が読むだけかどうかは、区別しません。`wipe r` も、`wipe` の本体によらず、参照先全体への排他のアクセスとして検査されるからです。
   - 引数の値が直接持つ排他の借用（`mutable` で、`Value::through` に入っていないもの）と場所が重なる、生きている共有の借用があれば、引数の位置の `E1014`（`conflict`）にします。
   - 引数の値の中身（`Value::through`）が持つ借用と、`Copy` の型のビュー（`Loan::view`）は、`access_except` と同じように除きます。`E::BorrowOperand` は、値を読むだけなので除きます。
   - 試した修正では、`m[1..] += ref m[..^1]`（`tests/index_class.rs` の 1599 行のプログラム）の `E1014` が、同じ 4 行 5 列に 2 回表示されました。1 つ目は `m`（5〜6 列）、2 つ目は `m[1..]`（5〜11 列）を指します。同じ場所の 2 回目を省く今の記録（`reported`。場所の根で比べる）でも、同じ開始位置の `E1014` を 1 つにまとめる方法でも、2 つ目は消えませんでした。2 つ目を出す所を突き止めて、今と同じ 1 回にします。
2. **`ref mut c` も同じ条件にする**。`reborrows_stored_exclusive` を、共有の借用については、親でなくても、レコードが持つ排他の借用と場所が重なれば真にします。
3. **値で受け取ったレコードを通して残した借用を、共有の借用として記録する**。`shared_borrow_of_exclusive` を、引数の型が `holds_exclusive_record`（`src/check.rs` の 1184 行）のときも真にします。`apply_facts_once` で `shared_only` の格納を `shared_copy` にする条件（`fresh_exclusive`）にも、呼び出し先の引数がその型のときを足します。
4. 使わない案と理由です。
   - `moved_while_reborrowed` で場所の重なりを調べる案は、使いません。試したところ、`def watched :: ref mut Page -> ref mut Page = \page -> { watch page; page }` のように、受け取った参照を返す正しい関数が拒否されました。返した後のアクセスは、呼び出し元が事実（A31）を使って検査するので、返す所で拒否する必要がありません。
   - 複製に親を付ける案は、使いません。変数を通して借りた値の全体が、複製が生きている間ずっと借用中になり、`doc.rev` のような、残していない部分を読めなくなります（`shared_copy` のコメントが説明している理由です）。
5. 回帰テストを `tests/mutable_slices.rs` に足します。`rejects_at` で「現状」と「同じ原因のほかの形」のプログラムの位置を、`accepts_in_both` で受け入れ条件の正しいプログラムを確かめます。
6. `docs/architecture/04-ownership-and-lowering.md` の A31 の説明（借用の複製の段落）に、引数として渡す排他参照の検査を書き足し、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は、今の文のとおりになるので変えません。
7. 上の修正を、GD21・GD22・GD23・GD24 の修正と一緒にソースの複製に当てて、次のことを確かめました。
   - 受け入れ条件の誤ったプログラムはどれも、条件に書いた位置のエラーになり、正しいプログラムは受理されます。このチケットの修正だけを有効にしても、結果は同じです。
   - `examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` 303 個で、判定も診断も変わりません。`tests/` のソースから取り出したプログラム 1,348 個でも、判定は変わりません。診断が変わるのは、1 に書いた `m[1..] += ref m[..^1]` の 1 個だけです。
   - `cargo test --test suite_ownership` の 487 個のテストが通ります（5 つを合わせた修正での結果です。1 つずつでは実行していません）。
   - `tests/fixtures/` と `examples/` の 5 個のプログラムで、`tsuzuri check` が実行する命令数の増加は 1% 未満です。

## 受け入れ条件

- [x] 「現状」のプログラムの `tsuzuri check` が、18 行 12 列（`finish c` の `c`）の `E1014` で失敗する。
- [x] 表の替え方が、渡す値の位置の `E1014` で失敗する。`c |> finish` は 18 行 5 列、`1 |> finish c` は 18 行 17 列、`f c` は 19 行 7 列、`finish >> …` は 18 行 29 列、`finish2 (c, 1)` は 20 行 13 列、レコードを作り直す形と `finish (ref mut c)`・`finish c` は 18 行 12 列。
- [x] `if` のプログラムが 17 行 10 列、`cell` のプログラムが 21 行 26 列、`noted` のプログラムが 19 行 12 列の `E1014` で失敗する。`noted` のプログラムの `finish c` を `c.doc.prices = []` に替えた形は、19 行 5 列の `E1014` で失敗する。
- [x] 次の正しいプログラムは、今と同じように受理され、`-O0` と `-O3` で正しい値を表示する。
  - 「現状」の `finish` を `own Cursor -> i64 = \c -> { c.doc.prices = []; c.at }` に、`finish c` を `let at = finish c` に替え、`seen` を読まずに `at` と `other.length` を表示する（`0 20`）
  - `noted` のプログラムの `finish c` を `let at = c.at` に替え、`deref seen[0]` と `other.length + at` を表示する（`10 20`）
  - `watched`（進め方の 4）を呼んだ後で `Mutex.with_lock (ref page.cell) (\slot -> slot[0] ())` を表示する（`10`）
- [ ] `examples/`・`benchmarks/`・`tests/fixtures/` のすべての `Main.tz` で、`tsuzuri check` の終了コードと診断が修正の前後で変わらない。（Phase 2 統合時に確認）
- [x] `m[1..] += ref m[..^1]` のプログラム（`tests/index_class.rs` の 1599 行）の `E1014` は、今と同じく 1 回だけ表示される。
- [ ] `cargo nextest run --locked --test suite_ownership` が通る。（T1 で `mutable_slices` 23 件通過。全件は Phase 2 統合時に確認）

## 対象外

- `seen[0]` を最後に読んだ後でも、`c` を渡すまで `seen` が借用を持ち続けると見なし、正しいプログラムを拒否すること。今と同じ判定にする。
- 本体が見えない関数値や、ローカル変数を通した書き込みで、借用が残ること自体を記録しない誤り。GD21・GD22 で直す。
- 残した借用が生きている間に、参照先を書き換えない関数へ `c` を渡す正しいプログラム。例えば、「現状」の `finish` を `own Cursor -> i64 = \c -> c.at` に、`finish c` を `let at = finish c` に替えた形は、今は受理されて `10 20` を表示しますが、修正の後は 18 行 21 列の `E1014` になります。`ref mut Doc` を取る関数の呼び出しは、今も同じ理由で拒否されます。`c.at` のような、参照先に触れない読み取りと、`ref Cursor` を取る関数の呼び出しは、受理されたままです。

## 実装と検証（2026-12-25）

- 実装:
  - `src/ownership/checker_body.rs`:
    - `exclusive_argument` を追加し、`eval_piped_arguments`・`eval_call`・パイプライン（`BinaryOp::Pipe`）で引数を `held` へ積む直前に、値が直接持つ排他借用（`!through` かつ `mutable` かつ `!reserved_loans`）と重なる生存中の共有借用（`Copy` ビューを除く）を `E1014`（`borrow_conflict`）で拒否。
    - `reborrows_stored_exclusive` で共有借用については `parents` の有無を問わず `stored_exclusive` との重なりで判定。
    - `shared_borrow_of_exclusive` と `apply_facts_once` の `by_value_exclusive` で、`holds_exclusive_record` 型のパラメータも排他参照と同様に共有の複製（`shared_copy`）へ変換。
    - `m[1..] += ref m[..^1]` の 2 回目の `E1014` は、降格後の `AddAssign.add_assign rhs (ref mut $compound.win.0)` で `check_reborrowed_holder`（および `reserved_groups`）が `$compound.win.0`（`m[1..]`）に対して同じ `borrowed_here` を報告していたため、`borrow_conflict_reported` 補助関数で包含する既存 `borrow_conflict`（同一 `BorrowedHere` スパン）を抑制。
  - `docs/architecture/04-ownership-and-lowering.md`: `shared_copy` の段落に排他借用を引数で渡す際の検査を追記。
  - `tests/mutable_slices.rs`: `gd20_exclusive_arguments_and_holders_conflict_with_kept_shared_borrows` を追加（拒否 12 件・受理 3 件の Edition 2027/2028 検査、`m[1..] += ref m[..^1]` の `error[E1014]` が 1 回のみであることの確認）。
- 検証（T0/T1）:
  - `cargo fmt --all -- --check`: 成功
  - `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 成功
  - `node scripts/slot.mjs -- cargo test --locked --test suite_ownership -- mutable_slices`: `23 passed; 0 failed`
  - `./target/debug/tsuzuri run -O0 / -O3` で受け入れ条件の正しいプログラム 3 件を実行: それぞれ `0 20` / `10 20` / `10`
- 備考:
  - 言語仕様書・`tsuzuri-docs` は既存記述と整合するため変更不要。
  - 統合時の全ワークスペース検証（`suite_ownership` 全件・`examples/`/`benchmarks/`/`tests/fixtures/` の `Main.tz` 比較・`gen-docs.mjs`）は Phase 2 統合時に実施。
- 変更ファイル: `src/ownership/checker_body.rs`, `docs/architecture/04-ownership-and-lowering.md`, `tests/mutable_slices.rs`, `_features/_completed/GD20-moved-exclusive-reference-skips-kept-borrow.md`, `_features/_completed/GD20-appendix-model.md`。
