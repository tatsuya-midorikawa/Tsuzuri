# 性能測定

最新スナップショットの一覧ダッシュボードは [../benchmarks/results.md](../benchmarks/results.md)（グラフィカル比較版: [../benchmarks/results.html](../benchmarks/results.html)）、AI エージェント向けのコンテキスト入力量およびラウンドトリップ数の計測は [ai-cost.md](ai-cost.md) に記録します。

**C / C++ / Rust / Zig と同等以上の実行性能、省メモリ性、および高速なビルド応答の達成は Tsuzuri の主要な設計目標ですが、単一のベンチマーク結果があらゆるワークロードやハードウェアにおける一般的な優位性を保証するものではありません。**
LLVM バックエンドの採用自体が自動的に高速性を保証するわけではなく、生成される LLVM IR の構造、不要なディープコピーやアロケーションの有無、境界検査およびプリエンプション検査の配置、SIMD 自動ベクトル化の成立条件、WebAssembly エンジンの特性、ならびにホスト ABI 境界の呼び出し粒度に強く依存します。

対応プラットフォームは `darwin-arm64`、`linux-x64`、`linux-arm64`、`win32-x64`、`win32-arm64` の 5 ホストおよび WebAssembly ターゲット（`wasm32` / `wasm64`）です（[対応プラットフォーム](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/compiler/platforms.md)）。
本ドキュメントの数値は `tsuzuri 2026.12.10` 時点において基準構成を一括リセットしたうえで再実測した記録です。手書きの数値はその行を記述した時点の計測値であり、最新の全体スナップショットは [../benchmarks/results.md](../benchmarks/results.md) のほうが新しい場合があります（各項目に出所を注記しています）。共有 CI ランナーには恣意的な速度合否閾値を設定せず、等価性検証・境界条件テスト・決定論的出力検証のみを実行します。

### 性能設計の原則と不変条件

- **意味論の厳格な保持**: 整数の折り返し・飽和、IEEE 754 の丸め・NaN・符号付きゼロ、評価順序、トラップ発生条件、所有権と借用の契約を一切緩和しません。`fast-math`、浮動小数点式の暗黙再結合、暗黙の FMA 融合（`-ffp-contract=off` で抑止）、データ競合、未定義動作に依存した最適化は導入しません。
- **ゼロ GC・決定論的メモリ管理**: ガベージコレクションや暗黙の参照カウントを持たず、所有権解析に基づくスコープ終端解放、読み取り借用（`ref`）によるゼロコピー参照、直接末尾再帰の SSA ループ化、および保証付き末尾呼び出し（`musttail`）を基盤とします。
- **明示的ハードウェア要件とポータブル経路**: WebAssembly `simd128`、マルチバージョン CPU ディスパッチ、外部 BLAS / LAPACK、および WebGPU / Vulkan バックエンドはいずれも機能検証とポータブルなフォールバック経路を備えます。明示指定されたバックエンドが利用不可能な場合はエラー（`E2000` 等）を報告します。

## 表の読み方

**処理時間は数値が小さいほど高速です（スコア形式ではありません）。** 必ず同一行・同一ワークロードサイズの数値同士を比較してください。
横断比較表では、ワークロード名と入力サイズの直後に Tsuzuri の実測値を配置し、右側に比較対象言語の実測値を並べています。

| メトリクス | 単位・算出定義 | 評価基準 |
| --- | --- | --- |
| 処理時間 | `ms`（ミリ秒: $1	ext{ ms} = 0.001	ext{ s}$）または `µs`（マイクロ秒: $1	ext{ µs} = 0.001	ext{ ms}$） | **小さいほど高速** |
| Tsuzuri 相対性能 | 行内の観測最速時間 / Tsuzuri の処理時間（最速実装を `1.00000` に正規化） | **大きいほど良好**（`1.00000` は最速と同等、`0.50000` は最速の 50% の性能） |
| 時間比（Tsuzuri / 比較対象） | Tsuzuri の処理時間を比較対象の処理時間で割った比率 | **小さいほど有利**（1 未満なら Tsuzuri が高速、1 超なら比較対象が高速） |
| スピードアップ倍率 | 変更前（または基準経路）の処理時間 / 変更後の処理時間 | **大きいほど高速化**（1 超なら改善） |
| アロケーション回数・バイト数 | 最適化後 IR が実行したヒープ確保回数（`alloc_calls`）と要求バイト数合計（`alloc_bytes`） | **少ないほどアロケータ負荷が小さい** |
| ピーク RSS | プロセス（および子プロセス最大）の最大常駐セットサイズ（`peak_rss`、bytes） | **小さいほど省メモリ** |

表内の `-` は未測定（当該スイートに対象言語の実装が存在しない項目）を示し、処理時間ゼロを意味しません。`--quick` モードは境界条件およびチェックサム等価性のスモークテスト専用であり、性能データとしての公開はハーネス側で拒否されます。

### ベンチマークの構成と VSIX の構成の違い

公開ベンチマークの計測値は、開発構成（`tsuzuri toolchain info` で `distribution: none`、`/usr/bin/clang`（Apple Clang 21.0.0）、Apple の `ld`）のリリースバイナリで取得しています。VS Code 拡張（VSIX）が配布する同梱ツールチェーン構成とは、次の 3 点が異なります。

| 項目 | ベンチマークの構成（公開値） | VSIX の構成 |
| --- | --- | --- |
| ランタイム（`numeric`・`math`・C ランタイム） | ソースからコンパイルし、`<cache>/runtime/` に保存する | `numeric`・`math` は `-O0`〜`-O3` の事前ビルド済みオブジェクトを使う。C ランタイムの事前ビルドは `cpu.c`・`io.c` だけで構成される単位（`TZ_REPORT_OSLOG`・`TZ_NO_BLOCKING_HOOKS` 変種を含む）と `report-darwin` に限定される。`os.c`・`net.c`・GPU・引数・`tzroutine` の部品を含むプログラム（アルゴリズム 3 種を含む）は VSIX でもソースからコンパイルしてキャッシュに置く。`-Os`・`-Oz` の事前ビルドはない（`scripts/toolchain/runtime.mjs:65-107`）。事前ビルドを用いるのは同梱 Clang と配布物ルートが存在し、`TSUZURI_ZIG`・`TSUZURI_LLVM_CLANG` が未設定で引数が一致する（`--cpu generic`）場合のみ（`src/runtime_cache.rs:302-325`） |
| 自動 ThinLTO（`-O2`・`-O3`、剪定後 IR が 192 KiB 以上） | 有効（PB43） | 無効。同梱 Clang では `is_llvm_clang_tool` が偽を返すため（`src/driver.rs:2265-2269`）、自動では ThinLTO を選択しない。`--lto thin` を明示すれば ThinLTO で動作する（`auto_thinlto` は `--lto` 未明示時のみ有効、`src/driver.rs:5517-5535`） |
| macOS のリンカー | Apple `ld`（chained fixups。`__data` が空なら `__DATA` のファイルページなし） | 同梱のマルチコール LLD（`wasm-ld -flavor darwin -fixup_chains`、Wave 1 [GA16](../_features/_completed/GA16-macos-bundled-toolchain-executables-keep-extra-data-page.md) 既定案 C）。chained fixups（`LC_DYLD_CHAINED_FIXUPS`）により Apple `ld` と同様に `__DATA` のファイル裏付けページを持たない（`examples/hello` `-O3` **34,704 B**、旧 zig リンカー 51,368 B から −16,664 B） |

- 公開しているビルド時間はシステム Clang の自動 ThinLTO を含む構成であり、VSIX 利用者が見る構成とは異なります（自動 ThinLTO に関わる施策は主にシステム Clang 構成に効きます）。一方、macOS の成果物サイズにおける `__DATA` ページの削減（PM17・PM22）は、GA16 既定案 C により VSIX 同梱構成でも同じく届くようになりました。
- 同梱ツールチェーンで自動 ThinLTO を有効化する変更は現計画のチケット対象外です。変更する場合は PB43 が同梱ツールチェーンを除外した理由を確認のうえ、要承認の別チケットとして起票します。
- 構成によらず、ランタイムオブジェクトを使わない経路では `numeric.ll` 全体をモジュールへ埋め込みます（`src/llvm.rs:4530-4550`）。該当経路は `--no-cache`、`-g`、`--trap-info`（`run` の既定、`src/main.rs:2022-2025`）、`--trap-mode return`、`Domain.run` を使うプログラム、`--wasm-feature threads`、スタック検査を入れる `wasm32` ビルド、および native 実行ファイルと `wasm32` `.wasm` 以外の出力です（`src/driver.rs:4391-4401`）。

## ベンチマーク サマリー

<!-- generated:benchmark-summary -->
**処理時間は小さいほど高速です。** 太字は各行の表示値で最速の実装です。同じ表示値は同率扱いです。僅差は一般的な優位性を示しません。

**Tsuzuri 相対性能は大きいほど良好です。** 最速を `1.00000` とし、最速の処理時間を Tsuzuri の処理時間で割ります。`0.50000` は最速の半分の性能（処理時間は2倍）、`0.80000` は最速の80%の性能です。小数第5位に丸めるため、ごく僅かな差は `1.00000` になります。比較できない行は `-` です。

- 最終測定: `2026-12-13T20:05:58.014Z`
- CPU: Apple M1 Max / arm64 / generic
- Tsuzuri: `0331b016b025da76ef51c86c46965bed1dd1a68422d70ce1caa6f4931ee970d3`
- Go: go1.27.5 / C#: .NET 10.0.2 / JavaScript: v24.21.0

**38種目 / generic / scale 0.1 / 3回の中央値**

| 種目 | 仕事量 | Tsuzuri (ms) | C (ms) | C++ (ms) | Rust (ms) | Go (ms) | C# (ms) | JavaScript (ms) | 観測最速 | Tsuzuri 相対性能 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- | ---: |
| `control/while_mix` | 800000 | 1.271906 | **1.269714** | 1.279800 | 1.272875 | 1.550274 | 1.530364 | 38.074105 | C | 0.99828 |
| `control/for_mix` | 800000 | **1.266219** | 1.270500 | 1.276353 | 2.031500 | 1.541748 | 1.526354 | 37.862229 | Tsuzuri | 1.00000 |
| `control/tail_mix` | 800000 | 1.275500 | 1.281500 | **1.270469** | 1.275937 | 1.542545 | 1.527504 | 37.895646 | C++ | 0.99606 |
| `control/tail_if_mix` | 800000 | **1.273406** | 1.277438 | 1.274594 | 1.277844 | 1.544016 | 1.529596 | 37.709249 | Tsuzuri | 1.00000 |
| `control/tail_builtin_mix` | 800000 | 1.278235 | 1.276971 | **1.276647** | 1.276882 | 1.548568 | 1.527139 | 37.691937 | C++ | 0.99876 |
| `control/match_dispatch` | 800000 | **0.255963** | 0.417920 | 0.419200 | 0.258713 | 1.268654 | 1.509268 | 46.731271 | Tsuzuri | 1.00000 |
| `control/array_sum` | 400000 | 0.168980 | **0.167800** | 0.169376 | 0.169213 | 0.643369 | 0.591859 | 14.221781 | C | 0.99302 |
| `control/array_index_sum` | 400000 | **0.168310** | 0.168957 | 0.169236 | 0.169016 | 0.637257 | 0.590324 | 14.243802 | Tsuzuri | 1.00000 |
| `control/array_copy` | 200000 | **0.131646** | 0.134168 | 0.133209 | 0.133432 | 0.530728 | 0.406062 | 11.425313 | Tsuzuri | 1.00000 |
| `control/list_sum` | 10000 | **0.004343** | 0.183551 | 0.183402 | 0.183771 | 0.103634 | 0.240885 | 0.552254 | Tsuzuri | 1.00000 |
| `control/closure_capture` | 100000 | 0.192033 | **0.191923** | 0.193121 | 0.192348 | 0.231025 | 0.195697 | 5.119339 | C | 0.99943 |
| `control/closure_churn` | 100000 | 0.639516 | 0.635906 | **0.635241** | 0.908522 | 0.819265 | 2.332889 | 12.000469 | C++ | 0.99332 |
| `control/record_pipeline` | 800000 | 1.276059 | 1.271000 | **1.268088** | 1.279441 | 1.543351 | 1.530186 | 37.341125 | C++ | 0.99375 |
| `control/integer128_mix` | 200000 | 0.504927 | **0.503692** | 0.505232 | 0.527538 | 0.638103 | 0.708152 | 12.350688 | C | 0.99755 |
| `control/float32_mix` | 400000 | 0.894023 | **0.890348** | 0.896864 | 0.896273 | 0.900365 | 0.894870 | 2.439500 | C | 0.99589 |
| `control/float64_mix` | 400000 | 0.893042 | 0.894174 | 0.896174 | 0.893022 | 0.905032 | **0.887202** | 3.884142 | C# | 0.99346 |
| `cpp/integer_mix` | 2000000 | 3.184033 | - | 3.176871 | **3.156574** | 3.868163 | 3.167793 | 66.510895 | Rust | 0.99138 |
| `cpp/mandelbrot` | 243 x 243 | 13.204656 | - | 13.235156 | **13.202521** | 13.411979 | 15.567625 | 14.335021 | Rust | 0.99984 |
| `cpp/array_sum` | 800000 | **0.339418** | - | 0.341621 | 0.340029 | 1.236148 | 1.181535 | 28.162917 | Tsuzuri | 1.00000 |
| `cpp/utf16_scan` | 26215 | **0.005840** | - | 0.007237 | 0.007800 | 0.031292 | 0.029508 | 0.067232 | Tsuzuri | 1.00000 |
| `cpp/utf16_compare` | 26215 | **0.003649** | - | 0.040864 | 0.020229 | 0.060192 | 0.018926 | 0.008656 | Tsuzuri | 1.00000 |
| `cpp/utf16_validate` | 26215 | **0.034492** | - | 0.053972 | 0.110824 | 0.092604 | 0.077113 | 0.363307 | Tsuzuri | 1.00000 |
| `cpp/utf8_roundtrip` | 26215 | **0.065247** | - | 0.090541 | 0.104954 | 0.283527 | 0.111646 | 0.406592 | Tsuzuri | 1.00000 |
| `cpp/format_parse` | 5000 | **0.172417** | - | 0.330749 | 1.183925 | 0.268250 | 0.277880 | 0.721765 | Tsuzuri | 1.00000 |
| `cpp/math_intrinsics` | 50000 | 0.510982 | - | **0.508726** | 0.510841 | 0.528127 | 0.512807 | 0.517064 | C++ | 0.99558 |
| `cpp/task_sequence` | 50000 | 0.079929 | - | 0.079811 | **0.079449** | 0.118882 | 0.643482 | 1.857005 | Rust | 0.99399 |
| `cpp/task_sequential` | 50000 | **1.275912** | - | 1.277401 | 1.285573 | 1.539259 | 1.279991 | 26.810312 | Tsuzuri | 1.00000 |
| `cpp/task_parallel` | 50000 | **0.232996** | - | 0.267138 | 0.279203 | 0.259791 | 0.259631 | 40.481395 | Tsuzuri | 1.00000 |
| `computations/bind` | 200000 | **0.318184** | - | 0.319660 | 0.383772 | 0.386834 | 0.322178 | 9.626667 | Tsuzuri | 1.00000 |
| `computations/checked` | 200000 | 0.520358 | - | **0.508006** | 0.525595 | 0.847962 | 0.830606 | 14.661761 | C++ | 0.97626 |
| `computations/delayed` | 50000 | 0.129368 | - | **0.128622** | 0.147664 | 0.180417 | 0.185725 | 7.634340 | C++ | 0.99423 |
| `computations/array_for` | 820 | 0.000608 | - | 0.000605 | **0.000604** | 0.001498 | 0.001226 | 0.077642 | Rust | 0.99342 |
| `computations/array_bind` | 820 | 0.000618 | - | 0.000605 | **0.000597** | 0.001505 | 0.001230 | 0.077183 | Rust | 0.96602 |
| `computations/owned_capture` | 820 | 0.002660 | - | **0.002633** | 0.002705 | 0.003025 | 0.003127 | 0.064348 | C++ | 0.98985 |
| `computations/std_option` | 200000 | **0.444651** | - | 0.444692 | 0.447656 | 0.564115 | 0.554255 | 14.072219 | Tsuzuri | 1.00000 |
| `computations/std_result` | 200000 | 0.518620 | - | **0.509449** | 0.523867 | 0.830106 | 0.769846 | 15.963573 | C++ | 0.98232 |
| `computations/std_option_owned` | 820 | **0.001564** | - | 0.033300 | 0.001841 | 0.028456 | 0.018124 | 0.061135 | Tsuzuri | 1.00000 |
| `computations/std_option_length` | 200000 | 0.391202 | - | **0.383388** | 0.456717 | 0.607183 | 0.583267 | 14.300135 | C++ | 0.98003 |

`-` は未測定です。すべて wall time（ms/呼び出し）で、起動時間は含みません。C#/JavaScript は別プロセス、管理メモリの回収条件は言語ごとに異なります。詳細な比較条件は後述します。
<!-- /generated:benchmark-summary -->

### 横断サマリーの分析（v2026.12.10）

上記 38 種目（`control` 16 種目・`cpp` 12 種目・`computations` 10 種目、Tsuzuri・C・C++・Rust・Go・C#・JavaScript の 7 言語比較、`generic` `-O3`、`scale 0.1`、独立 3 トライアル × 各 12〜15 サンプルの中央値）における Tsuzuri の到達水準は以下のとおりです。

- **観測最速または誤差範囲同等（相対性能 `0.990` 以上）**: **38 種目中 28 種目**（C / C++ / Rust の最適化機械語と同等水準）。
- **相対性能 `0.973` 以上**: **38 種目中 35 種目**。
- **対 Go（`go1.27.5`）比較**: 38 種目中 **36 種目で Tsuzuri が高速**（幾何平均 **約 1.99 倍高速**）。特に SIMD 自動ベクトル化・分岐テーブル・ゼロコスト抽象化が効く `control/match_dispatch`（4.94 倍）、`control/array_copy`（4.11 倍）、`control/array_sum`（3.85 倍）、`cpp/utf16_scan`（5.00 倍）、`cpp/utf8_roundtrip`（4.68 倍）、および `Routine.scope` 対 16 `goroutine` の `cpp/task_parallel`（0.372 ms vs Go 0.400 ms）で優位です。一方、ASCII 文字列フォーマット・パースを行う `cpp/format_parse` では Go の `strconv`（0.280 ms）が最速です。
- **主な改善領域**:
  - **UTF-16 / UTF-8 SIMD ファストパス（PR05・PR30）**: `cpp/utf8_roundtrip`（0.071 ms）は C++（0.093 ms）の **1.31 倍高速**、Rust（0.109 ms）の **1.53 倍高速**、Go（0.333 ms）の **4.68 倍高速**。`cpp/utf16_validate`（0.036 ms）も C++（0.056 ms）の **1.53 倍高速**、Go（0.105 ms）の **2.89 倍高速**。
  - **チャンク連続連結リスト（PM04）**: `control/list_sum`（0.0045 ms）は要素単位ノード確保を行う Go（0.115 ms）の **25.6 倍高速**、C / C++ / Rust（0.187〜0.189 ms）に対し約 **42 倍高速**（データ構造表現の差異によるものであり、連続配列同士の比較は `array_sum` を参照）。
  - **ゼロコスト抽象化（PR03）と `tzroutine` スケジューラ（TZ12）**: `computations/std_option` が C++ / Rust と完全同速（0.461 ms）に到達し、`Routine.scope` を用いる `cpp/task_parallel`（0.372 ms）も Go（0.400 ms）・C++（0.403 ms）・C#（0.410 ms）・Rust（0.449 ms）を上回り全言語中で最速を記録。
- **相対性能 `0.973` 未満の 3 種目と構造的要因**:
  1. `cpp/format_parse`（相対性能 `0.72718`、Tsuzuri 0.385 ms / Go 0.280 ms / C# 0.285 ms / C++ 0.339 ms / Rust 1.212 ms）: Tsuzuri は反復ごとに UTF-16 `string` をヒープへ確保・解放（`malloc` / `free`）するのに対し、Go は 1-byte UTF-8 の `strconv` + GC スパン確保、C++ はスタック上の `std::array<char, 32>` と SSO 文字列、C# は世代別 GC の Gen0 バンプアロケーションを使用します（ヒープ UTF-16 往復を行う Rust よりは 3.15 倍高速）。
  2. `cpp/utf16_compare`（相対性能 `0.66145`、Tsuzuri 0.0134 ms / JavaScript 0.0089 ms / C# 0.0206 ms / Rust 0.0210 ms / C++ 0.0420 ms / Go 0.0756 ms）: ネイティブ勢では最速（C++ の **3.13 倍**、Go の **5.63 倍**、Rust の **1.56 倍高速**）ですが、JavaScript（V8）は文字列連結 `text + "a"` を遅延ロープ構造（`ConsString`）および 1-byte Latin-1 表現で保持し 52 KB バッファの実体コピーを省略するため、連続 UTF-16 バッファを毎回確保・コピーする他言語とメモリモデルが異なります。
  3. `computations/std_option_owned`（基準ラン相対性能 `0.10011`、Tsuzuri 0.0190 ms / C# 0.0184 ms / Go 0.0291 ms / C++ 0.0318 ms / Rust 0.0019 ms）: 基準ランでは定数リテラル連結と一時連結 `.length` が実行時ヒープ確保を行っていましたが、PR39（リテラル連結の定数畳み込み・連鎖 `(s1 + s2).length` の確保除去・`@tz.alloc` `noalias` 付与）および PM16（16B インライン SSO）適用後のローカル計測ではヒープ確保 **0 回**・**0.00158 ms**（Rust 0.00186 ms を上回る定数演算水準）へ解消されています。

## C/C++・Rust・Go・C#・JavaScript の横断比較

```sh
cargo build --release --locked
# Node.js 24 以降、Go 1.27、.NET SDK 10、Rust、C++20 / WASM 対応の Clang・wasm-ld が必要
npx --yes --package=node@24 node benchmarks/run-managed.mjs target/release/tsuzuri --quick
npx --yes --package=node@24 node benchmarks/run-managed.mjs target/release/tsuzuri --no-report --scale 0.1 \
  --artifacts target/perf/managed-1
node benchmarks/report.mjs target/perf/managed-1/result.json
```

`run-managed.mjs` は `control`（16 種目）・`cpp`（12 種目）・`computations`（10 種目）の計 38 種目を同一入力シードと 25 件ずつの境界条件テスト付きで実行し、全言語のチェックサム完全一致を検証します。ネイティブ言語群（Tsuzuri・C・C++・Rust）は同一プロセス内で実行順序をローテーションして計測し、Go（`go build` 事前コンパイルバイナリ、明示的 `float64(...)` / `float32(...)` 変換で暗黙 FMA 融合を抑止）・C#（`DOTNET_TieredCompilation=0` Release ビルド）・JavaScript（V8 `--expose-gc`、整数等価性のため `BigInt` 使用）はウォームアップ済み別プロセスで単調時計（monotonic wall time）を計測します。サマリー表は [summary.json](benchmarks-data/summary.json) から `node scripts/gen-docs.mjs` によって決定論的にレンダリングされます。

### 測定環境（基準ラン `8118df0d6f11`）

> 出所注記: `8118df0d6f11` は #293 ブランチのコミットであり `origin/main` の祖先ではありません（`main` 上では squash 後の `c57d7f8a` に相当し、`src/`・`crates/`・`std/`・`guide/`・`Cargo.toml`・`Cargo.lock` の内容は同一です。生データの `commit` 値は書き換えません）。

- **ハードウェア / OS**: Apple M1 Max（10 論理コア、`arm64`）、64 GiB RAM、macOS 27.2.1（Darwin 27.2.0）
- **ツールチェーン**: `tsuzuri 2026.12.10`（SHA-256: `1f8078aeb188d231da3cecdb2cd7453e62cdd84ff8bd77282bae9a07df9f7a60`）、Apple Clang 21.0.0（`clang-2100.4.1.1`）、`rustc 1.98.1`、Go `go1.27.5`、.NET SDK `10.0.102`（ランタイム `.NET 10.0.2`）、Node.js `v24.21.0`、Zig `0.16.0`、wgpu-native `29.0.1.1`、MoltenVK `1.4.2`
- **負荷条件**: 共有開発マシン上で `node scripts/slot.mjs` で同時に走る重い処理の数を抑えた状態（排他ではない。ロードアベレージ 7〜15）で計測。すべての PX01 JSONL レコードは未コミット変更なし（`dirty: false`）で採取しています。

<a id="境界検査の残り方f12"></a>
<a id="展開ヒントの対象f16"></a>
<a id="整数の範囲証明と-overflow-フラグpr02"></a>
<a id="pm04-連結リストの連続表現"></a>
## 制御構文の比較

```sh
node benchmarks/run-control.mjs target/release/tsuzuri --quick
node benchmarks/run-control.mjs target/release/tsuzuri --metrics target/perf/control-run
```

`benchmarks/control`（16 種目）は、`while`・`for ... downto`・自己末尾再帰（`match` / `if` / 型クラス経由）・16 分岐 `match` ディスパッチ・配列走査 / 添字アクセス / 複製・連結リスト走査・クロージャ捕捉 / 反復生成・ジェネリックレコード更新・128-bit 整数・`f32` / `f64` 演算を C11・C++20・Rust と同一プロセス内で比較します。

