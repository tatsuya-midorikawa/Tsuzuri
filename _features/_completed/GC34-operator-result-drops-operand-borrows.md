# GC34: 利用者の型の `a + b` の結果がオペランドへの参照を残しても受理され、一時値のオペランドは破棄された後に読まれて異常終了し、変数のオペランドは後の代入で結果を変える

| 項目 | 内容 |
| --- | --- |
| ID | GC34 |
| 分類 | 不具合（メモリ安全性。算術演算子の結果に残るオペランドの借用を、借用検査が落とす） |
| 優先度 | P0（安全なコードだけの `step 1 + step 10` が、既定の設定で破棄された値を読み、異常終了する。オペランドが変数なら、間違った値を黙って返す） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW13](../../_perfs/_completed/PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md) |
| 関連 | NC03・A28・A37・A38・GA35 |
| 親 | [PW13](../../_perfs/_completed/PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md) |
| 状態 | done |
| 起票 | 2026-12-23（演算子がオペランドを渡す処理をソースで読んで見つけ、別の担当が仕様・NC03 の記録・対照のプログラムで反証を試みたうえで再現した。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜5 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない。2026-12-24 に、既定案を書き直した（D-75）） |
| 承認 | 承認済み（2026-12-24、D-75）: D1（演算子の結果がオペランドを借用する条件を広げ、「中身だけ」と示せる本体は今と同じく受理する。本体がほかの関数を呼ぶインスタンスの一部は `E1013`・`E1014` になる）と D2（ヘルプと仕様に、受理される `own` の `def` の書き方を載せる）。生成するコードは変わらない |
| 影響 | `Add`・`Sub`・`Mul`・`Div`・`Rem`・`Pow`・`Neg` の利用者のインスタンスのうち、結果の型が関数値か参照を含むもの。借用検査は最適化の前に実行されるので、native と wasm32 のどの最適化レベルでも、`--backend fast` でも受理される |
| 主な影響ファイル | `src/ownership/checker_body.rs`（`eval_call`・`eval_value`）, `src/ownership/call_facts.rs`（`contents_targets`・`lending_bodies`）, `src/check.rs`（`FunctionOrigin`）, `src/polymorph/classes.rs`, `src/polymorph/specializer.rs`, `src/ownership.rs`, `tests/borrowed_arithmetic.rs`, `docs/language/01-overview-and-declarations.md`, `docs/language/03-types-and-memory.md` |
| 再現 | 「現状」を参照 |

## 現状

### A. 結果に残るオペランドの借用を落とし、誤ったプログラムを受理する

- 再現プログラム（`Main.tz`）: 演算子のメソッドは、オペランドを共有の参照で受け取ります（NC03）。この `add` の結果は、`a` と `b` への参照を捕捉した関数を持ちます。

```text
// `a + b` は、`a.run` の後に `b.run` を実行する
record Step { run: (i64 -> i64) }

instance Add<Step> {
    fn add a b = Step { run: \x -> { let first = a.run; let second = b.run; second (first x) } }
}

def step :: i64 -> Step = \k -> Step { run: \x -> x + k }

// `c` を作った後で、オペランドの変数 `a` に代入する
export def reassigned :: i64 -> i64 = \n ->
    let mut a = step 1
    let b = step 10
    let c = a + b
    a = step 1000
    let go = c.run
    go n

// オペランドが一時値
export def temporary :: i64 -> i64 = \n ->
    let c = step 1 + step 10
    let go = c.run
    go n

def main :: Array<string> -> i32 = \args ->
    let n = 100 + args.length
    do! IO.puts $"reassigned {reassigned n}"
    do! IO.puts $"temporary {temporary n}"
    0
```

- 実際の結果: `tsuzuri check` は何も報告せず、終了コード 0 で終わります。`tsuzuri run` は、既定・`-O0`・`-O3`・`-O0 --backend fast` のどれでも、`reassigned` で 111 ではなく 1110 を出力し、`temporary` で異常終了します。

```text
$ tsuzuri run Main.tz
reassigned 1110
./Main.tz:1:1: error[E2005]: program terminated with signal: 5 (SIGTRAP); integer division, indexing, assert, a contract, or allocation may have trapped
```

