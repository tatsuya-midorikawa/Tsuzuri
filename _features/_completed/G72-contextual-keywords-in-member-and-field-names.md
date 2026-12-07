# G72: レコードフィールド・メンバ名・関数名位置における文脈キーワード（`to`・`downto`）の識別子許可

| 項目 | 内容 |
| --- | --- |
| ID | G72 |
| 優先度 | P2（グラフ辺 `edge.to`・区間 `{ from, to }`・変換関数 `Module.to` で頻発する初見 `E0002` 構文エラーと不自然な改名を解消する） |
| 規模 | S |
| 依存 | [A22](A22-edition-2027-canonical-forms.md), [G05](G05-formatter.md), [G22](G22-diagnostic-v2.md) |
| 後続 | – |
| 関連 | [G69](G69-leading-bitwise-operators-and-multiline-call-help.md), [G31](G31-ai-cost-metrics.md), [C15](../C15-record-field-punning.md) |
| 状態 | done |
| 起票 | 2026-12-07（`langs-bench-dijkstra` 実装時に 3 バリアントすべてで最初に発生した `record Edge { to: i32, dist: i32 }` / `edge.to` の `E0002` と、`std/Slice.tz` の調査から起票） |
| 承認 | 要確認（識別子として許可する文脈位置の範囲：`.` 後・レコードフィールド・`def` 名のみとするか、edition 2028 以降で `to`/`downto` 自体を文脈キーワードへ格下げするかの確定） |
| 改善する劣位 | `src/lexer.rs` で `"to"`・`"downto"` が無条件の予約語トークンになっているため、旧 `for x = a to b` 廃止後も `record Edge { to: i32 }`・`edge.to`・`Slice.to` がすべて `E0002: expected an identifier` で拒否される |
| 主な影響ファイル | `src/lexer.rs`, `src/parser.rs`, `src/parse_control.rs`, `src/formatter.rs`, `src/lsp/`（セマンティックトークン・補完・rename）, `tests/parser.rs`, `tests/formatter.rs`, `docs/language.md`, `docs/architecture.md` |

## 目的

グラフ構造の辺（`record Edge { to: i32, dist: i32 }` / `edge.to`）、区間・スライス・転送記述（`{ from: a, to: b }`）、および変換・範囲コンストラクタ（`Module.to`）などの自然な名前が予約語衝突 `E0002` で弾かれる問題を解消し、人間と AI エージェントの不要なコンパイルエラー往復をなくす。

## 現状

- `src/lexer.rs`（665〜666 行）は `"to" => TokenKind::To`、`"downto" => TokenKind::Downto` を無条件の予約語としてトークン化している。
- 構文解析全体を調査したところ（`grep -rn "TokenKind::(To|Downto)" src/`）、これらが使われている箇所は以下の **2 箇所のみ** である：
  1. `src/parse_control.rs`（609〜611 行）：`for i = start to finish do` / `downto` カウントループ。
  2. `src/parse_control.rs`（1258 行）：`select` 式のアーム `| send VALUE to ch -> ...`。
- それにもかかわらず `to` が全面予約されているため：
  - `langs-bench-dijkstra` の C++ / Rust / Go 実装から素直に `record Edge { to: i32, dist: i32 }` と移植した際、3 つの実装すべてで初回の `tsuzuri check` が `error[E0002]: expected an identifier` で失敗し、`dst` への全面書き換えが必要になった。
  - リポジトリ自身の標準ライブラリ `std/Slice.tz`（53 行）でも、共用体ケース `Axis.To` に対応するコンストラクタ関数を `From` → `Slice.from` と対称な `Slice.to` に命名できず、`Slice.until` という非対称な別名を強いられている。

## 仕様（案）

着手前に以下の案 A・案 B のいずれ（または段階的組み合わせ）を採るか確定する：

- **案 A（全 edition で完全に無曖昧なメンバ・フィールド位置の解禁 — 最小・非破壊）**:
  - 以下の構文上 100% 識別子しか来ない位置で `TokenKind::To` および `TokenKind::Downto`（必要なら構文衝突のない他の文脈語も精査）を識別子として受理する：
    1. `record` 宣言のフィールド名（`record Edge { to: i32 }`）
    2. レコードリテラル・レコード更新 `{ r with to = v }`・レコードパターン `{ to = x }`（および [C15](../C15-record-field-punning.md) の連携条件を確認）のフィールドラベル名
    3. ドット `.` 直後のフィールド投影・モジュールメンバ参照・メソッド呼び出し（`edge.to`、`Slice.to`）
    4. モジュール内 `def` / `fn` / `class` メソッドの宣言名（呼び出し側で `Module.to` と書ける。無修飾ローカル変数 `let to = ...` まで許す場合は案 B と合流）
- **案 B（edition 2027/2028 以降での文脈キーワード格下げ — より一貫性が高くローカル変数 `to` も使用可）**:
  - 旧 `for i = a to b` / `downto` が既に廃止されている edition 2027（または 2028）以降では、`downto` は完全な通常識別子（旧 `for` 誤用時のみ parser が識別子 `"downto"` を見て従来と同じ `E0004` 移行診断を出す！）とし、`to` も `select` の `| send <expr> to <channel> ->` 文脈でのみ認識する文脈キーワード（または `send` アーム区切りの先読み判定）にする。
  - **注意（`select` の `| send VALUE to ch ->` との無曖昧性の確認）**:
    - もし `VALUE` が任意の式だと `send f to ch` が `(f to) ch`（引数 `to` の関数呼び出し！）と衝突する恐れがある！
    - したがって、無修飾の式位置で `to` を識別子にしてしまうと `send f to ch` が曖昧になるため、**式位置の裸の `to` は予約のまま維持し（あるいは `downto` だけ識別子化し）、`to` については案 A の「フィールド名・ドット後メンバ名（`record { to: ... }`・`r.to`・`M.to`）」に限定する** のが文法上 100% 無曖昧（LL(1) 1 トークン決定）かつ `select` を 1 ビットも壊さない最良の設計である！

