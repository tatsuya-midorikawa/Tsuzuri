# PR65: 関数値の最後の使用が呼び出しのとき、環境を複製せずに消費して呼ぶ

| 項目 | 内容 |
| --- | --- |
| ID | PR65 |
| 分類 | 実行速度・メモリ（汎用のコード生成の変更。Wave 6 の子チケット） |
| 優先度 | P2（所有値を捕捉した関数値を 1 回だけ呼ぶコードで、捕捉した値の深い複製と、その解放をなくす。`IO` の値の実行がこの形になる） |
| 規模 | M |
| 依存 | [PW04](PW04-wave4-idiomatic-functional-performance-parity.md), ([PX07](../PX07-owned-handoff-and-drop-measurement.md)), ([PR62](PR62-static-drop-plan-for-moved-values.md)) |
| 後続 | [PR66](PR66-io-direct-run-workers-and-tail-loops.md), [PW06](../PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) |
| 関連 | [PR55](PR55-generic-pipeline-callback-specialization-and-uncurried-apply.md)（コールバックの特殊化と借用のワーカー）, [PM29](PM29-non-escaping-ce-thunk-and-small-buffer-stack-promotion.md)（`Maybe`・`Result` の CE の直接下降）, [B12](../../_features/_completed/B12-io-builder-mutable-loops.md)（`IO { }` の直接のサンク） |
| 親 | [PW06](../PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) |
| 状態 | done |
| 起票 | 2026-12-17（`benchmarks/algorithm` の `Tsuzuri (FP)` の調査に基づく起票。HEAD `97017e1f`、コンパイラ SHA-256 `abe82e4a…`。行番号は HEAD `97017e1f` で確認した。独立レビューは未実施） |
| 承認 | 不要（言語仕様は、関数値を複製して呼ぶ規則を定めている。起票時は、最後の使用で複製を省いても観測できる差は確保の回数だけだとしていた。実際には、`Arc` を捕捉した関数値では、本体から見た所有者の数と、捕捉した値の解放の時点も変わる。そこで、解放の時点や所有者の数を観測できる値を扱うプログラムでは、今までどおりに呼ぶ。それ以外のプログラムでは、差は `Alloc` で数えられる確保と解放の回数と時点だけである。判断を D1〜D7 に記録する） |
| 改善する劣位 | 関数値を変数やフィールドから呼ぶと、コード生成は常に「借用の呼び出し」にする。本体が捕捉した所有値を消費する関数値では、ラッパーが呼び出しのたびに環境を深く複製する。その変数が呼び出しの後に使われなくても複製する。`IO` の値の実行（`IO.run`）は `action.work ()` で、この形に当たる。`regex` の `tsuzuri_fp` のハーネスは、反復ごとに状態（約 1 MiB の遷移表を持つ `DfaCache`）を複製し、サンプル数を 20 から 40 にすると最大 RSS が 25.27 MiB から 48.02 MiB に増える（命令型は 5.02 MiB のまま） |
| 手本にする既存実装 | `src/last_use.rs`（最後の使用の解析）、`src/llvm_drop_plan.rs` の `copies_on_take`（最後の使用の読み出しをムーブにする判定。コード生成と解放計画が共有する）、`src/llvm_io_direct.rs` の `watches`（解放の時点や所有者の数を観測できる値がプログラムにあるかの判定）、`src/llvm_io.rs:16-19`（`IO` の入口が `i1 false` で呼ぶ経路） |
| 主な影響ファイル | `src/llvm/emitter_expr.rs`（`borrows_callee`・`closure_unaffected_by`・`lend_closure`・`chain_closures_unaffected`）, `src/last_use.rs`, `src/llvm_drop_plan.rs`（`Planner::callee`・`frees_lent`）, `src/llvm_bulk.rs`, `src/llvm.rs`（`Globals::consuming_calls`）, `tests/closure_representation.rs`, `tests/arrays.rs`, `tests/effects_alloc.rs`, `tests/effects_attributes.rs`, `tests/drop_plan.rs`, `tests/common/mod.rs`, `tests/fixtures/consuming_calls/Main.tz`, `tests/computations.mjs`, `docs/architecture/01-overview-and-principles.md`, `docs/architecture/04-ownership-and-lowering.md`, `docs/language/01-overview-and-declarations.md` |
| 計測対象 | `node benchmarks/run-handoff.mjs --suite algorithm`（1 サンプルあたりの RSS の増分と実行命令数）、`benchmarks/run-computations.mjs`（確保の回数）、`benchmarks/run-apps.mjs` |

## 実装者向け早見

- 呼び出しの「借用か消費か」を決めているのは、`src/llvm/emitter_expr.rs:5797` の 1 行です。`borrowed = self.is_place(callee) && self.closure_unaffected_by(callee, arguments)` で、呼び出し先が場所（ローカル、参照外し、場所のフィールド）なら借用になります。
- 借用の呼び出しでは、ラッパー `tz.apply.*` が `%borrow` を見ます。本体が捕捉を消費するとき（`can_borrow` が偽）、`@tz.env.clone` で環境を複製してから本体を呼びます（`src/llvm.rs:6636-6643`）。
- 変更は、呼び出し先の場所がここで最後に使われるとき、`borrowed` を偽にして、関数値をムーブで読むことです。ただし、解放の時点や所有者の数を観測できる値を扱うプログラムでは変えません（D4）。
- 借用の呼び出しでは、呼び出し先を先に読み、引数を評価した後で適用します。引数が呼び出し先の持ち主をムーブすると、解放済みの環境を呼びます。この不具合は起票の前からあり、消費の呼び出しで起きる範囲が広がるので、このチケットで直します（D6）。
- **最初に読む**: `src/llvm/emitter_expr.rs:5160-5177`（`apply_value`）・`5786-5815`・`3174`・`3194`、`src/llvm.rs:6542-6696`、`src/call_specialization.rs:185-201`（`can_borrow`）、`src/last_use.rs:17-93`、`std/IO.tc:32`。

