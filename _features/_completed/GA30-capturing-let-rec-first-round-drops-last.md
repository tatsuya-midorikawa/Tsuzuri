# GA30: 捕捉を持つローカルな `let rec` を、定義した本体から呼ぶと、1 反復目のローカルだけが再帰の最後に解放される（`def rec` と、捕捉のない `let rec` は、反復ごとに解放する）

| 項目 | 内容 |
| --- | --- |
| ID | GA30 |
| 分類 | 不具合（解放の順序が、言語仕様の記述と、同じ形のほかの再帰と違う） |
| 優先度 | P2（結果の値は同じ。違うのは `Drop` の副作用の順序と、1 反復目のローカルが再帰の終わりまで生き続けることである。各反復でファイルやロックを持つ値を作るプログラムでは、1 反復目の資源が最後まで解放されない。スタックは 1 段増えるだけで、深さには比例しない） |
| 規模 | S（借用ワーカーの自己末尾呼び出しの判定 1 か所と、テスト） |
| 依存 | [PW04](../../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md) |
| 後続 | [PW08](../../_perfs/_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md) |
| 関連 | [B09](B09-local-let-rec.md)（ローカルな `let rec`）, [PR69](../../_perfs/_completed/PR69-self-tail-loop-normalization-before-analyses.md)（Phase 1 の D2 が、同じ変更を自己末尾呼び出しの計画と一緒に入れる。修正の仕様は PR69 にあり、ここには重ねて書かない）, [PM09](../../_perfs/_completed/PM09-stack-and-tail-calls.md)（自己末尾再帰のループ化） |
| 親 | [PW08](../../_perfs/_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md)（Wave 8。トレイン 1 のレーン C。修正の仕様は PR69 の D2 にある：D1） |
| 状態 | done |
| 起票 | 2026-12-17（性能の Wave 7 の起票の調査で見つけた既存の問題。HEAD `83f62df9`。独立レビューは未実施） |
| 承認 | 不要（言語仕様が「`def rec` と同じくループになる」と書いている形を、そのとおりにする。利用者から見える解放の順序が変わるので、PR の説明に書く） |
| 影響 | 外側のローカルを捕捉する `let rec` を、定義した関数本体から直接呼び、再帰の本体が `Drop` を持つ値や解放の要る値をローカルに作るプログラム。Native と WebAssembly、`-O0` と `-O3` で同じ結果になる |
| 手本にする既存実装 | `is_self`（`src/llvm/emitter_expr.rs:1469-1475`。自己末尾呼び出しをジャンプにする判定）、`tests/local_recursion.rs` の `deep_local_tail_recursion_does_not_grow_the_stack`（`Drop` の出力で解放の順序を確かめる形） |
| 主な影響ファイル | `src/llvm/emitter_expr.rs`, `tests/local_recursion.rs`, `docs/language/06-numerics-recursion-abi.md` |
| 再現 | 「現状」の「再現」を参照 |

## 現状

### 再現

2026-12-17、macOS（Arm64）、`target/release/tsuzuri`（`tsuzuri 2026.12.14+stable.1`、`main` の `83f62df9`）。

```text
record StepLog { id: i64 }
instance Drop<StepLog> {
    fn drop self = do! IO.puts $"drop {self.id}"
}

def rec plain :: own i64 -> own i64 -> i64
fn rec plain n acc =
    let item = StepLog { id: n }
    if n == 0 then acc else plain (n - 1) (acc + item.id)

def local_capture :: own i64 -> own i64 -> i64 = \count bias ->
    let rec go = \n acc ->
        let item = StepLog { id: n }
        if n == 0 then acc + bias else go (n - 1) (acc + item.id)
    go count 0

def local_no_capture :: own i64 -> i64 = \count ->
    let rec go = \n acc ->
        let item = StepLog { id: n }
        if n == 0 then acc else go (n - 1) (acc + item.id)
    go count 0

def main :: unit -> i32 = \() ->
    do! IO.puts (str (plain 3 0))
    do! IO.puts (str (local_capture 3 100))
    do! IO.puts (str (local_no_capture 3))
    0
```

