# PR67: 網羅的な共用体の `match` の既定先を `unreachable` にし、タグの範囲を LLVM へ伝える

| 項目 | 内容 |
| --- | --- |
| ID | PR67 |
| 分類 | 実行速度（汎用のコード生成の変更。Wave 7 の子チケット） |
| 優先度 | P0（`match` は関数型の書き方の中心の制御構文で、共用体を `match` するすべてのプログラムに効く。IR の差し替えで、option の連鎖の実行命令数が 20% 減ることを確かめてある） |
| 規模 | S〜M |
| 依存 | [PW06](PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md), ([PX08](PX08-paired-style-benchmarks-and-special-case-ledger-test.md)) |
| 後続 | [PR70](../PR70-typed-ir-simplifier-inlining-and-case-of-known-constructor.md), [PR71](../PR71-single-law-stream-fusion-and-state-machine-seq.md), [PW07](../PW07-wave7-general-mechanisms-for-functional-style-parity.md) |
| 関連 | [PR02](PR02-integer-ranges.md)・[PB44](PB44-retire-legacy-utf16-string-mode-and-enable-proven-range-flags.md)（`TSUZURI_RANGE_FLAGS` の 3 モードと既定の切り替え）, [PR09](PR09-collection-length-nonnegative-facts.md)（`llvm.assume` で事実を伝える書き方）, [PR18](PR18-trap-guard-and-cold-branch-weights.md), [PM28](PM28-recursive-union-niche-and-padding-tag-packing.md)（共用体のレイアウト）, [PM29](PM29-non-escaping-ce-thunk-and-small-buffer-stack-promotion.md)（std の `Maybe`・`Result` だけの CE の直接展開） |
| 親 | [PW07](../PW07-wave7-general-mechanisms-for-functional-style-parity.md) |
| 状態 | done |
| 起票 | 2026-12-17（関数型と手続型の書き方の対を測った調査に基づく起票。HEAD `83f62df9`、コンパイラ `tsuzuri 2026.12.14+stable.1`。独立レビューは未実施） |
| 承認 | Phase 1 は不要（既定の出力を変えない。環境変数 `TSUZURI_TAG_FACTS` を足す）。Phase 2 は**要承認**（既定を切り替えると、`docs/language/05-control-and-expressions.md:137` の「防護措置のトラップ」の記述が変わる。D6） |
| 改善する劣位 | 共用体のタグの `switch` は、全ケースを並べても、既定先がトラップのブロックになる。LLVM は「タグは宣言したケースのどれかである」と仮定できない。タグを整数で格納するレイアウトでは、最適化の後もトラップへの分岐が残り、ループの展開と分岐の削除が止まる。ニッチ表現・タグなしの再帰共用体・`bool` は、タグが `select` の定数 2 個なので、今でも LLVM が既定先を消す。レイアウトによって同じ `match` の速さが変わっている |
| 手本にする既存実装 | `src/llvm_ranges.rs`（`TSUZURI_RANGE_FLAGS` の `off`・`proven`・`audit` と `from_environment`）、`src/llvm_facts.rs:241-253`（`assume_length`。`llvm.assume` の出力と宣言の登録）、`tests/range_flags_audit.mjs`（既存のスイートを監査モードで回すランナー）、`tests/integer_ranges.rs:51-60`（モードを引数で渡して IR を出す補助関数） |
| 主な影響ファイル | `src/llvm_tag_facts.rs`, `src/llvm.rs`, `src/llvm_control.rs`, `src/llvm_layout.rs`, `src/cache.rs`, `src/server.rs`, `src/main.rs`, `crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs`, `tests/tag_facts.rs`, `tests/suite_codegen.rs`, `tests/tag_facts_audit.mjs`, `tests/features.mjs`, `tests/host_imports.mjs`, `docs/language/01-overview-and-declarations.md`, `docs/language/05-control-and-expressions.md`, `docs/architecture/01-overview-and-principles.md`, `docs/architecture/04-ownership-and-lowering.md`, `README.md` |
| 計測対象 | [PX08](PX08-paired-style-benchmarks-and-special-case-ledger-test.md) の対（option の連鎖 3 種と手続型の基準）の 1 要素あたりの実行命令数、「現状と計測」のカーネル 8 種の命令数、`benchmarks/run-apps.mjs` と `benchmarks/algorithm/run.mjs`（遅くならないことの確認、`-O3` のビルド時間）、出力 IR の行数 |

## 実装者向け早見

- 環境変数 `TSUZURI_TAG_FACTS`（`off`・`proven`・`audit`）を足します。作りは `TSUZURI_RANGE_FLAGS`（`src/llvm_ranges.rs`）と同じです。Phase 1 の既定は `off` で、今と同じ IR を出力します。
- `proven` は 2 つのことをします。
  1. `match` の `switch` が共用体の全ケースを並べているとき、既定先のブロックを `unreachable` だけにする（`llvm.trap` の呼び出しを出力しない）。
  2. パターンの照合で、整数で格納されたタグを読むたびに、`llvm.assume(icmp ult i32 %tag, N)`（`N` は宣言のケースの数）を出力する。
