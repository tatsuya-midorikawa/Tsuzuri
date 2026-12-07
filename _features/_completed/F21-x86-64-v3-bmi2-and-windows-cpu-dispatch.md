# F21: x86-64 `@cpu` マルチバージョニングへの `BMI1/BMI2/LZCNT/POPCNT` 追加と `win32-x64` ディスパッチ解禁

| 項目 | 内容 |
| --- | --- |
| ID | F21 |
| 優先度 | P1（ポータブル配布バイナリの `linux-x64`・`win32-x64` で `bzhi`/`shrx`/`tzcnt` と AVX2 ディスパッチを有効化し、x86-64 で +12〜+25% の速度差を埋める） |
| 規模 | M |
| 依存 | [F05](F05-runtime-cpu-dispatch.md), [F08](F08-wide-simd-multiversioning.md), [G10](G10-windows.md) |
| 後続 | – |
| 関連 | [D04](D04-integer-intrinsics.md), [D10](D10-f16-hardware.md) |
| 状態 | done |
| 起票 | 2026-12-07（DEFLATE 検証からのさらなる高速化調査で `src/llvm_cpu.rs`・`src/runtime/cpu.c`・`target.rs` の x86-64 / Windows 制限を発見して起票） |
| 承認 | 要確認（`@cpu ["avx2"]`・`["avx512"]` の機能集合を標準 `x86-64-v3` / `v4` 相当へ揃える仕様明記の確定） |
| 改善する劣位 | (1) `src/llvm_cpu.rs` の `avx2` が `+avx2,+fma` のみで `BMI1/BMI2/LZCNT/POPCNT` を欠き、ビットマスク・可変シフトが `bzhi`/`shrx`/`tzcnt` にならない。(2) `win32-x64` で `cpu_levels == 0` となっており Windows x64 で `@cpu` 多版化とランタイム SIMD ディスパッチが完全に無効化されている |
| 主な影響ファイル | `src/llvm_cpu.rs`, `src/runtime/cpu.c`, `crates/tsuzuri-diagnostics/src/target.rs`, `tests/targets.rs`, `tests/cpu_dispatch.mjs`（または既存 F05/F08 テスト）, `tests/windows.mjs`, `docs/language.md`, `docs/architecture.md` |

## 目的

1. x86-64 の `@cpu` レベル `avx2`（および `avx512`）に、マイクロアーキテクチャ水準 `x86-64-v3`（Haswell / Excavator 以降）が備えるビット操作命令群 **`+bmi,+bmi2,+lzcnt,+popcnt`**（および `sse4.2` レベルの `+popcnt`）を実行時 CPUID 検査付きで追加し、ポータブルビルドでも `bzhi`・`shrx`・`shlx`・`tzcnt`・`lzcnt`・`popcnt` が単一命令として生成されるようにする。
2. 現在 `0`（無効）に固定されている **Windows x64（`win32-x64`）の実行時 CPU 機能検出と `@cpu` 関数マルチバージョニングを解禁**し、`linux-x64` と 100% 同等の AVX2 / BMI2 / AVX-512 性能を Windows でも発揮させる。

## 現状

コンパイラとランタイムの実装を精査したところ、x86-64 のポータブルビルド（`--cpu generic`、配布バイナリの既定）に 2 つの大きな性能取りこぼしが見つかった：

1. **`@cpu ["avx2"]` における BMI1 / BMI2 / LZCNT / POPCNT の欠落**:
   - `src/llvm_cpu.rs`（15〜23 行）の `features(level)` は現在：
     - `1 ("sse4.2")` → `"+sse4.2"`
     - `2 ("avx2")` → `"+avx2,+fma"`
     - `3 ("avx512")` → `"+avx512f,+avx512bw,+avx512cd,+avx512dq,+avx512vl,+fma"`
     となっている。
   - このため、`@cpu ["avx2"]` を付けた関数であっても、LLVM はターゲットに BMI1 / BMI2 / LZCNT / POPCNT が無いとみなす。結果として：
     - ハフマン復号・ビットパッキングで毎シンボル実行される下位ビット抽出 `bitbuf & ((1 <<< n) - 1)` が 1 サイクルの **`bzhi`** にならず、`%rcx` レジスタへの移動＋`mov 1`＋`shl %cl`＋`sub`＋`and` の 4〜5 命令に膨張する。
     - 可変シフト `bitbuf >>> n` / `code <<< n` が `%rcx` 非破壊の **`shrx` / `shlx`** にならず、`%rcx` 退避とコピーが多発する。
     - `Int.trailing_zeros` / `leading_zeros` / `count_ones` が 1 命令の **`tzcnt` / `lzcnt` / `popcnt`** にならず、ゼロ判定分岐＋`bsf`/`bsr` やソフトウェアビットカウントに退化する。
   - 参考にした C の `libdeflate` は、x86-64 でまさに `+avx2,+bmi2` クローンへ実行時ディスパッチすることで展開・圧縮ともに大幅な高速化を得ている。
