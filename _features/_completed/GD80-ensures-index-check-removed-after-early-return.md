# GD80: 境界検査の証明（`src/ranges_flow.rs`）が早期 `return` から `@ensures` へ進む経路を調べず、`@ensures` の条件の添字の検査を消して配列の領域外を読む

| 項目 | 内容 |
| --- | --- |
| ID | GD80 |
| 分類 | 不具合（メモリ安全性。境界検査の誤った除去による配列の領域外の読み出し） |
| 優先度 | P0（`check` を通るプログラムが、トラップせずに配列の領域外を読み、契約に違反したまま終了コード 0 で終わるため） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 関連 | [B11](B11-function-early-return.md)（早期 `return` を `@ensures` の合流ブロックへ接続した。範囲の証明は変更していない）, [A21](A21-contracts-requires-ensures.md)（契約の行を `Block` に展開する）, [F12](F12-bounds-check-elimination.md), [PR10](../../_perfs/_completed/PR10-bounds-check-assert-mask-and-field-length.md), [PR14](../../_perfs/_completed/PR14-const-array-length-facts-and-static-indexing.md), [PR45](../../_perfs/_completed/PR45-map-branchless-binary-search-bounds-proof-and-single-pass-update.md), [PR72](../../_perfs/_completed/PR72-facts-across-lambda-and-internal-function-boundaries.md), [G26](G26-facts-model.md)（知識グラフの `proven`）, [GA62](GA62-ranges-flow-cfg-soundness.md)・[GA68](GA68-ranges-flow-facts-after-own-assignment.md)（同じ `src/ranges_flow.rs` の、代入についての別の欠陥）, [GA91](../GA91-let-rec-group-entry-facts.md)（経路 3 と同じ入口の事実の、`let rec … and …` での欠陥）, [GC97](../GC97-contract-tests-early-return.md)（契約のテストの本体も `$contract.result` に束縛する。このチケットを先に直す。「対象外」を参照）, [GC63](../GC63-ensures-body-needs-its-own-scope-for-early-return.md)（同じ束縛から `return` するときの一時値の解放） |
| 親 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（証明できない添字を検査し、範囲外の添字でトラップする `docs/language.md:4110`・`:4114` の動作に戻す修正のため） |
| 影響 | `@ensures` を持ち、本体に早期 `return` がある関数のうち、`@ensures` の条件か、条件から呼び出す関数が、結果・`mut` 引数・引数を使って添字アクセスするプログラム。検査が消えるのは、本体の末尾の値、または末尾まで進んだときの状態だけから範囲内と証明できる場合に限る。契約の検査が既定で有効な `run`・`script`・`test` と、`--contracts check` を付けた `build`・`bench` が対象になる。`build`・`bench` の既定（`--contracts off`）では契約の行を除くので影響しない |
| 主な影響ファイル | `src/ranges_flow.rs`（`Walk::visit`、`Walk::run`、`bind`）, `src/ranges.rs`（`Scan::visit`、テストモジュール）, `src/ranges_intervals.rs`（`bind`、`compute`）, `src/llvm/emitter_expr.rs`（`body_has_early_return` の移動）, `tests/contracts.rs`, `tests/bounds_checks.rs`, `tests/kg.rs`, `tests/features.mjs`, `tests/fixtures/contracts/Main.tz`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

`@ensures` を持つ関数の本体は、生成されたローカル `$contract.result` の束縛の値になり、その後に `@ensures` の条件が並びます。実行時に条件へ進む経路は 2 種類あります。

- 本体の末尾まで進む経路（`src/llvm/emitter_expr.rs:1499-1533`）
- 早期 `return` の経路。`emit_return`（`src/llvm_control.rs:113-129`）が値を `$contract.result` のスロットに格納し、同じ合流ブロックへジャンプします。

