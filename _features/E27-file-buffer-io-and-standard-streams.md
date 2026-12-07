# E27: `File` のバッファ再利用読み書き（`File.read_into`・`File.write_slice`）と 5 ホスト共通の標準ストリームハンドル（`File.stdin`・`stdout`・`stderr`）

| 項目 | 内容 |
| --- | --- |
| ID | E27 |
| 優先度 | P1（ファイル・標準入出力のチャンク処理から毎回のヒープ確保＋`memcpy` をなくし、`"/dev/stdin"` のような POSIX 依存ハックなしに全 5 ホスト＋WASI で高速バイナリ標準入出力を実現する） |
| 規模 | M |
| 依存 | [E08](_completed/E08-os-api.md), [C08](_completed/C08-mutable-slices.md), ([TZ08](_completed/TZ08-blocking-calls-netpoller.md)) |
| 後続 | ([E24](E24-buffered-io-reader-and-writer.md)) |
| 関連 | [E22](E22-net-buffer-io-and-nodelay.md), [E17](_completed/E17-io-function-names.md), [PR32](../_perfs/PR32-io-readln-buffered-unlocked-scan.md) |
| 状態 | todo |
| 起票 | 2026-12-07（`langs-bench-dijkstra` の 55 MiB 標準入力 CSV 読み込み検証における `File.read` の二重確保と `"/dev/stdin"` の非移植性分析から起票） |
| 承認 | 要確認（公開 API 名 `File.read_into`・`File.write_slice`・`File.stdin` / `stdout` / `stderr` の型とクローズ保護仕様、および `capabilities` 分類の確定） |
| 改善する劣位 | ① [E22](E22-net-buffer-io-and-nodelay.md) が `Net` のみを対象としており `File.read` は毎回新規ヒープ確保＋`memcpy`、`File.write` は所有 `[ubyte]` 消費のまま残っている点、② 標準入出力をバイト列ハンドルとして扱うクロスプラットフォーム手段がなく Windows・WASI で高速な標準入出力ストリーム処理が書けない点 |
| 主な影響ファイル | `std/File.tz`, `src/runtime/os.c`, `src/runtime/os-windows.h`, `src/runtime/os-wasi.c`, `src/check/builtins.rs`, `src/llvm/emitter_builtins.rs`, `src/ownership/call_facts.rs`, `src/capabilities.rs`, `tests/os.mjs`, `tests/std_argument_order.rs`, `tests/std_examples.rs`, `docs/language.md`, `docs/architecture.md` |

## 目的

[E22](E22-net-buffer-io-and-nodelay.md)（`Net.read_into`・`Net.write_slice`）の `File` 版および標準入出力ストリーム対応として、`std/File.tz` に以下の 3 機能を追加する：

1. 呼び出し元が用意した排他スライス `ref mut [ubyte..]` へ OS の `read` / `ReadFile` で直接読み込む **`File.read_into`**（ヒープ確保 **0 回**・中間 `memcpy` **0 回**）。
2. 共有スライス `ref [ubyte]` を消費・複製せずに書き出す **`File.write_slice`**。
3. 全 5 ホスト（macOS・Linux・Windows x64/Arm64）および `--wasm-host wasi` で統一的に標準入力・標準出力・標準エラー出力をバイトストリームとして扱える **`File.stdin`・`File.stdout`・`File.stderr`**。

これにより、[E24](E24-buffered-io-reader-and-writer.md) の `BufReader` / `BufWriter` をファイルおよび標準入出力の双方で完全にゼロ確保で動作させる基盤を完成させる。

## 現状

`langs-bench-dijkstra`（標準入力から 55 MiB・103.5 万行の CSV を読むベンチマーク）およびランタイムコードの調査で、以下の 2 つの構造的問題が判明した：

1. **標準入出力をバイトストリームとして読む移植可能な手段が存在しない**:
   - `std::IO` には UTF-16 `string` を 1 行ずつ返す `IO.readln` と `Display` を毎回 `fflush` 出力する `IO.write` / `writeln` しかなく、生のバイトチャンクを読み書きする API がない。
   - 検証では `File.open "/dev/stdin" File.Read` を使うことで `1,821.5 ms` → `124.5 ms`（14.6 倍高速化）を達成できたが、**`"/dev/stdin"` は POSIX 固有パスであり、`win32-x64`・`win32-arm64` および `--wasm-host wasi` では `NotFound` 等で失敗する**。
