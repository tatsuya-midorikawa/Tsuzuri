# GD22: レコードのフィールドの関数が、自分のローカル変数の借用をコールバックに渡すと、コールバックがそれを外に残しても拒否されず、解放後の配列を読む

| 項目 | 内容 |
| --- | --- |
| ID | GD22 |
| 分類 | 不具合（メモリ安全性。本体の見えない関数値を呼ぶときの規則に、関数値が自分で作った値を渡す場合がない） |
| 優先度 | P1（関数を持つレコードを呼ぶ普通の形で、安全なコードが検査を通り、既定の設定で解放後の使用になる。コールバックが、受け取った借用を外の `Mutex` などに残さなければ起きない） |
| 規模 | L |
| 依存 | GD23（`level` と `keeps` を使う）, GD24（`sink_types` を正しくする） |
| 後続 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 関連 | A31・F10・GA29・GB17（「進め方」の 4 が、参照の先の中身がどこから来たかの記録を使う） |
| 親 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様どおりに拒否する修正で、言語の意味も文書の約束も変えない） |
| 影響 | レコードのフィールド・配列の要素・`let mut` の変数・関数の結果など、本体が見えない関数値に、関数を渡す呼び出しと、捕捉した関数を呼ぶ関数値。名前付き関数の部分適用だけで書いたプログラムでも起きる。検査の誤りなので、native と wasm32 のすべての最適化レベルと `--backend fast` で起きる |
| 主な影響ファイル | `src/ownership.rs`（`CallFacts`、`Arg`）, `src/ownership/call_facts.rs`（`joint_facts`、`sink_flags`）, `src/ownership/checker_body.rs`（`apply_opaque`、`apply_facts_once`、`call_stores`、`E::Closure` の検査、新しい `unseen_calls` と `bound_calls`）, `tests/mutable_slices.rs`, `docs/language/03-types-and-memory.md`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

誤りは 3 つの形で起きます。
- A: 見えない関数値が借用を貸し、引数で渡した関数が残す。
- B: 引数で渡した関数が貸し、見えない関数値が残す。
- C: 見えない関数値が、作られたときに捕捉した関数に借用を貸す。

### A. 見えない関数値が、自分のローカル変数の借用を渡す

再現プログラム（`Main.tz`）です。

```text
record Host { with_page: (ref i64 -> unit) -> unit }

def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

def zero :: unit -> i64 = \() -> 0

// `price` の借用を持つ関数を `seen` の中に残す
def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \seen price ->
    Mutex.with_lock seen (\slot -> Array.write 0 (\() -> deref price) slot)

// `with_page` は、自分のローカル変数 `page` の要素の借用を `use` に渡す
def host :: i64 -> Host = \first -> Host { with_page: \use -> { let page = numbers first; use (ref page[0]) } }

def main :: unit -> i32 = \() ->
    let seen = Mutex.create [zero]
    let rseen = ref seen
    let h = host 10
    h.with_page (\price -> keep rseen price)
    let other = numbers 900
    do! IO.puts $"{Mutex.with_lock (ref seen) (\slot -> slot[0] ())} {other.length}"
    0
```

- 実際の結果: `tsuzuri check` は受理します。`tsuzuri run` は、既定・`-O0`・`-O3`・`--backend fast` のどれでも `900 20` を表示します。`seen` に残った関数は、`with_page` が戻るときに解放した `page` の場所に作られた `other` の先頭を読んでいます。
- 期待する結果と根拠: `h.with_page …` が `E1013`（`store_local_borrow_through_reference`）になるはずです。`docs/language/03-types-and-memory.md` は、次のように定めています。
  - 「呼び出し引数の暗黙の借用」: 「ローカルスコープ内で生成された所有値への参照、ブロック式を抜けると無効化される参照、および参照の寿命を超えて生存する変数への不正な代入はすべてコンパイルエラーとなります。」
  - 「関数の結果が持つ借用」: 「本文が自分の局所値の借用を外部の書き込み先（`ref mut` の引数の先、呼び出し元から来たセル）へ格納すると、その位置で `E1013`（`store_local_borrow_through_reference`）です。」
- 対照: `with_page` を `def with_page :: i64 -> (ref i64 -> unit) -> unit` の名前付き関数にして `with_page 10 (…)` と呼ぶと、同じ位置で正しくその `E1013` になります。
- 原因: 名前付き関数の呼び出しでは、本体の事実に「`use` を、自分のローカル変数の借用で呼ぶ」（`Source::local`）と記録され、`use` をラムダに置き換えた所で誤りが見つかります。
  レコードのフィールドの関数は本体が分からないので、`apply_opaque`（`src/ownership/checker_body.rs` の 6660〜6850 行）が代わりに働きます。`apply_opaque` が書き込まれうる値と見なすのは、引数が持つ借用と、関数値の環境が持つ借用だけです（6645〜6656 行のコメント）。
  関数値が自分で作った値の借用は、どちらにも入りません。`E1013` の検査（6725〜6745 行）も、引数か関数値が `local` のときだけ働き、このプログラムではどちらも `local` ではありません。

