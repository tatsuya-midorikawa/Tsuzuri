# GA33: `Iter.zip` を、`Iterator` の制約を持つ別の関数の引数に直接書くと、`E1005`（no Iterator instance）になる（第 1 引数が呼び出しの式のとき）

| 項目 | 内容 |
| --- | --- |
| ID | GA33 |
| 分類 | 不具合（型推論の順序。受理するべきプログラムを拒否する） |
| 優先度 | P2（2 つの反復子を組にする基本の形が、書き方によって通らない。`let` に束縛するか、パイプラインで書けば通る） |
| 規模 | S〜M（原因の箇所は未特定。原因の特定を含む） |
| 依存 | [PW04](../../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md), ([GA34](GA34-pipeline-lambda-parameter-not-inferred-from-left-operand.md)) |
| 後続 | [GA32](GA32-two-parameter-lambda-calling-debug-print-fails-with-e1015.md), [PW08](../../_perfs/_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md) |
| 関連 | [C19](C19-zero-alloc-value-iterator-protocol.md)（`std/Iter.tz`）, [GA27](GA27-iter-filter-over-reference-items-fails-with-e1014-inside-std.md)（調査の中で見つけた。参照の要素とは無関係）, [PR71](../../_perfs/_completed/PR71-single-law-stream-fusion-and-state-machine-seq.md)（`Iter` の連鎖を使う） |
| 親 | [PW08](../../_perfs/_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md)（Wave 8。トレイン 1 のレーン A） |
| 状態 | done |
| 起票 | 2026-12-17（性能の Wave 7 の起票の調査で見つけた既存の問題。HEAD `83f62df9`、`tsuzuri 2026.12.14+stable.1`。独立レビューは未実施） |
| 承認 | 不要（受理するべきプログラムを受理する） |
| 影響 | `Iter.count`・`Iter.fold` など、`Iterator<'it, 'a>` の制約を持つ関数の引数に `Iter.zip (呼び出しの式) (…)` を直接書く形 |
| 主な影響ファイル | `src/check/checker_expr.rs`, `src/polymorph.rs`, `tests/iteration_protocol.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現（2026-12-17、macOS Arm64、`target/release/tsuzuri check <dir> --no-kg`）:

```text
Iter.count (Iter.zip (Iter.range 0 4) (Iter.range 0 3))
// 1:6: error[E1005]: no Iterator instance for Iter.Zip<Iter.RangeIter, an undetermined type>
```

- 範囲（同じ日に確かめた結果。[GA27](GA27-iter-filter-over-reference-items-fails-with-e1014-inside-std.md) の調査の結果を含む）:

| 形 | 結果 |
| --- | --- |
| `Iter.count (Iter.zip (Iter.range 0 4) (Iter.range 0 3))` | `E1005` |
| `Iter.count (Iter.zip (Iter.slice (ref xs)) (Iter.slice (ref xs)))` | `E1005` |
| `let z = Iter.zip (Iter.range 0 4) (Iter.range 0 3)` の後に `Iter.count z` | 通る |
| 第 1 引数が局所値（`let a = Iter.range 0 4` の後に `Iter.count (Iter.zip a (Iter.range 0 3))`） | 通る |
| パイプライン（`a \|> Iter.zip b \|> Iter.count`）、`for (a, b) in Iter.zip … do` | 通る |
| `Iter.chain` を同じ形で書く | 通る |

- 見込みの原因（確かめていない）: 外側の関数の `Iterator` の制約を、`zip` の第 2 引数の型が決まる前に解決する。`Iter.zip` の署名は `(Iterator<'first, 'a>, Iterator<'it, 'b>) => own 'first -> own 'it -> Zip<'first, 'it>`（`std/Iter.tz:706`）で、主語（最後の引数）の型 `'it` が、結果の型の第 2 引数になる。

## 進め方

1. 原因を特定する。`Iter.chain`（同じ形で通る）との違いを、インスタンスの解決の時点で比べる。
2. 入れ子の呼び出しの引数の型が決まってから、外側の制約を解決する。確認: `cargo nextest run --locked --test suite_stdlib iteration_protocol::` が通る。
3. 「現状」の表の各行をテストに足す（`tests/iteration_protocol.rs`）。期待値は、短い方の長さ（3）と、`let` に束縛した形の結果から決める。

## 受け入れ条件

- [x] 「現状」の表で `E1005` の 2 つの形が受理され、`let` に束縛した形と同じ結果を返す。
- [x] 表で「通る」の形が変わらず通る。インスタンスのない型（反復子でない値を `Iter.zip` へ渡す形）は、今までどおり `E1005` になる。

## 対象外

- 参照の要素を持つ反復子のアダプタの借用検査（[GA27](GA27-iter-filter-over-reference-items-fails-with-e1014-inside-std.md)）。

## 実装と検証（2026-12-18）

GA31 のコミット `a11e3c78` の上で、手順 1〜3 を実装した。

### 原因（手順 1）

