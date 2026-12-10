# G84: `tests/net.mjs` の `runtime` のブロックが、Windows の CI で実行されない

| 項目 | 内容 |
| --- | --- |
| ID | G84 |
| 優先度 | P3（`src/runtime/net.c` の Windows の分岐のうち、PR11 のロックなしの解決と、G80 の使用中の数（pin）の検査が、Windows では 1 回も実行されていない。Windows の CI が示すのは、コンパイルと、送受信の機能の経路までである） |
| 規模 | S（`.github/workflows/vscode.yml` の Windows の step に `runtime` を足し、出た失敗を直す。sanitizer の build は Windows では外す） |
| 依存 | [G80](G80-net-socket-resolve-then-use-race-on-concurrent-close.md), [PR11](../../_perfs/_completed/PR11-net-sync-io-fast-path.md) |
| 後続 | [G83](../G83-net-poll-fallback-wait-not-woken-by-close.md)（Windows での確認） |
| 関連 | [G77](G77-net-pr11-harness-accept-clock-flaky-on-macos.md) |
| 状態 | done（2026-12-10。Windows 11 x64 の実機で、`runtime` のブロックが MSVC と MinGW の両方の toolchain で変更なしに通過することを確認し、`vscode.yml` の Windows の 2 つの step に `runtime` を追加した。末尾の「実装と検証（2026-12-10）」） |
| 起票 | 2026-12-10（バッチトレイン 12 の G80 の独立レビューで指摘。ワークフローの変更は G80 の範囲の外なので、分離して起票） |
| 承認 | 不要（検査の追加。ランタイムの動作は変えない） |
| 主な影響ファイル | `.github/workflows/vscode.yml`, `tests/net.mjs` |

## 現状

- `.github/workflows/vscode.yml` の `Net sockets and WebAssembly on Windows` は `address resolve portable tzroutine` を、`Net sockets with the LLVM MSVC toolchain` は `resolve portable tzroutine` を実行する。`runtime` のブロックは、POSIX の step だけが実行する。ほかのワークフローは `tests/net.mjs` を実行しない。
- `tests/net.mjs` の `posixOnlyBlocks` は `sockets` と `alloc` だけで、`runtime` は入っていない。ブロックを指定せずに Windows で実行すると、`runtime` も走る。`runtime` のハーネスには Windows の分岐（`WSAPoll`、`Sleep` など）がある。
- `runtime` が Windows で最後に通った記録は確かめていない。G80 では、計装の対象の文字列が行末（CRLF）に依存する点だけを直した（`net.c` の行末を LF にそろえてから計装する）。
- G80 のチケットの受け入れ条件「Windows で通過」は、この理由で未確認（`[ ]`）のまま閉じてある。
- あわせて、`alloc` のブロックの通過の文言「freed every result and the handle table」は、PR11 より前の表現である。PR11 の後の表（chunk）は移動も解放もせず、この検査が同時に開くソケットは数個なので、確保される表は無い。

## 進め方

1. Windows の実機か CI（`ci:vscode` のラベルを付けた PR）で、`node tests/net.mjs <tsuzuri> runtime` を MinGW と MSVC の両方の toolchain で実行し、結果を記録する。sanitizer の build は、Windows では `TSUZURI_NO_SANITIZERS` で外す。
2. 失敗が検査の側（ハーネスの Windows の分岐）にあれば直す。ランタイムの側（`net.c` の Windows の分岐）にあれば、その内容で別に判断する。
3. 通過したら、`vscode.yml` の Windows の 2 つの step に `runtime` を足す。step の説明のコメントを合わせる。
4. `alloc` のブロックの文言を、今の表の形に合わせる。

## 受け入れ条件

- [x] `vscode.yml` の Windows の step が `runtime` を実行し、通過する（MinGW・MSVC）。step への追加は完了。通過は、Windows 11 x64 の実機で、`vscode.yml` と同じブロックの並びを両方の toolchain で実行して確認した（下の「実装と検証」）。CI での通過（`windows-2022` と `windows-11-arm`）は、バッチトレインの `ci:full` の `vscode.yml` で確認する。
- [x] G80 のチケットの Windows の受け入れ条件に、この結果へのリンクを足している。

