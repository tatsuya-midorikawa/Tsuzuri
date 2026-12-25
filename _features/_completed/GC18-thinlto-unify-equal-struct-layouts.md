# GC18: レコードや文字列の固定長配列を関数に渡すと、wasm32 の既定のビルドが `unreachable` でトラップし、同じ原因で native の小さい関数の呼び出しがインライン展開されない

| 項目 | 内容 |
| --- | --- |
| ID | GC18 |
| 分類 | 不具合（コード生成の誤りと性能。ThinLTO が関数をほかの unit へ取り込むときに、呼び出しと呼ばれる関数の型がずれる） |
| 優先度 | P1（レコードか文字列の固定長配列を関数に渡すだけの安全なコードが、wasm32 の既定の設定で、引数の値によらず `unreachable` で終わる。誤った値は返さない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW16](../../_perfs/_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) |
| 関連 | PB07・PB13・PB37・PB43・PB49 |
| 親 | [PW16](../../_perfs/_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) |
| 状態 | done |
| 起票 | 2026-12-23（生成したプログラムを native と wasm32 で実行した結果の差から見つけ、Lean 4 のモデルで条件を確かめた。別の担当が、自分で書いたプログラムで最初から再現した。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64、LLVM 23.1.8。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様と PB13 が約束する動作に戻す修正で、言語の意味も文書の約束も変えない） |
| 影響 | ThinLTO を使う、native の実行ファイルと wasm32 の `--emit wasm` のビルド。ThinLTO は、システムの LLVM Clang を使う `-O2`・`-O3`（既定）のビルドで、IR が 192 KiB 以上のときに自動で選ばれ、`--lto thin` でも選べる。A は wasm32 だけで起き、B は native で確かめた |
| 主な影響ファイル | `src/llvm_split.rs`（`SplitOptions`、`Parsed`、`split_parsed`、`Builder::rewrite`、`Builder::unit`、単体テスト）, `src/driver/units.rs`（`build_sections_with_backend`、`build_with_options`）, `tests/lto.rs`, `docs/architecture/02-build-cache-and-platform.md` |
| 再現 | 「現状」を参照 |

## 現状

A と B は、1 つの原因で起きる 2 つの症状です。ThinLTO のビルドでは、プログラムの LLVM IR が unit に分けられ、unit ごとに最適化されます。リンクのときに、ほかの unit の関数が取り込まれ、インライン展開されます。

### A. wasm32: 固定長配列を値で渡す呼び出しが `unreachable` でトラップする

- 再現プログラム（`Main.tz`）:

```text
record Size { w: i64, h: i64 }
record Point { x: i64, y: i64 }

// `Size` と `Point` は同じ形。`[Point; 2]` を `Vec.push_mut` に渡す
export def f :: i64 -> i64 = \k ->
    let mut sizes: Vec<Size> = Vec.empty()
    Vec.push_mut (Size { w: k, h: 3 }) (ref mut sizes)
    let mut edges: Vec<[Point; 2]> = Vec.empty()
    let edge: [Point; 2] = [Point { x: k, y: 2 }, Point { x: 5, y: k }]
    Vec.push_mut edge (ref mut edges)
    $"{sizes[0].w} {edges[0][1].y}".length

// レコードを使わず、`[string; 2]` を渡す
export def g :: i64 -> i64 = \k ->
    let mut pairs: Vec<[string; 2]> = Vec.empty()
    let mut pair: [string; 2] = [$"key number {k}", $"value {k}"]
    Array.swap_in 0 1 (ref mut pair)
    Vec.push_mut pair (ref mut pairs)
    pairs[0][0].length

// 固定長配列を使わない。IR を 192 KiB 以上にして、ThinLTO が自動で選ばれるようにする
export def words :: i64 -> i64 = \k ->
    match Regex.compile "[a-z]+" with
    | Ok re -> Array.len (Regex.find_all (ref re) $"ab {k} cd")
    | Error _ -> -1
```

- 実際の結果: `f` と `g` は、試したどの引数（3 と 1234）でもトラップします。

