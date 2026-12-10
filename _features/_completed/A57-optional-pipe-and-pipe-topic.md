# A57: オプショナルパイプライン演算子（`|?>`）とパイプトピックプレースホルダー（`$`）

| 項目 | 内容 |
| --- | --- |
| ID | A57 |
| 優先度 | P1（`Maybe` を返す式や関数の連鎖、および最終引数以外の位置へのパイプライン流し込みを、クロージャ不要・インライン借用安全かつ左から右の構文で統一する） |
| 規模 | M |
| 依存 | [B01](B01-option-result.md), [B02](B02-result-propagation.md), [A31](A31-in-place-writes-keep-stored-borrows.md), [A55](A55-optional-chaining-and-arena-cyclic-sugar.md)（A56 と同一レーンで実装する場合はフロントエンドキャッシュ番号の競合を避けるため順次実装） |
| 後続 | – |
| 状態 | done |
| 起票 | 2026-12-10 |
| 主な影響ファイル | `src/lexer.rs`, `src/syntax.rs`, `src/syntax_codec.rs`, `src/frontend_cache.rs`, `src/parser.rs`, `src/formatter.rs`, `src/check/checker_expr.rs`, `src/computation.rs`, `src/warnings.rs`, `crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs`, `tests/arena.rs`, `tests/formatter.rs`, `tests/frontend.rs`, `tests/fixtures/arena/Main.tz`, `tests/features.mjs`, `docs/language/05-control-and-expressions.md`, `docs/language/07-diagnostics.md` |

## 実装者向け早見

- **範囲**: (1) 通常のパイプライン演算子 `|>`（優先順位 1・左結合・行頭継続対応）の `Maybe` 短絡版である **`|?>`（オプショナルパイプライン演算子）** を導入する。(2) `|>` および `|?>` の右辺式内でのみ有効な単一トピックプレースホルダー **`$`** を導入し、`$` 省略時は従来どおり最終引数適用（ポイントフリー）、`$` 記述時はその位置へのアンラップ値束縛展開として動作させる。
- **最初に読む**: `src/lexer.rs` の `symbol`（`PipeForward` 周辺）、`src/parser.rs` のパイプ演算子解析・行頭継続規則、`src/check/checker_expr.rs` の `BinaryOp::Pipe` 処理および `A55` の `build_maybe_match`。
- **最初に書くテスト**:
  - `list?[h1]?.next |?> list?[$]?.next |?> list?[$]?.value` およびポイントフリー形 `Maybe.Some "42" |?> Parse.parse |?> (\n -> n + 1)` の実行テスト
  - 通常パイプでのトピック利用 `10 |> Math.max $ 3`・`x |> ($ * $)`（左辺 1 回評価の検証）
  - パイプ右辺外での単独 `$` 使用に対する診断エラー、および番号付き `$0` 誤記に対する案内メッセージのテスト

## 目的

1. `Maybe` 値を段階的に変換・検索する際、`Maybe.bind` / `Maybe.map` の高階関数呼び出しでは毎回ラムダ `\x -> ...` が必要になるほか、`Maybe<ref 'a>` のような借用参照を含む `Maybe` をクロージャ境界越しに扱いにくい問題があった。Tsuzuri の既存パイプライン `|>` と対になるインライン脱糖演算子 `|?>` により、ゼロ確保・借用保持のまま `Maybe` の短絡パイプラインを記述可能にする。
2. 標準ライブラリの引数順規約（D-59）では対象コンテナが最終引数に置かれるため、`list?[$]` や `f $ arg2` のようにパイプの左辺値を最終引数以外の任意位置へ差し込みたい場面が生じる。番号付き `$0`（括弧なし式でスコープ境界が曖昧になる）を避け、「直近の `|>` / `|?>` の右辺のみをスコープとする単一トピック記号 `$`」を導入することで、スコープの曖昧性ゼロで任意位置へのパイプ流し込みを実現する。

## 着手条件と停止条件

### 着手条件

