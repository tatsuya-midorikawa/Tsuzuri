# PW10: Wave 10: Wave 8 の実装とレビューで見つけた既存の問題を直す（`GA44`〜`GA55` の一括実装。借用検査、型推論、診断、CI の網羅と安定性、実行時のメモリ、Windows の出力）

| 項目 | 内容 |
| --- | --- |
| ID | PW10 |
| 分類 | Wave（実装単位の親チケット。不具合の修正。子チケットはすべて `_features/` にある。性能の向上は主張しない） |
| 優先度 | P2（受理するべきプログラムを拒否する形、直接の呼び出しとパイプラインの形で結果が違う形、CI で走らないテストスイート。どれも回避の書き方がある） |
| 規模 | L（子チケット 12 件：`GA44` S〜M・`GA45` S・`GA46` S・`GA47` M・`GA48` M・`GA49` S・`GA50` S・`GA51` S・`GA52` S〜M・`GA53` S〜M・`GA54` S・`GA55` S） |
| 依存 | [PW08](PW08-wave8-defects-found-by-the-functional-style-audit.md), [GA44](../../_features/_completed/GA44-pipeline-over-a-temporary-list-fails-with-e1013-in-some-modules.md), [GA45](../../_features/_completed/GA45-allocator-suite-runs-in-no-workflow.md), [GA46](../../_features/_completed/GA46-nested-partial-application-as-read-callback-fails-with-e1003.md), [GA47](../../_features/_completed/GA47-open-element-type-callback-copies-heap-owning-copy-elements.md), [GA48](../../_features/_completed/GA48-reference-parameter-iterator-next-twice-fails-with-e1014.md), [GA49](../../_features/_completed/GA49-piped-method-call-keeps-all-argument-borrows.md), [GA50](../../_features/_completed/GA50-piped-explicit-borrow-of-iterator-fails-with-e1005.md), [GA51](../../_features/_completed/GA51-ref-mut-temporary-in-function-value-reports-at-the-call.md), [GA52](../../_features/_completed/GA52-generic-receiver-method-call-keeps-all-argument-borrows.md), [GA53](../../_features/_completed/GA53-trap-return-mach-o-realloc-retains-freed-large-blocks.md), [GA54](../../_features/_completed/GA54-windows-run-prints-linker-import-library-line.md), [GA55](../../_features/_completed/GA55-test-runner-spawn-fails-with-text-file-busy.md) |
| 後続 | – |
| 関連 | [PW08](PW08-wave8-defects-found-by-the-functional-style-audit.md)（Wave 8。子チケットを見つけた実装とレビュー）, [PW09](PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md)（Wave 9。同じ時期の、Wave 5 の後続のチケット）, [G70](../../_features/_completed/G70-batch-train-workflow-and-ci-sharding.md)（バッチトレイン） |
| 子チケット | GA44・GA45・GA46・GA47・GA48・GA49・GA50・GA51・GA52・GA53・GA54・GA55 |
| 状態 | done |
| 起票 | 2026-12-18（Wave 8 の各レーンの実装と独立レビューで見つけた問題を、Wave 8 を統合したコンパイラで再現してから起票した。Wave の外に置かず Wave の親にまとめるのは、2026-12-17 の利用者の指示による。独立レビューは未実施） |
| 承認 | 不要（受理するべきプログラムを受理する修正、診断の改善、CI の対象の追加）。借用検査が受理する範囲を広げる GA48・GA49・GA52 は、PR の前に健全性の独立したレビューを受ける |
| 改善する劣位 | Wave 8 で直した形の近くに、同じ仕組みの別の形（入れ子の部分適用、仮引数の `ref mut` の反復子、パイプラインの形のメソッドの呼び出し）と、原因の分からない拒否、診断の不足、CI で走らないスイートが残っている |
| 手本にする既存実装 | 不具合のチケットを束ねた Wave（[PW08](PW08-wave8-defects-found-by-the-functional-style-audit.md)。1 本のバッチトレインに並列のレーンを置き、借用検査の変更には健全性のレビューを付けた） |
| 主な影響ファイル | `_features/README.md`, `docs/language.md`, `docs/architecture.md`, `_perfs/README.md`（締めくくりのコミットで更新・再合成する共有ホットスポット。ソースの変更は各子チケットの欄にある） |
| 計測対象 | なし（性能の向上は主張しない。GA47 は確保の回数を、GA45 は CI のログを確かめる） |

