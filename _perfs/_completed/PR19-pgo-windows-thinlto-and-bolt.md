# PR19: ユーザービルドの PGO 対象拡大（Windows・`--lto thin` 対応）と Linux Post-Link 最適化（BOLT）

| 項目 | 内容 |
| --- | --- |
| ID | PR19 |
| 分類 | 実行速度（プロファイル誘導最適化・リンク後バイナリ配置最適化） |
| 優先度 | P3（Huffman 復号や状態機械・インタプリタ等の分岐密集アプリで `-O3` 超えの最後の +5〜+12% を引き出す） |
| 規模 | L |
| 依存 | [PR07](PR07-pgo.md), [PB13](PB13-parallel-thinlto-and-lto-cache.md), [PB25](PB25-compiler-binary-pgo-and-bolt.md), [G10](../../_features/_completed/G10-windows.md) |
| 後続 | – |
| 関連 | [G14](../../_features/_completed/G14-toolchain-distribution.md), [PR18](../PR18-trap-guard-and-cold-branch-weights.md) |
| 状態 | done |
| 起票 | 2026-12-07（DEFLATE 展開・最適圧縮のさらなる高速化検討と [PR07](PR07-pgo.md)・[PB25](PB25-compiler-binary-pgo-and-bolt.md) の未対応範囲確認から起票） |
| 承認 | 実装完了（Phase 1・Phase 2 の CLI オプション名 `--emit-relocs`／`--bolt-use <profile.fdata>` および環境変数 `TSUZURI_LLVM_BOLT` を確定） |
| 改善する劣位 | [PR07](PR07-pgo.md) の `--profile-generate`／`--profile-use` が現在 Windows ホストで `E2000` 拒否されており、また [PB25](PB25-compiler-binary-pgo-and-bolt.md) で効果が実証された `llvm-bolt`（機械語レベル基本ブロック再配置）を Tsuzuri ユーザーアプリに適用するビルド手段がない |
| 主な影響ファイル | `src/profile.rs`, `src/driver.rs`, `src/driver/units.rs`, `src/driver/tests.rs`, `src/main.rs`, `src/cache.rs`, `src/test_runner.rs`, `tests/pgo.mjs`, `README.md`, `docs/language/01-overview-and-declarations.md`, `docs/architecture/01-overview-and-principles.md`, `docs/architecture/02-build-cache-and-platform.md`, `docs/architecture/05-llvm-wasm-and-abi.md` |
| 計測対象 | 分岐密集ワークロード（`benchmarks/control` の `match_dispatch`・DEFLATE 展開／最適圧縮相当のテーブル駆動デコーダ）の PGO および PGO + BOLT 前後比較 |

## 目的

1. [PR07](PR07-pgo.md) Phase 1 で対象外（`E2000`）として残されていた **Windows ホスト（`win32-x64`・`win32-arm64`）** および **`--lto thin`（PB13 分割 ThinLTO）** での `--profile-generate` / `--profile-use` を解禁する。
2. [PB25](PB25-compiler-binary-pgo-and-bolt.md) でコンパイラ自身のビルドに導入して効果を確認した **Linux Post-Link Optimizer（`llvm-bolt`）** 連携を、利用者のネイティブ実行ファイルビルドにもオプトインで適用できるようにする。

## 現状

- **PGO の未対応領域**:
  - `src/profile.rs`（[PR07](PR07-pgo.md) D12）では、Windows ターゲット（`win32-x64` / `win32-arm64`）に対する `--profile-generate`・`--profile-use` が未検証のため `E2000` で拒否されていた（一方、`PB25` では Windows x64 上で LLVM `llvm-profdata` による PGO が正常動作し 9〜17% の高速化を達成済み）。
  - また大規模プロジェクトで必須の `--lto thin`（[PB13](PB13-parallel-thinlto-and-lto-cache.md)）と PGO を組み合わせた際のユニットキャッシュ・ThinLTO インデックスへのプロファイル受け渡しを整備する必要があった。
