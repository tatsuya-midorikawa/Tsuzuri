# PR69: 自己末尾再帰を解析の前にループとして確定し、`for`・`while` と同じ範囲事実・メモリ事実を与える（関数値の仮引数を持つ再帰と、特殊化したワーカーのループ化を含む）

| 項目 | 内容 |
| --- | --- |
| ID | PR69 |
| 分類 | 実行速度（汎用のコード生成と解析の変更。Wave 7 の子チケット） |
| 優先度 | P1（関数値を仮引数に持つ自己末尾再帰は、関数値が特殊化されないと `-O3` でも 1,000,000 要素でスタックがあふれる。添字で回す再帰は、`for` 版にない境界検査が `-O0` の IR に残る） |
| 規模 | L |
| 依存 | [PW06](_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md), ([PX08](PX08-paired-style-benchmarks-and-special-case-ledger-test.md)) |
| 後続 | [PR70](PR70-typed-ir-simplifier-inlining-and-case-of-known-constructor.md), [PR72](PR72-facts-across-lambda-and-internal-function-boundaries.md), [PW07](PW07-wave7-general-mechanisms-for-functional-style-parity.md) |
| 関連 | [PM09](_completed/PM09-stack-and-tail-calls.md)（自己末尾再帰のループ化と `musttail`）, [PR35](_completed/PR35-self-tail-recursion-unchanged-shared-borrow.md)（不変の共有参照をそのまま転送する再帰のループ化）, [B09](../_features/_completed/B09-local-let-rec.md)（ローカルな `let rec`）, [PR55](_completed/PR55-generic-pipeline-callback-specialization-and-uncurried-apply.md)（コールバックの特殊化）, [PR57](_completed/PR57-large-owned-value-internal-abi-and-sret-reuse.md)（`OwnedMove` の仮引数の転送）, [PR01](_completed/PR01-ownership-facts.md)（仮引数とメモリの事実。D7 で捕捉つきの関数を除いた）, [PR02](_completed/PR02-integer-ranges.md)・[PR33](_completed/PR33-indirect-for-range-and-monotone-shrinking-index-bounds.md)・[F19](../_features/_completed/F19-simd-bitmask-reduction-and-bounds.md)（区間、帰納的な可変ローカル、カウンター）, [F16](../_features/_completed/F16-unroll-hint-on-loops-llvm-cannot-unroll.md)（展開のヒント）, [PR63](_completed/PR63-owned-aggregate-slot-forwarding-within-functions.md)（Phase 3: 自己末尾再帰の所有集約値の仮引数）, [PR65](_completed/PR65-consuming-call-at-last-use-of-closure-values.md), [PR66](_completed/PR66-io-direct-run-workers-and-tail-loops.md) |
| 親 | [PW07](PW07-wave7-general-mechanisms-for-functional-style-parity.md) |
| 状態 | done |
| 起票 | 2026-12-17（関数型と手続型の書き方の対を測った調査に基づく起票。HEAD `83f62df9`、コンパイラ `tsuzuri 2026.12.14+stable.1`。独立レビューは未実施） |
| 承認 | **要承認: D1（Phase 4）と D8（Phase 5）**。どちらも、[docs/language/06-numerics-recursion-abi.md](../docs/language/06-numerics-recursion-abi.md) の「再帰とスタック」が「通常の呼び出しになる」と書いている呼び出しをループに変える。ループになった関数では、ローカルの `Drop` が「呼び出しから戻った後」ではなく「次の反復へ進む前」に走る。Phase 1（D2）、Phase 2、Phase 3 は承認不要で、D1・D8 を待たずに進められる（判断を D2〜D7・D9 に記録する） |
| 改善する劣位 | 反復を自己末尾再帰で書くと、`for`・`while` と違う扱いになる箇所が 4 つある。(1) 関数値（クロージャ）を仮引数に持つ `def rec` は、その仮引数をそのまま渡し直すだけでもループにならない（`Type::Function` を「借用を持ちうる型」として一律に除くため）。コールバックを特殊化したワーカーも同じ理由で再帰呼び出しのまま残る。(2) 捕捉を借りたワーカー（`borrowed_worker`）は最初の 1 反復だけを通常の呼び出しで実行する。(3) 範囲解析はループの構文（`for` の範囲、`let mut` のカウンター）から `0 <= i` を得るので、再帰の添字は上限しか分からない。(4) 戻り辺を持つ関数はメモリ事実（`!tbaa`・`!alias.scope`・`!noalias`）を失い、捕捉を持つ関数（持ち上げた `let rec`）は仮引数の事実も失う |
| 手本にする既存実装 | `src/check.rs:3628-3678`（`allows_self_tail_arguments` と `forwards_shared_borrow_parameter`。PR35 の「そのまま転送」の判定）、`src/llvm/emitter_expr.rs:1953-1967`・`2047-2051`（`OwnedMove` の仮引数をそのまま転送し、`drop_all_except` で解放から外す経路）、`src/llvm_control.rs:472`・`501`（`borrowed_locals` への一時的な登録）、`src/ranges_flow.rs:169-234`（`prove` の、帰納的な候補を仮定して反証されたら外してやり直す反復。`MAX_INDUCTIVE_PASSES`）、`src/call_specialization.rs:111-170`（`Specializations::new` の、モジュール全体を 1 回見て結果を `Arc` で共有する形） |
| 主な影響ファイル | `src/self_tail.rs`, `src/lib.rs`, `src/check.rs`, `src/kg_capture.rs`, `src/ranges.rs`, `src/ranges_flow.rs`, `src/llvm.rs`, `src/llvm/emitter_expr.rs`, `src/llvm_facts.rs`, `src/llvm_ranges.rs`, `tests/tail_recursion.rs`, `tests/local_recursion.rs`, `tests/call_specialization.rs`, `tests/bounds_checks.rs`, `tests/integer_ranges.rs`, `tests/param_facts.rs`, `tests/preemption.rs`, `tests/kg.rs`, `docs/language/06-numerics-recursion-abi.md`, `docs/language/05-control-and-expressions.md`, `docs/architecture/04-ownership-and-lowering.md`, `docs/architecture/05-llvm-wasm-and-abi.md` |
| 計測対象 | 深さ 1,000,000 の再帰が完走するか（Native と `wasm32` の `-O0`・`-O3`）、`-O0` の IR の境界検査の個数とオーバーフローフラグの個数、IR のメモリ事実の行数、[PX08](PX08-paired-style-benchmarks-and-special-case-ledger-test.md) の対（`def rec`・`let rec`・利用者定義の高階の畳み込み）の 1 要素あたりの命令数、`benchmarks/run-apps.mjs` |

## 実装者向け早見

- **調査の指示と、コードで確かめた事実の違い**: 調査では「`is_self` が `borrowed_worker` を除くので、コールバックを特殊化したワーカーがループにならない」としていました。HEAD では違います。コールバックを特殊化したワーカーは `borrowed: 0` で要求されるので（`src/llvm/emitter_expr.rs:5953-5957`）、`borrowed_worker` は偽です。ループにならない理由は、関数値の仮引数が `carries_loans` で真になり（`src/check.rs:1095`）、`allows_self_tail_arguments` が偽を返すことです。特殊化していない元の関数も同じ理由でループになりません。
- `borrowed_worker` が真になるのは、捕捉を借りて呼ぶワーカー（`borrowed: target.bound`、`src/llvm/emitter_expr.rs:6533-6549`）です。捕捉を持つ `let rec` を、定義した本体から呼ぶと、このワーカーが使われます。ワーカーは 1 反復目を実行し、自己呼び出しを `@tz.fn.<名前>`（ループを持つ側）への通常の呼び出しにします。スタックは 1 段増えるだけですが、1 反復目のローカルだけが最後に解放されます（「現状と計測」の解放の順序）。
- 変更は 5 つの Phase に分かれます。Phase 4・5 は承認が要るので、独立の Phase にしてあります。
  1. **Phase 1**: 自己末尾呼び出しをジャンプにするかどうかを、関数ごとの計画 `self_tail::Plan` に 1 回だけ求め、出力・範囲解析・知識グラフが同じ計画を読む。借用ワーカーの自己末尾呼び出しをジャンプにする（D2）。
  2. **Phase 2**: 反復をまたいで変わる整数の仮引数に、ループ不変の事実 `p >= 0` を与える。初期値は呼び出し箇所から取り、戻り辺で保たれることを確かめる。
  3. **Phase 3**: 戻り辺を持つ関数と、捕捉を持つ関数に、メモリ事実と仮引数の事実を与える。
  4. **Phase 4**（D1、要承認）: 関数値を持つ仮引数をそのまま転送する呼び出しを、元の関数とコールバックを特殊化したワーカーの両方で、ジャンプにする。
  5. **Phase 5**（D8、要承認）: `ref mut T` の転送、切り直したビュー、`&&`・`||` の右辺。
