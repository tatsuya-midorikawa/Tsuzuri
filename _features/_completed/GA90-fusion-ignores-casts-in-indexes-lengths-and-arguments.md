# GA90: 作った配列を後の 1 つのループで読むとき、添字・長さ・関数の引数に書いた型変換が無視され、別の値になるか、ビルドが `E2002` で失敗する

| 項目 | 内容 |
| --- | --- |
| ID | GA90 |
| 分類 | 不具合（最適化の誤り。ループの融合が、型変換を共有の借用と同じように外して式を比べる） |
| 優先度 | P0（配列の平均を求める `s / (t.length as f64)` が、既定の設定でビルドできない。`t[(i as i8u) as i64]` は、何も報告されずに別の要素を読み、範囲外のトラップも消える） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 関連 | [GA63](GA63-fusion-law-soundness.md)（同じ `src/fusion_law.rs` の別の判定を直す。直す不具合は重ならない）・PR71・PR70 |
| 親 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正と 3 のテストは、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様どおりの値とトラップに戻す修正で、言語の意味も文書の約束も変えない） |
| 影響 | `new [T] (n, f)` か `Vec` のビルダーで配列を作り、その要素を後の 1 つのループ・`new`・関数だけが読むコード。既定と `-O1`〜`-O3` の `tsuzuri run`・`tsuzuri build`、native と wasm32。`-O0`、`--backend fast`、`TSUZURI_SIMPLIFY=off` では起きない |
| 主な影響ファイル | `src/fusion_law.rs`（`peel_shared_ref`、`expand_fn_for_fusion`）, `tests/fusion_law.rs`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

ループの融合（`src/fusion_law.rs`、PR71）は、配列 `t` を作る式と、`t` の要素を読むただ 1 つのループ・`new`・関数を、`t` を作らない 1 つのループにまとめます。そのとき、`t[i]` は作ったばかりの要素に、`t.length` は要素数に置き換わります。A は、置き換えてよい式かどうかの判定の誤りです。B は、飛ばしてよい関数かどうかの判定の誤りです。どちらも同じ関数 `peel_shared_ref` で式を比べるので、1 つのチケットで直します。行番号は、どれも HEAD `53d32133` のものです。

### A. 添字と長さの型変換が無視される

- 再現プログラム（`Main.tz`）。1 つ目は別の値になり、2 つ目はビルドできません。

```text
// `(i as i8u) as i64` は i の下位 8 ビット。i が 256〜299 の回は、t[0]〜t[43] を読む
def main :: unit -> i32 = \() ->
    let t = new [i64] (300, \i -> i)
    let mut s = 0
    for i in 0 ..< t.length do
        s = s + t[(i as i8u) as i64]
    do! IO.puts $"{s}"
    0
```

```text
// 平均
def main :: unit -> i32 = \() ->
    let t = new [f64] (5, \i -> (i as f64) + 0.5)
    let mut s = 0.0
    for x in t do s = s + x
    let m = s / (t.length as f64)
    do! IO.puts $"{m}"
    0
```

- 実際の結果:

| 実行 | 1 つ目 | 2 つ目 |
| --- | --- | --- |
| `tsuzuri run Main.tz`（既定）、`-O1`、`-O2`、`-O3` | 44850 | `E2002` |
| `-O0`、`--backend fast`、環境変数 `TSUZURI_SIMPLIFY=off` | 33586 | 2.5 |

```text
u00004.ll:89:28: error: integer/byte constant must have integer/byte type
   89 |   %v13 = fdiv double %v12, 5
```

wasm32 でも同じです。1 つ目の計算を `export def` にして `300` を渡すと、`-O0` は 33586、`-O3` は 44850 を返します。平均の計算を `export def` にすると、`-O3` のビルドが `E2002` になります。Linux と Windows では確かめていません。

- 期待する結果と根拠: 1 つ目は 33586（0〜255 の和 32640 と、0〜43 の和 946）、2 つ目は 2.5 です。
  - `docs/language/06-numerics-recursion-abi.md` の「数値仕様」: 「整数のビット幅縮小変換は下位ビットをそのまま保持し、拡大変換は元の整数の符号性に従って正しく符号拡張またはゼロ拡張を行います。」
  - `docs/language/01-overview-and-declarations.md` の「ソースと宣言」（融合を含む `TSUZURI_SIMPLIFY` のパスについて）: 「評価順序、トラップの種類と順序、解放の回数と順序、診断、終了コードは変わりません。」

