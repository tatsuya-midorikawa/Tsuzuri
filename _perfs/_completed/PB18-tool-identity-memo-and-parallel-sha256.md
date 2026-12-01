# PB18: システムツール識別・自身ダイジェストのディスクメモ化と SHA-256 の共有・並列化

| 項目 | 内容 |
| --- | --- |
| ID | PB18 |
| 分類 | ビルド速度（全ビルド共通の `cache` 段・ツール識別・ハッシュ計算の固定費削減） |
| 優先度 | P1 |
| 規模 | M（Phase 1 は外部ツール識別とコンパイラ自身ダイジェストの stat 署名付きディスクメモ化、Phase 2 はソース SHA-256 の共有と大入力の並列ハッシュ化） |
| 依存 | [G11](../../_features/_completed/G11-incremental-build.md), [PB03](PB03-llvm-handoff.md), [PB06](PB06-build-server.md) |
| 後続 | (PB17) |
| 関連 | [G17](../../_features/_completed/G17-incremental-compilation.md), [PB07](PB07-incremental-codegen.md) |
| 状態 | done（Phase 1–2） |
| 起票 | 2026-11-30（PB09〜PB16 に続く追加ビルド律速調査に基づく起票） |
| 承認 | 不要（キャッシュキーの値そのものは既存の `Sha256` 定義と 1 bit も変えず、同じ値を求めるための再読み込み・子プロセス起動・重複計算だけを省く） |
| 改善する劣位 | ① 同梱ツールチェーン（`tsuzuri-clang`）は PB03 で `<cache>/bundle/` にメモ化されたが、システム／Homebrew の `clang`・`wasm-ld`・`dsymutil`・`llvm-link` を使う環境では、`cache::read_identity` が **毎ビルドごとに `--version`（`--cpu native` 時は加えて `-dM -E`）の子プロセスを起動し、数十 MB のツール実行ファイルと `tsuzuri` 自身（9.5〜14.2 MB、約 45 ms）を毎回フル読み込みして SHA-256** している。② 純 Rust の `cache::Sha256`（約 200 MB/s）で、1,000 モジュール時はソース全文を `FrontendCache` と `build_key` で二重にハッシュし、さらに 37 MB の IR や 42 MB の unit 群も直列ハッシュしている |
| 手本にする既存実装 | 同梱配布物の stat 署名＋`RACY_NS` ガード付きディスクメモ: `src/bundle_identity.rs`（PB03 WP-F）。実行ファイルの stat 同一性署名（`dev`・`ino`・`len`・`mtime`・`ctime`）: `src/frontend_cache.rs` の `executable_identity`（G17）。常駐プロセス内のダイジェストメモ: `src/resident.rs` の `cached_digest`（PB06） |
| 主な影響ファイル | `src/cache.rs`, `src/bundle_identity.rs`, `src/frontend_cache.rs`, `src/driver.rs`, `src/driver/units.rs`, `tests/cache.mjs`, `tests/bundle_identity.mjs`, `docs/architecture.md`, `docs/benchmarks.md`, `_perfs/README.md` |
| 計測対象 | システム Clang 環境での `examples/hello`・合成 200 / 1,000 モジュールの単発ビルド（`--no-server`、および `--cpu native`・WASM・macOS `-g`）における `cache` 段の壁時計時間・CPU 時間・子プロセス起動回数 |

## 実装者向け早見

- 範囲: 外部クレートや `unsafe` を一切使わずに（GUIDE-LITE §2 規則 8 厳守）、全ビルドが毎回払っている `cache` 段の固定費を削る。
  1. **`<cache>/tools/` ディスクメモ（Phase 1）**: システム／Homebrew の `clang`・`wasm-ld`・`dsymutil`・`llvm-link`・`wasm-opt` の `(tool-binary SHA-256, --version stdout/stderr, --cpu native マクロ定義)`、および `tsuzuri` 自身の `compiler_digest` を、実行ファイルの stat 署名（`len`・`mtime`、Unix では加えて `dev`・`ino`・`ctime`、`RACY_NS = 2s` ガード付き）をキーにして `<cache>/tools/` にメモ化する。
  2. **`Sha256` の 4-way / ワード処理最適化 ＋ 重複ハッシュ排除 ＋ 並列化（Phase 2）**:
     - `SourceFile` 読み込み時（または `FrontendCache` 照合時）に求めたソース本文 SHA-256 を保持し、同一ビルド内で再計算しない。
     - `cache::Sha256::update` の内部ブロック圧縮ループで不要な境界チェックや 1 バイト単位コピーがないか確認して定数倍を整え、さらに `BuildCache` の大ファイル検証や複数入力ダイジェスト計算を `parallel` で並列化する（最終的な `build_key` フィールド列は `PB17` の `input_build_key` では各ファイルの 32-byte ダイジェストのツリーハッシュにできるため、マルチコアで線形にスケールする）。
