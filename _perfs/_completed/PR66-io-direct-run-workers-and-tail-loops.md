# PR66: 作ってすぐ実行する `IO` の値（`let!`・`do!`・`return!` の `IO.run (f args)`）を、関数値を作らずに本体の直接呼び出しへ下降し、末尾の自己再帰をループにする

| 項目 | 内容 |
| --- | --- |
| ID | PR66 |
| 分類 | 実行速度・メモリ（汎用のコード生成の変更。Wave 6 の子チケット） |
| 優先度 | P2（`IO` の関数を `let!` で呼ぶたびの環境の確保と間接呼び出しをなくす。`IO` で書いた再帰のループが、反復ごとにスタックを使わなくなる） |
| 規模 | M |
| 依存 | [PW04](PW04-wave4-idiomatic-functional-performance-parity.md), ([PX07](../PX07-owned-handoff-and-drop-measurement.md)), ([PR65](../PR65-consuming-call-at-last-use-of-closure-values.md)) |
| 後続 | [PW06](../PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) |
| 関連 | [PM29](PM29-non-escaping-ce-thunk-and-small-buffer-stack-promotion.md)（`Maybe`・`Result` の CE の直接下降。`IO` は対象外だった）, [B12](../../_features/_completed/B12-io-builder-mutable-loops.md)（`IO { }` の直接のサンク）, [PM09](PM09-stack-and-tail-calls.md)（自己末尾再帰のループ化と `musttail`）, [PR55](PR55-generic-pipeline-callback-specialization-and-uncurried-apply.md) |
| 親 | [PW06](../PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) |
| 状態 | done |
| 起票 | 2026-12-17（`benchmarks/algorithm` の `Tsuzuri (FP)` の調査に基づく起票。HEAD `97017e1f`、コンパイラ SHA-256 `abe82e4a…`。行番号は HEAD `97017e1f` で確認した。独立レビューは未実施） |
| 承認 | 不要（`IO` の値を作ってすぐ 1 回実行する箇所だけを書き換える内部最適化で、実行の順序と結果を変えない。定数スタックを言語仕様の保証にはしない。判断を D1〜D11 に記録する） |
| 改善する劣位 | `IO { ... }` は `IO.thunk (\_ -> 本体)` に、`let!`・`do!`・`return!` は `IO.run e` に展開される。`e` が `IO` を返す関数の呼び出しのとき、関数値（環境）を確保し、`IO.run` が記述子を通して間接に呼ぶ。`def rec f … = \… -> IO { …; return! f … }` の再帰は、反復ごとに「サンクの本体 → `IO.run` → 次のサンクの本体」と入れ子になり、ループにならない。`regex` の `tsuzuri_fp` のハーネスは、400 サンプルでスタックが 406 段になる |
| 手本にする既存実装 | `src/llvm_ce_inline.rs`（コード生成の前に、標準の `Maybe`・`Result` の CE の操作を型付き AST の上で書き換える。標準ライブラリの関数であることを `ModuleOrigin::Std` で確かめる）、`src/llvm/emitter_expr.rs:1918-2070`（`emit_self_tail_jump`） |
| 主な影響ファイル | `src/llvm_io_direct.rs`, `src/llvm.rs`, `src/llvm/emitter_expr.rs`（`borrows_parameter`・`emit_self_tail_jump`）, `src/check.rs`（`forwards_shared_borrow`）, `tests/computations.rs`, `tests/computations.mjs`, `tests/tail_recursion.rs`, `tests/coverage.rs`, `docs/architecture/03-frontend-and-types.md`, `docs/architecture/04-ownership-and-lowering.md`, `docs/architecture/05-llvm-wasm-and-abi.md`, `docs/language/04-computation-and-concurrency.md`, `docs/language/06-numerics-recursion-abi.md` |
| 計測対象 | `node benchmarks/run-handoff.mjs --suite algorithm`（1 サンプルあたりの RSS の増分）、`benchmarks/run-computations.mjs`（`IO` の種目の時間と確保の回数）、`benchmarks/run-apps.mjs` |

## 実装者向け早見