渡す関数が、引数のレコード・タプル・`Maybe` の中にあっても同じです。次のプログラムも `900 20` を表示します。

```text
record Callback { run: ref i64 -> unit }
record Host { with_page: Callback -> unit }

def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

def zero :: unit -> i64 = \() -> 0

// `price` の借用を持つ関数を `seen` の中に残す
def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \seen price ->
    Mutex.with_lock seen (\slot -> Array.write 0 (\() -> deref price) slot)

// `with_page` は、自分のローカル変数 `page` の要素の借用を `callback.run` に渡す
def host :: i64 -> Host = \first -> Host { with_page: \callback -> { let page = numbers first; callback.run (ref page[0]) } }

def main :: unit -> i32 = \() ->
    let seen = Mutex.create [zero]
    let rseen = ref seen
    let h = host 10
    h.with_page (Callback { run: \price -> keep rseen price })
    let other = numbers 900
    do! IO.puts $"{Mutex.with_lock (ref seen) (\slot -> slot[0] ())} {other.length}"
    0
```

関数値が貸す値が、ロックの中身のときも同じです。`edit` は `Mutex.with_lock` のコールバックとして `use` を渡します。次のプログラムも `900 20` を表示します。

```text
record Store { edit: (ref mut [i64] -> unit) -> unit }

def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

def zero :: unit -> i64 = \() -> 0

// `price` の借用を持つ関数を `seen` の中に残す
def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \seen price ->
    Mutex.with_lock seen (\slot -> Array.write 0 (\() -> deref price) slot)

// `edit` は、ロックの中身を `use` に貸す
def store :: ref Mutex<[i64]> -> Store = \prices -> Store { edit: \use -> Mutex.with_lock prices use }

def main :: unit -> i32 = \() ->
    let prices = Mutex.create (numbers 10)
    let seen = Mutex.create [zero]
    let rseen = ref seen
    let s = store (ref prices)
    s.edit (\all -> keep rseen (ref all[0]))
    s.edit (\all -> deref all = [])
    let other = numbers 900
    do! IO.puts $"{Mutex.with_lock (ref seen) (\slot -> slot[0] ())} {other.length}"
    0
```

`docs/language/05-control-and-expressions.md` の「Atomic / Mutex」の「`callback` の結果は `Send` で、ロック中の値への借用を持てません。」と、`docs/language/03-types-and-memory.md` の「関数の結果が持つ借用」が定める `E1013`（`mutex_result_retains_borrow`）になるはずです。

### B. 見えない関数値が、受け取った値を残す関数を渡す

次のプログラムでは、`open_day` が `work` に渡す関数が、受け取った値を `seen` に残します。`main` のラムダは、その関数に、自分のローカル変数 `page` の借用を渡します。このプログラムも、どの経路でも `900 20` を表示します。

```text
record Desk { open_day: ((ref i64 -> unit) -> unit) -> unit }

def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

def zero :: unit -> i64 = \() -> 0

// `price` の借用を持つ関数を `seen` の中に残す
def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \seen price ->
    Mutex.with_lock seen (\slot -> Array.write 0 (\() -> deref price) slot)

// `open_day` は、受け取った値を `seen` に残す関数を `work` に渡す
def desk :: ref Mutex<[unit -> i64]> -> Desk = \seen -> Desk { open_day: \work -> work (\price -> keep seen price) }

def main :: unit -> i32 = \() ->
    let seen = Mutex.create [zero]
    let d = desk (ref seen)
    d.open_day (\later -> { let page = numbers 10; later (ref page[0]) })
    let other = numbers 900
    do! IO.puts $"{Mutex.with_lock (ref seen) (\slot -> slot[0] ())} {other.length}"
    0
```

期待する結果は A と同じで、`d.open_day …` の `E1013` です。原因も `apply_opaque` にあります。`d.open_day` に渡したラムダの本体は見えているのに、`apply_opaque` は、ラムダがどんな引数で呼ばれるかを考えず、ラムダの中で起きることを調べません。
A の直し方（見えない関数値が何を貸すか）だけでは、この形は拒否されません。見えない関数値が何を残すかも必要です。