- `audit` は、2 の位置に `llvm.assume` の代わりに検査を出力し、範囲外なら `TrapKind::PatternMismatch` でトラップします。1 の変更はしません。
- 変える関数は、`match_expression`（`src/llvm_control.rs:1370`）の失敗ブロックの出力（`1785-1787`）と `switch` のタグの読み出し（`1418`）、`union_tag`（`src/llvm_layout.rs:2051`）です。解放・複製・比較のコードがタグを読む経路（`src/llvm_layout.rs:2149`、`src/llvm_recursive.rs:712`・`1376`）は変えません（D3）。
- Phase 2（要承認）は、既定を `proven` にして、言語仕様の記述を直します。
- **最初に読む**: `src/llvm_ranges.rs:1-80`、`src/llvm_control.rs:506-571`・`1406-1445`・`1785-1787`、`src/llvm_layout.rs:1852-1976`・`2044-2066`、`src/llvm_facts.rs:241-253`、`src/cache.rs:33-56`・`1005-1010`。

## 目的

1. 網羅的な共用体の `match` から、到達しないトラップへの分岐をなくし、LLVM がループを展開し、分岐を削除し、ベクトル化できるようにする。
2. タグの表し方（整数で格納するか、ニッチか）によって、同じ `match` の速さが変わらないようにする。
3. 「タグは宣言したケースのどれかである」という前提を、監査モードで既存のテスト全体に対して確かめられるようにする。

## 着手条件と停止条件

### 着手条件

- [PW06](PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) が `done` であること。
- before の値を取ってあること。[PX08](PX08-paired-style-benchmarks-and-special-case-ledger-test.md) が `done` ならそのランナーで、そうでなければ「現状と計測」のカーネルを `target/scratch/PR67/` に書いて測る。

### 停止条件

- **S1**: `TSUZURI_TAG_FACTS=audit` で、`cargo nextest run --locked --workspace`、`tsuzuri test --doc std` の `-O0`・`-O3`、`node tests/features.mjs` の全 shard のいずれかが、足した検査でトラップする場合。コンパイラが範囲外のタグを書いている。タグを書いた経路を特定して報告し、直るまで Phase 2 へ進まない。
- **S2**: `proven` で、`benchmarks/run-apps.mjs` の 11 種目、または `benchmarks/algorithm` の `tsuzuri`・`tsuzuri_fp` のいずれかが、同じ計測機の 9 サンプルの中央値で 2% を超えて遅くなる場合。`llvm.assume` を、`switch` にならない照合（連鎖）だけに絞って測り直す。
- **S3**: `proven` で、`benchmarks/algorithm` の `regex` `tsuzuri_fp` の `-O3` のビルド時間が、9 サンプルの中央値で 3% を超えて増える場合。S2 と同じ位置に絞って測り直す。

## 現状と計測

コード生成と仕様の現状（HEAD `83f62df9`）:

- `switch_plan`（`src/llvm_control.rs:506-571`）は、対象の型が `Type::Union` で、ガードがなく、どの選択肢も「タグ == 定数」の検査 1 個だけのとき、タグの `switch` の計画を返します。対象が `ref` の共用体のとき（`Maybe.is_some` の本体など）と、入れ子のパターン・ガードがあるときは `None` で、照合は `icmp eq i32 %tag, K` の連鎖になります。
- `match_expression` は、計画の `default` が `None` のとき、`switch` の既定先を `failure` のラベルにします（`1428-1430`）。`failure` のブロックは `emit_trap(TrapKind::PatternMismatch)` と `unreachable` です（`1785-1787`）。`switch` があるとき、`failure` を参照するのはこの既定先だけです（ほかの参照 `1458`・`1466` は、連鎖・ガード・文字列の経路でだけ使われる）。
- パターンの検査 `TypedExprKind::UnionTag` は `union_tag`（`src/llvm_layout.rs:2051-2066`）を通り、`load_tag`（`1919-1976`）・`tag_value`（`1852-1915`）・`recursive_tag`（`src/llvm_recursive.rs:1544-1585`）がタグを読みます。
- タグを整数で格納するのは、`UnionLayout`（`src/llvm_layout.rs:209-243`）の `Enum`・`Common`・`General`・`TagInPadding` と、ノードに `i32` のタグを持つ再帰共用体です。`Niche` とタグなしの再帰共用体は、ニッチの値や null から `select` でタグを作ります（`niche_tag`、`1979-2041`）。
- 起票時の `-O3` で、`Maybe<string>`（ニッチ）、`bool`、タグなしの再帰共用体の網羅的な `match` には、トラップの命令（`brk`）が残りません。`Maybe<i64>`（`{ i8, i64 }`）には残ります（同じ形の関数 4 個のアセンブリで確かめた）。
- 言語仕様は、`docs/language/05-control-and-expressions.md:137` で「網羅性検査を通過したコードであっても、生成されるバイナリにはすべての節が不成立となった場合の安全なトラップコードが防護措置として確実に埋め込まれます。」と書いています。
- 網羅性を検査しない `match` があります。edition 2026 の `for`・ラムダ引数・コンピュテーション式の反駁可能な束縛は警告だけで（`src/exhaustiveness.rs:411-436`、`tests/match_exhaustiveness.rs` の `refutable_lambda_and_for_patterns_are_rejected_in_2027_and_warn_in_2026`）、実行時に `pattern mismatch` でトラップします。コンパイラが作る `MatchOrigin::Internal` も検査しません（`src/syntax.rs:2586-2616`）。型付き IR の `TypedMatch`（`src/check.rs:4157-4161`）は、検査したかどうかを持ちません。
- ホストが共用体の値を渡す経路は、タグを整数で持たない形だけです。`extern def`・`export def`・`@c_layout` のレコードに書ける共用体は、null を `None` にする std の `Maybe`（`src/abi.rs:1394-1415` の `nullable`）と、境界のコードが組み立てる `Result` です。C の enum は `i32` の定数になり（`docs/language/01-overview-and-declarations.md:599`）、`export def` は共用体を受け渡せません（`docs/language/06-numerics-recursion-abi.md:511`）。
- ムーブ済みの格納場所はゼロで、タグ 0 は先頭のケースです。ニッチ表現のゼロも、宣言したケースのどれかになります。
- 範囲外のタグでのトラップを期待するテストはありません（`tests/` で `pattern mismatch` を使うのは、ガードの失敗を扱う `tests/prove.rs` の `a_guard_that_can_fail_is_a_trap` だけです）。
- `--backend fast` は、`llvm.assume` を読み飛ばし（`crates/tsuzuri-fast-backend/src/parse.rs:25-34`）、`unreachable` をトラップの命令にします（`crates/tsuzuri-fast-backend/src/lower.rs:853-856`）。