- PR #277（`A55` の `build_maybe_match` / `is_known_copy` 基盤）が `main` にマージ済みであること。
- `TokenKind`・`BinaryOp`・`ExprKind` を拡張するため、`FRONTEND_FORMAT` を `+1` 更新し、`src/syntax_codec.rs` の全バリアント往復テストを更新すること。

### 停止条件

- 文字列補間リテラル `$"..."` および `u8$"..."` の字句解析に 1 件でも影響が出た場合。
- `$` を含まない既存の `x |> f a` の型推論・2 段階借用（`A47`）・生成 IR が 1 バイトでも変化した場合。
- `tsuzuri fmt` の整形ラウンドトリップが崩れた場合。

## 現状

- `src/lexer.rs` では `$"..."` および `u8$"..."` が `symbol()` より前の分岐で処理されており、単独の `'$'` 文字は現在 `UnexpectedCharacter`（`E0001`）となるため、既存コードとの衝突は一切ない。
- `|?>` も既存の `|>`・`|=`・`||`・`|||` や `match` アームの `| ?x ->`（型付きホールは `>` を伴わない）と一切衝突しない。

## 変えてはいけない意味

- `$` を含まない既存の通常パイプライン `lhs |> rhs` の意味・評価順序・借用規則・生成 IR。
- 文字列補間 `$"..."`・`u8$"..."` の字句・構文規則。
- `Maybe` コンピュテーション式（`Maybe { let! ... }`）および `Maybe.map` / `Maybe.bind` の既存 API 契約。

## 仕様

### 1. 字句・構文・優先順位規則

- **新規トークン（予約語の追加なし）**:
  - `|?>`（`TokenKind::PipeQuestion`）：優先順位 1・左結合（`|>` と同一優先順位レベル。`a |> b |?> c |> d` は `(((a |> b) |?> c) |> d)` として左から右へ結合する）。
  - 行頭に置かれた `|?>` は、`05-control-and-expressions.md` の `|>` と同じく前行の式から継続する中置演算子として改行跨ぎで解析される。
  - `$`（`TokenKind::Dollar`）：一次式として解析する（構文木では、段が束縛する生成された名前 `$` の参照。「決定事項」D1）。一次式であるため、`$.field`、`$?.field`、`$[i]`、`$?[k]`、`$@[list]`、`list?[$]`、`f $ y` のすべてが特別な構文規則なしに直交して組み合わさる。
- **フォーマッター規約**:
  - `|?>` は `|>` と同一の空白・複数行インデント規則で整形し、`$` は後置演算子との密着（`$.field`、`$?[0]` 等）を維持して出力する。

### 2. トピック `$` のスコープ規則（完全決定的）

- `lhs |> rhs` または `lhs |?> rhs` において、`rhs` の構文木を走査し、**入れ子の `inner_lhs |> inner_rhs` / `inner_lhs |?> inner_rhs` の右側オペランド `inner_rhs` 内部を除いて**出現する `ExprKind::PipeTopic`（`$`）を、このパイプ段が束縛するトピック参照と定義する（`inner_lhs` 内の `$` は外側パイプに属し、`inner_rhs` 内の `$` は内側パイプにシャドーイングされる）。
- いずれの `|>` / `|?>` の右辺にも属さない位置（関数トップレベル、`let` 右辺単体、パイプ左辺など）に `$` が現れた場合は、コンパイルエラー `E1005`（新規 kind `pipe_topic_outside_pipeline`、メッセージ `"'$' can only be used on the right-hand side of '|>' or '|?>'"`）を報告する。
- なお、`$` の直後に空白なしで数字リテラルが続く誤記（例: `$0`）に対しては、関数適用エラーにする代わりに `"'$0' is not a numbered placeholder; write '$' for the current pipeline value"` の明快なエラー／ヘルプを提示する。

### 3. 型検査と評価・借用意味論

以下の `$pipe` は段が束縛する合成の局所で、実装での名前は `$` である（「決定事項」D1）。所有と借用の判定は「決定事項」D4・D5 に定める。