- 書き換えるのは、`IO.run (f a1 … an)` の形だけです。`f` は、本体が `IO.thunk (関数値)` そのものである関数です。この式を、`f` のサンクの本体（持ち上げ済みの関数）の直接呼び出しに置き換えます。捕捉した値の解放の時点がプログラムから見えるときは、書き換えません（D7）。
- `f` 自身は残します。`IO` の値を変数に入れる、返す、2 回以上実行する箇所は、今のままです。
- サンクの本体の末尾に `IO.run (f …)` があれば、書き換えの後は自分自身への直接の末尾呼び出しになります。今ある自己末尾再帰のループ化が、そのまま働きます。
- 書き換えは、`src/llvm_ce_inline.rs` と同じく、コード生成の最初に型付き AST の上で行います。
- **最初に読む**: `src/computation.rs:663-683`（`io_direct_thunk`）・`685-938`（`io_direct_block`）、`std/IO.tc:1-40`、`src/llvm_ce_inline.rs:42-73`・`184-259`・`506-562`、`src/closures.rs:1087-1137`、`src/llvm/emitter_expr.rs:1469-1475`（`is_self`）・`2118-2129`。

## 目的

1. `IO` を返す関数を `let!`・`do!`・`return!`・`match!` で呼ぶとき、関数値の確保と間接呼び出しをなくす。
2. `IO` で書いた自己末尾再帰（`return! f …`）を、スタックを使わないループにする。
3. `IO` の値をほかの使い方（保持、受け渡し、複数回の実行）で使うコードの意味を変えない。

## 着手条件と停止条件

### 着手条件

- [PX07](../PX07-owned-handoff-and-drop-measurement.md) が `done` であること。
- before を `target/perf/PR66-before` に取ってあること。

### 停止条件

- **S1**: `IO` の値を 2 回以上実行するテスト（`tests/computations.mjs:474-541`）、`IO` の中の `let mut` とループのテスト（`tests/computations.rs` の `io_builder_mutable_loops_and_capture_safety`、1631 行）、捕捉の規則の否定テスト（`tests/computations.mjs:675-691`）の結果が変わる場合。
- **S2**: 書き換えた呼び出しで、引数の評価順序、または `f` の呼び出しと実行の間に挟まる式の順序が変わる場合。
- **S3**: 持ち上げ済みのサンクの本体が、書き換えの後に自己再帰になり、`alwaysinline` の指定（`src/llvm/emitter_expr.rs:292-298`）と両立しない場合。再帰になる本体から `alwaysinline` を外しても直らなければ、止めて報告する。

## 現状と計測

展開の現状（HEAD `97017e1f`）:

- 明示の `IO { ... }` は、ビルダーの操作を使いません。`io_direct_thunk`（`src/computation.rs:663-683`）が `IO.thunk (\_ -> 本体)` を作り、`io_direct_block`（`685-938`）が文を書き換えます。`let! x = e` は `let x = IO.run e`（`696-701`）、`do! e` は `IO.run e`（`754-765`）、`return e` は `e`（`780`）、`return! e` は `IO.run e`（`781`）、`match! e` は対象を `IO.run` にします（`884`）。
- `std/IO.tc:1` は `record IO<'a> { work: unit -> 'a }`、`32` は `private def run :: own IO<'a> -> 'a = \action -> action.work ()`、`35` は `private def thunk :: own (unit -> 'a) -> IO<'a> = \work -> IO { work: work }` です。
- 関数の結果が `IO` でない本体の中の `let!`（`benchmarks/algorithm/*/tsuzuri_fp/Main.tz` の `main` のように、結果が `i32` の関数）も、同じ直接の経路で `IO.run e` になります（`src/computation.rs:2051-2064`・`2206-2226`・`1737-1749`）。
- 匿名関数は、クロージャの段で持ち上げられます。持ち上げた関数の仮引数は「捕捉、続いて自分の仮引数」で（`src/closures.rs:1087-1122`）、式は `Closure(id, …)` になります（`1124-1137`）。持ち上げた関数はモジュール `$lambda` に属し、native では `alwaysinline` が付きます（`src/llvm/emitter_expr.rs:292-298`）。

再帰の実行（`benchmarks/algorithm/regex/tsuzuri_fp/Main.tz:114-127` の `time_samples_state_loop`）:

1. `return! time_samples_state_loop …` は、サンクの本体の中の `IO.run (time_samples_state_loop …)` になる。
2. `time_samples_state_loop` は、`IO.thunk (関数値)` を返すだけである。
3. `IO.run` が、記述子を通して関数値を呼ぶ。
4. その本体が、また `IO.run` を呼ぶ。

各段は、自分の関数値を、呼び出しが戻るまで持ち続けます。自己末尾再帰のループ化は、関数自身への直接の呼び出しだけが対象です（`is_self`、`src/llvm/emitter_expr.rs:1469-1475`）。保証された末尾呼び出し（`guaranteed_tail`、`1784-1878`）は、捕捉のない関数どうしの、スカラーの結果の呼び出しだけが対象です。

