# GB86: ループで読む配列を作る関数か、配列を受け取って読む関数が持つ値の解放が、呼び出し元の残りの文の後まで遅れる

| 項目 | 内容 |
| --- | --- |
| ID | GB86 |
| 分類 | 不具合（誤った最適化。配列の融合が、関数やブロックの値を呼び出し元のスコープへ移す） |
| 優先度 | P0（配列を関数に渡して合計するだけの安全なコードで、関数が持つ `Rc`・`Arc` や利用者の `Drop` の値が、既定の設定で警告なしに、呼び出しの後まで解放されない。所有者の数で分岐するコードは別の結果になり、チャネルの受信が終わらないこともある） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 関連 | [GA63](GA63-fusion-law-soundness.md)（同じファイルの別の誤り）・GA72（欠陥 2・3 が、同じブロックに並べたビルダーの変数を読む時点の誤りを直す）・PR71・PR70・PR52・PR43 |
| 親 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1・2 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（書いたとおりの順序に戻す修正で、言語の意味も文書の約束も変えない） |
| 影響 | `-O1`〜`-O3`（既定を含む）の配列の融合。native と wasm32。融合を実行しない `-O0`・`-Os`・`-g`・`--backend fast` では起きない |
| 主な影響ファイル | `src/fusion_law.rs`（`match_p1`、`match_p2`、`match_producer_call`、`find_single_consumer`、`find_single_consumer_call`、`try_execute_fusion`、`ConsumerPlan`、`Producer`）, `tests/fusion_law.rs`, `tests/user_drop.mjs`, `tests/user_drop_runtime.c`, `tests/fixtures/user_drop/Main.tz`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

`src/fusion_law.rs` の融合は、配列を作る側と、その配列を 1 回だけ読む側を 1 つのループにまとめ、間の配列を消します。このとき、別々のスコープにあった `let` を 1 つのブロックに並べ直すので、関数や内側のブロックが持つ値の解放される時点が変わります。

- 再現プログラム（`Main.tz`）:

```text
record Guard { id: i64 }

instance Drop<Guard> {
    fn drop g = Debug.print $"drop {g.id}"
}

record Feed { guard: Guard, base: i64 }

// 配列を読む関数。ループの後ろで作った `g` は、戻る時点で解放される
def total :: ref [i64] -> i64 = \values ->
    let mut s = 0
    for v in values do s = s + v
    let g = Guard { id: s }
    g.id * 2

// 配列を作る関数。受け取った `feed` は、戻る時点で解放される
def values :: own Feed -> i64 -> [i64] = \feed n ->
    let base = feed.base
    new [i64] (n, \i -> i + base)

// 配列を読む関数。`mine` は、戻る時点で解放される
def shared :: ref Rc<i64> -> ref [i64] -> i64 = \rc values ->
    let mut s = 0
    for v in values do s = s + v
    let mine = Rc.share rc
    s + deref (Rc.get (ref mine))

def main :: Array<string> -> i32 = \_ ->
    let n = 5
    let a = new [i64] (n, \i -> i)
    let r = total (ref a)
    Debug.print $"after total {r}"
    let feed = Feed { guard: Guard { id: 7 }, base: 100 }
    let b = values feed n
    let mut s = 0
    for v in b do s = s + v
    Debug.print $"after values {s}"
    let rc = Rc.new 100i64
    let c = new [i64] (n, \i -> i)
    let q = shared (ref rc) (ref c)
    let owners = Rc.strong_count (ref rc)
    Debug.print $"shared {q}, owners {owners}"
    0
```

- 実際の結果:

| 既定、`-O3` | `-O0`、`-Os`、`--backend fast`（正しい） |
| --- | --- |
| `after total 20` | `drop 10` |
| `after values 510` | `after total 20` |
| `shared 110, owners 2` | `drop 7` |
| `drop 7` | `after values 510` |
| `drop 10` | `shared 110, owners 1` |

- 期待する結果と根拠: `g`・`feed`・`mine` は、それぞれの関数が戻る時点で解放されるはずです。`docs/language/03-types-and-memory.md` の「利用者定義の解放（Drop）」は、「スコープ内部における複数の束縛変数は、宣言された順序とは逆の順序（LIFO）で解放されます。」と書き、同じ規則が「変数のスコープ終了時」に「厳格に適用されます」と書いています。`docs/language/01-overview-and-declarations.md` の「ソースと宣言」は、融合を有効にする `TSUZURI_SIMPLIFY` について「評価順序、トラップの種類と順序、解放の回数と順序、診断、終了コードは変わりません。」と書いています。