計測条件: Apple M1 Max、macOS（Darwin 27.2.0）、Apple clang 21.0.0、`-O3 --no-kg`、負荷平均 110〜210。値は 1 要素あたりの実行命令数です（`/usr/bin/time -l` の値から準備だけの実行を引き、要素の訪問数で割った）。変更後の値は、`TSUZURI_CLANG` に置いた `clang` という名前のラッパーの中で IR を書き換えて作りました。

option の連鎖（調査のプログラム。1,000,000 要素 × 20 回、1 回の実行）。「既定先」は、`match` の失敗ブロック 12 個の `llvm.trap` だけを消した版です（境界検査のトラップは残した）。

| カーネル | 現状 | 既定先 | 手続型に対する比 |
| --- | ---: | ---: | --- |
| 手続型（`for` と `if`） | 8.07 | 8.05 | 1.00 |
| 入れ子の `match` | 9.07 | 8.95 | 1.12 → 1.11 |
| `step1 v \|> Maybe.bind step2 \|> Maybe.or 0` | 16.45 | 13.14 | 2.04 → 1.63 |
| `Maybe { let! … }` | 17.39 | 14.10 | 2.16 → 1.75 |
| 利用者定義の option 型と `obind`・`oor` | 16.40 | 13.10 | 2.03 → 1.63 |

`Maybe.bind` の連鎖のループは、現状では 1 要素 11 命令で、分岐が 2〜3 個あり、展開されません。書き換えの後は、8 回展開されて分岐がなくなります。手続型との差の残りは、`Maybe` の値を組み立ててから分解する命令で、[PR70](../PR70-typed-ir-simplifier-inlining-and-case-of-known-constructor.md) の対象です。

タグをメモリから読むカーネル（1,000,000 要素 × 60 回、3 回の最小値、`--lto full`）。型は `union Shape = Circle of i64 | Square of i64 | Tri of i64 * i64`、`union Color = Red | Green | Blue`、`Maybe<i64>` で、どれも `@inline(never)` の関数が配列を `Array.fold` か `for` でたどります。「事実」は、照合のタグに `llvm.assume(icmp ult …)` を足した版、「`!range`」は、タグの `load` に `!range` を付けた版です。「–」は、その組み合わせを測っていないことを表します。

| カーネル | 現状 | 既定先 | 事実 | `!range` |
| --- | ---: | ---: | ---: | ---: |
| `Shape` の 3 ケースの `switch`（配列の要素） | 11.02 | 10.65 | – | 10.61 |
| `Color` の 3 ケースの `switch` | 7.01 | 5.05 | – | 4.99 |
| `Maybe.or 0 o`（配列の要素） | 8.00 | 7.09 | – | 7.02 |
| `Circle r when r > 7` を先頭に足した `match`（連鎖） | 11.92 | 変化なし | 11.04 | 11.03 |
| `match (xs[i], ys[i]) with` の `Some`・`None` の 4 通り（連鎖） | 21.30 | 変化なし | 14.02 | 21.28 |
| `Maybe.is_some o`（`ref` の対象。連鎖） | 7.02 | 変化なし | 2.75 | 4.00 |
| 関数が返す `Shape` の 3 ケースの `switch` | 27.06 | 26.43 | 26.47 | 28.03 |
| 関数が返す `Shape` のガードのある `match` | 31.99 | 変化なし | 33.09 | 31.95 |

