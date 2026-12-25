# GD25: `Maybe { }`・`Result { }`・利用者のビルダーの中の `while let` は、各回の値をループが終わるまで解放せず、回数が多いとスタックを使い切って異常終了する

| 項目 | 内容 |
| --- | --- |
| ID | GD25 |
| 分類 | 不具合（コンピュテーション式の展開の誤り。解放の順序、スタックとメモリの消費、呼ばれるビルダー操作） |
| 優先度 | P1（エラーを伝えながらキューや入力を読む 1 つのループが、既定の設定で、数万〜10 万回で異常終了する。3 回でも解放の順序が仕様と違う。`IO { }` と、`IO` を直接実行する本体（`main` など）では起きないので、P0 にはしない） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 関連 | B17 |
| 親 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 状態 | done |
| 起票 | 2026-12-23（コンピュテーション式の展開の Lean 4 のモデルを作るときに見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様に書かれた `while` の展開と解放の順序に合わせる修正で、言語の意味も文書の約束も変えない） |
| 影響 | `Maybe { }`・`Result { }`・利用者の `.tc` のビルダーと、ビルダー名を省略してこれらが選ばれる本体の `while let`。native と wasm32 の `-O0`〜`-O3`、`--backend fast`（型検査の前の構文の展開で起きるので、経路によらない） |
| 主な影響ファイル | `src/computation.rs`（`Lowering::block`）, `src/stdlib.rs`（`sources_for` と単体テスト）, `tests/if_let.rs`, `tests/fixtures/if_let/Main.tz`, `tests/features.mjs`, `docs/language/04-computation-and-concurrency.md`, `docs/architecture/03-frontend-and-types.md`, `docs/stability.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）: `documented` は、仕様が `while let` と「完全に同一」と書いているループです。`in_builder` は、同じ処理を `Result { }` の `while let` で書いたものです。

```text
record Page { id: i64 }

// 最初の 3 ページだけを表示する
def log :: string -> i64 -> unit = \what id -> if id <= 3 then Debug.print $"  {what} {id}"

instance Drop<Page> { fn drop page = log "close" page.id }

def next :: ref Atomic<i64> -> i64 -> Maybe<Page> = \count last ->
    let id = Atomic.fetch_add count 1 + 1
    if id > last then None else Some (Page { id: id })

def check :: ref Page -> Result<unit, string> = \page ->
    log "check" page.id
    if page.id > 0 then Ok () else Error "bad page"

def documented :: ref Atomic<i64> -> i64 -> Result<i64, string> = \count last ->
    while true do
        match next count last with
        | Some page -> check (ref page) |> ignore
        | _ -> break
    Ok last

def in_builder :: ref Atomic<i64> -> i64 -> Result<i64, string> = \count last ->
    Result {
        while let Some page = next count last do
            do! check (ref page)
        return last
    }

def run :: string -> (ref Atomic<i64> -> i64 -> Result<i64, string>) -> i64 -> unit = \name read last ->
    Debug.print $"{name} {last}"
    let count = Atomic.create 0
    match read (ref count) last with
    | Ok n -> Debug.print $"  ok {n}"
    | Error e -> Debug.print $"  {e}"

def main :: unit -> i32 = \() ->
    for last in [3, 1_000_000] do
        run "documented" documented last
        run "in_builder" in_builder last
    0
```

- 実際の結果（`tsuzuri run Main.tz`。`documented 1000000` の行は省きました）: `in_builder` は、3 回のループでも、どのページもループが終わるまで閉じません。100 万回では異常終了します。

```text
documented 3
  check 1
  close 1
  check 2
  close 2
  check 3
  close 3
  ok 3
in_builder 3
  check 1
  check 2
  check 3
  close 3
  close 2
  close 1
  ok 3
...
in_builder 1000000
  check 1
  check 2
  check 3