- 型付き IR にループのノードは足しません（D3）。
- **最初に読む**: `src/llvm/emitter_expr.rs:141-163`・`181-257`・`371-384`・`423-457`・`1469-1475`・`1918-2072`・`2080-2145`、`src/check.rs:3620-3678`・`1087-1111`、`src/ranges.rs:161-195`・`601-619`、`src/ranges_flow.rs:169-234`、`src/llvm_facts.rs:1687-1708`・`965-1057`。

## 目的

1. 自己末尾呼び出しをループにする条件を 1 か所で決め、特殊化したワーカーを含むすべての出力の経路と解析が同じ結果を使う。
2. 関数値を仮引数に持つ再帰（利用者が書く高階の畳み込み）を、`-O0` を含むすべての最適化の水準で定数スタックにする。
3. 添字で回す再帰が、`-O0` の IR で `for` 版と同じ個数の境界検査と、同じオーバーフローフラグを持つ。
4. ループになった再帰と、持ち上げた `let rec` が、ループを持たない関数と同じメモリ事実を持つ。

## 着手条件と停止条件

### 着手条件

- [PW06](_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) の子チケットが `done` であること。特に [PR63](_completed/PR63-owned-aggregate-slot-forwarding-within-functions.md) の Phase 3 と [PR65](_completed/PR65-consuming-call-at-last-use-of-closure-values.md) が、`emit_self_tail_jump` とクロージャの最終使用を変えた後の HEAD から始める。
- D1 の承認がないときは Phase 4 に、D8 の承認がないときは Phase 5 に着手しない。Phase 1〜3 は、承認を待たずに進める。
- before を `target/perf/PR69-before` に取ってあること（「現状と計測」の表と同じ手順）。

### 停止条件

- **S1**: 型検査を通るプログラムで、再利用するフレームのローカルへの借用が、ジャンプの後も残る例が見つかった場合（規則 4〜6 の反例）。その形をループにするのをやめ、例を報告する。
- **S2**: `tests/features.mjs` の `live == 0` の検査、解放の回数を数えるテスト、`tests/local_recursion_fuzz.mjs` のいずれかが失敗し、ジャンプの解放の規則（設計「ジャンプの出力」）を直しても通らない場合。
- **S3**: `TSUZURI_RANGE_FLAGS=audit` で、このチケットが足した事実によるフラグ、またはループ不変の検査がトラップした場合。不変の候補か、`else` 枝の絞り込み（D6）が誤っている。原因の規則を外す。
- **S4**: Phase 3 の後、`-O3` と `-O0` で結果が違うプログラムが見つかった場合。メモリ事実の条件（D7）が誤っている。
- **S5**: [PX08](PX08-paired-style-benchmarks-and-special-case-ledger-test.md) の手続型の種目、または `benchmarks/run-apps.mjs` の種目が、同じ計測機の命令数で 2% を超えて増える場合。

## 現状と計測

計測の条件: 2026-12-17、Apple M1 Max、macOS（Darwin 27.2.0）、`target/release/tsuzuri`（`tsuzuri 2026.12.14+stable.1`、HEAD `83f62df9`）、Apple clang 21.0.0、`--no-kg`。各 1 回の実行です。命令数は `/usr/bin/time -l` の `instructions retired` です。

### パイプラインの順序

- 範囲解析は、関数を出力する直前に、関数ごとに走ります。`FunctionEmitter::emit` が `crate::ranges::analyze(self.module, self.function, …)` を呼び（`src/llvm/emitter_expr.rs:214-218`）、その後で本体を出力します。ワーカーも同じ `self.function` を解析します。`analyze` は、効果の要約（`src/effects.rs:3605`）と知識グラフ（`src/kg/sites.rs:158`）からも呼ばれます。
- 自己末尾呼び出しをジャンプにするかどうかは、出力の途中で `is_self`（`1469-1475`）が呼び出しごとに決めます。同じ判定を、`may_self_tail_call`・`expr_has_self_tail`（`423-457`、`loop:` を作るか）、`body_rebinds_promoted_param`（`1734-1774`）、`emit_tail`（`2118-2129`）、知識グラフの `recursion`（`src/kg_capture.rs:1435`・`1444`）が別々に呼びます。範囲解析は、この判定を知りません。
- メモリ事実は、本体の出力の後で `facts::apply` が付けます。引数 `single_entry` は `self.back_edges.is_empty()` です（`src/llvm/emitter_expr.rs:248-256`）。
- 出力する対象のモジュールは、`ce_inline::inline_std_sync_ces` が書き換えた後のモジュールです（`src/llvm.rs:2827`・`5383`）。[PR66](_completed/PR66-io-direct-run-workers-and-tail-loops.md) の書き換えも同じ場所に入ります。

### ループにならない形

`allows_self_tail_arguments`（`src/check.rs:3628-3659`）は、借用を持ちうる型（`carries_loans`）の仮引数を、次の 2 つの場合だけ許します。持ち上げた `let rec` の捕捉（`index < capture_count`）をそのまま渡す場合と、不変の共有参照 `ref T`（`T` が借用を含まないか、凍結型）をそのまま渡す場合です。`emit_tail`（`src/llvm/emitter_expr.rs:2080-2145`）が末尾位置として扱うのは、ブロックの結果、`if` の両枝、`match` の腕、呼び出し、1 引数のパイプです。

深さ 1,000,000 の実行結果（`-O0` と `-O3`、Native）:

| 形 | 例 | `-O0` | `-O3` |
| --- | --- | --- | --- |
| スカラーの仮引数だけ | `plain (n - 1) (acc + n)` | 完走 | 完走 |
| 関数値の仮引数をそのまま渡す（呼び出し箇所で関数値が分からない） | `hof f (f acc xs[i]) (i + 1) xs` | `trap: stack overflow` | `trap: stack overflow` |
| 同じ形で、呼び出し箇所がラムダ式（特殊化したワーカー） | `my_fold_rec (\acc v -> …) 0 0 xs` | `trap: stack overflow` | 完走 |
| 関数値をフィールドに持つレコードをそのまま渡す | `rec_ops ops (ops.step acc n) (n - 1)` | `trap: stack overflow` | `trap: stack overflow` |
| 関数値への共有参照をそのまま渡す | `ref_fn f ((deref f) acc n) (n - 1)` | `trap: stack overflow` | 完走 |
| `ref mut T` をそのまま渡す | `bump value (n - 1)` | `trap: stack overflow` | 完走 |
| 切り直したビューを渡す | `slice_sum (ref values[1..<values.length]) (acc + values[0])` | `trap: stack overflow` | 完走 |
| `&&`・`||` の右辺 | `i >= xs.length \|\| (xs[i] < c && all_small xs (i + 1))` | `trap: stack overflow` | 完走 |
| 明示的な `return` | `return ret_sum (n - 1) (acc + n)` | `trap: stack overflow` | 完走 |