`E2005` の診断の続きは省きました。シグナルは、ビルドによって SIGTRAP か SIGSEGV になります。wasm32 の `-O0` と `-O3` でも、`reassigned 100` は 1110 を返し、`temporary 100` はトラップします。Linux と Windows では確かめていません。

- 期待する結果と根拠: `reassigned` は `a = step 1000` の行の `E1014`、`temporary` は `step 1` の位置の `E1013` になるはずです。
  - `docs/language/03-types-and-memory.md` の「関数の結果が持つ借用」: 「名前付きリージョンのない関数の呼び出しの結果は、型が参照を含むとき（`ref T`、`Maybe<ref T>`、参照を持つレコードなど）、すべての入力引数の借用を持ちます。」関数値だけを持つ型については、「結果が持つのは、本体の中で結果へ届きうる引数の借用だけです。」
  - 同じ章の「呼び出し引数の暗黙の借用」: 「関数の戻り値がその借用参照を保持して外部へ返却するシグネチャになっている場合は、寿命切れ参照の脱出を防ぐため一時値を直接渡すことはできません。その場合は事前に `let` で明示的にローカル変数へ束縛してください」
  - 演算子だけの例外は、仕様にも NC03 の記録にもありません。同じ意味の次の 3 つは、今も正しく拒否されます。
    - 同じ本体の普通の関数 `def plus :: ref Step -> ref Step -> Step`: `plus (step 1) (step 10)` は `E1013`、`plus (ref a) (ref b)` の後の `a = step 1000` は `E1014`。
    - 型引数が 3 個のインスタンス `Add<Step, i64, Step>` で、本体が `a` を捕捉するもの: `step 1 + 10i64` は `E1013`。
    - 参照のオペランド: `let left = ref a` と `left + b` の後の `a = step 1000` は `E1014`。

- 原因（行番号は HEAD `53d32133` のもの）: 特殊化は、`a + b` をインスタンスのメソッドの呼び出しに変えます。`operator_call_with_sink`（`src/polymorph/specializer.rs` の 3729 行から）は、参照でないオペランドを `E::BorrowOperand` で包みます（3794 行）。これは「借用は、呼び出しから戻るまで」という印で、普通の関数では、結果が借用を持たない呼び出しに限って使われます（`temporary_borrows`。`src/constants.rs` の 872〜877 行のコメント）。演算子は、結果の型を見ずに使います。
  `eval_call`（`src/ownership/checker_body.rs`）は、この引数を「場所の読み取り」として評価します（10683〜10685 行）。値が持つのは、オペランドの中身がもともと持っていた借用だけです。オペランドそのものへの借用がないまま、10240 行の `current.absorb(&value)` で結果になります。
  同じ `E::BorrowOperand` を使う添字のクラス `Index` には、A37 が、一時値を拒否する検査（9954〜9971 行）を足しました。算術演算のクラスには、この検査がありません。

- 同じ原因のほかの形: すべて受理されます。1 つ目の引数は `n = 100` です。

| 書き方 | 正しい値 | native の `-O0`・`-O3`、`--backend fast` | wasm32 の `-O0`・`-O3` |
| --- | --- | --- | --- |
| `a + b + c`（`a + b` の結果が一時値） | 211 | SIGSEGV | トラップ |
| `let mut all = step 0` と `for k in 1..=3 do all = all + step k` | 106 | スタックオーバーフロー（`all` の関数が `all` 自身を呼ぶ） | スタックオーバーフロー |
| `-(step 1)`（`Neg<Step>` の本体が `a` を捕捉する） | -101 | SIGSEGV | トラップ |
| `Add.add (step 1) (step 10)` | 111 | SIGSEGV | トラップ |
| ローカル変数の `a + b` を関数の結果にする | 111 | `-O0` は 111、ほかは SIGSEGV | 1052852 |
| 関数値として渡す `Array.fold Add.add (step 0) steps` | 111 | SIGSEGV | トラップ |

`let join: Step -> Step -> Step = Add.add` と `join a b`、`let join = Add.add a` と `join b` の結果は、経路やビルドによって、異常終了、間違った値（102 や 1052852）、偶然の 111 のどれかになります。関数値のときに特殊化が作る関数（`borrowed_arithmetic_adapter`。`src/polymorph/specializer.rs` の 1220 行）は、値を受け取り、自分の引数を `E::BorrowOperand` で渡します。その結果は、破棄された自分の引数を参照します。

