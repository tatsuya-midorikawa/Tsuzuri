# PR70: 型付き AST の上の汎用の簡約（既知の関数とラムダ式のインライン化、既知の関数値の伝播、既知コンストラクタの `match` の除去）を足し、名前で認識する経路を順に置き換える

| 項目 | 内容 |
| --- | --- |
| ID | PR70 |
| 分類 | 実行速度（型付き AST の書き換え。Wave 7 の子チケットで、`PR71`・`PR72` の前提になる） |
| 優先度 | P0（関数値を返す・受け取る・合成する書き方が、コンパイラの認識から外れると 1.5〜14 倍の命令数になる。自作の State ビルダーの計算式は 14.4 倍で、1 要素ごとに 4 回の確保が残る） |
| 規模 | XL（Phase 1〜4 に分け、Phase ごとに計測して着地する） |
| 依存 | [PW06](PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md), ([PX08](PX08-paired-style-benchmarks-and-special-case-ledger-test.md)), ([PR67](PR67-exhaustive-match-unreachable-default-and-tag-range.md)), ([PR69](PR69-self-tail-loop-normalization-before-analyses.md)) |
| 後続 | [PR71](../PR71-single-law-stream-fusion-and-state-machine-seq.md), [PR72](../PR72-facts-across-lambda-and-internal-function-boundaries.md), [PW07](../PW07-wave7-general-mechanisms-for-functional-style-parity.md) |
| 関連 | [PM29](PM29-non-escaping-ce-thunk-and-small-buffer-stack-promotion.md)（std の `Maybe`・`Result` の計算式を、同じ層で `match` へ書き換える前例）, [PR03](PR03-zero-cost-abstractions.md)（D3: 型付き IR での標準ビルダーの展開。取り下げと再開の条件）, [PR55](PR55-generic-pipeline-callback-specialization-and-uncurried-apply.md)（コールバックの特殊化）, [PR27](PR27-higher-order-builtin-direct-call-and-stack-env.md)・[PR39](PR39-native-alloc-noalias-literal-concat-fold-and-fold-direct-call.md)・[PR43](PR43-direct-array-map-lowering-and-effect-proven-fold-fusion.md)・[PR52](PR52-three-stage-array-pipeline-fusion.md)（名前で認識する直接のループと融合）, [PR65](PR65-consuming-call-at-last-use-of-closure-values.md), [PR66](PR66-io-direct-run-workers-and-tail-loops.md), [PR73](PR73-per-function-specialization-budget-and-refusal-report.md), [B12](../../_features/_completed/B12-io-builder-mutable-loops.md)（`IO { }` の直接のサンク）, [F18](../../_features/_completed/F18-inline-and-cold-attributes.md)（`@inline`）, [GA29](../../_features/_completed/GA29-let-bound-lambda-as-callback-fails-with-e1003.md)（型注釈のない `let` のラムダ式をコールバックに渡すと `E1003` になる不具合。`callback_adapter` を変える。計測のプログラムは型注釈で避けている） |
| 親 | [PW07](../PW07-wave7-general-mechanisms-for-functional-style-parity.md) |
| 状態 | done |
| 起票 | 2026-12-17（関数型と手続型の書き方の対を測った調査に基づく起票。HEAD `83f62df9`、コンパイラ `tsuzuri 2026.12.14+stable.1`。独立レビューは未実施） |
| 承認 | 不要（Phase 1〜4。型検査・所有権検査・効果の検査の後に、意味を変えずに木を書き換える内部最適化である。新しい中間表現は足さない。切り替え用の環境変数 `TSUZURI_SIMPLIFY` を足すので、判断を D1〜D12 に記録する）。文書に書いた保証を変える案（`@inline(always)` を `-O0` でも効く保証にする、など）は要承認で、このチケットの計画に入れない（D11） |
| 改善する劣位 | 型付き AST の上には、汎用の最適化の段がない。既知の関数とラムダ式のインライン化、既知の関数値の伝播、コンストラクタが分かっている `match` の除去は LLVM に任せている。LLVM がこれらを見るのは、クロージャ・共用体の値・集約値の ABI が出力された後である。そのため、速くしたい形ごとに、std の名前か構文の形で認識する経路を足してきた（「現状と計測」の一覧）。認識から外れた書き方は、遅い汎用の経路になる |
| 手本にする既存実装 | `src/llvm_ce_inline.rs` の全体（型検査と所有権検査の後の `CheckedModule` を複製して木を書き換える。新しいローカル id の採番、スパンの保持、捕捉の扱い）、`src/call_specialization.rs:786-833`（`as_saturated_direct_call`。呼び出し・連鎖した部分適用・パイプを、論理的な引数の順と評価の順にそろえる）、`src/llvm.rs:7354-7400`（本体のノード数で大きさを測る前例） |
| 主な影響ファイル | `src/llvm_simplify.rs`, `src/llvm.rs`, `src/llvm_ce_inline.rs`, `src/llvm_io_direct.rs`, `src/call_specialization.rs`, `src/driver.rs`, `src/cache.rs`, `src/main.rs`, `tests/simplify.rs`, `tests/suite_codegen.rs`, `tests/features.mjs`, `tests/fixtures/simplify/Main.tz`, `tests/call_specialization.rs`, `tests/computations.rs`, `tests/effects_alloc.rs`, `tests/std_name_ledger.rs`, `README.md`, `docs/architecture/01-overview-and-principles.md`, `docs/architecture/04-ownership-and-lowering.md`, `docs/language/01-overview-and-declarations.md` |
| 計測対象 | `node benchmarks/run-styles.mjs`（[PX08](PX08-paired-style-benchmarks-and-special-case-ledger-test.md)。書き方の対の 1 要素あたりの実行命令数、`-O0` の値）、`benchmarks/run-computations.mjs`（std と自作のビルダー）、`benchmarks/run-algorithm.mjs`（`tsuzuri`・`tsuzuri_fp`）、`benchmarks/run-apps.mjs`、`benchmarks/run-build.mjs`（ビルド時間）、実行ファイルの `__text` の大きさ、`tsuzuri check --report specialization`（[PR73](PR73-per-function-specialization-budget-and-refusal-report.md)。特殊化の要求の件数） |

## 実装者向け早見

- 足すのは、`src/llvm_simplify.rs` の 1 つの段です。コード生成の入口で、`ce_inline::inline_std_sync_ces`（`src/llvm.rs:2827`・`5383`）の直後に走り、`CheckedModule` を複製して関数の本体（`TypedExpr`）を書き換えます。
- **新しい中間表現とデータ構造は足しません**。書き換えるのは既存の `TypedExpr` の木で、置き場所も書き方も `src/llvm_ce_inline.rs`（PM29）と同じです。LLVM はそのまま使います（D1）。
- Phase は 4 つです。
  1. **Phase 1**: 既知の関数値の伝播、ラムダ式と「関数値を受け取る・返す関数」のインライン化、捕捉を埋め込んだラムダ式、後片付け（規則 A〜F）。
  2. **Phase 2**: 既知コンストラクタの `match` の除去と、`match` の `match`（規則 G・H）。
  3. **Phase 3**: 名前で認識する経路を、1 つずつ比べて外す。
  4. **Phase 4**: `-O0` で走らせる範囲を決める。Phase 1〜3 は `-O1`〜`-O3` のビルドだけで走ります。
- 規則が当てはまらない式は、元の形のまま残します。どの規則も、上限を超えたらその関数の書き換えをそこで止めます。エラーにはしません。
- `-g`、`--coverage`、`--overflow-report` のビルドでは走りません。`--trap-info` のビルドでは、std の関数をインライン化しません（D7・D8）。
- **最初に読む**: `src/llvm_ce_inline.rs` の全体、`src/check.rs:3682-3696`・`3724-3747`・`3807-3827`・`3968-4103`・`4155-4161`、`src/call_specialization.rs:311-340`・`756-833`、`src/closures.rs:541-606`・`1087-1137`、`src/last_use.rs:11-96`・`563-572`・`887-924`、`src/llvm/emitter_expr.rs:181-218`、`src/llvm_traps.rs:11-26`。

## 目的

1. 関数値を作ってすぐ使う書き方（返したクロージャの適用、`let` に束縛したコールバック、`f >> g`、規約のアダプタ、自作のビルダーの計算式）から、クロージャの確保と間接呼び出しをなくす。対象は名前ではなく、木の形で決める。
2. コンストラクタが分かっている `match` を、選ばれる腕の本体に置き換える。`Maybe.bind` の連鎖と自作の `obind` が、`match` を手で入れ子にした形と同じ木になる。
3. 名前で認識する経路のうち、汎用の規則で同じ結果が出るものを外す。
4. 手続型の書き方のプログラムを遅くしない。ビルド時間と成果物のサイズを、停止条件の範囲に収める。

## 着手条件と停止条件

### 着手条件

- [PW06](PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) が `done` であること。Wave 6 の解析（解放計画、格納場所の引き継ぎ）は関数の出力の中で走るので、簡約の後の本体を読みます。
- [PX08](PX08-paired-style-benchmarks-and-special-case-ledger-test.md) のランナーで、before を `target/perf/PR70-before` に取ってあること。PX08 が未完了のときは、「現状と計測」のプログラムを `target/scratch/PR70/` に書いて測る。
- Phase 2 は、[PR67](PR67-exhaustive-match-unreachable-default-and-tag-range.md) の後に測る（`match` の既定の分岐の差を、この Phase の効果と取り違えないため）。

### 停止条件

- **S1**: 観測できる意味が変わる場合。評価順序、トラップの種類と順序、解放の回数と順序、`--allocator counting` の `allocs - frees`、出力のどれかが、`TSUZURI_SIMPLIFY=off` と違えば、原因の規則を特定し、条件を狭める。狭めても直らなければ、その規則を外して報告する。
- **S2**: `TSUZURI_SIMPLIFY=off` の出力 IR が、変更前のコンパイラの出力とバイト一致しない場合。
- **S3**: `benchmarks/run-build.mjs` の合成 200 モジュールの `build` が、同じ計測機の 9 サンプルの中央値で、`O3` は 3%、`O0` は 2%（Phase 4 だけ）を超えて遅くなる場合。上限（「設計」の表）を半分にして測り直す。それでも超えれば、その Phase を既定にしない。
- **S4**: `benchmarks/algorithm` の 6 つの実行ファイルのいずれかで `__text` が 5% を超えて増える場合、または命令型の `tsuzuri`・`benchmarks/run-apps.mjs` の 11 種目のいずれかが 2% を超えて遅くなる場合。
- **S5**: Phase 1 の後に、受け入れ条件の対の比が縮まらない場合。[PW07](../PW07-wave7-general-mechanisms-for-functional-style-parity.md) の S4 に従い、結果をこのチケットに記録して判断を仰ぐ。`PR71`・`PR72` へ進まない。
- **S6**: 捕捉を埋め込んだラムダ式（規則 E）で関数を足したことが原因で、関数 id を鍵にする表の不整合が見つかった場合。規則 E を外し、`let` 束縛のコールバックと `>>` のパイプラインの対を対象外にして報告する。

