# PW23: Wave 23: 標準ライブラリ（コレクション・直列化・正規表現・数値・`Tensor`・`Linalg`・`Fft`・`Polynomial`）と GPU カーネルを改善する（P2 の 22 件の一括実装）

| 項目 | 内容 |
| --- | --- |
| ID | PW23 |
| 分類 | Wave（実装単位の親チケット。優先度 P2 × 機能領域「標準ライブラリ（コレクション・直列化・正規表現・数値・`Tensor`・`Linalg`・`Fft`・`Polynomial`）と GPU カーネルの改善」） |
| 優先度 | P2（標準ライブラリのコレクション・直列化・正規表現・初等関数/複素数/固定小数点/乱数・`Tensor`/`Linalg`/`Fft`/`Polynomial`・GPU カーネルの誤拒否と境界値・性能欠陥を直す） |
| 規模 | XL（子チケット 22 件：S 10 件・M 11 件・L 1 件） |
| 依存 | [GB52](../_features/GB52-std-functions-reject-function-and-reference-elements.md), [GB53](../_features/GB53-nan-inside-keys-breaks-library-orders.md), [PR96](PR96-derived-order-and-display-quadratic-in-depth.md), [GC30](../_features/GC30-parallel-fold-partial-combine-trap-contract.md), [PR84](PR84-regex-counted-empty-body-compile-time.md), [GB92](../_features/GB92-packed-record-derived-decode-range-check.md), [GD96](../_features/GD96-cbor-large-integral-float-changes-value.md), [GB93](../_features/GB93-tsv-empty-first-field-dropped.md), [GB94](../_features/GB94-tensor-codec-malformed-input-checks.md), [GD73](../_features/GD73-fixed-rounding-overflow-unreported.md), [GB49](../_features/GB49-elementary-functions-exceed-one-ulp.md), [GB50](../_features/GB50-complex-functions-nan-from-intermediate-overflow.md), [GC65](../_features/GC65-random-binomial-small-p-and-btpe-acceptance.md), [GD08](../_features/GD08-f16-mean-and-variance-of-many-elements.md), [GD45](../_features/GD45-linalg-edge-values.md), [GD52](../_features/GD52-fft-real-transforms-empty-axes.md), [GD53](../_features/GD53-polynomial-fit-column-lengths-and-least-norm.md), [GB56](../_features/GB56-tensor-digitize-decreasing-bins-right-flag.md), [GB57](../_features/GB57-tensor-quantile-positions-and-interpolation.md), [PR76](PR76-tensor-parallel-broadcast-row-kernels.md), [GB99](../_features/GB99-gpu-relaxed-nonfinite-constant-invalid-wgsl.md), [GC01](../_features/GC01-gpu-accepted-kernels-without-valid-wgsl-or-spirv.md) |
| 後続 | – |
| 関連 | [PW22](PW22-wave22-p2-runtime-concurrency-io-ffi-bindings-and-macos-bundle.md)（前の Wave）、[PW24](PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md)（次の Wave）、[PW06](_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md)・[PW07](_completed/PW07-wave7-general-mechanisms-for-functional-style-parity.md)、[PW12-appendix-coverage.md](_completed/PW12-appendix-coverage.md)（形式モデル検証の調査範囲） |
| 子チケット | GB52・GB53・PR96・GC30・PR84・GB92・GD96・GB93・GB94・GD73・GB49・GB50・GC65・GD08・GD45・GD52・GD53・GB56・GB57・PR76・GB99・GC01 |
| 状態 | todo |
| 起票 | 2026-12-24（Lean 4 と F* の形式モデル検証 3 回（`GA62`〜`GA88`・`GD80`〜`GE11`・`PR74`〜`PR75`）と 71 領域網羅調査（`GA89`〜`GD79`・`PB53`〜`PB54`・`PR76`〜`PR97`）の全未着手 `todo` 369 件を、優先度×機能領域ごとに 15〜28 件のキリの良い実装単位 `PW12`〜`PW28` へ再編成。調査範囲は [PW12-appendix-coverage.md](_completed/PW12-appendix-coverage.md) を参照） |
| 承認 | 不要（承認が要った子チケットは、2026-12-24 にすべて承認済み。D-75: GB53・GC30・GB92・GB94・GD73・GB49・GD08・GD53・GC01；D-76: GD96；D-77: GD96） |
| 改善する劣位 | 関数/参照要素のコレクション拒否、NaN キー順序、深い再帰型の比較/表示時間、CBOR 大整数値 float、`TensorCodec` 検証、初等関数 1 ulp 精度、`Tensor`/`Linalg`/`Fft` 境界値、GPU シェーダー生成に不具合がある |
| 手本にする既存実装 | [PW08](_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md)・[PW10](_completed/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md)・[PW11](_completed/PW11-wave11-follow-ups-from-the-wave6-implementation-and-reviews.md)（ファイル非重複レーンによるバッチトレイン実装と独立健全性レビュー） |
| 主な影響ファイル | `docs/language/05-control-and-expressions.md`（9 件）、`std/Tensor.tz`（5 件）、`std/tensor/`（4 件）、`docs/language/06-numerics-recursion-abi.md`（3 件）、`src/polymorph.rs`（3 件）、`src/polymorph/specializer.rs`（3 件）、`std/Array.tz`（3 件）、`std/Json.tz`（3 件）、`std/tensor/06-cumulative-and-statistics.part`（3 件）、`tests/tensor_stats.rs`（3 件）、`docs/architecture/03-frontend-and-types.md`（2 件）、`src/derive.rs`（2 件）。共有合成ホットスポット（`_features/README.md`・`_perfs/README.md`・`docs/language.md`・`docs/architecture.md`）はトレイン統合コミットで一括更新する（G70） |
| 計測対象 | 性能の子チケット（`PR96`・`PR84`・`PR76`）は、それぞれの「現状」の計測を前後で比べる。不具合の修正は D-75〜D-77 に従い、今正しく動くプログラムの速度・メモリ・コードサイズを悪化させないことを確かめる |

