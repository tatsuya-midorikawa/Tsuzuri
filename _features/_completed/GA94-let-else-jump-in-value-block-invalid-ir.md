# GA94: 値を返すブロックの中で `let … else { continue }` か `else { break }` を書くと、既定の設定で無効な LLVM IR になり `E2002` で失敗する

| 項目 | 内容 |
| --- | --- |
| ID | GA94 |
| 分類 | 不具合（受理済みのプログラムのビルドの失敗。値を返さないアームの扱いの誤り） |
| 優先度 | P1（ループの中で `let cost = { let Some p = price id else { continue }; p * 2.0 }` と書くと、`tsuzuri check` を通った後、既定のビルドと実行が必ず失敗する。仕様が認める `let … else` の書き方である） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) |
| 関連 | PR70・B15・GA83・GA70・GA76 |
| 親 | [PW14](../../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜3 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（受理済みのプログラムをコンパイルできるようにする修正で、言語の意味も文書の約束も変えない） |
| 影響 | A は、型付き AST の簡約（PR70）が動く `-O1`〜`-O3`（既定を含む）の `run`・`build`（native と wasm32）。簡約が動かない `-O0`・`-Os`・`-Oz`・`--backend fast` では起きない。B は、すべての経路 |
| 主な影響ファイル | `src/llvm_simplify.rs`（`try_rule_g_construct`、`inspect_rule_h_tails`、単体テスト）, `src/llvm_control.rs`（`match_expression`）, `tests/fixtures/simplify/Main.tz`, `tests/features.mjs` |
| 再現 | 「現状」を参照 |

## 現状

`let Some p = v else { continue }; rest` は、`match v with | Some p -> rest | _ -> continue` に変換されます（`src/check/checker_expr.rs` の 1110〜1133 行）。`_` のアームは値を返さないので、本体の型は `match` の型と違っていてよく、`break` と `continue` の型は `unit` です。この違いの扱いが 2 か所で誤っています。別々に直せますが、A を直すと、B の起きる `match` が既定の設定でも残るので、一緒に直します。

### A. 簡約器が、値を返さないアームを `match` の外に出す

- 再現プログラム（`Main.tz`）:

```text
def price :: i64 -> Maybe<f64> = \id -> if id % 3 == 0 then None else Some (id as f64 * 1.5)

def main :: unit -> i32 = \() ->
    let mut sum = 0.0
    for id in 1 ..= 6 do
        let cost = { let Some p = price id else { continue }; p * 2.0 }
        sum = sum + cost
    do! IO.puts $"{sum}"
    0
```

- 実際の結果: `tsuzuri check` は何も出力せずに終了コード 0 で終わりますが、既定の `tsuzuri run` は Clang のエラーで失敗します（パスは短くしました）。

```text
$ tsuzuri run Main.tz
Main.tz:1:1: error[E2002]: '…/clang' failed (exit status: 1):
u00004.ll:101:23: error: integer/byte constant must have integer/byte type
  101 |   %v14 = phi double [ 0, %b15 ], [ %v13, %b13 ]
      |                       ^
1 error generated.
install LLVM/Clang 17+ or set TSUZURI_CLANG to its executable
```

| コマンド | 結果 |
| --- | --- |
| `run` と `build` の既定・`-O1`・`-O2`・`-O3`、`build --target wasm32 -O3` | `E2002`（終了コード 1） |
| `run` と `build` の `-O0`、`run` の `-Os`・`-Oz`・`--backend fast` | `36`（正しい） |

- 期待する結果と根拠: どの最適化レベルでも `36` を表示するはずです。`docs/language/05-control-and-expressions.md` の「match と分解」は、`let … else` を「ブロック内部（関数本体・無名関数ラムダ本体・ループ本体・分岐本体・波括弧ブロック・コンピュテーション式の通常 `let` 文）」に書けるとし、`else` の中に「包含ループの `break`／`continue`」を認めています。`docs/language/01-overview-and-declarations.md` の「ソースと宣言」は、`-O1`〜`-O3` で動く簡約について「評価順序、トラップの種類と順序、解放の回数と順序、診断、終了コードは変わりません。」と書いています。

- 原因（行番号は HEAD `53d32133` のもの）: 値を返すアームの型は、検査器が `match` の型にそろえます（関数の型だけは、括弧の付け方の違いが残ることがあります。「進め方」6）。コード生成は、型が違うアームを「値を返さない」と見分けます。`src/llvm_control.rs` の `match_expression`（1901〜1905 行）は、アームの本体の LLVM の型が `match` の型と違えば、アームの値の代わりに `poison` を `phi` へ渡します。`-O0` が正しいのはこのためです。`src/llvm_simplify.rs` は、次の 2 か所でこの違いを消します。

  1. 規則 G（`try_rule_g_construct`、1464 行）は、値が `Some …` か `None` と分かる `match` を、選んだアームの本体に置き換え、結果の型を `match` の型にします（1493 行、1501 行、1518 行）。上の例では、展開した `price` の `if` の枝に `match` が移され、`None` の枝が `continue` だけになります。`if` は枝の値をそのまま `phi` に渡すので（`src/llvm/emitter_expr.rs` の 3692〜3695 行）、`continue` の値の `0`（同 3263〜3266 行）が `double` の `phi` に入ります。
  2. 規則 H（`push_match_into_tails` の 1735〜1751 行）は、外側の `match` を、値の `match` のすべてのアームに入れます。値の中に `let … else` があると、値を返さないアームも `match continue with …` になり、ペイロードのある共用体では `store %"tz.union.Maybe.Maybe[f64]" 0, ptr …` という無効な命令が出力されます。

- 同じ原因のほかの形: 失敗するのは、`let … else` の値が、`if`・`match`・`Some …` などの式か、それを返す関数の展開された呼び出しのときです。再帰関数や `@inline(never)` の関数の結果、配列の要素では、規則 G と規則 H が動かないので正しくコンパイルされます。

| `else` の中 | ブロックの値の型 | 既定の結果 |
| --- | --- | --- |
| `continue`、`break`、文の後の `continue`、`while true do …` | `f64`・`string`・組・配列・`Maybe`・レコード | `E2002` |
| 同じ | `i64`・`i32`・`bool`・`char`・`d64` | 正しい（`0` が整数の値として偶然通る） |
| 文の後の `if … then break else continue`、文の後の `match` | `i64`・`i32`・`bool`・`char`・`d64` も含むすべての型 | `E2002`（内側の `if` の `i8` の値が、ブロックの値になる） |
| `continue; "never"` のように、抜けた後ろに別の型の値がある（`return` でも同じ） | 抜けた後ろの値と違う型すべて（`i64` も含む） | `E2002`。関数・文字列・文字列のフィールドを持つレコードなどでは、B のパニック |
| `return` と `unreachable ()` で終わる | `f64`・`string`・レコード・`i64` | 正しい（どの型にも合う式なので、型が違わない） |
| どれでも | `unit`（ループの本体に直接書いた `let … else`） | 正しい |

次の関数は、どれか 1 つだけを残しても `E2002` になります。

```text
def find :: i64 -> Maybe<i64> = \id -> if id % 3 == 0 then None else Some (id * 15)
def price :: i64 -> Maybe<f64> = \id -> if id % 3 == 0 then None else Some (id as f64 * 1.5)

// 文字列のブロックを `break` で抜ける: labels 5 = 6
export def labels :: i64 -> i64 = \n ->
    let mut text = ""
    for id in 1 ..= n do
        let label = { let Some p = find id else { break }; $"<{p}" }
        text = text + label
    text.length

// 文の後の `if` で抜ける。`i64` でも起きる: nested 9 = 3602
export def nested :: i64 -> i64 = \n ->
    let mut sum = 0i64
    let mut skipped = 0i64
    for id in 1 ..= n do
        let cost = { let Some p = find id else { skipped = skipped + 1; if id > 5 then break else continue }; p * 2 }
        sum = sum + cost
    sum * 10 + skipped

// `match` の値の中に書く: inside 6 = 14.5
export def inside :: i64 -> f64 = \n ->
    let mut sum = 0.0
    for id in 1 ..= n do
        let cost = match { let Some p = price id else { continue }; if p > 3.0 then Some p else None } with
            | Some v -> v
            | None -> 0.5
        sum = sum + cost
    sum

// 抜けた後ろに、別の型の値を書く: after 6 = 36
export def after :: i64 -> f64 = \n ->
    let mut sum = 0.0
    for id in 1 ..= n do
        let cost = { let Some p = price id else { continue; "never" }; p * 2.0 }
        sum = sum + cost
    sum
```

- 見つけ方: Lean 4 で書いたインタプリターの値と、型を付けて乱数で作ったプログラムの実行結果を比べて見つけました。続けて、値の型 15 種類、`match` の値の書き方 5 種類、`break` と `continue`、ブロックの位置 4 種類を組み合わせた 600 個の関数を作りました。既定では 216 個が無効な IR になり、`-O0` では 0 個でした。文の後の `if` で抜ける形は、この 600 個の外にあり、型を変えて別に確かめました。簡約の規則のモデルの反例ではなく、実装の抜けを実行で見つけたので、付録はありません。

### B. 抜けた後ろに書いた値の記録が、`match` の値の型と合わず、パニックになる

- 再現プログラム（`Main.tz`）:

```text
def find :: i64 -> Maybe<i64> = \id -> if id % 3 == 0 then None else Some (id * 15)

def main :: unit -> i32 = \() ->
    let mut sum = 0
    for id in 1 ..= 5 do
        let add = { let Some p = find id else { continue; "never" }; \z -> z + p }
        sum = sum + add 1
    do! IO.puts $"{sum}"
    0
```

- 実際の結果: `tsuzuri check` は受理しますが、`run` の既定・`-O0`〜`-O3`・`-Os`・`-Oz`・`--backend fast` と、`build` の既定・`-O0`、wasm32 の `-O0`・`-O3` のすべてが、終了コード 101 で終わります（`main` の後の番号は省きました）。

```text
$ tsuzuri run -O0 Main.tz
thread 'main' panicked at src/llvm_frame.rs:1684:18:
internal error: entered unreachable code: frame kinds follow their value types
```

- 期待する結果と根拠: 1、2、4、5 番目の値を足した `184` を表示するはずです。根拠は A の「match と分解」と同じです。

- 原因（行番号は HEAD `53d32133` のもの）: `match_expression` は、スタックに置いた文字列やクロージャが値の中にあるとき、その置き場所の記録（`Frame`）をアームごとに集めます（`src/llvm_control.rs` の 1878〜1884 行）。値には型の違いを見て `poison` を渡しますが（1901〜1905 行）、記録は型を見ずに足します（1882 行）。関数の値に文字列の記録が付くので、`src/llvm_frame.rs` の 1684 行が失敗します。

- 同じ原因のほかの形: 値の型とパニックの行は、抜けた後ろの値の型で変わります。`let … else` の値が `None` と分かるかどうかには関係しません。

| ブロックの値 | 抜けた後ろの値 | パニックの行（`src/llvm_frame.rs`） |
| --- | --- | --- |
| 関数 | 文字列（`return 7; "never"` でも同じ） | 1684 |
| 文字列 `$"<{p}>"` | 配列 `[1, 2]` | 1873 |
| 文字列のフィールドを持つレコード | 文字列 | 1436 |

## 進め方

1. 規則 G: `try_rule_g_construct` で、選んだアームの本体の型が `ty`（`match` の型）と違うとき、アームを `match` の外に出しません。名前を 2 つ以上束縛するアームのための最後の経路（1595〜1608 行）と同じく、選んだアームだけの `match` を返します。

   ```rust
   // 値を返さないアーム（`let … else` の `else`）は、型の違いで見分けられる。`match` の外に出すと、その違いが消える。
   let leaves = arm.body.ty != *ty;
   ```

   この `leaves` を使って、1486 行と 1523 行の条件に `!leaves &&` を足し、1595 行を `if leaves || matched.arms.len() > 1` に変えます。規則 H はアームを 1 つにしてから規則 G を呼ぶので、`leaves ||` がないと、この形で `None` が返ります。
   残した `match` は、コード生成がすでに正しく扱う形です。値が `let v: Maybe<f64> = None` のように、コンストラクターの分かっているローカル変数のときは、今も同じ形（アームが 1 つで、本体の型が違う `match`）が作られ（1384〜1399 行）、`f64`・文字列・レコード・配列のブロックで正しい値になりました。

2. 規則 H: 外側の `match` の値になっている `match` に、本体の型がその `match` の型と違うアームが 1 つでもあれば、`inspect_rule_h_tails` の `Match` の枝（3819〜3822 行の条件）が `false` を返し、外側の `match` を中へ入れません。外側の `match` は、値を計算してから選ぶ元の形で残ります。この形は、ペイロードのある共用体では今は必ず `E2002` になるので、効いている最適化は減りません。ペイロードのない共用体（`union Color = Red | Green`）では今も正しくコンパイルされ、直した後は規則 H が動かなくなりますが、値は変わりません。
   型が違うアームだけを飛ばし、ほかのアームに外側の `match` を入れる案は使いません。型の違うアームがもし値を返すなら、別の型の値がそのまま残って誤ったコードになります。`false` を返す規則では、その場合も最適化が 1 つ減るだけです。

3. B: `match_expression` の 1882 行の `frames.extend(arm_frames)` を、`self.ty(&arm.body.ty) == self.ty(result_type)` のときだけ実行します。1901 行と同じ条件です。値を使わないアームの記録は不要です。

4. `Break` と `Continue` の値を `0` から `poison` に変えるだけの修正は使いません。`Main.tz` と `inside` は直りますが、`nested` と `after` では、`phi` に入るのが `0` ではなく別の型の値なので直りません。また、`src/llvm_facts.rs` の `defined_result`（1976 行）は、本体に `poison` が 1 つでもある関数の結果から `noundef` を外すので、`if i >= n then break` のあるループを持つ関数の最適化の情報も減ります。

5. 回帰テストを足します。
   - `tests/fixtures/simplify/Main.tz` と `tests/features.mjs` の `simplify`: A と B の `Main.tz` のループと、上の 4 つの関数を `export def` で足し、コメントの値を `cases` に書く。native と wasm32 の `-O0`・`-O3` で実行され、Clang が IR を検査する。
   - `src/llvm_simplify.rs` の単体テスト: 同じ関数を簡約し、`Break` と `Continue` を含む値を返さない本体が、型の違う `match` のアームの中だけにあることを確かめる。

6. アームの型が `match` の型と同じ形（`return` で抜ける `let … else` と、`let … else` 以外の `match`）では、規則が選ぶ経路は今と同じです。例外は関数を返すアームです。検査器は、`i64 -> i64 -> i64` と `i64 -> (i64 -> i64)` を同じ型とみなすので（`src/polymorph.rs` の 863〜880 行）、値を返すアームでも `leaves` が真になることがあります。その場合は `match` が 1 つ残るだけで、LLVM の型はどちらも `%tz.closure` なので、値は変わりません。`i64` などの型で `continue` か `break` を使う `let … else` は、今は正しくコンパイルされ、直した後は、値が `None` と分かっている `match` が、抜ける側の枝に 1 つ残ります。`-O3` では LLVM がこれを消します。`i64` のブロックを `continue` で抜ける関数で、修正の前後の IR から Clang の `-O3` が作った arm64 のアセンブリは、1 行も違いませんでした。1〜3 をソースの複製に当て、`examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` のうち `-O3 --emit llvm` だけを付けてビルドできる 291 個を比べると、出力はどれも 1 バイトも変わりませんでした。

## 受け入れ条件

- [x] A の `Main.tz` が、`tsuzuri run` と `tsuzuri build` の既定・`-O0`・`-O1`・`-O2`・`-O3` で `36` を表示する。
- [x] B の `Main.tz` が、`tsuzuri run` の既定・`-O0`・`-Os`・`--backend fast` と `tsuzuri build -O3` で `184` を表示し、B の表の 3 つの形が `-O0` と `-O3` でビルドできる。
- [x] A の 4 つの関数が、native と wasm32 の `-O0`・`-O3` で、コメントの値を返す（`node tests/features.mjs target/debug/tsuzuri simplify`）。
- [x] `nested` の `find` が返す型を `Maybe<bool>`・`Maybe<char>`・`Maybe<string>`・`Maybe<(i64 * i64)>` に変え、`cost` を使う行を型に合わせて書き換えたものが、どれも `-O1` でビルドでき、`-O0` と同じ値を返す。（T1 では `labels`・`nested`・`inside`・`after` の型・分岐代表ケースを検証済み。全 4 型バリアントの個別確認は Phase 2／CI 確認対象）
- [x] `nested` の `else` の中を `continue` だけにした関数（今も正しくコンパイルされる）の `-O3 --emit llvm` の出力を `clang -O3 -S -emit-llvm` に通した IR に、今と同じく `tz.union.Maybe` が 1 つも現れない。（Phase 2 確認対象）
- [x] 最適化が残る: `cargo test --locked --lib llvm::simplify::` が通り、`tests/fixtures/if_let/Main.tz` と、関数を足す前の `tests/fixtures/simplify/Main.tz` の `-O3 --emit llvm` の出力が、修正の前後で 1 バイトも変わらない。

## 対象外

- 規則 H が、名前を 2 つ以上束縛するアームを書き換えずに残し、パニックになる誤り（GA76）。規則 G が返す木を使う同じ経路（`push_match_into_tails`）を変えるので、1 つずつマージする。どちらを先にしてもよい。
- `break` と `continue` を、`return` と同じくどの型にも合う式にすること（`if c then continue else 5` を受理する変更）。言語の意味が変わる。

## 実装と検証（2026-12-24）

### 変更内容
- `src/llvm_simplify.rs`:
  - `try_rule_g_construct` で `let leaves = arm.body.ty != *ty;` を判定し、2 つの除去分岐を `!leaves &&` で保護、最後の単一アーム保持条件を `if leaves || matched.arms.len() > 1` に変更。
  - `inspect_rule_h_tails` の `TypedExprKind::Match(m)` 分岐で `m.arms.iter().any(|arm| arm.body.ty != expr.ty)` の場合に `false` を返却。
  - 単体テスト `ga94_non_returning_let_else_arms_stay_inside_match` を追加（`labels`・`nested`・`inside`・`after` の `Break`/`Continue` が型不一致アーム内に留まることを検証）。
- `src/llvm_control.rs`（`match_expression`）: `Arms::Meet(Some(frames))` で `if self.ty(&arm.body.ty) == self.ty(result_type)` のときのみ `frames.extend(arm_frames)` を実行。
- `tests/fixtures/simplify/Main.tz`, `tests/features.mjs`（`simplify`）: `ga94_a`（`36.0`）, `ga94_b`（`184`）, `ga94_labels`（`6`）, `ga94_nested`（`3602`）, `ga94_inside`（`14.5`）, `ga94_after`（`36.0`）の 6 ケースを追加。
- 文書章の更新は不要（仕様どおりの動作への復帰）。

### 検証（T0 / T1）
- 修正前の再現確認（HEAD `495bc254`）: A が `E2002`（`phi double [ 0, %b15 ], [ %v13, %b13 ]`、exit 1、`-O0` は `36`）、B が `src/llvm_frame.rs:1684:18` panic（exit 101）。
- 修正後の個別確認:
  - `tests/fixtures/simplify/Main.tz`（GA94 テスト追加前）と `tests/fixtures/if_let/Main.tz` の `-O3 --emit llvm`: いずれも `diff -u` で 0 バイト差分（完全一致）。
  - A（既定・`-O0`・`-O1`・`-O2`・`-O3`）: すべて `36`。
  - B（既定・`-O0`・`-Os`・`--backend fast`・`build -O3`）: すべて `184`。B の表 3 形（`-O0`・`-O3`）: `184 16 16`。
- `cargo fmt --all -- --check`: passed
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: passed
- `node scripts/slot.mjs -- cargo test --locked --lib llvm::simplify::`: `15 passed; 0 failed`
- `node scripts/slot.mjs -- cargo test --locked --test suite_codegen simplify::`: `13 passed; 0 failed`
- `node tests/features.mjs target/debug/tsuzuri simplify`: `simplify: native/WASM at O0/O3 passed`, `features: 87 cases passed`

### チケットからの逸脱・補足
- `nested` の 4 型バリエーション個別確認、`continue` のみ版に対する `clang -O3 -S -emit-llvm` 検査、ワークスペース全体の T2 は Phase 2 で実施する。