## 現状と計測

### コンパイルの経路（HEAD `83f62df9`）

1. `check::check_modules_collect`（`src/check.rs:5984`）が、型検査の後に次の順で進めます。知識グラフの取り込み（`:9624-9636`）、単相化 `polymorph::specialize_saving`（`:9652`）、ラムダ式の持ち上げ `closures::lower_saving`（`:9680`）、所有権検査 `ownership::check_all_with_facts`（`:9695`）、純粋性・契約の検査（`:9701-9713`）、効果の属性の検査（`@no_alloc` など。`effects::validate_trusted`、`:9716-9756`）。警告は、この関数の中で `module.warnings` に入ります。
2. コード生成の入口（`emit_program_tracked_with_reachability`、`src/llvm.rs:2817`。区画ごとに出力する経路は `emit_program_sections_direct`、`:5371`）が、最初に `ce_inline::inline_std_sync_ces(module)` を呼びます（`:2827`・`:5383`）。この関数は `Cow` を返し、書き換えたときだけモジュールを複製します。
3. `emit_program_in_sections`（`:3321`）が、到達可能性、名前、`Specializations::new(module)`（`:3612`）を、書き換えの後のモジュールで計算します。
4. 関数ごとの出力（`FunctionEmitter::emit`、`src/llvm/emitter_expr.rs:181-218`）が、`mutated_locals`、`single_use_locals`、`LastUses::analyze`、`escape::addressed_locals`・`staying_locals_in`、`ranges::analyze` を、その関数の本体でその場で計算します。

所有権検査より後で使う表は、どれも出力するモジュールで作り直されます。`llvm_ce_inline.rs` が所有権検査の後に木を書き換えられるのは、このためです。`check`・LSP・知識グラフは、手順 1 の結果を読むので、手順 2 以降の書き換えを見ません。

### 型付き AST

- 式は `TypedExpr { kind, ty, span }`（`src/check.rs:3692-3696`）、種類は `TypedExprKind`（`:3968-4103`）です。子の列挙は `children`（`:4371`）、子の書き換えは `try_for_each_child_mut`（`:4615`）です。
- ローカルは `Local { id, ty, name, mutable, span, provenance }`（`:3682-3689`）です。束縛する場所は、`Block` の束縛、`ForRange` の `local`、`ForEach` の `owner`・`local`、`Match` の `local`、`PatternStep::Bind`、`PatternAlternative` の `bindings` です（`llvm_ce_inline.rs:991-1083` の `remap_expr` が扱う 4 種類の式と同じ）。
- 持ち上げの後、ラムダ式は `module == "$lambda"` の `CheckedFunction` になり、仮引数の先頭 `capture_count` 個が捕捉です（`src/closures.rs:1087-1121`）。式は `Closure(id, 捕捉の式)` になります。捕捉の式は、値の捕捉なら `Local(x)` です（`capture_argument`、`:541-606`）。
- 呼び出しは `Call(呼び先, 引数)` で、引数が仮引数より少なければ部分適用、`Call(Call(f, a), b)` は連鎖した適用です。`x |> f a` は `Binary(Pipe, x, Call(f, [a]))` のまま残ります。
- 関数型の値は、型の上では解放が要ります（`Type::needs_drop`、`src/check.rs:806-816`）。複写はできます（`is_copy`、`:768-803`）。

### 名前と形で認識している経路

| 場所 | 認識するもの | 外れる書き方 |
| --- | --- | --- |
| `src/llvm_ce_inline.rs:42-73`（`std_sync_op`、PM29） | std の `Maybe`・`Result` のビルダーの操作 | 自作のビルダー |
| `src/computation.rs:550-558`・`663-683`（`io_direct_thunk`、B12） | std の `IO { }` | 自作のビルダー |
| `src/llvm_escape.rs:18-66`（`is_std_array_fold`・`is_std_array_map`・`is_std_array_filter`。PR39・PR43・PR52） | std の `Array` の関数名 | 自作の高階関数、`List`・`Iter` |
| `src/call_specialization.rs:483-511`（高階の組み込みの一覧、PR27） | 一覧にある組み込み | 一覧にない関数 |
| `src/call_specialization.rs:311-340`（`target`、PR55） | 不変の `let` に束縛した既知の関数値、ユーザー関数、クロージャのリテラル、名前つきの関数の部分適用 | ブロックで包んだ関数値（`f >> g`、規約のアダプタ）、`if`・`match` で選んだクロージャ、クロージャが捕捉したクロージャ、タプルと共用体の中のコールバック |
| `src/parser.rs:6085-6141`（`composition`） | `f >> g` を `{ let $compose.left = f; let $compose.right = g; \value -> … }` に展開する | 上の `target` がブロックを見ない |
| `src/check/checker_expr.rs:10041-10194`（`callback_adapter`） | 規約の違うコールバックを `{ let $convention.N = 値; \引数 -> $convention.N …}` で包む（名前つきの関数だけは、捕捉のないラムダ式にする。`:10113-10165`） | 上の `target` がブロックを見ない |
| [PR66](PR66-io-direct-run-workers-and-tail-loops.md)（未着手） | std の `IO.run (f 引数)` | 自作の同じ形 |

### 計測

計測の条件: 2026-12-17、Apple M1 Max、macOS（Darwin 27.2.0）、`target/release/tsuzuri`（`tsuzuri 2026.12.14+stable.1`、HEAD `83f62df9`）、Apple clang 21.0.0、既定の `-O3 --no-kg`（自動 ThinLTO）。各プログラムは 100 万要素の `[i64]` に 1 つの処理を 10 回かけます。値は、`/usr/bin/time -l` の実行命令数から準備だけの実行の値を引き、走査した要素数で割ったものです。各 1 回の実行です。「起票時の計測」は [PW07](../PW07-wave7-general-mechanisms-for-functional-style-parity.md) の表の比、「再計測」はこのチケットのために同じプログラムを測り直した値です（負荷平均 100〜200）。

| 書き方 | 起票時の計測（比） | 再計測（1 要素あたりの命令数） | `-O0`（同） |
| --- | ---: | --- | --- |
| 手続型のループ（状態を 2 つ持つ） | 1.00 | 6.95 | 21.5 |
| 状態を引数で渡す関数を `Array.fold` で呼ぶ | 1.00 | 7.00 | 35.6 |
| 自作の State ビルダーの計算式（`Bind m next = \s -> …`） | 14.4 | 101.0（14.5 倍）。`--lto full` は 45.1（6.5 倍） | 773.1（36 倍） |
| 融合されるパイプライン（ラムダ式を直接書く） | 1.00 | 6.95（同じプログラムの手続型のループは 6.92） | 33.4（手続型は 13.0） |
| 同じパイプラインで、コールバックを `let` に束縛 | 1.91 | 13.66（1.97 倍）。RSS +10 MiB | 137.6 |
| 同じパイプラインで、名前つきの関数と `triple >> inc` | 2.34 | 16.56（2.39 倍） | 151.0 |
| 手続型の 2 段の条件 | 1.00 | 7.93 | 14.6 |
| `match` を手で入れ子にする | 1.12 | 8.82 | 76.9 |
| `step1 v |> Maybe.bind step2 |> Maybe.or 0` | 2.05 | 16.20 | 112.6 |
| std の `Maybe { }` の計算式 | 2.17 | 17.16 | 110.4 |
| 同じ本体の自作のビルダー `Opt { }` | 1.50 | 12.11 | 141.3 |
| 自作の共用体と `obind`・`oor` | 2.04 | 16.17 | 112.8 |

出力 IR の確認:

- **State ビルダー**: `st_step v` は `State.Bind get (\s -> …)` の部分適用を返し、呼び出し側がすぐ `s` に適用します。出力 IR では、1 要素につき `@tz.alloc` が 3 か所（`st_step` の部分適用の環境、継続のラムダ式の中の 2 つの環境）、記述子を通す間接呼び出しが 7 か所（畳み込みのラムダ式に 1、2 つの `State.Bind.$mono` に 3 ずつ）あります。`--allocator counting` では 1 要素あたり 4 回の確保でした（IR の 3 か所より 1 回多い。残りの 1 回の出どころは調べていません）。単一モジュールの IR（`--emit llvm`、アロケータは system）を `clang -O3` にかけると、ループは状態を引数で渡す形と同じになります。既定のビルドと `--lto full` では残り、実行ファイルに `tz.apply.State.Bind.…` が間接呼び出しを持ったまま残ります。LLVM が消せるかどうかが、ビルドの構成で変わります。
- **`Maybe.bind` の連鎖**: `-O3` の後も、ループの中で共用体の値を `phi %"tz.union.Maybe.Maybe[i64]"` に組み立て、直後に `switch i8`（既定先はトラップ）で分解します。
- **`let` に束縛したコールバック**: `Array.filter keep` は特殊化ワーカーになりますが、`Array.map scale` は規約のアダプタのブロックになり、アダプタの環境を `@tz.alloc` で確保して、汎用の `Array.mapr.$mono` を呼びます。融合は起きず、中間の配列が 2 つできます。`triple >> inc` も同じで、2 つの関数値を持つ環境を確保します。
- **簡約の後の形を手で書いた版**: コールバックの本体を、パイプラインが受け取るラムダ式の中に `let v = p` として書き、`triple >> inc` を `\v -> inc (triple v)` と書くと、1 要素あたり 6.98 と 6.94 命令（手続型は 6.94）で、中間の配列もできませんでした。今の融合と特殊化は、この形なら働きます。