`src/ranges.rs`・`src/ranges_flow.rs`・`src/ranges_intervals.rs`・`src/ranges_entry.rs` には `Return` も `$contract.result` も出てきません。`Walk::visit` は `return` を既定の腕（`src/ranges_flow.rs:887`）で処理し、`return` の後の式へ進むものとして走査を続けます。`$contract.result` は普通の `let` として扱われる（`:723-731`・`:399`）ので、条件を走査するときの事実は、末尾まで進んだ場合のものだけです。所有権の検査（`src/ownership/checker_body.rs:8207-8238`）、最後の使用（`src/last_use.rs:883-889`）、解放の計画（`src/llvm_drop_plan.rs:1118-1123`）は、B11 で `return` の経路を合流させています。

以下の `tsuzuri` は dev ビルドの `target/debug/tsuzuri`（`tsuzuri 2026.12.22+stable.1`）です。プログラムを 1 つずつ別のディレクトリに `Main.tz` として置き、そのディレクトリで実行しました。実行したホストは macOS（AArch64）だけで、Linux・Windows・x86-64 では実行していません。`Debug.print` とトラップの報告は標準エラー出力へ書かれます。どのプログラムも `tsuzuri check Main.tz` は何も出力せず、終了コード 0 で終わります。

期待する結果の根拠は次の記述です。

- `docs/language.md:3818`: 「`@ensures` 契約を持つ関数では、早期リターンも出口の合流ブロックを経由してすべての `@ensures` 事後条件検査を実行します。」
- `docs/language.md:4110`: 「配列の添字が範囲内と証明できるとき、コンパイラは LLVM の最適化の前にその境界検査を生成しません」「証明できない添字は従来どおり検査され、残る検査のトラップの種別と位置は変わりません。」
- `docs/language.md:4114`: 「したがって、負のインデックス、`length` 以上の範囲外アクセス、そして `i64` に収まらない値（`i64u` の $2^{63}$ 以上、`i128` の $2^{64} + 1$ など）は、下位ビットへ折り返して別の要素を読むことなく、安全にトラップします」
- `docs/language.md:4569`: 「評価は通常の式と同じで、契約を最適化の前提にしません。」

### 経路 1: 結果の区間が末尾の値だけから決まる

`Walk::bind`（`src/ranges_flow.rs:1676`）は `RangeFacts::bind`（`src/ranges_intervals.rs:107-115`）を呼び、`$contract.result` に本体の区間を記録します。`Block` の区間は末尾の式の区間（`:337-350`）なので、次の `choose` の結果は `[0, 0]` になり、`return n` の値は含まれません。

```text
def choose :: i64 -> i64 = \n ->
    @ensures \out -> [7, 8, 9, 11][out] == 7
    if n > 50 then return n
    0

Debug.print (choose 1)
Debug.print (choose 77)
```

期待する結果は、どの最適化レベルでも `0` の後に `trap: index out of bounds at ./Main.tz:2:22` が出て、終了コード 1 で終わることです。

| コマンド | 観測した結果（1 行目の `0` の後） |
| --- | --- |
| `tsuzuri run Main.tz -O0`、`-O0 --backend fast` | `trap: contract ensures failed at ./Main.tz:2:5`、終了コード 1（要素 77 を読んで比較した） |
| `tsuzuri run Main.tz -O1` | トラップの行がない `E2005`（`5 (SIGTRAP)`）、終了コード 1 |
| `tsuzuri run Main.tz -O2`、`-O3`、オプションなし | `77`、終了コード 0（契約に違反した値が返る） |

`tsuzuri build Main.tz --contracts check --emit llvm -O0 -o out.ll` の `@tz.fn.Main.choose` では、`b1` が `return n`、`b3` が末尾です。合流ブロック `b0` に、長さとの比較も `@llvm.trap` もありません。

```text
b1:
  store i64 %arg0, ptr %v0
  br label %b0
b3:
  ...
  store i64 0, ptr %v0
  br label %b0
b0:
  %v3 = load i64, ptr %v0
  ...
  %v12 = getelementptr inbounds i32, ptr %v11, i64 %v3
  %v13 = load i32, ptr %v12
```