`-O3` でもあふれる 2 つの形は、関数値を複製して次の呼び出しに渡し、呼び出しから戻った後に元の関数値を解放します（`@tz.closure.clone` の後に呼び出し、その後に `@tz.closure.drop`）。呼び出しの後に解放が残るので、LLVM も末尾呼び出しにできません。

1 要素あたりの命令数（100,000 要素を 20 回。準備だけの実行を引いた値。1,000,000 要素では mode 6 が `-O0` であふれるので、要素数を減らした）:

| 形（`target/scratch/fp-parity-audit/g1/Main.tz`） | `-O0` | `-O3` |
| --- | ---: | ---: |
| `for`（mode 1） | 12.5 | 5.80 |
| `def rec`、スカラーと `ref [i64]`（mode 4。ループになる） | 13.1 | 5.81 |
| `let rec`（mode 5。ループになる） | 13.0 | 5.67 |
| 関数値を仮引数に持つ再帰（mode 6。呼び出しのまま） | 55.2 | 6.11 |
| 関数値を仮引数に持つ `for`（mode 7） | 24.3 | 5.97 |

### 借用ワーカーと解放の順序

`Resource { id }` に、`id` を出力する `Drop` を付け、各反復で 1 個ずつ作る再帰を 3 回の深さで実行しました（`-O0` と `-O3` で同じ結果）。

| 形 | 解放の順序 | 理由 |
| --- | --- | --- |
| `def rec plain`（ループになる） | 3, 2, 1 | 各反復のローカルを、ジャンプの前に解放する |
| 捕捉を持つ `let rec go` を、定義した本体から `go n 0` と呼ぶ | 2, 1, 3 | 1 反復目は借用ワーカー `@tz.specialized.N` の中で通常の呼び出しになり、そのローカルは呼び出しから戻った後に解放される。2 反復目からは `@tz.fn.$lambda.N` のループ |
| 関数値を仮引数に持つ `def rec hof`（呼び出しのまま） | 1, 2, 3 | 通常の呼び出しは、戻った後に解放する |

[docs/language/06-numerics-recursion-abi.md](../docs/language/06-numerics-recursion-abi.md) の「ローカルな `let rec`」は「自分自身への直接の末尾呼び出しは、`def rec` と同じくループになります」と書いています。2 行目の「2, 1, 3」は、この記述と合いません。既存のテスト（`tests/local_recursion.rs` の `deep_local_tail_recursion_does_not_grow_the_stack`）が解放の順序を確かめているのは `def rec` だけです。

### 範囲事実とフラグ

`-O0` の IR で、関数ごとに境界検査（`icmp ult` の後の `@llvm.trap`）と、戻り辺の加算のフラグを数えました。

| 形 | 境界検査 | 戻り辺の `add` |
| --- | ---: | --- |
| `for i in 0 ..< xs.length do total = total + xs[i]` | 0 | `add nsw` |
| `if i >= xs.length then acc else go xs (i + 1) (acc + xs[i])`、呼び出しは `go xs 0 0` | 1 | `add`（フラグなし） |
| `if i < xs.length then go xs (i + 1) (acc + xs[i]) else acc`、呼び出しは `go xs 0 0` | 1 | `add nsw` |
| `if i < 0 \|\| i >= xs.length then acc else go …` | 0 | `add`（フラグなし） |
| `let rec go = \i acc -> if i >= xs.length then acc else go (i + 1) (acc + xs[i])`、呼び出しは `go 0 0` | 1（`$lambda` とワーカーに 1 個ずつ） | `add`（フラグなし） |

- 上限は `if` から分かりますが、`0 <= i` が分からないので検査が残ります。`src/ranges.rs` のテスト `dominating_conjunction_proves_the_then_branch_only`（`2324-2348`）の `upper_only` が、この動作を固定しています。
- フラグが `else` 側に付かないのは、出力時の `enter_else_condition` が区間を絞らないためです（`src/ranges.rs:609-619`。`refine_intervals` は `flow::prove` の中だけ真）。
- 二分探索（`target/scratch/fp-parity-audit/g5/Main.tz` の `imp_bsearch` と `bs_go`）は、`while` 版も再帰版も `sorted[mid]` の検査が残ります。調査の比 1.10 は、範囲事実の差ではありません。原因は特定していません。

### メモリ事実

| 関数 | 仮引数の属性 | 配列の要素の `load` |
| --- | --- | --- |
| `for` の関数 | `ptr noalias nocapture noundef nonnull readonly align 8 dereferenceable(24) %arg0`、`i64 noundef` | `!tbaa` あり |
| 自己末尾再帰の `def rec`（戻り辺あり） | 同じ（`%arg` に付く） | メタデータなし |
| 持ち上げた `let rec`（`capture_count != 0`）と、その借用ワーカー | なし（`ptr %arg0, %tz.array %arg1, i64 %arg2, i64 %arg3`） | メタデータなし |

- `facts::apply`（`src/llvm_facts.rs:1687-1708`）は、`capture_count != 0` または `is_once` の関数に何も付けず、`single_entry` が偽の関数には仮引数の属性だけを付けます。コメントは「Updated self-tail phis never use the entry arguments' pointer provenance」です。
- 由来の解析 `provenance`（`965-1057`）は、`%arg{index}` と `%p{index}` を同じ由来として登録します。仮引数が戻り辺で別のポインターに変わると、`%p{index}` は 2 反復目から `%arg{index}` と違うので、この登録が誤りになります。すべての戻り辺が `%p{index}` 自身を渡す仮引数では、`%p{index}` は常に `%arg{index}` と同じ値です。
- `memory(...)` と結果の `noundef` は、分岐のない本体にだけ付きます（`memory_summarizable`、`1521-1551`）。ループを持つ関数は、戻り辺がなくても対象外です。
- 捕捉つきの関数を除いた理由は、[PR01](_completed/PR01-ownership-facts.md) の D7 で「引数の並びと捕捉の対応を監査する費用に対して、性能上の利点が小さい」です。健全でない例があったわけではありません。
- メモリ事実の有無による `-O3` の命令数の差は、測っていません。

### 展開のヒント、プリエンプション、スタックの大きさ

- 展開のヒント `hint_loop`（`src/llvm/emitter_expr.rs:701-818`）は、64 bit の `for` の範囲ループからだけ呼ばれます（`src/llvm_control.rs:345-347`）。[F16](../_features/_completed/F16-unroll-hint-on-loops-llvm-cannot-unroll.md) の D1 が、計測のうえで「表引きの整数リダクションの `for`」だけに残し、自己末尾呼び出しのヒントを消しました。
- プリエンプションの検査（`src/llvm_preempt.rs`）と、tzroutine のスタックの上限（`src/llvm_tzroutine_stack.rs`）は、IR のテキストを読みます。ループになった再帰は、IR では通常のループなので、今でもループとして扱われます。呼び出しのまま残る再帰は、「再帰の閉路の関数」として、呼び出しの前に検査が入り、スタックの上限は「上限なし」（既定の 1 MiB）になります。並行の入口から到達できない関数には検査が入りません（[PR36](_completed/PR36-callgraph-scoped-tzroutine-boundaries-and-preemption.md)）。この節の内容は、コードを読んで確かめました。検査の個数は測っていません。

## 変えてはいけない意味

1. 引数の評価順序（左から右）と回数を変えない。ジャンプでは、全引数を評価してから仮引数を更新する。
2. 整数の折り返し、トラップの有無・種類・位置を変えない。フラグと検査の省略は、証明があるときだけにする。証明できないときは今の出力のままにする。
3. 解放の回数を変えない。解放の時点は、ループになる呼び出しでだけ変わり、変わり方は、今ループになっている `def rec` と同じにする（ジャンプの前に、スコープの終わりと同じ順序で解放する）。
4. ループにするかどうかは、型と式の形だけで決める。特殊化の予算、最適化の水準、ターゲットによって変えない。特殊化したワーカーと元の関数は、同じ呼び出しを同じ扱いにする。
5. 相互再帰の保証された末尾呼び出し（`guaranteed_tail`、`src/llvm/emitter_expr.rs:1784-1878`）の条件と出力を変えない。
6. Native と WebAssembly、`-O0` と `-O3`、fast バックエンド、分割コード生成で同じ意味にする。IR は決定的に保つ。
7. `@no_trap` などの効果の検査の結果と、知識グラフのトラップ箇所を変えない（D5）。知識グラフの再帰の分類（`self_tail`）は、出力と同じ計画に合わせて変わる。