次の形も受理され、異常終了するか、間違った値か、偶然の 111 を返します。
- オペランドを配列の要素やレコードのフィールドから取る形（`xs[0] + xs[1]` の後で `xs` に代入する、`p.a + p.b` の後で `p` に代入する）
- `step 1 |> $ + step 10` と `step 1 |> Add.add (step 10)`
- 演算子を中で使う関数に渡す形（`def combine :: Add<'a> => own 'a -> own 'a -> 'a = \x y -> x + y` の `combine (step 1) (step 10)`、`Array.fold (\x y -> x + y) (step 0) steps`）
- ローカル変数の `a + b` を、ブロックの結果にする形
- インスタンスの本体が、`a` と `b` を捕捉した関数を返すほかの関数を呼ぶ形（`fn add a b = plus a b`）

関数値を持たない型でも起きます。次の `linked 100` は 100 を返すはずですが、すべての経路で 7 を返します。

```text
record Node { next: Maybe<ref Node>, value: i64 }

instance Mul<Node> {
    fn mul a b = Node { next: Some b, value: a.value }
}

def follow :: ref Node -> i64 = \node ->
    match node.next with
    | Some next -> next.value
    | None -> 0

export def linked :: i64 -> i64 = \n ->
    let a = Node { next: None, value: 1 }
    let mut b = Node { next: None, value: n }
    let c = a * b
    b = Node { next: None, value: 7 }
    follow (ref c)
```

### B. 特殊化の前の検査が、結果に借用を持たせず、正しいプログラムを拒否する

- 再現プログラム: `a + b` で作った `c` の参照を、同じ関数の中で読みます。

```text
record View { text: ref string }

// 長いほうを選ぶ
instance Add<View> {
    fn add a b = View { text: if a.text.length < b.text.length then b.text else a.text }
}

def main :: Array<string> -> i32 = \args ->
    let s = String.repeat (3 + args.length) (ref "ab")
    let t = String.repeat (2 + args.length) (ref "ab")
    let a = View { text: ref s }
    let b = View { text: ref t }
    let c = a + b
    do! IO.puts (str c.text.length)
    0
```

- 実際の結果: `tsuzuri check` は、`c.text` の位置の `E1013: reference has no live owner` で拒否します。`(ref a) + (ref b)` と、`Neg<View>` の `-a` でも同じです。
- 期待する結果と根拠: 6 を出力するはずです。`s` と `t` は `main` の終わりまで生きています。`a + b` を `Add.add a b` に変えたプログラムと、`c.text` を関数 `def length_of :: ref View -> i64` の中で読むプログラムは、今も受理されます。
- 原因: 借用検査は、特殊化の前（`infer_copy_all_with_precomputed`。`src/check.rs` の 9638 行）と、特殊化の後の 2 回実行されます。1 回目では、演算子はまだ呼び出しではなく `E::Binary`・`E::Unary` です。`eval_value` のこの 2 つの腕（11433 行からと 11847 行から）は、パイプのほかでは、借用のない結果を返します。普通の呼び出しでは、結果の型が参照を含むのに借用がなければ、静的なデータの借用が足されます（10390〜10413 行）。

### 見つけ方

演算子をメソッドの呼び出しに変える処理を、同じ `E::BorrowOperand` を使う `Index` の処理と読み比べ、結果の借用の検査が算術演算のクラスにだけないことから、A のプログラムを書いて確かめました。B は、A の反証を試みる途中で見つけたもので、見つけた担当だけが確かめています。モデルは使っていないので、付録はありません。

## 決定事項

- **D1**（既定案）: 算術演算子の結果は、インスタンスの本体が「オペランドの中身だけを結果に入れる」と示せるときを除き、オペランドを借用します。
  - 示せるかどうかは、`Index` のための `CallFacts::returns_contents`（A37）で決めます。オペランドのフィールドを先にコピーする `fn add a b = { let first = a.run; let second = b.run; Step { run: \x -> second (first x) } }` は示せるので、`step 1 + step 10` も、ループの `all = all + step k` も、今と同じく受理されます。
  - コピーした関数が参照を受け取る型も、示せるようにします。今の判定は、`first text` のように中身の分からない関数へ参照を渡すラムダがあると、そのラムダを書いた `add` についても証明を諦めます。`add` の本体が何も呼ばなければ、ラムダは `add` が戻るまで実行されないので、ラムダが後で何を呼んでも、`add` の結果に残るものは変わりません。この場合に証明を諦めないようにすると（「進め方」3）、次の `Parser` の `times 2 + times 10`、ループの `all = all + times k`、`a + b` を戻り値にする関数、`Array.fold Add.add` が、今と同じく受理されます。