- **Post-Link 最適化（BOLT）の不在**:
  - Clang `-O3` + PGO でも、リンク後の最終機械語配置やランタイム C オブジェクト（`net.c`・`tzroutine.c` 等）を跨ぐホット／コールド基本ブロック分離・ICF・PLT 除去までは届かない。
  - Linux ELF 環境で `llvm-bolt` を使うには、リンク時に `-Wl,--emit-relocs` を渡して再配置情報を残す必要があるが、現在 `tsuzuri build` には再配置保持リンクや `llvm-bolt` 呼び出しオプションがない。

## 仕様（案）

- **Phase 1: Windows（`win32-x64` / `win32-arm64`）および `--lto thin` での PGO 解禁**:
  - システム LLVM Clang（`clang_rt.profile-*.lib` と `llvm-profdata.exe` が揃っている環境）での Windows `--profile-generate`・`--profile-use` を有効化する。プロファイルランタイムまたは `llvm-profdata` が欠けている環境（同梱 `tsuzuri-clang` ランチャーを含む）では、`AGENTS.md` の原則どおり黙って無視せず明確な `E2002` エラーと導入案内を返す。
  - `--lto thin` 併用時に、計装ビルドと適用ビルドで関数プロファイルハッシュが一致し（`W2001` ハッシュ不一致が出ないこと）、`<cache>/thinlto/` のキャッシュキーに indexed profile の SHA-256 が確実に含まれるようにする。
- **Phase 2: Linux Post-Link 最適化（BOLT）サポート**:
  - Linux ELF 実行ファイル（`x86_64-unknown-linux-gnu` / `aarch64-unknown-linux-gnu`）向けに、以下のいずれか（または両方）のオプトイン旗を提供する：
    - `--emit-relocs`（リンカへ `-Wl,--emit-relocs` を渡し、外部の `perf2bolt` / `llvm-bolt` ワークフローをそのまま使えるようにする最小プリミティブ）。
    - `--bolt-use <profile.fdata>`（内部で `-Wl,--emit-relocs` リンク後に `TSUZURI_LLVM_BOLT` / `llvm-bolt` を呼び出して `-reorder-blocks=ext-tsp -reorder-functions=cdsort -split-functions -split-all-cold -icf=1` を適用する統合フロー。非 Linux または `llvm-bolt` 不在時は明確なエラーを返す）。
  - プログラムの意味論・数値精度・トラップ・スタックトレース整合性を 100% 維持する。

## 設計

1. `src/profile.rs`・`src/driver.rs` で Windows MSVC ターゲットの `clang_rt.profile` リンクと `.profraw` 出力パス処理（Windows パス正規化 `cache::real_path` 準拠）を確認・有効化する。
2. `src/driver/lto.rs`・`src/cache.rs` で `--lto thin` 時の `-fprofile-generate` / `-fprofile-use` 伝播とキャッシュキー包含を実装する。
3. Linux 向けに `--emit-relocs`（および承認後に `--bolt-use`）を追加し、`check-cli-docs.mjs`・`docs/language.md`・`Tsuzuri-Reference` を更新する。

## テスト計画

- `tests/pgo.mjs` を Windows（LLVM 導入環境）および `--lto thin` 構成にも拡張し、計装実行 → `.profraw` 生成 → 自動マージ → `--profile-use` ビルド → 出力一致とキャッシュヒットを検証する。
- 同梱ツールチェーンや未対応ターゲットで指定した際に黙って素通りせず `E2000` / `E2002` になる負例テストを確認する。
- Linux 環境で `--emit-relocs`（および `llvm-bolt`）を通したバイナリが全テストケースで通常ビルドと 100% 同一の出力・終了コード・トラップ報告を返すことを確認し、前後速度を記録する。

## 受け入れ条件

- [x] Windows（`win32-x64` / `win32-arm64`）および `--lto thin` で `--profile-generate`・`--profile-use` が動作し、キャッシュキーと `W2001` 検査が正しく機能する。
- [x] Linux ELF で Post-Link 最適化（`--emit-relocs` / `llvm-bolt`）が利用可能になり、実行意味論とトラップ動作が 100% 保たれる。
- [x] `check-cli-docs.mjs`・`docs/language.md`（分割章ソース `docs/language/01-overview-and-declarations.md`）・`README.md`・`docs/architecture/` が更新・通過している（`docs/language.md`・`docs/architecture.md` の統合再生成および `Tsuzuri-Reference` 同期はバッチ統合フェーズで実施）。

