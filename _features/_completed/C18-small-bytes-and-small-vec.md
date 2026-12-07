# C18: 短バイト列・小要素列のインライン保持コンテナ（`SmallBytes`・`SmallVec`）

| 項目 | 内容 |
| --- | --- |
| ID | C18 |
| 優先度 | P2（`"+OK"`・キー名・短いヘッダや小要素リストでヒープ確保を完全にゼロにしつつ超過時は自動でヒープへ移行する） |
| 規模 | M |
| 依存 | [A16](A16-fixed-arrays.md), [C02](C02-growable-vec.md), [C08](C08-mutable-slices.md), ([A41](../A41-fixed-array-mutable-slice.md)), ([A45](../A45-fixed-array-const-expr-length-and-byte-limit.md)) |
| 後続 | – |
| 関連 | [C14](C14-vec-bulk-extend-and-slice-views.md), [PM03](../../_perfs/_completed/PM03-compact-strings.md), [PM11](../../_perfs/_completed/PM11-small-allocator-inline-fast-path.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roc-redis` を参考にした Redis 短応答・キー構築のヒープ確保分析から起票） |
| 承認 | 自律確定（opt-in 二段構成 `std/SmallBytes.tz`（30 バイトインライン・64 バイト値サイズ）＋ `std/SmallVec.tz`（`SmallVec<'a, const N: i64>`）を採用） |
| 改善する劣位 | `[ubyte]` や `Vec<'a>` は 1〜23 バイトの極小データでも必ずヒープ確保を伴い、所有ツリー（`Resp.Value` 等）に短文字列や小配列を多数保持するとアロケータとポインタ追跡がボトルネックになる |
| 主な影響ファイル | `std/SmallBytes.tz`（および／または `std/SmallVec.tz`）, `src/stdlib.rs`, `tests/fixed_arrays.rs`, `tests/vec.rs`, `tests/std_argument_order.rs`, `tests/std_examples.rs`, `docs/language.md`, `docs/architecture.md` |

## 目的

短いバイト列（例: 22〜23 bytes 以下、32B 構造体なら最大 30〜31 bytes 以下）および少数の要素列を**値自身のインライン領域にヒープ確保ゼロで保持**し、上限を超えたときだけ自動的にヒープ配列／`Vec` へスピルする **`SmallBytes`**（および汎用 **`SmallVec<'a, N>`**）を標準ライブラリとして提供する。

## 現状

- Redis・HTTP・JSON・LSP などの実ワークロードでは、ステータスリプライ（`"OK"`, `"PONG"`, `"QUEUED"`）、キー名（`"user:1001:profile"`）、小バルク値、4〜8 個のコマンド引数配列など、データの大多数が 24〜32 bytes 以内に収まる。
- しかし現行の `[ubyte]`・`utf8string`・`Vec<T>` は空でない限り必ずヒープ確保を行うため、[A46](../A46-union-named-regions.md) のゼロコピー借用が使えない「呼び出し元が所有して持ち回る値（キャッシュエントリ、チャネル経由で別 tzroutine へ `Send` するメッセージ等）」では毎回 `malloc`/`free` とキャッシュミスが発生する。
- [A41](../A41-fixed-array-mutable-slice.md)（固定長配列 `[T; N]` からの排他スライス `ref mut [T..]`）と [C14](C14-vec-bulk-extend-and-slice-views.md)（`Vec.as_slice` / `as_mut_slice`）が揃うと、インライン時は `[T; N]` の部分スライス、スピル時は `Vec<T>` のスライスを返す安全な実装が `unsafe` なしで綺麗に構築できる！

## 仕様（案）

標準ライブラリ規約（D-59: 対象コンテナを最後の引数）に従う：

1. **`SmallBytes`（バイナリセーフ短バイト列、最優先）**:
   - レイアウト例（32 bytes 値サイズ・8 byte アラインメント）:
     - `Inline` ケース: `[ubyte; 30]` + 長さ `ubyte`（0..=30 bytes までヒープ確保 **0 回**！）
     - `Heap` ケース: `[ubyte]`（または `Vec<ubyte>`、31 bytes 以上）
     - [PM01](../../_perfs/_completed/PM01-value-layout.md) のタグ最適化により全体が 32 bytes に収まることを確認する（または 24 bytes レイアウトで最大 22 bytes インラインと比較計測して決定）。
   - 主な操作: `empty`, `of_slice :: ref [ubyte] -> SmallBytes`, `of_bytes :: own [ubyte] -> SmallBytes`, `as_slice :: ref SmallBytes -> ref [ubyte]`, `length`, `is_inline`, `to_bytes :: own SmallBytes -> [ubyte]`, および `Eq` / `Ord` / `Hash` / `Display` / `Default` インスタンス。
2. **`SmallVec<'a, N>`（汎用インライン付き可変長ベクタ、Phase 2 または同時実装）**:
   - `N` 個までは固定長ストレージに保持し、`N` を超えると `Vec<'a>` に移行する（非 `Copy` 要素の場合は未初期化スロットを置かないよう `Copy + Default` 要素向けから始めるか、小さな内部組み込みで未初期化インラインスロットを `Vec` 同様に安全管理する）。
   - `push`・`extend_slice`・`pop`・`clear`・`as_slice`・`as_mut_slice` を `Vec` と対称な引数順で提供する。

## 設計

1. [A41](../A41-fixed-array-mutable-slice.md) 完了後、まず純粋な Tsuzuri コード（`union SmallBytes = Inline of (i8u * [ubyte; 30]) | Heap of [ubyte]` 等）で生成されるレイアウトサイズ（`storage_layout`）と `as_slice` のアセンブリを確認し、余分なコピーなく内部固定長配列へのスライス参照が返せるか検証する（値移動ではなく `ref SmallBytes` 上の場所借用として `ref s[0..<len]` が返せることを確かめる）。
2. `SmallVec<'a, N>` で任意型 `'a`（`Default` 不要・`Drop` 対応）を扱う場合は、`src/llvm_bulk.rs` に小規模組み込みを追加して `[0..<len]` のみを正確に `drop` / `clone` する。
3. `tests/std_argument_order.rs`・`tests/std_examples.rs`・`docs/language.md`・`Tsuzuri-Reference` を更新する。

## テスト計画

- 0〜30 バイトの `SmallBytes.of_slice`・比較・ハッシュ・スライス借用で `Alloc.count` が **0 回** であり、31 バイト以上でシームレスにヒープへ移行し全バイト・順序比較（`Ord`）・ハッシュ（インラインとヒープで同じバイト列なら同一ハッシュ値になること！）が一致することを検証する。
- `as_slice` の借用生存中に元の `SmallBytes` / `SmallVec` を書き換え・移動しようとすると `E1014` / `E1013` で拒否されることを確認する。

## 受け入れ条件

- [x] 閾値以下のバイト列で `SmallBytes` のヒープ確保回数が `0` 回であり、閾値超過時と観測動作（`Eq`/`Ord`/`Hash`/`as_slice`）が完全に一致する。
- [x] 借用安全性・`Send`/`Sync`・全 5 ホスト＋WASM の `-O0` / `-O3` テストが通過する。
- [x] `tests/std_argument_order.rs`・`tests/std_examples.rs`・`docs/language/05-control-and-expressions.md`・`docs/architecture/03-frontend-and-types.md` が更新・通過している（`docs/language.md`・`docs/architecture.md`・`Tsuzuri-Reference` はバッチトレイン Phase 2 の統合工程で反映）。

## 実装サマリー

- opt-in 標準モジュール `std/SmallBytes.tz` および `std/SmallVec.tz` を新設し、`crates/tsuzuri-stdlib/src/lib.rs`（`SOURCES`・`RESERVED_MODULES`・`opaque_record`）および `src/stdlib.rs`（`OPT_IN`）に登録した。
- **採用レイアウト**: Tsuzuri の `match` パターン束縛の借用規則（`E1013`）を避けて `as_slice :: ref SmallBytes -> ref [ubyte]` / `ref SmallVec<'a, N> -> ref ['a]` がゼロコピー共有スライスを直接返せるよう、`union` ではなく不透明 `record` レイアウト `{ heap: Vec<T>, len: i64, inline: [T; N], spilled: bool }` を採用した（`SmallBytes` は `N = 30`・合計 64 バイト、`SmallVec<'a, const N: i64>` は A16 長さパラメーター `0..=1024` に対応）。
- `spilled == false` の間は `heap` に空 `Vec.empty()` を保持するため 0〜30 バイト（`SmallVec` は 0〜`N` 要素）でヒープ確保回数が厳密に 0 回であり、超過時は `Vec.extend_slice` による 1 回の確保でヒープへ移行する。`Eq`・`Ord`・`Hash`・`Display` をすべて `as_slice` 経由で定義したため、インライン表現とスピル後表現で同一要素列ならハッシュ値・順序・表示が常に一致する。
- `SmallVec<'a, const N: i64>` は純粋な標準ライブラリ実装として `Copy` 要素（`empty`/`of_slice`/`of_array` は `Default`、`with_fill` は任意の `Copy`）を対象とし、edition 2027 の固定長配列要素代入により `push_mut`・`set_mut`・`extend_slice`・`pop_mut`・`clear_mut` を提供する。`as_mut_slice`（A41 依存）および未初期化インラインスロットによる非 `Copy` / `Drop` 要素直接保持（`src/llvm_bulk.rs` 組み込み依存）は後続拡張点として整理した。
- `tests/small_vec.rs`（`suite_stdlib` 統合）で native／WASM `-O0`／`-O3` 実行、`Alloc.since` による 0 回確保検証、インライン／スピル間 `Eq`・`Ord`・`Hash`・`Display`・`HashMap` キー一致、`Send`/`Sync`（`Arc`/`tzroutine`）、借用 `E1014`/`E1013`、`Drop` ラッパー解放、範囲外トラップ、および 48 件（`SmallBytes` 24 + `SmallVec` 24）の doc-test 全通過を確認した。

## 対象外

- 組み込み `string` / `[T]` 型自体の ABI 変更（ホスト ABI `{ ptr, i64 }` を壊さないため別型として提供する）。
