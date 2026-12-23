# GD73: `Fixed.ceil 9.1` のように、正しい結果が型の範囲を超える丸めと `Fixed.mul_trunc`・`Fixed.div_trunc` が、`@checked` でも `--overflow-report` でも分からないまま、折り返した誤った値を返す

| 項目 | 内容 |
| --- | --- |
| ID | GD73 |
| 分類 | 不具合（計算の結果の誤り。オーバーフローを呼び出し側に伝えない） |
| 優先度 | P2（トラップも報告もなく誤った値を返すが、正しい結果が型の範囲を超えるときだけ。小数の桁数が多い型では範囲が狭く、`fix64<18>` の `Fixed.ceil` は 9 より大きいすべての値で誤る） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | D15・A23 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜3 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。範囲を超えた 6 つの丸めの関数は、今と同じく値を折り返し、`@checked` とオーバーフローの報告だけが検出する。検査を付けない呼び出しのコードは変わらない |
| 影響 | `fix64<S>`・`fix128<S>` の `Fixed.floor`・`ceil`・`round`・`round_even`・`mul_trunc`・`div_trunc`。native と wasm32 の `-O0`〜`-O3`、`--backend fast`。`Fixed.trunc` は絶対値が増えないので影響を受けない |
| 主な影響ファイル | `src/runtime/numeric.c`（`tz_fix_round_unit`）, `src/runtime/numeric.ll`・`src/runtime/math.ll`（生成物）, `src/llvm/emitter_expr.rs`（`fixed_builtin`、`emit_expression_mode`）, `src/llvm_exception.rs`（`checked`）, `src/check/checker_expr.rs`（`check_call_tail`、`finish_binary_with_soft`）, `src/call_specialization.rs`, `src/overflow.rs`, `src/llvm_overflow.rs`, `tests/fixtures/fixed_point/Main.tz`, `tests/overflow_report.rs`, `docs/language/02-io-trap-debug-test.md`, `docs/language/05-control-and-expressions.md`, `docs/language/06-numerics-recursion-abi.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）: 3 つの計算の正しい結果は、どれも 10 です。`fix64<18>` の最大値は約 9.22 なので、10 は表せません。

```text
def main :: unit -> i32 = \() ->
    let x: fix64<18> = 9.1
    do! IO.puts $"{x + 0.9fx18}"                     // 対照: 演算子
    do! IO.puts $"{Fixed.ceil x}"
    do! IO.puts $"{Fixed.mul_trunc 2.0fx18 5.0fx18}"
    let sum = try @checked (x + 0.9fx18) with | e is Exception.OverflowException -> e
    let up = try @checked (Fixed.ceil x) with | e is Exception.OverflowException -> e
    do! IO.puts $"{Result.is_err (ref sum)} {Result.is_err (ref up)}"
    0
