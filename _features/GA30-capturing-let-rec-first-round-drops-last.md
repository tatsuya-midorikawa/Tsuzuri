# GA30: 捕捉を持つローカルな `let rec` を、定義した本体から呼ぶと、1 反復目のローカルだけが再帰の最後に解放される（`def rec` と、捕捉のない `let rec` は、反復ごとに解放する）

| 項目 | 内容 |
| --- | --- |
| ID | GA30 |
| 分類 | 不具合（解放の順序が、言語仕様の記述と、同じ形のほかの再帰と違う） |
| 優先度 | P2（結果の値は同じ。違うのは `Drop` の副作用の順序と、1 反復目のローカルが再帰の終わりまで生き続けることである。各反復でファイルやロックを持つ値を作るプログラムでは、1 反復目の資源が最後まで解放されない。スタックは 1 段増えるだけで、深さには比例しない） |
| 規模 | S（借用ワーカーの自己末尾呼び出しの判定 1 か所と、テスト） |
| 依存 | [PW04](../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md) |
| 後続 | [PW08](../_perfs/PW08-wave8-defects-found-by-the-functional-style-audit.md) |
| 関連 | [B09](_completed/B09-local-let-rec.md)（ローカルな `let rec`）, [PR69](../_perfs/PR69-self-tail-loop-normalization-before-analyses.md)（Phase 1 の D2 が、同じ変更を自己末尾呼び出しの計画と一緒に入れる。修正の仕様は PR69 にあり、ここには重ねて書かない）, [PM09](../_perfs/_completed/PM09-stack-and-tail-calls.md)（自己末尾再帰のループ化） |
| 親 | [PW08](../_perfs/PW08-wave8-defects-found-by-the-functional-style-audit.md)（Wave 8。トレイン 1 のレーン C。修正の仕様は PR69 の D2 にある：D1） |
| 状態 | todo |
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
- 言語仕様は、ローカルな `let rec` について「自分自身への直接の末尾呼び出しは、`def rec` と同じくループになります」と書いています（[docs/language/06-numerics-recursion-abi.md](../docs/language/06-numerics-recursion-abi.md) の「ローカルな `let rec`」の節。439 行から）。同じ文書の 369 行は、ループになる関数について「次回の反復ループへ引き継がれなかった所有値は、ループの先頭へジャンプする直前にデストラクタで安全に解放されます」と書いています。捕捉のある形の 1 反復目は、この記述と合いません。

## 原因

- 捕捉を持つ `let rec` を、定義した本体から呼ぶと、捕捉を借りて呼ぶワーカー（`@tz.specialized.N`。`reserve_borrowed_symbol`、`src/llvm/emitter_expr.rs:6533-6549`）が使われます。ワーカーは、`specialized` で `borrowed_worker` を真にします（`src/llvm/emitter_expr.rs:141-143`）。
- 自己末尾呼び出しをジャンプにする判定 `is_self` は、`borrowed_worker` のときは偽を返します（`src/llvm/emitter_expr.rs:1469-1475`）。
- そのため、ワーカーは 1 反復目を実行した後、ループを持つ側の関数（`@tz.fn.$lambda.N`）を通常の呼び出しで呼びます。再現のプログラムの `-O0` の IR では、`@tz.specialized.0` の中に `call fastcc i64 @tz.fn.$lambda.13(...)` があり、`StepLog` の `drop` の呼び出しは、その呼び出しの後ろにあります。
- 2 反復目からは、`@tz.fn.$lambda.N` の中のループで進むので、反復ごとに解放されます。

## 仕様（直した後の振る舞い）

- 捕捉を持つ `let rec` を、定義した本体から呼ぶ形でも、自己末尾呼び出しは 1 反復目からジャンプになる。ローカルは、次の反復へ進む前に解放される。再現のプログラムの `local_capture` の解放の順序は「3, 2, 1, 0」になる。
- 詳しい規則（借用した仮引数がそのまま転送されているときだけジャンプにする条件、ジャンプの出力の形）は、[PR69](../_perfs/PR69-self-tail-loop-normalization-before-analyses.md) の「Phase 1: 自己末尾呼び出しの計画と、借用ワーカーのループ化」と D2 に従う。

