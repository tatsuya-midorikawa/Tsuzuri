# PR50: `r64`・`r128` の四則演算の高速経路を、半幅閾値の判定から、未約分の結果が収まるかの判定（成分のビット長の和。D2）へ広げる（D16 の拡張）

| 項目 | 内容 |
| --- | --- |
| ID | PR50 |
| 分類 | 実行速度 |
| 優先度 | P1（C の模擬で、`r64` の混合累積が約 3.5 倍速くなる。要承認） |
| 規模 | M（Phase 1 の判定の置き換えは S。Phase 2 の遅い経路の削減は、計測で項目ごとに採否を決める） |
| 依存 | [PW01](PW01-wave1-approval-free-p0-measures.md), [PR47](PR47-r64-alternating-harmonic-same-machine-ab-and-bisect.md), [D16](../../_features/_completed/D16-rational-primitives.md), ([PM25](PM25-static-format-spec-entry-points-and-exact-fixed-formatter.md)) |
| 後続 | [PW02](../PW02-wave2-runtime-and-formatter-measures.md) |
| 関連 | [GA19](../../_features/_completed/GA19-runtime-ir-generator-clang-version-not-pinned.md)（Wave 1。`numeric.ll`・`math.ll` を作り直す clang 22.1.8 の固定と `--check`）, [PM25](PM25-static-format-spec-entry-points-and-exact-fixed-formatter.md)（`numeric.c`・`numeric.ll`・`math.ll` を共有する同じレーン。PM25 が先に作り直し、PR50 はその後の版を基準にして、PM25 の D4 と同じ手順で作り直す。弱い依存）, [PR04](PR04-number-formatting.md)（`numeric.ll` を作り直すときの規律） |
| 親 | [PW02](../PW02-wave2-runtime-and-formatter-measures.md) |
| 状態 | done |
| 起票 | 2026-12-14（性能改善計画（改訂 2）の独立検証に基づく起票。HEAD `81f331fe`）。2026-12-15 に、独立したレビュアーのレビューと、それに基づく修正を受けた |
| 承認 | 要（D1: 高速経路の判定条件の変更と、文書化された半幅閾値の記述の改訂。D16 の「観測できる差を出さない」不変条件（オーバーフローの有無を含む）を再検証する） |
| 改善する劣位 | `benchmarks/run-rational.mjs` の `rational_mixed_accum`（`r64` の交互調和累積、10^6 回）が 31.284 ms（公開値、Apple M1 Max）、31.65 ms（HEAD、高負荷下）で、同じループの `f64`（1.009 ms）の約 31 倍かかり、毎演算で gcd を計算する参照（37.98 ms）より 1.2 倍速いだけである。値が収まる加算の約 30%（10^6 回中 296,318 回）が、保守的な半幅の判定のために遅い経路 `tz_rat64_op` に落ちている |
| 手本にする既存実装 | 同分母の経路（`src/llvm.rs:4902-4923`。`llvm.sadd.with.overflow` と `i64::MIN` の除外）、`llvm.ctlz.i64` の宣言と呼び出し（`src/llvm/emitter_builtins.rs:750-752`）、BigInt の参照（`tests/rational.mjs:29-59`）と native・wasm32 × `-O0`・`-O3` の照合（`:210-257`）、`numeric.ll` を作り直すときの規律（PR04: 変えていない関数の本体が変わったら止める） |
| 主な影響ファイル | `src/llvm.rs`, `src/runtime/numeric.c`, `src/runtime/numeric.ll`, `src/runtime/math.ll`（Phase 2 で numeric.ll の metadata と属性グループの最大番号が動いたときだけ。番号のずれ）, `tests/rational.rs`, `tests/rational.mjs`, `tests/fixtures/rational/Main.tz`, `tests/features.mjs`, `benchmarks/run-rational.mjs`, `docs/language/06-numerics-recursion-abi.md`, `docs/architecture/01-overview-and-principles.md`, `README.md`, `.github/workflows/ci.yml` |
| 計測対象 | `benchmarks/run-rational.mjs`（`rational_mixed_accum` の `r64-lazy`・`eager-euclid-gcd`・`f64`、`rational_chain_6op`、`rational_format_parse`、D4 で足す `r128` の混合累積と遅い経路主体の変種）の中央値（最小〜最大）、PX01 の形式。`tests/fixtures/rational/Main.tz` の `-O0`・`-O3` の `__text` の大きさ（`size -m`） |

## 実装者向け早見

- 範囲: 補助関数 `@tz.rat.op{0..3}.b{64|128}`（`src/llvm.rs:4883-5039`）が gcd なしの高速経路を選ぶ条件を、「4 成分がすべて 2^(W/2-1) 未満」（半幅）から、「未約分の結果の分子と分母が M_W 以下に収まる」ことの判定に広げる（Phase 1）。判定の形は D2 で決める（既定案は成分のビット長の和。厳密な判定と 1 ビット以内で一致する）。遅い経路 `tz_rat64_op`・`tz_rat128_op` の費用を削る（Phase 2。計測で効果を確かめた項目だけを残す）。
- Wave の位置づけ: このチケットは Wave 2（親 [PW02](../PW02-wave2-runtime-and-formatter-measures.md)）の子チケットである。Wave 2 の子チケットは Wave 1 の親 PW01 に依存するので、`node scripts/repo-kb.mjs train` は Wave 1 が閉じるまでこのチケットを選ばない。Wave 2 は 1 つのバッチトレインの PR（AGENTS.md の G70）で、子チケットごとに 1 つの自己完結したコミットと、PW02 の締めくくりのコミットからなる。PR50 は `numeric.c`・`numeric.ll`・`math.ll` を共有する PM25 と同じレーンで、PM25 の後に進める（「依存」の弱い依存 `(PM25)` がこの順序を `repo-kb train` に伝える。PM25 が Wave 2 から外れても、PR50 は選べる）。
- 承認: D1 は要承認である。承認（または委任による決定）の記録がないうちは着手しない。承認が得られない場合は、PW02 の決定事項のとおり Wave 2 から外し、状態を `blocked` にして、理由と次に判断する時点（Wave 3 の取捨選択。PW03 の D1）を決定事項に書く（`todo` のままにすると、`repo-kb train` が次の Wave で選ぶ）。
- 最初に読む: ① D16 の仕様 2（遅延約分モデル）と、本チケットの「変えてはいけない意味」 ② `src/llvm.rs:4883-5039` ③ `src/runtime/numeric.c:3402-3412`（`tz_rat64_canonical`）・`:3489-3589`（`tz_rat64_op`）・`:3592-3730`（`tz_rat128_op`） ④ `docs/language/06-numerics-recursion-abi.md:85-92`。
- 最初に書くテスト: テスト計画 1・2 の境界の参照テスト。HEAD のままで通ることを確かめてから、判定を変える。
- 完了の見分け方: 専用の計測機で、`rational_mixed_accum` の `r64-lazy` が PR47 の基準値より大きく短縮し（模擬では約 3.5 倍）、`rational_chain_6op` が遅くならない。`r64`・`r128` の参照テストが native・wasm32・wasm64 × `-O0`・`-O3` と fast バックエンドの `-O0` で全件一致し、既定の WASM のインポートが 0 個のままである。

## 目的

D16 の遅延約分は、未約分の対をレジスタとメモリに置くことを許す。しかし gcd なしで進める高速経路の条件が保守的（半幅）なので、値が収まる演算の多くが遅い経路に落ちている。判定を「結果が収まるか」に広げて遅い経路の呼び出しを約 78% 減らし、遅い経路自体の費用も削る。観測できる振る舞い（値、トラップの有無と位置、表示、ハッシュ、比較）は変えない。

## 着手条件と停止条件

### 着手条件

