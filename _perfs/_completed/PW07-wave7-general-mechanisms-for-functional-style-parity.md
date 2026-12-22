# PW07: Wave 7: 名前と構文の形による特別扱いを汎用の仕組みへ置き換え、関数型の書き方を手続型と同じ性能の経路に乗せる（`PX08`・`PR67`〜`PR73` の一括実装）

| 項目 | 内容 |
| --- | --- |
| ID | PW07 |
| 分類 | Wave（実装単位の親チケット。コンパイラが関数名・モジュール名・構文の形で選んでいる速い経路を、どの書き方にも効く仕組みへ置き換える Wave 7。計測 1 件と、コンパイラと標準ライブラリの内部の変更 7 件） |
| 優先度 | P0（同じ処理を関数型の書き方にすると、手続型の書き方の 1.5〜27 倍の命令数になる形と、要素数の 2 乗になる形が残っている。原因は個々の関数の実装ではなく、コンパイラが認識できた書き方だけを速くしていることにある） |
| 規模 | XL（子チケット 8 件：`PX08` M・`PR67` S〜M・`PR68` M・`PR69` L・`PR70` XL・`PR71` XL・`PR72` M・`PR73` S。`PR70` と `PR71` は Phase ごとに着地する） |
| 依存 | [PW06](PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md), [PX08](PX08-paired-style-benchmarks-and-special-case-ledger-test.md), [PR67](PR67-exhaustive-match-unreachable-default-and-tag-range.md), [PR68](PR68-owned-list-cons-pattern-tail-consumes-at-last-use.md), [PR69](PR69-self-tail-loop-normalization-before-analyses.md), [PR70](PR70-typed-ir-simplifier-inlining-and-case-of-known-constructor.md), [PR71](PR71-single-law-stream-fusion-and-state-machine-seq.md), [PR72](PR72-facts-across-lambda-and-internal-function-boundaries.md), [PR73](PR73-per-function-specialization-budget-and-refusal-report.md) |
| 後続 | – |
| 関連 | [PW04](_completed/PW04-wave4-idiomatic-functional-performance-parity.md)（Wave 4。関数型の書き方の最初の改善）, [PR43](_completed/PR43-direct-array-map-lowering-and-effect-proven-fold-fusion.md)・[PR52](_completed/PR52-three-stage-array-pipeline-fusion.md)（`Array` の融合）, [PR55](_completed/PR55-generic-pipeline-callback-specialization-and-uncurried-apply.md)（コールバックの特殊化）, [PM29](_completed/PM29-non-escaping-ce-thunk-and-small-buffer-stack-promotion.md)（std の `Maybe`・`Result` の CE の直接下降）, [PM04](_completed/PM04-list-representation.md)（リストの表現）, [GA27](../_features/_completed/GA27-iter-filter-over-reference-items-fails-with-e1014-inside-std.md)（`Iter.filter` が参照の要素で使えない不具合。`PR71` の前提）, [GA28](../_features/_completed/GA28-macos-realloc-doubling-retains-freed-large-blocks.md)（macOS で再確保の後にメモリが残る不具合。RSS の比較に影響する）, [GA29](../_features/_completed/GA29-let-bound-lambda-as-callback-fails-with-e1003.md)（`let` に束縛したラムダ式をコールバックに渡せない不具合）, [PW08](_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md)（Wave 8。GA27〜GA35 を束ねる）, [GA30](../_features/_completed/GA30-capturing-let-rec-first-round-drops-last.md)（捕捉のある `let rec` の 1 反復目の解放が最後になる不具合。`PR69` の Phase 1 が同じ変更を含む）, [GA31](../_features/_completed/GA31-inline-partial-application-as-read-callback-fails-with-e1003.md)・[GA34](../_features/_completed/GA34-pipeline-lambda-parameter-not-inferred-from-left-operand.md)（部分適用とパイプラインの書き方が型検査を通らない不具合）, [G70](../_features/_completed/G70-batch-train-workflow-and-ci-sharding.md)（バッチトレイン） |
| 子チケット | PX08・PR67・PR68・PR69・PR70・PR71・PR72・PR73 |
| 状態 | done |
| 起票 | 2026-12-17（同じ処理を手続型と関数型の書き方で書いた対を約 90 通り測り、コード生成が名前と構文の形で分岐する箇所をソースで確かめた調査に基づく起票。HEAD `83f62df9`、コンパイラ `tsuzuri 2026.12.14+stable.1`。独立レビューは未実施） |
| 承認 | 承認の要らない Phase だけで進められる（言語の意味、所有権と借用の規則、外部の ABI、文書に書いた保証を変えない内部最適化と計測の追加）。要承認の決定は 5 つあり、各子チケットが独立した Phase に分けてある（「承認の一覧」） |
| 改善する劣位 | コンパイラは、std の `Array.map`・`fold`・`filter`、std の `Maybe`・`Result`・`IO` の計算式、組み込みの `List.tail`、`for`・`while` の形を名前と構文で認識して速い経路にしている。同じ意味でも、終端が `fold` でないパイプライン、`let` に束縛したコールバック、`f >> g`、自作のビルダー、`List` と `Seq` のパイプライン、`h :: t` の分解、コールバックを受ける末尾再帰は、認識から外れて遅い経路になる |
| 手本にする既存実装 | バッチトレインの PR（`AGENTS.md` の CI 節、G70）、直前の Wave の親チケット（[PW06](_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md)）と完了の記録（[PW04](_completed/PW04-wave4-idiomatic-functional-performance-parity.md)） |
| 主な影響ファイル | `docs/benchmarks.md`, `docs/language.md`, `docs/architecture.md`, `_perfs/README.md`（締めくくりのコミットで再合成・更新する共有ホットスポット。ソースの変更は各子チケットの欄にある） |
| 計測対象 | `node benchmarks/run-styles.mjs`（`PX08`。書き方の対ごとの 1 要素あたりの実行命令数と比、最大 RSS、`-O0` の結果）、`benchmarks/run-algorithm.mjs`（3 スイートの全実装）、`benchmarks/run-apps.mjs`・`benchmarks/run-build.mjs`（遅くならないことと、ビルド時間が増えないことの確認） |

