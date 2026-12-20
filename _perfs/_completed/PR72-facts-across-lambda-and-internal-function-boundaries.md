# PR72: 範囲の事実を、ラムダ式の境界と内部関数の境界を越えて運ぶ（捕捉した値の事実、閉じた関数の入口の事実、`when` ガード）

| 項目 | 内容 |
| --- | --- |
| ID | PR72 |
| 分類 | 実行速度（範囲解析の変更。Wave 7 の子チケット） |
| 優先度 | P2（`-O3` では、LLVM がインライン化した後に同じ検査を消すので、効果があるのは、インライン化されない関数と `-O0`・`-O1` に限られる。計測は「現状と計測」） |
| 規模 | M |
| 依存 | [PW06](PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md), [PR70](PR70-typed-ir-simplifier-inlining-and-case-of-known-constructor.md), ([PX08](PX08-paired-style-benchmarks-and-special-case-ledger-test.md)), ([PR69](PR69-self-tail-loop-normalization-before-analyses.md)) |
| 後続 | [PR71](../PR71-single-law-stream-fusion-and-state-machine-seq.md), [PW07](../PW07-wave7-general-mechanisms-for-functional-style-parity.md) |
| 関連 | [F12](../../_features/_completed/F12-bounds-check-elimination.md)（境界検査の省略）, [PR02](PR02-integer-ranges.md)（区間とオーバーフローフラグ、audit モード）, [PR10](PR10-bounds-check-assert-mask-and-field-length.md)・[PR15](PR15-loop-slack-margin-bounds-proofs.md)・[PR24](PR24-dynamic-bitmask-else-branch-and-string-vec-bounds.md)・[PR33](PR33-indirect-for-range-and-monotone-shrinking-index-bounds.md)（証明の規則）, [PR55](PR55-generic-pipeline-callback-specialization-and-uncurried-apply.md)（コールバックの特殊化）, [PB07](PB07-incremental-codegen.md)（コード生成単位の object の cache）, [PB20](PB20-dependency-package-analysis-and-object-cache.md)・[PB28](PB28-dependency-body-skipping-in-builds.md)（依存パッケージ）, [A20](../../_features/_completed/A20-effect-summary-and-checked-attributes.md)（`@no_trap`）, [PR73](PR73-per-function-specialization-budget-and-refusal-report.md) |
| 親 | [PW07](../PW07-wave7-general-mechanisms-for-functional-style-parity.md) |
| 状態 | done |
| 起票 | 2026-12-17（関数型と手続型の書き方の対を測った調査に基づく起票。HEAD `83f62df9`、コンパイラ `tsuzuri 2026.12.14+stable.1`。独立レビューは未実施） |
| 承認 | 不要（健全な証明の規則の追加。トラップの有無・種類・位置、評価順序を変えない。証明できないときは今の検査を出力する。Phase 3 だけは `@no_trap` が受理する関数が増えるが、PR10・PR24・PR33 と同じ扱いにする。判断を D1〜D7 に記録する） |
| 改善する劣位 | 範囲解析は関数ごとに走り、関数の外の事実を使わない。持ち上げたラムダ式は別の関数なので、定義した場所で分かっていた事実（捕捉した配列の長さ、捕捉した添字が範囲内であること）を失う。内部の補助関数の仮引数は、本体の `if`・`assert`・`@requires` からしか事実を得ない。`match` の `when` ガードは、`if` と違って事実を与えない。関数型の書き方は小さい関数とラムダ式で組み立てるので、同じ式を 1 つのループの本体に書いた場合には省ける境界検査と、付くオーバーフローフラグを失う |
| 手本にする既存実装 | `src/ranges.rs:601-853`（`enter_condition`・`leave_condition`。条件から事実を入れて戻す）、`src/ranges_flow.rs:169-234`（`prove`）と `1551-1586`（`proves`・`proves_target`）、`src/call_specialization.rs:111-170`（`Specializations::new`: モジュールを 1 回見て、結果を `Arc` で出力のスレッドに配る）、`src/llvm_ranges.rs:126-160`（`arithmetic_flags` と `audit`。audit モードでは、証明をトラップする検査として出力する）、`src/llvm.rs:7870-7902`（`direct_references`: 式が参照する関数の列挙） |
| 主な影響ファイル | `src/ranges_entry.rs`, `src/ranges.rs`, `src/ranges_flow.rs`, `src/llvm.rs`, `src/llvm/emitter_expr.rs`, `src/llvm_control.rs`, `src/llvm_ranges.rs`, `src/effects.rs`, `src/kg/sites.rs`, `tests/bounds_checks.rs`, `tests/integer_ranges.rs`, `tests/codegen_units.mjs`, `docs/language/05-control-and-expressions.md`, `docs/architecture/05-llvm-wasm-and-abi.md`, `docs/architecture/02-build-cache-and-platform.md` |
| 計測対象 | `-O0` の IR の関数ごとの境界検査の個数、最適化後（`clang -O3`）の IR の境界検査の個数、インライン化されない補助関数を呼ぶループの 1 要素あたりの命令数、`TSUZURI_TIME_PASSES=1` の `emit` の時間（`benchmarks/run-build.mjs`）、1 行の編集の後にコンパイルし直す unit の個数（`tests/codegen_units.mjs` の数え方）、[PX08](PX08-paired-style-benchmarks-and-special-case-ledger-test.md) の手続型の種目 |

## 実装者向け早見

- このチケットは、[PR70](PR70-typed-ir-simplifier-inlining-and-case-of-known-constructor.md)（範囲解析の前に、分かっているラムダ式と小さい関数をインライン化する）の後に残る境界を扱います。PR70 がインライン化した呼び出しには、何もしません。
- 仕組みは 1 つです。関数ごとに**入口の事実**（仮引数についての事実）を持ち、範囲解析が本体を歩く前にそれを入れます。入口の事実は、その関数を呼ぶ箇所・作る箇所（**サイト**）での実引数の事実の、共通部分です。
  1. **Phase 1**: ラムダ式を作る箇所 `Closure(L, 捕捉…)` を、`L` の捕捉の仮引数のサイトにする。
  2. **Phase 2**: 閉じた関数（すべての呼び出しが見える内部関数）の直接呼び出しを、全仮引数のサイトにする。
  3. **Phase 3**: `match` の `when` ガードを、`if` の条件と同じく事実にする。
