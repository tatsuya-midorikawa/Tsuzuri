# PW11: Wave 11: Wave 6 の実装とレビューで見つけた既存の不具合を直す（`GA56`〜`GA59` の一括実装。自動 ThinLTO の一時ディレクトリの残留、コンパイル時評価の `while` の条件の中のジャンプ、`when` ガードの中のラムダ式の複製の一覧の漏れ、32 バイトを超える `Copy` の値を渡す相互再帰の保証された末尾呼び出し）

| 項目 | 内容 |
| --- | --- |
| ID | PW11 |
| 分類 | Wave（実装単位の親チケット。不具合の修正。子チケットはすべて `_features/` にある。性能の向上は主張しない） |
| 優先度 | P2（GA57 は、診断なしに実行時と違う値を定数にする。GA56 は、ビルドのたびに開発機のディスクを使い続ける。GA58 は、dev ビルドのコンパイラを panic させ、複製の診断に漏れを作る見込みがある。GA59 は、言語リファレンスが約束する定数スタックを、32 バイトを超える `Copy` の値の相互再帰で満たさない） |
| 規模 | M（子チケット 4 件：`GA56` S・`GA57` S・`GA58` S・`GA59` M） |
| 依存 | [PW06](_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md), [GA56](../_features/GA56-macos-thinlto-link-leaves-temporary-directory.md), [GA57](../_features/GA57-const-evaluation-jump-in-while-condition-targets-the-while.md), [GA58](../_features/GA58-when-guard-lambda-capture-copy-missing-from-copy-inventory.md), [GA59](../_features/GA59-mutual-tail-call-loses-guarantee-for-copy-aggregate-over-32-bytes.md) |
| 後続 | – |
| 関連 | [PW06](_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md)（Wave 6。子チケットを見つけた実装とレビュー）, [PW10](_completed/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md)（Wave 10。同じ時期の、Wave 8 の後続のチケット）, [G70](../_features/_completed/G70-batch-train-workflow-and-ci-sharding.md)（バッチトレイン） |
| 子チケット | GA56・GA57・GA58・GA59 |
| 状態 | todo |
| 起票 | 2026-12-19（Wave 6 の計測と独立レビューで見つけた、`main` に前からある不具合 4 件を、Wave 6 を統合したコンパイラで再現してから起票した。Wave の外に置かず Wave の親にまとめるのは、Wave 6 の引き継ぎ資料（2026-12-19）の指示による。独立レビューは未実施） |
| 承認 | 不要（コンパイル時評価の結果を実行時の意味にそろえる修正、`clang` の一時ファイルの置き場所の変更、複製の一覧の漏れの修正、保証された末尾呼び出しを言語リファレンスの約束に合わせる修正。GA59 を、直さずに文書へ例外を書く形にするときだけ承認が要る） |
| 改善する劣位 | `const` の初期化式や `const def` が、`while` の条件の中の `break`・`continue` を含むと、実行時と違う値を診断なしに確定する（GA57）。macOS の ThinLTO のリンクが、1 回につき 250 KB 前後のディレクトリを `$TMPDIR` に残し続ける（GA56）。`match` の `when` ガードの中のラムダ式が、束縛した変数を捕捉して呼び出すと、暗黙の複製が `copies::sites` に載らない（GA58）。32 バイトを超える `Copy` の値を引数に持つ相互再帰が、引数が新しい値のとき保証された末尾呼び出しにならず、深さ 1,000,000 でスタックを使い切る（GA59） |
| 手本にする既存実装 | [PW10](_completed/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md)（不具合のチケットを束ねた Wave） |
| 主な影響ファイル | `_features/README.md`, `docs/language.md`, `docs/architecture.md`, `_perfs/README.md`（締めくくりのコミットで更新・再合成する共有ホットスポット。ソースの変更は各子チケットの欄にある） |
| 計測対象 | なし（性能の向上は主張しない。GA56 は `$TMPDIR` の `thinlto-*` の個数を確かめる） |

## 実装者向け早見

- このチケットは **Wave 11 の親チケット**です。子チケットは 4 件で、すべて `_features/` にあります。
- 子チケットは、完了済みの [PW06](_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) に依存させました。Wave 7（[PW07](_completed/PW07-wave7-general-mechanisms-for-functional-style-parity.md)）の完了を待たずに着手できます（D2）。
- 4 件は変えるファイルが重ならないので、並列の 4 本のレーンにできます（D3）。
- **最初に読む**: 子チケット 4 件の「現状」と「進め方」。PW06 の「完了の記録（2026-12-19）」。

## 目的

1. コンパイル時評価の `break`・`continue` を、実行時のコード生成と同じループに働かせる（GA57）。
2. macOS の ThinLTO のリンクが、一時ディレクトリを `$TMPDIR` に残さないようにする（GA56）。
3. `when` ガードの中のラムダ式が捕捉した変数の複製を、`copies::sites` に載せる（GA58）。
4. 32 バイトを超える `Copy` の値を引数に持つ相互再帰を、言語リファレンスの約束どおり、定数スタックで実行する（GA59）。

