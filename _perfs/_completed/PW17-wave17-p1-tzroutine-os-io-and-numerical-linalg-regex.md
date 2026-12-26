# PW17: Wave 17: 並行ランタイム（`tzroutine`）・OS 入出力とソケット・数値計算と正規表現（`Math`・`Rational`・`Linalg`・`Polynomial`・`Regex`）の欠陥を直す（P1 の 25 件の一括実装）

| 項目 | 内容 |
| --- | --- |
| ID | PW17 |
| 分類 | Wave（実装単位の親チケット。優先度 P1 × 機能領域「並行ランタイム（`tzroutine`）・OS 入出力とソケット・数値計算と正規表現の欠陥修正」） |
| 優先度 | P1（`tzroutine` の偽デッドロック・起床漏れ・スタック見積もり不足、OS 入出力/ソケットの異常終了・データ混入、数値・線形代数・正規表現の誤計算を直す） |
| 規模 | XL（子チケット 25 件：S 18 件・M 7 件） |
| 依存 | [GB37](../../_features/_completed/GB37-false-deadlock-while-host-thread-will-wake.md), [GB38](../../_features/_completed/GB38-wasm-threads-false-deadlock-help-rule.md), [GC19](../../_features/_completed/GC19-wake-an-idle-processor-after-handoff-and-yield.md), [GC20](../../_features/_completed/GC20-refresh-running-record-after-blocking-call.md), [GC21](../../_features/_completed/GC21-preempt-loops-of-bulk-copies-and-fills.md), [GC22](../../_features/_completed/GC22-keep-readiness-for-every-waiter-of-a-socket.md), [GB04](../../_features/_completed/GB04-seq-callback-missing-from-concurrency-callgraph.md), [GB07](../../_features/_completed/GB07-tzroutine-stack-bound-undercounts-aggregate-spills.md), [GB08](../../_features/_completed/GB08-net-read-frame-jumps-over-tzroutine-stack-guard.md), [GB09](../../_features/_completed/GB09-tzroutine-stack-bound-ignores-llvm-inlining.md), [GC98](../../_features/_completed/GC98-process-run-overlap-sigpipe-and-inherited-pipe.md), [GC99](../../_features/_completed/GC99-file-write-to-broken-pipe-ends-process-by-sigpipe.md), [GD01](../../_features/_completed/GD01-concurrent-io-gets-mixes-lines-over-1025-bytes.md), [GD02](../../_features/_completed/GD02-closed-std-descriptor-reused-by-opened-file.md), [GB44](../../_features/_completed/GB44-net-accept-unix-drops-closed-client-on-macos.md), [GD71](../../_features/_completed/GD71-rational-approximate-and-zero-plus-min.md), [GB35](../../_features/_completed/GB35-floor-div-and-ieee-remainder-wrong-integer-quotient.md), [GD17](../../_features/_completed/GD17-regex-nullable-loop-priority.md), [GB40](../../_features/_completed/GB40-linalg-pivot-tolerance-false-singular.md), [GB41](../../_features/_completed/GB41-svd-rotation-threshold-never-settles.md), [GB42](../../_features/_completed/GB42-cholesky-solve-batched-factor-vector-rhs.md), [GB43](../../_features/_completed/GB43-einsum-ellipsis-different-ranks-trap.md), [GD40](../../_features/_completed/GD40-eig-scale-invariance.md), [GD41](../../_features/_completed/GD41-eig-shared-blocks-and-shift-stalls.md), [GD50](../../_features/_completed/GD50-polynomial-roots-balance-companion-matrix.md) |
| 後続 | – |
| 関連 | [PW16](PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md)（前の Wave）、[PW18](../PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md)（次の Wave）、[PW06](PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md)・[PW07](PW07-wave7-general-mechanisms-for-functional-style-parity.md)、[PW12-appendix-coverage.md](PW12-appendix-coverage.md)（形式モデル検証の調査範囲） |
| 子チケット | GB37・GB38・GC19・GC20・GC21・GC22・GB04・GB07・GB08・GB09・GC98・GC99・GD01・GD02・GB44・GD71・GB35・GD17・GB40・GB41・GB42・GB43・GD40・GD41・GD50 |
| 状態 | done（2026-12-26。子チケット 25 件を 3 レーン並列バッチトレインで実装・統合） |
| 起票 | 2026-12-24（Lean 4 と F* の形式モデル検証 3 回（`GA62`〜`GA88`・`GD80`〜`GE11`・`PR74`〜`PR75`）と 71 領域網羅調査（`GA89`〜`GD79`・`PB53`〜`PB54`・`PR76`〜`PR97`）の全未着手 `todo` 369 件を、優先度×機能領域ごとに 15〜28 件のキリの良い実装単位 `PW12`〜`PW28` へ再編成。調査範囲は [PW12-appendix-coverage.md](PW12-appendix-coverage.md) を参照） |
| 承認 | 不要（承認が要った子チケットは、2026-12-24 にすべて承認済み。D-75: GB37・GB38・GC99・GB40・GD50） |
| 改善する劣位 | 並行処理の偽デッドロックやスタック破壊、パイプや並行標準入力での SIGPIPE・行混入、線形代数・有理数・正規表現での誤った計算結果が起きる |
| 手本にする既存実装 | [PW08](PW08-wave8-defects-found-by-the-functional-style-audit.md)・[PW10](PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md)・[PW11](PW11-wave11-follow-ups-from-the-wave6-implementation-and-reviews.md)（ファイル非重複レーンによるバッチトレイン実装と独立健全性レビュー） |
| 主な影響ファイル | `docs/architecture/03-frontend-and-types.md`（7 件）、`std/Linalg.tz`（7 件）、`tests/linalg.rs`（7 件）、`tests/tzroutine.mjs`（7 件）、`docs/language/05-control-and-expressions.md`（5 件）、`src/runtime/tzroutine.c`（5 件）、`tests/tzroutine_runtime.c`（5 件）、`tests/tzroutine_runtime.mjs`（5 件）、`docs/architecture/02-build-cache-and-platform.md`（4 件）、`docs/architecture/05-llvm-wasm-and-abi.md`（4 件）、`src/llvm_tzroutine_stack.rs`（3 件）、`src/runtime/os.c`（3 件）。共有合成ホットスポット（`_features/README.md`・`_perfs/README.md`・`docs/language.md`・`docs/architecture.md`）はトレイン統合コミットで一括更新する（G70） |
| 計測対象 | なし（性能の向上は主張しない。D-75〜D-77 の方針に従い、今正しく動くプログラムの命令数・使用メモリ・確保回数・コードサイズを増やさないことを子チケットの受け入れ条件で確かめる） |