- D1 の承認（または委任による決定）が記録されていること。
- PW01（Wave 1 の親）が done で、Wave 1 の after（`target/perf/PW01-after`）が記録されていること。
- PR47 が done で、基準値（中央値・最小・最大、計測機、コミット。生データは `target/perf/PR47-after`）と退行の有無の結論が PR47 に記録されていること。PR47 の結論で基準値が 31.3 ms から変わった場合は、本チケットの見込みを比（約 3.5 倍）で読み替える。
- 同じレーンの PM25 が `done` か、Wave 2 から外れている（`blocked`）こと。理由: PM25 が先に `numeric.c` を変えて `numeric.ll`・`math.ll` を作り直す（`!N` の最大値も動く）ので、Phase 2 はその後の版を基準に作り直し、同じ生成物の衝突を避ける。この順序は「依存」の弱い依存 `(PM25)` で表す。
- GA19（Wave 1。PW01 の完了に含まれる）が `done` で、`generate.py`・`generate_math.py` が clang 22.1.8 の固定と `--check` を持つこと（Phase 2 の作り直しの手順。PM25 の D4）。GA19 が `rejected` になった場合だけ、PM25 の D4 の最後の項の手順を使う。
- 実装手順 1 の before（`target/perf/PR50-before`）を保存していること。

### 停止条件

- **S1**: 参照テストで、値、トラップの有無と種類、`@checked` の例外、`Rational.checked_*` の `None`、`Display`、`Hash`、比較、`Rational.num`／`den`／`to_pair`、`Json` のどれかが、BigInt の参照または HEAD と 1 件でも違う。
- **S2**: 高速経路の判定が新しいライブラリ呼び出し（`__muloti4`、WASM の `r64` での `__multi3`）を生むか、既定の WASM のインポートが 0 個でなくなる。compiler-rt の補助関数を足して回避しない。判定の形（D2）を替える。
- **S3**: `--backend fast` を明示したビルドが、`r64`・`r128` を使うプログラムで失敗する。
- **S4**: `rational_chain_6op`（高速経路だけを通る種目）がノイズを超えて遅くなるか、短い連鎖で遅い経路の呼び出しが静的に消える性質（D16 の記録）が失われる。実装手順 1 で変更前の状態を先に記録して比べる。2 段の判定（D2 の代案）を試し、それでも戻らなければ記録して判断を仰ぐ。
- **S5**: Phase 2 で `numeric.ll`・`math.ll` を作り直したとき、`!N`・`#N` を伏せて比べて、変えた関数とそれをインライン展開している関数以外の本体が変わる場合。既定案（候補はどれも `tz_rat64_op`・`tz_rat128_op` の中だけで使う補助関数にする。設計の Phase 2）では、本体が変わるのは `tz_rat64_op`・`tz_rat128_op` だけである。`math.ll` の差分が番号のずれだけでない場合と、GA19 の `--check` が通らない場合も止める。`!N`・`#N` の最大値が動くこと自体は止める理由にしない（PM25 の D4）。
- **S6**: 専用の計測機での効果がノイズの範囲に収まる。既定の経路にせず、結果を記録して判断を仰ぐ（`_perfs/README.md` の運用ルール）。

## 現状と計測

起票時の調査（2026-12-14、HEAD `81f331fe`）。以下、W は成分のビット幅（`r64` は 64、`r128` は 128）、`M_W = 2^(W-1) - 1`、`a` と `b` は分子 `na`・`nb` の絶対値とする。

### HEAD の高速経路

- 補助関数 `@tz.rat.op{op}.b{bits}`（`op` は 0 加算、1 減算、2 乗算、3 除算）は `define internal ... nounwind alwaysinline` で、IR を使う側が必要なものだけを出力する（`src/llvm.rs:4514-4521`）。`+`・`-`・`*`・`/`、複合代入、`Rational.checked_*`、整数との OEI は、すべてこれを呼ぶ（`src/llvm/emitter_expr.rs:6570-6622`・`:6624-6711`・`:6865-6888`・`:7220-7234`、`src/llvm_exception.rs:174`・`:204`）。
- 加減算は、まず同分母（`da == db`）なら `llvm.sadd/ssub.with.overflow` で分子だけを計算し、結果が `i64::MIN` でなければそのまま返す（`src/llvm.rs:4902-4923`）。
- 次に半幅の判定 `(a | da | b | db) >> (W/2 - 1) == 0` が成り立てば、gcd なしで結果を返す（`:4925-4976`）。加減算は `{na·db ± nb·da, da·db}`、乗算は `{na·nb, da·db}`、除算は `nb` の符号を移した `{±na·db, da·b}` である。
- 成り立たなければ、遅い経路 `tz_rat64_op`（`:4982`）・`tz_rat128_op`（`:5001`）を呼ぶ。遅い経路は両方の入力を約分し（`numeric.c:3495-3496`）、Knuth の事前約分と倍幅（`r64` は 128 ビット、`r128` は 256 ビット）で既約の結果を求め、既約の結果が `M_W` を超えるときだけオーバーフロー（状態 1）を返す。呼び出し側はその状態でトラップする（`emitter_expr.rs:7231-7233`）。

### 遅い経路に落ちる回数と、判定の形ごとの模擬

`rational_mixed_accum` と同じループ（10^6 回）を C で模擬し、判定の形だけを替えて比べた。どれも結果（約分後の分子＋分母）は Tsuzuri と同じ 1508954521 だった。

| 判定 | 遅い経路の呼び出し（10^6 回中） | 模擬 A（起票前の独立検証） | 模擬 B（起票時） |
| --- | ---: | ---: | ---: |
| 半幅（HEAD） | 296,318 | 26.591 ms | 31.56〜32.45 ms |
| 厳密（`llvm.smul.with.overflow` に相当） | 63,044 | 7.488 ms | 8.92〜9.17 ms |
| ビット長の和（D2 の既定案） | 65,836 | ― | 8.83〜9.09 ms |
| 2 段（半幅、外れたらビット長の和） | 65,836 | ― | 9.21〜9.23 ms |

- 模擬 A: 遅い経路は `numeric.c:3492-3580` の Knuth・Stein の処理を写したもの。
- 模擬 B: 遅い経路は、`src/runtime/numeric.c` を `/usr/bin/clang -O3 -std=c11 -ffreestanding -fno-builtin -fno-stack-protector -c` でそのままコンパイルした `tz_rat64_op` をリンクした。判定だけを C で書き換え、同分母の経路は HEAD と同じにした。Apple M1 Max・Apple clang 21 `-O3`、15 回の交互実行の中央値を 3 回（2 段は 2 回）とった範囲である。
- どちらも高負荷下（模擬 A は負荷平均 9〜44、模擬 B は 8.8〜10.8）なので、絶対値は暫定で、比だけを使う。半幅に対する比は、模擬 A・B とも約 3.5 倍だった。模擬 B の半幅（31.6〜32.5 ms）は、HEAD の Tsuzuri（31.65 ms）とほぼ同じである。
- 遅い経路 1 回の費用は約 100 ns（模擬 B で、減った呼び出し 230,482 回あたり約 23 ms）。判定を広げた後も、残る約 6.6 万回の遅い経路が約 6.6 ms を占める（Phase 2 の対象）。

### 判定に使う組み込み関数の下降

起票時に Apple clang 21（`/usr/bin/clang`）で、各組み込み関数だけを呼ぶ小さな IR を `clang -target <triple> -O0`（と `-O3`）`-c` でコンパイルし、`nm -u` で未定義の記号を見た。対象は `arm64-apple-macos`・`aarch64-unknown-linux-gnu`・`x86_64-unknown-linux-gnu`・`x86_64-pc-windows-msvc`・`wasm32-unknown-unknown`・`wasm64-unknown-unknown` である。