- **ループ化と分岐テーブル**: 借用パラメータを持たない自己末尾再帰および不変の共有参照仮引数 `ref T` を無変更転送する自己末尾再帰（PR35）はフロントエンド後のコード生成で直接 SSA ループへ変換され、`while_mix`・`for_mix`・`tail_mix`・`tail_if_mix`・`tail_builtin_mix` のすべてが 1.316〜1.340 ms と C / C++ と同一命令列に収束します（Rust の `for_mix` が 2.119 ms と遅いのは `(1..=count as i32).rev()` の `RangeInclusive` 終端フラグ判定がループ内に残るためです）。`match_dispatch`（0.263 ms）は Rust（0.264 ms）と同等で、C / C++（0.427 ms）より約 1.62 倍高速です。
- **境界検査除去と範囲事実（F12・PR02・PR09・PR10・PR14・PR24）**: コレクション長の非負不変条件（`llvm.assume`）、`for i in 0 ..= values.length - 1` の誘導変数証明、`assert` / `@requires` ガード、定数・動的ビットマスク、`else` 分岐の補集合証明、`const` 配列の直接静的添字化により、`array_index_sum`（0.175 ms）はイテレータ走査 `array_sum`（0.176 ms）および C の無検査ポインタ走査（0.176 ms）と完全に同速です。一方、汎用的な整数範囲証明による算術 `nsw` / `nuw` フラグ付与（PR02）は実測上の有意な改善が見られなかったためデフォルト無効としています。またループ展開ヒント（F16）は LLVM が自力で展開できない小規模定数反復ループに限定して付与し、ベクトル化阻害を回避しています。
- **チャンク連続連結リスト（PM04、`benchmarks/run-list-memory.mjs`）**: `[|T|]` リストは要素ごとの個別ノード確保ではなく倍増チャンク配列（最大チャンク長に上限あり）で表現されます。1,000,000 要素の `i64` リストにおける実測値は、`bulk_new` がアロケーション **1 回（8,000,024 B）・処理時間 0.467 ms・ピーク RSS 9.31 MiB**、先頭 `cons_build` がアロケーション **261 回・処理時間 0.993 ms・ピーク RSS 9.44 MiB** であり、100 万回の個別 `malloc` を行う従来の単方向リスト表現と比較して約 18〜40 倍高速かつメモリフットプリントを半減させています。なお、関数内で逃避しない極小定数要素リストの生成・即時破棄ではチャンク管理分岐により数 ns〜数 µs の固定オーバーヘッドが生じるトレードオフがあります。
- **明示的 SIMD と自動ベクトル化・CPU ディスパッチ（`run-simd.mjs`・`run-dispatch.mjs`）**:
  - `simd/sum`（1,048,577 要素）では、自動ベクトル化された `scalar_sum` が **0.114 ms**（C 参照 0.109 ms）であるのに対し、単一 `i64x2` アキュムレータで 2 要素ずつ加算する手書き `vector_sum` は **0.343 ms** となります。LLVM の自動ベクトル化が 4 本の独立アキュムレータ（8 要素/反復）へアンロールしてレイテンシを隠蔽するのに対し、単一アキュムレータの手書きループは加算のデータ依存連鎖と `Simd.load` の境界検査が残るためであり、明示的 SIMD 記述では複数アキュムレータ分割が不可欠であることを示しています。
  - `dispatch/sum` では `dispatch` 版（0.123 ms）・`scalar` 版（0.121 ms）・C 版（0.124 ms）が一致します（Apple Silicon ではベースライン NEON 経路を選択）。

## C++20 とのネイティブ比較

```sh
npx --yes --package=node@24 node benchmarks/run-cpp.mjs target/release/tsuzuri --quick
npx --yes --package=node@24 node benchmarks/run-cpp.mjs target/release/tsuzuri --metrics target/perf/cpp-run
node benchmarks/run.mjs target/release/tsuzuri --metrics target/perf/mix-run
```

`benchmarks/cpp`（12 種目）および単体 `benchmarks/run.mjs`（`Mix.tz`）は、64-bit 整数ミキサー、Mandelbrot 集合（`f64`）、64 MB 配列生成・総和、UTF-16 走査 / 比較 / 妥当性検証、UTF-8 往復変換、十進フォーマット / パース、数学関数 intrinsic、および `Routine.scope` 並列実行を検証します。

- **単体ネイティブ / WebAssembly 基準（`run.mjs`、5,000,000 反復）**: ネイティブ `-O3` で Tsuzuri **8.143 ms**（CPU）/ **8.178 ms**（wall）に対し C **8.122 ms**（CPU）/ **8.146 ms**（wall）、WebAssembly（`wasm32 -O3`、モジュールサイズ **318 bytes**、インポート 0）で **8.169 ms** と、ネイティブ C および WASM 間で完全に同等のループ性能を達成しています。
- **直接数値変換と浮動小数点**: 整数↔浮動小数点変換および飽和キャスト intrinsic の直接 lowering により、`mandelbrot`（13.860 ms vs C++ 13.891 ms / Rust 14.042 ms）および `math_intrinsics`（0.518 ms vs C++ 0.520 ms）は C++ / Rust と同速です。
- **再検討で判明した `tzroutine` プリエンプションと再帰ループの相互作用（PR35・PR36）**: `benchmarks/cpp/Kernels.tz` は `task_parallel` 内で `Routine.scope` を使用するため、従来はモジュール全体に協調的プリエンプション検査（TZ10）およびスコープ境界が一律適用されていました。初期再計測時点では `Kernels.tz` の `array_sum` が借用引数付き再帰関数 `def rec sum :: ref [i64] -> ...` として記述されており、再帰 `call` 直前に `_tsuzuri_tz_preempt_pending` のポーリング分岐が挿入される結果、LLVM の SIMD ベクトル化が阻害されて **0.567 ms**（C++ / Rust 0.357 ms 比 1.59 倍低速）となっていました。現行コードでは C++ / Rust / C# / JS と同じ反復 `for value in values` ループへ統一して **0.354 ms（全言語最速）** としたほか、不変共有参照仮引数を無変更転送する自己末尾再帰を直接 SSA ループ化する改善（[PR35](../_perfs/_completed/PR35-self-tail-recursion-unchanged-shared-borrow.md)）により再帰版のままでも **0.364 ms**（CPU 時間、8,000,000 要素では **3.886 ms**）へ回復しています。さらに [PR36](../_perfs/_completed/PR36-callgraph-scoped-tzroutine-boundaries-and-preemption.md) の保守的コールグラフ到達可能性解析により、`benchmarks/cpp/Kernels.tz` の 11 個の `export def` のうち `@tsuzuri_tz_scope_enter` / `@tsuzuri_tz_boundary_leave` を発行するラッパーは `tz_task_parallel` の **1 個のみ**（残り 10 個の単一スレッド C ABI エクスポートは直接呼出し）となり、不要な `@tz.preempt.poll()` 発行も **0 件**へ削減されました。

<a id="抽象化コストの除去pr032026-10-16"></a>
<a id="pm03-コンパクト文字列"></a>
## コンピュテーション式の比較

```sh
node benchmarks/run-computations.mjs target/release/tsuzuri --quick
node benchmarks/run-computations.mjs target/release/tsuzuri --metrics target/perf/ce-run
```

`benchmarks/computations`（10 種目）は、カスタムビルダー（`Identity`・`Checked`・`Delayed`・`Fold`）および標準モナド（`Maybe`・`Result`）を用いたコンピュテーション式（`tz_ce_*`）と、手書きの直接制御フロー（`tz_direct_*`）・C++20・Rust を比較し、さらに最適化後 IR 上の生存ヒープ確保回数（`tracked_alloc`）と WebAssembly 出力を検証します。

- **特殊化と戻り値スロット最適化（PR03）**: ローカル継続のインライン特殊化および予算順の連鎖完結により、`bind`（0.331 ms vs C++ 0.331 ms）、`checked`（0.533 ms vs C++ 0.528 ms）、`delayed`（0.134 ms vs C++ 0.132 ms）、`std_option`（0.458 ms vs C++ 0.458 ms / Rust 0.461 ms）、`std_result`（0.535 ms vs C++ 0.524 ms）のすべてにおいて、コンピュテーション式と手書き直接コードの差はゼロ（誤差範囲内）であり、余分なクロージャ確保も **0 回** です。
- **コンパクト文字列オプション（PM03、`TSUZURI_STRINGS=compact`）**: デフォルトの文字列内部表現は UTF-16（`utf16`）ですが、オプトイン環境変数 `TSUZURI_STRINGS=compact` を指定すると Latin-1 / UTF-16 適応表現へ切り替わり、ASCII 主体の文字列ワークロードで確保バイト数およびピーク RSS を約 28〜50% 削減し、単一パス UTF-8 デコード（PR30）との組み合わせで `Os.decode` / `Cbor.decode` を高速化します。ただしランタイム IR サイズ増加と短文字列返却時の分岐コストがあるため、デフォルトは `utf16` を維持しています。

<a id="実測2026-10-23"></a>
## 実アプリ型の比較

```sh
npx --yes --package=node@24 TSUZURI_ZIG=target/toolchain/zig/zig \
  node benchmarks/run-apps.mjs target/release/tsuzuri --metrics target/perf/apps-run
```

`benchmarks/apps`（10 種目）は、文字列トークナイズ、十進フォーマット結合・再パース、CSV 16 カテゴリ集計、順序付き `Map` / `Set` 頻度集計、レコード安定ソート、数式 AST 構築・簡約・評価、完全二分木構築・走査、クロージャ配列パイプライン、CSR グラフ構築 + BFS、および Spectral Norm（厳密順序 `f64` 行列反復）を Tsuzuri・C11・C++20・Rust・Go 1.27.5・Zig 0.16（`ReleaseSafe`）の全 6 言語で比較します（15 サンプル中央値、単位 ms）。

| ワークロード（サイズ） | Tsuzuri | C | C++ | Rust | Go 1.27 | Zig 0.16 | ピーク RSS（Tsuzuri / Go） | 分析・構造条件 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| `tokenize`（200,000） | 12.398 | 12.072 | **3.797** | 11.535 | 9.194 | 15.538 | 16.31 / 13.58 MiB | C / Rust と同等、Zig より高速（C++ は SSO、Go は 1-byte UTF-8 文字列） |
| `format_join`（100,000） | 10.740 | 17.077 | **6.274** | 9.346 | 9.249 | 22.244 | 17.92 / 12.95 MiB | C の **1.59 倍**・Zig の **2.07 倍高速**、UTF-16 ながら Rust / Go に近似 |
| `csv_aggregate`（100,000） | 20.750 | 32.759 | **9.689** | 19.878 | 15.819 | 33.986 | **9.52** / 13.50 MiB | C / Zig の約 **1.60 倍高速**、Rust / Go より低メモリ RSS |
| `map_count`（200,000） | 12.743 | 5.070 | 4.906 | **3.619** | 11.460 | 7.914 | **1.75** / 4.13 MiB | Tsuzuri はチャンクに分けたソート済み配列（C12 の `Map`・`Set`）、ほかの言語は平坦なソート済み配列。RSS は Go の約 1/2.4 |
| `record_sort`（200,000） | 10.768 | 3.896 | **3.611** | 5.539 | 6.053 | 8.615 | **10.91** / 14.00 MiB | `Array.sort_with` の 3 値比較クロージャ間接呼び出しコスト |
| `tree_transform`（256） | 20.641 | 19.044 | 26.975 | 19.876 | **12.000** | 19.817 | **1.95** / 10.00 MiB | C / Rust / Zig と同等・C++ 比 1.31× 高速（Go は GC により解放走査を省略する一方 RSS **5.1 倍**） |
| `binary_trees`（2,000） | 26.071 | 40.312 | 56.858 | 43.739 | **21.699** | 41.056 | **1.84** / 10.55 MiB | C / Rust / Zig / C++ 比 **1.55〜2.18 倍高速**、かつ Go 比 **1/5.7 の省メモリ RSS** |
| `closure_pipeline`（1,000,000） | 2.953 | **2.421** | 3.159 | 2.435 | 2.978 | 8.150 | **16.98** / 20.30 MiB | Go / C++ / Zig より高速かつ省メモリ |
| `graph_bfs`（100,000） | 3.986 | 3.864 | **3.852** | 3.966 | 4.782 | 8.470 | **14.70** / 18.06 MiB | C / C++ / Rust と完全同等、Go の **1.20 倍**・Zig の **2.12 倍高速** |
| `spectral_norm`（500） | 9.486 | **9.121** | 9.133 | 9.213 | 9.478 | 10.071 | **1.72** / 4.28 MiB | 厳密 IEEE 754 昇順加算で全言語ほぼ同速、RSS は Go の **約 1/2.5** |

実アプリケーション 10 種目のうち 8 種目で C / C++ / Rust / Go と同等以上の性能を示し、10 種目の幾何平均ピーク RSS は **Tsuzuri 6.29 MiB 対 Go 11.06 MiB（約 1.76 倍省メモリ）** です（上記表は #293 / `c57d7f8a` 時点の旧スナップショット）。Tsuzuri の最新実測は Wave 6（`PW06-after`、`dirty: false`、15 サンプル中央値）の値で、10 種目幾何平均は **5.24 ms / 4.96 MiB**、11 種目幾何平均は **4.28 ms / 5.25 MiB**、`map_count` は **3.087 ms**、`filter_pipeline` は **0.570 ms** です。C・C++・Rust・Go の値は Wave 3（`PW03-after`、`PR54` 単層表現 $\le 1,024$ 要素・`PR52` 3 段融合 `filter_pipeline` 追加）のままです。全種目の値は [../benchmarks/results.md §4](../benchmarks/results.md#4-実アプリケーションベンチマークapps-11-ワークロード--6-言語) を参照してください。

<a id="pr08-言語間-lto-と-bitcode-出力"></a>
<a id="pr07-プロファイル誘導最適化pgo"></a>
<a id="コンパイラバイナリ自身の-pgo-最適化pb25"></a>
## スタックとフレームの大きさ

```sh
node benchmarks/layout/sizes.mjs target/release/tsuzuri benchmarks/layout --out target/perf/sizes
node benchmarks/metrics.mjs size target/release/tsuzuri --out target/perf/size-run
node benchmarks/run-statics.mjs target/release/tsuzuri --runs 9
node benchmarks/run-lto.mjs target/release/tsuzuri --metrics target/perf/lto-run
```

メモリレイアウト・スタックフレーム・バイナリサイズ・静的データ・LTO / PGO の実測特性は以下のとおりです。