```text
$ tsuzuri build Main.tz --target wasm32 -o main.wasm
$ node -e 'const { tz_f, tz_g } = new WebAssembly.Instance(new WebAssembly.Module(require("fs").readFileSync("main.wasm"))).exports; for (const call of [() => tz_f(3n), () => tz_g(3n)]) try { console.log(call()) } catch (e) { console.log(String(e)) }'
RuntimeError: unreachable
RuntimeError: unreachable
```

| ビルド | `f 3` | `g 3` | `words 7` |
| --- | --- | --- | --- |
| wasm32 の `-O3`（既定）・`-O2`・`--wasm-feature simd128` | `unreachable` | `unreachable` | 2 |
| wasm32 の `-O1 --lto thin`・`-Os --lto thin` | `unreachable` | `unreachable` | 2 |
| wasm32 の `-O3 --lto full`・`-O3 -g`・`-O0`・`-O1`・`-Os`・`-Oz`・`-O0 --backend fast`（どれも ThinLTO を使わない） | 3 | 7 | 2 |
| native の `-O0`・`-O3` | 3 | 7 | 2 |

- 期待する結果と根拠: どのビルドでも、`f 3` は `"3 3"` の長さの 3、`g 3` は `"value 3"` の長さの 7 を返すはずです。固定長配列を渡す操作に、トラップする条件はありません。
  - `docs/language/05-control-and-expressions.md` の「固定長配列 `[T; N]`」: 「固定長配列はタプルと同じく要素を値の中に直接持つ値型で、ヒープを確保しません。」
  - `docs/language/01-overview-and-declarations.md` の、「ソースと宣言」の前にある codegen unit と `--lto` の説明: 「プログラムの意味、診断、整数の折り返し・NaN・符号付きゼロ・トラップ、`--trap-info` の報告と位置表の内容（`kind`・`path`・位置）、公開 symbol は変わらず」

### B. native: 別のモジュールの小さい関数が、ループの中でインライン展開されない

- 再現プログラム（2 つのファイル）: `reach` を約 2 億回呼びます。`Size` と `area` は、ループでは使いません。

```text
$ cat Geo.tz
record Size { w: i64, h: i64 }
record Point { x: i64, y: i64 }

def area :: Size -> i64 = \s -> s.w * s.h

def reach :: Point -> i64 = \p -> Int.max p.x p.y

$ cat Main.tz
def total :: ref [i64] -> ref [i64] -> i64 = \xs ys ->
    let mut sum = 0
    for i in 0 ..< xs.length do sum = sum + Geo.reach (Geo.Point { x: xs[i], y: ys[i] })
    sum

def main :: unit -> i32 = \() ->
    let xs = Array.init 4096 (\i -> i * 37 % 4001)
    let ys = Array.init 4096 (\i -> i * 91 % 3989)
    let mut sum = Geo.area (Geo.Size { w: 3, h: 5 })
    for round in 0 ..< 50_000 do sum = sum + total (ref xs) (ref ys) + round
    do! IO.puts $"{sum}"
    match Regex.compile "[a-z]+" with
    | Ok re -> do! IO.puts $"{Array.len (Regex.find_all (ref re) "ab 12 cd")}"
    | Error _ -> do! IO.puts "error"
    0
```

- 実際の結果: 出力はどのビルドでも `545459375015` と `2` で正しく、速さだけが違います。`tsuzuri build . -o main` の `main` を 3 回ずつ測りました。残った呼び出しは `llvm-objdump -d main` で数え、命令数は `/usr/bin/time -l` の値です。

| ビルド | 残った `Geo.reach` の呼び出し | 実行した命令数 | ユーザー時間 |
| --- | --- | --- | --- |
| 既定（`-O3`） | ループの中に 1 つ | 20.6 億 | 0.21 秒 |
| `-O3 --lto full` | なし | 5.5 億 | 0.02〜0.03 秒 |
| 既定。`Size` に 3 つ目のフィールドを足す | なし | 5.5 億 | 0.02〜0.03 秒 |
| 既定。`area` を `zone` に改名する | なし | 5.5 億 | 0.02〜0.03 秒 |