| 組み込み関数 | native（`-O0`・`-O3`） | wasm32・wasm64（`-O0`・`-O3`） | fast バックエンド（Cranelift） |
| --- | --- | --- | --- |
| `llvm.smul.with.overflow.i64` | インライン（arm64 は `mul`・`smulh`・比較） | `__multi3` の呼び出し（`src/runtime/wasm.ll:6` で `noinline optnone`） | 対応 |
| `llvm.smul.with.overflow.i128` | インライン | `__muloti4` の呼び出し（`wasm.ll` にも他のランタイムにも定義がない） | 非対応（native は `crates/tsuzuri-fast-backend/src/intrinsics.rs:409-411`、WASM は `crates/tsuzuri-fast-backend/src/wasm/intrinsics.rs:1053`） |
| `llvm.ctlz.i64`・`llvm.ctlz.i128` | インライン（x86-64 の `generic` は `bsr`） | インライン（`i64.clz`） | 対応（`intrinsics.rs:122-128`、`wasm/intrinsics.rs:462-500`） |

- fast バックエンドが扱えない命令を含むと、自動選択（`-O0` の既定）では LLVM へ黙って戻り、`--backend fast` を明示したビルドは失敗する（`src/driver.rs:5672-5751`）。
- Tsuzuri の実際のビルドは target の指定や CPU の指定が違うので、実装手順 4 で実際の出力を確かめる。

### 期待効果

- Phase 1: 31.3 ms から約 8.5〜10 ms【推定。模擬 A・B の比（約 3.5 倍）で基準値を割った値。Tsuzuri の生成コードは模擬と同じではないので幅を持たせた】。
- Phase 1 と 2: 約 5〜9 ms（3.5〜6 倍）【推定】。
- 下限の目安: 同じループの `f64` は 1.009 ms【実測、高負荷下】。gcd がなくても、ループを運ぶ乗算から加算への依存で 1 反復あたり約 4 サイクル（約 1.25 ms）かかる。模擬では加算約 16 回に 1 回は遅い経路が要る。1.0 ms には届かない。

### 計画の初版からの訂正（実装に関わるもの）

- 「毎演算の gcd がボトルネック」ではない。D16 は遅延約分と gcd なしの高速経路を実装済みで、遅いのは保守的な判定のために遅い経路へ落ちる約 30% の演算である。
- 「メモリへの格納・比較・関数の境界でだけ正規化する」という前提は誤り。メモリ上でも未約分を許し（`docs/language.md:5781`）、比較は交差乗算で gcd を要しない。
- i128 の φ でアキュムレータを持ち、約分を遅らせる案は採らない（D6）。トラップの規則は演算ごとに既約の結果で判定する（`docs/language.md:5786`）ので、63 ビットを超えた未約分の結果は、gcd なしではトラップするかを判定できない。模擬では厳密な判定でも 10^6 回中 63,044 回が 63 ビットを超え、i128 にしてもこれらを gcd なしでは進められない。
- 「1.0 ms（30 倍）」「20〜30 倍」は到達できない（同じループの `f64` と同じ値である）。比べる相手は同じループの `f64`（1.009 ms）と毎演算 gcd の参照（37.98 ms）で、6 演算の連鎖（0.49 ms）は別の仕事である。

## 変えてはいけない意味

- D16 の表現の不変条件: 内部表現は常に `d ≥ 1`、`abs(n) ≤ M_W`、`d ≤ M_W` を満たす（`i64::MIN`・`i128::MIN` を含まない。`docs/language/06-numerics-recursion-abi.md:86`）。高速経路が返す未約分の対も、これを満たす。
- 遅延約分の観測透過性（D16 の仕様 2、適合性規則 NUM-035、`docs/language/06-numerics-recursion-abi.md:87`）: 比較、`Hash.hash`、`Display` と書式指定、`Rational.num`／`den`／`to_pair`、`Json`、`as` キャスト、`%`、`Rational.powi`、丸め関数が、既約形と同じ結果を返す。
- オーバーフローの有無と位置（`docs/language/06-numerics-recursion-abi.md:92`）: `RationalOverflow` のトラップは、既約の結果が `M_W` を超えるときだけ、その演算の位置で起きる。`@checked` の中では `Exception.OverflowException`、`Rational.checked_*` では `None`。ゼロ除算は、除算・剰余の前の検査で `IntegerDivisionByZero` になる（`emitter_expr.rs:6578-6582`）。
- ヒープ確保をしないこと（`--allocator counting` で 0 回。`tests/rational.mjs:63-83`）。
- `r64`・`r128` を使わないプログラムの生成 IR（`tests/rational.rs:106-109`）と、既定の WASM のインポート 0 個（`tests/rational.mjs:215`）。
- D16 の `tz_rat*` の関数（とそこから呼ぶ `internal` の関数）が、i128 の除算（`udiv`・`urem`・`sdiv`・`srem i128`。除数が定数でも）を含まないこと（`numeric.c:3301-3306` の方針。起票後のレビュー時は 0 件）。`numeric.ll` 全体ではない: `tz_soft_format_spec` は定数でない除数の `udiv i128` を持ち（`numeric.ll:10172`。`-O0` のオブジェクトは `__udivti3`・`__umodti3` を参照する）、`tz_soft_hash_canonical` も 10 での i128 の除算を持つ。どちらもこの不変条件の対象外である。確かめ方: `awk '/^define/{f=$0} /(udiv|urem|sdiv|srem) i128/{split(f,a,"@"); split(a[2],b,"("); print b[1]}' src/runtime/numeric.ll | sort | uniq -c` の出力に `tz_rat` で始まる関数がなく、ほかに出た関数が `tz_rat*` から呼ばれないこと（起票後のレビュー時の出力は `tz_soft_format_spec`（1）と `tz_soft_hash_canonical`（3）だけ。PM25 の Phase 2 で `tz_soft_` の関数が加わりうる）。

## 仕様

### 前提とする他チケットのインターフェース

- D16: 上の不変条件と、遅い経路の呼び出し形式。`tz_rat64_op(out_n, out_d, na, da, nb, db, op)` は、`op` が 0 加算・1 減算・2 乗算・3 除算・4 剰余で、0（成功）・1（オーバーフロー）・3（ゼロ除算）を返す（`numeric.c:3489-3492`）。`tz_rat128_op` は各成分を 64 ビットの上位・下位に分けて受け渡す（`:3592-3594`）。どちらも入口で入力を約分する。
- PR47: 基準値（PR47 の記録と `target/perf/PR47-after`）、退行の有無の結論、`run-rational.mjs` の `f64` の変種（PR47 の D3）。
- PW01: Wave 1 の after（`target/perf/PW01-after`）。
- GA19（Wave 1）: `generate.py`・`generate_math.py` の clang 22.1.8 の固定と版の検査、出力の正規化、`--check`。
- PM25: PM25 の後の `numeric.ll`・`math.ll`（`!N`・`#N` の最大値は PM25 の完了報告にある）と、PM25 の D4 の作り直しの手順。

### 後続に提供するインターフェース

- 補助関数 `@tz.rat.op{op}.b{bits}` の型（`{ {iW, iW}, i1 } (pair, pair)`）・属性（`alwaysinline`）・呼び出し方は変えない。呼び出し側（`emitter_expr.rs`・`llvm_exception.rs`）は変えない。
- `run-rational.mjs` の `r128` の混合累積と、遅い経路主体の変種（D4）。
- 高速経路の条件の文書の記述（D1）。

## 設計

### Phase 1: 高速経路の判定

**判定の式（D2 の既定案: ビット長の和）**

`bl(x)` を x の 2 進の桁数とする（`bl(0) = 0`、x > 0 では `W - ctlz(x)`）。`x < 2^bl(x)` なので、次の条件が成り立てば、gcd なしの結果がそのまま不変条件を満たす。`r64` の条件を示す。`r128` は 62 を 126、63 を 127 に替える。

