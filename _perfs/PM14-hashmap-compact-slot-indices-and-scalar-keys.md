# PM14: `HashMap`／`HashSet` の `slots` インデックス幅適応圧縮（1/2/4/8 B）とスカラーキーの冗長 `hash` 保持削減

| 項目 | 内容 |
| --- | --- |
| ID | PM14 |
| 分類 | メモリ効率・実行速度（ハッシュ表の常駐メモリ半減と L1/L2/SLC キャッシュヒット率向上） |
| 優先度 | P2（`HashMap<i32, i32>` 等のメモリ消費を最大 50%・小規模マップの `slots` を最大 87.5% 削減し、大規模グラフや JSON デコードのキャッシュミスを減らす） |
| 規模 | M |
| 依存 | [C09](../_features/_completed/C09-hash-map.md), [PM01](_completed/PM01-value-layout.md) |
| 後続 | – |
| 関連 | [C23](../_features/C23-vec-and-hashmap-in-place-mutation-apis.md), [PR24](PR24-dynamic-bitmask-else-branch-and-string-vec-bounds.md), [PM05](_completed/PM05-small-allocator.md) |
| 状態 | todo |
| 起票 | 2026-12-07（`langs-bench-dijkstra` 35.4 万頂点 `HashMap<i32, i32>` のメモリ内訳 32 B/要素・16 MiB と、フラット表 8 B/slot・4 MiB の速度・RSS 比較から起票） |
| 承認 | 不要（公開 API・挿入順反復・`with_seed` の SipHash-1-3 防御・JSON エンコード順を一切変えない内部表現の最適化） |
| 改善する劣位 | `std/HashMap.tz`（および `HashSet.tz`）が要素数にかかわらず常に `slots: Vec<i64>`（1 スロット 8 B）を確保し、かつ比較が 1 命令で済むスカラー整数キーでも全 `Entry` に `hash: i64`（8 B）を保持している |
| 主な影響ファイル | `std/HashMap.tz`, `std/HashSet.tz`, （スカラー特殊化または組み込み補助を行う場合）`src/check/builtins.rs` / `src/llvm_bulk.rs`, `tests/hash_map.rs`, `tests/features.mjs`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | 小規模マップ群（要素数 8〜64 × 10 万個）および大規模マップ（35 万〜100 万要素の `HashMap<i32, i32>` / `HashMap<string, i64>`）の最大 RSS・`Alloc.bytes`・挿入／検索時間 |

## 目的

`HashMap` / `HashSet` が仕様として保証している **「挿入順の決定的な保持（削除時は swap-remove）」** および **「`with_seed` / `randomized` による SipHash-1-3 衝突耐性」** を 100% 維持したまま、Python `dict` や Rust `indexmap` と同じ **適応幅スロット配列（1 / 2 / 4 / 8 バイト）** および **軽量キーでの `Entry` コンパクト化** を導入し、メモリ使用量とランダムアクセス時のキャッシュミスを大幅に削減する。

## 現状

`std/HashMap.tz`（1〜2 行）の現在の内部表現は以下の通りである：

```tsuzuri
private record Entry<'key, 'value> { hash: i64, key: 'key, value: 'value }
record HashMap<'key, 'value> { entries: Vec<Entry<'key, 'value>>, slots: Vec<i64>, key0: i64u, key1: i64u, keyed: bool }
```

この表現には以下の 2 つのメモリ・キャッシュ上の無駄がある：

1. **`slots` が規模によらず常に 64-bit `i64`（8 バイト/スロット）を消費している**:
   - `slots` に入っている値は「空を表す `-1`、または `0 ..< entries.length` の添字」だけである。
   - にもかかわらず、要素数 4 個の小さなマップ（JSON の小オブジェクト等、`slots` 長 8）でも `8 × 8 B = 64 B`、354,297 頂点のマップ（`slots` 長 $2^{20} = 1,048,576$）でも **`8.00 MiB`** を `slots` だけで消費している。
   - `slots` 長が $\le 128$ なら `i8`（1 B）、$\le 32,768$ なら `i16`（2 B）、$\le 2^{31}$ なら `i32`（4 B）で `-1` と全有効添字を完全に表現できる（20 億要素以下のすべての実用マップで `slots` メモリが **1/2〜1/8** になる！）。
2. **比較が 1 命令で終わるスカラー型キーでも `Entry` ごとに `hash: i64`（8 バイト）を抱えている**:
   - 文字列や大きな構造体キーでは、`Entry.hash == hash` を先に比較して不一致時の高コストな `Eq.eq` をスキップし、`rebuild` 時の再ハッシュも省くために `hash: i64` が有効に働く。
   - 一方、`HashMap<i32, i32>` のようにキーも値も 4 バイト整数のケースでは、本来 `key + value = 8 B` なのに `hash: i64`（8 B）のせいで `Entry` が **16 B（2 倍）** に膨らみ、`35.4 万頂点` で `entries` `8.0 MiB` + `slots` `8.0 MiB` = **計 `16.0 MiB`**（1 要素あたり約 32 B）に達して CPU キャッシュから溢れていた。

## 仕様（案）

### Phase 1: 適応ビット幅インデックス表 `Slots`（純 Tsuzuri 標準ライブラリのみで完結可能）

