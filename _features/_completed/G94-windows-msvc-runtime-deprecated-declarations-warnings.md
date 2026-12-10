# G94: Windows の MSVC の SDK で、`tsuzuri build` がランタイムの `getenv`・`strcat` に非推奨の警告を出す

| 項目 | 内容 |
| --- | --- |
| ID | G94 |
| 優先度 | P3（ビルドは成功し、実行結果も変わらない。利用者のビルドの出力に、利用者のコードと無関係な警告が毎回出る） |
| 規模 | S（警告の箇所の特定と、呼び出しの置き換えか、ランタイムのコンパイルに限った定義の追加） |
| 依存 | – |
| 後続 | – |
| 関連 | [G87](../G87-net-pr26-keepalive-flaky-on-linux-x64-ci.md)（作業中に発見） |
| 状態 | done（2026-12-11。`driver.rs` が Windows のランタイムの単位の先頭に `_CRT_SECURE_NO_WARNINGS` の定義を置き、`gpu.c` も自身の先頭で定義する。末尾の「実装と検証（2026-12-11）」） |
| 起票 | 2026-12-10（バッチトレイン 13 の G87 の手元の検証で発見。G87 と無関係なので、分離して起票） |
| 承認 | 不要（ランタイムの動作は変えない） |
| 主な影響ファイル | `src/runtime/`（`getenv`・`strcat` の呼び出し箇所）, `src/` のランタイムのコンパイルの引数, `tests/windows.rs` |

## 現状

- 再現（報告による。起票の時点で、警告の全文と箇所は記録していない）: win32-x64、MSVC 14.44 と Windows SDK 10.0.26100、clang 22.1.8。tzroutine を使うプログラムを `target/debug/tsuzuri.exe build <project>` でビルドすると、インライン展開された `runtime.c` の `getenv` と `strcat` の呼び出しに、`-Wdeprecated-declarations` の警告が 6 件出る。ビルドは成功する。
- MSVC の CRT は、`_CRT_SECURE_NO_WARNINGS` が無いと、これらの関数を非推奨として宣言する。MinGW の toolchain で出るかは確かめていない。

## 進め方

1. 警告の全文と、`src/runtime/` の該当の呼び出し箇所を記録する。MSVC と MinGW、`-O0` と `-O3` で出るかを確かめる。
2. 直し方を決める。候補: ランタイムのコンパイルに `_CRT_SECURE_NO_WARNINGS` を定義する（呼び出しが安全であることを、箇所ごとに確かめた後でだけ採る）。長さを検査する形に呼び出しを置き換える。
3. ランタイムのビルドが、Windows の MSVC で警告なしになることを、`tests/windows.rs` か `tests/windows.mjs` の既存の検査に足して固定する。

## 受け入れ条件

- [x] 警告の箇所と条件を、このチケットに記録している（「実装と検証」の手順 1）。
- [x] Windows の MSVC で、ランタイムを含むビルドが警告を出さない（検査で固定。`tests/windows.rs` の `windows_runtime_builds_without_crt_deprecation_warnings`）。
- [x] ほかのホストのビルドと実行結果が変わらない（構成による。`driver.rs` の追加は `platform.windows()` の単位だけで、`gpu.c` の追加は `_WIN32` の条件の中なので、ほかのホストの単位はプリプロセス後の内容が同じ。linux・macOS での実行は CI で確かめる）。

## 対象外

- 利用者の `extern` の C コードへの警告。

## 実装と検証（2026-12-11）

### 手順 1: 警告の箇所と条件

win32-x64、MSVC 14.44.35207、Windows SDK 10.0.26100、clang 22.1.8 で、`target/debug/tsuzuri.exe build <project> --no-cache` の出力を数えた。`-O0` と `-O3` で同じだった。MinGW は、この機体に toolchain が無く、確かめていない。

| プログラム | 単位の構成（先頭から） | 警告 |
| --- | --- | --- |
| `Net` と tzroutine（起票の再現。`tests/fixtures/net_tzroutine` も同じ） | `net.c`・`cpu.c`・`io.c`・`tzroutine.c` | 6 件: `cpu.c:200` の `getenv("TSUZURI_CPU_FORCE")`、`tzroutine.c:1421`・`1422`・`1430`・`1431` の `strcat`、`tzroutine.c:1747` の `getenv`（`tzr_env`） |
| tzroutine を使わない `Net` | `net.c`・`cpu.c` | 1 件: `cpu.c:200` |
| `Gpu.WebGpu` を使うプログラム | `gpu.c` | 2 件: `gpu.c:163`（`TSUZURI_GPU_DEBUG`）・`gpu.c:706`（`TSUZURI_WEBGPU_LIBRARY`） |
| 同じプログラムの `tsuzuri test`（部分ごとに別々にコンパイル） | `gpu.c` だけ | 2 件: 同上 |
| `Env.var` を使うプログラム | `os.c`・`cpu.c`・`io.c` | 1 件: `cpu.c:200` |
| tzroutine と `Channel` だけ | `tzroutine.c` が先頭 | 0 件（`tzroutine-windows.h` の定義より前に CRT のヘッダーを読む部分が無い） |

