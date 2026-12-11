# PB39: 大規模フロントエンドの構文木早期解放とモジュール横断 TypeId インターニングによるピーク RSS 削減

| 項目 | 内容 |
| --- | --- |
| ID | PB39 |
| 分類 | コンパイル時省メモリ・フロントエンド速度（大規模プロジェクト解析時のピーク RSS 半減と単相化高速化） |
| 優先度 | P1 |
| 規模 | XL |
| 依存 | [PB02](_completed/PB02-frontend-allocation.md), [PB21](_completed/PB21-parallel-monomorphization-and-cli-fast-exit.md), ([PB36](PB36-cli-frozen-stdlib-summary-and-body-skipping.md)) |
| 後続 | – |
| 関連 | [PB04](_completed/PB04-parallel-frontend.md), [PB20](_completed/PB20-dependency-package-analysis-and-object-cache.md) |
| 状態 | todo |
| 起票 | 2026-12-12（`v2026.12.10` 合成 1,000 モジュール `check` のピーク RSS 753.4 MiB 構造分析に基づく起票、HEAD `feda2d07`） |
| 承認 | 不要（言語仕様・型推論・診断・生成 IR を一切変えないコンパイラ内部データ構造の改善） |
| 改善する劣位 | 合成 1,000 モジュール（139,010 行、ソース総量約 4 MB）の `tsuzuri check` において、コンパイラのピーク RSS が 753.4 MiB（200 モジュールでも 208.9〜313.6 MiB）に達している。主因は ① 未型付け AST `programs` が `CheckedModule` 完成・単相化・所有権検査の終了まで全量保持され続けていること、および ② `src/check.rs` の `Type`（32 B ＋ `Box<Type>` / `Box<[Type]>` / `Vec<Type>` 木構造）がインターン化されておらず全 `TypedExpr` ノードと単相化クローンで数百万個の小ヒープブロックを複製していることにある |
| 手本にする既存実装 | 単発 CLI 終了時退避: `src/resident.rs` の `park_for_fast_exit`（`PB21`）。局所型アリーナ: `src/type_arena.rs` の `TypeArena`・`TypeId(u32)` |
| 主な影響ファイル | `src/lib.rs`, `src/check.rs`, `src/type_arena.rs`, `src/polymorph.rs`, `tests/parallel_frontend.mjs`, `benchmarks/run-frontend.mjs`, `docs/architecture/03-frontend-and-types.md`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/run-frontend.mjs` の合成 200・1,000 モジュールにおける `check`・`emit-llvm` のピーク RSS（`peak_rss_bytes`）および `check`・`specialize` フェーズ所要時間 |

## 実装者向け早見

- 範囲: Phase 1 で `analyze_inputs_unannotated` における未型付け構文木 `programs` の不要な長期生存を解消してピーク重なりを除去し、Phase 2 で `CheckedModule`・`TypedExpr` の型表現をインターン化された `TypeId(u32)` プール併用へ移行して `Type::clone()` とメモリ使用量を抜本削減する。
- 最初に読む: ① `src/lib.rs:890-1080`（`programs` の生存範囲と `summary-record`） ② `src/check.rs:169-245`・`3654`（`Type` と `TypedExpr`） ③ `src/type_arena.rs`。

## 目的

10 万行超の大規模プロジェクトにおけるコンパイラピーク RSS を **`753.4 MiB` から Phase 1 で `600 MiB` 以下、Phase 2 で `400 MiB` 以下** へ引き下げ、メモリ制約のある CI コンテナや開発機での並列ビルド・LSP 常駐効率を高める。

## 着手条件と停止条件

### 着手条件
- 合成 200・1,000 モジュールの `check`・`emit-llvm` の変更前ピーク RSS とフェーズ別時間を `target/perf/PB39-before/` に保存していること。

### 停止条件
- **S1**: 生成される診断・警告・知識グラフ・LLVM IR が 1 バイトでも変化する場合。
- **S2**: Phase 2 のインターナ導入において、並列関数本体検査（`ordered_for_each_owned`）や並列単相化（`PB21`）でロック競合が発生し、マルチスレッド時の `check` / `specialize` ウォールタイムが悪化する場合（スレッドローカルシャードまたは読取専用凍結テーブル＋ワーカー別追記設計とすること）。

## 現状と計測

- `benchmarks/run-frontend.mjs`（`v2026.12.10`、Apple M1 Max）実測:
  - 合成 200 モジュール（27,810 行）: `check` `467.9 ms` / ピーク RSS **`208.9 MiB`**
  - 合成 1,000 モジュール（139,010 行）: `check` `2,069.9 ms` / ピーク RSS **`753.4 MiB`**、`emit-llvm -O0` `4,275.9 ms`
- コード上の原因:
  1. `src/lib.rs:891` で構築される全モジュールの `programs: Vec<(_, syntax::Program, _)>` が、依存要約記録を行わない通常の単一パッケージビルド（`recording.is_none()`）でも、`check_modules_with_capture_std`（内部で単相化・クロージャ変換・所有権検査まで実行）が終わるまでスタック上に生存している。
  2. `TypedExpr` ごとに 32 B の `Type` が埋め込まれ、`Type::Function`・`Type::Record`・`Type::Array`・`Type::Reference` 等がすべて個別の `Box` / `Vec` ヒープ確保を持つため、`polymorph::specialize` で総称関数本体を複製・型置換するたびに深いヒープ木クローンが繰り返されている。

## 変えてはいけない意味

- 並列スレッド数に依存しない決定論的な型 ID 解決・エラー報告順序・生成シンボル番号。
- `PB21` の単発 CLI 高速終了（`park_for_fast_exit`）との整合性（ただし後続フェーズが存在する `build` やピーク重複区間では `park` ではなく実際に解放して後続フェーズにヒープページを再利用させること！）。

## 仕様

### 前提とする他チケットのインターフェース
- `PB20` / `PB21`: `package_summary::Summary::build` と並列単相化。

### 後続に提供するインターフェース
- 省メモリな `CheckedModule` と $O(1)$ 等値比較・コピーが可能な `TypeId` 基盤。

## 設計

1. **Phase 1（構文木 `programs` のライフタイム短縮、小規模・即効）**:
   - `recording.is_none()` の場合は、関数宣言・型宣言の抽出または本体型検査が終わった時点で `programs` の関数本体 AST を解放し、`specialize`・`closures`・`ownership`・`kg-model`・`emit` のピークと重ならないようにする（単発 `check` のみ最終成果物のデストラクタ省略に `park_for_fast_exit` を使い、途中の AST は後続フェーズの再利用のため通常解放またはアリーナ一括リセットを行う）。
   - `recording.is_some()` の場合も、`Summary::build` が必要とする公開シグネチャ・到達名情報を型検査前に軽量抽出しておくことで、同様に巨大関数本体 AST を早期解放できる。
2. **Phase 2（モジュール横断型インターニング、大規模）**:
   - シャード化されたスレッドセーフな `TypeInterner`（プリミティブ型は定数予約 `TypeId` でテーブル参照ゼロ）を導入し、`TypedExpr.ty` および単相化後のシグネチャ表現を 4 バイト `TypeId` 化して `Type::clone()` を 4 バイト整数コピーへ置き換える。

## 実装手順

1. **変更**: `src/lib.rs`, `src/check.rs`。**内容**: Phase 1 の構文木早期解放を実装し、200・1,000 モジュールでのピーク RSS 減少を計測する。**確認**: `node benchmarks/run-frontend.mjs target/release/tsuzuri --quick --out target/scratch/pb39-p1`。
2. **変更**: `src/type_arena.rs`, `src/check.rs`, `src/polymorph.rs`。**内容**: Phase 2 のロックレス／シャード型インターナと `TypedExpr` 縮小を段階導入する。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --workspace`。

