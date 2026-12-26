# PW22: Wave 22: 並行ランタイム（`tzroutine`）・OS 入出力とソケット・FFI/バインディング生成・macOS バンドルを改善する（P2 の 23 件の一括実装）

| 項目 | 内容 |
| --- | --- |
| ID | PW22 |
| 分類 | Wave（実装単位の親チケット。優先度 P2 × 機能領域「並行ランタイム（`tzroutine`）・OS 入出力とソケット・FFI/バインディング生成・macOS バンドルの改善」） |
| 優先度 | P2（並行ランタイムの公平性・プリエンプション・待機解除、標準入出力と `BufIo` の境界条件、ObjC/COM/WinMD/Python バインディング、macOS アプリバンドルと ThinLTO ドライバを直す） |
| 規模 | XL（子チケット 23 件：S 16 件・M 7 件） |
| 依存 | [GB20](../_features/GB20-context-done-outlives-last-handle.md), [GB51](../_features/GB51-idle-host-thread-silences-deadlock-report.md), [GC28](../_features/GC28-rwmutex-readers-starve-under-continuous-writers.md), [GC29](../_features/GC29-select-first-choice-of-new-tzroutines-is-not-random.md), [GB21](../_features/GB21-recursion-through-data-has-no-preemption-check.md), [GD46](../_features/GD46-clock-loop-has-no-preemption-check.md), [GB58](../_features/GB58-net-wasm-close-wakes-read-and-write.md), [GB95](../_features/GB95-io-try-functions-report-earlier-stdio-error.md), [GB98](../_features/GB98-io-gets-then-file-stdin-loses-buffered-bytes.md), [GB96](../_features/GB96-bufio-read-line-resumed-after-error.md), [GB97](../_features/GB97-bufio-file-reads-above-1gib.md), [GC87](../_features/GC87-file-close-hangs-after-trapped-read.md), [GD30](../_features/GD30-inherited-foreign-members-in-top-level-code.md), [GD32](../_features/GD32-bindgen-objc-system-headers.md), [GC68](../_features/GC68-bindgen-prune-deletes-other-generated-modules.md), [GC69](../_features/GC69-winmd-shared-count-drops-length.md), [GD60](../_features/GD60-python-bindings-names-and-views.md), [GD61](../_features/GD61-bool-view-gap-bytes.md), [GC02](../_features/GC02-app-bundle-publication-deletes-or-refuses-existing-output.md), [GC03](../_features/GC03-plist-date-with-multibyte-character-panics.md), [GC04](../_features/GC04-macos-thin-lto-debug-info-lost.md), [GC05](../_features/GC05-macos-lld-thinlto-cache-flag.md), [GD07](../_features/GD07-link-c-source-stale-binary.md) |
| 後続 | – |
| 関連 | [PW21](PW21-wave21-p2-codegen-tail-calls-wasm-coverage-and-compile-time.md)（前の Wave）、[PW23](PW23-wave23-p2-stdlib-collections-serde-numerics-tensor-and-gpu.md)（次の Wave）、[PW06](_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md)・[PW07](_completed/PW07-wave7-general-mechanisms-for-functional-style-parity.md)、[PW12-appendix-coverage.md](_completed/PW12-appendix-coverage.md)（形式モデル検証の調査範囲） |
| 子チケット | GB20・GB51・GC28・GC29・GB21・GD46・GB58・GB95・GB98・GB96・GB97・GC87・GD30・GD32・GC68・GC69・GD60・GD61・GC02・GC03・GC04・GC05・GD07 |
| 状態 | todo |
| 起票 | 2026-12-24（Lean 4 と F* の形式モデル検証 3 回（`GA62`〜`GA88`・`GD80`〜`GE11`・`PR74`〜`PR75`）と 71 領域網羅調査（`GA89`〜`GD79`・`PB53`〜`PB54`・`PR76`〜`PR97`）の全未着手 `todo` 369 件を、優先度×機能領域ごとに 15〜28 件のキリの良い実装単位 `PW12`〜`PW28` へ再編成。調査範囲は [PW12-appendix-coverage.md](_completed/PW12-appendix-coverage.md) を参照） |
| 承認 | 不要（承認が要った子チケットは、2026-12-24 にすべて承認済み。D-75: GB20・GC28・GB98・GD61・GD07） |
| 改善する劣位 | `Context.done` やアイドルホストスレッドの待機・デッドロック報告、データ経由再帰や時計ループのプリエンプション、`BufIo`/標準入力のバッファ引き継ぎ、各種 FFI 生成器と macOS バンドル出力に不具合がある |
| 手本にする既存実装 | [PW08](_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md)・[PW10](_completed/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md)・[PW11](_completed/PW11-wave11-follow-ups-from-the-wave6-implementation-and-reviews.md)（ファイル非重複レーンによるバッチトレイン実装と独立健全性レビュー） |
| 主な影響ファイル | `docs/architecture/03-frontend-and-types.md`（6 件）、`src/driver.rs`（5 件）、`docs/language/01-overview-and-declarations.md`（4 件）、`src/runtime/tzroutine.c`（4 件）、`src/llvm.rs`（3 件）、`tests/tzroutine_runtime.c`（3 件）、`tests/tzroutine_runtime.mjs`（3 件）、`docs/architecture/02-build-cache-and-platform.md`（2 件）、`docs/language/02-io-trap-debug-test.md`（2 件）、`docs/language/05-control-and-expressions.md`（2 件）、`docs/language/06-numerics-recursion-abi.md`（2 件）、`src/bindgen_driver.rs`（2 件）。共有合成ホットスポット（`_features/README.md`・`_perfs/README.md`・`docs/language.md`・`docs/architecture.md`）はトレイン統合コミットで一括更新する（G70） |
| 計測対象 | なし（性能の向上は主張しない。D-75〜D-77 の方針に従い、今正しく動くプログラムの命令数・使用メモリ・確保回数・コードサイズを増やさないことを子チケットの受け入れ条件で確かめる） |