測っていないこと: 簡約を実装した後の値、WebAssembly の実行命令数、ビルド時間への影響、`Result` の計算式と `IO` の対。

## 変えてはいけない意味

1. **評価順序**: 引数は今と同じ順に、1 回ずつ評価する。パイプは左辺が先である（PR55 の D1。パイプの最適化を AST の並べ替えにしない）。関数値を返す関数の本体は、後続の引数より先に評価する。
2. **トラップ**: 種類と順序を変えない。確保がなくなることで、確保の失敗のトラップが起きなくなる場合だけは、今の最適化（PR55 のスタック上の環境）と同じ扱いにする。
3. **解放**: 回数と順序を変えない。呼び出し先へムーブした引数は、呼び出し先が解放していた時点（呼び出しの終わり）で解放する。呼び出し側が貸した一時値は、その後に解放する。
4. **借用**: 書き換えは、借用検査を通ったプログラムにだけ行う。規則は、新しい読み書きを足さない。読む時点を動かすのは、不変で書き換えられない値だけである（「設計」の「借用の検査をやり直さない理由」）。
5. **効果と診断**: `@no_alloc` などの効果の検査と警告は、簡約の前に終わっている。簡約は確保・トラップ・外部呼び出しを足さない。
6. **`--trap-info` の位置**: std の関数の中のトラップは、利用者の呼び出し箇所で報告される（`src/llvm_traps.rs:11-26` の `inherited`）。この報告を変えない。
7. **`@inline(never)`**: 付いた関数はインライン化しない。`@cold`、`@cpu` の関数もインライン化しない。
8. **決定性**: 新しいローカル id と関数 id は、関数 id の順、式の評価の順に採番する。`HashMap` の反復順を使わない。
9. Native と WebAssembly（`wasm32`・`wasm64`）、fast バックエンド、分割コード生成で同じ結果にする。

## 仕様

### 用語

- **原子式**: リテラル（整数・浮動小数点・`bool`・`unit`）と、不変で書き換えられないローカルの `Local(x)`。型が解放を必要としない（`!needs_drop`）ものに限る。「書き換えられない」は、`llvm_ce_inline.rs:1150-1181` の `collect_mutated_locals` の集合に入らないことである。
- **既知の関数値** `Known { function, bound }`: 呼ぶ関数の id と、先頭から束縛済みの引数の列。`bound` の各要素は、原子式か、既知の関数値である。次の式から作る。
  - `Function(User(f))`: `bound` は空。
  - `Closure(f, 捕捉)`: 捕捉の式が、原子式か既知の関数値になるもの。
  - `Call(Function(User(f)), 引数)` で、引数が仮引数より少ないもの（部分適用）。
  - 環境（下の規則 A）に既知の関数値として載っているローカルの `Local(x)`。
  - 外側の `Dereference`・`Borrow(_, false)`・`BorrowOperand`・`ReferenceOperand` と、`call_specialization::transparent` が外すもの（規約の同じ `Cast`、恒等関数）は、外して見る。
  - 条件: `f` が `is_once`・`owned_captures` でない。束縛する仮引数は不変で、型が `!needs_drop` か関数型である。値を束縛する式が原子式でないときは、その位置に新しい不変の `let` を足して束縛する（評価の位置を変えない）。型が解放を必要とする値を束縛する関数値は、既知の関数値にしない。
- **実体化**: 既知の関数値を、元と同じ形の式（`Function`・`Closure`・部分適用の `Call`）に戻すこと。元の式が共有参照なら、`BorrowOperand` で包んで同じ型にする。

### Phase 1: 規則 A〜F

**規則 A（記録）**: `Block` の不変の束縛 `let x = e` で、`x` が書き換えられず、`e` が既知の関数値になるとき、環境に `x ↦ Known` を載せる。束縛は残す。

レコードとタプルのリテラルを束縛したローカル `x`（可変でもよい）は、関数型のフィールドの経路 `q` ごとに `(x, q) ↦ Known` を載せる。`Field(…Local(x)…)` の読み出しが `q` に当たれば、既知の関数値として扱う。関数の簡約が終わった時点で、できあがった本体に次のどれかが残っていれば、その関数の書き換えを捨て、フィールドの記録を使わずにその関数をやり直す（やり直しは 1 回）: `x` 全体か、`q` と前置の関係にある経路への `Assign`、`x` を根にして `q` と前置の関係にある場所の `Borrow(_, true)`、`x` 全体を値として渡す式。

**規則 B（ブロックの結果）**: `Block { 束縛; 結果 }` の結果が既知の関数値で、その葉の原子式がブロックの外でも有効なとき、ブロックの外へ既知の関数値として伝える（`f >> g` と規約のアダプタは、束縛した値がすべて既知の関数値なら、これに当たる）。葉がブロックの中のローカルを指すときは、ブロックの束縛を外側の束縛列の同じ位置へ移せる場合だけ伝える。移せるのは、位置が `let` の初期化子か、規則 C・D が束縛列を組み立てている引数・呼び先で、束縛のローカルの型がすべて `!needs_drop` のときである。

**規則 C（適用）**: 呼び出しの呼び先が既知の関数値 `K` のとき（`Call(Call(f, a), b)` の連鎖と `x |> f a` は、`as_saturated_direct_call`・`chained_closure_call` と同じ方法で、論理的な引数の列と評価の順にそろえる）:

- 束縛済みと引数の合計が、`K.function` の仮引数より少ない: 結果は、引数を足した既知の関数値である。
- 合計が仮引数の数に届く: 先頭から仮引数の数だけを使う飽和呼び出しにする。規則 D の条件を満たせばインライン化する。満たさなければ、`K` を実体化して元の形の呼び出しを残す。
- 引数が余る（関数値を返す関数を、その場で適用している）: 飽和呼び出しの結果に、残りの引数を同じ規則で適用する。結果がブロックなら、規則 B で既知の関数値を取り出す。取り出せなければ、`Call(結果, 残り)` を残す。

**規則 D（インライン化）**: 関数 `F` への飽和呼び出しを、`Block { 束縛; F の本体の複製 }` に置き換える。

- `F` の条件: 再帰しない（`escape::recursive_functions`、`src/llvm_escape.rs:578-588`）。本体が `HostCall`・`DynDispatch` でない。本体に `Return`・`Try`・`Reraise`・`RaisedException`・`RoutineGo`・`SelectWait` がない。モジュール名が `$` で始まるものは `$lambda` だけ。`origin.inline` が `Never` でなく、`origin.cold` が偽で、`origin.cpu` が 0。`contracts` が空で、`region_sources`・`region_slots`・`callback_contracts` がない。`is_once`・`owned_captures` でない。本体のノード数が上限以下。コード生成が名前で認識する std の関数でない。対象は、PX08 の台帳（`tests/std_name_ledger.rs` の `LEDGER`）の `Performance` の項目が挙げるモジュールと関数である。起票時は、`Array`・`String`・`Utf8String`・`IO`・`Domain` のモジュールの関数、`Result.get`、`Maybe`・`Result` のビルダーの操作に当たる。簡約の側は、同じ集合を 1 つの表（`EMITTER_RECOGNISED`）に持つ。`cpu_kernel`（`src/llvm.rs:2020`）が `Some` を返す関数は、表と別に、常に外す。`--trap-info` のビルドでは、トラップの位置を呼び出し元から引き継ぐ関数（`Marks::source` の `inherited` と同じ条件）でない。
- きっかけ（Phase 1）: (1) `F` が `$lambda` である（既知のクロージャの適用）。(2) 関数型の仮引数に渡す引数の少なくとも 1 つが、既知の関数値である。(3) `F` の結果が関数型で、呼び出しの結果がその場で適用されている。
- 束縛の作り方: 引数を**評価の順**に見て、仮引数ごとに、次の 1〜6 の最初に当たるものにする。
  1. 引数が既知の関数値で、仮引数が不変で、型が関数型か関数型への共有参照: 束縛を作らず、環境に `仮引数 ↦ Known` を載せる。
  2. 引数が原子式で、仮引数が不変: 束縛を作らず、本体の中の仮引数をその原子式に置き換える。
  3. 引数が `Borrow(場所, _)` で、場所がローカルを根にするフィールドだけの経路、仮引数が不変: 本体の中の仮引数を、この借用の式に置き換える。`Dereference(Borrow(場所, _))` は `場所` に簡約する。共有の借用でも排他の借用でも同じである（呼び出しの間、借用検査がほかの書き込みを禁じている）。
  4. 引数が `Borrow(場所, _)` のほかの形（添字や参照外しを含む場所、可変の仮引数）: `let p = Borrow(場所, _)` を作る。
  5. 引数が `BorrowOperand(e)`（一時値を貸す）: `let t = e` を作り、仮引数を `Borrow(Local(t), false)` に置き換える（3 と同じ簡約をする）。
  6. そのほか（値渡し）: `let p = 引数` を作る。仮引数が `mutable` なら、`p` も `mutable` にする。
- 解放の順を保つための制限: 型が解放を必要とする束縛（5 の `t`、6 の `p`）が 2 つ以上あるとき、次のどれかならインライン化しない。(a) 呼び出しがパイプの形である。(b) 6 の束縛の後に 5 の束縛がある。それ以外では、ブロックの出口の解放（束縛の逆順）が、呼び出し先の出口の解放（仮引数の逆順）と、その後の一時値の解放に一致する。
- 本体の複製: `F` の本体を複製し、本体の中で束縛されるローカルに新しい id を振る（`llvm_ce_inline.rs` の `remap_expr` と同じ。`TypedMatchArm::borrowed` の id も付け替える）。複製した本体を、深さを 1 つ増やして、もう一度簡約する。
- スパン: 複製したノードは、元のスパンを保つ。ブロックのスパンは、呼び出しの式のスパンにする。
- 仮引数が既知の関数値になったとき（1）、本体の中の使い方で扱いを分ける。適用（呼び先の位置）は規則 C で処理する。値として使う箇所（ほかの関数へ渡す、返す、格納する）は、束縛済みの引数がなければ、その箇所に実体化する。束縛済みの引数があれば、束縛列に `let p = 実体化した式` を 1 つ作り、その箇所は `Local(p)` のままにする。

