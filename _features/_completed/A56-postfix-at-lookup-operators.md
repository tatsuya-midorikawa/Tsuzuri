# A56: 後置ルックアップ演算子（`key@[container]`・`key?@[container]`）

| 項目 | 内容 |
| --- | --- |
| ID | A56 |
| 優先度 | P1（`Arena`・`Map`・配列等の多段間接参照における `list?[list?[list?[h1]?.next]?.next]?.value` の三重入れ子を解消し、左から右への自然な連鎖記述を実現する） |
| 規模 | M |
| 依存 | [C10](C10-shared-ownership.md), [NC18](NC18-multi-axis-bracket-indexing.md), [NC20](NC20-compound-assignment-and-mutable-index-views.md), [C24](C24-arena-inplace-cyclic-and-place-indexing.md), [A55](A55-optional-chaining-and-arena-cyclic-sugar.md) |
| 後続 | – |
| 状態 | done |
| 起票 | 2026-12-10 |
| 主な影響ファイル | `src/syntax.rs`, `src/syntax_codec.rs`, `src/frontend_cache.rs`, `src/parser.rs`, `src/formatter.rs`, `src/check/checker_expr.rs`, `src/computation.rs`, `src/parse_canonical.rs`, `src/warnings.rs`, `crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs`, `tests/arena.rs`, `tests/index_class.rs`, `tests/formatter.rs`, `tests/typed_holes.rs`, `tests/fixtures/arena/Main.tz`, `tests/features.mjs`, `docs/language/05-control-and-expressions.md` |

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
- **関数の実引数との結合**: 空白適用の実引数に置いた括弧付きの項にも後置する。`f (x)@[g]` は `f ((x)@[g])`、`f (h1, h2)@[g]` は `f ((h1, h2)@[g])` である（タプルの実引数に後置が付くのは `@[`・`?@[` だけで、既存の `f (a, b)[0]` の解析は変えない）。
- **単項前置借用との結合**:
  - 優先順位 16（後置）は優先順位 15（単項 `ref`・`ref mut`・`deref`）より強く結合するため、`ref h@[g]` は `ref (h@[g])`、`ref mut h@[g]` は `ref mut (h@[g])`、`ref mut (h1, h2)@[g]` は `ref mut ((h1, h2)@[g])` と解釈される（`ref g[h]` と完全に対称）。
- **フォーマッター規約**:
  - `tsuzuri fmt` は `expr@[container]` および `expr?@[container]` の空白ゼロ隣接を保持して出力する。

### 2. 型検査・評価順序・借用規則

- **通常後置ルックアップ `key@[container]`**:
  - **対象型**: `container[key]` が受理するすべての要素・プレース・ビュー添字（組み込み 6 型、`Arena` 単一ハンドルおよび多成分タプルハンドル、`Map`、`HashMap`、`Matrix`、`Tensor`、利用者定義 `Index` / `IndexMut` / `IndexBorrowMut`）を受理する。ただし範囲スライス構文（`..` 等）はキーではないため対象外とする。
  - **左から右の評価順序**:
    1. 先に左側の `key` を 1 回評価する。評価順が観測されうる組み込み添字の読み取りでは合成一時変数 `$at.key.` に束縛し、呼び出しへ脱糖される添字（`Arena`・`Map`・`HashMap`・利用者定義インスタンス）では呼び出しの実引数順（キー、コンテナ）をそのまま使う（「決定事項」D1）。
    2. 次に右側の `container` を評価し、`container[key]` と同一の型検査・境界検査・`ref` 吸収規則（D-66d）・`Rc` / `Arc` 読み取り自動参照外し（`A54`）を適用する。型検査は、キーの期待型を得るためにコンテナを先に検査する（評価順とは独立）。
  - **左辺プレース代入・複合代入・タプル一括代入**:
    - `h@[g] = rhs`、`h@[g].field = rhs`、`h@[g].count += rhs`、および `(h1@[g], h2@[g]) = pair` を受理する。
    - 単純代入 `h@[g] = rhs` では `EVL-012` に従い `rhs` → `h` → `g` の順で評価する。これにより `h1@[g].value = h2@[g].value + 1` も借用競合（`E1014`）なしで成立する。複合代入 `h@[g] += rhs` は `h` → `g` → `rhs` の順で評価する（「決定事項」D3）。
    - 組み込みの配列・`Vec`・リスト・文字列の要素を書き込み・借用する位置（および非 `Copy` の要素を場所のまま読む位置）で、キーを先に評価すると要素をプレースに保てない場合は `E1005`（kind `postfix_at_place_order`）で拒否する（「決定事項」D2）。
    - タプル一括代入の静的重複検査（`extract_static_assign_path`）でも `g[h]` と同様に重複プレース `(h@[g], h@[g]) = ...` を `E1014` で拒否する。
