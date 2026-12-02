# PB10: LLVM IR 出力の関数単位並列化と直接 codegen unit 出力

| 項目 | 内容 |
| --- | --- |
| ID | PB10 |
| 分類 | ビルド速度（デバッグ再ビルド・リリースビルド共通の IR 生成段） |
| 優先度 | P1 |
| 規模 | L（Phase 1 は単一モジュール出力と byte 一致する関数単位並列 `emit`、Phase 2 は 40 MB 文字列結合と再構文解析を省く直接 `Unit` 出力） |
| 依存 | [PB04](PB04-parallel-frontend.md), [PB07](PB07-incremental-codegen.md) |
| 後続 | ([PB13](PB13-parallel-thinlto-and-lto-cache.md)) |
| 関連 | [PB03](PB03-llvm-handoff.md), [PB09](PB09-fast-backend-unit-cache.md), [PB15](../PB15-deduplicate-identical-generated-functions.md) |
| 状態 | done（Phase 1–2） |
| 起票 | 2026-11-30（デバッグ再ビルド・リリースビルド律速の改善検討に基づく起票） |
| 承認 | 不要（Phase 1 は出力 IR をスレッド数に依らず現行と 1 byte 単位で一致させる純粋な並列化。Phase 2 も分割ビルドの内部受け渡しから中間テキスト結合・再解析を省くのみで、外部仕様・公開シンボル・意味論を変えない） |
| 改善する劣位 | `src/llvm.rs` の `emit_program` は文字列定数・メタデータ番号（`next_metadata`）・トラップ位置・`call_specialization` ワーカーが出力順で共有 `Globals` に積まれるため 1 スレッド直列で走り、合成 1,000 モジュールで約 1.0〜1.2 秒（`--emit llvm` 全体の約 38〜45%）を占める。さらに codegen unit 分割時は約 40 MB の単一 IR 文字列を作ってから `llvm_split.rs` で再度テキスト走査・分割しており、`split` 段の約 0.2 秒と二重の文字列確保を払っている |
| 手本にする既存実装 | 決定的な順序付き並列実行: `src/parallel.rs` の `ordered_for_each`（PB04）。関数単位の IR 生成器: `src/llvm.rs` の `FunctionEmitter`・`Globals`・`Specializations`。IR の unit 分割規則: `src/llvm_split.rs` の `split`。スレッド数不変性の検証: `tests/parallel_frontend.mjs` |
| 主な影響ファイル | `src/llvm.rs`, `src/llvm_debug.rs`, `src/llvm_facts.rs`, `src/call_specialization.rs`, `src/llvm_split.rs`, `src/driver.rs`, `src/driver/units.rs`, `tests/parallel_frontend.mjs`, `tests/codegen_units.mjs`, `docs/architecture.md`, `docs/benchmarks.md`, `_perfs/README.md` |
| 計測対象 | `benchmarks/run-frontend.mjs` および PX03 の合成 200・1,000 モジュールと `examples/` における `emit` 段・`split` 段の壁時計時間、CPU 時間、最大 RSS（`TSUZURI_THREADS=1,2,4,8`） |

## 実装者向け早見

- 範囲: `src/llvm.rs` の関数ループ（`for id in order { FunctionEmitter::new(...).emit() ... }`）をマルチスレッド化し、さらに codegen unit 分割経路（PB07 / PB09 / PB13）では単一巨大文字列の構築と `llvm_split` のテキスト再スキャンを省ける構造化出力を用意する。
- なぜ PB04 D9 では直列のまま残されたか: `FunctionEmitter` が `&mut Globals`・`&mut BTreeSet<String>`（`builtins` / `intrinsics`）・`&mut Specializations` を可変借用し、① `next_metadata` の連番採番、② 文字列・静的定数（`statics`）の初出登録、③ `traps::Marks` の連番登録、④ `call_specialization` のオンデマンド生成（予算 1,024 件）を行っていたため。
- どうすれば **1 byte も変えずに** 並列化できるか（Phase 1）:
  1. `Drain::DepthFirst` の `call_specialization` 計画（どの呼び出しがどの特殊化ワーカーを作るか、予算上限 1,024 まで）を、`order` に沿った軽量な事前パス（IR 文字列を作らない型付き IR 走査）で先に確定させる。
  2. 各関数（およびその closure wrapper・export wrapper・特殊化ワーカー）をワーカー上で独立した `LocalGlobals`（仮プレースホルダー `!__tz_meta_<local>` または相対メタデータ配列、ローカルな `builtins`/`intrinsics`/定数リスト）で生成する。
  3. 呼び出しスレッドの `ordered_for_each` コンシューマーが `order` 順に受け取り、`Globals.next_metadata` のベースオフセットを加算してメタデータ番号を確定させ、`statics`・`builtins`・`intrinsics`・`traps` を初出順に合流させる。
