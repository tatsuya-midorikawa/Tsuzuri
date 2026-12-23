# GA64: `pure_rules.rs` がパイプ演算子 `|>`・`NewArray`・`NewList` の呼び出し先を検査せず、`pure def`・`pure` 関数値・`Domain.run`・`Parallel.*` の純粋性検査を迂回できる

| 項目 | 内容 |
| --- | --- |
| ID | GA64 |
| 分類 | 不具合（純粋性・障害ドメイン隔離・並列コールバック純粋性判定の静的検査バイパス） |
| 優先度 | P1（言語の安全性保証である `A19`・`B10`・`F15`・`PR42` の純粋性判定を容易に迂回できる） |
| 規模 | S |
| 依存 | – |
| 関連 | [A19](_completed/A19-pure-functions.md)（`pure def`）, [B10](_completed/B10-trap-backtrace-and-domains.md)（`Domain.run`）, [F15](_completed/F15-sequential-equivalent-data-parallel.md)（`pure def` 内 `Parallel.*`・`--report parallel`）, [PR42](../_perfs/_completed/PR42-parallel-reduce-ssa-accumulator-and-inline-sequential-cutoff.md)（純粋コールバック限定 `<= 512` 逐次カットオフ） |
| 状態 | todo |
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

- [ ] 上記再現の 8 ケースすべてがコンパイル時に純粋性／隔離エラー（`E1029`・`E1038`）で拒否される。
- [ ] 純粋な関数・ラムダ・`pure (A -> B)` 値を `|>`・`new [T](n, ...)`・`new [|T|](n, ...)` に渡す正当なコードは引き続き受理される。
- [ ] 通常の `def` 内の `Parallel.map` に `|>` 等経由の不純コールバックを渡した場合は引き続き受理されつつ、純粋と誤分類されない（`PR42` 逐次カットオフが生成されない）。
- [ ] `src/pure_rules.rs` と `src/effects.rs` の間で呼び出し表現の網羅漏れがない。
- [ ] 既存の `tests/pure_functions.rs`・`tests/domain.rs`・`tests/parallel.rs` がすべて通過する。

## 対象外

- `@no_alloc` / `@no_trap` などの効果属性検査（`src/effects.rs` は `Pipe`・`NewArray` を既に正しく `E1031` で拒否することを確認済み）。
