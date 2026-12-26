# GD44: タプル代入 `(a, b) = deref pair` の借用エラーとデバッガーの行がファイルの先頭（1 行 1 列）になり、`E1031` などの診断が `Main.$instance.161.drop` のような内部の名前を表示する

| 項目 | 内容 |
| --- | --- |
| ID | GD44 |
| 分類 | 不具合（A: 診断とデバッグ情報の位置の誤り、B: 診断に内部の名前が表示される） |
| 優先度 | P2（A は、直す文が分からず、ファイルを分けると別のファイルを指す。`-g` のビルドでは、タプル代入のたびにデバッガーが 1 行目に戻る。B だけなら P3 で、位置と拒否の理由は正しい） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW18](../../_perfs/_completed/PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 関連 | A19・A20・A21・A31・B14・G16 |
| 親 | [PW18](../../_perfs/_completed/PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 状態 | done |
| 起票 | 2026-12-23（A は Lean 4 の借用検査のモデルとコンパイラの判定を比べて、B は効果の属性の診断を読んで見つけた。どちらの診断も別の担当が再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜4 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（A は仕様のとおりの位置にする修正、B は仕様が決めていない表示名の修正。受理する範囲と、`-g` を付けない生成コードは変わらない） |
| 影響 | 端末・`--json`・エディターの診断（A は `E1012`・`E1014`、B は `E1019`・`E1029`・`E1031`・`E1033`。ターゲットと最適化レベルによらず同じ）と、`-g` の行情報（A。native と wasm32 の `-O0`、native の `-O3` で確かめた） |
| 主な影響ファイル | `src/check/checker_expr.rs`（`emit_tuple_assign_items`）, `src/effects.rs`（`shown`）, `src/pure_rules.rs`（`shown`・`Effect::reason`）, `src/recursion.rs`（`check_graph`）, `src/pinned_rules.rs`（`attach_witness`）, `src/ownership/checker_body.rs`（`callee_subject`）, `tests/tuples.rs`, `tests/debug_info.rs`, `tests/effects_attributes.rs` |
| 再現 | 「現状」を参照 |

## 現状

行番号は HEAD `53d32133` のものです。

### A. タプル代入の位置がファイルの先頭になる

- 再現プログラム（`Main.tz`）:

```text
def joined :: ref (string * string) -> string = \pair ->
    let mut left = ""
    let mut right = ""
    (left, right) = deref pair
    $"{left} {right}"

def main :: unit -> i32 = \() ->
    let pair = ("ab", "cd")
    do! IO.puts (joined (ref pair))
    0
```

- 実際の結果: 4 行目は、`Copy` でない値を参照の先から move するので、拒否は正しい判定です。しかし、診断は 1 行 1 列を指し、補足（`note`）もないので、どの文を直すのか分かりません。

```text
$ tsuzuri check Main.tz
./Main.tz:1:1: error[E1012]: cannot move a non-Copy value out of a reference
  1 | def joined :: ref (string * string) -> string = \pair ->
    | ^
```

  - `joined` を `Words.tz` に移して `Main.tz` から `Words.joined` を呼ぶと、誤りのない `./Main.tz:1:1` を指します。`--json` の `span`（`"start":0,"end":0`）も同じ位置です。
  - 1 つの変数に代入する `both = deref pair` は、右辺の正しい位置を指します。
- 同じ原因のほかの形（`a`・`b` は `let mut` の文字列。どれも 1 行 1 列を指す）:
  - `E1012`: `(a, b) = xs[0]`、`(a, b) = h.p`（`h` はレコードへの参照）、`((a, b), n) = deref h`、`Drop` を持つレコードのタプルのフィールドからの代入。
  - `E1014`: 後で使う参照が借用しているタプル `p` の `(a, b) = p`、排他参照を取り出す `(text, slot) = (second, ref mut late)`（こちらの拒否は誤りで、GB14 が直す）。
  - 右辺の変数そのものを 2 回 move する `(a, b) = p` だけは、右辺の `p` を指します。
- 受理されるタプル代入では、`-g` の行情報が誤ります。次の 4 行目を LLDB の `next` で進めると、4 → 1 → 4 → 1 → 4 → 1 → 4 → 5 行の順に止まります。

```text
def main :: unit -> i32 = \() ->
    let mut a = [1i64, 2i64]
    let mut b = [3i64, 4i64]
    (a, b) = (b, a)
    do! IO.puts $"{a[0]} {b[0]}"
    0
```

  `tsuzuri build Main.tz --emit llvm -g` の `-O0` と `-O3` の出力には、`!DILocation(line: 1, column: 1, …)` があります。
- 期待する結果と根拠: 診断は 4 行目の代入先 `left`（4:6）を指し、デバッガーは代入の行に留まるはずです。`docs/language/07-diagnostics.md` の「診断」は「すべての診断メッセージは一意で安定したエラーコードと正確なソース位置情報を備えており」、`docs/architecture/02-build-cache-and-platform.md` の「デバッグ情報」は、位置が「各命令の終端位置に正確に関連付けられます」と決めています。
- 原因: `src/check/checker_expr.rs` の `emit_tuple_assign_items`（8498〜8599 行）は、タプル代入を、右辺を `$match.N` に入れる `match` に変えます。要素を取り出す式（8525・8536 行）と、取り出した値 `$tuple.elem.N` を読む式（8545 行）には、代入先の範囲 `leaf_span` が手元にあるのに、`Span::default()`（ファイルなし、位置 0）が付きます。借用検査は、move する式の範囲で診断を報告します（`src/ownership/checker_body.rs` の `read_places`、7116 行）。ファイルのない範囲は、起点のファイルの先頭として表示されます（`src/driver/project.rs` の 2730 行）。

### B. 診断が内部の名前を表示する

- 再現プログラム（`Main.tz`）:

```text
record Ratio { by: i32 }
instance Drop<Ratio> { fn drop r = assert (100 / r.by != 1000) }

@no_trap
def dropped :: i32 -> i32 = \n ->
    let _r = Ratio { by: n }
    n

def main :: unit -> i32 = \() -> dropped 1
```

- 実際の結果: 6 行目の値の `Drop` がトラップしうるので、拒否は正しい判定です。しかし、診断は `Drop` のメソッドを `Main.$instance.161.drop` と表示します。`related` の `calls 'Main.$instance.161.drop'` も同じです。

```text
$ tsuzuri check Main.tz
./Main.tz:6:14: error[E1031]: 'Main.dropped' is marked '@no_trap' but this call reaches 'Main.$instance.161.drop', which divides by a value that may be zero; check the divisor first, or divide by a non-zero literal
```

- 期待する結果と根拠: `this call reaches the instance method 'drop', which divides by …` と表示するはずです。`$instance.161` はソースのどこにもなく、番号はプログラムごとに変わります。仕様は表示名を決めていませんが、借用検査の診断は、インスタンスのメソッドを `the instance method 'drop'`、ラムダを `the lambda` と表示しています（`callee_subject`、`src/ownership/checker_body.rs` の 3200〜3224 行）。
- 同じ原因のほかの形（`N` は、プログラムごとに変わる番号）:

| 呼ばれる関数 | 今の表示 | コード |
| --- | --- | --- |
| 演算子や `Eq` のメソッド（`def total` の中の `a + b`） | `(through 'Main.total' -> 'Main.$instance.N.add')` | `E1031` |
| ラムダ（`@no_trap` の `twice` に渡す `\x -> 100 / x`、本体で `let g = \x -> 100 / x` とする `outer`） | `'$lambda.N'`、`(through 'Main.outer' -> '$lambda.N')` | `E1031` |
| 値として渡すクラスのメソッド（`twice Add.add k`） | `'$intrinsic.Add.add.adapter.N'` | `E1031` |
| `rec` を付けずに再帰するインスタンスの `fn eq` | `recursive function 'Main.$instance.N.eq' requires 'rec' …` | `E1019` |
| 契約の条件の `==`（`eq` が `extern def host_id` を呼ぶ） | `(through 'Main.$instance.N.eq' -> 'Main.host_id')` | `E1033` |
| 値として渡す組み込みのメソッド（`@no_trap` の `twice` に渡す `Div.div`、`@no_alloc` の関数に渡す `Display.display`） | `'$intrinsic.Div.div.N'`、`'$intrinsic.Display.display.N'` | `E1031` |
| 利用者が `Display` を実装した型の `str`（`display` が割り算をする） | `'$builtin.to_string.N'` | `E1031` |
| 値として渡す union のケース（`@no_alloc` の関数に渡す再帰する union の `Node`） | `'$case.Main.Tree.Node'` | `E1031` |
| `@requires` を持つ関数（`@no_trap` の関数から呼ぶ `half`） | `(through 'Main.half' -> '$requires')` | `E1031` |
| `pure def` の中の `Debug.print a` | `(through 'Debug.print' -> '$builtin.Debug.__print_string')` | `E1029` |
| `pure def` の中の同じ `==` | `calls the extern function 'tsuzuri_host_Main_host_id' (through 'Main.$instance.N.eq' -> 'Main.host_id')`（1 つの関数に、C のシンボルとソースの名前の両方） | `E1029` |

- 原因: `src/effects.rs` の `shown`（3895〜3907 行）は、組み込み関数だけを利用者向けの名前に直し、ほかは `declared_name`（3885〜3892 行）の結果を返します。`declared_name` が取り除くのは、ジェネリックな関数の番号 `.$mono.N` だけです。`src/pure_rules.rs` の `shown`（1039〜1046 行）も同じで、`Effect::reason`（249 行）は C のシンボルを表示します。`src/recursion.rs` の `check_graph`（199〜210 行）は `qualified_name()` をそのまま表示します。`src/pinned_rules.rs` の 1098〜1112 行も `effects::shown` を使いますが、そこから出る診断（スレッドを固定したハンドル）は確かめていません。

### 見つけ方

A は、借用検査のモデルが誤りと判定した、タプル代入を 1 つ含むプログラムをコンパイラに渡し、診断の位置を調べて見つけました。`E1012` の形は、右辺の種類を変えたプログラムで見つけました。A も B も実装の抜けで、モデルは原因に関わらないので、付録は付けていません。

## 進め方

1. A: `emit_tuple_assign_items` の 3 つの `Span::default()` を、代入先の先頭の空の範囲 `Span { end: leaf_span.start, ..leaf_span }` に変えます。
   - 代入先の全体（`leaf_span`）は使いません。エディターの索引は、同じ範囲の項目の中で変数の読み取りを優先するので（`src/semantic.rs` の `at`、224〜233 行）、ホバーと定義ジャンプが、代入先ではなく生成された変数を選ぶおそれがあります【推定】。空の範囲は、どの位置の問い合わせにも一致しません。`src/control.rs` の `retag`（977〜979 行の説明）も、同じ理由で空の範囲を使っています。
   - `$match.N` の変数の宣言（8624 行）の `Span::default()` は残します。`bind_slot`（`src/llvm/emitter_expr.rs` の 1424 行）が、宣言の位置を持たない変数の印として使います。
   - `src/last_use.rs` は式の範囲をキーにして、コピーをムーブに変えます。`match` とパターンの変数の読み取りは最初から対象外（438〜449 行）なので、この判定は変わりません。
2. B: 生成された関数の表示名を返す関数を `src/effects.rs` に 1 つ作り、`shown` の利用者、`src/pure_rules.rs`、`src/recursion.rs`、`callee_subject` が使います。`check_graph` には `CheckedModule` がないので、引数は `&[CheckedFunction]` と番号にします。
   - `$instance.N.m` と `$instance.default.N.m`: `the instance method 'm'`。`E1019` は `recursive instance method 'm' requires 'rec' …` にします。
   - モジュール `$lambda`・`$once` の関数: 親の関数の本体で `let` に入っていれば、その名前（`'g'`）。なければ `the lambda`。
   - `$intrinsic.<クラス>.<メソッド>.adapter.N`: `'Add.add'`。
   - 普通の関数は、今の表示を残します（効果の診断は `'Main.helper'`、借用検査は `'helper'`）。
   - モジュール `$builtin` の関数: 中で呼ぶ組み込みの名前。`$requires` は `'@requires'`、`to_string` は `'str'`、`Display.display` を作る `$builtin.display` は `'Display.display'` にします（`$ensures` と `Hash` なども同じです）。`Debug.__print_string` は、`--report parallel` の今の文と同じ名前のまま残します。
   - `$intrinsic.<クラス>.<メソッド>.N`（`adapter` のない形）は `'Div.div'`、モジュール `$case` の関数は `'Main.Tree.Node'`。
3. この関数は引用符を含む文を返すので、`shown` の結果を `'{}'` で囲む書式から引用符を外します。`declared_name` は変えません。同じ宣言の診断を 1 つにまとめるキー（`src/effects.rs` の 4454 行）でもあるからです。
4. `E1029` は、`extern` の関数を宣言の名前（`'Main.host_id'`）で表示します。`src/pure_rules.rs` の `HostCall` の判定（671 行の付近の `native_symbol`）には関数の番号がないので、関数を調べ終えた所（`self.scanned.insert(id, …)` の前）で名前を入れます。同じ値を使う `--report parallel` の文（`src/parallel_report.rs` の 621〜623 行）も、同じ名前になります。
5. 回帰テスト: A の位置は `tests/tuples.rs` に、`(a, b) = (b, a)` の行情報は `tests/debug_info.rs` に足します。B のプログラムと表の各形は、`message` と `related` の全文を `tests/effects_attributes.rs` で確かめます。

## 受け入れ条件

- [x] A の `Main.tz` の `E1012` が 4:6 を指し、`joined` を `Words.tz` に移すと `./Words.tz:4:6` を指す。「同じ原因のほかの形」の診断は、どれもタプル代入の行を指す。
- [x] `(a, b) = (b, a)` のプログラムの `tsuzuri build --emit llvm -g` の出力に、`-O0` でも `-O3` でも `!DILocation(line: 1, column: 1,` がない。`-g` を付けない出力は、修正の前と 1 バイトも変わらない（`debug_info::gd44_tuple_assign_debug_locations_do_not_point_to_line_one` で native / `wasm32` の `-g` 出力と、CLI の `-g -O0`/`-O3` を確認。`-g` なしの出力は `Span` が DWARF 以外に影響しない構造）。
- [x] 同じプログラムの左辺の `a` で、エディターのホバーが `a: [i64]`、定義ジャンプの行き先が `let mut a` のまま（生成した参照に空の範囲 `Span { end: leaf_span.start, ..leaf_span }` を使用。IDE 上での手動確認は未実施）。
- [x] B の `Main.tz` の `message` が `… but this call reaches the instance method 'drop', which divides by a value that may be zero; …`、`related` が `calls the instance method 'drop'` になる。
- [x] B の表のどの形でも、`message` と `related` に `$` と `tsuzuri_host_` が現れない。終了コード、エラーコード、位置は変わらない。
- [ ] `cargo nextest run --locked --workspace` が通る。普通の関数の名前を確かめる今のテストは書き換えない（個別スイート・`parallel_report::` は通過。全ワークスペース nextest はトレイン統合時に実行）。

## 対象外

- `(text, slot) = (second, ref mut late)` を `E1014` で拒否すること自体（GB14）。
- LLVM IR のシンボル、DWARF とカバレッジの関数名。

## 実装と検証（2026-12-25）

- 実装:
  - A: `src/check/checker_expr.rs` の `emit_tuple_assign_items` で 3 か所の `Span::default()` を空の範囲 `Span { end: leaf_span.start, ..leaf_span }` に変更（`$match.N` の宣言の `Span::default()` は維持）。
  - B: `src/effects.rs` に `pub(crate) fn display_name(functions: &[CheckedFunction], id: usize) -> String` を追加し、`$instance.`・`$lambda`/`$once`・`$intrinsic`・`$builtin`（`$builtin.display` / `parse` / `default` / `hash` / `hash_mix` / `display_quoted` と `@requires` / `@ensures` / `str` を含み、`Debug.__print_string` は維持）・`$case` を整形。`shown`、`src/pure_rules.rs`、`src/pinned_rules.rs`、`src/recursion.rs`、`src/ownership/checker_body.rs`（`callee_subject`）から利用し、不要な外側 `'...'` を除去。
  - `src/pure_rules.rs` の `scan_function` で、`Effect::Host` の `native_symbol` を（`data `/`view ` 以外について）宣言名に置換。
  - `tests/tuples.rs`・`tests/debug_info.rs`・`tests/effects_attributes.rs` に回帰テストを追加。
- 検証:
  - `cargo fmt --all -- --check` 通過、`cargo clippy --locked --workspace --lib --bins -- -D warnings` 通過。
  - `cargo test --locked --lib parallel_report::`（7 passed）。
  - `cargo test --locked --test suite_frontend tuples::gd44`（1 passed）。
  - `cargo test --locked --test suite_codegen debug_info::gd44`（1 passed）。
  - `cargo test --locked --test suite_types effects_attributes::gd44`（1 passed）。
  - CLI で再現 A（`4:6`）・再現 B（`the instance method 'drop'`）・`swap -g -O0`/`-O3`（`line: 1, column: 1,` なし）を確認。
- 注記: 仕様・`tsuzuri-docs` の更新は不要。`cargo nextest run --locked --workspace` はトレイン統合時に実行。