**規則 E（捕捉を埋め込んだラムダ式）**: 実体化する式が `Closure(L, 捕捉)` で、捕捉の中に既知の関数値があり、`L` が規則 D の `F` の条件を満たすとき、`L` を複製した新しい `$lambda` の関数 `L'` を作る。`L'` は、既知の関数値だった捕捉の仮引数を持たず、その葉の原子式のうちローカルであるものを新しい捕捉の仮引数に持つ。本体は、環境に `元の捕捉の仮引数 ↦ Known` を載せて簡約したものである。式は `Closure(L', 残りの捕捉 ++ 葉のローカル)` にする。`L'` は `module.functions` の末尾に足し、`name` は新しい id の 10 進表記にする（`src/closures.rs:1102`）。元の `L` は残す。

**規則 F（後片付け）**:

- 使われない不変の束縛で、初期化子が原子式、既知の関数値の式、それらだけから成るレコード・タプルのリテラルであるものを消す。
- `Block { [(x, e)]; Local(x) }` で、`x` が不変なら `e` にする。束縛のない `Block` は結果にする。

**所有権の事実を保つ方法**:

- 簡約は、所有権検査の後、出力の前に走る。出力が使う表（`LastUses`、`single_use_locals`、`mutated_locals`、範囲、解放計画）は、関数ごとに、簡約の後の本体で作り直される。簡約が持ち越す表はない。
- 複製してよい式は、原子式と、既知の関数値の実体化（束縛済みの引数がないもの）だけである。どちらも解放を必要とせず、評価に作用がない。解放が要る値は、必ず 1 つの `let` に 1 回だけ束縛する。
- 同じ本体を 1 つの関数へ 2 回展開すると、`LastUses` の鍵（スパンとローカル id、パターンの束縛はスパンだけ。`src/last_use.rs:11-23`）が重なる。`LastUses` は重なった鍵を論理積でまとめる（`:563-572`・`:918-921`）ので、ムーブが複写に変わることはあっても、誤ったムーブにはならない。解放が要る値には新しい id を振るので、読み出しの鍵は重ならない。

### Phase 2: 規則 G・H

**きっかけの追加**: `F` の本体のノード数が小さい上限以下で、規則 D の条件を満たすとき、次の呼び出しもインライン化する。(4) 呼び出しが、共用体のタグを調べる `match` の対象の位置にある。(5) `F` の本体（束縛のないブロックを外したもの）が、共用体の型の仮引数を対象にする `match` で、その仮引数に渡す引数が、`Construct`、既知コンストラクタのローカル、末尾がすべて `Construct` の `if`・`match`、(4) に当たる呼び出しのどれかである。

**規則 G（既知コンストラクタ）**: `Match { local: m, value, arms }` の `value` が `Construct { case_id: c, payload }` のとき:

- 腕を順に調べる。腕は、ガードがなく、選択肢が 1 つで、段がすべて `Test(Binary(Equal, UnionTag(Local(m)), Int(k)))` の形（`src/control.rs:2256-2268` が作る形）であるものだけを扱う。`k != c` の段を持つ腕は選ばれない。段がすべて `k == c` か、段のない腕が、選ばれる腕である。どちらとも決まらない腕に当たったら、書き換えない。
- 選ばれた腕に束縛がなく、腕の本体に `Local(m)` が現れないとき: ペイロードがなければ腕の本体にする。あれば `Block { [(新しいローカル, payload)]; 腕の本体 }` にする（ペイロードの式の作用と解放を残す）。
- 選ばれた腕の束縛が、ペイロード全体 `UnionPayload { value: Local(m), case_id: c }` の 1 つだけで、腕の本体に `Local(m)` がほかに現れないとき: `Block { [(束縛のローカル, payload)]; 腕の本体 }` にする。共用体の値は作らない。
- それ以外: 選ばれた腕だけを残した `Match` にする（選ばれない腕を消す。新しい形の式は作らない）。
- `value` が、既知コンストラクタとして環境に載った不変のローカルのとき（`Construct` を束縛した不変のローカルを、規則 A と同じ形で載せる。共用体の型が `!needs_drop` のものだけ）: 選ばれた腕だけを残した `Match` にする。
- `value` が `Block { 束縛; 結果 }` で、束縛のローカルの型がすべて `!needs_drop` のとき: 束縛を `match` の外へ移してから調べる。
- 規則 F に次を足す: `Block` の最後の束縛 `(x, e)` が不変で、`x` の型が `!needs_drop`、ブロックの結果が `Match { value: Local(x), … }` で、`x` がほかに使われないとき、`value` を `e` にして束縛を消す（インライン化で `let` に束縛された対象を、`match` の対象の位置へ戻す）。

**規則 H（`match` の `match`）**: `Match` の対象が `If`・`Match` で、その末尾（腕の本体。ブロックは結果、`if` は両方の枝、`match` はすべての腕）が次の条件を満たすとき、外側の `match` を内側の各末尾へ移す。

- 末尾は、`Construct` か、そうでない式である。`Construct` でない末尾は 1 つまでとする。
- `Construct` の末尾は、規則 G で外側の腕に置き換える。`Construct` でない末尾には、外側の `match` をそのまま置く。
- 外側の腕の本体が 2 か所以上に複製されるときは、その本体のノード数が複製の上限以下であること。複製するたびに、`match` のローカルと、本体の中で束縛されるローカルに新しい id を振る。
- 末尾までの `If`・`Match`・ブロックの `ty` を、外側の `match` の型に付け替える。
- 内側の `If`・`Match` の腕で束縛されるローカル（パターンの束縛と、末尾までのブロックの束縛）の型が、すべて `!needs_drop` であること。外側の腕の本体が、内側の腕のローカルより先に解放されていた順序を変えないためである。
- 外側の `match` の腕は、規則 G が扱える形であること。

### Phase 3: 名前で認識する経路を外す

1 つずつ、次の手順で比べる。(1) 経路を止めるスイッチ（一時的な環境変数か定数）を足す。(2) 経路を止め、規則 D がインライン化の対象から外している std のモジュールと関数の一覧から該当のものを除いて、守っているテストと計測を走らせる。(3) IR が同じか良く（確保と間接呼び出しが増えない）、実行命令数が同じ計測機で 1% 以内なら、経路のコード、`EMITTER_RECOGNISED` の行、PX08 の台帳の項目を同じコミットで消す。(4) 届かなければ経路を残し、台帳の項目を理由つきの `Kept` に変える。

| 経路 | 守っているテスト | 遅くしてはいけない計測 | 起票時の見込み |
| --- | --- | --- | --- |
| std の `Maybe`・`Result` の計算式（`std_sync_op`、`src/llvm_ce_inline.rs`） | `tests/computations.rs` の `pm29_sync_maybe_result_direct_match_and_custom_shadow_safety`・`pm29_owned_captures_drop_when_ce_returns_including_skipped_continuations`、`tests/effects_alloc.rs` の `pm29_sync_maybe_result_ce_preserves_conservative_alloc_effect`、`tests/call_specialization.rs` の `standard_maybe_result_continuations_use_allocation_free_workers`・`standard_let_chain_workers_are_direct_and_allocation_free` | `benchmarks/run-computations.mjs`、`benchmarks/run-algorithm.mjs` の `dijkstra`・`deflate` の `tsuzuri_fp` | 外せる候補。規則 C・D・G が、ビルダーの `Bind`・`Return` を同じ `match` にする。所有値を捕捉した継続（PM29 が束縛を段にして解放の順を合わせている形）は、規則 D の制限で対象外になるので、同じ IR にならなければ残す |
| std の `IO { }` の直接のサンク（`io_direct_thunk`、`src/computation.rs:663`） | `tests/computations.rs` の `io_builder_mutable_loops_and_capture_safety` | – | 外さない。B12 で承認した構文の展開で、`IO { }` の中の `let mut` とループを受理する根拠である。最適化の経路ではない（D10） |
| [PR66](PR66-io-direct-run-workers-and-tail-loops.md) の `IO.run (f 引数)` | PR66 が足すテスト | `benchmarks/run-computations.mjs` の `IO` の種目 | 外せる候補。`IO.run` と `f` のインライン化（規則 D）と、レコードの関数のフィールドの既知化（規則 A）で同じ形になる。末尾の自己再帰のループ化（PR66 の Phase 2）が同じに働くことを確かめる |
| `Array.fold` 系の直接のループ（`is_std_array_fold`、`src/llvm/emitter_expr.rs:6664` の `std_array_fold_target`） | `tests/arrays.rs` の `pr39_array_fold_and_fold_owned_direct_call_zero_allocs` | PX08 の `Array.fold` の対、`benchmarks/run-apps.mjs` | このチケットでは外さない。std の `fold` の本体は `for` のループなので、規則 D で同じループになる見込みだが、融合（PR52）が同じ名前の判定で終端を見つけている。経路を止めた版の IR と命令数を測って記録し、[PR71](../PR71-single-law-stream-fusion-and-state-machine-seq.md) に渡す |
| `Array.map` 系の直接の下降と融合（`is_std_array_map`・`is_std_array_filter`、`src/llvm/emitter_expr.rs:6686`・`6708` の `std_array_map_target`・`std_array_filter_target`） | `tests/arrays.rs` の `pr43_direct_array_map_and_effect_proven_map_fold_stream_fusion`・`pr52_multi_stage_array_pipeline_fusion`・`pr52_named_function_read_callback_adapter` | PX08 の融合の対 | このチケットでは外さない。std の `map` の本体は、長さと添字のラムダ式から配列を作る `new` の式、`filter` は `Vec` に足す `while` で、ループの形が直接の下降と違う。融合を 1 つの法則に置き換える PR71 が外す。効果の解析も同じ判定を読む（`src/effects.rs:1905-1909`）ので、述語の関数は残す |
| 高階の組み込みの一覧（`src/call_specialization.rs:483-511`） | `tests/call_specialization.rs` の `higher_order_builtins_inline_direct_calls_without_closure_alloc`・`higher_order_builtins_execute_with_zero_closure_allocs_and_exact_semantics`・`objc_autorelease_pool_direct_call_drops_captures_before_pop` | – | 外さない。組み込みの本体は Tsuzuri のコードではないので、インライン化できない。一覧は、組み込みがコールバックを外へ持ち出さない事実の記述として残す |
| PR55 の `target`（`src/call_specialization.rs:311-340`） | `tests/call_specialization.rs` の `pr55_*`、`known_local_function_values_call_directly` | `benchmarks/run-algorithm.mjs` | 残す。再帰する高階関数と、上限を超えた関数のコールバックは、インライン化されずに特殊化で処理される |

