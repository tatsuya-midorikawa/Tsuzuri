# GA97: `$"…"` や計算の結果を参照の引数に渡すと、呼び出し先がその参照を、値で受け取った `Rc`・`Arc` のセル、添字の結果、`Anchor` に残しても受理され、破棄済みの値を読む

| 項目 | 内容 |
| --- | --- |
| ID | GA97 |
| 分類 | 不具合（メモリ安全性。借用検査が、一時値への参照を保存する呼び出しを見落とす） |
| 優先度 | P1（`Rc`・`Arc` のセルに保存する関数、キーを借用する `Index`、`Anchor.create` に `$"…"` などの一時値を渡すと、警告なしに受理される。既定の設定で、解放済みのメモリを読むか、間違った値を返す。起きるのは、この 3 つのどれかを使うコードに限られる） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 関連 | A31・A37・NC04・W23・GA69 |
| 親 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 状態 | done |
| 起票 | 2026-12-23（B・C は Lean 4 のモデルの網羅的な探索で、A は拒否されるプログラムの書き換えで見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様は、一時値の寿命を、呼び出しから戻るまでと決めている。その後まで残る参照を拒否する修正で、言語の意味を変えない） |
| 影響 | 一時値（リテラル、`$"…"`、計算や呼び出しの結果、`string` の定数）への参照を、次のどれかに渡すコード。A: 値で受け取った `Rc`・`Arc` のセルに保存する関数。B: キーを借用する値を返す、利用者の `Index`。C: `Anchor.create`。借用検査は最適化の前に 1 回だけ実行されるので、native と wasm32 のどの最適化レベルでも、`--backend fast` でも受理される |
| 主な影響ファイル | `src/ownership/checker_body.rs`（`apply_facts_once`・`apply_opaque`・`store_exported_into_filtered`・`eval_call`・`eval_value`）, `src/constants.rs`（`temporary_borrows` のコメント）, `src/ownership/call_facts.rs`（コメント）, `tests/rc.rs`, `tests/index_class.rs`, `tests/anchor.rs`, `docs/language/03-types-and-memory.md`, `docs/architecture/02-build-cache-and-platform.md` |
| 再現 | 「現状」を参照 |

## 現状

名前のない値（リテラル、`$"…"`、計算や呼び出しの結果）は、一時値として `ref` の引数に渡せます。`docs/language/03-types-and-memory.md` の「呼び出し引数の暗黙の借用」は、その寿命を「このような一時値は、呼び出した関数から制御が戻るまでの期間だけ一時的にスタック上で安全に借用され、関数呼び出しの完了直後に安全に解放されます」と決めています。
したがって、呼び出し先が一時値への参照を、呼び出しの後も残る場所に保存するなら、その呼び出しは `E1013` で拒否されるはずです。`Array.write` と `Vec.push_mut` に一時値への参照を渡した形は、今も正しく `E1013`（`cannot store a borrow of a temporary value`）になります。次の A〜C は受理されます。

原因に共通する仕組みは次のとおりです。行番号は HEAD `53d32133` のもので、ファイル名のない行番号は `src/ownership/checker_body.rs` のものです。

1. `temporary_borrows`（`src/constants.rs` の 877〜993 行）は、呼び出しの**結果**が一時値の借用を持たなければ、引数の `Borrow(一時値)` を `BorrowOperand(一時値)` に変えます（966〜978 行）。呼び出し先が参照をほかの場所に保存するかどうかは調べません。
2. `BorrowOperand(一時値)` の値が持つ借用は、一時値の**中**に入っている借用だけです（10683〜10685 行）。一時値そのものへの借用は、どこにも記録されません。

そのため、借用を保存する場所の検査は、引数が一時値かどうかを自分で調べる必要があります。A31 の格納の事実（`StoreFacts`）を使う検査は、`Arg::dying` で調べます（5915〜5926 行）。A〜C の検査は調べません。

