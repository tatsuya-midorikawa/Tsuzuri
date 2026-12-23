# GB24: `tsuzuri test --coverage` が、`return`・`break`・`continue`・`let!`・`@checked` の例外で飛ばした後ろの行を、実行した行として数える

| 項目 | 内容 |
| --- | --- |
| ID | GB24 |
| 分類 | 不具合（カバレッジの誤り。計数の単位の不足） |
| 優先度 | P2（ガード節の `return` という普通のコードで、実行していない行が実行済みになる。プログラムの動作は変わらない） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | G18・PM29・PR66 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（A は Lean 4 のモデルの網羅的な列挙で見つけ、別の担当が最初から再現して確かめた。B の原因はレビューで分かった。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。途中で抜けることがある文の後ろも、カバレッジの計数の単位にする。`--coverage` を付けないビルドの IR は変わらない |
| 影響 | `tsuzuri test --coverage`（ネイティブのみ）の `DA` の行と要約の割合。`let!`・`do!` のある関数では `FNDA` の回数も。`-O0`・`-O3` |
| 主な影響ファイル | `src/coverage.rs`（`RegionKind`、`RegionKey`、`plan`）, `src/llvm/emitter_expr.rs`（`bind_with_next`、`cover_call`、`RegionKind::Body` を数える行）, `src/llvm.rs`（`lower_std_builders`）, `tests/coverage.rs`, `docs/language/02-io-trap-debug-test.md`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

原因は 2 つあります。A は `return`・`break`・`continue`・`@checked` の例外、B は `let!`・`do!` です。

### A. 途中で抜ける文の後ろが、同じ region に入る

- 再現プログラム（`Main.tz`。`root` だけは B の例）:

```text
def average :: ref [i64] -> i64 = \xs ->
    if xs.length == 0 then
        return 0
    Array.sum xs / xs.length

def find :: i64 -> ref [i64] -> i64 = \key xs ->
    let mut at = -1
    for i in 0 ..< xs.length do
        if xs[i] == key then
            at = i
            break
        assert (xs[i] < 0)
    at

def odds :: i64 -> i64 = \n ->
    let mut total = 0
    for i in 0 ..< n do
        if i >= 0 then
            continue
        total = total + 1 / (n - n)
    total

def root :: string -> Maybe<i64> = \text ->
    let! n = Parse.parse (ref text)
    assert (text != "x")
    return n

def next :: i64 -> bool = \n ->
    let result =
        try
            let m = @checked (n + 1)
            assert (m > n)
            m
        with
        | e -> e
    match result with
    | Ok _ -> true
    | Error _ -> false

def with_else :: ref [i64] -> i64 = \xs ->
    if xs.length == 0 then
        0
    else
        Array.sum xs / xs.length

const NONE: [i64] = []

test "average" = assert (average (ref NONE) == 0)
test "find" = assert (find 7 (ref [7, 8]) == 0)
test "odds" = assert (odds 3 == 0)
test "root" = assert (root "x" == None)
test "next" = assert (!(next 9223372036854775807))
test "with_else" = assert (with_else (ref NONE) == 0)
```

- 実際の結果: テストはすべて合格します。次の行は、実行すれば 0 除算か `assert` でトラップするか、その直後にあるので、どのテストも実行していません。それでも、報告の回数は 1 以上です。`-O3` でも同じです。

```text
$ tsuzuri test Main.tz --coverage out.lcov
（テストの行は省略）
coverage: 30/32 lines (93.8%), 6/6 functions
```

| 行 | 飛ばした理由 | 報告の回数 | 正しい回数 |
| --- | --- | --- | --- |
| 4 | 3 行目の `return` | 1 | 0 |
| 12 | 11 行目の `break` | 1 | 0 |
| 20 | 19 行目の `continue` | 3 | 0 |
| 25・26 | 24 行目の `let!` が `None` で関数を終える（B） | 1 | 0 |
| 32・33 | 31 行目の `@checked` の例外 | 1 | 0 |

`average` と同じ計算を `else` で書いた `with_else` では、44 行目は正しく 0 回です。

- 期待する結果: 7 行が 0 回になり、要約は `23/32 lines (71.9%)` になります。
- 根拠: `docs/language/02-io-trap-debug-test.md` の「言語内テスト」に「成功したテストが実行した利用者コードの行と関数のカバレッジを lcov 形式で `PATH` へ書き出し」とあります。次の段落は、行の回数を「その行で始まる式が属する region の回数の最大値」と決めていますが、列挙した region では、この約束を守れません。
  `&&`・`||` の右辺で同じ問題が起きたとき、G18 の D8 は「行の数が実行していないコードを実行したと示すのは正しさの問題なので」という理由で、右辺を region にしました。

