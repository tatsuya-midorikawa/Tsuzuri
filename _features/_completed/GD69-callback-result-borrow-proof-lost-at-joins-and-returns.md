# GD69: `Mutex.with_lock` や `Anchor.read` のコールバックを、分岐で代入した変数・途中の `return`・パイプで渡すと、ロック中の値の借用を返しても受理され、解放済みのメモリを読む

| 項目 | 内容 |
| --- | --- |
| ID | GD69 |
| 分類 | 不具合（メモリ安全性。借用検査の「コールバックの結果は借用を持たない」の証明の誤り） |
| 優先度 | P1（安全なコードだけで、既定の設定で解放済みのメモリを読み、間違った値を返す。コールバックが借用を含む値（参照か、参照を捕捉した関数）を返すときだけ起きる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 関連 | A28・A31・A52・B11・F10・TZ06 |
| 親 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜4 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様が `E1013` と決めている形を拒否する修正で、言語の意味も文書の約束も変えない） |
| 影響 | `Mutex.with_lock`・`RwMutex.with_read`・`RwMutex.with_write`・`Cond.wait_with`・`Anchor.read`・`Routine.scope`・`Parallel.map_ref`・`Parallel.init_with`・`Parallel.init_with_worker` のコールバック。借用検査は最適化の前に実行されるので、native と wasm32 のどの最適化レベルでも、`--backend fast` でも受理される |
| 主な影響ファイル | `src/ownership/checker_body.rs`（`callback_returns_closed`・`access_except`・`eval_value`・`merge`）, `src/ownership_control.rs`（`LocalSummary`・`loop_summary`）, `tests/concurrency.rs`, `tests/anchor.rs`, `tests/sync_types.rs`, `tests/parallel_scheduler.rs`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）: 4 つの関数は、下の A〜D に対応します。どれも、ロック中の配列の先頭への参照を捕捉した関数 `read` を受け取り、配列を置き換えた後で呼びます。

```text
// 結果の関数は、ロック中の配列の先頭を借用する
def first :: ref mut [i64] -> (unit -> i64) = \v ->
    let x = ref (deref v)[0]
    \() -> deref x

// 結果の関数は、何も借用しない
def zero :: ref mut [i64] -> (unit -> i64) = \_v ->
    \() -> 0

// `return` で抜けるときの結果だけが、`first` と同じ借用を持つ
def early :: ref mut [i64] -> (unit -> i64) = \v ->
    let x = ref (deref v)[0]
    if deref x > 0 then return (\() -> deref x)
    \() -> 0

// 引数を使わず、いつも `first` を返す
def other :: own (ref mut [i64] -> (unit -> i64)) -> (ref mut [i64] -> (unit -> i64)) = \_f -> first

// A: 片方の枝だけで代入する
export def joined :: i64 -> i64 = \n ->
    let m = Mutex.create [n, n]
    let mut f = zero
    if n > 0 then f = first
    let read = Mutex.with_lock (ref m) f
    Mutex.with_lock (ref m) (\v -> deref v = [7])
    read ()

// B: 参照を通して代入する
export def stored :: i64 -> i64 = \n ->
    let m = Mutex.create [n, n]
    let mut f = zero
    let r = ref mut f
    deref r = first
    let read = Mutex.with_lock (ref m) f
    Mutex.with_lock (ref m) (\v -> deref v = [7])
    read ()

// C: コールバックが `return` で抜ける
export def returned :: i64 -> i64 = \n ->
    let m = Mutex.create [n, n]
    let read = Mutex.with_lock (ref m) early
    Mutex.with_lock (ref m) (\v -> deref v = [7])
    read ()

// D: コールバックをパイプで作る
export def piped :: i64 -> i64 = \n ->
    let m = Mutex.create [n, n]
    let read = Mutex.with_lock (ref m) (zero |> other)
    Mutex.with_lock (ref m) (\v -> deref v = [7])
    read ()

def main :: Array<string> -> i32 = \args ->
    let n = 42 + args.length
    do! IO.puts $"{joined n} {stored n} {returned n} {piped n}"
    0
```