ラムダが貸す値がロックの中身のときも、受理されて `900 20` を表示します。`d.open_day …` の行を次の 2 行に替え、`main` の先頭に `let prices = Mutex.create (numbers 10)` と `let rprices = ref prices` を足した形です。2 行目がロックの中の配列を置き換えるので、残した借用が、解放した配列を指します。

```text
    d.open_day (\later -> Mutex.with_lock rprices (\all -> later (ref all[0])))
    Mutex.with_lock rprices (\all -> deref all = [])
```

名前付き関数だけで書いても起きます。次のプログラムの `work_day 10` は部分適用で、型検査が作るアダプター（`src/check/checker_expr.rs` の 10249 行の `callback_adapter`）を通して渡るので、`work_day` の本体が見えなくなります。`(\later -> work_day 10 later)` と書くと、正しく `E1013` になります。

```text
def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

def zero :: unit -> i64 = \() -> 0

// `price` の借用を持つ関数を `seen` の中に残す
def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \seen price ->
    Mutex.with_lock seen (\slot -> Array.write 0 (\() -> deref price) slot)

def open_day :: ref Mutex<[unit -> i64]> -> ((ref i64 -> unit) -> unit) -> unit = \seen work -> work (\price -> keep seen price)
def work_day :: i64 -> (ref i64 -> unit) -> unit = \first later -> { let page = numbers first; later (ref page[0]) }

def main :: unit -> i32 = \() ->
    let seen = Mutex.create [zero]
    open_day (ref seen) (work_day 10)
    let other = numbers 900
    do! IO.puts $"{Mutex.with_lock (ref seen) (\slot -> slot[0] ())} {other.length}"
    0
```

### C. 見えない関数値が、捕捉した関数に借用を渡す

次のプログラムの `go` は、引数を取りません。残す関数は、`later` を呼ぶときに渡し、`go` が捕捉します。このプログラムも、どの経路でも `900 20` を表示します。

```text
record Job { go: unit -> unit }

def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

def zero :: unit -> i64 = \() -> 0

// `price` の借用を持つ関数を `seen` の中に残す
def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \seen price ->
    Mutex.with_lock seen (\slot -> Array.write 0 (\() -> deref price) slot)

// `go` は、捕捉した `use` に、自分のローカル変数 `page` の借用を渡す
def later :: own (ref i64 -> unit) -> Job = \use -> Job { go: \() -> { let page = numbers 10; use (ref page[0]) } }

def main :: unit -> i32 = \() ->
    let seen = Mutex.create [zero]
    let rseen = ref seen
    let job = later (\price -> keep rseen price)
    job.go ()
    let other = numbers 900
    do! IO.puts $"{Mutex.with_lock (ref seen) (\slot -> slot[0] ())} {other.length}"
    0
```

期待する結果は A と同じで、`later (\price -> …)` の `E1013` です。`job.go ()` の検査に見えるのは、`job` が持つ借用だけです。`go` が `use` を呼ぶことも、`use` が値を残すことも、`go` を作る所でしか分かりません。
`go` を作る式（`E::Closure`）の検査は、捕捉した値の借用を関数値に持たせるだけで、本体が捕捉した関数をどう呼ぶかを調べません。A と B の直し方は、見えない関数値に渡す引数を調べるので、この形は拒否されません。

名前付き関数だけで書いても起きます。次のプログラムでは、`hold rseen` の引数は参照（`ref [i64]`）、`feed` の `use` の引数は値（`[i64]`）です。型検査は、`callback_adapter` で、受け取った配列を参照で `hold rseen` に渡す関数を作ります。
その関数が戻ると、受け取った配列は解放されますが、`seen` に残った関数は、その配列を指したままです。このプログラムも `900 20` を表示します。

```text
def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

def zero :: unit -> i64 = \() -> 0

// `prices[0]` の借用を持つ関数を `seen` の中に残す
def hold :: ref Mutex<[unit -> i64]> -> ref [i64] -> unit = \seen prices ->
    Mutex.with_lock seen (\slot -> Array.write 0 (\() -> prices[0]) slot)

// 新しい配列を `use` に渡す
def feed :: ([i64] -> unit) -> i64 -> unit = \use first -> use (numbers first)

def main :: unit -> i32 = \() ->
    let seen = Mutex.create [zero]
    let rseen = ref seen
    feed (hold rseen) 10
    let other = numbers 900
    do! IO.puts $"{Mutex.with_lock rseen (\slot -> slot[0] ())} {other.length}"
    0
```

捕捉した関数が貸す側のときも起きます。次のプログラムでは、`each` が渡す借用を、`last` が自分のローカル変数 `seen` に残します。どの経路でも `900` を表示します。`last` のローカル変数に残ることを調べるには、GD23 の修正も要ります。

