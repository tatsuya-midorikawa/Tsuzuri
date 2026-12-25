# GC83: REPL で編集したファイルを `:load` し直すと、正しいファイルが `E1002` で拒否されるか値が変わり、再定義していない名前が消えることもある

| 項目 | 内容 |
| --- | --- |
| ID | GC83 |
| 分類 | 不具合（値の誤り、受理した定義の消失、正しい入力の拒否。REPL が置き換える項目の選び方と置く位置の誤り） |
| 優先度 | P1（A: ファイルを編集して `:load` し直す普通の使い方で、正しいファイルが拒否されるか、メッセージなしに値が変わる。B・C・E だけなら P2、D だけなら P3） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 関連 | G13・B09・A37 |
| 親 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜4 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。同じファイルを `:load` し直したときは、前の `:load` が入れた項目を全部置き換える |
| 影響 | `tsuzuri repl` のセッション（手で入力した宣言・`let`・文と、`:load`）。最適化レベルによらない。`tsuzuri run`・`script`・`check` には影響しない |
| 主な影響ファイル | `src/repl.rs`（`merge`、`Session::merged`、`generate`、`declarations`、`signature_names`、`statements`、`Item`、`Input`、`Key`、単体テスト）, `src/check.rs`（`polymorph_dispatch_positions`）, `tests/repl.mjs`, `docs/architecture/02-build-cache-and-platform.md`, `README.md` |
| 再現 | 「現状」を参照 |

## 現状

REPL は、受け付けた宣言と文（トップレベルの `let` と、`;` か改行で終わる式）を項目の列として持ち、入力のたびに、宣言、文、入力の順に並べた `Main.tz` を作って検査し、実行します。
入力の項目をこの列に入れる `merge` が、置き換える項目と置く位置を誤ります。次の 5 つは別の入力で起きますが、直す場所は同じです。行番号は HEAD `53d32133` のもの、行頭の `> ` は入力の行です。

期待する結果の根拠は、5 つとも次の文です。

- `README.md` の「REPL (`tsuzuri repl`)」: 「同じ名前の再定義は元の位置で置き換え、セッション全体を検査し直します。」
- `tsuzuri-docs/docs/compiler/cli.md` の「`tsuzuri repl`」: 「同名の宣言や `let` を再入力すると元の位置で置換してセッション全体を再検査し、」
- `docs/language/06-numerics-recursion-abi.md` の「ローカルな `let rec`」（例外はこれだけ）: 「REPL では、トップレベルの `let rec ... and ...` が 1 つの項目で、グループの名前の 1 つを再定義するとグループ全体が置き換わります。」

### A. 1 つの入力の文の順が入れ替わる

- 再現 1（正しいファイルが拒否される）: `Price.tz` に `let total = 10` とだけ書いて `:load` し、次の 2 行に書き換えて、もう一度 `:load` します。

```text
let price = 5
let total = price * 2
```

```text
> :load Price.tz
total: i32
> :load Price.tz
Price.tz:2:13: error[E1002]: unknown value 'price'
  2 | let total = price * 2
    |             ^
  help: did you mean 'Write'?
> total
it: i32 = 10
```

- 再現 2（メッセージなしに値が変わる）: 次の `Text.tz` を、書き換えずに 2 回 `:load` します。

```text
let text = "  abc "
let text = String.trim text
let size = text.length
```

```text
> :load Text.tz
text: string
text: string
size: i64
> size
it: i64 = 3
> :load Text.tz
text: string
text: string
size: i64
> size
it: i64 = 6
> :list
let text = "  abc "
let size = text.length
let text = String.trim text
```

