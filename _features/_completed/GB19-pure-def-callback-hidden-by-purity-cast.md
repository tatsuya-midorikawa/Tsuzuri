# GB19: `pure def` の名前をコールバックに渡すと、GPU の操作が `E1018`、リージョン量化の引数が `E1013` で拒否され、小さい `Parallel.*` の逐次の経路も使われない

| 項目 | 内容 |
| --- | --- |
| ID | GB19 |
| 分類 | 不具合（正しいプログラムの拒否、報告の誤り、最適化の漏れ。型の `pure` だけを変える `Cast` の見落とし） |
| 優先度 | P2（`def` なら受理される関数の名前が、`pure` を付けただけで拒否される。`Array.init` の形（下の `plain`）を除き、ラムダで包むと避けられる。誤った値は出ない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW19](../../_perfs/_completed/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 関連 | A19・A12・F09・F15・PR42・PR71 |
| 親 | [PW19](../../_perfs/_completed/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの反例を調べる途中で、`def` と `pure def` だけが違うプログラムの出力を比べて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様が使えると書いているコールバックを受理する修正で、言語の意味も文書の約束も変えない） |
| 影響 | `Gpu.init`・`map`・`map2`・`reduce` と `_relaxed` の 4 個、リージョン量化の引数を持つ関数の呼び出し、`Array.init` などに `pure def` の名前を渡す関数の借用の検査、native の `Parallel.init`・`map`・`map_ref`・`reduce`、`-O3` で `new` の配列の生成と集計を 1 つのループにする融合、`tsuzuri check --report parallel` |
| 主な影響ファイル | `src/check.rs`（`impl TypedExpr`）, `src/gpu.rs`（`validate_calls`）, `src/gpu_devices.rs`（`device_call`）, `src/ownership.rs`（`unsatisfied`）, `src/ownership/call_facts.rs`（`value_may_carry_loans` など 8 つの関数）, `src/ownership/checker_body.rs`, `src/parallel_report.rs`（`unwrapped`、`reads_by_reference`）, `src/llvm_parallel.rs`（`unwrapped_parallel_callback`）, `src/fusion_law.rs`（`instantiate_index_fn`）, `src/closures.rs`, `src/const_rules.rs`, `src/const_machine.rs`, `tests/gpu.rs`, `tests/borrowed_records.rs`, `tests/parallel_report.rs`, `tests/parallel.rs`, `tests/fusion_law.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def square :: i32 -> i32 = \x -> x * x

pure def cube :: i32 -> i32 = \x -> x * x * x

def main :: unit -> i32 = \() ->
    match Gpu.request Gpu.CpuReference with
    | Result.Error _ -> 2
    | Result.Ok device ->
        let squares = Gpu.to_array (Gpu.init (ref device) 5 square)
        let cubes = Gpu.to_array (Gpu.init (ref device) 5 cube)
        do! IO.puts $"{squares[4]} {cubes[4]}"
        0
```

- 実際の結果: `square` は受理され、`cube` だけが拒否されます。`-O0`・`-O3`・`--backend fast` でも同じです。

```text
$ tsuzuri run Main.tz
./Main.tz:10:59: error[E1018]: GPU operations require a known function or capture-free lambda
```

- 期待する結果と根拠: `16 64` と出力するはずです。`cube` の前の `pure` を消すか、`cube` を `(\x -> cube x)` に書き換えると、4 つの経路のどれでもそうなります。`docs/language/05-control-and-expressions.md` の「GPU Kernel（実験的）」は「コールバック関数は、既知の静的関数または環境キャプチャを持たない純粋な無名ラムダ式に限定され」、`docs/language/01-overview-and-declarations.md` の「純粋関数（`pure def`）」は「純粋な値を通常の関数型へ弱めることはできます」と書いています。

- 同じ原因のほかの形: どれも、`def` の名前を渡すと期待どおりになります。`plain` の形以外は、関数を呼ぶラムダを渡しても期待どおりになります。

| `pure def` の名前を渡す場所 | 実際の結果 | 期待する結果 |
| --- | --- | --- |
| `Gpu.init`・`map`・`map2`・`reduce` と、それぞれの `_relaxed` | `E1018` | 受理 |
| リージョン量化の引数。下の `apply same (ref text)` と、先頭の引数を部分適用した `apply (pick 1) (ref text)` | `E1013` | 受理 |
| `Array.init` などに `pure def` の名前を渡す関数を、借用を渡して呼び、そのあと借りた値を移動する。下の `plain` | `E1014` | 受理 |
| `Parallel.init`・`map`・`map_ref`・`reduce`（native） | 512 要素以下を呼び出し元で逐次に実行する経路（PR42）がなく、毎回スケジューラを通る | 逐次の経路がある |
| `tsuzuri check --report parallel` の、同じ 4 つの関数の行 | `callback is not pure (parallel_safe: false): the callback is or captures a function value that is not known (effect: unknown_call)` | `callback is pure (parallel_safe: true)` |
| 同じ報告の、`ref` の引数を取る関数を `Array.map` に渡した行 | `Parallel.map_ref` の提案が出ない | 提案が出る |
| `-O3` で、`new` の初期化の関数（下の `total`。リストの `new` と `List.sum` でも同じ） | 配列を確保する | 確保せずに 1 つのループになる |

```text
def apply {r} :: ({s} ref {s} string -> ref {s} string) -> ref {r} string -> ref {r} string = \f text -> f text

pure def same {s} :: ref {s} string -> ref {s} string = \text -> text

def main :: unit -> i32 = \() ->
    let text = "abc"
    let kept = apply same (ref text)
    do! IO.puts $"{kept.length}"
    0
```

次のプログラムは `3 5` と出力するはずですが、`let moved = text` の `text` が `E1014`（access conflicts with a live borrow）で拒否されます。`plain` の結果は `text` の借用を持ちません。`cube` の `pure` を消すと受理されます。

```text
pure def cube :: i64 -> i64 = \x -> x * x * x

def plain :: ref string -> own (unit -> i64) -> (unit -> i64) = \text g ->
    let _n = text.length + (Array.init 2 cube).length
    g

def main :: unit -> i32 = \() ->
    let text = "abc"
    let g = plain (ref text) (\() -> 5i64)
    let moved = text
    do! IO.puts $"{moved.length} {g ()}"
    0
```

リージョン量化の引数は、`docs/language/03-types-and-memory.md` の「名前付き Region」が「実引数として渡すことが可能な関数は、名前付きリージョン契約が量化型を完全に満たす名前付き関数（先頭の引数を部分適用したものを含む）」と書いています。
`parallel_safe` は、`docs/language/07-diagnostics.md` の「診断」が「純粋と示せるか」を表すと書いています。今の報告は、`Array.map cube xs` の行で「the callback is pure」として `Parallel.map` への書き換えを提案し、書き換えた `Parallel.map cube xs` の行では「not pure」と答えます。

次のプログラムの `main` を `-O3` で 5 回ずつ実行すると、`pure def` では 0.75〜2.34 秒、`pure` を消すと 0.01〜0.27 秒でした（ほかのプロセスも動いている計算機での測定）。`Char.upper` など、標準ライブラリの `pure def` の名前を渡しても同じなので、利用者が `pure` を書かないプログラムでも起きます。

```text
pure def cell :: i64 -> i64 = \i -> i * i + 7

export def total :: i64 -> i64 = \n -> Array.sum (new [i64] (n, cell))

def main :: unit -> i32 = \() ->
    let mut sum = 0i64
    for round in 0i64 ..< 20000 do
        let ys = Parallel.map cell [round, 1, 2, 3, 4, 5, 6, 7]
        sum = sum + ys[0] + ys[7]
    do! IO.puts $"{sum}"
    0
```

- 原因（行番号は HEAD `53d32133` のもの）:

`src/check/checker_expr.rs` の 871〜880 行は、通常の関数型が期待される場所に純粋な関数値が来ると、値を `TypedExprKind::Cast` で包み、型の `pure` の印を外します。呼ばれる関数は変わりません。
渡された値がどの関数かを調べる次の処理は、値のいちばん外側が `Function` か `Closure` のときだけを扱い、この `Cast` の中を見ません。

| 処理 | `Cast` に当たったときの動作 |
| --- | --- |
| `src/gpu.rs` の `validate_calls`（182〜192 行） | `E1018` |
| `src/gpu_devices.rs` の `device_call`（366〜372 行の `callback_of`） | デバイスのカーネルの番号を付けない（今は `E1018` が先に出るので、ここまで来ない） |
| `src/ownership.rs` の `unsatisfied`（2882〜2938 行） | `E1013` |
| `src/ownership/call_facts.rs` の `value_may_carry_loans`（3680 行） | 名前の付いた関数を「借用を持たない」とする規則から外れ、関数型の値として「借用を持つかもしれない」と答える（`plain` の `E1014`） |
| 同じファイルの `known_arity`（877 行）・`sink_flags`（2031 行）・`drop_environments`（2618 行）・`shown_arity`（2774 行）・`builtin_partial_applications`（2814 行）・`named_locals`（3073 行）・`known_functions`（4954 行）と、`src/ownership/checker_body.rs` の 6192 行 | 名前の付いた関数を特別に扱う規則から外れる（これらだけが原因の拒否は見つかっていない） |
| `src/parallel_report.rs` の `unwrapped`（346 行）と `reads_by_reference`（325 行） | `purity` の最後のアーム（578 行）が `unknown_call` を返す。提案を出さない |
| `src/llvm_parallel.rs` の `unwrapped_parallel_callback`（64 行） | `parallel_callback_is_pure` の最後のアーム（507 行）が `false` を返す |
| `src/fusion_law.rs` の `instantiate_index_fn`（1312〜1376 行） | `None` を返し、融合しない |

`src/domain_rules.rs`（121〜126 行）・`src/pure_rules.rs`（416 行）・`src/call_specialization.rs` の `transparent_calls`（441〜450 行）・`src/llvm_concurrency.rs`（949 行）は、同じ `Cast` の中を見ています。

- 見つけ方: `def` と `pure def` だけが違う 2 つのプログラムを、GPU の 8 個の操作、`Parallel` の 4 個の関数、リージョン量化の引数、`Array`・`List`・`Vec`・`FixedArray`・`Seq`・`Maybe` などにコールバックを渡す 27 個の関数で比べました（診断、報告、`-O0` と `-O3` の LLVM IR）。違いは、`plain` を除く上の表の形だけにありました。`plain` は、借用の事実を計算する処理を読んで作りました。モデルは関わらないので、付録はありません。

## 進め方

1. 関数型の `Cast` だけを外す関数を、`src/check.rs` の `impl TypedExpr` に 1 つ置き、上の表の処理で、値の種類を調べる前に使います。規則は、`src/closures.rs`（979 行）と `src/const_rules.rs`（335 行）にある `peel_callable_cast` と同じ「`Cast` の中の値の型が関数型である間、中へ進む」です。同じ内容の 2 つの `peel_callable_cast` は消して、この関数に置き換えます。
   - 数値の `as` も同じ `TypedExprKind::Cast` なので、中の値の型の条件（`function_purity().is_some()`）を必ず残します。
   - `src/gpu.rs` と `src/gpu_devices.rs` は一緒に直します。`src/gpu.rs` だけを直すと、カーネルの番号がない呼び出しになり、`Gpu.Auto` では常に CPU で動き、`Gpu.WebGpu`・`Gpu.Vulkan` では実行時にトラップします【推定: `src/llvm_gpu.rs` の番号の検査を読んだ結果】。
   - `src/parallel_report.rs` と `src/llvm_parallel.rs` は、借用と読み取りコールバックのアダプターを外すループに、`Cast` を外す手順を足します。
   - `src/ownership/call_facts.rs` と `src/ownership/checker_body.rs` では、`match` や `matches!` で値の種類を見る式だけを `Cast` の中へ進めます。型を使うところ（`carries_loans` など）は、今と同じ外側の値の型を使います。
   - `unsatisfied` が受理する条件は変えません。`Cast` を外した関数が契約を満たすかは、今と同じ `named_satisfies` などが検査します。
2. `checker_expr.rs` で `Cast` を作らずに式の型だけを書き換える案は採りません。純粋な関数型のローカル変数を読む式の型が、変数の型と食い違い、`src/pure_rules.rs` が「値の型が純粋なら、呼び出しも純粋」と判断できなくなります。
3. 回帰テストを足します。入れるプログラムと確かめる値は、受け入れ条件のとおりです。
   - `tests/gpu.rs`: 8 個の操作と、`DEVICE_PROGRAM` の `def mix`・`def poly` を `pure def` に変えたもの。
   - `tests/borrowed_records.rs`: `APPLY` の `trim`・`pick_second` を `pure def` に変えたものと、`plain`。
   - `tests/parallel_report.rs`: `Parallel` の 4 つの関数と、`pure def rows :: ref [i64] -> i64` を渡す `Array.map` の提案。
   - `tests/parallel.rs`（`pr42_ssa_reduce_and_inline_cutoff_boundaries_and_impure_scheduler`）: `pure def` の名前と、`let f: pure (i64 -> i64) = …` の `f` を渡す関数の IR に、`512` との比較がある。
   - `tests/fusion_law.rs`: `total`。

## 受け入れ条件

- [x] `Main.tz` を `tsuzuri run` の既定・`-O0`・`-O3`・`--backend fast` で実行すると `16 64` と出力し、終了コード 0 で終わる。`apply same (ref text)` のプログラムは `3`、`plain` のプログラムは `3 5` と出力する。
- [x] `Gpu.init`・`map`・`map2`・`reduce` と `_relaxed` の 4 個に `pure def` の名前を渡すプログラムと、`pure def pick {s} :: i64 -> ref {s} string -> ref {s} string` を部分適用した `apply (pick 1) (ref text)` が、`tsuzuri check` で受理される。
- [x] `DEVICE_PROGRAM` の 2 つの `def` を `pure def` に変えても、`module.gpu.kernels` が変わらない。
- [x] `pure def` の名前を渡す `Parallel.init`・`map`・`map_ref`・`reduce` の行が、`tsuzuri check --report parallel` で `parallel_safe: true` になり、`-O0` と `-O3` の LLVM IR に `icmp ule i64 …, 512` が 1 つずつある。`ref` の引数を取る `pure def` を渡す `Array.map` の行に、`Parallel.map_ref` の提案が出る。
- [x] `-O3` の LLVM IR で、`@tz.fn.Main.total` に `@tz.alloc` の呼び出しがない。
- [x] 正しい拒否が残る。`f: pure (i32 -> i32)` の引数を渡す `Gpu.init (ref device) 5 f` は `E1018`、2 つ目の引数の借用を返す `pure def` を、1 つ目の借用を返す量化型の引数に渡すと、`def` のときと同じ「this function does not keep the region-quantified parameter type」で始まる `E1013` になる。
- [x] `cargo nextest run --locked` の `--test suite_codegen gpu::`、`--test suite_ownership`、`--test suite_concurrency parallel`、`--test suite_stdlib fusion_law::`、`--test suite_numeric` が通る。

## 対象外

- `plain` の `cube` の代わりにラムダを渡すと、`pure` によらず `E1014` になる動作。原因は `Cast` ではなく、直した後も変わらない。
- 引数やローカル変数の関数値を、`--report parallel` が純粋としない動作。`docs/language/07-diagnostics.md` が「局所の関数値は純粋としない」と決めている。
- 仕様と `tsuzuri-docs` の変更。直した後の動作は、今の文書のとおりになる。

## 実装と検証（2026-12-26）

- 実装:
  - `src/check.rs`: `TypedExpr::peel_callable_cast` を追加（`Cast` の内側の型が関数型 `function_purity().is_some()` の間だけ外す）。
  - `src/closures.rs`, `src/const_rules.rs`, `src/const_machine.rs`: 重複していた `peel_callable_cast` を削除し、`TypedExpr::peel_callable_cast` に統一。
  - `src/gpu.rs`, `src/gpu_devices.rs`, `src/ownership.rs`（`unsatisfied`）, `src/ownership/call_facts.rs`（`known_arity`・`sink_flags`・`drop_environments`・`shown_arity`・`builtin_partial_applications`・`named_locals`・`value_may_carry_loans`・`known_functions`）, `src/ownership/checker_body.rs`（6893 行付近）, `src/fusion_law.rs`（`instantiate_index_fn`）: 式の種類を見る箇所だけを `peel_callable_cast()` で剥がすように変更（型を使う箇所は外側の型のまま保持）。
  - `src/parallel_report.rs`（`reads_by_reference`・`adapter`・`unwrapped`）および `src/llvm_parallel.rs`（`unwrapped_parallel_callback`）: 借用・アダプター解除ループ内で `peel_callable_cast()` を適用。
  - `src/check/checker_expr.rs`（`check_call_tail` の `early_hint`）: 部分適用された `pure def pick` を通常の関数型引数に渡す際、`finish_expression_with_soft` より先に `self.same(&result, hint, ...)` が `pure -> impure` の暗黙緩和を `E1003` で拒否していたため、`early_hint` の照合でも `actual` の複製を同様に緩和して照合し、`finish_expression_with_soft` で従来どおり `Cast` を包むようにした。
  - テスト追加: `tests/gpu.rs`, `tests/borrowed_records.rs`, `tests/parallel_report.rs`, `tests/parallel.rs`, `tests/fusion_law.rs`。
- 検証:
  - `cargo fmt --all -- --check`: 通過
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --all-targets -- -D warnings`: 通過（警告 0 件）
  - `suite_codegen -E 'test(gpu::)'`: `22 passed`（既存 21 + `gb19_pure_def_callbacks_keep_gpu_kernels_and_reject_unknown_values`）
  - `suite_ownership`: `518 passed`（`early_hint` 修正前）+ 修正後に `gb19_pure_def_region_quantified_and_plain_borrow`・`region_quantified`（3）・`pure`（5）通過
  - `suite_concurrency -E 'test(parallel)'`: `33 passed` + 修正後の `pr42_ssa_reduce_and_inline_cutoff_boundaries_and_impure_scheduler`（`pure_init_i64`・`pure_map_i64`・`pure_map_ref_i64`・`pure_reduce_i64`・`pure_local_map_i64` の `icmp ule i64 …, 512` 確認を含む）通過
  - `suite_stdlib -E 'test(fusion_law::)'`: `21 passed`（`gb19_pure_def_initializer_fuses_without_alloc` を含む）
  - `suite_numeric`: `231 passed, 0 skipped`
  - `target/debug/tsuzuri run`: `gpu`（既定・`-O0`・`-O3`・`-O0 --backend fast`）は `16 64`、`region`（既定・`-O0`・`-O3`）は `3`、`plain`（既定・`-O0`・`-O3`）は `3 5`。
- `tsuzuri-docs` 同期対象: なし（既存文書どおりの動作）。
- 変更ファイル: `src/check.rs`, `src/check/checker_expr.rs`, `src/closures.rs`, `src/const_rules.rs`, `src/const_machine.rs`, `src/gpu.rs`, `src/gpu_devices.rs`, `src/ownership.rs`, `src/ownership/call_facts.rs`, `src/ownership/checker_body.rs`, `src/parallel_report.rs`, `src/llvm_parallel.rs`, `src/fusion_law.rs`, `tests/gpu.rs`, `tests/borrowed_records.rs`, `tests/parallel_report.rs`, `tests/parallel.rs`, `tests/fusion_law.rs`, `_features/_completed/GB19-pure-def-callback-hidden-by-purity-cast.md`。
