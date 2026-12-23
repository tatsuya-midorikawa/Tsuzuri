# GA83: パターンで分解する `let` と `let ... else` の初期化式にある `ref <rvalue>` の一時値を所有権検査（`src/ownership_control.rs`）がブロックの終わりまで生かし、OWN-034 が `E1013` と定める次の文への借用の持ち越しが受理され、呼び出しへ直接渡した `ref <rvalue>` の解放時点と順序も OWN-034 の文と実装・ほかの文書で食い違う

| 項目 | 内容 |
| --- | --- |
| ID | GA83 |
| 分類 | 不具合（所有権検査が、仕様が `E1013` と定めるプログラムを受理する）と、文書どうしの矛盾（`let ... else` の扱い、呼び出しへ直接渡した `ref <rvalue>` の解放時点と順序） |
| 優先度 | P3（受理されたプログラムは一時値をブロックの終わりまで保持し、参照をブロックの外へ出す形は `E1013` になるので、`-O0` と `TSUZURI_SIMPLIFY=off` ではメモリ安全で、影響が仕様と実装の食い違いと、同じ束縛の 2 つの書き方で検査の結果が分かれることに限られるため） |
| 規模 | M |
| 依存 | –（承認で「進め方」1 の案 B に決まった場合だけ、`-O1`〜`-O3` の受け入れ条件が [GA70](GA70-simplifier-lent-temporary-lifetime-and-release-order.md) の修正を必要とします） |
| 関連 | [A48](_completed/A48-explicit-ref-rvalue-temporary-lifetime.md)（`ref <rvalue>` の一時スロットと OWN-034 を追加したチケット。決定 D1 が呼び出しの一時値の経路を残した）, [NS04](_completed/NS04-irrefutable-binding-patterns.md)（分解する `let` を 1 アームの `match` へ下げたチケット）, [B15](_completed/B15-let-else-diverging-guard-binding.md)（`let ... else` を 2 アームの `match` へ下げたチケット）, [GA70](GA70-simplifier-lent-temporary-lifetime-and-release-order.md)（`-O1`〜`-O3` で `let ... else` と単一ケース union の対象の一時値を本体より先に解放する欠陥）, [GA69](GA69-region-contract-stores-borrow-of-temporary.md)（呼び出しの一時値への参照を格納する関数を検査が受理する欠陥） |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 要承認: `let ... else` について `docs/language.md:3863`（2 アームの `match` と「完全に同一」）と `:2757`（OWN-034。`let` 変数束縛で文の終端より外側へ延長すると `E1013`）が矛盾し、呼び出しへ直接渡した `ref <rvalue>` の解放時点と順序について `:2757`（文の終端で逆順）と `:3804`・`docs/architecture.md:2022`・`tsuzuri-docs` の `docs/ownership/drop.md:99`（呼び出しが戻った直後に作った順）が矛盾しているので、どちらの文に合わせるかの決定が必要（推奨は「進め方」1 の案 A と案 C）。`else` のない分解 `let` を `E1013` にする部分は、OWN-034 に書かれた動作へ戻す修正 |
| 影響 | (1) タプル・レコード・単一ケース union のパターンで分解する `let` か `let ... else` の初期化式に `ref <rvalue>` を書き、その借用を持つパターン変数を次の文以降で読むプログラム（今は受理され、案 A の修正後は `E1013`）。(2) 同じ `let` の初期化式に文の一時スロットがあり、パターン変数が借用を持たないプログラム（利用者定義の `Drop` の実行が、ブロックの終わりから `let` 文の終わりへ早まる）。(3) 呼び出しへ直接渡した `ref <rvalue>` の `Drop` の時点を文書から読み取る利用者（案 C では文書だけを直し、動作は変えない）。`tests/`・`std/`・`benchmarks/`・`examples/`・`docs/language/` と `tsuzuri-docs` の `docs/` に、(1) の形を 1 行で書いた箇所はない（`rg` で検索）。native（macOS arm64）で確認 |
| 主な影響ファイル | `src/ownership_control.rs`（`eval_match`）, `src/check.rs`（`TypedMatch`）, `src/control.rs`（`match_value_with_soft`）, `src/llvm_control.rs`（`match_expression`）, `docs/language/03-types-and-memory.md`, `docs/language/05-control-and-expressions.md`, `docs/architecture/04-ownership-and-lowering.md`, `spec/rules/OWN.md`, `tests/conformance/OWN/`, `tests/borrow_syntax.rs`, `tsuzuri-docs`（`docs/ownership/borrowing.md`・`lifetimes.md`・`drop.md`、`docs/expressions/bindings-and-values.md`） |
| 再現 | 「現状」を参照 |

## 現状

明示的な共有借用 `ref expr` の `expr` が場所でない値式のとき（以下 `ref <rvalue>`）、評価結果は一時値に置かれます。この一時値について、次の 3 件を扱います。以下、`let (r, k) = ...` のようにパターンで分解する `let` を「分解 `let`」と書きます。

| 件 | 内容 | 種類 |
| --- | --- | --- |
| 欠陥 1 | `else` のない分解 `let`（タプル・レコード・単一ケース union のパターン）が、`ref <rvalue>` の借用を持つパターン変数を受理し、一時値をブロックの終わりまで生かす | コンパイラの欠陥（仕様は `E1013`） |
| 文書の矛盾 1 | `let ... else` で同じ形を書いたときの動作を、`docs/language.md:3863` は受理、`:2757` は `E1013` と読める | 文書どうしの矛盾 |
| 文書の矛盾 2 | 呼び出しへ直接渡した `ref <rvalue>` の一時値の解放時点と順序を、`:2757` は文の終端で逆順、`:3804` などは呼び出しが戻った直後に作った順と書いている | 文書どうしの矛盾（コンパイラの欠陥ではない） |

3 件とも、次の規則 OWN-034 の読み方に関わります。`docs/language.md:2756-2757`（生成元は `docs/language/03-types-and-memory.md:264-265`）の段落は、`ref mut expr` を扱う最後の 1 文を除くと次のとおりです。

> 明示的共有借用 `ref expr` において、`expr` が局所プレースでない値式（文字列・配列・レコードリテラル、関数呼び出し結果、算術・構築式など）である場合、評価結果は包含する最小の文（`let` 初期化式、式文、ブロック末尾式、分岐アームや条件式の評価単位）の終端まで生存する匿名一時スロットへ自動的に束縛され、共有参照 `ref T` として安全に借用できます。同一文内に複数の `ref expr` 一時スロットが存在する場合は左から右へ評価され、文の終端で逆順に破棄（`Drop` 実行およびヒープ解放）されます。一時スロットの借用を `let` 変数束縛・関数の戻り値・外部コレクションへの格納によって文の終端より外側へ延長するコードは `E1013` で拒否されます。

`spec/rules/OWN.md:40` の OWN-034 は次の文です。

> An explicit shared borrow `ref e` of a non-place value expression `e` MAY borrow a temporary dropped at the end of the enclosing statement, MUST NOT outlive that statement (E1013), and `ref mut e` of a non-place MUST be rejected.

実装には、`ref <rvalue>` の一時値を扱う経路が 2 つあります。

- **文の一時スロット**: 型検査は `ref <rvalue>` の位置を `explicit_rvalue_borrows` に記録します（`src/check/checker_expr.rs:3237-3246`）。所有権検査は、記録された `Borrow` に合成ローカル `$tmp.N` を割り当て（`collect_rvalue_borrow_locals`、`src/ownership/call_facts.rs:4223-4267`）、評価の境界ごとに `finish_stmt_temps`（`src/ownership/checker_body.rs:8455-8550`）で、境界の外へ出る値が `$tmp.N` の借用を持たないことを検査します。エミッタは値をスロットへ退避し、最も内側のスコープへ登録します（`src/llvm/emitter_expr.rs:3378-3417`。登録は `:3412-3417`）。スロットは、スコープの終わりに登録の逆順で解放されます（`drop_scope`、`:7493-`）。
- **呼び出しの一時値**: `temporary_borrows`（`src/constants.rs:877-993`）が、呼び出しの引数の `Borrow(value, false)` を `BorrowOperand(value)` に置き換えます（`:896-898`、`:976-978`）。エミッタは値をスロットへ退避して `cleanup` に積み（`operand_borrow`、`src/llvm/emitter_expr.rs:5710-5741`）、呼び出しが戻った直後に、`release_operands`（`:5743-5760`）が積んだ順に解放します。