```text
record Job { go: unit -> i64 }

def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

def zero :: unit -> i64 = \() -> 0

// `price` の借用を持つ関数を `seen` の中に残す
def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \seen price ->
    Mutex.with_lock seen (\slot -> Array.write 0 (\() -> deref price) slot)

// `each` が渡す借用を、自分のローカル変数 `seen` に残す
def last :: ((ref i64 -> unit) -> unit) -> i64 = \each ->
    let seen = Mutex.create [zero]
    let rseen = ref seen
    each (\price -> keep rseen price)
    let other = numbers 900
    Mutex.with_lock rseen (\slot -> slot[0] ()) + 0 * other[0]

// `go` は、捕捉した `each` を `last` に渡す
def later :: own ((ref i64 -> unit) -> unit) -> Job = \each -> Job { go: \() -> last each }

def main :: unit -> i32 = \() ->
    let job = later (\use -> { let page = numbers 10; use (ref page[0]) })
    do! IO.puts $"{job.go ()}"
    0
```

### 同じ原因のほかの形

本体が見えない関数値は、レコードのフィールドのほかにもあります。次のプログラムは、名前付き関数を `let mut` に束縛しただけで、`900 20` を表示します。`let open_it = open_page` にすると、正しく `E1013` になります。
この形では、書き込み先（`seen` のスライス）も、見えない関数値が引数で受け取って `store` に渡します。

```text
def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

def put :: ref i64 -> ref mut [ref i64..] -> unit = \price out -> Array.write 0 price out
def open_page :: ref mut [ref i64..] -> (ref i64 -> ref mut [ref i64..] -> unit) -> unit = \out use ->
    let page = numbers 10
    use (ref page[0]) out

def main :: unit -> i32 = \() ->
    let zero = 0i64
    let mut seen = [ref zero]
    let store = put
    let mut open_it = open_page
    open_it (ref mut seen[0..]) store
    let other = numbers 900
    do! IO.puts $"{deref seen[0]} {other.length}"
    0
```

次のプログラムの `run` は、残す関数・書き込み先・貸す関数を、すべて引数で受け取ります。`run` 自身は何も貸さず、何も残しません。このプログラムも `900 20` を表示します。

```text
record Runner { run: (ref i64 -> ref mut [ref i64..] -> unit) -> ref mut [ref i64..] -> ((ref i64 -> ref mut [ref i64..] -> unit) -> ref mut [ref i64..] -> unit) -> unit }

def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

def put :: ref i64 -> ref mut [ref i64..] -> unit = \price out -> Array.write 0 price out

// `lend` に、`use` と書き込み先を渡す
def runner :: unit -> Runner = \() -> Runner { run: \use out lend -> lend use out }

def main :: unit -> i32 = \() ->
    let zero = 0i64
    let mut seen = [ref zero]
    let r = runner ()
    r.run put (ref mut seen[0..]) (\use out -> { let page = numbers 10; use (ref page[0]) out })
    let other = numbers 900
    do! IO.puts $"{deref seen[0]} {other.length}"
    0
```

ここまでの形は、AddressSanitizer を付けて `-O0` と `-O3` でビルドすると、どれも `heap-use-after-free` になります。wasm32 の `-O0` と `-O3` では 900 を返します。ただし、ロックの中身を貸す 2 つの形は、wasm32 ではトラップします（ロックの中で、`keep` が別のロックを取るため）。

### 見つけ方

A は、`apply_opaque` のコメントにある規則を読み、規則にない場合を探して見つけました。
その後、関数値が関数値を呼ぶプログラムを、ラムダ 4 個まで Lean 4 で列挙しました（18,666 個）。今の規則が受理する誤ったプログラムのうち、見えない関数値が原因のものは、ラムダ 3 個で 234 個、4 個で 2,900 個です。実際のコンパイラの判定は、比べた 4,342 個すべてで一致しました。
A と B だけを直した規則で同じ列挙をやり直すと、ラムダ 3 個の誤ったプログラム 1,008 個のうち、14 個が受理されたままでした。C と、すべてを引数で受け取る `run` の形は、その 14 個と、関数の渡し方を変えたプログラムから見つけました。
反例の核だけを取り出したモデルと、直した規則の証明は、[GD22-appendix-model.md](GD22-appendix-model.md) にあります。

## 進め方

A と B は、モジュールにあるすべての関数値の事実を先に調べ、型ごとの集合にしてから使います。環境へ書き込む関数値の型の集合（`CallFacts::sink_types`、`may_be_sink`）と同じ方法です。C は、関数値を作る所で、本体の事実を使って調べます。