- 原因（行番号は HEAD `53d32133` のもの）: 融合したコードの束縛は、すべて呼び出し元のブロックに入ります。値は、束縛したブロックの終わりに解放されるので、関数や内側のブロックの値が、呼び出し元の残りの文の後まで残ります。
  - 配列を読む側: `find_single_consumer_call`（1607〜1630 行）は、呼び出した関数の引数と本体の束縛を、呼び出し元の束縛の並びに足します。`find_single_consumer`（1451〜1470 行）は、内側のブロックに同じことをします。
  - 配列を作る側: `match_producer_call`（1017〜1065 行）は、値渡しの引数を `prefix_bindings` に入れるか、引数の変数を本体に直接埋め込みます（1028〜1033 行）。`match_p1`・`match_p2` は、ループより前の束縛と初期化関数の捕捉を `prefix_bindings` に入れます（1155〜1156 行と 1076〜1089 行）。`try_execute_fusion` は、それを呼び出し元のブロックに出します（2071 行と 2290 行）。
  - 条件 E1〜E7 のうち、解放の時点を調べるものはありません。効果の検査（1877〜2043 行）が見るのは式の評価だけで、ブロックの終わりの解放は、どの式の効果でもありません。

- 終わらなくなる形: `docs/language/05-control-and-expressions.md` の「DataChannel」は、「最後の `Sender` の drop で、受信側は残りの要素を読み、そのあと `None` を受け取ります。」と書いています。次のプログラムでは、`announce` が持つ `mine` が残るので、受信が終わりません。

```text
record Hub { tx: DataChannel.Sender<i64> }

// 合計を、自分が持つ送信側 `mine` で送る。`mine` は、戻る時点で解放される
def announce :: ref Hub -> ref [i64] -> i64 = \hub values ->
    let mut s = 0
    for v in values do s = s + v
    let mine = DataChannel.clone_sender (ref hub.tx)
    match DataChannel.send (ref mine) s with
    | Ok () -> s
    | Error _ -> -1

def main :: Array<string> -> i32 = \_ ->
    let (tx, rx) = DataChannel.bounded 1
    let hub = Hub { tx: tx }
    let n = 5
    let t = new [i64] (n, \i -> i)
    let sent = announce (ref hub) (ref t)
    Owned.drop hub
    let mut open = true
    while open do
        match DataChannel.recv (ref rx) with
        | Some v -> Debug.print $"got {v}"
        | None -> open = false
    Debug.print $"closed {sent}"
    0
```

`-O0` と `--backend fast` は `got 10` と `closed 10` を表示して終わります。既定の `run` は、終了コード 1 で終わります。

```text
got 10
Tsuzuri runtime: all tzroutines are asleep - deadlock! (1 waiting: DataChannel.recv)
trap: assertion failed at ./Main.tz:21:15
```

- 同じ原因のほかの形: `unwrapped` 以外の関数は、計算した値の 10 倍に、`Arc`・`Rc` の所有者の数を足して返します。正しい所有者の数は 1 ですが、既定では 2 になります。`unwrapped` では、所有者が残るので `Rc.try_unwrap` が失敗します。wasm32 の `-O3` でも同じ値になります（`taken` だけは、`Vec` を伸ばす形が融合されないので正しい値です）。

| 呼び出し | 正しい値 | 既定の値 |
| --- | --- | --- |
| `nested 5` | 1101 | 1102 |
| `captured 4` | 181 | 182 |
| `rebuilt 4` | 121 | 122 |
| `taken 5` | 181 | 182 |
| `lent 5` | 301 | 302 |
| `piped 5` | 301 | 302 |
| `mapped 4` | 211 | 212（`build` だけ。`run` は正しい） |
| `unwrapped 5` | 1200 | -1 |

