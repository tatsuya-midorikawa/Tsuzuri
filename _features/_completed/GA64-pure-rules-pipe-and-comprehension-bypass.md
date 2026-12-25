# GA64: `pure_rules.rs` がパイプ演算子 `|>`・`NewArray`・`NewList` の呼び出し先を検査せず、`pure def`・`pure` 関数値・`Domain.run`・`Parallel.*` の純粋性検査を迂回できる

| 項目 | 内容 |
| --- | --- |
| ID | GA64 |
| 分類 | 不具合（純粋性・障害ドメイン隔離・並列コールバック純粋性判定の静的検査バイパス） |
| 優先度 | P1（言語の安全性保証である `A19`・`B10`・`F15`・`PR42` の純粋性判定を容易に迂回できる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) |
| 関連 | [A19](A19-pure-functions.md)（`pure def`）, [B10](B10-trap-backtrace-and-domains.md)（`Domain.run`）, [F15](F15-sequential-equivalent-data-parallel.md)（`pure def` 内 `Parallel.*`・`--report parallel`）, [PR42](../../_perfs/_completed/PR42-parallel-reduce-ssa-accumulator-and-inline-sequential-cutoff.md)（純粋コールバック限定 `<= 512` 逐次カットオフ） |
| 親 | [PW14](../../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証 `D7_D8_TypesAndPurity.lean`・`D7_D8_TypesAndPurity.fst` で発見し、HEAD `bcec3845` のコンパイラで全 8 パターンを実証済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（`A19`・`B10`・`F15`・`PR42` の純粋性・隔離契約の検査漏れを塞ぐ不具合修正。通常の `def` 内での不純 `Parallel.map` や正当な純粋コードへの影響はなく、不純な呼び出しを迂回していたプログラムのみが仕様どおり扱われる） |
| 影響 | `pure def`、`pure (A -> B)` 関数値、`Domain.run`（`src/domain_rules.rs:171-173`）、`pure def` 内の `Parallel.*`、および `Parallel.*` の純粋コールバック判定（`PR42` 逐次カットオフ・`check --report parallel`）で `|>`・`new [T](n, f)`・`new [|T|](n, f)` を使用するプログラム |
| 主な影響ファイル | `src/pure_rules.rs`（`Scanner::scan_body`）, `tests/pure_functions.rs`, `tests/domain.rs`, `tests/parallel.rs` |
| 再現 | 「現状」を参照 |

## 現状

`src/pure_rules.rs` の `Scanner::scan_body`（`:589-888`）は、`TypedExprKind::Call` だけを関数呼び出しとして扱い、以下の 3 つの式形式を `:821`・`:838-839` の無視リスト（`=> None`）に落としています:

- `TypedExprKind::Binary(BinaryOp::Pipe, lhs, rhs)`（`:821` の `K::Binary(..) => None`）
- `TypedExprKind::NewArray(count, initializer)`（`:838` の `K::NewArray(..) => None`）
- `TypedExprKind::NewList(count, initializer)`（`:839` の `K::NewList(..) => None`）

`K::Function(_) | K::Closure(..)` 自体はコールグラフ辺を記録しないため、パイプ右辺や配列・リスト初期化子に不純な関数（`Debug.print`・`IO`・`extern`・`Atomic` 等を呼ぶ関数・ラムダ・レコードフィールド関数値）を渡しても `E1029`（または `Domain.run` の `E1038` `domain_body_not_pure`）が一切報告されません（なお `FixedArray.init` は `Builtin` 呼び出し経路を通るため現行でも正しく `E1029` で拒否されます）。

Lean 4（`D7_D8_TypesAndPurity.lean::ga64_purity_isolation_bypasses`）および F*（`D7_D8_TypesAndPurity.fst::ga64_purity_isolation_bypasses`）で 3 経路すべての反例を構成し、HEAD `bcec3845` のコンパイラで以下 8 ケースすべてが診断 0 件でコンパイルされ、各定義を呼び出す行を加えて実行すると `-O0`・`-O3` のどちらでも副作用（`Debug.print`）が走ることを確認しました:

```text
def impure_fn :: i64 -> i64
fn impure_fn x = { Debug.print $"IMPURE({x})"; x + 1 }

record FnBox { f: i64 -> i64 }

// 1. pure def + |>（名前付き関数 / ラムダ / レコードフィールド関数値）
pure def bypass_pipe_fn :: i64 -> i64 = \x -> x |> impure_fn
pure def bypass_pipe_lam :: i64 -> i64 = \x -> x |> (\y -> impure_fn y)
pure def bypass_pipe_box :: i64 -> i64 = \x -> { let box = FnBox { f: impure_fn }; x |> box.f }

// 2. pure def + NewArray / NewList
pure def bypass_new_array :: i64 -> [i64] = \n -> new [i64](n, \i -> impure_fn i)
pure def bypass_new_list :: i64 -> [|i64|] = \n -> new [|i64|](n, impure_fn)

// 3. pure 関数値の生成
pure def bypass_pure_val :: unit -> pure (i64 -> i64) = \_ -> \x -> x |> impure_fn

// 4. Domain.run 障害ドメイン隔離・pure def 内の Parallel.map 純粋性
def bypass_domain :: i64 -> Result<i64, Domain.Failure> = \x -> Domain.run (\() -> x |> impure_fn)
pure def bypass_pure_parallel :: [i64] -> [i64] = \xs -> Parallel.map (\x -> x |> impure_fn) xs
```

（なお、通常の `def` における `Parallel.map` は仕様上もテスト上も不純コールバックを許容しますが、`pure_rules.rs` が誤って純粋と判定すると `pure def` 内 `Parallel.map` の `E1029` 拒否、`PR42` の純粋コールバック限定 `<= 512` 逐次カットオフ除外、および `check --report parallel` の純粋性分類がすべて破綻します。）

## 進め方

1. **`Scanner::scan_body`（`src/pure_rules.rs:589-888`）への 3 形式の追加**:
   - `TypedExprKind::Binary(BinaryOp::Pipe, lhs, rhs)`: `TypedExprKind::Call(rhs, [lhs])` と同一の呼び出し検査（直接名前付き関数・組込み・クロージャ・動的関数値・型クラスメソッド・`pure` 関数値型チェック）を適用する。
   - `TypedExprKind::NewArray(count, initializer)` および `TypedExprKind::NewList(count, initializer)`: `count` を通常走査したうえで、`initializer` の呼び出し先を `Call` と同様に検査する（直接ラムダ・関数参照・関数値型が `pure` であることの要求）。`FixedArray.init`（既存の `E1029` 経路）と同じ規則にそろえる。
2. **他の `TypedExprKind` の暗黙呼び出し箇所の総点検**:
   - `src/pure_rules.rs` の `:805-860` の `=> None` に、コールバックを実行する他の構文ノード（`ListTail`・演算子ディスパッチ・`RecordUpdate`・`Interpolated` 等）や `src/effects.rs` との差分がないかを照合する。
3. **回帰テストの追加**:
   - `tests/pure_functions.rs`: `|>`（関数・ラムダ・関数値・レコードフィールド）・`new [T](n, ...)`・`new [|T|](n, ...)` での不純呼び出しが `E1029` で拒否され、純粋な関数・ラムダは受理されることを検証する。
   - `tests/domain.rs`・`tests/parallel.rs`: `Domain.run`（`E1038`）および `pure def` 内 `Parallel.map`（`E1029`）での上記 3 形式による不純呼び出しが拒否されること、あわせて通常の `def` 内 `Parallel.map` では不純コールバックを引き続き受理しつつ `PR42` の逐次カットオフ（`<= 512`）を出さないことを検証する。

## 受け入れ条件

- [x] 上記再現の 8 ケースすべてがコンパイル時に純粋性／隔離エラー（`E1029`・`E1038`）で拒否される。
- [x] 純粋な関数・ラムダ・`pure (A -> B)` 値を `|>`・`new [T](n, ...)`・`new [|T|](n, ...)` に渡す正当なコードは引き続き受理される。
- [x] 通常の `def` 内の `Parallel.map` に `|>` 等経由の不純コールバックを渡した場合は引き続き受理されつつ、純粋と誤分類されない（`PR42` 逐次カットオフが生成されない）。
- [x] `src/pure_rules.rs` と `src/effects.rs` の間で呼び出し表現の網羅漏れがない（`K::StructuralCompare`・`K::StructuralHash`・`K::StructuralDisplay`・`K::Interpolated` は GC78 で続けて修正）。
- [x] 既存の `tests/pure_functions.rs`・`tests/domain.rs`・`tests/parallel.rs` がすべて通過する（T1 実行済み。ワークスペース全体 T2 は統合 Phase 2 で実行）。

## 対象外

- `@no_alloc` / `@no_trap` などの効果属性検査（`src/effects.rs` は `Pipe`・`NewArray` を既に正しく `E1031` で拒否することを確認済み）。

## 追加の調査結果（2026-12-23）

HEAD `53d32133` のコンパイラ（`2026.12.22+stable.1`、macOS arm64）で確かめました。修正は、ソースの複製に当てて試しました。

### 「進め方」1 を文字どおりに実装すると、正しいプログラムを拒否する

次のプログラムは純粋で、今は受理され、`10 [1, 4, 9] 18 [0, 2, 4] 4 16` を出力します。

```text
record Ops { run: i64 -> i64 }

def square :: i64 -> i64 = \x -> x * x
def half :: i64 -> i64 = \x -> x / 2
def scale :: i64 -> i64 -> i64 = \k x -> k * x

pure def partial :: i64 -> i64 = \n -> n |> scale 2
pure def mapped :: ref [i64] -> [i64] = \xs -> xs |> Array.map square
pure def composed :: i64 -> i64 = \n -> n |> (square >> half)
pure def filled :: i64 -> [i64] = \n -> new [i64] (n, scale 2)
pure def chosen :: i64 -> i64 = \n -> n |> (match n with | 0 -> square | _ -> half)
pure def field :: i64 -> i64 = \n -> { let ops = Ops { run: square }; n |> ops.run }

def main :: unit -> i32 = \() ->
    let xs = [|1, 2, 3|] |> List.to_array
    do! IO.puts $"{partial 5} {mapped (ref xs)} {composed 6} {filled 3} {chosen 9} {field 4}"
    0
```

`pure def` を 1 つずつ残した 6 つのプログラムで、3 段階の修正を比べました。`E1029` は、どれも `it cannot be proven pure` です。

| 修正 | `partial`・`mapped` | `composed`・`filled`・`chosen` | `field` |
| --- | --- | --- | --- |
| (a) `lhs \|> rhs` を `Call(rhs, [lhs])`、`new` の関数を引数 1 つの呼び出しとして調べる | `E1029` | `E1029` | `E1029` |
| (b) (a) に加え、`rhs` が引数の足りない `Call(f, 先の引数)` なら `Call(f, 先の引数 ++ [lhs])` として調べる | 受理 | `E1029` | `E1029` |
| (c) (b) に加え、`closed_callable`（`src/pure_rules.rs:335`）で、部分適用の `K::Call`、`K::Block` の束縛、`K::Match` の各アームをたどる | 受理 | 受理 | `E1029` |

- (a) では、`xs |> Array.map square` という普通のパイプラインも書けなくなります。(c) を勧めます。
- `closed_callable` は直接の呼び出しと `Array.init` も使うので、(c) の後は、今 `E1029` になる `let h = scale 2` の後の `h n`、`(square >> half) n`、`Array.init n (scale 2)` も受理されます。
- (c) で、呼ばれる関数の書き方 24 種類を、直接の呼び出し・`|>`・`new [T] (n, f)` に渡しました。副作用のある関数は、72 個すべてが拒否されます。
- 純粋でも (c) で拒否されるのは、フィールド、配列の要素、タプルから取り出した関数、`let mut` の変数、本体で計算してから関数を返す関数の結果（`n |> make 3`）、`let h = square >> half` の後の `h`、その場で引数を渡したラムダ（`n |> (\k -> \x -> k * x) 3`）です。直接の呼び出しは、今も同じ結果です。`field` は、フィールドの型を `pure (i64 -> i64)` に、`square` を `pure def` にすれば受理されます。
- つまり、今受理される純粋なプログラムの一部が `E1029` になります。「承認」の行の「正当な純粋コードへの影響はなく」は成り立たないので、`docs/stability.md` の「既知の例外」に、上の形と書き換え方を書いてください。

### テストに足す形

次の `pure def` も、今は受理されて `Debug.print` を実行します。(c) では、すべて `E1029` です。`note` は `Debug.print` を呼ぶ通常の関数です。

- `"text" |> Debug.print`（組み込み関数）
- `m |?> note`
- `n |> Act.act`（`Act<i64>` のインスタンスが `note` を呼ぶ）
- `note |> apply`（`apply` は、受け取った関数を呼ぶ通常の関数。左辺の関数値も調べる必要がある）

反対に、`IO.pure 1 |> IO.map (\value -> { Debug.print (ref value); () })` は、`IO` を組み立てるだけなので、`pure def` で受理されるのが正しい形です。(c) でも受理されます。

### `Domain.run` では、異常終了する

```text
// tzroutine を起動してから、範囲外の要素を読んでトラップする
def audit_row :: i64 -> i64 = \row ->
    let cells = Array.init 512 (\i -> i * row)
    tzroutine {
        do! IO.puts (str cells.length)
    }
    cells[row + 512]

def main :: unit -> i32 = \() ->
    match Domain.run (\() -> 3i64 |> audit_row) with
    | Ok value -> do! IO.puts $"ok {value}"
    | Error failure -> do! IO.puts $"contained: {failure.message}"
    Time.sleep (50 * Time.millisecond())
    0
```

このプログラムは、`contained: index out of bounds at ./Main.tz:7:5` を出力した後、実行ファイルが SIGABRT（終了コード 134）で終わります。隔離したはずの失敗が、プログラム全体を止めます。`audit_row 3i64` と書けば、今も `E1038` です。

### 「進め方」2 の照合の結果

`K::Interpolated`・`K::StructuralCompare`・`K::StructuralHash`・`K::StructuralDisplay` も、要素のインスタンスを呼ぶのに調べられていません。再現と修正は GC78 にあります。(c) の複製には、この修正も入っています。

### 追加の受け入れ条件

- [x] 最初のプログラムから `field` を除いたものが受理され、`10 [1, 4, 9] 18 [0, 2, 4] 4` を出力する。`field` は、`run` の型を `pure (i64 -> i64)` に、`square` を `pure def` に変えると受理される。
- [x] 「テストに足す形」の 4 つの `pure def` が `E1029` になり、`IO.pure 1 |> IO.map (…)` の形は受理される。
- [x] `Domain.run (\() -> 3i64 |> audit_row)` が、`audit_row 3i64` と書いたときと同じ `E1038` になる。
- [x] `docs/stability.md` の「既知の例外」に、純粋でも `E1029` になる形と書き換え方がある。

## 実装と検証（2026-12-24）

- **変更内容（案 (c) を実装）**:
  - `src/pure_rules.rs`: `Scanner::scan_body` の `K::Call` 検査を共通ヘルパー `Scanner::check_call` へ抽出し（GC78 と共有）、`K::Binary(BinaryOp::Pipe, lhs, rhs)`（`rhs` が引数不足の `K::Call(callee, partial)` なら `callee(partial ++ [lhs])`、それ以外は `rhs(lhs)` として検査）および `K::NewArray(_, initializer)` / `K::NewList(_, initializer)`（引数 1 つとして検査）を検査対象へ追加。
  - `src/pure_rules.rs`: `under_applied` ヘルパーを追加し、`closed_callable` で引数不足の `K::Call`（`bound` で部分適用済み引数数を追跡し、関数型引数も検査）、`K::Block` の不変束縛（`local_aliases`）、`K::Match` の各アーム本体を追跡。
  - `docs/stability.md`: 「既知の例外」に、解決できない関数値を `|>`・`new` の初期化子に渡すと純粋でも `E1029` になる形と書き換え方を追記。
  - テスト追加: `tests/pure_functions.rs`（`pipe_and_comprehension_enforce_purity_without_rejecting_valid_pipelines`）、`tests/domain.rs`（`domain_rejects_impure_pipe_and_comprehension_calls`）、`tests/parallel.rs`（`ga64_pipe_and_new_impure_parallel_callbacks_skip_cutoff`）。
- **追加の調査結果との軽微な差異**:
  - `closed_callable` が `K::Block` の不変束縛を `local_aliases` に保持するため、`let h = square >> half; h n` は `E1029` にせず安全に受理し、`docs/stability.md` の一覧からも外した。
- **検証結果（T0/T1）**:
  - 再現確認（修正前 HEAD）: `suite_types` の `pipe_and_comprehension_enforce_purity` と `suite_concurrency` の `domain_rejects_impure_pipe` / `ga64_pipe_and_new` が失敗することを確認。
  - `cargo fmt --all -- --check`: OK
  - `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: OK
  - `cargo test --locked --test suite_types pure_functions`: 34 passed; 0 failed
  - `cargo test --locked --test suite_concurrency domain`: 12 passed; 0 failed
  - `cargo test --locked --test suite_concurrency parallel`: 33 passed; 0 failed
  - ワークスペース全体 T2 は統合 Phase 2 で実行予定。
- **変更ファイル**: `src/pure_rules.rs`, `tests/pure_functions.rs`, `tests/domain.rs`, `tests/parallel.rs`, `docs/stability.md`, `_features/_completed/GA64-pure-rules-pipe-and-comprehension-bypass.md`
