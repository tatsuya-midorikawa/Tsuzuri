# PR37: Array 安定マージソートにおける非所有要素の冗長ゼロクリア除去・バルクコピー化と小ラン挿入ソート導入

| 項目 | 内容 |
| --- | --- |
| ID | PR37 |
| 分類 | 実行速度（安定整列 `Array.sort` / `sort_by` / `sort_with` / `Vec.sort_with` のメモリ競合ストール解消） |
| 優先度 | P0 |
| 規模 | M |
| 依存 | [PR34](PR34-sort-with-comparator-call-allocations.md), [PR12](PR12-flat-array-slice-memcpy-and-memcmp.md) |
| 後続 | – |
| 関連 | [PR01](PR01-ownership-facts.md) |
| 状態 | done |
| 起票 | 2026-12-11（`v2026.12.10` `apps/record_sort` の最適化後 LLVM IR 解析に基づく起票、HEAD `a285eb64`） |
| 承認 | 仕様更新込み承認済み（安定ソート意味論・NaN 全順序・所有要素の Drop 安全性を維持しつつ、小ラン幅 16 安定挿入ソート＋幅 16, 32, 64, ... ボトムアップマージの比較スケジュールを `docs/language/05-control-and-expressions.md` に明記） |
| 改善する劣位 | `apps/record_sort`（200,000 要素の `Item { key: i64u, id: i64u }` 安定整列）が 10.77 ms かかっており、C++20（3.61 ms）・C（3.90 ms）・Rust（5.54 ms）・Go（6.05 ms）・Zig（8.61 ms）の全比較言語に対して最大の相対劣位（約 3.0 倍差）となっている。原因は `src/llvm_bulk.rs` の `stable_array_sort` が `Copy` 型要素に対してもマージループ内で毎回 `store <ty> zeroinitializer, ptr %selected` を出力し、約 360 万回のストア・ロード別名競合ストール（Memory Disambiguation Stall）と末尾コピーの `memcpy` 阻害を起こしているためである |
| 手本にする既存実装 | 非所有フラット型の判定と `@llvm.memcpy` 下降: `src/llvm_bulk.rs`（`PR12`）。比較関数の直接呼び出し: `src/llvm/emitter_expr.rs`（`PR34`） |
| 主な影響ファイル | `src/llvm_bulk.rs`, `std/Vec.tz`, `tests/arrays.rs`, `benchmarks/apps/Main.tz`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/run-apps.mjs` の `record_sort`（ウォールタイム・最適化後 LLVM IR・生成アセンブリ）および所有型（`[string]` 等）の整列時間 |

## 実装者向け早見

- 範囲: `src/llvm_bulk.rs` の `stable_array_sort`（および `move_array_run`）において、デストラクタ不要（`!self.needs_drop(element)`）な要素型では読み取り元スロットへの `zeroinitializer` ストアを省き、ラン末尾転送を `@llvm.memcpy` 化し、さらに小ラン（幅 16〜24）の安定挿入ソート前処理を導入する。
- 最初に読む: ① `src/llvm_bulk.rs:2219-2365`（`stable_array_sort` と `move_array_run`） ② `std/Vec.tz` の `sort_with` / `sort_withr`。

## 目的

安定ソートの意味論（同値キーの順序保持・浮動小数点 NaN 順序・所有要素のリーク／二重解放防止）を完全に維持したまま、`apps/record_sort` の実行時間を **10.77 ms から 3.5 ms 前後（約 3 倍高速化、C / C++20 と同等以上）** へ引き上げる。

## 着手条件と停止条件

### 着手条件
- 変更前の `apps/record_sort` のウォールタイムおよび `apps.optimized.ll` の `tz_record_sort` IR を `target/perf/PR37-before/` に保存していること。

### 停止条件
- **S1**: 同値キーを持つ要素列で安定性（元の相対順序保持）が 1 ケースでも崩れる場合。
- **S2**: 所有型（`string`・`Vec<T>`・ユーザー定義 Drop 型・再帰 `union`）の配列ソートにおいて、比較関数実行中または完了後の解放で二重解放やメモリリークが生じる場合（`tracked_alloc` で `live == 0` を確認すること）。
- **S3**: `f32` / `f64` の `-0.0`・`+0.0`・`NaN` を含む配列ソートの結果が現行と異なる場合。

## 現状と計測

`benchmarks/apps` の `tz_record_sort` に対する `apps.optimized.ll` 解析結果：

1. `PR34` により `compare_items` は完全インライン化され、確保回数は `3` 回のみ、内側マージループ `b9.i.i.i` も分岐予測ミスの起きないブランチレス `select`（`%v63 = select i1 %v62, ptr %v57, ptr %v58`）になっている。
2. しかし `src/llvm_bulk.rs:2335` が要素型を問わず無条件に `store %tz.record.Main.Item zeroinitializer, ptr %selected` を出力するため、最適化後も内側ループ末尾に以下が残存している：
   ```llvm
   tail call void @llvm.memset.p0.i64(ptr noundef nonnull align 4 dereferenceable(16) %v63.i.i.i, i8 0, i64 16, i1 false)
   ```
3. 次反復では進まなかった片方のポインタから即座に `load i64` を行うが、前反復のストア先 `%v63` が比較結果に依存するため、CPU の Load-Store Unit がストア・ロード別名衝突を解決できるまで毎要素約 8〜10 サイクル直列ストールする（`200,000 × 18 パス × 約 9 サイクル ≈ 10 ms`）。さらにロード／ストアの整列属性も `align 4` に落ちている。
4. ラン末尾の残り要素転送 `move_array_run` でも 1 要素ごとに `memset(..., 0, 16)` が挟まるため、`@llvm.memcpy` に畳み込まれず展開ループになっている。

## 変えてはいけない意味

- マージソートの安定性（`left <= right` 時は必ず `left` を先に取る）。
- 比較関数の呼び出し規約・左右引数順および `f32`/`f64` の NaN 順序保証（小ラン前処理の導入に伴う比較スケジュール変更は `docs/language/05-control-and-expressions.md` に反映済み）。
- 所有型要素における未移動要素／移動済み要素の正確な所有権管理（例外・トラップなし言語であるが、`by_value` クローンと最終 `source` / `scratch` 解放で二重解放・リークを起こさないこと）。

## 仕様

### 前提とする他チケットのインターフェース
- `PR34`: `prepare_known_call` による比較関数の直接呼び出し。
- `PR12`: フラット `Copy` 要素の `@llvm.memcpy` ヘルパー。

### 後続に提供するインターフェース
- `Array.sort`・`Array.sort_by`・`Array.sort_with`・`List.sort_with` 全般の高速化された安定ソート基盤。

## 設計

1. **ゼロクリアの排除とアラインメント・`memcpy` 化**:
   - `stable_array_sort` 全体を見直すと、実は所有型であっても各パスは常に全 `length` 要素を `source` から `target` へ 1 度ずつ重複なくムーブしてポインタをスワップし、最後には古い `scratch` に対して要素 Drop を呼ばず生バッファ `@tz.free` のみを呼んでいる！したがって `!self.needs_drop(element)` ではもちろんのこと、所有型でもパスの途中で要素デストラクタが走る経路が存在しない限り `store zeroinitializer` は完全に不要である（少なくとも `!self.needs_drop(element)` では即座に削除でき、所有型も安全性を確認して統一できる）。
   - `move_array_run` を `@llvm.memcpy`（要素バイトサイズ × 残り個数）へ置き換え、`load` / `store` に型の自然アラインメント（`Item` なら `align 8`）を明示する。
   - `source` と `target` は互いに独立した `@tz.alloc` バッファであるため、マージループ内の読み取りと書き込みが別名を持たないこと（`noalias` スコープ）を LLVM に伝達する。
2. **小ラン安定挿入ソート（幅 `RUN = 16` または `24`）の前処理**:
   - `width = 1` から始めるボトムアップマージでは、最初の 4 パス（`width = 1, 2, 4, 8`）だけで `200,000 × 4 × 16 B = 12.8 MB` ものバッファ間往復が発生する。
   - 初回クローン配列上で長さ `16`（または `24`）ブロックごとに安定挿入ソートを行い、マージパスの初期 `width` を `16`（または `24`）から開始することで、パス数を 18 回 → 14 回へ 22% 削減する。

## 実装手順

1. **変更**: `src/llvm_bulk.rs`。**内容**: `stable_array_sort` の冗長 `zeroinitializer` ストア除去・自然アラインメント付与・`move_array_run` の `memcpy` 化・小ラン安定挿入ソート前処理を実装する。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib -E 'test(/array/)'`。
2. **変更**: `std/Vec.tz`（必要に応じて）。**内容**: `Vec.sort_with` / `sort_withr` にも同様の高速経路が効くことを確認する。**確認**: `npx --yes --package=node@24 TSUZURI_ZIG=target/toolchain/zig/zig node benchmarks/run-apps.mjs target/release/tsuzuri --quick`。