再現に使った環境は macOS arm64（native）、コンパイラは `target/debug/tsuzuri`（`tsuzuri 2026.12.22+stable.1`、HEAD `e01404da`）です。各プログラムは 1 つのディレクトリに `Main.tz` として置き、そのディレクトリで下記のコマンド（`tsuzuri` は `target/debug/tsuzuri`）を実行しました。出力は 1 行に 1 値ですが、下では ` / ` で区切って 1 行に書きます。`tsuzuri run` は native だけを対象にするので、WebAssembly では実行していません。Linux と Windows でも実行していません。「起票時」と書いた形は、検証者 2 名の記録にはなく、チケットを書くときに同じコンパイラで実行したものです。

### 欠陥 1: `else` のない分解 `let` が、`ref <rvalue>` の借用を持つパターン変数を受理し、一時値をブロックの終わりまで生かす

仕組みは次のとおりです。

- 構文解析は、パターンを持つ `let` に `MatchOrigin::LetDestructuring` を付けます（`src/parser.rs:5184-5192`）。`else` があれば `MatchOrigin::LetElse` に替えます（`:5246`、`:5260`）。
- 型検査の `lower_pattern_binding`（`src/check/checker_expr.rs:1063-1145`）は、後続の文全体を本体とする 1 アームの `match`（`:1133-1143`）を作ります。`else` があれば 2 アームです（`:1110-1132`）。`MatchOrigin` は網羅性検査の `MatchCoverage` へ渡されるだけで（`src/control.rs:1142-1155`）、型付き木の `TypedMatch`（`src/check.rs:4112-4116`。フィールドは `local`・`value`・`arms`）には残りません。
- 所有権検査の `eval_match`（`src/ownership_control.rs:1070-1374`）は、対象を評価する間だけ `stmt_temps` を積み（`:1087-1089`）、アームをすべて検査した後に `finish_stmt_temps(&scru_temps, Some(&result), span)` を呼びます（`:1368-1372`）。外へ出る値として検査されるのは `match` の結果 `result` だけです。分解 `let` ではアームの本体が後続の文全体なので、パターン変数は後続のどの文でも一時スロットを読めます。`src/ownership_control.rs` と `src/ownership/` に `MatchOrigin` の参照はありません（`grep -c MatchOrigin src/ownership_control.rs` は 0）。
- パターンのない束縛 `let r = <初期化式>` では、所有権検査は初期化式の間だけ `stmt_temps` を積み（`src/ownership/checker_body.rs:8221-8223`）、束縛の直後に `finish_stmt_temps(&init_temps, bound_escape.as_ref(), local.span)` を呼びます（`:8290-8294`）。`bound_escape`（`:8263-8265`）は、利用者が書いた `_` 以外の名前に束縛した値です。この値が `$tmp.N` の借用を持つと、`BorrowOfTemporary` の `E1013` になります（`:8465-8485`）。
- エミッタの `match_expression`（`src/llvm_control.rs:1413-`）は、スコープを積んでから（`:1433`）対象を評価します（`:1441-1452`）。対象の中の `ref <rvalue>` のスロットはこのスコープに登録されるので、アームが終わった後、つまりブロックの終わりに解放されます。パターンのない束縛は、初期化式用のスコープを積み（`src/llvm/emitter_expr.rs:1551`）、束縛の終わりに解放します（`:1589`、`:1643`）。

再現 1a（タプル・レコードのパターン、一時値 2 個、借用を持たないパターン変数）:

```text
record T { id: i64, data: [i64] }
instance Drop<T> {
    fn drop value = do! IO.puts ("drop " + str value.id)
}
def mk :: i64 -> T = \id -> {
    do! IO.puts ("new " + str id);
    T { id: id, data: new [i64](4, \i -> id + i) }
}
def peek :: ref T -> i64 = \t -> { do! IO.puts ("use " + str t.id); t.data[0] + t.data[3] }
def id_ref :: ref T -> ref T = \t -> t
record Pair { r: ref T, k: i64 }

// 1: タプルのパターン
def tuple_pattern :: i64 -> i64 = \n -> {
    let (r, k) = (ref (mk n), 2);
    do! IO.puts "next statement";
    peek r + k
}
// 2: レコードのパターン
def record_pattern :: i64 -> i64 = \n -> {
    let { r, k } = Pair { r: ref (mk n), k: 2 };
    do! IO.puts "next statement";
    peek r + k
}
// 3: 一時値 2 個と、後から束縛するローカル
def order :: i64 -> i64 = \n -> {
    let (a, b) = (ref (mk n), ref (mk (n + 1)));
    let later = mk (n + 2);
    do! IO.puts "next statement";
    peek a + peek b + peek later
}
// 4: どのパターン変数も借用を持たない形
def value_only :: i64 -> i64 = \n -> {
    let (x, k) = (peek (id_ref (ref (mk n))), 2);
    do! IO.puts "next statement";
    x + k
}
// 対照: パターンのない let は、let 文の終わりで一時値を解放する
def plain_value :: i64 -> i64 = \n -> {
    let x = peek (id_ref (ref (mk n)));
    do! IO.puts "next statement";
    x
}

def main :: unit -> i32 = \() ->
    do! IO.puts ("res " + str (tuple_pattern 100))
    do! IO.puts ("res " + str (record_pattern 200))
    do! IO.puts ("res " + str (order 400))
    do! IO.puts ("res " + str (value_only 500))
    do! IO.puts ("res " + str (plain_value 600))
    0
```

```text
$ tsuzuri check Main.tz        # 診断なし、終了コード 0
$ tsuzuri run Main.tz -O0
new 100 / next statement / use 100 / drop 100 / res 205
new 200 / next statement / use 200 / drop 200 / res 405
new 400 / new 401 / new 402 / next statement / use 400 / use 401 / use 402 / drop 402 / drop 401 / drop 400 / res 2415
new 500 / use 500 / next statement / drop 500 / res 1005
new 600 / use 600 / drop 600 / next statement / res 1203
```

- 観測した結果: 1〜3 の関数では、パターン変数が次の文で一時値を読み、一時値はブロックの終わりに、後から束縛したローカル `later` の後で、作った逆順に解放されます。4 の関数（起票時）では、パターン変数が借用を持たなくても、一時値の `Drop` が次の文より後に実行されます。対照の `plain_value` は、次の文より前に `Drop` を実行します。
- 期待する結果: 15・21・27 行目の `let` で `E1013` になります。OWN-034 は「`let` 初期化式」を文の単位に挙げ、「一時スロットの借用を `let` 変数束縛…によって文の終端より外側へ延長するコードは `E1013` で拒否されます」と定めています。`docs/language.md:3860`（分解 `let` の規定）は、分解 `let` の文が後続の文全体に及ぶとは書いていません。4 の関数は、`plain_value` と同じ `new 500 / use 500 / drop 500 / next statement / res 1005` になります。
- レベル: `-O0`・`-O1`・`-O2`・`-O3`・オプションなし・`TSUZURI_SIMPLIFY=off` を付けた `-O3`・`-O0 --backend fast` の 7 通りで、出力は上と同じでした。

再現 1b（単一ケース union のパターン）:

```text
record T { id: i64, data: [i64] }
instance Drop<T> {
    fn drop value = do! IO.puts ("drop " + str value.id)
}
def mk :: i64 -> T = \id -> {
    do! IO.puts ("new " + str id);
    T { id: id, data: new [i64](4, \i -> id + i) }
}
def peek :: ref T -> i64 = \t -> { do! IO.puts ("use " + str t.id); t.data[0] + t.data[3] }
union W {s} = Wrap of ref {s} T

def union_pattern :: i64 -> i64 = \n -> {
    let W.Wrap r = W.Wrap (ref (mk n));
    do! IO.puts "next statement";
    peek r
}

def main :: unit -> i32 = \() ->
    do! IO.puts ("res " + str (union_pattern 100))
    0
```