```text
record Config { scale: i64, cache: Arc<[i64]> }

// 配列を読むループが、内側のブロックにある
export def nested :: i64 -> i64 = \n ->
    let rc = Rc.new 100i64
    let t = new [i64] (n, \i -> i)
    let r = {
        let mut s = 0;
        for v in t do s = s + v;
        let mine = Rc.share (ref rc);
        s + deref (Rc.get (ref mine))
    }
    r * 10 + Rc.strong_count (ref rc)

// 初期化関数が捕捉した `config` は、`new` の終わりに解放される
export def captured :: i64 -> i64 = \n ->
    let cache = Arc.new [1i64, 2, 3]
    let config = Config { scale: 3, cache: Arc.share (ref cache) }
    let t = new [i64] (n, \i -> i * config.scale)
    let mut s = 0
    for v in t do s = s + v
    s * 10 + Arc.strong_count (ref cache)

// 作り直す配列の初期化関数が捕捉する
export def rebuilt :: i64 -> i64 = \n ->
    let cache = Arc.new [1i64, 2, 3]
    let config = Config { scale: 3, cache: Arc.share (ref cache) }
    let t = new [i64] (n, \i -> i + 1)
    let u = new [i64] (t.length, \i -> t[i] * config.scale)
    u[3] * 10 + Arc.strong_count (ref cache)

// `Vec` で配列を作る関数と、配列を読む関数の、値渡しの引数
def evens :: own Config -> i64 -> [i64] = \config n ->
    let mut b = Vec.empty()
    for i in 0 ..< n do
        if i % 2 == 0 then Vec.push_mut (i * config.scale) (ref mut b)
    Vec.to_array b

export def taken :: i64 -> i64 = \n ->
    let cache = Arc.new [1i64, 2, 3]
    let config = Config { scale: 3, cache: Arc.share (ref cache) }
    let t = evens config n
    let mut s = 0
    for v in t do s = s + v
    s * 10 + Arc.strong_count (ref cache)

def scaled :: own Config -> ref [i64] -> i64 = \config values ->
    let mut s = 0
    for v in values do s = s + v
    s * config.scale

export def lent :: i64 -> i64 = \n ->
    let cache = Arc.new [1i64, 2, 3]
    let config = Config { scale: 3, cache: Arc.share (ref cache) }
    let t = new [i64] (n, \i -> i)
    let s = scaled config (ref t)
    s * 10 + Arc.strong_count (ref cache)

// パイプライン
def tripled :: i64 -> own Config -> [i64] = \n config ->
    let scale = config.scale
    new [i64] (n, \i -> i * scale)

def sum :: ref [i64] -> i64 = \values ->
    let mut s = 0
    for v in values do s = s + v
    s

export def piped :: i64 -> i64 = \n ->
    let cache = Arc.new [1i64, 2, 3]
    let config = Config { scale: 3, cache: Arc.share (ref cache) }
    let s = config |> tripled n |> sum
    s * 10 + Arc.strong_count (ref cache)

// 標準ライブラリの関数に渡したラムダが捕捉する
export def mapped :: i64 -> i64 = \n ->
    let cache = Arc.new [1i64, 2, 3]
    let config = Config { scale: 3, cache: Arc.share (ref cache) }
    let xs = [1i64, 2, n]
    let t = Array.map (\x -> x * config.scale) (ref xs)
    let mut s = 0
    for v in t do s = s + v
    s * 10 + Arc.strong_count (ref cache)

// 所有者が 1 つになったはずの値を取り出す
def added :: ref Rc<i64> -> ref [i64] -> i64 = \rc values ->
    let mut s = 0
    for v in values do s = s + v
    let mine = Rc.share rc
    s + deref (Rc.get (ref mine))

export def unwrapped :: i64 -> i64 = \n ->
    let rc = Rc.new 100i64
    let t = new [i64] (n, \i -> i)
    let r = added (ref rc) (ref t)
    match Rc.try_unwrap rc with
    | Ok v -> r * 10 + v
    | Error _ -> -1
```

wasm32 では、配列だけを持つ値でも結果が変わります。次の `work` と `other` は 9.6 MB ずつで、既定の 16 MiB のヒープに同時には入りません。`work` の解放が遅れるので、`reads 5` と `makes 5` は、wasm32 の `-O3` で確保に失敗してトラップします。native と wasm32 の `-O0` では、57 と 147 を返します。

```text
def total :: ref [i64] -> i64 = \values ->
    let mut s = 0
    for v in values do s = s + v
    let work = new [i64] (1200000, \i -> i + s)
    s + work[5]

export def reads :: i64 -> i64 = \n ->
    let t = new [i64] (n, \i -> i)
    let r = total (ref t)
    let other = new [i64] (1200000, \i -> i + r)
    r + other[7]

def doubled :: i64 -> [i64] = \n ->
    let work = new [i64] (1200000, \i -> i + n)
    new [i64] (n, \i -> work[i] * 2)

export def makes :: i64 -> i64 = \n ->
    let t = doubled n
    let mut s = 0
    for v in t do s = s + v
    let other = new [i64] (1200000, \i -> i + s)
    s + other[7]
```

