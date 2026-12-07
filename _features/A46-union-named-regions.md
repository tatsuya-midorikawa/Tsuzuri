# A46: 共用体（`union`）宣言への名前付き region 対応によるゼロコピー値表現

| 項目 | 内容 |
| --- | --- |
| ID | A46 |
| 優先度 | P1（受信バッファや入力テキストをコピーせず直接参照するゼロコピープロトコル値・トークン・AST を型安全に表現できる） |
| 規模 | L |
| 依存 | [A02](_completed/A02-union-types.md), [A09](_completed/A09-named-lifetimes.md), [A12](_completed/A12-multiple-regions.md), [A31](_completed/A31-in-place-writes-keep-stored-borrows.md) |
| 後続 | – |
| 関連 | [C03](_completed/C03-slices.md), [C17](_completed/C17-bump-arena-scoped-allocator.md), [PM01](../_perfs/_completed/PM01-value-layout.md) |
| 状態 | todo |
| 起票 | 2026-12-07（`roc-redis` を参考にした Redis デコーダの確保ボトルネック分析と `src/regions.rs` 調査から起票） |
| 承認 | 要確認（非再帰 `union` の単一・複数 region 解禁範囲と、再帰 `union`／コレクション格納との境界規則の確定） |
| 改善する劣位 | `record` は名前付き region `{r}` を持てるが `union` は `src/regions.rs` で一律拒否されるため、`union Resp {r} = Bulk of ref {r} [ubyte] | Int of i64` のようなゼロコピー直和型が定義できず、デコードのたびにペイロードのヒープ確保＋コピーが必須になる |
| 主な影響ファイル | `src/syntax.rs`, `src/parser.rs`, `src/formatter.rs`, `src/docgen.rs`, `src/regions.rs`, `src/check.rs`, `src/ownership.rs`, `src/ownership/checker_body.rs`, `tests/borrowed_records.rs`, `tests/union_types.rs`, `docs/language.md`, `docs/architecture.md` |

## 目的

[A09](_completed/A09-named-lifetimes.md)・[A12](_completed/A12-multiple-regions.md) で `record` 宣言に導入された名前付き region パラメータ `{r}`（および独立した複数 region `{r s}`）を **判別共用体（`union`）宣言** にも拡張し、入力スライス `ref {r} [ubyte]` や `ref {r} utf8string` をヒープ確保・コピーなしで直接保持するゼロコピーのトークン型・プロトコル応答型・構文木ノードを安全に構築・返却できるようにする。

## 現状

- Redis Codec ベンチマークにおいて、32B バルク文字列のデコード時間（`100.7 ns`、`--allocator small` で `49.5 ns`）の過半は `Resp.BulkString` ペイロードの毎回ヒープ確保と解放であった。
- Rust では `enum Resp<'a> { Bulk(&'a [u8]), Simple(&'a [u8]), Int(i64), Null }` により受信バッファが生存している間ヒープ確保 0 回で処理できるが、Tsuzuri では `src/regions.rs`（69 行 `reject_local`）が `union` ペイロード内の名前付き region を `"named regions belong in function signatures or record declarations"`（`E1013`）として拒否しており、`record` でダミーのタグ＋空スライスを組む不自然な回避しかできない。
- 一方、A09 / A12 と同じく region はコンパイル時の借用検査専用であり、ランタイム表現・単相化キー・LLVM 型・niche レイアウト（[PM01](../_perfs/_completed/PM01-value-layout.md)）を一切変えずに導入できる土台が揃っている。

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
  - **Phase 2（必要に応じて検討）**: 再帰ボックスを持つ `union` や [C17](_completed/C17-bump-arena-scoped-allocator.md) のアリーナ確保スライス配列と組み合わせたネスト集約（例: `ArrayVal of ref {r} [RespView {r}]`）。なお通常のヒープ配列 `[T]` に排他参照を入れない不変条件は厳守する。

## 設計

    1. `src/syntax.rs`・`src/parser.rs`・`src/formatter.rs`・`src/docgen.rs`（および `syntax_codec.rs`）で `UnionDecl` に `regions: Vec<Ident>` を持たせる。
2. `src/regions.rs` で `union` 宣言の region 検証（未使用 region 検査、複数 region スロット検査、関数 `contract` との接続）を `record` と共通化する。
3. `src/ownership/` で `union` 値の生成・`match` 分解・合流における region ごとの loan 伝播を実装し、借用を持たないケースの分解結果が不要な loan を引きずらないことを確認する。
4. `docs/language.md`・`Tsuzuri-Reference` を更新する。

## テスト計画

- `union Token {r}` を返すゼロコピーパーサ関数で、`Alloc.count` が **0 回** であること、`Integer` ケース分解後は元のバッファを変更・破棄しても `n` を使い続けられること、`Bulk` ケースのスライスを元のバッファのスコープ外へ返すと `E1013` で確実に拒否されることを検証する。
- 独立した 2 つの region `union EitherBorrow {r s} = Left of ref {r} string | Right of ref {s} string` で短い方の寿命がもう一方に伝染しないことを検証する。
- `Maybe<RespView {r}>` や `Result<RespView {r}, DecodeError>` のネスト返却・PM01 niche レイアウト・native / WASM（`-O0` / `-O3`）・ASan をすべて検証する。

## 受け入れ条件

- [ ] `union` 宣言に名前付き region `{r}`（複数可）を宣言し、関数シグネチャ・`Maybe`/`Result` 合成・`match` 分解でヒープ確保ゼロのゼロコピー共用体が使える。
- [ ] ダングリング返却・借用中の元バッファ書き換え・スレッド脱出がすべて `E1013`／`E1014` で確実に防止される。
- [ ] region を使わない既存の `union` の型検査・レイアウト・生成 IR が 1 byte も変わらない。
- [ ] `docs/language.md`・`Tsuzuri-Reference` が更新されている。

## 対象外

- `'static` のような特別な静的ライフタイム予約語の追加（既存の静的定数借用規則のまま）。