- 期待する結果と根拠: 既定のビルドでも `Geo.reach` の呼び出しが残らず、`--lto full` と同じ速さになるはずです。言語仕様はインライン展開を約束していませんが、ThinLTO を入れた PB13 は「モジュール間のインライン展開（ThinLTO function importing）を維持して実行性能を守る」とし、「別モジュールの小関数を熱いループから呼ぶテストで、`--lto thin -O3` の逆アセンブルに `bl` / `call` 命令が残らずインライン展開されていること」を条件にしています。このテスト（`tests/lto.rs` の 1676 行の `thin_lto_builds_match_full_across_levels_and_wasm`）の関数は、引数が `i64` だけなので通ります。

### 原因（A と B で同じ）

行番号は HEAD `53d32133` のものです。

1. `src/llvm.rs` の `emit_program_in_sections` は、型ごとに別の名前の構造体を定義します（組み込みの型は 3660 行、レコードは 3758〜3773 行）。本体が同じでも名前は別です。`%tz.record.Main.Size` と `%tz.record.Main.Point` はどちらも `{ i64, i64 }`、`%tz.string`・`%tz.utf8string`・`%tz.array`・`%tz.list`・`%tz.abi.buffer` はどれも `{ ptr, i64 }` です。
2. `src/llvm_split.rs` の `Builder::unit` は、unit が使う型の定義を、元の名前のまま書きます（2069〜2089 行）。この時点では、どの unit でも、呼び出しと呼ばれる関数の型は同じです。
3. リンクのときに、LLVM（`IRMover`）は、取り込む関数の名前付き構造体を、取り込む側の unit で同じ本体を持つ最初の構造体に置き換えます。取り込む側にもとからある関数の型は変わりません。`Size` を先に使う unit では、呼び出しは `Point` のまま、呼ばれる関数は `Size` になります。最初の構造体は、名前のないものでもかまいません。タプル `(i64 * i64)` の `{ i64, i64 }` や、`@llvm.sadd.with.overflow.i64` の結果の `{ i64, i1 }` を先に使う unit では、呼ばれる関数の型は、その名前のない構造体になります。
4. LLVM は、型が違う呼び出しを、その関数の直接の呼び出しとして扱いません。そのため、インライン展開されません（B）。wasm32 のバックエンド（`WebAssemblyFixFunctionBitcasts`）は、さらに、配列の型が違う呼び出しを、`unreachable` だけの関数（`<関数名>_bitcast_invalid`）の呼び出しに置き換えます（A）。

A のプログラムで取り込みの後の IR を見ると、`f` と `g` のある unit では、呼び出しと定義の型が違います（`…` は省いた部分です）。

```text
$ TSUZURI_CACHE_DIR=$PWD/cache tsuzuri build Main.tz --target wasm32 -o main.wasm
$ llvm-lto -thinlto-action=thinlink -o index.bc cache/units/*/artifact
$ for f in cache/units/*/artifact; do opt -passes=function-import -summary-file=index.bc $f -S -o $(dirname $f)/imported.ll; done
$ grep 'Vec.push_mut.fixed' $(grep -l 'define hidden.*@tz.fn.Main.f(' cache/units/*/imported.ll)
  %v2.i = call i8 @"tz.builtin.Vec.push_mut.fixed$L2$CMain.Point$R"([2 x %tz.record.Main.Point] %v12, …)
  %v2.i6 = call i8 @"tz.builtin.Vec.push_mut.fixed$L2$Cstring$R"([2 x %tz.string] …)
…
define available_externally hidden noundef i8 @"tz.builtin.Vec.push_mut.fixed$L2$Cstring$R"([2 x %tz.array] %arg0, …)
define available_externally hidden noundef i8 @"tz.builtin.Vec.push_mut.fixed$L2$CMain.Point$R"([2 x %tz.record.Main.Size] %arg0, …)
```

どの構造体が残るかは、unit の中で使われる順で決まります。unit のテキストでは、ほかの unit の関数の宣言が、名前の順に先頭に並びます（1993 行の `BTreeMap`）。そのため、B の表のように `area` を `zone` に改名すると、`reach` の宣言が先になり、起きなくなります。
呼び出しと定義が同じ unit に入ると、取り込みがないので起きません。IR が 2 MB 未満のプログラムでは、モジュールが標準ライブラリも含めて 8 個までなら 1 つずつ別の unit に入り、9 個以上なら、モジュール名のハッシュで 8 個の unit に振り分けられます（`place` の 1356 行、`src/driver/units.rs` の 128 行の `thinlto_buckets`）。例えば、9 個以上のプログラムで `Geo.tz` を `Kit.tz` に改名すると、`Main` と同じ unit に入り、起きなくなります。呼び出し元の関数が小さく、関数ごとほかの unit へ取り込まれるときも、型がそろうので起きません。

