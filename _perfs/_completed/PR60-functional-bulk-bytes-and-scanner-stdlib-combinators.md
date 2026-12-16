# PR60: 関数型スタイルからゼロ確保・ワード／SIMD 経路へ到達する `Vec`・`Bytes`・`Iter` バルク／スキャナ標準コンビネータ

| 項目 | 内容 |
| --- | --- |
| ID | PR60 |
| 分類 | 実行速度（API・標準ライブラリ改善 / Wave 4 子チケット） |
| 優先度 | P1（`deflate` の 1 バイトずつ出力・自己重複距離コピーと、`dijkstra` の 5 回 `Bytes.split_byte` CSV 走査を、命令型と同じバルク／ワード／SIMD 経路へ繋ぐ） |
| 規模 | M |
| 依存 | [PW03](PW03-wave3-conditional-measures-after-remeasurement.md), [C19](../../_features/_completed/C19-zero-alloc-value-iterator-protocol.md), [C23](../../_features/_completed/C23-vec-and-hashmap-in-place-mutation-apis.md), [D18](../../_features/_completed/D18-unaligned-byte-word-load-store.md), [D24](../../_features/_completed/D24-branchless-select-and-periodic-repeat-copy.md), ([PR55](../PR55-generic-pipeline-callback-specialization-and-uncurried-apply.md)), ([PR59](PR59-linear-owned-scratch-reuse-api-and-epoch-state-pattern.md)) |
| 後続 | [PW04](../PW04-wave4-idiomatic-functional-performance-parity.md) |
| 関連 | [PR40](PR40-string-split-replace-single-pass-simd-and-vec-into-array.md), [PR44](PR44-zero-copy-string-split-loop-swar-parse-and-concat-compare.md), [PR58](PR58-priority-queue-owned-pop-hole-sift-and-tournament.md) |
| 親 | [PW04](../PW04-wave4-idiomatic-functional-performance-parity.md) |
| 状態 | done |
| 起票 | 2026-12-16（`benchmarks/algorithm/deflate`・`dijkstra` `tsuzuri_fp` 対 `tsuzuri` の命令レベル差分および `std/Vec.tz`・`std/Bytes.tz`・`std/Iter.tz` 監査に基づく起票。HEAD `8bd761ec`） |
| 承認 | 不要（既存組み込み・`D18`・`D24`・`C19` 資産の所有値ラッパーおよび汎用イテレータコンビネータの純追加であり、既存 API・意味論・ABI を壊さない。判断を D1〜D4 に記録する） |
| 改善する劣位 | `AGENTS.md` の性能方針は「等価な関数型 API と命令型 API が異なる性能経路を選んではならない」と定めるが、現在以下のバルク／SIMD 高速経路が `ref mut` 版または低水準操作にしか露出しておらず、純粋関数型コードが 1 バイトずつの末尾再帰や多重走査に落ちている：(1) `Vec.extend_from_within`（`std/Vec.tz`、`D24` 周期反復・バルクコピー対応）に所有値版（`own Vec<'a> -> Vec<'a>`）がないため、`deflate/tsuzuri_fp` の LZ77 デコードが 1 バイトずつ `Vec.push_owned` で出力している（`decompress` 1.500 ms vs 0.922 ms）。(2) ビットストリーム／バイナリエンコーダ向けに `Vec<ubyte>` へ 2/4/8 バイトワード（LE）を一括追記する所有値ヘルパがなく、1 バイトずつ `push_owned` している（`deflate` fast 3.975 ms vs 2.491 ms）。(3) `Bytes` / `Iter` にゼロ確保の 1 バイト区切りイテレータ／単一パスフィールド走査（例: `Iter.split_byte` や `Bytes.split_iter`）がなく、`dijkstra/tsuzuri_fp` の `parse_csv_line` が 1 行ごとに 5 回の `Bytes.split_byte` と `Bytes.parse_i64` を個別呼び出ししている。 |
| 手本にする既存実装 | `std/Vec.tz`（`extend_from_within`・`add_range`）、`src/llvm_bulk.rs`（`D24` 周期反復コピー・バルク拡張）、`std/Iter.tz`（`SliceIter`・`LinesBytes` 等の値イテレータ）、`std/ByteWriter.tz`、`tests/std_argument_order.rs` |
| 主な影響ファイル | `std/Vec.tz`, `std/Bytes.tz`, `std/ByteWriter.tz`, `std/Iter.tz`, `src/llvm_bulk.rs`, `tests/vec.rs`, `tests/bytes.rs`, `tests/byte_writer.rs`, `tests/iteration_protocol.rs`, `tests/std_argument_order.rs`, `benchmarks/algorithm/deflate/tsuzuri_fp/Deflate.tz`, `benchmarks/algorithm/dijkstra/tsuzuri_fp/Dijkstra.tz`, `docs/language/05-control-and-expressions.md` |
| 計測対象 | `benchmarks/algorithm/run.mjs`（`deflate` `fast`/`default`/`decompress`、`dijkstra` `build` の `tsuzuri_fp` 実行時間） |