## 進め方

1. [PR69](../_perfs/PR69-self-tail-loop-normalization-before-analyses.md) の D2（借用ワーカーの自己末尾呼び出しを、借りた仮引数がそのまま転送されるときジャンプにする）を実装する。Wave 8 では、PR69 より先に、D2 の変更だけをこのチケットのコミットとして入れる（D1）。この変更は、ワーカーでない関数の IR を変えない。
2. 「テスト計画」のテストを足す。確認: `cargo nextest run --locked --test suite_frontend local_recursion::` が通る。
3. 「ドキュメント」を更新する。
4. D2 の変更を入れたコミットで、このチケットを `done` にして `_features/_completed/` へ移す。PR69 の Phase 1 に「D2 は GA30 で実装済み」と書く。

## テスト計画

- `tests/local_recursion.rs`（`tests/suite_frontend.rs` が取り込む）に、「再現」の 3 つの形を足す。各形の `Drop` の出力が「3, 2, 1, 0」の順であることを確かめる。期待値は、言語仕様の「次の反復へ進む前に解放する」から決める。
- 同じテストで、ワーカーの本体に `br label %loop` があり、`@tz.fn.$lambda.` への `call` がないことを確かめる（PR69 のテスト計画と同じ検査）。
- 捕捉が `Copy` の数値のとき、借用した配列のとき、2 つ以上あるときの 3 通りで行う。
- Native と `wasm32` の、`-O0` と `-O3` で同じ出力になることを確かめる。

## ドキュメント

- [docs/language/06-numerics-recursion-abi.md](../docs/language/06-numerics-recursion-abi.md) の「ローカルな `let rec`」の節は、今の記述が直した後の動作と合うので、変更は要らない。捕捉のある形の 1 反復目も同じであることを、1 文で足すかを PR69 の Phase 1 の文書の更新で決める。
- `Tsuzuri-Reference` に、ローカルな `let rec` の解放の順序を書いたページがあれば、同じ内容にする。なければ、PR の説明にそう書く。

## 受け入れ条件

- [ ] 「再現」のプログラムの 3 つの形の解放の順序が、どれも「3, 2, 1, 0」になる（Native と `wasm32`、`-O0` と `-O3`）。
- [ ] 捕捉を持つ `let rec` を定義した本体から呼ぶ形で、深さ 1,000,000 の再帰が完走する（今も完走する。変更で壊さないことの確認）。
- [ ] `cargo nextest run --locked --test suite_frontend local_recursion::` と、`node tests/local_recursion_fuzz.mjs target/debug/tsuzuri` が通る。

## 対象外

- 関数値を仮引数に持つ再帰と、`ref mut T` を仮引数に持つ再帰のループ化。言語仕様が「通常の呼び出しになる」と書いている形で、変えるには承認が要る（PR69 の Phase 4・5）。
- 相互再帰の `let rec` のグループ。

## 落とし穴

- 借用ワーカーは、借りた仮引数を呼び出し元が解放します（`src/llvm/emitter_expr.rs:144-146` の `borrowed_locals`）。ジャンプにするとき、借りた仮引数を解放の対象に入れないでください。
- 解放の順序を確かめるテストは、`Drop` の出力を標準出力の行で比べます。`IO.puts` の順序と、結果の値を出力する行が混ざるので、形ごとに区切りの行を出力してください。

## 決定事項

- **D1**（委任で決定）: 修正の仕様は PR69 の Phase 1 と D2 に置き、ここには重ねて書かない。PR69 は Wave 6 の完了を待って着手する（PR63 の Phase 3 と PR65 が、同じジャンプの出力を変えるため）。Wave 8（[PW08](../_perfs/PW08-wave8-defects-found-by-the-functional-style-audit.md)）では、PR69 より先に、D2 の変更だけをこのチケットのコミットとして入れる。Wave 6 のトレインと同じファイル（`src/llvm/emitter_expr.rs`）を変えるので、Wave 6 のトレインと同じトレインには入れない。
- **D2**（委任で決定）: 不具合として扱う。言語仕様の記述と、捕捉のない同じ形の再帰の動作が、直した後の動作と一致するためである。
