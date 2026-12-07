# G71: `tests/gpu_spirv.rs` の `integer_kernels_match_the_reference_on_a_vulkan_device` が、G67 で増えた 32 bit のカーネル 3 件を数えずに失敗する

| 項目 | 内容 |
| --- | --- |
| ID | G71 |
| 優先度 | P2（Vulkan の device がある機械（MoltenVK の macOS など）で、T2 の `cargo nextest run --locked --workspace` がこの検査だけで赤になる。CI の runner には device がないので検査を飛ばし、CI では見つからない） |
| 規模 | S（期待値とコメントを、ケースの一覧から数え直した値にする） |
| 依存 | [G67](G67-gpu-kernel-wildcard-parameter-e1018.md) |
| 後続 | – |
| 状態 | done（2026-12-07） |
| 起票 | 2026-12-07（[PB32](../../_perfs/_completed/PB32-dedup-pass-share-after-pb28.md) の T2 で発見。`main` の `3deca33c`（G67、#237）以降、Vulkan の device がある機械で再現する。PB32 は GPU のカーネルと検査を変えていない） |
| 承認 | 不要（テストだけの修正。コンパイラとランタイムの動作は変えない） |
| 主な影響ファイル | `tests/gpu_spirv.rs`（`integer_kernels`） |

## 現状

- Apple M1 Max、macOS 27.2.1、MoltenVK（Vulkan 1.3、`int64=1`）で、次のように失敗する（`cargo nextest run --locked --test suite_codegen gpu_spirv::integer_kernels_match_the_reference_on_a_vulkan_device`）。

```text
thread 'gpu_spirv::integer_kernels_match_the_reference_on_a_vulkan_device' panicked at tests/gpu_spirv.rs:2134:5:
assertion `left == right` failed: default
  left: 12
 right: 9
```

- `integer_kernels` は、`cases()` のうち `relaxed` でなく浮動小数点を使わないケースを device で動かし、動かした数を「32 bit のカーネル 5 件と、shaderInt64 が要る 4 件」（shaderInt64 があれば 9、なければ 5）と比べる。
- G67 は `cases()` に、この条件を満たす 32 bit のケースを 3 件足した（`wildcard_init_strict`・`match_scalar_side_effect_strict`・`match_unit_side_effect_strict`。どれも `i32` と `i32u` だけを使う）が、この期待値を変えていない。動かす数は shaderInt64 があれば 12、なければ 8 になる。
- `devices()` は、使える Vulkan の device がなく `TSUZURI_REQUIRE_VULKAN` もないとき、検査を飛ばす。`.github/workflows/` はどれも `TSUZURI_REQUIRE_VULKAN` と `TSUZURI_VULKAN_TEST_ICDS` を設定しないので、G67 の CI はこの検査を動かしていない。

## 進め方

1. 期待値を `if int64.status == 0 { 12 } else { 8 }` にし、コメントを「32 bit のカーネル 8 件と、shaderInt64 が要る 4 件」にする。期待値は、ケースの一覧を手で数えた値にする（動かした数から作らない）。
2. 同じファイルのほかの数の検査（浮動小数点のカーネル、`relaxed` のケース、WebGPU の harness など）が、G67 の後のケースの一覧と合っているかを確かめる。

## 受け入れ条件

- [x] Vulkan の device がある機械で `cargo nextest run --locked --test suite_codegen gpu_spirv::` が通る。
- [x] 期待値がケースの一覧を手で数えた値で、コメントと一致する。

## 対象外

- CI の runner で Vulkan の検査を動かすこと（lavapipe などのソフトウェアの device を入れること）。

## 実装と検証（2026-12-07）

- `tests/gpu_spirv.rs` の `cases()` 全 30 件を手作業で再計数し、内訳が以下であることを確認した：
  - 非 `relaxed` 整数カーネル 12 件：32-bit 8 件（`mix`・`cast`・`locals_calls_shifts`・`unsigned32`・`mutable_parameters`、および G67 追加の `wildcard_init_strict`・`match_scalar_side_effect_strict`・`match_unit_side_effect_strict`）＋ `shaderInt64` 必須 4 件（`mix64`・`widen`・`narrow`・`unsigned64`）。
  - 非 `relaxed` 厳密 `f32` カーネル 13 件（`poly_strict`〜`denormal_probe_strict`）、`relaxed` カーネル 5 件（`poly_relaxed`・`horner_relaxed`・`ratio_relaxed`・`index_relaxed`・`threshold_relaxed`）。
  - 同ファイル内の他の件数検査（`spirv_modules_validate_for_vulkan` の `cases().len() * 2`、`relaxed_float_kernels`・`strict_float_kernels` の動的レーン計数）および `tests/gpu.mjs`・`tests/gpu_ops.mjs` に古い固定件数がないことを確認した。
- `integer_kernels` のコメントを `// eight 32-bit kernels, and four that need shaderInt64`、期待値を `if int64.status == 0 { 12 } else { 8 }` に更新した。
- 検証：
  - `cargo fmt --all -- --check`、`cargo clippy --workspace --test suite_codegen -- -D warnings`、`cargo nextest run --locked --test suite_codegen gpu_spirv::`（17/17 通過。なお Windows 上では `tests/gpu_vulkan_runtime.c` が POSIX `dlopen`/`pthread` 専用のため `harness_binary` は規定どおりスキップし、Windows 実機 Vulkan 1.4 デバイス `AMD Radeon(TM) 860M Graphics` 上の G67 カーネルおよび `shaderInt64`・厳密 `f32` 実行は `node tests/gpu_ops.mjs target/debug/tsuzuri.exe` の 11/11 通過で別途確認）。