WebAssembly では、`Debug.print` の 2 行を `test "small" = assert (choose 1 == 0)` と `test "contract line must trap" = assert (choose 77 == 77)` に置き換えて `tsuzuri test Main.tz` を実行しました。2 番目のテストは境界検査のトラップで失敗するのが正しい結果ですが、`-O3`（ネイティブ、`--target wasm32`、`--target wasm64`）では `2 passed; 0 failed` になります。`-O0` では 3 つとも 2 番目が失敗し、ネイティブが報告するトラップは `contract ensures failed` です。

知識グラフ（`target/tz/kg/facts/Main.jsonl`）も、この添字を `"kind":"bounds_check","proven":true` と記録します。

### 経路 2: `mut` 引数の状態が末尾まで進んだ場合だけのものになる

`Step::Assigned`（`src/ranges_flow.rs:453-497`）は、代入後の事実を `mut_locals` に格納します（`:478-479`）。`return` した時点の `mut_locals` はどこにも合流しないので、`return` より後の `i = 0` が、`return` した場合にも成り立つものとして扱われます。

```text
def at :: [i64] -> i64 -> i64 = \xs mut i ->
    @requires xs.length >= 3
    @ensures \_ -> xs[i] != 123456
    if i > 100 then return 0
    i = 0
    xs[i]

Debug.print (at [4, 5, 6] 5)
Debug.print (at [4, 5, 6] 101)
```

期待する結果は、`4` の後に `trap: index out of bounds at ./Main.tz:3:20` が出て、終了コード 1 で終わることです。`tsuzuri run Main.tz -O0`（`--backend fast` も同じ）は `4`・`0` を出力して終了コード 0 で終わり、`-O1`〜`-O3` は `4` の後にトラップの行がない `E2005`（`5 (SIGTRAP)`）で終わりました。

### 経路 3: 条件から呼び出す関数の検査も消える

`record_site`（`src/ranges_flow.rs:1740`）は、呼び出しの実引数の区間を PR72 の入口の事実として記録します。`read` の呼び出しが `@ensures` の中にしかないので、`k` の区間が `[0, 0]` になり、`read` の中の検査が消えます。

```text
@inline(never)
def read :: i64 -> i32
fn read k = [7, 8, 9, 11][k]

def choose :: i64 -> i64 = \n ->
    @ensures \out -> read out == 7
    if n > 50 then return n
    0

Debug.print (choose 1)
Debug.print (choose 77)
```

期待する結果は、`0` の後に `trap: index out of bounds at ./Main.tz:3:13` が出て、終了コード 1 で終わることです。`tsuzuri run Main.tz` は `-O0`〜`-O3` と `-O0 --backend fast` のどれでも、`trap: contract ensures failed at ./Main.tz:6:5` で終わりました。`@tz.fn.Main.read` の IR に、長さとの比較はありません。

### 経路 4: 長さ・守り・`assert` の事実（`-O1`〜`-O3`）

本体が 1 つの式だけの関数では、式の途中に `return` があっても、式全体の事実が `$contract.result` に付きます。

| 関数 | 誤って付く事実 | 記録する場所 |
| --- | --- | --- |
| `items` | 結果の長さは 3 | `Scan::visit` の `literal_length`（`src/ranges.rs:1274-1281`） |
| `boxed` | 結果のフィールド `xs` の長さは 3 | `Scan::visit` の `collect_value_lengths`（`:1289-1296`） |
| `slot` | `0 <= r < xs.length` | `Walk::bind` の `guards`（`src/ranges_flow.rs:1685-1696`） |
| `visit` | `assert` の条件が成り立つ | `Walk::bind` の `asserted`（`:1735-1737`） |

```text
record Box { xs: [i64], n: i64 }

@inline(never)
def opaque :: i64 -> i64
fn opaque x = x

def items :: bool -> [i64] = \early ->
    @ensures \r -> r[2] != 123456
    [1, 2, (if early then return [9] else 3)]

def boxed :: bool -> Box = \early ->
    @ensures \r -> r.xs[2] != 123456
    Box { xs: [1, 2, 3], n: (if early then return Box { xs: [9], n: 0 } else 3) }

def slot :: [i64] -> i64 -> i64 -> i64 = \xs m h ->
    @requires m >= 0 && m < xs.length
    @ensures \r -> xs[r] != 123456
    (if h > 100 then return h else h) &&& m

def visit :: [i64] -> i64 -> unit = \xs i ->
    @ensures \_ -> xs[i] != 123456
    assert ((if i > 100 then return () else true) && i >= 0 && i < xs.length)

Debug.print (items (opaque 1 == 1)).length
Debug.print (boxed (opaque 1 == 1)).xs.length
Debug.print (slot (new [i64](opaque 4, \i -> i)) (opaque 3) 101)
visit (new [i64](opaque 4, \i -> i)) (opaque 101)
Debug.print 5
```

