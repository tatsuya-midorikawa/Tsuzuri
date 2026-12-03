# TZ16: tzroutine のランタイムの C のテストが CI でときどき落ちる（Windows x64 の `stack_size` は Xeon Platinum 8573C の runner だけで、`donor` の spinning の数は Windows x64 と Linux arm64 の ThreadSanitizer で）

| 項目 | 内容 |
| --- | --- |
| ID | TZ16 |
| 優先度 | P2（CI の再実行の原因。2026-11-18 は 2 回続けて Windows x64 のゲートを落とし、そのたびに 25 分の job を流し直した。調べた結果がランタイムの不具合（あふれが報告されない、spinning の数が戻らない）なら P1 に上げる） |
| 規模 | M（まず失敗を説明できる情報をテストに出させ、runner で再現する。直す側は原因しだいで、`src/runtime/tzroutine-windows.h`・`src/runtime/tzroutine.c` か `tests/tzroutine_runtime.c` の検査） |
| 依存 | TZ01, TZ02, TZ08（すべて done） |
| 後続 | – |
| 状態 | done |
| 起票 | 2026-11-18（CI の短縮（PR #109・#110）の `ci:full` の実行で、Windows x64 のゲートの `tzroutine runtime (TZ01)` が 2 回続けて別の検査で落ちたため。利用者の依頼で起票。2026-11-02 以降の `windows.yml` の 493 回と `targets.yml` の 82 回の実行のログから、失敗を検査・runner の CPU・ビルドごとに分けた） |
| 承認 | 不要（検査の情報を増やし、原因に合わせてランタイムかテストを直す。言語の意味・診断・生成コードは変えない。ランタイムの振る舞いを変えるときは、その差をこのチケットに記録する） |
| 改善する劣位 | CI の信頼性: 変更と関係なく Windows x64 のゲートが落ち、失敗した job を流し直すまでマージできない。不具合の可能性: (1) ある CPU で、tzroutine のスタックのあふれが Windows の `STATUS_STACK_OVERFLOW` で終わらない。(2) スケジューラーの spinning の M の数 `tzr_sched.nmspinning` が 10 秒たっても 0 に戻らない（数え間違いか、起こした M が起きない） |
| 手本にする既存実装 | `tests/tzroutine_runtime.c` の `run_child_with`（Windows は `CreateProcessA` と `GetExitCodeProcess`）、`test_stack_size`・`test_donor`、`tests/tzroutine_runtime.mjs`（`-O0`・`-O3` × `TSUZURI_MAXPROCS` 1・2・4、Linux の TSan・ASan のビルド）、`src/runtime/tzroutine-windows.h` の `tzr_fiber_create`（`CreateFiberEx(commit, reserve, …)`。64 KiB の reserve なら commit は 16 KiB）、`src/runtime/tzroutine.c` の `tzr_wakep`・`tzr_startm`・`tzr_findrunnable`・`tzr_serve_pwait`・`tzr_schedule`（`nmspinning` を増減する所） |
| 主な影響ファイル | `tests/tzroutine_runtime.c`, `tests/tzroutine_runtime.mjs`, `src/runtime/tzroutine.c`（手順 1 のテスト用の M の登録。マクロを定義しないビルドは変えない。手順 3 は原因しだい）, `src/runtime/tzroutine-windows.h`（原因しだい）, `.github/instructions/ci.instructions.md`（Windows の教訓）, `_features/README.md` |

## 目的

`tests/tzroutine_runtime.c` の 2 つの検査が、変更と関係なく CI でときどき失敗する理由を突き止め、原因を直す。
失敗は CI の再実行を強いるだけでなく、ランタイムの不具合を隠している可能性がある。
どちらの検査も、今は失敗したときに原因を判断する情報（子の終了コード、スケジューラーの状態）を出さない。

1. **`stack_size`**: 64 KiB の tzroutine のスタックで 100 KiB の再帰をする子が、`STATUS_STACK_OVERFLOW` で終わらない（`tests/tzroutine_runtime.c:485`、`check failed: overflowed(s)`）。
2. **`donor`**: 100 回の各回の後、`tzr_sched.nmspinning` が 10 秒以内に 0 に戻らない（`tests/tzroutine_runtime.c:972`、`check failed: atomic_load(&tzr_sched.nmspinning) == 0`）。

