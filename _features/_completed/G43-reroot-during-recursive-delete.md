# G43: VS Code で、開いているファイルのあるプロジェクトのフォルダーを中身から順に消すと、その上のフォルダーが Testing ビューの根として残ることがある

| 項目 | 内容 |
| --- | --- |
| ID | G43 |
| 優先度 | P3（`rm -r` のように中身から順に消す間の短い時間にだけ起きる。Explorer の削除はごみ箱への移動で、フォルダーごとの 1 つの事象になる。残るのは空か無関係なテストの根で、**Refresh Tests** や次の決め直しでは消えない） |
| 規模 | S（拡張の `vsc/src/testing.ts`・`vsc/src/workflow.ts` と統合テスト） |
| 依存 | G40（done） |
| 後続 | [G61](G61-vsc-integration-nested-folder-watch-race-on-linux.md)（このチケットの統合テストの段が、Linux の監視の競合で時々落ちた問題の直し） |
| 状態 | done（2026-12-04。直しの本体（進め方 2 の 1 つ目の案）は 2026-11-30 の PR #168 で `main` に入っていた。このチケットでは、決め直しの順序の単体テスト、削除の途中の状態を決定的に作る統合テスト、文書を足した。「着手時の再検討」「実装と検証」を参照） |
| 起票 | 2026-11-20（main `929eacb8`（0.1.9 のリリースの merge）の `vscode.yml` の `package (macos-15, darwin-arm64)` で、G40 の統合テストの検査「消したフォルダーの上のフォルダーにテストの根がない」が落ちた（run 44784514826）。同じコードはタグ `vsc-v0.1.9` の run 44777410811 と PR #120 の CI で 5 環境とも通った） |
| 承認 | 不要（G40 の仕様 5 の範囲の直し。根を外す規則を変えるときは G40 の D4 との関係を記録する） |
| 改善する劣位 | 不具合: 開いているファイルのあるプロジェクトのフォルダー（`loose/extra/demo`、`Main.tz` を持つ）を中身から順に消すと、その上の印のないフォルダー（`loose/extra`）がテストの根として残る。CI: G40 の統合テストの検査が時々落ちる |
| 手本にする既存実装 | `vsc/src/testing.ts` の `usedRoots`・`reroot`・`documentRoot`、`vsc/src/workflow.ts` の `documentHasProject`・`projectRootFor`、`vsc/src/core.ts` の `ProjectRoots.settled` |
| 主な影響ファイル | `vsc/src/testing.ts`, `vsc/src/workflow.ts`, `vsc/src/test/reroot.test.ts`, `vsc/src/test/extension.test.ts` |

## 観測

run 44784514826 の macOS の job の統合テストは、`loose/extra/demo/Main.tz`（開いた文書）と `loose/gone/Other.tz` を作り、2 つをテストの根にしてから、`rm(demo, { recursive: true })` と `rm(gone, …)` で消した。`demo` と `gone` のクライアントとテストの根が消えるのを待った後の `assert.ok(!api.testing.roots.has(extra))` で、`no test root for the folder above the deleted folder` と落ちた（`vsc/src/test/extension.test.ts` の G40 の段）。

## 推定される原因（確かめていない）

`rm -r` は中身を先に消し、フォルダーを最後に消す。その間、`demo` のフォルダーはあるが `demo/Main.tz`（印）はない。

1. その間に決め直しか文書の事象が来ると、開いている `demo/Main.tz` の根を探す。`projectRootFor` は印のない `demo` から上へ探し、`loose` が App を含むので、`extra` を根にする。
2. `documentHasProject` は文書のフォルダー（`demo`）があるかだけを見るので、まだ消えていない `demo` を見て「プロジェクトがある」とする。`usedRoots` か開いた文書の処理が `extra` をテストの根に足す。
3. `demo` のフォルダーが消えた後の決め直しでは、`extra` は使われていないが、フォルダーがあり、`directoryRoot(extra).root === extra`（印のないフォルダーの根として成り立つ）。このため、G40 の仕様 5（作り直した集合になく、根として成り立たなくなったものだけを外す）では外れない。

同じ間に言語サーバーのクライアントも `extra` に起動しうる（`open` も `documentHasProject` を使う）。検査は `!api.clients.has(extra)` も確かめているが、こちらは落ちていない。

## 進め方

1. 再現: `reroot.test.ts` の差し替えたファイル システムで、文書の印のファイルが消え、フォルダーが残っている状態を作る。そこで決め直しと開いた文書の処理を動かし、`extra` が根になることを確かめる。
2. 直し（案）:
   - 開いている文書の根を数えるとき、文書のファイル自体がなければ数えない（`documentHasProject` に文書の存在の確認を足す）。消されている途中のファイルの文書は、根を作らない。
   - あるいは、開いた文書だけが足した根を記録し、その文書の根でなくなったら外す。
   - どちらにするかは、G40 の D4・仕様 5（文書を閉じたプロジェクトの根を残す）を崩さないほうを選ぶ。
