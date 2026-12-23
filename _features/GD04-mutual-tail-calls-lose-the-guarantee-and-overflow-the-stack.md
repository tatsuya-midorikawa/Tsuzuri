# GD04: 相互再帰の末尾呼び出しが、3 つ目の関数・`&&` や `||`・引数の型の違いによって診断なしに通常の呼び出しになり、深い再帰が `stack overflow` で止まる

| 項目 | 内容 |
| --- | --- |
| ID | GD04 |
| 分類 | 不具合（深い再帰の異常終了。保証された末尾呼び出しの条件の実装の誤り） |
| 優先度 | P2（仕様がスタックを一定に保つと約束する相互再帰が、深さ 10 万〜30 万回で `stack overflow` になる。`even`・`odd` を `\|\|` と `&&` で書いただけで `tsuzuri test` が失敗する。浅い再帰の値は正しく、`Drop` の順序だけが仕様と違う） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | GA59・PM09・PR69・PR20・PR57・PR64・PR74 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜4 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 要承認: D1（`&&`・`\|\|` の右辺を保証の位置に加えるか、文書で除くか）・D2（メモリで渡す引数とポインターの値の引数の組を、文書で保証から除く）。A と C の修正は不要（文書どおりにする） |
| 影響 | native のすべての最適化レベルと `--backend fast`（`tsuzuri test` は既定で `-O0`）、`--wasm-feature tail-call` を付けた WASM（wasm32 で確かめた）。既定の WASM には、もともとこの保証がない |
| 主な影響ファイル | `src/llvm_facts.rs`（`tail_reusable_byval_params`、`collect_tail_direct_calls`）, `src/llvm/emitter_expr.rs`（`guaranteed_tail`、`emit_tail`、`emit_saturated_direct_call_with_callbacks_into`）, `src/llvm_inplace.rs`（`emit_fastcc_call`）, `src/llvm.rs`（`Globals`）, `tests/tail_recursion.rs`, `docs/language/06-numerics-recursion-abi.md`, `docs/architecture/05-llvm-wasm-and-abi.md`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

`docs/language/06-numerics-recursion-abi.md` の「再帰とスタック」は、同じ再帰グループのほかの関数への末尾呼び出しが条件をすべて満たせば「ネイティブでは `-O0` を含むどの最適化レベルでも、相互再帰のスタック消費は深さによらず一定です」と書いています。
引数の条件は「2 つの関数の引数の機械表現（LLVM の型）が同じで、どちらの引数にも、呼び出し元のフレームを指し得る借用（`ref T`、`ref mut T`、借用を保持し得る関数値）がなく、呼び出し先の結果にもありません」です。
次の A と C はこの条件を満たし、B は `if` で書けば満たしますが、どれも通常の呼び出しになります。診断は出ません。行番号は HEAD `53d32133` のものです。Linux と Windows では確かめていません。

### A. 3 つ目の関数があると、ほかの 2 つの関数の保証が消える

- 再現プログラム（`Main.tz`）:

```text
record Acc { sum: i64, b: i64, c: i64, d: i64, e: i64 }
record Fault { code: i64, q: i64, r: i64, s: i64, t: i64 }
const ZERO: Acc = Acc { sum: 0, b: 0, c: 0, d: 0, e: 0 }

def rec ping :: i64 -> Acc -> i64 = \n x ->
    if n == 0 then x.sum else pong (n - 1) ({ x with sum = x.sum + 1 })
and pong :: i64 -> Acc -> i64 = \n x ->
    if n == 0 then x.sum
    elif n < 0 then reset n (Fault { code: n, q: 0, r: 0, s: 0, t: 0 })
    else ping (n - 1) ({ x with sum = x.sum + 1 })
and reset :: i64 -> Fault -> i64 = \n e ->
    if e.code == 0 then n else ping 0 ZERO

do! IO.puts $"{ping 1000000 ZERO}"
```

- 実際の結果: 既定、`-O0`、`-O1`、`-O3`、`--backend fast` のどれでも同じです（終了コード 1。後に続く `E2005` の診断は省きました）。

```text
$ tsuzuri run Main.tz
trap: stack overflow
```