## 目的

1. 関数値を持つローカルが、呼び出しを最後に使われなくなるとき、環境を複製せずに呼ぶ。
2. Copy のレコードのフィールドにある関数値（`action.work`）も、レコードがここで最後に使われるとき、同じく複製せずに呼ぶ。
3. 2 回以上呼ばれる関数値の意味（呼び出しのたびに独立した環境を使う）を変えない。

## 着手条件と停止条件

### 着手条件

- [PX07](../PX07-owned-handoff-and-drop-measurement.md) が `done` であること。
- before を `target/perf/PR65-before` に取ってあること。

### 停止条件

- **S1**: `IO` の値を 2 回以上実行するテスト（`tests/computations.mjs:474-541` の `reusable`・`captured_once`）、または同じ関数値を 2 回呼ぶテスト（`tests/call_specialization.rs:88-135`、フィクスチャ `tests/fixtures/computations/Optimization.tz:34-41`）の結果が変わる場合。
- **S2**: 消費の呼び出しの後に、同じ関数値が読まれる経路がある場合（最後の使用の判定の誤り）。[PR62](PR62-static-drop-plan-for-moved-values.md) の監査モードと同じ形の検査で検出する。

## 現状と計測

言語仕様（`docs/language/01-overview-and-declarations.md:1069-1076`）:

- `Copy` でない値を捕捉すると、値は環境へムーブされます（1069 行）。
- 「関数値自体は Copy 特性を持ちますが、環境を保持している場合は、文字列、集約値、および内包する関数値を含めて、完全に独立した環境スナップショットをディープコピーして複製します（関数を呼び出すために値を取り出す際も同一の規則が適用されます）。」（1071 行）
- 「これにより、内部で所有値を消費するような匿名関数であっても安全に繰り返し呼び出すことが可能です」（1072 行）

コード生成の現状（HEAD `97017e1f`）:

- `apply_value` が、呼び出しに `i1 {borrowed}` を渡します（`src/llvm/emitter_expr.rs:5160-5177`）。
- 一般の呼び出しでは `borrowed = self.is_place(callee) && self.closure_unaffected_by(callee, arguments)`（`5797`）で、カリー化の 2 つ目以降の引数では偽に戻します（`5813`）。パイプでは `borrowed = self.is_place(callee)` です（`3174`・`3194`）。`is_place` は、ローカル、参照外し、場所のフィールドで真です（`src/check.rs:4241-4257`）。
- 今、消費の呼び出し（`borrow = false`）になるのは、呼び出し先が場所でないとき（呼び出しの結果、部分適用）、カリー化の 2 つ目以降の引数、`IO` の入口（`src/llvm_io.rs:16-19`）、一時のコールバックを持つ組み込みだけです。
- 最後の使用の解析（`LastUses`、`single_use`）は、`clones_on_take`（`2412-2424`）と `expr_moves_local`（`6396-6424`）だけが使います。呼び出し先の `borrowed` には届いていません。`LastUses::moves_read` はローカルだけを見て、フィールドを見ません（`src/last_use.rs:81-83`）。
- ラッパーは、捕捉を環境から読み（`closure_capture_value`、`4926-4952`）、環境を `@tz.free` で解放してから（`src/llvm.rs:6652-6654`）、本体へ所有引数として渡します（`6655-6671`）。借用の呼び出しでは、複製した環境を解放し、元の環境は呼び出し元が持ち続けます。

`IO` の値の実行:

- `std/IO.tc:1` は `record IO<'a> { work: unit -> 'a }`、`std/IO.tc:32` は `private def run :: own IO<'a> -> 'a = \action -> action.work ()` です。
- `action.work` は場所のフィールドなので、借用の呼び出しになります。サンクの本体が捕捉した所有値を消費するとき、ラッパーが環境を複製し、`action` は呼び出しが戻った後に解放されます。

計測（条件は [PX07](../PX07-owned-handoff-and-drop-measurement.md) の「現状と計測」。既定のビルド）:

| 実装 | `bench … 0 20` の最大 RSS | `bench … 0 40` の最大 RSS | 1 サンプルあたりの増分 |
| --- | ---: | ---: | ---: |
| `regex` `tsuzuri` | 5.02 MiB | 5.02 MiB | 0 |
| `regex` `tsuzuri_fp` | 25.27 MiB | 48.02 MiB | 1.14 MiB |
| `deflate` `tsuzuri_fp` | 17.19 MiB | 26.06 MiB | 0.44 MiB |
| `dijkstra` `tsuzuri_fp` | 34.19 MiB | 61.30 MiB | 1.36 MiB |

- `regex` の `tsuzuri_fp` の出力 IR には `@tz.env.clone.*` の定義が 80 個あります（命令型は 8 個）。プロファイルでは、`tz.env.clone.$lambda…` から `memmove` が呼ばれています。
- 増分のうち、複製による分と、`IO` の再帰でスタックと環境が残る分（[PR66](PR66-io-direct-run-workers-and-tail-loops.md)）の内訳は測っていません。
- 公表している最大 RSS（`benchmarks/results.md` §5）は、1 回だけ実行する `rss` モードの値で、この増分を含みません。時間への影響は、プロファイルの標本数から 1〜3% です。

## 変えてはいけない意味