## 実装者向け早見

- このチケットは **Wave 10 の親チケット**です。子チケットは 12 件で、すべて `_features/` にあります。
- 子チケットは、完了済みの [PW08](PW08-wave8-defects-found-by-the-functional-style-audit.md) に依存させました。Wave 9（[PW09](PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md)）の完了を待たずに着手できます（D2）。
- レーンは、型推論（GA46 → GA47 → GA50 → GA51）、借用検査（GA48 → GA49 → GA52）、CI（GA45 → GA55）、原因の調査（GA44・GA54）、実行時（GA53）の 5 本です（D3）。GA44 は、手順 1 で原因の箇所が分かった後に、型推論か借用検査のレーンへ移します。
- GA48・GA49・GA52 は借用検査が受理する範囲を広げるので、PR の前に健全性の独立したレビューを受けます。
- **最初に読む**: 子チケット 12 件の「現状」と「進め方」。PW08 の「完了の記録（2026-12-18）」。

## 目的

1. 受理するべきプログラムを受理する（GA44・GA46・GA48・GA49・GA50・GA52）。直接の呼び出しとパイプラインの形、`let` で束縛した形と直接書いた形で、結果をそろえる。
2. GA29 が残した、要素の型が後で決まる場合の隠れたコピーをなくす（GA47）。
3. 診断を、原因の位置を指すものにする（GA51）。
4. `tests/allocator.mjs` を CI で走らせる（GA45）。
5. `--trap-mode return` の macOS で、大きい領域の伸長のメモリが残らないようにする（GA53）。
6. Windows の `tsuzuri run` の標準エラーに、成功したリンクの行が出ないようにする（GA54）。
7. 並列に動くテストで、テストランナーの起動が ETXTBSY で失敗しないようにする（GA55）。

## 着手条件と停止条件

### 着手条件

- [PW08](PW08-wave8-defects-found-by-the-functional-style-audit.md) が `done` であること（このチケットを起票したトレインで完了）。
- Wave 9 のトレインと同じファイルを変えるときは、同じトレインに入れず、先のトレインがマージされた後の `main` から始めること。

### 停止条件

- **S1**: いずれかの子チケットで、今受理されているプログラムの型か結果が変わる、借用検査が健全でないプログラムを受理する、決定性か 5 ホストか Native と WebAssembly の互換性が破れる、のいずれかが起き、直せない場合。そのチケットをトレインから外して `blocked` にする。
- **S2**: トレインの CI で、1 つの子チケットだけがプラットフォーム固有の失敗を起こす場合。`git rebase --onto` でそのコミットを外し、ほかを先に着地させる（G70）。

## 現状と計測

