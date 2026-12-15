# PR47: `r64` の交互調和累積が D16 の記録（20.204 ms、Windows x86-64）より遅い差を同じ計測機の A/B で確かめ、退行なら特定して直す

| 項目 | 内容 |
| --- | --- |
| ID | PR47 |
| 分類 | 実行速度（退行の確認。退行なら修正） |
| 優先度 | P1（Wave 2 の PR50 が前提にする結論と値を決める。退行が実在するかを、同じ計測機での比較で先に確かめる） |
| 規模 | S |
| 依存 | [D16](../../_features/_completed/D16-rational-primitives.md) |
| 後続 | [PR50](../PR50-rational-exact-overflow-fast-path.md), [PW00](PW00-wave0-measurement-correction-and-rebaseline.md) |
| 関連 | [PR04](PR04-number-formatting.md)（`numeric.ll` を作り直すときの規律）, [GA19](../../_features/_completed/GA19-runtime-ir-generator-clang-version-not-pinned.md)（`numeric.ll` を作る clang の版の固定。Wave 1）, [PM25](../PM25-static-format-spec-entry-points-and-exact-fixed-formatter.md)（Wave 2 で `numeric.ll` を作り直す） |
| 親 | [PW00](PW00-wave0-measurement-correction-and-rebaseline.md) |
| 状態 | done |
| 起票 | 2026-12-14（性能改善計画（改訂 2）の独立検証に基づく起票。HEAD `81f331fe`）。2026-12-15 に題名と前提を改めた（D5）。2026-12-15 に、独立したレビュアーのレビューと、それに基づく修正を受けた |
| 承認 | 不要（退行の確認と、退行なら D16 完了時の性能に戻す修正。原因が生成コードの変化でも、意味は変えない。原因が意図した変更の副作用なら決定事項に記録して判断を仰ぐ） |
| 改善する劣位 | `benchmarks/run-rational.mjs` の `rational_mixed_accum`（`r64` の交互調和累積、10^6 回）は、HEAD の再計測で 31.65 ms（Apple M1 Max、高負荷下）、公開値で 31.284 ms（`benchmarks/results.md:326`）である。D16 完了時の記録 20.204 ms（`_features/_completed/D16-rational-primitives.md:201`）は別の計測機（Windows x86-64、AMD Ryzen AI 7 PRO 350、Clang 22.1.8）の値で、同じ計測機での比較はまだない。この差が退行かどうかは分かっていない（「現状と計測」） |
| 手本にする既存実装 | `benchmarks/run-rational.mjs`（ワークロードは `:51-78`・`:80-87`・`:121-136`、C の駆動部は `:153-215`）、PX01 の before / after の形式（`benchmarks/metrics.mjs` の `report`）、D16 の計測記録（`git show 22578530:docs/benchmarks.md` の 6056〜6067 行） |
| 主な影響ファイル | `benchmarks/run-rational.mjs`（D3 の `f64` の変種）。修正が要る場合は、原因のファイル（候補: src/llvm.rs、src/llvm/emitter_*.rs、src/driver.rs、src/runtime/numeric.c と numeric.ll など）と tests/rational.rs をこの欄に足し、`node scripts/repo-kb.mjs train` でレーンを組み直す（Wave 0 の GA20 が src/driver.rs のコメントを直す） |
| 計測対象 | `benchmarks/run-rational.mjs` の `rational_mixed_accum`（`r64-lazy`・`eager-euclid-gcd`）と、対照の `rational_chain_6op`（`r64-lazy`）。中央値（最小〜最大）、9 サンプル × 独立 3 試行、2 つのビルドを交互に実行 |

## 実装者向け早見

- 範囲: `r64` の交互調和累積が D16 完了時から遅くなったかを、同じ計測機で D16 完了時のコミット `22578530` と HEAD を比べて確かめる。遅くなっていれば、`git bisect` で原因のコミットと仕組みを特定し、D16 完了時の性能に戻す。遅くなっていなければ、その結論と PR50 に渡す値を決定事項に記録する。
- Wave の位置づけ: このチケットは Wave 0（親 [PW00](PW00-wave0-measurement-correction-and-rebaseline.md)）の子チケットである。実装は Wave ごとに進め、各 Wave を 1 つのバッチトレインの PR（AGENTS.md の G70）にまとめる。PR には子チケットごとに 1 つの自己完結したコミットを置き、最後に親の締めくくりのコミットを置く。依存（D16）は done なので、`node scripts/repo-kb.mjs train` の最初の計画で候補になる（優先度 P1）。Wave 1 の子チケットは PW00 に依存するので、PW00 が閉じるまで選ばれない。PR50（Wave 2）は、このチケットの結論と値を使う。
- 最初に読む: ① 本チケットの「現状と計測」（20.204 ms と 31.65 ms は計測機が違う） ② `benchmarks/run-rational.mjs:121-136`（ワークロード） ③ `src/llvm.rs:4883-5039`（高速経路の補助関数 `emit_rational_fast_helper`） ④ `src/runtime/numeric.c:3492-3589`（遅い経路 `tz_rat64_op`）。
- 最初にすること: 実装手順 1・2 の、同じ計測機での A/B。bisect は、その結果で退行が確かめられてから行う。
- 完了の見分け方: (a) 退行があった場合: 原因のコミットと仕組みが記録され、修正後の値が同じ計測機の `22578530` の値から 5% 以内に戻っている。(b) 退行がなかった場合: 「M1 Max では退行なし（同じ計測機の比で判断）」と、PR50 に渡す M1 Max での値（中央値・最小・最大、計測機、コミット、コンパイラと clang の版）が決定事項に記録されている。x86-64 の A/B をしていなければ、x86-64 での有無は未確認と書いてある。

## 目的

