# GA61: `benchmarks/run-apps.mjs` の `assertStrictFloatIR` が Homebrew LLVM 23.1.7 の `<2 x double>` `fdiv` 出力で失敗する

| 項目 | 内容 |
| --- | --- |
| ID | GA61 |
| 分類 | 不具合（ベンチマーク検証スクリプトの LLVM バージョン追従） |
| 優先度 | P3（回避策は `TSUZURI_CLANG=/usr/bin/clang` の指定。Apple clang 21.0.0 では通過する） |
| 規模 | S |
| 依存 | [PW07](../../_perfs/_completed/PW07-wave7-general-mechanisms-for-functional-style-parity.md) |
| 後続 | – |
| 関連 | [PW07](../../_perfs/_completed/PW07-wave7-general-mechanisms-for-functional-style-parity.md) |
| 親 | – |
| 状態 | done |
| 起票 | 2026-12-21（PW07 Train 3 計測中に Apple M3 + Homebrew clang 23.1.7 環境で再現） |
| 承認 | 不要（ベンチマーク検査スクリプトの修正。生成コードの IEEE 754 厳密性は維持する） |
| 影響 | LLVM 23 以降の Clang を `TSUZURI_CLANG` に指定した `benchmarks/run-apps.mjs` 実行 |
| 主な影響ファイル | `benchmarks/run-apps.mjs` |
| 再現 | `TSUZURI_CLANG=/opt/homebrew/opt/llvm/bin/clang node benchmarks/run-apps.mjs target/release/tsuzuri --quick` を実行 |

## 現状

- Homebrew LLVM 23.1.7 で `benchmarks/run-apps.mjs` を実行すると、`assertStrictFloatIR` が 64 ビット整数変換（`sitofp`）を除数・全レーン `1.0` を分子とする `<2 x double>` ベクトルおよびスカラーの `fdiv nnan` を許容せず失敗する。
- `TSUZURI_CLANG=/usr/bin/clang`（Apple clang 21.0.0）を指定すると全 11 種目で通過する。

## 完了条件

- LLVM 23.1.7 が生成する `<2 x double>` およびスカラー `double` の `fdiv nnan` が、分子全レーン `1.0` かつ除数が 64 ビット整数から `double` への変換であり、他の fast-math / reassociation フラグを含まない厳密 IEEE 754 命令であることを確認した上で、この条件のみを許容するように `assertStrictFloatIR` を修正する。
- `TSUZURI_CLANG=/usr/bin/clang` および Homebrew LLVM 23.1.7 の双方で `benchmarks/run-apps.mjs` が通過すること。

## 実装と検証（2026-12-23）

### 原因と厳密性の確認

Homebrew Clang 23.1.7 で `benchmarks/apps` の LLVM IR（`apps.ll`）を `-O3 -fPIC -fno-fast-math -ffp-contract=off -Wno-override-module` で最適化・アセンブルし、以下を確認した。

- 最適化後 IR（`apps.optimized.ll`）で fast-math フラグを伴う浮動小数点命令は、以下の `fdiv nnan` の 10 箇所のみだった（分子はすべて `1.0`、除数は同一関数内の `sitofp` の結果）。
  - ベクトル（`<2 x double>`、`splat (double 1.000000e+00)`、除数は `sitofp <2 x i64> %... to <2 x double>`）: 8 箇所（4046〜4049 行、4169〜4172 行）。
  - スカラー（`double`、`1.000000e+00`、除数は `sitofp i64 %... to double`）: 2 箇所（4088 行、4212 行）。
- ARM64 アセンブリ（`apps.s`）では `scvtf.2d` / `fdiv.2d` / `fmul.2d` / スカラー `fadd`（およびスカラーの `scvtf` / `fdiv`）が出力され、FMA・結合再配置・逆数近似命令（`fmadd` / `fmsub` / `fnmadd` / `fnmsub` / `frecpe` / `frsqrte`）は 0 件だった。
- 64 ビット符号付き・符号なし整数から `double` への変換（`sitofp` / `uitofp`）は有限かつ非 NaN であり、`1.0 / ±0.0` は無限大（非 NaN）となるため、これらの `fdiv nnan` に限って IEEE 754 の丸め・無限大・符号付きゼロ・評価順序は維持される。

