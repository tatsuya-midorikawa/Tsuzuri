# PR66: 作ってすぐ実行する `IO` の値（`let!`・`do!`・`return!` の `IO.run (f args)`）を、関数値を作らずに本体の直接呼び出しへ下降し、末尾の自己再帰をループにする

| 項目 | 内容 |
| --- | --- |
| ID | PR66 |
| 分類 | 実行速度・メモリ（汎用のコード生成の変更。Wave 6 の子チケット） |
| 優先度 | P2（`IO` の関数を `let!` で呼ぶたびの環境の確保と間接呼び出しをなくす。`IO` で書いた再帰のループが、反復ごとにスタックを使わなくなる） |
| 規模 | M |
| 依存 | [PW04](_completed/PW04-wave4-idiomatic-functional-performance-parity.md), ([PX07](_completed/PX07-owned-handoff-and-drop-measurement.md)), ([PR65](PR65-consuming-call-at-last-use-of-closure-values.md)) |
| 後続 | [PW06](PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) |
| 関連 | [PM29](_completed/PM29-non-escaping-ce-thunk-and-small-buffer-stack-promotion.md)（`Maybe`・`Result` の CE の直接下降。`IO` は対象外だった）, [B12](../_features/_completed/B12-io-builder-mutable-loops.md)（`IO { }` の直接のサンク）, [PM09](_completed/PM09-stack-and-tail-calls.md)（自己末尾再帰のループ化と `musttail`）, [PR55](_completed/PR55-generic-pipeline-callback-specialization-and-uncurried-apply.md) |
| 親 | [PW06](PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) |
| 状態 | todo |
| 起票 | 2026-12-17（`benchmarks/algorithm` の `Tsuzuri (FP)` の調査に基づく起票。HEAD `97017e1f`、コンパイラ SHA-256 `abe82e4a…`。行番号は HEAD `97017e1f` で確認した。独立レビューは未実施） |
| 承認 | 不要（`IO` の値を作ってすぐ 1 回実行する箇所だけを書き換える内部最適化で、実行の順序と結果を変えない。定数スタックを言語仕様の保証にはしない。判断を D1〜D4 に記録する） |
| 改善する劣位 | `IO { ... }` は `IO.thunk (\_ -> 本体)` に、`let!`・`do!`・`return!` は `IO.run e` に展開される。`e` が `IO` を返す関数の呼び出しのとき、関数値（環境）を確保し、`IO.run` が記述子を通して間接に呼ぶ。`def rec f … = \… -> IO { …; return! f … }` の再帰は、反復ごとに「サンクの本体 → `IO.run` → 次のサンクの本体」と入れ子になり、ループにならない。`regex` の `tsuzuri_fp` のハーネスは、400 サンプルでスタックが 406 段になる |
| 手本にする既存実装 | `src/llvm_ce_inline.rs`（コード生成の前に、標準の `Maybe`・`Result` の CE の操作を型付き AST の上で書き換える。標準ライブラリの関数であることを `ModuleOrigin::Std` で確かめる）、`src/llvm/emitter_expr.rs:1918-2070`（`emit_self_tail_jump`） |
| 主な影響ファイル | `src/llvm_io_direct.rs`, `src/llvm.rs`, `src/llvm_ce_inline.rs`, `tests/computations.rs`, `tests/computations.mjs`, `tests/tail_recursion.rs`, `docs/architecture/03-frontend-and-types.md`, `docs/architecture/04-ownership-and-lowering.md`, `docs/language/04-computation-and-concurrency.md` |
| 計測対象 | `node benchmarks/run-handoff.mjs --suite algorithm`（1 サンプルあたりの RSS の増分）、`benchmarks/run-computations.mjs`（`IO` の種目の時間と確保の回数）、`benchmarks/run-apps.mjs` |

## 実装者向け早見

- 書き換えるのは、`IO.run (f a1 … an)` の形だけです。`f` は、本体が `IO.thunk (関数値)` そのものである関数です。この式を、`f` のサンクの本体（持ち上げ済みの関数）の直接呼び出しに置き換えます。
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

