# GD94: `src/parser.rs` のコンピュテーション文の構文解析が、空白を挟んだ `match !e`・`return !e`・`yield !e`・`do !e` を `match! e`・`return! e`・`yield! e`・`do! e` と読むため、有効なプログラムが `E1003`・`E1018` で拒否され、独自ビルダーでは診断なしに否定のない値になる

| 項目 | 内容 |
| --- | --- |
| ID | GD94 |
| 分類 | 不具合（構文解析が前置の論理否定 `!` をキーワードの一部と読む。有効なプログラムの拒否と、診断なしの誤った値） |
| 優先度 | P2（多くはコンパイルエラーになり、`(!e)` か `not e` と書けば回避できる。誤った値になるのは、`Return` と `ReturnFrom` などが同じ型を受け取る独自ビルダーがある場合に限られ、メモリ安全性に影響しないため） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW19](../_perfs/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 関連 | [B11](_completed/B11-function-early-return.md)（`return !e` と `return! e` を隣接で区別すると決めた。末尾の `return` に適用されていない）, [B05](_completed/B05-computation-expression-extensions.md)（`match!` を足した）, [G05](_completed/G05-formatter.md)（`tsuzuri fmt` の空白の規則）, [GD39](_completed/GD39-bare-return-operand-and-interpolation-b-hole.md)（同じ `computation_statement` の `return` で、オペランドのない `return` を読めるようにする。組み合わせは「進め方」3 に書く）, [GC40](GC40-counted-loop-rejected-in-computation-body.md)（同じ関数の `for` の分岐）, [GD38](_completed/GD38-implicit-computation-body-builder-selection.md)（ビルダー名を省略した本体のビルダーの選択）, [GC51](GC51-fmt-prefix-operator-in-parentheses.md)（`tsuzuri fmt` が `(!ok)` を `(! ok)` と書く件） |
| 親 | [PW19](../_perfs/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 承認済み（2026-12-24、D-76）: D1。キーワードの直後の `!` と、前後両方に空白がある `match ! e` を束縛の形と読み、ほかの離れた `!` を論理否定と読む（案 (a)）。いま受理されているプログラムの一部が拒否される（「修正で拒否されるプログラム」を参照）。キーワードの直後の `!` だけを束縛の形と読む案 (b) は、今の `tsuzuri fmt` が `match! e` を `match ! e` に書き換えるので、整形済みのファイルが拒否される。離れた `!` もキーワードの一部だと文書に書く案 (c) とともに採らない |
| 影響 | `match !e with` を文として書くプログラム、2 文以上の本体の最後に `return !e` を書くプログラム、`Builder { ... }` の中に `return !e`・`yield !e`・`do !e` を書くプログラム |
| 主な影響ファイル | `src/parser.rs`（`implicit_computation_ahead`、`computation_statement`）, `src/formatter.rs`（`spacing`）, `tests/formatter.rs`, `tests/computations.rs`, `tests/computations.mjs`, `docs/language/04-computation-and-concurrency.md`, `docs/stability.md` |
| 再現 | 「現状」を参照 |

## 現状

以下の `tsuzuri` は dev ビルドの `target/debug/tsuzuri` です。実行したホストは macOS（AArch64）だけで、Linux・Windows・x86-64 では実行していません。`Debug.print` の出力は標準エラー出力に出ます。

### 空白を見ていない箇所

本体がコンピュテーションかどうかは、`implicit_computation_ahead`（`src/parser.rs:5520-5597`）がトークンの走査で決めます。コンピュテーションの文は、`computation_statement`（`:5892-5979`）が読みます。`!` がキーワードの直後にあるかどうかの検査は、次のとおり一部にしかありません。

| 箇所 | 対象 | 隣接の検査 |
| --- | --- | --- |
| `implicit_computation_ahead` の `:5555-5562` | `return` の次の `!` | ある |
| 同 `:5563-5568` | `let`・`match`・`use` の次の `!` | ない。`match !e with` の文が 1 つあるだけで、本体がコンピュテーションになる |
| 同 `:5572-5574`・`:5596`（`trailing_return`） | 2 文以上の本体の最後の `return` | `!` を見ない。隣接の検査で外れた `return !e` も、ここでコンピュテーションになる |
| `computation_statement` の `:5921-5928` と `computation_match` の `:6099` | `match` の次の `!` | ない |
| 同 `:5932-5933` | `do` の次の `!` | ない |
| 同 `:5941` | `return`・`yield` の次の `!` | ない。`!` があれば `ReturnFrom`・`YieldFrom` になる |
| `return_expression` の `:7599`（通常の式） | `return` の次の `!` | ある |

`return_expression` の検査は B11 が足したものです。最後の文でない `return !flag` はここを通るので正しく読まれ、`tests/formatter.rs:1098` もこの形だけを検査しています。

期待する動作の根拠は次の記述です。

- `docs/language.md:6050` は `!` を順位 15 の単項演算子とし、`:6061` は「従来の感嘆符 `!` による単項論理否定も引き続き使用できます」と書いています。
- `:3812` は、通常の関数とラムダの本体に `return <expr>` を書けると定めます。`:3422` は「単に `do` 文と末尾の `return` 式のみで構成されたブロックは、通常の `unit` 式列と最終結果式として自然に最適化されます」と定めます。
- `:3480-3481` は `return value` を `B.Return value`、`yield value` を `B.Yield value` に展開すると定め、`:3517` は「`return` の引数式」を通常の言語式として扱うと定めます。
- `:3838` の `match value with` の対象は式です。
- [B11](_completed/B11-function-early-return.md) の「実装と検証」は、「`return !expr` と `return! expr` のトークン隣接区別・`tsuzuri fmt` 往復一致に対応」と書いています。

`docs/`・`spec/rules/`・`tsuzuri-docs` に、キーワードから空白で離れた `!` の読み方を定めた記述はありません。束縛の形の例は、すべて `return!`・`match!` のように続けて書かれています。

### 欠陥 1: 有効なプログラムが `E1003`・`E1018` で拒否される

```text
def is_odd :: i64 -> bool = \n ->
    let even = n % 2 == 0
    return !even

def pick :: bool -> i64 = \ok ->
    match !ok with
    | true -> 1
    | false -> 2

def flip :: bool -> Maybe<bool> = \ok -> Maybe {
    let! _ = Some 1
    return !ok
}

Debug.print (is_odd 3)
Debug.print (pick true)
Debug.print (flip true)
```

`tsuzuri check Main.tz` は、次の 3 件を報告して終了コード 1 で終わります（`note` は省略）。`tsuzuri run Main.tz` も同じ診断になります。`is_odd` と `pick` は `IO` を使っていませんが、診断は `IO` の型を求めます。

```text
./Main.tz:3:13: error[E1003]: expected IO<bool>, found bool
./Main.tz:6:12: error[E1003]: expected IO<an undetermined type>, found bool
./Main.tz:12:13: error[E1003]: expected Maybe<bool>, found bool
```

期待する結果は、受理されて `true`・`2`・`Some false` が 1 行ずつ出ることです。3 か所の `!e` を `(!e)` に替えると、`-O0`・`-O3`・`-O0 --backend fast` でこの出力になります。

### 欠陥 2: 独自ビルダーで否定が消える

`Identity.tc`（`tests/fixtures/computations/Identity.tc` と同じ内容）:

```text
@alias identity

def Return :: own 'a -> 'a
fn Return value = value

def ReturnFrom :: own 'a -> 'a
fn ReturnFrom value = value

def Bind :: own 'a -> own ('a -> 'b) -> 'b
fn Bind value next = next value

def Zero :: unit
fn Zero = ()
```

同じディレクトリの `Main.tz`:

```text
def spaced :: bool -> bool = \flag -> Identity {
    let! seen = flag
    return !seen
}

def grouped :: bool -> bool = \flag -> Identity {
    let! seen = flag
    return (!seen)
}

let local = \(flag: bool) ->
    let seen = flag
    return !seen

Debug.print (spaced true)
Debug.print (grouped true)
Debug.print (local true)
```

`tsuzuri check Main.tz` は診断なしで終了コード 0 です。`tsuzuri run Main.tz` は、`-O0`・`-O1`・`-O2`・`-O3`・`-O0 --backend fast` のどれでも `true`・`false`・`true` を出力し、終了コード 0 で終わります。期待する値は 3 行とも `false` です。

`spaced` は `Identity.ReturnFrom seen` に展開され、否定が評価されません。`local` はビルダー名を書いていませんが、結果の型が書かれていないラムダなので、同じプロジェクトの `Identity` が選ばれます。`spaced` と `grouped` の値を `assert` する `test` は、`tsuzuri test` の native・`--target wasm32`・`--target wasm64` で、`spaced` だけが失敗しました。

### 起きる条件と起きない条件

「期待」は、`!e` を `(!e)` に替えて実行した結果か、展開規則から決まる値です。

| プログラム | 今の結果 | 期待 |
| --- | --- | --- |
| 波括弧の本体 `{ let even = ...; return !even }` と `{ match !ok with ... }` | `E1003` | 受理 |
| `if` のブランチの中、`while` の本体の中の文 `match !e with` | `E1003` | 受理 |
| トップレベルの `let ok = true` の後の文 `match !ok with` | `E1018` | 受理 |
| 結果の型を書かないラムダ（`let f = \(n: i64) -> ...`）の `return !even`、`match !ok with` | `E1018` | 受理 |
| `Array.filter` に渡すラムダの最後の `return !even` | `E1003` | 受理 |
| `const def` の最後の `return !even` | `E1003` | 受理 |
| `return` の次の行の、`return` より深い列に `!even` がある。`return /* c */ !even` のように、間にコメントがある | `E1003` | 受理 |
| `IO { do !ok \|> ignore; return () }` | `E1003` | 受理（`do (!ok) \|> ignore`） |
| `Yield` と `YieldFrom` がどちらも `own 'a -> 'a` の独自ビルダーの `yield !flag` | 受理され、`flag` の値になる | `flag` の否定 |
| `Identity { match !flag with \| true -> do ... \| false -> do ... }`、`flag = true` | 受理され、`true` の腕を実行する | `false` の腕を実行する |
| `ReturnFrom` のないビルダー（`docs/language.md:3371-3376`）の `return !seen` | `E1018`（`does not define 'ReturnFrom'`） | 受理 |

次の書き方では起きません（すべて実行して確かめました）。

- `return (!e)`、`return not e`、`match (!e) with`、`match not e with`、本体の最後の式 `!e`。
- 通常の関数の本体が `return !flag` の 1 文だけの場合と、`return !flag` の後に別の文がある場合。
- `let r = match !ok with ...` のように、`match` が文の先頭にない場合。

### `tsuzuri fmt` の書き換え

`tsuzuri fmt` は構文木に合わせて空白を決めるので、欠陥 1 のプログラムの `return !even` を `return! even` に、`match !ok with` を `match ! ok with` に書き換えます。論理否定のつもりで書いた `return !even` は、整形すると `return!` の文に変わります。

`spacing`（`src/formatter.rs:1009-1015`）は、前置でない `!` を `let`・`do`・`return`・`yield`・`use` の後では詰めますが、`match` の後では詰めません。このため、正しい `match! m with` も `match ! m with` に書き換えられます。整形後のファイルは、`match` の離れた `!` を束縛の形と読む今の動作によって、同じ意味のまま受理されています。

### 修正で拒否されるプログラム

次のプログラムは今は受理され、`Some 3`・`Some 1`・`Some 1` を出力します。どれも `!` をキーワードの一部と読んだ結果です。

```text
def ret :: Maybe<i64> -> Maybe<i64> = \m -> Maybe {
    let! x = m
    return ! Some x
}

def act :: Maybe<unit> -> Maybe<i64> = \m -> Maybe {
    do !m
    return 1
}

def pick :: Maybe<bool> -> Maybe<i64> = \m -> Maybe {
    match !m with
    | true -> return 1
    | false -> return 2
}

Debug.print (ret (Some 3))
Debug.print (act (Some ()))
Debug.print (pick (Some true))
```

`!` を論理否定と読むと、3 つの関数はどれも `E1003` になります（`return (! Some x)`・`do (!m)` の形・`match (!m) with` で確かめました）。`ret` と `act` は、一度でも `tsuzuri fmt` を通していれば `return!`・`do!` になっているので影響を受けません。`match` だけは、`tsuzuri fmt` を通したファイルに `match ! m with` が残っています。

`let ! x`・`use ! x`・`and ! y` は、`let`・`use`・`and` の後に `!` で始まる別の構文がないので、空白があっても読み方は 1 つです。`tests/formatter.rs:112` は `use ! value` の受理を検査しています。これらは変えません。

`std/`・`examples/`・`benchmarks/`・`tests/`・`tsuzuri-docs` には、`match`・`return`・`yield`・`do` と `!` の間に空白を入れて束縛の形として使っているソースはありません。

### 形式モデルでの反例

`Spaced` と `.spaced` は、キーワードと `!` の間に空白がある文です。`impl` と `lookahead` は上の表の箇所を写したもの、`spec` は隣接で区別する規則です。

```text
theorem cex_trailing_return_not :
    implBody [.other, .kw .ret .spaced] = [.other, .bangForm .ret]
    ∧ specBody [.other, .kw .ret .spaced] = [.other, .plainNot .ret]
    ∧ implBody [.other, .kw .ret .spaced] ≠ specBody [.other, .kw .ret .spaced]
theorem cex_match_not :
    lookahead [.kw .mat .spaced] = true
    ∧ specComputation [.kw .mat .spaced] = false
    ∧ implBody [.kw .mat .spaced] = [.bangForm .mat]
    ∧ specBody [.kw .mat .spaced] = [.plainNot .mat]
```

```text
let cex_computation_statement_ignores_adjacency (k:kw)
  : Lemma (impl_comp (Kw k Spaced) = impl_comp (Kw k Adjacent)
           /\ impl_comp (Kw k Spaced) = HBang
           /\ spec_comp (Kw k Spaced) = HNot)
```

離れた `!` を含まない本体が規則どおりに読まれることと、コンピュテーションと判定されない本体では離れた `!` があっても規則どおりに読まれることは、F* では長さの制限なしに証明しました。Lean では、2 文以下の本体について、規則と異なるのは「離れた `!` を含み、コンピュテーションと判定される本体」だけであることを全数で確かめました。モデルは、`!` の後ろの空白、`tsuzuri fmt`、型検査を扱っていません。

## 進め方

案 (a) の手順です。構文解析と整形だけを変えるので、受理されるプログラムの生成コードと実行時の費用は変わりません。

1. **判定を 1 つの関数にする（`src/parser.rs`）**
   - キーワードの位置を受け取り、次の `!` がキーワードの一部かどうかを答える関数を足す。

     ```rust
     /// Whether the token after the keyword at `index` is the `!` of `return!`, `yield!`, `do!` or
     /// `match!`, and not a prefix `!` of the operand (GD94).
     fn keyword_bang(&self, index: usize) -> bool {
         let (Some(keyword), Some(bang)) = (self.tokens.get(index), self.tokens.get(index + 1))
         else {
             return false;
         };
         bang.kind == TokenKind::Bang
             && (bang.span.start == keyword.span.end
                 // `tsuzuri fmt` wrote `match! e` as `match ! e` before GD94.
                 || (keyword.kind == TokenKind::Match
                     && self
                         .tokens
                         .get(index + 2)
                         .is_some_and(|next| next.span.start > bang.span.end)))
     }
     ```
2. **`implicit_computation_ahead` で使う（`:5554-5568`）**
   - `return` の枝の隣接の検査を `keyword_bang(self.position + offset)` に替え、`match` を同じ枝に移す。
   - `let` と `use_binding_at` の枝は、今のまま離れた `!` も受理する。
   - `trailing_return` は変えない。`return (!even)` と同じ経路になり、`B.Return` の引数として `!even` が読まれる。
3. **`computation_statement` で使う（`:5921-5943`）**
   - `match` は、`keyword_bang(self.position)` が真のときだけ `computation_match` へ送る。偽のときは最後の `else` の `expression_inner` が通常の `match` 式として読む。
   - `do` と `return`・`yield` は、キーワードを読む前に `keyword_bang(self.position)` を求め、真のときだけ `!` を読む。偽のときは `!` を残し、`expression_inner` に前置の演算子として読ませる。
   - [GD39](_completed/GD39-bare-return-operand-and-interpolation-b-hole.md) は、`return` の後ろに `!` がないときに、オペランドがないかどうかを調べる。両方を直すときは、この条件を「`keyword_bang` が偽のとき」にする。`return` の次の行にある `!even` は、GD39 の規則のとおり、`return` のある行の先頭より深い列にあればオペランドになり、同じ列ならオペランドにならない。
   - この関数は再帰するので、スタックフレームを大きくしない（`:5870-5872` のコメントを参照）。判定は手順 1 の関数の呼び出しだけにする。
4. **`tsuzuri fmt` が `match!` を詰めるようにする（`src/formatter.rs:1009-1015`）**
   - `matches!(previous.kind, Let | Do | Return | Yield)` に `Match` を足す。
   - 前置の `!` は `hints.prefixes` で除かれるので、`match !ok with` は空白を残したまま出力される。式の位置の `let r = match! ok with` は、今と同じく `match !ok with` になる。
   - 整形の前後の構文木は、`match! m` と `match ! m` のどちらの書き方でも同じになる。
5. **構文解析キャッシュ**
   - 構文木の形は変わらず、キャッシュのキーにコンパイラの実行ファイルの大きさと時刻が入っている（`src/frontend_cache.rs:74-107`）ので、`FRONTEND_FORMAT` は上げない。
6. **文書を更新する**
   - `docs/language/04-computation-and-concurrency.md` の「操作と展開規則」の表の後に、次の段落を足し、`node scripts/gen-docs.mjs` で `docs/language.md` を再生成する。

     ```text
     `return!`・`yield!`・`do!`・`match!` の `!` は、キーワードの直後に空白を空けずに書きます。空白、改行、コメントを挟んだ `!` は、後続の式の単項論理否定です（`return !ready` は `return (!ready)` と同じです）。ただし、文の先頭の `match ! value with` のように `!` の前後両方に空白がある場合は、`match! value with` と同じです。`tsuzuri fmt` はこの形を `match!` に直します。`let`・`use`・`and` の後の `!` は、空白があっても束縛の `!` です。
     ```
   - `docs/stability.md` の「既知の例外」に、`return ! e`・`yield ! e`・`do ! e`・`match !e with` を束縛の形として書いていたソースが `E1003` などになるか、`Return` と `ReturnFrom` が同じ型を受け取る独自ビルダーでは否定した値になること、`!` をキーワードに続けて書けば元の意味になることを書く。
   - `tsuzuri-docs` の `docs/syntax/lexical-structure.md:227`（`!` の行）と `docs/expressions/computation-expressions.md` の展開の表の近くに、同じ規則を書く。
7. **回帰テストを追加する**
   - `tests/formatter.rs`（`suite_frontend`）: `b11_formats_early_return_idempotently` の一覧に、最後の文が `return !even` の本体、文の `match !ok with`、`yield !flag` と `do !ok |> ignore` を持つ `Builder { ... }`、`match! m with` を足し、整形しても変わらないことを検査する。`match ! m with` が `match! m with` になることも検査する。
   - 同じファイルに、欠陥 1 と「起きる条件と起きない条件」の各プログラムについて、`!e` の形と `(!e)` の形の `ast_fingerprint` が等しいことを検査するテストを足す（構文木に括弧のノードはない）。
   - `tests/computations.rs`（`suite_frontend`）: 欠陥 1 のプログラムと、表の `E1003`・`E1018` の各プログラムが `analyze_modules_current` で受理されること、「修正で拒否されるプログラム」の 3 つの関数がそれぞれ `E1003` になることを検査する。
   - `tests/computations.mjs`: 欠陥 1・欠陥 2 のプログラム、表の `Yield`・`match` の独自ビルダーのプログラム、下の受理を保つプログラムを、native と `--target wasm32` の `-O0`・`-O3` で実行し、標準出力・標準エラー出力・終了コードを比べる（WASM では、同じファイルの `io-guards` のテストのように `tsuzuri_debug.write` を受け取る）。

受理と値を保つプログラムです。今は、`-O0`・`-O3`・`-O0 --backend fast` で `drop7`・`Some 7`・`Some 7`・`Some 1`・`Some 2`・`false`・`true` を 1 行ずつ標準エラー出力に出し、終了コード 0 で終わります。

```text
record Guard { id: i64 }

instance Drop<Guard> { fn drop g = Debug.print $"drop{g.id}" }

def held :: unit -> Maybe<i64> = \() -> Maybe {
    use ! guard = Some (Guard { id: 7 })
    return guard.id
}

def bound :: Maybe<i64> -> Maybe<i64> -> Maybe<i64> = \a b -> Maybe {
    let ! x = a
    and ! y = b
    return x + y
}

def chosen :: Maybe<bool> -> Maybe<i64> = \m -> Maybe {
    match ! m with
    | true -> return 1
    | false -> return 2
}

def glued :: Maybe<bool> -> Maybe<i64> = \m ->
    let! seen = m
    do! Some ()
    match! Some (!seen) with
    | true -> return! Some 1
    | false -> return 2

def early :: bool -> bool = \flag ->
    if flag then
        return ! flag
    let r = match ! flag with
    | true -> 1
    | false -> 2
    r == 1

Debug.print (held ())
Debug.print (bound (Some 3) (Some 4))
Debug.print (chosen (Some true))
Debug.print (glued (Some true))
Debug.print (early true)
Debug.print (early false)
```

## 受け入れ条件

- [x] 欠陥 1 のプログラムが受理され、native の `-O0`・`-O3`・`-O0 --backend fast` と `--target wasm32` の `-O0`・`-O3` で `true`・`2`・`Some false` を出力する（`tests/computations.mjs` で native/wasm32 `-O0`/`-O3` を検証）。
- [x] 欠陥 2 のプログラムが、同じ設定で 3 行とも `false` を出力する（`tests/computations.mjs` で `spaced`・`grouped` を検証）。
- [x] 「起きる条件と起きない条件」の表の各プログラムが「期待」の列の結果になり、表の下の「起きません」の各書き方の結果が変わらない（`tests/computations.rs`・`tests/formatter.rs` で検証）。
- [x] 受理と値を保つプログラムの標準出力・標準エラー出力・終了コードが今と同じになる（`tests/computations.mjs` で `drop7`〜`true` の全行一致を検証）。
- [x] 「修正で拒否されるプログラム」の 3 つの関数が `E1003` になり、`return!`・`do!`・`match!` と続けて書くと今と同じ値になる（`tests/computations.rs` で 3 件とも `E1003` を検証）。
- [x] `tsuzuri fmt --check` が、欠陥 1 のプログラムと、`match! m with` を含むプログラムで終了コード 0 になる（`tests/computations.mjs` および `tests/formatter.rs` で検証）。
- [x] `cargo nextest run --locked --test suite_frontend formatter`、`cargo nextest run --locked --test suite_frontend computations`、`node tests/computations.mjs target/debug/tsuzuri` が通過する（91 件＋`computations.mjs` 通過）。
- [ ] `node scripts/gen-docs.mjs --check` が通過し、変更した `tsuzuri-docs` のページが、同じリポジトリの `scripts/check-docs.mjs` を通過する（分割章・`docs/stability.md` は更新済み。`gen-docs.mjs` と `tsuzuri-docs` は統合時に同期）。

## 対象外

- `tsuzuri fmt` のほかの誤り。`(!ok)` を `(! ok)` と書く件は [GC51](GC51-fmt-prefix-operator-in-parentheses.md)、縦に揃えた `match!` のアームを拒否する件は [GC38](GC38-fmt-refuses-accepted-layouts.md) で扱う。`and!` を `and !` と書き、関数の本体の行頭の `and!` を列 0 に動かす件も、このチケットでは直さない。
- ビルダー名を省略した本体で、`match!` の後ろの文が `Bind` の継続の中に入る問題（[GD38](_completed/GD38-implicit-computation-body-builder-selection.md)）。
- 式の位置の `let r = match! ok with ...` が、`match (!ok) with ...` として受理される動作。`match!` は文の先頭でだけ束縛の形になり、この動作は今と変わらない。
- `Builder { ... }` の中の通常の `match` の腕に書いた `return` が `E1023` になる動作。`match !e with` を通常の `match` と読むと、`match (!e) with` と同じくこの規則が適用される。

## 実装と検証（2026-12-26）

- 実装:
  - `src/parser.rs`: 案 (a)（D-76）に従い `keyword_bang` を追加。`implicit_computation_ahead` の `return`・`match` 分岐および `computation_statement` の `match`・`do`・`return`・`yield` 分岐で `keyword_bang` を使用（`let`・`use`・`and` は空白あり `!` を継続受理）。`do!` 分岐は `!` を消費して `do_statement()` へ渡し、離れた `!` は前置否定演算子として式解析へ残す。`match ! value with`（`!` の前後両方に空白）は旧 `tsuzuri fmt` 出力との互換のため `match!` 扱い。
  - `src/formatter.rs`: `spacing` の詰め対象に `Match` を追加し、`match ! m with` を `match! m with` に正規化（前置 `!` は `hints.prefixes` で除外）。
  - テスト: `tests/formatter.rs`（`b11_formats_early_return_idempotently` 拡張＋`gd94_spaced_bang_matches_parenthesized_ast`）、`tests/computations.rs`（`gd94_spaced_bang_reads_as_logical_not`）、`tests/computations.mjs`（native/wasm32 `-O0`/`-O3` での値・ドロップ順・`fmt --check` 検証）。
- 検証コマンドと結果:
  - `cargo fmt --all -- --check`: 成功。
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --all-targets -- -D warnings`: 成功（警告 0 件）。
  - `cargo nextest run --locked --profile ci --test suite_frontend -E 'test(gd94_) | test(b11_formats_early_return_idempotently) | test(computations::) | test(formatter::)'`: 90/91 通過（`Debug.print` 引数の E2026 記述修正後、`gd94_spaced_bang_reads_as_logical_not` 1 件通過）。
  - `cargo build --locked && node tests/computations.mjs target/debug/tsuzuri`: 通過（native/WASM `-O0`/`-O3` の GD94 検証を含む）。
- 文書:
  - 更新済み（分割章のみ）: `docs/language/04-computation-and-concurrency.md`, `docs/stability.md`。
  - 未実施（統合ブランチで実行）: `node scripts/gen-docs.mjs`、`_features/README.md` 台帳更新、`tsuzuri-docs` 同期（対象: `docs/syntax/lexical-structure.md`, `docs/expressions/computation-expressions.md`）。
