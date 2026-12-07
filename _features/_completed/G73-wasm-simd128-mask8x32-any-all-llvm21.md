# G73: WebAssembly simd128 の `mask8x32` の `Simd.any`・`Simd.all` が LLVM 21・22 の `-O1` 以上で誤った値を返す（F19）

| 項目 | 内容 |
| --- | --- |
| ID | G73 |
| 優先度 | P1（WebAssembly の simd128 で 32 レーンのマスクの縮約が誤った値を返す。CI の LLVM 21 と macOS 既定の Apple clang 21 が該当する） |
| 規模 | S |
| 依存 | [F19](F19-simd-bitmask-reduction-and-bounds.md) |
| 後続 | – |
| 関連 | [F03](F03-wasm-simd128.md), [PR22](../../_perfs/_completed/PR22-integer-simd-sum-lanes-vector-reduce.md) |
| 状態 | done |
| 起票 | 2026-12-07（PR22 の検証で、`tests/simd.mjs` の simd128 の回が Apple clang 21 で `bitmask_8x32(0)` に失敗し、PR22 の前のコンパイラでも同じく失敗することから起票） |
| 承認 | 不要（誤った値を正す修正。正しい入力の値・トラップ・評価順序は変えない） |
| 改善する劣位 | LLVM 22 以前の WebAssembly バックエンドが `@llvm.vector.reduce.or.v32i1`／`and.v32i1` を 256-bit の bitcast の誤った結合で下降し、`i32.shl(16, bitmask_hi + 16) + bitmask_lo` の形を出すため、simd128 の `mask8x32` の `Simd.any`・`Simd.all` が入力によらず同じ値を返す。F19 は同じ結合を `Simd.to_bitmask` では回避したが、`any`／`all` では回避していない。`tests/simd.mjs`・`tests/wasm_simd.mjs` はどのワークフローでも実行されないため、CI はこれを検出していない |
| 主な影響ファイル | `src/llvm_simd.rs`, `tests/simd.rs`, `.github/workflows/ci.yml`（または `targets.yml`）, `docs/language.md`, `docs/architecture.md` |

## 目的

WebAssembly の simd128 で、32 レーンのマスク（`mask8x32`）の `Simd.any`・`Simd.all` を、LLVM の版によらず native・スカラーの WebAssembly と同じ値にする。あわせて、SIMD の Node のスイートを CI で実行し、同じ種類の退行を検出できるようにする。

## 現状

- 再現（`--target wasm32 --wasm-feature simd128 -O3`）:

  ```tsuzuri
  let data = Array.init 32 (\lane -> ((pattern >>> lane) &&& 1) as ubyte)
  let values: i8ux32 = Simd.load (ref data) 0
  let mask = Simd.gt values (Simd.splat 0ubyte)
  (if Simd.any mask then 2 else 0) + (if Simd.all mask then 1 else 0)
  ```

  `pattern` が `0`・`1`・`-1`・`0x80000000` のとき、期待値は `0 2 3 2`。Apple clang 21・LLVM 21.1.8・LLVM 22.1.8 の `-O1` 以上ではすべて `2 2 2 2` になる。`-O0` と LLVM 23.1.1 では正しい。
- `tests/simd.mjs` の 2 回目（simd128）は、既定の Apple clang 21 で `bitmask_8x32(0)` に失敗する。`TSUZURI_CLANG` に LLVM 23 を指定すると通る。
- `.github/workflows/` のどのワークフローも `tests/simd.mjs`・`tests/wasm_simd.mjs` を実行しない（`grep -rn "simd.mjs\|wasm_simd" .github/workflows/` で該当なし。実行されるのは `tests/utf_simd.mjs` と `benchmarks/run-simd.mjs` だけ）。

## 仕様（案）

- `src/llvm_simd.rs` に、`SimdAll`／`SimdAny` で `lanes == 32` かつ WebAssembly の simd128 のときの分岐を足す: マスクを `<32 x i8>` へ符号拡張し、16 レーンずつの 2 つに分けて `@llvm.wasm.anytrue.v16i8`／`@llvm.wasm.alltrue.v16i8` を呼び、`or`／`and` で合わせて `icmp ne 0` にする（約 20 行）。native とスカラーの WebAssembly、16 レーン以下のマスクの下降は変えない。宣言は重複させない。
- `tests/simd.mjs` と `tests/wasm_simd.mjs` を CI のジョブ（`ci.yml` の `suites` か `targets.yml`）で実行する。CI の LLVM 21 で上の再現が落ちることを、修正の前に確かめる。

