# G55: VS Code 拡張の統合テストが、Windows x64 の runner で `Document has been closed` により落ちることがある

| 項目 | 内容 |
| --- | --- |
| ID | G55 |
| 優先度 | P3（拡張の振る舞いは正しく、テストの側の問題と推定している。`main` の `vscode.yml` の `package (windows-2022, win32-x64)` が落ち、その job の VSIX が作られず、再実行に 80 分前後かかる） |
| 規模 | S（`vsc/src/test/extension.test.ts` の、長く開いたままの文書を `save()` する箇所） |
| 依存 | G40（done）, G42（done） |
| 後続 | – |
| 状態 | todo |
| 起票 | 2026-12-03（PB23 のマージ後の `main` `4ea2176f` で、手動起動した `vscode.yml` の Windows x64 の job が落ちた（run 47058583145）。前日の `main` `8e7debc0` の push の run 46933966447 でも同じ job が同じエラーで落ちていた。TZ16・PB23・PB16 は `vsc/` を変えていない） |
| 承認 | 不要（テストの直し。拡張の振る舞いを変えるときは `vsc/Development.md`・`vsc/CHANGELOG.md` に記録する） |
| 改善する劣位 | CI: `vscode.yml` の Windows x64 の統合テストが、製品の不具合ではない理由で時々落ちる |
| 手本にする既存実装 | `vsc/src/test/extension.test.ts` の `liveOther`（G40 の作業で入れた、使う直前に文書を開き直す形） |
| 主な影響ファイル | `vsc/src/test/extension.test.ts` |

## 観測

どちらも `package (windows-2022, win32-x64)` の手順 `VS Code integration on Windows and macOS` で、`vscode.TextDocument.save()` が `Error: Document has been closed` を投げて、テストのプロセスが終了コード 1 で終わった。同じ run のほかの 4 環境（linux-x64、linux-arm64、darwin-arm64、win32-arm64）は成功している。

| 日付 | `main` のコミット（run） | 契機 | 落ちた位置（`vsc/out/test/extension.test.js`） |
| --- | --- | --- | --- |
| 2026-12-02 | `8e7debc0`（46933966447） | push | `580:43`（呼び出し元は `525:19`・`579:13`） |
| 2026-12-03 | `4ea2176f`（47058583145） | workflow_dispatch | `runSuite` の `624:29` |

- 2 回は別の位置である。出力された `VS Code:` の行はどちらも 12 行だった。
- 2026-12-03 の run では、落ちる直前のログが「`packages/app` の根の結果を、根の外の削除で消す」「根の外の編集で消す」の順で、`extension.test.ts` の「VS Code reports a deleted folder as one event of the folder」の後の `library.save()` の位置と合う（コンパイル後の行番号との対応は確かめていない）。
- `main` の `vscode.yml` の直近 12 回の実行では、成功 9、失敗 2（この 2 回）、実行中 1 である。
- 同じエラーは G40 の作業でも 1 回記録されている（[G40](_completed/G40-fallback-root-client.md) の「1 回目は、G39 Phase 1 の部分（`assert.ok(await other.save())`）が `Error: Document has been closed` で落ちた」）。その箇所は、使う直前に `openTextDocument` で開き直す `liveOther` に直してある。

## 推定される原因（確かめていない）

G40 の作業で確かめたとおり、VS Code 1.103.2 は、拡張が `openTextDocument` で開いてエディターに表示していない文書の参照を 3 分で手放す。手放された `TextDocument` の `save()` は `Document has been closed` で失敗する。今回の 2 回がこの仕組みによるものかは、確かめていない。

- 統合テストは 1 つの `runSuite` の中で多くの文書を開き、後の段でも使い続ける。遅い runner では、開いてから使うまでが 3 分を超える。
- `liveOther` の直しは、その 1 つの文書だけを対象にしている。ほかの文書（`document`、`notes`、`library`、G42 の往復の中の `liveOther` 自身）には、同じ条件が残っている。
- `openTextDocument` の直後の `save()` でも落ちうるか（開き直しと解放の競合）は分かっていない。2026-12-03 の位置が `library.save()` なら、`library` は直前に開いているので、この場合に当たる。

Windows x64 だけで起きている理由は確かめていない（統合テストの所要時間が長い runner、という以上の根拠はない）。

## 進め方

1. 失敗した 2 回のログで、落ちた `save()` と、その文書を開いた時刻からの経過を特定する（ソースマップか、`save()` の前に文書の名前と経過時間を出す行）。
2. 原因が解放までの時間なら、`save()` の前に文書が生きていることを保証する共通の関数（開き直してから編集と保存を行う。必要なら `showTextDocument` で表示して解放の対象から外す）に置き換える。対象は 1 か所ではなく、`runSuite` の中の全部の `save()` とする。
3. 開き直した直後でも落ちる場合は、その競合を再現する最小のテストを作り、拡張の側（文書を閉じる処理）が関わっていないことを確かめてから、テストの側で扱う。
4. 待ち時間や再試行の回数を増やして通すことはしない。

## 受け入れ条件

- [ ] 落ちた 2 回の `save()` の箇所と、文書が閉じた理由を特定して、このチケットに記録している。
- [ ] `runSuite` の中の `save()` が、開いてからの時間に依らない形になっている。
- [ ] `vscode.yml` の Windows x64 の統合テストが、直した後の `main` の 10 回の実行で、このエラーで落ちない。
- [ ] 拡張の振る舞いを変えたときは `vsc/Development.md`・`vsc/CHANGELOG.md` を更新している。

## 対象外

- 削除の途中のフォルダーがテストの根として残る問題（[G43](G43-reroot-during-recursive-delete.md)）。
- 統合テストの分割や所要時間の短縮。
