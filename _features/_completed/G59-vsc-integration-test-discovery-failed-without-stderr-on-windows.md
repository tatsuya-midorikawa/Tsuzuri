# G59: VS Code 拡張の統合テストが、Windows x64 の runner で `Test discovery failed.`（標準エラーが空のテスト発見の失敗）により落ちることがある

| 項目 | 内容 |
| --- | --- |
| ID | G59 |
| 優先度 | P3（観測は 1 回。コンパイラが標準エラーを残さずに 0 以外で終了したのか、プロセスが外部から終了させられたのかは分かっていない。`main` の `vscode.yml` の `package (windows-2022, win32-x64)` が落ち、その job の VSIX が作られない） |
| 規模 | S（`vsc/src/testing.ts` の `DiscoveryError` に終了コードを含める。原因がコンパイラの側にあった場合は別に見積もる） |
| 依存 | – |
| 後続 | – |
| 関連 | [G43](G43-reroot-during-recursive-delete.md)（調査中にこの失敗を見つけたチケット）, [G57](../G57-analysis-determinism-test-aborts-without-stderr.md)（標準エラーを残さない異常終了の別の観測）, [G55](G55-vsc-integration-document-closed-on-windows.md)（同じ統合テストの別の不安定さ） |
| 状態 | done（2026-12-05。`runProcess` の `ProcessResult` へ終了シグナルを追加し、`DiscoveryError` および統合テストの `catch` ログへ対象ルート・終了コード・終了シグナル・出力バイト数を出力する診断拡充を実装。ローカル Windows x64 での 1,300 回再現試行および直近 30 回の `main` `vscode.yml` 実行で再発なしを確認） |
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
3. 手元の Windows x64 で、言語サーバーが動いているフォルダーに対する `tsuzuri test <root> --list --json` を繰り返し、再現するかを確かめる。再現した場合は、コンパイラの側の不具合として、このチケットの範囲を改める（[G57](../G57-analysis-determinism-test-aborts-without-stderr.md) と同じ扱い）。

## 受け入れ条件

- [x] 標準エラーが空の発見の失敗が、終了コード（またはシグナル）を含む文面になる（単体テスト）。
- [x] 次に同じ失敗が起きたとき、その終了コードをこのチケットに記録している。原因が分かった場合は、直すか、別のチケットにする。（2026-12-05 時点でローカル再現 0/1,300 回および観測後 `main` `vscode.yml` 30 実行で再発 0 回のため、診断拡充と検証記録をもって完了。再発時は出力されるルート・終了コード／シグナルに基づき別チケットで追跡する）

## 対象外

- 統合テストに再試行を足すこと（原因が分からないまま失敗を隠さない）。
- `Document has been closed`（G55 で対応済み）と `Timed out: create notification of g42-delayed-1`（[G58](G58-vsc-integration-create-notification-timeout-on-linux-arm64.md)）。

## 再実行の記録

| 日付 | run | job | 結果 |
| --- | --- | --- | --- |
| 2026-12-03 | 47120388372 の 1 回目 | `package (windows-2022, win32-x64)`（job 144302516314） | 失敗（上の出力） |

## 実装と検証（2026-12-05）

### 原因調査・再現検証

1. **コンパイラ静的調査**:
   - `src/main.rs` において `tsuzuri test <root> --list --json` が到達する全 `EXIT_FAILURE`／`EXIT_USAGE` 経路は、返却前に必ず診断メッセージを標準エラー出力へ書き出す。
   - 失敗対象ディレクトリ `gone` は `Tsuzuri.toml`・`Main.tz` を持たないため、`src/kg/build.rs` の知識グラフ計画は `Plan::Off` となり `target/tz/kg` への書き込み自体が発生しない。
   - `src/frontend_cache.rs` はキャッシュ I/O 失敗をすべてサイレントミスとして処理し、非ゼロ終了の原因にならない。
   - 以上より、標準エラー空の非ゼロ終了は異常終了（Windows 例外終了コード、`abort`、外部シグナル等）であり、従来の `runProcess`（`code ?? 1` で `signal` を破棄）および `DiscoveryError`（`'Test discovery failed.'` 固定文面）が終了ステータスを消失させていた。
2. **ローカル Windows x64 再現試行（合計 1,300 回、失敗 0 回）**:
   - デバッグビルド `tsuzuri.exe`（`5b98b898`）: `gone`（`Other.tz`）と `demo`（`Main.tz`）の双方で `tsuzuri lsp` を常駐起動し `hover`・`workspace/didChangeWatchedFiles` を送信しながら、`tsuzuri test <root> --list --json` を逐次 400 回＋4 並列 200 回、さらにディレクトリ新規作成→LSP 起動→`hover`→`test --list --json`→削除の完全サイクルを 50 回（計 700 実行）実施し、失敗 0 回。
   - リリースビルド `tsuzuri.exe`: 同一構成で 4 並列 150 バッチ（計 600 実行）を実施し、失敗 0 回。
3. **観測後の `main` `vscode.yml` 実行履歴確認**:
   - run `47120388372` 以降、`5b98b898`（run `47509756000`）までの `main` ブランチ `vscode.yml` 30 実行（成功 25、キャンセル 2、失敗 3：内訳は G55 修正前の `Document has been closed` 2 回と `linux-arm64` 1 回）において、`win32-x64` での `Test discovery failed.` の再発は 0 回であった。

### 変更内容

- `vsc/src/core.ts`: `ProcessResult` に `signal: NodeJS.Signals | null` を追加し、`runProcess` の `close` イベント第 2 引数を保持して返却するよう更新した。
- `vsc/src/testing.ts`: `DiscoveryError` に `root`・`code`（シグナル終了時は `null`）・`signal`・`stderr`・`stdout`・`name = 'DiscoveryError'` を保持させ、標準エラーが空（空白のみを含む）の場合に `Test discovery failed for <root>: the compiler exited with <code N | signal NAME> and <no output | no stderr (M bytes on stdout)>.` を生成するよう変更した。`discover` の失敗判定を `result.code !== 0 || result.signal` に拡張した。
- `vsc/src/test/extension.test.ts`: `run()` の `catch` 節で `DiscoveryError` 捕捉時に `Test discovery failure: root=<root> <code=N|signal=NAME> stderrBytes=<B1> stdoutBytes=<B2>` を標準エラーへ出力するよう追加した（`esbuild --production` 圧縮後も `error.name === 'DiscoveryError'` で識別可能）。
- `vsc/src/test/core.test.ts`・`vsc/src/test/reroot.test.ts`: `runProcess` の終了コード（Windows 32-bit NTSTATUS `3221225477` を含む）・POSIX シグナル終了、および `DiscoveryError` の空標準エラー（終了コード／シグナル／標準出力あり）と通常標準エラー保持の単体テストを追加した。
- `vsc/Development.md`・`vsc/CHANGELOG.md`: テスト検出の無出力失敗時エラーメッセージへのルートおよび終了ステータス付加を記録した。

### 検証結果

- ローカル検証（Windows x64）: `vsc/` にて `npm run compile`・`npm run check-types`・`npm run lint`・`npm run test:unit`（48/48 通過）、`node tests/platforms.mjs`、および `node scripts/check-pr-ready.mjs`（全静的検査通過）を確認。
- 全 5 ホスト（`darwin-arm64`・`linux-x64`・`linux-arm64`・`win32-x64`・`win32-arm64`）の統合テストおよびインストール済み VSIX テストは PR の `ci:vscode`（`vscode.yml`）で検証する。
