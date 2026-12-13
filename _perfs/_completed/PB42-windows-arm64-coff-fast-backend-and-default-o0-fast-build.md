# PB42: Windows ARM64 COFF 高速バックエンド対応と -O0 デバッグビルドのインプロセス高速バックエンド既定化

| 項目 | 内容 |
| --- | --- |
| ID | PB42 |
| 分類 | ビルド速度（5 ホスト完全対応による `-O0` デバッグビルドおよび増分再ビルドの超高速化） |
| 優先度 | P0 |
| 規模 | M |
| 依存 | PB05, PB09, PB24, PB37 |
| 後続 | – |
| 関連 | PB41 |
| 状態 | done |
| 起票 | 2026-12-13（合成 20 モジュール `edit_body` / `cold_o0` の対 C・Go 比較分析に基づく起票、HEAD `f4245400`） |
| 承認 | `-O0` デバッグビルドにおける対応構成への高速バックエンド既定適用および `TSUZURI_CODEGEN_UNITS` の整理は承認済み |
| 改善する劣位 | `PB37` で `fast-backend` が標準同梱されたにもかかわらず、① `crates/tsuzuri-fast-backend` が Windows ARM64（`aarch64-pc-windows-msvc` COFF）を拒否しており 5 ホスト均一性が欠けている、② `BuildOptions` の `-O0` 既定が依然として外部 `clang` 起動の `Backend::Llvm` であるため、20 モジュールの `-O0` コールドビルド（512 ms）および 1 モジュール編集再ビルド（497〜580 ms）が C（422 / 245 ms）に劣後している |
| 手本にする既存実装 | 直接 COFF / BigObj ライタ: `crates/tsuzuri-fast-backend/src/coff.rs`（`W47`）。ARM64 Mach-O / ELF ロワリング: `crates/tsuzuri-fast-backend/src/target.rs`・`src/lower.rs` |
| 主な影響ファイル | `crates/tsuzuri-fast-backend/src/target.rs`, `crates/tsuzuri-fast-backend/src/coff.rs`, `crates/tsuzuri-fast-backend/src/abi.rs`, `crates/tsuzuri-fast-backend/src/lower.rs`, `src/driver.rs`, `src/driver/units.rs`, `src/main.rs`, `tests/fast_backend.mjs`, `docs/architecture/02-build-cache-and-platform.md` |
| 計測対象 | 合成 20・200 モジュールの `-O0` 初回ビルドおよび `build-edit-body` / `build-edit-signature` のウォールタイム・ピーク RSS |

## 実装者向け早見

- 範囲: ① `crates/tsuzuri-fast-backend` の直接 COFF ライタ（`coff.rs`）と `target.rs` / `abi.rs` / `lower.rs` に `aarch64-pc-windows-msvc`（`IMAGE_FILE_MACHINE_ARM64 = 0xAA64` および ARM64 COFF 再配置）を追加し、全 5 ホスト対応を完成させる。② `--backend` 未指定時の `-O0` ビルドで、構成・IR が `tsuzuri-fast-backend` のサポート範囲内であれば自動的にインプロセス高速バックエンドを使用し、未サポート機能（`-g` や特殊命令等）を含む場合は透過的に `Backend::Llvm` へフォールバックさせる（明示 `--backend fast` 指定時は従来通り `E2002` で報告）。
- 最初に読む: ① `crates/tsuzuri-fast-backend/src/target.rs` ② `crates/tsuzuri-fast-backend/src/coff.rs` ③ `crates/tsuzuri-fast-backend/src/abi.rs` ④ `src/driver.rs` の `Backend` 解決処理。

## 目的

全 5 サポートホスト（`darwin-arm64`, `linux-x64`, `linux-arm64`, `win32-x64`, `win32-arm64`）でインプロセス `Cranelift` バックエンドを動作させ、フラグ指定なしの標準 `-O0` デバッグビルドおよび 1 ファイル編集再ビルドを C・Go の数倍高速（数十〜百ミリ秒台）にする。

## 着手条件と停止条件

### 着手条件
- `crates/tsuzuri-fast-backend/Cargo.toml` で `cranelift-codegen` の `arm64` フィーチャーが既に有効であり、`unsafe_code = "forbid"` が維持できること。

### 停止条件
- **S1**: 明示的に `--backend fast` を指定した既存テスト（`tests/fast_backend.mjs` 等）の未対応構文エラー（`E2002`）契約が壊れる場合。
- **S2**: `-O1`〜`-O3`・`-Os`・`-Oz` ビルドのバックエンド選択またはキャッシュキーに影響を与える場合。

## 現状と計測