## 現状（2026-11-18、`main` の `f01b5b8b` で確認）

### 調べた範囲

- `windows.yml`: 2026-11-02 以降の 493 回の実行のうち、`tzroutine runtime (TZ01)` を実行した 195 個の job。成功 138、失敗 22、skip 35。
- 失敗した 22 個のうち、11-02〜11-04 の TZ 系のブランチの多くは開発中に直った失敗です。`fp_mode` の x87 の状態、`netpoll_pipe`（デバッグ用のブランチ）、検査の行を出さずに落ちた TZ07・TZ08・TZ11・TZ12 のブランチの 8 個がそれです。残りが下の 2 種類です。
- `targets.yml`（Linux・macOS）: 2026-11-02 以降の 82 回の実行の `tzroutine, Channel and select` の手順。成功 161、失敗 17。失敗のうち `donor` は 3 個でした。
- runner の CPU は、各 job の `Show tools` が出す `Win32_Processor` の `Name` です。

### 1. `stack_size`：Windows x64 の Xeon Platinum 8573C の runner だけで落ちる

失敗した 4 回は、すべて `INTEL(R) XEON(R) PLATINUM 8573C` の runner でした。

| 日付 | ブランチ（run） | ビルド | 検査 |
| --- | --- | --- | --- |
| 2026-11-02 | `feat/tz04-select`（41475396555） | `tzroutine-O0.exe`, `TSUZURI_MAXPROCS=1` | `tests/tzroutine_runtime.c:472`（当時の行）`overflowed(s)` |
| 2026-11-03 | `feat/tz06-sync`（41713573957） | 同上 | 同上 |
| 2026-11-06 | `main`（42189140369） | 同上 | `:485` `overflowed(s)` |
| 2026-11-18 | `test/split-slow-tests`（PR #110、44261343261） | 同上 | 同上 |

同じ期間に TZ01 の手順が成功した Windows x64 の job の CPU は次のとおりです。

| CPU | 成功 | `stack_size` の失敗 |
| --- | --- | --- |
| AMD EPYC 7763 | 29 | 0 |
| AMD EPYC 9V74 | 20 | 0 |
| AMD EPYC 9V45 | 7 | 0 |
| Intel Xeon Platinum 8573C | 5 | 4 |
| Intel Xeon Platinum 8370C | 3 | 0 |

8573C では 9 回中 4 回落ち、ほかの CPU では 59 回落ちていません。
Windows arm64（Cobalt 100）、Linux、macOS ではこの検査は落ちていません。
落ちるのは最初の子（`child-deep-100` を `TSUZURI_TZROUTINE_STACK_KIB=64` で動かす）です。`CHECK` は失敗するとその場でプロセスを終えるので、落ちた実行では後の子は動いていません。8573C で成功した 5 回では、同じ関数の 3 つ目の子（既定の 1 MiB のスタックで 3.5 MiB の再帰をする `child-deep-3500`、`:489`）を含め、すべての子が期待どおりに終わっています。

Windows の子の判定は `overflowed(status)` が `(DWORD)status == STATUS_STACK_OVERFLOW` で、失敗しても実際の終了コードを出しません。
そのため、子が別の例外で終わったのか（`0xC0000005` のアクセス違反、`0xC0000409` の fail fast など）、終了コード 0 で終わったのかは、今のログからは分かりません。

### 2. `donor`：Windows x64 と Linux arm64 の TSan で spinning の数が戻らない