1. 同じ関数値を 2 回以上呼ぶとき、最後より前の呼び出しは、今と同じく環境を複製して呼ぶ。
2. 捕捉した値の解放の回数を変えない。消費の呼び出しでは、ラッパーが環境を解放し、呼び出し元はその関数値を解放しない。
3. `Owned.function` の関数値、`let rec` の関数、借用で捕捉した変数（`ref mut` の捕捉）の規則を変えない（`E1012` の `move_out_of_owned_function`・`move_out_of_rec_function`）。
4. 引数の評価が呼び出し先の関数値を書き換えうるとき（`closure_unaffected_by` が偽）の順序を変えない。
5. Native と WebAssembly、`-O0` と `-O3`、fast バックエンドで同じ意味にする。IR は決定的に保つ。
6. 捕捉した値を解放する時点と、`Arc` の所有者の数を、プログラムから見て変えない。

## 仕様

- 次をすべて満たすとき、場所にある関数値の呼び出しを、消費の呼び出しにする。
  - プログラムのどの関数も、解放の時点や所有者の数を観測できる値（`Rc`・`Arc` と弱参照、利用者定義の `Drop`、Objective-C・COM のオブジェクト）を扱わない（`io_direct::watches`、D4）。
  - 呼び出し先がローカルで、この読み出しがその最後の使用である（`single_use` に入っているか、`LastUses::moves_read` が真）。または、呼び出し先が `local.field`（入れ子のフィールドを含む）で、`local` の型が Copy であり、この読み出しが `local` の最後の使用である。どちらも `copies_on_take` が偽になることで決める。
  - ローカルが借用されていない（`borrowed_locals` に入っていない）。`ref` の仮引数の先、配列の要素、Copy でないレコードのフィールドは、対象にしない。参照の先や要素からは、値をムーブできないからである。
  - 捕捉をムーブしない既知のクロージャを束縛したローカルではない。また、環境がフレームにあり、候補の本体がどれも捕捉をムーブしない、という関数値ではない（D5）。
- 消費の呼び出しでは、関数値をムーブで読み（`expression_mode(callee, true)` と同じ経路）、`borrowed` を偽にする。[PR62](PR62-static-drop-plan-for-moved-values.md) の解放計画も、同じ判定でムーブとして扱う（`Planner::callee`）。
- レコードのほかのフィールドに解放が要るときは、部分ムーブの後に残りのフィールドだけを解放する。
- パイプの経路（`3174`・`3194`）と、比較の呼び出し（`comparison_call`）も同じ判定にする。
- `LastUses::moves_read` に、呼び出し先のフィールドの読み出しがレコードの最後の使用かを答えさせる。
- 呼び出し `f x y` は、`f` を読み、`x` を評価して `f` を適用してから、`y` を評価する。後の引数が、呼び出しが使い続ける値の持ち主をムーブするときは、貸さずに複製を作る（`frees_lent`、D6）。使い続ける値は、呼び出し先の関数値、特殊化した呼び出しへ貸すコールバックとその捕捉、既知のクロージャの捕捉、融合した `Array.map`・`Array.fold` が読む配列である。
- Copy の持ち主は、最初の引数の中の読み出しを最後の使用としない（`last_use::held`）ので、最初の引数へ複製が渡る。関数は最初の引数へ適用した後に使わないので、2 つ目以降の引数の読み出しは最後の使用にできる（`f x (foldr f z rest)`）。

## 設計

- 判定は、今ある最後の使用の解析に載せます。新しい解析は足しません。足すのは、呼び出し先のフィールドの読み出しの記録と、最初の引数を評価する間は呼び出し先の持ち主を使い続けるという事実の 2 つです。
- コード生成と解放計画は、同じ `LastUses`（`consumes`）と同じ `copies_on_take` で判定します。引数が持ち主をムーブするかは、解放計画の `Planner` に引数だけをたどらせて調べます。ムーブの規則を 2 か所に書かないためです。
- `std/IO.tc:32` の `run` は、`action` が `own` の仮引数で、本体が `action.work ()` だけです。`IO<'a>` はフィールドが 1 つのレコードなので、フィールドの条件を満たします。`run` がインライン化された後も、判定は `run` の本体のコード生成の時点で済んでいます。
- 消費の呼び出しでは、ラッパーの `%borrow` が偽の経路を通るので、`can_borrow` の真偽によらず複製は起きません。

## 実装手順

1. before を取る: `node benchmarks/run-handoff.mjs target/release/tsuzuri --suite algorithm --metrics target/perf/PR65-before`。
2. `LastUses` にフィールドの判定を足し、単体テストを書く。確認: `cargo nextest run --locked --test suite_ownership last_use::`。
3. `src/llvm/emitter_expr.rs:5797` とパイプの経路の判定を変える。確認: `cargo nextest run --locked --test suite_codegen --test suite_frontend --test suite_ownership closure_representation:: call_specialization:: computations:: user_drop::`。
4. Native の `-O0`・`-O3` と `wasm32` で、`node tests/computations.mjs target/debug/tsuzuri` と `node tests/features.mjs` の全 shard を通す。
5. after を取り、RSS の増分を before と比べる。
6. 文書を更新する。

## テスト計画

- `tests/closure_representation.rs`（IR の検査）:
  - 所有の `Vec` を捕捉して消費する関数値を 1 回だけ呼ぶ関数の IR に、`call ptr @tz.env.clone.` がなく、呼び出しが `i1 false` であること。
  - 同じ関数値を 2 回呼ぶ関数では、1 回目が `i1 true`、2 回目が `i1 false` であること。
  - ループの中で、ループの外の関数値を呼ぶとき、`i1 true` のままであること。
- `tests/call_specialization.rs:88-135` の `owned_captures_and_dynamic_effectful_cases_use_their_correct_paths` は、`i1 true)` と `call ptr @tz.env.clone.` を確かめています。フィクスチャは同じ関数値を 2 回呼ぶので、1 回目の検査は残ります。期待値を確かめ直します。
- 実行のテスト（`tests/computations.mjs`）: `IO` の値を変数に入れて 2 回実行するプログラムと、1 回だけ実行するプログラムで、出力が変更前と同じであること。`--allocator counting` で、1 回だけ実行するプログラムの確保の回数が減ること。
- `tests/user_drop.rs:429`・`502`（`Owned.function`）が変わらず通ること。