8 MB のスタックで、既定では 25 万回、`-O0` では 5 万回まで動き、30 万回と 10 万回で止まりました。`-O0 --emit llvm` の IR では、`ping`→`pong`、`pong`→`ping`、`pong`→`reset` が `call fastcc` で、`reset`→`ping` だけが `musttail` です。

- 期待する結果: `1000000`。`ping` と `pong` は同じ型の引数を取り、`reset` は一度も呼ばれません。`reset` の最後の `ZERO` を `(Acc { sum: 0, b: 0, c: 0, d: 0, e: 0 })` と書き下すだけで、既定でも `-O0` でも `1000000` になります。
  解放の順序も仕様と違います。`ping` に `let _held = Held { id: 100 + n }`、`pong` に `let _held = Held { id: 200 + n }` を足すと（`Held` は `Drop` で `id` を出力するレコード）、`ping 2` は `100`・`201`・`102` の順に解放します。
  仕様は「`Drop` を実装した値のデストラクタは、保証された末尾呼び出しでは呼ばれた関数が動く前に、そうでない呼び出しでは動いた後に実行されます」と書いているので、`102`・`201`・`100` の順になるはずです。

- 原因: 32 バイトを超える `Copy` のレコードの引数は、読み取り専用のポインターで渡されます（PR20）。`musttail` では呼び出し元のフレームが先になくなるので、新しい値は、呼び出し元が自分の引数を受け取った領域 `%arg{index}` に書いて渡します（GA59）。どの引数の領域に書いてよいかは、`src/llvm_facts.rs` の `tail_reusable_byval_params`（164〜411 行）が決めます。
  1. この関数は、同じ位置で同じ**言語の型**を受ける関数を集合にします（213〜227 行）。`ping` と `pong` は `Acc` の集合に入り、`reset` は入りません。
  2. `reset` は `ping` に、定数 `ZERO` のアドレスをそのまま渡します。`ping` の引数を書き込み可能にすると、自分の領域に `Acc` を書けない `reset` は、この `musttail` を失います。`breaks_forwarding`（309〜328 行）は、この 1 つの呼び出しを守るために、集合全体を書き込み不可に戻します（314〜316 行）。
  3. その結果、`src/llvm/emitter_expr.rs` の `guaranteed_tail` の条件 `promoted_safe`（2082〜2118 行）が、新しいレコードを渡す `ping` と `pong` の呼び出しを断ります。

- 同じ原因のほかの形。どれも既定と `-O0` で `trap: stack overflow` になります。
  - 関数が 2 つだけの組。次のプログラムは `500009` を出力するはずです。`outside` が `c` を `inside` の `start` にも渡します。`start` の位置は型が違うので書き込み可能にできず、320〜326 行の条件が `c` の位置の集合も消します。

```text
record Limits { max: i64, tab: i64, wrap: i64, warn: i64, stop: i64 }
record Cursor { words: i64, line: i64, column: i64, offset: i64, errors: i64 }
const LIMITS: Limits = Limits { max: 9, tab: 4, wrap: 80, warn: 1, stop: 5 }

def rec outside :: i64 -> Limits -> Cursor -> i64 = \n limits c ->
    if n == 0 then c.words + limits.max else inside (n - 1) c c
and inside :: i64 -> Cursor -> Cursor -> i64 = \n start c ->
    if n == 0 then start.words + c.words else outside (n - 1) LIMITS ({ c with words = start.words + 1 })

do! IO.puts $"{outside 1000000 LIMITS (Cursor { words: 0, line: 1, column: 1, offset: 0, errors: 0 })}"
```

  - 定数を渡さない組。次のプログラムは `1000000` を出力するはずです。`other` は 2 つのレコードを逆の順で受け、一度も呼ばれません。`elif` の行を消すと、既定でも `-O0` でも `1000000` になります。

```text
record Limits { max: i64, tab: i64, wrap: i64, warn: i64, stop: i64 }
record Cursor { words: i64, line: i64, column: i64, offset: i64, errors: i64 }

def rec step :: i64 -> Cursor -> Limits -> i64 = \n c k ->
    if n == 0 then c.words
    elif n < 0 then other n k c
    else next (n - 1) ({ c with words = c.words + 1 }) k
and next :: i64 -> Cursor -> Limits -> i64 = \n c k ->
    if n == 0 then c.words else step (n - 1) ({ c with words = c.words + 1 }) k
and other :: i64 -> Limits -> Cursor -> i64 = \n k c ->
    if n == 0 then c.words else step 0 c k

export def go :: i64 -> i64 = \n -> step n (Cursor { words: 0, line: 1, column: 1, offset: 0, errors: 0 }) (Limits { max: 9, tab: 4, wrap: 80, warn: 1, stop: 5 })
do! IO.puts $"{go 1000000}"
```

  - 捕捉のないローカルな `let rec ping = … and pong = … and reset = …`。既定の設定では、GB34 の別の原因でも保証が消えるので、この修正の後も `stack overflow` が残ります。

