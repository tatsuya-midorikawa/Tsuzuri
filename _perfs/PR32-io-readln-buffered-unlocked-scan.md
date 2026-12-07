# PR32: `IO.readln` ランタイム（`src/runtime/io.c`）の 1 バイトロック付き `fgetc` 廃止とストリーム位置保持高速走査化

| 項目 | 内容 |
| --- | --- |
| ID | PR32 |
| 分類 | 実行速度（標準入力行読み込みの C ランタイムオーバーヘッド除去） |
| 優先度 | P1（素朴な `IO.readln` ループで 55 MiB 入力が Rust の 7.4 倍遅くなっていた 5,700 万回ロック付き `fgetc` ボトルネックを解消する） |
| 規模 | S |
| 依存 | [E17](../_features/_completed/E17-io-function-names.md), ([TZ08](../_features/_completed/TZ08-blocking-calls-netpoller.md)) |
| 後続 | – |
| 関連 | [PR30](PR30-validated-utf8string-fast-decode-and-single-pass-io.md), [E27](../_features/_completed/E27-file-buffer-io-and-standard-streams.md), [E24](../_features/E24-buffered-io-reader-and-writer.md) |
| 状態 | todo |
| 起票 | 2026-12-07（`langs-bench-dijkstra` 55 MiB・103.5 万行 CSV 読み込みにおける `IO.readln` 実測 `1,821.5 ms` vs Rust `stdin().lock().lines()` `246.1 ms` の原因解析から起票） |
| 承認 | 不要（公開 API・EOF／空行／CRLF 除去／NUL バイト保持／エラー分類の意味論を 1 ビットも変えないランタイム内部実装の改善） |
| 改善する劣位 | `src/runtime/io.c` の `tz_io_read_line_inner` が 1 バイトごとにスレッドロック付き `fgetc(stdin)` を呼び出し、さらに初期容量 `0 → 256` で行ごとに小バッファ確保を繰り返している |
| 主な影響ファイル | `src/runtime/io.c`, `tests/io.mjs`（または既存標準入出力 E2E）, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | 100 万行 CSV / テキストの `IO.readln` ループ実行時間（macOS・Linux・Windows） |

## 目的

利用者が最も素朴に書く標準入力処理 `IO.readln ()` の C ランタイム実装（`src/runtime/io.c`）から「1 バイトごとの `FILE*` ロック取得・解放を伴う `fgetc(stdin)` 呼び出し」を廃止し、`docs/language.md` が定める厳密な契約（LF / CRLF 自動除去、**途中の NUL バイト `\0` の完全保持**、最終行改行なし受理、`EINTR` 再試行、`stdin` の読み取り位置を行末 `\n` 直後に正確に止める挙動）を 100% 保ったまま数倍高速化する。

※ `IO.try_readln` の Tsuzuri 側における `Utf8String.from_bytes` → `String.from_utf8` の二重 UTF-8 検証除去は既存の [PR30](PR30-validated-utf8string-fast-decode-and-single-pass-io.md) が担い、バイトスライス直接読み込み API は [E27](../_features/_completed/E27-file-buffer-io-and-standard-streams.md) が担う。本チケットはそれらと直交する `src/runtime/io.c` の 1 バイト読み出しループ自体を高速化する。

## 現状

- `src/runtime/io.c`（72〜120 行 `tz_io_read_line_inner`）は、1 バイト読むたびに `errno = 0; int value = fgetc(stdin);` をループで呼んでいる。
- `langs-bench-dijkstra` の `Tokyo_Edgelist.csv`（57,572,174 bytes、1,035,447 行）を `IO.readln` で読み込んだ結果、グラフ構築込みの `N=0` に **`1,821.5 ms`** を要した。同じく 1 行ずつヒープ文字列を確保して UTF-8 検証を行う Rust の `io::stdin().lock().lines()` は **`246.1 ms`** であり、差の大半（約 `1.4 秒` ≈ 24 ns × 5,757 万回）が毎バイトの `flockfile` / `funlockfile` 相当の排他制御と関数呼び出しオーバーヘッドで占められていた。
- また行バッファも毎回 `capacity = 0` から `tsuzuri_alloc(256)` で確保しており、短い行（10〜60 B）でも常に 256 B を確保しているほか、スタック一時バッファを経由していない。

## 仕様（案）

`docs/language.md`（「IO と標準入出力」節）の以下の全契約を **1 ビットも変えずに** 高速化する：

1. **絶対に壊してはならない不変条件（安易な `fgets` / 大塊 `read(0, ...)` が NG な理由）**:
   - **NUL バイト保持**: `fgets` はバッファ内に `\0` を含む入力行が来た場合、`strlen` では真の読み取り長が分からず途中の NUL 以降を切り落としてしまうため不可。
   - **ストリーム過読み禁止**: 生の `read(0, buf, 65536)` をグローバル状態なしに呼ぶと `\n` の後ろの次行以降までカーネルから吸い上げてしまい、後続の別 C 関数や子プロセス継承時に `stdin` のファイルオフセットがずれる。必ず標準 C の `stdin`（`FILE*`）バッファと整合する手段を使う。
