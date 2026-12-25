# GC78: `pure def` と `Domain.run` の検査が、文字列補間と、タプル・配列・リストの比較・`Hash`・`Display` が呼ぶ要素のインスタンスを見逃し、副作用のある関数を受理する

| 項目 | 内容 |
| --- | --- |
| ID | GC78 |
| 分類 | 不具合（純粋性の検査の抜け。`Domain.run` ではメモリ安全性） |
| 優先度 | P1（`$"{x}"` と書くだけで、共有カウンターを変える関数が `pure def` として受理される。`Domain.run` では、隔離したはずのトラップの後にヒープが壊れ、プログラムが SIGABRT で終わる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) |
| 関連 | [GA64](GA64-pure-rules-pipe-and-comprehension-bypass.md)（同じ関数の、`\|>` と `new` の初期化の関数の抜け）・A19・A26・B10・F15 |
| 親 | [PW14](../../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、単独と、GA64 の修正と一緒の 2 通りで、ソースの複製に当てて試した。どちらでも、`pure_functions`・`domain`・`parallel`・`gpu` のテストは通った。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様が禁じている処理を拒否する修正で、言語の意味も文書の約束も変えない。今受理されるプログラムの一部が拒否されるので、`docs/stability.md` の「既知の例外」に書く） |
| 影響 | 純粋性の問い合わせ（`src/pure_rules.rs`）を使うすべての機能: `pure def`・純粋な class メソッド・`pure (T -> U)` の値（`E1029`）、`Domain.run`（`E1038`）、`tsuzuri check --report parallel` の提案、小さい `Parallel.*` を逐次に実行する経路（PR42）。検査はコード生成の前にあり、最適化の水準とターゲットによらない |
| 主な影響ファイル | `src/pure_rules.rs`（`Scanner::scan_body`）, `tests/pure_functions.rs`, `tests/domain.rs`, `docs/architecture/04-ownership-and-lowering.md`, `docs/stability.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム 1（`Main.tz`）: 2 つの `pure def` は、どちらも `take` を実行し、呼び出し元と共有するカウンターを変えます。

```text
// カウンターから番号を取り出す、純粋でない通常の関数
def take :: ref Atomic<i64> -> i64 = \counter -> Atomic.fetch_add counter 1i64

record Ticket {r} { counter: ref {r} Atomic<i64> }

instance Display<Ticket> {
    fn display ticket = str (take ticket.counter)
}

instance Hash<Ticket> {
    fn hash ticket = Hash.hash (ref (take ticket.counter))
}

pure def text :: ref Ticket -> string = \ticket -> $"{ticket}"

pure def digest :: ref (Ticket * i64) -> i64u = \pair -> Hash.hash pair

def main :: unit -> i32 = \() ->
    let counter = Atomic.create 100i64
    let ticket = Ticket { counter: ref counter }
    do! IO.puts $"{text (ref ticket)} {text (ref ticket)}"
    let pair = (ticket, 0)
    do! IO.puts $"{digest (ref pair) == digest (ref pair)}"
    0
```

- 実際の結果 1: `tsuzuri check` は何も報告しません。同じ引数の 2 回の呼び出しが、違う値を返します（既定・`-O0`・`-O3`・`--backend fast` で同じ出力）。

```text
$ tsuzuri run Main.tz
100 101
false
```

- 再現プログラム 2: `Domain.run` は、閉包が純粋であることを前提にして、中のトラップを隔離します。この閉包には呼び出しが 1 つもありませんが、`Row` の `Display` が、tzroutine を起動してからトラップします。

```text
record Row { number: i64 }

def audit :: i64 -> i64 = \row ->
    let cells = Array.init 512 (\i -> i * row)
    tzroutine {
        assert (cells.length == 512)
    }
    cells[row + 512]

instance Display<Row> {
    fn display row = str (audit row.number)
}

def main :: unit -> i32 = \() ->
    match Domain.run (\() -> $"{Row { number: 3 }}") with
    | Ok text -> do! IO.puts text
    | Error failure -> do! IO.puts $"contained: {failure.message}"
    Time.sleep (50 * Time.millisecond())
    do! IO.puts "end of main"
    0
```

- 実際の結果 2: 受理されます。トラップは隔離されますが、その後にプロセスが SIGABRT（終了コード 134）で終わり、`end of main` は出ません。`-O0`・`-O3`・`--backend fast` の実行ファイルを 3 回ずつ実行し、どれも同じでした。領域がトラップで解放した記憶域を、別のスレッドで後から動く tzroutine が解放し、macOS のヒープの検査がプロセスを異常終了させます。標準エラー出力には何も出ません（デバッガーで動かすと、`not an allocated MFM block` が表示されます）。

```text
$ tsuzuri build -O0 -o app Main.tz && ./app
contained: index out of bounds at ./Main.tz:8:5
$ echo $?
134
```

- 期待する結果と根拠: 1 は `E1029`、2 は `E1038` になるはずです。
  - `docs/language/01-overview-and-declarations.md` の「純粋関数（`pure def`）」: 「到達する処理に外部入出力、時計、共有可変状態、tzroutine の起動と待ち、GPU、dyn、利用者の Drop がないことを検査します。」例外は書かれていません。
  - `docs/language/02-io-trap-debug-test.md` の「トラップ隔離（`Domain`）」: 「安全性は呼び出し地点の検査（`E1038`、`src/domain_rules.rs`）に依ります。」
  - 同じメソッドを名前で呼ぶと、今も拒否されます。`Display.display ticket` と `Hash.hash ticket`（要素そのもの）は `E1029`（`uses shared mutable state ('Atomic.fetch_add') (through 'Main.$instance.163.display' -> 'Main.take' -> …)`。`163` はコンパイラのビルドによって変わる番号）、`Domain.run (\() -> Display.display (ref (Row { number: 3 })))` は `E1038` です。
  - 契約の条件（`@requires`）の純粋性は、別の走査（`src/effects.rs` の `impurities`）が調べます。こちらは、同じ補間とタプルの比較を `E1033` で拒否します。

- 原因（行番号は HEAD `53d32133` のもの）: `src/pure_rules.rs` の `Scanner::scan_body`（589 行）が、呼ばれる関数を調べる式は、`K::Call`（714 行）と `K::Parallel`（692 行）だけです。要素のメソッドを呼ぶ次の式は「効果なし」の一覧に入っています。

| 式 | `scan_body` の行 | 調べていない関数 |
| --- | --- | --- |
| タプル・配列・リストの `==`・`!=`・`<`・`<=`・`>`・`>=`（`K::StructuralCompare`） | 822 | 2 つの値の後に並ぶ、要素の `Eq`・`Ord` のメソッド |
| タプル・配列・リストの `Hash.hash`（`K::StructuralHash`）と `Display.display`（`K::StructuralDisplay`） | 823〜824 | 1 つの値の後に並ぶ、要素のメソッド |
| `$"{x}"`・`u8$"{x}"`・`$"{x:>5}"`（`K::Interpolated`） | 825 | 各 `hole.method`（`Display.display` か `Format.format`） |

走査は子の式も訪れますが、そこで出会うメソッドは、804 行の `K::Function(_) | K::Closure(..) => None` が「呼ばれない関数値」とみなします。`docs/architecture/04-ownership-and-lowering.md` の「匿名共用体」は、タプルの比較だけについて「`StructuralCompare` を使うタプルの比較は要素のインスタンスを辿りません」と書いています。言語の仕様に、この例外はありません。A19（`_features/_completed/A19-pure-functions.md`）の「落とし穴」は、この 4 種類の式がメソッドを参照として持つことを挙げ、「`Call` の callee だけを辺にすると、これらを見逃す。」と注意しています。

- 同じ原因のほかの形: `P` は、`Display`・`Eq`・`Ord`・`Hash`・`Format` のメソッドが `Atomic` を使うレコードです。どれも `pure def` の本体に書けて、`check` を通ります。

| 書き方 | 今 | 要素そのもので書いたとき |
| --- | --- | --- |
| `$"{x}"`、`u8$"{x}"`、`$"{x:>5}"`（`Format` のメソッド）。`x` は `P` か、`P` を要素に持つタプル・配列・リスト・`Maybe`・匿名共用体（`(P \| i64)`） | 受理 | `E1029`（`Display.display x`、`str`、`Format.format x ">5"`） |
| `(P * i64)`・`[P]`・`[\|P\|]`・`[(P * i64)]` の `==`・`!=`・`<`・`>=`・`Eq.eq` | 受理 | `E1029`（`P` の `==`・`<`） |
| `(P * i64)`・`[P]`・`[\|P\|]` の `Hash.hash` と `Display.display` | 受理 | `E1029` |
| `P` の配列かタプルをフィールドに持つ、`deriving` のレコードの `==`・`Display.display`・`Hash.hash` | 受理 | `E1029`（フィールドが `P` そのもの） |
| std の本体が上の式を使う呼び出し: `Array.equal`、キーや要素がタプルの `Array.containsr`・`Array.sort`・`Map.insert`・`HashMap.insert` | 受理 | `E1029`（キーや要素が `P` そのもの） |
| ジェネリックな `pure def show :: Display<'a> => ref 'a -> string = \x -> $"{x}"` を、`P` で呼ぶ | 受理 | `E1029`（本体が `Display.display x`） |
| 上の式を、`pure def` の中のラムダ、`pure (ref P -> string)` の値、純粋な class メソッドの実装、`pure def` の中の `Parallel.map` のコールバック、`Domain.run` の閉包に書いた形 | 受理 | `E1029`・`E1038` |

- 見つけ方: 関数の呼び出し・`|>`・`new`・文字列補間・要素ごとの比較を持つ、2 つか 3 つの関数のプログラム 850,404 個を Lean 4 で列挙し、`scan_body` の規則と実行を比べました。今の規則が受理し、実行すると効果が起きるプログラムは 23,880 個です。GA64 の修正の後の規則でも、補間と比較を通る 10,892 個が残り、この 2 種類にも辺を張ると 0 個になります。モデルの判定は、再帰のない 6,496 個でコンパイラと同じでした。反例の核だけを取り出したモデルが [GC78-appendix-model.md](GC78-appendix-model.md) にあります。

## 進め方

1. `src/pure_rules.rs` の `scan_body` で、`K::Call` の処理（714〜778 行）を、呼ばれる関数値・引数の列・引数の数・位置を受け取る補助関数に分け、次の関数値にも使います。
   - `K::StructuralCompare` の 3 つ目以降（引数 2 つ）と、`K::StructuralHash`・`K::StructuralDisplay` の 2 つ目以降（引数 1 つ）。
   - `K::Interpolated` の `hole.method`（引数 1 つ。`hole.custom` が真なら、書式の文字列を加えた 2 つ）。

   `src/llvm_concurrency.rs` の `visit_expr` は、同じ式のメソッドを既に呼び出しとして扱っているので、手本になります。std の関数と `deriving` の実装の本体も同じ走査を通るので、上の表の下の行は、この変更だけで直ります。
2. GA64 も、同じ補助関数を `|>` と `new` の初期化の関数に使います。先に入れるほうが補助関数を作り、後のほうは呼び出す式を足します。どちらかだけでは、もう一方の書き方の抜けが残ります。両方を入れれば、呼び出しとして調べる式はそろいます。`src/effects.rs` が関数値の呼び出しとして扱う式は `K::Call`・`K::Parallel`・`K::NewArray`・`K::NewList` と、`|>` の `K::Binary` だけで、演算子・`Index`・アクティブパターンのインスタンスは `K::Call` になるので、今も拒否されます。
3. 関数への参照（`K::Function`・`K::Closure`）をすべて辺にする、A19 の「落とし穴」に書かれた方法は選びません。`tests/pure_functions.rs` の `io_construction_is_deferred_but_execution_and_eager_captures_are_not` が受理を決めている `IO.map (\value -> { Debug.print (ref value); () }) (IO.pure 1)` が拒否されるからです（付録の `references_are_not_calls`）。
4. `docs/architecture/04-ownership-and-lowering.md` の上の文を消し、「純粋性の検査」に、呼び出しとして調べる式の一覧を足して、`node scripts/gen-docs.mjs` を実行します。`docs/stability.md` の「既知の例外」に、副作用のあるインスタンスを `pure def` の補間や比較で使うプログラムが `E1029` になることを書きます。`tsuzuri-docs` は、`functions.md` の禁止される操作の表に、補間と比較が呼ぶ要素のインスタンスも含まれることを足します。
5. 回帰テスト: `tests/pure_functions.rs` に、上の表の書き方のそれぞれについて、副作用のあるインスタンスでは `E1029`、純粋なインスタンスでは受理になるテストを足します。`tests/domain.rs` の `domain_rejects_each_rule_with_e1038` に、再現プログラム 2 の閉包を足します。

## 受け入れ条件

- [x] 再現プログラム 1 の `text` と `digest` のどちらか 1 つだけを残した 2 つのプログラムが、どちらも `E1029` になり、診断に `uses shared mutable state ('Atomic.fetch_add') (through` を含む。
- [x] 再現プログラム 2 が `E1038`（`domain_body_not_pure`）になる。
- [x] 「同じ原因のほかの形」の表の書き方が、すべて `E1029` か `E1038` になる。
- [x] 同じ表の書き方で、`P` のメソッドが純粋なもの（`Atomic` を使わないもの）は、すべて今と同じく受理される。`P` の代わりに `i64`・`f64`・`string`・`utf8string`・`BigInt`・`d128`・`[i64]`・`Maybe<i64>`・`Result<i64, string>`・`(i64 | string)` を使った、`$"{x}"`・`==`・`<`・`Hash.hash` も同じ。
- [x] `IO.map (\value -> { Debug.print (ref value); () }) (IO.pure 1)` を返す `pure def` が受理される。
- [x] `tests/pure_functions.rs`・`tests/domain.rs` が通過する（`gpu`・`parallel` を含むワークスペース全体 T2 は統合 Phase 2 で実行）。

## 実装と検証（2026-12-24）

- **変更内容**:
  - `src/pure_rules.rs`: `Scanner::scan_body` で、GA64 で抽出した `Scanner::check_call` を `K::StructuralCompare`（インデックス 2 以降、引数 2 つ）、`K::StructuralHash`・`K::StructuralDisplay`（インデックス 1 以降、引数 1 つ）、`K::Interpolated`（各 `hole.method`、`custom` が真なら引数 2 つ・偽なら引数 1 つ）へ適用。
  - `docs/architecture/04-ownership-and-lowering.md`: `### 純粋性の検査` のみに、`Scanner::check_call` が検査する式の一覧を追記（`### 匿名共用体（A24・A25）` 付近の古い記述「`StructuralCompare` を使うタプルの比較は要素のインスタンスを辿りません」は行非重複制約のため未変更。統合 Phase 2 で更新対象）。
  - `docs/stability.md`: 「既知の例外」に GC78 の影響を追記。
  - テスト追加: `tests/pure_functions.rs`（`interpolation_and_structural_operations_check_element_instances`）、`tests/domain.rs`（`domain_rejects_impure_interpolation_display`）。
- **検証結果（T0/T1）**:
  - 再現確認（修正前 HEAD）: 上記 2 テストが失敗（副作用のある `Display`/`Hash` を誤って受理）することを確認。
  - `cargo fmt --all -- --check`: OK
  - `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: OK
  - `cargo test --locked --test suite_types pure_functions`: 35 passed; 0 failed
  - `cargo test --locked --test suite_concurrency domain`: 13 passed; 0 failed
  - ワークスペース全体 T2（`gpu`・`parallel` 含む）は統合 Phase 2 で実行予定。
- **変更ファイル**: `src/pure_rules.rs`, `tests/pure_functions.rs`, `tests/domain.rs`, `docs/architecture/04-ownership-and-lowering.md`, `docs/stability.md`, `_features/_completed/GC78-pure-check-misses-element-instances.md`, `_features/_completed/GC78-appendix-model.md`

## 対象外

- `|>` の右辺と、`new [T] (n, f)`・`new [|T|] (n, f)` の初期化の関数（[GA64](GA64-pure-rules-pipe-and-comprehension-bypass.md)）。
- `pure def` の名前をコールバックに渡したときの拒否（GB19）。