### B. `&&` と `||` の右辺にある、ほかの関数の呼び出しが保証されない

- 再現プログラム（`Main.tz`）:

```text
def rec even :: i64 -> bool = \n -> n == 0 || odd (n - 1)
and odd :: i64 -> bool = \n -> n != 0 && even (n - 1)

// 1 回ごとに、解放する文字列を持つ形
def rec all_even :: i64 -> bool = \n ->
    let text = $"{n}"
    text == "0" || all_odd (n - 1)
and all_odd :: i64 -> bool = \n ->
    let text = $"{n}"
    text != "0" && all_even (n - 1)

test "even" = Test.is_true (even 1000000)
test "all_even" = Test.is_true (all_even 1000000)

do! IO.puts $"{even 1000000}"
do! IO.puts $"{all_even 1000000}"
```

- 実際の結果: 4 つの呼び出しは、`-O0` の IR ですべて `call fastcc` です。`even` は、LLVM の最適化が呼び出しを消したときだけ動きます。

| コマンド | `even 1000000` | `all_even 1000000` |
| --- | --- | --- |
| `tsuzuri test Main.tz`（既定の `-O0`） | `terminated by signal 11` | `terminated by signal 11` |
| `tsuzuri run Main.tz`（既定）、`-O3` | `true` | `trap: stack overflow` |
| `tsuzuri run Main.tz -O0`、`--backend fast` | `trap: stack overflow` | `trap: stack overflow` |

- 期待する結果: どれも `true`。`all_even` と `all_odd` を `if text == "0" then true else all_odd (n - 1)` の形で書くと、既定でも `-O0` でも `true` になります。ただし、文書の 2 か所が食い違っているので、どちらに合わせるかを D1 で決めます。
  - 「また、`a || b` および `a && b` の右辺 `b` も末尾位置として扱い、`b` の内部の自己末尾呼び出しをループへ変換します（PR69 D8）。左辺 `a` の評価と一時値の解放順序は `if a then true else b`・`if a then b else false` と同一です。」
  - 保証された末尾呼び出しの条件: 「呼び出しが末尾位置にあります。自己呼び出しと同じ位置（末尾の式ブロック、`if` 分岐、`match` 節、関数ガード、1 引数の `value |> f`）です。」（一覧に `&&` と `||` がない）

- 原因: `src/llvm/emitter_expr.rs` の `emit_tail` は、右辺に自己末尾呼び出しがあるとき（2521 行の `has_self_tail_in`）だけ、`&&`・`||` を分岐として出力し、右辺を末尾位置にします。それ以外は最後の `_ =>`（2599〜2604 行）で式の値を求め、所有値を解放してから `ret` します。`collect_tail_direct_calls`（`src/llvm_facts.rs` 436〜440 行）も同じ条件です。
  右辺に自己呼び出しが 1 つでもあれば、右辺の全体が末尾位置になり、ほかの関数の呼び出しも `musttail` になります。`a` が `Held { id: 100 + n }`、`b` が `Held { id: 200 + n }` を持つとき、`a 2` の解放の順序は、`||` の右辺が `b (n - 1)`（`b` では `a (n - 1)`）なら `100`・`201`・`102` です。両方の関数の右辺に、一度も通らない自己呼び出しを足して `(if n == 77 then a (n - 2) else b (n - 1))` の形にすると、`102`・`201`・`100` に変わります。

### C. 同じ位置のレコードの型が違う 2 つの関数は保証されない

- 再現プログラム（`Main.tz`）:

```text
record Work { done: i64, a: i64, b: i64, c: i64, d: i64 }
record Rest { done: i64, x: i64, y: i64, z: i64, w: i64 }

def rec work :: i64 -> Work -> i64 = \n s ->
    if n == 0 then s.done
    else rest (n - 1) (Rest { done: s.done + 1, x: s.a, y: s.b, z: s.c, w: s.d })
and rest :: i64 -> Rest -> i64 = \n s ->
    if n == 0 then s.done
    else work (n - 1) (Work { done: s.done, a: s.x, b: s.y, c: s.z, d: s.w })

do! IO.puts $"{work 1000000 (Work { done: 0, a: 0, b: 0, c: 0, d: 0 })}"
```

- 実際の結果: 既定、`-O0`、`-O1`、`-O3`、`--backend fast` のどれでも `trap: stack overflow` です。
- 期待する結果: `500000`。`-O0` の IR の引数は、どちらの関数も `(i64, ptr)` で、LLVM の型は同じです。
- 原因: A の集合が言語の型で分かれるので、`Work` の引数も `Rest` の引数も書き込み可能になりません。`promoted_safe` も、呼び出し元と呼び出し先の引数が同じ言語の型であることを求めます（2091 行が所有値、2095 行が `Copy` の値）。型を分けているのは、通常の呼び出し元が、呼ぶ関数の引数の型の大きさの領域しか用意しないからです。
- 同じ原因のほかの形:
  - 64 バイトを超える所有値どうしの組と、`Copy` のレコードと所有値の組。次のプログラムは `500000` を 2 回出力するはずです。最後の 2 行のどちらか 1 行だけを残しても、既定・`-O0`・`-O1`・`-O3`・`--backend fast` のどれでも `trap: stack overflow` になります。

```text
record Work { done: i64, a: i64, b: i64, c: i64, d: i64 }
record Job { name: string, done: i64, a: i64, b: i64, c: i64, d: i64, e: i64, f: i64, g: i64 }
record Log { text: string, done: i64, a: i64, b: i64, c: i64, d: i64, e: i64, f: i64, g: i64 }
def job :: own string -> i64 -> Job = \name done -> Job { name, done, a: 0, b: 0, c: 0, d: 0, e: 0, f: 0, g: 0 }
def log :: own string -> i64 -> Log = \text done -> Log { text, done, a: 0, b: 0, c: 0, d: 0, e: 0, f: 0, g: 0 }

// 所有値どうしの組
def rec run_job :: i64 -> own Job -> i64 = \n s ->
    if n == 0 then s.done else run_log (n - 1) (log s.name (s.done + 1))
and run_log :: i64 -> own Log -> i64 = \n s ->
    if n == 0 then s.done else run_job (n - 1) (job s.text s.done)

// `Copy` のレコードと所有値の組
def rec work :: i64 -> Work -> i64 = \n s ->
    if n == 0 then s.done else note (n - 1) (log $"{n}" (s.done + 1))
and note :: i64 -> own Log -> i64 = \n s ->
    if n == 0 then s.done else work (n - 1) (Work { done: s.done, a: 0, b: 0, c: 0, d: 0 })

do! IO.puts $"{run_job 1000000 (job "a" 0)}"
do! IO.puts $"{work 1000000 (Work { done: 0, a: 0, b: 0, c: 0, d: 0 })}"
```

  - `one :: i64 -> Work -> i64` と `two :: i64 -> own Arc<i64> -> i64` の組: LLVM の型はどちらも `(i64, ptr)` ですが、既定と `-O0` で `trap: stack overflow` になります。`Arc` の引数は値そのものなので、`two` には次の `Work` を書く領域がありません。今の呼び出し規約では保証できないので、D2 で決めます。`two` が定数の `Work` を渡す次のプログラムは、今もどちらの呼び出しも `musttail` で、既定でも `-O0` でも `7` を出力します。

```text
record Work { done: i64, a: i64, b: i64, c: i64, d: i64 }
const START: Work = Work { done: 7, a: 0, b: 0, c: 0, d: 0 }

def rec one :: i64 -> Work -> i64 = \n w ->
    if n == 0 then w.done else two (n - 1) (Arc.new (w.done + n))
and two :: i64 -> own Arc<i64> -> i64 = \n a ->
    if n == 0 then (deref (Arc.get a)) else one (n - 1) START

do! IO.puts $"{one 1000000 START}"
```

### 見つけ方