1. **自分の値を貸す関数値の型を集める**。`sink_flags`（`src/ownership/call_facts.rs` の 1969 行から）で、高階の事実に `Source::local`・`overwritten`・`dying` の引数がある関数値の型を `lend_types` に、`Source::locked` の引数がある関数値の型を `lock_types` に入れます。
   - 対象は、ラムダ、部分適用、値として使った名前付き関数と、`Mutex.with_lock`・`RwMutex.with_read`・`RwMutex.with_write`・`Cond.wait_with` の部分適用です。
   - そうした関数値を捕捉した関数値の型も入れます（`HolderReach`、2329〜2341 行と同じ）。
2. **A: 見えない関数値が、渡した関数を呼ぶと仮定する**。新しい `unseen_calls` を作り、`apply_opaque` の最後（`local_only` が偽のとき）で呼びます。
   - 対象の関数は、引数そのものと、引数のレコード・タプルのフィールド、`Maybe` などのペイロードの中の関数です。場所が分かるものは、`apply_higher_once` に、高階の事実の `path` と同じ形で渡します（深さは `HIGHER_ORDER_PATH` まで）。配列の要素やセルの中の関数は、型だけで判断します。
   - 関数ごとに、`apply_higher_once` を、仮の引数で 1 回適用します。関数値の型が `lend_types` にあれば、借用を持ちうる仮の引数を `local` に、`lock_types` にあれば `locked` にします。型が分からない関数値では、集合が空でなければ、そうします。
   - 書き込み先になりうる仮の引数（`Arg::target`）には、ほかの引数と関数値の環境の借用を持たせます。見えない関数値は、受け取った書き込み先をそのまま渡せるためです。これがないと、`let mut open_it` のプログラムが残ります。
   - 仮の引数の `local` は、`apply_opaque` の `E1013` の検査で、ほかのどの値よりも内側の本体のものとして扱います（GD23 の `level` の最大値を使います）。
   - 入れ子は 2 段までにします。仮の引数の関数も本体が見えないので、それより深く調べても、新しい書き込みは見つかりません【推定】。
3. **B: 渡した関数が受け取る値を、値を残す関数か、呼び出し元の書き込み先と仮定する**。型が `sink_types` にある関数の仮の引数と、呼び出し元の借用を持たせた書き込み先の仮の引数に、最も外側の本体に残るという印（GD23 の `keeps` を 0 にしたもの）を付けます。
   - `keeps` が 0 の値へ、`local` か `locked` の借用を書き込むか、渡すと、`E1013` になります。
   - 貸す側の型の集合が空でも、この印の付いた仮の引数があれば調べます。`run` のプログラムは、`run` が何も貸さなくても、渡したラムダが貸すためです。
   - `Arg` に別の印を足す方法は、使いません。渡した関数が、受け取った関数をさらに別の関数へ渡すと、`record_higher` がその印を記録しないので、見落とします（試して確かめました）。
4. **C: 関数値を作る所で、捕捉した関数の呼び出しを調べる**。新しい `bound_calls` を作り、`E::Closure` の検査と、名前付き関数の部分適用の検査（`call_stores`）で呼びます。
   - 本体の高階の事実のうち、呼ばれる関数が捕捉した値（部分適用では、渡した引数）のものを選びます。その引数に `local`・`overwritten`・`dying`・`locked`・`keeps` のものがあるか、書き込みが届きうる型で、ほかの捕捉した値か、セルか排他参照の引数から来たものがあれば、捕捉した値を実際の引数にして、`apply_facts_once` と同じ置き換えをします。
   - 関数値自身の引数は、仮の引数にします。セルと排他参照は、`keeps` を 0 にします。関数の引数は、本体が見えない関数として調べては **いけません**。その関数が値を残すかどうかは、関数値を呼ぶ所で調べます。試したところ、残す関数と同じ型のコールバックを `work_day 10` のアダプターに渡すだけの、正しいプログラム（受け入れ条件の最後）が拒否されました。
   - 参照の先の中身だけを残す関数を拒否しないように、GB17 の、中身がどこから来たかの記録を使います。`\x -> w (ref x)` のアダプターで、`w` が `x` の複製だけを残すなら、`x` への参照が無効になっても、誤りではないからです。そのチケットがまだ入っていなければ、10 の印で代用できます。
     この区別を入れずに試すと、`tests/rc.rs` の、`Arc` のセルに関数を入れる `writer` を別の関数へ渡す正しいプログラムが、`E1013` になりました。
   - エラーの位置は、関数値を作る式です。捕捉した値が、囲む関数の引数なら、囲む関数の事実（`record_higher`）に入り、その関数を呼ぶ所の `E1013` になります。C の 1 つ目と 3 つ目のプログラムが、これに当たります。