| ID | 種別 | 内容 | 優先 | 規模 | 見つけた場所 |
| --- | --- | --- | --- | --- | --- |
| [GA44](../../_features/_completed/GA44-pipeline-over-a-temporary-list-fails-with-e1013-in-some-modules.md) | 借用検査 | 関数を呼ぶ `Drop` を持つレコードなどの宣言があるモジュールで、関数値を一時のリストのパイプラインに渡すと `E1013` | P2 | S〜M | GA29 の実装 |
| [GA45](../../_features/_completed/GA45-allocator-suite-runs-in-no-workflow.md) | CI | `tests/allocator.mjs` をどのワークフローも実行しない | P2 | S | GA28 の実装 |
| [GA46](../../_features/_completed/GA46-nested-partial-application-as-read-callback-fails-with-e1003.md) | 型検査 | 入れ子の部分適用 `Array.map (twice (add 3)) xs` が `E1003` | P2 | S | GA31 の実装 |
| [GA47](../../_features/_completed/GA47-open-element-type-callback-copies-heap-owning-copy-elements.md) | 型検査 | 要素の型が後で決まる位置で、ヒープを持つ `Copy` 型の要素をコピーしながら受理する | P3 | M | GA29 のレビューと修正 |
| [GA48](../../_features/_completed/GA48-reference-parameter-iterator-next-twice-fails-with-e1014.md) | 借用検査 | 仮引数の `ref mut` の反復子に `next` を 2 回呼ぶと `E1014` | P2 | M | GA27 の健全性のレビュー、GA35 の実装 |
| [GA49](../../_features/_completed/GA49-piped-method-call-keeps-all-argument-borrows.md) | 借用検査 | パイプラインの形のメソッドの呼び出しが、すべての引数の借用を持つ | P3 | S | GA35 の実装 |
| [GA50](../../_features/_completed/GA50-piped-explicit-borrow-of-iterator-fails-with-e1005.md) | 型推論 | `ref mut it \|> Iter.next` が `E1005` | P3 | S | GA35 の実装 |
| [GA51](../../_features/_completed/GA51-ref-mut-temporary-in-function-value-reports-at-the-call.md) | 診断 | `ref mut` の仮引数へ渡す一時値のエラーが、ラムダ式の本体ではなく呼び出しの位置の `E1003` になる | P3 | S | GA32 の実装 |
| [GA52](../../_features/_completed/GA52-generic-receiver-method-call-keeps-all-argument-borrows.md) | 借用検査 | 受け手の型が型変数を含むメソッドの呼び出し（総称関数の本文の `Iterator.next (ref mut it)`）が、すべての引数の借用を持つ | P3 | S〜M | GA35 の健全性のレビュー |
| [GA53](../../_features/_completed/GA53-trap-return-mach-o-realloc-retains-freed-large-blocks.md) | 実行時 | `--trap-mode return` の Mach-O で、大きい領域の再確保のメモリが残る（GA28 の経路を追跡ヒープでは外した） | P3 | S〜M | PR #342 の Copilot のレビュー |
| [GA54](../../_features/_completed/GA54-windows-run-prints-linker-import-library-line.md) | CLI の出力 | Windows（MSVC）の `tsuzuri run` が、リンカーの「Creating library …」の行を標準エラーに出す | P3 | S | PR #342 の CI（GA32 のテスト） |
| [GA55](../../_features/_completed/GA55-test-runner-spawn-fails-with-text-file-busy.md) | テストの実行 | テストランナーの起動が、並列に動くほかのテストの子プロセスと競合して ETXTBSY で失敗し、`E2002` になる | P3 | S | PR #342 のマージの後の `main` の CI |

GA44〜GA52 は、2026-12-18 に Wave 8 を統合したコンパイラで再現を確かめました。GA47 と GA51 を除く 7 件は、Wave 8 の前のコンパイラでも同じ結果で、Wave 8 が持ち込んだものではありません。GA47 は、Wave 8 の前は `E1005` で拒否していた形を GA29 がコピーしながら受理するようになったもので、GA29 の記録と言語仕様に制限として書いてあります。GA51 は Wave 8 の前のコンパイラでは確かめていません（GA32 が直した隣の形）。GA53 は、Wave 8 の前のコンパイラと同じ状態（追跡ヒープは libc の `realloc` を使う）に戻した経路で、GA28 の「現状」と同じ理由でメモリが残ります。GA54 と GA55 は CI のログで見つけたもので、手元では再現していません（GA54 は Windows のホストで、GA55 はまれな競合で起きます）。どちらも Wave 8 の変更とは関係しません。

## 仕様

### レーン

| レーン | 子チケット（コミット順） | 主に変えるファイル |
| --- | --- | --- |
| A: 型推論 | GA46 → GA47 → GA50 → GA51 | `src/check/checker_expr.rs`, `src/polymorph.rs`（GA47）, `tests/parameter_conventions.rs`, `tests/frontend.rs` |
| B: 借用検査 | GA48 → GA49 → GA52 | `src/ownership/checker_body.rs`, `src/ownership/call_facts.rs`, `src/polymorph/classes.rs`（GA52）, `tests/borrowed_records.rs` |
| C: CI | GA45 → GA55 | `.github/workflows/targets.yml`, `.github/workflows/windows.yml`, `tests/platforms.mjs`, `src/test_runner.rs`（GA55） |
| D: 調査 | GA44 → GA54 | 手順 1 で決める |
| E: 実行時 | GA53 | `src/runtime/trap.c`, `tests/domain_runtime.c`, `tests/trap_return.mjs` |

## 受け入れ条件

