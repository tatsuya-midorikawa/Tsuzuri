# G60: VS Code 拡張の統合テストが、手元の macOS arm64 で `Timed out: the roots after the marker was deleted` により落ちることがある

| 項目 | 内容 |
| --- | --- |
| ID | G60 |
| 優先度 | P3（手元の macOS arm64 の繰り返しの実行でだけ観測した。`vscode.yml` の実行では観測していない。拡張の振る舞いの誤りか、テストの側の問題かは分かっていない。手元の `npm test` が落ち、実行し直しになる） |
| 規模 | S（`vsc/src/test/extension.test.ts` の G40 D4 の段。原因が拡張の側にあった場合は別に見積もる） |
| 依存 | – |
| 後続 | – |
| 関連 | [G43](G43-reroot-during-recursive-delete.md)（検証中にこの失敗を見つけたチケット）, [G40](G40-fallback-root-client.md)（この検査を足したチケット）, [G55](G55-vsc-integration-document-closed-on-windows.md)（統合テストが保持した文書が閉じられる別の事象）, [G58](../G58-vsc-integration-create-notification-timeout-on-linux-arm64.md)（同じ統合テストの別の待ちの失敗）, [G61](G61-vsc-integration-nested-folder-watch-race-on-linux.md)（同じ段の別の待ちの失敗） |
| 状態 | done（2026-12-05。統合テストの `opened` は、ファイルをプレビューでないエディターで開く。VS Code は、キーボードのフォーカスを持つエディターがないとき、次に開いたファイルでプレビューのエディターを置き換え、文書が閉じていた） |
| 起票 | 2026-12-04（G43 の検証で、統合テストの 6 つ目の段までを手元で 63 回繰り返して観測。`origin/main` の `7e8cc58e`、macOS arm64（Apple M1 Max）、VS Code 1.103.2、Node.js 20.19.6） |
| 承認 | 不要（テストの直し。拡張の振る舞いを変えるときは `vsc/Development.md`・`vsc/CHANGELOG.md` に記録する） |
| 改善する劣位 | 開発: 手元の `npm test` が、VS Code のウィンドウが背面にあるときに、製品の不具合ではない理由で落ちる |
| 主な影響ファイル | `vsc/src/test/extension.test.ts`, `.github/instructions/ci.instructions.md` |

## 観測

- 統合テスト（`(cd vsc) npm test`）を、`VS Code: unsaved formatting, standard-library completion, and copy inlay hints passed.` の出力の直後で終わるように一時的に変えて 63 回実行した（G43 が足した段を実行する形が 29 回、`origin/main` と同じ形が 34 回）。そのうち 6 回が、次の出力で終了コード 1 になった（G43 の段を実行する形で 5 回、`origin/main` と同じ形で 1 回）。56 回は通過し、1 回は遅延のため途中で止めた（下の「関連する観測」）。

  ```text
  Error: Timed out: the roots after the marker was deleted
  ```

- 落ちた待ちは、G40 D4 の段の次の箇所である（`origin/main` の `vsc/src/test/extension.test.ts` の 155〜157 行）。G43 が足した段より前にあるので、G43 の段の有無はこの待ちの前の実行に影響しない。

  ```ts
  await rm(path.join(loose, 'Main.tz'));
  await waitFor('the roots after the marker was deleted', () => api.clients.has(scratch) && api.testing.roots.has(scratch)
  	&& selector(loose)?.endsWith('/loose/*.{tz,tt,tc}') ? true : undefined);
  ```

- `origin/main` と同じ形で落ちた 1 回について、上限（30 秒）の時点と、その 5 秒後の状態を出力した（どちらも同じ）。`loose/Main.tz` は削除済みで、`loose` のクライアントは残る根の selector（`<loose>/*.{tz,tt,tc}`）で起動し直されていた。`loose/scratch` には、クライアントもテストの根も無かった。つまり、印の削除の後の決め直しは実行されたが、開いているはずの文書 `scratch/Try.tz` を数えていない。

  ```text
  clients: project # [one], other, loose/App, loose2, loose2/App, loose
  roots:   project # [one], other, loose, loose2, loose/App, loose2/App
  selector(loose): <loose>/*.{tz,tt,tc}
  loose/Main.tz: 存在しない
  ```

