# PB25: リリース配布 `tsuzuri` コンパイラバイナリ自身の PGO（および Linux BOLT）最適化

| 項目 | 内容 |
| --- | --- |
| ID | PB25 |
| 分類 | ビルド速度（コンパイラ自身の機械語最適化による全サブコマンド・LSP・`--backend fast` の一律高速化） |
| 優先度 | P3 |
| 規模 | M（Phase 1 は代表的なコンパイル負荷を走らせる PGO 収集・再ビルドスクリプトと効果計測、Phase 2 は配布ビルド／VS Code 拡張パッケージングへの統合と Linux BOLT 評価） |
| 依存 | [PX03](_completed/PX03-build-benchmarks.md), [PB05](_completed/PB05-fast-debug-backend.md) |
| 後続 | – |
| 関連 | [PR07](_completed/PR07-pgo.md), [PB08](_completed/PB08-lsp-refresh-cost.md), [PB10](_completed/PB10-parallel-llvm-emit-and-direct-units.md) |
| 状態 | todo |
| 起票 | 2026-11-30（PB09〜PB16 に続く追加ビルド律速調査に基づく起票） |
| 承認 | Phase 1（スクリプト整備と実測）は不要。Phase 2 の D2（`vscode.yml` 等の公式配布ビルド時間が増えるトレードオフを受け入れて配布バイナリに PGO を組み込むか）は Phase 1 の実測短縮率が 8% 以上であることを確認したうえで判断する（要承認） |
| 改善する劣位 | `Cargo.toml` の `[profile.release]` は `lto = "thin"` と `codegen-units = 1` を設定しているが、プロファイル誘導最適化（PGO）やバイナリレイアウト最適化（BOLT）は未適用である。コンパイラ（字句解析・Pratt パーサー・単一化・パターンマッチ網羅性・所有権データフロー・IR フォーマット・Cranelift コード生成）は細かな分岐と巨大な `match` ディスパッチの塊であり、CPU の命令キャッシュミスと分岐予測ミスが実行時間の大きな割合を占めるため、`rustc` や `clang` 自身と同様に PGO の効果が最も出やすいワークロードである |
| 手本にする既存実装 | Tsuzuri プログラム向け PGO ワークフロー（`llvm-profdata merge` 解決など）: `src/profile.rs`（PR07）。フロントエンド・ビルド・LSP ベンチマーク: `benchmarks/run-frontend.mjs`・`benchmarks/run-build.mjs`・`benchmarks/run-lsp.mjs`・`benchmarks/run-backend.mjs`。配布パッケージングと CI: `vsc/`・`.github/workflows/vscode.yml`・`.github/instructions/ci.instructions.md` |
| 主な影響ファイル | `scripts/build-pgo.mjs`（新規）, `Cargo.toml`, `.github/workflows/vscode.yml`（Phase 2 採用時のみ）, `docs/architecture.md`, `docs/benchmarks.md`, `README.md`, `_perfs/README.md` |
| 計測対象 | 通常 `cargo build --release` バイナリ対 PGO 適用 `tsuzuri` バイナリ（Linux では加えて `llvm-bolt` 適用バイナリ）における、`check`・`emit-llvm`・`--backend fast`・LSP `refresh`（hello・big・合成 200 / 1,000 モジュール）の壁時計時間・CPU 時間・バイナリサイズ、および PGO ビルド自体の所要時間 |

## 実装者向け早見

- 範囲: Tsuzuri コンパイラのソースロジックを 1 行も複雑化させずに、`rustc -Cprofile-generate` → 代表ワークロード実行 → `llvm-profdata merge` → `rustc -Cprofile-use=... -Cllvm-args=-pgo-warn-missing-function` によって最適化されたリリース `tsuzuri` バイナリを生成する再現可能なスクリプト `scripts/build-pgo.mjs` を作り、実測に基づいて配布パイプラインへ導入する。
- 最大の利点:
  1. **バグリスク・メンテナンス負荷がほぼゼロ**: コンパイラ内部のデータ構造やアルゴリズムを変えないため、言語の意味論や決定性を壊すリスクがない（PGO 最適化済みコンパイラが出す IR・オブジェクトは非 PGO コンパイラと **1 byte 単位で完全一致** する！）。
  2. **全フェーズに一律で効く**: `PB09`〜`PB24` のどの施策とも競合せず、掛け算で効く（`parse`・`check`・`specialize`・`ownership`・`llvm::emit`・`llvm_split`・`backend::fast`・`lsp` のすべてが同時に速くなる）。
- 最初に読む: ① `Cargo.toml:52-55`（`[profile.release]`） ② `.github/instructions/ci.instructions.md`（配布ワークフローの注意） ③ `.github/workflows/vscode.yml`（5 プラットフォームの VSIX / ツールチェーンビルド手順）。
- 触ってはいけない: 日常開発の `cargo build` / `cargo test` や PR ごとの `ci.yml`（PGO 2 パスビルドはコンパイラ自身のビルド時間を約 2.2 倍にするため、PR CI には絶対に入れず、専用の `scripts/build-pgo.mjs` とリリース配布ビルドだけに限定する）。