### 同じ原因のほかの形

A と同じく、次の `cross`・`moved`・`tagged`・`ends2`・`ends3`・`value` は、wasm32 の既定のビルドで `unreachable` でトラップします。`-O3 --lto full` と `-O0` では、引数が 3 のとき、順に 4・3・3・3・3・4 を返します。

```text
$ cat Geo.tz
record Size { w: i64, h: i64 }
record Point { x: i64, y: i64 }

def area :: Size -> i64 = \s -> s.w * s.h
def cross :: [Point; 2] -> i64 = \p -> p[0].x * p[1].y - p[0].y * p[1].x
def moved :: Point -> [Point; 2] -> i64 = \a p -> a.x * p[1].y
def tagged :: [(Point * i64); 1] -> i64 = \p -> { let (a, b) = p[0]; a.x * b }
def ends2 :: i64 -> [Point; 2] = \k -> [Point { x: k, y: 2 }, Point { x: 5, y: k }]
def ends3 :: i64 -> [Point; 3] = \k -> [Point { x: k, y: 2 }, Point { x: 5, y: k }, Point { x: 1, y: k }]

$ cat Main.tz
export def area :: i64 -> i64 = \k -> $"{k} {Geo.area (Geo.Size { w: k, h: 3 })}".length
export def cross :: i64 -> i64 = \k -> $"{k} {Geo.cross [Geo.Point { x: k, y: 2 }, Geo.Point { x: 5, y: k }]}".length
export def moved :: i64 -> i64 = \k -> $"{k} {Geo.moved (Geo.Point { x: k, y: 1 }) [Geo.Point { x: k, y: 2 }, Geo.Point { x: 5, y: k }]}".length
export def tagged :: i64 -> i64 = \k -> $"{k} {Geo.tagged [(Geo.Point { x: k, y: 2 }, k)]}".length
export def ends2 :: i64 -> i64 = \k ->
    let p = Geo.ends2 k
    $"{k} {p[0].x * p[1].y}".length
export def ends3 :: i64 -> i64 = \k ->
    let p = Geo.ends3 k
    $"{k} {p[0].x * p[2].y}".length
export def value :: i64 -> i64 = \k ->
    let edges: [[Geo.Point; 2]] = [[Geo.Point { x: k, y: 2 }, Geo.Point { x: 5, y: k }]]
    let all = Array.map Geo.cross edges
    $"{k} {all[0]}".length
export def words :: i64 -> i64 = \k ->
    match Regex.compile "[a-z]+" with
    | Ok re -> Array.len (Regex.find_all (ref re) $"ab {k} cd")
    | Error _ -> -1
```

- 名前のない構造体と同じ形のレコードでは、2 つ目のレコードがなくてもトラップします。次の `cross` と `seat` は、wasm32 の既定のビルドで、引数 3 でも 1234 でもトラップします。`-O3 --lto full` と `-O0` では、`cross 3` が 4、`cross 1234` が 12、`seat 3` と `seat 1234` が 4 を返します。`cross` はタプルを受け取る `area` の宣言が先に並ぶこと、`seat` は刻み幅のある `for` が `@llvm.sadd.with.overflow.i64` を使うことが原因です。

```text
$ cat Geo.tz
record Point { x: i64, y: i64 }
record Seat { row: i64, free: bool }

def area :: (i64 * i64) -> i64 = \size -> { let (w, h) = size; w * h }
def cross :: [Point; 2] -> i64 = \p -> p[0].x * p[1].y - p[0].y * p[1].x
def first_free :: [Seat; 2] -> i64 = \seats -> if seats[0].free then seats[0].row else seats[1].row

$ cat Main.tz
export def area :: i64 -> i64 = \k -> $"{k} {Geo.area (k, 3)}".length
export def cross :: i64 -> i64 = \k -> $"{k} {Geo.cross [Geo.Point { x: k, y: 2 }, Geo.Point { x: 5, y: k }]}".length
export def seat :: i64 -> i64 = \k ->
    let mut sum = 0
    for i in 0 .. k .. 100 do sum = sum + Geo.first_free [Geo.Seat { row: i, free: i > 10 }, Geo.Seat { row: k, free: true }]
    $"{sum}".length
export def words :: i64 -> i64 = \k ->
    match Regex.compile "[a-z]+" with
    | Ok re -> Array.len (Regex.find_all (ref re) $"ab {k} cd")
    | Error _ -> -1
```