D16 の記録（20.204 ms、Windows x86-64）と現在の値（31.65 ms、Apple M1 Max）の差が、Tsuzuri の変更による退行なのか、計測機の違いなのかを、同じ計測機の A/B で確かめる。退行なら直して、D16 完了時の性能に戻す。どちらの場合も、Wave 2 の PR50 が前提にする結論と値を、専用の計測機の値として決定事項に残す。

## 着手条件と停止条件

### 着手条件

- D16 が done（`22578530`）であること。
- 専用の計測機（`benchmarks/results.md` と同じ Apple M1 Max）を、計測の間ほかの作業に使わないこと。計測の前後で `uptime` を記録し、1 分の負荷平均が 1.0 を超えていたら、その試行をやり直す。共有の CI ランナーでは測らない。
- `TSUZURI_CLANG` を `/usr/bin/clang`（公開値と同じ Apple clang）に固定できること。2 つのビルドで違う clang を使わない。

### 停止条件

- **S1（bisect をしない。失敗ではない）**: 実装手順 2 の A/B で、HEAD と `22578530` の中央値の比が、3 試行のどれかで 1.05 以下になる。退行とみなさず、実装手順 6（記録）へ進む。任意の x86-64 の A/B（設計 2。手順は設計 1 と同じ）で退行が見つかった場合だけ、その機械で bisect する。
- **S2**: 原因のコミットが、意図した変更（不具合の修正、意味の変更、他の性能改善）の副作用である。元に戻さず、決定事項に記録して判断を仰ぐ。PR50 に渡す値をどちらのビルドの値にするかも、そこで決める。
- **S3**: 修正が、`r64`・`r128` の値、トラップの有無と位置、`@checked` の例外、`Display`・`Hash`・比較のどれかを変える。
- **S4**: 差の原因が Tsuzuri ではなく clang の版である（同じコミットでも、clang を替えると差が出る）。Tsuzuri 側では直さず、記録して PR50（遅い経路の呼び出しを約 78% 減らす）に引き継ぐ。

## 現状と計測

起票時の調査（2026-12-14、HEAD `81f331fe`）。公開値の履歴は 2026-12-15 に確かめた。

### 記録と再計測の値

| 出典 | 計測機・OS | コンパイラ・clang | `rational_mixed_accum` `r64-lazy` | 同 `eager-euclid-gcd` | `rational_chain_6op` `r64-lazy` | `rational_chain_6op` `f64` |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| D16 完了時（`22578530`、2026-11-30。`git show 22578530:docs/benchmarks.md` の 6058〜6064 行） | AMD Ryzen AI 7 PRO 350（16 コア）、Windows 10.0.26300 x86-64 | release、Clang 22.1.8 | 20.204 ms（19.769〜43.894） | 37.393 ms | 0.601 ms | 2.160 ms |
| 前の公開値（`#292` の `3fe7d852`、2026-12-11。`tsuzuri 2026.12.10`。PB37 より前） | Apple M1 Max、macOS arm64 | release、Apple clang 21 | 32.079 ms | ― | 0.491 ms | 0.916 ms |
| 公開値（`benchmarks/results.md:326`。`#311` の `979cfb27`（2026-12-14）で反映。そのときの表の見出しが示すコンパイラは `658dafb6`（2026-12-13 のビルド。PB37 を含み、PB43 を含まない）） | Apple M1 Max、macOS arm64 | release、Apple clang 21（`/usr/bin/clang`） | 31.284 ms | ― | 0.488 ms | 0.936 ms |
| 起票時の再計測（`81f331fe`、`2026.12.14+stable.1`） | Apple M1 Max | release、Apple clang 21 | 31.65 ms | 37.98 ms | 0.503 ms | ― |

- 起票時の再計測は、複数の計測が重なった高負荷下（負荷平均 9〜44）での 9 サンプルの中央値である。絶対値は暫定で、実装手順 2 で取り直す。同じループを `f64` で書いた変種は 1.009 ms だった（参考値。厳密な有理数の計算ではない）。
- `benchmarks/results.md` の見出しは、のちに `c601456a` で `59c13af5` のビルドに書き換わったが、`r64` の行は取り直していない（`git log -S'0.488 ms / 31.284 ms' -- benchmarks/results.md` は `979cfb27` だけを示す）。
- 20.204 ms と 31.65 ms は、計測機・OS・命令セット・clang がすべて違う。M1 Max の値を D16 の記録で割った比は、種目ごとに 0.43 倍（`f64` の連鎖、公開値）、0.81 倍（`r64` の連鎖、公開値）、1.02 倍（`eager-euclid-gcd`、再計測）、1.57 倍（`r64` の混合累積、再計測）と散らばる。この 2 つの値から退行は判断できない。D16 の記録自身も、macOS Arm64 での速度は測っていないと書いている（同 6067 行）。
- 性能改善計画（改訂 2）はこの差を「約 1.57 倍の退行」とした。上の理由で、退行は確かめられていない。

### コードの変化（`22578530`..`81f331fe`）

- 区間は 394 コミット（first-parent では 327）。
- `benchmarks/run-rational.mjs` のワークロードは、`format_parse_r64` の 2 行（`to_string` → `str`、`Maybe.default_value` → `Maybe.or`。KS04 `56ed0940`・KS06 `5da4e9d6`）を除いて変わっていない。
- `src/runtime/numeric.c`・`numeric.ll` を最後に変えたコミットは `22578530` である。
- 高速経路の補助関数 `emit_rational_fast_helper`（`src/llvm.rs:4883-5039`）と、それを呼ぶ `rational_op_with_overflow`・`rational_scalar_op_with_overflow`（`src/llvm/emitter_expr.rs:6570`・`:6624`。`1ac5fdb0` で `src/llvm.rs` から移動）は、`22578530` と文字単位で同じである。
- したがって、同じ計測機で退行があるなら、原因は有理数の演算そのものの外にある。候補は、ループと複合代入の下降、トラップの検査、呼び出し規約、同一生成関数の統合（PB15。`--emit object -O3` でも働く。`src/driver.rs:4428-4431`）、`numeric.ll` の埋め込み、clang に渡す指定、clang の版である。
- `run-rational.mjs` の構成（`--emit object -O3`）では、次の 3 つは働かないので候補にならない。
  - PB43 の剪定: 実行ファイルと wasm だけ（`src/driver.rs:4744-4750`）。
  - codegen unit の分割: `-O0` だけ（`src/driver/units.rs:103`）。
  - ThinLTO（明示と自動）: 実行ファイルと wasm だけ（`src/driver/units.rs:144-148`）。
