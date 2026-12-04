# G60: VS Code 拡張の統合テストが、手元の macOS arm64 で `Timed out: the roots after the marker was deleted` により落ちることがある

| 項目 | 内容 |
| --- | --- |
| ID | G60 |
| 優先度 | P3（手元の macOS arm64 の繰り返しの実行でだけ観測した。`vscode.yml` の実行では観測していない。拡張の振る舞いの誤りか、テストの側の問題かは分かっていない。手元の `npm test` が落ち、実行し直しになる） |
| 規模 | S（`vsc/src/test/extension.test.ts` の G40 D4 の段。原因が拡張の側にあった場合は別に見積もる） |
| 依存 | – |
| 後続 | – |
| 関連 | [G43](_completed/G43-reroot-during-recursive-delete.md)（検証中にこの失敗を見つけたチケット）, [G40](_completed/G40-fallback-root-client.md)（この検査を足したチケット）, [G55](_completed/G55-vsc-integration-document-closed-on-windows.md)（統合テストが保持した文書が閉じられる別の事象）, [G58](G58-vsc-integration-create-notification-timeout-on-linux-arm64.md)（同じ統合テストの別の待ちの失敗） |
| 状態 | todo |
| 起票 | 2026-12-04（G43 の検証で、統合テストの 6 つ目の段までを手元で 63 回繰り返して観測。`origin/main` の `7e8cc58e`、macOS arm64（Apple M1 Max）、VS Code 1.103.2、Node.js 20.19.6） |
| 承認 | 不要（テストの直し。拡張の振る舞いを変えるときは `vsc/Development.md`・`vsc/CHANGELOG.md` に記録する） |
| 主な影響ファイル | `vsc/src/test/extension.test.ts`, `vsc/src/extension.ts`・`vsc/src/testing.ts`（原因が拡張の側にあった場合） |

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

## 推定される原因（確かめていない）

- `scratch/Try.tz` の文書が、決め直しの時点で閉じられていた。統合テストの `opened` は、`vscode.open`（プレビューのタブ）の後に `vscode.workspace.openTextDocument` を呼ぶ。次の `opened` がプレビューのタブを置き換えると、エディターが持つ参照は無くなる。`openTextDocument` が、拡張ホストが既に知っている文書を返した場合は、拡張の側の参照（G55 で確かめた、読み込みから 3 分の保持）が作られず、文書が閉じられうる。拡張ホストが文書を知る前に `openTextDocument` が届いた場合は参照が作られ、文書は残る。どちらになるかは、時間の前後に依存しうる。
- 止まった 1 回と遅かった 1 回は、ウィンドウがほかのウィンドウに隠れているあいだの、macOS による処理の抑制（App Nap）か、共有機の負荷（1 分の load average は 20〜250）の可能性がある。CI の runner では観測していない。

## 進め方

1. この待ちの上限の文面に、`api.clients`・`api.testing.roots` の一覧、`vscode.workspace.textDocuments` の Tsuzuri の文書、開いているタブを出して、文書が閉じられていたかを確かめる。
2. 文書が閉じられていた場合は、`opened` を、プレビューでないタブで開く（`vscode.window.showTextDocument(document, { preview: false })`）か、待ちの前に `scratch/Try.tz` を開き直す形にする。拡張は、開いていない文書に根を作らない（G40 の仕様のとおり）ので、拡張は変えない。
3. 文書が開いていたのに数えられていなかった場合は、拡張の `open`・`usedRoots` の側の不具合として、このチケットの範囲を改める。
4. 止まった事象は、再現した場合に、止まっている呼び出し（上限の無い `executeCommand`・`insertSnippet`・`save` のどれか）を出力で特定してから、別に扱うかを決める。

## 受け入れ条件

- [ ] 上限に達した原因（文書が閉じられていたか、数えられていなかったか）を、このチケットに記録している。
- [ ] 直した後、手元の macOS arm64 で、G40 D4 の段までの繰り返し（60 回以上）が、この理由で落ちない（回数を記録する）。

## 対象外

- 上限を延ばすだけの直し（5 秒後も状態は変わらなかった）。
- `Timed out: create notification of g42-delayed-1`（[G58](G58-vsc-integration-create-notification-timeout-on-linux-arm64.md)）。