## 仕様

### Phase 1: 自己末尾呼び出しの計画と、借用ワーカーのループ化

**計画**: 関数 `F` の本体の末尾位置にある、`F` 自身への、引数をすべて渡した呼び出し（1 引数のパイプ `x |> F` を含む）を、**自己末尾呼び出し**と呼びます。末尾位置は、今の `emit_tail` と同じです。計画は、自己末尾呼び出しごとに、各仮引数が**そのまま転送**されているか（実引数が、不変の仮引数 `Local(parameter.id)` そのもの。共有参照の仮引数では、PR35 の再借用の連鎖も含む）を記録します。自己末尾呼び出しは、すべての仮引数が次のどれかを満たすとき**ジャンプ**になり、そうでなければ通常の呼び出しのままです。

1. 型が借用を持たない（`!carries_loans`）。今と同じ。
2. 持ち上げた `let rec` の捕捉で、そのまま転送されている。今と同じ。
3. 不変の共有参照 `ref T`（`T` が借用を含まず未知の型を含まないか、凍結型）で、そのまま転送されている。今と同じ（PR35）。

規則 4（Phase 4）と規則 5・6（Phase 5）は、承認の後に足します。

仮引数は、ジャンプのどれかで別の値に変わるとき**持ち越し**、すべてのジャンプでそのまま転送されるとき**不変**と分類します。

**借用ワーカー（D2）**: `borrowed` が 1 以上のワーカーは、計画がジャンプとした呼び出しのうち、先頭 `borrowed` 個の仮引数がすべてそのまま転送されているものを、自分の `loop` へのジャンプにします。それ以外は、今と同じく `@tz.fn.<名前>` への通常の呼び出しです。

**結果**: 捕捉を持つ `let rec` を定義した本体から呼ぶ形が、ワーカーの中でループになり、解放の順序が「3, 2, 1」になります。Phase 1 では、元の関数（ワーカーでないもの）の IR は変わりません。

**D2 の実装（GA30）**: D2（実装手順 3）は、計画より先に [GA30](../_features/_completed/GA30-capturing-let-rec-first-round-drops-last.md) で実装しました。判定は `is_self`、ジャンプの出力は `emit_self_tail_jump`（どちらも `src/llvm/emitter_expr.rs`）にあります。GA30 は、解放が要らず借用も持たない型の借りた仮引数には、ジャンプで別の値を渡すことも許します（例: `Copy` の数値に部分適用した `def rec`）。その仮引数は、どの反復でも解放されないので、解放の責任が反復で変わりません。実装手順 2 で計画を作るときは、この判定も計画へ移します。「実装者向け早見」と「現状と計測」の「借用ワーカーと解放の順序」は、GA30 より前の動作を書いています。

### Phase 2: ループ形の範囲事実とフラグ

- 持ち越しの整数の仮引数 `p`（64 bit 以下の符号付き整数）に、ループ不変の候補 `p >= 0` を立てます。候補は、次の 2 つがともに成り立つとき採用します。
  - **初期値**: `F` が閉じた関数で、`F` の外からの呼び出しのすべてで、`p` の実引数が「0 以上の整数リテラル」か「コレクションの長さ（`xs.length`、`Array.len xs` など、`length_root` が認める式）」である。
  - **保存**: 候補を仮定して本体を解析したとき、すべてのジャンプで、`p` の新しい値が 0 以上と証明できる（`expr_ge(引数, 0)`）。
- **閉じた関数**は、次をすべて満たす関数です。
  - プログラムの入口、`exported`、テスト・ベンチマークの関数、`is_once`、`module.user_drops` の値、Objective-C へ公開した実装、`module.vtables` に載る関数のどれでもない（到達性の根の一覧 `program_reach_plan`、`src/llvm.rs:8520-8598` と同じ種類）。
  - `direct_references`（`src/llvm.rs:7870-7902`。式が参照する関数の列挙）が `F` を挙げる式が、モジュールの全関数の本体の中で、`F` への引数をすべて渡した直接呼び出しの呼び出し先だけである。持ち上げた `let rec` では、`Closure(F, …)` が不変のローカル 1 個の初期化子で、そのローカルの使用が、引数をすべて渡した呼び出しの呼び出し先だけである場合も認める。
  - `F` の本体に、ジャンプにならない自己呼び出しがない。
- 採用した候補は、関数の入口から本体の全体で成り立つ区間 `[0, 型の最大値]` として、範囲解析の歩行（`flow::prove`）と、出力時の区間に入れます。
- 出力時の `else` 枝でも、条件の否定から区間を絞ります（D6）。
- **結果**: 「範囲事実とフラグ」の表の 2・3・5 行目が、境界検査 0 個、戻り辺 `add nsw` になります。

### Phase 3: 戻り辺と捕捉を持つ関数の事実

- 戻り辺を持つ関数にも、メモリ事実を付けます。由来の根になる仮引数は、すべての戻り辺が `%p{index}` 自身を渡すものだけです。変わる仮引数は、根として登録しません。
- 別名の領域の宣言（`@llvm.experimental.noalias.scope.decl`）は、ループの外（入口ブロック）に置きます。
- `capture_count != 0` の関数（`is_once` と `owned_captures` を除く）に、仮引数の属性とメモリ事実を付けます。捕捉の仮引数（`index < capture_count`）に付けるのは、スカラーの `noundef`、共有参照の属性（今の `parameter_facts` と同じ規則）、32 B を超える凍結した Copy 集約値の属性だけです。`OwnedMove` の捕捉には付けません。

### Phase 4: 関数値を持つ仮引数の転送（D1、要承認）

計画に、規則 4 を足します。

4. 不変の仮引数で、型が**関数値の入れ物**であり、そのまま転送されている。関数値の入れ物は、次のどれかです。
   - 関数の型 `A1 -> … -> R` で、仮引数の型 `A1 …` のどれも借用を持たないもの。
   - 再帰しないレコード・タプル・固定長配列で、借用を持つフィールドがすべて関数値の入れ物であるもの。
   - 関数値の入れ物への共有参照。

**コールバックを特殊化したワーカー**: 計画がジャンプとした呼び出しを、自分の `loop` へのジャンプにします。コールバックの仮引数は規則 4 でそのまま転送されているので、ジャンプ先は同じ特殊化のキーのワーカーです。元の関数も、同じ呼び出しをジャンプにします。

**結果**: 「ループにならない形」の表の 2〜5 行目がループになります。

### Phase 5: 末尾位置と転送の拡張（D8、要承認）

- 規則 5: `ref mut T` の不変の仮引数で、`T` が借用を持たず、そのまま転送されている。
- 規則 6: 規則 3 を満たす型の仮引数に、同じ関数の規則 3 を満たす仮引数（不変）を切り直したビュー `ref q[a..b]`（`..<`・`<..` を含む）を渡す。境界検査は、今と同じく引数の評価の中で行う。
- 末尾位置に、`a || b` と `a && b` の右辺 `b` を足す。`a` の評価と一時値の解放は、`if a then true else b`・`if a then b else false` と同じ順序にする。
- **結果**: 「ループにならない形」の表の 6〜8 行目がループになります。

## 設計

### 計画の置き場所（D3）