1. **通常パイプライン `lhs |> rhs`**:
   - この段が束縛する `$` が **0 個**の場合：現行の `BinaryOp::Pipe` と完全に同一の経路で検査・コード生成する。
   - この段が束縛する `$` が **1 個以上**の場合：`lhs` を先に **1 回だけ**評価して合成不変ローカル `let $pipe = <lhs>` に束縛し、`rhs` 内の該当 `$` を `$pipe` の参照（ローカル変数参照）へ解決して `rhs` を評価する。`$pipe` が非 `Copy` 型で 2 回ムーブされれば既存の所有権検査どおり `E1012` となり、借用読み取り（`s |> ($ + $)` 等）であれば複数回安全に参照できる。
2. **オプショナルパイプライン `lhs |?> rhs`**:
   - `lhs` を 1 回評価する。`lhs`（参照・`Rc`・`Arc` の読み取り自動参照外し後）は `std::Maybe<T>` 型でなければならない（それ以外は `E1003` `"expected Maybe<'a> before '|?>', found ..."`）。
   - `lhs` が `Maybe.None` の場合：`rhs` を一切評価せず `Maybe.None` を返す。
   - `lhs` が `Maybe.Some v` の場合（インライン分岐展開、クロージャ生成なし）：
     - **借用保持と所有移動の両立**: `lhs` が共有借用越し（例: `ref Maybe<T>` 引数や `Rc<Maybe<T>>`）で `T` が非 `Copy` の場合は `$pipe: ref T` として借用束縛し、`lhs` が所有値 `Maybe<T>`（または `T` が `Copy` / `ref U`）の場合は `$pipe: T` として束縛する（後者も呼び出し引数では `OWN-004` により `ref T` 仮引数へ自動借用される）。
     - この段が束縛する `$` が **0 個**なら `rhs $pipe`（最終引数適用）を評価し、**1 個以上**なら `$` を `$pipe` に解決して `rhs` を評価する。
     - **自動平坦化規則（`?.` と統一）**: 右辺の評価結果型 `R` がすでに `std::Maybe<U>` であれば二重包装せずそのまま `Maybe<U>` として返し、非 `Maybe` の型 `R` であれば `Maybe.Some` に包んで `Maybe<R>` を返す（借用元からの非 `Copy` プレース射影である場合は `A55` の `?.field` と同じく `Maybe<ref R>` として借用寿命を引き継ぐ）。

## 設計

- `TokenKind` に `PipeQuestion`・`Dollar`、`ExprKind` に `OptionalPipe(value, body)` を追加する。`BinaryOp` と型付きの木には何も足さない（「決定事項」D1・D2）。
- パーサーが、段の右辺を読む間の `$` の数を段ごとの計数のスタック（`Parser::pipe_topics`）で数え、段を次の形にする（`Parser::pipe_stage`）。`$` は生成された名前 `$` の `ExprKind::Name` である。
  - `lhs |> rhs`、`$` なし: 従来の `Binary(Pipe, lhs, rhs)`。
  - `lhs |> rhs`、`$` あり: `{ let $ = lhs; rhs }`（`ExprKind::Block`）。
  - `lhs |?> rhs`: `OptionalPipe(lhs, body)`。`body` は、`$` ありなら `rhs`、なしなら `$ |> rhs`。
- 型検査は、`OptionalPipe` を A55 の `build_maybe_match` で分岐へ展開し、`Some` の側で `$` を局所として束縛して `body` を検査する（`Checker::optional_pipe_expression`）。段の外の `$` は、名前の解決が局所を見つけられない時点で `pipe_topic_outside_pipeline`（`E1005`）にする。
- 新しい診断 kind `pipe_topic_outside_pipeline`（`E1005`）を `crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs` に登録する（診断の一覧の表は `node scripts/gen-docs.mjs` が更新する）。

## 決定事項（委任で決定、2026-12-10）

