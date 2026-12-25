# PW16: Wave 16: コード生成・ThinLTO・WebAssembly・ホスト ABI・FFI（C/ObjC/COM/Win32）の欠陥を直す（P1 の 19 件の一括実装）

| 項目 | 内容 |
| --- | --- |
| ID | PW16 |
| 分類 | Wave（実装単位の親チケット。優先度 P1 × 機能領域「コード生成・ThinLTO・WebAssembly・ホスト ABI・FFI（C/ObjC/COM/Win32）の欠陥修正」） |
| 優先度 | P1（ターゲット固有コード生成・ThinLTO・WebAssembly `simd128`/ヒープ・トラップ境界・共有ライブラリ・C/ObjC/COM/Win32 FFI の誤動作とクラッシュを直す） |
| 規模 | XL（子チケット 19 件：S 15 件・M 4 件） |
| 依存 | [GA75](../../_features/_completed/GA75-match-i128-switch-wrong-arm-at-o0-aarch64.md), [GC62](../../_features/_completed/GC62-let-rec-direct-call-sees-slice-writes-to-captured-array.md), [GC63](../../_features/_completed/GC63-ensures-body-needs-its-own-scope-for-early-return.md), [GC64](../../_features/_completed/GC64-recursive-cell-leaf-lost-across-alternatives.md), [GB10](../../_features/_completed/GB10-jump-leaks-formatted-hole-buffer.md), [GC18](../../_features/_completed/GC18-thinlto-unify-equal-struct-layouts.md), [GB39](../../_features/_completed/GB39-mask8x32-crosses-cpu-version-boundary.md), [GD84](../../_features/_completed/GD84-wasm-simd128-lane-logical-right-shift.md), [GC23](../../_features/_completed/GC23-wasm-heap-grows-every-round.md), [GB36](../../_features/_completed/GB36-trap-boundary-restores-caller-thread-state.md), [GC80](../../_features/_completed/GC80-trap-return-stale-tracked-entry-double-free.md), [GC81](../../_features/_completed/GC81-shared-libraries-share-tsuzuri-alloc.md), [GD56](../../_features/_completed/GD56-header-callback-types-panic.md), [GD57](../../_features/_completed/GD57-export-replaces-runtime-helper.md), [GB03](../../_features/_completed/GB03-bindgen-narrow-stack-arguments-apple-arm64.md), [GD26](../../_features/_completed/GD26-com-clone-cast-of-temporary-panics.md), [GD27](../../_features/_completed/GD27-objc-block-state-lost-in-parallel-emission.md), [GD28](../../_features/_completed/GD28-pin-callbacks-called-from-objc-release.md), [GD29](../../_features/_completed/GD29-windows-extern-collides-with-runtime-declarations.md) |
| 後続 | – |
| 関連 | [PW15](PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md)（前の Wave）、[PW17](../PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md)（次の Wave）、[PW06](PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md)・[PW07](PW07-wave7-general-mechanisms-for-functional-style-parity.md)、[PW12-appendix-coverage.md](PW12-appendix-coverage.md)（形式モデル検証の調査範囲） |
| 子チケット | GA75・GC62・GC63・GC64・GB10・GC18・GB39・GD84・GC23・GB36・GC80・GC81・GD56・GD57・GB03・GD26・GD27・GD28・GD29 |
| 状態 | done（2026-12-25。全 19 件完了） |
| 起票 | 2026-12-24（Lean 4 と F* の形式モデル検証 3 回（`GA62`〜`GA88`・`GD80`〜`GE11`・`PR74`〜`PR75`）と 71 領域網羅調査（`GA89`〜`GD79`・`PB53`〜`PB54`・`PR76`〜`PR97`）の全未着手 `todo` 369 件を、優先度×機能領域ごとに 15〜28 件のキリの良い実装単位 `PW12`〜`PW28` へ再編成。調査範囲は [PW12-appendix-coverage.md](PW12-appendix-coverage.md) を参照） |
| 承認 | 不要（承認が要った子チケットは、2026-12-24 にすべて承認済み。D-75: GD57；D-76: GD84；D-77: GD84） |
| 改善する劣位 | AArch64 `-O0` の `i128` 分岐、WebAssembly `simd128` 右シフトやヒープ成長、ThinLTO 構造体統合、ホスト公開境界や C/ObjC/COM/Win32 連携で誤動作やビルド失敗が起きる |
| 手本にする既存実装 | [PW08](PW08-wave8-defects-found-by-the-functional-style-audit.md)・[PW10](PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md)・[PW11](PW11-wave11-follow-ups-from-the-wave6-implementation-and-reviews.md)（ファイル非重複レーンによるバッチトレイン実装と独立健全性レビュー） |
| 主な影響ファイル | `tests/features.mjs`（6 件）、`src/llvm.rs`（5 件）、`docs/architecture/01-overview-and-principles.md`（3 件）、`docs/architecture/03-frontend-and-types.md`（3 件）、`docs/language/06-numerics-recursion-abi.md`（3 件）、`src/driver.rs`（3 件）、`src/llvm_abi.rs`（3 件）、`src/llvm_simd.rs`（3 件）、`src/llvm_traps.rs`（3 件）、`src/llvm/tests.rs`（3 件）、`src/runtime/tzroutine.c`（3 件）、`docs/architecture/05-llvm-wasm-and-abi.md`（2 件）。共有合成ホットスポット（`_features/README.md`・`_perfs/README.md`・`docs/language.md`・`docs/architecture.md`）はトレイン統合コミットで一括更新する（G70） |
| 計測対象 | なし（性能の向上は主張しない。D-75〜D-77 の方針に従い、今正しく動くプログラムの命令数・使用メモリ・確保回数・コードサイズを増やさないことを子チケットの受け入れ条件で確かめる） |