### 変更内容

- `benchmarks/run-apps.mjs`: `assertStrictFloatIR` の許可条件を関数スコープ内の SSA 型記録（`Map`）へ拡張し、`uitofp` / `sitofp` の `i64 -> double`（負の即値を含む）および `<N x i64> -> <N x double>`（`zeroinitializer` と `splat (i64 ...)` を含む）を除数とし、分子が全レーン `1.000000e+00`（スカラー、`splat`、またはレーン数一致の明示ベクトル定数）の `fdiv nnan` のみを許可するようにした。`fast` / `reassoc` / `ninf` / `nsz` / `arcp` / `contract` / `afn` や `fadd` / `fsub` / `fmul` のフラグは従来どおりすべて拒否する。あわせて出力 JSON の `correctness.native_O0.checks` / `correctness.native_O3.checks_per_language` を固定値 `250` から検証済み `workloads` の `checks.length` 合計（現在 `11 × 25 = 275`）へ変更した。
- `tests/benchmark_apps.mjs`: 既存の `uitofp` テストを保持したまま、43 行目の負例（`sitofp i64 %n to double`、`unproved conversion`）を置換した。`i64 -> f64` は数学的に有限・非 NaN で LLVM 23.1.7 が実際に `apps.optimized.ll` で出力するため、未証明変換の負例は `bitcast i64 %n to double`・`%f = fptrunc double %input to float` を経た `fpext float %f to double`・ベクトル `bitcast <2 x i64> %n to <2 x double>` に変更した。あわせてスカラー／ベクトル `sitofp`・ベクトル `uitofp`・明示定数分子・`zeroinitializer` / `splat (i64 0)` の正例と、全危険フラグ・他演算フラグ・分子不一致・レーン数不一致・スカラー／ベクトル型不一致・関数跨ぎスコープの負例を追加した。
- `_features/_completed/GA61-run-apps-strict-float-ir-llvm23-vector-fdiv.md`: 本チケットを `_completed/` へ移動し、状態を `done` に更新し、`PW07` への相対リンクを修正した。

### 検証結果

- `node tests/benchmark_apps.mjs`: 成功（`benchmark apps strict FP, reference, CLI and optional tool tests passed`）。
- `node scripts/slot.mjs -- env TSUZURI_CLANG=/usr/bin/clang node benchmarks/run-apps.mjs /Users/taz/Documents/github/tsuzuri-lang/target/debug/tsuzuri --quick`: 成功（Apple clang 21.0.0、`strict_f64: true`、native `-O0` 275 件 / native `-O3` 各言語 275 件 / WASM `-O0`・`-O3` 各 275 件通過）。
- `node scripts/slot.mjs -- env TSUZURI_CLANG=/opt/homebrew/opt/llvm/bin/clang node benchmarks/run-apps.mjs /Users/taz/Documents/github/tsuzuri-lang/target/debug/tsuzuri --quick`: 成功（Homebrew clang 23.1.7、`strict_f64: true`、native `-O0` 275 件 / native `-O3` 各言語 275 件 / WASM `-O0`・`-O3` 各 275 件通過）。

### 仕様書・変更ファイル

- `docs/language.md` および `tsuzuri-docs` はユーザー向け言語仕様・CLI・標準ライブラリの変更を伴わないため更新不要。
- 変更ファイル:
  - `benchmarks/run-apps.mjs`
  - `tests/benchmark_apps.mjs`
  - `_features/_completed/GA61-run-apps-strict-float-ir-llvm23-vector-fdiv.md`（`_features/` から移動）