## ドキュメント

- [docs/architecture/04-ownership-and-lowering.md](../../docs/architecture/04-ownership-and-lowering.md) の「捕捉（キャプチャ）」（`i1 borrow` の説明、172〜174 行）に、最後の使用の呼び出しが消費になる条件を書く。
- [docs/language/01-overview-and-declarations.md](../../docs/language/01-overview-and-declarations.md) の「匿名関数と捕捉」の費用の注意（1076 行）に、最後の使用の呼び出しでは複製が起きないことを足す。規則（1071〜1072 行）は変えない。
- `Tsuzuri-Reference` の、関数値の複製の費用を説明しているページを同じ内容にする（`grep -rn "ディープコピー" docs/` で探す）。

## 受け入れ条件

- [x] 所有値を捕捉して消費する関数値を 1 回だけ呼ぶコードの IR に、環境の複製がない。
- [x] `IO.run` の本体（`action.work ()`）が消費の呼び出しになる。
- [x] `regex` `tsuzuri_fp` の 1 サンプルあたりの RSS の増分が、before（1.14 MiB。PR62 の後は 1.04 MiB）より減る。値を記録する。PR62・PR66 と合わせて 0.01 MiB になる。減少の大部分は PR66 による（完了の記録）。
- [x] 関数値と `IO` の値を 2 回以上使うテストの結果が変わらない。
- [x] 解放の回数のテストと `live == 0` のスイートが通る。

## 落とし穴

- 最後の使用でも、ループの中の読み出しは、次の反復で同じ変数を読みます。`LastUses` がループをどう扱うかを確かめ、ループの外で束縛されたローカルは対象にしません。
- 引数の評価が、呼び出し先のローカルを読むことがあります（`f (g f)`）。関数値をムーブで読むのは、引数の評価の後に呼び出し先が読まれないときだけです。今の順序（呼び出し先を先に評価する）を保ちます。
- フィールドの関数値を消費すると、レコードは部分的にムーブされた状態になります。残りのフィールドの解放は、PR62 の部分ムーブの扱いに任せます。
- 既知のクロージャの呼び出しは、`borrowed_call_ordered` が先に直接呼び出しにします。解放計画がこの呼び出しをムーブと見なすと、ローカルが動的になり、PR62 が省いたゼロ書き込みが戻ります。
- 単一のスカラーを捕捉した関数値は、環境のポインタに値を直接持ちます（`src/llvm/emitter_expr.rs:4973-4986`）。この表現でも、消費の呼び出しで解放が起きないことを確かめます。

## 対象外

- 関数値の型に「1 回しか呼べない」という区別を足すこと。
- 2 回以上呼ばれる関数値の複製を、参照カウントなどで安くすること。
- `IO` の再帰でスタックが伸びること（[PR66](PR66-io-direct-run-workers-and-tail-loops.md)）。

## 決定事項

- **D1**（委任で決定）: 言語仕様の規則は変えず、最後の使用の呼び出しだけを消費にする。値と、解放の時点を観測できる値の解放を変えないため、対象のプログラムを D4 で限る。
- **D2**（委任で決定）: 対象は、ローカルと、Copy のレコードのフィールド（入れ子を含む）にする。参照外し、配列の要素、Copy でないレコードのフィールドは対象にしない。起票時は、ほかのフィールドに解放が要らないレコードに限り、入れ子のフィールドを除いていた。PR62 の解放計画が部分ムーブを扱うので、どちらの制限も要らない。
- **D3**（委任で決定）: 判定は `LastUses` と `single_use` に載せ、新しい解析を足さない。
- **D4**（委任で決定）: 消費の呼び出しは、解放の時点や所有者の数を観測できる値を、どの関数も扱わないプログラムに限る。関数値の型は捕捉した値を表さないので、呼び出しごとには決められない。根拠は、変更前のコンパイラでの計測である。捕捉した `Arc` を消費する `IO` の本体では、`Arc.strong_count` が 2（環境の複製と、呼び出し元が持つ元の値）、`Arc.try_unwrap` は失敗し、中の `Drop` を実装した値は本体の後で解放される。消費の呼び出しにすると、3 つとも変わる。判定は PR66 の `watches` を共有する。
- **D5**（委任で決定）: 捕捉をムーブしない（`can_borrow`）既知のクロージャと、フレームに環境を持ち、捕捉をムーブしない関数値は、消費しない。前者は借用のワーカーを直接呼び、後者は確保なしで呼べるので、消費すると環境をヒープへ写す処理が増える。Copy の配列を捕捉して値として使う本体もここに入る。この本体は、今までどおりワーカーの中で配列を複製する。
- **D6**（委任で決定）: 引数が、呼び出す関数の持ち主をムーブすると、解放済みの環境を呼ぶ不具合を、このコミットで直す。消費の呼び出しは `f (f x)` の内側で関数値を解放するので、直さないと、今まで動いていたプログラムも壊れる。`main` でも、`f (apply f 1)`、`r.run (take r)`（`r` は Copy でないレコード）、`fs[0] (take fs)`、`Arc` と `Rc` の先の関数、`match` で取り出した関数、一時の参照の先の関数、`two f (open (Box { go: f }))` のように貸したコールバックで起きていた。トラップせずに誤った値を返すものもある。
  - 使い続ける範囲は、関数を最初の引数へ適用するまでにする。最初の版は、すべての引数の間を使い続けると見なした。そのため、`f x (foldr f z rest)` のように 2 つ目以降の引数の中で `f` を渡すと、複製が増え、`@no_alloc` の右畳み込みを `E1031` で拒んだ（`main` は受理する）。
  - 貸したままにする経路のうち、融合した `Array.map`・`Array.fold` が読む配列と関数値、恒等関数を通した組み込みのコールバックにも、同じ検査を足す。この 2 つは `main` にもあった不具合で、後の引数が元の配列や関数値を解放した後に、融合したループやコールバックが読んでいた（再現: 配列を `h.data` に持つレコードを後の引数 `count h` が消費する形は誤った値を返し、`Array.update 0 (id_fn f) (mk f)` は内部エラーで止まった）。
  - ローカルのクロージャは、後の引数がムーブするとき、その読み出しを複製にして、貸したままの特殊化を残す（`FunctionEmitter::lent_closures`）。ローカル以外の持ち主は、特殊化と融合をやめる。