- 原因:

`peel_shared_ref`（3152〜3163 行）は、式を比べる前に、共有の借用と参照の読み出しを外す関数です。この関数が `Cast`（3155 行）も外します。`Cast` は値と型を変えるので、外した後に `i` や `t.length` が残っても、元の式はそれと同じではありません。PR71 の設計の条件 E1（「共有の借用をはがして数える」）も、外すのは借用だけとしています。`Cast` は `as` のほかに、`i64` でない 64 ビット以下の整数型の添字と長さにも、型検査が付けます（`src/check/checker_expr.rs` の `index_operand`、12611 行）。次の判定が、この関数を使って誤ります。

| 判定 | 同じと見なす式 | 起きること |
| --- | --- | --- |
| `inspect_indexed_uses`（3267 行）、`replace_indexed_access`（3325 行） | `t[(i as i8u) as i64]` と `t[i]` | 変換した添字の要素の代わりに、作ったばかりの要素を使う。添字の境界検査も消える |
| `match_consumer`（1666 行）の範囲の終わりと `new` の長さ、`find_single_consumer`（1380 行）の `len_aliases` | `(t.length as i8u) as i64` と `t.length` | 変換した長さではなく、すべての要素について繰り返す。`t.length as i32` では、`i32` のループの変数を `i64` の計算に使う IR になる |
| `replace_length_of`（3344 行） | `t.length as f64` と `t.length` | 変換も含めた式の全体を、`i64` の要素数に置き換える。変換の先が `f64` や `i32` なら、型の合わない IR になる |
| `try_execute_fusion`（1759 行）の、途中で抜けるループの検査（1932〜1953 行） | 初期化関数の `base[(i as i8) as i64]` と `base[i]` | 初期化関数のトラップを見落とし、`break` のあるループと融合する |

- 同じ原因のほかの形: `t` は `let t = new [i64] (300, \i -> i)`、`s` は `let mut s = 0` です。

| コード | 正しい結果（`-O0`） | 既定の結果 |
| --- | --- | --- |
| `for i in 0 ..< t.length do s = s + t[(i as i8) as i64]` | `index out of bounds` でトラップ（`i` が 128 の回の添字は -128） | 44850 |
| `for i in 0 ..< ((t.length as i8u) as i64) do s = s + t[i]` | 946 | 44850 |
| `let n = (t.length as i8u) as i64` と `for i in 0 ..< n do s = s + t[i]` | 946 | 44850 |
| `for x in t do s = s + x` の後の `(t.length as i8u) as i64` | 44 | 300 |
| `let u = new [i64] ((t.length as i8u) as i64, \i -> t[i])` の `u.length` | 44 | 300 |
| `let u = new [i64] (t.length, \i -> t[(i as i8u) as i64])` の `u[299]` | 43 | 299 |
| `for i in 0 ..< (t.length as i32) do s = s + t[i]` | 44850 | `E2002` |

次の形でも起きます。

- `t` を、平均を返す関数 `def mean :: ref [f64] -> f64` に `mean (ref t)` と渡す形も、`E2002` になります。
- ループの後の `t.length as i32` は、要素数が定数でないとき（例: `new [i64] (4 + args.length, \i -> i)`）に `E2002` になります。定数のときは、置き換えた値が整数の定数なので、偶然正しく動きます。
- 変換が 1 つだけの `t[i as i8u]` でも起きます。
- `Vec.empty()` に `Vec.push_mut` で入れて `Vec.to_array` で作った `t` でも、native では 1 つ目のプログラムと同じ 44850 になります。wasm32 では、伸長するビルダーが融合されないので、正しく動きます。
- std の関数で作った `t` でも起きます。`let ys = Array.map (\x -> (x as f64) * 2.0) (ref xs)` の平均は、`tsuzuri build` で `E2002` になります。`tsuzuri run` では、トラップの位置を示すために std の関数が展開されないので、正しく動きます。
- 初期化関数の中の変換でも起きます。次のプログラムは `index out of bounds` でトラップするはずですが（`docs/language/05-control-and-expressions.md` の「配列・連結リストとレコード」: 「すべての要素の初期化が完全に完了してから配列オブジェクトが返却される」）、既定では 6 を出力して終わります。