- `src/self_tail.rs`（新規。`src/lib.rs` に `mod self_tail;`）に、`pub(crate) fn plan(function: &CheckedFunction, types: &TypeContext<'_>) -> Option<Plan>` を置きます。関数の本体と署名だけから決まる純関数です。自己末尾呼び出しがなければ `None` です。
- `Plan` は、呼び出しの式のアドレス（`ranges::address` と同じ求め方）から「仮引数ごとの、そのまま転送されているか」と「ジャンプか」への対応と、仮引数ごとの分類（不変・持ち越し）を持ちます。アドレスは所属の判定にだけ使い、出力の順序を決めるのに使いません。
- `allows_self_tail_arguments` と `forwards_shared_borrow_parameter` の中身を `plan` へ移します。`is_self`・`may_self_tail_call`・`expr_has_self_tail`・`body_rebinds_promoted_param`・`emit_tail`・`kg_capture::recursion` は、計画を読むように変えます。`FunctionEmitter::emit` は、`ranges::analyze` の前に計画を作ります。
- 出力だけの除外（`DynDispatch` の本体、`cpu_kernel`、`compact_replacement`。`may_self_tail_call` の先頭）は、出力の側に残します。

### ジャンプの出力

`emit_self_tail_jump`（`src/llvm/emitter_expr.rs:1918-2072`）に、次を足します。

- **そのまま転送する仮引数のうち、規則 4・5 のものと、借用ワーカーの借用した仮引数**: 実引数の式を評価しません（規則 2・3 の仮引数は、今の出力のままにします。今も同じ値が `phi` に入っています）。`phi` の入力は `%p{index}` 自身です。所有している仮引数（規則 4 の `own` の関数値など）の格納場所は、`drop_all_except` で解放から外します（`OwnedMove` の `forwarded_slots` と同じ扱い）。
- **ほかの引数の評価の間**: そのまま転送する仮引数のローカルを、`borrowed_locals` に入れます（`src/llvm_control.rs:472`・`501` と同じ、一時的な登録）。ほかの引数がその仮引数を読むとき、ムーブにならず、[PR65](_completed/PR65-consuming-call-at-last-use-of-closure-values.md) の最終使用の消費呼び出しにもなりません。評価が済んだら外します。
- 借用ワーカーの借用した仮引数は、もともと `borrowed_locals` にあり、スコープの解放の一覧に載っていないので、解放の変更は要りません。
- 規則 4 が健全である理由: そのまま転送する値は、この関数の実行が始まる前に作られています。本体がフレームのローカルへの借用をその値の中へ入れるには、関数値を呼んで借用を渡すしかありません。関数値の仮引数の型が借用を持たないので、渡せません。関数値の入れ物の述語は、`Mutex` などの書き換えられるセルで借用を持つものを含みません。

### 範囲解析（Phase 2）

- `ranges::analyze` の署名は変えません。出力だけが使う `analyze_with_initial(module, function, intervals, initial)` を足します。`initial` は、「初期値」の条件を満たす仮引数の番号の集合です（D5）。
- `initial` は、出力の前にモジュールを 1 回歩いて求めます。`escape::recursive_functions` と同じ場所（`src/llvm.rs:3543`）で作り、`Globals` に `Arc` で置きます。直接呼び出しの正規化は `call_specialization::as_saturated_direct_call`（`src/call_specialization.rs:786`）を使います。見る式の数は、モジュールあたり 1,000,000 個を上限にし、超えたら空の集合にします（解析は最適化なので、結果を捨てて今の出力に戻す）。
- 保存の確認は、`flow::prove` の反復に入れます。各回の最初に、候補の区間を `facts.values` へ入れます。歩行が、計画でジャンプとされた呼び出しに着いたら、持ち越しの仮引数の実引数に `expr_ge(引数, 0)` を試し、偽なら候補を反証の集合へ足します。反証が増えた回の結果は捨て、次の回をやり直します。回数が `MAX_INDUCTIVE_PASSES` に達したら、候補をすべて捨てます。PR33 の `refuted` と同じ形です。
- 採用された候補は `RangeFacts` に残し、`prove` の後で `values` に入れ直します。出力時のフラグ（`arithmetic_flags`）は、この区間を使います。
- audit モード（`TSUZURI_RANGE_FLAGS=audit`）では、採用した候補 `p >= 0` を、`loop:` の先頭の検査として出力します。偽ならトラップします。トラップの種類は、`src/llvm_ranges.rs` の `audit` が使う種類と同じにします。見えていない呼び出し元があれば、ここで見つかります。
- `enter_else_condition`（`src/ranges.rs:612-619`）は、出力時にも区間を絞るようにします。比較の否定は `negate_comparison` が正確に求めるので、`then` 枝と同じ強さの証明です。

### メモリ事実（Phase 3）

- `facts::apply` の `single_entry: bool` を、仮引数ごとの「すべての戻り辺で `%p{index}` 自身が渡るか」の配列に替えます。`self.back_edges` の各要素の `values[index]` を `param_name(index)` と比べて作ります。戻り辺がなければ全部が真です。
- `provenance` は、偽の仮引数を根として登録しません（今の `continue` と同じ経路）。スタックの格納場所の由来は、テキスト全体で 1 回だけ書き込まれる格納場所だけを追うので（`stored`、`src/llvm_facts.rs:1068-1097`）、ループの中でも同じ規則のままにします。
- 領域の宣言は、今は本体の先頭（`lines.splice(0..0, …)`）に入ります。ループを持つ関数では、これが `loop:` の中になります。入口ブロックに行を出す一覧を使って、`br label %loop` の前に置きます。[PR63](_completed/PR63-owned-aggregate-slot-forwarding-within-functions.md) の Phase 3 がその一覧を足していれば、それを使います。なければ、このチケットで `FunctionEmitter` に足します。
- 捕捉の仮引数の事実は、`parameter_facts` に `capture_count` を渡して、仕様の 3 種類に絞ります。

### 特別扱いの一般化

- `is_self` の `!self.borrowed_worker` と、`allows_self_tail_arguments` の「捕捉の位置か、`ref T` の仮引数か」の場合分けは、計画の「そのまま転送」の 1 つの規則になります。`is_self`・`allows_self_tail_arguments`・`forwards_shared_borrow_parameter` を消す条件は、実装手順の 2 の後で、既存のテストの IR が 1 byte も変わらないことです。
- 範囲解析が、ループの構文（`for` の範囲、`let mut` のカウンター、`while` の二分探索の形）から得る事実は、このチケットでは残します。再帰には、同じ不変を「初期値と保存」で与えます。`let mut` のカウンター（F19）を同じ仕組みへまとめるのは、Phase 2 の後に、`for`・`while` の種目の IR と命令数が同じか良くなることを確かめてからにします。このチケットではまとめません。
- `facts::apply` の `single_entry` と `capture_count != 0` の 2 つの打ち切りは、Phase 3 で、仮引数ごとの条件に置き換わり、なくなります。

### Wave 6 のチケットとの関係

- [PR63](_completed/PR63-owned-aggregate-slot-forwarding-within-functions.md) の Phase 3 は、32 B を超える所有集約値の仮引数を、反復をまたいで 1 つの格納場所に置きます。その仮引数は `phi` を持たないので、計画の「不変・持ち越し」の分類と、Phase 3 の根の判定の対象になりません。規則 4 のレコード（関数値の入れ物）が 32 B を超える場合は、PR63 の「変わらない引数は書かない」が同じ結果を出します。両方が当てはまるときは、PR63 の経路を優先します。
- [PR66](_completed/PR66-io-direct-run-workers-and-tail-loops.md) は、`IO.run (f …)` を持ち上げた本体の直接呼び出しに書き換えます。書き換えた後の自己呼び出しは、このチケットの計画が通常の自己末尾呼び出しとして分類します。計画は、PR66 の書き換えの後のモジュールに対して作ります。`IO` の関数を見分ける処理は、このチケットに足しません。
- [PR65](_completed/PR65-consuming-call-at-last-use-of-closure-values.md) の消費呼び出しは、そのまま転送する仮引数に対しては、ジャンプの引数の評価の間だけ無効にします（「ジャンプの出力」）。

## 実装手順

### 準備

