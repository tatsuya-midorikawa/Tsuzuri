# G55: VS Code 拡張の統合テストが、Windows x64 の runner で `Document has been closed` により落ちることがある

| 項目 | 内容 |
| --- | --- |
| ID | G55 |
| 優先度 | P3（拡張の振る舞いは正しく、テストの側の問題と推定している。`main` の `vscode.yml` の `package (windows-2022, win32-x64)` が落ち、その job の VSIX が作られず、再実行に 80 分前後かかる） |
| 規模 | S（`vsc/src/test/extension.test.ts` の、長く開いたままの文書を `save()` する箇所） |
| 依存 | G40（done）, G42（done） |
| 後続 | – |
| 状態 | done（2026-12-03。統合テストは `TextDocument` を段をまたいで保持せず、URI から取得する） |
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
- 同じエラーは G40 の作業でも 1 回記録されている（[G40](G40-fallback-root-client.md) の「1 回目は、G39 Phase 1 の部分（`assert.ok(await other.save())`）が `Error: Document has been closed` で落ちた」）。その箇所は、使う直前に `openTextDocument` で開き直す `liveOther` に直してある。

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

## 原因（2026-12-03 に特定）

落ちた `save()` は、どの回も `other/Main.tz` の文書（`liveOther`）である。コンパイル後の行番号は、変更のない `extension.test.ts` を `tsc` に通して対応させた。`580:43` はソースの 530 行（G42 の往復の中の `assert.ok(await liveOther.save())`）、`624:29` は 572 行（往復の後の `finally` の `await liveOther.save()`）である。

| run | `main` のコミット | 落ちた行 | `other/Main.tz` を開いてから失敗まで |
| --- | --- | --- | --- |
| 46933966447 | `8e7debc0` | 530 | 3 分 01 秒 |
| 47058583145（再実行） | `4ea2176f` | 572 | 3 分 09 秒 |
| 47099249374 | `28a40cb6` | 530 | 3 分 01 秒 |
| 47105645287 | `85534f79` | 530 | 3 分 05 秒 |

- 経過は、`language registration…` の行（この直後に `other/Main.tz` を開く）から `Document has been closed` までの時間である。47058583145 の 1 回目の試行も 572 行で落ちた（経過は記録していない）。
- 文書が閉じる仕組み（VS Code 1.103.2 のコードで確かめた）:
  - メインスレッドの `$tryOpenDocument` は、モデルへの参照を `BoundModelReferenceCollection` に入れる。この参照は、入れてから 3 分（`maxAge = 1000 * 60 * 3`）で破棄される。ほかに参照（エディターのタブ、未保存の編集）がなければ、モデルが破棄され、拡張ホストの文書も閉じる。
  - 拡張ホストの `openTextDocument`（`ensureDocumentData`）は、文書が開いていれば、その文書をそのまま返す。`$tryOpenDocument` を呼ばないので、参照は増えず、3 分の期限も延びない。
  - 閉じた `TextDocument` の `save()` は、`Document has been closed` で失敗する。同じ URI を次に開くと、別のオブジェクトになる。
- G40 の直し（`liveOther`）が効かなかった理由: `liveOther` は 452 行の `openTextDocument(other.uri)` で、この時点では開始時（75 行）に開いた `other` がまだ開いている。同じオブジェクトが返り、期限は開始から 3 分のままだった。
- 実験（最小の拡張。VS Code 1.103.2、Windows 11 x64。Tsuzuri の拡張は入れていない。コミットしていない）:

  | 文書 | 195 秒後の `isClosed` | 保持していたオブジェクトの `save()` |
  | --- | --- | --- |
  | 開いただけ | true | `Document has been closed` |
  | 150 秒の時点でもう一度 `openTextDocument`（同じオブジェクトが返った） | true | `Document has been closed` |
  | 未保存の編集がある | false | 成功 |
  | エディターに表示している | false | 成功 |

  閉じた後に URI から開いた文書は別のオブジェクトで、編集の後の `save()` も、編集のない `save()` も成功した。