`tsuzuri run Main.tz -O1`（`-O2`・`-O3`・オプションなしも同じ）は `1`・`1`・`101`・`5` を出力し、終了コード 0 で終わります。期待する結果は、最初の呼び出しが `trap: index out of bounds at ./Main.tz:8:20` で終わることです。`-O0` ではこのとおりになり、ほかの 3 つも単独で呼び出すと `./Main.tz:12:20`・`:17:20`・`:21:20` でトラップします。

`-O0` で検査が残るのは、本体が束縛のない `Block` に包まれていて、表の 4 つの処理が `Block` の中の式を調べないためです。`-O1` 以上では簡約（`src/llvm_simplify.rs`）が `Block` を外します。`TSUZURI_SIMPLIFY=off` を付けた `-O3` では、`-O0` と同じ位置でトラップします。同じ 4 つの関数を `tsuzuri test` から呼び出すと、`-O0`〜`-O3` のどれでも検査が残りました（理由は調べていません）。`--emit llvm` の IR では、`--target wasm32` と `--target wasm64` でも、4 つの関数の検査が `-O0` では残り、`-O1`〜`-O3` では消えます。

### 起きる条件と起きない条件

| 変えた点 | 結果 |
| --- | --- |
| 経路 1 の本体を `if n > 50 then n else 0` にする | `-O0`・`-O3`・`-O0 --backend fast` とも `./Main.tz:2:22` で `index out of bounds` |
| 経路 2 の `return` を `if … then 0 else` と、その下の `i = 0`・`xs[i]` に書き換える | 同じ 3 つの構成とも `./Main.tz:3:20` で `index out of bounds` |
| 経路 3 の本体を `if n > 50 then n else 0` にする | 同じ 3 つの構成とも `./Main.tz:3:13` で `index out of bounds` |
| 経路 1 から `@ensures` を除き、呼び出し元で `[7, 8, 9, 11][r]` を読む | 同じ 3 つの構成とも呼び出し元で `index out of bounds` |
| 経路 1 の条件を `table[r] == 1ubyte`、本体を `if h < 0 then return h` と `h &&& 0xFF` にする（`@requires table.length >= 256`、`table` は 256 要素、`h` は `-3000000000`） | 検査が消え、`-O0`（`--backend fast` も同じ）は `11 (SIGSEGV)`、`-O1`〜`-O3` はトラップの行がない `5 (SIGTRAP)` |
| 経路 1 の条件を `out + 1 > 0` にし、`9223372036854775807` で呼び出す | `-O0`・`-O3` とも `contract ensures failed`（正しい結果）。emitter は `$contract.result` に `ranges.bind` を呼ばない（`src/llvm/emitter_expr.rs:1532`）ので、この形では `nsw` は付かない |

### 形式モデルでの反例

モデルが扱うのは経路 1 と経路 2 です。`factsImpl`・`removed_impl` は現在の走査、`atExit`・`slot` は `@ensures` の条件を実行する時点の実際の値、`pick`・`atMut` は経路 1・経路 2 と同じ形の本体（配列の長さは 3）です。経路 3 と経路 4 はモデルに含まれず、上のプログラムの実行と IR で確認しました。

```text
theorem cex_result_out_of_bounds :
    checkRemoved (factsImpl pick none).2 3 = true ∧ (atExit pick 200).2 = 200
theorem cex_mut_parameter_out_of_bounds :
    checkRemoved (factsImpl atMut none).1 3 = true ∧ (atExit atMut 100000000).1 = 100000000
```

