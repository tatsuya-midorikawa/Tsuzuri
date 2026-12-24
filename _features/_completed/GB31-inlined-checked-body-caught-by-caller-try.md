# GB31: `try` の中で、`@checked` を含むラムダや `Maybe { }` のブロックを実行してあふれると、トラップせずに呼び出し側のハンドラーへ進む

| 項目 | 内容 |
| --- | --- |
| ID | GB31 |
| 分類 | 不具合（例外の行き先。関数の本体を呼び出し側へ埋め込む条件の漏れ。メモリ安全性を含む） |
| 優先度 | P0（普通の `try` と `@checked` で、起きるはずのトラップが消えて計算が続く。呼び出しへムーブした値をハンドラーが読むと、解放済みのメモリを読んで SIGSEGV で終わる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 関連 | PR70・PM29・GA70 |
| 親 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜3 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様に書いてある動作に戻す修正で、言語の意味も文書の約束も変えない） |
| 影響 | A は、型付き AST の簡約（PR70）が動く `-O1`〜`-O3`（既定を含む）の `run`・`build`。B は、`-O0` と `--backend fast` を含むすべての経路。どちらも native と wasm32 で起きる |
| 主な影響ファイル | `src/llvm_simplify.rs`（`FnState`、`rewrite`、`can_inline_with_triggers`）, `src/llvm_ce_inline.rs`（`InlineCtx`、`rewrite`、`extract_inlineable_closure`）, `tests/fixtures/exceptions/Main.tz`, `tests/features.mjs`, `tests/simplify.rs`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

コンパイラには、関数の本体を呼び出し側の式の中へ埋め込むパスが 2 つあります。`@checked` の演算があふれたときの行き先は、コードを出力するときに「その位置を囲むいちばん内側の `try`」で決まるので、`try` の中へ埋め込んだ `@checked` の例外は、呼び出し側のハンドラーへ進みます。どちらのパスも、埋め込む本体に `@checked` があるかどうかを調べません。
パスは別なので、片方を直しても、もう片方は残ります。

### A. 簡約器が、`@checked` を含む関数を `try` の中へ展開する

- 再現プログラム（`Main.tz`）:

```text
def main :: Array<string> -> i32 = \args ->
    let count = 2000000000 + args.length as i32
    let double = \n -> @checked n * 2
    let result = try double count with | e -> e
    match result with
    | Ok v -> do! IO.puts $"value {v}"
    | Error e -> do! IO.puts $"caught: {e.msg}"
    0
```

- 実際の結果:

| コマンド | 結果 |
| --- | --- |
| `tsuzuri run Main.tz`（既定）、`-O1`、`-O2`、`-O3` | `caught: Arithmetic operation resulted in an overflow.` を表示し、終了コード 0 |
| `tsuzuri run Main.tz` に `-O0`、`-Os`、`-Oz`、`-O0 --backend fast` のどれかを付ける | `trap: unhandled OverflowException: arithmetic operation resulted in an overflow at ./Main.tz:3:33` で終わる（正しい） |

- 期待する結果と根拠: どの最適化レベルでも、ラムダの中の 3 行目でトラップするはずです。
  - `docs/language/05-control-and-expressions.md` の「検査付き算術と例外」: 「送出された例外は同一関数本体内の最も内側にある字句的な `try` 式へと直接ジャンプし、関数呼び出し境界や無名ラムダ式の境界を跨いで脱出することはありません」
  - `docs/language/01-overview-and-declarations.md` の「ソースと宣言」（簡約の説明）: 「評価順序、トラップの種類と順序、解放の回数と順序、診断、終了コードは変わりません。」

- 原因（行番号は HEAD `53d32133` のもの）: `src/llvm_simplify.rs` の `can_inline_function`（400〜442 行）は、展開しない本体を `body_blocks_inline`（3589〜3600 行）で決めます。この一覧には `return`・`try`・例外の送出し直し・`go`・`select` がありますが、`@checked` の演算（`TypedExprKind::Checked`）がありません。呼び出しの位置が `try` の中かどうかも調べません。
  例外を送出するコードは `src/llvm_exception.rs` の `raise`（13〜31 行）が作ります。`raise` は `try_targets` の最後の要素へジャンプし、`try_targets` が空のときだけトラップします。埋め込んだ `@checked` から見ると、呼び出し側の `try` がその要素です。

- 同じ原因のほかの形: 次の関数はどれも、`-O1`〜`-O3` で同じように例外が捕まります。`max` は `9223372036854775807i64` です。