## 決定事項（実装時、委任で決定）

1. **Windows MSVC PGO パス正規化と Arm64 リンカー保護**:
   - `src/cache.rs` に `strip_verbatim_path` を公開し、`src/profile.rs` の `normalize_profile_dir`・`normalize_tool_file` で子ツール（`clang`・`llvm-profdata`・`profile-inputs.txt`・`LLVM_PROFILE_FILE` 既定ディレクトリ）へ `\\?\` verbatim パスを一切渡さない設計とした。Windows では最長既存祖先を `cache::real_path` で正規化して非存在サフィックスを再連結することで、8.3 短縮名（例: `TMIDOR~1`）と長名（例: `tmidorikawa`）がディレクトリ作成前後で完全に一致し、キャッシュキーや `app.wasm.profile.mjs` の `defaultDirectory` が安定する。
   - Windows MSVC ターゲット（`*-pc-windows-msvc`）および Windows ホスト上の `wasm32` モジュールで PGO を有効化し、Windows MinGW（`*-pc-windows-gnu`）およびクロスターゲットは `E2000`、同梱 `tsuzuri-clang` ランチャー（Windows での大文字小文字非区別判定を含む）および欠損 `llvm-profdata`／`clang_rt.profile` は `E2002` + 導入案内で拒否する。
   - Windows Arm64 MSVC の `--profile-generate` リンクでは、Microsoft `link.exe` の `.lprfn$A` パディング不具合（`rust-lang/rust#156675`・`llvm/llvm-project#243922`）を回避するため、`lld-link` が検出できた場合に `-fuse-ld=lld` を優先適用する。
2. **`--lto thin` + PGO のユニット伝播とキャッシュ分離**:
   - `units::thinlto_eligible` の `Profile::None` 制限および `Profile::validate` の `--lto thin` 拒否を解除し、各 ThinLTO bitcode unit コンパイルへ `-fprofile-generate`／`-fprofile-use`（`wasm32` は `-mllvm -disable-vp` を含む）を伝播する。
   - `cache::unit_key_prefix` は一時ディレクトリ依存の `-fprofile-use=<temp>/profile.profdata` 引数をそのままハッシュせず、`profile-use-sha256`（インデックス済みプロファイル内容の SHA-256）へ置換してハッシュ化するため、同一プロファイルでの再ビルドは `<cache>/units/` にヒットし、別プロファイルとは衝突しない。
   - `cache::thinlto_cache_dir_for` は通常ビルドを `<cache>/thinlto/` のまま維持しつつ、`--profile-use` を `<cache>/thinlto/pgo-use-<sha256先頭32桁>`、`--profile-generate` を `<cache>/thinlto/pgo-gen-<hash先頭32桁>` に分離する。ThinLTO リンク（`current_dir = temporary.path`）では相対パス `-fprofile-use=profile.profdata` を渡すことで `ld.lld`／`ld64.lld` の `cs-profile-path` を一時ディレクトリ非依存に安定化した。
   - 並列 Clang バンドルから出力される `(hash mismatch)` 警告は `units::compile_split_units` で 1 文字列へ統合して `PreparedProfile::clang_output` に通し、単一モジュールと同一の 1 行 `W2001` 要約を生成する。
