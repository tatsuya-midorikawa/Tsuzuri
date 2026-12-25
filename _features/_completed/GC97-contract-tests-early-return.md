# GC97: 早期 `return` のある関数の契約を `tsuzuri test --contracts test` が誤って判定するか `E1003` で拒否し、関数値を返す関数では `tsuzuri run` が `@ensures` の検査を飛ばす

| 項目 | 内容 |
| --- | --- |
| ID | GC97 |
| 分類 | 不具合（A・B は契約のテストの生成の誤り、C は最適化による `@ensures` の検査の漏れ） |
| 優先度 | P1（C は、`tsuzuri run` の既定の設定で、契約に反した値がトラップせずに呼び出し元へ渡る。`@ensures`、関数値の戻り値、早期 `return` の 3 つがそろったときだけ起きる。A と B だけなら P2 で、早期 `return` を使う普通の関数で契約のテストの結果が誤るか、プロジェクトのテスト全体が止まる） |
| 規模 | S |
| 依存 | GD80（先に直す。「進め方」1 が契約のテストの本体も `$contract.result` に束縛するので、直す前は、早期 `return` の値を使う `@ensures` の添字の境界検査が契約のテストでも消える） |
| 後続 | [PW14](../../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) |
| 関連 | A21・B11・A49・PR70 |
| 親 | [PW14](../../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（契約のある関数を列挙し、生成されたテストの結果を総当たりと比べて見つけ、別の担当が最初から再現して確かめた。C はレビューで見つけた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様が定める判定に直す修正で、言語の意味も文書の約束も変えない） |
| 影響 | A・B は `tsuzuri test --contracts test` が契約から生成するテスト。C は、契約を検査するビルド（`tsuzuri run` の既定、`build --contracts check`）の `-O1`〜`-O3`（native の 3 つと、wasm32 の `-O3` で確かめた）。C は `-O0`・`-g`・`--backend fast`・`tsuzuri test` では起きない |
| 主な影響ファイル | `src/contracts.rs`（`property_test`）, `src/check/checker_expr.rs`（`block_bindings`）, `src/llvm/emitter_expr.rs`（`bind_with_next`）, `src/llvm_simplify.rs`（`rewrite_block`）, `tests/contracts_property.rs`, `tests/contracts.rs` |
| 再現 | 「現状」を参照 |

## 現状

`tsuzuri test --contracts test` は、契約のある関数 `f` ごとに、同じ引数を受け取って `Maybe<bool>` を返す関数 `$contract_f` を作ります。`None` は「引数が `@requires` を満たさない」、`Some b` は「`@ensures` の結果が `b`」です。`$contract_f` は `f` の本体の複製を含み、その中の早期 `return` の扱いに 2 つの誤り（A・B）があります。C は `check` モードの誤りで、原因は別ですが、同じ束縛 `$contract.result` を扱うのでここで一緒に直します。行番号は HEAD `53d32133` のものです。

### A. `return` の位置で同じ名前の内側の変数が見えると、契約がその変数を読む

- 再現プログラム（`Main.tz`）:

```text
/// 契約に反する。`n + 1` が 10 を超えると、`n` より大きい `n + 1` を返す
def cap :: i32 -> i32 = \n ->
    @requires n >= 0
    @ensures \r -> r <= n
    let n = n + 1
    if n > 10 then return n
    0

/// 正しい。`n` 以上で最小の 2 のべき乗
def round_up :: i32 -> i32 = \n ->
    @requires n >= 1 && n <= 1073741824
    @ensures \r -> r >= n && r / 2 < n
    let least = n
    for n in 0 ..< 30 do
        if (1 <<< n) >= least then return 1 <<< n
    1073741824

def main :: unit -> i32 = \() -> cap 10
```

- 実際の結果（出力は一部を省きました）: 誤った `cap` が `ok`、正しい `round_up` が `not ok` になります。`cap` の誤りは、`tsuzuri run` の `check` モードでは見つかります。

```text
$ tsuzuri test Main.tz --contracts test
ok 1 - Main contract cap
not ok 2 - Main contract round_up
  counterexample: 1
$ tsuzuri run Main.tz
trap: contract ensures failed at ./Main.tz:4:5
```

- 期待する結果と根拠: `cap` は `not ok`、`round_up` は `ok` です。`cap` の内側の変数の名前を `next` に変えると、今も `counterexample: 10` の `not ok` になります。`docs/language/05-control-and-expressions.md` の「契約（`@requires`・`@ensures`）」は「関数と同じ引数を持つ非公開の関数 `$contract_<名前>` を生成した引数で呼び、その中で `@requires`・本体・`@ensures` を評価する」と定めています。契約の行の `n` は関数の引数で、本体の中の `n` ではありません。
- 原因: `src/contracts.rs` の `property_test` の中の `rewrite_early_returns`（1052〜1103 行）は、複製した本体の `return e` を `return { let r = e; Some (r <= n) }` に書き換えます。`@ensures` の条件が `return` の位置へ移るので、そこで見える内側の `n` を読みます。`check` モードの展開（`contracted_body`、158 行）は、条件を本体の外で評価するので正しく判定します。
- 同じ原因のほかの形:
  - `match n + 1 with | 0 -> n | n -> return n` を本体にして `@ensures \r -> r == n` を書くと、誤った関数が `ok` になります。
  - 条件が関数 `limit` を呼び（`@ensures \r -> r <= limit 0 || n > 100`）、本体が `let limit = 5` の後で `return` すると、`E1005`（`only a function value can be called`）でテストが 1 つも実行されません。`tsuzuri check` は受理します。

### B. `let` の後の `return` が書き換えられない

- 再現プログラム（`Main.tz`）:

```text
def last_digit :: i32 -> i32 = \n ->
    @requires n >= 0
    @ensures \r -> r < 10
    let digit = n % 10
    return digit

test "unrelated" = assert (last_digit 25 == 5)

def main :: unit -> i32 = \() -> last_digit 20
```

- 実際の結果: `check`・`run`・`test` は受理します。`test` に `--contracts test` を付けると、関係のないテストも含めて何も実行されません。

```text
$ tsuzuri test Main.tz
ok 1 - Main unrelated
$ tsuzuri test Main.tz --contracts test
./Main.tz:5:12: error[E1003]: expected Maybe<bool>, found i32
  5 |     return digit
    |            ^
```

- 期待する結果と根拠: `ok 1 - Main unrelated` と `ok 2 - Main contract last_digit` です。同じ章の「早期リターン（`return`）」は「`@ensures` 契約を持つ関数では、早期リターンも出口の合流ブロックを経由してすべての `@ensures` 事後条件検査を実行します。」と定めています。
- 原因: パーサーは、2 つ以上の文が `return` で終わるブロックと、`do!` などを含むブロックを、暗黙コンピュテーション式（`ExprKind::Computation`、ビルダー名 `$implicit`）にします（`src/parser.rs` の `implicit_computation_ahead`、5520 行）。`rewrite_early_returns` は、この式の中へ入りません（1060 行と 1085 行）。残った `return digit` は、`Maybe<bool>` を返す `$contract_last_digit` からの `return` として検査されます。
- 同じ原因のほかの形:
  - `if` の分岐・`match` のアーム・`for` と `while` の本体が `let` と `return` で終わる形、代入の後の `return`、`@requires` だけの関数も、同じ `E1003` です。`do!` を含む本体では、`if n < 10 then return n` の行も拒否されます。本体の中の `tzroutine { if n > 10 then return; () }` も `E1003` です。
  - 戻り値の型が `Maybe<bool>` の関数では、型が合うので拒否されません。次の関数は `n < 0` で契約に反し、`run` は `contract ensures failed` でトラップします。しかし、返した `None` が「`@requires` を満たさない」と読まれ、テストは `ok` になります。

```text
def positive :: i32 -> Maybe<bool> = \n ->
    @ensures \r -> Maybe.is_some r
    if n < 0 then
        let unknown = None
        return unknown
    Some (n > 0)

def main :: unit -> i32 = \() -> match positive (-1) with | Some _ -> 0 | None -> 1
```

### C. 関数値を返す関数では、`-O1` 以上で早期 `return` が `@ensures` の検査を飛ばす

- 再現プログラム（`Main.tz`）:

```text
/// 契約に反する。`k` が 0 のとき、0 を 1 に変える関数を返す
def scaler :: i32 -> pure (i32 -> i32) = \k ->
    @ensures \f -> f 0 == 0
    if k == 0 then return (\x -> x + 1)
    \x -> k * x

def main :: unit -> i32 = \() -> (scaler 0) 1 - 2
```

- 実際の結果:

| コマンド | 結果 |
| --- | --- |
| `tsuzuri run Main.tz`、`-O1`・`-O2`・`-O3` を付けた `run` | 終了コード 0（検査されない） |
| `tsuzuri run Main.tz` に `-O0`、`-g`、`--backend fast` のどれかを付ける | `trap: contract ensures failed at ./Main.tz:3:5` |

- 期待する結果と根拠: どの設定でも `contract ensures failed` でトラップします。根拠は B で引用した「早期リターン（`return`）」の文です。
- 原因: `check` モードの本体は `let $contract.result = 本体` に変換され、`bind_with_next` は、この束縛の値を生成する間だけ、`return` の飛び先を `@ensures` の検査の位置にします。`src/llvm_simplify.rs` の `rewrite_block`（1089 行）は、束縛の値が「ブロックの最後に決まった関数値」の形なら、ブロックの中の束縛を外側のブロックへ移します。`if k == 0 then return …` もこのとき `$contract.result` の束縛の前へ移るので、`return` は検査を通らずに関数を抜けます。
- 同じ原因のほかの形: 条件が結果を使わない `@ensures \_ -> n < 50`、`for` の中の `return`、`let step = if n < 1 then return … else n`、定義済みの関数の名前を返す `return same` でも、同じように検査が飛ばされます。関数値を持つレコードを返す関数と、早期 `return` のない `if … then (\x -> …) else (\x -> …)` は、正しくトラップします。

- 見つけ方（A と B）: 契約のある関数 783 個（本体 27 種類と契約 29 種類の組）で、生成されたテストの結果を、65,536 組の引数の総当たりと比べました。テストが実行された 576 個のうち 2 個が A で誤り、87 個が B でコンパイルできませんでした（残りの 120 個は、文書のとおり `W1009` で省かれる）。同じ 783 個の `check` モードの検査は、6,815,232 組の引数ですべて正しい結果でした（関数値を返す関数は含まない）。C は、A と B の修正が `$contract.result` に依存するので、この束縛を扱うパスを読んで見つけました。モデルは使っていないので、付録はありません。

## 進め方

1. `return` を書き換えるのをやめ、`check` モードの展開と同じ仕組みに変えます。変えるのは次の 4 か所です。4 つ目が C の修正です。
   - `src/contracts.rs` の `property_test`: `rewrite_early_returns` を消し、複製した本体を書き換えずに、生成した局所変数 `$contract.result`（型注釈は今の `result_ty`）に束縛します。`@ensures` の条件は、その束縛の後で 1 回だけ評価します。結果の名前は、条件を囲む内側のブロックの `let r = $contract.result` で付けます（今の `$contract_result` と同じ使い方。`shadows` と `runs`、`W1009` の規則は変えない）。条件は引数のスコープで評価されるので、A は起きません。
   - `src/check/checker_expr.rs` の `block_bindings`（1150 行）: 名前が `$contract.result` で由来が `Provenance::Generated` の束縛の値を検査する間だけ、`return_scope` を `ReturnScope::Target`（型注釈の型）にします。`return` が関数のものかビルダーの演算かは、`check_implicit`（`src/computation.rs` の 1963 行）が元の関数と同じ型で決めるので、B は起きません。
   - `src/llvm/emitter_expr.rs` の `bind_with_next`（1499 行）: 早期 `return` を結果のスロットと合流ブロックへ送る条件（1499 行）から、`self.function.contracts.ensures > 0` を外します。`$contract_f` の `contracts` は空だからです。この名前と由来の束縛は、利用者のコードからは作れません。
   - `src/llvm_simplify.rs` の `rewrite_block`（1089 行）: 束縛の由来が `Provenance::Generated`、名前が `$contract.result` で、値が `return` を含む（`src/llvm_ce_inline.rs` の `expr_contains_return`）ときは、`extract_known_with_block` の `allow_hoist` に `false` を渡します。値が `return` を含まないときは今と同じく移すので、契約のある普通の関数の最適化は変わりません。

   `src/last_use.rs`・`src/llvm_drop_plan.rs`・`src/ownership.rs`・`src/ownership/checker_body.rs`・`src/warnings.rs` は、もともと束縛の名前と由来だけで見分けるので変えません。

   `rewrite_early_returns` を直すだけでは足りません。`Maybe<i32>` を返す関数の `let a = n` と `return a` のように、`return` がビルダーの演算かどうかは型で決まり、構文の書き換えでは分からないからです。本体を `let body: unit -> T = \() -> …` に包む案は、`src/contracts.rs` の変更だけで済みますが、`own string` の引数を本体が借用し `@ensures` が読む関数（受け入れ条件の `size`）が `E1012` になるので選びません。
2. `$contract_f` では、関数の戻り値の型 `Maybe<bool>` と `return` の値の型が違います（`check` モードでは同じ）。修正を当てたソースの複製では、受け入れ条件のテストが、既定・`-O0`・`-O3`・`--backend fast` で期待どおりの結果になりました。`suite_types` の、名前に `prove::` か `contracts` を含む 55 個、`suite_codegen` の `simplify::` の 7 個のテストも通りました。`bind_with_next` の同じ箇所を GC63 も変えるので、1 つずつマージします。
3. A と B のプログラムを `tests/contracts_property.rs` に足し、`ok`・`not ok` の行と `counterexample:` の値を確かめます。C のプログラムは `tests/contracts.rs` に足し、`-O0`・`-O1`・`-O3`・`--backend fast` の `run` がトラップすることを確かめます。

## 受け入れ条件

- [x] A のプログラムの `tsuzuri test Main.tz --contracts test` が、`cap` を `counterexample: 10` の `not ok`、`round_up` を `ok` にする。A の「ほかの形」の `match` の関数は `not ok`、`limit` を呼ぶ関数は `ok` になる。
- [x] B の `last_digit` のプログラムが、`ok 1 - Main unrelated` と `ok 2 - Main contract last_digit` を出して終了コード 0 で終わる。`positive` は `not ok` になる。
- [x] B の「ほかの形」の 1 つ目の項目のそれぞれで、契約を満たす関数が `ok` になる。
- [x] C のプログラムと「ほかの形」のそれぞれが、`tsuzuri run` の既定・`-O0`・`-O1`・`-O3`・`--backend fast` のどれでも、`contract ensures failed` でトラップする。
- [x] 今 `ok` になる次の 3 つの関数が、`ok` のまま変わらない。

```text
def half :: i32 -> Maybe<i32> = \n ->
    @ensures \r -> Maybe.is_some r == (n % 2 == 0)
    let! even = if n % 2 == 0 then Some n else None
    return even / 2

def inner :: i32 -> i32 = \n ->
    @ensures \r -> r == n
    let g = \(x: i32) -> { if x > 10 then return x; x }
    g n

def size :: own string -> i64 = \s ->
    @ensures \r -> r == s.length
    if s.length > 3 then return s.length
    s.length
```

- [x] `tests/fixtures/contracts/Main.tz` を `--contracts check --emit llvm` と `--contracts off --emit llvm` でビルドした出力が、修正の前後で 1 バイトも変わらない。
- [x] `cargo nextest run --locked --test suite_types contracts_property:: contracts::` と `--test suite_codegen simplify::` が通る。

## 対象外

- 早期 `return` のある関数の `tsuzuri prove` の対応（今は `unsupported Main.f (an early return)`）。
- `check` モードで、`@ensures` のある関数の早期 `return` が、まだ作っていない一時値を解放する誤り（GC63）。

## 実装と検証（2026-12-25）

### 変更内容
- `src/contracts.rs`（`property_test`）: `rewrite_early_returns` を削除し、複製した本体を書き換えずに `Provenance::Generated` の局所変数 `$contract.result`（型注釈 `result_ty`）に束縛。`@ensures` の条件がある場合かつ結果名があるときだけ、条件を囲む内側のブロックで `let <held> = $contract.result` を束縛（既存の `shadows` / `runs` / `W1009` 規則を維持）して、A（シャドーイング）と B（暗黙コンピュテーションブロックや `Maybe<bool>` 返却）を解消。
- `src/check/checker_expr.rs`（`block_bindings`）: 名前が `$contract.result` かつ由来が `Provenance::Generated` で型注釈がある束縛の値を検査する間だけ、`self.return_scope` を `ReturnScope::Target(ty)` に切り替え、結果にかかわらず元へ戻すよう変更。
- `src/llvm/emitter_expr.rs`（`bind_with_next`）: 早期 `return` を結果スロットと `@ensures` 合流ブロックへ送る条件から `self.function.contracts.ensures > 0` を削除（`$contract_f` の `contracts` は空のため）。
- `src/llvm_simplify.rs`（`rewrite_block`）: `Provenance::Generated` の `$contract.result` 束縛で値が `ce_inline::expr_contains_return` を満たす場合、`extract_known_with_block` の `allow_hoist` に `false` を渡し、関数値返却関数の早期 `return` が `$contract.result` の前へ移動して `@ensures` 検査を飛ばす不具合（C）を解消。
- 回帰テスト:
  - `tests/contracts_property.rs`: `gc97_early_return_contracts_keep_outer_scope_and_implicit_blocks` を追加（A の `cap` / `round_up` / `shadowed_match` / `shadowed_fn`、B の `last_digit` + `unrelated` / `positive` / `in_if` / `in_match` / `in_for` / `in_while` / `after_assign` / `requires_only` / `with_do` / `with_tzroutine`、および既存 `ok` 対照の `half` / `inner` / `size`）。
  - `tests/contracts.rs`: `gc97_function_result_early_return_keeps_ensures_check` を追加（C の `scaler` / `unused_result` / `in_for` / `in_let` / `named_fn` を `run` 既定・`-O0`・`-O1`・`-O3`・`-O0 --backend fast` で検証）。

### 検証結果
- `tests/fixtures/contracts/Main.tz` の修正前後 `--contracts check --emit llvm`（6,205 行）と `--contracts off --emit llvm`（5,905 行）diff: どちらもバイト単位で完全一致。
- `cargo fmt --all -- --check`: 成功。
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 警告 0 で成功。
- `node scripts/slot.mjs -- cargo test --locked --test suite_types -- contracts_property:: contracts::`: `44 passed; 0 failed`。
- `node scripts/slot.mjs -- cargo test --locked --test suite_codegen -- simplify::`: `15 passed; 0 failed`。

### チケットからの差分・Phase 2 への引き継ぎ
- 言語仕様・アーキテクチャ章の更新は不要（既存仕様どおりの判定への修正）。
- `_features/README.md` 更新・`node scripts/gen-docs.mjs`・フルワークスペース T2 検証（`nextest` 実行を含む）は Phase 2 統合時に実施する。

### 変更ファイル
- `src/contracts.rs`
- `src/check/checker_expr.rs`
- `src/llvm/emitter_expr.rs`
- `src/llvm_simplify.rs`
- `tests/contracts_property.rs`
- `tests/contracts.rs`
- `_features/_completed/GC97-contract-tests-early-return.md`