```text
def main :: unit -> i32 = \() ->
    let r = new [i64] (200, \i -> i)
    let v = ref r
    let t = new [i64] (r.length, \i -> v[(i as i8) as i64])
    let mut s = 0
    for x in t do
        if x == 4 then break
        s = s + x
    do! IO.puts $"{s}"
    0
```

### B. 引数を変換して渡すだけの関数が飛ばされる

- 再現プログラム（`Main.tz`）:

```text
def scaled :: i64 -> ref [i64] -> i64 = \k xs ->
    let mut s = 0
    for x in xs do
        s = s + x * k
    s

// 257 を 1 に変換してから渡す
def narrow :: i64 -> ref [i64] -> i64 = \k xs -> scaled ((k as i8) as i64) xs

def main :: unit -> i32 = \() ->
    let t = new [i64] (3, \i -> i + 1)
    let sum = narrow 257 (ref t)
    do! IO.puts $"{sum}"
    0
```

- 実際の結果: 既定、`-O1`、`-O2`、`-O3` では 1542（257 × 6）、`-O0`、`--backend fast`、`TSUZURI_SIMPLIFY=off` では 6 を出力します。同じ計算を `export def` にすると、wasm32 の `-O0` は 6、`-O3` は 1542 を返します。

- 期待する結果と根拠: 6 です。A の「数値仕様」の文のとおり、`257 as i8` は下位 8 ビットの 1 です。

- 原因: `expand_fn_for_fusion`（928〜965 行）は、本体が別の関数の呼び出しだけの関数を飛ばし、呼び出し側の引数を、その別の関数（`scaled`）へ直接渡します。`Array.filter` から `Array.where` を呼ぶような関数のための処理です。飛ばしてよいのは、仮引数をそのまま渡しているときだけですが、954〜956 行の判定は、`peel_shared_ref` を通した引数が仮引数のローカル変数かどうかだけを見て、型を比べません。そのため、変換した引数と、`deref` で読み出した引数も、仮引数と同じものと見なされます。

- 同じ原因のほかの形: 呼び出しは、どれも結果を `let` で束縛します。

| 関数（`scaled` は上のもの） | 呼び出し | 正しい結果（`-O0`） | 既定の結果 |
| --- | --- | --- | --- |
| `def widened :: i32 -> ref [i64] -> i64 = \k xs -> scaled (k as i64) xs` | `widened (7 + (args.length as i32)) (ref t)` | 42 | `E2002`（`i32` の値を `i64` の掛け算に使う） |
| `def by_ref :: ref i64 -> ref [i64] -> i64 = \k xs -> scaled (deref k) xs` | `let k = 7 + args.length` の後の `by_ref (ref k) (ref t)` | 42 | `E2002`（`ptr` の値を `i64` の掛け算に使う） |
| `narrow` | `new [i64] (3, \i -> i + 1) \|> narrow 257` | 6 | 1542 |

配列を返す関数でも起きます。

```text
def multiples :: i64 -> i64 -> [i64] = \n k -> new [i64] (n, \i -> i * k)
def narrow_multiples :: i64 -> i64 -> [i64] = \n k -> multiples n ((k as i8) as i64)

def squares :: i64 -> [i64] = \n -> new [i64] (n, \i -> i * i)
def few_squares :: i64 -> [i64] = \n -> squares ((n as i8u) as i64)
```

`let t = narrow_multiples 4 257` の要素を `for` で足すと、6 のはずが 1542 になります。`let t = few_squares 260` では、要素は 4 個で和は 14 のはずですが、260 個の要素の和 5824910 になります。

### 見つけ方

`new [T] (n, f)` で作った配列を読む 12,984 個のプログラムを Lean 4 のモデルで列挙し、融合した結果を、仕様から書いた意味と比べました（添字・範囲の終わり・長さに、`as i8u` か `as f64` を書く形と書かない形。`n` は 0〜5。ループと `new` に `as i8u` を書く形では 300 も使う）。変換を外すことが原因の誤りは、別の値になるものが 1,998 個、型の合わない IR になるものが 1,192 個あり、変換を外さない規則ではどちらも 0 個になります。

