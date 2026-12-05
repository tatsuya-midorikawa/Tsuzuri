# G59: VS Code 拡張の統合テストが、Windows x64 の runner で `Test discovery failed.`（標準エラーが空のテスト発見の失敗）により落ちることがある

| 項目 | 内容 |
| --- | --- |
| ID | G59 |
| 優先度 | P3（観測は 1 回。コンパイラが標準エラーを残さずに 0 以外で終了したのか、プロセスが外部から終了させられたのかは分かっていない。`main` の `vscode.yml` の `package (windows-2022, win32-x64)` が落ち、その job の VSIX が作られない） |
| 規模 | S（`vsc/src/testing.ts` の `DiscoveryError` に終了コードを含める。原因がコンパイラの側にあった場合は別に見積もる） |
| 依存 | – |
| 後続 | – |
| 関連 | [G43](_completed/G43-reroot-during-recursive-delete.md)（調査中にこの失敗を見つけたチケット）, [G57](_completed/G57-analysis-determinism-test-aborts-without-stderr.md)（標準エラーを残さない異常終了の別の観測）, [G55](_completed/G55-vsc-integration-document-closed-on-windows.md)（同じ統合テストの別の不安定さ） |
| 状態 | todo |
| 起票 | 2026-12-04（G43 の着手時に、2026-11-30 以降の `vscode.yml` の失敗 10 回の理由を確認していて発見。`main` の `47493d71`（PR #191 のマージ）の run 47120388372。PR #191 はチケットと文書だけを変えており、`vsc/` と `src/` は変えていない） |
| 承認 | 不要（診断の文面への終了コードの追加とテストの直し。拡張の振る舞いを変えるときは `vsc/Development.md`・`vsc/CHANGELOG.md` に記録する） |
| 主な影響ファイル | `vsc/src/testing.ts`, `vsc/src/core.ts`（`runProcess` の結果に終了シグナルを含める場合）, `vsc/src/test/extension.test.ts` |

## 観測

- `main` の `47493d71` の push で起動した `vscode.yml`（run 47120388372、1 回目）で、job `package (windows-2022, win32-x64)`（job 144302516314）の `npm test`（開発フォルダーの拡張を読み込む統合テスト）が、次の出力で終了コード 1 になった。ほかの 4 つの job（`linux-x64`・`linux-arm64`・`darwin-arm64`・`win32-arm64`）は成功した。再実行はしていない。次の `main` の run 47121339451（`c4f5bc7b`）は 5 環境とも成功した。

  ```text
  Error: Test discovery failed.
  	at d:\a\Tsuzuri\Tsuzuri\vsc\dist\extension.js:23990:17
  	at async Object.discover (d:\a\Tsuzuri\Tsuzuri\vsc\dist\extension.js:24037:7)
  	at async runSuite (d:\a\Tsuzuri\Tsuzuri\vsc\out\test\extension.test.js:186:5)
  	at async Object.run (d:\a\Tsuzuri\Tsuzuri\vsc\out\test\extension.test.js:67:9)
  ```

