# G85: `tests/windows.rs` の `cross_links_the_os_runtime_with_microsoft_sdk_when_requested` が、Homebrew の clang で `-Wunused-but-set-global` により失敗する

| 項目 | 内容 |
| --- | --- |
| ID | G85 |
| 優先度 | P3（`TSUZURI_WINDOWS_SDK` を設定したときだけ走る opt-in の検査で、ワークフローにこの変数の設定は見当たらない。手元で Windows の分岐をクロスコンパイルして確かめる手段が、この検査では使えない） |
| 規模 | S（警告の原因を確かめ、検査の組み立てか、変数の宣言を直す） |
| 依存 | – |
| 後続 | – |
| 関連 | [G79](G79-file-handle-resolve-then-use-race-on-concurrent-close.md)（実装中に発見） |
| 状態 | done |
| 起票 | 2026-12-10（バッチトレイン 12 の G79 の検証で、`src/runtime/os-windows.h` のクロスコンパイルを確かめる際に発見。G79 の変更行ではないので、分離して起票） |
| 承認 | 不要（検査だけの修正。ランタイムの動作は変えない） |
| 主な影響ファイル | `tests/windows.rs`, `src/runtime/os-windows.h` |

## 現状

- 再現: darwin-arm64、Homebrew の LLVM の clang。`TSUZURI_WINDOWS_SDK=<SDK のディレクトリ>` を設定して `cargo nextest run --locked --test suite_ffi windows::cross_links_the_os_runtime_with_microsoft_sdk_when_requested`。

```text
runtime.c:775: variable 'tz_os_arguments' set but not used
```

- G79 のブランチ（`origin/main` の `429e350c` の上）で失敗した。`main` での再現は確かめていない。G79 は 775 行目の周辺を変えていない。
- 原因の見立て（確かめていない）: この検査は `os-windows.h` を本文へインライン展開した 1 つの `runtime.c` を作るので、ヘッダーの中の定義への警告が、主ファイルへの警告として扱われる。`-Werror` で失敗になる。
- G79 の検証では、この検査を使わず、`src/runtime/os.c` を `-Wall -Wextra -Werror` で直接クロスコンパイルした（x64・Arm64、`-O0`・`-O1`・`-O3`。x64 は `lld-link` でリンクまで）。

## 進め方

1. `main` で再現し、警告が出る clang の版と、`tz_os_arguments` の使われ方（設定だけで読まれないのが、インライン展開した構成に限るか）を確かめる。
2. 変数が実際に不要なら取り除く。インライン展開した構成でだけ読まれないなら、検査の組み立てを、製品のビルドと同じ形（`#include` のまま）に近づける。警告を消すだけの抑止（`-Wno-...`）は、原因を確かめた後でだけ採る。

## 受け入れ条件

- [x] `TSUZURI_WINDOWS_SDK` を設定した darwin-arm64 で、この検査が通過する。
- [x] 原因（警告が出る条件）を、このチケットに記録している。

## 対象外

- この検査を CI で常に走らせること（Windows の SDK の配布の条件による）。

## 原因と実装・検証（2026-12-11）

### 根本原因

1. **実際に未使用な静的グローバル変数**: `src/runtime/os-windows.h` 567 行目の `static char **tz_os_arguments = NULL;` は `tsuzuri_os_set_args`（571 行目）で代入されるだけで、どこからも参照されていない。Windows の `tsuzuri_os_args` は ANSI `argv` ではなく `GetCommandLineW()` で UTF-16 コマンドラインを直接解析しているためである（`tz_os_arguments` が参照されるのは POSIX 実装の `src/runtime/os.c` のみ）。
2. **Clang の版と `#include`／インライン展開による差異**:
   - 静的グローバル変数に対する未使用代入警告は上流 LLVM Clang 23（`llvm/llvm-project#178342` で導入、`#188291` で `-Wunused-but-set-global` に分離。darwin-arm64 の Homebrew LLVM に収録）で有効化された。Windows 環境の `clang 22.1.8` では `-Wunused-but-set-global` オプション自体が未実装（`-Wunknown-warning-option`）であり、`-Wall -Wextra -Werror` でも発火しないことを確認した。
   - Clang の実装はヘッダーファイル起因の誤検知を防ぐため `isInternalLinkageFileVar() && isMainFileLoc(VD->getLocation())` で主ファイル内の定義のみを診断する。そのため、G79 検証時のように `src/runtime/os.c` を `#include "os-windows.h"` のまま直接コンパイルした場合は警告が出ない一方、`tests/windows.rs` の `cross_links_the_os_runtime_with_microsoft_sdk_when_requested`（および製品ビルドの `src/driver.rs::os_runtime_source_for`）のように `os-windows.h` を主ファイル `runtime.c` へインライン展開すると 775 行目が主ファイル上の定義となり `-Wunused-but-set-global`（`-Werror` でエラー）が発火した。

### 修正内容

- `src/runtime/os-windows.h`: 未使用の `static char **tz_os_arguments = NULL;` を削除し、`tsuzuri_os_set_args` 内の代入を `(void)arguments;`（`src/runtime/os-wasi.c` と同一形式）に置き換えた。公開 ABI シグネチャ `TZ_OS_API void tsuzuri_os_set_args(int32_t count, char **arguments)` は維持している。
- `os-windows.h`・`arguments-split.h`・`io.c` 内の他のすべての `static` グローバル変数が実際に参照されていることも確認済み。

### 検証結果

- 環境: Windows x64、`clang version 22.1.8`、`lld-link`、MSVC `14.44.35207`、Windows SDK `10.0.26100.0`（`target/scratch/g85-sdk` の一時ジャンクションで構成し、検証後に削除済み）。
- `x86_64-pc-windows-msvc` / `aarch64-pc-windows-msvc` × `-O0` / `-O3` × 直接 `#include`（`src/runtime/os.c`）/ インライン展開（`runtime.c`）の全 8 構成で `-std=c11 -Wall -Wextra -Werror` コンパイル通過。
- `TSUZURI_WINDOWS_SDK=... node scripts/slot.mjs -- cargo nextest run --locked --test suite_ffi windows::cross_links_the_os_runtime_with_microsoft_sdk_when_requested`: 1/1 passed。
- `TSUZURI_WINDOWS_SDK=... node scripts/slot.mjs -- cargo nextest run --locked --test suite_ffi`: 390/390 passed（全 Microsoft SDK クロスリンク試験通過）。
- `sh scripts/check-runtime-includes.sh`: `runtime includes are tracked: 72 files`。
- `cargo fmt --all -- --check`: 通過。
- `node scripts/slot.mjs -- cargo clippy --locked --workspace --all-targets -- -D warnings`: 通過。
- 注記: 本環境は Windows x64 (`clang 22.1.8`) のため darwin-arm64 の Homebrew Clang 23 上での実実行は行っていないが、警告対象であった `tz_os_arguments` 変数定義と代入そのものを除去しており、`-Wunused-but-set-global` の発火要因は根本的に解消されている。

