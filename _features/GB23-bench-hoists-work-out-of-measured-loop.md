# GB23: `tsuzuri bench` が、入力の変わらない計算をループの外へ移した後の時間を測り、数百マイクロ秒の処理を 0.3 ns と報告する

| 項目 | 内容 |
| --- | --- |
| ID | GB23 |
| 分類 | 不具合（計測の誤り。最適化バリアの不足） |
| 優先度 | P2（スカラー・タプルの入力や、副作用のない関数の呼び出しという普通のベンチマークで、報告が 5 桁以上小さくなる。プログラムの動作は変わらない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | G18 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（入力の型だけを変えたベンチマークの報告を比べて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。`Bench.of` は、計測する処理がループの外へ移されないように、1 回分を関数呼び出しに分ける。報告値に呼び出し 1 回の時間が加わるが、計測の外のプログラムは変わらない |
| 影響 | `Bench.with_input` と `Bench.of` を使う `tsuzuri bench` の `-O1`〜`-O3`（既定は `-O3`）。`-O0` は正しい |
| 主な影響ファイル | `std/Bench.tz`（`with_input`、`of`）, `tests/bench.rs`, `docs/language/02-io-trap-debug-test.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def mix :: i64 -> i64 -> i64 = \rounds seed ->
    let mut total = 0
    for i in 0 ..< rounds do
        total = total ^^^ (i * i * seed + 7)
    total

def rec fib :: i64 -> i64 = \n ->
    if n < 2 then n else fib (n - 1) + fib (n - 2)

bench "mix, tuple input" = Bench.with_input (\() -> (100000, 3)) (\pair -> match pair with | (rounds, seed) -> mix rounds seed)
bench "mix, array input" = Bench.with_input (\() -> [100000, 3]) (\xs -> mix xs[0] xs[1])
bench "fib, array input" = Bench.with_input (\() -> [25]) (\xs -> fib xs[0])
bench "fib, no input" = Bench.of (\() -> fib 25)
```

- 実際の結果（`tsuzuri bench Main.tz --samples 3` の中央値。ほかの処理が動いているマシンで測ったので、桁だけを比べる。`-O2` の結果も `-O3` と同じ桁だった）:

| ベンチマーク | `-O3`（既定） | `-O1` | `-O0` |
| --- | --- | --- | --- |
| `mix, tuple input` | 0.332 ns | 0.426 ns | 99.301 us |
| `mix, array input` | 28.798 us | 47.757 us | 99.932 us |
| `fib, array input` | 0.339 ns | 0.358 ns | 343.405 us |
| `fib, no input` | 0.342 ns | 0.372 ns | 341.776 us |

- 期待する結果: どのベンチマークも、`mix` か `fib` の 1 回分の時間を報告します。同じ `mix` を呼ぶ 1 行目と 2 行目は、同じ桁になります。
- 根拠: `docs/language/02-io-trap-debug-test.md` の「ベンチマーク」は、`Bench.with_input` を「標本ごとに準備を 1 回呼び、その値を借用で `n` 回 `run` に渡す。準備と値の解放は計測しない」と書き、本体を「反復回数を受け取り、準備を除いたその回数分の経過ナノ秒を返す関数」と書いています。

- 原因（行番号は HEAD `53d32133` のもの）: `with_input`（`std/Bench.tz:12`）と `of`（`std/Bench.tz:25`）のループは、`run` の結果だけを `Bench.consume` に渡します。`Bench.consume` は、結果を置いたスロットのアドレスを `asm sideeffect "", "r,~{memory}"` に渡すバリアです（`src/llvm.rs:10524-10533`）。
  入力の `value` のアドレスはバリアに渡らないので、LLVM は、バリアが入力を書き換えないと判断できます。`run` がメモリに副作用を持たなければ、結果は毎回同じなので、`run` の呼び出しはループの前へ 1 回だけ移されます。
  `fib, no input` のランナーの IR に `opt -O3` をかけると、`tail call fastcc i64 @tz.fn.Main.fib(i64 25)` はループの直前のブロックにあり、計測するループには結果のストアとバリアだけが残ります。
  `mix, array input` が正しいのは、この形で移動が起きなかったためで、配列の入力がいつも正しいわけではありません（`fib, array input` は誤ります）。

