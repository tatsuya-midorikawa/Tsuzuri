---
name: vscode-publish
description: "Publish or prepare a release of the Tsuzuri VS Code extension on Visual Studio Marketplace. Use for vsc の Publish・公開・リリース、ビルド日ベース（YYYY.MMDD.N）の自動バージョニング、5環境の VSIX 配布。Covers automatic build-date versioning, tagged CI artifacts, checksums, safe authentication, partial-upload recovery, and Marketplace Validated checks."
argument-hint: "[prepare-only] [version]"
---

# Tsuzuri VS Code 拡張の Publish

対象は `tmidorikawa.tsuzuri`。公開先は [Marketplace](https://marketplace.visualstudio.com/items?itemName=tmidorikawa.tsuzuri)、管理先は [Publisher tmidorikawa](https://marketplace.visualstudio.com/manage/publishers/tmidorikawa)。

## 実行範囲と禁止事項

- **公開は利用者が明確に Publish・公開を依頼した場合だけ行う。** バージョン更新だけ、準備だけ、手順説明、スキル作成・変更の依頼では公開しない。認証済みであることは公開の許可ではない。
- `prepare-only` では Marketplace への書き込み、release タグの push、PR のマージを行わない。CI までの準備を明示的に頼まれた場合は、branch を ref にした `workflow_dispatch`（または PR の `ci:vscode` ラベル）を使い、公開の許可まで release タグは作らない。
- **ビルド日ベースの自動バージョニング（`YYYY.MMDD.N`）を行う。** `@vscode/vsce` は先頭ゼロなし 3 セグメント SemVer（`X.Y.Z`、prerelease 不可）を要求し、Visual Studio Marketplace サーバーは `0..2147483647` の数値セグメントのみを受理して `+stable.N` 等の SemVer ビルドメタデータを拒否する。そのため拡張機能のバージョンはビルド当日の日付に基づく `YYYY.MMDD.N`（第 2 セグメントは `M * 100 + DD`、`N` は 1 始まり、例: 2026-12-14 は `2026.1214.1`、2027-01-05 は `2027.105.1`）を `/vscode-publish` 単体（バージョン引数なし）で自動採番する。同日の `YYYY.MMDD.1` が既にリリースまたはタグ付けされている場合は末尾をインクリメントし、`YYYY.MMDD.2`、`YYYY.MMDD.3` … とする。有効な `YYYY.MMDD.N` が明示指定された場合は検証したうえでそのバージョンを使う（旧来の `0.1.x` や `patch` 指定、`+stable.N` は拡張機能バージョンには使わない）。中断したリリースの再開時は既存のリリース branch・PR・タグ・Marketplace 状態を調べ、進行中の同一バージョンを再開してもう一度インクリメントしない。pre-release は別の明示的な依頼が必要。
- 対応は `darwin-arm64`、`linux-arm64`、`linux-x64`、`win32-arm64`、`win32-x64` の 5 つだけ。Windows Arm64 のソースデバッグは未対応のまま。universal や Intel Mac の新パッケージを作らない。
- 公開カタログの全バージョンが 5 対応 target のみで構成される状態を保つ。既存のバージョン・target の上書きや無断削除、拡張全体を削除して拡張 ID を永久ロックする `vsce unpublish`・管理画面の `More Actions > Remove`、`--skip-duplicate`、タグの付け替え、保護ルールの回避を使わない（廃止した target を含む特定旧バージョンの削除は、利用者の明示承認のもと管理画面の **More Actions > Reports > Manage > Delete this version** で行う）。
- PAT・アクセストークンをチャット、コマンド引数、ファイル、Git、ログへ書かない。資格情報ストアの中身を表示しない。
- この手順を実行しても CI は自動公開しない。公開操作は、検証済み VSIX を指定する `vsce publish --packagePath` の段階だけ。

## 最初に読むもの

[作業規約](../../../AGENTS.md)、[CI の注意](../../../.github/instructions/ci.instructions.md)、[公開手順](../../../vsc/Publishing.md)、[IDE ワークフロー](../../../.github/workflows/vscode.yml) を読む。手順が変わっていたら、古い run ID や過去リリースの成果物を流用せず、現在の契約と照合する。

以下のコマンドはリポジトリのルートから実行する。`VERSION`、`RELEASE_DATE`、`SOURCE_SHA`、`RUN_ID`、`ARTIFACT_ID`、`HOST` などは、そのリリースについて検証した値に置換する。シェルの値はツール呼び出しをまたいで保持されないので、毎回設定するかリテラルを使う。重い処理は `node scripts/slot.mjs --` で包む。

## 1. 事前確認と自動バージョニング

1. `git status --short --branch` で利用者の変更を確認する。既存変更を戻したり、無関係な変更をコミットしたりしない。リリース元が不明、またはバージョンの変更と衝突する場合は止めて確認する。
2. `main` の最新 CI を基準として確認する。`vsc/package.json` の `name`・`publisher`・`version`、lockfile、`vsc/CHANGELOG.md`、公開済みのバージョンと target を読む。
3. 既存のリリース branch・PR・`vsc-v*` タグ・CI を調べる。公開済み、アップロード済みで検証待ち、進行中の再開対象、まだ存在しない、を区別する。新規リリースでバージョン未指定の場合は、同梱チェッカーでビルド日ベースの次期バージョン（例: `2026.1214.1`、同日リリース済みなら `2026.1214.2` …）を自動決定する。

```sh
node .claude/skills/vscode-publish/scripts/verify-release.mjs next-version
```

`next-version` はローカルおよび `origin` の `vsc-v*` タグと Marketplace 公開カタログ（`vsce show --json`）を読み取り専用で照会し、ビルド日に対応する未使用の `YYYY.MMDD.N` と `YYYY-MM-DD` を JSON で返す。

4. リポジトリに固定された `vsc/node_modules/.bin/vsce` を使う。依存がなければ lockfile に従い `npm --prefix vsc ci` で復元する。グローバルの別バージョンは使わない。
5. `vsc/node_modules/.bin/vsce show tmidorikawa.tsuzuri --json` で公開状態を確認する。**公開を実行する場合だけ**、`vsce verify-pat tmidorikawa`、または構成済み Entra ID の `vsce verify-pat tmidorikawa --azure-credential` で認証を確認する。認証がなければ、安全なログインを利用者に依頼する。PAT は `vsce login tmidorikawa` の非表示入力へ利用者が直接入力し、チャットでは受け取らない。準備・バージョン更新だけの依頼では、公開資格情報の入力を求めない。

## 2. バージョンを更新して検証する

1. 意図した `origin/main` を fetch し、`release/vscode-<VERSION>` の専用 branch を作る。`main` へ直接コミット・push しない。
2. 以下のスクリプトで `vsc/package.json` と `vsc/package-lock.json`（ルートと `packages[""]`）の `"version"` だけを更新し、他の整形・publisher・name・依存関係・`Cargo.toml` のバージョンを変えない（`npm version` による自動コミットや整形差分を避ける）。

```sh
VERSION="${VERSION:?}" node -e '
  const assert = require("node:assert/strict");
  const fs = require("node:fs");
  const v = process.env.VERSION;
  assert.match(v, /^[1-9]\d{3}\.(?:1[0-2](?:0[1-9]|[12]\d|3[01])|[1-9](?:0[1-9]|[12]\d|3[01]))\.[1-9]\d*$/);
  const pkgText = fs.readFileSync("vsc/package.json", "utf8")
    .replace(/^(\s*"version":\s*)"[^"]*"/m, (_, p) => p + JSON.stringify(v));
  const pkg = JSON.parse(pkgText);
  assert.equal(pkg.version, v);
  const lockText = fs.readFileSync("vsc/package-lock.json", "utf8")
    .replace(/^(\{\r?\n\s*"name":\s*"tsuzuri",\r?\n\s*"version":\s*)"[^"]*"/, (_, p) => p + JSON.stringify(v))
    .replace(/("":\s*\{\r?\n\s*"name":\s*"tsuzuri",\r?\n\s*"version":\s*)"[^"]*"/, (_, p) => p + JSON.stringify(v));
  const lock = JSON.parse(lockText);
  assert.equal(lock.version, v);
  assert.equal(lock.packages?.[""]?.version, v);
  fs.writeFileSync("vsc/package.json", pkgText);
  fs.writeFileSync("vsc/package-lock.json", lockText);
'
```

3. `git diff -- vsc/package.json vsc/package-lock.json` で `"version"` の 3 箇所だけが変わっていることを確認する。
4. `vsc/CHANGELOG.md` に `## <VERSION> - <RELEASE_DATE>`（`<RELEASE_DATE>` は `<VERSION>` のビルド日 `YYYY-MM-DD`）を用意し、実際の差分だけを記録する。過去のリリース記録を改変しない。
5. 作業規約の T0/T1/T2 を守り、拡張の `test:unit`、`check-types`、`lint`、`node tests/platforms.mjs`、`node scripts/check-pr-ready.mjs` を実行する。`vsc/` 以外のファイル（`Cargo.toml`、`src/`、`crates/`、`std/`、`scripts/`、`tests/`）も変更している場合は、タグ作成前にワークスペース全体の `cargo nextest run --locked --workspace` と `node tests/e2e.mjs target/debug/tsuzuri`（および変更領域の Node E2E スイート）を実行し、Windows の CRLF 改行（`core.autocrlf=true` で埋め込まれる `.ll` 断片）やコンパイラ側 `+stable.N` ビルドメタデータのパース漏れがないことを確認する。開発機の VSIX 作成・再検証と `test:installed` も確認し、確認後に開発機で作った VSIX と `.sha256` は削除して公開対象に混ぜない。
6. VS Code がログインシェル解決で停止した場合だけ、テストの起動を `VSCODE_CLI=1 SHELL=/bin/sh` で試せる。利用者のシェル設定、テストの条件、タイムアウトを変更して成功扱いにしない。
7. バージョンと `vsc/CHANGELOG.md` の変更を branch にコミットする（PR レビュー往復中のコミットには `[skip ci]` を使い、最終コミット・PR タイトル・PR 本文には `[skip ci]` を残さない。G54）。コミットメッセージ末尾に作業規約の `Co-authored-by` を付ける。

## 3. 同じコミットから 5 環境を CI で作る

`prepare-only` はこの節より前で止める（CI の準備も依頼された場合は上の例外に従う）。

タグがまだ存在しないことをローカルと remote の両方で確かめ、リリース元の 40 桁 SHA を記録する。なお、タグを打つ対象コミットのメッセージに `[skip ci]`（または `[ci skip]` 等）が含まれていると、タグ push（`on: push: tags:`）であっても GitHub Actions が `vscode.yml` をスキップする（G54）。事前に `[skip ci]` 付きでバージョン更新が `main` にマージ済みの場合も、`release/vscode-<VERSION>` 上に `[skip ci]` を含まないリリースコミットを作成してからタグを打つ。OS・ツールチェーン・コンパイラの動作変更を伴い他ホスト CI の事前確認が必要な場合は、不変の `vsc-v*` タグを切る前に PR の `ci:vscode`（または `windows.yml -f fast=true`）で検証してからタグを作成する。既に push した `vsc-v<VERSION>` タグの CI が公開前に失敗した場合は、既存タグの削除や force push（付け替え）は行わず、原因を修正したうえで `verify-release.mjs next-version` で次の `YYYY.MMDD.(N+1)` を採番し、未公開だった `vsc/CHANGELOG.md` の見出しと `vsc/package.json`・`vsc/package-lock.json` を新バージョンへ更新して新しいタグを作る。

```sh
git tag -a "vsc-v${VERSION:?}" -m "Tsuzuri VS Code extension $VERSION"
git push --atomic --set-upstream origin "release/vscode-$VERSION" "refs/tags/vsc-v$VERSION"
```

1. version PR を作る（PR タイトルと本文には `[skip ci]` を含めない）。`vsc-v*` タグは既存の `vscode.yml` の 5 環境マトリクスを PGO 付きソースビルドで起動する。OS・ツールチェーンの動作変更も含む場合は、作業規約に従い `ci:vscode` または `ci:full` ラベルも使う。バージョン更新だけのリリースで同じパッケージ CI を重複起動しない。
2. `gh run list --workflow vscode.yml --branch "vsc-v$VERSION"` で run を探す。`event=push`、タグ名、`headSha=SOURCE_SHA` を照合し、別の `main`/PR の成果物と混ぜない。
3. `gh run watch "$RUN_ID" --exit-status` で待つ。**5 job 全部が success** で、実際の `Installed VSIX integration` を通ったことを確認する。赤い job は公開を止め、ログを読む。
4. GitHub API が一時的に使えない場合は、既知の run ID を使う GitHub MCP の読み取りも利用できる。タイムアウトした PR 作成などは、remote の状態を調べてから再試行する。重複 PR やタグの force push で解決しない。

## 4. CI 成果物を取得・照合する

取得する artifact 名は `tsuzuri-<HOST>` の 5 つ。`tsuzuri-cli-<HOST>` ではない。

1. run の artifact 一覧で、5 つの名前・期限・run ID・head SHA・`digest` を記録する。
2. ZIP は `target/scratch/` のリリース専用ディレクトリへ保存する。バイナリをチャットへ出力しない。`gh api .../actions/artifacts/<ID>/zip` の出力をファイルへ redirect する。slot ラッパーを使う場合も、ZIP だけがファイルへ入るようにする。
3. **展開前に ZIP 全体の SHA-256 を GitHub の artifact digest と照合する。** 中身が期待する VSIX と `.sha256` の 2 ファイルだけで、危険な展開パスがないことを確かめる。環境の ZIP ツールで、既存ファイルを上書きせず `target/dist/vsc-<VERSION>/<HOST>/` へ展開する。
4. 各 target について同梱の読み取り専用チェッカーを実行する。

```sh
node .claude/skills/vscode-publish/scripts/verify-release.mjs vsix "$VERSION" "$HOST" "$VSIX"
```

チェッカーは `YYYY.MMDD.N` 形式、VSIX の SHA-256 と sidecar、publisher/name/version、XML の `TargetPlatform`、ツールチェーンの OS/CPU、必須ツール、CodeLLDB の有無、`extension/changelog.md` の `## <VERSION> - YYYY-MM-DD` 見出しを照合する。これは CI の実行試験や、GitHub の artifact digest の照合を代替しない。

5. 5 ファイルが同じバージョン・コミット・run に由来することを揃えてから公開へ進む。

## 5. PR と Marketplace に反映する

1. 公開の許可と、5 環境の CI・成果物の検証を再確認する。PR の head が検証した SHA のままで、必要なレビュー・チェックを満たす場合だけ、通常の squash マージ（`gh pr merge <number> --squash`）で `main` にバージョンを反映する（PR タイトル・本文に `[skip ci]` がないことを確認し、マージ後に `gh run list --commit <merge_sha>` で `main` のワークフロー起動を確認する）。管理者 bypass は使わない。マージ後の tree が検証したタグと一致することを確認する。差分があれば止めて調べる。
2. `vsce verify-pat` と公開済みのバージョン・target をもう一度確認し、公開直前にファイルの SHA-256 も再確認する。
3. 以下のように **5 ファイルを明示** して公開する。`*.vsix`、公開時の `--target`、バージョンの再インクリメントは使わない。Entra ID を使う環境は、同じコマンドへ `--azure-credential` を付ける。

```sh
vsc/node_modules/.bin/vsce publish --packagePath \
  "target/dist/vsc-${VERSION:?}/darwin-arm64/tsuzuri-$VERSION-darwin-arm64.vsix" \
  "target/dist/vsc-$VERSION/linux-arm64/tsuzuri-$VERSION-linux-arm64.vsix" \
  "target/dist/vsc-$VERSION/linux-x64/tsuzuri-$VERSION-linux-x64.vsix" \
  "target/dist/vsc-$VERSION/win32-arm64/tsuzuri-$VERSION-win32-arm64.vsix" \
  "target/dist/vsc-$VERSION/win32-x64/tsuzuri-$VERSION-win32-x64.vsix"
```

途中で失敗しても一括で元には戻らない。成功済み・アップロード済みで検証待ちの target を調べ、同じ CI の未公開分だけを再開する。検証待ちに対する再アップロードはしない。

## 6. Marketplace の検証完了まで確認する

**`Published` の表示や公開カタログにバージョンが見えることだけでは完了ではない。** 5 target それぞれの `ExtensionVersionFlags.Validated`（ビットマスク `1`）が必要。

```sh
node .claude/skills/vscode-publish/scripts/verify-release.mjs marketplace "$VERSION"
```

- このコマンドは認証なしの公開カタログ（`vsce show --json` と公開 Gallery API の `IncludeLatestVersionOnly`）を照会し、指定バージョンの 5 target と Validated フラグに加えて、全公開バージョンの `targetPlatform` に 5 対応 target 以外（`darwin-x64` や universal など）が残っていないこと、`IncludeLatestVersionOnly` でも指定バージョンの 5 target だけが返ることを検査する。ログインやトークンの取得は行わない。1 つでも未検証または不整合なら失敗する。
- 検証待ちなら、おおむね 1 分間隔で再確認する。非ゼロ終了の理由を読み、ネットワーク障害や validation エラーを検証待ちと混同しない。長く待つ場合は管理画面や認証済み公式 Gallery API の `validationResultMessage` も調べる。
- アップロード受理後でも、公開カタログへの反映待ちで target が不足することがある。`target set mismatch` だけを根拠に再アップロードせず、公開ログと管理側のバージョン・target を照合する。余分な target や重複を正常な検証待ちとして扱わない。
- 検証エラー・手動審査待ちで解決できなければ「アップロード済み・公開確認未完了」と正確に報告する。公開完了を装わず、同じバージョンを上書きしない。
- 全 target が成功したら、バージョン・5 target・コミット/タグ・PR・CI run・各 VSIX の SHA-256・検証時刻を公開記録へ残す。検証済み VSIX/sidecar は保持し、scratch の中間 ZIP や補助出力だけを削除する。
- 最終報告には公開バージョン、Marketplace のリンク、5 環境すべての検証結果、version PR の状態を簡潔に示す。

## スキルの保守

チェッカーや対応表を変えたら、ネットワーク・認証・公開を使わない回帰チェックを実行する。

```sh
node --test .claude/skills/vscode-publish/scripts/verify-release.test.mjs
```
