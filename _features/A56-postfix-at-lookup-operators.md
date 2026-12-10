# A56: 後置ルックアップ演算子（`key@[container]`・`key?@[container]`）

| 項目 | 内容 |
| --- | --- |
| ID | A56 |
| 優先度 | P1（`Arena`・`Map`・配列等の多段間接参照における `list?[list?[list?[h1]?.next]?.next]?.value` の三重入れ子を解消し、左から右への自然な連鎖記述を実現する） |
| 規模 | M |
| 依存 | [C10](_completed/C10-shared-ownership.md), [NC18](_completed/NC18-multi-axis-bracket-indexing.md), [NC20](_completed/NC20-compound-assignment-and-mutable-index-views.md), [C24](_completed/C24-arena-inplace-cyclic-and-place-indexing.md), [A55](_completed/A55-optional-chaining-and-arena-cyclic-sugar.md) |
| 後続 | – |
| 状態 | todo |
| 起票 | 2026-12-10 |
| 主な影響ファイル | `src/syntax.rs`, `src/syntax_codec.rs`, `src/frontend_cache.rs`, `src/parser.rs`, `src/formatter.rs`, `src/check/checker_expr.rs`, `src/computation.rs`, `src/anonymous_union.rs`, `src/semantic.rs`, `src/warnings.rs`, `tests/arena.rs`, `tests/formatter.rs`, `tests/typed_holes.rs`, `tests/fixtures/arena/Main.tz`, `tests/features.mjs`, `docs/language/05-control-and-expressions.md` |

## 実装者向け早見

- **範囲**: (1) キー（またはハンドル・添字）を左、コンテナを右に記述する優先順位 16 の後置ルックアップ演算子 `key@[container]`（通常・左辺プレース添字）および `key?@[container]`（`Maybe` 短絡オプショナル添字）を導入する。(2) プレースホルダー変数を導入することなく、`Maybe` を伴うグラフ走査 `h1?@[list]?.next?@[list]?.next?@[list]?.value`、非 `Maybe` の循環グラフ走査 `h1@[ring].next@[ring].next@[ring].value`、および左辺プレース更新 `h1@[ring].next@[ring].value += 10`・`let (n1, n2) = ref mut (h1, h2)@[list]` をすべて左から右の語順で記述可能にする。
- **最初に読む**: `src/parser.rs` の後置演算子ループ（`postfix`・`optional_chain_ahead`）、`src/check/checker_expr.rs` の `index_access_with_spine`・`optional_index_expression`・`check_assign_target`・`compound_assign`。
- **最初に書くテスト**: `tests/arena.rs` に `h1?@[list]?.next?@[list]?.value` の短絡評価テスト、`h1@[ring].next@[ring].value` の読み書きテスト、`ref h@[g]` / `ref mut h@[g]` / `ref mut (h1, h2)@[g]` の借用テスト、左から右の評価順序検証（`key` → `container`）、および次行先頭の属性 `@inline` や型付きホール `?` と衝突しない構文テスト。

## 目的

従来の添字構文 `container[key]` およびオプショナル添字 `container?[key]` はコンテナを外側に前置包囲する形式のみであるため、世代付きハンドル `Arena.Handle` や連想コンテナのキーを多段に追跡する際に `list?[list?[list?[h1]?.next]?.next]?.value` や `ring[ring[ring[h1].next].next].value` のように思考順と逆転した多重ネストが発生していた。
英語の *"key at container"*（`Arena.at` と同一語源）に対応する後置ルックアップ演算子 `@[container]`・`?@[container]` を追加し、プレースホルダー変数や暗黙コンテキストを一切導入せずに、C# の `n1.Next?.Next?.Value` と同一の左から右の語順で安全にグラフ走査・部分更新を行えるようにする。

## 着手条件と停止条件

### 着手条件

- PR #277（`C24` の `Arena` プレース添字・多成分排他借用添字、および `A55` のオプショナル連鎖 `?.`・`?[`）が `main` にマージ済みであること。
- `ExprKind` に新規バリアントを追加するため、`src/frontend_cache.rs` の `FRONTEND_FORMAT` を `+1` 更新し、`src/syntax_codec.rs` のエンコード・デコードおよび網羅テストを同期すること。

### 停止条件

- 既存の属性構文（`@inline`、`@checked`、`@packed`、`@soa`、`@requires`、`@ensures` 等）や型付きホール `?`（`E1030`）の構文解析結果が 1 件でも変化した場合。
- `tsuzuri fmt` の整形ラウンドトリップ（再パース時の AST フィンガープリント一致）が崩れた場合。
- 左から右の評価順序（`key` → `container`、代入時は `rhs` → `key` → `container`）に反する評価が発生した場合。

## 現状

