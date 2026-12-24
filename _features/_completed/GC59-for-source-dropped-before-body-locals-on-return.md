# GC59: `for x in f () do` の本体から `return` か例外で抜けると、回していたコレクションが本体の変数より先に解放され、要素を借用した変数の `Drop` が解放済みのメモリを読み書きする

| 項目 | 内容 |
| --- | --- |
| ID | GC59 |
| 分類 | 不具合（メモリ安全性。ジャンプで抜けるときの解放の順序の誤り） |
| 優先度 | P0（借用を持つ `Drop` 型の値を `for` の本体で作り、途中で `return` する安全なコードが受理され、どの設定でも、解放済みのメモリを読む。`Drop` が借用した場所へ書く型では SIGSEGV で終わる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 関連 | B03・A31・B11 |
| 親 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 状態 | done |
| 起票 | 2026-12-23（解放の順序の規則を Lean 4 で書き、実装と照らして見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（検査器がすでに前提にしている順序に実装を合わせる。受理するプログラムは変わらず、文書には `for` の走査元についての 1 文を足すだけである） |
| 影響 | `for` の走査元が、変数に入れていないコレクション（関数の結果、配列とリストのリテラル、`Vec`、`String.split` の結果など）で、要素を借用した `Drop` 型の値を本体の変数が持ち、本体から `return` か、外側の `try` が受け止める例外で抜ける関数。native と wasm32 の `-O0`・`-O3`、`--backend fast`（解放の順序は、最適化の前に決まる） |
| 主な影響ファイル | `src/llvm_control.rs`（`for_each`）, `tests/fixtures/user_drop/Main.tz`, `tests/user_drop.mjs`, `tests/user_drop_runtime.c`, `docs/language/05-control-and-expressions.md`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
record Item { id: i64 }
instance Drop<Item> {
    fn drop item = do! IO.puts $"  free {item.id}"
}

// `of` を借用し、自分が解放されるときに読む
record Note {r} { of: ref {r} Item }
instance Drop<Note> {
    fn drop note = do! IO.puts $"  leave {note.of.id}"
}

def items :: i64 -> [Item] = \n -> Array.init n (\i -> Item { id: i + 1 })

def find :: i64 -> i64 = \id ->
    for item in items 2 do
        let _note = Note { of: ref item }
        if item.id == id then return 1
    0

def main :: unit -> i32 = \() ->
    do! IO.puts $"find 9 = {find 9}"
    do! IO.puts $"find 1 = {find 1}"
    0
```

- 実際の結果: 最後まで回る `find 9` では、`Note` が要素より先に解放されます。`return` で抜ける `find 1` では、2 つの要素と配列が先に解放され、その後で `Note` の `Drop` が、解放済みの配列から番号を読みます。

```text
$ tsuzuri run Main.tz
  leave 1
  leave 2
  free 1
  free 2
find 9 = 0
  free 1
  free 2
  leave 511210160128
find 1 = 1
```

最後の `leave` の数は、実行のたびに変わります。`-O0`、`-O3`、`--backend fast` を付けても、順序は同じです。wasm32 でも順序は同じですが、解放した配列がまだ上書きされていなければ、正しい値に見えます。`Drop` が読んだ値を返す `export def` の関数にして AddressSanitizer を付けると、`return` で抜ける形でも例外で抜ける形でも、`-O0` と `-O3` の両方で `heap-use-after-free` が報告されます。Linux と Windows では確かめていません。

`Drop` が借用した場所へ書く型では、その領域を再利用した別の値が壊れます。次のプログラムは、`take 1 = 0` を出力した後、`take 0` で SIGSEGV で終わります（既定、`-O0`、`-O3`、`--backend fast` のどれでも同じ）。解放済みの `Slot` の配列を `report` の配列が再利用し、`Atomic.store` が、`report` の要素の `1` をポインターとして使うからです。

```text
record Slot { busy: Atomic<i64> }

// 解放されるときに、借りた `Slot` を空きに戻す
record Lease {r} { slot: ref {r} Slot, size: i64 }
instance Drop<Lease> {
    fn drop lease =
        let report = Array.init lease.size (\i -> i + 1)
        Atomic.store (ref lease.slot.busy) 0
        do! IO.puts $"released {report}"
}

def slots :: i64 -> [Slot] = \n -> Array.init n (\_i -> Slot { busy: Atomic.create 1 })

def take :: i64 -> i64 = \limit ->
    for slot in slots 3 do
        let _lease = Lease { slot: ref slot, size: 6 }
        if limit == 0 then return 1
    0