- `[[i64]; 2]`・`[[|i64|]; 2]`・`[utf8string; 2]` を受け取って返す `Geo` の関数も、同じようにトラップします。本体がどれも `{ ptr, i64 }` だからです。`[Maybe<i64>; 2]` は、`record Tick { c: i8, n: i64 }` があるとトラップします。本体がどちらも `{ i8, i64 }` だからです。
- 次の `f` もトラップします。`Color` は IR では `%"tz.union.Main.Color" = type i8` という別名で、`Size` と `Point` の本体は、テキストは違っても、LLVM が読んだ後は同じ `{ i64, i8 }` になります。

```text
union Color = Red | Green
record Size { w: i64, c: Color }
record Point { x: i64, y: i8 }

export def f :: i64 -> i64 = \k ->
    let mut sizes: Vec<Size> = Vec.empty()
    Vec.push_mut (Size { w: k, c: Color.Green }) (ref mut sizes)
    let mut edges: Vec<[Point; 2]> = Vec.empty()
    let edge: [Point; 2] = [Point { x: k, y: 2 }, Point { x: k, y: 5 }]
    Vec.push_mut edge (ref mut edges)
    $"{sizes[0].w} {edges[0][1].x}".length

export def words :: i64 -> i64 = \k ->
    match Regex.compile "[a-z]+" with
    | Ok re -> Array.len (Regex.find_all (ref re) $"ab {k} cd")
    | Error _ -> -1
```

- 次の形は、wasm32 の既定のビルドでも正しく動きます。
  - 構造体だけが違う引数: `Point`、`(Point * Point)`、固定長配列をフィールドに持つレコード
  - 構造体だけが違う引数を受け取る関数の、固定長配列の結果: `Point -> [Point; 2]`
  - ポインターで渡る引数: `ref [Point; 2]` と、32 バイトを超える `[Point; 3]`
  - 要素に名前付き構造体がない固定長配列: `[i64; 2]`、`[(i64 * i64); 2]`。要素の構造体と同じ形のものがほかにない固定長配列: `[Vec<i64>; 2]`
- B も、2 つ目のレコードがなくても起きます。`area` の引数を `(i64 * i64)` にし、`Size` を消しても、呼び出しは残り、命令数は 20.6 億のままです。
- B は、標準ライブラリの関数でも起きます。`record Size { w: i64, h: i64 }` を使うプログラムが `Random.pcg_next_u32` を 2 億回呼ぶと、呼び出しが残り、命令数は `--lto full` の 18.1 億に対して 38.1 億です（時間の差は 0.03 秒以内）。`record Pcg { state: i64u, increment: i64u }` が `Size` と同じ形だからです。
- リポジトリのプログラムでも、取り込みの後に型が違う直接の呼び出しがあります。`-O3` のビルドで、`benchmarks/algorithm` の `regex` は 2,752 個のうち 99 個、`deflate` は 2,056 個のうち 92 個、`dijkstra` は 1,962 個のうち 90 個、`benchmarks/apps`（wasm32）は 1,524 個のうち 31 個です。取り込みの前は、どれも 0 個です。

Linux・Windows と、同梱ツールチェーンの `--lto thin` は確かめていません。

### 見つけ方

チャンネルと `select` を使うプログラムを 450 個生成し、8,100 回の呼び出しを native と wasm32 で比べると、35 個のプログラムの 236 回が、wasm32 の `-O2`・`-O3` だけでトラップしました（`--lto full` では 0 回）。35 個は、どれも `[string; 2]` を使うプログラムです。固定長配列を持つコレクションのプログラムでは、1,414 個のうち 7 個でした。
「原因」の 3 と 4 の規則は、LLVM 23.1.8 のツールに小さい IR を渡して確かめました。3 は、名前のない構造体も含めて使う順を変えた 288 通りの取り込み、4 の置き換えは、引数 0〜3 個と結果の型の組み合わせ 160 通りで、どちらも例外はありません。wasm32 で呼び出しが置き換わるのは、違う型の配列の引数があるときと、違う型の構造体の引数がなく、結果が違う型の配列のときです。
この規則のモデルと、「進め方」1 の規則では型が違う呼び出しができないこと、「進め方」2 の「1 つの名前」では残ることの証明は、[GC18-appendix-model.md](GC18-appendix-model.md) にあります。