`tsuzuri run <dir> -O0` と `-O3` の出力（解放の順序）:

| 形 | 解放の順序 | 結果 |
| --- | --- | --- |
| `def rec plain` | 3, 2, 1, 0 | 6 |
| 捕捉のない `let rec`（`local_no_capture`） | 3, 2, 1, 0 | 6 |
| 捕捉のある `let rec`（`local_capture`。`bias` を捕捉する） | 2, 1, 0, 3 | 106 |

- 捕捉のある形だけ、1 反復目（`id` が 3）のローカルが、再帰が終わった後に解放されます。
- 言語仕様は、ローカルな `let rec` について「自分自身への直接の末尾呼び出しは、`def rec` と同じくループになります」と書いています（[docs/language/06-numerics-recursion-abi.md](../../docs/language/06-numerics-recursion-abi.md) の「ローカルな `let rec`」の節。439 行から）。同じ文書の 369 行は、ループになる関数について「次回の反復ループへ引き継がれなかった所有値は、ループの先頭へジャンプする直前にデストラクタで安全に解放されます」と書いています。捕捉のある形の 1 反復目は、この記述と合いません。

## 原因

- 捕捉を持つ `let rec` を、定義した本体から呼ぶと、捕捉を借りて呼ぶワーカー（`@tz.specialized.N`。`reserve_borrowed_symbol`、`src/llvm/emitter_expr.rs:6533-6549`）が使われます。ワーカーは、`specialized` で `borrowed_worker` を真にします（`src/llvm/emitter_expr.rs:141-143`）。
- 自己末尾呼び出しをジャンプにする判定 `is_self` は、`borrowed_worker` のときは偽を返します（`src/llvm/emitter_expr.rs:1469-1475`）。
- そのため、ワーカーは 1 反復目を実行した後、ループを持つ側の関数（`@tz.fn.$lambda.N`）を通常の呼び出しで呼びます。再現のプログラムの `-O0` の IR では、`@tz.specialized.0` の中に `call fastcc i64 @tz.fn.$lambda.13(...)` があり、`StepLog` の `drop` の呼び出しは、その呼び出しの後ろにあります。
- 2 反復目からは、`@tz.fn.$lambda.N` の中のループで進むので、反復ごとに解放されます。

## 仕様（直した後の振る舞い）

- 捕捉を持つ `let rec` を、定義した本体から呼ぶ形でも、自己末尾呼び出しは 1 反復目からジャンプになる。ローカルは、次の反復へ進む前に解放される。再現のプログラムの `local_capture` の解放の順序は「3, 2, 1, 0」になる。
- 詳しい規則（借用した仮引数がそのまま転送されているときだけジャンプにする条件、ジャンプの出力の形）は、[PR69](../../_perfs/_completed/PR69-self-tail-loop-normalization-before-analyses.md) の「Phase 1: 自己末尾呼び出しの計画と、借用ワーカーのループ化」と D2 に従う。

## 進め方

1. [PR69](../../_perfs/_completed/PR69-self-tail-loop-normalization-before-analyses.md) の D2（借用ワーカーの自己末尾呼び出しを、借りた仮引数がそのまま転送されるときジャンプにする）を実装する。Wave 8 では、PR69 より先に、D2 の変更だけをこのチケットのコミットとして入れる（D1）。この変更は、ワーカーでない関数の IR を変えない。
2. 「テスト計画」のテストを足す。確認: `cargo nextest run --locked --test suite_frontend local_recursion::` が通る。
3. 「ドキュメント」を更新する。
4. D2 の変更を入れたコミットで、このチケットを `done` にして `_features/_completed/` へ移す。PR69 の Phase 1 に「D2 は GA30 で実装済み」と書く。