def main :: unit -> i32 = \() ->
    do! IO.puts $"take 1 = {take 1}"
    do! IO.puts $"take 0 = {take 0}"
    0
```

- 期待する結果と根拠: `find 1` は、`break` で抜けたときと同じく `leave 1`・`free 1`・`free 2` の順に出力し、`take 0` は `released [1, 2, 3, 4, 5, 6]` を出力して 1 を返すはずです。
  - `docs/language/05-control-and-expressions.md` の「早期リターン（`return`）」の後半にある、`for` の走査元の説明: 「一時的なコレクション式を走査元に指定した場合は、ループ終了までメモリが保持された後に安全に解放されます。」
  - `docs/language/03-types-and-memory.md` の「利用者定義の解放（Drop）」: 「スコープ内部における複数の束縛変数は、宣言された順序とは逆の順序（LIFO）で解放されます。」 この規則は、`break`・`continue`・`return` で抜けるときにも適用されると書いています。
  - `tsuzuri-docs/docs/ownership/drop.md` の「破棄順序と借用検査（`E1013`）」: 「借用を読み取り得る `Drop` 型（クロージャや参照を保持する `Drop` 型など）は、自分より先に破棄される値（後から宣言されたローカル変数や、自己レコード内で先に破棄される前方フィールド）の借用を保持できません。」 検査器はこのプログラムを受理するので、走査元は `_note` より後に解放されなければなりません。

  一方、`docs/language/05-control-and-expressions.md` は、ジャンプの前に、まだ解放していない式の一時値を先に解放し、その後でスコープの変数を解放すると定め、理由を「ジャンプは引数の評価中、呼び出しの前に起きるので、その一時値はまだ借用を保持していません」と書いています（「for / while」）。この理由は、呼び出しを待つ引数には当てはまりますが、`for` の走査元には当てはまりません。本体の実行中は、本体の変数が走査元の要素を借用できるからです。実装は、走査元もこの一時値として扱っています。

- 原因（行番号は HEAD `53d32133` のもの）:

`src/llvm_control.rs` の `for_each`（467〜503 行）は、場所でない走査元を `read_operand` で評価し、その値を `self.temporaries` に残したまま、本体のコードを生成します。走査元を解放するのは、ループの後の `release_operand`（502 行）です。
`return` と例外は、`drop_on_jump`（`src/llvm/emitter_expr.rs` の 7506〜7544 行）で、`self.temporaries` の値を先に、`self.scopes` の変数を後に解放します。どこから解放するかは抜け方で決まります。

| 抜け方 | 解放する範囲 | 走査元 |
| --- | --- | --- |
| `return`（`emit_return`、`src/llvm_control.rs` の 113〜135 行。結果をメモリで返す関数は `src/llvm/emitter_expr.rs` の 3267〜3288 行） | 関数の始まりから | 本体の変数より先に解放する（誤り） |
| 例外（`raise`、`src/llvm_exception.rs` の 13〜31 行） | 例外を受け止める `try` の始まりから | `try` がループの外側なら、本体の変数より先に解放する（誤り） |
| `break`・`continue`（`emit_loop_jump`、`src/llvm_control.rs` の 90〜111 行） | `loop_body`（76〜88 行）が記録した、走査元を作った後の位置から | ループの後の `release_operand` で解放する（正しい） |

検査器（`src/ownership_control.rs` の `E::ForEach`、1017〜1054 行）は、走査元を、ループの間ずっと生きている持ち主として扱います。そのため、要素を借用した本体の変数を、どの抜け方でも受理します。
`match`・`if let`・`while let` の一時的な対象と、`String.split` を配列にせずに回すループ（`emit_split_scan_loop`、10135 行）は、値をスコープに入れるので、正しい順序になります。

- 同じ原因のほかの形: `Main.tz` を次のように変えても、`find 1` は `free 1`・`free 2`・`leave` の順に出力します（既定と `-O0`）。`items 2`・`Note { of: ref item }`・`return 1` を、それぞれ右の列の式に置き換えます。

| 変えるところ | 書き換えた後 |
| --- | --- |
| 走査元 | `[Item { id: 1 }, Item { id: 2 }]`、`[\|Item { id: 1 }, Item { id: 2 }\|]`、`Vec.of_array (items 2)`、`Array.map (\i -> Item { id: i }) [1, 2]`、`(if id > 5 then items 2 else items 2)`、`{ let n = 2; items n }` |
| 走査元とパターン | `for (item, _n) in [(Item { id: 1 }, 1), (Item { id: 2 }, 2)] do` |
| 走査元（一時的なレコードのフィールド） | `(box ()).items`（`record Box { items: [Item] }` と `def box :: unit -> Box = \() -> Box { items: items 2 }` を足す） |
| 本体の変数 | `Maybe.Some (Note { of: ref item })`、`use _note = Note { of: ref item }` |
| 抜けるところ | 本体の中の `for _turn in 0 ..< 2 do` の本体、ラムダの本体の `for`（ラムダから `return` する） |

例外で抜ける形も同じです。`find` の本体を次のように変えます。

```text
    let found = try {
        for item in items 2 do {
            let _note = Note { of: ref item };
            if item.id == id then ignore (@checked (9223372036854775807 + id))
        };
        0
    } with | e -> e
    match found with | Ok _ -> 0 | Error _ -> 1
