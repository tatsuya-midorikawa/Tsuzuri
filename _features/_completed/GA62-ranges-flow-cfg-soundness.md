# GA62: `ranges_flow.rs` の CFG 走査が短絡評価 `&&`/`||`・`match` ガード・`try`・`select` の未実行代入を伝播し、配列境界検査が誤除去されて領域外メモリアクセスになる

| 項目 | 内容 |
| --- | --- |
| ID | GA62 |
| 分類 | 不具合（メモリ安全性の破壊。配列境界検査の誤除去による任意領域外読み書き） |
| 優先度 | P0（安全性の契約に反する。実行時にトラップせず、ヒープ領域外を読み書きする） |
| 規模 | M |
| 依存 | [PW07](../../_perfs/_completed/PW07-wave7-general-mechanisms-for-functional-style-parity.md) |
| 後続 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 関連 | [F12](F12-bounds-check-elimination.md), [PR15](../../_perfs/_completed/PR15-loop-slack-margin-bounds-proofs.md), [PR69](../../_perfs/_completed/PR69-self-tail-loop-normalization-before-analyses.md), [PR72](../../_perfs/_completed/PR72-facts-across-lambda-and-internal-function-boundaries.md) |
| 親 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証 `D1_IntervalAndRanges.lean`・`D1_RangesFlowCFG.fst` で発見し、HEAD `bcec3845` のコンパイラで全 4 経路の境界検査誤除去とヒープ領域外読み出しを実証済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（メモリ安全性の欠陥修正。正しい境界検査を復元する） |
| 影響 | `mut` 変数への代入を `&&`/`||` の右辺、`match` の `when` ガード、`try` ブロック、`select` 腕のガード配下に持ち、その変数で配列・スライス・`Vec`・文字列へ添字アクセスする関数（および [PR72](../../_perfs/_completed/PR72-facts-across-lambda-and-internal-function-boundaries.md) `ranges_entry.rs` 経由で呼び出される内部関数・クロージャ）。境界検査が消えるのは、配列の最小長が静的に分かり、実行されなかった代入の値が添字の範囲内だと証明できる場合に限る |
| 主な影響ファイル | `src/ranges_flow.rs`（`Walk::run`、`Walk::visit`、`Step::Guarded`）, `src/ranges_entry.rs`, `tests/bounds_checks.rs` |
| 再現 | 「現状」を参照 |

## 現状

`src/ranges_flow.rs` の `Walk::visit` が、制御フローの分岐・例外脱出・ガード付き腕を `Fork`/`Join` なしで線形に走査しているため、**実行されない可能性がある代入（`Step::Assigned`）による `mut_locals` の事実**が後続の式や他分岐へ漏れ出します。同じ走査が扱う範囲・余裕事実（`windows`・`floors`）も漏れる可能性がありますが、再現プログラムで確認したのは `mut_locals` だけです。さらに `SiteRecorder` 経由で [PR72](../../_perfs/_completed/PR72-facts-across-lambda-and-internal-function-boundaries.md) の `src/ranges_entry.rs` へ関数入口事実として伝播し、呼び出し先関数の境界検査も誤除去され得ます。

Lean 4（`D1_IntervalAndRanges.lean::ranges_flow_buggy_counterexamples`）および F*（`D1_RangesFlowCFG.fst::counterexample_1..4`）で 4 つの CFG 健全性違反を形式的に構成し、いずれも HEAD `bcec3845` のコンパイラで再現を確認しました。

境界検査が消えるのは、実行されなかった代入の値（再現プログラムでは `pos = 0`）が添字の範囲内だと証明できるときだけです。`pos = 0` の場合は、配列の最小長が静的に 1 以上と分かる必要があります。該当するのは、プログラム内のすべての呼び出しが、長さが静的に分かる配列（再現プログラムでは長さ 10）を渡す場合（`src/ranges_entry.rs` の関数入口事実 `min_lengths`）と、関数内に `if xs.length < 1 then ...` のガードがある場合です。長さを実行時に決めた配列だけを渡すと、経路 1 の `read_short_and` でも境界検査が残り、`-O0`・`-O3` ともトラップします。