- 最初に読む: ① `src/llvm.rs:2440-2620`（`emit_program` の主ループ） ② `src/llvm.rs:3655-3760`（`Globals` の全フィールド） ③ `src/call_specialization.rs`（`Specializations` と `emit_workers`） ④ `src/parallel.rs`（`ordered_for_each`）。
- 触ってはいけない: 単一モジュール出力の IR 文字列（`TSUZURI_THREADS=1` と `8`、および変更前バイナリと **byte 単位で完全一致** させる）。

## 目的

デバッグ再ビルドとリリースビルドの双方で毎回必ず実行される `emit` 段（1,000 モジュールで約 1.0〜1.2 s）および分割ビルド時の `split` 段（約 0.2 s）をコア数に応じて短縮し、フロントエンド〜バックエンド受け渡しの直列ボトルネックを解消する。

## 着手条件と停止条件

### 着手条件

- `PB04` と `PB07` が `done` であること。
- 手順 1 のベースラインとして、現行 release コンパイラで `examples/`・`benchmarks/`・`tests/fixtures/`・合成 1,000 モジュールの `--emit llvm`（native / wasm32 × `-O0` / `-O3` / `-g` / `--trap-info`）を保存していること。

### 停止条件

- **S1**: Phase 1 で、`TSUZURI_THREADS=1` と `TSUZURI_THREADS=8` の出力 IR、または変更前コンパイラとの出力 IR に 1 byte でも差が出る（改善のために単一モジュール IR の採番規則を変えたくなった場合は、変更してよいか報告して判断を仰ぐ）。
- **S2**: `CheckedModule` や `Type` をワーカーから共有参照するために `Sync` でない内部可変性（`Rc` / `RefCell`）が残り、`Arc` への置換または事前構築で解消できない箇所が見つかった（なお `Globals` の `Rc<BTreeMap<...>>` 等は読み取り専用なので `Arc` または `&` 参照に置き換えられる）。
- **S3**: 小規模プロジェクト（`examples/hello`）の `emit` 時間が並列化オーバーヘッドで悪化する（PB04 と同様に関数数または推定サイズによる閾値を設けて 1 スレッド経路に逃がすこと）。
- **S4**: 最大 RSS の増加が合成 1,000 モジュールで +15% を超える（全関数の完成文字列を無制限に溜め込まず、チャンクまたは bounded キューでコンシューマーへ流すこと）。

## 現状と計測

