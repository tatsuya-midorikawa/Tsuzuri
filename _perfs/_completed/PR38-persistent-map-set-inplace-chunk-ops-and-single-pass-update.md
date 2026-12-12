# PR38: Map / Set チャンクの in-place 要素更新・バルクシフト組み込み化と単一探索 Map.update API

| 項目 | 内容 |
| --- | --- |
| ID | PR38 |
| 分類 | 実行速度（順序付きコレクション `Map` / `Set` の更新・挿入・分割コスト削減） |
| 優先度 | P1 |
| 規模 | M |
| 依存 | [PR12](PR12-flat-array-slice-memcpy-and-memcmp.md), [PR23](PR23-vec-push-hot-cold-split-and-single-check.md), ([C23](../../_features/_completed/C23-vec-and-hashmap-in-place-mutation-apis.md)) |
| 後続 | – |
| 関連 | [PM10](PM10-std-consume-copies.md), [PM14](PM14-hashmap-compact-slot-indices-and-scalar-keys.md) |
| 状態 | done |
| 起票 | 2026-12-11（`v2026.12.10` `apps/map_count` の最適化後 IR および `std/Map.tz` 実装監査に基づく起票、HEAD `a285eb64`） |
| 承認 | Phase 1（`std/Map.tz` / `std/Set.tz` / `Vec` 内部シフトの高速化）は公開仕様変更なしのため承認不要。Phase 2（公開 API `Map.update` 追加）は `docs/language.md` 更新を伴うため要承認 |
| 改善する劣位 | `apps/map_count`（200,000 回の順序付きマップ頻度集計＋集合挿入）が 12.74 ms かかり、Rust（3.62 ms）・C++20（4.91 ms）・C（5.07 ms）・Zig（7.91 ms）に対して 1.6〜3.5 倍遅い。① `std/Map.tz` の `replace_value` が既存キー更新時に `Vec.set` ではなく `take`（末尾 `swap` + `pop` ゼロクリア `memset`）と `put`（容量検査付き `push` + 再 `swap`）を行っている、② チャンク内の `insert_at` / `remove_at` / `split_off` / `join` が 1 要素ずつの `Vec.swap` ループで `@llvm.memmove` になっていない、③ `locate` の二分探索ループ内で毎比較ごとに冗長な `assert (Eq.eq ...)` を実行している |
| 手本にする既存実装 | `Vec.set` / `Vec.as_slice` による直接要素アクセス: `std/Vec.tz`。フラット要素のバルクメモリ操作: `src/llvm_bulk.rs`（`PR12`）。引数順序規約（D-59）: `AGENTS.md`・`tests/std_argument_order.rs` |
| 主な影響ファイル | `std/Map.tz`, `std/Set.tz`, `std/Vec.tz`, `src/check/builtins.rs`, `src/llvm_bulk.rs`, `tests/std_argument_order.rs`, `docs/language/03-types-and-memory.md`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/run-apps.mjs` の `map_count`（ウォールタイム・確保回数・ピーク RSS）および大規模キー数（$10^4〜10^5$ キー）の `Map.insert` / `Map.remove` スループット |

## 実装者向け早見

- 範囲: `std/Map.tz` および `std/Set.tz`（最大 512 要素チャンク列による順序付きコレクション）の内部操作から要素単位 `swap` ループと不要な `pop`/`push` 往復を排除し、直接 `Vec.set` 更新と `@llvm.memmove` バルクシフトに置き換える。
- 最初に読む: ① `std/Map.tz:15-90`（`take`, `put`, `insert_at`, `remove_at`, `split_off`, `join`） ② `std/Map.tz:145-295`（`locate`, `replace_value`, `add_entry`, `insert`） ③ `std/Set.tz`。

## 目的

順序付き `Map` / `Set` の値セマンティクス・決定論的昇順保持・1.9 MiB という優れた省メモリ性を完全に保ったまま、既存キー更新およびチャンク内挿入・分割の命令数とメモリアクセス量を大幅削減し、`apps/map_count` の実行時間を半減（6 ms 台以下）させる。

## 着手条件と停止条件

### 着手条件
- 変更前の `apps/map_count` ウォールタイムと最適化後 IR を `target/perf/PR38-before/` に保存していること。

### 停止条件
- **S1**: 非 `Copy`（所有型）のキーまたは値を持つ `Map<string, Vec<i64>>` 等において、要素の上書き・挿入・削除・チャンク分割時にリークや二重解放が発生する場合。
- **S2**: `f64` の `NaN` キーに対する `Ord` 前提違反トラップ（`assert (Eq.eq key key)`）の検出保証が失われる場合（探索入口で `key` を検査済みであれば、既に挿入時に検査済みであるチャンク内要素同士の自己比較 `Eq.eq (ref entries[middle].key) (ref entries[middle].key)` は不変条件から省略可能か厳密に確認すること！ただし外部で可変化しえない `private` チャンクである場合のみ）。
- **S3**: 新規公開関数（Phase 2）が D-59（対象コレクション `map` が最終引数）に違反する場合。

## 現状と計測

`apps.optimized.ll` の `@tz_map_count`（lines 2155–2195）で確認された無駄は以下のとおり：

1. **既存キー値更新 `replace_value` の 6 回ロード／ストア＋容量検査**:
   - `map_count` の 200,000 反復のうち 99.5%（198,976 回）は既存 1,024 キーのカウンタ更新 `replace_value` である。
   - 現行実装は `take`（`offset` と `last` を `swap` → `last` を `pop` して 16B `memset` ゼロクリア）→ `put`（`Vec.push` の容量比較と `@tz.vec.grow_one` 分岐 → `last` へ書き込み → 再び `offset` と `last` を `swap`）を実行している。キーが `Copy` または同一キー保持であれば、`Vec.set offset (Entry { key: old_key, value })` 1 回（1 ストア命令）で完結する。
2. **`insert_at` / `remove_at` / `split_off` / `join` の要素ごと `swap` ループ**:
   - 最大 512 要素のチャンク挿入で最大 511 回の `Vec.swap`（一時退避＋ゼロクリアを含む）が走り、`split_off` でも `pop` ループ＋`reverse` ループが走っている。バイト単位の連続シフト（`@llvm.memmove` / `@llvm.memcpy`）にすれば数命令の SIMD コピーで完了する。

## 変えてはいけない意味

- チャンクサイズ不変条件（`MaxChunk = 512`、隣接チャンク併合閾値 `MergeLimit = 256`、`chunk_count` の観測値）。
- `NaN` キー挿入・検索時のトラップ挙動と全公開 API の境界振る舞い。

## 仕様

### 前提とする他チケットのインターフェース
- `PR12` / `PR23`: `Vec` の連続バッファ操作と容量成長パス。

### 後続に提供するインターフェース
- Phase 1: 内部実装のみ高速化された既存の `Map` / `Set` 全関数。
- Phase 2（承認時）: `Map.update :: Ord<'key> => own 'key -> own (Maybe<'value> -> Maybe<'value>) -> own Map<'key, 'value> -> Map<'key, 'value>`（D-59 準拠：対象 `map` が最終引数）。

## 設計

1. **Phase 1a（純 `std/Map.tz` / `std/Set.tz` 改善）**:
   - `replace_value`（`chunk == 0` なら `map.head`、それ以外は `map.rest` から対象チャンクを `Vec.set` で差し替え）において、対象要素の上書きに `Vec.set` を用い、不要な末尾 `swap`・`pop`・`grow_one` 分岐・ゼロクリア `memset` を除去する。
   - `locate` ループ内の `entries[middle].key` に対する毎反復の自己比較 `assert` について、`Map` の全挿入経路（`singleton`, `insert`, `of_array` 等）が挿入時に入力キーの `Eq.eq key key` を既に保証していることを証明したうえで、検索時の `key` 検査 1 回のみに集約する。
2. **Phase 1b（`Vec` 内部シフト組み込みの導入）**:
   - `Vec.__insert_at`・`Vec.__remove_at`・`Vec.__split_off` 組み込み（要素の所有権移動を `@llvm.memmove` / `@llvm.memcpy` でそのまま移送し、余分な要素クローンやゼロクリアを行わない）を追加し、`Map`・`Set` のチャンク分割・併合・挿入・削除に適用する。
3. **Phase 2（単一探索更新 API、任意・要承認）**:
   - `Map.get` + `Map.insert` の二重 `locate` を 1 回の探索に統合する `Map.update` を追加し、`Tsuzuri-Reference` と `tests/std_argument_order.rs` を更新する。

## 実装手順

1. **変更**: `std/Map.tz`, `std/Set.tz`。**内容**: `replace_value`・`put_chunk` の `Vec.set` 化および `locate` の冗長検査整理を行う。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib -E 'test(/map|set/)'`。
2. **変更**: `src/check/builtins.rs`, `src/llvm_bulk.rs`, `std/Vec.tz`, `std/Map.tz`, `std/Set.tz`。**内容**: `Vec` のバルクシフトプリミティブを導入しチャンク操作を置き換える。**確認**: `npx --yes --package=node@24 TSUZURI_ZIG=target/toolchain/zig/zig node benchmarks/run-apps.mjs target/release/tsuzuri --quick`。

