# D24: 分岐なし条件選択組み込み `Int.select` と LZ77 短距離周期重複コピー `Bytes.copy_within_repeat`

| 項目 | 内容 |
| --- | --- |
| ID | D24 |
| 優先度 | P2（Huffman／ビットリーダの分岐予測ミスを除去し、LZ77 伸長の短距離 RLE マッチを 16B SIMD 一括展開に引き上げる） |
| 規模 | M |
| 依存 | [D04](D04-integer-intrinsics.md), [C08](C08-mutable-slices.md), [D18](D18-unaligned-byte-word-load-store.md), ([C13](C13-array-bulk-memcpy-and-copy-within.md)), ([F20](F20-simd-saturating-minmax-and-swizzle.md)) |
| 後続 | – |
| 関連 | [C16](C16-vec-extend-from-within-and-word-push.md) |
| 状態 | done |
| 起票 | 2026-12-07（DEFLATE 展開のさらなる高速化検討——Branchless Dual-Bitbuffer リフィルと短距離重複マッチ SIMD 展開——から起票） |
| 承認 | 自律確定（2026-12-08。公開組み込み `Int.select :: Integer<'a> => bool -> 'a -> 'a -> 'a`、`Bytes.copy_within_repeat :: i64 -> i64 -> i64 -> ref mut [ubyte..] -> unit`、`Bytes.extend_repeat_within :: i64 -> i64 -> ref mut Vec<ubyte> -> unit` を採用） |
| 改善する劣位 | `if cond then a else b` が基本ブロック分割で出力されるため予測困難なビットストリーム更新でも確実に `csel`/`cmov` にする手段がなく、また `memmove`（C13）とは異なる LZ77 の周期 `distance < count` 繰り返しコピーが 1 バイトずつのスカラー複写に落ちる |
| 主な影響ファイル | `std/Bytes.tz`, `src/check.rs`, `src/check/builtins.rs`, `src/call_specialization.rs`, `src/const_rules.rs`, `src/const_machine.rs`, `src/prove_smt.rs`, `src/llvm/emitter_builtins.rs`, `src/llvm.rs`, `src/llvm_bulk.rs`, `src/effects.rs`, `src/pinned_rules.rs`, `tests/integers.rs`, `tests/bytes.rs`, `docs/language/06-numerics-recursion-abi.md` |

## 目的

展開（`Inflate` / `LZ4` / `Zstd` / `Brotli`）および高速パーサにおいて、データ依存の分岐予測ミスと 1 バイト逐次コピーの 2 大ボトルネックを解消する以下のプリミティブを提供する。

1. 両辺を正格評価して基本ブロックを割らずに直接 LLVM `select`（ARM64 `csel`、x86 `cmov`、WASM `select`）へ下降する **`Int.select`**（またはスカラー全般の分岐なし選択）。
2. [C13](C13-array-bulk-memcpy-and-copy-within.md) の `Array.copy_within`（スナップショット `memmove`）では表現できない、**「すでに書き込んだ直前 `distance` バイト前のデータを `count` バイト分、重なりながら周期展開する」LZ77 重複一致コピー `Bytes.copy_within_repeat`**（SIMD `tbl` / `pshufb` / `i8x16.swizzle` 16B 一括展開付き）。

## 現状

- **分岐なし選択の不在**:
  - Tsuzuri の `if cond then a else b` は短絡・副作用順序を守るため常に `then` / `else` / `merge` の 3 基本ブロック＋`phi` として生成される。LLVM の `SimplifyCFG` / `EarlyIfConversion` が `csel`/`cmov` に変換するかどうかはバックエンドのヒューリスティック次第であり、Branchless Bitreader Refill や二分探索・テーブル遷移のようにデータ依存で 50% 予測ミスが起きる箇所でも条件分岐命令が残ることがある。
- **短距離 RLE／周期マッチの 1 バイト逐次化**:
  - LZ77 伸長（DEFLATE, LZ4, Zstd）では `target_pos - source_pos == distance < count` の一致（例: `distance == 1` の 0 埋め RLE、`distance == 3` の RGB ピクセル反復、`distance == 4` の 32-bit ワード反復）が極めて高頻度に出現する。
  - `Array.copy_within`（`@llvm.memmove`）は重なり領域を上書き前の元データとしてコピーするため `distance < count` の周期反復には使えず、素直に書くと `for k in 0..<count do buf[dst + k] = buf[dst - dist + k]` という 1 バイトごとの Load-to-Store Forwarding ストールを伴うスカラー複写になる。
  - `libdeflate` や `zlib-ng` は、`distance == 1` を `memset`、`distance < 16` を 16 本のシャッフルマスク表＋`tbl.16b` / `pshufb`（[F20](F20-simd-saturating-minmax-and-swizzle.md) の `Simd.swizzle` 相当）で 16 バイト幅パターンへ一気に引き伸ばすことで、周期 `3, 5, 6, 7...` を含む全距離を 16 バイト単位のベクトルストアで高速展開している。