- [x] 子チケット 12 件が完了し、それぞれの受け入れ条件を満たして `_features/_completed/` にある（外す場合は、理由と状態を書く）。
- [x] GA48・GA49・GA52 の健全性のレビューの結果が、各チケットに記録してある。
- [x] T2 の検証、`node scripts/check-pr-ready.mjs`、`ci.yml` と、GA45 の `ci:targets` がすべて通る。（CI は PR のレビュー収束後に `ci:targets`・`ci:windows` 付きで 1 回実行）
- [x] 公開の文書（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`・`Tsuzuri-Reference`）が同じ内容になっている。（`Tsuzuri-Reference` は本トレインのマージ後に同期 PR で反映）

## 決定事項

- **D1**（2026-12-17 の利用者の指示）: Wave 8 の実装とレビューで見つけた問題を、Wave の外に置かず、Wave 10 の親チケットにまとめる。
- **D2**（委任で決定）: 子チケットは、完了済みの PW08 に依存させる。Wave の順序の規則どおり Wave 9（PW09）に依存させると、パッケージの配布の Wave の完了まで、Wave 8 と同じコードの不具合の修正を待つことになる。前の Wave の完了済みの親に置き換える形は、PW06 の D2・PW08 の D2 にならう。Wave 9 とファイルが重なるときは、同じトレインに入れない。
- **D3**（委任で決定）: レーンは、Wave 8 と同じく、型推論と借用検査を分ける。原因の分からない GA44 は、調査の結果でレーンを決める。

## 完了の記録（2026-12-21）

### トレイン構成

3 本のウォーム Worktree（Lane B: `GA44 → GA48 → GA49 → GA52`、Lane A: `GA46 → GA47 → GA50 → GA51`、Lane C: `GA45 → GA55 → GA54 → GA53`）で並列実装し、`origin/main`（`4086529e`）上の `train/pw10-all` に 1 チケット = 1 コミットでコンフリクト 0 件で統合した。共有ホットスポット（`docs/language.md`・`_features/README.md`・`_perfs/README.md`・`repo-kb`）は本クロージングコミットで一括合成した。

### 独立した健全性レビュー

| チケット | 結果 | 検証概要 |
| --- | --- | --- |
| GA44 | 健全性の不具合なし | `builtin_stores` のパラメータ型対応（ロック系 `arity == 1`・多引数コールバック）、`temporary_type`、`Drop` + `Mutex` ストア経路を監査し、単相化ジェネリック・ネスト・`foldr` 等のプローブを実行 |
| GA48 | 健全性の不具合なし | `pop_contents_value` の根ローンたどりを監査し、lending イテレータ、生存中の局所/多段再借用エイリアシング、`Vec.pop_mut`、上書き、脱出の 30 プローブを実行（すべて期待どおり拒否/受理） |
| GA49 | 健全性の不具合なし | `piped_callee`・`pipe_stores`・`BinaryOp::Pipe`（`region_sources`・`result_target`）・`call_facts.rs` の全 `known_callee` 箇所を監査し、32 プローブを実行（すべて期待どおり拒否/受理） |
| GA52 | 健全性の不具合なし | `unique_generic_method` の潜在重複検査・剛体包摂検査・組み込みクラス除外を監査し、lending イテレータ、アダプタ越し、制約付き、互いに素、対角一致/不一致等の 19 プローブを実行 |

### macOS メモリ実測値（GA45・GA53）

- **GA45（`tests/allocator.mjs`）**:
  - `small`: 5 cycles = `16,843,160 B`、25 cycles = `16,859,544 B`
  - `system`: 5 cycles = `16,646,528 B`、25 cycles = `16,712,064 B`
- **GA53（`tests/trap_return.mjs`、`--trap-mode return -O3`）**:
  - `trap_return darwin footprint`: 5 cycles = `16,646,528 B`、25 cycles = `16,712,064 B`

### 実装時の判断・残課題

- **GA44**: `apply_higher_once` での `E::Block` unwrap は GA44 の再現解消に不要であり、`tests/rc.rs` の Edition 2027 テスト 2 件（`t04_param_alias`・`d06_apply_helper`）の診断を `assignment_extends_borrow` から `store_local_borrow_through_reference` へ変化させたため見送った。必要に応じ別チケットで調査する。
- **GA45**: `tests/allocator.mjs` は POSIX の `nm`・`-lm`・`.o` を前提とし内部改修は対象外のため、`targets.yml`（POSIX 3 ホスト）に追加して `tests/platforms.mjs` で強制し、`windows.yml` には追加しない。