- `syn20` における現行 `-O0`（既定 `Backend::Llvm`）は初回 **512.2 ms**、本体編集 **497.1 ms**、API 編集 **579.5 ms**。
- 一方、インプロセス `fast-backend` 経路では `syn20` の翻訳＋リンクが **約 21〜72 ms** で完了する。

## 変えてはいけない意味

- 明示 `--backend fast` 指定時は未対応構文で黙って LLVM にフォールバックせず `E2002` を報告すること。
- 明示 `--backend llvm` 指定時は `-O0` でも必ず LLVM（Clang）バックエンドを使用すること。
- 評価順序・トラップ・所有権解放・数値演算の意味論が `Backend::Llvm` `-O0` と完全に一致すること。

## 仕様

### 前提とする他チケットのインターフェース
- `W47`: `crates/tsuzuri-fast-backend/src/coff.rs` の直接 COFF / BigObj 出力実装。
- `PB37`: ルート `Cargo.toml` の `default = ["fast-backend"]`。

### 後続に提供するインターフェース
- 5 ホスト対応 `tsuzuri-fast-backend` および `-O0` 自動高速バックエンド選択。

## 設計

1. **Windows ARM64 COFF 出力対応**:
   - `target.rs`: `(Arch::Aarch64, Format::Coff)` の `bail!` を解除し、Windows ARM64 ABI の戻り値レジスタ幅（`X0`, `X1` 等の `CallConv::WindowsFastcall` / `triple_default` 仕様）を Cranelift シグネチャと `abi.rs` に整合させる。
   - `coff.rs`: マシン種別を `Arch::X86_64 => IMAGE_FILE_MACHINE_AMD64 (0x8664)`, `Arch::Aarch64 => IMAGE_FILE_MACHINE_ARM64 (0xAA64)` に分岐し、Cranelift が ARM64 で出力する `Reloc::Abs8` (`IMAGE_REL_ARM64_ADDR64 = 0x0002`)、`Reloc::Arm64Call` (`IMAGE_REL_ARM64_BRANCH26 = 0x0003`)、ADR/ADRP・ADD/LDR ページオフセット再配置（`PAGEBASE_REL21 = 0x0004`, `PAGEOFFSET_12A = 0x0006`, `PAGEOFFSET_12L = 0x0007` 等、Cranelift 0.121 の `MachBufferFinalized` 再配置種別に対応するもの）を正確にエンコードする。
2. **`-O0` 既定時の自動高速バックエンド適用**:
   - CLI / `BuildOptions` で `--backend` が明示指定されなかった `-O0` ビルド（`!options.debug_info`, `!options.trap_return`, `!options.freestanding`, `!options.wasm_threads`, `!options.overflow_report`, `Profile::None`, 対応 `Target` / `Emit`）では、まず `tsuzuri-fast-backend` によるインプロセス翻訳（または CGU 翻訳）を試み、万一 IR 内に `fast-backend` 未対応の命令（特殊インライン SIMD 等）が含まれていた場合のみシームレスに `Backend::Llvm` 経路へ移行する（キャッシュキーには実際に走るバックエンドを反映するか、決定論的に事前判定する）。

## 実装手順

1. **変更**: `crates/tsuzuri-fast-backend/src/target.rs`, `src/coff.rs`, `src/abi.rs`, `src/lower.rs`。**内容**: `aarch64-pc-windows-msvc` ターゲットの COFF オブジェクト生成と単体テスト（ARM64 COFF ヘッダ・セクション・シンボル・関数呼び出し・グローバルデータ参照再配置のバイト検証）を実装する。**確認**: `node scripts/slot.mjs -- cargo test --locked -p tsuzuri-fast-backend`。
2. **変更**: `src/driver.rs`, `src/driver/units.rs`, `src/main.rs`, `tests/fast_backend.mjs`, `docs/architecture/02-build-cache-and-platform.md`。**内容**: `--backend` 未指定時の `-O0` 自動高速バックエンド選択を統合し、テストとアーキテクチャ文書を更新する。**確認**: `node scripts/slot.mjs -- cargo build` および `node tests/fast_backend.mjs target/debug/tsuzuri`。

## テスト計画

- `cargo test --locked -p tsuzuri-fast-backend` で x86_64 COFF および aarch64 COFF の両方に対するオブジェクト生成・BigObj・weak シンボル・再配置テストが通過すること。
- `tests/fast_backend.mjs` で既定 `-O0` ビルドがインプロセス `backend.fast` を使用して Clang コンパイルプロセスを起動しないこと、および明示 `--backend fast` / `--backend llvm` の契約が維持されていることを確認する。

## ドキュメント

- `docs/architecture/02-build-cache-and-platform.md` を更新する。

## 受け入れ条件