## 対象外

- `sockets`・`alloc` のブロックの Windows への移植（POSIX の記述子と sanitizer に依存する）。

## 実装と検証（2026-12-10）

### 手順 1: Windows の実機での実行

- 環境: Windows 11 Enterprise 10.0.26300（x64）。コンパイラーは、この変更の木の dev ビルド（`target/debug/tsuzuri.exe`）。
  - MSVC: `TSUZURI_CLANG="C:/Program Files/LLVM/bin/clang.exe"`（clang 22.1.8、`x86_64-pc-windows-msvc`、MSVC 14.44、Windows SDK 10.0.26100）。
  - MinGW: `TSUZURI_CLANG=<拡張機能 tmidorikawa.tsuzuri-0.1.9-win32-x64>/toolchain/bin/tsuzuri-clang.exe`（同梱の Zig の clang 21.1.0、`x86_64-unknown-windows-gnu`）。同梱の `tsuzuri.exe` は `main` より古いので、検査の対象には使っていない。
- `node tests/net.mjs target/debug/tsuzuri.exe runtime` は、どちらの toolchain でも、ハーネスにもランタイムにも変更を加えない状態で通過した（各 6 回の実行で 6 回とも通過。MSVC は 1 回あたり約 5 秒、MinGW は約 11 秒）。失敗が無かったので、手順 2 の修正は無い。
- Windows の `runtime` のブロックが実行するのは、PR11・G80 の計装ハーネスだけである（`tests/net_runtime.c` は POSIX の記述子に依存するので、`tests/net.mjs` が `process.platform` で外す）。sanitizer の build も、同じ条件で `tests/net.mjs` が外すので、Windows の step に `TSUZURI_NO_SANITIZERS` の指定は要らない（出力は `(plain)`）。
- 検査の検出力（Windows で検査が実際に動いていることの確認）: `src/runtime/net.c` の `tz_net_release_pin` を「最後の呼び出しが記述子を閉じない」形に変えた写しでは、両方の toolchain で `tz_g80_orders` の順序 1 が失敗した（`g80: order 1: status 17179879193, 0 closes`。状態は `InvalidInput`／`WSAEBADF` で正しく、記述子を閉じた回数が 0 回）。確認の後、変更は戻した。

### 手順 3: ワークフロー

- `.github/workflows/vscode.yml` の `Net sockets and WebAssembly on Windows`（MinGW。`address resolve portable runtime tzroutine`）と `Net sockets with the LLVM MSVC toolchain`（`resolve portable runtime tzroutine`）に `runtime` を足し、step の説明のコメントを合わせた（あわせて、コメントの「the WSAPoll netpoller of TZ08」を、PR21 の後の実装である IOCP に直した）。
- 実機で、`vscode.yml` と同じブロックの並びを実行した。MSVC（`resolve`・`portable`・`runtime`・`tzroutine`）と MinGW（`address`・`resolve`・`portable`・`runtime`・`tzroutine`。`TSUZURI_WASM64=0`）の全ブロックが通過した。
- `node tests/platforms.mjs` が通過した（ワークフローの host の行と、CI の網羅の検査）。

### 手順 4: `alloc` の文言

- `tests/net.mjs` の `alloc` のブロックの通過の文言から「and the handle table」を外し、検査の説明のコメントを、今の表の形（最初の 256 項目は静的領域。足した chunk は移動も解放もしない）に合わせた。`alloc` は POSIX だけのブロックなので、この変更の実行での確認は、CI の `vscode.yml` の POSIX の step（`Net sockets and WebAssembly`）による。

### 実行の範囲

- Windows 11 x64 の実機で実行したもの: 上の `runtime`（MSVC・MinGW）、`vscode.yml` と同じ並びの全ブロック（MSVC・MinGW）、`node tests/platforms.mjs`。
- CI を待つもの: `windows-2022`（x64）と `windows-11-arm` の `vscode.yml` の 2 つの step、POSIX の step の `alloc` の文言。

### 利用者向けの文書

- ランタイムの動作と公開 API は変えていないので、`docs/language.md`・`Tsuzuri-Reference` の更新は無い。