5. A と B のエラーの位置は、見えない関数値の呼び出しです。`store_local_borrow_through_reference` の文は、本体が見えないので関数の名前を出せません。「the function value passes it a borrow of a local value of its own」のように書き、受け取った値を所有する値に複製してから残すよう help で勧めます。
6. 使わない案と理由です。
   - 型ごとの集合を作らず、見えない関数値がいつも自分の値を貸すと仮定する案は、使いません。自分の値を貸す関数値がないモジュールでも、`rows.each (\row -> …)` のような呼び出しで行を残すプログラムが拒否されます。
   - A だけ、または A と B だけを直す案は、使いません。残りの形が受理されます。
   - 部分適用のアダプターの中だけを見えるようにする案は、名前付き関数だけのプログラムだけを直します。レコードの形が残るので、足してもよいですが、1〜4 の代わりにはなりません。
7. 回帰テストを `tests/mutable_slices.rs` に足します。`rejects_at` で A・B・C・「同じ原因のほかの形」のプログラムの位置を、`accepts_in_both` で受け入れ条件の正しいプログラムを確かめます。
8. `docs/language/03-types-and-memory.md` の「関数の結果が持つ借用」の、本体が見えない関数値の規則に、次の 2 つを書き足します。`docs/architecture/04-ownership-and-lowering.md` の A31 の説明にも、`lend_types`・`lock_types` と、関数値を作る所の検査を足し、`node scripts/gen-docs.mjs` を実行します。
   - 自分の局所値かロックの中身の借用を渡しうる関数値の型では、渡した関数がその借用を残すと `E1013`
   - 関数値の本体が、捕捉した関数に自分の局所値かロックの中身の借用を渡し、その関数が借用を残すと、関数値を作る位置で `E1013`

   `tsuzuri-docs` では、ライフタイムのページ（`ownership/lifetimes.md`）の「保守的解析の境界条件」の表の、`ref mut` や共有セルへの書き込みの行に同じ規則を足します。
9. GD21・GD23・GD24 は、同じ関数を変えます。B の `sink_types` は GD24 を、`level` と `keeps` は GD23 を直すとそろうので、このチケットを最後に入れます。先に入れたチケットの回帰テストが通ることも確かめます。
10. 上の修正を、GD20・GD21・GD23・GD24 の修正と一緒にソースの複製に当てて、次のことを確かめました。
    - 受け入れ条件の誤ったプログラムはどれも、条件に書いた位置のエラーになり、正しいプログラムは受理されます。このチケットの修正だけを有効にしても、`last each` のプログラムを除いて、結果は同じです。
    - 4 で使う、中身がどこから来たかの記録は、「参照だけが本体のローカル変数のもので、中身は引数から来た」という印で代用しました。
    - 「見つけ方」の列挙をやり直すと、5 つの修正を合わせた規則は、ラムダ 3 個までの誤ったプログラム 1,126 個と、4 個のものから取り出した 459 個を、すべて拒否します。
    - `examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` 303 個で、判定も診断も変わりません。`tests/` のソースから取り出したプログラム 1,348 個でも、判定は変わりません。診断が変わるのは 1 個だけで、原因は GD20 の修正です。
    - `cargo test --test suite_ownership` の 487 個のテストが通ります（5 つを合わせた修正での結果です。1 つずつでは実行していません）。
    - `tests/fixtures/` と `examples/` の 5 個のプログラムで、`tsuzuri check` が実行する命令数の増加は 1% 未満です。

## 受け入れ条件

- [x] A の `Main.tz` の `tsuzuri check` が、18 行 5 列（`h.with_page …`）の `E1013`（`store_local_borrow_through_reference`）で失敗する。引数のレコードの中の関数を渡すプログラムが、19 行 5 列（`h.with_page …`）の同じ `E1013` で失敗する。
- [x] ロックの中身を貸すプログラムが、19 行 5 列（1 つ目の `s.edit …`）の `E1013`（`mutex_result_retains_borrow`）で失敗する。
- [x] B の `Main.tz` が 17 行 5 列（`d.open_day …`）、`open_day (ref seen) (work_day 10)` のプログラムが 14 行 5 列の `E1013` で失敗する。B のラムダがロックの中身を貸す形は、19 行 5 列（`d.open_day …`）の `E1013`（`mutex_result_retains_borrow`）で失敗する。
- [x] C の 1 つ目のプログラムが 17 行 15 列（`later …`）、`feed (hold rseen) 10` のプログラムが 15 行 10 列（`hold rseen` の位置）の `E1013` で失敗する。`last each` のプログラムは、GD23 の修正と合わせて、23 行 15 列（`later …`）の `E1013` で失敗する。
- [x] `let mut open_it` のプログラムが 13 行 5 列（`open_it …`）、`r.run …` のプログラムが 14 行 5 列の `E1013` で失敗する。
- [x] 次の 4 つの正しいプログラムは、今と同じように受理され、`-O0` と `-O3` で、順に `10`・`10 20`・`20`・`10 5` を表示する。1 つ目は、借用を残さずに値を足す。2 つ目は、自分の値を貸す関数値がないモジュールで、呼び出し元の値の借用を残す。3 つ目は、捕捉した関数が値を足すだけで借用を残さない。4 つ目は、残す関数と同じ型のコールバックが、部分適用のアダプターを通して、値を足すだけの関数として渡る。