- [PX07](_completed/PX07-owned-handoff-and-drop-measurement.md) が `done` であること。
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

計測（条件は [PX07](_completed/PX07-owned-handoff-and-drop-measurement.md) の「現状と計測」）:

- `regex` の `tsuzuri_fp` を `bench <コーパス> 0 400` で実行したときのプロファイル（`sample`）で、スタックの最大の深さは 406 段でした。
- 1 サンプルあたりの最大 RSS の増分は、`regex` の `tsuzuri_fp` が 1.14 MiB、`deflate` が 0.44 MiB、`dijkstra` が 1.36 MiB です（[PR65](PR65-consuming-call-at-last-use-of-closure-values.md) の表）。複製による分と、再帰で残る分の内訳は測っていません。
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
- 本体が、標準ライブラリの `IO.thunk` の呼び出しそのもので、引数が `Closure(λ, 捕捉…)` である。前後に、ほかの式（束縛、条件分岐）がない。
- 各捕捉の式が、`f` の仮引数の読み出し（ムーブ、複写、または借用）である。
- `λ` の自分の仮引数が、`unit` の 1 個である。

標準ライブラリの関数かどうかは、`src/llvm_ce_inline.rs:42-73` と同じく、`ModuleOrigin::Std` とモジュール名 `IO` で確かめます。単相化の接尾辞（`.$mono.`）は外して比べます。

### 書き換え

- 対象の式は、標準ライブラリの `IO.run` の呼び出しで、引数が、直接実行できる関数 `f` の、名前による直接の、引数をすべて渡した呼び出しであるものです。
- これを、次の式に置き換えます。
  1. `f` の実引数 `a1 … an` を、左から順に、新しいローカルに束縛する。
  2. `λ` を持ち上げた関数を直接呼ぶ。引数は、`f` の本体の捕捉の式の中の仮引数を、手順 1 のローカルに読み替えたもの、続いて `()` である。
- 借用の仮引数を借用で捕捉している場合は、同じ借用をそのまま渡します。
- 置き換えた呼び出しがサンクの本体の末尾位置にあり、呼び出し先が自分自身のとき、今ある自己末尾再帰のループ化（`emit_self_tail_jump`）の対象になります。

### 適用しない場合

- `IO.run` の引数が、変数、フィールド、関数値の呼び出し、部分適用、`dyn` の呼び出しのとき。
- `f` が直接実行できる関数でないとき（本体の前に束縛がある、`if` で 2 つの `IO { }` を選ぶ、ビルダーの操作 `IO.Bind` を使う暗黙の本体など）。
- 書き換えの深さが 64 を超えるとき（`src/llvm_ce_inline.rs:507-509` と同じ上限）。

## 設計

- **本体を複製しない**: 置き換え先は、すでにある持ち上げ済みの関数です。新しい関数は作りません。`f` の関数値を作る経路と、直接の経路が、同じ本体を共有します。
- **書き換えの場所**: `src/llvm_ce_inline.rs` の書き換え（`src/llvm.rs:2827`・`5383` で呼ばれる）の隣で行います。所有権検査と捕捉の検査は済んでいるので、書き換えた式を検査し直しません。新しいローカルの ID は、`src/llvm_ce_inline.rs:240-252` と同じ方法で作ります。
- **`alwaysinline` との両立**: 持ち上げた関数は native で `alwaysinline` です。書き換えで自己再帰になる本体は、末尾の自己呼び出しがループの戻り辺に変わるので、関数としての再帰は残りません。末尾でない位置に自己呼び出しが残る本体からは、`alwaysinline` を外します。
- **[PR65](PR65-consuming-call-at-last-use-of-closure-values.md) との関係**: `PR65` は、関数値を通る経路の複製をなくします。このチケットは、関数値そのものを作らない経路を足します。どちらか一方だけでも意味は変わりません。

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

