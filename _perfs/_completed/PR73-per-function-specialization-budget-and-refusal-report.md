# PR73: コールバック特殊化の予算を関数の本体ごとに数え、打ち切った呼び出しを `check --report specialization` で報告する

| 項目 | 内容 |
| --- | --- |
| ID | PR73 |
| 分類 | 実行速度（コード生成の内部の変更と、報告の追加。Wave 7 の子チケット） |
| 優先度 | P2（プログラム全体で 1,024 件の予算を超えると、後から出力される関数のコールバックが、通知なしにヒープのクロージャと間接呼び出しになる。別のモジュールにコードを足しただけで、変えていないループが 16 倍の命令数になる例を再現した） |
| 規模 | S |
| 依存 | [PW06](_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md), ([PX08](PX08-paired-style-benchmarks-and-special-case-ledger-test.md)) |
| 後続 | [PW07](PW07-wave7-general-mechanisms-for-functional-style-parity.md) |
| 関連 | [PR03](_completed/PR03-zero-cost-abstractions.md)（D5: 上限 1,024 と数え方を変えない。D9: 使い切ったプログラムだけ 2 回目を深さ優先で出力する）, [PR55](_completed/PR55-generic-pipeline-callback-specialization-and-uncurried-apply.md)（コールバックの特殊化）, [PB10](_completed/PB10-parallel-llvm-emit-and-direct-units.md)（関数の並列出力と、特殊化の要求の後決め）, [PB15](_completed/PB15-deduplicate-identical-generated-functions.md)（同じ生成関数の統合）, [PB33](_completed/PB33-on-demand-closure-adapters.md)（クロージャのアダプタの必要時の出力）, [PB07](_completed/PB07-incremental-codegen.md)（codegen unit）, [F15](../_features/_completed/F15-sequential-equivalent-data-parallel.md)（`check --report parallel`）, [PR70](PR70-typed-ir-simplifier-inlining-and-case-of-known-constructor.md)（簡約で特殊化の要求が減ることを、このチケットの報告で確かめる） |
| 親 | [PW07](PW07-wave7-general-mechanisms-for-functional-style-parity.md) |
| 状態 | done（Phase 1・Phase 2 実装完了。`--release` の S2/S4・PX08 計測および合成文書・台帳更新は親統合ブランチで実施） |
| 起票 | 2026-12-17（関数型と手続型の書き方の対を測った調査に基づく起票。HEAD `83f62df9`、コンパイラ `tsuzuri 2026.12.14+stable.1`。独立レビューは未実施） |
| 承認 | 不要（予算は最適化の打ち切りで、打ち切った呼び出しの意味は今と同じである。報告は `check` の `--report` に値を 1 つ足すだけで、既定の出力を変えない。判断を D1〜D7 に記録する。新しい警告コードは足さない） |
| 改善する劣位 | コールバックの特殊化（PR55）の予算は、プログラム全体で 1 つのカウンター（`MAX_SPECIALIZATIONS = 1024`、`src/call_specialization.rs:3`）である。使い切ると `request` が `None` を返し（`:203-216`）、呼び出し箇所は汎用の経路へ戻る。予算を取れる関数は出力の順で決まるので、ある関数が速いかどうかが、ほかのモジュールのコードの量で変わる。打ち切りを利用者に伝える出力はない（`refused` を読むのは、2 回目の出力を始める判定だけである） |
| 手本にする既存実装 | `src/parallel_report.rs:661-748`（`render_text`・`render_json`。見出し 1 行と、位置つきの項目の行）、`src/main.rs:778-803`・`4932-4940`（`--report` の解析と、検査の後の出力）、`src/llvm.rs:5760-5864`（`merge_worker_chunk`。並列に出力した関数の後決めの値を、関数の順にまとめる） |
| 主な影響ファイル | `src/call_specialization.rs`, `src/llvm.rs`, `src/llvm/emitter_expr.rs`, `src/llvm/tests.rs`, `src/specialization_report.rs`, `src/lib.rs`, `src/main.rs`, `src/driver.rs`, `tests/call_specialization.rs`, `tests/specialization_report.rs`, `tests/suite_codegen.rs`, `tests/computations.mjs`, `README.md`, `docs/language/07-diagnostics.md`, `docs/architecture/01-overview-and-principles.md`, `docs/architecture/04-ownership-and-lowering.md` |
| 計測対象 | `node benchmarks/run-styles.mjs` の `budget-first`・`budget-last`・`budget-deep`（[PX08](PX08-paired-style-benchmarks-and-special-case-ledger-test.md)。再帰の高階関数に 1,100 個の別々のラムダ式を渡すプログラム）、「現状と計測」の生成プログラム（ループの高階関数の版）の、打ち切りの前後の 1 要素あたりの実行命令数と確保の回数、`-O0 --emit llvm` のコンパイラの実行命令数と IR の大きさ、`benchmarks/run-build.mjs`（ビルド時間が増えないことの確認）、`benchmarks/run-algorithm.mjs`・`benchmarks/run-apps.mjs`（遅くならないことの確認） |

## 実装者向け早見

- 予算の数え方を 2 つに分けます。
  1. **本体ごとの予算**: 1 つの本体（関数、持ち上げたラムダ式、特殊化ワーカー、アダプタ）が直接出す要求は、別々のキーで 256 件までです。本体の中だけで数えるので、ほかの関数の影響を受けません。
  2. **プログラム全体の上限**: 1,024 件から 16,384 件に上げます。コンパイル時間と IR の大きさを抑えるためだけの上限です。