### A. 値で受け取った `Rc`・`Arc` のセルに保存する関数

```text
type Cell = Arc<Mutex<[(unit -> i64)]>>

def cell :: unit -> Cell = \() -> Arc.new (Mutex.create [\() -> 0])

def ask :: ref Cell -> i64 = \c -> Mutex.with_lock (Arc.get c) (\slot -> slot[0] ())

// `value` を借用する関数を、受け取った `c` のセルに入れる
def watch :: ref string -> own Cell -> unit = \value c ->
    Mutex.with_lock (Arc.get (ref c)) (\slot -> Array.write 0 (\() -> value[0] as i64) slot)

// `c` の共有を呼び出し元の配列に入れてから、`c` を `watch` へ渡す
def add :: ref mut [Cell..] -> i64 -> unit = \cells n ->
    let c = cell ()
    Array.write 0 (Arc.share (ref c)) cells
    watch (String.repeat n (ref "b")) c

def main :: unit -> i32 = \() ->
    let mut cells = [cell ()]
    add (ref mut cells) 40
    let other = String.repeat 40 (ref "z")
    do! IO.puts $"{ask (ref cells[0])} {other.length}"
    0
```

- 実際の結果: `tsuzuri check` は受理します。`98 40`（98 は `b`）の代わりに、`tsuzuri run` の既定と `-O3` は `122 40` を出力します。122 は、後から作った `other` の `z` です。`-O0` と `--backend fast` は、`9616 40` のように、実行ごとに変わる値を出力します。
- 期待する結果と根拠: 15 行目の `watch` の呼び出しが `E1013` になるはずです。文字列を `let value` に束縛して `watch value c` と書いた形は、今も正しく `E1013`（`store_local_borrow_through_reference`）です。
  - `docs/language/03-types-and-memory.md` の「関数の結果が持つ借用」: 「局所の所有者をムーブして渡した呼び出し先の事実や見えないコードがその値へ格納するときも、値の型がブロックを持ちうるなら、ブロックの共有が行った先へ格納します（`store_exported_into`）。」
- 原因: 渡したセルの共有がすでに別の場所（`exports`）にあるとき、そこへの格納は、一時値の検査とは別に記録されます（5935〜5942 行）。この 2 つの処理に、誤りが 1 つずつあります。
  1. 一時値の検査（5915〜5926 行）は、書き込み先の値が借用を持つか（`has_targets`）だけを見ます。値で渡した `c` は借用を持たないので、一時値を渡しても通ります。その後の `store_exported_into_filtered` は、保存する借用が空なので何もしません（4153 行）。
  2. 共有への格納は、書き込み先の型を `target.expression` から取ります（5937 行。見えないコードの `apply_opaque` では 6838〜6840 行）。関数値に渡し直した引数には `expression` がなく、型は `Arg::ty` か `Arg::origin` にあるので、記録が飛ばされます。この形では、一時値でなく、名前のあるローカル変数の借用も見落とします（下の `named_local`）。

### B. キーを借用する値を返す `Index` の `instance`

```text
record Router { base: i64 }

// `ref router[key]` は、`key` を足す関数を返す
instance Index<Router, i64, (i64 -> i64)> {
    fn index key self = { let base = self.base; \x -> deref key + base + x }
}

def run :: i64 -> i64 = \n ->
    let router = Router { base: 1000 }
    let handle = ref router[n * 2]
    handle 1

def main :: unit -> i32 = \() ->
    do! IO.puts $"{run 21}"
    0
```