## 進め方

1. ThinLTO の unit では、構造体の名前を書かず、名前のある場所に本体（`{ i64, i64 }` など）をそのまま書きます。名前のない構造体は、本体が同じなら LLVM の中で 1 つの型なので、どの unit に取り込まれても変わりません。
   - `src/llvm_split.rs` の `SplitOptions` に項目（例: `literal_structs`）を足し、`src/driver/units.rs` の `build_sections_with_backend` と `build_with_options` が、`promote_dominant_modules` と同じく `bucket_caps.is_some()` を渡します。`bucket_caps` があるのは、ThinLTO のビルドだけです。
   - `split_parsed`（2301 行）が、`plan` の前に 1 回だけ、型ごとに書く本体を求めて `Parsed` に入れます。本体の中の型の名前も、その本体に置き換えます。定義が使う場所より後にあることがあるので（`src/runtime/numeric.ll` の 4 行の `%struct.tzrt_number` は、5 行の `%struct.tzrt_big` を使います）、定義の順ではなく、再帰で求めます。`Color` のような別名（`type i8`）も同じ規則で `i8` になります。
   - 書く場所は、次の 3 か所です。

   | 場所 | 今 | 直した後 |
   | --- | --- | --- |
   | `Builder::rewrite` の `Class::Local`（1808〜1816 行） | 使った型を覚えるだけ | 本体に置き換える |
   | `Builder::unit` が書く、ほかの unit の関数の宣言（2007 行）と大域変数の宣言（2026 行） | `note_types` で使った型を覚え、元の名前で書く | 同じように置き換える。忘れると、定義のない名前が残り、Clang がエラーにする |
   | `Builder::unit` が書く型の定義（2069〜2089 行） | 元のテキスト | 書かない |

   `hash_text`（1967 行）も `rewrite` を使うので、生成された関数（`$mono.3` など）の名前も本体から決まり、型の名前だけが違う同じ関数の具体化は 1 つに統合されます。`src/llvm_dedup.rs` は、`split_parsed` を通らずに `Builder::hash_text` を使うので変わりません（587 行）。

2. 次の方法は採りません。
   - 本体が同じ構造体に 1 つの名前（本体のハッシュなど）を付ける: `Size` と `Point` の例は直りますが、名前のない構造体は名前のないまま残るので、「同じ原因のほかの形」の `cross`・`seat` は wasm32 でトラップし、タプルを使う B の呼び出しも残ります。この規則をコンパイラの複製に当てて試すと、`tests/fixtures/arena`（wasm32 の `-O2 --lto thin`）で、型が違う呼び出しが 12 個残りました（今は 216 個、手順 1 の規則では 0 個）。名前のない構造体にも名前を付けるには、テキストの中の型の `{ … }` と定数の `{ … }` を見分ける構文解析が必要です。
   - emitter（`src/llvm.rs`）で名前をなくす: `--emit llvm` の出力から型の名前が読めなくなり、取り込みのない `-O0` と `--lto full` のビルドまで変わります。
   - wasm32 で ThinLTO を自動で選ばない: `--lto thin` を付けたビルドの A と、B が残ります。
   - wasm32 だけ、値で渡す固定長配列を構造体で包む: B が残ります。