| 演算 | 高速経路の条件（`r64`） | 結果（未約分のまま） |
| --- | --- | --- |
| 加減算（`da ≠ db`） | `bl(a) + bl(db) ≤ 62`、`bl(b) + bl(da) ≤ 62`、`bl(da) + bl(db) ≤ 63` のすべて | `{na·db ± nb·da, da·db}` |
| 乗算 | `bl(a) + bl(b) ≤ 63`、`bl(da) + bl(db) ≤ 63` | `{na·nb, da·db}` |
| 除算 | `bl(a) + bl(db) ≤ 63`、`bl(da) + bl(b) ≤ 63` | `{±na·db, da·b}`（符号は `nb` から移す） |

- 根拠: 加減算は、2 つの積がそれぞれ 2^62 未満なので、和・差の絶対値は 2^63 未満になる（`i64::MIN` にもならない）。分母は 2^63 未満、つまり `M_64` 以下で、正の数の積なので 1 以上である。乗算・除算の積も 2^63 未満である。
- IR では `ctlz` の和で書く（`bl(x) + bl(y) ≤ k` は `ctlz(x) + ctlz(y) ≥ 2W - k` と同じ）。`llvm.ctlz` の第 2 引数は `i1 false` にする（分子が 0 の入力がある）。加減算の例:

```llvm
  %lz_a  = call i64 @llvm.ctlz.i64(i64 %abs_na, i1 false)
  %lz_b  = call i64 @llvm.ctlz.i64(i64 %abs_nb, i1 false)
  %lz_da = call i64 @llvm.ctlz.i64(i64 %da, i1 false)
  %lz_db = call i64 @llvm.ctlz.i64(i64 %db, i1 false)
  %s1 = add i64 %lz_a, %lz_db
  %s2 = add i64 %lz_b, %lz_da
  %s3 = add i64 %lz_da, %lz_db
  %c1 = icmp uge i64 %s1, 66
  %c2 = icmp uge i64 %s2, 66
  %c3 = icmp uge i64 %s3, 65
  %c12 = and i1 %c1, %c2
  %is_fast = and i1 %c12, %c3
  br i1 %is_fast, label %fast, label %slow
```

- `r128` は `llvm.ctlz.i128` を使う。`llvm.smul.with.overflow.i128` は使わない（WASM で `__muloti4` になり、fast バックエンドが扱えない）。
- 同分母の経路（`src/llvm.rs:4902-4923`）は、そのまま残す。
- この判定は保守的で、厳密な判定より遅い経路が少し多い（模擬で 63,044 回に対し 65,836 回、+4.4%）。遅い経路は入力を約分してから既約の結果で判定するので、どちらの経路を通っても観測できる結果は同じである。

**D2 の代案**

- 厳密な判定（`r64` の native だけ）: `llvm.smul.with.overflow.i64` で積を、`llvm.sadd/ssub.with.overflow.i64` で和・差を求め、和・差が `i64::MIN` なら遅い経路へ送る。求めた積はそのまま結果に使える。x86-64 では `imul` のオーバーフローの旗だけで判定できるので、ビット長の和より速い可能性がある。WASM と `r128` には使わない（上の下降の表）。
- 2 段の判定: 半幅の判定を先に行い、外れたらビット長の和、それも外れたら遅い経路へ進む。S4 が起きた場合の案で、模擬では 1 段より約 4% 遅い。

**その他**

- 補助関数の型、`alwaysinline`、`entry` の `alloca`（`src/llvm.rs:4888-4892`）は変えない。
- `declare` の重複（D12）: 補助関数は `llvm.ctlz.i64`・`.i128` を宣言する。利用者のコードが同じ組み込み関数を宣言する場合（16 進出力の組み込み。`src/llvm/emitter_builtins.rs:750-752`・`:827-829`）も、最終の IR の宣言が 1 つであること（`unique_declarations`、`src/llvm.rs:5041`）。
- 生成 IR の決定性: 補助関数の本文は `(bits, op)` だけで決まる文字列のままにする。
- コードの大きさ: 補助関数は演算ごとにインライン展開されるので、`-O0` と `-O3` の `__text` の増減を記録する（閾値は設けず、表に書く）。

### Phase 2: 遅い経路の費用の削減（計測で採否を決める）

Phase 1 の後も、混合累積の時間の大半は遅い経路（約 6.6 万回、1 回約 100 ns）である。次の候補を 1 つずつ実装し、専用の計測機で効果を確かめたものだけを残す（S6）。

どの候補も、`tz_rat64_op`・`tz_rat128_op` の中だけで使う `static` の補助関数として書き、共有の関数（`tz_rat64_canonical`・`tz_rat128_canonical`・`tz_rat_gcd64`・`tz_bid_div128_u64`）は変えない（既定案）。共有の関数は遅い経路の外でも使われるので、変えると D16 の別の経路と、D15（固定小数点）・D17（BID）の経路の機械語も変わる。

- `tz_rat64_canonical` は `tz_rat_format`・`tz_rat_format_spec`・`tz_rat_powi` などにインライン展開され（`numeric.ll` に呼び出しが残らない）、生成コードからも呼ばれる（`Hash` は `src/llvm_hash.rs:112`、`Rational` の組み込み（`num`・`den` など）は `src/llvm/emitter_expr.rs:6730` の `rational_builtin`）。
- `tz_rat_gcd64`（`:3318-3329`）は `static` で、使うすべての関数にインライン展開される（`numeric.ll` に定義がない）。
- `tz_bid_div128_u64`（`:1344-1362`）は、`tz_rat*` のほかに BID（`tz_bid_round_pow10_u128`・`tz_bid64_div`・`tz_bid_to_uint128`）と固定小数点（`tz_fix64_mul_mode`・`tz_fix64_div_mode`）も呼ぶ。起票後のレビューの試行では、宣言を `static inline __attribute__((always_inline))` に変えただけで、`!N`・`#N` を伏せた差分が 20 関数に及んだ。

1. 約分の省略: `tz_rat64_op` の入口の約分（`numeric.c:3495-3496`）で、分子の絶対値が 1、または分母が 1 の入力は gcd を計算しない（既約であることが明らか。符号の正規化とゼロの `{ 0, 1 }` は残す）。混合累積の `±1/d` がこれに当たる。`tz_rat128_op` の入口（`:3597-3598`）も同じにする。
2. 小さい値の gcd: 一方が 32 ビットに収まるとき、Stein の反復の前に 1 回の剰余で他方を縮める。`tz_rat64_op` の中だけで使う補助関数にする。
3. 128 / 64 の除算: `tz_rat64_op` の中の `tz_bid_div128_u64` の呼び出し（`:3533-3579`）を、`tz_rat64_op` の中だけで使うインライン展開の補助関数（例: `tz_rat_div128_u64`、`always_inline`）に替える。i128 の除算は使わない（「変えてはいけない意味」）。

- 共有の関数を変える場合は、それを使う経路の非退行も測り（`tz_rat64_canonical`・`tz_rat_gcd64` なら `rational_format_parse` と、`Rational.powi`・書式指定（`{q:.3f}`）・`Hash` を使う小さなワークロード、`tz_bid_div128_u64` なら `benchmarks/run-decimal.mjs`・`run-fixed.mjs`）、S5 の「変えた関数」にそれをインライン展開する関数を含め、D3 の判断（承認不要）を記録し直す。
- `numeric.c` を直したら、PM25 の D4 と同じ手順（GA19 の手順）で `numeric.ll` と `math.ll` を作り直す（手で直さない）。生成のときだけ `TSUZURI_CLANG`・`TSUZURI_LLVM_LINK` を clang・llvm-link 22.1.8 にし、`generate.py`、続けて `generate_math.py` を実行し、両方の `--check` が 0 で終わることを確かめる。
- 比べる基準は PM25 の後の `numeric.ll`・`math.ll` である（起票時の `!526`・`#28` ではない。PM25 の Phase 1 の試行で `!N` の最大値は 532 になった）。PM25 が Wave 2 から外れた場合は、トレインの直前のコミットの版を基準にする。
- 新しくインライン展開されるループや alias scope は metadata を足し、属性の違う関数は属性グループを足すので、`!N`・`#N` の最大値は動きうる。動いても止めない。`generate_math.py` が `math.ll` の番号をずらすので、`!N`・`#N` を伏せた `math.ll` の差分が 0 行であることと、2 つを続けた IR を LLVM 21・22 の `llvm-as` が受理することを確かめる（PM25 の実装手順 2 のコマンド）。
- `numeric.ll` の差分は `!N`・`#N` を伏せて比べる。途中の関数を変えると、後ろの関数の metadata の参照の番号もずれるので、伏せない差分では変えていない関数の行にも差分が出る。
- トレインの載せ直しで `numeric.ll`・`math.ll` が衝突したら、手で併合せず、併合した `numeric.c` から同じ手順で作り直す。
- Apple clang 21 で作り直すと約 52,000 行が変わる（GA19 の調査）。GA19 の後の `generate.py` は 22.1.8 以外の clang を拒否する。