- 打ち切った呼び出しは、今と同じ汎用の経路になります（`src/llvm/emitter_expr.rs:5945-5963` の `callbacks.clear()` など）。意味は変わりません。
- 打ち切りを `Specializations` に記録し、`tsuzuri check PATH --report specialization [--json]` で報告します。報告は、要求の件数も出します。[PR70](PR70-typed-ir-simplifier-inlining-and-case-of-known-constructor.md) は、簡約で要求が減ったことをこの値で確かめます。
- Phase 2（任意）は、打ち切りのあったビルドで、既存の `W2001`（ツールの通知）を 1 行出します。
- **最初に読む**: `src/call_specialization.rs:1-66`・`110-252`・`283-309`、`src/llvm.rs:2817-2863`・`3612-3648`・`3654-3731`・`3776-3813`・`5371-5403`・`5652-5724`・`5760-5864`、`src/llvm/emitter_expr.rs:29-140`（`FunctionEmitter::new`）・`5945-5963`、`src/parallel_report.rs:661-748`、`src/main.rs:778-803`。

## 目的

1. 関数のコールバックが特殊化されるかどうかを、その関数の本体だけで決まるようにする。プログラム全体の上限に達するのは、今の 16 倍の件数からにする。
2. 打ち切った呼び出しを、利用者が調べられるようにする。
3. 予算の中に収まるプログラムの出力 IR を変えない。

## 着手条件と停止条件

### 着手条件

- [PW06](_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) が `done` であること。
- 「現状と計測」の生成プログラムの before（関数ごとの実行命令数、`-O0 --emit llvm` のコンパイラの命令数と IR の大きさ、既定の `-O3` のビルド時間）を、同じ計測機で `target/perf/PR73-before` に取ってあること。

### 停止条件

- **S1**: 予算の中に収まるプログラム（要求が本体ごとに 256 件以下、全体で 1,024 件以下）の出力 IR が、変更の前後でバイト一致しない場合。`examples/` と `benchmarks/algorithm` の 6 プロジェクトの `--emit llvm` で比べる。
- **S2**: 生成プログラム（1,100 個の関数）の既定の `-O3` のビルド時間（専用の計測機、9 サンプルの中央値）が、before より 15% を超えて増える場合。全体の上限を 4,096 に下げて測り直し、値と理由を記録する（D2）。
- **S3**: 同じプログラムを 2 回出力した IR が一致しない場合、または関数の並列出力（64 関数以上）と逐次の出力で、特殊化される呼び出しが変わる場合。
- **S4**: `benchmarks/run-build.mjs` の合成 200 モジュールの `build`（`O0`・`O3`）が、同じ計測機の 9 サンプルの中央値で 2% を超えて遅くなる場合。

## 現状と計測

コードの現状（HEAD `83f62df9`）:

- `Specializations`（`src/call_specialization.rs:53-66`）は、要求の列 `requests`、キーから番号への表 `keys`、打ち切りの印 `refused` を持ちます。`request`（`:203-216`）は、同じキーなら同じ番号を返し、`requests.len() == MAX_SPECIALIZATIONS` なら `refused = true` にして `None` を返します。
- 要求を出す箇所は 6 つです: `src/llvm/emitter_expr.rs:5951`・`6540`、`src/llvm_bulk.rs:3119`・`3466`、`src/llvm_parallel.rs:111`、`src/llvm.rs:6570`。どれも `request_symbol`（`src/call_specialization.rs:223-229`）を通り、`None` のときは汎用の経路へ戻ります。
- `Specializations` は、プログラム全体の出力の最初に 1 回作られます（`src/llvm.rs:3612`）。codegen unit は、出力した後の IR を分けて作るので（`emit_units`、`src/llvm.rs:1299-1341`）、特殊化される呼び出しは unit の境界に依存しません。
- 関数が 64 個以上のプログラムは、関数を並列に出力します（`src/llvm.rs:3640-3648`）。出力のスレッドは関数ごとに空の `Specializations` を持ち（`worker_clone`、`src/call_specialization.rs:172-183`）、要求を `DeferredOp::Specialization` として後決めにします（`src/llvm.rs:5442-5453`）。まとめる側（`merge_worker_chunk`、`:5830-5835`）が関数の順に `request` を呼び、`None` が返ると並列の出力を捨てます（`:3719-3731`）。
- 予算を使い切ると、プログラム全体をもう 1 回、逐次で出力します（`src/llvm.rs:2845-2863`、`Drain::DepthFirst`）。2 回目は、関数と、その関数が名前を挙げる関数を深さ優先の順に並べ（`reference_order`、`src/call_specialization.rs:256-280`）、各関数のワーカーを直後に出力します。到達の順が早い関数から予算を取り、残りの関数は汎用の経路になります。
- 同じ生成関数の統合（PB15、`src/driver.rs:4688`）は、出力した後の IR の文字列に対する処理です。予算は、統合の前の要求の件数で使われます。
- `refused` を読むのは `exhausted`（`src/call_specialization.rs:219-221`）だけで、利用者への出力はありません。

計測の条件: 2026-12-17、Apple M1 Max、macOS（Darwin 27.2.0）、`target/release/tsuzuri`（`tsuzuri 2026.12.14+stable.1`、HEAD `83f62df9`）、Apple clang 21.0.0。実行命令数は `/usr/bin/time -l` の値から、準備だけの実行の値を引き、走査した要素数で割りました。各 1 回の実行で、計測中の負荷平均は 100〜175 でした。プログラムは作業ディレクトリのスクリプトで生成しました（リポジトリには入っていません）。形は次のとおりです。

- **共有の高階関数**: `def my_fold :: own ('s -> i64 -> 's) -> own 's -> ref [i64] -> 's`。小さい版は、`for v in xs do acc = f acc v` の 1 つのループです。大きい版は、`f` を 4 回呼ぶ `while` と、残りを回す `while` を持ちます（`f` の呼び出しが 5 か所）。
- **関数**: `def kernelI :: own i64 -> own i64 -> ref [i64] -> i64 = \a b xs -> my_fold (\acc v -> acc + v * a + b + I) 0 xs` を `I = 0..N-1` で並べ、`main` が引数の番号の関数を 100 万要素の配列に 10 回かけます。