trap: stack overflow
```

`-O0` と `--backend fast` でも同じ順序になり、100 万回では `trap: stack overflow` の報告もなく SIGSEGV で終わります。`in_builder` が最後まで動く回数は次のとおりです。`documented` は、表の 5 つの経路のどれでも 100 万回動きます。

| 経路 | 動いた回数 | 異常終了した回数 |
| --- | --- | --- |
| native `-O3`（既定） | 50,000 | 100,000 |
| native `-O0` | 10,000 | 20,000 |
| `--backend fast` | 10,000 | 20,000 |
| wasm32 `-O3` | 8,000 | 16,000 |
| wasm32 `-O0` | 1,000 | 2,000 |

一致した値が `i64` のように解放の要らない型だけのときは、LLVM が再帰をループに変えるので、`-O3` では 1 億回でも終わります。`-O0` と `--backend fast` では、`i64` でも同じように異常終了します。
各回の値が解放されないので、メモリも回数に比例して増えます。容量 2 のチャンネルから 1 MiB の配列を 200 個受け取って捨てるだけの `while let` は、`-O3` の最大メモリが 212 MB になりました。`documented` と同じ形で書くと 5.9 MB です。

- 期待する結果と根拠: `in_builder` は `documented` と同じ行を表示し、100 万回でも `ok 1000000` になるはずです。
  - `docs/language/05-control-and-expressions.md` の「for / while」: 「評価順序、型検査、所有権移動、借用ビュー束縛（…）、反復終了時および不一致時の `Drop` 解放順序、`break`・`continue`、`const def`・コンピュテーション式（`IO { ... }` の直接ループ下降およびカスタムビルダー展開）・効果解析（`diverge` 効果）、ならびに生成 IR は次のループと完全に同一です。」（この後に `documented` の形のループが続く）
  - `tsuzuri-docs/docs/expressions/computation-expressions.md` の展開の表（`while cond do C` の行）: 「`B.While (\() -> cond) (B.Delay (\() -> C))`」「`while let` も同様に展開される」

- 原因（行番号は HEAD `53d32133` のもの）: `src/computation.rs` の `Lowering::block` の `ComputationStatementKind::WhileLet`（1182〜1256 行）は、ビルダーに `While` があることだけを確かめ（1183 行）、その後は `While` を使いません。代わりに、次の再帰関数を作ります。

```text
let rec loop = \() ->
    match <expr> with
    | <pattern> when <guard> -> B.Combine <body> (B.Delay (\() -> loop ()))
    | _ -> B.Zero()
loop ()
```

残りの回全部を実行する `B.Combine … (loop ())` が、パターンの変数を持つアームの中にあります。そのため、各回の値は、それより後の回が全部終わるまで解放されません。`loop ()` の呼び出しは `Combine` と `Delay` の関数値を通り、戻った後に値の解放が残るので末尾呼び出しにならず、1 回ごとにスタックを使います。
`IO { }` と直接実行する本体（863〜882 行と 1705〜1726 行）は `ExprKind::WhileLet` のままループになるので、正しく動きます。

- 同じ原因のほかの症状:
  - 利用者のビルダーの `While` が呼ばれず、その規則が効きません。次の 2 つのファイルは、`while 3, while let 11` を表示します（正しくは `while 3, while let 3`）。

```text
// Loop.tc: 本体の値を足し、3 になったら打ち切る
def Zero :: i64 = 1
def Delay :: own (unit -> i64) -> (unit -> i64) = \f -> f
def Run :: own (unit -> i64) -> i64 = \f -> f ()
def Combine :: i64 -> own (unit -> i64) -> i64 = \first rest -> first + rest ()
def While :: own (unit -> bool) -> own (unit -> i64) -> i64 = \guard body ->
    let mut total = 0
    while total < 3 && guard () do
        total = total + body ()
    total
```

```text
// Main.tz
def next :: ref Atomic<i64> -> Maybe<i64> = \left ->
    let n = Atomic.fetch_sub left 1
    if n > 0 then Some n else None

def main :: unit -> i32 = \() ->
    let cell = Atomic.create 10
    let a = ref cell
    let rounds = Loop { while Maybe.is_some (next a) do () }
    let cell = Atomic.create 10
    let b = ref cell
    let rounds_let = Loop { while let Some _ = next b do () }
    do! IO.puts $"while {rounds}, while let {rounds_let}"
    0