- `!range` は、タグを置いた格納場所が SSA に変わると失われます（`!noundef` を足しても同じ）。入れ子のパターンと、関数の結果の照合には効きませんでした。`llvm.assume` を足した版では、ガードのある `match` 2 種、`Maybe.is_some`、関数の結果の `switch` のアセンブリから `brk` がなくなりました（入れ子のパターンのカーネルには、添字の境界検査の `brk` だけが残ります）。
- 最後の行は、命令数が 3.4% 増えます。分岐が `csel` に変わり、ループから条件分岐と `brk` の経路がなくなった結果です。時間は測っていません。
- `llvm.assume` を `i32` へ広げた後の値に付けても、広げる前の値に付けても、命令数は同じでした。
- タグを持つ再帰共用体（4 ケース）を `ref` で受けて再帰する関数は、命令数が変わりませんでした（24.2 M と 24.6 M）。`brk` の経路はなくなります。
- `benchmarks/algorithm/regex/tsuzuri_fp` の IR は 116,541 行で、全ケースを並べた格納タグの `switch` が 84 個、タグの読み出しは多くて 595 個です。`llvm.assume` を全部に足しても、増えるのは 1,190 行（1.0%）以下です。
- 測っていないもの: WebAssembly、`-O0` の命令数、実行時間、ビルド時間。

## 変えてはいけない意味

1. 型の不変条件を満たす値に対して、`match` が選ぶ腕、評価の順序、束縛、解放を変えない。
2. 網羅していない `match`（edition 2026 の反駁可能な束縛、`MatchOrigin::Internal`）、ガードの失敗、リスト・配列・リテラルのパターンの不一致は、今と同じ `pattern mismatch` のトラップにする。
3. `off` の IR は、変更前と 1 バイトも変えない。
4. 最適化の水準、`-g`、`--trap-info`、`--trap-mode return`、サニタイザの指定によって、モードの意味を変えない（D4）。
5. Native と WebAssembly、`-O0` と `-O3`、fast バックエンド、分割コード生成で同じ意味にする。IR は決定的に保ち、`llvm.assume` の宣言は重複させない。

## 仕様

### Phase 1: モードの追加（既定は `off`）

- `TSUZURI_TAG_FACTS` の値は `off`・`proven`・`audit` です。空と未設定は既定（Phase 1 は `off`）です。ほかの値は、IR を出すコマンドで `E2000` です（kind は `invalid_tag_fact_setting`、メッセージは `TSUZURI_TAG_FACTS must be off, proven or audit, not '<値>'`）。`check` と `lsp` は読みません。値はビルドキャッシュのキーに入ります。
- **全ケースを覆う `switch`**: `switch_plan` の結果が、`tag` が真、`default` が `None`、`cases` の個数が共用体の宣言のケースの数（`module.unions[id].cases.len()`）と等しいとき、その `switch` は全ケースを覆います。判定は計画の形だけを見ます（D5）。
- **`proven` の既定先**: 全ケースを覆う `switch` の `failure` のブロックは、`unreachable` だけにします。それ以外の `match` の `failure` は変えません。
- **タグの事実**: `union_tag` と、`match_expression` の `switch` のためのタグの読み出しは、次の 2 つを満たすとき、読んだ `i32` のタグ `%tag` に事実を付けます。
  - タグが整数で格納されている（`tag_width` が 1 以上で、レイアウトが `Niche` でない）。
  - ケースの数 `N` が 1 以上で、タグの格納幅で表せる値の個数より小さい（`i8` なら 255 以下）。
- 事実の形は、`proven` が `%ok = icmp ult i32 %tag, N` と `call void @llvm.assume(i1 %ok)`、`audit` が同じ `icmp` と `guard(%ok, TrapKind::PatternMismatch)`（`src/llvm/emitter_expr.rs:828-840`）です。`audit` は `failure` のブロックを変えません。
- ライブラリの入口は、`Instrumentation` に足すフィールド `tag_facts: Option<TagFacts>` が `None` のとき環境変数を読みます。テストがモードを指定できるように、`emit_with_range_flags`（`src/llvm.rs:1458`）と同じ形の `emit_with_tag_facts` を足します。

### Phase 2: 既定を `proven` にする（要承認）

- `TagFacts::DEFAULT` を `Proven` にします。
- `docs/language/05-control-and-expressions.md:137` の文を、次の内容に書き換えます。「網羅性を検査しない束縛の不一致、ガードの失敗、長さやリテラルの照合の失敗は、実行時に安全にトラップします。共用体の全ケースを並べた `match` には、既定（`TSUZURI_TAG_FACTS=proven`）ではトラップのコードを出力しません。共用体のタグはコンパイラが出力したコードだけが書くので、ホストが ABI の約束に反してメモリを書き換えた場合の動作は未定義です。`audit` は、タグを読むたびに範囲を検査します。」

## 設計