- 入口の事実は、出力だけが使います。効果の要約（`@no_trap`）と知識グラフには渡しません（D2）。Phase 3 は関数の中の事実なので、出力・効果の要約・知識グラフの 3 つが同じ結果になります。
- 入口の事実が正しいことは、audit モード（`TSUZURI_RANGE_FLAGS=audit`）で、関数の先頭に検査を出力して確かめます（D5）。
- [PR69](PR69-self-tail-loop-normalization-before-analyses.md) の Phase 2 が足した `analyze_with_initial` と、初期値を求める歩行を、このチケットの入口の事実の表に置き換えます。
- **最初に読む**: `src/ranges.rs:1-195`・`601-853`、`src/ranges_flow.rs:1-34`・`169-234`・`554-718`・`1551-1586`、`src/closures.rs:1052-1136`、`src/llvm/emitter_expr.rs:214-218`、`src/llvm.rs:3543-3590`・`7870-7902`・`8520-8598`、`src/cache.rs:1088-1099`、`src/effects.rs:3592-3605`、`src/kg/sites.rs:150-175`。

## 目的

1. ラムダ式の本体が、定義した場所で成り立っていた、捕捉した値についての事実を使えるようにする。
2. すべての呼び出しが見える内部関数が、呼び出し側で成り立っている実引数の事実を使えるようにする。
3. `when` ガードの後の腕が、同じ条件の `if` と同じ事実を持つ。
4. 省いた検査のそれぞれに証明があり、事実が得られないときは今の出力になる。

## 着手条件と停止条件

### 着手条件

- [PR70](PR70-typed-ir-simplifier-inlining-and-case-of-known-constructor.md) が `done` であること。PR70 の後の HEAD で「現状と計測」の表を取り直し、まだ検査が残る形だけを対象にする。PR70 の後に検査が残らない形は、このチケットのテストから外す。
- before を `target/perf/PR72-before` に取ってあること。

### 停止条件

- **S1**: audit モードで、入口の事実の検査がトラップした場合。見えていないサイトがある。原因の経路（サイトの数え方、閉じた関数の条件）を直せなければ、その種類の関数に入口の事実を付けるのをやめる。
- **S2**: `benchmarks/run-build.mjs` の合成 1,000 モジュールで、`TSUZURI_TIME_PASSES=1` の `emit` が before より 5% を超えて増える場合。設計の「費用」に書いた 2 つの手段（歩く関数を絞る、解析結果を出力で使い回す）を入れても超えるなら、Phase 2 の対象を絞って報告する。
- **S3**: 1 つの関数の本体だけを編集したとき、コンパイルし直す unit の個数が、合成 1,000 モジュールで before の 2 倍を超える場合。入口の事実が、編集していない関数の IR を変えすぎている。
- **S4**: `-O3` と `-O0`、Native と WebAssembly で結果が違うプログラムが見つかった場合。
- **S5**: [PX08](PX08-paired-style-benchmarks-and-special-case-ledger-test.md) の手続型の種目、または `benchmarks/run-apps.mjs` の種目が、命令数で 2% を超えて増える場合。

## 現状と計測

計測の条件: 2026-12-17、Apple M1 Max、macOS（Darwin 27.2.0）、`target/release/tsuzuri`（`tsuzuri 2026.12.14+stable.1`、HEAD `83f62df9`）、Apple clang 21.0.0、`--no-kg`。各 1 回の実行です。PR70 より前の計測なので、PR70 の後に取り直します。

### 解析の入口と、境界で事実が切れる場所

- `ranges::analyze(module, function, intervals)`（`src/ranges.rs:161-195`）は、1 つの関数の本体だけを見ます。仮引数は `Scan::declare_local` で登録され、値については何も分かりません。呼び出すのは、出力（`src/llvm/emitter_expr.rs:214-218`）、効果の要約（`src/effects.rs:3605`）、知識グラフ（`src/kg/sites.rs:158`）の 3 か所です。
- 証明の歩行 `flow::prove`（`src/ranges_flow.rs:169-234`）は、範囲内と証明した添字の式のアドレスを `RangeFacts::proven` に入れます。3 か所は、同じ集合を読みます。
- ラムダ式の本体は歩きません。`src/ranges_flow.rs:714-715` は次のとおりです。

  ```rust
  // A lambda's body is a function of its own, with facts of its own.
  TypedExprKind::Lambda(..) => {}
  ```

  出力の時点では、`closures::lower` がラムダ式を関数 `$lambda.N` に持ち上げ、元の式を `Closure(id, 捕捉の式…)` に置き換えています（`src/closures.rs:1052-1136`）。持ち上げた関数の仮引数は、捕捉、続いてラムダ式の仮引数の順です（`1087-1088`）。この関数は、ほかの関数と同じく単独で解析されます。`src/ranges.rs` のテスト `lambda_bodies_get_no_facts`（`2306-2321`）が、この動作を固定しています。
- `match` の腕のガードは、式として歩くだけで、条件として入れません（`src/ranges_flow.rs:579-601`。`Step::Visit(guard)` の後は `Step::Guarded` で、`Step::Enter` がない）。出力（`src/llvm_control.rs:1657-1673`）も、ガードで `enter_condition` を呼びません。
- 関数の呼び出しでは、実引数の事実を呼び出し先へ渡しません。呼び出し先の仮引数の事実は、本体の `if`・`assert`・`@requires` から得るものだけです。

### 境界検査の個数

次の対を 1 つのモジュールに書き、関数ごとに境界検査を数えました。

| 対 | 手続型 | 関数型 | `-O0` の IR（手続型 / 関数型） | `clang -O3` の後 |
| --- | --- | --- | --- | --- |
| 捕捉した添字 | `if k >= 0 && k < xs.length then for … xs[k]` | 同じ `if` の中で `Array.fold (\acc v -> acc + v + xs[k]) 0 xs` | 0 / 1 | 同じ（ともに検査なし） |
| 捕捉した表 | `let table = [3, 5, 7, 11]` と `table[xs[i] & 3]` の `for` | `Array.fold (\acc v -> acc + table[v & 3]) 0 xs` | 0 / 1 | 同じ |
| 添字を受け取るラムダ式 | `for i in 0 ..< xs.length do Array.write i (xs[i] * 3 + i) …` | `Array.init xs.length (\i -> xs[i] * 3 + i)` | 読み出しは 0 / 1 | 同じ |
| インライン化される補助関数 | `total + xs[i]` | `def at = \xs i -> xs[i]` を `at xs i` と呼ぶ | 0 / 1（`at` の中） | 同じ |
| インライン化されない補助関数 | `total + xs[i]` | `@inline(never)` を付けた `at_never xs i` | 0 / 1 | 呼び出しと検査が残り、ベクトル化されない |
| `when` ガード | `if i >= 0 && i < xs.length then xs[i] else 0` | `match i with \| k when k >= 0 && k < xs.length -> xs[k] \| _ -> 0` | 0 / 1 | 同じ |