## 目的

リリース配布される `tsuzuri` 実行ファイル（スタンドアロン配布および VS Code 拡張同梱バイナリ）の命令配置・インライン展開・分岐予測を実際のコンパイル負荷に合わせて最適化し、`check`・LSP・`build`・`--backend fast` のすべてを一律 10〜20% 高速化する。

## 着手条件と停止条件

### 着手条件

- `PX03` と `PB05` が `done` であること。
- `rustc` と同じ LLVM メジャーバージョンの `llvm-profdata`（`rustup component add llvm-tools-preview` で取得できる Rust 同梱の `llvm-profdata` が最も確実でバージョン不一致が起きない！）が使えること。

### 停止条件

- **S1**: Phase 1 の交互計測（9 標本以上）で、PGO バイナリの `check`・`emit-llvm`・`--backend fast`・LSP `refresh` の短縮率が主要ワークロード（big・合成 200 / 1,000 モジュール）で **5% 未満** だった場合。その場合は配布 CI のビルド時間増加に見合わないため Phase 2 へ進まず、スクリプトまたは計測記録のみを残して完了とする。
- **S2**: PGO 適用前後の `tsuzuri` バイナリで、`examples/`・`benchmarks/`・`tests/fixtures/`・合成 1,000 モジュールの生成 IR・診断 JSON・`--backend fast` オブジェクトに **1 byte でも差が出た場合**（`rustc` の未定義動作や非決定性の混入を意味するため即座に停止して調査する）。
- **S3**: クロスコンパイルでビルドしている配布ターゲットがある場合（ネイティブランナー上でトレーニング実行できないターゲットには PGO を無理に当てず、ネイティブ実行できるホストのみで収集・適用する）。

## 現状と計測

- 現在 `Cargo.toml` の `[profile.release]` は `lto = "thin"`・`codegen-units = 1`・`strip = true` である（`lto = "fat"` との差も未計測）。
- 一般に Rust 製コンパイラ（`rustc`・`swc`・`ruff`・`biome` 等）では、ThinLTO 単体に対して PGO を重ねることでフロントエンド・コード生成ともに 10〜20%、Linux で `llvm-bolt` を重ねるとさらに 5〜10% の壁時計短縮が得られることが知られているが、Tsuzuri 自身での実測はまだない。

## 変えてはいけない意味

- `tsuzuri` が生成するすべての出力（IR・機械語・WASM・診断・知識グラフ・フォーマット結果）は、通常の `cargo build --release` バイナリの出力と **1 byte 単位で完全一致** しなければならない。
- 普段の `cargo build` / `cargo build --release` コマンド自体は変更しない（PGO は専用スクリプト経由のビルドオプションとして分離する）。

## 仕様

### 前提とする他チケットのインターフェース

- `PX03`: `benchmarks/build/generate.mjs`（決定的なトレーニング入力生成）。
- `PB05`: `--features fast-backend`（リリース配布バイナリに `fast-backend` が含まれる場合はトレーニングでも `fast` 経路を走らせる）。

### 後続に提供するインターフェース

- `node scripts/build-pgo.mjs [--features fast-backend] [--out PATH] [--bolt]`:
  1. `rustup` の sysroot 内（または `LLVM_PROFDATA` 指定）から `llvm-profdata` を検出する。
  2. 一時プロファイルディレクトリを指定して `RUSTFLAGS="-Cprofile-generate=<dir>"` で instrumented release バイナリをビルドする。
  3. 偏りのない代表的なトレーニングスイート（① `examples/` の `check` と `--emit llvm -O3`、② 合成 100 モジュールの `check`・`--emit llvm`・`--backend fast`（有効時）、③ 多相・型クラス・JSON・正規表現を含む `tests/fixtures/` 数件の `check` と LSP `semanticTokens/full` 相当解析、合計実行時間 15〜30 秒以内）を実行して `.profraw` を収集する。
  4. `llvm-profdata merge` で単一の `merged.profdata` を生成する。
  5. `RUSTFLAGS="-Cprofile-use=<merged.profdata>"` で最終最適化バイナリをビルドする（`--bolt` 指定かつ Linux で `llvm-bolt` がある場合はさらに BOLT 計装・最適化を適用）。

## 設計

1. **トレーニングワークロードのバランス**:
   - 1 つの合成コードだけを回すと、特定の式形（例: 整数加算だけ）に分岐予測が過学習し、実コード（型クラス解決・文字列補間・パターン網羅性・LSP 補完・WASM 出力）がコールド扱いになる恐れがある。
   - そこで ① 合成 100 モジュール（制御構文・record・union・generic・closure）、② `std` 全モジュールを含む `tsuzuri doc std` / LSP 相当検査、③ native `-O3` IR 出力と wasm32 IR 出力、④（feature 有効時）`--backend fast` の native / wasm32 翻訳をバランスよく 15〜30 秒で流す構成にする。