- **オプショナル後置ルックアップ `key?@[container]`**:
  - **左から右の短絡評価**:
    1. 先に左側の `key` を 1 回評価する（`ref` / `Rc` / `Arc` は読み取り自動参照外しするが、`Map<ref K, V>` 等の参照キー型に必要な参照は保持する）。
    2. `key` の型が `Maybe<K>` であり、その実行時値が `Maybe.None` である場合は、**右側の `container` を一切評価せず直ちに `Maybe.None` に短絡**する。
    3. `key` が `Maybe.Some k`（または非 `Maybe` 型 `k`）のときのみ右側の `container` を評価する。`container` が `Maybe<C>` で `Maybe.None` なら `Maybe.None` に短絡し、`Maybe.Some c`（または非 `Maybe` 型 `c`）であれば `A55` の `c?[k]` と同一の安全な要素検索（`Arena`、配列、固定長配列、`Vec`、リスト、`Map`、`HashMap`、ジェネリック `Copy<'a>` 制約考慮）を実行する。

## 設計

- `ExprKind` に `PostfixAt(Box<Expr>, Box<Expr>)` および `OptionalPostfixAt(Box<Expr>, Box<Expr>)` を追加する（タプル構造体や `Box` により `ExprKind` のバイトサイズを増加させない）。
- `src/check/checker_expr.rs` では、`ExprKind::Index(base, key)` を構文で照合しているすべての箇所（読み取り・`ref` / `ref mut`・代入先・複合代入・連鎖の内側・実引数のプレース判定）に `ExprKind::PostfixAt(key, base)` を同じ腕として足し、`index_access*`・`index_access_typed`・`finish_assign_index_mut`・`compound_assign_indexed` へ `key_first` を渡す。`key_first` は「コンテナをキーの前へ巻き上げる」処理だけを止める（重複ロジックを作らない）。`?@[` は `optional_index_concrete_pair` を共有する。
- `grep -rn "OptionalIndex" src/` で全走査パス（`syntax.rs`, `syntax_codec.rs`, `parser.rs`, `formatter.rs`, `computation.rs`, `warnings.rs`, `check/checker_expr.rs`）を網羅更新する（`anonymous_union.rs`・`semantic.rs` は添字の形を個別に扱っておらず、変更は不要だった）。

## 決定事項（委任で決定、2026-12-10）