- LLVM がラムダ式と補助関数をインライン化できる場合は、`-O3` で差がありません。差が残るのは、インライン化されない関数です。
- 3 行目（添字を受け取るラムダ式）の読み出しは、このチケットの後も `-O0` で検査が残ります。`Array.init`（`std/Array.tz:84`）は初期化子を、長さと初期化子から配列を作る `new` の式へ渡し、添字を回すループは出力が作ります。`i < xs.length` をラムダ式へ運ぶには、出力が作るループの添字の範囲と、呼び出し箇所の実引数 `xs.length` と、ラムダ式の捕捉 `xs` を対応させる必要があり、対象外にしました（「対象外」の 2・4 項目め）。
- インライン化されない補助関数の命令数（1,000,000 要素を 20 回、準備だけの実行を引いた 1 要素あたり）は、`-O3` で直接のループが 1.00、`at_never` を呼ぶループが 11.96 です。`-O0` では 12.0 と 22.0 です。差の大部分は呼び出しそのものです。検査は、呼び出し先の比較 1 回と分岐 1 回です。検査を省いた後の値は測っていません。

### 調査で挙げた 2 つの種目

- **`Iter` の連鎖**（`Iter.range 0 xs.length |> Iter.map (\i -> xs[i]) |> …`、比 1.65）: `clang -O3` の後の `tz_fp_iter_chain` には、`for` 版にない `@llvm.trap` の分岐が 1 つ残ります（`xs[i]` の検査）。LLVM は全体を 1 つの関数にインライン化していますが、範囲の状態が `RangeIter` のレコードを通るので、添字と長さの関係を証明できません。ラムダ式 `\i -> xs[i]` の `i` の事実は、`RangeIter.next` が返す `Maybe` の中身から来ます。このチケットの入口の事実は、レコードのフィールドと共用体の中身を通る値を追いません。この種目は、[PR71](../PR71-single-law-stream-fusion-and-state-machine-seq.md) が連鎖をカウンター付きのループにした後で、既存の範囲解析が証明します。このチケットの受け入れ条件にしません。
- **再帰の二分探索**（比 1.10）: `while` 版も再帰版も、`-O0` の IR に `sorted[mid]` の検査が残ります。差は範囲事実の差ではありません。このチケットの受け入れ条件にしません。

### キャッシュ

- コード生成単位の object の鍵は、`unit_key(prefix, text, reachability)`（`src/cache.rs:1088-1099`）です。入力は、Clang の識別と引数（`prefix`）、unit の IR のテキスト、PR36 の到達性の印です。ソースとパスは入りません。
- 依存パッケージの unit は、同じテキストなら project をまたいで共有されます（`tests/codegen_units.mjs:1379-1382` の C20）。
- 依存パッケージの未到達の関数は、ビルドで本体を検査せず、出力しません（[PB28](PB28-dependency-body-skipping-in-builds.md)）。出力するモジュールには、到達する関数のすべての本体があります。

## 変えてはいけない意味

1. トラップの有無・種類・位置を変えない。境界検査とフラグは、証明があるときだけ省く・付ける。事実が得られない関数は、今と同じ IR にする。
2. 評価順序、整数の折り返し、解放、所有権と借用を変えない。このチケットは、検査の省略とフラグのほかに IR を変えない。
3. `export` した関数、関数値として使われる関数、テストとベンチマークの入口、`Drop` の実装、`dyn` の表に載る関数など、見えない呼び出し元を持つ関数に、呼び出し側の事実を使わない。
4. 特殊化の有無と予算で、証明の結果を変えない。入口の事実は関数ごとに 1 つで、特殊化したワーカーも同じ事実を使う。
5. 生成 IR を決定的に保つ。出力のスレッド数と順序で結果が変わらない。
6. `@no_alloc`・`@no_copy`・`@terminates` と、Phase 1・2 についての `@no_trap` の検査結果、知識グラフのトラップ箇所を変えない（D2）。
7. Native と WebAssembly、`-O0` と `-O3`、fast バックエンド、分割コード生成で同じ判定にする。

## 仕様

### 入口の事実

関数 `F` の入口の事実は、次の 4 種類の集合です。仮引数は番号で指します。

- **区間**: 64 bit 以下の整数の仮引数 `p` の値の区間。
- **範囲内**: 整数の仮引数 `p` とコレクションの仮引数 `k` について、`0 <= p < len(k)`。
- **長さ以下**: 同じ組について、`p <= len(k)`。
- **長さの下限**: コレクションの仮引数 `k` について、`len(k) >= n`。

コレクションの仮引数は、配列・`Vec`・`string`・`utf8string`、それらへの参照、スライスです（`is_tracked_collection`、`src/ranges.rs:1318-1327`）。事実を使うのは、`p` が不変の仮引数で、`k` の長さが本体の中で変わらないとき（`length_stable`）だけです。

範囲解析は、本体を歩く前に、入口の事実を、関数の全体を囲む条件として入れます。区間は `values`、範囲内は `guards`、長さ以下は `upper_bounds`、長さの下限は `min_lengths` に入ります。

### サイトと共通部分

- 仮引数の位置 `j` の**サイト**は、その位置に値を渡す式です。サイトでの事実は、サイトを含む関数の証明の歩行が、その時点で実引数について証明できる事実です。区間は `interval(実引数)`、範囲内は `proves_target(実引数 k のコレクション, 実引数 p)`、長さ以下は `arrays_bounding_expr` の結果、長さの下限は `min_length` で求めます。
- 入口の事実は、すべてのサイトの事実の共通部分です。区間は全サイトの区間を含む最小の区間、範囲内と長さ以下は全サイトで成り立つ組、長さの下限は最小値です。サイトが 1 つもない位置は、事実なしです。
- **引き継ぎ**: サイトが `F` 自身の中にあるか、`F` と同じ関数から持ち上げたラムダ式（`module` が `$lambda` で、`origin.parent` が `F` と同じ `Some`）の中にあり、位置 `j` の実引数が、ローカル ID が `F` の仮引数 `j` と同じ `Local` であるとき、そのサイトは位置 `j` の共通部分に入れません。同じ値をそのまま渡しているからです。
- `F` と同じ再帰の閉路（直接呼び出しの強連結成分）の中のサイトが、引き継ぎでない値を位置 `j` に渡すとき、位置 `j` は事実なしです。[PR69](PR69-self-tail-loop-normalization-before-analyses.md) の計画でジャンプになる自己末尾呼び出しの、持ち越しの仮引数だけは、入口の事実を初期値として、PR69 の保存の確認にかけます。