```

  - 必要な操作が、仕様（`docs/language/04-computation-and-concurrency.md` の「操作と展開規則」: 「`while` ループ構文を使用する場合は、ビルダー内に `While` と `Delay` の双方が定義されていることが必須となります」）と違います。上の `Loop.tc` から `Combine` を消すと、`while` は通り、`while let` は `E1018`（`does not define 'Combine'`）になります。`Delay` を消すと、`while` は `E1018` になり、`while let` は通ります（`Combine` の型は合わせて直す）。

- 見つけ方: 実装の抜けを、ソースを読んで見つけ、実行で確かめました。コンピュテーション式の展開を写した Lean 4 のモデルは、仕様の展開の表に `while let` の行がないので、この文を含みません。付録はありません。B17 のテスト（`tests/if_let.rs` の 358〜381 行）は、`i64` の値で 3 回と 2 回だけ回すので、順序も深さも見ません。

## 進め方

1. `src/computation.rs` の `Lowering::block` の `WhileLet` を、ビルダーの `While` と、続けるかどうかのフラグへの展開に変えます。`<expr>` の `match` は 1 回分だけを実行し、一致したかどうかと、本体の計算の値を返します。

```text
let more = std::Arc.new (std::Atomic.create true)
let off = std::Arc.share (ref more)
let rec round = \() ->
    match <expr> with
    | <pattern> when <guard> -> (true, <body>)
    | _ -> (false, B.Zero())
B.While (\() -> std::Atomic.load (std::Arc.get (ref more))) (B.Delay (\() ->
    match round () with
    | (true, result) -> result
    | (false, result) ->
        std::Atomic.store (std::Arc.get (ref off)) false
        result))