- [docs/language/04-computation-and-concurrency.md](../docs/language/04-computation-and-concurrency.md) の「コンピュテーション式の性能」（231 行）に、`IO` を返す関数を `let!`・`do!`・`return!` で直接呼ぶと関数値を作らないことと、その条件を書く。「操作と展開規則」（187〜189 行）の意味の記述は変えない。
- [docs/language/06-numerics-recursion-abi.md](../docs/language/06-numerics-recursion-abi.md) の「再帰とスタック」（344 行）は、保証の一覧を変えない（D2）。性能の特性として、`IO` の自己末尾再帰がループになる条件を 1 段落で足す。
- [docs/architecture/03-frontend-and-types.md](../docs/architecture/03-frontend-and-types.md) の「コンピュテーション式」（201 行）と、[docs/architecture/04-ownership-and-lowering.md](../docs/architecture/04-ownership-and-lowering.md) の「継続の特殊化」（227 行）に、書き換えの条件を書く。
- `Tsuzuri-Reference` の、`IO` とコンピュテーション式の性能を説明しているページを同じ内容にする（`grep -rnE "IO \{|return!" docs/` で探す）。

## 受け入れ条件

- [ ] 直接実行できる関数を `let!`・`do!`・`return!`・`match!` で呼ぶ箇所の IR に、関数値の確保と間接呼び出しがない。
- [ ] `IO` で書いた自己末尾再帰が、1,000,000 回の反復で、Native と `wasm32` の `-O0`・`-O3` で完走する。
- [ ] `regex` `tsuzuri_fp` の 1 サンプルあたりの RSS の増分が 0.05 MiB 未満になる（起票時は 1.14 MiB。[PR65](PR65-consuming-call-at-last-use-of-closure-values.md) の後の値を before にする）。
- [ ] `IO` の値を再利用するテスト、捕捉の規則のテスト、`live == 0` のスイートが通る。
- [ ] `benchmarks/run-computations.mjs` と `benchmarks/run-apps.mjs` が遅くならない。

## 落とし穴

- `f` の仮引数を捕捉が複写で読む場合（`Copy` の値）と、ムーブで読む場合があります。読み替えた先のローカルも、同じ読み方にします。ムーブを複写に変えると、解放が 1 回増えます。
- `f` が総称関数のとき、単相化した版ごとに、持ち上げた関数も別です。呼び出しの型引数に合う版の持ち上げた関数を呼びます。
- 書き換えは `IO.run` がインライン化される前の、型付き AST の上で行います。LLVM の最適化の後では、`IO.run` と `IO.thunk` の形が残っていません。
- `match!` と `and!` も `IO.run` を使います（`src/computation.rs:884`）。書き換えの対象は式の形で決まるので、構文ごとの分岐は要りません。
- デバッガのステップ実行で、`IO.run` の段がなくなります。`node tests/debugger.mjs` の `IO` を使うケースの期待値を確かめます。

## 対象外

- `IO` 以外のビルダー（`Task`、`Seq`、利用者定義のビルダー）。
- 相互再帰の `IO` の関数を定数スタックにすること（保証された末尾呼び出しの条件の拡張）。
- `IO` の値を変数に入れてから 1 回だけ実行する形の直接下降（[PR65](PR65-consuming-call-at-last-use-of-closure-values.md) が複製をなくす）。
- 定数スタックを言語仕様の保証に足すこと（D2）。

## 決定事項

- **D1**（委任で決定）: 書き換えの対象は、標準ライブラリの `IO.run` に、直接実行できる関数の飽和した直接呼び出しを渡す形だけにする。
- **D2**（委任で決定）: `IO` の自己末尾再帰がループになることは、性能の特性として文書に書き、`docs/language/06-numerics-recursion-abi.md` の保証の一覧には足さない。保証にする場合は、PM09 の D1（末尾呼び出しの保証）と同じく、言語仕様の変更として別に承認を得る。
- **D3**（委任で決定）: 本体を複製せず、持ち上げ済みの関数を直接呼ぶ。
- **D4**（委任で決定）: 書き換えは、`src/llvm_ce_inline.rs` と同じ段（コード生成の最初、型付き AST の上）で行う。