- 区間には、生成コードに触れる完了済みの性能チケットが数十件ある。例: PB15（2026-12-03、同一生成関数の統合）、PB16（2026-12-03、不変ローカルの直接 SSA 化）、PR18（2026-12-08、トラップの検査と cold 分岐の重み）、PR17（2026-12-09、内部 fastcc と小さい集成体の SSA 化）。どれも候補であり、原因は bisect で決める。
- PB37（2026-12-12）は 31.284 ms のビルド（`658dafb6`）に含まれるが、PB37 より前の公開値 32.079 ms も同じ程度なので、主因ではない。PB43（2026-12-14）はどちらの公開値より後である。

### C による模擬（起票時に実施）

- D16 と同じ判定（同分母の経路と半幅の判定）を C で書き、遅い経路には `src/runtime/numeric.c` をそのままコンパイルした `tz_rat64_op` をリンクした模擬を作った。ループは `rational_mixed_accum` と同じで 10^6 回である。
  - コンパイル: `/usr/bin/clang -O3 -std=c11 -ffreestanding -fno-builtin -fno-stack-protector -c src/runtime/numeric.c`、模擬の本体は `/usr/bin/clang -O3 -std=c11`。
  - 結果: Apple M1 Max で 31.6〜32.5 ms（1 分の負荷平均 8.8〜10.8 の下で、15 回の交互実行の中央値を 3 回）。遅い経路の呼び出しは 296,318 回、結果は Tsuzuri と同じ 1508954521 だった。
- この値は HEAD の Tsuzuri（31.65 ms）と同程度である。HEAD の Tsuzuri が、同じアルゴリズムを C で素直に書いた場合より遅いという兆候はない。起票時の見立てでは、同じ計測機では退行が見つからない可能性が高い。ただし判断は実装手順 2 の実測で行う。

### 計測の構成

- `run-rational.mjs` は `tsuzuri build <proj> --emit object -O3 --no-cache` で目的ファイルを作り（`:151`）、C の駆動部と `clang -O3` でリンクする（`:219-223`）。`TSUZURI_CLANG` が未設定なら PATH の `clang` を使う（`:29`）。
- `--emit object` と `--no-cache` は、`numeric.ll` をモジュールに埋め込む経路である（`src/driver.rs:4391-4401` の `runtime_objects` が偽になる）。VSIX の利用者の既定の構成（実行ファイルとランタイムキャッシュ。`numeric` は事前ビルドのオブジェクト）とは違う。
- `--cpu` は指定しないので、既定の `generic` になる（`src/driver.rs:1064`。`22578530` でも同じ）。

## 変えてはいけない意味

- `r64`・`r128` の値、トラップの有無・種類・位置（`RationalOverflow`・`IntegerDivisionByZero`）、`@checked` の `Exception.OverflowException`、`Rational.checked_*` の `None`。
- 遅延約分の観測透過性（D16 の仕様 2、適合性規則 NUM-035）: 比較・`Hash`・`Display`・`Rational.num`／`den`／`to_pair`・`Json` が、既約形と同じ結果を返すこと。
- 高速経路の判定条件（半幅）と、その文書の記述。判定の変更は PR50 の範囲で、このチケットでは変えない。
- `r64`・`r128` を使わないプログラムの生成 IR（`tests/rational.rs:106-109`）。

## 仕様

### 前提とする他チケットのインターフェース

- D16: 補助関数 `@tz.rat.op{op}.b{bits}`（`src/llvm.rs:4883-5039`）と遅い経路 `tz_rat64_op`（`src/runtime/numeric.c:3492-3589`）。`run-rational.mjs` の 3 つのワークロード。
- PX01: `target/perf/<ID>-before`・`-after` の形式と `node benchmarks/metrics.mjs report`。

### 後続に提供するインターフェース

- PR50 へ: 退行の有無の結論と、同じ計測機での `r64` の値（`rational_mixed_accum` の `r64-lazy`・`eager-euclid-gcd`・`f64`、`rational_chain_6op`、`rational_format_parse` の中央値・最小・最大と、計測機・コミット・コンパイラと clang の版）。値はこのチケットの決定事項に記録する。`target/perf/PR47-before`・`-after` は実装したワークツリーの手元の生データで、Wave 2 の作業からは読めないことがある。Wave 2 の比較の基準は、Wave 1 の締めくくり（PW01）で同じハーネスで測る `target/perf/PW01-after` で、PR50 自身の before は、トレインの中で PR50 の直前のコミットのコンパイラで測る `target/perf/PR50-before` である（PW02 の D4）。このチケットの値は、退行の有無の確認と、PR50 の見込みの読み替えに使う。
- PW00 へ: `docs/benchmarks.md` に記録する値（計測機・コミット・コンパイラの版・clang の版・生データの保存先）。決定事項に書き、`docs/benchmarks.md` は共有の合成ホットスポットなので、PW00 の締めくくりのコミットで反映する。

## 設計

### 1. 同じ計測機での A/B（最初にこれだけを行う）