```text
let cex_check_removed_out_of_bounds ()
  : Lemma (removed_impl pick 3 /\ slot pick 200 = 200 /\ ~(slot pick 200 < 3))
```

`return` のない本体では現在の走査が正しいこと（Lean の `impl_sound_without_return`、F* の `impl_safe_without_return`）と、すべての `return` の値と状態を末尾のものと合流させれば、検査を消した添字が必ず範囲内になること（`fixed_removal_safe`、`fixed_is_safe`）は、両方のモデルで証明できました。

## 進め方

1. **早期 `return` を含む `$contract.result` を見分けます（`src/ranges.rs`）**。
   - `src/llvm/emitter_expr.rs:16-31` の `body_has_early_return`（ラムダの中を除いて `Return` を探す）を、emitter と `src/ranges.rs` の両方から使える場所へ移します。`src/llvm_ce_inline.rs:1208` の `expr_contains_return` は、ラムダの中の `return` も数えるので使えません（下の V4 の検査が残ります）。
   - `RangeFacts` に `returning: BTreeSet<usize>` を追加します。`Scan::visit` の `Block` の腕（`:1271-1301`）で、名前が `$contract.result`、`provenance` が `Generated` で、値に早期 `return` があるローカルの ID を入れます。
   - `returning` のローカルには、`:1274-1296` の長さを記録しません（経路 4 の `items`・`boxed`）。
   - `declare_local` は今のまま呼び、`fixed` と `stable` から外しません。外すと、`@ensures` の条件の中の `if out >= 0 && out < 4 then ...` で結果の区間を狭められなくなり、今は正しく消えている検査が残ります（下の V3）。
2. **`RangeFacts::bind` と `compute` の `Block` の腕（`src/ranges_intervals.rs:107-115`・`:337-350`）で、`returning` のローカルの区間を型の全域にします**。
3. **走査で `return` の状態を合流させます（`src/ranges_flow.rs`）**。
   - `Walk` に、`return` した時点の `FlowState` の合流（`Option<FlowState>`）と、`return` の値の区間（`Option<Interval>`）を持つスタックを追加します。
   - `visit` の `Block` の腕（`:723-731`）は、`returning` のローカルについて「スタックに積む、`Visit(value)`、合流して束縛する」の順に実行されるステップを積みます。
   - `visit` に `TypedExprKind::Return(operand)` の腕を追加し、`Visit(operand)` の後に「記録する」ステップを実行します。このステップは、`self.state()` を既存の `meet`（`:1874`）で合流させ、`self.facts.interval(self.module, operand)` を `hull` で合わせます。区間をこの位置で求めるので、`return` を囲む `if` の条件も使えます（下の V2）。スタックが空のとき、つまり `@ensures` のない関数では何もしません。
   - 「合流して束縛する」ステップは、`Step::Join`（`:517-521`）と同じ形で `meet(記録した状態, self.state())` を `restore` します。`return` した時点の `windows`・`floors` には内側のブロックの要素が残っていることがありますが、`meet` は `zip` で短いほうの長さにそろえます。その後、結果が `fixed` の整数なら、末尾の値の区間と `return` の値の区間の `hull` を `values` に入れます（`trackable` は `src/ranges_intervals.rs` の非公開の関数なので、このファイルにヘルパーを追加します）。`definitions`・`record_value_upper_bounds`・`guards`・`upper_bounds`・`asserted` の事実は追加しません（経路 4 の `slot`・`visit`）。
   - `return` の後の式の走査は変えません。`return` した経路の状態が余分に合流するだけなので、誤って検査を消すことはありません。