- 落ちた回は時間的に集まっていた（連続した 12 回の中の 4 回など）。実行中、この機械は利用者がほかのアプリケーションを操作しており、統合テストの VS Code のウィンドウは前面にあるとは限らなかった。
- `vscode.yml` の 2026-11-30 以降の 76 回の実行に、この理由の失敗は無い。

### 関連する観測（原因は分かっていない）

- 統合テストの全体を実行した 1 回（G43 の段を実行する形）が、`VS Code: renaming or deleting a file or folder that is not open clears its language server diagnostics.` の出力の後（整形・補完・inlay hint の段）で、出力も例外も出さずに 18 分止まり、手で止めた。この段の `executeCommand` と `insertSnippet`・`save` には上限が無い。VS Code と言語サーバーのプロセスは残っていて、コンパイラのプロセスは動いていなかった。同じ段は、その後の 58 回（全体の 2 回と、上の 63 回のうちこの段に届いた 56 回）では止まっていない。
- 上の 63 回のうちの 1 回（G43 の段を実行する形）は、全体が通常の 10 倍以上遅かった（VS Code の起動から印の削除までが 157 秒。ほかの回は、`npm test` の全体が 20〜65 秒）。上限には達しておらず、繰り返しの側の 200 秒の見張りが、`demo`・`gone` の発見の 6 秒後に止めた。

## 推定される原因（起票時。確かめていない）

- `scratch/Try.tz` の文書が、決め直しの時点で閉じられていた。統合テストの `opened` は、`vscode.open`（プレビューのタブ）の後に `vscode.workspace.openTextDocument` を呼ぶ。次の `opened` がプレビューのタブを置き換えると、エディターが持つ参照は無くなる。`openTextDocument` が、拡張ホストが既に知っている文書を返した場合は、拡張の側の参照（G55 で確かめた、読み込みから 3 分の保持）が作られず、文書が閉じられうる。拡張ホストが文書を知る前に `openTextDocument` が届いた場合は参照が作られ、文書は残る。どちらになるかは、時間の前後に依存しうる。
- 止まった 1 回と遅かった 1 回は、ウィンドウがほかのウィンドウに隠れているあいだの、macOS による処理の抑制（App Nap）か、共有機の負荷（1 分の load average は 20〜250）の可能性がある。CI の runner では観測していない。

## 進め方

1. この待ちの上限の文面に、`api.clients`・`api.testing.roots` の一覧、`vscode.workspace.textDocuments` の Tsuzuri の文書、開いているタブを出して、文書が閉じられていたかを確かめる。
2. 文書が閉じられていた場合は、`opened` を、プレビューでないタブで開く（`vscode.window.showTextDocument(document, { preview: false })`）か、待ちの前に `scratch/Try.tz` を開き直す形にする。拡張は、開いていない文書に根を作らない（G40 の仕様のとおり）ので、拡張は変えない。
3. 文書が開いていたのに数えられていなかった場合は、拡張の `open`・`usedRoots` の側の不具合として、このチケットの範囲を改める。
4. 止まった事象は、再現した場合に、止まっている呼び出し（上限の無い `executeCommand`・`insertSnippet`・`save` のどれか）を出力で特定してから、別に扱うかを決める。

## 原因（2026-12-05 に特定）

上限に達したのは、`scratch/Try.tz` の文書が閉じられていたからである。拡張は、開いていない文書に根を作らない（G40 の仕様のとおり）。開いている文書を数えなかったのではない。