```text
$ tsuzuri check Main.tz                            # 診断なし、終了コード 0
$ tsuzuri run Main.tz -O0                          # new 100 / next statement / use 100 / drop 100 / res 203
$ TSUZURI_SIMPLIFY=off tsuzuri run Main.tz -O3     # 同上（-O0 --backend fast も同じ）
$ tsuzuri run Main.tz -O1                          # new 100 / drop 100 / next statement / use 0 / trap: index out of bounds at ./Main.tz:9:69（終了コード 1。-O2、-O3、オプションなしも同じ）
```

期待する結果は、13 行目の `let` での `E1013` です。`-O1`〜`-O3` で一時値が `use` より前に解放されるのは、簡約パスの規則 G が既知コンストラクタのペイロードを `let` 束縛へ移すためで、[GA70](GA70-simplifier-lent-temporary-lifetime-and-release-order.md) の経路 2 が扱います。

発生する形と発生しない形は次のとおりです。各行は、再現 1a の `record T`・`Drop`・`mk`・`peek`（使う行では `id_ref`・`Pair`）の宣言の後に `def f :: i64 -> i64 = \n -> { <let>; do! IO.puts "next statement"; <式> }` と書き、`main` から `f 100` を呼んだプログラムです（最上位の形を除く）。

| `let` と後続の式 | `tsuzuri check` | `-O0` の出力 | 実行 |
| --- | --- | --- | --- |
| `let (r, k) = (ref (mk n), 2)`、`peek r + k` | 受理 | `new 100 / next statement / use 100 / drop 100 / res 205` | 検証者 |
| `let { r, k } = Pair { r: ref (mk n), k: 2 }`、`peek r + k` | 受理 | `new 200 / next statement / use 200 / drop 200 / res 405`（この行だけ `f 200` を呼んだ） | 検証者 |
| `let ((a, b), k) = ((ref (mk n), ref (mk (n + 1))), 2)`、`let later = mk (n + 2)`、`peek a + peek b + peek later + k` | 受理 | `new 100 / new 101 / new 102 / next statement / use 100 / use 101 / use 102 / drop 102 / drop 101 / drop 100 / res 617` | 検証者 |
| `let (r, k) = (id_ref (ref (mk n)), 2)`（借用を返す関数を通す）、`peek r + k` | 受理 | `new 100 / next statement / use 100 / drop 100 / res 205` | 起票時 |
| `let { id, data } = id_ref (ref (mk n))`（参照の先を分解する）、`id + data[0]` | 受理 | `new 100 / next statement / drop 100 / res 200` | 起票時 |
| `let (_, k) = (ref (mk n), 2)`、`k` | 受理 | `new 100 / next statement / drop 100 / res 2` | 起票時 |
| エントリファイルの最上位に `let v: Vec<i64> = Vec.of_array [1]`、`let (r, k) = (ref (Vec.to_array v), 2)`、`r[0] + k` | 受理 | `3` | 検証者 |
| `let r = ref (mk n)`、`peek r` | 束縛名 `r` の位置で `E1013`（`temporary value borrowed with 'ref' does not live beyond this statement; bind it with 'let' first`） | – | 検証者 |
| `let r = ref (mk n)`、`n`（`r` を読まない） | 同じ `E1013` | – | 起票時 |
| `let t = (ref (mk n), 2)`、`let (r, k) = t`、`peek r + k` | 1 つめの `let` の束縛名 `t` の位置で同じ `E1013` | – | 検証者 |
| `let t = id_ref (ref (mk n))`、`t.id` | 束縛名 `t` の位置で同じ `E1013` | – | 起票時 |
| `let _ = ref (mk n)`、`n` | 受理 | `new 100 / drop 100 / next statement / res 100` | 起票時 |
| `let t = mk n`、`let (r, k) = (ref t, 2)`、`peek r + k`（場所の借用） | 受理（仕様どおり） | `new 100 / next statement / use 100 / drop 100 / res 205`（`-O3` も同じ） | 検証者 |

- 受理された形で、参照をブロックの外へ出すプログラムは `E1013` になります。検証者が実行した形は、内側のブロックの末尾式（`{ let (r, k) = (ref (mk n), 2); r }` を外側の `let` へ束縛。位置はパターンの先頭）、関数の結果（位置はパターンの先頭）、分解 `let` より前に宣言した `let mut` のローカルやレコードへの代入（`assignment lets a reference to a temporary value outlive this statement`）、ループの次の反復への持ち越し、`Vec.push`、返すクロージャの捕捉です。
- ループの本体・`return`・`break`・入れ子のタプルのパターンで、パターン変数を同じブロックの中だけで読む形は、`-O0`・`-O3`・`TSUZURI_SIMPLIFY=off` の `-O3` で、どの `use N` も `drop N` より前に出力され、`drop` は一時値 1 個につき 1 回でした（検証者）。簡約パスが書き換えない限り、受理されたプログラムが解放後の一時値を読む形は見つかっていません。
- この欠陥は、後の変更で検査が外れたものではありません。NS04 の分解 `let`（2026-11-24 のコミット）は、A48（2026-12-07 起票）が入る前から `match` の経路を通っていました。A48 の `:33` は「`let r = ref (Vec.to_array v)` のようにローカル変数 `r` に束縛して次行へ持ち越そうとした場合…既存の借用検査が **`E1013` で 100% 確実に拒否**する」と書いていますが、パターンの形は決めていません。`tests/conformance/OWN/OWN-034-explicit-ref-rvalue-escape-rejected.tz` が検査するのは、パターンのない `let r = ref (Vec.to_array v)` だけです。過去のコンパイラをビルドしての確認はしていません。

### 文書の矛盾 1: `let ... else` は、`docs/language.md:3863` では `match` と同じく受理、`:2757`（OWN-034）では `E1013` と読める

実装は欠陥 1 と同じ経路です。`MatchOrigin::LetElse` の束縛は 2 アームの `match` になり、`eval_match` が対象の一時スロットを 2 つのアームの後で閉じます。

再現 2:

```text
record T { id: i64, data: [i64] }
instance Drop<T> {
    fn drop value = do! IO.puts ("drop " + str value.id)
}
def mk :: i64 -> T = \id -> {
    do! IO.puts ("new " + str id);
    T { id: id, data: new [i64](4, \i -> id + i) }
}
def peek :: ref T -> i64 = \t -> { do! IO.puts ("use " + str t.id); t.data[0] + t.data[3] }
def id_ref :: ref T -> ref T = \t -> t

// 1: パターン変数が一時値の借用を持つ
def let_else :: i64 -> i64 = \n -> {
    let Maybe.Some r = Maybe.Some (ref (mk n)) else return 0;
    do! IO.puts "next statement";
    peek r
}
// 2: 同じ内容を match で書いた形
def by_match :: i64 -> i64 = \n ->
    match Maybe.Some (ref (mk n)) with
    | Maybe.Some r -> { do! IO.puts "next statement"; peek r }
    | _ -> 0
// 3: どのパターン変数も借用を持たない形
def value_only :: i64 -> i64 = \n -> {
    let Maybe.Some x = Maybe.Some (peek (id_ref (ref (mk n)))) else return 0;
    do! IO.puts "next statement";
    x
}

def main :: unit -> i32 = \() ->
    do! IO.puts ("res " + str (let_else 300))
    do! IO.puts ("res " + str (by_match 310))
    do! IO.puts ("res " + str (value_only 320))
    0
```

```text
$ tsuzuri check Main.tz        # 診断なし、終了コード 0
$ tsuzuri run Main.tz -O0      # TSUZURI_SIMPLIFY=off の -O3、-O0 --backend fast も同じ
new 300 / next statement / use 300 / drop 300 / res 603
new 310 / next statement / use 310 / drop 310 / res 623
new 320 / use 320 / next statement / drop 320 / res 643
$ tsuzuri run Main.tz -O1      # -O2、-O3、オプションなしも同じ
new 300 / drop 300 / next statement / use 0 / trap: index out of bounds at ./Main.tz:9:69（終了コード 1）
```

2 つの文書は、1 の関数について別の結果を定めています。

