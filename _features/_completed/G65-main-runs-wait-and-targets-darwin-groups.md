# G65: `main` の `targets.yml` の実行が前の実行の終了を待ち、darwin-arm64 の最長のグループが 64〜80 分かかる

| 項目 | 内容 |
| --- | --- |
| ID | G65 |
| 優先度 | P2（2026-12-04〜12-05 は、`main` へのマージから `targets.yml` の結果までが 57〜197 分かかった。待っている間に次のマージが来ると pending の実行が取り消され、そのマージは `targets.yml`・`windows.yml`・`vscode.yml` で検証されない） |
| 規模 | S（3 つの workflow の `concurrency` と、`targets.yml` の 2 つのステップの移動） |
| 依存 | – |
| 後続 | –（文書の例をまとめてビルドする案は、「後続の判断」の条件を満たしたら起票する） |
| 関連 | [G57](G57-analysis-determinism-test-aborts-without-stderr.md)・[G64](../G64-macos-test-process-heap-corruption-abort.md)（darwin-arm64 の tests-1 の異常終了。その再実行がグループを止めた）, [G34](G34-doc-tests.md)（文書の例）, [PB04](../../_perfs/_completed/PB04-parallel-frontend.md)（スレッド数の検査） |
| 状態 | done（2026-12-05） |
| 起票 | 2026-12-05（利用者の依頼「targets.yml の実行に非常に時間がかかるのはなぜか、改善策はないか」の調査。HEAD `8e136101`） |
| 承認 | 不要（CI の構成だけを変える。コンパイラと言語の振る舞いは変えない。方針は利用者の委任（2026-12-05「推奨で進めて」）で決定） |
| 主な影響ファイル | `.github/workflows/targets.yml`、`.github/workflows/windows.yml`、`.github/workflows/vscode.yml`、`.github/instructions/ci.instructions.md` |

## 観測

### 所要時間の推移

`targets.yml` の push の実行の、作成から終了までの時間（`gh run list --workflow targets.yml --event push`）。

| 期間 | 実行の時間（分） |
| --- | --- |
| 2026-11-18〜11-25（16 本） | 40〜78、中央値 50（11-20 の再実行を含む 1 本の 103 分を除く 15 本） |
| 2026-12-04〜12-05（16 本） | 57〜197、中央値 109（12-04 は 11 本） |

### 原因 1: `main` の実行が 1 本ずつしか動かない

`concurrency` の `group` は、push のとき `targets-refs/heads/main-false` の 1 つで、`cancel-in-progress` は `false` だった。後から作られた実行は、前の実行が終わるまで job を作らない。job の `created_at` は前の実行の終了時刻と秒まで一致する。

| 実行（2026-12-05） | 作成 | job の作成（待ち） | 待たせた実行 | 作成から終了まで |
| --- | --- | --- | --- | --- |
| 47487245685（`fdd30975`） | 06:07 | 07:03（56 分） | 47486515126 の 1 回目（07:03 終了） | 128 分 |
| 47486515126 の 2 回目（darwin-arm64 tests-1 だけの再実行） | 07:33 に要求 | 08:14（41 分） | 47487245685（08:14 終了） | 再実行の job は 09:15 終了 |
| 47501336301（`24ea04a5`） | 08:52 | 09:15（23 分） | 47486515126 の 2 回目（09:15 終了） | 127 分 |
| 47508921354（`b29e0d7b`） | 10:21 | 10:59（38 分） | 47501336301（10:59 終了） | 102 分 |

- 1 つの job（G57 の異常終了）の再実行が 41 分待ったうえ、その job の 50 分のあいだグループを占め、次のマージの実行を止めた。
- GitHub は 1 つのグループに pending の実行を 1 本だけ置き、新しい実行が来ると古い pending の実行を取り消す。直近 80 本の push の実行のうち 4 本（46272194648、42210750179、42201123972、42189152793）は、job が 1 つもないまま取り消されていた。この 4 つのマージは `targets.yml` で検証されていない。
- `windows.yml` と `vscode.yml` も同じ形である。`windows.yml` の 47487245615 は 29.0 分、`vscode.yml` の 47487245657 は 32.5 分、47509756000 は 32.3 分待った。`vscode.yml` の 47490903800 は job がないまま取り消された。
- `ci.yml` も同じ形だが、直近 40 本の push の実行は中央値 21 分・最大 42 分で、取り消しはない。`docs.yml`・`spec.yml`・`repo-kb.yml` は push では起動しない。