言語仕様の記述:

- `docs/language/04-computation-and-concurrency.md:187-189` は、明示の `IO { ... }` が単一の遅延サンクに展開されることと、同じ `IO` の値を複数回実行できることを書いています。
- `docs/language/06-numerics-recursion-abi.md:378`・`383` は、関数値を介した呼び出しを末尾呼び出しの保証の対象外としています。

計測（条件は [PX07](../PX07-owned-handoff-and-drop-measurement.md) の「現状と計測」）:

- `regex` の `tsuzuri_fp` を `bench <コーパス> 0 400` で実行したときのプロファイル（`sample`）で、スタックの最大の深さは 406 段でした。
- 1 サンプルあたりの最大 RSS の増分は、`regex` の `tsuzuri_fp` が 1.14 MiB、`deflate` が 0.44 MiB、`dijkstra` が 1.36 MiB です（[PR65](../PR65-consuming-call-at-last-use-of-closure-values.md) の表）。複製による分と、再帰で残る分の内訳は測っていません。
- `tests/computations.mjs:695-753` に、深さ 1e8 の定数スタックのテストがありますが、対象は `Maybe` の CE だけです。

## 変えてはいけない意味

1. 実行の順序。`IO.run (f a1 … an)` は、今と同じく、`a1` から `an` を左から評価し、その後に `f` のサンクの本体を 1 回実行する。
2. `IO` の値の再利用。`let action = f x` の後に `action` を 2 回実行する、`IO` の値を返す、データ構造に入れる、といったコードは、今と同じ関数値の経路を通る。
3. 捕捉の規則（`Capture` の制約、所有権の移動、A31 の借用の寿命）と、その診断（`E1005` など）を変えない。書き換えは、検査が済んだ後の型付き AST に対して行う。
4. 利用者定義のビルダー `IO`（名前空間で標準の `IO` と別のものを指す場合）には、書き換えを適用しない。
5. トラップ、例外、`use`・`use!` の解放の時点を変えない。
6. Native と WebAssembly、`-O0` と `-O3`、fast バックエンドで同じ意味にする。IR は決定的に保つ。

## 仕様

### 直接実行できる関数

関数 `f` が次をすべて満たすとき、`f` を**直接実行できる関数**とします。

- 結果の型が、標準ライブラリの `IO<T>` である。
- 本体が、標準ライブラリの `IO.thunk` の呼び出しそのもので、引数が `Closure(λ, 捕捉…)` である。前後に、ほかの式（束縛、条件分岐）がない。何も束縛しないブロックと、`\() ->` が作る `()` の照合は、取り除いて判定する（D6）。
- 各捕捉の式が、`f` の仮引数の読み出し `Local(p)` で、その並びが仮引数の並びと同じである（D5）。
- `λ` の自分の仮引数が、`unit` の 1 個である。
- どの捕捉の型も、解放の時点や所有の数をプログラムから観測できる値を持たない（D7）。

標準ライブラリの関数かどうかは、`src/llvm_ce_inline.rs:42-73` と同じく、`ModuleOrigin::Std` とモジュール名 `IO` で確かめます。単相化の接尾辞（`.$mono.`）は外して比べます。

### 書き換え

- 対象の式は、標準ライブラリの `IO.run` の呼び出しで、引数が、直接実行できる関数 `f` の、名前による直接の、引数をすべて渡した呼び出しであるものです。
- これを、`λ` を持ち上げた関数の直接呼び出しに置き換えます。引数は、捕捉ごとに `f` の実引数 `ai` をそのまま置いたもの、続いて `()` です（D5）。
- 捕捉しない実引数は、リテラルか、解放の要らないローカルの読み出しのときだけ省きます。それ以外の式を渡す呼び出しは書き換えません。
- 置き換えた呼び出しがサンクの本体の末尾位置にあり、呼び出し先が自分自身のとき、今ある自己末尾再帰のループ化（`emit_self_tail_jump`）の対象になります。共有借用の捕捉 `p` を `ref p` と書いて渡した引数は、`is_self` が認める捕捉の読み出し `p` に戻します。
- 借用を含みうる型の捕捉では、`is_self` は、受け取った値をそのまま渡す呼び出しだけをジャンプにします。部分スライス、新しい関数値、関数値への共有参照（`own` を付けない関数型の仮引数）を渡す呼び出しは、直接の呼び出しのまま残り、深さに比例してスタックを使います。
- 末尾位置の呼び出しは、その関数の仮引数と本体のどの値も D7 の値を含まないときだけ書き換えます。本体の値には、名前を付けずに終わる `let!`・`use!`・`match!` の結果も含みます。ジャンプは、本体がまだ所有する値を、次の反復の前に解放するからです。