### Phase 4: `-O0`

- Phase 1〜3 の間、簡約は `-O1`〜`-O3` のビルドだけで走る。`-O0`・`-Os`・`-Oz` では走らない。
- Phase 4 は、`-O0`（`-g` なし）で規則 A〜H を同じ上限で走らせた版を測り、S3 の `O0` の条件（2%）に収まれば既定にする。収まらなければ、`$lambda` の適用（規則 C・D のきっかけ (1)）と規則 F だけを走らせる版を測る。それも収まらなければ、`-O0` では走らせず、値を記録して閉じる。
- `-Os`・`-Oz` は、`__text` が増えない場合だけ既定にする。
- fast バックエンド（`--backend fast`）は、簡約の後の IR を受け取る。`node tests/fast_backend.mjs target/debug/tsuzuri` を通す。

### ほかのチケットとの関係

- **[PR66](PR66-io-direct-run-workers-and-tail-loops.md)**: PR66 の書き換えは変えない。Phase 1・2 では std の `IO` をインライン化の対象から外してあるので、PR66 がそのまま働く。簡約は PR66 の書き換えの後に走る。外すかどうかは Phase 3 で決める。
- **[PR65](PR65-consuming-call-at-last-use-of-closure-values.md)**: 簡約で消えなかった関数値の呼び出しに、PR65 がそのまま働く。簡約が扱うのは、束縛した値に解放が要らない関数値だけで、PR65 が対象にする「本体が捕捉を消費する関数値」には触れない。
- **[PR55](PR55-generic-pipeline-callback-specialization-and-uncurried-apply.md) と [PR73](PR73-per-function-specialization-budget-and-refusal-report.md)**: 特殊化は残す。簡約が先に走るので、インライン化された呼び出しは特殊化の要求を出さない。要求が減ったことを、`tsuzuri check --report specialization` の `workers` の値で確かめる。この報告のコード生成にも、簡約を有効にして渡す。
- **[PR69](PR69-self-tail-loop-normalization-before-analyses.md)**: 自己末尾再帰の計画（`self_tail::Plan`）は、式のアドレスで引く。計画は、簡約の後のモジュールで作る。再帰する関数はインライン化しないので、ループの形は変わらない。
- **[PR71](../PR71-single-law-stream-fusion-and-state-machine-seq.md)・[PR72](../PR72-facts-across-lambda-and-internal-function-boundaries.md)**: PR71 は、std の薄い定義をインライン化した後の木に、融合の法則を適用する。PR72 は、簡約の後に残ったラムダ式と内部関数の境界だけを扱う。どちらも、`simplify::run` の後のモジュールを入力にする。

### 後続へ提供するインターフェース

[PR71](../PR71-single-law-stream-fusion-and-state-machine-seq.md) の「前提とする他チケットのインターフェース」の 1〜7 に、次を当てる。

1. std の関数の展開: 規則 D。`EMITTER_RECOGNISED` にある関数は展開しない。PR71 は、名前の判定を消すコミットで、表から行を消す。
2. 既知のクロージャの呼び出しの置き換え: 規則 A〜C と E。捕捉は、関数値を作った位置で不変のローカルに束縛する（「用語」の既知の関数値の条件）。
3. 構築が見えているレコードの、書き換えられないフィールド: 規則 A のフィールドの記録。関数型のフィールドだけを扱う。
4. 既知コンストラクタの `match` と、`match` の `match`: 規則 G・H（Phase 2）。
5. 規則を足す場所: `simplify::Simplifier` の式ごとの書き換え（`rewrite`）の中の、種類ごとの分岐。使える問い合わせは、`is_frozen(local)`（不変で書き換えられない）、`uses(local)`（本体の中の出現の数）、`accessed(expr)`（式が読むローカルと書くローカルの集合）、環境の `Known` である。`FusionEffects` は、入力のモジュールから必要になったとき 1 回だけ作り、`Options` と同じ構造体で渡す。
6. ビルドの設定: `Options { traps, wasm, wasm_limited_heap }`。`-g` と `--overflow-report` のビルドでは簡約が走らないので、規則の中で調べる必要はない。
7. `cpu_kernel` が差し替える関数: 常に展開しない（規則 D の条件）。

[PR72](../PR72-facts-across-lambda-and-internal-function-boundaries.md) には、簡約の後のモジュール（`simplify::run` の結果）を渡す。[PR73](PR73-per-function-specialization-budget-and-refusal-report.md) の `specialization_report` には、`simplify: true` を渡す。

## 設計

- **置き場所**: `src/llvm_simplify.rs` を足し、`src/llvm.rs` に `#[path = "llvm_simplify.rs"] mod simplify;` を書く。入口は `pub(super) fn run(module: &CheckedModule, options: Options) -> Cow<'_, CheckedModule>` で、書き換えがなければ `Cow::Borrowed` を返す。`emit_program_tracked_with_reachability` と `emit_program_sections_direct` の、`ce_inline::inline_std_sync_ces`（と PR66 の書き換え）の直後で呼ぶ。
- **有効にする条件**: `Instrumentation`（`src/llvm.rs:2615`）に `simplify: bool` を足す。`llvm::Finish`（`:2659`）にも同じ欄を足し、`driver` が `-O1`〜`-O3` のビルドで真にする（`src/driver.rs:4451-4463` の `suppress_closure_inlining` と同じ場所）。ライブラリの入口（`llvm::emit` など）は偽のままにし、既存の IR のテストを変えない。テスト用に `pub fn emit_simplified(module, options)` を足す（`emit_with_range_flags`、`src/llvm.rs:1458` の前例）。`run` の中で、`instrumentation.debug`・`coverage` があるとき、`crate::overflow::active()` があるときは、何もしない。`instrumentation.traps` は `Options` に渡す。
- **環境変数**: `TSUZURI_SIMPLIFY`（`on`・`off`。未設定と空は `on`。ほかの値はエラー）。`driver` が読み、`off` なら `simplify` を偽にする。ビルドキャッシュの鍵に入れる（`src/cache.rs:33-56` の `KEY_ENVIRONMENT` と `:1005`）。`TSUZURI_RANGE_FLAGS`（`src/llvm_ranges.rs:46-62`）と同じ読み方にする。
- **走査**: 元のモジュールの関数を id の順に処理する。呼び出し先の本体は、常に**元のモジュール**から複製する（処理の順で結果が変わらないようにする。`llvm_ce_inline.rs` と同じ）。1 つの関数の中は、評価の順に上から下へ 1 回走査し、環境（`BTreeMap<usize, Known>` と、フィールドの経路つきの表）を束縛の有効範囲に合わせて持つ。インライン化した本体は、その場で再帰的に簡約する。
- **新しい id**: ローカルは `max_local_id_in_module`（`llvm_ce_inline.rs:1086-1148`）の次から、モジュール全体で 1 つのカウンターで振る。`llvm_ce_inline.rs` の `remap_expr`・`max_local_id_in_module`・`collect_mutated_locals`・`expr_contains_return` は、`pub(super)` にして共用する。
- **上限**（`_features/GUIDE-LITE.md` の規則 6。超えたらその関数の書き換えをそこで止め、済んだ書き換えは残す）:

  | 名前 | 値 | 意味 |
  | --- | ---: | --- |
  | `INLINE_BODY_NODES` | 256 | きっかけ (1)〜(3) でインライン化する本体のノード数（`src/llvm.rs:7391` の `post_nodes[callee] < 256` と同じ値） |
  | `SMALL_BODY_NODES` | 64 | きっかけ (4)・(5) でインライン化する本体のノード数 |
  | `DUPLICATE_ARM_NODES` | 32 | 規則 H で複製する腕の本体のノード数 |
  | `MAX_DEPTH` | 32 | インライン化の入れ子の深さ |
  | 関数ごとの増加 | 元のノード数の 4 倍と 1,024 の大きいほう | 1 つの関数に足すノード数の合計 |
  | `MAX_NEW_LAMBDAS` | 4,096 | 規則 E で足す関数の数（プログラム全体） |

  値は起票時の既定値で、計測で決めたものではない。Phase 1 の計測で S3・S4 に当たれば半分にする。
- **借用の検査をやり直さない理由**: (1) 規則 D の束縛は、呼び出しの引数と同じ順に、同じ式を 1 回ずつ評価する。貸し出しの始まる時点は変わらない。(2) 貸し出しの終わりは、呼び出しの終わりからブロックの出口に変わるが、ブロックは呼び出しの式と同じ位置にあるので、同じ時点である。(3) 借用を場所の読み書きに置き換える形（束縛の作り方 3）は、ローカルを根にするフィールドだけの経路に限る。場所の式は評価に作用とトラップを持たない。貸している間は、借用検査がほかからの書き込み（排他の借用では読み出しも）を禁じており、呼び出し先の本体は、仮引数を通さずに呼び出し側のローカルへ届く手段を持たない。(4) 既知の関数値の束縛済みの値は、不変で解放の要らない値だけなので、読む時点を動かしても値は同じである。(5) 規則 G・H は、解放の要らない値か、ペイロードを 1 回だけムーブする形に限る。
- **関数 id を鍵にする表**: 規則 E は `module.functions` の末尾に関数を足すだけで、既存の id を変えない。出力の表（到達可能性、名前、`Specializations::new`、再帰の判定、末尾呼び出しの組）は、簡約の後のモジュールで計算する。`module.effects`・`user_drops`・`vtables`・`tests`・`benches` は既存の id だけを持ち、出力は `module.effects` を読まない。足した関数の `origin` は、複製元と同じにする。
- **消える関数**: クロージャがすべて消えたラムダ式と、すべての呼び出しがインライン化された関数は、到達可能性（`src/llvm.rs:3406-3430`）から外れ、実行ファイルのビルドでは出力されない。

## 実装手順

各手順で `cargo fmt --all -- --check` と `cargo clippy --workspace --lib --bins -- -D warnings` を通す。

### Phase 1