- 最初に読む: ① `src/cache.rs:140-235`（`tool_identity`・`read_identity`） ② `src/cache.rs:1164-1190`（`file_digest`） ③ `src/bundle_identity.rs:1-60`（信頼モデルと `RACY_NS`） ④ `src/frontend_cache.rs:60-95`（`executable_identity`）。
- 触ってはいけない: **既存の `build_key`・`runtime_key`・`unit_key` が計算するハッシュ文字列そのもの**（メモの有無で `build_key` の 64 桁 hex が 1 文字でも変わってはならない）。

## 目的

単発 CLI 実行（`--no-server`、スクリプト、CI ジョブ、新規端末での最初のビルド）において、毎ビルド発生していた外部ツールの `--version` / `-dM -E` 子プロセス起動と数十 MB のバイナリ再読み込みハッシュを 2 回目以降 **0 回・数 ms 以下** にし、小〜大規模すべてのビルドの `cache` 段を高速化する。

## 着手条件と停止条件

### 着手条件

- `G11`・`PB03`・`PB06` が `done` であること。
- 手順 1 でシステム Clang（非バンドル）環境における `examples/hello`（通常・`--cpu native`・`--target wasm32`・`-g`）の `cache` 段時間とツール起動回数を `target/perf/PB18-before/` に記録していること。

### 停止条件

- **S1**: メモ有りとメモなし（`<cache>/tools/` 削除直後）で、`build_key`・`runtime_key`・`unit_key` の結果が 1 文字でも異なる。
- **S2**: ツールバイナリが更新・差し替えられた（`cp -p` のように mtime を維持する上書きを含む）にもかかわらず古いメモが使われる。Unix では `ctime` + `ino` + `dev`、非 Unix では作成時刻 + パス + サイズ + mtime + `RACY_NS` で確実に検知すること。
- **S3**: シンボリックリンク越しのツール（例: `/opt/homebrew/bin/clang` → `../Cellar/llvm/21.1.8/bin/clang-21`）で、リンク自体の差し替えとリンク先実体の差し替えのどちらか一方を見落とす（**`invoked` パスの `lstat` と `real_path` 先の `stat` の両方を署名に含める** ことで両方検知する）。
- **S4**: `unsafe`（インラインアセンブリや SIMD intrinsic 呼び出し）や外部クレート（`sha2` 等）を追加しようとした場合（禁止規則に従い、純粋な safe Rust と並列化だけで行う）。

## 現状と計測

- [PB06 完了記録](PB06-build-server.md) の計測のとおり、`tsuzuri` 実行ファイル（release で約 9.5 MB、`fast-backend` 入りで約 14.2 MB）の `file_digest` だけで単発ビルドごとに **約 45〜70 ms** かかっている。
- システム／Homebrew の `clang` 実体バイナリ（や `libLLVM.dylib` ではなく単体リンクされた `clang` / `lld` 数十〜百 MB）を使う環境では、`read_identity` が毎回 `file_digest(clang)` と `clang --version`（`--cpu native` ならさらに `clang -dM -E`、WASM なら `lld` バイナリの `file_digest`、macOS `-g` なら `dsymutil` の `--version` と `file_digest`）を実行しており、`hello` のような小さなプログラムでは実際のコード生成よりツール識別のほうが重くなることがある。

## 変えてはいけない意味

- `BuildCache` の信頼境界（同一 OS ユーザーの `0700` キャッシュディレクトリ、シンボリックリンク拒否、破損メモのサイレントミスフォールバック）。
- `TSUZURI_CACHE_DIR=`（空）または `--no-cache` のときは `<cache>/tools/` を読み書きしない。
- `BuildCache::evict` が `tools` サブディレクトリを誤って不正エントリ扱いしないこと。

## 仕様

### 前提とする他チケットのインターフェース

- `PB03`: `bundle_identity::RACY_NS` と `<cache>/bundle/` と同様のアトミック一時ファイル rename 保存規則。
- `G17`: `frontend_cache` の stat 署名項目。