| 日付 | ブランチ（run） | runner | ビルド | 検査 |
| --- | --- | --- | --- | --- |
| 2026-11-04 | `feat/tz12-remove-task`（41875924001） | Windows x64、AMD EPYC 9V45 | `tzroutine-O0.exe`, `TSUZURI_MAXPROCS=2` | `:967`（当時の行） |
| 2026-11-04 | `feat/tz13-remove-async`（41847001735） | Linux arm64 | `tzroutine-tsan`, `TSUZURI_MAXPROCS=4` | `:967` |
| 2026-11-11 | `main`（42938720307） | Linux arm64 | `tzroutine-tsan`, `TSUZURI_MAXPROCS=4` | `:972` |
| 2026-11-12 | `feat/a24-anonymous-unions`（43229349711） | Linux arm64 | `tzroutine-tsan`, `TSUZURI_MAXPROCS=4` | `:972` |
| 2026-11-18 | `ci/parallel-jobs`（PR #109、44250846909） | Windows x64、AMD EPYC 9V74 | `tzroutine-O3.exe`, `TSUZURI_MAXPROCS=2` | `:972` |

Windows x64 では 60 回あまりのうち 2 回、Linux arm64 では 50 回あまりのうち 3 回（すべて ThreadSanitizer のビルド）です。
OS をまたいで起きるので、Windows に固有の問題ではなく、スケジューラーの問題と考えられます。
検査のコメントは「M は数マイクロ秒で休む。混んだ runner は起こした M をしばらく動かさないことがある（#88 の windows.yml で 2 秒を超えた）。10 秒の上限は休まない spinner のため」としています。
10 秒は、混んだ runner での遅れとしては長すぎます。

### 関連する観測（このチケットの対象外）

Linux の `locked_yielders`（`:2090`、`yields_after_queued < 100`）も 3 回落ちています。11-04 の TZ12・TZ13 のブランチの x64 の TSan、11-05 の `main` の arm64 の guard 付きのビルドです。
11-05 より後は落ちていません。同じように時間に依存する検査なので、調べる途中で似た原因が見つかれば記録します。

## 仮説

### `stack_size`

- **H1（例外の配送に要るスタック）**: 8573C（第 5 世代 Xeon、Emerald Rapids）は AMX を持ち、表のほかの CPU（Xeon 8370C と 3 つの AMD EPYC）は持ちません。
  例外を配送するとき、OS は `CONTEXT` と拡張状態（XSAVE の領域）を利用者のスタックに積みます。拡張状態が大きいと、64 KiB の reserve のファイバーでは、guard page を踏んだ後に配送する余地が足りないことがあります。そのとき、`STATUS_STACK_OVERFLOW` ではなく別の例外か fail fast で終わります。
  8573C で成功した実行で 1 MiB のスタックの子が落ちなかったことと、8573C でも毎回は落ちないこと（VM が拡張状態をどう見せるか、再帰がどこで guard page を踏むか）は、この仮説と矛盾しません。ただ、確かめてはいません。
- **H2（子の別の終わり方）**: 子が overflow の前か後に別の理由で終わっている（scheduler のスレッドの終了の競合など）。終了コードが分かれば H1 と区別できます。

### `donor`

- **H3（数え間違い）**: `nmspinning` を増やした後に減らさない経路がある。`tzr_wakep` は数を 1 にしてから `tzr_startm(NULL, 1)` を呼びます。idle の P が無ければ `tzr_startm` が減らします。M を起こすとき（`tzr_note_wake`）か新しいスレッドを作るときは、その M が spinning のまま走り始め、`tzr_findrunnable`・`tzr_schedule`・`tzr_serve_pwait` のどこかで減らします。どこかで二重に足すか、減らす前に別の経路へ抜けると、数が戻りません。
- **H4（起こした M が起きない）**: `tzr_startm` が idle の M に P を渡して起こしたが、その M が起きない（Windows の note、Linux の futex の待ちで合図を失う）。この場合、その M が持つ P も使われないままになります。
- **H5（遅れ）**: 起こした M が 10 秒以上走らない。TSan や混んだ Windows の VM でも 10 秒は長いので、可能性は低いと見ています。H3・H4 を退けてから考えます。

## 調査と修正の手順

### 手順 1: 失敗を説明できる情報をテストに出させる