### 適用しない場合

- `IO.run` の引数が、変数、フィールド、関数値の呼び出し、部分適用、`dyn` の呼び出しのとき。
- `f` が直接実行できる関数でないとき（本体の前に束縛がある、`if` で 2 つの `IO { }` を選ぶ、ビルダーの操作 `IO.Bind` を使う暗黙の本体など）。
- 捕捉の型、または末尾位置では関数の仮引数と本体の値が、D7 の値を含むとき。
- カバレッジのビルド（D8）。

## 設計

- **本体を複製しない**: 置き換え先は、すでにある持ち上げ済みの関数です。新しい関数は作りません。`f` の関数値を作る経路と、直接の経路が、同じ本体を共有します。
- **書き換えの場所**: `src/llvm_ce_inline.rs` の書き換えの直後に、`src/llvm.rs` の `lower_std_builders` から呼びます。所有権検査と捕捉の検査は済んでいるので、書き換えた式を検査し直しません。引数を捕捉の位置にそのまま置くので、新しいローカルは作りません。
- **`alwaysinline` との両立**: 持ち上げた関数は native で `alwaysinline` です。書き換えで自己再帰になる本体は、末尾の自己呼び出しがループの戻り辺に変わるので、関数としての再帰は残りません。末尾でない位置に自己呼び出しが残る本体は、`limit_worker_inlining` が 2 か所以上の呼び出しで属性を外します。残った属性も、LLVM は自分自身を呼ぶ関数をインライン展開しないので、外すコードは足しません（D9）。
- **[PR65](../PR65-consuming-call-at-last-use-of-closure-values.md) との関係**: `PR65` は、関数値を通る経路の複製をなくします。このチケットは、関数値そのものを作らない経路を足します。どちらか一方だけでも意味は変わりません。

## 実装手順

1. before を取る: `node benchmarks/run-handoff.mjs target/release/tsuzuri --suite algorithm --metrics target/perf/PR66-before`、`node benchmarks/run-computations.mjs target/release/tsuzuri --metrics target/perf/PR66-before`。
2. `src/llvm_io_direct.rs` を作る。直接実行できる関数の判定と、書き換えを実装する。単体テストを書く（判定の各条件、借用の捕捉、単相化した関数、深さの上限）。
3. `src/llvm.rs` の、`ce_inline` を呼ぶ 2 か所の隣で呼ぶ。確認: `cargo nextest run --locked --test suite_frontend --test suite_codegen computations:: tail_recursion:: closure_representation::`。
4. Native の `-O0`・`-O3`、`wasm32`、fast バックエンドで、`node tests/computations.mjs target/debug/tsuzuri` と `node tests/features.mjs` の全 shard、`tsuzuri test --doc std` を通す。
5. after を取る。
6. 文書を更新する。

## テスト計画

- `tests/computations.rs`（IR の検査）:
  - `let! x = g a` で、`g` が直接実行できる関数のとき、呼び出し元の IR に、`g` の関数値の確保（`@tz.alloc`）と `tz.apply.` の呼び出しがなく、持ち上げた関数の直接呼び出しがあること。
  - `let action = g a` の後に `let! x = action` と `let! y = action` があるとき、今と同じ関数値の経路であること。
  - 利用者定義のビルダー `IO` には適用されないこと。
- `tests/tail_recursion.rs`: `def rec loop :: own i64 -> own Vec<i64> -> IO<i64> = \i acc -> IO { if i == 0 then return (Vec.len (ref acc)) else return! loop (i - 1) (Vec.push_owned i acc) }` の形の関数で、サンクの本体に `br label %loop` があり、自分自身への `call` がないこと。
- `tests/computations.mjs`（実行のテスト。`695-753` の `Maybe` のテストの隣に足す）:
  - 上の `loop` を 1,000,000 回の反復で実行し、Native の `-O0`・`-O3` と `wasm32`（既定のスタック 1 MiB）で完走すること。
  - 引数の評価に副作用のある呼び出し（`let! x = g (trace 1) (trace 2)`）で、出力の順序が変更前と同じであること。
  - `IO` の値を 2 回実行する既存のテスト（`474-541`）が変わらず通ること。