3. クライアントの側（`open`）も同じ条件にそろえる。
4. 回帰テスト（単体と、統合テストの該当の検査）。

## 受け入れ条件

- [x] 消している途中のフォルダーの文書が、上のフォルダーをテストの根にも言語サーバーの根にもしない（単体テストで再現し、直した後に通る）。観測した形（未保存の変更がない保存済みの文書）で満たす。満たさない形は「残っている制約」に書いた。
- [x] G40 の統合テストの検査が、5 環境の `vscode.yml` で続けて通る。2026-11-30 の直しの後の 76 回の実行に、この検査の失敗はない（「着手時の再検討」）。このチケットで足した統合テストの段（レビューの指摘を直した形）を含む PR #203 の `vscode.yml`（run 47285555284、`3172595b`）で、5 環境（`darwin-arm64`・`linux-x64`・`linux-arm64`・`win32-x64`・`win32-arm64`）が通過した。
- [x] G40 の仕様 5 の振る舞い（文書を閉じたプロジェクトの根が、無関係なファイルの作成で消えない）が変わらない（単体テストを足した）。
- [x] 振る舞いを変えたときは `vsc/Development.md`・`vsc/CHANGELOG.md` を更新している。

## 対象外

- ごみ箱への移動や、Explorer の削除のような 1 つの事象の削除（G40 で扱い済み）。

## 着手時の再検討（2026-12-04）

着手時の `main`（`7e8cc58e`）と、このチケットの記述を照合した。

- **直しの本体は `main` に入っていた。** 2026-11-30 の PR #168 の CI の修正（コミット `1e6ba5e7`・`29809781`・`e97d4c2f`）が、このチケットを参照せずに、次の 3 点を入れている。「推定される原因」の 1〜3 は、この直しの前の `main` の説明として読む。
  1. `vsc/src/workflow.ts` の `documentProjectError`（`documentHasProject` はその結果が無いことを返す）: 未保存の変更がなく（`isDirty === false`）、untitled でない開いた文書のファイルがディスクに存在しない（`vsc/src/core.ts` の `filePresent`。`ENOENT`・`ENOTDIR` だけを「存在しない」とする）とき、その文書はプロジェクトを持たない。テストの根の `usedRoots`・`documentRoot`（開いた文書の事象と Test Project）、言語サーバーの `open` と決め直し（`vsc/src/extension.ts`）が、同じ関数を通る（進め方 2 の 1 つ目の案と、進め方 3）。Test Project は `The file does not exist: <path>` を報告する。
  2. `ProjectRoots.hasSources` と決め直しの規則: 使われていない根のうち、印（`Main.tz`・`Tsuzuri.toml`）もソースも下に持たないものを、テストの根から外し（`vsc/src/testing.ts` の `reroot`）、残る根でなければ言語サーバーも止める（`vsc/src/extension.ts` の `reroot`）。原因の 3（フォルダーが消えた後も、空の `extra` が根として成り立つので外れない）への直しである。
  3. 単体テスト `a clean saved document whose file is unlinked before its folder is removed starts no client or test root above it`（削除の途中の状態で、最初の根の読み取り・開いた文書・Test Project・拡張の起動が、上のフォルダーを根にしない）。
- **直しの後、この検査は落ちていない。** 2026-11-30 03:11 UTC（直しを含むブランチの最初の実行）から 2026-12-04 までの `vscode.yml` の 76 回の実行（成功 39、スキップ 27、失敗 10）で、失敗した job の記録に `no test root for the folder above the deleted folder` は無い。失敗の内訳は、Windows x64 の `Document has been closed` が 7 回（G55 で対応済み）、Windows x64 の `Test discovery failed.` が 1 回（[G59](../G59-vsc-integration-test-discovery-failed-without-stderr-on-windows.md) として起票）、macOS の `VSIX installation failed: 134` が 1 回（run 46740430655）、PR のブランチで 5 環境とも落ちた run が 1 回（run 46592713447）である。ただし、この事象は時間の前後に依存するので、落ちていないことは直ったことの証明にならない。
- **足りなかったもの。** (a) 進め方 1 の「決め直し」の再現（既にある根とクライアントが、削除の途中の決め直しでどうなるか。上の単体テストは、最初の読み取りと開いた文書の経路だけを通る）。(b) 統合テストは、削除の途中の状態を作らない（`rm -r` の途中に決め直しが重なったときだけ通る経路で、実際の VS Code の `TextDocument.isDirty` が削除の後も `false` のままであることを、どの環境でも確かめていない）。(c) 受け入れ条件 3 の単体テスト。(d) `vsc/Development.md`・`vsc/CHANGELOG.md` の記述。

