# KS05: コレクション・数値・FFI モジュールの関数名シンプル化と重複排除

| 項目 | 内容 |
| --- | --- |
| ID | KS05 |
| 優先度 | P2（`.NET List<T>` 直訳の長大なコレクション関数名と、`PriorityQueue`・`Fft`・`MatrixView`・`ObjC` の意味重複を一掃する） |
| 規模 | L |
| 依存 | KS04 |
| 後続 | KS06 |
| 状態 | done（2026-12-13。コレクション 16 モジュールおよび `Fft`・`MatrixView`・`Tensor`・`TensorCodec`・`TensorIO`・`ObjC` 計 22 モジュール 138 旧名を簡潔な関数名へ改名し、`std/Tensor.tz` 再生成、16 組み込み関数と内部フック更新、`renamed_std_function` による `E1040` + `tsuzuri fix` 1 ラウンド移行を実装） |
| 起票 | 2026-12-11（[GUIDE D-70](../GUIDE.md#d-70-linux-kernel-coding-style-準拠と標準ライブラリ関数名のシンプル化重複排除ks01ks06)。HEAD `434b917f` で確認） |
| 承認 | 承認済み（2026-12-11、D-70。改名一覧および `docs/stability.md` の「既知の例外」扱いを承認） |
| 改善する劣位 | `Vec`・`Array`・`List` に `.NET` 直訳の説明的命名（`ensure_capacity`, `trim_excess`, `true_for_all`, `sort_by_descending`, `binary_search`）や `_in_place` と `_mut` の不統一があり、さらに `PriorityQueue.enqueue`（`queue` 重複）、`Fft.fft`（39/48 関数で `fft` 重複）、`MatrixView.of_matrix`、`ObjC.call_block` / `load_weak` などの意味重複が存在する |
| 手本にする既存実装 | KS03・KS04（`renamed_std_function` による `E1040` + `tsuzuri fix`）、G35（`complexity:Array`〜`complexity:HashSet` の 7 生成ブロック） |
| 主な影響ファイル | `std/Array.tz`, `std/Vec.tz`, `std/List.tz`, `std/SmallVec.tz`, `std/Map.tz`, `std/Set.tz`, `std/HashMap.tz`, `std/HashSet.tz`, `std/PriorityQueue.tz`, `std/Iter.tz`, `std/Arena.tz`, `std/BumpArena.tz`, `std/Channel.tz`, `std/ReceiveOnly.tz`, `std/SendOnly.tz`, `std/SyncMap.tz`, `std/Fft.tz`, `std/MatrixView.tz`, `std/Tensor.tz`, `std/tensor/*.part`, `std/TensorCodec.tz`, `std/TensorIO.tz`, `src/check/builtins.rs`, `src/check/checker_expr.rs`, `src/copies.rs`, `src/coverage.rs`, `src/find.rs`, `src/hints.rs`, `src/soa.rs`, `tests/fixtures/capabilities/std-table.txt`, `tests/removed_features.rs`, `docs/stability.md`, `docs/language/03-types-and-memory.md`, `docs/language/05-control-and-expressions.md`, `docs/language.md`, `guide/language.md`, `guide/ownership.md` |

## 実装者向け早見

1. **範囲**:
   - コレクション全般の長さ・容量・検索・整列・反復・in-place 接尾辞を C 風の短い語彙（`len`, `cap`, `with_cap`, `bsearch`, `rsort`, `grow`, `shrink`, `all`, `each`, `has`, `*_mut`）へ統一する。
   - `PriorityQueue`（`enqueue`/`dequeue` → `push`/`pop`）、`Fft`（`fft`/`ifft` → `fwd`/`inv` 等）、`MatrixView` / `Tensor`、`TensorCodec` / `TensorIO`（`safetensors` → `st`, `open_mmap_*` → `mmap_*`）、`ObjC`（`call_block` → `call` 等）のモジュール名・型名重複を解消する。
2. **触ってはいけない**: D-59 の引数順序、`Array.sum` / `Array.min` / `Array.max` の実行時 CPU ディスパッチ（`src/llvm_arrays.rs` 等が関数名を参照している場合は新旧整合を確認；`sum` / `min` / `max` 自体は改名しない）、`@soa` 自動導出の意味論（`src/soa.rs` が生成する `Vec.with_cap` 呼び出しのみ新名へ更新）。
3. **最初に読む**: ① [GUIDE D-70](../GUIDE.md#d-70-linux-kernel-coding-style-準拠と標準ライブラリ関数名のシンプル化重複排除ks01ks06)、② `src/soa.rs`・`src/copies.rs`・`src/coverage.rs` の `Array.length` / `Vec.with_capacity` 参照箇所、③ `scripts/gen-docs.mjs` の `PLACEMENTS`（7 つの `complexity:*` ブロック）。
4. **完了の見分け方**: 全旧名が `E1040` + `tsuzuri fix` で 1 ラウンド変換され、`docs/language.md` の `complexity:*` 7 ブロックと `std/Tensor.tz` が再生成一致し、T2 全テスト（`@soa`・SIMD・`Fft`・`ObjC` 含む）と `check-pr-ready.mjs` が通る。

## 目的

1. コレクション・コンテナ全体で共通の短い語彙（`len`, `cap`, `with_cap`, `grow`, `shrink`, `bsearch`, `has`, `all`, `each`, `*_mut`）を確立し、モジュールごとに異なる `.NET` / `Rust` / `F#` 由来の冗長名を統一する。
2. `PriorityQueue.enqueue`・`Fft.fft`・`MatrixView.of_matrix`・`ObjC.call_block` のようなモジュール名／型名の反復を根絶する。

## 着手条件と停止条件

### 着手条件

- KS04 が `done` であること。

### 停止条件

- **S1**: `@soa` 導出レコード（`src/soa.rs`）や暗黙コピー警告 `--warn implicit-copy`（`src/copies.rs`）が内部で参照する関数名の更新漏れにより壊れる。
- **S2**: `src/polymorph.rs` の `honors_the_exact_specialization_limit` が失敗する。
- **S3**: `WaitGroup.wait` や `SendOnly.send` のような自然な単一動詞（対象外）まで誤って変更してしまう。

## 現状（HEAD `434b917f` で確認）

- `src/` 内で参照されている主なコレクション関数名:
  - `Array.length`: `src/copies.rs`, `src/coverage.rs`, `src/find.rs`, `src/hints.rs`, `src/lib.rs`。
  - `Vec.with_capacity`, `Vec.length`, `Vec.capacity`: `src/check/builtins.rs`, `src/soa.rs`。
  - `Channel.length`, `Channel.capacity`, `ReceiveOnly.*`, `SendOnly.*`, `ObjC.*`: `src/check/builtins.rs`。
- `tests/fixtures/capabilities/std-table.txt` に載っている対象関数: `Array.random_shuffle_in_place`（`random` 権限）→ 新名 `Array.shuffle_mut`（または `random_shuffle` 系と揃え下記仕様参照）。

## 変えてはいけない意味

- コレクションの計算量（`@complexity`）、安定ソートの順序、二分探索が見つからないときのビット反転挿入位置（`~~~idx`）、`Arena` の世代検査、`Fft` の決定論的丸めと並列ビット一致、`ObjC` の ARC retain/release 規則。

## 仕様

### 1. コレクション・同期プリミティブ横断の改名表

| 対象モジュール | 旧関数名 → **新関数名** |
| --- | --- |
| 長さ・容量を持つ全モジュール（`Array`, `Vec`, `List`, `SmallVec`, `Map`, `Set`, `HashMap`, `HashSet`, `PriorityQueue`, `Arena`, `BumpArena`, `Channel`, `ReceiveOnly`, `SendOnly`, `SyncMap`） | `length` → **`len`**, `capacity` → **`cap`**, `with_capacity` → **`with_cap`**, `with_capacity_and_seed` → **`with_cap_seed`**, `inline_capacity` → **`inline_cap`**, `set_capacity` → **`set_cap`**, `allocated_bytes` → **`used`**（`BumpArena`） |
| `Map`, `HashMap` | `contains_key` → **`has`**, `contains_key_ref` → **`has_ref`**（`Set`/`HashSet`/`Arena` の `contains` も統一する場合は `has` / `has_ref`） |
| `Vec`, `PriorityQueue` | `ensure_capacity` → **`grow`**, `ensure_capacity_mut` → **`grow_mut`**, `trim_excess` → **`shrink`** |
| `PriorityQueue` | `enqueue` → **`push`**, `enqueue_mut` → **`push_mut`**, `dequeue` → **`pop`**, `dequeue_mut` → **`pop_mut`**, `enqueue_dequeue` → **`push_pop`**, `enqueue_dequeue_mut` → **`push_pop_mut`**, `dequeue_enqueue` → **`pop_push`**, `dequeue_enqueue_mut` → **`pop_push_mut`** |
| `Array`, `Vec`, `List` | `binary_search` → **`bsearch`**（派生 `binary_search_range` → **`bsearch_range`**, `binary_search_with` → **`bsearch_with`**, `binary_search_withr` → **`bsearch_withr`**, `binary_searchr` → **`bsearchr`**）, `sort_descending` → **`rsort`**, `sort_by_descending` → **`rsort_by`** |
| `Vec`, `Iter`, `SyncMap` | `Vec.true_for_all` → **`Vec.all`**, `Vec.true_for_allr` → **`Vec.allr`**, `Vec.for_each` → **`Vec.each`**, `Vec.for_eachr` → **`Vec.eachr`**, `Iter.for_each` → **`Iter.each`**, `SyncMap.for_each` → **`SyncMap.each`** |
| `_in_place` 接尾辞の `_mut` 統一（`Array`, `MatrixView`, `Tensor`） | `Array.sort_in_place` → **`Array.sort_mut`**, `sort_in_place_by` → **`sort_by_mut`**, `sort_in_place_with` → **`sort_with_mut`**, `random_shuffle_in_place` → **`random_shuffle_mut`**, `random_shuffle_in_place_by` → **`random_shuffle_by_mut`**, `random_shuffle_in_place_with` → **`random_shuffle_with_mut`**, `MatrixView.map_in_place` → **`MatrixView.map_mut`** |

### 2. 数値・テンソル・FFI モジュールの重複排除改名表

| モジュール | 旧関数名 → **新関数名** |
| --- | --- |
| `Fft` | `fft` → **`fwd`**, `fft_with` → **`fwd_with`**, `fft_axis` → **`fwd_axis`**, `fft_parallel` → **`fwd_parallel`**, `ifft` → **`inv`**, `ifft_with` → **`inv_with`**, `ifft_axis` → **`inv_axis`**, `ifft_parallel` → **`inv_parallel`**, `fft2` → **`fwd2`**, `fft2_parallel` → **`fwd2_parallel`**, `ifft2` → **`inv2`**, `ifft2_parallel` → **`inv2_parallel`**, `fftn` → **`fwdn`**, `fftn_with` → **`fwdn_with`**, `ifftn` → **`invn`**, `ifftn_with` → **`invn_with`**, `rfft` → **`r2c`**, `rfft_with` → **`r2c_with`**, `rfft_axis` → **`r2c_axis`**, `rfft2` → **`r2c2`**, `rfftn` → **`r2cn`**, `rfftn_with` → **`r2cn_with`**, `irfft` → **`c2r`**, `irfft_len` → **`c2r_len`**, `irfft_with` → **`c2r_with`**, `irfft2` → **`c2r2`**, `irfftn` → **`c2rn`**, `irfftn_with` → **`c2rn_with`**, `hfft` → **`h2r`**, `hfft_len` → **`h2r_len`**, `hfft_with` → **`h2r_with`**, `ihfft` → **`r2h`**, `ihfft_with` → **`r2h_with`**, `fftshift` → **`shift`**, `fftshift_axes` → **`shift_axes`**, `ifftshift` → **`ishift`**, `ifftshift_axes` → **`ishift_axes`**, `fftfreq` → **`freq`**, `rfftfreq` → **`rfreq`**, `execute` → **`exec`**, `execute_into` → **`exec_into`**, `execute_in_place` → **`exec_mut`**, `plan_length` → **`plan_len`**, `plan_work_length` → **`plan_work_len`** |
| `MatrixView` / `Tensor` | `MatrixView.of_matrix` → **`MatrixView.of`**, `MatrixView.to_matrix` → **`MatrixView.own`**, `Tensor.to_tensor` → **`Tensor.own`** |
| `TensorCodec` | `encode_safetensors` → **`encode_st`**, `encode_safetensors_with` → **`encode_st_with`**, `decode_safetensors` → **`decode_st`**, `inspect_safetensors` → **`inspect_st`** |
| `TensorIO` | `load_safetensors` → **`load_st`**, `save_safetensors` → **`save_st`**, `save_safetensors_with` → **`save_st_with`**, `open_mmap_npy` → **`mmap_npy`**, `open_mmap_npy_as` → **`mmap_npy_as`**, `open_mmap_safetensors` → **`mmap_st`** |
| `ObjC` | `exception_name` → **`exc_name`**, `exception_reason` → **`exc_reason`**, `with_autorelease_pool` → **`pool`**, `call_block` → **`call`**, `copy_block` → **`dup_block`**, `load_weak` → **`load`**, `copy_weak` → **`dup_weak`** |

## 設計

1. `std/Tensor.tz` の変更は必ず `std/tensor/*.part` 側で行い、`node scripts/gen-tensor-operators.mjs` で `std/Tensor.tz` を再生成する。
2. `TAGGED` 8 モジュール（`Array`, `Vec`, `Map`, `Set`, `HashMap`, `HashSet`, `List`, `String`）の `/// @see` タグを新名へ更新し、`node scripts/gen-docs.mjs` で `docs/language.md` の全 `complexity:*` ブロックを更新する。
3. `src/soa.rs` が生成する AST 内の `Vec.with_capacity` 等を新名 `Vec.with_cap` へ更新する。

## 実装手順

### 手順 1: `src/` 組み込み・フック更新と対象 `std/` モジュール改名・`E1040` 登録

- **変更**: `src/check/builtins.rs`, `src/check/checker_expr.rs`, `src/copies.rs`, `src/coverage.rs`, `src/find.rs`, `src/hints.rs`, `src/soa.rs`, 対象 `std/*.tz`, `std/tensor/*.part`, `tests/removed_features.rs`
- **確認**:
  ```sh
  node scripts/gen-tensor-operators.mjs
  cargo nextest run --locked --test std_argument_order --test std_examples --test std_tags --test removed_features
  ```

### 手順 2: リポジトリ内全呼び出し箇所・権限表の更新

- **変更**: `tests/fixtures/capabilities/std-table.txt`, `tests/**`, `examples/**`, `benchmarks/**`, `guide/**`, `vsc/**`
- **確認**:
  ```sh
  cargo build --locked
  target/debug/tsuzuri test --doc std
  node scripts/slot.mjs -- cargo nextest run --locked --workspace
  ```

### 手順 3: 生成ブロック再生成・`docs/`・`Tsuzuri-Reference` 同期

- **変更**: `docs/stability.md`, `docs/language/*.md`, `docs/language.md`, `guide/{language,ownership}.md`, `Tsuzuri-Reference` 対応ページ
- **確認**:
  ```sh
  node scripts/gen-docs.mjs --bin target/debug/tsuzuri
  TSUZURI_BIN=target/debug/tsuzuri node scripts/check-guide.mjs
  node scripts/check-cli-docs.mjs --bin target/debug/tsuzuri
  node scripts/check-pr-ready.mjs
  ```

## テスト計画

- `tests/removed_features.rs` での全改名関数の `E1040` と `tsuzuri fix` 検証。
- `suite_collections`, `suite_numeric`, `@soa` テスト, macOS Objective-C テスト（`tests/*objc*`）。
- `src/polymorph.rs::honors_the_exact_specialization_limit`。

## ドキュメント

- `docs/stability.md`, `docs/language.md`（7 つの `complexity:*` 表を含む）, `guide/language.md`, `guide/ownership.md`, `Tsuzuri-Reference` 対応ページ。

## 受け入れ条件

- [x] 仕様 1・2 の全関数が新名で動作し、旧名は `E1040` + `tsuzuri fix` で 1 ラウンド変換される。
- [x] `PriorityQueue`・`Fft`・`MatrixView`・`ObjC` の意味重複が解消されている。
- [x] `gen-tensor-operators.mjs --check`・`gen-docs.mjs --check`・`check-guide.mjs`・T2 全テスト・`check-pr-ready.mjs` が通過する。

## 落とし穴

- `ObjC` の変更を含むため、macOS 固有テストおよび PR ラベル範囲（`src/check/*objc*.rs` 等に触れる場合の CI スコープ）を意識する（`Builtin::name` の変更のみなら Linux でも全単体テストが走るが、macOS 実機テストも手元で実行して確認する）。
- `Vec.tz` 冒頭の `.NET List<T>` コメントが旧名（`find_index` 以外に `ensure_capacity` 等）を説明している箇所も実態に合わせて更新する。

## 対象外

- `WaitGroup.wait`・`SendOnly.send`（単一責務の自然な動詞のため維持）。
- `Tensor` の `add_scalar_in_place` 等（`+=` 演算子展開の内部プロトコル関数であり、変更する場合は `NC20` の展開器と別途連携する）。
- `IO` モジュールと無修飾組み込み関数（KS06 で実施）。

## 決定事項

- **D1**: `_in_place` 接尾辞は他モジュール（`Vec.pop_mut` 等）と揃えて `_mut` に統一する（D-70）。
- **D2**: `Fft` の関数名はモジュール名 `fft` を繰り返さず `fwd` / `inv` / `r2c` / `c2r` / `h2r` / `r2h` / `shift` / `ishift` / `freq` / `rfreq` とする（D-70）。