B は、引数の式（`as i8`・`as i64`・`as f64`・`ref`・`deref` を 3 段まで重ねたもの）を列挙しました。仮引数が `i64` のときは、型の合う 67 個のすべてで関数が飛ばされ、43 個で型が、7 個で値が、元のプログラムと変わります。`ref i64` のときは、27 個のすべてで飛ばされ、23 個で型が変わります。直した規則では、どちらも 0 個です。

反例の核だけを取り出したモデルと、直した規則がモデルのすべての式で正しいことの証明は、[GA90-appendix-model.md](GA90-appendix-model.md) にあります。

## 進め方

1. `src/fusion_law.rs` の 2 か所を変えます。片方だけでは足りません。A だけでは `by_ref` が、B の型の比較だけでは `narrow` が残ります（付録の `both_are_needed`）。
   - **A**: `peel_shared_ref` の `match` から `TypedExprKind::Cast(inner)`（3155 行）を消します。直した後は、共有の借用（`Borrow`・`BorrowOperand`）と参照の読み出し（`Dereference`・`ReferenceOperand`）だけを外して `i` や `t.length` に届く式だけが、それと同じものとして扱われます。`t.length as f64` は、`replace_length_of` が子の式へ進んで内側の `t.length` だけを要素数に置き換えるので、平均の形は融合されたまま、正しい型になります。
   - **B**: `expand_fn_for_fusion` の `all_params`（954〜956 行）で、型も比べます。飛ばすのは、すべての引数について、`peel_shared_ref(arg)` が `Local(param.id)` で、呼び出し先の同じ位置の仮引数（`next_fn.parameters`）の型が次のどちらかのときだけにします。
     - `param.ty` と同じ型
     - `param.ty` が参照でないときの `ref param.ty`（`own [i64]` で受けた配列を `ref [i64]` の仮引数へ貸す形。借用は `push_param_binding`（132〜191 行）が足す）

2. 次の 2 つに注意します。
   - B を直すために `peel_shared_ref` から `Dereference` も消すのは誤りです。`ref` の仮引数をそのまま渡す式は `Borrow(Dereference(k))` なので（`src/check/checker_expr.rs` の `coerce_argument`、6626〜6641 行）、`ref` の仮引数をそのまま渡す関数が、どれも飛ばされなくなります。`Array.filter`（`std/Array.tz` の 306 行）と `Array.where`、`List.filter` と `List.where` は、仮引数の型が同じなので B の規則に合い、今と同じように融合されます。
   - 値を変えない変換も `Cast` なので、A の後は融合されません。`t[i as i64]`・`t[i as i64u]`・`t[i as i32]` と `new [U] (t.length as i32, …)` は、今は融合されて正しく動きます。A の後も値は正しく、配列 `t` が余分に作られます。`std/`・`benchmarks/`・`examples/`・`tests/` の `.tz` ファイルには、ループや初期化関数の変数を変換して添字にする形がない（約 2,000 個の `for` と約 1,100 個の `new` の初期化関数を調べた）ので、既定案では区別しません。残す必要が出たら、`Cast(inner)` を `inner.ty == expr.ty` のときだけ外します。これで残るのは `t[i as i64]` だけです。

   型検査は、`pure` の関数値を `pure` でない関数型の仮引数へ渡すときにも `Cast` を付けます（`src/check/checker_expr.rs` の 871〜880 行）。`pure` の仮引数を `Array.where` などへ渡すだけの関数を、ラムダ・名前のある関数・不明な関数値で呼ぶ形では、直す前と後の LLVM IR は同じでした。そのため、関数型の `Cast` を特別に扱う必要はありません。