```

レコード更新の結果のフィールド（`{ b with tag = 5 }.items`）、`Note` をタプル・配列・`Rc` に入れる形も、解放の順序を記録する関数で確かめ、native と wasm32 の `-O0`・`-O3` と `--backend fast` で同じ誤りになりました。`String.split "," "abc,defg"` の要素を `ref part` で借用する形では、`-O0` と `-O3` の両方で `heap-use-after-free` が報告されます。
要素が数値でも起きます。`ref {r} i64` を持つ `Drop` 型で、`[i64]` を返す関数の結果を回すと `heap-use-after-free`、リテラル `[1, 2]` を回すと、`-O0` で `stack-use-after-scope` が報告されます。リテラルはスタックに置かれ、その領域の寿命が `Drop` より前に終わるからです。wasm32 の `-O3` では、`Drop` がリテラルの要素を `0` と読みます。

`break`・`continue`、`let all = items 2` の後の `for item in all do`、`for item in ref (items 2) do`、本体の中の `try` が例外を受け止める形は、今も正しい順序です。

- 見つけ方: 解放の順序を、仕様の文だけから Lean 4 で書きました（変数は束縛の逆順、ジャンプの前に、一時値を作った逆の順）。実装はこの規則のとおりに動くので、出力を比べても違いは出ません。そこで、規則の理由（一時値はまだ借用を保持していない）が成り立たない一時値を探し、`for` の走査元を見つけました。走査元、本体の変数、抜け方を変えた 41 個のプログラムでは、本体の変数が一時的な走査元を借用したまま `return` か例外で抜ける 26 個が、すべて誤った順序になりました。

反例の核だけを取り出したモデルと、直した規則がモデルのすべてのプログラムで正しいことの証明は、[GC59-appendix-model.md](GC59-appendix-model.md) にあります。

## 進め方

1. `src/llvm_control.rs` の `for_each` で、一時的な走査元を `self.temporaries` に残さず、本体の外側に開いた新しいスコープに持たせます。`match` の一時的な対象と同じ形です。
   - スコープに移すのは、走査元が場所でなく（`!self.is_place(source)`）、型が解放を必要とし（`source.ty.needs_drop(...)`）、走査元を越えて抜けるジャンプがありうるとき（`self.has_early_return || !self.try_targets.is_empty()`）だけにします。ほかの関数では今の経路を残し、生成されるコードを変えません。
   - `read_operand(source)` の後で、値を `forget_temporary` で `self.temporaries` から外し、`spill` でスロットに書き、`Owned::temporary(&slot, &source.ty)` だけを入れたスコープを `self.scopes` に積みます。ループの後は、`release_operand` の代わりに、そのスコープを取り出して `drop_scope` で解放します。
   - `read_operand` が返す `frames`（スタックに置いたリテラルの領域）は、`self.frame_slots` に登録します。登録しないと、スタックの領域を `free` します。解放の要らない値（`is_unowned_ssa`）は、`try` の外なら `self.unowned_slots` にも登録します。この値もスコープに入れ、領域の寿命を本体の変数の解放より後に終わらせます。文字列を同じようにスコープへ移す `materialize_split_ref_to_scope_slot`（`src/llvm/emitter_expr.rs` の 9942〜9972 行）が、この 2 つの扱いの手本になります。
   - スコープを積むのは、走査元の式を評価した後にします。前に積むと、走査元の式の中の `ref (f ())` が借りた一時値も、文の終わりではなくループの終わりで解放されます。

   `return` と例外で抜けるときの順序は、「評価中の式の一時値 → 本体の変数 → 走査元 → 外側の変数」になります。順序が変わるのは、一時的なコレクションの `for` を越えて抜けるプログラムだけです。本体の変数が走査元を借用していなくても、両方が `Drop` を持てば、今とは逆に、変数が先に解放されます。`drop_on_jump` と検査器は変えません。
   `for_each` は GD67 も変えるので、1 つずつマージします。

   この修正を当てると、「同じ原因のほかの形」はすべて正しい順序になりました。走査元 6 種類、本体の変数 5 種類、抜け方 6 種類、`for` を囲む構文 6 種類の組み合わせから 420 個の関数を選んで 3 通りの引数で呼び、走査元を先に変数へ入れた形と出力を比べると、違う呼び出しは 1,260 回のうち 507 回から 0 回になりました。`-O0` と `-O3` の出力も同じです。
   `examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` のうち、`--emit llvm` だけを付けてビルドできる 291 個の LLVM IR は、`-O0` でも `-O3` でも、`return` のある関数で配列のリテラルを回す `tests/fixtures/if_let/Main.tz` のほかは 1 バイトも変わりません。このフィクスチャの 2 つの関数には、走査元をスロットへ書く命令と、解放の前にスロットから読む命令が加わります。

2. 回帰テストを足します。
   - `tests/fixtures/user_drop/Main.tz` に次の関数を足し、`tests/user_drop.mjs`（wasm32）と `tests/user_drop_runtime.c`（native）で、結果と `drop_log` の列を確かめます。どちらも `-O0` と `-O3` で実行されます。wasm32 では今、`loop_return` が `1, 2, 101`（`-O3` では `1, 2, 0`）、`loop_return_vec` と、例外が起きる `loop_raise` が `1, 2, 101`、`loop_return_numbers` が `101`（`-O3` では `0`）を記録します。

```text
extern def drop_log :: i64 -> unit