1. before を取る。`node benchmarks/run-styles.mjs target/release/tsuzuri --metrics target/perf/PR70-before`（PX08）、`node benchmarks/run-algorithm.mjs target/release/tsuzuri --languages tsuzuri,tsuzuri_fp --metrics target/perf/PR70-before`、`node benchmarks/run-apps.mjs target/release/tsuzuri --metrics target/perf/PR70-before`、`node benchmarks/run-computations.mjs target/release/tsuzuri --metrics target/perf/PR70-before`、`node benchmarks/run-build.mjs target/release/tsuzuri --out target/perf/PR70-before-build --sizes 200 --languages tsuzuri --variants build`。`examples/` と `benchmarks/algorithm` の 6 プロジェクトの `--emit llvm` の出力を保存する（S2 の比較用）。
2. 枠だけを足す。`src/llvm_simplify.rs`（何も書き換えない `run`）、`Instrumentation::simplify`、`Finish::simplify`、`TSUZURI_SIMPLIFY`、キャッシュの鍵、`emit_simplified`、`--help` の「Code generation」の 1 項目。確認: 手順 1 の IR と、`on`・`off` の両方の出力がバイト一致する。`node scripts/check-cli-docs.mjs`。
3. 既知の関数値と環境（規則 A・B）、実体化を実装する。書き換えはまだしない。確認: 単体テスト（`src/llvm_simplify.rs` の `#[cfg(test)] mod tests`。`crate::analyze` で作ったモジュールの式を、既知の関数値として認識できること）。`cargo nextest run --locked --lib simplify::tests`。
4. 規則 C と、きっかけ (1) の規則 D（`$lambda` の適用）を実装する。束縛の作り方 1・2・6 だけを使い、ほかの形の引数ではインライン化しない。確認: `cargo nextest run --locked --test suite_codegen simplify::`（新規の `tests/simplify.rs`）、`cargo nextest run --locked --test suite_codegen call_specialization::`、`cargo nextest run --locked --test suite_frontend computations::`。
5. 規則 D のきっかけ (2)・(3) と、束縛の作り方 3〜5、解放の順の制限を実装する。確認: 手順 4 のテストに加えて、`node tests/features.mjs target/debug/tsuzuri simplify`（新規の suite）、`node tests/user_drop.mjs target/debug/tsuzuri`、`TSUZURI_PROGFUZZ_KIND=owned node tests/progfuzz.mjs target/release/tsuzuri 100 1 4`。
6. 規則 E と規則 F を実装する。確認: `cargo nextest run --locked --test suite_stdlib arrays::`、`cargo nextest run --locked --test suite_stdlib iteration_protocol::`、同じ入力の 2 回の出力が一致すること。
7. `driver` で `-O1`〜`-O3` のビルドに有効にする。確認: `node tests/features.mjs target/debug/tsuzuri`（全 suite）、`node tests/computations.mjs target/debug/tsuzuri`、`node tests/codegen_units.mjs target/debug/tsuzuri`、`node tests/last_use_fuzz.mjs target/release/tsuzuri 300 1000 4`、`node tests/progfuzz.mjs target/release/tsuzuri 200 1 4`、`tsuzuri test --doc std`。同じスイートを `TSUZURI_SIMPLIFY=off` でも 1 回通す。
8. `--trap-info`・`-g`・`--coverage`・`--overflow-report` の条件を確かめる。確認: `cargo nextest run --locked --test suite_codegen trap_locations::`、`cargo nextest run --locked --test suite_codegen trap_backtrace::`、`cargo nextest run --locked --test suite_codegen debug_info::`、`cargo nextest run --locked --test suite_tooling coverage::`、`node tests/overflow_report.mjs target/debug/tsuzuri`、`node tests/trap_boundary.mjs target/debug/tsuzuri`。
9. after を取り、S3〜S5 を判定する。`tsuzuri check <dir> --report specialization` の `workers` を before と比べる。文書を更新する。

### Phase 2

1. 規則 G を実装する。確認: 単体テスト、`cargo nextest run --locked --test suite_codegen simplify::`、`cargo nextest run --locked --test suite_frontend pattern_matching::`、`node tests/features.mjs target/debug/tsuzuri maybe_result`。
2. きっかけ (4)・(5) と規則 H を実装する。確認: 手順 1 のテストに加えて、Phase 1 の手順 7 のスイート。
3. after を取り、S3・S4 を判定する。

### Phase 3

1. 「仕様」の表の順に、1 行ずつ比べる。1 行を 1 コミットにする。経路を消すコミットは、守っているテストの期待値のうち、ワーカーの有無のような仕組みを固定している箇所だけを、確保と間接呼び出しがないことの検査に直す。値と解放の回数の検査は変えない。
2. 残した経路と理由を、PX08 の台帳（`Kept`）と、このチケットの完了の記録に書く。確認: `cargo nextest run --locked --test suite_stdlib std_name_ledger::`（PX08 が足すテスト）。

### Phase 4

1. `driver` の条件を `-O0` に広げた版を、`TSUZURI_SIMPLIFY=on` のときだけ有効にして測る。`node benchmarks/run-build.mjs target/release/tsuzuri --out target/perf/PR70-O0-build --sizes 200 --languages tsuzuri --variants build`、`node benchmarks/run-styles.mjs` の `-O0` の値。
2. 「仕様」の順に判定し、既定を決める。確認: `node tests/fast_backend.mjs target/debug/tsuzuri`、`node tests/stack.mjs target/debug/tsuzuri`、Phase 1 の手順 7・8 のスイート。

## テスト計画

- **単体**（`src/llvm_simplify.rs`。`src/last_use.rs:1622-1668` と同じく `crate::analyze` でモジュールを作り、`run` の結果の木を調べる）:
  - 規則ごとに、当てはまる形と、当てはまらない形（可変のローカル、解放が要る捕捉、再帰する関数、`Return` を持つ本体、`@inline(never)`）。
  - 上限を超えた関数で、書き換えが途中で止まり、木が妥当なままであること。
  - 同じ入力に 2 回かけた結果が一致すること。
- **IR**（`tests/simplify.rs`。新規。`tests/suite_codegen.rs` に `#[path = "simplify.rs"] mod simplify;` を足す。`emit_simplified` を使う）:
  - State ビルダーの形（`Bind m next = \s -> …` と、`(st_step v) s`）: 関数の本体に `@tz.alloc` と、`%tz.closure` の記述子を通す呼び出しがないこと。
  - `let` に束縛したコールバックと `f >> g` のパイプライン: 本体が 1 つのループで、`@tz.alloc` がないこと。
  - `step1 v |> Maybe.bind step2 |> Maybe.or 0`（Phase 2）: 本体に `%"tz.union.` の `insertvalue` がないこと。
  - 高階のコードを持たない関数の本体が、`emit` と `emit_simplified` で、関数名の通し番号を除いて同じであること。
- **実行**（`tests/fixtures/simplify/Main.tz` と、`tests/features.mjs` の `suites` の `simplify`。新規。Native と WebAssembly の `-O0`・`-O3` で走り、`live == 0` を確かめる。期待値は JavaScript の BigInt で計算する）:
  - 上の 3 つの形と、自作の共用体の `obind`・`omap`・`oor`、レコードのフィールドの関数、関数値を返す関数の適用。
  - **評価順序**: 引数の式が `ref mut` のカウンターに順番を書き込む関数を、インライン化される呼び出しの各引数と、パイプの左辺に置く。記録した順が、ソースの順と一致すること。
  - **トラップ**: 2 番目の引数がトラップし、1 番目の引数が作用を持つ呼び出しで、作用が起きてからトラップすること（`traps` の欄）。関数値を返す関数の本体がトラップし、後続の引数が作用を持つ形で、作用が起きないこと。
  - **解放**: `Drop` で順番を記録する型を、値渡しの引数、貸した一時値、既知コンストラクタのペイロード、選ばれない腕に置く。記録した順が、手で計算した順と一致すること。`Alloc.snapshot`・`Alloc.since` で、確保と解放の回数が等しいこと。
- **差分**: Phase 1 の手順 7 のスイートを、`TSUZURI_SIMPLIFY=on` と `off` で走らせ、結果が同じであること。
- **既存のテストへの影響**: ライブラリの入口は簡約をしないので、`llvm::emit` を使う既存の IR のテストは変わらない。`node tests/computations.mjs` の、ワーカーの個数を数える検査（`tests/computations.mjs:432`。自作のビルダーの連鎖）は、`-O0` の IR を数えているので、Phase 4 まで変わらない。Phase 4 で `-O0` を既定にするときは、[PR73](PR73-per-function-specialization-budget-and-refusal-report.md) が直した後の検査を確かめる。Phase 3 で経路を消すときに変える期待値は、手順に書いた範囲に限る。

## ドキュメント

- [docs/architecture/04-ownership-and-lowering.md](../../docs/architecture/04-ownership-and-lowering.md) の「継続の特殊化」に、簡約の段（走る位置、規則、上限、走らない条件）を書く。Phase 3 で経路を消したら、その経路の記述を消す。
- [docs/architecture/01-overview-and-principles.md](../../docs/architecture/01-overview-and-principles.md) のソースの表に `src/llvm_simplify.rs` の行を足す。
- [docs/language/01-overview-and-declarations.md](../../docs/language/01-overview-and-declarations.md) の `TSUZURI_RANGE_FLAGS` の説明（113 行付近）の隣に `TSUZURI_SIMPLIFY` を足す。`@inline` の節（966 行付近）に、`@inline(never)` の関数は簡約でもインライン化されないことを 1 文足す。
- `README.md` の環境変数の説明と、`src/main.rs` の `--help` の「Code generation」に `TSUZURI_SIMPLIFY` を足す。
- `Tsuzuri-Reference` の `docs/compiler/options.md` の環境変数の表に `TSUZURI_SIMPLIFY` を足す。言語の意味は変わらないので、ほかのページの更新は要らない。
- 計測の結果は、Wave の締めくくりで `docs/benchmarks.md` に書く。

## 受け入れ条件