2. **`File.read` の二重確保・コピーと `File.write` の所有配列消費**:
   - `src/runtime/os.c`（`tz_os_handle_read` → `tz_os_deliver`）は、`File.read handle 262144` のたびに `malloc(262144)` で一時バッファを確保して `read()` し、さらに `tsuzuri_alloc(count)` で Tsuzuri ヒープ配列を確保して `memcpy` してから `free` している。55 MiB の読み込みだけで 220 回の確保・解放と 55 MiB 分の余分なメモリコピー（約 9〜11 ms、Safe Rust の `stdin.read(&mut buf)` との `N=0` 速度差の主因）が発生している。
   - また `File.write :: own Handle -> own [ubyte] -> ...` は内部の `handle_with` が `ref [ubyte]` を取っているにもかかわらず公開型が `own [ubyte]` であるため、出力バッファの有効範囲 `ref buf[0 ..< len]` を書き出すたびに `Array.sub` による部分配列のヒープ確保＋コピーが必要になっていた。

## 仕様（案）

`File` モジュールは D-59 の資源ハンドル免除（`File.Handle` が第 1 引数）に従っているため、既存 `File.read`・`File.write` と一貫した引数順とする：

1. **バッファ再利用読み書き API**:
   - `File.read_into :: own Handle -> ref mut [ubyte..] -> IO<Result<i64, Os.Error>>`
     - [E22](E22-net-buffer-io-and-nodelay.md) の `Net.read_into` と同一の借用寿命・キャプチャ安全性方式を採用する（`ref mut [ubyte..]` を保持した未実行 `IO` サンクがスコープ外へ脱出できない設計に統一し、ダングリング書き込みを静的に `0` 件にする）。
     - `buffer.length > (1 <<< 30)` は既存 `File.read` と同じく `InvalidInput`。`buffer.length == 0` の扱い（`Ok 0` か `InvalidInput` か）は [E22](E22-net-buffer-io-and-nodelay.md) と統一する。
     - OS の `read` / `ReadFile` / WASI `fd_read` で `buffer` のメモリへ直接書き込み、読み取ったバイト数 `0 ..= buffer.length`（`0` は EOF）を `Ok n` で返す。ヒープ確保 **0 回**。
   - `File.write_slice :: own Handle -> ref [ubyte] -> IO<Result<unit, Os.Error>>`
     - `slice` の全バイトをループで確実に書き切る（`EINTR` 自動再試行、書き込み専用でないハンドルは `InvalidInput`）。ヒープ確保・コピー **0 回**。
2. **クロスプラットフォーム標準ストリームハンドル**:
   - `File.stdin :: unit -> Handle`、`File.stdout :: unit -> Handle`、`File.stderr :: unit -> Handle`（または `IO<Result<Handle, Os.Error>>` ではなく定数ハンドル値＋読み書き時の有効性検査：Windows GUI サブシステム等で標準ハンドルが不在 `_NO_CONSOLE_FILENO` / `INVALID_HANDLE_VALUE`、または POSIX で fd 0〜2 が閉じている場合は読み書き時に既存の `Os.Error` を安全に返す）。
   - **重要（Windows バイナリモードとクローズ保護）**:
     - Windows では CRT のテキストモード変換（`\r\n` 変換や `0x1A` Ctrl-Z EOF 解釈）を避けるため、Win32 `GetStdHandle(STD_INPUT_HANDLE / STD_OUTPUT_HANDLE / STD_ERROR_HANDLE)`＋`ReadFile` / `WriteFile`（既存の `os-windows.h` の `File.Handle` と同じ経路！）を直接使用する。
     - 標準ストリームハンドルはプロセス共有資源であるため、**`File.close` に渡された場合は OS の fd 0/1/2 や標準ハンドルを閉じず `InvalidInput`（または予約世代タグによる拒否）とする**。これにより誤って `File.close (File.stdout ())` を呼んでも後続の `IO.writeln` や他スレッドの標準出力が別ファイル記述子とすり替わる（fd 再利用脆弱性）事故を完全に防ぐ。
   - **権限監査（`tsuzuri audit` / `[capabilities]`、E15）**:
     - `File.open` 等のファイルシステム操作は `fs` 権限であるのに対し、`File.stdin` / `stdout` / `stderr` は `stdio` 権限（`IO.readln` / `writeln` と同じ）に分類し、`fs` を持たない CLI フィルタプログラムでも最小権限 `stdio` だけでバイト入出力が行えるようにする。