## テスト計画

- `tests/parallel_frontend.mjs` および `tests/package_summary.rs` でスレッド数 1 と 8 の出力完全一致・要約一致を確認する。
- `benchmarks/run-frontend.mjs` で 200・1,000 モジュールのピーク RSS とウォールタイムの双方に退行がないことを確認する。

## ドキュメント

- `docs/architecture/03-frontend-and-types.md` および `docs/benchmarks.md` を更新する。

## 受け入れ条件

- [ ] Phase 1 完了時点で合成 1,000 モジュール `check`（または `emit-llvm`）のピーク RSS が 15% 以上削減されること。
- [ ] Phase 2 完了時点で合成 1,000 モジュール `check` のピーク RSS が `450 MiB` 以下になり、`specialize` フェーズ時間が短縮されること。

## 落とし穴

- 単発 `build` プロセスで途中の `programs` を `park_for_fast_exit`（リーク保持）に入れてしまうと、その後の `emit` や `kg-model` が同じメモリを再利用できずかえってピーク RSS が増える。`park_for_fast_exit` はプロセス終了直前の最終構造体にのみ使うこと。

## 対象外

- LLVM バックエンド（`clang -cc1`）プロセス側のメモリ消費。

## 決定事項

- **D1（既定案）**: Phase 1 と Phase 2 を独立した PR / コミットとして段階実施できるようにし、Phase 1 単体でも即座に効果を出荷可能とする。