- [ ] Phase 1: `TSUZURI_SIMPLIFY=off` の出力 IR が、変更前とバイト一致する。`on` で、規則が 1 つも当てはまらない関数の本体が、関数名の通し番号を除いて変更前と同じである。
- [x] Phase 1: 自作の State ビルダーの計算式が、状態を引数で渡す形の 1.1 倍以内の命令数になる（起票時 14.4 倍）。関数の本体に確保と間接呼び出しがない。
- [x] Phase 1: コールバックを `let` に束縛したパイプラインと、`triple >> inc` のパイプラインが、ラムダ式を直接書いた形の 1.05 倍以内になる（起票時 1.91 倍と 2.34 倍）。
- [x] Phase 2: `Maybe.bind` の連鎖と、自作の共用体の `obind`・`oor` が、手続型の 1.15 倍以内になる（起票時 2.05 倍と 2.04 倍。[PR67](PR67-exhaustive-match-unreachable-default-and-tag-range.md) の後の値）。
- [x] Phase 3: 表の各行について、消したか、残した理由が PX08 の台帳にある。消した経路の守っていたテストと計測が通る。
- [x] Phase 4: `-O0` で走らせる範囲と、ビルド時間の値が記録されている（`-O0` 無効維持の判断・`--release` ビルド時間とも計測済み）。
- [x] 評価順序、トラップ、解放のテストが、Native と WebAssembly の `-O0`・`-O3` で通る。`TSUZURI_SIMPLIFY=on` と `off` で、スイートの結果が同じである。
- [x] `benchmarks/run-build.mjs`・`__text`・命令型のベンチマークが、S3・S4 の範囲に収まる。値を完了の記録に書く。
- [ ] `--trap-info` の報告の位置、`-g` のデバッガのスイート（`node tests/debugger.mjs target/debug/tsuzuri`）、カバレッジ、`--overflow-report` の結果が変わらない。

## 落とし穴

- **同じ式を 2 回評価しない**: 仮引数を引数の式で置き換えてよいのは、原子式と、ローカルを根にするフィールドだけの経路の借用（束縛の作り方 3）だけです。それ以外を置き換えると、作用が 2 回起きるか、評価の時点が動きます。
- **可変のローカル**: `let mut x` を読む引数は、原子式ではありません。呼び出しの時点の値を `let` に束縛します。`collect_mutated_locals` は、仮引数の `mutable` を別に足す必要があります（`llvm_ce_inline.rs:109-115`）。
- **貸した一時値**: `BorrowOperand(e)` を `let p = BorrowOperand(e)` と束縛すると、一時値の寿命が文の終わりで切れます。必ず値を `let t = e` で持ち、その借用を使います。
- **解放の順**: ブロックの出口は、束縛の逆順に解放します（`src/llvm/emitter_expr.rs:8352-8372`）。呼び出し先の出口は、仮引数の逆順です。パイプは評価の順が仮引数の順と違うので、解放が要る値が 2 つ以上あると順が変わります。
- **既知の関数値を値として使う箇所**: 束縛済みの引数を持つ関数値を、使う箇所ごとに実体化すると、環境の確保が増えます。1 回だけ `let` に束縛します。
- **`UnionPayload` をブロックの束縛に置く形**: 解放が要るペイロードでは、`match` の束縛だけが持つムーブとビューの扱い（`TypedMatchArm::borrowed`、`LastUses::moves_binding`）が効きません。規則 G は、ペイロードの式を直接束縛する形か、選ばれた腕だけを残した `Match` にします。`UnionPayload` を `Block` の束縛に置く形は作りません。
- **`--trap-info`**: std の関数を利用者の関数へ展開すると、トラップが std のソースの位置で報告されます。`Marks::source` の `inherited` と同じ条件の関数は、`--trap-info` のビルドではインライン化しません。`tsuzuri run` は既定で `--trap-info` なので、`run` と `build` で Phase 2 の効き方が違います。
- **`-g`**: デバッグ情報の位置は、ノードのスパンの行を、出力している関数の `DISubprogram` に付けます（`src/llvm_debug.rs:274-291`）。ほかのファイルの関数を展開すると、行とファイルが合いません。
- **名前の通し番号**: 到達しなくなったラムダ式が出力から消えると、後ろの生成関数の番号が詰まります。IR を比べるテストは、名前を固定の文字列で探さないでください。
- **簡約の前に計算される値**: 区画ごとに出力する経路は、並行性の性質（`ConcurrencyTraits::of`）と外部呼び出しの有無を、簡約の前のモジュールで調べます（`src/llvm.rs:1279-1284`・`1681-1684`）。簡約は元の関数を消さず、`RoutineGo`・`Parallel`・外部呼び出しを足さないので、結果は同じです。この前提を崩す規則を足さないでください。
- **スタックの深さ**: 走査は再帰します。入れ子の深さを `MAX_DEPTH` と `syntax::MAX_NESTING`（128）で抑え、`llvm_ce_inline.rs` の `depth > 64` と同じく、超えたら式を返します。

## 対象外

- 型付き AST と LLVM IR の間に、新しい中間表現を足すこと（D1）。
- 再帰する関数のインライン化と、関数の特殊化（PR55 が残す）。
- 融合の法則（[PR71](../PR71-single-law-stream-fusion-and-state-machine-seq.md)）と、インライン化されない境界を越える事実（[PR72](../PR72-facts-across-lambda-and-internal-function-boundaries.md)）。
- 解放が要る値を束縛した関数値を、確保なしにすること（所有値を捕捉したクロージャ。PR55 のスタック上の環境と PR65 が扱う）。
- `if`・`match` で選んだクロージャの既知化。規則 H の後に、同じ仕組み（末尾がすべて既知の関数値の `if`）で足せるが、計測していないので入れない。
- `-g` のビルドでの簡約。
- `@inline(always)` を、`-O0` でも簡約がインライン化する保証にすること（要承認。D11）。

## 決定事項

- **D1**（委任で決定）: 新しい中間表現とデータ構造を足さない。簡約は、既存の `TypedExpr` の木を、`src/llvm_ce_inline.rs`（PM29）と同じ層・同じ書き方で書き換える。LLVM はそのまま使う。性能改善計画の B-05 が見送ったのは、独自の MIR と libLLVM の同梱である。[PW06](PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) の「対象外」（型付き AST と LLVM IR の間に汎用の中間表現を足さない）と、[PW07](../PW07-wave7-general-mechanisms-for-functional-style-parity.md) の D6 を変えない。
- **D2**（委任で決定）: このチケットは、[PR03](PR03-zero-cost-abstractions.md) の D3（型付き IR での標準ビルダーの展開）を、名前を限らない形で再開する。D3 は全 Phase の承認を得たうえで、2026-10-16 に証拠に基づいて取り下げられた（当時の 10 対で `-O3` の差が残らなかった）。再検討の条件は「`-O0` の計算式の速度・大きさを目標にするとき、または 128 を超える連鎖を持つ現実の program が現れたとき」である。今回は、当時の 10 対にない形（自作の State ビルダー、`Maybe.bind` の連鎖、`let` 束縛のコールバック）で `-O3` の差を測り、`-O0` の同等も Wave の目標にした。D3 の対象の一部（std の `Maybe`・`Result` の計算式）は、PM29 が 2026-12-16 に実装済みである。D3 が挙げた課題（局所 id の対応、解放の位置、デバッグ情報）は、「仕様」と D7 で扱う。PR03 が数値と再開の条件を置いたと書いている `docs/benchmarks.md` の節（「型付き IR での標準ビルダーの展開」）は、HEAD にはない。条件の文は、PR03 の「見つけた問題・残作業」に残っている。
- **D3**（委任で決定）: Phase 1〜4 は内部最適化で、承認を要しない。言語の意味、所有権と借用の規則、公開 API、文書に書いた保証を変えない。
- **D4**（委任で決定）: 既知の関数値にするのは、束縛した値に解放が要らないものだけにする。関数値の適用は、本体が捕捉を消費するとき環境を複製する規則なので、解放が要る値を複製せずに共有すると意味が変わる。
- **D5**（委任で決定）: 解放の順を示せない形（規則 D の制限、規則 H の条件）は、書き換えない。束縛を 2 段にしてムーブで順を合わせる方法は、起票時に検討したが、計測がなく、複雑さに見合うか分からないので入れない。
- **D6**（委任で決定）: 簡約は、ライブラリの入口（`llvm::emit`）では走らせず、`driver` のビルドとテスト用の入口だけで走らせる。既存の IR のテストが固定している形を変えないためである（PM11 の `inline_small_allocator` と同じ扱い）。
- **D7**（委任で決定）: `-g`・`--coverage`・`--overflow-report` のビルドでは簡約をしない。融合（PR43・PR52）が `debug_scope` と `overflow_counted` で止まる（`src/llvm/emitter_expr.rs:6884-6886`・`7181-7183`）のと同じ判断である。
- **D8**（委任で決定）: `--trap-info` のビルドでは、トラップの位置を呼び出し元から引き継ぐ関数をインライン化しない。展開したノードのスパンを呼び出しのスパンに書き換える方法は、`LastUses` の鍵が重なって複写が増えるので採らない。
- **D9**（委任で決定）: 切り替えのために環境変数 `TSUZURI_SIMPLIFY`（`on`・`off`）を足し、ビルドキャッシュの鍵に入れる。`TSUZURI_RANGE_FLAGS` と、[PR62](PR62-static-drop-plan-for-moved-values.md) の `TSUZURI_DROP_PLAN` の前例にそろえる。
- **D10**（委任で決定）: PM29 の経路を外すときに変わるのは、仕組みだけである。PM29 の D1（標準のビルダーと同名の利用者定義のビルダーを誤って最適化しない）は、汎用の規則が解決済みの関数 id で動くので、そのまま成り立つ。`io_direct_thunk` は外さない。B12 が承認した構文の展開で、外すと `IO { }` の中で受理されるプログラムが変わる。
- **D11**（要承認。既定の計画に入れない）: `@inline(always)` を、`-O0` でも簡約がインライン化する保証にする案。[docs/language/01-overview-and-declarations.md](../../docs/language/01-overview-and-declarations.md) は、`-O0` と `-g` では強制インライン展開を抑止または無視すると書いている。この文を変える案は、承認を得てから別の Phase にする。
- **D12**（委任で決定）: Phase 1 → 2 → 3 → 4 の順に、それぞれ計測して着地する。Phase 1 が S5 に当たるときは、Phase 2 以降へ進まない。Phase 3 は、経路ごとに独立して判断する。


## 実装と検証（2026-12-20）

### 実装した Phase とコミット（branch: `train/pw07-lane-b-pr70`）