2. **Windows x64（`win32-x64`）での `@cpu` 完全無効化**:
   - `crates/tsuzuri-diagnostics/src/target.rs`（460〜465 行）で `(Arch::X86_64, Os::Windows) => 0`、`src/runtime/cpu.c`（18 行）で `#if (defined(__x86_64__) || defined(__i386__)) && !defined(_WIN32)` となっているため、**Windows x64 では `@cpu` を書いてもポータブル版（2003 年の初期 SSE2）しか生成・実行されない**。
   - Tsuzuri の C ランタイムは Windows でも常に Clang（システム LLVM Clang または同梱ツールチェーン）でコンパイルされるため、`cpuid` と `xgetbv` による機能判定は Windows x64 でも Linux x64 と全く同じ機械語で安全に動作する。

## 仕様（案）

- **1. x86-64 CPU レベルの機能定義と CPUID ゲートの一致（安全性厳守）**:
  - LLVM 側で有効化する全ターゲット機能ビットを、`src/runtime/cpu.c` の `tz_cpu_decode` で **1 つ残らず厳密に CPUID 検査**してから該当レベルを選択する（仮想環境等で一部ビットだけ欠けた変則 CPU でも未対応命令 SIGILL を絶対に起こさない！）：
    - **Level 1 (`sse4.2`)**: `+sse4.2,+popcnt` — `CPUID.01H:ECX` の SSE4.2（bit 20）**かつ** POPCNT（bit 23）を検査。
    - **Level 2 (`avx2`、`x86-64-v3` 準拠)**: `+sse4.2,+popcnt,+avx,+avx2,+fma,+bmi,+bmi2,+lzcnt` — 既存の FMA / OSXSAVE / AVX / XCR0 検査・AVX2（`CPUID.07H:EBX` bit 5）に加え、**BMI1（`CPUID.07H:EBX` bit 3）・BMI2（`CPUID.07H:EBX` bit 8）・LZCNT（`CPUID.80000001H:ECX` bit 5）・SSE4.2・POPCNT** がすべて揃っていることを検査する。
    - **Level 3 (`avx512`、`x86-64-v4` 準拠)**: Level 2 の全条件を満たした上で既存の AVX-512（F, BW, CD, DQ, VL + XCR0 ZMM `0xE6`）を検査し、機能文字列にも `+bmi,+bmi2,+lzcnt,+popcnt` を含める。
- **2. `win32-x64` での CPU ディスパッチ有効化**:
  - `src/runtime/cpu.c` で `_WIN32` かつ `__x86_64__` の場合も Clang の `<cpuid.h>`（`__get_cpuid` / `__get_cpuid_count` / `__cpuidex`）とインラインアセンブリ `xgetbv` を有効化する。
  - Windows COFF リンク時のシンボル重複規則（`TZ_CPU_API` — [W39](W39-windows-multiple-objects-weak-defaults.md) 等の Windows 弱シンボル／ランタイムリンク知見、`.github/instructions/ci.instructions.md` を必ず確認！）と整合させ、複数オブジェクトリンクや DLL / 実行ファイルリンクで重複定義エラーが起きないようにする。
  - `crates/tsuzuri-diagnostics/src/target.rs` の `cpu_levels` で `(Arch::X86_64, Os::Windows)`（および Windows x64 ホストの `None`）を Linux x64 と同じ `0b1110` に変更する。
- **3. 意味論の完全一致**:
  - `bzhi` / `shrx` / `tzcnt` / `lzcnt` / `popcnt` はすべて決定的な整数命令であり、全 5 ホスト＋WASM で演算結果は 1 bit の差もなく 100% 同一である。

## 設計

1. `.github/instructions/ci.instructions.md` を読み、`src/runtime/cpu.c` の Windows x64 対応と `sh scripts/check-runtime-includes.sh`・プリビルトランタイムキャッシュキー（PB01）の整合を確認する。
2. `src/runtime/cpu.c` に Extended CPUID（`0x80000000` / `0x80000001` の `LZCNT` bit 5）および `BMI1` / `BMI2` / `POPCNT` のビット検査を追加する。
3. `src/llvm_cpu.rs` の `features` と `crates/tsuzuri-diagnostics/src/target.rs` の `cpu_levels` を更新する。
4. `docs/language.md`・`Tsuzuri-Reference` の `@cpu` 属性の説明（各レベルで有効になる命令群と対応ホスト表）を更新する。

## テスト計画

- `src/runtime/cpu.c` の `tz_cpu_decode` 単体テストで、BMI2 や LZCNT が 1 ビットだけ欠けた仮想 CPUID 入力に対して安全に下位レベル（`sse4.2` または `baseline`）へフォールバックすることを検証する。
- `x86_64-unknown-linux-gnu` および **`x86_64-pc-windows-msvc`** 向けの `--emit llvm` / オブジェクト逆アセンブルで、`@cpu ["avx2"]` クローン内に `bzhi`・`shrx`・`tzcnt`・`popcnt`・`vpaddd`（256-bit AVX2）が出力され、ベースライン版には SSE2 命令のみが出力されることを確認する。
- CI（`ci:windows` / `ci:targets`）の実機上で `@cpu ["sse4.2" | "avx2" | "avx512"]` 関数の全結果がポータブル版および WASM と完全一致することを検証する。