- [PB04 完了記録](PB04-parallel-frontend.md) の計測（Apple M1 Max、合成 1,000 モジュール）では、`--emit llvm` の合計 3,247 ms のうち `emit` 段が **1,221 ms（37.6%）** を占め、`parse`・`check`・`ownership` が並列化された結果、最大の単一スレッド区間として残っている。
- [benchmarks.md](../../docs/benchmarks.md#llvm-への受け渡しpb03第3フェーズ2026-10-16) の `sample` プロファイル（合成 3,000 モジュール、IR 112 MB）では、`emit_with_options` の標本のうち約 60% が関数本体の生成（`FunctionEmitter`）、残りが後処理（`with_vector_alignment`、`RuntimeSymbols::collect`、`escape::recursive_functions`、`program_reach`）である。
- さらに `TSUZURI_CODEGEN_UNITS=split` では、`emit` が約 41.6 MB の単一 `String` を生成した後、`llvm_split::split` がそれを再度トークン走査して約 1,019 個の `Unit` `String` を作り直している（1,000 モジュールで `split` 段 211 ms ＋ メモリ二重確保）。

## 変えてはいけない意味

- Phase 1 における単一モジュール出力（`--emit llvm`、および分割しないすべてのビルド）の IR テキスト（byte 単位で同一）。
- デバッグ情報（`!DIFile`・`!DISubprogram`・`!DILocation`・型の DWARF メタデータ）の構造と検証結果（`llvm-dwarfdump --verify`）。
- `--trap-info` のサイト番号（単一モジュールの通し番号・分割時の `TrapNumbering::Stable` の両方）と `<output>.trap.json` の内容。
- debug ビルド時の `emitted_copies` 検査（A15 D5 の `check_copy_inventory`）。

## 仕様

### 前提とする他チケットのインターフェース

- `PB04`: `src/parallel.rs` の `Parallelism`・`ordered_for_each`。
- `PB07`: `src/llvm_split.rs` の `Unit`・安定名ハッシュ規則・定数／メタデータの unit 別複写規則。

### 後続に提供するインターフェース

- `PB13`（並列 ThinLTO）および `PB09`（`--backend fast` unit キャッシュ）が、巨大な単一 IR 文字列を経由せず決定的な `Vec<Unit>` を直接受け取れる API `llvm::emit_units(...) -> Result<Option<EmittedUnits>, Diagnostic>`（Phase 2）。

### Phase 分割

| Phase | 内容 |
| --- | --- |
| Phase 1 | `emit_program` の関数本体・ラッパー生成を `ordered_for_each` で並列化し、単一モジュール IR を byte 単位で維持したまま `emit` 段を高速化する |
| Phase 2 | 分割対象ビルド向けに、最初から構造化された関数・定数・宣言レコードを保持して直接 `Vec<Unit>` を組み立てる経路を追加し、巨大単一 `String` の結合と `llvm_split` のテキスト再パースを省く |

## 設計

### Phase 1: 関数単位並列 `emit` と決定的マージ

1. **事前決定パス（直列・軽量）**:
   - `emitted`・`order` を求めた後、`Drain::DepthFirst` の場合は型付き IR 上で `call_specialization` が生成する特殊化ワーカーの一覧と生成位置（どの親関数の直後に出すか）だけを確定する。このパスは文字列フォーマットを行わないため数 ms で終わる。
   - `-g`（`DebugContext`）有効時は、並列化が複雑な場合まず `-g` なし経路（通常の `-O0`・`-O3`・`--trap-info`）を並列化し、`-g` 付きも型 DWARF の事前登録またはローカル断片マージで対応する（`-g` のみを直列に残すか並列化するかは手順 1 のプロファイルで決める。D2）。
2. **ワーカー出力 `EmittedFunctionChunk`**:
   - 各ワーカーは共有不変の `&CheckedModule` と読み取り専用の `&SharedEmitConfig`（`recursive_functions`・`tail_groups`・`user_drops: Arc<...>`・`main_thread: Arc<...>` 等）だけを読む。
   - ワーカーが持つローカル状態:
     - 相対メタデータ定義 `local_metadata: Vec<String>`（本文中の参照はプレースホルダーまたはトークン位置リスト `Vec<(usize, u32)>` で記録し、マージ時に `base + local_id` を 1 パスで書き込む）
     - `builtins: BTreeSet<String>`、`intrinsics: BTreeSet<String>`
     - 参照した `recursive_types`・`shared_types`・`anchor_types`・`callbacks`・`objc_blocks`・`data_symbols`・`weak_checked_symbols`・`objc`・`statics`、およびフラグ（`spawns`・`waits`・`tzroutine`・`blocking_externs`・`main_thread_checked`）
     - トラップマークと `overflow` 記録、`#[cfg(debug_assertions)] emitted_copies`
3. **順序付きコンシューマーマージ**:
   - `ordered_for_each`（関数数が閾値、例: 64 関数未満なら 1 スレッドで既存経路と同一コスト）で `order` 順にチャンクを受け取り、メタデータ番号を `globals.next_metadata` から連番で確定して `output` へ追記する。
   - 静的定数 `statics` の初回定義のように「最初の出現関数で定義を出す」項目は、ワーカーに候補定義を持たせてコンシューマーが `globals.statics.insert(id)` が `true` の最初の 1 回だけ出力することで、出力順依存を 1 byte の狂いもなく再現する。

### Phase 2: 構造化チャンクからの直接 `Unit` 出力

- Phase 1 で関数ごとの `EmittedFunctionChunk`（関数名・所属モジュール・呼び出し先シンボル・参照定数・参照メタデータ）が既に構造化されていることを利用する。
- 分割ビルド（`TSUZURI_CODEGEN_UNITS=auto|split`、および後続の `PB09`・`PB13`）では、チャンクを 40 MB の単一 `String` に連結してから `llvm_split::parse` で行単位に再分解する代わりに、チャンク列から直接 SCC ハッシュ改名と `Unit` 組み立てへ渡す（後処理 `without_closure_inlining` や `traps::instrument` が必要な箇所はチャンク単位で適用し、未知の形を含む場合のみ従来の単一文字列フォールバックへ戻す）。

## 実装手順

1. **変更**: なし（ベースライン保存とプロファイル）。**内容**: 現行 release コンパイラで `examples/`・`benchmarks/`・`tests/fixtures/`・合成 200/1,000 モジュールの `--emit llvm` 全構成の IR と、`benchmarks/run-frontend.mjs` の `emit-llvm` 計測値を `target/perf/PB10-before/` に保存する。**確認**: ベースライン IR の SHA-256 一覧が記録される。
2. **変更**: `src/llvm.rs`・`src/call_specialization.rs`。**内容**: `Globals` 内の `Rc` を `Arc` に替え、共有不変設定 `SharedGlobals` と関数単位の `LocalGlobals` / `EmittedFunctionChunk` を分離する（まだ 1 スレッドでマージ）。**確認**: 全ベースライン IR と `cmp` で 1 byte も違わないこと、T1 通過。
3. **変更**: `src/llvm.rs`。**内容**: 関数生成ループを `parallel::ordered_for_each` に接続し、閾値（例: 出力対象 64 関数以上）で並列実行する。**確認**: `TSUZURI_THREADS=1,2,4,8` のすべてで合成 1,000 モジュールおよび全プロジェクトの `--emit llvm` がベースラインと byte 完全一致すること、`tests/parallel_frontend.mjs` が通ること。
4. **変更**: `src/llvm_split.rs`・`src/llvm.rs`・`src/driver.rs`（Phase 2）。**内容**: 構造化チャンクから直接 `Vec<Unit>` を組み立てる経路を実装し、既存のテキスト `split(&ir)` の結果と unit 集合・動作が一致することを検証する。**確認**: `cargo nextest run --locked`、`node tests/codegen_units.mjs`。
5. **変更**: `docs/architecture.md`・`docs/benchmarks.md`・`_perfs/README.md`。**内容**: 8 スレッドでの `emit`・`split` 段の短縮率と RSS を計測して記録し、「並列フロントエンド（PB04）」の「`llvm::emit` は並列にしない」の記述を更新する。**確認**: T2 の文書検査がすべて通る。

## テスト計画

- Byte 同一性テスト: `examples/`・`benchmarks/`・`tests/fixtures/`・合成 1,000 モジュールの native / wasm32 × `-O0` / `-O3` / `--trap-info` / `-g` において、`TSUZURI_THREADS=1`・`2`・`8` の出力 IR が互いに、かつ変更前ベースラインと 1 byte 単位で一致すること。
- 分割一貫性テスト（Phase 2）: 直接出力した `Vec<Unit>` と従来の単一 IR から `llvm_split::split` した結果で、全 `tests/codegen_units.mjs` ケースが通ること。
- リソース検査: 合成 1,000 モジュールでの最大 RSS 増加が +15% 以内であり、`examples/hello` の `emit-llvm` が悪化していないこと。

## ドキュメント

- `docs/architecture.md`: 「並列フロントエンド（PB04）」および「コード生成単位の object cache（PB07）」の `emit` / `split` の説明を更新する。
- `docs/benchmarks.md`: スレッド数別の `emit`・`split` 段の計測表を追加する。
- 利用者向け仕様（`docs/language.md`・`Tsuzuri-Reference`）: 出力やオプションが変わらない場合は更新不要（`TSUZURI_THREADS` が `emit` 段にも効く旨の補足がある場合のみ同期する）。

## 受け入れ条件

- 8 スレッド実行時、合成 1,000 モジュールの `emit` 段の壁時計時間が 1 スレッド比で **0.45 倍以下（2.2 倍以上の高速化）** になること。
- Phase 2 完了時、分割ビルドにおける `emit + split` の合計時間が Phase 1 の `emit + split` よりさらに短縮されること。
- 単一モジュール経路の全生成 IR がスレッド数によらず変更前と 1 byte 単位で一致すること。
- T1・T2 がすべて通ること。

## 落とし穴

- **メタデータ番号の書き換え性能**: `!123` の置換を完成後の巨大文字列に対する何千回もの `replace` で行うと二乗時間になる。ワーカー内でプレースホルダーのバイト範囲 `(offset, local_id)` を記録しておき、マージ時に先頭から 1 パスで `output` バッファへ書き出すこと。
- **ワーカーのスタックサイズ**: 深くネストした式を持つ関数の `FunctionEmitter` は再帰するため、必ず `src/parallel.rs`（スタック 8 MiB）を使い、素の `std::thread::spawn`（既定 2 MiB）を使わないこと。
- **後処理パスの直列コスト**: `with_vector_alignment` や `unique_declarations` が 40 MB 全体を複数回走査しないよう、不要な全行走査が増えないかも `sample` で確認すること。

## 対象外

- 型検査中の `polymorph::specialize` や `closures::lower` 自体の並列化。
- Clang バックエンドの最適化パスの並列化（`PB13` が扱う）。

## 決定事項

- **D1（既定案）**: Phase 1 は単一モジュール IR の byte 完全一致を絶対条件とする（相対メタデータ採番＋順序付きマージで達成できるため、近似的な並列採番は採らない）。
- **D2（既定案）**: `-g`（`DebugContext`）付きの `emit` は、型 DWARF の共有テーブル競合で複雑になる場合、Phase 1 では `-g` なしを先に並列化し、計測で `-g` ビルドの `emit` がボトルネックと確認された場合に同じオフセット方式へ広げる。
- **D3（既定案）**: 並列化の閾値は `Parallelism` が 2 以上かつ出力対象関数数が 64 個以上のときとする（小規模プロジェクトのオーバーヘッドを防ぐ。実測で 1 回見直してよい）。

## 完了記録

- **最新仕様との整合確認**:
  - 起票後に導入された `G16`（DWARF / CodeView デバッグ情報生成 `DebugContext`）、`PR01`（所有権由来メタデータ番号）、および `PM09`（`llvm.lifetime.*`・`musttail`）を含めた現行 `src/llvm.rs` に対して設計を適合させた。`-g` 無効かつ到達関数数 64 個以上・並列度 2 以上の構成で関数単位並列生成を有効化し、`-g` 有効時は既存の共有 `DebugContext` 逐次経路を維持した。
- **実装内容（Phase 1–2）**:
  - **Phase 1（関数単位並列 LLVM IR 出力）**: `src/call_specialization.rs` の事前計画確定後に、ワーカーごとに独立した `Globals`（`METADATA_LOCAL_BASE = 1 << 30` を起点とするローカルメタデータ ID・文字列／静的定数・組込宣言・トラップ記録）を用いて `parallel::ordered_for_each` で `FunctionEmitter` を並列実行し、コンシューマー側で決定論的順序の 1 パスオフセット置換（`rewrite_local_metadata`）により合流させた。`TSUZURI_THREADS=1,2,4,8` 全設定で単一モジュール出力 IR が 1 バイト単位で完全一致する。
  - **Phase 2（構造化セクション直接分割と `llvm_split` 並列化）**: `emit_program_in_sections` により全関数を単一巨大 `String` へ連結せず `[preamble, fn_0, ..., fn_k, postamble]` の `Vec<String>` として直接生成する `emit_program_sections_direct` / `emit_units` / `emit_native_sections_with_inlining` を実装し、`cache::build_key_chunks` および `units::build_sections_with_backend` を介してモジュール全体テキスト書き換えを伴わない native 分割ビルド（Linux ELF および macOS `--emit object`）の CLI パイプラインへ統合した。あわせて `llvm_split` 内のユニットテキスト構築を並列化した。なお `windows_abi`・`darwin_report`・`with_wasm_*`・`bitcode_ir` 等の全体テキスト後処理パスを伴う構成では、それらの出力時統合を扱う後続チケット `PB22` 完了までは単一 `String` 経路を通る。
- **実測結果（Windows x86-64 Release バイナリ、基準コミット `b39e6318` との比較、9 サンプル中央値）**:
  - 合成 1,000 モジュール `--emit llvm -O0`: `emit` 段 **6,163.5 ms → 3,554.9 ms**（0.577 倍、1.73 倍高速化。残余時間は単一バッファへの後処理スキャンであり `PB22` の対象）、全体壁時計時間 **11,081.2 ms → 8,370.4 ms**（0.755 倍）。
  - 合成 1,000 モジュール codegen unit 分割時の `split` 段: **368.7 ms**。
- **検証**: `tests/parallel_frontend.mjs`（スレッド数 1・2・4・8 での IR バイト完全一致検証）および `tests/codegen_units.mjs` 全件通過。