## 実装者向け早見

- このチケットは **Wave 23（PW23）の親チケット**です。優先度 **P2** のうち「**標準ライブラリ（コレクション・直列化・正規表現・数値・`Tensor`・`Linalg`・`Fft`・`Polynomial`）と GPU カーネルの改善**」に属する子チケット **22 件**を束ねています。
- 全未着手 `todo` 369 件は、優先度順（P0: `PW12`〜`PW13`、P1: `PW14`〜`PW17`、P2: `PW18`〜`PW23`、P3: `PW24`〜`PW28`）かつ機能領域ごとに 17 個の Wave に分割しています（D1）。
- 「依存」のない子チケットは互いに独立して着手でき、同じファイル群を触るものだけ下の「レーン」の順に直列マージします。並列作業の前に `node scripts/repo-kb.mjs train --limit 22 --lanes <K>` でファイル非重複を確認してください（D2）。
- すべての修正は [GUIDE.md D-75〜D-77](../_features/GUIDE.md#d-75-性能を優先した決定の承認gc34-など-72-件) の性能最優先方針に従います。今正しく動くプログラムの実行命令数・メモリ使用量・確保回数・コードサイズを増やさない形を保ってください。

## 目的

1. コレクション 44 関数の関数/参照要素対応、NaN キー順序（D-75）、深い再帰型の `Ord`/`Display` 線形化、`Parallel.fold` トラップ契約、`Regex` 空本体反復コンパイル時間、`@packed` JSON 範囲検査、CBOR/JSON 整数値 float（D-77）、TSV と `TensorCodec` 入力検査を仕上げる。
2. 固定小数点丸めオーバーフロー報告、初等関数 1 ulp 精度（D-75）、`Complex` 中間桁あふれ回避、`Random` 二項分布、`f16` 大要素平均/分散、`Linalg` 境界値、実数 `Fft` 空軸、`Polynomial.fit` スケーリングを正す。
3. `Tensor.digitize`・`median`/分位点・並列ブロードキャスト行カーネル、および GPU の非有限定数 WGSL と受理カーネルの WGSL/SPIR-V 整合を正す。

## 着手条件と停止条件

### 着手条件

- `main` の最新の `ci.yml` が成功していること。
- 着手する子チケットの再現プログラムが、その時点のコンパイラでも再現すること。先行する修正ですでに解消していた場合は、解消したコミットと回帰テストを子チケットに記録して閉じること。
- 別 Wave にある前提チケット（PR96 は [PW14](_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) の [GC78](../_features/_completed/GC78-pure-check-misses-element-instances.md)）を先に `main` へ着地させてから、該当する子チケットに着手すること。
- 先行する優先度の Wave（`PW12`〜`PW22`）と同じファイルを変更するチケットは、先行 Wave 側の該当チケットが `main` にマージされた後に着手すること。

### 停止条件

- **S1**: 子チケットの修正で、今受理されて正しく動いているプログラムが拒否されるか結果が変わる場合（承認済みの仕様変更を除く）、または D-75〜D-77 に反する性能退行が見つかった場合。そのチケットをトレインから外し、測定値を添えて `blocked` にする。
- **S2**: バッチトレインの CI で 1 つの子チケットだけが失敗する場合。`git rebase --onto` でそのコミットを切り離し、健全なコミット群を先に着地させる（G70）。

## 現状と計測

再現手順・形式モデルの反例（`<ID>-appendix-model.md`）・根本原因の位置は各子チケットの「現状」にあります。

| ID | 種別 | 内容 | 優先 | 規模 |
| --- | --- | --- | --- | --- |
| [GB52](../_features/GB52-std-functions-reject-function-and-reference-elements.md) | 正しいプログラムの拒否。std の本体の書き方 | コレクションの 44 関数が、要素・値・優先度に関数や参照を入れると `E1013`・`E1014` で使えない | P2 | M |
| [GB53](../_features/GB53-nan-inside-keys-breaks-library-orders.md) | 誤った結果。std の比較関数が、整列と二分探索に必要な順序になっていない | NaN を含むタプルやレコードをキーにすると、`PriorityQueue`・`sort_by`・`bsearch`・`SmallVec` の比較の順が狂う | P2 | M |
| [PR96](PR96-derived-order-and-display-quadratic-in-depth.md) | 実行時間とメモリ割り当て。`deriving` が生成するコードの計算量 | 再帰型の `deriving (Ord)` の `<` と `deriving (Display)` の表示が、値の深さの 2 乗に比例する時間とメモリを使う | P2 | L |
| [GC30](../_features/GC30-parallel-fold-partial-combine-trap-contract.md) | 仕様の誤った約束と、それに基づく提案 | 有理数の `Monoids.Sum` を `Parallel.fold` で畳み込むと、`Array.fold_monoid` が値を返す入力でトラップすることがあり、逆もあるのに、仕様は「トラップすること自体は同じ」と約束し、`--report parallel` も置き換えを勧める | P2 | S |
| [PR84](PR84-regex-counted-empty-body-compile-time.md) | 計算量。資源上限が数えない繰り返しの展開 | 空の本体の回数指定を入れ子にしたパターン（`(?:(?:(?:){1000}){1000}){1000}` など）で、`Regex.compile` の時間が回数の積に比例して増え、資源上限でも止まらない | P2 | S |
| [GB92](../_features/GB92-packed-record-derived-decode-range-check.md) | `deriving (Decode)` が作るコード。入力の範囲の検査がない。仕様に決まりがないので、決定が要る | `@packed` のレコードの `deriving (Decode)` が、ビット幅に入らない数値を下位ビットだけに切り詰めて `Ok` を返す | P2 | M |
| [GD96](../_features/GD96-cbor-large-integral-float-changes-value.md) | 標準ライブラリの誤った結果 | `Cbor` の読み書きで、最短の 10 進表記が正確でない大きな整数値の浮動小数点数が、別の値の整数の項目になる（`2^60` が `2^60 + 24`） | P2 | S |
| [GB93](../_features/GB93-tsv-empty-first-field-dropped.md) | 標準ライブラリ。不正な入力の検査の漏れ | `TensorCodec.decode_text` が TSV の行頭の空のフィールドをエラーにせずに捨て、値が左の列へずれる | P2 | S |
| [GB94](../_features/GB94-tensor-codec-malformed-input-checks.md) | 標準ライブラリ。不正な入力の検査の漏れと、書き出しと読み込みの上限の不一致 | `TensorCodec` の復号が重なった ZIP エントリと不正な Huffman 符号を受理し、Safetensors では自分が書いたヘッダーを読めないことがある | P2 | M |
| [GD73](../_features/GD73-fixed-rounding-overflow-unreported.md) | 計算の結果の誤り。オーバーフローを呼び出し側に伝えない | `Fixed.ceil 9.1` のように、正しい結果が型の範囲を超える丸めと `Fixed.mul_trunc`・`Fixed.div_trunc` が、`@checked` でも `--overflow-report` でも分からないまま、折り返した誤った値を返す | P2 | M |
| [GB49](../_features/GB49-elementary-functions-exceed-one-ulp.md) | 数値の精度。文書の精度の約束との不一致 | `f64` の `Math.sinh`・`cosh`・`tanh`・`asinh`・`acosh`・`atanh`・`sinc` と `f32` の `Math.atan2` の誤差が、文書の約束の 1 ulp を超え、`Math.logaddexp` は打ち消し合う引数で 1 桁も合わない | P2 | M |
| [GB50](../_features/GB50-complex-functions-nan-from-intermediate-overflow.md) | 数値の誤り。途中の値のオーバーフローとアンダーフロー | `Complex.pow` で 0 を 2 乗すると NaN になり、`Complex.tanh`・`exp`・`sqrt`・`log` と複素除算も、途中の値がオーバーフローかアンダーフローすると、NaN・`inf`・桁を失った値を返す | P2 | M |
| [GC65](../_features/GC65-random-binomial-small-p-and-btpe-acceptance.md) | 値の誤り。二項分布の標本 | `Random.pcg64_binomial` が、`p` が約 1e-13 より小さいと小さい標本や常に 0 を返すことがあり、`n * p > 30` では棄却するはずの値を約 1 万回に 1 回受理する | P2 | S |
| [GD08](../_features/GD08-f16-mean-and-variance-of-many-elements.md) | 標準ライブラリの数値計算。個数の変換のオーバーフローと、和の精度の不足 | `f16` の `Array.average`・`Tensor.mean`・`Tensor.var` などが、65,520 要素以上で 0 か NaN を返し、それより短くても平均から大きく外れる | P2 | M |
| [GD45](../_features/GD45-linalg-edge-values.md) | 整数の符号反転のオーバーフロー、浮動小数点の途中の計算の桁あふれ、ごく小さい要素の扱い | `Linalg` の `matrix_power`・`trace`・`diagonal` が `i64` の最小値で単位行列やトラップになり、`vector_norm (P p)`・`matrix_power`・`eigh` が無限大かそれに近い要素で誤った値になり、`f32` の `eigh` が辺の少ないグラフの隣接行列で `DidNotConverge` を返す | P2 | M |
| [GD52](../_features/GD52-fft-real-transforms-empty-axes.md) | 仕様が定める空の結果の代わりのトラップと、誤ったエラーの値 | 長さ 0 の軸があると、実数の `Fft` の変換が、空のテンソルを返さずに 0 除算でトラップするか、`EmptyAxis` ではなく `InvalidLength (-2)` を返す | P2 | S |
| [GD53](../_features/GD53-polynomial-fit-column-lengths-and-least-norm.md) | A: 数値の誤り。途中の値のオーバーフローとアンダーフロー。B: 仕様と実装の不一致 | `Polynomial.fit` が、べきの 2 乗がオーバーフローかアンダーフローする列の係数をエラーなしに 0 にし、点が係数より少ないときに、文書と違って最小ノルムでない解を返す | P2 | S |
| [GB56](../_features/GB56-tensor-digitize-decreasing-bins-right-flag.md) | 誤った結果。二分探索の側の選び方の誤り | `Tensor.digitize` に単調減少の `bins` を渡すと、`right` の意味が逆になり、境界に等しい値が隣のビンに入る | P2 | S |
| [GB57](../_features/GB57-tensor-quantile-positions-and-interpolation.md) | 誤った結果。要素の型での位置の計算と、補間の式の誤り | `Tensor.median` と分位点が、大きい `f16`・`f32` のテンソルで違う要素を選び、無限大や大きな値のデータで NaN や無限大を返す | P2 | S |
| [PR76](PR76-tensor-parallel-broadcast-row-kernels.md) | 文書が約束する高速経路がない。計算の結果は正しい | `Tensor.add_parallel` などに行やスカラーのブロードキャストを渡すと、要素ごとに整数の除算をくり返し、逐次版の 2.5〜3.5 倍の命令を実行する | P2 | M |
| [GB99](../_features/GB99-gpu-relaxed-nonfinite-constant-invalid-wgsl.md) | 誤ったトラップ。WGSL として無効なカーネルを出す | 無限大か NaN の `const` を使う緩い GPU カーネルが受理され、WebGPU デバイスで呼ぶとシェーダーの作成に失敗してトラップする | P2 | S |
| [GC01](../_features/GC01-gpu-accepted-kernels-without-valid-wgsl-or-spirv.md) | 誤ったトラップ。カーネルの出力の抜け | 受理された GPU カーネルに有効な WGSL か SPIR-V がなく、WebGPU か Vulkan のデバイスで呼ぶとトラップする（`()` の比較、8,192 バイトを超える変数、別の整数型のシフト量） | P2 | M |

## 仕様

### レーン

同じレーンの子チケットは変更ファイルや周辺ロジックが重なるため、表の順にコミット・統合します。異なるレーンを並列 Worktree で進める際は、共有ホットスポット（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`）を各レーンでは編集せず、章原稿（`docs/language/*.md`・`docs/architecture/*.md`・`std/tensor/*.part`）と `_completed/` への移動のみを行い、統合ブランチの最終コミットで一括合成します（G70）。

| レーン | 子チケット（着手の順） | 主に変えるファイル |
| --- | --- | --- |
| コレクション・NaN 順序・再帰 `deriving` 線形化・`Parallel.fold`・`Regex` コンパイル時間 | [GB52](../_features/GB52-std-functions-reject-function-and-reference-elements.md) → [GB53](../_features/GB53-nan-inside-keys-breaks-library-orders.md) → [PR96](PR96-derived-order-and-display-quadratic-in-depth.md) → [GC30](../_features/GC30-parallel-fold-partial-combine-trap-contract.md) → [PR84](PR84-regex-counted-empty-body-compile-time.md) | `docs/language/05-control-and-expressions.md`、`src/polymorph.rs`、`docs/architecture/03-frontend-and-types.md`、`src/polymorph/classes.rs`、`src/polymorph/specializer.rs`、`std/Array.tz` |
| 直列化とコーデック: `@packed` JSON・CBOR/JSON 整数値 float・TSV と `TensorCodec` | [GB92](../_features/GB92-packed-record-derived-decode-range-check.md) → [GD96](../_features/GD96-cbor-large-integral-float-changes-value.md) → [GB93](../_features/GB93-tsv-empty-first-field-dropped.md) → [GB94](../_features/GB94-tensor-codec-malformed-input-checks.md) | `std/Json.tz`、`docs/language/05-control-and-expressions.md`、`std/TensorCodec.tz`、`docs/language/01-overview-and-declarations.md`、`src/derive.rs`、`src/package_summary.rs` |
| 数値計算: 固定小数点丸め・初等関数 1 ulp・`Complex`・二項乱数・`f16` 統計 | [GD73](../_features/GD73-fixed-rounding-overflow-unreported.md) → [GB49](../_features/GB49-elementary-functions-exceed-one-ulp.md) → [GB50](../_features/GB50-complex-functions-nan-from-intermediate-overflow.md) → [GC65](../_features/GC65-random-binomial-small-p-and-btpe-acceptance.md) → [GD08](../_features/GD08-f16-mean-and-variance-of-many-elements.md) | `docs/language/06-numerics-recursion-abi.md`、`src/runtime/math.ll`、`docs/architecture/06-verification-and-roadmap.md`、`docs/language/02-io-trap-debug-test.md`、`docs/language/05-control-and-expressions.md`、`src/call_specialization.rs` |
| 線形代数・実数 `Fft`・多項式当てはめ・`Tensor` 統計と並列ブロードキャスト | [GD45](../_features/GD45-linalg-edge-values.md) → [GD52](../_features/GD52-fft-real-transforms-empty-axes.md) → [GD53](../_features/GD53-polynomial-fit-column-lengths-and-least-norm.md) → [GB56](../_features/GB56-tensor-digitize-decreasing-bins-right-flag.md) → [GB57](../_features/GB57-tensor-quantile-positions-and-interpolation.md) → [PR76](PR76-tensor-parallel-broadcast-row-kernels.md) | `std/Tensor.tz`、`std/tensor/`、`std/tensor/01-types-and-views.part`、`std/tensor/06-cumulative-and-statistics.part`、`benchmarks/run-tensor.mjs`、`docs/language/05-control-and-expressions.md` |
| GPU カーネル検証と WGSL / SPIR-V 生成 | [GB99](../_features/GB99-gpu-relaxed-nonfinite-constant-invalid-wgsl.md) → [GC01](../_features/GC01-gpu-accepted-kernels-without-valid-wgsl-or-spirv.md) | `docs/language/05-control-and-expressions.md`、`src/gpu.rs`、`src/gpu/spirv.rs`、`tests/gpu.rs`、`tests/gpu_spirv.rs`、`tests/gpu.mjs` |

## 受け入れ条件

- [ ] 子チケット 22 件が完了し、それぞれの受け入れ条件を満たして `_completed/` に移動されている（トレインから外すチケットがある場合は、理由と状態を記録する）。
- [ ] 各子チケットの再現プログラムがすべて回帰テストとして `tests/` に追加されている。
- [ ] ローカル T2 検証、`node scripts/check-pr-ready.mjs`、および必要な `ci:*` ラベルを含む CI がすべて通過している。
- [ ] 公開文書（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`・`tsuzuri-docs`）が修正後の動作と同期している。

## 決定事項

- **D1**（2026-12-24、利用者の指示による再編成）: 全未着手 `todo` 369 件を、巨大 Wave を避けて優先度×機能領域ごとに 15〜28 件のキリの良い Wave（`PW12`〜`PW28` の全 17 Wave）へ再編成する。子チケット間の明示的な前提依存が優先度をまたぐ箇所（`GC61 → GC56`、`GC79 → GC77`、`GA77 → GB89 → GD14`）は先行側の Wave に同梱し、Wave 番号順（`PW12 → … → PW28`）だけで依存が逆転しない DAG にする。
- **D2**（既定案）: 子チケットの `依存` 欄には前の Wave の親 ID を入れず、真に前提となる個別チケットのみを書く。これにより `node scripts/repo-kb.mjs train` が個別チケットの完了状態から即座に並列レーンを計算できる。
- **D3**（既定案）: 各子チケットの修正と同じコミットに再現プログラムの回帰テストを含め、1 チケット = 1 自己完結コミットのバッチトレイン（G70）で着地させる。