## 実装者向け早見

- このチケットは **Wave 16（PW16）の親チケット**です。優先度 **P1** のうち「**コード生成・ThinLTO・WebAssembly・ホスト ABI・FFI（C/ObjC/COM/Win32）の欠陥修正**」に属する子チケット **19 件**を束ねています。
- 全未着手 `todo` 369 件は、優先度順（P0: `PW12`〜`PW13`、P1: `PW14`〜`PW17`、P2: `PW18`〜`PW23`、P3: `PW24`〜`PW28`）かつ機能領域ごとに 17 個の Wave に分割しています（D1）。
- 「依存」のない子チケットは互いに独立して着手でき、同じファイル群を触るものだけ下の「レーン」の順に直列マージします。並列作業の前に `node scripts/repo-kb.mjs train --limit 19 --lanes <K>` でファイル非重複を確認してください（D2）。
- すべての修正は [GUIDE.md D-75〜D-77](../../_features/GUIDE.md#d-75-性能を優先した決定の承認gc34-など-72-件) の性能最優先方針に従います。今正しく動くプログラムの実行命令数・メモリ使用量・確保回数・コードサイズを増やさない形を保ってください。

## 目的

1. AArch64 `-O0` の `switch i128`、`let rec` 固定長配列捕捉、`@ensures` 早期 return スコープ、再帰セル葉解放、補間バッファ解放漏れ、ThinLTO 構造体型統一、`@cpu` `mask8x32` 境界を直す。
2. WebAssembly `simd128` の 8/16-bit 論理右シフト（ThinLTO を維持した最適化後 IR 書き換え、D-77）と WebAssembly ヒープの空きブロック選択を直す。
3. `--trap-mode return` のスレッド状態復元と追跡表、`--emit shared` のアロケータ可視性、`--emit header` とランタイム接頭辞 `tsuzuri_`、`bindgen` と ObjC/COM/Win32 `extern` の不整合を解消する。

## 着手条件と停止条件

### 着手条件

- `main` の最新の `ci.yml` が成功していること。
- 着手する子チケットの再現プログラムが、その時点のコンパイラでも再現すること。先行する修正ですでに解消していた場合は、解消したコミットと回帰テストを子チケットに記録して閉じること。
- 先行する優先度の Wave（`PW12`〜`PW15`）と同じファイルを変更するチケットは、先行 Wave 側の該当チケットが `main` にマージされた後に着手すること。

### 停止条件

- **S1**: 子チケットの修正で、今受理されて正しく動いているプログラムが拒否されるか結果が変わる場合（承認済みの仕様変更を除く）、または D-75〜D-77 に反する性能退行が見つかった場合。そのチケットをトレインから外し、測定値を添えて `blocked` にする。
- **S2**: バッチトレインの CI で 1 つの子チケットだけが失敗する場合。`git rebase --onto` でそのコミットを切り離し、健全なコミット群を先に着地させる（G70）。

## 現状と計測

再現手順・形式モデルの反例（`<ID>-appendix-model.md`）・根本原因の位置は各子チケットの「現状」にあります。

| ID | 種別 | 内容 | 優先 | 規模 |
| --- | --- | --- | --- | --- |
| [GA75](../../_features/_completed/GA75-match-i128-switch-wrong-arm-at-o0-aarch64.md) | 誤コンパイル・AArch64 の `-O0` | `i128`・`i128u` の整数リテラルの `match` が `switch i128` になり、AArch64 ネイティブの `-O0` では対象の下位 64 bit だけで節が選ばれて、どのリテラルとも等しくない値でリテラルの節が実行される | P1 | S |
| [GC62](../../_features/_completed/GC62-let-rec-direct-call-sees-slice-writes-to-captured-array.md) | 誤った結果。捕捉した変数が書き換えられないことの判定の漏れ | `let rec` の関数が捕捉した固定長配列を `Array.sort_mut` などで書き換えると、後で定義した `let rec` の関数からの呼び出しだけが、書き換え後の値を使う | P1 | S |
| [GC63](../../_features/_completed/GC63-ensures-body-needs-its-own-scope-for-early-return.md) | メモリ安全性。早期リターンで解放する範囲の誤り | `@ensures` のある関数で、呼び出しの引数の中から `return` すると、まだ作っていない一時値が解放されるか、作り終えた引数が解放されない | P1 | S |
| [GC64](../../_features/_completed/GC64-recursive-cell-leaf-lost-across-alternatives.md) | 所有権。空になったセルだけを解放する条件の誤り | `match` の 1 つの腕の候補が、同じ変数を再帰共用体の違う深さに束縛すると、セルに残った値が解放されず、利用者定義の `Drop` が実行されないか、メモリが漏れる | P1 | S |
| [GB10](../../_features/_completed/GB10-jump-leaks-formatted-hole-buffer.md) | メモリの解放漏れ。評価を終えた一時値の一覧への登録漏れ | `$"{price:.2} …"` のように `d128`・`f128` を小数の桁数付きで埋め込み、同じ補間の後のプレースホルダーで `return`・`break`・`continue`・例外が起きると、書式のバッファ（`d128` では約 6 KB）が毎回漏れる | P1 | S |
| [GC18](../../_features/_completed/GC18-thinlto-unify-equal-struct-layouts.md) | コード生成の誤りと性能。ThinLTO が関数をほかの unit へ取り込むときに、呼び出しと呼ばれる関数の型がずれる | レコードや文字列の固定長配列を関数に渡すと、wasm32 の既定のビルドが `unreachable` でトラップし、同じ原因で native の小さい関数の呼び出しがインライン展開されない | P1 | S |
| [GB39](../../_features/_completed/GB39-mask8x32-crosses-cpu-version-boundary.md) | メモリ安全性。CPU の版をまたぐ呼び出しのレジスタの不一致 | `@cpu ["avx2"]` の関数が `mask8x32` を関数に渡すか受け取ると、AVX2 のある x86-64 で値が壊れ、借りただけの配列が書き換わるか SIGSEGV で終わる | P1 | S |
| [GD84](../../_features/_completed/GD84-wasm-simd128-lane-logical-right-shift.md) | 誤コンパイル・WebAssembly simd128 | `--wasm-feature simd128` の WebAssembly で、8・16 bit レーンの可変量の論理右シフトと、自動ベクトル化されたループの 8・16 bit の右シフト・回転が、レーンの幅より上のビットの混入で誤った値になる | P1 | M |
| [GC23](../../_features/_completed/GC23-wasm-heap-grows-every-round.md) | WebAssembly のヒープの、空きブロックを選ぶ規則。メモリが足りるプログラムの中断 | 一時配列をまとめて作って捨てるループが、WebAssembly でだけ 1 回ごとにヒープを伸ばし、約 200 KB しか使わないのに 195 回で中断する | P1 | S |
| [GB36](../../_features/_completed/GB36-trap-boundary-restores-caller-thread-state.md) | メモリ安全性と排他制御。捕捉したトラップの後始末の誤り | ホストの関数の中で呼んだ `tsuzuri_try_<name>` がトラップすると、呼び出し元が持つ `Mutex` が解放され、tzroutine のワーカーではプロセスが SIGSEGV で終わる | P1 | M |
| [GC80](../../_features/_completed/GC80-trap-return-stale-tracked-entry-double-free.md) | メモリ安全性。トラップの境界の追跡表に、解放済みのブロックが残る | `--trap-mode return` の呼び出しの中で確保されたブロックを、通常の object の関数か別のスレッドが解放した後でトラップすると、同じブロックがもう一度解放される | P1 | M |
| [GC81](../../_features/_completed/GC81-shared-libraries-share-tsuzuri-alloc.md) | メモリ安全性。公開アロケータのシンボルの解決の誤り | `--emit shared` の共有ライブラリを、ほかの Tsuzuri の実行ファイルかライブラリと同じプロセスで使うと、メモリの確保が相手の `tsuzuri_alloc` に解決され、異常終了かメモリの漏れになる | P1 | S |
| [GD56](../../_features/_completed/GD56-header-callback-types-panic.md) | コンパイラのパニックと、誤った C プロトタイプ。型の網羅の漏れ | 可変借用・スライス・`@c_layout` レコードの値を受け渡すコールバックの型が 1 つでもあると、`--emit header` がパニックして C ヘッダーを出せない | P1 | S |
| [GD57](../../_features/_completed/GD57-export-replaces-runtime-helper.md) | 黙って間違った値・メモリの破壊・正しいプログラムをビルドできない。シンボル名の衝突 | `export def bid64_mul` のように、公開名がランタイムの内部関数と同じになると、`-O0` では関係のない計算の結果が黙って変わり、既定の設定ではビルドできない | P1 | M |
| [GB03](../../_features/_completed/GB03-bindgen-narrow-stack-arguments-apple-arm64.md) | FFI。C の ABI と一致しない宣言の生成 | macOS の arm64 で `tsuzuri bindgen` が生成した宣言を使って C の関数を呼ぶと、レジスターに載らない `bool` や 8・16 ビットの引数が、警告なしに別の値になって届く | P1 | S |
| [GD26](../../_features/_completed/GD26-com-clone-cast-of-temporary-panics.md) | コンパイラーの panic。型検査が受理した呼び出しの LLVM への変換漏れ | `Com.clone (make 7)` のように、一時値を `Com.clone`・`Com.cast` へ渡すと、`check` は通るのに `run` と `build` でコンパイラーが panic する | P1 | S |
| [GD27](../../_features/_completed/GD27-objc-block-state-lost-in-parallel-emission.md) | コード生成。並列の IR の出力が、worker の表を捨てる | `ObjC.block` を使うプログラムが、出力する関数が 64 個以上になると、ビルドに失敗するか、別の型の署名を持つ Block を作る | P1 | S |
| [GD28](../../_features/_completed/GD28-pin-callbacks-called-from-objc-release.md) | メモリ安全性。ホストの frame を持つ tzroutine が OS スレッドを手放す | tzroutine の中で Objective-C のオブジェクトを手放すと、`-dealloc` から呼ばれたコールバックがスレッドの固定なしに待ち、ホストの autorelease したオブジェクトが先に解放されるか、プロセスが異常終了する | P1 | S |
| [GD29](../../_features/_completed/GD29-windows-extern-collides-with-runtime-declarations.md) | 正しいプログラムをビルドできない。LLVM IR の宣言の重複 | Windows 向けで、`GetStdHandle`・`WriteFile`・`RaiseFailFastException` などを `@link("kernel32")` 付きの `extern` で宣言して使うと、ビルドが `invalid redefinition` で失敗する | P1 | S |

## 仕様

### レーン

同じレーンの子チケットは変更ファイルや周辺ロジックが重なるため、表の順にコミット・統合します。異なるレーンを並列 Worktree で進める際は、共有ホットスポット（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`）を各レーンでは編集せず、章原稿（`docs/language/*.md`・`docs/architecture/*.md`・`std/tensor/*.part`）と `_completed/` への移動のみを行い、統合ブランチの最終コミットで一括合成します（G70）。

| レーン | 子チケット（着手の順） | 主に変えるファイル |
| --- | --- | --- |
| LLVM 下降: `i128` 分岐・`let rec` 捕捉・`@ensures` 脱出・再帰セル葉・補間一時バッファ | [GA75](../../_features/_completed/GA75-match-i128-switch-wrong-arm-at-o0-aarch64.md) → [GC62](../../_features/_completed/GC62-let-rec-direct-call-sees-slice-writes-to-captured-array.md) → [GC63](../../_features/_completed/GC63-ensures-body-needs-its-own-scope-for-early-return.md) → [GC64](../../_features/_completed/GC64-recursive-cell-leaf-lost-across-alternatives.md) → [GB10](../../_features/_completed/GB10-jump-leaks-formatted-hole-buffer.md) | `docs/architecture/03-frontend-and-types.md`、`docs/architecture/04-ownership-and-lowering.md`、`src/closures_rec.rs`、`src/closures.rs`、`src/llvm_control.rs`、`src/llvm_display.rs` |
| ThinLTO 構造体統合・`@cpu` ベクトルマスク境界・WebAssembly `simd128` とヒープ | [GC18](../../_features/_completed/GC18-thinlto-unify-equal-struct-layouts.md) → [GB39](../../_features/_completed/GB39-mask8x32-crosses-cpu-version-boundary.md) → [GD84](../../_features/_completed/GD84-wasm-simd128-lane-logical-right-shift.md) → [GC23](../../_features/_completed/GC23-wasm-heap-grows-every-round.md) | `src/llvm_simd.rs`、`docs/architecture/01-overview-and-principles.md`、`docs/architecture/02-build-cache-and-platform.md`、`docs/architecture/05-llvm-wasm-and-abi.md`、`docs/language/05-control-and-expressions.md`、`docs/language/06-numerics-recursion-abi.md` |
| ホスト境界と公開シンボル: `--trap-mode return`・`--emit shared`・`--emit header`・`tsuzuri_` 接頭辞 | [GB36](../../_features/_completed/GB36-trap-boundary-restores-caller-thread-state.md) → [GC80](../../_features/_completed/GC80-trap-return-stale-tracked-entry-double-free.md) → [GC81](../../_features/_completed/GC81-shared-libraries-share-tsuzuri-alloc.md) → [GD56](../../_features/_completed/GD56-header-callback-types-panic.md) → [GD57](../../_features/_completed/GD57-export-replaces-runtime-helper.md) | `src/llvm_abi.rs`、`src/llvm.rs`、`docs/architecture/01-overview-and-principles.md`、`docs/language/02-io-trap-debug-test.md`、`docs/language/06-numerics-recursion-abi.md`、`src/abi.rs` |
| FFI とプラットフォーム連携: `bindgen` arm64・COM・Objective-C Block/解放固定・Win32 宣言 | [GB03](../../_features/_completed/GB03-bindgen-narrow-stack-arguments-apple-arm64.md) → [GD26](../../_features/_completed/GD26-com-clone-cast-of-temporary-panics.md) → [GD27](../../_features/_completed/GD27-objc-block-state-lost-in-parallel-emission.md) → [GD28](../../_features/_completed/GD28-pin-callbacks-called-from-objc-release.md) → [GD29](../../_features/_completed/GD29-windows-extern-collides-with-runtime-declarations.md) | `src/llvm.rs`、`docs/architecture/03-frontend-and-types.md`、`docs/architecture/05-llvm-wasm-and-abi.md`、`docs/language/01-overview-and-declarations.md`、`src/bindgen_driver.rs`、`src/bindgen_objc.rs` |

## 受け入れ条件

- [x] 子チケット 19 件が完了し、それぞれの受け入れ条件を満たして `_completed/` に移動されている（トレインから外すチケットがある場合は、理由と状態を記録する）。
- [x] 各子チケットの再現プログラムがすべて回帰テストとして `tests/` に追加されている。
- [x] ローカル T2 検証、`node scripts/check-pr-ready.mjs`、および必要な `ci:*` ラベルを含む CI がすべて通過している。
- [x] 公開文書（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`・`tsuzuri-docs`）が修正後の動作と同期している。

## 決定事項

- **D1**（2026-12-24、利用者の指示による再編成）: 全未着手 `todo` 369 件を、巨大 Wave を避けて優先度×機能領域ごとに 15〜28 件のキリの良い Wave（`PW12`〜`PW28` の全 17 Wave）へ再編成する。子チケット間の明示的な前提依存が優先度をまたぐ箇所（`GC61 → GC56`、`GC79 → GC77`、`GA77 → GB89 → GD14`）は先行側の Wave に同梱し、Wave 番号順（`PW12 → … → PW28`）だけで依存が逆転しない DAG にする。
- **D2**（既定案）: 子チケットの `依存` 欄には前の Wave の親 ID を入れず、真に前提となる個別チケットのみを書く。これにより `node scripts/repo-kb.mjs train` が個別チケットの完了状態から即座に並列レーンを計算できる。
- **D3**（既定案）: 各子チケットの修正と同じコミットに再現プログラムの回帰テストを含め、1 チケット = 1 自己完結コミットのバッチトレイン（G70）で着地させる。