- 落ちた呼び出しは、`vsc/src/test/extension.test.ts` の G40 D4 の段の `await api.testing.discover(gone)` である（`47493d71` の 163 行。コンパイルした `extension.test.js` はソースより 23 行後ろにずれるので、186 行に当たる。直前の 185 行の `await api.testing.discover(demo)` は成功している）。`gone` は、ワークスペースのフォルダー `loose` の下に作ったばかりの印のないフォルダーで、中身は `Other.tz`（`fn o() -> i64 { 1 }`）だけである。直前に `Other.tz` を開き、ホバーが返るまで待っているので、`gone` の言語サーバーは動いている。
- `Test discovery failed.` は、`vsc/src/testing.ts` の `DiscoveryError` が、コンパイラ（`tsuzuri test <root> --list --json`）の標準エラーが空のときに使う文面である。`discover` は `result.code !== 0` のときにこの例外を投げる。上限（60 秒）と取り消しは `runProcess` が別の文面（`Compiler operation timed out.`・`Operation cancelled.`）で拒否するので、この失敗は「コンパイラのプロセスが、標準エラーに何も書かずに 0 以外の終了コード（またはシグナル）で終了した」ことを示す。終了コードは文面に出ないので、分かっていない。
- 直前の出力 `VS Code: a folder with a package gives each file one client, and a remaining root serves only its own files.`（14:04:02.654）から失敗（14:04:05.914）まで 3.3 秒で、そのあいだに印の作成と削除の決め直し、`demo`・`gone` の作成、2 つのホバーの待ち、`demo` の発見が入る。
- VS Code の版は 1.103.2、Node.js は 24.22.3 である。
- 2026-11-30 以降の `vscode.yml` の 76 回の実行（成功 39、スキップ 27、失敗 10）のうち、この理由の失敗はこの 1 回である（ほかの失敗は、G55 で直した Windows x64 の `Document has been closed` が 7 回、macOS の `VSIX installation failed: 134` が 1 回（run 46740430655）、PR のブランチで 5 環境とも落ちた run が 1 回（run 46592713447。Windows では `toolchain\bin\tsuzuri.exe` の `ENOENT`））。

## 推定される原因（確かめていない）

- コンパイラが異常終了した（Windows の例外による終了コード、`abort`）。`tsuzuri` はエラーを標準エラーに書いてから終了するので、通常のエラーなら文面が空にならない。
- `gone` の言語サーバー（常駐の `tsuzuri lsp`）と発見の `tsuzuri test --list` が、同じフォルダーの `target/tz/` の下（知識グラフ、キャッシュ）を同時に読み書きした。Windows は開いているファイルの置き換えと削除を拒否するので、時間の前後に依存しうる。ただし、その失敗が標準エラーなしで終了する経路は確かめていない。
- プロセスが外部から終了させられた。`runProcess`（`vsc/src/core.ts`）は、`close` の終了コードが `null`（シグナルによる終了）のとき、結果の `code` を 1 にするので、この場合も同じ文面になる。

## 進め方

1. `DiscoveryError` の文面に、標準エラーが空のときの終了コード（シグナルによる終了のときはシグナルの名前）を含めて、次に起きたときに原因を区別できるようにする（例: `Test discovery failed: the compiler exited with code 3221225477 and no output.`）。`runProcess` の結果はシグナルを持たない（`code ?? 1`）ので、`close` の 2 つ目の引数を結果に足す。
2. 統合テストが落ちたときの出力（`vsc/src/test/extension.test.ts` の `run` の `catch`）に、失敗した発見の root と終了コードが出ることを確かめる。
3. 手元の Windows x64 で、言語サーバーが動いているフォルダーに対する `tsuzuri test <root> --list --json` を繰り返し、再現するかを確かめる。再現した場合は、コンパイラの側の不具合として、このチケットの範囲を改める（[G57](_completed/G57-analysis-determinism-test-aborts-without-stderr.md) と同じ扱い）。

## 受け入れ条件

- [ ] 標準エラーが空の発見の失敗が、終了コード（またはシグナル）を含む文面になる（単体テスト）。
- [ ] 次に同じ失敗が起きたとき、その終了コードをこのチケットに記録している。原因が分かった場合は、直すか、別のチケットにする。

## 対象外

- 統合テストに再試行を足すこと（原因が分からないまま失敗を隠さない）。
- `Document has been closed`（G55 で対応済み）と `Timed out: create notification of g42-delayed-1`（[G58](_completed/G58-vsc-integration-create-notification-timeout-on-linux-arm64.md)）。

## 再実行の記録

| 日付 | run | job | 結果 |
| --- | --- | --- | --- |
| 2026-12-03 | 47120388372 の 1 回目 | `package (windows-2022, win32-x64)`（job 144302516314） | 失敗（上の出力） |