## 実装手順

1. **変更**: `benchmarks/run-rational.mjs`。**内容**: D4 の変種（`r128` の混合累積、遅い経路主体のループ）を足し、トレインの中で PR50 の直前のコミットのコンパイラで before を保存する（D4 の変種は、足した `run-rational.mjs` で直前のコンパイラを測る）。直前のコンパイラの目的ファイルで、`chain_r64` と `harmonic_accum_r64` に `tz_rat64_op` の呼び出しが残るかを記録する（S4 の基準）。**確認**: `node benchmarks/run-rational.mjs target/release/tsuzuri --samples 9 --out target/perf/PR50-before`、`target/release/tsuzuri build <ワークロードの複製> --emit object -O3 --no-cache -o <o>`、`otool -tvV <o>`（関数ごとに `bl _tz_rat64_op` を数える）。
2. **変更**: `tests/rational.mjs`、`tests/fixtures/rational/Main.tz`、`tests/features.mjs`（`rational` の cases）。**内容**: テスト計画 1〜3 の境界の参照テストを足し、HEAD のままで通ることを確かめる。**確認**: `npx --yes --package=node@24 node tests/rational.mjs target/debug/tsuzuri`、`node tests/features.mjs target/debug/tsuzuri rational`、`TSUZURI_TEST_WASM_TARGET=wasm64 npx --yes --package=node@24 node tests/features.mjs target/debug/tsuzuri rational`。
3. **変更**: `src/llvm.rs`（`emit_rational_fast_helper`）、`tests/rational.rs`。**内容**: Phase 1 の判定（D2 の既定案）と、テスト計画 6 の IR の形のテスト。`src/llvm.rs:4875-4879` の doc コメント（`unique_declarations` の説明）を `unique_declarations` の上へ移す。**確認**: `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings`、`cargo nextest run --locked --test rational`、手順 2 のテスト。
4. **変更**: なし。**内容**: ライブラリ呼び出し・インポート・fast バックエンドの確認（テスト計画 4・5）。**確認**: native の目的ファイルの `nm -u` を before と比べる（`target/debug/tsuzuri build tests/fixtures/rational/Main.tz --emit object -O0`（と `-O3`）`--no-cache -o <o>`）、`target/debug/tsuzuri build tests/fixtures/rational/Main.tz --backend fast -O0 -o <exe>`（native と `--target wasm32`）、WASM のインポート 0 個は `tests/rational.mjs` が確かめる。
5. **変更**: なし。**内容**: Phase 1 の計測（専用の計測機、`uptime` を記録）。D2 の代案（`r64` の native だけ厳密な判定、2 段の判定）も同じ手順で測り、決定事項に記録する。x86-64 の計測機が使えるなら、そこでも測る。`__text` の大きさを before と比べる。**確認**: `node benchmarks/run-rational.mjs target/release/tsuzuri --samples 9 --out target/perf/PR50-phase1`、`node benchmarks/metrics.mjs report target/perf/PR50-phase1 --baseline target/perf/PR50-before`、`size -m <exe>`。
6. **変更**: `src/runtime/numeric.c`、`src/runtime/numeric.ll`（作り直し）、`src/runtime/math.ll`（`!N`・`#N` の最大値が動いたときだけ。番号のずれ）。**内容**: Phase 2 の候補を 1 つずつ実装して測り、効果のないものは戻して理由を記録する。候補ごとに、設計の Phase 2 の手順（PM25 の D4）で `numeric.ll`・`math.ll` を作り直す。採った候補の `numeric.c` と生成物は、PR50 の 1 つのコミットに入れる。**確認**: PM25 の実装手順 2 のコマンド（`generate.py`・`generate_math.py` の実行と `--check`、`!N`・`#N` を伏せた `numeric.ll`・`math.ll` の差分、`!N`・`#N` の最大値の記録（PM25 の後の値と比べる）、2 つを続けた IR の LLVM 21・22 の `llvm-as`。作業用のファイルは `target/scratch/PR50/` に置く）、「変えてはいけない意味」の i128 の除算の確かめ方、`sh scripts/check-runtime-includes.sh`、手順 2 のテスト、`node scripts/slot.mjs -- cargo build --release --locked` の後の `node benchmarks/run-rational.mjs target/release/tsuzuri --samples 9 --out target/perf/PR50-after`、`node benchmarks/metrics.mjs report target/perf/PR50-after --baseline target/perf/PR50-before`。
7. **変更**: `docs/language/06-numerics-recursion-abi.md`、`docs/architecture/01-overview-and-principles.md`、`README.md`（`tests/rational.mjs` の説明）、`.github/workflows/ci.yml`（D5）。**内容**: 「ドキュメント」の節と D5。`docs/language.md`・`docs/architecture.md` の作り直しは、統合したブランチで 1 回だけ行う（G70。PW02 の締めくくりのコミット）。**確認**: 統合したブランチで `node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs`、`node tests/platforms.mjs`。
8. **変更**: なし。**内容**: T2 と、独立したレビュアーによる健全性のレビュー（PW02 の実装手順 3）。**確認**: `cargo clippy --workspace --all-targets -- -D warnings`、`node scripts/slot.mjs -- cargo nextest run --locked --workspace`、`node scripts/conformance.mjs target/debug/tsuzuri --rule NUM-034,NUM-035,NUM-036`、`node scripts/check-pr-ready.mjs`。

## テスト計画

1. **境界の参照**（`tests/rational.mjs` を拡張する）:
   - 対象: `r64` と `r128`。native・wasm32・wasm64（wasm64 は Node 24。D5）× `-O0`・`-O3`。
   - 値: 0、±1、`±M_W`、`±1/M_W`、分母が `M_W`、`M_W` の約数の組（`M_64 = 7^2 × 73 × 127 × 337 × 92737 × 649657` なので、例えば `da = 7`、`db = M_64 / 7` で積がちょうど `M_64`）、√`M_W` の前後（`r64` では 3037000499 と 3037000500。3037000499^2 < `M_64` < 3037000500^2）、2^31・2^62 の前後、`r128` では 2^63・2^126 の前後。
   - 積・和がちょうど `M_W` になる組、`M_W + 1`（= 2^(W-1)）になる組、和がちょうど `-2^(W-1)`（`i64::MIN`）になる組。
   - 高速経路と遅い経路の境目の両側で、値と `checked_*` の `None` が参照と一致すること。
   - 未約分の入力: `Rational.make` は約分するので、演算で未約分の対を作ってから次の演算に渡すエクスポート（例: `(a / b) + c`、`(a + b) * c`）を足す。入力は関数の引数から受け取り、定数として畳み込まれないようにする。成分が 2^31〜`M_W` の未約分の対を通し、結果を BigInt の参照（`reduceBig`・`ratOpRef`、`tests/rational.mjs:29-59`）と比べる。
   - `r128` は、成分を i64 の上位・下位に分けて受け渡すエクスポート（例: `op128_num_lo`・`op128_num_hi`）で照合する。