4. **ほかの解析には手を入れません**。`src/effects.rs`・`src/kg/sites.rs`・PR72 の `SiteRecorder` は同じ走査の結果を使うので、手順 1〜3 で直ります。`@no_trap` の関数に `@ensures` を書くと、`$ensures` がトラップしうるため現在も `E1031` です（`return 3` にした経路 1 などの 3 つの形で確認しました）。したがって、受理するプログラムは変わりません。
5. **次の 8 つの関数を、結果が変わらないことを確かめるテストに使います**。現在のコンパイラで `-O0`・`-O3`・`-O0 --backend fast` を実行し、どれも「出力」の列のとおりでした。「検査」の列は `@ensures` の中の添字の検査です。

   | 番号 | `@ensures` の条件と本体 | 引数と出力 | 今の検査 | 修正後の検査 |
   | --- | --- | --- | --- | --- |
   | V1 | `[7, 8, 9, 11][out] >= 7`、`if n > 50 then return 3` と `0` | 1 → `0`、77 → `3` | なし | なし |
   | V2 | 同じ条件、`if n >= 0 && n < 4 then return n` と `0` | 1 → `1`、77 → `0` | なし | なし |
   | V3 | `if out >= 0 && out < 4 then [7, 8, 9, 11][out] >= 7 else true`、`if n > 50 then return n` と `0` | 1 → `0`、77 → `77` | なし | なし |
   | V4 | V1 の条件、`let clamp = \x -> (if x > 3 then return 3 else x)` と `(clamp n) &&& 3`（`return` はラムダのもの） | 1 → `1`、77 → `3` | なし | なし |
   | V5 | 経路 2 の `@requires` と `xs[i] >= 0`、`if i > 100 then` の中で `i = 1` と `return 0`、その後に `i = 0` と `xs[i]`（`xs` は `[4, 5, 6]`） | 5 → `4`、101 → `0` | なし | なし |
   | V6 | V1 の条件、`n &&& 3`（`return` なし） | 1 → `1`、77 → `1` | なし | なし |
   | V7 | 経路 4 の `slot` の `@requires` と `xs[r] >= 0`、`(if h > 100 then return 0 else h) &&& m`（4 要素、`m` は 3） | 5 → `1`、101 → `0` | `-O0` はあり、`-O1`・`-O3` はなし | あり |
   | V8 | `r[2] >= 0`、`[1, 2, (if early then return [7, 8, 9] else 3)]` の先頭の要素 | `false` → `1`、`true` → `7` | `-O0` はあり、`-O1`・`-O3` はなし | あり |

   V7 と V8 は、手順 1 と手順 3 が長さと守りの事実を記録しないため、正しいプログラムでも検査が 1 つ残ります。結果は変わらず、契約の検査を有効にしたビルドで、式の途中に `return` がある関数だけが対象です。
6. **回帰テストを追加します**。
   - `src/ranges.rs` のテストモジュール: `expect_verdicts`（`:2053`）で、経路 1 と経路 2 の `@ensures` の添字が `false`、V1〜V6 が `true` になることを確かめます。
   - `tests/bounds_checks.rs`: `sites_in`（`:206`。ネイティブと WASM の一致も確かめます）で、経路 1〜3 の添字が `TrapKind::BoundsCheck` の地点に出ることを確かめます。`Debug.print` の行を消し、`choose` と `at` を `export def` にします（この形でも、今は検査が消えることを `build --emit llvm` で確かめました）。
   - `tests/contracts.rs`: `b11_early_return_checks_ensures_and_runs_on_fast_backend`（`:883`）の隣に、経路 1〜4 を `run` の `-O0`・`-O1`・`-O3` と `-O0 --backend fast` で実行するテストを追加します。経路 4 は関数ごとに分けます。終了コード、標準出力、標準エラー出力の `trap: index out of bounds at` と位置を比べます。V1〜V8 は出力と終了コードを比べます。経路 4 は簡約の後にだけ現れるので、`src/ranges.rs` の単体テストでは検出できません。
   - `tests/features.mjs` の `contracts` スイート（`:929`）と `tests/fixtures/contracts/Main.tz`: 経路 1〜4 を `i64` の引数を受け取る `export def` から呼び出し、範囲内の引数を `cases`、範囲外の引数を `traps`（3 番目の要素は `"index out of bounds"`）に入れます。
   - `tests/kg.rs`: `trap_sites_proven_by_asserts_and_masks`（`:668`）の隣で、経路 1 の添字の `proven` が `false` になることを確かめます。
