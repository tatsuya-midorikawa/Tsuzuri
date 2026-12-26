# GD71: `Rational.approximate` が、整数部が分母の上限より大きい値に上限の数をそのまま返し、`0r` と整数の最小値の足し算と引き算が、オーバーフローにならずに範囲外の値を返す

| 項目 | 内容 |
| --- | --- |
| ID | GD71 |
| 分類 | 不具合（計算の結果の誤り。A: 分母の上限を分子に当てる誤り。B: 範囲検査の抜け） |
| 優先度 | P1（どちらも、トラップも診断もなく誤った値を返す。A は、12.4 を分母が 8 以下の分数に直すような普通の呼び出しで起きる。B は、累計を `0r` から始める普通のコードで起きるが、整数が型の最小値のときだけ） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 関連 | D16・PR50 |
| 親 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 と 2 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（どちらも、仕様が決めている値とトラップに合わせる修正で、言語の意味も文書の約束も変えない） |
| 影響 | A: `r64`・`r128` の `Rational.approximate`。B: `r64` と `i64`、`r128` と `i128` の `+`・`-`・`+=`・`-=`。どちらも native と wasm32 の `-O0`〜`-O3`、`--backend fast`。`as` の変換と、`r64` どうし・`r128` どうしの演算は影響を受けない |
| 主な影響ファイル | `src/runtime/numeric.c`（`tz_rat_approx_big`、`tz_rat64_op`、`tz_rat128_op`）, `src/runtime/numeric.ll`・`src/runtime/math.ll`（生成物）, `tests/fixtures/rational/Main.tz`, `tests/rational.mjs` |
| 再現 | 「現状」を参照 |

## 現状

行番号は、どれも HEAD `53d32133` のものです。結果は、`tsuzuri run`（既定）、`-O0`、`-O3`、`--backend fast` と、wasm32 の `-O0`・`-O3` で同じでした。Linux と Windows では確かめていません。

### A. `Rational.approximate` が、分母の上限をそのまま返す

- 再現プログラム（`Main.tz`）:

```text
def main :: unit -> i32 = \() ->
    do! IO.puts $"{Rational.approximate 8 12.4r}"      // 62/5。分母は 5
    do! IO.puts $"{Rational.approximate 8 33.36r}"     // 834/25。分母が 8 以下で最も近い値は 267/8
    do! IO.puts $"{Rational.approximate 8 (-12r)}"     // 分母は 1
    do! IO.puts $"{Rational.approximate 8 7.36r}"      // 対照: 整数部が 8 以下
    0
```

| 式 | 実際の結果 | 正しい結果 |
| --- | --- | --- |
| `Rational.approximate 8 12.4r` | `8` | `62/5` |
| `Rational.approximate 8 33.36r` | `8` | `267/8` |
| `Rational.approximate 8 (-12r)` | `-8` | `-12` |
| `Rational.approximate 8 7.36r` | `59/8` | `59/8` |

`Rational.approximate 8 8r` は正しく `8` ですが、`Rational.approximate 8 9r` も `8` になります。`r128` でも同じです。

- 期待する結果と根拠: `docs/language/06-numerics-recursion-abi.md` の「固定幅有理数プリミティブ型（`r64`・`r128`）と `Rational` モジュール」は、「`approximate`（Stern–Brocot 木による指定最大分母以下の最良有理近似）」と書いています。上限は分母だけにかかります。12.4 と -12 は、分母が 8 以下なので、そのままの値が最良の近似です。
- 原因: `src/runtime/numeric.c` の `tz_rat_approx_big`（3868 行）は、値を連分数に展開し、分母が `max_den` を、分子が `max_num` を超えない範囲で商を採用します。最初の商は値の整数部で、採用しても分母は 1 のままです。しかし 3883 行は、最初の段（`q1 == 0`）で、分母から決まる商の上限を `max_den` にします。整数部が `max_den` より大きいと、商は `max_den` で切られ、3895〜3904 行が `max_den / 1` を返します。
- 同じ原因のほかの形: 整数部が分母の上限より大きいすべての値で起き、それ以外の値では起きません。`f64` などから `r64` への変換と `r128` から `r64` への変換も同じ関数を使いますが、2 つの上限に同じ値を渡すので、影響を受けません。

