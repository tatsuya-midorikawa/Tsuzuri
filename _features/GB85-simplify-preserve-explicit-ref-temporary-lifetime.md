# GB85: `ref (値)` の一時値が、既定の最適化で、文の終わりを過ぎても解放されず、`Drop` が解放済みのメモリを読むか、デッドロックになる

| 項目 | 内容 |
| --- | --- |
| ID | GB85 |
| 分類 | 不具合（メモリ安全性。型付き AST の簡約が、明示的な `ref (値)` の一時値の寿命を変える） |
| 優先度 | P1（既定の設定で、安全なコードの `Drop` が解放済みのメモリを読むか、デッドロックになり、ループの融合では値も変わる。ただし、起きるのは、解放で処理をする一時値を短いブロックや `let` の中で貸すときと、融合する呼び出しの引数の内側に `ref (値)` があるときに限る） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW13](../_perfs/PW13-wave13-rare-unsafe-forms-deadlocks-false-proofs-and-compiler-crashes-found-by-models.md) |
| 関連 | A48・PR70・PR71・GA70 |
| 親 | [PW13](../_perfs/PW13-wave13-rare-unsafe-forms-deadlocks-false-proofs-and-compiler-crashes-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」の修正は、GA70 の範囲の修正と一緒に、ソースの複製に当てて試した。簡約器のほかの 3 つの修正も当てた状態で、`cargo test` の `llvm::simplify::`・`simplify::`・`fusion_law::` と、`tests/features.mjs` の `simplify` は通った。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様どおりの寿命に戻す修正で、言語の意味も文書の約束も変えない） |
| 影響 | 型付き AST の簡約（PR70）が動く `-O1`〜`-O3`（既定を含む）の `run`・`build`。native と wasm32 の両方。`-O0` と `--backend fast` は正しい |
| 主な影響ファイル | `src/llvm_simplify.rs`（`inline_call`、`try_rule_g_construct`、`rewrite_block`、`fold_rule_f_block_match`、`rewrite_match_after_value`、`push_match_into_tails`、`inspect_rule_h_tails`）, `src/fusion_law.rs`（`try_fuse_consumer_call`、`match_producer_call`、`find_single_consumer_call`）, `tests/fixtures/simplify/Main.tz`, `tests/features.mjs`, `tests/fusion_law.rs`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

`docs/language/03-types-and-memory.md` の「Ownership / Borrowing」は、`ref (値)` の一時値の寿命を次のように決めています。

> 評価結果は包含する最小の文（`let` 初期化式、式文、ブロック末尾式、分岐アームや条件式の評価単位）の終端まで生存する匿名一時スロットへ自動的に束縛され、共有参照 `ref T` として安全に借用できます。同一文内に複数の `ref expr` 一時スロットが存在する場合は左から右へ評価され、文の終端で逆順に破棄（`Drop` 実行およびヒープ解放）されます。

`docs/language/01-overview-and-declarations.md` の「ソースと宣言」は、簡約について「評価順序、トラップの種類と順序、解放の回数と順序、診断、終了コードは変わりません。」と書いています。

LLVM の生成は、この規則を、一時値をいちばん内側のスコープに登録して実現しています（`src/llvm/emitter_expr.rs` の 3412〜3417 行）。`let` の初期化式は 1 つのスコープ（1551〜1643 行）で、`match` は全体で 1 つのスコープです（`src/llvm_control.rs` の 1433 行）。`for` はスコープを作らず、走査元の一時値を、`for` を囲むスコープに登録します（同じファイルの `for_each`、467 行）。
簡約器は、スコープを作っていたブロックや `let` を取り除くときに（A）、ループの融合は、式を `let` の初期化式に移すときに（B）、式の中に `ref (値)` があるかどうかを調べません。行番号は、どれも HEAD `53d32133` のものです。
簡約器が `ref (値)` を `let` の初期化式に移し、使う前に解放する誤りは GA70 が扱います。GA70 の「進め方」の修正を当てたソースの複製でも、下の A と B のプログラムの結果は変わりませんでした。

### A. 文の終わりを過ぎても解放されない

- 再現プログラム（`Main.tz`）:

```text
// 開いている間だけ、文字列を借りる
record Reader { text: ref string }

instance Drop<Reader> {
    fn drop reader = do! IO.puts $"close {reader.text}"
}

def save :: own string -> i64 = \text -> text.length

def report :: i64 -> i64 = \n ->
    let text = $"report number {n}, long enough for the heap"
    let size = (ref (Reader { text: ref text })).text.length
    match size with
    | 0 -> 0
    | _ -> save text

def main :: Array<string> -> i32 = \args ->
    do! IO.puts $"saved {report (1 + args.length)}"
    0
```

- 実際の結果:

| コマンド | 出力の 1 行目 | 2 行目 |
| --- | --- | --- |
| `tsuzuri run Main.tz`（既定）、`tsuzuri build Main.tz` | `close close close close close close close close`（再利用されたメモリの内容） | `saved 41` |
| `-O0`、`--backend fast` | `close report number 1, long enough for the heap` | `saved 41` |

- 期待する結果: `-O0` の結果です。`Reader` の一時値は `let size = …` の終わりで解放され、`save text` はその後で実行されます。借用検査は、この順序を前提にして `save text` の移動を受理しています。
- 原因: 簡約器は、一時値のスコープになっていたブロックや `let` を取り除きます。一時値は外側のスコープに登録され、解放が、外側の文か `match` の終わりまで遅れます。`report` では `match size with` が `match (ref (Reader …)).text.length with` になり、一時値は `save text` が文字列を解放した後まで残ります。
  該当する箇所は、GB84 の 6 つと同じです。

| 箇所 | 取り除くもの |
| --- | --- |
| `rewrite_block` の終わり（1202〜1212 行） | `{ e }` と `{ let t = e; t }` のブロック |
| `inline_call` の終わり（3396〜3408 行） | 展開した関数の本体のブロック |
| `fold_rule_f_block_match`（1224〜1298 行、規則 F） | `match` の直前の `let size = e` |
| `rewrite_match_after_value`（1325〜1375 行、規則 G） | `match { let k = n; e } with …` のブロック |
| `try_rule_g_construct`（1492〜1503 行、1581〜1584 行、規則 G） | 選ばれたアームの評価単位 |
| `push_match_into_tails`（1774〜1796 行、規則 H） | `match (if c then e else …) with …` のブランチの評価単位 |

- 同じ原因のほかの形: 次のプログラムは、`-O0` では、どの行の後も `drop 1`、`work 2` の順（正しい）に表示します。既定では、6 つとも `work 2`、`drop 1` の順です。

```text
record Guard { id: i64 }
instance Drop<Guard> {
    fn drop guard = do! IO.puts $"drop {guard.id}"
}
@inline(never)
def look :: Maybe<ref Guard> -> Maybe<i64> = \guard ->
    match guard with
    | Maybe.Some guard -> Maybe.Some guard.id
    | Maybe.None -> Maybe.None
def work :: i64 -> i64 = \n -> { do! IO.puts $"work {n}"; n }

def main :: Array<string> -> i32 = \args ->
    let n = 1 + args.length
    do! IO.puts "block"
    let _ = { (ref (Guard { id: n })).id + 1 } + work 2
    do! IO.puts "lambda"
    let read = \k -> (ref (Guard { id: k })).id
    let _ = read n + work 2
    do! IO.puts "known"
    let _ = (match Maybe.Some n with
        | Maybe.Some _ -> (ref (Guard { id: n })).id + 1
        | Maybe.None -> 0) + work 2
    do! IO.puts "branch"
    let _ = match (if n > 0 then look (Maybe.Some (ref (Guard { id: n }))) else Maybe.None) with
        | Maybe.Some _ -> work 2
        | Maybe.None -> 0
    do! IO.puts "subject"
    let _ = match { let k = n; look (Maybe.Some (ref (Guard { id: k }))) } with
        | Maybe.Some _ -> work 2
        | Maybe.None -> 0
    do! IO.puts "loop"
    let _ = ({ for i in [(ref (Guard { id: n })).id] do ignore i }, work 2)
    0
```

  解放で資源を返す型では、デッドロックになります。次のプログラムは、`-O0` では `done 2` を表示します。既定では `all tzroutines are asleep - deadlock! (1 waiting: Semaphore.acquire)` で終わります（`tsuzuri run` の終了コードは 1）。

```text
record Permit { sem: ref Semaphore, id: i64 }
instance Drop<Permit> {
    fn drop permit = Semaphore.release permit.sem 1
}
def acquire :: ref Semaphore -> i64 -> Permit = \sem id ->
    Semaphore.acquire sem 1
    Permit { sem, id }
@inline(never)
def use_permit :: Maybe<ref Permit> -> i64 = \permit ->
    match permit with
    | Maybe.Some permit -> permit.id
    | Maybe.None -> 0
def both :: ref Semaphore -> i64 = \sem ->
    let first = use_permit (Maybe.Some (ref (acquire sem 1)))
    match first with
    | 1 -> use_permit (Maybe.Some (ref (acquire sem 2)))
    | id -> id
def main :: unit -> i32 = \() ->
    let sem = Semaphore.create 1
    do! IO.puts $"done {both (ref sem)}"
    0
```

### B. ループの融合で、使う前に解放される

- 再現プログラム: `fused 5` は 1020 です。

```text
record Row { id: i64, items: [i64] }
def load :: i64 -> Row = \n -> Row { id: n, items: Array.init 40 (\i -> n + i) }
def items_of :: ref Row -> ref [i64] = \row -> ref row.items

export def fused :: i64 -> i64 = \n ->
    Array.map (\x -> x + 1) (items_of (ref (load n))) |> Array.fold (\sum x -> sum + x) 0
```

- 実際の結果: `-O0` と `--backend fast` は 1020 を返します。`tsuzuri build` の既定は、実行のたびに違う値を返し、既定の IR を AddressSanitizer で実行すると heap-use-after-free になります。wasm32 の `-O3` は 1015 を返します。`tsuzuri run` は標準ライブラリの関数を展開しないので、正しい値を返します。
- 期待する結果: 1020 です。`load n` の一時値は、文の終わりまで生存します。
- 原因: `src/fusion_law.rs` の `push_param_binding`（132〜191 行）は、融合する関数の引数を `let` の初期化式に移します。引数の全体が `ref (値)` なら値に専用の `let`（`$fuse_own`）を作りますが、`items_of (ref (load n))` のように引数の一部にある `ref (値)` を調べません。その一時値は `let` の終わりで解放され、融合したループは解放済みの配列を読みます。この関数を使う 3 つの融合のどれでも同じです。

### 見つけ方

簡約器の規則と、一時値の寿命の規則を Lean 4 で書き、小さいプログラムを列挙して、簡約の前後で読む値か解放の順が変わるものを探しました。その後、`ref (値)` を含む式の書き方と使う位置を組み合わせてコンパイラで実行しました。`ref (値)` の置き場所を変えた 91 通りのうち、受理された 64 個の中の 18 個で、既定の結果が正しい値と違いました。
反例の核だけを取り出したモデルと、直した規則がモデルのすべての式で正しいことの証明は、[GB85-appendix-model.md](GB85-appendix-model.md) にあります。

## 進め方

1. 式を評価した後に、まわりの評価単位へ一時値が残るかどうかを答える関数を使います。GA70 の「進め方」1 が `src/llvm_simplify.rs` に足す関数と同じ目的なので、1 つにまとめます。条件は次のとおりで、GA70 の追加の調査結果が勧める狭い条件です。`src/fusion_law.rs` からも呼べるようにします。GA70 より先にマージするときは、このチケットで足します。

```text
/// `expr` を評価すると、明示的な `ref (値)` の一時値が、まわりの評価単位に残るか。
pub(super) fn lends_temporary(expr: &TypedExpr, types: &TypeContext<'_>) -> bool {
    match &expr.kind {
        // `Static` は一時値を作らない。数えると、定数を貸す呼び出しが展開されなくなる。
        TypedExprKind::Borrow(value, false)
            if !matches!(value.kind, TypedExprKind::Static(_))
                && !value.is_place()
                && value.ty.needs_drop(types) => true,
        // 次の式は、それぞれの部分が 1 つの評価単位になる。
        TypedExprKind::Block { .. } | TypedExprKind::Closure(..) | TypedExprKind::If { .. }
        | TypedExprKind::Match(_) | TypedExprKind::Try(_) => false,
        // 走査元の一時値は、`for` を囲む評価単位に残る。
        TypedExprKind::ForEach(each) => lends_temporary(&each.source, types),
        TypedExprKind::Binary(BinaryOp::And | BinaryOp::Or, ..) => false,
        _ => expr.children().into_iter().any(|child| lends_temporary(child, types)),
    }
}
```

2. A: GB84 の「値の位置へ式を置くための補助関数」の条件に、`lends_temporary(expr)` を「または」で足します。どちらかが真なら、束縛のないブロックを残すか、書き換えをやめます。同じチケットの「ガードのない `match`」の例外は、`lends_temporary` が真の式には使いません（A の `report` の `match size with` にはガードがなく、例外を使うと誤りが残ります）。その補助関数がまだないときは、同じ 6 つの箇所に、このチケットの条件だけで作ります。
   加えて、`inspect_rule_h_tails`（3798 行〜）は、`lends_temporary` が真の末尾式で `false` を返します（`Construct` の分岐より前に置く）。`if c then look (Maybe.Some (ref (…))) else …` の末尾の一時値は、ブランチの終わりで解放されるものです。規則 H が末尾を `match` の中へ移すと、選ばれたアームの後まで残ります。

3. B: `src/fusion_law.rs` の `try_fuse_consumer_call`（722 行〜）、`match_producer_call`（1008 行）、`find_single_consumer_call`（1541 行）は、引数の一部に `ref (値)` があれば融合しません。引数の全体が `ref (値)` のときは、外側の `ref` を外した値を調べます。この形は、`push_param_binding` が今のとおり `$fuse_own` を作って融合します。

4. 回帰テストを足します。
   - `tests/fixtures/simplify/Main.tz` と `tests/features.mjs` の `simplify`: A の `Guard` の 6 つの形。`tests/fixtures/slot_forwarding/Main.tz` の `Token`（解放されるときに、自分の数字を `Arc<Atomic<i64>>` のログの末尾に書く）を使い、`work` もログに書いて、解放の順を整数で確かめる。native と wasm32 の `-O0`・`-O3` で実行される。
   - 同じ `simplify`: B の `fused`。
   - `tests/fusion_law.rs`: 引数の全体が `ref (make ())` の融合が残り、`items_of (ref (load n))` は融合されないこと。

5. `docs/architecture/04-ownership-and-lowering.md` の簡約の「規則 A〜F」と「規則 G・H」に、「明示的な `ref (値)` の一時値を残す式の評価単位は取り除かない」と書き足し、`node scripts/gen-docs.mjs` を実行します。言語仕様は、直した後の動作のとおりなので変えません。

6. 性能への影響は、手順 1〜3 と GA70 の範囲の修正を、ソースの複製に一緒に当てて確かめました。`examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` のうち、`-O3 --emit llvm` だけを付けてビルドできる 273 個で、この修正により LLVM IR が変わるのは `tests/fixtures/const_statics` の 1 個です。Clang の `-O3` が作る arm64 のアセンブリは 1 行も変わりません。
   `ref (squares n) |> Array.fold …` は `let` に束縛してから渡す形と同じ 81 命令で、間接呼び出しもクロージャの確保もありません。上の 64 個は、すべて正しい結果になりました。

## 受け入れ条件

- [ ] A の `Main.tz` は、既定で `close report number 1, long enough for the heap` と `saved 41` を表示する。
- [ ] A の `Guard` のプログラムは、既定の 6 つの形すべてで `drop 1`、`work 2` の順に表示する。
- [ ] A の `Semaphore` のプログラムは、既定で `done 2` を表示して終了コード 0 で終わる。
- [ ] B の `fused 5` は、native と wasm32 の `-O0`・`-O3` で 1020 を返す（`node tests/features.mjs target/debug/tsuzuri simplify`）。`TSUZURI_ASAN=1` を付けて実行しても、何も報告されない。
- [ ] 一時値を貸さない式の書き換えが残る。修正の前からある `tests/fixtures/simplify/Main.tz` の `-O3 --emit llvm` の出力は 1 バイトも変わらず、`cargo test --locked --lib llvm::simplify::`、`cargo nextest run --locked --test suite_codegen simplify::`、`cargo nextest run --locked --test suite_stdlib fusion_law::` が通る。

## 対象外

- `{ x }` や不変の `let` に写した値が、元の変数そのものに戻ること（GB84）。同じ 6 つの箇所に別の条件を足すので、1 つずつマージする。
- 簡約器が、`ref (値)` を含む引数やペイロードを `let` の初期化式に移し、使う前に解放することと、1 つの呼び出しに貸した 2 つの一時値の解放の順（GA70）。
- 変数の借用で渡した関数を返す形（`first (ref scale) 0`）で、結果がコピーを指すこと（GB87）。
- 融合が作る `$fuse_own` の解放の時点（GB86）。
- 名前付きの関数の直接の呼び出しで、暗黙に貸した一時値を、文の終わりではなく呼び出しの直後に解放すること。`docs/language/05-control-and-expressions.md` に書かれた動作である。
