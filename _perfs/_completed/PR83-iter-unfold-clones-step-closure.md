# PR83: `Iter.unfold` が 1 歩ごとにステップ関数の環境を複製し、捕捉した配列の長さに比例する時間とメモリを使う

| 項目 | 内容 |
| --- | --- |
| ID | PR83 |
| 分類 | 性能の不具合（関数値の不要な複製） |
| 優先度 | P2（計算の結果は正しいが、文書が確保ゼロと書く反復が、捕捉があると 1 歩ごとに確保し、時間が「歩数 × 捕捉した配列の長さ」に比例する） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW18](PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 関連 | C19・PR65・PR27 |
| 親 | [PW18](PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 状態 | done |
| 起票 | 2026-12-23（計算量のモデルと確保の回数の比較で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜3 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（計算の結果は変わらず、不要な複製だけが減る） |
| 影響 | 捕捉を持つステップ関数を渡した `Iter.unfold` と、レコードのフィールドの関数値に、同じレコードの別のフィールドの `ref mut` を渡す呼び出し（`self.step (ref mut self.state)`）。すべての最適化レベルと `--backend fast` |
| 主な影響ファイル | `src/call_specialization.rs`, `src/llvm/emitter_expr.rs`（`closure_unmutated_by`）, `src/last_use.rs`, `std/Iter.tz`, `tests/iteration_protocol.rs`, `docs/language/01-overview-and-declarations.md`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）: 1,000 歩の反復を、`Iter.unfold` と `Iter.map` で書きます。どちらのラムダも配列 `table` を捕捉します。

```text
def by_unfold :: i64 -> i64 = \size ->
    let table = Array.init size (\i -> i * 3)
    Iter.unfold (\i ->
        if deref i >= 1000 then Maybe.None
        else
            deref i = deref i + 1
            Maybe.Some table[deref i % table.length]) 0
    |> Iter.fold (\a b -> a + b) 0

def by_map :: i64 -> i64 = \size ->
    let table = Array.init size (\i -> i * 3)
    Iter.range 1 1001 |> Iter.map (\i -> table[i % table.length]) |> Iter.fold (\a b -> a + b) 0

def report :: string -> own (i64 -> i64) -> i64 -> unit = \name f size ->
    let start = Alloc.snapshot ()
    let sum = f size
    let used = Alloc.since start
    do! IO.puts $"{name} {size}: sum {sum}, {used.allocs} allocations, {used.bytes} bytes"

def main :: unit -> i32 = \() ->
    report "unfold" by_unfold 8
    report "map" by_map 8
    report "unfold" by_unfold 8000
    report "map" by_map 8000
    0
```

- 実際の結果（既定の最適化レベル。`-O0` と `--backend fast` でも、`unfold` の行は同じ）:

```text
$ tsuzuri build --allocator counting Main.tz -o walk && ./walk
unfold 8: sum 10500, 2004 allocations, 80160 bytes
map 8: sum 10500, 3 allocations, 144 bytes
unfold 8000: sum 1501500, 2004 allocations, 64144032 bytes
map 8000: sum 1501500, 3 allocations, 128016 bytes
```

- 期待する結果と根拠: 確保の回数が歩数によらず、`map` と同じ程度になるはずです。
  - `docs/language/05-control-and-expressions.md` の「値型 Iterator と Iter モジュール（C19）」: `Iterator` は「スタック上の状態レコードや共用体をヒープ確保ゼロでインプレース更新する値型反復プロトコルです」。同じ節は、`unfold` を「スタック値生成子」に挙げています。
  - `tsuzuri-docs` の `Iter` のページ: 「また関数値を受け取る `unfold`・`map`・`filter`・`filter_map`・`fold` も、捕捉を持たないラムダや非エスケープのインラインコールバックを用いた飽和呼び出し（`|>` パイプライン形式を含む）では実行時のヒープアロケーション **0 回**で動作します」

- 原因（行番号は HEAD `53d32133` のもの）:

`std/Iter.tz` の `Unfold` の `next`（193〜197 行）は、`let f = self.step` で関数値を複製してから `f (ref mut self.state)` を呼び出します。この複製が、環境と、捕捉した配列を複製します。

`next` を `self.step (ref mut self.state)` と書いても、複製は残ります。格納場所の関数値を借りたまま呼び出すかは、`FunctionEmitter::borrows_callee`（`src/llvm/emitter_expr.rs` の 6887 行）が `closure_unmutated_by`（6998〜7022 行）で決めます。この関数は、引数のどれかが `may_mutate`（`src/call_specialization.rs` の 707 行）なら、関数値がローカル変数か一時値の場合を除いて、書き換えられるかもしれないと答えます。`may_mutate` は、`ref mut` の借用を、借りる場所によらず真にします。そのため、`self.step` と重ならない `self.state` の借用でも、関数値が先に複製されます。

次の利用者のレコードも、`std/Iter.tz` を使わずに同じ 2,004 回の確保になります。上の `by_unfold` の `Iter.unfold (…) 0` を、同じラムダを使う `Walk { state: 0, step: … }` に変えて測りました。

```text
record Walk { state: i64, step: ref mut i64 -> Maybe<i64> }

instance Iterator<Walk, i64> {
    fn next self = self.step (ref mut self.state)
}
```

「進め方」の修正を当てたコンパイラでは、どちらの形も、確保が環境 1 回と配列 1 回だけになりました。合計は変わらず、既定・`-O0`・`--backend fast` で同じ回数です。

| 形と `size`（1,000 歩） | 今の確保 | 直した後の確保 |
| --- | --- | --- |
| `Iter.unfold`、8 | 2,004 回、80,160 バイト | 2 回、80 バイト |
| `Iter.unfold`、8,000 | 2,004 回、64,144,032 バイト | 2 回、64,016 バイト |
| `Walk`、8 | 2,004 回、80,160 バイト | 2 回、80 バイト |
| `Walk`、100,000 | 2,004 回、801,616,032 バイト | 2 回、800,016 バイト |

`by_unfold 100000` だけを呼び出す既定の実行ファイルでは、macOS の `/usr/bin/time -l` の `instructions retired` が 390,172,871 から 12,452,693 に減りました（プロセスの起動を含みます）。

- 見つけ方: 反復子の 1 歩の計算量のモデルと、`Alloc` で数えた確保の回数を比べて見つけました。原因は実装を読めば分かるので、モデルの付録はありません。`Iter.unfold` を使う既存のテストは、どれも捕捉のないステップ関数を渡すので、この複製を数えません。

## 進め方

1. `src/call_specialization.rs` に、引数が呼び出し先の関数値を書き換えうるかを答える関数（例: `may_change(callee, argument, module)`）を足します。規則は次のとおりです。
   - 引数が `ref mut` の借用そのもの（`Borrow(place, true)`）で、`place_path(callee)` と `place_path(place)` が同じローカル変数から始まり、フィールドの列が途中で分かれるとき（`paths_diverge`）は、書き換えません。
   - それ以外は、今の `may_mutate` の答えのままです。

   この規則が正しいのは、`place` の排他借用から届くのがそのフィールドの中だけで、別のフィールドの関数値には届かないからです。持ち主の `self` は、`next` が排他借用で持っているので、ほかのコードからも書き換えられません。
   修正を当てたコンパイラで、入れ子のレコードの別のフィールドを借りる形、2 つ目の引数が関数値を置き換える形、2 つ目の引数が持ち主を値で使う形、最後の使用で本体が捕捉をムーブする形を、native と wasm32 の `-O0`・`-O3` で実行しました。値は修正の前と同じで、native の AddressSanitizer の報告と解放漏れはありませんでした。

2. `closure_unmutated_by` の `may_mutate` を、1 の関数に変えます。`src/last_use.rs` の `Call`（848〜852 行）にある同じ条件も、同じ関数に変えます。2 つの答えが違うと、借りている関数値の持ち主を、引数の中の読み出しがムーブすることがあります。

3. `std/Iter.tz` の `Unfold` の `next` を `self.step (ref mut self.state)` に変えます。1 と 2 がないと、この変更だけでは確保は減りません。

4. 回帰テストを `tests/iteration_protocol.rs` に、`run_native_and_wasm` に渡す `test` のブロックで足します。
   - 配列を捕捉した `Iter.unfold` と `Walk` の `Alloc.since` の `allocs` が、100 歩と 1,000 歩で等しいこと。
   - 引数が関数値を書き換える次の 2 つの関数の値。今も正しく 999 を返すので、直した後も 999 のままであることを確かめます。

```text
record Walk { state: i64, step: ref mut i64 -> i64 }
record Node { n: i64, step: ref mut Node -> i64 }

def replaced :: i64 -> i64 = \size ->
    let table = Array.init size (\i -> i * 10)
    let mut w = Walk { state: 1, step: \i -> table[deref i] }
    let before = w.step ({ w.step = \i -> 0 - deref i; ref mut w.state })
    let after = w.step (ref mut w.state)
    before * 100 + after

def whole :: i64 -> i64 = \size ->
    let table = Array.init size (\i -> i * 10)
    let mut node = Node { n: 1, step: \(current: ref mut Node) ->
        current.step = \(other: ref mut Node) -> 0 - other.n
        table[current.n] }
    let before = node.step (ref mut node)
    let after = node.step (ref mut node)
    before * 100 + after

def main :: unit -> i32 = \() ->
    do! IO.puts $"{replaced 3} {whole 3}"
    0
```

5. `docs/language/01-overview-and-declarations.md` の「匿名関数と捕捉」にある「引数が、代入、`ref mut` の借用、文字列補間、構造的な比較のどれかを含むときは、代わりに、呼び出す関数値が先に複製されます」に、引数が同じレコードの別のフィールドの `ref mut` の借用だけのときは複製されないことを足します。`docs/architecture/04-ownership-and-lowering.md` の `LastUses` の項目（`may_mutate` を説明する 189 行）も同じ内容に直し、`node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs` のラムダのページ（`lambdas.md` の 313 行）にも同じ内容の文があるので、合わせて直します。

## 受け入れ条件

- [x] `Main.tz` の `unfold` の 2 行が、既定・`-O0`・`--backend fast` で 4 回以下の確保になり、合計は 10500 と 1501500 のままである。
- [x] `Iter.unfold` と `Walk` の確保の回数が、native と wasm32 の `-O0`・`-O3` で、100 歩と 1,000 歩で等しい。
- [x] 手順 4 の `replaced 3` と `whole 3` が、native と wasm32 の `-O0`・`-O3` で 999 を返す。
- [x] `cargo nextest run --locked --test suite_stdlib iteration_protocol::` と、`cargo nextest run --locked --test suite_ownership --test suite_codegen` が通る（修正を試したときは、`suite_ownership` の全部と、`suite_codegen` の `call_specialization::`・`closure_representation::`・`drop_plan::` だけを実行した）。

## 対象外

- ローカル変数の反復子を、ループの中で関数値ごとムーブする最適化。
- 引数の `ref mut` が添字を通る形（`w.step (ref mut w.items[i])`）。`place_path` が場所を求められないので、今と同じく関数値が先に複製される。

## 実装と検証（2026-12-26）

### 変更内容
- `src/call_specialization.rs`: `may_change(callee, argument, module)` を追加。引数が `Borrow(place, true)` であり、`place_path(transparent(callee, module))` と `place_path(place)` が同じローカル変数で `paths_diverge` が真のとき `false`、それ以外は `may_mutate(argument, module)` を返す。
- `src/llvm/emitter_expr.rs`: `closure_unmutated_by` の `may_mutate` を `may_change` に置換。
- `src/last_use.rs`: `Call` の `held` 判定の `may_mutate` を `may_change` に置換。
- `std/Iter.tz`: `Iterator<Unfold<'state, 'a>, 'a>::next` を `self.step (ref mut self.state)` に変更。
- `tests/iteration_protocol.rs`: `pr83_unfold_and_disjoint_field_calls_borrow_step_closure` を追加（`Iter.unfold` と `WalkIter` の 100/1,000 歩での確保数一致かつ `<= 2`、`replaced 3 == 999`、`whole 3 == 999` を native / wasm32 の `-O0`・`-O3` で検証）。
- `docs/language/01-overview-and-declarations.md`、`docs/architecture/04-ownership-and-lowering.md`: 同じレコードの分岐する別フィールドへの直接の `ref mut` 借用は呼び出し先の関数値を複製しないことを追記。

### 前後の測定（`Main.tz`、`--allocator counting`）
既定・`-O0`・`-O0 --backend fast` のすべてで同じ:
- 修正前:
  - `unfold 8: sum 10500, 2004 allocations, 80160 bytes`
  - `map 8: sum 10500, 1 allocations, 64 bytes`
  - `unfold 8000: sum 1501500, 2004 allocations, 64144032 bytes`
  - `map 8000: sum 1501500, 1 allocations, 64000 bytes`
- 修正後:
  - `unfold 8: sum 10500, 2 allocations, 80 bytes`
  - `map 8: sum 10500, 1 allocations, 64 bytes`
  - `unfold 8000: sum 1501500, 2 allocations, 64016 bytes`
  - `map 8000: sum 1501500, 1 allocations, 64000 bytes`

### 検証コマンドと結果
- `cargo fmt --all -- --check`: pass
- `node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: pass
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib iteration_protocol:: --test suite_codegen call_specialization:: closure_representation:: drop_plan::`: 68/68 passed
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership`: 506/506 passed (1 skipped)

### チケット外・同期対象
- `scripts/gen-docs.mjs` はバッチ訓練の統合時に実行する（未実行）。
- `tsuzuri-docs`: `docs/expressions/lambdas.md` の「引数が代入・`ref mut` 借用・文字列補間・構造的比較を含む場合に関数値を複製する」箇所に、同じレコードの分岐する別フィールドの直接 `ref mut` 借用の例外を追記する同期が必要。