### Phase 1: ラムダ式の捕捉

- `Closure(L, 捕捉の式…)` は、`L` の捕捉の位置（`j < capture_count`）のサイトです。捕捉の式は、第 `j` 捕捉の仮引数への実引数として扱います。
- 持ち上げた `let rec` の関数への直接呼び出しは、捕捉の位置のサイトでもあります。グループの中の呼び出しは、引き継ぎの規則で除かれます。
- `L` 自身の仮引数の位置（`j >= capture_count`）は、`L` へのすべての呼び出しが次のどちらかのとき、サイトを持ちます。
  - (α) `Closure(L, …)` が不変のローカルの初期化子で、そのローカルの使用が、引数をすべて渡した呼び出しの呼び出し先だけである。サイトはその呼び出しです。
  - (β) `Closure(L, …)` が、関数 `G`（`FunctionRef::User`。標準ライブラリの関数でもよい）への直接呼び出しの、第 `s` 引数として直接書かれ、`G` の本体で第 `s` 仮引数の使用が、呼び出しの呼び出し先だけである。サイトは、`G` の本体のその呼び出しです。(β) で運ぶのは区間だけです（D3）。
- `is_once`（`tzroutine` の本体）と `owned_captures` の関数には、入口の事実を付けません。

### Phase 2: 閉じた関数

**閉じた関数**は、次をすべて満たす関数です。

- `direct_references`（`src/llvm.rs:7870-7902`）が `F` を挙げる式が、モジュールの全関数の本体の中で、`F` への引数をすべて渡した直接呼び出し（`call_specialization::as_saturated_direct_call` が認める形）の呼び出し先だけである。
- プログラムの入口、`exported`、テスト・ベンチマークの関数、`is_once`、`module.user_drops` の値、Objective-C へ公開した実装、`module.vtables` に載る関数のどれでもない（到達性の根の一覧 `program_reach_plan`、`src/llvm.rs:8520-8598` と同じ種類）。本体が `HostCall` でも `DynDispatch` でもない。
- 標準ライブラリの関数（`origin.module == ModuleOrigin::Std`）でない（D4）。

閉じた関数の直接呼び出しは、全仮引数の位置のサイトです。

### Phase 3: `when` ガード

- `match` の腕にガードがあるとき、腕の本体を、ガードの条件が成り立つ場所として解析・出力します。`if` の `then` 枝と同じ `enter_condition`・`leave_condition` を使います。
- ガードが偽のときに次の腕へ進む経路には、事実を足しません。
- 証明の歩行、出力、効果の要約、知識グラフの 4 か所で、同じ変更をします。

## 設計

### 表を作る前処理

- `src/ranges_entry.rs`（新規。`src/ranges.rs` から `#[path]` で読む）に、入口の事実の型 `EntryFacts` と、モジュール全体の表を作る `entry_table(module) -> EntryTable` を置きます。
- 表は、出力の前に 1 回作り、`Globals` に `Arc` で置きます。場所は、`escape::recursive_functions` を呼ぶところ（`src/llvm.rs:3543`）です。出力のスレッドは、表を読むだけです。対象のモジュールは、出力するモジュール（`ce_inline` と、[PR70](PR70-typed-ir-simplifier-inlining-and-case-of-known-constructor.md) の書き換えの後）です。
- 出力は、`ranges::analyze_with_entry(module, function, intervals, entry)` を呼びます。`ranges::analyze`（効果の要約と知識グラフが呼ぶ）は、入口の事実なしのままです。[PR69](PR69-self-tail-loop-normalization-before-analyses.md) の `analyze_with_initial` は、この関数に置き換えます。

### 順序と停止性

- 「`Y` の本体に `X` のサイトがある」を `Y → X` の辺とするグラフを作ります。サイトの種類は、直接呼び出し、`Closure`、(β) の `G` の本体の呼び出しです。
- グラフの強連結成分を求め、成分を、辺の元の側から順に処理します。成分の中の関数は、関数 ID の順に処理します。
- 1 つの関数の処理は、その関数の入口の事実を確定し、その事実を入れて証明の歩行を 1 回走らせ、歩行の途中で、本体にあるサイトの事実を記録することです。
- 成分の中のサイトは、引き継ぎで除かれるか、その位置を事実なしにするか、PR69 の保存の確認に回るかのどれかです。成分の外から来る事実だけで入口の事実が決まるので、どの関数も 1 回だけ歩きます。反復はありません。
- 決定性: 関数 ID、仮引数の番号、`BTreeMap`・`BTreeSet` だけで順序が決まります。式のアドレスは、所属の判定にだけ使います。

### 資源の上限

- 前処理が歩く型付きノードの合計は、モジュールあたり 8,000,000 個までにします。超えた時点で前処理をやめ、まだ確定していない関数の入口の事実を空にします。
- 1 つの関数のサイトは 1,024 個までにします。超えた関数の入口の事実は空です。
- 関数ごとの歩行は、既存の上限（`NODE_BUDGET`、`STEP_BUDGET`）に従います。上限を超えた関数は、サイトの事実を記録しないので、そのサイトの呼び出し先は、該当する位置が事実なしになります。
- 上限を超えても、診断は出しません。解析は最適化なので、結果を捨てて今の出力へ戻します（GUIDE-LITE の規則 6）。

### 費用

前処理は、サイトを持つ関数の証明の歩行を、出力の前に 1 回余分に走らせます。S2 に当たるときは、次の順に入れます。

1. 歩く関数を絞る。入口の事実を持ちうる関数（閉じた関数と、持ち上げたラムダ式）のサイトを、本体に 1 つも持たない関数は歩かない。
2. 前処理で求めた `RangeFacts` を表に残し、出力が複製して使う。前処理と出力が同じ入口の事実で同じ本体を解析するので、結果は同じです。