結果:

- **打ち切りの位置**: 呼び出し 1 か所が 2 件の要求を出します（ラムダ式で特殊化した `my_fold` と、そのワーカーが要求する、捕捉を借りるラムダ式のワーカー）。`N = 1100` では、`kernel0`〜`kernel511` が特殊化され、`kernel512` 以降は汎用の経路になりました。ワーカーは 1,024 個です。
- **出力 IR の違い**: 特殊化された呼び出しは、環境を入口の `alloca` に置き、ワーカーを直接呼びます。打ち切られた呼び出しは、環境を `@tz.alloc` で確保し、汎用の `my_fold.$mono` を呼びます。汎用の本体は、1 要素ごとに部分適用の環境を 1 回確保し、記述子を通す間接呼び出しを 2 回します。
- **確保の回数**（`--allocator counting`、1,000 要素を 10 回。小さい版は `-O0` と `-O3`、大きい版は `-O3` で測り、同じ値）: 特殊化された関数は 0 回、打ち切られた関数は 10,010 回（1 要素に 1 回と、呼び出しに 1 回）。

| 版・構成 | 手続型のループ | 特殊化された関数 | 打ち切られた関数 |
| --- | ---: | ---: | ---: |
| 小さい版、`-O0`（1 要素あたりの命令数） | 12.8 | 26.7〜26.8 | 166.9〜167.1 |
| 小さい版、既定の `-O3` | 3.0 | 3.1〜3.2 | 2.9〜3.0 |
| 大きい版、既定の `-O3` | 2.94 | 5.24〜5.30 | 91.1〜91.7 |

- 小さい版の `-O3` では、LLVM が汎用の `my_fold` を各関数へインライン化し、確保と間接呼び出しを消します。差が出るのは、LLVM が汎用の関数をインライン化しないときです。大きい版では、打ち切られた関数は特殊化された関数の 17 倍の命令数になりました。
- **ほかのモジュールの影響**: 大きい版で `N = 400` のプログラム（ワーカー 802 個、全関数が特殊化される）に、モジュール `Extra.tz`（ラムダ式を 1 つ渡す関数が 200 個。`main` がループの前に呼ぶ）を足すと、ワーカーは 1,024 個になり、`Main.tz` を変えていないのに `kernel312`〜`kernel399` が汎用の経路になりました。`kernel399` は 5.58 から 91.3 命令（16 倍）になりました。
- **コンパイル時間**（小さい版、`build -O0 --emit llvm` のコンパイラの実行命令数）: `N = 510`（ワーカー 1,022 個）は 3.77 G、`N = 512`（使い切る）は 4.84 G（+29%）。`TSUZURI_TIME_PASSES` の `emit` は、`N = 500` が 79〜120 ms、`N = 520` が 169〜278 ms でした（各 4 回。負荷のある計測なので参考値）。使い切ると出力が 2 回になるためです。
- **IR の大きさ**: ワーカーの IR は、平均 0.7 KB、中央値 1.0〜1.2 KB です。`N = 500`（ワーカー 1,002 個）では、IR 3.97 MB のうち 697 KB（17.6%）がワーカーでした。
- **リポジトリのプログラム**（`-O0 --emit llvm` で数えたワーカー）: `benchmarks/algorithm` の `regex`・`deflate`・`dijkstra` の `tsuzuri_fp` は 70・45・31 個、`regex` の `tsuzuri` は 12 個、`benchmarks/apps` は 16 個。1 つの本体が直接出す要求は最大 7 件（`Deflate.emit_block`）、1 つの関数からワーカーをたどって届く範囲は最大 12 件（`Deflate.build_huffman_codes`）でした。利用者定義のビルダーの計算式は、2 段の `let!` で 5 個、6 段で 13 個のワーカーを使い、本体が直接出す要求は 1 件です（残りはワーカーが出します）。PR03 は 1 連鎖を約 8 個と記録しています。

[PX08](PX08-paired-style-benchmarks-and-special-case-ledger-test.md) は、同じ打ち切りを、自己末尾再帰の高階関数で測っています（`budget-first`・`budget-last`・`budget-deep`）。そこでは、打ち切られた最後の関数は `-O3` で手続型の 6.87 倍になり、200,000 要素からスタックを使い切って止まります（特殊化されない再帰はループにならないため）。関数が 900 個で予算に収まるプログラムでは、同じ関数が 1.01 倍で完走します。

測っていないこと: 上限を上げた後のビルド時間と IR の大きさ（コンパイラを変えないと測れません。S2 で判定します）、Clang の側の時間、WebAssembly での実行命令数。

## 変えてはいけない意味

1. 打ち切った呼び出しの意味を変えない。評価順序、トラップ、解放の回数と順序は、汎用の経路（今の打ち切りの経路）と同じにする。
2. 予算の中に収まるプログラムの出力 IR を変えない（S1）。
3. 出力 IR は決定的に保つ。特殊化される呼び出しは、並列の出力と逐次の出力、codegen unit の分け方、`--lto` の指定で変わらない。
4. 報告は、プログラムの意味と終了コードを変えない。`--report` のない `check` と、`build`・`run`・`test` の既定の出力を、Phase 1 では変えない。
5. Native と WebAssembly（`wasm32`・`wasm64`）で同じ規則にする。

## 仕様

### Phase 1: 本体ごとの予算、全体の上限、報告

**予算**:

- `MAX_SPECIALIZATIONS` を 16,384 にする（全体の上限）。`MAX_SPECIALIZATIONS_PER_BODY = 256` を足す（本体ごとの予算）。
- 「本体」は、`FunctionEmitter::new` で作る出力の単位である（関数、持ち上げたラムダ式、特殊化ワーカー、`tz.apply.*` のアダプタ、ホスト ABI のラッパー）。
- 本体は、自分が出した要求のキーの集合を持つ。集合にないキーの要求は、集合が 256 件のとき拒否する。集合にあるキーの要求は、数えずに通す。ほかの本体がすでに同じキーを要求していても、自分の集合に入れて数える（本体の結果を、ほかの本体から独立にするため）。
- 本体ごとの予算を通った要求は、今と同じく全体の `request` へ進む。全体が 16,384 件に達したときの動作（2 回目を深さ優先で出力する）は変えない。
- 呼び先ごとの件数の上限は設けない（D3）。

**記録**:

- 拒否のたびに、`Refusal { caller, callee, limit }` を 1 件記録する。`caller` は要求を出した本体の関数 id、`callee` はキーの `function`、`limit` は `Body`（本体ごとの予算）か `Program`（全体の上限）。
- 出力の結果として、`SpecializationStats { workers, refusals, exhausted }` を返す。`workers` は採用した出力の `requests.len()`、`refusals` は採用した出力の記録（1 回目を捨てたときは、2 回目の記録だけ）。

**報告**（`tsuzuri check PATH --report specialization [--json]`）:

- `--report` の値に `specialization` を足す。`parallel` と同じく `check` だけで使え、1 回の実行に指定できる `--report` は 1 つである。`--contracts prove` とは組み合わせられない（同じ標準出力を使うため。`E2000`）。
- 検査が通った後、既定のビルドと同じ構成（Native、入口があれば実行ファイル、なければライブラリ）でコード生成を 1 回行い、IR を捨てて、結果を標準出力に書く。検査が失敗したとき、`--deny-warnings` で終了コード 1 になるときは、報告を出さない。
- テキストの形:

  ```text
  specialization report: 512 workers, 44 refused calls (limits: 256 per function, 16384 per program)
  Main.tz:3:1: refused: 44 calls in Main.probe to Main.apply keep closure calls (function limit)
  ```

  項目は、`(caller, callee, limit)` ごとに 1 行にまとめ、件数を出す。位置は `caller` の関数の `span` の先頭、名前は `qualified_name` である。`caller` が持ち上げたラムダ式やワーカーのときは、`origin.parent` をたどって、モジュール名が `$` で始まらない関数の位置と名前を使う。行は、関数 id、`callee` の id、`limit` の順に並べる。
- JSON の形（JSON Lines。1 行目が見出し）:

  ```json
  {"schema":"tz-report-specialization/1","workers":512,"refused":44,"function_limit":256,"program_limit":16384}
  {"kind":"refused","function":"Main.probe","callee":"Main.apply","count":44,"limit":"function","path":"Main.tz","span":{"start":64,"end":69,"line":3,"column":1,"end_line":3,"end_column":6}}
  ```

  `limit` は `"function"` か `"program"`。`span` のキーは `--report parallel` の JSON と同じにする。

### Phase 2（任意）: ビルドの通知

- コード生成で拒否が 1 件以上あった `build`・`run`・`test` は、標準エラーにツールの通知を 1 行出す（`--json` のときは、既存の `W2001`・kind `tool_notice` の JSON）。終了コードは変えない。
- 文言: `callback specialization budget refused N calls, which keep closure calls; run 'tsuzuri check --report specialization' for the list`。

## 設計

- **本体ごとに数える理由**: 利用者定義のビルダーの連鎖は、本体が 1 件を要求し、残りをワーカーが要求します。関数からたどって届く全体を数える方式は、キーを共有するワーカーの中の要求をどの関数に付けるかで、関数どうしの独立が崩れます。本体が直接出す要求だけを数えれば、判定は本体の中で閉じ、並列の出力のスレッドでも同じ結果になります。連鎖の長さはソースの入れ子で決まり、キーの総数は全体の上限が抑えます。
- **データ構造**（`src/call_specialization.rs`）: `Specializations` に `limits: Limits`（`per_body`・`program`。`Copy`）、`body: usize`、`body_keys: BTreeSet<Specialization>`、`refusals: Vec<Refusal>` を足す。`begin_body(function)` は `body` を置き換え、`body_keys` を空にする。`worker_clone` は `limits` を写し、ほかは空にする。
- **判定の場所**: `request_symbol` の先頭で本体ごとの予算を判定する。後決めの枝（`globals.deferred` があるとき）も、判定の後に `DeferredOp::Specialization` を積む。`request` は全体の上限だけを見る（`merge_worker_chunk` は `request` を直接呼ぶので、本体ごとの予算を二重に数えない）。逐次の出力で `request` が `None` を返したときは、`request_symbol` が `limit: Program` の記録を足す。
- **`begin_body` を呼ぶ場所**: `FunctionEmitter::new`（`src/llvm/emitter_expr.rs:29`）。`FunctionEmitter` は `&mut Specializations` を持つので、2 つが同時に生きることはなく、入れ子の心配はありません。
- **並列の出力**: `WorkerFunctionChunk`（`src/llvm.rs:5552-5568`）に `refusals: Vec<Refusal>` を足し、`emit_function_worker` が出力のスレッドの `Specializations` から移す。`merge_worker_chunk` が、関数の順に本体側の `refusals` へ足す。逐次の出力と同じ順になります。
- **結果の受け渡し**: `emit_program_in_sections`・`emit_program_in`・`emit_program_sections_direct` の `exhausted: &mut bool` を `stats: &mut SpecializationStats` に置き換える（`src/llvm.rs:3295-3332`・`3719-3731`・`3813`・`5371-5403`）。呼び出し側（`:1286`・`:1691`・`:2833-2863`）は、今と同じく `stats.exhausted` を読む。
- **上限を試験で小さくする口**: `Instrumentation`（`src/llvm.rs:2615`。`Copy`）に `specialization_limits: Option<Limits>` を足し、`None` のときは既定値を使う。`src/llvm/tests.rs` の単体テストが、小さい上限で 2 回目の出力を確かめる。公開の API と CLI には出さない。
- **報告の入口**: `src/llvm.rs` に `pub fn specialization_report(module: &CheckedModule) -> Result<SpecializationStats, Diagnostic>` を足す。`module.entry` があれば `Entry::Console`（`executable_roots`・`normalize_names` を真にする）、なければ `Entry::Library` で `emit_program_tracked_with_reachability` と同じ経路を通し、採用した出力の `stats` を返す。表示は新しい `src/specialization_report.rs`（`build`・`render_text`・`render_json`。`src/parallel_report.rs` と同じ分け方）に置き、`src/lib.rs` に `pub mod specialization_report;` を足す。
- **CLI**: `src/main.rs` の `report_parallel: bool` を、`report: Option<Report>`（`Parallel`・`Specialization`）に置き換える。エラーの文言の `supported: parallel` を `supported: parallel, specialization` にする。
- **Phase 2**: `src/llvm.rs` にスレッドローカルの値（拒否の件数）を置き、採用した出力の後に書く。`driver::build_complete_keyed`（`src/driver.rs:4160`）は、`messages` を作った後（`:5280` 付近）にこの値を取り出して、1 件以上なら文言を足す。`LAST_ARTIFACT_KEY`（`:4171`）と同じ形です。