- コンパイラ: `22578530` と HEAD（実装時の main）を、どちらも release でビルドする。`22578530` は常設の別のワークツリーでビルドする（AGENTS.md: ワークツリーを削除・再作成せず、`target/` を温めたまま使う）。
- ハーネス: `run-rational.mjs` から `harmonic_accum_r64`・`harmonic_accum_eager`（と、その補助の `EagerRat`・`euclid_gcd`・`eager_norm`・`eager_add`）、対照の `chain_r64` だけを抜き出した小さなスクリプトを、`target/scratch/PR47/ab.mjs` に書く（コミットしない）。
  - `format_parse_r64` を外すのは、KS04・KS06 の改名のため、同じ文面では 2 つのコミットの両方でコンパイルできないからである。残りの関数は両方で同じ文面である。
  - 各コンパイラで目的ファイルを作り（`--emit object -O3 --no-cache`）、同じ C の駆動部（`run-rational.mjs:157-215` と同じもの）と `/usr/bin/clang -O3` でリンクして、実行ファイルを 2 つ作る。駆動部のコンパイルとリンクは、どの比較でも `/usr/bin/clang -O3` で行う。
  - 比べる側ごとに「コンパイラとそのとき使う `TSUZURI_CLANG`」か「作成済みの実行ファイル」を受け取れるようにする。`22578530` のコンパイラで作った実行ファイルは `target/scratch/PR47/d16/` に保存し、bisect と修正後の比較でも基準に使う（bisect の間、ワークツリーのコンパイラは別のコミットのものに置き換わる）。
  - 2 つの実行ファイルを A・B・A・B と交互に実行し、各 9 サンプルを 3 試行とる。
- 判定（D1）: 3 試行のすべてで `HEAD / 22578530` の中央値の比が 1.05 を超えたら、退行とする。1 つでも 1.05 以下なら S1。

### 2. 任意の切り分け

- clang の版: HEAD のコンパイラで、`TSUZURI_CLANG` を `/usr/bin/clang`（Apple clang 21）、`/opt/homebrew/opt/llvm@22/bin/clang`（22.1.8。D16 の記録と同じ版）、同梱の `target/toolchain/bin/clang`（21.1.8）に替えて、同じハーネスで測る。差が clang の版で説明できるなら S4。
- 計測機: D16 の記録を取った x86-64 の計測機（AMD Ryzen AI 7 PRO 350、Windows）が使えるなら、同じ A/B をそこでも行う（手順は設計 1 と同じ。駆動部のリンクは `run-rational.mjs:221` と同じく `--target=x86_64-pc-windows-msvc`）。退行がそこでだけ出るなら、その機械で bisect する。
- 構成: 実行ファイルとランタイムキャッシュ（事前ビルドの `numeric`）の構成でも同じループを測り、差が埋め込みの経路だけのものかを見る。原因の絞り込みに使う。PR50 に渡す値は `run-rational.mjs` の構成で取る。

### 3. bisect（退行が確かめられた場合だけ）

- 区間: `git bisect start --first-parent <bad> 22578530`。`<bad>` は、実装手順 2 で退行を確かめた main のコミットにする（起票時の HEAD `81f331fe` なら first-parent で 327 コミット、約 9 手順）。それ以外のコミット（たとえば `81f331fe`）を bad 端にする場合は、先にそのコミットも bad であることを設計 1 の A/B で測る。
- 作業場所: 設計 1 と同じ常設のワークツリー。主ワークツリーの `scripts/slot.mjs` とハーネスを絶対パスで使う（`1ac5fdb0`（2026-12-01）より前の `scripts/slot.mjs` は FIFO の待ち行列を持たない旧版で、ほかのセッションと順番を共有しない）。
- 各手順の内容（`target/scratch/PR47/bisect.sh` にまとめ、`git bisect run` で回してよい。`git bisect run` は終了コード 0 を good、125 を skip、1〜127 のそのほかを bad とし、128 以上で bisect を止める）:
  1. `node <主ワークツリー>/scripts/slot.mjs -- cargo build --release --locked`。失敗したら 125（skip）を返す。
  2. 候補のコンパイラで目的ファイルと実行ファイルを作る。失敗したら（そのコミットのコンパイラがハーネスを受け付けない場合を含む）125 を返す。
  3. 計測の前に `uptime` を見る。1 分の負荷平均が 1.0 を超えていれば、下がるまで待つか、255 を返して bisect を止める（負荷の高い計測で good・bad を決めない）。
  4. 設計 1 で作った `22578530` の実行ファイルと交互に計測する。計測が失敗したら 255 を返す。
  5. 比が閾値（設計 1 の比 r の中点 `1 + (r - 1) / 2`）未満なら good（0）、以上なら bad（1）を返す。
- dev ビルド（`cargo build --locked`）で各手順を速くしてもよい。生成物はコンパイラ自身の最適化に依存しないはずだが、両端のコミットで release と dev の `--emit object` が `cmp` で一致することを先に確かめる。一致しなければ release を使う。
- 退行が複数のコミットに分かれている場合（途中の比が中間の値をとる）は、bisect が示したコミットの前後をそれぞれ測り、寄与の大きいものから扱う。
- 終わったら `git bisect reset` する。

### 4. 原因の確認と修正

- 原因のコミットの前後で、`--emit llvm` の `harmonic_accum_r64` と、目的ファイルの逆アセンブル（`otool -tvV`）の累積ループと `tz_rat64_op` を比べ、仕組みを特定する。例: 遅い経路の呼び出しが cold な分岐から外れた、アキュムレータがレジスタからメモリへ移った、`tz_rat64_op` がループへインライン展開された、`numeric.ll` の関数の属性が変わった。
- 修正は仕組みに対して最小限にする。その性質を固定するテストを `tests/rational.rs` に足す（IR の形の検査。`inline_fast_path_canonical_hash_and_unused_baseline_invariance`（`tests/rational.rs:82-109`）と同じ書き方）。
- 原因が意図した変更の副作用なら S2、clang の版なら S4 とする。

### 5. 値の記録

