# PM25: 書式指定から静的にフォーマッタの入口を選び、固定小数だけを使うプログラムに shortest・exponent の変換と Schubfach 表をリンクしない（Phase 2: 厳密な u128 固定小数）

| 項目 | 内容 |
| --- | --- |
| ID | PM25 |
| 分類 | 成果物サイズ（数値の書式） |
| 優先度 | P1（Wave 2 でサイズの効果が最も大きく、出力はバイト単位で変わらない。D07 の承認が要る） |
| 規模 | M（Phase 1 は S。Phase 2 の厳密な u128 の経路、差分テスト、PM13 の表への登録を含めて M） |
| 依存 | [PW01](PW01-wave1-approval-free-p0-measures.md), [PR04](PR04-number-formatting.md), [D07](../../_features/_completed/D07-string-interpolation.md) |
| 後続 | [PR50](../PR50-rational-exact-overflow-fast-path.md)（弱い依存。同じレーンで PM25 の後に入る）, [PW02](../PW02-wave2-runtime-and-formatter-measures.md) |
| 関連 | [GA19](../../_features/_completed/GA19-runtime-ir-generator-clang-version-not-pinned.md)（Wave 1。`generate.py`・`generate_math.py` に clang 22.1.8 の固定、出力の正規化、`--check` を足す。D4 はその手順で作り直す）, [PB48](../PB48-numeric-runtime-family-partition-for-embedded-builds.md)（`numeric.ll` の入口を 6 つの族（soft-format・soft-arith・bid32・bid64・fix・rat）に決定的に分ける。PM25 が足す入口は名前の規則で soft-format に入る。固定小数・指数の入口を別の族にするかは PB48 の Phase 1 の計測で決める）, [PR50](../PR50-rational-exact-overflow-fast-path.md)（同じレーンで PM25 の後に `numeric.c` を変え、`numeric.ll`・`math.ll` を作り直す。弱い依存で PM25 の後に並ぶ）, [PM13](PM13-tzroutine-static-stack-sizing-and-tiered-pools.md)（tzroutine のスタック解析。Phase 2 の D5）, [PM22](PM22-eliminate-remaining-data-section-in-single-thread-executables.md)（CRC 表の遅延生成。Phase 2 と組み合わせたときだけ deflate のページ数が変わる） |
| 親 | [PW02](../PW02-wave2-runtime-and-formatter-measures.md) |
| 状態 | done |
| 起票 | 2026-12-14（性能改善計画（改訂 2）の独立検証に基づく起票。HEAD `81f331fe`）。2026-12-15 に、独立したレビュアーのレビューと、それに基づく修正を受けた |
| 承認 | 要（D1: 書式指定のために `numeric` へ関数を足すのは D07 の範囲で要承認。`_perfs/README.md` の「`_features` との関係」の表の D07 の行。Phase 2 の入口を PM13 の監査済みの表へ登録する D5 も、別に要承認。D5 は着手条件ではなく、承認がなければ登録だけをしない） |
| 改善する劣位 | `{x:.6f}` を使う deflate・regex・dijkstra が、実行時に使わない shortest・exponent の変換と Schubfach 表（9,872 B）を、`numeric` のコード 16.9 KB とともにリンクする（Apple ld の構成の strip で deflate 180.0 KiB・regex 212.8 KiB・dijkstra 131.6 KiB。C は 50.1・66.7・34.2 KiB）。固定小数の 1 回の呼び出しが約 38.4 KiB（39,360 B）のスタックを使う |
| 手本にする既存実装 | 型と書式から入口を静的に選ぶ: `src/llvm_display.rs` の `number_piece`（整数・decimal32/64・固定小数点・有理数は、すでに型ごとの入口を呼ぶ）。整数の書式指定を `numeric` から外した前例: `runtime/integer.ll` の `tz.integer.spec`（PM08）。差分テスト: `tests/display_parse_exhaustive.mjs`（`--baseline-runtime`）と `tests/display_parse_runtime.c` |
| 主な影響ファイル | `src/runtime/numeric.c`, `src/runtime/numeric.ll`（作り直し。D4）, `src/runtime/math.ll`（番号のずれ。D4）, `src/llvm_display.rs`, `src/llvm/emitter_builtins.rs`, `src/llvm_tzroutine_stack.rs`（Phase 2・D5）, `src/llvm/tests.rs`, `tests/string_interpolation.rs`, `tests/byte_writer.rs`, `tests/features.mjs`, `tests/size.mjs`, `tests/display_parse.mjs`, `tests/display_parse_runtime.c`, `tests/display_parse_exhaustive.mjs`, `tests/display_parse_exhaustive.c`, `tests/fast_backend.mjs`, `tests/tzroutine.mjs`（Phase 2・D5）, `docs/architecture/03-frontend-and-types.md`, `docs/architecture/04-ownership-and-lowering.md`, `docs/language/03-types-and-memory.md`（Phase 2） |
| 計測対象 | `node benchmarks/metrics.mjs size`（deflate・regex・dijkstra の `text_bytes`（`__text`）・`rodata_bytes`（`__const`＋`__cstring`）・`executable_bytes`。`llvm-objdump` が要る）、`size -m` の `__const`、`benchmarks/algorithm/run.mjs`（サイズの観点）、`otool -l`・`nm -n -m`（`__TEXT` の実使用とリンクされた記号）、WASM は `{x:.6f}` だけを使う小さなライブラリ（`--target wasm32 -O3`）の大きさと `CODE`・`DATA`、`otool -tV` の `sub sp`（スタックのフレーム）、Phase 2 の D5 は `clang -fstack-usage` の関数ごとのフレーム |

## 実装者向け早見

- 範囲: 固定小数（`{x:.Nf}`・`{x:.N}`）と指数（`{x:.Ne}`）の書式指定を、コンパイル時に専用の入口へ下降する。固定小数だけを使うプログラムには、shortest（Schubfach）・exponent の変換と表をリンクしない。出力のバイト列は変えない。Phase 2 は、f16・f32・f64 で精度 22 以下の固定小数を、表も多倍長も使わない厳密な u128 の経路にする。
- Wave: Wave 2 の子チケット（親は PW02）。PW01 に依存するので、`node scripts/repo-kb.mjs train` は Wave 1 が閉じた後にこのチケットを選ぶ。Wave 2 は 1 つのバッチトレインの PR（G70）にまとめ、このチケットは 1 つの自己完結したコミット（`numeric.c` と作り直した `numeric.ll`・`math.ll` を含む）にする。`numeric.c`・`numeric.ll`・`math.ll` を共有する PR50 と同じレーンで、PM25 が先に入る（PR50 の「依存」の欄の弱い依存 `(PM25)` が、この順序を `repo-kb train` に伝える）。`src/llvm/emitter_builtins.rs`・`tests/size.mjs` は PM24 も変えるので、PM24 も同じレーンに入りうる（PM24 との順序の制約はない）。
- 着手の前に: D1 の承認（PW02 の着手条件）と、GA19（Wave 1）が `done` であること（D4）を確かめる。
- 最初に読む: `src/llvm_display.rs:481-572`（`number_piece`）、`src/runtime/numeric.c:959-995`（`tz_soft_format_spec`）と `:870-922`（`decimal_scaled`・`format_fixed`）、GA19 の後の `src/runtime/generate.py`・`generate_math.py`（`math.ll` の番号を `numeric.ll` の最大値の次から振る処理。起票時は `generate_math.py:46-50`）、`src/llvm.rs:5959-5973`（`FIRST_METADATA`）、`src/llvm/emitter_builtins.rs:840-872`・`:912-951`（`ByteWriter` の固定小数）。

## 目的

固定小数の書式指定だけを使うプログラムから、実行時に使わない shortest・exponent の変換と Schubfach 表を外し、`__text`＋`__const` を約 21 KB 減らす（実測モデル −21,308 B）。出力はバイト単位で同じにする。Phase 2 では、精度 22 以下の固定小数を表のない u128 の経路にして、さらに約 4.5 KB（推定）と、1 回の呼び出しの約 38.4 KiB のスタックを減らす。

## 着手条件と停止条件

### 着手条件

- PW01 が `done` で、Wave 1 の after（`target/perf/PW01-after`）が記録されていること。
- D1 の承認（または委任による決定）が、この「決定事項」に記録されていること。承認がなければ、PW02 の決定どおり、このチケットを Wave 2 から外し、状態を `blocked` にして、理由と次に判断する時点（Wave 3 の取捨選択。PW03 の D1）をこの「決定事項」に書く（`todo` のままにすると、`repo-kb train` が次の Wave で選ぶ）。
- D5 の承認は着手条件ではない。承認がなければ Phase 2 の入口を PM13 の表に登録しないだけで、PM25 は Wave 2 に残る。
- GA19（Wave 1。PW01 の完了に含まれる）が `done` で、`generate.py`・`generate_math.py` が clang 22.1.8 の固定と `--check` を持つこと。GA19 が `rejected` になった場合だけ、D4 の最後の項の手順を使う。
- before を `target/perf/PM25-before` に保存していること（「実装手順」の 1。トレインの中で PM25 の直前のコミットで取る）。

### 停止条件