- **D1 `$` を構文の段で束縛する**: 仕様の案は、`ExprKind::PipeTopic` と `Checker` の束縛スタックだった。実装は、パーサーが `$` を含む段を `{ let $ = lhs; rhs }` にし、`$` を生成された名前 `$` の参照にした（`f >> g` を `let` のブロックへ展開している既存の形と同じ）。理由: (1) 束縛が通常の `let` になるので、所有権検査（ムーブ・`E1012`・最終使用）、ラムダ式による捕捉、入れ子の遮蔽、型推論を新しい経路なしで得られる。型付きの局所をスタックから直接参照する案は、名前で捕捉を調べている処理（ラムダ式の捕捉）から見えない。(2) `$` を含まない段は構文木が従来と同一なので、停止条件（既存の `|>` の型推論・2 段階借用・IR の不変）を構成で満たす。(3) 型付きの木・`BinaryOp`・後段のパスに変更がない。スコープ規則（内側の段の右辺の `$` は内側、左辺の `$` は外側）は、右辺を読む間だけ計数を積むことで決まり、仕様 2 と一致する。
- **D2 `|?>` は `ExprKind::OptionalPipe`**: `BinaryOp::OptionalPipe` は、型付きの木と共有している `BinaryOp` を調べるすべてのパスに腕を足すことになるので採らなかった。`$` のない段の本体をパーサーが `$ |> rhs` と書くので、型検査は「`$` を束縛して本体を検査する」1 つの経路で済み、最終引数への適用は既存の `|>` の検査（期待型の伝播、`ref` の仮引数への自動借用）をそのまま使う。
- **D3 `$0` の診断**: `$` の直後に空白なしで整数リテラルが続く形は、構文エラー `E0002`（kind `expected_expression`）で `'$0' is not a numbered placeholder; write '$' for the current pipeline value` と報告する。構文の誤りなので、新しい kind は足さなかった。
- **D4 所有と借用の決め方**: `|?>` の左辺の型（読み取りの自動参照外しの前）が参照・`Rc`・`Arc` なら借用（`T` が非 `Copy` なら `$` は `ref T`）、`Maybe<T>` そのものなら値として受け取る（非 `Copy` の変数はムーブ）。仕様 3 の「共有借用越し」「所有値」を型で判定した形である。場所式を常に借用する案（A55 の `?.` と同じ）は、所有している `Maybe` の中身を段へ渡して消費する書き方がなくなるので採らなかった。残したい変数は `(ref m) |?> ...` と書く。`|>` の `$` も `let` なので、非 `Copy` の変数を左辺に書くとムーブされる（仕様 3.1 のとおり。`(ref s) |> f $ 1` で貸せる）。
- **D5 結果を借用にする条件**: 本体が `Maybe` でない非 `Copy` の場所式で、`$` が借用（または `$` 自体が参照・`Rc`・`Arc`）のとき、`Maybe.Some (ref body)` として `Maybe<ref R>` を返す（A55 の `?.field` の `through_borrow` と同じ条件）。同じ条件で本体の型が `Maybe<U>` のときは、`?.field` と同じく `Maybe<ref U>` へ平坦化する（非 `Copy` の `Maybe` を参照の外へムーブしない）。それ以外は、`Maybe` ならそのまま、他の型なら値を `Maybe.Some` に包む。
- **D6 数値リテラルの左辺**: `1 |?> f` は、リテラルの型が未確定のため単一化が後で別の文言で失敗する。左辺が数値リテラルの推論変数のときも `expected Maybe<'a> before '|?>'`（`E1003`）にした。
- **D7 `do!` の後の段**: `do! source |> f` の展開（`let! $do.result = source` の後に `$do.result |> f`）も同じ `pipe_stage` を通し、`$` と `|?>` を使えるようにした。
- **D8 `$ "x"` の字句**: `tests/string_interpolation.rs` は、`$` と `"` の間に空白がある `$ "x"` が字句エラー `E0001` になることを固定していた（単独の `$` が字句でなかったため）。`$` が字句になったので、この入力は `Dollar`・`String` の 2 字句になる（補間にはならない点は変わらない）。検査をその内容に改めた。停止条件の「`$"..."`・`u8$"..."` の字句解析への影響」には当たらない（補間の字句は記号より前に読まれ、変更していない）。
- **D9 VS Code の文法**: 演算子の規則 `[+*/%=!<>&|^~?\\-]+` は `|?>` を 1 つの演算子として色付けする。`$` は範囲名なしで、`$"..."` は文字列の規則が先に取る。文法は変更しなかった。