- `slots` フィールドを要素数（テーブルサイズ `size`）に応じた共用体（例: `private union Slots = Empty | B1 of [i8] | B2 of [i16] | B4 of [i32] | B8 of [i64]`、または単一の `[ubyte]` バッファ＋幅シフト `width_log2: ubyte` 上で [D18](../_features/_completed/D18-unaligned-byte-word-load-store.md) / 型付き読み書きを行う表現）へ置き換える：
  - **重要（分岐オーバーヘッドの比較）**:
    - 検索ごとの `match slots` はテーブルあたり **1 回だけ**（内側プローブループの外！）で行い、各幅専用のプローブ関数 `probe_i8` / `probe_i16` / `probe_i32` / `probe_i64` へ入るため、プローブループ内にはタグ分岐が **0 回** しか入らない！
    - かつ `[i8]` / `[i16]` / `[i32]` / `[i64]` はそのまま不変長配列 `[T]`（要素書き換えのみ、リサイズ時は `rebuild` で新配列を作る設計が既に現行 `HashMap.tz` にある！）なので、`Vec` ラッパーの余分な `capacity` ワード（8 B）すら不要になり、[PR10](_completed/PR10-bounds-check-assert-mask-and-field-length.md) / [PR24](PR24-dynamic-bitmask-else-branch-and-string-vec-bounds.md) の `pos & mask` 境界検査除去も直接効く！
  - 幅の閾値（`-1` を空センチネルとする符号付き整数）：
    - `size == 0`: `Empty`（ヒープ確保 **0 回**！）
    - `size <= 128`（要素数 $\le 64$）: `B1`（`[i8]`、添字 `0..=63` と空 `-1` が収まる。`slots` 87.5% 削減）
    - `size <= 32768`（要素数 $\le 16,384$）: `B2`（`[i16]`、`slots` 75% 削減）
    - `size <= 2147483648`（要素数 $\le 2^{30}$）: `B4`（`[i32]`、`slots` 50% 削減）
    - それ以上: `B8`（`[i64]`）

### Phase 2: プリミティブキーにおける `Entry` 内の `hash: i64` 保持省略（計測のうえ判断）

- `keyed == false` の既定ハッシュ（および `with_seed` の `sip13`）とも、プリミティブ整数・文字・`bool` キー（`i8`〜`i64u`, `char`, `utf8char`, `bool`）では `Eq.eq` が 1 レジスタ比較命令、`hash_of` も数命令のレジスタ演算であり、メモリ上の 8 バイト `hash` を読むより速い。
- コンパイラ内部の型判定組み込み（例: `Array.__fill`（C13）と同様の型特性分岐、またはレイアウト特殊化）により、これらの平たい小スカラーキーでは `Entry` に 64-bit `hash` を持たせない（または Phase 1 単体での改善幅と特殊化コードサイズを比較計測し、明確な利得がある場合に採用する）。

## 設計

1. `std/HashMap.tz` の `slots: Vec<i64>` を `Slots`（`Empty | B1 of [i8] | B2 of [i16] | B4 of [i32] | B8 of [i64]`）へ変更し（`HashMap` レコードのフィールドは `private` 相当の不透明利用が原則だが、既存テストでフィールド直接参照がないことを `grep` で確認する。`E1022` で標準ライブラリの `HashMap` 構築・分解は既に外部非公開として保護されている）、`HashSet.tz` も同じ恩恵を受けることを確認する。
2. 各幅のプローブループ先頭に `assert (mask >= 0 && mask < slots.length)`（[PR24](PR24-dynamic-bitmask-else-branch-and-string-vec-bounds.md) 連携、定数サイズテスト等も含む）を置き、キャッシュ効率と命令数を逆アセンブルで確認する。
3. [C23](../_features/C23-vec-and-hashmap-in-place-mutation-apis.md)（`insert_mut` / `get_or_insert_with_mut`）と競合しないよう内部ヘルパーを整理する。

## テスト計画

- **幅遷移境界の徹底検証（最重要）**:
  - 要素数を `0 → 1 → 64 → 65（B1 から B2 へ昇格！）→ 16,384 → 16,385（B2 から B4 へ昇格！）` まで連続挿入し、途中で `remove`（後方シフト `unlink` と末尾要素の `swap` 再リンク！）と `get`・`longest_probe`・反復順序（挿入順保持）を全境界で検証する！
  - 特に **`B1`（`i8`）で要素数 `64`（最大添字 `63`、`size = 128`）および `B2`（`i16`）で要素数 `16,384`（最大添字 `16,383`、`size = 32,768`）** において、符号付き上限 `127` / `32,767` の範囲内でオーバーフローが絶対に起きないことを境界テストで証明する。
- **メモリ・速度計測**:
  - 10 万個の小規模 `HashMap<string, i64>`（各 16 要素）と、35.4 万要素の `HashMap<i32, i32>` で `Alloc.bytes`・最大 RSS・挿入＋検索時間を前後 9 サンプル計測し、`docs/benchmarks.md` に記録する。

## 受け入れ条件

- [ ] `HashMap` / `HashSet` のスロット表が要素数に応じて 1 / 2 / 4 / 8 バイト幅に圧縮され、空マップ確保数が 0 回、35 万要素規模で `slots` メモリが半減、64 要素以下で 1/8 になっている。
- [ ] `B1 → B2 → B4` の全昇格境界・削除再リンク・`with_seed`・JSON エンコード順を含む全テスト（native / WASM、`-O0` / `-O3`、ASan）が通過している。
- [ ] 9 サンプル以上の前後計測（時間・確保バイト数・最大 RSS）が `docs/benchmarks.md` に記録されている。

## 対象外

- `HashMap` への新しい公開関数の追加（`insert_mut` や `get_or_insert` は [C23](../_features/C23-vec-and-hashmap-in-place-mutation-apis.md) で扱う）。