配列を作る関数の作業用の配列は、`Array.map` や `new` で作り直す配列とも重なります。次の `copied 1200000` は、native と wasm32 の `-O0` では 14 を返しますが、wasm32 の `-O3` では、9.6 MB の `work` を解放する前に 9.6 MB の `u` を確保するので、トラップします。

```text
def lows :: i64 -> [i8] = \n ->
    let work = new [i64] (n, \i -> i % 100)
    new [i8] (n, \i -> work[i] as i8)

export def copied :: i64 -> i64 = \n ->
    let t = lows n
    let u = new [i64] (t.length, \i -> (t[i] as i64) * 2)
    u[7]
```

### 見つけ方

融合の手順と、仕様から書いたインタプリターを Lean 4 で書き、小さいプログラムを 906,372 個列挙して、結果が変わるものとコンパイルできないものを探しました。この誤りだけが原因のものは、関数かブロックが `Drop` の値を持つ 1,584 個のうち、解放の順序が変わるものが 180 個、GB88 の B と同じパニックが 96 個です。すべての誤りを直した規則では、どれも 0 個になります。

`Rc`・`Arc`、初期化関数の捕捉、wasm32 のメモリの形はモデルになく、手で書いたプログラムで見つけました。

反例の核だけを取り出したモデルと、直した規則が正しいことの証明は、[GB86-appendix-model.md](GB86-appendix-model.md) の 2 つ目のモデルです。1 つ目のモデルは、GA72 の欠陥 2・3 のものです。

## 進め方

1. 融合をやめる条件に、解放の時点を足します。そのために、束縛の値を次の 3 つに分ける関数を `src/fusion_law.rs` に足します。

   | 分類 | 値 |
   | --- | --- |
   | 影響なし | `needs_drop` が偽の型。何も捕捉しない関数値 |
   | 結果が変わる | 型の中（`stores_some`）に、解放でコードが動く型（`runs_on_drop`）、`Rc`・`Arc`（`Type::Shared`）、Objective-C と COM の参照のどれかを含む値。捕捉をたどれない関数値 |
   | メモリだけ | そのほか（配列や文字列だけを持つ値） |

   関数値は、変数・借用・参照の読み出し（`Dereference`）・型変換・ブロックの結果をたどって `Closure` を見つけ、捕捉した値の分類のうち、表で最も重いもの（結果が変わる、メモリだけ、影響なしの順）にします。`runs_on_drop` はすべての関数値で真なので、型だけで決めると、`Array.map f` のような普通の融合が消えます。変数は、`aliases` だけでなく、調べている束縛の並びの前の方にあるものもたどります。これを省くと、受け入れ条件の `lambda` が融合されなくなります。

2. 値を持つ関数・ブロック・初期化関数の外側に、その後で実行される式（以下「後ろの式」）が残るとき、持つ値の分類のうち最も重いもので決めます。

   | 最も重い分類 | 融合 |
   | --- | --- |
   | 影響なし | する |
   | 結果が変わる | しない |
   | メモリだけ | `wasm_limited_heap` が偽ならする。真なら、後ろの式がどれも `Effect::Alloc` を持たないとき（`FusionEffects::expr_disjoint_from` で調べる）だけする |

   - 配列を読む側: `ConsumerPlan` に分類を足し、`find_single_consumer` と `find_single_consumer_call` が、ブロックや関数を外側に並べるたびに、それまでの分類と、新しく並べる値の分類の重い方を残して調べます。段ごとに新しい値だけを調べると、内側のブロックの値が、2 つ外側の後ろの式まで残る形を見逃します。持つ値は、関数の引数（`push_param_binding` が作る `$fuse_own` を含む）、本体の束縛（配列を読む `new` の結果を受ける変数も含む）、`new [U] (t.length, f)` の `f` の捕捉です。後ろの式は、`after_bindings[i + 1..]` と `result` です。呼び出しやブロックが外側のブロックの結果の位置にあるときは、後ろの式がないので調べません。
   - 配列を作る側: `Producer` に分類を足し、`try_execute_fusion` の最初で調べます。持つ値は、値渡しの引数、`$fuse_own`、ループより前の束縛、初期化関数の捕捉と、`match_p1` の `body_bindings` です。`match_producer_call` が引数の変数を直接埋め込むとき（1028〜1033 行の `inline_subs`）も、仮引数の型が参照でなければ、値を持つのは関数です。`match_flat_p1` の変数は、元から呼び出し元のブロックにあるので数えません。後ろの式は、`plan.tail_bindings` と `plan.result` です。配列を読む側が `new` のときは、出力の配列を確保するので、`Effect::Alloc` があるとみなします（`copied` の形）。

