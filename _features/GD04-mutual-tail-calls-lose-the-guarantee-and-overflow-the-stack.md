# GD04: 相互再帰の末尾呼び出しが、3 つ目の関数・`&&` や `||`・引数の型の違いによって診断なしに通常の呼び出しになり、深い再帰が `stack overflow` で止まる

| 項目 | 内容 |
| --- | --- |
| ID | GD04 |
| 分類 | 不具合（深い再帰の異常終了。保証された末尾呼び出しの条件の実装の誤り） |
| 優先度 | P2（仕様がスタックを一定に保つと約束する相互再帰が、深さ 10 万〜30 万回で `stack overflow` になる。`even`・`odd` を `\|\|` と `&&` で書いただけで `tsuzuri test` が失敗する。浅い再帰の値は正しく、`Drop` の順序だけが仕様と違う） |
| 規模 | L |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | GA59・PM09・PR69・PR20・PR57・PR64・PR74 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜4 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない。2026-12-24 に、既定案を性能を優先する案へ替え、HEAD `f9bf9498` の複製に当てて試した（D-75）） |
| 承認 | 承認済み（2026-12-24、D-75）: D1（`&&`・`\|\|` の右辺を保証の位置に加える）と D2（保証が消えている組だけ、関数に引数を書く領域のポインターを 1 つ足す。今は写さない引数は写さず、`Arc` などとの組も保証する） |
| 影響 | native のすべての最適化レベルと `--backend fast`（`tsuzuri test` は既定で `-O0`）、`--wasm-feature tail-call` を付けた WASM（wasm32 で確かめた）。既定の WASM には、もともとこの保証がない |
| 主な影響ファイル | `src/llvm_tail_scratch.rs`（新規）, `src/llvm_facts.rs`（`tail_reusable_byval_params`、`collect_tail_direct_calls`、`parameter_facts`）, `src/llvm/emitter_expr.rs`（`guaranteed_tail`、`emit_tail`、`emit_saturated_direct_call_with_callbacks_into`）, `src/llvm_inplace.rs`（`emit_fastcc_call`）, `src/llvm.rs`（`Globals`）, `src/driver.rs`（`wasm-ld` の引数）, `tests/tail_recursion.rs`, `docs/language/06-numerics-recursion-abi.md`, `docs/architecture/05-llvm-wasm-and-abi.md`, `docs/architecture/04-ownership-and-lowering.md` |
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
モデルの判定は、コンパイラが出力したランダムな 7,500 組の IR と一致しています。[GD04-appendix-model.md](GD04-appendix-model.md) は、A と C の判定と、「決定事項」の「採らない案」にある写す規則を取り出した最小のモデルです。
B は、末尾位置の書き方を 2 段まで組み合わせた 516 個のプログラムの IR で見つけました。`&&` か `||` を含む 96 個だけが、通常の呼び出しになります。

## 決定事項

- **D1**（既定案）: `&&` と `||` の右辺を、ほかの関数の末尾呼び出しでも末尾位置にして、条件の一覧に加えます。自己呼び出しと同じ規則で、`if` で書いた場合と同じ結果になります。右辺でほかの関数を呼ぶ関数は、残っている所有値を、今の「呼び出しの後」ではなく「呼び出しの前」に解放するようになります。
  B の `even` を深さ 20 で呼ぶと、1 回の末尾呼び出しの命令数は、`-O3` で 2.6 から 0.4、`-O0` で 10.8 から 8.6 に減りました。右辺の中にもう 1 つ条件がある形を `@inline(never)` で呼ぶと、LLVM が最後の 2 つの分岐を 1 つにまとめるため、再帰が終わるときに 1 回だけ約 4 命令増えます。
