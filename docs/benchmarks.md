# 性能測定

最新スナップショットの一覧ダッシュボードは [../benchmarks/results.md](../benchmarks/results.md)（グラフィカル比較版: [../benchmarks/results.html](../benchmarks/results.html)）、AI エージェント向けのコンテキスト入力量およびラウンドトリップ数の計測は [ai-cost.md](ai-cost.md) に記録します。

**C / C++ / Rust / Zig と同等以上の実行性能、省メモリ性、および高速なビルド応答の達成は Tsuzuri の主要な設計目標ですが、単一のベンチマーク結果があらゆるワークロードやハードウェアにおける一般的な優位性を保証するものではありません。**
LLVM バックエンドの採用自体が自動的に高速性を保証するわけではなく、生成される LLVM IR の構造、不要なディープコピーやアロケーションの有無、境界検査およびプリエンプション検査の配置、SIMD 自動ベクトル化の成立条件、WebAssembly エンジンの特性、ならびにホスト ABI 境界の呼び出し粒度に強く依存します。

対応プラットフォームは `darwin-arm64`、`linux-x64`、`linux-arm64`、`win32-x64`、`win32-arm64` の 5 ホストおよび WebAssembly ターゲット（`wasm32` / `wasm64`）です（[対応プラットフォーム](https://github.com/tatsuya-midorikawa/Tsuzuri-Reference/blob/main/docs/compiler/platforms.md)）。
本ドキュメントの数値は `tsuzuri 2026.12.10` 時点において基準構成を一括リセットしたうえで再実測した記録です。共有 CI ランナーには恣意的な速度合否閾値を設定せず、等価性検証・境界条件テスト・決定論的出力検証のみを実行します。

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

## ベンチマーク サマリー

<!-- generated:benchmark-summary -->
**処理時間は小さいほど高速です。** 太字は各行の表示値で最速の実装です。同じ表示値は同率扱いです。僅差は一般的な優位性を示しません。

**Tsuzuri 相対性能は大きいほど良好です。** 最速を `1.00000` とし、最速の処理時間を Tsuzuri の処理時間で割ります。`0.50000` は最速の半分の性能（処理時間は2倍）、`0.80000` は最速の80%の性能です。小数第5位に丸めるため、ごく僅かな差は `1.00000` になります。比較できない行は `-` です。

- 最終測定: `2026-12-11T00:23:15.212Z`
- CPU: Apple M1 Max / arm64 / generic
- Tsuzuri: `0afe9a31a5c2aedf52a25377628e2c194f4790d8446f82840771249046885186`
- C#: .NET 10.0.2 / JavaScript: v24.21.0

**38種目 / generic / scale 0.1 / 3回の中央値**

| 種目 | 仕事量 | Tsuzuri (ms) | C (ms) | C++ (ms) | Rust (ms) | C# (ms) | JavaScript (ms) | 観測最速 | Tsuzuri 相対性能 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- | ---: |
| `control/while_mix` | 800000 | **1.315500** | 1.326100 | 1.328500 | 1.329219 | 1.585131 | 39.765250 | Tsuzuri | 1.00000 |
| `control/for_mix` | 800000 | 1.339719 | 1.340417 | **1.329393** | 2.118650 | 1.577519 | 39.063083 | C++ | 0.99229 |
| `control/tail_mix` | 800000 | 1.337321 | 1.345633 | 1.340969 | **1.332688** | 1.594623 | 39.379250 | Rust | 0.99654 |
| `control/tail_if_mix` | 800000 | 1.329344 | 1.327781 | **1.324500** | 1.331719 | 1.594315 | 38.724292 | C++ | 0.99636 |
| `control/tail_builtin_mix` | 800000 | **1.316179** | 1.327367 | 1.317844 | 1.331406 | 1.607308 | 39.095021 | Tsuzuri | 1.00000 |
| `control/match_dispatch` | 800000 | **0.263454** | 0.427372 | 0.428074 | 0.263870 | 1.552888 | 48.360709 | Tsuzuri | 1.00000 |
| `control/array_sum` | 400000 | 0.176185 | 0.175691 | **0.174526** | 0.176220 | 0.609851 | 14.699167 | C++ | 0.99058 |
| `control/array_index_sum` | 400000 | **0.174729** | 0.176277 | 0.176375 | 0.176765 | 0.619421 | 14.845104 | Tsuzuri | 1.00000 |
| `control/array_copy` | 200000 | **0.138546** | 0.142146 | 0.138755 | 0.139459 | 0.429440 | 12.150594 | Tsuzuri | 1.00000 |
| `control/list_sum` | 10000 | **0.004505** | 0.190910 | 0.190458 | 0.189332 | 0.251770 | 0.585597 | Tsuzuri | 1.00000 |
| `control/closure_capture` | 100000 | 0.197495 | 0.197536 | 0.198728 | **0.196923** | 0.201657 | 5.196672 | Rust | 0.99710 |
| `control/closure_churn` | 100000 | 0.662629 | 0.663129 | **0.660310** | 0.938238 | 2.447683 | 12.490667 | C++ | 0.99650 |
| `control/record_pipeline` | 800000 | 1.320781 | 1.327375 | 1.317344 | **1.316156** | 1.580607 | 38.009499 | Rust | 0.99650 |
| `control/integer128_mix` | 200000 | **0.534111** | 0.535846 | 0.535514 | 0.565595 | 0.735047 | 12.738239 | Tsuzuri | 1.00000 |
| `control/float32_mix` | 400000 | **0.928025** | 0.939286 | 0.929545 | 0.936700 | 0.934191 | 2.507521 | Tsuzuri | 1.00000 |
| `control/float64_mix` | 400000 | 0.922795 | 0.922238 | **0.921932** | 0.924929 | 0.924990 | 3.951990 | C++ | 0.99906 |
| `cpp/integer_mix` | 2000000 | 3.365789 | - | 3.321973 | 3.346051 | **3.289586** | 67.936916 | C# | 0.97736 |
| `cpp/mandelbrot` | 243 x 243 | **13.860125** | - | 13.890948 | 14.042167 | 16.102000 | 14.716958 | Tsuzuri | 1.00000 |
| `cpp/array_sum` | 800000 | **0.354174** | - | 0.357552 | 0.358856 | 1.224611 | 28.817292 | Tsuzuri | 1.00000 |
| `cpp/utf16_scan` | 26215 | **0.007244** | - | 0.007636 | 0.008295 | 0.032579 | 0.068905 | Tsuzuri | 1.00000 |
| `cpp/utf16_compare` | 26215 | 0.013082 | - | 0.042473 | 0.020692 | 0.021685 | **0.009341** | JavaScript | 0.71403 |
| `cpp/utf16_validate` | 26215 | **0.035251** | - | 0.054750 | 0.112231 | 0.084300 | 0.367712 | Tsuzuri | 1.00000 |
| `cpp/utf8_roundtrip` | 26215 | **0.069515** | - | 0.092112 | 0.106923 | 0.116261 | 0.423179 | Tsuzuri | 1.00000 |
| `cpp/format_parse` | 5000 | 0.382877 | - | 0.336126 | 1.195913 | **0.281987** | 0.741672 | C# | 0.73650 |
| `cpp/math_intrinsics` | 50000 | **0.517871** | - | 0.520140 | 0.520268 | 0.526957 | 0.525762 | Tsuzuri | 1.00000 |
| `cpp/task_sequence` | 50000 | 0.081499 | - | **0.081310** | 0.081330 | 0.696778 | 1.904165 | C++ | 0.99768 |
| `cpp/task_sequential` | 50000 | **1.310146** | - | 1.313257 | 1.313100 | 1.318666 | 27.644958 | Tsuzuri | 1.00000 |
| `cpp/task_parallel` | 50000 | **0.294307** | - | 0.336343 | 0.348173 | 0.342993 | 57.817833 | Tsuzuri | 1.00000 |
| `computations/bind` | 200000 | 0.331291 | - | 0.331244 | 0.397039 | **0.329445** | 10.010875 | C# | 0.99443 |
| `computations/checked` | 200000 | 0.533004 | - | **0.527544** | 0.538283 | 0.845448 | 15.088104 | C++ | 0.98976 |
| `computations/delayed` | 50000 | 0.134127 | - | **0.132369** | 0.153803 | 0.188282 | 7.903493 | C++ | 0.98689 |
| `computations/array_for` | 820 | 0.000630 | - | 0.000633 | **0.000614** | 0.001245 | 0.080248 | Rust | 0.97460 |
| `computations/array_bind` | 820 | 0.000630 | - | 0.000630 | **0.000618** | 0.001247 | 0.080083 | Rust | 0.98095 |
| `computations/owned_capture` | 820 | 0.002731 | - | **0.002715** | 0.002780 | 0.003183 | 0.067567 | C++ | 0.99414 |
| `computations/std_option` | 200000 | **0.457847** | - | 0.457856 | 0.460870 | 0.564838 | 14.860875 | Tsuzuri | 1.00000 |
| `computations/std_result` | 200000 | 0.534976 | - | **0.523821** | 0.539963 | 0.784504 | 16.285823 | C++ | 0.97915 |
| `computations/std_option_owned` | 820 | 0.018265 | - | 0.034422 | **0.001904** | 0.018626 | 0.061662 | Rust | 0.10424 |
| `computations/std_option_length` | 200000 | 0.400478 | - | **0.392754** | 0.467846 | 0.594156 | 14.780396 | C++ | 0.98071 |

`-` は未測定です。すべて wall time（ms/呼び出し）で、起動時間は含みません。C#/JavaScript は別プロセス、管理メモリの回収条件は言語ごとに異なります。詳細な比較条件は後述します。
<!-- /generated:benchmark-summary -->

### 横断サマリーの分析（v2026.12.10）

上記 38 種目（`control` 16 種目・`cpp` 12 種目・`computations` 10 種目、`generic` `-O3`、`scale 0.1`、独立 3 トライアル × 各 12〜15 サンプルの中央値）における Tsuzuri の到達水準は以下のとおりです。

- **観測最速（相対性能 `1.00000`）**: **38 種目中 17 種目**（`while_mix`、`tail_builtin_mix`、`match_dispatch`、`array_index_sum`、`array_copy`、`list_sum`、`integer128_mix`、`float32_mix`、`mandelbrot`、`cpp/array_sum`、`utf16_scan`、`utf16_validate`、`utf8_roundtrip`、`math_intrinsics`、`task_sequential`、`task_parallel`、`computations/std_option`）。
- **相対性能 `0.990` 以上**: **38 種目中 29 種目**（C / C++ / Rust の最適化コードと誤差範囲で同等の機械語へ到達）。
- **相対性能 `0.974` 以上**: **38 種目中 35 種目**。
- **主な改善領域**:
  - **UTF-16 / UTF-8 SIMD ファストパス（PR05・PR30）**: `cpp/utf8_roundtrip`（0.070 ms）は C++（0.092 ms）の **1.33 倍高速**、Rust（0.107 ms）の **1.54 倍高速**。`cpp/utf16_validate`（0.035 ms）も C++（0.055 ms）の **1.55 倍高速**、Rust（0.112 ms）の **3.18 倍高速**。
  - **チャンク連続連結リスト（PM04）**: `control/list_sum`（0.0045 ms）は要素単位ノード確保を行う C / C++ / Rust（0.189〜0.191 ms）に対し約 **42 倍高速**（データ構造表現の差異によるものであり、連続配列同士の比較は `array_sum` を参照）。
  - **ゼロコスト抽象化（PR03）と `tzroutine` スケジューラ（TZ12）**: `computations/std_option` が C++ / Rust と完全同速（0.458 ms）に到達し、`Routine.scope` を用いる `cpp/task_parallel`（0.294 ms）も全言語中で最速を記録。
- **相対性能 `0.974` 未満の 3 種目と構造的要因**:
  1. `cpp/format_parse`（相対性能 `0.73650`、Tsuzuri 0.383 ms / C# 0.282 ms / C++ 0.336 ms / Rust 1.196 ms）: Tsuzuri は反復ごとに UTF-16 `string` をヒープへ確保・解放（`malloc` / `free`）するのに対し、C++ はスタック上の `std::array<char, 32>` と SSO 文字列、C# は世代別 GC の Gen0 バンプアロケーションを使用します（ヒープ UTF-16 往復を行う Rust よりは 3.12 倍高速）。
  2. `cpp/utf16_compare`（相対性能 `0.71403`、Tsuzuri 0.0131 ms / JavaScript 0.0093 ms / Rust 0.0207 ms / C++ 0.0425 ms）: C++ の **3.25 倍**、Rust の **1.58 倍**、C# の **1.66 倍高速**ですが、JavaScript（V8）は文字列連結 `text + "a"` を遅延ロープ構造（`ConsString`）および 1-byte Latin-1 表現で保持し 52 KB バッファの実体コピーを省略するため、連続 UTF-16 バッファを毎回確保・コピーするネイティブ各言語とメモリモデルが異なります。
  3. `computations/std_option_owned`（相対性能 `0.10424`、Tsuzuri 0.0183 ms / C# 0.0186 ms / C++ 0.0344 ms / Rust 0.0019 ms）: Tsuzuri は C++ の **1.88 倍高速**かつ C# と同等ですが、`#![no_std]` の Rust 参照実装は C 標準の `@malloc` / `@free` を直接呼び出しており、定数リテラル連結結果の `.length` のみを参照するパターンに対して LLVM の組み込みアロケーション除去パスが働き `std_option_length` と同一の定数演算へ畳み込まれるために生じる差です。

## C/C++・Rust・C#・JavaScript の横断比較

```sh
cargo build --release --locked
# Node.js 24 以降、.NET SDK 10、Rust、C++20 / WASM 対応の Clang・wasm-ld が必要
npx --yes --package=node@24 node benchmarks/run-managed.mjs target/release/tsuzuri --quick
npx --yes --package=node@24 node benchmarks/run-managed.mjs target/release/tsuzuri --no-report --scale 0.1 \
  --artifacts target/perf/managed-1
node benchmarks/report.mjs target/perf/managed-1/result.json
```

`run-managed.mjs` は `control`（16 種目）・`cpp`（12 種目）・`computations`（10 種目）の計 38 種目を同一入力シードと 25 件ずつの境界条件テスト付きで実行し、全言語のチェックサム完全一致を検証します。ネイティブ言語群（Tsuzuri・C・C++・Rust）は同一プロセス内で実行順序をローテーションして計測し、C#（`DOTNET_TieredCompilation=0` Release ビルド）と JavaScript（V8 `--expose-gc`、整数等価性のため `BigInt` 使用）はウォームアップ済み別プロセスで単調時計（monotonic wall time）を計測します。サマリー表は [summary.json](benchmarks-data/summary.json) から `node scripts/gen-docs.mjs` によって決定論的にレンダリングされます。

### 測定環境（基準ラン `05ef6205790a`）

- **ハードウェア / OS**: Apple M1 Max（10 論理コア、`arm64`）、64 GiB RAM、macOS 27.2.1（Darwin 27.2.0）
- **ツールチェーン**: `tsuzuri 2026.12.10`（SHA-256: `0afe9a31a5c2aedf52a25377628e2c194f4790d8446f82840771249046885186`）、Apple Clang 21.0.0（`clang-2100.4.1.1`）、`rustc 1.98.1`、.NET SDK `10.0.102`（ランタイム `.NET 10.0.2`）、Node.js `v24.21.0`、Zig `0.16.0`、wgpu-native `29.0.1.1`、MoltenVK `1.4.2`
- **負荷条件**: 共有開発マシン上で `node scripts/slot.mjs` によるスロット排他制御下で計測（バックグラウンド常駐プロセスを含むロードアベレージ 13〜27）。すべての PX01 JSONL レコードは未コミット変更なし（`dirty: false`）で採取しています。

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
- **再検討で判明した `tzroutine` プリエンプションと再帰ループの相互作用（PR35・PR36）**: `benchmarks/cpp/Kernels.tz` は `task_parallel` 内で `Routine.scope` を使用するため、モジュール全体に協調的プリエンプション検査（TZ10）が有効化されます。初期再計測時点では `Kernels.tz` の `array_sum` が借用引数付き再帰関数 `def rec sum :: ref [i64] -> ...` として記述されており、再帰 `call` 直前に `_tsuzuri_tz_preempt_pending` のポーリング分岐が挿入される結果、LLVM の SIMD ベクトル化が阻害されて **0.567 ms**（C++ / Rust 0.357 ms 比 1.59 倍低速）となっていました。現行コードでは C++ / Rust / C# / JS と同じ反復 `for value in values` ループへ統一して **0.354 ms（全言語最速）** としたほか、コンパイラ側でも不変共有参照仮引数を無変更転送する自己末尾再帰を直接 SSA ループ化する改善（[PR35](../_perfs/_completed/PR35-self-tail-recursion-unchanged-shared-borrow.md)）が導入され、再帰版のままでも **0.364 ms**（CPU 時間、8,000,000 要素では **3.886 ms**）へ回復し既定 `wasm32 -O0` 深さ 1,000,000 の定数スタック実行も成立しています（非並行 `export def` ラッパーのスコープ境界および非末尾再帰のプリエンプション局所化は [PR36](../_perfs/PR36-callgraph-scoped-tzroutine-boundaries-and-preemption.md) で管理）。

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

`benchmarks/apps`（10 種目）は、文字列トークナイズ、十進フォーマット結合・再パース、CSV 16 カテゴリ集計、順序付き `Map` / `Set` 頻度集計、レコード安定ソート、数式 AST 構築・簡約・評価、完全二分木構築・走査、クロージャ配列パイプライン、CSR グラフ構築 + BFS、および Spectral Norm（厳密順序 `f64` 行列反復）を Tsuzuri・C11・C++20・Rust・Zig 0.16（`ReleaseSafe`）で比較します（15 サンプル中央値、単位 ms）。

| ワークロード（サイズ） | Tsuzuri | C | C++ | Rust | Zig 0.16 | Tsuzuri ピーク RSS | 分析・構造条件 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| `tokenize`（200,000） | 12.275 | 12.065 | **3.780** | 11.289 | 15.227 | 18.89 MiB | C / Rust と同等、Zig より高速（C++ は `std::string` SSO により短語確保を省略） |
| `format_join`（100,000） | 10.662 | 17.125 | **6.245** | 9.347 | 22.701 | 21.84 MiB | C の **1.61 倍**・Zig の **2.13 倍高速**、UTF-16 ながら Rust に近似 |
| `csv_aggregate`（100,000） | 21.122 | 33.942 | **9.786** | 19.760 | 33.858 | 12.63 MiB | C / Zig の **1.60 倍高速**、Rust と約 7% 差 |
| `map_count`（200,000） | 12.702 | 5.093 | 4.923 | **3.608** | 7.992 | 1.92 MiB | Tsuzuri は永続関数型チャンク B-Tree（C12 `Map` / `Set`）の `get` + `insert` 更新 |
| `record_sort`（200,000） | 10.671 | **3.866** | 4.005 | 5.493 | 8.582 | 11.16 MiB | `Array.sort_with` の 3 値比較関数間接呼び出しコスト（インライン特殊化余地あり） |
| `tree_transform`（256） | 20.328 | **19.082** | 26.807 | 20.094 | 19.406 | 1.95 MiB | C / Rust / Zig と同等、C++ の **1.32 倍高速** |
| `binary_trees`（2,000） | **26.085** | 40.590 | 56.929 | 43.823 | 41.302 | 1.88 MiB | **全言語最速**（ペイロードなし `Leaf` の null 表現により確保数が半減） |
| `closure_pipeline`（1,000,000） | 2.941 | **2.438** | 3.179 | 2.438 | 8.427 | 17.16 MiB | C++ / Zig より高速（16-byte 関数値ディスクリプタ PM02） |
| `graph_bfs`（100,000） | 3.985 | **3.864** | 3.877 | 3.977 | 8.431 | 15.16 MiB | C / C++ / Rust と完全同等（CSR 構築 + `Vec` キュー走査） |
| `spectral_norm`（500） | 9.512 | **9.103** | 9.112 | 9.202 | 10.039 | 1.80 MiB | 厳密 IEEE 754 昇順加算の下で C / C++ / Rust と約 4% 以内、Zig より高速 |

実アプリケーション 10 種目のうち 8 種目で C / C++ / Rust と同等以上の性能を示しています。残る明確な改善余地は、`record_sort` における比較クロージャの間接呼び出し特殊化、および変更可能なローカル集計で永続 `Map` の代わりに `HashMap`（オープンアドレス法）を選択する使い分けです。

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
4. **バイナリ・WebAssembly 成果物サイズ（PM08、`benchmarks/size.mjs`）**:
   - `examples/hello` ネイティブ実行ファイル: `-O3` **50,648 bytes**（`__text` **3,020 bytes**、`__const/__cstring` **264 bytes**）、`--strip -Oz` **50,360 bytes**、`--emit object -O3` **6,768 bytes**。同じ数値を出力する C 実行ファイルは 33,432 bytes（macOS 最小 Mach-O ページアライメント境界 16 KiB × 2 + 署名）、Rust 実行ファイルは **434,168 bytes**（`.text` 215,420 bytes）であり、Tsuzuri の実行ファイルは Rust の **約 1/8.6**、コードセクションは **約 1/71** です。実行時ピーク RSS は **1.66 MiB**（1,736,704 bytes）です。
   - `examples/hello` WebAssembly（`wasm32`）: `-O0` **9,220 bytes**、`-O3` **7,262 bytes**、`-Os` **4,716 bytes**、**`-Oz` 4,407 bytes**（`CODE` 3,891 bytes・`DATA` 250 bytes）。ランタイム不要の純粋エクスポートモジュール（`Mix.tz`）は `-O3` で **318 bytes** です。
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
- **`Parallel.*` 対 `Array.*` 実測（`run-tasks.mjs --data-parallel`、`tzroutine` スケジューラ上のウォーム p50 中央値、単位 ms）**:

| ワークロード（要素数 / 反復） | `Parallel.init` | `Array.init` | `Parallel.map` | `Array.map` | `Parallel.sum` | `Array.sum` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `small`（64 / 8） | 0.0106 | **0.0003** | 0.0117 | **0.0003** | 0.0118 | **0.0003** |
| `chunk-boundary`（8,193 / 16） | **0.0473** | 0.0620 | **0.0523** | 0.0628 | 0.0926 | **0.0620** |
| `bulk`（262,144 / 32） | **1.0341** | 5.2173 | **1.1457** | 5.2236 | 5.2878 | **5.2037** |

262,144 要素のバルク処理では `Parallel.init` が **5.05 倍高速**、`Parallel.map` が **4.56 倍高速**であり、8,193 要素のチャンク境界でも既に並列版が逐次版を上回ります（`sum` スイートは計測区間に入力配列の逐次生成時間を含むため合計が約 5.2 ms で揃います。64 要素の極小入力ではスケジューリング固定費が支配するため逐次 `Array.*` が有利です）。

### 高精度数値型・動的ディスパッチ・線形代数・FFT・GPU

- **10進浮動小数点 `d64`（D17）・固定小数点 `fix64<S>`（D15）・有理数 `r64`（D16）・`f16`（D10）**:
  - `d64` BID 専用ファストパス（$N = 10^6$）: 同一量子加算 **8.996 ms**（旧ソフトウェア経路 2,448.6 ms に対し **272 倍高速**）、台帳乗加算 **8.265 ms**、指数移動平均 **35.062 ms**（旧経路比 **204 倍高速**）。
  - `fix64<4>` 固定小数点（$N = 10^6$）: SIMD 総和 **0.085 ms**（`f64` 0.977 ms の **11.5 倍高速**かつ十進誤差ゼロ）、配列総和 **0.431 ms**。
  - `r64` 遅延約分有理数（$N = 10^6$）: 6 演算連鎖 **0.491 ms**（即時 Euclid 互除法 24.222 ms の **49.3 倍高速**、`f64` 0.916 ms よりも高速）。
  - `f16` ハードウェア経路（D10）: ARMv8.2-A FP16 命令とカノニカル quiet NaN 正規化により、ソフトウェア変換経路の約 330〜1,480 倍で動作します。
- **動的ディスパッチ（A14、`run-dyn.mjs`、3,000 要素 × 2,000 周）**: 静的単相化 `generic` **2.352 ms**、閉じたタグ付き共用体 `union` **4.011 ms**、型クラス存在型 `dyn Shape` **16.207 ms**（間接 vtable 呼び出しとボックス参照のコスト差を明示的に定量化）。
- **多次元配列・`Tensor`・`Linalg`・外部 `Blas`（C11・NC12・NC13）**:
  - 純 Tsuzuri キャッシュタイル + 並列実行（`run-tensor.mjs`）: `512×512` 行列積が逐次 **20.71 ms → 並列 4.66 ms（4.44 倍）**、`Linalg.matmul` が逐次 **18.28 ms → 並列 4.62 ms（3.96 倍）**、`384×384` ブロック Cholesky 分解が **3.96 ms**、100 万要素 `Tensor.exp` が逐次 **3.03 ms → 並列 0.78 ms（3.87 倍）**。
  - 外部 `Blas` バックエンド（`run-blas.mjs`、macOS `Accelerate` フレームワーク）: `f64` 行列積 `n = 1,024` で中央値 **6.39 ms（336.1 GFLOP/s）**（C 直接呼び出し 5.72 ms / 375.6 GFLOP/s、純 Tsuzuri 逐次 `Linalg` 144.86 ms との最大誤差 $3.9 	imes 10^{-14}$）、連立一次方程式 `solve n = 512` で **1.52 ms**（最大誤差 $5.6 	imes 10^{-18}$）。
- **混合基数 FFT と並列バッチ（NC09、`run-fft.mjs`）**: 基数 4/2/3/5 カーネルにより `n = 1,024` 単発変換 **5.78 µs**、非 2 べき合成長 `n = 10,000` で **94.2 µs**（2 べき Bluestein のみの場合の 1,133.2 µs に対し **12.0 倍高速**）。並列バッチ変換では `[4096, 1024]` が **29.21 ms → 9.67 ms（3.02 倍）**、`[64, 65536]` が **69.28 ms → 17.99 ms（3.85 倍）**、`fft2 [2048, 2048]` が **148.06 ms → 38.69 ms（3.83 倍）** で全ケース結果一致を確認しています。
- **GPU バックエンドと `Gpu.Auto` コストモデル（F09・NC13、`run-gpu-ops.mjs`、MoltenVK / Vulkan）**:
  - `gpu-matmul-f32-512`: `CpuReference` **9.511 ms**、`Linalg.matmul_parallel` **2.100 ms**、Vulkan 常駐 **1.643 ms**、Vulkan ホスト往復込み **1.589 ms**。
  - `gpu-matmul-f32-1024`: `Linalg.matmul_parallel` **17.652 ms** に対し、Vulkan 常駐 **8.319 ms**・ホスト往復込み **9.002 ms**、**`Gpu.Auto` 8.571 ms**（コスト見積りに基づき自動的に Vulkan を選択し並列 CPU の約 **2.06 倍高速**）。
  - 小規模要素数や軽量 1-lane カーネル（`run-gpu.mjs`・`run-gpu-device.mjs`・`run-gpu-vulkan.mjs`）ではホスト↔デバイス転送と同期の固定費（約 0.3〜0.5 ms）が支配するため、`Gpu.Auto` は命令重み×要素数が初期化・転送コストを回収できる規模でのみ GPU を選択します。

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

フロントエンド並列化（PB04・PB19・PB21）、単一パス IR 生成と直接 SSA 出力（PB16・PB22）、同一生成関数の重複統合（PB15・PB30・PB32）、大規模 WASM `-O3` の到達性剪定・インライン制御（PB14）、前段 `input_build_key` キャッシュ短絡化（PB17）、および依存パッケージ要約による縮小解析（PB20・PB27・PB28・PB29）を統合した `v2026.12.10` の実測値（9 サンプル中央値）は以下のとおりです。

### フロントエンド・フルビルド・キャッシュ応答（Tsuzuri 単体）

| 対象プロジェクト（規模） | `check` (ms) | `emit-llvm -O0` (ms) | Native `-O0` (ms) | Native `-O3` (ms) | WASM `-O0` (ms) | WASM `-O3` (ms) | Warm `-O0` (ms) | ピーク RSS（`check` / Warm） |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `examples/hello`（12 行） | 92.5 | 112.0 | 272.6 | 315.9 | 220.2 | 272.8 | **33.9** | 63.3 MiB / **6.8 MiB** |
| 合成 200 モジュール（27,810 行） | 467.9 | 743.5 | 1,610.1 | 6,958.1 | 1,601.8 | **7,087.6** | **197.2** | 208.9 MiB / **10.3 MiB** |
| 合成 1,000 モジュール（139,010 行） | 2,069.9 | 4,275.9 | – | – | – | – | – | 753.4 MiB / – |

- **フロントエンド処理速度**: 合成 200 モジュール（27,810 行）の `check` は **467.9 ms（約 59,441 行/秒）**、合成 1,000 モジュール（139,010 行）の `check` は **2,069.9 ms（約 67,157 行/秒、ピーク RSS 753.4 MiB）** です。
- **大規模 WASM `-O3` の劇的短縮（PB14・PB15）**: 以前は合成 200 モジュールで 65.4 秒を要していた `wasm32 -O3` ビルドが **7.09 秒（約 9.2 倍高速）** で完了し、1,000 モジュールでもタイムアウトせず完走します。
- **無変更再ビルドの即時応答（PB17）**: `input_build_key` による解析前キャッシュ照会により、無変更時の `tsuzuri build` は `examples/hello` で **33.9 ms（RSS 6.8 MiB）**、合成 200 モジュールでも **197.2 ms（RSS 10.3 MiB）**、軽量 200 モジュール（`run-cache.mjs`）ではコールド 227.8 ms に対しウォーム **55.8 ms** で完了します。
- **常駐ビルドサーバー（PB06、`tsuzuri serve`）とオプション機能**: 合成 200 モジュールで 1 モジュール本体編集後の `check` は、単発プロセスの **2,004.8 ms**（クライアント RSS 308.3 MiB）に対し、`tsuzuri serve` 経由では **1,475.4 ms**（クライアント RSS **3.3 MiB**）へ短縮されます。さらに大規模プロジェクトの編集反復向けには、オプトインのコード生成ユニット分割（`TSUZURI_CODEGEN_UNITS=auto|split`、PB07）、Cranelift 高速デバッグバックエンド（`--backend fast`、PB05、`--features fast-backend` ビルド時）、および macOS デバッグビルドで `dsymutil` を省略する lazy DWARF デバッグマップ（`--debug-map`、PB23・PB26・PB31）を提供しています。REPL（`tsuzuri repl`、G13）は 1 式入力あたり `-O0` で数百 ms で応答します。

### 多言語ビルド速度比較（合成 20 モジュール・同一ロジック、単位 ms）

| 言語 / 構成 | 初回デバッグ (`-O0`) | 初回リリース (`-O3`) | 無変更ウォーム | 1 モジュール本体編集 (`-O0`) | 1 モジュール公開 API 編集 (`-O0`) | 初回 `-O0` ピーク RSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| **Tsuzuri** | 534.6 | 1,218.9 | 56.6 | 868.3 | 876.6 | 78.3 MiB |
| **C（`make -j10` + Clang）** | **406.6** | **406.9** | 42.5 | **210.8** | **203.6** | **37.5 MiB** |
| **C++20（`make -j10` + Clang）** | 2,542.5 | 2,435.4 | **35.1** | 630.2 | 618.1 | 92.6 MiB |
| **Rust（単一 crate）** | 1,063.3 | 896.5 | 44.8 | 706.1 | 2,635.2 | 154.3 MiB |
| **Rust（モジュール別 workspace）** | 2,754.4 | 1,205.3 | 84.5 | 766.7 | 743.5 | 119.4 MiB |

Tsuzuri の初回 `-O0` ビルド（534.6 ms）は **Rust 単一 crate の約 2.0 倍高速、C++20 の約 4.8 倍高速、Rust workspace の約 5.2 倍高速**であり、公開 API 編集後の再ビルド（876.6 ms）でも Rust 単一 crate（2,635.2 ms）の **約 3.0 倍高速**です。

### 依存パッケージ縮小解析と LSP 応答レイテンシ（PB08・PB20・PB27・PB28・PB29）

- **大規模依存パッケージの縮小解析（`run-packages.mjs`、500 モジュール SDK のうち 3 モジュールを使用するアプリを毎回編集）**:
  - キャッシュなし全量解析（`check-uncached`）: **1,018.0 ms**（ピーク RSS **405.3 MiB**）
  - 依存要約を利用した高速 `check --no-kg`: **237.8 ms（4.28 倍高速、ピーク RSS 96.4 MiB で約 76% 削減）**
  - 知識グラフ生成込みの既定 `check` / `build -O0` / `build -O3`: それぞれ **2,193.1 ms** / **2,523.0 ms** / **2,788.8 ms**（ビルド時も未使用の 497 モジュールのコード生成を省略）。
- **LSP インクリメンタル再解析レイテンシ（`run-lsp.mjs`、PB08、9 サンプル中央値）**:
  - 編集後の `semanticTokens/full` 応答（`refresh-auto`）: `hello` **4.8 ms**、500 モジュール依存 `packages` **77.8 ms**、`big` **112.9 ms**、合成 200 モジュール `syn200` **115.9 ms**（未編集時のトークン取得は **0.2〜1.0 ms**）。
  - 単一診断に対する Quick Fix コードアクション応答（`big`）: **51.9〜52.6 ms**。

## 性能指標の記録

PX01 形式は `schema: 1` の決定論的 JSON Lines フォーマットです。各レコードは生サンプル配列、中央値、最小値、最大値、`run_id`、`commit`、`dirty` フラグ、ホスト環境（CPU・コア数・OS・Clang・`rustc`・Node.js）、および計測対象 `tsuzuri` バイナリの SHA-256 を保持します。生データは `target/perf/<run_id>/<suite>.jsonl` に出力し、公開集計データは [metrics.json](benchmarks-data/metrics.json) から `node scripts/gen-docs.mjs` によって以下のブロックへ自動展開されます。

```sh
node benchmarks/metrics.mjs report target/perf/v2026-12-core target/perf/v2026-12-apps \
  target/perf/v2026-12-compiler target/perf/v2026-12-packages --publish
node benchmarks/metrics.mjs report target/perf/after --baseline target/perf/before
```

<!-- generated:perf-metrics -->
**run `v2026-12-core`** / 2026-12-11T00:19:12.248Z / commit `05ef6205790a`

- CPU: Apple M1 Max / arm64 / 10 cores / darwin 27.2.1
- Clang: Apple clang version 21.0.0 (clang-2100.4.1.1) / rustc: rustc 1.98.1 (48a229cea 2026-09-01) (Homebrew) / Node: v24.21.0
- Tsuzuri SHA-256: `0afe9a31a5c2aedf52a25377628e2c194f4790d8446f82840771249046885186`

**wall_time (ms) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri blas-accelerate | Tsuzuri linalg | Tsuzuri lapack-accelerate | Tsuzuri direct | Tsuzuri computation | Tsuzuri | Tsuzuri dispatch | Tsuzuri scalar | Tsuzuri radix-4235-smooth | Tsuzuri radix-235-smooth | Tsuzuri radix-2-pow2 | Tsuzuri radix-4235-pow2 | Tsuzuri serial | Tsuzuri parallel | Tsuzuri cpu-reference | Tsuzuri linalg-matmul-parallel | Tsuzuri vulkan-warm | Tsuzuri vulkan-roundtrip | Tsuzuri auto | Tsuzuri vulkan | Tsuzuri object | Tsuzuri bitcode | Tsuzuri build | Tsuzuri build-object | Tsuzuri execute | Tsuzuri vector | Tsuzuri parallel-init-cold | Tsuzuri parallel-init-warm | Tsuzuri parallel-init-warm-p50 | Tsuzuri array-init-cold | Tsuzuri array-init-warm | Tsuzuri array-init-warm-p50 | Tsuzuri parallel-map-cold | Tsuzuri parallel-map-warm | Tsuzuri parallel-map-warm-p50 | Tsuzuri array-map-cold | Tsuzuri array-map-warm | Tsuzuri array-map-warm-p50 | Tsuzuri parallel-sum-cold | Tsuzuri parallel-sum-warm | Tsuzuri parallel-sum-warm-p50 | Tsuzuri array-sum-cold | Tsuzuri array-sum-warm | Tsuzuri array-sum-warm-p50 | Tsuzuri pool-cold | Tsuzuri pool-warm | Tsuzuri pool-warm-p50 | Tsuzuri blocked | C c-accelerate | C | C c-only | C++ | Rust | C# | JavaScript |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `blas/matmul-64` | 4096 | 0.008 | 0.036 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.003 | - | - | - | - | - | - |
| `blas/matmul-256` | 65536 | 0.133 | 2.177 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.107 | - | - | - | - | - | - |
| `blas/matmul-512` | 262144 | 0.913 | 18.347 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.697 | - | - | - | - | - | - |
| `blas/matmul-1024` | 1048576 | 6.390 | 144.856 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 5.717 | - | - | - | - | - | - |
| `blas/solve-128` | 16384 | - | 0.409 | 0.061 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.054 | - | - | - | - | - | - |
| `blas/solve-512` | 262144 | - | 15.613 | 1.525 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 2.253 | - | - | - | - | - | - |
| `computations/bind` | 200000 | - | - | - | 0.331 | 0.331 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.334 | 0.397 | - | - |
| `computations/checked` | 200000 | - | - | - | 0.525 | 0.532 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.528 | 0.538 | - | - |
| `computations/delayed` | 50000 | - | - | - | 0.135 | 0.134 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.132 | 0.155 | - | - |
| `computations/array_for` | 820 | - | - | - | 0.001 | 0.001 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.001 | 0.001 | - | - |
| `computations/array_bind` | 820 | - | - | - | 0.001 | 0.001 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.001 | 0.001 | - | - |
| `computations/owned_capture` | 820 | - | - | - | 0.003 | 0.003 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.003 | 0.003 | - | - |
| `computations/std_option` | 200000 | - | - | - | 0.457 | 0.456 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.453 | 0.456 | - | - |
| `computations/std_result` | 200000 | - | - | - | 0.527 | 0.526 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.519 | 0.530 | - | - |
| `computations/std_option_owned` | 820 | - | - | - | 0.018 | 0.018 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.034 | 0.002 | - | - |
| `computations/std_option_length` | 200000 | - | - | - | 0.394 | 0.393 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.390 | 0.462 | - | - |
| `control/while_mix` | 800000 | - | - | - | - | - | 1.292 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 1.294 | - | 1.297 | 1.298 | - | - |
| `control/for_mix` | 800000 | - | - | - | - | - | 1.300 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 1.303 | - | 1.297 | 2.075 | - | - |
| `control/tail_mix` | 800000 | - | - | - | - | - | 1.294 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 1.294 | - | 1.295 | 1.294 | - | - |
| `control/tail_if_mix` | 800000 | - | - | - | - | - | 1.295 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 1.301 | - | 1.301 | 1.299 | - | - |
| `control/tail_builtin_mix` | 800000 | - | - | - | - | - | 1.298 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 1.293 | - | 1.295 | 1.293 | - | - |
| `control/match_dispatch` | 800000 | - | - | - | - | - | 0.258 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.424 | - | 0.423 | 0.262 | - | - |
| `control/array_sum` | 400000 | - | - | - | - | - | 0.171 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.171 | - | 0.171 | 0.172 | - | - |
| `control/array_index_sum` | 400000 | - | - | - | - | - | 0.170 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.171 | - | 0.172 | 0.171 | - | - |
| `control/array_copy` | 200000 | - | - | - | - | - | 0.132 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.135 | - | 0.136 | 0.135 | - | - |
| `control/list_sum` | 10000 | - | - | - | - | - | 0.004 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.186 | - | 0.185 | 0.186 | - | - |
| `control/closure_capture` | 100000 | - | - | - | - | - | 0.194 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.193 | - | 0.194 | 0.194 | - | - |
| `control/closure_churn` | 100000 | - | - | - | - | - | 0.648 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.646 | - | 0.649 | 0.927 | - | - |
| `control/record_pipeline` | 800000 | - | - | - | - | - | 1.307 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 1.308 | - | 1.310 | 1.312 | - | - |
| `control/integer128_mix` | 200000 | - | - | - | - | - | 0.557 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.577 | - | 0.579 | 0.605 | - | - |
| `control/float32_mix` | 400000 | - | - | - | - | - | 1.018 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.984 | - | 0.974 | 0.989 | - | - |
| `control/float64_mix` | 400000 | - | - | - | - | - | 0.910 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.912 | - | 0.912 | 0.911 | - | - |
| `cpp/integer_mix` | 2000000 | - | - | - | - | - | 3.290 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 3.315 | 3.295 | - | - |
| `cpp/mandelbrot` | 243 | - | - | - | - | - | 14.176 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 14.096 | 14.042 | - | - |
| `cpp/array_sum` | 800000 | - | - | - | - | - | 0.354 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.358 | 0.359 | - | - |
| `cpp/utf16_scan` | 26215 | - | - | - | - | - | 0.007 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.008 | 0.008 | - | - |
| `cpp/utf16_compare` | 26215 | - | - | - | - | - | 0.013 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.042 | 0.021 | - | - |
| `cpp/utf16_validate` | 26215 | - | - | - | - | - | 0.035 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.055 | 0.112 | - | - |
| `cpp/utf8_roundtrip` | 26215 | - | - | - | - | - | 0.069 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.092 | 0.107 | - | - |
| `cpp/format_parse` | 5000 | - | - | - | - | - | 0.384 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.336 | 1.197 | - | - |
| `cpp/math_intrinsics` | 50000 | - | - | - | - | - | 0.517 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.519 | 0.520 | - | - |
| `cpp/task_sequence` | 50000 | - | - | - | - | - | 0.081 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.081 | 0.081 | - | - |
| `cpp/task_sequential` | 50000 | - | - | - | - | - | 1.321 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 1.313 | 1.316 | - | - |
| `cpp/task_parallel` | 50000 | - | - | - | - | - | 0.294 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.336 | 0.348 | - | - |
| `dispatch/sum` | 1048577 | - | - | - | - | - | - | 0.123 | 0.121 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.124 | - | - | - | - | - |
| `fft/transform` | 256 | - | - | - | - | - | - | - | - | 0.001 | 0.002 | 0.002 | 0.001 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `fft/transform` | 1024 | - | - | - | - | - | - | - | - | 0.006 | 0.008 | 0.008 | 0.006 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `fft/transform` | 4096 | - | - | - | - | - | - | - | - | 0.027 | 0.037 | 0.038 | 0.027 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `fft/transform` | 65536 | - | - | - | - | - | - | - | - | 0.895 | 1.169 | 1.167 | 0.896 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `fft/transform` | 1000 | - | - | - | - | - | - | - | - | 0.007 | 0.008 | 0.037 | 0.007 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `fft/transform` | 3600 | - | - | - | - | - | - | - | - | 0.029 | 0.031 | 0.204 | 0.028 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `fft/transform` | 10000 | - | - | - | - | - | - | - | - | 0.094 | 0.105 | 1.133 | 0.094 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `fft/transform` | 1031 | - | - | - | - | - | - | - | - | 0.033 | 0.037 | 0.078 | 0.058 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `fft/transform` | 10007 | - | - | - | - | - | - | - | - | 0.435 | 0.439 | 1.123 | 0.924 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `fft/fft-4096x1024` | 4194304 | - | - | - | - | - | - | - | - | - | - | - | - | 29.207 | 9.670 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `fft/fft-64x65536` | 4194304 | - | - | - | - | - | - | - | - | - | - | - | - | 69.277 | 17.985 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `fft/fft-100000x16` | 1600000 | - | - | - | - | - | - | - | - | - | - | - | - | 6.266 | 2.307 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `fft/fft-512x1000` | 512000 | - | - | - | - | - | - | - | - | - | - | - | - | 4.373 | 1.515 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `fft/fft-200x10007` | 2001400 | - | - | - | - | - | - | - | - | - | - | - | - | 96.411 | 23.266 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `fft/fft2-1024x1024` | 1048576 | - | - | - | - | - | - | - | - | - | - | - | - | 27.970 | 8.390 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `fft/fft2-2048x2048` | 4194304 | - | - | - | - | - | - | - | - | - | - | - | - | 148.059 | 38.685 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `fft/fft2-300x500` | 150000 | - | - | - | - | - | - | - | - | - | - | - | - | 2.212 | 1.404 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `fft/fft2-16x256x256` | 1048576 | - | - | - | - | - | - | - | - | - | - | - | - | 18.471 | 7.954 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `fft/fft2-1009x1013` | 1022117 | - | - | - | - | - | - | - | - | - | - | - | - | 77.214 | 21.621 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `gpu-ops/gpu-matmul-f32-512` | 134217728 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 9.511 | 2.100 | 1.643 | 1.589 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `gpu-ops/gpu-matmul-f32-1024` | 1073741824 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 17.652 | 8.319 | 9.002 | 8.571 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `gpu-ops/gpu-map2-f32-1m` | 1048576 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 2.112 | - | - | - | - | 1.757 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `gpu-ops/gpu-reduce-f32-1m` | 1048576 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 1.883 | - | - | - | - | 1.469 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/bulk_new` | 1 | - | - | - | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/bulk_new` | 16 | - | - | - | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/bulk_new` | 1000 | - | - | - | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/bulk_new` | 1000000 | - | - | - | - | - | 0.467 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/cons_build` | 1 | - | - | - | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/cons_build` | 16 | - | - | - | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/cons_build` | 1000 | - | - | - | - | - | 0.001 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/cons_build` | 1000000 | - | - | - | - | - | 0.993 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/tail_consume` | 1 | - | - | - | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/tail_consume` | 16 | - | - | - | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/tail_consume` | 1000 | - | - | - | - | - | 0.001 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/tail_consume` | 1000000 | - | - | - | - | - | 1.066 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/clone_list` | 1 | - | - | - | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/clone_list` | 16 | - | - | - | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/clone_list` | 1000 | - | - | - | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/clone_list` | 1000000 | - | - | - | - | - | 0.961 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/index_walk` | 16 | - | - | - | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/index_walk` | 1000 | - | - | - | - | - | 0.001 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/index_walk` | 10000 | - | - | - | - | - | 0.014 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/string_list` | 1 | - | - | - | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/string_list` | 16 | - | - | - | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/string_list` | 1000 | - | - | - | - | - | 0.018 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/string_list` | 1000000 | - | - | - | - | - | 18.119 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/walk_list` | 1 | - | - | - | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/walk_list` | 16 | - | - | - | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/walk_list` | 1000 | - | - | - | - | - | 0.002 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/walk_list` | 1000000 | - | - | - | - | - | 2.129 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/fold_list` | 1 | - | - | - | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/fold_list` | 16 | - | - | - | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/fold_list` | 1000 | - | - | - | - | - | 0.001 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/fold_list` | 1000000 | - | - | - | - | - | 2.073 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/compare_list` | 1 | - | - | - | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/compare_list` | 16 | - | - | - | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/compare_list` | 1000 | - | - | - | - | - | 0.010 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/compare_list` | 1000000 | - | - | - | - | - | 7.340 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/list_to_array` | 1 | - | - | - | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/list_to_array` | 16 | - | - | - | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/list_to_array` | 1000 | - | - | - | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/list_to_array` | 1000000 | - | - | - | - | - | 0.867 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/array_to_list` | 1 | - | - | - | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/array_to_list` | 16 | - | - | - | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/array_to_list` | 1000 | - | - | - | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/array_to_list` | 1000000 | - | - | - | - | - | 0.766 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/escape_list` | 1 | - | - | - | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/escape_list` | 16 | - | - | - | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/escape_list` | 1000 | - | - | - | - | - | 0.003 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/escape_list` | 1000000 | - | - | - | - | - | 3.233 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `lto/small_call` | 1000000000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 997.777 | 550.263 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 543.316 | - | - | - | - |
| `managed/control-while_mix` | 800000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 1.622 | 39.765 |
| `managed/control-for_mix` | 800000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 1.600 | 38.895 |
| `managed/control-tail_mix` | 800000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 1.601 | 39.379 |
| `managed/control-tail_if_mix` | 800000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 1.667 | 38.269 |
| `managed/control-tail_builtin_mix` | 800000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 1.607 | 39.095 |
| `managed/control-match_dispatch` | 800000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 1.575 | 48.361 |
| `managed/control-array_sum` | 400000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.619 | 14.863 |
| `managed/control-array_index_sum` | 400000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.620 | 14.845 |
| `managed/control-array_copy` | 200000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.429 | 12.564 |
| `managed/control-list_sum` | 10000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.255 | 0.586 |
| `managed/control-closure_capture` | 100000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.209 | 5.240 |
| `managed/control-closure_churn` | 100000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 2.508 | 12.548 |
| `managed/control-record_pipeline` | 800000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 1.708 | 38.087 |
| `managed/control-integer128_mix` | 200000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.757 | 12.738 |
| `managed/control-float32_mix` | 400000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.940 | 2.515 |
| `managed/control-float64_mix` | 400000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.929 | 4.014 |
| `managed/cpp-integer_mix` | 2000000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 3.315 | 67.937 |
| `managed/cpp-mandelbrot` | 243 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 16.677 | 14.717 |
| `managed/cpp-array_sum` | 800000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 1.234 | 29.026 |
| `managed/cpp-utf16_scan` | 26215 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.032 | 0.068 |
| `managed/cpp-utf16_compare` | 26215 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.022 | 0.009 |
| `managed/cpp-utf16_validate` | 26215 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.084 | 0.368 |
| `managed/cpp-utf8_roundtrip` | 26215 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.118 | 0.423 |
| `managed/cpp-format_parse` | 5000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.290 | 0.737 |
| `managed/cpp-math_intrinsics` | 50000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.531 | 0.528 |
| `managed/cpp-task_sequence` | 50000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.697 | 1.904 |
| `managed/cpp-task_sequential` | 50000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 1.355 | 27.645 |
| `managed/cpp-task_parallel` | 50000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.367 | 52.976 |
| `managed/computations-bind` | 200000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.329 | 9.921 |
| `managed/computations-checked` | 200000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.845 | 14.981 |
| `managed/computations-delayed` | 50000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.189 | 8.049 |
| `managed/computations-array_for` | 820 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.001 | 0.080 |
| `managed/computations-array_bind` | 820 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.001 | 0.082 |
| `managed/computations-owned_capture` | 820 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.003 | 0.068 |
| `managed/computations-std_option` | 200000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.584 | 14.997 |
| `managed/computations-std_result` | 200000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.790 | 16.286 |
| `managed/computations-std_option_owned` | 820 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.019 | 0.061 |
| `managed/computations-std_option_length` | 200000 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.594 | 14.780 |
| `mix/integer_mix` | 5000000 | - | - | - | - | - | 8.178 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 8.146 | - | - | - | - | - |
| `process/examples/hello` | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 335.672 | 353.707 | 25.949 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `simd/sum` | 1048577 | - | - | - | - | - | - | - | 0.114 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.343 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.109 | - | - | - | - | - |
| `tasks-data/small` | 64 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.057 | 0.016 | 0.011 | 0.001 | 0.000 | 0.000 | 0.056 | 0.016 | 0.012 | 0.001 | 0.000 | 0.000 | 0.057 | 0.017 | 0.012 | 0.001 | 0.000 | 0.000 | - | - | - | - | - | - | - | - | - | - | - |
| `tasks-data/chunk-boundary` | 8193 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.097 | 0.051 | 0.047 | 0.066 | 0.062 | 0.062 | 0.103 | 0.049 | 0.052 | 0.073 | 0.063 | 0.063 | 0.142 | 0.095 | 0.093 | 0.066 | 0.062 | 0.062 | - | - | - | - | - | - | - | - | - | - | - |
| `tasks-data/bulk` | 262144 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 1.134 | 1.053 | 1.034 | 5.224 | 5.278 | 5.217 | 1.352 | 1.143 | 1.146 | 5.474 | 5.268 | 5.224 | 5.425 | 5.277 | 5.288 | 5.254 | 5.220 | 5.204 | - | - | - | - | - | - | - | - | - | - | - |
| `tasks/tiny` | 4 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.067 | 0.017 | 0.012 | - | - | - | - | - | - | - | - |
| `tasks/small` | 32 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.177 | 0.052 | 0.048 | - | - | - | - | - | - | - | - |
| `tasks/bulk` | 1024 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 2.127 | 1.107 | 1.111 | - | - | - | - | - | - | - | - |
| `tasks/coarse` | 16 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 0.402 | 0.291 | 0.278 | - | - | - | - | - | - | - | - |
| `tensor/matrix-mul-512` | 262144 | - | - | - | - | - | - | - | - | - | - | - | - | 20.706 | 4.659 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `tensor/linalg-matmul-bt-512` | 262144 | - | - | - | - | - | - | - | - | - | - | - | - | 18.436 | 5.954 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `tensor/linalg-cholesky-384` | 147456 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | 3.958 | - | - | - | - | - | - | - |
| `tensor/tensor-exp-1m` | 1048576 | - | - | - | - | - | - | - | - | - | - | - | - | 3.030 | 0.783 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `tensor/tensor-add-into-1m` | 1048576 | - | - | - | - | - | - | - | - | - | - | - | - | 0.390 | 0.287 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `tensor/tensor-sum-axis0-1024x1024` | 1048576 | - | - | - | - | - | - | - | - | - | - | - | - | 0.200 | 0.207 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `tensor/linalg-matmul-512` | 262144 | - | - | - | - | - | - | - | - | - | - | - | - | 18.281 | 4.619 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - |

**cpu_time (ms) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri direct | Tsuzuri computation | Tsuzuri | Tsuzuri build | Tsuzuri build-object | Tsuzuri execute | Tsuzuri parallel-init-warm | Tsuzuri array-init-warm | Tsuzuri parallel-map-warm | Tsuzuri array-map-warm | Tsuzuri parallel-sum-warm | Tsuzuri array-sum-warm | Tsuzuri pool-warm | C | C++ | Rust |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `computations/bind` | 200000 | 0.328 | 0.328 | - | - | - | - | - | - | - | - | - | - | - | - | 0.329 | 0.394 |
| `computations/checked` | 200000 | 0.520 | 0.529 | - | - | - | - | - | - | - | - | - | - | - | - | 0.524 | 0.536 |
| `computations/delayed` | 50000 | 0.132 | 0.133 | - | - | - | - | - | - | - | - | - | - | - | - | 0.132 | 0.153 |
| `computations/array_for` | 820 | 0.001 | 0.001 | - | - | - | - | - | - | - | - | - | - | - | - | 0.001 | 0.001 |
| `computations/array_bind` | 820 | 0.001 | 0.001 | - | - | - | - | - | - | - | - | - | - | - | - | 0.001 | 0.001 |
| `computations/owned_capture` | 820 | 0.003 | 0.003 | - | - | - | - | - | - | - | - | - | - | - | - | 0.003 | 0.003 |
| `computations/std_option` | 200000 | 0.454 | 0.453 | - | - | - | - | - | - | - | - | - | - | - | - | 0.451 | 0.453 |
| `computations/std_result` | 200000 | 0.524 | 0.524 | - | - | - | - | - | - | - | - | - | - | - | - | 0.516 | 0.528 |
| `computations/std_option_owned` | 820 | 0.018 | 0.018 | - | - | - | - | - | - | - | - | - | - | - | - | 0.034 | 0.002 |
| `computations/std_option_length` | 200000 | 0.392 | 0.392 | - | - | - | - | - | - | - | - | - | - | - | - | 0.388 | 0.461 |
| `control/while_mix` | 800000 | - | - | 1.288 | - | - | - | - | - | - | - | - | - | - | 1.288 | 1.289 | 1.291 |
| `control/for_mix` | 800000 | - | - | 1.292 | - | - | - | - | - | - | - | - | - | - | 1.293 | 1.289 | 2.066 |
| `control/tail_mix` | 800000 | - | - | 1.288 | - | - | - | - | - | - | - | - | - | - | 1.285 | 1.289 | 1.289 |
| `control/tail_if_mix` | 800000 | - | - | 1.287 | - | - | - | - | - | - | - | - | - | - | 1.294 | 1.295 | 1.292 |
| `control/tail_builtin_mix` | 800000 | - | - | 1.290 | - | - | - | - | - | - | - | - | - | - | 1.289 | 1.289 | 1.288 |
| `control/match_dispatch` | 800000 | - | - | 0.257 | - | - | - | - | - | - | - | - | - | - | 0.421 | 0.421 | 0.261 |
| `control/array_sum` | 400000 | - | - | 0.171 | - | - | - | - | - | - | - | - | - | - | 0.170 | 0.170 | 0.171 |
| `control/array_index_sum` | 400000 | - | - | 0.170 | - | - | - | - | - | - | - | - | - | - | 0.171 | 0.171 | 0.170 |
| `control/array_copy` | 200000 | - | - | 0.132 | - | - | - | - | - | - | - | - | - | - | 0.135 | 0.135 | 0.134 |
| `control/list_sum` | 10000 | - | - | 0.004 | - | - | - | - | - | - | - | - | - | - | 0.185 | 0.185 | 0.185 |
| `control/closure_capture` | 100000 | - | - | 0.193 | - | - | - | - | - | - | - | - | - | - | 0.193 | 0.193 | 0.193 |
| `control/closure_churn` | 100000 | - | - | 0.646 | - | - | - | - | - | - | - | - | - | - | 0.643 | 0.646 | 0.923 |
| `control/record_pipeline` | 800000 | - | - | 1.296 | - | - | - | - | - | - | - | - | - | - | 1.298 | 1.296 | 1.298 |
| `control/integer128_mix` | 200000 | - | - | 0.521 | - | - | - | - | - | - | - | - | - | - | 0.523 | 0.525 | 0.550 |
| `control/float32_mix` | 400000 | - | - | 0.923 | - | - | - | - | - | - | - | - | - | - | 0.921 | 0.918 | 0.921 |
| `control/float64_mix` | 400000 | - | - | 0.906 | - | - | - | - | - | - | - | - | - | - | 0.905 | 0.903 | 0.905 |
| `cpp/integer_mix` | 2000000 | - | - | 3.258 | - | - | - | - | - | - | - | - | - | - | - | 3.277 | 3.263 |
| `cpp/mandelbrot` | 243 | - | - | 13.729 | - | - | - | - | - | - | - | - | - | - | - | 13.690 | 13.671 |
| `cpp/array_sum` | 800000 | - | - | 0.352 | - | - | - | - | - | - | - | - | - | - | - | 0.356 | 0.357 |
| `cpp/utf16_scan` | 26215 | - | - | 0.007 | - | - | - | - | - | - | - | - | - | - | - | 0.008 | 0.008 |
| `cpp/utf16_compare` | 26215 | - | - | 0.013 | - | - | - | - | - | - | - | - | - | - | - | 0.042 | 0.021 |
| `cpp/utf16_validate` | 26215 | - | - | 0.035 | - | - | - | - | - | - | - | - | - | - | - | 0.055 | 0.112 |
| `cpp/utf8_roundtrip` | 26215 | - | - | 0.069 | - | - | - | - | - | - | - | - | - | - | - | 0.092 | 0.106 |
| `cpp/format_parse` | 5000 | - | - | 0.381 | - | - | - | - | - | - | - | - | - | - | - | 0.335 | 1.191 |
| `cpp/math_intrinsics` | 50000 | - | - | 0.514 | - | - | - | - | - | - | - | - | - | - | - | 0.517 | 0.517 |
| `cpp/task_sequence` | 50000 | - | - | 0.081 | - | - | - | - | - | - | - | - | - | - | - | 0.081 | 0.081 |
| `cpp/task_sequential` | 50000 | - | - | 1.303 | - | - | - | - | - | - | - | - | - | - | - | 1.302 | 1.302 |
| `cpp/task_parallel` | 50000 | - | - | 1.490 | - | - | - | - | - | - | - | - | - | - | - | 1.622 | 1.625 |
| `list-memory/bulk_new` | 1 | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/bulk_new` | 16 | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/bulk_new` | 1000 | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/bulk_new` | 1000000 | - | - | 0.463 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/cons_build` | 1 | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/cons_build` | 16 | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/cons_build` | 1000 | - | - | 0.001 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/cons_build` | 1000000 | - | - | 0.993 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/tail_consume` | 1 | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/tail_consume` | 16 | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/tail_consume` | 1000 | - | - | 0.001 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/tail_consume` | 1000000 | - | - | 1.060 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/clone_list` | 1 | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/clone_list` | 16 | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/clone_list` | 1000 | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/clone_list` | 1000000 | - | - | 0.956 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/index_walk` | 16 | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/index_walk` | 1000 | - | - | 0.001 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/index_walk` | 10000 | - | - | 0.014 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/string_list` | 1 | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/string_list` | 16 | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/string_list` | 1000 | - | - | 0.018 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/string_list` | 1000000 | - | - | 18.060 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/walk_list` | 1 | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/walk_list` | 16 | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/walk_list` | 1000 | - | - | 0.002 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/walk_list` | 1000000 | - | - | 2.124 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/fold_list` | 1 | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/fold_list` | 16 | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/fold_list` | 1000 | - | - | 0.001 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/fold_list` | 1000000 | - | - | 2.073 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/compare_list` | 1 | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/compare_list` | 16 | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/compare_list` | 1000 | - | - | 0.010 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/compare_list` | 1000000 | - | - | 7.315 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/list_to_array` | 1 | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/list_to_array` | 16 | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/list_to_array` | 1000 | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/list_to_array` | 1000000 | - | - | 0.856 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/array_to_list` | 1 | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/array_to_list` | 16 | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/array_to_list` | 1000 | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/array_to_list` | 1000000 | - | - | 0.766 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/escape_list` | 1 | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/escape_list` | 16 | - | - | 0.000 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/escape_list` | 1000 | - | - | 0.003 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `list-memory/escape_list` | 1000000 | - | - | 3.223 | - | - | - | - | - | - | - | - | - | - | - | - | - |
| `mix/integer_mix` | 5000000 | - | - | 8.143 | - | - | - | - | - | - | - | - | - | - | 8.122 | - | - |
| `process/examples/hello` | - | - | - | - | 420.000 | 380.000 | 0.000 | - | - | - | - | - | - | - | - | - | - |
| `tasks-data/small` | 64 | - | - | - | - | - | - | 0.022 | 0.000 | 0.020 | 0.000 | 0.022 | 0.000 | - | - | - | - |
| `tasks-data/chunk-boundary` | 8193 | - | - | - | - | - | - | 0.117 | 0.062 | 0.118 | 0.063 | 0.117 | 0.062 | - | - | - | - |
| `tasks-data/bulk` | 262144 | - | - | - | - | - | - | 5.938 | 5.213 | 6.122 | 5.236 | 5.442 | 5.194 | - | - | - | - |
| `tasks/tiny` | 4 | - | - | - | - | - | - | - | - | - | - | - | - | 0.026 | - | - | - |
| `tasks/small` | 32 | - | - | - | - | - | - | - | - | - | - | - | - | 0.144 | - | - | - |
| `tasks/bulk` | 1024 | - | - | - | - | - | - | - | - | - | - | - | - | 5.030 | - | - | - |
| `tasks/coarse` | 16 | - | - | - | - | - | - | - | - | - | - | - | - | 1.423 | - | - | - |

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
| `list-memory/bulk_new` | 1 | - | - | 1 |
| `list-memory/bulk_new` | 2 | - | - | 1 |
| `list-memory/bulk_new` | 3 | - | - | 1 |
| `list-memory/bulk_new` | 4 | - | - | 1 |
| `list-memory/bulk_new` | 8 | - | - | 1 |
| `list-memory/bulk_new` | 16 | - | - | 1 |
| `list-memory/bulk_new` | 1000 | - | - | 1 |
| `list-memory/bulk_new` | 1000000 | - | - | 1 |
| `list-memory/cons_build` | 1 | - | - | 1 |
| `list-memory/cons_build` | 2 | - | - | 2 |
| `list-memory/cons_build` | 3 | - | - | 2 |
| `list-memory/cons_build` | 4 | - | - | 3 |
| `list-memory/cons_build` | 8 | - | - | 4 |
| `list-memory/cons_build` | 16 | - | - | 5 |
| `list-memory/cons_build` | 1000 | - | - | 14 |
| `list-memory/cons_build` | 1000000 | - | - | 261 |
| `list-memory/tail_consume` | 1 | - | - | 1 |
| `list-memory/tail_consume` | 2 | - | - | 1 |
| `list-memory/tail_consume` | 3 | - | - | 1 |
| `list-memory/tail_consume` | 4 | - | - | 1 |
| `list-memory/tail_consume` | 8 | - | - | 1 |
| `list-memory/tail_consume` | 16 | - | - | 1 |
| `list-memory/tail_consume` | 1000 | - | - | 1 |
| `list-memory/tail_consume` | 1000000 | - | - | 1 |
| `list-memory/clone_list` | 1 | - | - | 2 |
| `list-memory/clone_list` | 2 | - | - | 2 |
| `list-memory/clone_list` | 3 | - | - | 2 |
| `list-memory/clone_list` | 4 | - | - | 2 |
| `list-memory/clone_list` | 8 | - | - | 2 |
| `list-memory/clone_list` | 16 | - | - | 2 |
| `list-memory/clone_list` | 1000 | - | - | 2 |
| `list-memory/clone_list` | 1000000 | - | - | 2 |
| `list-memory/index_walk` | 1 | - | - | 1 |
| `list-memory/index_walk` | 2 | - | - | 1 |
| `list-memory/index_walk` | 3 | - | - | 1 |
| `list-memory/index_walk` | 4 | - | - | 1 |
| `list-memory/index_walk` | 8 | - | - | 1 |
| `list-memory/index_walk` | 16 | - | - | 1 |
| `list-memory/index_walk` | 1000 | - | - | 1 |
| `list-memory/index_walk` | 10000 | - | - | 1 |
| `list-memory/string_list` | 1 | - | - | 2 |
| `list-memory/string_list` | 2 | - | - | 3 |
| `list-memory/string_list` | 3 | - | - | 4 |
| `list-memory/string_list` | 4 | - | - | 5 |
| `list-memory/string_list` | 8 | - | - | 9 |
| `list-memory/string_list` | 16 | - | - | 17 |
| `list-memory/string_list` | 1000 | - | - | 1001 |
| `list-memory/string_list` | 1000000 | - | - | 1000001 |
| `list-memory/walk_list` | 1 | - | - | 1 |
| `list-memory/walk_list` | 2 | - | - | 1 |
| `list-memory/walk_list` | 3 | - | - | 1 |
| `list-memory/walk_list` | 4 | - | - | 1 |
| `list-memory/walk_list` | 8 | - | - | 1 |
| `list-memory/walk_list` | 16 | - | - | 1 |
| `list-memory/walk_list` | 1000 | - | - | 1 |
| `list-memory/walk_list` | 1000000 | - | - | 1 |
| `list-memory/fold_list` | 1 | - | - | 1 |
| `list-memory/fold_list` | 2 | - | - | 1 |
| `list-memory/fold_list` | 3 | - | - | 1 |
| `list-memory/fold_list` | 4 | - | - | 1 |
| `list-memory/fold_list` | 8 | - | - | 1 |
| `list-memory/fold_list` | 16 | - | - | 1 |
| `list-memory/fold_list` | 1000 | - | - | 1 |
| `list-memory/fold_list` | 1000000 | - | - | 1 |
| `list-memory/compare_list` | 1 | - | - | 2 |
| `list-memory/compare_list` | 2 | - | - | 3 |
| `list-memory/compare_list` | 3 | - | - | 3 |
| `list-memory/compare_list` | 4 | - | - | 4 |
| `list-memory/compare_list` | 8 | - | - | 5 |
| `list-memory/compare_list` | 16 | - | - | 6 |
| `list-memory/compare_list` | 1000 | - | - | 15 |
| `list-memory/compare_list` | 1000000 | - | - | 262 |
| `list-memory/list_to_array` | 1 | - | - | 2 |
| `list-memory/list_to_array` | 2 | - | - | 2 |
| `list-memory/list_to_array` | 3 | - | - | 2 |
| `list-memory/list_to_array` | 4 | - | - | 2 |
| `list-memory/list_to_array` | 8 | - | - | 2 |
| `list-memory/list_to_array` | 16 | - | - | 2 |
| `list-memory/list_to_array` | 1000 | - | - | 2 |
| `list-memory/list_to_array` | 1000000 | - | - | 2 |
| `list-memory/array_to_list` | 1 | - | - | 2 |
| `list-memory/array_to_list` | 2 | - | - | 2 |
| `list-memory/array_to_list` | 3 | - | - | 2 |
| `list-memory/array_to_list` | 4 | - | - | 2 |
| `list-memory/array_to_list` | 8 | - | - | 2 |
| `list-memory/array_to_list` | 16 | - | - | 2 |
| `list-memory/array_to_list` | 1000 | - | - | 2 |
| `list-memory/array_to_list` | 1000000 | - | - | 2 |
| `list-memory/escape_list` | 1 | - | - | 0 |
| `list-memory/escape_list` | 2 | - | - | 0 |
| `list-memory/escape_list` | 3 | - | - | 0 |
| `list-memory/escape_list` | 4 | - | - | 0 |
| `list-memory/escape_list` | 8 | - | - | 0 |
| `list-memory/escape_list` | 16 | - | - | 0 |
| `list-memory/escape_list` | 1000 | - | - | 0 |
| `list-memory/escape_list` | 1000000 | - | - | 0 |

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
| `list-memory/bulk_new` | 1 | - | - | 32 |
| `list-memory/bulk_new` | 2 | - | - | 40 |
| `list-memory/bulk_new` | 3 | - | - | 48 |
| `list-memory/bulk_new` | 4 | - | - | 56 |
| `list-memory/bulk_new` | 8 | - | - | 88 |
| `list-memory/bulk_new` | 16 | - | - | 152 |
| `list-memory/bulk_new` | 1000 | - | - | 8024 |
| `list-memory/bulk_new` | 1000000 | - | - | 8000024 |
| `list-memory/cons_build` | 1 | - | - | 32 |
| `list-memory/cons_build` | 2 | - | - | 72 |
| `list-memory/cons_build` | 3 | - | - | 72 |
| `list-memory/cons_build` | 4 | - | - | 128 |
| `list-memory/cons_build` | 8 | - | - | 208 |
| `list-memory/cons_build` | 16 | - | - | 320 |
| `list-memory/cons_build` | 1000 | - | - | 11496 |
| `list-memory/cons_build` | 1000000 | - | - | 8016360 |
| `list-memory/tail_consume` | 1 | - | - | 32 |
| `list-memory/tail_consume` | 2 | - | - | 40 |
| `list-memory/tail_consume` | 3 | - | - | 48 |
| `list-memory/tail_consume` | 4 | - | - | 56 |
| `list-memory/tail_consume` | 8 | - | - | 88 |
| `list-memory/tail_consume` | 16 | - | - | 152 |
| `list-memory/tail_consume` | 1000 | - | - | 8024 |
| `list-memory/tail_consume` | 1000000 | - | - | 8000024 |
| `list-memory/clone_list` | 1 | - | - | 64 |
| `list-memory/clone_list` | 2 | - | - | 80 |
| `list-memory/clone_list` | 3 | - | - | 96 |
| `list-memory/clone_list` | 4 | - | - | 112 |
| `list-memory/clone_list` | 8 | - | - | 176 |
| `list-memory/clone_list` | 16 | - | - | 304 |
| `list-memory/clone_list` | 1000 | - | - | 16048 |
| `list-memory/clone_list` | 1000000 | - | - | 16000048 |
| `list-memory/index_walk` | 1 | - | - | 32 |
| `list-memory/index_walk` | 2 | - | - | 40 |
| `list-memory/index_walk` | 3 | - | - | 48 |
| `list-memory/index_walk` | 4 | - | - | 56 |
| `list-memory/index_walk` | 8 | - | - | 88 |
| `list-memory/index_walk` | 16 | - | - | 152 |
| `list-memory/index_walk` | 1000 | - | - | 8024 |
| `list-memory/index_walk` | 10000 | - | - | 80024 |
| `list-memory/string_list` | 1 | - | - | 46 |
| `list-memory/string_list` | 2 | - | - | 68 |
| `list-memory/string_list` | 3 | - | - | 90 |
| `list-memory/string_list` | 4 | - | - | 112 |
| `list-memory/string_list` | 8 | - | - | 200 |
| `list-memory/string_list` | 16 | - | - | 376 |
| `list-memory/string_list` | 1000 | - | - | 22024 |
| `list-memory/string_list` | 1000000 | - | - | 22000024 |
| `list-memory/walk_list` | 1 | - | - | 32 |
| `list-memory/walk_list` | 2 | - | - | 40 |
| `list-memory/walk_list` | 3 | - | - | 48 |
| `list-memory/walk_list` | 4 | - | - | 56 |
| `list-memory/walk_list` | 8 | - | - | 88 |
| `list-memory/walk_list` | 16 | - | - | 152 |
| `list-memory/walk_list` | 1000 | - | - | 8024 |
| `list-memory/walk_list` | 1000000 | - | - | 8000024 |
| `list-memory/fold_list` | 1 | - | - | 32 |
| `list-memory/fold_list` | 2 | - | - | 40 |
| `list-memory/fold_list` | 3 | - | - | 48 |
| `list-memory/fold_list` | 4 | - | - | 56 |
| `list-memory/fold_list` | 8 | - | - | 88 |
| `list-memory/fold_list` | 16 | - | - | 152 |
| `list-memory/fold_list` | 1000 | - | - | 8024 |
| `list-memory/fold_list` | 1000000 | - | - | 8000024 |
| `list-memory/compare_list` | 1 | - | - | 64 |
| `list-memory/compare_list` | 2 | - | - | 112 |
| `list-memory/compare_list` | 3 | - | - | 120 |
| `list-memory/compare_list` | 4 | - | - | 184 |
| `list-memory/compare_list` | 8 | - | - | 296 |
| `list-memory/compare_list` | 16 | - | - | 472 |
| `list-memory/compare_list` | 1000 | - | - | 19520 |
| `list-memory/compare_list` | 1000000 | - | - | 16016384 |
| `list-memory/list_to_array` | 1 | - | - | 40 |
| `list-memory/list_to_array` | 2 | - | - | 56 |
| `list-memory/list_to_array` | 3 | - | - | 72 |
| `list-memory/list_to_array` | 4 | - | - | 88 |
| `list-memory/list_to_array` | 8 | - | - | 152 |
| `list-memory/list_to_array` | 16 | - | - | 280 |
| `list-memory/list_to_array` | 1000 | - | - | 16024 |
| `list-memory/list_to_array` | 1000000 | - | - | 16000024 |
| `list-memory/array_to_list` | 1 | - | - | 40 |
| `list-memory/array_to_list` | 2 | - | - | 56 |
| `list-memory/array_to_list` | 3 | - | - | 72 |
| `list-memory/array_to_list` | 4 | - | - | 88 |
| `list-memory/array_to_list` | 8 | - | - | 152 |
| `list-memory/array_to_list` | 16 | - | - | 280 |
| `list-memory/array_to_list` | 1000 | - | - | 16024 |
| `list-memory/array_to_list` | 1000000 | - | - | 16000024 |
| `list-memory/escape_list` | 1 | - | - | 0 |
| `list-memory/escape_list` | 2 | - | - | 0 |
| `list-memory/escape_list` | 3 | - | - | 0 |
| `list-memory/escape_list` | 4 | - | - | 0 |
| `list-memory/escape_list` | 8 | - | - | 0 |
| `list-memory/escape_list` | 16 | - | - | 0 |
| `list-memory/escape_list` | 1000 | - | - | 0 |
| `list-memory/escape_list` | 1000000 | - | - | 0 |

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
| `mix/integer_mix` | 5000000 | - | - | 8.169 | - |
| `process/examples/hello` | - | - | - | - | 303.887 |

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

**peak_rss (bytes) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri | Tsuzuri build | Tsuzuri build-object | Tsuzuri execute |
| --- | ---: | ---: | ---: | ---: | ---: |
| `list-memory/bulk_new` | 1 | 1753088 | - | - | - |
| `list-memory/bulk_new` | 16 | 1736704 | - | - | - |
| `list-memory/bulk_new` | 1000 | 1736704 | - | - | - |
| `list-memory/bulk_new` | 1000000 | 9764864 | - | - | - |
| `list-memory/cons_build` | 1 | 1753088 | - | - | - |
| `list-memory/cons_build` | 16 | 1818624 | - | - | - |
| `list-memory/cons_build` | 1000 | 1982464 | - | - | - |
| `list-memory/cons_build` | 1000000 | 9895936 | - | - | - |
| `list-memory/tail_consume` | 1 | 1736704 | - | - | - |
| `list-memory/tail_consume` | 16 | 1753088 | - | - | - |
| `list-memory/tail_consume` | 1000 | 1736704 | - | - | - |
| `list-memory/tail_consume` | 1000000 | 9764864 | - | - | - |
| `list-memory/clone_list` | 1 | 1736704 | - | - | - |
| `list-memory/clone_list` | 16 | 1753088 | - | - | - |
| `list-memory/clone_list` | 1000 | 1753088 | - | - | - |
| `list-memory/clone_list` | 1000000 | 17793024 | - | - | - |
| `list-memory/index_walk` | 16 | 1736704 | - | - | - |
| `list-memory/index_walk` | 1000 | 1753088 | - | - | - |
| `list-memory/index_walk` | 10000 | 1802240 | - | - | - |
| `list-memory/string_list` | 1 | 1769472 | - | - | - |
| `list-memory/string_list` | 16 | 1769472 | - | - | - |
| `list-memory/string_list` | 1000 | 1769472 | - | - | - |
| `list-memory/string_list` | 1000000 | 33865728 | - | - | - |
| `list-memory/walk_list` | 1 | 1736704 | - | - | - |
| `list-memory/walk_list` | 16 | 1736704 | - | - | - |
| `list-memory/walk_list` | 1000 | 1736704 | - | - | - |
| `list-memory/walk_list` | 1000000 | 9764864 | - | - | - |
| `list-memory/fold_list` | 1 | 1736704 | - | - | - |
| `list-memory/fold_list` | 16 | 1753088 | - | - | - |
| `list-memory/fold_list` | 1000 | 1753088 | - | - | - |
| `list-memory/fold_list` | 1000000 | 9764864 | - | - | - |
| `list-memory/compare_list` | 1 | 1769472 | - | - | - |
| `list-memory/compare_list` | 16 | 1835008 | - | - | - |
| `list-memory/compare_list` | 1000 | 1998848 | - | - | - |
| `list-memory/compare_list` | 1000000 | 17907712 | - | - | - |
| `list-memory/list_to_array` | 1 | 1769472 | - | - | - |
| `list-memory/list_to_array` | 16 | 1769472 | - | - | - |
| `list-memory/list_to_array` | 1000 | 1753088 | - | - | - |
| `list-memory/list_to_array` | 1000000 | 17793024 | - | - | - |
| `list-memory/array_to_list` | 1 | 1769472 | - | - | - |
| `list-memory/array_to_list` | 16 | 1769472 | - | - | - |
| `list-memory/array_to_list` | 1000 | 1785856 | - | - | - |
| `list-memory/array_to_list` | 1000000 | 17793024 | - | - | - |
| `list-memory/escape_list` | 1 | 1720320 | - | - | - |
| `list-memory/escape_list` | 16 | 1720320 | - | - | - |
| `list-memory/escape_list` | 1000 | 1720320 | - | - | - |
| `list-memory/escape_list` | 1000000 | 1720320 | - | - | - |
| `process/examples/hello` | - | - | 67928064 | 67354624 | 1736704 |

**user_time (ms) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri object | Tsuzuri bitcode | Tsuzuri build | Tsuzuri build-object | Tsuzuri execute | C c-only |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `lto/small_call` | 1000000000 | 960.000 | 510.000 | - | - | - | 510.000 |
| `process/examples/hello` | - | - | - | 350.000 | 320.000 | 0.000 | - |

**executable_bytes (bytes) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri object | Tsuzuri bitcode | Tsuzuri build | Tsuzuri | Tsuzuri nocache | Tsuzuri strip | C c-only | C | Rust |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `lto/small_call` | 1000000000 | 33704 | 33656 | - | - | - | - | 33656 | - | - |
| `process/examples/hello` | - | - | - | 50648 | - | - | - | - | - | - |
| `size/hello` | - | - | - | - | 50648 | 50648 | 50392 | - | 33432 | 434168 |
| `size/io` | - | - | - | - | 52280 | 52280 | 51336 | - | - | - |
| `size/point` | - | - | - | - | 50328 | 50328 | 50104 | - | - | - |
| `size/functional` | - | - | - | - | 52584 | 52584 | 51368 | - | - | - |
| `size/computations` | - | - | - | - | 33464 | 33464 | 33432 | - | - | - |
| `size/control` | - | - | - | - | 51720 | 51720 | 50984 | - | - | - |
| `size/currying` | - | - | - | - | 50600 | 50600 | 50344 | - | - | - |
| `size/polymorphism` | - | - | - | - | 33464 | 33464 | 33432 | - | - | - |
| `size/tzroutines` | - | - | - | - | 92584 | 92584 | 87000 | - | - | - |

**wall_time (ms) / native / none / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri check |
| --- | ---: | ---: |
| `process/examples/hello` | - | 108.334 |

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
| `process/examples/hello` | - | 68042752 |

**phase_time (ms) / native / none / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri check |
| --- | ---: | ---: |
| `process/examples/hello [load]` | - | 0.535 |
| `process/examples/hello [cache]` | - | 0.036 |
| `process/examples/hello [parse]` | - | 5.785 |
| `process/examples/hello [check]` | - | 63.766 |
| `process/examples/hello [specialize]` | - | 5.100 |
| `process/examples/hello [closures]` | - | 0.041 |
| `process/examples/hello [ownership]` | - | 0.226 |
| `process/examples/hello [total]` | - | 76.913 |

**wall_time (ms) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build | Tsuzuri execute |
| --- | ---: | ---: | ---: |
| `process/examples/hello` | - | 273.928 | 29.958 |

**cpu_time (ms) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build | Tsuzuri execute |
| --- | ---: | ---: | ---: |
| `process/examples/hello` | - | 380.000 | 0.000 |

**user_time (ms) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build | Tsuzuri execute |
| --- | ---: | ---: | ---: |
| `process/examples/hello` | - | 310.000 | 0.000 |

**sys_time (ms) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build | Tsuzuri execute |
| --- | ---: | ---: | ---: |
| `process/examples/hello` | - | 70.000 | 0.000 |

**peak_rss (bytes) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build | Tsuzuri execute |
| --- | ---: | ---: | ---: |
| `process/examples/hello` | - | 67977216 | 1753088 |

**phase_time (ms) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build |
| --- | ---: | ---: |
| `process/examples/hello [load]` | - | 0.547 |
| `process/examples/hello [cache]` | - | 0.001 |
| `process/examples/hello [parse]` | - | 6.149 |
| `process/examples/hello [check]` | - | 59.187 |
| `process/examples/hello [specialize]` | - | 8.044 |
| `process/examples/hello [closures]` | - | 0.048 |
| `process/examples/hello [ownership]` | - | 0.232 |
| `process/examples/hello [emit]` | - | 3.324 |
| `process/examples/hello [tool.clang]` | - | 155.077 |
| `process/examples/hello [total]` | - | 257.445 |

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
| `process/examples/hello` | - | 70.000 | 60.000 | 0.000 |

**phase_time (ms) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build | Tsuzuri build-object |
| --- | ---: | ---: | ---: |
| `process/examples/hello [load]` | - | 0.545 | 0.552 |
| `process/examples/hello [cache]` | - | 0.001 | 0.001 |
| `process/examples/hello [parse]` | - | 5.946 | 5.722 |
| `process/examples/hello [check]` | - | 61.919 | 64.283 |
| `process/examples/hello [specialize]` | - | 7.823 | 8.141 |
| `process/examples/hello [closures]` | - | 0.046 | 0.053 |
| `process/examples/hello [ownership]` | - | 0.226 | 0.242 |
| `process/examples/hello [emit]` | - | 3.526 | 3.437 |
| `process/examples/hello [tool.clang]` | - | 211.186 | 227.058 |
| `process/examples/hello [total]` | - | 310.221 | 325.787 |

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
| `process/examples/hello` | - | 66469888 |

**phase_time (ms) / wasm32 / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build-wasm |
| --- | ---: | ---: |
| `process/examples/hello [load]` | - | 0.538 |
| `process/examples/hello [cache]` | - | 0.001 |
| `process/examples/hello [parse]` | - | 6.203 |
| `process/examples/hello [check]` | - | 60.237 |
| `process/examples/hello [specialize]` | - | 7.811 |
| `process/examples/hello [closures]` | - | 0.047 |
| `process/examples/hello [ownership]` | - | 0.237 |
| `process/examples/hello [emit]` | - | 3.169 |
| `process/examples/hello [tool.clang]` | - | 129.891 |
| `process/examples/hello [tool.wasm-ld]` | - | 42.047 |
| `process/examples/hello [total]` | - | 272.083 |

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

| 種目 | 仕事量 | Tsuzuri | Tsuzuri nocache | Tsuzuri strip | C | Rust |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `size/hello` | - | 3020 | 3020 | 3020 | 48 | 215420 |
| `size/io` | - | 13008 | 13008 | 13008 | - | - |
| `size/point` | - | 10680 | 10680 | 10680 | - | - |
| `size/functional` | - | 4708 | 4708 | 4708 | - | - |
| `size/computations` | - | 316 | 316 | 316 | - | - |
| `size/control` | - | 1388 | 1388 | 1388 | - | - |
| `size/currying` | - | 3012 | 3012 | 3012 | - | - |
| `size/polymorphism` | - | 316 | 316 | 316 | - | - |
| `size/tzroutines` | - | 39872 | 39872 | 39872 | - | - |

**rodata_bytes (bytes) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri | Tsuzuri nocache | Tsuzuri strip | C | Rust |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `size/hello` | - | 264 | 264 | 264 | 4 | 25315 |
| `size/io` | - | 330 | 330 | 330 | - | - |
| `size/point` | - | 10064 | 10064 | 10064 | - | - |
| `size/functional` | - | 415 | 415 | 415 | - | - |
| `size/computations` | - | 200 | 200 | 200 | - | - |
| `size/control` | - | 295 | 295 | 295 | - | - |
| `size/currying` | - | 264 | 264 | 264 | - | - |
| `size/polymorphism` | - | 200 | 200 | 200 | - | - |
| `size/tzroutines` | - | 1082 | 1082 | 1082 | - | - |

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

| 種目 | 仕事量 | Tsuzuri | Tsuzuri nocache | Tsuzuri strip | C | Rust |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `size/hello` | - | 51096 | 51096 | 50360 | 33432 | 434248 |
| `size/io` | - | 70824 | 70824 | 67896 | - | - |
| `size/point` | - | 50360 | 50360 | 50104 | - | - |
| `size/functional` | - | 53160 | 53160 | 51384 | - | - |
| `size/computations` | - | 33496 | 33496 | 33432 | - | - |
| `size/control` | - | 51624 | 51624 | 50984 | - | - |
| `size/currying` | - | 51048 | 51048 | 50312 | - | - |
| `size/polymorphism` | - | 33496 | 33496 | 33432 | - | - |
| `size/tzroutines` | - | 97544 | 97544 | 87176 | - | - |

**text_bytes (bytes) / native / Oz / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri | Tsuzuri nocache | Tsuzuri strip | C | Rust |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `size/hello` | - | 3376 | 3376 | 3376 | 48 | 215452 |
| `size/io` | - | 15008 | 15008 | 15008 | - | - |
| `size/point` | - | 9140 | 9140 | 9140 | - | - |
| `size/functional` | - | 5360 | 5360 | 5360 | - | - |
| `size/computations` | - | 304 | 304 | 304 | - | - |
| `size/control` | - | 1296 | 1296 | 1296 | - | - |
| `size/currying` | - | 3368 | 3368 | 3368 | - | - |
| `size/polymorphism` | - | 304 | 304 | 304 | - | - |
| `size/tzroutines` | - | 28228 | 28228 | 28228 | - | - |

**rodata_bytes (bytes) / native / Oz / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri | Tsuzuri nocache | Tsuzuri strip | C | Rust |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `size/hello` | - | 336 | 336 | 336 | 4 | 25315 |
| `size/io` | - | 1658 | 1658 | 1658 | - | - |
| `size/point` | - | 10064 | 10064 | 10064 | - | - |
| `size/functional` | - | 527 | 527 | 527 | - | - |
| `size/computations` | - | 200 | 200 | 200 | - | - |
| `size/control` | - | 295 | 295 | 295 | - | - |
| `size/currying` | - | 336 | 336 | 336 | - | - |
| `size/polymorphism` | - | 200 | 200 | 200 | - | - |
| `size/tzroutines` | - | 1186 | 1186 | 1186 | - | - |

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

**run `v2026-12-apps`** / 2026-12-11T00:28:37.663Z / commit `05ef6205790a`

- CPU: Apple M1 Max / arm64 / 10 cores / darwin 27.2.1
- Clang: Apple clang version 21.0.0 (clang-2100.4.1.1) / rustc: rustc 1.98.1 (48a229cea 2026-09-01) (Homebrew) / Node: v24.21.0
- Tsuzuri SHA-256: `0afe9a31a5c2aedf52a25377628e2c194f4790d8446f82840771249046885186`

**wall_time (ms) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri | C | C++ | Rust | Zig |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `apps/tokenize` | 200000 | 12.342 | 12.105 | 3.779 | 11.348 | 15.236 |
| `apps/format_join` | 100000 | 10.682 | 17.102 | 6.239 | 9.332 | 22.459 |
| `apps/csv_aggregate` | 100000 | 21.120 | 33.514 | 9.778 | 19.785 | 33.863 |
| `apps/map_count` | 200000 | 12.764 | 5.129 | 4.941 | 3.608 | 8.058 |
| `apps/record_sort` | 200000 | 10.713 | 3.874 | 4.024 | 5.625 | 8.611 |
| `apps/tree_transform` | 256 | 20.587 | 18.695 | 27.079 | 20.098 | 19.099 |
| `apps/binary_trees` | 2000 | 26.213 | 40.734 | 57.346 | 44.190 | 41.541 |
| `apps/closure_pipeline` | 1000000 | 2.961 | 2.448 | 3.194 | 2.437 | 8.268 |
| `apps/graph_bfs` | 100000 | 4.239 | 4.030 | 3.928 | 4.110 | 8.734 |
| `apps/spectral_norm` | 500 | 9.547 | 9.126 | 9.150 | 9.245 | 10.165 |

**cpu_time (ms) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri | C | C++ | Rust | Zig |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `apps/tokenize` | 200000 | 12.255 | 12.018 | 3.739 | 11.271 | 15.136 |
| `apps/format_join` | 100000 | 10.630 | 17.017 | 6.201 | 9.282 | 22.320 |
| `apps/csv_aggregate` | 100000 | 20.958 | 33.230 | 9.699 | 19.688 | 33.618 |
| `apps/map_count` | 200000 | 12.719 | 5.083 | 4.896 | 3.586 | 7.968 |
| `apps/record_sort` | 200000 | 10.608 | 3.850 | 3.968 | 5.572 | 8.534 |
| `apps/tree_transform` | 256 | 20.423 | 18.573 | 26.860 | 19.941 | 18.985 |
| `apps/binary_trees` | 2000 | 26.035 | 40.469 | 56.829 | 43.685 | 41.012 |
| `apps/closure_pipeline` | 1000000 | 2.934 | 2.429 | 3.174 | 2.419 | 8.161 |
| `apps/graph_bfs` | 100000 | 4.193 | 3.992 | 3.908 | 4.075 | 8.628 |
| `apps/spectral_norm` | 500 | 9.493 | 9.084 | 9.094 | 9.186 | 10.082 |

**peak_rss (bytes) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri | C | C++ | Rust | Zig |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `apps/tokenize` | 200000 | 17088512 | 12632064 | 12566528 | 20807680 | 15941632 |
| `apps/format_join` | 100000 | 18776064 | 11878400 | 8667136 | 16957440 | 29769728 |
| `apps/csv_aggregate` | 100000 | 9994240 | 7520256 | 7487488 | 12582912 | 9273344 |
| `apps/map_count` | 200000 | 1851392 | 1802240 | 1802240 | 1900544 | 1900544 |
| `apps/record_sort` | 200000 | 11436032 | 11436032 | 11452416 | 11517952 | 11501568 |
| `apps/tree_transform` | 256 | 2048000 | 1949696 | 1900544 | 1998848 | 1966080 |
| `apps/binary_trees` | 2000 | 1933312 | 1851392 | 1884160 | 1933312 | 1916928 |
| `apps/closure_pipeline` | 1000000 | 17809408 | 17809408 | 17825792 | 17907712 | 17858560 |
| `apps/graph_bfs` | 100000 | 15400960 | 15400960 | 15433728 | 15499264 | 15499264 |
| `apps/spectral_norm` | 500 | 1802240 | 1785856 | 1818624 | 1900544 | 1835008 |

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

**run `v2026-12-compiler`** / 2026-12-11T00:41:58.845Z / commit `05ef6205790a`

- CPU: Apple M1 Max / arm64 / 10 cores / darwin 27.2.1
- Clang: Apple clang version 21.0.0 (clang-2100.4.1.1) / rustc: rustc 1.98.1 (48a229cea 2026-09-01) (Homebrew) / Node: v24.21.0
- Tsuzuri SHA-256: `0afe9a31a5c2aedf52a25377628e2c194f4790d8446f82840771249046885186`

**wall_time (ms) / native / none / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri check |
| --- | ---: | ---: |
| `frontend/hello` | - | 108.028 |
| `frontend/synthetic-200` | 200 | 468.704 |
| `frontend/synthetic-1000` | 1000 | 2069.941 |

**cpu_time (ms) / native / none / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri check |
| --- | ---: | ---: |
| `frontend/hello` | - | 210.000 |
| `frontend/synthetic-200` | 200 | 960.000 |
| `frontend/synthetic-1000` | 1000 | 4560.000 |

**user_time (ms) / native / none / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri check |
| --- | ---: | ---: |
| `frontend/hello` | - | 200.000 |
| `frontend/synthetic-200` | 200 | 870.000 |
| `frontend/synthetic-1000` | 1000 | 4200.000 |

**sys_time (ms) / native / none / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri check |
| --- | ---: | ---: |
| `frontend/hello` | - | 10.000 |
| `frontend/synthetic-200` | 200 | 90.000 |
| `frontend/synthetic-1000` | 1000 | 360.000 |

**peak_rss (bytes) / native / none / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri check |
| --- | ---: | ---: |
| `frontend/hello` | - | 67010560 |
| `frontend/synthetic-200` | 200 | 218431488 |
| `frontend/synthetic-1000` | 1000 | 790036480 |

**phase_time (ms) / native / none / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri check |
| --- | ---: | ---: |
| `frontend/hello [load]` | - | 0.588 |
| `frontend/hello [cache]` | - | 0.030 |
| `frontend/hello [parse]` | - | 6.468 |
| `frontend/hello [check]` | - | 61.171 |
| `frontend/hello [specialize]` | - | 4.989 |
| `frontend/hello [closures]` | - | 0.038 |
| `frontend/hello [ownership]` | - | 0.215 |
| `frontend/hello [total]` | - | 75.681 |
| `frontend/synthetic-200 [load]` | 200 | 6.724 |
| `frontend/synthetic-200 [cache]` | 200 | 0.058 |
| `frontend/synthetic-200 [parse]` | 200 | 17.919 |
| `frontend/synthetic-200 [check]` | 200 | 270.088 |
| `frontend/synthetic-200 [specialize]` | 200 | 34.202 |
| `frontend/synthetic-200 [closures]` | 200 | 9.267 |
| `frontend/synthetic-200 [ownership]` | 200 | 57.362 |
| `frontend/synthetic-200 [total]` | 200 | 427.147 |
| `frontend/synthetic-1000 [load]` | 1000 | 88.071 |
| `frontend/synthetic-1000 [cache]` | 1000 | 0.068 |
| `frontend/synthetic-1000 [parse]` | 1000 | 58.706 |
| `frontend/synthetic-1000 [check]` | 1000 | 1154.066 |
| `frontend/synthetic-1000 [specialize]` | 1000 | 235.397 |
| `frontend/synthetic-1000 [closures]` | 1000 | 45.431 |
| `frontend/synthetic-1000 [ownership]` | 1000 | 288.216 |
| `frontend/synthetic-1000 [total]` | 1000 | 2029.266 |

**wall_time (ms) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri emit-llvm |
| --- | ---: | ---: |
| `frontend/hello` | - | 139.760 |
| `frontend/synthetic-200` | 200 | 737.103 |
| `frontend/synthetic-1000` | 1000 | 4275.874 |

**cpu_time (ms) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri emit-llvm |
| --- | ---: | ---: |
| `frontend/hello` | - | 230.000 |
| `frontend/synthetic-200` | 200 | 1400.000 |
| `frontend/synthetic-1000` | 1000 | 7090.000 |

**user_time (ms) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri emit-llvm |
| --- | ---: | ---: |
| `frontend/hello` | - | 210.000 |
| `frontend/synthetic-200` | 200 | 1280.000 |
| `frontend/synthetic-1000` | 1000 | 6600.000 |

**sys_time (ms) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri emit-llvm |
| --- | ---: | ---: |
| `frontend/hello` | - | 20.000 |
| `frontend/synthetic-200` | 200 | 120.000 |
| `frontend/synthetic-1000` | 1000 | 490.000 |

**peak_rss (bytes) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri emit-llvm |
| --- | ---: | ---: |
| `frontend/hello` | - | 66715648 |
| `frontend/synthetic-200` | 200 | 218742784 |
| `frontend/synthetic-1000` | 1000 | 798441472 |

**phase_time (ms) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri emit-llvm |
| --- | ---: | ---: |
| `frontend/hello [load]` | - | 0.555 |
| `frontend/hello [cache]` | - | 0.001 |
| `frontend/hello [parse]` | - | 6.471 |
| `frontend/hello [check]` | - | 64.128 |
| `frontend/hello [specialize]` | - | 7.810 |
| `frontend/hello [closures]` | - | 0.042 |
| `frontend/hello [ownership]` | - | 0.229 |
| `frontend/hello [emit]` | - | 3.152 |
| `frontend/hello [total]` | - | 106.443 |
| `frontend/synthetic-200 [load]` | 200 | 6.497 |
| `frontend/synthetic-200 [cache]` | 200 | 0.001 |
| `frontend/synthetic-200 [parse]` | 200 | 16.765 |
| `frontend/synthetic-200 [check]` | 200 | 278.492 |
| `frontend/synthetic-200 [specialize]` | 200 | 38.088 |
| `frontend/synthetic-200 [closures]` | 200 | 9.040 |
| `frontend/synthetic-200 [ownership]` | 200 | 56.998 |
| `frontend/synthetic-200 [emit]` | 200 | 185.256 |
| `frontend/synthetic-200 [total]` | 200 | 708.624 |
| `frontend/synthetic-1000 [load]` | 1000 | 98.301 |
| `frontend/synthetic-1000 [cache]` | 1000 | 0.001 |
| `frontend/synthetic-1000 [parse]` | 1000 | 63.511 |
| `frontend/synthetic-1000 [check]` | 1000 | 1130.846 |
| `frontend/synthetic-1000 [specialize]` | 1000 | 244.289 |
| `frontend/synthetic-1000 [closures]` | 1000 | 46.239 |
| `frontend/synthetic-1000 [ownership]` | 1000 | 290.238 |
| `frontend/synthetic-1000 [emit]` | 1000 | 1940.810 |
| `frontend/synthetic-1000 [total]` | 1000 | 4234.820 |

**run `v2026-12-packages`** / 2026-12-11T00:46:20.310Z / commit `05ef6205790a`

- CPU: Apple M1 Max / arm64 / 10 cores / darwin 27.2.1
- Clang: Apple clang version 21.0.0 (clang-2100.4.1.1) / rustc: rustc 1.98.1 (48a229cea 2026-09-01) (Homebrew) / Node: v24.21.0
- Tsuzuri SHA-256: `0afe9a31a5c2aedf52a25377628e2c194f4790d8446f82840771249046885186`

**wall_time (ms) / native / none / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri check | Tsuzuri check-no-kg | Tsuzuri check-uncached |
| --- | ---: | ---: | ---: | ---: |
| `packages/sdk-500-used-3` | 500 | 2193.079 | 237.821 | 1017.998 |

**cpu_time (ms) / native / none / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri check | Tsuzuri check-no-kg | Tsuzuri check-uncached |
| --- | ---: | ---: | ---: | ---: |
| `packages/sdk-500-used-3` | 500 | 5030.000 | 400.000 | 2100.000 |

**user_time (ms) / native / none / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri check | Tsuzuri check-no-kg | Tsuzuri check-uncached |
| --- | ---: | ---: | ---: | ---: |
| `packages/sdk-500-used-3` | 500 | 970.000 | 340.000 | 1950.000 |

**sys_time (ms) / native / none / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri check | Tsuzuri check-no-kg | Tsuzuri check-uncached |
| --- | ---: | ---: | ---: | ---: |
| `packages/sdk-500-used-3` | 500 | 4070.000 | 60.000 | 150.000 |

**peak_rss (bytes) / native / none / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri check | Tsuzuri check-no-kg | Tsuzuri check-uncached |
| --- | ---: | ---: | ---: | ---: |
| `packages/sdk-500-used-3` | 500 | 402604032 | 101056512 | 424984576 |

**phase_time (ms) / native / none / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri check | Tsuzuri check-no-kg | Tsuzuri check-uncached |
| --- | ---: | ---: | ---: | ---: |
| `packages/sdk-500-used-3 [load]` | 500 | 42.070 | 45.097 | 38.383 |
| `packages/sdk-500-used-3 [cache]` | 500 | 26.255 | 18.912 | 0.054 |
| `packages/sdk-500-used-3 [summary-plan]` | 500 | 156.227 | 37.269 | - |
| `packages/sdk-500-used-3 [check]` | 500 | 102.156 | 85.322 | 589.448 |
| `packages/sdk-500-used-3 [kg-capture]` | 500 | 21.442 | - | - |
| `packages/sdk-500-used-3 [specialize]` | 500 | 9.208 | 6.472 | 97.052 |
| `packages/sdk-500-used-3 [closures]` | 500 | 0.146 | 0.154 | 22.922 |
| `packages/sdk-500-used-3 [ownership]` | 500 | 1.236 | 1.236 | 144.159 |
| `packages/sdk-500-used-3 [kg-model]` | 500 | 11.398 | - | - |
| `packages/sdk-500-used-3 [kg-write]` | 500 | 1.912 | - | - |
| `packages/sdk-500-used-3 [kg-facts]` | 500 | 1.915 | - | - |
| `packages/sdk-500-used-3 [kg-brief]` | 500 | 242.718 | - | - |
| `packages/sdk-500-used-3 [kg-views]` | 500 | 38.612 | - | - |
| `packages/sdk-500-used-3 [kg-publish]` | 500 | 1294.643 | - | - |
| `packages/sdk-500-used-3 [total]` | 500 | 2166.393 | 200.632 | 979.138 |
| `packages/sdk-500-used-3 [parse]` | 500 | - | - | 35.213 |

**wall_time (ms) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build-o0 |
| --- | ---: | ---: |
| `packages/sdk-500-used-3` | 500 | 2522.969 |

**cpu_time (ms) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build-o0 |
| --- | ---: | ---: |
| `packages/sdk-500-used-3` | 500 | 5530.000 |

**user_time (ms) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build-o0 |
| --- | ---: | ---: |
| `packages/sdk-500-used-3` | 500 | 1110.000 |

**sys_time (ms) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build-o0 |
| --- | ---: | ---: |
| `packages/sdk-500-used-3` | 500 | 4410.000 |

**peak_rss (bytes) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build-o0 |
| --- | ---: | ---: |
| `packages/sdk-500-used-3` | 500 | 401358848 |

**phase_time (ms) / native / O0 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build-o0 |
| --- | ---: | ---: |
| `packages/sdk-500-used-3 [load]` | 500 | 46.248 |
| `packages/sdk-500-used-3 [cache]` | 500 | 60.510 |
| `packages/sdk-500-used-3 [summary-plan]` | 500 | 158.532 |
| `packages/sdk-500-used-3 [check]` | 500 | 97.213 |
| `packages/sdk-500-used-3 [kg-capture]` | 500 | 21.334 |
| `packages/sdk-500-used-3 [specialize]` | 500 | 9.517 |
| `packages/sdk-500-used-3 [closures]` | 500 | 0.153 |
| `packages/sdk-500-used-3 [ownership]` | 500 | 1.244 |
| `packages/sdk-500-used-3 [kg-model]` | 500 | 11.299 |
| `packages/sdk-500-used-3 [kg-write]` | 500 | 1.601 |
| `packages/sdk-500-used-3 [kg-facts]` | 500 | 1.703 |
| `packages/sdk-500-used-3 [kg-brief]` | 500 | 242.477 |
| `packages/sdk-500-used-3 [kg-views]` | 500 | 38.417 |
| `packages/sdk-500-used-3 [kg-publish]` | 500 | 1285.613 |
| `packages/sdk-500-used-3 [emit]` | 500 | 8.195 |
| `packages/sdk-500-used-3 [tool.clang]` | 500 | 114.222 |
| `packages/sdk-500-used-3 [total]` | 500 | 2502.550 |

**wall_time (ms) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build-o3 |
| --- | ---: | ---: |
| `packages/sdk-500-used-3` | 500 | 2788.757 |

**cpu_time (ms) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build-o3 |
| --- | ---: | ---: |
| `packages/sdk-500-used-3` | 500 | 5510.000 |

**user_time (ms) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build-o3 |
| --- | ---: | ---: |
| `packages/sdk-500-used-3` | 500 | 1340.000 |

**sys_time (ms) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build-o3 |
| --- | ---: | ---: |
| `packages/sdk-500-used-3` | 500 | 4150.000 |

**peak_rss (bytes) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build-o3 |
| --- | ---: | ---: |
| `packages/sdk-500-used-3` | 500 | 402604032 |

**phase_time (ms) / native / O3 / generic / 中央値**

| 種目 | 仕事量 | Tsuzuri build-o3 |
| --- | ---: | ---: |
| `packages/sdk-500-used-3 [load]` | 500 | 46.938 |
| `packages/sdk-500-used-3 [cache]` | 500 | 65.801 |
| `packages/sdk-500-used-3 [summary-plan]` | 500 | 154.843 |
| `packages/sdk-500-used-3 [check]` | 500 | 95.958 |
| `packages/sdk-500-used-3 [kg-capture]` | 500 | 21.607 |
| `packages/sdk-500-used-3 [specialize]` | 500 | 9.428 |
| `packages/sdk-500-used-3 [closures]` | 500 | 0.149 |
| `packages/sdk-500-used-3 [ownership]` | 500 | 1.338 |
| `packages/sdk-500-used-3 [kg-model]` | 500 | 11.424 |
| `packages/sdk-500-used-3 [kg-write]` | 500 | 1.724 |
| `packages/sdk-500-used-3 [kg-facts]` | 500 | 1.780 |
| `packages/sdk-500-used-3 [kg-brief]` | 500 | 247.932 |
| `packages/sdk-500-used-3 [kg-views]` | 500 | 38.126 |
| `packages/sdk-500-used-3 [kg-publish]` | 500 | 1325.439 |
| `packages/sdk-500-used-3 [emit]` | 500 | 9.543 |
| `packages/sdk-500-used-3 [tool.clang]` | 500 | 356.763 |
| `packages/sdk-500-used-3 [total]` | 500 | 2707.789 |
<!-- /generated:perf-metrics -->