- 実際の結果: `tsuzuri check` は何も報告せず、終了コード 0 で終わります。`tsuzuri run` は、既定・`-O0`・`-O3`・`-O0 --backend fast` のどれでも、実行ごとに変わる値を出力して終了コード 0 で終わります。

```text
$ tsuzuri run Main.tz
508170338368 508170338368 508170338368 508170338368
```

関数を 1 つずつ `42` で呼ぶと、`--backend fast` は 2、wasm32 の `-O0` と `-O3` は 0 を返します。AddressSanitizer は、4 つの関数のすべてで、`-O0` でも `-O3` でも `heap-use-after-free` を報告します。Linux と Windows では確かめていません。

- 期待する結果と根拠: 4 つの `let read = Mutex.with_lock …` が、`E1013`（`Mutex.with_lock results must be proven free of borrowed environments`）になるはずです。`Mutex.with_lock (ref m) first` と直接渡した形は、今も正しくこの `E1013` になります。
  - `docs/language/05-control-and-expressions.md` の「Atomic / Mutex」: 「借用を捕捉した関数値と、それを含む `Maybe`・タプル・配列・レコード・`Seq` は、借用を持たない結果だと証明できなければ `E1013`（中略）です。ロックが外れた後で、置き換えられて解放された値や、ほかの tzroutine が書く値を読むことになるからです。」
  - 同じ章の「データ並列 API」: 「戻り値に借用参照が含まれている場合、あるいは所有環境を静的に証明できない未知のコールバック関数や関数要素が渡された場合は、コンパイルエラー `E1013` として安全に拒否されます。」
  - `tsuzuri-docs` の `Anchor` のページ: 「`Anchor.read` のコールバックが受け取る `ref 'a` はその呼び出しの間だけ有効です。コールバックの戻り値にその借用を含めると `E1013` になります。」

- 原因に共通する仕組み（行番号は HEAD `53d32133` のもの）: 「この関数値を呼んだ結果は借用を持たない」という事実は、`Value::closed_result`（`src/ownership.rs` の 159 行。引数が 1・2・3 個のときの `bool` が 3 つ）です。関数やラムダでは `callback_returns_closed`（`src/ownership/checker_body.rs` の 25〜76 行）が本体から求め、変数に入れると、変数の値と一緒に運ばれます。`eval_call` の 10074 行（ロックと `Anchor.read`）と、`eval_value` の 11341 行・11350 行（`Routine.scope` と `Parallel.*`）は、この事実が偽のコールバックを `E1013` にします。次の 4 か所が、この事実を誤って真のまま残します。以下、ファイル名のない行番号は `src/ownership/checker_body.rs` のものです。

### A. 分岐とループの合流

- 原因: `Checker::merge`（11928〜11935 行）は、変数ごとに `Value::absorb` で借用を合わせますが、`closed_result` には触れません。残る側の状態（`if` では `else` の側、`match` では後のアーム、ループでは入口）の事実がそのまま使われるので、`first` が入りうる `f` が、`zero` の事実を持ちます。`else` の側で `f = first` と代入した形と、`let f = if n > 0 then first else zero` は、今も正しく `E1013` です。
  ループの検査が反復ごとに比べる `LoopSummary`（`src/ownership_control.rs` の 283〜320 行）にも、この事実がありません。A31 は、「ロックのコールバックの検査は、局所値を通した関数値を証明済みとしません」という理由で入れませんでした。実際には、変数を読む `read_places` は、7149〜7158 行で変数の事実を写します。
- 同じ原因のほかの形: `joined` の `if` の行を次のどれかに置き換えても、受理されて、AddressSanitizer が `heap-use-after-free` を報告します。

```text
    // `match` の、最後でないアーム
    match n with
    | 42 -> f = first
    | _ -> ()

    // ループの後
    for i in 0..1 do
        if i > 0 then f = first

    // `break` で抜けるループの後
    while true do
        f = first
        if n > 0 then break

    // `try` の本体
    let _t = try { let t = @checked (n + 1i64); f = first; t } with | e -> e
```

