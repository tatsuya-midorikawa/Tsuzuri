# PB24: Windows ホストの開発速度パリティ（CGU 分割・Named Pipe `serve`・`--backend fast` COFF 対応）

| 項目 | 内容 |
| --- | --- |
| ID | PB24 |
| 分類 | ビルド速度（Windows x64 / ARM64 ホストにおけるデバッグビルド・常駐サーバー・増分コンパイルの全面有効化） |
| 優先度 | P1 |
| 規模 | XL（Phase 1 は Windows での PB07 codegen unit 分割と `ResidentState` 有効化、Phase 2 は Named Pipe による `tsuzuri serve` 対応、Phase 3 は x86-64 Windows COFF の `--backend fast` 対応） |
| 依存 | [PB05](PB05-fast-debug-backend.md), [PB06](PB06-build-server.md), [PB07](PB07-incremental-codegen.md), ([PB09](PB09-fast-backend-unit-cache.md)) |
| 後続 | – |
| 関連 | [W30](../../_features/W30-windows-hardening.md), [PB18](PB18-tool-identity-memo-and-parallel-sha256.md), [PB19](PB19-parallel-project-source-loading.md) |
| 状態 | done（Phase 1–3） |
| 起票 | 2026-11-30（PB09〜PB16 に続く追加ビルド律速調査に基づく起票） |
| 承認 | Phase 1・2 は不要（既に Unix で承認・出荷済みの `TSUZURI_CODEGEN_UNITS` と `tsuzuri serve` を同じ仕様で Windows ホストへ広げる対応）。Phase 3（Windows での `--backend fast` 解禁）は COFF `.pdata` アンワインド表と `i128` ABI の実機／CI 検証通過を条件とする |
| 改善する劣位 | 現在 Windows ホストでは、① `PB07` の codegen unit 分割（`units::eligible` が `!platform.windows()` で除外）、② `PB06` の常駐サーバー `tsuzuri serve` と `ResidentState` の `SourceMemo` / ダイジェストメモ（Unix ソケット・Unix `ctime` 前提で Windows は `E2000` / 無効）、③ `PB05` の `--backend fast`（Windows は `E2000`）の **3 大ビルド高速化がすべて無効** になっている。プロセス生成と NTFS / Defender ファイルオープンが最も重い Windows こそ、これらの恩恵が最も大きい |
| 手本にする既存実装 | Unix 版 codegen unit 分割・レスポンスファイル: `src/llvm_split.rs`・`src/driver/units.rs`（PB07）。Unix 版常駐サーバーと状態保持: `src/server.rs`・`src/resident.rs`（PB06）。Cranelift COFF 出力と Windows ABI: `src/backend/target.rs`・`src/backend/abi.rs`（PB05 WP14）、`src/llvm_abi.rs` の `windows_abi`。Windows CI・パス正規化規則: `.github/instructions/ci.instructions.md`、`src/cache.rs` の `real_path` |
| 主な影響ファイル | `src/driver/units.rs`, `src/llvm_split.rs`, `src/driver.rs`, `src/resident.rs`, `src/server.rs`, `src/backend/mod.rs`, `src/backend/target.rs`, `src/backend/abi.rs`, `tests/codegen_units.mjs`, `tests/server.mjs`, `tests/fast_backend.mjs`, `.github/workflows/windows.yml`, `docs/language.md`, `docs/architecture.md`, `docs/benchmarks.md`, `README.md`, `_perfs/README.md` |
| 計測対象 | Windows x64（`windows-2022`）および Windows ARM64（`windows-11-arm`）での機能・同値性検証（`windows.yml`）、および利用可能な Windows 環境での 200・1,000 モジュール `check` / `build -O0`（初回・編集後・`serve` 経由）の時間 |

## 実装者向け早見