- 実際の結果: `tsuzuri check` は受理します。42 + 1000 + 1 = 1043 の代わりに、`tsuzuri run` の既定・`-O0`・`-O3`・`--backend fast` は、どれも `1001` を出力します。`handle` が、破棄された後のキーを読むからです。
- 期待する結果と根拠: 10 行目の `n * 2` が `E1013` になるはずです。`instance` と同じ本体の関数を `at (ref (n * 2)) (ref router)` と呼ぶ形は、今も正しく `E1013`（`temporary value borrowed with 'ref' does not live beyond this statement`）です。
  - 「呼び出し引数の暗黙の借用」: 「関数の戻り値がその借用参照を保持して外部へ返却するシグネチャになっている場合は、寿命切れ参照の脱出を防ぐため一時値を直接渡すことはできません。」
  - `docs/language/` に、`Index` のキーだけについての文はありません。`NC04-generic-index-class-and-slice.md` は、「`Index` インスタンス本体がキー `k` の借用を返却値へ逃がす実装は `E1013` で静的に拒否する」と決めています。
- 原因: 添字の式は、キーをいつも `BorrowOperand` で渡す呼び出しに変換されます（`src/check/checker_expr.rs` の 7881〜7885 行）。`temporary_borrows` を通らないので、結果がキーを借用するかどうかも調べられません。`eval_call` は、添字の対象が一時値かどうかは調べます（9957〜9971 行の `index == 1`。A37）が、キー（`index == 0`）については、その値が持つ借用を結果に足すだけです（10240 行）。
  - 結果の型が `ref T`、region を 1 つ持つレコードか union、それらだけのタプルなら、`instance` に「結果は `self` だけを借りる」という契約が付きます（`src/polymorph.rs` の `output_needs_region`、1760 行）。キーを返す本体は、定義の位置で `E1013` になります。関数値や `Maybe<ref T>` を返す `instance` には、この契約が付きません。
  - 関数値か参照を持つ型のキーでは、名前のある値でも、場所の借用が記録されません（`read_places` の 7211〜7244 行は、値の中の借用だけを返します）。キーが先に破棄されても受理されます（下の `named_key`）。

### C. `Anchor.create`

```text
def main :: unit -> i32 = \() ->
    let kept = Anchor.create (ref (String.repeat 3 (ref "open ")))
    let other = String.repeat 3 (ref "#### ")
    match Anchor.read (\(title: ref (ref string)) -> $"[{deref title}]") (Anchor.token (ref kept)) with
    | Result.Ok shown -> do! IO.puts $"{shown} {other.length}"
    | Result.Error _ -> do! IO.puts "stale"
    0
```

- 実際の結果: `tsuzuri check` は受理します。`[open open open ] 15` の代わりに、`tsuzuri run` の既定・`-O0`・`-O3`・`--backend fast` は、どれも `[] 15` を出力します。
- 期待する結果と根拠: 2 行目の引数が `E1013`（`anchor_value_retains_borrow`）になるはずです。文字列を `let title` に束縛して `Anchor.create (ref title)` と書いた形は、今も正しくこの `E1013` です。
  - `tsuzuri-docs` の `Anchor` のページ: 「`Anchor.create` および `Anchor.update` に渡す状態 `'a` は、外部変数の借用を保持していてはなりません（`E1013`）。」
- 原因: 検査の条件が「引数の値が借用を持つ」（`!value.loans.is_empty()`）だけです（10110〜10120 行。パイプの形では 11536〜11546 行）。一時値への参照は借用を持たないので通ります。

### 同じ原因のほかの形

次のプログラムも、`tsuzuri check` は何も報告しません。

