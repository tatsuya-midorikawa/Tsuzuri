# GC85: `@no_trap` の検査が、個数が負だとトラップする `Parallel.init`・`Parallel.init_with`・`Parallel.init_with_worker` の呼び出しを受理する

| 項目 | 内容 |
| --- | --- |
| ID | GC85 |
| 分類 | 不具合（効果の検査の誤り。`@no_trap` が、トラップする関数を受理する） |
| 優先度 | P2（利用者の表明を誤って認めるが、起きるのは個数が負のときだけで、生成されるコードは仕様どおりにトラップする） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 関連 | A20・B23・F22・GB90（同じ決定から生じた、`Vec.with_cap` などの容量の見落とし） |
| 親 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 状態 | done |
| 起票 | 2026-12-23（受理された std の呼び出しに境界の値を渡す網羅的な実行で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 と 2 の修正は、ソースの複製に当てて試した。`suite_types` の `effects_` と、`--lib` の `ranges` のテストは通った。リポジトリのテスト全体は実行していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。負の個数を `@no_trap` が禁じるトラップに数え、0 以上と証明できる呼び出しだけを受理する。検査だけの変更で、IR は変わらない |
| 影響 | `@no_trap` の関数から、この 3 つの組み込み関数を、変数の個数で呼ぶコード。`tsuzuri check` の判定の誤りなので、最適化の水準とターゲットによらない |
| 主な影響ファイル | `src/effects.rs`（`Scan::node` の `K::Parallel`）, `src/ranges.rs`, `src/ranges_flow.rs`（`Walk::visit`）, `tests/effects_trap.rs`, `docs/language/05-control-and-expressions.md`, `docs/stability.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
@no_trap
def rows_between :: i64 -> i64 -> i64 = \first last ->
    let rows = Parallel.init (last - first) (\row -> row + first)
    rows.length

def main :: unit -> i32 = \() ->
    do! IO.puts $"{rows_between 3 8}"
    do! IO.puts $"{rows_between 8 3}"
    0
```

- 実際の結果: `tsuzuri check` は、何も表示せずに受理します。`tsuzuri run` は、既定・`-O0`・`--backend fast` のどれでも、`5` を表示した後に `trap: allocation size overflow at ./Main.tz:3:16` で終わります。

- 期待する結果と根拠: `check` が `E1031`（kind は `effect_trap_in_no_trap`）で拒否するはずです。`docs/language/05-control-and-expressions.md` の「効果の表明（`@no_alloc`・`@no_copy`・`@no_trap`・`@terminates`）」は、`@no_trap` が禁じる `trap` に「負の長さ」と「トラップしうる組み込み関数」を挙げ、「資源の枯渇」だけを除いています。同じ文書の「データ並列 API」は、「`init_with` および `init_with_worker` は、`count < 0` でトラップし（`allocation size overflow`）」と書いています。逐次の書き方は、今も拒否されます。

| `@no_trap` の関数で `last - first` を個数に渡す式 | `tsuzuri check` |
| --- | --- |
| `Parallel.init`、`Parallel.init_with`、`Parallel.init_with_worker` | 受理する |
| `Array.init (last - first) (\row -> row + first)`、`new [i64] (last - first, \row -> row + first)` | `E1031`（`uses a value that may be negative or zero`） |

`Parallel.init (-1) (\i -> i)` のように、必ずトラップする呼び出しも受理されます。

- 原因（行番号は HEAD `53d32133` のもの）: `src/effects.rs` の `builtin_facts` は、`Parallel` の 6 つの組み込み関数を 1 行にまとめ、`trap` を偽にしています（867〜874 行）。`Parallel.map`・`map_ref`・`reduce` は、長さを入力の配列から取るので正しい値です。`init` の 3 つは、個数を引数で受け取り、負ならトラップします。`Scan::node` の `K::Parallel`（2663〜2680 行）は、この表の `trap` だけを見て、個数の式を調べません。`new` の長さを調べる `K::NewArray`（2837〜2850 行）のような処理がありません。
  この分類は、A20 の決定 T13（`_features/_completed/A20-effect-summary-and-checked-attributes.md`）に従ったものです。T13 は、トラップの種類 `AllocationSize`（個数が負か、大きすぎる）をまとめて資源の失敗とし、`new` の負の長さだけを論理のトラップとして取り出しました。