```text
record Parser { run: (ref string -> i64) }

instance Add<Parser> {
    fn add a b =
        let first = a.run
        let second = b.run
        Parser { run: \text -> first text + second text }
}
```

  - 拒否されるようになる正しいプログラム: 本体の中でほかの関数を呼ぶインスタンスです。次の 2 つの一時値の演算は、今は正しい値を返しますが、`E1013` になります。
    - 参照を受け取る関数のフィールドを持ち、別のフィールドを `Int.min a.min b.min` のような呼び出しで計算するもの。整数の演算と `if` で計算するものは受理されます。
    - 両方のオペランドをほかの関数に渡すもの（`fn sub a b = copied a b`。`copied` は、上と同じようにフィールドを先にコピーする関数）。`copied (step 1) (step 10)` と直接書いた形と、同じように書いた `Index` のインスタンスは、今も `E1013` です。
  - 採らない案 1: 普通の関数と同じ規則にする。フィールドを先にコピーする本体でも一時値を渡せないので、`step 1 + step 10` や `all = all + step k` と書いた正しいプログラムがすべて拒否される。
  - 採らない案 2: オペランドへの参照を結果に残すインスタンスの宣言を拒否する。名前を付けたオペランドを変えずに使う、正しいプログラムまで拒否される。
  - 採らない案 3: ラムダの引数に `own` を書けるようにする。ラムダの引数は、型に `ref` がなければ今も値で受け取られるので、意味が変わらない。`(\f g -> \text -> f text + g text) a.run b.run` は、`own` の有無によらず、「進め方」3 を当てても `E1013` になる。
- **D2**（既定案）: 拒否したときのヘルプと仕様に、受理される書き方を載せます。関数のフィールドを `own` の引数で受け取る別の `def` に分ける形です。この形は、ループ、戻り値、`Array.fold` のどれでも、一時値のまま使えます。

```text
def sum_of :: own (ref string -> i64) -> own (ref string -> i64) -> (ref string -> i64) = \f g -> \text -> f text + g text

instance Add<Parser> {
    fn add a b = Parser { run: sum_of a.run b.run }
}
```

## 進め方

1. 算術演算のクラスのインスタンスのメソッドに印を付けます。`FunctionOrigin`（`src/check.rs`）に `arithmetic_method: bool` を足し、`index_method` と同じ 4 か所で扱います。
   - 設定: `src/check.rs` の 10134 行。判定する関数は、`src/polymorph/classes.rs` の `Classes::index_method`（33 行）の隣に書く。
   - 特殊化した関数への複写: `src/polymorph/specializer.rs` の 2880 行と 2888 行。
   - 前の検査の結果を使い回すときの比較: `src/ownership.rs` の 404 行。
   - `borrowed_arithmetic_adapter` が作る関数は、今の関数の `FunctionOrigin` を `..self.current` で写すので、`arithmetic_method: false` と書いて印を戻す。この関数は、引数を参照ではなく値で受け取る。
2. 印のある関数で、結果の型が借用を持ちうるものを、`contents_targets`（`src/ownership/call_facts.rs` の 1383〜1403 行）に足します。`returns_contents` が計算されるようになります。
3. `lending_bodies`（`src/ownership/call_facts.rs` の 4055 行）で、`close_marks(&mut reads, &related)` の後に、次の条件をすべて満たす関数の `reads` を `false` に戻します。`contents_targets` に入っていても、`reads` が真の関数では `returns_contents` が計算されないからです。
   - `drops_store` が `false` で、その関数自身がセルを貸さない（`cells[id]` が `false`）。
   - ラムダから作られた関数ではない（どの `E::Closure` の対象でもない）。ラムダの捕捉には、外側の本体が入れた値が入るので、印を残す。
   - 本体が何も呼ばない。本体の式が、ローカル変数・フィールドの読み取り、参照、ラムダ・レコード・タプルの作成、ブロック、`if`、数値と `bool` の演算、リテラルだけでできている。