2. **プラットフォーム別の高速走査実装**:
   - **POSIX（macOS・Linux）**:
     - 方法 A（POSIX 標準 `getdelim` / `getline` の活用、または `flockfile(stdin)` ＋ `getc_unlocked(stdin)`）：
       - POSIX.1-2008 標準の `getline(&buf, &cap, stdin)` は内部で `flockfile` を 1 回だけ取り、`FILE*` 内部バッファ上で `memchr(..., '\n', ...)` 相当の一括コピーを行い、**戻り値 `ssize_t` として正確なバイト数を返すため途中の `\0` バイトも 100% 保持**でき、かつ `stdin` のストリーム位置も `\n` 直後に正確に保たれる！
       - スレッドローカルまたはスタック／再利用可能な `malloc` バッファで `getline` を受け（`EINTR` 時は `clearerr(stdin)` して継続）、末尾の `\n` と直前の `\r` を除いた確定長 `len`（`len == 0` の空行は `tsuzuri_alloc` すら不要で `data = NULL, length = 0`！）だけ `tsuzuri_alloc(len)` へ 1 回で `memcpy` する。
   - **Windows（`_WIN32`）**:
     - Windows CRT には POSIX `getline` がないため、`_lock_file(stdin)` / `_unlock_file(stdin)` で 1 行につき 1 回だけロックを取り、ループ内はロックなしの `_getc_nolock(stdin)` と **スタック上の固定チャンク（例: `unsigned char stack_buf[1024]`）** を用いて、1,024 B 以下の通常行（実用上の 99.9% 以上）では **ヒープ再確保 0 回・最終長ぴったりの `tsuzuri_alloc(len)` 1 回のみ** で完結させる（1,024 B 超の長い行のみ倍増バッファへ退避）。
     - （POSIX 側も `getline` の一時 `malloc`/`free` を避けたい場合は、`flockfile(stdin)` + `getc_unlocked(stdin)` + `stack_buf[1024]`、または POSIX `getline` と実測比較してより速い方を採る）。

## 設計

1. `src/runtime/io.c` の `tz_io_read_line_inner` を、1 行単位のストリームロック（POSIX `flockfile`/`funlockfile` または `getline`、Windows `_lock_file`/`_unlock_file` + `_getc_nolock`）＋スタック先頭バッファ（1 KiB）方式に書き換える。
2. `EINTR` 発生時に部分読み取り済みのバイト列を失わずに `clearerr(stdin)` して継続する既存の動作を維持する。
3. 空行（`"\n"` / `"\r\n"`）で `output->data = NULL, output->length = 0, return 0`、真の EOF で `return 1`、閉じられた fd 0 で `return 3`（`IO.Unavailable`）を返す全状態コードを不変に保つ。

## テスト計画

- **エッジケース網羅検証（macOS・Linux・Windows 全ホスト）**:
  - 空入力（即 EOF → `None`）、空行のみ（`"\n"`、`"\r\n"` → `Some ""`）、末尾改行なし最終行、`\r` 単体を含む行（`\n` 直前以外の `\r` は消さないこと！）、**行の途中に `\0`（NUL バイト）を複数含む入力**、1,024 B 境界ぴったり（1023 / 1024 / 1025 B）および 1 MiB 超の巨大 1 行、閉じた fd 0（`IO.try_readln` → `Error Unavailable`）をすべて検証する。
- **性能計測**:
  - 100 万行（約 55 MiB）の標準入力 `IO.readln` ループを 9 サンプル計測し、従来の `fgetc` 実装から大幅な短縮が得られることを `docs/benchmarks.md` に記録する。

## 受け入れ条件

- [ ] `tz_io_read_line_inner` から 1 バイトごとのロック付き `fgetc` ループが除去され、1 KiB 以下の行が 1 回の確定サイズ `tsuzuri_alloc`（空行は 0 回）で返される。
- [ ] CRLF / LF 除去・途中 `\0` 保持・単独 `\r` 保持・末尾改行なし・`Unavailable` 判定が全 5 ホストで既存と 100% 一致する。
- [ ] `sh scripts/check-runtime-includes.sh` と全既存 I/O テストが通過し、計測結果が `docs/benchmarks.md` に記録されている。

## 対象外

- UTF-16 `string` を作らずに `[ubyte]` スライスへ直接読み込む公開 API（[E27](../_features/_completed/E27-file-buffer-io-and-standard-streams.md) および [E24](../_features/E24-buffered-io-reader-and-writer.md) で扱う）。