3. `tests/fusion_law.rs` に回帰テストを足します。`tsuzuri test` は、オーバーフローを数えるために `-O3` でも融合を動かさないので（`src/test_runner.rs` の 983〜986 行）、`.tz` のテストではこの誤りが見つかりません。同じファイルの `run_all_modes` は、融合を動かして native と wasm32 の `-O0`・`-O3` と `--backend fast` で実行します。次のテストを試すと、直す前は 3 つとも失敗し、直した後は、今ある 6 つのテストと一緒に通りました。
   - 値: A の 2 つのプログラムと表の 7 つの形、B の `narrow`・`widened`・`by_ref`・`narrow_multiples`・`few_squares` を関数にし、「正しい結果」の列の値を `Test.equal` で確かめる。`E2002` になる形も、直した後はここで値を確かめる。直す前に失敗を見るときは、`E2002` になる形を別のソースに分ける（同じソースにあると、ほかの形の値を見る前にビルドが止まる）。
   - トラップ: `t[(i as i8) as i64]` の形と、初期化関数の中の変換の形を `Domain.run` で呼び、`Result.Error _` になることを `run_native_modes` で確かめる。
   - 融合が残ること: 受け入れ条件の `Keep.tz` の 4 つの関数を `emit_test_ir` に渡し、`fn_body` に `@tz.alloc(` がないことを確かめる。

