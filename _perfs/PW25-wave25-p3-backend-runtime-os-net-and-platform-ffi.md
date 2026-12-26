# PW25: Wave 25: 最適化・コード生成・ランタイム（`tzroutine`・OS・ソケット・WASI）・FFI（COM・WinMD・macOS バンドル）の軽微な不具合を直す（P3 の 28 件の一括実装）

| 項目 | 内容 |
| --- | --- |
| ID | PW25 |
| 分類 | Wave（実装単位の親チケット。優先度 P3 × 機能領域「最適化・コード生成・ランタイム（`tzroutine`・OS・ソケット・WASI）・FFI（COM・WinMD・macOS バンドル）の軽微な不具合修正」） |
| 優先度 | P3（簡約/融合の計算量、コード生成・高速バックエンド・デバッグ列番号・トラップ種別・スタック溢れ報告、OS/ソケット/WASI、COM/WinMD/macOS バンドルの端の不具合を直す） |
| 規模 | XL（子チケット 28 件：S 24 件・M 4 件） |
| 依存 | [GA96](../_features/GA96-exponential-simplify-time-nested-over-application.md), [PR91](PR91-fusion-analysis-cost-and-cap.md), [PR80](PR80-assign-back-lends-slot-and-smallvec-complexity.md), [GB27](../_features/GB27-tail-jump-forwarded-parameter-drop-order.md), [GA87](../_features/GA87-checked-lcm-i128-fast-backend-e2002.md), [GC45](../_features/GC45-fast-wasm-select-large-phi.md), [GC17](../_features/GC17-freestanding-object-refers-to-memset-pattern16-and-bzero.md), [GE08](../_features/GE08-debug-info-column-above-65535.md), [GB75](../_features/GB75-lone-surrogate-trap-kind.md), [GB28](../_features/GB28-main-stack-overflow-without-report.md), [GB82](../_features/GB82-checksum-runtime-functions-declared-readonly.md), [GC48](../_features/GC48-timer-stop-discards-values-sent-by-the-program.md), [GB70](../_features/GB70-netpoller-retry-after-descriptor-exhaustion.md), [GD15](../_features/GD15-accept-flood-test-counts-refused-connections.md), [GB72](../_features/GB72-net-wasm-keepalive-and-unix-socket-results.md), [GC11](../_features/GC11-wasi-env-var-nul-and-pre-1970-mtime.md), [GC15](../_features/GC15-os-interrupted-reaches-the-caller.md), [GC16](../_features/GC16-windows-dir-ls-of-a-drive-lists-its-root.md), [GE04](../_features/GE04-time-unix-and-file-stat-range-checks.md), [GE05](../_features/GE05-process-run-macos-headerless-file-shell.md), [GD36](../_features/GD36-com-object-iid-out-pointer-and-uncounted-buffer.md), [GD37](../_features/GD37-bindgen-std-type-name-shadow.md), [GC73](../_features/GC73-winmd-unchecked-limits-break-generated-module.md), [GC74](../_features/GC74-winmd-architecture-variants-take-the-name.md), [GC75](../_features/GC75-winmd-decodes-unused-attributes.md), [GC76](../_features/GC76-winmd-name-collisions-renamed-silently.md), [GC13](../_features/GC13-app-bundle-resource-checks-late-and-link-chain-escape.md), [GC14](../_features/GC14-plist-deep-data-lines-differ-from-plutil.md) |
| 後続 | – |
| 関連 | [PW24](PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md)（前の Wave）、[PW26](PW26-wave26-p3-stdlib-collections-serde-regex-numerics-and-tensor.md)（次の Wave）、[PW06](_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md)・[PW07](_completed/PW07-wave7-general-mechanisms-for-functional-style-parity.md)、[PW12-appendix-coverage.md](_completed/PW12-appendix-coverage.md)（形式モデル検証の調査範囲） |
| 子チケット | GA96・PR91・PR80・GB27・GA87・GC45・GC17・GE08・GB75・GB28・GB82・GC48・GB70・GD15・GB72・GC11・GC15・GC16・GE04・GE05・GD36・GD37・GC73・GC74・GC75・GC76・GC13・GC14 |
| 状態 | todo |
| 起票 | 2026-12-24（Lean 4 と F* の形式モデル検証 3 回（`GA62`〜`GA88`・`GD80`〜`GE11`・`PR74`〜`PR75`）と 71 領域網羅調査（`GA89`〜`GD79`・`PB53`〜`PB54`・`PR76`〜`PR97`）の全未着手 `todo` 369 件を、優先度×機能領域ごとに 15〜28 件のキリの良い実装単位 `PW12`〜`PW28` へ再編成。調査範囲は [PW12-appendix-coverage.md](_completed/PW12-appendix-coverage.md) を参照） |
| 承認 | 不要（承認が要った子チケットは、2026-12-24 にすべて承認済み。D-75: PR80・GC17・GC48・GB72・GC11・GD36・GC76） |
| 改善する劣位 | 深い過適用や長い融合パイプラインのコンパイル時間、`SmallVec` 自己代入コピー、高速バックエンドの端の命令、OS/WASI/WebAssembly ソケットの境界条件、WinMD `bindgen` や macOS バンドル検証の細部に軽微な問題がある |
| 手本にする既存実装 | [PW08](_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md)・[PW10](_completed/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md)・[PW11](_completed/PW11-wave11-follow-ups-from-the-wave6-implementation-and-reviews.md)（ファイル非重複レーンによるバッチトレイン実装と独立健全性レビュー） |
| 主な影響ファイル | `docs/language/02-io-trap-debug-test.md`（6 件）、`src/bindgen_winmd.rs`（5 件）、`tests/bindgen_winmd.rs`（5 件）、`tests/os.mjs`（5 件）、`docs/language/06-numerics-recursion-abi.md`（3 件）、`src/runtime/os.c`（3 件）、`docs/architecture/02-build-cache-and-platform.md`（2 件）、`docs/architecture/04-ownership-and-lowering.md`（2 件）、`docs/language/01-overview-and-declarations.md`（2 件）、`src/driver.rs`（2 件）、`src/llvm_traps.rs`（2 件）、`src/llvm/emitter_expr.rs`（2 件）。共有合成ホットスポット（`_features/README.md`・`_perfs/README.md`・`docs/language.md`・`docs/architecture.md`）はトレイン統合コミットで一括更新する（G70） |
| 計測対象 | 性能の子チケット（`PR91`・`PR80`）は、それぞれの「現状」の計測を前後で比べる。不具合の修正は D-75〜D-77 に従い、今正しく動くプログラムの速度・メモリ・コードサイズを悪化させないことを確かめる |