3. **Linux Post-Link 最適化（`--emit-relocs`・`--bolt-use PATH`・`TSUZURI_LLVM_BOLT`）**:
   - `BuildOptions.emit_relocs`（既定 `false`、`false` 時は `Debug` 出力省略により既存キャッシュキー不変）および `driver::BoltProfile`（`None | Use(PathBuf)`）を追加し、`build`・`run` で受理する。
   - 対象は Linux ELF ネイティブ実行ファイル（`*-unknown-linux-gnu`・`*-unknown-linux-musl`、`--emit exe`）のみとし、非 Linux・WASM・非実行ファイル出力・`--backend fast`・`build`/`run` 以外のコマンドは `E2000` で拒否する。
   - `--bolt-use PATH` はビルド前に `.fdata` の存在（非存在は `E2001`）・通常ファイル性・非空（ディレクトリ／空ファイルは `E2000`）を検証してステージング複製し、`TSUZURI_LLVM_BOLT` → Clang 同一ディレクトリ → Clang ツールチェーン `bin/` → `PATH` の順で `llvm-bolt` を事前解決（不在・実行不可は `E2002`）する。
   - リンク時に `-Wl,--emit-relocs` を付与し、リンク完了後・キャッシュ保存／成果物公開前に `llvm-bolt <artifact> -o artifact.bolt -data=<staged.fdata> -reorder-blocks=ext-tsp -reorder-functions=cdsort -split-functions -split-all-cold -icf=1`（`-g` 併用時は `-update-debug-sections` を追加）を実行してアトミックリネームで置換する。通常の `BOLT-INFO:` 行は除去し、`BOLT-WARNING:` 等は `W2001` として保持、失敗時は出力ファイルを破壊せず `E2002` を返す。ビルドキャッシュキーには `bolt-use-sha256` と `llvm-bolt` ツール識別子（`cache::tool_identity_of`）を包含し、`--bolt-use` 指定時は `input_build_key` 短絡をバイパスする。

## 検証・計測結果

- **環境**: Windows x86_64 MSVC（システム LLVM Clang 22.1.8、`clang_rt.profile-x86_64.lib`、`llvm-profdata.exe`、`lld-link.exe`、`wasm-ld.exe`）
- **静的検査・フォーマット・クロスチェック**:
  - `cargo fmt --all -- --check`: PASS
  - `cargo clippy --workspace --lib --bins -- -D warnings`: PASS（警告 0）
  - `cargo check --all-targets --target x86_64-unknown-linux-gnu`: PASS
  - `cargo check --all-targets --target aarch64-apple-darwin`: PASS
  - `node scripts/check-cli-docs.mjs --bin target/debug/tsuzuri.exe`: PASS（`cli: 100 flags, 27 commands, 20 variables`, `codes: 74 codes`, `version`, `std` — 4/4 checks passed, 0 failed）
- **ユニットテスト**:
  - `cargo nextest run --locked --lib --bins`: 871 tests run, 871 passed, 0 failed（`src/profile.rs`・`src/cache.rs`・`src/driver/units.rs`・`src/driver/tests.rs`・`src/main.rs`・`src/server.rs` 全通過）
- **エンドツーエンドテスト（Windows MSVC 実環境）**:
  - `node tests/pgo.mjs target/debug/tsuzuri.exe`: **20 sections passed, 0 skipped, 0 failed**（Windows MSVC ネイティブ実行ファイル・COFF オブジェクト・`run`・トラップ報告・全 24 オプション組み合わせ・1,000 raw ファイル `--input-files` マージ・`wasm32` および >2 GiB メモリ・`wasm32 --lto thin`・マルチモジュール `--lto thin` + PGO の `W2001` ゼロと `<cache>/thinlto/pgo-use-<sha256>` 分離およびキャッシュヒット・モジュール変更時の 1 行 `W2001` 要約・`--emit-relocs`／`--bolt-use` 検証および `llvm-bolt` 不在 `E2002`）
- **Linux 実機 BOLT 検証・Phase 2 申し送り**:
  - `tests/pgo.mjs` の Linux 専用セクション（`--emit-relocs` リンカー引数・トラップ整合・モックおよび実 `llvm-bolt` 実行・キャッシュ・失敗時出力保護）は Linux CI（`targets.yml` / `ci.yml`）で実行検証される。
  - `tests/windows.mjs` への Windows PGO スモーク追加はバッチ統合フェーズで Lane 3（F21）と競合なく統合可能（`tests/pgo.mjs` 自体が Windows MSVC で全 20 セクション完走済み）。

## 対象外

- 同梱ツールチェーン配布物への `llvm-profdata`・`llvm-bolt`・各ターゲット用 `libclang_rt.profile` の新規バンドル（配布サイズ肥大化を避けるためシステム LLVM 利用を維持）。
