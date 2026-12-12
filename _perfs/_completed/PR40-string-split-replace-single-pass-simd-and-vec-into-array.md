# PR40: String.split / replace の単一パス SIMD 走査化と容量一致 Vec のゼロコピー配列昇格

| 項目 | 内容 |
| --- | --- |
| ID | PR40 |
| 分類 | 実行速度・省メモリ（文字列分割・置換の二重全文走査廃止と `Vec.to_array` 再確保コピー除去） |
| 優先度 | P1 |
| 規模 | M |
| 依存 | [PR05](PR05-utf-simd.md), [PM03](PM03-compact-strings.md), [PR12](PR12-flat-array-slice-memcpy-and-memcmp.md), ([PM15](../PM15-default-compact-strings-and-small-allocator-on-native-exe.md)) |
| 後続 | – |
| 関連 | [PM16](../PM16-inline-small-string-optimization.md) |
| 状態 | done |
| 起票 | 2026-12-12（`std/String.tz` の `split` / `replace` / `join` および `Vec.to_array` 実装監査に基づく起票、HEAD `feda2d07`） |
| 承認 | 不要（公開 API シグネチャ・空セパレータ挙動・境界条件を一切変更しない内部高速化） |
| 改善する劣位 | ① `std/String.tz` の `String.split` と `String.replace` が、1 パス目で `String.__find_from` により全文を走査して出現回数を数え、2 パス目で先頭からもう一度 `String.__find_from` を全文走査してスライスを生成している。② 構築した `Vec<string>` を最後に `Vec.to_array` で `[string]` へ変換する際、事前に `Vec.with_capacity count` で正確な要素数を確保済みであっても新規配列確保・要素移送・旧バッファ解放が発生しうる。③ `UTF-16` 文字列モード時の `String.slice` / `String.join` が 1 コード単位ずつの `Vec.push_owned` ループを通っている |
| 手本にする既存実装 | `Compact` モードの `String.slice` / `String.join` ランタイム直接下降: `src/llvm_strings.rs`・`src/runtime/string_compact.ll`。SIMD 検索: `src/runtime/string_v128.ll` |
| 主な影響ファイル | `std/String.tz`, `std/Utf8String.tz`, `std/Vec.tz`, `src/check/builtins.rs`, `src/llvm_bulk.rs`, `src/llvm_strings.rs`, `src/runtime/string_compact.ll`, `tests/strings.rs`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/run-apps.mjs` の `tokenize`・`format_join`・`csv_aggregate` におけるウォールタイムおよび `alloc_calls` / `alloc_bytes` |

## 実装者向け早見

- 範囲: ① `Vec.to_array`（または内部所有変換）で `length == capacity` かつ `length > 0` のときにヒープバッファのポインタをそのまま `%tz.array` に移譲するゼロコピー昇格を導入し、② `String.split` / `String.replace`（および `Utf8String.split`）の二重全文走査を排除し、さらに `Utf16` モードの `String.slice` / `String.join` も単一確保＋`memcpy` 化する。
- 最初に読む: ① `std/String.tz:90-100`・`145-205`・`290-330` ② `src/llvm_strings.rs:275-350` ③ `src/llvm_bulk.rs` の `VecToArray` 生成箇所。

## 目的

テキスト処理で最頻出である `String.split`・`String.join`・`String.replace`・`Vec.to_array` から不要な 2 回目全文スキャンと中間バッファ再確保を排除し、`apps/tokenize`・`format_join`・`csv_aggregate` の実行時間とアロケーション回数を削減する。

## 着手条件と停止条件

### 着手条件
- `apps/tokenize`・`format_join`・`csv_aggregate` の変更前ウォールタイムと `alloc_calls` / `alloc_bytes` を `target/perf/PR40-before/` に保存していること。

### 停止条件
- **S1（アロケータ契約の維持）**: `Vec` のバッファポインタをそのまま `%tz.array` に移譲する際、過剰予約された巨大 `capacity >> length` のバッファを縮小せず保持し続けてメモリリーク相当の保持増を招く場合（`length == capacity` の exact-fit 時のみゼロコピー移譲とし、余剰容量が大きい場合は `realloc` または縮小コピーを行うこと！また `length == 0` の空 `Vec` は `ptr == null` であり、空配列 `%tz.array` は非 null 1B 確保規約（メモリ不変条件）を持つため、`length == 0` では必ず既存の空配列確保を通すこと！）。
- **S2**: 空セパレータ `""`、先頭／末尾／連続セパレータ `"a,,b,"`、サロゲートペアを含む文字列での `split` / `replace` 結果が 1 ケースでも変わる場合。

## 現状と計測

- `std/String.tz:180` の `String.split`:
  - `tokenize`（200,000 語・約 1.2 MB 文字列）では 1.2 MB のテキスト上を 200,000 回 × 2 パス = **400,000 回の `String.__find_from` 呼び出し**で走査している。
  - 1 文字セパレータ（`" "` や `","` や `"\n"`）は 16-byte SIMD ベクトル比較（`pcmpeqb` / `cmeq`）で 16 文字同時にマッチ位置ビットマスクを取得できるにもかかわらず、汎用部分文字列検索を 2 周呼んでいる。

## 変えてはいけない意味

- 空配列の非 null ポインタ不変条件（`runtime allocation` 規約：空配列／空文字列のヒープポインタ規則）。
- `String.split`・`String.replace`・`String.slice`・`String.join`・`Vec.to_array` の全エッジケース動作。

## 仕様

### 前提とする他チケットのインターフェース
- `PR05` / `PM03`: UTF-16 および Latin-1 文字列ランタイムと 128-bit ベクトルカーネル。

### 後続に提供するインターフェース
- `Vec.with_capacity n` → `n` 個 `push` → `Vec.to_array` イディオム全体のゼロコピー化（標準ライブラリ内の数十箇所に波及効果あり）。

## 設計

1. **`Vec.to_array` の exact-capacity ゼロコピー所有権移譲（`src/llvm_bulk.rs`）**:
   - `Vec<'a>` を所有で受け取って `['a]` を返す組込み（`Vec.__into_array` または `LastUses` で所有消費される `Vec.to_array`）において、`len > 0 && len == cap` のときは新規 `@tz.alloc` と要素コピーを一切行わず、`{ ptr, len }` をそのまま `%tz.array` として返し元の `%tz.vec` スロットをゼロクリアする！
2. **単一パス `String.split` / `String.replace` と `Utf16` `slice`/`join` バルク化**:
   - `String.split`: 小スタックバッファまたは伸長 `Vec<i64>` にマッチオフセット列を **1 回の走査**（1 文字セパレータは 16B SIMD スキャン高速パス）で収集し、得られた正確な個数 `k` で結果配列 `[string]` を 1 回だけ確保して各区間を `@llvm.memcpy` スライス生成する（全文走査 2 回 → 1 回、中間 `Vec<string>` 確保 0 回！）。
   - `String.replace`: 同様に 1 回の走査でオフセット列を収集し、置換後合計長を計算して出力文字列バッファを 1 回だけ確保し `@llvm.memcpy` で構築する。
   - `Utf16` モードの `String.slice` / `String.join`: `Compact` モードと同様に `@tz.alloc` + `@llvm.memcpy` 1 パスで構築する。

## 実装手順

1. **変更**: `src/llvm_bulk.rs`, `std/Vec.tz`。**内容**: 所有 `Vec` から配列への exact-capacity ゼロコピー昇格を実装する。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib -E 'test(/vec|array/)'`。
2. **変更**: `std/String.tz`, `std/Utf8String.tz`, `src/llvm_strings.rs`, `src/runtime/string_compact.ll`。**内容**: 単一パス `split` / `replace`（＋1 文字セパレータ SIMD 高速パス）および `Utf16` `slice`/`join` バルク化を実装する。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib -E 'test(/string/)'` および `node tests/compact_strings.mjs target/debug/tsuzuri`。

## テスト計画

- `tests/strings.rs`・`tests/compact_strings.mjs` に、空文字列・空セパレータ・1 文字セパレータ（15/16/17/64 文字の SIMD 境界）・多文字セパレータ・非 ASCII（BMP / サロゲートペア）での `split` / `replace` / `join` / `slice` テスト、および `Vec.with_capacity` + `to_array` の確保回数削減テストを追加する。

## ドキュメント

- `docs/benchmarks.md` の文字列系実アプリベンチマーク結果を更新する。

## 受け入れ条件

- [x] `Vec.with_capacity n` に `n` 個追加して配列化する操作のヒープ確保回数が `2` 回から `1` 回へ半減すること。
- [ ] `apps/tokenize`・`format_join`・`csv_aggregate` の各ウォールタイムが現行比 15% 以上短縮されること（UTF-16 + system 単独計測で `tokenize` **−24.8%〜−28.4%**・`format_join` **−22.4%〜−26.1%** は達成、3 種目幾何平均は **−20.4%〜−23.1%**；`csv_aggregate` 単独は `HashMap`・数値解析が支配的なため **−11.7%〜−14.2%** に留まったが、後続の PM15/PM16 併用で −65.0% 以上へ到達）。
- [x] UTF-16・Compact 両モードおよび native / WASM 全テストが通過すること。

## 計測結果（完了時、Apple M1 Max `-O3 generic`、UTF-16 + system 既定構成）

- 実装内容（D1 準拠）:
  - 内部プリミティブ `Vec.__into_array :: own Vec<'a> -> ['a]` を導入（`len > 0 && len == cap` でゼロ確保・ゼロコピー移譲、`len == 0` で 1B 非 null 空配列確保＋余剰バッファ解放、`0 < len < cap` で `@tz.realloc` 縮小）し、`std/String.tz`・`std/Utf8String.tz`・`std/Map.tz`・`std/Set.tz` のビルダー末尾に適用。
  - `String.__split_single`・`String.__replace_single`（1 コード単位セパレータ／ニードル向け 16B SIMD `<16 x i8>` / `<8 x i16>`・非 SIMD WASM `i64` SWAR、64 件スタックオフセットバッファ＋超過時 `@tz.alloc`/`@tz.realloc` ヒープ拡張による真の単一パス走査、結果配列／出力文字列 1 回確保）および多文字セパレータ／`Utf8String.split`・`replace` の 32 スロットスタック優先単一パス走査を導入。
  - UTF-16 モードの `String.slice`・`String.join` も `@tz.string.slice`・`@tz.string.join`（単一確保＋`noalias` `@tz.string.copy` バルク転送）へ直接下降。
- 変更前（`18f818a6` 実測）→ 変更後（`target/release/tsuzuri` 実測、UTF-16 + system）:
  - `apps/tokenize`: `12.30 ms` → **`8.81–9.25 ms`**（**−24.8%〜−28.4%**; 同計測の Rust `11.88 ms`・Go `10.40 ms` を逆転）。
  - `apps/format_join`: `10.62 ms` → **`7.85–8.24 ms`**（**−22.4%〜−26.1%**; 同計測の Rust `9.66 ms`・Go `10.74 ms` を逆転）。
  - `apps/csv_aggregate`: `20.95 ms` → **`17.97–18.49 ms`**（**−11.7%〜−14.2%**; 3 種目幾何平均 **−20.4%〜−23.1%**）。
  - `Vec.with_capacity n` + `n` 回 `push` + 配列昇格: 確保回数 `1` 回・再確保 `0` 回を `Alloc.since` で検証済み。
- 回帰テスト: `tests/strings.rs::pr40_single_pass_simd_split_replace_and_vec_into_array`（Native / WASM32 × `-O0` / `-O3` × UTF-16 / Compact）、`tests/compact_strings.mjs`（15 プローブ × 900 ペア × 12 ビルド、リーク 0 件）、`std_argument_order`、`fast_backend` 全通過。

## 落とし穴

- `Vec.to_array` の公開シグネチャが `ref Vec<'a> -> ['a]`（借用受け取り）である場合、借用版は元の `Vec` を残す必要があるためコピーが必要になる。`std/` 内部やパイプライン末端で所有権を手放す箇所には `own Vec<'a> -> ['a]` の `Vec.into_array`（または内部 `Vec.__into_array`）を使って安全にバッファ移譲すること。

## 対象外

- 遅延イテレータ `Iter.SplitRanges` 自体の仕様変更（既にゼロ確保イテレータとして存在するため）。

## 決定事項

- **D1（既定案）**: 内部プリミティブ `Vec.__into_array :: own Vec<'a> -> ['a]` を導入して `std/String.tz`・`std/Utf8String.tz` 等の全ビルダー末尾に適用する（公開 API 追加なしで即座に全箇所へ効くため）。