箇所は、一時ディレクトリの `runtime.c` の行番号を、`driver.rs` が連結する部分の行数から逆算して元のファイルに対応させた。警告の文は、`getenv` が「'getenv' is deprecated: This function or variable may be unsafe. Consider using _dupenv_s instead. To disable deprecation, use _CRT_SECURE_NO_WARNINGS.」、`strcat` が同じ形で `strcat_s` を勧めるもの（`-Wdeprecated-declarations`）。`os.c:358` の `getenv` は `#if defined(_WIN32)` の `#else`（POSIX）の側にあり、Windows ではコンパイルされない。`tzroutine.c:5962` の `getenv("TSUZURI_NETPOLL")` も POSIX の netpoller の側にある。

原因: `vcruntime.h` は、最初に読まれた時点の `_CRT_SECURE_NO_WARNINGS` で `_CRT_INSECURE_DEPRECATE` を決める。`cpu.c` と `tzroutine-windows.h` はこれを定義するが、`driver.rs` が連結する単位では、その前に、定義せずに CRT のヘッダーを読む部分（`os.c` の `<stdlib.h>`、`net.c` の `<winsock2.h>`、`trap.c`・`gpu.c` の `<windows.h>`、`io.c` の `<errno.h>`、`arguments.c` の `<stdint.h>`）が来る。`gpu.c` は自身も定義していなかった。

### 手順 2: 直し方

呼び出しが安全であることを確かめてから、定義を足した。

- `getenv`: どの箇所も、返った文字列を読むだけで、変更しない。
- `strcat`（`tzr_report_deadlock`）: バッファは `char reasons[512]` で、長さが 400 未満のときだけ `", "` と待機理由を足す。待機理由は、どれもランタイムの中の文字列リテラルで（`tzr_park`・`tzr_addr_wait`・`tzr_dchan_wait` の呼び出し元）、最長は `"end of scope (waiting for tzroutines)"` の 37 B。最大でも 399 + 2 + 37 + 1 = 439 B で、溢れない。

変更:

- `src/driver.rs`: 定数 `WINDOWS_CRT_FEATURES`（`_CRT_SECURE_NO_WARNINGS` が未定義のときだけ定義する）を、Windows の単位の先頭に置く。`cpu.c` と `io.c` だけの単位（バンドルのプリビルトランタイムの形。`scripts/toolchain/runtime.mjs`）には置かない。この単位は自身で定義する `cpu.c` から始まり（`io.c` には非推奨の呼び出しが無い）、本文がプリビルトの照合に使われるため。
- `src/runtime/gpu.c`: 先頭で同じ定義をする（`gpu-vulkan.c` と同じ形）。`tsuzuri test` は部分ごとに別々にコンパイルするので、単位の先頭の定義が届かない。
- ランタイムの C を直接コンパイルする検査（`tests/os.mjs`・`tests/trap_return.mjs` など）が渡すコマンドラインの `-D_CRT_SECURE_NO_WARNINGS` と衝突しないよう、どちらも `!defined` の条件の中で定義する。`cpu.c` の条件の無い定義は、同じ空の置き換えなので再定義の警告にならない。

### 手順 3: 検査と結果

- `tests/windows.rs` の `windows_runtime_builds_without_crt_deprecation_warnings`（`#[cfg(windows)]`）: 上の表の 1〜3 行目のプログラムを `build --no-cache -O0` し、4 行目を `test`（空のキャッシュ）して、出力に `warning` が無いことを確かめる。修正前のコンパイラ（`main` の dev ビルド）で同じ 3 つのプログラムを実行すると、警告は 6 件・1 件・2 件、`test` で 2 件で、検査は失敗する。修正後はすべて 0 件。
- `cargo nextest run --locked --test suite_ffi`: 390 件すべて通過。
- `node tests/net.mjs target/debug/tsuzuri.exe tzroutine`（IOCP、1 と 4 の P、`-O0` と `-O3`）: 通過。
- `node tests/windows.mjs target/debug/tsuzuri.exe`（LLVM MSVC。`-O0`・`-O3`、tzroutine と `Parallel`、W26・W30・W33 ほか）: 通過。
- `sh scripts/check-runtime-includes.sh`: 通過（72 files）。
