# PM30: 生成元から `String.join` / `Utf8String.join` へのストリーミング融合と出力バッファ直書込による一時文字列確保の全廃

| 項目 | 内容 |
| --- | --- |
| ID | PM30 |
| 分類 | 性能（メモリ確保・実行速度。文字列結合パイプラインの融合） |
| 優先度 | P1（`apps/format_join` で 16〜20 桁 `u64` 書式化の一時ヒープ文字列 99,996 回確保と 1.60 MB 中間配列を除去し、5.350 ms / 7.91 MiB 対 Blood 2.331 ms / 5.80 MiB の差を逆転する） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW29](PW29-wave29-blood-benchmark-performance-and-incremental-check.md) |
| 関連 | [PM16](_completed/PM16-inline-small-string-optimization.md)・[PR40](_completed/PR40-string-split-replace-single-pass-simd-and-vec-into-array.md)・[PR44](_completed/PR44-zero-copy-string-split-loop-swar-parse-and-concat-compare.md)・[PR70](_completed/PR70-typed-ir-simplifier-inlining-and-case-of-known-constructor.md)・[PR71](_completed/PR71-single-law-stream-fusion-and-state-machine-seq.md)・[GA73](../_features/_completed/GA73-fusion-ignores-exits-of-producer-and-consumer.md)・[GA77](../_features/_completed/GA77-fused-allocation-size-trap-kind.md) |
| 親 | [PW29](PW29-wave29-blood-benchmark-performance-and-incremental-check.md) |
| 状態 | todo |
| 起票 | 2026-12-25（Blood `v0.0.22` 横断ベンチマーク比較・HEAD `15d56e32` / `2026.12.22+stable.1` / Apple M1 Max / `generic` 計測と `src/` 監査から起票） |
| 承認 | 不要（言語の意味・公開 API・`%tz.string` 16B ABI を変えない内部最適化） |
| 主な影響ファイル | `std/String.tz`, `src/check/builtins.rs`, `src/llvm_strings.rs`, `src/llvm/emitter_expr.rs`, `src/llvm_frame.rs`, `tests/strings.rs`, `tests/std_name_ledger.rs` |

## 目的

`new [string](n, f) |> String.join sep` や `Array.map str xs |> String.join sep` のように、`String.join` が消費するだけの単回利用配列と要素ごとの一時ヒープ文字列（特に [PM16](_completed/PM16-inline-small-string-optimization.md) の 15 バイト Latin-1 インライン SSO を超える 16〜20 桁の 64-bit 整数書式化）を除去し、単一の伸長可能出力バッファへ直接ストリーミング書き出しする。

## 現状

`benchmarks/apps/Main.tz:35-45` の `apps/format_join`（`size = 100,000`、Apple M1 Max、`-O3 --cpu generic`、独立 3 試行中央値）で次の差が出ている。

| 実装 | 時間 (ms) | ピーク RSS (MiB) | `@tz.alloc` 回数 | 要求バイト合計 |
| --- | ---: | ---: | ---: | ---: |
| Tsuzuri | 5.350 | 7.91 | 99,998 | 5,579,515 B |
| Blood `0.0.22` | 2.331 | 5.80 | — | — |

内訳と根本原因:

1. `parts = new [string](size, \index -> str (hash (seed + index as i64u)))`（`Main.tz:39`）で 99,997 回の確保が発生する。
   - 配列本体 `parts`: 1 回、`1,600,000 B`（`100,000 * 16 B`、`src/llvm/emitter_expr.rs:3803`）。
   - `str (hash ...)`: 一様 64-bit `i64u` のうち `<= 15` 桁（`INLINE_LATIN1_MAX = 15`、`src/llvm_strings.rs:34`、`make_latin1` `src/llvm_strings.rs:208-231`）に収まるのは `10^15 / 2^64 ≈ 0.0054%`（10 万件中 4 件のみ）。残り **99,996 件は 16〜20 桁**であり、`integer_text`（`src/llvm/emitter_builtins.rs:1249-1272`）が `[40 x i8]` スタックバッファへ書いた後、`@tz.string.allocate_latin1`（`src/runtime/string_latin1_v128.ll:3-22`）でヒープ確保・コピー（計 `1,989,758 B`）され、`parts` 破棄時に 99,996 回の `@tz.free`（`src/llvm/emitter_expr.rs:4514-4526`）が走る。
2. `String.join (ref separator) (ref parts)`（`Main.tz:41`）は `CompactBody::Join`（`src/llvm_strings.rs:719-731`）経由で `@tz.string.join`（`src/runtime/string_compact.ll:874-986`）を呼ぶ（1 回、`1,989,757 B`）。`parts` を 2 パス走査し、99,996 個のヒープポインタを追ってコピーする。
   - `1 + 99,996 + 1 = 99,998` 回、`1,600,000 + 1,989,758 + 1,989,757 = 5,579,515 B` で実測と完全一致する。