- 範囲: Unix（macOS / Linux）専用のガードになっていた 3 つのビルド高速化機構を段階的に Windows ホストへ開放する（各 Phase は独立してマージ・検証可能）。
  - **Phase 1（Windows での `TSUZURI_CODEGEN_UNITS` 解禁）**:
    - PB07 起票時に Windows を外したのは「手元に Windows 実機がなく COFF の `hidden` / weak シンボルとレスポンスファイルを未検証だった」ためだけである。
    - 現在は `windows.yml`（x64 と ARM64）が稼働しており、PE/COFF では外部定義は `__declspec(dllexport)` または `.def` / `/EXPORT:` を付けない限り DLL/EXE の外へ公開されないため、Unix の `hidden` よりもむしろ単純である！`--emit exe` から先に解禁する（`--emit object` の局所化は COFF 対応 `llvm-objcopy` の有無で判定）。
  - **Phase 2（Windows での `tsuzuri serve` と `ResidentState`）**:
    - 新しいクレートや `unsafe` を使わずに標準ライブラリだけで実装できるか？ → **できる！** Rust 標準ライブラリの `std::net::TcpListener::bind("127.0.0.1:0")` ＋ `0700` 相当のユーザー専用キャッシュディレクトリ内のポート＆ランダム 256-bit 認証トークンファイル（＋ `File::try_lock` による排他ロック）を使えば、**`unsafe` も `windows-sys` クレートも 1 行も足さずに** Windows で完全に安全なローカル IPC サーバー（`tsuzuri serve`）が動く！
    - `ResidentState` のファイル変更検知も、Windows の `(file_size, creation_time_100ns, last_write_time_100ns)` ＋ `RACY_NS`（2 秒以内のファイルはキャッシュしない）と `watch` 同様の定期検証を組み合わせることで安全に有効化できる。
  - **Phase 3（x86-64 Windows での `--backend fast` 解禁）**:
    - `src/backend/` は既に `CallConv::WindowsFastcall`・インライン stack probe・COFF 出力を持っている（PB05 WP14）。残る課題は ① `unwind_info = true` による `.pdata` / `.xdata` 出力の確認、② `windows_abi` が追加する `i128` ヘルパー（`__multi3` / `__udivti3` 等）の呼び出し規約整合の 2 点だけであり、`windows.yml`（`fast=true` ディスパッチ）で実機検証しながら仕上げられる。
- **必読ルール**: 着手前に `.github/instructions/ci.instructions.md` を必ず読むこと（`cache::real_path` による `\\?\` 除去、`link.exe` の stdout エラー出力、`0xC000001D` トラップ終了コード、`zig cc` の `-O1` `NDEBUG`、PR への `ci:full` ラベル付与）。

## 目的

Windows（x64 および ARM64）上で開発するユーザーに対し、macOS / Linux と同等の高速な編集〜型検査〜デバッグビルド体験（モジュール単位オブジェクトキャッシュ、常駐ビルドサーバー、高速デバッグバックエンド）を提供する。

## 着手条件と停止条件

### 着手条件

- `PB05`・`PB06`・`PB07` が `done` であること。
- `.github/instructions/ci.instructions.md` を読み、ローカルで `cargo check --all-targets --target x86_64-pc-windows-msvc` および `aarch64-pc-windows-msvc` が通る環境があること。

### 停止条件

- **S1**: `unsafe` コードまたは新しい外部クレート（`windows-sys`・`winapi` 等）の追加が必要になった（`unsafe_code = "forbid"` と依存最小化規則を守る。IPC は標準ライブラリのループバック TCP + CSPRNG/OS 乱数トークンファイル + `File::try_lock` で実装すること）。
- **S2**: COFF リンカー（同梱 `tsuzuri-clang` の MinGW `ld.lld`、およびシステム LLVM + MSVC `link.exe` / `lld-link`）のいずれかで、分割 unit のレスポンスファイル `@objects.rsp`（バックスラッシュや空白を含む Windows パス）や `weak` シンボル（`@tsuzuri_alloc`・`wasm.ll` の `i128` ヘルパー等）が重複定義エラーになる。リンカー種別ごとの正確なシンボル属性・レスポンスファイルエスケープ規則を確定してから進める。
- **S3**: Phase 3 で、Cranelift 0.121.2 が AArch64 Windows COFF を未サポート（PB05 記録どおり）である点については、無理に回避せず AArch64 Windows のみ明確な `E2000` / `E2002` メッセージのまま残し、x86-64 Windows のみ有効化する。
- **S4**: `windows.yml` のいずれかのジョブが赤になる。

## 現状と計測

- `src/driver/units.rs:86`: `let native = platform.unix() && !platform.windows() && !platform.cross();` により Windows ホストは unit 分割から完全に除外されている。
- `src/resident.rs` / `src/server.rs`: `#[cfg(unix)]` により Windows では `tsuzuri serve` が `E2000` になり、`ResidentState` も何も記憶しない。
- `src/driver.rs`（`validate_fast`）: Windows ホストでの `--backend fast` を `E2000` で拒否している。

## 変えてはいけない意味