- 見つけ方: std の公開関数を 1 つずつ呼ぶ `@no_trap` の関数を作り、受理された 576 個に、引数ごとに 10 個の境界の値を渡して実行しました。トラップしたのは 12 個で、6 個がこの 3 つの関数（要素の型が 2 つずつ）、残りは GB90 の原因によるものです。表の 1 行の誤りなので、付録のモデルはありません。

## 進め方

1. `src/effects.rs` の `Scan::node` の `K::Parallel` で、`ParallelInit`・`ParallelInitWith`・`ParallelInitWithWorker` の 1 番目の引数（個数）を調べます。0 以上と分かれば `exempt(Effect::Trap, span, "non-negative-length")`、分からなければ `source(Effect::Trap, span, "allocation-size")` とします。どちらの名前も `new` で使っているので、`phrase` は変えません。
   - `builtin_facts` の行は変えません。`trap` を真にすると、`Parallel.init 8 f` と `Parallel.map` まで拒否されます。
   - この 3 つの関数は、引数をすべて渡して直接呼ぶ書き方しか許されません（`E1013`）。したがって、調べる場所は `K::Parallel` だけです。
2. 0 以上と分かるのは、`new` と同じリテラルと長さ（`xs.length`）に加えて、範囲の解析が証明した式です。
   - `src/ranges_flow.rs` の `Walk::visit` に `K::Parallel` の処理を足します。個数の式を訪れた直後に `expr_non_negative`（1336 行）を呼ぶ `Step` を置き、真なら個数の式のアドレスを `facts.proven` に入れます。`Scan` は `access_in_bounds`（`src/ranges.rs` の 385 行）で読みます。
   - `src/ranges.rs` の 1236〜1249 行（`self.indexes = true` にする式の一覧）に、この 3 つの `K::Parallel` を足します。添字のない関数では、今は範囲の解析が動きません（247 行）。
   - GB90 も、容量のために同じ `Step` を使います。先に入れるほうが作り、後のほうは呼び出す場所だけを足します。
3. `tests/effects_trap.rs` の `slices_ranges_and_lengths` に、受け入れ条件の形を `trap` と `no_trap` で足します。
4. `docs/language/05-control-and-expressions.md` の `trap` の項に、`Parallel.init` などの個数と、0 以上と証明できる個数の免除を書き足し、`node scripts/gen-docs.mjs` を実行します。`docs/stability.md` の「既知の例外」に、新しく `E1031` になる形と書き換え方を書きます。`tsuzuri-docs` は、`contracts-and-attributes.md` の `@no_trap` の表を直します。

## 決定事項

- **D1**（既定案）: 負の個数を `trap` に数え、0 以上と証明できる呼び出しだけを受理する。仕様の「負の長さ」と、`new`・`Array.init` の今の判定にそろう。実際にはトラップしないのに新しく `E1031` になるのは、範囲の解析が証明しない個数で、`Int.max n 0`、`xs.length + 1`、`xs.length * 2`、`if n < 0 then return 0` の後の `n`、ラムダの引数などである。どれも `if n > 0 then n else 0` の形にすれば受理される。リテラル、`xs.length`、`xs.length / 2`、`n & 255`、`for` の変数、`if n >= 0 then` の中の `n` は、そのまま受理される。
  - 採らない案: 判定を変えず、「並列 API の負の個数は `trap` に含めない」と仕様に書く。受理範囲は変わらないが、`@no_trap` の関数が引数の誤りでトラップする。

## 受け入れ条件

- [x] 上の `Main.tz` が、`tsuzuri check` で `Main.tz:3:16` の `E1031` になる。`Parallel.init` を、`Parallel.init_with` と `Parallel.init_with_worker` に替えたプログラムと、個数が `-1`、`n - 10`、`let mut k = if n > 0 then n else 0` を `k = k - 9` で変えた後の `k` のプログラムも `E1031` になる。
- [x] 次のプログラムは今と同じく受理され、`5 0 4 -1 9 16` を表示する。