- `docs/language.md:3863`（生成元は `docs/language/05-control-and-expressions.md:141`）: 「評価順序・所有権移動・共有借用ビュー・`ref mut` 共用体ペイロード束縛（A42）・`const def` 定数評価・未束縛部分および先行ローカル変数の逆順 `Drop` 解放順序・生成 IR は、後続文全体を `<rest>` とした 2 アームの `match <expr> with | <pattern> -> <rest> | _ -> <diverging_expr>` と完全に同一であり、」。この文に従うと、`let_else` は `by_match` と同じ動作になります。`match` のアームの変数が対象の一時スロットを読む形は、A48 のテスト（`tests/borrow_syntax.rs:566-568`）が受理として固定しています。`docs/architecture.md:1018` も、`let ... else` を `TypedExprKind::Match` へ下げると書いています。`-O0` の出力は、この文のとおりです。
- `docs/language.md:2757`（OWN-034）: `r` は `let` 変数束縛で、「`let` 初期化式」の終端より後の文で一時スロットを読みます。この文に従うと、14 行目は `E1013` です。

どちらの文も例外を書いていないので、`let ... else` の正しい動作は文書から決まりません。関連する観測は次のとおりです。

- 3 の関数（起票時）は、パターン変数が借用を持たなくても、`-O0` では一時値の `Drop` を次の文より後に実行します。再現 2 から `let_else` と `by_match` の定義と呼び出しを消したプログラムは、`-O0` と `TSUZURI_SIMPLIFY=off` の `-O3` で `new 320 / use 320 / next statement / drop 320 / res 643`、`-O1`・`-O2`・`-O3` で `new 320 / use 320 / drop 320 / next statement / res 643` を出力しました。`-O1`〜`-O3` で時点が変わるのは、[GA70](GA70-simplifier-lent-temporary-lifetime-and-release-order.md) の経路 2 と同じ書き換えによります。
- `-O1`〜`-O3` で `let_else` が解放後の一時値を読むのも、GA70 の経路 2 です。`by_match` も同じ経路の対象です。再現 2 から `let_else` の定義と呼び出しを消したプログラムは、`-O1`・`-O2`・`-O3`・オプションなしで `new 310 / drop 310 / next statement / use 0 / trap: index out of bounds at ./Main.tz:9:69`（終了コード 1）になります（チケットのレビュー時に同じコンパイラで実行）。
- 内側のブロックの末尾式で参照を外へ出す形（`{ let Maybe.Some r = Maybe.Some (ref (mk n)) else return 0; r }` を外側の `let` へ束縛）は、`let` のキーワードの位置で `E1013` です（検証者）。
- `while` の本体で `let Maybe.Some r = pick i (ref (mk (n + i))) else { i = i + 1; continue }` と書き、同じ反復の中で `peek r` を呼ぶ形は受理され、`-O0`・`-O3` とも `new 100 / after let-else / use 100 / drop 100 / new 101 / drop 101 / new 102 / after let-else / use 102 / drop 102 / res 410` でした（検証者）。
- 反駁できないパターンに `else` を付けた `let (r, k) = (ref (mk n), 2) else return 0` は、`W1003` だけを報告して受理されます（起票時）。

### 文書の矛盾 2: 呼び出しへ直接渡した `ref <rvalue>` の一時値は、呼び出しが戻った直後に作った順で解放されるが、OWN-034 の文は文の終端で逆順と書いている

コンパイラの欠陥ではありません。実装は完了チケット A48 の決定 D1 のとおりに動き、プログラムはメモリ安全で、どの値も 1 回だけ解放されます。食い違っているのは文書どうしです。

再現 3a（検証者のプログラム）:

```text
record T { id: i64 }
instance Drop<T> {
    fn drop value = do! IO.puts ("drop " + str value.id)
}
def mk :: i64 -> T = \id -> {
    do! IO.puts ("new " + str id);
    T { id: id }
}
def peek :: ref T -> i64 = \t -> t.id
def peek2 :: ref T -> ref T -> i64 = \a b -> a.id + b.id
def two :: i64 -> i64 -> i64 = \a b -> a + b
def pair_ids :: (ref T * ref T) -> i64 = \(a, b) -> a.id * 10 + b.id
def id_ref :: ref T -> ref T = \r -> r
def say :: i64 -> i64 = \n -> { do! IO.puts ("say " + str n); n }

def main :: unit -> i32 = \() ->
    do! IO.puts "A: two direct arguments"
    let a = peek2 (ref (mk 1)) (ref (mk 2))
    do! IO.puts "B: tuple of two borrows"
    let b = pair_ids (ref (mk 3), ref (mk 4))
    do! IO.puts "C: two calls in one statement"
    let c = two (peek (ref (mk 5))) (peek (ref (mk 6)))
    do! IO.puts "D: borrows relayed through id_ref"
    let d = peek2 (id_ref (ref (mk 7))) (id_ref (ref (mk 8)))
    do! IO.puts "E: later work in the same statement"
    let e = two (peek2 (ref (mk 9)) (ref (mk 10))) (say 1)
    do! IO.puts ("sum " + str (a + b + c + d + e))
    0
```

```text
$ tsuzuri check Main.tz        # 診断なし、終了コード 0
$ tsuzuri run Main.tz -O0
A: two direct arguments / new 1 / new 2 / drop 1 / drop 2
B: tuple of two borrows / new 3 / new 4 / drop 4 / drop 3
C: two calls in one statement / new 5 / drop 5 / new 6 / drop 6
D: borrows relayed through id_ref / new 7 / new 8 / drop 8 / drop 7
E: later work in the same statement / new 9 / new 10 / drop 9 / drop 10 / say 1
sum 83
```

- OWN-034 の文（文の終端で逆順）に従うと、A は `new 1 / new 2 / drop 2 / drop 1`、C は `new 5 / new 6 / drop 6 / drop 5`、E は `new 9 / new 10 / say 1 / drop 10 / drop 9` になります。B と D は OWN-034 の文のとおりです。同じ 2 個の一時値が、直接の引数（A）か、タプルの要素（B）か、借用を返す関数を通すか（D）で、逆の順に解放されます。
- レベル: `-O0`・`-O1`・`-O2`・`-O3`・オプションなし・`TSUZURI_SIMPLIFY=off` の `-O3`・`-O0 --backend fast` で、出力は上と同じでした。

どちらの経路になるかは、`temporary_borrows`（`src/constants.rs:877-993`）が決めます。引数の `Borrow(value, false)`（`value` は場所でない）を `BorrowOperand` に置き換える条件は、次の 2 つを両方満たすことです。

- 呼び出しが仮引数を一度にすべて受け取る（`single_stage`、`:938-960`）。利用者の関数と組み込み関数は、引数の数が仮引数の数と等しいとき。型クラスのメソッドは、選ばれた実装の仮引数の数と等しいとき（実装が決まっていないときは、引数が 1 個のとき。`:951-958`）。それ以外の呼び出し先（関数値）は、引数が 1 個のとき（`:959`）。
- 結果の型が借用を持たない（`loan_free`、`:966`）か、領域契約を持つ関数で、その仮引数が結果の借用元に入っていない（`:967-975`）。

条件を満たさない `ref <rvalue>` は `Borrow` のまま残り、文の一時スロットになります（`CheckedModule::is_explicit_rvalue_borrow`、`src/check.rs:3296-3316`）。

再現 3b（起票時。経路が分かれる形）:

```text
record T { id: i64 }
instance Drop<T> {
    fn drop value = do! IO.puts ("drop " + str value.id)
}
def mk :: i64 -> T = \id -> {
    do! IO.puts ("new " + str id);
    T { id: id }
}
def peek :: ref T -> i64 = \t -> t.id
def pick {r} :: ref T -> ref {r} T -> ref {r} T = \_ b -> b
def say :: i64 -> i64 = \n -> { do! IO.puts ("say " + str n); n }

@inline(never)
def call1 :: (ref T -> i64) -> i64 = \g -> g (ref (mk 12)) + say 2
@inline(never)
def call2 :: (i64 -> ref T -> i64) -> i64 = \g -> g 3 (ref (mk 13)) + say 3

def main :: unit -> i32 = \() ->
    let base = mk 0
    do! IO.puts "F: one direct argument, later work"
    let f = peek (ref (mk 11)) + say 1
    do! IO.puts "G: function value, one argument"
    let g = call1 (\a -> a.id)
    do! IO.puts "H: function value, two arguments"
    let h = call2 (\k a -> a.id + k)
    do! IO.puts "I: explicit borrow on the left of a pipeline"
    let i = (ref (mk 14) |> peek) + say 4
    do! IO.puts "J: region contract, the parameter is not a source of the result"
    let j = (pick (ref (mk 15)) (ref base)).id + say 5
    do! IO.puts "K: implicit borrow on the left of a pipeline"
    let k = (mk 16 |> peek) + say 6
    do! IO.puts ("sum " + str (f + g + h + i + j + k))
    0
```