## 実装手順

### Phase 1

1. before を取る。`node benchmarks/run-styles.mjs target/release/tsuzuri --only budget-first,budget-last,budget-deep --metrics target/perf/PR73-before`（PX08 が完了しているとき）。「現状と計測」の形の生成スクリプトを `target/scratch/PR73/` に書き、`N = 400`・`510`・`512`・`1100` を生成する。`TSUZURI_CACHE_DIR` を構成ごとに分け、`/usr/bin/time -l target/release/tsuzuri build <dir> -O0 --no-kg --emit llvm -o <file>` の命令数と IR の大きさ、既定の `-O3` のビルド時間（9 サンプル）、実行ファイルの関数ごとの命令数を `target/perf/PR73-before` に控える。`examples/` と `benchmarks/algorithm` の 6 プロジェクトの `--emit llvm` の出力を保存する（S1 の比較用）。`node benchmarks/run-build.mjs target/release/tsuzuri --out target/perf/PR73-before-build --sizes 200 --languages tsuzuri --variants build` も取る（S4 の比較用）。
2. `Limits`・`Refusal`・`begin_body`・`request_symbol` の判定を足し、`FunctionEmitter::new` から `begin_body` を呼ぶ。確認: `cargo nextest run --locked --test suite_codegen call_specialization::`（期待値を変えるテストは手順 5 で直す。ここでは、変えないテストが通ること）。
3. `WorkerFunctionChunk` に `refusals` を足し、`exhausted` を `SpecializationStats` に置き換える。`Instrumentation` に `specialization_limits` を足す。確認: `cargo clippy --workspace --lib --bins -- -D warnings`。
4. `MAX_SPECIALIZATIONS` を 16,384 にする。確認: 手順 1 の保存した IR と、変更後の `--emit llvm` の出力がバイト一致する（S1）。
5. 既存のテストを直す（「テスト計画」の「既存のテストへの影響」）。単体テストを `src/llvm/tests.rs` に足す。確認: `cargo nextest run --locked --test suite_codegen call_specialization::`、`cargo nextest run --locked --lib specialization_limits`、`cargo nextest run --locked --test suite_stdlib arrays::pr39_array_fold_pipeline_falls_back_cleanly_past_specialization_limit`、`node tests/computations.mjs target/debug/tsuzuri`。
6. `specialization_report`、`src/specialization_report.rs`、`--report specialization` を足す。確認: `cargo nextest run --locked --test suite_codegen specialization_report::`、`cargo nextest run --locked --bin tsuzuri parses_report`、`cargo nextest run --locked --test suite_concurrency parallel_report::`（`--report parallel` が変わらないこと）。
7. after を取り、S2・S4 を判定する。`node benchmarks/run-build.mjs target/release/tsuzuri --out target/perf/PR73-after-build --sizes 200 --languages tsuzuri --variants build` を before と比べる。
8. 文書を更新する（「ドキュメント」）。確認: `node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs`。

### Phase 2

1. スレッドローカルの値と、`build_complete_keyed` の通知を足す。確認: 本体ごとの予算を超えるプログラムの `tsuzuri build` の標準エラーに通知が 1 行出ること、`--json` で `W2001` の JSON になること、予算の中のプログラムの標準エラーが変わらないこと（`tests/specialization_report.rs` に足す）。

## テスト計画

- `src/llvm/tests.rs`（単体。小さい上限を `specialization_limits` で渡す）:
  - `specialization_limits_per_body_refuse_in_source_order`: 上限を本体 4 件にして、6 か所の呼び出しを持つ関数を出力する。先頭の 4 か所が `@tz.specialized.` を呼び、残りの 2 か所が汎用の関数を呼ぶこと。`refusals` が 2 件で、`limit` が `Body` であること。
  - `specialization_limits_program_ceiling_completes_first_functions`: 全体の上限を小さくして、2 回目の出力（深さ優先）で、先に到達する関数の連鎖が完成し、後の関数が汎用の経路になること。`refusals` の `limit` が `Program` であること。
  - `specialization_limits_parallel_and_sequential_agree`: 64 個以上の関数を持つプログラムで、並列の出力の IR と `refusals` が、逐次の出力（`Drain::InRequestOrder` を 1 スレッドで）と一致すること。