経路 1〜4 の結果は、各関数の下に `let xs = new [i64](10, \i -> i + 1000)` と、その `xs` を渡す呼び出し 1 つ（経路 1 では `Debug.print (read_short_and false xs)`）だけを置いて実行したものです。経路 4 では `let ch = Channel.make 1` も置きます。`xs[0]` は `1000` なので、出力が `1000` でなければ、読んだ値は配列の要素ではありません。領域外の値は実行ごとに変わることがあります。

### 経路 1: 自己末尾再帰を含まない短絡評価 `&&` / `||`（`src/ranges_flow.rs:840-887`）

- `Walk::visit` は `self.self_tail.is_some_and(|plan| plan.has_jump_in(right))` を満たす `And | Or` だけを `Fork`/`Join` し（`:840-854`）、通常の `&&`/`||` は `_ => stack.extend(expression.children()...)`（`:887`）へ落ちます。
- そのため左辺が短絡しても右辺の代入が常に実行されたとみなされます。
- 再現:

```text
@inline(never)
def read_short_and :: bool -> [i64] -> i64
fn read_short_and flag xs =
    let mut pos = 100
    let _ = flag && { pos = 0; true }
    xs[pos]
```

  `xs` が長さ 10 の配列、`flag = false` で呼び出すと、LLVM IR から `xs[pos]` の境界検査が完全に消去され、トラップせずに `xs[100]` を読み出します。

### 経路 2: `match` 腕の `when` ガード（`src/ranges_flow.rs:506-509, 707`）

- `Step::Guarded`（`:506-509`）はガード評価後の `self.state()` で `fork.start` を無条件に上書きします。
- しかし、前の腕のパターン照合自体が失敗した経路では `when` ガードは一切実行されないため、後続の腕へガード内代入が到達しない経路が存在します。
- 再現:

```text
@inline(never)
def read_match_guard :: i64 -> [i64] -> i64
fn read_match_guard tag xs =
    let mut pos = 100
    match tag with
    | 0 when { pos = 0; false } -> 0
    | _ -> xs[pos]
```

  `tag = 1`・長さ 10 の配列で実行すると、境界検査が消去されて `xs[100]` の位置にあるヒープ領域外の値を返します。`-O0`・`-O3` とも終了コード 0 で `0` を出力しました。

### 経路 3: `try ... with` 例外ハンドラ（`src/ranges_flow.rs:887`）

- `TypedExprKind::Try` が `Walk::visit` で個別処理されず `_ =>`（`:887`）へ落ちます。
- `try` 本体内で例外が送出される地点より後の代入が、例外ハンドラ（`with` 腕）および `try` 後の式へ常に成立する事実として伝播します。
- 再現:

```text
@inline(never)
def read_try :: [i64] -> i64
fn read_try xs =
    let mut pos = 100
    let mut out = -1
    let _ = try {
        let _ = @checked (125i8 + 10i8);
        pos = 0;
        0
    } with
    | e is OverflowException -> { out = xs[pos]; e }
    out
```

  長さ 10 の配列で実行すると、ハンドラ内（および `try` 後）の `xs[pos]` の境界検査が消去され、`xs[100]` の位置にある領域外の値を返します。`-O0`・`-O3` とも終了コード 0 で `0` を出力しました。

### 経路 4: `select` のガード付き腕（`src/ranges_flow.rs:887`）

- `TypedExprKind::SelectWait` も `_ =>`（`:887`）へ落ちるため、腕のガードが `false` で評価されない `channel` 式や `send` 式の代入・事実が後続へ漏れ出します。
- 再現:

```text
@inline(never)
def read_select :: bool -> Channel<i64> -> [i64] -> i64
fn read_select flag ch xs =
    let mut pos = 100
    select
    | send { pos = 0; 1 } to ch when flag -> ()
    | default -> ()
    xs[pos]
```

  `flag = false`・長さ 10 の配列で実行すると、境界検査が消去されて `xs[100]` の位置にある領域外の値を返し、終了コード 0 で正常終了します。出力は `-O0` で `0`、`-O3` で `431316624431` でした。

## 進め方

1. **短絡評価 `&&` / `||` の常時 `Fork`/`Join` 化（`src/ranges_flow.rs:840-854`）**:
   - `BinaryOp::And | BinaryOp::Or` のガード条件 `if self.self_tail.is_some_and(|plan| plan.has_jump_in(right))` を外し、すべての `&&` / `||` で左辺評価後に短絡経路（未実行の `right`）と評価経路（`Enter`/`EnterElse` → `Visit(right)` → `Leave`）を `Fork`/`Next`/`Join` で合流（`meet`）する。
   - 右辺に自己末尾ジャンプを含む場合は、既存の `CheckSelfTail` が引き続き機能することを確認する。
2. **`match` 腕の `when` ガードにおける `Step::Guarded` の `meet` 化（`src/ranges_flow.rs:506-509`）**:
   - `fork.start = state` による無条件上書きを廃止し、`fork.start = meet(Some(fork.start.clone()), state)`（パターン不一致でガードを通らなかった経路と、ガード評価後に偽となった経路の交わり）へ変更する。
   - 同様に、パターン内のテスト・アクティブパターン束縛（`PatternStep::Test` / `Bind`）が条件付きでしか実行されない経路でも代入が未実行経路へ漏れないことを併せて点検する。
3. **`TypedExprKind::Try` の例外 CFG 対応（`src/ranges_flow.rs`）**:
   - `try` 本体の評価前に `mut_locals`・`windows`・`floors` を保存（または本体内で代入される変数をハンドラ入口・`finally`・合流点で保守的に無効化 / `meet`）し、本体途中で例外脱出した経路の事実を保ったうえで各 `with` 腕と `finally`・後続へ合流する。
4. **`TypedExprKind::SelectWait` の腕別 CFG 対応（`src/ranges_flow.rs`）**:
   - `select` のセマンティクス（`docs/language.md`、`src/llvm_select.rs:128-158`）では、ガードが真となった**すべての腕**で `channel` と `send` がソース順に評価され、その後に選択された 1 腕の `body`（または `default`）だけが排他的に実行される。
   - したがって 2 段階に分けて走査する:
     1. **腕セットアップ段階（ソース順）**: 各腕について `guard` を評価したあと、ガード偽（`channel`/`send` をスキップする経路）とガード真（`channel` と `send` を評価する経路）を `Fork`/`Next`/`Join` で合流（`meet`）してから次の腕へ進む。これにより、前腕の条件付き `send`/`channel` による `pos = 0` が未実行経路へ漏れず、逆に `pos = 100` のような破壊的更新も後続腕から見落とさない。
     2. **選択腕本体段階（排他的分岐）**: セットアップ完了後の状態を起点として、全腕の `body`（および `default` がある場合は `default`、なければセットアップ後の状態）を `Fork`/`Next`/`Join` で合流する。
5. **他の制御フローノードの網羅監査と `ranges_entry.rs` 連携確認**:
   - `TypedExprKind` の全バリアントを棚卸しし、`_ => stack.extend(expression.children()...)` に残るノードがいずれも全子式を無条件かつ左から右へ 1 回評価する式だけであることを確認する。
   - 4 経路それぞれが `SiteRecorder`（`src/ranges_entry.rs`）経由で内部関数・クロージャへ誤った入口事実を渡さないことも確認する。
6. **回帰テストの追加（`tests/bounds_checks.rs`）**:
   - 上記 4 経路すべてについて、LLVM IR 上に境界検査が残ることと、実行時に必ず範囲外トラップで異常終了することを Native・WASM、`-O0`・`-O3` で検証する。
   - 正常な境界検査除去（ループ・`if`・`match` の正当な条件）がデグレしないことを確認する。