- **D7**（委任で決定）: `Alloc` の計数に現れる差は許す。消費の呼び出しでは、環境と捕捉した値の解放が呼び出しの中に入り、複製の確保がなくなる。`Alloc.measure` や `Alloc.snapshot` で関数値の呼び出しだけを挟んで測ると、捕捉した値を消費する本体では、解放の回数が確保の回数を上回る（変更前は、複製の分だけ両方に数えられて一致した）。`Alloc.measure` の説明は、消費する操作をこの関数で測らないよう、前から勧めている。説明の文を、複製と解放のどちらも起こりうると書き直した。

## 完了の記録（2026-12-19）

- **実装内容**:
  - `FunctionEmitter::borrows_callee`（`src/llvm/emitter_expr.rs`）が、場所にある関数値の呼び出しを借用にするか消費にするかを決める。一般の呼び出し、パイプの 2 か所、比較の呼び出しが使う。消費のときは、関数値をムーブで読み、`i1 false` で呼ぶ。
  - プログラム全体の条件は、`src/llvm.rs` が `io_direct::watches` で 1 回だけ調べ、`Globals::consuming_calls` として全関数のコード生成へ渡す。`LastUses` がこの値を持ち、コード生成と解放計画は同じ `LastUses::consumes` と `copies_on_take` に問い合わせる。
  - `LastUses`（`src/last_use.rs`）は、呼び出し先のフィールドの読み出しと、パイプの右辺の読み出しも、ローカルの最後の使用かを記録する。
  - 解放計画の `Planner::callee`（`src/llvm_drop_plan.rs`）が、消費の呼び出しをムーブとして扱う。捕捉をムーブしない既知のクロージャは、コード生成の前に `closures_called_in_place` で集め、どちらからも消費の対象にしない。
- **このチケットで直した既存の不具合**（D6）:
  - 呼び出しは、関数を引数より先に読み、格納場所に置いたまま貸す。引数がその持ち主をムーブすると、呼び出しは解放済みの環境を使っていた。特殊化した呼び出しへ貸すコールバックと、その捕捉も同じだった。
  - 再現: `main`（`f74e03dd0`）の release ビルドで、`f (apply f 1)`、`f ({ let g = f; apply g 2 })`、`r.f (take r)`、`match` で取り出した関数、`n.run (take n)`（`n` は Copy でないレコード）、`fs[0] (take fs)`、`Arc`・`Rc` の先の関数、`(same (ref n)).run (take n)`、`two f (open (Box { go: f }))`、`two (scaled n.data) (take n)` を、解放したメモリを塗りつぶす設定（`MallocScribble=1`）で 1 つずつ実行すると、どれもトラップするか、誤った値を返す。
  - 直し方: 引数が持ち主をムーブするかを `FunctionEmitter::frees_lent` が `Planner` で調べ、ムーブするときは関数値の複製を先に作る。Copy の持ち主は、`LastUses` が最初の引数の中の読み出しを最後の使用としない（`last_use::held`）ので、引数へ複製が渡り、`f (f x)` の呼び出しは今までどおり 2 回とも複製なしの借用になる。
  - 同じ形を調べていた `expr_moves_local` は、Copy の値だけを見ていたので、`frees_lent` に置き換えた。