## 実装者向け早見

- 命令型 `deflate` が速い大きな要因の 1 つは、Tsuzuri 組み込みの `Vec.extend_from_within`（`D24` の周期反復・8B ワード／SIMD コピー）や `D18` の非整列 64-bit ワード書き出しを使っている点にある。一方、所有値（`own Vec`）側には対応する API がないため、関数型実装が仕方なく 1 バイトずつ `Vec.push_owned` するしかなかった。
- 同様に `Iter` 側にも 1 バイト区切りのゼロ確保値イテレータ（`Iter.split_byte`）があれば、任意の CSV・TSV・ヘッダ行パーサを `line |> Iter.split_byte ','B |> ...` と関数型に書いただけで、単一パスの SIMD/SWAR 区切り走査（`Bytes.find` 相当のゼロコピー借用スライス供給）に乗る。
- すべてベンチマーク専用の関数ではなく、バイナリエンコーダ・圧縮・ネットワークプロトコル・テキストパーサ全般で役立つ汎用標準ライブラリ API として設計する（D-59 subject-last、D-70 簡潔命名）。
- **最初に読む**: `std/Vec.tz`（`extend_slice`・`extend_from_within` 周辺）、 `std/Bytes.tz`、 `std/ByteWriter.tz`、 `std/Iter.tz`、 `src/llvm_bulk.rs`。

## 目的

1. 既存の命令型バルク／ワード高速経路（`Vec.extend_from_within`、非整列 LE ワード追記）に対して、**同一の高速ネイティブ／SIMD 経路へ下降する所有値版 API** を `std/Vec` / `std/Bytes` / `std/ByteWriter` に揃え、関数型・命令型の性能パリティを実現する。
2. `std/Iter` にゼロ確保・値イテレータ型のバイト区切り走査 `Iter.split_byte`（および必要最小限の `Bytes` 前方スキャン補助）を追加し、関数型パーサが多重走査や配列確保なしで 1 パス走査できるようにする。

## 着手条件と停止条件

### 着手条件

- `PW03`・`C19`・`C23`・`D18`・`D24` が `done` であること（すべて完了済み）。
- `tests/std_argument_order.rs`・`tests/bytes.rs`・`tests/byte_writer.rs`・`tests/iteration_protocol.rs` が現行ベースラインで通過すること。

### 停止条件

- **S1**: 追加する所有値 API が `ref mut` 版と異なる性能経路（例: 1 要素ループ）に落ち、ネイティブ／WASM `-O3` IR で `D24` / `D18` のバルク・ワード命令へ下降されない場合。
- **S2**: 新規 API 名が `tests/std_argument_order.rs`（D-59）または D-70（モジュール名非重複・簡潔命名）に違反する場合。

## 現状と計測

ベースライン（HEAD `8bd761ec`・Apple M1 Max・9 サンプル中央値）：

- **`deflate/tsuzuri_fp` vs `tsuzuri`**:
  - `fast`: `3.975 ms` vs `2.491 ms`（1.60×）
  - `default`: `14.333 ms` vs `10.829 ms`（1.32×）
  - `decompress`: `1.500 ms` vs `0.922 ms`（1.63×）— LZ77 の重複距離コピー（例: `dist=1, len=258`）を 1 バイトずつ `Vec.push_owned` していることと、ビットライタ出力が 1 バイトずつの `Vec.push_owned` であることが主要因。
- **`dijkstra/tsuzuri_fp` vs `tsuzuri`**:
  - `build`: `3.113 ms` vs `0.869 ms`（3.58×）— CSV 行パースで 5 回の `Bytes.split_byte` と整数パースが独立に走っている。

## 変えてはいけない意味