## 実装者向け早見

- このチケットは **Wave 7 の親チケット**です。子チケットは 8 件で、すべて `_perfs/` にあります。
- 強い依存は、前の Wave の親 [PW06](_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) と子チケットです。Wave 6 と同じファイル（`src/llvm/emitter_expr.rs`・`src/llvm_control.rs`・`src/llvm.rs`）を変えるので、Wave 6 のトレインがマージされた後の `main` から始めます（D2）。
- コミット順は **`PX08` → `PR67` → `PR68` → `PR69` → `PR73` → `PR70` → `PR72` → `PR71`** です（D3）。
- トレインは 3 本に分けます。1 本目は `PX08`・`PR67`・`PR68`・`PR69`・`PR73`、2 本目は `PR70`、3 本目は `PR72`・`PR71` と締めくくりです（D4）。
- `PR71` は、機能チケット [GA27](../_features/_completed/GA27-iter-filter-over-reference-items-fails-with-e1014-inside-std.md) の Phase 1・2（std の `Filter.next` の書き直しと、借用検査の修正）が入ってから着手します。
- この Wave の目標は、特定の関数を速くすることではありません。名前で分岐している箇所を、同じ結果を出す汎用の変換に置き換え、置き換えた分だけ名前の判定を消します。消せたかどうかは、`PX08` の一覧テストで確かめます。
- **最初に読む**: この文書の「現状と計測」、子チケット 8 件の「実装者向け早見」。

## 目的

1. 同じ処理の関数型の書き方が、手続型の書き方と同じ命令数になるようにする。対象は、`PX08` が測る書き方の対のすべてである。
2. コード生成が std の関数名・モジュール名で分岐する箇所を、汎用の仕組みで置き換えて減らす。残す箇所は、理由を `PX08` の一覧に記録する。
3. 手続型の書き方のプログラムを遅くしない。ビルド時間と成果物のサイズを、子チケットが決めた範囲に収める。

## 着手条件と停止条件

### 着手条件

- [PW06](_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) が `done` であること。
- 着手時の `main` のコンパイラで、同じ計測機の before を `target/perf/PW07-before` に取ること（D5）。`PX08` のランナーが入った後に、`node benchmarks/run-styles.mjs` の before を取り直す。

### 停止条件

- **S1**: いずれかの子チケットで、観測できる意味（評価順序、トラップ、解放の回数と順序、借用の規則）、決定性、5 ホストまたは Native と WebAssembly の互換性が破れ、直せない場合。
- **S2**: いずれかの子チケットが、手続型の書き方のプログラム（`benchmarks/algorithm` の `tsuzuri`、`benchmarks/run-apps.mjs`）を有意に遅くする場合、または `benchmarks/run-build.mjs` のビルド時間を子チケットの上限を超えて増やす場合。各子チケットの停止条件に従い、対象を絞っても直らなければ、既定の経路にしない。
- **S3**: トレインの CI で、1 つの子チケットだけがプラットフォーム固有の失敗を起こす場合。`git rebase --onto` でそのコミットをトレインから外して `blocked` にし、ほかのコミットを先に着地させる（G70）。後続の子チケットが外したチケットに強く依存するときは、後続も外す。
- **S4**: `PR70` の Phase 1 の計測で、書き方の対の比が縮まらない場合。`PR71`・`PR72` は `PR70` を前提にしているので、3 本目のトレインに進まず、`PR70` のチケットに結果を記録して判断を仰ぐ。

## 現状と計測

### 計測条件

- 計測日: 2026-12-17。計測機: Apple M1 Max、macOS（Darwin 27.2.0）。計測中の負荷平均は 29〜55 でした。
- コンパイラ: `target/release/tsuzuri`（`tsuzuri 2026.12.14+stable.1`、`main` の `83f62df9`）。Apple clang 21.0.0。既定の `-O3 --no-kg`（自動 ThinLTO）。
- 各プログラムは、100 万要素の `[i64]`（またはリスト）を作り、1 つの処理を 10〜20 回走らせます。値は、`/usr/bin/time -l` の実行命令数から、準備だけの実行の命令数を引き、走査した要素数で割ったものです。
- 各 1 回の実行です。命令数は、くり返しても約 0.3% の範囲に収まります。負荷が高かったので、時間は測っていません。
- 作業ディレクトリのプログラムで測った値です。[PX08](_completed/PX08-paired-style-benchmarks-and-special-case-ledger-test.md) が、同じ計測をリポジトリのランナーにします。

