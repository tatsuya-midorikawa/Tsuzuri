# GD14: 配列を作る 2 つのループを融合すると、2 つ目の配列の確保が先に実行され、1 つ目のループのゼロ除算が確保の失敗として報告される

| 項目 | 内容 |
| --- | --- |
| ID | GD14 |
| 分類 | 不具合（最適化。融合がトラップの順序を変える） |
| 優先度 | P3（どちらの順でもプログラムはトラップで終わり、値は誤らない。トラップの種類と位置が違うので、利用者が別の行を調べることになる） |
| 規模 | S |
| 依存 | GB89 |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | PR71・PW07・GA63・GA77（残した検査が報告するトラップの種類。順序は変えない） |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（融合のソースを読んで見つけ、別の担当が再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 要承認: D1（トラップの順序を守るか、確保の失敗を文書の約束から外すか） |
| 影響 | `-O1`〜`-O3`（既定を含む）で、`new` や `Array.map` の結果を、別の `new` や `Array.map` が 1 回だけ読むコード。wasm32 では、2 つ目の配列が既定の上限（16 MiB）を超えるときに起きる |
| 主な影響ファイル | `src/fusion_law.rs`（`try_execute_fusion`）, `tests/fusion_law.rs`, `docs/architecture/04-ownership-and-lowering.md` |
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
- 見つけ方: モデルは使わず、融合が文を並べる順をソースで読み、実行して確かめました。付録はありません。

## 決定事項（要承認）

- **D1**
  - 案 A（既定）: 順序を守る。「進め方」1 の条件を満たさない組を融合しない。文書の約束は変わらない。トラップしうる要素の式から、より大きい要素の配列を作る組では、間の配列の確保が 1 つ残る。`i32` の配列 2 つを `Array.map2` で足し、`Array.map` で `i64` にする組も含む【推定】。2 つ目の入力の添字 `right[index]` が、トラップしうる式と数えられるからである（`src/effects.rs` の 5214〜5224 行）。この組は、今は融合される。入力が 1 つの `Array.map` では、入力の添字が判定の前に外されるので（1931〜1954 行）、融合が残る。
  - 案 B: 融合を変えず、01 の `TSUZURI_SIMPLIFY` の説明に「確保の失敗は、ほかのトラップより先に起きることがある」と書く。速さは変わらないが、`-O0` と `-O3` でトラップの種類が違うことを認める。

## 進め方

1. `try_execute_fusion` で、コンシューマが `NewArray` のとき、次のどちらかを満たす組だけを融合します。
   - 1 つ目の配列の要素の式（ビルダーならループの本体）が、`FUSION_FORBIDDEN_FOLD` の効果を持たない。確保もトラップもせず、必ず終わるので、追い越すトラップがありません。GB89 の「P が無音」と同じ条件なので、その判定を使います。
   - 2 つ目の配列の要素の大きさが、1 つ目の配列の要素の大きさ以下である。個数は同じかそれ以下なので、2 つ目が個数の上限か wasm32 の上限を超えるなら、先にある 1 つ目の検査がトラップします【推定】。大きさは `src/llvm_layout.rs` の `layout_bound` で比べ（1 つ目は下限、2 つ目は上限）、0 バイトの要素は、`WasmHeapFits` と同じく 1 バイトと数えます。`layout_bound` の結果はターゲットによって変わりますが、融合は、`src/llvm.rs` がターゲットを設定する前に実行されます（3094 行の `lower_std_builders` と 3098 行の `target_scope_for`）。融合の前に `target_scope_for` を呼ぶように変えます。`lower_std_builders` は 5711 行からも呼ばれるので、同じ扱いにします。
2. 先に GB89 をマージします。そのチケットは、融合が残した検査をトラップする式に直し、「P が無音」の判定を作ります。逆の順で進めると、残した検査を含む要素の式が、ここで無音と誤って判定されます。そのチケットは、このチケットの順序を「対象外」に挙げています。
3. `tests/fusion_law.rs` に回帰テストを足します。`emit_test_ir` で wasm32 と native の IR を作り、融合されないことを、本体の `@tz.alloc(` の数で確かめます。今は `widen` が 0 個、`mapped` と `scanned` が 1 個（`xs` の確保）で、修正の後は増えます【推定】。次の 2 つの関数は、融合が残ることを確かめます。今の IR では、どちらの本体にも `@tz.alloc(` がなく、`Vec.with_cap` の呼び出しが 1 つあります。

```text
export def silent :: i64 -> i64 = \n ->
    let small = new [i32] (n, \i -> i as i32)
    let wide = new [i64] (small.length, \i -> small[i] as i64 + 1)
    wide[n - 1]

export def same :: i64 -> i64 = \n ->
    let first = new [i64] (n, \i -> 10 / (5 - i))
    let second = new [i64] (first.length, \i -> first[i] + 1)
    second[n - 1]
```

4. `docs/architecture/04-ownership-and-lowering.md` の融合の段落（472 行）に、1 の条件を書き、`node scripts/gen-docs.mjs` を実行します。
5. `benchmarks/`・`examples/`・`std/` のプログラムの既定の IR で、`@tz.alloc(` の数を修正の前後で比べ、融合されなくなった関数（D1 の `Array.map2` の形など）をプルリクエストに書きます。

案 B に決まったときは、01 の文を直し、3 のテストは入れません。

## 受け入れ条件

- [ ] （案 A）`run.mjs` の 3 行目が、既定・`-O0`・`-O3`・`-O0 --backend fast` のすべてで `2500000: integer division by zero at 3:37` になる。1・2 行目は変わらない。
- [ ] （案 A）`mapped` と `scanned` の `--target wasm32` の既定の IR で、割り算のループより前に `Vec.with_cap.i64` の呼び出しがない。
- [ ] （案 A）`silent` と `same` の既定の IR（native と wasm32）の本体に `@tz.alloc(` がなく、融合が残る。
- [ ] （案 B）01 の文が、確保の失敗が先に起きることがあると書いている。
- [ ] `cargo nextest run --locked --test suite_stdlib fusion_law` と `node scripts/gen-docs.mjs --check` が通る。

## 対象外

- 融合が残した検査が消えること（GB89）と、その検査が報告するトラップの種類と位置が違うこと（GA77）。
- 融合で 1 つ目の配列の確保がなくなり、メモリ不足が起きなくなること。03 の文が認めている。
- 融合しても 1 つ目のループのトラップを先に出す別の方法（確保できないときだけ、融合しない版のループを実行するなど）。コードが 2 倍になる。