### B. `0r` と整数の最小値の和と差が、表せない値になる

- 再現プログラム（`Main.tz`）:

```text
def main :: unit -> i32 = \() ->
    let low = -9223372036854775808i64
    let mut total = 0r
    total -= low                             // 正しい値は 2^63。r64 の上限は 2^63 - 1
    do! IO.puts $"{total}"
    do! IO.puts $"{total > 0r} {Rational.abs total}"
    do! IO.puts $"{Rational.den (Rational.reciprocal total)}"
    let caught = try @checked (0r - low) with | e is Exception.OverflowException -> e
    do! IO.puts $"{Result.is_err (ref caught)}"
    do! IO.puts $"{1r - low}"                // 対照: 正しくトラップする
    0
```

- 実際の結果: 符号も違う値が入り、絶対値と、逆数の分母が負になります。`@checked` の中でも例外になりません。

```text
-9223372036854775808
false -9223372036854775808
-9223372036854775808
false
trap: rational overflow at ./Main.tz:10:20
```

- 期待する結果と根拠: 何も出力せずに、`trap: rational overflow at ./Main.tz:4:11` で終わるはずです（`total` を `1r` から始めると、今もこの位置でトラップします）。同じ節は次のように書いています。
  - 「内部表現は常に $d \ge 1$ かつ $|n| \le M_W, 1 \le d \le M_W$（$M_W = 2^{W-1} - 1$）を満たします。」
  - 「既約化後も $|n| > M_W$ または $d > M_W$ となる場合は、（中略）既定で `RationalOverflow` トラップを送出します。`@checked` スコープ内では `Exception.OverflowException` へ変換され `try` で捕捉可能です。」
- 原因: 整数が型の最小値のとき、`src/llvm/emitter_expr.rs` は、その値をそのまま `tz_rat64_op` か `tz_rat128_op` に渡します。呼び出しは 2 か所にあり、普通の演算は `rational_builtin` の `RationalScalarOp`（8577〜8603 行）、`@checked` の中の演算は `rational_scalar_op_with_overflow`（8273〜8308 行）が作ります。`tz_rat64_op` と `tz_rat128_op` は、足し算と引き算で片方が 0 なら、もう片方の値をすぐに返します（`src/runtime/numeric.c` の 3579〜3580 行と 3697〜3708 行）。ここには、普通の経路にある範囲検査（3608 行と 3746 行）がありません。`r64` と `r128` の値は最小値にならないので、有理数どうしの演算では正しい処理です。
- 同じ原因のほかの形:

| 式（`low` は整数の最小値） | 実際の結果 | 正しい結果 |
| --- | --- | --- |
| `0r + low`、`low + 0r`、`0r` に `+= low` | $-2^{63}$ | オーバーフロー |
| `0r - low`、`low - 0r`、`0r` に `-= low` | $-2^{63}$ | オーバーフロー |
| `r128` の 0 と `i128` の最小値の `+` と `-`（左右どちらも） | $-2^{127}$ | オーバーフロー |
| 対照: `1r + low`、`-1r - low` | $-2^{63} + 1$、$2^{63} - 1$ | 同じ |
| 対照: `1r - low`、`low - 1r` | オーバーフロー | 同じ |

### 見つけ方

`src/runtime/numeric.c` の 2 つの処理を Lean 4 のモデルに写し、定義どおりの計算と比べました。

- A: 分子・分母・分母の上限が 1〜40 の 64,000 通り（型の上限は 127）のうち、2,021 通りが最良の近似ではありませんでした。どれも、整数部が分母の上限より大きい値です。「進め方」1 の規則では 0 通りです。2 つの上限が同じ 198,400 通りの変換には、誤りがありませんでした。
- B: 幅を 4〜6 ビットに縮めた、有理数と有理数か整数の四則と剰余の 20,232,540 通りのうち、足し算の 106 通りと引き算の 106 通りが誤りでした。どれも、片方が 0 で、もう片方が整数の最小値です。「進め方」2 の規則では 0 通りです。

反例の核だけを取り出したモデルと、直した規則の証明は、[GD71-appendix-model.md](GD71-appendix-model.md) にあります。

## 進め方

