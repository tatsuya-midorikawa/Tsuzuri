# G42: Windows x64 の VS Code で、テストの実行の結果が表示の直後に消えることがある（拡張の統合テストが Windows x64 でだけ時々落ちる）

| 項目 | 内容 |
| --- | --- |
| ID | G42 |
| 優先度 | P2（消えるのは早すぎる側で、直した後に古い診断が残る G39 の不具合ではない。ただし `vscode.yml` の Windows x64 の job を時々赤くし、リリースのタグの CI を止めうる） |
| 規模 | S〜M（原因の特定が先。拡張の `vsc/src/workflow.ts` と統合テスト） |
| 依存 | G39（done）, G40（done） |
| 後続 | – |
| 状態 | done |
| 起票 | 2026-11-20（PR #120・#119 と、#119 を merge した後の main の `vscode.yml` の Windows x64 の job で 3 回観測した。原因は確かめていない） |
| 承認 | 不要（拡張の内部の判定とテストの安定化。利用者に見える振る舞いを変えるときは G39 の仕様 3 の範囲で行う） |
| 改善する劣位 | 不具合（推定）: Windows x64 で、テストの実行・Debug Project の結果（source `Tsuzuri`）が、プロジェクトが変わっていないのに表示の直後に消えるか、表示されない。CI: 統合テストの G39 Phase 1 の段が Windows x64 でだけ時々落ちる |
| 手本にする既存実装 | `vsc/src/workflow.ts`（`rootState`・`clear`・`written`・`changedOutside`・`stamped`・`publishDiagnostics` の判定）、`vsc/src/core.ts` の `affectsRoot`、`vsc/src/test/extension.test.ts` の G39 Phase 1 の段 |
| 主な影響ファイル | `vsc/src/workflow.ts`, `vsc/src/test/extension.test.ts`, `vsc/README.md`（振る舞いを変えるとき）, `vsc/CHANGELOG.md` |

## 観測

どれも `vscode.yml` の `package (windows-2022, win32-x64)` の job で、ほかの 4 環境（`darwin-arm64`・`linux-arm64`・`linux-x64`・`win32-arm64`）は同じコミットで通った。同じ tree が Windows x64 でも通ることがある。

| run | 対象 | 段 | 落ちた検査 |
| --- | --- | --- | --- |
| 44720310026（1 回目） | PR #120（G40）の head | `npm run test:installed` の「テストの実行が言語サーバーの警告の写しを出さない」 | テストの実行の直後、根の `Main.tz` の `E2006`（失敗したテストの結果）がない。job の再実行は通った |
| 44756268093（1 回目） | main `8897f24b`（#119 の merge。tree は PR #119 の head `b3f5ab7e` と同じで、その PR の run 44747760169 は通った） | `npm test` の「path 依存の結果が根の外の変化で消え…」 | `extension.test.js:507`: `0 !== 1`。根の外の `packages/lib/Calc.tz` の `W1001` の結果の写しがない |
| 44756268093（2 回目） | 同じ | 同じ段 | `extension.test.js:462`: `0 !== 1`。同じ段の、もっと前の `Calc.tz` の結果の検査 |

3 回とも「実行の結果が、出るべきときに出ていない」側で、残るべきでない結果が残った失敗はない。

## 結果を消す・出さない判定（`vsc/src/workflow.ts`）

時刻は 2 つを区別する。実行の始まり（`start.started`）は、`saveAll` の直後の `Date.now()`。結果を出すときの記録（`state.shown`）は、その実行の始まりと同じ値で、結果を表示した時刻ではない（`publishDiagnostics` の `state.shown = start.started`）。

- **根の下の削除**: `affectsRoot` が残すもの（`.` で始まる名前と `target/tz/kg/` 以外）は、時刻に関係なく、その根の結果を消す（根ごとの監視）。
- **ソースの作成・書き込み**: そのファイルの時刻を使う（`stat` の `max(mtimeMs, ctimeMs)`。`stat` に失敗したら `Date.now()`）。
  - 根の下なら、時刻が `state.shown`（実行の始まり）より後のときに、その根の結果を消す。
  - 根の外なら、`writtenOutside` に記録し、根の外を指す結果を同じ比べ方で消す。
  - したがって、時刻が実行の始まりと結果の表示の間にある事象が遅れて届くと、表示した後の結果を消す。
- **削除と根の外**: 削除は、`removals` の監視が根ごとに判定する。ある根の外の削除は、その根の、根の外を指す結果を消す（`changedOutside`）。どの根にも入らない削除だけでなく、別の根（たとえば path 依存の `lib`）の下の削除も、この根にとっては「外」になる（`vsc/src/workflow.ts` の `removals.onDidDelete`。ワークスペースのフォルダーの中なら `affectsRoot` の除外は掛かる）。
- **結果を出さない場合**: 実行の結果は、実行の始まりの後に変更の番号（`changed`・`removed`、根の外を指す結果は `outside` も）が進んでいるか、`written`（根の外を指す結果は `writtenOutside` も）が実行の始まりより後なら出さない。

## 仮説（どれも確かめていない）