### 健全性の確かめ方（D5）

- audit モード（`TSUZURI_RANGE_FLAGS=audit`）では、入口の事実を持つ関数の本体の先頭で、事実を検査として出力します。区間は 2 つの比較、範囲内と長さ以下は長さとの比較、長さの下限は長さとの比較です。偽ならトラップします。トラップの種類は、audit モードの既存の検査（`src/llvm_ranges.rs` の `audit`）と同じにし、新しい `TrapKind` は足しません。
- `node tests/range_flags_audit.mjs` が、既存のスイートをこのモードで走らせます。見えていない呼び出し元が事実を破れば、ここでトラップします。
- proven モードと off モードでは、検査を出力しません。

### コード生成単位と依存パッケージ

- 入口の事実は、関数を出力するときの IR のテキストにだけ影響します（省かれる検査、付くフラグ）。unit に分けた後で、事実を使って IR を変えることはしません。unit の鍵は IR のテキストを含むので、事実が変わった関数の unit は鍵が変わり、古い object を取り違えません。鍵の入力は足しません。
- 規則: **呼び出し側に依存する事実は、その関数を定義する unit のテキストに現れる形でだけ使う**。この規則を [docs/architecture/02-build-cache-and-platform.md](../../docs/architecture/02-build-cache-and-platform.md) の「コード生成単位の object cache（PB07）」に書きます。
- 呼び出し側の編集で共通部分が変わると、呼び出し先の unit もコンパイルし直しになります。その増え方を S3 で測ります。
- 標準ライブラリの関数には入口の事実を付けないので、標準ライブラリの unit のテキストは、利用者のプログラムによって変わりません。
- 依存パッケージの関数は、利用者の関数と同じに扱います。未到達の関数は出力されないので、サイトにも呼び出し先にもなりません。到達する関数の集合が project で違えば、依存パッケージの関数の入口の事実も違い、その unit は共有されません。C20 の検査（同じ関数を使う 2 つの project）は、今と同じく通ります。
- 依存パッケージの要約（PB20 の `.tzs`）は、型検査の入力で、範囲の事実を持ちません。変更しません。

### 特殊化との関係（D3）

- 入口の事実は、特殊化のキー（`Specialization`、`src/call_specialization.rs:27-31`）に入れません。キーに入れると、事実の組み合わせごとにワーカーが増え、予算（`MAX_SPECIALIZATIONS`、[PR73](PR73-per-function-specialization-budget-and-refusal-report.md) の関数ごとの予算）を使います。予算が尽きたかどうかで証明が変わることにもなります。
- (β) のサイトは、`G` の本体の式です。`G` を特殊化したワーカーも、特殊化していない `G` も、同じ式を実行するので、サイトの事実は両方で成り立ちます。
- コールバックの位置を調べる既存の解析（`Specializations::eligible`、`CallbackSlot`）は、出力の中で要求ごとに使われます。前処理は、それを使わず、(β) の条件（第 `s` 仮引数が呼び出し先としてだけ使われる）を自分で調べます。

### 特別扱いの一般化

- [PR69](PR69-self-tail-loop-normalization-before-analyses.md) の Phase 2 は、初期値を、実引数の式の形（0 以上のリテラル、長さの式）で見分けます。Phase 2 の表は、同じ呼び出し箇所を範囲解析の結果で見るので、この見分けは要らなくなります。消す条件は、PR69 の Phase 2 のテストで、境界検査の個数とフラグが同じか、良くなることです。
- `if` の条件と `when` ガードの違いは、Phase 3 でなくなります。
- ループの構文から得る事実（`for` のカウンターなど）と、関数の中の `if`・`assert`・`@requires` から得る事実は、変えません。入口の事実は、それらと同じ 4 種類の事実として入るので、証明の規則は 1 組のままです。

## 実装手順

### 準備

1. before を取る。「現状と計測」の表のプログラムを PR70 の後の HEAD でビルドし、検査の個数と命令数を `target/perf/PR72-before` に置く。`node benchmarks/run-build.mjs target/release/tsuzuri --out target/perf/PR72-before --sizes 1000 --languages tsuzuri` の `emit` の時間も取る。

### Phase 1: ラムダ式の捕捉

2. **入口の事実の型と、解析への入れ方**: `EntryFacts`、`analyze_with_entry`、audit モードの検査を実装する。[PR69](PR69-self-tail-loop-normalization-before-analyses.md) の `analyze_with_initial` を置き換え、PR69 の初期値を `EntryFacts` の区間として渡す。この段では、ほかの入口の事実が空なので、IR は変わらない。手で作った `EntryFacts` を渡す単体テストを `src/ranges.rs` の `mod tests` に足す。確認: `cargo nextest run --locked --lib ranges::`、`cargo nextest run --locked --test suite_codegen tail_recursion::`。
3. **表と順序**: `entry_table`、サイトのグラフ、成分の順の処理、引き継ぎの規則、上限を実装する。サイトは `Closure` と、持ち上げた `let rec` への直接呼び出しだけにする。確認: `cargo nextest run --locked --test suite_numeric bounds_checks::`、`cargo nextest run --locked --test suite_numeric integer_ranges::`、`node tests/range_flags_audit.mjs target/debug/tsuzuri quick`、`node tests/local_recursion_fuzz.mjs target/debug/tsuzuri`。
4. **ラムダ式の自分の仮引数**: (α) と (β) を実装する。確認: 手順 3 のテストと、`cargo nextest run --locked --test suite_codegen call_specialization::`。

### Phase 2: 閉じた関数

5. 閉じた関数の判定と、直接呼び出しのサイトを足す。PR69 の初期値を求める歩行を、表に置き換える。確認: 手順 3 のテストと、`cargo nextest run --locked --test suite_codegen tail_recursion::`、`node tests/codegen_units.mjs target/debug/tsuzuri`。

### Phase 3: `when` ガード

6. `src/ranges_flow.rs` の `Match` の腕に `Step::Enter(guard)` と `Step::Leave` を足す。出力（`src/llvm_control.rs` のガードの後）、効果の要約（`src/effects.rs:2050-2062` と同じ形）、知識グラフ（`src/kg/sites.rs`）に、同じ `enter_condition`・`leave_condition` を足す。確認: `cargo nextest run --locked --lib ranges::`、`cargo nextest run --locked --test suite_numeric bounds_checks::`、`cargo nextest run --locked --test suite_frontend pattern_matching::`、`cargo nextest run --locked --test suite_types effects_trap::`。