- 原因（行番号は HEAD `53d32133` のもの）: `src/coverage.rs` の `plan`（113 行）は、`if` のブランチやループの本体などで新しい region を始めます。ブロックの文の並び（`TypedExprKind::Block`）は、188 行の `_ =>` が、全部の文を同じ region に入れます。コード生成は region の先頭で 1 回だけ数えるので、途中の文が本体を抜けても、後ろの文の行は region の先頭と同じ回数になります。
- 見つけ方: 文・`if`・回数の決まったループ・途中の終了だけの小さい言語を Lean 4 で書き、実行した行と報告される行を比べました。途中の終了がない 3,062 個のプログラム（48,992 回の実行）では、違いはありませんでした。途中の終了がある 42,758 個（684,128 回の実行）では、234,156 回の実行で違い、直した規則では 0 回になりました。`let!` はこのモデルに入れていません。
  反例の核と、直した規則が正しいことの証明は、[GB24-appendix-model.md](GB24-appendix-model.md) にあります。

### B. `let!`・`do!` の後ろの region が、ほかの region と重なるか、数えられない

- 再現プログラム（`Main.tz`）:

```text
def boxed :: string -> Maybe<i64> = \text ->
    Maybe {
        let! n = Parse.parse (ref text)
        assert (n == 7)
        return n
    }

def bare :: string -> Maybe<i64> = \text ->
    let! n = Parse.parse (ref text)
    let! m = Parse.parse "x"
    assert (n < m)
    return m

def show :: i64 -> IO<unit> = \n ->
    let! a = IO.pure n
    let! b = IO.pure (a + 1)
    do! IO.eputs $"{b}"

test "boxed" = assert (boxed "7" == Some 7)
test "bare" = assert (bare "7" == None)
test "show" =
    do! show 1
```

- 実際の結果: テストはすべて合格し、`-O0` と `-O3` で同じ報告になります。どの関数も 1 回だけ呼ばれます。

| 行 | 実行 | 報告の回数 | 正しい回数 |
| --- | --- | --- | --- |
| 4・5（`Maybe { ... }` の `let!` の後ろ） | 1 回実行した | 0 | 1 |
| 11・12（10 行目の `let!` が `None`） | 実行していない | 1 | 0 |
| 14〜17（`show`。`FNDA` も） | 1 回実行した | 4 | 1 |

- 期待する結果と根拠: A と同じ文です。関数本体とラムダの本体は、仕様の一覧で別々の region です。

- 原因（行番号は HEAD `53d32133` のもの）: `let!`・`do!` の後ろの文は、`Bind` に渡すラムダになります（`src/computation.rs` の `lower_implicit_binding` と `Lowering::block`）。`return` とは違い、型付きの本体に `Return` は現れません。誤りは 2 つです。
  1. 後ろの文を集めた式の span は、残りの文の範囲ではなく、計算式の本体全体の `body.span` です（2756 行の `body.clone()` など）。region の鍵は本体の span と種類だけなので（`src/coverage.rs:118`）、ラムダの本体は、関数の本体やほかの `let!` のラムダと同じカウンターになります。`show` では、関数 1 回とラムダ 3 回の合計が 4 回になります。
  2. `lower_std_builders`（`src/llvm.rs:2992`）は、カバレッジのときも `inline_std_sync_ces` を呼び、標準の `Maybe`・`Result` のラムダの本体を呼び出し側に展開します。展開した本体では `RegionKind::Body` を数えません。`boxed` の 4・5 行目が 0 回になるのはこのためです。`bare` では、1 の重なりのために、関数の本体の回数が 11・12 行目の回数として報告されます。

## 進め方

1. （A）`RegionKind` に `Continuation` を足し、`plan` に `TypedExprKind::Block` の場合を書きます。途中で抜けることがある束縛の次の束縛（なければ `result`）から、新しい region を始めます。鍵には、抜けることがある式の span を使います。その後ろの束縛と `result` は、次に抜けることがある束縛まで同じ region に入れます。
   「途中で抜けることがある」は、子の式を調べる次の再帰関数で決めます。

   | 式 | 判定 |
   | --- | --- |
   | `Return` | 抜ける |
   | `Break`・`Continue` | 抜ける。`While`・`ForRange`・`ForEach` の本体の中のものは、そのループの外へは伝えない |
   | `Checked`・`Reraise` | 抜ける。`Try` の `body` の中のものは、その `Try` の外へは伝えない（`handler` と `finally` の中のものは伝える） |
   | `Lambda`・`RoutineGo` | 中を調べない |

   `Try` の外の `@checked` の例外はトラップになり、失敗したテストは数えないので、region が 1 つ増えるだけで、行の回数は変わりません。