- **独立レビューの指摘 4 件の修正**（`fixup!` のコミット）:
  - 指摘 1（`Analysis::applied` が広すぎる）: 関数は、最初の引数へ適用した後は使われない。`LastUses` は、最初の引数を評価している間だけ、呼び出す関数の持ち主を使用中として扱う（`last_use::held`）。2 つ目以降の引数の読み出しは最後の使用にできるので、`f x (foldr f z rest)` は `f` を複製せずに渡し、`@no_alloc` の右畳み込みは `main` と同じく通る。引数が書き換えを起こしうる式（`may_mutate`）を含むときは `held` を置かず、呼び出しが関数値の複製を先に作る。先の引数がクロージャの捕捉や組み込み関数のコールバックとして借りている持ち主のフィールドは、後の引数の中で消費しない（`Analysis::lent`）。
  - 指摘 2（Windows）: ネイティブコードの Windows は、ローカルのクロージャの環境をフレームに置かない（`native_windows`）。IR のテスト 3 件（`closure_representation` の 2 件と `arrays` の 1 件）は、Unix の Native、Windows の Native、wasm32 を、どのホストでも `PlatformScope` で読む。`framed` は、Windows では呼び出しが環境を消費し（`i1 false`、`@tz.alloc` があり、`@tz.closure.drop` がない）、ほかではフレームの環境を借りる。フィクスチャの `stays` は、確保の回数を 190・270 とし、Windows では環境のブロックの 1 回を足す（`@cfg(os = "windows")`）。期待値は手で計算した。Windows 向けの IR で、`snapshot` と `since` の間の `@tz.alloc` が、どちらの分岐でもちょうど 1 回であることを確かめた。
  - 指摘 3（貸したままの 2 経路）: 融合した `Array.map`・`Array.filter`・`Array.fold` と、恒等関数を通した組み込みのコールバックに、後の引数が何を解放するかの検査を足した。融合は、ループが読む配列（`chain_closures_unaffected`）と、読んだ後に使う関数値と捕捉を検査する。ローカルのクロージャは、後の引数がムーブするとき、その読み出しを複製にして特殊化と融合を残す（`lend_closure`）。ほかの持ち主は、特殊化と融合をやめる。`main` にもあった 2 件を、このコミットで直した。`c22-holder_single`（融合したループが解放済みの配列を読み、`1107` を返していた。正しい値は `1197`）と、`c5-map_update_id_scalars`（内部エラー `known temporary closures have explicit captures`。正しい値は `16`）である。
  - 指摘 4（文書）: `docs/language/01-*.md` に、最後の呼び出しでも複製が残る場合（パターンで束縛した変数、`ref` で借りた変数、`for` の対象にした配列のフィールド、値をムーブしない式の中の呼び出し、ループの中の呼び出し、捕捉した配列を値として使う既知のクロージャ）と、`E1031` になる条件（関数値の持ち主を最初の引数の中で使う）を書いた。`docs/architecture/04-*.md` には、呼び出しの順序（`f` を読み、`x` を評価して適用し、`y` を評価する）と、3 つの防ぎ方を書いた。条件は、`LastUses` の判定を 1 つずつ IR の呼び出しの向き（`i1 true`・`i1 false`）で確かめて書いた。
  - 検証（修正後のビルド）: 4 つのスイート（`suite_ownership`・`suite_codegen`・`suite_frontend`・`suite_stdlib`）の全 1,729 件（`TSUZURI_DROP_PLAN=audit` の最初の 3 つは、監査が足す IR を数える既知の 2 件を除いて通る。PR62 の完了の記録にある）、`tsuzuri test --doc std` の `-O0`・`-O3` の各 1,888 件、`tests/features.mjs` の全 112 スイート、`computations`・`user_drop`・`control`・`io`・`last_use_fuzz`・`local_recursion_fuzz` の各 `.mjs` が通る。出力の IR は、修正前の release ビルド（`cfa443c9…`）と比べて、テストのフィクスチャ・例・ベンチマークの 292 本（`-O3`、Native）のうち、足した `drop_plan` のフィクスチャだけが変わる（`@tz.closure.clone` を呼ぶ行は 834 から 831 に減る）。独立レビューの再現 16 本のうち、`main` と値が違うのは 5 本（`c5`、`c10` の 2 本、`c14`、`c22`）で、手で計算した値と一致する。レビューの探索の 207 例（`-O0`・`-O3`・AddressSanitizer `-O1`）に、AddressSanitizer の検出と構成による結果の違いはない（`-O0` の `c24` は、`main` と同じくスタックを使い切る）。同じ意味の JavaScript と並べるレビューの生成器は、plain 160 本（`-O0`、`-O3` で監査なし、wasm32 の `-O0`・`-O3`、AddressSanitizer、デバッグ情報つきの 6 通り）と watch 120 本（`-O0`、`-O3`、監査、AddressSanitizer、wasm32 の 5 通り）のすべてで、値と `live` が一致する。変更前のコンパイラと並べる `fuzz2` は、plain 558 本、watch 569 本（`-O0`・`-O3`）、AddressSanitizer の 118 本と 104 本、wasm32 の 81 本で差がない（ほかは変更前からコンパイルできない）。
- **2 回目の独立レビューの指摘 2 件の修正**（`fixup!` のコミット）:
  - 指摘 1（`Analysis::lend` が、生成の解析だけ共有の上限を使い、引数の数の 2 乗かかる）: `LastUses` の解析は、1 つの本体の訪問が 100,000 回を超えると、結果全体を空にする（`BUDGET`）。`copies::sites` は `consuming_calls` なしで、生成は `consuming_calls` つきで解析する。生成の解析にある `lend` は、後ろの引数ごとに前の全引数をたどり、その訪問を同じ上限から引いていた。引数が 120 個の関数を 20 回呼び、関数値を持つ局所を 1 回呼ぶ関数（12 個の引数で 1,200 回、40 個で 150 回でも同じ）では、生成の解析だけが空になり、`copies::sites` が移動と答える読み出しを生成が複製した。開発ビルドは `check_copy_inventory` が `implicit clone ... is missing from copies::sites` で panic し、リリースビルドは `W1006`・`@no_copy`・`@no_alloc` が複製を見落として、最適化も失う。`main` と 1 回目の修正の前は、同じ関数をコンパイルできた。
  - 直し方: `lend` は、呼び出しごとに前の各引数を 1 回だけたどり、引数ごとの `lent` の長さを記録する（引数の数に比例する）。`lend` の訪問は上限から引かない。生成の解析が数える訪問は、`copies::sites` の解析より多くない（呼び出し先が局所やフィールドのときは、数える訪問が少ない）ので、`copies::sites` の解析が終わる本体では、生成の解析も終わる。逆（`copies::sites` の解析だけが空になる）は、`copies::sites` が複製を多く数えるだけで、検査は通る。この条件は `docs/architecture/01-*.md` に書いた。`LastUses::with_budget` は、上限を超えたことを `None` で返す。
  - 指摘 2（文書）: 引数が書き換えを起こしうる式（`may_mutate`）を含むときに、呼び出しが先に作る呼び出し先の複製は、`copies::sites` に入らない。`@no_alloc`・`@no_copy` はこの複製を受理し（`g ({ k = k + 1; use_one g } + k)`。確保 2 回・解放 2 回で、`main` も同じ）、`W1006` も出ない。この複製を `E1031` にする案は採らなかった（`main` で受理するプログラムが変わるため）。`docs/language/01-*.md`・`05-*.md` と `docs/architecture/04-*.md` に、数えない複製として書いた。
  - テスト: `last_use::tests::the_analysis_of_the_emitter_finishes_wherever_that_of_the_inventory_does`（解析が終わるのに要る訪問の数を、`consuming_calls` ありとなしで、6 つの本体について比べる。修正前の最初の本体は、57 回と 30 回）、`last_use::a_function_of_wide_calls_still_gives_its_array_away_at_the_last_read`（`many` を 20 回呼ぶ 120 引数の関数と、40 引数を 150 回呼ぶ関数を生成し、Native と wasm32 の `-O0` で、`t` の値と確保の回数（配列の 1 回）を確かめる。値は手で求めた 120 と 906。修正前は `implicit clone ... is missing from copies::sites` で panic する）。`a_call_does_not_consume_out_of_what_an_earlier_argument_lends` に、3 つの引数を持つ例を 3 つ足した。
  - 検証: 3 つのスイート（`suite_ownership`・`suite_codegen`・`suite_frontend`）の全 1,391 件（`alloc_contracts::std_allocation_contracts_hold_on_native_and_wasm32_at_o0_and_o3` と `mutable_slices::a51_element_exclusive_borrows_allocate_zero_bytes_wasm` は、負荷の中で時間切れになり、単独の実行で通った）、`suite_stdlib` の `arrays` 40 件、lib の単体テスト 948 件、`tsuzuri test --doc std` の `-O0` 1,888 件が通る。`tests/last_use_fuzz.mjs`（100 本、seed 97000〜）に差はない。出力の IR は、修正前のコンパイラと、テストのフィクスチャ・例・ベンチマーク 294 本（`-O3`、Native）のうち、ビルドできる 282 本で 1 バイトも違わない（残りの 12 本は、どちらのコンパイラでもビルドに失敗する）。一時のテストで、これらと、これらが使う std の 29,285 個の関数（重複なし）を調べ、生成の解析が数える訪問が `copies::sites` の解析より多い関数はなかった（同じ 27,763、少ない 1,518。最大は 75,166 回）。レビューの再現 2 本は、`main` と同じ値（120 と 6,003）を出す。引数の数と呼び出しの回数を変えて生成した 7 本（12 引数を 1,200 回・2,400 回・3,600 回・7,200 回、40 引数を 300 回、120 引数を 40 回、128 引数を 13 回）は、手で求めた値を出す。修正前は、5 本が panic する（3,600 回は関数値の呼び出しがなく、7,200 回は `copies::sites` の解析も空になる）。同じ意味の JavaScript と並べるレビューの生成器は、plain 111 本（6 通り）と watch 95 本（3 通り）のすべてで、値と `live` が一致する。変更前のコンパイラと並べる `fuzz2` は、plain 224 本と watch 156 本（`-O0`・`-O3`）で差がない（ほかは変更前からコンパイルできない）。