`tail_reusable_byval_params` と `guaranteed_tail` をそのまま写した Lean 4 のモデルで、2〜3 個の関数と 1〜2 個のレコードの引数からなる 2,439,368 組を全部調べました。文書が保証する 8,823,344 回の呼び出しのうち、452,976 回が A、2,062,436 回が C の理由で `musttail` になりません。消えるフレームを指すポインターを渡す `musttail` はありませんでした。
モデルの判定は、コンパイラが出力したランダムな 7,500 組の IR と一致しています。[GD04-appendix-model.md](GD04-appendix-model.md) は、A と C の判定と、下の 1〜3 の規則を取り出した最小のモデルです。
B は、末尾位置の書き方を 2 段まで組み合わせた 516 個のプログラムの IR で見つけました。`&&` か `||` を含む 96 個だけが、通常の呼び出しになります。

## 決定事項

- **D1**（既定案）: `&&` と `||` の右辺を、ほかの関数の末尾呼び出しでも末尾位置にして、条件の一覧に加えます。自己呼び出しと同じ規則で、`if` で書いた場合と同じ結果になります。右辺でほかの関数を呼ぶ関数は、残っている所有値を、今の「呼び出しの後」ではなく「呼び出しの前」に解放するようになります。
  別案: 一覧に「`&&` と `||` の右辺は除く」と書き、右辺に自己呼び出しがあるときの、ほかの関数の呼び出しも通常の呼び出しにします。`even` と `odd` は `-O0` で動かないままです。
- **D2**（既定案）: 引数の条件に「同じ位置の引数が、一方の関数ではメモリで渡され（32 バイトを超える `Copy` のレコードなど）、他方の関数ではポインター 1 つの値（`Rc`・`Arc`・再帰する共用体など）のときは、LLVM の型が同じ `ptr` でも保証の対象外です。定数を渡すときなど、`musttail` になる呼び出しもあります」と書き足します。実装では、今 `musttail` になっている `one`→`two` と、定数を渡す `two`→`one` を残します。ただし、同じ位置に新しい値を書く別の呼び出しが組にあれば、`Arc` を受ける関数からの定数の受け渡しは通常の呼び出しに変わります（`ping` と `pong` のような、保証の対象の呼び出しを優先します）。
  別案: この組の呼び出しをいつも通常の呼び出しにします。規則は簡単ですが、定数を渡す組が 1,000,000 回の再帰で `stack overflow` になり、今動くプログラムが動かなくなります（この案で試して確かめました）。

## 進め方

1. **A・C**: `tail_reusable_byval_params` の、型ごとの集合、`forwarding_calls`、`breaks_forwarding`、段階 1 をやめ、次の規則に書き直します。
   - 組は、今の `buckets`（197〜207 行。同じ再帰グループで、引数の LLVM の型の並びと結果の型が同じ関数）のままです。
   - 組の中の末尾呼び出しのうち、値をメモリに書いて渡す必要がある位置で、呼び出し元の引数がメモリで渡されない（`promoted_param(ty)` が `None`）ものは、`musttail` にできないので、下の計算から除きます（D2）。
   - 組の中の末尾呼び出しのどれかが、ある位置に、定数でも受け取ったままの引数でもない値、書き込む位置で受け取った引数、所有値のどれかを渡すなら、そこを「書き込む位置」にします。増えなくなるまで繰り返します。書き込む位置の `Copy` の引数は、それをメモリで受ける組の**すべての**関数で書き込み可能にします。
   - 書き込む位置をメモリで受ける関数の間で、型が 2 つ以上あれば、`layout_bound(ty, module, false).0` の最大値を、その位置に必要な大きさとして記録します。記録しなくてよいのは、`layout_bound(ty, module, true).0` がその値以上の型の引数だけです（wasm32 ではポインターを持つ型が小さくなるため）。

   書き込まない位置に渡るのは定数か受け取ったままの引数だけになるので、組の関数がどの位置も同じ渡し方で受けるなら、組の中の末尾呼び出しは、`reset`→`ping` も含めて、すべて `musttail` にできます。
