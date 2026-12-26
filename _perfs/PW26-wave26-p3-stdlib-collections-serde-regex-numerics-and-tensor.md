# PW26: Wave 26: 標準ライブラリ（コレクション・直列化・正規表現・乱数・数値・`Tensor`・`Linalg`・`Fft`・`Gen`）の軽微な不具合を直す（P3 の 15 件の一括実装）

| 項目 | 内容 |
| --- | --- |
| ID | PW26 |
| 分類 | Wave（実装単位の親チケット。優先度 P3 × 機能領域「標準ライブラリ（コレクション・直列化・正規表現・乱数・数値・`Tensor`・`Linalg`・`Fft`・`Gpu`・`Gen`）の軽微な不具合修正」） |
| 優先度 | P3（標準ライブラリの容量規則・行反復・JSON/CBOR エラー優先度・`Regex.captures` 計算量・乱数・固定小数点/有理数解析・`Tensor`/`Linalg`/`Fft`/`Gpu`・`Gen` の細部を直す） |
| 規模 | XL（子チケット 15 件：S 12 件・M 3 件） |
| 依存 | [PR79](PR79-vec-bulk-growth-takes-needed-capacity.md), [GC49](../_features/GC49-iter-lines-keep-final-carriage-return.md), [GC08](../_features/GC08-decoders-report-later-error-before-duplicate-key.md), [GC09](../_features/GC09-streaming-json-decode-misreads-user-error-offset.md), [GC10](../_features/GC10-json-put-raw-ignores-depth-limit.md), [PR89](PR89-regex-captures-cost-behind-match.md), [GB30](../_features/GB30-property-counterexample-lost-while-shrinking.md), [GC71](../_features/GC71-random-uniform-high-and-extreme-parameters.md), [GD77](../_features/GD77-fixed-rational-parse-exponent-remainder.md), [GB67](../_features/GB67-tensor-set-functions-merge-elements-with-nan.md), [GB68](../_features/GB68-tensor-correlate-same-shorter-left-window.md), [GB69](../_features/GB69-tensor-stack-cov-arange-edge-arguments.md), [PR93](PR93-einsum-path-cheapest-tree.md), [GD55](../_features/GD55-fft-huge-plan-length-and-real-transform-overflow.md), [GE10](../_features/GE10-fft-parallel-2d-empty-axis-error.md) |
| 後続 | – |
| 関連 | [PW25](PW25-wave25-p3-backend-runtime-os-net-and-platform-ffi.md)（前の Wave）、[PW27](PW27-wave27-p3-cli-cache-fmt-fix-lsp-mcp-kg-and-repl.md)（次の Wave）、[PW06](_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md)・[PW07](_completed/PW07-wave7-general-mechanisms-for-functional-style-parity.md)、[PW12-appendix-coverage.md](_completed/PW12-appendix-coverage.md)（形式モデル検証の調査範囲） |
| 子チケット | PR79・GC49・GC08・GC09・GC10・PR89・GB30・GC71・GD77・GB67・GB68・GB69・PR93・GD55・GE10 |
| 状態 | todo |
| 起票 | 2026-12-24（Lean 4 と F* の形式モデル検証 3 回（`GA62`〜`GA88`・`GD80`〜`GE11`・`PR74`〜`PR75`）と 71 領域網羅調査（`GA89`〜`GD79`・`PB53`〜`PB54`・`PR76`〜`PR97`）の全未着手 `todo` 369 件を、優先度×機能領域ごとに 15〜28 件のキリの良い実装単位 `PW12`〜`PW28` へ再編成。調査範囲は [PW12-appendix-coverage.md](_completed/PW12-appendix-coverage.md) を参照） |
| 承認 | 不要（承認が要った子チケットは、2026-12-24 にすべて承認済み。D-75: PR79・PR89・GB30・GC71・GD77・GB67・PR93） |
| 改善する劣位 | コレクション一括伸長時の過剰確保、正規表現キャプチャの走査範囲、`einsum` 縮約順序、乱数や `Tensor`/`Fft` の極端な境界値、縮小中のプロパティテスト反例消失などの細部を改善する |
| 手本にする既存実装 | [PW08](_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md)・[PW10](_completed/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md)・[PW11](_completed/PW11-wave11-follow-ups-from-the-wave6-implementation-and-reviews.md)（ファイル非重複レーンによるバッチトレイン実装と独立健全性レビュー） |
| 主な影響ファイル | `docs/language/05-control-and-expressions.md`（5 件）、`std/Json.tz`（3 件）、`std/Tensor.tz`（3 件）、`std/tensor/`（3 件）、`tests/json.rs`（3 件）、`tests/tensor_stats.rs`（3 件）、`docs/language/02-io-trap-debug-test.md`（2 件）、`std/Fft.tz`（2 件）、`std/tensor/06-cumulative-and-statistics.part`（2 件）、`tests/fft.rs`（2 件）、`docs/language/03-types-and-memory.md`（1 件）、`src/constants.rs`（1 件）。共有合成ホットスポット（`_features/README.md`・`_perfs/README.md`・`docs/language.md`・`docs/architecture.md`）はトレイン統合コミットで一括更新する（G70） |
| 計測対象 | 性能の子チケット（`PR79`・`PR89`・`PR93`）は、それぞれの「現状」の計測を前後で比べる。不具合の修正は D-75〜D-77 に従い、今正しく動くプログラムの速度・メモリ・コードサイズを悪化させないことを確かめる |