- 確保の釣り合い: `--allocator counting` で `live == 0` であること。

## ドキュメント

- [docs/language/04-computation-and-concurrency.md](../../docs/language/04-computation-and-concurrency.md) の「コンピュテーション式の性能」（231 行）に、`IO` を返す関数を `let!`・`do!`・`return!` で直接呼ぶと関数値を作らないことと、その条件を書く。「操作と展開規則」（187〜189 行）の意味の記述は変えない。
- [docs/language/06-numerics-recursion-abi.md](../../docs/language/06-numerics-recursion-abi.md) の「再帰とスタック」（344 行）は、保証の一覧を変えない（D2）。性能の特性として、`IO` の自己末尾再帰がループになる条件を 1 段落で足す。
- [docs/architecture/03-frontend-and-types.md](../../docs/architecture/03-frontend-and-types.md) の「コンピュテーション式」（201 行）と、[docs/architecture/04-ownership-and-lowering.md](../../docs/architecture/04-ownership-and-lowering.md) の「継続の特殊化」（227 行）に、書き換えの条件を書く。
- `Tsuzuri-Reference` の、`IO` とコンピュテーション式の性能を説明しているページを同じ内容にする（`grep -rnE "IO \{|return!" docs/` で探す）。

## 受け入れ条件

- [x] 直接実行できる関数を `let!`・`do!`・`return!`・`match!` で呼ぶ箇所の IR に、関数値の確保と間接呼び出しがない。
- [x] `IO` で書いた自己末尾再帰が、1,000,000 回の反復で、Native と `wasm32` の `-O0`・`-O3` で完走する。
- [x] `regex` `tsuzuri_fp` の 1 サンプルあたりの RSS の増分が 0.05 MiB 未満になる（起票時は 1.14 MiB。[PR65](../PR65-consuming-call-at-last-use-of-closure-values.md) の後の値を before にする）。PR62・PR65 と合わせた値は 0.01 MiB（完了の記録）。
- [x] `IO` の値を再利用するテスト、捕捉の規則のテスト、`live == 0` のスイートが通る。
- [x] `benchmarks/run-computations.mjs` と `benchmarks/run-apps.mjs` が遅くならない。

## 落とし穴

- `f` の仮引数を捕捉が複写で読む場合（`Copy` の値）と、ムーブで読む場合があります。読み替えた先のローカルも、同じ読み方にします。ムーブを複写に変えると、解放が 1 回増えます。
- `f` が総称関数のとき、単相化した版ごとに、持ち上げた関数も別です。呼び出しの型引数に合う版の持ち上げた関数を呼びます。
- 書き換えは `IO.run` がインライン化される前の、型付き AST の上で行います。LLVM の最適化の後では、`IO.run` と `IO.thunk` の形が残っていません。
- `f` の実引数をローカルに束縛すると、引数の中の一時値が、サンクの本体を実行する前に解放されます（束縛の初期化式の一時値は、束縛の直後に解放されます）。借用した一時値を渡す呼び出しでは、参照が解放済みの値を指します。引数は捕捉の位置にそのまま置きます（D5）。
- `match!` と `and!` も `IO.run` を使います（`src/computation.rs:884`）。書き換えの対象は式の形で決まるので、構文ごとの分岐は要りません。
- デバッガのステップ実行で、`IO.run` の段がなくなります。`node tests/debugger.mjs` の `IO` を使うケースの期待値を確かめます。

## 対象外

- `IO` 以外のビルダー（`Task`、`Seq`、利用者定義のビルダー）。
- 相互再帰の `IO` の関数を定数スタックにすること（保証された末尾呼び出しの条件の拡張）。
- `IO` の値を変数に入れてから 1 回だけ実行する形の直接下降（[PR65](../PR65-consuming-call-at-last-use-of-closure-values.md) が複製をなくす）。
- 定数スタックを言語仕様の保証に足すこと（D2）。

## 決定事項