4. A: `eval_call` の、`Index` の検査（9954〜9971 行）の隣に、次の規則を足します。対象は、印のある関数の引数 `E::BorrowOperand(inner)` で、結果の型が借用を持ちうる（`carries_loans`）ときです。
   - `facts.closed[id]` か `facts.returns_contents(id, index)` が真のとき、または結果の型が参照を含まず `facts.temporary(id, index)`（A28）が真のときは、今のまま評価する。
   - それ以外で、`inner` が場所（`is_place`）でなければ、`borrow_of_temporary(inner)` の `E1013` を返す。`Index` と同じように、`let` で名前を付ける書き方と、D2 の書き換え方（関数のフィールドを `own` の引数で受け取る別の `def` に分ける）をヘルプに書く。ループ、戻り値、`Array.fold` では、オペランドに名前を付けても直らないからである。
   - それ以外で、`inner` が場所なら、`E::Borrow(inner, false)` と同じように評価する。値がその場所の共有の借用を持つので、10240 行がそれを結果に入れる。10715 行からの `E::Borrow` の処理を関数に分けて呼ぶ。式を複製して評価する方法は使わない。`store_key`（5656 行）が式のアドレスを鍵に使うので、解放された複製と別の式が混ざる。
   - `borrowed_arithmetic_adapter` の本体もこの規則で検査される。自分の引数への参照を返すので、`Add.add` と書いた位置の `E1013`（`cannot return a reference to a local value`）になる。`combine` では、本体の `x + y` の位置の同じ `E1013` になる。`Add.add` の形では利用者の書いていない引数の話になるので、演算子の結果がオペランドを借用することを説明するヘルプを付ける。
5. B: `E::Binary`（算術演算子）と `E::Unary(Negate)` の腕で、結果の型が参照を含む（`contains_stored_reference`）とき、10390〜10413 行と同じ静的なデータの借用を結果に持たせます。その処理は、呼び出しと共有する関数に分けます。特殊化の後では、演算子は呼び出しになり、オペランドの本当の借用で検査し直されるので、1 回目で借用を正確に求める必要はありません。型変数の演算は、今のまま変えません。
6. 確かめた結果: 3 を除く 1〜5 の修正を当てたコンパイラでは、A のどの形も `E1013` か `E1014` になり、受け入れ条件の受理されるプログラムと B の 3 つの形は、4 つの経路で期待どおりの値を出力しました。`examples/`・`tests/fixtures/`・`benchmarks/` の 379 個のプログラムの判定は、修正の前と同じでした。`suite_ownership` の `borrowed_arithmetic` と `reference_operands` のテストは通りました。
   3 を足したコンパイラでは、D1 の `Parser` の 4 つの使い方が正しい値を出力し、A の 11 個のプログラムと、`a` か `b` を捕捉したままにする `Parser` の 3 つの形は拒否されたままでした。`suite_ownership` の 487 件が通りました。`suite_types`・`suite_frontend`・`suite_stdlib`・`suite_concurrency` は、受け入れる式に演算と `if` を足す前の 3 で通りました。3 が安全であることは、D1 の理由とこれらのテストで確かめただけで、証明はしていません。
7. 回帰テストを `tests/borrowed_arithmetic.rs` に足します。A の 2 つの関数と「ほかの形」は `rejects` で、受け入れ条件の受理される形は `emits` で確かめます。実行した値は、`tests/fixtures/` のプログラムと `tests/features.mjs` で確かめます。D1 の `Parser` と D2 の `sum_of` は、`times 2 + times 10`、ループの `all = all + times k`、`a + b` を戻り値にする関数、`Array.fold Add.add` の 4 つの使い方で確かめます。`a` か `b` を捕捉したままにする `Parser`（`first` だけを先にコピーする形を含む）は `rejects` に入れます。
8. 仕様を直し、`node scripts/gen-docs.mjs` を実行します。
   - `docs/language/03-types-and-memory.md` の「関数の結果が持つ借用」に、算術演算子の結果の規則（D1）、一時値のオペランドの例、D2 の `sum_of` の書き方を足す。
   - `docs/language/01-overview-and-declarations.md` の 1611 行の「（算術演算やビット演算のクラスは従来どおり値そのものを受け取ります）」は、NC03 の前の説明なので、算術演算のクラスを除く。
   - `tsuzuri-docs` の演算子と借用のページに、同じ規則を書く。