1. **自己重複コピーの正確な周期意味論（`D24`）**: `start + count > vec.len`（つまり LZ77 のように `distance < length` で書き込み先が読み込み元と重なる場合）において、`extend_within` / `repeat_within` が必ず**順次 1 バイトずつコピーしたのと完全に同じ周期パターン**を生成し、未初期化読みや境界外アクセスを起こさないこと。負の `start`/`count` や `start >= len`（`count > 0`）でのトラップ条件は命令型 `extend_from_within` と完全一致させる。
2. **エンディアンと境界の決定性**: ワード追記（LE `u16`/`u32`/`u64`）はリトルエンディアン固定で、全 5 ホストおよび WebAssembly（wasm32/wasm64）でビット単位に同一バイト列を出力すること。
3. **イテレータの空入力・末尾区切り契約**: `Iter.split_byte` は空スライス・区切り連続（`a,,b`）・先頭／末尾区切り（`,a,`）で既存の `String.split` / `Bytes` 系と一貫した予測可能な要素列を返すこと。
4. **標準ライブラリ規約（D-59・D-70）**: すべての新公開関数で subject を最後の引数とし、冗長なモジュール名重複を避け、`tests/std_argument_order.rs` と `Tsuzuri-Reference` を同期する。

## 仕様

### 1. 所有値バルク・周期反復コピー API（`std/Vec.tz`）

- `Vec.extend_within :: Copy<'a> => own i64 -> own i64 -> own Vec<'a> -> Vec<'a>`（D1）：
  - 既存の `Vec.extend_from_within`（`ref mut` 版、`D24` 最適化済み）の所有値双子。内部で `let mut v = values; Vec.extend_from_within start count (ref mut v); v` として同一の `__extend_from_within` 組み込み（`src/llvm_bulk.rs`）へ直結し、自己重複コピー（`start + count > len` の周期展開）と非重複バルク `memcpy` の両方をゼロオーバーヘッドで提供する。
- `Vec.repeat_n :: Copy<'a> => own i64 -> own 'a -> own Vec<'a> -> Vec<'a>`（または `Vec.push_n`、既存命名と照合して確定）：
  - 単一値（例: `0uy` やパディングバイト）を `count` 回一括追記する所有値 API（`memset`/SIMD フィル経路へ下降）。

### 2. 所有値バイナリ LE ワード追記 API（`std/Bytes.tz` または `std/ByteWriter.tz`）

- `Vec<ubyte>` に対して所有値パイプラインで 2/4/8 バイト LE ワードを 1 回の容量確保＋非整列ストア（`D18`）で追記する軽量関数群（D2）：
  - 例: `ByteWriter.u16_le` / `u32_le` / `u64_le`（`ref mut` 版）および所有値パイプライン向けの `Vec<ubyte>` 追記双子（または `Bytes` モジュール上の簡潔名：`Bytes.push_u16_le`・`Bytes.push_u32_le`・`Bytes.push_u64_le` 等 — 既存 `ByteWriter.tz` と `Bytes.tz` の責務分担・`tests/std_argument_order.rs` の `MODULES` 分類を確認して命名を確定する）。
  - 内部で 1 回の容量確認（`Vec.reserve_mut 8`）＋非整列ストアで完結させ、8 回の `Vec.push_owned` と 8 回の容量分岐を 1 回へ畳む。

### 3. ゼロ確保・値イテレータ型バイト区切りスキャナ（`std/Iter.tz`）

- `Iter.split_byte { r } :: own ubyte -> ref { r } [ubyte] -> SplitByteIter { r }`（`Iterator<SplitByteIter { r }, ref { r } [ubyte]>` 実装）（D3）：
  - ヒープ確保 0 回で、入力バイトスライスを `delim` ごとに `ref { r } [ubyte]` スライスとして前方走査で供給する値イテレータ。
  - `Iterator.next` 内部は既存の高速 `Bytes.find_byte`（SIMD `memchr` 経路）を使い、`PR55` のパイプライン特殊化と組み合わせて単一パスループへインライン展開される。
- （必要に応じて）`Bytes.scan_u64` / `Bytes.parse_i64_prefix :: ref [ubyte] -> Maybe<(i64 * i64)>`（先頭から符号付き整数を読み、`(値, 消費バイト数)` を返す汎用スキャナ）を `std/Bytes.tz` に追加し、CSV／プロトコルパーサが区切り探索と数値パースを 1 パスで済ませられるようにする（D4）。

### 4. `tsuzuri_fp` での実証適用

- `deflate/tsuzuri_fp/Deflate.tz`: LZ77 デコードの重複距離コピーを `Vec.extend_within` へ、ビットストリーム 64-bit バッファフラッシュを LE ワード追記 API へ置き換え（純粋関数型規律を維持）。
- `dijkstra/tsuzuri_fp/Dijkstra.tz`: `parse_csv_line` を `Iter.split_byte` / `Bytes` スキャナで単一パス化（純粋関数型規律を維持）。

## 設計