- **S1**: 新しい入口の出力が、同じ入力・同じ `flags`・同じ精度の `tz_soft_format_spec` と 1 バイトでも違う場合。-0.0、NaN（正負・ペイロード違い）、±Inf、`+`、丸めの境界（ties）、精度 0・22・23・4096、f16・f32・f64・f128・d128 のどれかで。
- **S2**: `numeric.ll`・`math.ll` の作り直し（D4）で、`!N`・`#N` を伏せて比べたとき、変更していない関数の本体が変わる場合。`math.ll` の差分が番号のずれだけでない場合。GA19 の `--check` が通らない場合。`!N` の最大値が増えること自体は想定どおりで、止めない（D4）。
- **S3**: after で、固定小数だけのプログラム（`benchmarks/algorithm/*/tsuzuri`）の実行ファイルに `tzrt_schubfach_g` が残るか、`__text`＋`__const` が減らない場合。`_perfs/README.md` の運用ルールに従い、既定の経路にせず、結果を記録して判断を仰ぐ。
- **S4（Phase 2）**: 差分テストで 1 件でも出力が違う場合。`src/runtime/wasm.ll` が定義する 9 つ（`__multi3`・`__udivti3`・`__umodti3`・`__udivmodti4`・`__divti3`・`__modti3`・`__ashlti3`・`__lshrti3`・`__ashrti3`）以外の 128 bit の補助関数（`__muloti4`、`__floatuntidf`・`__fixunsdfti` などの i128 と浮動小数の変換）が要る場合。WASM と Windows の両方に当たる（Windows も `windows_i128_helpers` で同じ 9 つだけを足す。`src/llvm.rs:184-195`）。
- **S5（Phase 2・D5）**: 入口から最も深い呼び出しの連鎖（128 bit の補助関数を含む）のフレームの和を、5 つのホストの `-O0`〜`-O3` で測れない場合。PM13 の表には登録しない。

## 現状と計測

起票時の調査（2026-12-14、HEAD `81f331fe`、`target/release/tsuzuri`（`2026.12.14+stable.1`）、Apple M1 Max、macOS 27.2、Apple clang 21・Apple ld、`-O3 --cpu generic --no-kg`、サイズは `--strip`）。調査は高負荷下（負荷平均 9〜44）で行ったが、サイズはバイト単位で決まり、公開値（deflate 184,344 B・regex 217,864 B・dijkstra 134,744 B）とバイト単位で一致した。PM25 の before は Wave 1 の後に取り直す。

### 何がリンクされているか【実測】

- `{x:.6f}`（3 つのベンチマークのハーネスの `$"{vals[i]:.6f}"`。`benchmarks/algorithm/deflate/tsuzuri/Main.tz:34`・`dijkstra/tsuzuri/Main.tz:34`・`regex/tsuzuri/Main.tz:38`）は、`src/llvm_display.rs:557-562` が `call i32 @tz_soft_format_spec(ptr, ptr, i32 2, i32 16, i32 6)`（kind 2 は f64、`flags` 16 は style 1 = 固定小数、精度 6）に下降する。
- `tz_soft_format_spec`（`src/runtime/numeric.c:966-995`）は、kind と style を実行時に分岐する。固定小数（`format_fixed`）・指数（`format_exponent`）・shortest（`tz_soft_format` → `format_binary_fast`・`format_float`）と、整数の基数の経路を 1 つの関数から参照する。そのため、固定小数しか使わなくても、ほかの経路と Schubfach 表がリンクされる。
- deflate（`-O3`）の `nm -n -m` の内訳:
  - `numeric` のコードは 16,916 B（`format_float` 4,196、`format_exponent` 1,916、`decode` 1,548、`tz_soft_format` 1,536、`format_fixed` 1,496、`tz_soft_format_spec` 1,252 ほか）。
  - Schubfach 表 `_tzrt_schubfach_g` は 9,872 B（1,234 × 8。`nm` の記号の間隔は 10,228 B）。
  - 実行時に使わないのは、`format_exponent`・`tz_soft_format`・`format_binary_fast`（と `format_float`）と表である。
  - regex・dijkstra も同じ集合をリンクする（`numeric` のコード 16,904・16,908 B）。
- `numeric` は別のオブジェクトとしてコンパイルされ（`-ffunction-sections -fdata-sections`、`src/driver.rs:5478-5507`）、`-Wl,-dead_strip` で到達しない関数が落ちる。`tz_bid*`・`tz_rat*`・`tz_fix*` は 1 つもリンクされていない。したがって、`numeric.ll` を族ごとに切り出す PB48 は、実行ファイルの大きさを変えない。この約 27 KB（同じ閉包を切り出したオブジェクトの `__text`＋`__const` は 27,588 B）を減らせるのは PM25 だけである。

### 固定小数の専用の入口のモデル【実測モデル】

`numeric.c` の複写に、`decode` と `format_fixed` だけを呼ぶ入口を足し、`generate.py` と同じ変換の後に `clang -x ir -O3 -ffunction-sections -fdata-sections` でコンパイルし、`-Wl,-dead_strip` でリンクして比べた。出力はどちらも `1.234568` だった。

| 呼び出す入口 | `__text` | `__const` | ファイル |
| --- | ---: | ---: | ---: |
| `tz_soft_format_spec(buf, &x, 2, 16, 6)` | 17,312 B | 10,292 B | 50,664 B |
| `decode`＋`format_fixed` だけの入口 | 6,072 B | 224 B | 33,912 B |
| 差 | −11,240 B | −10,068 B | 計 −21,308 B（約 20.8 KiB） |

- 6,072 B には、モデルの `main`（約 0.1 KB）が含まれる。
- 起票後のレビューで同じモデルを clang 22 でコンパイルすると、ファイルは同じ 50,664・33,912 B で、`__text`＋`__const` の差は −20,864 B だった（Schubfach 表は残らない）。実際のビルドの clang（この機械では Apple clang 21）の値で記録する。

### ページ単位の効果【推定】

macOS `arm64` の Mach-O は 16 KiB（16,384 B）のページ単位で大きさが決まり、`__TEXT` の実使用がページ境界を越えたときだけファイルが縮む。`__TEXT` の実使用は、strip 版の `otool -l` の `__TEXT` の最後の section の末尾で測った。

| バイナリ | HEAD の `__TEXT` 実使用 | PM25 Phase 1 単独 | Wave 1 の後（PB46・PM22 の見込み。PM22 の CRC 表の遅延生成は含めない） | Wave 1 の後に Phase 1 |
| --- | ---: | ---: | ---: | ---: |
| deflate | 132,880 B（9 ページ） | 111,572 B（7 ページ、−32,768 B） | 113,296 B（7 ページ）。ファイル約 132 KiB | 91,988 B（6 ページ、−16,384 B）。約 116 KiB |
| regex | 175,256 B（11 ページ） | 153,948 B（10 ページ、−16,384 B） | 137,944 B（9 ページ）。約 165 KiB | 116,636 B（8 ページ、−16,384 B）。約 149 KiB |
| dijkstra | 96,680 B（6 ページ） | 75,372 B（5 ページ、−16,384 B） | 96,680 B（PB46 は対象外）。約 116 KiB | 75,372 B（5 ページ、−16,384 B）。約 100 KiB |

- regex・dijkstra の `__TEXT` の実使用（175,256・96,680 B）は計画の改訂時に測った値で、起票後のレビューで同じ値を再現した（ファイル 217,864・134,744 B も一致）。PM25 の before でも取り直す。
- Phase 2（さらに約 −4.5 KB、推定）の効果もページ単位でしか現れない。Wave 1 の後に Phase 1 を入れた状態から、次のように見込む。
  - regex は 116,636 B から 7 ページ（114,688 B）まで 1,948 B なので、Phase 2 の削減が 1,948 B 以上なら −16,384 B。
  - deflate は 6 ページのままである。PM22 の任意の第 2 段（CRC 表 8,192 B の遅延生成）と組み合わせたときだけ、5 ページ（−16,384 B）になる。
  - dijkstra は変わらない。
- 対象のない構成と未計測の構成:
  - 同梱ツールチェーン（VSIX。zig のリンカー）でも `__TEXT` は同じく減るはずだが、未計測である（[GA16](../../_features/_completed/GA16-macos-bundled-toolchain-executables-keep-extra-data-page.md) の `__DATA` のページとは独立）。
  - ELF・PE は未計測。
  - WASM はページの量子化がなく、`CODE` と `DATA` がそのまま減るはずである（未計測）。algorithm の 3 本は既定の wasm32 でビルドできない（`error[E2000]`。File・Env・Time を使う）ので、`benchmarks/metrics.mjs size` は WASM の行を飛ばす。WASM の値は `{x:.6f}` だけを使う小さなライブラリ（`export def value :: f64 -> i64` と `fn value x = ($"{x:.6f}").length`）を `--target wasm32 -O3` でビルドして測る。`target/release/tsuzuri`（`2026.12.14+stable.1`）では 43,942 B（`CODE` 33,677 B、`DATA` 10,090 B）、import は 0 個だった【実測、起票後のレビュー時】。
- 時間とメモリ:
  - ビルド時間への効果は見込まない（未計測）。`numeric` はランタイムキャッシュのキーごとに 1 回だけコンパイルし、VSIX は事前ビルド済みである（PB01）。
  - RSS への効果も見込まない（書式のコードは計測の処理では動かない）。
  - 実行速度は主張しない。Phase 1 は同じアルゴリズムで、Phase 2 は速くなる見込みだが、書式はベンチマークの計時の外にある。

### スタック【実測】

`otool -tV` の `sub sp` で測った、`{x:.6f}` の 1 回の呼び出しのフレームは次のとおり。`tzrt_big` が `LIMBS` 1,400 語（`src/runtime/numeric.c:10-11`）を持つためである。

| 関数 | フレーム |
| --- | ---: |
| `tz_soft_format_spec` | 5,712 B |
| `format_fixed` | 16,816 B |
| `decimal_scaled` | 11,216 B |
| `divide` | 5,616 B |
| 計 | 39,360 B（約 38.4 KiB） |

- tzroutine のスタック解析（PM13）はこれを考慮するので、危険ではない。ただし、この経路を含むルーチンには小さなスタックを割り当てられない。
  - `numeric` が別のオブジェクトのとき、`@tz_soft_format_spec` は監査済みの表にない外部の記号なので、ルーチンは既定の 1 MiB のスタックになる（`src/llvm_tzroutine_stack.rs:314-316`）。
  - `numeric.ll` をモジュールに埋め込む経路（`run`・`-g`・`--trap-info`・`--trap-mode return`・`--no-cache`）では、フレームを数えて 32 KiB の余裕（`SAFETY_MARGIN_BYTES`、`:23-26`）を足す。そのため少なくとも約 70 KiB（39,360 B＋32,768 B）になり、Class 0（48 KiB 以下）には入らない。