```text
$ tsuzuri run Main.tz -O0
new 0
F: one direct argument, later work / new 11 / drop 11 / say 1
G: function value, one argument / new 12 / drop 12 / say 2
H: function value, two arguments / new 13 / say 3 / drop 13
I: explicit borrow on the left of a pipeline / new 14 / say 4 / drop 14
J: region contract, the parameter is not a source of the result / new 15 / drop 15 / say 5
K: implicit borrow on the left of a pipeline / new 16 / drop 16 / say 6
sum 90 / drop 0
```

`-O0`・`-O1`・`-O2`・`-O3`・オプションなし・`TSUZURI_SIMPLIFY=off` の `-O3`・`-O0 --backend fast` で同じ出力でした。再現 3a と 3b の結果をまとめると次のとおりです。

| 形 | 解放の時点と順序 | 再現 |
| --- | --- | --- |
| 利用者の関数へ仮引数をすべて渡し、結果が借用を持たない（`peek (ref (mk 11))`、`peek2 (ref (mk 1)) (ref (mk 2))`） | 呼び出しが戻った直後、作った順 | A・C・E・F |
| 引数 1 個で呼ぶ関数値（`g (ref (mk 12))`） | 呼び出しが戻った直後 | G |
| 領域契約の関数で、結果の借用元でない仮引数（`pick (ref (mk 15)) (ref base)`） | 呼び出しが戻った直後 | J |
| 暗黙に借用される一時値（`peek2 (mk 1) (mk 2)`、`mk 16 \|> peek`） | 呼び出しが戻った直後、作った順 | 検証者の別プログラム（`new 1 / new 2 / drop 1 / drop 2`）・K |
| タプルの要素（`pair_ids (ref (mk 3), ref (mk 4))`） | 文の終わり、逆順 | B |
| 借用を返す関数を通した引数（`peek2 (id_ref (ref (mk 7))) (id_ref (ref (mk 8)))`） | 文の終わり、逆順 | D |
| 引数 2 個で呼ぶ関数値（`g 3 (ref (mk 13))`） | 文の終わり | H |
| パイプラインの左辺に書いた明示的な借用（`ref (mk 14) \|> peek`） | 文の終わり | I |

- 組み込み関数と型クラスのメソッドへ渡す形は、ソースの読み取りだけで、実行していません。
- H の形で呼び出し先がインライン展開されると、`-O1`〜`-O3` で一時値が本体より先に解放されます。これは [GA70](GA70-simplifier-lent-temporary-lifetime-and-release-order.md) の経路 1 が扱います。再現 3b は、`@inline(never)` を付けてこの欠陥を避けています。再現 3b から 2 つの `@inline(never)` の行を消すと、`-O1`・`-O2`・`-O3`・オプションなしで H の出力が `new 13 / drop 13 / say 3` に、最後の行が `sum 77 / drop 0` に変わります（チケットのレビュー時に実行。`-O0` と `TSUZURI_SIMPLIFY=off` の `-O3` は変わりません）。
- 一時値が 1 個でも、OWN-034 の文との違いは観測できます。F は `say 1` より前に `drop 11` を出力し、OWN-034 の文に従うと `new 11 / say 1 / drop 11` です。

文書は、次の 3 通りに分かれています。

- 文の終端で逆順（例外を書いていない）: `docs/language.md:2757`（OWN-034）、`tsuzuri-docs` の `docs/ownership/borrowing.md:118` と `docs/ownership/lifetimes.md:233`、A48 の `:38`（「同一文内に複数の `ref <rvalue>` がある場合、左から右へ評価し、文の終端で逆順に `Drop`／解放する（既存の `BorrowOperand` 一時フレームと同一規則）。」。括弧の中は実装と合いません。`BorrowOperand` は呼び出しの直後に作った順で解放されます）。
- 呼び出しが戻った直後に作った順: `docs/language.md:3804`（「呼び出しが借用した一時値は、正常に終わると呼び出しが戻った直後に作った順に解放されますが、」）、`:2797`（一時値は「呼び出しの後に解放されます」）、`docs/architecture.md:2022`（「既存の `temporary_borrows` や `const_static` が `BorrowOperand` または `Static` へ変換可能な呼び出し引数は従来経路を維持し、」）、`docs/architecture.md:1055`、`tsuzuri-docs` の `docs/ownership/drop.md:99`（「`f (ref (Guard { id: 1 })) (ref (Guard { id: 2 }))` のように呼び出し引数として借用された一時値は、呼び出しが正常に戻った直後に**生成順（1 → 2）**で破棄されます。」。再現 3a の A と同じ形で、2026-11-26 に書かれ、A48 より前からあります）、A48 の決定 D1（`:69`）。
- 文の終わりに作った順: `docs/language.md:2952`（「文の一時値は文の終わりで作った順（引数は左から、パイプラインは左辺が先）に破棄されるので、」）。

テストは今の動作を固定しています。`tests/borrow_syntax.rs:588` はタプルの形の逆順（`order == 21`）を、`:596` は直接の引数の一時値が同じ文の後の式 `(mk2 2).id` より前に解放されること（`tbl_order == 12`）を検査します。`tests/conformance/OWN/OWN-034-explicit-ref-rvalue-statement-lifetime.tz` が持つのは、`Eq.eq (ref "std") (ref ("s" + "td"))` と、借用を返す関数を通した一時値 1 個の形（`sum_ref (id_ref (ref (Vec.to_array v)))`）です。どちらの一時値も利用者定義の `Drop` を持たないので、解放の順序は出力に現れません。直接の引数 2 個の解放の順序を検査するテストはありません。`spec/rules/OWN.md` の OWN-034 の 2 つの `MUST` は、再現 3a・3b のどの形でも成り立っています。

### 形式モデルでの反例

Lean 4 のモデル（`OwnershipMovesPass2.lean` の `PatternLet`、`OwnershipMoves.lean` の `TempOrder`）は、OWN-034 の文を仕様（`specRejects`・`spec`）、ソースと観測した出力を実装（`implRejects`・`impl`）として書き、次の反例を示します。

```text
theorem cex_pattern_let :
    implRejects ⟨.pattern, true, true⟩ = false ∧ specRejects ⟨.pattern, true, true⟩ = true ∧
    ¬ (tRead < specDeath ⟨.pattern, true, true⟩)
theorem cex_order_two_arguments : impl [[1, 2]] ≠ spec [[1, 2]]
theorem cex_lifetime_two_calls : impl [[5], [6]] ≠ spec [[5], [6]]
```

F* のモデル（`OwnershipMovesPass2.fst` の Part B、`OwnershipMoves.fst` の Part 3）の補題は次のとおりです。

```text
let cex_pattern_let ()
  : Lemma (not (impl_rejects pattern_site) /\ spec_rejects pattern_site /\
           t_read >= spec_death pattern_site)
let cex_order_two_arguments ()
  : Lemma (impl_drops [1; 2] == [1; 2] /\ spec_drops [1; 2] == [2; 1] /\
           impl_drops [1; 2] =!= spec_drops [1; 2])
let cex_lifetime_two_calls ()
  : Lemma (alive spec_first 2 /\ not (alive impl_first 2))
```

- 成り立つと証明された性質: パターンのない `let` では実装と仕様の判定が一致します（`agree_simple`）。実装が受理する形では、簡約パスを通さないプログラムの読み出しが解放より前にあります（Lean の `impl_accept_is_safe`、F* は `alive_at (impl_death s)` の型付け）。呼び出しの一時値が 1 個で、同じ文に後の式がないときは、2 つの順序が一致します（`agree_single`）。検証者が `lean` と `fstar.exe` で両方のファイルを検査し、`sorry`・`admit` がないことを確認しています。
- モデルの限界: `PatternLet` は 8 通りの場合の表で、`implRejects`・`implDeath` はソースの読み取りから、`impl`・`impl_drops` は観測した出力から書かれています。定理は表を言い直したもので、上の実行結果より強い根拠にはなりません。`specRejects` は OWN-034 の文を仕様として書いたもので、「進め方」1 のどの案が正しいかは決めません。また、`specRejects` は「後の文で読む」を条件に含めますが、実装はパターンのない `let r = ref (mk n)` を、`r` を読まなくても `E1013` にします（欠陥 1 の表）。