## 実装者向け早見

- このチケットは **Wave 26（PW26）の親チケット**です。優先度 **P3** のうち「**標準ライブラリ（コレクション・直列化・正規表現・乱数・数値・`Tensor`・`Linalg`・`Fft`・`Gpu`・`Gen`）の軽微な不具合修正**」に属する子チケット **15 件**を束ねています。
- 全未着手 `todo` 369 件は、優先度順（P0: `PW12`〜`PW13`、P1: `PW14`〜`PW17`、P2: `PW18`〜`PW23`、P3: `PW24`〜`PW28`）かつ機能領域ごとに 17 個の Wave に分割しています（D1）。
- 「依存」のない子チケットは互いに独立して着手でき、同じファイル群を触るものだけ下の「レーン」の順に直列マージします。並列作業の前に `node scripts/repo-kb.mjs train --limit 15 --lanes <K>` でファイル非重複を確認してください（D2）。
- すべての修正は [GUIDE.md D-75〜D-77](../_features/GUIDE.md#d-75-性能を優先した決定の承認gc34-など-72-件) の性能最優先方針に従います。今正しく動くプログラムの実行命令数・メモリ使用量・確保回数・コードサイズを増やさない形を保ってください。

## 目的

1. `Vec`/`HashMap` 一括伸長容量（D-75）、`Iter.lines_*` 末尾 CR、JSON/CBOR 重複キー優先度・手書き `decode` エラー位置・`Json.put_raw` 深さ上限、`Regex.captures` 共有記録化（D-75）、`Gen` 縮小前の反例出力、`Random` 極端パラメータを正す。
2. 固定小数点・有理数のアンダースコア解析・指数表記・`-1` 剰余（D-75）を仕様に合わせる。
3. `Tensor` 集合関数の NaN 区別（D-75）・`correlate Same` 開始位置・`stack`/`cov`/`arange` 端値、`Linalg.einsum` 最安縮約木（D-75）、`Fft.plan` 大長さ・偶数長実数変換・2 次元並列空軸を仕上げる。

## 着手条件と停止条件

### 着手条件

- `main` の最新の `ci.yml` が成功していること。
- 着手する子チケットの再現プログラムが、その時点のコンパイラでも再現すること。先行する修正ですでに解消していた場合は、解消したコミットと回帰テストを子チケットに記録して閉じること。
- 別 Wave にある前提チケット（PR89 は [PW17](_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) の [GD17](../_features/_completed/GD17-regex-nullable-loop-priority.md)）を先に `main` へ着地させてから、該当する子チケットに着手すること。
- 先行する優先度の Wave（`PW12`〜`PW25`）と同じファイルを変更するチケットは、先行 Wave 側の該当チケットが `main` にマージされた後に着手すること。

### 停止条件

- **S1**: 子チケットの修正で、今受理されて正しく動いているプログラムが拒否されるか結果が変わる場合（承認済みの仕様変更を除く）、または D-75〜D-77 に反する性能退行が見つかった場合。そのチケットをトレインから外し、測定値を添えて `blocked` にする。
- **S2**: バッチトレインの CI で 1 つの子チケットだけが失敗する場合。`git rebase --onto` でそのコミットを切り離し、健全なコミット群を先に着地させる（G70）。

## 現状と計測

再現手順・形式モデルの反例（`<ID>-appendix-model.md`）・根本原因の位置は各子チケットの「現状」にあります。

| ID | 種別 | 内容 | 優先 | 規模 |
| --- | --- | --- | --- | --- |
| [PR79](PR79-vec-bulk-growth-takes-needed-capacity.md) | メモリの使用量。標準ライブラリが、仕様と違う容量の規則を使う | `Vec.push_n`・`Vec.resize`・`Vec.extend_within`・`HashMap.reserve_mut` が、必要な個数の 2 倍近い容量を確保し、WebAssembly では収まるはずの大きさでトラップする | P3 | S |
| [GC49](../_features/GC49-iter-lines-keep-final-carriage-return.md) | 標準ライブラリの誤った値 | `Iter.lines_bytes`・`lines_utf8`・`lines_ranges` が、改行のない最後の行の末尾にある `\r` を捨てる | P3 | S |
| [GC08](../_features/GC08-decoders-report-later-error-before-duplicate-key.md) | 標準ライブラリ。エラーの種類と位置の誤り | 重複キーの後ろに別の誤りがある入力で、`Json.decode_utf8` と `Cbor.decode` が重複キーではなく後ろの誤りを返す | P3 | S |
| [GC09](../_features/GC09-streaming-json-decode-misreads-user-error-offset.md) | 標準ライブラリ。エラーの種類と位置の誤り | 手書きの `decode` が位置のあるエラーを返すと、`Json.decode_utf8` が外側のテキストの誤りとして扱い、本当の誤りを報告しない | P3 | S |
| [GC10](../_features/GC10-json-put-raw-ignores-depth-limit.md) | 標準ライブラリ。上限の検査がない | `Json.put_raw` が入れ子の上限 128 段を検査せず、`Json.parse` が読めない JSON を書いて `Ok` を返す | P3 | S |
| [PR89](PR89-regex-captures-cost-behind-match.md) | 実行時間。仕様に書いた処理の範囲と計算量に実装が合わない | `Regex.captures` と、`${1}` などを含む `replace_all` が、一致より後ろの文字列まで Pike VM で読み、1 文字あたりの時間がグループの数とともに増える | P3 | M |
| [GB30](../_features/GB30-property-counterexample-lost-while-shrinking.md) | 標準ライブラリ `Gen`。診断の出力の順序 | `Gen.for_all` が反例を見つけても、縮小の途中で性質がトラップするか時間切れになると、反例・シード・ケース番号が何も出力されない | P3 | S |
| [GC71](../_features/GC71-random-uniform-high-and-extreme-parameters.md) | A: 仕様の文の誤り。B: 値の誤り。計算の途中のアンダーフローとオーバーフロー | `Random.pcg64_uniform` が狭い区間で上端 `high` を返し、`Random.pcg64_f_dist` と `Random.pcg64_beta` が極端に小さいか大きい正の引数で NaN か 0 を返す | P3 | M |
| [GD77](../_features/GD77-fixed-rational-parse-exponent-remainder.md) | 仕様との食い違い。原因の違う 3 件 | 固定小数点と有理数の `Parse.parse` が `1_234.5` を読まず、有理数の指数表記が `5.0e-02` になり、固定小数点の最小値の `%` がトラップし、どれも仕様の記述と違う | P3 | S |
| [GB67](../_features/GB67-tensor-set-functions-merge-elements-with-nan.md) | 誤った結果。等値の判定 | `Tensor.unique` などの集合の関数が、NaN を含むタプルやレコードをすべて同じ要素とみなして消す | P3 | S |
| [GB68](../_features/GB68-tensor-correlate-same-shorter-left-window.md) | 誤った結果。切り出す位置の誤り | `Tensor.correlate` の `Same` で、第 1 引数が短くて長さが偶数のとき、結果が 1 つずれた範囲になる | P3 | S |
| [GB69](../_features/GB69-tensor-stack-cov-arange-edge-arguments.md) | 余分なトラップ、足りないトラップ、誤った結果。引数の検査の漏れ | `Tensor` の `stack`・`cov`・`arange_f64` が、極端な引数で、エラーの代わりのトラップ、形とデータの合わないテンソル、空の結果になる | P3 | S |
| [PR93](PR93-einsum-path-cheapest-tree.md) | 縮約の順の選び方）と、文書の誤り（仕様は「最適」、`tsuzuri-docs` は「貪欲」と書いている | `Linalg.einsum "ni,nj,j->i"` が、行列どうしを先に掛ける順を選び、行列とベクトルを先に掛ける順の 30 倍の掛け算をする | P3 | M |
| [GD55](../_features/GD55-fft-huge-plan-length-and-real-transform-overflow.md) | A: 整数のラップアラウンドによる無限ループ。B: 数値の誤り。途中の値のオーバーフロー | `Fft.plan` が `2^61` を超える長さで終わらなくなり、偶数長の `Fft.r2c`・`Fft.c2r` が、`Fft.fwd`・`Fft.inv` なら有限の値になる `1e308` 程度の入力で `inf` と NaN を返す | P3 | S |
| [GE10](../_features/GE10-fft-parallel-2d-empty-axis-error.md) | 標準ライブラリ。並列版と直列版のエラー値の不一致 | 最後の 2 軸の長さがどちらも 0 のとき、`Fft.fwd2_parallel`・`inv2_parallel` が、`fwd2`・`inv2` と違う軸番号の `EmptyAxis` を返す | P3 | S |

## 仕様

### レーン

同じレーンの子チケットは変更ファイルや周辺ロジックが重なるため、表の順にコミット・統合します。異なるレーンを並列 Worktree で進める際は、共有ホットスポット（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`）を各レーンでは編集せず、章原稿（`docs/language/*.md`・`docs/architecture/*.md`・`std/tensor/*.part`）と `_completed/` への移動のみを行い、統合ブランチの最終コミットで一括合成します（G70）。

| レーン | 子チケット（着手の順） | 主に変えるファイル |
| --- | --- | --- |
| コレクション容量・行反復子・JSON/CBOR デコーダ・`Regex.captures`・`Gen`・`Random` | [PR79](PR79-vec-bulk-growth-takes-needed-capacity.md) → [GC49](../_features/GC49-iter-lines-keep-final-carriage-return.md) → [GC08](../_features/GC08-decoders-report-later-error-before-duplicate-key.md) → [GC09](../_features/GC09-streaming-json-decode-misreads-user-error-offset.md) → [GC10](../_features/GC10-json-put-raw-ignores-depth-limit.md) → [PR89](PR89-regex-captures-cost-behind-match.md) → [GB30](../_features/GB30-property-counterexample-lost-while-shrinking.md) → [GC71](../_features/GC71-random-uniform-high-and-extreme-parameters.md) | `std/Json.tz`、`docs/language/02-io-trap-debug-test.md`、`docs/language/05-control-and-expressions.md`、`std/Cbor.tz`、`std/Gen.tz`、`std/HashMap.tz` |
| 固定小数点・有理数の解析と剰余演算 | [GD77](../_features/GD77-fixed-rational-parse-exponent-remainder.md) | `docs/language/03-types-and-memory.md`、`docs/language/05-control-and-expressions.md`、`src/constants.rs`、`src/effects.rs`、`src/kg/sites.rs`、`src/llvm/emitter_expr.rs` |
| `Tensor`・`Linalg.einsum`・`Fft` | [GB67](../_features/GB67-tensor-set-functions-merge-elements-with-nan.md) → [GB68](../_features/GB68-tensor-correlate-same-shorter-left-window.md) → [GB69](../_features/GB69-tensor-stack-cov-arange-edge-arguments.md) → [PR93](PR93-einsum-path-cheapest-tree.md) → [GD55](../_features/GD55-fft-huge-plan-length-and-real-transform-overflow.md) → [GE10](../_features/GE10-fft-parallel-2d-empty-axis-error.md) | `docs/language/05-control-and-expressions.md`、`std/Tensor.tz`、`std/tensor/`、`std/Fft.tz`、`std/tensor/06-cumulative-and-statistics.part`、`std/Linalg.tz` |

## 受け入れ条件

- [ ] 子チケット 15 件が完了し、それぞれの受け入れ条件を満たして `_completed/` に移動されている（トレインから外すチケットがある場合は、理由と状態を記録する）。
- [ ] 各子チケットの再現プログラムがすべて回帰テストとして `tests/` に追加されている。
- [ ] ローカル T2 検証、`node scripts/check-pr-ready.mjs`、および必要な `ci:*` ラベルを含む CI がすべて通過している。
- [ ] 公開文書（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`・`tsuzuri-docs`）が修正後の動作と同期している。

## 決定事項

- **D1**（2026-12-24、利用者の指示による再編成）: 全未着手 `todo` 369 件を、巨大 Wave を避けて優先度×機能領域ごとに 15〜28 件のキリの良い Wave（`PW12`〜`PW28` の全 17 Wave）へ再編成する。子チケット間の明示的な前提依存が優先度をまたぐ箇所（`GC61 → GC56`、`GC79 → GC77`、`GA77 → GB89 → GD14`）は先行側の Wave に同梱し、Wave 番号順（`PW12 → … → PW28`）だけで依存が逆転しない DAG にする。
- **D2**（既定案）: 子チケットの `依存` 欄には前の Wave の親 ID を入れず、真に前提となる個別チケットのみを書く。これにより `node scripts/repo-kb.mjs train` が個別チケットの完了状態から即座に並列レーンを計算できる。
- **D3**（既定案）: 各子チケットの修正と同じコミットに再現プログラムの回帰テストを含め、1 チケット = 1 自己完結コミットのバッチトレイン（G70）で着地させる。