1. Windows の `ctimeMs`（NTFS の ChangeTime）が、書き込みより後に変わる。ウイルス対策の走査や属性の変更が考えられる。遅れて届いた変更の事象の `stat` の時刻が、実行の始まりや結果の表示より後になり、結果を出さないか消す。
2. 監視の事象の遅れ。実行の始まりの後に時刻を持つ書き込み（前の段の書き込みや保存の遅れた変更の事象、実行の間に compiler か別の処理が書いたもの）が、結果を表示した後に届いて、それを消す。比べるのは `state.shown`（実行の始まり）なので、実行の間の書き込みはすべて消す側に数える。時刻の比較は 1 と同じく `ctime` に左右される。
3. compiler の知識グラフの差し替え（`target/tz/kg` を `.tsuzuri-<pid>-<id>/previous-N` へ移す `rename`）か、ほかの一時的なファイルが、`affectsRoot` が残すパスの削除として届く。別の根（path 依存の `lib`）の下の削除も、実行した根の、根の外を指す結果を消す。

## 進め方

1. 判定の記録: 拡張の出力に、結果を消す・出さない判定ごとに、事象の種類、パス、ファイルの時刻、比べた時刻、理由を書く。設定か環境変数で有効にする。統合テストでは有効にして、落ちたときに job のログへ出す。
2. 再現: Windows x64 の host（`vscode.yml` の `workflow_dispatch` か、手元の Windows）で該当の段を繰り返し、1 の記録から、どの判定が結果を消したかを特定する。
3. 直し: 特定した原因に合わせて直す（例: Windows では `mtime` だけで比べる、`stat` の時刻が実行の始まりより前の事象は数えない、差し替えの一時的なパスを除く）。G39 の仕様 3（プロジェクトが変わったら消す）を弱めない。回帰テストは、可能なら事象の列を差し替えた単体テストで書く。

## 受け入れ条件

- [x] 結果を消した判定の記録が取れ、3 回の観測の原因を特定している（できなければ、特定できなかった理由と候補を記録している）。
- [x] 直した後、Windows x64 の `vscode.yml`（手動 `workflow_dispatch` で入力 `integration_runs=5` を指定して起動。通常の PR・push・既定入力 `integration_runs=1` では各スイート 1 回のみ実行）で、G39 Phase 1 の段を含む統合テスト（`npm test` 5 回＋`npm run test:installed` 5 回の計 10 回）が続けて 10 回通る（ラン `https://github.com/tatsuya-midorikawa/Tsuzuri/actions/runs/46917191719` で確認）。
- [x] G39 Phase 1 の統合テストの検査（変えたら消える、変えていなければ残る）がすべての環境で通る（全 5 ホスト PR ラン `https://github.com/tatsuya-midorikawa/Tsuzuri/actions/runs/46917212708` および `workflow_dispatch` ラン `https://github.com/tatsuya-midorikawa/Tsuzuri/actions/runs/46917191719` で確認）。
- [x] 振る舞いを変えたときは `vsc/README.md`・`vsc/CHANGELOG.md` を更新している。

## 原因特定と実装記録（2026-12-02）

### 原因特定

CI ジョブログ（run `44756268093` job `136408407811` を含む 3 件の観測）および `vsc/src/workflow.ts` のコード解析により、以下の 4 要因を特定した。

1. **V8 `Date.now()` と NTFS `LastWriteTime`（`mtimeMs`）のクロック乖離（観測 1・2 の主因）**:
   Windows Server 仮想マシン（`windows-2022`）では NTFS のタイムスタンプ粒度（約 15.625 ms のシステムタイマー周期）が V8 の `Date.now()` より最大 1 周期先行する場合がある（`vsc/src/test/extension.test.ts` のテスト用 `writeFile` のみに回避処理が存在していた）。そのため、実行直前の `vscode.workspace.saveAll(false)`（観測 1: `api.testing.run` 内の `Main.tz` 保存）や `document.save()`（観測 2: `liveOther.save()` 直後の `runProject(app)`）が記録した NTFS `mtimeMs` が `begin()` の `Date.now()` を上回り、遅延到着したファイル監視イベントが `written > start.started` または `time > state.shown` と判定して正当な実行診断を破棄・消去していた。
2. **Windows における `ctimeMs`（NTFS `ChangeTime`）の非編集更新（観測 3 の主因）**:
   `stamped` が全 OS で `Math.max(info.mtimeMs, info.ctimeMs)` を採用していた。Windows の `@parcel/watcher` は `FILE_NOTIFY_CHANGE_ATTRIBUTES` を購読しており、ファイル内容が不変でも属性・メタデータ走査により NTFS `ChangeTime`（`ctimeMs`）のみが更新される。観測 3（`extension.test.js:462`）では前段の保存完了から約 3.1 秒後に `Calc.tz` の外部診断 `E1003` が欠落しており、非編集の `ctimeMs` 更新または下記 3 の遅延イベントが `writtenOutside > start.started` を発火させていた。Windows ではワークスペース内の移動・改名は旧パスの `onDidDelete` で検知されるため、ファイル内容変更の時刻比較は `mtimeMs` のみで成立する。