- **D2**（既定案）: 保証される呼び出しを今は 1 つでも失っている組（末尾呼び出しでつながる関数の集まり）だけ、引数の渡し方を次のように変えます。ほかの組と、組がないプログラムの IR は変わりません。
  - 組のどの関数も 2 個以下のスカラーしか読まない `Copy` のレコードは、そのスカラーをレジスタで渡します。
  - ほかの引数のために、組の各関数にポインターの引数 `%tz.scratch` を 1 つ足します。指す先は、組の関数を最初に通常の呼び出しで呼んだ関数のフレームにある領域なので、組の末尾呼び出しが続く間は残ります。
  - 定数と受け取ったままの引数は、今と同じくポインターだけを渡します。新しい値は、まだ使うポインターが指していない区画に書きます。どの呼び出しも同じ区画で渡す引数は、変わったフィールドだけを書きます。

  A と C の末尾呼び出しは、すべて `musttail` になります。`Arc` を受ける関数にも領域が届くので、`one` と `two` の組も保証され、文書で除く必要はありません。
  1 回の末尾呼び出しの命令数は、次のとおりです（macOS arm64、浅い再帰のくり返し、どの関数も `@inline(never)`）。

  | 組 | `-O3`: 今 | 毎回写す案 | D2 | `-O0`: 今 | 毎回写す案 | D2 |
  | --- | --- | --- | --- | --- | --- | --- |
  | `mixed_order_source` の `a`・`b`（今は写さない） | 10.1 | 21.2 | 6.1 | 17.7 | 67.2 | 14.1 |
  | 「進め方」5 の `small`・`large` | 4.6 | 16.6 | 4.6 | 157.3 | 152.2 | 13.6 |
  | A の `ping`・`pong` | 16.7 | 6.6 | 4.6 | 30.2 | 20.2 | 10.1 |
  | C の `run_job`・`run_log` | 25.7 | 37.7 | 23.7 | 51.8 | 83.3 | 51.8 |

  残る費用は次の 3 つで、どれも、今は深い再帰で止まる組にだけかかります。
  - 組の関数を通常の呼び出しで呼ぶときに、領域のアドレスを渡す命令が 1 つ増え、呼んだ関数のフレームに領域（区画の大きさの合計）が増えます。すべてのフィールドを読む組を、末尾呼び出しを 1 回もせずに戻る形で呼ぶと、`-O3` で 19.1 命令が 20.1 命令になりました。
  - `ref` で貸したローカル変数を丸ごと渡す関数では、264 バイトのレコードで 37.2 命令が 39.7 命令になりました。サイクル数は 44.8 から 16.0 に減りました。
  - すべてのフィールドを読む組のうち 1 つで、`-O0` の末尾呼び出しが 33.2 命令から 34.3 命令になりました。`-O3` では 10.1 命令のままです。

採らない案:

- D1: 一覧に「`&&` と `||` の右辺は除く」と書く案。`even` と `odd` は `-O0` で動かないままです。
- D2: 引数を足さずに、組のすべての関数で引数の領域を書き込み可能にし、通常の呼び出し元が、組で最も大きい型の領域へ引数を写す案。変更は小さくて済みますが、今は写さない引数を毎回写すので、上の表のとおり 2〜4 倍の命令数になる組があります。`Arc` を受ける関数には書く領域がないので、`one` と `two` の組を文書で保証から除くことにもなります。

## 進め方

1. **A・C（計画）**: 新しい `src/llvm_tail_scratch.rs` で、組ごとに引数の渡し方を決めます。
   - `tail_reusable_byval_params` の `buckets`（`src/llvm_facts.rs` 197〜207 行。同じ再帰グループで、引数の LLVM の型の並びと結果の型が同じ関数）を求める部分を関数に分け、末尾呼び出しでつながる関数ごとに分けます。`guaranteed_tail` の `promoted_safe`（`src/llvm/emitter_expr.rs` 2082〜2118 行）と同じ判定で、断られる呼び出しが 1 つでもある組だけを対象にし、その関数を `Globals.tail_reusable_byval` から外します。
   - 呼び出しの引数を、レジスタで渡すスカラー、そのまま渡すポインター（定数、受け取った引数）、区画を引き継ぐ所有値、区画に書く新しい値に分けます。`ref`・`ref mut` で貸した後に丸ごと渡すローカル変数は、最初から区画に置きます。貸さないローカル変数は、LLVM がレジスタに置けるので、今のままにします。
   - 新しい値の区画は、渡し続けるポインターが指しうる区画を除いて選びます。1 つに決まらない呼び出しは、実行時にポインターと区画のアドレスを比べて `select` で選びます。調べる区画は、渡し続けるポインターの数より 1 つ多ければ足ります。どちらの場合も、同じ呼び出しがほかの引数やローカル変数に使う区画を候補から除きます。試作では、実行時に選ぶ側でこの除外が漏れて、値が壊れました。
   - 区画の大きさは、入る型の `layout_bound(ty, module, false).0` の最大値で、`align 16` にします。