- **D1 キー先行評価の実現方法**: 仕様の案は「キーを常に `$at.key.` へ束縛して `container[$at.key.]` を検査する」だった。実装は、`container[key]` の検査経路をそのまま使い、順序だけを切り替える形にした。理由: (1) 呼び出しへ脱糖される添字（`Arena.at key (ref g)`・`Index.index key self`・`IndexMut.index_mut key value self`）は実引数がキー、コンテナの順なので、`container[key]` がコンテナを前へ巻き上げている処理を止めるだけでキー先行になり、単純なコンテナでは `container[key]` と同一の IR になる。(2) キーを先に型検査するとコンテナからの期待型（`Map` のキー型、行列のキーのヒント）が使えなくなる。(3) 非 `Copy` の場所式のキー（`name@[map]`）を `let` へ束縛するとムーブになる。組み込みの添字（`TypedExprKind::Index` はコンテナ、キーの順に評価される）だけは、評価順が観測されうるとき（キーが定数でなく、コンテナが単純な場所でなく、かつキーとコンテナの両方が純粋な読み取りではないとき）にキーを `$at.key.` へ束縛する。
- **D2 `postfix_at_place_order`（`E1005`）の新設**: D1 の束縛はブロックを作るので、要素はプレースでなくなる。組み込みの要素を書き込み・借用する位置（代入の左辺・複合代入・`ref`・`ref mut`）と、非 `Copy` の要素を場所のまま読む位置では、ブロックにできない。参照を取ってから参照外しする形（`deref { let k = key; ref mut c[k] }`）は、リスト・`Vec` の要素の排他借用の禁止など、プレースの形で判定している規則をすり抜けるので採らなかった。コンテナ先行で評価する形は停止条件（左から右の評価順序に反する評価）に当たる。そこで、この組み合わせだけを新しい kind で拒否し、キーを `let` で先に束縛する書き方を案内する。該当するのは「コンテナ式が変数・フィールド・参照外しの連鎖でなく、かつキーかコンテナが関数呼び出しやブロックを含む」場合だけで、`j@[i@[rows]] = v` のような純粋なキーの入れ子は受理する。
- **D3 複合代入の順序**: 仕様は単純代入の順序（`rhs` → `key` → `container`）だけを定めていた。複合代入 `key@[t] += rhs` は `key` → `t` → `rhs` とした。`t[key] += rhs` が `t` → `key` → `rhs`（右辺は読み出しと書き込みの間）なので、キーとコンテナだけを入れ替えた形である。コンテナの部分を巻き上げる場合、キーの局所変数は `$compound.key.` でなく `$at.key.` にする（所有権検査は `$compound.key.` の束縛の時点で対象の排他借用を検査するので、対象の束縛より前には置けない）。
- **D4 ハンドル組**: `(h1, h2)@[g]` は、タプルをキーとする `Index`・`IndexBorrowMut` のインスタンス（`g[h1, h2]` と同じもの）で解決する。構文の追加はない。
- **D5 `?@[` の型検査**: コンテナを先に型検査して `Map`・`HashMap` のキー型をキーのヒントにし、型付きの木ではキーの `Maybe` の分岐を外側、コンテナの評価と検索を内側に置く。`Maybe` でないキーは、キーとコンテナが純粋な読み取りでなければ `$at.key.` へ束縛する（場所式は共有借用で束縛し、ムーブしない）。
- **D6 VS Code の文法**: `vsc/syntaxes/tsuzuri.tmLanguage.json` の演算子の規則は `?` を既に含み、`@` は `@checked` などの列挙した属性だけに色を付ける。`@[` の `@` に範囲名が付かないだけで、誤った色付けは起きないので、文法は変更しなかった。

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

- [x] `key@[container]` と `key?@[container]` が左から右の評価順（`?@[` は `key == None` で右辺未評価短絡）で動作する
- [x] `ref h@[g]`・`ref mut h@[g]`・`ref mut (h1, h2)@[g]`・`h@[g] = v`・`h@[g].field += v` がプレースとして機能し、所有権・借用規則（`E1013` / `E1014`）を完全に維持する
- [x] 既存の属性 `@...` および型付きホール `?` の構文解析・診断が一切変化しない
- [x] `tsuzuri fmt`・`syntax_codec`・native / WebAssembly（`-O0` / `-O3`）の E2E テストがすべて通過する

## 落とし穴

- オフサイドブロック内で改行を挟んで次行に属性 `@checked` が来るケースを誤って後置演算子に吸い込まないよう、`at.span.start == left.span.end` と `lbracket.span.start == at.span.end` の両方の空白ゼロ隣接検査を必ず入れること。
- `Map<ref K, V>` や `HashMap<ref K, V>` に対して `(k: ref K)?@[map]` を呼ぶ際、`k` の参照を無条件に剥がしすぎて型不一致にしないこと（マップの宣言キー型に合わせて正規化する）。