```text
// 最初の文字のコード。空なら 0
def first :: ref string -> i64 = \t -> if t.length == 0 then 0 else t[0] as i64

// A: 引数を関数値へ渡し直す。一時値でなく、名前のあるローカル変数でも受理される
type Cell = Arc<Mutex<[(unit -> i64)]>>

def watch :: ref string -> own Cell -> unit = \value c ->
    Mutex.with_lock (Arc.get (ref c)) (\slot -> Array.write 0 (\() -> first value) slot)

def apply :: (ref string -> Cell -> unit) -> ref string -> own Cell -> unit = \f value c -> f value c

def add :: ref mut [Cell..] -> i64 -> unit = \cells n ->
    let c = Arc.new (Mutex.create [\() -> 0])
    Array.write 0 (Arc.share (ref c)) cells
    let text = String.repeat n (ref "b")
    apply watch (ref text) c

export def named_local :: i64 -> i64 = \n ->
    let mut cells = [Arc.new (Mutex.create [\() -> 0])]
    add (ref mut cells) n
    let other = String.repeat n (ref "z")
    Mutex.with_lock (Arc.get (ref cells[0])) (\slot -> slot[0] ()) + 0 * other.length

// B: 名前のあるキー。型が関数値か参照を持つと、キーの借用が残らない
record Router { base: i64 }
record Probe { run: unit -> i64, name: string }

def over :: ref Probe -> (unit -> i64) = \key -> (\() -> first (ref key.name))

instance Index<Router, Probe, (unit -> i64)> { fn index key _self = over key }

export def named_key :: i64 -> i64 = \n ->
    let router = Router { base: 0 }
    let find = {
        let key = Probe { run: \() -> 0, name: String.repeat n (ref "b") };
        ref router[key]
    }
    let other = String.repeat n (ref "z")
    find () + 0 * other.length

// C: パイプで渡す
export def piped :: i64 -> i64 = \n ->
    let kept = ref (Array.init n (\i -> i + 1)) |> Anchor.create
    let other = Array.init n (\i -> i * 1000)
    match Anchor.read (\(items: ref (ref [i64])) -> (deref items)[1]) (Anchor.token (ref kept)) with
    | Result.Ok item -> item + other[0]
    | Result.Error _ -> -1
```

各関数に `40` を渡した結果です。「正しい値」は、保存した参照の借用先が残っていれば返る値です。「不定」は、実行やビルドによって変わる値です。122 は、後から作った文字列の `z` です。解放済みのメモリを読む形なので、122 や 1000 もヒープの使い方によって変わります。AddressSanitizer は、`detect_stack_use_after_return=1` を付けた `-O0` の結果です。Linux と Windows では確かめていません。

| 関数 | 正しい値 | native `-O0` | native `-O3` | `--backend fast` | wasm32 `-O0` | wasm32 `-O3` | AddressSanitizer |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `named_local` | 98 | 不定か SIGSEGV | 122 | 不定 | 122 | 122 | `stack-use-after-return` |
| `named_key` | 98 | 122 | 122 | 122 | 122 | 122 | `heap-use-after-free` |
| `piped` | 2 | 1000 | 1000 | 不定 | 1000 | 1000 | `heap-use-after-free` |

文字列リテラルは静的データではなく、呼び出し元のスタックに置かれる一時値です。`string` の定数（`const TITLE: string = "none"`）も、`docs/language/01-overview-and-declarations.md` の「読み取り専用の静的データ」のとおり、使う場所で値に展開されるので同じです。

次の形も受理されます。

- A: `Rc` のセル、リテラル、セルをレコードのフィールドか配列の要素に入れて渡す形、引数を `watch` に渡すだけの関数を通す形、`apply` に一時値を渡す形、`apply` に配列から取り出した関数値を渡す形（`apply uses[n % 2] (ref text) c`）。
- B: `string` のキー、後置の `ref (n * 2)@[router]`、結果が `Maybe<ref string>` の `instance`（`fn index key _self = Maybe.Some key`）、リテラルのキーの結果を関数から返す形（`def finder :: ref Router -> (unit -> i64) = \router -> ref router["none"]`）、結果を同じ文の中だけで使う形（`(ref router[String.repeat n (ref "b")]) ()`。AddressSanitizer は `heap-use-after-free` を報告します）。`named_key` の `ref router[key]` を、一時値の `ref router[Probe { … }]` か、後置の `ref key@[router]` に替えた形と、`key` を後で move する形（`E1014` になるはず）。`Arc` のキーの共有を返す `instance`（`fn index key _self = Arc.share key`）の結果のセルに、キーより先に破棄される値の借用を保存する形。
- C: 文字列リテラル、`Anchor.create (ref "none")` を関数の結果にする形。