- **テスト**:
  - 追加した単体テスト: `last_use::` の 6 件（呼び出し先のローカルとフィールドが最後の使用かを、ループ・分岐・パイプ・引数の中の読み出しで確かめる。位置が重なる読み出しは、最後の使用を取り消す。値をムーブしない式の中の呼び出しは、文書に書いた 7 つの位置で、最後の使用にならない）、`drop_plan::a_call_moves_the_function_value_at_its_last_use`（解放計画のムーブと、ほかのフィールドの解放）。
  - 追加した IR のテスト（Unix の Native、Windows の Native、wasm32。どのホストで動かしても、`PlatformScope` で 3 つとも読む）: `closure_representation::a_call_consumes_a_function_value_at_its_last_use`（消費になる 6 つの形と、借用のままの 5 つの形。`Arc` を扱うプログラムでは、どれも借用のまま）、`closure_representation::an_argument_does_not_free_the_function_of_its_call`（複製を作る 6 つの形と、複製しない 10 の形）。`currying::borrows_dynamic_calls_without_changing_owned_capture_fallbacks` の期待値は、捕捉が関数値に収まる 1 例だけを消費に変えた。
  - 追加した実行のテスト（Native と wasm32 の `-O0`・`-O3`、解放計画の 3 つのモード）: `tests/fixtures/consuming_calls/Main.tz` の 13 件を、`drop_plan::every_mode_drops_the_same_values_in_the_same_order` が動かす。確保の回数、ループ、フィールド、部分適用、`try`、早期の脱出、自分自身を呼ぶ関数値、D6 の形を確かめる。最初の 10 件は、変更前のコンパイラでは、どの構成でも、確保の回数の 2 件と D6 の 3 件が失敗する。足した 3 件（最初の引数を適用した後の関数、先の引数が借りた既知のクロージャ、組み込み関数のコールバック）のうち `updated` は、変更前のコンパイラが内部エラーで止まるので、フィクスチャ全体を作れない。`Arc` と `Drop` を扱うプログラムの D6 は、`tests/fixtures/drop_plan/Main.tz` に足した。
  - `tests/computations.mjs`: 変数に入れた `IO` の値の確保の回数は、1 回の実行で 4 回から 2 回に、2 回の実行で 8 回から 4 回に減る。値と `live` は変わらない。
  - `cargo nextest run --locked --workspace` の 4,796 件のうち、4,794 件が 1 回の実行で通った。`anonymous_unions::narrowing_a_generic_union_copies_the_payload_for_every_type_argument` は、呼び出しの前後で確保と解放の回数が等しいことを補助関数 `balanced` で調べていたので、D7 の差で失敗した。測る範囲の後でも関数値を使う形に直すと通る。`alloc_contracts::std_allocation_contracts_hold_on_native_and_wasm32_at_o0_and_o3` は、ほかのレーンの負荷の中で 30 秒の制限を超え、単独の実行で通った。
  - `TSUZURI_DROP_PLAN=audit` で `suite_codegen`・`suite_ownership`・`suite_frontend` を実行すると、失敗するのは、監査が足すトラップとゼロ書き込みを IR の中で数える 2 件（PR62 の完了の記録にあるもの）と、上の 30 秒の制限だけで、実行中のトラップはない。`tsuzuri test --doc std` は、`-O0`・`-O3`・監査で各 1,888 件が通る。
  - `tests/features.mjs` の全 112 スイート（32,899 件）と、`user_drop`・`codegen_units`・`control`・`io`・`stack`・`stack_overflow`・`fast_backend`・`tzroutine`・`domain`・`allocator`・`small_allocator`・`examples`・`e2e`・`os`・`repl`・`script`・`trap_return`・`trap_return_sync`・`trap_boundary`・`packages`・`debugger`・`debug_info`・`objc_blocks`・`objc_weak`・`objc_classes`・`objc_pools`・`com_objects`・`compact_strings`・`json`・`primitives`・`simd`・`wasm_heap`・`wasm_memory`・`wasm_threads`・`host_imports`・`extern_view`・`bindings`・`overflow_report`・`range_flags_audit`・`tzroutine_wasm`・`progfuzz` の各 `.mjs` を通した。
  - ランダムなプログラム: 関数値を変数・レコード・配列・`match`・ループ・`let rec`・部分適用で使うプログラムを、同じ意味の JavaScript と並べて作る生成器を書き、JavaScript の結果を正解にした。1 本に 10 個の関数がある。Native の 539 本（5 通り: `-O0`・`-O3` と、監査・`off`）、wasm32 の 120 本（3 通り）、AddressSanitizer の 78 本（`-O1`・`-O3`）のすべてで、値と `live` が一致した。変更前のコンパイラは、同じ生成器の 8 本すべてで誤った値を返すかトラップする。生成器はリポジトリに入れていない。
  - 独立レビューの道具: `cases.sh` の 56 例はすべて `ok`（変更前は 20 例が heap-use-after-free）。`fuzz2.py` は、`plain` 558 本、`watch` 569 本、AddressSanitizer の 118 本と 86 本で差がない（ほかは変更前からコンパイルできない）。`tests/last_use_fuzz.mjs`（100 本）と `tests/local_recursion_fuzz.mjs`（40 本）も通る。