`f = first` から始めて `let _t = n < 0 && { f = zero; true }` と書く形と、ループの本体が `read = Mutex.with_lock (ref m) f` の後で `f = first` と代入する形（2 回目の反復で起きる）も同じです。`if` で選んだ関数を「影響」のほかの関数に渡しても、すべて受理されます。

### B. 参照を通した代入

- 原因: `deref r = first` を検査する `E::Assign` は、代入する値が借用を持つときだけ `store_through` を呼びます（11094〜11096 行）。事実の論理積を取る処理は、その中（2735〜2737 行）にしかありません。名前付きの関数は借用を持たないので、`f` は `zero` の事実を持ち続けます。
- 同じ原因のほかの形: `let r = ref mut f` と `deref r = first` の 2 行を、次のどれかに置き換えても同じです。
  - `put (ref mut f)`（`def put :: ref mut (ref mut [i64] -> (unit -> i64)) -> unit = \f -> deref f = first`）
  - `Array.iter (\x -> if x > 0 then f = first) [n]`（ラムダが `f` を排他的に捕捉する）
  - `let (r, _k) = (ref mut f, n)` と `deref r = first`

### C. コールバックの途中の `return`

- 原因: `callback_returns_closed` は、最後の行（75 行）で `closed`（`src/ownership.rs` の 1772〜1843 行）だけを使います。`closed` は、ブロックの最後の式だけを見て、途中の `return` の値を見ません。B11 は、`return` の値を調べる `all_early_returns_closed`（同 1844〜1872 行）を足しましたが、使うのは、普通の関数呼び出しのための `closed_returns`（同 1874〜1891 行）だけです。
- 同じ原因のほかの形: 関数値を使わない、普通の探索のループでも起きます。`Anchor.read` の結果の `name` は、アンカーの値を置き換えた後も使えてしまいます。

```text
record App { names: [string] }

// 長さが 4 以上の最初の名前への参照を返す
def long :: ref App -> Maybe<ref string> = \app ->
    for i in 0 ..< app.names.length do
        if app.names[i].length > 3 then return Some (ref app.names[i])
    None

def main :: Array<string> -> i32 = \args ->
    let n = 42 + args.length
    let app = Anchor.create (App { names: Array.init 100 (\i -> String.repeat (n + i) (ref "ab")) })
    match Anchor.read long (Anchor.token (ref app)) with
    | Ok (Some name) ->
        let _old = Anchor.update (\_app -> App { names: [] }) (Anchor.token (ref app))
        let other = Array.init 100 (\i -> str i)
        do! IO.puts $"{name.length} {other.length}"
    | _ -> do! IO.puts "none"
    0
```

`name` の長さは 84 なのに、既定・`-O0`・`-O3`・`--backend fast` のどれでも `1 100` を出力します。解放された配列の場所に入った `other` を読むからです（AddressSanitizer は `heap-use-after-free` を報告します）。`long` の本体を `Some (ref app.names[0])` だけにすると、正しく `E1013` になります。
`match` のアームの中の `return`、`return` を持つ関数の部分適用（`Mutex.with_lock (ref m) (two n)`）、その場に書いたラムダ、`Parallel.map_ref` と `Parallel.init_with_worker` のコールバックでも同じです。

### D. パイプと `new` で作ったコールバック

- 原因: パイプ `x |> g` の検査は、左辺の値を結果にします（11586 行の `result = value`）。その後で置き換えるのは借用だけなので、`zero |> other` の結果は、`first` なのに `zero` の事実を持ちます。同じ意味の `other zero` は、呼び出しの全体を `callback_returns_closed` で調べる（10415〜10416 行）ので、今も正しく `E1013` です。
- 同じ原因のほかの形:
  - `let f = zero |> other` と束縛してから渡す形、`zero |> other |> same`（`same` は引数をそのまま返す）、左辺がラムダの `(\_v -> \() -> 0i64) |> other`、`(zero |> pack).read`（`pack` は `first` を入れたレコードを返す）
  - `(new [ref mut [i64] -> (unit -> i64)](1, \_i -> first))[0]`。`new` の結果に、要素ではなく初期化関数の事実が残る（11768 行の `result = value`）
  - 反対の誤り: 左辺が関数でない部分適用 `n |> keep` は、結果が借用を持たなくても `E1013` になる。`keep n` は受理される（`keep` は「受け入れ条件」のプログラムにある）