### 原因 2: macOS の 5 つの runner

アカウントが同時に動かせる macOS の job は 5 つである。2026-12-05 の 02:00〜12:30 UTC（630 分）を 1 分ごとに数えた結果は次のとおり（その時間に動いた 72 本の実行の全 job）。

- 全体では同時に最大 39 job が動いた。`.github/instructions/ci.instructions.md` の「20 jobs at a time」は、この日の制約ではなかった。
- macOS の 5 つがすべて埋まっていたのは 45% の時間、4 つ以上は 58% の時間である。macOS の job の時間は 2,046 分（容量 3,150 分の 65%）で、その 87% が `targets.yml` だった（push 1,125 分、PR 648 分。残りは `vscode.yml` の 274 分）。
- 上の表の待ちのあいだ、macOS の埋まり方は平均 3.5〜4.9 だった。全体の job は平均 16.9〜28.2 で、Linux の runner は空いていた。
- 47501336301 の darwin-arm64 の job は、グループの待ちの後にさらに 8〜52 分、macOS の runner を待った（PR #218 の `ci:targets` の実行が 4 つを使っていた）。

### 原因 3: darwin-arm64 の suites と fast が長い

各 job の時間（分。47508921354 は `main`、47501881518 は PR #218。どちらも 2026-12-05）。

| host | suites | strings-tools | fast | tests-1 | tests-2 |
| --- | --- | --- | --- | --- | --- |
| darwin-arm64 | 63.8 / 80.0 | 40.3 / 41.3 | 55.0 / 68.1 | 39.6 / 51.5 | – |
| linux-x64 | 51.4 / 66.2 | 37.3 / 37.7 | 44.1 / 40.9 | 39.0 / 27.2 | 25.4 / 31.5 |
| linux-arm64 | 49.6 / 48.1 | 40.6 / 41.1 | 46.0 / 46.7 | 37.3 / 38.8 | – |

長いステップ（同じ 2 本の実行。分）:

| ステップ | darwin-arm64 | linux-x64 | linux-arm64 |
| --- | --- | --- | --- |
| suites の「Documentation examples」 | 15.4 / 19.7 | 10.6 / 14.4 | 8.8 / 8.2 |
| suites・strings-tools の「Build the compiler and the bundled toolchain」 | 9.5〜13.2 | 6.6〜8.5 | 7.3〜8.1 |
| fast の「Release compiler」 | 10.6 / 10.4 | 5.9 / 4.7 | 6.7 / 6.5 |
| fast の「Frontend output independent of the thread count」 | 3.6 / 4.9 | 3.6 / 3.6 | 4.0 / 4.1 |

- fast の「Release compiler」（`cargo build --release --locked`）を使うステップは、「Frontend output independent of the thread count」だけだった。suites と strings-tools は、同じ `target/release/tsuzuri` を bundle の手順（`scripts/toolchain/bundle.mjs` の `cargo build --release --locked`）で作っている。
- 「Documentation examples」の std の例は 1,548 件（`[run]` 1,414、`[check]` 98、`[test]` 36）。darwin-arm64 では `-O0` が 5.7 分、`-O3` が 9.7 分かかった（47508921354）。例は 1 件ずつ並列に実行される（`src/doctest.rs` の `run`）。手元（Apple M1 Max、2026-12-02 の release のバイナリ、`--no-cache`）で std の例 1 件を測ると、`check` は 0.05 秒、`run` は `-O0` で 0.46〜0.51 秒、`-O3` で 0.32〜0.34 秒だった。時間の大半は解析ではなく、LLVM・リンク・実行である。

## 変更