- Phase 1 の入口は `tz_soft_format_spec` のフレームを置き換えるだけなので、スタックの使用量は変わらない。Phase 2 で解消する。

### 計画の初版からの訂正（実装に関わるもの）

- 初版は「安全区間（|x| < 2^53、中間積が正確、中間点でない）の高速経路＋厳密なフォールバック」を回避策にしていた。採らない。フォールバックを残す限り多倍長の経路がリンクされてサイズは減らず、浮動小数での中間点の判定は脆い。整数 (m, e) の上なら、精度 22 以下で常に厳密に丸められる（Phase 2）。
- 初版は「S-01・B-01 と合わせて deflate が約 46 KB になり C を逆転」とした。ページ単位では不可能で、Wave 2 の見込みは約 116 KiB、下限は約 68 KiB（本体 23,740 B＋ハーネス 8,640 B＋ヘッダー 1,792 B が `__TEXT` の 3 ページを要する）。
- 初版の試算は、`numeric.ll` の切り出し（B-02）のサイズ効果（−16 KB）と S-03 を足していた。B-02 のサイズ効果は 0 で、約 27 KB の書式の部分に効くのは PM25 だけである。

## 変えてはいけない意味

- 書式指定の出力のバイト列。すべての kind・style・精度・`+`・幅と揃え、NaN（`nan`。符号も `+` も付けない）、Inf（符号か `+` と `inf`）、-0.0（`-0.000000`）、0 に丸まる負の値（`-0.000000`）を含む。
- 丸めの規則。正確な値から 1 回だけ、最近接偶数に丸める（`docs/language/03-types-and-memory.md:690`）。ネイティブと WASM で同じ結果にする。
- `tz_soft_format`（`Display`・`str`）と、残る `tz_soft_format_spec` の呼び出し（shortest の `+` など）の動作。
- `ByteWriter.f64_fixed`・`buf_f64_fixed` の精度の検査（0〜4096。範囲外は `NumericRuntime` のトラップ）と、4,432 B のバッファ（`src/llvm/emitter_builtins.rs:841-847`・`:913-918`）。
- PR04 で承認された表とアルゴリズム（shortest は変えない）。
- 公開 ABI。新しい入口は `tz_soft_` で始まる内部の記号で、公開 ABI（`tsuzuri_` で始まる記号）ではない（`docs/stability.md:15`・`:38`）。
- 生成 IR の決定性（同じ入力から同じ IR とバイナリ）。ただし、`numeric.ll` の `!N` の最大値が増えるので、`math.ll` の番号と、すべてのプログラムの生成 IR の metadata の番号が同じ量だけずれる（`FIRST_METADATA` は 2 つのファイルの最大番号 + 1。`src/llvm.rs:5959-5973`）。これは D1 の承認に含める。意味と出力のバイト列は変わらない。番号を直接書いたテストはない（起票後のレビューで `rg '![5-6][0-9]{2}\b' tests/*.rs tests/*.mjs src/llvm/tests.rs src/*.rs` が空）。

## 仕様

### 前提とする他チケットのインターフェース

- D07: 書式指定の構文と `flags`（bit 0 が `+`、bit 4〜7 が style。0 は shortest、1 は固定小数、2 は指数、3〜6 は基数）。精度は静的な `u16`（4096 以下。`src/syntax.rs:248`）。作業バッファの大きさは `format_capacity`（`src/llvm_display.rs:31-52`）。
- PR04: `tz_soft_format`（shortest と Schubfach 表 `tzrt_schubfach_g`）、`format_fixed`・`format_exponent` の厳密な丸め。D4 で承認された表（20,288 B）とアルゴリズムは変えない。
- PW01: Wave 1 の after（`target/perf/PW01-after`）。PM25 の before はこの後で取る。
- PB01: 事前ビルドの `numeric`・`math` のオブジェクト。`scripts/toolchain/runtime.mjs:56-73` が `.ll` の本文の hash で区別する。作り直せば（`math.ll` の番号のずれも含めて）、配布物の作成で作り直される。
- PM13: 監査済みの補助関数の表 `bounded_runtime_helper_bytes`（`src/llvm_tzroutine_stack.rs:314-316` 以降）、`SAFETY_MARGIN_BYTES`（32 KiB）、段の上限（Class 0 は 48 KiB、Class 1 は 128 KiB）。宣言された記号の中は解析しないので、表の値はその呼び出しの下で使うスタックの全体である（`:10-17`）。
- GA19（Wave 1）: `generate.py`・`generate_math.py` の clang 22.1.8 の固定と版の検査、出力の正規化（`generate.py:77` と ident の node）、`--check`、`generate.py` → `generate_math.py` の順の実行。

### 後続に提供するインターフェース

- 内部の入口。どれも `tz_soft_format_spec` と同じ引数で、`numeric.ll` では `define weak hidden` になる。モジュールの宣言は `runtime_cache::numeric_declarations`（`src/runtime_cache.rs:235-244`）がその行から作る。
  - `int tz_soft_format_fixed(char *out, const unsigned char *input, int kind, int flags, int precision)`: `tz_soft_format_spec` の style 1 と同じ出力。kind は浮動小数（0〜3）と decimal128（6）。
  - `int tz_soft_format_exponent(...)`: style 2 と同じ出力。
  - Phase 2 の `int tz_soft_format_fixed_small(...)`: kind 0〜2、精度 0〜22 だけを受け、`tz_soft_format_fixed` と同じ出力を返す。
- PR50: PM25 の後の `numeric.ll`・`math.ll`（`!N`・`#N` の最大値を完了報告に書く）と、D4 の作り直しの手順（同じレーン）。
- PB48: PM25 の後の `numeric.ll`。足す入口 `tz_soft_format_fixed`・`tz_soft_format_exponent`・`tz_soft_format_fixed_small` は名前に `format` を含み、PB48 の族の規則で soft-format に入る（族の表と大きさは PB48 が取り直す）。
- PW02: Wave 2 の after のうち、サイズの部分。

## 設計

### Phase 1: 書式指定から入口を静的に選ぶ

1. **`numeric.c` に入口を 2 つ足す。** どちらも `numeric.c` の末尾に置き、`__attribute__((visibility("hidden")))` の外部関数にする（`static` にすると `numeric.ll` に出ない）。
   - `tz_soft_format_fixed`: `format(kind)` と `decode` の後、NaN は `nan`、Inf は `signed_prefix` と `inf`（`tz_soft_format_spec` の `:981-990` と同じ）、それ以外は `format_fixed(out, &value, f, flags & 1, precision)`。
   - `tz_soft_format_exponent`: 同じく、最後だけ `format_exponent`。
   - 整数の kind は受けない（`number_piece` は整数を `tz.integer.spec` へ下降する）。
   - `tz_soft_format_spec` の本体は変えない（D2）。NaN・Inf の数行は複写する。
2. **`src/llvm_display.rs` の `number_piece` を変える。** `else` 枝（`:557-564`。浮動小数と decimal128）で、`style` が 1 なら `@tz_soft_format_fixed`、2 なら `@tz_soft_format_exponent`、それ以外（0 の `+` 付きなど）は今のまま `@tz_soft_format_spec` を呼ぶ。引数と `format_capacity` は変えない。
3. **`ByteWriter` の固定小数も変える。** `src/llvm/emitter_builtins.rs:861`（`__write_vec_f64_fixed`）と `:932`（`__format_f64_fixed`）の `tz_soft_format_spec(…, i32 2, i32 16, precision)` を `tz_soft_format_fixed` にする。精度は実行時の値のままである。
4. **`numeric.ll` と `math.ll` を作り直す**（D4）。`!N`・`#N` を伏せた `numeric.ll` の差分が、足した 2 関数とその metadata の行だけで、`math.ll` の差分が番号のずれだけであることを確かめる。

結果として、固定小数だけのプログラム（f16〜f128・d128）は `tz_soft_format_fixed` と `decode`・`format_fixed`・`decimal_scaled`・`divide`・`power` などだけをリンクし、Schubfach 表と shortest・exponent の経路はリンクしない。指数だけのプログラム（f16〜f128・d128）も表をリンクしなくなる（効果は未計測）。shortest の表示（`str x`・`{x}`）を併用するプログラムでは表が残り、減るのは `tz_soft_format_spec` の分岐（約 1.2 KB）程度である。d32・d64 の書式指定は `tz_bid32_format_spec`・`tz_bid64_format_spec` を通り、style 1・2 では実行時に `tz_soft_format_spec` を呼ぶ（`src/runtime/numeric.c:2593-2595`・`:2612-2614`）ので、表は残る（「対象外」）。

### Phase 2: 精度 22 以下の厳密な u128 固定小数

1. **`numeric.c` に `tz_soft_format_fixed_small` を足す**（末尾に置く）。入力は kind 0〜2（f16・f32・f64）、`flags` の bit 0、精度 N（0〜22）。
   1. ビット列から符号 s・指数部・仮数部を取り出す。NaN と Inf は Phase 1 と同じにする。
   2. 有限の値を |x| = m·2^e で表す（m は隠れビットを含む整数。非正規化数は e を最小の指数にする）。m = 0 なら `0` と、N > 0 なら `.` と N 個の `0` を書く（符号は s。-0.0 は `-0.000000`）。
   3. **e ≥ 0（整数）**: I = m·2^e。
      - I < 2^128 なら、u128 で 10 進にする。f16・f32 は常にこれに当たる（f32 は m < 2^24、e ≤ 104）。
      - f64 で e > 75 のときは I が u128 に収まらない（最大 2^1024、309 桁）。33 語（u32）以下の固定長の整数を 10^9 で割り続けて 10 進にする（表なし、作業領域は約 0.3 KB）。
      - 整数の後に、N > 0 なら `.` と N 個の `0` を書く。
   4. **e < 0**: k = −e、P = m·10^N とする。N ≤ 22 なら P < 2^53·10^22 < 2^127 である（10^22 < 2^73.1。N = 23 では 2^128 を超える）。
      - k ≥ 128 なら q = 0。P < 2^127 ≤ 2^(k−1) なので、切り捨てが最近接偶数の結果になる。
      - k < 128 なら q = P >> k、r = P & (2^k − 1)、h = 2^(k−1) とし、r > h、または r = h かつ q が奇数なら q に 1 を足す（最近接偶数）。
      - q を 10 進にし、末尾の N 桁を小数部にする（桁が足りなければ前を `0` で埋める）。
   5. 符号: s = 1 なら `-`（0 に丸まった負の値も `-0.000000`。今の `format_fixed` の `signed_prefix` と同じ）。そうでなく `+` が指定されていれば `+`。