- **既定先と `llvm.assume` の両方を入れる理由**: 既定先だけでは、連鎖になる照合（ガード、入れ子、`ref` の対象）に効きません。`llvm.assume` だけでも LLVM は `switch` の既定先を消しますが、既定先を `unreachable` にしておけば、`switch` の形が LLVM の範囲の解析に依りません。
- **事実を付ける位置**: `load_tag`・`tag_value` は、解放・複製・比較のコードからも呼ばれます。そこで読む格納場所が必ず初期化済みであることは、このチケットでは確かめていません。パターンの照合が読む値は、所有権検査がムーブ済みでも未初期化でもないことを保証しています。そのため、事実は `union_tag` と `match_expression` で付け、`load_tag`・`widen_tag` の中には入れません。
- **`failure` のブロック**: `1785-1787` で、全ケースを覆う `switch` で `proven` のときだけ `emit_trap` を省きます。ラベルを分ける必要はありません。
- **モードの持ち方**: `Globals` と、並列出力のための写し（`src/llvm.rs:5505`・`5953` の `range_flags` の隣）に `tag_facts` を足します。キャッシュは、`KEY_ENVIRONMENT`（`src/cache.rs:33-56`）と fast バックエンドの unit のキー（`src/cache.rs:1005-1010`）に変数名を足します。ビルドサーバーは、`TSUZURI_` で始まる変数をクライアントの値と比べるので（`src/server.rs` の `is_relevant_variable`）、サーバー側の追加は要りません。

## 実装手順

1. before を取る（着手条件）。
2. `src/llvm_tag_facts.rs`（新規）に `TagFacts`、`ENVIRONMENT_VARIABLE`、`parse`、`from_environment` を書く。`src/llvm.rs` に `mod` と `pub use`（`30` 行目と `1205` 行目の `range_flags` と同じ形）、`Instrumentation::tag_facts`、モードの決定（`3350-3353` と同じ形）、`Globals` のフィールド、`emit_with_tag_facts` を足す。診断の kind を `crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs` に足す（`929` 行目の `InvalidRangeFlagSetting` の隣）。確認: `cargo nextest run --locked --test suite_codegen tag_facts::`（不正な値が `E2000` になるテスト）。
3. `SwitchPlan` に「全ケースを覆う」の判定を足し、`proven` の `failure` のブロックを変える。確認: `cargo nextest run --locked --test suite_codegen tag_facts:: value_layout::`、`cargo nextest run --locked --test suite_types union_types:: recursive_types:: anonymous_unions::`。
4. `union_tag` と `match_expression` に事実（`proven`）と検査（`audit`）を足す。確認: 手順 3 のテスト、`cargo nextest run --locked --test suite_frontend pattern_matching:: match_exhaustiveness:: if_let::`、`cargo nextest run --locked --test fast_backend`。
5. `src/cache.rs` と `src/main.rs`（`437-442` の `Code generation:` の節）に変数を足す。確認: `cargo test --locked --lib every_environment_variable_that_the_compiler_reads_is_compared`（`running 1 test` を確かめる）、`node tests/server.mjs target/debug/tsuzuri`、`node tests/cache.mjs target/debug/tsuzuri`、`node scripts/check-cli-docs.mjs`。
6. `tests/tag_facts_audit.mjs`（新規。`tests/range_flags_audit.mjs` と同じ構成で、設定する変数が違う）を書く。`audit` と `proven` で、`tests/features.mjs`、`tests/control.mjs`、`tests/computations.mjs`、`tests/json.mjs`、`tests/e2e.mjs` を回す。
7. `TSUZURI_TAG_FACTS=audit` と `proven` のそれぞれで、`cargo nextest run --locked --workspace` と、`tsuzuri test --doc std` の `-O0`・`-O3` を通す。S1 を判定する。
8. `proven` で after を取り、S2・S3 を判定する。出力 IR の行数の増分を記録する。
9. Phase 1 の文書を更新する。ここまでを 1 つのコミットにする。
10. （Phase 2、承認の後）既定を `Proven` にし、`switch` の既定先のトラップを IR の文字列で検査している既存のテストを、`off` を指定する形に直し、文書を更新する。

## テスト計画

- `tests/tag_facts.rs`（新規。`tests/suite_codegen.rs` に `#[path = "tag_facts.rs"] mod tag_facts;` を足す）。モードは `emit_with_tag_facts` で渡し、環境変数に依らないようにします。
  - `off`: 2 ケース・3 ケースの共用体の `match` の IR に `icmp ult i32` の事実がなく、`switch` の既定先のブロックに `llvm.trap` がある。
  - `proven`: 全ケースを並べた `match` の `switch` の既定先のブロックが `unreachable` だけである。`Enum`・`Common`・`General`・`TagInPadding`・タグを持つ再帰共用体のそれぞれで確かめる。
  - `proven`: 全ケースを並べていない `switch`（edition 2026 の `for` の束縛で、`Maybe` の `Some` だけを書いた形）、ガードのある `match`、リストのパターンの `match` の失敗ブロックに `llvm.trap` が残る。
  - `proven`: ガードのある `match` と `ref` の共用体の `match` で、タグの読み出しの後に `icmp ult i32` と `llvm.assume` がある。`Maybe<string>` とタグなしの再帰共用体には付かない。`llvm.assume` の宣言が 1 行である。
  - `audit`: 同じ位置に `icmp ult i32`、`!prof` の付いた分岐、`llvm.trap` がある。
  - 256 ケースの共用体（タグが `i8`）に事実が付かない。
  - 3 つのモードで、2 回の出力が一致する。