3. **削除済みファイルの遅延イベントに対する `stat` 失敗時の現在時刻フォールバック（観測 3 の複合要因）**:
   `stat(uri.fsPath)` が失敗した際に無条件で `() => Date.now()` を返していたため、実行開始前に削除済みのファイル（`ENOENT` / `ENOTDIR`）に対する作成・変更イベントが遅延到着すると現在時刻の書き込みとして誤記録され、後続実行の外部診断を無効化していた（削除自体は発生時点で `onDidDelete` が `epoch` に加算済み）。
4. **ワークスペース全体の `sources` 監視における除外判定の欠落**:
   ルート個別の監視と `removals` 監視には `affectsRoot` フィルタが適用されていたが、`sources`（`**/{*.tz,*.tt,*.tc,*.toml,Tsuzuri.lock}`）の `onDidCreate` / `onDidChange` には `affectsRoot` が適用されていなかった。

### 実装内容

- **判定トレース記録（`vsc/src/workflow.ts`, `vsc/scripts/test-extension.mjs`, `vsc/src/test/extension.test.ts`）**:
  環境変数 `TSUZURI_TRACE_WORKFLOW=1` 有効時に、`begin`・`publish`・`drop`・`clear`・`stat-missing`・`stat-error` の各判定（イベント種別、原因ファイルパス、`mtimeMs` / `ctimeMs`、比較対象の `started` / `shown` / `epoch`、理由）を出力チャネルとリングバッファ `workflow.trace` に記録する機構を追加した。統合テストでは常時有効化し、失敗時にジョブログへ全トレースを出力する。
- **ファイルシステムクロック同期と時刻・構成・例外判定の修正（`vsc/src/core.ts`, `vsc/src/workflow.ts`, `vsc/src/testing.ts`）**:
  - `stampedFileTime` / ディレクトリ単位スナップショット管理: Windows（`win32`）では `Math.trunc(info.mtimeMs)`、POSIX では `Math.trunc(Math.max(info.mtimeMs, info.ctimeMs))` を比較しつつ、`await begin()` でコンパイラ起動前に開始ルートおよびその解決済みパス依存パッケージのみを並列走査してディレクトリ単位の走査済み集合（`scannedDirs`）と既存ファイル集合を記録することで、既存ファイルの遅延 `onDidCreate` を抑制したまま、古い `mtimeMs` を保持して移動流入した新規ファイルの `onDidCreate` を構造変化として検知する。外部診断が存在する実行でのみワークスペース補完走査を遅延利用し、診断が 0 件または全件重複除外された実行ではスナップショットを保持しない。
  - `clockNow`: `mkdtempSync` による専用ディレクトリ内に `O_CREAT | O_EXCL` で排他作成したプローブファイルを、Windows では書き込み後にハンドルを `closeSync` で閉じてから `statSync` で取得することで NTFS `LastWriteTime` の確定を保証しつつ、`begin()` の `started` と `publishDiagnostics` 完了時のティック境界待機を同一クロック基準に統一した。テスト側の `writeFile` にあった `Date.now()` 待機ワークアラウンドも撤去した。
  - `isMissingError` / `unclassifiedWrite`: `stat` が `ENOENT` / `ENOTDIR` で失敗した遅延イベントは無視し、権限エラー等の非欠損エラーは未来時刻ではなく変更エポック（`changed` / `outside`）の加算で無効化することで同一ティック内の後続実行を阻害しないようにした。
  - `manifestPathDependencies` / `affectsPackage`: `Tsuzuri.toml` の `[dependencies]` `path` 指定を再帰的に解決し、追跡中のプロジェクトルートおよび明示的なパス依存パッケージのみを除外境界の基準とすることで、除外ディレクトリ配下の未参照パッケージ（`.scratch/example/Main.tz` 等）による誤消去を防止しつつ `../.deps/lib` や `.deps/nested` 等の明示的依存イベントを保持した。
- **単体テスト・統合テスト強化（`vsc/src/test/core.test.ts`, `vsc/src/test/reroot.test.ts`, `vsc/src/test/extension.test.ts`, `.github/workflows/vscode.yml`）**:
  Windows / POSIX 双方のイベント列を注入する単体回帰テストを追加し、さらに統合テスト内の G39 Phase 1 セクションに 3 種の競合パターン（実行前 `saveAll`、別ドキュメント `save` 直後の外部依存診断、一時ディレクトリ作成・削除を挟む外部依存診断）の連続反復検証を組み込んだ。Windows x64 での 10 回連続通過検証は `vscode.yml` を手動 `workflow_dispatch` で入力 `integration_runs=5`（`npm test` 5 回＋`npm run test:installed` 5 回の計 10 回。通常の PR・push・既定値 `1` では各 1 回実行）を指定して実行する。利用者向けの外部仕様は G39 仕様 3 と同一のため、`vsc/README.md`・`vsc/CHANGELOG.md` の変更は不要。

## 対象外

- 結果を消す条件そのものの見直し（G39 の仕様 3）。早く消すことは安全側で、このチケットは「変わっていないのに消える」ものだけを扱う。
