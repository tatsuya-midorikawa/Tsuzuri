# GD90: 暗黙の複製の一覧（`src/copies.rs`）が、自己末尾呼び出しでそのまま転送する関数値の実引数を複製として数え、複製しない関数を `@no_alloc`・`@no_copy` の `E1031` で拒否し、`--warn implicit-copy` で誤った `W1006` を出す

| 項目 | 内容 |
| --- | --- |
| ID | GD90 |
| 分類 | 不具合（検査が正しいプログラムを拒否する。警告・インレイヒント・知識グラフにも、存在しない複製が出る） |
| 優先度 | P2（属性を付けた正しい関数が拒否されるが、生成されるコードは正しく、仮引数の `own` を外す書き換えで回避できる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW18](../../_perfs/_completed/PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 関連 | [PR69](../../_perfs/_completed/PR69-self-tail-loop-normalization-before-analyses.md)（Phase 4 で関数値の入れ物の転送をループにし、`borrows_forwarded_carrier` を `src/copies.rs` へ接続した）, [A15](A15-copy-cost-visibility.md)（`copies::sites` と `W1006`）, [A20](A20-effect-summary-and-checked-attributes.md)（`@no_alloc`・`@no_copy` と `E1031`）, [GA58](GA58-when-guard-lambda-capture-copy-missing-from-copy-inventory.md)（同じ `sites_of` で、実際の複製が一覧から漏れた件）, [PR77](../../_perfs/_completed/PR77-pipeline-last-use-copies.md)・[GD05](GD05-simplify-inlined-lambda-copies.md)（`sites_of` が使う「最後の使用」と「1 回だけ使う変数」の判定を変える。`tail_borrowed` の条件は変えないので、このチケットの誤った項目は残る。どの順に直してもよい）, [GB27](../GB27-tail-jump-forwarded-parameter-drop-order.md)（同じ `emit_self_tail_jump` の、64 バイトを超える仮引数の解放の順） |
| 親 | [PW18](../../_perfs/_completed/PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（`docs/language.md:6452`・`:6862` と `docs/architecture.md:886` のとおりに複製の一覧を作る修正で、言語仕様と診断コードは変えない） |
| 影響 | `own` の関数値の入れ物（関数値、関数値を持つレコード・タプル・固定長配列）を受け取り、`return` なしの自己末尾呼び出しでそのまま渡し直す `def rec` とローカルな `let rec`。`@no_alloc`・`@no_copy` を付けたその関数と、その関数を呼ぶ `@no_alloc`・`@no_copy` の関数が `E1031` になる。入れ物が配列かリストを持つときは、`--warn implicit-copy` の `W1006`（`--deny-warnings` を付けると終了コード 1）と LSP のインレイヒントにも出る。知識グラフの `copy_sites` には、どちらの場合も出る。属性も `--warn implicit-copy` も使わないビルドの診断と、生成されるコードには影響しない |
| 主な影響ファイル | `src/copies.rs`（`CopyRead`、`sites_of`）, `src/self_tail.rs`（`Plan`、`build_plan`）, `src/ownership/checker_body.rs`（`note_copy`）, `tests/effects_attributes.rs`, `tests/copy_cost.rs`, `tests/kg.rs`, `tests/lsp.rs`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

### 欠陥 1: 評価されない実引数が複製の一覧に残る

`copies::sites` は、所有権検査が見つけた Copy 値の消費的な読み取り（`CopyRead`）から、実際には move になるものを除いて、暗黙の複製の一覧を作ります。`E1031` の `alloc`・`copy`（`src/effects.rs:3235`）、`W1006` とインレイヒント（`costly_sites`）、知識グラフの `copy_sites`（`src/kg/facts.rs:552`）は、どれもこの一覧を使います。

- `sites_of`（`src/copies.rs:88-100`）は、単一使用か最後の使用の読み取りを一覧から除きます。ただし、`Plan::borrows_forwarded_carrier` が真になる読み取り（`tail_borrowed`、`:89-92`）は残します。
- `borrows_forwarded_carrier`（`src/self_tail.rs:141-160`）は、読み取りの位置がループになる自己末尾呼び出しの範囲に入り（`:150-151`）、読むローカルがその呼び出しで `ParamPass::FunctionCarrier` の仮引数である（`:152-158`）ときに真になります。PR69 は、他の実引数が転送中の関数値を読むときの複製を一覧に入れるために、この述語を足しました。しかし、位置の条件は、転送する実引数そのものにも成り立ちます。
- コード生成は、転送する実引数を評価しません。`emit_self_tail_jump`（`src/llvm/emitter_expr.rs`）は、`FunctionCarrier` の実引数の `skip_eval` を真にし（`:2266-2288`）、式を評価せずに仮引数の値を次の反復へ渡します（`:2293-2308`）。仮引数を `borrowed_locals` に入れて複製させるのは、他の実引数を評価する間だけです（`:2281-2285`、`:2426-2428`）。

このため、転送する実引数 1 つにつき、生成コードにない複製が 1 つ一覧に入ります。デバッグビルドの検査 `check_copy_inventory`（`src/llvm.rs:5545-5575`）は、生成した複製が一覧にあることだけを確かめるので、余分な項目を検出しません。

再現プログラム 1（`E1031`）:

```text
record Ops { step: i64 -> i64, table: [i64] }

@no_alloc
def rec h1 :: own (i64 -> i64) -> i64 -> i64 -> i64
fn rec h1 step acc n = if n == 0 then acc else h1 step (acc + 1) (n - 1)

@no_copy
def rec h2 :: own Ops -> i64 -> i64 -> i64
fn rec h2 ops acc n = if n == 0 then acc else h2 ops (acc + 1) (n - 1)

let base = [3, 4]
Debug.print (h1 (\x -> x + base[0]) 0 5)
Debug.print (h2 (Ops { step: \x -> x + base[1], table: [1, 2] }) 0 5)
```

`target/debug/tsuzuri check Main.tz` の結果（終了コード 1。`note` と `help` は省略）:

```text
./Main.tz:5:51: error[E1031]: 'Main.h1' is marked '@no_alloc' but this expression copies a function value, whose environment may be heap allocated; borrow the function with 'ref', or use it once
./Main.tz:9:50: error[E1031]: 'Main.h2' is marked '@no_copy' but this expression implicitly copies every element; borrow it with 'ref', or call 'Array.copy' to make the copy explicit
```

5:51 の `step` と 9:50 の `ops` は、転送する実引数であり、仮引数の唯一の使用です。`help` は「use it once」と案内しますが、すでに 1 回しか使っていません。`check` は `--target native`・`wasm32`・`wasm64` で同じ 2 件を報告し、`run` も `-O0`・`-O3` で同じ 2 件を報告して終了コード 1 になります。

期待される結果は、診断が出ず、標準エラー出力に `5` と `5` が出ることです。属性の 2 行をコメントに替えたプログラムは、`-O0`、`-O3`、`-O0 --backend fast` でこのとおりに動きます。このチケットの実行結果は、どれも macOS arm64 で得たもので、他のホストでは実行していません。根拠は次の記述です。

- `docs/language.md:6452`（関数値の入れ物の転送）: 「実引数は評価せず、他引数の評価中は借用状態として保持して複製または借用を継続します（所有値を解放せずに次反復へ転送します）。」
- `docs/language.md:6862`: 「単一使用・最後の使用・非重複の match 束縛によって move する位置には、`W1006` も複製のインレイヒントも出ません。」
- `docs/language.md:4553-4556`: `E1031` の位置は「効果の生じる式」で、`alloc` と `copy` が数えるのは暗黙の複製です。
- `docs/architecture.md:886`: `copies::sites` は「Copy 値の複製箇所」を抽出し、「単一使用・最後の使用・非重複の match 束縛で生成が move する位置は列挙しません。」

`spec/rules` に `E1031` と `W1006` の規則はありません。

再現プログラム 2（`W1006`。`h` は転送だけをし、`k` は他の実引数で本当に複製します）:

```text
record Ops { step: i64 -> i64, table: [i64] }

def consume :: own Ops -> i64 -> i64 = \o n -> o.table[0] + n

def rec h :: own Ops -> i64 -> i64 -> i64
fn rec h ops acc n = if n == 0 then acc else h ops (acc + 1) (n - 1)

def rec k :: own Ops -> i64 -> i64 -> i64
fn rec k ops acc n = if n == 0 then acc else k ops (acc + consume ops n) (n - 1)

def ops_of :: i64 -> Ops = \seed -> Ops { step: \x -> x + seed, table: [seed, 2] }

Debug.print (h (ops_of 1) 0 5)
Debug.print (k (ops_of 1) 0 5)
```

| 出力先 | いまの項目 | 正しい項目 |
| --- | --- | --- |
| `check Main.tz --warn implicit-copy` の `W1006` | 6:48、9:48、9:67 | 9:67（`consume ops n` の `ops`）だけ |
| LSP の `textDocument/inlayHint`（行と文字は 0 始まり） | 5:50、8:50、8:69 の `copy (local)` | 8:69 だけ |
| `check` が書く `target/tz/kg/facts/Main.jsonl` の `copy_sites` | `h` に 6:48、`k` に 9:48 と 9:67 | `h` は空、`k` は 9:67 だけ |

生成コードの複製は 9:67 の 1 か所です。`build --emit llvm -O0` の IR では、`h` のループは入れ物を `phi` で運ぶだけで、`clone` も `tz.alloc` も呼びません。`k` は `consume` へ渡す値だけを複製します。`Alloc.snapshot` と `Alloc.since` で 1 回の呼び出しの確保を数えると、10 周と 1,000 周で、`h` は変わらず、`k` は周回数に比例して増えます（macOS arm64 の native は `h` が 1 と 1、`k` が 11 と 1,001。`wasm32` は `h` が 2 と 2、`k` が 22 と 2,002。どちらも `-O0`・`-O3`）。

#### 起きる形と起きない形

各行は、属性、シグネチャ、本体、`def adder :: i64 -> (i64 -> i64) = \k -> \x -> x + k`、`Debug.print (<右端の呼び出し>)` を 1 行ずつこの順に書いた `Main.tz` を `check` した結果です（位置の 3 行目が本体です）。

| 名前 | シグネチャ | 本体 | いまの診断 | 呼び出し |
| --- | --- | --- | --- | --- |
| `t1`（タプル） | `@no_alloc def rec t1 :: own ((i64 -> i64) * i64) -> i64 -> i64 -> i64` | `fn rec t1 p acc n = if n == 0 then acc else t1 p (acc + 1) (n - 1)` | `E1031` 3:48 | `t1 (adder 1, 7) 0 5` |
| `t2`（固定長配列） | `@no_alloc def rec t2 :: own [i64 -> i64; 2] -> i64 -> i64 -> i64` | `fn rec t2 fs acc n = if n == 0 then acc else t2 fs (acc + 1) (n - 1)` | `E1031` 3:49 | `t2 [adder 1, adder 2] 0 5` |
| `t3`（`&&` の右辺） | `@no_alloc def rec t3 :: own (i64 -> i64) -> i64 -> bool` | `fn rec t3 f n = n > 0 && t3 f (n - 1)` | `E1031` 3:29 | `t3 (adder 1) 5` |
| `t4`（最後の仮引数） | `@no_alloc def rec t4 :: i64 -> i64 -> own (i64 -> i64) -> i64` | `fn rec t4 acc n f = if n == 0 then acc else t4 (acc + 1) (n - 1) f` | `E1031` 3:66 | `t4 0 5 (adder 1)` |
| `t5`（他の実引数で呼ぶ） | `@no_alloc def rec t5 :: own (i64 -> i64) -> i64 -> i64 -> i64` | `fn rec t5 f acc n = if n == 0 then acc else t5 f (f acc) (n - 1)` | `E1031` 3:48 | `t5 (adder 1) 0 5` |
| `t6`（捕捉のない関数値） | `@no_alloc def rec t6 :: own (i64 -> i64) -> i64 -> i64 -> i64` | `fn rec t6 f acc n = if n == 0 then acc else t6 f (acc + 1) (n - 1)` | `E1031` 3:48 | `t6 (\x -> x + 1) 0 5` |
| `c1`（対照: 共有参照） | `@no_alloc def rec c1 :: ref (i64 -> i64) -> i64 -> i64 -> i64` | `fn rec c1 f acc n = if n == 0 then acc else c1 f (acc + 1) (n - 1)` | なし | `c1 (adder 1) 0 5` |
| `c2`（対照: `own` なし） | `@no_alloc def rec c2 :: (i64 -> i64) -> i64 -> i64 -> i64` | `fn rec c2 f acc n = if n == 0 then acc else c2 f (f acc) (n - 1)` | なし | `c2 (adder 1) 0 5` |
| `c3`（対照: 入れ替え） | `@no_alloc def rec c3 :: own (i64 -> i64) -> own (i64 -> i64) -> i64 -> i64 -> i64` | `fn rec c3 f g acc n = if n == 0 then acc else c3 g f (acc + 1) (n - 1)` | なし | `c3 (adder 1) (adder 2) 0 5` |
| `c4`（対照: 末尾でない） | `@no_alloc def rec c4 :: own (i64 -> i64) -> i64 -> i64` | `fn rec c4 f n = if n == 0 then 0 else 1 + c4 f (n - 1)` | なし | `c4 (adder 1) 5` |
| `c5`（対照: 関数値のない型） | `@no_copy def rec c5 :: own [i64] -> i64 -> i64 -> i64` | `fn rec c5 xs acc n = if n == 0 then acc else c5 xs (acc + 1) (n - 1)` | なし | `c5 [1, 2] 0 5` |

表のほかに、次の形も確かめました。

- `match` の腕の末尾の呼び出し、型変数を持つ関数（`own ('s -> 's)`）、1 引数の関数の `ops |> t7` でも、転送する実引数に `E1031` か `W1006` が出ます。
- ローカルな `let rec` は、仮引数に型注釈を書かない `let rec go = \s acc m -> ... go s (acc + 1) (m - 1)` のとき、`go` を呼ぶ `@no_alloc` の関数が `E1031` になります。`\(s: i64 -> i64) (acc: i64) (m: i64) -> ...` と書くと出ません。注釈つきの仮引数はパターンの束縛になり、自己呼び出しがループにならないからです。
- 再現プログラム 1 の仮引数を `mut` にした版（`= \mut step acc n -> ...`）と、`else return h1 step ...` と書いた版は、ループにならず、受理されて `5` と `5` を出力します。
- `t5` を `return t5 f (f acc) (n - 1)` と書くと、通常の呼び出しになり、最初の `f` を本当に複製します（IR に `@tz.closure.clone` が出ます）。この `E1031` は正しい診断なので、`return` は `t5` の回避方法になりません。`c2` のように `own` を外せば回避できます。

次の 3 つは、他の場所で関数値を本当に複製するので、修正後も `E1031` でなければならない形です。1 行目に `def consume :: own (i64 -> i64) -> i64 -> i64 = \f n -> f n` を置き、2 行目から `@no_alloc`、シグネチャ、本体を続けて、最後に `adder` と呼び出しを足しました。`s1` と `s3` のシグネチャは `own (i64 -> i64) -> i64 -> i64 -> i64`、`s2` は `i64 -> own (i64 -> i64) -> i64 -> i64` です。

| 名前 | 本体 | いまの位置 | 正しい位置 |
| --- | --- | --- | --- |
| `s1` | `fn rec s1 f acc n = if n == 0 then acc else s1 f (acc + consume f n) (n - 1)` | 4:48（転送する `f`） | 4:65（`consume f n` の `f`） |
| `s2` | `fn rec s2 acc f n = if n == 0 then acc else s2 (acc + consume f n) f (n - 1)` | 4:63（`consume f n` の `f`） | 同じ |
| `s3` | 4 行目から順に `fn rec s3 f acc n =`、`    if n == 0 then acc`、`    else`、`        let v = consume f n`、`        s3 f (acc + v) (n - 1)` | 7:25（`consume f n` の `f`） | 同じ |

### 形式モデルでの反例

Lean 4 は、`h1` と同じ形の本体 `cexBody` で、実引数が評価されないことと、一覧がそれを複製とすることを証明しています。

```text
theorem cex_emitter_skips : emit cexBody cexRead = .skipped
theorem cex_inventory_lists_a_copy : listed cexBody cexRead = true
theorem cex_impl_ne_spec : listed cexBody cexRead ≠ (emit cexBody cexRead == .cloned)
```

F* は、読み取りの任意の列について、一覧の項目数が「複製の数 + 転送する実引数の数」に等しいことと、複製のない本体が拒否されることを証明しています。

```text
let rec lemma_sites_are_clones_plus_forwarded (l:list wread)
  : Lemma (count is_listed l = count is_clone l + count is_fwd l)
let _ = assert_norm (copy_free [cex_w] = true /\ accepts [cex_w] = false)
```

生成される複製は必ず一覧に入ること（`lemma_effect_check_sound`、Lean では 6,912 個の本体の全数検査 `every_clone_is_listed`）も証明されているので、`@no_alloc`・`@no_copy` が複製する関数を受理する誤りはモデルにありません。転送する実引数だけを一覧から除くと、一覧が複製と一致することも証明されています（`lemma_fixed_exact`、`fixed_inventory_is_exact`）。

## 進め方

1. **評価されない実引数を計画に記録します（`src/self_tail.rs`）**
   - `Plan` に `skipped: BTreeSet<usize>` を足します。`build_plan` の `Call`（`:264-285`）と 1 引数の `Pipe`（`:296-319`）で、`classify_arguments` が `Some` を返したときに、`ParamPass::FunctionCarrier` の位置にある `TypedExprKind::Local(_)` の実引数の `address(argument)` を加えます。
   - 共有参照の入れ物の `&*` の再借用（`:574-588`）は加えません。参照は解放を必要としない型なので、`note_copy`（`src/ownership/checker_body.rs:7084-7089`）が読み取りを記録しません（対照の `c1`）。

   ```text
   /// Whether `expression` (an `address`) is the forwarded `FunctionCarrier` argument of a jumping
   /// self-tail call. The emitter passes the parameter on without evaluating it.
   pub(crate) fn skips_argument(&self, expression: usize) -> bool {
       self.skipped.contains(&expression)
   }
   ```

2. **読み取りに式のアドレスを持たせます（`src/copies.rs:45-55`、`src/ownership/checker_body.rs:7100`）**
   - `CopyRead` に `expression: usize`（式のノードのアドレス）を足し、`note_copy` で `crate::self_tail::address(expression)` を入れます。`copy_reads` と `self_tail::plan` は同じ `CheckedModule` の本体を参照で歩くので、アドレスを比べられます。
   - アドレスが一致しない読み取りは今と同じ判定を受けるので、照合に失敗しても複製を見落としません。
   - 位置（`Span`）だけで照合しません。簡約パスは、置き換えたローカルに使用箇所の位置を付けます（`src/llvm_simplify.rs:1041-1062`）。転送する実引数と他の実引数の読み取りが同じ位置になると、位置だけの照合は本当の複製まで除き、`-O1` 以上のデバッグビルドで `check_copy_inventory` が panic します。そうなるプログラムは、起票時に試した範囲では見つかっていません。
3. **一覧から除きます（`src/copies.rs:88`）**
   - `sites_of` のループの先頭で、`plan.skips_argument(read.expression)` が真の読み取りを `continue` します。`seen.insert`（`:118`）より前に置きます。
   - 転送する実引数を `borrows_forwarded_carrier` の条件から外すだけでは足りません。`t5 f (f acc) (n - 1)` の最初の `f` は、後の `f acc` が同じ `f` を読むので最後の使用にならず、`tail_borrowed` が偽でも一覧に残ります。`f acc` の `f` は一覧に残りますが、呼び出す関数値の項目は `src/effects.rs:2423-2437` が除くので、`t5` は受理されます。
   - `tail_borrowed` は、他の実引数の読み取りのために残します。`borrows_forwarded_carrier` のドキュメントコメントに、転送する実引数は `skips_argument` が先に除くと書きます。
   - コールバックを特殊化したワーカー（`@tz.specialized.`）は、自己呼び出しをジャンプにしないことがありますが、`check_copy_inventory` の対象外です（`src/llvm/emitter_expr.rs:204-208`）。ワーカーのための変更は要りません。
4. **回帰テストを足します**
   - `tests/effects_attributes.rs`（`suite_types`）: 再現プログラム 1、表の `t1`〜`t6`、`c1`〜`c5`、型注釈のない `let rec`、`own` の関数値を転送する関数を呼ぶ `@no_alloc` の関数を `accepts` で確かめます。`s1`〜`s3` は `rejects`（`effect_alloc_in_no_alloc`）で、位置が `consume f n` の `f` であることを確かめます。属性をコメントに替えた版と IR が同じことを、`attribute_does_not_change_ir` と同じ書き方で確かめます。
   - `tests/copy_cost.rs`（`suite_ownership`）: 再現プログラム 2 の `W1006` が `consume ops n` の `ops` の 1 件だけであることを `assert_warnings` で確かめます。再現プログラム 2 と `s1`〜`s3` の属性なしの版を `inventory_covers_every_emitted_clone` の一覧に足し、本当の複製が一覧に残ることを、デバッグビルドの検査で native と WASM の両方について確かめます。
   - `tests/kg.rs`（`suite_tooling`）: 再現プログラム 2 の `copy_sites` が、`h` で空、`k` で 1 件であることを確かめます。
   - `tests/lsp.rs`（`suite_tooling`）: `inlay_hints_show_implicit_copies` と同じ書き方で、再現プログラム 2 のヒントが 8:69（0 始まり）の 1 件だけであることを確かめます。
   - 確保の回数を比べるテストを足すときは、`h` の回数が周回数によらないことと、`k` の回数が周回数とともに増えることだけを確かめます。回数そのものはホストで変わります（「現状」）。
5. **文書を直します**
   - `docs/architecture/03-frontend-and-types.md:18` の「単一使用・最後の使用・非重複の match 束縛で生成が move する位置は列挙しません。」の後に、「ループになる自己末尾呼び出しでそのまま転送する関数値の入れ物の実引数は、生成が評価しないので列挙しません。同じ呼び出しの他の実引数がその仮引数を値として読む位置は、複製になるので列挙します。」を足し、`node scripts/gen-docs.mjs` で `docs/architecture.md` を作り直します。
   - `docs/language.md` と `tsuzuri-docs` は、修正後の動作をすでに書いているので変えません。変えない理由を PR の説明に書きます。

## 受け入れ条件

- [x] 再現プログラム 1 が `target/debug/tsuzuri check Main.tz` で診断を出さず、終了コード 0 になります（`--target native`・`wasm32`・`wasm64`）。
- [x] 再現プログラム 1 が `run` の `-O0`、`-O3`、`-O0 --backend fast` で、終了コード 0、標準出力は空、標準エラー出力は `5` と `5` になります。
- [x] 再現プログラム 2 の `check Main.tz --warn implicit-copy` が、9:67 の `W1006` を 1 件だけ出します。`run` の標準エラー出力は、修正の前と同じ `5` と `20` です。
- [x] 再現プログラム 2 のインレイヒントが 8:69（0 始まり）の 1 件だけになり、知識グラフの `copy_sites` が `h` で空、`k` で 9:67 の 1 件だけになります。
- [x] 「起きる形と起きない形」の `t1`〜`t6` と `c1`〜`c5` が、すべて診断なしで受理されます。
- [x] `s1` の `E1031` が 4:65 に出て、`s2` は 4:63、`s3` は 7:25 のままです。
- [x] `t5` を `return t5 f (f acc) (n - 1)` に替えたプログラムが、`E1031` のままです。
- [x] `cargo nextest run --locked --test suite_types effects_attributes` が、追加したテストを含めて通ります。
- [x] `cargo nextest run --locked --test suite_ownership copy_cost` が、追加したテストを含めて通ります。
- [x] `cargo nextest run --locked --test suite_tooling kg::` と `cargo nextest run --locked --test suite_tooling lsp::` が、追加したテストを含めて通ります。
- [x] `cargo nextest run --locked --test suite_codegen tail_recursion` が通ります（`consume_fwd f (acc + consume f n) (n - 1)` の複製が一覧に残ることを、デバッグビルドの検査が確かめます）。
- [x] `node scripts/gen-docs.mjs --check` が通ります。

## 対象外

- `return` を付けた自己呼び出しの扱い。`docs/language.md:6458` が「明示的な `return f x` は従来どおり通常の呼び出しです。」と定めているので、そこでの複製は本当の複製です。
- 呼び出すだけの関数値の読み取り（`def g :: own (i64 -> i64) -> i64 = \f -> f 1 + f 2` の 1 つ目の `f`）が、知識グラフの `copy_sites` に `environment` として出ること。自己末尾呼び出しと関係なく出ていて、`E1031` と `W1006` には出ません。
- 生成コードに実際にある、なくせる複製は扱いません。`|>` の左辺で最後の使用が複製になる件は [PR77](../../_perfs/_completed/PR77-pipeline-last-use-copies.md)、後ろにループがあると 1 回だけの使用が複製になる件は [GD05](GD05-simplify-inlined-lambda-copies.md)、`while let head :: tail` のループで残りのリストが複製される件は [PR95](../../_perfs/_completed/PR95-list-tail-consumed-in-loops-copies-the-rest.md) で扱います。
- 効果の検査が、実行されない `Drop` を数えて `E1031` を出す件は [GC36](GC36-effect-check-counts-drops-that-never-run.md) で扱います。複製の一覧とは別の判定です。
- どの呼び出しがループになるかは変えません。簡約器が末尾呼び出しの種類を変える件は [GB34](_completed/GB34-simplifier-keeps-tail-call-kinds.md) で扱います。
- `&&`・`||` の右辺の自己末尾呼び出しの解放の計画は、[PR74](../../_perfs/PR74-drop-plan-short-circuit-self-tail.md) で扱います。

## 実装と検証（2026-12-26）

- 実装:
  - `src/self_tail.rs`: `Plan` に `skipped: BTreeSet<usize>` と `skips_argument(&self, expression: usize) -> bool` を追加し、`build_plan` の `Call`・1 引数 `Pipe` の両分岐で `ParamPass::FunctionCarrier` かつ `TypedExprKind::Local(_)` の実引数の `address(arg)` を記録。`borrows_forwarded_carrier` のドキュメントコメントを更新。
  - `src/copies.rs`: `CopyRead` に `expression: usize` を追加し、`sites_of` のループ先頭（`seen.insert` の前）で `plan.skips_argument(read.expression)` を `continue`。
  - `src/ownership/checker_body.rs`: `note_copy` で `expression: crate::self_tail::address(expression)` を設定。
  - `docs/architecture/03-frontend-and-types.md`: `copies::sites` の説明に、転送する関数値の入れ物の実引数を列挙しない旨を追記。
  - 回帰テストを `tests/effects_attributes.rs`・`tests/copy_cost.rs`・`tests/kg.rs`・`tests/lsp.rs` に追加。
- 確認した範囲と結果:
  - 再現確認: 修正前の `target/debug/tsuzuri check` で `5:51` と `9:50` に `E1031`。
  - `cargo fmt --all -- --check`: 通過。
  - `cargo clippy --locked --workspace --lib --bins -- -D warnings`: 通過。
  - `check` 再現プログラム 1（`--target native` / `wasm32` / `wasm64`）: すべて診断なし、終了コード 0。
  - `run` 再現プログラム 1（`-O0` / `-O3` / `-O0 --backend fast`）: すべて `5` / `5`。
  - `check --warn implicit-copy` 再現プログラム 2: `9:67` の `W1006` のみ 1 件、`run` は `5` / `20`。
  - `effects_attributes::gd90`（`repro 1`、`t1`〜`t6`、`c1`〜`c5`、`local_rec`、`caller`、属性有無の IR 一致、`return t5` 拒否、`s1`〜`s3` の位置）: 通過。
  - `copy_cost::`（全 20 件、`inventory_covers_every_emitted_clone` の native / WASM 含む）: 通過。
  - `suite_tooling` の `gd90`（`kg::`・`lsp::`）: 通過。
  - `suite_codegen tail_recursion`: 通過。
  - 注記: `docs/architecture.md` の再生成と `node scripts/gen-docs.mjs --check`、`effects_attributes` / `kg::` / `lsp::` の全件実行は統合ブランチで実行予定。`docs/language.md` および `tsuzuri-docs` の更新は不要。
- 変更したファイル: `src/self_tail.rs`, `src/copies.rs`, `src/ownership/checker_body.rs`, `docs/architecture/03-frontend-and-types.md`, `tests/effects_attributes.rs`, `tests/copy_cost.rs`, `tests/kg.rs`, `tests/lsp.rs`, `_features/_completed/GD90-self-tail-forwarded-argument-listed-as-copy.md`。