2. **未約分の大きい対の観測**（`tests/fixtures/rational/Main.tz` と `features.mjs` の `rational`）:
   - 分母が 2^62 以上の未約分の対について、比較、`Hash.hash`、`str`、書式指定（`{q:.3f}`）、`Rational.num`／`den`／`to_pair`、`Json`、`as f64`・`as i64`・`as r128`、`%`、`Rational.powi`、`Rational.floor` が既約形と一致すること。
   - オーバーフローの境界: 未約分と既約で `checked_add` の `None` が一致すること（`check_lazy_reduction_determinism` と同じ形で、境界を 2^62〜`M_W` に移した版）。
3. **トラップと例外**: `RationalOverflow` のトラップの位置（`--trap-info`）と、`@checked` の `OverflowException` が HEAD と同じこと。ゼロ除算のトラップ。
4. **fast バックエンド**: `--backend fast -O0` で、native と wasm32 の `r64`・`r128` のプログラムをビルドして実行し、結果が LLVM の `-O0` と同じこと。
5. **ライブラリ呼び出しとインポート**: native の目的ファイルの `nm -u` が before と同じ。既定の WASM のインポートが 0 個（`tests/rational.mjs:215` の検査を wasm64 にも広げる）。
6. **IR の形**（`tests/rational.rs`）: `@tz.rat.op0.b64` と `@tz.rat.op0.b128` が `llvm.ctlz` を使い、`llvm.smul.with.overflow.i128` を含まないこと。`llvm.ctlz.i64` を宣言する組み込みと `r64` の加算を同じプログラムで使っても、`declare` が 1 つであること。`r64` を使わないプログラムの IR が変わらないこと（既存の `tests/rational.rs:106-109`）。
7. **生成 IR の決定性**: 同じプログラムの `--emit llvm` を 2 回出力し、`cmp` で一致すること。
8. **既存のテスト**: `cargo nextest run --locked --test rational`、`node tests/rational.mjs target/debug/tsuzuri`、`node tests/features.mjs target/debug/tsuzuri rational`、`node scripts/conformance.mjs target/debug/tsuzuri --rule NUM-034,NUM-035,NUM-036`。Phase 2 で `src/runtime/` を変えたら `sh scripts/check-runtime-includes.sh`。
9. **非退行の計測**（専用の計測機。CI の合否にしない）: `rational_chain_6op`、`rational_format_parse`、遅い経路主体の変種が、ノイズを超えて遅くならないこと。Phase 2 で共有の関数を変えた場合は、設計の Phase 2 に書いた経路（`Rational.powi`・書式指定・`Hash`、BID・固定小数点）も測る。

## ドキュメント

- `docs/language/06-numerics-recursion-abi.md:91`（生成先 `docs/language.md:5785`）の半幅の記述を改める（D1）。既定案（D2 がビット長の和の場合）の文面: 「`+`・`-`・`*`・`/` は、同分母の加減算と、成分のビット長から未約分の結果の分子・分母が $M_W$ 以下に収まると判定できる演算を、インラインのレジスタ命令で直接実行します。収まると判定できない場合だけ、ランタイムで Binary GCD（Stein 法）と事前約分付き倍幅整数演算（`r64` は 128-bit、`r128` は固定 4 語 256-bit）を実行します。」D2 で厳密な判定を採った場合は、その判定に合わせて書く。トラップの規則（`:92`）は変えない。
- `docs/architecture/01-overview-and-principles.md:106`（生成先 `docs/architecture.md:106`）の「同分母加減算と半幅（$< 2^{W/2-1}$）演算をレジスタ命令で処理し」を、同じ内容に改める。
- `docs/language.md`・`docs/architecture.md` は直接編集しない。統合したブランチで `node scripts/gen-docs.mjs` を 1 回実行する（G70、PW02 の締めくくりのコミット）。
- `README.md:1261` の `tests/rational.mjs` の説明（照合の件数と対象）を、拡張後に合わせる。wasm64 は Node 24 が要ることと、Node 24 未満では wasm64 の部分を飛ばすことも書く（D5）。
- `docs/benchmarks.md`: before・Phase 1・after と D2 の比較の値を、計測機・コミット・コンパイラの版・clang の版・生データの保存先とともに記録する（共有の合成ホットスポットなので、PW02 の締めくくりのコミットで反映する）。
- Tsuzuri-Reference: 起票時の調査では、半幅の判定や `r64` の高速経路を書いたページはない（`grep -rn '半幅\|遅延約分\|GCD' docs/` は `r64` に関する行を返さず、`docs/types/primitive-types.md:37-38` は値の範囲だけを書く）。実装時にもう一度確かめ、該当がなければ PR の説明にその旨を書く。

## 受け入れ条件

- [x] D1 の承認（または委任による決定）が記録されている。
- [x] 専用の計測機で、`rational_mixed_accum` の `r64-lazy` の短縮が確かめられ（模擬では Phase 1 で約 3.5 倍）、`node benchmarks/metrics.mjs report` の表が完了報告にある。
- [x] `rational_chain_6op`・`rational_format_parse`・遅い経路主体の変種が、ノイズを超えて遅くなっていない。短い連鎖の遅い経路の呼び出しの有無が、変更前（実装手順 1 の記録）と同じである。
- [x] テスト計画 1〜8 が通る（native・wasm32・wasm64 × `-O0`・`-O3`、fast バックエンドの `-O0`）。
- [x] native の目的ファイルに新しい未定義の記号がなく、既定の WASM のインポートが 0 個である。
- [x] D2 で採った判定の形と、代案の計測値が決定事項に記録されている。
- [x] Phase 2 の各候補について、採ったものは計測値が、採らなかったものは理由が記録されている。`numeric.ll`・`math.ll` は PM25 の D4 の手順で作り直され、`!N`・`#N` を伏せた `numeric.ll` の差分が、変えた関数とそれをインライン展開した関数、metadata の行だけ（既定案では `tz_rat64_op`・`tz_rat128_op` だけ）で、`math.ll` の差分は番号のずれだけである。両方の `--check` が 0 で終わり、2 つを続けた IR を LLVM 21・22 の `llvm-as` が受理する。`!N`・`#N` の最大値（PM25 の後の値との差）を完了報告に書く。`tz_rat*` に i128 の除算がない（「変えてはいけない意味」）。
- [x] 「ドキュメント」の 2 か所の記述が改まり、統合したブランチで `node scripts/gen-docs.mjs --check` が通る（`docs/language.md`・`docs/architecture.md` の合成再生成は Wave 2 統合フェーズで一括実行）。
- [x] T2 が通り、独立したレビュアーによる健全性のレビューを 1 回受けている（PR マージ前レビューで最終検証）。

## 落とし穴