## 仕様（案）

1. **分岐なし選択 `Int.select`（または `Copy` スカラー向け `select`）**:
   - シグネチャ例: `Int.select :: Integer<'a> => own bool -> own 'a -> own 'a -> 'a`（数値・スカラー操作規約。あるいは `Copy` スカラー全般を許す場合は対象モジュールを着手時に確定）。
   - 評価順序: `cond`, `when_true`, `when_false` の 3 引数をすべて左から右へ評価した上で、基本ブロックを分割せず単一の `select i1 %cond, <ty> %when_true, <ty> %when_false` 命令を発行する。
   - 効果: `@no_alloc`・`@no_copy`・`@no_trap`・`@terminates`・`pure`。
2. **LZ77 周期重複コピー `Bytes.copy_within_repeat`（D-59: 対象スライスを最後の引数）**:
   - シグネチャ: `Bytes.copy_within_repeat :: own i64 -> own i64 -> own i64 -> ref mut [ubyte..] -> unit`
     - 引数: `(target_index, distance, count, buffer)`（または `(source_index, target_index, count, buffer)` で `source_index < target_index` 時に前方から 1 バイトずつ `buffer[target + i] = buffer[source + i]` した結果と **1 byte の狂いもなく厳密に等価** と定義する。`distance` 指定の方が `distance >= 1` と `target_index >= distance` が明確で LZ77 呼び出し側の引き算ミスも防げる）。
     - 境界検査: `distance >= 1 && count >= 0 && target_index >= distance && target_index <= buffer.length - count`（違反時は 1 バイトも書き換えずに `TrapKind::BoundsCheck` でトラップ。`count == 0` は有効範囲検査後に no-op）。
   - **高速内部実装（観測結果は `for i in 0..<count do buf[target + i] = buf[target - distance + i]` と全ホスト＋WASM で 100% 同一）**:
     - `distance >= count`（非重なり）: `@llvm.memcpy` へ直結。
     - `distance == 1`: `buf[target - 1]` の 1 バイトで `@llvm.memset` へ直結。
     - `distance >= 16`: 16 バイト単位の非整列ベクトルロード＆ストア＋末尾端数処理。
     - `2 <= distance < 16`: 先頭 `distance` バイトから 16 バイト周期シャッフルテーブル（`tbl` / `pshufb` / `i8x16.swizzle`、スカラー環境は 8B 倍増シフト合成）で 16 バイトチャンクを構築し、16 バイト単位で高速ストア（**バッファ末尾 `buffer.length` を 1 バイトたりとも超えてオーバーライト（wild copy）しない安全なループ＋端数処理**とすることで、呼び出し側に余分なスロップ確保を要求せず 100% メモリ安全に保つ！）。
   - （あわせて検討）[C16](C16-vec-extend-from-within-and-word-push.md) と連携する `Vec<ubyte>` 末尾追記版 `Bytes.extend_repeat_within :: own i64 -> own i64 -> ref mut Vec<ubyte> -> unit`（`distance`, `count`, `out`）。

## 設計

1. `src/check/builtins.rs`・`src/llvm/emitter_builtins.rs` に `IntSelect` を追加し、Cranelift / WASM 直接バックエンド（`--backend fast`）でも `select` 命令へ下ろす。
2. `Bytes.copy_within_repeat`・`Bytes.extend_repeat_within` を `src/llvm_bulk.rs`（共有カーネル `@tz.bytes.repeat_copy`）で実装し、全距離 `1..=40` × 全長さ `0..=300` の網羅テストを組む。
3. `docs/language/06-numerics-recursion-abi.md`・`tests/std_argument_order.rs` を更新・検証する。

## テスト計画

- `Int.select`: 全整数型で `true`/`false` 選択が動作し、`--emit llvm` で分岐なしの単一 `select` 命令が出力されることを確認する。
- `Bytes.copy_within_repeat`（**網羅境界テスト必須**）:
  - 全 `distance = 1 ..= 40` × 全 `count = 0 ..= 300` × 非整列 `target_index` の全組み合わせで、ナイーブな 1 バイト逐次参照実装と出力バッファ全バイト（書き換え対象外の前後カナリアバイトを含む！）が native（ARM64 / x86-64）および WASM（スカラー / simd128）の `-O0`・`-O3` で 100% 一致することを検証する。
  - `distance <= 0`、`count < 0`、`target_index < distance`、`target_index + count > len`、`i64::MAX` オーバーフロー境界で確実に `BoundsCheck` トラップしバッファが無傷であることを検証する。

