# G49: VS Code 拡張機能専用変更における CI ツールチェーンキャッシュとワークフロートリガーの最適化

| 項目 | 内容 |
| --- | --- |
| ID | G49 |
| 分類 | CI ワークフロー・VS Code 拡張機能ビルド基盤 |
| 優先度 | P2 |
| 規模 | M |
| 依存 | [G14](G14-toolchain-distribution.md) |
| 後続 | – |
| 関連 | [G42](G42-windows-run-results-cleared-early.md) |
| 状態 | done |
| 起票 | 2026-12-02（`G42` PR `#176` の CI 実測値に基づく起票、HEAD `46b84be2`） |
| 承認 | 不要（GitHub Actions ワークフロー内のキャッシュ戦略およびトリガー条件の最適化であり、配布 VSIX の構成・バンドル内容・テスト網羅性を変更しない） |
| 改善する劣位 | `vsc/**` のみを変更しコンパイラ・ランタイム・標準ライブラリを変更しない PR でも、`vscode.yml` が全 5 ホストで毎回 `cargo build --release --locked` と `clang.rs` コンパイルを実行して約 31 分を要し、さらに `.github/workflows/vscode.yml` 等の非 `ci.yml` ワークフロー変更時に `ci.yml`（約 22 分の Rust テスト全量実行）まで不要起動する |
| 手本にする既存実装 | `.github/workflows/vscode.yml`, `.github/workflows/ci.yml`, `scripts/toolchain/bundle.mjs`, `vsc/scripts/toolchain.mjs`, `.github/instructions/ci.instructions.md` |
| 主な影響ファイル | `.github/workflows/vscode.yml`, `.github/workflows/ci.yml`, `scripts/toolchain/bundle.mjs`, `tests/platforms.mjs`, `.github/instructions/ci.instructions.md`, `vsc/Development.md` |
| 計測対象 | `vsc/**` 専用変更 PR における `vscode.yml` 全 5 ホスト完了所要時間（現状 `31m20s`、ラン `46917212708`）、および非 `ci.yml` ワークフロー編集時の不要 `ci.yml` 起動有無 |

## 実装者向け早見

- 範囲: `scripts/toolchain/bundle.mjs` への事前ビルド済みバイナリ再利用経路の追加、`.github/workflows/vscode.yml` における 5 ホスト別のコンパイラ・ランチャー成果物（`tsuzuri`・`tsuzuri-clang`）キャッシュ導入、および `.github/workflows/ci.yml` の `.github/workflows/**` トリガー精緻化。
- 最初に読む: `.github/instructions/ci.instructions.md`、`scripts/toolchain/bundle.mjs`（340〜370 行）、`.github/workflows/vscode.yml`（1〜215 行）、`.github/workflows/ci.yml`（15〜40 行）、`vsc/scripts/toolchain.mjs`。

## 目的

1. コンパイラ・ランタイム・標準ライブラリ・ツールチェーン定義が不変な `vsc/**` 変更 PR において、`vscode.yml` の各ホストジョブが検証済みの `tsuzuri` リリースバイナリおよび `tsuzuri-clang` ランチャーをキャッシュから復元できるようにし、`vscode.yml` の PR 検証時間を約 31 分から 12 分前後へ短縮する。
2. `.github/workflows/ci.yml` のワークフロー変更トリガーを `.github/workflows/ci.yml` に限定し、`vscode.yml`・`docs.yml`・`repo-kb.yml` 単独変更時の不要な Rust 全量テスト起動（約 22 分）を排除する。

## 着手条件と停止条件

### 着手条件
- 着手前に `.github/instructions/ci.instructions.md` の Windows・ツールチェーンバンドル・VS Code に関する全規約を確認すること。
- リリース用タグビルド（`refs/tags/vsc-v*`）ではキャッシュに依存せずクリーンビルドを維持するか、入力ハッシュ完全一致＋バイナリ自己検証（`--version` およびバンドルスモークテスト）を必須とすること。

### 停止条件
- キャッシュ復元したバンドルとクリーンビルドしたバンドルの間で `vsc/scripts/toolchain.mjs --verify` の検査結果または収録ファイル構成に差異が生じる場合は導入を停止し、キャッシュ対象を `target/release/tsuzuri` とコンパイル済み `tsuzuri-clang` バイナリのみに限定して `toolchain.mjs` のパッケージング工程は毎回実行する。