1. before を取る。「現状と計測」の表を、同じプログラム（`target/scratch/fp-parity-audit/g1/Main.tz` の形と、このチケットの表の式）で取り直し、`target/perf/PR69-before` に置く。

### Phase 1: 計画と借用ワーカー

2. **計画**: `src/self_tail.rs` を作り、今の判定を移す。出力と知識グラフを計画へ切り替える。この段では IR が 1 byte も変わらないことを確かめる。確認: `cargo nextest run --locked --test suite_codegen tail_recursion::`、`cargo nextest run --locked --test suite_frontend local_recursion::`、`cargo nextest run --locked --test suite_tooling kg::`。
3. **借用ワーカー（D2）**: 借用ワーカーのジャンプを実装する。確認: 手順 2 のテストと、`cargo nextest run --locked --test suite_codegen call_specialization::`、`cargo nextest run --locked --test suite_ownership user_drop::`、`node tests/local_recursion_fuzz.mjs target/debug/tsuzuri`。

### Phase 2: ループ形の範囲事実とフラグ

4. `initial` の歩行、`prove` の反復、audit モードの検査、出力時の区間を実装する。確認: `cargo nextest run --locked --lib ranges::`、`cargo nextest run --locked --test suite_numeric bounds_checks::`、`cargo nextest run --locked --test suite_numeric integer_ranges::`、`node tests/range_flags_audit.mjs target/debug/tsuzuri quick`、`node tests/integer_ranges_fuzz.mjs target/debug/tsuzuri`。

### Phase 3: 戻り辺と捕捉を持つ関数の事実

5. `facts::apply` と `parameter_facts` を変える。確認: `cargo nextest run --locked --test suite_ownership param_facts::`、`node tests/features.mjs target/debug/tsuzuri param_facts`。

### Phase 4: 関数値を持つ仮引数の転送

6. （D1 の承認の後）規則 4 と、「ジャンプの出力」の転送を実装する。確認: 手順 2・3 のテストと、`cargo nextest run --locked --test suite_concurrency preemption::`、`node tests/stack_overflow.mjs target/debug/tsuzuri`。

### Phase 5: 末尾位置と転送の拡張

7. （D8 の承認の後）規則 5・6 と、`&&`・`||` の末尾位置を実装する。確認: 手順 2・3・6 のテスト。

### 各 Phase の後

8. Native の `-O0`・`-O3` と `wasm32`・`wasm64` で `node tests/features.mjs` の全 shard と `tsuzuri test --doc std` を通す。fast バックエンドは、README の「検証と性能測定」にある `node tests/fast_backend.mjs programs target/release/tsuzuri`（LLVM と fast の両方で実行して出力を比べる）と `TSUZURI_OBJDUMP=llvm-objdump node tests/stack.mjs target/release/tsuzuri` で確かめる。
9. after を取り、S5 を判定する。文書を更新する。

## テスト計画

新しいテストは、既存のファイルに足します（新しいファイルを作らないので、`tests/suite_*.rs` の変更は要りません）。期待値は、ここに書いた規則から手で求めます。

- `tests/tail_recursion.rs`（`suite_codegen`）:
  - 計画の規則 1〜4 のそれぞれについて、`function_ir` の本体に `br label %loop` があり、自分への `call` がないこと。規則を満たさない形（関数値の仮引数に別の関数値を渡す、仮引数の型が `ref i64 -> i64` の関数値、`Mutex<[unit -> i64]>` への参照、`mut` の仮引数）が、今と同じく `call` であること。
  - 関数値の仮引数を持つ再帰（「ループにならない形」の表の 2・4・5 行目）が、深さ 1,000,000 で、Native と `wasm32` の `-O0`・`-O3` で完走すること。手本は `pr57_large_owned_self_tail_recursion_runs_100k_depth_in_constant_stack`（`run_tests` で実行する）。
  - `go f (consume f) …` のように、そのまま転送する関数値を、ほかの引数が消費する形で、結果と確保の残り（`live == 0`）が正しいこと。
  - Phase 5 の 3 つの形。
- `tests/local_recursion.rs`（`suite_frontend`）: 捕捉を持つ `let rec` を定義した本体から呼ぶ形で、ワーカーの本体に `br label %loop` があり、`@tz.fn.$lambda.` への `call` がないこと。`Drop` が `id` を出力する値を各反復で作り、出力が「3, 2, 1」の順であること（`deep_local_tail_recursion_does_not_grow_the_stack` と同じ実行の仕方）。
- `tests/call_specialization.rs`（`suite_codegen`）: ラムダ式を渡した `my_fold_rec` のワーカーが `br label %loop` を持ち、`@tz.specialized.` への自己呼び出しを持たないこと。特殊化の予算を使い切った構成でも、元の関数が同じくループであること。
- `tests/bounds_checks.rs`（`suite_numeric`）: 「範囲事実とフラグ」の表の 2・3・5 行目で、`TrapKind::BoundsCheck` の箇所が 0 個であること（`sites` を使う）。初期値が負になりうる呼び出し（`go xs start 0`）、`export` した関数、関数を値として渡すプログラム、ジャンプの引数が 0 以上と証明できない再帰（`if i < -5 then acc else go xs (i - 1) …`）では、検査が残ること。
- `tests/integer_ranges.rs`（`suite_numeric`）: `else` 側の戻り辺が `add nsw` を持つこと。audit モードで、同じプログラムがトラップしないこと。
- `tests/param_facts.rs`（`suite_ownership`）: 戻り辺を持つ関数で、そのまま転送する `ref [i64]` の読み出しに `!tbaa` があること。切り直したビューを渡す関数（Phase 5 の後）では、その仮引数の読み出しにメタデータがないこと。捕捉を持つラムダ式の仮引数に、仕様の 3 種類の属性だけが付くこと。
- `tests/kg.rs`（`suite_tooling`）: 関数値の仮引数を持つ再帰の分類が `self_tail` であること。

**既存のテストへの影響**（期待値を変えてよいのは、次だけです）:

- `tests/tail_recursion.rs` の `loops_unchanged_shared_borrow_parameters_and_preserves_sound_fallbacks`: 通常の呼び出しのままとしている 6 つの形のうち、「shared borrow of closure」が Phase 4（D1）で、「exclusive reference parameter」と「subslice argument」が Phase 5（D8）で、ループの側へ移る。
- `tests/param_facts.rs` の `captured_workers_and_tzroutine_bodies_keep_their_existing_contracts`: `@tz.fn.$lambda.` の見出しに属性が付く。`@tz.fn.$once.` は変わらない。
- `tests/kg.rs` の再帰の分類と、`tests/preemption.rs` の検査の位置: 対象の関数がループになる場合だけ変わる。

## ドキュメント

- [docs/language/06-numerics-recursion-abi.md](../docs/language/06-numerics-recursion-abi.md) の「再帰とスタック」と「ローカルな `let rec`」: ループになる条件の一覧に、規則 4（D1）と規則 5・6、`&&`・`||`（D8）を足す。「関数値仮引数は通常の呼び出しになります」の記述を直す。承認されなかった Phase の分は書かない。
- [docs/language/05-control-and-expressions.md](../docs/language/05-control-and-expressions.md) の「配列・連結リストとレコード」: 範囲内と証明できる添字の一覧に、Phase 2 の条件（閉じた関数、初期値、保存）を足す。「早期リターン」の `return f x` の記述は変えない。
- [docs/architecture/05-llvm-wasm-and-abi.md](../docs/architecture/05-llvm-wasm-and-abi.md) の「末尾再帰」と「LLVM」、[docs/architecture/04-ownership-and-lowering.md](../docs/architecture/04-ownership-and-lowering.md) の「ローカルな `let rec`（B09）」と「継続の特殊化」: 計画、ワーカーのジャンプ、ループ不変の候補、メモリ事実の条件を書く。
- 利用者から見える振る舞い（ループになる条件、解放の時点）が変わるので、`Tsuzuri-Reference` の `functions.md`・`drop.md` と、添字の証明を説明するページを同期する。