3. Blood の 24B `String` は 23B インライン SSO を持つため 20 桁 `u64` でも要素確保 0 回になる。一方、同じ `parts` 中間配列の無駄は `apps/tokenize`（`3.20 MB`）と `apps/csv_aggregate`（`1.60 MB`）にも存在する。

### `%tz.string` 内への BCD / パック 10 進符号化を採用しない理由

`%tz.string`（`src/llvm_strings.rs:1-40`）は `bit 61 (INLINE)` が立っているとき `slot_ptr` がそのまま Latin-1 / UTF-16 生バイト列を指すというゼロデコード不変条件（[PM16](_completed/PM16-inline-small-string-optimization.md) D1 / S2）に 40 箇所以上の検索・比較・スライス・FFI・デバッガ経路が依存している。BCD サブタグを追加すると `string_data` / `string_data_from_ptr`（`src/llvm_strings.rs:449-476`）に全経路で分岐とアンパック用スタック展開が増えるため採用しない。

## 進め方

1. `std/String.tz:139-148` の `String.join` を `Builtin::StringJoin`（内部組み込み `String.__join`）へ通し、`src/llvm_strings.rs:1286` の `K1` std 名フック `CompactBody::Join` を置き換える（`tests/std_name_ledger.rs` の例外を増やさない）。
2. `String.__join (ref sep) (ref parts)`（および `parts |> String.join sep`）において、`parts` がエスケープせず単回利用の `NewArray(n, init)` 内包表記（[PR70](_completed/PR70-typed-ir-simplifier-inlining-and-case-of-known-constructor.md)・[PR71](_completed/PR71-single-law-stream-fusion-and-state-machine-seq.md) 後の `new [string]`・`Array.init`・`Array.map` / `mapi` / `mapr` を包含）である場合、配列と要素文字列を確保せずに `0 ..< n` を単一の伸長可能 Latin-1 出力バッファへストリーミング書き出しする。
   - `n < 0` の `AllocationSize` トラップと WASM 制限ヒープの `@tz.wasm.heap_fits`（除去された `n * 16 B` 配列および `@tz.string.latin1_fits(total)`）を保持する。
   - `n == 0` は空文字列を返す。初期容量は `max(64, min(n * 8, 1 << 20))` 等とし、出力が Latin-1 の間は `>= 40 B` の空き容量がある状態で `init(index)` が `str <int>`（`integer_to_string`、`src/llvm_frame.rs:71-95`）であればバッファ末尾へ直接 10 進桁を書き込む。
   - それ以外の `init(index)` は反復ごとの `emit_frame_inner` スコープ内で評価し（16〜20 桁整数や有界連結がスタック上に留まる）、非 Latin-1 UTF-16 要素が現れた時点でのみ `@tz.string.widen_in_place` で出力バッファを UTF-16 へ昇格させる。
   - 終了時に Latin-1 `<= 15 B` / UTF-16 `<= 7` 符号単位であればインライン SSO へ格納し、それ以外は必要サイズへ `@tz.realloc` 縮小する。
3. 同様の設計を `Utf8String.join` へも適用できる共通ヘルパを切る（本チケットの主対象は `String.join`）。
4. [GA73](../_features/_completed/GA73-fusion-ignores-exits-of-producer-and-consumer.md)・[GA77](../_features/_completed/GA77-fused-allocation-size-trap-kind.md) と `src/fusion_law.rs` を触る場合は、早期脱出・トラップ種別の整合を守る。

## 受け入れ条件

- [ ] `apps/format_join`（`size = 100,000`）で `@tz.alloc` 回数が `99,998 → 1〜2` 回へ激減し、ピーク RSS と実行時間が Blood（`2.331 ms / 5.80 MiB`）と同等以下になる。
- [ ] `apps/tokenize`・`apps/csv_aggregate` の `parts` 中間配列確保（3.20 MB / 1.60 MB）が除去される。
- [ ] Latin-1 / 非 ASCII UTF-16 混在、サロゲートペア、空配列 `n == 0`、`n < 0` トラップ、要素生成中の `return` / トラップ、出力 `<= 15 B` SSO 境界、`--wasm-max-memory` が `tests/strings.rs`（native・wasm32 の `-O0` / `-O3`）で既存実装と完全一致する。
- [ ] `tests/std_name_ledger.rs`・`tests/std_argument_order.rs` が通過し、`--allocator counting` で `live == 0` を確認する。