### 見つけ方

検査の規則と実行を Lean 4 で書き、小さいプログラムを列挙して、受理されたのに借用を持ち出すものを探しました。

| 列挙した形 | 数 | 受理 | 受理のうち借用を持ち出すもの | 直した規則で残る誤り |
| --- | --- | --- | --- | --- |
| A: 分岐・`match`・ループ・`break`・`try` の中の代入 | 20,952 | 15,972 | 11,340 | 0（合流だけを直すと 2,112） |
| C: コールバックの本体 | 6,362 | 1,687 | 419 | 0 |
| D: コールバックを作る式 | 1,262 | 217 | 98 | 0 |

表の 3 行のすべてのプログラムで、コンパイラの判定はモデルと一致しました。「進め方」1〜4 の修正を当てたコンパイラの判定も、直した規則と一致しました。受理したのは A の 4,632 個、C の 1,231 個、D の 13 個で、借用を持ち出すものは 0 個です。反例の核だけを取り出したモデルと、直した規則の証明は、[GD69-appendix-model.md](GD69-appendix-model.md) にあります。

## 進め方

1. A: `Checker::merge` で、変数ごとに `closed_result` の論理積を取ります。
   - `LocalSummary` に `closed_result` を足し、`loop_summary`（`src/ownership_control.rs` の 859 行）で入れます。合流だけを直すと、ループの検査は 1 回目で止まり、事実が偽になった状態で本体を検査し直さず、ループの後にも入口の事実を渡します（付録の `join_alone_is_not_enough`）。
   - 反復の始まりの事実は、入口の事実と、前の反復の終わりの事実の論理積です。真から偽へしか変わらないので、反復は止まります。
   - `LoopSummary` のコメント（300〜302 行）と、`docs/architecture/03-frontend-and-types.md` の `LoopSummary` の段落は、合流が最初の状態の `closed_result` を残すので「比べても変わりません」と書いている。2 つとも直し、要約に入れない事実の数（コメントの「the three left out below」と、段落の「下の 3 つを除く」）も 2 つに変えて、`node scripts/gen-docs.mjs` を実行します。
2. B: `access_except`（1610 行）で、`usage` が `Use::MutBorrow` のとき、`place.root` の変数の `closed_result` を `[false; 3]` にします。1621〜1622 行の `forget_block_share` と同じ場所です。
   - `ref mut f`、ラムダの排他的な捕捉、排他スライスは、すべてここを通ります。排他参照が生きている間は `f` に直接代入できない（`E1014`）ので、`f` を読むときの事実が偽のまま残ります。後で `f = zero` と直接代入すると、代入した値の事実になります。
   - この規則では、`ref mut f` を通して代入した関数がどれも借用を返さなくても、`f` は `E1013` になります。仕様は「証明できなければ `E1013`」なので、仕様どおりです。11094 行で、代入した値との論理積を取る案は採りません。呼び出し先（`put (ref mut f)`）とラムダの中の代入では、代入した値が見えないからです。
3. C: `callback_returns_closed` の最後の行を、`closed(…) && all_early_returns_closed(…)` にします。引数は同じものを渡します。
4. D: `callback_returns_closed` の `E::Call` の隣に、`E::Binary(BinaryOp::Pipe, _, right) => self.callback_returns_closed(right, arity + 1)` を足します。11586 行の後では `result.closed_result` を、呼び出しの 10415 行と同じ式で求めます。11768 行（`new` の配列とリスト）の後では `[false; 3]` にします。右辺の値の事実を写す案は使えません。右辺の事実は「`g` に引数を渡した結果」のもので、パイプの結果をさらに呼んだ結果のものではないからです。
5. 回帰テストを足します。拒否の確認は `E1013` と文言の `proven free of borrowed environments` で、受理の確認は `emits` で書きます。
   - `tests/concurrency.rs` の `a_mutex_result_never_holds_a_borrow_of_the_locked_value`: 再現プログラムの 4 つの関数、A〜D のほかの形、受け入れ条件の受理される形。
   - `tests/anchor.rs`: C の `long`。`tests/sync_types.rs`: `if` で選んだコールバックを渡す `RwMutex.with_read`・`RwMutex.with_write`・`Cond.wait_with`。`tests/parallel_scheduler.rs`: `Routine.scope`・`Parallel.map_ref`・`Parallel.init_with` と、途中で `return` する `Parallel.init_with_worker`。
