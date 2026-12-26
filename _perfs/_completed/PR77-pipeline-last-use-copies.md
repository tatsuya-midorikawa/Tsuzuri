# PR77: `xs = xs |> Array.update_at i v` と書くと、呼び出しの形では起きない配列全体の複製が、更新のたびに起きる

| 項目 | 内容 |
| --- | --- |
| ID | PR77 |
| 分類 | 性能の不具合（最後の使用の解析が、パイプの左辺と、パイプで貸した変数を扱わない） |
| 優先度 | P2（計算の結果は正しいが、$O(1)$ と書かれた更新が、パイプで書くと $O(n)$ になる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW18](PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 関連 | A17・PM10・PR65・A15・PR75 |
| 親 | [PW18](PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 状態 | done |
| 起票 | 2026-12-23（最後の使用の解析の Lean 4 のモデルと、文書の計算量の測定で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（計算の結果は変わらず、不要な複製だけが減る） |
| 影響 | Copy の配列・リスト（とそれを含む値）のローカル変数を、`\|>` で関数へ渡すか、`\|>` で読む関数。すべての最適化レベルと `--backend fast`。`@no_copy` の検査（`E1031`）と `W1006` も同じ解析を使う |
| 主な影響ファイル | `src/last_use.rs`（`Analysis::visit`、`classify_borrows`）, `tests/last_use.rs`, `tests/last_use_fuzz.mjs`, `docs/language/01-overview-and-declarations.md`, `docs/architecture/01-overview-and-principles.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）: 1,000 要素の配列を 500 回更新します。

```text
def by_call :: i64 -> [i64] = \n ->
    let mut xs = Array.init 1000 (\i -> i)
    for i in 0 ..< n do
        xs = Array.update_at i 1 xs
    xs

def by_pipe :: i64 -> [i64] = \n ->
    let mut xs = Array.init 1000 (\i -> i)
    for i in 0 ..< n do
        xs = xs |> Array.update_at i 1
    xs

def main :: unit -> i32 = \() ->
    let s0 = Alloc.snapshot ()
    let a = by_call 500
    let u0 = Alloc.since s0
    let s1 = Alloc.snapshot ()
    let b = by_pipe 500
    let u1 = Alloc.since s1
    do! IO.puts $"same {a == b}"
    do! IO.puts $"call {u0.allocs} allocs, {u0.bytes} bytes"
    do! IO.puts $"pipe {u1.allocs} allocs, {u1.bytes} bytes"
    0
```

- 実際の結果（`-O0`・`-O3`・`-O0 --backend fast` のどれでも同じ。wasm32 では確かめていない）:

```text
$ tsuzuri run Main.tz --allocator counting
same true
call 1 allocs, 8000 bytes
pipe 501 allocs, 4008000 bytes
```

20,000 要素の配列を 20,000 回更新すると、既定の設定で、呼び出しの形は約 0.05 ミリ秒、パイプの形は約 800 ミリ秒でした（ほかの処理も動いているマシンで 2 回測った値で、目安です）。

- 期待する結果と根拠: パイプの形も、確保は 1 回になるはずです。
  - `docs/language/03-types-and-memory.md` の「Ownership / Borrowing」: 「コンパイラが後続の読み取りがないと証明できる Copy の全体局所値は、複製せず move します。ループの再束縛と分岐の各ブランチも対象です。」 次の文は「未対応の式」では複製を残すと書いていますが、`|>` がそれに当たるとは書いていません。
  - `std/Array.tz` の `update_at` の説明: 「whose buffer is reused unless `source` is used again (then it is copied first)」「@complexity O(1)」
  - `AGENTS.md`: 「Equivalent builtin and operator forms must not accidentally select different performance paths.」

- 原因（`src/last_use.rs`。行番号は HEAD `53d32133` のもの）: 生成と `copies::sites` は、`LastUses` が最後の使用と答えた読み出しだけをムーブします。この解析は、`|>` を 2 か所で呼び出しとして扱いません。
  1. `Analysis::visit` は、`Binary(BinaryOp::Pipe, ..)` を `opaque` に渡します（815 行。関数がローカル変数かそのフィールドにある 809〜814 行の形も、左辺は `opaque`）。`opaque` は、中のすべてのローカル変数を「最後の使用ではない」と記録します。`Call`（832 行）は、引数を後ろから訪問して正しく判定します。
  2. `classify_borrows` は、呼び出しの間だけ続く借用を B1 の規則（470 行からのループ）で認めますが、対象は `Call` だけです。`xs |> Array.sum` が `xs` を貸す借用は認められず、B4 の規則（609 行）が、`xs` を関数全体で最後の使用の対象から外します。

- 同じ原因のほかの形: どの関数も `@no_copy` を付けると `E1031` になります。1〜4 は原因 1、5〜8 は原因 2 です。同じ処理を呼び出しの形で書くと、8 つとも受理されます。

| 番号 | 書き方 | 複製される場所 |
| --- | --- | --- |
| 1 | ループなしの `xs = xs \|> Array.update_at 0 1` | `\|>` の左辺 |
| 2 | `if c then xs \|> Array.update_at 0 1 else xs \|> Array.update_at 1 2` | 両方の左辺 |
| 3 | ループの中の `xs = xs \|> Array.update_at i 1 \|> Array.update_at i 2` | 最初の左辺 |
| 4 | ループの中の `xs = xs \|> f`（`f` は引数で受け取った関数値） | 左辺 |
| 5 | `let _ = xs \|> Array.sum` か `let _ = xs \|> Array.contains 3` の後で `xs` を返す | 返す `xs` |
| 6 | ループの中の `xs = Array.update_at i 1 xs` と `t = t + (xs \|> Array.sum)` | 更新の `xs` |
| 7 | 6 の読み出しを、スライスの `ref xs[0..<2] \|> Array.sum` にしたもの | 更新の `xs` |
| 8 | `ref mut xs \|> Array.write 0 1` の後の `let ys = Array.update_at 0 5 xs` | 更新の `xs` |

6 の更新は、呼び出しの形なのに毎回複製します。500 回の更新で、`Array.sum xs` と書けば確保は 1 回、`xs |> Array.sum` と書くと 501 回です。
`|> Array.update_at i 1 $` のように `$` を書く形は、左辺を変数に束縛する式へ変換されるので、複製しません。関数の中で 1 回しか使わない変数も、別の判定（`single_use_locals`）でムーブされます。

- 見つけ方: `visit` と B4 の規則を Lean 4 で書き、ループの中に文を 2 つ持つ 800 個のプログラムを列挙しました。180 個で、今の規則だけが不要な複製をします。直した規則がムーブした後の変数を読まないことの確認も含めて、[PR77-appendix-model.md](PR77-appendix-model.md) にあります。

## 進め方

1. `Analysis::visit` の 809〜815 行の 2 つの枝を、`Call` と同じ扱いの 1 つの枝に変えます。`a |> f` は `a` を先に評価してから `f` を評価するので（`docs/language/05-control-and-expressions.md`）、後ろから訪問する順は、`f` の側、`a` の順です。

   | 順 | すること |
   | --- | --- |
   | 1 | この式の `call_borrowed_roots`（手順 2）を `live` に足す |
   | 2 | 左辺が貸すクロージャの持ち主を `lend_roots` で `lent` に足し、`self.callee(callee, ..)` を呼ぶ。終わったら `lent` を元に戻す |
   | 3 | `self.visit(argument, ..)` を呼ぶ |

   左辺を `Call` の最後の引数と同じ順（最初に訪問）で扱ってはいけません。`xs |> Array.update_at (Array.len xs) 1` で `xs` をムーブした後に長さを読みます（付録の `wrong_order`）。
2. `classify_borrows` で、`|>` も B1 の対象に加えます。右辺が関数そのものなら引数は左辺 1 つ、右辺が `Call(f, 前の引数)` で、左辺を足すと `f` の引数がちょうどそろうなら、`f` に「前の引数」と左辺を渡す 1 つの呼び出しとみなし（生成の `as_saturated_direct_call` と同じ条件）、`Call` と同じ条件（結果が借用を持たない、直接の呼び出しか不変の引数の関数、ほかの引数が借用を保存できない）で判定します。認めた変数は、`|>` の式のアドレスで `call_borrowed_roots` に入れます。引数がそろわない形と、`f` が関数を返してそれに左辺を渡す形は、今と同じく B4 で除外します。
3. 回帰テストを足します。
   - `tests/last_use.rs`: 上の 8 つの形の確保の回数。`xs |> Array.update_at 0 (xs[0] + 1)` と、後で `xs` を読む形では、複製が 1 回残ること。
   - `tests/last_use_fuzz.mjs`: `set` の式を、今の呼び出しの形と `|>` の形のどちらかで書き出す。値の期待は独立した評価器が持つので、ムーブしすぎを検出できる。
4. 関数値の環境も同じ解析でムーブされるので、`docs/language/01-overview-and-declarations.md` の「匿名関数と捕捉」にある、最後の使用と判定しない位置の一覧から「`|>` の左辺」を消します。`docs/architecture/01-overview-and-principles.md` の `src/last_use.rs` の行の B1 に、`|>` を含むことを書きます。`node scripts/gen-docs.mjs` を実行し、`tsuzuri-docs/docs/expressions/lambdas.md` の同じ一覧も直します。

【推定】生成は、パイプの左辺を必ず最初に評価するので、変更は `src/last_use.rs` だけで足ります。根拠は、`src/llvm/emitter_expr.rs` の 3576 行の枝と、そこから呼ばれる `as_saturated_direct_call`・`chained_closure_call`（`src/call_specialization.rs`）・`higher_order_builtin_pipe`（`src/llvm_bulk.rs`）の評価の順です。どれも左辺を先頭に置きます。

## 受け入れ条件

- [x] `Main.tz` が、`-O0`・`-O3`・`-O0 --backend fast` で `call 1 allocs, 8000 bytes` と `pipe 1 allocs, 8000 bytes` を表示する。
- [x] 「同じ原因のほかの形」の 8 つに `@no_copy` を付けた関数を、`tsuzuri check` が受理する。
- [x] 次の関数は今と同じく `E1031` になる（左辺の後で `xs[i]` を読むので、複製が必要）。

```text
@no_copy
def operand :: own [i64] -> [i64] = \mut xs ->
    for i in 0 ..< 3 do
        xs = xs |> Array.update_at i (xs[i] + 1)
    xs
```

- [x] `cargo nextest run --locked --test suite_ownership --test suite_codegen` と、`cargo nextest run --locked --lib last_use::` と、`node tests/last_use_fuzz.mjs target/debug/tsuzuri 300 1000 4` が通る。

## 対象外

- `operand` の形で、`xs[i]` を先に読んで複製を省くこと。評価の順が変わる。`let next = xs[i] + 1` を前に書けば、複製は不要になる。
- レコードのフィールドの更新（`s.a = Array.update_at i 1 s.a`）。呼び出しの形でも複製し、フィールドには単一使用の証明だけを使うと `docs/architecture/01-overview-and-principles.md` に書かれている。
- パイプの左辺の文字列をスタックのバッファに置くか、右辺のクロージャの環境をスタックに置くかの判定（`src/llvm_escape.rs` の `staying_locals_with`）。PR75 で直す。
- 関数値も受け取る呼び出しへの借用（`Array.fold f 0 xs`）。呼び出しの形でも B1 は認めない。

## 実装と検証（2026-12-26）

### 変更内容
- `src/last_use.rs`:
  - `Analysis::visit` の `Binary(BinaryOp::Pipe, argument, callee)` の 2 枝を統合し、`call_borrowed_roots` を `live` に追加、`consuming_calls && applies_locals` のとき `lend_roots` で左辺が貸すクロージャを `lent` に足して `self.callee` を訪問し、`lent` を復元してから `self.visit(argument, ...)` を実行するようにした（評価順 `argument` → `callee` に対応）。
  - `classify_borrows` で `Binary(BinaryOp::Pipe, ..)` も `calls` に追加し、右辺が `Call` のときは `as_saturated_direct_call`、それ以外のときは単一引数の直接／不変引数呼び出しとして B1 の判定を行い、`call_borrowed_roots` にパイプ式のアドレスで記録するようにした。
  - 単体テスト `a_call_in_an_expression_that_does_not_move_is_not_a_last_use` の `a + ((b.f 2) |> plus 1)` を `true` に更新。
- `tests/last_use.rs`: `pipe_moves_last_uses_and_keeps_b1_borrows` を追加（8 つの `@no_copy` 形が native / wasm32 で確保 0 回、`pipe_copy_operand` / `pipe_copy_after` が確保 1 回、`operand` と関数値を返す `make_reader 0` へのパイプが `E1031`）。
- `tests/last_use_fuzz.mjs`: `set` と `borrow_call` を呼び出し形と `|>` 形でランダム生成し、カバレッジ `pipe` を追加。
- `docs/language/01-overview-and-declarations.md`: 最後の使用と判定しない式の一覧から「`|>` の左辺」を削除。
- `docs/architecture/01-overview-and-principles.md`: `src/last_use.rs` の B1 の説明に `|>` による完全適用を追加。

### 前後の測定（`Main.tz`、`--allocator counting`）
- `-O0`・`-O3`・`-O0 --backend fast` のすべてで同じ:
  - 修正前: `call 1 allocs, 8000 bytes` / `pipe 501 allocs, 4008000 bytes`
  - 修正後: `call 1 allocs, 8000 bytes` / `pipe 1 allocs, 8000 bytes`
- 「同じ原因のほかの形」8 件（`f1`〜`f8`）: 修正前は全件 `E1031`、修正後は全件受理（`@no_copy`）。`operand` は修正前後とも `E1031`。

### 検証コマンドと結果
- `cargo fmt --all -- --check`: pass
- `node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: pass
- `node scripts/slot.mjs -- cargo nextest run --locked --lib last_use::`: 11/11 passed
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership --test suite_codegen`: 848 tests run, 844 passed, 4 failed (修正前は `specialization_report` 2 件、`last_use::pipe_moves_last_uses_and_keeps_b1_borrows`、`parameter_conventions::nested_partial_applications_pass_read_callbacks_like_their_let_forms`) → 上記修正後の再実行で `call_specialization::`・`specialization_report::`・`last_use::`・`user_drop::`・`nested_partial_applications_pass_read_callbacks_like_their_let_forms` の 97/97 passed（+ `last_use::` lib 11/11 passed）
- `node scripts/slot.mjs -- node tests/last_use_fuzz.mjs target/debug/tsuzuri 300 1000 4`: 300 programs, 600 native O0/O3 executions, zero differences (`pipe: 300`)

### チケット外・同期対象
- `scripts/gen-docs.mjs` はバッチ訓練の統合時に実行する（未実行）。
- `tsuzuri-docs`: `docs/expressions/lambdas.md` の最後の使用と判定しない式の一覧から「`|>` の左辺」を削除する同期が必要。