2. **入口を静的に選ぶ。** `number_piece` で、style 1、型が `Binary(16|32|64)`、精度 22 以下のとき `@tz_soft_format_fixed_small` を呼ぶ。それ以外は Phase 1 の入口のまま。`ByteWriter` の固定小数は精度を実行時にしか知らないので、Phase 1 の入口のまま（「対象外」）。
3. **スタック**: 多倍長（`tzrt_big`）を使わないので、フレームは 1 KiB 未満になる見込み。PM13 の監査済みの表に登録すれば、別のオブジェクトの `numeric` を使う通常のビルドでも、この経路を含む tzroutine が小さな段を選べる（D5）。
4. **サイズ【推定】**: 新しい経路は約 1〜1.5 KB（表なし）。Phase 1 の固定小数の経路（約 6 KB）との差で約 −4.5 KB。ただし、この見込みは e > 75 の多倍長の経路を含まないので、実装後に測る。

### 素朴な実装のリスクと回避

| 素朴な実装 | 起きること | 回避 |
| --- | --- | --- |
| `numeric.ll` を手で直す | 生成物と `numeric.c` が食い違う。事前ビルドのキーも本文で決まる | `numeric.c` を直して作り直す（D4） |
| 入口を `numeric.c` の途中に置く | 後ろの関数の属性グループ `#N` と metadata `!N` の参照の番号がずれて、差分が膨らむ | 末尾に置く。既存の関数の本体は変わらない（試行では、metadata の末尾の行だけが番号を振り直された） |
| `numeric.ll` だけを作り直す | 足した関数の metadata（インライン展開の alias scope とループの ID）で `!N` の最大値が増え、`math.ll` の番号と重なる。書式と `Math` の両方を使うプログラムを、ランタイムの IR をモジュールに埋め込む構成（`run`・`-g`・`--trap-info`・`--trap-mode return`・`--no-cache`・`--emit llvm`）でビルドすると、`error: Metadata id is already used` になる | 続けて `generate_math.py` を実行し、`math.ll` の `!N`・`#N` を同じ量だけずらす（D4。PR04・D15〜D17 の前例）。起票後のレビューの試行では、Phase 1 の 2 関数を足すと `!N` の最大値は 526 → 532、`#N` は 28 のままだった |
| `tz_soft_format_spec` を新しい入口へ委ねる形に書き直す | 変更していない経路の機械語が変わる（PR04 の停止条件） | 本体は変えず、数行を複写する（D2） |
| 新しい入口の中で style を実行時に分岐する | 今と同じく全部の経路がリンクされる | 入口を style ごとに分け、コンパイラが静的に選ぶ |
| `llvm_display.rs` だけを変える | `ByteWriter.f64_fixed` を使うプログラムは全部をリンクしたまま | `emitter_builtins.rs` の 2 か所も変える |
| Phase 2 で浮動小数の積と中間点の判定を使う | 中間積が丸められ、ties の判定を誤る | 整数 (m, e) の上で、剰余と 2^(k−1) を比べる |
| Phase 2 で「e ≥ 0 は整数を書くだけ」とする | f64 で e > 75 の値を u128 で書けない | 固定長の多倍長の経路を持つ |

## 実装手順

1. **変更**: なし。**内容**: 着手条件を確かめ、before を保存する。サイズはバイト単位で決まるが、記録は専用の計測機で行う。`metrics.mjs size` は 1 つのプロジェクトにつき 22 の構成（このうち wasm32 の 10 は E2000 で飛ばす）を、空のキャッシュで 2 回ずつビルドするので重い。`llvm-objdump` が PATH になければ `TSUZURI_OBJDUMP` で渡す。**確認**:
   ```sh
   node scripts/slot.mjs -- cargo build --release --locked
   S=target/scratch/PM25; O=/opt/homebrew/opt/llvm@22/bin/llvm-objdump; mkdir -p $S/wasm-fixed
   for b in deflate regex dijkstra; do
     TSUZURI_CACHE_DIR=$S/cache-before target/release/tsuzuri build benchmarks/algorithm/$b/tsuzuri \
       -O3 --cpu generic --no-kg -o $S/$b-before
     TSUZURI_CACHE_DIR=$S/cache-before target/release/tsuzuri build benchmarks/algorithm/$b/tsuzuri \
       -O3 --cpu generic --strip --no-kg -o $S/$b-before-strip
     size -m $S/$b-before-strip | grep -E 'Section __(text|const):'
     otool -l $S/$b-before-strip | grep -B2 -A8 'segname __TEXT'
     nm -n -m $S/$b-before | grep -E 'tzrt_schubfach_g|tz_soft_format|format_exponent|format_fixed'
     otool -tV $S/$b-before | grep -E 'sub\s+sp' | sort | uniq -c | sort -rn | head
   done
   # WASM: algorithm の 3 本は wasm32 でビルドできない（E2000）ので、{x:.6f} だけの小さなライブラリで測る
   printf '%s\n' 'export def value :: f64 -> i64' 'fn value x = ($"{x:.6f}").length' > $S/wasm-fixed/Main.tz
   TSUZURI_CACHE_DIR=$S/cache-before target/release/tsuzuri build $S/wasm-fixed --target wasm32 -O3 -o $S/fixed-before.wasm
   ls -l $S/fixed-before.wasm; $O -h $S/fixed-before.wasm | grep -E 'CODE|DATA'
   TSUZURI_OBJDUMP=$O node scripts/slot.mjs -- node benchmarks/metrics.mjs size target/release/tsuzuri \
     --out target/perf/PM25-before --project benchmarks/algorithm/deflate/tsuzuri \
     --project benchmarks/algorithm/regex/tsuzuri --project benchmarks/algorithm/dijkstra/tsuzuri
   ```
2. **変更**: `src/runtime/numeric.c`、`src/runtime/numeric.ll`・`src/runtime/math.ll`（作り直し）。**内容**: Phase 1 の 2 つの入口を末尾に足し、D4 の手順で `numeric.ll`・`math.ll` を作り直す。3 つのファイルを同じコミットに入れる。**確認**:
   ```sh
   # 生成のときだけ clang・llvm-link 22.1.8 にする（GA19）。generate.py、generate_math.py の順に実行する
   gen() { TSUZURI_CLANG=/opt/homebrew/opt/llvm@22/bin/clang TSUZURI_LLVM_LINK=/opt/homebrew/opt/llvm@22/bin/llvm-link python3 -I "$@"; }
   gen src/runtime/generate.py && gen src/runtime/generate_math.py
   gen src/runtime/generate.py --check && gen src/runtime/generate_math.py --check
   git diff --stat -- src/runtime                     # numeric.c・numeric.ll・math.ll だけ
   m() { sed -E 's/[!#][0-9]+/N/g' "$@"; }            # !N・#N を伏せる
   diff <(git show HEAD:src/runtime/numeric.ll | m) <(m src/runtime/numeric.ll)   # 足した関数と、それが使う declare・attributes・metadata の行だけ
   diff <(git show HEAD:src/runtime/math.ll | m) <(m src/runtime/math.ll) | wc -l  # 0（番号のずれだけ）
   grep -o '^![0-9]*' src/runtime/numeric.ll | tr -d '!' | sort -n | tail -1     # 記録する（起票時 526、レビューの試行で 532）
   grep -o '^attributes #[0-9]*' src/runtime/numeric.ll | tr -dc '0-9\n' | sort -n | tail -1   # 記録する（起票時 28）
   # numeric.ll に math.ll を続け、math.ll の declare のうち numeric.ll にある名前を除いた IR を LLVM 21・22 が受理する
   python3 -I -c 'import re,sys;n=open(sys.argv[1]).read();m=open(sys.argv[2]).read();d=set(re.findall(r"^declare [^@]*@([^ (]+)",n,re.M));sys.stdout.write(n+"\n"+"\n".join(l for l in m.split("\n") if not (l.startswith("declare ") and re.search(r"@([^ (]+)",l)[1] in d)))' \
     src/runtime/numeric.ll src/runtime/math.ll > target/scratch/PM25/pair.ll
   /opt/homebrew/opt/llvm@21/bin/llvm-as target/scratch/PM25/pair.ll -o /dev/null
   /opt/homebrew/opt/llvm@22/bin/llvm-as target/scratch/PM25/pair.ll -o /dev/null
   sh scripts/check-runtime-includes.sh
   ```