- `run_child_with` の呼び出し側が、期待と違う終了を報告するとき、実際の値を出す。Windows は 16 進の終了コード、POSIX は signal と終了コードです。`CHECK` を、値を書く形（例えば `CHECK_STATUS(overflowed, s)`）にする。
- `test_donor` の待ちが 10 秒を超えたとき、`CHECK` の前にスケジューラーの状態を出す。`nmspinning`・`npidle`・`nmidle`・`npwait`・`mcount`・`runq_size`、M ごとの `spinning`・`p`・`nextp`・待ちの状態、`allp` の各 P の状態と run queue の長さです。テストは `src/runtime/tzroutine.c` を `#include` していて `tzr_sched` を直接読めます。
  - ただし、全 M の一覧 `tzr_sched.allm` と `tzr_m.all_next` は `TZR_ASYNC` のときだけあり、`TZR_ASYNC` は macOS と Linux の TSan でないビルドでだけ有効です（`src/runtime/tzroutine.c` の 232 行）。`donor` が落ちた Windows と TSan のビルドでは M を列挙できません（`midle` の連鎖は休んでいる M だけです）。
  - そこで、どのビルドでも使える M の登録を足す。製品のランタイムを変えないよう、テストが `#include` の前に定義するマクロ（例えば `TZR_TEST_INTROSPECTION`）のときだけ、`tzr_startm` が作った M を登録する一覧を持たせる。`TZR_ASYNC` の `allm` と同じく、M は解放しないので、登録だけで足ります。`TZR_ASYNC` が有効なビルドでは、どちらか一方にまとめる（二重に持たない）。
  - 製品のランタイムに一覧を常に持たせる案（M を作るときの atomic な push が 1 回増える）は、手順 3 でスケジューラーを直すときに要るなら、その時に比べる。
- Windows では、`stack_size` の子の前に、使える拡張状態（`GetEnabledXStateFeatures`）と、`InitializeContext2(CONTEXT_ALL | CONTEXT_XSTATE)` が求める大きさを 1 行出す（H1 の材料）。

この手順だけでもマージしてよい。以後の CI の失敗が、原因を判断する情報を残すようになります。

### 手順 2: 再現する

- **`stack_size`**: 使い捨てのブランチの workflow（`.github/instructions/ci.instructions.md` の、Windows だけで起きる失敗を、そのブランチの `on: push` だけで動く workflow で調べる手順）で、`windows-2022` の job を十数個並べます。各 job で `stack_size` の子を、64・96・128・256 KiB のスタックでそれぞれ数十回動かし、CPU と終了コードを記録します。8573C が割り当たった job で H1・H2 を判断します。
- **`donor`**: Linux arm64 のコンテナ（Apple Silicon ならネイティブ）で、TSan のビルドと `TSUZURI_MAXPROCS=4` で `donor` を繰り返し動かします。CPU に負荷をかけて（`stress` など）、手順 1 の状態を集めます。Windows x64 は上と同じ使い捨ての workflow で `-O0`・`-O3`、`TSUZURI_MAXPROCS=2` を繰り返します。

### 手順 3: 直す

- **H1 が正しい場合**: ランタイムの側で、あふれを確実に報告する方法を選びます。小さい reserve のときに guard の余地を足す（`tzr_fiber_create` の commit と reserve の関係を見直す）、各スレッドに `SetThreadStackGuarantee` を設定する、の比較です。テストの判定を広げる（別の終了コードも overflow とみなす）のは、その終了コードが overflow だけから来ると説明できたときに限ります。どちらにしたかと、その理由をこのチケットに記録します。
- **H3・H4 が正しい場合**: スケジューラーの数え方か待ちを直し、回帰テスト（その経路を必ず通る、短い `donor` の変形）を足します。
- **H5 だけが残る場合**: 検査を「数が 0 に戻る」から、遅れに左右されない形（その M が P を持たずに休んでいることなど）に変えます。上限を伸ばして通すことはしません。

## 原因特定と実装記録（2026-12-03）

2 つの検査の原因は別々で、どちらも使い捨てのブランチ `tz16-repro` の workflow（`on: push` はそのブランチだけ。調査の後にブランチを削除）で再現し、修正の前後を同じ VM で比較しました。
workflow は 6 回流しました。結論が失敗の run は 2 回目の `47012350589` だけで、これは修正前のランタイムで `stack_size` の失敗を再現した run です（AMX を含む 2 個の VM の job が、CI と同じ検査で落ちた）。ほかの 5 回は、修正後の検査が 1 回でも落ちれば job が失敗する作りで、すべて成功しました。最後の `47026647370` は、PR のブランチの先頭（`4c5301db`）の内容です。
仮説 H1 は成立し、H2〜H5 は成立しませんでした。`donor` の原因は、仮説になかった検査の側の競合（下の H6）です。