### 案の選択（進め方 2）と G40 の D4・仕様 5 との関係

- 採ったのは 1 つ目の案（文書のファイルが存在しなければ、その文書の根を数えない）で、PR #168 の実装のままにした。2 つ目の案（開いた文書だけが足した根を記録し、その文書の根でなくなったら外す）は採らない。理由: 仕様 5 は、文書を閉じたプロジェクトの根を、無関係なファイルの作成で外さない。2 つ目の案は、根ごとに「どの文書が足したか」と「その文書が閉じられたのか、根が移ったのか」を持ち続ける必要があり、閉じた文書の根を残す規則と同じ場所で判定が分かれる。1 つ目の案は、根を足す前の判定だけで済み、仕様 5 の外す規則に触れない。
- 根を外す規則は 1 点だけ変わっている（上の 2）。G40 の仕様 5 の「根として成り立たなくなった根」に、「印もソースも下に持たなくなった根」が加わった。G40 の D4（使われなくなったテストの根を外す。根として成り立たなくなったクライアントは、開いている文書がなくても止める）の範囲の変更で、文書を閉じたプロジェクトの根はソースを持つので、仕様 5 の振る舞いは変わらない（このチケットで単体テストを足した）。

## 実装と検証（2026-12-04）

ブランチ `fix/G43-reroot-during-recursive-delete`（`origin/main` の `7e8cc58e` から）。拡張の実行時のコード（`vsc/src/` の `test/` 以外）は変えていない。

### 足したもの

- `vsc/src/test/reroot.test.ts`
  - `a folder deleted from its contents up, with a clean saved document open in it, gets no client or test root above it at any step (G43)`: 根 `top/a` とそのクライアントがある状態から、`X.tz` を削除して削除の事象を届け（上へ辿った根が `top` になる）、300 ms のタイマーを進めて決め直しを待ち、根とクライアントがどちらも空であること、次にフォルダー `top/a` を削除して同じく空のままであること、止まったクライアントが `top/a` の 1 つだけであることを確かめる。
  - `the test root of a project whose document was closed stays when an unrelated file is deleted (G40 specification 5)`: 文書を閉じた後、無関係なファイルの削除で決め直しても、ソースを持つ根 `top/a` が残る。
  - 差し替えた VS Code の API に、削除の事象の配信（`remove`）、待っているタイマーの実行（`runTimers`）、`top` を返す `getWorkspaceFolder` を足した（拡張の `rootChanged` → `scheduleReroot` → `reroot` を、実装と同じ経路で通すため）。
- `vsc/src/test/extension.test.ts` の G40 D4 の段: `demo` をフォルダーごと削除する前に、`demo/Main.tz` だけを削除し、`demo` のクライアントとテストの根が外れるのを待ってから、`extra` にクライアントもテストの根も無いことを確かめる。削除の途中の状態を、時間の前後に頼らずに作る。直しが無い場合、決め直しは `demo` の根を外すのと同じ同期の区間で `extra` を足し、クライアントはその前に起動するので、この検査は必ず落ちる（処理の順序からの推論。下の表の後の注記を参照）。
  - PR のレビュー（Copilot の 1 回目）の指摘で、削除の前に `demo/Main.tz` をプレビューでないエディターで開き直し、決め直しの後も文書が開いていて未変更であることを確かめるようにした。直前の `opened`（`vscode.open`）で `gone/Other.tz` を開くと、`demo/Main.tz` のプレビューのエディターが置き換わり、文書が閉じることがある。文書が閉じていると、直しの有無にかかわらず `extra` を根にするものがないので、検査は直しを確かめない。
- `vsc/Development.md`: 決め直しで言語サーバーを止める条件とテストの root を外す条件（印もソースも下に持たなくなった root）、削除の途中のフォルダーの文書の扱い。
- `vsc/CHANGELOG.md`: `## Unreleased` に、利用者に見える変更（0.1.9 の後に `main` に入った上の 1・2）を書いた。版は上げていない。
- [G59](../G59-vsc-integration-test-discovery-failed-without-stderr-on-windows.md) を起票した（上の失敗の内訳の `Test discovery failed.`。このチケットとは別の事象）。
- [G60](../G60-vsc-integration-marker-deleted-roots-timeout-on-macos.md) を起票した（手元の統合テストの繰り返しで見つけた、足した段より前の待ちの `Timed out` と、別の段での 1 回の停止。このチケットとは別の事象）。

### 直しの前に失敗することの確認