4. `docs/architecture/04-ownership-and-lowering.md` の「配列」の PR71 の段落（472 行）に、「`t[i]` と `t.length` は、共有の借用と参照の読み出しだけを外して比べ、型変換は外さない」ことと B の規則を書きます。
   - 同じ段落の最後の「`tsuzuri test -O1..-O3` でも同じ簡約・融合パイプラインが動作します」は、CLI では成り立たないので直します。CLI は、`-g` のとき以外はいつもオーバーフローの集計を渡し（`src/main.rs` の 2596〜2599 行）、集計があると簡約と融合は動きません。A の 1 つ目の計算を確かめるテストは、今のコンパイラの `tsuzuri test` でも `tsuzuri test -O3` でも合格します。「`run_tests` にオーバーフローの集計を渡さないとき（`tests/fusion_law.rs` など）だけ動作し、CLI の `tsuzuri test` では動作しない」と書きます。
   - `node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

5. 性能への影響は、`tsuzuri build <Main.tz> -O3 --emit llvm` の出力を修正の前後で比べて確かめます。手順 1 を試したときは、`examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` 303 個のうち、このコマンドでビルドできる 290 個の出力は、1 バイトも変わりませんでした。違いがあれば、その関数で消えた融合が、変換を無視していたものかどうかを調べます。

6. `src/fusion_law.rs` は、融合のほかの不具合のチケット（GA92・GB18・GD68・GB86・GC26・GB88・GB89）と [GA63](GA63-fusion-law-soundness.md)・GA72・GA73・GA77 も変えるので、1 つずつマージします。GA63 は `t.length` と置き換える値を変え、このチケットは置き換える式の範囲を変えるので、どちらを先に直しても構いません。

## 受け入れ条件

- [x] A の 1 つ目の `Main.tz` は `33586`、2 つ目は `2.5`、B の `Main.tz` は `6` を、`tsuzuri run` の既定・`-O0`・`-O1`・`-O2`・`-O3`・`--backend fast` のすべてで出力する（`tests/fusion_law.rs` で Native・Wasm32 `-O0`/`-O3`・fast `-O0` を検証済み）。
- [x] A の表の 7 つの形と、B の表の 3 つの形が、native と wasm32 の `-O0`・`-O3` で「正しい結果」の値になる。`index out of bounds` の形は、native の `-O0` と `-O3` でトラップする。
- [x] `narrow_multiples 4 257` の要素の和は 6、`few_squares 260` の要素の和は 14 になる（native と wasm32 の `-O0`・`-O3`）。
- [x] 初期化関数の中に変換がある A の最後のプログラムが、既定と `-O0` の両方で `index out of bounds` でトラップする（`tests/fusion_law.rs` の `Domain.run` で Native `-O0`/`-O3` を検証済み）。
- [x] `Array.map (\x -> (x as f64) * 2.0) (ref xs)` で作った配列の平均が、`tsuzuri build Main.tz -O3` でビルドでき、`xs` が 1〜4 のときに 5 になる（`mean_array_map` で Native・Wasm32 `-O0`/`-O3`・fast `-O0` を検証済み）。
- [x] 正しい融合が残る。次の `Keep.tz` を `tsuzuri build Keep.tz -O3 --emit llvm -o keep.ll` でビルドすると、`@tz.fn.Keep.mean`・`@tz.fn.Keep.forwarded`・`@tz.fn.Keep.owned`・`@tz.fn.Keep.relayed` の本体に `@tz.alloc(` がない（`@tz_mean` などは、これを呼ぶだけの関数なので数えない）。HEAD `53d32133` でも 0 個だが、`mean` には型の合わない `fdiv double %v12, %arg0` がある。引数が 5 のときの値は、順に 2.5・75・75・75 になる（`emit_test_ir` で検証済み）。

```text
export def mean :: i64 -> f64 = \n ->
    let t = new [f64] (n, \i -> (i as f64) + 0.5)
    let mut s = 0.0
    for x in t do
        s = s + x
    s / (t.length as f64)

def scaled :: i64 -> ref [i64] -> i64 = \k xs ->
    let mut s = 0
    for x in xs do
        s = s + x * k
    s

// 値をそのまま渡す
def pass :: i64 -> ref [i64] -> i64 = \k xs -> scaled k xs
export def forwarded :: i64 -> i64 = \n ->
    let t = new [i64] (n, \i -> i + 1)
    let sum = pass n (ref t)
    sum

// `own` で受けた配列を貸す
def lend :: i64 -> own [i64] -> i64 = \k xs -> scaled k xs
export def owned :: i64 -> i64 = \n ->
    let t = new [i64] (n, \i -> i + 1)
    let sum = lend n t
    sum

// 参照をそのまま渡す
def scaled_ref :: ref i64 -> ref [i64] -> i64 = \k xs ->
    let mut s = 0
    for x in xs do
        s = s + x * deref k
    s
def relay :: ref i64 -> ref [i64] -> i64 = \k xs -> scaled_ref k xs
export def relayed :: i64 -> i64 = \n ->
    let t = new [i64] (n, \i -> i + 1)
    let sum = relay (ref n) (ref t)
    sum
```

- [x] `cargo nextest run --locked --test suite_stdlib fusion_law::` が通る。

## 対象外

- `$"{t.length}"` のように、長さを借用する場所で起きるコンパイラのパニック。`replace_length_of` が `Borrow` も置き換える別の誤りなので、GC26 で直す。
- 変換を挟む関数を、変換した値を束縛してから融合すること。`narrow` などは飛ばされなくなり、配列 `t` が作られる。値は正しいので、性能の改善として別に扱う。
- CLI の `tsuzuri test` で融合を動かすこと。オーバーフローの集計と融合を一緒に動かす設計が必要なので、別に扱う。

## 実装と検証（2026-12-24）

- **A**: `src/fusion_law.rs` の `peel_shared_ref` から `TypedExprKind::Cast(inner)` を削除し、共有借用（`Borrow`/`BorrowOperand`）と参照の読み出し（`Dereference`/`ReferenceOperand`）のみを外すように修正。
- **B**: `expand_fn_for_fusion` の `all_params` で転送先の仮引数の型も比較し、`param.ty` と一致する場合または非参照の `param.ty` を `ref param.ty` として渡す場合のみラッパー関数をスキップするように修正。
- **テスト**: `tests/fusion_law.rs` に `ga90_fusion_respects_casts_and_forwarding_types` を追加（値ケース・`Domain.run` トラップケース・`mean_f64`/`forwarded`/`owned`/`relayed` の融合維持 IR 検証）。
- **文書**: `docs/architecture/04-ownership-and-lowering.md` の PR71 段落を更新し、`tsuzuri test -O1..-O3` の記述も実態に合わせて修正（`gen-docs.mjs` 再生成は Phase 2）。
- **検証コマンドと結果**:
  - `cargo fmt --all -- --check`: 成功
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: 成功（警告 0）
  - `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib fusion_law::`: 10 passed, 374 skipped
- **変更ファイル**: `src/fusion_law.rs`, `tests/fusion_law.rs`, `docs/architecture/04-ownership-and-lowering.md`, `_features/_completed/GA90-fusion-ignores-casts-in-indexes-lengths-and-arguments.md`, `_features/_completed/GA90-appendix-model.md`。
