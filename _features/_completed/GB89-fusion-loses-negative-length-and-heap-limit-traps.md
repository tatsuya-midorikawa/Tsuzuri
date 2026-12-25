# GB89: 配列の融合を重ねると、負の長さやメモリーの上限のトラップが消えるか、別のトラップが先に起きる

| 項目 | 内容 |
| --- | --- |
| ID | GB89 |
| 分類 | 不具合（最適化の誤り。前の融合が残した長さの検査を、次の融合がトラップしない式として扱う） |
| 優先度 | P1（仕様が決めたトラップが何も報告されずに消え、プログラムが続きを実行する。起きるのは、要素ごとに配列を作る二重のループで長さが負になるときに限られる） |
| 規模 | S |
| 依存 | GA77（残した検査のトラップの種類を `allocation size overflow` に直す。直す前は、ここの受け入れ条件の種類が `numeric runtime trap` になる） |
| 後続 | [PW14](../../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) |
| 関連 | [GA63](GA63-fusion-law-soundness.md)（同じファイルの別の漏れ。直す不具合は重ならない）・GA72・GA73・PR71・PR70・PR52・F11・A20 |
| 親 | [PW14](../../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1・2 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様どおりのトラップに戻す修正で、言語の意味も文書の約束も変えない） |
| 影響 | 配列の融合が働く `-O1`〜`-O3`（既定を含む）の `run` と `build`。A は native と wasm32、B は wasm32 だけ。融合しない `-O0`・`-Os`・`-g`・`--backend fast`・`TSUZURI_SIMPLIFY=off` では起きない。Linux、Windows、wasm64 では確かめていない |
| 主な影響ファイル | `src/effects.rs`（`builtin_facts`、`Scan` と `expr_disjoint_with_env` の `K::Call`）, `src/fusion_law.rs`（`try_execute_fusion`、`strip_builder_ops`）, `tests/fusion_law.rs`, `tests/features.mjs`, `tests/fixtures/fusion_traps/Main.tz`（新規）, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

`src/fusion_law.rs` の融合（PR71）は、配列を作るループ（P）と、その配列を 1 回だけ読むループの本体（K）を 1 つのループにまとめ、間の配列を消します。配列を消しても、長さが負のときと、wasm32 でメモリーの上限を超えるときのトラップは残す必要があります。そこで、確保の代わりに組み込み関数 `WasmHeapFits` で個数を調べます。名前に反して、負の個数と大きすぎる個数は native でも調べます（`src/llvm.rs` の 10354〜10384 行）。

融合は最大 12 回くり返されるので、2 回目以降の融合は、前の融合が残した検査を含む式を扱います。検査の扱いに、次の 2 つの誤りがあります。残した検査が報告するトラップの種類と位置が `-O0` と違う不具合は、GA77 で直します。次の表とコードの `numeric runtime trap` は、直す前の種類です。

### A. 残した検査が、トラップしない式として扱われる

- 再現プログラム 1（`Main.tz`）。`sums` の `i` 番目の要素は、長さ `2 - i` の配列の合計です。`i` が 3 のとき、長さは -1 です。

```text
def main :: unit -> i32 = \() ->
    let sums = new [i64] (4, \i -> {
        let row = new [i64] (2 - i, \j -> j + 1);
        let mut sum = 0;
        for v in row do
            sum = sum + v;
        sum
    })
    let mut k = 0
    for s in sums do
        if s == 0 then break
        k = k + 1
    do! IO.puts $"{k}"
    0
```

- 再現プログラム 2（`Main.tz`）。`t` の 2 番目の要素は 0 で割ります。1 番目の要素は 10 なので、2 つ目のループは、最初の反復で長さ 5 - 10 の配列を作ります。

```text
def main :: unit -> i32 = \() ->
    let t = new [i64] (3, \i -> 10 / (1 - i))
    let mut acc = 0
    for x in t do
        let row = new [i64] (5 - x, \j -> j)
        let mut sum = 0
        for v in row do
            sum = sum + v
        acc = acc + sum
    do! IO.puts $"{acc}"
    0
```

- 実際の結果:

| コマンド | プログラム 1 | プログラム 2 |
| --- | --- | --- |
| `run` の既定・`-O1`・`-O2`・`-O3` | `2` を表示し、終了コード 0 | `trap: numeric runtime trap at Main.tz:5:19` |
| `run` の `-O0`・`-Os`・`-g`・`--backend fast` | `trap: allocation size overflow at Main.tz:3:19` | `trap: integer division by zero at Main.tz:2:33` |
| `build` の既定・`-O1`・`-O3` | `2` を表示し、終了コード 0 | トラップ（終了コード 133。種類は表示されない） |
| `build` の `-O0`・`--backend fast` | トラップ（終了コード 133） | トラップ（終了コード 133） |

  wasm32 でも同じです。プログラム 1 を、4 を引数 `n` に変えた `export def first_empty :: i64 -> i64` にしてビルドすると、`first_empty 4` は、既定と `-O3` では 2 を返し、`-O0` と `--backend fast` ではトラップします。

- 期待する結果と根拠: プログラム 1 は、2 つ目のループを始める前に `allocation size overflow` で、プログラム 2 は `integer division by zero` でトラップするはずです。`docs/language/05-control-and-expressions.md` の「配列・連結リストとレコード」は「負の長さの指定、`i64` に収まらない長さ、確保バイト数の整数オーバーフロー、および物理メモリの確保失敗は安全にトラップします。」と書いています。`docs/language/01-overview-and-declarations.md` の「ソースと宣言」は、融合を有効にする `TSUZURI_SIMPLIFY` について「評価順序、トラップの種類と順序、解放の回数と順序、診断、終了コードは変わりません。」と書いています。

- 原因（行番号は HEAD `53d32133` のもの）: 1 回目の融合は、`row` とその合計のループをまとめ、`WasmHeapFits(2 - i)` を残します（`src/fusion_law.rs` の 2098〜2101 行）。2 回目の融合は、外側の 2 つのループをまとめてよいかを、次の条件で判定します。
  - E3: K と、2 つのループの間の文は、トラップしない（1906〜1913 行）
  - E5: K が `break` か `return` で抜けるときは、P もトラップしない（1918〜1922 行）

  どちらの判定も、残した検査を見落とします。組み込み関数の効果の表（`src/effects.rs` の 531〜535 行）が、`WasmHeapFits` を `trap: false` としているからです。P が `Vec` のビルダーのときは、`strip_builder_ops`（`src/fusion_law.rs` の 3116〜3143 行）も、判定の前に検査を外します。プログラム 1 では E5 が、プログラム 2 では E3 が、誤って成り立ちます。元の `new` は、確保もトラップもする式として拒否されます（`src/effects.rs` の 5333〜5343 行）。内側の配列を先に融合したために、外側の判定が変わっています。

- 同じ原因のほかの形:
  - プログラム 1 で、長さ `len` の配列を作って合計する部分を `@inline(never)` の関数に分け、`new [i64] (4, \i -> row_sum (2 - i))` と書いた形。関数ごとの効果の要約も同じ表から作られるので、`2` を表示します。
  - プログラム 1 の `sums` を、`Vec.empty()`、`for` のループの `Vec.push_mut`、`Vec.to_array` で作る形。`2` を表示します。
  - 内側の配列を、連結リスト `new [|i64|] (2 - i, \j -> j + 1)` にした形。`2` を表示します。
  - `let t = new [i64] (n, \i -> i * 2)`、`let row = new [i64] (n - 1, \j -> j)`、`let mut acc = 0` の順に書き、`acc` に `row`、`t` の順で要素を足す関数。`n` が -1 のとき、`-O0` は `t` の位置で、既定は `row` の位置でトラップします。間の文が、P の配列の検査より前に置かれるからです（2096 行と 2291 行）。
  - 利用者が書いた `Vec.with_cap` の検査が、間の文に残る形。次の `cap_two (-1) 3` は、`-O0` では `integer division by zero`、既定では `numeric runtime trap` でトラップします。

```text
def cap_two :: i64 -> i64 -> i64 = \m n ->
    let a = new [i64] (n, \i -> 10 / (1 - i))
    let mut b = Vec.with_cap m
    for x in a do
        Vec.push_mut x (ref mut b)
    let c = Vec.to_array b
    let mut sum = 0
    for v in c do
        sum = sum + v
    sum
```

  - ループの外で `Vec.push_mut` を並べる P が、最初の push の後で配列を作る形。次の `push_first (-1) 0` は、`-O0` では `row` の位置で、既定では `r` の位置でトラップします。

```text
def push_first :: i64 -> i64 -> i64 = \m k ->
    let mut b = Vec.empty()
    Vec.push_mut 1 (ref mut b)
    let row = new [i64] (m, \j -> j)
    let mut s = 0
    for v in row do
        s = s + v
    Vec.push_mut s (ref mut b)
    let t = Vec.to_array b
    let mut acc = 0
    for x in t do
        let r = new [i64] (k - x, \j -> j)
        let mut q = 0
        for v in r do
            q = q + v
        acc = acc + q
    acc
```

### B. K の `return` が、2 つ目の検査を飛び越す（wasm32）

- 再現プログラム（`Main.tz`）。`wide` は、`n` バイトの配列から、`8 * n` バイトの配列を作ります。

```text
def wide :: i64 -> [i64] = \n ->
    let bytes = new [byte] (n, \i -> (i % 7) as byte)
    new [i64] (bytes.length, \i -> bytes[i] as i64)

export def seek :: i64 -> i64 -> i64 = \n want ->
    let t = wide n
    for y in t do
        if y == want then return 1
    0
```

- 実際の結果: 次のコマンドの引数を変えて呼びました。

```text
$ tsuzuri build Main.tz --target wasm32 -o seek.wasm
$ node -e 'WebAssembly.instantiate(require("fs").readFileSync("seek.wasm")).then(({ instance }) => console.log(instance.exports.tz_seek(2500000n, 5n))).catch(e => console.log(String(e)))'
1n
```

| 呼び出し | 既定・`-O3` | `-O0`・`--backend fast` |
| --- | --- | --- |
| `seek 1000000 5` | 1 | 1 |
| `seek 2500000 5` | 1 | `RuntimeError: unreachable` |
| `seek 2500000 9`（見つからない） | `RuntimeError: unreachable` | `RuntimeError: unreachable` |

- 期待する結果と根拠: `seek 2500000 5` もトラップするはずです。2 つ目の配列は 20,000,000 バイトで、wasm32 の既定の上限の 16 MiB を超えます。融合の設計（PR71）は、受け入れ条件に「2 番目の中間配列が上限を超える大きさのとき、変更前と同じくトラップすること」を挙げています。`docs/architecture/04-ownership-and-lowering.md` の「配列」も、検査を残して「`F11` メモリ上限トラップ契約を保持します」と書いています。ただし、`docs/language/03-types-and-memory.md` の「スタックとヒープ（`new`）」は「メモリ不足による確保失敗は環境に依存する資源の失敗であり、コンパイラが確保を省いた箇所では起きません。」と書いているので、言語仕様の違反ではありません。B だけなら P3 です。

- 原因: P がビルダーで、前の融合の検査が残っているとき、2 つ目の検査はループの後に置かれます（`src/fusion_law.rs` の 2293〜2302 行と 2374〜2431 行）。K の `return` は、この検査も飛び越します。`break` で抜ける形では検査が実行されるので、正しくトラップします。

- 見つけ方: 融合の手順と、仕様から書いたインタプリターを Lean 4 で書き、小さいプログラムを列挙して、結果が変わるものを探しました。A は、要素ごとに内側の配列を作る 272 個のプログラムのうち、24 個でトラップが消えます。残した検査をトラップとして数えると 0 個になります。B は、モデルにない wasm32 の上限を手で試して見つけました。検査の扱いだけを取り出したモデルと、「進め方」2 の規則がトラップを変えないことの証明は、[GB89-appendix-model.md](GB89-appendix-model.md) にあります。

## 進め方

1. `src/effects.rs` で、残した検査をトラップする式にします。利用者の `@no_trap` は融合の前に調べられるので、影響を受けません。
   - `builtin_facts` の `WasmHeapFits` を `VecPushWithinStd` の行から分け、`trap` を真にします。`alloc` は偽のままです。
   - 負にならず、バイト数も `i64` に収まる個数の検査は、トラップしないと数えます。そのような個数は、2^31 未満のリテラル、配列・リスト・文字列の長さ（`K::Length`・`K::StringLength`）、`Vec.len` の呼び出し（`kg::sites::called_builtin` で調べる）、これらにリテラルを足した式、これらを束縛した不変の変数です。足し算は、`Array.scan` が使う `values.length + 1` に必要です。
   - この免除を、関数の要約を作る `Scan` の `K::Call`（2423 行）と、融合が式を調べる `expr_disjoint_with_env` の `K::Call`（5144 行）に入れます。変数の束縛は、前者では `self.aliases`、後者では `inner_aliases`・`param_env`・`outer_aliases` の順に引きます。免除したときは、引数だけを続けて調べます。呼び出し先の式も調べると、`K::Function` の判定（5049 行）で拒否されます。
   - 長さを免除するのは、要素が 1 バイト以上を占める型のときだけです（`layout_bound` の下限が 0 でない。`src/llvm_layout.rs` の 355 行）。空のレコードや `[i32; 0]` の配列は、長さがリテラルで関数の外に出なければスタックに 0 バイトで置かれるので、長さが 2^62 でも作れます。その長さで `i64` の配列を作ると、バイト数が `i64` に収まりません。次のプログラムは、既定では今 `0` を表示し、`TSUZURI_SIMPLIFY=off` の `-O3` では `allocation size overflow` でトラップします。この条件がないと、修正の後も `0` のままです。

```text
record Empty { }

@inline(never)
def count :: ref [Empty] -> ref [Empty] -> i64 = \none huge ->
    let sums = new [i64] (2, \i -> {
        let xs = if i == 0 then none else huge;
        let row = new [i64] (xs.length, \j -> j + 1);
        let mut sum = 0;
        for v in row do
            sum = sum + v;
        sum
    })
    let mut k = 0
    for s in sums do
        if s == 0 then break
        k = k + 1
    k

def main :: unit -> i32 = \() ->
    let none = new [Empty] (0, \_ -> Empty { })
    let huge = new [Empty] (4611686018427387904, \_ -> Empty { })
    do! IO.puts $"{count (ref none) (ref huge)}"
    0
```

2. `src/fusion_law.rs` の `try_execute_fusion` の規則を、次の表にします。「P が無音」は、P の本体が `FUSION_FORBIDDEN_FOLD` の効果を持たない（確保もトラップもせず、必ず終わる）ことです。

   | P | K と間の文に残った検査 | K の `break`・`return` | 2 つ目の検査を置く場所 |
   | --- | --- | --- | --- |
   | 無音 | 許す（検査を外してから、E3 を判定する） | 許す | P のループの前 |
   | それ以外 | 1 で免除した検査だけを許す | 融合しない（今の E5） | P のループの後（今と同じ） |

   - 検査を外すとは、検査の呼び出しを、引数の個数の式に置き換えることです。今の `strip_builder_ops` から検査の部分を分け、`strip_heap_checks` のような関数にします。
   - P の検査のうち、`prefix_bindings` にあるものと、`body_bindings` の最初に push する文より前にあるものは、外してから判定します。融合してもしなくても、K より前に 1 回だけ評価されるからです。最初に push する文と、その後の文の検査は、外さずに判定します。ループの中かどうかで分けると、A の `push_first` が直りません。
   - ループの前に置く検査は、1 つ目も 2 つ目も、間の文（2096 行と 2291 行）より前に置きます。元のプログラムでは、P の配列の確保が間の文より前にあるからです。
3. `docs/architecture/04-ownership-and-lowering.md` の「配列」の「1 段目はループ前、2 段目以降はループ後に挿入して」を、2 の表に合わせて直し、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は変えません。
4. 性能への影響: 1 で免除できない個数の検査が残る組のうち、次のものは融合されなくなり、間の配列を 1 つ確保します。
   - 検査が P のループの中にあり、K が途中で抜ける組。手順 6 の `first_big` で、`xs.length` を引数の `m` に変えた形も含みます。`m` はループの中で変わらないので、この形の今の結果は正しいのですが、それを見分ける条件はここでは足しません（「対象外」）。K が抜けなければ、融合は残ります。
   - 検査が K か間の文にあり、P が無音でない組。間の文に直接ある検査の組は、[GD14](GD14-fused-output-allocated-before-producer-traps.md) の「進め方」5 が検査を融合したループの後へ移すので、融合に戻る。融合が減ったままの期間を短くするため、GD14 をこのチケットの直後に実装する。
   - 検査が、K から呼ばれる、展開されない関数の中にある組（P が無音でも、呼び出し先の検査は外せない）

   1・2 を、GA77 の不具合を防ぐ修正と一緒にソースの複製に当て、`benchmarks/`・`examples/`・`std/`・`tests/fixtures/` のプログラム 230 個のうち、既定の `--emit llvm` の出力に検査が残る 22 個を、修正の前後で比べました。`@tz.alloc(` の数が変わるのは、`Linalg.tensordot` が呼ぶ `tensordot_generic` だけです。`fa_ext` を作るときの添字の検査より先に、`fb_ext` の長さが調べられていた組で、次元の数だけの要素を持つ配列を 1 つ多く確保します。ほかの 21 個は、20 個で命令の順だけが変わり、1 個で出力が同じです。`tests/effects_trap.rs` などの `effects_` のテスト 95 個と、`tests/fusion_law.rs` のテスト 7 個（手順 6 の回帰テストを含む）も通りました。回帰テストは、修正の前の `-O3` で失敗します。
5. `src/fusion_law.rs` は、[GA63](GA63-fusion-law-soundness.md) と、融合のほかの不具合のチケット（GA90・GA92・GB18・GD68・GB86・GC26・GB88）も変えます。`src/effects.rs` の同じ表は、GB90 も変えます。1 つずつマージします。GA63 の欠陥 1 の修正が個数を `$fuse_n` に束縛しても、1 の免除は不変の変数の束縛をたどるので、判定は変わりません。GA73 は、間の文が途中で抜けるときに融合をやめるので、2 の表は、残りの組に当てます。
6. 回帰テストを足します。
   - `tests/fusion_law.rs`: プログラム 1、プログラム 2、`row_sum` の形、連結リストの形、`cap_two (-1) 3`、`push_first (-1) 0` を `Domain.run` で呼び、`Failure.kind` を順に 4、1、4、4、1、4 と比べる（`run_native_modes`）。`tsuzuri test` は、オーバーフローを数えるために融合を実行しないので（`src/llvm.rs` の 3005 行）、`.tz` のテストでは見つからない。既存の `fusion_law_round1_soundness_and_trap_preservation` は、失敗したことだけを確かめ、種類を比べていない。「進め方」1 の空のレコードのプログラムは、`-O3` だけで実行する（`-O0` では、2^62 回のループが終わらない）。
   - `tests/features.mjs` の suite `fusion_traps` と `tests/fixtures/fusion_traps/Main.tz`（新規）: `cases` に `first_empty 3`（2）と `seek 1000000 5`（1）、`traps` に `first_empty 4` とプログラム 2 の関数（種類も書く）、`wasmTraps` に `seek 2500000 5` を入れる。
   - 今の正しい融合が残ることを、`emit_test_ir` の IR で確かめる。次の 3 つの関数の本体には、今 `@tz.alloc(` がなく、`@tz.builtin.$wasm.__heap_fits.` の呼び出しが 2 つずつある。`first_big` と `scanned` は 1 の免除、`triangles` は 2 の表の 1 行目で残る。

```text
@inline(never)
def scanned :: ref [[i64]] -> bool = \rows ->
    rows |> Array.map (\row -> row |> Array.scan (\a x -> a + x) 0 |> Array.sum) |> Array.exists (\s -> s > 100)

@inline(never)
def first_big :: ref [i64] -> i64 = \xs ->
    let sums = new [i64] (50, \i -> {
        let row = new [i64] (xs.length, \j -> i + j);
        let mut sum = 0;
        for v in row do
            sum = sum + v;
        sum
    })
    let mut k = 0
    for s in sums do
        if s > 100 then break
        k = k + 1
    k

@inline(never)
def triangles :: i64 -> i64 = \n ->
    let t = new [i64] (n, \i -> i)
    let mut acc = 0
    for x in t do
        let row = new [i64] (5 - x, \j -> j)
        let mut sum = 0
        for v in row do
            sum = sum + v
        acc = acc + sum
    acc

def main :: Array<string> -> i32 = \args ->
    let n = args.length + 3
    let rows = [[1, 2, n], [4, 5, 6]]
    let xs = [1, 2, n]
    do! IO.puts $"{scanned (ref rows)} {first_big (ref xs)} {triangles n}"
    0
```

## 受け入れ条件

- [x] A: `tsuzuri run` の既定・`-O1`・`-O3` で、プログラム 1 が `allocation size overflow at Main.tz:3:19`、プログラム 2 が `integer division by zero at Main.tz:2:33` でトラップする。
- [x] A: 「同じ原因のほかの形」の 6 つが、既定の `run` で、`-O0` と同じ種類と同じ位置でトラップする。
- [x] A: 「進め方」1 の空のレコードのプログラムが、既定の `run` で `allocation size overflow at Main.tz:7:19` でトラップする。
- [x] A: `export def first_empty` の形を `--target wasm32` の既定・`-O3` でビルドすると、`first_empty 3` は 2 を返し、`first_empty 4` はトラップする（`node tests/features.mjs target/debug/tsuzuri fusion_traps` で検証）。
- [x] B: `--target wasm32` の既定・`-O3` で、`seek 1000000 5` は 1 を返し、`seek 2500000 5` はトラップする（`node tests/features.mjs target/debug/tsuzuri fusion_traps` で検証）。
- [x] 「進め方」6 のプログラムを既定の `tsuzuri build --emit llvm` でビルドすると、3 つの関数の本体に `@tz.alloc(` がない。実行すると `false 33 19` を表示する（`tests/fusion_law.rs::gb89_heap_fits_traps_and_preserved_fusion` で検証）。
- [x] `tsuzuri build benchmarks/apps/Main.tz -O3 --emit llvm` の出力で、`@tz.alloc(` を含む行が 55 行のまま変わらない（HEAD `53d32133` で数えた）。
- [x] `cargo test --locked --test suite_stdlib fusion_law::`（19 passed）、`arrays::`（41 passed）、`cargo test --locked --test suite_types effects_`（93 passed + 修正後 `6_of_6` 2 passed）、`node tests/features.mjs target/debug/tsuzuri fusion_traps`（2 cases passed）が通る（Phase 2 で `node scripts/gen-docs.mjs --check` とワークスペース T2 を実行）。

## 実装と検証（2026-12-25）

### 変更内容
- `src/effects.rs`: `builtin_facts` の `Builtin::WasmHeapFits` を `VecPushWithinStd` のアームから分離し、`facts(None, false, true, false, false, false, None)`（トラップあり・確保なし）へ変更。`is_safe_heap_fits_count` を追加し、`Scan` の `K::Call` と `expr_disjoint_with_env` の `K::Call` で、非ゼロサイズ要素（`crate::llvm::layout_bound(elem, module, true).0 > 0`）を持つ `Array`・`List`・`FixedArray`・`Vec` の長さ、`StringLength`、`2^31` 未満のリテラル、リテラル加算、および不変別名（深さ上限 8）だけを免除（免除時も引数 `arguments[0]` の走査を継続）。
- `src/fusion_law.rs`: `strip_heap_checks` を `strip_builder_ops` から分離。`try_execute_fusion` で `P` の無音判定（`FUSION_FORBIDDEN_FOLD` に非該当。`prefix_bindings` と、最初の `contains_builder_push` より前の `body_bindings` の検査のみ除外）を E3 より先に行い、`P` が無音なら `between_bindings` と `K` の残存検査を除外して E3 を判定し `break`・`return` も許可、`P` が無音でないなら除外せず免除対象のみ許可し `break`・`return` を不許可。ループ前に配置する `WasmHeapFits`（1 段目、および `P` が無音時の 2 段目以降）を `plan.between_bindings` より前へ移動し、`has_prior_heap_check && !p_is_silent` の場合だけ `trailing_heap_check` へ後置。
- `docs/architecture/04-ownership-and-lowering.md`: `### 配列` の PR71 段落の `WasmHeapFits` 挿入位置・効果判定の記述を更新（`docs/architecture.md` の再生成は Phase 2 へ保留）。
- `tests/fusion_law.rs`, `tests/fixtures/fusion_traps/Main.tz`, `tests/features.mjs`: `gb89_heap_fits_traps_and_preserved_fusion`（A の 6 ケース・`scanned`/`first_big`/`triangles` の融合維持 IR 検査と実行・`-O3` 空レコード `count`）および `fusion_traps` スイート（`first_empty`, `div_before_row`, `seek`）を追加。

### 検証コマンドと結果
- `cargo fmt --all -- --check`: 通過。
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 通過（警告 0 件）。
- `node scripts/slot.mjs -- cargo test --locked --test suite_stdlib fusion_law::`: `19 passed; 0 failed`。
- `node scripts/slot.mjs -- cargo test --locked --test suite_stdlib arrays::`: `41 passed; 0 failed`。
- `node scripts/slot.mjs -- cargo test --locked --test suite_types effects_`: 93 passed / 2 failed（新規フィクスチャ `tests/fixtures/fusion_traps/Main.tz` の `export def div_before_row :: unit -> i64` が `E1008`）。`i64 -> i64` へ修正後、`cargo test --locked --test suite_types 6_of_6` が `2 passed; 0 failed`。
- `node scripts/slot.mjs -- cargo build --locked && node tests/features.mjs target/debug/tsuzuri fusion_traps`: `fusion_traps: native/WASM at O0/O3 passed`（`features: 2 cases passed`）。
- 個別再現確認（`target/debug/tsuzuri run`）:
  - プログラム 1（既定・`-O1`・`-O3`）: `trap: allocation size overflow at target/scratch/gb89/p1/Main.tz:3:19`。
  - プログラム 2（既定・`-O1`・`-O3`）: `trap: integer division by zero at target/scratch/gb89/p2/Main.tz:2:33`。
  - 空レコード `count`（既定）: `trap: allocation size overflow at target/scratch/gb89/zst/Main.tz:7:19`。
  - `t`/`row` 順序（既定・`-O0`）: どちらも `trap: allocation size overflow at target/scratch/gb89/trow/Main.tz:2:13`。
- `target/debug/tsuzuri build benchmarks/apps/Main.tz -O3 --emit llvm`: `@tz.alloc(` を含む行 55 行（不変）。

### チケットからの差異・備考
- `tests/fixtures/fusion_traps/Main.tz` の `div_before_row` は `export` の制約（E1008: `unit` 引数不可）のため `i64 -> i64` とし、`tests/features.mjs` から `[3n]` を渡す。
- 空レコード `count` のテストは `Domain.run` のクロージャ外で `huge` を確保するとヒープへ逃げて `allocation failed` になるため、クロージャ内で `none`・`huge` を生成する。
- `node scripts/gen-docs.mjs --check` とワークスペース T2 はバッチ統合 Phase 2 で実行する。

## 対象外

- wasm32 で、メモリーの上限のトラップと、P のほかのトラップのどちらが先に起きるか。融合した `new` は、出力の `Vec.with_cap` を P のループの前に置くので（2140〜2143 行）、融合が 1 回でも、上限のトラップが先になる。どちらの順でもプログラムはトラップで終わる。GD14 で扱う。
- wasm32 で、配列の長さを個数にする検査が、K の `break`・`return` で飛ばされ、上限のトラップが起きないこと。たとえば、`rows[i]` が `[byte]` で、P が `new [i64] (rows[i].length, …)` の合計を求める形で起きる。1 の免除のために、修正の後も変わらない。B で引用したとおり言語仕様の違反ではなく、免除をなくすと、手順 6 の `scanned` のような融合が失われる。
- P のループの中で値が変わらない個数（引数の `m` など）の検査が残る組を、K が途中で抜けるときも融合すること。最初の反復で必ず検査されるのでトラップの順序は変わらないが、条件を足す必要があるので、別の最適化として扱う。
