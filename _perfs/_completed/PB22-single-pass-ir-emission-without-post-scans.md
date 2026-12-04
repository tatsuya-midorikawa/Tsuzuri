# PB22: 巨大 LLVM IR 文字列に対する多重後処理スキャンの出力時統合

| 項目 | 内容 |
| --- | --- |
| ID | PB22 |
| 分類 | ビルド速度・メモリ（`emit` 段後半の巨大文字列再確保・多重全文スキャンの除去） |
| 優先度 | P3 |
| 規模 | M（`driver.rs` と `llvm.rs` で事後的に行っているテキスト書き換え・スキャンを `EmitOptions` / 生成時の直接出力へ統合する） |
| 依存 | [PB03](PB03-llvm-handoff.md), ([PB10](PB10-parallel-llvm-emit-and-direct-units.md)) |
| 後続 | – |
| 関連 | [PM02](PM02-closure-representation.md), [M19](../../_features/_completed/M19-macos-trap-report-os-log.md), [PB24](PB24-windows-host-build-velocity-parity.md), [PB15](PB15-deduplicate-identical-generated-functions.md) |
| 状態 | done（2026-12-05。後処理の全文の複写をなくし、名前の集合を持ち越した。PB15 の統合の解析は [PB30](../PB30-dedup-without-reparsing-the-ir.md) に分けた（D5）） |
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