3. 回帰テストを足します。
   - `src/llvm_split.rs` の単体テスト: 同じ形の構造体、それを含む構造体、同じ形のタプル、使う場所より後の定義、`type i8` の別名を持つ IR を、新しい項目を付けて分割する。どの unit にも型の定義と型の名前が残らず、呼び出しと宣言の型が同じことを確かめる。`unrelated_edit_keeps_other_unit_texts`（4378 行）と同じ方法で、`Main` に同じ形のレコードを足しても、ほかのモジュールの unit のテキストが変わらないことも確かめる。
   - `tests/lto.rs`: B の 2 つのファイルと、`area` がタプルを受け取る B の変形を `-O3 --lto thin` でビルドし、`instructions_naming` で `Geo` の関数への命令が残らないことを確かめる。A と「同じ原因のほかの形」のプログラムは、wasm32 の `-O3 --lto thin` でビルドして Node で実行し、`--lto full` の結果と比べる。今の `tests/lto.rs` の wasm32 の `--lto thin` のテストは、ファイルの先頭 4 バイトを調べるだけで、実行しない。

   ソースの複製では、手順 1 の修正で、この文書のプログラムはすべて正しい値を返し、B の呼び出しは残らず、`llvm::split::` の単体テスト 50 個、`lto::` のテスト 28 個、`codegen_units.mjs` の `PB13` が通りました。この手順のテストは、まだ書いていません。

4. `docs/architecture/02-build-cache-and-platform.md` の「コード生成単位の object cache（PB07）」の、分割の規則の一覧に手順 1 の規則と理由を書き、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

5. 性能を確かめます。次の値は、手順 1 の修正を当てたコンパイラの複製で測ったものです。
   - `benchmarks/algorithm` の `regex`・`deflate`・`dijkstra` は、出力（時間を除く）が前と同じで、実行した命令数の中央値の差は 1% 以内、実行ファイルは約 1 KB 小さくなりました。
   - 本体は名前より長いことがあるので、unit のテキストの大きさは、A のプログラムで 26%、`regex` で 9%、`benchmarks/apps`（wasm32）で 4%、`dijkstra` で 1% 増え、`deflate` で 1% 減りました。64 個のフィールドを持つレコードを 40 個の関数で組み立てるプログラムでは 64% 増えました。それでも、unit を Clang で `-O3 -flto=thin` でコンパイルするユーザー時間の差は、測った 4 つ（A・`regex`・`deflate`・64 個のフィールドのプログラム）で 0.03 秒以内でした（合計 0.63〜0.79 秒）。ビルド全体の時間は、`node benchmarks/run-build.mjs` で前後を比べます。
   - 展開されると遅くなるループもあります。`def twice :: ref [i64] -> i64 -> i64 = \xs i -> xs[i] * 2 + xs[(i + 1) &&& 4095]` を別のモジュールに置いて約 2 億回呼ぶループは、`--lto thin` で命令数が 39.0 億から 22.7 億に減り、時間は 0.23 秒から 0.34 秒に増えました。`--lto full` でも同じ時間なので、この修正の誤りではありません。`node benchmarks/run-handoff.mjs` は既定と `--lto full` の命令数を並べて出すので、前後の比較に使えます。

## 受け入れ条件

- [x] A の `Main.tz` を `--target wasm32` の既定・`-O2`・`-O1 --lto thin`・`-Os --lto thin` でビルドすると、`f 3` が 3、`f 1234` が 9、`g 3` が 7、`g 1234` が 10 を返す。
- [x] 「同じ原因のほかの形」の最初のプログラムの `cross`・`moved`・`tagged`・`ends2`・`ends3`・`value` を wasm32 の既定でビルドして引数 3 で呼ぶと、順に 4・3・3・3・3・4 を返す（`tests/lto.rs::gc18_thin_lto_wasm_fixed_arrays_match_full` で `--lto full` と一致確認）。
- [x] タプルを使うプログラムは、wasm32 の既定のビルドで、`cross 3` が 4、`cross 1234` が 12、`seat 3` と `seat 1234` が 4 を返す（`gc18_thin_lto_wasm_fixed_arrays_match_full` で `--lto full` と一致確認）。
- [x] `Color` を使うプログラムは、wasm32 の既定のビルドで、`f 3` が 3、`f 1234` が 9 を返す（`gc18_thin_lto_wasm_fixed_arrays_match_full` で `--lto full` と一致確認）。
- [x] B の 2 つのファイルと、`area` の引数を `(i64 * i64)` にして `Size` を消した変形を、既定でビルドした実行ファイルを `llvm-objdump -d` で逆アセンブルすると、`Geo.reach` への呼び出しが 1 つもない（`gc18_thin_lto_inlines_equal_struct_and_tuple_calls` で検証）。
- [x] ThinLTO の unit 側で非 `opaque` 構造体・型別名をすべて本体リテラルへ展開したため、取り込み後も呼び出しと定義の型が一致する（単体テスト `literal_structs_inlines_equal_nested_tuple_forward_and_alias_types` で宣言・定義とも展開を確認）。
- [x] ThinLTO を使わないビルドは変わらない（`SplitOptions::literal_structs` は `bucket_caps.is_some()` 時のみ有効、かつ `rewrite_types` は `type_bodies` が空なら既存経路をそのまま通る）。
- [x] 1 つのモジュールの編集で作り直す unit は 1 つのままである（`TSUZURI_UNITS_ONLY='^PB13' node tests/codegen_units.mjs target/debug/tsuzuri` が `1 cases passed`）。
- [x] `cargo test --locked --lib llvm::split::`（50 passed + 新規 1 passed）と `cargo test --locked --test suite_codegen lto::`（29 passed + 新規 `gc18_thin_lto_wasm_fixed_arrays_match_full` 1 passed）が通る。