| 形 | 例 |
| --- | --- |
| 関数値の引数を受け取る関数 | `def price :: (i64 -> i64) -> i64 -> i64 = \rate n -> @checked rate n * 2` を、`try price (\x -> x) max with \| e -> e` で呼ぶ |
| `Some …` を直接受け取り、それを `match` する関数 | `def scale :: Maybe<i64> -> i64 -> i64 = \factor n -> match factor with \| Some k -> @checked n * k \| None -> n` を、`try scale (Some 2) max with \| e -> e` で呼ぶ |
| 結果がすぐ `match` される、共用体を返す関数 | `def doubled :: i64 -> Maybe<i64> = \n -> Some (@checked n * 2)` を、`try (match doubled max with \| Some v -> v \| None -> 0) with \| e -> e` で呼ぶ |
| ラムダへのパイプ、合成、レコードのフィールドにある関数 | `max \|> double`、`(double >> id) max`、`rule.apply max` |
| `let!` で実行する `IO { }` | `def act :: i64 -> IO<i64> = \n -> IO { return (@checked n * 2) }` を、`main` の中の `try { let! v = act max; v } with \| e -> e` で実行する |
| 標準ライブラリの関数へ渡すラムダ（`tsuzuri build` だけ） | `Array.fold (\s x -> @checked s + x) 0 (ref values)`、`Maybe.map (\x -> @checked x * 2) (Some max)`、`Maybe { for x in [1, max] do ignore (@checked x * 2); return 1 }` |

  - 最後の行の形は、`tsuzuri run` では正しくトラップします。`run` は標準ライブラリの関数を展開しないからです（`inherits_trap_span`）。そのため、同じプログラムの `run` と `build` の結果が違います。
  - 標準ライブラリの関数を途中で抜けるので、データの整合も崩れます。`try (Arena.update h (\v -> @checked v + max) (ref mut a)) with | e -> e` の後では、`a[h]` が `h` とは別の要素（`5` ではなく、次に入れた `6`）を返します。`try (Once.call (ref once) (\() -> ignore (@checked n + 1))) with | e -> e` の後の `Once.call` は、`all tzroutines are asleep - deadlock! (1 waiting: Once.call)` で終わります。
  - 内側の `try` のハンドラー、その `when` のガード、`finally` の中で呼んだラムダの例外も、外側に `try` があれば、その `try` に捕まります。
  - ハンドラーの中の呼び出しでは、外側に `try` がなくても、その `try` に `finally` があると結果が変わります。次の関数は、`-O0` では 3 行目のラムダの中でトラップし、何も表示しません。既定では `finally` と表示した後で、位置が `5:13` のトラップになります。

```text
def main :: Array<string> -> i32 = \args ->
    let count = 2000000000 + args.length as i32
    let double = \n -> @checked n * 2
    let mut last = 0
    let _ = try @checked count * 2
            with | e -> { last = double count; e }
            finally Debug.print "finally"
    last
```

  `Array.map` と `new [T]` へ渡すラムダ、部分適用した関数は展開されないので、今も正しくトラップします。

### B. `Maybe { }` と `Result { }` の展開が、`@checked` を含む本体を `try` の中へ埋め込む

- 再現プログラム（`Main.tz`）:

```text
def main :: Array<string> -> i32 = \args ->
    let count = 2000000000 + args.length as i32
    let result = try Maybe { let! n = Some count; return (@checked n * 2) } with | e -> e
    match result with
    | Ok (Some v) -> do! IO.puts $"value {v}"
    | Ok None -> do! IO.puts "none"
    | Error e -> do! IO.puts $"caught: {e.msg}"
    0
```

- 実際の結果: `tsuzuri run Main.tz` の既定・`-O0`・`-O1`・`-O2`・`-O3`・`-Os`・`-O0 --backend fast` のすべてで、`caught: Arithmetic operation resulted in an overflow.` を表示して終了コード 0 で終わります。簡約器を止めても（`TSUZURI_SIMPLIFY=off`）同じです。