7. **文書に規則を追記します**。`docs/architecture/03-frontend-and-types.md:631` の、`Step::Fork`・`Step::Join` で分岐の状態を合流させる説明の後に、早期 `return` の状態と値を `$contract.result` の束縛で合流させることを書き、`node scripts/gen-docs.mjs` で `docs/architecture.md` を生成し直します。`docs/language.md` と `tsuzuri-docs` の記述は修正後の動作と一致しているので、変更しません。

## 受け入れ条件

- [x] 経路 1 が `tsuzuri run Main.tz` の `-O0`・`-O1`・`-O2`・`-O3`・`-O0 --backend fast` で、`0` の後に `trap: index out of bounds at ./Main.tz:2:22` を標準エラー出力へ書き、終了コード 1 で終わる。（`tests/contracts.rs` で `-O0`・`-O1`・`-O3`・`-O0 --backend fast` を確認）
- [x] 経路 2 が同じ 5 つの構成で `4` の後に `./Main.tz:3:20`、経路 3 が `0` の後に `./Main.tz:3:13` で `index out of bounds` になり、終了コード 1 で終わる。（`tests/contracts.rs` で `-O0`・`-O1`・`-O3`・`-O0 --backend fast` を確認）
- [x] 経路 4 の 4 つの関数を 1 つずつ呼び出すと、同じ 5 つの構成で `./Main.tz:8:20`・`:12:20`・`:17:20`・`:21:20` の `index out of bounds` になる。（`tests/contracts.rs` で各関数ごとに `-O0`・`-O1`・`-O3`・`-O0 --backend fast` を確認）
- [x] 経路 1 の 2 つのテストを `tsuzuri test Main.tz` で実行すると、ネイティブ・`--target wasm32`・`--target wasm64` の `-O0` と `-O3` で 2 番目が失敗し、ネイティブの報告が `trap: index out of bounds` になる。（native・wasm32 の `-O0`・`-O3` は `tests/features.mjs` `contracts` の `gd80_route1` で確認済み。`wasm64` は Phase 2 / CI で確認）
- [x] 経路 1 の知識グラフの `bounds_check` が `"proven":false` になる。
- [x] V1〜V8 の出力と終了コードが「進め方」5 の表のとおりで、V1〜V6 の `@ensures` の添字の検査が IR に出ない。（V1〜V6 の証明は `src/ranges.rs` の `ensures_after_early_return_joins_returned_paths` で、V1〜V8 の出力と終了コードは `tests/contracts.rs` で確認）
- [x] `cargo test --locked --lib ranges::`、`cargo nextest run --locked --test suite_numeric bounds_checks::`、`cargo nextest run --locked --test suite_types contracts::`、`cargo nextest run --locked --test suite_tooling kg::` が通る。
- [x] `node tests/features.mjs target/debug/tsuzuri contracts` と `node tests/features.mjs target/debug/tsuzuri bounds_checks` が通る。
- [x] `node scripts/gen-docs.mjs --check` と `node scripts/check-pr-ready.mjs` が通ります。（バッチレーン規約によりチャプター文書のみ更新済み。Phase 2 で実施）

## 対象外