6. 受理範囲への影響: `std/`・`examples/`・`benchmarks/`・`tests/fixtures/` には、これらの関数に `let mut` の変数かパイプの結果を渡す箇所がありません。直した後で新しく `E1013` になる安全な形は、手順 2 の形、途中の `return` の値を `closed` が証明できない形（`match` の結果や `let mut` の変数を返すもの。最後の式で返す形は今も `E1013`）、`zero |> same` のように、関数を返す関数にパイプで渡す形（`same zero` は今も `E1013`）、`new` の初期化関数が借用を返さない関数だけを作る形です。列挙したプログラムのうち、新しく `E1013` になった安全なものは、A が 0 個、C が 37 個、D が 106 個でした。
7. 確かめた結果: 1〜4 の修正を当てたコンパイラでは、再現プログラムと A〜D のほかの形がどれも `E1013` になり、受け入れ条件の 2 つの受理されるプログラムは期待どおりの値を出力しました。`examples/`・`tests/fixtures/`・`benchmarks/` の 379 個のプログラムの判定は、修正の前と同じでした。`suite_concurrency`・`suite_ownership` と、`suite_ffi` の `anchor` のテストは通りました。

## 受け入れ条件

- [x] `Main.tz` の `tsuzuri check` が、`joined`・`stored`・`returned`・`piped` の 4 つの `let read = Mutex.with_lock …` の行のすべてで、`E1013`（`Mutex.with_lock results must be proven free of borrowed environments`）を報告する。
- [x] A・B・D の「同じ原因のほかの形」（`n |> keep` を除く）が、どれも同じ `E1013` になる。
- [x] C のプログラムが、`Anchor.read` の行の `E1013` になる。C に挙げたほかの形も `E1013` になる。
- [x] `if` で選んだコールバックを渡した `RwMutex.with_read`・`RwMutex.with_write`・`Cond.wait_with`・`Anchor.read`・`Routine.scope`・`Parallel.map_ref`・`Parallel.init_with` が、`E1013` になる。
- [x] 次のプログラムが、既定・`-O0`・`-O3`・`--backend fast` で `2 2 2 42` を出力する（今の出力と同じ）。（`emits` で確認；マルチターゲット実行は Phase 2 統合 T2 で実施）

```text
def zero :: ref mut [i64] -> (unit -> i64) = \_v ->
    \() -> 0

def size :: ref mut [i64] -> (unit -> i64) = \v ->
    let n = (deref v).length
    \() -> n

// 途中の `return` も、最後の式も、値のコピーだけを捕捉する
def early :: ref mut [i64] -> (unit -> i64) = \v ->
    let x = (deref v)[0]
    if x > 0 then return (\() -> x)
    \() -> 0

def put :: ref mut (ref mut [i64] -> (unit -> i64)) -> unit = \f ->
    deref f = zero

def main :: Array<string> -> i32 = \args ->
    let n = 42 + args.length
    let m = Mutex.create [n, n]
    let mut f = zero
    if n > 0 then f = size
    let joined = Mutex.with_lock (ref m) f
    let mut g = zero
    for i in 0..2 do
        if i > 0 then g = size
    let looped = Mutex.with_lock (ref m) g
    put (ref mut g)
    g = size
    let assigned = Mutex.with_lock (ref m) g
    let returned = Mutex.with_lock (ref m) early
    Mutex.with_lock (ref m) (\v -> deref v = [7])
    do! IO.puts $"{joined ()} {looped ()} {assigned ()} {returned ()}"
    0
```

- [x] 次のプログラムが、同じ 4 つの経路で `42` を出力する（今は `E1013`）。（`emits` で確認；マルチターゲット実行は Phase 2 統合 T2 で実施）