## 実装者向け早見

- このチケットは **Wave 17（PW17）の親チケット**です。優先度 **P1** のうち「**並行ランタイム（`tzroutine`）・OS 入出力とソケット・数値計算と正規表現の欠陥修正**」に属する子チケット **25 件**を束ねています。
- 全未着手 `todo` 369 件は、優先度順（P0: `PW12`〜`PW13`、P1: `PW14`〜`PW17`、P2: `PW18`〜`PW23`、P3: `PW24`〜`PW28`）かつ機能領域ごとに 17 個の Wave に分割しています（D1）。
- 「依存」のない子チケットは互いに独立して着手でき、同じファイル群を触るものだけ下の「レーン」の順に直列マージします。並列作業の前に `node scripts/repo-kb.mjs train --limit 25 --lanes <K>` でファイル非重複を確認してください（D2）。
- すべての修正は [GUIDE.md D-75〜D-77](../../_features/GUIDE.md#d-75-性能を優先した決定の承認gc34-など-72-件) の性能最優先方針に従います。今正しく動くプログラムの実行命令数・メモリ使用量・確保回数・コードサイズを増やさない形を保ってください。

## 目的

1. `tzroutine` のホスト待機・WASM threads デッドロック判定、アイドル P 起床、ブロッキング復帰後のプリエンプション、バルクループ協調チェック、複数ソケット待機、`Seq` コールグラフ辺、スタック上限とガードを正す。
2. `Process.run` と `File` パイプ書き込みの SIGPIPE、並行 `IO.gets` の長行混入、閉じた標準記述子 0〜2 の再利用、macOS `Net.accept_unix` の接続破棄をなくす。
3. `Rational`・`Math.floor_div`/`ieee_remainder`・`Linalg`（ピボット・SVD・Cholesky・`einsum`・`eig`）・`Polynomial.roots`・`Regex` 空一致ループ優先度の誤計算を解消する。

## 着手条件と停止条件

### 着手条件

- `main` の最新の `ci.yml` が成功していること。
- 着手する子チケットの再現プログラムが、その時点のコンパイラでも再現すること。先行する修正ですでに解消していた場合は、解消したコミットと回帰テストを子チケットに記録して閉じること。
- 先行する優先度の Wave（`PW12`〜`PW16`）と同じファイルを変更するチケットは、先行 Wave 側の該当チケットが `main` にマージされた後に着手すること。

### 停止条件

- **S1**: 子チケットの修正で、今受理されて正しく動いているプログラムが拒否されるか結果が変わる場合（承認済みの仕様変更を除く）、または D-75〜D-77 に反する性能退行が見つかった場合。そのチケットをトレインから外し、測定値を添えて `blocked` にする。
- **S2**: バッチトレインの CI で 1 つの子チケットだけが失敗する場合。`git rebase --onto` でそのコミットを切り離し、健全なコミット群を先に着地させる（G70）。

## 現状と計測

再現手順・形式モデルの反例（`<ID>-appendix-model.md`）・根本原因の位置は各子チケットの「現状」にあります。

| ID | 種別 | 内容 | 優先 | 規模 |
| --- | --- | --- | --- | --- |
| [GB37](../../_features/_completed/GB37-false-deadlock-while-host-thread-will-wake.md) | デッドロックの判定の誤り。正しいプログラムを終わらせる | ホストのスレッドが共有の `Anchor` か `MainThread.post` を通して終わらせる待ちが、デッドロックと判定され、プロセスがトラップで終わる | P1 | M |
| [GB38](../../_features/_completed/GB38-wasm-threads-false-deadlock-help-rule.md) | デッドロックの判定の誤り。待つスレッドがほかのチャンクを手伝う条件の誤り | `--wasm-feature threads` で、`DataChannel` で受け渡しをする 2 つのチャンクのほかに、Worker の数以上のチャンクがあると、デッドロックと判定されてトラップする | P1 | M |
| [GC19](../../_features/_completed/GC19-wake-an-idle-processor-after-handoff-and-yield.md) | 活性。スケジューラーの起こし忘れ | ほかの tzroutine がブロッキング呼び出しに入ると、空いた P が使われず、走れる tzroutine がその呼び出しの終わりまで走らないことがある | P1 | S |
| [GC20](../../_features/_completed/GC20-refresh-running-record-after-blocking-call.md) | 活性。プリエンプションの信号を別の OS スレッドに送る | ブロッキング呼び出しから戻った tzroutine がプリエンプトされなくなり、ほかの tzroutine が走らないままになることがある | P1 | S |
| [GC21](../../_features/_completed/GC21-preempt-loops-of-bulk-copies-and-fills.md) | 活性。プリエンプションの検査を入れる場所の漏れ | 大きい配列の複製や長い文字列の比較をくり返すループがプリエンプトされず、ほかの tzroutine が走らないままになる | P1 | M |
| [GC22](../../_features/_completed/GC22-keep-readiness-for-every-waiter-of-a-socket.md) | 活性。netpoller の起こし忘れ | 同じソケットを 2 つ以上の tzroutine が待つと、データや接続が届いているのに、1 つが起こされないままになることがある | P1 | S |
| [GB04](../../_features/_completed/GB04-seq-callback-missing-from-concurrency-callgraph.md) | 並行処理とメモリ安全性。コールグラフの辺の不足 | `Seq.map` などのコールバックで起動した tzroutine を `main`・`export`・`test` が待たずに終わり、コールバックが呼ぶ関数のスタックの溢れも検出されない | P1 | S |
| [GB07](../../_features/_completed/GB07-tzroutine-stack-bound-undercounts-aggregate-spills.md) | `tzroutine` のスタックの上限の計算。集約の値の退避を実際より小さく数える | `ubyte` や `bool` の配列を値として渡す `tzroutine` が、スタックの見積もりが小さすぎるためにスタックオーバーフローで終わる | P1 | M |
| [GB08](../../_features/_completed/GB08-net-read-frame-jumps-over-tzroutine-stack-guard.md) | メモリ安全性。ランタイムの `tzroutine` のスタックのガードが、C の関数の frame より小さい | 128 KiB のスタックで動く `tzroutine` が溢れた状態で `Net.read` を呼ぶと、エラーにならずに、受信したデータがほかの `tzroutine` のスタックに書き込まれる | P1 | S |
| [GB09](../../_features/_completed/GB09-tzroutine-stack-bound-ignores-llvm-inlining.md) | `tzroutine` のスタックの上限の計算。LLVM のインライン展開で大きくなる frame を数えない | 大きいローカル配列を持つ関数を 2 段以上の関数から呼ぶ `tzroutine` が、既定の `-O3` でスタックオーバーフローになる | P1 | M |
| [GC98](../../_features/_completed/GC98-process-run-overlap-sigpipe-and-inherited-pipe.md) | 異常終了。プロセス全体の設定を、重なる呼び出しがそれぞれ保存して戻す競合 | `Process.run` の呼び出しが 2 つ重なると、プロセス全体が SIGPIPE で終わるか、後で起動する子プロセスが SIGPIPE を無視したままになる | P1 | S |
| [GC99](../../_features/_completed/GC99-file-write-to-broken-pipe-ends-process-by-sigpipe.md) | 異常終了。SIGPIPE を止める場所の誤り | 読み手が閉じたパイプへ `File` で書くと、`Result.Error` が返らずにプロセスが SIGPIPE で終わる（macOS では tzroutine を使うプログラム、`File.write_all` ではすべての POSIX） | P1 | S |
| [GD01](../../_features/_completed/GD01-concurrent-io-gets-mixes-lines-over-1025-bytes.md) | データの混入。1 行を読む途中でロックを放す | 2 つ以上の tzroutine が `IO.gets` を呼ぶと、1,025 バイトを超える行が途中で切れ、別の行の一部とつながって返る | P1 | S |
| [GD02](../../_features/_completed/GD02-closed-std-descriptor-reused-by-opened-file.md) | データの混入。閉じた標準ストリームの記述子の番号を、別のファイルが受け取る | 標準入出力を閉じて起動したプログラムで、`IO.puts` などの出力が最初に開いたファイルかソケットへ書かれ、`IO.gets` がそのファイルの中身を入力として返す | P1 | S |
| [GB44](../../_features/_completed/GB44-net-accept-unix-drops-closed-client-on-macos.md) | データの消失。`accept` の後の `setsockopt` の失敗を、切れた接続とみなす判断の誤り | macOS で、Unix ソケットのクライアントが書き込んですぐ閉じると、`Net.accept_unix` がその接続を届いたデータごと捨て、次の接続を待ち続ける | P1 | S |
| [GD71](../../_features/_completed/GD71-rational-approximate-and-zero-plus-min.md) | 計算の結果の誤り。A: 分母の上限を分子に当てる誤り。B: 範囲検査の抜け | `Rational.approximate` が、整数部が分母の上限より大きい値に上限の数をそのまま返し、`0r` と整数の最小値の足し算と引き算が、オーバーフローにならずに範囲外の値を返す | P1 | S |
| [GB35](../../_features/_completed/GB35-floor-div-and-ieee-remainder-wrong-integer-quotient.md) | 数値の誤り。丸めた中間値で整数の商を決める | `Math.floor_div 2.5 0.7` が 3 ではなく 2 を返し、`Math.ieee_remainder` が非正規化数に近い除数で、最も近い整数商ではない余りを返す | P1 | S |
| [GD17](../../_features/_completed/GD17-regex-nullable-loop-priority.md) | 誤った値。正規表現の繰り返しの優先順位の誤り | `<(.*?)+>` のように、空に一致できる本体を `+`・`{n,}`・`*` で繰り返すと、`Regex.find` と `Regex.captures` が違う範囲を返すか、どちらも Rust の `regex` より長い範囲を返す | P1 | S |
| [GB40](../../_features/_completed/GB40-linalg-pivot-tolerance-false-singular.md) | 数値の誤り。特異行列の判定が、行と列の単位で変わる | 行ごとに大きさが違う正則行列で、`Linalg.det` が 0、`Linalg.slogdet` が `-inf` を返し、`Linalg.solve`・`Linalg.inv` が `SingularMatrix` を返す | P1 | S |
| [GB41](../../_features/_completed/GB41-svd-rotation-threshold-never-settles.md) | 数値計算の誤ったエラー。反復の終了条件が、丸め誤差より厳しい | `Linalg.svdvals [[4, 5], [2, 0], [6, 2]]` や、39 点を通る直線の `Polynomial.fit 1` が、収束しているのに `DidNotConverge` を返す | P1 | S |
| [GB42](../../_features/_completed/GB42-cholesky-solve-batched-factor-vector-rhs.md) | 数値の誤り。中間結果のベクトルを行列として読む | `Linalg.cholesky_solve` に、因子のバッチとベクトルの右辺を渡すと、形も値も誤った結果か、誤った `ShapeMismatch` を返す | P1 | S |
| [GB43](../../_features/_completed/GB43-einsum-ellipsis-different-ranks-trap.md) | 誤ったトラップ。`...` を、オペランドの軸の数より多いラベルに置き換える | `Linalg.einsum "...i,...i->..."` に、`...` の軸の数が違うオペランドを渡すと、エラーではなくトラップになる | P1 | S |
| [GD40](../../_features/_completed/GD40-eig-scale-invariance.md) | 数値の誤り。行列の大きさによらない計算に、絶対値のしきい値と、桁あふれする式を使っている | 要素が 1e-8（`f32` では 3e-4）程度より小さい行列や、1e154 より大きい行列で、`Linalg.eig` が誤った固有値と固有ベクトルを `Result.Ok` で返す | P1 | S |
| [GD41](../../_features/_completed/GD41-eig-shared-blocks-and-shift-stalls.md) | 数値の誤りと、誤ったエラー。固有ベクトルの後退代入、QR 反復のシフト、鏡映の長さ | 同じ振動子が 2 つある系や 1 次遅れを 21 段以上つないだ系の行列で、`Linalg.eig` が固有ベクトルでない列や NaN を返し、下三角の射影行列では `DidNotConverge` か、`f32` で誤った固有値を返す | P1 | M |
| [GD50](../../_features/_completed/GD50-polynomial-roots-balance-companion-matrix.md) | 数値の誤り。固有値の計算の前に行列を平衡化せず、小さい副対角要素を消す判定も粗い | 係数の大きさがそろっていない多項式で、`Polynomial.roots` が、離れた単根をエラーなしに誤った値で返す | P1 | M |

## 仕様

### レーン

同じレーンの子チケットは変更ファイルや周辺ロジックが重なるため、表の順にコミット・統合します。異なるレーンを並列 Worktree で進める際は、共有ホットスポット（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`）を各レーンでは編集せず、章原稿（`docs/language/*.md`・`docs/architecture/*.md`・`std/tensor/*.part`）と `_completed/` への移動のみを行い、統合ブランチの最終コミットで一括合成します（G70）。

| レーン | 子チケット（着手の順） | 主に変えるファイル |
| --- | --- | --- |
| `tzroutine` デッドロック判定・スケジューラ起床・プリエンプション・コールグラフ | [GB37](../../_features/_completed/GB37-false-deadlock-while-host-thread-will-wake.md) → [GB38](../../_features/_completed/GB38-wasm-threads-false-deadlock-help-rule.md) → [GC19](../../_features/_completed/GC19-wake-an-idle-processor-after-handoff-and-yield.md) → [GC20](../../_features/_completed/GC20-refresh-running-record-after-blocking-call.md) → [GC21](../../_features/_completed/GC21-preempt-loops-of-bulk-copies-and-fills.md) → [GC22](../../_features/_completed/GC22-keep-readiness-for-every-waiter-of-a-socket.md) → [GB04](../../_features/_completed/GB04-seq-callback-missing-from-concurrency-callgraph.md) | `docs/architecture/03-frontend-and-types.md`、`src/runtime/tzroutine.c`、`docs/language/04-computation-and-concurrency.md`、`docs/language/05-control-and-expressions.md`、`docs/architecture/05-llvm-wasm-and-abi.md`、`src/llvm_anchor.rs` |
| `tzroutine` スタック見積もりと `Net.read` フレームガード | [GB07](../../_features/_completed/GB07-tzroutine-stack-bound-undercounts-aggregate-spills.md) → [GB08](../../_features/_completed/GB08-net-read-frame-jumps-over-tzroutine-stack-guard.md) → [GB09](../../_features/_completed/GB09-tzroutine-stack-bound-ignores-llvm-inlining.md) | `docs/architecture/05-llvm-wasm-and-abi.md`、`src/llvm_tzroutine_stack.rs`、`src/runtime/tzroutine.c`、`tests/tzroutine.mjs`、`tests/tzroutine.rs`、`tests/tzroutine_runtime.c` |
| OS 入出力・子プロセス・標準記述子・Unix ドメインソケット | [GC98](../../_features/_completed/GC98-process-run-overlap-sigpipe-and-inherited-pipe.md) → [GC99](../../_features/_completed/GC99-file-write-to-broken-pipe-ends-process-by-sigpipe.md) → [GD01](../../_features/_completed/GD01-concurrent-io-gets-mixes-lines-over-1025-bytes.md) → [GD02](../../_features/_completed/GD02-closed-std-descriptor-reused-by-opened-file.md) → [GB44](../../_features/_completed/GB44-net-accept-unix-drops-closed-client-on-macos.md) | `docs/architecture/02-build-cache-and-platform.md`、`src/runtime/os.c`、`src/runtime/io.c`、`docs/language/02-io-trap-debug-test.md`、`src/driver.rs`、`src/runtime/net.c` |
| 数値ランタイム（`Rational`・`Math`）と正規表現（`Regex`） | [GD71](../../_features/_completed/GD71-rational-approximate-and-zero-plus-min.md) → [GB35](../../_features/_completed/GB35-floor-div-and-ieee-remainder-wrong-integer-quotient.md) → [GD17](../../_features/_completed/GD17-regex-nullable-loop-priority.md) | `src/runtime/math.ll`、`src/runtime/math_ext.c`、`src/runtime/numeric.c`、`src/runtime/numeric.ll`、`std/Regex.tz`、`tests/complex.rs` |
| 線形代数と多項式根（`Linalg`・`Polynomial`） | [GB40](../../_features/_completed/GB40-linalg-pivot-tolerance-false-singular.md) → [GB41](../../_features/_completed/GB41-svd-rotation-threshold-never-settles.md) → [GB42](../../_features/_completed/GB42-cholesky-solve-batched-factor-vector-rhs.md) → [GB43](../../_features/_completed/GB43-einsum-ellipsis-different-ranks-trap.md) → [GD40](../../_features/_completed/GD40-eig-scale-invariance.md) → [GD41](../../_features/_completed/GD41-eig-shared-blocks-and-shift-stalls.md) → [GD50](../../_features/_completed/GD50-polynomial-roots-balance-companion-matrix.md) | `std/Linalg.tz`、`docs/language/05-control-and-expressions.md`、`docs/architecture/03-frontend-and-types.md`、`tests/linalg.rs`、`tests/polynomial.rs` |

## 受け入れ条件

- [x] 子チケット 25 件が完了し、それぞれの受け入れ条件を満たして `_completed/` に移動されている（トレインから外すチケットがある場合は、理由と状態を記録する）。
- [x] 各子チケットの再現プログラムがすべて回帰テストとして `tests/` に追加されている。
- [x] ローカル T2 検証、`node scripts/check-pr-ready.mjs`、および必要な `ci:*` ラベルを含む CI がすべて通過している。
- [x] 公開文書（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`・`tsuzuri-docs`）が修正後の動作と同期している。

## 決定事項

- **D1**（2026-12-24、利用者の指示による再編成）: 全未着手 `todo` 369 件を、巨大 Wave を避けて優先度×機能領域ごとに 15〜28 件のキリの良い Wave（`PW12`〜`PW28` の全 17 Wave）へ再編成する。子チケット間の明示的な前提依存が優先度をまたぐ箇所（`GC61 → GC56`、`GC79 → GC77`、`GA77 → GB89 → GD14`）は先行側の Wave に同梱し、Wave 番号順（`PW12 → … → PW28`）だけで依存が逆転しない DAG にする。
- **D2**（既定案）: 子チケットの `依存` 欄には前の Wave の親 ID を入れず、真に前提となる個別チケットのみを書く。これにより `node scripts/repo-kb.mjs train` が個別チケットの完了状態から即座に並列レーンを計算できる。
- **D3**（既定案）: 各子チケットの修正と同じコミットに再現プログラムの回帰テストを含め、1 チケット = 1 自己完結コミットのバッチトレイン（G70）で着地させる。