## テスト計画

- `tests/local_recursion.rs`（`tests/suite_frontend.rs` が取り込む）に、「再現」の 3 つの形を足す。各形の `Drop` の出力が「3, 2, 1, 0」の順であることを確かめる。期待値は、言語仕様の「次の反復へ進む前に解放する」から決める。
- 同じテストで、ワーカーの本体に `br label %loop` があり、`@tz.fn.$lambda.` への `call` がないことを確かめる（PR69 のテスト計画と同じ検査）。
- 捕捉が `Copy` の数値のとき、借用した配列のとき、2 つ以上あるときの 3 通りで行う。
- Native と `wasm32` の、`-O0` と `-O3` で同じ出力になることを確かめる。

## ドキュメント

- [docs/language/06-numerics-recursion-abi.md](../../docs/language/06-numerics-recursion-abi.md) の「ローカルな `let rec`」の節は、今の記述が直した後の動作と合うので、変更は要らない。捕捉のある形の 1 反復目も同じであることを、1 文で足すかを PR69 の Phase 1 の文書の更新で決める。
- `Tsuzuri-Reference` に、ローカルな `let rec` の解放の順序を書いたページがあれば、同じ内容にする。なければ、PR の説明にそう書く。

## 受け入れ条件

- [x] 「再現」のプログラムの 3 つの形の解放の順序が、どれも「3, 2, 1, 0」になる（Native と `wasm32`、`-O0` と `-O3`）。
- [x] 捕捉を持つ `let rec` を定義した本体から呼ぶ形で、深さ 1,000,000 の再帰が完走する（今も完走する。変更で壊さないことの確認）。
- [x] `cargo nextest run --locked --test suite_frontend local_recursion::` と、`node tests/local_recursion_fuzz.mjs target/debug/tsuzuri` が通る。

## 対象外

- 関数値を仮引数に持つ再帰と、`ref mut T` を仮引数に持つ再帰のループ化。言語仕様が「通常の呼び出しになる」と書いている形で、変えるには承認が要る（PR69 の Phase 4・5）。
- 相互再帰の `let rec` のグループ。

## 落とし穴

- 借用ワーカーは、借りた仮引数を呼び出し元が解放します（`src/llvm/emitter_expr.rs:144-146` の `borrowed_locals`）。ジャンプにするとき、借りた仮引数を解放の対象に入れないでください。
- 解放の順序を確かめるテストは、`Drop` の出力を標準出力の行で比べます。`IO.puts` の順序と、結果の値を出力する行が混ざるので、形ごとに区切りの行を出力してください。

## 決定事項

- **D1**（委任で決定）: 修正の仕様は PR69 の Phase 1 と D2 に置き、ここには重ねて書かない。PR69 は Wave 6 の完了を待って着手する（PR63 の Phase 3 と PR65 が、同じジャンプの出力を変えるため）。Wave 8（[PW08](../../_perfs/_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md)）では、PR69 より先に、D2 の変更だけをこのチケットのコミットとして入れる。Wave 6 のトレインと同じファイル（`src/llvm/emitter_expr.rs`）を変えるので、Wave 6 のトレインと同じトレインには入れない。
- **D2**（委任で決定）: 不具合として扱う。言語仕様の記述と、捕捉のない同じ形の再帰の動作が、直した後の動作と一致するためである。

## 実装と検証（2026-12-18）