## 進め方

1. **承認を得て、次の 2 点を決めます。**
   - 決定 1（分解 `let` と `let ... else` の規則）:
     - 案 A（推奨）: `else` の有無にかかわらず、パターンを持つ `let` の文は初期化式までとします。初期化式の値が文の一時スロットの借用を持てば `E1013` にし、一時スロットは初期化式の終わりに解放します。`docs/language.md:3863` には、`let ... else` が `match` と異なる点として、この規則を書き足します。推奨する理由は 3 つあります。(a) A48 の `:33` の設計（暗黙のスコープ延長をしない。`let` で次の行へ持ち越す形は拒否する）と合います。(b) `let (r, k) = (ref e, 2)` を拒否して、`W1003` だけが出る `let (r, k) = (ref e, 2) else return 0` を受理する食い違いが残りません。(c) 受理を前提にしたコードが、`tests/`・`std/`・`benchmarks/`・`examples/` と文書にありません。
     - 案 B: 分解 `let` と `let ... else` の両方を今の動作（`match` と同じ。一時スロットはブロックの終わりまで）のままにし、OWN-034 の段落・`spec/rules/OWN.md`・`tsuzuri-docs` に「パターンを持つ `let` の文は、後続の文全体を含む」と書きます。この場合は、`let t = (ref e, 2)` が `E1013` で `let (r, k) = (ref e, 2)` が受理される理由を文書に書くか、パターンのない `let` も受理に変える必要があります。OWN-034 の文の意味が変わるなら、`spec/README.md` の決まりに従って OWN-034 を `retired` にし、新しい番号の規則を足します。`-O1`〜`-O3` の動作は GA70 の修正を必要とします。
     - `else` のない分解 `let` だけを `E1013` にし、`let ... else` は `:3863` のとおり受理のままにする案もあります。この案では、(b) の食い違いが残ります。
   - 決定 2（呼び出しへ直接渡した `ref <rvalue>`）:
     - 案 C（推奨）: 実装を変えず、OWN-034 の段落と `tsuzuri-docs` の 2 ページに、呼び出しの一時値になる形と、その解放の時点・順序を書きます。A48 の決定 D1、`docs/architecture.md:2022`、同じ式を例にした `drop.md:99`、`tests/borrow_syntax.rs:596` が実装の側にあるためです。
     - 案 D: `temporary_borrows`（`src/constants.rs:877-993`）で明示的な `ref <rvalue>` を `BorrowOperand` にせず、すべて文の一時スロットにします。既存のプログラムで `Drop` の時点と生成 IR が変わり、`tests/borrow_syntax.rs:596`、`docs/language.md:3804`、`drop.md:99` を直す必要があります。
   - 以下の手順 2〜5 は案 A、手順 6〜9 は案 A と案 C を前提に書いています。別の案に決まった場合は、手順 2〜5 を実行せず、手順 6〜9 の文とテストの期待値を、決まった案の動作に置き換えます。
2. **型付き木に、パターンを持つ `let` から作った `match` であることを残します（`src/check.rs:4112-4116`、`src/control.rs:1484-1488`）。**
   - `TypedMatch` に `MatchOrigin`（または「`let` の束縛から作った」ことを示す真偽値）のフィールドを足し、`match_value_with_soft` が `match_origin`（`src/control.rs:1142`）から設定します。
   - `TypedMatch {` を作る残りの 11 か所（`src/control.rs:1076`、`src/llvm_simplify.rs:1600, 1758, 1779, 1815`、`src/anonymous_union.rs:2172, 2396, 2462`、`src/llvm_ce_inline.rs:496`、`src/check/checker_expr.rs:8679, 13544`）は、「`let` から作っていない」値を設定します。簡約パスが既存の `match` を作り直す箇所は、元の `match` の値を引き継ぎます。
   - span の集合を `CompoundOwnershipMeta`（`explicit_rvalue_borrows` と同じ持ち方、`src/check.rs:3249`）へ足す方法もありますが、簡約パスが作り直した `match` を span で引けなくなるので、フィールドを推奨します。
3. **所有権検査で、対象の一時スロットを初期化式の終わりに閉じます（`src/ownership_control.rs:1070-1374`）。**
   - `eval_match` の呼び出し（`:1055-1064`）に手順 2 の値を渡します。`let` から作った `match` で `scru_temps` が空でないときは、`alias_source` の直後（`:1087-1091`）、アームのループ（`:1096`）より前に、対象のローカル `subject` に束縛した値を `escaping_value` として `finish_stmt_temps(&scru_temps, Some(&値), span)` を呼びます。値が `$tmp.N` の借用を持てば、パターンのない `let t = <初期化式>` と同じ `BorrowOfTemporary` の `E1013` になります（`src/ownership/checker_body.rs:8465-8485`）。
   - この場合、アームの後の `check_drop_order_of`（`:1358-1362`）と `finish_stmt_temps`（`:1368-1372`）は、閉じた一時スロットについて実行しません。
   - `let (_, k) = (ref (mk n), 2)` は、対象のタプルが借用を持つので、`let t = (ref (mk n), 2)` と同じく `E1013` になります。この結果をテストで固定します。
   - 診断の位置は `span` のままにします。分解 `let` ではパターンの先頭、`let ... else` では `let` のキーワードで、参照をブロックの外へ出す形が今報告する `E1013` と同じ位置です。
   - `match`・`if let`・`while let`・`for` のパターン・ラムダ式の仮引数のパターンなど、ほかの `MatchOrigin` の動作は変えません。
4. **エミッタで、対象の一時スロットを対象の評価の直後に解放します（`src/llvm_control.rs:1413-`）。**
   - `match_expression` は、`self.scopes.push(Vec::new())`（`:1433`）の後で対象を評価します（`:1441-1452`）。`let` から作った `match` では、対象の評価だけを別のスコープで囲み、対象をローカルへ束縛した後、アームへの分岐（`:1453-`）より前にそのスコープを解放します。`bind_with_next` の `self.scopes.push(Vec::new())`・`self.scopes.pop()`・`self.drop_scope(&temp_scope)`（`src/llvm/emitter_expr.rs:1551, 1589, 1643`）と同じ形です。
   - 対象のローカル自身のスロットは、今までどおり `match` のスコープに残します。パターンが取り出さなかった部分をブロックの終わりに解放するためです。
   - 対象の評価で一時スロットが 1 つも登録されなかったときは、今と同じ IR を出力します。
   - `match_expression` の呼び出し元（`src/llvm/emitter_expr.rs:2484, 3318`、`src/llvm_forward.rs:504`、`src/llvm_frame.rs:473`）から、手順 2 の値を渡します。
5. **`-O0` と `-O1`〜`-O3` で解放の時点が同じになることを確認します（`src/llvm_simplify.rs:1464-1610`）。**
   - 簡約パスの規則 G は、`let Maybe.Some x = Maybe.Some <式> else ...` を `let x = <式>` の束縛へ書き換え、一時値を束縛の終わりに解放します。案 A では、これが `-O0` と同じ時点になります。
   - GA70 の修正（規則 G で、一時値を持つペイロードを束縛へ移さない）が先に入っている場合も、`let` から作った `match` は手順 4 の時点で解放されます。再現 2 の `value_only` が、`-O0`〜`-O3` で同じ出力になることをテストで確認します。
   - GA70 の経路 2 の表には、`{ let Maybe.Some r = Maybe.Some (ref (mk n)) else return 0; do! IO.puts "next statement"; peek r }` の行があります。案 A の後、この形は `E1013` になります。GA70 と本チケットのうち後から入る方で、`tests/simplify.rs` のこの行を、パターン変数が借用を持たない形（再現 2 の `value_only`）に置き換えます。