### 書き方の対の実測

比は、関数型の書き方の命令数を、手続型の書き方の命令数で割った値です。

| 書き方 | 比 | 補足 | 担当 |
| --- | ---: | --- | --- |
| `Array.fold`、`def rec`、`let rec`、自作の高階関数、クロージャの捕捉・部分適用・戻り値、型クラス経由 | 1.00 | 差なし | – |
| `filter \|> map \|> Array.fold` | 1.00 | 融合される（PR52） | – |
| `filter \|> map \|> Array.sum` | 1.55 | 中間配列 2 つ、最大 RSS +13 MiB | `PR71` |
| 同じパイプラインで、コールバックを `let` に束縛してから渡す | 1.91 | 融合が外れる | `PR70` |
| 同じパイプラインで、名前つきの関数と `f >> g` | 2.34 | 融合が外れる | `PR70` |
| `map \|> count`、`map \|> Array.max`、`map2 \|> sum`、`zip \|> fold` | 1.47〜1.70 | `map \|> fold` に書き直すと 1.00 | `PR71` |
| `filter \|> map` の結果を配列として使う | 1.46 | 中間配列 1 つ | `PR71` |
| `Array.scan` | 2.85 | 大きさが分かるのに `Vec` を伸ばして複写する | `PR71` |
| `Iter.range \|> map \|> filter \|> map \|> fold` | 1.65 | 確保なし。ラムダ式の中の境界検査が残る。添字が `RangeIter` のレコードと `Maybe` の中身を通るので、`PR72` の事実では消せない | `PR71` |
| `Maybe.bind` の連鎖、`Maybe { }` | 2.05、2.17 | `match` を直接書くと 1.12。一致失敗のブロックだけを IR から外すと、連鎖は 1.63 になる。残りは `Maybe` の値の組み立てと分解 | `PR67`・`PR70` |
| 自作のビルダー `Opt { }`（std の `Maybe` と同じ本体） | 1.50 | std の専用の経路（2.17）より速い | `PR70` |
| `{ s with … }` の連鎖で状態を更新 | 2.5 | レコードのリテラルで書くと 1.02。ベクトル化されない | 未割り当て（D7） |
| `List.filter \|> List.map \|> List.fold` | 2.07 | 中間リスト、最大 RSS +12 MiB | `PR71` |
| `List.mapi`（std の実装）と `List.map`（組み込み） | 6.0 と 1.5 | 兄弟の関数で 4 倍の差 | `PR71` |
| 自作の State ビルダーの計算式 | 14.4 | 状態を引数で渡す書き方は 1.00 | `PR70` |
| `Seq.filter \|> Seq.map` を `for` で読む | 27 | 要素ごとにクロージャを確保する | `PR71` |
| 二分探索の再帰、相互末尾再帰の状態機械 | 1.10、1.12 | 原因は未特定。二分探索は、`while` の形も再帰の形も、`-O0` の IR に同じ境界検査を残す | 未割り当て（D7） |
| 所有リストを `v :: rest` で分解する再帰 | 2 乗 | 8,000・16,000・32,000 要素で 57 M・214 M・820 M 命令。`List.tail`・`ref` の分解・`fold` は線形。ただし `ref` の分解の再帰は、100 万要素でスタックを使い切る（部分のビューを仮引数に渡す自己末尾呼び出しがループにならない。`PR69` の Phase 5） | `PR68` |

`-O0` では、`Array.fold` が 1.6、融合されるパイプラインが 2.6、`Iter` の連鎖が 13.4 でした。手続型との同等が、LLVM の `-O3` に依存しています。

関数値を仮引数に持つ自作の末尾再帰は、`-O0` で 100 万要素のときスタックを使い切って止まります。関数値が特殊化されないときは、`-O3` でも止まります。言語仕様が「通常の呼び出しになる」と書いている形で（`docs/language/06-numerics-recursion-abi.md:370`）、ループにする変更は `PR69` の Phase 4（要承認）です。

### 特別扱いの一覧

次は、コード生成が名前または構文の形で分岐している箇所です。† は調査用のサブエージェントが読んだ結果で、ほかは起票時にソースで確かめました。