2. （A）`bind_with_next`（`src/llvm/emitter_expr.rs:1472`）で、抜けることがある束縛の後、次の束縛の式（なければ `block_result`）を評価する直前に `cover` を呼びます。「抜けることがある」は、`plan` と同じ関数で判定します。`bind_with_next` のループには途中の `continue` が 3 か所あるので、呼び出しはループの先頭とループの後に置きます。
   判定を省いて、すべての束縛で `cover` を呼ぶことはできません。`t[1] += n` のように検査器がブロックに変える文では、ブロックと中の `result` の span が同じなので（`src/check/checker_expr.rs:5170`）、次の文の span を鍵にすると、同じカウンターを 2 回数えます。鍵に「抜けることがある式」の span を使うのも、この重なりを避けるためです【推定】。
   ブロックを生成する 4 か所（同じファイルの 2489 行・3699 行、`src/llvm_frame.rs:462`、`src/llvm_forward.rs:477`）は、すべてこの関数を通ります。
3. （B）次の 2 つを変えます【推定】。
   - `RegionKind::Body` の鍵に、本体の span のほかに関数の span（`CheckedFunction::span`）を入れます。`let!`・`do!` のラムダでは、その文の span です（`continuation_lambda`、`src/computation.rs:647`）。同じ関数の特殊化は 2 つの span がどちらも同じなので、今と同じくカウンターを共有します。`plan`・292 行目の `cover`・`cover_call` の 3 か所を同じ鍵にします。行番号は、今と同じく本体の span から求めます。
   - `lower_std_builders` で、カバレッジのときは `inline_std_sync_ces` を呼ばずに `module` を返します。`run_direct_io` は、呼び出しを数えるために、すでにカバレッジで省かれています。
4. 仕様の region の一覧に「途中で抜けることがある文（`return`・`break`・`continue`・`try` の中の `@checked` を含む文）の後ろの文の並び」を足し、`docs/architecture/03-frontend-and-types.md` の「フロントエンド」の同じ一覧も直して、`node scripts/gen-docs.mjs` を実行します。
5. 回帰テストを `tests/coverage.rs` に足します。A と B のプログラムをフィクスチャにし、`-O0` と `-O3` の `DA` の行を、手で数えた値と比べます。

## 決定事項

- **D1**（既定案）: 計数の単位に、途中で抜けることがある文の後ろを足す。代わりの案は、実装を変えず、「途中の終了の後ろの行は、実行済みと報告されることがある」と仕様に書くこと。ガード節のある関数のカバレッジを利用者が信用できないままになるので採らない。

## 受け入れ条件

- [ ] A の `Main.tz` の報告が、`-O0` と `-O3` で `coverage: 23/32 lines (71.9%), 6/6 functions` になり、4・12・20・25・26・32・33 行目が 0 回になる。ほかの行の回数は、今と同じである。
- [ ] B の `Main.tz` の報告が、`-O0` と `-O3` で、1〜5 行目と 8〜10 行目が 1 回、11・12 行目が 0 回、14〜17 行目が 1 回になる。`FNDA` は 3 つの関数とも 1 回になる。
- [ ] `average` を空でない配列でも呼ぶテストを足すと、4 行目がその回数になる。
- [ ] 次の関数を `bump 2` で 1 回だけ呼ぶと、4 行目が 0 回、ほかの報告される行が 1 回になる（今と同じ結果で、2 回と数えない）。

```text
def bump :: i64 -> i64 = \n ->
    let mut t = Tensor.zeros [2]
    if n == 0 then
        return 0
    t[1] += n
    t[1]
```

- [ ] `while true do` の中の `return` の後ろと、ループの中の `break` を通った後の、ループの次の行が、実際に実行した回数になる。
- [ ] `tests/fixtures/coverage/` の既存の 4 つのフィクスチャの期待値が変わらない。
- [ ] `cargo test --locked --lib coverage::` と `cargo nextest run --locked --test suite_tooling coverage::` が通る。

## 対象外

- 1 つの式の中の途中の終了（`f (return 0) x` のように、引数を複数の行に書いた式の後ろの引数）。文の並びではないので、今の region のままにする。
- トラップで失敗したテストの実行。仕様のとおり、数えない。
- 具体的な型の `instance` のメソッドが報告に入らないこと。GB22 で直す。