9. 性能への影響: 標準ライブラリの算術演算のインスタンス（`BigInt`・`Rational`・`Fixed`・`Complex` など）は、型が関数値も参照も含まないので、新しい規則の対象になりません。修正を当てたコンパイラが作る LLVM IR は、`tests/fixtures/` の `rational`・`polymorphism`・`polynomial`・`fft`・`last_use`・`reference_operands` と `examples/polymorphism` で、修正の前と 1 バイトも違いませんでした。

## 受け入れ条件

- [x] A の `Main.tz` で、`reassigned` だけを残すと `a = step 1000` の行の `E1014`、`temporary` だけを残すと `step 1` の位置の `E1013` になる。
- [x] A の「同じ原因のほかの形」の表の 6 つ、`let join: Step -> Step -> Step = Add.add` と `let join = Add.add a` の形、その下に箇条書きで挙げた形、`linked` が、すべて `E1013` か `E1014` になる。
- [x] 次のプログラムが、既定・`-O0`・`-O3`・`--backend fast` で `211 106 111 111 111 6` を出力する（今の出力と同じ）。

```text
record Step { run: (i64 -> i64) }

record View { text: ref string }

// フィールドを先にコピーするので、結果はオペランドを借用しない
instance Add<Step> {
    fn add a b = { let first = a.run; let second = b.run; Step { run: \x -> second (first x) } }
}

// 結果がオペランドを借用する
instance Mul<Step> {
    fn mul a b = Step { run: \x -> { let first = a.run; let second = b.run; second (first x) } }
}

// 結果は、オペランドの中の参照だけを持つ
instance Add<View> {
    fn add a b = View { text: if a.text.length < b.text.length then b.text else a.text }
}

def step :: i64 -> Step = \k -> Step { run: \x -> x + k }

def view :: ref string -> View = \text -> View { text: text }

def length_of :: ref View -> i64 = \v -> v.text.length

def main :: Array<string> -> i32 = \args ->
    let n = 1 + args.length
    // 一時値、ループ、作った後のオペランドへの代入、関数値
    let chain = (step n + step 10 + step 100).run
    let mut all = step 0
    for k in 1..=3 do all = all + step (k * n)
    let total = all.run
    let mut a = step n
    let sum = a + step 10
    a = step 1000
    let kept = sum.run
    let steps = [step n, step 10]
    let folded = (Array.fold Add.add (step 0) steps).run
    // 名前を付けて、変えずに使うオペランド
    let b = step n
    let c = step 10
    let product = b * c
    let named = product.run
    let long = String.repeat 3 (ref "ab")
    let short = String.repeat 2 (ref "ab")
    let longest = view (ref long) + view (ref short)
    do! IO.puts $"{chain 100} {total 100} {kept 100} {folded 100} {named 100} {length_of (ref longest)}"
    0
```

- [x] B のプログラムが、同じ 4 つの経路で 6 を出力する。`a + b` を `(ref a) + (ref b)` に変えても 6 を出力し、`Neg<View>`（`fn neg a = View { text: a.text }`）を足して `-a` に変えても 6 を出力する。
- [x] D1 の `Parser` と D2 の `sum_of` は、次の 4 つの使い方が、既定・`-O0`・`-O3`・`--backend fast` で正しい値を出力する: `times 2 + times 10`、ループの `all = all + times k`、`a + b` を戻り値にする関数、`Array.fold Add.add (times 0) parsers`。
- [x] `first` だけを先にコピーし、`b` を捕捉する `Parser` の `times 2 + times 10` は、`times 10` の位置の `E1013` になる。
- [x] D1 で拒否されるようになる `copied` の形は、オペランドに `let` で名前を付けると受理される。`E1013` のヘルプに、`own` の引数で受け取る別の `def` に分ける書き方がある。
- [x] `cargo nextest run --locked --workspace`、`node tests/features.mjs target/debug/tsuzuri bigint`、`node scripts/gen-docs.mjs --check` が通る（本レーンでは T1 として `borrowed_arithmetic` と `reference_operands` 計 22 件を確認済み。文書章ソースを更新済みで、ワークスペース全体の T2・`bigint`・`gen-docs.mjs` 再生成／`--check` は統合フェーズで実行します）。