## 設計

1. [E22](E22-net-buffer-io-and-nodelay.md) と共通のスライス引数 `IO` 呼び出し規則を確認し、`src/runtime/os.c`・`src/runtime/os-windows.h`・`src/runtime/os-wasi.c` にバッファ直接書き込み `tsuzuri_os_read_into` および予約標準ハンドル解決（例: 負または特定世代ビットの `handle.id` を fd 0/1/2 / `GetStdHandle` に写像し `tz_os_close` で拒否）を追加する。
2. `TZ08` のブロッキングフック（`TZ_BLOCKING_ENTER` / `TZ_BLOCKING_EXIT`）で囲み、パイプ標準入力待ちの tzroutine がワーカースレッド `P` を手放せるようにする。
3. `src/capabilities.rs` で `File.stdin` / `stdout` / `stderr` を `stdio`、`File.read_into` / `write_slice` をハンドル元の権限（または `fs` / `stdio` の整合規則）に合わせて分類し、`tests/audit.rs` で検証する。
4. `tests/std_argument_order.rs`・`tests/std_examples.rs`・`docs/language.md`・`Tsuzuri-Reference` を更新する。

## テスト計画

- 一時ファイルに対する `File.write_slice` → `File.read_into`（固定 4 KiB バッファ再利用ループ）で、100 チャンク読み書き中の追加ヒープ確保数が **0 回** であり、内容・EOF（`Ok 0`）が完全一致することを検証する。
- 子プロセス（`Process.run`）を起動してバイナリデータ（`0x00`・`0x1A` Ctrl-Z・`\r\n`・非 UTF-8 バイト `0xFF` を含む！）を `File.stdin ()` → `File.read_into` で読み、`File.stdout ()` → `File.write_slice` でそのままエコーバックさせ、全 5 ホスト（特に Windows での `\r\n` 無変換・`0x1A` 非打ち切り！）および `--wasm-host wasi` で 1 バイトの変質もなく往復することを検証する。
- `File.close (File.stdin ())` / `stdout` / `stderr` が `Result.Error`（`InvalidInput`）を返し、その直後の `IO.writeln` や再度の `File.write_slice` が正常に動き続けることを検証する。
- 局所配列の `ref mut [ubyte..]` を渡した未実行 `IO` 値のスコープ外持ち出しがコンパイルエラーで拒否される安全性テストを追加する。

## 受け入れ条件

- [ ] `File.read_into`・`File.write_slice` が確保 0 回・コピー 0 回で動作し、借用安全性と `TZ08` ブロッキングフックを満たしている。
- [ ] `File.stdin`・`stdout`・`stderr` が macOS・Linux・Windows（バイナリ無変換）・`--wasm-host wasi` のすべてで一貫動作し、`File.close` による誤クローズから保護されている。
- [ ] `tsuzuri audit` の権限分類・`sh scripts/check-runtime-includes.sh`・`tests/std_argument_order.rs`・`docs/language.md`・`Tsuzuri-Reference` が更新・通過している。

## 対象外

- ストリーム上の行分割・先読みバッファ層 `BufReader` / `BufWriter`（本チケットの `File.read_into` / `write_slice` と [E22](E22-net-buffer-io-and-nodelay.md) の上に [E24](E24-buffered-io-reader-and-writer.md) が構築する）。
- `IO.readln` の C ランタイム内部バッファ走査化（[PR32](../_perfs/PR32-io-readln-buffered-unlocked-scan.md) で扱う）。