- 期待する結果: `total` は 10（`5 * 2`）、`size` は 2 回とも 3 です。どちらも、空のセッションで `:load` したときと `tsuzuri run` の値です。
- 原因: `merge`（376〜399 行）は、入力の項目を 1 つずつ、別々に置きます。鍵（名前）を共有するセッションの項目があれば最初のものの位置に置いて、残りの共有する項目を消し、なければ末尾に置きます。
  再現 1 では、新しい `price` が末尾に、`total` がその前の元の位置に入ります。再現 2 では、1 つ目の `text` が古い `text` を 2 つとも取り除くので、2 つ目の `text` は置き換える相手がなく、`size` の後ろに入ります。
- 同じ原因のほかの形:

| セッション | 入力 | 今の結果 | 正しい結果 |
| --- | --- | --- | --- |
| `let c = 0`、`let d = c * 2` | `let c = 1; let c = c + 1` | `d` は 2（1 つ目の新しい `c` の 2 倍） | `d` は 4 |
| `let b = 3` | `let a = 5; let b = a + 1` | `E1002`（`unknown value 'a'`） | `b` は 6 |
| `let low = 1`、`let high = 9` | `let high = 9` と `let low = high - 8` の 2 行のファイルの `:load` | `E1002`（`unknown value 'high'`） | `low` は 1 |

- 名前のない文があるファイルでは、順を直しても値が変わります。次の `Loop.tz` を 2 回 `:load` すると、`sum` は 6 から 12 になります。`for` の文には鍵がないので、古い文が残り、2 回実行されるためです（D1）。

```text
let mut sum = 0
for i in 1 ..= 3 do
    sum = sum + i
let twice = sum * 2
```

### B. パターンの `let` の名前を 1 つ再定義すると、同じパターンのほかの名前が消える

```text
> let (quotient, rest) = (17 / 5, 17 % 5)
quotient: i32
rest: i32
> let quotient = 10
quotient: i32
> rest
input:1:1: error[E1002]: unknown value 'rest'
```

- 期待する結果: `rest` は再定義していないので、2 のままです。レコードのパターン（`let { w, h } = P { w: 3, h: 4 }` の後の `let w = 10`）でも、残りの名前が消えます。`let label = $"rest {rest}"` のように残りの名前を使う文がセッションにあると、触っていない行の `session:2:21: error[E1002]` で、入力のほうが拒否されます。
- 原因: `merge` は、鍵を 1 つでも共有する項目を、丸ごと置き換えます。パターンの `let` の項目は、束縛する名前の数だけ鍵を持ちます（`statements`、790〜801 行）。
  大文字で始まる名前には、鍵もありません。`Pattern::bound_names`（`src/syntax.rs` の 3337 行）が、引数のないコンストラクターと区別できない名前を除くためです。`let (Width, b) = (1, 2)` は `b: i32` だけを表示し、`let b = 3` の後の `Width` は `E1002` になります。
  同じ理由で、大文字で始まる名前 1 つの `let` は、再定義しても置き換わりません。`let LIMIT = 5`、`let d = LIMIT * 2`、`let LIMIT = 6` の順に入力すると、`LIMIT` は 6 になりますが、`d` は 10 のままで、`:list` に `let LIMIT = 5` と `let LIMIT = 6` の両方が残ります（正しい `d` は 12）。

### C. `let` の後に入力した同じ名前の `def` が使われない

```text
> let twice = \x -> x + 2
twice: i32 -> i32
> def twice :: i32 -> i32 = \x -> x * 2
> twice 5
it: i32 = 7
```

- 期待する結果: 新しい定義の 10 です。`let LIMIT = 5` の後の `const LIMIT: i64 = 7` でも、`LIMIT` は 5 のままです。
- 原因: `let` の鍵は `Key::Binding`、`def`・`const`・アクティブパターンの鍵は `Key::Value`（282〜291 行）で、`Session::merged`（348 行）と `generate`（948 行）は、宣言の列と文の列を別々に `merge` に渡します。両方が残り、宣言は必ず文の前に書かれるので、古い `let` が新しい `def` を隠します。`def` の後の `let` は、新しい `let` が使われるので正しく動きます。