## 受け入れ条件

- [x] 経路 1（`&&`/`||`）、経路 2（`match` ガード）、経路 3（`try ... with`）、経路 4（`select` ガード付き腕）の 4 つの再現プログラムすべてで境界検査が保持され、実行時に範囲外アクセスでトラップする（Native・WASM、`-O0`・`-O3`。経路 4 の実行は native `-O0`・`-O3` で確認、WASM IR の検査保持も `sites_in` で確認）。
- [x] 上記 4 経路で代入された変数を内部関数・クロージャへ渡す場合にも、`src/ranges_entry.rs` が誤った入口事実を記録しない。
- [x] `Walk::visit` の `_ =>` フォールバックに条件付き評価・例外脱出・選択実行をする `TypedExprKind` が残っていない。
- [x] 既存の `tests/bounds_checks.rs`・`tests/integer_ranges.rs`・`tests/features.mjs` がすべて通過する。（T1 として `suite_numeric` の `bounds_checks`・`integer_ranges` と `tests/features.mjs bounds_checks` を実行済み。全ワークスペース・全 `features.mjs` は Phase 2 / CI で確認）

## 対象外

- `interval.rs` のビット演算・シフト区間演算（Lean 4・F* の網羅検証で健全性を確認済み）。
- `ForRange` ループ境界証明（パーサ制約下で Lean 4 の網羅検証を通過済み）。

## 追加の調査結果（2026-12-23）

HEAD `53d32133`（`2026.12.22+stable.1`、macOS arm64）で、4 つの再現プログラムを確かめました。さらに、「進め方」1〜4 を書いてあるとおりに実装したコンパイラを作り、直らない形と、新しくできる誤りを調べました。Linux・Windows・wasm64 とリポジトリのテスト全体は実行していません。

### 「進め方」2・3 の規則では直らない形

`meet` は、合流する 2 つの状態のどちらでも成り立つ事実を残します。前の状態と後の状態で変数が範囲内なら、アームの途中のテスト、`try` の本体の途中、ハンドラーの途中で範囲外の値のまま抜けても、その事実が残ります。

```text
def (|Is|_|) :: i64 -> i64 -> bool = \v n -> n == v

// 1 つ目のテストが一致しない: between 100000 5
export def between :: i64 -> i64 -> i64 = \n k ->
    let xs = [10i64, 20, 30]
    let mut i = 1i64
    match k with
    | Is (3 + { i = n; 0 }) & Is (4 + { i = 0; 0 }) -> 0
    | _ -> xs[i]

// OR パターンの左側が一致し、右側を評価しない: either 100000 1
export def either :: i64 -> i64 -> i64 = \n k ->
    let xs = [10i64, 20, 30]
    let mut i = n
    match k with
    | 1 | Is (2 + { i = 0; 0 }) -> xs[i]
    | _ -> 0

// 本体の途中で抜ける: in_handler 100000 9223372036854775807
export def in_handler :: i64 -> i64 -> i64 = \n k ->
    let xs = [10i64, 20, 30]
    let mut i = 1i64
    let mut seen = 0i64
    let _ = try { i = n; let t = @checked (k + 1i64); i = 0; t } with | e -> { seen = xs[i]; e }
    seen
```

HEAD でも、「進め方」のとおりに直した後でも、コメントの呼び出しは native の `-O0`・`-O3` と `--backend fast` で SIGSEGV、wasm32 の `-O0`・`-O3` で `memory access out of bounds` になります。ハンドラーが `{ i = n; let _ = @checked (k + 1i64); i = 0; e }` の途中で抜け、`finally` が `xs[i]` を読む形も同じです。次の規則に変えると、4 つの再現プログラムも、上のすべての形もトラップになりました。`examples/`・`benchmarks/`・`tests/fixtures/` のうちビルドできる 307 個のプログラムの `-O0` と `-O3` の LLVM IR は変わりません。