1. A: `tz_rat_approx_big` の 3883 行の `: max_den` を `: max_num` に変えます。最初の商は分母を変えないので、分子の上限だけが制限になります。3873 行の検査を通った値の最初の商は、必ず `max_num` より小さくなります。そのため、`q1 == 0` のまま止まる 2 か所（3889 行の `if` の側と、3895〜3904 行）は使われなくなるので、消します。
2. B: `tz_rat64_op` の 3579〜3580 行と `tz_rat128_op` の 3697〜3708 行で、返す値の大きさが `max64`（`max128`）を超えるなら、普通の経路と同じく `0/1` と状態 1 を返します。
   - `src/llvm/emitter_expr.rs` の 2 か所で 0 を先に調べる案は選びません。幅と演算の向きごとに分岐が増え、範囲外の値を返す C の関数が残ります。
3. 1 と 2 の変更は、次の 2 つの方法で確かめました。
   - `numeric.c` の複製を C として呼び、正確な有理数の計算と比べました。`r64` と `r128` を合わせて、近似は 120,000 回のうち今のコードの 33,857 回が誤りで、四則と剰余は 120,000 回のうち 372 回（すべて有理数と整数の和か差）が誤りでした。変更後は、どちらも 0 回です。
   - 変更を、同じ 2 つのファイルを変えるほかの 3 つのチケット（4 を参照）の修正と一緒に当てたコンパイラでは、「受け入れ条件」の 1〜6 つ目がすべて成り立ち（wasm32 と AddressSanitizer も含む）、`tests/features.mjs` の `rational`、`tests/rational.mjs`、`suite_numeric` の `rational` も通りました。確かめた環境に Clang 22.1.8 がなかったので、`numeric.ll` は変わる関数だけを Clang 23.1.8 の出力に置き換えました。
4. `numeric.ll` と `math.ll` を、`_features/GUIDE.md` の 2.2 の手順（Clang 22.1.8）で作り直します。GD66・GD73・GD77 も同じ 2 つのファイルを作り直すので、1 つずつ取り込みます。GD66 を最初にします。
5. 回帰テストを足します。
   - `tests/fixtures/rational/Main.tz`（`tests/rational.mjs` と `tests/features.mjs` の `rational` が native と wasm32 で実行する）: A の表の 4 つの式と `Rational.approximate 8 9r` を、`r64` と `r128` で `check_casts_rounding_oei_format_parse_json` に足します。B の表の式を、`@checked` で囲んで `check_r128_and_checked_exceptions` に足します。整数の最小値と 0 は、引数で渡します。今のテストは、A では円周率だけ、B では `1r64` と最小値の和だけを調べています。
   - `tests/rational.mjs` の BigInt との照合に、有理数と整数の `+`・`-` の 4 つの向きを足し、整数に 0、±1、最小値、最大値を含めます。
6. 性能への影響はありません。B の比較が 1 回増えるのは、片方が 0 のときの C の関数の中だけで、最小値でない整数との演算はインラインの命令と `@tz.rat.op*` のままです。

## 受け入れ条件

- [x] A の再現プログラムが、`tsuzuri run`（既定）、`-O0`、`-O3`、`--backend fast` で `62/5`、`267/8`、`-12`、`59/8` を出す。
- [x] `Rational.approximate 8 8r` が `8`、`Rational.approximate 8 9r` が `9` になる。`r128` でも、A の表の 4 つの式とこの 2 つが同じ値になる（native と wasm32 の `-O0`・`-O3`）。
- [x] 円周率の近似が、今と同じ `22/7`（上限 10）と `355/113`（上限 200）になる。
- [x] B の再現プログラムが、同じ 4 つの経路で、何も出力せずに `trap: rational overflow at ./Main.tz:4:11` で終わる。
- [x] B の表の、オーバーフローが正しい `+` と `-` の式のすべてで、`try @checked (…) with | e is Exception.OverflowException -> e` が `Error` を返す（`r64` と `r128`、native と wasm32 の `-O0`・`-O3`）。`@checked` の外の `+=`・`-=` は `rational overflow` でトラップする。
- [x] `1r + low` と `0r + (low + 1)` が $-2^{63} + 1$、`-1r - low` と `9223372036854775807i64 - 0r` が $2^{63} - 1$ を返す（表せる値まで拒否しない）。
- [x] `numeric.ll` と `math.ll` が、`python3 -I src/runtime/generate.py --check` と `python3 -I src/runtime/generate_math.py --check` を通る。
- [x] `cargo nextest run --locked --test suite_numeric rational`、`node tests/features.mjs target/debug/tsuzuri rational`、`node tests/rational.mjs target/debug/tsuzuri` が通る。

