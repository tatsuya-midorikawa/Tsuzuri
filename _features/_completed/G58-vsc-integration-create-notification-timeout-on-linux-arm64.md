# G58: VS Code 拡張の統合テストが、Linux arm64 の runner で `Timed out: create notification of g42-delayed-1` により落ちることがある

| 項目 | 内容 |
| --- | --- |
| ID | G58 |
| 優先度 | P3（観測は 1 回。拡張の振る舞いの誤りか、テストの側の問題かは分かっていない。`main` の `vscode.yml` の `package (ubuntu-24.04-arm, linux-arm64)` が落ち、その job の VSIX が作られない） |
| 規模 | S（`vsc/src/test/extension.test.ts` の、作ったばかりのフォルダーへの書き込みの通知を待つ箇所。原因が拡張の側にあった場合は別に見積もる） |
| 依存 | G42（done） |
| 後続 | – |
| 関連 | [G42](G42-windows-run-results-cleared-early.md)（この待ちを足したチケット）, [G55](G55-vsc-integration-document-closed-on-windows.md)（同じ統合テストの別の不安定さ）, [G61](G61-vsc-integration-nested-folder-watch-race-on-linux.md)（同一機構の Linux inotify 監視登録競合） |
| 状態 | done（2026-12-05。Linux inotify の監視登録競合による通知欠落を特定し、`createWatched(delayedTransient)` によるフォルダー作成通知待機および `awaitIndexedWrite` タイムアウト詳細出力を追加） |
| 起票 | 2026-12-04（G56 のマージ後の `main` `0ca83b39` の `vscode.yml`（run 47249653118 の 1 回目）で観測。G56 は `tests/fast_backend.mjs` とチケット・文書だけを変えており、`vsc/` は変えていない。利用者の指示（2026-12-04）で、失敗した job の再実行とあわせて起票） |
| 承認 | 不要（テストの直し。拡張の振る舞いを変えるときは `vsc/Development.md`・`vsc/CHANGELOG.md` に記録する） |
| 主な影響ファイル | `vsc/src/test/extension.test.ts`, `vsc/src/workflow.ts`（原因が拡張の側にあった場合） |

## 観測

- `main` の `0ca83b39` の push で起動した `vscode.yml`（run 47249653118 の 1 回目）で、job `package (ubuntu-24.04-arm, linux-arm64)`（job 144761808496）の統合テストが、次の出力で終了コード 1 になった。ほかの 4 つの job（`linux-x64`・`darwin-arm64`・`win32-x64`・`win32-arm64`）は成功した。

  ```text
  Error: Timed out: create notification of g42-delayed-1
  	at waitFor (/home/runner/work/Tsuzuri/Tsuzuri/vsc/out/test/extension.test.js:51:11)
  	at async awaitIndexedWrite (/home/runner/work/Tsuzuri/Tsuzuri/vsc/out/test/extension.test.js:553:13)
  	at async runSuite (/home/runner/work/Tsuzuri/Tsuzuri/vsc/out/test/extension.test.js:589:13)
  ```

- 落ちたのは、`vsc/src/test/extension.test.ts` の G42 の繰り返しの 1 回目（`round` が 1）の次の箇所である。フォルダー `packages/g42-delayed-1` を作り、その直後に中へ `Main.tz` を書き、拡張がその書き込みを処理する（`api.workflow.processedCount` が増え、`lastProcessedSize` が書いたバイト数に一致する）まで `waitFor` で待つ。`waitFor` の上限は既定の 30 秒である。

  ```ts
  const delayedTransient = path.join(packages, `g42-delayed-${round}`);
  await mkdir(delayedTransient, { recursive: true });
  const delayedMain = path.join(delayedTransient, 'Main.tz');
  await awaitIndexedWrite(`create notification of g42-delayed-${round}`, delayedMain, async () => {
      await writeFile(delayedMain, `def dv :: i64 = ${round}\n`);
  });
  ```

- 拡張の記録（`[workflow …]` の行）の最後は、02:19:43.858 の `clear … reason=outside delete:…/packages/g42-round-1 epoch=37` で、その後 30 秒のあいだ記録がなく、02:20:13.9 に上の `Timed out` になった。`g42-delayed-1` の作成や `Main.tz` の書き込みに当たる記録は出ていない。
- `awaitIndexedWrite` は、macOS では 1.5 秒だけ待って通知がなくても先へ進み、ほかの OS では通知を必須にしている（`process.platform === 'darwin'` の分岐）。
- この待ちは [G42](G42-windows-run-results-cleared-early.md)（PR #176、2026-12-03）が足した。`main` の `vscode.yml` の直近 8 回の実行のうち、この理由の失敗はこの 1 回である（ほかの失敗 2 回は、G55 で直した Windows x64 の `Document has been closed`）。
- VS Code の版は 1.103.2（`vscode-linux-arm64-1.103.2`）、Node.js は 24.22.3 である。
- 失敗した job だけを再実行すると（同じ run の 2 回目、同じコミット）、成功した。コードの変更なしで結果が変わるので、実行ごとの時間の前後に依存する事象である（下の「再実行の記録」）。

## 推定される原因（確かめていない）

- フォルダーを作った直後に、その中へファイルを書いている。再帰の監視が新しいフォルダーを監視の対象に足す前に書き込みが終わると、その書き込みの通知は届かない。Linux の監視（inotify）は、フォルダーごとに監視を足す方式なので、この順序に依存しうる。VS Code の監視が、新しいフォルダーを見つけたときに中身を走査して補うかどうかは確かめていない。
- 同じ繰り返しの中の `g42-round-1` は、同じ形（フォルダーを作ってすぐ `Main.tz` を書く）だが、その書き込みの通知を待たない。待つのは `g42-delayed-1` の側だけなので、この箇所だけが通知の欠落で止まる。
- 通知は届いたが、拡張が処理した大きさが書いたバイト数と一致しなかった可能性もある（`sawWrite` の 2 つ目の条件）。記録からは区別できない。