- 次のアームは、ガードの後の状態から、このアームのテスト・束縛・ガードが代入する変数の `mut_locals` を消して始める（`for`・`while` の後の `Step::EndLoop` と同じ処理）。候補が 2 つ以上ある OR パターンでは、候補ごとに、その候補が代入する変数の `mut_locals` も消す。
- `try` では、本体が代入する変数の `mut_locals` を本体の後で、ハンドラーが代入する変数の `mut_locals` を `finally` の前で消す。`try` の前の状態には戻さない。`if i >= 0 && i < xs.length then` の中の `try { i = n; @checked (k + 1i64) } with | e -> { seen = xs[i]; e }` は、本体の代入が条件の事実を消すので今は正しくトラップするが、前の状態に戻すと検査が消える。

`select` の腕の `body` は `TypedExprKind::SelectWait` に入っていません（`src/check.rs` の 3710〜3738 行）。`src/select.rs` が、選ばれた腕を調べる `match` のアームに変えるので、今の `match` の走査がそのまま使われます。「進め方」4 で要るのは、手順 1 だけです。

### 「進め方」1 だけを当てるとできる誤り

「進め方」1 は、すべての `&&`・`||` で、左辺の条件の事実を右辺の証明に使います。そのため、今は正しくトラップする次の `first` の検査が消えました。左辺の比較は代入の前の `cap`（1000000）を読むのに、証明は代入の後の 3 を使うためです。`first 9` は配列の外の値と比べて 1 か 0 を返し、`first 100000` は native で SIGSEGV、wasm32 で `memory access out of bounds` になります。GA68 の修正も一緒に当てると、どちらもトラップに戻りました。GA68 を先に直すか、同じプルリクエストで直します。

```text
export def first :: i64 -> i64 = \n ->
    let xs = [10i64, 20, 30]
    let mut i = n
    let mut cap = 1000000i64
    if i < (cap >>> { cap = 3; 0 }) && i >= 0 && xs[i] > 15 then 1 else 0
```

### 添字のほかに誤る場所と、証明を失う形

- `let _ = k > 0 && { i = 0; true }` の後の `let j = i` では、スライス `ref xs[j..]` の長さが -6 になります（`i` が 9 のとき）。`xs[j]` を読むラムダと、`i` を渡した内部関数の `xs[j]`（`src/ranges_entry.rs` の入口の事実）でも検査が消えます。右辺が `m = xs.length` を実行する形では、`for j in 0 ..< m` の中の `xs[j]` の検査が消えます。どれも、直すとトラップになりました。
- 「対象外」は `for` の範囲の証明を検証済みとしていますが、GA68 の `range_start` と `range_finish` は、その証明が必要な検査を消す例です。
- `if go && { i = 0; true } then xs[i] else 0` は、今は `@no_trap` を付けて受理されますが、直すと `E1031` になります（値は同じです）。この証明を残すなら、`&&` が真の枝と `||` が偽の枝に、右辺の後の状態を渡します。残さないなら、`docs/stability.md` の「既知の例外」に書きます。

### 追加する受け入れ条件

- [x] `between`・`either`・`in_handler` と、ハンドラーの途中で抜けて `finally` が読む形が、native と wasm32 の `-O0`・`-O3` で `index out of bounds` のトラップになる。第 1 引数を `1` にすると 20 を返す。（`tests/bounds_checks.rs` の `ga62_cfg_soundness_retains_bounds_checks_and_entry_facts` で検査保持と native・wasm32 `-O0`・`-O3` 実行を確認）
- [x] `first 9` と `first 100000` がトラップし、`first 1` が 1 を返す。
- [x] `i` を 9 で始めて `let _ = k > 0 && { i = 0; true }` を `k` が 0 で通った後、`let j = i` に続く `ref xs[j..]`、`xs[j]` を読むラムダの呼び出し、`xs[j]` を読む内部関数に `i` を渡す呼び出しが、native と wasm32 の `-O0`・`-O3` でトラップになる。
- [x] 経路 1 と経路 2 の再現プログラム、`between`、`either` の関数の前に `@no_trap` を書くと、どれも `xs[…]` の位置の `E1031` になる。
- [x] `@no_trap` を付けた次の形が、今と同じように受理される: `if go then i = 0 else i = 2` の後の `xs[i]`、`| 1 when { i = 0; true } -> xs[i]`、`{ i = 1; true } && go` の後の `xs[i]`、`i = 1` と `go && { i = 0; true }` の後の `xs[i]`。