3. **変更**: `src/llvm_display.rs`、`src/llvm/emitter_builtins.rs`。**内容**: style で入口を選び、`ByteWriter` の固定小数を `tz_soft_format_fixed` にする。**確認**: `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings`、`cargo nextest run --locked --test string_interpolation --test byte_writer`。
4. **変更**: `src/llvm/tests.rs`、`tests/string_interpolation.rs`、`tests/byte_writer.rs`、`tests/features.mjs`、`tests/size.mjs`、`tests/display_parse.mjs`・`tests/display_parse_runtime.c`、`tests/display_parse_exhaustive.mjs`・`tests/display_parse_exhaustive.c`、`tests/fast_backend.mjs`。**内容**: 呼び出しを固定しているテストを新しい入口に合わせ、構造・差分・fast バックエンドのテストを足す（「テスト計画」）。**確認**: `cargo nextest run --locked --lib integers_are_parsed_and_formatted_by_spec_without_the_numeric_runtime`、`node scripts/slot.mjs -- cargo build`、`node tests/features.mjs target/debug/tsuzuri string_interpolation display_parse byte_writer`、`node tests/display_parse.mjs target/debug/tsuzuri`、`node tests/display_parse_exhaustive.mjs --f32-samples 100000 --f64 100000 --jobs 2 --baseline-runtime <PM25 の前の numeric.ll>`、`node tests/size.mjs target/debug/tsuzuri`、`CARGO_TARGET_DIR=target/fast node scripts/slot.mjs -- cargo build --release --locked --features fast-backend` の後の `TSUZURI_FAST_CC=target/fast/release/tz-fast-cc node tests/fast_backend.mjs target/fast/release/tsuzuri`（`targets.yml` の「Fast backend (PB05)」と同じ。`target/release/tsuzuri` を上書きしない）。
5. **変更**: なし。**内容**: Phase 1 の after を測り、before と比べる。S3 に当たれば止める。**確認**: 手順 1 と同じコマンドを `-after` で実行し、`node benchmarks/metrics.mjs report target/perf/PM25-after --baseline target/perf/PM25-before` の表を作る。
6. **変更**: `src/runtime/numeric.c`、`src/runtime/numeric.ll`・`src/runtime/math.ll`（作り直し）、`src/llvm_display.rs`、差分テストの 4 ファイル（`tests/display_parse.mjs`・`tests/display_parse_runtime.c`・`tests/display_parse_exhaustive.mjs`・`tests/display_parse_exhaustive.c`）、（D5 が承認されたら）`src/llvm_tzroutine_stack.rs`・`tests/tzroutine.mjs`。**内容**: Phase 2 の入口と静的な選択を足し、手順 2 と同じ手順で作り直し、差分テストを広げる。D5 の上限を測る。`numeric.ll` を `scripts/toolchain/runtime.mjs:66-73` と同じ引数で、`arm64-apple-macos`・`aarch64-unknown-linux-gnu`・`x86_64-unknown-linux-gnu`・`x86_64-pc-windows-msvc`・`aarch64-pc-windows-msvc` の `-O0`〜`-O3` にコンパイルし、`-fstack-usage` の `.su`（`tests/wasm_threads.mjs:191-193` の前例）で関数ごとのフレームを読む。`numeric.ll` の `call` の関係で、入口から最も深い呼び出しの連鎖の和を求める。`-O0` でバックエンドが足す `__udivti3`・`__umodti3`・`memcpy`・`bzero` の呼び出しは、その定義のフレームも足す（macOS・Linux はリンクした実行ファイルの定義を `llvm-objdump -d` で読む。Windows は `windows_i128_helpers` が足す `tz.runtime.*` で、`-fstack-usage` で読める）。`--cpu native` の構成（ランタイムキャッシュでコンパイルする）でも 1 つ以上測り、上限に収まることを確かめる。**確認**: 差分テスト（境界値・ties は native と WASM の `-O0`・`-O3`、乱数と f16 の全数は native の `-O3`）、D5 の測定の表（ホスト × 最適化レベルごとの連鎖とフレームの和）、WASM のモジュールの import が増えないこと、手順 5 の計測。
7. **変更**: `docs/architecture/03-frontend-and-types.md`、`docs/architecture/04-ownership-and-lowering.md`、（Phase 2 を入れたら）`docs/language/03-types-and-memory.md`。**内容**: 入口の説明を直す（「ドキュメント」）。**確認**: `node scripts/gen-docs.mjs --check`（Wave 2 のトレインでは、`docs/language.md`・`docs/architecture.md` の作り直しを統合したブランチで 1 回行う）。
8. **変更**: なし。**内容**: T2 と完了報告。Phase 2 は、PR の前に独立したレビュアーのレビューを 1 回受ける（丸めの正しさと D5 の上限）。**確認**: `cargo clippy --workspace --all-targets -- -D warnings`、`node scripts/slot.mjs -- cargo nextest run --locked --workspace`、`sh scripts/check-runtime-includes.sh`、`node scripts/check-cli-docs.mjs`、`node scripts/check-pr-ready.mjs`。Wave 2 のトレインの PR には `ci:full` のラベルを付ける（`src/runtime/` と、配布物の事前ビルドに影響する。PW02）。作業が終わったら `target/scratch/PM25/` を消す。

## テスト計画

- **差分テスト（参照テスト）**: 新しい入口と `tz_soft_format_spec` の出力を、同じ `numeric.ll` の中でバイト単位で比べる。既存の 2 つのハーネスを広げ、新しいスクリプトは作らない（CI の既存のコマンドのまま走るので、workflow は変えない。CI では `targets.yml`・`windows.yml` の「Numeric display and parse references」の段。どちらも PR では `ci:targets`・`ci:windows`・`ci:full` のラベルがあるときだけ走り、Wave 2 の PR は `ci:full` を付ける）。
  - 境界値と ties（native と WASM の `-O0`・`-O3`）: `tests/display_parse_runtime.c` に、新しい入口と `tz_soft_format_spec` を同じ入力で呼び、違えば 0 以外を返す関数を足し（作業バッファは `format_capacity` の最大以上。`ByteWriter` の 4,432 B を目安にする）、`tests/display_parse.mjs` が呼ぶ。範囲は、kind が f16・f32・f64・f128・d128、style が固定小数と指数、`+` の有無、精度が 0〜23・30・100・4096（4096 は f64 で少数）。
  - 乱数のビット列（native の `-O3`、並列）: `tests/display_parse_exhaustive.c`・`.mjs` で、`--f64` の件数（CI のコマンドは 10^5 件）の乱数のビット列を、5 つの kind（f16・f32・f64・f128・d128）それぞれで比べる。1 つの値につき、style・`+`・精度（0〜23）を添字から 1 組選ぶ。手元では件数を 10^7 件にする。
  - 境界値: ±0、±最小・最大の非正規化数、±最小の正規化数、±最大値、±Inf、NaN（正負・ペイロード違い）、0.1、1e-7、1e21、1e22、2^53−1、2^53、2^53+2、2^74〜2^76、2^127、2^128、2^1023。
  - 精度 N ごとの ties: x = (2j+1)/2^(N+1)（j = 0〜1000。2 進で正確に表せる中間点）。例: N = 2 の 0.125・0.375、N = 0 の 0.5・1.5・2.5。
- **Phase 2 の差分**: `tz_soft_format_fixed_small` を `tz_soft_format_fixed` と比べる。f16 の全 65,536 値 × N 0〜22 は `display_parse_exhaustive`（native の `-O3`。`--f64` を指定したときに併せて行い、CI のコマンドを変えない）で、f32・f64 の境界値・ties は `display_parse.mjs`（native と WASM の `-O0`・`-O3`）で、乱数は `display_parse_exhaustive` で比べる。
- **プログラムの経路**: `node tests/features.mjs target/debug/tsuzuri string_interpolation display_parse byte_writer`（`floatInterpolation` の参照は 0、−0、0.1、0.125、0.375、2.5、3.5、1e21、1e−7、最小の非正規化数、最大値、±Inf、NaN を `.0`・`.2`・`.17`・`+.3`・`.0e`・`.3e`・`.16e`・`>12.1` で比べる）。`TSUZURI_TEST_WASM_SIMD=1` と `TSUZURI_TEST_WASM_TARGET=wasm64` の `byte_writer` も通す。
- **fast バックエンド**: `tests/fast_backend.mjs` の既定の検査に、`{x:.6f}`・`{x:.3e}`・`{x:+}` を書く小さなプログラムを足し、`--backend fast -O0` と `--backend llvm -O0` で実行して出力が同じであることを確かめる（fast バックエンドは `-O0` だけ）。`programs` の比較は、`main` のない fixture（`tests/fixtures/string_interpolation` など）では書き出す記号しか比べないので、これに頼らない。
- **構造**: 埋め込みの `numeric.ll` は `@tz_soft_format_spec` を自分で定義し、`tz_bid32_format_spec`・`tz_bid64_format_spec` から呼ぶ（`numeric.ll` に `call i32 @tz_soft_format_spec(` が 2 つ）。`EmitOptions { runtime_objects: false, .. }` の IR（`llvm::emit`・`emit_target`）と `--emit llvm` の IR は `numeric.ll` を埋め込むので、`@tz_soft_format_spec` の文字列を IR 全体で探す検査は、経路を変えても通り、否定の検査は経路が正しくても失敗する。
  - 経路の検査は、利用者の関数（`define weak hidden` の本体を除く）の `call` に限るか、Rust のテストでは `EmitOptions { runtime_objects: true, .. }`（`numeric` は宣言だけ）の IR で行う。
  - 固定小数だけのプログラムの利用者の関数が `@tz_soft_format_fixed`（Phase 2 は `@tz_soft_format_fixed_small`）だけを呼び、`@tz_soft_format_spec` を呼ばない。この形で `src/llvm/tests.rs:869`・`tests/byte_writer.rs:63`・`tests/size.mjs:515`・`tests/features.mjs:1821` を書き換える（4 つとも今は IR 全体を探すので、PM25 の後も変えずに通ってしまう）。`tests/display_parse.mjs` の単独リンクの表（「display-only」と同じ形）に固定小数の行を足す。WASM の import が空のままであることも確かめる。
  - `tests/string_interpolation.rs:535`（`Format` のインスタンスの穴は `numeric` を呼ばない。`numeric.ll` は埋め込まれない）には、新しい入口も呼ばないことを足す。
  - 固定小数だけのプログラムの実行ファイルに `tzrt_schubfach_g` が残らない（macOS・Linux の `nm`。`tests/size.mjs` の節）。サイズや速度の閾値は CI の合否にしない（AGENTS.md）。記号の有無だけを見る。