## テスト計画

- `tests/simd.rs` の `mask_bits_and_reductions_lower_to_one_operation` の `mask8x32` と simd128 の期待値を、新しい下降に合わせる。
- 上の再現の 4 つの `pattern` を、native・WebAssembly（スカラー／simd128）の `-O0`／`-O3` で検証する（LLVM 21 で修正前は失敗すること）。
- `tests/simd.mjs`・`tests/wasm_simd.mjs` が CI で通ること。

## 受け入れ条件

- [x] simd128 の `mask8x32` の `Simd.any`・`Simd.all` が、LLVM 21・22・23 のすべてで native と同じ値を返す。
- [x] `tests/simd.mjs`・`tests/wasm_simd.mjs` が CI で実行され、通過する。
- [x] `docs/language.md`・`docs/architecture.md` の SIMD の記述が実装と一致する（章ファイル `docs/language/05-control-and-expressions.md`・`docs/architecture/01-overview-and-principles.md` を更新。統合ファイルはバッチトレイン統合時に `gen-docs.mjs` で再生成）。

## 対象外

- LLVM の WebAssembly バックエンド自体の修正（上流の不具合。ここでは Tsuzuri の下降で回避する）。

## 決定事項（実装時、委任で決定）

- `src/llvm_simd.rs` の `SimdAll | SimdAny` で `lanes == 32 && self.globals.wasm_simd128` の経路を追加し、`sext <32 x i1> %arg0 to <32 x i8>` で 32 レーンをバイト列へ拡張後、`shufflevector` で下位・上位の各 16 レーンへ分割して `@llvm.wasm.alltrue.v16i8` / `@llvm.wasm.anytrue.v16i8` を呼び、`and` / `or` と `icmp ne i32 ..., 0` で `i1` へ縮約する。宣言は `self.intrinsics` で重複排除した。native・スカラー WASM・16 レーン以下のマスクは未変更。
- `.github/workflows/ci.yml` の `suites` ジョブ（より短い `matrix.slice == 1`）に `tests/simd.mjs` と `tests/wasm_simd.mjs` を追加し、`suites.env` に `TSUZURI_OBJDUMP: /usr/lib/llvm-21/bin/llvm-objdump` を設定した（Ubuntu 24.04 の `llvm-21` パッケージに確実に一致させるため）。
- `tests/fixtures/simd/Main.tz` と `tests/features.mjs` に `Simd.to_bitmask` を伴わない独立した `any_all_8x32` 回帰試験（`0, 1, -1, 0x80000000` および半面境界パターン）を追加した。

## 検証・計測結果

- 修正前の再現（LLVM 22.1.8, `TSUZURI_TEST_CPU=generic TSUZURI_TEST_WASM_SIMD=1 node tests/features.mjs target/debug/tsuzuri.exe simd`）: `simd WASM O3: bitmask_8x32(0)` が `2n !== 0n` で失敗することを確認。
- 修正後:
  - `cargo fmt --all -- --check`: 通過
  - `cargo clippy --workspace --lib --bins -- -D warnings`: 通過
  - `cargo nextest run --locked --test suite_numeric simd`: 8/8 通過（`mask_bits_and_reductions_lower_to_one_operation` 含む）
  - `TSUZURI_TEST_CPU=generic TSUZURI_TEST_WASM_SIMD=1 node tests/features.mjs target/debug/tsuzuri.exe simd`: 1083 cases 通過（native/WASM `-O0`/`-O3`）
  - `TSUZURI_TEST_CPU=generic TSUZURI_TEST_WASM_SIMD=0 node tests/features.mjs target/debug/tsuzuri.exe simd`: 1083 cases 通過（native/WASM `-O0`/`-O3`）
  - `node tests/wasm_simd.mjs target/debug/tsuzuri.exe`: `-O0`/`-O3` × `enabled=false/true` 全通過
  - `tests/fixtures/simd` の `wasm32 -O3`（scalar / `simd128`）で `llvm-objdump -d` のベクトル命令有無と `WebAssembly.validate` を確認（`scalar: vector=false`, `simd128: vector=true`）
  - `node tests/platforms.mjs`: 通過