## 着手条件と停止条件

### 着手条件

- [PW06](_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) が `done` であること（このチケットを起票したトレインで完了）。
- Wave 7 のトレインと同じファイルを変えるときは、同じトレインに入れず、先のトレインがマージされた後の `main` から始めること。

### 停止条件

- **S1**: いずれかの子チケットで、今受理されているプログラムの結果が変わる（GA57 の意図した修正を除く）、決定性か 5 ホストか Native と WebAssembly の互換性が破れる、のいずれかが起き、直せない場合。そのチケットをトレインから外して `blocked` にする。
- **S2**: トレインの CI で、1 つの子チケットだけがプラットフォーム固有の失敗を起こす場合。`git rebase --onto` でそのコミットを外し、ほかを先に着地させる（G70）。

## 現状と計測

| ID | 種別 | 内容 | 優先 | 規模 | 見つけた場所 |
| --- | --- | --- | --- | --- | --- |
| [GA56](../_features/GA56-macos-thinlto-link-leaves-temporary-directory.md) | ビルドの後始末 | macOS の自動 ThinLTO のリンクごとに、`$TMPDIR` に `thinlto-XXXXXX` が 1 個（250 KB 前後）残る | P3 | S | Wave 6 の計測（`$TMPDIR` の 28,976 個・約 6.8 GB） |
| [GA57](../_features/GA57-const-evaluation-jump-in-while-condition-targets-the-while.md) | コンパイル時評価 | `while` の条件の中の `break`・`continue` が、外側のループではなくその `while` に働き、`const` の値が実行時と食い違う | P2 | S | PR62 の独立レビュー |
| [GA58](../_features/GA58-when-guard-lambda-capture-copy-missing-from-copy-inventory.md) | 複製の一覧 | `match` の `when` ガードの中のラムダ式が、束縛した変数を捕捉して呼び出すと、暗黙の複製が `copies::sites` に載らず、dev ビルドのコンパイラが panic する | P3 | S | PR65 の再確認の独立レビュー |
| [GA59](../_features/GA59-mutual-tail-call-loses-guarantee-for-copy-aggregate-over-32-bytes.md) | 保証された末尾呼び出し | 32 バイトを超える `Copy` の値を引数に持つ相互再帰が、引数が新しい値のとき保証された末尾呼び出しにならず、深さ 1,000,000 でスタックを使い切る | P3 | M | PR64 の実装と独立レビューの 2 回目 |

4 件とも、`main` でも同じ結果で、Wave 6 が持ち込んだものではありません（GA58 は `main` の古い dev ビルド `c57944a8b` で確かめた。GA59 は `main` の `f74e03dd` で確かめた）。どれも 2026-12-19 に、Wave 6 を統合したコンパイラで再現を確かめました。

## 仕様

### レーン

| レーン | 子チケット | 主に変えるファイル |
| --- | --- | --- |
| A: コンパイル時評価 | GA57 | `src/const_machine.rs`, `tests/const_eval.rs` |
| B: ビルドの後始末 | GA56 | `src/driver.rs` |
| C: 複製の一覧 | GA58 | `src/copies.rs`, `src/llvm.rs`（`check_copy_inventory`） |
| D: 保証された末尾呼び出し | GA59 | `src/llvm/emitter_expr.rs`, `src/llvm_facts.rs`, `tests/tail_recursion.rs` |

## 受け入れ条件

- [ ] 子チケット 4 件が完了し、それぞれの受け入れ条件を満たして `_features/_completed/` にある（外す場合は、理由と状態を書く）。
- [ ] T2 の検証、`node scripts/check-pr-ready.mjs`、`ci.yml` がすべて通る。GA56 は macOS で確かめる。
- [ ] 公開の文書（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`）が同じ内容になっている。`Tsuzuri-Reference` は、利用者から見える変更があるときだけ更新する。

## 決定事項

- **D1**（Wave 6 の引き継ぎ資料の指示）: Wave 6 の実装とレビューで見つけた、`main` に前からある不具合を、Wave の外に置かず、Wave 11 の親チケットにまとめる。
- **D2**（委任で決定）: 子チケットは、完了済みの PW06 に依存させる。Wave の順序の規則どおり Wave 7（PW07）に依存させると、Wave 7 の完了まで、Wave 6 と無関係なコードの不具合の修正を待つことになる。前の Wave の完了済みの親に置き換える形は、PW10 の D2 にならう。
- **D3**（委任で決定）: 4 件を並列の 4 本のレーンにする。変えるファイル（`src/const_machine.rs`、`src/driver.rs`、`src/copies.rs`、`src/llvm/emitter_expr.rs`）が重ならない。