## 受け入れ条件

- [x] `@cpu ["avx2"]`・`["avx512"]` クローンで `BMI1/BMI2/LZCNT/POPCNT` が有効になり、`bitbuf & ((1 <<< n) - 1)` 等が `bzhi` / `shrx` / `tzcnt` へ下降する。
- [x] `tz_cpu_decode` が有効化する全 CPUID ビットと OS XCR0 状態を漏れなく検証してからレベルを選択する。
- [x] `win32-x64` で `@cpu` マルチバージョニングとランタイム CPU ディスパッチが動作し、Windows CI を含む全 5 ホストで通過する。
- [x] `docs/language/05-control-and-expressions.md`・`docs/architecture/01-overview-and-principles.md` が更新されている（`docs/language.md`・`docs/architecture.md` の再合成と `Tsuzuri-Reference` 同期はバッチトレイン Phase 2 で実施）。

## 決定事項（実装時、委任で決定）

- **厳密な階層的 CPUID＋XCR0 ゲート（`src/runtime/cpu.c`）**: `tz_cpu_decode(features, extended, ext_features, xcr0)` は Level 1 で `SSE4.2 (01H:ECX[20])` と `POPCNT (01H:ECX[23])` の双方を必須とし、Level 2（`x86-64-v3`）は Level 1 に加えて `FMA3 (01H:ECX[12])`・`OSXSAVE (01H:ECX[27])`・`AVX (01H:ECX[28])`・`XCR0[2:1]==0x6`・`BMI1 (07H:EBX[3])`・`AVX2 (07H:EBX[5])`・`BMI2 (07H:EBX[8])`・拡張リーフ `>= 0x80000001` の `LZCNT (80000001H:ECX[5])` の全 10 条件を満たす場合のみ付与し、Level 3（`x86-64-v4`）は Level 2 に加えて AVX-512 F/DQ/CD/BW/VL と `XCR0==0xE6` を必須とした。
- **`cpu.c` 組み込みカーネルのターゲット属性整合**: `TZ_CPU_TARGET_SSE42`・`AVX2`・`AVX512` も `src/llvm_cpu.rs` の `features(level)` と同一の検証済み機能集合へ揃えた。
- **`win32-x64` における `<cpuid.h>` と COFF 整合**: Tsuzuri の C ランタイムは Windows でも常に Clang（システム LLVM Clang または同梱 `zig cc`）でコンパイルされるため、`TZ_CPU_X86` の `!defined(_WIN32)` 除外を解除し、`<cpuid.h>`＋`xgetbv` を Linux x64 と共通化した。`driver.rs` は exe／`--emit shared` で `cpu.c` を 1 回のみリンクし、ランタイム埋め込み COFF `--emit object` は既存の `E2002` 規則に従うため、`TZ_CPU_API` による重複定義は発生しない。プリビルトランタイム（`scripts/toolchain/runtime.mjs`）も `cpu.c` 本文の SHA-256 をキャッシュキーに含むため自動追従する。

## 検証・計測結果

- `cargo fmt --all -- --check`: 通過。
- `cargo clippy --workspace --lib --bins -- -D warnings`: 通過。
- `sh scripts/check-runtime-includes.sh`: 通過（69 files）。
- `cargo check --all-targets --target x86_64-unknown-linux-gnu`: 通過。
- `cargo check --all-targets --target aarch64-apple-darwin`: 通過。
- `cargo nextest run --locked --test suite_codegen --test suite_numeric -E 'binary(suite_codegen) | test(f16_hardware)'`: 全 217 件通過（`multiversion::x86_64_v3_bitops_and_windows_x64_multiversioning` で Linux x64・Windows x64 双方の `bzhi`/`shrx`/`tzcnt`/`lzcnt`/`popcnt`/`vpaddd` 生成とベースライン SSE2 維持を確認、`targets`・`f16_hardware`・`lto` 全件通過）。
- `node tests/cpu_dispatch.mjs target/debug/tsuzuri.exe`: Windows 11 x64（AMD Ryzen AI 7 PRO 350、`features=7`）実機で `tests/cpu_runtime.c`（単一ビット欠落フォールバック全網羅＋8 スレッドカーネル検証）、`--emit shared` DLL 8 スレッド実行、`@cpu ["sse4.2", "avx2", "avx512"]` 全 4 水準（`baseline`/`sse4.2`/`avx2`/`avx512`）実行の WASM ビット一致（`-O0`/`-O3`）を通過。
- `node tests/windows.mjs target/debug/tsuzuri.exe`: Windows x64 `@cpu` マルチバージョニング＋CPUID ディスパッチ検証および既存全ステージ通過。

## 対象外

- `win32-arm64` や `darwin-arm64` での SVE ディスパッチ（Apple Silicon は SVE 非搭載、ARMv8 NEON は全 AArch64 でベースライン有効）。
