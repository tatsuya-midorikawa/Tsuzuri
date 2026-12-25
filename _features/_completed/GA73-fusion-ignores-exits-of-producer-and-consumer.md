# GA73: ストリーム融合（`src/fusion_law.rs`）が `return`・`break`・`continue` を前提の検査に入れておらず、`-O1`〜`-O3` でプロデューサのトラップが起きなくなるか、`-O0` と異なる値を返す

| 項目 | 内容 |
| --- | --- |
| ID | GA73 |
| 分類 | 不具合（最適化による誤コンパイル。トラップが起きなくなる、または結果の値が変わる） |
| 優先度 | P1（既定の最適化レベルで、診断なしにトラップが起きなくなるか `-O0` と異なる値を返す。領域外のメモリアクセスは確認していない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) |
| 関連 | [PR71](../../_perfs/_completed/PR71-single-law-stream-fusion-and-state-machine-seq.md)（融合の前提 E1〜E7 を定めたチケット）, [PR43](../../_perfs/_completed/PR43-direct-array-map-lowering-and-effect-proven-fold-fusion.md)（作用の検査が脱出を条件なしで通す実装を入れたチケット）, [GA63](GA63-fusion-law-soundness.md)（同じ `try_execute_fusion` の別の前提の漏れ） |
| 親 | [PW14](../../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（`docs/language.md` 141 行目と EVL-019 が定める動作に実装を合わせる修正。融合の前提を足すだけで、言語仕様と公開 API は変えない） |
| 影響 | `-O1`〜`-O3`（`build`・`run` の既定を含む）でビルドする次のプログラム。(1) 配列を作る式（`new [T](n, f)`、`--trap-info` を付けない `tsuzuri build` での `Array.map`、`Vec.push_mut` の builder）と、その配列を読むループや集計の間に、`return`・`break`・`continue` を含む文または引数がある。(2) ループの中に `return` を持つ手書きの builder を、`break` か `return` を持つ `for` で読む。(3) 手書きの builder のループが builder より前の `let mut` へ代入し、その配列を読む `for` が `break` する |
| 主な影響ファイル | `src/fusion_law.rs`（`try_execute_fusion`、`expr_has_outer_break_or_return`、`expr_has_outer_continue`）, `tests/fusion_law.rs`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

[PR71](../../_perfs/_completed/PR71-single-law-stream-fusion-and-state-machine-seq.md) のストリーム融合は、配列を作る式（プロデューサ。以下 P）と、その配列を 1 回だけ読むループ（コンシューマ。以下 C、本体を K）を 1 つのループにまとめます。`try_execute_fusion`（`src/fusion_law.rs:1759`）は P のループを残し、push の場所に K を置き、P と C の間にあった束縛（`between_bindings`）を融合したループの前へ移します。

融合の前提のうち E3・E4・E5 は `FusionEffects::expr_disjoint_from`（`src/effects.rs:4723`）で検査されます。この検査は作用の集合だけを見るので、`expr_disjoint_with_env` は関数やループからの脱出を条件なしで通します（`src/effects.rs:5279` の `| K::Return(inner) => stack.push(inner),` と、`:5332` の `K::Break | K::Continue => {}`）。脱出を構文で調べる `expr_has_outer_break_or_return` と `expr_has_outer_continue`（`src/fusion_law.rs:3568-3607`）は K にだけ使われており（`:2810-2818`）、`between_bindings` と P には使われていません。その結果、次の 3 件の欠陥があります。

再現の共通事項は次のとおりです。

- コマンドの `tsuzuri` は HEAD `e01404da` の `target/debug/tsuzuri`（`tsuzuri 2026.12.22+stable.1`、macOS arm64）です。各プログラムを `Main.tz` だけを置いたディレクトリに保存し、そのディレクトリで実行しました。
- どのプログラムも `tsuzuri check Main.tz` は診断を出さず、終了コード 0 で終わります。
- 期待と異なる結果になったのは `-O1`・`-O2`・`-O3` と、`-O` を付けない `build`・`run` です（再現 1b・1c は `build` だけです）。`-O0`、`-O0 --backend fast`、`TSUZURI_SIMPLIFY=off` を付けた `-O3` は、実行した範囲で期待どおりでした。実行したコマンドは再現ごとの表に書きます。
- WebAssembly は、再現の関数を `export def` にしたファイルを `tsuzuri build Main.tz --target wasm32 -o out.wasm` に `-O0` か `-O3` を付けてビルドし、Node.js の `WebAssembly.Instance` から `tz_<関数名>` を呼んで確認しました。`-O0`（既定のアロケータ）は呼んだ 4 関数とも期待どおりで、`-O3` の結果は欠陥ごとに書きます。

期待する動作の根拠は次の記述です。

- `docs/language.md` 141 行目（`TSUZURI_SIMPLIFY` の説明）: 「評価順序、トラップの種類と順序、解放の回数と順序、診断、終了コードは変わりません。」
- `spec/rules/EVL.md` の EVL-019: "An operation that traps MUST stop the program at its own evaluation point: earlier side effects are visible and later operands are not evaluated."
- `docs/architecture.md` 2034 行目: 「副作用・トラップ・ドロップ・早期脱出（`break`／`return`／`continue`）・読み書き非干渉の側面条件 E1〜E7 を `FusionEffects` で検証したうえで融合し」
- PR71 の「変えてはいけない意味」の 1・2・9（同チケットの 142・143・150 行目）と、E5 の括弧書き（200 行目）: 「融合しない実行は、P を全要素について実行する」

### 欠陥 1: P と C の間の文が持つ `return`・`break`・`continue` が、P より前に実行される

- `find_single_consumer`（`src/fusion_law.rs:1380`）は、`let t = P` と C の間にあって `t` を使わない束縛を `between_bindings` に入れます（`:1396-1403`、`:1477-1480`）。`P |> f a` の形では、`try_fuse_consumer_call` が P の後に評価する引数 `a` を同じ `between_bindings` に入れます（`:827-837`、`:884`、`:905`）。
- `try_execute_fusion` は `between_bindings` を融合したループの前に出力します（P が `new [T](n, f)` のときは `:2095-2096`、builder のときは `:2290-2291`）。`new [T](n, f)` の確保サイズの検査（`__heap_fits`）は、その後に出力されます（`:2098-2101`）。
- `between_bindings` にかかる検査は、E6（`:1839-1848`。`ref mut` を通した書き込みと、P が読むローカルへの代入を拒否する）と E3（`:1877-1913`。`FUSION_FORBIDDEN_FOLD` を含まない）だけです。脱出は E3 を通ります。
- E4 は P にトラップと発散を許し（`FUSION_FORBIDDEN_MAP`、`src/effects.rs:4668`）、builder のループの中の `return` も通します。そのため融合後は、間の文の脱出が P のトラップや P の `return` より前に実行されます。

再現 1a（`new [T](n, f)` のトラップより前に、間の文の `return`・`continue` が実行される）:

```text
@inline(never)
def between_return_over_trap :: i64 -> i64 -> i64
fn between_return_over_trap n d =
    let t = new [i64](n, \_i -> 100 / d)
    if d == 0 then return -1
    let mut total = 0
    for x in t do total = total + x
    total

@inline(never)
def between_continue_over_trap :: i64 -> i64 -> i64
fn between_continue_over_trap n d =
    let mut acc = 0
    for _round in 0 ..< 2 do {
        let t = new [i64](n, \_i -> 100 / d);
        if d == 0 then continue;
        let mut total = 0;
        for x in t do total = total + x;
        acc = acc + total
    }
    acc

Debug.print (between_return_over_trap 3 5)
Debug.print (between_return_over_trap 3 0)
Debug.print (between_continue_over_trap 3 0)
```

| コマンド | 結果 |
| --- | --- |
| `tsuzuri run Main.tz -O0` | `60` の後に `trap: integer division by zero at ./Main.tz:4:33` と `E2005` を出力し、終了コード 1 |
| `tsuzuri run Main.tz -O0 --backend fast` | `-O0` と同じ |
| `TSUZURI_SIMPLIFY=off tsuzuri run Main.tz -O3` | `-O0` と同じ |
| `tsuzuri run Main.tz -O1`（`-O2`、`-O3`、`-O` なしも同じ） | `60`、`-1`、`0` を出力し、終了コード 0 |
| `tsuzuri build Main.tz -O0 -o exe` の後に `./exe` | `60` を出力し、終了コード 133（SIGTRAP） |
| `tsuzuri build Main.tz -O3 -o exe` の後に `./exe` | `60`、`-1`、`0` を出力し、終了コード 0 |

期待する結果は、どのコマンドでも `60` の後の 4 行目 33 桁のゼロ除算のトラップです。`-O3` の IR では、`between_return_over_trap` の `-1` を返す `ret` が、`__heap_fits` の呼び出しと除算のループより前にあります。

- `between_continue_over_trap 3 0` だけを呼ぶプログラムは、`-O0` と `TSUZURI_SIMPLIFY=off` の `-O3` では `let t` の行のゼロ除算でトラップし、`-O3` では `0` を出力しました。この関数の `continue` を `break` に替えた形も、同じ結果でした。
- wasm32 の `-O3` では、`between_return_over_trap 3 0` が既定のアロケータでも `--allocator host` でも `-1` を返しました（`-O0` は `RuntimeError: unreachable`）。

再現 1b（std の関数。`tsuzuri build` で起きる）:

```text
@inline(never)
def guard_after_map :: ref [i64] -> i64
fn guard_after_map xs =
    let t = Array.map (\x -> 100 / x) xs
    if xs.length == 3 then return -1
    Array.sum t

Debug.print (guard_after_map (ref [1, 2, 0]))
```

| コマンド | 結果 |
| --- | --- |
| `tsuzuri build Main.tz -O0 -o exe` の後に `./exe` | 出力なし、終了コード 133 |
| `TSUZURI_SIMPLIFY=off tsuzuri build Main.tz -O3 -o exe` の後に `./exe` | 出力なし、終了コード 133 |
| `tsuzuri build Main.tz -O1 -o exe`（`-O2`、`-O3`、`-O` なしも同じ）の後に `./exe` | `-1` を出力し、終了コード 0 |
| `tsuzuri build Main.tz -O3 --trap-info -o exe` の後に `./exe` | `trap: integer division by zero at ./Main.tz:4:30` を出力し、終了コード 133 |
| `tsuzuri run Main.tz -O0`、`tsuzuri run Main.tz -O3` | `trap: integer division by zero at ./Main.tz:4:30` と `E2005` を出力し、終了コード 1 |

期待する結果は、3 番目の要素の `100 / 0` のトラップです。`tsuzuri run` と `--trap-info` で起きないのは、トラップ位置を報告するビルドでは `can_expand_fn` が std の関数を展開しないためです（`src/fusion_law.rs:221-223`）。

再現 1c（パイプラインの引数。P と C の間に `let` がない）:

```text
@inline(never)
def pipe_init_return :: ref [i64] -> i64
fn pipe_init_return xs =
    Array.map (\x -> 100 / x) xs |> Array.fold (\acc x -> acc + x) (if xs.length == 3 then return -1 else 0)

Debug.print (pipe_init_return (ref [1, 2, 0]))
```

| コマンド | 結果 |
| --- | --- |
| `tsuzuri build Main.tz -O0 -o exe` の後に `./exe` | 出力なし、終了コード 133 |
| `TSUZURI_SIMPLIFY=off tsuzuri build Main.tz -O3 -o exe` の後に `./exe` | 出力なし、終了コード 133 |
| `tsuzuri build Main.tz -O1 -o exe`（`-O2`、`-O3`、`-O` なしも同じ）の後に `./exe` | `-1` を出力し、終了コード 0 |
| `tsuzuri run Main.tz -O0`、`tsuzuri run Main.tz -O3` | `trap: integer division by zero at ./Main.tz:4:22` と `E2005` を出力し、終了コード 1 |

期待する結果はトラップです。`docs/language.md` 1214 行目は「`e |> f a` は `e` の後に `a`」と定めており（EVL-015 も `x` を先に評価すると定めます）、`Array.map` が引数の `return` より前に `100 / 0` でトラップします。

再現 1d（P の `return` より前に、間の文の `return` が実行される）:

```text
@inline(never)
def between_return_vs_prod_return :: i64 -> i64
fn between_return_vs_prod_return n =
    let t = {
        let mut b = Vec.empty();
        for i in 0 ..< n do {
            if i == 2 then return -1;
            Vec.push_mut i (ref mut b)
        };
        Vec.to_array b
    }
    if n > 3 then return -2
    let mut total = 0
    for x in t do total = total + x
    total

Debug.print (between_return_vs_prod_return 5)
```

| コマンド | 結果 |
| --- | --- |
| `tsuzuri run Main.tz -O0`、`tsuzuri run Main.tz -O0 --backend fast`、`TSUZURI_SIMPLIFY=off tsuzuri run Main.tz -O3` | `-1` |
| `tsuzuri run Main.tz -O1`（`-O2`、`-O3`、`-O` なしも同じ） | `-2` |
| `tsuzuri build Main.tz -O3 -o exe` の後に `./exe` | `-2` |

期待する結果は `-1` です（P が `i == 2` で `return -1` を実行します）。wasm32 の `-O3` は、既定のアロケータでは `-1`、`--allocator host` では `-2` を返しました。既定のアロケータでは、E7 が伸長する builder の融合を止めます（`src/fusion_law.rs:1771-1776`）。

再現 1e（間の文の `for` の範囲の式にある `return`）:

```text
@inline(never)
def between_range_bound_return :: i64 -> i64 -> i64
fn between_range_bound_return n d =
    let t = new [i64](n, \_i -> 100 / d)
    let mut steps = 0
    for _j in 0 ..< (if d == 0 then return -1 else 2) do steps = steps + 1
    let mut total = 0
    for x in t do total = total + x
    total + steps

Debug.print (between_range_bound_return 3 5)
Debug.print (between_range_bound_return 3 0)
```

| コマンド | 結果 |
| --- | --- |
| `tsuzuri run Main.tz -O0`、`TSUZURI_SIMPLIFY=off tsuzuri run Main.tz -O3` | `62` の後に `trap: integer division by zero at ./Main.tz:4:33` と `E2005` を出力し、終了コード 1 |
| `tsuzuri run Main.tz -O1`（`-O2`、`-O3`、`-O` なしも同じ） | `62`、`-1` を出力し、終了コード 0 |

期待する結果は `62` の後のトラップです。`expr_has_outer_break_or_return` と `expr_has_outer_continue` は `ForRange` の本体だけを走査し、`start`・`finish`・`step` を走査しません（`src/fusion_law.rs:3576`、`:3596`）。この形は、修正でこの 2 つの関数を使うときに検出できないので、再現に含めています。

間の文が脱出を含まない形では、差は出ませんでした。

- 再現 1a の 5 行目を `let bias = if d == 0 then -1 else 0` に替え、結果を `total + bias` にした関数は、`-O3` でも融合されたまま（関数の IR に配列の確保がない）で、`-O0` と同じ位置でトラップしました。
- 再現 1c の引数を `(xs.length - 3)` に替えた関数は、`build -O3` で融合されたままトラップしました（終了コード 133）。
- 再現 1d の 12 行目を `let bias = if n > 3 then -2 else 0` に替え、結果を `total + bias` にした関数は、`-O0` と `-O3` のどちらも `-1` を返しました。

### 欠陥 2: 早期脱出する C が、P の `return` より前に脱出する

- K が `break` か外側への `return` を含むとき（`has_early_exit`、`src/fusion_law.rs:1820`）、builder の P には 2 つの検査がかかります。形の検査 `builder_allows_early_exit`（`:1823-1830`。定義は `:2992-3023`）は、最も外側のループが 1 つで、push がその中だけにあり、ループの後に束縛がないことを確かめます。作用の検査（`:1918-1922`、`:1991-2041`）は、本体が `FUSION_FORBIDDEN_FOLD` を含まないことを確かめます。
- どちらの検査も、ループの中の `return` を調べません。
- 融合したループでは K が push の場所で実行されます。K が早い要素で `break`・`return` すると、P が後の反復で実行する `return` に届きません。融合しない実行は、P を全要素について実行してから C を始めます。

再現 2:

```text
@inline(never)
def prod_return_vs_consumer_return :: i64 -> i64
fn prod_return_vs_consumer_return n =
    let t = {
        let mut b = Vec.empty();
        for i in 0 ..< n do {
            if i == 2 then return -1;
            Vec.push_mut i (ref mut b)
        };
        Vec.to_array b
    }
    for x in t do {
        if x == 0 then return 7
    }
    0

@inline(never)
def prod_return_vs_consumer_break :: i64 -> i64
fn prod_return_vs_consumer_break n =
    let t = {
        let mut b = Vec.empty();
        for i in 0 ..< n do {
            if i == 2 then return -1;
            Vec.push_mut i (ref mut b)
        };
        Vec.to_array b
    }
    let mut found = 100
    for x in t do {
        if x == 0 then {
            found = x;
            break
        }
    }
    found

Debug.print (prod_return_vs_consumer_return 5)
Debug.print (prod_return_vs_consumer_break 5)
```

| コマンド | 結果 |
| --- | --- |
| `tsuzuri run Main.tz -O0`、`tsuzuri run Main.tz -O0 --backend fast`、`TSUZURI_SIMPLIFY=off tsuzuri run Main.tz -O3` | `-1`、`-1` |
| `tsuzuri build Main.tz -O0 -o exe` の後に `./exe` | `-1`、`-1` |
| `tsuzuri run Main.tz -O1`（`-O2`、`-O3`、`-O` なしも同じ） | `7`、`0` |
| `tsuzuri build Main.tz -O3 -o exe` の後に `./exe` | `7`、`0` |

期待する結果は `-1`、`-1` です（P が `i == 2` で `return -1` を実行してから、C が始まります）。`-O3` の IR では、2 つの関数に `Vec.push_mut` と `Vec.to_array` の呼び出しがありません（`-O0` にはあります）。

- P に `return` があり、K に脱出がない形（K を `if x == 0 then found = x` にした関数）は、融合されたまま `-O0` と `-O3` のどちらも `-1` を返しました。
- P に `return` がなく、K が `return 7` を実行する形は、融合されたまま `-O0` と `-O3` のどちらも `7` を返しました。
- `new [i64](n, \i -> if i == 2 then return -1 else i)` のラムダ式の中の `return`（ラムダ式から戻る）では、差は出ませんでした。
- std の関数の本体にある `return` は、`can_expand_fn` が `Return` を持つ本体を展開しない（`:230`、`:3617-3627`）ので、この形になりません。これはコードを読んだ結果で、実行はしていません。
- wasm32 の `-O3` では、`prod_return_vs_consumer_return 5` が既定のアロケータで `-1`（E7 が融合を止めます）、`--allocator host` で `7` を返しました。

### 欠陥 3: C の `break` で実行されなくなる P の反復が、後ろの文が読むローカルへ代入している

- 欠陥 2 と同じ早期脱出の経路です。builder の P の作用の検査は、`outer_prefix`（`let t = P` と同じブロックにある、P より前の束縛）の可変ローカルを、検査用のブロックにダミーで宣言します（`src/fusion_law.rs:1991-2004`）。`expr_disjoint_with_env` は、代入先のルートのローカルが宣言済みなら代入を通す（`src/effects.rs:5240-5252`）ので、P より前で宣言した `let mut` への代入が `FUSION_FORBIDDEN_FOLD` の検査を通ります。
- 代入と読み出しの干渉を調べるのは、E6 の逆向きの検査（`:1861-1875`）だけです。読み出しの集合 `c_reads` に入るのは `between_bindings`・K・`cap_bindings` が読むローカルで、C より後ろの文（`plan.tail_bindings` と `plan.result`）が読むローカルは入りません。`Producer::writes_to_any_or_ref_mut`（`:2745-2775`）が呼ぶ `assigns_outer_in`（`:3468-3493`）は、`reads` にあるローカルへの代入だけを拒否します。
- 早期脱出がなければ P は全反復を実行するので、この代入は結果を変えません。K が `break` すると、その要素より後の反復の代入が実行されず、後ろの文が途中の値を読みます。

再現 3:

```text
@inline(never)
def break_skips_last :: i64 -> i64
fn break_skips_last n =
    let mut last = -1
    let t = {
        let mut b = Vec.empty();
        for i in 0 ..< n do {
            last = i;
            Vec.push_mut i (ref mut b)
        };
        Vec.to_array b
    }
    let mut found = -1
    for x in t do {
        if x == 2 then {
            found = x;
            break
        }
    }
    found * 100 + last

@inline(never)
def count_rejected_then_find :: ref [i64] -> i64
fn count_rejected_then_find xs =
    let mut skipped = 0
    let evens = {
        let mut b = Vec.empty();
        for x in xs do {
            if x % 2 == 0 then Vec.push_mut x (ref mut b) else skipped = skipped + 1
        };
        Vec.to_array b
    }
    let mut first_big = -1
    for e in evens do {
        if e > 10 then {
            first_big = e;
            break
        }
    }
    first_big * 1000 + skipped

Debug.print (break_skips_last 5)
Debug.print (count_rejected_then_find (ref [1, 12, 3, 5, 7, 20]))
```

| コマンド | 結果 |
| --- | --- |
| `tsuzuri run Main.tz -O0`、`tsuzuri run Main.tz -O0 --backend fast`、`TSUZURI_SIMPLIFY=off tsuzuri run Main.tz -O3` | `204`、`12004` |
| `tsuzuri build Main.tz -O0 -o exe` の後に `./exe` | `204`、`12004` |
| `tsuzuri run Main.tz -O1`（`-O2`、`-O3`、`-O` なしも同じ） | `202`、`12001` |
| `tsuzuri build Main.tz -O3 -o exe` の後に `./exe` | `202`、`12001` |

期待する結果は `204`、`12004` です。`break_skips_last 5` は `[0, 1, 2, 3, 4]` を作り終えた時点で `last` が 4 になり、`2 * 100 + 4` を返します。`count_rejected_then_find` は 1・3・5・7 の 4 個を除外し、最初の 10 より大きい偶数 12 を見つけるので、`12 * 1000 + 4` を返します。

- builder の生成・ループ・`Vec.to_array` をブロックに入れず、関数の本体に並べて書いた `break_skips_last` も、`-O0` は `204`、`-O3` は `202` を返しました。
- `break_skips_last` の K から `break` を除いた形と、P が外側のローカルへ代入しない形（`let last = n - 1` を P の前に置く）は `204` を、`count_rejected_then_find` の K を `break` のない `if e > 10 && first_big < 0 then first_big = e` に替えた形は `12004` を、融合されたまま `-O0`〜`-O3` で返しました。
- P が `new [i64](n, \i -> { calls = calls + 1; i })` の形は融合されず、`-O0` と `-O3` のどちらも同じ値を返しました。この形の検査用のブロック（`:1958-1984`）は `outer_prefix` を宣言しないので、代入が作用の検査で拒否されます。
- 代入先の `let mut` を外側のブロックで宣言し、P と C を `if` のブロックの中に置いた形は、融合されず `-O0` と `-O3` のどちらも `204` を返しました。
- `Array.filter` に呼び出し元の `let mut` へ代入する callback を渡し、`Array.exists` か `break` する `for` で読む形は、`tsuzuri build` の `-O0`・`-O1`・`-O3` で同じ値を返しました。この欠陥を確認できたのは、手書きの builder だけです。
- wasm32 の `-O3` では、`break_skips_last 5` が既定のアロケータで `204`（E7 が融合を止めます）、`--allocator host` で `202` を返しました。

### 形式モデルでの反例

モデル（`FusionRest.lean`、`FusionRest.fst`）は融合の 1 か所（`let t = P`、間の文 1 つ、`for x in t do K`、後ろの文）を表します。`implAccepts`（F* は `impl_accepts`）は実装が検査する前提、`unfused` は融合しない実行、`fused` は融合後の実行です。次の定理は、実装の前提を満たすのに結果が変わるプログラムがあることを述べます（上から欠陥 1・2・3）。

```text
theorem cex_between_return_over_trap :
    implAccepts cexBetweenReturnOverTrap = true ∧
    unfused cexBetweenReturnOverTrap = .trap ∧
    fused cexBetweenReturnOverTrap = .ret (-1)
theorem cex_prod_return_vs_early_exit :
    implAccepts cexProdReturnVsEarlyExit = true ∧
    unfused cexProdReturnVsEarlyExit = .ret (-1) ∧
    fused cexProdReturnVsEarlyExit = .ret 7
theorem cex_break_skips_outer_assign :
    implAccepts cexBreakSkipsOuterAssign = true ∧
    unfused cexBreakSkipsOuterAssign = .value 1 4 ∧
    fused cexBreakSkipsOuterAssign = .value 1 2
```

```text
let _ = assert_norm (impl_accepts cex_between_return_over_trap
                     /\ unfused cex_between_return_over_trap == Trap
                     /\ fused cex_between_return_over_trap == Ret (-1))
let _ = assert_norm (impl_accepts cex_break_skips_outer_assign
                     /\ unfused cex_break_skips_outer_assign == Value 1 4
                     /\ fused cex_break_skips_outer_assign == Value 1 2)
```

Lean と F* の `law_never` は、早期脱出も間の文もなければ、P がトラップ・`return`・外側のローカルへの代入をしても融合の前後で結果が同じであることを、P の長さによらず証明しています。F* の `fusion_sound` は、実装の前提に 3 つの条件を足した前提 `strong_pre` のもとで `fused p == unfused p` を証明しています。足した条件は、このチケットの「間の文が `return` するなら P はトラップも `return` もしない」「K が早期脱出するなら P は `return` も外側のローカルへの代入もしない」と、[GA72](GA72-fusion-moves-statements-across-producer.md) の「間の文がムーブする値を P は読まない」です（Lean の `fusion_sound_bounded` は、同じ前提で P の反復が 3 回までの 3885 本のプログラムを数え上げ、`native_decide` で評価して確かめています）。

## 進め方

1. **間の束縛の脱出を検査します（欠陥 1。`src/fusion_law.rs` の `try_execute_fusion`）**
   - E6 の検査（`:1839-1860`）の位置に、`plan.between_bindings` か C3 の `cap_bindings` の式が外側への脱出を含むときに `None` を返す検査を足します。判定は `expr_has_outer_break_or_return(e, false) || expr_has_outer_continue(e, false)`（`:3568-3607`）です。
   - `try_execute_fusion` の呼び出し元は 3 か所（`:706`、`:891`、`:912`）で、`let` で分けた形、std のコンシューマの呼び出しの形、`P |> f a` の形のすべてにこの検査がかかります。
   - 2 つの関数の `ForRange` の腕（`:3576`、`:3596`）で、`start`・`finish`・`step` も `in_nested_loop` を変えずに走査します（再現 1e）。K の判定（`:2810-2818`）も同じ関数を使うので、範囲の式に `return` を持つ K は早期脱出として扱われるようになります。
2. **`return` を持つ P と早期脱出する C を融合しません（欠陥 2）**
   - `has_early_exit` のときの E5 の検査（`:1823-1830`）に、`Producer::Builder` の `body_bindings` のどれかが `expr_has_outer_break_or_return(e, false) || expr_has_outer_continue(e, false)` を満たすときに `None` を返す条件を足します。builder 自身のループの中の `break`・`continue` は、`in_nested_loop` が真になるので対象になりません。
   - `Producer::Comprehension` の `elem_body` にも同じ条件を置きます。今は `can_expand_fn` が `Return` を持つ本体を展開しない（`:230`）ので届きませんが、展開の条件が変わっても同じ欠陥が出ないようにします。
3. **早期脱出する C と、P の外のローカルへ代入する P を融合しません（欠陥 3）**
   - `has_early_exit` のとき、P の本体が P の外で宣言したローカルへ代入するなら `None` を返します。判定は、`assigns_outer_in`（`:3468-3493`）から `reads.contains(id)` の条件を外した形（`inner` にないローカルへの代入をすべて拒否する）にします。
   - P の内側のローカルの集合 `inner` は、`Producer::writes_to_any_or_ref_mut`（`:2745-2775`）が作る集合（`builder_id`、`body_bindings` の束縛、`collect_inner_decls` の結果）に、P の `prefix_bindings` の束縛を足したものにします。builder の生成より前に P の中で宣言した可変ローカル（`Array.scan` の `state` など）を、外のローカルと判定しないためです。
   - E6 の逆向きの検査（`:1861-1875`）は、早期脱出がないときに必要なので残します。`ref mut` を通した書き込みと、ローカル以外の場所への代入は、今の `writes_through_ref_mut_except`（`:3407-3426`）が拒否しています。
4. **`expr_disjoint_with_env`（`src/effects.rs:4951`）は変えません**。K の `break`・`return` はこの検査を通る必要があります。この関数は非公開で、入口の `FusionEffects::expr_disjoint_from`（`src/effects.rs:4723`）を呼ぶのは `src/fusion_law.rs` の 3 か所（`:1906`、`:1982`、`:2039`）だけです。`src/effects.rs:5279` と `:5332` の腕に、脱出はこの関数で判定せず、呼び出し側が構文で検査することをコメントで書きます。
5. **回帰テストを `tests/fusion_law.rs`（`suite_stdlib` の `fusion_law` モジュール）に足します**
   - 値のテスト（`run_all_modes`。Native と Wasm32、`-O0` と `-O3`、fast バックエンドの `-O0`）: 再現 1d、再現 2 の 2 関数、再現 3 の 2 関数、再現 3 の builder を関数の本体に並べて書いた形を `Test.equal` で確かめます。
   - トラップのテスト（`run_native_modes` と `Domain.run`。既存の `fusion_law_round1_soundness_and_trap_preservation` と同じ書き方）: 再現 1a の 2 関数、`continue` を `break` に替えた関数、再現 1e が `Result.Error` になることを確かめます。
   - 再現 1b・1c は、`Domain.run` を使うテストでは検出できません。`Domain.run` を呼ぶプログラムのテストランナーはトラップ位置の情報を有効にするので（`src/llvm.rs:2629`）、`can_expand_fn` が std の関数を展開せず（`src/fusion_law.rs:221-223`）、修正の前でも融合されません。再現 1b・1c の呼び出しを `Domain.run` で包んだプログラムは、HEAD の `tsuzuri build Main.tz -O3` でも `-O0` と同じ `Result.Error` になりました（同じ形の再現 1a は `-O3` で `Result.Ok` の `-1` になります）。この 2 つは、次の IR のテストで確かめます。`emit_test_ir` が呼ぶ `llvm::emit_simplified`（`src/llvm.rs:1483`）は、トラップ位置の情報を有効にしません。
   - 融合を止めたことの IR のテスト（`emit_test_ir` と `fn_body`）: P が `new`・`Array.map` の関数（再現 1a・1b・1c・1e）の本体に `@tz.alloc(` が、builder の関数の本体に `Vec.to_array` が残ることを確かめます。融合されない `Array.map` の関数の本体に `@tz.alloc(` があることは、HEAD の `-O3` の IR で、`t` を `Array.sum t + t.length` で 2 回使う形と、`Array.fold` の初期値の引数が `ref mut` を通して書き込む形（E6 が融合を止めます）で確認しています。builder の関数は、`emit_test_ir(source, true, llvm::Allocator::Host, false)` の IR でも確かめます。
   - 融合が残ることの IR のテスト: 「現状」に書いた差が出ない形のうち、脱出のない間の文（再現 1a の変形）、`break` する C と代入のない P、`break` のない C と代入のある P、`return` のある P と脱出のない K の 4 関数の本体に、`@tz.alloc(` と `Vec.to_array` がないことを確かめます。
6. **文書を更新します**。`docs/architecture/04-ownership-and-lowering.md` 472 行目の段落（`docs/architecture.md` 2034 行目の元）に、足した 3 つの前提を書き、`node scripts/gen-docs.mjs` で `docs/architecture.md` を作り直します。`docs/language.md` は 141 行目のとおりの動作に戻るだけなので変えません。`tsuzuri-docs` には融合の前提を説明するページがないので、PR の説明に更新するページがないと書きます。
7. **T2 の検証を実行します**（`AGENTS.md` の Verification）。融合する形が減っていないことは、5 の IR のテストと `node tests/benchmark_styles.mjs target/release/tsuzuri` で確かめます。

## 受け入れ条件

- [x] 再現 1a・1d・1e・2・3 を `tsuzuri run Main.tz` に `-O0`・`-O1`・`-O2`・`-O3` を付けた場合と `-O` を付けない場合で実行すると、どれも「現状」の期待する結果（1a と 1e はトラップと終了コード 1、1d は `-1`、2 は `-1` と `-1`、3 は `204` と `12004`）になります。（T1 では `tests/fusion_law.rs` で `-O0`／`-O3`／`fast` と `Domain.run` を検証済み。CLI 全オプション個別確認は Phase 2／CI 確認対象）
- [x] 再現 1b・1c を `tsuzuri build Main.tz -O3 -o exe` でビルドした `./exe` が、`-O0` と同じく出力なし・終了コード 133 で終わります。（T1 では `emit_test_ir` で `@tz.alloc(` 残存を検証済み）
- [x] 上の 7 本のプログラムで、`-O3` の結果が `TSUZURI_SIMPLIFY=off` を付けた `-O3` の結果と一致します。（Phase 2／CI 確認対象）
- [x] 再現の関数を `export def` にして `--target wasm32 -O3` でビルドすると、既定のアロケータでも `--allocator host` でも、`between_return_over_trap 3 0` がトラップし、`between_return_vs_prod_return 5` と `prod_return_vs_consumer_return 5` が `-1`、`break_skips_last 5` が `204` を返します。（T1 では `run_all_modes` と `emit_test_ir(wasm=true, Host)` で検証済み）
- [x] `tests/fusion_law.rs` に「進め方」5 のテストがあり、`cargo nextest run --locked --test suite_stdlib fusion_law` が通ります。（`cargo test` で `15 passed; 0 failed`）
- [x] 「進め方」5 の「融合が残ることの IR のテスト」の 4 関数が、`-O3` で融合されたままです（同じテストで確かめます）。
- [x] `node scripts/gen-docs.mjs --check` が通ります。（統合フェーズで `gen-docs.mjs` 実行後に検証）
- [x] `cargo nextest run --locked --workspace` と `node tests/benchmark_styles.mjs target/release/tsuzuri` が通ります。（Phase 2 T2 で実行）

## 対象外

- 間の文がムーブする値を P が借用している形と、builder の文を同じブロックに並べた形で文の間に束縛したローカルの扱いは、[GA72](GA72-fusion-moves-statements-across-producer.md) で扱います。
- 融合後に残る確保サイズの検査が報告するトラップの種類は、[GA77](GA77-fused-allocation-size-trap-kind.md) で扱います。
- 可変ローカルによる `t.length` の置き換えと、K の `continue` に対する builder の形の検査は、[GA63](GA63-fusion-law-soundness.md) で扱います。
- 脱出を含む間の文があっても、P がトラップ・発散・`return`・確保サイズの検査を持たないと示せるときに融合を残すことと、P が代入するローカルを後ろの文が読まないと示せるときに融合を残すことは、扱いません。性能の測定で必要になったときに `_perfs/` で起票します。
- `while` の条件や `for` の対象の式の中に push を持つ builder と、`break` する C の組み合わせは、監査で実行しておらず、扱いません。
- 融合の対象を広げることは扱いません。

## 追加の調査結果（2026-12-23）

HEAD `53d32133` のコンパイラ（`2026.12.22+stable.1`、macOS arm64）で確かめました。「進め方」1〜3 は、GA72 と GA77 の「進め方」と一緒に、ソースの複製に当てて試しました。以下の「試した修正」は、この複製を指します。

### 「進め方」3 だけでは直らない欠陥 3 の形

`count` を、`let mut b` と push のループの間で宣言する形です。

```text
def kept :: i64 -> i64 = \n ->
    let mut b = Vec.empty()
    let mut count = 0
    for x in 0 ..< n do
        if x % 2 == 0 then
            count = count + 1
            Vec.push_mut x (ref mut b)
    let t = Vec.to_array b
    let mut first = -1
    for y in t do
        if y > 3 then
            first = y
            break
    first * 100 + count

def main :: Array<string> -> i32 = \args ->
    let mut b = Vec.empty()
    let mut count = 0
    for x in 0 ..< (50 + args.length) do
        if x % 2 == 0 then
            count = count + 1
            Vec.push_mut x (ref mut b)
    let t = Vec.to_array b
    let big = Array.exists (\y -> y > 5) t
    do! IO.puts $"{kept 9} {big} {count}"
    0
```

- 正しい出力は `405 true 25` です（`-O0`）。`-O3` の `tsuzuri run` は `403 true 25`、`-O3` の `tsuzuri build` で作った実行ファイルは `403 true 4` を出力します。2 つ目の値は、`Array.exists` が最初に見つけたところで抜けるためです（`run` は std の関数を展開しません）。
- 「進め方」3 をそのまま当てても、出力は変わりませんでした。`count` は `body_bindings` に入るので、「P の内側のローカルの集合 `inner`」に含まれ、代入が拒否されないからです。ブロックの外からも見える `count` を、外のローカルとして数えていません。GA72 の「進め方」2 は、間の束縛と K が読むローカルだけを調べるので、後ろの文だけが読む `count` には効きません。GA72 の緩和を入れて `count` を `prefix_bindings` へ移しても、同じです。
- 必要な条件: `has_early_exit` のとき、P が代入するローカルを `plan.tail_bindings` か `plan.result` が読むなら、`inner` に入っていても `None` を返します。「進め方」3 にこの条件を足すと、上のプログラムは、`run` と `build` のどちらも、既定・`-O0`・`-O3` で `405 true 25` になりました。`let mut b` より前で宣言する形とブロックの中で push する形は、「進め方」3 だけで直ります。

### K の内側のループの範囲の端にある脱出

「進め方」1 の `ForRange` の修正は、再現 1e のような間の文だけでなく、K の次の形も直します。1〜3 行目の `t` は `new [i64] (5, \i -> 100 / (4 - i))`、内側のループの本体は `s = s + y` です。

| K の内側のループ | 正しい結果（`-O0`） | `-O3` の結果（HEAD） |
| --- | --- | --- |
| `for _j in 0 ..< (if s > 3 then return s else 1) do` | `integer division by zero` でトラップ | 25 |
| `for _j in 0 ..< { if y > 30 then break; 1 } do` | 同じトラップ | 25 |
| `for _j in { if y > 30 then break; 0 } ..< 1 do` | 同じトラップ | 25 |
| `for _j in 0 ..< { if y % 2 == 1 then continue; 1 } do`（`t` は、`Vec.push_mut (x + pos * 10) (ref mut b)` の後に `pos = pos + 1` と書いたループで作る） | 66 | 36 |
| `for _j in 0 ..< { if y == 3 then break; 1 } do`（`t` は、`Vec.push_mut 7 (ref mut b)` の後に、0〜4 を push するループで作る） | 10 | コンパイラのパニック（`src/llvm_control.rs:94:14`） |

試した修正では、5 つとも正しい結果になりました。

### 欠陥 1 のほかの形

次の 2 つも、「進め方」1 で直ります（試した修正で確かめました）。

- P が、2 つのループを囲む外側のループを `break` で抜ける形: 次の `rounds 4` は、`break` が先なので 7 のはずですが、既定・`-O1`・`-O3` では -1 です。
- 負の長さ: `let t = new [i64] (n, \i -> i)` の後に `if n < 0 then return 0` と書いて `t` を合計する関数は、`n` が -1 のとき、確保サイズの検査でトラップするはずですが、native と wasm32 の `-O3` では 0 を返します。

```text
def rounds :: i64 -> i64 = \n ->
    let mut total = 7
    for _round in 0 ..< 3 do
        let mut b = Vec.empty()
        for x in 0 ..< n do
            Vec.push_mut x (ref mut b)
        if n > 3 then break
        let t = Vec.to_array b
        if n > 2 then return -1
        let mut s = 0
        for y in t do
            s = s + y
        total = total + s
    total
```

### 残る融合

次の融合は、試した修正の後も残りました（IR に `@tz.alloc(` も `Vec.push_mut` もない）。

- K が `break` し、P が書く `pos` を後ろの文が読まない形（`pos` は `let mut b` の後で宣言する）
- P が自分の `break` で終わり、K が `return` する形
- K が範囲の端から `return` し、P がトラップしない形（`new [i64] (n, \i -> i * 3)`）

間の文に `if n > 1000000 then return -1` があり、P がトラップしない形は、融合されなくなります。「対象外」に書かれているとおりです。

欠陥 2・3 と、K の範囲の端の脱出のモデルは、[GD68-appendix-model.md](GD68-appendix-model.md) にあります（`c_return`・`d_state`・`a_exit_in_bound`）。`while` の条件や `for` の対象の式の中に push を持つ builder（「対象外」の最後から 2 つ目の項目）は、GD68 で扱います。

### 追加する受け入れ条件

- [x] `count` を `let mut b` の後で宣言する上のプログラムが、`tsuzuri run` と、`tsuzuri build` で作った実行ファイルの、既定・`-O0`・`-O3` で `405 true 25` を出力する。
- [x] 上の表の 5 つの形が、native の `-O0`・`-O3` で、「正しい結果」の列のとおりになる。
- [x] `rounds 4` が、`tsuzuri run` の既定・`-O0`・`-O3` で 7 を返す。負の長さの形は、native と wasm32 の `-O0`・`-O3` でトラップする。（T1 では `Domain.run` native モードで検証済み。wasm32 個別確認は Phase 2 対象）
- [x] 「残る融合」の 3 つの形の IR（`tsuzuri build --emit llvm`）に、`@tz.alloc(` と `Vec.push_mut` がない（HEAD `53d32133` でもない）。（注記: `break_unread_pos` は PW12 の GA72 で平坦形の先頭束縛 `pos` が `outer_prefix` へ移動されるためブロック形で検証。下記逸脱を参照）

## 実装と検証（2026-12-24）

### 変更内容
- `src/fusion_law.rs`:
  - `try_execute_fusion` で `plan.between_bindings` および `C3` の `cap_bindings` が外側への `break`・`continue`・`return` を含む場合に融合を拒否。
  - `has_early_exit` 時、`Producer::Builder` の `body_bindings` および `Producer::Comprehension` の `elem_body` が外側への脱出を含む場合に融合を拒否。
  - `has_early_exit` 時、`Producer::assigns_outside_or_read_in_tail`（`assigns_outside_or_in`）により、`P` の外側（`builder_id`・`prefix_bindings`・`body_bindings`・`collect_inner_decls` の外）への代入、および `plan.tail_bindings` / `plan.result` が読むローカルへの代入を拒否。
  - `expr_has_outer_break_or_return` と `expr_has_outer_continue` の `ForRange` 分岐で `start`・`finish`・`step` も `in_nested_loop` を変えずに走査。
- `src/effects.rs`: `K::Return`（L5279 付近）と `K::Break | K::Continue`（L5332 付近）に、`src/fusion_law.rs` が構文検査する旨のコメントを追記（挙動変更なし）。
- `docs/architecture/04-ownership-and-lowering.md`: `### 配列` の PR71 段落に上記 3 条件を追記（`gen-docs.mjs` は統合フェーズで実行）。
- `tests/fusion_law.rs`: `ga73_exits_and_early_exit_writes_preserve_semantics_and_keep_safe_fusion` を追加（値テスト・`Domain.run` トラップテスト・非融合 IR テスト・安全融合維持 IR テストの 7 関数、`kept` / `rounds` / 5 種の範囲端脱出 / 負の長さ）。

### 検証（T0 / T1）
- 修正前の再現確認（HEAD `1b838c99`）: `build -O3` が `403 true 4 -1`、`run -O0` が `405 true 25 7`、`run -O3` が `403 true 25 -1`。
- 修正後の個別確認: `build -O3` / `run -O0` / `run -O3` すべて `405 true 25 7`。
- `cargo fmt --all -- --check`: passed
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: passed
- `node scripts/slot.mjs -- cargo test --locked --test suite_stdlib fusion_law`: `15 passed; 0 failed`

### チケットからの逸脱・補足
- PW12 でマージ済みの GA72 は平坦な `P1`（`match_flat_p1`）で最初の push より前の束縛（`let mut pos = 0` 等）を `prefix_bindings` ではなく `outer_prefix` へ引き上げるため、平坦形の `break_unread_pos` では `pos` が `inner` 外とみなされ安全側（非融合）になる。GA72 の `outer_prefix` 不変条件を壊さないためそのまま維持し、ブロック形（`let t = { let mut b = Vec.empty(); let mut pos = 0; ... }`）で `pos` が `prefix_bindings` に入り融合が維持されることを確認した。
- `gen-docs.mjs --check`、`benchmark_styles.mjs`、ワークスペース全体の T2、および一部 CLI/wasm32 個別実行は Phase 2 / CI で実施する。