### D. ローカルな `let rec … and 名前` のある関数が、その名前の `def` で消える

```text
> def parity :: i64 -> bool = \n ->
.     let rec even = \m -> if m == 0 then true else odd (m - 1)
.     and odd = \m -> if m == 0 then false else even (m - 1)
.     even n
.
> def odd :: i64 -> bool = \n -> n % 2 == 1
> :type parity 4
input:1:7: error[E1002]: unknown value 'parity'
```

- 期待する結果: `parity` は残り、`bool` と表示されます。同じローカルの名前（`and step`）を持つ 2 つの関数でも、後の関数が前の関数を消します。1 つのファイルに書いた宣言は、`tsuzuri run` で両方とも使えます。
- 原因: `signature_names`（701〜734 行）は、宣言の字句のうち、括弧の外にあるすべての `def` と `and` の後の名前を、その宣言の鍵にします（718 行）。本体の中のローカルな `and` も括弧の外にあるので、`parity` が `odd` の鍵を持ちます。

### E. 右の被演算子が違うインスタンスを足すと、前のインスタンスが消える

```text
> record V { x: i64 }
> instance Mul<V, i64, V> { fn mul v k = V { x: v.x * k } }
> instance Mul<V, V, i64> { fn mul v w = v.x * w.x }
> :type V { x: 3 } * 5i64
input:1:20: error[E1003]: expected Main.V, found i64
```

- 期待する結果: `Main.V` です。`docs/language/01-overview-and-declarations.md` の「多相関数と型クラス」は、3 引数の算術のインスタンスを `L` と `R` の両方で選ぶと決めているので、この 2 つは別のインスタンスです。1 つのファイルに書くと、両方とも使えます。
- 原因: インスタンスの鍵（628〜637 行）は、クラス名と 1 つ目の型引数（`InstanceDecl::ty`）だけです。`extra_args` を見ません。鍵が同じ宣言は 1 つの項目にまとまるので、2 つを書いたファイルを `:load` した後に `Mul<V, i64, V>` だけを入力し直しても、`Mul<V, V, i64>` が消えます。

### 見つけ方

`merge` と鍵の作り方を Lean 4 に写し、17 種類の入力（`let`、タプルの `let`、文、`def`、ローカルな `and` のある `def`、インスタンス）を 4 個並べた 83,521 列を全部調べました。最後の入力で上の誤りが起きる列は、A が 1,502（値が変わる）と 4,707（正しい入力の拒否）、B が 2,092、C が 817、D が 1,492、E が 1,538 です。
下の手順 1 の規則と D1 では、名前のない文、複数の文の入力、`:load` を足した 24 種類の入力の 331,776 列で、名前の消失、順の入れ替わり、使われない `def` はどれも 0 でした。値の違いは、別の入力が入れた名前のない文（`a = a + 1;`）が残っている列だけにあります。
A・B の核だけを取り出したモデルは、[GC83-appendix-model.md](GC83-appendix-model.md) にあります。

## 決定事項

- **D1**（既定案）: 同じファイルを再び `:load` したときは、前の `:load` がそのファイルから入れて、まだ残っている項目を、名前のない文も含めて全部取り除いてから、新しい項目を入れます。セッションはファイルの今の内容と一致し、ファイルから消した `def` や `let` はセッションからも消えます（ほかの項目が使っていれば `session:<行>` のエラーになり、入力全体が拒否されます）。別案は、今と同じく名前のある項目だけを置き換え、名前のない文が `:load` のたびに増えることを文書に書く方法です。この場合、順だけを直すと、`Loop.tz` の 2 回目の `:load` で、`sum` は 12、`twice` は 24 になります（今は 12 と 12。ファイルの値は 6 と 12）。G13 の設計は `:load` を手の入力と同じ規則で扱うと決めているので、承認が要ります。

## 進め方