- Windows ABI（構造体の値渡し／ポインタ渡し・`sret`・128-bit 整数演算・リソース `.rc` リンク・GUI/Console サブシステム・PDB 生成・`0xC000001D` トラップ終了）。
- Unix ホストでの既存の `serve`（Unix ドメインソケット）・`units`・`fast` の全挙動とキャッシュ形式。
- 同一マシン上の別 OS ユーザーからのリクエスト偽装防止（Windows IPC ではユーザープライベートディレクトリ上のトークン一致を必須とする）。

## 仕様

### 前提とする他チケットのインターフェース

- `PB05`: `src/backend/` の x86-64 `WindowsFastcall` / COFF ObjectBuilder。
- `PB06`: `src/server.rs` の JSON プロトコル v1 と `ResidentState`。
- `PB07` / `PB09`: `llvm_split` と `driver::units`。

### 後続に提供するインターフェース

- 5 つのサポート対象プラットフォーム（macOS arm64、Linux x64/arm64、Windows x64/arm64）間の開発ワークフロー統一（ただし `--backend fast` は Cranelift が対応する x86-64 Windows まで）。

### Phase 分割

| Phase | 内容 |
| --- | --- |
| Phase 1 | Windows ホスト（x64 / ARM64、バンドル `ld.lld` および MSVC `link.exe` / `lld-link`）での `-O0` `--emit exe`（`-g` PDB・`--trap-info`・`.rc` を含む）に対する `TSUZURI_CODEGEN_UNITS=auto\|split` 対応 |
| Phase 2 | ループバック TCP（`127.0.0.1:0`）＋ 秘密トークンファイル ＋ `File::try_lock` による Windows 版 `tsuzuri serve`（`--status`・`--stop`・クライアント自動フォールバック）と Windows 版 `ResidentState` の有効化 |
| Phase 3 | x86-64 Windows ホストでの `--backend fast`（`--emit exe|object`、`test`、`PB09` の unit キャッシュ連携）の有効化と `windows.yml` 実機検証 |

## 設計