## テスト計画

- 所有型キー・所有型値（`Map<string, Vec<string>>`）に対する大量挿入・上書き・チャンク分割・削除・併合テストで、`Alloc` リーク 0 バイトおよび `chunk_count` 不変条件を検証する。
- `f64::NAN` キーでの検索・挿入が従来どおりトラップすることを回帰テストで確認する。

## ドキュメント

- Phase 1 は `docs/benchmarks.md` の更新のみ。Phase 2 を実施する場合は `docs/language/03-types-and-memory.md` および `Tsuzuri-Reference`（`docs/stdlib/map.md`）を更新する。

## 受け入れ条件

- [x] `tz_map_count` の最適化後 IR から `replace_value` 経路の `@tz.vec.grow_one` 分岐および末尾ゼロクリア `llvm.memset` が消滅すること。
- [x] `apps/map_count` のウォールタイムが現行（`12.74 ms`）から 30% 以上短縮されること。
- [x] native / WASM の `-O0`・`-O3` 全コレクションテストおよび doc-test が通過すること。

## 計測結果（完了時、Apple M1 Max `-O3 generic`）

- D1（Phase 1a + Phase 1b、公開 API 追加なし）で目標達成:
  - Phase 1a: `Map.replace_value` を `Vec.at_mut` 直接フィールド上書き（旧 `value` のみ Drop・`key` 保持）へ置換し、`locate` / `beyond_last` の二分探索を `Vec.as_slice` + サイズ半減ループ + 1 要素時限定 `Eq.eq` 検証へ整理。
  - Phase 1b: 内部組み込み `Vec.__insert_at`・`Vec.__remove_at`・`Vec.__split_off`・`Vec.__append`（`@llvm.memmove` / `@llvm.memcpy` 所有権移送、クローン／ゼロクリアなし）を追加し `std/Map.tz`・`std/Set.tz` に適用。