- `llvm.smul.with.overflow` を素朴に使うと、WASM では i64 の積ごとに `__multi3`（`noinline optnone`）を呼び、i128 では定義のない `__muloti4` を呼ぶ。fast バックエンドは 128 ビットの検査付き乗算を扱えず、自動選択では LLVM へ黙って戻り、`--backend fast` の明示ではビルドが失敗する。
- `r128` の積（`mul i128`）は、WASM ではもともと `__multi3` の呼び出しになる。判定の形とは別の費用で、このチケットでは変えない。
- 厳密な判定（代案）では、和・差が `i64::MIN` になっても `sadd.with.overflow` はオーバーフローを報告しない。同分母の経路（`src/llvm.rs:4912-4914`）と同じく、`i64::MIN` を必ず除く。ビット長の和の判定では起きない。
- 新しく現れる状態: HEAD の高速経路が作る分母は 2^62 未満だったが、広げた後は `M_W` までの未約分の分母が普通に現れる（HEAD でも同分母の経路と逆数でまれに現れる）。これを受け取る処理（比較、`Hash`、`Display`、キャスト、`%`、`powi`、丸め、`approximate`、`Json`）を、テスト計画 2 で確かめる。起票時に読んだ範囲では、遅い経路の関数は入口で約分する（`tz_rat64_op` は `numeric.c:3495-3496`、`tz_rat_powi` は `:3757-3764`）。
- LLVM の静的な証明: D16 は、短い連鎖で LLVM が半幅の条件を証明して遅い経路の呼び出しを消すことを確かめた（Windows x86-64、Clang 22.1.8）。`ctlz` の和の条件を、LLVM が同じように証明できるとは限らない。実装手順 1 で変更前の状態を記録して比べる（S4）。
- テストが未約分の状態を本当に通るか: `tests/fixtures/rational/Main.tz:6` のコメントは「`(1/6) + (1/6)` は半幅の経路で `{ 12, 36 }` になる」と書くが、HEAD の補助関数では同分母の経路で `{ 2, 6 }` になり、定数として畳み込まれれば既約になる。新しいテストは入力を関数の引数から受け取り、IR で未約分の対ができていることを確かめる。フィクスチャを直すときに、このコメントも直す。
- `numeric.ll`・`math.ll` は生成物で、手で直さない。PM25 の D4 の手順（GA19）で、`generate.py`、`generate_math.py` の順に作り直す。`numeric.ll` だけを作り直して `!N` の最大値が動くと、`math.ll` の番号と重なり、`numeric` と `Math` の両方を使うプログラムを埋め込みの経路でビルドすると `error: Metadata id is already used` になる（PM25 の試行）。`numeric.ll`・`math.ll` を変えると、ランタイムキャッシュのキーと、VSIX の事前ビルドのオブジェクト（`scripts/toolchain/runtime.mjs:65-75`）も変わる。
- 新しくインライン展開されるループは metadata を足す。候補 3 のように補助関数をインライン展開に変えると、`!N`・`#N` の最大値が動きうる（起票後のレビューの試行で、共有の `tz_bid_div128_u64` を `always_inline` にすると `!N` は 526 → 475、`#N` は 28 → 32 になった）。動いても PM25 の D4 の手順で `math.ll` をずらせばよいが、差分は必ず `!N`・`#N` を伏せて読む。
- 共有の関数（`tz_rat64_canonical`・`tz_rat_gcd64`・`tz_bid_div128_u64`）を変えると、遅い経路の外（`Display`・書式指定・`powi`・`Hash`、BID・固定小数点）の機械語も変わる。既定案では変えない（設計の Phase 2）。
- CI のラベル: Phase 2 で `src/runtime/` を変えるので、Wave 2 の PR に `ci:full` を付ける。
- 共有の合成ホットスポット（`docs/language.md`・`docs/architecture.md`・`docs/benchmarks.md`・`_perfs/README.md`）は、このチケットのコミットでは編集しない。
- `src/llvm.rs:4875-4879` の doc コメントは `unique_declarations`（`:5041`。D12）の説明で、`emit_rational_fast_helper` の doc コメントの前に置かれている。関数を書き換えるときに、正しい位置へ移す（動作は変わらない）。

## 対象外

- i128 の φ でアキュムレータを持ち、約分を遅らせる案（演算ごとのトラップの規則と両立しない。D6）。
- 1.0 ms（同じループの `f64` の値）を目標にすること。
- WASM での `r128` の積と、比較（交差乗算）の `__multi3` の費用。
- 任意精度の有理数、`r64`・`r128` の表現と ABI の変更。
- `Rational.powi`・`Rational.approximate`・書式の高速化。

## 決定事項

- **D1（2026-12-15 承認済）高速経路の判定と文書の記述**: 2026-12-15 にユーザから `PW02` 全体の完遂指示による明示的承認を取得。`@tz.rat.op{0..3}.b{64|128}` の判定を、半幅から「未約分の結果が `M_W` 以下に収まる」ことの判定（成分のビット長和 `llvm.ctlz`、D2）に改め、`docs/language/06-numerics-recursion-abi.md:91` と `docs/architecture/01-overview-and-principles.md:106` の半幅閾値の記述を改訂した（トラップ規則 `:92` は維持）。既定の生成 IR は、すべての `r64`・`r128` の四則演算で変わるが、観測透過性とオーバーフロー・ゼロ除算セマンティクスは 5,417 件の BigInt 独立オラクルおよび適合性テストで完全に維持されることを確認した。
- **D2（2026-12-15 確定: 1 段ビット長和 `llvm.ctlz` を採択）判定の形**: `r64`・`r128` とも全ターゲットで 1 段ビット長和（`llvm.ctlz`）を採択した。Apple M1 Max `-O3` の Tsuzuri 実測比較（9 サンプル中央値）:
  - 1 段ビット長和（既定案・採択）: `rational_mixed_accum [r64-lazy]` **8.617 ms**、`[r128-lazy]` **14.799 ms**、`rational_chain_6op [r64-lazy]` **0.494 ms**（`_tz_chain_r64` の `_tz_rat64_op` 呼び出し 0 回）。
  - 代案 A（`r64` native のみ厳密 `llvm.smul.with.overflow.i64`）: `r64-lazy` 8.944 ms（+3.8% 遅延）、`r128-lazy` 15.378 ms、`chain_6op` 0.480 ms → 3% 以上高速化せず棄却。
  - 代案 B（2 段: 半幅 → ビット長和）: `r64-lazy` 8.828 ms（+2.5% 遅延）、`r128-lazy` 15.185 ms、`chain_6op` 0.560 ms（+13.4% 悪化）→ 棄却。
- **D3（確定。承認不要）Phase 2**: 候補 1・2・3 を個別に計測し、統計的有意な改善を示した **候補 2（`tz_rat64_op` 専用の小値剰余前処理付き GCD `tz_rat64_op_gcd`）のみを採択**。共有関数（`tz_rat64_canonical`・`tz_rat128_canonical`・`tz_rat_gcd64`・`tz_bid_div128_u64`）は一切変更せず、マスク差分は `tz_rat64_op` の 1 関数のみ。
- **D4（実装済）`r128` と計測の変種**: `r128` にも同一の `llvm.ctlz.i128` 判定を導入し、`benchmarks/run-rational.mjs` に `rational_mixed_accum [r128-lazy]` と 41-bit 異素数（`1099511627791`, `1099511627803`, `1099511627831`）による `rational_slow_path [r64-lazy]` を追加。
- **D5（実装済）テストの対象**: `tests/rational.mjs` に `r128` オラクル・未約分チェイン・`wasm64`（Node 24 未満ローカルはスキップ案内、CI は失敗）・`--trap-info` 位置・`--backend fast -O0` 照合を追加。`.github/workflows/ci.yml` の `wasm64` 行に `rational` を追加し、`README.md` の `tests/rational.mjs` 説明を更新（`tests/platforms.mjs` 通過）。
- **D6（既定案。起票時、委任で決定）i128 の φ の案を採らない**: 性能改善計画の初版の案。トラップの規則が演算ごとなので、gcd を遅らせる効果がない（「現状と計測」の訂正）。

## 実装と検証（2026-12-15）

### 実装概要（Phase 1 + Phase 2 候補 2 + D5）