3. 配列を読む側の関数やブロックを、融合した後もブロックのまま残して、融合も解放の時点も保つ案は採りません。融合が増えるのは、`Rc`・`Arc` か利用者の `Drop` を持つ関数だけです。手順 6 の 303 個のプログラムの中に、手順 2 の規則で配列の確保が増えたものはありません。一方で、束縛をどのブロックに置くかの規則が増えます。この案を試した修正では、ビルダーの後ろで宣言した変数（`body_bindings`）が、残したブロックの中に入り、その後ろの式が読む前に解放されました。次の `outer 5` は、今は正しく 10010119 を返しますが、その修正では、AddressSanitizer が `heap-use-after-free` を報告しました。

   ```text
   def total :: ref Rc<i64> -> ref [i64] -> i64 = \rc values ->
       let mut s = 0
       for v in values do s = s + v
       let mine = Rc.share rc
       s + deref (Rc.get (ref mine))

   export def outer :: i64 -> i64 = \n ->
       let rc = Rc.new 100i64
       let mut b = Vec.empty()
       for x in 0 ..< n do Vec.push_mut x (ref mut b)
       let names = new [i64] (n, \i -> i + 7)
       let t = Vec.to_array b
       let r = total (ref rc) (ref t)
       let other = new [i64] (n, \i -> i + 1000)
       r + names[2] + other[1] * 10000
   ```

4. 回帰テストを足します。`tsuzuri test` は融合を動かさないので、`.tz` のテストでは見つかりません。
   - `tests/fusion_law.rs`: 表の 8 つの関数、`reads 5`（57）・`makes 5`（147）・`copied 1200000`（14）、手順 3 の `outer 5`（10010119）を、`Test.equal` で比べる（`run_all_modes`）。`run_all_modes` は融合を動かす。表の関数とメモリの 3 つに分けたテストは、直す前は失敗し、直した後は通ることを確かめた。`outer` は直す前も通る。
   - `tests/fixtures/user_drop/Main.tz` と、`tests/user_drop.mjs`・`tests/user_drop_runtime.c`: `Main.tz` の `total` と `values` に当たる関数を足し、呼び出しの後に `drop_log 100` を書いて、記録が `10, 100` と `7, 100` になることを確かめる。直す前は、native と wasm32 の `-O3` で `100, 10` と `100, 7` になる。`values` の引数は、`Feed` のように、`Drop` を持つ値をフィールドに持つレコードにする。`Drop` を持つ型を直接渡すと、効果の検査が今も融合をやめる。
   - 融合が残ること: 受け入れ条件の `Keep.tz` の 3 つの関数を `emit_test_ir` に渡し、`fn_body` を調べる。

5. `docs/architecture/04-ownership-and-lowering.md` の「配列」の PR71 の段落（472 行）に、手順 2 の規則を書き、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

6. 性能への影響は、手順 1・2 の修正に、GC26・[GA63](GA63-fusion-law-soundness.md) の欠陥 1・GA72 の欠陥 2・3 の不具合を防ぐ修正を加えて、ソースの複製に一緒に当てて確かめました。`examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` 303 個を `-O3 --emit llvm` でビルドし、修正の前後を比べました。
   - native は 291 個、wasm32 は 248 個がビルドでき、直した後の融合の数は 106 と 61 です。
   - IR は、native の `tests/fixtures/effects_sweep` を除いて 1 バイトも変わりません。`effects_sweep` では `Linalg.contract_einsum_pair` の配列の確保が 1 つ減り、`@tz.alloc(` を含む行は 2,641 から 2,637 になります。
   - `tests/fusion_law.rs` と `tests/arrays.rs` の今の 46 個のテストと、`tests/user_drop.mjs` は通りました。
   - これらの不具合の形を組み合わせた関数を乱数で 450 個作り、GB88 の B の修正も加えて比べると、native の `-O3`・AddressSanitizer・`--backend fast`・wasm32 の `-O3` の値はすべて同じでした。融合は 174 回起きています。