- **計測**（Apple M1 Max、macOS、Apple clang 21.0.0、既定のビルド。負荷平均は 40〜120 だったので、時間は比べていない）:
  - [PX07](../PX07-owned-handoff-and-drop-measurement.md) のランナー（`--suite algorithm --samples 3 --lto default`）で、3 つの release ビルドを測った。[PR62](PR62-static-drop-plan-for-moved-values.md)（SHA-256 `67ef234f…`）、PR62 と [PR66](PR66-io-direct-run-workers-and-tail-loops.md)（`d4af2a80…`）、それに PR65 を加えたもの（`72d2aa44…`）である:

    | スイート・実装 | ビルド | 1 サンプルあたりの実行命令数 | 最大 RSS（20 サンプル） | 最大 RSS（40 サンプル） | 1 サンプルあたりの RSS の増分 |
    | --- | --- | ---: | ---: | ---: | ---: |
    | `regex` `tsuzuri_fp` | PR62 | 63.95 M | 25.64 MiB | 46.48 MiB | 1.04 MiB |
    | | PR62・PR66 | 63.32 M | 5.13 MiB | 5.22 MiB | 0.00 MiB |
    | | PR62・PR66・PR65 | 63.30 M | 4.89 MiB | 5.08 MiB | 0.01 MiB |
    | `deflate` `tsuzuri_fp` | PR62 | 152.94 M | 18.89 MiB | 28.63 MiB | 0.49 MiB |
    | | PR62・PR66 | 152.48 M | 10.45 MiB | 9.53 MiB | -0.05 MiB |
    | | PR62・PR66・PR65 | 152.55 M | 9.09 MiB | 8.33 MiB | -0.04 MiB |
    | `dijkstra` `tsuzuri_fp` | PR62 | 128.16 M | 33.95 MiB | 62.05 MiB | 1.40 MiB |
    | | PR62・PR66 | 127.61 M | 7.72 MiB | 7.92 MiB | 0.01 MiB |
    | | PR62・PR66・PR65 | 127.30 M | 7.52 MiB | 7.55 MiB | 0.00 MiB |

    この 3 本の RSS の増分は、PR66 だけでなくなる。ハーネスの `IO` の再帰が、関数値を作らずに本体を呼ぶからである。PR65 を加えた差は、計測の揺れの範囲にある。PR65 の効果は、`IO` の値や関数値を変数やフィールドに入れてから呼ぶ箇所に出る（上の確保の回数）。命令型の `tsuzuri` の 3 本の命令数の差は、0.1 M 以下である。
  - 計測したビルドと、このコミットの release ビルド（`cfa443c9…`）の違いは、`frees_lent` の書き方と、コメントとテストである。下の 278 本の IR は 1 バイトも違わない。
  - 出力の IR（テストのフィクスチャ・例・ベンチマークの 313 本、`-O3`、Native）: 278 本をビルドでき、92 本で変わる。合計で、`i1 true)` で呼ぶ行は 6,500 → 5,766、`@tz.closure.drop` を呼ぶ行は 2,368 → 1,645 に減る。関数値の複製が増えるのは、D6 の形を含む 2 つのフィクスチャだけである。`Arc` を扱うプログラムの IR は、D6 の形がなければ 1 バイトも変わらない。
  - `benchmarks/apps`・`benchmarks/computations`・`benchmarks/matrix` は、`-O3` の Native の object と wasm32 のモジュールが、PR65 の前後で 1 バイトも違わない。`run-computations.mjs` の確保の回数とバイト数も同じである。`run-apps.mjs` は Node.js 24 が要るので、object の一致で代えた。
  - コンパイルの実行命令数（`--emit llvm -O3`）は、`regex` の `tsuzuri_fp`・`benchmarks/blas`・`tests/fixtures/cbor`・`examples/hello` で 0.5% 以下の増加である。
