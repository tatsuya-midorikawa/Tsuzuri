# GD13: 引数の途中で `return` などで抜けると、`Some (ref (値))` のように貸した一時値が、先に作った `own` の引数より後に解放され、仕様の「作った逆の順」と違う

| 項目 | 内容 |
| --- | --- |
| ID | GD13 |
| 分類 | 不具合（仕様と実装の不一致。ジャンプのときの解放の順） |
| 優先度 | P3（利用者の `Drop` 2 つの順だけが違う。二重解放も解放の漏れもなく、すべての設定で同じ順になる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW28](../_perfs/PW28-wave28-p3-specification-reference-explain-and-guide-alignment.md) |
| 関連 | A48・B11・GB91・GA83 |
| 親 | [PW28](../_perfs/PW28-wave28-p3-specification-reference-explain-and-guide-alignment.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。今の解放の順を仕様に書く。生成するコードは変わらない |
| 影響 | `own` の引数を評価した後で、別の引数の中の `ref (値)` を貸し、その後の引数が `return`・`break`・`try` が受け止める例外で抜ける文。native の既定・`-O0`・`-O3`・`--backend fast` で同じ |
| 主な影響ファイル | `docs/language/05-control-and-expressions.md`, `docs/language/03-types-and-memory.md`, `docs/architecture/04-ownership-and-lowering.md`, `tests/fixtures/drop_plan/Main.tz`, `tests/drop_plan.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
record Guard { name: string }
instance Drop<Guard> { fn drop guard = do! IO.puts $"release {guard.name}" }

@inline(never)
def acquire :: own string -> Guard = \name -> Guard { name }

@inline(never)
def size :: Maybe<ref Guard> -> i64 = \held -> match held with | Some guard -> guard.name.length | None -> 0

@inline(never)
def store :: own Guard -> i64 -> i64 -> i64 = \file length value -> file.name.length + length + value

@inline(never)
def store2 :: own Guard -> own Guard -> i64 -> i64 = \file lock value -> file.name.length + lock.name.length + value

@inline(never)
def borrowed :: Maybe<i64> -> i64 = \given ->
    let n = store (acquire "file") (size (Some (ref (acquire "lock")))) (match given with | Some v -> v | None -> return -1)
    n + 1

@inline(never)
def owned :: Maybe<i64> -> i64 = \given ->
    let n = store2 (acquire "file") (acquire "lock") (match given with | Some v -> v | None -> return -1)
    n + 1

def main :: unit -> i32 = \() ->
    do! IO.puts "borrowed"
    let a = borrowed None
    do! IO.puts "owned"
    let b = owned None
    do! IO.puts $"{a} {b}"
    0
```

- 実際の結果: `borrowed` は、先に作った `file` を先に解放します。

```text
$ tsuzuri run Main.tz
borrowed
release file
release lock
owned
release lock
release file
-1 -1
```

- 期待する結果と根拠: `docs/language/05-control-and-expressions.md` の次の文では、`borrowed` も `release lock`、`release file` の順になります。
  - 「for / while」: 「順序は、まだ解放していない式の一時値（評価を終えた引数など）を作った逆の順に解放し、次に抜けるスコープの変数を内側から束縛の逆順に解放します」
  - 「早期リターン（`return`）」: 「評価途中の未解放一時値を生成の逆順に解放し、続いて現在の関数フレーム内の全活性スコープ（中略）の未移動所有値およびユーザー定義 `Drop` を宣言の逆順（LIFO）に 1 回だけ解放してから関数を終了します」

  `ref (acquire "lock")` の値は、`docs/language/03-types-and-memory.md` の「Ownership / Borrowing」が「匿名一時スロット」と呼ぶ、文の終わりまで残る一時値です。それをスコープの変数として扱うとは、どこにも書かれていません。
- 原因（行番号は HEAD `53d32133` のもの）: `src/llvm/emitter_expr.rs` の `drop_on_jump`（7506〜7544 行）は、式の一時値と、呼び出しを待つ `own` の引数（`staged`）を作った逆の順に解放し、その後で、スコープに登録されたスロットを解放します。`ref (値)` のスロットは、`Borrow` の枝（3412〜3417 行）がスコープに登録するので、作った時点に関わらず、いつも 2 番目の組に入ります。
- ただし、仕様の文のとおりの順にすると、メモリ安全性が壊れます。貸した一時値は、その後に束縛した変数が参照を持てるからです。次の `user` は `lock` への参照を持ち、`Drop` の中で読みます。

```text
record Guard { name: string }
instance Drop<Guard> { fn drop guard = do! IO.puts $"  release {guard.name}" }
record User {r} { guard: ref {r} Guard }
instance Drop<User> { fn drop user = do! IO.puts $"  user of {user.guard.name}" }

@inline(never)
def acquire :: own string -> Guard = \name ->
    do! IO.puts $"  acquire {name}"
    Guard { name: name }

@inline(never)
def look :: Maybe<ref Guard> -> Maybe<ref Guard> = \held -> held

@inline(never)
def store :: own Guard -> i64 -> i64 = \file value -> file.name.length + value

@inline(never)
def nested :: i64 -> i64 = \k ->
    store (acquire "file") (match look (Some (ref (acquire "lock"))) with
        | Some guard ->
            let user = User { guard: guard }
            if k == 0 then return -1
            user.guard.name.length
        | None -> 0)

def main :: Array<string> -> i32 = \args ->
    do! IO.puts $"{nested args.length}"
    do! IO.puts $"{nested (args.length + 1)}"
    0
```

  `return` で抜ける 1 回目の呼び出しは、`release file`、`user of lock`、`release lock` の順です。「一時値が先、変数が後」とすると、`user` の `Drop` が、解放した後の `lock` を読みます。今の順は安全です。`file` には名前がないので、`user` も `lock` も `file` への参照を持てません。
- 同じ原因のほかの形: `break` で抜けるときと、`@checked` の例外を `try` が受け止めるときも、`release file`、`release lock` の順です。`store (acquire "file") (ref (acquire "lock")) (…)` のように、`ref (値)` を呼び出しの引数に直接書く形は、式の一時値になるので、仕様のとおり `release lock` が先です。
- 見つけ方: 一時値・`own` の引数・`return` を組み合わせた式を Lean 4 で列挙し、仕様の順と生成の順を比べました。節が 1〜3 個の式に違いはなく、4 個で 2 件、5 個で 24 件が違いました。原因は上のプログラムと `drop_on_jump` だけで説明できるので、付録はありません。

## 進め方

1. D1 の既定案では、実装を変えずに仕様を直します。
   - 「for / while」の文の後に、次の内容を足す: 「明示の `ref` が貸す一時値（文の終わりまで残る匿名一時スロット）のうち、呼び出しの引数に直接書いたもの以外は、その文のスコープの変数と同じ組に入ります。まだ解放していないほかの一時値の後に、変数と合わせて作った逆の順に解放されます。後から束縛した変数が、その一時値への参照を持てるからです。」
   - 「早期リターン（`return`）」の順の文と、「Ownership / Borrowing」の匿名一時スロットの段落から、この文を参照する。
   - `docs/architecture/04-ownership-and-lowering.md` の `ref <rvalue>`（A48）の説明に、`drop_on_jump` では待っている引数の後になることを書き、`node scripts/gen-docs.mjs` を実行する。`tsuzuri-docs/docs/ownership/drop.md` の「関数呼び出しが借用した一時値」の項目にも書く。
2. `tests/fixtures/drop_plan/Main.tz` に、`borrowed`・`owned`・`nested` の解放の順を固定する `test` を足します。このファイルは、解放した順を数として記録し、期待する値と比べています（345 行の `test "early returns"` など）。`tests/drop_plan.rs` の 240 行にあるテストの数（`11 passed`）も直します。
3. GB91 と GA83 も同じ章の解放の順を直すので、1 つずつマージします。GA83 は、`ref (値)` を直接書いた引数のうち、どれが呼び出しの一時値になり、どれが匿名一時スロットを使うかを仕様に書きます（引数が 2 個以上の関数値の呼び出しなどは、直接書いても匿名一時スロットです）。GA83 が先に入ったときは、手順 1 の「呼び出しの引数に直接書いたもの以外」を、GA83 の区別に合わせて書きます。

## 決定事項

- **D1**（既定案）: 今の順を仕様に書く。生成するコードは変わらない。
- 代案: `borrowed` を `lock`、`file` の順にする。`drop_on_jump` で 2 つの組を混ぜ、`own` の引数を、それより後に作ったスロットと変数の後に解放する。`nested` は `user`、`lock`、`file` の順になり安全だが、「一時値が先、変数が後」という今の文と合わなくなるので、この案でも仕様の変更が要る。

## 受け入れ条件

- [ ] 仕様の 3 か所と設計文書に D1 の内容があり、`node scripts/gen-docs.mjs --check` が通る。
- [ ] 再現プログラムの出力が、既定・`-O0`・`-O3`・`--backend fast` で「実際の結果」と同じになる。
- [ ] `nested` のプログラムの 1 回目の呼び出しが、`-O0` と `-O3` で `release file`、`user of lock`、`release lock` の順になる。
- [ ] `cargo nextest run --locked --test suite_codegen drop_plan::` が通る。

## 対象外

- 正常に終わったときの順。`owned` の形の仮引数の順も変えない。
- ヒープに置くリテラルを途中で抜けたときの要素の順（GB91 の C）。