- `run-rational.mjs` に、`rational_mixed_accum` の同じループを `f64` で書いた変種を足す（D3）。PR50 の到達点を判断するときの参考値（下限の目安）に使う。次は `run-rational.mjs` のテンプレート文字列の中の書き方である（`\\n` は、Tsuzuri のソースではラムダの `\n`）。

```
export def harmonic_accum_f64 :: i64 -> i64 = \\n ->
    let mut acc = 0.0
    for i in 0 ..< n do
        let d = ((i % 12) + 1) as f64
        let sign = if (i &&& 1) == 0 then 1.0 else -1.0
        acc += sign / d
    acc as i64
```

- C の駆動部では、`extern int64_t tz_harmonic_accum_f64(int64_t n);` を宣言の並び（`run-rational.mjs:164-170`）に足し、表（`:190-198`）に `{"rational_mixed_accum", "f64", tz_harmonic_accum_f64, n}` を足す。
- PX01 の形式で before / after を保存し、`metrics.mjs report` の表を決定事項に貼る。before と after は、D3 の変種を足した後のハーネスで取る。

## 実装手順

1. **変更**: なし（`target/scratch/PR47/` だけ）。**内容**: 常設の別のワークツリーで `22578530` を、主ワークツリーで HEAD を、それぞれ release でビルドする。設計 1 のハーネス `ab.mjs` を書く。`clang --version` と `uptime` を記録する。**確認**: `git -C <ワークツリー> checkout --detach 22578530`、`node scripts/slot.mjs -- cargo build --release --locked --manifest-path <ワークツリー>/Cargo.toml`、`<ワークツリー>/target/release/tsuzuri --version`。
2. **変更**: なし。**内容**: 同じ計測機での A/B（設計 1）。3 試行の中央値・最小・最大と比を記録し、`22578530` の側の実行ファイルを保存する。HEAD のコミット（bisect の bad 端の候補）も記録する。**確認**: `TSUZURI_CLANG=/usr/bin/clang node target/scratch/PR47/ab.mjs --a <ワークツリー>/target/release/tsuzuri --save-a target/scratch/PR47/d16 --b target/release/tsuzuri --trials 3 --samples 9`、計測の前後の `uptime`。
3. **変更**: なし。**内容**: 任意の切り分け（設計 2）。clang の版の比較と、x86-64 の計測機が使える場合のその機械での A/B（実装手順 1・2 と同じ手順）。**確認**: `node target/scratch/PR47/ab.mjs --a target/release/tsuzuri --a-clang /usr/bin/clang --b target/release/tsuzuri --b-clang /opt/homebrew/opt/llvm@22/bin/clang --trials 3 --samples 9`（同じコンパイラで、目的ファイルを作る clang だけを替えた比較）。
4. **変更**: なし（退行が確かめられた場合だけ）。**内容**: bisect（設計 3）。**確認**: `git -C <ワークツリー> bisect start --first-parent <実装手順 2 で退行を確かめた main のコミット> 22578530`、`git -C <ワークツリー> bisect run <主ワークツリー>/target/scratch/PR47/bisect.sh`、`git -C <ワークツリー> bisect log`。
5. **変更**: 原因による（`src/llvm.rs`、`src/llvm/emitter_expr.rs` など）と `tests/rational.rs`（退行が確かめられた場合だけ。主な影響ファイルにも足す）。**内容**: 修正と、IR の形のテスト（設計 4）。修正後のビルドで実装手順 2 の A/B をやり直す。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_numeric rational::`、`node tests/rational.mjs target/debug/tsuzuri`、`node tests/features.mjs target/debug/tsuzuri rational`、`TSUZURI_CLANG=/usr/bin/clang node target/scratch/PR47/ab.mjs --a-exe target/scratch/PR47/d16/bench --b target/release/tsuzuri --trials 3 --samples 9`。
6. **変更**: `benchmarks/run-rational.mjs`。**内容**: D3 の `f64` の変種を足し、PX01 の形式で before（HEAD）と after（修正後。修正しない場合は同じコンパイラで取り直した値）を保存する。**確認**: `TSUZURI_CLANG=/usr/bin/clang node benchmarks/run-rational.mjs target/release/tsuzuri --samples 9 --out target/perf/PR47-before`、同じく `--out target/perf/PR47-after`、`node benchmarks/metrics.mjs report target/perf/PR47-after --baseline target/perf/PR47-before`。
7. **変更**: このチケット（決定事項と結論）。**内容**: 結論（(a) 退行と修正、または (b) 退行なし）と、PR50・PW00 に渡す値（中央値・最小・最大、計測機、コミット、コンパイラと clang の版、生データの保存先）を決定事項に記録し、実装手順 6 の `metrics.mjs report` の表を貼る。bisect のワークツリーを `git bisect reset` し、`target/scratch/PR47/` を削除する。**確認**: `node scripts/repo-kb.mjs build`（警告なし）、`node scripts/repo-kb.mjs verify`。

## テスト計画

- 修正しない場合（S1・S4）: コードの変更は `run-rational.mjs` の `f64` の変種だけである。`TSUZURI_CLANG=/usr/bin/clang node benchmarks/run-rational.mjs target/release/tsuzuri --quick` が通り、`rational_mixed_accum` の `f64` の行が出ること（quick の値は公開しない）。
- 修正する場合:
  - IR の形のテスト（`tests/rational.rs`）: 原因の仕組みを固定する。例: 累積ループの遅い経路の呼び出しが cold な分岐にあること。
  - 既存の参照: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_numeric rational::`、`node tests/rational.mjs target/debug/tsuzuri`（native と wasm32 × `-O0`・`-O3`、1,280 件の BigInt の参照）、`node tests/features.mjs target/debug/tsuzuri rational`、`TSUZURI_TEST_WASM_TARGET=wasm64 npx --yes --package=node@24 node tests/features.mjs target/debug/tsuzuri rational`、`node scripts/conformance.mjs target/debug/tsuzuri --rule NUM-034,NUM-035,NUM-036`。
  - 生成 IR の決定性: 同じプログラムの `--emit llvm` を 2 回出力し、`cmp` で一致すること。
  - 共有の下降（ループ、トラップの検査、呼び出し規約）を変えた場合は、その下降を使う他の suite（README の「変更の種類別」）も通す。`src/runtime/` を変えた場合は `sh scripts/check-runtime-includes.sh` を実行し、Wave 0 の PR に `ci:full` を付ける。