2. **A・C（出力）**: `guaranteed_tail` は、計画のある呼び出しを受け入れます。`emit_tail` は、引数を左から右へ評価し、残っている所有値を解放してから、`musttail` を出します。`Copy` の新しい値は、解放の後で区画に書きます。所有値は、関数が受け取った区画を避けた区画に、評価のときから作ります。
   - 組の関数を通常の呼び出しで呼ぶ `emit_fastcc_call`（`src/llvm_inplace.rs` 488 行）と `emit_saturated_direct_call_with_callbacks_into`（`src/llvm/emitter_expr.rs` 6374 行）は、領域を 1 つ用意して最後の引数に渡します。`@tz.specialized.*` は `musttail` を出さないので、引数を足しません。
   - 区画は後の関数が書き直すので、組の関数の所有値の引数には `noalias` を付けず（`parameter_facts`、`src/llvm_facts.rs` 547 行）、`%tz.scratch` への `store` には `!noalias` を付けません。
3. **WASM のリンク**: `--wasm-feature tail-call` のときは、`src/driver.rs` の `Emit::Wasm` の `wasm-ld`（6817 行から）に `-mllvm -mattr=+tail-call` を渡します。今のコンパイラも、今 `musttail` になる組（同じ型を渡し合う 2 つの関数）に `@inline(never)` を付けて `--target wasm32 --wasm-feature tail-call -O3 --lto thin` でビルドすると、`wasm-ld: … WebAssembly 'tail-call' feature not enabled` で失敗します。`-O2` と `-O3` の大きいモジュールは、`--lto` がなくても ThinLTO でリンクされます（5770 行の `auto_thinlto`）。1 と 2 で `musttail` が増えると、失敗するプログラムも増えます。`wasm-ld` にこの引数を渡すと、値を返しました。
4. **B（D1 の後）**: `emit_tail` の `&&`・`||` の条件に、「右辺の末尾位置に、`guaranteed_tail` が受け入れる呼び出しがある」を加えます。`collect_tail_direct_calls` は、右辺をいつも調べます。`src/llvm_drop_plan.rs` は変えなくても正しく動きます（PR74 の後は、下の注意に従います）。`Planner::tail` の知らない出口では、`moved_parts`（1632〜1637 行）が、移動した値の解放を実行時の判定に戻します。
   PR74 は、`Planner::tail` に `&&`・`||` の腕を足し、`emit_tail` と同じ条件（右辺に自己末尾呼び出しがある）のときだけ、右辺を末尾位置として走査します。PR74 が先にマージされていれば、この手順で広げた条件を `Planner::tail` にも書きます。この手順が先なら、PR74 が足す腕に、この手順で広げた後の条件を書きます。
5. テスト: `tests/tail_recursion.rs` に、A・B・C と「ほかの形」の実行と IR のテスト、解放の順序のテスト、次の大きさが違う型のテストを足します。
   `ga59_non_matching_and_non_mutual_large_copy_params_stay_readonly_and_ordinary`（1870 行）は今の動作を固定しているので、`different types at same position`、3 つの関数の組、`pa`・`pb`、`alias_ir` の `a`→`b`、`sc_a`・`sc_b`、`pa3` の期待を `musttail` に変え、`mixed_order_source` の `readonly` の確認を、レコードを写さないことの確認に変えます。次のプログラムの `small` を、関数値・`Array.map`・`Array.fold` を通して呼んだときの値も確かめます（通常の呼び出し元が領域を渡し忘れやすい経路です）。`one` と `two` の組は、`two` が定数を渡す形と、新しい `Work` を渡す形の 1,000,000 回の再帰を足します。区画を実行時に選ぶ組（2 つのレコードを入れ替えて渡し、3 回に 1 回だけ片方を新しい値にする 3 つの関数）も足します。自己再帰、`same type at different position`、`os_a`・`os_b` の期待は変えません。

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

6. 文書: `docs/language/06-numerics-recursion-abi.md` の条件の一覧（D1）、`docs/architecture/05-llvm-wasm-and-abi.md` の「保証された末尾呼び出し」（D2 の渡し方と、`wasm-ld` の引数）、GA59 より前の規則のままの `docs/architecture/04-ownership-and-lowering.md` 244 行を直し、`node scripts/gen-docs.mjs` を実行します。利用者向けの文書では、引数の条件がない `tsuzuri-docs/docs/expressions/functions.md` の一覧と、`tsuzuri-docs/docs/ownership/memory-layout.md` の「静的定数または呼び出し元所有の昇格仮引数をそのまま転送する場合のみ末尾呼び出しを許可し」の文を直します。
7. 性能: D2 の表の 4 組の命令数を、`-O0` と `-O3` で修正の前と比べます。渡し方が変わるのは保証を失っている組だけなので、型の並びがすべて同じ組、転送だけの組、自己再帰の IR が変わらないことも確かめます。

