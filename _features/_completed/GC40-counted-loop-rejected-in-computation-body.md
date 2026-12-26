# GC40: 同じ本体に `do!`・`let!`・`do` の文か末尾の `return 式` があると、`for i = 1 to 3 do` と `downto` のループが `E0002` の構文エラーになる

| 項目 | 内容 |
| --- | --- |
| ID | GC40 |
| 分類 | 不具合（仕様が受理を約束するプログラムの拒否。構文解析の抜け） |
| 優先度 | P2（`main` の計数ループの前後に `do! IO.puts` を 1 行足すだけで、ループが構文エラーになる。コンパイル時の拒否だけで、`for i in 1 ..= 3 do` と書けば通るが、診断はその書き方を示さない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW19](../_perfs/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 関連 | G21（ガイドにこの制限を書いた） |
| 親 | [PW19](../_perfs/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（別の不具合の検証で見つけ、別の担当が仕様と照らし合わせて確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（仕様どおりに受理する修正で、今受理されるプログラムの意味は変えない） |
| 影響 | `do!`・`let!`・無修飾の `do` などの文か、末尾の `return 式` がある本体（関数、ラムダ、`tzroutine { }`、トップレベル、その中の `if`・`for`・`while` の本体）と `Builder { … }` の中の、`for … to`・`for … downto`。構文解析で止まるので、ターゲットと最適化レベルによらない |
| 主な影響ファイル | `src/parser.rs`（`computation_statement`）, `src/parse_control.rs`（`for_source`）, `tests/computations.rs`, `tests/fixtures/control/Main.tz`, `tests/control.mjs`, `docs/language/04-computation-and-concurrency.md`, `guide/language.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def main :: unit -> i32 = \() ->
    let mut total = 0
    for i = 1 to 3 do
        total = total + i
    do! IO.puts $"{total}"
    0
```

- 実際の結果（`tsuzuri run Main.tz`。`tsuzuri check` も同じ）:

```text
./Main.tz:3:11: error[E0002]: expected 'in' after the loop binding
  3 |     for i = 1 to 3 do
    |           ^
```

5 行目を `Debug.print $"{total}"` に変えると、受理されて `6` を表示します。5 行目をそのままにして、3 行目を `for i in 1 ..= 3 do` に変えるか、ループ全体を `(for i = 1 to 3 do total = total + i)` と丸括弧で囲んでも、`6` を表示します。

- 期待する結果と根拠: 受理され、`6` を表示するはずです。`docs/language/05-control-and-expressions.md` の「for / while」は、次のように書いています。この節にも `04-computation-and-concurrency.md` にも、`do!` のある本体で使えないとは書かれていません。
  - 「`for identifier = start to finish do body` および逆順ループの `downto` 構文は、`start` と `finish` の型の数値範囲を 1 ずつ走査します。」
  - `04-computation-and-concurrency.md` の「ビルダー名を省略した本体」（CTL-036）は、束縛のない本体に無修飾の `do expr` があるときについて、「`do` を外した本体と同一の型・値・制御フローとなり」と書いています。再現プログラムの `do!` を `do Debug.print $"{total}"` に変えると `E0002` になり、`do` を外すと受理されるので、この文にも反します。

- 原因（行番号は HEAD `53d32133` のもの）: `for` の先頭を読むコードが 2 つあり、片方が `=` を知りません。
  - 通常の式の `for` は、`src/parse_control.rs` の `for_expression`（649 行）が `for_source`（670 行）を呼んで読みます。`for_source` は、`=` の後の `to`・`downto` と、`in` の両方を受け付けます。
  - 本体の文に `do`・`let!` などがあるか、2 つ目以降の最後の文が `return` だと、`implicit_computation_ahead`（`src/parser.rs` の 5520 行）が真になり、本体のすべての文を `computation_statement`（5892 行）が読みます。`Builder { … }` の中の文も同じです。その `For` の分岐（5949〜5958 行）は、パターンの直後に `in` を要求します。

- 同じ原因のほかの形: どれも同じ `E0002` になります。右の列は、`= a to b` を `in a ..= b` に、`= a downto b` を `in a .. -1 ..= b` に書き換えたときの結果です。

| ループのある場所 | 書き換えたとき |
| --- | --- |
| `do! IO.puts "start"` の後ろ | 受理される |
| 無修飾の `do Debug.print $"{total}"` の前 | 受理される |
| `do!` のない `i64 -> i64` の関数で、`return total` の前 | 受理される |
| `unit` を返す関数で、`do! IO.puts "end"` の前の `for i = n downto 1 do` | 受理される |
| `do!` のある本体の `if … then` の中、`do!` のある外側の `for` の本体の中 | 受理される |
| `IO { … }` の中（`do!` がなくても）、`do!` のある `tzroutine { … }` の中 | 受理される |
| `0` で終わるトップレベルのコード（後ろに `do!` がある） | 受理される |
| `do!` で終わるトップレベルのコード | ループが最初の `do!` より前なら `E1018`、後なら `E1005` |
| `let!` のある `Maybe<i64>` の関数 | `E1005` |

`do!` がループ自身の本体の中だけにあり、ループの前後の文に `do!`・`let!`・`do` などがない関数は、今も受理されます（`for i = n downto 1 do` の本体に `do! IO.puts $"{i}"` だけを書いた関数）。`for` のある外側の本体が、通常の式として読まれるためです。

表の最後の 2 行は、`for` を直接実行せずにビルダーの `For` を呼ぶ本体です。`Maybe.For`・`Result.For`・`IO.For` の第 1 引数は配列（`own ['a]`）なので、範囲を渡せません。この拒否は構文解析とは別の理由によるもので、このチケットでは変えません。

- 見つけ方: `do!` のある本体の早期リターンを調べるプログラムの実行で見つけました。モデルは関わらないので、付録はありません。

## 進め方

1. `src/parse_control.rs` の `for_source` を `pub(super)` にし、`src/parser.rs` の `computation_statement` の `For` の分岐で、`self.expect(&TokenKind::In, …)` と `self.expression(0, false)` の 2 行を `self.for_source(&pattern)?` に置き換えます。`for` の先頭の規則が 1 か所になり、`=` の左が識別子でないときの診断（`a for...to loop requires an identifier`）も同じになります。`in` も `=` もないときの文言は `'in' or '=' after the loop pattern` に変わります。
   - 構文木の型と、展開する側は変えません。直接実行する本体では、`src/computation.rs` の `io_direct_block`（838 行の分岐）と `direct_control`（1688 行）が、`source` をそのまま `ExprKind::For` に渡します。型検査（`src/control.rs` の 307 行）は、`for_source` が作る `ExprKind::Range` の `descending` を読むので、`downto` は符号なしの型でも動きます【推定】。
   - `downto` を `.. -1 ..=` に書き換えて実装してはいけません。`for i in 3i8u .. -1 ..= 1i8u do` は、`-1` が `i8u` の範囲外なので `E1009` になります。
   - ビルダーの `For` を呼ぶ本体では、`for i in 1 ..= n do` と同じ `E1005`（`a range is an enumerable expression for 'for...in', not a stored value`）か `E1018` になります【推定】。
   - `computation_statement` の `for` は、`do` の代わりに `{ … }` の本体も受け付けます（`IO { for i in 1 ..= n { … } }` は今も受理されます）。この部分は変えないので、`for i = 1 to n { … }` も同じ場所で受理されるようになります【推定】。

2. 回帰テストを足します。
   - `tests/computations.rs`: 上の表の「受理される」の各形を `analyze_modules` で受理し、`tsuzuri::formatter::format_source` で整形した結果も受理することを確かめる。`let!` のある `Maybe<i64>` の関数は `E1005`、`for (a, b) = 1 to 3 do` は `E0002` になることを確かめる。
   - `tests/fixtures/control/Main.tz` と `tests/control.mjs`: 受け入れ条件の 2 つ目のプログラムの合計の計算を、`do! IO.pure ()` を置いた `export def` として足し、native と wasm32 の `-O0`・`-O3` で値を確かめる。

3. 文書を直します。
   - `guide/language.md` の 41 行の「`for i = a to b do` is E0002 with `do!` / `let!`.」を消す。
   - `docs/language/04-computation-and-concurrency.md` の「操作と展開規則」の表の後に、ビルダーの `For` に展開される `for` では、整数範囲（`a ..= b`、`= a to b`、`= a downto b`）を `values` に書けず `E1005` になることを書き、`node scripts/gen-docs.mjs` を実行する。今は、どこにも書かれていない。
   - `tsuzuri-docs/docs/expressions/computation-expressions.md` の `for pat in xs do C` の行に、同じ注意を足す。`tsuzuri-docs/docs/expressions/loops.md` は、直した後の動作のとおりなので変えない。

## 受け入れ条件

- [x] `Main.tz` を `tsuzuri run` の既定・`-O0`・`--backend fast` で実行すると、`6` を表示する（`tests/computations.rs` の `gc40_counted_loops_in_computation_bodies` で受理・整形・Native/Wasm32 LLVM 生成を検証）。
- [x] 次のプログラムを同じ 3 通りで実行すると、`io 4`、`down 2`、`down 1`、`down 0`、`62` を 1 行ずつ表示する（同等の `gc40_counted_total` を `tests/fixtures/control/Main.tz`・`tests/control.mjs` に追加し、native/WASM `-O0`/`-O3` で `62` を検証）。

```text
def report :: i64 -> IO<unit> = \n -> IO {
    let mut total = 0
    for i = 1 to n do
        if i == 2 then continue
        total = total + i
    do! IO.puts $"io {total}"
}

def main :: unit -> i32 = \() ->
    do! report 3
    let mut total = 0
    for _i = 5 to 1 do
        total = total + 100
    for _i = 254i8u to 255i8u do
        total = total + 1
    for i = 2i8u downto 0i8u do
        for _j = 1 to 2 do
            total = total + 10
        do! IO.puts $"down {i}"
    do! IO.puts $"{total}"
    0
```

- [x] 「同じ原因のほかの形」の表の「受理される」の形を、`to`・`downto` のまま `tsuzuri check` が受理する。ループ自身の本体の中だけに `do!` がある関数も、今と同じように受理する。
- [x] `Main.tz` の 3 行目を `for (a, b) = 1 to 3 do` に変えると、`E0002` の `a for...to loop requires an identifier` になる。
- [x] `Main.tz` の 3 行目を `for i in 1 ..= 3 do` に変えたプログラムが、今と同じように `6` を表示する。
- [x] `tsuzuri guide --topic language` の出力に `is E0002 with` がない（`guide/language.md` から該当文を削除）。
- [ ] `cargo nextest run --locked --test suite_frontend computations:: control::`、`node tests/control.mjs target/debug/tsuzuri`、`node scripts/gen-docs.mjs --check` が通る（`gc40_` 1 件・`tests/control.mjs` 728 ケース通過。`gen-docs.mjs` は統合ブランチで実行）。

## 対象外

- `Maybe`・`Result`・利用者のビルダーの `For` に整数範囲を渡せるようにすること。`For` の型か展開の規則を変える機能の追加である。
- `do!` で終わるトップレベルのコードで、最初の束縛より前の制御文が `E1018` になること。04 章の「ビルダー名を省略した本体」が決めている。

## 実装と検証（2026-12-26）

- 実装:
  - `src/parse_control.rs`: `for_source` を `pub(super)` へ変更。
  - `src/parser.rs`: `computation_statement` の `For` 分岐で `expect(In)`＋`expression` を `self.for_source(&pattern)?` に置換。
  - `guide/language.md`: `for i = a to b do` が `do!` / `let!` で `E0002` になる旨の記述を削除。
  - `tests/computations.rs`: `gc40_counted_loops_in_computation_bodies` を追加（受理形 10 種＋整形後再解析、`Maybe.For` 範囲の `E1005`、非識別子 `for (a, b) = 1 to 3 do` の `E0002`）。
  - `tests/fixtures/control/Main.tz`・`tests/control.mjs`: `gc40_counted_total`（`62`）を追加し、native/WASM `-O0`/`-O3` を検証。
- 検証コマンドと結果:
  - `cargo fmt --all -- --check`: 成功。
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --all-targets -- -D warnings`: 成功（警告 0 件）。
  - `cargo nextest run --locked --profile ci --test suite_frontend -E 'test(gc40_)'`: 1 件通過。
  - `cargo build --locked && node tests/control.mjs target/debug/tsuzuri`: 728 ケース通過（native/WASM `-O0`/`-O3`）。
- 文書:
  - 更新済み（分割章のみ）: `docs/language/04-computation-and-concurrency.md`, `guide/language.md`。
  - 未実施（統合ブランチで実行）: `node scripts/gen-docs.mjs`、`_features/README.md` 台帳更新、`tsuzuri-docs` 同期（対象: `docs/expressions/computation-expressions.md` の `for pat in xs do C` の行）。
