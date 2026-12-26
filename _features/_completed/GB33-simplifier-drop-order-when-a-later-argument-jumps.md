# GB33: 後ろの引数の中で `return` などで抜けると、既定の最適化で、評価を終えた引数の解放の順が変わる

| 項目 | 内容 |
| --- | --- |
| ID | GB33 |
| 分類 | 不具合（値の解放の順。呼び出しをブロックへ展開する条件の漏れ） |
| 優先度 | P2（`Drop` の本体が動く順が最適化レベルによって変わる。二重解放も解放の漏れもなく、起きるのは、`Drop` の要る引数の後ろの引数の中で `return`・`break`・`continue`・受け止められる例外で抜けるときに限る） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW18](../../_perfs/_completed/PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 関連 | PR70・PR64・GA70 |
| 親 | [PW18](../../_perfs/_completed/PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様に書いてある解放の順に戻す修正で、言語の意味も文書の約束も変えない） |
| 影響 | 型付き AST の簡約（PR70）が動く `-O1`〜`-O3`（既定を含む）の `run`・`build`。native と wasm32 の両方。`-O0`・`-Os`・`-Oz` と `--backend fast` は正しい |
| 主な影響ファイル | `src/llvm_simplify.rs`（`inline_call`）, `tests/fixtures/simplify/Main.tz`, `tests/features.mjs`, `tests/simplify.rs`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

簡約器は、短い関数の呼び出しを、引数を `let` で束縛したブロックへ展開します。展開すると、引数の解放は「呼び出しの一時値の解放」から「ブロックの変数の解放」に変わります。解放の順が変わる呼び出しは展開しない決まりですが、後ろの引数の中でジャンプする呼び出しが、その条件から漏れています。
一時値を 2 つ以上貸す呼び出しが、正常に終わったときの解放の順を逆にする誤りは、GA70 の経路 4 が扱います。GA70 の修正を当てたソースの複製でも、下のプログラムと表の形の順は変わりませんでした。

- 再現プログラム（`Main.tz`）:

```text
record Part { id: i64 }
instance Drop<Part> { fn drop part = Debug.print $"release {part.id}" }

def join :: own Part -> i64 -> i64 = \part n -> part.id + n

def total :: i64 -> i64 = \limit ->
    let measure = \(part: Part) (n: i64) -> part.id * n
    join (Part { id: 1 }) (measure (Part { id: 2 }) ({ if limit > 10 then return 0; 3 }))

def main :: unit -> i32 = \() ->
    Debug.print (total 11)
    0
```

- 実際の結果: 既定・`-O1`〜`-O3` は `release 1`、`release 2`、`0` の順、`-O0`・`-O0 --backend fast`・`TSUZURI_SIMPLIFY=off` は `release 2`、`release 1`、`0` の順（正しい）に表示します。

- 期待する結果と根拠: 後に作った 2 が先に解放されるはずです。
  - `docs/language/05-control-and-expressions.md` の「for / while」: 「順序は、まだ解放していない式の一時値（評価を終えた引数など）を作った逆の順に解放し、次に抜けるスコープの変数を内側から束縛の逆順に解放します」
  - 同じ章の「早期リターン（`return`）」: 「評価途中の未解放一時値を生成の逆順に解放し、続いて現在の関数フレーム内の全活性スコープ（…）の未移動所有値およびユーザー定義 `Drop` を宣言の逆順（LIFO）に 1 回だけ解放してから関数を終了します」

- 原因: 展開した呼び出しでは、評価を終えた引数（上の `Part { id: 2 }`）が、一時値ではなくブロックの変数になります。ジャンプのときの解放（`src/llvm/emitter_expr.rs` の `drop_on_jump`、7506〜7544 行）は、一時値をすべて解放してから、スコープの変数を内側から解放します。そのため、外側の呼び出しの一時値（`Part { id: 1 }`）が先に解放されます。引数の中のブロックが自分の変数を持つときは、その変数が、評価を終えた引数より先に解放されます。`inline_call` は、引数の中にジャンプがあるかどうかを調べません。
  展開しない呼び出しの同じ誤りは PR64 が直しました。展開した束縛には、PR64 が足した印（`Owned::staged`）が付きません。

- 同じ原因のほかの形: `token 1` と `token 2` は、`Drop` で自分の番号を記録する値を作ります。`measure` は上のプログラムと同じラムダです。どれも native と wasm32 の両方で起きます。

| 式 | 正しい順 | `-O1`〜`-O3` の順 |
| --- | --- | --- |
| `measure (token 1) ({ let held = token 2; if n > 0 then return 0; held.digit })` | 1、2 | 2、1 |
| 上の式の `return 0` を、ループの中の `break` か `continue` にする | 1、2 | 2、1 |
| `try measure (token 1) ({ let held = token 2; @checked n + held.digit }) with \| e -> e` で、足し算があふれる | 1、2 | 2、1 |
| 関数値を受け取る関数 `weigh :: (i64 -> i64) -> ref Token -> i64 -> i64`（`own Token` でも同じ）を、`weigh (\d -> d + n) (token 1) ({ let held = token 2; if n > 0 then return 0; held.digit })` で呼ぶ | 1、2 | 2、1 |
| `(token 1, measure (token 2) ({ if n > 0 then return 0; 3 }))`、レコードのフィールド | 2、1 | 1、2 |
| 右辺の先頭のブロックの中でジャンプするパイプ `token 1 \|> ({ let k = { let held = token 2; if n > 0 then return 0; held.digit }; \(t: Token) -> t.digit + k })` | 1、2 | 2、1 |
| 関数を返す関数 `def pick :: i64 -> (Token -> i64) = \k -> { let j = k + 1; \(t: Token) -> t.digit + j }` へのパイプ `token 1 \|> pick ({ let held = token 2; if n > 0 then return 0; held.digit })` | 1、2 | 2、1 |

  最後の 2 つでは、パイプの左辺が、`inline_call` より前に別の場所でブロックの変数になります。右辺の先頭のブロックの `let` を呼び出しの外へ移すとき（`stage_piped_before_hoist`、2542〜2626 行）と、関数を返す関数へ渡すとき（`apply_known_call`、2340〜2363 行）です。

### 見つけ方

引数の中でジャンプする手書きの 11 個の形のうち、10 個で順が変わりました。パイプの 2 つの形は、修正を試したときに、`inline_call` だけを直したコンパイラに残っていたものです。
順が変わる最小のモデルと、ジャンプする引数より前に解放の要る引数がなければ順が変わらないことの証明は、[GB33-appendix-model.md](GB33-appendix-model.md) にあります。

## 進め方

1. 引数を評価の順に束縛するループの先頭（3091 行の `let arg = …` の直後）で、解放の要る束縛が既にあり、その引数の中のジャンプが引数の外へ出うるなら、展開をやめます（`None` を返す）。
   - `return`・`break`・`continue` は、`FunctionEmitter::expr_contains_jump`（`src/llvm/emitter_expr.rs`、2626 行）で調べます。引数の中で閉じたループの `break` と、引数の中の `try` も数えますが、展開を 1 つ見送るだけです。
   - `try` が受け止める例外は、呼び出しが `try` の中にあり（`state.caught`）、引数に `@checked` の演算があるとき（`raises`）です。この 2 つは GB31 が足します。先にこのチケットを直すときは、ここで足します。
   - パイプは、`rewrite_pipe`（2187 行）でも調べます。左辺の型に解放が要り、右辺（先頭の式と、パイプより前に書いた引数）の中のジャンプが同じ 2 つの判定で外へ出うるなら、呼び先が分かっていても書き換えず、元のパイプのまま残します。`inline_call` の判定だけでは、上の表の最後の 2 つの形が残ります。

2. 回帰テストを足します。
   - `tests/fixtures/simplify/Main.tz` と `tests/features.mjs` の `simplify`: `tests/fixtures/slot_forwarding/Main.tz` の `Token`（解放されるときに、自分の数字を `Arc<Atomic<i64>>` のログの末尾に書く）を使い、表の各形を `export def` にする。返すログは、正しい順が「1、2」の形で `12`、「2、1」の形で `21` になる。native と wasm32 の `-O0`・`-O3` で実行される。
   - `tests/simplify.rs`: `measure (Part { id: 2 }) (limit + 3)` は展開されて IR に `@tz.fn.$lambda.` の呼び出しがなく、後ろの引数に `return` を含む呼び出しは残ることを確かめる。

3. `docs/architecture/04-ownership-and-lowering.md` の簡約の規則 A〜F にある「`needs_drop` な複数引数のパイプや kind-6-before-kind-5 の解放順変化」に、この条件（解放の要る引数より後ろの、ジャンプを含む引数と、右辺にジャンプを含むパイプ）を足し、`node scripts/gen-docs.mjs` を実行します。言語仕様は変えません。

4. 展開されなくなる呼び出しは少数です。この修正と GA70 の経路 4 の修正を（同じファイルを直す GB31・GB34・GB45 の修正と一緒に）当て、`benchmarks/`・`examples/`・`tests/fixtures/` の `Main.tz` のうち `-O3 --emit llvm` でビルドできる 249 個の IR を比べると、変わったのは 2 個だけで、どちらも一時値を 2 つ貸す呼び出しが残る形（GA70 の経路 4）でした。
   GA70 も `inline_call` の展開をやめる条件を変えるので、1 つずつマージします。どちらを先にしてもかまいません。

## 受け入れ条件

- [x] `Main.tz` は、`tsuzuri run` の既定・`-O0`・`-O1`・`-O2`・`-O3`・`-O0 --backend fast` で `release 2`、`release 1`、`0` の順に表示する。
- [x] 「同じ原因のほかの形」の表の各形は、native と wasm32 の `-O0`・`-O3` のどれでも「正しい順」のログを返す（`node tests/features.mjs target/debug/tsuzuri simplify`）。
- [x] 引数にジャンプのない呼び出しは、今と同じように展開される（`tests/simplify.rs`）。修正の前からある `tests/fixtures/simplify` の関数の `-O3 --emit llvm` の出力は、1 バイトも変わらない。
- [x] `cargo test --locked --lib llvm::simplify::` と `cargo nextest run --locked --test suite_codegen simplify::` が通る。

## 対象外

- `join (token 1) (size (Some (ref (token 2)))) ({ if n > 0 then return 0; 3 })` のように、引数の式の内側で `ref <値>` と書いた一時値が、ジャンプのとき、評価を終えた引数より後に解放されること。`-O0` でも、簡約器を止めても起きる別の誤りで、原因は、`ref <値>` の一時値がスコープの変数として登録され、`drop_on_jump` がスコープの変数を最後に解放することにある。GD13 が扱う。既定の最適化では、GA70 の誤りも重なる。
- 一時値を 2 つ以上貸す呼び出しが正常に終わったとき、解放の順が逆になること（GA70 の経路 4）。
- 末尾呼び出しで解放の順が変わること（GB34）。
- `src/llvm_simplify.rs` のほかの不具合。同じファイルを変えるので、1 つずつマージする。

## 実装と検証（2026-12-26）

- 実装:
  - `src/llvm_simplify.rs` に `expr_may_jump(expr, caught)`（`FunctionEmitter::expr_contains_jump(expr) || (caught && ce_inline::raises(expr))`）を追加。
  - `inline_call` の引数束縛ループの先頭で、`drop_binding_count > 0 && expr_may_jump(&arg, state.caught)` なら展開を中止（`None` を返す）。`known.bound` の `needs_drop` 引数も `drop_binding_count` に含まれる。
  - `rewrite_pipe` で、左辺（`BorrowOperand` の内側および非 place `Borrow` の内側を含む）が `needs_drop` かつ右辺（`rewritten_head` または `prefix_groups` の引数）に `expr_may_jump` が真の式があるときは、`extract_known_with_block` / `apply_known_call` へ進まず元の `Pipe` のまま残す。
  - `docs/architecture/04-ownership-and-lowering.md` の規則 A〜F の除外条件を更新（`docs/architecture.md` の再生成は統合ブランチでまとめて実行）。
  - 回帰テストを `tests/fixtures/simplify/Main.tz`・`tests/features.mjs`（`simplify`、10 形）・`tests/simplify.rs`（`gb33_keeps_calls_with_later_jump_and_inlines_non_jumping_calls`）へ追加。
- 確認した範囲と結果:
  - 再現確認: 修正前の `target/debug/tsuzuri` で既定・`-O3` が `release 1` → `release 2` → `0`、`-O0` が `release 2` → `release 1` → `0`。
  - `cargo fmt --all -- --check`: 通過。
  - `cargo clippy --locked --workspace --lib --bins -- -D warnings`: 通過。
  - `cargo build --locked`: 通過。
  - `cargo test --locked --lib llvm::simplify::`: 17 passed。
  - `cargo nextest run --locked --test suite_codegen simplify::`: 通過（`gb33_keeps_calls_with_later_jump_and_inlines_non_jumping_calls` を含む）。
  - 再現プログラム: 既定・`-O0`・`-O1`・`-O2`・`-O3`・`-O0 --backend fast` すべて `release 2` → `release 1` → `0`。
  - `node tests/features.mjs target/debug/tsuzuri simplify`: native / wasm32 の `-O0`・`-O3` で 122 cases passed。
  - 既存 fixture（`git show HEAD:tests/fixtures/simplify/Main.tz`）の `-O3 --emit llvm` 出力を修正前後で `diff -u`: 差分 0 バイト。
- チケットから外れた判断・メモ:
  - 明示的 `ref (token 1)` を左辺にしたパイプ（`gb33_pipe_ref_block`）は `-O0` と `-O3` の両方で `21` を返す（GD13 の対象外挙動）ため回帰テストからは除外し、`rewrite_pipe` 側の `BorrowOperand` / 非 place `Borrow` 判定は簡約器が別の並び替えを起こさないよう残した。
  - 言語仕様は変えないため `tsuzuri-docs` の更新は不要。
- 変更したファイル: `src/llvm_simplify.rs`, `docs/architecture/04-ownership-and-lowering.md`, `tests/fixtures/simplify/Main.tz`, `tests/features.mjs`, `tests/simplify.rs`, `_features/_completed/GB33-simplifier-drop-order-when-a-later-argument-jumps.md`, `_features/_completed/GB33-appendix-model.md`。
