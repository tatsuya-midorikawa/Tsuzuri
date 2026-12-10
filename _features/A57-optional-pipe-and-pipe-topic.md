# A57: オプショナルパイプライン演算子（`|?>`）とパイプトピックプレースホルダー（`$`）

| 項目 | 内容 |
| --- | --- |
| ID | A57 |
| 優先度 | P1（`Maybe` を返す式や関数の連鎖、および最終引数以外の位置へのパイプライン流し込みを、クロージャ不要・インライン借用安全かつ左から右の構文で統一する） |
| 規模 | M |
| 依存 | [B01](_completed/B01-option-result.md), [B02](_completed/B02-result-propagation.md), [A31](_completed/A31-in-place-writes-keep-stored-borrows.md), [A55](_completed/A55-optional-chaining-and-arena-cyclic-sugar.md)（A56 と同一レーンで実装する場合はフロントエンドキャッシュ番号の競合を避けるため順次実装） |
| 後続 | – |
| 状態 | todo |
| 起票 | 2026-12-10 |
| 主な影響ファイル | `src/lexer.rs`, `src/syntax.rs`, `src/syntax_codec.rs`, `src/frontend_cache.rs`, `src/parser.rs`, `src/formatter.rs`, `src/check.rs`, `src/check/checker_expr.rs`, `src/computation.rs`, `src/anonymous_union.rs`, `src/semantic.rs`, `src/warnings.rs`, `crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs`, `src/explain.rs`, `tests/arena.rs`, `tests/formatter.rs`, `tests/frontend.rs`, `tests/fixtures/arena/Main.tz`, `tests/features.mjs`, `docs/language/05-control-and-expressions.md`, `docs/language/07-diagnostics.md` |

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
  - `$`（`TokenKind::Dollar`）：一次式 `ExprKind::PipeTopic` として解析する。一次式であるため、`$.field`、`$?.field`、`$[i]`、`$?[k]`、`$@[list]`、`list?[$]`、`f $ y` のすべてが特別な構文規則なしに直交して組み合わさる。
- **フォーマッター規約**:
  - `|?>` は `|>` と同一の空白・複数行インデント規則で整形し、`$` は後置演算子との密着（`$.field`、`$?[0]` 等）を維持して出力する。

### 2. トピック `$` のスコープ規則（完全決定的）

- `lhs |> rhs` または `lhs |?> rhs` において、`rhs` の構文木を走査し、**入れ子の `inner_lhs |> inner_rhs` / `inner_lhs |?> inner_rhs` の右側オペランド `inner_rhs` 内部を除いて**出現する `ExprKind::PipeTopic`（`$`）を、このパイプ段が束縛するトピック参照と定義する（`inner_lhs` 内の `$` は外側パイプに属し、`inner_rhs` 内の `$` は内側パイプにシャドーイングされる）。
- いずれの `|>` / `|?>` の右辺にも属さない位置（関数トップレベル、`let` 右辺単体、パイプ左辺など）に `$` が現れた場合は、コンパイルエラー `E1005`（新規 kind `pipe_topic_outside_pipeline`、メッセージ `"'$' can only be used on the right-hand side of '|>' or '|?>'"`）を報告する。
- なお、`$` の直後に空白なしで数字リテラルが続く誤記（例: `$0`）に対しては、関数適用エラーにする代わりに `"'$0' is not a numbered placeholder; write '$' for the current pipeline value"` の明快なエラー／ヘルプを提示する。

### 3. 型検査と評価・借用意味論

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

- `TokenKind` に `PipeQuestion`・`Dollar`、`BinaryOp` に `OptionalPipe`（または `ExprKind::OptionalPipe`）、`ExprKind` に `PipeTopic` を追加する。
- `Checker` に現在のパイプトピック束縛スタック `pipe_topics: Vec<Local>`（または `(usize, Type, Span)`）を持たせるだけで、AST を事前クローン書き換えすることなく、`ExprKind::PipeTopic` の型検査時にスタック頂点の生成ローカルを O(1) で参照でき、入れ子パイプのシャドーイングとパイプ外使用の `E1005` 検出が数行で完結する。
- 新しい診断 kind `pipe_topic_outside_pipeline`（`E1005`）を `crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs` と `src/explain/` に登録する（`node scripts/gen-docs.mjs` で診断カタログ表を更新）。

## 実装手順

1. `crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs` および `src/explain/` に `pipe_topic_outside_pipeline`（`E1005`）を追加する。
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

- [ ] `|?>` が優先順位 1・左結合・行頭改行継続で動作し、`None` 短絡と `Maybe` 自動平坦化（`bind` / `map` 統合）を行う
- [ ] `|>` および `|?>` の右辺で `$` が左辺アンラップ値を 1 回評価で参照し、入れ子パイプで正しくシャドーイングされ、パイプ外では `E1005` で拒否される
- [ ] `$` を含まない既存の `|>` の挙動・2 段階借用・生成 IR が完全に不変である
- [ ] `tsuzuri fmt`・`syntax_codec`・native / WebAssembly（`-O0` / `-O3`）の E2E テストがすべて通過する

## 落とし穴

- `a |> ($ + 1 |> g)` のように入れ子パイプの**左辺**に書かれた `$` は外側パイプのトピックであり、内側パイプの**右辺**（`g` 側）だけが内側パイプのスコープになる。`pipe_topics` スタックへ push するタイミングを「左辺 `lhs` の評価完了後、右辺 `rhs` の評価開始直前」にすることで、このスコープ規則が自動的に成立する。
- コンピュテーション式展開（`src/computation.rs`）が `|>` / `|?>` の内側を走査する際、`PipeTopic` を誤って落とさないよう透過走査させること。

## 対象外

- `$0`・`$1` のような番号付き暗黙ラムダ引数や、パイプライン以外の一般式における暗黙部分適用プレースホルダー（スコープ境界の曖昧性を招くため導入しない）。
- `Result` 型に対する `|?>` のオーバーロード（`Result` のエラー伝播は `Result { let! ... }` または `let Ok x = ... else return ...` が担い、`|?>` は `?.`・`?[` と同じく `Maybe` 専用に統一する）。