- `src/lexer.rs` では `@` は単一文字トークン `TokenKind::At` として字句解析され、宣言頭・式頭の属性指定にのみ使用されている。式の直後に現れる `@` は現在すべて構文エラー（`E0002`）となるため、既存コードとの意味衝突は存在しない。
- `A55` で導入された `?.field` および `?[key]` は、直前の式終端と空白ゼロで隣接するトークンのみを後置演算子として受理することで、型付きホール `?` との曖昧性を完全に排除している。

## 変えてはいけない意味

- 既存の `container[key]`・`ref container[a..b]`・`ref mut container[a..b]`・`container?[key]` の構文・評価順序・境界検査・借用規則・生成 IR。
- 宣言および式先頭の属性（次行にオフサイド配置された `@checked (...)` 等を含む）の構文解析。
- 型付きホール `?`・`?name`・`f ?`・`(? )` の `E1030` 診断。

## 仕様

### 1. 字句・構文規則（優先順位 16・左結合後置演算子）

- **密着条件（空白ゼロ隣接）**:
  - **`expr@[container]`**: `TokenKind::At` が直前の式終端と空白なしで隣接（`at.span.start == expr.span.end`）し、かつ直後に `TokenKind::LeftBracket` が空白なしで隣接（`lb.span.start == at.span.end`）する場合のみ、`ExprKind::PostfixAt(Box<Expr>, Box<Expr>)`（`(key, container)`）として解析する。
  - **`expr?@[container]`**: `TokenKind::Question`・`TokenKind::At`・`TokenKind::LeftBracket` の 3 トークンが直前の式終端からすべて空白なしで連続する場合のみ、`ExprKind::OptionalPostfixAt(Box<Expr>, Box<Expr>)`（`(key, container)`）として解析する。
  - 直前に空白や改行がある場合（例: 次行の `@checked (x + 1)` や関数引数 `f ?`）は後置演算子として解析しない。
  - 角括弧内が空（`x@[]`・`x?@[]`）の場合は `E0002`（`"expected a container expression inside '@[...]'"`）を報告する。
- **単項前置借用との結合**:
  - 優先順位 16（後置）は優先順位 15（単項 `ref`・`ref mut`・`deref`）より強く結合するため、`ref h@[g]` は `ref (h@[g])`、`ref mut h@[g]` は `ref mut (h@[g])`、`ref mut (h1, h2)@[g]` は `ref mut ((h1, h2)@[g])` と解釈される（`ref g[h]` と完全に対称）。
- **フォーマッター規約**:
  - `tsuzuri fmt` は `expr@[container]` および `expr?@[container]` の空白ゼロ隣接を保持して出力する。

### 2. 型検査・評価順序・借用規則

- **通常後置ルックアップ `key@[container]`**:
  - **対象型**: `container[key]` が受理するすべての要素・プレース・ビュー添字（組み込み 6 型、`Arena` 単一ハンドルおよび多成分タプルハンドル、`Map`、`HashMap`、`Matrix`、`Tensor`、利用者定義 `Index` / `IndexMut` / `IndexBorrowMut`）を受理する。ただし範囲スライス構文（`..` 等）はキーではないため対象外とする。
  - **左から右の評価順序**:
    1. 先に左側の `key` を 1 回評価し、副作用や借用を含みうる場合は合成一時変数 `$at.key.` に束縛する。
    2. 次に右側の `container` を評価し、`$at.key.` を用いて `container[$at.key.]` と同一の型検査・境界検査・`ref` 吸収規則（D-66d）・`Rc` / `Arc` 読み取り自動参照外し（`A54`）を適用する。
  - **左辺プレース代入・複合代入・タプル一括代入**:
    - `h@[g] = rhs`、`h@[g].field = rhs`、`h@[g].count += rhs`、および `(h1@[g], h2@[g]) = pair` を受理する。
    - 単純代入 `h@[g] = rhs` では `EVL-012` に従い `rhs` → `h` → `g` の順で評価する。これにより `h1@[g].value = h2@[g].value + 1` も借用競合（`E1014`）なしで成立する。
    - タプル一括代入の静的重複検査（`extract_static_assign_path`）でも `g[h]` と同様に重複プレース `(h@[g], h@[g]) = ...` を `E1014` で拒否する。
- **オプショナル後置ルックアップ `key?@[container]`**:
  - **左から右の短絡評価**:
    1. 先に左側の `key` を 1 回評価する（`ref` / `Rc` / `Arc` は読み取り自動参照外しするが、`Map<ref K, V>` 等の参照キー型に必要な参照は保持する）。
    2. `key` の型が `Maybe<K>` であり、その実行時値が `Maybe.None` である場合は、**右側の `container` を一切評価せず直ちに `Maybe.None` に短絡**する。
    3. `key` が `Maybe.Some k`（または非 `Maybe` 型 `k`）のときのみ右側の `container` を評価する。`container` が `Maybe<C>` で `Maybe.None` なら `Maybe.None` に短絡し、`Maybe.Some c`（または非 `Maybe` 型 `c`）であれば `A55` の `c?[k]` と同一の安全な要素検索（`Arena`、配列、固定長配列、`Vec`、リスト、`Map`、`HashMap`、ジェネリック `Copy<'a>` 制約考慮）を実行する。

