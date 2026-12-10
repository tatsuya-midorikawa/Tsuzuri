# G85: `tests/windows.rs` の `cross_links_the_os_runtime_with_microsoft_sdk_when_requested` が、Homebrew の clang で `-Wunused-but-set-global` により失敗する

| 項目 | 内容 |
| --- | --- |
| ID | G85 |
| 優先度 | P3（`TSUZURI_WINDOWS_SDK` を設定したときだけ走る opt-in の検査で、ワークフローにこの変数の設定は見当たらない。手元で Windows の分岐をクロスコンパイルして確かめる手段が、この検査では使えない） |
| 規模 | S（警告の原因を確かめ、検査の組み立てか、変数の宣言を直す） |
| 依存 | – |
| 後続 | – |
| 関連 | [G79](_completed/G79-file-handle-resolve-then-use-race-on-concurrent-close.md)（実装中に発見） |
| 状態 | todo |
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

- [ ] `TSUZURI_WINDOWS_SDK` を設定した darwin-arm64 で、この検査が通過する。
- [ ] 原因（警告が出る条件）を、このチケットに記録している。

## 対象外

- この検査を CI で常に走らせること（Windows の SDK の配布の条件による）。