- 文書が閉じる仕組み（VS Code 1.103.2 のコードで確かめた）:
  - 統合テストの `opened` は、`vscode.open` でファイルを開いてから `openTextDocument` を呼ぶ。引数が URI だけの `vscode.open` は、`_workbench.open` から opener を通って `openCodeEditor` を呼ぶ。このとき起点として渡すのは、キーボードのフォーカスを持つコードエディター（`getFocusedCodeEditor()`）である。
  - `openCodeEditor` は、`workbench.editor.enablePreviewFromCodeNavigation` が既定の `false` で、起点のエディターがあれば、そのグループのアクティブなエディター（直前のプレビュー）を固定（pin）してから開く。起点がなければ固定しないので、新しいプレビューが直前のプレビューを置き換える。
  - 置き換えられたエディターの文書は、ほかに参照がなければ閉じる。`opened` の `openTextDocument` は、拡張ホストが既に知っている文書をそのまま返し、参照を作らない（[G55](G55-vsc-integration-document-closed-on-windows.md) で確かめた仕組み）。
  - したがって、`loose/App/Main.tz` を開く時点でフォーカスを持つエディターがないと、`scratch/Try.tz` のプレビューが置き換えられ、その文書が閉じる。ウィンドウが背面にあるときがこれに当たる。印の削除の後の決め直しは、開いている文書から `scratch` を根にしないので、この待ちが上限に達する。起票時に観測した失敗は、利用者がほかのアプリケーションを操作していた時間に集まっていた。`vscode.yml` の runner では、この理由の失敗を観測していない（runner には統合テストの VS Code のほかに操作されるアプリケーションがなく、エディターがフォーカスを保つためと考えられる。確かめていない）。
- 再現（直す前のテストに、一時的な記録を足した形）: `opened` の前に `workbench.action.focusActivityBar` でフォーカスをエディターの外へ移して、背面のウィンドウと同じ状態を作った。移したのは `loose/App/Main.tz` を開く前だけである。
  - 10 回とも、起票時と同じ `Timed out: the roots after the marker was deleted` で落ちた。上限の時点の状態も起票時と同じだった（clients が `project # [one]`・`other`・`loose/App`・`loose2`・`loose2/App`・`loose`、roots が `project # [one]`・`other`・`loose`・`loose2`・`loose/App`・`loose2/App`）。`Tsuzuri` の文書の一覧に `scratch/Try.tz` はなかった。
  - どの回でも、`scratch/Try.tz` のプレビューのタブが閉じた 7〜9 ms 後に文書が閉じた。`openTextDocument` が参照を作っていれば、文書は 3 分のあいだ残るはずである。起票時の推定のうち「拡張ホストが文書を知る前に `openTextDocument` が届けば参照が作られる」は、この 10 回では一度も起きなかった。
  - フォーカスを移さない形では 3 回とも通過した。どの回でも、次のファイルを開く時点で直前のプレビューが固定された（タブの変化の事象で、プレビューでなくなった）。
  - すべての `opened` の前にフォーカスを移すと、5 回のうち 3 回は 1 つ前の待ち（`the roots after a marker was created`）で落ちた。最後に開いた `loose2/App/Main.tz` のほかは、プレビューのタブがすべて置き換えられて閉じたためである。残る 2 回は通過したが、これはプレビューが固定され、フォーカスの移動が効いていなかった回である。

## 実装と検証（2026-12-05）

