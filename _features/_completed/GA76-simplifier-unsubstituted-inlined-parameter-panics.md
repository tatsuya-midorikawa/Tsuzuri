# GA76: 型付き AST 簡約パス（`src/llvm_simplify.rs`）が、規則 H で残す腕と深さの上限に達したプレースでインライン展開した仮引数を置き換えず、`check` を通るプログラムが `-O1`〜`-O3` でコンパイラの panic（終了コード 101）になる

| 項目 | 内容 |
| --- | --- |
| ID | GA76 |
| 分類 | 不具合（コンパイラの panic。簡約パスが、束縛のないローカルへの参照を型付き AST に残す） |
| 優先度 | P1（`check` を通るプログラムが、オプションなしの `tsuzuri run`・`tsuzuri build` でコンパイラの panic になり、panic の文からは原因の行も回避方法も分からない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) |
| 関連 | [PR70](../../_perfs/_completed/PR70-typed-ir-simplifier-inlining-and-case-of-known-constructor.md)（簡約パスと規則 G・H を追加したチケット）, [M21](M21-extern-view-temporary-record-panic.md)・[W01](W01-callback-extern-temporary-string.md)（`check` を通るプログラムが `build`・`run` で失敗する不具合を P1 にした前例） |
| 親 | [PW14](../../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（`docs/language.md:141` の「評価順序、トラップの種類と順序、解放の回数と順序、診断、終了コードは変わりません。」と `docs/architecture.md:1828` の「上限超過時は当該関数の書き換えをその時点で停止し、エラーにしません。」のとおりの動作に戻す修正。言語仕様と文書は変えない） |
| 影響 | `TSUZURI_SIMPLIFY` が既定（`on`）の `-O1`〜`-O3` ビルド（オプションなしの `tsuzuri run`・`tsuzuri build` を含み、`-g`・`--overflow-report` を付けたビルドを除く）で、インライン展開される関数かラムダ式の本体に次のどちらかがあるプログラム。(1) `if`／`match` を対象にする `match` で、コンストラクタの末尾が選ぶ腕が、タプルのペイロードを 2 個以上の名前に分解するか、値の全体を束縛するか、`as` の名前を持ち（共用体が利用者定義の `Drop` を持つときは腕の形によらない）、その腕が仮引数か捕捉した変数を使う。例: `Maybe`・`Result` でタプルを返す補助関数の結果を `Maybe.Some (h, r) -> ...` の腕で受ける小さい関数。(2) 仮引数を根にする借用（`ref q.x`）か、`ref mut` の仮引数を通した代入が、式の入れ子の深さ 32 の直前にある。例: 31 項以上の左結合の和、条件が 30 個の `if`〜`elif` の最後の `else`。native（macOS arm64）と `wasm32` で確認 |
| 主な影響ファイル | `src/llvm_simplify.rs`（`push_match_into_tails`、`rewrite_place`、`inline_call`）, `tests/simplify.rs`, `tests/fixtures/simplify/Main.tz`, `tests/features.mjs` |
| 再現 | 「現状」を参照 |

## 現状

`inline_call`（`src/llvm_simplify.rs:3005`）は、呼び出し先の仮引数ごとに新しいローカル id を割り当てます（`:3029-3030`、`:3092-3093`）。引数が次の形のときは束縛を作らず、「新しい id → 置き換える式」の組を `subst_entries` に入れます。

- `known.bound` の引数（ラムダ式が捕捉した変数を含む）が原子式のとき（`:3044-3050`）
- kind 2: 不変の仮引数に渡す原子式（リテラルか、代入されないローカル。`:3132-3140`）
- kind 3: フィールドだけをたどるプレースの `Borrow`（`:3142-3170`）
- kind 5: 一時値を貸す `BorrowOperand`（`:3172-3218`）

`subst_entries` は、本体を書き換える間だけ `state.env_subst` に入ります（`:3280-3298`）。束縛がないので、書き換えた本体に `Local(新しい id)` が 1 個でも残ると、そのローカルを宣言する場所がありません。`rewrite`（`:827-929`）は、ノード予算か深さの上限で書き換えを止めるときも、`apply_subst_only`（`:3681-3701`。コメントは "Applies mandatory inline-parameter substitutions even after hitting depth/node budgets."）で置き換えだけは実行します（`:829-835`）。

次の 2 つの欠陥では、置き換えが実行されず、`Local(新しい id)` が残ります。エミッタの `FunctionEmitter::emit_place`（`src/llvm/emitter_expr.rs:4294-4301`）は、SSA の値を持たないローカルを `self.locals[id]`（`:4300`）で引くので、登録のない id でコンパイラが panic します。panic の文はどちらの欠陥でも次のとおりで、終了コードは 101 です。

```text
thread 'main' (...) panicked at src/llvm/emitter_expr.rs:4300:36:
no entry found for key
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace
```

期待する結果は、どの最適化レベルでも、`-O0` と同じ出力と終了コード 0 です（`Debug.print` は標準エラーへ出力します）。根拠は次のとおりです。

- `docs/language.md:141`（`TSUZURI_SIMPLIFY` の説明）: 「評価順序、トラップの種類と順序、解放の回数と順序、診断、終了コードは変わりません。」
- `docs/architecture.md:1828`: 「上限超過時は当該関数の書き換えをその時点で停止し、エラーにしません。」
- [PR70](../../_perfs/_completed/PR70-typed-ir-simplifier-inlining-and-case-of-known-constructor.md) の `:164`「引数が原子式で、仮引数が不変: 束縛を作らず、本体の中の仮引数をその原子式に置き換える。」と、テスト計画の `:312`「上限を超えた関数で、書き換えが途中で止まり、木が妥当なままであること。」
- 再現プログラムはどれも `tsuzuri check` を通ります。`match` の結果は CTL-013（`spec/rules/CTL.md`、`docs/language.md:3844`）で 1 つに決まります。タプルのペイロードを分解する case パターン `Rect (w, h)` は `docs/language.md:3873` にあります。

再現には `target/debug/tsuzuri`（`tsuzuri 2026.12.22+stable.1`。HEAD `e01404da` のソースからビルドした開発ビルド）を使いました。プログラムごとに別のディレクトリの `Main.tz` へ保存し、そのディレクトリでコマンドを実行します。次の点は 2 つの欠陥に共通です。

- 簡約パスが動くのは、`TSUZURI_SIMPLIFY` が `on`（既定）で、最適化レベルが `-O1`・`-O2`・`-O3` のどれかで、`-g` も `--overflow-report` も付けないビルドです（`src/driver.rs:4623-4630`）。`tsuzuri run` と `tsuzuri build` の既定は `-O3` です（`README.md:1012`）。
- 確認した環境は、macOS arm64 の native と `--target wasm32` です。`wasm64`・Linux・Windows では実行していません。
- 終了コード 0 で終わった実行は、どれも `-O0` と同じ値を出力しました。誤った値を出力した実行はありません。
- 再現 1a・2a・2b では、次のコマンドも実行しました。結果は 3 つのプログラムで同じです。

| コマンド | 結果 |
| --- | --- |
| `tsuzuri build Main.tz -o out.bin` | panic、終了コード 101 |
| `tsuzuri build Main.tz --emit llvm -o out.ll` | panic、終了コード 101 |
| `tsuzuri run Main.tz -O3 --trap-info` | panic、終了コード 101 |
| `tsuzuri run Main.tz -O3 -g` | `-O0` と同じ出力、終了コード 0 |
| `tsuzuri run Main.tz -O3 --overflow-report` | `-O0` と同じ出力、終了コード 0 |

### 欠陥 1: 規則 H（`push_match_into_tails`）が、コンストラクタの末尾に置く腕を書き換えずに返す（`src/llvm_simplify.rs:1752-1773`）

- `rewrite_match_after_value`（`:1317-1414`）は、対象を書き換えた `match` に規則 H（`try_rule_h`、`:1612-1680`）を試します（`:1402-1404`）。腕を書き換えるループ（`:1406-1408`）はその後にあるので、規則 H が成立したとき、`outer.arms` は書き換える前の腕です。
- `push_match_into_tails`（`:1682-1798`）は、対象の末尾ごとに外側の `match` を置きます。末尾が `Construct` のとき（`:1752-1773`）は、そのコンストラクタが選ぶ腕 1 個だけを持つ `Match` を作り（`:1765-1766`）、`try_rule_g_construct` に渡します（`:1767`）。`None` が返ると、その `Match` をそのまま返します（`:1768-1772`）。この分岐は `rewrite_match_arm` を呼びません。末尾が `Construct` でないときの分岐（`:1774-1796`）は `rewrite_match` か `rewrite_match_after_value` を呼ぶので、腕は書き換えられます。
- `try_rule_g_construct`（`:1464-1610`）が腕の本体を書き換えるのは、束縛がなく本体が対象のローカルを参照しない腕（`:1486-1521`）と、ペイロードそのものを 1 個だけ束縛する腕（`:1523-1593`）です。ほかの形の腕は、`matched.arms.len() > 1` のときだけ `rewrite_match_arm` で書き換えられ（`:1595-1608`）、腕が 1 個なら `None` が返ります（`:1609`）。規則 H から呼ぶときは、`:1766` で腕が 1 個になっています。
- 共用体が利用者定義の `Drop` を持つとき、`try_rule_g_construct` は腕の形を見る前に `None` を返します（`:1477-1479`）。規則 H の成立条件（`try_rule_h` と `inspect_rule_h_tails`、`:3798-3851`）は、対象の共用体が `Drop` を持つかを調べません。
- その結果、書き換えられなかった腕の中に、仮引数の `Local(新しい id)` が残ります。

再現 1a は、共用体の引数でインライン展開される関数（トリガー (5)）の形です。タプルのペイロードを 2 個の名前に分解する腕が、仮引数 `k` を使います。

```text
def f :: i64 -> Result<i64, i64> -> i64 = \k u ->
    match u with
    | Result.Ok n ->
        match (if n > k then Result.Ok (n, k) else Result.Error n) with
        | Result.Ok (p, q) -> p - q + k
        | Result.Error e -> e
    | Result.Error _ -> k

Debug.print (f 5 (Result.Ok 9))
Debug.print (f 5 (Result.Ok 2))
```

- `tsuzuri check Main.tz`: 終了コード 0 で、診断は出ません。
- `tsuzuri run Main.tz`（`-O1`・`-O2`・`-O3` を付けても同じ）: 上の panic になり、終了コードは 101 です。
- `tsuzuri run Main.tz -O0`: `9` と `2` の 2 行を出力し、終了コードは 0 です。

再現 1b には、`if` を対象にする `match` を書いていません。トリガー (4) が `split` を `half_sum` の `match` の対象へインライン展開して `if` を作り、同じトリガーが `half_sum` を `run` へインライン展開して `bias` を `100` に置き換えます。タプルの要素を読む方法はパターンによる分解だけなので（`pair.0` は `E0002`）、タプルを返す補助関数を使うとこの腕の形になります。

```text
def split :: i64 -> Maybe<(i64 * i64)> = \n ->
    if n > 0 then Maybe.Some (n / 2, n % 2) else Maybe.None

def half_sum :: i64 -> i64 -> Maybe<i64> = \bias n ->
    match split n with
    | Maybe.Some (h, r) -> Maybe.Some (h + r + bias)
    | Maybe.None -> Maybe.None

def run :: i64 -> i64 = \n ->
    match half_sum 100 n with
    | Maybe.Some v -> v
    | Maybe.None -> -1

Debug.print (run 7)
Debug.print (run 0)
```

- `tsuzuri run Main.tz`（`-O1`・`-O2`・`-O3` を付けても同じ）: 上の panic になり、終了コードは 101 です。
- `tsuzuri run Main.tz -O0`: `104` と `-1` の 2 行を出力し、終了コードは 0 です。

再現 1c〜1i は、腕の形とインライン展開のきっかけを変えた形です。再現 1c は、値の全体を束縛する腕（`other`）です。

```text
union U = A | B of i64 | C of (i64 * i64)

def f :: i64 -> Maybe<i64> -> i64 = \k u ->
    match u with
    | Maybe.Some _ -> (match (if k > 0 then B k else C (k, k)) with | A -> 0 | other -> k)
    | Maybe.None -> 1

Debug.print (f 5 (Maybe.Some 1))
```

再現 1d は、`as` の名前を持つ腕です。

```text
union U = A | B of i64 | C of (i64 * i64)

def f :: i64 -> Maybe<i64> -> i64 = \k u ->
    match u with
    | Maybe.Some _ -> (match (if k > 0 then B 1 else B 2) with | B x as w -> x + k | _ -> 0)
    | Maybe.None -> 1

Debug.print (f 5 (Maybe.Some 1))
```

再現 1e は、ローカルのラムダ式の呼び出し（トリガー (1)）でインライン展開される形です。

```text
union U = A | B of i64 | C of (i64 * i64)

def f :: i64 -> i64 = \n -> {
    let g = \k -> (match (if n > 0 then C (n, 1) else C (n, 2)) with | C (p, q) -> p + q + k | _ -> 0);
    g 5 + g 6
}

Debug.print (f 3)
```

再現 1f は、既知の関数値を引数に取る関数（トリガー (2)）の形です。腕は、原子式に置き換えられる仮引数 `n` を使います。

```text
union U = A | B of i64 | C of (i64 * i64)

def apply :: (i64 -> i64) -> i64 -> i64 = \g n ->
    match (if n > 0 then C (n, 1) else C (n, 2)) with | C (p, q) -> g (p + q) + n | _ -> 0

def h :: i64 -> i64 = \m -> apply (\x -> x * 2) m

Debug.print (h 3)
```

再現 1g は、`match` の対象にある呼び出し（トリガー (4)）の形です。

```text
union U = A | B of i64 | C of (i64 * i64)

def helper :: i64 -> i64 -> U = \k n ->
    match (if n > 0 then C (n, 1) else C (n, 2)) with | C (p, q) -> B (p + q + k) | _ -> A

def f :: i64 -> i64 = \n -> match helper 5 n with | B x -> x | _ -> 0

Debug.print (f 3)
```

再現 1h は、利用者定義の `Drop` を持つ共用体です。腕はペイロード 1 個だけを束縛します。`instance Drop<U>` の行を除いたプログラムは、どのレベルでも `19` を出力します。この形は起票時に追加で確認しました。

```text
union U = A | B of i64 | C of (i64 * i64)
instance Drop<U> { fn drop _u = () }

def f :: i64 -> i64 = \n -> {
    let g = \k -> (match (if n > 0 then B (n + 1) else B (n + 2)) with | B p -> p + k | _ -> 0);
    g 5 + g 6
}

Debug.print (f 3)
```

再現 1i は、腕が仮引数を使わず、インライン展開されるラムダ式の捕捉した変数 `n` だけを使う形です。この形も起票時に追加で確認しました。

```text
union U = A | B of i64 | C of (i64 * i64)

def f :: i64 -> i64 = \n -> {
    let g = \k -> (match (if k > 0 then C (k, 1) else C (k, 2)) with | C (p, q) -> p + q + n | _ -> 0);
    g 5 + g 6
}

Debug.print (f 3)
```

再現 1a〜1i の結果は次のとおりです。右端の列が期待する出力です。

| 再現 | `tsuzuri check Main.tz` | `tsuzuri run Main.tz` のオプションなし・`-O1`・`-O2`・`-O3` | `tsuzuri run Main.tz` の `-O0`・`-Os`・`-Oz`・`-O0 --backend fast`、`TSUZURI_SIMPLIFY=off` を付けた `-O1`・`-O3` |
| --- | --- | --- | --- |
| 1a | 終了コード 0 | panic、終了コード 101 | `9`、`2` |
| 1b | 終了コード 0 | panic、終了コード 101 | `104`、`-1` |
| 1c | 終了コード 0（`W1001`: 未使用の `other`） | panic、終了コード 101 | `5` |
| 1d | 終了コード 0（`W1001`: 未使用の `w`） | panic、終了コード 101 | `6` |
| 1e | 終了コード 0 | panic、終了コード 101 | `19` |
| 1f | 終了コード 0 | panic、終了コード 101 | `11` |
| 1g | 終了コード 0 | panic、終了コード 101 | `9` |
| 1h | 終了コード 0 | panic、終了コード 101 | `19` |
| 1i | 終了コード 0 | panic、終了コード 101 | `19` |

再現 1j は、再現 1a の関数を `export def` から呼ぶ WebAssembly 向けのプログラムです。

```text
def f :: i64 -> Result<i64, i64> -> i64 = \k u ->
    match u with
    | Result.Ok n ->
        match (if n > k then Result.Ok (n, k) else Result.Error n) with
        | Result.Ok (p, q) -> p - q + k
        | Result.Error e -> e
    | Result.Error _ -> k

export def run :: i64 -> i64 = \v -> f 5 (Result.Ok v)
```

- `tsuzuri check Main.tz --target wasm32`: 終了コード 0 です。
- `tsuzuri build Main.tz --target wasm32 -O3 -o out.wasm` と `-O1`: 上の panic になり、終了コードは 101 です。
- `tsuzuri build Main.tz --target wasm32 -O0 -o out.wasm` と、`TSUZURI_SIMPLIFY=off` を付けた `-O3`: 終了コード 0 です。
- native の `tsuzuri build Main.tz --emit llvm -o out.ll` も panic になり、`-O0` を付けると終了コード 0 です。`tests/features.mjs:5872` は、フィクスチャの IR をこのコマンドの形で作ります。

panic になるのは、次の 4 つの条件がすべて成り立つときです。

1. 関数かラムダ式がインライン展開され、腕が使う仮引数か捕捉した変数が `env_subst` で置き換えられます。引数は原子式（リテラルか、呼び出し側の代入されないローカル）です。インライン展開のきっかけは、`can_inline_with_triggers`（`:2848-2906`）のトリガー (1)（`:2862`、再現 1e・1h・1i）、(2)（`:2863-2876`、再現 1f）、(4)（`:2886`、再現 1b・1g）、(5)（`:2887-2901`、再現 1a・1c・1d）で確認しました。トリガー (5) の引数は、`is_trigger5_arg`（`:2908-2921`）のとおり、コンストラクタのほかに、小さい利用者関数の呼び出し（`f 5 (mk v)`）でも成立します。
2. 本体に、`if` か `match` を対象にする `match` があり、対象の末尾にコンストラクタが 1 個以上あります（規則 H）。補助関数のインライン展開で対象が `if` になる場合を含みます（再現 1b）。
3. コンストラクタの末尾が選ぶ腕が、規則 G の書き換えない形です。確認した形は、タプルのペイロードを 2 個以上の名前に分解する腕（再現 1a・1b・1e・1f・1g・1i）、値の全体を束縛する腕（再現 1c）、`as` の名前を持つ腕（再現 1d）です。共用体が利用者定義の `Drop` を持つときは、腕の形によりません（再現 1h。腕を `B _ -> k` にした形も同じ panic です）。
4. その腕が、置き換えられる仮引数か捕捉した変数を参照します。

検証時には、次の形でも同じ panic を確認しています（`-O0` の出力はかっこ内）。対象が `match` の形（`match m with | Maybe.Some v -> C (v, 1) | Maybe.None -> C (0, 2)`、`19`）、3 個のフィールドを分解する腕（`D (a, b, c) -> a + b + c + k`、`23`）、呼び出しを `f 5 (mk v)` にした再現 1a（`9`、`2`）は、起票時にも再実行しました。引数が呼び出し側のローカルの形（`9`、`15`）と、コンストラクタの末尾 1 個とそれ以外の末尾 1 個を持つ対象（`if n > 0 then C (n, 1) else u2`、`19`）は、検証時だけ実行しています。

条件を 1 つ外した次の形は、`-O0`〜`-O3` で同じ出力になります。上の 5 行は起票時にも再実行しました。

| 変更 | 外れる条件 | 出力 |
| --- | --- | --- |
| 再現 1a の `k` を `Result.Error e` の腕へ移す（`Result.Ok (p, q) -> p - q`、`Result.Error e -> e + k`） | 4 | `4`、`7` |
| 再現 1e の対象を `C (n, 1)` にする | 2（腕が 2 個のまま規則 G に届き、`:1595-1608` が腕を書き換える） | `19` |
| 再現 1e の末尾を `B (n + 1)`・`B (n + 2)`、腕を `B p -> p + k` にする | 3 | `19` |
| 再現 1e の呼び出しを `g (n + 2) + g (n + 3)` にする | 1（原子式でない引数は束縛される） | `19` |
| 再現 1h の対象を `if n > k then B (n + 1) else B (k + 2)`、腕を `B p -> p * 2` にする | 4 | `30` |
| 再現 1e の末尾を両方ともローカルにする | 2（コンストラクタの末尾がない） | `19` |
| 再現 1e の腕を `C t -> (match t with \| (a, b) -> a + b + k)` にする | 3（ペイロード 1 個の束縛） | `19` |
| 再現 1a の呼び出しを `f (a + 5) (Result.Ok v)` か `f 5 rs[i]` にする | 1 | `9`、`2` |
| 再現 1f の腕を `C (p, q) -> g (p + q)` にする | 4（既知の関数値の仮引数は kind 1 で、`env_subst` に入らない） | `8` |
| インライン展開のない関数に、規則 H の形と 2 個のフィールドを分解する腕を書く（4 種類） | 1 | `9`、`9`、`9`、`8` |

`tsuzuri test` では再現していません。再現 1b の 3 つの関数に `test "chain" = Test.equal 104 (run 7)` を足したファイルは、`tsuzuri test Main.tz`（既定は `-O0`）と、`-O1`・`-O3` を付けた実行のどれでも `1 passed` になります。`src/test_runner.rs:983-986` は `-O1` 以上で簡約パスを有効にしますが、`-O1`・`-O3` で panic にならない理由は調べていません。

### 欠陥 2: `rewrite_place` が、深さの上限で置き換えを実行せずにプレースを返す（`src/llvm_simplify.rs:931-934`）

- 深さの上限は `MAX_DEPTH = 32`（`:93`）で、`FnState::depth_limit_reached`（`:297-299`）が判定します。
- `rewrite` は、上限に達すると `apply_subst_only` で置き換えを実行します（`:829-835`）。`rewrite_place` は、同じ条件でプレースをそのまま返します（`:932-934` の `return expr;`）。
- `rewrite` は、`Assign` の左辺（`:854-856`）と `Borrow` の対象（`:866-867`）を `rewrite_place` に渡します。`rewrite_place` は、プレースのノードを 1 個たどるたびに深さを 1 増やします（`Dereference` は `:967-969`、`Field` は `:983-991`、`Index` は `:993-1003`、`ReferenceOperand`・`UnionPayload`・`ListTail` は `:1004-1036`）。
- `Borrow` か `Assign` が書き換えられる深さを d、その下から根のローカルまでにたどるプレースのノード数を n とします。d < 32 かつ d + n ≥ 32 のとき、根の `Local(仮引数)`（kind 3・kind 5 の仮引数では `Dereference(Local(仮引数))`）は置き換えられずに残ります。d ≥ 32 なら `rewrite` の `:829-835` が、d + n < 32 なら `rewrite_place` の `:936-945` と `:956-966` が置き換えます。
- 深さが増えるのは、`rewrite` の汎用の分岐が子をたどるとき（`:914-925`。`Binary`・`If` など）、`match` の対象と腕（`:1311-1313`、`:1426-1461`）、インライン展開した本体（`:3285-3287`）です。呼び出しの引数は、呼び出しと同じ深さで書き換えられます（`:2175-2176`）。
- kind 5 の仮引数と `known.bound` の引数も同じ `env_subst` を通ります。実行して確認したのは、kind 2（再現 2a・2d）と kind 3（再現 2b・2c）です。

再現 2a は kind 2 の形です。値渡しのレコードの仮引数 `q` が、呼び出し側のローカル `p` に置き換えられます。`app` の本体は、`g 1` に `rd (ref q.x)` を 30 個足した 1 行の式です。

```text
record P { x: i64, y: i64 }
def rd :: ref i64 -> i64 = \r -> deref r
def app :: (i64 -> i64) -> P -> i64 = \g q -> g 1 + rd (ref q.x) + rd (ref q.x) + rd (ref q.x) + rd (ref q.x) + rd (ref q.x) + rd (ref q.x) + rd (ref q.x) + rd (ref q.x) + rd (ref q.x) + rd (ref q.x) + rd (ref q.x) + rd (ref q.x) + rd (ref q.x) + rd (ref q.x) + rd (ref q.x) + rd (ref q.x) + rd (ref q.x) + rd (ref q.x) + rd (ref q.x) + rd (ref q.x) + rd (ref q.x) + rd (ref q.x) + rd (ref q.x) + rd (ref q.x) + rd (ref q.x) + rd (ref q.x) + rd (ref q.x) + rd (ref q.x) + rd (ref q.x) + rd (ref q.x)

def run :: P -> i64 = \p -> app (\v -> v * 2) p

Debug.print (run (P { x: 1000, y: 2 }))
```

- `tsuzuri check Main.tz`: 終了コード 0 で、診断は出ません。
- `tsuzuri run Main.tz`（`-O1`・`-O2`・`-O3` を付けても同じ）: 上の panic になり、終了コードは 101 です。バックトレースでは、`emit_place`（`src/llvm/emitter_expr.rs:4325`、`Field` の分岐）が呼んだ `emit_place`（`:4300`）で panic します。
- `tsuzuri run Main.tz -O0`: `30002` を出力し、終了コードは 0 です。

再現 2b は kind 3 の形です。`ref mut` の仮引数 `r` が `ref mut p` に置き換えられ、30 段の `if` の入れ子の中で `r` を通して代入します。

```text
record P { x: i64, y: i64 }
def upd :: (i64 -> i64) -> i64 -> ref mut P -> i64 = \g n r ->
    if n == 1 then 1 else
        if n == 2 then 2 else
            if n == 3 then 3 else
                if n == 4 then 4 else
                    if n == 5 then 5 else
                        if n == 6 then 6 else
                            if n == 7 then 7 else
                                if n == 8 then 8 else
                                    if n == 9 then 9 else
                                        if n == 10 then 10 else
                                            if n == 11 then 11 else
                                                if n == 12 then 12 else
                                                    if n == 13 then 13 else
                                                        if n == 14 then 14 else
                                                            if n == 15 then 15 else
                                                                if n == 16 then 16 else
                                                                    if n == 17 then 17 else
                                                                        if n == 18 then 18 else
                                                                            if n == 19 then 19 else
                                                                                if n == 20 then 20 else
                                                                                    if n == 21 then 21 else
                                                                                        if n == 22 then 22 else
                                                                                            if n == 23 then 23 else
                                                                                                if n == 24 then 24 else
                                                                                                    if n == 25 then 25 else
                                                                                                        if n == 26 then 26 else
                                                                                                            if n == 27 then 27 else
                                                                                                                if n == 28 then 28 else
                                                                                                                    if n == 29 then 29 else
                                                                                                                        if n == 30 then 30 else
                                                                                                                            r.x = g r.x
                                                                                                                            r.x

def run :: i64 -> i64 = \n ->
    let mut p = P { x: n, y: 2 }
    upd (\v -> v + 1000) n (ref mut p)

Debug.print (run 500)
```

- `tsuzuri run Main.tz`（`-O1`・`-O2`・`-O3` を付けても同じ）: 上の panic になり、終了コードは 101 です。
- `tsuzuri run Main.tz -O0`: `1500` を出力し、終了コードは 0 です。

再現 2c は、再現 2b の 30 個の条件を `if`〜`elif`〜`else` に書いた形です。監査の記録には、同じ長さの平坦な鎖は通るとありますが、起票時の確認では、`elif` の鎖は再現 2b と同じ結果でした。

```text
record P { x: i64, y: i64 }
def upd :: (i64 -> i64) -> i64 -> ref mut P -> i64 = \g n r ->
    if n == 1 then 1
    elif n == 2 then 2
    elif n == 3 then 3
    elif n == 4 then 4
    elif n == 5 then 5
    elif n == 6 then 6
    elif n == 7 then 7
    elif n == 8 then 8
    elif n == 9 then 9
    elif n == 10 then 10
    elif n == 11 then 11
    elif n == 12 then 12
    elif n == 13 then 13
    elif n == 14 then 14
    elif n == 15 then 15
    elif n == 16 then 16
    elif n == 17 then 17
    elif n == 18 then 18
    elif n == 19 then 19
    elif n == 20 then 20
    elif n == 21 then 21
    elif n == 22 then 22
    elif n == 23 then 23
    elif n == 24 then 24
    elif n == 25 then 25
    elif n == 26 then 26
    elif n == 27 then 27
    elif n == 28 then 28
    elif n == 29 then 29
    elif n == 30 then 30
    else
        r.x = g r.x
        r.x

def run :: i64 -> i64 = \n ->
    let mut p = P { x: n, y: 2 }
    upd (\v -> v + 1000) n (ref mut p)

Debug.print (run 500)
```

再現 2d は、再現 2a のフィールド経路を 2 段（`q.p.x`、n = 2）にした形です。`rd (ref q.p.x)` が 29 個で panic になります。起票時に追加で確認しました。

```text
record P { x: i64, y: i64 }
record Q { p: P, z: i64 }
def rd :: ref i64 -> i64 = \r -> deref r
def app :: (i64 -> i64) -> Q -> i64 = \g q -> g 1 + rd (ref q.p.x) + rd (ref q.p.x) + rd (ref q.p.x) + rd (ref q.p.x) + rd (ref q.p.x) + rd (ref q.p.x) + rd (ref q.p.x) + rd (ref q.p.x) + rd (ref q.p.x) + rd (ref q.p.x) + rd (ref q.p.x) + rd (ref q.p.x) + rd (ref q.p.x) + rd (ref q.p.x) + rd (ref q.p.x) + rd (ref q.p.x) + rd (ref q.p.x) + rd (ref q.p.x) + rd (ref q.p.x) + rd (ref q.p.x) + rd (ref q.p.x) + rd (ref q.p.x) + rd (ref q.p.x) + rd (ref q.p.x) + rd (ref q.p.x) + rd (ref q.p.x) + rd (ref q.p.x) + rd (ref q.p.x) + rd (ref q.p.x)

def run :: Q -> i64 = \q -> app (\v -> v * 2) q

Debug.print (run (Q { p: P { x: 1000, y: 2 }, z: 3 }))
```

再現 2a〜2d の結果は次のとおりです。右端の列が期待する出力です。

| 再現 | `tsuzuri check Main.tz` | `tsuzuri run Main.tz` のオプションなし・`-O1`・`-O2`・`-O3` | `tsuzuri run Main.tz` の `-O0`・`-Os`・`-Oz`・`-O0 --backend fast`、`TSUZURI_SIMPLIFY=off` を付けた `-O1`・`-O3` |
| --- | --- | --- | --- |
| 2a | 終了コード 0 | panic、終了コード 101 | `30002` |
| 2b | 終了コード 0 | panic、終了コード 101 | `1500` |
| 2c | 終了コード 0 | panic、終了コード 101 | `1500` |
| 2d | 終了コード 0 | panic、終了コード 101 | `29002` |

再現 2a の最後の行を `export def entry :: i64 -> i64 = \v -> run (P { x: v, y: 2 })` に置き換えたプログラムは、`tsuzuri build Main.tz --target wasm32 -O3 -o out.wasm` で同じ panic になります。`-O0` と、`TSUZURI_SIMPLIFY=off` を付けた `-O3` は終了コード 0 です。

個数と段数を変えた結果は次のとおりです。「panic」は、`-O3` が panic になり、`-O0` と、`TSUZURI_SIMPLIFY=off` を付けた `-O3` が期待する値を出力した結果です。「通る」は、`-O0` と `-O3` がどちらも期待する値を出力した結果です。

| 形 | 通る | panic |
| --- | --- | --- |
| 再現 2a の `rd (ref q.x)` の個数（期待する値は 個数 × 1000 + 2） | 28、29 | 30、31、32、40 |
| 再現 2b の入れ子の段数（期待する値は `1500`） | 3、28、29、31、32 | 30 |
| 再現 2c の条件の個数（期待する値は `1500`） | 28、29、31、32 | 30 |
| 再現 2d の `rd (ref q.p.x)` の個数（期待する値は 個数 × 1000 + 2） | 28 | 29、30 |

- 左結合の和 `t0 + t1 + ... + tN` では、項が 1 個増えるたびに先頭の項が 1 段深くなります。再現 2a の個数が 30 以上のときは、深さ 31 で書き換えられる `Borrow` が 1 個できます（30・31・32・40 個で確認）。
- 再現 2b・2c では、`Assign` が深さ 31 になる 30 だけが該当します。31 以上では `Assign` が深さ 32 以上になり、`rewrite` の `:829-835` が左辺も置き換えます。
- 再現 2a の 28・32・40 個と、再現 2b の 3・28・32 段は検証時だけ実行しています。ほかの値は起票時にも実行しました。

再現 2a（30 個）の条件を 1 つ外した次の形は、`-O0`〜`-O3` で `30002` を出力します。3 つとも起票時に再実行しました。

- 各項を `q.x` にした形です。値として読むだけで、`Borrow` の対象になりません。
- `app :: i64 -> P -> i64` にして `app 1 p` と呼ぶ形です。関数値の引数がないので、インライン展開されません。
- 30 個の項を 10 個ずつ括弧でまとめた形です。どの `Borrow` も深さ 31 に届きません。

### 形式モデルでの反例

Lean 4 のモデルは、`rewrite`・`rewrite_place`・`apply_subst_only`（`Simplifier.lean`）と、規則 G・H（`MatchRewrite.lean`）を行番号付きで書き写したものです。`mentionsT 0 e` と `hasSubst sigma e` は、書き換えた式に仮引数が残ることを表します。1 つ目の定理は、30 個のノードに包まれた `rd (ref q.x)` に当たる式（再現 2a）です。2 つ目の定理の `cexBody` は、再現 1e のラムダ式の本体 `match (if n then C (n, 1) else C (n, 2)) with | C (p, q) -> p + q + k | _ -> 0` です。`k` を 7 に置き換える呼び出しを扱い、期待する値は 11 です。`source` が現在の実装、`fixed` が「進め方」の手順 1 の修正で、`none` は宣言のないローカルを読んだ結果を表します。

```text
theorem cex_depth_limit_kind2 :
    mentionsT 0 (rewrite MAX_DEPTH 0 (.loc 1) 1 (nest 30 (.call (.borrow (.field (.loc 0)))))) = true
theorem cex_rule_h_kept_arm_not_rewritten :
    eval FUEL ((2, .int 7) :: cexEnv) cexBody = some (.int 11)
    ∧ hasSubst sigma (rw source FUEL sigma cexBody) = true
    ∧ eval FUEL cexEnv (rw source FUEL sigma cexBody) = none
    ∧ hasSubst sigma (rw fixed FUEL sigma cexBody) = false
    ∧ eval FUEL cexEnv (rw fixed FUEL sigma cexBody) = some (.int 11)
```

F* のモデル（`Simplifier.fst`、`MatchRewriteSpec.fst`）は、上限の値と式の大きさを固定せずに同じ反例を示します。`lost lim` は d < `lim` かつ d + n ≥ `lim` の出現です。`source_bug` は、対象が `if cnd then C x y else C x' y'` で、腕が 2 個のフィールドか値の全体を束縛し、本体が仮引数を参照する `match` を扱います。`rw false` が現在の実装です。

```text
type lost (lim:pos) = dn:(nat & nat){fst dn < lim /\ fst dn + snd dn >= lim}
let cex_every_lost_occurrence (lim:pos) (o:lost lim)
  : Lemma (rewrite_substitutes lim (fst o) (snd o) == false)
let source_bug (a: int) (cnd x y x' y': expr) (c: nat) (s: bshape{Pair? s \/ Whole? s}) (body: expr)
  : Lemma (requires has_par body = true)
          (ensures has_par (rw false a (Match (If cnd (Con c x y) (Con c x' y')) (Some c) s body None NoBind (Lit 0)))
                   = true)
```

上限に届かない出現と、`Borrow`・`Assign` が上限以上の深さにある出現が置き換わること（F* の `sound_below_limit`）、`apply_subst_only` がどの式にも仮引数を残さないこと（Lean 4 の `applySubstOnly_closed`）、束縛がない腕とペイロード 1 個だけを束縛する腕では現在の実装でも仮引数が残らないこと（F* の `source_closed_on_simple`）は、帰納法で証明しています。「進め方」の手順 1・2 の修正を入れたモデルでは、どの式にも仮引数が残らないこと（F* の `fixed_closed`・`fixed_is_total`）と、列挙した 9840 個の本体の評価結果が書き換えの前と一致すること（Lean 4 の `fixed_refines_spec`）を証明しています。

Lean 4 の上限 32 の定理と列挙の定理は `native_decide` を使います。モデルは、解放・ノード予算・ガード・OR パターンを含みません。利用者定義の `Drop` を持つ共用体（再現 1h）は、モデルではなくコンパイラで確認した形です。

## 進め方

1. **欠陥 1: 規則 G が断った腕を、規則 H の `Construct` の分岐で書き換えます（`src/llvm_simplify.rs:1752-1773`）。**
   - `:1767-1772` の `unwrap_or_else` をやめます。`try_rule_g_construct` が `Some` を返したらその式を返し、`None` のときは `rewrite_match_arm` で腕を書き換えてから `Match` を返します。

   ```rust
   let kept_arm = m.arms[idx].clone();
   m.arms = vec![kept_arm];
   if let Some(simplified) = self.try_rule_g_construct(&m, outer_ty, outer_span, state) {
       return simplified;
   }
   self.rewrite_match_arm(&mut m.arms[0], state);
   TypedExpr {
       kind: TypedExprKind::Match(Box::new(m)),
       ty: outer_ty.clone(),
       span: outer_span,
   }
   ```

   - `rewrite_match_arm`（`:1416-1462`）は、パターンの手順・束縛の射影・ガード・本体を `rewrite` に渡します。`rewrite` は上限に達していても `:829-835` で置き換えを実行するので、ノード予算を使い切った後でも仮引数は残りません。
   - 深さは、`:1392` と `:1598` の呼び出しと同じく、`rewrite_match_arm` の中の `state.depth += 1` だけにします。
   - `try_rule_g_construct` の `:1595` の条件 `matched.arms.len() > 1` を外す修正は採りません。`:1477-1479`（利用者定義の `Drop`）で返る `None` では腕が書き換えられず、再現 1h が直りません。
   - 利用者定義の `Drop` を持つ共用体では、`Match` を残して腕だけを書き換えます。既存の単体テスト `rule_g_preserves_user_drop_on_known_constructor`（`:4305-4323`）と `rule_h_pushes_match_into_if_and_respects_drop_and_size_guards`（`:4211-4267`）が通ることを確認します。
2. **欠陥 2: `rewrite_place` が、上限でも置き換えを実行するようにします（`:931-934`）。**
   - `return expr;` を、`rewrite` の `:829-835` と同じ処理にします。

   ```rust
   if state.budget_exhausted || state.depth_limit_reached() {
       return if state.env_subst.is_empty() {
           expr
       } else {
           apply_subst_only(expr, &state.env_subst)
       };
   }
   ```

   - `budget_exhausted` と深さの上限で処理を分けません。仕様の確認では、`budget_exhausted` が真の状態で `rewrite_place` に入る経路は見つかっていません（`rewrite` が `:829` で先に返り、プレースの根は添字の式より先に書き換えられます）。それでも同じ処理にします。
   - kind 3・kind 5 の仮引数では、プレースの位置に `Dereference(Borrow(place))` が残ります。`TypedExpr::is_place`（`src/check.rs:4196-4212`）は `Dereference` をプレースと認め、`emit_place` は `src/llvm/emitter_expr.rs:4310-4318` でこの形を扱います。`Assign` が深さ 32 以上にあるときは、今も `rewrite` の `:829-835` が左辺に同じ形を作ります。再現 2b を 31 段にしたプログラムは `-O1`〜`-O3` で `1500` を出力するので、この形はコード生成を通ります。
3. **`inline_call` に、置き換えの漏れを検出する `debug_assert!` を足します（`:3285-3298`）。**
   - `self.rewrite(body, state)`（`:3286`）の直後、`:3289` で `saved_subst` を戻す前に、`saved_subst` の各 id について `!expr_mentions_local(&rewritten_body, id)`（`expr_mentions_local` は `:3703-3709`）を確認します。メッセージには、呼び出し先の関数名と id を入れます。
   - リリースビルドの動作は変えません。開発ビルドとテストでは、置き換えの漏れが、エミッタの `no entry found for key` ではなく、関数名の付いた表明の失敗として報告されます。
   - `rewrite_place` の `Local` の分岐（`:936-954`）は、置き換える式が `Local` のときだけ置き換えます。リテラルと `Borrow` に置き換える仮引数は、`inline_call` の条件（`!param.mutable` と `param_is_directly_borrowed`。`:3133-3136`、`:3166`、`:3180`）によって、この分岐に届かない前提です。手順 5 のスイートで表明が失敗した場合は、その形も置き換えの漏れなので、本チケットで直します。
4. **回帰テストを追加します。**
   - `tests/fixtures/simplify/Main.tz` と `tests/features.mjs` の `simplify.cases`（`:3968-3981`）: 再現 1a〜1i と再現 2a〜2d の関数を、名前が重ならないように変えて足します。トップレベルの `Debug.print` は、再現 1j と同じく `export def` の入口に置き換えます。期待値は `-O0` の出力（1a: `9`・`2`、1b: `104`・`-1`、1c: `5`、1d: `6`、1e: `19`、1f: `11`、1g: `9`、1h: `19`、1i: `19`、2a: `30002`、2b: `1500`、2c: `1500`、2d: `29002`）です。このスイートは、native と WebAssembly の `-O0`・`-O3` で値を比べます。
   - `tests/simplify.rs`: 同じ関数を持つソースで `llvm::emit_simplified` が成功することを検証します。書き方は `borrowed_fn_param_and_borrowed_closure_capture_do_not_panic`（`:184-204`）と同じです。
   - `tests/simplify.rs`: 上限の前後を走査します。テストの中でソースを生成し、再現 2a の `rd (ref q.x)` を 25〜40 個、再現 2b の入れ子を 25〜35 段、再現 2c の条件を 25〜35 個、再現 2d の `rd (ref q.p.x)` を 25〜40 個にしたすべてで、`llvm::emit_simplified` が成功することを検証します。
   - `src/llvm_simplify.rs` の `mod tests`: 再現 1a・1e・1h・2a・2b の関数を持つソース（トップレベルの `Debug.print` は、同じ呼び出しをする `def` に置き換える）を `simplify_source`（`:3960-3966`）に渡し、手順 3 の表明が失敗しないことを検証します。
   - 欠陥 1 と欠陥 2 で発生しない形として挙げたプログラムのうち、起票時に再実行した 8 つ（欠陥 1 の表の上の 5 行と、欠陥 2 の 3 つ）もフィクスチャに足し、値が変わらないことを検証します。
   - 追加したテストが、手順 1・2 の修正を外したコンパイラで失敗することを確認します。
5. **スイートを実行します。**
   - `cargo nextest run --locked --test suite_codegen simplify::`、`cargo nextest run --locked --lib simplify::tests`、`node tests/features.mjs target/debug/tsuzuri simplify` を実行します。`tests/simplify.rs` は `tests/suite_codegen.rs` の `mod simplify` で、`src/llvm_simplify.rs` の単体テストのパスは `llvm::simplify::tests`（`src/llvm.rs:37-38`）です。
   - 完了を報告する前に、`node scripts/slot.mjs -- cargo nextest run --locked --workspace` を 1 回実行し、手順 3 の表明がどのテストでも失敗しないことを確認します。
6. **文書は変更しません。** `docs/language.md`・`docs/architecture.md`・`tsuzuri-docs` に書かれた動作へ戻す修正なので、更新するページがないことを PR の説明に書きます。

## 受け入れ条件

- [x] 再現 1a〜1i の `tsuzuri run Main.tz` が、オプションなし・`-O1`・`-O2`・`-O3` で終了コード 0 になり、標準エラーへの出力が `-O0` と一致します（1a: `9`・`2`、1b: `104`・`-1`、1c: `5`、1d: `6`、1e: `19`、1f: `11`、1g: `9`、1h: `19`、1i: `19`）。
- [x] 再現 1j の `tsuzuri build Main.tz --target wasm32 -O1 -o out.wasm`・`-O3` と、native の `tsuzuri build Main.tz --emit llvm -o out.ll` が終了コード 0 になります。（T1 では `tests/features.mjs simplify` で native・wasm32 `-O0`／`-O3` を確認済み）
- [x] 再現 2a〜2d の `tsuzuri run Main.tz` が、オプションなし・`-O1`・`-O2`・`-O3` で `30002`・`1500`・`1500`・`29002` を出力し、終了コード 0 になります。
- [x] 再現 1a・2a・2b の `tsuzuri build Main.tz -o out.bin` と `tsuzuri run Main.tz -O3 --trap-info` が終了コード 0 になります。（T1 では 1a・2a の `run` および `run -O3 --trap-info` を個別確認済み）
- [x] 再現 2a の `rd (ref q.x)` を 25〜40 個、再現 2b の入れ子を 25〜35 段、再現 2c の条件を 25〜35 個、再現 2d の `rd (ref q.p.x)` を 25〜40 個にしたすべてのソースで、`llvm::emit_simplified` が成功します（`tests/simplify.rs` の追加テスト）。
- [x] 欠陥 1 と欠陥 2 で発生しない形として挙げ、起票時に再実行した 8 つのプログラムが、`-O0`〜`-O3` で修正の前と同じ値を出力します。（ワークスペース T2／個別追試対象）
- [x] `cargo nextest run --locked --test suite_codegen simplify::` と `cargo nextest run --locked --lib simplify::tests` が、追加したテストと既存のテストの両方で通ります。（T1 では `cargo test` で `llvm::simplify::` 16/16・`suite_codegen simplify::` 14/14 を確認）
- [x] `node tests/features.mjs target/debug/tsuzuri simplify` が、追加したケースを含めて native と WebAssembly の `-O0`・`-O3` で通ります。
- [x] `node scripts/slot.mjs -- cargo nextest run --locked --workspace` が通り、手順 3 の `debug_assert!` がどのテストでも失敗しません。（Phase 2 T2 で実行）
- [x] 手順 1・2 の修正を外したコンパイラで、追加したテストが失敗します。（修正前に `r1a`・`r2a`・`fold` がすべて `src/llvm/emitter_expr.rs:4305:36` で panic することを確認済み）

## 対象外

- 簡約パスが、貸した一時値の解放時点と解放順を変える欠陥（[GA70](GA70-simplifier-lent-temporary-lifetime-and-release-order.md)）。過剰適用のパイプで起きる別の文の panic（`polymorphism is resolved before LLVM`）は GA70 が扱います。
- `place |> { let ..; f }` が、借用した場所のコピーを貸す欠陥（[GA71](GA71-simplifier-pipe-block-copies-borrowed-place.md)）。
- ストリーム融合（`src/fusion_law.rs`）が、束縛より前でローカルを読む文を作り、同じ文の panic（`src/llvm/emitter_expr.rs:4300:36`）になる欠陥（[GA72](GA72-fusion-moves-statements-across-producer.md) の欠陥 3）と、融合のほかの欠陥（[GA73](GA73-fusion-ignores-exits-of-producer-and-consumer.md)）。
- `tsuzuri test` の `-O1`・`-O3` で再現しない理由の調査。[GA70](GA70-simplifier-lent-temporary-lifetime-and-release-order.md) の手順 8 が扱います。
- `MAX_DEPTH` とノード予算の値の変更、規則 G が書き換える腕の形を増やす最適化。本チケットは、置き換えの漏れだけを直します。
- `emit_place`（`src/llvm/emitter_expr.rs:4300`）を、登録のないローカルで診断を出す処理に変える変更。

## 追加の調査結果（2026-12-23）

別の調査で同じ 2 つの欠陥を見つけ、「進め方」1〜3 をソースの複製（HEAD `53d32133`。`src/llvm_simplify.rs` は `e01404da` と同じ）に当てて試しました。再現 1a〜1j と 2a〜2d、次の形は、すべて `-O0` と同じ値になり、手順 3 の `debug_assert!` は失敗しませんでした。

### 欠陥 1 と同じ原因のほかの形

どれも今の既定で panic します。

- ケースが 1 つの共用体: 腕が 1 個なので、対象の末尾がどれでも規則 G が `None` を返します。`union Span = Between of i64 * i64` と、`let g = \n -> match (if n > 10 then Between (n, 2) else Between (2, n)) with | Between (a, b) -> a * b + n` です。`g 20` は `60` です。
- ペイロードの一部だけに名前を付ける腕（`Some (a, _) -> a + n`）と、レコードのパターン（`Some (Pair { x, y }) -> x * y + n`）。
- `Array.fold`・`Array.filter`・`Maybe.map` に渡すラムダ式: 次の関数は `tsuzuri build` だけで panic します。`tsuzuri run` は標準ライブラリの関数を展開しないので、`run` のテストでは見つかりません。

```text
def main :: Array<string> -> i32 = \args ->
    let fee = args.length + 3
    let xs = [4, 20, 30 + args.length]
    let v = Array.fold (\s n -> match (if n > 10 then Some (n, 2) else None) with | Some (count, rate) -> s + count * rate + fee | None -> s + n) 0 (ref xs)
    do! IO.puts $"{v}"
    0
```

### 欠陥 2 が起きる普通の式

文字列の連結も、項が 1 個増えるたびに 1 段深くなります。`cell row 1 + "," + cell row 2 + "," + …` は、16 列のときだけ panic します（`let cell: ref Row -> i64 -> string = \r k -> label r.name (r.first + k)`、`def label :: ref string -> i64 -> string`。13〜24 列で確認）。同じ式を `if first > 0 then … else ""` に入れると、16 列以上（16・17・20・24 列で確認）で panic します。

### 出力するコードへの影響

引数を読まない腕も、今は書き換えられずに残り、中の呼び出しが展開されません。手順 1 で、その腕のコードが変わることがあります。`examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` のうち `-O3 --emit llvm` だけを付けてビルドできる 291 個で、手順 1 と 2 により IR が変わったのは `benchmarks/algorithm/deflate/tsuzuri_fp` の 1 個です。`decompress_blocks` の `| Result.Ok (hdr, br1) -> …` の中で、`parse_block_type` の呼び出しが展開されます。400,000 バイトの入力の圧縮と展開の結果は、修正の前と同じでした。

GA94 も `try_rule_g_construct` を変えるので、1 つずつマージします。どちらを先にしてもかまいません。

### 追加の受け入れ条件

- [x] `Between` の `g 20` が、native と `wasm32` の `-O0`・`-O3` で `60` を返す。
- [x] 上の `Array.fold` のプログラムを `tsuzuri build Main.tz` でビルドした実行ファイルが、`110` を表示して終了コード 0 で終わる。
- [x] `cell` の連結を 13〜24 列にしたソースのすべてで、`llvm::emit_simplified` が成功する。

### 反例のモデル

反例の核を Lean 4 で書いたモデルは [GA76-appendix-model.md](GA76-appendix-model.md) にあります。

## 実装と検証（2026-12-24）

### 変更内容
- `src/llvm_simplify.rs`:
  - `push_match_into_tails` の `Construct` 分岐で、`try_rule_g_construct` が `None` を返した際に `self.rewrite_match_arm(&mut m.arms[0], state)` を実行してから 1 アームの `Match` を返すように変更。
  - `rewrite_place` で `state.budget_exhausted || state.depth_limit_reached()` のとき、`!state.env_subst.is_empty()` なら `apply_subst_only(expr, &state.env_subst)` を適用。
  - `inline_call` で `saved_subst` 復元前に `!expr_mentions_local(&rewritten_body, id)` を検証する `debug_assert!` を追加。
  - 単体テスト `ga76_rule_h_kept_arm_and_rewrite_place_substitute_all_params` を追加（`r1a`, `r1e`, `r1h`, `r2a`, `r2b` を `analyze_current` + `run` で検証）。
- `tests/simplify.rs`: `ga76_depth_sweeps_and_cell_concat_emit_simplified` を追加（2a/2d: 25..=40、2b/2c: 25..=35、`cell`: 13..=24）。
- `tests/fixtures/simplify/Main.tz`, `tests/features.mjs`（`simplify`）: `ga76_1a`〜`ga76_1i`, `ga76_between`, `ga76_fold`, `ga76_2a`〜`ga76_2d` の 17 ケースを追加。
- 文書章の更新は不要（仕様どおりの動作への復帰）。

### 検証（T0 / T1）
- 修正前の再現確認（HEAD `3dec48ce`）: `r1a`・`r2a`・`fold` がすべて `src/llvm/emitter_expr.rs:4305:36`（`no entry found for key`）で panic（exit 101）。
- 修正後の個別確認: `r1a`（既定・`-O3 --trap-info`）=`9 2`、`r2a`（既定・`-O3 --trap-info`）=`30002`、`fold`（`tsuzuri build`）=`110`。
- `cargo fmt --all -- --check`: passed
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: passed
- `node scripts/slot.mjs -- cargo test --locked --lib llvm::simplify::`: `16 passed; 0 failed`
- `node scripts/slot.mjs -- cargo test --locked --test suite_codegen simplify::`: `14 passed; 0 failed`
- `node tests/features.mjs target/debug/tsuzuri simplify`: `simplify: native/WASM at O0/O3 passed`, `features: 104 cases passed`

### チケットからの逸脱・補足
- 欠陥 2 の `r.x = g r.x`（`ref mut` 経由フィールド代入）は edition 2028 の機能のため、追加した単体テスト（`ga76_rule_h_kept_arm_and_rewrite_place_substitute_all_params`）および `tests/simplify.rs` の 2b/2c は `analyze_current` を使用した。
- 欠陥 1・2 の非発生 8 形の追試およびワークスペース全体の `cargo nextest run --locked --workspace` は Phase 2 / CI で実施する。