### `stack_size`: AMX を有効にした VM では、例外の `CONTEXT` が Fiber の既定のガード領域に収まらない（H1）

- **原因**: Windows は、スタックの溢れの例外を、溢れたスタックのガード領域に `CONTEXT`（プロセッサの拡張状態 XState を含む）を書いて配送します。
  `windows-2022` の Xeon Platinum 8573C の VM の一部は XState に AMX（ビット 17・18）を含み（`GetEnabledXStateFeatures` が `0x608e7`。含まない VM は `0xe7`）、`InitializeContext(CONTEXT_ALL | CONTEXT_XSTATE)` の求める大きさが 3,247 バイトから 11,567 バイトになります。
  `CreateFiberEx` の Fiber の保証（`SetThreadStackGuarantee`）は 0 で、既定のガード領域はこの `CONTEXT` を収められません。そのため、溢れは `STATUS_STACK_OVERFLOW`（`0xC00000FD`）ではなく `STATUS_ACCESS_VIOLATION`（`0xC0000005`）でプロセスを終わらせていました。
  CPU の型番ではなく VM ごとに決まり、該当する VM では毎回起きます。起票時の「8573C で 9 回中 4 回」は、AMX を有効にした VM に当たった回数です。8573C に限らず、Xeon 6973P-C の VM でも同じでした。
- **再現の記録**（run `47010996430`・`47012350589`・`47015065116`・`47016233611`・`47017393526`・`47026647370`。Windows x64 の job は合わせて 204 個で、VM も 204 個）: XState が `0x608e7` の VM は 8 個でした（8573C の 23 個のうち 6 個、Xeon 6973P-C の 2 個のうち 2 個。OS はどれも Windows Server 2022 の `10.0.20348.5870`）。
  その 8 個では、修正前のランタイムのテスト（手順 1 だけのコミット `be120250` など）の子が、64 KiB・128 KiB・256 KiB・既定の 1 MiB のどのスタックでも、`TSUZURI_MAXPROCS` 1・2 の各 30 回すべてで `0xC0000005` で終わりました（`stack_size` は 10 回中 10 回失敗。`tests/tzroutine_runtime.mjs` は CI の失敗と同じ `tzroutine-O0.exe stack_size {"TSUZURI_MAXPROCS":"1"}` で失敗）。
  子を測ったほかの 81 個の VM（8573C の `0xe7` が 9 個、AMD EPYC 7763・9V45・9V74 の `0x807`・`0x8e7` が 72 個）では、すべて `0xC00000FD` でした。最後の 2 回の run の残りの 115 個（8573C と Xeon Platinum 8370C の `0xe7`、AMD EPYC の `0x807`・`0x8e7`）は、XState だけを調べて終えています。
  起票時に「8573C で成功した実行では既定の 1 MiB のスタックの子も期待どおりに終わった」と書いた実行は、AMX を含まない VM のものです。該当する VM では 1 MiB のスタックでも同じ結果になります。
- **Fiber だけの確認**（同じ 8 個の VM、ランタイムなしの小さいプログラム）: 予約 64 KiB〜1 MiB・commit 4〜64 KiB のどの組み合わせでも、保証 0 と 8 KiB は `0xC0000005`、12 KiB 以上（12・16・20・24・32 KiB）は `0xC00000FD` でした（各 10 回。12・20・24 KiB は後の 6 個の VM で測定）。commit の大きさは結果を変えません。
  Fiber にしていない普通のスレッド（予約 256 KiB）も、保証 0 では `0xC0000005`、16 KiB 以上では `0xC00000FD` です。該当しない VM では、保証 0 でも `0xC00000FD` です。