- 同じ原因のほかの形: 入力が `i64`・`i8`・`f64`・`bool`・`char`・スカラーのレコードのときも、`mix` の報告が 0.3〜2 ns になります。入力を読まない `run`（`Bench.with_input (\() -> ()) (\(_: ref unit) -> fib 25)`）と、入力を足し算にだけ使う `run`（`\(n: ref i64) -> fib 25 + deref n`）でも、報告は 0.3〜3 ns です。手順 1 の定義に替えると、どれも 29 us 以上になりました。
- 見つけ方: 1 つの計算を、入力の型だけを変えたベンチマークにして報告を比べ、別の担当が `Bench.of` と配列の入力でも起きる形（`fib`）を見つけました。モデルは使っていないので、付録はありません。

## 進め方

1. `with_input` は、毎回の `run` の前に入力の借用もバリアに渡します。`value` のアドレスが asm に渡るので、LLVM は、バリアのたびに入力とその先のメモリが変わりうると見なします。

```text
    while index < iterations do
        Bench.consume (ref value)
        Bench.consume (run (ref value))
        index = index + 1
```

2. `of` には入力がないので、1 回分を、インライン展開しない関数に分けます。この関数はバリアを含むので、呼び出しはループの外へ移されず、中の `run ()` も毎回実行されます。

```text
@inline(never)
private def round :: (unit -> 'b) -> unit = \run ->
    Bench.consume (run ())
```

   `of` のループの本体は `round run` にします。

   手順 1・2 と同じ定義（`private` だけを除いたもの）を利用者の関数として `Main.tz` に書き、`Bench.with_input` と `Bench.of` の代わりに使うと、`-O3` で 4 つのベンチマークは順に 111 us・141 us・235 us・361 us（`-O1` で 86 us・48 us・518 us・411 us）になりました。今の定義をそのまま利用者の関数として書き写すと、`mix, tuple input` と 2 つの `fib` の報告は 0.3〜1.2 ns のままなので、違いは足したバリアと `round` から来ています。標準ライブラリそのものは変えていません。
3. 「決定事項」の D1 の影響（`Bench.of` の値に関数呼び出し 1 回分が加わること）を、`std/Bench.tz` の `of` のドキュメントコメントと `docs/language/02-io-trap-debug-test.md` の「ベンチマーク」に書きます。同じ節の「`run` の結果は毎回 `Bench.consume` に渡されます」には、`with_input` が `run` の前に入力の借用も渡すことを足し、`node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs` の `Bench` のページにも同じ説明を足します。
4. 回帰テストを `tests/bench.rs` に足します。上の 4 つのベンチマークを `-O1` と `-O3` で実行し、中央値が 1 us 以上であることを確かめます。この下限は計算が消えたことを見つけるためのもので、速度の合否の条件ではなく、遅いマシンでも失敗しません。

## 決定事項

- **D1**（既定案）: `Bench.of` の 1 回分に、関数呼び出し 1 回の時間が含まれることを受け入れる。`Bench.of (\() -> 1)` の報告は、今の約 0.3〜0.8 ns から約 1.7 ns になった。代わりの案は、`of` を変えず、入力を `with_input` で渡すように文書へ書くことだが、`Bench.of (\() -> fib 25)` の誤った報告が残るので採らない。

## 受け入れ条件

- [ ] `tsuzuri bench Main.tz --samples 3` の 4 つの中央値が、`-O1` と `-O3` のどちらでも 1 us 以上になる。
- [ ] 上の「同じ原因のほかの形」の型の入力でも、`mix 100000 3` に当たる計算の中央値が 1 us 以上になる。
- [ ] `Bench.with_input (\() -> 5) (\(n: ref i64) -> deref n + 1)` の中央値が、修正の前と同じ桁（1 ns 前後）のままである（手元で実行して確かめ、CI の条件にはしない）。
- [ ] `tsuzuri bench Main.tz --allocs` の割り当ての回数とバイト数が、修正の前後で同じである。
- [ ] `cargo nextest run --locked --test suite_tooling bench::` が通る。

## 対象外

- 定数だけの計算を LLVM がコンパイル時に求めること（`Bench.of (\() -> 2 + 3)` など）。`with_input` で入力を渡せば避けられる。
- `Bench.consume` の意味と型の変更（G18 の D6）。