1〜4 を HEAD `f9bf9498` の複製に当てて、次のことを確かめました（macOS arm64。リポジトリのテスト全体、wasm64、Linux、Windows では確かめていません）。

- A・B・C と「ほかの形」のプログラムが、既定・`-O0`・`-O0 --backend llvm`・`--backend fast`・`-O3` で期待する値を出力した。`one` と `two` の組は、`two` が新しい `Work` を渡す形でも、深さ 1,000,000 で値を返した。`-g`、`--trap-info`、`--lto thin`、コード生成単位の分割でも、試した 5 組の値は同じだった。
- ランダムな 130 組（40〜264 バイトの `Copy` と所有値、`Arc`、`mut` の引数、自己呼び出し、貸したローカル変数を含む）で、組の中の末尾呼び出し 496 回のうち `musttail` になるものが、178 回から 496 回に増えた。値は、修正の前の `-O0` が `stack overflow` にならない組のすべてで同じだった。
- そのうちの 59 組を `-O0 --backend llvm` の AddressSanitizer で実行し、エラーがなかった。
- `--wasm-feature tail-call` を付けた wasm32 の `-O0` と `-O3` で、35 個のプログラムが native と同じ値を返した。`-O3` のうち 3 個は、ThinLTO が選ばれて 3 の失敗になったので、`--lto full` で確かめた。
- `examples`・`tests/fixtures`・`benchmarks` の 291 個のプログラムの `-O3` の IR が、修正の前と 1 行も変わらなかった。
- `suite_codegen` の `tail_recursion`・`drop_plan`・`direct_locals`・`in_place_abi`・`slot_forwarding`・`stack_frames` の 81 件のうち、5 で期待を変える 1 件を除く 80 件が通った。

## 受け入れ条件

- [ ] A のプログラムが、既定・`-O0`・`-O3`・`--backend fast` で `1000000` を出力する。「ほかの形」の `outside` のプログラムは `500009` を出力し、`other` を含むプログラムは `1000000` を出力する。
- [ ] A の `ping` と `pong` に `Held` を足した `ping 2` が、`102`・`201`・`100` の順に解放する。
- [ ] C のプログラムが、既定と `-O0` で `500000` を出力する。「ほかの形」の `run_job` と `work` のプログラムは、`500000` を 2 回出力する。
- [ ] （D2）`two` が定数の `Work` を渡す C のプログラムが、今と同じく既定と `-O0` で `7` を出力する。`two` が新しい `Work` を渡す形も、深さ 1,000,000 で値を返す。
- [ ] 「進め方」5 の `total 1`・`total 2`・`total 7` が `2`・`3`・`11` を返し、`-O0` の AddressSanitizer でエラーが出ない。深さ 1,000,000 の `total` が、`-O0` で `1500000` を返す。
- [ ] （D1）B のプログラムが、`tsuzuri test` で 2 件とも成功し、既定・`-O0`・`--backend fast` で `true` を 2 回出力する。`held.id == 100 || b (n - 1)` の解放の順序が、`if` で書いた関数と同じになる。
- [ ] `--wasm-feature tail-call` を付けた wasm32 の `-O0`・`-O3`・`-O3 --lto thin` で、A・B・C の 1,000,000 回の再帰が値を返す。A の関数に `@inline(never)` を付けても同じである。
- [ ] すべての関数の引数の型が同じで `&&`・`||` の右辺からほかの関数を呼ばない組、転送だけの組（`tests/tail_recursion.rs` の `keep_flat_a`・`keep_flat_b`）、自己再帰の IR が、修正の前と同じになる。
- [ ] D2 の表の 4 組で、1 回の末尾呼び出しの命令数（macOS の `/usr/bin/time -l`、Linux の `perf stat -e instructions`）が、`-O0` と `-O3` のどちらでも修正の前を超えない（測定の揺れの 0.1 命令を除く）。`mixed_order_source` の `a` と `b` の間の末尾呼び出しが、レコードを写さない。
- [ ] D1 で決めた位置が、`docs/language/06-numerics-recursion-abi.md` の一覧に書いてある。

## 対象外

- 条件を満たさない末尾呼び出しに診断を出すこと。文書は「診断は出ません」と書いています。
- 値で渡す 32 バイト以下のレコード。名前が違えば LLVM の型（`%tz.record.…`）も違うので、文書の条件を満たしません。`-O0` では通常の呼び出しです。
- 簡約（`src/llvm_simplify.rs`）が保証を消す形（GB34）と、自己再帰についての `tsuzuri-docs` の古い記述（GC07）。