| 箇所 | 認識するもの | 置き換える子チケット |
| --- | --- | --- |
| `src/llvm_escape.rs:18-66` | std の `Array` の `fold`系・`map`系・`filter`・`where` を関数名で判定し、直接のループと融合にする | `PR71`（Phase 2 の最後に消す。`PR70` の Phase 3 は、経路を止めた版を測って `PR71` に渡す） |
| `src/llvm_ce_inline.rs:42-73` | std の `Maybe`・`Result` の計算式だけを `match` へ直接下降する | `PR70`（Phase 3） |
| `src/computation.rs:663` | std の `IO { }` だけを 1 つのサンクへ下降する | 残す（`PR70` の D10。B12 が承認した構文の展開で、`IO { }` の中の `let mut` とループを受理する根拠である。自作のビルダーの計算式の費用は、`PR70` の Phase 1 が扱う） |
| `src/call_specialization.rs:483-497` | 高階の組み込み関数の一覧だけをインライン展開する | 残す（`PR70` の Phase 3。組み込み関数の本体は Tsuzuri のコードではないので、インライン化できない） |
| `src/call_specialization.rs:3`・`203-211` | コールバックの特殊化は、プログラム全体で 1,024 件まで | `PR73` |
| `src/parser.rs:6085` | `f >> g` を「2 つの `let` とラムダ式」に展開し、既知の関数として追わない | `PR70`（Phase 1） |
| `src/llvm.rs:2017-2030` | std の `Array.sum`・`min_index`・`max_index` の本体を C のカーネルに差し替える | `PR71`（融合の終端との両立） |
| `src/llvm_facts.rs:1701-1708` | 捕捉のある関数に仮引数の事実を付けず、自己末尾再帰を持つ関数にアクセスの事実（`!tbaa`・`!alias.scope`・`!noalias`）を付けない | `PR69`（Phase 3） |
| `src/check.rs:3628-3678` | 関数値、`ref mut T`、部分スライスを仮引数に持つ自己末尾呼び出しを、ループにしない（言語仕様に書いてある動作） | `PR69`（Phase 4・5、要承認） |
| `src/llvm/emitter_expr.rs:1469-1475` | 捕捉を借りるワーカーの自己末尾呼び出しを、ループにしない。捕捉のある `let rec` の 1 反復目だけが通常の呼び出しになる（[GA30](../_features/_completed/GA30-capturing-let-rec-first-round-drops-last.md)） | `PR69`（Phase 1） |
| `src/llvm_control.rs:1428-1434` | 網羅済みの `match` のタグ分岐の既定先がトラップである。言語仕様が保証として書いている（`docs/language/05-control-and-expressions.md:137`） | `PR67`（既定の変更は Phase 2、要承認） |
| `_perfs/_completed/PM04-list-representation.md:222` | 所有する tail のパターン束縛は、独立したノード列を作る（`docs/language/05-control-and-expressions.md:168`） | `PR68` |
| `src/ranges_flow.rs:714`† | 範囲の事実を、ラムダ式の中へ渡さない | `PR72` |
| `src/llvm/emitter_expr.rs:10524`† | `String.split` のゼロコピーの走査は、`for` の対象のときだけ | 対象外（D8） |
| `src/llvm_control.rs:345`† | 展開ヒントは、64 bit の `for` の範囲ループだけ | `PR69`（F16 の決定を変えない範囲） |

### 調べたが、この Wave で扱わないもの

- **`{ s with … }` の連鎖**: 4 フィールドのレコードを `with` で順に更新すると、最適化の後もスカラーのループになり、ベクトル化されません。レコードのリテラルで書くと、ベクトル化されます。集約値の `phi` が原因の候補ですが、確かめていません。`PX08` が対を記録し、Wave の締めくくりで起票するかを決めます（D7）。
- **二分探索の再帰と、相互末尾再帰の状態機械**: 手続型の 1.10 倍と 1.12 倍です。二分探索は範囲の事実の差ではありません（`while` の形も同じ境界検査を残す）。原因を確かめていないので、同じく D7 で扱います。
- **`String.split` のゼロコピーの走査**: `for` の対象のときだけ効きます（PR44）。`PR71` の反復子の仕組みに文字列の走査を載せると一般化できますが、文字列の API の設計を伴うので、この Wave に入れません（D8）。
- **標準コレクションの実装**: `HashMap`・`PriorityQueue` などの個別の実装の改善は、モジュール個別の改善なので扱いません（PW06 の「調べたが、この Wave で扱わない原因」と同じ判断）。
- **累積のない再帰の変換**: `xs[i] + sum xs (i + 1)` の形は、`-O3` では LLVM がループにします。`-O0` ではスタックを使います。累積の引数を足す変換は、この Wave に入れません。

## 変えてはいけない意味

1. 各子チケットの「変えてはいけない意味」をすべて守る（評価順序、オーバーフロー、トラップの種類と順序、所有権と借用、解放の回数と順序、外部の C と WebAssembly の ABI、決定性、5 ホストと Native・WebAssembly の互換性）。
2. 標準ライブラリの公開 API の署名、引数の順序（主語は最後。`tests/std_argument_order.rs`）、文書に書いた計算量を変えない。変える案は、子チケットの要承認の Phase だけに置く。
3. 手続型の書き方のプログラムの結果と、ベンチマークの入力・出力・比較の公平性を変えない。

## 仕様

### 子チケット一覧と責務分担