6. **言語仕様の章を直し、`node scripts/gen-docs.mjs` を実行します。**
   - `docs/language/03-types-and-memory.md:265`（OWN-034 の段落。`:264` の `<!-- rule: OWN-034 -->` は残します）の「…文の終端で逆順に破棄（`Drop` 実行およびヒープ解放）されます。」の後に、案 C の文を足します。文案: 「ただし、結果が借用を持たない呼び出しへ、仮引数をすべて一度に渡す形で直接渡した `ref expr`（`f (ref (g x)) (ref (h y))`。関数値の呼び出しは引数が 1 個のとき）は、暗黙に借用された一時値と同じ呼び出しの一時値になり、その呼び出しが戻った直後に、作った順に破棄されます。タプルの要素、借用を返す関数を通した引数、引数 2 個以上で呼ぶ関数値の引数、パイプラインの左辺に書いた `ref expr` は、文の一時スロットを使います。」
   - 同じ段落の「…`E1013` で拒否されます。」の後に、案 A の文を足します。文案: 「パターンで分解する `let`（`let ... else` を含みます）の文は初期化式までで、初期化式の値が一時スロットの借用を持つと `E1013` です。」
   - `docs/language/05-control-and-expressions.md:141`（`docs/language.md:3863` の生成元）に、案 A の例外を足します。文案: 「ただし、`<expr>` の中の `ref expr` 一時スロット（OWN-034）は、`match` と異なり `let` の初期化式の終わりに解放され、その借用を `<rest>` へ持ち越すと `E1013` です。」
   - `docs/language/03-types-and-memory.md:460`（`docs/language.md:2952` の生成元）の「文の一時値は文の終わりで作った順…に破棄される」は、呼び出しへ渡した一時値を作った順に解放する前提で、借用検査の規則を説明しています。この文を、呼び出しの一時値（呼び出しが戻った直後に作った順）と文の一時スロット（文の終わりに逆順）の区別と合う文に直します。
   - `docs/architecture/04-ownership-and-lowering.md:460`（`docs/architecture.md:2022` の生成元）の評価境界の列挙に、パターンを持つ `let` の初期化式を足します。
   - `spec/rules/OWN.md:40` の OWN-034 の文は変えません。
7. **適合性テストを追加します（`tests/conformance/OWN/`）。** 次の 6 つのプログラムを、`OWN-034-` で始まる名前の `.tz` として足し、`node scripts/check-spec.mjs --write` で `spec/rules/OWN.md` の Tests の列を更新します。どのプログラムも、修正前のコンパイラでは `tsuzuri check` を通ります（起票時に確認）。

   ```text
   let v: Vec<i64> = Vec.of_array [1]
   let (r, k) = (ref (Vec.to_array v), 2)
   r[0] + k

   // rule: OWN-034
   // expect: check-error E1013 line=2 kind=borrow_of_temporary
   ```

   ```text
   record Pair { r: ref [i64], k: i64 }
   let v: Vec<i64> = Vec.of_array [1]
   let { r, k } = Pair { r: ref (Vec.to_array v), k: 2 }
   r[0] + k

   // rule: OWN-034
   // expect: check-error E1013 line=3 kind=borrow_of_temporary
   ```

   ```text
   union W {s} = Wrap of ref {s} [i64]
   let v: Vec<i64> = Vec.of_array [1]
   let W.Wrap r = W.Wrap (ref (Vec.to_array v))
   r[0]

   // rule: OWN-034
   // expect: check-error E1013 line=3 kind=borrow_of_temporary
   ```

   ```text
   def first :: i64 -> i64 = \n -> {
       let v: Vec<i64> = Vec.of_array [n];
       let Maybe.Some r = Maybe.Some (ref (Vec.to_array v)) else return 0;
       r[0]
   }
   do! IO.puts $"{first 7}"

   // rule: OWN-034
   // expect: check-error E1013 line=3 kind=borrow_of_temporary
   ```

   ```text
   record Guard { id: i64 }
   instance Drop<Guard> {
       fn drop value = do! IO.puts $"drop {value.id}"
   }
   def id_ref :: ref Guard -> ref Guard = \g -> g
   def read :: ref Guard -> i64 = \g -> g.id
   def run :: i64 -> i64 = \n -> {
       let (x, k) = (read (id_ref (ref (Guard { id: n }))), 2);
       do! IO.puts "next";
       x + k
   }

   do! IO.puts $"{run 1}"

   // rule: OWN-034
   // expect: stdout "drop 1\nnext\n3\n"
   ```

   ```text
   record Guard { id: i64 }
   instance Drop<Guard> {
       fn drop value = do! IO.puts $"drop {value.id}"
   }
   def both :: ref Guard -> ref Guard -> i64 = \a b -> a.id + b.id
   def say :: i64 -> i64 = \n -> { do! IO.puts $"say {n}"; n }

   let total = both (ref (Guard { id: 1 })) (ref (Guard { id: 2 })) + say 3
   do! IO.puts $"{total}"

   // rule: OWN-034
   // expect: stdout "drop 1\ndrop 2\nsay 3\n6\n"
   ```

   - 5 つめは、修正前は `next / drop 1 / 3` を出力します。6 つめは案 C の順序で、修正前も `drop 1 / drop 2 / say 3 / 6` を出力します。`stdout` の期待は native の `-O0` と `-O3` で実行されます（`scripts/conformance/run.mjs:128`）。
   - 3 つめと 4 つめは、修正前の `-O0` ではそれぞれ `1` と `7` を出力し、`-O1` と `-O3` では解放後のヒープを読みます（4 つめの起票時の `-O1` の出力は `516209770512`。値は実行のたびに変わります）。1 つめと 2 つめは、修正前の `-O0`・`-O1`・`-O3` で `3` を出力します。
8. **回帰テストを追加します（`tests/borrow_syntax.rs` の `explicit_ref_rvalue_promotes_to_statement_temporary`、`:434-640`）。**
   - 拒否の一覧（`:455-538`）に、欠陥 1 の表の受理される 6 つの形（タプル、レコード、入れ子のタプル、借用を返す関数を通す形、参照の先を分解する形、`let (_, k) = ...`）、単一ケース union、`let ... else`、反駁できないパターンに `else` を付けた形を足し、`E1013` を期待します。
   - 受理の検査に、場所の借用 `let t = mk n` と `let (r, k) = (ref t, 2)`、明示的な `match (ref (mk n), 2) with | (r, k) -> ...` を足し、受理のままであることを検査します。
   - 実行するテスト（`:542-597` の `test "a48 rvalue ref zero leaks and drop order"`。native と `wasm32` の `-O0`・`-O3` で実行されます）に、`Droppable` の記録を使う次の検査を足します。パターン変数が借用を持たない分解 `let` と `let ... else` で、一時値が次の文より前に解放されること。再現 3a の A・C・E と再現 3b の F・G・H・I・J・K が、「文書の矛盾 2」の表の順序になること。
   - 追加した拒否のテストが、修正前のコンパイラで失敗することを確認します。
9. **`tsuzuri-docs` を同じ内容に直します。**
   - `docs/ownership/borrowing.md:118-120` と `docs/ownership/lifetimes.md:233-234` に、手順 6 の 2 つの文と同じ内容を書きます。`lifetimes.md:233` の「関数呼び出しの暗黙借用引数…でも同様に呼び出し完了直後に破棄されます」は、明示的な `ref expr` の直接の引数も同じ経路になることが分かる文にします。
   - `docs/ownership/drop.md:99` に、タプルの要素・借用を返す関数を通した引数・パイプラインの左辺では文の終わりに逆順で解放されることを足します。
   - `docs/expressions/bindings-and-values.md:83`（「2 アーム `match` との完全等価性」）に、手順 6 の `let ... else` の例外を足します。同じページの分解 `let` の節（`:60-71`）に、初期化式の `ref expr` を次の文へ持ち越せないことを足します。
   - `TSUZURI_BIN=<tsuzuri> TSUZURI_REPO=<tsuzuri-lang> node scripts/check-docs.mjs <直したページ>` で確認します。
10. **既存のコードへの影響を確認します。** `tests/tensor_stats.rs:231, 236` の `let (h_cnt, h_edg) = Tensor.histogram 2 (ref (Tensor.view (ref h_in)))` は、分解 `let` の初期化式に `ref (<rvalue>)` を持ちます。`Tensor.histogram` の結果は所有値（`(Tensor<i64> * Tensor<'a>)`、`std/tensor/06-cumulative-and-statistics.part:575`）で、パターン変数は借用を持たないので、受理のままになる想定です。`tests/tensor_stats.rs` はテストバイナリ `suite_numeric` に入っているので（`tests/suite_numeric.rs:49-50`）、`cargo nextest run --locked --test suite_numeric tensor_stats` で確認します。