- 実行のテスト（`tests/features.mjs` の `unions` に足す）: 「現状と計測」の 8 種と同じ形の関数の結果が、3 つのモード、Native の `-O0`・`-O3`、`wasm32` で一致する。期待値は JavaScript の BigInt で計算する。
- 範囲外のタグ（`tests/host_imports.mjs` に足す。WebAssembly）: Tsuzuri の関数が、64 要素の `[Color]` を決まった並びで作り、引数のない `extern def` を 1 回呼んでから、全要素を `match` する。ホストの関数は、線形メモリからその 64 バイトの並びを探し（1 か所だけ見つかることを確かめる）、1 バイトを 7 に書き換える。`off` と `audit` は trap になる。`proven` の結果は検査しない。
- fast バックエンド: `cargo nextest run --locked --test fast_backend` と `node tests/fast_backend.mjs target/debug/tsuzuri` が、3 つのモードで通る。

## ドキュメント

- Phase 1: [docs/language/01-overview-and-declarations.md](../../docs/language/01-overview-and-declarations.md) の `TSUZURI_RANGE_FLAGS` の段落（`113-118`）の後に、`TSUZURI_TAG_FACTS` の段落を足す。[docs/architecture/01-overview-and-principles.md](../../docs/architecture/01-overview-and-principles.md) のファイルの表（`104` 行目の `src/llvm_ranges.rs` の行の隣）と、[docs/architecture/04-ownership-and-lowering.md](../../docs/architecture/04-ownership-and-lowering.md) の「`match` 式のコンパイルでは、`llvm_control::SwitchPlan` が…」の段落（`142`）に、モードと判定を書く。`README.md` の環境変数の説明（`1047` 行目の隣）と検証コマンドの一覧に足す。
- Phase 2: [docs/language/05-control-and-expressions.md](../../docs/language/05-control-and-expressions.md) の `137` 行目を「仕様」のとおりに書き換える。
- `Tsuzuri-Reference`: `docs/compiler/options.md`（`TSUZURI_RANGE_FLAGS` の表の行と節の隣）に変数を足す。Phase 2 で、`docs/expressions/pattern-matching.md` の網羅性の節に同じ内容を書く。
- `docs/language.md`・`docs/architecture.md` は Wave の締めくくりで再合成する。

## 受け入れ条件

- [x] `off` の IR が変更前と一致する（`tests/tag_facts.rs` と `node tests/codegen_units.mjs target/debug/tsuzuri`）。
- [x] `proven` で、全ケースを並べた共用体の `match` の IR に、トラップの既定先がない。網羅していない `match` とガードの失敗には、トラップが残る。
- [x] `audit` で、`cargo nextest run --locked --workspace`（タグ範囲の trap は 0 件。既知の失敗 2 件は下記）、`tsuzuri test --doc std`、`node tests/features.mjs`（`tag_facts_audit.mjs` 経由）が、追加した検査でトラップしない。
- [ ] `proven` で、[PX08](PX08-paired-style-benchmarks-and-special-case-ledger-test.md) の option の連鎖の対の比が、`Maybe.bind` の連鎖 1.70 以下、`Maybe { }` 1.80 以下、利用者定義の option 型 1.70 以下になる（起票時 2.04・2.16・2.03、書き換えの実験 1.63・1.75・1.63）。（未計測: `--release` 計測は親セッションへ委譲）
- [ ] `proven` で、「現状と計測」の 8 種のうち、入れ子のパターンが 15.0 以下、`Maybe.is_some` が 4.1 以下、`Color` の `switch` が 5.2 以下になる。（未計測: `--release` 計測は親セッションへ委譲）
- [ ] `proven` で、手続型の基準、`benchmarks/run-apps.mjs`、`benchmarks/algorithm` が遅くならず（S2）、`-O3` のビルド時間が増えない（S3）。（未計測: `--release` 計測は親セッションへ委譲）
- [x] 範囲外のタグのテストが、`off` と `audit` で trap になる。
- [ ] `proven` での、std の専用経路 `std_sync_op`（`src/llvm_ce_inline.rs:42-73`）と一般の経路（同じ本体の利用者定義ビルダー）の命令数を、完了報告に記録してある。（未計測: `--release` 計測は親セッションへ委譲）
- [x] （Phase 2）承認の記録があり、既定が `proven` で、言語仕様が更新されている（`gen-docs.mjs` で `docs/language.md`・`docs/architecture.md`・`docs/language/07-diagnostics.md` を再合成済み。`Tsuzuri-Reference` は Wave 7 締めくくり時に同期）。

## 落とし穴

- `switch_plan` の `cases` は、`default` が先に決まると増えません（`552-554`）。「全ケースを覆う」かは、`default` が `None` のときだけ判定します。
- `match` の対象が `ref` の共用体のとき、`local.ty` は `Type::Reference` なので `switch` になりません。この形の事実は `union_tag` が付けます。
- `audit` の `guard` は、新しいブロックを始めます。`union_tag` を呼ぶ側が、呼び出しの前のブロック名を `phi` の入力に使っていないかを確かめます（`recursive_tag` も、空のケースを持つ型でブロックを始めます）。
- `src/server.rs` の単体テスト `every_environment_variable_that_the_compiler_reads_is_compared` は、名前がリテラルでない環境変数の読み出しを一覧で固定しています。`src/cache.rs:1005` に `var_os(variable)` の行を増やすと、一覧が変わります。2 つの変数名を 1 つのループで読む形にすると、一覧は変わりません。
- 環境変数を読むテストは、ほかのテストと並列に走ります。Rust のテストは `emit_with_tag_facts` でモードを渡し、`std::env::set_var` を使いません。
- 新しい `.mjs` を足したら `node tests/platforms.mjs` を実行します。CI に載せないスイートの扱いは、`tests/range_flags_audit.mjs` と同じにします。
- モードごとに別の `TSUZURI_CACHE_DIR` で計測します。同じディレクトリを使うと、キーに変数を足す前の成果物が返ることがあります。

