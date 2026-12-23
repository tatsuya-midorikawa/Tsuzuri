# GA62: `ranges_flow.rs` の CFG 走査が短絡評価 `&&`/`||`・`match` ガード・`try`・`select` の未実行代入を伝播し、配列境界検査が誤除去されて領域外メモリアクセスになる

| 項目 | 内容 |
| --- | --- |
| ID | GA62 |
| 分類 | 不具合（メモリ安全性の破壊。配列境界検査の誤除去による任意領域外読み書き） |
| 優先度 | P0（安全性の契約に反する。実行時にトラップせず、ヒープ領域外を読み書きする） |
| 規模 | M |
| 依存 | [PW07](../_perfs/_completed/PW07-wave7-general-mechanisms-for-functional-style-parity.md) |
| 関連 | [F12](_completed/F12-bounds-check-elimination.md), [PR15](../_perfs/_completed/PR15-loop-slack-margin-bounds-proofs.md), [PR69](../_perfs/_completed/PR69-self-tail-loop-normalization-before-analyses.md), [PR72](../_perfs/_completed/PR72-facts-across-lambda-and-internal-function-boundaries.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証 `D1_IntervalAndRanges.lean`・`D1_RangesFlowCFG.fst` で発見し、HEAD `bcec3845` のコンパイラで全 4 経路の境界検査誤除去とヒープ領域外読み出しを実証済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（メモリ安全性の欠陥修正。正しい境界検査を復元する） |
| 影響 | `mut` 変数への代入を `&&`/`||` の右辺、`match` の `when` ガード、`try` ブロック、`select` 腕のガード配下に持ち、その変数で配列・スライス・`Vec`・文字列へ添字アクセスする関数（および [PR72](../_perfs/_completed/PR72-facts-across-lambda-and-internal-function-boundaries.md) `ranges_entry.rs` 経由で呼び出される内部関数・クロージャ）。境界検査が消えるのは、配列の最小長が静的に分かり、実行されなかった代入の値が添字の範囲内だと証明できる場合に限る |
| 主な影響ファイル | `src/ranges_flow.rs`（`Walk::run`、`Walk::visit`、`Step::Guarded`）, `src/ranges_entry.rs`, `tests/bounds_checks.rs` |
| 再現 | 「現状」を参照 |

## 現状

`src/ranges_flow.rs` の `Walk::visit` が、制御フローの分岐・例外脱出・ガード付き腕を `Fork`/`Join` なしで線形に走査しているため、**実行されない可能性がある代入（`Step::Assigned`）による `mut_locals` の事実**が後続の式や他分岐へ漏れ出します。同じ走査が扱う範囲・余裕事実（`windows`・`floors`）も漏れる可能性がありますが、再現プログラムで確認したのは `mut_locals` だけです。さらに `SiteRecorder` 経由で [PR72](../_perfs/_completed/PR72-facts-across-lambda-and-internal-function-boundaries.md) の `src/ranges_entry.rs` へ関数入口事実として伝播し、呼び出し先関数の境界検査も誤除去され得ます。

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

- [ ] 経路 1（`&&`/`||`）、経路 2（`match` ガード）、経路 3（`try ... with`）、経路 4（`select` ガード付き腕）の 4 つの再現プログラムすべてで境界検査が保持され、実行時に範囲外アクセスでトラップする（Native・WASM、`-O0`・`-O3`）。
- [ ] 上記 4 経路で代入された変数を内部関数・クロージャへ渡す場合にも、`src/ranges_entry.rs` が誤った入口事実を記録しない。
- [ ] `Walk::visit` の `_ =>` フォールバックに条件付き評価・例外脱出・選択実行をする `TypedExprKind` が残っていない。
- [ ] 既存の `tests/bounds_checks.rs`・`tests/integer_ranges.rs`・`tests/features.mjs` がすべて通過する。

## 対象外

- `interval.rs` のビット演算・シフト区間演算（Lean 4・F* の網羅検証で健全性を確認済み）。
- `ForRange` ループ境界証明（パーサ制約下で Lean 4 の網羅検証を通過済み）。