- `tests/call_specialization.rs`（既存のテストへの影響）:
  - `specialization_budget_falls_back_instead_of_growing_unbounded`（189 行）: 1 つの関数に 520 か所の呼び出しがある。期待値を「`probe` の本体で `@tz.specialized.` を呼ぶ箇所が 256 件（`MAX_SPECIALIZATIONS_PER_BODY`）」に変える。ワーカーの総数 1,024 の検査は外す。
  - `exhausted_worker_budget_completes_chains_instead_of_cutting_all_of_them`（598 行）: 600 連鎖は新しい上限に収まる。`step0`・`step50`・`step599` の連鎖がすべて完成すること（`reachable_workers`）に変える。使い切る場合の検査は、上の単体テストへ移す。
  - `pr55_soundness_regressions_borrowed_records_early_return_match_move_and_deref` の 2 番目（1058 行）: 1,030 個の関数で全体の予算を使い切っていた。テストの本体に、別々のラムダ式を渡す `run_one` の呼び出しを 256 か所置いてから `outer m 5` を呼ぶ形に変え、本体ごとの予算の打ち切りで同じ経路（借用したクロージャのフィールドを複製して渡す）を通す。
- `tests/computations.mjs:432`: 300 連鎖が「ワーカー 1,024 個」になる検査を、全連鎖の結果の検査だけにする（値の検査は今のまま）。
- `tests/arrays.rs` の `pr39_array_fold_pipeline_falls_back_cleanly_past_specialization_limit`（904 行）: 1 つの本体に 1,026 か所あるので、本体ごとの予算で打ち切りを通る。変更なしで通ること。
- `tests/specialization_report.rs`（新規。`tests/suite_codegen.rs` に `#[path = "specialization_report.rs"] mod specialization_report;` を足す。`tests/parallel_report.rs` と同じく `env!("CARGO_BIN_EXE_tsuzuri")` を呼ぶ）:
  - 一時ディレクトリに、300 か所の呼び出しを持つ関数を書く。`check --report specialization` の見出しが `44 refused calls`、項目が 1 行で件数 44・`function limit` であること。`--json` の 1 行目の `schema` と、2 行目の `count`・`limit`・`span` を確かめる。
  - 予算の中のプログラムは、見出しが `0 refused calls` で、項目がないこと。
  - `build --report specialization`、`--report` の 2 回の指定、`--contracts prove` との併用が、終了コード 2 の `E2000` であること。
- `src/main.rs` の `parses_report_parallel`（7671 行）に、`specialization` の解析と、未知の値の文言を足す。
- 実行のテスト: 300 か所の呼び出しを持つプログラムを、Native の `-O0`・`-O3` と `wasm32` で実行し、結果が JavaScript の BigInt で計算した値と一致すること（`tests/computations.mjs` の `budget` の検査と同じ形。今の検査がこれに当たるので、通ることを確かめる）。

## ドキュメント

- [docs/language/07-diagnostics.md](../docs/language/07-diagnostics.md) の `--report` の段落に、`specialization` の値、報告の形、JSON の `schema` を足す。Phase 2 を入れるときは、`W2001` の行に通知を足す。
- [docs/architecture/01-overview-and-principles.md](../docs/architecture/01-overview-and-principles.md) の `src/call_specialization.rs` の行の「予算（1,024 個）」を、本体ごとの 256 件と全体の 16,384 件に書き換える。`src/specialization_report.rs` の行を足す。
- [docs/architecture/04-ownership-and-lowering.md](../docs/architecture/04-ownership-and-lowering.md) の「継続の特殊化」に、予算の数え方と、打ち切りの記録を書く。
- `README.md` の CLI の書式（`[--report parallel]`）と、オプションの表の `--report parallel` の行を、`parallel|specialization` に直す。`src/main.rs` の `--help` も同じにする。
- `Tsuzuri-Reference` の `docs/compiler/cli.md`（`--report parallel` の節）と `docs/compiler/options.md`（`--report` の行）を同じ内容にする。
- Wave の締めくくりで `docs/language.md`・`docs/architecture.md` を再合成する（`node scripts/gen-docs.mjs`）。

## 受け入れ条件

- [ ] 「現状と計測」の `N = 400` に `Extra.tz` を足したプログラムで、`kernel399` が特殊化され、1 要素あたりの命令数が `Extra.tz` のないプログラムの 1.05 倍以内になる。（親統合ブランチの `--release` 計測で検証）
- [ ] `N = 1100` のプログラムで、全関数が特殊化され、`kernel1099` の 1 要素あたりの命令数が `kernel0` の 1.05 倍以内になる（起票時は、大きい版で 17 倍）。（親統合ブランチの `--release` 計測で検証）
- [ ] PX08 の `budget-last` の `last` の比が、`budget-first` の `first` の比の 1.05 倍以内になり（起票時は 6.87 と 1.01）、`budget-deep` の `last` が `-O3` で完走する。`-O0` の完走は [PR69](PR69-self-tail-loop-normalization-before-analyses.md) の範囲で、このチケットの条件にしない。（親統合ブランチの `--release` 計測で検証）
- [x] 予算の中に収まるプログラムの出力 IR が、変更の前後でバイト一致する（S1）。（`PR67` の既定変更を分離するため `TSUZURI_TAG_FACTS=off` で比較し、15/15 プロジェクト完全一致）
- [x] 1 つの本体に 257 件以上の要求があるプログラムで、ソースの順に先頭の 256 件が特殊化され、`check --report specialization` が残りの件数を報告する。
- [x] 並列の出力と逐次の出力、同じ入力の 2 回の出力で、IR と報告が一致する。
- [ ] `N = 1100` の既定の `-O3` のビルド時間が S2 の範囲に、`benchmarks/run-build.mjs` が S4 の範囲に収まる。値を完了の記録に書く。（親統合ブランチの `--release` 計測で検証）
- [x] `--report parallel` の出力、`--report` のない `check` の出力が変わらない。

## 落とし穴