### 各 Phase の後

7. Native の `-O0`・`-O3` と `wasm32`・`wasm64` で `node tests/features.mjs` の全 shard と `tsuzuri test --doc std` を通す。`node tests/integer_ranges_fuzz.mjs target/debug/tsuzuri` を通す。
8. after を取り、S2・S3・S5 を判定する。文書を更新する。

## テスト計画

新しいテストは、既存のファイルに足します。期待値は、仕様の規則から手で求めます。

- `src/ranges.rs` の `mod tests`（`cargo nextest run --locked --lib ranges::`）:
  - 4 種類の入口の事実のそれぞれが、該当する添字を証明すること。仮引数が `mut` のとき、コレクションが本体で置き換えられるときは、事実を使わないこと。
  - `when` ガードの後の腕で、添字が証明されること。次の腕では証明されないこと。
- `tests/bounds_checks.rs`（`suite_numeric`。`sites` で `TrapKind::BoundsCheck` の箇所を数える）:
  - 「境界検査の個数」の表の 1・2・4・5・6 行目の関数型の側が、0 個になること（PR70 の後に残る形だけ）。3 行目は、検査が残ること。
  - 事実を使ってはいけない形で、検査が残ること: 呼び出しの 1 つが範囲外になりうる補助関数。`export` した関数。関数を値として渡す、または返すプログラム。`Drop` の実装と `dyn` のメソッド。テストの関数から呼ばれる関数（テストのビルドでは、テストの呼び出しもサイトになる）。標準ライブラリの関数。再帰の中で別の値を渡す位置。捕捉したローカルが `let mut` で、作った後に代入されるラムダ式（捕捉した値の事実は、作った時点の値についての事実であること）。2 か所で作られ、片方でだけ事実が成り立つラムダ式。
  - 上限: サイトが 1,025 個ある関数の入口の事実が空であること。
- `tests/integer_ranges.rs`（`suite_numeric`）: 入口の区間から付くフラグが、audit モードでは検査になること。事実が偽になる呼び出しを足したプログラムでは、フラグが付かないこと。
- `tests/codegen_units.mjs`: 呼び出し側の 1 行を編集して共通部分が変わるとき、呼び出し先の unit がコンパイルし直され、成果物が `--no-cache` のビルドと byte 単位で同じであること。共通部分が変わらない編集では、呼び出し先の unit を再利用すること。
- 決定性: 各テストで IR を 2 回作って比べる（`emitted` が既にそうしている）。
- 実行のテスト: 表の各対を、Native の `-O0`・`-O3` と `wasm32` で実行し、結果が手続型の側と同じであること。

**既存のテストへの影響**（期待値を変えてよいのは、次だけです）:

- `src/ranges.rs` の `lambda_bodies_get_no_facts`: `ranges::analyze`（入口の事実なし）を呼ぶテストなので、変わらない。入口の事実ありの版を、別のテストとして足す。
- `tests/bounds_checks.rs` の `unproven_indices_keep_bounds_guards_and_sites`: 検査が残るとしている 6 つの形は、どれも入口の事実の対象でない（`export` した関数の中の添字）。変わらないことを確かめる。
- `@no_trap` の否定テストのうち、`when` ガードの後の添字を「トラップしうる」としているものがあれば、Phase 3 で受理に変わる。

## ドキュメント

- [docs/language/05-control-and-expressions.md](../../docs/language/05-control-and-expressions.md) の「配列・連結リストとレコード」: 範囲内と証明できる添字の一覧に、`when` ガード、捕捉した値の事実、閉じた関数の実引数の事実を足す。入口の事実が `@no_trap` の検査に使われないことも書く。「効果の表明」に、`when` ガードが `if` と同じに扱われることを書く。
- [docs/architecture/05-llvm-wasm-and-abi.md](../../docs/architecture/05-llvm-wasm-and-abi.md) の「LLVM」: 入口の事実、サイト、閉じた関数の条件、処理の順序、上限、audit モードの検査を書く。
- [docs/architecture/02-build-cache-and-platform.md](../../docs/architecture/02-build-cache-and-platform.md) の「コード生成単位の object cache（PB07）」: 「コード生成単位と依存パッケージ」の規則を書く。
- `Tsuzuri-Reference` の、添字の証明を説明するページ（`loops.md`・`lambdas.md`・`contracts-and-attributes.md`。`境界検査` で検索して確かめる）を同期する。

## 受け入れ条件

- [x] Phase 3: `when` ガードの対が、`-O0` の IR で `if` 版と同じ検査の個数（0 個）になる。
- [x] Phase 2: インライン化されない補助関数の対で、`at_never` の本体の境界検査が、`-O0` で 0 個になる（`-O3` 後の IR および 1 要素あたりの命令数比較は親統合の `--release` 計測で実施）。
- [x] Phase 1: 捕捉した添字と、捕捉した表の対が、`-O0` の IR で境界検査 0 個になる（`@tz.fn.$lambda.*`・`@tz.specialized.*`・`@tz.fn.Main.run` に `@llvm.trap` なし）。
- [x] `node tests/range_flags_audit.mjs target/debug/tsuzuri quick` が通る（入口の事実の検査が 1 回もトラップしない）。
- [x] 上限を超えた関数（サイト 1,025 個）で、入口の事実が空になり境界検査が残る（`site_limit_1025`）。
- [ ] `--release` 計測: `TSUZURI_TIME_PASSES=1` の `emit` と、1 行の編集の後にコンパイルし直す unit の個数が S2・S3 の範囲に収まる（親統合で計測）。
- [ ] `--release` 計測: [PX08](PX08-paired-style-benchmarks-and-special-case-ledger-test.md) の手続型の種目と `benchmarks/run-apps.mjs` が遅くならない（S5。親統合で計測）。

## 落とし穴