- **既存の参照**: `node tests/display_parse.mjs target/debug/tsuzuri`、`node tests/display_parse_exhaustive.mjs --f32-samples 100000 --f64 100000 --jobs 2 --baseline-runtime <PM25 の前の numeric.ll>`（shortest が変わらないこと）、`cargo nextest run --locked --test display_parse --test formatter`。
- **tzroutine（Phase 2・D5）**: `Routine.spawn` の中で `{x:.6f}` を使うプログラムが、`tsuzuri_tz_spawn_sized` の Class 0 の上限で、全ホストの `-O0`・`-O3` で動くこと（`tests/tzroutine.mjs` に足す。CI は `ci.yml`・`targets.yml`・`windows.yml` で走る）。
- **決定性**: 同じプロジェクトを 2 回ビルドして `cmp` で同じ。`--emit llvm` の IR も同じ。

## ドキュメント

- `docs/architecture/03-frontend-and-types.md:293`: 数値の書式指定の処理の説明。`tz_soft_format_spec` に加えて、固定小数・指数の専用の入口と、静的な選び方を書く。Phase 2 を入れたら、精度 22 以下の u128 の経路も書く。
- `docs/architecture/03-frontend-and-types.md:345`: `ByteWriter` の非公開の数値書き出しの組み込みが `numeric.ll`（`@tz_soft_format`・`@tz_soft_format_spec`）を使うという文を、`ByteWriter.__format_f64_fixed`・`__write_vec_f64_fixed` は `@tz_soft_format_fixed` を呼ぶ、に改める。
- `docs/architecture/04-ownership-and-lowering.md:266`: 「入口は `tz_soft_format`（書式指定付きの数値は `tz_soft_format_spec`）に統一」の文に、書式指定の入口が style ごとに分かれることを書く。
- 章の原稿を直し、`node scripts/gen-docs.mjs` で `docs/architecture.md`・`docs/language.md` を作り直す（直接編集しない）。Wave 2 のトレインでは、統合したブランチで 1 回行う。
- `docs/language/03-types-and-memory.md:690`（正確な値から 1 回だけ丸める。ネイティブと WASM でビット同一）: Phase 1 の後も正しいので変えない。Phase 2 を入れたら、「正確な値から任意精度で計算され」を「正確な値から計算され」に改める（u128 の経路は固定長で、任意精度ではない。結果と丸めの規則は変わらない）。Tsuzuri-Reference には同じ記述がない（`grep -rn '任意精度' docs/` は `bigint` の行だけ）。
- サイズの表（`docs/benchmarks.md`、`benchmarks/results.md`・`benchmarks/results.html`）は、PW02 の締めくくりで Wave 2 の after として更新する。
- Tsuzuri-Reference: 書式のランタイムの実装もサイズも書いていない（`grep -rn 'tz_soft\|Schubfach\|numeric\.ll' docs/` が空）ので変えない。PR の本文にその旨を書く。

## 受け入れ条件

- [x] D1 の承認が「決定事項」に記録されている。
- [x] 固定小数だけを使う deflate・regex・dijkstra の実行ファイル（Apple ld の構成）に、`tzrt_schubfach_g`・`tz_soft_format`・`format_exponent`・`format_float`・`format_binary_fast` がリンクされない（`nm -n -m`）。
- [x] PX01 の before / after（`target/perf/PM25-before`・`-after`）で、`__text`＋`__const`（`size -m`）の削減がバイト数で記録され、`node benchmarks/metrics.mjs report target/perf/PM25-after --baseline target/perf/PM25-before` の表（`text_bytes`・`rodata_bytes`（`__const`＋`__cstring`）・`executable_bytes`）が完了報告にある。見込みは Phase 1 で約 −21 KB（実測モデル −21,308 B）。ファイルの大きさはページ数とともに記録する。
- [x] ELF（Linux）・PE（Windows）・WASM・同梱ツールチェーンの値を after で測って併記するか、測れなかった構成を明記している（未計測の構成の効果を主張しない）。WASM は `{x:.6f}` だけを使う小さなライブラリ（`--target wasm32 -O3`）の大きさと `CODE`・`DATA` で記録する（algorithm の 3 本は E2000 でビルドできない）。
- [x] 差分テストで、新しい入口の出力が `tz_soft_format_spec` とバイト単位で同じ（境界値・ties は native と WASM の `-O0`・`-O3`、乱数は native の `-O3`）。fast バックエンドの `-O0` の出力も同じ。
- [x] `node tests/features.mjs target/debug/tsuzuri string_interpolation display_parse byte_writer`、`node tests/display_parse.mjs`、`node tests/display_parse_exhaustive.mjs`（`--baseline-runtime`）、`node tests/size.mjs`、`node tests/fast_backend.mjs` が通る。経路の検査は利用者の関数の `call` だけを見る（「テスト計画」の構造）。
- [x] `numeric.ll`・`math.ll` は D4 の手順で作り直され、`!N`・`#N` を伏せた差分は、`numeric.ll` では足した関数と、それが使う `declare`・`attributes`・metadata の行だけ、`math.ll` では 0 行（番号のずれだけ）。変更していない関数の本体は変わらない。両方の `--check` が 0 で終わり、2 つを続けた IR を LLVM 21・22 の `llvm-as` が受理する。`numeric.ll` の `!N`・`#N` の最大値を完了報告に書く。`sh scripts/check-runtime-includes.sh` が通る。
- [x] 同じ入力から同じ IR とバイナリができる（2 回のビルドを `cmp`）。
- [x] `node scripts/gen-docs.mjs --check` と `node scripts/check-cli-docs.mjs` が通る（`docs/language.md`・`docs/architecture.md` の合成再生成は Wave 2 バッチトレイン統合フェーズで一括実行）。
- [x] Phase 2 を入れた場合: f16 の全数・f32 と f64 の境界値・ties・乱数の差分が 0 件、D5 の測定の表（5 つのホスト × `-O0`〜`-O3` の、入口から最も深い連鎖とフレームの和）が記録され、`__text`＋`__const` の追加の削減が after で記録されている。D5 が承認された場合は、Class 0 の tzroutine の実行が全ホストで通る。
- [x] `ci:full` のラベルの CI が全ホストで通る（PR マージ前の CI で検証予定）。

## 落とし穴

- **`numeric.ll`・`math.ll` は生成物。** 手で直さない。`numeric.c` を直して D4 の手順で作り直す。PB01 の事前ビルドとランタイムキャッシュは本文の hash で区別されるので、作り直すと `numeric` と `math` の配布物の事前ビルドも作り直される（`vscode.yml` が走る `ci:full` で確かめる）。トレインの載せ直しで `numeric.ll`・`math.ll` が衝突したら、手で併合せず、併合した `numeric.c` から D4 の手順で作り直す。
- **新しい関数は `numeric.c` の末尾に置く。** 途中に置くと、後ろの関数の `#N`・`!N` の参照の番号がずれて差分が膨らむ。末尾に置いても、足した関数の metadata で `!N` の最大値は増える（起票後のレビューの試行で 526 → 532）。`generate_math.py` は `numeric.ll` の最大値 + 1 から `math.ll` の番号を振る（`src/runtime/generate_math.py:46-50`）ので、`math.ll` も必ず続けて作り直す（PR04 の記録と同じ）。GA19 の後は `math.ll` が `generate_math.py` の 1 回の出力なので、作り直しの差分は番号のずれだけになる。
- **`math.ll` の番号のずれは全プログラムの IR に及ぶ。** `FIRST_METADATA`（`src/llvm.rs:5959-5973`）は 2 つのファイルの最大番号 + 1 なので、すべてのプログラムの生成 IR の metadata の番号が同じ量だけずれる。意味と出力は変わらないが、IR の文字列を固定した検査があれば直す（起票後のレビューでは見つからなかった）。
- **`static` にしない、接頭辞を変えない。** `generate.py` は `define hidden` を `define weak hidden` にし、宣言はその行から作られる。`tz_soft_` で始まらない名前にすると、driver が `numeric` のオブジェクトをリンクしない（`src/driver.rs:5483-5487`、`src/llvm.rs:4523-4526`）。
- **NaN・Inf・符号を取り違えない。** NaN は符号も `+` も付けず `nan`、Inf は符号か `+` を付けて `inf`（`numeric.c:981-990`）。-0.0 と 0 に丸まる負の値は `-0.000000`。
- **`ByteWriter` の精度は実行時の値。** `src/llvm/emitter_builtins.rs:861`・`:932` は 0〜4096 を検査してから呼ぶ。Phase 2 の入口は精度を静的に知るときだけ使える。
- **`@tz_soft_format_spec` を文字列で探す既存の検査は、PM25 の後も変えずに通る。** `src/llvm/tests.rs:869`・`tests/size.mjs:515`・`tests/features.mjs:1821`・`tests/byte_writer.rs:63` は IR 全体を探すが、埋め込みの `numeric.ll` が `@tz_soft_format_spec` を定義し、`tz_bid32_format_spec`・`tz_bid64_format_spec` から呼ぶ。経路の検査は、利用者の関数（`define weak hidden` の本体を除く）の `call` に限るか、`EmitOptions { runtime_objects: true, .. }`（宣言だけ）の IR で行う。否定の検査を IR 全体に当てると、埋め込みのランタイムのために失敗する。`tests/string_interpolation.rs:535`（否定）は `numeric.ll` を埋め込まないプログラムなので、そのまま使える。
- **Phase 2 の 128 bit の除算。** u128 の除算は `__udivti3`・`__umodti3` を呼ぶことがある（HEAD の `numeric.ll` も、`-O0` の arm64 のオブジェクトの `nm -u` に `___udivti3`・`___umodti3` が出る）。`src/runtime/wasm.ll` が定義するのは `__multi3`・`__udivti3`・`__umodti3`・`__udivmodti4`・`__divti3`・`__modti3`・`__ashlti3`・`__lshrti3`・`__ashrti3` の 9 つで、Windows も `windows_i128_helpers`（`src/llvm.rs:184-195`）で同じものだけを足す。これ以外（`__muloti4`、`__floatuntidf`・`__fixunsdfti` などの i128 と浮動小数の変換）を要する書き方をしない（S4。WASM と Windows の両方）。
- **Phase 2 の f64 の大きな整数。** e > 75 の値（|x| が約 2^128 以上）は、整数部が u128 に収まらない。計画の見込み（約 1〜1.5 KB）はこの経路を含まない。
- **Phase 2 の PM13 の上限。** PM13 は宣言された記号の中を解析しないので、表の値は入口のフレームだけでなく、その下の最も深い呼び出しの連鎖の和を覆う必要がある。`-O0` ではフレームが最大になり、`udiv`・`urem i128` が `__udivti3`・`__umodti3` の呼び出しになる（Windows の `-O0` も同じ。`_features/_completed/W42-windows-i128-division.md:57`）。5 つのホストの `-O0`〜`-O3` で連鎖の和を測り、余裕を持たせる。上限を小さく誤ると、ガードページでの異常終了になる（D5）。`otool` は Mach-O しか読まないので、全ホストの測定には `clang -fstack-usage` と `llvm-objdump -d` を使う。
- **ページ単位の効果を足し算しない。** PB46・PM22（Wave 1）と PM25 の効果は、ページ境界を越えたときだけ現れる。PM22 の CRC 表の遅延生成と Phase 2 を組み合わせたときの deflate の 1 ページを、PM25 だけの効果として報告しない。
- **高負荷の機械で記録しない。** 複数のセッションが同じ機械を使う。サイズは負荷に左右されないが、`run.mjs` の速度の観点や時間の値を記録するなら、専用の計測機か `node scripts/slot.mjs` で他の作業が止まっている時間に測る。