- `request_symbol` の後決めの枝は、常に名前を返します。本体ごとの予算の判定をこの枝より前に置かないと、並列の出力だけが予算を無視します。
- `merge_worker_chunk` で本体ごとの予算をもう一度数えないでください。出力のスレッドがすでに数えています。
- 1 回目の出力を捨てたときは、1 回目の `refusals` も捨てます。`Specializations` は出力ごとに作り直されるので、結果を 2 回目の値で置き換えるだけで足ります。
- 報告のためのコード生成は、ビルドキャッシュを読み書きしません。`check` が知識グラフを書く動作も変えないでください。
- 既存のテストの期待値は、上限の定数と件数の式から決めます。変更後のコンパイラの出力を写さないでください（`_features/GUIDE-LITE.md` の規則 10）。
- `Instrumentation` は `Copy` です。`Limits` を `Copy` にしないと、2 回の出力に渡せなくなります。

## 対象外

- 簡約による要求そのものの削減（[PR70](PR70-typed-ir-simplifier-inlining-and-case-of-known-constructor.md)）。
- 単相化の上限（`polymorph::MAX_SPECIALIZATIONS = 65,536`、`E1017`）。別の上限で、このチケットでは変えない。
- ワーカーの本体の大きさで重みを付ける予算。件数で足りなくなったとき（S2 に当たるとき）に検討する。
- 新しい警告コード。打ち切りは最適化の結果で、ソースの誤りではない。`--deny-warnings` のビルドが、依存パッケージの更新だけで失敗する原因になるので足さない。足す案は要承認とする。
- 再帰する高階関数の特殊化の対象を広げること。起票時の調査で、コールバックを既定（借用）で受けて自分を 2 回呼ぶ再帰の高階関数は、予算の中でも特殊化されなかった（プログラム全体でワーカー 2 個）。原因は調べていない。予算とは別の問題である。

## 決定事項

- **D1**（委任で決定）: 予算は、本体が直接出す要求を、本体ごとに 256 件まで数える。リポジトリのプログラムの最大は 7 件で、その 36 倍である。1 つの関数に別々のコールバックを 256 か所まで書ける。関数からたどって届く全体を数える方式は、関数どうしの独立が崩れるので採らない（「設計」）。
- **D2**（委任で決定）: 全体の上限は 16,384 件にする。起票時の計測では、ワーカーは IR の 9〜18% で、1 個あたり平均 0.7 KB である。上限に達したときのワーカーの IR は約 11〜19 MB になる。ビルド時間は測れていないので、S2 に当たれば 4,096 に下げる。PR03 の D5（1,024 と数え方を変えない）は、このチケットで置き換える。PR03 は「上限の引き上げは不要」と記録したが、起票時の再現で、ほかのモジュールのコードが関係のない関数を遅くすることを確かめた。
- **D3**（委任で決定）: 呼び先ごとの件数の上限は設けない。広く使われる高階関数（起票時のプログラムでは、1 つの `my_fold` に 1,100 個の別々のラムダ式）で、出力の順による勝ち負けがもう一度生じるためである。呼び先の本体が大きいときの IR の増加は、全体の上限と S2 で抑える。
- **D4**（委任で決定）: 予算は、同じ生成関数の統合（PB15）の前の件数で数える。統合は出力した後の IR の処理で、出力の途中では結果が分からない。
- **D5**（委任で決定）: 報告は `check --report specialization` にする。`--report parallel` と同じ形で、既定の出力を変えず、ビルドキャッシュに左右されず、同じ入力で同じ結果になる。`TSUZURI_TIME_PASSES` の JSON にキーを足す案は、時間の計測の出力を読む道具（`benchmarks/metrics.mjs`）に影響するので採らない。
- **D6**（委任で決定）: Phase 2 のビルドの通知は、既存の `W2001`（ツールの通知）を使う。PGO のプロファイルが関数に合わなかったときの通知と同じ種類（最適化が一部に効かなかった）で、終了コードと `--deny-warnings` の判定を変えない。Phase 1 だけで閉じてもよい。
- **D7**（委任で決定）: このチケットは [PR70](PR70-typed-ir-simplifier-inlining-and-case-of-known-constructor.md) より先に入れ、PR70 の後の測り直しを条件にしない。PR70 は要求を出す前にクロージャを消すので、同じプログラムの要求は減る。予算の数え方は、残った要求に同じ規則で働く。

## 実装と検証（2026-12-20）

### 実装した Phase と手順

- **Phase 1**:
  - `src/call_specialization.rs`: `MAX_SPECIALIZATIONS` を `16_384` に引き上げ、`MAX_SPECIALIZATIONS_PER_BODY = 256`、`Limits`（`Copy`）、`RefusalLimit`（`Body` / `Program`）、`Refusal { caller, callee, limit }`、`SpecializationStats { workers, refusals, exhausted }`、`Specializations::new_with_limits`、`begin_body`、`stats` を追加した。`request_symbol` の先頭（並列の後決め登録より前）で本体ごとの異なるキー集合を判定し、逐次出力で全体上限により `request` が `None` を返したときは `RefusalLimit::Program` を記録する。
  - `src/llvm/emitter_expr.rs`: `FunctionEmitter::new` の先頭で `specializations.begin_body(function_id)` を呼ぶ 1 行だけを追加した。
  - `src/llvm_forward.rs`: 本体再出力（`Again`）時に `refusals_len` を保存・切り戻し、破棄した試行の拒否記録が重複しないようにした。
  - `src/llvm.rs`: `Limits`・`Refusal`・`RefusalLimit`・`SpecializationStats` を再公開し、`Instrumentation::specialization_limits`、`WorkerFunctionChunk::refusals`、`emit_program_tracked_with_reachability_stats`、`pub fn specialization_report(&CheckedModule)` を追加し、`exhausted: &mut bool` を `stats: &mut SpecializationStats` に置換した。
  - `src/specialization_report.rs`・`src/lib.rs`: `origin.parent` でモジュール名が `$` で始まらない関数へ帰属させ、`(caller, callee, limit)` ごとに集約・整列してテキストと JSON Lines（`tz-report-specialization/1`）を描画するモジュールを追加した（`parallel_report::Sources` を再利用）。
  - `src/main.rs`: `report_parallel: bool` を `report: Option<Report>`（`Parallel` / `Specialization`）に置換し、`--help`・重複／未知／併用エラー検証・`check` の報告出力・`plain_analysis` / `can_use_input_cache` を更新した。