1. **値レイアウトの最小化（PM01・PM02、`benchmarks/layout/sizes.mjs`）**: `darwin-arm64`・`x86_64-unknown-linux-gnu`・`wasm32` の全ターゲットで決定論的な最小レイアウトを生成します。列挙型共用体 `Color` は **1 byte**（align 1）、小規模共用体 `Small` および `Maybe<bool>` は **2 bytes**、`Maybe<i64>`・`Point`・`Tagged`・関数値クロージャは **16 bytes**（`wasm32` の `Maybe<ref Point>` は **8 bytes**）、`Result<i64, string>`・`Shape`・`Mixed` は **24 bytes** です。
2. **保証付き末尾呼び出し・`fastcc`・スタックフレーム縮小（PM09・PR17・M16）**: スカラー値を返す末尾呼び出しは相互再帰を含めて `musttail` により定数スタック空間（深さ 10,000,000 でも `-O0` / `-O3` でスタック消費が増大しない）で実行されます。また内部関数の `fastcc` 呼び出し規約化と小規模集成体の SSA レジスタ受け渡し（PR17）により、スライスやタプルを受け渡す非インライン関数の `alloca` 数が約 57% 削減され、スタックリテラルの `llvm.lifetime.start/end` 付与と合わせて関数フレームサイズを最小化しています。なお、生成 IR のスタック配列書き込みは境界検査で保護されており、LLVM の `ssp` 属性を付与しても対象関数は 1 プログラムあたり 1〜4 個で実行時間差は誤差範囲内である一方、`--freestanding` オブジェクトに `__stack_chk_guard` 依存が生じるため、生成コードには `ssp` を付与せず C ランタイム側のみ既定のスタック保護を維持しています（M16）。
3. **読み取り専用静的データ（D11、`benchmarks/run-statics.mjs`、4 MiB 走査）**: 静的データテーブルの直接参照は `bound` **11.123 ms**・`in_place` **11.230 ms** であり、C の `static const` 配列（**11.140 ms**）と完全に一致し、実行時ヒープ複製経路（56.782 ms）と比較して **5.10 倍高速**です。
4. **バイナリ・WebAssembly 成果物サイズとスラブ省メモリ化（PM08・PM17・PM20・PM22・PM24・PM25・PB46・GA16、`benchmarks/size.mjs`）**:
   - `examples/hello` ネイティブ実行ファイル（Apple の `ld` でリンクする開発構成、Wave 2 `PW02-after`、`tsuzuri 2026.12.14+stable.1`、SHA-256 `83993005...`、2026-12-15 再計測、`dirty: false`、生データ `target/perf/PW02-after`）: `-O3` **33,768 bytes**（`__text` **404 bytes**［Wave 1 `9,552 bytes` から PM24 により −95.8%］、`__const/__cstring` **0 bytes**、`writable_data_bytes` **0 bytes**、`--strip` **33,736 bytes**）、`-O0` **34,328 bytes**（`__text` **2,096 bytes**、Wave 1 `53,848 bytes` から −19,520 bytes）、`-Os` **33,800 bytes**（`__text` 380 bytes）、`-Oz` **33,800 bytes**、`--strip -Oz` **33,736 bytes**（`__text` **380 bytes**）、`--emit object -O3` **3,328 bytes** / `-Oz` **3,128 bytes**。PM17・PM22・PM24 により、同じ数値を出力する C 実行ファイル（33,432 bytes、macOS 最小 Mach-O 16 KiB × 2 + 署名）とほぼ同一サイズ（Rust **434,168 bytes** の **約 1/12.9**、Go **2,429,698 bytes** の **約 1/72**）に到達しています。また macOS 同梱ツールチェーン（VSIX）構成でも [GA16](../_features/_completed/GA16-macos-bundled-toolchain-executables-keep-extra-data-page.md)（同梱 LLD `-fixup_chains`）により `examples/hello -O3` が **34,704 bytes**（Wave 1 実測、`__DATA filesize=0`）となっています（構成差は「[ベンチマークの構成と VSIX の構成の違い](#ベンチマークの構成と-vsix-の構成の違い)」を参照）。実行時ピーク RSS（`-O3`）は **1.64 MiB**（1,720,320 bytes、Wave 1 `1,835,008 bytes` から −114,688 bytes）です。
   - 中規模ネイティブ実行ファイル（同上 Apple `ld` 開発構成・`target/perf/PW02-after`、全プロジェクトで `writable_data_bytes = 0`、[PM25](../_perfs/_completed/PM25-static-format-spec-entry-points-and-exact-fixed-formatter.md) による静的書式エントリポイント分割＋厳密 `u128` 固定小数フォーマッタ適用後）: `examples/io` `-O3` **53,160 bytes**（`__text` 27,588 bytes、`--strip` **51,400 bytes**）、`deflate` `-O3` **124,360 bytes**（`--strip` **118,328 bytes**［7→6 ページ、Wave 1 比 −16,528 B］、`__text` **71,316 bytes**、`rodata` 13,357 bytes、`--strip -Oz` **85,336 bytes**）、`regex` `-O3` **142,344 bytes**（`--strip` **135,336 bytes**［9→7 ページ、Wave 1 比 −33,040 B］、`__text` **103,380 bytes**、`rodata` 2,349 bytes、`--strip -Oz` **102,360 bytes**）、`dijkstra` `-O3` **108,088 bytes**（`--strip` **101,784 bytes**［6→5 ページ・99.4 KiB、Wave 1 比 −16,528 B］、`__text` **67,348 bytes**、`rodata` 1,365 bytes、`--strip -Oz` **85,288 bytes**）。単体固定小数 `{x:.6f}` プログラムは `PM25` 計測で native `--strip -O3` **66,984 → 33,896 bytes**（3→1 ページ）、`wasm32 -O3` **43,942 → 7,069 bytes**（−83.9%）へ縮小しました（※ Linux ELF・Windows PE・VSIX 同梱構成の `PM25` サイズは未計測のため削減幅を主張しません）。
   - `examples/hello` WebAssembly（`wasm32`、同上開発構成・Wave 3 `target/perf/PW03-after`、[PM24](../_perfs/_completed/PM24-literal-and-integer-io-puts-direct-utf8-write.md) + [PM26](../_perfs/_completed/PM26-wasm-write-only-module-allocator-exports.md) 適用後）: `-O0` **2,102 bytes**（`CODE` 1,727 bytes、Wave 2 `7,986 bytes` から −73.7%）、**`-O3` 194 bytes**（`CODE` **82 bytes**、`DATA` **0 bytes**、Wave 2 `4,547 bytes` から −95.7%・Wave 1 `8,146 bytes` から −97.6%）、**`-Oz` 194 bytes**（`CODE` **82 bytes**、Wave 2 `3,455 bytes` から −94.4%）。ランタイム不要の純粋エクスポートモジュール（`Mix.tz`）は `-O3` で **318 bytes** です。また PM20（16〜64 B 用 4 KiB ヘッダレススラブページ層＋遅延 2 段ページビットマップ）により、16 B オブジェクト 10 万個保持時の総線形メモリ（64 KiB スタック）は 50 ページ（3,276,800 bytes）から `wasm32` で **26 ページ（1,703,936 bytes、−48.0%）**、`wasm64` で **27 ページ（1,769,472 bytes、−46.0%）** へ半減しています。
5. **言語間 ThinLTO と PGO（PR07・PR08・PB25、`benchmarks/run-lto.mjs`）**: `--emit bitcode` による C ホストとの ThinLTO リンクでは、Tsuzuri の小規模公開関数が C 側ループへインライン展開され、`lto/small_call` が `--emit object` 時の **997.8 ms** から **`--emit bitcode` 時 550.3 ms** へと短縮され、C 単体実装（**543.3 ms**）と完全に同速となります。また `--profile-generate` / `--profile-use`（PR07）およびリリース配布用コンパイラバイナリ自身の PGO ビルドスクリプト（`scripts/build-pgo.mjs`、PB25）をサポートしています。

<a id="async-の中断と継続のコストb08"></a>
<a id="vulkan-と-gpuautof09-phase-3"></a>
<a id="f16-のハードウェア経路d10"></a>
<a id="行列積c11"></a>
<a id="fft-の変換の核と並列バッチnc092026-11-28"></a>
## 並行ランタイム・データ並列・数値・GPU

```sh
node benchmarks/run-tzroutine.mjs target/release/tsuzuri --samples 9
node benchmarks/run-tasks.mjs target/release/tsuzuri --data-parallel
node benchmarks/run-fft.mjs target/release/tsuzuri --runs 9
node benchmarks/run-blas.mjs target/release/tsuzuri --runs 9
node benchmarks/run-tensor.mjs target/release/tsuzuri --runs 9
node benchmarks/run-gpu-ops.mjs target/release/tsuzuri --runs 9
```

### `tzroutine` スケジューラとデータ並列 `Parallel.*`

旧来の `Async` ステートマシン（B08、TZ13 で廃止）および固定 `Task` スレッドプール（F01 / PR06、TZ12 で廃止）はすべて統合され、現在はワークスティーリング型 M:N スケジューラ `tzroutine`（`Routine` / `Parallel`）上で動作します。

- **協調的プリエンプション検査コスト（TZ10、`run-tzroutine.mjs`、9 サンプル中央値）**: 再帰呼び出し前および重い外部呼び出しを含むループのみに検査を限定する配置により、`fib(35)` **27.88 ms**、`gcd` **42.46 ms**、`squares` **16.95 ms**、`map_fold` **15.94 ms**、`chain` **256.56 ms**、`sort` **89.93 ms** と、スカラー / SIMD 計算ループのベクトル化を損なわずオーバーヘッドを数 % 以内に抑えています。また `--allocator small` 併用時の TLS アロケータ `noinline` 付与はヘルパーが待機しうるプログラムのみに限定されています（TZ14）。
- **コールグラフ到達可能性によるスコープ境界・プリエンプション局所化（PR36、2026-12-11、Windows x64・AMD Ryzen AI 7 PRO 350・Clang `-O3`・交互計測 11 サンプル中央値）**: `Routine.scope` を同一モジュールに含む環境で、非並行 C ABI `export def` の短時間呼出しおよび非末尾再帰カーネル（`fib(34)`・分割統治スライス縮小再帰 `slice_sum`）に対する過剰計装除去の実測値は以下のとおりです。

| ワークロード | PR36 前（一律計装） | PR36 後（到達可能性局所化） | 改善倍率 / 削減率 | `-O3` 生成 IR の変化 |
| --- | ---: | ---: | ---: | --- |
| 短時間 C ABI `export def`（2,000,000 回呼出し） | 1,383.12 ms（691.6 ns/call） | **7.00 ms**（3.5 ns/call） | **197× 高速**（-99.5%） | `scope_enter`/`boundary_leave` 除去 |
| 非並行 `fib(34)`（非末尾再帰） | 40.42 ms | **24.82 ms** | **1.63× 高速**（-38.6%） | `@tz.preempt.poll` 1 → 0（IR 30 → 21 行） |
| 非並行 `slice_sum`（262,144 要素 × 8 回、分割統治再帰） | 8.35 ms | **6.37 ms** | **1.31× 高速**（-23.8%） | `@tz.preempt.poll` 2 → 0（IR 57 → 39 行） |
| `benchmarks/cpp/Kernels.tz` 生成 IR | `scope_enter` 11 関数 | **`scope_enter` 1 関数**（`tz_task_parallel` のみ） | -90.9% | `@tz.preempt.poll` 0 件 |
- **`Parallel.*` 対 `Array.*` 実測（`run-tasks.mjs --data-parallel`、`tzroutine` スケジューラ上のウォーム p50 中央値、単位 ms）**:

| ワークロード（要素数 / 反復） | `Parallel.init` | `Array.init` | `Parallel.map` | `Array.map` | `Parallel.sum` | `Array.sum` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `small`（64 / 8） | 0.0106 | **0.0003** | 0.0117 | **0.0003** | 0.0118 | **0.0003** |
| `chunk-boundary`（8,193 / 16） | **0.0473** | 0.0620 | **0.0523** | 0.0628 | 0.0926 | **0.0620** |
| `bulk`（262,144 / 32） | **1.0341** | 5.2173 | **1.1457** | 5.2236 | 5.2878 | **5.2037** |

262,144 要素のバルク処理では `Parallel.init` が **5.05 倍高速**、`Parallel.map` が **4.56 倍高速**であり、8,193 要素のチャンク境界でも既に並列版が逐次版を上回ります（`sum` スイートは計測区間に入力配列の逐次生成時間を含むため合計が約 5.2 ms で揃います）。
- **チャンク内 SSA アキュムレータ化と純粋コールバック小規模逐次カットオフ（PR42、2026-12-12、Windows x64・AMD Ryzen AI 7 PRO 350・Clang `-O3`・9 サンプル中央値、単位 ms）**: `ParallelReduce` の `Copy` アキュムレータを `alloca` スピルから SSA `phi` レジスタへ引き上げ（浮動小数点は fast-math 不使用で IEEE-754 左結合順序を維持）、副作用・同期・待機を含まないことが静的に証明されたネイティブ `Parallel.init` / `map` / `map_ref` / `reduce` コールバックに対して要素数 `<= 512` のインライン逐次カットオフを導入した実測値は以下のとおりです。

| ワークロード（要素数 / 反復） | 指標 | `Parallel.init`（前 → 後） | `Array.init` | `Parallel.map`（前 → 後） | `Array.map` | `Parallel.sum`（前 → 後） | `Parallel.sum` 純粋加算（前 → 後） | `Array.sum` 純粋加算 |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `small`（64 / 8） | ウォーム平均 | 0.0094 → **0.0002**（**47.7×**） | 0.0001 | 0.0124 → **0.0003**（**43.4×**） | 0.0002 | 0.0121 → **0.0002**（**60.2×**） | 0.0146 → **0.0001**（**155.5×**） | 0.00001 |
| `chunk-boundary`（8,193 / 16） | ウォーム p50 | 0.0413 → **0.0346**（**1.19×**） | 0.0493 | 0.0692 → **0.0624**（**1.11×**） | 0.0725 | 0.0484 → **0.0422**（**1.15×**） | 0.0132 → **0.0125**（**1.06×**） | 0.0008 |
| `bulk`（262,144 / 32） | ウォーム p50 | 0.5448 → **0.5491**（対逐次 **1.58×**） | 0.8696 | 0.8247 → **0.8545**（対逐次 **1.53×**） | 1.3039 | 0.8744 → 0.9065 | 0.0662 → 0.0827 | 0.0280 |

### 高精度数値型・動的ディスパッチ・線形代数・FFT・GPU

- **10進浮動小数点 `d64`（D17）・固定小数点 `fix64<S>`（D15）・有理数 `r64`（D16）・`f16`（D10）**:
  - `d64` BID 専用ファストパス（$N = 10^6$）: 同一量子加算 **8.996 ms**（旧ソフトウェア経路 2,448.6 ms に対し **272 倍高速**）、台帳乗加算 **8.265 ms**、指数移動平均 **35.062 ms**（旧経路比 **204 倍高速**）。
  - `fix64<4>` 固定小数点（$N = 10^6$）: SIMD 総和 **0.085 ms**（`f64` 0.977 ms の **11.5 倍高速**かつ十進誤差ゼロ）、配列総和 **0.431 ms**。
  - `r64` 遅延約分有理数（$N = 10^6$、Wave 2 [PR50](../_perfs/_completed/PR50-rational-exact-overflow-fast-path.md)・`target/perf/PW02-after`）: 6 演算連鎖 **0.560 ms**（即時 Euclid 互除法 23.257 ms の **41.5 倍高速**、`f64` 0.939 ms よりも高速。`PW01-compiler` 対 `PW02-compiler` の同一セッション 3 ラウンド交互 A/B は `0.492 vs 0.516`・`0.517 vs 0.517`・`0.496 vs 0.498 ms` で全 3 試行 `差なし`、`_tz_chain_r64` の生成 ARM64 機械語 75 命令も完全一致）、混合累積 **7.794 ms**（Wave 1 `30.410 ms` から **3.90 倍高速化**、`r128-lazy` **14.793 ms**）。
  - `f16` ハードウェア経路（D10）: ARMv8.2-A FP16 命令とカノニカル quiet NaN 正規化により、ソフトウェア変換経路の約 330〜1,480 倍で動作します。
- **動的ディスパッチ（A14・[PR53](../_perfs/_completed/PR53-closed-world-dyn-devirtualization.md)、`run-dyn.mjs`、3,000 要素 × 2,000 周、Wave 3 `target/perf/PW03-after`）**: 閉世界脱仮想化（スロットごとに到達する異なる具象実装 4 件以下をアダプタ番地比較で直接呼び出し＋フォールバック間接呼び出し）により、静的単相化 `generic` **2.270 ms**（`__text` 1,956 B）、タグ付き共用体 `union` **3.948 ms**（468 B）、脱仮想化後の存在型 `dyn Shape` **4.600 ms**（672 B、Wave 2 `15.354 ms` から **3.34 倍高速化**）。不規則な型配列でも `dyn_random` **6.030 ms**（対 `union_random` **5.204 ms**、変更前 31.637 ms から **5.25 倍高速化**）となり、純粋な間接呼び出しの基準となる 6 実装版 `dyn_many`（上限 4 超過）は **15.639 ms** です（詳細: [../benchmarks/results.md §8.2](../benchmarks/results.md#82-高精度数値プリミティブ--ディスパッチ方式比較)）。
- **多次元配列・`Tensor`・`Linalg`・外部 `Blas`（C11・NC12・NC13）**:
  - 純 Tsuzuri キャッシュタイル + 並列実行（`run-tensor.mjs`）: `512×512` 行列積が逐次 **20.71 ms → 並列 4.66 ms（4.44 倍）**、`Linalg.matmul` が逐次 **18.28 ms → 並列 4.62 ms（3.96 倍）**、`384×384` ブロック Cholesky 分解が **3.96 ms**、100 万要素 `Tensor.exp` が逐次 **3.03 ms → 並列 0.78 ms（3.87 倍）**。
  - 外部 `Blas` バックエンド（`run-blas.mjs`、macOS `Accelerate` フレームワーク）: `f64` 行列積 `n = 1,024` で中央値 **6.39 ms（336.1 GFLOP/s）**（C 直接呼び出し 5.72 ms / 375.6 GFLOP/s、純 Tsuzuri 逐次 `Linalg` 144.86 ms との最大誤差 $3.9 	imes 10^{-14}$）、連立一次方程式 `solve n = 512` で **1.52 ms**（最大誤差 $5.6 	imes 10^{-18}$）。
- **混合基数 FFT と並列バッチ（NC09、`run-fft.mjs`）**: 基数 4/2/3/5 カーネルにより `n = 1,024` 単発変換 **5.78 µs**、非 2 べき合成長 `n = 10,000` で **94.2 µs**（2 べき Bluestein のみの場合の 1,133.2 µs に対し **12.0 倍高速**）。並列バッチ変換では `[4096, 1024]` が **29.21 ms → 9.67 ms（3.02 倍）**、`[64, 65536]` が **69.28 ms → 17.99 ms（3.85 倍）**、`fft2 [2048, 2048]` が **148.06 ms → 38.69 ms（3.83 倍）** で全ケース結果一致を確認しています。
- **GPU バックエンドと `Gpu.Auto` コストモデル（F09・NC13・PR49・[PR51](../_perfs/_completed/PR51-gpu-matmul-register-blocked-tiles.md)、`run-gpu-ops.mjs`、2026-12-16 Wave 3 `PW03-after`、Apple M1 Max・MoltenVK `1.4.2` / `vulkan-loader 1.4.363.0`、9 サンプル中央値、64×64 レジスタブロックタイル［16×16 ワークグループ・1 スレッド 4×4 出力］適用後、生データ `target/perf/PW03-after/gpu-ops.jsonl`）**:
  - `gpu-matmul-f32-512`: `CpuReference` **9.245 ms**、`Linalg.matmul_parallel` **1.567 ms**、Vulkan 常駐 **0.859 ms**（Wave 2 `1.455 ms` から `0.590×`）、Vulkan ホスト往復込み **0.967 ms**（CPU 並列を上回る）。
  - `gpu-matmul-f32-1024`: `Linalg.matmul_parallel` **9.997 ms** に対し、Vulkan 常駐 **3.068 ms**（Wave 2 `6.580 ms` から `0.466×`）・ホスト往復込み **4.134 ms**（Wave 2 `7.885 ms` から `0.524×`）、**`Gpu.Auto` 3.031 ms**（`backend: Vulkan`、Wave 2 `5.706 ms` から **1.88 倍高速化**）。純 GPU カーネル単体は `PR51` 計測で `3.765 → 0.916 ms`（**4.11 倍**・2,344 GFLOP/s）。
  - `gpu-matmul-f32-2048`: Vulkan 常駐 **16.927 ms**・ホスト往復込み **18.059 ms**（純 GPU カーネル `28.007 → 5.795 ms`、**4.83 倍**・2,965 GFLOP/s）。`gpu-matmul-i32-1024`: Vulkan 常駐 **3.215 ms**・往復 **4.173 ms**。
  - `gpu-reduce-f32-1m`: `CpuReference` **1.844 ms** に対し Vulkan **1.427 ms**；`gpu-map2-f32-1m`: `CpuReference` **0.346 ms** に対し Vulkan **1.825 ms**。
  - 履歴注記: [PB36](../_perfs/_completed/PB36-cli-frozen-stdlib-summary-and-body-skipping.md)（`6af722a9`）から [PR49](../_perfs/_completed/PR49-gpu-matmul-on-missing-from-std-summary-keep-list.md) までのウォームビルドでは `Gpu.matmul_on` が `std` 要約保持リストから漏れていたため、`Gpu.matmul`・`Gpu.matmul_relaxed` は CPU 参照実装（1024² 約 81.92 ms）で動作していました。PR49 で共有対応表とビルド同値テストを導入して修正済みです。
  - 小規模要素数や軽量 1-lane カーネル（`run-gpu.mjs`・`run-gpu-device.mjs`・`run-gpu-vulkan.mjs`）ではホスト↔デバイス転送と同期の固定費（約 0.3〜0.5 ms）が支配するため、`Gpu.Auto` は命令重み×要素数が初期化・転送コストを回収できる規模でのみ GPU を選択します。

#### 有理数 `r64` の同一計測機 A/B 検証と基準値（PR47、2026-12-15）

- **結論（[PR47](../_perfs/_completed/PR47-r64-alternating-harmonic-same-machine-ab-and-bisect.md)）**:
  - 同一計測機での交互 A/B 計測（D16 完了時 `22578530` vs `origin/main` `7530e6af`、Apple M1 Max・macOS arm64、Apple clang 21.0.0 `/usr/bin/clang`、3 試行 × 9 サンプル、チェックサム `1508954521`、`uptime` 開始前 `10.06 20.45 26.37` → 終了後 `9.90 20.24 26.26`）において、`rational_mixed_accum`（`r64-lazy`）の比 `B / A` は `0.9936×`・`1.0025×`・`1.0019×`（3 試行中央値 **30.923 ms** vs **30.972 ms**）であり、全 3 試行で 1.05 以下となったため **Apple M1 Max では退行なし** と確定しました。
  - **x86-64 での退行の有無は未確認** です。D16 完了時の記録 `20.204 ms` は Windows x86-64（AMD Ryzen AI 7 PRO 350・Clang 22.1.8）の値であり、計測機・OS・ISA・Clang 版が異なるため Apple M1 Max の値とは比較できません（[記録の規約 8](#記録の規約)）。
  - 同一 A/B での参考値: `rational_mixed_accum`（`eager-euclid-gcd`）は 3 試行中央値 `36.902 ms` vs `37.024 ms`（`1.0041×` / `0.9981×` / `1.0066×`）、`rational_chain_6op`（`r64-lazy`）は `0.845 ms` vs `0.485 ms`（`0.5767×` / `0.5741×` / `0.5689×`）。
- **Clang 版の切り分け（同一コンパイラ `7530e6af`、3 試行 × 9 サンプル、`uptime` `10.47 20.19 26.21` → `10.11 19.95 26.09`）**:
  - Apple clang 21.0.0（`/usr/bin/clang`）vs Homebrew clang 22.1.8（`/opt/homebrew/opt/llvm@22/bin/clang`）:
    - `rational_mixed_accum`（`r64-lazy`）: **30.916 ms** vs **29.617 ms**（比 `0.9556×` / `0.9602×` / `0.9580×`）
    - `rational_mixed_accum`（`eager-euclid-gcd`）: **37.047 ms** vs **36.812 ms**（比 `1.0024×` / `0.9963×` / `0.9900×`）
    - `rational_chain_6op`（`r64-lazy`）: **0.487 ms** vs **0.249 ms**（比 `0.5157×` / `0.5128×` / `0.5042×`）
- **PR47 基準値（`target/perf/PR47-after`、PR50 向けベースライン）**:
  - **計測日**: `2026-12-15`
  - **計測機**: Apple M1 Max（10 コア: 8P+2E、`arm64`）、macOS（Darwin 27.2.0 / 27.2.1）、`cpu_mode: generic`
  - **コンパイラ**: `origin/main` コミット `7530e6af`（`7530e6af0fd64de56d3b79d29c14eb0a0544c28d`）、版 `tsuzuri 2026.12.14+stable.1`、SHA-256 `5c1df84c354f89be4f95123d2d59fcd42e8be6d872dd00b74f450f08306de6fc`
  - **`tsuzuri toolchain info` 要約**: `distribution: none`、`TSUZURI_CLANG: /usr/bin/clang (Apple clang version 21.0.0 (clang-2100.4.1.1))`、`node: v20.19.6`
  - **ハーネス・試行**: `benchmarks/run-rational.mjs --samples 9`（PR47、PR `#324`、単一実行・9 サンプル）
  - **前後の負荷（`uptime`）**: 開始前 `8.96 18.10 25.05` → 終了後 `8.81 17.77 24.85`
  - **生データ保存先**: `target/perf/PR47-before`・`target/perf/PR47-after`

| ワークロード | variant | 中央値 (ms) | 最小 (ms) | 最大 (ms) | 備考 |
| --- | --- | ---: | ---: | ---: | --- |
| `rational_chain_6op` (1,000,000) | `r64-lazy` | 0.487 | 0.469 | 0.517 | 遅延約分 `r64` |
| `rational_chain_6op` (1,000,000) | `eager-euclid-gcd` | 23.507 | 22.992 | 23.680 | 即時 Euclid GCD |
| `rational_chain_6op` (1,000,000) | `d64` | 144.463 | 143.643 | 145.889 | 十進浮動小数点参考値（厳密有理数ではない） |
| `rational_chain_6op` (1,000,000) | `f64` | 0.898 | 0.881 | 0.957 | 厳密有理数ではない参考値 |
| `rational_mixed_accum` (1,000,000) | `r64-lazy` | 30.635 | 29.811 | 31.166 | PR50 改善対象 |
| `rational_mixed_accum` (1,000,000) | `eager-euclid-gcd` | 37.023 | 36.614 | 37.477 | 即時 Euclid GCD |
| `rational_mixed_accum` (1,000,000) | `f64` | 0.997 | 0.966 | 1.006 | PR47 D3 追加: 厳密有理数ではない下限参考値 |
| `rational_format_parse` (100,000) | `r64-lazy` | 153.514 | 152.774 | 154.603 | 書式化＋パース |

<a id="ビルド記録2026-10-14計上範囲の修正後"></a>
<a id="規模の上限phase-3"></a>
<a id="llvm-への受け渡しpb03第3フェーズ2026-10-16"></a>
<a id="pb05-デバッグビルド用の高速バックエンド"></a>
<a id="pb06-常駐ビルドサーバーと-watch-モード"></a>
<a id="pb07-codegen-unit-による増分ビルド"></a>
<a id="pb15-同一生成関数の統合"></a>
<a id="局所変数の直接-ssa-出力pb162026-12-03"></a>
<a id="macos-の--g-ビルドの-debug-mappb232026-12-03"></a>
<a id="pb26-の---debug-map-の適用範囲の拡張2026-12-05"></a>
<a id="同一生成関数の統合の関数だけの読み取りpb302026-12-06"></a>
<a id="同一生成関数の統合の鍵と作業スレッドの組み直しpb322026-12-07"></a>
<a id="repl-の-1-入力の待ち時間g13"></a>
<a id="第3フェーズ統合の最終比較2026-10-17"></a>
<a id="第4フェーズ統合の最終比較2026-10-19"></a>
<a id="第5フェーズ統合の最終比較2026-10-20"></a>
## ビルド速度

```sh
node benchmarks/run-frontend.mjs target/release/tsuzuri --out target/perf/frontend-run
node benchmarks/run-packages.mjs target/release/tsuzuri --out target/perf/packages-run
node benchmarks/run-build.mjs target/release/tsuzuri --out target/perf/build-run --sizes 200 --languages tsuzuri
node benchmarks/run-lsp.mjs target/release/tsuzuri --out target/perf/lsp-run
node benchmarks/run-cache.mjs target/release/tsuzuri
```

- **計測条件（`--no-cache` 経路の定義）**:
  - `benchmarks/run-build.mjs` の `build`・`build-wasm`・`emit-llvm` は、`--no-cache` と `TSUZURI_CACHE_DIR=` で計測しています（`benchmarks/run-cache.mjs` の `uncached` も `--no-cache` を指定します）。
  - この経路は既定のビルド経路ではありません。IR ランタイム（`numeric.ll` など）をモジュールに埋め込んでモジュールと一緒に剪定し、ネイティブの C ランタイム（`runtime.c`）はビルドごとに一時オブジェクトファイルへコンパイルします。いずれもキャッシュに保存せず、再利用もしません。
  - ソースからビルドした `tsuzuri` とシステムの Clang を用いる環境（配布物の同梱オブジェクトファイルは読まない）では、この `--no-cache` 経路は既定の経路を空のキャッシュから始めるビルド（`build-runtime-cold`）より高速です。

最新スナップショットの実測表（Tsuzuri 単体のフロントエンド・フルビルド・キャッシュ応答、および合成 20 モジュールの多言語ビルド速度比較）は、[benchmarks/results.md §6.1](../benchmarks/results.md#61-tsuzuri-フロントエンドフルビルドキャッシュ応答9-サンプル中央値) および [benchmarks/results.md §6.2](../benchmarks/results.md#62-多言語ビルド速度比較合成-20-モジュール同一ロジックms) を参照してください。

### ビルド時間の計測条件

Tsuzuri のビルド時間では、次の 3 条件を明確に区別して記録します。

| 条件 | Tsuzuri | 対応する他言語の条件 |
| --- | --- | --- |
| **完全コールド** | 既定経路、空のキャッシュ（`run-build.mjs` の `build-runtime-cold`） | Go の `GOCACHE` 完全コールド（`build`） |
| **std・ランタイム warm** | 既定経路。キャッシュはルートマーカー `.tsuzuri-cache`・`runtime/`・`tools/`・`frontend/std-*.tzs` のみを保持し、計測対象プログラムを捨てるキャッシュで計測と同一引数でビルドして作成する。プロジェクトキャッシュ（`units/`・`thinlto/`・`inputs/`・whole-build・`frontend/` の `p-`/`m-`/`s-`）は空（`run-build.mjs` の `build-std-warm`、およびアルゴリズムベンチマークの計測ビルド） | Go の標準 `std` キャッシュ済（使用 `std` パッケージのみを入れた最適化段別 `GOCACHE`）、C・C++・Rust のクリーンビルド（標準ライブラリはツールチェーンに事前ビルド済み） |
| **`--no-cache`** | `--no-cache` と `TSUZURI_CACHE_DIR=`（`run-build.mjs` の `build`・`build-wasm`・`emit-llvm`） | 該当なし（既定でない経路） |

- **ハーネスごとの適用**:
  - `benchmarks/algorithm/run.mjs`（`deflate`・`regex`・`dijkstra`）: Tsuzuri は `std・ランタイム warm` 条件で計測し、各標本ビルド（`--strip` を含む）の直後に stderr に `cache disabled` が出ないこと、および `runtime/` と `frontend/std-*.tzs` のエントリが増えないことを自動検証します。他言語はプロジェクトキャッシュなし（Go は使用 `std` のみの `GOCACHE`、Zig はグローバルキャッシュ）です。
  - `benchmarks/run-build.mjs`: Tsuzuri は上記 3 条件（`build-std-warm`・`build-runtime-cold`・`build`）と増分系列（`build-warm`・`build-edit-body`・`build-edit-signature`）、Go は `build-std-warm`・`build` と増分系列を計測します。既存の `build-runtime-warm` は whole-build エントリのみを削除し `units/`・`thinlto/`・`frontend/` を残すため、公開比較表には掲載しません。
- **空に近いキャッシュと段別計上に関する注意**:
  - `std・ランタイム warm` のキャッシュには whole-build エントリがほぼ存在しないため、多数エントリ蓄積時の `BuildCache::evict` コストはこの条件の計測値に現れません（[PB51](../_perfs/_completed/PB51-whole-build-cache-evict-scans-metadata-on-every-store.md) で 10 分間隔・stat 統計・区画窓按分へ改善済み）。なお `copyStdCache` はルートの `.evicted` を複製しないため、`std・ランタイム warm` の各標本ビルドでは空に近いキャッシュへの名前列挙と `.evicted` 書き込みが `cache` 段に含まれます。
  - `run-build.mjs` の段別列（`breakdown`）の `cache` は `TSUZURI_TIME_PASSES` の `cache`・`units` 段の合計であり、入力メモの書き込み（`record_pre_analysis_cache`）とランタイムオブジェクトの読み出し（`compile_runtime_object`）は含まず、どちらも `other` に計上されます。
- **PB51 `cache-evict` 前後比較（2026-12-15、Apple M1 Max・macOS arm64、Apple clang 21.0.0、9 サンプル中央値、生データ `target/perf/PB51-before`・`target/perf/PB51-after`）**:
  - Before コンパイラ: `PW00-compiler`（SHA-256 `461ed612...`、`uptime` `103.44 149.14 198.60` → `348.21 239.91 224.84`）／After コンパイラ: PB51 リリースビルド（SHA-256 `6c2d23a9...`、`uptime` `350.12 249.16 228.62` → `517.93 328.27 261.07`、並列レーン稼働下の高負荷参考値。上限収束検証では 6,000 項目・2.235 GiB の合成キャッシュが期限到来保存 4 回で `1.999 GiB` / 5,371 項目へ収束し、before は 0 件回収）。

  | ワークロード（合成項目数） | 指標 | Before 中央値 (ms) | After 中央値 (ms) | After / Before |
  | --- | --- | ---: | ---: | ---: |
  | `hello-cold-store`（0） | `cache` / `total` | 137.012 / 770.267 | 122.688 / 727.044 | `0.895` / `0.944` |
  | `hello-cold-store`（1,000） | `cache` / `total` | 1,053.926 / 1,759.827 | **128.233** / 744.059 | **`0.122`** / `0.423` |
  | `hello-cold-store`（4,000） | `cache` / `total` | 3,297.811 / 3,952.044 | **86.594** / 743.367 | **`0.026`** / `0.188` |
  | `hello-cold-store-due`（0） | `cache` / `total` | 257.406 / 720.183 | 123.974 / 794.748 | `0.482` / `1.104` |
  | `hello-cold-store-due`（1,000） | `cache` / `total` | 843.195 / 1,508.367 | **112.256** / 696.949 | **`0.133`** / `0.462` |
  | `hello-cold-store-due`（4,000） | `cache` / `total` | 2,904.656 / 3,450.294 | **195.112** / 874.338 | **`0.067`** / `0.253` |

- **Wave 1（[PW01](../_perfs/_completed/PW01-wave1-approval-free-p0-measures.md)）再計測の記録（`PW01-after`）**:
  - **計測日**: `2026-12-15`（`dirty: false`、競合ビルドなしの単独実行）
  - **計測機**: Apple M1 Max（10 コア: 8P+2E、`arm64`）、macOS（Darwin 27.2.0 / 27.2.1）、`cpu_mode: generic`
  - **コンパイラ**: `tsuzuri 2026.12.14+stable.1`、SHA-256 `29defe72cb0803dc261c46428fab2fcffb641159b38eec2bfdbfc2a47575c4c4`（`target/perf/PW01-compiler/tsuzuri`）、PR `#325`
  - **ソースツリー識別（記録の規約 2）**: `src` `1390154417f479a5cf3ce21b685cd98921f1c6d3` / `crates` `88ad8a0c076c596b4aba1d876089b30e26350339` / `std` `7c6d7d6e13c9dc4d68d1986c5ed57a5bcb0fbc90` / `guide` `99f96874e6acde8d434b0a7ad795a3dddecb646e` / `Cargo.toml` `34233528ee5ec5a076e76ff4961444fa13f694ed` / `Cargo.lock` `cc9a51e3395a56916ccf890a39198987f21bf659`
  - **`tsuzuri toolchain info` 要約**: `distribution: none`、`TSUZURI_CLANG: /usr/bin/clang (Apple clang version 21.0.0 (clang-2100.4.1.1))`、`TSUZURI_DSYMUTIL: /usr/bin/dsymutil (Apple LLVM version 21.0.0)`、`node: /opt/homebrew/Cellar/node@20/20.19.6/bin/node (v20.19.6)`
  - **計測前後の負荷（`uptime`）**: 開始前 `24.19 29.72 35.70` → 終了後 `18.46 22.41 26.82`（企業デスクトップ常駐サービスあり、競合ビルドなし）
  - **生データ保存先**: `target/perf/PW01-after`（全 9 言語 `algorithm`・`build`・`size`・`process`・`rational`・`gpu-ops`）および `target/perf/PW01-regex-t2`・`PW01-regex-t3`（`regex` 順序ローテーション追加 2 試行）
  - **主な改善（対 `PW00-after`）**: `PB46` により `regex` `-O3` ビルド `2,732.4 → 1,277.2 ms`（`0.467×`）・`deflate` `-O3` ビルド `1,912.6 → 1,190.6 ms`（`0.622×`）・`regex` 独立 3 試行幾何平均 `0.891 → 0.817 ms`（幅 `0.814〜0.822 ms`）、`PB46 + PM22` により `deflate --strip` `184,344 → 134,856 B`・`regex --strip` `217,864 → 168,376 B`・`dijkstra --strip` `134,744 → 118,312 B`・`hello -O0` `70,360 → 53,848 B`（全単一スレッド実行ファイルで `writable_data_bytes = 0`）、`PM23` によりピーク RSS が `deflate` 圧縮 `4.13 → 3.30 MiB`・`regex` Captures `4.86 → 3.78 MiB`、`PR49` により Vulkan `Gpu.Auto` 1024² `81.92 → 8.053 ms`、`GA16` により VSIX macOS 同梱 `hello -O3` `51,368 → 34,704 B`。詳細比較表は [PW01 完了記録](../_perfs/_completed/PW01-wave1-approval-free-p0-measures.md) を参照。

- **Wave 2（[PW02](../_perfs/_completed/PW02-wave2-runtime-and-formatter-measures.md)）再計測の記録（`PW02-after`）**:
  - **計測日**: `2026-12-15`（`dirty: false` 全 2,723 行、競合ビルドなしの単独実行）
  - **計測機**: Apple M1 Max（10 コア: 8P+2E、`arm64`）、macOS（Darwin 27.2.0 / 27.2.1）、`cpu_mode: generic`
  - **コンパイラ**: `tsuzuri 2026.12.14+stable.1`、SHA-256 `83993005137816f28ee9c36220a25a138dd6ddadf6ee0c8eda85e92de2530896`（`target/perf/PW02-compiler/tsuzuri`）、PR `#327`
  - **ソースツリー識別（記録の規約 2）**: `src` `eea8a9c12d74da727f8d37b812121e528685f3ab` / `crates` `88ad8a0c076c596b4aba1d876089b30e26350339` / `std` `7c6d7d6e13c9dc4d68d1986c5ed57a5bcb0fbc90` / `guide` `99f96874e6acde8d434b0a7ad795a3dddecb646e` / `Cargo.toml` `34233528ee5ec5a076e76ff4961444fa13f694ed` / `Cargo.lock` `cc9a51e3395a56916ccf890a39198987f21bf659`
  - **`tsuzuri toolchain info` 要約**: `distribution: none`、`TSUZURI_CLANG: /usr/bin/clang (Apple clang version 21.0.0 (clang-2100.4.1.1))`、`TSUZURI_DSYMUTIL: /usr/bin/dsymutil (Apple LLVM version 21.0.0)`、`node: /opt/homebrew/Cellar/node@20/20.19.6/bin/node (v20.19.6)`（`run-apps.mjs` は Node `v24.21.0`）、MoltenVK `1.4.2`
  - **計測前後の負荷（`uptime`）**: 開始前 `11.73 13.61 30.28` → 終了後 `9.91 11.04 14.42`（企業デスクトップ常駐サービスあり、競合ビルドなし）
  - **生データ保存先**: `target/perf/PW02-after`（全 9 言語 `algorithm`・`build` 20/200 モジュール・`size`・`process`・`rational`・`apps`・`dyn.txt`・`gpu-ops`）
  - **PB47 構成別短縮量（ランタイムキャッシュ空／`--no-cache`、`target/perf/PB47-{before,after}`）**:

    | 構成 | 種目 | Before | After | 短縮量 |
    | --- | --- | ---: | ---: | ---: |
    | 自動 ThinLTO（native `-O3`） | `regex` / `deflate` / `dijkstra` | 3.42 / 3.44 / 3.29 s | **2.28 / 2.30 / 1.98 s** | **−33.3% / −33.1% / −39.8%** |
    | 単一モジュール（`-O3 --lto full`、Phase 2） | `regex` / `deflate` / `dijkstra` | 4.28 / 3.56 / 3.55 s | **2.45 / 1.87 / 1.85 s** | **−42.8% / −47.5% / −47.9%** |
    | `wasm32 --wasm-host wasi -O3` | `regex` | 2.53 s | **2.14 s** | **−15.4%** |
    | `run-build.mjs` `build-runtime-cold -O3` | `synthetic (20)` / `examples/io` | 1,620.3 / 1,438.2 ms (`PW01-after`) | **1,082.4 / 873.8 ms** (`PW02-after`) | **−33.2% / −39.2%** |

  - **PR50 `r64`/`r128` 改善と D2 比較（`target/perf/PR50-{before,phase1,after}` および `PW02-after`）**:
    - `rational_mixed_accum [r64-lazy]`: `30.410 ms`（`PW01-after`、`PR50-before` `31.407 ms`）→ Phase 1 `8.617 ms` → Phase 2 候補 2（`tz_rat64_op_gcd`）**`7.794 ms`**（`PW02-after`、`0.256×` / **3.90 倍高速化**）。`[r128-lazy]`: `21.114 → 14.793 ms`。
    - D2 比較（`r64-lazy` / `chain_6op`）: 1 段ビット長和 `llvm.ctlz`（採択: `8.617 / 0.494 ms`）が代案 A `smul.with.overflow`（`8.944 / 0.480 ms`）および代案 B 2 段判定（`8.828 / 0.560 ms`）を上回った。詳細比較表は [PW02 完了記録](../_perfs/_completed/PW02-wave2-runtime-and-formatter-measures.md) を参照。

- **Wave 6（[PW06](../_perfs/_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md)）再計測の記録（`PW06-before`・`PW06-after`、所有値のコード生成の方式の変更［`PX07`・`PR61`〜`PR66`］）**:
  - **計測日**: `2026-12-20`（日本時間。記録の `date` は UTC の `2026-12-19`。記録はすべて `dirty: false`）。計測は 2 回行いました。1 回目（02:18〜02:42）は、ほかのジョブのビルドとテストが重なり、負荷平均が最大 51 になったので、時間は公開しません。`algorithm` と `apps` の時間は、計測機が静かな時間（負荷平均 7〜14）に取り直した 2 回目（06:50〜06:57）の値で、公開値です。`handoff` の値は 1 回目の値です。実行命令数は負荷にほとんど左右されないので、1 回目の値を使います。
  - **計測対象**: `benchmarks/algorithm` の 3 スイート（`deflate`・`regex`・`dijkstra`）の `Tsuzuri` と `Tsuzuri (FP)`、`apps` 11 種目、`run-handoff.mjs`（PX07）。ほかの 8 言語は再計測していません。
  - **計測機**: Apple M1 Max（10 コア: 8P+2E、`arm64`）、macOS 27.2.1（Darwin 27.2.1）、Apple clang 21.0.0（`/usr/bin/clang`。環境変数 `TSUZURI_CLANG` は未設定）、`-O3 --cpu generic --no-kg`、9 サンプルの中央値（`apps` の時間は 15 サンプル）。Node.js は `v20.19.6`（`run-apps.mjs` は `v24.21.0`）。
  - **コンパイラ（before）**: `tsuzuri 2026.12.14+stable.1`、`origin/main` のコミット `f74e03dd0efc32848b03e142ae2f912dedc8e264`（`git merge-base --is-ancestor` が成功する `main` のコミット）の release ビルド、SHA-256 `4a1b5073c1e0a8ad8baf70af50cf90785e47c99c115ed2e239e9abafe0038646`（`target/perf/PW06-compiler/tsuzuri`）
  - **コンパイラ（after）**: `tsuzuri 2026.12.14+stable.1`、Wave 6 のトレインの木の release ビルド、SHA-256 `44aa41c390a7da874438113748a2fa79f0fa8455bd4154bf0aff1888f2b6e1f2`（`target/perf/PW06-compiler-final/tsuzuri`）、レビュー用 PR `#344`（`PX07`・`PR61`・`PR62`）・`#346`（`PR63`・`PR66`・`PR65`・`PR64`）
  - **ソースツリー識別（記録の規約 2、after）**: `src` `7916f994cdf7d6abb87cad6c48b9e8b4a455ef3d` / `crates` `4288fcf4a56938be68192d16e2dc3148937e3162` / `std` `2ad393b3106bbb7cfb4c13e653e88d4633a68069` / `guide` `99f96874e6acde8d434b0a7ad795a3dddecb646e` / `Cargo.toml` `34233528ee5ec5a076e76ff4961444fa13f694ed` / `Cargo.lock` `cc9a51e3395a56916ccf890a39198987f21bf659`。PX01 記録の `commit` は、ハーネスを実行した作業ツリーの `HEAD`（トレインのブランチ上のコミット `56e31c91f5b6307489628c3fef0a4ba3fff8d048`）で、`main` の祖先ではありません（記録の規約 3）。マージ後に同じ識別を持つ `main` のコミットが確定したら、この欄に追記します。
  - **計測後の変更**: 計測後に、ジャンプで抜けるときの解放の順序だけを変える数行の修正を足した。計測した 6 つのプログラムの出力 IR は、この修正の前後で同一である。
  - **`tsuzuri toolchain info` 要約**: `distribution: none`、`TSUZURI_CLANG: /usr/bin/clang (Apple clang version 21.0.0 (clang-2100.4.1.1))`（環境変数は未設定で、`PATH` から見つけた `clang`）、`node: v20.19.6`（`run-apps.mjs` は Node `v24.21.0`）
  - **計測前後の負荷（`uptime`、負荷平均の 1・5・15 分）**: 1 回目の「開始前」は、前のステップの終了時の値です（`measure-run1.log` は、各ステップの終了時に `uptime` を記録します）。

    | 計測 | ステップ | 開始前 | 終了後 |
    | --- | --- | --- | --- |
    | 2 回目（静かな時間。公開値） | before `algorithm` | `11.43 7.36 6.04` | `14.11 11.54 8.06` |
    | 2 回目 | before `apps` | `14.11 11.54 8.06` | `9.05 10.48 7.95` |
    | 2 回目 | after `algorithm` | `9.05 10.48 7.95` | `7.76 9.24 7.78` |
    | 2 回目 | after `apps` | `7.76 9.24 7.78` | `7.44 8.78 7.72` |
    | 1 回目（`handoff` だけを使用） | before `handoff` | `9.30 17.50 44.50` | `51.00 27.97 41.93` |
    | 1 回目 | before `algorithm`（不使用） | `51.00 27.97 41.93` | `41.41 41.32 44.64` |
    | 1 回目 | before `apps`（不使用） | `41.41 41.32 44.64` | `20.90 35.10 42.02` |
    | 1 回目 | before `build`（不使用） | `20.90 35.10 42.02` | `26.23 29.43 37.64` |
    | 1 回目 | after `handoff` | `26.23 29.43 37.64` | `10.94 21.49 32.75` |
    | 1 回目 | after `algorithm`（不使用） | `10.94 21.49 32.75` | `18.85 20.43 30.37` |
    | 1 回目 | after `apps`（不使用） | `18.85 20.43 30.37` | `11.83 18.07 28.64` |
    | 1 回目 | after `build`（不使用） | `11.83 18.07 28.64` | `12.85 17.37 26.11` |

  - **生データ保存先**: `target/perf/PW06-before`・`target/perf/PW06-after`（`algorithm/algorithm.jsonl`・`apps/apps.jsonl`・`handoff/handoff.jsonl`・`build/build.jsonl`、報告 `algorithm.out`・`apps.out`・`handoff.out`・`build.out`、負荷の記録 `measure-quiet.log`・`measure-run1.log`）。1 回目の計測の全体は `target/perf/PW06-before-run1`・`target/perf/PW06-after-run1` にあり、時間は公開しません。
  - **`Tsuzuri (FP)` と `Tsuzuri` の Before → After（9 サンプル中央値）**: Before は、着手時の `origin/main` `f74e03dd0` のコンパイラで、同じ計測機・同じ手順で取った `PW06-before` の値です。Wave 4 の公開値（`PW04-after`）ではありません。「1 サンプルあたりの実行命令数」の行は、1 回目の計測の `run-handoff.mjs`（既定のビルド）の値です。

    | `deflate` | FP Before | FP After | FP 変化 | 命令型 Before | 命令型 After | 命令型 変化 |
    | --- | ---: | ---: | ---: | ---: | ---: | ---: |
    | `compress_fast` (ms) | 2.884 | 2.438 | −15.5% | 1.983 | 2.064 | +4.1% |
    | `compress_default` (ms) | 11.586 | 11.142 | −3.8% | 9.214 | 9.168 | −0.5% |
    | `inflate` (ms) | 1.211 | 1.193 | −1.5% | 0.897 | 0.883 | −1.6% |
    | 3 種目幾何平均 (ms) | 3.433 | 3.188 | **−7.1%** | 2.540 | 2.557 | +0.7% |
    | 1 サンプルあたりの実行命令数 | 164.32 M | 149.87 M | −8.8% | 113.49 M | 113.49 M | 0.0% |
    | ピーク RSS 圧縮 / 展開 (MiB) | 3.84 / 4.38 | 3.81 / 4.38 | −0.8% / 0.0% | 3.27 / 3.08 | 3.28 / 3.08 | +0.5% / 0.0% |
    | `-O3` ビルド (ms) | 1,169.3 | 1,110.5 | −5.0% | 996.6 | 817.5 | −18.0% |
    | `-O0` ビルド (ms) | 476.8 | 435.3 | −8.7% | 336.6 | 251.1 | −25.4% |
    | 実行ファイル (B) | 142,968 | 142,984 | 0.0% | 124,184 | 124,216 | 0.0% |
    | `--strip` (B) | 135,352 | 135,352 | 0.0% | 118,328 | 118,328 | 0.0% |
    | `__text` (B) | 84,820 | 84,820 | 0.0% | 71,892 | 70,292 | −2.2% |

    | `regex` | FP Before | FP After | FP 変化 | 命令型 Before | 命令型 After | 命令型 変化 |
    | --- | ---: | ---: | ---: | ---: | ---: | ---: |
    | `regex_prefilter` (ms) | 0.461 | 0.600 | +30.2% | 0.390 | 0.462 | +18.5% |
    | `regex_dfa` (ms) | 9.765 | 4.636 | **−52.5%** | 2.874 | 2.997 | +4.3% |
    | `regex_captures` (ms) | 1.006 | 0.602 | **−40.2%** | 0.507 | 0.494 | −2.6% |
    | 3 種目幾何平均 (ms) | 1.654 | 1.187 | **−28.2%** | 0.828 | 0.881 | +6.4% |
    | 1 サンプルあたりの実行命令数 | 95.84 M | 42.52 M | **−55.6%** | 31.49 M | 31.50 M | 0.0% |
    | ピーク RSS DFA / Captures (MiB) | 4.30 / 3.45 | 4.25 / 3.42 | −1.1% / −0.9% | 3.58 / 3.73 | 3.56 / 3.75 | −0.4% / +0.4% |
    | `-O3` ビルド (ms) | 2,447.7 | 1,758.3 | −28.2% | 1,139.9 | 1,034.1 | −9.3% |
    | `-O0` ビルド (ms) | 560.7 | 461.7 | −17.7% | 353.4 | 321.8 | −8.9% |
    | 実行ファイル (B) | 210,008 | 176,968 | −15.7% | 142,152 | 142,200 | 0.0% |
    | `--strip` (B) | 201,448 | 168,424 | −16.4% | 135,336 | 135,336 | 0.0% |
    | `__text` (B) | 167,188 | 130,068 | −22.2% | 99,476 | 98,068 | −1.4% |

    | `dijkstra` | FP Before | FP After | FP 変化 | 命令型 Before | 命令型 After | 命令型 変化 |
    | --- | ---: | ---: | ---: | ---: | ---: | ---: |
    | `dijkstra_build` (ms) | 2.887 | 2.337 | −19.1% | 0.908 | 1.231 | +35.6% |
    | `dijkstra_sssp` (ms) | 5.639 | 5.565 | −1.3% | 4.281 | 4.326 | +1.1% |
    | `dijkstra_bidir` (ms) | 7.421 | 7.600 | +2.4% | 5.744 | 5.477 | −4.6% |
    | 3 種目幾何平均 (ms) | 4.944 | 4.624 | **−6.5%** | 2.816 | 3.078 | +9.3% |
    | 1 サンプルあたりの実行命令数 | 128.43 M | 126.06 M | −1.8% | 79.62 M | 79.49 M | −0.2% |
    | ピーク RSS SSSP / Bidir (MiB) | 4.86 / 5.14 | 4.84 / 5.08 | −0.3% / −1.2% | 5.19 / 5.77 | 5.19 / 5.77 | 0.0% / 0.0% |
    | `-O3` ビルド (ms) | 890.7 | 840.4 | −5.6% | 736.1 | 627.4 | −14.8% |
    | `-O0` ビルド (ms) | 376.0 | 323.2 | −14.0% | 273.2 | 245.2 | −10.2% |
    | 実行ファイル (B) | 126,520 | 126,536 | 0.0% | 107,800 | 107,848 | 0.0% |
    | `--strip` (B) | 118,392 | 118,392 | 0.0% | 101,784 | 101,784 | 0.0% |
    | `__text` (B) | 83,092 | 78,612 | −5.4% | 67,284 | 65,556 | −2.6% |

    - **時間の比**: `Tsuzuri (FP)` と命令型の時間の比（3 種目の幾何平均）は、`deflate` が `1.35 → 1.25`、`regex` が `2.00 → 1.35`、`dijkstra` が `1.76 → 1.50` になりました。実行命令数の比（既定のビルド）は、`deflate` が `1.45 → 1.32`、`regex` が `3.04 → 1.35`、`dijkstra` が `1.61 → 1.59` です。
    - **`--strip` サイズの Wave 4 の記録との差**: `Tsuzuri (FP)` の `--strip` は、Wave 4 の記録（`PW04-after`）から Wave 6 の前の `main`（`PW06-before`）までに、`deflate` が `116.1 → 132.2 KB` に増え、`regex` が `212.9 → 196.7 KB` に減りました（`dijkstra` は `115.6 KB` のまま）。原因は調べていません。Wave 6 の前後では、`regex` が `196.7 → 164.5 KB` に減り、`deflate` と `dijkstra` は変わりません。
  - **PX07 `run-handoff.mjs` の Before → After**（9 サンプルの中央値、1 回目の計測。既定のビルドは `-O3` で IR が 192 KiB 以上のときの自動 ThinLTO。生データ `target/perf/PW06-before/handoff`・`target/perf/PW06-after/handoff`）:

    | ビルド | 形式 | 呼び出し 1 回あたりの命令数 | 1 バイトあたりの命令数 |
    | --- | --- | ---: | ---: |
    | 既定（自動 ThinLTO） | `fp` | 305.2 → **93.0**（−69.5%） | 27.00 → 24.03 |
    | 既定（自動 ThinLTO） | `imp` | 37.9 → 38.0（+0.3%） | 23.01 → 23.01 |
    | `--lto full` | `fp` | 304.2 → **91.6**（−69.9%） | 27.01 → 24.02 |
    | `--lto full` | `imp` | 37.9 → 38.3（+1.1%） | 23.00 → 23.01 |

    | スイート・実装 | ビルド | 1 サンプルあたりの命令数 | 1 サンプルあたりの `free(NULL)` | 1 サンプルあたりの RSS の増分 |
    | --- | --- | ---: | ---: | ---: |
    | `deflate` `tsuzuri` | 既定 | 113.49 M → 113.49 M | 0 → 0 | 0.00 → 0.05 MiB |
    | `deflate` `tsuzuri` | `--lto full` | 116.74 M → 116.76 M | 0 → 0 | 0.00 → 0.00 MiB |
    | `deflate` `tsuzuri_fp` | 既定 | 164.32 M → **149.87 M** | 362,687 → **0** | 0.44 → −0.05 MiB |
    | `deflate` `tsuzuri_fp` | `--lto full` | 153.25 M → 148.03 M | 9 → 0 | 0.49 → −0.05 MiB |
    | `regex` `tsuzuri` | 既定 | 31.49 M → 31.50 M | 0 → 0 | 0.00 → 0.00 MiB |
    | `regex` `tsuzuri` | `--lto full` | 31.65 M → 31.66 M | 0 → 0 | 0.00 → 0.00 MiB |
    | `regex` `tsuzuri_fp` | 既定 | 95.84 M → **42.52 M** | 1,868,137 → **0** | 1.07 → 0.00 MiB |
    | `regex` `tsuzuri_fp` | `--lto full` | 60.64 M → 41.25 M | 13 → 0 | 1.09 → 0.00 MiB |
    | `dijkstra` `tsuzuri` | 既定 | 79.62 M → 79.49 M | 0 → 0 | 0.01 → 0.01 MiB |
    | `dijkstra` `tsuzuri` | `--lto full` | 74.92 M → 74.80 M | 0 → 0 | 0.02 → 0.02 MiB |
    | `dijkstra` `tsuzuri_fp` | 既定 | 128.43 M → **126.06 M** | 3 → **0** | 1.41 → 0.00 MiB |
    | `dijkstra` `tsuzuri_fp` | `--lto full` | 127.33 M → 123.25 M | 0 → 0 | 1.32 → 0.01 MiB |

    | スイート・実装 | `--emit llvm` の行数 | `call void @tz.free(` | `zeroinitializer, ptr` |
    | --- | ---: | ---: | ---: |
    | `deflate` `tsuzuri` | 58,870 → 57,127 | 326 → 235 | 492 → 224 |
    | `deflate` `tsuzuri_fp` | 71,060 → 66,711 | 949 → 457 | 1,439 → 321 |
    | `regex` `tsuzuri` | 69,193 → 66,483 | 772 → 548 | 1,005 → 203 |
    | `regex` `tsuzuri_fp` | 116,840 → 89,741 | 5,392 → 858 | 4,643 → 575 |
    | `dijkstra` `tsuzuri` | 56,661 → 54,853 | 399 → 298 | 659 → 220 |
    | `dijkstra` `tsuzuri_fp` | 67,891 → 62,432 | 1,084 → 372 | 1,315 → 250 |

  - **ビルドの実行命令数**（`tsuzuri build <プログラム> -O0|-O3 --cpu generic --no-kg`。キャッシュなし。clang の子プロセスを含むパイプライン全体が実行した命令数 `instructions retired`。`benchmarks/algorithm` の 6 つのプログラムを `-O0` と `-O3` で測った、before → after）: 命令型は、6 通りすべてで −0.8%〜+0.6% でした。`Tsuzuri (FP)` は、`regex` が `-O0` で −12.7%・`-O3` で −7.2%、`deflate` が −2.7%・−0.6%、`dijkstra` が −3.5%・−1.7% でした。出力 IR が小さくなった分だけ減っています。`algorithm` の手順で測ったビルド時間（上の表の `-O3`・`-O0` ビルド）は、測った値をそのまま載せています。静かな時間の取り直しでは、先に測る before より after が 12 通りすべてで 5〜28% 速く出ました（命令型 9〜25%）。命令型はビルドの命令数が同じなので、ビルド時間の判定には使いません。
  - **計測のゆらぎ**:
    - 命令型の 1 サンプルあたりの実行命令数は、3 スイートとも Wave 6 の前後で変わりません（±0.2%）。このため、命令型の時間の差（3 種目の幾何平均で `deflate` +0.7%、`regex` +6.4%、`dijkstra` +9.3%）は、計測のゆらぎとして扱います。
    - 1 ms 未満の種目（`regex_prefilter`、`dijkstra_build`）は、同じ実行ファイルでも実行ごとに 10〜35% 動きます。1 回の実行の最初の数サンプルが遅いためです。
    - `dijkstra` の命令型を、before と after のコンパイラで交互に 4 回（1 回 41 サンプル）測りました。`dijkstra_build` の中央値は、before が 0.82〜0.91 ms、after が 0.90〜1.01 ms で、最小値は 0.78〜0.84 ms と 0.80〜0.86 ms でした。4 回とも after が高く、差は 4〜23% でした（4 回をまとめた中央値で 10.5%）。命令数が変わらないので、この差は命令数の変化ではありません。原因は調べていません。`dijkstra_sssp` は +0.8%、`dijkstra_bidir` は −0.2% でした（4 回をまとめた中央値）。
    - `PR61` の null 判定を外したコンパイラを加えた 3 回（1 回 41 サンプル）では、`dijkstra_build` の中央値は、before が 0.88〜0.91 ms、after が 0.88〜0.95 ms、判定を外したものが 0.88〜0.90 ms で、3 つの範囲は重なりました。
    - `regex` の FP と命令型の時間の比（3 種目の幾何平均）は、after のコンパイラの 9 サンプルの 2 回の計測で `1.22` 倍と `1.35` 倍でした。0.4 ms 前後の `prefilter` の 9 サンプルの中央値が 0.40〜0.60 ms の間で動くためです。41 サンプルの 4 回で、最後の 30 サンプルの中央値（定常の値）を使うと、`1.17`・`1.11`・`1.21`・`1.18` 倍でした。実行命令数の比は `1.35` 倍（FP が 1 サンプルあたり 42.52 M、命令型が 31.50 M）です。Before は、時間の比が `2.00` 倍、実行命令数の比が `3.04` 倍でした。41 サンプルの計測は作業用の出力で、`PW06-before`・`PW06-after` には含まれません。
  - **`apps` 11 種目（`apps/apps.jsonl`、15 サンプル中央値）**: `Tsuzuri` は、before → after で ±1% を超えて動いたのが 4 種目でした（`map_count` `2.902 → 3.087 ms`（+6.4%）、`tree_transform` `10.325 → 10.478 ms`（+1.5%）、`graph_bfs` `3.570 → 3.527 ms`（−1.2%）、`format_join` `5.031 → 5.087 ms`（+1.1%））。参照実装の C・C++・Rust・Go は、44 件の中央値のうち 14 件が ±1% を超えて動きました（−5.4%〜+6.7%。`format_join` の C++ `6.334 → 6.760 ms`、`closure_pipeline` の Go `2.873 → 2.717 ms` など）。このため、`apps` の差は ±5% 程度のゆらぎを含みます。参照実装の値は公開表に使わず、ゆらぎの目安にだけ使いました。`Tsuzuri` のピーク RSS は、before → after で 11 種目とも 0.03 MiB 以内の差です。Wave 3 の記録値との差が最大なのは `tokenize` で、`10.61 → 11.59 MiB`（before）→ `11.58 MiB`（after）です。この増加は Wave 6 の前の `main` の時点で起きており、原因は調べていません。
  - **`PR61` の null 判定を残す決定（D9、`PR62` の後）**: 統合した木から `src/runtime/heap-native.ll`・`heap-small-native.ll`・`heap-wasm-threads.ll` を `main` の版に戻して、判定を外した release のコンパイラを作り、9 サンプルの中央値で比べました。判定を外すと、1 サンプルあたりの実行命令数は、3 スイートの 6 実装の、既定と `--lto full` のすべて（12 通り）で ±0.15% 以内でした（`regex` の FP は `42.64 M → 42.58 M`、命令型は `31.51 M → 31.55 M`）。`__text` は 0.6〜2.2% 小さくなります（`regex` の命令型は `98,068 → 95,892 B`、FP は `130,068 → 128,084 B`）が、実行ファイルのサイズは変わりません。命令型の `handoff` の 1 呼び出しあたりの命令数は、判定を外すと 3.1% 増えます（`--lto full` では 1.5%）。命令数が減らず、`__text` の差が 1〜2% なので、判定を残します。

- **Wave 4（[PW04](../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md)）再計測の記録（`PW04-after`、関数型プログラミング記述の汎用最適化＋標準ライブラリ改善）**:
  - **計測日**: `2026-12-16`（`dirty: false` 全 282 行 + `apps` 全 11 種目、単独実行）
  - **計測機**: Apple M1 Max（10 コア: 8P+2E、`arm64`）、macOS 27.2.1（Darwin 27.2.1）、`cpu_mode: generic`
  - **コンパイラ**: `tsuzuri 2026.12.14+stable.1`、SHA-256 `abe82e4a1e5e9a1c09ac0b6c3852ad46cfebf59fffefd0c8e5103a3b0b362ecd`（`target/perf/PW04-compiler/tsuzuri`）、PR `#331`
  - **ソースツリー識別（記録の規約 2）**: `src` `6b7b586756b5c890582d404b8197e8040fc28e90` / `crates` `88ad8a0c076c596b4aba1d876089b30e26350339` / `std` `b920d188b4998b17d511bef5c8a705cae76fe3b1` / `guide` `99f96874e6acde8d434b0a7ad795a3dddecb646e` / `Cargo.toml` `34233528ee5ec5a076e76ff4961444fa13f694ed` / `Cargo.lock` `cc9a51e3395a56916ccf890a39198987f21bf659`
  - **`tsuzuri toolchain info` 要約**: `distribution: none`、`TSUZURI_CLANG: /usr/bin/clang (Apple clang version 21.0.0 (clang-2100.4.1.1))`、`node: v20.19.6`（`run-apps.mjs` は Node `v24.21.0`）
  - **計測前後の負荷（`uptime`）**: 開始前 `8.87 14.74 21.10` → 終了後 `13.38 14.73 16.17`
  - **生データ保存先**: `target/perf/PW04-after`（全 10 実装 `algorithm`［`tsuzuri`・`tsuzuri_fp`・C・C++・Rust・Zig・Go・C#・JS・Python］＋`apps` 11 種目）
  - **`Tsuzuri (FP)` Before（Wave 3 `ac87327f`）→ After（Wave 4 `PW04-after`、9 サンプル中央値）**:
    - `deflate`: 幾何平均 **`4.181 → 3.445 ms`（−17.6%）**、`compress_fast` **`3.933 → 2.913 ms`（−25.9%、Go・C# 超え）**、`inflate` **`1.456 → 1.212 ms`（−16.8%）**、`-O3` ビルド `1,285.8 → 1,196.2 ms`（−7.0%）、`--strip` **`132.2 → 116.1 KB`（−12.2%）**。
    - `regex`: 幾何平均 **`2.253 → 1.805 ms`（−19.9%、JavaScript 超え）**、`regex_captures` **`1.998 → 0.949 ms`（−52.5%・2.11 倍高速化、JavaScript 超え）**、`regex_dfa` `9.686 → 9.461 ms`、Captures RSS `3.55 → 3.42 MiB`。
    - `dijkstra`: 幾何平均 **`5.563 → 4.560 ms`（−18.0%、Go 4.708 ms 超え）**、`dijkstra_build` **`3.044 → 2.207 ms`（−27.5%）**、`dijkstra_sssp` **`6.493 → 5.682 ms`（−12.5%）**、`dijkstra_bidir` **`8.709 → 7.563 ms`（−13.2%）**、ピーク RSS **`5.08/5.53 → 4.86/5.09 MiB`（命令型・Rust より省メモリ）**、`-O3` ビルド `913.2 → 889.6 ms`。
    - **既存 `apps` 11 種目無退行確認（`target/perf/PW04-after/apps.jsonl`）**: `csv_aggregate` `8.624 → 7.810 ms`（−9.4%）、`format_join` `5.117 → 4.770 ms`（−6.8%）、`tokenize` `2.815 → 2.638 ms`（−6.3%）、`filter_pipeline` `0.574 → 0.571 ms`（−0.6%）など全 11 種目で退行なし。

- **Wave 3（[PW03](../_perfs/_completed/PW03-wave3-conditional-measures-after-remeasurement.md)）再計測の記録（`PW03-after`、性能改善計画（改訂 2）完了）**:
  - **計測日**: `2026-12-16`（`dirty: false` 全 2,886 行、`slot.mjs` 単独実行）
  - **計測機**: Apple M1 Max（10 コア: 8P+2E、`arm64`）、macOS 27.2.1（Darwin 27.2.1）、`cpu_mode: generic`
  - **コンパイラ**: `tsuzuri 2026.12.14+stable.1`、SHA-256 `cb118a3209bfe086bf008214d19ee7d56bdf7b176252a174db48ad41fcecbfb3`（`target/perf/PW03-compiler/tsuzuri`）、PR `#328`
  - **ソースツリー識別（記録の規約 2）**: `src` `a8b9a3d4a3369571668571ed7abb03625d784c85` / `crates` `88ad8a0c076c596b4aba1d876089b30e26350339` / `std` `4d7adfa791edcdf11c0a0fdf3c15581e617e8d7d` / `guide` `99f96874e6acde8d434b0a7ad795a3dddecb646e` / `Cargo.toml` `34233528ee5ec5a076e76ff4961444fa13f694ed` / `Cargo.lock` `cc9a51e3395a56916ccf890a39198987f21bf659`
  - **`tsuzuri toolchain info` 要約**: `distribution: none`、`TSUZURI_CLANG: /usr/bin/clang (Apple clang version 21.0.0 (clang-2100.4.1.1))`、`TSUZURI_WASM_LD: /opt/homebrew/bin/wasm-ld`、`TSUZURI_OBJDUMP: /opt/homebrew/opt/llvm@21/bin/llvm-objdump`、`node: v20.19.6`（`run-apps.mjs` は Node `v24`）、MoltenVK `1.4.2`
  - **計測前後の負荷（`uptime`）**: 開始前 `17.12 29.72 52.65` → 終了後 `14.25 16.47 20.70`
  - **生データ保存先**: `target/perf/PW03-after`（全 9 言語 `algorithm`・`build` 20/200/`build-edit-body`・`size`・`process`・`apps` 11 種目・`dyn`・`gpu-ops`）
  - **PB50 Phase 1 多言語 1 モジュール本体編集 `-O3` 再ビルド比較（9 標本中央値、`build-edit-body`、`target/perf/PB50-before`）**:

    | 言語 / 条件 | 合成 20 モジュール `-O3` (ms) | 合成 200 モジュール `-O3` (ms) | 備考 |
    | --- | ---: | ---: | --- |
    | **C** (`make -j` 増分) | 231.6 | 241.6 | `clang -O3`、変更ファイルのみ再コンパイル＋リンク |
    | **Tsuzuri** (自動 ThinLTO + PB49 D3(a)) | **422.1**（`PW03-after`: 413.0） | **992.8**（`PW03-after`: 958.9） | system clang 自動 ThinLTO（VSIX 既定の単一モジュールには非適用） |
    | **Go 1.27** (温まった `GOCACHE`) | 537.1 | 604.5 | `go build` |
    | **Rust workspace** (既定 `CARGO_INCREMENTAL=0`) | 574.4 | 1,437.6 | モジュール別 crate |
    | **Rust workspace** (`CARGO_INCREMENTAL=1`) | 872.9 | 2,304.7 | 増分キャッシュ有効 |
    | **C++20** (`make -j` 増分) | 659.6 | 681.4 | `clang++ -O3` |
    | **Rust 単一 crate** (既定 `CARGO_INCREMENTAL=0`) | 809.7 | 5,810.5 | 単一 crate |
    | **Rust 単一 crate** (`CARGO_INCREMENTAL=1`) | 890.6 | 2,966.3 | 単一 crate 増分キャッシュ有効 |

  - **Wave 3 子チケット別ハイライト（詳細は [PW03 完了記録](../_perfs/_completed/PW03-wave3-conditional-measures-after-remeasurement.md)）**:
    - `PB49`（D3(a) `>= 64 KiB` 支配モジュール昇格）: `deflate` コールド `-O3` `1,075.6 → 911.4 ms`（−15.3%、交互 A/B −16.7%〜−18.4%）、`Main.tz` 1 行編集 `944.8 → 550.3 ms`（−41.8%）、サイズ増 0 B。
    - `PB48`（`numeric.ll` 6 族決定的分割）: 埋め込み `--no-cache -O3` **−15.3%〜−40.6%**、非事前ビルド `runtime-cold -O3` **−32.5%〜−58.4%**、直接 `clang -O3 -c` **−45.2%〜−72.6%**。
    - `PM26`: `examples/hello` `wasm32 -O3`/`-Oz` **`4,547 / 3,455 → 194 B`**（`CODE` 82 B、−95.7% / −94.4%）。
    - `PM27`: `File.reads` 1 MiB ASCII ピーク RSS **`3,964,928 → 2,916,352 B`（−1.000 MiB）**、`alloc_bytes` `0.500×`。
    - `PR51`: 64×64 レジスタブロック行列積で純 GPU カーネル `1024²` **4.11×** / `2048²` **4.83×**、`1024² Gpu.Auto` **`5.706 → 3.031 ms`**。
    - `PR52`: 項目 A 名前付き関数 callback 確保 `1,001..1,003 → 0`（CPU `0.51 → 0.06 s`、8.5×）、3 段融合 `apps/filter_pipeline` **0.574 ms**（1 alloc・9.36 MiB）。
    - `PR53`: `dyn` **`15.354 → 4.600 ms`（3.34×）**、`dyn_random` **6.030 ms**、`dyn_many`（6 実装）15.639 ms。
    - `PR54`（Option B 単層 $\le 1,024$）: `apps/map_count` **`4.481 → 2.922 ms`（`0.652×`、Rust 3.583 ms を抜き全言語 1 位）**、`alloc_calls` 20 → 16。
    - `PB50`（Phase 1 のみ `done`）: `-O3` 編集比較・`ALGORITHM_EDIT_PROJECTS` 追加、Phase 2 は S1/S2/S3 により不採択。
- **PX05 再基準化の記録（ハーネス条件是正であり、コンパイラの高速化ではない）**:
  - **計測日**: `2026-12-15`
  - **計測機**: Apple M1 Max（10 コア: 8P+2E、`arm64`）、macOS（Darwin 27.2.0 / 27.2.1）、`cpu_mode: generic`
  - **コンパイラ**: `origin/main` コミット `7530e6af`（`7530e6af0fd64de56d3b79d29c14eb0a0544c28d`）、版 `tsuzuri 2026.12.14+stable.1`、SHA-256 `5c1df84c354f89be4f95123d2d59fcd42e8be6d872dd00b74f450f08306de6fc`
  - **`tsuzuri toolchain info` 要約**: `distribution: none`、`TSUZURI_CLANG: /usr/bin/clang (Apple clang version 21.0.0 (clang-2100.4.1.1))`、`TSUZURI_DSYMUTIL: /usr/bin/dsymutil (Apple LLVM version 21.0.0)`、`node: /opt/homebrew/Cellar/node@20/20.19.6/bin/node (v20.19.6)`
  - **ハーネス**: PX05（PR `#324`）
  - **計測前後の負荷（`uptime`）**: `PX05-before` `21.46 19.91 25.35` → `20.16 30.99 31.48`、`PX05-after` `16.68 29.30 30.86` → `29.47 49.99 53.79`（競合ビルドなし。本計測機は企業デスクトップ常駐サービス `Edge` / `Teams` / `dlp_agent` / `wdavdaemon` / `mds_stores` / `UpdateBrainService` が常時稼働しており、無負荷アイドル時でも macOS `uptime` 負荷平均が 2 を超え、既存の公開基準ラン `c57d7f8a` も同環境で 7〜15 で計測している。本再基準化は競合ビルドを完全停止した単独実行での 9 サンプル中央値であり、独立計測の `PW00-after` とも揺らぎ範囲で一致することを確認済み。専用のヘッドレス無負荷機を確保できた際に絶対値を再更新する）
  - **生データ保存先**: `target/perf/PX05-before`・`target/perf/PX05-after`（アルゴリズム比較レポート: `target/perf/PX05-after/algorithm.md`・`algorithm.json`）
  - **変化の解釈**: 旧公開値（`deflate` `-O3` 3,913.3 ms、`regex` `-O3` 4,737.7 ms、`dijkstra` `-O3` 3,059.7 ms 等）は、アルゴリズムハーネスが `.tsuzuri-cache` を複製せず全キャッシュを無効化していた欠陥と、`run-build.mjs` の比較表が `--no-cache` 経路を用いていた条件不整合によるものです。PX05 の値の変化はハーネスと計測条件の訂正であり、コンパイラの高速化ではありません。また単一実行の値であるため、ビルド時間に関する言語間の順位・倍率は記述しません。

- **ビルド・フロントエンド改善の記録（PB35〜PB39、2026-12-12 実測）**:
  - **差分 in-place `kg-publish` とピーク RSS 分離（PB35）**: 合成 20 モジュール `-O0` 1 モジュール本体編集の `kg-publish` が `400.1 ms → 19.7 ms`（合計 **435.0 ms**、Go 554.0 ms 未満）、合成 200 モジュール `-O3 --lto thin` 編集の `kg-publish` が **19.3 ms**・ピーク RSS が `312.2 → 244.5 MiB` へ短縮されました。
  - **単発 CLI `std` 要約キャッシュと未到達本体スキップ（PB36）**: `examples/hello` の単発ウォーム `tsuzuri check --no-server` がウォール `110 ms → 20 ms`（`total_ms` `85.8 → 18.1 ms`）、ピーク RSS `61.8 → 23.9 MiB`（PB39 適用後 **21.2 MiB**）へ短縮されました。
  - **AST 早期解放・モジュール横断 `TypeId` インターニング・`TypedExpr` 縮小（PB39）**: 合成 1,000 モジュール `check` のピーク RSS が `741.5 → 415.7 MiB`（**-43.9%**）、ウォールタイムが `1,857.9 → 1,324.5 ms`、`specialize` が `201.4 → 84.3 ms`（**2.39 倍高速**）へ改善されました（生成 IR 1 バイト一致）。
  - **ウォーム無変更ビルド最適化（PB38）**: `protect_sources`・`kg::build::protect` の `canonicalize` ホイストと出力 stat メモ化により、無変更ウォームビルドが合成 200 モジュール **31.0 ms**（旧 197.2 ms）、合成 1,000 モジュール **77.9 ms**（旧 417.0 ms）へ短縮されました。
  - **`fast-backend` 標準有効化と決定論的 ThinLTO バケット適応化（PB37）**: 追加 `--features` なしの標準ビルドで `--backend fast` が動作し（合成 20 モジュール `-O0` 編集のバックエンド＋リンク **72.4 ms**）、PB37 の記録では IR バイト数適応 ThinLTO バケットにより合成 20 モジュール `-O3 --lto thin` が `1,616.6 → 1,486.9 ms` へ改善されました（200・1,000 モジュール非退行）。

### 依存パッケージ縮小解析と LSP 応答レイテンシ（PB08・PB20・PB27・PB28・PB29・PB52）

- **大規模依存パッケージの縮小解析（`run-packages.mjs`、500 モジュール SDK のうち 3 モジュールを使用するアプリを毎回編集）**:
  - キャッシュなし全量解析（`check-uncached`）: **1,018.0 ms**（ピーク RSS **405.3 MiB**）
  - 依存要約を利用した高速 `check --no-kg`: **237.8 ms（4.28 倍高速、ピーク RSS 96.4 MiB で約 76% 削減）**
  - 知識グラフ生成込みの既定 `check` / `build -O0` / `build -O3`: それぞれ **2,193.1 ms** / **2,523.0 ms** / **2,788.8 ms**（ビルド時も未使用の 497 モジュールのコード生成を省略）。
- **root 型名衝突時の縮小解析維持（PB52、Wave 9 / `run-packages.mjs --collide-pair`、9 サンプル中央値、2026-12-21）**:
  - 計測機: Apple M3 / Darwin 27.2.0 arm64 / `tsuzuri 2026.12.14+stable.1` / Apple clang 21.0.0（`distribution: none`）/ 生データ: `target/perf/{PW09-before,PW09-after,PB52-before-new,PW09-after-collide-pair}`。
  - ベースライン識別: `main` `afb85e9c`（SHA-256 `85c77dfb…`）。after 識別（train/pw09-all）: tree hash `src` `60143fea…` / `crates` `b861dc2c…` / `std` `48ad3cd1…` / `guide` `99f96874…` / `Cargo.toml` `34233528…` / `Cargo.lock` `cc9a51e3…`（ベンチマーク計測時は `f9776eab`、PB52 対象モジュールは同一）。

  | ワークロード / variant | before 中央値 (ms) | after 中央値 (ms) | after/before | 非衝突比 | ピーク RSS (before → after) |
  | --- | ---: | ---: | ---: | ---: | --- |
  | `sdk-500-used-3` / `check` | 355.784 | 354.119 | 0.995× | 1.000× | 186.6 → 190.8 MB |
  | `sdk-500-used-3` / `check-no-kg` | 68.390 | 68.836 | 1.007× | 1.000× | 59.1 → 59.3 MB |
  | `sdk-500-used-3` / `build-o0` | 372.150 | 367.244 | 0.987× | 1.000× | 198.1 → 199.8 MB |
  | `sdk-500-used-3` / `build-o3` | 187.389 | 187.105 | 0.998× | 1.000× | 66.3 → 67.0 MB |
  | `sdk-500-used-3-collide-pair` / `check` | 1171.824 | 353.130 | 0.301× | 0.997× | 340.6 → 192.8 MB |
  | `sdk-500-used-3-collide-pair` / `check-no-kg` | 437.327 | 69.135 | 0.158× | 1.004× | 241.3 → 59.4 MB |
  | `sdk-500-used-3-collide-pair` / `build-o0` | 1171.121 | 368.234 | 0.314× | 1.003× | 369.8 → 201.9 MB |
  | `sdk-500-used-3-collide-pair` / `build-o3` | 946.257 | 187.253 | 0.198× | 1.001× | 326.6 → 67.0 MB |

  - 全衝突バリアントで `phase_time [parse]` が消失し（`summary-plan` のみで完結）、非衝突ワークロード比は `0.997×〜1.004×`（目標 ≤ 1.10×）、既存ワークロードの変化は `0.987×〜1.007×`（目標 ≤ +2%）。
  - 注記: 単一試行（9 サンプル）の前後比較であり、3 試行幅基準（規約 4）による順位主張は行わない。
- **LSP インクリメンタル再解析レイテンシ（`run-lsp.mjs`、PB08、9 サンプル中央値）**:
  - 編集後の `semanticTokens/full` 応答（`refresh-auto`）: `hello` **4.8 ms**、500 モジュール依存 `packages` **77.8 ms**、`big` **112.9 ms**、合成 200 モジュール `syn200` **115.9 ms**（未編集時のトークン取得は **0.2〜1.0 ms**）。
  - 単一診断に対する Quick Fix コードアクション応答（`big`）: **51.9〜52.6 ms**。

## 性能指標の記録

### 記録の規約

性能の公開値・チケット完了報告・Wave の締めくくり記録（`target/perf/PW00-after` 等）は、次の 8 規約に従って記述します。

1. **計測メタデータの必須添付**: 公開する値には、計測したコンパイラ（規約 2）、版（`tsuzuri --version`）、SHA-256、`tsuzuri toolchain info` の要約（`distribution` と `TSUZURI_CLANG`）、計測機（CPU・OS）、日付、前後の負荷（`uptime`）、生データの保存先（`target/perf/<run_id>`）、試行回数を添える。
2. **squash・rebase 耐性のあるコンパイラ識別**: PR やトレインブランチのコミットは squash・rebase で `main` から消えるため、ブランチ SHA のみを書かない。
   - `main` 上のコミットからビルドしたコンパイラで計測した値は、`git merge-base --is-ancestor <sha> origin/main` が成功する `main` のコミットを記載する。
   - トレイン内で子チケットの変更を含むコンパイラで計測した値（Wave 親チケットの締めくくり等）は、squash・rebase 後も不変なソース識別（`git rev-parse HEAD:src HEAD:crates HEAD:std HEAD:guide HEAD:Cargo.toml HEAD:Cargo.lock` の 6 個のハッシュ。`guide/` は `src/guide.rs` でバイナリに埋め込まれる）と PR 番号を記載する。マージ後に同一識別を持つ `main` コミットが確定したら、次にその節を更新するチケットで追記する。
   - ハーネスを変更したトレイン内で計測した値は、ハーネス変更チケット ID と PR 番号を併記する（例: PX05）。
3. **PX01 `commit` フィールドの扱い**: PX01 記録の `commit` はハーネス実行時の作業ツリー `HEAD` であり、コンパイラ実体は `host.tsuzuri_sha256` で識別される。コンパイラの出所は規約 2 に従い別途記載する。
4. **順位・倍率の 3 試行幅基準**: 言語間の順位や倍率（表の倍率列を含む）は、独立した 3 回の試行の幅（各試行の中央値の最小〜最大）が重ならない場合のみ記載し、重なる場合は「同等」と書く。本規約は PX06 以降に記述・更新する順位・倍率へ適用する（規約 4 以前の未再計測節における順位・倍率は、独立 3 試行の幅で検証していない）。
5. **プロファイル値の再現性**: プロファイル値（`TSUZURI_TIME_PASSES`、`clang -ftime-trace`・`-ftime-report`）は入力ファイル（ユニットの `.ll` 等）とコマンドを併記し、手元で再現しない値は引用しない。
6. **比較値の出典と条件一致**: 他言語の比較値は同一の計測器・標本数で実測した値のみを採用し、出典のない比較値は記載しない。
7. **非同等ワークロードの注記**: 安全検査の有無やアルゴリズム・データ構造の差異など同じ仕事でない比較は、表の注記に明記する。
8. **同一計測機・構成の原則**: 前後比較（版間比較を含む）は同一の計測機・OS・構成の値同士で行う。計測機が異なる値を並べる場合は計測機を明記し、その差を退行または改善と呼ばない（例: D16 完了時の `rational_mixed_accum` 20.204 ms は Windows x86-64、現行公開値 31.284 ms は Apple M1 Max の値であり直接比較できない）。

### 実行命令数と所有値の受け渡しの計測（PX07）

指標 `instructions`（単位 `count`）は、プログラムが実行した命令の数です。計測機の負荷が高いと時間はばらつきますが、命令数はほとんど変わりません。同じ実行ファイルを負荷平均 67〜150 のときに 5 回実行した差は、0.2% 以下でした。ただし、呼び出し 1 回あたりの命令数（下の `handoff`）は 4 回の実行の差から求めるので、ばらつきがこれより大きくなります。9 サンプルの記録では、`imp` の値の幅が 2.6〜9.0%、`fp` の値の幅が 0.4〜1.9% でした。時間の差を判定できないときの根拠に使い、CI の合否には使いません。

| ホスト | 読み方 | 数える範囲 |
| --- | --- | --- |
| macOS | `/usr/bin/time -l` の `instructions retired` | ユーザーモードとカーネルモード |
| Linux | `perf stat -x, -e instructions:u` | ユーザーモード |
| Windows、`perf` を使えない Linux、命令数を数えられない仮想マシン | 測らない。ランナーは「測れない」と表示して、終了コード 0 で終わる | – |

`benchmarks/run-handoff.mjs` は、所有値の受け渡しと、ムーブ済みの値の解放にかかる費用を測るランナーです。Tsuzuri だけを測ります。

- `handoff`: `benchmarks/handoff` は、同じ表を同じ手順で走査する処理を 2 通りに書いたプログラムです。`fp` は所有するレコードを引数と戻り値のタプルで受け渡し、`imp` は `ref mut` で更新します。1 回の呼び出しで走査する長さを 32 バイトと 4,096 バイトに変えて、呼び出し 1 回あたりと 1 バイトあたりの命令数を求めます。
- `algorithm`: `benchmarks/algorithm` の `tsuzuri` と `tsuzuri_fp` について、`bench` の 1 サンプル（3 種目の合計）あたりの命令数、C ライブラリに届いた `free(NULL)` の回数、最大 RSS の増分を求めます。`--emit llvm` の出力（LLVM が最適化する前の IR）に含まれる、解放の呼び出し `call void @tz.free(` と、ゼロ書き込み `zeroinitializer, ptr` の個数も数えます。

命令数、`free(NULL)` の回数、RSS の増分は、反復の回数だけを変えた 2 回の実行の差を回数で割った値です。起動、コーパスの読み込み、正規表現のコンパイルの費用は入りません。`free` の回数は、`benchmarks/handoff/free_probe.c` を共有ライブラリにして実行ファイルに読み込ませ、1 回だけ数えます。ほかの値は `--samples` 回（既定は 9）測った中央値です。

```sh
node benchmarks/run-handoff.mjs target/release/tsuzuri --metrics target/perf/after      # 2 つのスイートを、既定のビルドと --lto full のビルドで測る
node benchmarks/run-handoff.mjs target/release/tsuzuri --suite handoff --lto default --samples 1   # 最小プログラムだけを、既定のビルドで 1 回測る
node benchmarks/metrics.mjs report target/perf/after --baseline target/perf/before      # 命令数を前後で比べる
```

`--metrics` の記録 `handoff.jsonl` には、命令数だけが入ります。`workload` は `handoff-call`・`handoff-byte`・`algorithm-<スイート>-sample`、`variant` は書き方と LTO の構成（`fp-lto-default`、`tsuzuri-fp-lto-full` など）です。標本は命令数の差で、`size` はその差に含まれる回数（呼び出し 650,240 回、20,971,520 バイト、20 サンプル）です。1 回あたりの値は、標本を `size` で割って求めます。`--samples` が 9 未満の記録は `quick` になります。

既定のビルドは、`-O3` で IR が 192 KiB 以上のとき、自動で ThinLTO になります。下の表のプログラムは、すべてこの条件に当てはまります。`TSUZURI_CLANG` に拡張子つきのスクリプトを指定すると自動 ThinLTO が使われず、既定のビルドの値が `--lto full` と同じになるので、ランナーは `TSUZURI_CLANG` の値を表の後に表示します。

次の表は、[PX07](../_perfs/_completed/PX07-owned-handoff-and-drop-measurement.md) と Wave 6 の子チケットの起票に使ったコンパイラの値です。

- **計測日**: `2026-12-19`（9 標本の中央値。記録は `dirty: true`。ランナーを足した変更をコミットする前に測ったため）
- **計測機**: Apple M1 Max（10 コア: 8P+2E、`arm64`）、macOS 27.2.1、`cpu_mode: generic`
- **コンパイラ**: `tsuzuri 2026.12.14+stable.1`、SHA-256 `abe82e4a1e5e9a1c09ac0b6c3852ad46cfebf59fffefd0c8e5103a3b0b362ecd`（PR `#331`。ソースツリー識別は「ビルド時間の計測条件」の Wave 4 の記録と同じ）
- **ビルド**: `-O3 --cpu generic --no-kg`。`tsuzuri toolchain info` は `distribution: none`、`TSUZURI_CLANG: /usr/bin/clang (Apple clang version 21.0.0 (clang-2100.4.1.1))`
- **計測前後の負荷（`uptime`）**: 開始前 `13.94 57.55 74.92` → 終了後 `11.80 37.27 63.09`
- **生データ保存先**: `target/perf/PX07-ticket-compiler`

| ビルド | 形式 | 呼び出し 1 回あたりの命令数 | 起票時の値 | 1 バイトあたりの命令数 | 起票時の値 |
| --- | --- | ---: | ---: | ---: | ---: |
| 既定（自動 ThinLTO） | `fp` | 305.6 | 305.2 | 27.02 | 27.02 |
| 既定（自動 ThinLTO） | `imp` | 37.4 | 36.7 | 23.02 | 23.03 |
| `--lto full` | `fp` | 303.9 | 299.1 | 27.02 | 27.20 |
| `--lto full` | `imp` | 37.8 | 34.4 | 23.01 | 23.01 |

| スイート・実装 | ビルド | 1 サンプルあたりの命令数 | 起票時の値 | 1 サンプルあたりの `free(NULL)` | 1 サンプルあたりの RSS の増分 |
| --- | --- | ---: | ---: | ---: | ---: |
| `deflate` `tsuzuri` | 既定 | 113.51 M | 113.46 M | 0 | 0.00 MiB |
| `deflate` `tsuzuri` | `--lto full` | 116.79 M | 116.75 M | 0 | 0.00 MiB |
| `deflate` `tsuzuri_fp` | 既定 | 162.86 M | 162.88 M | 362,687 | 0.45 MiB |
| `deflate` `tsuzuri_fp` | `--lto full` | 153.26 M | 153.22 M | 9 | 0.38 MiB |
| `regex` `tsuzuri` | 既定 | 31.55 M | 31.45 M | 0 | 0.00 MiB |
| `regex` `tsuzuri` | `--lto full` | 31.66 M | 31.60 M | 0 | 0.00 MiB |
| `regex` `tsuzuri_fp` | 既定 | 95.81 M | 95.86 M | 1,867,766 | 1.11 MiB |
| `regex` `tsuzuri_fp` | `--lto full` | 66.92 M | 66.83 M | 13 | 1.08 MiB |
| `dijkstra` `tsuzuri` | 既定 | 79.63 M | 79.56 M | 0 | 0.01 MiB |
| `dijkstra` `tsuzuri` | `--lto full` | 74.92 M | 74.88 M | 0 | 0.00 MiB |
| `dijkstra` `tsuzuri_fp` | 既定 | 129.77 M | 129.71 M | 3 | 1.43 MiB |
| `dijkstra` `tsuzuri_fp` | `--lto full` | 126.41 M | 126.30 M | 0 | 1.41 MiB |

| スイート・実装 | `--emit llvm` の行数 | `call void @tz.free(` | `zeroinitializer, ptr` |
| --- | ---: | ---: | ---: |
| `deflate` `tsuzuri` | 58,850 | 326 | 492 |
| `deflate` `tsuzuri_fp` | 70,996 | 941 | 1,451 |
| `regex` `tsuzuri` | 69,152 | 772 | 1,020 |
| `regex` `tsuzuri_fp` | 116,362 | 5,352 | 4,747 |
| `dijkstra` `tsuzuri` | 56,645 | 399 | 659 |
| `dijkstra` `tsuzuri_fp` | 67,796 | 1,070 | 1,317 |

「起票時の値」は、同じコンパイラを 2026-12-17 に作業用のスクリプトで 1 回測った値です（負荷平均 30〜60）。`free(NULL)` の回数と IR の個数は、起票時の値と一致しました。Wave 6 の後（after）の値と、前後の比較は、「ビルド時間の計測条件」の節にある Wave 6 の記録に載せています。

### Wave 7（`PW07`）再計測の記録（`PW07-before` → `PW07-after`）

- **計測日**: `2026-12-20`〜`2026-12-21`（9 サンプル中央値、Apple M3 / 8 cores / macOS 27.2.1、`cpu_mode: generic`）
- **コンパイラ（before）**: `tsuzuri 2026.12.14+stable.1`（SHA-256 `35bae32513ec95684527481c104f2a116e6e1850c58fd0a9f709ef74671eeab7`、`cdc08e95`、`dirty: false`、`target/perf/PW07-before`）
- **コンパイラ（after）**: `tsuzuri 2026.12.14+stable.1`（Train 3 プレビュー木 `eb8a330b`、`styles`/`algorithm`/`apps` は SHA-256 `1e19d4c1583c2422df08809908f7a736bf114ed2a165897ba29c9c17ad0ad30d`、`build` 再計測 `build-lazy-fusion` は遅延初期化追加後の `4020adf75f1ed9a2550d85698d3300bd5e11141090f2207119d7b5f0febef5e8`、`dirty: true`）
- **ツールチェーン**: `styles`/`algorithm`/`build` は Homebrew clang 23.1.7、`apps` は `TSUZURI_CLANG=/usr/bin/clang`（Apple clang 21.0.0。[GA61](../_features/_completed/GA61-run-apps-strict-float-ir-llvm23-vector-fdiv.md)）
- **生データ保存先**: `target/perf/PW07-before`・`target/perf/PW07-after`（および `target/perf/PW07-after/build-lazy-fusion`）

#### `benchmarks/run-styles.mjs`（`-O3` 命令/要素・比・解放/反復）

| グループ / 変種 | Before `-O3`（比 / 解放） | After `-O3`（比 / 解放） | 備考 |
| --- | ---: | ---: | --- |
| `reduce/pipeline-sum` | 10.92（1.56 / 4） | **6.00（0.86 / 0）** | PR71 単一法則融合 |
| `reduce/let-callbacks` | 13.36（1.91 / 4） | **6.00（0.86 / 0）** | PR70 + PR71 |
| `reduce/compose` | 16.36（2.34 / 4） | **6.00（0.86 / 0）** | PR70 + PR71 |
| `reduce/iter-chain` | 11.50（1.64 / 0） | **6.00（0.86 / 0）** | PR71 `__step` + PR72 |
| `reduce/iter-slice-chain` | 9.00（1.29 / 0） | **6.00（0.86 / 0）** | PR71 `__step` |
| `dot/map2-sum` | 6.79（1.70 / 1） | **4.00（1.00 / 0）** | PR71 |
| `dot/zip-fold` | 5.83（1.46 / 1） | **4.00（1.00 / 0）** | PR71 |
| `build/map-mapi` | 5.71（1.11 / 2） | **4.67（0.91 / 1）** | PR71 |
| `filter-build/filter-map` | 10.35（1.45 / 4） | **7.77（1.10 / 3）** | PR71 |
| `scan/scan` | 9.73（2.28 / 4） | **4.66（1.09 / 1）** | PR71 `Vec.__push_within` |
| `count/map-count` | 9.17（1.53 / 1） | **6.00（1.00 / 0）** | PR71 |
| `grid/mapir-mapi-sum` | 1.67 倍 | **4.02（1.00 / 0）** | PR71 |
| `option-chain/{maybe-bind,maybe-ce,user-bind,user-map-bind}` | 1.45〜2.14 倍 | **9.13（1.12 / 0）** | `maybe-match` と同一（PR67・PR70） |
| `state-builder/state-ce` | 18.86 倍（PR70 起票時） | **5.25（1.00 / 0）** | PR70 |
| `closures/compose` | 1.00 倍 | **4.00（1.00 / 0）** | PR70 |
| `dispatch/rec` | 1.00 倍 | **6.50（1.00 / 0）** | PR69 |
| `budget-{last,deep}/last` | – | **8.00 / 8.02（1.00 / 0）** | PR73 |
| `seq/seq-map-filter` | 27.08 倍（2,000,003） | **155.01（22.14 / 3）** | PR71 Phase 4 案 C（`Seq.__state`、確保定数 3 回） |
| `max/map-max` | 9.33（1.55 / 1） | 16.00（2.67 / 0） | 融合済みだが `Array.max` 内の `Maybe` 分岐が残る（`map-fold-max` は `6.00 / 1.00`） |
| `list-reduce/pipeline` | – | 14.67（2.10 / 5） | Step 13（S8/D9/A31）で組み込み `List.map` を維持 |
| `list-map/map-fold` | – | 7.29（1.46 / 1） | 同上 |
| `list-map/mapi-fold` | – | 26.68（5.33 / 262） | `of_vec` が `List.fold` 前に連結リストを構築 |
| `list-scaling (N=1M)/ref-pattern` | trap | trap（stack overflow） | `ListTail` ビューは PR69 規則 6 対象外 |

`reduce/user-fold-rec` は `-O0` でスタックオーバーフローしていた状態から `-O0` 比 `2.50` で完走しました。

#### `benchmarks/algorithm`（3 種目幾何平均、ms）・`apps`・`build`

- `algorithm`:
  - `deflate`: `Tsuzuri` `1.889 → 1.846 ms`、`Tsuzuri (FP)` `2.431 → 2.403 ms`
  - `regex`: `Tsuzuri` `0.994 → 0.955 ms`、`Tsuzuri (FP)` `1.106 → 1.116 ms`（`-O3` ビルド `1071.9 → 979.4 ms`）
  - `dijkstra`: `Tsuzuri` `2.840 → 2.941 ms`、`Tsuzuri (FP)` `4.107 → 4.069 ms`
- `apps`（11 種目）: `filter_pipeline` の `alloc_calls` が **`1 → 0`**（他 10 種目は確保回数不変）。`PW07-before/apps` は高負荷時のノイズを含んでいたため（例: `tokenize` `7.185 → 2.195 ms`）、wall time の減少幅は改善値として主張せず退行なしと記録します。
- `build`（`build-lazy-fusion`）: 実サンプル 8 種目はすべて `0.37×`〜`1.006×`。`synthetic/200` は `-O0` `459.788 → 496.041 ms`（`+7.9%`、`cpu_time` `1430 → 1470 ms`）、`-O3` `1705.767 → 1775.146 ms`（`+4.1%`、S6 上限 `+5%` 内、`executable_bytes` `259,768 → 226,744 B` **`-12.7%`**、`phase_time:emit` `117.189 → 194.93 ms`、`peak_rss` `136.6 → 173.0 MiB`）。

### PX01 形式の記録と公開値

PX01 形式は `schema: 1` の決定論的 JSON Lines フォーマットです。各レコードは生サンプル配列、中央値、最小値、最大値、`run_id`、`commit`、`dirty` フラグ、ホスト環境（CPU・コア数・OS・Clang・`rustc`・Node.js）、および計測対象 `tsuzuri` バイナリの SHA-256 を保持します。生データは `target/perf/<run_id>/<suite>.jsonl` に出力し、公開集計データは [metrics.json](benchmarks-data/metrics.json) から `node scripts/gen-docs.mjs` によって以下のブロックへ自動展開されます。

```sh
node benchmarks/metrics.mjs report target/perf/v2026-12-core target/perf/v2026-12-apps \
  target/perf/v2026-12-compiler target/perf/v2026-12-packages --publish
node benchmarks/metrics.mjs report target/perf/after --baseline target/perf/before
```

> 出所注記: 下の生成ブロックが示す `commit 8118df0d6f11` は #293 ブランチのコミットであり `origin/main` の祖先ではありません（`main` 上では squash 後の `c57d7f8a` に相当し、`src/`・`crates/`・`std/`・`guide/`・`Cargo.toml`・`Cargo.lock` の内容は同一です。生データ `docs/benchmarks-data/metrics.json` の `commit` 値は書き換えません）。

<!-- generated:perf-metrics -->
**run `v2026-12-clean-core`** / 2026-12-11T13:21:57.414Z / commit `8118df0d6f11`

- CPU: Apple M1 Max / arm64 / 10 cores / darwin 27.2.1
- Clang: Apple clang version 21.0.0 (clang-2100.4.1.1) / rustc: rustc 1.98.1 (48a229cea 2026-09-01) (Homebrew) / Node: v24.21.0
- Tsuzuri SHA-256: `1f8078aeb188d231da3cecdb2cd7453e62cdd84ff8bd77282bae9a07df9f7a60`

**wall_time (ms) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri direct | Tsuzuri computation | Tsuzuri | Tsuzuri dispatch | Tsuzuri scalar | Tsuzuri cpu-reference | Tsuzuri linalg-matmul-parallel | Tsuzuri vulkan-warm | Tsuzuri vulkan-roundtrip | Tsuzuri auto | Tsuzuri vulkan | Tsuzuri object | Tsuzuri bitcode | Tsuzuri build | Tsuzuri build-object | Tsuzuri execute | Tsuzuri vector | Tsuzuri parallel-init-cold | Tsuzuri parallel-init-warm | Tsuzuri parallel-init-warm-p50 | Tsuzuri array-init-cold | Tsuzuri array-init-warm | Tsuzuri array-init-warm-p50 | Tsuzuri parallel-map-cold | Tsuzuri parallel-map-warm | Tsuzuri parallel-map-warm-p50 | Tsuzuri array-map-cold | Tsuzuri array-map-warm | Tsuzuri array-map-warm-p50 | Tsuzuri parallel-sum-cold | Tsuzuri parallel-sum-warm | Tsuzuri parallel-sum-warm-p50 | Tsuzuri array-sum-cold | Tsuzuri array-sum-warm | Tsuzuri array-sum-warm-p50 | Tsuzuri pool-cold | Tsuzuri pool-warm | Tsuzuri pool-warm-p50 | Tsuzuri serial | Tsuzuri parallel | Tsuzuri blocked | C | C c-only | C++ | Rust | Go | C# | JavaScript |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `computations/bind` | 200000 | 0.332 | 0.332 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.330 | 0.397 | - | - | - |
| `computations/checked` | 200000 | 0.526 | 0.536 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.523 | 0.538 | - | - | - |
| `computations/delayed` | 50000 | 0.135 | 0.134 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.133 | 0.153 | - | - | - |
| `computations/array_for` | 820 | 0.001 | 0.001 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.001 | 0.001 | - | - | - |
| `computations/array_bind` | 820 | 0.001 | 0.001 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.001 | 0.001 | - | - | - |
| `computations/owned_capture` | 820 | 0.003 | 0.003 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.003 | 0.003 | - | - | - |
| `computations/std_option` | 200000 | 0.462 | 0.462 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.461 | 0.461 | - | - | - |
| `computations/std_result` | 200000 | 0.545 | 0.544 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.529 | 0.548 | - | - | - |
| `computations/std_option_owned` | 820 | 0.019 | 0.019 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.032 | 0.002 | - | - | - |
| `computations/std_option_length` | 200000 | 0.401 | 0.404 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.398 | 0.471 | - | - | - |
| `control/while_mix` | 800000 | - | - | 1.324 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 1.324 | - | 1.326 | 1.322 | - | - | - |
| `control/for_mix` | 800000 | - | - | 1.316 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 1.317 | - | 1.316 | 2.109 | - | - | - |
| `control/tail_mix` | 800000 | - | - | 1.311 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 1.307 | - | 1.311 | 1.309 | - | - | - |
| `control/tail_if_mix` | 800000 | - | - | 1.321 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 1.325 | - | 1.322 | 1.323 | - | - | - |
| `control/tail_builtin_mix` | 800000 | - | - | 1.315 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 1.321 | - | 1.323 | 1.319 | - | - | - |
| `control/match_dispatch` | 800000 | - | - | 0.265 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.430 | - | 0.430 | 0.266 | - | - | - |
| `control/array_sum` | 400000 | - | - | 0.176 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.178 | - | 0.176 | 0.175 | - | - | - |
| `control/array_index_sum` | 400000 | - | - | 0.178 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.178 | - | 0.181 | 0.182 | - | - | - |
| `control/array_copy` | 200000 | - | - | 0.139 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.143 | - | 0.142 | 0.141 | - | - | - |
| `control/list_sum` | 10000 | - | - | 0.005 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.189 | - | 0.189 | 0.189 | - | - | - |
| `control/closure_capture` | 100000 | - | - | 0.197 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.197 | - | 0.198 | 0.197 | - | - | - |
| `control/closure_churn` | 100000 | - | - | 0.664 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.656 | - | 0.658 | 0.946 | - | - | - |
| `control/record_pipeline` | 800000 | - | - | 1.320 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 1.318 | - | 1.314 | 1.318 | - | - | - |
| `control/integer128_mix` | 200000 | - | - | 0.523 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.522 | - | 0.523 | 0.545 | - | - | - |
| `control/float32_mix` | 400000 | - | - | 0.925 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.927 | - | 0.924 | 0.924 | - | - | - |
| `control/float64_mix` | 400000 | - | - | 0.913 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.918 | - | 0.917 | 0.919 | - | - | - |
| `cpp/integer_mix` | 2000000 | - | - | 3.297 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 3.281 | 3.283 | - | - | - |
| `cpp/mandelbrot` | 243 | - | - | 13.608 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 13.617 | 13.592 | - | - | - |
| `cpp/array_sum` | 800000 | - | - | 0.355 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.355 | 0.356 | - | - | - |
| `cpp/utf16_scan` | 26215 | - | - | 0.007 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.008 | 0.008 | - | - | - |
| `cpp/utf16_compare` | 26215 | - | - | 0.014 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.042 | 0.021 | - | - | - |
| `cpp/utf16_validate` | 26215 | - | - | 0.037 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.056 | 0.113 | - | - | - |
| `cpp/utf8_roundtrip` | 26215 | - | - | 0.074 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.101 | 0.110 | - | - | - |
| `cpp/format_parse` | 5000 | - | - | 0.381 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.339 | 1.202 | - | - | - |
| `cpp/math_intrinsics` | 50000 | - | - | 0.526 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.529 | 0.526 | - | - | - |
| `cpp/task_sequence` | 50000 | - | - | 0.083 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.082 | 0.083 | - | - | - |
| `cpp/task_sequential` | 50000 | - | - | 1.314 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 1.314 | 1.309 | - | - | - |
| `cpp/task_parallel` | 50000 | - | - | 0.372 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.403 | 0.449 | - | - | - |
| `dispatch/sum` | 1048577 | - | - | - | 0.116 | 0.118 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.118 | - | - | - | - | - | - |
| `gpu-ops/gpu-matmul-f32-512` | 134217728 | - | - | - | - | - | 9.419 | 2.552 | 1.484 | 1.629 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `gpu-ops/gpu-matmul-f32-1024` | 1073741824 | - | - | - | - | - | - | 18.182 | 8.059 | 7.650 | 7.649 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `gpu-ops/gpu-map2-f32-1m` | 1048576 | - | - | - | - | - | 1.853 | - | - | - | - | 1.933 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `gpu-ops/gpu-reduce-f32-1m` | 1048576 | - | - | - | - | - | 1.818 | - | - | - | - | 1.475 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `lto/small_call` | 1000000000 | - | - | - | - | - | - | - | - | - | - | - | 1017.055 | 557.732 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 550.324 | - | - | - | - | - |
| `managed/control-while_mix` | 800000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 1.590 | 1.578 | 39.016 |
| `managed/control-for_mix` | 800000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 1.586 | 1.591 | 38.907 |
| `managed/control-tail_mix` | 800000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 1.579 | 1.611 | 38.700 |
| `managed/control-tail_if_mix` | 800000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 1.575 | 1.584 | 38.610 |
| `managed/control-tail_builtin_mix` | 800000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 1.586 | 1.585 | 38.220 |
| `managed/control-match_dispatch` | 800000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 1.324 | 1.558 | 47.759 |
| `managed/control-array_sum` | 400000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.698 | 0.614 | 15.772 |
| `managed/control-array_index_sum` | 400000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.691 | 0.611 | 15.783 |
| `managed/control-array_copy` | 200000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.542 | 0.418 | 11.709 |
| `managed/control-list_sum` | 10000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.115 | 0.260 | 0.572 |
| `managed/control-closure_capture` | 100000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.235 | 0.202 | 5.158 |
| `managed/control-closure_churn` | 100000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.837 | 2.408 | 12.252 |
| `managed/control-record_pipeline` | 800000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 1.579 | 1.571 | 38.169 |
| `managed/control-integer128_mix` | 200000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.659 | 0.731 | 12.599 |
| `managed/control-float32_mix` | 400000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.931 | 0.924 | 2.501 |
| `managed/control-float64_mix` | 400000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.924 | 0.926 | 3.957 |
| `managed/cpp-integer_mix` | 2000000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 3.966 | 3.275 | 68.234 |
| `managed/cpp-mandelbrot` | 243 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 13.925 | 16.099 | 14.903 |
| `managed/cpp-array_sum` | 800000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 1.270 | 1.230 | 29.012 |
| `managed/cpp-utf16_scan` | 26215 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.034 | 0.031 | 0.069 |
| `managed/cpp-utf16_compare` | 26215 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.067 | 0.021 | 0.009 |
| `managed/cpp-utf16_validate` | 26215 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.098 | 0.081 | 0.368 |
| `managed/cpp-utf8_roundtrip` | 26215 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.295 | 0.116 | 0.420 |
| `managed/cpp-format_parse` | 5000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.272 | 0.283 | 0.736 |
| `managed/cpp-math_intrinsics` | 50000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.538 | 0.530 | 0.528 |
| `managed/cpp-task_sequence` | 50000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.122 | 0.670 | 1.895 |
| `managed/cpp-task_sequential` | 50000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 1.569 | 1.317 | 27.232 |
| `managed/cpp-task_parallel` | 50000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.357 | 0.425 | 56.287 |
| `managed/computations-bind` | 200000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.391 | 0.330 | 9.754 |
| `managed/computations-checked` | 200000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.859 | 0.863 | 14.877 |
| `managed/computations-delayed` | 50000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.185 | 0.196 | 7.777 |
| `managed/computations-array_for` | 820 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.002 | 0.001 | 0.078 |
| `managed/computations-array_bind` | 820 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.002 | 0.001 | 0.077 |
| `managed/computations-owned_capture` | 820 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.003 | 0.003 | 0.065 |
| `managed/computations-std_option` | 200000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.570 | 0.564 | 14.377 |
| `managed/computations-std_result` | 200000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.845 | 0.787 | 16.076 |
| `managed/computations-std_option_owned` | 820 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.029 | 0.019 | 0.061 |
| `managed/computations-std_option_length` | 200000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.617 | 0.598 | 14.666 |
| `mix/integer_mix` | 5000000 | - | - | 8.154 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 8.079 | - | - | - | - | - | - |
| `process/examples/hello` | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 341.738 | 327.270 | 27.821 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `simd/sum` | 1048577 | - | - | - | - | 0.112 | - | - | - | - | - | - | - | - | - | - | - | 0.345 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.118 | - | - | - | - | - | - |
| `tasks-data/small` | 64 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.063 | 0.016 | 0.009 | 0.001 | 0.000 | 0.000 | 0.058 | 0.019 | 0.015 | 0.001 | 0.000 | 0.000 | 0.058 | 0.019 | 0.015 | 0.001 | 0.000 | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `tasks-data/chunk-boundary` | 8193 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.099 | 0.059 | 0.055 | 0.066 | 0.062 | 0.062 | 0.105 | 0.055 | 0.055 | 0.073 | 0.063 | 0.061 | 0.137 | 0.090 | 0.086 | 0.066 | 0.062 | 0.062 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `tasks-data/bulk` | 262144 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 1.257 | 1.172 | 1.140 | 5.253 | 5.222 | 5.226 | 1.246 | 1.210 | 1.175 | 5.400 | 5.307 | 5.273 | 5.402 | 5.283 | 5.271 | 5.332 | 5.234 | 5.249 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `tasks/tiny` | 4 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.067 | 0.020 | 0.019 | - | - | - | - | - | - | - | - | - | - |
| `tasks/small` | 32 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.174 | 0.060 | 0.055 | - | - | - | - | - | - | - | - | - | - |
| `tasks/bulk` | 1024 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 2.067 | 1.093 | 1.106 | - | - | - | - | - | - | - | - | - | - |
| `tasks/coarse` | 16 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.452 | 0.348 | 0.344 | - | - | - | - | - | - | - | - | - | - |
| `tensor/matrix-mul-512` | 262144 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 20.194 | 4.883 | - | - | - | - | - | - | - | - |
| `tensor/linalg-matmul-bt-512` | 262144 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 18.106 | 6.080 | - | - | - | - | - | - | - | - |
| `tensor/linalg-cholesky-384` | 147456 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 3.813 | - | - | - | - | - | - | - |
| `tensor/tensor-exp-1m` | 1048576 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 3.050 | 0.689 | - | - | - | - | - | - | - | - |
| `tensor/tensor-add-into-1m` | 1048576 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.327 | 0.237 | - | - | - | - | - | - | - | - |
| `tensor/tensor-sum-axis0-1024x1024` | 1048576 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.185 | 0.179 | - | - | - | - | - | - | - | - |
| `tensor/linalg-matmul-512` | 262144 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 17.643 | 4.596 | - | - | - | - | - | - | - | - |

**cpu_time (ms) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri direct | Tsuzuri computation | Tsuzuri | Tsuzuri build | Tsuzuri build-object | Tsuzuri execute | Tsuzuri parallel-init-warm | Tsuzuri array-init-warm | Tsuzuri parallel-map-warm | Tsuzuri array-map-warm | Tsuzuri parallel-sum-warm | Tsuzuri array-sum-warm | Tsuzuri pool-warm | C | C++ | Rust |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `computations/bind` | 200000 | 0.329 | 0.329 | - | - | - | - | - | - | - | - | - | - | - | - | 0.328 | 0.394 |
| `computations/checked` | 200000 | 0.523 | 0.534 | - | - | - | - | - | - | - | - | - | - | - | - | 0.522 | 0.537 |
| `computations/delayed` | 50000 | 0.133 | 0.133 | - | - | - | - | - | - | - | - | - | - | - | - | 0.132 | 0.152 |
| `computations/array_for` | 820 | 0.001 | 0.001 | - | - | - | - | - | - | - | - | - | - | - | - | 0.001 | 0.001 |
| `computations/array_bind` | 820 | 0.001 | 0.001 | - | - | - | - | - | - | - | - | - | - | - | - | 0.001 | 0.001 |
| `computations/owned_capture` | 820 | 0.003 | 0.003 | - | - | - | - | - | - | - | - | - | - | - | - | 0.003 | 0.003 |
| `computations/std_option` | 200000 | 0.459 | 0.459 | - | - | - | - | - | - | - | - | - | - | - | - | 0.458 | 0.458 |
| `computations/std_result` | 200000 | 0.537 | 0.536 | - | - | - | - | - | - | - | - | - | - | - | - | 0.525 | 0.541 |
| `computations/std_option_owned` | 820 | 0.018 | 0.018 | - | - | - | - | - | - | - | - | - | - | - | - | 0.032 | 0.002 |
| `computations/std_option_length` | 200000 | 0.399 | 0.399 | - | - | - | - | - | - | - | - | - | - | - | - | 0.394 | 0.468 |
| `control/while_mix` | 800000 | - | - | 1.318 | - | - | - | - | - | - | - | - | - | - | 1.318 | 1.319 | 1.316 |
| `control/for_mix` | 800000 | - | - | 1.310 | - | - | - | - | - | - | - | - | - | - | 1.309 | 1.311 | 2.101 |
| `control/tail_mix` | 800000 | - | - | 1.306 | - | - | - | - | - | - | - | - | - | - | 1.303 | 1.309 | 1.306 |
| `control/tail_if_mix` | 800000 | - | - | 1.313 | - | - | - | - | - | - | - | - | - | - | 1.318 | 1.315 | 1.317 |
| `control/tail_builtin_mix` | 800000 | - | - | 1.306 | - | - | - | - | - | - | - | - | - | - | 1.316 | 1.315 | 1.314 |
| `control/match_dispatch` | 800000 | - | - | 0.263 | - | - | - | - | - | - | - | - | - | - | 0.429 | 0.428 | 0.264 |
| `control/array_sum` | 400000 | - | - | 0.174 | - | - | - | - | - | - | - | - | - | - | 0.175 | 0.175 | 0.174 |
| `control/array_index_sum` | 400000 | - | - | 0.176 | - | - | - | - | - | - | - | - | - | - | 0.177 | 0.178 | 0.176 |
| `control/array_copy` | 200000 | - | - | 0.137 | - | - | - | - | - | - | - | - | - | - | 0.141 | 0.140 | 0.140 |
| `control/list_sum` | 10000 | - | - | 0.004 | - | - | - | - | - | - | - | - | - | - | 0.188 | 0.188 | 0.188 |
| `control/closure_capture` | 100000 | - | - | 0.196 | - | - | - | - | - | - | - | - | - | - | 0.196 | 0.197 | 0.196 |
| `control/closure_churn` | 100000 | - | - | 0.661 | - | - | - | - | - | - | - | - | - | - | 0.654 | 0.655 | 0.941 |
| `control/record_pipeline` | 800000 | - | - | 1.311 | - | - | - | - | - | - | - | - | - | - | 1.313 | 1.311 | 1.313 |
| `control/integer128_mix` | 200000 | - | - | 0.522 | - | - | - | - | - | - | - | - | - | - | 0.520 | 0.520 | 0.543 |
| `control/float32_mix` | 400000 | - | - | 0.919 | - | - | - | - | - | - | - | - | - | - | 0.922 | 0.919 | 0.921 |
| `control/float64_mix` | 400000 | - | - | 0.911 | - | - | - | - | - | - | - | - | - | - | 0.914 | 0.912 | 0.916 |
| `cpp/integer_mix` | 2000000 | - | - | 3.283 | - | - | - | - | - | - | - | - | - | - | - | 3.268 | 3.267 |
| `cpp/mandelbrot` | 243 | - | - | 13.539 | - | - | - | - | - | - | - | - | - | - | - | 13.553 | 13.558 |
| `cpp/array_sum` | 800000 | - | - | 0.354 | - | - | - | - | - | - | - | - | - | - | - | 0.354 | 0.355 |
| `cpp/utf16_scan` | 26215 | - | - | 0.007 | - | - | - | - | - | - | - | - | - | - | - | 0.008 | 0.008 |
| `cpp/utf16_compare` | 26215 | - | - | 0.014 | - | - | - | - | - | - | - | - | - | - | - | 0.042 | 0.021 |
| `cpp/utf16_validate` | 26215 | - | - | 0.036 | - | - | - | - | - | - | - | - | - | - | - | 0.056 | 0.113 |
| `cpp/utf8_roundtrip` | 26215 | - | - | 0.071 | - | - | - | - | - | - | - | - | - | - | - | 0.098 | 0.109 |
| `cpp/format_parse` | 5000 | - | - | 0.379 | - | - | - | - | - | - | - | - | - | - | - | 0.336 | 1.195 |
| `cpp/math_intrinsics` | 50000 | - | - | 0.523 | - | - | - | - | - | - | - | - | - | - | - | 0.523 | 0.524 |
| `cpp/task_sequence` | 50000 | - | - | 0.082 | - | - | - | - | - | - | - | - | - | - | - | 0.082 | 0.082 |
| `cpp/task_sequential` | 50000 | - | - | 1.307 | - | - | - | - | - | - | - | - | - | - | - | 1.306 | 1.303 |
| `cpp/task_parallel` | 50000 | - | - | 1.484 | - | - | - | - | - | - | - | - | - | - | - | 1.611 | 1.652 |
| `mix/integer_mix` | 5000000 | - | - | 8.131 | - | - | - | - | - | - | - | - | - | - | 8.080 | - | - |
| `process/examples/hello` | - | - | - | - | 410.000 | 370.000 | 0.000 | - | - | - | - | - | - | - | - | - | - |
| `tasks-data/small` | 64 | - | - | - | - | - | - | 0.022 | 0.000 | 0.027 | 0.000 | 0.026 | 0.000 | - | - | - | - |
| `tasks-data/chunk-boundary` | 8193 | - | - | - | - | - | - | 0.109 | 0.062 | 0.112 | 0.063 | 0.108 | 0.062 | - | - | - | - |
| `tasks-data/bulk` | 262144 | - | - | - | - | - | - | 5.994 | 5.199 | 5.987 | 5.257 | 5.384 | 5.207 | - | - | - | - |
| `tasks/tiny` | 4 | - | - | - | - | - | - | - | - | - | - | - | - | 0.031 | - | - | - |
| `tasks/small` | 32 | - | - | - | - | - | - | - | - | - | - | - | - | 0.148 | - | - | - |
| `tasks/bulk` | 1024 | - | - | - | - | - | - | - | - | - | - | - | - | 4.551 | - | - | - |
| `tasks/coarse` | 16 | - | - | - | - | - | - | - | - | - | - | - | - | 1.460 | - | - | - |

**alloc_calls (count) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri direct | Tsuzuri computation | Tsuzuri |
| --- | ---: | ---: | ---: | ---: |
| `computations/bind` | 64 | 0 | 0 | - |
| `computations/checked` | 64 | 0 | 0 | - |
| `computations/delayed` | 64 | 0 | 0 | - |
| `computations/array_for` | 64 | 1 | 1 | - |
| `computations/array_bind` | 64 | 1 | 1 | - |
| `computations/owned_capture` | 64 | 1 | 1 | - |
| `computations/std_option` | 64 | 0 | 0 | - |
| `computations/std_result` | 64 | 0 | 0 | - |
| `computations/std_option_owned` | 64 | 55 | 55 | - |
| `computations/std_option_length` | 64 | 0 | 0 | - |
| `control/while_mix` | 800000 | - | - | 0 |
| `control/for_mix` | 800000 | - | - | 0 |
| `control/tail_mix` | 800000 | - | - | 0 |
| `control/tail_if_mix` | 800000 | - | - | 0 |
| `control/tail_builtin_mix` | 800000 | - | - | 0 |
| `control/match_dispatch` | 800000 | - | - | 0 |
| `control/array_sum` | 400000 | - | - | 1 |
| `control/array_index_sum` | 400000 | - | - | 1 |
| `control/array_copy` | 200000 | - | - | 2 |
| `control/list_sum` | 10000 | - | - | 1 |
| `control/closure_capture` | 100000 | - | - | 0 |
| `control/closure_churn` | 100000 | - | - | 0 |
| `control/record_pipeline` | 800000 | - | - | 0 |
| `control/integer128_mix` | 200000 | - | - | 0 |
| `control/float32_mix` | 400000 | - | - | 0 |
| `control/float64_mix` | 400000 | - | - | 0 |
| `cpp/integer_mix` | 2000000 | - | - | 0 |
| `cpp/mandelbrot` | 243 | - | - | 0 |
| `cpp/array_sum` | 800000 | - | - | 1 |
| `cpp/utf16_scan` | 26215 | - | - | 24 |
| `cpp/utf16_compare` | 26215 | - | - | 27 |
| `cpp/utf16_validate` | 26215 | - | - | 26 |
| `cpp/utf8_roundtrip` | 26215 | - | - | 26 |
| `cpp/format_parse` | 5000 | - | - | 5000 |
| `cpp/math_intrinsics` | 50000 | - | - | 0 |
| `cpp/task_sequence` | 50000 | - | - | 0 |
| `cpp/task_sequential` | 50000 | - | - | 0 |
| `cpp/task_parallel` | 50000 | - | - | 1 |

**alloc_bytes (bytes) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri direct | Tsuzuri computation | Tsuzuri |
| --- | ---: | ---: | ---: | ---: |
| `computations/bind` | 64 | 0 | 0 | - |
| `computations/checked` | 64 | 0 | 0 | - |
| `computations/delayed` | 64 | 0 | 0 | - |
| `computations/array_for` | 64 | 512 | 512 | - |
| `computations/array_bind` | 64 | 512 | 512 | - |
| `computations/owned_capture` | 64 | 2048 | 2048 | - |
| `computations/std_option` | 64 | 0 | 0 | - |
| `computations/std_result` | 64 | 0 | 0 | - |
| `computations/std_option_owned` | 64 | 1210 | 1210 | - |
| `computations/std_option_length` | 64 | 0 | 0 | - |
| `control/while_mix` | 800000 | - | - | 0 |
| `control/for_mix` | 800000 | - | - | 0 |
| `control/tail_mix` | 800000 | - | - | 0 |
| `control/tail_if_mix` | 800000 | - | - | 0 |
| `control/tail_builtin_mix` | 800000 | - | - | 0 |
| `control/match_dispatch` | 800000 | - | - | 0 |
| `control/array_sum` | 400000 | - | - | 3200000 |
| `control/array_index_sum` | 400000 | - | - | 3200000 |
| `control/array_copy` | 200000 | - | - | 3200000 |
| `control/list_sum` | 10000 | - | - | 80024 |
| `control/closure_capture` | 100000 | - | - | 0 |
| `control/closure_churn` | 100000 | - | - | 0 |
| `control/record_pipeline` | 800000 | - | - | 0 |
| `control/integer128_mix` | 200000 | - | - | 0 |
| `control/float32_mix` | 400000 | - | - | 0 |
| `control/float64_mix` | 400000 | - | - | 0 |
| `cpp/integer_mix` | 2000000 | - | - | 0 |
| `cpp/mandelbrot` | 243 | - | - | 0 |
| `cpp/array_sum` | 800000 | - | - | 6400000 |
| `cpp/utf16_scan` | 26215 | - | - | 196560 |
| `cpp/utf16_compare` | 26215 | - | - | 393172 |
| `cpp/utf16_validate` | 26215 | - | - | 327636 |
| `cpp/utf8_roundtrip` | 26215 | - | - | 294864 |
| `cpp/format_parse` | 5000 | - | - | 193948 |
| `cpp/math_intrinsics` | 50000 | - | - | 0 |
| `cpp/task_sequence` | 50000 | - | - | 0 |
| `cpp/task_sequential` | 50000 | - | - | 0 |
| `cpp/task_parallel` | 50000 | - | - | 128 |

**wall_time (ms) / wasm32 / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri direct | Tsuzuri computation | Tsuzuri | Tsuzuri build-wasm |
| --- | ---: | ---: | ---: | ---: | ---: |
| `computations/bind` | 1024 | 0.002 | 0.002 | - | - |
| `computations/checked` | 1024 | 0.002 | 0.002 | - | - |
| `computations/delayed` | 1024 | 0.003 | 0.003 | - | - |
| `computations/array_for` | 820 | 0.001 | 0.001 | - | - |
| `computations/array_bind` | 820 | 0.001 | 0.001 | - | - |
| `computations/owned_capture` | 820 | 0.003 | 0.003 | - | - |
| `computations/std_option` | 1024 | 0.002 | 0.002 | - | - |
| `computations/std_result` | 1024 | 0.002 | 0.002 | - | - |
| `computations/std_option_owned` | 820 | 0.004 | 0.004 | - | - |
| `computations/std_option_length` | 1024 | 0.002 | 0.002 | - | - |
| `mix/integer_mix` | 5000000 | - | - | 8.216 | - |
| `process/examples/hello` | - | - | - | - | 288.643 |

**wasm_bytes (bytes) / wasm32 / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri computation | Tsuzuri | Tsuzuri build-wasm | Tsuzuri nocache |
| --- | ---: | ---: | ---: | ---: | ---: |
| `computations/module` | - | 9895 | - | - | - |
| `mix/module` | - | - | 318 | - | - |
| `process/examples/hello` | - | - | - | 7262 | - |
| `size/hello` | - | - | 7262 | - | 7262 |
| `size/io` | - | - | 13658 | - | 13658 |
| `size/point` | - | - | 74 | - | 74 |
| `size/functional` | - | - | 9781 | - | 9781 |
| `size/currying` | - | - | 7227 | - | 7227 |

**user_time (ms) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri object | Tsuzuri bitcode | Tsuzuri build | Tsuzuri build-object | Tsuzuri execute | C c-only |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `lto/small_call` | 1000000000 | 970.000 | 510.000 | - | - | - | 510.000 |
| `process/examples/hello` | - | - | - | 350.000 | 310.000 | 0.000 | - |

**executable_bytes (bytes) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri object | Tsuzuri bitcode | Tsuzuri build | Tsuzuri | Tsuzuri nocache | Tsuzuri strip | C c-only | C | Rust | Go |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `lto/small_call` | 1000000000 | 33704 | 33656 | - | - | - | - | 33656 | - | - | - |
| `process/examples/hello` | - | - | - | 50648 | - | - | - | - | - | - | - |
| `size/hello` | - | - | - | - | 50648 | 50648 | 50392 | - | 33432 | 434168 | 2429698 |
| `size/io` | - | - | - | - | 52280 | 52280 | 51336 | - | - | - | - |
| `size/point` | - | - | - | - | 50328 | 50328 | 50104 | - | - | - | - |
| `size/functional` | - | - | - | - | 52584 | 52584 | 51368 | - | - | - | - |
| `size/computations` | - | - | - | - | 33464 | 33464 | 33432 | - | - | - | - |
| `size/control` | - | - | - | - | 51720 | 51720 | 50984 | - | - | - | - |
| `size/currying` | - | - | - | - | 50600 | 50600 | 50344 | - | - | - | - |
| `size/polymorphism` | - | - | - | - | 33464 | 33464 | 33432 | - | - | - | - |
| `size/tzroutines` | - | - | - | - | 92584 | 92584 | 87000 | - | - | - | - |

**wall_time (ms) / native / none / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri check |
| --- | ---: | ---: |
| `process/examples/hello` | - | 105.735 |

**cpu_time (ms) / native / none / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri check |
| --- | ---: | ---: |
| `process/examples/hello` | - | 210.000 |

**user_time (ms) / native / none / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri check |
| --- | ---: | ---: |
| `process/examples/hello` | - | 200.000 |

**sys_time (ms) / native / none / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri check |
| --- | ---: | ---: |
| `process/examples/hello` | - | 10.000 |

**peak_rss (bytes) / native / none / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri check |
| --- | ---: | ---: |
| `process/examples/hello` | - | 66551808 |

**phase_time (ms) / native / none / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri check |
| --- | ---: | ---: |
| `process/examples/hello [load]` | - | 0.607 |
| `process/examples/hello [cache]` | - | 0.065 |
| `process/examples/hello [parse]` | - | 6.187 |
| `process/examples/hello [check]` | - | 61.831 |
| `process/examples/hello [specialize]` | - | 5.047 |
| `process/examples/hello [closures]` | - | 0.036 |
| `process/examples/hello [ownership]` | - | 0.218 |
| `process/examples/hello [total]` | - | 75.196 |

**wall_time (ms) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build | Tsuzuri execute |
| --- | ---: | ---: | ---: |
| `process/examples/hello` | - | 282.701 | 20.193 |

**cpu_time (ms) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build | Tsuzuri execute |
| --- | ---: | ---: | ---: |
| `process/examples/hello` | - | 360.000 | 0.000 |

**user_time (ms) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build | Tsuzuri execute |
| --- | ---: | ---: | ---: |
| `process/examples/hello` | - | 300.000 | 0.000 |

**sys_time (ms) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build | Tsuzuri execute |
| --- | ---: | ---: | ---: |
| `process/examples/hello` | - | 60.000 | 0.000 |

**peak_rss (bytes) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build | Tsuzuri execute |
| --- | ---: | ---: | ---: |
| `process/examples/hello` | - | 67796992 | 1753088 |

**phase_time (ms) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build |
| --- | ---: | ---: |
| `process/examples/hello [load]` | - | 0.560 |
| `process/examples/hello [cache]` | - | 0.001 |
| `process/examples/hello [parse]` | - | 6.390 |
| `process/examples/hello [check]` | - | 60.283 |
| `process/examples/hello [specialize]` | - | 7.407 |
| `process/examples/hello [closures]` | - | 0.037 |
| `process/examples/hello [ownership]` | - | 0.227 |
| `process/examples/hello [emit]` | - | 3.378 |
| `process/examples/hello [tool.clang]` | - | 156.955 |
| `process/examples/hello [total]` | - | 251.317 |

**executable_bytes (bytes) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build | Tsuzuri | Tsuzuri nocache |
| --- | ---: | ---: | ---: | ---: |
| `process/examples/hello` | - | 52696 | - | - |
| `size/hello` | - | - | 52696 | 52696 |
| `size/io` | - | - | 89320 | 89320 |
| `size/point` | - | - | 67096 | 67096 |
| `size/functional` | - | - | 71880 | 71880 |
| `size/computations` | - | - | 34216 | 34216 |
| `size/control` | - | - | 52264 | 52264 |
| `size/currying` | - | - | 52920 | 52920 |
| `size/polymorphism` | - | - | 33928 | 33928 |
| `size/tzroutines` | - | - | 114104 | 114104 |

**sys_time (ms) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build | Tsuzuri build-object | Tsuzuri execute |
| --- | ---: | ---: | ---: | ---: |
| `process/examples/hello` | - | 60.000 | 60.000 | 0.000 |

**peak_rss (bytes) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build | Tsuzuri build-object | Tsuzuri execute |
| --- | ---: | ---: | ---: | ---: |
| `process/examples/hello` | - | 67534848 | 67567616 | 1736704 |

**phase_time (ms) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build | Tsuzuri build-object |
| --- | ---: | ---: | ---: |
| `process/examples/hello [load]` | - | 0.571 | 0.552 |
| `process/examples/hello [cache]` | - | 0.001 | 0.001 |
| `process/examples/hello [parse]` | - | 5.773 | 6.240 |
| `process/examples/hello [check]` | - | 60.441 | 59.537 |
| `process/examples/hello [specialize]` | - | 7.263 | 7.472 |
| `process/examples/hello [closures]` | - | 0.037 | 0.041 |
| `process/examples/hello [ownership]` | - | 0.229 | 0.234 |
| `process/examples/hello [emit]` | - | 3.524 | 3.418 |
| `process/examples/hello [tool.clang]` | - | 211.085 | 199.164 |
| `process/examples/hello [total]` | - | 306.742 | 303.012 |

**object_bytes (bytes) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build-object | Tsuzuri object |
| --- | ---: | ---: | ---: |
| `process/examples/hello` | - | 6768 | - |
| `size/hello` | - | - | 6768 |
| `size/io` | - | - | 67592 |
| `size/point` | - | - | 392 |
| `size/functional` | - | - | 7928 |
| `size/computations` | - | - | 336 |
| `size/control` | - | - | 336 |
| `size/currying` | - | - | 6728 |
| `size/polymorphism` | - | - | 336 |
| `size/tzroutines` | - | - | 156264 |

**cpu_time (ms) / wasm32 / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build-wasm |
| --- | ---: | ---: |
| `process/examples/hello` | - | 340.000 |

**user_time (ms) / wasm32 / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build-wasm |
| --- | ---: | ---: |
| `process/examples/hello` | - | 300.000 |

**sys_time (ms) / wasm32 / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build-wasm |
| --- | ---: | ---: |
| `process/examples/hello` | - | 40.000 |

**peak_rss (bytes) / wasm32 / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build-wasm |
| --- | ---: | ---: |
| `process/examples/hello` | - | 66928640 |

**phase_time (ms) / wasm32 / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build-wasm |
| --- | ---: | ---: |
| `process/examples/hello [load]` | - | 0.583 |
| `process/examples/hello [cache]` | - | 0.001 |
| `process/examples/hello [parse]` | - | 6.008 |
| `process/examples/hello [check]` | - | 60.060 |
| `process/examples/hello [specialize]` | - | 7.523 |
| `process/examples/hello [closures]` | - | 0.046 |
| `process/examples/hello [ownership]` | - | 0.238 |
| `process/examples/hello [emit]` | - | 3.120 |
| `process/examples/hello [tool.clang]` | - | 114.671 |
| `process/examples/hello [tool.wasm-ld]` | - | 41.432 |
| `process/examples/hello [total]` | - | 263.299 |

**text_bytes (bytes) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri | Tsuzuri nocache |
| --- | ---: | ---: | ---: |
| `size/hello` | - | 10544 | 10544 |
| `size/io` | - | 40336 | 40336 |
| `size/point` | - | 22428 | 22428 |
| `size/functional` | - | 15576 | 15576 |
| `size/computations` | - | 2032 | 2032 |
| `size/control` | - | 3688 | 3688 |
| `size/currying` | - | 10860 | 10860 |
| `size/polymorphism` | - | 1432 | 1432 |
| `size/tzroutines` | - | 59252 | 59252 |

**rodata_bytes (bytes) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri | Tsuzuri nocache |
| --- | ---: | ---: | ---: |
| `size/hello` | - | 344 | 344 |
| `size/io` | - | 1744 | 1744 |
| `size/point` | - | 9880 | 9880 |
| `size/functional` | - | 591 | 591 |
| `size/computations` | - | 288 | 288 |
| `size/control` | - | 351 | 351 |
| `size/currying` | - | 408 | 408 |
| `size/polymorphism` | - | 200 | 200 |
| `size/tzroutines` | - | 1162 | 1162 |

**text_bytes (bytes) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri | Tsuzuri nocache | Tsuzuri strip | C | Rust | Go |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `size/hello` | - | 3020 | 3020 | 3020 | 48 | 215420 | 632452 |
| `size/io` | - | 13008 | 13008 | 13008 | - | - | - |
| `size/point` | - | 10680 | 10680 | 10680 | - | - | - |
| `size/functional` | - | 4708 | 4708 | 4708 | - | - | - |
| `size/computations` | - | 316 | 316 | 316 | - | - | - |
| `size/control` | - | 1388 | 1388 | 1388 | - | - | - |
| `size/currying` | - | 3012 | 3012 | 3012 | - | - | - |
| `size/polymorphism` | - | 316 | 316 | 316 | - | - | - |
| `size/tzroutines` | - | 39872 | 39872 | 39872 | - | - | - |

**rodata_bytes (bytes) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri | Tsuzuri nocache | Tsuzuri strip | C | Rust | Go |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `size/hello` | - | 264 | 264 | 264 | 4 | 25315 | 0 |
| `size/io` | - | 330 | 330 | 330 | - | - | - |
| `size/point` | - | 10064 | 10064 | 10064 | - | - | - |
| `size/functional` | - | 415 | 415 | 415 | - | - | - |
| `size/computations` | - | 200 | 200 | 200 | - | - | - |
| `size/control` | - | 295 | 295 | 295 | - | - | - |
| `size/currying` | - | 264 | 264 | 264 | - | - | - |
| `size/polymorphism` | - | 200 | 200 | 200 | - | - | - |
| `size/tzroutines` | - | 1082 | 1082 | 1082 | - | - | - |

**executable_bytes (bytes) / native / Os / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri | Tsuzuri nocache |
| --- | ---: | ---: | ---: |
| `size/hello` | - | 50952 | 50952 |
| `size/io` | - | 69624 | 69624 |
| `size/point` | - | 50328 | 50328 |
| `size/functional` | - | 53176 | 53176 |
| `size/computations` | - | 33464 | 33464 |
| `size/control` | - | 51784 | 51784 |
| `size/currying` | - | 50904 | 50904 |
| `size/polymorphism` | - | 33464 | 33464 |
| `size/tzroutines` | - | 93976 | 93976 |

**text_bytes (bytes) / native / Os / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri | Tsuzuri nocache |
| --- | ---: | ---: | ---: |
| `size/hello` | - | 3444 | 3444 |
| `size/io` | - | 14120 | 14120 |
| `size/point` | - | 10520 | 10520 |
| `size/functional` | - | 5564 | 5564 |
| `size/computations` | - | 316 | 316 |
| `size/control` | - | 1404 | 1404 |
| `size/currying` | - | 3436 | 3436 |
| `size/polymorphism` | - | 316 | 316 |
| `size/tzroutines` | - | 30992 | 30992 |

**rodata_bytes (bytes) / native / Os / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri | Tsuzuri nocache |
| --- | ---: | ---: | ---: |
| `size/hello` | - | 336 | 336 |
| `size/io` | - | 586 | 586 |
| `size/point` | - | 10064 | 10064 |
| `size/functional` | - | 527 | 527 |
| `size/computations` | - | 200 | 200 |
| `size/control` | - | 295 | 295 |
| `size/currying` | - | 336 | 336 |
| `size/polymorphism` | - | 200 | 200 |
| `size/tzroutines` | - | 1178 | 1178 |

**executable_bytes (bytes) / native / Oz / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri | Tsuzuri nocache | Tsuzuri strip | C | Rust | Go |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `size/hello` | - | 51096 | 51096 | 50360 | 33432 | 434248 | 1587714 |
| `size/io` | - | 70824 | 70824 | 67896 | - | - | - |
| `size/point` | - | 50360 | 50360 | 50104 | - | - | - |
| `size/functional` | - | 53160 | 53160 | 51384 | - | - | - |
| `size/computations` | - | 33496 | 33496 | 33432 | - | - | - |
| `size/control` | - | 51624 | 51624 | 50984 | - | - | - |
| `size/currying` | - | 51048 | 51048 | 50312 | - | - | - |
| `size/polymorphism` | - | 33496 | 33496 | 33432 | - | - | - |
| `size/tzroutines` | - | 97544 | 97544 | 87176 | - | - | - |

**text_bytes (bytes) / native / Oz / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri | Tsuzuri nocache | Tsuzuri strip | C | Rust | Go |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `size/hello` | - | 3376 | 3376 | 3376 | 48 | 215452 | 632452 |
| `size/io` | - | 15008 | 15008 | 15008 | - | - | - |
| `size/point` | - | 9140 | 9140 | 9140 | - | - | - |
| `size/functional` | - | 5360 | 5360 | 5360 | - | - | - |
| `size/computations` | - | 304 | 304 | 304 | - | - | - |
| `size/control` | - | 1296 | 1296 | 1296 | - | - | - |
| `size/currying` | - | 3368 | 3368 | 3368 | - | - | - |
| `size/polymorphism` | - | 304 | 304 | 304 | - | - | - |
| `size/tzroutines` | - | 28228 | 28228 | 28228 | - | - | - |

**rodata_bytes (bytes) / native / Oz / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri | Tsuzuri nocache | Tsuzuri strip | C | Rust | Go |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `size/hello` | - | 336 | 336 | 336 | 4 | 25315 | 0 |
| `size/io` | - | 1658 | 1658 | 1658 | - | - | - |
| `size/point` | - | 10064 | 10064 | 10064 | - | - | - |
| `size/functional` | - | 527 | 527 | 527 | - | - | - |
| `size/computations` | - | 200 | 200 | 200 | - | - | - |
| `size/control` | - | 295 | 295 | 295 | - | - | - |
| `size/currying` | - | 336 | 336 | 336 | - | - | - |
| `size/polymorphism` | - | 200 | 200 | 200 | - | - | - |
| `size/tzroutines` | - | 1186 | 1186 | 1186 | - | - | - |

**object_bytes (bytes) / native / Oz / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri object |
| --- | ---: | ---: |
| `size/hello` | - | 7808 |
| `size/io` | - | 59248 |
| `size/point` | - | 392 |
| `size/functional` | - | 9592 |
| `size/computations` | - | 336 |
| `size/control` | - | 336 |
| `size/currying` | - | 7768 |
| `size/polymorphism` | - | 336 |
| `size/tzroutines` | - | 130648 |

**wasm_bytes (bytes) / wasm32 / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri | Tsuzuri nocache |
| --- | ---: | ---: | ---: |
| `size/hello` | - | 9220 | 9220 |
| `size/io` | - | 17339 | 17339 |
| `size/point` | - | 182 | 182 |
| `size/functional` | - | 13473 | 13473 |
| `size/currying` | - | 9472 | 9472 |

**wasm_code_bytes (bytes) / wasm32 / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri | Tsuzuri nocache |
| --- | ---: | ---: | ---: |
| `size/hello` | - | 8585 | 8585 |
| `size/io` | - | 16759 | 16759 |
| `size/point` | - | 115 | 115 |
| `size/functional` | - | 12668 | 12668 |
| `size/currying` | - | 8836 | 8836 |

**wasm_data_bytes (bytes) / wasm32 / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri | Tsuzuri nocache |
| --- | ---: | ---: | ---: |
| `size/hello` | - | 268 | 268 |
| `size/io` | - | 156 | 156 |
| `size/point` | - | 0 | 0 |
| `size/functional` | - | 348 | 348 |
| `size/currying` | - | 300 | 300 |

**wasm_code_bytes (bytes) / wasm32 / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri | Tsuzuri nocache |
| --- | ---: | ---: | ---: |
| `size/hello` | - | 6782 | 6782 |
| `size/io` | - | 13329 | 13329 |
| `size/point` | - | 16 | 16 |
| `size/functional` | - | 9200 | 9200 |
| `size/currying` | - | 6764 | 6764 |

**wasm_data_bytes (bytes) / wasm32 / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri | Tsuzuri nocache |
| --- | ---: | ---: | ---: |
| `size/hello` | - | 250 | 250 |
| `size/io` | - | 81 | 81 |
| `size/point` | - | 0 | 0 |
| `size/functional` | - | 298 | 298 |
| `size/currying` | - | 250 | 250 |

**wasm_bytes (bytes) / wasm32 / Os / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri | Tsuzuri nocache |
| --- | ---: | ---: | ---: |
| `size/hello` | - | 4716 | 4716 |
| `size/io` | - | 7946 | 7946 |
| `size/point` | - | 74 | 74 |
| `size/functional` | - | 6182 | 6182 |
| `size/currying` | - | 4677 | 4677 |

**wasm_code_bytes (bytes) / wasm32 / Os / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri | Tsuzuri nocache |
| --- | ---: | ---: | ---: |
| `size/hello` | - | 4225 | 4225 |
| `size/io` | - | 7534 | 7534 |
| `size/point` | - | 16 | 16 |
| `size/functional` | - | 5590 | 5590 |
| `size/currying` | - | 4203 | 4203 |

**wasm_data_bytes (bytes) / wasm32 / Os / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri | Tsuzuri nocache |
| --- | ---: | ---: | ---: |
| `size/hello` | - | 250 | 250 |
| `size/io` | - | 113 | 113 |
| `size/point` | - | 0 | 0 |
| `size/functional` | - | 298 | 298 |
| `size/currying` | - | 250 | 250 |

**wasm_bytes (bytes) / wasm32 / Oz / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri | Tsuzuri nocache |
| --- | ---: | ---: | ---: |
| `size/hello` | - | 4407 | 4407 |
| `size/io` | - | 7160 | 7160 |
| `size/point` | - | 74 | 74 |
| `size/functional` | - | 5686 | 5686 |
| `size/currying` | - | 4376 | 4376 |

**wasm_code_bytes (bytes) / wasm32 / Oz / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri | Tsuzuri nocache |
| --- | ---: | ---: | ---: |
| `size/hello` | - | 3891 | 3891 |
| `size/io` | - | 6713 | 6713 |
| `size/point` | - | 16 | 16 |
| `size/functional` | - | 5051 | 5051 |
| `size/currying` | - | 3877 | 3877 |

**wasm_data_bytes (bytes) / wasm32 / Oz / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri | Tsuzuri nocache |
| --- | ---: | ---: | ---: |
| `size/hello` | - | 250 | 250 |
| `size/io` | - | 135 | 135 |
| `size/point` | - | 0 | 0 |
| `size/functional` | - | 298 | 298 |
| `size/currying` | - | 250 | 250 |

**run `v2026-12-clean-apps`** / 2026-12-11T13:26:36.644Z / commit `8118df0d6f11`

- CPU: Apple M1 Max / arm64 / 10 cores / darwin 27.2.1
- Clang: Apple clang version 21.0.0 (clang-2100.4.1.1) / rustc: rustc 1.98.1 (48a229cea 2026-09-01) (Homebrew) / Node: v24.21.0
- Tsuzuri SHA-256: `1f8078aeb188d231da3cecdb2cd7453e62cdd84ff8bd77282bae9a07df9f7a60`

**wall_time (ms) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri | C | C++ | Rust | Zig | Go |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `apps/tokenize` | 200000 | 12.398 | 12.072 | 3.797 | 11.535 | 15.538 | 9.194 |
| `apps/format_join` | 100000 | 10.740 | 17.077 | 6.274 | 9.346 | 22.244 | 9.249 |
| `apps/csv_aggregate` | 100000 | 20.750 | 32.758 | 9.689 | 19.878 | 33.986 | 15.819 |
| `apps/map_count` | 200000 | 12.742 | 5.070 | 4.906 | 3.619 | 7.914 | 11.460 |
| `apps/record_sort` | 200000 | 10.768 | 3.896 | 3.611 | 5.539 | 8.615 | 6.053 |
| `apps/tree_transform` | 256 | 20.641 | 19.044 | 26.975 | 19.875 | 19.817 | 12.000 |
| `apps/binary_trees` | 2000 | 26.071 | 40.311 | 56.858 | 43.739 | 41.056 | 21.699 |
| `apps/closure_pipeline` | 1000000 | 2.953 | 2.421 | 3.159 | 2.434 | 8.150 | 2.978 |
| `apps/graph_bfs` | 100000 | 3.986 | 3.864 | 3.852 | 3.966 | 8.470 | 4.782 |
| `apps/spectral_norm` | 500 | 9.486 | 9.120 | 9.133 | 9.213 | 10.071 | 9.478 |

**cpu_time (ms) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri | C | C++ | Rust | Zig | Go |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `apps/tokenize` | 200000 | 12.328 | 11.998 | 3.769 | 11.461 | 15.386 | 11.300 |
| `apps/format_join` | 100000 | 10.685 | 17.014 | 6.253 | 9.315 | 22.197 | 11.495 |
| `apps/csv_aggregate` | 100000 | 20.670 | 32.673 | 9.661 | 19.771 | 33.905 | 18.645 |
| `apps/map_count` | 200000 | 12.630 | 5.050 | 4.897 | 3.608 | 7.883 | 11.523 |
| `apps/record_sort` | 200000 | 10.702 | 3.889 | 3.600 | 5.522 | 8.587 | 6.338 |
| `apps/tree_transform` | 256 | 20.592 | 18.968 | 26.864 | 19.770 | 19.732 | 15.709 |
| `apps/binary_trees` | 2000 | 25.965 | 40.238 | 56.695 | 43.556 | 40.905 | 25.630 |
| `apps/closure_pipeline` | 1000000 | 2.928 | 2.414 | 3.145 | 2.424 | 8.108 | 3.284 |
| `apps/graph_bfs` | 100000 | 3.969 | 3.865 | 3.839 | 3.923 | 8.428 | 5.190 |
| `apps/spectral_norm` | 500 | 9.457 | 9.097 | 9.096 | 9.178 | 10.042 | 9.521 |

**peak_rss (bytes) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri | C | C++ | Rust | Zig | Go |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `apps/tokenize` | 200000 | 17104896 | 12648448 | 12582912 | 20824064 | 15958016 | 14237696 |
| `apps/format_join` | 100000 | 18792448 | 11894784 | 8667136 | 16957440 | 29802496 | 13582336 |
| `apps/csv_aggregate` | 100000 | 9977856 | 7536640 | 7487488 | 12566528 | 9256960 | 14155776 |
| `apps/map_count` | 200000 | 1835008 | 1802240 | 1802240 | 1900544 | 1884160 | 4325376 |
| `apps/record_sort` | 200000 | 11436032 | 11436032 | 11452416 | 11517952 | 11501568 | 14680064 |
| `apps/tree_transform` | 256 | 2048000 | 1916928 | 1900544 | 1982464 | 1916928 | 10485760 |
| `apps/binary_trees` | 2000 | 1933312 | 1851392 | 1884160 | 1933312 | 1900544 | 11059200 |
| `apps/closure_pipeline` | 1000000 | 17809408 | 17809408 | 17825792 | 17907712 | 17858560 | 21282816 |
| `apps/graph_bfs` | 100000 | 15417344 | 15400960 | 15417344 | 15482880 | 15499264 | 18939904 |
| `apps/spectral_norm` | 500 | 1802240 | 1769472 | 1802240 | 1900544 | 1818624 | 4489216 |

**alloc_calls (count) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri |
| --- | ---: | ---: |
| `apps/tokenize` | 200000 | 400003 |
| `apps/format_join` | 100000 | 200003 |
| `apps/csv_aggregate` | 100000 | 700005 |
| `apps/map_count` | 200000 | 20 |
| `apps/record_sort` | 200000 | 3 |
| `apps/tree_transform` | 256 | 792564 |
| `apps/binary_trees` | 2000 | 1018000 |
| `apps/closure_pipeline` | 1000000 | 6 |
| `apps/graph_bfs` | 100000 | 7 |
| `apps/spectral_norm` | 500 | 41 |

**alloc_bytes (bytes) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri |
| --- | ---: | ---: |
| `apps/tokenize` | 200000 | 12500022 |
| `apps/format_join` | 100000 | 15038726 |
| `apps/csv_aggregate` | 100000 | 13405744 |
| `apps/map_count` | 200000 | 45056 |
| `apps/record_sort` | 200000 | 9600000 |
| `apps/tree_transform` | 256 | 38043072 |
| `apps/binary_trees` | 2000 | 48864000 |
| `apps/closure_pipeline` | 1000000 | 16000064 |
| `apps/graph_bfs` | 100000 | 13600008 |
| `apps/spectral_norm` | 500 | 164000 |

**run `v2026-12-clean-compiler`** / 2026-12-11T13:28:30.609Z / commit `8118df0d6f11`

- CPU: Apple M1 Max / arm64 / 10 cores / darwin 27.2.1
- Clang: Apple clang version 21.0.0 (clang-2100.4.1.1) / rustc: rustc 1.98.1 (48a229cea 2026-09-01) (Homebrew) / Node: v24.21.0
- Tsuzuri SHA-256: `1f8078aeb188d231da3cecdb2cd7453e62cdd84ff8bd77282bae9a07df9f7a60`

**wall_time (ms) / native / none / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri check |
| --- | ---: | ---: |
| `frontend/hello` | - | 114.594 |
| `frontend/synthetic-200` | 200 | 469.824 |
| `frontend/synthetic-1000` | 1000 | 2094.972 |

**cpu_time (ms) / native / none / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri check |
| --- | ---: | ---: |
| `frontend/hello` | - | 210.000 |
| `frontend/synthetic-200` | 200 | 960.000 |
| `frontend/synthetic-1000` | 1000 | 4540.000 |

**user_time (ms) / native / none / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri check |
| --- | ---: | ---: |
| `frontend/hello` | - | 200.000 |
| `frontend/synthetic-200` | 200 | 880.000 |
| `frontend/synthetic-1000` | 1000 | 4210.000 |

**sys_time (ms) / native / none / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri check |
| --- | ---: | ---: |
| `frontend/hello` | - | 10.000 |
| `frontend/synthetic-200` | 200 | 80.000 |
| `frontend/synthetic-1000` | 1000 | 350.000 |

**peak_rss (bytes) / native / none / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri check |
| --- | ---: | ---: |
| `frontend/hello` | - | 66519040 |
| `frontend/synthetic-200` | 200 | 218185728 |
| `frontend/synthetic-1000` | 1000 | 805224448 |

**phase_time (ms) / native / none / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri check |
| --- | ---: | ---: |
| `frontend/hello [load]` | - | 0.557 |
| `frontend/hello [cache]` | - | 0.020 |
| `frontend/hello [parse]` | - | 6.346 |
| `frontend/hello [check]` | - | 63.710 |
| `frontend/hello [specialize]` | - | 5.090 |
| `frontend/hello [closures]` | - | 0.037 |
| `frontend/hello [ownership]` | - | 0.224 |
| `frontend/hello [total]` | - | 77.461 |
| `frontend/synthetic-200 [load]` | 200 | 6.349 |
| `frontend/synthetic-200 [cache]` | 200 | 0.054 |
| `frontend/synthetic-200 [parse]` | 200 | 16.962 |
| `frontend/synthetic-200 [check]` | 200 | 276.498 |
| `frontend/synthetic-200 [specialize]` | 200 | 32.249 |
| `frontend/synthetic-200 [closures]` | 200 | 9.247 |
| `frontend/synthetic-200 [ownership]` | 200 | 59.436 |
| `frontend/synthetic-200 [total]` | 200 | 435.609 |
| `frontend/synthetic-1000 [load]` | 1000 | 92.925 |
| `frontend/synthetic-1000 [cache]` | 1000 | 0.052 |
| `frontend/synthetic-1000 [parse]` | 1000 | 60.680 |
| `frontend/synthetic-1000 [check]` | 1000 | 1152.514 |
| `frontend/synthetic-1000 [specialize]` | 1000 | 254.475 |
| `frontend/synthetic-1000 [closures]` | 1000 | 47.119 |
| `frontend/synthetic-1000 [ownership]` | 1000 | 295.125 |
| `frontend/synthetic-1000 [total]` | 1000 | 2057.394 |

**wall_time (ms) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri emit-llvm |
| --- | ---: | ---: |
| `frontend/hello` | - | 133.251 |
| `frontend/synthetic-200` | 200 | 711.679 |
| `frontend/synthetic-1000` | 1000 | 4337.743 |

**cpu_time (ms) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri emit-llvm |
| --- | ---: | ---: |
| `frontend/hello` | - | 220.000 |
| `frontend/synthetic-200` | 200 | 1360.000 |
| `frontend/synthetic-1000` | 1000 | 7080.000 |

**user_time (ms) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri emit-llvm |
| --- | ---: | ---: |
| `frontend/hello` | - | 210.000 |
| `frontend/synthetic-200` | 200 | 1260.000 |
| `frontend/synthetic-1000` | 1000 | 6610.000 |

**sys_time (ms) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri emit-llvm |
| --- | ---: | ---: |
| `frontend/hello` | - | 10.000 |
| `frontend/synthetic-200` | 200 | 100.000 |
| `frontend/synthetic-1000` | 1000 | 460.000 |

**peak_rss (bytes) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri emit-llvm |
| --- | ---: | ---: |
| `frontend/hello` | - | 66830336 |
| `frontend/synthetic-200` | 200 | 219234304 |
| `frontend/synthetic-1000` | 1000 | 806780928 |

**phase_time (ms) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri emit-llvm |
| --- | ---: | ---: |
| `frontend/hello [load]` | - | 0.524 |
| `frontend/hello [cache]` | - | 0.001 |
| `frontend/hello [parse]` | - | 6.180 |
| `frontend/hello [check]` | - | 62.924 |
| `frontend/hello [specialize]` | - | 7.822 |
| `frontend/hello [closures]` | - | 0.045 |
| `frontend/hello [ownership]` | - | 0.235 |
| `frontend/hello [emit]` | - | 3.136 |
| `frontend/hello [total]` | - | 97.990 |
| `frontend/synthetic-200 [load]` | 200 | 6.625 |
| `frontend/synthetic-200 [cache]` | 200 | 0.001 |
| `frontend/synthetic-200 [parse]` | 200 | 16.262 |
| `frontend/synthetic-200 [check]` | 200 | 275.682 |
| `frontend/synthetic-200 [specialize]` | 200 | 37.445 |
| `frontend/synthetic-200 [closures]` | 200 | 9.280 |
| `frontend/synthetic-200 [ownership]` | 200 | 57.637 |
| `frontend/synthetic-200 [emit]` | 200 | 181.128 |
| `frontend/synthetic-200 [total]` | 200 | 674.111 |
| `frontend/synthetic-1000 [load]` | 1000 | 94.638 |
| `frontend/synthetic-1000 [cache]` | 1000 | 0.001 |
| `frontend/synthetic-1000 [parse]` | 1000 | 62.986 |
| `frontend/synthetic-1000 [check]` | 1000 | 1141.269 |
| `frontend/synthetic-1000 [specialize]` | 1000 | 253.674 |
| `frontend/synthetic-1000 [closures]` | 1000 | 47.968 |
| `frontend/synthetic-1000 [ownership]` | 1000 | 290.920 |
| `frontend/synthetic-1000 [emit]` | 1000 | 1913.839 |
| `frontend/synthetic-1000 [total]` | 1000 | 4303.594 |

**run `v2026-12-clean-packages`** / 2026-12-11T13:29:55.760Z / commit `8118df0d6f11`

- CPU: Apple M1 Max / arm64 / 10 cores / darwin 27.2.1
- Clang: Apple clang version 21.0.0 (clang-2100.4.1.1) / rustc: rustc 1.98.1 (48a229cea 2026-09-01) (Homebrew) / Node: v24.21.0
- Tsuzuri SHA-256: `1f8078aeb188d231da3cecdb2cd7453e62cdd84ff8bd77282bae9a07df9f7a60`

**wall_time (ms) / native / none / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri check | Tsuzuri check-no-kg | Tsuzuri check-uncached |
| --- | ---: | ---: | ---: | ---: |
| `packages/sdk-500-used-3` | 500 | 2444.475 | 219.452 | 1048.477 |

**cpu_time (ms) / native / none / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri check | Tsuzuri check-no-kg | Tsuzuri check-uncached |
| --- | ---: | ---: | ---: | ---: |
| `packages/sdk-500-used-3` | 500 | 4420.000 | 390.000 | 2090.000 |

**user_time (ms) / native / none / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri check | Tsuzuri check-no-kg | Tsuzuri check-uncached |
| --- | ---: | ---: | ---: | ---: |
| `packages/sdk-500-used-3` | 500 | 950.000 | 320.000 | 1930.000 |

**sys_time (ms) / native / none / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri check | Tsuzuri check-no-kg | Tsuzuri check-uncached |
| --- | ---: | ---: | ---: | ---: |
| `packages/sdk-500-used-3` | 500 | 3480.000 | 70.000 | 160.000 |

**peak_rss (bytes) / native / none / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri check | Tsuzuri check-no-kg | Tsuzuri check-uncached |
| --- | ---: | ---: | ---: | ---: |
| `packages/sdk-500-used-3` | 500 | 400932864 | 101597184 | 430473216 |

**phase_time (ms) / native / none / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri check | Tsuzuri check-no-kg | Tsuzuri check-uncached |
| --- | ---: | ---: | ---: | ---: |
| `packages/sdk-500-used-3 [load]` | 500 | 50.555 | 43.861 | 61.228 |
| `packages/sdk-500-used-3 [cache]` | 500 | 27.866 | 21.192 | 0.104 |
| `packages/sdk-500-used-3 [summary-plan]` | 500 | 158.327 | 36.281 | - |
| `packages/sdk-500-used-3 [check]` | 500 | 94.329 | 82.240 | 605.864 |
| `packages/sdk-500-used-3 [kg-capture]` | 500 | 20.527 | - | - |
| `packages/sdk-500-used-3 [specialize]` | 500 | 8.976 | 6.600 | 93.120 |
| `packages/sdk-500-used-3 [closures]` | 500 | 0.143 | 0.143 | 23.595 |
| `packages/sdk-500-used-3 [ownership]` | 500 | 1.227 | 1.218 | 143.085 |
| `packages/sdk-500-used-3 [kg-model]` | 500 | 10.984 | - | - |
| `packages/sdk-500-used-3 [kg-write]` | 500 | 1.740 | - | - |
| `packages/sdk-500-used-3 [kg-facts]` | 500 | 1.739 | - | - |
| `packages/sdk-500-used-3 [kg-brief]` | 500 | 248.927 | - | - |
| `packages/sdk-500-used-3 [kg-views]` | 500 | 39.077 | - | - |
| `packages/sdk-500-used-3 [kg-publish]` | 500 | 1491.650 | - | - |
| `packages/sdk-500-used-3 [total]` | 500 | 2392.510 | 198.806 | 1008.864 |
| `packages/sdk-500-used-3 [parse]` | 500 | - | - | 35.475 |

**wall_time (ms) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build-o0 |
| --- | ---: | ---: |
| `packages/sdk-500-used-3` | 500 | 2915.989 |

**cpu_time (ms) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build-o0 |
| --- | ---: | ---: |
| `packages/sdk-500-used-3` | 500 | 4600.000 |

**user_time (ms) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build-o0 |
| --- | ---: | ---: |
| `packages/sdk-500-used-3` | 500 | 1080.000 |

**sys_time (ms) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build-o0 |
| --- | ---: | ---: |
| `packages/sdk-500-used-3` | 500 | 3510.000 |

**peak_rss (bytes) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build-o0 |
| --- | ---: | ---: |
| `packages/sdk-500-used-3` | 500 | 401096704 |

**phase_time (ms) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build-o0 |
| --- | ---: | ---: |
| `packages/sdk-500-used-3 [load]` | 500 | 62.515 |
| `packages/sdk-500-used-3 [cache]` | 500 | 66.999 |
| `packages/sdk-500-used-3 [summary-plan]` | 500 | 161.765 |
| `packages/sdk-500-used-3 [check]` | 500 | 97.637 |
| `packages/sdk-500-used-3 [kg-capture]` | 500 | 20.906 |
| `packages/sdk-500-used-3 [specialize]` | 500 | 8.971 |
| `packages/sdk-500-used-3 [closures]` | 500 | 0.143 |
| `packages/sdk-500-used-3 [ownership]` | 500 | 1.226 |
| `packages/sdk-500-used-3 [kg-model]` | 500 | 11.462 |
| `packages/sdk-500-used-3 [kg-write]` | 500 | 2.061 |
| `packages/sdk-500-used-3 [kg-facts]` | 500 | 1.866 |
| `packages/sdk-500-used-3 [kg-brief]` | 500 | 247.593 |
| `packages/sdk-500-used-3 [kg-views]` | 500 | 40.432 |
| `packages/sdk-500-used-3 [kg-publish]` | 500 | 1510.783 |
| `packages/sdk-500-used-3 [emit]` | 500 | 7.883 |
| `packages/sdk-500-used-3 [tool.clang]` | 500 | 122.218 |
| `packages/sdk-500-used-3 [total]` | 500 | 2887.741 |

**wall_time (ms) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build-o3 |
| --- | ---: | ---: |
| `packages/sdk-500-used-3` | 500 | 3206.157 |

**cpu_time (ms) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build-o3 |
| --- | ---: | ---: |
| `packages/sdk-500-used-3` | 500 | 4800.000 |

**user_time (ms) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build-o3 |
| --- | ---: | ---: |
| `packages/sdk-500-used-3` | 500 | 1320.000 |

**sys_time (ms) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build-o3 |
| --- | ---: | ---: |
| `packages/sdk-500-used-3` | 500 | 3480.000 |

**peak_rss (bytes) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build-o3 |
| --- | ---: | ---: |
| `packages/sdk-500-used-3` | 500 | 399523840 |

**phase_time (ms) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build-o3 |
| --- | ---: | ---: |
| `packages/sdk-500-used-3 [load]` | 500 | 57.168 |
| `packages/sdk-500-used-3 [cache]` | 500 | 90.192 |
| `packages/sdk-500-used-3 [summary-plan]` | 500 | 157.081 |
| `packages/sdk-500-used-3 [check]` | 500 | 97.551 |
| `packages/sdk-500-used-3 [kg-capture]` | 500 | 20.747 |
| `packages/sdk-500-used-3 [specialize]` | 500 | 9.190 |
| `packages/sdk-500-used-3 [closures]` | 500 | 0.146 |
| `packages/sdk-500-used-3 [ownership]` | 500 | 1.247 |
| `packages/sdk-500-used-3 [kg-model]` | 500 | 11.229 |
| `packages/sdk-500-used-3 [kg-write]` | 500 | 1.729 |
| `packages/sdk-500-used-3 [kg-facts]` | 500 | 1.783 |
| `packages/sdk-500-used-3 [kg-brief]` | 500 | 254.001 |
| `packages/sdk-500-used-3 [kg-views]` | 500 | 41.322 |
| `packages/sdk-500-used-3 [kg-publish]` | 500 | 1515.830 |
| `packages/sdk-500-used-3 [emit]` | 500 | 9.884 |
| `packages/sdk-500-used-3 [tool.clang]` | 500 | 361.645 |
| `packages/sdk-500-used-3 [total]` | 500 | 3171.682 |
<!-- /generated:perf-metrics -->