## 設計

- `ExprKind` に `PostfixAt(Box<Expr>, Box<Expr>)` および `OptionalPostfixAt(Box<Expr>, Box<Expr>)` を追加する（タプル構造体や `Box` により `ExprKind` のバイトサイズを増加させない）。
- `src/check/checker_expr.rs` では、既存の `index_access_typed` / `Arena` プレース添字経路および `optional_index_concrete_pair` を共通ヘルパー化して再利用し、`container` 先行評価と `key` 先行評価の順序差のみを入口のホイスティングで吸収する設計とする（重複ロジックを作らない）。
- `grep -rn "OptionalIndex" src/` で全走査パス（`syntax.rs`, `syntax_codec.rs`, `parser.rs`, `formatter.rs`, `computation.rs`, `anonymous_union.rs`, `semantic.rs`, `warnings.rs`, `check/checker_expr.rs`）を網羅更新する。

## 実装手順

1. `src/syntax.rs`・`src/syntax_codec.rs`・`src/frontend_cache.rs`・`src/parser.rs`・`src/formatter.rs` に `PostfixAt`・`OptionalPostfixAt` の構文解析・バイナリ符号化・整形を追加し、`syntax_codec` と `formatter`・`typed_holes` のテストを通す。
2. `src/check/checker_expr.rs`（および関連 AST 走査パス）に読み取り・`ref` / `ref mut` 借用・左辺プレース代入・複合代入・タプル代入・オプショナル短絡評価を実装する。
3. `tests/arena.rs`・`tests/fixtures/arena/Main.tz`・`tests/features.mjs` に E2E テストと境界・診断テストを追加する。
4. `docs/language/05-control-and-expressions.md`（およびコンパニオンリポジトリ `Tsuzuri-Reference` の `operators.md`・`arena.md`）を更新する。

## テスト計画

- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_frontend formatter typed_holes`
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership arena`
- `node scripts/slot.mjs -- cargo build --locked --bin tsuzuri && node tests/features.mjs target/debug/tsuzuri arena`
- 検証項目:
  - `h1?@[list]?.next?@[list]?.next?@[list]?.value`（有効経路・途中 `None`・削除済みハンドルの全ケース）
  - `(Maybe.None : Maybe<Arena.Handle<Node>>)?@[side_effect_arena ()]` で右辺が評価されないこと（副作用カウンタが 0）
  - `(log "key" h)@[log "container" g]` で `"key"` → `"container"` の順に評価されること
  - `h1@[ring].next@[ring].value += 10`、`let (a, b) = ref mut (h1, h2)@[list]`、および重複タプル代入 `(h@[g], h@[g]) = (1, 2)` の `E1014` 拒否
  - 複数行ブロックで前の行の式の次行に `@checked (x + 1)` を書いたプログラムが従来どおり属性として解析されること

## ドキュメント

- `docs/language/05-control-and-expressions.md`（演算子優先順位表・`Arena` 節・オプショナル連鎖節）および統合時の `docs/language.md`
- `Tsuzuri-Reference` の `docs/expressions/operators.md`・`docs/stdlib/memory/arena.md`

## 受け入れ条件

- [ ] `key@[container]` と `key?@[container]` が左から右の評価順（`?@[` は `key == None` で右辺未評価短絡）で動作する
- [ ] `ref h@[g]`・`ref mut h@[g]`・`ref mut (h1, h2)@[g]`・`h@[g] = v`・`h@[g].field += v` がプレースとして機能し、所有権・借用規則（`E1013` / `E1014`）を完全に維持する
- [ ] 既存の属性 `@...` および型付きホール `?` の構文解析・診断が一切変化しない
- [ ] `tsuzuri fmt`・`syntax_codec`・native / WebAssembly（`-O0` / `-O3`）の E2E テストがすべて通過する

## 落とし穴

- オフサイドブロック内で改行を挟んで次行に属性 `@checked` が来るケースを誤って後置演算子に吸い込まないよう、`at.span.start == left.span.end` と `lbracket.span.start == at.span.end` の両方の空白ゼロ隣接検査を必ず入れること。
- `Map<ref K, V>` や `HashMap<ref K, V>` に対して `(k: ref K)?@[map]` を呼ぶ際、`k` の参照を無条件に剥がしすぎて型不一致にしないこと（マップの宣言キー型に合わせて正規化する）。

## 対象外

- 角括弧内の範囲スライス指定（`0..3@[xs]` 等。スライスはキー単体ではなく区間指定であるため従来の `ref xs[0..3]` を使用する）。