- 見込みのとおり、外側の関数の要素の型を、`zip` の第 2 引数の型が決まる前に解決していた。
  - `Iterator<'it, 'a>` の制約を持つ総称の関数を参照すると、`'it` から `'a` を求める型族（`FamilyKind::IteratorItem`）が積まれる（`src/polymorph.rs` の `function`）。型族は、呼び出しの式の最後（`call_expression_with_soft` の `solve_families(false)`）と関数の最後（`finish` の `solve_families(true)`）で解かれる。呼び出しの最後の解決は、その呼び出しの型族だけでなく、外側の呼び出しの型族も解く。
  - `Iter.count (Iter.zip (Iter.range 0 4) (Iter.range 0 3))` では、`Iter.zip` の結果の型 `Zip<'first, 'it>` が、実引数を検査する前に `Iter.count` の仮引数の型と単一化される。続いて第 1 引数 `Iter.range 0 4` の呼び出しの最後で `solve_families(false)` が走る。このとき `Iter.count` の型族の入力は `Zip<RangeIter, ?>` で、第 2 引数はまだ検査されていない。
  - `resolve_iterator_item` は、`Zip` のインスタンスの文脈 `Iterator<'it, 'b>` の `'it` が決まっていないので `None` を返す。`solve_families` は、入力が型変数そのもの（`is_unknown`）のときだけ解決を後へ回し、それ以外の `None` を「インスタンスがない」として `E1005` にしていた。インスタンスがない型と、インスタンスはあるが文脈の型がまだ決まっていない型を区別していなかった。
- `Iter.chain` が通るのは、`Chain` のインスタンスの 2 つの文脈が同じ `'a` を持ち、1 つ目の文脈で `'a` が決まると、2 つ目の文脈を調べずに要素の型を返すためである。`let` に束縛した形と第 1 引数が局所値の形は、外側の型族がまだないか、第 2 引数の型が決まった後に解決が走るので通っていた。
- 第 1 引数が呼び出しで第 2 引数が局所値の形（`let b = Iter.range 0 3` の後に `Iter.count (Iter.zip (Iter.range 0 4) b)`）と、`Iterator<'it, 'b>` の制約を宣言した総称の関数の本体の `Iter.count (Iter.zip (Iter.range 0 3) it)` も、同じ原因で `E1005` になっていた。
- レーン D が見つけた `Iter.count (Iter.filter (\(t: ref T) -> t.value % 2 == 0) (TI { remaining: 6, tag: tag () }))`（`TI` は `Iterator` のインスタンスを持つ利用者のレコード）も同じ原因だった。レコードリテラルの中の `tag ()` の呼び出しの最後で、`Iter.count` の型族の入力は `Filter<?, ?>` になっている（述語のラムダは後で検査され、レコードリテラルの検査も終わっていない）。フィールドに呼び出しがない形（`tag: 1`）は、`Iter.filter` の呼び出しの最後まで解決が走らないので通っていた。

### 変更（手順 2）

- `src/polymorph.rs` の `solve_families` で、`IteratorItem` の型族の解決を後へ回す条件を広げた。関数の最後でなく、入力が型変数そのものか、入力が決まっていない型を含み、`Iterator` のインスタンスの頭がその入力に合う（`Classes::has_direct_candidate`）とき、型族を積み直して次の解決で再び試す。
- インスタンスの頭が合わない型（`bool`、`string`、配列、`Maybe<…>`）は、決まっていない型を含んでいても、今までどおりその場で `E1005` になる。関数の最後まで決まらない型族も、今までどおり `E1005` になる。後へ回すのは以前 `E1005` を出していた場合だけなので、以前に受理されていたプログラムの検査は変わらない。
- 呼び出しの最後で外側の型族も解く仕組みは変えていない。後で検査するラムダが要素の型を受け取る形（`Iter.fold (\acc (x, y) -> …) 0 (Iter.zip …)`）は、外側の型族を早く解くことで成り立っているためである。

### 追加したテスト（手順 3）

- `tests/frontend.rs` の末尾の `ga33_adapters_written_as_arguments_count_like_their_let_forms`
  - 5 つの `test` ブロックを edition 2028 で native の `-O0` で実行する（`run_tests`）。同じソースが edition 2026 で受理されることも確かめる。
    - 「現状」の表で `E1005` の 2 つの形が、短い方の長さ 3 を返す。
    - 第 1 引数が呼び出しで第 2 引数が局所値の形が 3 を返す。制約を宣言した総称の関数 `pairs_with` の本体の形は、`pairs_with (Iter.range 0 2)` で 2 を返す。
    - 表で「通る」の形（`let` に束縛した形、第 1 引数が局所値の形、パイプライン、`for (_, _) in Iter.zip … do`）が 3 を、`Iter.chain` が 7（4 + 3）を返す。
    - 直接書いた `Iter.to_array (Iter.zip (Iter.range 1 5) (Iter.range 10 12))` が `[(1, 10), (2, 11)]`（`Iter.zip` の文書の例の値）を、`Iter.fold (\acc (x, y) -> acc + x * 10 + y) 0 (Iter.zip (Iter.range 0 4) (Iter.range 0 3))` が `0 + 11 + 22` を返す。
    - レーン D の形が、フィールドが呼び出しのときもリテラルのときも 3（`TI` が返す 6, 5, …, 1 のうちの偶数の数）を返す。
  - 反復子でない値を渡す 6 つの形が `E1005` になる: `Iter.zip` の第 2 引数が `true` または `"text"` の形、第 1 引数が `true` の形、`Iter.zip 5 (Iter.range 0 3)`、`Iterator` のインスタンスがないレコード `T { value: tag () }` を `Iter.filter` へ渡す形、`Iterator` の制約のない型引数を第 2 引数にする総称の関数（関数の最後まで後へ回してから `E1005` になる）。