## 実装手順

1. `crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs` に `pipe_topic_outside_pipeline`（`E1005`）を追加する（kind ごとの説明文を持つファイルは無く、登録はこの 1 行である）。
2. `src/lexer.rs`・`src/syntax.rs`・`src/syntax_codec.rs`・`src/frontend_cache.rs`・`src/parser.rs`・`src/formatter.rs` に `|?>`（行頭継続含む）と `$` を実装し、字句・構文・整形単体テストを追加する。
3. `src/check/checker_expr.rs`（および `computation.rs`・`anonymous_union.rs`・`semantic.rs`・`warnings.rs`）に `|>` のトピック束縛および `|?>` の短絡・自動平坦化・トピック束縛を実装する。
4. `tests/arena.rs`・`tests/frontend.rs`・`tests/fixtures/arena/Main.tz`・`tests/features.mjs` に E2E テストと診断テストを追加し、`docs/language/05-control-and-expressions.md` を更新する。

## テスト計画

- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_frontend frontend formatter explain diagnostic_kinds`
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership arena`
- `node scripts/slot.mjs -- cargo build --locked --bin tsuzuri && node tests/features.mjs target/debug/tsuzuri arena`
- 検証項目:
  - `list?[h1]?.next |?> list?[$]?.next |?> list?[$]?.value`（複数行の行頭 `|?>` 継続を含む）
  - ポイントフリー形 `Maybe.Some "42" |?> Parse.parse |?> (\n -> n + 8)` → `Maybe.Some 50`、`Maybe.None |?> side_effect` で右辺未評価
  - 通常パイプのトピック `10 |> Math.sub $ 3`（`= 7`） vs `10 |> Math.sub 3`（`= -7`）、および入れ子パイプ `10 |> ($ + (2 |> $ * 3))`（`= 16`）
  - `Maybe<ref Node>` や読み取り引数 `def f :: Maybe<Bag> -> Maybe<i64> = \m -> m |?> $.label.length` が借用検査を通過し、一時値の借用脱出が `E1013` で拒否されること
  - パイプ外の `$` が `E1005`（`pipe_topic_outside_pipeline`）となること、文字列補間 `$"v={x}"` が無傷であること

## ドキュメント

- `docs/language/05-control-and-expressions.md`（演算子優先順位表・パイプライン節・オプショナル連鎖節）および `docs/language/07-diagnostics.md`
- `Tsuzuri-Reference` の `docs/expressions/operators.md`・`docs/compiler/diagnostics.md`

## 受け入れ条件

- [x] `|?>` が優先順位 1・左結合・行頭改行継続で動作し、`None` 短絡と `Maybe` 自動平坦化（`bind` / `map` 統合）を行う
- [x] `|>` および `|?>` の右辺で `$` が左辺アンラップ値を 1 回評価で参照し、入れ子パイプで正しくシャドーイングされ、パイプ外では `E1005` で拒否される
- [x] `$` を含まない既存の `|>` の挙動・2 段階借用・生成 IR が完全に不変である
- [x] `tsuzuri fmt`・`syntax_codec`・native / WebAssembly（`-O0` / `-O3`）の E2E テストがすべて通過する

## 落とし穴

- `a |> ($ + 1 |> g)` のように入れ子パイプの**左辺**に書かれた `$` は外側パイプのトピックであり、内側パイプの**右辺**（`g` 側）だけが内側パイプのスコープになる。`pipe_topics` スタックへ push するタイミングを「左辺 `lhs` の評価完了後、右辺 `rhs` の評価開始直前」にすることで、このスコープ規則が自動的に成立する。
- コンピュテーション式展開（`src/computation.rs`）が `|>` / `|?>` の内側を走査する際、`PipeTopic` を誤って落とさないよう透過走査させること。

