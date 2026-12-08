# A46: 共用体（`union`）宣言への名前付き region 対応によるゼロコピー値表現

| 項目 | 内容 |
| --- | --- |
| ID | A46 |
| 優先度 | P1（受信バッファや入力テキストをコピーせず直接参照するゼロコピープロトコル値・トークン・AST を型安全に表現できる） |
| 規模 | L |
| 依存 | [A02](A02-union-types.md), [A09](A09-named-lifetimes.md), [A12](A12-multiple-regions.md), [A31](A31-in-place-writes-keep-stored-borrows.md) |
| 後続 | – |
| 関連 | [C03](C03-slices.md), [C17](C17-bump-arena-scoped-allocator.md), [PM01](../../_perfs/_completed/PM01-value-layout.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roc-redis` を参考にした Redis デコーダの確保ボトルネック分析と `src/regions.rs` 調査から起票） |
| 承認 | 承認済み（2026-12-08、Phase 1・Phase 2 を含む全範囲を実装） |
| 改善する劣位 | `record` は名前付き region `{r}` を持てるが `union` は `src/regions.rs` で一律拒否されるため、`union Resp {r} = Bulk of ref {r} [ubyte] | Int of i64` のようなゼロコピー直和型が定義できず、デコードのたびにペイロードのヒープ確保＋コピーが必須になる |
| 主な影響ファイル | `src/syntax.rs`, `src/syntax_codec.rs`, `src/frontend_cache.rs`, `src/parser.rs`, `src/parse_control.rs`, `src/anonymous_union.rs`, `src/formatter.rs`, `src/docgen.rs`, `src/api_diff.rs`, `src/semantic_api.rs`, `src/regions.rs`, `src/check.rs`, `src/closures.rs`, `src/polymorph.rs`, `src/ownership.rs`, `src/ownership/checker_body.rs`, `src/ownership_control.rs`, `tests/borrowed_records.rs`, `tests/union_types.rs`, `docs/language/03-types-and-memory.md`, `docs/architecture/04-ownership-and-lowering.md` |

## 目的

[A09](A09-named-lifetimes.md)・[A12](A12-multiple-regions.md) で `record` 宣言に導入された名前付き region パラメータ `{r}`（および独立した複数 region `{r s}`）を **判別共用体（`union`）宣言** にも拡張し、入力スライス `ref {r} [ubyte]` や `ref {r} utf8string` をヒープ確保・コピーなしで直接保持するゼロコピーのトークン型・プロトコル応答型・構文木ノードを安全に構築・返却できるようにする。

## 現状

- Redis Codec ベンチマークにおいて、32B バルク文字列のデコード時間（`100.7 ns`、`--allocator small` で `49.5 ns`）の過半は `Resp.BulkString` ペイロードの毎回ヒープ確保と解放であった。
- Rust では `enum Resp<'a> { Bulk(&'a [u8]), Simple(&'a [u8]), Int(i64), Null }` により受信バッファが生存している間ヒープ確保 0 回で処理できるが、Tsuzuri では `src/regions.rs`（69 行 `reject_local`）が `union` ペイロード内の名前付き region を `"named regions belong in function signatures or record declarations"`（`E1013`）として拒否しており、`record` でダミーのタグ＋空スライスを組む不自然な回避しかできない。
- 一方、A09 / A12 と同じく region はコンパイル時の借用検査専用であり、ランタイム表現・単相化キー・LLVM 型・niche レイアウト（[PM01](../../_perfs/_completed/PM01-value-layout.md)）を一切変えずに導入できる土台が揃っている。

## 仕様（案）

- **1. 宣言・型適用構文（`record` と完全対称）**:
  ```tsuzuri
  union RespView {r} =
      | Simple of ref {r} [ubyte]
      | Bulk of ref {r} [ubyte]
      | ErrorReply of ref {r} [ubyte]
      | Integer of i64
      | Null
  ```
  - `union Name<'a> {r s} = ...` のように型パラメータの後ろに 1 個以上の互いに異なる小文字 region 名を宣言できる。
  - 使用位置では `RespView {r}`（局所変数の型推論位置では region 省略可）と書き、`def parse_one {r} :: ref {r} [ubyte] -> Maybe<(RespView {r} * i64)>` のように関数の入出力契約に使える。
- **2. 所有権・借用追跡（段階的スコープ）**:
  - **Phase 1（非再帰 `union` の共有・排他借用ペイロード）**:
    - ケース構築 `RespView.Bulk slice` はペイロードの loan を該当 region スロットに記録する。
    - `match` / `if let` でケースを分解してペイロードを取り出したときは、そのケースが持つ region スロットの loan のみを束縛変数へ引き継ぐ（`Integer n` のように借用を持たないケースを取り出した結果には loan が付かず、元のバッファ寿命に縛られない！）。
    - 排他借用ペイロード `ref mut {r} T` を持つケースについては、A13 の排他借用フィールド規則と同様に `Copy` 不可とし、単一所有・再借用規則と A31 の格納追跡を適用する。
    - `tzroutine` 捕捉・チャネル送信・region なし `Dyn.of` での脱出禁止（`E1013`）も借用レコードと同一規則で強制する。
  - **Phase 2（必要に応じて検討）**: 再帰ボックスを持つ `union` や [C17](C17-bump-arena-scoped-allocator.md) のアリーナ確保スライス配列と組み合わせたネスト集約（例: `ArrayVal of ref {r} [RespView {r}]`）。なお通常のヒープ配列 `[T]` に排他参照を入れない不変条件は厳守する。

## 設計

1. `src/syntax.rs`・`src/parser.rs`・`src/formatter.rs`・`src/docgen.rs`・`src/api_diff.rs`・`src/semantic_api.rs`（および `syntax_codec.rs`、`FRONTEND_FORMAT` 更新）で `UnionDecl` に `regions: Vec<Ident>` を持たせる。
2. `src/regions.rs`・`src/check.rs` で `union` 宣言の region 検証（最大 16 個上限、未使用・未宣言 region 検査、複数 region スロット検査、非再帰排他借用ペイロード・参照先 region 検査、`Maybe<(RespView {r} * i64)>` 等の `wholly_annotated` 複合返却契約）を `record` と共通化し、共有参照経由の自己参照共用体でも `Type::can_sync` が単一アリーナ走査（`reaches_closed`）で停止するようにする。
3. `src/ownership/`（`checker_body.rs`・`ownership_control.rs`）で `Construct` のスロット別 loan 記録、`ProjectionStep::Case(case_id)` による `match`／`if let` ペイロード分解時のスロット選択、および束縛完了後の不要 scrutinee／`$match` loan 即時解放（および `eval_block` の右辺評価後生存集合 `after` 精密化）を実装し、借用を持たないケースの分解結果が不要な loan を保持しないことを保証する。
4. 分割章ソース（`docs/language/03-types-and-memory.md`・`docs/architecture/04-ownership-and-lowering.md`）を更新する。

## テスト計画

- `union Token {r}` を返すゼロコピーパーサ関数で、`Alloc.count` が **0 回** であること、`Integer` ケース分解後は元のバッファを変更・破棄しても `n` を使い続けられること、`Bulk` ケースのスライスを元のバッファのスコープ外へ返すと `E1013` で確実に拒否されることを検証する。
- 独立した 2 つの region `union EitherBorrow {r s} = Left of ref {r} string | Right of ref {s} string` で短い方の寿命がもう一方に伝染しないことを検証する。
- `Maybe<RespView {r}>` や `Result<RespView {r}, DecodeError>` のネスト返却・PM01 niche レイアウト・native / WASM（`-O0` / `-O3`）・ASan をすべて検証する。

## 受け入れ条件

- [x] `union` 宣言に名前付き region `{r}`（複数可）を宣言し、関数シグネチャ・`Maybe`/`Result` 合成・`match` 分解でヒープ確保ゼロのゼロコピー共用体が使える。
- [x] ダングリング返却・借用中の元バッファ書き換え・スレッド脱出がすべて `E1013`／`E1014` で確実に防止される。
- [x] region を使わない既存の `union` の型検査・レイアウト・生成 IR が 1 byte も変わらない。
- [x] `docs/language.md`・`Tsuzuri-Reference` が更新されている（バッチトレイン規約に従い分割章ソース `docs/language/03-types-and-memory.md`・`docs/architecture/04-ownership-and-lowering.md` を更新）。

## 実装と検証（2026-12-08）

- **実装内容**:
  - フロントエンド・ツール連携: `UnionDecl.regions` を追加し、パーサ・フォーマッタ・`docgen`・`api_diff`・`semantic_api`・`syntax_codec`（`FRONTEND_FORMAT = 45`）を一貫対応。
  - 型・region 検証: `CheckedUnion` に `region_count`・`case_regions`・`exclusive_regions`・`case_targets`・`region_targets` を追加し、`regions.rs` で最大 16 region、複数 region スロット、非再帰 `union` の排他借用ペイロード・参照先 region（A13 Phase 2 対称）、および `wholly_annotated` による `Maybe<(RespView {r} * i64)>`／`Result<RespView {r}, DecodeError>` 複合結果契約を検証。`Type::can_sync` を `reaches_closed` に統一して `ArrayVal of ref {r} [RespView {r}]` 等の自己参照スライス共用体でも循環なく判定可能にした。
  - 所有権・借用検査: `E::Construct` でスロット別 loan を保持し、`ProjectionStep::Case(case_id)` で `match`／`if let` 分解時に該当 case の region スロットのみを射影。`eval_match` および `eval_block` の NLL 生存集合を精密化し、`Integer n` 等の非借用 case 分解直後に元バッファの変更・破棄を許可しつつ、ダングリング返却・競合変更・`tzroutine`／チャネル／region なし `Dyn.of` 脱出・`Vec.push_mut` 格納を `E1013`／`E1014` で防止した。
- **検証結果**:
  - `cargo fmt --all -- --check`・`cargo clippy --locked --workspace --lib --bins -- -D warnings` 成功。
  - `syntax_codec::tests::round_trips_union_regions_and_interface_sees_them`、`borrowed_records::a46_*`（3 テスト群）、`union_types::a46_zero_copy_union_runs_native_and_wasm_with_zero_allocations_and_niche_layout`（Native / Wasm32 の `-O0` / `-O3` で `used.allocs == 0 && used.bytes == 0`・PM01 null-pointer niche・IR 消去一致を検証）、および `suite_ownership`・`suite_types`・`suite_frontend`・`suite_tooling` 全件パスを確認。

## 対象外

- `'static` のような特別な静的ライフタイム予約語の追加（既存の静的定数借用規則のまま）。
