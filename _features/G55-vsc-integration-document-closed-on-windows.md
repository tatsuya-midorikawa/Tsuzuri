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
| 2026-12-03 | `28a40cb6`（47099249374） | push | `580:43`（呼び出し元は `525:19`・`579:13`。1 回目と同じ位置） |

- 1 回目と 2 回目は別の位置である。出力された `VS Code:` の行はどちらも 12 行だった。3 回目（W43 のマージ後。W43 は `vsc/` を変えていない）は 1 回目と同じ位置で、`VS Code:` の行は数えていない。
- 2026-12-03 の run で、落ちる直前の拡張のログ（`[workflow …]` の行）は次の順だった。どれも `packages/app` の根の結果を消す記録である。
  - 08:55:47.940Z `reason=outside delete:…\packages\g42-round-1`
  - 08:55:48.790Z `reason=snapshot-write-outside file=…\packages\lib\Calc.tz`
  - 08:55:52.978Z `reason=outside edit:…\other\Main.tz`（この 0.04 秒後に `Document has been closed`）
- 最後の記録は `other/Main.tz` の編集で、G42 の往復の段（`g42-round-N` を作って消す段）の中か直後である。落ちた `save()` がソースのどの行かは、コンパイル後の行番号との対応を確かめていないので、特定していない。
- 起票の時点で、`main` の `vscode.yml` の直近 12 回の実行は、成功 9、失敗 2（1 回目と 2 回目）、実行中 1 だった。
- 同じエラーは G40 の作業でも 1 回記録されている（[G40](_completed/G40-fallback-root-client.md) の「1 回目は、G39 Phase 1 の部分（`assert.ok(await other.save())`）が `Error: Document has been closed` で落ちた」）。その箇所は、使う直前に `openTextDocument` で開き直す `liveOther` に直してある。

## 推定される原因（確かめていない）

G40 の作業で確かめたとおり、VS Code 1.103.2 は、拡張が `openTextDocument` で開いてエディターに表示していない文書の参照を 3 分で手放す。手放された `TextDocument` の `save()` は `Document has been closed` で失敗する。観測した 3 回がこの仕組みによるものかは、確かめていない。

- 統合テストは 1 つの `runSuite` の中で多くの文書を開き、後の段でも使い続ける。遅い runner では、開いてから使うまでが 3 分を超える。
- `liveOther` の直しは、その 1 つの文書だけを対象にしている。ほかの文書（`document`、`notes`、`library`、G42 の往復の中の `liveOther` 自身）には、同じ条件が残っている。
- 2026-12-03 の直前の記録が `other/Main.tz` の編集なので、`liveOther`（`other/Main.tz` を開き直した文書）自身が、G42 の往復の段の間に 3 分を超えた可能性がある。
- `openTextDocument` の直後の `save()` でも落ちうるか（開き直しと解放の競合）は分かっていない。

Windows x64 だけで起きている理由は確かめていない（統合テストの所要時間が長い runner、という以上の根拠はない）。

## 進め方

1. 失敗した 3 回のログで、落ちた `save()` と、その文書を開いた時刻からの経過を特定する（ソースマップか、`save()` の前に文書の名前と経過時間を出す行）。
2. 原因が解放までの時間なら、`save()` の前に文書が生きていることを保証する共通の関数（開き直してから編集と保存を行う。必要なら `showTextDocument` で表示して解放の対象から外す）に置き換える。対象は 1 か所ではなく、`runSuite` の中の全部の `save()` とする。
3. 開き直した直後でも落ちる場合は、その競合を再現する最小のテストを作り、拡張の側（文書を閉じる処理）が関わっていないことを確かめてから、テストの側で扱う。
4. 待ち時間や再試行の回数を増やして通すことはしない。

## 受け入れ条件

- [ ] 落ちた 3 回の `save()` の箇所と、文書が閉じた理由を特定して、このチケットに記録している。
- [ ] `runSuite` の中の `save()` が、開いてからの時間に依らない形になっている。
- [ ] `vscode.yml` の Windows x64 の統合テストが、直した後の `main` の 10 回の実行で、このエラーで落ちない。
- [ ] 拡張の振る舞いを変えたときは `vsc/Development.md`・`vsc/CHANGELOG.md` を更新している。

## 対象外

- 削除の途中のフォルダーがテストの根として残る問題（[G43](G43-reroot-during-recursive-delete.md)）。
- 統合テストの分割や所要時間の短縮。