- **修正後の確認**: `0x608e7` の VM のうち、最後の 2 回の run の 5 個（6973P-C が 2 個、8573C が 3 個）では、最終の修正（保証 16 KiB）で、上の子がすべて `0xC00000FD`（各 30 回）、`stack_size` が `-O0`・`-O3` の各 10 回とも成功し、`tests/tzroutine_runtime.mjs` の全体が 3 回ずつ通りました（1 回 540 件。5 個の VM で合わせて、子の `0xC00000FD` が 2,400 回、`stack_size` が 100 回、全体が 15 回）。その前の 1 個（8573C）では、保証を `CONTEXT` + 2 ページ（20 KiB）にした版で同じ結果でした。
  回数は再現率から決めました。該当する VM では修正前が 100% 失敗するので、VM ごとの 30 回 × 16 構成で足ります。該当する VM に当たる率が 4%（204 個のうち 8 個）なので、XState だけを先に調べる job を 60 個ずつ 2 回流して 5 個を得ました。
  最終の修正の `tests/tzroutine_runtime.mjs` は、該当しない Windows x64 の 24 個、Windows arm64 の 2 個、Linux arm64 の 4 個（ThreadSanitizer と AddressSanitizer のビルドを含む 806 件）の job でも通りました。
- **H2（子の別の終わり方）**: 成立しません。子は毎回、溢れの時点で `0xC0000005` で終わります。
- **修正**（ランタイム。`src/runtime/tzroutine-windows.h`・`src/runtime/tzroutine.c`）: `tzr_init` が x64 で `InitializeContext(CONTEXT_ALL | CONTEXT_XSTATE)` の求める大きさを 1 回調べ、1 ページ（4,096 バイト）を超える機械でだけ、各 G の Fiber が最初の tzroutine の前（`tzr_fiber_start` の先頭）に `SetThreadStackGuarantee` を設定します。
  値は `CONTEXT` + 1 ページをページ単位に切り上げたもので（`tzr_guarantee_for_context`）、上の VM では 16 KiB です（確認できた最小の 12 KiB に 1 ページの余裕）。
  手順 3 の 2 案のうち「commit と reserve の関係を見直す」は、commit を変えても結果が変わらなかったので採りませんでした。テストの判定を広げる案（`0xC0000005` も溢れとみなす）は、ほかのアクセス違反と区別できなくなるので採りませんでした。
- **ランタイムの振る舞いの差**: 該当する機械（例外の `CONTEXT` が 1 ページを超える x64 の Windows）でだけ変わります。
  tzroutine のスタックの溢れが、文書どおり `0xC00000FD` で終わるようになります（確かめたのは `tests/tzroutine_runtime.c` のビルドです。生成した実行ファイルの W07 の VEH の報告は、該当する VM では確かめていません）。
  各 tzroutine のスタックの使える部分が保証の分（上の VM で 16 KiB）だけ減ります。64 KiB のスタックで 24 KiB の再帰が動くことと、溢れが `0xC00000FD` になることを、どの Windows の機械でも `child-guarantee-fits`・`child-guarantee-overflow`（`tzr_fiber_guarantee` を AMX の機械の値にして動かす子）で検査します。
  新しい Fiber の作成と最初の切り替えは、該当する 3 個の VM の 2,000 個 × 3 回で、4.0〜4.8 µs から 4.6〜5.6 µs になりました（同じ VM の中の差は +0.5〜0.9 µs。Fiber だけのプログラムで、保証 20 KiB を設定して測った値です。再利用する Fiber は設定し直しません）。
  ほかの機械（保証 0 のまま、設定の呼び出しなし）と、Windows 以外は変わりません。W28 の固定した Fiber の 64 KiB の保証は、この保証より大きいのでそのままです。
  停止条件の「利用者から見える振る舞いが変わる」に当たりますが、2026-12-03 の依頼で設計の判断を委任されているので、この差を記録して進めました。`benchmarks/run-tzroutine.mjs` は Windows の該当する機械でしか差が出ず、その機械では測っていません（上の Fiber の作成の時間が、測った唯一の性能の値です）。

### `donor`: 検査が数を 2 回読んでいた（H6。H3・H4・H5 は不成立）