```

- 実際の結果: `tsuzuri run --overflow-report Main.tz` の出力です。演算子の `+` のオーバーフローは例外と報告になりますが、同じ値になる `Fixed.ceil` と `Fixed.mul_trunc` は、どちらにもなりません。報告の行を除いた 4 行は、既定、`-O0`、`-O3`、`--backend fast` でも同じです。`tsuzuri test` でも、`Fixed.ceil 9.1` を計算するテストは成功します。

```text
-8.446744073709551616
-8.446744073709551616
-8.446744073709551616
true false
warning: integer overflow wrapped at ./Main.tz:3:22 (fix64<18> add)
```

- 期待する結果と根拠: 正しい結果を表せないことが、演算子と同じ方法で分かることです。`docs/language/06-numerics-recursion-abi.md` の「10進固定小数点プリミティブ型（`fix64<S>`・`fix128<S>`）と `Fixed` モジュール」は、`*` と `/` について「丸め後の商が $W$-bit を超過したときのみ $2^W$ モジュロ折り返し（`@checked` スコープ内では `OverflowException` 送出、`--overflow-report`／`tsuzuri test` では検出報告）となります。」と書いています。6 つの関数については、範囲を超えたときの結果をどこにも書いていません。
- 原因（行番号は HEAD `53d32133` のもの）: 6 つの関数は、結果が範囲を超えたことを呼び出し側に伝えません。
  - `src/runtime/numeric.c` の `tz_fix_round_unit`（3259 行）は、丸めた値を 256 ビットで正しく計算した後、検査せずに 64 か 128 ビットに切ります（3294〜3298 行）。戻り値は `void` です。
  - `Fixed.mul_trunc` と `Fixed.div_trunc` が呼ぶ C の関数は、オーバーフローを状態 1 で返します。しかし、`src/llvm/emitter_expr.rs` の `fixed_builtin` は、値だけを使って状態を捨てます（8033 行と 8037 行）。
- 同じ原因のほかの形:

| 式 | 型 | 正しい値 | 実際の結果 |
| --- | --- | --- | --- |
| `Fixed.floor (-1.5)`、`Fixed.round (-1.5)`、`Fixed.round_even (-1.5)` | `fix128<38>` | -2 | `1.40282366920938463463374607431768211456` |
| `Fixed.ceil 1.2` | `fix128<38>` | 2 | `-1.40282366920938463463374607431768211456` |
| `Fixed.ceil 92233720368547758.07` | `fix64<2>` | 92233720368547759 | `-92233720368547757.16` |
| `Fixed.div_trunc 5.0 0.5` | `fix64<18>` | 10 | `-8.446744073709551616` |
| `Fixed.mul_trunc 1.5 1.5` | `fix128<38>` | 2.25 | `-1.15282366920938463463374607431768211456` |
| `9.1 \|> Fixed.ceil`、`5.0 \|> Fixed.mul_trunc 2.0`（パイプの形） | `fix64<18>` | 10 | `-8.446744073709551616` |

- 見つけ方: `tz_fix_round_unit` を Lean 4 のモデルに写し、幅 4〜11 ビット、小数 1〜3 桁、5 つの丸めのすべての値（49,760 通り）で、正確な丸めと比べました。388 通りが違い、どれも正しい結果が範囲を超える値でした。反例は、検査のない切り詰めだけなので、付録はありません。

## 決定事項

- **D1**（既定案）: 正しい結果が型の範囲を超えたら、6 つの関数も `*`・`/` と同じ扱いにします。値は今と同じく $2^W$ を法として折り返し、`@checked` の中の直接の呼び出し（`x |> Fixed.ceil` と `b |> Fixed.mul_trunc a` を含む）は `OverflowException` を送出し、`--overflow-report` と `tsuzuri test` は呼び出しの地点を報告します。D15 の決定 D3 が、固定小数点の四則のオーバーフローを整数と同じ扱いに決めているからです。報告の対象に組み込み関数を入れるのは、この 6 つが初めてです（仕様は、`Int.*` の組み込み関数を対象外としている）。この案で変わる動作は、次の 2 つです。
  - 範囲を超える丸めを実行するテストは、`tsuzuri test` で失敗します。`--allow-overflow` を付けると、警告だけになります。
  - `@no_trap` の関数の中の `@checked (Fixed.ceil x)` は、`@checked (x + 1.0)` と同じく `E1031` になります。`@checked` のない呼び出しは、今と同じく受理されます（ゼロ除算でトラップする `Fixed.div_trunc` は、今も `E1031`）。
  - 選ばない案 1: トラップにする。誤った値は使われなくなりますが、`Fixed.ceil` などを呼ぶ `@no_trap` の関数が、`@checked` を書いていなくても `E1031` になります。また、`a * b` は折り返すのに `Fixed.mul_trunc a b` はトラップする、という違いが残ります。
  - 選ばない案 2: 折り返すことを仕様に書くだけにする。`tsuzuri test` で誤りに気付けないままになります。

## 進め方

1. `tz_fix_round_unit` の戻り値を `int` にし、丸めた後の絶対値が $2^{W-1} - 1$（負の値では $2^{W-1}$）を超えたら 1、そうでなければ 0 を返します。値の計算は変えません。`numeric.ll` と `math.ll` を、`_features/GUIDE.md` の 2.2 の手順（Clang 22.1.8）で作り直します。GD66・GD71・GD77 も同じ 2 つのファイルを作り直すので、1 つずつ取り込みます。GD66 を最初にします。
2. `fixed_builtin` の 6 つの関数の計算を、オペランドの値を受け取り、結果とオーバーフローの組を返す関数に分けます（`fixed_mul_with_overflow` と同じ形）。関数値として呼ばれる `fixed_builtin` の本体と、3 の直接の呼び出しが、この関数を使います。
3. 引数がそろった直接の呼び出しに、`@checked` と報告の検査を足します。対象の形は、`Fixed.ceil x`（`TypedExprKind::Call`）、`x |> Fixed.ceil`（`TypedExprKind::Binary(BinaryOp::Pipe, …)`）、`b |> Fixed.mul_trunc a`（右辺が部分適用の `Call`）です。呼び出し先の表し方が型検査と IR の生成で違うので、見分ける関数も 2 つ要ります。
   - 型検査では、呼び出し先は `FunctionRef::Builtin` です。`src/check/checker_expr.rs` の `check_call_tail`（1727 行）と `finish_binary_with_soft`（2383 行）で、`checked_arithmetic` が真なら `checked_kind` で包みます。
   - IR の生成では、呼び出し先は `FunctionRef::User` です。型検査の後に `src/closures.rs`（1139〜1236 行）が、組み込み関数を 1 回呼ぶだけの関数（モジュール名は `$builtin`）に置き換えるからです。`src/call_specialization.rs` の `as_saturated_direct_call`（874 行）と `builtin_wrapper`（552 行）で見分けます。`as_saturated_direct_call` は 3 つの形をすべて扱い、オペランドを評価する順（パイプの形では左辺が先）も返します。`FunctionRef::Builtin` だけを調べる修正を試すと、`@checked` も報告も働かず、結果は今と同じでした。
   - `@checked`: `src/llvm_exception.rs` の `checked` の固定小数点の分岐（208 行）で、オーバーフローを `raise_overflow_if` に渡します。
   - 報告: `src/llvm/emitter_expr.rs` の `emit_expression_mode` の `Pipe`（3576 行）と `Call`（3666 行）で、`overflow_counted` が真なら `overflow_flag` に渡します。`src/overflow.rs` の `Operation` と `src/llvm_overflow.rs` の `overflow_check` の `match`（310 行）に `floor`・`ceil`・`round`・`round_even` を足し、`mul_trunc` と `div_trunc` は `mul` と `div` を使います。地点は式の先頭です。
4. 仕様に書きます。`docs/language/06-numerics-recursion-abi.md` の「`std::Fixed` モジュール」の項目に、D1 の規則を書きます。`docs/language/05-control-and-expressions.md` の「検査付き算術と例外」と `docs/language/02-io-trap-debug-test.md` の「整数の折り返しの報告」は、対象として整数の演算子だけを挙げているので、固定小数点の演算子（今も対象）と 6 つの関数を足します。`tsuzuri-docs` では、「CLI とサブコマンド」の `--overflow-report` の説明と、「演算子と式」と「エラー処理と例外」の `@checked` の説明に、同じ内容を足します。
5. テストを足します。`tests/fixtures/fixed_point/Main.tz` に上の表の値と `@checked` の結果（native と wasm32）、`tests/overflow_report.rs` に地点（パイプの形を含む）を足します。
6. 1〜3 の変更は、次の 2 つの方法で確かめました。
   - `numeric.c` の複製を C として呼び、乱数で作った 60,000 回の丸めを正確な計算と比べました。返す状態は、範囲を超える 5,059 回だけで 1 になり、値は今のコードとすべて同じでした。
   - 変更を、同じ 2 つのファイルを変えるほかの 3 つのチケット（1 を参照）の修正と一緒に当てたコンパイラでは、「受け入れ条件」の 1〜7 つ目がすべて成り立ち、8 つ目のテストも通りました。確かめた環境に Clang 22.1.8 がなかったので、`numeric.ll` は変わる関数だけを Clang 23.1.8 の出力に置き換えました。

## 受け入れ条件

- [ ] 再現プログラムの 3 行目までの値は変わらず、4 行目が `true true` になる（既定、`-O0`、`-O3`、`--backend fast`）。
- [ ] `tsuzuri run --overflow-report Main.tz` が、`3:22 (fix64<18> add)` のほかに、`4:20 (fix64<18> ceil)` と `5:20 (fix64<18> mul)` を報告する。
- [ ] 上の表のすべての式が、`@checked` の中で `OverflowException` になり、`@checked` の外では今と同じ値になる（native と wasm32 の `-O0`・`-O3`）。
- [ ] `Fixed.ceil 9223372036854775807fx0`（小数 0 桁）と `Fixed.round 92233720368547758.07fx2`（結果は `92233720368547758.00`）は、`@checked` でも例外にならず、報告もされない。
- [ ] `let a = x |> Fixed.ceil` と `let b = 5.0fx18 |> Fixed.mul_trunc 2.0fx18`（`x` は 9.1）が、`--overflow-report` で、`x` と `5.0fx18` の位置の `ceil` と `mul` として報告される。
- [ ] `test "ceil" = assert (Fixed.ceil 9.1fx18 < 0.0fx18)` が、`tsuzuri test` で失敗し、`tsuzuri test --allow-overflow` で警告を出して成功する。
- [ ] `@no_trap` の関数から `Fixed.ceil` を呼ぶプログラムが、今と同じく `tsuzuri check` を通る。
- [ ] `node tests/fixed_point.mjs target/debug/tsuzuri`、`node tests/features.mjs target/debug/tsuzuri fixed_point`、`node tests/overflow_report.mjs target/debug/tsuzuri`、`cargo nextest run --locked --test suite_numeric fixed_point overflow_report` が通る。

## 対象外

- `Maybe.map Fixed.ceil m` のように、関数値として渡した呼び出し。`@checked` と報告は、今も直接の呼び出しと演算子だけを対象にします。
- `Fixed.abs` に最小値を渡した結果。`Int.abs` と同じ折り返しです。