1. `targets.yml`・`windows.yml`・`vscode.yml` の `concurrency.group` の末尾に、`pull_request` 以外の event のときだけ `-<github.sha>` を足す。`main` への push（`vscode.yml` はタグの push も）と `workflow_dispatch` は、コミットごとのグループになる。PR の event のグループの文字列は変わらない。
2. `targets.yml` の「Documentation examples」を suites から strings-tools へ移す。
3. `targets.yml` の「Frontend output independent of the thread count」を fast から suites へ移し、bundle の手順が作った `target/release/tsuzuri` を使う。fast の「Release compiler」を削る。
4. `targets.yml` の冒頭のグループの説明（古い「35 to 55 minutes」を含む）、`concurrency` の説明、新しいステップの置き場所の説明を改める。
5. `.github/instructions/ci.instructions.md` の runner の数の記述を観測に合わせ、コミットごとのグループの理由を足す。

同じ 2 本の実行のステップの時間から見積もった、移動後の job の時間（分）:

| host | suites | strings-tools | fast |
| --- | --- | --- | --- |
| darwin-arm64 | 52.0 / 65.2 | 55.7 / 61.0 | 40.8 / 52.8 |
| linux-x64 | 44.4 / 55.4 | 47.9 / 52.1 | 34.6 / 32.6 |
| linux-arm64 | 44.8 / 44.0 | 49.4 / 49.3 | 35.3 / 36.1 |

darwin-arm64 の macOS の job の時間は、1 本の実行あたり「Release compiler」の約 10 分減る。

## 決定事項（委任で決定、2026-12-05）

- **D1（`main` の実行のグループ）:** コミットごとのグループにする。`main` でも `cancel-in-progress: true` にする案は採らない。実行が 60〜80 分かかり、マージが 1 時間に 1 本以上来る日（12-04 は 11 本）には、どの実行も終わらないまま取り消され続けうる。重なった実行の Linux の job はすぐに始まり、darwin-arm64 の job は macOS の runner を待つ。runner を待つ間も、グループの待ちと違って空いた runner は使われる。
- **D2（範囲）:** 同じ形で待ちと取り消しを観測した `windows.yml` と `vscode.yml` にも同じ変更を入れる。`ci.yml` は実行が短く取り消しもないので変えない。PR の event のグループは変えないので、PR の取り消しの規則は 3 つとも従来どおりである。
- **D3（グループの組み替え）:** 「Documentation examples」は、bundle を作るグループで最も短い strings-tools へ移す。「Frontend output independent of the thread count」は、すでに release のコンパイラを持つ suites へ移し、fast の release のビルドをなくす。例の数・最適化の段階・host は減らさない。`test --doc` を実行する workflow は `targets.yml` だけで、減らすとその host の std の例の検査がなくなるからである。
- **D4（G57 の再実行）:** nextest の `retries` などの自動の再実行は入れない。G57 の 3 回目の観測は `tsuzuri-frontend` のスレッドの std の前提の検査の失敗で、言語サーバーと `tsuzuri check` と同じ解析の経路でメモリーの破損が疑われる。自動で通すと、原因を調べる唯一の手がかりである次の発生の記録が残らない。G57 の crash report を残す手順も、ステップが `failure()` のときだけ動く。再実行がグループを止める問題は D1 で消える。
- **D5（採らない案）:** release のコンパイラと bundle を host ごとの 1 つの job で作り、artifact で配る案は採らない。そのビルドは最長の job の時間に残る。bundle は約 763 MB（手元の `target/toolchain`）あり、1 回のアップロードと 2 回のダウンロードが増える。D3 の後に残る重複は suites と strings-tools の 2 回のビルドだけである。CI だけ軽い release のプロファイルを使う案も採らない。配布物と別のバイナリを検査することになり、ベンチマークの記録（「Benchmark correctness and metric records」の `run-build` など）も変わる。

## 後続の判断

文書の例をモジュールごとに 1 つのプログラムにまとめてビルドする案を、`_perfs/` の PB のチケットとして起票するのは、次の条件 1 を満たしたときである。

- 条件 1: この変更の後の `main` の実行で、darwin-arm64 の最長の job が strings-tools で、その時間が 60 分を超えることが続く。最長の job が strings-tools でない実行は数えない（「条件 1 の補正」）。