- **D1**（委任で決定）: 書き換えの対象は、標準ライブラリの `IO.run` に、直接実行できる関数の飽和した直接呼び出しを渡す形だけにする。
- **D2**（委任で決定）: `IO` の自己末尾再帰がループになることは、性能の特性として文書に書き、`docs/language/06-numerics-recursion-abi.md` の保証の一覧には足さない。保証にする場合は、PM09 の D1（末尾呼び出しの保証）と同じく、言語仕様の変更として別に承認を得る。
- **D3**（委任で決定）: 本体を複製せず、持ち上げ済みの関数を直接呼ぶ。
- **D4**（委任で決定）: 書き換えは、`src/llvm_ce_inline.rs` と同じ段（コード生成の最初、型付き AST の上）で行う。
- **D5**（委任で決定）: 実引数は、起票時の仕様のように新しいローカルへ束縛せず、捕捉の位置にそのまま置く。束縛の初期化式の中の一時値は、束縛の直後に解放される。束縛すると、引数の一時値の解放が本体の実行より前になり、借用した一時値を渡す呼び出しでは、参照が解放済みの値を指す。評価の順序は、捕捉の並びが仮引数の並びと同じ関数だけを対象にして守る。捕捉しない引数は、評価を省いても何も変わらない式（リテラルと、解放の要らないローカルの読み出し）だけを認める。
- **D6**（委任で決定）: 本体の判定では、何も束縛しないブロックと `()` の照合を取り除く。`fn` の字下げした本体は空のブロックに、`\() -> IO { ... }` は `()` の照合に包まれる。取り除かないと、引数が `()` だけの `IO` の関数が対象にならない。どちらも評価する式を持たないので、意味は変わらない。
- **D7**（委任で決定）: 解放の時点や所有の数をプログラムから観測できる値があるときは書き換えない。`IO.run` は捕捉した値を実行が終わるまで保持し、捕捉を消費する本体には環境の複製を渡す（`docs/language/01-overview-and-declarations.md` の「匿名関数と捕捉」）。直接の呼び出しは捕捉した値を本体へ移し、ループのジャンプは本体のローカルを次の反復の前に解放する。このとき、`Arc` の中の `Drop` の値、`Arc.strong_count`・`Arc.try_unwrap`・弱い参照の昇格の結果、`use` の解放の順が変わるので、「変えてはいけない意味」の 1・5 に反する。観測できる値は、参照カウント（`Shared`）、`Drop` を実装した型、Objective-C・COM のオブジェクトと弱い参照・ブロックである。関数値・`dyn`・`Once` の環境は型から分からないので、プログラムのどこかに観測できる値があるときは、含むものとして扱う。このとき、ブロックの本体が `IO.puts` などの `IO` の値を作る再帰は、ループにならずに今までどおり入れ子になる。FP 版の 3 スイートには観測できる値がないので、対象から外れる箇所はない。
- **D8**（委任で決定）: カバレッジのビルドでは書き換えない。`f` の本体を通らなくなり、`f` の実行回数が 0 と報告されるからである。
- **D9**（委任で決定）: 深さの上限と、`alwaysinline` を外すコードは足さない。書き換えは本体を複製しないので、`src/llvm_ce_inline.rs` のように展開が入れ子になることはない。`alwaysinline` の付いた本体が自分自身を呼んでも、LLVM はその関数をインライン展開しない。末尾でない自己再帰と相互再帰が、`-O0`〜`-O3`・`-Os`・`-Oz` で動くことを確かめた（停止条件 S3 には当たらない）。
- **D10**（委任で決定）: レーンの順序の都合で、[PR65](../PR65-consuming-call-at-last-use-of-closure-values.md) より先に `main` の上で実装した。このチケットだけの before は、`origin/main`（`f74e03dd0`）のコンパイラで取る。RSS の増分の受け入れ条件は、`PR65` と合わせた値で判定する（完了の記録の「PR62・PR65 と合わせた計測」）。
- **D11**（委任で決定）: 関数値を特殊化したワーカー（`@tz.specialized.*`）のループは、呼び出し元から借りた関数値と、それをフィールドに持つレコードを、複製せずに次の反復へ渡す（`emit_self_tail_jump`）。このワーカーの自己末尾呼び出しは、捕捉を値で渡す PR66 の書き換えで初めて起きるようになった。引数として評価すると関数値が複製され、次の反復はその複製を呼び出し元のものとして扱うので、どの反復も解放しない。ジャンプをやめて呼び出しに戻す案は、`-O0` で反復ごとにスタックを使うので採らない。借用ワーカー（GA30）と同じ経路なので、足す条件は `borrows_parameter` の 1 つで済む。

## 完了の記録（2026-12-19）

