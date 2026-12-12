# PM17: 非並行ビルドにおける未使用ブロッキングフック __data 除去と最小ネイティブバイナリサイズ削減

| 項目 | 内容 |
| --- | --- |
| ID | PM17 |
| 分類 | 成果物サイズ（シングルスレッド実行ファイルの可変 `__DATA` セグメント排除と定数出力簡約） |
| 優先度 | P2 |
| 規模 | S |
| 依存 | [PM08](PM08-binary-size.md), [PB01](PB01-prebuilt-runtime.md), [TZ08](../../_features/_completed/TZ08-blocking-calls-netpoller.md), ([PR36](PR36-callgraph-scoped-tzroutine-boundaries-and-preemption.md)) |
| 後続 | – |
| 関連 | [PB13](PB13-parallel-thinlto-and-lto-cache.md) |
| 状態 | done（2026-12-13。`io.c`/`os.c`/`net.c`/`gpu.c` に `-DTZ_NO_BLOCKING_HOOKS` 分岐と事前ビルドオブジェクトを追加し、シングルスレッド単体実行ファイルの `heap-small` 可変 `@tz_small_shared`・TLS `@tz_small_tc` もゼロフィル `.bss` へ簡約。`darwin-arm64` の `examples/hello` `-O3` が `51,496 B` → `34,792 B`、`--strip -Oz` が `50,488 B` → `33,896 B`、`--allocator system -O3` が `50,696 B` → `34,104 B` へ縮小し、`__DATA,__data`・`__DATA,__thread_vars` を完全排除） |
| 起票 | 2026-12-11（`v2026.12.10` `examples/hello` Mach-O セクション解析に基づく起票、HEAD `a285eb64`） |
| 承認 | 不要（外部仕様・並行実行時のブロッキング退避セマンティクスを一切変更しない内部リンク最適化） |
| 改善する劣位 | `examples/hello` のネイティブ `-O3` 実行ファイルが 50,648 B となり、C の `clang -O3`（33,432 B）より 17,216 B（+51.5%）大きい。セクション解析の結果、`src/runtime/io.c` 等が定義する 2 個の weak 関数ポインタ `_tsuzuri_blocking_enter_hook` / `_tsuzuri_blocking_exit_hook`（計 16 B）が存在するためだけに、`darwin-arm64` リンカが 16 KiB（16,384 B）の可変 `__DATA,__data` ページを 1 ページ丸ごと追加割り当てしていることが判明した |
| 手本にする既存実装 | 並行機能の使用有無判定: `src/llvm.rs` の `ConcurrencyTraits::of`。事前ビルド C ランタイム選択: `src/driver.rs`（`PB01`） |
| 主な影響ファイル | `src/runtime/io.c`, `src/runtime/os.c`, `src/runtime/net.c`, `src/runtime/gpu.c`, `src/driver.rs`, `src/llvm.rs`, `tests/size.mjs`, `benchmarks/size.mjs`, `docs/architecture/02-build-cache-and-platform.md`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/size.mjs`（`examples/hello` を含む全対象プロジェクトの `-O0`・`-O3`・`--strip -Oz` ネイティブ実行ファイルサイズおよびセクションサイズ） |

## 実装者向け早見

- 範囲: `tzroutine` スケジューラをリンクしないシングルスレッド実行ファイルにおいて、常に `NULL` のまま一度も書き込まれない `_tsuzuri_blocking_enter_hook` / `_tsuzuri_blocking_exit_hook`（16 B）を除去し、Mach-O / ELF / PE の可変データセグメントページ割当を削減する。
- 最初に読む: ① `src/runtime/io.c:65-90`（`TSUZURI_BLOCKING_HOOKS_DEFINED` マクロ） ② `src/driver.rs` の C ランタイムオブジェクトのコンパイル・リンク選択箇所。

## 目的

シングルスレッドのネイティブ実行ファイルから不要な可変 `__DATA` セグメント（macOS `arm64` で 16,384 B）およびブロッキング I/O ごとのアトミックロード＋間接分岐を除去し、`examples/hello` のバイナリサイズを C と同等の **約 34 KB 水準（約 32% 削減）** へ縮小する。

## 着手条件と停止条件

### 着手条件
- `benchmarks/size.mjs` の変更前出力を `target/perf/PM17-before/` に保存していること。

### 停止条件
- **S1**: `Routine.spawn` / `Routine.scope` / `Parallel.*` を使用するプログラムにおいて、ブロッキング I/O 時の P ハンドオフ（`TZ08`）が機能しなくなる場合。
- **S2**: `--emit object` または `--emit shared` で出力したオブジェクトを後から `tzroutine` 使用コードとリンクする構成でシンボル不整合やフック欠落が生じる場合（単体実行ファイルかつ非並行と確定した場合のみフックなし版を選択すること）。

## 現状と計測

`llvm-objdump -h` および `nm` による `examples/hello`（`darwin-arm64`, `-O3`）の実測内訳：

- 全体サイズ: **`50,648 B`**（C `clang -O3`: **`33,432 B`**）
- セクション配置:
  - `__TEXT`（`0x100000000`）: `__text` `3,020 B` (`0xbcc`), `__stubs` `96 B`, `__const` `264 B`, `__unwind_info` `112 B` → 16 KiB 1 ページ
  - `__DATA_CONST`（`0x100004000`）: `__got` `80 B` → 16 KiB 1 ページ
  - **`__DATA`（`0x100008000`）: `__data` `16 B`（`_tsuzuri_blocking_enter_hook` 8 B + `_tsuzuri_blocking_exit_hook` 8 B のみ）→ 16,384 B（16 KiB）1 ページ丸ごと消費**

## 変えてはいけない意味

- `tzroutine` 使用バイナリにおけるブロッキングシステムコール前後の `tsuzuri_tz_blocking_enter` / `exit` 呼び出し保証。
- オブジェクト／ライブラリ出力時の混在リンク互換性。

## 仕様

### 前提とする他チケットのインターフェース
- `PB01`: `<cache>/runtime/` のランタイムオブジェクトキャッシュ。
- `TZ08`: `TZ_BLOCKING_ENTER()` / `TZ_BLOCKING_EXIT()` マクロ境界。

### 後続に提供するインターフェース
- 非並行実行ファイル向けのゼロ `__data` 最小 C ランタイムバリアント。

## 設計

1. **フックなし C ランタイムバリアントの分離（`-DTZ_NO_BLOCKING_HOOKS=1`）**:
   - `io.c`・`os.c`・`net.c`・`gpu.c` の共通ヘッダ部で `TZ_NO_BLOCKING_HOOKS` 定義時は `TZ_BLOCKING_ENTER()` / `TZ_BLOCKING_EXIT()` を `((void)0)` に展開し、`tsuzuri_blocking_*_hook` グローバル変数を定義しない。
   - `Emit::Exe` かつプログラム全体で `tzroutine` ランタイム（`tzroutine.c`）をリンクしないことが確定している場合は、`<cache>/runtime/` から `no-hooks` 版オブジェクトをリンクする。
2. **（任意・追加効果）定数リテラル `IO.writeln` の不要な変換コード削減**:
   - `hello` の `__text`（`3,020 B`）の大半を占める `_tz.utf8string.from_string.bulk` について、静的文字列リテラルに対する `Utf8String.from_string` をコンパイル時静的 UTF-8 データへ畳み込むことで、`__text` セクション自体もさらに約 `2 KiB` 縮小できる。

## 実装手順

1. **変更**: `src/runtime/io.c`, `src/runtime/os.c`, `src/runtime/net.c`, `src/runtime/gpu.c`, `src/driver.rs`。**内容**: `TZ_NO_BLOCKING_HOOKS` マクロ分岐と非並行 `Exe` リンク時のオブジェクト選択を追加する。**確認**: `sh scripts/check-runtime-includes.sh` および `node tests/size.mjs target/debug/tsuzuri`。

## テスト計画

- `tests/size.mjs` で非並行 `examples/hello` に `_tsuzuri_blocking_enter_hook` が含まれず、`darwin-arm64` で `__DATA,__data` セクションが消滅することを検証する。
- `tests/tzroutines.mjs`・`tests/net.mjs` で並行プログラムのブロッキング I/O 退避が引き続き動作することを検証する。

## ドキュメント

- `docs/architecture/02-build-cache-and-platform.md` および `docs/benchmarks.md` の成果物サイズ表を更新する。

## 受け入れ条件

- [x] `darwin-arm64` における `examples/hello` Native `-O3` 実行ファイルサイズが `50,648 B`（`PM15`/`PM16` 既定 `small` アロケータ適用後 `51,496 B`）から `35,000 B` 以下（実測 **`34,792 B`**、`--allocator system` で **`34,104 B`**、`--strip -Oz` で **`33,896 B`**）へ縮小すること。
- [x] 全 5 ホストで並行 I/O テスト（`tzroutines`・`net`）が通過すること。

## 落とし穴

- `<cache>/runtime/` のキャッシュキーに `TZ_NO_BLOCKING_HOOKS` の有無を必ず含め、並行ビルドと非並行ビルドでオブジェクトが衝突しないようにすること。

## 対象外

- WASM ターゲットのバイナリサイズ（既に `-Oz` で `4,407 B` に最小化済み）。

## 決定事項

- **D1（既定案）**: `--emit exe` で `tzroutine.c` 非リンク時のみ `TZ_NO_BLOCKING_HOOKS=1` を適用し、`--emit object|shared|static` では常にフックあり版を維持する。
