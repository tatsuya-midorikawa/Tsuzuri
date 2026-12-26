# GD43: 参照を返すパイプを `ref T` の引数に書くと `E1003`、パイプの右辺に文字列リテラルやラムダを渡すと `E1013` になり、同じ意味の関数呼び出しと違って拒否される

| 項目 | 内容 |
| --- | --- |
| ID | GD43 |
| 分類 | 不具合（誤った拒否。A: パイプを実引数にしたときの型の決め方、B: パイプの段が一時値を貸す条件） |
| 優先度 | P2（`String.len (rows \|> Array.at 1)` や `words \|> String.join ", "` のように、標準ライブラリをパイプで使う普通のコードで起きる。拒否されるだけで、呼び出しの形か `let` で避けられる） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW18](../../_perfs/_completed/PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 関連 | A27・A48・A57・D11・GA51 |
| 親 | [PW18](../../_perfs/_completed/PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 状態 | done |
| 起票 | 2026-12-23（呼び出しの形を列挙して作ったプログラムを、関数呼び出し・パイプ・合成の間で比べて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 と 2 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。パイプの段 `x \|> f a` を、実引数の検査と一時値の貸し出しでは `f a x` と同じに扱う |
| 影響 | 型検査（A）と、一時値の貸し出しの判定（B）。ターゲットと最適化レベルによらず同じ |
| 主な影響ファイル | `src/check/checker_expr.rs`（`argument_with_pending`・`pipe_left_first`・`pipe_right_first`・`finish_binary_with_soft`）, `src/constants.rs`（`temporary_borrows`）, `docs/language/03-types-and-memory.md`, `docs/language/05-control-and-expressions.md`, `docs/architecture/02-build-cache-and-platform.md`, `tests/parameter_conventions.rs`, `tests/currying.rs`, `tests/anonymous_unions.rs` |
| 再現 | 「現状」を参照 |

## 現状

どちらの根拠も、`docs/language/05-control-and-expressions.md` の「式と評価順序」の「パイプライン演算子 `a |> f` は、まず左辺 `a` を評価した後に右辺 `f` を評価し、関数 `f` に対して単一の引数として `a` を適用します」と、`tsuzuri-docs` の「標準ライブラリの設計規約と引数の順序」の「パイプライン `x |> M.f a`（`M.f a x` と等価）および部分適用による関数合成 `M.f a >> M.g b` がすべてのモジュールで統一的に機能します。」です。

### A. 参照を返すパイプを `ref T` の引数に書く

- 再現プログラム（`Main.tz`）:

```text
def main :: unit -> i32 = \() ->
    let rows = ["one", "three"]
    let called = String.len (Array.at 1 rows)
    let piped = String.len (rows |> Array.at 1)
    do! IO.puts $"{called} {piped}"
    0
```

- 実際の結果: 3 行目は受理され、同じ意味の 4 行目が `./Main.tz:4:28: error[E1003]: expected string, found ref string` になります（終了コード 1）。`String.len` の仮引数は `ref string` で、パイプの型もちょうど `ref string` です。
- 期待する結果と根拠: `5 5` を出力するはずです。4 行目を `rows |> Array.at 1 |> String.len` に変えると、既定・`-O0`・`-O3`・`--backend fast` のどれでも `5 5` を出力します。`docs/language/03-types-and-memory.md` の「呼び出し引数の暗黙の借用」にも、「関数から返却された参照をさらに再借用したり逆参照したりすることも可能です。」とあります。
- 原因（行番号は HEAD `53d32133` のもの）: `src/check/checker_expr.rs` の `argument_with_pending`（5901〜5906 行）は、仮引数が `ref T` のとき、パイプを含むすべての二項演算を `temporary_argument`（6171 行）へ渡します。この関数は、式を「型が `T` の一時値」として検査するので、`ref T` を返すパイプは型が合いません。関数呼び出しは `call_expression` が、`if`・`match`・ブロック・`|?>` は `place_argument` が、参照のまま受け取ります。GA51 は、同じ条件から `ref mut T` の仮引数のパイプだけを除きました。
- 同じ原因のほかの形: `ref T` を返す利用者の関数、2 つ目以降の引数、`@checked (…)` の中。`Debug.print (rows |> Array.at 1)` は `E1005: no instance for Display<ref string>` になります。`let` で束縛した値、`(rows |> Array.at 1).length`、`ref (rows |> Array.at 1)` は、今も受理されます。

### B. パイプの右辺が一時値を貸す

- 再現プログラム（`Main.tz`）:

```text
def total :: (i64 -> i64) -> ref [i64] -> i64 = \f xs ->
    Array.fold (\sum x -> sum + f x) 0 xs

def main :: unit -> i32 = \() ->
    let words = ["red", "green"]
    let joined = words |> String.join ", "
    let doubled = [1, 2, 3] |> total (\x -> x * 2)
    do! IO.puts $"{joined} {doubled}"
    0
```

- 実際の結果: `./Main.tz:6:39: error[E1013]: borrow requires a local place; bind the temporary with 'let' first`（終了コード 1）。6 行目を直しても、7 行目が同じ誤りになります。
- 期待する結果と根拠: `red, green 12` を出力するはずです。2 行を `String.join ", " words` と `total (\x -> x * 2) [1, 2, 3]` に変えると、上の 4 つの経路のどれでもこの値を出力します。一時値について、「呼び出し引数の暗黙の借用」は「名前の付いていない一時値も `ref T` の仮引数（既定の読み取り引数を含む）へ渡せます。」とし、続く例外の一覧（クラスのメソッド、関数値、結果の型が決まらない呼び出し）に、パイプは出てきません。
- 原因: `src/constants.rs` の `temporary_borrows`（877 行）は、関数がすべての引数を一度に受け取る呼び出しだけに一時値を貸します（`single_stage`、938〜960 行）。パイプの右辺 `String.join ", "` は、引数が 1 つ足りない部分適用として先に検査されるので、条件を満たしません。後の段階は、同じパイプを完全な呼び出しとして扱います（`src/call_specialization.rs` の `as_saturated_direct_call`）。
- 同じ原因のほかの形: `text |> String.find "x"`、`String.split`・`String.contains`・`String.replace` のリテラル、計算した文字列 `rows |> String.join (str 1)`、`|?> String.join ", "`、クラスのメソッド、名前付きの関数を渡す `xs |> total double`、共用体への暗黙の変換 `5 |> three w`（`w : i64 | [i64]`、`three :: (f64 | i64 | [i64]) -> i64 -> i64`）。`Array.map` などの組み込みのコールバック、`let` で束縛した区切り、`words |> String.join ", " $`、`ref (", ")` は、今も受理されます。

### 見つけ方

貸した一時値の参照を結果に持つ呼び出しを列挙し、関数呼び出し・パイプ・合成の 3 つの形で書いて、判定と値を比べました。960 個のうち 45 個だけが拒否され、すべてパイプを実引数にした形です。40 個は A の `E1003`、5 個は右辺が `\r -> r` の `E1012`（「対象外」）です。B は、A を別の担当が確かめる途中で見つけました。原因は型検査と判定の条件そのものなので、モデルの付録は付けていません。

## 決定事項

- **D1**（既定案）: パイプの段 `x |> f a` を、実引数の検査と一時値の貸し出しでは、`f a x` と同じに扱う（評価の順は、今と同じく `x` が先）。右辺が既知の関数・組み込み・クラスのメソッドの呼び出しで、引数がちょうど 1 つ足りないときだけに限る。部分適用 `let g = String.join ", "` と合成 `String.join ", " >> String.len` は、一時値より長く生存する関数値になるので、`E1013` のままにする。
  - この案では、`ref 'a` の仮引数の `'a` を `ref string` とみなすことで今だけ受理される形（`first :: ref 'a -> ref ['a] -> i64` への `first (rows |> Array.at 1) refs`。`refs` は `ref [ref string]`）が、関数呼び出しの形と同じ `E1003` になる。代わりに、`first (rows |> Array.at 1) rows` と `Debug.print (rows |> Array.at 1)` が受理される。
  - 採らない案: A だけを直し、B は「パイプの右辺には一時値を貸せない」と仕様と `tsuzuri-docs` に書く。D-59 の「対象は最後の引数」はパイプで書くための順序なので、リテラルを渡すたびに `let` が要る制限を残すより、受理する方が一貫する。

## 進め方

1. A: `argument_with_pending` で、仮引数が `ref T` のパイプを専用の関数に渡します。`pipe_left_first` と `pipe_right_first`（14902 行・14939 行）は、右辺を検査した後で結果の型を `expected` と単一化します（`self.same(&result, expected, span)`）。この時点で結果が参照型 `ref U` に決まっていて、`T` が参照型に決まっていなければ、`T` と単一化せず、最後に `coerce_argument` へ渡して再借用します。それ以外は、今と同じく `T` と単一化します。
   - パイプを `place_argument` へ渡すだけの修正は使えません。`twice ("21" |> Parse.parse |> Maybe.get)`（`twice :: ref i64 -> i64`）は、`T` が渡るので今は受理されて 42 になりますが、`place_argument` を通るブロックの形は `E1005: no instance for Parse<ref i64>` です。
2. B: `finish_binary_with_soft`（2360 行）で、右辺が D1 の条件に合い、その引数に場所でない値の共有借用があるときだけ、`{ let $p = x; f a $p }` と同じ型付きの式を作り、中の完全な呼び出しに `temporary_borrows` を使います。`x` が場所の借用のときは、値をムーブせず、その借用を `$p` に束縛します。`$` を使う段と同じ形なので、後の段階は変えません。
   - 結果が一時値を借用しうる呼び出し（`text |> either "ab"`。`either :: ref string -> ref string -> ref string`）は、`temporary_borrows` の今の判定で `E1013` のままになります。
   - 条件に合わない段は、今の `Binary(Pipe, …)` のままにし、生成コードを変えません（A57 の約束）。
   - クラスのメソッドの引数の数は、宣言ではなく、型から決まる instance の実装の仮引数で数えます。最初の段階を先に実行する実装には、呼び出しの形でも一時値を貸せないからです。
   - `$p` は、コンパイラが作る局所値です。GD70 は、`$` の段が作る局所値で検査が抜ける不具合なので、`Mutex.with_lock` のように「完全な呼び出しで直接書く」ことを求める組み込みは、この書き換えの後も `E1013` になることをテストで確かめます。
3. テスト: A の形を `tests/parameter_conventions.rs` に、B の形と評価の順（左辺、右辺の引数、呼び出しの順に副作用が起きる）を `tests/currying.rs` に足します。`tests/anonymous_unions.rs` の `a_converted_local_borrowed_beyond_the_call_names_the_conversion` は、`5 |> three w` が `E1013` になることを確かめているので、この例だけを受理される側へ移します（`let g = three w` の 2 つの例は `E1013` のまま）。
4. 文書: 「式と評価順序」と「呼び出し引数の暗黙の借用」に D1 の規則を、`docs/architecture/02-build-cache-and-platform.md` の「定数」の「単一段階の完全適用であること」に、パイプで完成する呼び出しを足します。`tsuzuri-docs` の規約のページには、部分適用と合成に渡す一時値は `let` で束縛することを足します。

## 受け入れ条件

- [x] A の `Main.tz` が、既定・`-O0`・`-O3`・`--backend fast` で `5 5` を出力する。`Debug.print (rows |> Array.at 1)` と、2 つの引数がどちらも参照を返すパイプの呼び出しが、関数呼び出しの形と同じ結果になる。
- [x] `twice ("21" |> Parse.parse |> Maybe.get)` は 42 のまま。`xs |> Array.map (\_x -> 1)` を `ref [i32]` の引数に書く形も受理されたまま。
- [x] B の `Main.tz` が、同じ 4 つの経路で `red, green 12` を出力する。B の「同じ原因のほかの形」がすべて受理され、関数呼び出しの形と同じ値になる（native と wasm32 の `-O0`・`-O3`）。
- [x] `5 |> three w` が、`three w 5` と同じく受理されて 5 になる。`tests/anonymous_unions.rs` のほかの例は変わらない。
- [x] `let g = String.join ", "`、`String.join ", " >> String.len`、`(text |> either "ab").length` は `E1013` のまま。
- [x] `tests/fixtures/conventions` と `tests/fixtures/array_fsharp` の `tsuzuri build --emit llvm` の出力が、`-O0` と `-O3` で、修正の前と 1 バイトも変わらない。

## 対象外

- 関数値（`let` で束縛したラムダなど）を右辺に置くパイプで、一時値を貸すこと。関数値は、呼び出しの形でも、引数が 1 個のときしか一時値を貸せない（「呼び出し引数の暗黙の借用」）。
- 右辺が、引数をそのまま返すラムダのパイプ（`String.len ((ref s) |> (\r -> r))`）。結果の型が左辺を渡すまで決まらないので、手順 1 の条件に合わず、今と同じく `E1012: cannot move a non-Copy value out of a reference` になる。左辺の型を先に渡す修正を試すと、今は受理される `twice ((ref n) |> (\x -> x + 1))` が `E1003` になった。`String.len (ref s)` か、`let` で束縛した形で避けられる。

## 実装と検証（2026-12-25）

- 実装（D-75 承認の D1）:
  - A: `src/check/checker_expr.rs` に `pipe_argument` と `binary_pipe_expression` を追加し、`argument_with_pending` で仮引数が `ref T` のパイプを `pipe_argument` へ渡した。`pipe_left_first` / `pipe_right_first` と `binary_pipe_expression` で、結果が参照型かつ期待型 `T` が参照型でないときだけ `T` との単一化を省略し、`coerce_argument` で再借用する。
  - B: `finish_binary_with_soft` に `pipe_needs_call_rewrite` を追加し、右辺が既知の関数・組み込み・クラスメソッド（型から決まる instance の実装の仮引数数）で引数がちょうど 1 個足りず、右辺の引数に（静的定数以外の）非プレースの共有借用があるときだけ `{ let $pipe.N = ...; f a ... }` に書き換えて `temporary_borrows` を適用する。左辺がプレースの共有借用なら借用を束縛し、非プレースなら値を束縛して再借用する。
  - `docs/language/03-types-and-memory.md`、`docs/language/05-control-and-expressions.md`、`docs/architecture/02-build-cache-and-platform.md` を更新。
  - `tests/parameter_conventions.rs`、`tests/currying.rs`、`tests/anonymous_unions.rs` を更新（`5 |> three w` を受理側へ移動、`Mutex.with_lock` が `E1013` のままであることも確認）。
- 検証:
  - `cargo fmt --all -- --check` 通過、`cargo clippy --locked --workspace --lib --bins -- -D warnings` 通過。
  - `cargo test --locked --test suite_ownership parameter_conventions::gd43`（1 passed）。
  - `cargo test --locked --test suite_frontend currying::gd43`（1 passed）。
  - `cargo test --locked --test suite_types anonymous_unions::a_converted_local_borrowed_beyond_the_call_names_the_conversion`（1 passed）。
  - 再現 A（`5 5`）・再現 B（`red, green 12`）を既定・`-O0`・`-O3`・`--backend fast` で確認。
  - `tests/fixtures/conventions` と `tests/fixtures/array_fsharp` の `--emit llvm`（`-O0`・`-O3`）が修正前後でバイト一致。
- 注記: `tsuzuri-docs` の規約ページ（部分適用と合成に渡す一時値は `let` で束縛する旨）は別リポジトリのため同期対象として記録。`gen-docs.mjs` と全ワークスペース nextest はトレイン統合時に実行。