- **実装内容**:
  - `src/llvm_io_direct.rs` の `run_direct_io` が、型付き AST の上で `IO.run (f a1 … an)` を、`f` のサンクの本体 `$lambda` の直接呼び出しに書き換える。`src/llvm.rs` の `lower_std_builders` が、`ce_inline` の直後に、2 つの出力経路（1 本の IR と、単位ごとの直接の出力）から呼ぶ。新しい関数は作らない。
  - サンクの本体の末尾の自己呼び出しは、既存の `emit_self_tail_jump` がループにする。共有借用の捕捉 `p` を `ref p` と書いた引数は `p` に戻す。判定は `CheckedFunction::forwards_shared_borrow` に切り出し、`allows_self_tail_arguments` と共有する（`src/check.rs`）。
  - 関数値を特殊化したワーカーの自己末尾のジャンプは、呼び出し元から借りた関数値と、それをフィールドに持つレコードを、複製せずに次の反復へ渡す（`src/llvm/emitter_expr.rs` の `borrows_parameter`・`emit_self_tail_jump`、D11）。
  - 解放の時点や所有の数が見える値（`Shared`、`Drop` を実装した型、Objective-C・COM のオブジェクト）がプログラムにあるときは、捕捉の型と、末尾の呼び出しではその関数の値の型を調べ、見える値を含む呼び出しを書き換えない（D7）。
- **テスト**（開発ビルド。特記のないものは Native と wasm32 の `-O0`・`-O3`）:
  - 追加: `computations::io_values_that_are_made_and_run_at_once_call_their_body_directly`（IR。適用する形と、適用しない形）、`computations::io_direct_runs_keep_the_order_of_evaluation_and_drops`（実行。引数の評価順、捕捉しない引数・捕捉した値・`use` の解放の順。D7 の判定を外すと失敗することを確かめた）、`tail_recursion::io_self_tail_recursion_loops_in_the_body_of_its_thunk`（IR。所有値・共有借用・`match!`・関数値・`()` の引数の 6 種でループになり、`Drop`、`IO` の関数が作って名前を使わない `Drop` の値、`Arc` では呼び出しのまま残る）、`tail_recursion::io_loops_pass_function_values_on_without_a_clone`（実行。関数値と、関数値を持つレコードを 200,000 回渡し、確保と解放の回数が一致する）、`tests/computations.mjs` の 1,000,000 回の `return!`（Native と wasm32 で完走し、1 回の反復で確保が 0 回、終了後の `live` が元に戻る）、同じファイルの `IO` の関数が作る `Drop` の値の解放の順（`use!`・`let!`・`match!`）。
  - `suite_codegen`・`suite_ownership`・`suite_frontend` の全体（1,354 件中 1,353 件。`alloc_contracts::std_allocation_contracts_hold_on_native_and_wasm32_at_o0_and_o3` は、ほかのレーンの負荷の中で子プロセスが 30 秒の制限を超え、単独の実行では通った）、`coverage::`（9 件。`coverage_counts_functions_whose_io_values_run_at_once` を追加）、`tests/computations.mjs`、`tests/features.mjs` の全 112 スイート（32,899 件）、`tests/debugger.mjs`（`IO` を使うケースはない）、`io`・`stack`・`stack_overflow`・`user_drop`・`codegen_units`・`control`・`examples`・`allocator`・`small_allocator`・`domain`・`fast_backend`・`tzroutine`・`os`・`e2e`・`repl`・`script`・`trap_return`・`packages` の各 `.mjs`、`tsuzuri test --doc std`（`-O0` と `-O3` で各 1,888 件）を通した。`--backend fast`（`-O0`）では、8 本の小さなプログラムの出力が before と一致し、before がスタックの枯渇で止まる 1,000,000 回の再帰が完走することを確かめた。