- 期待する結果と根拠: 3 行目の乗算でトラップするはずです。
  - `docs/language/04-computation-and-concurrency.md` の「操作と展開規則」: 「コンピュテーション式全体は外側から `delay(C)` でラップされ、ビルダーに `Run` 操作が定義されている場合はさらに `B.Run (delay(C))` として実行されます。」 `delay(C)` は `B.Delay (\u -> C)` です。`Maybe` と `Result` は `Delay` を定義しているので、ブロックの中のどの `@checked` も無名ラムダ式の中にあり、例外はブロックの外の `try` へ届きません。
  - 同じ章の「構文・評価順序・所有権」は、脱糖した後の「条件分岐の短絡評価、数値演算のトラップ、所有権の移動、および借用検査の規則は通常コードとまったく同一に維持されます」と書いています。
  - `Maybe` と同じ `Bind`・`Return` だけを持つ自作のビルダー `Own.tc` にすると、`-O0`・`--backend fast` で正しくトラップします（既定では A の原因で捕まります）。

- 原因（行番号は HEAD `53d32133` のもの）: `src/llvm_ce_inline.rs` の `inline_std_sync_ces`（95 行、PM29）は、標準の `Maybe` と `Result` の操作を `match` に置き換え、継続のラムダの本体を呼び出し側へ埋め込みます。`-O0` を含むすべてのビルドで、簡約器より前に動きます。埋め込めるかどうかを決める `extract_inlineable_closure`（184〜217 行）は、本体の `return` は調べますが（`expr_contains_return`）、`@checked` と、埋め込む位置の `try` を調べません。

- 同じ原因のほかの形: どれも、すべての経路で例外が捕まります。
  - `Result { … }`、`let! … and! …`、ブロックの中の `if`・`match!` の分岐と、`return` の値の `match` のアームにある `@checked`、`@checked` を付けた `**`
  - ブロックを使わずに書いた `Maybe.Bind (Some max) (\x -> Maybe.Return (@checked x * 2))`
  - `let!` の右辺（`let! x = Some (@checked n + 1)`）。右辺も `Delay` のラムダの中にある
  - ブロックの中の `try` が、どのアームにも一致せずに送出し直す例外: `try Maybe { let! x = Some max; return (try @checked x * 2 with | e when x == 5 -> e) } with | e -> e`

### ムーブした値を読む形（A と B に共通）

- 再現プログラム: どちらの関数も、`tsuzuri check` を通ります。

```text
// `add` は `held` を受け取り、足し算であふれる
export def moved_lambda :: i64 -> i64 = \n ->
    let held = Rc.new 5i64
    let add = \x (r: Rc<i64>) -> @checked x + deref (Rc.get (ref r))
    let mut seen = 0i64
    let _ = try add (@checked n + 0) held with | e -> { seen = deref (Rc.get (ref held)); e }
    seen

// ブロックの本体が `held` を受け取り、足し算であふれる
export def moved_block :: i64 -> i64 = \n ->
    let held = Arc.new 5i64
    let mut seen = 0i64
    let _ = try Maybe { let! x = Some n; let r = held; return (@checked x + deref (Arc.get (ref r))) }
            with | e -> { seen = deref (Arc.get (ref held)); e }
    seen
```

- 実際の結果: `9223372036854775807` を渡すと、次のようになります。正しい結果は、どちらもトラップです。

| 関数 | native `-O3`（既定） | native `-O0` | `--backend fast` | wasm32 `-O0` | wasm32 `-O3` |
| --- | --- | --- | --- | --- | --- |
| `moved_lambda` | SIGSEGV | 正しくトラップ | 正しくトラップ | 正しくトラップ | 0 を返す |
| `moved_block` | SIGSEGV | SIGSEGV | SIGSEGV | 0 を返す | 0 を返す |

- 原因: 所有権検査は、本体の式とハンドラーを結ぶ経路を、その関数の本体に書いてある `@checked` の位置だけに作ります（`src/ownership_control.rs` の `raise_edge`、396 行）。`moved_lambda` の `@checked n + 0` は `held` のムーブより前にあり、`moved_block` の `try` の本体には、ラムダの外の `@checked` がありません。そのため、ハンドラーは `held` を読めると判定されます。埋め込んだ後の例外は、この検査の後に増えた経路を通り、ムーブ済みで空になった `held` を読みます。所有権検査は仕様どおりで、誤っているのは埋め込みのほうです。

### 見つけ方

- A: 簡約器の規則と、仕様から書いた式の意味を Lean 4 で書き、`try` の中で関数を呼ぶ 480 個のプログラムを列挙しました。トラップが消えるものは 80 個で、「例外が届く位置では、`@checked` を含む本体を展開しない」規則では 0 個になります。
- B: 例外を送出する式を 1 つ以上持つ、文が 3 つまでの `Maybe { }` のブロックを `try` に入れた 1,196 個を列挙しました。581 個がすべての経路で、ほかの 140 個が既定でだけ、仕様と違う結果になります。生成した実行ファイルの結果も、モデルと一致しました。