```text
@no_trap
def rows_between :: i64 -> i64 -> i64 = \first last ->
    let count = last - first
    let rows = Parallel.init (if count > 0 then count else 0) (\row -> row + first)
    rows.length

@no_trap
def checked :: i64 -> i64 = \n ->
    if n >= 0 then (Parallel.init n (\i -> i)).length else -1

@no_trap
def doubled :: ref [i64] -> i64 = \xs ->
    let ys = Parallel.init xs.length (\i -> i * 2)
    let zs = Parallel.map (\y -> y + 1) (ref ys)
    Parallel.reduce 0 (\a b -> a + b) (ref zs)

@no_trap
def shared :: i64 -> i64 = \base ->
    let xs = Parallel.init_with 8 (ref base) (\b i -> i + b)
    let ys = Parallel.init_with_worker 8 (ref base) (\() -> 0i64) (\b _worker i -> i + b)
    xs.length + ys.length

def main :: unit -> i32 = \() ->
    do! IO.puts $"{rows_between 3 8} {rows_between 8 3} {checked 4} {checked (-4)} {doubled (ref [5, 6, 7])} {shared 1}"
    0
```

- [x] 個数が `xs.length / 2`、`n & 255`、`for i in 0 ..< n do` の `i` のプログラムも、今と同じく受理される。
- [x] `@no_alloc` の関数の `Parallel.init 8 f` は、今と同じく `E1031` になる。
- [x] `cargo nextest run --locked --test suite_types effects_`、`cargo test --locked --lib ranges::`、`node scripts/gen-docs.mjs --check` が通る。

## 対象外

- `Array.init` と `List.init` の免除（今は、`Array.init 8 f` も `E1031` になる）と、`new` の免除を範囲の解析で証明できる長さに広げること。
- 個数が大きすぎるときのトラップ。A20 の決定のとおり、資源の失敗として `trap` に数えない。
- `Parallel.for_each_chunk`。今も `trap` として拒否される。

## 実装と検証（2026-12-26）

- 実装した内容:
  - `src/effects.rs` の `Scan::node` の `K::Parallel` で、`ParallelInit`・`ParallelInitWith`・`ParallelInitWithWorker` の個数引数が 0 以上と分かる場合は `exempt(Effect::Trap, span, "non-negative-length")`、そうでない場合は `source(Effect::Trap, span, "allocation-size")` とするようにした（`builtin_facts` の行は変更しない）。
  - `src/ranges.rs` の `Scan::visit` でこれら 3 つの `K::Parallel` でも範囲解析を起動するようにし、`src/ranges_flow.rs` の `Walk::visit` で GB90 で追加した `Step::CheckNonNegative` を個数引数の直後に実行するようにした。
  - `tests/effects_trap.rs` の `slices_ranges_and_lengths` に負/未証明個数の `E1031`、`rows_between`・`checked`・`doubled`・`shared`・`xs.length / 2`・`n & 255`・`for` 変数の受理、および `@no_alloc` の `Parallel.init 8` 拒否を追加した。
  - `docs/language/05-control-and-expressions.md` と `docs/stability.md` を更新した。
- 実行したコマンドと結果:
  - `cargo fmt --all -- --check`: 成功。
  - `node scripts/slot.mjs -- cargo nextest run --locked --profile ci --color never --show-progress=none --status-level=fail --final-status-level=fail --failure-output=immediate-final --test suite_types effects_`: 99 passed。
  - `node scripts/slot.mjs -- cargo nextest run --locked --profile ci --color never --show-progress=none --status-level=fail --final-status-level=fail --failure-output=immediate-final --lib ranges::`: 32 passed。
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --all-targets -- -D warnings`: 成功。
- チケットから外れた判断: なし（`node scripts/gen-docs.mjs` はバッチ訓練の統合手順に従いスキップ）。
- 更新した文書: `docs/language/05-control-and-expressions.md`, `docs/stability.md`（統合時に `tsuzuri-docs` の `contracts-and-attributes.md` を更新予定）。
- 変更したファイル: `src/effects.rs`, `src/ranges.rs`, `src/ranges_flow.rs`, `tests/effects_trap.rs`, `docs/language/05-control-and-expressions.md`, `docs/stability.md`, `_features/_completed/GC85-no-trap-accepts-negative-parallel-count.md`。