- 出力の時点の式は `Closure(id, …)` で、`Lambda(..)` ではありません。`src/ranges_flow.rs:715` の腕は、持ち上げの前の木を歩く場合のためのものです。捕捉のサイトは `Closure` で数えます。
- 持ち上げた関数の捕捉の仮引数は、捕捉したローカルと同じローカル ID を持ちます（`src/closures.rs:1087`）。ローカル ID は、元の関数ごとの番号です。引き継ぎの判定で ID を比べるときは、`origin.parent` が同じであることを先に確かめます。別の関数のローカルが、たまたま同じ番号を持つことがあります。`$export` の橋渡しなど、生成した関数は、親が同じでも番号の付け方が違うので、引き継ぎの対象にしません。
- 値で捕捉した `let mut` のローカルは、作った時点の値の複製です。作った後の代入は、捕捉した値を変えません。サイトでの事実は、`Closure` の時点の事実を使います。
- 借用で捕捉したコレクション（持ち上げた `let rec` の `ref T`）の長さは、借用の間は変わりません。値で捕捉したコレクションは、ラムダ式の環境が所有します。どちらも、`L` の本体の中で `length_stable` であることを、`L` の側で確かめます。
- テストのビルド（`tsuzuri test`）は、到達性の根がテストの関数になります。表は、出力するモジュールごとに作ります。通常のビルドで閉じている関数が、テストのビルドでは、テストからの呼び出しをサイトに持ちます。
- `export` した関数が関数値を返すとき、`closures::lower` は `$export` の橋渡しの関数を足し、元の関数の `exported` を偽にします（`src/closures.rs:661-714`）。橋渡しの本体は、自分の仮引数をそのまま渡す直接呼び出しです。このサイトは、事実なしになります。特別扱いは要りません。
- 効果の要約と知識グラフは、入口の事実を使いません。出力が省いた検査を、知識グラフがトラップ箇所として挙げることがあります。知識グラフの文書に、この差を書きます。
- 出力が、標準ライブラリの関数の呼び出しを自分のループに置き換える経路があります（`src/llvm_escape.rs:18-66` の `is_std_array_fold` などと、PR52 の融合）。この経路では、ラムダ式は `G` の本体を通らずに呼ばれます。置き換えたループは `G` の本体と同じ値を渡すので、(β) の事実は成り立つはずですが、audit モードで確かめます。成り立たない経路が見つかったら、その `G` を (β) から外します。
- (β) の `G` が、第 `s` 仮引数を別の関数へ渡している場合は、(β) を満たしません。`L` の自分の仮引数は事実なしです。捕捉の位置の事実は、その場合も使えます。

## 対象外

- レコードのフィールド、共用体の中身、タプルの要素を通る値の事実（`Iter` の連鎖の添字）。[PR71](../PR71-single-law-stream-fusion-and-state-machine-seq.md) がループの形にする。
- (β) で、長さとの関係を運ぶこと（`G` の仮引数と、呼び出し側の実引数と、ラムダ式の捕捉を対応させる 2 段の読み替え）。計測した種目がない。
- 相互再帰の閉路の中で値が変わる位置の、帰納的な事実。
- 出力がループを直接作る構文と組み込みの高階関数（長さと初期化子から配列を作る `new` の式、`Array.fold` など）が、ラムダ式に渡す実引数の事実。
- 入口の事実を、効果の要約と知識グラフで使うこと（D2）。
- `@requires` を、呼び出し側の事実から推論して付けること。利用者が書いた `@requires` の扱いは変えない。
- 別名とメモリの事実（`noalias`、`!alias.scope`）を、呼び出し側から運ぶこと。持ち上げた関数の仮引数の属性は、[PR69](PR69-self-tail-loop-normalization-before-analyses.md) の Phase 3 が扱う。

## 決定事項

- **D1**（委任で決定）: 入口の事実は、既存の 4 種類の事実（区間、`guards`、`upper_bounds`、`min_lengths`）だけにする。既存の証明の規則がそのまま使え、新しい証明の規則を足さない。
- **D2**（委任で決定）: 入口の事実は、出力だけが使う。`@no_trap` の合否が、離れた場所にある呼び出しの書き方で変わるのを避ける。出力が検査を多く省く向きの差なので、効果の検査は保守的なままである。知識グラフの関数ごとの結果も、ほかの関数の変更で変わらない。
- **D3**（委任で決定）: 入口の事実を、特殊化のキーに入れない。理由は、設計の「特殊化との関係」に書いた。(β) で運ぶのは区間だけにする。
- **D4**（委任で決定）: 標準ライブラリの関数（そこから持ち上げたラムダ式を含む）には、入口の事実を付けない。標準ライブラリの unit のテキストを、利用者のプログラムから独立に保ち、unit の object を project をまたいで使い回せるようにする。利用者のラムダ式を標準ライブラリの関数へ渡す場合の、ラムダ式の側の事実は使う。
- **D5**（委任で決定）: 入口の事実を、audit モードの検査として出力する。閉じた関数の条件は、出力が暗黙に呼ぶ関数の一覧に頼る。一覧に漏れがあっても、audit モードのスイートで見つかるようにする。
- **D6**（委任で決定）: 再帰の閉路は、引き継ぎの規則と、PR69 の自己末尾のループだけを扱い、反復による不動点の計算をしない。どの関数も 1 回だけ歩くので、費用の上限が決まる。
- **D7**（委任で決定）: Phase 3 は、関数の中だけの変更で、Phase 1・2 の前処理に依存しない。Phase 1・2 より先に、単独で実装してよい。

## 実装と検証（2026-12-20）

### 実装内容（Phase 1・Phase 2・Phase 3）

- **Phase 1（入口の事実基盤とラムダ式境界）**:
  - `src/ranges_entry.rs`（新規、`src/ranges.rs` から `#[path]` で読み込み）に `EntryFacts`・`EntryTable`・`entry_table` を実装。
  - `SiteMode`（`Closure` / `DirectCall` / `LocalCall`）に基づくサイトグラフ、反復 Tarjan SCC によるソース優先トポロジカル順、同一 `origin.parent` の `$lambda` 同士の引き継ぎ除外、`TOTAL_NODE_BUDGET = 8_000_000`・`MAX_SITES = 1_024`、`NODE_BUDGET`・`STEP_BUDGET` 超過時の記録破棄を実装。
  - `(α)`（不変局所束縛の飽和呼び出し）および `(β)`（直接呼び出し先仮引数が飽和呼び出し先としてのみ使用される場合の区間限定コールバック、D3）を実装。`is_once`・`owned_captures`・`ModuleOrigin::Std` は除外（D4）。
  - `src/ranges.rs` の `analyze_with_initial` を `analyze_with_entry` に置換し、`apply_entry_facts` と `applied_entry()` を追加。
  - `src/llvm/emitter_expr.rs` で `TSUZURI_RANGE_FLAGS=audit` 時に適用済みの入口の事実（区間・範囲内・長さ以下・長さの下限）および `loop_non_negative` の入口検査（`TrapKind::Overflow`）を出力（D5）。`src/llvm_inplace.rs` の `lent_storage` を `pub(super)` 化。