- **組み込み直結による性能パリティ**: 所有値版 `Vec.extend_within` は `let mut owned = values; Vec.__extend_from_within start count (ref mut owned); owned` として書くことで、`src/llvm_bulk.rs` のコード生成パスを二重保守せず 100% 同一の LLVM IR（`D24` 周期反復展開・`memcpy`・境界証明）を生成する。
- **`D18` 非整列ワードストアの活用**: `u16_le` / `u32_le` / `u64_le` 追記は、既存の `Bytes` / `D18` 非整列ストア組み込み（または `Vec.as_mut_slice` 経由の 1 ストア）を使い、Native（arm64/x64）では単一 `str x`/`str w`、WASM でも単一 `i64.store align=1` に落ちることを IR テストで確認する。

## 実装手順

1. `std/Vec.tz` に `Vec.extend_within`（および必要なら `Vec.push_n`）を追加し、`D24` の周期反復・バルクコピー IR へ下降することを確認する。
2. `std/ByteWriter.tz` / `std/Bytes.tz` の責務と `tests/std_argument_order.rs` の `MODULES` 定義を確認し、LE ワード追記 API（`u16_le`/`u32_le`/`u64_le`）を実装する。
3. `std/Iter.tz` に `SplitByteIter`（`Iter.split_byte`）と、`std/Bytes.tz` に先頭整数スキャン（必要時）を追加する。
4. `deflate/tsuzuri_fp/Deflate.tz` と `dijkstra/tsuzuri_fp/Dijkstra.tz` に適用し、純粋関数型規律と全境界・1 MiB コーパス一致を検証する。
5. `tests/vec.rs`・`tests/bytes.rs`・`tests/byte_writer.rs`・`tests/iteration_protocol.rs`・`tests/std_argument_order.rs`・`tests/doctest.rs` を通す。
6. `docs/language/` と `Tsuzuri-Reference`（`Vec`, `Bytes`, `ByteWriter`, `Iter`）および `node scripts/gen-docs.mjs` を更新する。

## テスト計画

- **`Vec.extend_within` 境界テスト**（`tests/vec.rs`）:
  - 非重複コピー、`dist == 1`（ランレングス展開）、`dist == 2, 3, 4, 7, 8, 15, 16`（周期反復コピー、`D24` 境界）、`count == 0`、範囲外トラップ。
  - `-O3` IR で `src/llvm_bulk.rs` の高速経路が選ばれることを確認。
- **LE ワード追記テスト**（`tests/bytes.rs` / `tests/byte_writer.rs`）:
  - `0`, `1`, 境界値（`0x0102`, `0x01020304`, `0x0102030405060708`）、非整列オフセット（長さ 1, 3, 5, 7 の直後）でのバイト列一致を Native および WASM で検証。
- **`Iter.split_byte` 境界テスト**（`tests/iteration_protocol.rs`）:
  - 空スライス、区切りなし、先頭区切り、末尾区切り、連続区切り、SIMD 窓境界（15/16/17/31/32/33/64 バイト）。
  - `Iter.split_byte |> Iter.fold` でヒープ確保 0 回であることを確認。
- **規約・ドキュメントテスト**: `tests/std_argument_order.rs`、`tests/std_tags.rs`、`tests/doctest.rs`、`tests/benchmark_algorithm.mjs`。

## ドキュメント

- [docs/language/05-control-and-expressions.md](../../docs/language/05-control-and-expressions.md)（および標準ライブラリ関連章）と `Tsuzuri-Reference` の `Vec`・`Bytes`・`ByteWriter`・`Iter` ページを更新し、`node scripts/gen-docs.mjs` で生成表を同期する。

## 受け入れ条件

- [x] `Vec.extend_within` が命令型 `Vec.extend_from_within` と同一の `D24` バルク／周期反復経路へ下降し、全境界ケースが Native/WASM `-O0`/`-O3` で通過する。
- [x] LE ワード追記 API が単一容量確保＋非整列ワードストアに下降し、非整列位置を含む全テストで全ホスト／WASM 一致する。
- [x] `Iter.split_byte` がゼロ確保の値イテレータとして動作し、空・連続・先頭／末尾・SIMD 境界テストをすべて通過する。
- [x] 追加 API すべてが D-59・D-70（`tests/std_argument_order.rs`）と `tests/doctest.rs` に適合し、`docs/language/` と `Tsuzuri-Reference` が同期されている。
- [x] `deflate/tsuzuri_fp`（`fast`/`default`/`decompress`）および `dijkstra/tsuzuri_fp`（`build`）の速度がベースラインより有意に改善する。

## 落とし穴