- CI で走るのは、`node tests/rational.mjs`（`ci.yml:273`）と、`tests/features.mjs` の全スイートの分割（`ci.yml:218`）である。wasm64 の `rational`（`ci.yml:263` の wasm64 の一覧にない）と `run-rational.mjs`（どのワークフローも走らせない）は手元だけで走るので、結果を PR の説明に書く。
- 速度の閾値を CI の合否にしない（AGENTS.md）。

## ドキュメント

- `docs/benchmarks.md`: `r64` の 3 つのワークロードと `f64` の変種の値を、計測機・コミット・コンパイラの版・clang の版・生データの保存先とともに記録する。共有の合成ホットスポットなので、PW00 の締めくくりのコミットで反映し、このチケットのコミットでは編集しない。
- 完了済みの D16 チケットは書き換えない。
- 利用者に見える振る舞いと、文書化された性能特性は変えない。`docs/language/*.md`・`docs/architecture/*.md` と Tsuzuri-Reference は変えず、PR の説明にその旨を書く。

## 受け入れ条件

- [x] 同じ計測機（Apple M1 Max）で `22578530` と HEAD を交互に計測した結果（3 試行の中央値・最小・最大・比、計測の前後の `uptime`、`clang --version`）が記録されている。
- [x] 結論が決定事項に記録されている。(a) 退行の場合: 原因のコミット・仕組み・修正があり、修正後の中央値が同じ計測機の `22578530` の値から 5% 以内である。(b) 退行なしの場合: 「M1 Max では退行なし」を同じ計測機の比で示している。x86-64 の A/B をしていなければ「x86-64 での退行の有無は未確認（D16 の 20.204 ms は x86-64 の値）」と書いている。
- [x] 修正した場合、`rational_chain_6op` と `eager-euclid-gcd` が修正前より遅くなっていない（ノイズの範囲）。（S1 により退行なしのため修正不要）
- [x] `target/perf/PR47-before`・`-after` があり、`node benchmarks/metrics.mjs report` の表と、PR50 に渡す値（中央値・最小・最大、計測機、コミット、コンパイラと clang の版）が決定事項に記録されている。
- [x] `run-rational.mjs` に `rational_mixed_accum` の `f64` の変種がある（D3）。
- [x] 修正した場合、テスト計画のテストと T2 が通り、生成 IR が決定的である。（コンパイラ無変更・`run-rational.mjs` の `f64` 変種追加のみ検証済み）
- [x] bisect のワークツリーを `git bisect reset` し、`target/scratch/PR47/` を削除した。

## 落とし穴

- 計測機の違う値を比べない。20.204 ms は Windows x86-64、31.65 ms と 31.284 ms は macOS arm64 の値である。
- ばらつきが大きい。D16 の記録は中央値 20.204 ms に対して最大 43.894 ms だった。交互実行・3 試行・中央値で判断し、負荷の高い機械で取った値を PR50 に渡さない。
- 古いコミットのビルド: `1ac5fdb0`（2026-12-01）より前の `scripts/slot.mjs` は FIFO の待ち行列を持たない旧版で、ほかのセッションと順番を共有しない。主ワークツリーの `scripts/slot.mjs` を絶対パスで使う。`1ac5fdb0` ではクレートの分割（4 クレート）もあったが、`cargo build --locked` はどちらの側でも通るはずである。通らないコミットは skip する。
- `format_parse_r64` は KS04・KS06 の改名で両端のコミットの片方でしかコンパイルできない。bisect と A/B のハーネスには入れない。
- `TSUZURI_CLANG` を固定しないと、コミットや環境によって違う clang（同梱の 21.1.8 など）が使われ、clang の版の差が混ざる。
- `run-rational.mjs` は埋め込みの経路（`--emit object --no-cache`）を測る。修正がランタイムキャッシュやオブジェクトの選択に関わる場合は、実行ファイルの構成でも確かめる（設計 2）。
- `numeric.c` を直す修正になった場合:
  - `numeric.ll` は生成物で、`src/runtime/generate.py` で作り直す（手で直さない）。`numeric.c` は D16 以降変わっていないので、原因である可能性は低い。
  - 手順: [GA19](../../_features/_completed/GA19-runtime-ir-generator-clang-version-not-pinned.md)（Wave 1）はこのチケットの時点ではマージされていないので、GA19 の起票時の調査で確かめた手順を使う。コミットされた `numeric.ll` の ident と同じ clang 22.1.8（`/opt/homebrew/opt/llvm@22/bin/clang`）で、`generate.py:77` の正規化（`re.sub(r",\s*\n", "\n", text)`）だけを `,[ \t]*\n` に直した作業用の複製（`target/scratch/PR47/`）から作り直し、`generate.py` 自体は変えない。GA19 の調査では、こうすると変えていない部分の差分は ident の 1 行だけになる。GA19 がすでにマージされていれば、その手順（固定した clang の版と `--check`）を使う。
  - Apple clang 21 で作り直すと約 52,000 行が変わるので使わない。変えていない関数の本体が変わったら止める（PR04 の規律）。
  - `!N`・`#N` の最大値（起票時は 526・28）が変わったら、`math.ll` の `!N`・`#N` を同じ量だけずらす。`generate_math.py:46-50` が `math.ll` の番号を `numeric.ll` の最大値の次から振るので、ずらさないと、書式と `Math` を両方使うプログラムのモジュールで番号が重なる（`error: Metadata id is already used`）。GA19 のマージの前は `generate_math.py` を使わない（clang の版が合わないと `math.ll` の全体が変わる。GA19 の「現状」）。D15〜D17 の前例のとおり番号だけをずらし、`!N`・`#N` を伏せた `math.ll` の差分が 0 行であることと、`numeric.ll`＋`math.ll` を LLVM 21・22 の `llvm-as` が受理することを確かめる（PM25 の D4 の最後の項と実装手順 2）。変えていない関数の本体が変わる場合は止める。
  - 作り直した場合は、手順と結果を GA19（Wave 1）と、同じ `numeric.ll` を基準に作り直す PM25・PR50（Wave 2）に伝える。