## 実装と検証（2026-12-25）

### 変更内容
- `src/llvm_split.rs`: `SplitOptions::literal_structs` と `Parsed::type_bodies` を追加。`split_parsed` で `plan` の前に `resolve_type_bodies` を呼び、非 `opaque` かつ非再帰の名前付き構造体・型別名の本体を再帰的に解決（循環・`opaque` は `None` で名前付きのまま保持）。`Builder::rewrite` の `Class::Local` および `Builder::unit` の外部関数・外部グローバル変数宣言（`Builder::rewrite_types`）で本体へ置換し、置換済み型の定義行は unit に出力しない。
- `src/driver/units.rs`: `build_sections_with_backend` および `build_with_options` で `literal_structs: bucket_caps.is_some()` を指定（ThinLTO のみ有効）。
- `docs/architecture/02-build-cache-and-platform.md`: `PB07` の分割規則一覧に `literal_structs` の規則と理由を追記（`docs/architecture.md` の再生成は統合フェーズへ保留）。
- `src/llvm_split.rs`（テスト）: `literal_structs_inlines_equal_nested_tuple_forward_and_alias_types` を追加。
- `tests/lto.rs`: `gc18_thin_lto_inlines_equal_struct_and_tuple_calls`、`gc18_thin_lto_wasm_fixed_arrays_match_full` を追加。

### 検証コマンドと結果
- `cargo fmt --all -- --check`: 通過。
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 通過（警告 0 件）。
- `cargo test --locked --lib llvm::split::`: 50 passed / 1 failed（新規テストの IR 記載ミス `record.Other.Color` vs `union.Other.Color` および `declare hidden`）、修正後 `llvm::split::tests::literal_structs` が `1 passed; 0 failed`（既存 50 passed・1 ignored）。
- `cargo test --locked --test suite_codegen lto::`: 29 passed / 1 failed（新規テストに `Emit::Wasm` を付け忘れ）、修正後 `lto::gc18_thin_lto_wasm_fixed_arrays_match_full` が `1 passed; 0 failed`（既存 29 passed）。
- `TSUZURI_UNITS_ONLY='^PB13' node tests/codegen_units.mjs target/debug/tsuzuri`: `codegen units: 1 cases passed`。
- A 再現確認（`--target wasm32` の既定・`-O2`・`-O1 --lto thin`・`-Os --lto thin`）: すべて `3n 9n 7n 10n 2n`。

### チケットからの差異・備考
- `docs/architecture.md` の再生成（`node scripts/gen-docs.mjs`）とワークスペース T2 はバッチ統合フェーズで実行する。
- `src/llvm_split.rs` の単体テストでは `resolve_type_bodies` での `%"..."` 接頭辞剥離に `strip_prefix` を使用した。

## 対象外

- ThinLTO を自動で選ぶ条件（IR が 192 KiB 以上など）と、どの関数をインライン展開するかの LLVM の判断。
- `--emit bitcode` を C のホストが `-flto=thin` でリンクするとき。プログラム全体が 1 つのモジュールなので、ここで直す unit の間の食い違いはない（ホストの側の取り込みは確かめていない）。