### 実行したコマンドと結果

重いコマンドはすべて `node scripts/slot.mjs --` を通して実行した。

- 修正前の dev ビルド（`a11e3c78`）の CLI（edition 2028）で、「現状」の 2 つの形、第 1 引数が呼び出しで第 2 引数が局所値の形、レーン D の形が `E1005` になり、`let` に束縛した形が 3、`Iter.chain` が 7 を出力することを確かめた。
- `src/polymorph.rs` だけを修正前に戻した状態では、`cargo nextest run --locked --test suite_frontend frontend::ga33` が `E1005 no Iterator instance for Iter.Zip<Iter.RangeIter, an undetermined type>` で失敗した。修正後は通った。
- 修正後: `cargo nextest run --locked` の `--test suite_frontend frontend::` 12 件、`--test suite_stdlib iteration_protocol::` 10 件、`--test suite_ownership parameter_conventions::` 63 件、`--test suite_types polymorphism::` 44 件、`--test suite_types higher_kinds::` 5 件、`--test suite_codegen call_specialization::` 19 件、`--test suite_codegen closure_representation::` 15 件がすべて通った。
- `tsuzuri test --doc std --filter Iter` は `-O0` と `-O3` で 37 件すべてが通った。
- T0: `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings`、`cargo clippy --locked --test suite_frontend -- -D warnings` が通った。
- CLI（edition 2028）: 入れ子の `Iter.zip`（3）、`Iter.map`・`Iter.enumerate`・`Iter.take`・`Iter.chain` を重ねた形、関数の本体の `Iter.count (Iter.zip (Iter.range 0 n) (Iter.range 1 n))`（`n = 5` で 4）、結果の型を注釈した `let annotated: [(i64 * i64)] = Iter.to_array (Iter.zip …)` も、手で計算した値を出力した。反復子でない値を渡す 14 の形は、修正の前後でどれも `E1005` だった。メッセージは「an undetermined type」の代わりに、決まった型（`Iter.Zip<Iter.RangeIter, bool>`）や、内側の型（`Iter.zip` の位置の `Maybe<an undetermined type>`）を示すようになった。要素の型と合わない注釈（`let n: [i64] = Iter.to_array (Iter.zip …)`）は、修正の前と同じメッセージの `E1005` になる。
- GA34（`32a9da99`。`call_expression_with_soft` に `solve_families(false)` を 2 か所足す）の差分を一時的に当てた状態でも、`frontend::ga33`（`pairs_with` の形と 6 つ目の拒否の形を足す前の版）と上の CLI の形はすべて通った。GA34 だけを当てた状態（このチケットの修正なし）では、このチケットの形が同じ `E1005` になり、GA34 が足した位置で新しく失敗する形は見つからなかった。修正は `solve_families` の中にあるので、GA34 が足した位置にも同じく効く。確認の後、GA34 の差分は元に戻した。

### チケットからの逸脱

- テストは `tests/iteration_protocol.rs` ではなく `tests/frontend.rs` に足した。トレインのレーン分けで、`tests/iteration_protocol.rs` はレーン D のファイルになっている。
- 手順 2 の「入れ子の呼び出しの引数の型が決まってから、外側の制約を解決する」は、解決の時点を動かさず、決まらない型族を後へ回す形で実装した。外側の型族を早く解くことは、後で検査するラムダに要素の型を渡すために使われている。
- レーン D が見つけた `Iter.filter` の形も、同じ原因なので同じ変更で直り、テストに足した。
- 文書は変えていない。言語仕様（`docs/language/05-control-and-expressions.md` の C19 の節）は、反復子型 `Self` が要素型 `Item` を一意に決めると書いており、式の書き方による違いを認めていない。この変更は実装を仕様に合わせる。

### 確かめていないこと

- `cargo nextest run --locked --workspace`、`cargo clippy --workspace --all-targets -- -D warnings`、`node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs`、`node scripts/check-pr-ready.mjs`。レーンの検証は T0・T1 に限り、統合のときに実行する。
- 新しいテストの値の WASM と `-O3` での確認。型検査だけの変更で、生成されるコードは `let` に束縛した形と同じである。
- Tsuzuri-Reference。この不具合を書いたページはなく、直すページはない見込みである。