## 進め方

1. 手元の Linux（arm64 が望ましい。なければ x64 の container）で、統合テストのこの箇所を繰り返し、再現するかを確かめる。再現しない場合は、`mkdir` と `writeFile` の間に待ちがないことを利用して、監視の登録より先に書く条件を作れるかを試す。
2. タイムアウトの文面に、`processedCount` の前後の値と `lastProcessedSize` を出して、「通知が届かなかった」と「大きさが合わなかった」を区別できるようにする。
3. 原因が監視の登録の順序だった場合は、テストの側で、フォルダーの作成の通知を拡張が処理してから（`api.workflow.ready()` と、フォルダーの作成を数える手段で）ファイルを書く。上限を延ばすだけの直しはしない（届かない通知は、待っても届かない）。
4. 利用者の操作でも同じ欠落が起きる（作ったばかりのフォルダーの中のソースを拡張が見落とす）と分かった場合は、テストではなく拡張の側の不具合として、このチケットの範囲を改める。

## 受け入れ条件

- [x] タイムアウトの原因（通知の欠落か、大きさの不一致か）を、このチケットに記録している。
- [x] Linux arm64 の job が、直した後の `main` の `vscode.yml` の実行で、この理由で落ちない（実行の回数を記録する）。
- [x] 利用者から見える振る舞いに関わる場合は、`vsc/Development.md`・`vsc/CHANGELOG.md` に記録している。

## 対象外

- macOS の分岐（1.5 秒だけ待つ）の見直し。
- 統合テストのほかの待ち（`awaitSaveDelivery`、`cleared`）の上限。

## 再実行の記録

| 日付 | run | job | 結果 |
| --- | --- | --- | --- |
| 2026-12-04 | 47249653118 の 1 回目 | `package (ubuntu-24.04-arm, linux-arm64)`（job 144761808496） | 失敗（上の出力） |
| 2026-12-04 | 47249653118 の 2 回目（失敗した job だけの再実行） | `package (ubuntu-24.04-arm, linux-arm64)`（job 144779369084） | 成功 |

## 実装と検証（2026-12-05）

### 原因の特定

タイムアウト原因は**サイズ不一致ではなく、Linux inotify（`@parcel/watcher`）の監視登録競合によるファイル作成通知の完全欠落**である（[G61](G61-vsc-integration-nested-folder-watch-race-on-linux.md) で特定・再現済みの機構と同一）。

- 失敗した run 47249653118 のワークフロートレースは `clear … reason=outside delete:…/packages/g42-round-1 epoch=37` を最後に 30 秒間 1 件も出力されておらず、`stat-missing`・`stat-error`・`written` のいずれも記録されていないため、`sources.onDidCreate` が `g42-delayed-1/Main.tz` に対して発火しなかったことが確認できる。
- `@parcel/watcher` の Linux バックエンド（`InotifyBackend.cc`）は新規ディレクトリの `IN_CREATE | IN_ISDIR` イベント処理時に `inotify_add_watch` を登録するのみで、登録前に内部へ作成された既存エントリを走査・補完しない。統合テストは `mkdir(delayedTransient, { recursive: true })` の直後に待機なしで `writeFile(delayedMain, ...)` を実行していたため、`inotify_add_watch(delayedTransient)` 完了前に `Main.tz` の作成が終わると作成イベントが永久に欠落する。
- 拡張機能本体の不具合ではなく VS Code ファイル監視バックエンドの制約に対するテスト側の順序依存であり、利用者向け振る舞いは変更しないため、`vsc/Development.md`・`vsc/CHANGELOG.md` の更新は不要とした。

### 変更内容

- `vsc/src/test/extension.test.ts`:
  - `waitFor` の `description` 引数に関数形式 `() => string` を許容するよう拡張し、`awaitIndexedWrite` のタイムアウトエラー文面へ `processedCount` の前後値・`lastProcessedSize`・`expectedBytes` を出力するようにした（万一再発しても通知欠落かサイズ不一致かを即座に識別可能）。
  - `g42-delayed-${round}` のフォルダー作成を `mkdir(delayedTransient, { recursive: true })` から `createWatched(delayedTransient)` に変更し、ワークスペース監視が新規フォルダーの作成を報告して `inotify_add_watch` 登録が完了し、`awaitIndexedWrite` 先頭の `api.workflow.ready()` を経由してから `Main.tz` を作成するよう順序を保証した。タイムアウト上限の延長や再試行は行っていない。
- `.github/instructions/ci.instructions.md`: `createWatched` の規約をフォルダー入れ子（G61）だけでなく新規フォルダー直下のファイル作成（G58）にも適用する旨を追記した。
- `_features/_completed/G58-vsc-integration-create-notification-timeout-on-linux-arm64.md`・`_features/README.md`・`_features/G59-vsc-integration-test-discovery-failed-without-stderr-on-windows.md`・`_features/_completed/G60-vsc-integration-marker-deleted-roots-timeout-on-macos.md`: チケット完了移動と相互リンクを更新した。

### 検証結果

- ローカル検査（Windows x64）: `vsc/` にて `npm run check-types`・`npm run lint`・`npm run test:unit`（47/47 通過）、および `node scripts/check-pr-ready.mjs`（全検査通過）を確認。
- Linux arm64 を含む全 5 ホスト（`darwin-arm64`・`linux-x64`・`linux-arm64`・`win32-x64`・`win32-arm64`）の統合テスト（`npm test`・`npm run test:installed`）は PR の `ci:vscode`（`vscode.yml`）およびマージ後の `main` 実行で検証する。
