# G61: VS Code 拡張の統合テストが、Linux の runner で `Timed out: the roots after the open file of a folder was deleted before the folder` により落ちることがある

| 項目 | 内容 |
| --- | --- |
| ID | G61 |
| 優先度 | P2（G43 が足した段が、`main` と pull request の `vscode.yml` の Linux の job を時々落とす。拡張の振る舞いの誤りではない） |
| 規模 | S（`vsc/src/test/extension.test.ts` の G40 D4 の段の、フォルダーを作る 1 行） |
| 依存 | G43（done） |
| 後続 | – |
| 関連 | [G43](G43-reroot-during-recursive-delete.md)（落ちる段を足したチケット）, [G60](../G60-vsc-integration-marker-deleted-roots-timeout-on-macos.md)（同じ段の前の待ちが macOS で落ちる別の事象）, [G55](G55-vsc-integration-document-closed-on-windows.md)（統合テストの別の不安定さ） |
| 状態 | done（2026-12-04。統合テストは、入れ子のフォルダーを 1 段ずつ、監視が上の段の作成を報告してから作る） |
| 起票 | 2026-12-04（PB27 の pull request #205 の `vscode.yml` の run 47297039737 で、`package (ubuntu-24.04, linux-x64)` の手順 `Installed VSIX integration on Linux` が落ちた。PB27 は `vsc/` を変えていない） |
| 承認 | 不要（テストの直し。拡張の振る舞いは変えない） |
| 改善する劣位 | CI: `vscode.yml` の Linux の統合テストが、製品の不具合ではない理由で時々落ちる |
| 主な影響ファイル | `vsc/src/test/extension.test.ts`, `.github/instructions/ci.instructions.md` |

## 観測

どちらも、統合テストの G40 D4 の段で、G43 が足した次の待ちの上限（30 秒）に達して、テストのプロセスが終了コード 1 で終わった。同じ run のほかの環境と、同じ job のもう 1 つの統合テストは成功している。

```text
Error: Timed out: the roots after the open file of a folder was deleted before the folder
```

| 日付 | run | 契機 | 落ちた job と手順 |
| --- | --- | --- | --- |
| 2026-12-04 | 47297039737（PB27 の pull request #205、`b5450ef4`） | `ci:full` | `package (ubuntu-24.04, linux-x64)` の `Installed VSIX integration on Linux`（同じ job の `VS Code integration on Linux` は成功） |
| 2026-12-04 | 47301216992（`main`、W37 のマージ `7450ecfa`） | push | `package (ubuntu-24.04-arm, linux-arm64)` の `VS Code integration on Linux` |

- G43 の pull request（`3172595b`）以降に完了した `vscode.yml` の Linux の統合テスト（`npm test` と `npm run test:installed`。取り消された実行を除き、再実行を含む）は、19 回の実行のうち、この 2 回が落ちた。macOS と Windows では落ちていない。PB27 の落ちた job は、再実行で成功した。
- 落ちた待ちの前の段（印の作成と削除）は、どちらの回も通過している。

## 原因（2026-12-04 に特定）

Linux の VS Code は、workspace folder を `@parcel/watcher` の inotify の backend で再帰的に監視する。この backend は、新しいフォルダーの作成の event を処理するときに、そのフォルダーに `inotify_add_watch` するだけで、その中身を一覧しない（`parcel-bundler/watcher` の `src/linux/InotifyBackend.cc` の `handleSubscription` と `watchDir`）。新しいフォルダーの中に、監視が付く前に作られたフォルダーは、作成の event が届かないので、監視されない。その中の変化は報告されない。

統合テストは `mkdir(demo, { recursive: true })` で `extra` と `extra/demo` を続けて作る。`demo` が `extra` の監視より先に作られると、`demo` は監視されない。

- G43 の段は、`demo/Main.tz` の削除の event で、拡張が根を決め直すのを待つ。`demo` が監視されていなければ、この event は届かず、決め直しは起きない。拡張の `rootChanges` とテストの監視の両方が、同じ workspace の監視から event を受ける。
- G43 より前の段は、`demo` の削除（`rm -r`）の event だけを待つ。この event は `extra` の監視が報告するので、`demo` の監視の有無に依らない。G43 の段を足すまで落ちなかった理由はこれである。
- macOS（FSEvents）と Windows（`ReadDirectoryChangesW`）の監視はパスの下を再帰的に報告するので、この競合は無い。

再現（Linux arm64 のコンテナー、Node.js 24.23、`@parcel/watcher` 2.5.1。workspace folder に当たるディレクトリを監視し、毎回、`extra<n>/demo` を作り、`demo/Main.tz` を書いて 100 ms 後に消し、その削除の event を 1 秒待つ。スクリプトはコミットしていない）:

| フォルダーの作り方 | 負荷なし | 8 本の CPU 負荷 |
| --- | --- | --- |
| `mkdir(demo, { recursive: true })` | 100 回中 1 回、削除が報告されない | 500 回中 167 回、削除が報告されない |
| `extra` を作り、その作成の event を待ってから `demo` を作り、その作成の event を待つ | 100 回中 0 回 | 500 回中 0 回 |

## 実装と検証（2026-12-04）

- `vsc/src/test/extension.test.ts` に、フォルダーを作り、workspace の監視（拡張の `rootChanges` と同じ glob の `FileSystemWatcher`）がその作成を報告するまで待つ `createWatched` を足した。G40 D4 の段は、`extra` と `demo` をこれで 1 段ずつ作る。`demo` の作成の event が届いた時点で、`demo` に監視が付いている（`@parcel/watcher` は event を通知する前に `inotify_add_watch` を済ませる）。
- 待ち時間を延ばすことと、再試行は足していない。拡張の振る舞いは変えていないので、`vsc/Development.md` と `vsc/CHANGELOG.md` は更新していない。
- `.github/instructions/ci.instructions.md` に、入れ子の新しいフォルダーの下の event を待つ統合テストは 1 段ずつ作る、という規則を 1 項目足した。
- 検証:
  - `npm run check-types`・`npm run lint`・`npm run test:unit` が成功。
  - 手元の macOS arm64 で、統合テスト（`npm test`）が成功。
  - Linux の統合テストは、pull request の `vscode.yml`（`ci:vscode`）の Linux x64・arm64 の job で確かめた。CI の 1 回の実行（Linux の統合テスト 4 回）だけでは、落ちる率（Linux の実行あたり 1 割程度）から、直したことの根拠にならないので、上の再現の結果を根拠とする。

## 受け入れ条件

- [x] 上限に達した原因を特定して、このチケットに記録している（「原因」）。
- [x] 統合テストが、入れ子のフォルダーの監視の競合に依らない形になっている。
- [x] 直した作り方で、上の再現の競合が起きない（500 回中 0 回）。
- [x] 拡張の振る舞いは変えていない。

## 対象外

- 利用者が Linux で入れ子のフォルダーを一度に作った場合（`mkdir -p` の直後に中へファイルを作るなど）に、拡張が内側のフォルダーの変化で根を決め直さないこと。VS Code の監視（`@parcel/watcher`）の制約であり、VS Code のすべての拡張に共通する。根は、Restart Language Server か、監視されているフォルダーでの次の作成・削除で決め直される。
- `Timed out: the roots after the marker was deleted`（[G60](../G60-vsc-integration-marker-deleted-roots-timeout-on-macos.md)）。