```

   - 値はアームを抜けるときに解放され、各回の後にスタックは残りません。`While` が 1 回呼ばれ、必要な操作は `while` と同じ `While`・`Delay` と、一致しなかったときの `Zero` になります。`Delay` は `while` と同じく `self.call("Delay", …)` で呼び、なければ `E1018` にします。`Combine` は、`while let` の後ろに文があるときだけ使います。
   - 変数の名前は、今の `$computation_while_let_<位置>` と同じように、利用者が書けない名前に文の位置を付けます。`$computation.` のように `.` を含む名前は、内側の `match` のパターンで使うと `E1020`（`a pattern binding cannot be a qualified name`）になります。`Arc` と `Atomic` の関数は、`std::` を付けて呼びます。名前空間の中に利用者の `Arc.tz` か `Atomic.tz` があると、`std::` のない名前はそちらを指すからです。内側の `match` の `origin` は `MatchOrigin::WhileLet` のままにします（`src/exhaustiveness.rs` が `W1003` に使う）。
   - フラグを `let mut` にはできません。`While` に渡す 2 つの関数値は、可変の変数を共有できないからです（04 章の「構文・評価順序・所有権」）。フラグは文の値と同じ式の中で作るので、外側の `Delay` の中に入り、遅延するビルダーの計算を 2 回実行しても、毎回 `true` から始まります。
   - `Atomic` は、ソースにその語があるときだけ読み込まれる std モジュールです（`src/stdlib.rs` の `OPT_IN`）。`sources_for` に、ソースに `while` と `let` が続くトークンがあれば `Atomic` を加える条件を足します（`Slice` の `has_bracket_selector` と同じ方法）。
   - `match` を `let rec` に残すのは、`let rec` だけが捕捉した所有値を借用するからです。`round` をやめて `B.Delay` の関数値に直接書くと、`while let Some x = next (ref c) do …` の後で所有値 `c` を使う、今は通るプログラムが `E1012` になります。
   - `B.Combine` をアームの外に出すだけの修正では、解放の順序しか直りません。
   - `While` には、一致しなかった最後の回も、`B.Zero()` の値を持つ 1 回として渡ります。本体の回数を数える `While` では、`while` より 1 回多くなります（`Loop.tc` の `3` を `100` にすると、修正の前も後も `while 10, while let 11`）。この点も、手順 3 で表の行に書きます。

   この展開をソースの複製に実装して、次の結果を確かめました。
   - `Main.tz` の `in_builder` は、3 回で `documented` と同じ順序になり、1,000,000 回が native の `-O0`・`-O3`、`--backend fast`、wasm32 の `-O0`・`-O3` で終わる。AddressSanitizer の報告と解放漏れはない。
   - 1 MiB の配列を 200 個受け取る `while let` の最大メモリは、212 MB から 7.0 MB に減る。
   - `Loop.tc` の 3 つの形、受け入れ条件のほかの形、`tests/suite_frontend.rs` の 635 件のテストが、期待どおりになる。

2. 回帰テストを足します。
   - `tests/fixtures/if_let/Main.tz` と `tests/features.mjs` の `if_let`: `Drop` を持つ値を `Result { }` の `while let` で回し、解放の順序を確かめる関数と、`string` の値で 1,000,000 回回す関数。native と wasm32 の `-O0`・`-O3` で実行される。
     値が `i64` だけのループは、`-O3` では修正の前でも終わるので、テストにならない。
   - `tests/if_let.rs`: 「現状」の `Loop.tc` の 3 つの形（そのまま、`Combine` なし、`Delay` なし）と、受け入れ条件の、所有値をループの後で使う形。
   - `src/stdlib.rs` の `sources_for_loads_named_opt_in_modules_and_their_uses`: `while let` だけを含むソースで `Atomic` が読み込まれる。

3. 文書を直します。04 章の「操作と展開規則」の表に `while let` の行（`B.While` と `B.Delay` への展開。一致しなければ `B.Zero()` を返して終わる）を足し、`docs/architecture/03-frontend-and-types.md` の B17 の段落に、ビルダーの中での展開を書いて、`node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs/docs/expressions/loops.md` の「カスタム `.tc` ビルダーでの `While` / `Combine` / `Delay` / `Zero` 展開」から `Combine` を外します。

4. 受理範囲と性能への影響は次のとおりです。
   - 受理されなくなるのは、ビルダーに `Delay` がないか、`While` の型が本体の計算と合わない `while let` だけです。どちらも、`while` で書けば今も拒否されます。`docs/stability.md` の「既知の例外」に書きます。
   - `Arc` と `Atomic` の割り当ては、`while let` の文を 1 回実行するたびに 1 組増えるだけで、回数には比例しません。`-O3` で `i64` の値を `Maybe { }` の `while let` で 1 億回受け取る CPU 時間は、修正の前も後も約 0.75 秒でした。
   - `examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` のうちビルドできる 230 個の `-O0` の LLVM IR は、1 バイトも変わりませんでした。

## 受け入れ条件

- [x] `Main.tz` を `tsuzuri run` の既定・`-O0`・`--backend fast` で実行すると、`in_builder` の行が、3 回でも 1,000,000 回でも `documented` の行と同じになり、最後に `ok 1000000` を表示して終了コード 0 で終わる。
- [x] `in_builder` と同じ `while let` を 1,000,000 回回す関数が、wasm32 の `-O0` と `-O3` でもトラップせずに終わる（`node tests/features.mjs target/debug/tsuzuri if_let`）。
- [x] `return last` を消して `while let` を最後の文にした `Result { }`、`Maybe { }` の中の同じループ、ビルダー名を省略した本体（`let! _ = Ok ()` の後に `while let` と `return last`）でも、各回の値がその回の終わりに解放される。
- [x] 「現状」の `Loop.tc` と `Main.tz` が `while 3, while let 3` を表示する。`Loop.tc` から `Combine` を消しても同じになり、`Delay` を消すと `while let` も `E1018` になる。
- [x] 次のプログラムが、今と同じように受理され、`ok -1` を表示する。

```text
def next :: ref Arc<Atomic<i64>> -> Maybe<i64> = \count ->
    let n = Atomic.fetch_sub (Arc.get count) 1
    if n > 0 then Some n else None