## 対象外

- 角括弧内の範囲スライス指定（`0..3@[xs]` 等。スライスはキー単体ではなく区間指定であるため従来の `ref xs[0..3]` を使用する）。

## 実装と検証（2026-12-10）

- **構文木・バイナリ符号化・パーサー・フォーマッター（`src/syntax.rs`, `src/syntax_codec.rs`, `src/frontend_cache.rs`, `src/parser.rs`, `src/formatter.rs`, `src/parse_canonical.rs`, `src/computation.rs`, `src/warnings.rs`）**:
  - `FRONTEND_FORMAT` を `57` に更新し、`ExprKind` に `PostfixAt(key, container)`・`OptionalPostfixAt(key, container)` を追加して `syntax_codec` のタグ `60`・`61`（総数 `62`）と `round_trips_every_variant` を同期した。
  - 後置ループは、直前の式の終端と `@`、`@` と `[` が空白なしで隣接する場合だけ `@[` を、`?`・`@`・`[` がすべて隣接する場合だけ `?@[` を受理する。角括弧の中はコンテナ式 1 個で、0 個・2 個以上は `E0002`（`expected a container expression inside '@[...]'`）である。次行の `@checked (...)`・`@inline`、空白を挟んだ `x @[c]`・`x@ [c]`・`x? @[c]`、型付きホール（`?@[xs]` のキー、`0@[?]` のコンテナ、`f ?`）の解析と診断は変わらない。
  - フォーマッターは `@` の開始位置をヒントに持ち、`@` の両側を空白なしで出力する（`?@[` の `?` は A55 のヒントを使う）。
- **型検査（`src/check/checker_expr.rs`, `crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs`）**:
  - `ExprKind::Index(base, key)` を構文で照合していた箇所に `ExprKind::PostfixAt(key, base)` を足し、`key_first` を `index_access*`・`index_access_typed`・`finish_assign_index_mut`・`compound_assign_indexed` へ渡した。`key_first` は、コンテナをキーの前へ巻き上げる処理を止める（決定事項 D1・D3）。単純なコンテナでは `container[key]` と同一の IR になる（`tests/arena.rs` が両者の IR の一致を検査する）。
  - 組み込みの添字は、評価順が観測されうるときにキーを `$at.key.` へ束縛し、プレースが必要な位置では `postfix_at_place_order`（`E1005`）で拒否する（決定事項 D2）。
  - `key?@[container]` は `optional_postfix_at_expression` が、キーの `Maybe` の分岐の内側でコンテナを評価する木を作る。検索は A55 の `optional_index_concrete_pair` を共有する（決定事項 D5）。
- **検証**:
  - `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings`
  - `cargo nextest run --locked --lib`（863 件）、`--test suite_frontend`・`--test suite_ownership`・`--test suite_types` の全件。`suite_frontend` の `explain::the_docs_list_every_kind` と `node tests/repo_kb.mjs` は、`docs/language.md` の診断 kind の生成ブロックに `postfix_at_place_order` が無いことだけで失敗する（バッチトレインの統合時に `node scripts/gen-docs.mjs` で更新する）。
  - 追加した検査: `tests/arena.rs` `a56_postfix_at_lookup_places_borrows_and_diagnostics`（プレース・借用・タプル代入・`E0002`・`E1005`・`E1013`・`E1014`、ブラケット形との IR の一致）、`tests/index_class.rs` `postfix_at_evaluates_the_key_before_the_container`（インスタンス・配列・`Arena`・`?@[` の評価順を `-O0`・`-O3` の実行で検査）、`tests/formatter.rs` `a56_formats_postfix_at_lookups_idempotently`、`tests/typed_holes.rs` `a56_typed_holes_and_attributes_coexist_with_postfix_at`。
  - `node tests/features.mjs target/debug/tsuzuri arena`（native・WebAssembly の `-O0`・`-O3`。`arena_postfix_at_lookup` が走査・短絡・評価順の記録 `12345678`・プレース更新・安全な検索を検査する）。