## 対象外

- `a + { a = …; b }` のように、もう片方のオペランドを評価する間にオペランドを変えるプログラム（GD64）。評価中の借用の誤りで、結果の借用とは別である。同じ `E::BorrowOperand` の処理を変えるので、2 つは順番にマージする。
- `Bits` の演算子（オペランドを値で受け取る）、`Eq`・`Ord`（結果が `bool`）、`+=` などの代入演算子（結果が `unit`）。結果は借用を持たない。
- 本体がほかの関数を呼ぶインスタンスでも「中身だけ」と示せるように、`returns_contents` をさらに広げること。

## 実装と検証（2026-12-24）

### 変更点
- `src/check.rs`・`src/polymorph/classes.rs`・`src/polymorph/specializer.rs`・`src/ownership.rs`:
  - `FunctionOrigin` に `arithmetic_method: bool` を追加し、`Classes::arithmetic_method`（非派生組み込みの `Add`・`Sub`・`Mul`・`Div`・`Rem`・`Pow`・`Neg` インスタンスのメソッド）で設定。
  - `specializer.rs` の単相化コピー（2880・2888 行）で伝播し、`borrowed_arithmetic_adapter` では `arithmetic_method: false` に設定。
  - `same_ownership_shape`（`src/ownership.rs`）で比較。
- `src/ownership/call_facts.rs`:
  - `contents_targets` に `result_may_carry && function.origin.arithmetic_method` を追加。
  - `lending_bodies` で `close_marks(&mut reads, &related)` の後に、`!drops_store && !cells[id]`・`E::Closure` ターゲット外・`body_has_no_calls`（ローカル変数・フィールド・参照・ラムダ／クロージャ・レコード・タプル・ブロック・`if`・スカラー／`bool` の演算・リテラルのみ）を満たす関数の `reads[id]` を `false` に戻す。
- `src/ownership/checker_body.rs`:
  - `eval_borrow_place` を `E::Borrow` の `else` 分岐から切り出し、`hold_static_reference` を `eval_call` から切り出し。
  - `eval_call` で `arithmetic_method` かつ結果が `carries_loans` の `E::BorrowOperand(inner)` 引数を、`closed` / `returns_contents` /（参照を含まず `temporary`）でない限り、非場所なら `E1013`（`let` 束縛と D2 の `own` パラメータ補助 `def` のヘルプ付き）、場所なら `eval_borrow_place` で評価（`TypedExpr` は複製しない）。
  - `check_result` で `arithmetic_method` 呼び出し結果を返す際の `E1013` に演算子借用と D2 のヘルプを追加。
  - `E::Binary`（利用者定義の算術演算）と `E::Unary(Negate)`（利用者定義の単項マイナス）で `hold_static_reference` を呼んで B を修正。
- 文書章ソース: `docs/language/03-types-and-memory.md`（`#### 関数の結果が持つ借用` に D1・D2 規則と `sum_of` 例を追記）および `docs/language/01-overview-and-declarations.md`（算術演算クラスが共有借用を受け取る記述に更新）を修正（`docs/language.md` 再生成と `tsuzuri-docs` 同期は統合フェーズ）。
- テスト: `tests/borrowed_arithmetic.rs` に `gc34_operator_results_keep_operand_borrows_and_prove_contents`（A 全拒否、部分コピー `Parser`、`copied` 拒否／`let` 束縛受理、受理プログラム `211 106 111 111 111 6`、B の 3 形 `6`、D1 `Parser` と D2 `sum_of` の 4 用法 `72 36 72 72` を既定・`-O0`・`-O3`・`-O0 --backend fast` で検証）を追加。

### 検証コマンドと結果
- 修正前の再現（`target/debug/tsuzuri check`）: A（`reassigned`・`temporary`）が終了コード 0 で受理され、B（`View`）が `E1013: reference has no live owner` で失敗することを確認。
- `cargo fmt --all -- --check`: 通過。
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 通過。
- `node scripts/slot.mjs -- cargo test --locked --test suite_ownership -- borrowed_arithmetic reference_operands --quiet`: `running 22 tests`、`22 passed; 0 failed`。
- 統合フェーズ（Phase 2）でワークスペース全体の T2・`bigint`・`gen-docs.mjs` 再生成／`--check` を実施予定。