- **Phase 2**:
  - `src/llvm.rs`: スレッドローカル `LAST_SPECIALIZATION_REFUSALS`、`pub fn take_specialization_refusals()`、`specialization_refusal_notice(count)` を追加し、採用した出力（`emit_program_tracked_with_reachability_stats`・`emit_program_sections_direct`）の後に件数を保存する。`specialization_report` は元の値を退避・復元する。
  - `src/driver.rs`（`build_complete_keyed`）: 開始時にクリア、コード生成後に取得し、`!cache_hit && specialization_refusals > 0` のとき `cache.store_entry` の前に `messages` へ追加する（キャッシュヒット時は保存済みの `cached.messages` を再利用し重複させない）。
  - `src/test_runner.rs`: `tsuzuri test`（通常ランナー・単一デバッグランナー）でも拒否が 1 件以上あれば `messages` へ追加し、`W2001` のツール通知を 1 行出力する。

### チケットからの変更点

- `caller_fn.span` は `def probe` 行（3:1）ではなく `fn probe` の関数名（4:4）を指す。仕様どおり `caller` 関数の `span` の先頭を使用する。
- `tests/specialization_report.rs` は edition 2027/2028 の既定規約で `probe` が直接 `apply` を特殊化するよう `def apply :: own (i64 -> i64) -> i64 -> i64` を使用した（借用引数だと 300 個のアダプタ本体が各 1 件を要求し、本体上限に達しない）。
- `src/main.rs` では既存テスト互換のため同一指定時の重複メッセージを `"report parallel specified more than once"` 等に保ち、異なる値（`--report parallel --report specialization`）では `"only one --report may be specified"` を返す。
- `tests/call_specialization.rs` の `specialization_budget_falls_back_instead_of_growing_unbounded` は、`call_specialization` を公開モジュールへ広げずに済む `llvm::Limits::default().per_body` を参照した。
- `S1` は `PR67` の既定変更（全ケース網羅 `switch` の `unreachable` とタグ範囲事実）を分離するため、新バイナリ側で `TSUZURI_TAG_FACTS=off` を指定して `/Users/taz/Documents/github/Tsuzuri/target/perf/PW07-compiler/tsuzuri` と比較した。
- `docs/language.md`・`docs/architecture.md`・`docs/benchmarks.md`・`_features/README.md`・`_perfs/README.md` の再合成と `--release` の S2/S4・PX08 計測は親統合ブランチへ委譲した。

### 実行したコマンドと結果

- `cargo fmt --all -- --check`: 成功（exit 0）
- `node scripts/slot.mjs -- cargo clippy --workspace --all-targets -- -D warnings`: 成功（exit 0）
- `node scripts/slot.mjs -- cargo build --locked --bin tsuzuri`: 成功（exit 0）
- `cargo test --locked --test suite_codegen call_specialization::`: 19 passed; 0 failed
- `cargo test --locked --test suite_codegen specialization_report::`: 4 passed; 0 failed（キャッシュヒット時の 1 回出力も確認）
- `cargo test --locked --lib specialization_limits`: 3 passed; 0 failed
- `cargo test --locked --bin tsuzuri parses_report`: 1 passed; 0 failed
- `cargo test --locked --test suite_concurrency parallel_report::`: 13 passed; 0 failed
- `cargo test --locked --test suite_stdlib arrays::pr39_array_fold_pipeline_falls_back_cleanly_past_specialization_limit`: 1 passed; 0 failed
- `node scripts/slot.mjs -- node tests/computations.mjs target/debug/tsuzuri`: 成功（`-O0`・`-O3` 各 71 native/WASM 結果、3 traps）
- `node scripts/check-cli-docs.mjs --bin target/debug/tsuzuri`: `4 checks, 0 failed`
- S1 バイト一致比較（`-O0 --emit llvm`、`TSUZURI_TAG_FACTS=off`）: `matched=15 skipped=3 failed=0`
  - 一致: `examples/{computations,control,currying,functional,hello,io,point,polymorphism,tzroutines}`, `benchmarks/algorithm/{deflate,dijkstra,regex}/{tsuzuri,tsuzuri_fp}`（全 6 プロジェクト）
  - スキップ（ルート `Main.tz` なし）: `examples/{gpu,native,web}`

### 更新した文書

- `docs/language/07-diagnostics.md`
- `docs/architecture/01-overview-and-principles.md`
- `docs/architecture/04-ownership-and-lowering.md`
- `README.md`
- `_perfs/_completed/PR73-per-function-specialization-budget-and-refusal-report.md`

### 変更したファイル

- `src/call_specialization.rs`
- `src/llvm/emitter_expr.rs`
- `src/llvm_forward.rs`
- `src/llvm.rs`
- `src/specialization_report.rs`（新規）
- `src/lib.rs`
- `src/driver.rs`
- `src/test_runner.rs`
- `src/main.rs`
- `src/llvm/tests.rs`
- `tests/call_specialization.rs`
- `tests/specialization_report.rs`（新規）
- `tests/suite_codegen.rs`
- `tests/parallel_report.rs`
- `tests/computations.mjs`
- `docs/language/07-diagnostics.md`
- `docs/architecture/01-overview-and-principles.md`
- `docs/architecture/04-ownership-and-lowering.md`
- `README.md`
- `_perfs/_completed/PR73-per-function-specialization-budget-and-refusal-report.md`（`_perfs/` から移動）