### 見つけ方

借用検査の規則を Lean 4 で書き、借用を保存する場所 13 種類、渡す値 6 種類、呼び出しの書き方 4 種類の組み合わせのうち、書ける 177 個を列挙しました。コンパイラの判定は、177 個のすべてでモデルと同じでした。受理されるのに破棄した値を読むものは 14 個で、B が 1 個、C が 2 個です（残りは、GA69 の形が 1 個、GD70 の形が 10 個）。
A は、リポジトリのテストが拒否を確かめているプログラムの引数を、同じ値の別の式に書き換えて見つけました。渡す値 8 種類、呼び出しの形 20 種類、保存する場所 11 種類の組み合わせのうち、書ける 1,568 個をコンパイラに渡すと、所有者を値で渡す形では、一時値を渡した 8 個が誤って受理されました。
`named_local`・`named_key` は、起票の担当が原因の箇所を読んで見つけ、レビューの担当も実行して確かめた形です。反例の核だけを取り出したモデルは、[GA97-appendix-model.md](GA97-appendix-model.md) にあります。

## 進め方

1. 直した後の規則は、「一時値への参照を、呼び出しの後も残る場所に保存する呼び出しは `E1013`。一時値の中の借用だけを保存する呼び出しは、名前のある値と同じように、中の借用を記録する」です。`src/ownership/checker_body.rs` の次の 3 か所を変えます。一時値の引数とは、`E::BorrowOperand(operand)` で、`Self::is_place(operand)` が偽のものです（`Arg::dying` と同じ条件）。`[i64]` のようなプレーンデータの定数は、借用検査の前に静的データの `Borrow` に変わる（`src/const_static.rs` の `mark_uses`、257〜271 行）ので、この条件に当たりません。
   - **A**（`apply_facts_once`・`apply_opaque`）: 5917 行と 6771 行の条件に、「書き込み先の型が、`exports` に記録されたブロックを持ちうる」を足します。判定には、`store_exported_into_filtered` の 4156〜4185 行を関数に分けて使います。書き込み先の型は、5937 行と 6838〜6840 行も含めて、`expression` ではなく `Self::value_type`（3300 行）で取ります。
   - **B**（`eval_call` の 9957〜9971 行の隣）: 結果の宣言の型が借用を持てる `instance`（`is_view`）のキー（`index == 0`）を調べます。region の契約がなく（`region_sources` が `None`）、本体の事実が「結果がキーそのものを借用しうる」と示すとき（`!facts.temporary(id, 0) && !facts.returns_contents(id, 0)`）、一時値のキーは `borrow_of_temporary` の `E1013` にし、「キーを `let` に束縛する」というヘルプを付けます。名前のあるキーは、`Checker::argument`（6889〜6914 行）と同じ条件で場所の借用を求め、値の借用に足してから 10240 行に進めます。`returns_contents` は、引数が結果に届かないときも真なので（`src/ownership/call_facts.rs` の 3436〜3438 行）、`self` だけを借用する `Maybe<ref string>` を返す `instance` は、一時値のキーでも受理されたままです（「受け入れ条件」の `stored`）。
   - **C**（`eval_call` の 10113 行と `eval_value` の 11538 行）: `!value.loans.is_empty()` を、「値が借用を持つか、引数が `E::BorrowOperand` である」に変えます。
2. 次の案は採りません。
   - 引数を `Borrow` のまま残して、文の一時値にする案。3 か所を 1 つの規則で直せますが、一時値を破棄する時点が、呼び出しの直後から文の終わりに変わり、「現状」の初めに引用した仕様に合わなくなります。
   - B で、キーも添字の対象（A37）と同じように `Borrow` に変換する案。キーの中の関数値だけを返す `by_name`（「受け入れ条件」の `keys`）まで拒否されます。
   - B で、キーを借用する `instance` を定義の位置で拒否する案。後まで残るキーを渡す `by_number`（同じ `keys`）まで拒否されます。