- **文書**: `docs/language/05-control-and-expressions.md`（「後置ルックアップ演算子」の節、演算子の優先順位の表、`Arena` の節）。`docs/language.md` と診断 kind の生成ブロックは統合時に更新する。`Tsuzuri-Reference` は `docs/expressions/operators.md`・`docs/stdlib/memory/arena.md`・`docs/compiler/diagnostics.md`・`docs/syntax/lexical-structure.md`・`docs/overview/comparison.md` を同期した。

## レビュー指摘の反映（2026-12-10）

独立レビュー（読み取り専用、探針プログラムの実行つき）の指摘を反映した。健全性の穴はなく、評価順序の違反 1 件と誤った拒否 4 件である。決定事項 D1・D2 を次のとおり改めた（委任で決定）。

- **評価順序の違反（修正）**: 書き込み・`ref mut` の位置で、コンテナが `let mut` の参照の参照外し（`{ r = ref mut ys; 0 }@[deref r] = 50`）のとき、キーが参照を付け替えてもコンテナを先に評価していた。「単純なコンテナ」の判定を、読み取りと同じ `is_simple_index_place`（変数・フィールド・不変の束縛の参照の参照外し）に統一し、それ以外で順序が観測されうる組み合わせは `postfix_at_place_order` で拒否する（`=`・`+=`・`ref mut`・フィールド代入で同じ）。
- **順序が観測されない組み合わせの受理（D2 の改訂）**: キーが定数か不変の局所だけを読む式（フィールド・長さ・組み込みの整数と真偽値の演算）なら、いつ評価しても値が同じなので拒否しない（`k@[rows[i + 0]] = 7`、`k@[(pick (ref mut h)).items] = 9`）。これで help「キーを不変の `let` に束縛する」は、拒否されたすべての場合の解決になる。純粋の判定（`is_pure_index_key`）は組み込みの算術を含む。
- **コンテナを変更するキーの受理（D1 の改訂）**: 値を読む組み込みの検索は、作用を持つキーを常に `$at.key.` へ束縛してからコンテナを読む（`(grow (ref mut xs))@[xs]`）。呼び出しへ脱糖される検索（`Index`・`IndexMut`・`IndexBorrowMut`・複合代入）は、所有権検査が呼び出しのキーの実引数の間コンテナを貸すので、作用を持つキーを呼び出しの前で `$at.key.` へ束縛する（`bind_key_first`。代入は右辺、キーの順）。`key?@[container]` は `Copy` のキーを値で束縛する。組み込みの要素を場所のまま使う位置で、変数などの単純なコンテナをキーが変更する場合は `E1014` のままで（コンテナを先に貸すため）、文書をその内容に改めた。
- **その他**: `key?@[container]` を `ref` の仮引数の実引数にできるようにした。`const` の初期化子で `key@[container]` を受理する（`src/constants.rs`。`ExprKind` の別名越しの `match` はほかに無いことを確かめた）。`?@[` の非対応型の診断は `'?@[...]'` と出す。末尾からの位置 `(^1)@[xs]` は `E0002` で、文書に対象外と明記した（`key_first` 専用の `FromEnd` の分岐は無く、取り除くものはなかった）。
- **検査**: `tests/arena.rs` の `a56_postfix_at_lookup_places_borrows_and_diagnostics` に、付け替えできる参照越しの書き込み・借用・複合代入の拒否（help の文言を含む）、不変のキーと算術・呼び出しを含むコンテナの受理、コンテナを変更するキー（配列・`HashMap`・`Arena` の借用・`?@[`）、`ref` の実引数、`const`、`E1014`、`(^1)@[xs]`、診断の文言を足した。`tests/index_class.rs` の `postfix_at_reads_the_container_after_a_key_that_changes_it` が、参照の付け替え・コンテナの変更・代入と複合代入の順序・削除済みハンドルの `?@[` の連鎖を `-O0`・`-O3` の実行で検査する。
