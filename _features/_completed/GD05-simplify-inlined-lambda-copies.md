# GD05: 配列を受け取るローカルのラムダを簡約がインライン展開すると、`@no_copy` の検査を通った関数が `-O1` 以上で配列全体を複製し、`Arc.strong_count` の値も変わる

| 項目 | 内容 |
| --- | --- |
| ID | GD05 |
| 分類 | 不具合（最適化。インライン展開の後の「1 回だけ使う変数」の判定が、展開の前の判定と違う） |
| 優先度 | P2（計算の結果は正しいが、`@no_copy` と `@no_alloc` が禁じる複製が起きる。所有者を数えるプログラムでは、出力が最適化レベルで変わる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW18](../../_perfs/_completed/PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 関連 | PR70・A17・PM07・PR95・PR77 |
| 親 | [PW18](../../_perfs/_completed/PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 状態 | done |
| 起票 | 2026-12-23（別の不具合を確かめている途中で、実行で見つけた。起票のときに再現プログラムを作り直し、もう一度実行して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。最後の使用と判定する条件を広げ、`-O0` を含むすべての設定で、余分な複製をなくす |
| 影響 | Copy の配列・リスト（要素が関数のものも含む）を値で受け取るローカルのラムダを、`-O1`〜`-O3` でビルドするプログラム。native と wasm32。`-O0` と `--backend fast` では起きない |
| 主な影響ファイル | `src/call_specialization.rs`（`single_use_locals`）, `tests/simplify.rs`, `tests/last_use.rs`, `tests/copy_cost.rs`, `docs/language/01-overview-and-declarations.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
@no_copy
def total :: own ([i64] * i64) -> i64 = \pair ->
    let sum = \(items: [i64]) ->
        let mut out = 0
        for item in items do out = out + item
        out
    let (values, extra) = pair
    sum values + extra

def make :: own Arc<i64> -> [i64 -> i64] = \shared ->
    Array.init 1 (\_i -> { let mine = Arc.share (ref shared); \(x: i64) -> x + Arc.strong_count (ref mine) })

def owners :: Arc<i64> -> i64 = \shared ->
    let run = \(steps: [i64 -> i64]) ->
        let mut out = 0
        for step in steps do out = out + step 0
        out
    let (steps, extra) = (make (Arc.share (ref shared)), 0)
    run steps + extra

def main :: unit -> i32 = \() ->
    let (used, result) = Alloc.measure (\() -> total (Array.init 1000 (\i -> i), 5))
    do! IO.puts $"total {result}: {used.allocs} blocks, {used.bytes} bytes"
    do! IO.puts $"owners {owners (Arc.new 1)}"
    0
```

- 実際の結果: `tsuzuri check Main.tz --warn implicit-copy` は、`@no_copy` の付いた `total` を受理し、複製の警告（`W1006`）も出しません。実行すると、`total` に渡した配列（8,000 バイト）と同じ大きさのブロックがもう 1 つ確保されます。

| `tsuzuri run Main.tz --allocator counting` | `total` の行 | `owners` の行 |
| --- | --- | --- |
| 既定・`-O1`・`-O3` | `total 499505: 2 blocks, 16000 bytes` | `owners 3` |
| `-O0`・`--backend fast` | `total 499505: 1 blocks, 8000 bytes` | `owners 2` |

`owners` を `export def` にした wasm32 でも、`-O0` は 2、`-O3` は 3 です。

- 期待する結果と根拠: どの設定でも `1 blocks, 8000 bytes` と `owners 2` になるはずです。
  - `docs/language/01-overview-and-declarations.md` の「ソースと宣言」（簡約の説明）: 「評価順序、トラップの種類と順序、解放の回数と順序、診断、終了コードは変わりません。」
  - `docs/language/05-control-and-expressions.md` の「効果の表明」: 「`@no_alloc` は `alloc` と `extern` を、`@no_copy` は `copy` を、`@no_trap` は `trap` と `extern` を、`@terminates` は `diverge` と `extern` を禁じ」。同じ節は、`alloc` を「最適化の水準に依らない言語の規則」とし、暗黙の複製を含めています。

- 原因（行番号は HEAD `53d32133` のもの）:
  1. `@no_copy` と `W1006` は、簡約の前の本体で判定します。`sum values` は `values` の唯一の使用なので、`single_use_locals`（`src/call_specialization.rs` 637〜661 行）がムーブと判定します。
  2. 簡約の `inline_call`（`src/llvm_simplify.rs` 3005 行。値で束縛する「Kind 6」は 3225〜3246 行）が、`sum values` を `let items = values` とラムダの本体に置き換えます。
  3. 生成は、展開した後の本体で、もう一度 `single_use_locals` を計算します。この関数は、ループを数え終えると、それまでに数えた**すべて**の変数の回数を 2 以上にします（646〜654 行）。ループの中に出てこない `values` も 2 になり、ムーブになりません。
  4. もう 1 つの判定の `LastUses` は、パターンが束縛した変数を対象から外すので（`src/last_use.rs` 438〜451 行）、`values` を補いません。

- 同じ原因のほかの形: どれも `@no_copy` を付けて受理されます。1,000 要素で、`-O0` と `--backend fast` のブロック数と、`-O1`・`-O3` のブロック数を比べました。

| `sum` に渡す値 | `-O0` | `-O1`・`-O3` |
| --- | --- | --- |
| `let (a, b) = (make n, make n)` の `sum a + sum b` | 2 | 4 |
| 要素が関数の配列、リスト `[\|i64\|]` | 1 | 2 |
| `match given with \| Some values -> sum values \| None -> 0`（`given :: own Maybe<[i64]>`） | 1 | 2 |
| `own` のレコードのフィールド `sum pack.items` | 1 | 2 |

  パターンを使わず `own [i64]` の引数を渡す形と、`sum` の本体が `Array.sum items` のようにループを含まない形は、どの設定でも 1 です。
  要素が関数のリストでは、開発用のビルドのコンパイラが `check_copy_inventory`（`src/llvm.rs` 5547 行）の `implicit clone at … is missing from copies::sites` で停止します。次のプログラムを `tsuzuri build` すると停止します。リリース用のビルドのコンパイラは停止せず、プログラムは `10 11 ` を出力します。

```text
def both :: ref [|i64 -> i64|] -> string = \steps ->
    let shown = \(items: [|i64 -> i64|]) ->
        let mut out = ""
        for step in items do out = out + $"{step 10} "
        out
    let (even, odd) = (List.filter (\f -> f 0 % 2 == 0) steps, List.filter (\f -> f 0 % 2 == 1) steps)
    shown even + shown odd

def main :: unit -> i32 = \() ->
    let steps = [|(\x -> x), (\x -> x + 1)|]
    do! IO.puts (both (ref steps))
    0
```

  簡約がなくても、ソースに同じ形を書くと、同じ 3 の規則で `@no_copy` が拒否されます。次の `after` は `E1031` で、ループを `keep s.a` の前に書くと受理されます。

```text
record S { a: [i64], n: i64 }

def keep :: own [i64] -> [i64] = \a -> a

@no_copy
def after :: own S -> i64 = \s ->
    let t = keep s.a
    let mut c = 0
    for _i in 0 ..< 3 do c = c + 1
    t.length + c
```

- 見つけ方: `Alloc.measure` の数を最適化レベルごとに比べて見つけました。モデルは使っていないので、付録はありません。

## 進め方

1. `single_use_locals` を、ループの式の子を別の表で数え、その表の回数だけを 2 以上にしてから、外側の表に足す形に変えます。ループの外に 1 回だけ書かれた変数は、後ろにループがあっても 1 回のままです。ループの中の使用は、今と同じく 2 回以上と数えます。
   この関数の結果は、生成（`src/llvm/emitter_expr.rs` 217 行）、複製の一覧（`src/copies.rs` 74 行）、解放の計画（`src/llvm_drop_plan.rs` 1923 行）の 3 か所が使うので、`@no_copy`・`W1006` と生成の判定は一緒に変わります。
   インライン展開は、引数の式を束縛の初期化子へ 1 回だけ移し、展開した本体は `values` を読みません。このため、展開の前に 1 回だけ使う変数は、展開の後も 1 回のままになります【推定】。
2. 文書を直します。`docs/language/01-overview-and-declarations.md` の「匿名関数と捕捉」の「変数を 1 か所でだけ使い、その使用がループの中になく、それより下（ソースの後ろ）にもループがないときは、その呼び出しが最後の使用です。」から、後ろのループの条件を消して、`node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs/docs/expressions/lambdas.md` の同じ文も直します。
3. 回帰テストを足します。
   - `tests/simplify.rs`: `emit_simplified` の IR で、`total` と、上の表の 5 つの形に配列の複製がないこと。
   - `tests/last_use.rs`: `after` の確保が 0 であること。`copies_a_loop_invariant_read` は変えずに通ること。
   - `tests/copy_cost.rs`: `after` に `W1006` が出ないこと。

## 決定事項

- **D1**（既定案）: `single_use_locals` を直す。`-O0` を含むすべての設定で、後ろにループがある関数値やフィールドの複製もなくなる。そのため、複製を `Arc.strong_count` で数えるプログラムの値は変わる。`Arc` を捕捉した関数値を `let (f, extra) = …` のようにパターンで束縛し、`run f` で 1 回だけ使い、その後にループを書いた関数は、今はどの設定でも 3、ループがなければ 2 を返す。直した後は、どちらも 2 になる【推定】。A17 の D8 は、複製が増えないようにこの関数を残すと決めたもので、複製を減らすこの案とは矛盾しない。
- 代案: `inline_call` が、Copy で解放の要る値を渡され、ラムダの本体がループを含むときに、展開しない。文書は変わらないが、`after` の `E1031` が残り、そのラムダの呼び出しの後の簡約もなくなる。

## 受け入れ条件

- [x] `Main.tz` が、既定・`-O0`・`-O1`・`-O3`・`--backend fast` のどれでも `total 499505: 1 blocks, 8000 bytes` と `owners 2` を表示する。
- [x] 表の 5 つの形のブロック数が、`-O1` と `-O3` でも `-O0` と同じになる。
- [x] 開発用のビルドの `tsuzuri build` が、上の `both` のプログラムで停止しない。
- [x] `after` を `tsuzuri check` が受理する。`keep s.a` を `for` の中に移した関数は、今と同じく `E1031` になる。
- [x] `cargo nextest run --locked --test suite_ownership --test suite_codegen` と `node tests/last_use_fuzz.mjs target/debug/tsuzuri 300 1000 4` が通る。

## 対象外

- ループの中で、パターンが束縛した変数を渡すときの複製（PR95）。そちらの「進め方」1 で `values` の複製もなくなる見込みだが【推定】、`pack.items` の形と `after` は残るので、この修正も要る。
- `|>` の左辺の複製（PR77）。

## 実装と検証（2026-12-26）

### 変更内容
- `src/call_specialization.rs`: `single_use_locals` がループ式（`While`・`ForRange`・`ForEach`）の子を別の表 `inner` で数え、`inner` 内の回数だけを `n.max(2)` にして外側の `uses` へ加算するように変更（D-75 承認済みの D1）。ループより前に 1 回だけ使われるローカル変数は 1 回のまま残る。
- `tests/simplify.rs`: `gd05_inlined_lambda_with_loop_does_not_copy_single_use_inputs` を追加（`emit_simplified` IR で `total`・`pair_sums`・`fn_array_sum`・`list_sum`・`some_sum`・`pack_sum` に `@tz.alloc(` がないことと決定性を検証）。
- `tests/last_use.rs`: `gd05_single_use_before_loop_moves_field` を追加（`after` が `@no_copy` 受理かつ確保 0、`for` 内に移した `inside` は `E1031`）。
- `tests/copy_cost.rs`: `gd05_single_use_before_loop_has_no_w1006` を追加（`after` に `W1006` がないこと）。
- `docs/language/01-overview-and-declarations.md`: 「匿名関数と捕捉」から「それより下（ソースの後ろ）にもループがない」条件を削除。

### 前後の測定（`--allocator counting`）
- `Main.tz`（PR95 の修正後ですでに `values` が move されるようになっていた）: 修正前後とも既定・`-O0`・`-O1`・`-O3`・`-O0 --backend fast` で `total 499505: 1 blocks, 8000 bytes`、`owners 2`。
- `pack.items`（`sum_pack`）:
  - 修正前: `-O0` `1 blocks, 8000 bytes` / `-O1` `2 blocks, 16000 bytes` / `-O3` `2 blocks, 16000 bytes`
  - 修正後: `-O0` `1 blocks, 8000 bytes` / `-O1` `1 blocks, 8000 bytes` / `-O3` `1 blocks, 8000 bytes`
- `both`: 開発用ビルドの `tsuzuri build` が成功し、`10 11 ` を出力。
- `after`: 修正前は `E1031`、修正後は `tsuzuri check` で受理。

### 検証コマンドと結果
- `cargo fmt --all -- --check`: pass
- `node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: pass
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership --test suite_codegen`: 852/853 passed → 新規テスト `simplify::gd05_inlined_lambda_with_loop_does_not_copy_single_use_inputs` の `fn_array_sum` から `@no_copy`（関数値引数の `effect_unknown_callee`）を外し、再実行 1/1 passed（853/853）
- `node scripts/slot.mjs -- node tests/last_use_fuzz.mjs target/debug/tsuzuri 300 1000 4`: 300 programs, 600 native O0/O3 executions, zero differences (`pipe: 300`)

### チケット外・同期対象
- `scripts/gen-docs.mjs` はバッチ訓練の統合時に実行する（未実行）。
- `tsuzuri-docs`: `docs/expressions/lambdas.md` の「それより下（ソースの後ろ）にもループがない」条件を削除する同期が必要。