2. **A・C**: `guaranteed_tail` の `same_parameters` は変えません。`promoted_safe` の「同じ言語の型」の条件は、「呼び出し元の同じ位置が、所有値をメモリで受ける引数か、書き込み可能な引数」に変えます。`guaranteed_call` は、すべての引数を評価し、所有値を解放してから `%arg{index}` に書くので、変えません。
3. **C**: 大きさを記録した位置では、通常の呼び出し元が、その大きさの領域（`[N x i8]`、`align 16`）に引数を写して渡します。`@tz.fn.*` を通常の呼び出しで呼ぶ場所は、`src/llvm_inplace.rs` の `emit_fastcc_call`（488 行）と、`emit_returning_call` を直接使う `src/llvm/emitter_expr.rs` の `emit_saturated_direct_call_with_callbacks_into`（6374 行）です。`@tz.specialized.*` は `musttail` を出さないので、写しません。
   1 か所でも漏れると、大きい型を受ける関数が、小さい領域の外へ書きます。この写しだけを外したコンパイラでは、5 の `total 1` が `-O0` で SIGBUS になりました。
4. **B（D1 の後）**: `emit_tail` の `&&`・`||` の条件に、「右辺の末尾位置に、`guaranteed_tail` が受け入れる呼び出しがある」を加えます。`collect_tail_direct_calls` は、右辺をいつも調べます。`src/llvm_drop_plan.rs` は変えなくても正しく動きます（PR74 の後は、下の注意に従います）。`Planner::tail` の知らない出口では、`moved_parts`（1632〜1637 行）が、移動した値の解放を実行時の判定に戻します。
   PR74 は、`Planner::tail` に `&&`・`||` の腕を足し、`emit_tail` と同じ条件（右辺に自己末尾呼び出しがある）のときだけ、右辺を末尾位置として走査します。PR74 が先にマージされていれば、この手順で広げた条件を `Planner::tail` にも書きます。この手順が先なら、PR74 が足す腕に、この手順で広げた後の条件を書きます。
5. テスト: `tests/tail_recursion.rs` に、A・B・C と「ほかの形」の実行と IR のテスト、解放の順序のテスト、次の大きさが違う型のテストを足します。
   `ga59_non_matching_and_non_mutual_large_copy_params_stay_readonly_and_ordinary`（1870 行）は今の動作を固定しているので、`different types at same position`、3 つの関数の組、`pa`・`pb`、`alias_ir` の `a`→`b`、`sc_a`・`sc_b`、`pa3` の期待を `musttail` に変え、`mixed_order_source` の `readonly` の確認を消します。次のプログラムの `small` を、関数値・`Array.map`・`Array.fold` を通して呼んだときの値も確かめます（通常の呼び出し元の写しが漏れやすい経路です）。D2 の組は、`two` が定数を渡す 1,000,000 回の再帰を足します。自己再帰、`same type at different position`、`os_a`・`os_b` の期待は変えません。

```text
record Row { a: i64, b: i64, c: i64, d: i64, e: i64, f: i64, g: i64, h: i64 }
record Small { n: i64, a: i64, b: i64, c: i64, d: i64 }
record Large { n: i64, x: Row, y: Row }
const ROW: Row = Row { a: 1, b: 2, c: 3, d: 4, e: 5, f: 6, g: 7, h: 8 }

def rec small :: i64 -> Small -> i64 = \n s ->
    if n == 0 then s.n + s.a
    else large (n - 1) (Large { n: s.n + 1, x: ROW, y: { ROW with h = s.a + 1 } })
and large :: i64 -> Large -> i64 = \n s ->
    if n == 0 then s.n + s.y.h
    else small (n - 1) (Small { n: s.n + 1, a: s.y.h, b: 0, c: 0, d: 0 })

export def total :: i64 -> i64 = \n -> small n (Small { n: 0, a: 0, b: 0, c: 0, d: 0 })
```

6. 文書: `docs/language/06-numerics-recursion-abi.md` の条件の一覧（D1・D2）、`docs/architecture/05-llvm-wasm-and-abi.md` の「保証された末尾呼び出し」、GA59 より前の規則のままの `docs/architecture/04-ownership-and-lowering.md` 244 行を直し、`node scripts/gen-docs.mjs` を実行します。利用者向けの文書では、引数の条件がない `tsuzuri-docs/docs/expressions/functions.md` の一覧と、`tsuzuri-docs/docs/ownership/memory-layout.md` の「静的定数または呼び出し元所有の昇格仮引数をそのまま転送する場合のみ末尾呼び出しを許可し」の文を直します。
7. 性能: 型の並びが違う関数を含む組では、今は写しなしで引数を渡している呼び出しが、レコードを毎回書き写すことがあります（`mixed_order_source` の `a` と `b` は、1 回に 2 つのレコード）。大きさを記録した位置に渡す通常の呼び出しにも、写しが 1 回増えます。型の並びがすべて同じで、`&&`・`||` の右辺からほかの関数を呼ばない組と、組がないプログラムの IR は変わりません。