- `documentProjectError` のファイルの存在の確認（上の 1）を一時的に無効にして単体テストを実行すると、足した G43 のテストは、`X.tz` の削除の後の決め直しの直後の検査で、テストの根が `[]` でなく `[top]` になって落ちる（PR #168 のテストも同じ理由で落ちる）。確認の後、変更を戻した。
- `reroot` の外す条件を仕様 5 の字面（集合にない根をすべて外す）に一時的に変えると、足した仕様 5 のテストは、根が `[top/a]` でなく `[]` になって落ちる。確認の後、変更を戻した。

### 実行したコマンドと結果

macOS arm64（Apple M1 Max）、Node.js 20.19.6、共有機（1 分の load average は 20〜250）。統合テストは、利用者がほかのアプリケーションを操作している画面に VS Code のウィンドウを開いて実行した。

| コマンド | 結果 |
| --- | --- |
| `(cd vsc) npm run test:unit`（変更前） | 44 件が通過 |
| `(cd vsc) npm run test:unit`（変更後） | 46 件が通過（足した 2 件を含む） |
| `(cd vsc) npm run check-types`・`npm run lint` | 通過 |
| `node tests/platforms.mjs` | 通過 |
| `node scripts/check-pr-ready.mjs` | 8 件の検査が通過（repo-kb の build・warnings・verify、GUIDE-LITE の参照、リンク、`vsc` の型検査・lint・単体テスト） |
| `(cd vsc) npm test`（統合テスト。VS Code 1.103.2、`LLVM_PREFIX` を LLVM 21 にして作った同梱ツールチェーン）: `origin/main` と同じ形 | 1 回実行して通過（`All Tsuzuri VS Code integration checks passed.`） |
| 同上: 足した段を含む形 | 2 回実行。2 回とも、足した段を含む G40 D4 の段を通過した。1 回は全体が通過。1 回は、その後の整形・補完・inlay hint の段で、出力も上限の例外も出さずに止まった（[G60](../G60-vsc-integration-marker-deleted-roots-timeout-on-macos.md) の「関連する観測」。足した段とは別の箇所で、その箇所を通った以後の 58 回（全体の 2 回と、下の繰り返しの 56 回）では止まっていない） |
| 同上を 6 つ目の段の直後で終わるように一時的に変えた繰り返し | 足した段を含む形 29 回: 23 回が通過、5 回が足した段より前の待ちで `Timed out: the roots after the marker was deleted`、1 回は全体が通常の 10 倍以上遅く、繰り返しの側の 200 秒の見張りが足した段の実行中に止めた（上限には達していない）。`origin/main` と同じ形 34 回: 33 回が通過、1 回が同じ `Timed out`。足した段の待ちが上限に達した回と、足した検査が落ちた回は無い。この `Timed out` は、足した段より前で起き、`origin/main` と同じ形でも起きる既存の事象として G60 に起票した |
| 同上: レビューの指摘を直した形（文書をプレビューでないエディターで保持） | 2 回実行。2 回とも、足した段を含む G40 D4 の段を通過した。1 回は全体が通過。1 回は、その後の段の `Timed out: VS Code build task`（`project` の `build` のタスクの終了を 180 秒待つ箇所で、`demo`・`extra` とは関係しない）で終了した。そのときの 1 分の load average は 256 で、ほかの worktree の全体のテストが同時に動いていた |

Rust のコードと `docs/` は変えていないので、`cargo nextest` と言語リファレンス（Tsuzuri-Reference）の更新は無い。

統合テストで、直しを無効にした場合に足した段が落ちることは、実行して確かめていない（単体テストでは確かめた。上の「直しの前に失敗することの確認」）。足した段の説明の「必ず落ちる」は、`reroot` の処理の順序からの推論である。

### 残っている制約

削除の途中の状態のうち、次の 2 つは、利用者が意図して作る状態と区別できないので、上のフォルダーが根になりうる（どちらも G40 の仕様 1・仕様 5 のとおりの振る舞いで、このチケットでは変えていない）。その状態のあいだに決め直しが重なった場合に限る。フォルダーが消えた後の決め直しで、上のフォルダーが印もソースも持たなければ、根もクライアントも外れる。上のフォルダーがほかのソースを持つ場合は、そのソースの根として成り立つので残る（文書を閉じたプロジェクトの根と同じ扱い）。

- 開いている文書に未保存の変更がある場合。ファイルが存在しなくても、フォルダーが存在すればプロジェクトを持つ（保存前の新しいファイルと区別しない）。
- 開いている文書が印でなく、同じフォルダーの印（`Main.tz`・`Tsuzuri.toml`）が先に削除された場合。印だけを削除した状態と同じで、仕様 1 では上のフォルダーが根になる。

これを閉じるには、進め方 2 の 2 つ目の案（根を足した文書の記録）が要る。観測した失敗の形ではないので、起票していない。