2. **Rust 同梱 `llvm-profdata` の自動解決**:
   - システムの Homebrew LLVM（例: LLVM 21）と `rustc` 内蔵 LLVM（例: LLVM 19/20）の profdata 形式バージョンが異なると `malformed instrumentation profile data` で失敗する。必ず `rustc --print target-libdir` の 1 つ上の `bin/llvm-profdata` を第一優先で探す設計にする。

## 実装手順

1. **変更**: `scripts/build-pgo.mjs`（新規）。**内容**: Rust sysroot の `llvm-profdata` 解決、2 パス PGO ビルド、バランスの取れたトレーニング実行、および生成バイナリの出力一致スモークチェックを行うスクリプトを作成する（併せて `lto = "fat"` 単体との差も比較可能にする）。**確認**: ローカル macOS 上で `node scripts/build-pgo.mjs` が完走し、生成バイナリが全 `examples/` で通常 release と byte 完全一致の IR を出すこと。
2. **変更**: なし（Phase 1 計測）。**内容**: 通常の `cargo build --release` バイナリと PGO バイナリ（および `lto = "fat"`）を、`benchmarks/run-frontend.mjs`（hello・200・1,000 モジュール）・`benchmarks/run-lsp.mjs`（hello・big・syn200）・`benchmarks/run-backend.mjs`（`--backend fast` 翻訳時間）で 9〜11 標本交互計測する（Linux コンテナ利用時は `llvm-bolt` も計測）。**確認**: `node benchmarks/metrics.mjs report` で全指標の比率を算出し、停止条件 S1（5% 未満）を超えているか判定する。
3. **変更**: `.github/workflows/vscode.yml` / リリーススクリプト（Phase 2、D2 承認かつ十分な効果確認時のみ）。**内容**: 5 プラットフォームのリリース配布バイナリ生成ステップを `scripts/build-pgo.mjs` に切り替え（`ci:full` ラベルで確認）、アーカイブ smoke テストを通す。**確認**: 全配布プラットフォームでビルド成功・出力 byte 一致。
4. **変更**: `docs/architecture.md`・`docs/benchmarks.md`・`README.md`・`_perfs/README.md`。**内容**: PGO ビルド手順と実測短縮率を記録する。**確認**: T2 の全チェック通過。

## テスト計画

- **Byte 完全一致検証**: 通常 release バイナリと PGO バイナリで、442 個の `benchmarks/lsp/golden.mjs` ターゲットおよび `examples/`・`tests/fixtures/`・合成 1,000 モジュールの `--emit llvm` / `--backend fast` オブジェクトが **1 byte の差もなく一致** すること。
- **全テスト通過**: PGO バイナリに対して既存の Node E2E スイート（`features`・`e2e`・`lsp_sessions`・`fast_backend`）が通ること。

## ドキュメント

- `docs/benchmarks.md`: 通常 release（ThinLTO）・Fat LTO・PGO（・BOLT）のコンパイラ速度比較表とビルド所要時間を記録する。
- `README.md` / `docs/architecture.md`: リリースバイナリの PGO ビルド手順を記載する。

## 受け入れ条件

- `node scripts/build-pgo.mjs` が単一コマンドで再現可能に PGO 最適化済み `tsuzuri` を生成できること。
- 通常 release バイナリと出力が 1 byte 単位で一致し、代表ワークロード（1,000 モジュール `check` / `emit-llvm` / LSP `refresh`）で退行がなく明確な短縮が実測で示されること。
- PR ごとの通常 CI（`ci.yml`）の実行時間を一切延ばさないこと。

## 落とし穴

- **`rustc` 内蔵 LLVM と外部 `llvm-profdata` のバージョン不一致**: 設計 2 のとおり、PATH 上の `llvm-profdata` ではなく `rustc --print sysroot` 配下の `llvm-profdata` を優先使用すること（見つからない場合は `rustup component add llvm-tools-preview` を案内する明確なエラーを出す）。
- **トレーニング中の一時キャッシュ汚染**: トレーニング実行は必ず専用の一時ディレクトリ（`TSUZURI_CACHE_DIR=<temp>`）で行い、開発者のローカルキャッシュを汚さないこと。またトレーニング中にキャッシュヒットしてしまうと肝心の `parse` / `check` / `emit` が走らないため、`--no-cache` を付ける部分とキャッシュ経路を通す部分を明示的に分けて両方踏ませること！

## 対象外

- Tsuzuri がコンパイルする **ユーザープログラム側** の PGO（それは `PR07` `--profile-generate` / `--profile-use` として既に実装完了済み）。

## 決定事項

- **D1（既定案）**: PR ごとの `ci.yml` や普段の `cargo build --release` は変更せず、`scripts/build-pgo.mjs` として分離する。
- **D2（要承認・Phase 2）**: リリース配布ワークフロー（`vscode.yml` 等）に `build-pgo.mjs` を組み込むかどうかは、Phase 1 の短縮率と CI 時間増加（約 +4〜8 分）のバランスを見て決定する。