- **原因**: 検査は `while (nmspinning != 0 && 10 秒以内) yield;` の後で `CHECK(nmspinning == 0)` と、数をもう 1 回読んでいました。
  スコープの `join` が戻った後も、その回の最後の G を走らせた M は仕事を探し、数マイクロ秒だけ spinning に数えられます。待ちが 0 を読んだ直後にその M が spinning になると、2 回目の読みが 1 を見ます。ランタイムの数え方と起こし方は正しく、テストの側の競合です。
- **再現の記録**: 手順 1 の出力は、run `47010996430` で記録した 53 回の失敗（Windows x64 が 38 回、Linux arm64 が 15 回。構成ごとに最初の失敗だけを記録）のすべてで「待ちは 0.000000〜0.000001 秒で 0 を読んで終わり、直後の読みが 1」でした。数は 38〜129 µs の後に 0 に戻り、失敗の直後の状態は、すべての P が idle、すべての M が `midle`、`spinning=0`、`park.set=0` でした。10 秒の上限に達した実行はありません。
  - run `47010996430` の Windows x64（20 個の job、各ビルド・各 P の数で 300 回ずつ）: 修正前は 24,000 回中 519 回失敗（`-O0`・2 P が 281、`-O0`・4 P が 128、`-O3`・2 P が 75、`-O3`・4 P が 35）、修正後は 24,000 回中 0 回。
  - 同じ run の Linux arm64（4 個の job）: 修正前は ThreadSanitizer のビルドが 2,400 回中 13 回、`-O0`・`-O3` が 4,800 回中 10 回失敗。修正後は 7,200 回中 0 回。run `47016233611`・`47026647370` の 4 個の job の ThreadSanitizer のビルドは、修正前が 1,200 回中 8 回、修正後が 1,200 回中 0 回。
  - run `47026647370`（PR のブランチの先頭の内容）の Windows x64 の 4 個の job（各構成 300 回）: 修正前は 4,800 回中 152 回失敗、修正後は 4,800 回中 0 回。
  - 回数は再現率から決めました。修正前の失敗率は Windows x64 で約 2%、Linux arm64 の ThreadSanitizer で約 0.6% なので、修正後を Windows x64 で 28,800 回、ThreadSanitizer で 3,600 回動かし、失敗が残っていれば、それぞれ数百回、約 20 回出る回数にしました。
  - ほかの run（`47015065116`・`47016233611`・`47017393526`）の Windows の job は、各構成 100 回ずつで、修正後の失敗が 1 回でもあれば job が失敗するようにしてあり、どの job も成功しました。
  - 手元（Apple M1 Max、load average 約 59）: 元のテストの ThreadSanitizer のビルドが 400 回中 2 回失敗。回の数を増やした版では、修正前は 4 つの構成すべてが 24 万〜77 万回の間に 1 回失敗し、修正後は 400 万回で 0 回でした。
- **H3（数え間違い）・H4（起こした M が起きない）・H5（遅れ）**: 成立しません。数は毎回 0 に戻り、起きていない M も、10 秒に近い待ちもありませんでした。
- **修正**（テスト。`tests/tzroutine_runtime.c` の `test_donor`）: 待ちを終わらせた値をそのまま判定します（2 回目の読みをやめる）。上限の 10 秒は変えていません。spinning のまま休む M があれば数は 0 に戻らないので、検査が守る性質（休む前に spinning をやめる）は変わりません。
  上限に達したときは、スケジューラーの状態を出し、さらに 20 秒待って数が戻るかどうかを出してから失敗します（遅れた M と失われた M を区別するため）。
- ランタイムは変えていないので、手順 3 の回帰テスト（H3・H4 の場合）は足していません。

### 手順 1 で足したもの