1. `src/repl.rs` の `merge` を、文の列では次の規則に変えます（A・B）。`merged` と `generate` は同じ結果を使います。
   - **束縛する名前**: 今の鍵の名前と、パターンの中の大文字で始まる名前（`let LIMIT = 5` の `LIMIT`、`let (Width, b) = …` の `Width`）です。`Item` に鍵とは別に持たせ、下の「取り除く」と「置く」の両方の判定に使います。`名前: 型` の表示は変えません。
   - **取り除く項目**: 束縛する名前を、入力の文がすべて束縛し直す項目。`let rec … and …` の項目だけは、1 つでも束縛し直せば取り除きます（仕様のとおり。`Item` に、再帰グループかどうかを足して見分けます）。D1 では、同じファイルの前の `:load` が入れた項目も取り除きます。それ以外は、名前を共有していても残します。名前のない文は、D1 のほかでは取り除きません。同じファイルかどうかは、`Item` と `Input` に持たせた `fs::canonicalize` のパスで比べます（`Input` にも要るのは、書き換えたファイルに文が 1 つもないときも、前の文を取り除くためです）。
   - **置く位置**: 入力の文は、書いた順のまま置きます。`i` 番目の文の上限を、「名前を共有する（D1 では、または同じファイルの）最初のセッションの項目の位置。なければ末尾」とし、`i` 番目以降の上限の最小値の位置に置きます。ただし、名前を共有する残る項目があればその直後より前には置かず、`i - 1` 番目の文より前にも置きません。
   - 1 つの文だけの再定義は、今と同じ「元の位置」になります（B の残る項目があるときは、その直後）。

   宣言の列は、順に意味がないので、今の `merge` のままにします（D1 で取り除く項目だけを足します）。
2. 入力の宣言が定義する `Key::Value` の名前も、文の列の「束縛し直す名前」に数えます（C）。古い `let` は取り除かれ、それを使う文は新しい `def` で計算し直されます。パターンの `let` が残る場合（`let (twice, k) = …` の後の `def twice`）は、残る `let` が `def` を隠すので、入力を `E2000`（`ReplDeclarationNotAllowed`）で拒否します。診断には、その `let` の名前を 1 つの入力ですべて束縛し直すか、`:reset` する、と書きます。
3. `signature_names` は、宣言の塊の中で括弧の外に最初に現れる `def`・`and`・`fn`・`let` だけを見て、それが `def` か `and` のときだけ名前を返します（D）。トップレベルの `and` は、パーサーがそれぞれ別の塊として始める（`Program::declaration_starts`、`src/parser.rs` の 1987 行）ので、グループのメンバーの名前は今と同じく見つかります。`fn f x = …` の塊で、本体の `and` を拾わないように、`fn` と `let` でも止めます。
4. インスタンスの鍵は、クラス名と、`E1016`（`overlapping instance`）が同じインスタンスと判定する型引数にします（E）。`crate::check::polymorph_dispatch_positions`（`src/check.rs` の 10654 行。今はテストのビルドだけにあるので、`#[cfg(test)]` を外す）が返す位置の型引数を使い、位置が空のクラスでは 1 つ目だけ、1 引数の算術（`Mul<V>`）は `Mul<V, V>` と同じ鍵にします。型引数を全部鍵にするのは誤りです。`Mul<V, i64, V>` を結果の型だけ違う `Mul<V, i64, i64>` で定義し直す入力は、今は正しく置き換わりますが、両方が残って `E1016` になります。
5. 回帰テスト: `src/repl.rs` の単体テストに、手順 1 の規則（A の表、B、D1）、D・E の鍵、`Mul<V, i64, i64>` での置き換えを足します。`tests/repl.mjs` に、A〜E のセッションの標準出力を足します。
6. `docs/architecture/02-build-cache-and-platform.md` の「REPL」に、手順 1・2 の規則を書きます。D1 は、`README.md` と `tsuzuri-docs/docs/compiler/cli.md` の `:load` の説明にも書きます。`node scripts/gen-docs.mjs` を実行します。
7. 受理範囲への影響: 入力の文の順を保つので、次の形は、今は通りますが `E1002` で拒否されます。セッションは変わりません。どれも、手順 1〜4 の修正を当てたコンパイラーで確かめました。
   - セッションの名前を使う文の後に、その名前より前にある `let` の再定義を書いた入力。例は、`let b = 1`、`let a = 2` の後の `let c = a + 1; let b = 3` です。`c` は `b` より前に置かれ、そこではまだ `a` がありません。2 つの入力に分ければ通ります。
   - 再定義した `let` が元の位置より後ろに置かれ、その間にあるセッションの文がその名前を使う形。例は、`let a = 1`、`let d = a + 1`、`let (x, y) = (3, 4)` の後の `let x = 5; let a = 2` です。`x` は残るパターンの直後に置かれ、`a` はその後ろになるので、`d` が `session:2:9` の `E1002` になります。2 つの入力に分ければ通ります。`let a = 1`、`let c = a + 1`、`let (a, b) = (5, 6)` の 3 行のファイルを `:load` した後の `let a = 7` も同じ理由で拒否され、こちらは `let a = 7; let b = 8` のように両方の名前を束縛し直せば通ります。
   - D1 で、書き換えたファイルが、最初の `:load` より後に手で入力した名前を使う形。ファイルの文は、最初に `:load` した位置にまとめて置かれるためです。その `let` もファイルに書くか、`:reset` してから入力し直せば通ります。
   - 引数のないケースが 1 つだけの共用体のコンストラクターを、2 つの `let` のパターンに書いた形（`let (Only, p) = (Only, 3)`、`let z = 8` の後の `let (Only, q) = (Only, z)`）。`Only` が共通の名前と判定され、2 つ目が `z` より前に置かれます。ほかの共用体のコンストラクターは、失敗することがあるのでトップレベルの `let` に書けません。

   上の 331,776 列で新しく拒否された列は、1 つ目の形（1,679 列）と、手順 2 が拒否する形（1,886 列）だけです。残りの形は、列挙した 24 種類の入力にない組み合わせです。文の間の依存を調べて、必要な文だけを動かす規則は、順の説明が難しくなるので採りません。