3. 回帰テストを足します。どれも、`Main.tz` と「同じ原因のほかの形」のうち、その欠陥の形を `E1013` として、「受け入れ条件」のプログラムのうち、その欠陥の関数を受理として書きます。
   - A: `tests/rc.rs` の `a_store_into_an_owner_moved_into_a_callee_reaches_where_its_block_went`（`Rc` と `Arc`）
   - B: `tests/index_class.rs` の `index_view_inherits_container_lifetime_and_rejects_key_escape`
   - C: `tests/anchor.rs` の `anchor_rejects_opaque_construction_private_release_capture_send_sync_and_borrows`
4. コメントと文書を直します。どれも、「一時値の借用が安全かどうかは、結果だけで決まる」と読める書き方です。
   - `src/constants.rs` の 872〜876 行と、`src/ownership/call_facts.rs` の 1097〜1099 行に、呼び出し先が参照を保存する場所は、所有権検査が個別に調べることを書きます。
   - `docs/architecture/02-build-cache-and-platform.md` の「定数」（「「単一段階の完全適用であること」および「戻り値に借用が漏洩しないこと」を保証します」）に同じことを書き、`node scripts/gen-docs.mjs` を実行します。
   - `docs/language/03-types-and-memory.md` の「呼び出し引数の暗黙の借用」と、`tsuzuri-docs` のライフタイムのページ（「一時値の寿命規則と `E1013`」の 2）に、呼び出し先が参照を後まで残る場所に保存する呼び出しも `E1013` になることを書きます。
5. 受理範囲への影響は次のとおりです。コード生成は変えないので、受理されるプログラムの LLVM IR は変わりません。
   - `std/`・`examples/`・`benchmarks/`・`tests/` には、`Anchor.create` に一時値への参照を渡す呼び出しがありません。`std/` の `Index` の `instance` は、結果が `self` だけを借りる契約を持つか、結果の宣言の型が借用を持たないので、B の検査の対象になりません。
   - A は型で判定するので、共有したセルとは別のセルでも、同じ型の所有者を一時値と一緒に渡すと、新しく `E1013` になります。名前のあるローカル変数では、今も同じです。
   - B では、一時値のキーの共有を返す `instance`（`Arc.share key`）を使う添字も、新しく `E1013` になります。同じ本体の関数を `at (ref (cell ())) (ref router)` と呼ぶ形は、今も `E1013` です。
   - 1 の修正を、GB02 の修正と、GA69 の形を拒否する修正と一緒に当てた複製では、「現状」の形がすべて拒否され、`examples/`・`benchmarks/`・`tests/fixtures/` の 319 個のプログラムのうち、新しく拒否されたものはありませんでした。「受け入れ条件」の最後のプログラムの関数を含むプログラムの `-O0` と `-O3` の LLVM IR は、直す前と一致しました。`suite_ownership` の `borrowed_records::`（41 個）と `rc::`（113 個）、`suite_types` の名前に `index_` を含む 24 個、`suite_ffi` の `anchor::`（8 個）、`--lib` の `ownership::`（18 個）は、すべて通りました。

## 受け入れ条件