起票時に条件 2 としていた「darwin-arm64 の job の作成から開始までの待ちが、しばしば 15 分を超える」は、この案の条件から外した。待ちがしばしば 15 分を超えるときは、macOS の runner の使い方を扱う別のチケットを起票する（「条件 2 の扱い」）。

案の中身は、`[run]` の例をモジュールごとに 1 つのプログラムへまとめ、引数で例を選ぶ入口を持たせてリンクを 1 回にすることである。実行は例ごとに別のプロセスにして、トラップ・終了コード・標準出力を分ける（Rust 2024 の merged doctests と同じ形）。まとめたビルドが失敗したら、1 件ずつのビルドに戻す。観測の手元の測定のとおり 1 件の時間の大半は LLVM・リンク・実行なので、解析のキャッシュでは縮まない。

### 条件 1 の補正（委任で決定、2026-12-06）

この案が縮めるのは、strings-tools の「Documentation examples」だけである。ほかの job が最長の実行では、例をまとめても最長の job の時間は変わらない。そのため、条件 1 は、darwin-arm64 の最長の job が strings-tools である実行だけを数える。

この変更の後の `main` の 5 回の実行（2026-12-05〜12-06）。時間は分。

| 実行 | 最長の darwin-arm64 の job | その時間 | strings-tools | 「Documentation examples」（`-O0` / `-O3`） | darwin-arm64 の job の待ちの最大 |
| --- | --- | --- | --- | --- | --- |
| 47543245378 | strings-tools | 57.8 | 57.8 | 13.6（5.9 / 7.6） | 30 |
| 47550658125 | strings-tools | 56.5 | 56.5 | 14.0（5.2 / 8.7） | 11 |
| 47586020228 | tests-1 | 60.9 | 55.8 | 13.7（5.3 / 8.4） | 0 |
| 47623799058 | tests-1 | 57.1 | 52.7 | 13.2（5.0 / 8.2） | 0 |
| 47626055423 | strings-tools | 55.5 | 55.5 | 13.3（4.5 / 8.8） | 82 |

- 60 分を超えたのは、47586020228 の tests-1 だけである。その大半は「Rust tests」の 59.3 分で、tests-1 は文書の例を実行しない。補正の後の条件 1 では、この実行を数えない。
- 5 回とも、条件 1 を満たしていない。strings-tools が最長だった 3 回は 55.5〜57.8 分である。

### 条件 2 の扱い（委任で決定、2026-12-06）

条件 2（待ち）は、この案を起票する条件から外す。上の 5 回のうち、15 分を超える待ちがあったのは 2 回である。どちらも、先に作られた実行の job が macOS の 5 つの runner を使っていた。

- 47543245378 の待ち（14〜30 分）の間、macOS の 5 つの runner は、直前の `main` の実行 47532612943（この変更の前の構成）の darwin-arm64 の 4 つの job、`vscode.yml` の 2 つの job、この実行の先に始まった job が使っていた。
- 47626055423 の待ち（64〜82 分）の間、macOS の 5 つの runner は、直前の `main` の実行 47623799058 の darwin-arm64 の 4 つの job（07:37〜08:34 UTC）、この実行より先（07:54 UTC）に作られた PR の実行 47625124001（`ci:targets`）の darwin-arm64 の 4 つの job（08:24〜09:29 UTC）、`vscode.yml` の 2 つの job、この実行の先に始まった job が使っていた。

この案で縮むのは、strings-tools の「Documentation examples」（13.2〜14.0 分）の一部だけである。その job の後ろで待つ job が早く始まるのもその分だけで、ほかの job の後ろの待ちは変わらない。待ちの長さを決めるのは、同時に動く darwin-arm64 の job の数（`targets.yml` の 1 回の実行の 4 つ、`vscode.yml` の 1 回の実行の 1 つ、`ci:targets` を付けた PR の実行）と、macOS の 5 つの runner である。そのため、待ちがしばしば 15 分を超えるときは、macOS の runner の使い方（同時に動く darwin-arm64 の job の数）を扱う別のチケットを起票する。

## 検証

- `node tests/platforms.mjs`、`node scripts/check-pr-ready.mjs`。
- PR の event では、`windows.yml` と `vscode.yml` のラベルなしの実行が従来どおり作られて skip されることで、式の構文と PR のグループを確かめる。
- `ci:targets` を付けた PR の `targets.yml` の実行で、移したステップを含む 13 の job が通ることを確かめる。