1〜4 を当てたコンパイラで、次のことを確かめました。

- 2〜3 個の関数からなるランダムな 212 組（40〜304 バイトの `Copy` と所有値、`mut` の引数、自己呼び出し、`&&`・`||` を含む）で、`-O0` の IR の、組の中の末尾呼び出し 782 回のうち `musttail` になるものが、299 回から 782 回に増えた。
- 別のランダムな 96 組（うち 64 組は `Arc` の引数を含む）の 480 回の実行で、`-O0`・`-O3`・AddressSanitizer・`--backend fast`・wasm32 の `-O0` と `-O3` の値が、修正の前の `-O0` と同じだった。
- 5 の `small` に `own` のレコードを受ける 3 つ目の関数を足した組を、関数値・`Array.map`・`Array.fold`・関数の固定長配列を通して呼んでも、同じ経路のすべてで正しい値を返し、AddressSanitizer のエラーもなかった。
- `and` を使う 13 個の `examples`・`tests/fixtures`・`benchmarks` のプログラムの `-O0` の IR と、`tests/param_facts.rs` の再帰を含む 5 個のプログラム、`tests/codegen_units.mjs` の `TAIL_FILES` のプログラムの `-O0`・`-O3` の IR が、修正の前と 1 行も変わらなかった。
- `suite_codegen` の `tail_recursion`・`drop_plan`・`direct_locals`・`in_place_abi`・`slot_forwarding`・`stack_frames` の 81 件が、5 のとおりに期待を直した 1 件を含めて通った。`suite_ownership` の `param_facts` の 22 件も通った。

## 受け入れ条件

- [ ] A のプログラムが、既定・`-O0`・`-O3`・`--backend fast` で `1000000` を出力する。「ほかの形」の `outside` のプログラムは `500009` を出力し、`other` を含むプログラムは `1000000` を出力する。
- [ ] A の `ping` と `pong` に `Held` を足した `ping 2` が、`102`・`201`・`100` の順に解放する。
- [ ] C のプログラムが、既定と `-O0` で `500000` を出力する。「ほかの形」の `run_job` と `work` のプログラムは、`500000` を 2 回出力する。
- [ ] （D2）`two` が定数の `Work` を渡す C のプログラムが、今と同じく既定と `-O0` で `7` を出力する。
- [ ] 「進め方」5 の `total 1`・`total 2`・`total 7` が `2`・`3`・`11` を返し、`-O0` の AddressSanitizer でエラーが出ない。深さ 1,000,000 の `total` が、`-O0` で `1500000` を返す。
- [ ] （D1）B のプログラムが、`tsuzuri test` で 2 件とも成功し、既定・`-O0`・`--backend fast` で `true` を 2 回出力する。`held.id == 100 || b (n - 1)` の解放の順序が、`if` で書いた関数と同じになる。
- [ ] `--wasm-feature tail-call` を付けた wasm32 の `-O0` と `-O3` で、A・B・C の 1,000,000 回の再帰が値を返す。
- [ ] すべての関数の引数の型が同じで `&&`・`||` の右辺からほかの関数を呼ばない組、転送だけの組（`tests/tail_recursion.rs` の `keep_flat_a`・`keep_flat_b`）、自己再帰の IR が、修正の前と同じになる。
- [ ] D1・D2 で決めた条件が、`docs/language/06-numerics-recursion-abi.md` の一覧に書いてある。

## 対象外

- 条件を満たさない末尾呼び出しに診断を出すこと。文書は「診断は出ません」と書いています。
- 値で渡す 32 バイト以下のレコード。名前が違えば LLVM の型（`%tz.record.…`）も違うので、文書の条件を満たしません。`-O0` では通常の呼び出しです。
- 簡約（`src/llvm_simplify.rs`）が保証を消す形（GB34）と、自己再帰についての `tsuzuri-docs` の古い記述（GC07）。