反例の核だけを取り出したモデルと、直した規則ではどのプログラムの結果も変わらないことの証明は、[GB31-appendix-model.md](GB31-appendix-model.md) にあります。

## 進め方

1. 「埋め込む本体が例外を送出しうるか」の判定を 1 つ作り、2 つのパスで使います。`src/llvm_ce_inline.rs` に、`TypedExprKind::Checked` が本体のどこかにあれば真を返す `raises(&TypedExpr)` を足します。ラムダの中の `@checked` は別の関数の本体にあるので、呼び出し側の `children()` には現れず、数えられません。本体の中の `try` に入った `@checked` も数えます。アームに一致しない例外が送出し直されるからです。

2. 「いまの位置で送出した例外を、同じ関数のハンドラーか `finally` が受けるか」を、書き換えの状態に持たせます。関数の本体（新しく作るラムダの本体も）は偽から始め、`Try` のアームを `rewrite` に足して、次のように変えます。

   | `try` の部分 | その中での値 |
   | --- | --- |
   | 本体 | 真 |
   | ハンドラー | `finally` があれば真。なければ `try` の外側の値 |
   | `finally` | `try` の外側の値 |

   ハンドラーの値が `finally` で変わるのは、`src/llvm_exception.rs` の `try_expression` が、`finally` のある `try` のハンドラーから出る例外を、いったん `finally` へ送るからです。

3. この値が真のとき、`raises` の本体を埋め込みません。
   - A: `FnState` に `caught: bool` を足し、`can_inline_with_triggers` で、`state.caught && raises(&func.body)` なら `false` を返します。展開した本体の中の呼び出しも同じ `state` で書き換えられるので、二重の展開も同じ条件で止まります。
   - B: `InlineCtx` に `caught: bool` を足し、`extract_inlineable_closure` で `None` を返します。残った `Maybe.Bind` などの呼び出しは、コード生成が名前で認識する関数なので（`is_emitter_recognised`）、簡約器も展開しません。

   `@checked` を含む本体をどこにも埋め込まない案は、`try` のない場所の最適化まで失うので採りません。埋め込む `Checked` に「必ずトラップする」印を付ける案は、`try` の中の展開を残せますが、`Checked` を読むすべての箇所に印の扱いが要ります。`std/`・`benchmarks/`・`examples/` に `try` を使うコードはなく、修正を当てたコンパイラでも `benchmarks/` と `examples/` の `-O3 --emit llvm` の IR は変わらなかったので、既定案は埋め込まない案にします。

4. 回帰テストを足します。
   - `tests/fixtures/exceptions/Main.tz` と `tests/features.mjs` の `exceptions`: 「現状」の `moved_lambda`・`moved_block`、表の各形（`IO { }` を除く）、内側の `try` のハンドラー・`when`・`finally` の形、B の「ほかの形」を `export def` で足す。引数が `1` の結果を `cases` に、`max` を `traps` に書く。native と wasm32 の `-O0`・`-O3` で実行される。
   - `tests/simplify.rs`: `try` の外で `@checked` を含むラムダを呼ぶ関数の IR に `@tz.fn.$lambda.` への呼び出しがなく、`try` の中で呼ぶ関数の IR にはあることを確かめる。

5. `docs/architecture/04-ownership-and-lowering.md` の PM29 と PR70 の段落に、この条件を書き、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

6. `src/fusion_law.rs` の `body_blocks_expansion`（3617 行）にも、`Checked` のない同じ一覧があります。ループの融合は `try` の中の式を書き換えないので、今は誤った結果になりません（`rewrite_expr` に `Try` のアームがない）。`try` の中も融合するように変えるときに 2 の条件が要ることを、コメントに書きます。

## 受け入れ条件