## 対象外

- `$0`・`$1` のような番号付き暗黙ラムダ引数や、パイプライン以外の一般式における暗黙部分適用プレースホルダー（スコープ境界の曖昧性を招くため導入しない）。
- `Result` 型に対する `|?>` のオーバーロード（`Result` のエラー伝播は `Result { let! ... }` または `let Ok x = ... else return ...` が担い、`|?>` は `?.`・`?[` と同じく `Maybe` 専用に統一する）。

## 実装と検証（2026-12-10）

- **字句・構文木・バイナリ符号化・パーサー・フォーマッター（`src/lexer.rs`, `src/syntax.rs`, `src/syntax_codec.rs`, `src/frontend_cache.rs`, `src/parser.rs`, `src/formatter.rs`, `src/computation.rs`, `src/warnings.rs`）**:
  - `TokenKind::PipeQuestion`（`|?>`）と `TokenKind::Dollar`（`$`）を追加した。`$"..."`・`u8$"..."` は記号より前に字句になるので変わらない。
  - `FRONTEND_FORMAT` を `58` に更新し、`ExprKind::OptionalPipe(value, body)` を `syntax_codec` のタグ `62`（総数 `63`）と `round_trips_every_variant` に足した。
  - `|?>` は順位 1・左結合で、行頭の継続（`leading_operator`）と `do!` の後の段にも対応する。`Parser::pipe_stage` が決定事項 D1・D2 の形を作る。フォーマッターは `$` の後ろの `(`・`[` の隣接を保つ。
- **型検査（`src/check/checker_expr.rs`, `crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs`）**:
  - `optional_pipe_expression` が、左辺の `Maybe` の検査（`E1003`）、`None` の短絡、`$` の束縛（決定事項 D4）、本体の検査、平坦化と包み（決定事項 D5）を行う。`build_maybe_match` に、場所式を値として受け取る `build_maybe_match_of(.., by_value, ..)` を足した（既存の呼び出しは `by_value = false` で、木は変わらない）。
  - 段の外の `$` は `Checker::name` が `pipe_topic_outside_pipeline`（`E1005`）にする。
- **検証**:
  - `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings`
  - `cargo nextest run --locked --lib --test suite_frontend --test suite_ownership --test suite_types` の全件（2,448 件中 2,447 件が通過）。失敗した `suite_frontend` の `explain::the_docs_list_every_kind` と `node tests/repo_kb.mjs` は、`docs/language.md` の診断 kind の生成ブロックに新しい kind が無いことだけで失敗する（バッチトレインの統合時に `node scripts/gen-docs.mjs` で更新する）。
  - 停止条件の確認: `$` を含まない `|>` は構文木が従来と同一で（`tests/frontend.rs` が `Binary(Pipe, ..)` を検査）、変更前のコンパイラ（`origin/main` `429e350c` のフロントエンド）と変更後のコンパイラで、パイプラインを多用する fixture（`rational`・`in_place_writes`・`conventions`・`vec_dotnet`・`array_fsharp`・`list_fsharp`）の `build --emit llvm` の出力が `-O0`・`-O3` ともバイト単位で一致した。
  - 追加した検査: `tests/frontend.rs` `a57_optional_pipe_and_pipe_topic_syntax_and_diagnostics`（段の外の `$`、`$0`、`E1003`、文字列補間、行頭の継続、結合の向き、`$` のない段の構文木）、`tests/arena.rs` `a57_optional_pipe_and_pipe_topic_ownership`（借用と所有、`Maybe<ref T>`・`Rc<Maybe<T>>`、クロージャを作らないこと、`E1012`・`E1013`・`E1014`）、`tests/formatter.rs` `a57_formats_optional_pipes_and_pipe_topics_idempotently`。
  - `node tests/features.mjs target/debug/tsuzuri arena`（native・WebAssembly の `-O0`・`-O3`。`arena_optional_pipe_and_topic` が、行頭の `|?>` の連鎖、平坦化と包み、`None` で右辺を評価しないこと、左辺の 1 回の評価、`$` の位置と入れ子、借用と所有を検査する）。