- 原因: 「原因」の節のとおりだった。`is_self` が `borrowed_worker` のときに偽を返すので、捕捉を借りるワーカー（`@tz.specialized.N`）の自己末尾呼び出しは、ループを持つ `@tz.fn.$lambda.N` への通常の呼び出しだった。同じ不具合は、`def rec` の部分適用を既知のクロージャとして呼ぶ形（`let step = walk (ref text)` の後の `step 3`）にもあった。部分適用した引数が共有参照なら、自己末尾呼び出しの実引数は型付き IR では再借用 `Borrow(Dereference(Local))`（PR35 の連鎖）になる。`Copy` の数値なら、自己末尾呼び出しが別の値を渡すことがある（`count_change (k + 1) (n - 1)`。独立レビューの指摘）。
- 変更（`src/llvm/emitter_expr.rs`。PR69 の D2 だけを実装し、計画 `src/self_tail.rs` は作っていない）:
  - `borrows_parameter` を足した。借用ワーカーが呼び出し元から借りた仮引数（`specialized` が `borrowed_locals` に入れたもの）かどうかを返す。
  - `passes_on` を足した。自己呼び出しが仮引数をそのまま渡しているかを返す。借用を持つ型の仮引数は、`allows_self_tail_arguments` がそのまま転送（仮引数そのもの、または PR35 の再借用）のときだけ通すので、型だけで決まる。ほかの仮引数には、不変の仮引数そのもの（`Local(parameter.id)`）であることを求める。
  - `is_self`: `!self.borrowed_worker` の除外をやめた。借用ワーカーでは、借りた仮引数のそれぞれが `passes_on` を満たすか、型が解放を要しない（`!needs_drop`）呼び出しだけをジャンプにする。解放の要る型の仮引数に別の値を渡す呼び出しは、1 反復目は借りた値、2 反復目からは所有する値になるので、今までどおり `@tz.fn.<名前>` への通常の呼び出しにする。型は、`allows_self_tail_arguments` と同じ `signature.parameters` から読む。
  - `emit_self_tail_jump`: そのまま渡された借りた仮引数は、実引数を評価せず、`phi` の入力を `%p{index}` 自身にした。借りた仮引数はスコープの解放の一覧に載っていないので、ジャンプの前に解放されない（解放するのは呼び出し元である）。解放の要らない型の借りた仮引数に別の値を渡すときは、ほかの仮引数と同じ経路で評価する（大きい `Copy` のレコードは、ワーカーのフレームの自己末尾スロットに入る）。
  - 借用ワーカーでない関数（コールバックを特殊化したワーカーを含む）では `borrows_parameter` が常に偽なので、IR は変わらない。
- テスト: `tests/local_recursion.rs` に `local_tail_recursion_drops_each_round_before_the_next` と補助関数 `definition` を足した。
  - 「再現」の 3 つの形（`def rec`、捕捉のない `let rec`、数値を捕捉する `let rec`）に、借用した配列を捕捉する形、2 つを捕捉する形と、`def rec` の部分適用の 3 つの形（共有参照をそのまま渡す `partial`、数値を変える `partial_change`、64 バイトの `Copy` のレコードを変える `partial_big`）を加えた。各形の `Drop` の出力が「3, 2, 1, 0」であることと、結果（6、6、106、60、700、5、10、110。手で計算した値）を、Native と `wasm32` の `-O0`・`-O3` で確かめる。
  - ジャンプにしてはいけない形として、2 つの共有参照を入れ替えて渡す `two b a (n - 1)` の部分適用（`swapped "ab" "cde"`）を加えた。結果は手で計算した 32 で、誤ってジャンプにすると 23 になる。
  - 同じプログラムで、捕捉を持つ `let rec` の深さ 1,000,000 の再帰（結果 1000007）が 4 つの構成で完走することを確かめる。
  - IR では、ループになる 6 つの形のワーカーに `br label %loop` と戻り辺の `phi` があり、特殊化した元の関数への `call` がないことと、`swapped` のワーカーにループがなく `@tz.fn.Main.two` を呼ぶことを確かめる。修正前の `emitter_expr.rs` と、独立レビューの前の版（03449882）では、このテストが失敗する（ワーカーに `call fastcc i64 @tz.fn.$lambda.20(...)`、`call fastcc i64 @tz.fn.Main.count_change(...)` が残る）ことを確かめた。
