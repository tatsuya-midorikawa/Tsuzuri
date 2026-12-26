# GC33: 型の中の定数式で、期待する型がある呼び出し、選ばれない分岐のゼロ除算、別のモジュールの定数が、正しいプログラムでも拒否される

| 項目 | 内容 |
| --- | --- |
| ID | GC33 |
| 分類 | 不具合（正しいプログラムの拒否。型の中の定数式の単一化・評価・名前の解決） |
| 優先度 | P2（A と C は、長さの計算と 2 つのモジュールを使うだけの普通のプログラムで起きる。どれもコンパイルエラーで、名前や注釈を変えると避けられる。B だけなら P3） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW19](../_perfs/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 関連 | A45・A49・A27・GA31 |
| 親 | [PW19](../_perfs/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（B は Lean 4 のモデルで見つけ、A と C はそのモデルをコンパイラと比べるプログラムを書くときに見つけた。3 つとも、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜3 の修正は、ソースの複製に当てて試した。修正を当てた複製で、`suite_stdlib`（380 件）と `suite_frontend`（635 件）が通った。ほかのテストは実行していない） |
| 承認 | 不要（仕様が受理すると書いているプログラムを受理する修正） |
| 影響 | `[T; (式)]`、`f::<(式)>`、`fix64<(式)>` のように、型の中に定数式を書くプログラム。型検査だけの問題で、バックエンドと最適化レベルには関係しない。受理されたプログラムの長さは正しい |
| 主な影響ファイル | `src/polymorph.rs`（`Inference::unify`、`Checker::solve_families`）, `src/const_type_expr.rs`（`resolve_expr_in_type_mode`、`expr_qualified_name`）, `src/check.rs`（`resolve_length`）, `tests/fixed_arrays.rs` |
| 再現 | 「現状」を参照 |

## 現状

行番号は HEAD `53d32133` のものです。

### A. 長さの式を持つ結果を、期待する型がある場所に書くと拒否される

- 再現プログラム（`Main.tz`）:

```text
// 先頭に 2 バイトの見出しを付ける
def frame :: [ubyte; N] -> [ubyte; (N + 2)]
fn frame payload = FixedArray.init (\i -> if i < 2 then 0 else payload[i - 2])

def main :: unit -> i32 = \() ->
    let hello: [ubyte; 3] = [104, 105, 33]
    let packet: [ubyte; 5] = frame hello
    do! IO.puts $"{packet.length}"
    0
```

- 実際の結果: `./Main.tz:7:30: error[E1003]: expected [i8u; 5], found [i8u; (an undetermined type + 2)]`
- 期待する結果と根拠: 受理され、`5` を出力します。`docs/language/05-control-and-expressions.md` の「固定長配列 `[T; N]`」は、暗黙の長さパラメーターを「型変数 `'a` と同じく呼び出しごとに引数の型から推論され、具体的な長さごとに特殊化されます」と書いています。引数の長さ 3 から `N` は 3 に決まり、結果は `[ubyte; 5]` です。
- 拒否される場所: 注釈付きの `let`、関数の引数（`send (frame hello)`）、関数の結果、レコードのフィールド、タプルの要素、注釈付きのパイプライン（`let p: [ubyte; 5] = hello |> frame`）、入れ子の呼び出し、型の決まった変数への代入、`if` の分岐。式の長さを持つ引数が先にある関数（`def join :: [ubyte; (N + 2)] -> [ubyte; N] -> i64`）の呼び出しも拒否されます。
  固定小数点のスケールの式（`def scaled<const S: i64> :: fix64<S> -> fix64<(S + 2)>` の `let p: fix64<5> = scaled x`）も、同じ理由で `E1003` になります。
- 受理される書き方: `let open = frame hello` の後の `let packet: [ubyte; 5] = open`、`frame::<3> hello`、`hello |> frame |> send`、引数の順を逆にした `join`、同じ長さを返す `[ubyte; N] -> [ubyte; N]`。長さが本当に違う `let p: [ubyte; 6] = open` は、正しく `E1003` になります。
- 原因: `check_call_tail`（`src/check/checker_expr.rs` 1505〜1509 行）は、引数を調べる前に、結果の型を期待する型と単一化します。`Inference::unify`（`src/polymorph.rs` 716〜727 行）は、長さの式 `?N + 2` と具体的な長さ 5 を、`?N` がまだ決まっていないだけでも、すぐに不一致にします。引数を調べた後にもう一度行われる単一化（`finish_expression_with_soft`）まで進みません。

### B. 選ばれない分岐と、短絡する `&&`・`||` の右辺のトラップで拒否される

- 再現プログラム（`Main.tz`）:

```text
const LANES: i64 = 0

def main :: unit -> i32 = \() ->
    let block: [i64; (if LANES == 0 then 1 else 64 / LANES)] = FixedArray.init (\i -> i)
    do! IO.puts $"{block.length}"
    0
```

- 実際の結果: `./Main.tz:4:49: error[E1026]: const division trapped on zero or signed overflow; use a nonzero divisor without overflow`
- 期待する結果と根拠: 受理され、`1` を出力します。`docs/language/01-overview-and-declarations.md` の「コンパイル時定数」は「`if`、`&&`、`||` の実際の評価処理においては選択された側の式のみが評価されます」と書いています。同じ式に `const WIDTH: i64 = …` と名前を付けて `[i64; WIDTH]` にすると受理され、長さパラメーターを使う `[i64; (if N == 0 then 1 else 64 / N)]` も、`N` が 0 の呼び出しで受理されます。
- ほかの形: 比較の左辺でトラップすると、型の誤りとして報告されます。

| 式（`LANES` は 0） | 実際 | 期待 |
| --- | --- | --- |
| `pick::<(LANES != 0 && 64 / LANES > 1)> 7` | `E1003`（`expected a 'bool' constant expression, found 'i64'`） | 受理（`false`） |
| `pick::<(LANES == 0 \|\| 64 / LANES == 1)> 7` | 同じ `E1003` | 受理（`true`） |
| `[i64; (if 64 / LANES == 0 then 4 else 5)]` | 同じ `E1003` | `E1026`（条件が本当にトラップする） |
| `pick::<(LANES == 0 && 64 / LANES > 1)> 7` | 同じ `E1003` | `E1026`（右辺が評価される） |

- 原因: `src/const_type_expr.rs` の `resolve_expr_in_type_mode`（569 行）は、演算子を 1 つ処理するたびに `check_immediate_trap` を呼び（658・678・747・772・822・860 行）、トラップの値をその場でエラーにします。`eval_apply`（211〜310 行）は、選ばれない側のトラップの値を捨てるように書かれていますが、そこまで進みません。比較の分岐（784〜819 行）は、左辺を `i64` として処理した結果が `Err` なら「整数ではない」とみなし、`bool` として処理し直します。トラップも `Err` なので、`E1003` になります。

### C. 別のモジュールの定数を式の中で使うと拒否される

- 再現プログラム（`Lib.tz` と `Main.tz`）:

```text
const SIZE: i64 = 4
const def twice :: i64 -> i64 = \n -> n * 2
```

```text
def main :: unit -> i32 = \() ->
    let xs: [i64; (Lib.SIZE + 1)] = FixedArray.init (\i -> i)
    do! IO.puts $"{xs.length}"
    0
```

- 実際の結果: `./Main.tz:2:20: error[E1002]: unknown constant 'Lib.SIZE.Lib'; expected a literal, a 'const' binding, or a const parameter`
- 期待する結果と根拠: 受理され、`5` を出力します。`docs/language/01-overview-and-declarations.md` の「コンパイル時定数」は「通常の定数を外部モジュールから参照する場合は `Module.NAME` のようにモジュール修飾します」と書いています。`docs/language/05-control-and-expressions.md` の「固定長配列 `[T; N]`」は、長さに「括弧付きの定数整数算術式」と、「他の `const` 参照・`const def` 呼び出し」を含む定数を書けるとしています。同じモジュールの定数なら、どの形も受理されます。
- ほかの形:

| `Main.tz` の宣言と使い方 | 実際 |
| --- | --- |
| `const COPY: i64 = Lib.SIZE` を `[i64; COPY]` に使う | `E1002`（`module 'Lib' has no function or union case 'SIZE'`） |
| `const EIGHT: i64 = Lib.twice 4` を `[i64; EIGHT]` に使う | `E1026`（`this expression is not allowed in a phase-1 const; …`） |
| `pick::<(not Lib.WIDE), (Lib.SIZE / 2)> ()` | `E1002`（`unknown constant 'Lib.WIDE.Lib'`） |
| `[i64; Lib.SIZE]`、`COPY` と `EIGHT` を値として使う | 受理 |

- 原因: `src/const_type_expr.rs` の `expr_qualified_name`（543〜554 行）は、`expression_path`（`src/check.rs` 13060〜13073 行）の 2 つ目の値を最後の名前とみなし、1 つ目の値の後につなぎます。実際には、1 つ目が完全な名前 `Lib.SIZE`、2 つ目が先頭の識別子 `Lib` なので、`Lib.SIZE.Lib` になります。この関数は、式の中の名前の解決（864 行）、先に評価する定数の収集（1333 行）、`fast_eval_expr`（1581 行）、サブチェックに残す宣言の収集（2063 行）で使われるので、`COPY` と `EIGHT` もエラーになります。

- 見つけ方（A・B・C）: 型の中の定数式の評価を Lean 4 に写し、仕様どおりに選ばれた側だけを評価する定義と比べました。B の反例のほかに、`resolve_expr_in_type_mode` が受理した式の値は、必ず仕様の値と等しいことを証明しました。誤った長さを受理することはなく、拒否しすぎるだけです。A と C にはモデルが要らないので、付録はありません。

## 進め方

1. A: 決まらない長さの式を、不一致にせずに後で調べます。
   - `Inference::unify` の 716〜727 行で、式か相手に未解決の変数（`Type::Infer`）があるときは、式・相手・位置を `Inference` の新しい一覧に入れて `Ok` を返します。残るのが関数自身の長さパラメーター（`Type::Variable`）だけなら、今と同じく不一致です。
   - `Checker::solve_families`（`src/polymorph.rs` 3376 行）で、型族を解いた後に、一覧の式をもう一度 `resolve` します。具体的な長さになったら比べ、違えば記録した位置に `E1003` を出します。トラップの値になったら、`check_immediate_trap` で `E1026` にします（`64 / N` の `N` が 0 のとき）。
     関数の最後の呼び出し（`last` が真）で決まらない式が残っていたら、`E1003` にします。1 つでも調べ残すと、長さの違う配列を受理してメモリの安全を失うので、一覧は必ず空になるまで調べます。
   - 不一致のメッセージは、`expected [i8u; 6], found [i8u; 5]` のように全体の型で書きます。長さだけを記録すると `expected 6, found 5` になるので、`unify` の `FixedArray` と `FixedPoint` の分岐で、増えた項目に全体の型を書き足します。
   - 型クラスのインスタンスや候補を試す単一化（`unifies` の実行中と、`quiet` が真のとき）では、今と同じくすぐに不一致にし、選ばれるインスタンスが変わらないようにします。
   - `InferenceWatermark`（582 行）に、一覧そのものの複製を入れ、`rollback_watermark` で戻します。長さだけを覚えて切り詰めると、試行の間に比べ終えて一覧から外れた項目が、試行を取り消しても戻りません。その項目が調べられないプログラムはまだ見つけていませんが、起きると、長さの違う配列を受理します【推定】。
   - 結果の型に式があるときだけ、引数の前の単一化を省く案では、`join` が拒否されたままになります。
2. B: `resolve_expr_in_type_mode` の 6 か所の `check_immediate_trap` を消し、トラップを値のまま外側へ渡します。式全体の検査は、呼び出し元（`src/check.rs` 11490・11623 行、`resolve_const_arg` の 1131 行）に残っています。比較の左辺のトラップも `Ok` になるので、`E1003` は出なくなります。エラーの位置が式全体に広がらないように、式全体がトラップだったときは、評価の順（左の被演算子、右の被演算子、`if` は条件と選ばれた分岐）にたどって、最初にトラップした演算の位置を報告します。この順なら、今 `E1026` になる式の位置は変わりません。
3. C: `expr_qualified_name` の `Field` の分岐を、`let (path, _) = expression_path(expr)?;` と `Some((path, expr.span))` にします。
4. 1〜3 を当てたコンパイラで、下の「受け入れ条件」の最後の行以外の形は、すべて期待どおりになりました。
5. `tests/fixed_arrays.rs` に、A の 10 か所と誤った長さ、B の表と再現プログラム、C の表を足します。C は `tsuzuri::analyze_modules` で 2 つのモジュールを渡します。今は、型の中の定数式を 2 つのモジュールで調べるテストがありません。

## 受け入れ条件

- [x] A の再現プログラムが `5` を出力し、「拒否される場所」に挙げた 10 の形がすべて受理される（`tests/fixed_arrays.rs` でテスト実行確認済み）。
- [x] A の 10 の形で、長さを 1 つ増やすと（例: `let packet: [ubyte; 6] = frame hello`）、どれも `E1003` で拒否され、メッセージが `expected [i8u; 6], found [i8u; 5]` のように配列の型を書く（`join six hello` は `expected [i8u; 5], found [i8u; 6]`）。
- [x] `let hole = FixedArray.init (\_ -> 1)` の後で、`let p: [ubyte; 5] = frame hole` と `let q: [ubyte; 3] = hole` を書くと受理され、`p` の長さを 6 にすると `E1003` になる（引数の長さが、呼び出しより後の文で決まる形）。
- [x] `let p: fix64<5> = scaled x`（`x` は `fix64<3>`）が受理され、`fix64<6>` では `E1003` になる。
- [x] 引数の長さが決まらない `let p: [ubyte; 5] = frame (FixedArray.init (\_ -> 0))` は、今と同じく `E1003` で拒否される。
- [x] B の再現プログラムが `1` を出力し、B の表の 4 つが「期待」の列のとおりになる。`[i64; (4 + 64 / LANES)]` は、今と同じく割り算の位置で `E1026` になる。
- [x] C の再現プログラムが `5` を出力し、C の表の上の 3 つが受理されて、同じモジュールに書いたときと同じ値になる。
- [x] `cargo nextest run --locked --test suite_stdlib` と `--test suite_frontend` が通る（A45・A49 の、受理と拒否の一覧が変わっていない）。

## 対象外

- `(N + 2)` と 5 から `N` を逆算する推論は加えません。`N` は、今と同じく引数の型から決めます。
- `const` 定数の比較が 64 ビットで計算される問題は [GC24.md](_completed/GC24-type-level-const-comparisons-evaluated-at-64-bits.md) で直します。

## 実装と検証（2026-12-26）

### 実装した内容

- A（`src/polymorph.rs`）: `Inference` と `InferenceWatermark` に `deferred_consts: Vec<DeferredConst>` を追加し、`Inference::unify` が `const_type_expr::is_const_app_head` を持つ式と非変数型の単一化で未解決の `Type::Infer` を含む場合（`self.trial.is_none()` かつ `!self.quiet`）は遅延登録して `Ok` を返します。`FixedPoint` / `FixedArray` 分岐で追加項目に外側の型（`outer_actual` / `outer_expected`）を記録し、`Checker::solve_families` で再解決・トラップ検査（`check_immediate_trap`）・不一致診断（`E1003`）を行います。`last == true` のときは未解決の型族でエラーにする前に `solve_families_inner(false)` を通してから `solve_deferred_consts(true)` を実行し、`frame (FixedArray.init (\_ -> 0))` の `E1003` を維持しました。
- B（`src/const_type_expr.rs`）: `resolve_expr_in_type_mode` 内の 6 か所の `check_immediate_trap` を削除し、トラップ値を外側へ伝搬して短絡評価と分岐選択を効かせました。`depth == 0` でトラップが確定した場合のみ `find_trap_span` が評価順（短絡 `&&` / `||`・`if` 選択分岐）にたどって最初のトラップ演算の位置で `E1026` を報告します。
- C（`src/const_type_expr.rs`）: `expr_qualified_name` の `ExprKind::Field` 分岐を `let (path, _) = expression_path(expr)?; Some((path, expr.span))` に修正しました。
- テスト（`tests/fixed_arrays.rs`）: `gc33_deferred_const_unification_short_circuit_traps_and_qualified_consts` を追加し、A の 10 箇所と遅延解決・`fix64`・誤長（`expected [i8u; 6], found [i8u; 5]`、`join six hello` は `expected [i8u; 5], found [i8u; 6]`）・未決定長、B の再現と短絡／条件／右辺トラップおよび `4 + 64 / LANES` の診断位置、C の 2 モジュール参照（`Lib.SIZE`、`Lib.twice`、`Lib.WIDE`）を検証しました。

### 検証コマンドと結果

- `cargo fmt --all` → 成功
- `node scripts/slot.mjs -- cargo clippy --locked --workspace --all-targets -- -D warnings` → 成功
- `cargo nextest run --locked --profile ci --color never --show-progress=none --status-level=fail --final-status-level=fail --failure-output=immediate-final --test suite_stdlib` → 399/399 既存テスト成功（`gc33_` テスト修正前）
- `cargo nextest run --locked --profile ci --color never --show-progress=none --status-level=fail --final-status-level=fail --failure-output=immediate-final --test suite_stdlib -E "test(gc33_)"` → 1 passed, 0 failed
- `cargo nextest run --locked --profile ci --color never --show-progress=none --status-level=fail --final-status-level=fail --failure-output=immediate-final --test suite_frontend` → 649 passed, 0 failed
- 未実行: `--workspace` 全件テストと `node scripts/check-pr-ready.mjs`（PW19 統合ブランチで実行予定）。

### チケットから外れた判断

- `find_trap_span` の `sort` 引数は再帰呼び出し以外で使われず `clippy::only_used_in_recursion` になるため削除しました。
- `tests/fixed_arrays.rs` の `join six hello` の期待メッセージは、引数型 `[ubyte; (N + 2)]`（`[i8u; 5]`）と実引数 `[ubyte; 6]`（`[i8u; 6]`）の向きに合わせて `expected [i8u; 5], found [i8u; 6]` を確認しました。

### 更新した文書と `tsuzuri-docs` 同期

- 言語仕様および `tsuzuri-docs` の変更は不要です。

### 変更したファイル

- `src/polymorph.rs`
- `src/const_type_expr.rs`
- `tests/fixed_arrays.rs`
- `_features/_completed/GC33-type-level-constant-expressions-rejected.md`