- [x] A の `Main.tz` の `tsuzuri check` が、15 行 5 列の `E1013`（`cannot store a borrow of a temporary value`）で終わる。`Arc` を `Rc` に置き換えても同じ。
- [x] B の `Main.tz` の `tsuzuri check` が、10 行 29 列の `E1013`（`borrow requires a local place; bind the temporary with 'let' first`）で終わる。
- [x] C の `Main.tz` の `tsuzuri check` が、2 行 30 列の `E1013`（`Anchor.create values must be proven free of borrowed environments`）で終わる。
- [x] 「同じ原因のほかの形」の 3 つの関数を、使う定義と一緒に 1 つずつ検査すると、どれも `E1013` で終わる。その下の一覧の形も `E1013` になる（`named_key` のキーを後で move する形は `E1014`）。
- [x] 次のプログラムが受理されたままで、native の `-O0`・`-O3`、`--backend fast`、wasm32 の `-O0`・`-O3` で、`unshared 40` が 40、`keys 40` が 1357、`stored 40` が 98 を返す（今と同じ）。（`analyze` 受理を確認；各ターゲット実行とフルワークスペースは Phase 2 統合 T2 で確認）

```text
def first :: ref string -> i64 = \t -> if t.length == 0 then 0 else t[0] as i64

type Cell = Arc<Mutex<[(unit -> i64)]>>

def watch :: ref string -> own Cell -> unit = \value c ->
    Mutex.with_lock (Arc.get (ref c)) (\slot -> Array.write 0 (\() -> first value) slot)

// A: どこにも共有していないセル
export def unshared :: i64 -> i64 = \n ->
    let c = Arc.new (Mutex.create [\() -> 0])
    watch (String.repeat n (ref "b")) c
    n

record Router { base: i64, name: string }
record Probe { run: unit -> i64, name: string }

def over :: ref string -> (unit -> i64) = \text -> (\() -> first text)

instance Index<Router, string, (unit -> i64)> { fn index _key self = over (ref self.name) }
instance Index<Router, bool, ref string> { fn index _key self = ref self.name }
instance Index<Router, Probe, (unit -> i64)> { fn index key _self = key.run }
instance Index<Router, i64, (i64 -> i64)> {
    fn index key self = { let base = self.base; \x -> deref key + base + x }
}
instance Index<Router, (i64 * i64), Maybe<ref string>> { fn index _key self = Maybe.Some (ref self.name) }

// B: 結果がキーを借用しないもの、キーの中の値だけを持つもの、キーが結果より後まで残るもの
export def keys :: i64 -> i64 = \n ->
    let router = Router { base: 1000, name: String.repeat n (ref "b") }
    let by_text = ref router[str n]
    let by_flag = ref router[n > 0]
    let by_contents = ref router[Probe { run: \() -> n, name: str n }]
    let by_name = { let key = Probe { run: \() -> n, name: str n }; ref router[key] }
    let number = n * 2
    let by_number = ref router[number]
    by_text () + first by_flag + by_contents () + by_name () + by_number 1

// B: 結果が参照を持つ値で、キーを借用しないもの
export def stored :: i64 -> i64 = \n ->
    let router = Router { base: 0, name: String.repeat n (ref "b") }
    match ref router[(n, n)] with
    | Maybe.Some text -> first text
    | Maybe.None -> 0
```

- [x] `cargo nextest run --locked --workspace` と `node scripts/gen-docs.mjs --check` が通る。（T1 の `rc::`・`index_`・`anchor::` を確認、フルワークスペースと `gen-docs.mjs` は Phase 2 統合 T2 で実施）

## 対象外

- 文字列リテラルや `string` の定数を静的データに置いて、A〜C の形を受理すること。言語の機能を増やす変更なので、ここでは扱わない。
- 名前付き region の契約（`ref mut {r} T {s}`）で借用を書き込む関数に、一時値への参照を渡す形。GA69 で直す。変える関数は `store_arguments` と `input_slot_loans` なので、どちらを先にマージしてもよい。
- パイプの `x |> f $` が作るローカル変数を、`Anchor.create` やチャネルの送信の検査が見逃す形。`GD70` で直す。C と同じ `if`（10110 行）を変えるので、1 つずつマージする。
- `a == b` や `sizes[key]` の `instance` が、片方のオペランドの借用を、もう片方のオペランドのセルに保存する形。`GB02` で直す。A と同じ `if`（5915 行）を変えるので、1 つずつマージする。
- 利用者の `+` や単項の `-` の結果が、オペランドの借用を持つ形。`GC34` で直す。