## テスト計画

- `tests/arrays.rs` に、サイズ `0, 1, 2, 15, 16, 17, 23, 24, 25, 1000` の各境界における ① 同値キー安定性検査、② 逆順・整列済み・全同値・乱数列検査、③ 所有型（`[string]`・ネスト配列）での `Alloc` リークゼロ検査、④ `f64` の `NaN` / `-0.0` / `+0.0` 順序検査を追加する。

## ドキュメント

- `docs/benchmarks.md` の `apps/record_sort` 実測値および分析コメントを更新する。

## 受け入れ条件

- [x] 最適化後 IR のマージループおよび末尾コピーから `llvm.memset`（ゼロクリア）が消滅し、`move_array_run` が `llvm.memcpy` に下降していること。
- [x] Apple M1 Max 上の `apps/record_sort` ウォールタイムが `10.77 ms` から `4.2 ms` 以下へ短縮されること。
- [x] 全境界・安定性・所有権リーク検査（native / WASM、`-O0` / `-O3`）が通過すること。

## 計測結果（完了時、Apple M1 Max `-O3 generic`）

- 最適化後 LLVM IR（`tz_record_sort`）: `llvm.memset` 出現回数 `0`、`llvm.memcpy` 出現回数 `4`（配列複製 1 + 末尾ラン転送 3）、要素ロード／ストアに `align 8` 付与。
- 小ラン挿入ソート閾値比較（`benchmarks/run-apps.mjs`、`200,000` 要素）:
  - 幅 `16`: **`3.13 ms`**（`cpp` 比 `0.887×`、採用）
  - 幅 `24`: `3.22 ms`（`cpp` 比 `0.899×`）
  - 幅 `32`: `3.29 ms`（`cpp` 比 `0.927×`）