- [x] A と B の `Main.tz` を `tsuzuri run` の既定・`-O0`・`-O3`・`-O0 --backend fast` で実行すると、どちらも何も表示せずに `trap: unhandled OverflowException: arithmetic operation resulted in an overflow` で終わる。位置は A が `./Main.tz:3:33`、B が `./Main.tz:3:68` になる（既定と `-O0 --backend fast` で確認）。
- [x] `finally` のある再現プログラムは、既定でも `finally` を表示せず、`./Main.tz:3:33` のトラップで終わる。
- [x] `moved_lambda` と `moved_block` は、`1` を渡すと 0 を返し、`9223372036854775807` を渡すと native と wasm32 の `-O0`・`-O3`、`--backend fast` でトラップする（native・wasm32 `-O0`/`-O3` は `features.mjs` で確認）。
- [x] A の表の各形（`IO { }` を除く）、内側の `try` のハンドラー・`when`・`finally` でラムダを呼ぶ形、B の「ほかの形」は、`9223372036854775807` で native と wasm32 の `-O0`・`-O3` のどちらでもトラップし、`1` では今と同じ値を返す（`node tests/features.mjs target/debug/tsuzuri exceptions`、97 cases passed）。`IO { }` の形は、`tsuzuri run` の既定で `act` 内（`:1:57`）でトラップすることを確認。
- [x] `try` の外では `@checked` を含むラムダと `Maybe { }` の本体が今と同じように埋め込まれ、同じ関数の本体に書いた `@checked` の例外は今と同じように捕まる。`exceptions` を足す前の `tests/fixtures/exceptions`、`tests/fixtures/simplify`、`tests/fixtures/maybe_result` の `-O3 --emit llvm` の出力が、修正の前後で 1 バイトも変わらない。
- [x] `cargo test --locked --lib llvm::simplify::`、`cargo nextest run --locked --test suite_codegen simplify::`、`cargo nextest run --locked --test suite_frontend computations::` が通る。

## 対象外

- 例外がクロージャやブロックの境界を越えて捕まるように、仕様を変えること。所有権検査が、呼び出し先の例外の経路も数える必要がある。
- `Maybe { }`・`Result { }` の展開が、捕捉した `Arc` の所有者の数と解放の時点を変えること（GB45）。同じパスだが、足りない条件が別である。
- `src/llvm_simplify.rs` のほかの不具合。同じファイルを変えるので、1 つずつマージする。

## 実装と検証（2026-12-24）

- `src/llvm_ce_inline.rs`: `pub(super) fn raises(expr: &TypedExpr) -> bool` を追加（ネストした `try` 内を含む `TypedExprKind::Checked` を検出）。`InlineCtx` に `caught: bool`（初期値 `false`）を追加し、`Try` の本体では `true`、ハンドラーでは `finally.is_some() || outer`、`finally` では `outer` を設定。`caught && raises(&lambda.body)` のときは `extract_inlineable_closure` で `None` を返す。
- `src/llvm_simplify.rs`: `FnState` に `caught: bool`（初期値 `false`、新規ラムダ本体も `false`）を追加し、`Simplifier::rewrite` に `Try` のアームを追加して同じ遷移で更新。`can_inline_with_triggers` の先頭で `state.caught && ce_inline::raises(&func.body)` のとき `false` を返す。
- 競合回避のため `src/fusion_law.rs` の `body_blocks_expansion` へのコメント追加（手順 6）は未実施（Phase 2 統合時に実施予定）。
- テスト追加: `tests/fixtures/exceptions/Main.tz` と `tests/features.mjs`（`exceptions` に `gb31_*` 21 ケース・21 トラップ追加）、`tests/simplify.rs`（`gb31_checked_lambda_inlines_outside_try_only`）。
- ドキュメント更新: `docs/architecture/04-ownership-and-lowering.md`（PM29 および PR70 の段落。`gen-docs.mjs` は Phase 2 統合時に実施）。
- 検証:
  - 修正前後の `tests/fixtures/{exceptions,simplify,maybe_result}/Main.tz` の `-O3 --emit llvm` 出力差分なし（3 ファイルすべてバイト一致）。
  - `cargo fmt --all -- --check`: 通過。
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: 通過。
  - `cargo test --locked --lib llvm::simplify::`: 13 passed。
  - `cargo nextest run --locked --test suite_codegen simplify::`: 12 passed。
  - `cargo nextest run --locked --test suite_frontend computations::`: 41 passed。
  - `node tests/features.mjs target/debug/tsuzuri exceptions`: native/WASM O0/O3、97 cases passed。
  - 単体再現 `pa`/`pb`（既定・`-O0 --backend fast`）、`pfin`、`pio`（既定）が期待位置でトラップ。
- 変更ファイル: `src/llvm_ce_inline.rs`, `src/llvm_simplify.rs`, `tests/simplify.rs`, `tests/fixtures/exceptions/Main.tz`, `tests/features.mjs`, `docs/architecture/04-ownership-and-lowering.md`, `_features/_completed/GB31-inlined-checked-body-caught-by-caller-try.md`, `_features/_completed/GB31-appendix-model.md`。