## 実装者向け早見

- このチケットは **Wave 22（PW22）の親チケット**です。優先度 **P2** のうち「**並行ランタイム（`tzroutine`）・OS 入出力とソケット・FFI/バインディング生成・macOS バンドルの改善**」に属する子チケット **23 件**を束ねています。
- 全未着手 `todo` 369 件は、優先度順（P0: `PW12`〜`PW13`、P1: `PW14`〜`PW17`、P2: `PW18`〜`PW23`、P3: `PW24`〜`PW28`）かつ機能領域ごとに 17 個の Wave に分割しています（D1）。
- 「依存」のない子チケットは互いに独立して着手でき、同じファイル群を触るものだけ下の「レーン」の順に直列マージします。並列作業の前に `node scripts/repo-kb.mjs train --limit 23 --lanes <K>` でファイル非重複を確認してください（D2）。
- すべての修正は [GUIDE.md D-75〜D-77](../_features/GUIDE.md#d-75-性能を優先した決定の承認gc34-など-72-件) の性能最優先方針に従います。今正しく動くプログラムの実行命令数・メモリ使用量・確保回数・コードサイズを増やさない形を保ってください。

## 目的

1. `Context.done` 通知継続、アイドルホストスレッド下のデッドロック報告、`RwMutex` 読み手飢餓防止、新規 `tzroutine` の `select` 乱択、データ経由再帰と関数値時計ループのプリエンプションを整える。
2. WebAssembly ソケット `close` 起床、`IO.try_*` エラー状態リセット、`BufIo.read_line` 再開と 1 GiB 超読み取り、`IO.gets` と `File.stdin` の共有バッファ（D-75）、トラップ後の `File.close` を直す。
3. 最上位コードでの継承メンバー解決、ObjC システムヘッダー `bindgen`、WinMD `bindgen` の他生成物保護と共有長属性、Python バインディングと `bool` ビュー境界、macOS `--emit app` と `Info.plist`・ThinLTO デバッグ情報と LLD キャッシュフラグ・`--link` C ヘッダー依存キャッシュを直す。

## 着手条件と停止条件

### 着手条件

- `main` の最新の `ci.yml` が成功していること。
- 着手する子チケットの再現プログラムが、その時点のコンパイラでも再現すること。先行する修正ですでに解消していた場合は、解消したコミットと回帰テストを子チケットに記録して閉じること。
- 別 Wave にある前提チケット（GB51 は [PW17](_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) の [GB37](../_features/_completed/GB37-false-deadlock-while-host-thread-will-wake.md)、GB51 は [PW16](_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) の [GB36](../_features/_completed/GB36-trap-boundary-restores-caller-thread-state.md)）を先に `main` へ着地させてから、該当する子チケットに着手すること。
- 先行する優先度の Wave（`PW12`〜`PW21`）と同じファイルを変更するチケットは、先行 Wave 側の該当チケットが `main` にマージされた後に着手すること。

### 停止条件

- **S1**: 子チケットの修正で、今受理されて正しく動いているプログラムが拒否されるか結果が変わる場合（承認済みの仕様変更を除く）、または D-75〜D-77 に反する性能退行が見つかった場合。そのチケットをトレインから外し、測定値を添えて `blocked` にする。
- **S2**: バッチトレインの CI で 1 つの子チケットだけが失敗する場合。`git rebase --onto` でそのコミットを切り離し、健全なコミット群を先に着地させる（G70）。

## 現状と計測

再現手順・形式モデルの反例（`<ID>-appendix-model.md`）・根本原因の位置は各子チケットの「現状」にあります。

| ID | 種別 | 内容 | 優先 | 規模 |
| --- | --- | --- | --- | --- |
| [GB20](../_features/GB20-context-done-outlives-last-handle.md) | 並行処理。取り消しと期限の通知が届かない | `Context` のハンドルが drop された後は、親を取り消しても期限が来ても `done` のチャンネルが閉じず、待っている tzroutine が終わらない | P2 | M |
| [GB51](../_features/GB51-idle-host-thread-silences-deadlock-report.md) | デッドロックの判定の誤り。PR36 によるデグレ | `Mutex` などを使う `export` を 1 度呼んだホストのスレッドが残っていると、誰も起こせない待ちが報告されず、止まったままになる | P2 | M |
| [GC28](../_features/GC28-rwmutex-readers-starve-under-continuous-writers.md) | 並行処理。読み手が待ち続ける | 書き手が途切れない `RwMutex` では、待っている `with_read` が、書き込みが全部終わるまで入れない | P2 | M |
| [GC29](../_features/GC29-select-first-choice-of-new-tzroutines-is-not-random.md) | 並行処理。乱数の種の混ぜ方の不足 | 新しい tzroutine の 1 回目の `select` は、すぐにできるアームが複数あると、ほとんどが同じアームを選ぶ | P2 | S |
| [GB21](../_features/GB21-recursion-through-data-has-no-preemption-check.md) | `tzroutine` のプリエンプション。再帰の検査の入れ漏れ | レコードのフィールドや配列に入れた関数を通る再帰がプリエンプトされず、`--backend fast` と `tsuzuri test` でほかの `tzroutine` が計算の終わりまで待たされる | P2 | S |
| [GD46](../_features/GD46-clock-loop-has-no-preemption-check.md) | `tzroutine` のプリエンプション。ループの検査の入れ漏れ | 時計を読むループのように、重い処理を関数値の中だけで呼ぶループがプリエンプトされず、`--backend fast` と `tsuzuri test` でほかの `tzroutine` がループの終わりまで待たされる | P2 | S |
| [GB58](../_features/GB58-net-wasm-close-wakes-read-and-write.md) | 誤った結果と、終わらない待機。Node.js のグルーの、閉じたハンドルの扱い | wasm32（Node.js）で、ほかの `tzroutine` がソケットを閉じると、待っている `Net.read` は「相手の送信終了」を返し、待っている `Net.write` は終わらない | P2 | S |
| [GB95](../_features/GB95-io-try-functions-report-earlier-stdio-error.md) | 標準入出力。前の呼び出しのエラーを、今の呼び出しの結果として返す | `IO.try_puts` が一度失敗すると、その後は書き込めても `WriteFailed` を返し続け、`IO.try_gets` が一度失敗すると、入力の終端が `None` にならず `ReadFailed` のままになる | P2 | S |
| [GB98](../_features/GB98-io-gets-then-file-stdin-loses-buffered-bytes.md) | 標準入出力。同じ標準入力を読む 2 つの API の片方だけが先読みバッファを持つ | `IO.gets` の後に `File.stdin ()` から読むと、行と一緒に届いた続きのバイトが読めず、終端と報告されるか、入力を待ち続ける | P2 | M |
| [GB96](../_features/GB96-bufio-read-line-resumed-after-error.md) | 標準ライブラリ。行の区切りの判定が、今回の呼び出しで読んだバイトだけを見る | `BufIo.read_line` をタイムアウトなどのエラーの後に呼び直すと、行末の `\r` が残ることと、改行のない最後の行が `Ok false` になることがある | P2 | S |
| [GB97](../_features/GB97-bufio-file-reads-above-1gib.md) | 標準ライブラリ。1 回のシステムコールの上限を、`ByteRead` のインスタンスが利用者に返す | `File.Handle` を `BufIo` で読むとき、1 GiB を超える読み込み先かバッファを渡すと、ファイルを読まずに `invalid input` になる | P2 | S |
| [GC87](../_features/GC87-file-close-hangs-after-trapped-read.md) | ハング。トラップで飛ばされる後始末 | `--trap-mode return` で `File.read` がメモリ不足でトラップすると、同じハンドルの `File.close` が永久に戻らない | P2 | S |
| [GD30](../_features/GD30-inherited-foreign-members-in-top-level-code.md) | 正しいプログラムの拒否。名前の収集が最上位のコードを調べない | `Main.tz` の最上位のコードで、継承した COM のメソッドか Objective-C のメンバーを派生の名前で呼ぶと、`E1002`（未知の名前）になる | P2 | S |
| [GD32](../_features/GD32-bindgen-objc-system-headers.md) | Objective-C のヘッダーからの生成。ヘッダーの順序、宣言し直したメンバー、セレクターの検査 | `tsuzuri bindgen --objc` が、macOS の SDK のヘッダーの 4 つの普通の書き方で、何も生成しないか、`check` を通らないモジュールを生成する | P2 | M |
| [GC68](../_features/GC68-bindgen-prune-deletes-other-generated-modules.md) | ファイルの消失。古い生成ファイルを見分ける条件の誤り | `tsuzuri bindgen --winmd … -o DIR` が、`DIR` の下にある C ヘッダーと Objective-C の生成モジュールと、空のディレクトリ（`.git/refs` を含む）を、何も表示せずに消す | P2 | S |
| [GC69](../_features/GC69-winmd-shared-count-drops-length.md) | FFI。長さの情報を失う宣言の生成 | 2 つのバッファが 1 つの長さの引数を共有する関数を `tsuzuri bindgen --winmd` で生成すると、長さの引数が宣言から消え、C の関数が短い方の配列の外を読み書きする | P2 | S |
| [GD60](../_features/GD60-python-bindings-names-and-views.md) | 生成コード。インデントの誤りと、名前の衝突 | `--emit bindings-py` が、テンソルのビューとハンドルを一緒に受け取る `export def` でインポートできないモジュールを、フィールド `__x` と `tz__x` を持つレコードで属性が 1 つ足りないクラスを出力する | P2 | S |
| [GD61](../_features/GD61-bool-view-gap-bytes.md) | ホスト ABI。値の検査の範囲の誤り | `ref Tensor.View<bool>` を受け取る `export def` に、要素の間のバイトが 0・1 でない正しいビューを渡すと、入口でトラップする | P2 | M |
| [GC02](../_features/GC02-app-bundle-publication-deletes-or-refuses-existing-output.md) | データの消失と誤った拒否。出力先にあるものの判定の誤り | `build --emit app` の配置が失敗すると、出力先に後から現れた他人のディレクトリや別のビルドのバンドルが消え、自分が作ったバンドルが次のビルドで `E2003` になることもある | P2 | M |
| [GC03](../_features/GC03-plist-date-with-multibyte-character-panics.md) | コンパイラのパニック | `Info.plist` に足すファイルの `<date>` が 20 バイトで、ASCII でない文字を含むと、コンパイラがパニックする | P2 | S |
| [GC04](../_features/GC04-macos-thin-lto-debug-info-lost.md) | デバッグ情報の消失 | macOS で `-g --lto thin` を付けたビルドが成功しても、`.dwarf` と `.dSYM` に関数も行も 1 つも入らない | P2 | S |
| [GC05](../_features/GC05-macos-lld-thinlto-cache-flag.md) | リンカーに渡す引数の誤り。正しいプログラムがビルドできない | macOS で `TSUZURI_LINKER=lld` を設定すると、`--lto thin` のビルドと、IR が 192 KiB 以上のプログラムの既定のビルドが `E2002` で失敗する | P2 | S |
| [GD07](../_features/GD07-link-c-source-stale-binary.md) | ビルドキャッシュ。内容だけでは結果が決まらないファイルをキーに使う | `--link answer.c` で渡した C のソースが読み込むヘッダーを変えても、`run`・`build`・`test` が変更前の実行ファイルをキャッシュから使う | P2 | S |

## 仕様

### レーン

同じレーンの子チケットは変更ファイルや周辺ロジックが重なるため、表の順にコミット・統合します。異なるレーンを並列 Worktree で進める際は、共有ホットスポット（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`）を各レーンでは編集せず、章原稿（`docs/language/*.md`・`docs/architecture/*.md`・`std/tensor/*.part`）と `_completed/` への移動のみを行い、統合ブランチの最終コミットで一括合成します（G70）。

| レーン | 子チケット（着手の順） | 主に変えるファイル |
| --- | --- | --- |
| `tzroutine` 同期とプリエンプション: `Context`・ホストスレッド・`RwMutex`・`select`・間接ループ | [GB20](../_features/GB20-context-done-outlives-last-handle.md) → [GB51](../_features/GB51-idle-host-thread-silences-deadlock-report.md) → [GC28](../_features/GC28-rwmutex-readers-starve-under-continuous-writers.md) → [GC29](../_features/GC29-select-first-choice-of-new-tzroutines-is-not-random.md) → [GB21](../_features/GB21-recursion-through-data-has-no-preemption-check.md) → [GD46](../_features/GD46-clock-loop-has-no-preemption-check.md) | `docs/architecture/03-frontend-and-types.md`、`src/runtime/tzroutine.c`、`src/llvm.rs`、`docs/language/05-control-and-expressions.md`、`src/llvm_concurrency.rs`、`src/llvm_preempt.rs` |
| ソケット・標準入出力・`BufIo`・トラップ後の `File.close` | [GB58](../_features/GB58-net-wasm-close-wakes-read-and-write.md) → [GB95](../_features/GB95-io-try-functions-report-earlier-stdio-error.md) → [GB98](../_features/GB98-io-gets-then-file-stdin-loses-buffered-bytes.md) → [GB96](../_features/GB96-bufio-read-line-resumed-after-error.md) → [GB97](../_features/GB97-bufio-file-reads-above-1gib.md) → [GC87](../_features/GC87-file-close-hangs-after-trapped-read.md) | `docs/architecture/02-build-cache-and-platform.md`、`docs/language/02-io-trap-debug-test.md`、`src/runtime/io.c`、`src/runtime/os-windows.h`、`src/runtime/os.c`、`std/BufIo.tz` |
| FFI とバインディング生成: ObjC/COM 継承メンバー・ObjC/WinMD `bindgen`・Python と `bool` ビュー | [GD30](../_features/GD30-inherited-foreign-members-in-top-level-code.md) → [GD32](../_features/GD32-bindgen-objc-system-headers.md) → [GC68](../_features/GC68-bindgen-prune-deletes-other-generated-modules.md) → [GC69](../_features/GC69-winmd-shared-count-drops-length.md) → [GD60](../_features/GD60-python-bindings-names-and-views.md) → [GD61](../_features/GD61-bool-view-gap-bytes.md) | `docs/language/01-overview-and-declarations.md`、`src/bindgen_driver.rs`、`docs/architecture/03-frontend-and-types.md`、`docs/language/06-numerics-recursion-abi.md`、`src/bindgen_objc.rs`、`src/bindgen_winmd.rs` |
| macOS アプリバンドル・`Info.plist`・ThinLTO デバッグ/LLD・C ソース `--link` キャッシュ | [GC02](../_features/GC02-app-bundle-publication-deletes-or-refuses-existing-output.md) → [GC03](../_features/GC03-plist-date-with-multibyte-character-panics.md) → [GC04](../_features/GC04-macos-thin-lto-debug-info-lost.md) → [GC05](../_features/GC05-macos-lld-thinlto-cache-flag.md) → [GD07](../_features/GD07-link-c-source-stale-binary.md) | `src/driver.rs`、`src/plist.rs`、`docs/architecture/01-overview-and-principles.md`、`docs/language/01-overview-and-declarations.md`、`docs/language/06-numerics-recursion-abi.md`、`src/app_bundle.rs` |

## 受け入れ条件

- [ ] 子チケット 23 件が完了し、それぞれの受け入れ条件を満たして `_completed/` に移動されている（トレインから外すチケットがある場合は、理由と状態を記録する）。
- [ ] 各子チケットの再現プログラムがすべて回帰テストとして `tests/` に追加されている。
- [ ] ローカル T2 検証、`node scripts/check-pr-ready.mjs`、および必要な `ci:*` ラベルを含む CI がすべて通過している。
- [ ] 公開文書（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`・`tsuzuri-docs`）が修正後の動作と同期している。

## 決定事項

- **D1**（2026-12-24、利用者の指示による再編成）: 全未着手 `todo` 369 件を、巨大 Wave を避けて優先度×機能領域ごとに 15〜28 件のキリの良い Wave（`PW12`〜`PW28` の全 17 Wave）へ再編成する。子チケット間の明示的な前提依存が優先度をまたぐ箇所（`GC61 → GC56`、`GC79 → GC77`、`GA77 → GB89 → GD14`）は先行側の Wave に同梱し、Wave 番号順（`PW12 → … → PW28`）だけで依存が逆転しない DAG にする。
- **D2**（既定案）: 子チケットの `依存` 欄には前の Wave の親 ID を入れず、真に前提となる個別チケットのみを書く。これにより `node scripts/repo-kb.mjs train` が個別チケットの完了状態から即座に並列レーンを計算できる。
- **D3**（既定案）: 各子チケットの修正と同じコミットに再現プログラムの回帰テストを含め、1 チケット = 1 自己完結コミットのバッチトレイン（G70）で着地させる。