- 実行したコマンドと結果（最終の版）:
  - `cargo fmt --all -- --check`: 差分なし。
  - `cargo clippy --workspace --lib --bins -- -D warnings`、`cargo clippy --locked --test suite_frontend -- -D warnings`: 警告なし。
  - `cargo nextest run --locked --test suite_frontend local_recursion::`: 15 passed（新規 1）。
  - `cargo nextest run --locked --test suite_codegen tail_recursion::`: 16 passed。`call_specialization::`: 19 passed。
  - `cargo nextest run --locked --test suite_ownership user_drop:: last_use:: storage:: param_facts::`: 107 passed。
  - `cargo nextest run --locked --test suite_codegen`（全体）: 262 passed。`--test suite_types polymorphism::`: 44 passed。`--test suite_concurrency preemption::`: 9 passed。
  - `node tests/local_recursion_fuzz.mjs target/debug/tsuzuri`: 40 programs が評価器と一致した。
  - `node tests/features.mjs target/debug/tsuzuri local_recursion`: 130 cases passed（Native と WASM の `-O0`・`-O3`）。
  - 独立レビューの前の版では、ほかに `suite_frontend` 全体（615 passed）、`suite_ownership` 全体（456 passed。`alloc_contracts::std_allocation_contracts_hold_on_native_and_wasm32_at_o0_and_o3` だけが高負荷の下で 1 件 30 秒の上限を超えて失敗し、単独では 7.6 秒で通った）を実行した。
- 利用者から見える変化: 上の形で、1 反復目のローカルの解放が、再帰の最後から次の反復へ進む前へ移る（「再現」の `local_capture` は「2, 1, 0, 3」から「3, 2, 1, 0」になる）。結果の値と、スタックの使い方（深さによらず一定）は変わらない。
- チケットから外れた判断（委任で決定）:
  - 「そのまま転送」に PR35 の再借用を含めた（PR69 の Phase 1 の定義どおり）。含めないと、共有参照の部分適用の 1 反復目が通常の呼び出しのまま残った。
  - 解放が要らず借用も持たない型の借りた仮引数には、ジャンプで別の値を渡すことも許した（独立レビューの指摘）。その仮引数は、どの反復でも解放されないので、解放の責任が反復で変わらない。PR69 の D2 の文言（借りた仮引数がすべてそのまま転送されているとき）より広いので、PR69 の Phase 1 にそう書いた。
  - 部分適用の形とジャンプにしてはいけない形をテストに加えた。D2 の対象（`borrowed` が 1 以上のワーカー）で、同じ不具合が起きていたためである。
  - [docs/language/06-numerics-recursion-abi.md](../../docs/language/06-numerics-recursion-abi.md) の「ローカルな `let rec`」に、定義した本体からクロージャとして呼んだときも最初の反復からループになり、各反復のローカルが次の反復へ進む前に解放されることを 1 文で足した。「ドキュメント」の節は PR69 で決めるとしていたが、D2 を入れるこのチケットで決めた。
  - [docs/architecture/05-llvm-wasm-and-abi.md](../../docs/architecture/05-llvm-wasm-and-abi.md) の、`is_self` がループにする条件を書いた段落に、借用ワーカーの条件とジャンプの出力を 1 文で足した（独立レビューの指摘）。
  - [PR69](../../_perfs/_completed/PR69-self-tail-loop-normalization-before-analyses.md) の Phase 1 に、D2 を GA30 で実装したことと、上の広げた条件を書いた。
- Tsuzuri-Reference: `docs/expressions/functions.md`（ループ化の条件）と `docs/ownership/drop.md`（バックエッジの直前の解放）の記述は、直した後の動作と合う。`functions.md` の「ローカルな再帰関数（let rec）」へ足す 1 文の案は、統合の担当に渡した。
- 確かめていないこと: ワークスペース全体の `cargo nextest run`（T2）、fast バックエンドのスイート、`wasm64`、`tsuzuri test --doc std`、`tests/features.mjs` のほかの shard、Windows。