| 原因 | ID | 内容 | 優先 | 規模 | 根拠 |
| --- | --- | --- | --- | --- | --- |
| 計測 | [PX08](_completed/PX08-paired-style-benchmarks-and-special-case-ledger-test.md) | 書き方の対を測るランナー `benchmarks/styles` と、コード生成の std 名の判定を一覧に固定するテスト | P0 | M | 起票時の計測をリポジトリで再現し、名前の判定の増減を検査できるようにする |
| `match` | [PR67](_completed/PR67-exhaustive-match-unreachable-default-and-tag-range.md) | 網羅済みの `match` のタグ分岐の既定先を `unreachable` にし、タグの値域を LLVM に伝える（環境変数 `TSUZURI_TAG_FACTS`。既定の切り替えは要承認） | P0 | S〜M | 実測（一致失敗のブロックだけの IR の差し替え）: `Maybe.bind` の連鎖 16.45 → 13.14 命令/要素、3 ケースの列挙の `switch` 7.01 → 5.05、`Maybe.is_some` 7.02 → 2.75 |
| 所有 | [PR68](_completed/PR68-owned-list-cons-pattern-tail-consumes-at-last-use.md) | 所有リストの `h :: t` の束縛を、対象の最後の使用のとき消費（O(1)）にする（Phase 1 は `Copy` の要素。`Copy` でない要素は要承認） | P0 | M | 実測: 要素数の 2 乗（32,000 要素で 840 M 命令、`List.tail` は約 16 M）。1,000 要素で確保 999 回・4.0 MB |
| 繰り返し | [PR69](_completed/PR69-self-tail-loop-normalization-before-analyses.md) | 自己末尾再帰を、解析の前にループとして確定し、`for`・`while` と同じ範囲の事実とメモリの事実を与える | P1 | L | 実測: 関数値を仮引数に持つ末尾再帰は、100 万要素で止まる（`-O0`。特殊化されないときは `-O3` でも）。添字で回す再帰は、`for` にない境界検査が `-O0` の IR に残る |
| 簡約 | [PR70](_completed/PR70-typed-ir-simplifier-inlining-and-case-of-known-constructor.md) | 型付き AST の汎用の簡約（既知の関数のインライン化、既知の関数値の伝播、既知コンストラクタの `match` の除去） | P0 | XL | 実測: 自作の State ビルダー 14.4、`Maybe.bind` 2.05、`let` 束縛のコールバック 1.91、`>>` 2.34 |
| 融合 | [PR71](PR71-single-law-stream-fusion-and-state-machine-seq.md) | 融合を、ループの上の 1 つの法則（作ってから先頭から 1 回だけ読むコレクションは、作るループに読む側の本体を埋め込んだものと同じ）に置き換える。`Iter` の連鎖を、平らな共用体を返す `__step` で 1 つのループにする。`Seq` を要素ごとのクロージャなしにする（要承認） | P1 | XL | 実測: `fold` 以外の終端 1.5〜1.7、`Array.scan` 2.85、`List` 2.07、`Seq` 27 |
| 解析 | [PR72](PR72-facts-across-lambda-and-internal-function-boundaries.md) | 範囲の事実を、ラムダ式と内部関数の境界を越えて渡す | P2 | M | 実測: `-O3` では、ラムダ式・インライン化される補助関数・`when` のガードの対は、ループの形と同じ機械語になる。差が残るのは `-O0` と、インライン化されない内部関数（1 要素あたり 11.96 と 1.00 命令。大半は呼び出しそのもの） |
| 予算 | [PR73](_completed/PR73-per-function-specialization-budget-and-refusal-report.md) | 特殊化の予算を関数単位にし、打ち切りを報告する | P2 | S | 1,024 件を超えると、無言でヒープのクロージャと間接呼び出しになる |

### 見込み

実装後の値は測っていません。次は、起票時の実測と実験から言える範囲です。

- `PR67`: 一致失敗のブロックだけを IR から外すと、`Maybe.bind` の連鎖は 1 要素あたり 16.45 命令から 13.14 命令になります（手続型の 2.04 倍から 1.63 倍）。同等にはなりません。残りは `PR70` が扱います。起票の前の実験では、境界検査を含むすべてのトラップを外したので、ループが手続型と同じ形になりました。その結果は、`PR67` の効果ではありません。`Iter` の連鎖の機械語は、この変更では変わりません（`PR71` の計測）。
- `PR68`: 組み込みの `List.tail` と同じ線形になる見込みです（同じ処理を `List.tail` で書くと、32,000 要素で約 16 M 命令。プログラムの起動と入力の準備を含む値です）。
- `PR70`: 効果の量は測っていません。Phase 1 の計測で縮まらなければ、S4 で止めます。
- `PR71`: 手で書いた形の計測では、平らな共用体を返す 3 段の反復子が 1 要素あたり 5.94〜6.00 命令（手続型 6.97〜7.05）、容量を先に取って伸長しない追加にした `Array.scan` が 4.69 命令（手続型 4.40）でした。`Seq` と `List` の実装後の値は測っていません。
- `PR72`: `-O3` の効果は小さい見込みです。効くのは、`-O0`・`-O1` と、LLVM がインライン化しない内部関数です。

### 子チケットの間で受け渡すインターフェース

- `PX08` → 全チケット: `node benchmarks/run-styles.mjs` と、名前の判定の一覧テスト。名前の判定を消した子チケットは、同じコミットで一覧から行を消す。
- `PR67` → `PR70`: 網羅済みの `match` のタグの事実（`TSUZURI_TAG_FACTS=proven`）。`PR70` の Phase 2 の受け入れ条件は、この事実と合わせて測る。
- `PR69` → `PR72`: 自己末尾呼び出しの計画（`src/self_tail.rs`）。`PR72` は、`PR69` の初期値の求め方を、呼び出し元の事実で置き換える。
- `PR70` → `PR71`: std の関数をインライン化した後の木に、融合の法則を適用する場所。`PR71` が `PR70` に求める項目は、`PR71` の着手条件にある。
- `PR70` → `PR72`: 簡約の後に残るラムダ式と内部関数の境界だけを、`PR72` が扱う。
- `PR73` → `PR70`: 特殊化の要求が拒否されたことを知る手段。簡約で要求が減ったことを、同じ手段で確かめる。