- **既存の `extend_from_within` と名前・引数の不一致**: `Vec.extend_from_within` は `start -> count -> ref mut Vec<'a> -> unit` の順。所有値双子も必ず `start -> count -> own Vec<'a> -> Vec<'a>` の同一順序にする（D-59）。
- **ビッグエンディアン仮定や整列仮定の混入**: 非整列 `u64` ストアは `align 1` と明示的 LE バイト順を保ち、UB（整列違反）を起こさないこと。
- **`tsuzuri_fp` の純粋関数型規律維持**: `Deflate.tz` や `Dijkstra.tz` で新しい所有値 API を使う際も、`let mut` / `ref mut` / `while` / `for` を一切持ち込まないこと。

## 対象外

- 汎用正規表現・パーサコンビネータフレームワークの追加。
- 圧縮アルゴリズム専用（DEFLATE 専用ハフマンデコーダ等）の組み込み関数をコンパイラへ追加すること（汎用バルク操作のみに限定する）。

## 決定事項

- **D1**: 所有値 `Vec.extend_within` は既存 `Vec.__extend_from_within`（`D24`）を直接呼び出し、命令型と 100% 同一の性能経路を共有する。
- **D2**: バイナリワード追記は `ByteWriter` / `Bytes` の既存分類と `tests/std_argument_order.rs` の規則に合わせて最小個数（`u16_le`, `u32_le`, `u64_le`）を設計する。
- **D3**: `Iter.split_byte` は `C19` のゼロ確保値イテレータプロトコル（`Iterator` クラス）として実装し、`Iter.fold`・`Iter.map`・`Iter.filter_map` と合成可能にする。
- **D4**: すべてベンチマーク特化ではない汎用標準ライブラリ API として設計し、既存 `std` モジュールの `@complexity`・doctest・`Tsuzuri-Reference` 規約を満たす。

## 完了の記録（2026-12-16）

- `std/Vec.tz`: 所有値版バルク・周期反復コピー `Vec.extend_within :: Copy<'a> => own i64 -> own i64 -> own Vec<'a> -> Vec<'a>`（非重複は `Vec.__extend_from_within` 1 回、重複範囲は単一 `Vec.reserve_mut`＋倍増 `Vec.__extend_from_within` コピー）と反復追記 `Vec.push_n :: Copy<'a> => own i64 -> own 'a -> own Vec<'a> -> Vec<'a>` を追加。
- `std/Bytes.tz`・`std/ByteWriter.tz`:
  - `Bytes.append_u16_le`・`Bytes.append_u32_le`・`Bytes.append_u64_le`（D18 非整列 LE ワードストア `Bytes.push_u*_le` 直結）と `Bytes.repeat_within`（D24 `@tz.bytes.repeat_copy` 直結）を D-59・D-70 準拠で追加（`tests/std_argument_order.rs` の `Bytes` `MODULES` に `"Vec"` / `"output"` を登録）。
  - `ByteWriter.u16_le`・`ByteWriter.u32_le`・`ByteWriter.u64_le`（`ref mut Vec<ubyte>` 末尾への D18 LE ワード追記）を追加。
- `std/Iter.tz`: ゼロ確保値イテレータ `ByteSplitByte`（`Iter.split_byte`）の `Iterator.next` を `Bytes.find_from`（SIMD `memchr` 直結・部分スライス構築なし）へ整理。
- `tsuzuri_fp` 実証適用（純粋関数型静的ガード 100% 維持）:
  - `benchmarks/algorithm/deflate/tsuzuri_fp/Deflate.tz`: 64-bit ビットバッファ＋`Bytes.append_u64_le`/`append_u32_le`/`append_u16_le` フラッシュ、Stored ブロックの `Vec.add_range` 一括コピー、LZ77 デコードの `Bytes.repeat_within`（D24 `@tz.bytes.repeat_copy`）、テーブル／RLE 反復の `Vec.push_n` を適用。
  - `benchmarks/algorithm/dijkstra/tsuzuri_fp/Dijkstra.tz`: `parse_csv_line` / `parse_dist100` を `Bytes.find_from`（SIMD `memchr` 直結）＋`Bytes.read_i64` による単一パス走査へ更新（`Iter.split_byte` は `std/Iter.tz` および `tests/iteration_protocol.rs` でゼロ確保値イテレータとして整備・検証）。
- テスト・検証: `tests/vec.rs`・`tests/bytes.rs`・`tests/byte_writer.rs`・`tests/iteration_protocol.rs`・`tests/std_argument_order.rs`・`tests/std_tags.rs`・`tsuzuri test --doc std`・`tests/benchmark_algorithm.mjs` すべて通過。`docs/language/05-control-and-expressions.md` 更新済み。
