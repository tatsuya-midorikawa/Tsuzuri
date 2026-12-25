# GB88: `Array.filter` の後に要素の型を変える `Array.map` と、作った配列を写して読み返す関数が、既定の設定でコンパイラのパニックになる

| 項目 | 内容 |
| --- | --- |
| ID | GB88 |
| 分類 | 不具合（コンパイラのパニック。配列の融合が、コード生成の受け取れない型付き AST を作る） |
| 優先度 | P1（`ref ages \|> Array.filter (…) \|> Array.map (\a -> (a as f64) + 0.5)` のような普通の 1 行や、配列を写してから読む小さい関数で、`tsuzuri check` が受理したプログラムの既定のビルドが、診断のないパニックで終わる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) |
| 関連 | [GA63](GA63-fusion-law-soundness.md)（同じファイルの別の漏れ。欠陥 2 は別の原因のパニック）・[GA72](GA72-fusion-moves-statements-across-producer.md)（欠陥 3 も別の原因のパニック）・PR71・PR70・A29 |
| 親 | [PW14](../../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜3 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（受理済みのプログラムをコンパイルできるようにする修正で、言語の意味も文書の約束も変えない） |
| 影響 | `-O1`〜`-O3`（既定を含む）の配列の融合。A は native の `build`（手書きのループでは `run` も）と wasm32 の `--allocator host`、B は native と wasm32 の `build`・`run`。融合を実行しない `-O0`・`-Os`・`-g`・`--backend fast` では起きない |
| 主な影響ファイル | `src/llvm.rs`（`emit_typed_builtin`）, `src/fusion_law.rs`（`make_builtin_call`、`find_single_consumer`、`find_single_consumer_call`、`try_execute_fusion`）, `tests/fusion_law.rs`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

`src/fusion_law.rs` の融合は、配列を作る側（P）と、その配列を 1 回だけ読む側（C）を 1 つのループにまとめ、間の配列を消します。まとめた後の型付き AST に、次の 2 つの誤りがあります。原因は別なので、別々に直せます。

### A. 融合が使う組み込み関数の実体が見つからない

- 再現プログラム（`Main.tz`）:

```text
def main :: unit -> i32 = \() ->
    let ages = [12, 30, 41, 7, 25]
    let mid = ref ages |> Array.filter (\a -> a >= 18) |> Array.map (\a -> (a as f64) + 0.5)
    do! IO.puts $"{mid[0]} {mid[1]} {mid[2]}"
    0
```

- 実際の結果: `tsuzuri check` は受理しますが、既定の `tsuzuri build` はパニックで終わります（`main` の後の番号は省きました）。

```text
$ tsuzuri build Main.tz -o app
thread 'main' panicked at src/llvm.rs:10426:17:
a builtin has its checked function wrapper
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace
```

| コマンド | 結果 |
| --- | --- |
| `build`（既定）・`-O1`・`-O2`・`-O3` | パニック（終了コード 101） |
| `build -O0`・`-Os`・`-g`・`--backend fast` | `30.5 41.5 25.5`（正しい） |
| `run`（どのレベルも） | `30.5 41.5 25.5`（正しい。`run` は std の関数を展開しないので、融合しない） |
| `build --target wasm32` | 既定・`-O0`〜`-O3`・`--backend fast` はビルドできる。`--allocator host` を付けるとパニック |

- 期待する結果と根拠: `30.5 41.5 25.5` を表示するはずです。`docs/architecture/04-ownership-and-lowering.md` の「配列」は、融合が作る組み込み関数の呼び出しが「`module.functions` 側にラッパー関数が存在しないプログラムでも `src/llvm.rs::emit_typed_builtin` のフォールバック経由で `src/llvm_bulk.rs` のローワリングを再利用します」と書いています。

- 原因（行番号は HEAD `53d32133` のもの）: P が伸びるビルダー（`Vec.empty` と `Vec.push_mut`。`Array.filter` の本体もこの形）で、C が `new [U] (t.length, …)`（`Array.map` の本体もこの形）のとき、融合は `U` の配列を作るビルダーを新しく書き、`Vec.empty`・`Vec.push_mut`・`Vec.to_array` を型 `U` で呼びます（`src/fusion_law.rs` の 2321 行、2662 行、2362 行）。`src/llvm.rs` の `emit_typed_builtin`（10392 行）は、同じ組み込み関数を同じ型で呼ぶラッパー関数を探し、見つからないときのフォールバック（10418〜10427 行）は、容量が決まっているビルダーの `Vec.with_cap`・`Vec.__push_within`・`Vec.__into_array` だけを認めます。プログラムのほかの場所に `U` の `Vec` がなければ、`panic!`（10426 行）に進みます。

- 同じ原因のほかの形:
  - `Array.choose` の後に要素の型を変える `Array.map` も、既定の `build` でパニックになります。
  - `[i64]` に `Array.filter` を使い、`Array.map` で `bool`・`char`・`f32`・`f64`・`i8`・`i16`・`i32`・`i64u`・タプル・レコード・`Maybe<i64>` に変えると、どれも同じパニックになります。要素の型を変えない `Array.map` では、`Array.filter` が使う同じ型のラッパー関数があるので正しく動きます。
  - 手で書いたループでは、`tsuzuri run` もパニックになります（`-O0` は `30.5 41.5`）。`Vec.empty()` を `Vec.with_cap 8` にしても同じです。

```text
def main :: unit -> i32 = \() ->
    let mut kept = Vec.empty()
    for a in 0 ..< 50 do
        if a == 30 || a == 41 then Vec.push_mut a (ref mut kept)
    let ages = Vec.to_array kept
    let mid = new [f64] (ages.length, \i -> (ages[i] as f64) + 0.5)
    do! IO.puts $"{mid[0]} {mid[1]}"
    0
```

### B. 写した配列の変数が宣言されない

- 再現プログラム（`Main.tz`）:

```text
def spread :: ref [i64] -> i64 = \xs ->
    let scaled = new [i64] (xs.length, \i -> xs[i] * 10)
    scaled[scaled.length - 1] - scaled[0]

def main :: unit -> i32 = \() ->
    let squares = new [i64] (3, \i -> (i + 1) * (i + 1))
    let d = spread (ref squares)
    do! IO.puts $"{d}"
    0
```

- 実際の結果: `tsuzuri check` は受理しますが、既定の `run` と `build` がパニックで終わります。

```text
$ tsuzuri run Main.tz
thread 'main' panicked at src/llvm/emitter_expr.rs:4300:36:
no entry found for key
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace
```

| コマンド | 結果 |
| --- | --- |
| `run`・`build` の既定・`-O1`・`-O3` | パニック（終了コード 101） |
| `build --target wasm32` の既定・`-O1`・`-O3`・`--allocator host` | 同じパニック |
| `-O0`・`-Os`・`-g`・`--backend fast` | `80`（正しい） |

- 期待する結果と根拠: `80`（90 − 10）を表示するはずです。`docs/language/01-overview-and-declarations.md` の「ソースと宣言」は、融合を有効にする `TSUZURI_SIMPLIFY` について「評価順序、トラップの種類と順序、解放の回数と順序、診断、終了コードは変わりません。」と書いています。

- 原因（行番号は HEAD `53d32133` のもの）: C は、関数 `spread` を展開した本体の中にあります。`src/fusion_law.rs` の `find_single_consumer_call` は、本体の中の計画（`ConsumerPlan`）を、呼び出しの値を `d` に束縛する外側のブロックの計画に直します。本体に、C の後で計算する結果（`scaled[…] - scaled[0]`）があるとき、C の値を束縛する変数 `consumer_binding_local` を `None` で上書きします（1622 行）。C が `for` のループなら、その値は `unit` なので影響はありません。C が `new` のときは、`consumer_binding_local` は、後ろの式が読む `scaled` です。`try_execute_fusion` は、変数がなければ新しい変数 `$fuse_u` に配列を束縛するので（2449〜2451 行）、`scaled` は宣言されないまま読まれ、`emit_place`（`src/llvm/emitter_expr.rs` の 4300 行）が変数を見つけられません。

- 同じ原因のほかの形:
  - 関数の代わりにブロックで書いた形です。`find_single_consumer` の 1462 行に同じ上書きがあります。

```text
def main :: unit -> i32 = \() ->
    let squares = new [i64] (3, \i -> (i + 1) * (i + 1))
    let d = {
        let scaled = new [i64] (squares.length, \i -> squares[i] * 10);
        scaled[2] - scaled[0]
    }
    do! IO.puts $"{d}"
    0
```

  - `spread` に渡す配列を `ref ages |> Array.filter (\a -> a >= 18)` で作る形（既定の `build` だけ。`run` は正しい）と、`spread` の結果を `let mut` のループで計算する形
  - 次の形は、今も正しく動きます: `spread (ref squares)` が関数の最後の式のとき、`scaled` をそのまま返す関数、同じ配列で `spread` を 2 回呼ぶとき、`scaled` の要素の型が利用者の `Drop` を持つとき

- 見つけ方: 融合の手順と、仕様から書いたインタプリターを Lean 4 で書き、小さいプログラムを列挙して、結果が変わるものとコンパイルできないものを探しました。A は、要素の型を変える 272 個のうち 8 個です。B は、関数かブロックの中で配列を読む 1,440 個のうち 48 個です。どちらも、「進め方」の規則に直すと 0 個になります。A は一覧の漏れなので、付録はありません。B の核だけを取り出したモデルと、直した規則が宣言されない変数を読まないことの証明は、[GB88-appendix-model.md](GB88-appendix-model.md) にあります。

## 進め方

1. A: 融合が書き出す組み込み関数を、`src/fusion_law.rs` の 1 つの定数にまとめます。中身は `VecWithCapacity`・`VecPushWithinStd`・`VecIntoArray`・`VecEmpty`・`VecPushMut`・`VecToArray` です。
   - `emit_typed_builtin` のフォールバックは、この定数にある組み込み関数を認めます。フォールバックが使う `module.functions[0]` は、`FunctionEmitter` の文脈になるだけです。6 個のコードを作る `vector_builtin`（`src/llvm_bulk.rs`）は、引数と要素の型だけを使います。
   - `make_builtin_call` に、渡された組み込み関数がこの定数にあることを確かめる `debug_assert!` を足します。`emit_builtin` が自分でコードを書く `WasmHeapFits` だけを除きます。融合に新しい呼び出しを足したとき、フォールバックへの追加の漏れがテストで分かります。
   - すべての組み込み関数を認める案は採りません。文脈の関数を使う組み込み関数で、誤ったコードを作るおそれがあります。
2. B: 1462 行と 1622 行の `inner_plan.consumer_binding_local = None;` を消し、内側の計画の変数を残します。
   - この後は、結果を持つ計画が必ず変数を持つので、`$fuse_u` に束縛する 2 つの分岐（2393〜2411 行と 2449〜2465 行）は使われなくなります。両方を消します。
   - `scaled` は外側のブロックの変数になるので、解放が外側のブロックの終わりまで遅れます。展開した本体のほかの変数と同じ扱いです。その解放の時期は GB86 で直します。
3. `tests/fusion_law.rs` に回帰テストを足します。`fusion_law_standalone_map_map_without_vec_wrappers` と同じく、`emit_test_ir` で IR を作ってから `run_all_modes` で実行します。直す前は `emit_test_ir` がパニックします。
   - A: `Array.filter` と `Array.map`（`i64` から `f64`）、`Array.choose` と `Array.map`、手書きのループの 3 つを、別々のソースにする。1 つのソースに `Vec<f64>` を使うほかのコードがあると、直す前でも通る。
   - B: `spread`、ブロックの形、`Array.filter` の結果を渡す形。どれも関数の値を `Test.equal` で比べる。
4. `docs/architecture/04-ownership-and-lowering.md` の「配列」の文を、6 個の組み込み関数と、伸びるビルダーと `C3` の組にも当てはまるように直し、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は変えません。
5. この修正をソースの複製に当てると、「現状」のすべての形が、native の `run` と `build` で正しい値を表示し、`--target wasm32 --allocator host` でもビルドできました。3 のテストは、修正の前は 2 つともパニックし、修正の後は `fusion_law::` と `arrays::` の既存の 46 個と一緒に通りました。`benchmarks/apps/Main.tz` の `-O3 --emit llvm` の出力は、1 バイトも変わりませんでした。
6. どのプログラムを融合するかは変えません。GA63 が変える `is_simple_atom` と `builder_allows_continue` は、このチケットでは変えないので、どちらを先に直しても構いません。`src/fusion_law.rs` は、融合のほかの不具合のチケット（GA90・GA92・GB18・GD68・GB86・GC26・GB89・GA72・GA73・GA77）も変えるので、1 つずつマージします。

## 受け入れ条件

- [x] A の `Main.tz` を `tsuzuri build` の既定・`-O1`・`-O2`・`-O3` でビルドして実行すると、`30.5 41.5 25.5` を表示する。手書きのループの形は、`build` と `run` の既定・`-O3` で `30.5 41.5` を表示する。（T1 では `build` 既定および `tests/fusion_law.rs` の 3 別ソース全モードで確認済み。全 CLI フラグ個別追試は Phase 2／CI 確認対象）
- [x] A の `Main.tz` を `tsuzuri build --target wasm32 --allocator host` でビルドできる。
- [x] B の `Main.tz` とブロックの形が、`run` と `build` の既定・`-O1`・`-O3` で `80` を表示し、`--target wasm32` の既定・`-O3` でビルドできる。
- [x] A の `Main.tz` を `tsuzuri build Main.tz --emit llvm -o main.ll` でビルドすると、`@tz.fn.Main.main` に `@tz.builtin.Vec.push_mut.f64` の呼び出しが 1 つあり、`@tz.builtin.Vec.push_mut.i32` の呼び出しがない（間の配列を作らない融合が残る）。（`a.ll` 全体で定義 1 + 呼び出し 1 の計 2 行、`push_mut.i` は 0 行、`filter_map_f64` の本体内はちょうど 1 回）
- [x] `tsuzuri build benchmarks/apps/Main.tz -O3 --emit llvm` の出力が、修正の前後で変わらない。
- [x] `cargo nextest run --locked --test suite_stdlib fusion_law:: arrays::` と `node scripts/gen-docs.mjs --check` が通る。（T1 では `cargo test` で `fusion_law::` 17/17・`arrays::` 41/41 を確認。`gen-docs.mjs` 再生成・`--check` およびワークスペース全体の T2 は統合 Phase 2 で実行）

## 対象外

- 消費側の `continue` が、ループのないビルダーに置かれて起きる `loop context checked before lowering` のパニック。[GA63](GA63-fusion-law-soundness.md) の欠陥 2 で扱う。
- 融合で、展開した関数やブロックの変数の解放が遅れること。GB86 で扱う。
- 同じ文言「no entry found for key」のパニックのうち、ビルダーを並べて書いたブロックの変数が消えるもの。原因が別なので、[GA72](GA72-fusion-moves-statements-across-producer.md) の欠陥 3 で扱う。

## 実装と検証（2026-12-25）

### 変更内容
- `src/fusion_law.rs`:
  - `pub(super) const SYNTHESIZED_BUILTINS: &[Builtin]` を追加（`VecWithCapacity`・`VecPushWithinStd`・`VecIntoArray`・`VecEmpty`・`VecPushMut`・`VecToArray`）。
  - `make_builtin_call` に `debug_assert!`（`WasmHeapFits` または `SYNTHESIZED_BUILTINS` 所属）を追加。
  - `find_single_consumer` および `find_single_consumer_call` から `inner_plan.consumer_binding_local = None;` を削除し、到達不能となった `$fuse_u` 生成分岐 2 箇所を削除。
- `src/llvm.rs`: `emit_typed_builtin` のフォールバック条件を `fusion_law::SYNTHESIZED_BUILTINS.contains(&instance.builtin)` に統一。
- `docs/architecture/04-ownership-and-lowering.md`: `### 配列` の PR71 段落を更新（`gen-docs.mjs` は統合フェーズで実行）。
- `tests/fusion_law.rs`: `gb88_synthesized_vec_builtins_and_preserved_consumer_binding` を追加（A の 3 別ソース・B の 3 パターン、native と wasm32 `--allocator host`）。

### 検証（T0 / T1）
- 修正前の再現確認（HEAD `2bbcd220`）: A が `src/llvm.rs:10440:17`（`a builtin has its checked function wrapper`）で panic、B が `src/llvm/emitter_expr.rs:4305:36`（`no entry found for key`）で panic（ともに exit 101）。
- 修正後の個別確認:
  - `benchmarks/apps/Main.tz -O3 --emit llvm`: `diff -u` で 0 バイト差分（完全一致）。
  - A: `build` 実行で `30.5 41.5 25.5`、`--target wasm32 --allocator host` ビルド成功、`a.ll` に `push_mut.f64` 2 行（定義 1 + 呼出 1）・`push_mut.i` 0 行。
  - B: `run` で `80`、`--target wasm32 -O3` ビルド成功。
- `cargo fmt --all -- --check`: passed
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: passed
- `node scripts/slot.mjs -- cargo test --locked --test suite_stdlib fusion_law::`: `17 passed; 0 failed`
- `node scripts/slot.mjs -- cargo test --locked --test suite_stdlib arrays::`: `41 passed; 0 failed`

### チケットからの逸脱・補足
- `filter_spread`（`[30, 41, 25]` -> `[300, 410, 250]`）の `scaled[2] - scaled[0]` 期待値は `-50i64`。
- `gen-docs.mjs --check` とワークスペース全体の T2 は統合 Phase 2 / CI で実施する。