- `CHECK_OVERFLOWED`・`CHECK_EXITED`: 子の終わり方の検査（23 か所）が、失敗したときに実際の終わり方を出します（Windows は 16 進の終了コード、POSIX は signal か終了コード）。
- `dump_scheduler`: `nmspinning`・`npidle`・`npwait`・`nmsys`・`runq_size`・`mcount`・`nmidle` などの数、各 P の状態と run queue、各 M の `spinning`・`p`・`nextp`・`oldp`・`curg`・`park.set` と、`midle`・`pwait` のどちらにいるか。
- `TZR_TEST_INTROSPECTION`: テストだけが定義するマクロで、`TZR_ASYNC` のないビルド（Windows、ThreadSanitizer）にも全 M の一覧 `tzr_sched.allm` を持たせます（M を作るときに登録）。`TZR_ASYNC` のビルドは既存の一覧をそのまま使い、一覧を 2 つ持つビルドはありません。マクロを定義しないビルド（製品のランタイム）は、構造体の配置を含めて変わりません。
- Windows x64 の `stack_size` は、子の前に XState の機能と `CONTEXT` の大きさを 1 行出します。

### 調査の途中で見た、対象外の失敗

2026-11-19 以降の `windows.yml` の 146 回の実行（`tzroutine runtime (TZ01)` を実行した Windows x64 の job は 110 個）では、この手順の失敗は `stack_size` が 1 回（2026-11-28、`main`、8573C）で、`donor` はありませんでした。
ほかに、開発中のブランチの失敗が 2 回ありました（run `45341178788` の `pseudo_reenters_runtime` の `tsuzuri_tz_chan_send(c, &i, 1) == TZR_OK`、run `46238644043` の `tzroutine-O0.exe` の `ETIMEDOUT`）。どちらもそのブランチのほかの手順も落ちており、このチケットでは調べていません。`main` で再び出たら別のチケットにします。

## 受け入れ条件

状況（2026-12-03）: 1・2・3・5 番目は満たしました。4 番目の「直した後の `main` の 10 回の実行」は、マージの後にしか確かめられないので、未確認です。
マージの後、`windows.yml` と `targets.yml` の `main` の実行でこの 2 つの検査が落ちたら、手順 1 の出力（終了コード、XState、スケジューラーの状態）を付けて新しいチケットを起票します。

- 2 つの検査が、失敗したときに原因を判断する情報（終了コード、スケジューラーの状態）を出す。
- 原因を特定し、このチケットに記録する（どの仮説か、再現の記録、直した場所）。
- 直した後、使い捨ての workflow で、8573C の runner での `stack_size` と、`donor`（Windows x64 の `-O0`・`-O3`、Linux arm64 の TSan）を繰り返して、1 回も落ちない（回数は手順 2 の再現率から決め、記録する）。
- `windows.yml` の `tzroutine runtime (TZ01)` と `targets.yml` の `tzroutine, Channel and select` が、この 2 つの検査で落ちなくなる。直した後の `main` の 10 回の実行で確かめる。
- ランタイムを変えたときは、`tests/tzroutine_runtime.mjs`（全ビルド）、`node tests/tzroutine.mjs`、`node tests/features.mjs <binary> tzroutine` と、Windows の `windows.yml` が通る。

## 停止条件

次の場合は即興で回避せず、作業を止めて状況と候補案を報告する（GUIDE §13）。

- 原因がランタイムの不具合で、直すとスケジューラーの性能（`benchmarks/run-tzroutine.mjs`）か、利用者から見える振る舞いが変わる。
- 8573C の runner が十分な回数割り当たらず、H1 を判断できない。その場合は手順 1 だけをマージし、以後の CI の失敗が出す情報を待つ。
- 検査の上限を伸ばすか、検査を外さないと通らない。

## 対象外

- `locked_yielders` の失敗（上の「関連する観測」）。似た原因と分かったときだけ扱う。
- Windows のあふれの報告の内容（理由の表示）。Windows の `src/runtime/stack.c` は Unix だけで、Windows は今も理由を出さない。

## ドキュメント

- 原因と直した方法を `.github/instructions/ci.instructions.md` の Windows の教訓に 1 行足す（テストの不安定さだったとき）。ランタイムの不具合だったときは `docs/architecture.md` の tzroutine のスタックかスケジューラーの節と、利用者に見える違いがあれば言語リファレンスの該当ページ（`grep -rn "TSUZURI_TZROUTINE_STACK_KIB" _tsuzuri/language-reference`）を直す。
- `_features/README.md` の TZ16 の行の状態。