### 反例のモデル

反例の核を Lean 4 で書いたモデルは [GA62-appendix-model.md](GA62-appendix-model.md) にあります。

## 実装と検証（2026-12-24）

### 実装内容

「追加の調査結果（2026-12-23）」の設計に従い、`src/ranges_flow.rs` の CFG 走査を修正しました。

1. `TypedExprKind::Binary(BinaryOp::And | BinaryOp::Or, ..)`: 自己末尾再帰の有無にかかわらず常に `Fork`/`Next`/`Join` で短絡経路と右辺経路を合流（`meet`）させました。`Step::Enter(left)`/`Step::EnterElse(left)`/`Step::Leave` は従来どおり `self.self_tail.is_some_and(|plan| plan.has_jump_in(right))` の場合のみ適用し、`CheckSelfTail` を維持しつつ既存の `ranges::tests::a_condition_that_assigns_a_position_opens_no_window_for_it` の `lexer` 期待値および既存 IR を無変更に保ちました。
2. `TypedExprKind::Match` と `Step::Guarded(BTreeSet<usize>)`: `fork.start` を `meet(Some(fork.start.clone()), state)` に変更した上で、当該アームのテスト・束縛・ガードが代入するローカルの `mut_locals` を `fork.start` から削除しました（`between` 修正）。また候補が 2 つ以上ある OR パターンでは、候補内で代入されるローカルの `mut_locals` をガード・本体の前に削除しました（`either` 修正）。
3. `TypedExprKind::Try`: `try` 前の状態への復元は行わず、`body` 終了後（ハンドラ入口および通常出口合流前）に `body` が代入するローカルの `mut_locals` を削除し、`handler` 終了後（`finally` 前）に `handler` が代入するローカルの `mut_locals` を削除しました。
4. `TypedExprKind::SelectWait`: `select.rs` が腕本体を外側 `match` へ移動するため、各腕をソース順に走査して `guard` がある場合は `Fork`/`Next`/`Join` でガード偽（スキップ）経路とガード真（`Enter(guard)` → `channel` → `send` → `Leave`）経路を合流させました。
5. `Walk::visit` の `_ =>` フォールバックおよび `src/ranges_entry.rs` の `SiteRecorder` 連携を監査し、条件付き評価・例外脱出・選択実行を行う `TypedExprKind`（`And`/`Or`、`If`、`Match`、`While`、`ForRange`、`ForEach`、`Try`、`SelectWait`）がすべて個別処理され、`Parallel` を含む残りはいずれも全子式を無条件かつ左から右へ 1 回評価することを確認しました。

### 検証コマンドと結果

- `cargo fmt --all -- --check`: 成功
- `node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: 成功
- `node scripts/slot.mjs -- cargo test --locked --lib ranges::`: 31 passed; 0 failed
- `node scripts/slot.mjs -- cargo test --locked --test suite_numeric bounds_checks::`: 26 passed; 0 failed（新規 `ga62_cfg_soundness_retains_bounds_checks_and_entry_facts` を含む）
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_numeric integer_ranges`: 成功
- `node scripts/slot.mjs -- cargo build --locked && node scripts/slot.mjs -- node tests/features.mjs target/debug/tsuzuri bounds_checks`: `features: 197 cases passed`

### 変更ファイル

- `src/ranges_flow.rs`
- `tests/bounds_checks.rs`
- `_features/_completed/GA62-ranges-flow-cfg-soundness.md`（移動）
- `_features/_completed/GA62-appendix-model.md`（移動）