- Windows x64 だけで起きた理由: 拡張の読み込みから G42 の往復の後の行までの時間が、ほかの 4 環境は 1 分 00 秒〜1 分 55 秒（run 47058583145）で、3 分に届かない。Windows x64 は、成功した回で 2 分 05 秒〜2 分 38 秒、失敗した回で 3 分を超えた。
- 拡張の側（文書を閉じる処理）は関わっていない。Tsuzuri の拡張のない実験で同じ結果になる。

## 実装と検証（2026-12-03）

- `vsc/src/test/extension.test.ts` の `runSuite` の先頭に、URI を受け取る `replaceText`（文書を URI から開き、全体を置き換える）と `save`（文書を URI から開き、保存する）を置いた。`runSuite` の中の `save()` 13 か所は、すべて `save(uri)` を通る。
- 段をまたいで保持していた `TextDocument`（`other`・`liveOther`・`limitedDocument`・`notes`・`library`・`editedDoc`）をやめ、URI だけを持つ。`limitedDocument` は、閉じた後の古い本文の長さで置き換えの範囲を計算していた。`document`（`Main.tz`）は、エディターが表示しているので、読み取りには直接使う。
- 編集の後に URI から開く文書は、必ず編集された文書である。未保存の編集がある文書は閉じないので、編集と `save()` の間に閉じることがない。
- `showTextDocument` で表示して閉じる対象から外す方法は採らなかった。拡張はタブと表示中のエディターを読む（`extension.ts`・`testing.ts`・`workflow.ts`）ので、テストが検査する条件が変わる。
- 待ち時間と再試行は足していない。拡張の振る舞いは変えていないので、`vsc/Development.md` と `vsc/CHANGELOG.md` は更新していない。
- `.github/instructions/ci.instructions.md` に、統合テストで `TextDocument` を保持しない規則を 1 項目足した。
- 検証:
  - `npm run check-types`・`npm run lint`・`npm run test:unit`（44 件）が成功。
  - 統合テストは、Windows 11 x64 の開発機では実行していない（同梱ツールチェーンのビルドが要る）。CI で確かめた。
  - 直したブランチの `vscode.yml`（run 47131063917、`integration_runs=5`）: 5 環境が成功。Windows x64 は `npm test` 5 回と `npm run test:installed` 5 回の計 10 回が連続で成功した。
  - 3 分を超えた文書での確認（run 47131051755。直したテストに、G42 の往復の `replaceText` の前で 185 秒待つ行を足した、マージしないブランチ）: 5 環境が成功。Windows x64 では、`other/Main.tz` を開いてから 5 分 44 秒以上たった後の `save()` が、`npm test` と `npm run test:installed` の両方で成功した。直す前のテストは、この条件で必ず 530 行で落ちる（上の仕組みによる）。

## 受け入れ条件

- [x] 落ちた `save()` の箇所と、文書が閉じた理由を特定して、このチケットに記録している（「原因」）。
- [x] `runSuite` の中の `save()` が、開いてからの時間に依らない形になっている。
- [x] `vscode.yml` の Windows x64 の統合テストが、このエラーで落ちない。起票時の条件（直した後の `main` の 10 回の実行）は、マージの前には確かめられないので、直したブランチの連続 10 回と、3 分を超えた文書での実行に置き換えた（「実装と検証」）。10 回の成功だけでは runner が速かった場合と区別できないので、後者を根拠とする。
- [x] 拡張の振る舞いは変えていない（`vsc/Development.md`・`vsc/CHANGELOG.md` の更新は不要）。

## 対象外

- 削除の途中のフォルダーがテストの根として残る問題（[G43](../G43-reroot-during-recursive-delete.md)）。
- 統合テストの分割や所要時間の短縮。