## 現状と計測

- `G42`（PR `#176`）の CI 実行における実測値:
  - `Tsuzuri IDE`（`vscode.yml` PR ラン `46917212708`、全 5 ホスト）: **`31m20s`**。変更対象は TypeScript 拡張コード（`vsc/**`）と `vscode.yml`・チケット文書のみであったが、5 ホストすべてで Rust ツールチェーン導入・`cargo build --release --locked`・`tsuzuri-clang` ビルドが毎回フル実行された。
  - `Tsuzuri CI`（`ci.yml` PR ラン `46917212555`）: **`21m56s`**。Rust コード・標準ライブラリ・テストスイートへの変更は 0 行であったが、`ci.yml` の `pull_request.paths` に `.github/workflows/**` が指定されていたため、`.github/workflows/vscode.yml` の 10 行変更によって `build-tests`＋`rust (1..4)`＋`suites` が全量起動した。

## 着手時の確認と実装記録（2026-12-03、`main` の `8e7debc0`）

- 経路: `scripts/toolchain/bundle.mjs` に `prebuiltBinaries()`（`TSUZURI_PREBUILT_TOOLCHAIN_BINS` のディレクトリに `tsuzuri` と `tsuzuri-clang` の両方があることを `bundle()` の最初に確かめる。片方でも無ければエラーで、代わりのビルドはしない）と `compilerBinaries()`（2 つをコピーするか、従来どおり `cargo build --release` とランチャーの `rustc` を実行する）を足した。`vsc/scripts/toolchain.mjs` は `bundle()` を呼ぶだけなので変更していない（環境変数がそのまま届く）。
- キャッシュするもの: `target/vsc-prebuilt/` の 2 つのバイナリだけ。`actions/cache/restore` と `actions/cache/save` に分け、バンドルのスモークテスト（`npm run test:toolchain`）の後、統合テストの前に保存する（後段の失敗で次回のビルドを失わないため）。キーは `vsc-compiler-<host>-<rustc -vV・RUSTFLAGS・ランナーイメージの版（ImageOS・ImageVersion）の SHA-256>-<hashFiles(...)>` で、`restore-keys` は無い。イメージの版は、リンカー・SDK・静的にリンクする C ランタイム（Windows の `+crt-static`）がビルドの入力であるために含めた（起票時の案への追加）。`hashFiles` の入力は起票時の一覧のまま（`Cargo.toml`・`Cargo.lock`・`build.rs`・`.config/**`・`src/**`・`crates/**`・`std/**`・`guide/**`・`scripts/toolchain/**`・`vscode.yml`）。コンパイラが `include_str!`・`include_bytes!` で埋め込むリポジトリのファイルは `src/`・`std/`・`guide/` と、`#[cfg(test)]` の中の `tests/fixtures/` だけであることを確かめた（release のバイナリに `tests/` は入らない）。
- Windows x64 の PDB の段は `target\release\tsuzuri.exe` を直接実行するので、キャッシュのヒット時は復元したコンパイラを `target/release/` へコピーする段を足した（同梱した `toolchain/bin` のコンパイラへ切り替えると、同梱ランタイムの選択が変わりうるため、段は変えない）。
- `vsc-v*` のタグでは、識別・復元・保存の 3 段を実行せず、環境変数も空なので、常に両方をビルドする。
- 手元の確認（macOS arm64、LLVM 21）: `PATH` の先頭に `cargo`・`rustc` の呼び出しを記録するラッパーを置き、事前ビルド済みの 2 つを指定して `node scripts/toolchain/bundle.mjs` を実行した。記録は `rustc -vV` と `cargo metadata`（とその内部の `rustc` の問い合わせ）だけで、`cargo build` とランチャーのコンパイルは 0 回。バンドルは `--verify` を通った（収録ファイル 19,633 個）。同じ worktree で通常のバンドル（`cargo build --release` を含めて 7 分 34 秒）を作り、その 2 つのバイナリを事前ビルド済みとして渡したバンドル（1 分 1 秒）と `manifest.json` を照合すると、パスの集合は同じで、`bin/tsuzuri`・`bin/tsuzuri-clang` はバイト単位で同一だった。内容が違ったのは `share/runtime/` の C ランタイムのオブジェクト 20 個とその `manifest.json` だけで、乱数名のステージングディレクトリのパスを埋め込む既存の非決定性による（通常のバンドル同士でも起きる。事前ビルド済みの経路とは無関係で、[G51](../G51-bundle-runtime-objects-embed-stage-path.md) に起票した）。停止条件の「収録ファイル構成の差異」は無い。ランチャーを消して実行すると、0.05 秒で `TSUZURI_PREBUILT_TOOLCHAIN_BINS: ... is missing.` で終わり、`cargo`・`rustc` は 1 回も呼ばれない。
- テスト: `tests/platforms.mjs`（`ci.yml` の `lint` と `vscode.yml` の 5 ホストで動く）に、事前ビルド済みの経路がビルドのコマンドを呼ばないこと、欠損がエラーになること、指定が無ければ `cargo build --release --locked` から始まること、キーが入力を含み `restore-keys` を持たないことの検査を足した。
- CI での確認（キャッシュの保存の実行と、同じコミットの再実行でのヒット）のラン ID は、この PR の説明に記録する。
- 文書: `.github/instructions/ci.instructions.md` にキーの不変条件と `ci.yml` のパスの規則を、`vsc/Development.md` に環境変数を書いた。