## 受け入れ条件

- [x] Phase 1: 捕捉を持つ `let rec` を定義した本体から呼ぶ形の解放の順序が、`def rec` と同じになる（起票時は「2, 1, 3」）。この段で、ワーカーでない関数の IR が変わらない（GA30 で D2 実装済み、`self_tail::Plan` へ集約）。
- [x] Phase 4: 「ループにならない形」の表の 2〜5 行目が、Native と `wasm32` の `-O0`・`-O3` で、深さ 1,000,000 を完走する（`tail_recursion::pr69_function_carriers_exclusive_borrows_reslices_and_short_circuit_loop`）。
- [ ] Phase 4: 関数値を仮引数に持つ再帰の `-O0` の 1 要素あたりの命令数が、関数値を仮引数に持つ `for` 版の 1.2 倍以下になる（統合ブランチでの `--release` 計測待ち）。
- [x] Phase 2: 「範囲事実とフラグ」の表の 2・3・5 行目が、`-O0` の IR で境界検査 0 個、戻り辺 `add nsw`（`add nuw nsw` を含む）になる。`node tests/range_flags_audit.mjs target/debug/tsuzuri quick` が通る。
- [x] Phase 3: 「メモリ事実」の表の 2・3 行目の読み出しに `!tbaa` が付き、3 行目の仮引数に属性が付く。
- [x] Phase 4: ワーカーと元の関数が、同じ自己末尾呼び出しを同じ扱いにする（`call_specialization::pr69_callback_specialized_recursive_worker_and_original_both_loop`）。
- [x] Phase 5: 「ループにならない形」の表の 6〜8 行目が、Native と `wasm32` の `-O0`・`-O3` で、深さ 1,000,000 を完走する。
- [ ] 解放の回数を数えるテスト、`live == 0` のスイート、`tests/local_recursion_fuzz.mjs`、fast バックエンドのスイートが通る（`user_drop::`・`consume_fwd` `allocs == frees`・`local_recursion_fuzz.mjs`・`stack_overflow.mjs`・`param_facts` は通過済み。fast バックエンドと全 `features.mjs` shard は統合ブランチの T2/`--release` 検証待ち）。
- [ ] [PX08](PX08-paired-style-benchmarks-and-special-case-ledger-test.md) の `def rec`・`let rec`・利用者定義の高階の畳み込みの対が、`-O3` で 1.00 のままで、手続型の種目と `benchmarks/run-apps.mjs` が遅くならない（S5）。値を記録する（統合ブランチでの `--release` 計測待ち）。

## 落とし穴

- 計画は、出力するモジュール（`ce_inline` と PR66 の書き換えの後）の式のアドレスで引きます。書き換えの前のモジュールで作った計画を、後のモジュールの出力に使うと、どの呼び出しも見つかりません。知識グラフは、自分が見ているモジュールで計画を作ります。
- そのまま転送する `own` の関数値を、評価せずに `phi` へ渡すだけでは足りません。ほかの引数がその関数値をムーブまたは消費すると、次の反復が解放済みの環境を読みます。引数の評価の間、`borrowed_locals` に入れます。
- 借用ワーカーで、借用した仮引数に別の値を渡す自己呼び出しは、ジャンプにできません。1 反復目は借りた値、2 反復目からは所有する値になり、解放の責任が反復で変わるためです。
- `initial` は、呼び出し箇所がすべて見えているときだけ使えます。関数を値として使う箇所、`export`、テストの入口が 1 つでもあれば、候補を立てません。[PR72](PR72-facts-across-lambda-and-internal-function-boundaries.md) の Phase 2 が、この歩行を、区間と長さの関係を運ぶ表に置き換えます。重複して実装しないよう、`initial` を求める関数は 1 つにまとめておきます。
- 持ち越しの仮引数は、`Scan` では `fixed`（宣言が 1 回で `mut` でない）に入ります。条件から得た事実は、その反復の中でだけ成り立ちます。ループ不変の区間だけを、反復をまたいで使います。
- `else` 枝の絞り込みを出力時に有効にすると、再帰でない関数の `else` 枝にもフラグが付きます。`tests/integer_ranges.rs` の `proven_mode_flags_exactly_the_loop_increments_that_a_loop_shape_proves` などが、フラグの付く命令を数えている場合は、期待値を独立に求め直します。
- 領域の宣言をループの中に置いたままにすると、LLVM は領域を反復ごとの別のものとして扱い、反復をまたぐ最適化に使いません。

## 対象外

- 相互再帰（`guaranteed_tail` と `musttail`）。条件も出力も変えない。
- 末尾でない再帰に、蓄積引数を足してループにする変換。
- 明示的な `return f x` を末尾位置にすること（D9）。
- `IO` の関数の再帰（[PR66](_completed/PR66-io-direct-run-workers-and-tail-loops.md)）。
- 仮引数の型が借用を持つ関数値（`'s -> ref 'a -> 's` など）を持つ再帰のループ化。型検査が「短い借用を長く生きるセルへ入れられない」ことを保証していると確かめられれば、規則 4 の条件を外せる。別のチケットで確かめる。
- 長さとの関係（`hi <= xs.length`）のループ不変と、呼び出し箇所の範囲解析の結果を使う初期値（[PR72](PR72-facts-across-lambda-and-internal-function-boundaries.md) の Phase 2）。
- 展開のヒントを自己末尾のループへ広げること（D9）。
- 型付き IR へループのノードを足すこと（D3）。

## 決定事項

- **D1**（要承認）: 関数値の入れ物の仮引数を、そのまま転送する自己末尾呼び出しを、ループにする（規則 4）。元の関数とワーカーの両方に適用する。言語仕様の「再帰とスタック」の記述と、該当する関数の解放の時点が変わる。推奨は承認である。承認されないときは、Phase 4 を実装しない。
- **D2**（委任で決定）: 借用ワーカーの自己末尾呼び出しを、借用した仮引数がそのまま転送されるときジャンプにする。言語仕様が「ループになる」と書いている `let rec` の、1 反復目の解放の順序を、仕様どおりに直す修正として扱う。利用者から見える解放の順序が変わるので、PR の説明に明記する。
- **D3**（委任で決定）: 型付き IR にループのノードを足さず、関数ごとの計画を、出力・範囲解析・知識グラフが共有する。ノードを足すと、所有権検査・効果の要約・最終使用・知識グラフなど、式を歩くすべての処理に腕を足すことになる。計画は、同じ解析結果を、式を変えずに与える。
- **D4**（委任で決定）: ループ不変の候補は `p >= 0` だけにする。添字の再帰と、0 まで数える再帰の両方が、この 1 種類で `for` 版と同じ検査の個数になる。長さとの関係は [PR72](PR72-facts-across-lambda-and-internal-function-boundaries.md) で扱う。
- **D5**（委任で決定）: 呼び出し箇所から求めた初期値は、出力だけが使う。効果の要約（`@no_trap`）と知識グラフは使わない。`@no_trap` の合否が、離れた場所にある呼び出しの書き方で変わるのを避ける。出力が検査を多く省く向きの差なので、効果の検査は保守的なままである。
- **D6**（委任で決定）: 出力時の `else` 枝でも区間を絞る。PR24 は、境界検査の証明だけを対象にして、フラグを変えなかった。`then` 枝と同じ証明なので、同じ結果にする。S3 に当たるときは、この変更だけを戻す。
- **D7**（委任で決定）: メモリ事実の根は、すべての戻り辺でそのまま渡る仮引数だけにする。捕捉の仮引数の事実は、3 種類に絞る（PR01 の D7 の見直し。持ち上げた `let rec` が事実を失わないようにするため）。
- **D8**（要承認）: Phase 5 の 3 つの形をループにする。D1 と同じく、言語仕様の記述と解放の時点が変わる。承認されないときは、Phase 5 を実装しない。
- **D9**（委任で決定）: 明示的な `return f x` と、展開のヒントは変えない。`return` は、言語仕様が「`f x` を評価した後に現在のスコープを解放する」と契約として書いている。展開のヒントは、F16 が計測のうえで自己末尾のループから消した。Phase 2 の後に、`match_dispatch` の形を再帰で書いた版を [PX08](PX08-paired-style-benchmarks-and-special-case-ledger-test.md) の対で測り、`for` 版より遅いときに別のチケットを起こす。