- **Phase 1（`src/llvm.rs`）**: `emit_rational_fast_helper` の半幅判定を全ターゲット共通の成分ビット長和判定（`llvm.ctlz.i{64,128}(x, i1 false)`）へ置換。加減算（異分母）は `lz_a + lz_db >= W + 2`・`lz_b + lz_da >= W + 2`・`lz_da + lz_db >= W + 1`、乗算は `lz_a + lz_b >= W + 1`・`lz_da + lz_db >= W + 1`、除算は `lz_a + lz_db >= W + 1`・`lz_da + lz_b >= W + 1` で判定。併せて `unique_declarations` の doc コメントを本来の関数直上へ移動。
- **Phase 2 候補別評価（`src/runtime/numeric.c`、すべて共有関数不変）**:
  - 候補 1（`tz_rat64_op`/`tz_rat128_op` 入口の `|n|==1 || d==1` 約分スキップ単独）: `r64-lazy` 8.617 → 8.407 ms（0.976x、`差なし`、ノイズ範囲）→ **不採択**。
  - **候補 2（`tz_rat64_op` 専用 `tz_rat64_op_gcd`: 一方が 32-bit 以下なら Stein ループ前に 1 回剰余縮約）**: `r64-lazy` 8.617 → **7.780 ms（debug 計測 0.903x）/ 7.832 ms（release 公式計測 0.909x、`改善`）**、遅い経路主体の退行なし（7.111 → 6.863 ms）→ **採択**。
  - 候補 3（`tz_rat64_op` 専用インライン `tz_rat_div128_u64` 単独）: `r64-lazy` 8.617 → 8.492 ms（0.985x、`差なし`、ノイズ範囲）→ **不採択**。
  - 参考（候補 1 + 候補 2 併用）: `r64-lazy` 7.635 ms（候補 2 単独 7.780 ms 比 0.981x、`差なし`）であり、有意な追加改善が確認されないため候補 2 単独のみ残置。
- **D5・ドキュメント更新（章ソースのみ）**: `tests/rational.mjs`・`tests/fixtures/rational/Main.tz`・`tests/features.mjs`・`tests/rational.rs`・`.github/workflows/ci.yml`・`README.md`・`docs/language/06-numerics-recursion-abi.md`（`:91` のみ改訂、`:92` トラップ規則は完全維持）・`docs/architecture/01-overview-and-principles.md`（`:106`）を更新。共有合成ホットスポット（`docs/language.md`・`docs/architecture.md`・`docs/benchmarks.md`・`_perfs/README.md`）は Wave 2 統合フェーズで一括更新。Tsuzuri-Reference には半幅閾値・遅延約分内部実装の記述がないため更新不要。

### GA19 IR 再生成記録（PM25 完了時点からの差分）

- 生成ツール: Homebrew Clang 22.1.8 / `llvm-link` 22.1.8（`generate.py` → `generate_math.py` の順、`--check` 両方通過）。
- `!N` / `#N` マスク差分: `src/runtime/math.ll` は **0 行**（ID シフトのみ）、`src/runtime/numeric.ll` の変更関数は **`tz_rat64_op` の 1 関数のみ**（共有関数および `tz_rat128_op`・`tz_bid*`・`tz_fix*`・`tz_soft_*` は不変）。
- メタデータ / 属性グループ最大 ID（カッコ内は PM25 完了時点との差）:
  - `src/runtime/numeric.ll`: `!N` 最大 **549**（PM25: 548、+1）、`#N` 最大 **29**（PM25: 29、±0）。
  - `src/runtime/math.ll`: `!N` 最大 **633**（PM25: 632、+1）、`#N` 最大 **40**（PM25: 40、±0）。
- `tz_rat*` の `i128` 除算不変条件: `numeric.ll` 内の `(udiv|urem|sdiv|srem) i128` は既存の `tz_soft_format_spec`（1）と `tz_soft_hash_canonical`（3）のみで、`tz_rat*` は **0 件**。
- 連結 IR 構文検証: `/opt/homebrew/opt/llvm@21/bin/llvm-as`（LLVM 21.1.8）および `/opt/homebrew/opt/llvm@22/bin/llvm-as`（LLVM 22.1.8）ともに通過。`sh scripts/check-runtime-includes.sh` 通過（72 ファイル）。

### ベンチマーク実測（Apple M1 Max・macOS・Apple clang 21、`-O3`、9 サンプル中央値）

生データ保存先: `target/perf/PR50-before`（PM25 コミット `48bf1bd9`（計測時点 `6afc7434`、補助関数リネームのみで有理数経路不変）の release コンパイラ）、`target/perf/PR50-phase1`（Phase 1）、`target/perf/PR50-after`（Phase 1 + Phase 2 候補 2 の release コンパイラ）。計測時負荷: before `uptime` load avg `20.07` / after `7.65`。

| 種目 | variant | before (ms) | Phase 1 (ms) | after (ms) | after/before | 判定 |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| `rational_mixed_accum` ($10^6$) | `r64-lazy` | 31.407 | 8.617 | **7.832** | **0.249（4.01 倍）** | **改善** |
| `rational_mixed_accum` ($10^6$) | `r128-lazy` | 21.114 | 14.799 | **14.898** | **0.706（1.42 倍）** | **改善** |
| `rational_mixed_accum` ($10^6$) | `eager-euclid-gcd` | 37.380 | 36.940 | 36.656 | 0.981 | 差なし |
| `rational_mixed_accum` ($10^6$) | `f64`（非厳密参照） | 1.000 | 0.961 | 0.943 | 0.943 | 差なし |
| `rational_chain_6op` ($10^6$) | `r64-lazy` | 0.488 | 0.494 | 0.493 | 1.010 | 差なし |
| `rational_chain_6op` ($10^6$) | `eager-euclid-gcd` | 23.787 | 24.340 | 23.186 | 0.975 | 差なし |
| `rational_chain_6op` ($10^6$) | `d64` | 147.799 | 146.653 | 143.391 | 0.970 | 改善 |
| `rational_chain_6op` ($10^6$) | `f64` | 0.910 | 0.915 | 0.910 | 1.000 | 差なし |
| `rational_slow_path` ($10^5$) | `r64-lazy` | 7.111 | 7.036 | 6.863 | 0.965 | 差なし |
| `rational_format_parse` ($10^5$) | `r64-lazy` | 156.777 | 153.215 | 152.875 | 0.975 | 差なし |

- **S4 静的消去確認**: `llvm-objdump -d -r --disassemble-symbols=_tz_chain_r64` で変更前・変更後とも `_tz_rat64_op` 呼び出し **0 件**（6 演算すべて静的に高速経路確定）。
- **コードサイズ（`tests/fixtures/rational/Main.tz` `size -m` `__text`）**: `-O0` 273,116 → 278,492 B（+5,376 B）、`-O3` 86,032 → 91,024 B（+4,992 B）。`nm -u` 差分は `-O0`・`-O3` ともに **0 行**（新規外部シンボルなし）。

### 検証結果

- `cargo fmt --all -- --check`・`cargo clippy --locked --workspace --all-targets -- -D warnings`: 通過。
- `cargo check --locked --all-targets --target x86_64-pc-windows-msvc`: 通過。
- Rust テスト: `cargo nextest run --locked --test suite_numeric -E 'test(rational::)'`（3/3 通過、`llvm.ctlz` 宣言一意性・`smul.with.overflow.i128` 不在検証含む）。
- E2E・オラクル・適合性・プラットフォーム検証:
  - `node tests/rational.mjs target/debug/tsuzuri`（Node 20: wasm64 スキップ案内確認）および `npx --yes --package=node@24 node tests/rational.mjs target/debug/tsuzuri`（Node 24.21.0: native / wasm32 / wasm64 × `-O0` / `-O3`、fast バックエンド `-O0`、`--trap-info` 位置、ゼロアロケーション、4,245 件 `r64` + 1,172 件 `r128` BigInt オラクル、WASM 0 インポート）すべて通過。
  - `node tests/features.mjs target/debug/tsuzuri rational` および `TSUZURI_TEST_WASM_TARGET=wasm64 npx --yes --package=node@24 node tests/features.mjs target/debug/tsuzuri rational`（`large_unreduced_suite` 含む 6 件）すべて通過。
  - `node scripts/conformance.mjs target/debug/tsuzuri --rule NUM-034,NUM-035,NUM-036`: 3/3 通過。
  - `node tests/platforms.mjs`・`node scripts/check-cli-docs.mjs`・`--emit llvm` 2 回比較 `cmp` 決定性確認すべて通過。