## 受け入れ条件

- [x] A の再現 1 の 2 回目の `:load` が受理され、`total` が `it: i32 = 10`、`:list` が `let price = 5`、`let total = price * 2` の順になる。
- [x] `Text.tz` を 2 回 `:load` した後の `size` が `it: i64 = 3`、`:list` がファイルと同じ 3 行になる。
- [x] A の表の 1 行目の `d` が 4、2 行目の `b` が 6、3 行目の `low` が 1 になり、3 行目の `:load` が受理される。
- [x] D1 を既定案で承認した場合: `Loop.tz` を 2 回 `:load` した後の `sum` が 6、`twice` が 12 になる。ファイルから消した `let` を、次の `:load` の後に使うと `E1002` になる。手で入力した `let` と `def` は残る。
- [x] B の後に `rest` が `it: i32 = 2`、`quotient` が `it: i32 = 10` になる。両方の名前を 1 つの入力 `let quotient = 10; let rest = 7` で再定義すると、`:list` から `let (quotient, rest) = …` の行が消える。`let label = $"rest {rest}"` がある形も受理される。
- [x] `let (Width, b) = (1, 2)` と `let b = 3` の後に、`Width` が `it: i32 = 1`、`b` が `it: i32 = 3` になる。`let LIMIT = 5`、`let d = LIMIT * 2`、`let LIMIT = 6` の後の `d` が 12 になり、`:list` に `let LIMIT = 5` が残らない。
- [x] C の `twice 5` が 10、`LIMIT` が `it: i64 = 7` になる。`let (twice, k) = (1, 2)` の後の `def twice` は `E2000` になり、セッションは変わらない。
- [x] D の `:type parity 4` が `bool` になる。`and step` を持つ 2 つの関数が、両方とも残る。
- [x] E の `:type V { x: 3 } * 5i64` が `Main.V` になる。その後の `instance Mul<V, i64, i64> { fn mul v k = v.x * k }` は `Mul<V, i64, V>` だけを置き換え、`Mul<V, V, i64>` は残る。
- [x] 1 つの文の再定義は、今と同じく元の位置で置き換わる（`let a = 2`、`let b = a * 10`、`let a = 5` の後の `b` は 50）。`let rec even = … ; and odd = …` の後の `let odd = 3` は、今と同じく `even` も取り除く。
- [x] `let a = 1`、`let d = a + 1`、`let (x, y) = (3, 4)` の後に、`let x = 5` と `let a = 2` を別々に入力すると、`d` が 3、`y` が 4 になる。
- [x] `cargo test --locked --lib repl::` と `node tests/repl.mjs target/debug/tsuzuri` が通る（今の期待値は書き換えない）。

