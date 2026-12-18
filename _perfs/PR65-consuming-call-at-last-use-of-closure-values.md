# PR65: 関数値の最後の使用が呼び出しのとき、環境を複製せずに消費して呼ぶ

| 項目 | 内容 |
| --- | --- |
| ID | PR65 |
| 分類 | 実行速度・メモリ（汎用のコード生成の変更。Wave 6 の子チケット） |
| 優先度 | P2（所有値を捕捉した関数値を 1 回だけ呼ぶコードで、捕捉した値の深い複製と、その解放をなくす。`IO` の値の実行がこの形になる） |
| 規模 | M |
| 依存 | [PW04](_completed/PW04-wave4-idiomatic-functional-performance-parity.md), ([PX07](_completed/PX07-owned-handoff-and-drop-measurement.md)), ([PR62](_completed/PR62-static-drop-plan-for-moved-values.md)) |
| 後続 | [PR66](PR66-io-direct-run-workers-and-tail-loops.md), [PW06](PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) |
| 関連 | [PR55](_completed/PR55-generic-pipeline-callback-specialization-and-uncurried-apply.md)（コールバックの特殊化と借用のワーカー）, [PM29](_completed/PM29-non-escaping-ce-thunk-and-small-buffer-stack-promotion.md)（`Maybe`・`Result` の CE の直接下降）, [B12](../_features/_completed/B12-io-builder-mutable-loops.md)（`IO { }` の直接のサンク） |
| 親 | [PW06](PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) |
| 状態 | todo |
| 起票 | 2026-12-17（`benchmarks/algorithm` の `Tsuzuri (FP)` の調査に基づく起票。HEAD `97017e1f`、コンパイラ SHA-256 `abe82e4a…`。行番号は HEAD `97017e1f` で確認した。独立レビューは未実施） |
| 承認 | 不要（言語仕様は、関数値を複製して呼ぶ規則を定めている。最後の使用では複製元が二度と使われないので、複製を省いても観測できる差は確保の回数だけである。判断を D1〜D3 に記録する） |
| 改善する劣位 | 関数値を変数やフィールドから呼ぶと、コード生成は常に「借用の呼び出し」にする。本体が捕捉した所有値を消費する関数値では、ラッパーが呼び出しのたびに環境を深く複製する。その変数が呼び出しの後に使われなくても複製する。`IO` の値の実行（`IO.run`）は `action.work ()` で、この形に当たる。`regex` の `tsuzuri_fp` のハーネスは、反復ごとに状態（約 1 MiB の遷移表を持つ `DfaCache`）を複製し、サンプル数を 20 から 40 にすると最大 RSS が 25.27 MiB から 48.02 MiB に増える（命令型は 5.02 MiB のまま） |
| 手本にする既存実装 | `src/last_use.rs`（最後の使用の解析）、`src/llvm/emitter_expr.rs:2412-2424`（`clones_on_take`。最後の使用の読み出しをムーブにする判定）、`src/llvm_io.rs:16-19`（`IO` の入口が `i1 false` で呼ぶ経路） |
| 主な影響ファイル | `src/llvm/emitter_expr.rs`, `src/last_use.rs`, `src/call_specialization.rs`, `tests/closure_representation.rs`, `tests/call_specialization.rs`, `tests/computations.rs`, `tests/computations.mjs`, `docs/architecture/04-ownership-and-lowering.md`, `docs/language/01-overview-and-declarations.md` |
| 計測対象 | `node benchmarks/run-handoff.mjs --suite algorithm`（1 サンプルあたりの RSS の増分と実行命令数）、`benchmarks/run-computations.mjs`（確保の回数）、`benchmarks/run-apps.mjs` |

## 実装者向け早見

- 呼び出しの「借用か消費か」を決めているのは、`src/llvm/emitter_expr.rs:5797` の 1 行です。`borrowed = self.is_place(callee) && self.closure_unaffected_by(callee, arguments)` で、呼び出し先が場所（ローカル、参照外し、場所のフィールド）なら借用になります。
- 借用の呼び出しでは、ラッパー `tz.apply.*` が `%borrow` を見ます。本体が捕捉を消費するとき（`can_borrow` が偽）、`@tz.env.clone` で環境を複製してから本体を呼びます（`src/llvm.rs:6636-6643`）。
- 変更は、呼び出し先の場所がここで最後に使われるとき、`borrowed` を偽にして、関数値をムーブで読むことです。
- **最初に読む**: `src/llvm/emitter_expr.rs:5160-5177`（`apply_value`）・`5786-5815`・`3174`・`3194`、`src/llvm.rs:6542-6696`、`src/call_specialization.rs:185-201`（`can_borrow`）、`src/last_use.rs:17-93`、`std/IO.tc:32`。

## 目的

1. 関数値を持つローカルが、呼び出しを最後に使われなくなるとき、環境を複製せずに呼ぶ。
2. 所有レコードのフィールドにある関数値（`action.work`）も、レコードがここで最後に使われ、ほかのフィールドに解放が要らないとき、同じく複製せずに呼ぶ。
3. 2 回以上呼ばれる関数値の意味（呼び出しのたびに独立した環境を使う）を変えない。