- **Phase 1（規則 A〜F）**: `e2f0a9bd`
  - `src/llvm_simplify.rs`（既存の `TypedExpr` を直接書き換える汎用簡約パス。新 IR は追加しない D1）、`src/llvm.rs`（`lower_std_builders` 内で `ce_inline::inline_std_sync_ces` と `io_direct::run_direct_io` の直後に接続。bare `llvm::emit` は無効のまま D6、テスト用に `emit_simplified` を追加）、`src/driver.rs`（`-O1`〜`-O3` のみ有効。ヘッダー・カーネル・`-g`・`--coverage`・`--overflow-report` は無効 D7）、`src/cache.rs`（`TSUZURI_SIMPLIFY` をキャッシュキーに追加 D9）、`src/main.rs`（`--help` 記載）。
  - Phase 1 検証中に検出・修正した不具合:
    1. `src/llvm_simplify.rs`: `apply_known_call` / `apply_already_rewritten` で引数再走査が二重に起きる経路を解消。
    2. `src/llvm_simplify.rs`: 代入左辺（`Assign`）と借用対象（`Borrow`）のフィールド経路を `rewrite_place` で保護（`record_field_fn` の `emit_place` panic を修正）。
    3. `src/llvm_simplify.rs`: 規則 F の `is_pure_binding_init` が `Record` / `Tuple` に対する `!expr.ty.needs_drop(&types)` 検査を欠いており、`Drop` 実装付きレコード（`Guard`）の未使用束縛を除去していた問題（`tests/computations.mjs` の PR66 drop order 検査で検出）を修正し、回帰単体テスト `keeps_unused_record_and_tuple_with_user_drop` を追加。
    4. `tests/fixtures/simplify/Main.tz`: edition 2028 の借用規約に合わせて高階引数を `own` に明示し、未使用変数警告（W1001）を解消。
    5. `tests/features.mjs`（`maybe_result` の `inspect`）と `tests/computations.mjs`（`Flow.Bind` 存在検査）: `-O3` の `TSUZURI_SIMPLIFY=on` で `@tz.specialized.`（54 件 → 0 件）および `@tz.fn.Flow.Bind` がすべて直接展開されることに合わせて `TSUZURI_SIMPLIFY=off` 条件へ分岐。
- **Phase 2（規則 G・H、トリガー 4・5）**: `a3b86417`
  - `SMALL_BODY_NODES = 64`、`DUPLICATE_ARM_NODES = 32`、`env_ctors`（不変かつ `!needs_drop` な既知コンストラクタローカル）、`in_match_scrutinee`、規則 F の末尾不変 `!needs_drop` 束縛の `match` 対象への転送（共通ヘルパー `fold_rule_f_block_match` を `rewrite_block` と `inline_call` の両方で適用）、規則 G（既知コンストラクタ `match` 除去・腕絞り込み・`!needs_drop` ブロック束縛ホイスティング）、規則 H（内側ローカルがすべて `!needs_drop` な `if`／`match` 対象への外側 `match` 押し込み、非 `Construct` 末尾 1 個以下、複製腕本体 32 ノード以下）。
  - `is_trigger5_arg` で `Construct` 以外に最大 1 個のトリガー (4) 呼び出し末尾を許可し、`push_match_into_tails` の非 `Construct` 末尾で `rewrite_match` を再実行することで `step1 x |> obind step2 |> oor (-1)` が共用体値・`switch i8` なしで完全に展開されることを確認。
- **Phase 3（名前認識経路の監査・`tests/std_name_ledger.rs` 同期）**: `e13f24c7`
  - `src/llvm_simplify.rs::is_emitter_recognised` を `tests/std_name_ledger.rs` に `Performance`（`owners: &["PR71"]`）として登録。
  - `src/llvm_ce_inline.rs`（`inline_std_sync_ces`・`module_uses_std_sync_ce`・`std_sync_op`）: 所有捕捉 CE は PR70 D4 対象外であり、`-O0` と bare `llvm::emit_target`（D6）でも `simplify::run` が走らないため維持し、理由付き `Kept` へ更新。
  - `src/llvm_io_direct.rs`（`io_operation`、PR66）: 再帰 `IO.thunk` の自己末尾ループ化、未監視の所有捕捉、および `-O0` での動作を担うため維持し、理由付き `Kept` へ更新。
  - `src/llvm_escape.rs`（`is_std_array_fold`・`is_std_array_map`・`is_std_array_filter`）と `src/llvm/emitter_expr.rs`（`std_array_fold_target`・`std_array_map_target`）: `Array` 融合経路は `PR71` まで維持（`owners` を `["PR70", "PR71"]` から `["PR71"]` へ整理）。
  - `src/computation.rs`（`io_direct_thunk`、D10）、`src/call_specialization.rs`（高階組み込み一覧、PR55 `target`）: 維持。
  - `tests/simplify.rs` に `std_maybe_bind_chain_eliminates_union_values` を追加し、`step1 v |> Maybe.bind step2 |> Maybe.or 0` で `insertvalue %"tz.union.` と `switch i8` が 0 件になることを確認。
- **Phase 4（`-O0` 範囲の判断と文書同期）**: 本コミット
  - `--release` ビルド禁止制約（Lane B）の下では S3 の `run-build.mjs` 2% ゲートおよび `-Os`／`-Oz` の `__text` 計測を実施できないため、既定の `-O0`・`-Os`・`-Oz` は無効のまま維持した（`-O1`〜`-O3` のみ有効）。D11（`@inline(always)` の `-O0` 保証化）は未変更。
  - `docs/architecture/01-overview-and-principles.md`、`docs/architecture/04-ownership-and-lowering.md`、`docs/language/01-overview-and-declarations.md`、`README.md` を更新。共有集約ホットスポット（`docs/language.md`・`docs/architecture.md`・`docs/benchmarks.md`・`_features/README.md`・`_perfs/README.md`）と `Tsuzuri-Reference` の同期は親の Train 統合時に実施。

### `--release` 計測結果（`PW07-train2-v2-after`, `fab884eb`, Apple M3, clang 23.1.7, 9 サンプル）

- `state-builder/state-ce`: 18.86x (1,980.6M) → **0.99x** (5.24 命令/要素, 104.7M, 0 frees)
- `reduce/let-callbacks`: 1.91x (267.1M) → **1.00x** (7.01 命令/要素, 140.2M, 0 frees)
- `reduce/compose`: 2.34x (327.2M) → **1.00x** (7.00 命令/要素, 140.0M, 0 frees)
- `closures/compose`: **1.01x** (4.03 命令/要素, 0 frees)
- `option-chain/maybe-match`: 1.12x (182.4M) → **1.00x** (8.14 命令/要素, 162.7M)
- `option-chain/maybe-bind`: 1.45x (236.2M) → **1.12x** (9.12 命令/要素, 182.5M)
- `option-chain/maybe-ce`: 2.14x (348.1M) → **1.12x** (9.12 命令/要素, 182.5M)
- `option-chain/user-bind` / `user-map-bind`: 1.45x → **1.12x** (9.12 命令/要素)
- `option-builder/std-ce`: 2.14x (347.5M) → **1.13x** (9.14 命令/要素, 182.9M)
- `option-builder/user-ce`: 1.48x (240.1M) → **1.12x** (9.14 命令/要素, 182.8M)
- `build/synthetic` (200 モジュール):
  - `-O3`: `wall_time` 1705.767 → 1733.862 ms (**1.016x**)、`cpu_time` 8660.0 → 8650.0 ms (**0.999x**)、`tool.clang` 1339.465 → 1364.031 ms (**1.018x**)、`executable_bytes` 259,768 → 226,744 (**0.873x**)
  - `-O0`: `wall_time` 459.788 → 555.375 ms (**1.208x**)、`cpu_time` 1430.0 → 1470.0 ms (**1.028x**)、`tool.clang` 95.808 → 151.224 ms (**1.578x**) — `-O0` は無効維持と判断。
- 未解決 / CI 確認項目: `tests/debugger.mjs` は macOS 非対話シェルで `spawnSync lldb ETIMEDOUT`（`-g` 時は `simplify` 無効）となるため Linux CI で確認する。

### 主な検証結果（T0/T1、dev profile）

- Phase 1: `llvm::simplify::tests` 8 passed、`every_environment_variable_that_the_compiler_reads_is_compared` 1 passed、`suite_codegen simplify::` 3 passed、`nextest`（`simplify::` / `call_specialization::` / `trap_locations::` / `trap_backtrace::` / `debug_info::` / `arrays::` / `iteration_protocol::` / `coverage::`）exit 0、`features.mjs simplify` 12 cases passed（native/WASM O0/O3）、`features.mjs maybe_result` 26 cases passed（on/off とも）、`computations.mjs` passed（on/off とも、71 cases・3 traps・PR66 drop order・1e6 tail rounds・1e8 union tail recursion）、`overflow_report.mjs` passed、`trap_boundary.mjs` passed、`user_drop.mjs` passed。
- Phase 2: `llvm::simplify::tests` 11 passed、`suite_codegen simplify::` 4 passed、`suite_frontend pattern_matching::` 5 passed、`features.mjs simplify` / `maybe_result`・`computations.mjs`・`user_drop.mjs` passed。
- Phase 3: `suite_stdlib std_name_ledger::` 6 passed、`suite_frontend computations::` 41 passed、`suite_types effects_alloc::` 18 passed、`suite_codegen call_specialization::` 20 passed、`suite_codegen simplify::` 5 passed。
- Phase 4: `node scripts/check-cli-docs.mjs`（`TSUZURI_BIN=target/debug/tsuzuri`）4 checks / 0 failed、`fast_backend.mjs` 14 checks passed、`stack.mjs` 8 checks passed。

### 変更した主なファイル

- `src/llvm_simplify.rs`, `src/llvm.rs`, `src/llvm/tests.rs`, `src/llvm_ce_inline.rs`, `src/driver.rs`, `src/cache.rs`, `src/main.rs`
- `tests/simplify.rs`, `tests/suite_codegen.rs`, `tests/fixtures/simplify/Main.tz`, `tests/features.mjs`, `tests/computations.mjs`, `tests/std_name_ledger.rs`
- `docs/architecture/01-overview-and-principles.md`, `docs/architecture/04-ownership-and-lowering.md`, `docs/language/01-overview-and-declarations.md`, `README.md`
- `_perfs/_completed/PR70-typed-ir-simplifier-inlining-and-case-of-known-constructor.md`