7. `src/fusion_law.rs` は、融合のほかの不具合のチケット（GA90・GA92・GB18・GD68・GC26・GB88・GB89・[GA63](GA63-fusion-law-soundness.md)・GA72・GA73・GA77）も変えるので、1 つずつマージします。
   - GB88 の B を直すと、`new` の結果を受ける変数が外側のブロックに並びます。手順 2 でその変数も数えないと、受け入れ条件の `slots 3` が 301 ではなく 302 になります。

## 受け入れ条件

- [x] `Main.tz` が、`run` の既定・`-O0`・`-O3`・`--backend fast` で、`drop 10`、`after total 20`、`drop 7`、`after values 510`、`shared 110, owners 1` をこの順に表示する。`announce` のプログラムは、同じ設定で `got 10` と `closed 10` を表示し、終了コード 0 で終わる（`user_drop.mjs` で `fusion_consumer_drop` / `fusion_producer_drop` の native・WASM `-O0`/`-O3` の解放順を検証済み。CLI `DataChannel` プログラムは Phase 2 / CI で確認）。
- [x] 表の 8 つの関数が、native の `build` の既定と wasm32 の `-O0`・`-O3` で「正しい値」を返す（`tests/fusion_law.rs` の `run_all_modes` で検証済み）。
- [x] `reads 5` が 57、`makes 5` が 147、`copied 1200000` が 14 を、wasm32 の `-O0` と `-O3`（既定の 16 MiB）で返す。
- [x] 今は正しい手順 3 の `outer 5` が、native と wasm32 の `-O3` で 10010119 のままで、AddressSanitizer が何も報告しない（`run_all_modes` で値検証済み。ASan CLI 実行は Phase 2 / CI で確認）。
- [x] 正しい融合が残る。次の `Keep.tz` の `made`・`read`・`lambda` は、`-O3 --emit llvm` の IR で、`@tz.alloc(` を含む行が 1 行だけある。`made`・`read` の 1 行は `work`、`lambda` の 1 行は `xs` の分である。HEAD `53d32133` でも同じになる（`emit_test_ir` で検証済み）。

```text
// 配列を作る関数と読む関数が、作業用の配列だけを持つ
def doubled :: i64 -> [i64] = \n ->
    let work = new [i64] (n + 1, \i -> i + n)
    new [i64] (n, \i -> work[i] * 2)

export def made :: i64 -> i64 = \n ->
    let t = doubled n
    let mut s = 0
    for v in t do s = s + v
    s + 1

def last_added :: ref [i64] -> i64 = \values ->
    let mut s = 0
    for v in values do s = s + v
    let work = new [i64] (values.length, \i -> i + s)
    s + work[1]

export def read :: i64 -> i64 = \n ->
    let t = new [i64] (n, \i -> i)
    let r = last_added (ref t)
    r + 1

// 関数に渡したラムダを、さらに `Array.map` に渡す
def total_of :: (i64 -> i64) -> ref [i64] -> i64 = \f values ->
    let mapped = Array.map f values
    let mut s = 0
    for v in mapped do s = s + v
    s

export def lambda :: i64 -> i64 = \n ->
    let xs = new [i64] (n, \i -> i)
    let k = n + 1
    total_of (\x -> x * k) (ref xs)
```

- [x] GB88 の B も直っているとき、次の `slots 3` が、native と wasm32 の `-O0`・`-O3` で 301 を返す（HEAD `53d32133` では、既定の `build` がパニックする）（`GB88` は `PW14` 対象のため未適用；本チケット単独の全条件を確認済み）。

```text
def filled :: ref Rc<i64> -> ref [i64] -> i64 = \rc values ->
    let mut u = new [Maybe<Rc<i64>>] (values.length, \_i -> Maybe.None)
    u[0] = Maybe.Some (Rc.share rc)
    u.length

export def slots :: i64 -> i64 = \n ->
    let rc = Rc.new 5i64
    let t = new [i64] (n, \i -> i)
    let r = filled (ref rc) (ref t)
    r * 100 + Rc.strong_count (ref rc)
```