## 受け入れ条件

承認で案 A・案 C と別の案に決まった場合は、対応する項目の期待値を、決まった案の動作に置き換えます。

- [ ] 再現 1a の `tsuzuri check Main.tz` が、15・21・27 行目で `E1013`（`kind` は `borrow_of_temporary`）を報告し、34 行目と 40 行目では報告しません。再現 1b は 13 行目で同じ `E1013` を報告します。
- [ ] 再現 1a から `tuple_pattern`・`record_pattern`・`order` の定義と呼び出しを消したプログラムが、`tsuzuri run Main.tz` の `-O0`・`-O1`・`-O2`・`-O3`・オプションなし・`TSUZURI_SIMPLIFY=off` の `-O3` で `new 500 / use 500 / drop 500 / next statement / res 1005 / new 600 / use 600 / drop 600 / next statement / res 1203` を出力します。
- [ ] 再現 2 の `tsuzuri check Main.tz` が、14 行目で `E1013` を 1 件だけ報告します。`let_else` の定義と呼び出しを消したプログラムは、`-O0` と `TSUZURI_SIMPLIFY=off` の `-O3` で `new 310 / next statement / use 310 / drop 310 / res 623 / new 320 / use 320 / drop 320 / next statement / res 643` を出力します（GA70 の修正後は `-O1`〜`-O3` でも同じ出力です）。
- [ ] 欠陥 1 の表の上から 6 行（タプル、レコード、入れ子のタプル、借用を返す関数を通す形、参照の先を分解する形、`let (_, k) = ...`）とエントリファイルの最上位の形が、`tsuzuri check` で `E1013` になります。`let r = ref (mk n)`、`let t = (ref (mk n), 2)`、`let t = id_ref (ref (mk n))` は、今と同じ位置で `E1013` になります。`let _ = ref (mk n)` と場所の借用 `let (r, k) = (ref t, 2)` は受理され、`tsuzuri run Main.tz -O0` の出力が表と一致します。
- [ ] 再現 3a と 3b の `tsuzuri run Main.tz` の出力が、`-O0` と `-O3` で、修正前（「現状」に書いた出力）と一致します。
- [ ] 一時スロットを持たない次のプログラムで、`tsuzuri build Main.tz --emit llvm -O0 -o a.ll` の出力が、修正前のコンパイラの出力と `diff` で一致します（起票時のコンパイラでは `tsuzuri run Main.tz -O0` が `5` を出力します）。

  ```text
  def split :: i64 -> i64 = \n -> {
      let (a, b) = (n, n + 1);
      a + b
  }
  def pick :: Maybe<i64> -> i64 = \m -> {
      let Maybe.Some x = m else return 0;
      x
  }

  def main :: unit -> i32 = \() ->
      do! IO.puts (str (split 1 + pick (Maybe.Some 2)))
      0
  ```
- [ ] `node scripts/conformance.mjs target/debug/tsuzuri --rule OWN-034` が、既存の 2 つと手順 7 の 6 つのテストで通ります。
- [ ] `node scripts/check-spec.mjs --write` の後、`node scripts/check-spec.mjs --require-markers` が通り、`spec/rules/OWN.md` の OWN-034 の Tests の列に手順 7 のテストが並びます。
- [ ] `cargo nextest run --locked --test suite_frontend borrow_syntax` が、手順 8 のテストを含めて通ります（`tests/borrow_syntax.rs` はテストバイナリ `suite_frontend` に入っています。`tests/suite_frontend.rs:6-7`）。`cargo nextest run --locked --test suite_numeric tensor_stats` が通ります。
- [ ] `node scripts/gen-docs.mjs --check` が通り、`rg -n '呼び出しの一時値' docs/language.md` と `rg -n 'パターンで分解する' docs/language.md` の結果に、OWN-034 の段落（`<!-- rule: OWN-034 -->` の次の行）が含まれます。
- [ ] `tsuzuri-docs` で、`node scripts/check-docs.mjs docs/ownership/borrowing.md docs/ownership/lifetimes.md docs/ownership/drop.md docs/expressions/bindings-and-values.md` が通ります。
- [ ] `cargo nextest run --locked --workspace` と `node scripts/check-pr-ready.mjs` が通ります。

## 対象外

- `-O1`〜`-O3` で、簡約パスが `let ... else`・`if let`・`match` の既知コンストラクタのペイロードや呼び出しの引数を `let` 束縛へ移し、一時値を本体より先に解放する欠陥: [GA70](GA70-simplifier-lent-temporary-lifetime-and-release-order.md)。本チケットは、検査が何を受理するかと、`-O0` での解放の時点を扱います。
- 書き込み契約の関数が、呼び出しの一時値への参照を別の引数の先へ格納し、呼び出し元が解放後に読む欠陥: [GA69](GA69-region-contract-stores-borrow-of-temporary.md)。呼び出しの一時値が呼び出しの直後に解放される動作は、本チケットの案 C では変えません。
- 明示的な `match`・`if let`・`while let`、`for` のパターン、ラムダ式の仮引数のパターンの対象にある一時スロットの寿命。アームの終わりまで生かす今の動作（`tests/borrow_syntax.rs:566-568`）を変えません。
- パイプラインの左辺に書いた `ref expr`（`ref e |> f`）と、同じ呼び出し `f (ref e)` の解放の時点をそろえる変更。本チケットは、今の動作を文書に書くところまでを扱います。
- 所有権検査が受理するほかの形: アクティブパターンの認識関数を通したコールバックの複製は [GA74](GA74-serial-callback-analysis-skips-active-pattern-steps.md)、タプル代入の重複した要素は [GA84](GA84-tuple-assignment-duplicate-element-targets.md)。
- 完了チケット A48 の `:38` の括弧書きの訂正。完了チケットは履歴なので書き換えず、本チケットの文書の修正で規則を定めます。

## 追加の調査結果（2026-12-23）

HEAD `53d32133` のコンパイラ（`2026.12.22+stable.1`、macOS arm64）で確かめました。「文書の矛盾 2」に加える内容だけを書きます。

### `ref <rvalue>` のフィールドを読む式も、文の一時スロットを使う

「現状」の表と「進め方」6 の文案には、この形がありません。呼び出しの引数ではないので、一時値は、文の終わりに作った逆の順で解放されます。

```text
record Lock { id: i64 }
instance Drop<Lock> { fn drop lock = do! IO.puts $"drop {lock.id}" }
def lock :: i64 -> Lock = \id -> Lock { id }
def step :: unit -> i64 = \() -> { do! IO.puts "step"; 0 }

def main :: unit -> i32 = \() ->
    let b = (ref (lock 1)).id + (ref (lock 2)).id + step ()
    do! IO.puts $"{b}"
    0
```

既定・`-O0`・`-O3`・`-O0 --backend fast` のどれでも、`step / drop 2 / drop 1 / 3` を出力します。「進め方」6 の文案の「文の一時スロットを使います」の前の列挙に、「フィールドを読む `(ref expr).field`」を足します。

### `tsuzuri explain borrow_of_temporary` の説明も合わない

`src/explain/borrow_of_temporary.md` の「Why」は、呼び出しや演算の結果について「there is nothing to borrow (`E1013`)」と書いています。A48 の後は、`ref <rvalue>` を同じ文の中で使う式は受理され、文の後へ持ち越したときだけ `E1013` になります。「Bad」の例（`let r = ref (1 + 2)`）は、今も `E1013` です。

「Why」を、「`ref` は一時値も借用できるが、一時値は文の終わりまで（呼び出しへ直接渡したときは、呼び出しから戻るまで）に解放されるので、その後へ持ち越す借用は `E1013` になる」という内容に書き換えます。案 A に決まったときは、パターンで分解する `let` も同じであることを足します。

### 受け入れ条件（追加）

- [ ] 上のプログラムの出力が、`-O0` と `-O3` で変わらず、OWN-034 の段落の説明と合っている。
- [ ] `tsuzuri explain borrow_of_temporary` が、「一時値は借用できない」とは説明せず、一時値の借用を持ち越せる範囲を説明する。