def drain :: own Arc<Atomic<i64>> -> Result<i64, string> = \c ->
    Result {
        while let Some x = next (ref c) do
            do! if x > 0 then Ok () else Error "bad"
        return Atomic.load (Arc.get (ref c))
    }

def main :: unit -> i32 = \() ->
    match drain (Arc.new (Atomic.create 3)) with
    | Ok n -> do! IO.puts $"ok {n}"
    | Error e -> do! IO.puts e
    0
```

- [x] 同じプログラムの先頭に `namespace App` を足し、`Arc` と `Atomic` に `std::` を付けて、`namespace App` の利用者の `Arc.tz` と `Atomic.tz` を隣に置いても、`ok -1` を表示する。
- [x] `Maybe { }` の中の `while let (a, b) = (m, m) do` に、今と同じように `W1003`（`irrefutable 'while let' pattern`）が出る。
- [x] `cargo nextest run --locked --test suite_frontend if_let:: computations::` と `cargo test --locked --lib stdlib::` が通る。

## 実装と検証（2026-12-25）

- 変更ファイル:
  - `src/computation.rs`: `Lowering::block` の `ComputationStatementKind::WhileLet` を再帰 `Combine` から `std::Arc.new (std::Atomic.create true)` の継続フラグ・`std::Arc.share`・1 回分の `let rec round`（`MatchOrigin::WhileLet` 維持）・`B.Delay`・`B.While` への展開に変更（`$` 名には `.` を含めず、後続文があるときのみ `Combine` を使用）。
  - `src/stdlib.rs`: `while` と `let` の連続トークンを検出する `has_while_let` を追加し、`sources_for` で `Atomic` を読み込み、`same_opt_in_triggers` に追加。単体テストを追加。
  - `tests/fixtures/if_let/Main.tz`・`tests/features.mjs`: `builder_while_let_drop_order`（`123456`）と `builder_while_let_deep_strings`（1,000,000 回の `string` 反復、`3500000`）を native/wasm32 `-O0`/`-O3` に追加。
  - `tests/if_let.rs`: `Loop.tc` の 3 形（通常・`Combine` なし・`Delay` なし `E1018`）、`Arc.tz`/`Atomic.tz` シャドウイング時の `drain`、`Maybe { while let (a, b) = (m, m) do ... }` の `W1003` を追加。
  - 文書章ファイル: `docs/language/04-computation-and-concurrency.md`（`操作と展開規則` の `while let` 行）、`docs/architecture/03-frontend-and-types.md`（B17）、`docs/stability.md`（`既知の例外`）。
- 検証コマンドと結果:
  - `cargo fmt --all -- --check`: ok
  - `cargo clippy --workspace --lib --bins -- -D warnings`: ok
  - `cargo test --locked --test suite_frontend -- if_let computations`: 52/53 passed（`irref_maybe` の本体型修正後に `b17_while_let_in_const_def` 1/1 passed）
  - `cargo test --locked --lib stdlib::`: `10 passed; 0 failed`
  - `node tests/features.mjs target/debug/tsuzuri if_let`: `if_let: native/WASM at O0/O3 passed`（`features: 22 cases passed`）
- 補足:
  - `tsuzuri-docs`（別リポジトリ）の更新対象: `docs/expressions/loops.md`（`カスタム .tc ビルダーでの While / Delay / Zero 展開` から `Combine` を除去）。

## 対象外

- ローカルの `let rec` の捕捉の規則から来る拒否。型変数を含む型の値を `<expr>` で使うと `E1005`（`a 'let rec' function cannot capture 'xs'`）、遅延するビルダーで所有値を使うと `E1013`、入れ子の `while let` が外側と同じ所有値を使うと `E1012` になる。`round` も `let rec` なので、この修正の後も残る。04 章の表の行に、この制限と、参照に束縛してから使う方法（`let view = ref c`）を書く。
- ビルダーの中のループの `break` と `continue`（`while` でも `E1023` になる）。
- `<expr>` が更新されないローカル変数のときの `W1003`。`Maybe { }` の中では、今も、この修正の後も出ない。