### 承認の一覧

| チケット | 承認 |
| --- | --- |
| `PX08`・`PR72` | 不要 |
| `PR67` | Phase 1（仕組みを入れる。既定は今の出力のまま）は不要。既定を `proven` にする Phase 2 は要承認（言語仕様が、網羅済みの `match` にも安全なトラップが埋め込まれると書いている） |
| `PR68` | Phase 1（`Copy` の要素のリスト）は不要。`Copy` でない要素のリストを `h :: t` で分解できるようにする Phase 2 は要承認（今は `E1012` で拒否する形を受理する言語の変更） |
| `PR69` | Phase 1〜3 は不要。関数値の仮引数を持つ自己末尾呼び出しをループにする Phase 4 と、`ref mut T`・部分スライス・`&&`・`\|\|` の Phase 5 は要承認（言語仕様が「通常の呼び出しになる」と書いている形を変え、`Drop` の時点が変わる） |
| `PR70` | Phase 1〜4 は不要（切り替え用の環境変数 `TSUZURI_SIMPLIFY` を足す）。文書に書いた保証を変える案は要承認で、計画に入れていない |
| `PR71` | Phase 1〜3 は不要。`Seq` を返す公開関数の戻り値の型を変える Phase 4 は要承認 |
| `PR73` | 不要（`check --report specialization` を足す。新しい警告コードは足さない） |

この表は、子チケットの決定事項の要約です。食い違うときは、子チケットが優先します。

## 設計

### レーン構成とコミット計画（G70）

- 1 本の直列レーンを、1 つのウォームワークツリーで進めます。1 チケット 1 コミットにし、各コミットで子チケットを `_perfs/_completed/` へ移します。`PR70`・`PR71` は Phase ごとにコミットし、最後の Phase のコミットで移します。
- 1 本目のトレイン: `PX08` → `PR67` → `PR68` → `PR69` → `PR73`。小さく、互いに独立で、単独で効果があります。
- 2 本目のトレイン: `PR70`。Phase ごとに PR を分けてよい（XL のチケットの運用。`_features/README.md` の運用ルール）。
- 3 本目のトレイン: `PR72` → `PR71` → `PW07` の締めくくり。
- `docs/language.md`・`docs/architecture.md` の再合成、`docs/benchmarks.md`・`_perfs/README.md` の更新は、各トレインの最後のコミットにまとめます。
- マージは `gh pr merge <PR> --rebase`（または `--merge`）にして、子チケットのコミットを 1 つずつ `git bisect`・`git revert` できるようにします。

### コミット順の理由（D3）

- `PX08` が先頭なのは、各チケットの before／after を同じランナーで取り、名前の判定の一覧を先に固定するためです。
- `PR67`・`PR68`・`PR69`・`PR73` は、`PR70` より前に置きます。小さい変更で先に効果を得るためと、`PR70` の入力（`match` の形）を先に決めるためです。
- `PR70` → `PR72` → `PR71` の順は、依存の順です。`PR72` は簡約の後に残る境界だけを扱い、`PR71` は簡約と事実の受け渡しの上に融合の法則を置きます。

### 締めくくりの判定

- `PX08` の一覧に残った名前の判定を数え、消した行と、理由つきで残した行を完了の記録に書きます。
- D7 の 3 つの対（`{ s with … }` の連鎖、二分探索の再帰、相互末尾再帰の状態機械）を測り直し、差が残っていれば、原因を調べて起票します。
- 要承認の Phase（`PR67` の Phase 2、`PR68` の Phase 2、`PR69` の Phase 4・5、`PR71` の Phase 4）のうち、承認を得ていないものを一覧にし、それぞれの前後の計測値を添えて判断を仰ぎます。

## 実装手順