- [benchmarks.md](../../docs/benchmarks.md#llvm-への受け渡しpb03第3フェーズ2026-10-16) のプロファイル（合成 3,000 モジュール、IR 112 MB）では、`emit` 標本 978 件のうち `with_vector_alignment` だけで 131 件（約 13.4%）、`RuntimeSymbols::collect` が 34 件を占めており、さらにその後 `driver.rs` 側で `-O0` の `without_closure_inlining` や macOS の `darwin_report`、WASM の各種 `with_*` が 112 MB 文字列を複製している。
- 40〜112 MB の `String` を `replace` / 行再結合で作り直す瞬間には「変換前 112 MB ＋ 変換後 112 MB」が同時に生存するため、コンパイラのピーク RSS をそのまま 100 MB 単位で押し上げている。
- 2026-12-03 追記（[PB15](PB15-deduplicate-identical-generated-functions.md)）: `-O1` 以上の `llvm::deduplicate_generated_functions` も、`emit` の直後に IR のテキストを解析する後処理である。同一の生成関数がないプログラムでは、この解析（`llvm_split::parse`）がパスの時間の大半を占め、合成 7.6 MB の IR で `emit` 段の 3% という PB15 の目標に届かなかった（実測値は [benchmarks.md](../../docs/benchmarks.md#pb15-同一生成関数の統合)）。emitter が関数ごとの名前・リンケージ・本文の範囲を渡せば解析は不要になるので、出力時の統合の対象に含める。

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

- [x] 合成 1,000 モジュールの native `-O0`（`without_closure_inlining` + `darwin_report` 通過）および wasm32 ビルドにおいて、巨大 IR `String` の事後全文クローン回数が **0 回** になり、ピーク RSS と `emit` 時間が改善すること。全文の複写は 0 回になった（`without_closure_inlining` は emitter に移り、`darwin_report` と wasm の後処理はその場の編集。`--trap-mode return`・`Domain.run` と、PB15 の統合が走る `-Os`・`-Oz` の `--trap-info` だけは、後で属性を外す複写が残る。D8）。`emit` は native `-O0` で 6.1% 短くなった。既定の wasm32 の WASM はもともと全文の複写が無く、差は揺れの範囲だった。ピーク RSS はフロントエンドが決めるので 1,000 モジュールでは変わらず、3,000 モジュールで 60〜77 MiB 小さくなった（「計測」）。
- [x] すべての既存構成で最終 IR が 1 byte 単位で一致すること（262 プロジェクト × 43 構成、12,416 ファイル）。
- [x] T1・T2 がすべて通ること。

## 実装と検証（2026-12-05）

### 実装

- `llvm::Finish`（D3）: ドライバーが `suppress_closure_inlining` と `WasmNotes` を渡す。closure の `alwaysinline` の省略を `emit_with_debug_info_finished`・`emit_with_trap_info_finished` にも広げた。ただし PB15 の統合が走る `-Os`・`-Oz` の `--trap-info` は、従来どおり属性を付けて出力し、統合の後に `without_closure_inlining` で外す。`--trap-mode return` と `Domain.run` の経路は PB22 の前のままにした（D8）。`; wasm-feature: …` の行は `emit_program_in_sections` が出力の先頭に書き、`insert_str(0, …)` をなくした。trap の site の番号の付け方（`TrapNumbering`）を決める IR の大きさからは、注記の分を引く（設計 1・2）。
- `with_vector_alignment` は、1 行に多数の一致がある長い定数でもその行を 1 回だけ読む（2 回目のレビュー）。
- `EmitOutput` の公開の欄は変えず、ドライバーへの名前の集合は crate 内の型 `llvm::Tracked`（`(EmitOutput, Option<RuntimeSymbols>)`）で返す。
- その場の編集（D2）: `darwin_report_in_place`・`with_wasm_heap_limit_in_place`・`with_wasi_host_in_place`・`with_net_imports_in_place`・`with_switching_net_imports_in_place`・`with_wasm_gpu_host_in_place`。書き換える行を記号や定数の検索（`match_indices`）で見つけ、後ろから `replace_range` で書き換える。共通の部品は `lines_holding`・`replace_ranges`・`remove_all`・`has_line`（`lines().any()` と同じ判定）。テストが呼ぶ従来の関数（`darwin_report`・`with_net_imports`・`with_wasm_heap_limit`・`with_wasm_gpu_host`）は、その場の編集を呼ぶ形で残した（D1）。
- `with_vector_alignment`（設計 4）: 6 つのベクトル型を検索して当たった行だけに `aligned_access` をかけ、書き換える行がなければテキストをそのまま返す。当たった行が名前付き型の定義なら、従来の全行の処理（`with_vector_alignment_by_lines`）に回す。`OnceLock` で断片を前処理する案は、断片の load／store が境界を明示済みで書き換えが起きないので採らなかった。
- `tz_math_` の重複する `declare` の除去（`without_repeated_declarations`）: `declare ` を検索して重複した行だけを後ろから消す。`\r` を含むか末尾が改行でないテキストは従来の `lines().join()` を通す（結果を変えないため）。
- `RuntimeSymbols`（設計 5、D4）: `emit_program_in_sections` が文字列・heap のランタイムと後から足す宣言の名前を集合に加えて返し、`emit_program_tracked`・`EmitOutput::runtime_symbols`・`emit_finished` がドライバーまで運ぶ。ドライバーは `darwin_report_in_place`・JSPI の Net・GPU host・`wasm.ll` の名前を加え、デバッグビルドでは `assert_eq!` でテキストから集めた集合と比べる。重複する `declare` の `debug_assert!` は、`duplicate_declarations` を 1 回だけ評価する（設計 6）。

### 検証

- IR の同一性: `examples/`・`tests/fixtures/`・`benchmarks/` の 262 プロジェクトを 43 の構成でビルドし、`--emit llvm` の出力と、`TSUZURI_CLANG` に置いた wrapper が写した Clang への入力の IR を、変更前（`main` の `385b46f5` の release）と比べた。構成は native の `--emit llvm`（`-O0`・`-O3`・`-Os`・`-Oz`・`-g`・`-O3 -g`・`--trap-info`・`--trap-mode return`、Windows と Linux の target の `-O0`・`-O3`）、実行ファイル（`-O0`・`-O3`・`-Os`・`-g`・`--trap-info`・キャッシュあり `-O3`）、`--emit object`（`-O0`、`TSUZURI_CODEGEN_UNITS=split`、`--trap-mode return`）、`--emit shared`、wasm32 の `--emit llvm`（`-O0`・`-O3`・`-g`・`--trap-info`・`simd128`・`tail-call`・両方・両方と `--trap-info`・`simd128` と `-g`・`jspi`・`jspi` と `net`・`webgpu`・上限 64 MiB と 3 GiB）、wasm32 の WASM（`-O0`・キャッシュあり `-O3`・WASI・threads・`simd128` と `tail-call`）、WASI の object、wasm64（既定と 8 GiB）。変更後のデバッグビルドと最終の状態の release のどちらでも、11,266 ビルド・12,416 ファイルがすべて同一だった（失敗するビルドは前後で同じ終了状態と診断。Clang の一時 object の乱数名と、同じプロジェクトを並行に書いた知識グラフの警告は比較から除いた）。デバッグビルドの `assert_eq!`（名前の集合）と重複する `declare` の検査は、どのビルドでも失敗しなかった。
- レビューの指摘（D8）の後、`--emit llvm` の `-Os`・`-Oz` と `--trap-info`、`-Os` と `--trap-mode return`、実行ファイルの `-Oz` を構成に足し、影響する 19 の構成を変更後のデバッグビルドで比べ直した（4,978 ビルド・7,481 ファイルがすべて同一）。2 回目のレビューの修正の後も、`--trap-mode return` と実行ファイルの 7 構成（1,834 ビルド・1,094 ファイル）が同一だった。
- 単体テスト: `finished_emission_matches_the_passes_it_replaces`（`Finish` の各経路が従来の後処理と同じテキストと名前の集合を返し、`TrapNumbering` を決める大きさが注記を含まない）、`tests/polymorphism.rs` の `the_size_levels_keep_the_worker_attribute_until_after_the_merge`（D8）、`only_the_lines_of_wide_vectors_are_read`（検索の版と全行の版が同じ）、`line_searches_agree_with_lines`、`repeated_declarations_leave_once`（従来の実装と比べる）、`switching_net_imports_keep_the_names_of_the_text`、`gpu_host_edits_the_declarations_in_place`、`darwin_trap_report_asks_the_runtime` への名前の集合の検査の追加。
- T2: `cargo clippy --workspace --all-targets -- -D warnings`、`cargo nextest run --locked --workspace`（4,068 件が成功、4 件は既定で省略）、`node tests/llvm_handoff.mjs`・`node tests/targets.mjs`（dev のコンパイラ）、`node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs`、`node tests/repo_kb.mjs` が通った。

### 計測

| 対象と構成 | `emit` 前 | `emit` 後 | 差 | 最大 RSS 前 → 後 |
| --- | ---: | ---: | ---: | ---: |
| 1,000 モジュール、実行ファイル `-O0` | 2,074.6 ms | 1,947.6 ms | −6.1% | 737.7 → 747.7 MiB |
| 1,000 モジュール、`--emit llvm -O0`（IR 35 MB） | 1,955.2 ms | 1,814.5 ms | −7.2% | 741.9 → 738.1 MiB |
| 1,000 モジュール、`--emit llvm -O3` | 2,030.2 ms | 1,948.6 ms | −4.0% | 748.3 → 757.0 MiB |
| 1,000 モジュール、wasm32 の WASM `-O0` | 1,720.4 ms | 1,713.0 ms | −0.4% | 2,301.3 → 2,300.5 MiB |
| 1,000 モジュール、wasm32 の `--emit llvm -O0 --wasm-feature simd128` | 1,742.8 ms | 1,597.4 ms | −8.3% | 793.2 → 759.2 MiB |
| 3,000 モジュール、`--emit llvm -O0`（IR 105 MB） | 5,544.9 ms | 5,156.0 ms | −7.0% | 2,080.3 → 2,020.0 MiB |
| 3,000 モジュール、実行ファイル `-O0` | 6,031.5 ms | 5,716.7 ms | −5.2% | 2,099.1 → 2,022.5 MiB |

- 条件: Apple M1 Max（10 コア）、macOS 27.2.1、Apple Clang 21.0.0、release のコンパイラ（前は `main` の `385b46f5`、後は PB22 のブランチ）。PX03 の合成プロジェクト（`benchmarks/build/generate.mjs`）を `--no-cache --no-kg` でビルドし、2 つのコンパイラを交互に 1,000 モジュールは 5 回ずつ、3,000 モジュールは 3 回ずつ走らせた中央値。`emit` は `TSUZURI_TIME_PASSES=1` の段の時間、最大 RSS は `/usr/bin/time -l` の値（Clang・wasm-ld の子プロセスを含む）。機械は他の作業と共有で、1 分の load average は計測の開始時 37、終了時 14 だった。共有 CI に速度の合否の閾値は置かない。
- 縮んだのは、文字列を使う native のプログラムと `simd128` の wasm32 で毎回 IR の全行を作り直していた `with_vector_alignment` と、ドライバーの `RuntimeSymbols::collect` の分と見ている（段の中の内訳は測っていない）。既定の wasm32 の WASM は、文字列ランタイムが 256-bit ベクトルを持たず（`string_scalar.ll`）、全文の複写がもともと無かったので、差は揺れの範囲である。
- 最大 RSS は、フロントエンドの段（検査・特殊化）が決めるので、`emit` の IR の複写が 1 つ減っても 1,000 モジュールでは揺れの範囲だった。3,000 モジュール（IR 105 MB）では 60〜77 MiB 小さくなった。
- 知識グラフを書くビルド（`--no-kg` なし）では、2 つのコンパイラを交互に走らせると、コンパイラの識別が変わるたびに知識グラフを作り直し、最大 RSS と全体の時間がそれに支配された（`emit` 以外の差）。上の表はそれを除くために `--no-kg` で測った。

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
- **D8（委任で決定、2026-12-05、PR #212 のレビュー）**: 次の経路は、emitter が属性を付けたまま出力し、ドライバーが後で `without_closure_inlining` で外す（PB22 の前と同じ）。① PB15 の統合が走る `-Os`・`-Oz` の、native の実行ファイルと object 以外の `--trap-info`。`limit_worker_inlining` は参照が 1 つの worker だけに `alwaysinline` を残し、統合はその違いも比べるので、出力時に外すと本文の同じ 2 つの worker が統合されて IR が変わる（`--emit llvm --trap-info -Os` で lambda の定義が 2 → 1 になる例をレビューが指摘し、再現した。`tests/polymorphism.rs` の `the_size_levels_keep_the_worker_attribute_until_after_the_merge`）。② `--trap-mode return` と `Domain.run`（最適化の水準によらない）。`cpu::multiversion` が `@cpu` の関数の lambda を引用符付きの名前（`@"tz.fn.$lambda.N.cpu.avx2"`）で複製し、`without_closure_inlining` はその属性を外さないので、出力時に外すと複製の属性が変わる（2 回目のレビューの指摘。x86-64 の CPU の水準でだけ複製が出るので、arm64 の手元では再現できない）。これらの経路だけは、属性を持つ全文の複写が 1 回残る。