## 着手条件と停止条件

### 着手条件

- [PX07](_completed/PX07-owned-handoff-and-drop-measurement.md) が `done` であること。
- before を `target/perf/PR65-before` に取ってあること。

### 停止条件

- **S1**: `IO` の値を 2 回以上実行するテスト（`tests/computations.mjs:474-541` の `reusable`・`captured_once`）、または同じ関数値を 2 回呼ぶテスト（`tests/call_specialization.rs:88-135`、フィクスチャ `tests/fixtures/computations/Optimization.tz:34-41`）の結果が変わる場合。
- **S2**: 消費の呼び出しの後に、同じ関数値が読まれる経路がある場合（最後の使用の判定の誤り）。[PR62](_completed/PR62-static-drop-plan-for-moved-values.md) の監査モードと同じ形の検査で検出する。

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

計測（条件は [PX07](_completed/PX07-owned-handoff-and-drop-measurement.md) の「現状と計測」。既定のビルド）:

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

## 仕様

- 呼び出し先がローカルで、次をすべて満たすとき、消費の呼び出しにする。
  - 型が関数で、この読み出しがそのローカルの最後の使用である（`single_use` に入っているか、`LastUses::moves_read` が真）。
  - ローカルが借用されていない（`borrowed_locals` に入っていない）。ループの中の読み出しで、ループの外で束縛されたローカルではない。
  - ローカルが、借用で捕捉された変数や `ref` の仮引数ではない。
- 呼び出し先が `local.field` で、次をすべて満たすとき、消費の呼び出しにする。
  - `local` が所有のレコードで、この式が `local` の最後の使用である。
  - レコードの型に利用者定義の解放がなく、`field` 以外のフィールドに解放が要らない。
- 消費の呼び出しでは、関数値をムーブで読み（`expression_mode(callee, true)` と同じ経路）、`borrowed` を偽にする。ムーブ元は、[PR62](_completed/PR62-static-drop-plan-for-moved-values.md) の解放計画ではムーブ済みとして扱われる。
- パイプの経路（`3174`・`3194`）も同じ判定にする。
- `LastUses` に、フィールドの読み出しがレコードの最後の使用かを答える関数を足す。

## 設計

- 判定は、今ある最後の使用の解析に載せます。新しい解析は足しません。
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

- [docs/architecture/04-ownership-and-lowering.md](../docs/architecture/04-ownership-and-lowering.md) の「捕捉（キャプチャ）」（`i1 borrow` の説明、172〜174 行）に、最後の使用の呼び出しが消費になる条件を書く。
- [docs/language/01-overview-and-declarations.md](../docs/language/01-overview-and-declarations.md) の「匿名関数と捕捉」の費用の注意（1076 行）に、最後の使用の呼び出しでは複製が起きないことを足す。規則（1071〜1072 行）は変えない。
- `Tsuzuri-Reference` の、関数値の複製の費用を説明しているページを同じ内容にする（`grep -rn "ディープコピー" docs/` で探す）。

## 受け入れ条件

- [ ] 所有値を捕捉して消費する関数値を 1 回だけ呼ぶコードの IR に、環境の複製がない。
- [ ] `IO.run` の本体（`action.work ()`）が消費の呼び出しになる。
- [ ] `regex` `tsuzuri_fp` の 1 サンプルあたりの RSS の増分が、before（1.14 MiB）より減る。値を記録する。
- [ ] 関数値と `IO` の値を 2 回以上使うテストの結果が変わらない。
- [ ] 解放の回数のテストと `live == 0` のスイートが通る。

## 落とし穴

- 最後の使用でも、ループの中の読み出しは、次の反復で同じ変数を読みます。`LastUses` がループをどう扱うかを確かめ、ループの外で束縛されたローカルは対象にしません。
- 引数の評価が、呼び出し先のローカルを読むことがあります（`f (g f)`）。関数値をムーブで読むのは、引数の評価の後に呼び出し先が読まれないときだけです。今の順序（呼び出し先を先に評価する）を保ちます。
- フィールドの関数値を消費すると、レコードは部分的にムーブされた状態になります。残りのフィールドに解放が要らないことを条件にしているので、レコードの解放は出力しません。
- 単一のスカラーを捕捉した関数値は、環境のポインタに値を直接持ちます（`src/llvm/emitter_expr.rs:4973-4986`）。この表現でも、消費の呼び出しで解放が起きないことを確かめます。

## 対象外

- 関数値の型に「1 回しか呼べない」という区別を足すこと。
- 2 回以上呼ばれる関数値の複製を、参照カウントなどで安くすること。
- `IO` の再帰でスタックが伸びること（[PR66](PR66-io-direct-run-workers-and-tail-loops.md)）。

## 決定事項

- **D1**（委任で決定）: 言語仕様の規則は変えず、最後の使用の呼び出しだけを消費にする。観測できる差は確保の回数だけである。
- **D2**（委任で決定）: 対象は、ローカルと、所有レコードのフィールド（ほかのフィールドに解放が要らないもの）にする。参照外しと、入れ子のフィールドは対象にしない。
- **D3**（委任で決定）: 判定は `LastUses` と `single_use` に載せ、新しい解析を足さない。
