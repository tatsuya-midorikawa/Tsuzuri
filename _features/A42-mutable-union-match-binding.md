# A42: `ref mut` 共用体（`union`）の `match` における可変ペイロード束縛

| 項目 | 内容 |
| --- | --- |
| ID | A42 |
| 優先度 | P2（状態機械・複数バックエンドのディスパッチ・バッファ保持型共用体の重複コードを大幅に減らせる） |
| 規模 | M |
| 依存 | [A02](_completed/A02-union-types.md), [A13](_completed/A13-exclusive-borrow-fields.md), [A39](_completed/A39-field-exclusive-borrow.md) |
| 後続 | – |
| 関連 | [A17](_completed/A17-last-use-move.md), [A31](_completed/A31-in-place-writes-keep-stored-borrows.md), [NS06](_completed/NS06-if-let-conditional-binding.md) |
| 状態 | todo |
| 起票 | 2026-12-06（`roc-deflate` を参考にした DEFLATE 実装と `libdeflate` v1.25 の比較検証から起票） |
| 承認 | 要確認（構文の選択: `ref mut` scrutinee で自動的に `ref mut` 束縛する match ergonomics か、パターン側の明示的 `ref mut x`／`mut x` 記法か） |
| 改善する劣位 | 複数の可変状態を 1 つの `union`（例: 圧縮器の `Fast` / `Lazy` / `Optimal` 状態）にまとめて `ref mut` で渡しても、`match` のペイロードが常に共有参照／不変束縛になり、ケースの中身をインプレース更新できない（`E1014`） |
| 主な影響ファイル | `src/parser.rs`, `src/check/checker_expr.rs`, `src/ownership/checker_body.rs`, `src/llvm_control.rs`, `tests/unions.rs`, `tests/ownership.rs`, `docs/language.md`, `docs/architecture.md` |

## 目的

排他参照 `ref mut U`（および `let mut` の共用体に対する排他借用 `match ref mut u with ...`）の `match`（および `if let`）において、一致したケースのペイロードを排他参照 `ref mut P` として束縛できるようにする。これにより、タグ付き共用体が保持する状態・配列・レコードをケースごとにそのままインプレース更新できるようにする。

## 現状

- 現在、排他参照 `comp: ref mut Compressor` に対して `match comp with | Compressor.Fast st -> ...` と書くと、ペイロード束縛 `st` は共有参照／不変束縛として扱われ、`st` を `ref mut FastState` 引数へ渡したりフィールドを書き換えたりすると `E1014`（`mutable access requires 'let mut' or an exclusive reference`）で拒否される。
- 今回の DEFLATE 実装では、`union Compressor = Store | Fast of FastState | Lazy of (LazyState * LazyParams) | Optimal of (OptimalState * OptimalParams)` のような自然な 1 本の圧縮器型で `compress_with :: ref mut Compressor -> ...` を実装しようとしたところ、`E1014` によりコンパイルできず、結局 `Deflate` の関数を 3 分割し `Main.tz` の検証・ベンチマークループを 4 箇所に重複記述する必要があった。
- 一方、レコードのフィールド経路については既に [A39](_completed/A39-field-exclusive-borrow.md) で可変フィールドの排他借用が実装されており、共用体のペイロードだけが非対称な制限として残っている。

## 仕様（案）

着手前に以下の構文選択肢（案 1・案 2）のどちらを採るかを確定する：

- **案 1（scrutinee 追従 / Rust match ergonomics 型）**:
  - `match expr with` の scrutinee の型が `ref mut U` のとき、パターンの変数束縛（入れ子のタプル・レコード分解を含む）は `ref mut Payload` として束縛される（ただしガード式の中は共有参照のみ、またはガードで書き換え不可）。
  - 既存コードへの互換性確認: 現在 `ref mut U` を `match` してペイロードを共有参照として読んでいる既存コードは、`ref mut T` から `ref T` への暗黙再借用（および A40 の参照オペランド）で引き続き通るか、あるいは `E1014`／型不一致が起きないかをコーパス全体で精査する。