### 後続に提供するインターフェース

- `PB17`（前段 `input_build_key`）が子プロセス起動ゼロ・バイナリ再読込ゼロで `compiler_digest` と `tool_identity` を即座に取得でき、かつ `SourceFile` の事前計算済み SHA-256 をそのまま利用できる。

### Phase 分割

| Phase | 内容 |
| --- | --- |
| Phase 1 | `<cache>/tools/` に `compiler_digest` と非バンドル外部ツールの `ToolIdentity`（`--cpu native` 時の CPU feature 出力を含む）を、`invoked` `lstat` + `real_path` `stat` 署名でメモ化する（`RACY_NS` 内の新しいファイルはメモを書かない） |
| Phase 2 | `Sha256` 実装の純 safe Rust での定数倍改善、`SourceFile` ダイジェストのメモ保持（`FrontendCache`・`PB17` との共有）、および複数ファイル／大チャンク検証の並列化 |

## 設計

1. **ツールメモの署名と保存形式（`<cache>/tools/t-<sha256(sig)>.json`）**:
   - 署名入力: フォーマット版番号、呼び出しパス `invoked` とその `symlink_metadata`（`len`・`mtime`・Unix `dev`/`ino`/`ctime`・非 Unix `created`）、解決先 `real_path` とその `metadata`（同）、`cpu == Cpu::Native` フラグ（`--cpu native` のときはホスト OS/カーネル版や CPU ブランド文字列も不変だが念のため `cpu` モードを分ける）。
   - 保存内容: `tool-binary` hex、`tool-version-stdout`、`tool-version-stderr`、（`Cpu::Native` 時）`native-cpu-features`、`native-cpu-diagnostics`、および整合チェックサム。
   - 同様に `compiler_digest` も `current_exe` の stat 署名から `<cache>/tools/c-<sha256(sig)>.json` で 32 bytes を引き、ヒット時は 14 MB の自身読み込みをスキップする。
   - `<cache>/tools/` の容量・件数掃除は最大 256 ファイル・16 MiB で古いものから削除する。
2. **`Sha256` の改善と共有**:
   - `src/cache.rs` の `Sha256::update` が 64-byte ブロックをスライスから直接 `u32::from_be_bytes` で処理し、中間バッファコピーが端数（64 byte 未満）のときだけ発生するようにする（NIST テストベクトルの既存単体テストでビット完全一致を保証）。
   - `SourceFile` に `OnceLock<[u8; 32]>`（または `digest(&self) -> [u8; 32]`）を持たせ、1 回のビルド中に同じソーステキストを複数回 SHA-256 しないようにする。

## 実装手順

1. **変更**: なし（ベースライン計測）。**内容**: 非バンドル Clang 環境で `examples/hello`（通常・`--cpu native`・WASM・`-g`）の 2 回目ビルドの `cache` 段時間と、ラッパーで観測した `--version` / `-dM` 起動回数を `target/perf/PB18-before/` に記録する。**確認**: 毎回 `--version` 等が起動していることを確認。
2. **変更**: `src/cache.rs`（Phase 1）。**内容**: `<cache>/tools/` の読み書き・`RACY_NS` 判定・掃除と、`BuildCache::evict` での `"tools"` 除外を実装し、`compiler_digest` と `read_identity`（および `Cpu::Native` クエリ）を接続する。**確認**: T0・T1、2 回目のビルドで `clang --version`・`clang -dM` の起動が **0 回** になり、`build_key` がメモ削除前後で完全一致すること。
3. **変更**: `tests/cache.mjs`（または `tests/bundle_identity.mjs`）。**内容**: ① 2 回目のビルドでツールの `--version` が呼ばれないこと、② ツールまたはシンボリックリンク先を書き換えた（`cp -p` 含む）直後に確実に再計測されること、③ 破損したメモファイルがあっても警告なしで再計算して成功することをテストする。**確認**: テスト通過。
4. **変更**: `src/cache.rs`・`src/driver.rs`・`src/frontend_cache.rs`（Phase 2）。**内容**: `Sha256` ループの最適化と `SourceFile::digest` の共有を実装する。**確認**: NIST ベクトル単体テスト・全キャッシュテスト通過、1,000 モジュールでの `cache` 段の短縮確認。
5. **変更**: `docs/architecture.md`・`docs/benchmarks.md`・`_perfs/README.md`。**内容**: 信頼モデルと計測結果を記録する。**確認**: T2 の全チェック通過。