- **計測**（Apple M1 Max、macOS、Apple clang 21.0.0、`-O3 --cpu generic --no-kg`、既定の自動 ThinLTO。before は `origin/main` `f74e03dd0` の release ビルド、SHA-256 `4a1b5073…`。after は、独立レビューの指摘を直した後の release ビルド、SHA-256 `b6aa124e…`。負荷平均は before が 100〜140、after が 20〜50 だったので、時間は比べていない）:
  - `regex` の `tsuzuri_fp` を 400 サンプル実行したときの、スタックの最大の深さ: 396 段 → 9 段（`sample` で 1 秒ずつ採った値の最大）。
  - [PX07](../PX07-owned-handoff-and-drop-measurement.md) のランナー（`--suite algorithm --samples 3 --lto default`）の、1 サンプルあたりの値:

    | スイート・実装 | 実行命令数 | 最大 RSS（20 サンプル） | 最大 RSS（40 サンプル） | RSS の増分 |
    | --- | ---: | ---: | ---: | ---: |
    | `regex` `tsuzuri_fp` | 95.80 M → 95.07 M | 25.39 MiB → 5.33 MiB | 46.47 MiB → 5.36 MiB | 1.05 MiB → 0.00 MiB |
    | `deflate` `tsuzuri_fp` | 164.43 M → 164.00 M | 17.89 MiB → 9.38 MiB | 26.27 MiB → 9.55 MiB | 0.42 MiB → 0.01 MiB |
    | `dijkstra` `tsuzuri_fp` | 128.41 M → 127.62 M | 32.88 MiB → 7.61 MiB | 61.39 MiB → 7.81 MiB | 1.43 MiB → 0.01 MiB |
    | 命令型 `tsuzuri` の 3 本 | 差は 0.09 M 以下 | 4.98〜11.89 MiB → 4.95〜9.20 MiB | 4.98〜13.89 MiB → 4.94〜11.64 MiB | 0.00〜0.10 MiB → 0.00〜0.12 MiB |

    RSS の増分は実行ごとに動く。`dijkstra` の `tsuzuri_fp` は、同じ IR の 2 回の計測で 0.20 MiB と 0.01 MiB だった。`free(NULL)` の回数（`regex` の `tsuzuri_fp` で 1 サンプルあたり 1,868,137 回）は変わりません。

  - `benchmarks/run-computations.mjs` と `benchmarks/run-apps.mjs` のプログラムは、before と after の `--emit llvm -O3` の出力が 1 バイトも違わない。命令型の `tsuzuri` の 3 本は、`main` と `IO` の補助関数だけが変わり、計算の関数の IR は変わらない。
- **独立レビューの指摘と修正**:
  - `use! _g = guard n` のように、`IO` の関数が作り、その後に名前を使わない値を、末尾の呼び出しの判定が見落としていた。ループになり、`Drop` の値が次の反復の前に解放された。実行の結果の型も調べるようにした。
  - 関数値を渡し続けるループが、反復ごとに関数値の複製を残していた。原因と直し方は D11 にある。
  - 文書は、借用を含みうる引数をそのまま渡すことを定数スタックの条件に書いていなかった。`docs/language/06-numerics-recursion-abi.md` と `docs/language/04-computation-and-concurrency.md` に条件を書いた。
  - 持ち上げた捕捉は可変にならない（`src/closures.rs`）ので、可変の捕捉を調べる条件を除いた。
  - 確かめたこと: レビューの比較用の生成プログラム（`IO` の再帰、`Drop`、`Arc`、関数値を組み合わせたもの）を before と並べて実行し、有効な 927 本（Native 831 本、wasm32 96 本）のすべてで出力と `live` が一致した。直す前と後で、テストのフィクスチャ・例・ベンチマークの 231 本の出力 IR は、ビルドできる 430 通り（Native と wasm32）で変わらない。解放の誤りは、AddressSanitizer（`-O0`・`-O1`・`-O3`）でも見つからない。
  - 2 回目のレビューは、文書の誤りを 1 つ挙げた。`docs/language/06-numerics-recursion-abi.md` は、内部可変性を含む型への共有参照を渡す `return!` が反復ごとにスタックを使うと書いていた。実際には、`Atomic<i64>` や `Mutex<string>` のように借用を保持しない型への参照はループになる（1,000,000 回の反復を `-O0` と `-O3` で確かめた）。借用を保持しうる型に限る文に直した。
  - 同じレビューは、`IO` のブロックの本体を直接呼ぶようになったことで、`main` にある不具合がブロックの中でも起きることを見つけた。`p (after p 1)` のように、引数が呼び出し先の関数値をムーブすると、呼び出しは解放済みの環境を使う。[PR65](../PR65-consuming-call-at-last-use-of-closure-values.md) が直した。
- **PR62・PR65 と合わせた計測**（2026-12-19。上の表と同じ機種とランナー。1 サンプルあたりの実行命令数と RSS の増分）:

    | スイート・実装 | [PR62](PR62-static-drop-plan-for-moved-values.md) まで | PR62・PR66 | PR62・PR66・PR65 |
    | --- | ---: | ---: | ---: |
    | `regex` `tsuzuri_fp` | 63.95 M、1.04 MiB | 63.32 M、0.00 MiB | 63.30 M、0.01 MiB |
    | `deflate` `tsuzuri_fp` | 152.94 M、0.49 MiB | 152.48 M、-0.05 MiB | 152.55 M、-0.04 MiB |
    | `dijkstra` `tsuzuri_fp` | 128.16 M、1.40 MiB | 127.61 M、0.01 MiB | 127.30 M、0.00 MiB |