## 実装者向け早見

- このチケットは **Wave 25（PW25）の親チケット**です。優先度 **P3** のうち「**最適化・コード生成・ランタイム（`tzroutine`・OS・ソケット・WASI）・FFI（COM・WinMD・macOS バンドル）の軽微な不具合修正**」に属する子チケット **28 件**を束ねています。
- 全未着手 `todo` 369 件は、優先度順（P0: `PW12`〜`PW13`、P1: `PW14`〜`PW17`、P2: `PW18`〜`PW23`、P3: `PW24`〜`PW28`）かつ機能領域ごとに 17 個の Wave に分割しています（D1）。
- 「依存」のない子チケットは互いに独立して着手でき、同じファイル群を触るものだけ下の「レーン」の順に直列マージします。並列作業の前に `node scripts/repo-kb.mjs train --limit 28 --lanes <K>` でファイル非重複を確認してください（D2）。
- すべての修正は [GUIDE.md D-75〜D-77](../_features/GUIDE.md#d-75-性能を優先した決定の承認gc34-など-72-件) の性能最優先方針に従います。今正しく動くプログラムの実行命令数・メモリ使用量・確保回数・コードサイズを増やさない形を保ってください。

## 目的

1. 簡約器の過適用再書き換えと融合解析の 3 乗時間・上限を改善し、`SmallVec` 等の同一変数代入その場更新（D-75）と大サイズ仮引数末尾ジャンプ解放順を正す。
2. `Int.checked_lcm` `i128` の高速バックエンド対応、高速バックエンド wasm32 の大サイズ `select`/`phi`、macOS `--freestanding` 記号、65,536 列以上の DWARF 列番号、孤立サロゲートのトラップ種別、メインスレッドのスタック溢れ報告、チェックサム関数の LLVM 属性を正す。
3. `Timer.stop`、`EMFILE` 後の netpoller 再試行、wasm32 `Net` keep-alive/Unix ソケット、`accept_flood` テスト、WASI 環境変数と時刻、EINTR 再試行、Windows ドライブ相対 `Dir.ls`、`Time.unix`/`File.stat` 範囲、macOS ヘッダーなし実行ファイル、および `Com.object`・`bindgen` 標準型名衝突・WinMD 上限/アーキテクチャ/属性/衝突診断・macOS `--emit app` リソース事前検査と `Info.plist` 整形を直す。

## 着手条件と停止条件

### 着手条件

- `main` の最新の `ci.yml` が成功していること。
- 着手する子チケットの再現プログラムが、その時点のコンパイラでも再現すること。先行する修正ですでに解消していた場合は、解消したコミットと回帰テストを子チケットに記録して閉じること。
- 別 Wave にある前提チケット（GE05 は [PW17](_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) の [GC98](../_features/_completed/GC98-process-run-overlap-sigpipe-and-inherited-pipe.md)）を先に `main` へ着地させてから、該当する子チケットに着手すること。
- 先行する優先度の Wave（`PW12`〜`PW24`）と同じファイルを変更するチケットは、先行 Wave 側の該当チケットが `main` にマージされた後に着手すること。

### 停止条件

- **S1**: 子チケットの修正で、今受理されて正しく動いているプログラムが拒否されるか結果が変わる場合（承認済みの仕様変更を除く）、または D-75〜D-77 に反する性能退行が見つかった場合。そのチケットをトレインから外し、測定値を添えて `blocked` にする。
- **S2**: バッチトレインの CI で 1 つの子チケットだけが失敗する場合。`git rebase --onto` でそのコミットを切り離し、健全なコミット群を先に着地させる（G70）。

## 現状と計測

再現手順・形式モデルの反例（`<ID>-appendix-model.md`）・根本原因の位置は各子チケットの「現状」にあります。

| ID | 種別 | 内容 | 優先 | 規模 |
| --- | --- | --- | --- | --- |
| [GA96](../_features/GA96-exponential-simplify-time-nested-over-application.md) | コンパイル時間。簡約器が、書き換え済みの引数を捨てて、もう一度書き換える | 関数を返す関数の呼び出しを引数の中に重ねると、既定の設定のビルド時間が 1 段ごとに 2 倍になる | P3 | S |
| [PR91](PR91-fusion-analysis-cost-and-cap.md) | コンパイル時間と、配列の融合の上限 | 1 つの関数の中の配列のパイプラインの融合に、数のほぼ 3 乗の時間がかかり、97 個目からは融合されずに中間の配列が残る | P3 | M |
| [PR80](PR80-assign-back-lends-slot-and-smallvec-complexity.md) | その場で更新できる呼び出しの前後に、値全体の複製が残る。計算量の記載の誤り | `v = SmallVec.set i x v` のように結果を同じ変数へ代入すると、`O(1)` と書かれた操作が 1 回ごとにインライン容量 N 個分のメモリを 2 回以上複製する | P3 | M |
| [GB27](../_features/GB27-tail-jump-forwarded-parameter-drop-order.md) | `Drop` の実行順の誤り | 末尾呼び出しにそのまま渡す 64 バイト超の仮引数が、後の引数の `return` で抜けると、最初ではなく最後に解放される | P3 | S |
| [GA87](../_features/GA87-checked-lcm-i128-fast-backend-e2002.md) | fast バックエンドの `E2002` | `Int.checked_lcm` が `i128`・`i128u` で `@llvm.umul.with.overflow.i128` を直接出力し、`--backend fast` を明示したビルドが `E2002` で失敗する（誤った値は出ない） | P3 | S |
| [GC45](../_features/GC45-fast-wasm-select-large-phi.md) | 高速バックエンドの wasm32。phi の同時代入の誤り | 高速バックエンドの wasm32 が、大きい aggregate の phi に `select` の結果を渡す LLVM IR を、誤った値を返すコードに翻訳する | P3 | S |
| [GC17](../_features/GC17-freestanding-object-refers-to-memset-pattern16-and-bzero.md) | 文書が約束した外部シンボルの一覧との違い | macOS の `--freestanding` の object が、仕様の一覧にない C の関数 `memset_pattern16` と `bzero` を参照する | P3 | S |
| [GE08](../_features/GE08-debug-info-column-above-65535.md) | デバッグ情報 | `-g` を付けると、65,536 列目以降の式の列が LLVM IR の上限（65,535）を超え、clang が IR を拒否して `E2002` になる | P3 | S |
| [GB75](../_features/GB75-lone-surrogate-trap-kind.md) | 診断。トラップの種別の誤り | 孤立サロゲートを含む文字列を `Debug.print` や `Utf8String.of_str` に渡すと、トラップの理由が `invalid Unicode encoding` ではなく `numeric runtime trap` になる | P3 | S |
| [GB28](../_features/GB28-main-stack-overflow-without-report.md) | 診断。スタックオーバーフローの報告の漏れと、原因を取り違える `E2005` の文面 | 大きいローカル配列でメインスレッドのスタックが溢れると、`trap: stack overflow` を出さずに SIGSEGV で終わる | P3 | S |
| [GB82](../_features/GB82-checksum-runtime-functions-declared-readonly.md) | LLVM への誤った約束。今は結果に影響しない | CRC-32・CRC-32C・Adler-32 の C の関数が、最初の呼び出しでメモリに書くのに、LLVM IR で `readonly` と宣言されている | P3 | S |
| [GC48](../_features/GC48-timer-stop-discards-values-sent-by-the-program.md) | 値の消失。捨てる値の区別の不足 | `Timer.stop` と `Timer.reset` が、プログラムがタイマーのチャンネルに送った値も捨てる | P3 | S |
| [GB70](../_features/GB70-netpoller-retry-after-descriptor-exhaustion.md) | ランタイム。一時的な失敗を、プロセスが終わるまで覚えている | `tzroutine` が初めてソケットを待つときに記述子が足りないと、記述子が空いた後も、ソケットを待つ `tzroutine` が 1 つにつき OS スレッドを 1 本ずつ使い続ける | P3 | S |
| [GD15](../_features/GD15-accept-flood-test-counts-refused-connections.md) | テスト。OS に切られた接続を、届いたものとして数える | `tests/net_wasm.mjs` の `accept_flood` が、macOS が接続を 1 つでも切ると、コンパイラが正しくても失敗する | P3 | S |
| [GB72](../_features/GB72-net-wasm-keepalive-and-unix-socket-results.md) | 文書と違う結果。Node.js のグルーの 3 件 | wasm32（Node.js）で、`Net.set_keepalive` が 1 秒未満の時間を設定せずに `Ok` を返し、`Net.bind_unix` と `Net.close_unix_listener` の結果も文書と違う | P3 | S |
| [GC11](../_features/GC11-wasi-env-var-nul-and-pre-1970-mtime.md) | WASI のランタイム。native と同じ規則の一部が実装されていない | `--wasm-host wasi` では、NUL を含む名前の `Env.var` が `InvalidInput` ではなく `None` を返し、1970 年より前のファイルの `modified_ns` が 2262 年の値になる | P3 | S |
| [GC15](../_features/GC15-os-interrupted-reaches-the-caller.md) | 文書の誤りと、再試行の抜け | 仕様が「返すことはありません」と書いている `Os.ErrorKind.Interrupted` が、`Net` の `*_ctx` 関数のキャンセルと、割り込まれた `Dir.ls`・`Dir.make` などから返る | P3 | S |
| [GC16](../_features/GC16-windows-dir-ls-of-a-drive-lists-its-root.md) | パスの変換の誤り | Windows で `Dir.ls "C:"` が、ドライブ C のカレントディレクトリではなく `C:\` の一覧を返す | P3 | S |
| [GE04](../_features/GE04-time-unix-and-file-stat-range-checks.md) | 標準ライブラリの結果の誤り | `Time.unix` が `i64` に収まる 1970 年より前の時刻を `Other` エラーにし、`File.stat` が 1677 年の約 0.85 秒間の更新時刻を `i64` の最小値にする | P3 | S |
| [GE05](../_features/GE05-process-run-macos-headerless-file-shell.md) | 標準ライブラリの結果の誤り・シェルの起動 | macOS の `Process.run` が、`#!` の行もヘッダーもない実行可能ファイルを、`posix_spawnp` を通して `/bin/sh` に実行させる | P3 | S |
| [GD36](../_features/GD36-com-object-iid-out-pointer-and-uncounted-buffer.md) | COM オブジェクトの実装。検査の不足と、thunk の早期の戻り | `Com.object` が、IID の重なり、失敗したときの出力ポインター、長さのないバッファの 3 つで、COM の約束と違う動きを診断なしにする | P3 | S |
| [GD37](../_features/GD37-bindgen-std-type-name-shadow.md) | 生成器。予約する型名の抜け | C の構造体の名前が `Maybe`（`--winmd` では `Result`・`ZString`・`ExternAddr` も）だと、`tsuzuri bindgen` の生成したモジュールの中で標準の型が隠れ、`check` が失敗するか、文字列の引数が別の型になる | P3 | S |
| [GC73](../_features/GC73-winmd-unchecked-limits-break-generated-module.md) | 生成器。省く条件の抜け | `tsuzuri bindgen --winmd` が型検査の上限や範囲を超える宣言を警告なしに書き出し、その 1 つのために生成したモジュール全体が `check` で拒否される | P3 | M |
| [GC74](../_features/GC74-winmd-architecture-variants-take-the-name.md) | 生成器。`SupportedArchitecture` の確認の抜けと、名前を割り当てる順の誤り | `tsuzuri bindgen --winmd` が x86 だけの定数を省かずに生成し、x86 の値が元の名前を取る。省いた関数も名前を取り、使える方が `_2` になる | P3 | S |
| [GC75](../_features/GC75-winmd-decodes-unused-attributes.md) | 生成器。正しいメタデータの拒否と、過大なメモリ使用量 | `tsuzuri bindgen --winmd` が、使わない属性まですべて復号するので、配列の引数を持つ属性が 1 つあるだけでファイル全体が `E2002` になり、368 KB のファイルで 900 MB 以上のメモリを使う | P3 | S |
| [GC76](../_features/GC76-winmd-name-collisions-renamed-silently.md) | 生成器。文書の命名規則と、名前の衝突の扱いの違い | `tsuzuri bindgen --winmd` が、名前の衝突した宣言を警告なしに `_2` へ改名する。`--api` の一覧に 1 行足すと、既存の呼び出しが別の関数を呼ぶ | P3 | S |
| [GC13](../_features/GC13-app-bundle-resource-checks-late-and-link-chain-escape.md) | 診断の時期と、入力の検査の漏れ | `build --emit app` が `resources` のディレクトリの中の誤りをコンパイルとリンクの後まで報告せず、別のリンクを通って外へ出るシンボリックリンクはコピーしてしまう | P3 | M |
| [GC14](../_features/GC14-plist-deep-data-lines-differ-from-plutil.md) | 文書が約束したバイト列との違い | 9 段以上の深さにある `<data>` が、`plutil -convert xml1` と違う短い行で `Info.plist` に書かれる | P3 | S |

## 仕様

### レーン

同じレーンの子チケットは変更ファイルや周辺ロジックが重なるため、表の順にコミット・統合します。異なるレーンを並列 Worktree で進める際は、共有ホットスポット（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`）を各レーンでは編集せず、章原稿（`docs/language/*.md`・`docs/architecture/*.md`・`std/tensor/*.part`）と `_completed/` への移動のみを行い、統合ブランチの最終コミットで一括合成します（G70）。

| レーン | 子チケット（着手の順） | 主に変えるファイル |
| --- | --- | --- |
| 簡約・融合のコンパイル時間と自己代入スロット・末尾ジャンプ解放順 | [GA96](../_features/GA96-exponential-simplify-time-nested-over-application.md) → [PR91](PR91-fusion-analysis-cost-and-cap.md) → [PR80](PR80-assign-back-lends-slot-and-smallvec-complexity.md) → [GB27](../_features/GB27-tail-jump-forwarded-parameter-drop-order.md) | `docs/architecture/04-ownership-and-lowering.md`、`src/llvm/emitter_expr.rs`、`src/fusion_law.rs`、`src/llvm_drop_plan.rs`、`src/llvm_inplace.rs`、`src/llvm_simplify.rs` |
| コード生成・高速バックエンド・`--freestanding`・デバッグ列・トラップ種別・スタック報告・属性 | [GA87](../_features/GA87-checked-lcm-i128-fast-backend-e2002.md) → [GC45](../_features/GC45-fast-wasm-select-large-phi.md) → [GC17](../_features/GC17-freestanding-object-refers-to-memset-pattern16-and-bzero.md) → [GE08](../_features/GE08-debug-info-column-above-65535.md) → [GB75](../_features/GB75-lone-surrogate-trap-kind.md) → [GB28](../_features/GB28-main-stack-overflow-without-report.md) → [GB82](../_features/GB82-checksum-runtime-functions-declared-readonly.md) | `docs/language/06-numerics-recursion-abi.md`、`src/driver.rs`、`src/llvm_traps.rs`、`crates/tsuzuri-fast-backend/src/wasm/lower.rs`、`docs/architecture/01-overview-and-principles.md`、`docs/architecture/02-build-cache-and-platform.md` |
| `tzroutine` タイマー・netpoller 再試行・WebAssembly ソケットとテスト | [GC48](../_features/GC48-timer-stop-discards-values-sent-by-the-program.md) → [GB70](../_features/GB70-netpoller-retry-after-descriptor-exhaustion.md) → [GD15](../_features/GD15-accept-flood-test-counts-refused-connections.md) → [GB72](../_features/GB72-net-wasm-keepalive-and-unix-socket-results.md) | `src/runtime/tzroutine.c`、`docs/language/02-io-trap-debug-test.md`、`docs/language/05-control-and-expressions.md`、`src/runtime/bindings-net-host.mjs`、`src/runtime/bindings-net.mjs`、`std/Net.tz` |
| OS・ファイル・時刻・子プロセス・WASI ランタイム | [GC11](../_features/GC11-wasi-env-var-nul-and-pre-1970-mtime.md) → [GC15](../_features/GC15-os-interrupted-reaches-the-caller.md) → [GC16](../_features/GC16-windows-dir-ls-of-a-drive-lists-its-root.md) → [GE04](../_features/GE04-time-unix-and-file-stat-range-checks.md) → [GE05](../_features/GE05-process-run-macos-headerless-file-shell.md) | `docs/language/02-io-trap-debug-test.md`、`src/runtime/os.c`、`src/runtime/os-wasi.c`、`src/runtime/os-windows.h`、`docs/architecture/02-build-cache-and-platform.md`、`std/Dir.tz` |
| COM・WinMD `bindgen`・macOS アプリバンドルと `Info.plist` | [GD36](../_features/GD36-com-object-iid-out-pointer-and-uncounted-buffer.md) → [GD37](../_features/GD37-bindgen-std-type-name-shadow.md) → [GC73](../_features/GC73-winmd-unchecked-limits-break-generated-module.md) → [GC74](../_features/GC74-winmd-architecture-variants-take-the-name.md) → [GC75](../_features/GC75-winmd-decodes-unused-attributes.md) → [GC76](../_features/GC76-winmd-name-collisions-renamed-silently.md) → [GC13](../_features/GC13-app-bundle-resource-checks-late-and-link-chain-escape.md) → [GC14](../_features/GC14-plist-deep-data-lines-differ-from-plutil.md) | `src/bindgen_winmd.rs`、`docs/language/01-overview-and-declarations.md`、`crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs`、`src/app_bundle.rs`、`src/bindgen_objc.rs`、`src/bindgen.rs` |

## 受け入れ条件

- [ ] 子チケット 28 件が完了し、それぞれの受け入れ条件を満たして `_completed/` に移動されている（トレインから外すチケットがある場合は、理由と状態を記録する）。
- [ ] 各子チケットの再現プログラムがすべて回帰テストとして `tests/` に追加されている。
- [ ] ローカル T2 検証、`node scripts/check-pr-ready.mjs`、および必要な `ci:*` ラベルを含む CI がすべて通過している。
- [ ] 公開文書（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`・`tsuzuri-docs`）が修正後の動作と同期している。

## 決定事項

- **D1**（2026-12-24、利用者の指示による再編成）: 全未着手 `todo` 369 件を、巨大 Wave を避けて優先度×機能領域ごとに 15〜28 件のキリの良い Wave（`PW12`〜`PW28` の全 17 Wave）へ再編成する。子チケット間の明示的な前提依存が優先度をまたぐ箇所（`GC61 → GC56`、`GC79 → GC77`、`GA77 → GB89 → GD14`）は先行側の Wave に同梱し、Wave 番号順（`PW12 → … → PW28`）だけで依存が逆転しない DAG にする。
- **D2**（既定案）: 子チケットの `依存` 欄には前の Wave の親 ID を入れず、真に前提となる個別チケットのみを書く。これにより `node scripts/repo-kb.mjs train` が個別チケットの完了状態から即座に並列レーンを計算できる。
- **D3**（既定案）: 各子チケットの修正と同じコミットに再現プログラムの回帰テストを含め、1 チケット = 1 自己完結コミットのバッチトレイン（G70）で着地させる。