```text
record Host { with_page: (ref i64 -> unit) -> unit }

def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

def host :: i64 -> Host = \first -> Host { with_page: \use -> { let page = numbers first; use (ref page[0]) } }

def main :: unit -> i32 = \() ->
    let sum = Mutex.create [0i64]
    let rsum = ref sum
    let h = host 10
    h.with_page (\price -> Mutex.with_lock rsum (\slot -> Array.write 0 (slot[0] + deref price) slot))
    do! IO.puts $"{Mutex.with_lock rsum (\slot -> slot[0])}"
    0
```

```text
record Rows { each: (ref i64 -> unit) -> unit }

def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

def zero :: unit -> i64 = \() -> 0

def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \seen price ->
    Mutex.with_lock seen (\slot -> Array.write 0 (\() -> deref price) slot)

// `each` は、呼び出し元の配列の要素だけを `use` に貸す
def rows_of :: ref [i64] -> Rows = \prices -> Rows { each: \use -> use (ref prices[0]) }

def main :: unit -> i32 = \() ->
    let prices = numbers 10
    let seen = Mutex.create [zero]
    let rseen = ref seen
    let rows = rows_of (ref prices)
    rows.each (\price -> keep rseen price)
    let other = numbers 900
    do! IO.puts $"{Mutex.with_lock (ref seen) (\slot -> slot[0] ())} {other.length}"
    0
```

```text
record Job { go: unit -> unit }

def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

// `go` は、捕捉した `use` に、自分のローカル変数 `page` の借用を渡す
def later :: own (ref i64 -> unit) -> Job = \use -> Job { go: \() -> { let page = numbers 10; use (ref page[0]) } }

def main :: unit -> i32 = \() ->
    let sum = Mutex.create [0i64]
    let rsum = ref sum
    let job = later (\price -> Mutex.with_lock rsum (\slot -> Array.write 0 (slot[0] + deref price) slot))
    job.go ()
    job.go ()
    do! IO.puts $"{Mutex.with_lock rsum (\slot -> slot[0])}"
    0
```

```text
def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

def zero :: unit -> i64 = \() -> 0

// `price` の借用を持つ関数を `seen` の中に残す
def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \seen price ->
    Mutex.with_lock seen (\slot -> Array.write 0 (\() -> deref price) slot)

// 借用を残す関数を使う、関係のない関数
def note :: ref Mutex<[unit -> i64]> -> ref [i64] -> unit = \seen prices -> { let use = \(price: ref i64) -> keep seen price; use (ref prices[0]) }

def work_day :: i64 -> (ref i64 -> unit) -> unit = \first later -> { let page = numbers first; later (ref page[0]) }

// 借用を残さずに値を足す
def total :: ((ref i64 -> unit) -> unit) -> i64 = \each ->
    let sum = Mutex.create [0i64]
    let rsum = ref sum
    each (\price -> Mutex.with_lock rsum (\slot -> Array.write 0 (slot[0] + deref price) slot))
    Mutex.with_lock rsum (\slot -> slot[0])

def main :: unit -> i32 = \() ->
    let prices = numbers 5
    let seen = Mutex.create [zero]
    note (ref seen) (ref prices)
    do! IO.puts $"{total (work_day 10)} {Mutex.with_lock (ref seen) (\slot -> slot[0] ())}"
    0
```

- [ ] `examples/`・`benchmarks/`・`tests/fixtures/` のすべての `Main.tz` で、`tsuzuri check` の終了コードと診断が修正の前後で変わらない。（Phase 2 統合時に確認）
- [ ] `cargo nextest run --locked --test suite_ownership` が通る。（T1 で `mutable_slices` 27 件・`rc::` 115 件通過。全件は Phase 2 統合時に確認）

## 対象外

