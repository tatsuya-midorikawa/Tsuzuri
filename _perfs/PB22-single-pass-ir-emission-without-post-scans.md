# PB22: 巨大 LLVM IR 文字列に対する多重後処理スキャンの出力時統合

| 項目 | 内容 |
| --- | --- |
| ID | PB22 |
| 分類 | ビルド速度・メモリ（`emit` 段後半の巨大文字列再確保・多重全文スキャンの除去） |
| 優先度 | P3 |
| 規模 | M（`driver.rs` と `llvm.rs` で事後的に行っているテキスト書き換え・スキャンを `EmitOptions` / 生成時の直接出力へ統合する） |
| 依存 | [PB03](_completed/PB03-llvm-handoff.md), ([PB10](_completed/PB10-parallel-llvm-emit-and-direct-units.md)) |
| 後続 | – |
| 関連 | [PM02](_completed/PM02-closure-representation.md), [M19](../_features/_completed/M19-macos-trap-report-os-log.md), [PB24](_completed/PB24-windows-host-build-velocity-parity.md), [PB15](_completed/PB15-deduplicate-identical-generated-functions.md) |
| 状態 | todo |
| 起票 | 2026-11-30（PB09〜PB16 に続く追加ビルド律速調査に基づく起票） |
| 承認 | 不要（最終的な LLVM IR 文字列を現行の後処理通過後と **1 byte 単位で完全一致** させる内部リファクタリング・高速化） |
| 改善する劣位 | `src/driver.rs:4943-5025` および `src/llvm.rs` 末尾では、`emit_*` が数十 MB の LLVM IR `String` を組み立てた **後** に、`without_closure_inlining`・`windows_abi`・`with_codeview`・`darwin_report`・`with_wasm_heap_limit`・`with_wasi_host`・`with_net_imports`・`with_wasm_gpu_host`・`with_vector_alignment`・`unique_declarations`・`RuntimeSymbols::collect`（さらに `text.insert_str(0, ...)` による 40 MB 全バイト前方シフト）が直列に連なっており、そのたびに数十 MB の全文行走査と新しい `String` のヒープ再確保（ピーク RSS 倍増）を繰り返している |
| 手本にする既存実装 | 生成オプション構造体: `src/llvm.rs` の `EmitOptions`・`Instrumentation`。使用ランタイム記号の判定: `src/runtime_cache.rs` の `RuntimeSymbols::collect`。後処理群: `src/llvm.rs` の `without_closure_inlining`・`darwin_report`・`with_vector_alignment`、`src/llvm_abi.rs` の `windows_abi`、`src/llvm_debug.rs` の `with_codeview` |
| 主な影響ファイル | `src/llvm.rs`, `src/llvm_abi.rs`, `src/llvm_debug.rs`, `src/runtime_cache.rs`, `src/driver.rs`, `tests/llvm_handoff.mjs`, `docs/architecture.md`, `docs/benchmarks.md`, `_perfs/README.md` |
| 計測対象 | 合成 1,000・3,000 モジュール（native macOS / Linux / Windows ABI、および wasm32 / WASI）の `--emit llvm` / `build` における `emit` 段の壁時計時間・CPU 時間・最大 RSS |

## 実装者向け早見