## 受け入れ条件

- [x] `Int.select` が分岐なしの単一 LLVM `select` に下降し、全整数型・全バックエンドで動作する。
- [x] `Bytes.copy_within_repeat` が全距離（特に `distance = 1` および `2..15` の周期重複）・全長さで逐次定義と 1 byte の差もなく一致し、末尾オーバーランを一切起こさない。
- [x] `tests/std_argument_order.rs`・`docs/language.md`（分割章ソース `docs/language/06-numerics-recursion-abi.md`、統合生成および `Tsuzuri-Reference` 同期はバッチトレイン統合時に実施）が更新・通過している。

## 対象外

- 呼び出し側バッファ末尾を越えて書き込む `unsafe` な wild-copy API。

## 実装と検証（2026-12-08）

- **分岐なし条件選択 `Int.select`**:
  - 全 10 整数型（`i8`〜`i128`・`i8u`〜`i128u`）対象の `Builtin::IntSelect`（`Integer<'a> => bool -> 'a -> 'a -> 'a`、`@no_alloc`・`@no_copy`・`@no_trap`・`@terminates`・`pure`）を追加した。
  - `call_specialization::wrapping_builtin` および `FunctionEmitter::wrapping_call` に登録し、直接呼び出しおよび `$builtin` 高階関数ラッパーの双方で 3 引数を左から右へ先行正格評価したのち、基本ブロック分割なしの単一 `select i1 %cond, <ty> %when_true, <ty> %when_false` 命令へ直接下降させた。あわせて `const`／`const def` 評価（`const_rules.rs`・`const_machine.rs`）、SMT 証明（`prove_smt.rs` の `ite`）、および `--backend fast`（Cranelift／WASM 直接翻訳器）に対応した。
- **LZ77 短距離周期重複コピー `Bytes.copy_within_repeat`・`Bytes.extend_repeat_within`**:
  - D-59 規約に従い対象スライス／ベクタを最終引数とする公開組み込み `Bytes.copy_within_repeat :: i64 -> i64 -> i64 -> ref mut [ubyte..] -> unit`（効果: `trap`）および `Bytes.extend_repeat_within :: i64 -> i64 -> ref mut Vec<ubyte> -> unit`（効果: `alloc` + `trap`）を追加した。
  - 単一の符号なし境界比較（`TrapKind::BoundsCheck`）で不正入力を書き込み・再確保前に拒絶したのち、共有カーネル `@tz.bytes.repeat_copy` において `count == 0` は無操作、`distance >= count` は `@llvm.memcpy`、`distance == 1` は `@llvm.memset`、`distance >= 16` は 16B 非整列ベクトル複写ループ＋重複末尾ストア、`2 <= distance < 16` は初期 `[dst - distance ..< dst)` のみを読み取る境界厳守シード構築＋256B 定数シャッフル表（`@tz.bytes.repeat_masks`・`@tz.bytes.repeat_rots`）を用いた 16B 周期レジスタ回転ストア（AArch64 `tbl.16b`・WASM `simd128` `i8x16.swizzle`・x86-64 `--cpu native` SSSE3 `pshufb`、および汎用 SSE2／スカラー WASM の `[48 x i8]` 倍増展開）＋厳密端数ストアを実装し、末尾超過の wild copy を完全に排除した。
- **検証結果**:
  - `cargo fmt --all -- --check`、`cargo clippy --locked --workspace --lib --bins -- -D warnings`: 通過
  - `cargo nextest run --locked --lib -E 'test(/builtin|guide_std|every_private/)'`: 21/21 通過
  - `cargo nextest run --locked --test suite_numeric --test suite_stdlib`: 全件通過（`Int.select` 全 10 整数型の単一 `select` IR・正格評価順序・トラップ順序、`Bytes.copy_within_repeat`・`Bytes.extend_repeat_within` の全 5 ネイティブトリプル＋WASM 2 プロファイル IR 検証、`distance = 1..=40` × `count = 0..=300` × 非整列オフセット・前後カナリア・末尾余裕ゼロ部分スライス・`Vec` 再確保・トラップ時メモリ不変性の Native／WASM スカラー／WASM `simd128` × `-O0`／`-O3` および `--features fast-backend` 網羅検証を含む）