1. **Phase 1（COFF unit 分割）**:
   - `llvm_split.rs` が Windows ABI 変換後（`llvm::windows_abi` と必要に応じた `with_codeview` 適用後）の IR テキストに現れる構文（`dllexport`、COMDAT、`!llvm.module.flags` の `CodeView`、`wasm.ll` 由来の 128-bit helper 定義）を漏れなく分割できるようにする。
   - COFF では非 `dllexport` の外部シンボルは実行ファイル外にエクスポートされないため、Unix の `hidden` の代わりに通常の外部リンケージ（内部衝突回避の `tz.rt.` 接頭辞は維持）を使う。`weak` シンボルが COFF で `linkonce_odr` + COMDAT を要する場合は変換規則を合わせる。
   - `response_file` のパスは `cache::real_path` を通した非 `\\?\` パスで書き、`lld-link` と `link.exe` と `zig cc` のすべてが読めるクォート形式にする。
2. **Phase 2（Windows `serve` のセキュアなクレート不要 IPC）**:
   - Windows のユーザーローカルキャッシュディレクトリ配下にサーバー情報ファイル `<hash>.json`（ポート番号・PID・OS 乱数または高精度時刻＋PID＋カウンタ多重 SHA-256 による 256-bit hex トークン）を書き、`<hash>.lock` を `File::try_lock` で保持する。Windows ACL 継承により `%LOCALAPPDATA%` 配下はそのユーザーと System/Administrators のみアクセス可能であり、要求 JSON の 1 行目にトークン照合を必須とすることで別プロセスからの不正実行を防ぐ。
3. **Phase 3（x86-64 Windows `--backend fast`）**:
   - Cranelift ISA 設定で `unwind_info = true` を有効化して COFF `.pdata` / `.xdata` を出力する。
   - `windows_abi` が呼ぶ 128-bit 乗除算ヘルパー（`__multi3`・`__divti3`・`__udivti3` 等）は x86-64 Windows では XMM またはポインタ渡し規約の違いがあるため、Clang が `wasm.ll` から生成する `.o` と Cranelift 側の呼び出しをテスト（`tests/fast_backend_ops.rs` の 128-bit 全演算）でビット単位照合する（規約が合わない演算はインライン展開または専用ラッパー関数で統一する）。

## 実装手順

1. **変更**: `src/llvm_split.rs`・`src/driver/units.rs`・`src/driver.rs`（Phase 1）。**内容**: Windows 向け IR の `llvm_split` 単体テスト（macOS 上で `windows_abi` + `with_codeview` 適用済み IR を分割するテスト）を追加し、Windows `--emit exe` の unit 分割を有効化する。**確認**: `cargo check --all-targets --target x86_64-pc-windows-msvc`・`aarch64-pc-windows-msvc`、T1 通過。
2. **変更**: `src/resident.rs`・`src/server.rs`・`tests/server.mjs`（Phase 2）。**内容**: Windows 向けの `FileStamp` とループバック＋トークン IPC 版 `serve` を実装し、`tests/server.mjs` の Windows スキップを解除する。**確認**: ローカル単体テスト＋Windows ターゲット型検査通過。
3. **変更**: `src/backend/`・`src/driver.rs`・`tests/fast_backend.mjs`（Phase 3）。**内容**: x86-64 Windows の `--backend fast` を有効化する。**確認**: COFF オブジェクト構造単体テスト通過。
4. **変更**: `.github/workflows/windows.yml`・`docs/language.md`・`Tsuzuri-Reference`・`docs/architecture.md`・`docs/benchmarks.md`・`README.md`・`_perfs/README.md`。**内容**: `windows.yml` に `codegen_units`・`server`・`fast_backend`（x64）のステップを追加し、PR に `ci:full` ラベル（または `windows.yml` `fast=true` ディスパッチ）で実機 CI が緑になるまで検証する。**確認**: `windows.yml` 全ジョブ緑、T2 文書検査通過。

## テスト計画

- `windows.yml`（`windows-2022` x64 および `windows-11-arm` ARM64）での実機 E2E 実行:
  - `node tests/codegen_units.mjs`（空白入りパス・`-g` PDB・`--trap-info`・1 モジュール編集時の 1 unit 再コンパイル）。
  - `node tests/server.mjs`（起動・`check`/`build` 一致・不正トークン拒否・`--status`・`--stop`・異常終了ロック解放）。
  - `node tests/fast_backend.mjs`（`windows-2022` x64 での `programs`・128-bit 演算・トラップ終了 `0xC000001D`、`windows-11-arm` での明確な `E2000` 診断）。

## ドキュメント

- `docs/language.md`・`README.md`・`Tsuzuri-Reference`（`docs/compiler/option.md`・`usage.md`）: `tsuzuri serve`・`TSUZURI_CODEGEN_UNITS`・`--backend fast` の「Windows 非対応」の制限記述を更新する（ARM64 Windows の `--backend fast` のみ未対応として明記）。
- `docs/architecture.md`: COFF unit 分割・Windows `serve` の認証モデル・x86-64 COFF `fast` バックエンドの不変条件を追記する。

## 受け入れ条件

- `windows.yml` の x64 / ARM64 両ランナーで `tests/codegen_units.mjs` と `tests/server.mjs` が通り、x64 ランナーで `tests/fast_backend.mjs` が通ること。
- Unix ホストの挙動・パフォーマンスに一切の退行がないこと。
- `tests/platforms.mjs`・`check-cli-docs.mjs`・`check-docs.mjs` を含む全 T1・T2・T3 ゲートが緑であること。

## 落とし穴

- **Windows のファイル削除ロック（`ERROR_SHARING_VIOLATION`）**: 実行中の `serve` バイナリや開いたままのソケット／ロックファイルは Windows では削除・上書きできない。`compiler_changed()` テストや一時ディレクトリ清掃でハンドルを確実に閉じてから削除すること。
- **`\\?\` プレフィックス**: `fs::canonicalize` の結果をそのまま `clang` / `lld-link` / `objects.rsp` に渡さないよう、必ず `cache::real_path` を通すこと（`.github/instructions/ci.instructions.md`）。

## 対象外

- ARM64 Windows での `--backend fast`（上流の `cranelift-object` が ARM64 COFF 再配置に対応した後に別途対応する）。
- MSVC `link.exe` の `/INCREMENTAL`（`.ilk`）利用（バンドルツールチェーンは `ld.lld` であり、unit キャッシュ＋`lld-link` で十分高速になるため不要）。

## 決定事項

- **D1（既定案）**: Windows の `serve` は外部クレートと `unsafe` を避けるため、`127.0.0.1:0` ループバック TCP ＋ `%LOCALAPPDATA%`（または `TSUZURI_SERVER_DIR`）内の 256-bit 認証トークンファイル ＋ `File::try_lock` で実装する（Unix は現行の Unix ドメインソケットを維持する）。
- **D2（既定案）**: Phase 1 → Phase 2 → Phase 3 の順に進め、万一 Phase 3 の x86-64 COFF ABI で Cranelift 側の制限が見つかった場合でも Phase 1・2 は独立して出荷できるようにする。

## 完了記録

- **最新仕様との整合確認**:
  - 起票後に Cranelift クレートがワークスペース分離（`crates/tsuzuri-fast-backend`）されていたため、Phase 3 は `crates/tsuzuri-fast-backend/src/{lib,target,abi,ops,lower,call,module}.rs` に対して実装した。また `PB11` の常駐 `std` テンプレート・`ResidentSnapshot` インメモリ増分再検査も Phase 2 の Windows `tsuzuri serve` 解禁と同時にそのまま有効化された。
- **実装内容（Phase 1–3）**:
  - **Phase 1（Windows codegen unit 分割解禁）**: `units::eligible` の `!platform.windows()` 制限を撤廃して Windows COFF 上の `TSUZURI_CODEGEN_UNITS=auto|split`（LLVM および Fast バックエンド双方）を有効化した。420 ユニット超のビルド時に `TemporaryDirectory::new` の `fs::canonicalize` 由来 `\\?\` プレフィックスが Clang 内部レスポンスファイル経由で `lld-link` を失敗させていた不具合を発見し、`cache::real_path` に統一して解消した。また `benchmarks/metrics.mjs` の `artifactFingerprint` に PE バイナリの `TimeDateStamp` 正規化を追加し、`scripts/toolchain/clang.rs` の `-c` 転送を複数 IR 入力対応へ拡張した。
  - **Phase 2（Windows `tsuzuri serve` と常駐インメモリ増分検査解禁）**: `src/resident.rs` の `FileStamp` に NTFS メタデータ（`file_size`, `creation_time`, `last_write_time`）を追加しつつ、タイムスタンプ復元ツールによる誤ヒットを防ぐため stat のみでファイル読取を省略する `STAMP_SHOWS_WRITES`（`SourceMemo` / `DigestMemo`）は Unix 限定のまま維持し、Windows では `ResidentState` によるコンパイラバイナリダイジェスト固定および内容ハッシュ検証を伴う `ResidentSnapshot`（PB11 の `std` 検査テンプレート凍結と増分再検査）を有効化した。`src/server.rs` と `src/main.rs` にて外部クレートおよび `unsafe` を一切追加せず、`127.0.0.1:0` ループバック TCP・`icacls` SDDL 検証による所有者限定ディレクトリ強制（共有ディレクトリの拒否）・トークン書込前の所有者限定 DACL 設定・OS CSPRNG 生成 256-bit トークン定数時間検証・`File::try_lock` 排他ロックによる Windows 常駐ビルドサーバーを実装した。
  - **Phase 3（x86-64 Windows COFF `--backend fast` 解禁）**: `crates/tsuzuri-fast-backend` において、① Cranelift `unwind_info = "true"` による `UnwindInfo::WindowsX64` からの `.xdata` および `IMAGE_REL_AMD64_ADDR32NB` 再配置付き `.pdata` セクション出力、② PE/COFF 仕様が要求する `IMAGE_COMDAT_SELECT_ANY` シンボルテーブル順序（`SectionSymbol` 直後に外部リーダーシンボル、続いて associative `.xdata`/`.pdata` 定義）、③ Win64 Clang compiler-rt の `XMM0`（`<2 x i64>`）戻り値規約に準拠した `i128` 除算・剰余ヘルパー（`__divti3`・`__udivti3`・`__modti3`・`__umodti3`）呼び出しを実装した。あわせて `.github/workflows/windows.yml` に `codegen_units`・`server`・`fast` 検証ジョブを追加した。
- **実測結果（Windows x86-64 Release バイナリ、基準コミット `b39e6318` との比較）**:
  - 合成 200 モジュール `check`: 単発 **760.5 ms** → Windows `tsuzuri serve` 経由 **124.1 ms**（**0.163 倍**、**6.13 倍高速化**）。
  - 合成 200 モジュール `build -O0 --no-cache`: `--backend llvm` **3,113.4 ms** → `--backend fast` **1,864.7 ms**（**0.599 倍**、**1.67 倍高速化**）。
- **検証**: Windows x86-64 実機上で `tests/codegen_units.mjs` 全 45 ケース、`src/server.rs` 単体テスト全 28 件、`tests/server.mjs` 全セクション（0〜12、3,000 件診断パイプ耐性・クライアント切断・コンパイラバイナリ更新検知を含む）、`tests/fast_backend.rs` 全 13 件、`tests/fast_backend_ops.rs` 全 948 ネイティブ演算＋980 WASM 演算、`tests/fast_backend.mjs`（default / inventory 178 件 / programs 99 件 `differ=0`）がすべて通過。