## 変えてはいけない意味

- 5 つの対応ホスト（`darwin-arm64`・`linux-x64`・`linux-arm64`・`win32-x64`・`win32-arm64`）すべてにおける VSIX 生成物、`toolchain.mjs --verify`、単体テスト、VS Code 統合テスト（`npm test` および `npm run test:installed`）、Windows x64 PDB 検証の意味論を一切弱めない。
- `vsc-v*` リリースタグビルドの再現性と完全性を損なわない。

## 仕様

### 前提とする他チケットのインターフェース
- `G14` の自己完結ツールチェーン構成（`vsc/scripts/toolchain.mjs`）および `ci:vscode` / `ci:full` ラベルゲート。

### 後続に提供するインターフェース
- `vscode.yml` における入力コンテンツハッシュ連動のコンパイラ／ランチャーバイナリキャッシュ（`refs/tags/vsc-v*` 以外で有効）。
- `ci.yml` における正確なワークフロー自己参照パストリガー（`.github/workflows/ci.yml`）。

## 設計

1. **ツールチェーン入力厳密ハッシュによるバイナリキャッシュ（`scripts/toolchain/bundle.mjs`・`vsc/scripts/toolchain.mjs`・`vscode.yml`）**:
   - キャッシュキーにはソース群だけでなく Rust ツールチェーン識別情報（`rustc -vV` のハッシュ）およびビルドフラグ定義（`.config/**`・`RUSTFLAGS`・`.github/workflows/vscode.yml`）を含め、`vsc-compiler-${{ matrix.target }}-${{ steps.rust-id.outputs.hash }}-${{ hashFiles('Cargo.toml', 'Cargo.lock', 'build.rs', '.config/**', 'src/**', 'crates/**', 'std/**', 'guide/**', 'scripts/toolchain/**', '.github/workflows/vscode.yml') }}` とし（`restore-keys` による前方一致フォールバックは**禁止**し、完全一致時のみヒットさせる）、`vsc-v*` タグ以外の実行でコンパイル済みの `tsuzuri` 本体および `tsuzuri-clang` ランチャーバイナリをキャッシュ・復元する。
   - 現行の `npm run toolchain` が呼び出す `scripts/toolchain/bundle.mjs`（348〜351 行付近）は `cargo build --release --locked` とランチャー用 `rustc` コンパイルを無条件実行するため、`bundle.mjs`（および `vsc/scripts/toolchain.mjs`）に復元済みバイナリディレクトリを受け取る明示オプションまたは環境変数（例: `TSUZURI_PREBUILT_TOOLCHAIN_BINS`）を追加する。なお `bundle.mjs` 内の `rustc -vV`（ホストターゲット識別）および `cargo metadata`（`crateLicenses` ライセンス収集）、ならびにワークフロー内の必要な Rust 静的検査のために Rust ツールチェーン環境自体は維持し、省略対象を `cargo build --release` およびランチャー `clang.rs` の `rustc` コンパイルの 2 工程に限定する。指定時は両バイナリの存在・実行可否を検証したうえで上記 2 つのコンパイルを実行せず、オフラインハンドブック生成（`docs/`・`_features/`・`std/`・`examples/`・`README.md` のコピー）とライセンス収集・バンドル組立・`--verify`・統合テストは毎回必ず実行する。これによりハンドブックの鮮度と全統合テスト網羅性を 100% 維持したまま、最も重いリリースコンパイル時間（15〜20 分）を確実に削減する。