- [x] `tsuzuri-fast-backend` が `aarch64-pc-windows-msvc` 向けの有効な COFF オブジェクトを生成できること。
- [x] `--backend` 未指定の `tsuzuri build -O0`（対象構成）がインプロセス高速バックエンドで実行され、合成 20 モジュール `-O0` ビルド時間が大幅に短縮されること。
- [x] 明示 `--backend fast` の `E2002` 契約および明示 `--backend llvm` の動作が完全に保たれていること。

## 結果と実測

- **実装内容**:
  - `crates/tsuzuri-fast-backend/src/{target.rs,abi.rs,lower.rs,coff.rs}`: `aarch64-pc-windows-msvc` 向けの標準 COFF / BigObj 生成（`IMAGE_FILE_MACHINE_ARM64 = 0xAA64`、`BRANCH26`、`.rdata$.refptr` 経由の `PAGEBASE_REL21` + `PAGEOFFSET_12L` + `ADDR64`、TEB `x18 + 0x58` と `_tls_index` および `SECREL_HIGH12A` + `SECREL_LOW12A` によるスレッドローカル変数解決、`brk #1` `0xd4200020` トラップ、2 レジスタ戻り値 `X0`/`X1`、コンパイラランタイム 128-bit ヘルパー ABI、インラインスタックプローブ）を `unsafe` 不使用（`unsafe_code = "forbid"`）で実装し、全 5 サポートホスト対応を完了した。
  - `src/driver.rs`, `src/driver/tests.rs`, `src/main.rs`: `BuildOptions` に `backend_explicit` を追加し、`--backend` 未指定時の適格な `-O0` ビルドで自動的にインプロセス高速バックエンドによる翻訳（`tool.backend.fast`）を実行し、未対応 IR 構文（値渡しの外部 `@c_layout` 複合体等）を含む場合のみ透過的に `Backend::Llvm` へフォールバックする機構を統合した。明示 `--backend fast` の `E2002` 契約および明示 `--backend llvm` とのキャッシュキー分離を維持した。
- **実測結果（Release ビルド、`--backend` 未指定 `-O0` 中央値）**:

| ワークロード / バリアント | 指標 | 変更前（PB41） | 変更後（PB42） | 変化 |
| --- | --- | ---: | ---: | ---: |
| `synthetic-20 / build -O0`（初回） | ウォールタイム / バックエンド時間 | `640.6 ms` / `344.8 ms` | **`531.5 ms`** / **`244.3 ms`** | **`-17.0%`** / **`-29.1%`** |
| `synthetic-20 / build-edit-body -O0` | ウォールタイム | `397.2 ms` | **`264.9 ms`** | **`-33.3%`**（1.50× 高速化） |
| `synthetic-20 / build-edit-signature -O0` | ウォールタイム | `430.9 ms` | **`263.7 ms`** | **`-38.8%`**（1.63× 高速化） |
| `synthetic-200 / build -O0`（初回） | ウォールタイム / バックエンド時間 | `1,826.8 ms` / `958.0 ms` | **`1,059.7 ms`** / **`360.6 ms`** | **`-42.0%`** / **`-62.4%`**（2.66× 高速化） |
| `synthetic-200 / build-edit-body -O0` | ウォールタイム | `1,548.7 ms` | **`800.7 ms`** | **`-48.3%`**（1.93× 高速化） |
| `synthetic-200 / build-edit-signature -O0` | ウォールタイム | `1,429.9 ms` | **`840.6 ms`** | **`-41.2%`**（1.70× 高速化） |

- **検証**: `cargo clippy --workspace --lib --bins -- -D warnings`、`cargo test --locked -p tsuzuri-fast-backend`（23/23 通過）、`node tests/fast_backend.mjs`（全項目通過）、`node tests/llvm_handoff.mjs`・`node tests/prebuilt_runtime.mjs`・`node tests/bundle_identity.mjs`・`node scripts/check-cli-docs.mjs`（全通過）。

## 落とし穴

- キャッシュキー（`BuildCache` および `InputMemo`）において、`--backend` 未指定 `-O0` と明示 `--backend llvm -O0` が衝突しないよう `BuildOptions` の `backend`（または明示フラグ）を正しく区別すること。
- Windows COFF では `chkstk`（`__chkstk` on ARM64 Windows: スタックサイズを 16 バイト単位で `x15` に入れて呼ぶ規約等、または Cranelift の `enable_probestack` 設定）に注意すること（x64 COFF と同様の設定整合を `target.rs` で確認する）。

## 対象外

- Windows PDB（`-g`）の Cranelift 直接出力（`-O0 -g` は従来通り `Backend::Llvm` を使用）。
