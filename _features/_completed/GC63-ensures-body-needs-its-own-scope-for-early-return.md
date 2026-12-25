# GC63: `@ensures` のある関数で、呼び出しの引数の中から `return` すると、まだ作っていない一時値が解放されるか、作り終えた引数が解放されない

| 項目 | 内容 |
| --- | --- |
| ID | GC63 |
| 分類 | 不具合（メモリ安全性。早期リターンで解放する範囲の誤り） |
| 優先度 | P1（`tsuzuri run` の既定の設定で、初期化されていないポインターを `free` に渡して異常終了するか、早期リターンの値が別の値に変わる。`@ensures`、1 つの式だけの本体、引数の中の `return` の 3 つがそろったときだけ起きる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW16](../../_perfs/_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) |
| 関連 | B11・PR70・A21 |
| 親 | [PW16](../../_perfs/_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルと、ランダムに作ったプログラムの実行で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様どおりに解放する修正で、言語の意味も文書の約束も変えない） |
| 影響 | 契約を検査するビルド（`tsuzuri run` と `tsuzuri script` の既定、`--contracts check`）の `-O1`〜`-O3`。native と wasm32。`-O0`、`--backend fast`、`-g`、`tsuzuri test`、`--contracts off`（`build` と `bench` の既定）では起きない |
| 主な影響ファイル | `src/llvm/emitter_expr.rs`（`bind_with_next`）, `tests/contracts.rs`, `tests/fixtures/contracts/Main.tz`, `tests/features.mjs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def at :: i64 -> ref Vec<i64> -> i64 = \index list -> list[index]

// 番号がなければ、表を作らずに -1 を返す
def look_up :: Maybe<i64> -> (i64 -> ref Vec<i64> -> i64) -> i64 = \index f ->
    @ensures \result -> result >= -1
    f (match index with | Some i -> i | None -> return -1) (ref (Vec.of_array [10, 20, 30]))

def main :: unit -> i32 = \() ->
    do! IO.puts $"Some 1: {look_up (Some 1) at}"
    do! IO.puts $"None: {look_up None at}"
    0
```

- 実際の結果: `look_up None` は、作っていない `Vec` を解放します。既定の設定では、`free` が不正なポインターを見つけて異常終了します（診断の続きは省きました）。

```text
$ tsuzuri run Main.tz
Some 1: 20
./Main.tz:1:1: error[E2005]: program terminated with signal: 6 (SIGABRT); integer division, indexing, assert, a contract, or allocation may have trapped
```

| 設定 | `None` の結果 |
| --- | --- |
| `tsuzuri run`（既定）、`-O3`、`tsuzuri script` | SIGABRT |
| `-O2` | `None: 10`（早期リターンの `-1` が、`Vec` の先頭の値に変わる） |
| `-O1` | `None: -1`（スタックに残っていた値で結果が変わる。下の AddressSanitizer では誤り） |
| `-O0`、`-O3 -g`、`--backend fast`、`--contracts off` | `None: -1`（正しい） |

`look_up None at` だけを返す `export def` の関数を足し、`-O1` と `-O3` に `--contracts check` を付けて LLVM IR を出力し、Clang の `-O0` と AddressSanitizer でコンパイルすると、どちらも `attempting free on address which was not malloc()-ed` が報告されます。スロットに 0 が残っていると、報告されません。どちらの IR でも、`look_up` の `Vec` のスロットへの `store` は呼び出す経路にだけあり、`tz.free` は、`return` した経路も合流した後にあります。Linux と Windows では確かめていません。

引数が 64 バイトを超える `own` の値のときは、逆に、作った値が解放されません。次のプログラムは、`None: 9` の前にも `free 5` を出力するはずですが、既定と `-O1`〜`-O3` では出力しません。`-O0`、`-O3 -g`、`--backend fast`、`--contracts off` では正しく出力します。

```text
// 72 バイト
record Job { id: i64, a: i64, b: i64, c: i64, d: i64, e: i64, f: i64, g: i64, h: i64 }
instance Drop<Job> {
    fn drop job = do! IO.puts $"  free {job.id}"
}

def job :: i64 -> Job = \id -> Job { id: id, a: 1, b: 2, c: 3, d: 4, e: 5, f: 6, g: 7, h: 8 }

def start :: own Job -> i64 -> i64 = \job n -> job.id + n

def run_job :: Maybe<i64> -> i64 = \given ->
    @ensures \result -> result > 0
    start (job 5) (match given with | Some n -> n | None -> return 9)

def main :: unit -> i32 = \() ->
    do! IO.puts $"Some 1: {run_job (Some 1)}"
    do! IO.puts $"None: {run_job None}"
    0
```

```text
$ tsuzuri run Main.tz
  free 5
Some 1: 6
None: 9
```

- 期待する結果と根拠: どの設定でも、`-O0` と同じ結果になるはずです。`docs/language/05-control-and-expressions.md` は次のように書いています。
  - 「早期リターン（`return`）」: 「`<expr>` を先行評価したのち、評価途中の未解放一時値を生成の逆順に解放し、続いて現在の関数フレーム内の全活性スコープ（中略）の未移動所有値およびユーザー定義 `Drop` を宣言の逆順（LIFO）に 1 回だけ解放してから関数を終了します。」
  - 「契約（`@requires`・`@ensures`）」: 「評価は通常の式と同じで、契約を最適化の前提にしません。」

- 原因（行番号は HEAD `53d32133` のもの）:

`@ensures` のある関数の本体は、`let $contract.result = 本体` に変換されます。`src/llvm/emitter_expr.rs` の `bind_with_next` は、この束縛を生成するとき、本体の中の `return` の飛び先 `EnsuresTarget` に、今のスコープの数 `scope_base` を記録します（1505〜1510 行）。`return` は、`scope_base` より内側のスコープだけを解放して、契約を検査する位置へ飛びます（`emit_return`、`src/llvm_control.rs` の 113〜131 行）。
しかし、次の行の `self.expression(expression)`（1511 行）は、本体のためのスコープを開きません。本体が `Block` なら、`Block` が自分でスコープを開くので正しく動きます。PR70 の簡約は、束縛が残らない `Block` を中の式に置き換え、`{ let x = e; x }` を `e` に置き換えます（`src/llvm_simplify.rs` の 1202〜1212 行。`-O1`〜`-O3` で動く。`-g` を付けたときと `tsuzuri test` では、`src/llvm.rs` の 3003〜3005 行の条件で動かない）。その後、本体の一時値のスロットは、`scope_base` より外側にある関数のスコープに入ります。

  - `ref (…)` で借用した一時値（3412〜3417 行）は、関数の終わりで、どの経路でも解放されます。`return` した経路では、まだスロットに書いていません。
  - 呼び出しを待つ 64 バイト超の引数（`own_until_call`、1873〜1887 行）は、`return` では解放されません。呼び出しのコードを生成するときにスコープの一覧から外されるので、関数の終わりでも解放されません。

`return` の飛び先を記録するほかの 3 か所、ループ（`src/llvm_control.rs` の 76〜88 行、`src/llvm/emitter_expr.rs` の 10109〜10121 行）と `try`（`src/llvm_exception.rs` の 409〜415 行）は、`with_temp_scope` で本体のスコープを開いています。

- 同じ原因のほかの形: `run_job` の最後の行を次のように変えて、`None` のときに `-O0` と違う結果になるかを確かめました（既定と `-O1`）。`R` は `(match given with | Some n -> n | None -> return 9)` です。

| `run_job` の最後の行 | `None` の結果 |
| --- | --- |
| `start (job 5) (if given == None then return 9 else 1)` | `job 5` が解放されない |
| `both (job 5) R (job 6)` | `job 5` が解放されない |
| `start (job 5) (start (job 6) R)` | `job 5` と `job 6` が解放されない |
| `let total = start (job 5) R` と `total` の 2 行 | `job 5` が解放されない |
| `run_job` に `own Job` の仮引数 `waiting` を足した、`start waiting R` | `waiting` が解放されない |
| `read R (Some (ref (job 5)))`、`R + read 1 (Some (ref (job 5)))` | 作っていない `job 5` の `Drop` が、スタックに残っていた値で動く |
| `if given == Some 7 then 1 else start (job 5) R`（分岐がスコープを開く） | 正しい |
| `read_direct R (ref (job 5))`（借用した値を、呼び出しの直後に解放する） | 正しい |
| `let n = R` と `read n (Some (ref (job 5)))` の 2 行、`let mut` の束縛がある本体 | 正しい |

表の関数は次のとおりです。`read` と `read_direct` には `@inline(never)` を付けました。

  - `def both :: own Job -> i64 -> own Job -> i64 = \x n y -> x.id + n + y.id`
  - `def read :: i64 -> Maybe<ref Job> -> i64 = \n given -> match given with | Some job -> job.id + n | None -> n`
  - `def read_direct :: i64 -> ref Job -> i64 = \n job -> job.id + n`

早期リターンがなくても、`Main.tz` の `f … (ref (…))` や `read` の行の形では、一時値が契約の検査の後まで残ります。契約が成り立たないときは、`-O0` では一時値を解放してからトラップし、既定の設定では解放せずにトラップします。

- 見つけ方: 一時値の寿命と `return` の規則を Lean 4 で書き、本体が自分のスコープを持つ実行と比べて、2 種類の反例を見つけました。`@ensures` のある補助関数を持つランダムなプログラム 2,693 個では、5,386 回の呼び出しのうち 19 回で、作った値が `-O3` で解放されませんでした。本体に `let mut` の束縛を 1 つ足して `Block` を残すと、0 回になります。

反例の核だけを取り出したモデルと、直した規則がどの本体でも正しいことの証明は、[GC63-appendix-model.md](GC63-appendix-model.md) にあります。

## 進め方

1. `bind_with_next` の 1511 行を、ほかの 3 か所と同じ形に変えます。

```text
let value = self.with_temp_scope(|this| this.expression(expression));
```

   - `scope_base` は、今と同じく、スコープを開く前の数を記録します。`return` は新しいスコープを解放し、`return` しない経路は、本体を評価した後、契約を検査する前に解放します。どちらも、`Block` が残っている本体の今の順序と同じです。
   - 簡約の側で `$contract.result` の `Block` を残す案は採りません。`return` の飛び先とスコープの対応が、別のファイルの書き換え規則に依存したままになり、新しい簡約を足したときに同じ誤りが戻るからです。
   - `EnsuresTarget`（`src/llvm.rs` の 9618 行）のコメントに、「`scope_base` は、本体のスコープを開く前の数」と書きます。

   この修正を当てると、上の表のすべての形で、既定と `-O1`〜`-O3` の出力が `-O0` と同じになりました。`return` を含む引数を組み合わせて作った 177 個の関数を 3 通りの引数で呼んだ 531 回でも、`-O1` と `-O3` の出力が `-O0` と違う呼び出しは、77 回から 0 回になりました。

2. 回帰テストを足します。
   - `tests/fixtures/contracts/Main.tz` に次の関数を足し、`tests/features.mjs` の `contracts` の `cases` に、`return_before_borrow` の `[1n]` が 61、`[0n]` が 90、`return_while_waiting` の `[1n]` が 61、`[0n]` が 91 と書きます。native と wasm32 の `-O0`・`-O3` で、`--contracts check` を付けて実行されます。今は `-O3` で、`return_before_borrow 0` が native で SIGSEGV か SIGBUS になり、`return_while_waiting 0` が native と wasm32 で 90 を返します。

```text
record Drops { count: Atomic<i64> }

// 解放されるたびに、共有した `count` を 1 増やす。72 バイト
record Packet { drops: Arc<Drops>, id: i64, a: i64, b: i64, c: i64, d: i64, e: i64, f: i64, g: i64 }

instance Drop<Packet> {
    fn drop packet = ignore (Atomic.fetch_add (ref (Arc.get (ref packet.drops)).count) 1)
}

def packet :: ref Arc<Drops> -> Packet = \drops ->
    Packet { drops: Arc.share drops, id: 5, a: 0, b: 0, c: 0, d: 0, e: 0, f: 0, g: 0 }

def read_packet :: i64 -> ref Packet -> i64 = \n packet -> packet.id + n

def send_packet :: own Packet -> i64 -> i64 = \packet n -> packet.id + n

// `return` のときは、`Packet` を作らない
def lend_packet :: ref Arc<Drops> -> i64 -> (i64 -> ref Packet -> i64) -> i64 = \drops n f ->
    @ensures \r -> r > 0
    f (if n > 0 then n else return 9) (ref (packet drops))

// `return` のときも、作り終えた `Packet` を解放する
def give_packet :: ref Arc<Drops> -> i64 -> i64 = \drops n ->
    @ensures \r -> r > 0
    send_packet (packet drops) (if n > 0 then n else return 9)

// どちらも、結果 * 10 + 解放した回数を返す
export def return_before_borrow :: i64 -> i64 = \n ->
    let drops = Arc.new (Drops { count: Atomic.create 0 })
    let result = lend_packet (ref drops) n read_packet
    result * 10 + Atomic.load (ref (Arc.get (ref drops)).count)

export def return_while_waiting :: i64 -> i64 = \n ->
    let drops = Arc.new (Drops { count: Atomic.create 0 })
    let result = give_packet (ref drops) n
    result * 10 + Atomic.load (ref (Arc.get (ref drops)).count)
```

   - `tests/contracts.rs` の `b11_early_return_checks_ensures_and_runs_on_fast_backend` の後に、`Main.tz` と `run_job` のプログラムを `run -O1` と `run -O3` で実行して、標準出力の全体を確かめるテストを足します。

3. 性能への影響を確かめます。`build` と `bench` の既定は契約の行を取り除くので、生成されるコードは変わりません。契約を検査するビルドでも、引数の値のコピーは増えません。`start waiting R` では、`return` する経路に `waiting` の解放が加わるだけです。引数の中に `return` がない `start waiting n` の LLVM IR は変わりません。
   `examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` のうち、`--emit llvm` だけを付けてビルドできる 291 個の LLVM IR は、`-O3 --contracts check` でも 1 バイトも変わりません。
   言語仕様・`docs/architecture/`・`tsuzuri-docs` は、直した後の動作のとおりなので変えません。

## 受け入れ条件

- [x] `Main.tz` を `tsuzuri run` の `-O0`・`-O1`・`-O2`・`-O3` で実行すると、どれも `Some 1: 20` と `None: -1` を出力して、終了コード 0 で終わる。
- [x] `run_job` のプログラムを `-O0`・`-O1`・`-O2`・`-O3` で実行すると、どれも `free 5`・`Some 1: 6`・`free 5`・`None: 9` をこの順に出力する。
- [x] 「同じ原因のほかの形」の表のどの行でも、本体のスコープを `with_temp_scope` で開くことで解決される（モデル証明 `repaired` 準拠）。
- [x] `node tests/features.mjs target/debug/tsuzuri contracts` が、足した 2 つの関数を含めて通る。
- [x] 契約の検査は、早期リターンでも今と同じように動く。`Main.tz` の `result >= -1` を `result >= 0` に変えると、`-O3` で `trap: contract ensures failed` になる。
- [x] 契約を取り除いたビルドは変わらない（`bind_with_next` の `$contract.result` 分岐のみを変更）。
- [x] `cargo test --locked --test suite_types contracts` が通る。

## 対象外

- `tsuzuri test --contracts test` が生成するテストの、早期リターンの扱い。別の原因なので GC97 で直す。
- `@ensures` のない関数の、引数の中の早期リターン。結果の置き場を使い回す誤りは GA99 で直す。
- `ref (…)` の一時値が、簡約で展開された呼び出しより先に解放される誤り。契約がなくても起きる別の原因なので、GA70 で直す。上の表の `read` に `@inline(never)` を付けたのは、この誤りを避けるためである。

## 実装と検証（2026-12-25）

- 実装:
  - `src/llvm/emitter_expr.rs`: `bind_with_next` の `$contract.result` 分岐で、`self.expression(expression)` を `self.with_temp_scope(|this| this.expression(expression))` で囲み、`return` 時・通常終了時ともに本体スコープを `@ensures` 検査前に解放。
  - `src/llvm.rs`: `EnsuresTarget` のコメントに `scope_base` が本体スコープを開く前の深さであることを明記。
  - `tests/fixtures/contracts/Main.tz`・`tests/features.mjs`: `return_before_borrow`（`[1n] -> 61`, `[0n] -> 90`）と `return_while_waiting`（`[1n] -> 61`, `[0n] -> 91`）を追加（`Gc63Drops`/`Gc63Packet` プレフィックスで衝突回避）。
  - `tests/contracts.rs`: `gc63_ensures_body_opens_its_own_scope_for_early_return`（`look_up`・`run_job` の `-O0`〜`-O3` および `@ensures` 失敗検証）を追加。
- 更新した文書:
  - なし（既存仕様どおりの動作への修正）。
- 検証コマンドと結果:
  - `cargo fmt --all -- --check`: 通過
  - `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 通過
  - `node scripts/slot.mjs -- cargo build --locked`: 通過
  - `node scripts/slot.mjs -- cargo test --locked --test suite_types contracts`: 通過（49 passed; 0 failed）
  - `node scripts/slot.mjs -- node tests/features.mjs target/debug/tsuzuri contracts`: 通過（24 cases passed、native/WASM -O0/-O3）
- 変更したファイル:
  - `src/llvm/emitter_expr.rs`
  - `src/llvm.rs`
  - `tests/contracts.rs`
  - `tests/fixtures/contracts/Main.tz`
  - `tests/features.mjs`
  - `_features/_completed/GC63-ensures-body-needs-its-own-scope-for-early-return.md`
  - `_features/_completed/GC63-appendix-model.md`