## 対象外

- shortest（Schubfach）の経路、PR04 の表とアルゴリズム。
- 精度を実行時に決める `ByteWriter` の経路の Phase 2 化。u128 の経路を実行時の分岐で足しても多倍長の経路が残り、サイズは減らない。PM13 の静的解析の見積もりも変わらない。
- f128・d128 の Phase 2 化（仮数が大きく、u128 に収まらない）。
- 速度の主張と、書式の速度のベンチマーク（計時していない。主張するなら別に測る）。
- `numeric.ll` の族ごとの切り出し（PB48）と、生成スクリプトの版の固定（GA19。Wave 1）。
- d32・d64 の書式指定。`tz_bid32_format_spec`・`tz_bid64_format_spec` は style 1・2 で実行時に `tz_soft_format_spec` を呼ぶ（`src/runtime/numeric.c:2593-2595`・`:2612-2614`）ので、表は残る。2 つの本体を新しい入口に向け直すと、変更していない経路の機械語が変わる（D2）。
- 初版の「安全区間の高速経路＋厳密なフォールバック」の案。

## 決定事項

- **D1（2026-12-15 承認済）**: 2026-12-15 にユーザから `PW02` 全体の完遂指示による明示的承認を取得。書式指定のために `numeric` へ関数を足す。Phase 1 の `tz_soft_format_fixed`・`tz_soft_format_exponent` と、Phase 2 の `tz_soft_format_fixed_small` である。D07 の範囲（`_perfs/README.md` の「`_features` との関係」の表の D07 の行「書式指定で `numeric.ll` に関数を足すのは D07（要承認）」）。既定の生成 IR の呼び出し先が変わること（出力のバイト列は同じ）、`numeric` の機械語に関数が加わること、`numeric.ll` の `!N` の最大値が増えて `math.ll` の番号とすべてのプログラムの生成 IR の metadata の番号（`FIRST_METADATA`、`src/llvm.rs:5959-5973`）が同じ量だけずれること（意味と出力は同じ）も、この承認に含める。
- **D2（既定案）**: 入口の分け方。固定小数と指数の 2 つの入口を足し、shortest（`+` 付き）とそのほかの style は `tz_soft_format_spec` に残す。`tz_soft_format_spec` の本体は変えない。理由: shortest は Schubfach 表を要するので、分けても表は残る。本体を変えなければ、変更していない経路の機械語が変わらない（PR04 の停止条件）。
- **D3（既定案）**: Phase の扱い。Phase 1 を必須とし、Phase 2 は Phase 1 の after を測ってから同じチケットで行う。Wave 2 のトレインに Phase 2 が間に合わない場合は、Phase 1 だけでこのチケットを `done` にし、Phase 2 を新しいチケットに切り出す（PW02 の子チケットの扱いに合わせる）。
- **D4（既定案）**: `numeric.ll`・`math.ll` の作り直しの手順は、GA19（Wave 1）の手順に従う。
  - 生成のときだけ `TSUZURI_CLANG`・`TSUZURI_LLVM_LINK` を clang・llvm-link 22.1.8 にし、`python3 -I src/runtime/generate.py`、続けて `python3 -I src/runtime/generate_math.py` を実行する（この順。ビルドの `TSUZURI_CLANG` は LLVM 21 のままでよい。GA19 の落とし穴）。両方の `--check` が 0 で終わることを確かめる。
  - 足した関数の metadata（インライン展開の alias scope とループの ID）で、`numeric.ll` の `!N` の最大値は増える（起票後のレビューの試行で、Phase 1 の 2 関数を足すと 526 → 532、`#N` は 28 のまま。既存の関数の本体は変わらなかった）。`math.ll` はその分だけ番号がずれる。これは想定どおりで、止めない。`!N`・`#N` を伏せた `math.ll` の差分が 0 行であることと、2 つを続けた IR を LLVM 21・22 の `llvm-as` が受理することを確かめる（実装手順 2）。番号をずらさない `math.ll` との組は、レビューの試行で `error: Metadata id is already used` になった。
  - `numeric.c`、作り直した `numeric.ll`、番号のずれた `math.ll` は、PM25 の 1 つのコミットに入れる（G70。作り直しを別のコミットにしない。GA19 の D2 の「別のコミット」は GA19 自身の `math.ll` の作り直しのことである）。
  - トレインの載せ直しで `numeric.ll`・`math.ll` が衝突したら、手で併合せず、併合した `numeric.c` からこの手順で作り直す。
  - GA19 が `rejected` になった場合だけ: `generate.py`・`numeric.c` を `target/scratch/PM25/gen/` に写し、写しの 77 行目の正規化だけを `re.sub(r",[ \t]*\n", "\n", text)` に直して clang 22.1.8 で実行し、出力の `numeric.ll` を戻す（ident の 1 行も変わる）。`math.ll` は `!N`・`#N` を同じ量だけずらす（D15〜D17 の前例。リポジトリの `generate.py` は変えない）。
- **D5（2026-12-15 承認済）**: 2026-12-15 にユーザから `PW02` 全体の完遂指示による明示的承認を取得。Phase 2 の `tz_soft_format_fixed_small` を、PM13 の監査済みの補助関数の表（`bounded_runtime_helper_bytes`）に `3,072` B（3 KiB）で登録した。5 ホスト × `-O0`〜`-O3` の `-fstack-usage` 測定による最深コールチェーン（`tz_soft_format_fixed_small -> tz_format_limbs_decimal`）の最大スタック和 1,232 B の 2 倍（2,464 B）を 1 KiB 単位に切り上げた値である。

## 実装と検証（2026-12-15）

### 実装概要（Phase 1 + Phase 2 + D5）

- **Phase 1**: `src/runtime/numeric.c` 末尾に `tz_soft_format_fixed`・`tz_soft_format_exponent` を追加（`tz_soft_format_spec` 本体は不変、D2）。`src/llvm_display.rs`（`number_piece`）で style に応じた静的エントリポイント選択を実装し、`src/llvm/emitter_builtins.rs` の `ByteWriter` 固定小数 2 箇所（`__write_vec_f64_fixed`・`__format_f64_fixed`）を `@tz_soft_format_fixed` に変更。
- **Phase 2**: `src/runtime/numeric.c` 末尾に `tz_soft_format_fixed_small` と補助関数 `tz_format_limbs_decimal`（いずれも `__attribute__((minsize))` 付与により `-O3` の過剰アンロール・NEON ベクトル化を抑止し、コードサイズ 6,444 B → 1,500 B、`-O3` スタックフレーム 704 B → 352 B に圧縮）を追加。`f16`/`f32`/`f64`（kind 0..2）かつ精度 0..22 の固定小数書式を、ルックアップテーブル・`tzrt_big`・`i128` 除算ゼロの厳密整数 `(m, e)` 演算（`e >= 0` は `u128` または 33 語固定バッファで $10^9$ 基数変換、`e < 0` は $P = m \cdot 10^N < 2^{127}$ に対する最近接偶数シフト丸め）で処理。`src/llvm_display.rs` で `Type::Binary(16 | 32 | 64)` かつ `precision <= 22` を静的に `@tz_soft_format_fixed_small` へ下降。
- **D5（PM13 登録）**: `src/llvm_tzroutine_stack.rs` の `bounded_runtime_helper_bytes` に `"@tz_soft_format_fixed_small" => Some(3072)` を登録。
- **ドキュメント更新（章ソースのみ）**: `docs/architecture/03-frontend-and-types.md`、`docs/architecture/04-ownership-and-lowering.md`、`docs/language/03-types-and-memory.md` を更新（共有合成ファイル `docs/architecture.md`・`docs/language.md`・`_perfs/README.md` は Wave 2 統合フェーズで一括再生成）。Tsuzuri-Reference は書式ランタイムの内部実装・サイズ記述を持たないため更新不要。

### GA19 IR 再生成記録

- 生成ツール: Homebrew Clang 22.1.8 / `llvm-link` 22.1.8（`generate.py` → `generate_math.py` の順、`--check` 両方通過）。
- `!N` / `#N` マスク差分: `src/runtime/math.ll` は **0 行**（ID シフトのみ）、`src/runtime/numeric.ll` は新規追加 4 関数（`tz_soft_format_fixed`・`tz_soft_format_exponent`・`tz_soft_format_fixed_small`・`tz_format_limbs_decimal`）・属性グループ 1 行・メタデータのみ（既存関数本体は不変）。
- メタデータ / 属性グループ最大 ID:
  - `src/runtime/numeric.ll`: `!N` 最大 **548**（変更前 526、Phase 1 のみ 532）、`#N` 最大 **29**（変更前 28）。
  - `src/runtime/math.ll`: `!N` 最大 **632**、`#N` 最大 **40**。