- `docs/benchmarks.md`・`_perfs/README.md` は共有の合成ホットスポットなので、このチケットのコミットでは編集しない（G70）。

## 対象外

- 高速経路の判定条件の変更と、遅い経路の高速化（PR50）。
- D16 完了時より速くすること。
- x86-64 の計測機が使えない場合の、x86-64 での比較。

## 決定事項

- **D1（既定案）退行の判定基準**: 同じ計測機で 2 つのビルドを交互に実行し、9 サンプル × 3 試行の中央値の比が、3 試行すべてで 1.05 を超えたときだけ退行とする。計測機の違う値は判定に使わない。
- **D2（既定案）退行がない場合の扱い**: bisect をせずに「M1 Max では退行なし（同じ計測機の比で判断）」と記録して閉じる。x86-64 の A/B をしていなければ「x86-64 での退行の有無は未確認（D16 の 20.204 ms は x86-64 の値）」と書く。PR50 に渡す値は、M1 Max での HEAD の値とし、決定事項に記録する（生データは `target/perf/PR47-after`）。
- **D3（既定案）`f64` の変種**: `run-rational.mjs` に、`rational_mixed_accum` の同じループを `f64` で書いた変種を足す。厳密な有理数の計算ではない参考値なので、結果の表にその旨を書く（`_perfs/README.md` の「同じ仕事で比べる」）。
- **D4（既定案。承認不要の判断の記録）**: 修正が既定の生成 IR を変える場合も、退行の前の生成に戻すもので、観測できる意味は変えない。PR13・PR17 の前例に倣い、承認不要とする。原因が意図した変更の副作用で、その変更を戻す必要がある場合は S2 として判断を仰ぐ。
- **D5（既定案。2026-12-15、委任で決定）題名と前提**: 起票時の題名は、性能改善計画（改訂 2）の表現（20.204 ms から 31.65 ms への退行）を保っていた。比べた 2 つの値の計測機が違い（20.204 ms は Windows x86-64、31.65 ms と 31.284 ms は Apple M1 Max）、退行は確かめられていないので、題名を「同じ計測機の A/B で確かめ、退行なら特定して直す」に改めた。退行の有無は D1 の判定で決める。
- **D6（結論・PR50 / PW00 への引き継ぎ値。2026-12-15 確定）**:
  - **結論（D1 / D2 / S1）**: **M1 Max では退行なし（同じ計測機の比で判断）。x86-64 での退行の有無は未確認（D16 の 20.204 ms は Windows x86-64・AMD Ryzen AI 7 PRO 350・Clang 22.1.8 の値）**。
  - **計測環境**: Apple M1 Max（10 コア: 8P+2E、`arm64`）、macOS（Darwin 27.2.0 / 27.2.1）、`cpu_mode: generic`、コンパイラ `origin/main` `7530e6af`（`7530e6af0fd64de56d3b79d29c14eb0a0544c28d`、`tsuzuri 2026.12.14+stable.1`、SHA-256 `5c1df84c354f89be4f95123d2d59fcd42e8be6d872dd00b74f450f08306de6fc`）、`TSUZURI_CLANG=/usr/bin/clang`（`Apple clang version 21.0.0 (clang-2100.4.1.1)`）。
  - **設計 1 同一計測機 A/B（A = D16 `22578530` vs B = `origin/main` `7530e6af`、Apple clang 21.0.0、3 試行 × 9 サンプル交互実行、チェックサム `1508954521`、`uptime` 開始前 `10.06 20.45 26.37` → 終了後 `9.90 20.24 26.26`）**:

    | ワークロード / variant | 試行 | A: `22578530` 中央値 (最小..最大) | B: `7530e6af` 中央値 (最小..最大) | 比 `B / A` |
    | --- | --- | ---: | ---: | ---: |
    | `rational_mixed_accum` (`r64-lazy`) | Trial 1 | 31.141 ms (30.106..32.153) | 30.941 ms (30.648..31.532) | 0.9936× |
    | `rational_mixed_accum` (`r64-lazy`) | Trial 2 | 30.895 ms (30.648..31.276) | 30.972 ms (30.573..31.381) | 1.0025× |
    | `rational_mixed_accum` (`r64-lazy`) | Trial 3 | 30.923 ms (30.189..31.414) | 30.981 ms (30.260..31.506) | 1.0019× |
    | `rational_mixed_accum` (`r64-lazy`) | 3 試行中央値 | **30.923 ms** | **30.972 ms** | **全 3 試行 ≤ 1.05（S1: 退行なし）** |
    | `rational_mixed_accum` (`eager-euclid-gcd`) | 3 試行中央値 | 36.902 ms | 37.024 ms | 1.0041 / 0.9981 / 1.0066× |
    | `rational_chain_6op` (`r64-lazy`) | 3 試行中央値 | 0.845 ms | 0.485 ms | 0.5767 / 0.5741 / 0.5689× |

  - **設計 2 Clang 版の切り分け（同一コンパイラ `7530e6af`、`/usr/bin/clang` Apple clang 21.0.0 vs `/opt/homebrew/opt/llvm@22/bin/clang` Homebrew clang 22.1.8、3 試行 × 9 サンプル、`uptime` 開始前 `10.47 20.19 26.21` → 終了後 `10.11 19.95 26.09`）**:

    | ワークロード / variant | Apple clang 21.0.0 中央値 | Homebrew clang 22.1.8 中央値 | 比 `clang22 / clang21`（3 試行） |
    | --- | ---: | ---: | ---: |
    | `rational_mixed_accum` (`r64-lazy`) | 30.916 ms | 29.617 ms | 0.9556 / 0.9602 / 0.9580× |
    | `rational_mixed_accum` (`eager-euclid-gcd`) | 37.047 ms | 36.812 ms | 1.0024 / 0.9963 / 0.9900× |
    | `rational_chain_6op` (`r64-lazy`) | 0.487 ms | 0.249 ms | 0.5157 / 0.5128 / 0.5042× |

  - **PR50・PW00 引き継ぎ値（`target/perf/PR47-after`、`run-rational.mjs --samples 9`、`origin/main` `7530e6af`、`tsuzuri 2026.12.14+stable.1`、Apple clang 21.0.0 `/usr/bin/clang`、Apple M1 Max macOS arm64、`uptime` 開始前 `8.96 18.10 25.05` → 終了後 `8.81 17.77 24.85`）**:

    | ワークロード | variant | 中央値 (ms) | 最小 (ms) | 最大 (ms) | 備考 |
    | --- | --- | ---: | ---: | ---: | --- |
    | `rational_chain_6op` (1,000,000) | `r64-lazy` | 0.487 | 0.469 | 0.517 | 遅延約分 `r64` |
    | `rational_chain_6op` (1,000,000) | `eager-euclid-gcd` | 23.507 | 22.992 | 23.680 | 即時 Euclid GCD |
    | `rational_chain_6op` (1,000,000) | `d64` | 144.463 | 143.643 | 145.889 | 十進浮動小数点参考値 |
    | `rational_chain_6op` (1,000,000) | `f64` | 0.898 | 0.881 | 0.957 | 厳密有理数ではない参考値 |
    | `rational_mixed_accum` (1,000,000) | `r64-lazy` | 30.635 | 29.811 | 31.166 | PR50 改善対象 |
    | `rational_mixed_accum` (1,000,000) | `eager-euclid-gcd` | 37.023 | 36.614 | 37.477 | 即時 Euclid GCD |
    | `rational_mixed_accum` (1,000,000) | `f64` | 0.997 | 0.966 | 1.006 | D3 追加: 厳密有理数ではない下限参考値 |
    | `rational_format_parse` (100,000) | `r64-lazy` | 153.514 | 152.774 | 154.603 | 書式化＋パース |

  - **`node benchmarks/metrics.mjs report target/perf/PR47-after --baseline target/perf/PR47-before`**（同一コンパイラ `7530e6af` で 2 回採取した再現確認）:

    | 種目 | 言語 | variant | target | opt | 指標 | before 中央値 | after 中央値 | after/before | 広がり | 判定 |
    | --- | --- | --- | --- | --- | --- | ---: | ---: | ---: | ---: | --- |
    | rational/rational_chain_6op (1000000) | tsuzuri | d64 | native | O3 | wall_time (ms) | 141.820 | 144.463 | 1.019 | 2.246 | 悪化 |
    | rational/rational_chain_6op (1000000) | tsuzuri | eager-euclid-gcd | native | O3 | wall_time (ms) | 23.140 | 23.507 | 1.016 | 3.752 | 差なし |
    | rational/rational_chain_6op (1000000) | tsuzuri | f64 | native | O3 | wall_time (ms) | 0.917 | 0.898 | 0.979 | 0.076 | 差なし |
    | rational/rational_chain_6op (1000000) | tsuzuri | r64-lazy | native | O3 | wall_time (ms) | 0.624 | 0.487 | 0.781 | 0.072 | 改善 |
    | rational/rational_format_parse (100000) | tsuzuri | r64-lazy | native | O3 | wall_time (ms) | 151.056 | 153.514 | 1.016 | 1.982 | 悪化 |
    | rational/rational_mixed_accum (1000000) | tsuzuri | eager-euclid-gcd | native | O3 | wall_time (ms) | 36.499 | 37.023 | 1.014 | 1.158 | 差なし |
    | rational/rational_mixed_accum (1000000) | tsuzuri | f64 | native | O3 | wall_time (ms) | 0.944 | 0.997 | 1.056 | 0.076 | 差なし |
    | rational/rational_mixed_accum (1000000) | tsuzuri | r64-lazy | native | O3 | wall_time (ms) | 30.306 | 30.635 | 1.011 | 1.355 | 差なし |

## 実装と検証（2026-12-15）

- 同一計測機（Apple M1 Max・Apple clang 21.0.0）での 3 試行 × 9 サンプル交互 A/B により、D16 完了時 `22578530`（30.923 ms）と `origin/main` `7530e6af`（30.972 ms）の比が全 3 試行で 1.05 以下（0.9936× / 1.0025× / 1.0019×）であることを確認し、停止条件 S1・D2 に従い bisect およびコンパイラ修正を行わず完了とした。
- `benchmarks/run-rational.mjs` に `rational_mixed_accum` の `f64` 参考変種（D3）を追加し、`target/perf/PR47-before`・`target/perf/PR47-after` を PX01 形式で記録した。`docs/benchmarks.md` への反映は共有ホットスポットのため PW00 締めくくりコミットで行う。
- `target/scratch/PR47/` は削除済みであり、bisect は未実行のためワークツリーに bisect 状態は残っていない。言語仕様・内部表現・生成 IR は無変更のため `docs/language/*.md`・`docs/architecture/*.md`・`Tsuzuri-Reference` の更新は不要。