- **Phase 2（閉じた内部関数と PR69 Phase 2 統合）**:
  - `direct_references` 相当の非飽和参照検出・到達性の根（`entry`・`exported`・`tests`・`benches`・`user_drops`・`objc.exported_implementations`・`vtables`・`HostCall`・`DynDispatch`・`ModuleOrigin::Std`）の除外を実装し、閉じた内部関数の飽和直接呼び出しから全仮引数の入口の事実の共通部分を算出。
  - `src/self_tail.rs` の `initial_non_negative`・`INITIAL_NODE_BUDGET`・構文的初期値判定、`src/ranges.rs` の `is_collection_length` を削除し、PR72 の `entry_table` / `loop_candidates` に統合。
  - `src/llvm.rs` の `Globals::initial_non_negative` を `Globals::entry_facts` に置換。効果要約・知識グラフの `ranges::analyze` は入口の事実を使用しない（D2）。
- **Phase 3（`when` ガード）**:
  - `src/ranges_flow.rs`（`Step::Enter(guard)` / `Step::Leave` を `Step::Guarded` の後に配置）、`src/llvm_control.rs`、`src/effects.rs`、`src/kg/sites.rs` の 4 箇所で `match` の `when` ガードに `enter_condition`・`leave_condition` を適用。後続アームには事実を追加しない。

### 実行したコマンドと結果

- `cargo fmt --all -- --check`: 成功
- `cargo clippy --workspace --all-targets -- -D warnings`: 成功（警告 0）
- `cargo build --locked --bin tsuzuri`: 成功
- `cargo nextest run --locked --lib ranges::`: 30 passed
- `cargo nextest run --locked --test suite_numeric -E "test(bounds_checks::) | test(integer_ranges::)"`: 43 passed（`SHORT_ASSERT`・`UNSIGNED_GUARD` 調整および PR72 新規テスト追加後）
- `cargo nextest run --locked --test suite_codegen -E "test(tail_recursion::) | test(call_specialization::)"`: 43 passed
- `cargo nextest run --locked --test suite_frontend pattern_matching::`: 5 passed
- `cargo nextest run --locked --test suite_types effects_trap::`: 既定 `TSUZURI_SIMPLIFY=on` で 16 passed / 3 failed（PR70 の既知障害。下記参照）。`TSUZURI_SIMPLIFY=off` で 19 passed
- `cargo nextest run --locked --test suite_stdlib std_name_ledger::`: 6 passed
- `node tests/range_flags_audit.mjs target/debug/tsuzuri quick`: 全 14 スイート（audit 7 + proven 7）および `integer_ranges_fuzz`（30 programs / 1,492,686 calls）成功
- `node tests/local_recursion_fuzz.mjs target/debug/tsuzuri`: 39 / 40 一致（seed 18 `-O3` は PR70 の既知障害。`TSUZURI_SIMPLIFY=off` で一致確認済み）
- `node tests/integer_ranges_fuzz.mjs target/debug/tsuzuri`: 20 programs / 1,059,978 calls 一致
- `node tests/codegen_units.mjs target/debug/tsuzuri`: 34 cases passed（新規 C23 を含む）

### HEAD との差異・親統合への引き継ぎ事項

- **PR70（HEAD `52dbea7b`）の既知障害**: `tests/fixtures/conventions`（`effects_trap::ir_trap_sites_are_covered_by_the_rule_{2,3,5}_of_6`）および `local_recursion_fuzz` seed 18 `-O3` が、`TSUZURI_SIMPLIFY=on` 時に `src/llvm/emitter_expr.rs:3186:17`（`polymorphism is resolved before LLVM`）で panic する。`TSUZURI_SIMPLIFY=off` では全件通過する。PR72 のスコープ外のため `src/llvm_simplify.rs` は未変更。
- **PR70 と `(α)` の相互作用**: 単一呼び出しの `let read: ref [i64] -> i64 -> i64 = \arr j -> arr[j]; ... read xs i` は PR70 が `let arr = xs; let j = i; arr[j]` へ展開し、`ranges.rs` が配列別名 `arr = xs` を追わないため検査が残る。複数箇所で呼ぶ構成では PR70 が展開せず、PR72 `(α)` により検査が 0 件になる（`TSUZURI_SIMPLIFY=off` では単一呼び出しでも 0 件）。
- **`tests/bounds_checks.rs` の `PR10_RETAINED`**: `SHORT_ASSERT` の `lookup` および `UNSIGNED_GUARD` の `decode` は、単一呼び出し元から範囲内の実引数が渡される非公開関数だったため PR72 Phase 2 が健全に証明した。PR10 の関数内 `assert` 規則を独立検証するため、`lookup` と `decode` に `export` を付与した。
- **未実施（親統合側）**: 遅延ホットスポット文書（`docs/language.md`・`docs/architecture.md`・`docs/benchmarks.md`・`_features/README.md`・`_perfs/README.md`）、`Tsuzuri-Reference` 同期、全ワークスペース T2（`cargo nextest run --locked --workspace`、`tests/features.mjs` 全 shard、`tsuzuri test --doc std`）、および `--release` 計測（S2・S3・S5、`at_never` 命令数比較、`PX08`・`run-apps.mjs`・`run-build.mjs`）。

### 更新した文書・主な変更ファイル

- 新規: `src/ranges_entry.rs`
- 変更: `src/ranges.rs`, `src/ranges_flow.rs`, `src/llvm.rs`, `src/llvm/emitter_expr.rs`, `src/llvm_control.rs`, `src/llvm_inplace.rs`, `src/effects.rs`, `src/kg/sites.rs`, `src/self_tail.rs`
- テスト: `src/ranges.rs`, `tests/bounds_checks.rs`, `tests/integer_ranges.rs`, `tests/codegen_units.mjs`
- 文書章ソース: `docs/language/05-control-and-expressions.md`, `docs/architecture/05-llvm-wasm-and-abi.md`, `docs/architecture/02-build-cache-and-platform.md`
- 移動: `_perfs/PR72-facts-across-lambda-and-internal-function-boundaries.md` → `_perfs/_completed/PR72-facts-across-lambda-and-internal-function-boundaries.md`
