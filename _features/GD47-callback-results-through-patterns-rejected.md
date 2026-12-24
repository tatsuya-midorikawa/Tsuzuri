# GD47: `Mutex.with_lock`・`OnceValue.get`・`Parallel.map` などのコールバックがパターンを使うと、値のコピーだけを捕捉した関数を返しても `E1013` になる

| 項目 | 内容 |
| --- | --- |
| ID | GD47 |
| 分類 | 不具合（借用検査の誤った拒否。「結果が借用を持たない」と証明する関数に、`match` の規則がない） |
| 優先度 | P3（関数を含む値を返すコールバックだけで起きる。拒否されるだけで、仮引数に名前を付けるか、名前ごとに `match` を分ければ避けられる） |
| 規模 | S |
| 依存 | GD69 |
| 後続 | [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 関連 | A28・B11・F10・TZ06 |
| 親 | [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 状態 | todo |
| 起票 | 2026-12-23（仕様の文をコールバックの書き方を変えて確かめて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜3 の修正は、GD69 の修正と一緒に、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様が受理すると決めた形を受理する修正で、言語の意味も文書の約束も変えない） |
| 影響 | 借用検査。`Mutex.with_lock`・`RwMutex.with_read`・`RwMutex.with_write`・`Cond.wait_with`・`OnceValue.get`・`Parallel.map`・`Parallel.init`・`Routine.scope` のコールバックと、参照を含む型を返す関数の呼び出し。ターゲットと最適化レベルによらず同じ |
| 主な影響ファイル | `src/ownership.rs`（`closed`・`all_early_returns_closed`）, `tests/sync_types.rs`, `tests/ownership.rs`, `tests/fixtures/sync_types/Main.tz` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def main :: unit -> i32 = \() ->
    let cell: OnceValue<i64 -> i64> = OnceValue.create ()
    let step = 3i64
    let add = OnceValue.get (ref cell) (\() -> (\x -> x + step))
    let lines = Parallel.map (\(a, b) -> (\x -> a * x + b)) (ref [(3i64, 4i64), (5i64, 6i64)])
    do! IO.puts $"{(deref add) 4} {(lines[0]) 5}"
    0
```

- 実際の結果: 4 行目が拒否され、終了コード 1 になります。4 行目を直しても、5 行目が `5:30: error[E1013]: parallel callback results must be proven free of borrowed environments` になります。

```text
$ tsuzuri run Main.tz
./Main.tz:4:40: error[E1013]: OnceValue.get initializers must return values proven free of borrowed environments: the cell keeps the value after the borrowed data is gone; return an owned value, or a function that captures a copy
```

- 期待する結果と根拠: `7 19` を出力するはずです。4 行目の `\()` を `\_unit` に、5 行目を「`a` と `b` を別々の `match` で取り出すコールバック」に変えると、既定・`-O0`・`-O3`・`--backend fast` のどれでも `7 19` を出力します。
  - `docs/language/05-control-and-expressions.md` の「Atomic / Mutex」は、`Mutex.with_lock` の結果を「値のコピーを捕捉した関数のように証明できる結果は通ります。」と決めています。「同期の型（TZ06）」は、`OnceValue.get`・`RwMutex`・`Cond` を同じ規則にしています。
  - `docs/language/04-computation-and-concurrency.md` の「並列区間と寿命」は、「関数値は、その環境に借用が含まれていないことが静的に証明できる場合に限り、」`Routine.scope`・`Parallel.*` の結果にできるとしています。
  - 捕捉されるのは `i64` のコピーだけです。どの節も、パターンを制限に挙げていません。診断が勧める「a function that captures a copy」は、このプログラムそのものです。

- 原因（行番号は HEAD `53d32133` のもの）: コールバックの結果が借用を持たないことは、`src/ownership.rs` の `closed`（1772〜1843 行）が、本体の式の種類ごとに証明します。`if`・ブロック・ラムダ・呼び出しなどの規則はありますが、`E::Match` の規則はなく、最後の `_ => false`（1841 行）で「証明できない」になります。名前でない仮引数（`()`・`_`・`(u: unit)`・`(a, b)`）と `let (a, b) = …` は、残りの本体の全体を包む `match` になる（仮引数は `src/parse_control.rs` の 796〜815 行）ので、本体が何であっても証明できません。

- 同じ原因のほかの形（どれも `E1013`）:
  - `OnceValue.get`: `\_ -> …`、`\(u: unit) -> …`、`def make :: unit -> (i64 -> i64) = \() -> (\x -> x + 1)` を渡す `make`。
  - `Mutex.with_lock`・`RwMutex.with_read`・`RwMutex.with_write`・`Cond.wait_with`: `\pair -> { let (a, b) = deref pair; \x -> a * x + b }`。タプルの要素はパターンでしか読めないので、ロック中のタプルを読む一番短い書き方が拒否されます。
  - `Parallel.init`・`Routine.scope`: `\i -> match i with | 2 -> (\x -> x + 1) | n -> (\x -> x + n)`。`if i == 2 then (\x -> x + 1) else (\x -> x + i)` は受理されます。
  - 同じ関数に規則がないほかの式: ロック中の `i64` を `v` として、`try { let k = @checked (a + 1i64); \x -> x + k } with | e -> e`（`a` は `deref v` のコピー）と、`deref v |> adder`（`def adder :: i64 -> (i64 -> i64) = \k -> (\x -> x + k)`）。`adder (deref v)` は受理されます。
  - パターンを使うほかの書き方: `if let Some k = m then … else …`、`let Some k = deref v else return (\x -> x)`、レコードのパターン `\Line { a, b } -> …`、`step |?> (\k -> (\x -> x + k))`（結果は `Maybe` の中の関数）。`if n > 5 then (\i -> i) else return (\i -> i + n)` のように、枝が値の代わりに `return` で抜ける形も同じです。
  - 普通の関数の呼び出し: `def none :: ref string -> Maybe<ref string> = \s -> match s.length with | 0 -> None | _ -> None` の結果が生きている間に、引数の変数を書き換えると `E1014` になります。`if` で書いた関数では受理されます。

- 見つけ方: 値のコピーだけを捕捉した関数を返すコールバックを、受け取る関数と、値の取り出し方（名前、`()`、`_`、型注釈、`let` のパターン、`match`、`if`）を変えて並べ、判定を比べました。判定は式の種類だけで決まるので、モデルの付録は付けていません。

## 進め方

1. `closed` に、次の 4 つの規則を足します。
   - `E::Match`: すべてのアームの本体が閉じている（借用を持たないと証明できる）とき、閉じている。パターンが束縛する名前（`PatternAlternative` の `steps` の `Bind` と `bindings`）は、束縛する式そのものを `closed` で調べた結果を `locals` に入れる。式が使う対象の変数（`TypedMatch` の `local`）には、対象の式を調べた結果を入れる。複数の選択肢が同じ名前を束縛するときは、すべてで閉じているときだけ閉じている。ガードの値は結果に入らないので見ない。
   - `E::Try`: 本体とハンドラーが、どちらも閉じている。
   - `E::Return`: 閉じている（値を返さずに関数を抜ける）。抜ける値は、`all_early_returns_closed` が調べる。
   - パイプ `x |> f`: 関数呼び出し `f x` と同じ規則にする。
2. 名前の規則を「対象の式が閉じていれば、束縛する名前も閉じている」に縮めてはいけません。対象の型が借用を持たなくても、名前は対象の一部への借用になります。次の `rest` は、ロック中の配列 `deref v` の残りへの参照（`ref [i64]`）です。縮めた規則を試したコンパイラは、このプログラムを受理し、`f 1` は不定の値を返して、AddressSanitizer が `heap-use-after-free` を報告しました。束縛する式を調べる規則では、`E1013` のままです。

```text
export def f :: i64 -> i64 = \n ->
    let m = RwMutex.create (Array.init 100 (\i -> i + n))
    let g = RwMutex.with_read (ref m) (\v -> match deref v with | [_, ..rest] -> (\i -> rest[i]) | _ -> (\_i -> 0i64))
    RwMutex.with_write (ref m) (\v -> deref v = [7i64])
    g 1

def main :: unit -> i32 = \() -> 0
```

   ロック中の `((i64 -> i64) * i64)` を `(f, n)` で取り出した `f` も、それ自身が借用を捕捉しているかもしれないので、閉じていません。非 Copy の要素を参照越しに束縛した名前は、捕捉すると、今と同じく先に `E1012` になります。
3. `all_early_returns_closed`（1844 行）も、`match` の中では同じ名前を `locals` に加えます。
4. GD69 を先に直します。コールバックの証明（`callback_returns_closed`、`src/ownership/checker_body.rs` の 25〜76 行）は、今は途中の `return` の値を見ません。`RwMutex.with_read` に渡す `\v -> { if v.length > 0 then return (\i -> v[i]); \i -> i }` は、今も誤って受理されます。パターンを含む同じ形は、`match` の規則がないために拒否されているだけなので、手順 1 だけを入れると受理されるようになります。
5. `tests/sync_types.rs` に受理される形と拒否される形を、`tests/fixtures/sync_types/Main.tz` に値を確かめる形を、`tests/ownership.rs` に `none` の形を足します。`a_once_value_keeps_no_borrow_in_its_cell` の拒否される例は、今は `\()` だけでも拒否されるので、借用の捕捉を確かめていません。`\_unit` の例を足します。

## 受け入れ条件

- [ ] `Main.tz` が、既定・`-O0`・`-O3`・`--backend fast` で `7 19` を出力し、終了コード 0 になる。
- [ ] 「同じ原因のほかの形」がすべて受理され、名前付きの仮引数や `if` で書いた形と同じ値になる。
- [ ] `RwMutex.with_read` に渡す次のコールバックは、`E1013` のまま（`v` は `ref [i64]`、`p` は `ref ((i64 -> i64) * i64)`）: `\v -> match v.length with | 0 -> (\_i -> 0i64) | _ -> (\i -> v[i])`、`\v -> { let (r, n) = (ref v[0], 1i64); \i -> deref r + n + i }`、`\v -> { let (a, b) = (1i64, 2i64); if a == 1 then return (\i -> v[i]); \i -> i + b }`、`\p -> { let (f, n) = deref p; \i -> f i + n }`。
- [ ] 手順 2 のプログラムと、`deref v |> head`（`def head :: ref [i64] -> (i64 -> i64) = \xs -> (\i -> xs[i])`）、`\v -> try { let k = @checked (v.length + 1i64); \i -> v[i] + k } with | e -> e`、`if n > 5 then (\i -> i) else return (\i -> v[i])` を返す `RwMutex.with_read` のコールバックは、`E1013` のまま。
- [ ] 外の配列の借用 `view` を捕捉する `OnceValue.get (ref cell) (\() -> \x -> x + view[0])` は、`E1013` のまま。
- [ ] `cargo nextest run --locked --workspace` が通る。

## 対象外

- `let mut` の変数に入れた関数を返す形（`{ let mut h = (\x -> x + k); h }`）。変数は後から書き換えられるので、今と同じく証明しない。
- `Mutex.with_lock` を包むジェネリックな関数（F10 の「既知の限界」）。