2. **`ci.yml` パストリガーの適正化**:
   - `.github/workflows/ci.yml` の `pull_request.paths` にある `.github/workflows/**` を `.github/workflows/ci.yml` に絞り込む（他のワークフローは自身の `pull_request` トリガーまたは専用ラベルで検証される）。

## 実装手順

1. **変更**: `.github/workflows/ci.yml`。**内容**: `pull_request.paths` の `.github/workflows/**` を `.github/workflows/ci.yml` に変更する。**確認**: YAML 構文検証および `node tests/platforms.mjs`。
2. **変更**: `scripts/toolchain/bundle.mjs`, `vsc/scripts/toolchain.mjs`。**内容**: 復元済みの `tsuzuri` および `tsuzuri-clang` バイナリを受け渡す経路を追加し、指定時に `cargo build` および `clang.rs` コンパイル用 `rustc` が呼ばれない（一方で `rustc -vV`・`cargo metadata`・ハンドブック生成・バンドル組立・`--verify` は正常実行される）ようにする。**確認**: `PATH` 先頭に引数記録用ラッパースクリプト（`cargo`・`rustc`）を配置して事前ビルド済みバイナリ指定実行を行い、`cargo build` およびランチャーコンパイル呼び出しが 0 回であること、かつバイナリ欠損時は即座に失敗することを確認する。
3. **変更**: `.github/workflows/vscode.yml`。**内容**: 既存の Rust ツールチェーン導入（`rustc -vV`・`cargo metadata`・Clippy 用）は維持しつつ、`vsc-v*` タグ以外のジョブで厳密ハッシュキーの `actions/cache` を導入し、キャッシュヒット時は復元済みバイナリを `bundle.mjs` に渡してリリースビルドとランチャーコンパイルを省略し、キャッシュミス時はビルド成果物を保存するよう構成する。**確認**: PR 上で `ci:vscode` を付与してキャッシュ保存後とヒット後の双方を実行し、ヒット時にリリースビルドとランチャーコンパイルが省略されつつ全 5 ホストで VSIX ビルド・`npm test`・`npm run test:installed` が通過することを確認する。

## テスト計画

- `node tests/platforms.mjs` が通過すること。
- PR 上で `ci:vscode` を付与して全 5 ホストの `vscode.yml` を実行し、コールド時・ウォーム時ともに全ジョブ・全統合テストが通過することを確認する。

## ドキュメント

- 利用者向け言語仕様（`docs/language.md`・`Tsuzuri-Reference`）は更新不要。CI 構成の知見として必要に応じ `.github/instructions/ci.instructions.md` にキャッシュキー不変条件を追記する。

## 受け入れ条件

- [x] `src/**`・`crates/**`・`std/**`・`scripts/toolchain/**` が未変更のキャッシュヒット時に、`vscode.yml` が `cargo build --release` を省略しつつオフラインハンドブック更新・バンドル検証・全 5 ホスト統合テストを完遂する。
- [x] `vsc-v*` タグ実行時は常にクリーンなリリースビルドを実行する。
- [x] `.github/workflows/vscode.yml` や `docs.yml` のみを変更した PR で不要な `ci.yml` が起動しない。

## 落とし穴

- **不完全一致キャッシュの禁止**: `restore-keys` を使うと古いコンパイラバイナリが新しい `src/` 変更に対して誤用される恐れがあるため、`restore-keys` は指定せず厳密ハッシュ完全一致のみとする。
- **オフラインハンドブックの鮮度**: バンドル全体ではなくコンパイラバイナリのみをキャッシュし、`vsc/scripts/toolchain.mjs`（`docs/`・`_features/`・`README.md` のバンドル処理を含む）は毎回実行すること。

## 対象外

- `vsc-v*` タグ公開パイプライン自体の変更（`vscode-publish` スキルの範囲）。
- VS Code Electron テストランナー自体の並列化。

## 決定事項

- **D1（既定案）**: VSIX パッケージやオフラインハンドブックはキャッシュせず、厳密入力ハッシュが完全一致したコンパイラ成果物のみをキャッシュ対象とし、`vsc-v*` タグではキャッシュを使用しない。