### PR #224 の `targets.yml` の実行（47528364915、2026-12-05）

13 の job がすべて通った。job の時間（分、開始から終了まで）を、観測の 2 本の実行（47508921354 / 47501881518）と見積もりに並べる。

| host | group | 47508921354 | 47501881518 | 見積もり | PR #224 |
| --- | --- | --- | --- | --- | --- |
| darwin-arm64 | suites | 63.8 | 80.0 | 52.0〜65.2 | 69.5 |
| darwin-arm64 | strings-tools | 40.3 | 41.3 | 55.7〜61.0 | 61.5 |
| darwin-arm64 | fast | 55.0 | 68.1 | 40.8〜52.8 | 42.4 |
| darwin-arm64 | tests-1 | 39.6 | 51.5 | 変更なし | 59.6 |
| linux-x64 | suites | 51.4 | 66.2 | 44.4〜55.4 | 47.5 |
| linux-x64 | strings-tools | 37.3 | 37.7 | 47.9〜52.1 | 65.2 |
| linux-x64 | fast | 44.1 | 40.9 | 32.6〜34.6 | 35.6 |
| linux-x64 | tests-1 | 39.0 | 27.2 | 変更なし | 26.4 |
| linux-x64 | tests-2 | 25.4 | 31.5 | 変更なし | 24.6 |
| linux-arm64 | suites | 49.6 | 48.1 | 44.0〜44.8 | 41.0 |
| linux-arm64 | strings-tools | 40.6 | 41.1 | 49.3〜49.4 | 49.8 |
| linux-arm64 | fast | 46.0 | 46.7 | 35.3〜36.1 | 34.2 |
| linux-arm64 | tests-1 | 37.3 | 38.8 | 変更なし | 39.0 |

- 移したステップと削ったステップ: 「Documentation examples」は strings-tools で darwin-arm64 16.0 分（suites で 15.4 / 19.7）、linux-x64 16.4 分（10.6 / 14.4）、linux-arm64 8.3 分（8.8 / 8.2）。「Frontend output independent of the thread count」は suites で darwin-arm64 5.8 分（fast で 3.6 / 4.9）、linux-x64 4.2 分（3.6 / 3.6）、linux-arm64 3.8 分（4.0 / 4.1）。fast からなくなった「Release compiler」は darwin-arm64 10.6 / 10.4 分、linux-x64 5.9 / 4.7 分、linux-arm64 6.7 / 6.5 分だった。
- 見積もりを超えた 2 つの job は、ステップが全体に遅い VM に当たった。darwin-arm64 suites は bundle の手順が 14.9 分（10.0 / 13.2）で、同じ実行の tests-1 も、G65 が変えていない「Rust tests」が 58.3 分（38.2 / 49.8）だった。linux-x64 strings-tools はどのステップも基準の約 1.3 倍で、「Compact strings (PM03)」が 19.4 分（14.2 / 14.5）、「Benchmark correctness and metric records」が 9.9 分（7.1 / 7.2）だった。1 本の実行では job の時間の見積もりを確かめられないので、後続の判断は merge 後の `main` の実行で行う。
- darwin-arm64 の 4 つの job は、作成から開始まで 44〜89 分待った。#223 の PR の実行（47524325024）、#222 のマージの `main` の実行（47527878135）、`vscode.yml` の package の job が、macOS の 5 つの runner を使っていた（原因 2。この変更は扱わない）。
- 同じ時間帯に原因 1 も再び起きた。#223 のマージの `main` の実行（47532612943）は 14:48:41 に作られたが、job が作られたのは前の `main` の実行（47527878135）が終わった 15:32:53 で、44 分グループで待った。

## 受け入れ条件

- [x] `ci:targets` を付けた PR の `targets.yml` の実行で、13 の job がすべて通る。各 job の時間をこのチケットに記録している。
- [x] PR の event のグループの文字列が変わらない（末尾に足す式は `pull_request` のとき空文字列）。
- [x] fast の group に、`target/release/tsuzuri` を読むステップが残っていない。