- 本体が見える関数が、ほかの関数の引数を通して借用を貸す誤り。GD23 で直す。
- 型ごとの集合が粗いために拒否される正しいプログラム（自分の値を貸す関数値と、呼び出し元の値を貸す関数値の型が同じで、同じモジュールにあるとき）。環境へ書き込む関数値と同じ制限として残す。
  「見つけ方」の列挙では、5 つの修正を合わせると、ラムダ 3 個までの正しい 612 個のうち、61 個が新しく拒否されます（今はすべて受理します）。

## 実装と検証（2026-12-25）

- 実装:
  - `src/ownership.rs`: `Checker` に `unseen_depth: usize`、`Source`・`Arg` に `contents_from_outer: bool` を追加。
  - `src/ownership/call_facts.rs`:
    - `CallFacts`・`JointFacts`・`SinkFlags` に `lend_types`・`lock_types` を追加し、`joint_facts` の不動点と予算超過処理・`HolderReach::close` に接続。
    - `sink_flags`（および `flag_sites`）で、ラムダ・部分適用・値として使った名前付き関数（`!is_callee`）・ロック組み込み関数（`MutexWith` / `RwMutexWithRead` / `RwMutexWithWrite` / `CondWaitWith`）の部分適用から `lend_types`（`local || overwritten || dying`）と `lock_types`（`locked`）を収集。
  - `src/ownership/checker_body.rs`:
    - `store_key` の `flags` ビット 13 に `contents_from_outer` を追加。
    - `callee_borrow_stored` で `callee` が `None` のときの表記を `"the function value"` に変更。
    - `keeps_local` で `argument.keeps.is_some()` を保持（`c_last` のような `bound_calls` 経由の `keeps` 伝播）。
    - `record_higher` で `contents_from_outer`（不変仮引数への共有借用かつ中身が局所 loan を持たない）を記録し、`apply_facts_once` の `stores.stores`・`stores.hidden` では `part == Part::Value || !source.contents_from_outer` のみ `E1013` 化（GB17 未着のため手順 10 の代替印を使用）。
    - `apply_facts_once` の高階呼び出し適用を `apply_higher_call` へ抽出し、`E::Closure` と部分適用（`call_stores`・`pipe_stores`）で `bound_calls` を呼び出し（C）。
    - `apply_opaque` 末尾（`!local_only && self.unseen_depth < 2`）で `unseen_calls` を呼び出し、引数内（レコード・タプル・共用体ペイロード内を含む）の関数値へ `lend_types`・`lock_types`・`sink_types`・他引数の書き込み先に応じた仮引数を適用（A/B）。`callee_ty` と `param_ty` の外側 `Type::Reference` を剥がしてから `owned_suffix` を判定。
  - `docs/language/03-types-and-memory.md`: 「関数の結果が持つ借用」に `lend_types`・`lock_types` と関数値生成位置の検査を追記。
  - `docs/architecture/04-ownership-and-lowering.md`: A31 の `apply_opaque` 記述に `unseen_calls`・`bound_calls`・`lend_types`・`lock_types`・`contents_from_outer` を追記。
  - `tests/mutable_slices.rs`: `gd22_unseen_function_values_and_bound_calls_reject_escaping_borrows` を追加（拒否 11 件（`c_feed` は Edition 2027/2028、他 10 件は 2026/2027/2028）・受理 4 件）。
- 検証（T0/T1）:
  - `cargo fmt --all -- --check`: 成功
  - `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 成功
  - `node scripts/slot.mjs -- cargo test --locked --test suite_ownership -- mutable_slices rc::`: `142 passed; 0 failed`（1 回目の `rc::` 115 件全通過 + `c_feed` 版修正後の `mutable_slices` 27 件全通過）
  - `./target/debug/tsuzuri run -O0 / -O3` で受け入れ条件の正しいプログラム 4 件を実行: それぞれ `10` / `10 20` / `20` / `10 5`
- 備考:
  - `tsuzuri-docs` 更新対象: `ownership/lifetimes.md`（「保守的解析の境界条件」の表の `ref mut` や共有セル書き込みの行）に `lend_types`・`lock_types` と関数値生成位置の `E1013` 規則を追記予定。
  - 統合時の全ワークスペース検証（`suite_ownership` 全件・`examples/`/`benchmarks/`/`tests/fixtures/` 比較・`gen-docs.mjs`）は Phase 2 統合時に実施。
- 変更ファイル: `src/ownership.rs`, `src/ownership/call_facts.rs`, `src/ownership/checker_body.rs`, `docs/language/03-types-and-memory.md`, `docs/architecture/04-ownership-and-lowering.md`, `tests/mutable_slices.rs`, `_features/_completed/GD22-unseen-function-value-lends-its-own-value.md`, `_features/_completed/GD22-appendix-model.md`。