- 範囲: 生成完了後の巨大 `String` に対して行っている事後文字列書き換え・全文検索を、`emit_program` の出力時点（および `Globals` / `intrinsics` 構築時点）での **1 パス直接出力** に置き換える。出力される最終 IR は現行と **1 byte 単位で同一** に保つ。
- 現状の具体的な無駄（`src/driver.rs`・`src/llvm.rs` で確認済み）:
  1. **`text.insert_str(0, "; wasm-feature: ...\n")`**（`src/driver.rs:4987-4998`）: 40 MB の `String` の先頭オフセット 0 に文字列を挿入しており、40 MB 全体を `memmove` している（ヘッダー出力時に先頭へ書けば 0 コスト）。
  2. **`without_closure_inlining`**（`src/driver.rs:4950`）: `-O0` / `-Os` / `-Oz` のたびに IR を行走査して `alwaysinline` を剥がした新しい `String` を再確保している（最初から `EmitOptions.inline_known_closures: bool` を渡せば再確保ゼロ）。
  3. **`darwin_report`**（`src/driver.rs:4970`）・**`with_wasm_heap_limit`**・**`with_wasi_host`**・**`with_net_imports`**・**`with_wasm_gpu_host`**: 埋め込みランタイム断片（数 KB の固定 `.ll`）に対する置換のために 40 MB のプログラム本体を含む全文 `text` を走査・複製している（連結 **前** の数 KB のランタイム断片だけに適用してから末尾に `push_str` すれば走査量が 1/5,000 になる！）。
  4. **`RuntimeSymbols::collect(&text)`**（`src/driver.rs:5014`）と `add_objc_libraries(&text)`: 既に `emit_program` 内の `builtins` / `intrinsics` / `globals` がどのランタイム宣言を出したか完全に知っているにもかかわらず、完成した 40 MB テキストをもう一度頭からスキャンしている。
  5. **`with_vector_alignment`**（PB03 D8 の `sample` で 3,000 モジュール `emit` 全体の 4.4% を消費）: ユーザー生成コード部分は最初から正しい `align` を付けて出力し、埋め込み `numeric.ll` 側は `OnceLock` で 1 度だけ変換しておけば毎回の全行走査が消える。
  6. **`debug_assert!(duplicate_declarations(&text).is_empty(), ..., duplicate_declarations(&text))`**: デバッグビルドでは `duplicate_declarations` を評価式の外でもう一度フォーマット引数用に書く形を避け、1 回変数に束縛する。
- 最初に読む: ① `src/driver.rs:4940-5035` ② `src/llvm.rs` の `emit_program` 末尾（ランタイム断片連結と `unique_declarations`・`with_vector_alignment`） ③ `src/runtime_cache.rs` の `RuntimeSymbols::collect`。

## 目的

大規模プロジェクト（数十 MB の LLVM IR）における `emit` 段後半の無駄なヒープ再確保（40 MB × 数回）と全文行走査をなくし、`emit` の CPU 時間とコンパイラのピーク RSS を削減する。特に `PB10` で関数本体の生成が並列化された後、Amdahl の法則で相対比率が跳ね上がる「直列の後処理パス」を事前に潰す。

## 着手条件と停止条件

### 着手条件

- `PB03` が `done` であること。
- 手順 1 で `examples/`・`benchmarks/`・`tests/fixtures/` 全プロジェクトの全構成（native `-O0`/`-O3`/`-Os`、macOS exe、Windows target `--target x86_64-pc-windows-msvc`、wasm32、WASI、`--wasm-feature simd128|tail-call|webgpu|net`）の出力 IR を保存していること。

### 停止条件

- **S1**: 変更前と変更後で、いずれかの構成の最終 IR（Clang に渡る `text` および `--emit llvm` の出力）に 1 byte でも差が出る。
- **S2**: Rust の公開テスト API（`llvm::emit` 等を直接呼ぶ単体テスト）の戻り値が変わってしまう（既存のヘルパー関数自体は単体テスト互換のため残すか、内部で同じオプションを通すこと）。

## 現状と計測

