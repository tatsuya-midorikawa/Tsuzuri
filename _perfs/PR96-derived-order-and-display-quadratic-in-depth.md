# PR96: 再帰型の `deriving (Ord)` の `<` と `deriving (Display)` の表示が、値の深さの 2 乗に比例する時間とメモリを使う

| 項目 | 内容 |
| --- | --- |
| ID | PR96 |
| 分類 | 性能（実行時間とメモリ割り当て。`deriving` が生成するコードの計算量） |
| 優先度 | P2（結果は正しい。A は、共通の接頭辞が長いリストの整列のような普通のコードで、手書きのインスタンスの数百倍以上の時間がかかる。B だけなら P3） |
| 規模 | L |
| 依存 | GC78（先にマージする。理由は「進め方」3） |
| 後続 | [PW14](PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | A06・A07・A19・D29・PR12 |
| 親 | [PW14](PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（`deriving` の規則を Lean 4 のモデルで調べ、比較の回数を式にして見つけた。別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」の比較の規則は、ユーザーのコードで書いて試した。コンパイラの修正は試していない） |
| 承認 | 不要（比較の結果、表示の文字列、副作用のあるメソッドの呼び出しの回数と順番を変えない） |
| 影響 | A: `deriving (Ord)` を付けた、自分自身を含むレコードと union の `<`・`<=`・`>`・`>=`。それを使う `sort`・`Map`・`Set` なども遅くなる。B: 同じ形の型の `deriving (Display)`。自分自身を含まない型では、定数倍だけである。比較の回数は、native の `-O0`・`-O3`・`--backend fast` と wasm32 の `-O0`・`-O3` で同じである（B の wasm32 は確かめていない） |
| 主な影響ファイル | `src/derive.rs`（`Ord` と `Display` の生成）, `src/llvm_compare.rs`（`comparison_field`）, `src/llvm_display.rs`（`structural_display`）, `src/runtime/display.ll`, `src/runtime/display_compact.ll`, `src/polymorph.rs`（`BUILTIN_CLASSES`）, `src/polymorph/classes.rs`（既定のメソッド）, `src/polymorph/specializer.rs`（`union_method`）, `src/const_machine.rs`, `tests/deriving.rs`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

### A. `<`・`<=`・`>`・`>=`

- 再現プログラム（`Main.tz`。最後の要素だけが違う、長さ `n` の 2 つのリストを比べます）:

```text
union Chain = End | Link of i64 * Chain deriving (Eq, Ord)

def chain :: i64 -> i64 -> Chain = \n last ->
    let mut out = Link (last, End)
    for i in 1 ..< n do out = Link (i, out)
    out

def main :: unit -> i32 = \() ->
    for n in [2000, 4000, 8000] do
        let a = chain n 1
        let b = chain n 2
        let! t0 = Time.mono ()
        let equal = a == b
        let! t1 = Time.mono ()
        let less = a < b
        let! t2 = Time.mono ()
        let eq_us = (Result.get t1 - Result.get t0) / 1000
        let lt_us = (Result.get t2 - Result.get t1) / 1000
        do! IO.puts $"n={n}: == {equal} {eq_us} us, < {less} {lt_us} us"
    0
```

- 実際の結果（ほかの処理も動いているマシンでの 1 回の値）: `==` の時間は長さに比例し、`<` の時間は、長さが 2 倍になると 4〜9 倍になります。

```text
$ tsuzuri run Main.tz
n=2000: == false 4 us, < true 3345 us
n=4000: == false 7 us, < true 13396 us
n=8000: == false 15 us, < true 124944 us
```

マシンによらない値として、要素の型の `Eq`・`Ord` を手で書き、呼び出しを数えました。`==` は `n` 回、`<` は `n(n+1)/2 + 1` 回です（`n` が 100・200・400・800 のとき、5,051・20,101・80,201・320,401 回）。先頭の 900 個が同じ 1,000 要素のリスト 200 個を `Vec.sort` で並べると 2〜7 秒かかり、同じ順序を手で書いたインスタンスでは 3〜4 ms です（どちらも、マシンの負荷で変わります）。

- 期待する結果と根拠: `<` も `==` と同じく、最初に等しくない成分まで 1 回だけ走査するはずです。
  - `docs/architecture/03-frontend-and-types.md`「多相性」は、構造的な比較について「最初の不一致を検出した時点で短絡評価して高速に終了します。」と書いています。言語リファレンスには、時間についての約束はありません。
  - `AGENTS.md` は「Equivalent builtin and operator forms must not accidentally select different performance paths.」と定めています。同じ値の組み込みのリスト `[|i64|]` の `<` は、長さに比例します。

- 原因（行番号は HEAD `53d32133` のもの）: `src/derive.rs` 1168〜1189 行は、レコードの各フィールドの比較を `if Eq.eq l.f r.f then <次のフィールド> else Ord.lt l.f r.f` の形で生成します。タプル（union のペイロード）・配列・リストの要素を比べる `src/llvm_compare.rs` 37〜57 行の `comparison_field` も同じ形です。フィールドが値の残り全体を含むとき、`Eq.eq` が違う成分まで走査し、続く `Ord.lt` が 1 段下から同じ走査をくり返すので、深さ `d` の時間は `T(d) = d + T(d - 1)` になります。

- 同じ原因のほかの形: `next: Maybe<Node>` のフィールドを持つレコード、`Add of Expr * Expr` の左に深い木、配列をペイロードに持つ union も、深さの 2 乗です。釣り合った木では約 2 倍です。`Add of Expr * Expr` は、いちばん深い左の葉が違うとき、葉の比較が `n` 回だけなのに、段ごとに葉まで降り直すので時間が 2 乗になります（`n` が 2,000・4,000・8,000 で、18・90・809 ms）。葉の比較の回数では、この形の遅さを見つけられません。

### B. `Display`

- 再現プログラム（`Main.tz`）:

```text
union Chain = End | Link of i64 * Chain deriving (Display)

def chain :: i64 -> Chain = \n ->
    let mut out = End
    for i in 0 ..< n do out = Link (i % 10, out)
    out

def main :: unit -> i32 = \() ->
    for n in [500, 1000, 2000] do
        let value = chain n
        let start = Alloc.snapshot ()
        let text = Display.display (ref value)
        let used = Alloc.since start
        do! IO.puts $"n={n}: {String.len (ref text)} units, {used.bytes} bytes"
    0
```

- 実際の結果: 文字列の長さが 2 倍になると、割り当てるバイト数は 4 倍になります。`n = 32000` では約 10 GB を割り当て、2〜4 秒かかりました。

```text
$ tsuzuri run Main.tz --allocator counting
n=500: 5003 units, 2521479 bytes
n=1000: 10003 units, 10042979 bytes
n=2000: 20003 units, 40085979 bytes
```

- 期待する結果と根拠: 割り当てが、文字列の長さに比例するはずです。文字列の片を 1 つの `Vec` に集めてから 1 回で連結する手書きの関数は、同じ文字列を、長さに比例する時間とメモリで作ります。計算量を制限として書いた文書はありません。`AGENTS.md` の「maximum practical performance」の方針が根拠です。
- 原因: `src/derive.rs` 1461〜1480 行は、case の表示を `"Link " + <ペイロードの文字列>` で作ります。`src/llvm_display.rs` 663〜714 行の `structural_display` は、要素の完成した文字列を配列に集め、`@tz.display.join` で新しい文字列に写します。どの段でも、その下のすべての文字列を写し直します。

- 見つけ方（A・B）: 25 種類のスカラー型と、タプル・レコード・union・配列・リストを組み合わせた型の比較と表示の規則を Lean 4 で書き、実装と比べました。`deriving` の結果に違いはなく、呼び出しの回数だけが深さの 2 乗でした。上の漸化式から分かるので、モデルは付けていません。

## 進め方

1. A: 組み込みの型クラス `Ord` に、ソースから呼べない内部のメソッドを 1 つ足します（以下 `__order`）。演算子と 2 つの値を受け取り、「等しい」か、「最初に等しくない成分で求めた、その演算子の結果」を返します。`deriving`、構造的なインスタンス（タプル・配列・リスト）、匿名共用体は、成分ごとに `__order` を 1 回だけ呼び、「等しい」なら次へ進み、そうでなければその結果を返します。`<` と `>` は「等しい」を `false` に、`<=` と `>=` は `true` に変えて返します。
2. 手で書いた `Eq` か `Ord` を持つ型の既定の `__order` は、今と同じく `Eq.eq` を呼び、等しくなければその演算子の `Ord` のメソッドを呼びます。`Ord` が `Eq` より粗い型でも、NaN でも、結果は変わりません。既定のメソッドの合成は、D29 の `encode_into`（`src/polymorph/classes.rs` 1398 行）と同じ方法で書けます。`Eq` を手で書き、`Ord` に `deriving` を使う型では、その型の値どうしの `<` は、今も手書きの `Eq` を呼ばずにフィールドを比べます。手書きの `Eq` が呼ばれるのは、その型がほかの型の成分のときだけなので、この型の `<` を `__order` から作ってはいけません。
3. `__order` を使うのは、`__order` から呼ばれるメソッドがすべて純粋だと証明できる型だけにします。ほかの型では、今の走査を残します。
   - 理由: `Eq` と `Ord` のメソッドは、共有のカウンターを変えるような、純粋でない関数でもよく、呼び出しの回数がプログラムから見えます。最後の要素だけが違う 2 要素の `Chain` の `<` は、今は要素の `Eq.eq` を 3 回、`Ord.lt` を 1 回呼びますが、`__order` では 2 回と 1 回です。3 回目の `Eq.eq` から答えを反転する要素では、`<` の結果も `false` から `true` に変わりました（`__order` をユーザーのコードで書いて比べた。`-O0`・`-O3`）。純粋なメソッドは、同じ引数に同じ結果を返すか、同じトラップを起こすので、2 回目からの呼び出しを省いても変わりません。
   - 判定: 特殊化の後に、`__order` の関数を `pure_rules::reachable_effect` に渡し、`Ok(None)` のときだけ使います（`src/llvm_parallel.rs` の `parallel_callback_is_pure` と同じ使い方）。副作用があるとき、証明できないとき、調べる量の上限を超えたときは、今の走査にします。`deriving` は両方の本体を作り、使わないほうは出力しません。
   - GC78 を先に直します。今の `pure_rules` は、`StructuralCompare` が呼ぶ要素のメソッドを調べません。共有のカウンターを変える `Eq` を持つ要素の `Chain` を `<` で比べる `pure def` も受理するので、この判定に使うと、副作用のある型を純粋とみなします。
4. 自分自身を含まないフィールドは今のコードのままにします。整数の配列の `==` が使う `memcmp` の経路（PR12）を失わないためです。
5. `StructuralCompare` を読む定数の評価器、効果と所有権の検査、`prove` を合わせます（`StructuralCompare` を含む `src/` のファイルは 16 個）。
6. B: `Display` に、1 つのバッファへ追記する内部のメソッドを、手順 1・2 と同じ方法で足します。`display` は、バッファを作ってこのメソッドを呼ぶだけにします。手で書いた `Display` の既定は、`display` の結果を追記します。どの要素の `display` も、今と同じく左から順に 1 回ずつ呼ばれるので、純粋かどうかの判定は要りません。構造の中の文字列の引用符とエスケープ（`DisplayQuoted`）は変えません。
7. `docs/architecture/03-frontend-and-types.md`「多相性」に、比較と表示の計算量と、純粋でないメソッドを含む型の `<` は深さの 2 乗のままであることを書きます。

1 と 2 の規則は、`union Tree = Leaf of f64 | Node of Tree * Tree` の比較をユーザーのコードで書いて試しました。葉が 0・1・NaN で、深さが 2 以下の木 147 個のすべての組（21,609 組）で、4 つの演算子の結果が `deriving (Ord)` と同じでした。最後の葉だけが違う長さ 8,000 の列の比較は 23 us で、長さに比例しました。

A と B は別のコードなので、別の PR に分けられます。

## 受け入れ条件

- [ ] A: 要素の型の比較の呼び出しを数えるテストで（純粋なまま数えるため、`Eq` と `Ord` のメソッドの中で配列を 1 つ確保し、`--allocator counting` の `Alloc.since` の `allocs` を読む）、最後だけが違う長さ `n` の 2 つの値の `<`・`<=`・`>`・`>=` が、`2n + 2` 回以下になる（リスト状の union、`Maybe<Node>` のフィールドを持つレコード、`Fork of Item * Tree * Tree` の左に深い木、配列のペイロード。今は、どの形も `n(n+1)/2` 回以上）
- [ ] A: 呼び出しを順に記録する `Eq`・`Ord` を持つ要素では、4 つの演算子の結果と、呼ばれたメソッドの列が、native と wasm32 の `-O0`・`-O3` で今と同じである（最後だけが違う 2 要素の `Chain` の `<` は、`Eq.eq` が 3 回、`Ord.lt` が 1 回。3 回目の `Eq.eq` から答えを反転する要素では `false`）
- [ ] A: `Fork of Tree * Tree` の左に深い木で、いちばん深い葉だけが違う 2 つの値の `<` の `-O3` の時間が、深さを 2,000 から 8,000 にしたとき 8 倍以下になる（今は 40 倍以上。手元のマシンで測り、CI の合否には使わない）
- [ ] A: NaN の葉、`Eq` だけ、`Ord` だけ、両方を手で書いた型の成分を含む値で、4 つの演算子の結果が変わらない
- [ ] B: `--allocator counting` で、再現プログラムの割り当てバイト数が、`n` を 2 倍にしたとき 2.5 倍以下になり、表示の文字列は変わらない。呼び出しを記録する `Display` を持つ要素は、左から順に 1 回ずつ呼ばれる
- [ ] スカラーだけのレコードの `<` と `display` の `-O3` の IR で、呼び出しと割り当てが増えない
- [ ] 今も正しい形が変わらない: `cargo nextest run --locked --test suite_types deriving::` と、`tests/deriving.rs` の期待値を変えない全テストが、native と wasm32 の `-O0`・`-O3` で成功する

## 対象外

- 深い値の比較と表示が、深さに応じてコールスタックを使うこと（`docs/language/01-overview-and-declarations.md` 1926〜1927 行が書いている制限）。
- `Hash`・`Encode`・`Decode` の `deriving`。
- NaN を含むキーの整列の順（GB53）。
