# A44: バイト列リテラル `"..."B` のパターン対応・静的定数化とスライス残りパターン `[head, ..rest]`

| 項目 | 内容 |
| --- | --- |
| ID | A44 |
| 優先度 | P2（バイナリ／テキスト通信プロトコル・CLI 引数解析・字句解析の分岐記述と初期化効率を大きく改善する） |
| 規模 | M |
| 依存 | [A03](A03-match-exhaustiveness.md), [C03](C03-slices.md), ([D06](D06-compile-time-constants.md)) |
| 後続 | – |
| 関連 | [PR12](../../_perfs/_completed/PR12-flat-array-slice-memcpy-and-memcmp.md), [D19](D19-utf8string-zero-copy-bytes-and-validation.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roc-redis` を参考にした Redis 実装と SLOC・IR 比較検証から起票） |
| 承認 | 承認済み（2026-12-09、`..` / `..ident` 残りスライスパターン・`ref ['a]` 共有スライス束縛・`"..."B` 静的バイト定数化および `\xHH` バイトエスケープを採用） |
| 改善する劣位 | `"OK"B` 等のバイト列リテラルが `match` パターンに書けず（`E0002`）、式位置でも要素ごとの `store i8` 列に展開される。また配列／スライスパターンに可変長残り束縛 `[x, ..rest]` がなく、プロトコル接頭辞や CLI オプション列の分解に添字ループが要る |
| 主な影響ファイル | `src/parse_control.rs`, `src/parser.rs`, `src/syntax.rs`, `src/formatter.rs`, `src/check/checker_expr.rs`, `src/control.rs`, `src/exhaustiveness.rs`, `src/llvm/emitter_expr.rs`, `tests/match_exhaustiveness.rs`, `tests/slices.rs`, `docs/language.md`, `docs/architecture.md` |

## 目的

1. 既存のバイト列リテラル `"..."B`（`[ubyte]`）を `match` / `if let` のパターン位置でも使用可能にし、式位置の `"..."B` も個別要素ストアではなく静的バイト定数からの一括初期化（共有借用文脈ではヒープ確保ゼロ）へ下降させる。
2. 配列 `[T]` および共有スライス `ref [T]` のパターン照合に、最大 1 個の可変長残りパターン（`..` または `..rest`）を導入し、先頭・末尾要素と残りスライスの分解を型安全かつ網羅性検査付きで書けるようにする。

## 現状

- `src/lexer.rs` には既に `'a'B`（`i8u`）と `"ascii"B`（`TokenKind::ByteString`）が存在するが、`src/parse_control.rs` の `pattern_atom`（およびコンストラクタ引数パターン・ガード判定）に `TokenKind::ByteString` が含まれていないため、`match reply with | SimpleString "OK"B -> ...` や `match code with | "ERR"B -> ... | "MOVED"B -> ...` が構文エラー `E0002` になる。
- `src/parser.rs` で `TokenKind::ByteString` は `ExprKind::Integer(byte, "i8u")` の通常配列リテラルへ脱糖されるため、長いテストフィクスチャではバイト数分の AST ノードが作られ、所有配列を作るたびに N 個の `getelementptr` + `store i8` が生成される。
- `PatternKind::Array` は固定要素数 `[p1, p2, p3]` のみに対応しており、`roc-redis` が CLI 引数解析（`["--port", value, .. as rest]`）やフレーム処理（`['+', ..]`）で使っている先頭・残り分解が書けず、Tsuzuri 版では手書きのインデックスループや比較ヘルパーが必要だった。

## 仕様（案）

- **1. バイト列リテラル `"..."B` のパターン対応と静的データ化**:
  - パターン位置の `"..."B` は `[ubyte]` および `ref [ubyte]` に対して照合でき、意味論上は固定長バイト列との長さ一致＋全バイト一致（`@memcmp` 下降可）と等価にする。網羅性検査（`src/exhaustiveness.rs`）でも該当長の配列パターンと同様に扱い、`[ubyte]` 全体に対してはワイルドカードまたは全長さ網羅がない限り非網羅（`E1021`）とする。
  - 式位置の `"..."B` は専用ノードまたは静的データ参照として保持し、所有 `[ubyte]` が必要な位置では静的定数 `[N x i8]` からの 1 回の確保＋`@llvm.memcpy`（空 `""B` は空配列）、共有スライス `ref [ubyte]` で足りる借用位置ではヒープ確保ゼロで静的定数を直接指す記述子とする（不変借用のため書き換え不能）。
- **2. 配列・スライスの残りパターン（Rest / Subslice Pattern）**:
  - 配列パターン `[ ... ]` 内に高々 1 個の `..`（破棄）または `..ident`（残り束縛。または `.. as ident` のうち Tsuzuri の既存記法と最も整合する 1 形式を着手前に確定）を書けるようにする：
    - 先頭一致: `[first, second, ..rest]`（長さ `>= 2` に一致し、`rest` は `[2 ..< len]`）
    - 末尾一致 / 両端一致: `[..init, last]`、`[head, ..middle, last]`（長さ `>= prefix + suffix` に一致）
  - `rest` の束縛型は**共有スライス `ref ['a]`**（ヒープ確保・要素コピーゼロ）とし、所有権検査では scrutinee の場所からの共有借用として追跡する（A37 / C03 のスライス借用と同一寿命規則。一時値を scrutinee にした場合は `match` 式の腕のスコープ内でのみ有効で、腕の外へ `rest` を返すと `E1013`）。
  - **網羅性・到達不能検査（`src/exhaustiveness.rs`）**: 最小長条件（`>= k`）と固定長パターン（`== k`）の組み合わせを正確に扱い、例えば `| [] -> ... | [head, ..tail] -> ...` が完全網羅と判定されるようにする（[NS04](NS04-irrefutable-binding-patterns.md) により単一束縛の `let [x, ..xs] = arr` は長さ 0 が欠けるため `E1021` となる）。

## 設計

1. `src/syntax.rs`・`src/parser.rs`・`src/parse_control.rs`・`src/formatter.rs`（および `syntax_codec.rs` のフロントエンドキャッシュ版番号）を更新し、パターン内の `ByteString` と配列パターン内の単一 rest 要素を表現・整形できるようにする。
2. `src/check/checker_expr.rs`・`src/control.rs`・`src/ownership/checker_body.rs` で rest スライスの型付け（`ref ['a]`）、オフセット計算、借用寿命追跡を実装する。
3. `src/exhaustiveness.rs` の配列コンストラクタ空間を固定長 `Exact(n)` と下限長 `AtLeast(n)` を扱えるよう拡張する。
4. `src/llvm/emitter_expr.rs` で `ByteString` の静的定数生成とパターン比較（`@memcmp`）を出力する。
5. `docs/language.md`・`Tsuzuri-Reference` を更新する。

## テスト計画

- `"OK"B`・`""B`・エスケープ入り `"\r\n\x00\xff"B` のパターン一致、共用体内の `SimpleString "PONG"B` の照合、および網羅性エラー `E1021`／到達不能警告 `W1003` を検証する。
- `[ ]` + `[head, ..tail]` の網羅判定、`[a, b, ..mid, z]` の両端照合（最小長ちょうどで `mid` が空スライスになる境界を含む）、一時値 scrutinee から `tail` を外へ逃がした際の `E1013` 拒否、配列パターン内に `..` を 2 個書いた際の構文エラーを検証する。
- `ref [ubyte]` 引数へ `"PING\r\n"B` を渡した際にヒープ確保が 0 回（`Alloc.count`）であることを確認する。

## 受け入れ条件

- [x] `"..."B` が `match` / `if let` のパターン位置で使え、式位置でも静的定数ベースで効率よく下降する。
- [x] `[head, ..rest]`・`[..init, last]`・`[head, ..mid, last]` がヒープ確保ゼロの `ref ['a]` スライスとして束縛され、網羅性検査（`[]` + `[x, ..xs]` 等）と借用検査が正確に機能する。
- [x] `tsuzuri fmt`・フロントエンドキャッシュ・LSP・native / WASM（`-O0` / `-O3`）の全テストが通過する。
- [x] `docs/language.md`・`Tsuzuri-Reference` が更新されている（バッチトレイン規約に従い分割章ソース `docs/language/03-types-and-memory.md`・`docs/language/05-control-and-expressions.md`・`docs/architecture/03-frontend-and-types.md` を更新済み）。

## 実装と検証（2026-12-09）

- **実装概要**:
  - 字句解析・構文解析・AST・キャッシュ・整形: `'...'B`・`"..."B` における 2 桁 16 進バイトエスケープ `\x00`〜`\xff` を `src/lexer.rs` に追加し、`ExprKind::ByteString(Box<[u8]>)`・`TypedExprKind::ByteString(Box<[u8]>)`・`PatternKind::ArrayRest(Box<ArrayRestPattern>)` を導入（`FRONTEND_FORMAT = 49`）。パターン位置での `"..."B` 照合および配列パターン内の単一残り要素 `..` / `..ident` の解析・バイナリキャッシュ符号化・`tsuzuri fmt` 往復一致に対応。
  - 型検査・所有権・定数評価: `src/control.rs` で残り要素を `TypedExprKind::Slice` による共有スライス `ref ['a]` として検査対象から共有借用し、一時値からの脱出（`E1013`）や借用中の所有者変更（`E1014`）を正確に検出。`const` / `const def`・範囲解析・匿名共用体・全エディションの暗黙共有借用と統合。
  - 網羅性・到達不能検査: `src/exhaustiveness.rs` に `Constructor::ArrayAtLeast { prefix, suffix, min_len }` を導入し、`ArrayLen` との直和分割および `And` パターン交差を実装して `[]` / `""B` + `[head, ..tail]` の完全網羅判定と `W1003` 到達不能警告を実現。
  - LLVM コード生成: `src/llvm/emitter_expr.rs`・`src/llvm_frame.rs`・`src/llvm_control.rs` で `"..."B` を `private unnamed_addr constant [N x i8]` として出力し、共有借用文脈では `Frame::String` によりヒープ確保ゼロ、所有配列生成時は 1 回の確保＋`@llvm.memcpy`（排他変更時は動的ヒープ再配置）へ下降させ、PR28 の長さ `switch`＋ワード比較 Trie とも統合。
- **検証結果**:
  - `cargo fmt --all -- --check` および `cargo clippy --locked --workspace --lib --bins -- -D warnings`: PASS
  - `cargo nextest run --locked --lib syntax_codec`（19/19 PASS）、`--test suite_frontend`・`--test suite_ownership` 全件 PASS
  - `node tests/features.mjs target/debug/tsuzuri slices`（Native / WASM × `-O0` / `-O3` 全 12 ケース PASS）および `tsuzuri test tests/fixtures/slices`（`Alloc.since` 確保 0 回検証 PASS）

## 対象外

- 連結リスト `[| ... |]` パターンの変更（既に `h :: t` コンスパターンが存在するため対象外）。
- スライス残りパターンでの排他スライス `ref mut ['a..]` 束縛（[A42](A42-mutable-union-match-binding.md) 完了後に別途必要なら検討）。