1. トレインのブランチを最新の `origin/main` から作り、同じ計測機で before を取る: `node benchmarks/run-algorithm.mjs target/release/tsuzuri --metrics target/perf/PW07-before`、`node benchmarks/run-apps.mjs target/release/tsuzuri --metrics target/perf/PW07-before`、`node benchmarks/run-build.mjs target/release/tsuzuri --out target/perf/PW07-before/build`（このランナーは `--metrics` ではなく `--out` を取る）。コンパイラを `target/perf/PW07-compiler/tsuzuri` に保存する。
2. 1 本目のトレイン（`PX08`・`PR67`・`PR68`・`PR69`・`PR73`）を実装する。各コミットで、そのチケットの T0・T1 のテストを通す。`PX08` のコミットの後に、`node benchmarks/run-styles.mjs target/release/tsuzuri --metrics target/perf/PW07-before` を取る。
3. 1 本目のトレインの T2 を通す: `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`node scripts/slot.mjs -- cargo nextest run --locked --workspace`、`node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs`、`node scripts/check-pr-ready.mjs`。PR を作り、レビューの後に CI を回してマージする。
4. 2 本目のトレイン（`PR70`）を Phase ごとに実装し、同じ T2 を通す。Phase 1 の後に `run-styles.mjs` を測り、S4 を判定する。
5. 3 本目のトレイン（`PR72`・`PR71`）を実装し、同じ T2 を通す。
6. release のビルドで、同じ計測機・9 サンプルの after を `target/perf/PW07-after` に取る（`run-styles.mjs`、`run-algorithm.mjs`、`run-apps.mjs`、`run-build.mjs`）。
7. `docs/benchmarks.md`・`_perfs/README.md` を更新し、このチケットに完了の記録を書いて `_perfs/_completed/` へ移す。
8. `Tsuzuri-Reference` の該当ページ（子チケットが挙げたページ）を同じ内容にし、`check-docs.mjs` で確かめる。

## テスト計画

- 各子チケットの「テスト計画」をすべて行う。
- Wave の統合の検証:
  - ワークスペース全体の Rust のテスト（`cargo nextest run --locked --workspace`）。
  - Native の `-O0`・`-O3` と、WebAssembly（`wasm32`・`wasm64`・`simd128`）。
  - std の文書のテスト（`tsuzuri test --doc std`）。`PR71` が std の定義を書き換えるためである。
  - `tests/benchmark_styles.mjs`（`PX08` が足す。書き方の対の結果が一致することと、記録の形式）。
  - 名前の判定の一覧テスト（`PX08` が足す）。
- 統合したトレインのブランチで、ワークスペース全体のテストを 1 回通し、独立したレビューを受ける。`PR70`・`PR71` は規模が大きいので、チケットごとに独立したレビューを付ける。

## ドキュメント

- 各子チケットが変える章の原稿（`docs/architecture/*.md`・`docs/language/*.md`）を、各トレインの最後のコミットで `docs/architecture.md`・`docs/language.md` へ再合成する（`node scripts/gen-docs.mjs`）。
- 書き方の対の結果を、[docs/benchmarks.md](../docs/benchmarks.md) の新しい節に記録する（記録の規約 1・2）。多言語の公開の表（`benchmarks/results.md`・`benchmarks/results.html`）には足さない（`PX08` の決定）。
- [_perfs/README.md](README.md) の表と、Wave 7 の実測の要約を更新する。
- `Tsuzuri-Reference` を同じ内容にする。

## 受け入れ条件

- [x] 子チケット 8 件が完了し、それぞれの受け入れ条件（または残差内訳記録）を満たして `_perfs/_completed/` にある（Train 1 PR `#347`、Train 2 PR `#348`、Train 3）。
- [x] `target/perf/PW07-after`（9 サンプル、`build-lazy-fusion` 含む。プレビュー木 `dirty: true`）の `run-styles.mjs` を記録済。`reduce`/`dot`/`build`/`filter-build`/`scan`/`count`/`grid`/`option-chain`/`state-builder`/`closures`/`dispatch`/`budget-{last,deep}` はすべて `-O3` 比 `0.86`〜`1.12`。残差（`> 1.15`）の内訳を `docs/benchmarks.md` に記録: `max/map-max` `2.67`（0 frees、`Array.max` 内 `Maybe` 分岐）、`list-reduce/pipeline` `2.10` / `list-map/map-fold` `1.46` / `list-map/mapi-fold` `5.33`（Step 13 S8/D9/A31 組み込み維持）、`seq/seq-map-filter` `22.14`（解放 `2,000,003 → 3` 回定数化）。
- [x] 所有リストを `v :: rest` で分解する再帰の命令数が要素数に比例する（`PR68`）。
- [x] `PR69` Phase 4 完了（`reduce/user-fold-rec` が `-O0` で完走、比 `2.50`）。`list-scaling (N=1M)/ref-pattern` は `ListTail` ビューが PR69 規則 6 対象外のため `stack overflow` のまま残ることを記録。
- [x] `PX08` の一覧テストで、`PR70`・`PR71` が置き換えた名前の判定の行が消え、`String.split` 等の残置理由が記録されている（`Seq` 内部 builtin を台帳追加）。
- [ ] 手続型の `Tsuzuri`（`benchmarks/algorithm` と `benchmarks/run-apps.mjs`）に有意な退行はなく（`filter_pipeline` 確保 `1 → 0`、`apps` 計測は `TSUZURI_CLANG=/usr/bin/clang`。[GA61](../../_features/_completed/GA61-run-apps-strict-float-ir-llvm23-vector-fdiv.md)）、`synthetic/200` `-O3` wall time は `+4.1%`（S6 上限 `+5%` 内、`executable_bytes` `-12.7%`）。一方、`-O0` wall time は `+7.9%`（`459.788 → 496.041 ms`、`cpu_time` `+2.8%`、実サンプル 8 種目は `0.37×〜1.006×`）のため未達（`PR71` と同じく明示の例外承認待ち／記録済）。
- [x] 標準ライブラリの公開 API の署名と引数の順序は、承認済の `PR71` Phase 4 案 C（8 コレクションの `iter` 戻り値変更＋`Seq.of_iter` 追加）を除き不変（`tests/std_argument_order.rs` 通過、`check-cli-docs.mjs --reference-dir` `1930 public functions in 74 modules` 通過）。
- [ ] T2 の検証、`node scripts/check-pr-ready.mjs`、CI 実行（`ci.yml` + `ci:targets` + `ci:windows`）。ローカル T2 と `check-pr-ready.mjs` を実施、CI は Train 3 PR で確認。macOS Python 3.9 環境の `cpu_kernels.mjs` は [GA60](../../_features/_completed/GA60-generate-checksum-python39-write-text-newline.md) 起票済、macOS 非対話シェルの `debugger.mjs` `lldb` タイムアウトは Linux CI で確認。
- [x] 公開文書（`docs/language.md`・`docs/architecture.md`・`docs/benchmarks.md`・`_perfs/README.md`・`Tsuzuri-Reference`）が同期済（`check-docs.mjs` 13 ページ通過、`check-cli-docs.mjs --reference-dir` 4 checks 0 failed）。

## 落とし穴

- **RSS の比較**: macOS では、`Vec` を再確保で大きく伸ばして捨てる処理をくり返すと、書き方によらず最大 RSS が回数に比例して増えます（[GA28](../_features/_completed/GA28-macos-realloc-doubling-retains-freed-large-blocks.md)）。書き方の対の RSS は、くり返しの回数をそろえて比べます。
- **ビルド構成の取り違え**: 小さいプログラムでも、std を含む IR は 192 KiB を超え、既定の `-O3` は自動で ThinLTO になります。IR を差し替える実験は、構成ごとに `TSUZURI_CACHE_DIR` を分け、`clang` という名前のラッパーを使います（PW06 の「落とし穴」）。
- **名前の判定を消す順序**: 汎用の変換が同じか、より良い IR を出すことを、既存のテストとベンチマークで確かめてから消します。先に消すと、手続型の書き方と既存の速い経路が遅くなります。
- **`-O0` のビルド時間**: 簡約と融合を `-O0` でも走らせると、`-O0` のビルドが遅くなります。`PR70` の Phase 4 が、走らせる変換とビルド時間の上限を決めます。
- **共有ホットスポットの途中の編集**: 子チケットのコミットでは、章の原稿とソースだけを変えます。`docs/language.md`・`docs/architecture.md`・`docs/benchmarks.md`・`_perfs/README.md` は、各トレインの最後のコミットで 1 回だけ更新します。

## 対象外

- 型付き AST と LLVM IR の間に、新しい中間表現を足すこと。性能改善計画の B-05（独自 MIR と libLLVM の同梱）は見送り済みで、この Wave も変えない。`PR70` は、既存の型付き AST を、PM29 と同じ層で書き換える（D6）。
- 新しい言語構文の追加と、所有権・借用の規則の変更。
- 標準コレクション（`HashMap`・`PriorityQueue`・`Map`・`Set`）の個別の実装の改善。
- 自動の並列化と、SIMD 化の保証。
- 機能チケットの不具合（GA27〜GA35）の修正。Wave 8（[PW08](_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md)）で行う。

## 決定事項

- **D1**（委任で決定）: この Wave は、名前と構文の形による分岐を、汎用の仕組みで置き換えることを扱う。特定の関数やベンチマークだけが速くなる変更は入れない。依頼の条件（特定の関数やモジュール、制御構文だけが速くなるのではなく、言語の処理全体として速くなる改修）に合わせる。
- **D2**（委任で決定）: 親チケットと子チケットは、[PW06](_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) に強く依存させる。`_perfs/README.md` の Wave の順序の規則どおりである。Wave 6 と同じファイルを変えるうえ、`PR68` は `PR62` の解放計画を、`PR69` は `PR63` の Phase 3 と `PR65` の後のジャンプの出力を前提にする。
- **D3**（委任で決定）: コミット順は `PX08` → `PR67` → `PR68` → `PR69` → `PR73` → `PR70` → `PR72` → `PR71` にする。Wave の中の順序は、子チケットの弱い依存で表す。`PR71`・`PR72` は `PR70` に強く依存する。
- **D4**（委任で決定）: トレインは 3 本に分ける。規模 XL の `PR70`・`PR71` が CI で失敗しても、小さく効果のある 1 本目の着地を妨げないためである。
- **D5**（委任で決定）: before は、着手時の `main` のコンパイラで取り直す。起票時の値は作業ディレクトリのプログラムで測ったもので、`PX08` のランナーの値と条件が同じとは限らない。
- **D6**（委任で決定）: `PR70` は新しい中間表現を足さない。既存の型付き AST の書き換えにとどめ、LLVM をそのまま使う。B-05 の見送りと、PW06 の「対象外」の判断を変えない。
- **D7**（委任で決定）: `{ s with … }` の連鎖、二分探索の再帰、相互末尾再帰の状態機械の差は、原因を確かめていないので、子チケットにしない。`PX08` が対を記録し、Wave の締めくくりで測り直して、起票するかを決める。
- **D8**（委任で決定）: `String.split` のゼロコピーの走査の一般化は、この Wave に入れない。文字列の反復の API の設計を伴い、`PR71` の規模をさらに大きくするためである。`PX08` の一覧には、理由つきで残す。
- **D9**（委任で決定）: Wave の受け入れ条件の比は 1.15 にする。起票時に `match` を直接書いた形が 1.12 で、これを同等とみなせる上限に置く。子チケットがより厳しい値を決めた対は、子チケットの値を使う。