- 最適化後 LLVM IR（`tz_map_count`）: `replace_value` 経路の `@tz.vec.grow_one` 分岐 `0` 件、16B/24B 末尾ゼロクリア `llvm.memset` `0` 件。
- 変更前（`18f818a6` 実測）→ 変更後（`target/release/tsuzuri` 実測）:
  - `apps/map_count`: `12.70 ms` → **`8.40 ms`**（**−33.9%**、確保回数 `20`・確保バイト数 `45,056 B`・残存バイト `0 B`、Go `11.72 ms` を 1.40× 上回る）。
- 回帰テスト: `tests/map_set.rs::owned_map_heavy_churn_leaks_zero_and_nan_traps_preserved`（`Map<string, Vec<string>>`・`Set<string>` 700 キー分割／上書き／削除／併合リーク 0 件＋`f64::NAN` 6 ケース）および `tests/features.mjs`（`map_set`・`map_set_chunks`）・`std_argument_order`・`fast_backend` がすべて通過。

## 落とし穴

- 所有型の値 `old.value` を `replace_value` で上書きする際は、必ず古い値のデストラクタが 1 回だけ呼ばれ、保持される `old.key` のデストラクタが誤って呼ばれないように所有権移動（または `Vec.set` の旧要素 Drop）を正確に扱うこと。

## 対象外

- ハッシュテーブル `HashMap` のアルゴリズム変更（`apps/map_count` は順序付きマップ比較ワークロードであるため）。

## 決定事項

- **D1（既定案）**: 承認不要で即効性の高い Phase 1（`replace_value` 直接更新＋バルクシフト化）を先行実装し、それだけで目標性能に到達すれば公開 API を増やさず完了とする。