## 設計

1. `Parser` に `expect_member_ident` / `expect_field_ident` ヘルパーを設け、レコード宣言フィールド・レコードリテラル／更新／パターンラベル・`.` 後メンバアクセス（およびモジュール修飾可能な宣言名）で `Ident` に加えて `To` / `Downto` を識別子文字列 `"to"` / `"downto"` として受理する（`send f to ch` の曖昧性を完全に回避）。
2. [C15](../C15-record-field-punning.md)（同名フィールド省略記法 `{ to }`）と組み合わせる際、裸の変数 `to` が予約語のままだと `{ to: v }` の明示形のみ有効になる点を仕様に明記する。
3. `src/formatter.rs` で `record Edge { to: i32 }`・`edge.to` がそのまま出力・再パース一致すること、および LSP（補完・ホバー・定義ジャンプ・rename・セマンティックトークン）で `.to` がキーワード色ではなくフィールド／プロパティとして正しく扱われることを確認する。
4. `docs/language.md`（予約語と識別子の節）および `Tsuzuri-Reference` を更新する。

## テスト計画

- `record Edge { from: i32, to: i32, dist: i32 }` の定義、構築 `Edge { from: 1, to: 2, dist: 10 }`、レコード更新 `{ e with to = 3 }`、パターン照合 `match e with | Edge { to = dst, .. } -> dst`、フィールド読み書き `e.to` / `e.to = 5`、配列要素 `edges[i].to` が全 edition（または対象 edition）・native / WASM・`-O0` / `-O3` で動作することを `tests/parser.rs` および E2E で検証する。
- **回帰・非干渉テスト（必須）**:
  - `select` の `| send value to channel -> ...`（特にレコードフィールド `| send edge.to to channel -> ...`！）が一意かつ正確にパース・実行されること！
  - edition 2026 の `for i = 0 to 10 do` / `downto`、および edition 2027 以降の同構文に対する `E0004` 診断と `tsuzuri fix` が 1 バイトも変わらず動作すること。
  - `tsuzuri fmt` の往復べき等性と LSP のフィールド補完・rename が `.to` に対して正しく機能すること。

## 受け入れ条件

- [x] `record` フィールド宣言・リテラル・更新・パターンおよび `.to` フィールド／メンバ参照が `E0002` にならず受理される。
- [x] `| send edge.to to ch ->` を含む `select` 構文および旧 `for ... to / downto` の診断・移行と一切競合しない。
- [x] `tsuzuri fmt`・LSP・既存全テストが通過し、`docs/language.md`（分割ソース `docs/language/01-overview-and-declarations.md`）が更新されている（`Tsuzuri-Reference` はワークスペース外リポジトリのため同期対象として記録）。

## 決定事項（実装時、委任で決定）

- 案 A（無曖昧な文脈位置への限定解禁）を採用した。`src/parser.rs` の `member_ident`（`dot_member`・モジュール `def`/`fn`/`extern def`・`class`/`instance` メソッド・`'T.to`）および新設の `field_ident` / `is_field_ident`（`record` フィールド宣言・レコードリテラル先読みおよび本体・レコード更新・レコードパターン・型テスト先読み `{ to:? }`）で `TokenKind::To` および `TokenKind::Downto` を識別子として受理する。
- 無修飾のローカル変数名および裸の式位置では `to`・`downto` を予約語のまま維持したため、`select` の `| send edge.to to ch ->` や `for i = s.from to s.to do` / `downto`、および edition 2027 の `E0004` と 100% 無曖昧に共存する。
- `src/formatter.rs` の `spacing` で `To | Downto` の直後に隣接する `(` / `[` / `[|`（`edge.to[0]`・`fn to(x: i32)` 等）の空白非挿入を保持し、往復べき等性と AST 一致を保証した。
- `src/lsp.rs` で `ident`・`name_token`・`path_chain`・補完区切り判定に `To` / `Downto` を追加し、`textDocument/definition` でフィールド参照 `edge.to` 等の定義ジャンプが機能するようにし、`textDocument/rename` ではフィールド／関数／メソッドに対する `to`・`downto` への改名のみ許可しつつ、ローカル変数等に対する改名は従来通り `-32602` で拒否するようにした。
- 外部リポジトリ `Tsuzuri-Reference` では予約語・文脈キーワードの節へ `to`・`downto` の使用可能位置を同期する必要がある。

## 検証結果

- `cargo fmt --all -- --check`: 成功
- `cargo clippy --workspace --lib --bins -- -D warnings`: 成功（警告 0 件）
- `cargo nextest run --locked --test suite_frontend --test suite_tooling`: `suite_frontend` 544 件および `suite_tooling` 541 件（計 1,085 件、新規 `frontend::g72_contextual_to_and_downto_in_fields_members_and_declarations`・`formatter::g72_formats_contextual_to_and_downto_idempotently`・`lsp::g72_contextual_to_and_downto_lsp_support` を含む）全通過


## 対象外

- `if`・`match`・`let`・`fn` 等の制御構造キーワード全般を任意の変数名として解禁する変更（エラー回復精度を損なうため行わない）。