- **案 2（パターンでの明示 `ref mut x` 束縛）**:
  - `| Compressor.Fast (ref mut st) -> ...`（記号形式 `&mut st`）のようにパターン側に明示的に書く。scrutinee が `ref mut U` または `let mut` の名前付き場所のときのみ受理し、不変値や共有参照 `ref U` では `E1014` で拒否する。
  - 既存の `match` の型・IR を 1 byte も変えない長所がある。
- **健全性の不変条件（両案共通）**:
  - ペイロードへの排他借用が生存している間、元の共用体 `u` への読み取り・書き込み・タグ変更（`deref u = OtherCase`）・move は `E1014` で禁止する（タグを書き換えるとダングリング／型混乱になるため必須）。
  - タプル分解 `| Compressor.Lazy (st, params) -> ...` のように 1 ケース内に複数フィールドがある場合、互いに素な要素への同時排他借用を許可する（または最初は 1 要素／互いに素なタプル・レコード分解から対応）。
  - 再帰的 `union`（ヒープボックス化された子ノード）も、ボックスの所有ポインタ経由で安全に排他参照を得られるようにする。
  - 借用を格納する書き込み（A31）は、ペイロード経由の書き込み先を元の共用体の所有者に正しく結び付ける。
  - `Drop` を実装する共用体自体（A39 と同じく `Drop` 境界の扱い）への制限方針を明記する。

## 設計

1. 案 1・案 2 の互換性と既存テストへの影響を調べ、決定事項を確定する。
2. `src/parser.rs`（案 2 の場合）および `src/check/checker_expr.rs` で `match` / `if let` のパターン束縛型と可変性を拡張する。
3. `src/ownership/checker_body.rs` で、共用体ペイロードの排他束縛を元の共用体場所からの排他 loan として追跡し、腕本体の中での元共用体の上書き（タグ破壊）を `E1014` で確実に防ぐ。
4. `src/llvm_control.rs` で、`match` のペイロード取り出しが値コピーではなく、共用体スロットのペイロード領域（再帰ノードの場合はボックス内領域）へのポインタ（`getelementptr`）を直接渡すように下降する。
5. `docs/language.md`・`Tsuzuri-Reference` を更新する。

## テスト計画

- `union` が複数ケースに配列・レコード・タプル・再帰ノードを持つとき、`ref mut U` の `match` からペイロードをインプレース更新できること、さらに更新後の値が元の共用体に反映されることを native・WASM の `-O0`・`-O3` で確認する。
- **安全性テスト（必須）**:
  - 腕の中でペイロードの `ref mut` を保持したまま元の共用体 `deref u = OtherCase` でタグを変更しようとするコードが `E1014` で拒否されること。
  - 不変束縛・共有参照 `ref U`・一時値からの可変ペイロード束縛が `E1014` で拒否されること。
  - A31（ペイロード配列へ局所借用を書き込む不正コード）が `E1013` で拒否されること。
  - 既存コード（`ref U` や値 `U` の `match`）の IR が変わらないこと。

## 受け入れ条件

- [ ] `ref mut` 共用体の `match`（および `if let`）で、一致ケースのペイロードをコピーなしで排他借用・インプレース更新できる。
- [ ] ペイロード排他借用中の元共用体のタグ書き換え・再借用・move が `E1014` で確実に拒否される。
- [ ] 再帰的共用体・タプルペイロード・非 `Copy` 要素・A31 借用追跡のすべてで健全性が保たれる（ASan 通過）。
- [ ] `docs/language.md`・`Tsuzuri-Reference` が更新されている。

## 対象外

- ガード式の中でのペイロード破壊的変更。
- 匿名共用体 `(A | B)` の型テストパターン `:? T as x` の可変束縛（必要なら後続チケットで検討）。