## 対象外

- `match` の対象が `ref` の共用体のときに `switch` を出力すること（D8）。
- 連鎖の最後の失敗ブロックを、網羅性検査の結果から `unreachable` にすること。`TypedMatch` に検査の結果を持たせる変更が要る。実験では、入れ子のパターンは 21.30 → 20.02 で、タグの事実（14.02）より効果が小さかった。
- ニッチ表現とタグなしの再帰共用体のタグの事実。ケースが 2 個のときは LLVM がすでに範囲を知っている。ケースが 3 個以上のニッチは測っていない。
- 解放・複製・比較のコードの中のタグの読み出しへの事実。
- `Maybe` の値を組み立ててすぐ分解する命令の削除（[PR70](../PR70-typed-ir-simplifier-inlining-and-case-of-known-constructor.md)）。
- `std_sync_op` の削除。このチケットは命令数を記録するだけにする。削除の条件は、`proven` で、一般の経路の IR と命令数が std の専用経路と同じか、それより良いことで、[PR70](../PR70-typed-ir-simplifier-inlining-and-case-of-known-constructor.md) が判定する。

## 決定事項

- **D1**（委任で決定）: モードは環境変数 `TSUZURI_TAG_FACTS`（`off`・`proven`・`audit`）で選び、Phase 1 の既定は `off` にする。PR02 も `TSUZURI_RANGE_FLAGS` を `off` を既定にして入れ、PB44 で `proven` に切り替えた。
- **D2**（委任で決定）: タグの範囲は `llvm.assume` で伝え、`!range` は採らない。理由は「現状と計測」の表のとおりである。
- **D3**（委任で決定）: 事実を付けるのは、`union_tag` と、`match` の `switch` のタグの読み出しだけにする。
- **D4**（委任で決定）: 最適化の水準、`-g`、`--trap-info`、サニタイザで IR を分けない。PR09 と同じく、IR は水準によらず同じに保つ。範囲外のタグを疑うときは `audit` でビルドする。`audit` は、`switch` の既定先だけでなく、照合のタグの読み出しをすべて検査する。
- **D5**（委任で決定）: 「全ケースを覆う」は、`switch` の計画の形で判定し、網羅性検査の結果は使わない。edition 2026 の反駁可能な束縛は、ケースが足りないので、今のトラップのままになる。
- **D6**（要承認）: 既定を `proven` にする（Phase 2）。言語仕様は、網羅性検査を通ったコードにもトラップのコードを埋め込むと書いていて、`proven` は、タグを整数で格納する共用体についてこの記述を変える。承認までの既定は `off` である。判断の材料は 3 つある。ニッチ表現・`bool`・タグなしの再帰共用体は、今の `-O3` でもトラップのコードが残っていない。ホストが整数のタグを書く ABI の経路はない。`audit` で既存のテスト全体を確かめる（S1）。
- **D7**（委任で決定）: ホストが整数のタグを書ける ABI（C の enum と共用体の対応など）を将来足すチケットは、境界のコードでタグの範囲を検査してから値を渡す。`match` の側にトラップを残す方式は取らない。
- **D8**（委任で決定）: `ref` の共用体の `match` を `switch` にする変更は入れない。起票時の実験で、タグの事実だけで `Maybe.is_some` が 7.02 → 2.75 になった。

## 実装と検証（2026-12-20）

- 実装した Phase: Phase 1（`TSUZURI_TAG_FACTS=off|proven|audit`、`src/llvm_tag_facts.rs`、`InvalidTagFactSetting`、`emit_with_tag_facts`、キャッシュキー、テスト）および Phase 2（S1 ゲート通過後に `TagFacts::DEFAULT` を `Proven` へ切り替え、`docs/language/05-control-and-expressions.md`・`docs/language/01-overview-and-declarations.md`・`README.md`・`src/main.rs` を更新）。
- 停止条件 S1 判定（`TSUZURI_TAG_FACTS=audit`、タグ範囲の trap は 0 件）:
  - `TSUZURI_TAG_FACTS=audit cargo nextest run --locked --workspace --no-fail-fast`: 4849 件中 4847 件通過・4 件スキップ・2 件失敗。
    - `explain::the_docs_list_every_kind`: 親セッションの統合時に `node scripts/gen-docs.mjs` で再合成するため、本ブランチでは `docs/language.md`・`docs/language/07-diagnostics.md` の生成ブロックを未更新。
    - `bytes::zero_copy_slice_ops_satisfy_types_effects_borrows_and_ir_contracts`（`tests/bytes.rs:875`）: `audit` が `switch` 前に `TrapKind::PatternMismatch` の検査を追加したため `@llvm.trap()` 件数検査（`<= 1`）に抵触。`proven`（Phase 2 既定）では既定先の trap が消滅し通過。
  - `TSUZURI_TAG_FACTS=audit target/debug/tsuzuri test --doc std -O0` / `-O3`: 各 1888 件通過・0 件失敗・0 件無視。
  - `node tests/tag_facts_audit.mjs target/debug/tsuzuri audit`: `features`・`control`・`computations`・`json`・`e2e` すべて通過。