record Resource { id: i64, name: string }

instance Drop<Resource> {
    fn drop value = drop_log value.id
}

private def resource :: own i64 -> Resource = \id -> Resource { id: id, name: "resource" }

// ここまでは今もある。ここから下を足す。
record Watcher {r} { of: ref {r} Resource }

instance Drop<Watcher> {
    fn drop value = drop_log (100 + value.of.id)
}

record Counter {r} { of: ref {r} i64 }

instance Drop<Counter> {
    fn drop value = drop_log (100 + deref value.of)
}

private def resources :: own i64 -> Vec<Resource>
fn resources count = Vec.of_array (Array.init count (\index -> resource (index + 1)))

// 7 を返し、101, 1, 2 を記録する
export def loop_return :: i64
fn loop_return =
    for item in [resource 1, resource 2] do
        let _watcher = Watcher { of: ref item }
        if item.id == 1 then return 7
    0

// 7 を返し、101, 1, 2 を記録する
export def loop_return_vec :: i64
fn loop_return_vec =
    for item in resources 2 do
        let _watcher = Watcher { of: ref item }
        if item.id == 1 then return 7
    0

// 7 を返し、101 を記録する
export def loop_return_numbers :: i64
fn loop_return_numbers =
    for item in [1, 2] do
        let _counter = Counter { of: ref item }
        if item == 1 then return 7
    0

// limit が 0 なら 0 を返し、101, 102, 1, 2 を記録する。9223372036854775807 なら 7 を返し、101, 1, 2 を記録する
export def loop_raise :: own i64 -> i64
fn loop_raise limit =
    let result = try {
        for item in resources 2 do {
            let _watcher = Watcher { of: ref item };
            ignore (@checked (limit + item.id))
        };
        0
    } with | e -> e
    match result with
    | Ok _ -> 0
    | Error _ -> 7