- **文書**: `docs/language/05-control-and-expressions.md`（「オプショナルパイプライン（`|?>`）とパイプトピック（`$`、A57）」の節、演算子の優先順位の表、行頭の継続、評価順序）。`docs/language.md` と診断 kind の生成ブロック（`docs/language/07-diagnostics.md` を含む）は統合時に更新する。`Tsuzuri-Reference` は `docs/expressions/operators.md`・`docs/stdlib/core/maybe.md`・`docs/compiler/diagnostics.md`・`docs/syntax/lexical-structure.md` を同期した。

## レビュー指摘の反映（2026-12-10）

独立レビュー（読み取り専用、探針プログラムの実行つき）の指摘を反映した。受理されるが不健全なプログラムはなく、誤った拒否 3 件である。決定事項 D4・D5 を次のとおり改めた（委任で決定）。

- **段を `ref` の仮引数へ渡す（修正）**: `Checker::argument` が `OptionalPipe` を `OptionalIndex` などと同じく場所の実引数として検査する（`Maybe.is_some (m |?> inc)`）。`$` を使う `|>` の段はブロックなので、元から同じ扱いである。
- **D4 の改訂（所有と借用）**: 値として受け取るのは、左辺が値（場所式でない）か、`Maybe<T>` そのものを持つ変数のときだけにした。フィールド・要素・`Arena` の要素など、ほかの値の一部である場所式は、A55 の `?.` の受け手と同じく借用する（`b.label |?> $.length`、`xs[0] |?> take`、`g[h].name |?> take`）。そうした場所は元からムーブできず、値として受け取る選択は `E1012` にしかならなかった。所有している変数のフィールド（`owned_bag.label |?> ...`）も `?.` と同じく借用で、変数は使い続けられる。
- **D5 の改訂（結果を借用にする条件）**: 「`$` が参照・`Rc`・`Arc`」という型による条件をやめ、本体の場所式が参照外し（参照・`Rc`・`Arc`）を通って届くかどうかで決める（`place_reads_through_reference`）。`$` 自体と、所有している `$` のフィールドは値として渡すので、`m |?> $` は `Maybe<Rc<T>>`・`Maybe<ref mut T>` の型を変えず、`m |?> { $ }` と一致する。
- **入れ子の `Maybe` の規則（明文化）**: 平坦化は、本体の型が `Maybe<U>` のときと、その共有参照 `ref Maybe<U>` のときに行う。借用した `Maybe<Maybe<U>>` に対する `m |?> $` は、所有の形（`Maybe<U>`）に対応して `Maybe<ref U>`（`U` が `Copy` なら `Maybe<U>`）になり、続けて `|?> $.length` と書ける。`ref mut Maybe<U>` は平坦化しない。
- **診断**: `$` の二重ムーブの `E1012` は `use of moved or partially moved value '$'` と名前を出す（`src/ownership.rs` の `use_after_move`）。
- **検査**: `tests/fixtures/arena/Main.tz` の `arena_optional_pipe_lending`（native・WebAssembly の `-O0`・`-O3`）が、段を実引数にする形、フィールド・要素・`Arena` の要素の借用、`Rc` のリストの走査、`Maybe<ref T>`・`Rc<Maybe<T>>`、入れ子の平坦化（借用と所有）、`$[i]`・`$?[k]`・`$?.field`、`do!` の後の `|?>` と `$` を値で検査する。`tests/arena.rs` は `m |?> $` の型（`Rc`・`ref mut`・入れ子）と `'$'` の文言を、`tests/frontend.rs` は `|` の後の `?` が従来の字句のままであることを検査する。
