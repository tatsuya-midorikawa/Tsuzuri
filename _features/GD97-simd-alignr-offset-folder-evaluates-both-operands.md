# GD97: `Simd.alignr` のオフセットの畳み込み（`src/constants.rs` の `eval_const_scalar`）が、左辺で結果が決まる `&&`・`||` の右辺も評価し、ゼロ除算を避けるガードを書いた正しいオフセットを `E1026` で拒否する

| 項目 | 内容 |
| --- | --- |
| ID | GD97 |
| 分類 | 不具合（型検査。正しいプログラムの拒否） |
| 優先度 | P3（組み込み関数 1 つの引数だけで起き、誤ったコードは生成されず、式を名前付きの `const` に書くか、入れ子の `if` に書き換えると避けられるため） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 関連 | [F23](_completed/F23-simd-alignr-and-256bit-lane-swizzle.md)（`Simd.alignr` と `eval_const_scalar` を追加したチケット）, [D11](_completed/D11-const-evaluation.md)（名前付きの `const` の評価。同じ式を正しく評価する）, [GC33](_completed/GC33-type-level-constant-expressions-rejected.md)（型の中の定数式で起きる同じ種類の欠陥を、`src/const_type_expr.rs` で直す。`src/constants.rs` は変えない）, [GC50](GC50-const-rejects-char-ascii-and-fixed-float-casts.md)・[GD77](GD77-fixed-rational-parse-exponent-remainder.md)（同じ `src/constants.rs` の `cast` と `fixed_binary` を変える。このチケットが変える腕とは重ならないので、どれを先に直してもよい） |
| 親 | [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（`docs/language.md:1162`・`:1214`・`:4075` と EVL-004〜EVL-006 が定める短絡評価に合わせる修正で、言語仕様は変えない） |
| 影響 | `Simd.alignr` のオフセットに `&&` か `\|\|` を含む定数式を直接書き、左辺だけで結果が決まるときに、右辺がトラップする演算（`/`・`%`・`**`）を含むプログラム。`std/`・`examples/`・`benchmarks/` に `Simd.alignr` の呼び出しはない |
| 主な影響ファイル | `src/constants.rs`（`eval_const_scalar`）, `tests/simd.rs`, `tests/fixtures/simd/Main.tz` |
| 再現 | 「現状」を参照 |

## 現状

### 欠陥 1: `eval_const_scalar` が、演算子を見る前に両辺を畳み込む（`src/constants.rs:718-732`）

`resolve_simd_alignr`（`:780-858`）は、オフセットの式を `constant_i64_expr`（`:767-775`）に渡し、`eval_const_scalar`（`:692-765`）で値にします。この関数を使うのは `Simd.alignr` だけです。

- 二項演算の腕（`:718-732`）は、`left` と `right` の両方を `?` 付きで畳み込んでから `binary`（`:1277`）を呼びます。右辺がトラップすると、左辺で結果が決まっていても、その `E1026` を返します。`binary` の `And`・`Or`（`:1291-1292`）は、畳み込んだ 2 つの `bool` を受け取るので、右辺の評価を省けません。
- 同じ関数の `if` の腕（`:745-757`）は、条件を畳み込んでから、選んだ分岐だけを畳み込みます。
- 名前付きの `const` を評価する `src/const_machine.rs` は、左辺で結果が決まると右辺を評価しません（`:725`、`:1415-1416`）。

再現プログラム（`Main.tz`）:

```text
const K: i64 = 0

def shift :: i8ux16 -> i8ux16 -> i8ux16
fn shift prev curr = Simd.alignr prev curr (if K == 0 || 16 / K > 2 then 1 else 2)

let prev: i8ux16 = Simd.splat 1i8u
let curr: i8ux16 = Simd.splat 3i8u
Debug.print (Simd.sum_lanes (shift prev curr) as i64)
```

コマンドは `target/debug/tsuzuri run Main.tz -O0`（`tsuzuri 2026.12.22+stable.1`）です。

- 実際の結果: 終了コード 1 で、標準エラー出力に次の診断が出ます。

```text
./Main.tz:4:58: error[E1026]: const division trapped on zero or signed overflow; use a nonzero divisor without overflow
```

- 期待する結果: 標準エラー出力（`Debug.print` の出力先）に `18` が出て、終了コード 0 で終わります。オフセットは 1 なので、合計は 15 × 1 + 1 × 3 です。
- 根拠:
  - `docs/language.md:4075`: 「論理演算子 `&&` および `||` は厳格な短絡評価（short-circuit evaluation）を行います。」
  - `docs/language.md:1162`（コンパイル時定数）: 「`if`、`&&`、`||` の実際の評価処理においては選択された側の式のみが評価されます」
  - `spec/rules/EVL.md` の EVL-006: 「A trapping operation in a short-circuited operand MUST NOT execute.」
  - `docs/language.md:6336` は、オフセットを「コンパイル時定数オフセット $k \in [0, L]$」とし、非定数と範囲外を `E1005` で拒否すると定めます。`E1026` になる場合は書いていません。

同じ `E1026` が、`run Main.tz -O3`、`run Main.tz -O0 --backend fast`、`check Main.tz`（ネイティブ、`--target wasm32`、`--target wasm64`）でも出ました。実行したのは macOS arm64 だけで、Linux と Windows では実行していません。

次の表は、再現プログラムのオフセットを変えた結果です。C2 は `const` の宣言を足し、C3 は `K` の値を変えています。どれも `-O0` と `-O3` で同じ結果でした。

| 番号 | オフセット | 今の結果 | 期待する結果 |
| --- | --- | --- | --- |
| A1 | `(if K != 0 && 16 / K > 2 then 2 else 1)` | 4:58 の `E1026` | `18` |
| A2 | `(if K == 0 \|\| 2 < 16 / K then 1 else 2)` | 4:62 の `E1026` | `18` |
| A3 | `(if not (K == 0) && 16 % K > 2 then 2 else 1)` | 4:64 の `E1026` | `18` |
| A4 | `(if K == 0 \|\| 2i64 ** (K - 1) > 2 then 1 else 2)` | 4:58 の `E1026`（`const power trapped on a negative exponent; …`） | `18` |
| A5 | `(if (K == 0 \|\| 16 / K > 2) && K < 5 then 1 else 2)` | 4:59 の `E1026` | `18` |
| A6 | `(if K == 0 \|\| 16 / K > 2 then 1 else 2) \|> Simd.alignr prev curr`（パイプ形式） | 4:36 の `E1026` | `18` |
| C1 | `(if K == 0 then 1 else (if 16 / K > 2 then 1 else 2))` | `18` | 同じ |
| C2 | 再現プログラムと A1 の式を `const OFF: i64 = …` に書き、オフセットに `OFF` を書く | `18` | 同じ |
| C3 | 再現プログラムの式のまま、`K` を 4 にする | `18` | 同じ |
| C4 | `(if K == 0 && 16 / K > 2 then 1 else 2)`（右辺が評価される） | 4:58 の `E1026` | 同じ |
| C5 | `(16 / K)` | 4:44 の `E1026` | 同じ |

再現プログラムと A1 の式を、実行時の引数 `k` が 0 の関数で計算すると、どちらも 1 になります。

オフセットの式に実行時の値がある場合の結果は次のとおりです。`k` は `shift` の `i64` の引数で、5 を渡しました。`K` は 0 です。

| 番号 | オフセット | 今の結果 | 手順 1 の後 |
| --- | --- | --- | --- |
| R1 | `(if K == 0 then 1 else k)` | `18` | 同じ |
| R2 | `(if K == 0 \|\| k > 2 then 1 else 2)` | `E1005` | `18` |
| R3 | `(if K != 0 && k > 2 then 1 else 2)` | `E1005` | オフセット 2 の値（`20`） |
| R4 | `(if K != 0 \|\| k > 2 then 1 else 2)`（右辺が評価される） | `E1005` | 同じ |
| R5 | `(if K == 0 && k > 2 then 1 else 2)`（右辺が評価される） | `E1005` | 同じ |
| R6 | `(if k > 2 \|\| K == 0 then 1 else 2)`（左辺が実行時の値） | `E1005` | 同じ |

### 形式モデルでの反例

Lean 4（`ConstEval3.lean`）です。`spec` は選ばれた側だけを評価する意味論、`scalar` は `eval_const_scalar` のモデルです。`exScalarOr` は、`K = 0` を代入した `if K == 0 || 16 / K == 16 then 1 else 2` です。

```text
theorem cex_scalar_or : spec exScalarOr = .val (.i 1) ∧ scalar exScalarOr = .err
theorem scalar_or_strict (l r : E) (lv : V) (hl : scalar l = .val lv) (hr : scalar r = .err) :
    scalar (.or l r) = .err
```

F*（`ConstEvalF3.fst`）です。`scalar k` の `k` は `K` の値です。

```text
let witness_offset_or () : Lemma (lazy_eval 0 offset_or == Val (I 1) /\ scalar 0 offset_or == Failed)
let rec scalar_agrees_without_logic (k:i64) (e:exp)
  : Lemma (requires no_logic e) (ensures scalar k e == of_outcome (lazy_eval k e)) (decreases e)
```

`&&` と `||` を含まない式では、`eval_const_scalar` のモデルは意味論と一致します（上の 2 つ目の補題）。`eval_const_scalar` が値を返すときは、`&&`・`||` を含む式でも、その値は意味論の値と等しいことを証明しました（F* の `scalar_sound`）。この欠陥は正しい式を拒否するだけで、誤ったオフセットは生成しません。

## 進め方

1. **`eval_const_scalar` に `&&` と `||` の腕を足します**（`src/constants.rs:718`）。今の二項演算の腕の前に置きます。次のコードは、リポジトリではコンパイルしていません。同じ形の最小の型に写したプログラムを `rustc` でコンパイルし、左辺で決まるときに右辺のトラップと「定数でない」が結果に出ないことだけを確かめました。

   ```rust
   TypedExprKind::Binary(op @ (BinaryOp::And | BinaryOp::Or), left, right) => {
       let Some(l) = eval_const_scalar(left)? else {
           return Ok(None);
       };
       let TypedExprKind::Bool(value) = l.kind else {
           return Ok(None);
       };
       if value != (*op == BinaryOp::Or) {
           return eval_const_scalar(right);
       }
       TypedExprKind::Bool(value)
   }
   ```

   - 左辺が `||` で真、`&&` で偽のときは、右辺を畳み込まずに左辺の値を返します。それ以外は右辺の結果が式の結果なので、右辺のトラップと「定数でない」はそのまま返ります。C4・C5・R4〜R6 の結果は変わりません。
   - 今受理されている式の値は変わりません。両辺を畳み込めた式で、`left && right` と `left || right` は右辺を省いても同じ値です。
2. **R2 と R3 が受理されるようになることを、意図した変更として扱います**。評価されない側に実行時の値があっても、オフセットの値はコンパイル時に決まります。`if` で書いた R1 は今も受理されるので、`&&`・`||` でも同じ扱いにします。右辺のトラップだけを無視して「定数でない」は返す実装にすると、R1 と R2 で結果が分かれます。
3. **`eval_const_scalar` を `src/const_machine.rs` の評価に置き換える方法は取りません**。名前付きの `const` の評価は実行時の値を含む式を受け取らないので、今受理される R1 が拒否されるおそれがあります。
4. **テストを足します**。
   - `tests/simd.rs`（`tests/suite_numeric.rs` の `mod simd`）の `alignr_and_swizzle_lanes16_lower_and_validate_across_targets`（`:871`）:
     - `source` に `const ZERO: i64 = 0` を足し、`align_all` に、`K` を `ZERO` にした再現プログラムと A1〜A6 のオフセットの呼び出しを足します。どれもオフセット 1 なので、`@tz.builtin.Simd.alignr.i8ux16$C1` の本体の検査はそのまま使えます。`align_all` には `@no_trap` が付いているので、残った除算がないことも確かめられます。
     - `E1005` の一覧（`:1074-1087`）に R4・R5・R6 を足します。
     - C4 と C5 が `E1026` になることを確かめるループを足します。今のテストに、オフセットの `E1026` を確かめるものはありません。
   - `tests/fixtures/simd/Main.tz` の `alignr_all_boundaries`（`:905`）に、値を確かめる行を足します。`ALIGN_ZERO` は `const ALIGN_ZERO: i64 = 0` です。`tests/features.mjs` の `simd` が、この関数をネイティブと wasm32 の `-O0`・`-O3` で実行します。

   ```text
       check_alignr_u8 (ref raw) (Simd.alignr prev curr (if ALIGN_ZERO == 0 || 16 / ALIGN_ZERO > 2 then 1 else 2)) 1
       check_alignr_u8 (ref raw) (Simd.alignr prev curr (if ALIGN_ZERO != 0 && 16 / ALIGN_ZERO > 2 then 1 else 2)) 2
   ```

5. **文書は変えません**。`docs/language.md` と `tsuzuri-docs` の `docs/stdlib/numeric/simd.md:89` は、非定数と範囲外のオフセットを拒否すると書いているだけで、修正後も正しい記述です。プルリクエストの説明に、更新が要るページがないことを書きます。

## 受け入れ条件

- [ ] 再現プログラムと A1〜A6 が、`tsuzuri run Main.tz -O0` と `-O3` で、標準出力が空、標準エラー出力が `18`、終了コード 0 で終わる。
- [ ] 同じオフセットの式を `const OFF: i64 = …` に書いて `OFF` を渡したプログラムと、出力と終了コードが一致する（再現プログラムと A1〜A5）。
- [ ] C1〜C3 の出力が `18` のままで、C4 は 4:58、C5 は 4:44 の `E1026` のままである。
- [ ] R1 が `18`、R2 が `18`、R3 が `20` を出力し、R4〜R6 は `E1005` のままである。
- [ ] `cargo nextest run --locked --test suite_numeric simd::` が、「進め方」4 で足したテストを含めて通る。
- [ ] `node tests/features.mjs target/debug/tsuzuri simd` が、足した 2 行を含めて通る。
- [ ] `cargo nextest run --locked --workspace` と `node scripts/check-pr-ready.mjs` が通る。

## 対象外

- 型の中の定数式（`[T; (式)]`、`f::<(式)>`、`fix64<(式)>`）が、選ばれない分岐と短絡した右辺のトラップで拒否される欠陥。[GC33](_completed/GC33-type-level-constant-expressions-rejected.md) の B で扱います。原因の関数（`resolve_expr_in_type_mode`）が違い、どちらの修正も他方を直しません。
- 型の中の定数式の比較の評価。[GC24](_completed/GC24-type-level-const-comparisons-evaluated-at-64-bits.md) と [GD79](GD79-type-level-comparison-operand-sort.md) で扱います。
- 積の因子を 1 つずつ長さとして検査する欠陥。[GD98](GD98-type-argument-product-factors-checked-as-lengths.md) で扱います。
- 関数の `const` パラメーターをオフセットに使う形。`def shift<const N: i64>` の中の `Simd.alignr prev curr N` は、`N` が 4 の呼び出しでも `E1005` です。`eval_const_scalar` がこの式を定数として扱わないためで、短絡評価とは関係しません。このチケットでは変えません。
