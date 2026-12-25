# GD14: 配列を作る 2 つのループを融合すると、2 つ目の配列の確保が先に実行され、1 つ目のループのゼロ除算が確保の失敗として報告される

| 項目 | 内容 |
| --- | --- |
| ID | GD14 |
| 分類 | 不具合（最適化。融合がトラップの順序を変える） |
| 優先度 | P3（どちらの順でもプログラムはトラップで終わり、値は誤らない。トラップの種類と位置が違うので、利用者が別の行を調べることになる） |
| 規模 | M |
| 依存 | GB89 |
| 後続 | [PW14](../../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) |
| 関連 | PR71・PW07・GA63・GA77（残した検査が報告するトラップの種類。順序は変えない） |
| 親 | [PW14](../../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（融合のソースを読んで見つけ、別の担当が再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。起票のときは、修正を試していない。2026-12-24 に、既定案を性能を優先する案へ替え、HEAD `f9bf9498` の複製に当てて試した（D-75）） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。融合を 1 つも減らさず、2 つ目の配列を確保できなかったときだけ、1 つ目のループを実行してトラップを先に出し、その後で確保の失敗を報告する |
| 影響 | `-O1`〜`-O3`（既定を含む）で、`new` や `Array.map` の結果を、別の `new` や `Array.map` が 1 回だけ読むコード。wasm32 では、2 つ目の配列が既定の上限（16 MiB）を超えるときに起きる |
| 主な影響ファイル | `src/fusion_law.rs`（`try_execute_fusion`、新しいパス `recover_allocations`）, `src/llvm.rs`（`lower_std_builders`、ヒープのランタイムの出力）, `src/llvm_bulk.rs`（`vector_builtin`）, `src/llvm_traps.rs`（`runtime_kind`）, `src/check.rs`・`src/check/builtins.rs`・`src/effects.rs`・`src/pinned_rules.rs`（コンパイラ専用の組み込み関数 3 つ）, `tests/fusion_law.rs`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
// 1 つ目の配列の 5 番目の要素が 0 で割る。2 つ目の配列は 1 要素 8 バイト
export def widen :: i64 -> i64 = \n ->
    let small = new [i32] (n, \i -> (10 / (5 - i)) as i32)
    let wide = new [i64] (small.length, \i -> small[i] as i64 + 1)
    wide[n - 1]
```

トラップの種類と位置を表示するスクリプト（`run.mjs`）:

```js
import fs from "node:fs";
const table = JSON.parse(fs.readFileSync("widen.wasm.trap.json", "utf8"));
for (const n of [4n, 1500000n, 2500000n]) {
  const { instance } = await WebAssembly.instantiate(fs.readFileSync("widen.wasm"));
  try { console.log(`${n}: ${instance.exports.tz_widen(n)}`); }
  catch {
    const { kind, span } = table.sites.find(site => site.id === instance.exports.tsuzuri_trap_site());
    console.log(`${n}: ${kind} at ${span.line}:${span.column}`);
  }
}
```

- 実際の結果: 250 万要素では、1 つ目の配列（10 MB）は上限に収まり、2 つ目の配列（20 MB）は収まりません。

```text
$ tsuzuri build Main.tz --target wasm32 --trap-info -o widen.wasm && node run.mjs
4: 6
1500000: integer division by zero at 3:37
2500000: allocation failed at 4:16
```

`-O1`・`-O2`・`-O3` も同じです。`-O0`、`-Os`、`-O0 --backend fast`、`TSUZURI_SIMPLIFY=off` では、最後の行も `integer division by zero at 3:37` です。

- 期待する結果と根拠: どの経路でも `integer division by zero at 3:37` のはずです。`docs/language/01-overview-and-declarations.md` は、融合を切り替える `TSUZURI_SIMPLIFY` について「評価順序、トラップの種類と順序、解放の回数と順序、診断、終了コードは変わりません。」と書いています。`docs/language/03-types-and-memory.md` の「メモリ不足による確保失敗は環境に依存する資源の失敗であり、コンパイラが確保を省いた箇所では起きません。」は、失敗が起きなくなることだけを認めていて、先に起きることは認めていません。
- 原因（行番号は HEAD `53d32133` のもの）: 元の順序は、1 つ目の配列の確保、1 つ目のループ、2 つ目の配列の確保です。`src/fusion_law.rs` の `try_execute_fusion` は、2 つ目の配列の `Vec.with_cap`（`$fuse_out`）を、融合したループの前に置きます（2134〜2143 行）。その前の `WasmHeapFits`（2098〜2101 行）は、1 つ目の配列の大きさしか調べません。1 つ目の配列の要素の式は `FUSION_FORBIDDEN_MAP` で調べられ（1918〜1922 行）、トラップしてもよいので、確保の失敗が要素のトラップを追い越します。
- 同じ原因のほかの形:
  - 標準ライブラリの `Array.map` を 2 回続けた形。次の関数の既定の IR（`--target wasm32 --emit llvm`）では、`Vec.with_cap.i64` の呼び出しが、割り算のループより前にあります。`--trap-info` を付けると std の関数が展開されないので、上の `run.mjs` では見えません。

```text
export def mapped :: i64 -> i64 = \n ->
    let xs = new [ubyte] (n, \i -> i as ubyte)
    let wide = ref xs |> Array.map (\x -> (10 / (5 - (x as i64))) as i32) |> Array.map (\x -> x as i64)
    wide[0]
```

  - 標準ライブラリの、容量の決まったビルダーが 1 つ目の配列を作る形。2314〜2324 行が、同じ位置に `Vec.with_cap` を置きます。次の関数の既定の IR でも、`Vec.with_cap.i64` の呼び出しが割り算より前にあります。

```text
export def scanned :: i64 -> i64 = \n ->
    let xs = new [ubyte] (n, \i -> i as ubyte)
    let wide = ref xs |> Array.scan (\state x -> state + (10 / (5 - (x as i64))) as i32) 0 |> Array.map (\x -> x as i64)
    wide[0]
```

  利用者が `Vec.with_cap n` と `Vec.push_mut` で作る形は、容量のないビルダーとして扱われ、既定の wasm32 では融合されないので（1771〜1776 行）、正しくトラップします。
  - 2 つ目の配列も、後ろのループに融合される形。どちらの配列も確保されませんが、2 つ目の配列の `WasmHeapFits` が、間の文として、1 つ目のループより前に実行されます。次の関数は、wasm32 の既定・`-O3` の 250 万要素で `allocation failed at 3:16`、`-O0` で `integer division by zero at 2:37` になります（位置は、この関数だけを書いたファイルのもの）。

```text
export def chained :: i64 -> i64 = \n ->
    let small = new [i32] (n, \i -> (10 / (5 - i)) as i32)
    let wide = new [i64] (small.length, \i -> small[i] as i64 + 1)
    let mut sum = 0
    for x in wide do
        sum = sum + x
    sum
```

- 見つけ方: モデルは使わず、融合が文を並べる順をソースで読み、実行して確かめました。付録はありません。

## 決定事項

- **D1**（既定案）: 今の融合をすべて残し、2 つ目の配列を確保できなかったときの処理だけを変える。融合したループの前の `Vec.with_cap` を、確保できないときにトラップせず null を返す `Vec.__try_cap` に替える。null のときだけ、push を除いた同じループを実行し、その後で確保の失敗を報告する。1 つ目のループがトラップするなら、そのトラップが先に報告されるので、`-O0` と同じ順になる。文書の約束は変わらない。
  - 確保できたときの経路では、元の確保の失敗の検査が null の比較に置き換わるだけで、ループの本体も確保の数も変わらない。1 つ目のループがトラップしない組と、2 つ目の配列の要素が 1 つ目以下の大きさの組では、今と同じコードを出す。
  - 試した実装の測定値（macOS arm64、`-O3`、命令数は `/usr/bin/time -l` の instructions retired）。プログラムは、`Array.map2` で `i32` の配列 2 つを足し、`Array.map` で `i64` にする関数を繰り返し呼ぶ。

    | 要素数 × 回数 | 今 | D1 | 採らない案 1 |
    | --- | --- | --- | --- |
    | 100,000 × 2,000 | 754.2M 命令、2.74 MB | 754.2M 命令、2.74 MB | 1,066.9M 命令（+41%）、3.13 MB |
    | 8 × 5,000,000 | 545.9M 命令 | 545.9M 命令 | 1,055.9M 命令（+93%） |

  - コードの増加は、対象の関数 1 つにつき、実行されない側の 0〜12 命令（48 バイト以下）である。wasm では、対象の関数があるプログラムに、確保の関数の複製が 1 組加わる（対象の関数が 5 つのファイルで、合わせて 898 バイト）。`examples/`・`benchmarks/`・`tests/fixtures/` には対象の関数がなく、IR は native の 291 個と wasm32 の 248 個のすべてで修正の前後が同じだった。
  - 採らない案 1: 1 つ目のループがトラップしうるときは融合しない。上の表のとおり遅くなり、間の配列の分だけメモリも増える。
  - 採らない案 2: 確保の前に、大きさを上限と比べるだけにする。wasm32 の上限はヒープ全体の大きさなので、ほかの配列が使用中の `live`（「進め方」6）を直せない。
  - 採らない案 3: 動作を変えず、01 の `TSUZURI_SIMPLIFY` の説明に「確保の失敗は、ほかのトラップより先に起きることがある」と書く。`-O0` と `-O3` でトラップの種類が違うまま残る。

## 進め方

行番号は HEAD `f9bf9498` のものです。1〜5 を、GC35 の D2 と一緒にソースの複製に当てて試しました。「受け入れ条件」の動作の項目は、すべて期待どおりでした。融合の組み合わせを乱数で作った関数を wasm32 で実行し、`-O0` と `-O3` の結果を比べると、3,840 回のうち、今のコンパイラが誤るものは 44 個、修正の後は 3 個でした。残りの 3 個は、融合が配列を複製して確保に失敗する別の不具合（GC26）で、今と同じです。`tests/fusion_law.rs`・`tests/arrays.rs` と `effects_`・`contracts::` のテストは通りました。Linux と Windows では試していません。

1. コンパイラ専用の組み込み関数を 3 つ、`WasmHeapFits` の隣に足します（`src/check.rs` の 2336 行、`src/check/builtins.rs` の 990 行、`src/effects.rs` の 535 行、`src/pinned_rules.rs`）。`Builtin::ALL` には入れないので、ソースからは呼べません。出力は `src/llvm_bulk.rs` の `vector_builtin`（878 行）に書き、`src/llvm.rs` の `emit_typed_builtin` の一覧（10422 行）にも足します。
   - `Vec.__try_cap<出力の要素, 消した配列の要素> n`: `Vec.with_cap` と同じ値を返します。大きさが `i64` に収まらないか、確保できないときは、データのポインターを null にします。`n` が 0 のときは、確保せずに null でない固定の値（16）を入れます。こうすると、次の判定が null との比較 1 つで済みます。容量が 0 の `Vec` のポインターは、解放も読み書きもされません。
   - `Vec.__cap_missing (ref out)`: データのポインターが null かどうかを返します。
   - `Vec.__cap_failed n`: `allocation_size` の検査の後、確保の失敗としてトラップします。`src/llvm_traps.rs` の `runtime_kind`（163 行）に、`AllocationFailure` として足します。
   - 出力の要素の大きさが、消した配列の要素の大きさ以下のときは、`Vec.__try_cap` を `Vec.with_cap` と同じ出力に、`Vec.__cap_missing` を定数 `false` にします。その場合に先に失敗するのは、1 つ目の配列の検査だけだからです。大きさは `storage_layout` で求め、0 バイトは 1 バイトと数えます。出力のときに比べるので、融合の時点でターゲットが決まっていなくても構いません。
2. `src/llvm.rs` のヒープの出力（5062〜5121 行）で、`@tz.alloc.try` が使われるときだけ、選ばれたヒープの `@tz.alloc` と、それが呼ぶ関数を複製し、トラップするブロックを `ret ptr null` に替えます。上限つき・threads・`counting`・`small`・native の各ヒープに同じ処理を使えます。threads では、ロックを取る `@tz.alloc`（`src/runtime/heap-wasm-threads.ll`）が別の場所（4974 行）で出力されるので、それも複製の対象に入れます。`counting` は、大きさを書き込む前に null を調べます。`inline_small_alloc_fast_paths`（2231 行）は、`@tz.alloc.try` も空きリストの速い経路に替えます。
3. `try_execute_fusion` が出力の `Vec.with_cap` を作る 2 か所（2134〜2143 行、2314〜2324 行）で、次の順に選びます。
   - 出力の要素の型が、最初に消した配列の要素の型と同じ: `Vec.with_cap`。報告する位置だけ、1 つ目の配列の位置にします。
   - 1 つ目のループが `FUSION_FORBIDDEN_FOLD` の効果を持たない（GB89 の「P が無音」）: 今と同じ `Vec.with_cap`。
   - それ以外: `Vec.__try_cap`。

   `match_p1`・`match_flat_p1`・`has_fusion_candidate` が `Vec.with_cap` を探す箇所は、`Vec.__try_cap` も受け付けるようにします。そうしないと、3 つ以上の配列の融合が途中で止まります。
4. `lower_std_builders`（`src/llvm.rs` の 2992〜3038 行）の繰り返しの後で、`recover_allocations` を 1 回だけ実行します。残った `let mut out = Vec.__try_cap n` の直後に、次の文を挿入します。「同じループ」では、push を、値を評価するだけの式に替え、変数の番号を振り直します。

```text
if Vec.__cap_missing (ref out) then
    <push を除いた同じループ>
    <そのループの後に残った WasmHeapFits の検査>
    Vec.__cap_failed n
```

   この経路は必ずトラップで終わるので、元の経路と合流しません。2 つ目のループの本体は、副作用もトラップもないことを E3 で確かめてあるので、含めても結果は変わりません。
5. 1 つ目のループが無音でないときは、間の文にある `WasmHeapFits` を、融合したループの後へ移します。個数の式は元の位置で不変の変数に束縛し、検査だけを移します。検査の数は変わらず、`chained` の形が直ります。GB89 の「進め方」2 の表の 2 行目は、間の文に直接ある検査を、個数によらず許せるようになります。
6. `tests/fusion_law.rs` に回帰テストを足します。
   - `emit_test_ir` で wasm32 と native の IR を作り、本体の `@tz.alloc(` の数が今と同じことを確かめます。`widen`・`silent`・`same`・`chained` は 0 個、`mapped`・`scanned`・`live` は 1 個、`add2` は 2 個です（融合されない入力の配列の分）。`Vec.__cap_failed` の呼び出しは、`silent`・`same`・`chained` にはありません。
   - wasm32 で実行し、種類と位置を `-O0` と比べます。GB89 が作る `tests/features.mjs` の suite `fusion_traps` の `wasmTraps` に、`widen 2500000`・`live 1500000`・`chained 2500000` を入れます。

```text
export def silent :: i64 -> i64 = \n ->
    let small = new [i32] (n, \i -> i as i32)
    let wide = new [i64] (small.length, \i -> small[i] as i64 + 1)
    wide[n - 1]

export def same :: i64 -> i64 = \n ->
    let first = new [i64] (n, \i -> 10 / (5 - i))
    let second = new [i64] (first.length, \i -> first[i] + 1)
    second[n - 1]

// 使用中の 8 MB の配列があるので、12 MB の配列は、1 つなら上限に収まっても、残りのヒープに収まらない
export def live :: i64 -> i64 = \n ->
    let keep = new [ubyte] (8000000, \i -> i as ubyte)
    let small = new [i32] (n, \i -> (10 / (5 - i)) as i32)
    let wide = new [i64] (small.length, \i -> small[i] as i64 + 1)
    wide[n - 1] + (keep[n % 100] as i64)

export def add2 :: i64 -> i64 -> i64 = \n k ->
    let xs = new [i32] (n, \i -> i as i32)
    let ys = new [i32] (k, \i -> (i * 3) as i32)
    let zs = Array.map2 (\x y -> x + y) (ref xs) (ref ys) |> Array.map (\x -> x as i64)
    zs[n - 1]
```

7. `docs/architecture/04-ownership-and-lowering.md` の融合の段落（472 行）に、確保の失敗の順序と、間の検査を置く場所を書き、`node scripts/gen-docs.mjs` を実行します。
8. 性能への影響は、次のプログラムの命令数で確かめます（D1 の表の 1 行目。2 行目は、要素数を `8 + args.length`、回数を 5,000,000、読む添字を `r % 8` に変えたもの）。

```text
@inline(never)
def add2 :: ref [i32] -> ref [i32] -> [i64] = \xs ys ->
    Array.map2 (\x y -> x + y) xs ys |> Array.map (\x -> x as i64)

def main :: Array<string> -> i32 = \args ->
    let n = 100000 + args.length
    let xs = new [i32] (n, \i -> i as i32)
    let ys = new [i32] (n, \i -> (i * 3) as i32)
    let mut sum = 0
    for r in 0 ..< 2000 do
        let zs = add2 (ref xs) (ref ys)
        sum = sum + zs[r]
    do! IO.puts $"{sum}"
    0
```

9. 先に GB89 をマージします。「P が無音」の判定と、残した検査をトラップする式と数える変更を、3 と 5 で使うからです。逆の順で進めると、残した検査を含む要素の式が、無音と誤って判定されます。

## 受け入れ条件

- [x] `run.mjs` の 3 行目が、既定・`-O0`・`-O3`・`-O0 --backend fast` のすべてで `2500000: integer division by zero at 2:37`（コメント行を除いた `Main.tz` の該当行。元の行 3:37 と同位置）になる。1・2 行目は変わらない。
- [x] `live 1500000` と `chained 2500000` が、wasm32 の既定・`-O0`・`-O3` のすべてで、1 つ目のループの `integer division by zero` を報告する。`silent 2500000` は、どの水準でも `allocation failed` を報告する。
- [x] 「進め方」6 の `@tz.alloc(` の数が、修正の前と同じになる（`widen`・`silent`・`same`・`chained` は 0、`mapped`・`scanned`・`live` は 1、`add2` は 2。native・wasm32 両方で検証）。
- [x] 「進め方」8 の 2 つのプログラムを `-O3` でビルドし、macOS の `/usr/bin/time -l` で比べると、命令数が修正の前を 1% を超えて上回らない（`bench1`: 304,849,260 → 304,958,361 [+0.036%]、`bench2`: 727,579,687 → 727,620,312 [+0.0056%]）。
- [x] `tsuzuri build benchmarks/apps/Main.tz -O3 --emit llvm` の出力が、修正の前後で同じになる（`diff` 0 バイト、`@tz.alloc(` を含む行は 55 行のまま）。
- [x] `cargo test --locked --test suite_stdlib fusion_law::`（20 passed）、`cargo test --locked --test suite_types 6_of_6`（2 passed）、`node tests/features.mjs target/debug/tsuzuri fusion_traps`（2 cases passed）が通る（Phase 2 で `node scripts/gen-docs.mjs --check` とワークスペース T2 を実行）。

## 実装と検証（2026-12-25）

### 変更内容
- `src/check.rs`, `src/check/builtins.rs`, `src/effects.rs`, `src/pinned_rules.rs`, `src/polymorph.rs`, `src/llvm_traps.rs`: コンパイラ専用組み込み関数 `VecTryCapacity`（`Vec.__try_cap`）・`VecCapMissing`（`Vec.__cap_missing`）・`VecCapFailed`（`Vec.__cap_failed`）を `Builtin::ALL` 外に追加。`effects.rs` で確保/トラップ属性を設定し、`llvm_traps.rs::runtime_kind` で `builtin.Vec.__cap_failed` を `TrapKind::AllocationFailure` に分類。
- `src/llvm_bulk.rs`: `vector_builtin` に 3 組み込み関数のローワリングを追加。`storage_layout`（0 バイトは 1 バイト扱い）で出力要素サイズ <= 最初の消去配列要素サイズのときは `Vec.with_cap` と定数 `false` へ縮退。拡大時は 0 長さに非 null 番兵（16）を返し、オーバーフロー・確保失敗時は `null` を返す（`Vec.__cap_failed` は `allocation_size` 検査後に `TrapKind::AllocationFailure` でトラップ）。
- `src/llvm.rs`: `lower_std_builders` の不動点ループ後に `fusion_law::recover_allocations` を 1 回実行。`inline_small_alloc_fast_paths` を `@tz.alloc.try` → `@tz.alloc.fast.try` にも対応。`clone_try_alloc` を追加し、`@tz.alloc.try` または `@tz.alloc.fast.try` が参照される場合のみ選択ヒープの `@tz.alloc`（および推移的にトラップするヒープ内呼び出し先、threads ロック版、small の fast/slow）を複製し、トラップを `ret ptr null` へ置換（`counting` では `%base == null` を検査）。
- `src/fusion_law.rs`: 3 組み込み関数を `SYNTHESIZED_BUILTINS` に追加（GB88 の `emit_typed_builtin` フォールバックと `make_builtin_call` の `debug_assert!` を共用）。`match_p1`・`match_flat_p1`・`has_fusion_candidate` が `Vec.__try_cap` を認識し、`prior_try_elem` と `cap_span` を保持。`try_execute_fusion` で出力要素型 == 最初の消去要素型なら `Vec.with_cap`（最初の配列の span）、`P` が無音なら `Vec.with_cap`、それ以外は `Vec.__try_cap` を選択。`P` が無音でないとき間の文の直接の `WasmHeapFits` は個数式を元の位置で束縛して検査をループ後へ移動（`emit_between_deferring_heap_fits`）。`recover_allocations`（`recover_expr`・`strip_builder_pushes_for`・`freshen_expr`）で `if Vec.__cap_missing (ref out) then <push 除去ループ>; <後置 WasmHeapFits>; Vec.__cap_failed n` を挿入。
- `docs/architecture/04-ownership-and-lowering.md`: `### 配列` の PR71 段落に `Vec.__try_cap`／`Vec.__cap_missing`／`Vec.__cap_failed` と間の文の検査後置を追記（`docs/architecture.md` の再生成は Phase 2 へ保留）。
- `tests/fusion_law.rs`, `tests/fixtures/fusion_traps/Main.tz`, `tests/features.mjs`: `gd14_deferred_output_allocation_keeps_fusion_and_counts`（8 関数の native/wasm32 `@tz.alloc(` 件数、`silent`/`same`/`chained` での `Vec.__cap_failed` 不在、値検証）および `fusion_traps.wasmTraps` への `widen 2500000`・`live 1500000`・`chained 2500000` を追加。

### 検証コマンドと結果
- `cargo fmt --all -- --check`: 通過。
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 通過（警告 0 件）。
- `node scripts/slot.mjs -- cargo test --locked --test suite_stdlib fusion_law::`: `20 passed; 0 failed`。
- `node scripts/slot.mjs -- cargo test --locked --test suite_types 6_of_6`: `2 passed; 0 failed`（`fusion_traps` フィクスチャ更新後の確認）。
- `node scripts/slot.mjs -- cargo build --locked && node tests/features.mjs target/debug/tsuzuri fusion_traps`: `fusion_traps: native/WASM at O0/O3 passed`（`features: 2 cases passed`）。
- wasm32 `--trap-info` 検証:
  - `widen`（既定・`-O0`・`-O3`・`-O0 --backend fast`）: `4: 6`、`1500000: integer division by zero at 2:37`、`2500000: integer division by zero at 2:37`。
  - `live 1500000`（既定・`-O3`・`-O0`）: `integer division by zero at 8:37`。
  - `chained 2500000`（既定・`-O3`・`-O0`）: `integer division by zero at 13:37`。
  - `silent 2500000`（既定・`-O3`・`-O0`）: `allocation failed at 3:16`。
- `--allocator counting` / `--allocator small -O3` IR 確認: `@tz.alloc.try`・`@tz.alloc.base.try`（`%missing = icmp eq ptr %base, null`）、`@tz.alloc.fast.try`・`@tz.alloc.slow.try` の生成を確認。
- `benchmarks/apps/Main.tz -O3 --emit llvm`: 修正前後で差分 0 バイト、`@tz.alloc(` 55 行（不変）。
- Step 8 性能確認（macOS arm64 `-O3`、`/usr/bin/time -l` instructions retired）:
  - `100,000 × 2,000`: 304,849,260 → 304,958,361（+0.036%）。
  - `8 × 5,000,000`: 727,579,687 → 727,620,312（+0.0056%）。

### チケットからの差異・備考
- GB88 との連携: 3 組み込み関数を `fusion_law::SYNTHESIZED_BUILTINS` に登録したため、`src/llvm.rs::emit_typed_builtin` のフォールバックと `make_builtin_call` の `debug_assert!` に別分岐を追加せずに共用できた。
- `node scripts/gen-docs.mjs --check` とワークスペース T2 はバッチ統合 Phase 2 で実行する。

## 対象外

- 融合が残した検査が消えること（GB89）と、その検査が報告するトラップの種類と位置が違うこと（GA77）。
- 融合で 1 つ目の配列の確保がなくなり、メモリ不足が起きなくなること。03 の文が認めている。
- 出力が、容量を決めずに伸びるビルダーになる組で、伸ばす途中のメモリ不足が、1 つ目のループのまだ実行していない要素のトラップより先に起きること。この組は native だけで融合され、起きるかどうかは実行環境のメモリの量による。