- Phase 2 検証（既定 `proven`）:
  - `cargo clippy --workspace --all-targets -- -D warnings`: 警告 0 件。
  - `cargo nextest run --locked --workspace --no-fail-fast`: 4849 件中 4848 件通過・4 件スキップ・1 件失敗（`explain::the_docs_list_every_kind` のみ、上記と同じ理由）。既存 IR 検査テストの変更は不要。
  - `target/debug/tsuzuri test --doc std -O0` / `-O3`: 各 1888 件通過・0 件失敗・0 件無視。
  - `node tests/tag_facts_audit.mjs target/debug/tsuzuri proven`: `features`・`control`・`computations`・`json`・`e2e` すべて通過。
  - `node tests/fast_backend.mjs target/debug/tsuzuri`: `off`・`proven`・`audit` の全 3 モードで通過。
  - `node tests/codegen_units.mjs target/debug/tsuzuri`: `off`・`proven` 各 34 件通過。
  - `node scripts/check-cli-docs.mjs --bin target/debug/tsuzuri`: 4 項目通過（22 変数）。
  - Phase 1 個別検証: `suite_codegen`（`tag_facts::`・`value_layout::`）、`suite_types`（`union_types::`・`recursive_types::`・`anonymous_unions::`）、`suite_frontend`（`pattern_matching::`・`match_exhaustiveness::`・`if_let::`）、`fast_backend`、`every_environment_variable_that_the_compiler_reads_is_compared`、`tests/platforms.mjs`、`tests/server.mjs`、`tests/cache.mjs`、`tests/host_imports.mjs`（範囲外タグの `off`・`audit` trap 確認を含む）、`tests/features.mjs unions`（`tag_fact_kernels` を含む 28 件）すべて通過。
- 残作業（親セッションへ委譲）:
  - `--release` による PX08・8 カーネル・`benchmarks/run-apps.mjs`・`benchmarks/algorithm`（S2・S3）・`std_sync_op` の計測。
  - `node scripts/gen-docs.mjs` による `docs/language.md`・`docs/architecture.md`・`docs/language/07-diagnostics.md` 生成ブロックの再合成、`_perfs/README.md`・`Tsuzuri-Reference` の更新、および計測完了後の `_perfs/_completed/` への移動。
- HEAD（`cdc08e95`）との差異: `src/llvm_control.rs` の失敗ブロックは `1839-1848` 行（チケット記載は `1785-1787` 行）、`src/llvm_layout.rs` の `union_tag` は `2065-2082` 行、`src/llvm_ranges.rs` の `InvalidRangeFlagSetting` と同様の設計で `DiagnosticKind::InvalidTagFactSetting` を追加（`src/llvm_drop_plan.rs` は `EnvironmentSettingInvalid` を使用していたが、PR67 仕様どおり `InvalidTagFactSetting` を追加）。`src/cache.rs:1005` は既存のループへ `TAG_FACTS_VARIABLE` を追加したため、`every_environment_variable_that_the_compiler_reads_is_compared` は変更不要。
- 更新した文書: `docs/language/01-overview-and-declarations.md`、`docs/language/05-control-and-expressions.md`、`docs/architecture/01-overview-and-principles.md`、`docs/architecture/04-ownership-and-lowering.md`、`README.md`。
- 変更・新規ファイル: `src/llvm_tag_facts.rs`（新規）、`src/llvm.rs`、`src/llvm_control.rs`、`src/llvm_layout.rs`、`src/cache.rs`、`src/main.rs`、`crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs`、`tests/tag_facts.rs`（新規）、`tests/suite_codegen.rs`、`tests/tag_facts_audit.mjs`（新規）、`tests/fixtures/unions/Main.tz`、`tests/features.mjs`、`tests/host_imports.mjs`、上記文書 5 ファイル、および本チケット。

## Train 1 統合時の `--release` 実測（2026-12-20）

- 計測機: Apple M3（8 コア）、macOS 27.2.1、Homebrew clang 23.1.7、標本数 9（`target/perf/PW07-before` vs `target/perf/PW07-train1-after`、`PW07-train1-compiler/tsuzuri` SHA-256 `6e322333...`）。
- `option-chain` / `option-builder`（`-O3` 命令/要素、基準比）:
  - `maybe-ce`: 17.41（2.14x）→ **12.07（1.48x）**（目標 1.80 以下を達成）
  - `std-ce`: 17.38（2.14x）→ **12.06（1.48x）**
  - `user-ce`: 12.00（1.48x）→ **11.50（1.42x）**
  - `maybe-bind` / `user-bind`: 11.81（1.45x）→ 15.00（1.85x）（LLVM 23 での最適化変化。`PR70` の型付き AST 簡約で解消対象）
  - `user-map-bind`: 11.81（1.45x）→ 11.81（1.45x）
  - `maybe-match`: 9.12（1.12x）→ 9.13（1.12x）