```text
def keep :: i64 -> ref [i64] -> (unit -> i64) = \k _v ->
    let c = k
    \() -> c

def main :: Array<string> -> i32 = \args ->
    let n = 42 + args.length
    let m = RwMutex.create [n, n]
    let read = RwMutex.with_read (ref m) (n |> keep)
    RwMutex.with_write (ref m) (\v -> deref v = [7])
    do! IO.puts (read ())
    0
```

- [x] `cargo nextest run --locked --workspace` と `node scripts/gen-docs.mjs --check` が通る。（T1 の対象テストを確認、フルワークスペースと `gen-docs.mjs` は Phase 2 統合 T2 で実施）

## 対象外

- `match`・`try`・パイプの結果を返すコールバックの本体を証明して、誤った拒否を減らすこと（GD47）。C を先に直さないと、その変更で受理される誤ったプログラムが増える。
- パイプトピック `$` で渡したコールバックが、検査そのものを通らないこと（GD70）。事実ではなく、検査を省く条件の誤りである。
- `Mutex.with_lock` を包むジェネリックな関数（F10 の「既知の限界」）。

## 実装と検証（2026-12-25）

### 変更内容
- `src/ownership/checker_body.rs`:
  - **A**（`Checker::merge`）: 局所変数ごとに `value.closed_result` の論理積を取るよう変更。
  - **B**（`access_except`）: `usage == Use::MutBorrow` のとき、`place.root` の `value.closed_result` を `[false; 3]` にリセット。
  - **C**（`callback_returns_closed`）: 末尾の `closed(...)` に `&& all_early_returns_closed(...)` を追加。
  - **D**（`callback_returns_closed` / `eval_value` の `BinaryOp::Pipe` と `E::NewArray` / `E::NewList`）: `callback_returns_closed` に `E::Binary(BinaryOp::Pipe, _, right)` 分岐を追加し、パイプ結果の `closed_result` を `callback_returns_closed` で再計算、`new` 初期化結果の `closed_result` を `[false; 3]` に設定。
- `src/ownership_control.rs`: `LocalSummary` に `[bool; 3]`（`value.closed_result`）を追加し `loop_summary` に含め、コメントの除外件数を 3 → 2 に更新。
- `docs/architecture/03-frontend-and-types.md`: `LoopSummary` 段落の除外件数を 3 → 2 に更新し `non_direct_share` と `closed_result` を追記（`docs/architecture.md` 再生成は Phase 2 統合で実施）。
- 回帰テスト: `tests/concurrency.rs`（A〜D 拒否 20 件と受理対照）、`tests/anchor.rs`（C `long` と A）、`tests/sync_types.rs`（`RwMutex.with_read`/`RwMutex.with_write`/`Cond.wait_with`）、`tests/parallel_scheduler.rs`（`Routine.scope`/`Parallel.map_ref`/`Parallel.init_with`/`Parallel.init_with_worker`）。

### 検証結果
- `cargo fmt --all -- --check`: 成功。
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 警告 0 で成功。
- `node scripts/slot.mjs -- cargo test --locked --test suite_concurrency -- a_mutex_result_never_holds_a_borrow_of_the_locked_value sync_types::`: `14 passed`（`Parallel.init_with_worker` テスト引数順修正後に `routine_scope_has_the_checks_of_task_scope` `1 passed; 0 failed`）。
- `node scripts/slot.mjs -- cargo test --locked --test suite_ffi -- anchor_rejects_opaque_construction_private_release_capture_send_sync_and_borrows`: `1 passed; 0 failed`。

### Phase 2 統合への引き継ぎ
- `docs/architecture.md` 再生成、`_features/README.md` 更新、フルワークスペース T2 検証・マルチターゲット実行確認は Phase 2 統合で実施。

### 変更ファイル
- `src/ownership/checker_body.rs`
- `src/ownership_control.rs`
- `docs/architecture/03-frontend-and-types.md`
- `tests/concurrency.rs`
- `tests/anchor.rs`
- `tests/sync_types.rs`
- `tests/parallel_scheduler.rs`
- `_features/_completed/GD69-callback-result-borrow-proof-lost-at-joins-and-returns.md`
- `_features/_completed/GD69-appendix-model.md`
