# GB26: `Routine.scope` に参照を持つレコード・タプル・`Tensor.View` を共有させると、関数値がなくても `E1013` で拒否される

| 項目 | 内容 |
| --- | --- |
| ID | GB26 |
| 分類 | 不具合（正しいプログラムの拒否。共有する値の検査の条件の誤り） |
| 優先度 | P3（拒否は安全側で、`Parallel.init_with` か、参照を 1 つずつ渡す書き方で避けられる。ただし、診断は存在しない「環境」を理由に挙げるので、直し方が分からない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 関連 | TZ11・NC15・F10 |
| 親 | [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 状態 | todo |
| 起票 | 2026-12-23（借用検査に小さいプログラムを与えて仕様と比べる調査で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない。再現を確かめた担当による試行は「進め方」1 に書いた） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。参照を持つ値の共有を受理する |
| 影響 | `Routine.scope` の型検査後の所有権検査。最適化レベルとターゲットによらず、`tsuzuri check` で拒否される |
| 主な影響ファイル | `src/ownership/checker_body.rs`（`E::Parallel` の分岐）, `tests/parallel_chunk_with.rs`, `tests/concurrency.rs`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
record Job {r s} { counts: ref {r} [i64], prices: ref {s} [i64] }

def main :: unit -> i32 = \() ->
    let counts = [1, 2, 3]
    let prices = [40, 50, 60]
    let job = Job { counts: ref counts, prices: ref prices }
    let r = Routine.scope (ref job) 3 (\j i -> j.counts[i] * j.prices[i])
    do! IO.puts $"{r[0]} {r[1]} {r[2]}"
    0
```

- 実際の結果:

```text
$ tsuzuri run Main.tz
./Main.tz:7:27: error[E1013]: Routine.scope can share only values with proven owned environments
  7 |     let r = Routine.scope (ref job) 3 (\j i -> j.counts[i] * j.prices[i])
    |                           ^
```

- 期待する結果と根拠: 受理され、`40 100 180` が出力されるはずです。7 行目を `Parallel.init_with 3 (ref job) (\j i -> j.counts[i] * j.prices[i])` に変えると受理され、`-O0`・`-O3`・`--backend fast` で `40 100 180` が出力されます。
  `docs/language/04-computation-and-concurrency.md` の「共有状態と Routine.scope」は、次のように書いています。`Job` は `Sync` で、関数値を持たないので、拒否する 2 つの理由のどちらにも当たりません。
  - 「`shared` は呼び出しの間だけ貸す借用なので、tzroutine の捕捉と違い、外の値を持ち込まずに共有できます。」
  - 「`shared` の型は `Sync` でなければならず、満たさない型は `E1013`（`tzroutines and threads can share only Sync values; ... is not Sync`）です。共有する関数値の環境が借用を保持するか、環境を所有値と証明できないとき（引数で受け取った未知の関数値など）は、`E1013`（`Routine.scope can share only values with proven owned environments`）です。」

  `tsuzuri-docs` の `Routine` のページ（`stdlib/sync` の `routine.md`）も、「`Sync` を満たす任意の値への共有借用 `ref 's` をコピーなしで全子タスクへ安全に渡せます」と書いています。

- 原因（行番号は HEAD `53d32133` のもの）: `src/ownership/checker_body.rs` の `E::Parallel` の分岐は、`Routine.scope` の共有する値を `referent.carries_loans(..)` で選び（11290 行）、`shares_borrowed_environment` で判定します。
  `carries_loans` は、関数値だけでなく、参照を持つすべての型で真になります。`shares_borrowed_environment`（464 行）は、値が借用を 1 つでも保持していれば真になるので、参照を持つ値はすべて拒否されます。
  すぐ下の `Parallel.init_with`・`Parallel.init_with_worker`・`Parallel.for_each_chunk_with` の分岐は、`referent.reaches_unproven_function(..)`（11306 行。定義は `src/check.rs` の 1134 行）で選び、関数値・借用した `dyn`・`ref mut` に届く型だけを判定します。NC15 がこの分岐を足したとき、`Routine.scope` の条件は変えませんでした。

- 同じ原因のほかの形: 要素数 3 の `xs = [1, 2, 3]` を使い、共有する値だけを変えた結果です。

| 共有する値 | `Routine.scope` | `Parallel.init_with` |
| --- | --- | --- |
| `ref xs`（配列そのもの） | 受理 | 受理 |
| `(ref xs, 2)` を束縛した変数 | `E1013` | 受理 |
| `[ref xs, ref xs]` を束縛した変数 | `E1013` | 受理 |
| `Maybe.Some (ref xs)` を束縛した変数 | `E1013` | 受理 |
| `Tensor.view (ref t)` を束縛した変数 | `E1013` | 受理 |
| 借用を捕捉したラムダを持つタプル | `E1013`（正しい） | `E1013`（正しい） |

- 見つけ方: 共有する値の種類と呼び出し方を変えたプログラムを `tsuzuri check` に渡し、結果を仕様と比べました。モデルの反例ではないので、付録はありません。

## 決定事項

- **D1**（既定案）: 参照を持つ値を受理する。仕様の文を変えずに済み、`Routine.scope` は、すべての子と、子が起動した tzroutine が終わってから戻るので、呼び出しのときに有効な借用は、子の実行中も有効である。
  代案は、拒否を残し、「共有状態と Routine.scope」と `routine.md` に制限を書き、診断を「参照を持つ値は共有できない」に変える。`tests/parallel_chunk_with.rs` の 193〜194 行のコメントは「keeping `Routine.scope` strict on `Tensor.View`」と書いており、今の拒否は意図して残されたものである。承認で既定案に決まったので、この代案は採らない。

## 進め方

1. D1 の既定案では、`E::Parallel` の `scope && index == 0` の分岐の `carries_loans` を `reaches_unproven_function` に変えます。`shares_borrowed_environment` と診断の文は変えません。直前のコメントも、`*_with` の分岐に合わせて「関数値の環境だけを証明する」に直します。
   再現を確かめた担当がこの変更をソースの複製に当てると、参照 2 つのレコード・参照を持つタプル・`Tensor.View` の 3 つが受理され、実行結果は `Parallel.init_with` と同じでした。リポジトリのテストで分かっている失敗は、次の手順のものだけです（テスト全体は実行していません）。
2. テストを直します。
   - `tests/parallel_chunk_with.rs` の `rejects_aliasing_borrowed_closures_unsync_impure_and_partial_application` にある、`Tensor.View` を `Routine.scope` へ渡す拒否の項目（237〜243 行）を、受理の項目に変える。
   - `tests/concurrency.rs` に、上の表の受理される 5 つの形と、再現プログラムを足す。
   - 同じファイルに、参照を持つ値を受理した後も拒否される形を足す。子の結果として参照を返す形と、子の中の `tzroutine { }` が参照を捕捉する形（どちらも、今は `values that move to another tzroutine or thread must be owned` の `E1013`）。
3. `docs/architecture/03-frontend-and-types.md` の `shares_borrowed_environment` の説明に、`Routine.scope` と `*_with` は関数値に届く型だけを判定すると書き、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

## 受け入れ条件

- [ ] `Main.tz` が `tsuzuri run` の `-O0` と `-O3` で `40 100 180` を出力する。
- [ ] 表の `(ref xs, 2)`・`[ref xs, ref xs]`・`Maybe.Some (ref xs)`・`Tensor.view (ref t)` の 4 つを `Routine.scope` で共有するプログラムが、`tsuzuri check` で受理される。
- [ ] 次のプログラムは、今と同じ文の `E1013`（5 行目）で拒否される。

```text
def main :: unit -> i32 = \() ->
    let xs = [1, 2, 3]
    let ys = ref xs
    let f = \(i: i64) -> ys[i]
    let r = Routine.scope (ref f) 3 (\g i -> (deref g) i)
    do! IO.puts (Array.sum (ref r))
    0
```

- [ ] `(ref xs, 2)` を共有した子が、参照を結果として返す形と、`tzroutine { }` に捕捉する形は、どちらも `E1013` で拒否される。
- [ ] `cargo nextest run --locked --test suite_concurrency` が通る（`a_shared_temporary_must_hold_no_borrow_just_as_a_named_value_must_not` の期待値は変えない）。

## 対象外

- `Parallel.map_ref` などの入力配列の要素。要素の型に `Send` が必要なので、参照の要素は別の規則で拒否される。