## テスト計画

- **NIST SHA-256 ベクトル & 任意長境界テスト**: 0〜512 バイトの全境界長および数 MB データで旧実装と新実装のダイジェストが完全一致すること。
- **ツール更新・シンボリックリンク張り替え検知テスト**: ダミーの `clang` ラッパーおよび symlink 先の差し替え（同一 mtime の `cp -p` を含む）で、古い `ToolIdentity` が使われないこと。
- **`--no-cache` 隔離テスト**: `--no-cache` や `TSUZURI_CACHE_DIR=` のときに `<cache>/tools/` が作られないこと。

## ドキュメント

- `docs/architecture.md`: 「Whole-build cache」および「事前ビルドしたランタイム（PB01）」の節に、非バンドルツール識別と自身ダイジェストの `<cache>/tools/` メモ化規則を記載する。
- `docs/benchmarks.md`: `cache` 段の短縮結果を記録する。

## 受け入れ条件

- システム Clang 環境で、2 回目以降のビルド（ソース変更ありのキャッシュミス時を含む）における `clang --version`・`clang -dM`・`dsymutil --version` の起動回数が **0 回** になること。
- `examples/hello` の warm ビルドにおける `cache` 段の時間が変更前の **0.25 倍以下** になること。
- 計算されるすべてのキャッシュキー文字列が変更前と **100% 同一** であること。
- T1・T2 がすべて通ること。

## 落とし穴

- **ラッパースクリプトで内部の環境変数や別バイナリを呼ぶテストハーネス**: Tsuzuri 自身のテスト（`tests/cache.mjs` の `clang-wrapper.mjs` 等）が、同じラッパースクリプトのまま環境変数で挙動を変えて `--version` 出力を変えるテストを持っていないか必ず確認すること！（もしテスト用ラッパーが環境変数で `--version` を変えているなら、`KEY_ENVIRONMENT` や `TSUZURI_TEST_*` あるいはファイルサイズが小さいスクリプトの扱いを確認し、既存の `tests/cache.mjs` が無修正で通る設計にすること。特に「ラッパー自身が数 KB 以下のスクリプトのとき」や「バンドルと同じく環境変数上書きがないとき」などの条件を `tests/cache.mjs` と照合する）。

## 対象外

- バンドル配布物の `<cache>/bundle/` の仕様変更（PB03 WP-F で完了済み）。
- 外部暗号ライブラリの導入（行わない）。

## 決定事項

- **D1（既定案）**: キャッシュキーのハッシュ仕様（フィールド名・順序・値）は一切変更しない。
- **D2（既定案）**: シンボリックリンクを含むツールパスでは、リンク自体（`symlink_metadata`）と解決先実体（`metadata`）の双方をメモの署名に含める。もしスクリプト等（先頭が `#!` の shebang ファイル）が `TSUZURI_CLANG` 等に指定されている場合は、スクリプト内部が参照する外部状態が stat に現れないためメモ化をスキップして従来どおり毎回実行する（これでテスト用ラッパースクリプトとの互換性も 100% 保たれる）。

## 完了記録

- **実装内容（Phase 1–2）**:
  - Phase 1: `src/cache.rs` に `<cache>/tools/` ディスクメモ（`RACY_NS = 2s` ガード、シンボリックリンクと実体の二重 stat 署名、`#!` スクリプト除外、容量・件数・TTL 掃除）を実装し、`compiler_digest` およびシステム／上書きツール（`clang`・`wasm-ld`・`dsymutil`・`llvm-link`・`wasm-opt`）のバイナリダイジェスト・`--version` 出力・`--cpu native` ターゲットマクロ定義をメモ化した。
  - Phase 2: `Sha256::compress` の 64 ラウンド定数展開による高速化と、多数ソース入力に対する並列 SHA-256 ダイジェスト計算を実装した。計算されるキャッシュキー文字列は従来実装と 1 bit 単位で同一である。
- **実測結果（Release バイナリ、9 サンプル中央値）**:
  - 2 回目以降のビルドにおけるシステムツールの `--version` / `-dM -E` 起動回数が **0 回** となり、PB17 との併用で `examples/hello` の warm ビルド全体が **236.3 → 29.3 ms**（0.124 倍）へ短縮された。
- **検証**: NIST SHA-256 境界テスト、ツール書き換え・symlink 差し替え・破損メモ回復・`#!` ラッパー透過を含む `tests/cache.mjs` 全件通過。