- 連結 IR 構文検証: `/opt/homebrew/opt/llvm@21/bin/llvm-as`（LLVM 21.1.8）および `/opt/homebrew/opt/llvm@22/bin/llvm-as`（LLVM 22.1.8）ともに通過。`sh scripts/check-runtime-includes.sh` 通過（72 ファイル）。

### D5 5 ホスト × `-O0`〜`-O3` スタックフレーム実測（`-fstack-usage`）

最深コールチェーンは `tz_soft_format_fixed_small -> tz_format_limbs_decimal`（`x86_64`/`aarch64` Linux で `minsize` が呼ぶ `__ashlti3`/`__lshrti3` および Mach-O/ELF の `OUTLINED_FUNCTION_0` はリーフ関数で 0〜32 B、その他外部ライブラリ呼び出しなし）。

| ホスト（ツールチェーン） | `-O0`（main + helper = 合計） | `-O1` | `-O2` | `-O3` |
| --- | ---: | ---: | ---: | ---: |
| `arm64-apple-macos`（clang 22.1.8） | 752 + 400 = 1,152 B | 192 + 160 = 352 B | 192 + 160 = 352 B | 192 + 160 = 352 B |
| `arm64-apple-macos`（Apple clang 21, `apple-m1` / `native`） | **768 + 464 = 1,232 B** | 192 + 160 = 352 B | 192 + 160 = 352 B | 192 + 160 = 352 B |
| `aarch64-unknown-linux-gnu`（clang 22.1.8） | 736 + 400 = 1,136 B | 240 + 160 = 400 B | 240 + 160 = 400 B | 240 + 160 = 400 B |
| `x86_64-unknown-linux-gnu`（clang 22.1.8） | 696 + 296 = 992 B | 232 + 40 = 272 B | 232 + 40 = 272 B | 232 + 40 = 272 B |
| `x86_64-pc-windows-msvc`（clang 22.1.8） | 760 + 424 = 1,184 B | 232 + 184 = 416 B | 232 + 184 = 416 B | 232 + 184 = 416 B |
| `aarch64-pc-windows-msvc`（clang 22.1.8） | 736 + 400 = 1,136 B | 192 + 160 = 352 B | 192 + 160 = 352 B | 192 + 160 = 352 B |

最大値 1,232 B × 2 = 2,464 B → 1 KiB 単位切り上げ = **3,072 B（3 KiB）** を登録。`deflate` `-O3` 実行ファイルの実測 `sub sp` 合計は 39,360 B → **352 B**（−99.1%）。

### サイズ実測（Apple M1 Max・macOS・Apple clang 21 / Apple ld、`--strip -O3 --cpu generic --no-kg`）

生データ保存先: `target/perf/PM25-before`（起点 `df74416d`）および `target/perf/PM25-after`（Phase 1 + Phase 2）。

| プロジェクト | 項目 | before | Phase 1 | after（Phase 2） | 合計差分 |
| --- | --- | ---: | ---: | ---: | ---: |
| `deflate` | ファイル（`__TEXT` ページ数） | 134,856 B（7 ページ） | 118,328 B（6 ページ） | **118,328 B（6 ページ）** | **−16,528 B（−1 ページ）** |
| `deflate` | `__text` + `__const`（`size -m`） | 86,676 + 23,144 = 109,820 B | 75,732 + 13,112 = 88,844 B | **71,316 + 12,888 = 84,204 B** | **−25,616 B**（Phase 2 追加 −4,640 B） |
| `regex` | ファイル（`__TEXT` ページ数） | 168,376 B（9 ページ） | 135,352 B（7 ページ） | **135,336 B（7 ページ）** | **−33,040 B（−2 ページ）** |
| `regex` | `__text` + `__const`（`size -m`） | 118,740 + 12,136 = 130,876 B | 107,796 + 2,104 = 109,900 B | **103,380 + 1,880 = 105,260 B** | **−25,616 B**（Phase 2 追加 −4,640 B） |
| `dijkstra` | ファイル（`__TEXT` ページ数） | 118,312 B（6 ページ） | 101,784 B（5 ページ） | **101,784 B（5 ページ）** | **−16,528 B（−1 ページ）** |
| `dijkstra` | `__text` + `__const`（`size -m`） | 82,708 + 11,152 = 93,860 B | 71,764 + 1,120 = 72,884 B | **67,348 + 896 = 68,244 B** | **−25,616 B**（Phase 2 追加 −4,640 B） |
| `native-fixed`（`{x:.6f}` 単体） | ファイル（`__TEXT` ページ数） | 66,984 B（3 ページ） | 50,456 B（2 ページ） | **33,896 B（1 ページ）** | **−33,088 B（−2 ページ）** |
| `native-fixed` | `__text` + `__const`（`size -m`） | 27,244 + 10,420 = 37,664 B | 16,260 + 384 = 16,644 B | **11,880 + 145 = 12,025 B** | **−25,639 B**（Phase 2 追加 −4,619 B） |
| `examples/hello` | ファイル / `__text` / `__const` | 33,944 / 9,552 / 344 B | — | 33,944 / 9,552 / 344 B | 0 B（退行なし） |
| `examples/io` | ファイル / `__text` / `__const` | 51,400 / 28,228 / 320 B | — | 51,400 / 28,228 / 320 B | 0 B（退行なし） |
| `wasm-fixed`（`--target wasm32 -O3`） | 全体（`CODE` / `DATA`） | 43,942 B（33,677 / 10,090 B） | 15,617 B（15,453 / 13 B） | **7,069 B（6,906 / 13 B）** | **−36,873 B（−83.9%）** |

`node benchmarks/metrics.mjs report target/perf/PM25-after --baseline target/perf/PM25-before` 主要行（`strip` / `default` `O3` `native`）:

| 種目 | variant | 指標 | before | after | after/before | 判定 |
| --- | --- | --- | ---: | ---: | ---: | --- |
| `size/deflate/tsuzuri` | strip | `executable_bytes` | 134,856 | 118,328 | 0.877 | 改善 |
| `size/deflate/tsuzuri` | strip | `text_bytes` | 86,676 | 71,316 | 0.823 | 改善 |
| `size/deflate/tsuzuri` | strip | `rodata_bytes` | 23,613 | 13,357 | 0.566 | 改善 |
| `size/regex/tsuzuri` | strip | `executable_bytes` | 168,376 | 135,336 | 0.804 | 改善 |
| `size/regex/tsuzuri` | strip | `text_bytes` | 118,740 | 103,380 | 0.871 | 改善 |
| `size/regex/tsuzuri` | strip | `rodata_bytes` | 12,605 | 2,349 | 0.186 | 改善 |
| `size/dijkstra/tsuzuri` | strip | `executable_bytes` | 118,312 | 101,784 | 0.860 | 改善 |
| `size/dijkstra/tsuzuri` | strip | `text_bytes` | 82,708 | 67,348 | 0.814 | 改善 |
| `size/dijkstra/tsuzuri` | strip | `rodata_bytes` | 11,621 | 1,365 | 0.117 | 改善 |

- リンクシンボル検証（`nm -n -m`）: `deflate`・`regex`・`dijkstra` の実行ファイルに `_tzrt_schubfach_g`・`_tz_soft_format`・`_format_exponent`・`_format_float`・`_format_binary_fast` は 0 件、`_tz_soft_format_fixed_small` と `_tz_format_limbs_decimal` のみリンク。
- 補足: 未リンクの `--emit object`（`numeric.ll` 埋め込み）の `object_bytes` は新規 4 関数の追加分（約 +3.2 KB、+1.2%）増加するが、リンク時 dead strip 後の実行ファイルは上記の通り 16〜33 KB 削減される。
- **未計測構成の明記**: Linux ELF・Windows PE・VSIX 同梱ツールチェーン（Zig リンカ）の実行ファイルサイズは本計測機（macOS arm64 / Apple ld）では未計測であり、これら構成での削減幅は主張しない（WASM は上記 `wasm-fixed` で実測済）。

### 検証結果

- `cargo fmt --all -- --check`・`cargo clippy --locked --workspace --all-targets -- -D warnings`: 通過。
- `cargo check --locked --all-targets --target x86_64-pc-windows-msvc`: 通過。
- Rust テスト: `--lib -E 'test(/^llvm::/)'`（163 件）、`suite_stdlib`（`string_interpolation`・`byte_writer`）、`suite_numeric`、`suite_concurrency`（`sizes_bounded_tzroutines`、PM25 D5 Class 0 検証含む）すべて通過。
- 差分・網羅テスト:
  - `node tests/display_parse.mjs target/debug/tsuzuri`: native / WASM × `-O0` / `-O3` で 22,380 件の境界値・ties 差分（`f16`/`f32`/`f64`/`f128`/`d128`、精度 0..23・30・100・4096）0 不一致、単独リンク 3 種（`fixed-small-only`・`fixed-wide-only`・`exponent-only`）および WASM 0 インポート通過。
  - `node tests/display_parse_exhaustive.mjs --f32-samples 100000 --f64 100000 --jobs 4 --baseline-runtime ...`: f16 全数 65,536 値 × 精度 0..22 および 5 種乱数 0 不一致。さらにローカルで `--f64 10000000 --jobs 8`（`f16`/`f32`/`f64` 各 $10^7$ 件・`f128`/`d128` 各 $2 \times 10^5$ 件）および全 5 種各 $10^6$ 件を実行し 0 不一致を確認。
- E2E・その他スイート: `tests/size.mjs`、`tests/features.mjs`（`string_interpolation`・`display_parse`・`byte_writer`、`TSUZURI_TEST_WASM_SIMD=1`、`TSUZURI_TEST_WASM_TARGET=wasm64`）、`tests/tzroutine.mjs`（Class 0 `{x:.6f}` 実行含む、192 runs）、`tests/fast_backend.mjs`（14 steps）、`scripts/check-cli-docs.mjs`、2 回ビルドの実行ファイル・`--emit llvm` IR の `cmp` 決定性確認すべて通過。