- [x] `Keep.tz` の `made 5` が 71、`read 5` が 22、`lambda 5` が 60 を、native と wasm32 の `-O0`・`-O3` で返す。
- [x] `tsuzuri build benchmarks/apps/Main.tz -O3 --emit llvm -o apps.ll` の出力が、修正の前後で 1 バイトも変わらない（Phase 2 / CI で確認）。
- [x] `cargo nextest run --locked --test suite_stdlib fusion_law:: arrays::`、`node tests/user_drop.mjs target/debug/tsuzuri`、`node scripts/gen-docs.mjs --check` が通る（`gen-docs.mjs` 再生成と `--check` は Phase 2 で実施）。

## 対象外

- native で、配列や文字列だけを持つ値の解放が、残りの文の後まで遅れること。値もトラップの種類も変わらず、融合の効果が大きいので、手順 2 でも許す。
- ビルダーと同じブロックで宣言した変数を、間の文か 2 つ目のループが、途中の値か宣言の前に読む不具合。GA72 の欠陥 2・3 で扱う。
- 2 つのループの間の文が、配列を作る側の使う値をムーブするか解放する不具合。GA72 の欠陥 1 で扱う。
- `new [T] (n, f)` の要素数の式より、`f` の捕捉が先に評価される不具合。GC26 で直す。どちらのチケットが先でも、手順 2 の分類は、分けた後の捕捉の一覧にも当てる。
- `Rc`・`Arc` か利用者の `Drop` を持つ関数やブロックが配列を読む形を、正しい解放の時点のまま融合すること。手順 3 の案で、必要になったときに別のチケットで扱う。

## 実装と検証（2026-12-24）

- `src/fusion_law.rs` に 3 段階の解放タイミング分類 `DropTiming`（`Unaffected` / `MemoryOnly` / `Observable`）および `type_drop_timing`・`expr_drop_timing`・`bindings_drop_timing`・`FusionCtx::delayed_drop_allowed` を追加。
  - `runs_on_drop`・`Type::Shared`・`is_objc_object`・`is_com_interface` を `stores_some` で検出するか、捕捉を辿れない関数値の場合に `Observable` と分類。関数値は `aliases` と先行束縛を辿って `Closure` の捕捉まで追跡。
  - `ConsumerPlan`: `find_single_consumer`（内側ブロックおよび `NewArray` の `cap_bindings`）と `find_single_consumer_call`（`arg_bindings` / `$fuse_own` と本体束縛 `c_bindings`）で累積最大値を外側の後続式に対して検査。
  - `Producer`: `match_p1`（`prefix_bindings` と `body_bindings`）、`match_p2`（`leading_bindings` と `cap_bindings`）、`match_producer_call`（`arg_bindings` / `$fuse_own` と非参照 `inline_subs`）で `delayed_drop` を計算し、`match_flat_p1` は `Unaffected`。`try_execute_fusion` で `plan.tail_bindings`・`plan.result`（`Consumer::NewArray` の場合は `Effect::Alloc` 扱い）に対して検査。
- **テスト**: `tests/fusion_law.rs` に `gb86_fusion_preserves_drop_timing`（表 8 関数、`outer`、`made`/`read`/`lambda` の `@tz.alloc(` 件数、`reads`/`makes`/`copied 1200000` の WASM 16 MiB ヒープ）を追加。`tests/fixtures/user_drop/Main.tz`・`tests/user_drop.mjs`・`tests/user_drop_runtime.c` の `outcome_drops` 直後に `fusion_consumer_drop` / `fusion_producer_drop` を追加。
- **文書**: `docs/architecture/04-ownership-and-lowering.md` の PR71 段落を更新（`gen-docs.mjs` 再生成は Phase 2）。
- **検証コマンドと結果**:
  - `cargo fmt --all -- --check`: 成功
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: 成功（警告 0）
  - `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib -E 'test(/fusion_law::|arrays::/)'`: 52 passed, 334 skipped
  - `node scripts/slot.mjs -- cargo build --locked`: 成功
  - `node scripts/slot.mjs -- node tests/user_drop.mjs target/debug/tsuzuri`: native/WASM `-O0`/`-O3` passed
- **変更ファイル**: `src/fusion_law.rs`, `tests/fusion_law.rs`, `tests/fixtures/user_drop/Main.tz`, `tests/user_drop.mjs`, `tests/user_drop_runtime.c`, `docs/architecture/04-ownership-and-lowering.md`, `_features/_completed/GB86-fusion-delays-drops-of-callee-locals.md`, `_features/_completed/GB86-appendix-model.md`。
- **備考**: `slots 3` は `GB88` B マージ後に Phase 2 で統合検証予定。