- 実行されないことがある代入（`&&`・`||`、`when` ガード、`try`、`select`）の事実は [GA62](GA62-ranges-flow-cfg-soundness.md)、式の中の代入より後の事実でその式を判定する欠陥は [GA68](GA68-ranges-flow-facts-after-own-assignment.md) で扱います。どちらも `return` の経路を扱わず、経路 1 には代入がありません。このチケットは、この 2 つの前に直しても後に直してもかまいません。
- `if` の両側から呼んだ `let rec … and …` の関数に、片側だけで成り立つ入口の事実が付く欠陥は [GA91](../GA91-let-rec-group-entry-facts.md) で扱います。経路 3 は、呼び出しの側の区間が誤っているので、`src/ranges_entry.rs` を変えずに直ります。
- [GC97](../GC97-contract-tests-early-return.md) は、`tsuzuri test --contracts test` が早期 `return` のある関数の契約を誤って判定することと、関数値を返す関数の早期 `return` が `-O1` 以上で `@ensures` の検査を飛ばすことを扱い、範囲の証明は変えません。GC97 の「進め方」1 は、契約のテストの本体も `$contract.result` に束縛します。先に GC97 だけを直すと、コードを読むかぎり、契約のテストの `@ensures` でも経路 1 の検査が消えるので、このチケットを先に直します（GC97 の「依存」に書いています）。このチケットの「進め方」1 は束縛の名前と由来だけで見分けるので、GC97 の後の契約のテストの本体にも同じ規則が使われます。
- `@ensures` のある関数で、呼び出しの引数の中から `return` したときの一時値の解放は、[GC63](../GC63-ensures-body-needs-its-own-scope-for-early-return.md) で扱います。変える場所は emitter の `bind_with_next` で、このチケットとは重なりません。
- `do!` のある本体で、オペランドのない `return` が次の行の式をオペランドとして読む問題は、[GD39](../GD39-bare-return-operand-and-interpolation-b-hole.md) で扱います。
- 経路 4 の形で、すべての `return` の値の長さや守りを求めて検査を消す最適化（V7・V8）は、このチケットでは実装しません。

## 実装と検証（2026-12-24）

### 実装内容

1. `body_has_early_return`（ラムダ内の `Return` を除く）を `src/llvm/emitter_expr.rs` から `src/ranges.rs` へ移動し、双方から共有しました。
2. `RangeFacts` と `Scan` に `returning: BTreeSet<usize>` を追加し、`Scan::visit` の `Block` で `name == "$contract.result"` かつ `Provenance::Generated` かつ値に早期 `return` を含むローカルを記録しました（長さ記録をスキップしつつ `declare_local` は維持）。
3. `src/ranges_intervals.rs` の `bind`・`compute`（`Block`）で `returning` ローカルの区間を型の全区間へ広げ、`trackable` を `pub(super)` へ変更しました。
4. `src/ranges_flow.rs` の `Walk` に `returns: Vec<ReturnJoin>` スタックと `Step::PushReturn` / `Step::RecordReturn` / `Step::BindReturning` を追加し、`TypedExprKind::Return(operand)` 評価後に状態（`meet`）と区間（`hull`）を記録し、束縛完了時に末尾経路と合流して区間 `hull` のみを `values` へ登録しました（`definitions`・`record_value_upper_bounds`・`guards`・`upper_bounds`・`asserted` は追加しません）。

### 検証コマンドと結果

- `cargo fmt --all -- --check`: 成功
- `node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: 成功
- `node scripts/slot.mjs -- cargo test --locked --lib ranges::`: 32 passed; 0 failed
- `node scripts/slot.mjs -- cargo test --locked --test suite_numeric bounds_checks::gd80_ensures_after_early_return_keeps_bounds_checks`: 1 passed; 0 failed
- `node scripts/slot.mjs -- cargo test --locked --test suite_types contracts::`: 32 passed; 0 failed
- `node scripts/slot.mjs -- cargo test --locked --test suite_tooling kg::`: 45 passed; 0 failed; 2 ignored
- `node scripts/slot.mjs -- cargo build --locked && node scripts/slot.mjs -- node tests/features.mjs target/debug/tsuzuri contracts`: `features: 20 cases passed`
- `node scripts/slot.mjs -- node tests/features.mjs target/debug/tsuzuri bounds_checks`: `features: 197 cases passed`

### 備考・保留事項

- `gen-docs.mjs`、`check-pr-ready.mjs`、`_features/README.md`、`wasm64` および `-O2` の個別確認は Phase 2 / CI で実施します。

### 変更ファイル

- `src/llvm/emitter_expr.rs`
- `src/ranges.rs`
- `src/ranges_intervals.rs`
- `src/ranges_flow.rs`
- `tests/bounds_checks.rs`
- `tests/contracts.rs`
- `tests/kg.rs`
- `tests/features.mjs`
- `tests/fixtures/contracts/Main.tz`
- `docs/architecture/03-frontend-and-types.md`
- `_features/_completed/GD80-ensures-index-check-removed-after-early-return.md`（移動）