- [benchmarks.md](../docs/benchmarks.md#llvm-への受け渡しpb03第3フェーズ2026-10-16) のプロファイル（合成 3,000 モジュール、IR 112 MB）では、`emit` 標本 978 件のうち `with_vector_alignment` だけで 131 件（約 13.4%）、`RuntimeSymbols::collect` が 34 件を占めており、さらにその後 `driver.rs` 側で `-O0` の `without_closure_inlining` や macOS の `darwin_report`、WASM の各種 `with_*` が 112 MB 文字列を複製している。
- 40〜112 MB の `String` を `replace` / 行再結合で作り直す瞬間には「変換前 112 MB ＋ 変換後 112 MB」が同時に生存するため、コンパイラのピーク RSS をそのまま 100 MB 単位で押し上げている。
- 2026-12-03 追記（[PB15](_completed/PB15-deduplicate-identical-generated-functions.md)）: `-O1` 以上の `llvm::deduplicate_generated_functions` も、`emit` の直後に IR のテキストを解析する後処理である。同一の生成関数がないプログラムでは、この解析（`llvm_split::parse`）がパスの時間の大半を占め、合成 7.6 MB の IR で `emit` 段の 3% という PB15 の目標に届かなかった（実測値は [benchmarks.md](../docs/benchmarks.md#pb15-同一生成関数の統合)）。emitter が関数ごとの名前・リンケージ・本文の範囲を渡せば解析は不要になるので、出力時の統合の対象に含める。

### 着手前のレビュー（2026-12-05、`main` の `385b46f5`）

上の記述は起票時（2026-11-30）のもので、次の点が今のコードと違った。実装はこの確認に基づく。

- 後処理の並びは `src/driver.rs` の `build_complete` の 4152〜4250 行にある（起票時の 4940〜5035 行ではない）。
- `without_closure_inlining` は、PB10 の後、通常の経路（`emit_with_closure_inlining`）と native の実行ファイル・object の経路（`emit_native_build_with_inlining`）では emitter が属性を書かない形になっていた。後処理が残るのは、`-g`・`--trap-info` の `--emit llvm`、`--trap-mode return`、`Domain.run` を持つプログラムの `-O0`・`-Os`・`-Oz` だけだった。
- `with_vector_alignment` が全行を作り直すのは、埋め込みの `numeric.ll` ではなく文字列ランタイム `string_v128.ll`（`<16 x i16>`・`<8 x i32>`）のためで、文字列を使う native のプログラムはすべて該当する。その load／store は `align 2` を明示済みなので、作り直しは毎回同じテキストを複写していた（合成 1,000 モジュールの `--emit llvm -O0` で 35 MB）。
- `RuntimeSymbols::collect` は、`emit_program_in_sections` がランタイムの断片を選ぶために 1 回、ドライバーがリンクの判断のために 1 回、どちらもほぼ全文に対して走っていた。`add_objc_libraries` は `collect` ではなく、`llvm::uses_objc` の 1 つの文字列の検索（module flag）である。
- `darwin_report` は複写せず `replace_range` で書き換えていたが、`matches().count()` と宣言ごとの `lines().any()` で全文を 3 回読んでいた。`with_wasi_host` は全文を 3 回、`with_wasm_gpu_host` は GPU を使うとき最大 7 回、`with_net_imports`・`with_switching_net_imports`・既定でない `with_wasm_heap_limit` は 1 回複写していた。
- チケットに挙がっていない全文の作り直しが 1 つあった。`tz_math_` の関数を使うプログラムで、`emit_program_in_sections` が重複する `declare` を除くために全行を `lines().join()` していた。

## 変えてはいけない意味

- すべてのターゲット・最適化レベル・`--emit` モードにおける最終 IR 文字列（byte 単位で 100% 同一）。
- `RuntimeSymbols` が検出する使用ランタイム記号集合と、そこから決まるリンクフラグ（`-pthread`・`-ldl`・`-lws2_32`・`-lbcrypt`・Objective-C フレームワーク等）。

## 仕様

### 前提とする他チケットのインターフェース

- `PB03`: `RuntimeSymbols`・`unique_declarations`。
- `PB10`（弱依存）: `PB10` と前後どちらで入れても競合しないよう、`EmitOptions` へのフラグ集約とランタイム断片単位の変換として設計する。

### 後続に提供するインターフェース

- `llvm::EmitOutput` が `ir: String` とともに `runtime_symbols: RuntimeSymbols` を直接返せるインターフェース（テキスト再スキャン不要）。

## 設計

1. **先頭予約と `insert_str(0, ...)` の廃止**:
   - WASM feature コメントヘッダーは `output` バッファの先頭に最初から書き込む。
2. **生成時フラグ化**:
   - `EmitOptions` に `inline_known_closures: bool`（既定 `true`、driver が native の非 `O1..O3` で `false` を設定）を追加し、`without_closure_inlining` の全文再構築を省く。
3. **ランタイム断片への局所適用**:
   - `darwin_report`・`with_wasm_heap_limit`・`with_wasi_host`・`with_net_imports`・`with_wasm_gpu_host` は、ユーザー関数の IR ではなくランタイム `.ll` 断片の定義／宣言だけを書き換える処理である。したがって 40 MB の `output` に連結する **前** の小さなランタイム文字列（数 KB）に対して適用してから `unique_declarations` 付きで連結する。
4. **`with_vector_alignment` の事前適用**:
   - 埋め込みの `numeric.ll` / `math.ll` に対する変換結果は `OnceLock<String>` にキャッシュし、ユーザーコード側の SIMD load/store は最初から該当アライメントで出力する。
5. **`RuntimeSymbols` の構造的収集**:
   - 出力した宣言集合と連結したランタイムから直接 `RuntimeSymbols` を構築する（`debug_assert_eq!` で `RuntimeSymbols::collect(&text)` と一致することを全テストで常時検証する！）。

## 実装手順

1. **変更**: なし（ベースライン IR と時間・RSS の保存）。**内容**: 合成 1,000 モジュールの native（`-O0`・`-O3`）・Windows target・wasm32（通常・WASI・features）の最終 IR と `emit` 時間・ピーク RSS を `target/perf/PB22-before/` に記録する。**確認**: 全構成の SHA-256 を控える。
2. **変更**: `src/llvm.rs`・`src/driver.rs`。**内容**: WASM ヘッダー先頭出力、`inline_known_closures` オプション化、ランタイム断片への局所変換、`OnceLock` による埋め込みランタイム整列化を実装する。**確認**: 全ベースライン構成の最終 IR が **1 byte の差もなく SHA-256 一致** すること、T0・T1 通過。
3. **変更**: `src/runtime_cache.rs`・`src/llvm.rs`・`src/driver.rs`。**内容**: `RuntimeSymbols` の直接返却と `debug_assert_eq!` 検証を実装する。**確認**: T1 および `tests/llvm_handoff.mjs`・`tests/targets.mjs` 通過。
4. **変更**: `docs/architecture.md`・`docs/benchmarks.md`・`_perfs/README.md`。**内容**: 1,000 / 3,000 モジュールでの `emit` 時間とピーク RSS の変化を記録する。**確認**: T2 の全チェック通過。

## テスト計画

- **全構成 byte 完全一致テスト**: native（macOS / Linux / Windows target）×（`-O0` / `-O3` / `-Os` / `-g` / `--trap-info`）および wasm32（standalone / WASI / SIMD / tail-call / net / webgpu）のすべてで、Clang に渡る IR が変更前と `cmp` で完全一致すること。
- **`RuntimeSymbols` 等価アサーション**: デバッグビルドの全 E2E スイート実行中、`RuntimeSymbols::collect(&text)` との `debug_assert_eq!` が 1 度も失敗しないこと。

## ドキュメント

- `docs/architecture.md`: IR 生成とターゲット変換の段構成を更新する。
- `docs/benchmarks.md`: 大規模モジュールでの `emit` 段時間と最大 RSS の比較を記録する。

## 受け入れ条件

- 合成 1,000 モジュールの native `-O0`（`without_closure_inlining` + `darwin_report` 通過）および wasm32 ビルドにおいて、巨大 IR `String` の事後全文クローン回数が **0 回** になり、ピーク RSS と `emit` 時間が改善すること。
- すべての既存構成で最終 IR が 1 byte 単位で一致すること。
- T1・T2 がすべて通ること。

## 落とし穴

- **ユーザーコード内の `@tsuzuri_*` 直接 `extern` 宣言**: ユーザーが `extern def` でランタイムと同じ接頭辞のシンボルを書いた場合でも `RuntimeSymbols` が食い違わないよう、宣言テーブル全体をソースにして `RuntimeSymbols` を作ること（`debug_assert_eq!` が網羅的に保証してくれる）。

## 対象外

- Windows ABI の構造体ラッパー変換 `windows_abi` 自体の全面書き換え（必要なら別段で行い、まずは全ターゲット共通の多重パスとランタイム断片置換から解消する）。

## 決定事項

- **D1（既定案）**: 出力 IR の 1 byte 完全一致を維持する。既存の単体テストが直接呼ぶ変換関数（`llvm::with_wasm_heap_limit` 等）は関数として残し、driver のパイプラインでは小さなランタイム断片または初期生成時に適用する。
- **D2（委任で決定、2026-12-05）**: `darwin_report` と wasm の後処理（heap の上限、WASI、Net の import、JSPI の Net、GPU host）は、emitter に移さず、ドライバーの後処理のまま「書き換える行を検索で見つけて、その場で書き換える」形にする（`*_in_place`）。理由: 書き換える行は emitter の複数の場所（宣言の集合、ランタイムの断片、trap の計装、テストランナー）から出て、JSPI の Net は最終テキストの末尾に wrapper を足すので、emitter に移すと出力の位置を保つための受け渡しが増える。書き換える宣言とランタイムの断片はテキストの末尾近くにあり、`replace_range` を後ろから行えば動くのはその後ろだけになる。全文の複写はなくなり、残る読み取りは有効な後処理ごとの 1 回の文字列検索（memchr 相当）である。
- **D3（委任で決定、2026-12-05）**: WebAssembly の注記の行と closure の `alwaysinline` の省略は、`EmitOptions` の欄ではなく、ドライバーだけが渡す `llvm::Finish`（`suppress_closure_inlining` と `WasmNotes`）で emitter に伝える。理由: `EmitOptions` は 90 か所で組み立てる公開の型で、ライブラリの入口（`emit`・`emit_with_options` など）の出力を変えないことが S2 の条件だから。既存の公開関数は `Finish::default()` で新しい `*_finished` 関数を呼ぶ。
- **D4（委任で決定、2026-12-05）**: `RuntimeSymbols` は、emitter が `emit_program_in_sections` で集めた集合を、後から足すランタイムの断片と宣言の名前で更新して返す（`EmitOutput::runtime_symbols`、`emit_finished`）。名前を足す・消す処理（trap の計装、`@cpu` の版、wasm のスタック検査、tzroutine を起動するプログラムの probe と blocking extern、PB15 の統合、Windows の変換）を通ったテキストは `None` にして、ドライバーが従来どおりテキストから集める。デバッグビルドのコンパイラは、持ち越した集合がテキストから集めた集合と一致することを毎回 `assert_eq!` で検査する（設計 5 の `debug_assert_eq!`）。
- **D5（委任で決定、2026-12-05）**: 2026-12-03 の追記にある PB15 の統合の解析（`llvm_split::parse`）は、このチケットでは扱わず [PB30](../PB30-dedup-without-reparsing-the-ir.md) に分ける。理由: 統合の入力は `emit_program` の後処理を通った後のテキストで、`limit_worker_inlining` が本文を変えるため emitter が書いた本文や位置は使えず、`Parsed` は関数の範囲のほかに大域変数・定数・属性グループ・メタデータを要する。出力を変えずに解析を省くには後処理の構成から変える必要があり、規模が M を超える。
- **D6（委任で決定、2026-12-05）**: `add_objc_libraries`（`uses_objc`）と `add_com_libraries`（`uses_com_ole32`）の文字列の検索は残す。どちらも 1 つの文字列を探すだけで複写はなく、名前の集合で置き換えると注釈や文字列定数の中の一致の扱いが変わる。
- **D7（既定案）**: `windows_abi`・`with_codeview`・`with_cfguard`・`with_exported_allocator` は変えない（対象外の記載のとおり）。Windows の経路では名前の集合を持ち越さない。