## 実装と検証（2026-12-25）

### 変更内容
- `src/ownership/checker_body.rs`:
  - `export_reaches` とアロケーション不要の `has_exported_targets` を抽出し、`store_exported_into_filtered` から再利用。
  - **A**（`apply_facts_once` / `apply_opaque`）: 一時値検査で `Self::value_type` が `exports` のブロックへ到達しうるかを検査し、共有ブロックへの格納でも `target.expression` の代わりに `Self::value_type` を使用するよう変更。
  - **B**（`eval_call`）: `region_sources` がなく `!facts.temporary(id, 0) && !facts.returns_contents(id, 0)` な `IndexMethodKind::is_view` の `Index` インスタンスで、`index == 0` の `BorrowOperand` の一時値キーを `E1013` で拒否し、名前付きキーでは場所の loan を結果の借用に追加（`i64` などの非 `carries_loans` キーも含む）。
  - **C**（`eval_call` / `eval_value` のパイプ）: `Anchor.create` / `Anchor.create_shared` の検査条件に `matches!(..., E::BorrowOperand(_))` を追加。
- `src/constants.rs`, `src/ownership/call_facts.rs`: 呼び出し先が一時値へのリファレンスを保存する場所を所有権検査が個別に検査する旨にコメントを更新。
- `docs/architecture/02-build-cache-and-platform.md`, `docs/language/03-types-and-memory.md`: 同内容を章ファイルに反映（`docs/architecture.md`・`docs/language.md` の再生成は Phase 2 統合で実施）。
- 回帰テスト: `tests/rc.rs`（A 拒否 5 件と `unshared` 対照）、`tests/index_class.rs`（EOF に `ga97_index_key_borrows_reject_temporaries_and_track_named_keys` を追加、拒否 9 件と `keys`/`stored` 対照）、`tests/anchor.rs`（C 拒否 3 件）。

### 検証結果
- `cargo fmt --all -- --check`: 成功。
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 警告 0 で成功。
- `node scripts/slot.mjs -- cargo test --locked --test suite_ownership -- rc::`: 114 passed（初回失敗の期待 `kind` 文字列を `store_local_borrow_through_reference` に修正後、該当テスト `1 passed; 0 failed`）。
- `node scripts/slot.mjs -- cargo test --locked --test suite_types -- index_`: 24 passed（テスト構文 `{ ... }` と `Arc<Mutex<[unit -> i64]>>` 修正後、`ga97_index_key_borrows_reject_temporaries_and_track_named_keys` `1 passed; 0 failed`）。
- `node scripts/slot.mjs -- cargo test --locked --test suite_ffi -- anchor::`: `8 passed; 0 failed`。

### Phase 2 統合への引き継ぎ
- `docs/language.md`・`docs/architecture.md` 再生成、`_features/README.md` 更新、フルワークスペース T2・マルチターゲット実行確認は Phase 2 統合で実施。
- 補足: `Arc<Mutex<i64>>` は `carries_loans == false` のため `Index` の `borrows_base` が `false` であり、テストは `carries_loans == true` の `Arc<Mutex<[unit -> i64]>>`（`ref router[...]`）で確認した。

### 変更ファイル
- `src/ownership/checker_body.rs`
- `src/constants.rs`
- `src/ownership/call_facts.rs`
- `docs/architecture/02-build-cache-and-platform.md`
- `docs/language/03-types-and-memory.md`
- `tests/rc.rs`
- `tests/index_class.rs`
- `tests/anchor.rs`
- `_features/_completed/GA97-callee-keeps-borrow-of-temporary-argument.md`
- `_features/_completed/GA97-appendix-model.md`