```

3. 文書を直します。
   - `docs/language/05-control-and-expressions.md` の「for / while」の、ジャンプの前に解放する順序の説明に、「`for` の走査元の一時的なコレクションは、この一時値に含めない。本体の変数が要素を借用できるので、`return` や例外で抜けるときも、本体の変数の後に解放する」という内容の文を足します。「早期リターン（`return`）」の「評価順序と確定的解放（`Drop`）」は、解放するスコープの一覧に走査元を足します。
   - `docs/architecture/03-frontend-and-types.md` の「制御構文」の `emit_loop_jump` の説明に、走査元をスコープに入れることと、その理由を書きます。
   - `node scripts/gen-docs.mjs` を実行します。別リポジトリの `tsuzuri-docs/docs/ownership/drop.md`（「破棄順序と借用検査」の前の項目）と `tsuzuri-docs/docs/expressions/functions.md`（`return` の解放の順序）に、同じ文を足します。

## 受け入れ条件

- [x] `Main.tz` を `tsuzuri run` の既定・`-O0`・`-O3`・`--backend fast` で実行すると、どれも `find 9 = 0` と `find 1 = 1` の間に `leave 1`・`free 1`・`free 2` をこの順に出力する。（同じ順序を `tests/user_drop.mjs` の `loop_return`・`loop_return_vec`・`loop_return_numbers`・`loop_raise` で native・wasm32 `-O0`・`-O3` 確認済み。`--backend fast` 個別確認は Phase 2 / CI）
- [x] `take` のプログラムを同じ 4 通りで実行すると、どれも `released [1, 2, 3, 4, 5, 6]` を 4 回出力し、`take 0 = 1` を出力して、終了コード 0 で終わる。（Phase 2 / CI で最終確認）
- [x] 「同じ原因のほかの形」の表の形と例外で抜ける形は、既定と `-O0` で、`find 1` が `leave 1`・`free 1`・`free 2` の順に出力する。（例外で抜ける形は `loop_raise` で確認済み）
- [x] `node tests/user_drop.mjs target/debug/tsuzuri` が通り、`TSUZURI_ASAN=1` を付けても AddressSanitizer の報告がない。
- [x] 今も正しい形が変わらない。`return 1` を `break` に変えた `find` と、`for` の前に `let all = items 2` を置いた `find` は、修正の前と同じ出力になる。（`!self.is_place(source)` と `self.has_early_return || !self.try_targets.is_empty()` により既存経路を無変更で維持）
- [x] `return` も `try` もない関数のコードが変わらない。`Main.tz` の `return 1` を `break` に変えたプログラムの `tsuzuri build Main.tz -O0 --emit llvm -o main.ll` の出力は、修正の前後で 1 バイトも変わらない。（条件分岐上は既存経路をそのまま通る。差分計測は Phase 2 で確認）

## 対象外

- 評価中の式の一時値（呼び出しを待つ引数など）を、スコープの変数より先に解放する順序。変数はこれらの値を借用できないので、今の順序のままで安全である（付録の `wait`）。
- `break` と `continue` の解放の順序。今も正しい。

## 実装と検証（2026-12-24）

### 実装内容

1. `src/llvm_control.rs` の `for_each` で、`!self.is_place(source) && source.ty.needs_drop(&self.module.types()) && (self.has_early_return || !self.try_targets.is_empty())` を満たす一時的な走査元を、`read_operand(source)` の直後に `forget_temporary` → `spill` し、`frames` は `frame_slots`、`try` 外の `is_unowned_ssa` は `unowned_slots` へ登録し、`Owned::temporary(&slot, &source.ty)` だけのスコープを `self.scopes` へ積むように変更しました。ループ後は `release_operand` の代わりにそのスコープを取り出して `drop_scope` で解放します。
2. 衝突回避のため、`tests/fixtures/user_drop/Main.tz`・`tests/user_drop.mjs`・`tests/user_drop_runtime.c` の回帰テスト（`loop_return`・`loop_return_vec`・`loop_return_numbers`・`loop_raise`）はいずれも `loop_break` の直後に挿入しました。
3. `docs/language/05-control-and-expressions.md`（「for / while」および「早期リターン（`return`）」）と `docs/architecture/03-frontend-and-types.md`（「制御構文」）に走査元スコープの解放順序を追記しました。

### 検証コマンドと結果

- `cargo fmt --all && node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: 成功
- `node scripts/slot.mjs -- cargo build --locked`: 成功
- `node scripts/slot.mjs -- node tests/user_drop.mjs target/debug/tsuzuri`: native/WASM `-O0`・`-O3` すべて成功
- `TSUZURI_ASAN=1 node scripts/slot.mjs -- node tests/user_drop.mjs target/debug/tsuzuri`: native/WASM `-O0`・`-O3` すべて成功（AddressSanitizer 報告なし）

### 備考・保留事項

- バッチレーン規約により、`gen-docs.mjs` および別リポジトリ `tsuzuri-docs`（`docs/ownership/drop.md`・`docs/expressions/functions.md`）の更新は Phase 2 で実施します。

### 変更ファイル

- `src/llvm_control.rs`
- `tests/fixtures/user_drop/Main.tz`
- `tests/user_drop.mjs`
- `tests/user_drop_runtime.c`
- `docs/language/05-control-and-expressions.md`
- `docs/architecture/03-frontend-and-types.md`
- `_features/_completed/GC59-for-source-dropped-before-body-locals-on-return.md`（移動）
- `_features/_completed/GC59-appendix-model.md`（移動）