## 実装と検証（2026-12-20）

### 実装内容（Phase 1〜5）

- **Phase 1（計画と D2）**: `src/self_tail.rs` を追加し、`CheckedFunction::allows_self_tail_arguments`・`forwards_shared_borrow` の判定を `self_tail::plan`／`plan_for_kg`・`forwards_shared_borrow` へ集約。`FunctionEmitter`・`llvm_forward`・`llvm_io_direct`・`kg_capture::recursion` を `Plan` 経由へ切替。借用ワーカーのループ化（D2）は GA30 で実装済みの `worker_allows` 規則を `CallPlan` へ統合。
- **Phase 2（ループ形の範囲事実と D6）**: `self_tail::initial_non_negative`（モジュール上限 1,000,000 ノード、閉じた関数判定、`call_specialization::as_saturated_direct_call` と局所 `let rec` の不変束縛に対応）を `Globals`／`WorkerGlobalsTemplate` へ保持し、出力専用の `ranges::analyze_with_initial` だけを `flow::prove` の反復（`MAX_INDUCTIVE_PASSES`）へ接続（`@no_trap` と知識グラフの `ranges::analyze` は不変）。`enter_else_condition` は出力時にも区間を縮小（D6）。`TSUZURI_RANGE_FLAGS=audit` では採用候補ごとに `%loop` 先頭で `icmp sge i{bits} %p{index}, 0` を検査。
- **Phase 3（D7 メモリ事実と捕捉仮引数属性）**: `facts::apply` の `single_entry: bool` を `back_edge_unchanged: Option<&[bool]>` へ置換し、全バックエッジで不変な仮引数だけを `provenance` の根へ登録。`lines` 引数を `&mut [String]` 化し、`@llvm.experimental.noalias.scope.decl` を `Facts::entry_lines` 経由で `FunctionEmitter::entry_lines`（ループ外）へ配置。`is_once`／`owned_captures` 以外の捕捉付き関数に属性・事実を付与し、捕捉仮引数はスカラーの `noundef`・共有参照の既存属性・32 B 超の凍結 Copy 集約値の属性の 3 種類に限定（`OwnedMove` と `ref mut` の捕捉は除外）。
- **Phase 4（D1 規則 4）**: `ParamPass::FunctionCarrier`（借用を持たない仮引数だけを取る関数型、借用フィールドがすべて関数値の入れ物である非再帰レコード・タプル・固定長配列、およびそれらへの共有参照）を追加。実引数評価をスキップし、他引数評価中は `borrowed_locals` へ一時登録して複製または借用を維持（所有スロットは `forwarded_slots` で解放から除外）。`src/copies.rs` も同じ `self_tail::Plan::borrows_forwarded_carrier` で整合。
- **Phase 5（D8 規則 5・6 と `&&`／`||` 右辺）**: `ParamPass::ExclusiveBorrow`（`T` が借用を持たない不変 `ref mut T` の転送）、`is_resliced_shared_view`（規則 3 の不変仮引数を切り直した共有ビュー `ref q[a..b]`。境界検査を維持し持ち越し扱い）、および `emit_tail`／`self_tail`／`ranges_flow` での `&&`・`||` 右辺末尾位置を追加。

### HEAD との差分・判断

- D2 は着手前に GA30 で実装済みのため、その判定を `self_tail::CallPlan::worker_allows` へ統合。
- `@llvm.experimental.noalias.scope.decl` 配置用の `FunctionEmitter::entry_lines` は PR63 で既に存在したため再利用し、`Facts::entry_lines` から追加する形へ整理。
- `copies::sites` の `debug_assertions` 検証（`consume_fwd f (acc + consume f n) (n - 1)`）で、他引数評価中の一時借用による複製が未登録として検出されたため、`self_tail::Plan::borrows_forwarded_carrier` を `src/copies.rs` へ接続。
- `ranges_flow.rs` の `&&`／`||` 条件縮小は、既存の `ranges::tests::a_condition_that_assigns_a_position_opens_no_window_for_it`（`lexer`）および `@no_trap` の不変条件を保持するため、`self_tail.has_jump_in(right)` の場合に限定。
- `RangeFacts::in_flow` は `collection_length_interval` で引き続き使用されるため維持。
- 共有集約ホットスポット（`docs/language.md`、`docs/architecture.md`、`docs/benchmarks.md`、`_features/README.md`、`_perfs/README.md`）および `--release` 計測・`Tsuzuri-Reference` 同期・全 shard T2 は親の統合ブランチで実施予定。

### 検証結果（T0／T1）

- `cargo fmt --all -- --check`: 通過
- `cargo clippy --workspace --all-targets -- -D warnings`: 通過（エラー・警告 0）
- `cargo build --locked --bin tsuzuri`: 通過
- `cargo nextest run --locked --lib -E "test(ranges::) | test(facts::)"`: 通過（`facts::` 13 件・`ranges::` 27 件、計 40 件。`facts::` 修正後再実行も通過）
- `cargo nextest run --locked --test suite_codegen -E "test(tail_recursion::) | test(call_specialization::)"`: 通過（計 43 件）
- `cargo nextest run --locked --test suite_frontend local_recursion::`: 通過（15 件）
- `cargo nextest run --locked --test suite_tooling kg::`: 通過（44 件）
- `cargo nextest run --locked --test suite_ownership -E "test(user_drop::) | test(param_facts::)"`: 通過（計 51 件）
- `cargo nextest run --locked --test suite_numeric -E "test(bounds_checks::) | test(integer_ranges::)"`: 通過（計 41 件）
- `cargo nextest run --locked --test suite_concurrency preemption::`: 通過（9 件）
- `node tests/local_recursion_fuzz.mjs target/debug/tsuzuri`: 通過（40 programs）
- `node tests/range_flags_audit.mjs target/debug/tsuzuri quick`: 通過（audit/proven 7 suites + fuzz 30 programs, 1,492,686 calls）
- `node tests/integer_ranges_fuzz.mjs target/debug/tsuzuri`: 通過（20 programs, 1,059,978 calls）
- `node tests/features.mjs target/debug/tsuzuri param_facts`: 通過（146 cases）
- `node tests/stack_overflow.mjs target/debug/tsuzuri`: 通過（22 cases）

### 更新文書（章ソースのみ）

- `docs/language/06-numerics-recursion-abi.md`
- `docs/language/05-control-and-expressions.md`
- `docs/architecture/04-ownership-and-lowering.md`
- `docs/architecture/05-llvm-wasm-and-abi.md`

### 主な変更ファイル

- `src/self_tail.rs`（新規）, `src/lib.rs`, `src/check.rs`, `src/copies.rs`, `src/kg_capture.rs`, `src/llvm_io_direct.rs`, `src/ranges.rs`, `src/ranges_flow.rs`, `src/llvm.rs`, `src/llvm_forward.rs`, `src/llvm/emitter_expr.rs`, `src/llvm_facts.rs`
- `tests/tail_recursion.rs`, `tests/call_specialization.rs`, `tests/bounds_checks.rs`, `tests/integer_ranges.rs`, `tests/param_facts.rs`, `tests/kg.rs`
- `docs/language/06-numerics-recursion-abi.md`, `docs/language/05-control-and-expressions.md`, `docs/architecture/04-ownership-and-lowering.md`, `docs/architecture/05-llvm-wasm-and-abi.md`
- `_perfs/_completed/PR69-self-tail-loop-normalization-before-analyses.md`（`_perfs/` から移動）