## 実装と検証（2026-12-25）

- 変更ファイル:
  - `src/check.rs`: `polymorph_dispatch_positions` から `#[cfg(test)]` を削除して非テストビルドでも利用可能化。
  - `src/repl.rs`:
    - `Item` に `names: Vec<String>`（大文字パターン束縛を含む全束縛名）・`is_rec_group: bool`・`loaded_from: Option<PathBuf>`（`fs::canonicalize` のパス）を追加し、`Input` にも `loaded_from` を追加（空ファイルへの `:load` 再読み込みでも旧項目を削除）。
    - `merge_declarations`（D1 の同一ファイル削除を追加）と `merge_statements`（入力順序を保ったまま上限・下限制約位置へ配置し、全束縛名が再束縛された項目・`let rec ... and ...` グループ・宣言の `Key::Value` が上書きした `let`・同一 `:load` ファイルの旧項目のみ削除）を実装。
    - `partial_shadow_error` で宣言の `Key::Value` が残るパターン `let` の一部だけを覆う場合に `E2000`（`ReplDeclarationNotAllowed`）を返却。
    - `signature_names` を括弧外で最初の `def`・`and`・`fn`・`let` で打ち切るように修正（D）。
    - インスタンス鍵を `check::polymorph_dispatch_positions` のディスパッチ位置（単引数の二項算術は `T,T`）に変更（E）。
    - 単体テスト `gc83_preserves_order_partial_patterns_declarations_and_overload_keys` を追加。
  - `tests/repl.mjs`: `GC83-A-D1`・`GC83-B-C`・`GC83-D-E` を追加。
  - 文書ファイル: `docs/architecture/02-build-cache-and-platform.md`（`REPL`）、`README.md`（`:load`）。
- 検証コマンドと結果:
  - `cargo fmt --all -- --check`: ok
  - `cargo clippy --workspace --lib --bins -- -D warnings`: ok
  - `cargo test --locked --lib repl::`: `20 passed; 0 failed`
  - `node tests/repl.mjs target/debug/tsuzuri`: `REPL: scripted sessions, redefinition, session state, commands, limits, diagnostics, and -O0/-O3 passed`
- 補足:
  - `tsuzuri-docs`（別リポジトリ）の更新対象: `docs/compiler/cli.md`（`tsuzuri repl` の `:load`、D1）。

## 対象外

- 手で入力した名前のない文（`c = c + 1;`）が、入力するたびに増えること。G13 の設計のとおりで、`:reset` で消える。`let mut c = 0; c = c + 1; let d = c` を 2 回入力すると、`c` は今と同じく 2 になり、`d` は 1 から `c` と同じ 2 に変わる。
- 定義し直す `let` が、元の位置より後ろのセッションの名前を使う入力（`let a = 1`、`let b = 3` の後の `let a = b + 1`）。今と同じく `E1002` になる。
- 1 つの文の始まりと終わりの切り出し（GC89）。