- `vsc/src/test/extension.test.ts` の `opened` を `vscode.window.showTextDocument(target, { preview: false })` にした。G40 の段で開く各ファイルは、それぞれのエディターで、統合テストの終わりまで開いたままになる。進め方 2 の 1 つ目の案で、委任で決定した。理由は 2 つある。① 印の作成と削除の待ちは `loose/Notes.tz` の文書にもよるので、待ちの前に `scratch/Try.tz` だけを開き直す案では足りない。② この案は、フォーカスにも時間の前後にもよらない。拡張は変えない。
- [G43](G43-reroot-during-recursive-delete.md) は、`demo/Main.tz` だけをプレビューでないエディターで開き直していた。`opened` が同じことをするようになったので、その行は外した。
- [G55](G55-vsc-integration-document-closed-on-windows.md) は、`showTextDocument` で表示して文書が閉じるのを防ぐ方法を採らなかった。理由は「拡張はタブと表示中のエディターを読み、検査の条件が変わる」だった。今の拡張が読むのは `activeTextEditor` だけである（`extension.ts`・`testing.ts`・`workflow.ts`）。`vscode.open` も `showTextDocument` も開いたファイルをアクティブにするので、検査の条件は変わらない。G55 の直し（段をまたいで `TextDocument` を保持せず、URI から取り直す）は、そのまま残す。
- `.github/instructions/ci.instructions.md` の VS Code の統合テストの教訓に、開いたままにする文書はプレビューでないエディターで開くことを足した。
- 検証（macOS arm64、Apple M1 Max、VS Code 1.103.2、Node.js 20.19.6。共有機で、ほかの worktree のリリースビルドと計測が同時に動き、1 分の load average は 40〜150。各回は `node scripts/slot.mjs` の枠の中で実行した）:

| 形 | フォーカス | 回数 | `the roots after the marker was deleted` の上限 |
| --- | --- | ---: | ---: |
| 直す前 | `loose/App/Main.tz` を開く前に外へ移す | 10 | 10 |
| 直す前 | すべての `opened` の前に外へ移す | 5 | 0（3 回は 1 つ前の待ちで落ちた） |
| 直す前 | 移さない | 3 | 0 |
| 直した後 | `loose/App/Main.tz` を開く前に外へ移す | 60 | 0 |
| 直した後 | すべての `opened` の前に外へ移す | 5 | 0（1 つ前の待ちも 0） |
| 直した後 | 移さない | 5 | 0 |

- 直した後の通常の `npm test`（全体）: 1 回実行して通過した（17 の `VS Code:` 行と `All Tsuzuri VS Code integration checks passed.`、終了コード 0）。
- 直した後の回では、どの回でも `scratch/Try.tz` の文書は閉じず、タブは初めからプレビューでなかった。
- 統合テストが終わった後に、VS Code の主プロセスがすぐに終わらない回があった（拡張ホストは終了コード 0 で終わっていた）。この変更とは関係しない。根拠は、直す前にも起きていたことと、標準エラーに `ptyHost was unable to resolve shell environment` が出た回があることである。負荷の高い時間（1 分の load average が 100 を超えた）に集中していた。
  - 直す前は 18 回のうち 7 回が 90 秒の見張りで止まった（通過した 5 回のうち 1 回、落ちた 13 回のうち 6 回）。
  - 直した後は、フォーカスを `loose/App/Main.tz` の前に移した 60 回のうち 14 回が 90 秒の見張りで止まった。ほかの 2 つの形の 10 回は、結果の行から 15 秒たっても終わらなければ止める形で実行し、9 回を止めた。
- 「関連する観測」の停止（整形・補完・inlay hint の段）と遅い回は、上の繰り返しと全体の実行では再現しなかった。進め方 4 のとおり、再現した場合に扱う。

## 受け入れ条件

- [x] 上限に達した原因（文書が閉じられていたか、数えられていなかったか）を、このチケットに記録している（「原因」。閉じられていた）。
- [x] 直した後、手元の macOS arm64 で、G40 D4 の段までの繰り返し（60 回以上）が、この理由で落ちない（回数を記録する）（「実装と検証」）。

## 対象外

- 上限を延ばすだけの直し（5 秒後も状態は変わらなかった）。
- `Timed out: create notification of g42-delayed-1`（[G58](../G58-vsc-integration-create-notification-timeout-on-linux-arm64.md)）。