## 実装と検証（2026-12-25）

- 実装した内容:
  - `src/runtime/numeric.c`:
    - A: `tsuzuri_rat_approx_big` で最初の商（`q1 == 0`）の上限を `max_den` から `max_num` に変更し、到達不能になった `q1 == 0` 分岐を削除。
    - B: `tsuzuri_rat64_op` と `tsuzuri_rat128_op` の加減算における片側ゼロ早期リターン経路に、`mb > max64` / `ma > max64` および `mb > max128` / `ma > max128` のオーバーフロー検査を追加（超過時は `0/1` と状態 `1` を返す）。
  - `src/runtime/numeric.ll`, `src/runtime/math.ll`: 固定版 LLVM/Clang 22.1.8（`/opt/homebrew/opt/llvm@22/bin`）で `generate.py` と `generate_math.py` をこの順に再生成し、`--check` で一致を確認。
  - `tests/fixtures/rational/Main.tz`: `check_casts_rounding_oei_format_parse_json` に A の 4 式と `8r`/`9r`（`r64`・`r128`）を、`check_r128_and_checked_exceptions` に引数経由の `check_zero_plus_min`（B の全式と対照式、`r64`・`r128`）を追加。
  - `tests/rational.mjs`: A・B 再現プログラム（`-O0`/`-O3`/`--backend fast`、`+=`/`-=`）と、`r64`±`i64`・`r128`±`i128` の 4 向き × `[0, 1, -1, MIN, MAX]` の BigInt 差分オラクル（native `-O0`/`-O3`/`--backend fast`、wasm32・wasm64 `-O0`/`-O3`）を追加。
- 変更前再現（HEAD `27600382`、macOS arm64）:
  - A: `8` / `8` / `-8` / `59/8`。
  - B: `-9223372036854775808` / `false -9223372036854775808` / `-9223372036854775808` / `false` / `trap: rational overflow at ...:10:20`。
- 変更後検証（macOS arm64、Node v26.15.1、LLVM 22.1.8）:
  - A・B 再現プログラム（既定 `tsuzuri run`）: A は `62/5`・`267/8`・`-12`・`59/8`、B は出力なし + `trap: rational overflow at ...:4:11`。
  - `generate.py --check` / `generate_math.py --check`: 一致（up to date）。
  - `sh scripts/check-runtime-includes.sh`: `runtime includes are tracked: 73 files`。
  - `cargo nextest run --locked --test suite_numeric rational`: 通過。
  - `node tests/features.mjs target/debug/tsuzuri rational`: `7 cases passed`（native/WASM `-O0`/`-O3`）。
  - `node tests/rational.mjs target/debug/tsuzuri`: 通過（4245 r64 + 1172 r128 BigInt オラクル + GD71 再現・スカラーオラクル、native/wasm32/wasm64 `-O0`/`-O3`/`--backend fast`）。
  - `node tests/size.mjs target/debug/tsuzuri`: 全項目通過（PM17/PM22/PM24/PM25 を含む）。
- `tsuzuri-docs` 同期: 不要（既存の `docs/language/06-numerics-recursion-abi.md` の仕様どおり）。
- 変更したファイル: `src/runtime/numeric.c`, `src/runtime/numeric.ll`, `src/runtime/math.ll`, `tests/fixtures/rational/Main.tz`, `tests/rational.mjs`, `_features/_completed/GD71-rational-approximate-and-zero-plus-min.md`, `_features/_completed/GD71-appendix-model.md`。

## 対象外

- 定数式。`Rational.approximate` と、有理数と整数の演算は、`const` では今も `E1026` で拒否されます。`src/constants.rs` の `rational_approx_u256`（1994 行）は、`tz_rat_approx_big` の写しですが、定数の `r128` から `r64` への変換と、固定小数点から有理数への変換だけが使い、上限を 1 つしか受け取らないので、変えません。
- 有理数の文字列の解析（GD66）と、書式と文書の食い違い（GD77）。