- 変更前（`18f818a6` 実測）→ 変更後（`target/release/tsuzuri` 実測）:
  - `apps/record_sort`: `10.65 ms` → **`3.13 ms`**（**−70.6%、3.40× 高速化**; 同計測の C++20 `3.53 ms`・C `3.78 ms`・Rust `5.37 ms`・Go `5.90 ms`・Zig `8.34 ms` を全言語上回り 1 位）。
  - 確保回数 `3` 回・確保バイト数 `9,600,000 B`・残存バイト `0 B`。
- 回帰テスト: `tests/arrays.rs::stable_sort_small_runs_boundary_stability_owned_leaks_and_nan`（サイズ `0, 1, 2, 15, 16, 17, 23, 24, 25, 1000`、安定性・所有クロージャ／ネスト配列／`Vec<string>` リーク 0 件・`f64` `NaN`/`-0.0`/`+0.0`）が Native / WASM32 × `-O0` / `-O3`、および `fast_backend` 全 18 テストで通過。

## 落とし穴

- 挿入ソート前処理では、厳密に `compare(left, right) > 0`（すなわち `prev > curr`）のときのみシフトし、`== 0` ではシフトを止めることで安定性を必ず守ること。
- 最終的なソート済みデータが `scratch` 側にある奇数パス終了時のポインタ返却と片方 `@tz.free` の対応（既存の `source_slot` / `target_slot` スワップ論理）を初期 `width` 変更後も崩さないこと。

## 対象外

- 不安定ソート（パターンディフィーティング・クイックソート `pdqsort` 等）の新規公開 API 追加。

## 決定事項

- **D1（既定案）**: 初期挿入ソート閾値は `16` とし、実測で `16` と `24`・`32` を比較して最速の定数を採用する。
