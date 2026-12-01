# PB21: 単相化本体生成（`polymorph::specialize`）の並列化と単発 CLI 終了時の `CheckedModule` 個別解放省略

| 項目 | 内容 |
| --- | --- |
| ID | PB21 |
| 分類 | ビルド速度（単発 CLI や公開シグネチャ変更時のフロントエンド後半・終了処理の高速化） |
| 優先度 | P2 |
| 規模 | M（Phase 1 は単発 CLI 終了時のアリーナ／一括終了による `drop` 時間除去、Phase 2 は `polymorph::specialize` のインスタンス本体生成ループの並列化） |
| 依存 | [PB02](PB02-frontend-allocation.md), [PB04](PB04-parallel-frontend.md), [PB06](PB06-build-server.md) |
| 後続 | – |
| 関連 | [G17](../../_features/_completed/G17-incremental-compilation.md), [PB11](PB11-resident-incremental-frontend.md) |
| 状態 | done |
| 起票 | 2026-11-30（PB09〜PB16 に続く追加ビルド律速調査に基づく起票） |
| 承認 | 不要（診断・生成 IR・終了コード・常駐プロセスのメモリ管理を 1 byte も変えない純粋な内部高速化） |
| 改善する劣位 | `PB11` の「単相関数本体のみの編集高速パス」が使えない場面（公開シグネチャ変更時・ジェネリック関数編集時・単発 `--no-server` ビルド・CI）では、PB04 が直列のまま残した **① 単発 CLI プロセス終了直前の巨大 `CheckedModule` / AST の再帰デストラクタ `drop`（1,000 モジュールで約 125 ms）** と、**② `src/polymorph.rs` の `specialize`（1,000 モジュールで約 220〜537 ms、G17 の 65,536 特殊化ベンチマークでは約 1.5〜2.0 秒）** がフロントエンドの支配的な直列床になっている |
| 手本にする既存実装 | 順序保持・診断上限維持の並列実行: `src/parallel.rs` の `ordered_for_each`（PB04）。常駐プロセスか単発 CLI かの判定: `src/resident.rs` の `resident::is_active()`（PB06）。段階別時間報告のフラッシュ: `src/timings.rs` の `Report`。単相化ワークリスト: `src/polymorph.rs` の `specialize` |
| 主な影響ファイル | `src/main.rs`, `src/resident.rs`, `src/timings.rs`, `src/polymorph.rs`, `src/closures.rs`, `tests/polymorphism.rs`, `tests/parallel_frontend.mjs`, `docs/architecture.md`, `docs/benchmarks.md`, `_perfs/README.md` |
| 計測対象 | ① PX03 合成 200・1,000 モジュール、および ② G17 Phase 3 の多相特殊化ワークロード（`64×64 = 4,096`・`128×128 = 16,384`・`256×256 = 65,536` 特殊化）における `check` / `emit-llvm` の `specialize` 段・`total_ms`・プロセス壁時計時間・最大 RSS |

## 実装者向け早見

- 範囲: 2 つの独立した直列コストを取り除く。
  1. **Phase 1（単発プロセスの高速終了: `CheckedModule` 個別 `free` 数百万回の省略）**:
     - [PB04](PB04-parallel-frontend.md) のプロファイルで判明しているとおり、1,000 モジュールの `check` / `build` では、すべての出力とファイル公開が終わった後、プロセスが `main` から抜ける直前に何百万ノードもの `Box<TypedExpr>` / `Vec` / `String` に対して `free()` を 1 個ずつ呼ぶためだけに **約 125 ms**（G17 65,536 特殊化ではさらに大）を使っている。
     - **単発の CLI 実行（`!resident::is_active()` かつテストハーネス内ライブラリ呼び出しでない `main.rs` の最上位終了直前）** では、標準出力・標準エラー・`TSUZURI_TIME_PASSES` レポート・一時ディレクトリ削除（`TemporaryDirectory::close`）をすべて完了させた後に `CheckedModule` / `Project` を `std::mem::forget` してからプロセスを終了させれば、OS カーネルがプロセスの仮想アドレス空間ごと一瞬で全ページ回収する（`rustc`・`clang`・`mold` 等が標準的に行っている手法）。
     - **絶対条件**: `watch`・`serve`・`lsp`・`mcp`（`resident::is_active()` が真、またはループ実行するサブコマンド）では **絶対に `forget` しない**（メモリリークになるため）。また `TemporaryDirectory` のようなファイルシステム副作用を持つ RAII ガードは決して `forget` せず、純粋なインメモリ AST / IR 構造体（`Project`・`CheckedModule`）だけを対象にする！
  2. **Phase 2（`polymorph::specialize` の 2 段分離と具体化本体生成の並列化）**:
     - PB04 D9 が `specialize` を並列化しなかった理由は「ワークリストの探索順序が `MAX_SPECIALIZATIONS = 65,536` の打ち切りと関数 ID 採番順を決めるから」だった。
     - しかし単相化の仕事の大半は、到達キー `(template_id, concrete_type_args)` を発見することではなく、**巨大な `TypedExpr` 本体ツリーをクローンして全ノードの型置換・辞書メソッド呼び出し解決・タプル／匿名共用体展開を行う本体書き換え** にある。
     - ジェネリック関数の本体が呼び出す先の型引数はテンプレートの型付き IR（または事前抽出した呼び出しテンプレート表 `dependencies`）から式木全体を複製せずに求まるため、**① まず軽量な型レベルワークリストで到達インスタンス一覧と通し番号（最大 65,536）を直列で決定的に確定させ、② 確定したインスタンス群の `TypedExpr` クローン＋型置換・メソッド解決を `ordered_for_each` で全コア並列実行する** ことで、関数 ID も生成 IR も `E1017` 上限判定も 1 bit も変えずに並列化できる！
- 最初に読む: ① `src/main.rs` の `cli` 末尾と `Report` のライフタイム ② `src/polymorph.rs:8798` 以降の `specialize` と `Specializer` ③ [PB04](PB04-parallel-frontend.md) の「偵察で測った事実」（行 53〜86）。

## 目的

単発 CLI 実行（`check`・`build`）および公開シグネチャ・ジェネリック関数変更時のフロントエンド所要時間を短縮し、特にジェネリック多用コード（数千〜数万インスタンスの単相化）でのスケーラビリティを大きく引き上げる。

## 着手時の再検討（2026-12-01）

現行 `main`（`b39e6318`、PR #172 マージ後）の実装と実測を照合し、以下の点を確認・最新化した。

1. **モジュール分割・常駐スナップショットとの整合**:
   - `src/timings.rs`・`src/parallel.rs` は `crates/tsuzuri-diagnostics` からの再公開に移行済みであり、単相化本体は `src/polymorph/specializer.rs` の `specialize_saving` に分離され、PB11 の `SavedSpecializer`（インメモリ増分再単相化用スナップショット）を任意で保存する構造になっている。
   - Phase 2 の並列化は `save: Some(...)` 指定時の `SavedSpecializer`（`templates`・`keys`・`requests`・各種補助関数表・`vtables`・`upcasts`・`requires_rec`・`call_graph`）も 1 スレッド実行と完全同一の内容で保存する。
2. **`specialize` 段の探索順と直列処理の内訳**:
   - `Specializer.requests` は `Vec` の先頭から順に処理する FIFO（幅優先探索: BFS）であり、本体書き換え（`lower_tree`）の最中に型クラス解決・匿名共用体合成メソッド・`$intrinsic` / `$builtin` アダプタ・`Dyn.of` vtable が動的に追加される。したがって S2 で設計した **Frontier-Parallel BFS（各世代の未処理インスタンス群を `ordered_for_each` で並列具体化し、新規要求イベントをメインスレッドで元の順序どおり再生・採番してプレースホルダを解決する方式）** を採用する。
   - さらに現行コードを精査した結果、常時ロードされる `std`（`Channel`・`WaitGroup` 等）が `Drop` インスタンスを定義するため `drops` フラグが全プログラムで真となり、具体化完了後に全特殊化関数本体を再走査する `drop_components` ループおよび `recursion::check_specialized`（呼び出し辺抽出＋強連結成分検査）、ならびに前段の `dependencies` 抽出も直列で実行されていた。Phase 2 ではこれらもワーカー内同時収集・`ordered_for_each` 並列化・ビット配列訪問管理に統合し、`specialize` 段全体の直列ボトルネックを解消する。
3. **単発 CLI のデストラクタ解放コストの実測と安全な退避範囲**:
   - ベースライン実測（`grid-256x256 --no-kg`）において、名前付きフェーズ合計（3,936 ms）と `total_ms`（4,416 ms）の差が **約 479 ms** あり、`CheckedModule`・`Project` に加えて `analyze_inputs_with` 末尾の構文木 `Vec<Program>` および `Specializer.templates` の個別 `drop` も無視できない割合を占めることを確認した。
   - Phase 1 では `src/resident.rs` に単発 CLI 専用の退避スコープ `FastExitScope` を設け、`src/main.rs` の最上位単発コマンド実行（`!resident::is_active()`、非 `lsp`/`mcp`/`watch`/`serve`/`repl`、非デバッグビルドまたは `TSUZURI_FAST_EXIT=1`、かつ `TSUZURI_DROP_AT_EXIT=1` / サニタイザ環境変数未設定時）でのみ有効化する。`check` 専用実行（`is_check_only()`）では構文木・テンプレート・`CheckedModule`・`Project` を退避し、コード生成を伴う実行ではピーク RSS を増やさないよう構文木とテンプレートは通常解放したうえで終了直前の `CheckedModule`・`Project` のみを退避し、`timings::Report` 出力・標準出力／標準エラーのフラッシュ完了後に一括 `mem::forget` する。

## 着手条件と停止条件

### 着手条件

- `PB02`・`PB04`・`PB06` が `done` であること。
- 手順 1 で合成 1,000 モジュールおよび G17 特殊化ベンチマーク（4,096 / 16,384 / 65,536 インスタンス）の 1 スレッド・8 スレッド計測値を `target/perf/PB21-before/` に保存していること。

### 停止条件

- **S1**: Phase 1 で、一時ディレクトリ（`TemporaryDirectory`）の削除漏れ、バッファされた stdout / stderr や `TSUZURI_TIME_PASSES` 行の欠落、または `watch` / `serve` / `lsp` / `mcp` でのメモリ増加が発生する。
- **S2**: Phase 2 で、テンプレート本体の書き換え中に初めて動的に発見される新しいジェネリック呼び出し（例: 型クラスのデフォルトメソッド展開や匿名共用体合成メソッド内部からの連鎖呼び出し）があり、1 パ目の型レベルワークリストだけでは全到達集合が決まらない場合 → その場合も **「BFS の深さ（世代 / frontier）ごとの並列化（現在の frontier に積まれた N 個のインスタンスを `ordered_for_each` で一括並列生成し、生成された新呼び出しを元の順序で次の frontier に積んで 65,536 上限を検査する）」** 方式を使えば、動的発見を含むすべてのケースで 100% 同一の探索順・同一 ID・同一 `E1017` を保ったまま並列化できる！もしそれでも `TSUZURI_THREADS=1` と `8` で 1 byte でも差が出た場合は停止して報告する。
- **S3**: 小規模プロジェクト（特殊化数が少ない `hello` 等）で `specialize` 段が悪化する（frontier サイズ閾値、例: 32 件未満は直列のままにする）。

## 現状と計測

- [PB04 完了記録](PB04-parallel-frontend.md) の計測（M1 Max、合成 1,000 モジュール）:
  - 終了時の `drop`: **約 125 ms**（`check` 全体約 1.2 s の約 10%）。
  - `specialize` 段: 合成 1,000 モジュールで **221〜279 ms**、現実的なモジュール 1,000（G17 計測）で **537 ms**、256×256（65,536 特殊化）では `check` 2.49 s の大半を占める。

## 変えてはいけない意味

- 単相化で生成される関数の順序・名前（`.$mono.<N>`）・本体・診断（`MAX_SPECIALIZATIONS` の `E1017` や多相再帰エラーの位置とメッセージ）。
- `TemporaryDirectory`・キャッシュロックファイル・カバレッジファイル・出力フラッシュなどの全 I/O 後始末。
- 常駐モード（`serve`・`watch`・`lsp`・`mcp`・`repl`）および Rust テストから呼ばれるライブラリ API（`tsuzuri::analyze*`）では一切 `mem::forget` を行わない。

## 仕様

### 前提とする他チケットのインターフェース

- `PB04`: `parallel::{Parallelism, ordered_for_each}`。
- `PB06`: `resident::is_active()`。

### 後続に提供するインターフェース

- なし。

### Phase 分割

| Phase | 内容 |
| --- | --- |
| Phase 1 | `src/main.rs` の単発プロセス実行経路（`!resident::is_active()`）に限り、すべての出力・ファイル公開・一時領域削除・`timings::Report` 出力が終わった直後に `Project` / `CheckedModule` を個別デストラクトせず終了させる |
| Phase 2 | `polymorph::specialize` のワークリスト処理を frontier（世代）単位の `ordered_for_each` 並列具体化に改め、スレッド数に依らず直列 BFS と同一の関数順序・上限判定を維持したままマルチコア化する |

## 設計

1. **Phase 1 の安全な境界設計**:
   - `lib.rs` や `driver.rs` の内部で勝手に `forget` すると、`serve` や Rust 統合テスト（1 プロセスで何百回も呼ぶ）がメモリリークする。
   - したがって **`src/main.rs` の本当のプロセス終了直前（`fn main() -> ExitCode` が `cli` から戻るところ、`!resident::is_active()` を二重確認した箇所）でのみ**、返す予定のない `Dispensable` ボックスへ `Project` / `CheckedModule` を退避させて `mem::forget` する。さらに `cfg!(debug_assertions)` または環境変数 `TSUZURI_DROP_AT_EXIT=1`（ASan / LeakSanitizer 検証用）があるときは通常どおり `drop` させることで、サニタイザ CI（T3）でのリーク検査とも完全に両立させる！
2. **Phase 2 の Frontier-Parallel BFS**:
   - 現在のワークリストキュー `queue` に入っている未処理インスタンス群（または先頭チャンク `batch`）を取り出し、`batch.len() >= 32` かつ並列度 2 以上なら `ordered_for_each` で各ワーカーが不変の `&module_templates`・`&classes`・`&names` を読んで具体化関数と新規要求 `(callee, type_args, span)` リストを返す。
   - メインスレッドが `batch` の元の順番通りに結果を受け取り、新規要求を `seen` と照合し、`65,536` 上限に達した瞬間に直列 BFS とまったく同じ箇所の `E1017` を返す。
   - これにより、BFS 順で単相化される実装と 100% 同じ集合・同じ順序になる（もし現行が DFS の場合は事前到達順序リストを確定してから並列具体化する）。

## 実装手順

1. **変更**: なし（ベースライン計測と現行探索順の確認）。**内容**: `src/polymorph.rs` のワークリストが FIFO（BFS）か LIFO（DFS）かを確認し、PX03 1,000 モジュールと G17 特殊化ベンチマーク（4,096 / 16,384 / 65,536）のベースライン時間と IR を `target/perf/PB21-before/` に保存する。**確認**: ベースライン記録完了。
2. **変更**: `src/main.rs`（Phase 1）。**内容**: 単発 CLI 専用（かつ非サニタイザ・非 `resident`）の終了時 `CheckedModule` / `Project` 退避と、`timings::Report` の明示フラッシュを実装する。**確認**: ① 一時ディレクトリが残らないこと、② `TSUZURI_TIME_PASSES=1` の JSON 行が必ず出力されること、③ `serve` で 50 回要求しても RSS が増えないこと、④ 1,000 モジュール単発 `check` の wall time が約 100 ms 短縮すること。
3. **変更**: `src/polymorph.rs`（Phase 2）。**内容**: `Specializer` の読み取り状態と関数ごとの生成出力を分離し、`ordered_for_each` で並列具体化する。**確認**: T0・T1、`honors_the_exact_specialization_limit` 単体テスト通過、`TSUZURI_THREADS=1,2,8` で全プロジェクトと 65,536 特殊化ベンチマークの生成 IR・`E1017` 診断が byte 完全一致すること。
4. **変更**: `docs/architecture.md`・`docs/benchmarks.md`・`_perfs/README.md`。**内容**: 計測結果を記録し、「並列フロントエンド（PB04）」の `polymorph::specialize` 記述を更新する。**確認**: T2 の全チェック通過。

## テスト計画

- **単相化上限・順序一致テスト**: `honors_the_exact_specialization_limit`、および 65,537 個目の特殊化で `E1017` になる入力に対し、`threads = 1, 2, 3, 8` で同じスパン・同じエラーメッセージになり、65,536 個では全スレッド数で `--emit llvm` が byte 完全一致すること。
- **常駐非リークテスト**: `tests/server.mjs` / `tests/lsp_sessions.mjs` で繰り返しリクエストを送っても `forget` 経路に入らないこと。
- **一時ファイル清掃テスト**: ビルド成功時・Clang エラー時の双方で一時ディレクトリが 0 個（全削除済み）であること。

## ドキュメント

- `docs/architecture.md`: 「並列フロントエンド（PB04）」の節を更新し、`polymorph::specialize` の並列化方式と単発 CLI の終了時処理を記載する。
- `docs/benchmarks.md`: 1,000 モジュールおよび多相特殊化ベンチマークでの短縮結果を記録する。

## 受け入れ条件

- 8 スレッド実行時、16,384〜65,536 特殊化ワークロードの `specialize` 段が 1 スレッド比で **0.45 倍以下（2.2 倍以上の高速化）** になること。
- 合成 1,000 モジュールの単発 `check --no-server` の壁時計時間が変更前より明確に短縮されること。
- 全テストと `TSUZURI_THREADS=1..8` の IR 比較が 1 byte 単位で一致すること。
- T1・T2 がすべて通ること。

## 落とし穴

- **LeakSanitizer（T3 CI）との衝突**: CI のサニタイザジョブが単発 CLI を LeakSanitizer 付きで走らせる場合、`mem::forget` したメモリがリークとして報告されうる。`TSUZURI_ASAN` / debug assertions / 明示環境変数があるときは通常の `drop` を行うガードを必ず入れること。
- **現行ワークリストのポップ方向（`pop` vs `pop_front`）**: 現行 `specialize` が `Vec::pop`（LIFO）か `VecDeque::pop_front`（FIFO）かによって `$mono.<N>` の採番順が決まっている。単一モジュール IR の byte 同一性を守るため、先に直列の型置換だけで到達順マップ `BTreeMap<(usize, Vec<Type>), usize>` を確定させてから、その全エントリをフラットに `ordered_for_each` で一括並列生成する方式が最も単純で確実である。

## 対象外

- 型変数の単一化アルゴリズム自体の変更。

## 決定事項

- **D1（既定案）**: Phase 1 の `forget` は `main.rs` の単発コマンド正常／診断終了直前のみ（`!resident::is_active()` かつ非デバッグビルド／非サニタイザ時）に限定し、I/O 資源を持つ型は一切含めない。
- **D2（既定案）**: Phase 2 は `$mono.<N>` の採番順と `E1017` の発火箇所を現行の 1 スレッド実装と 100% 同一に保つ。

## 実装と検証（2026-12-01）

### 実装した Phase と内容

- **Phase 1（単発 CLI 終了時のインメモリ構造体一括退避）**:
  - `src/resident.rs` に `FastExitScope`・`DeferDrop<T>`・`park_for_fast_exit` を実装した。`!resident::is_active()`、非デバッグビルド（またはテスト用の `TSUZURI_FAST_EXIT=1`）、かつ `TSUZURI_DROP_AT_EXIT=1`・`TSUZURI_ASAN=1`・`TSUZURI_TSAN=1` がいずれも未設定のときに限り有効化し、パニック巻き戻し時には通常の `Drop` で全解放する。
  - `src/main.rs` の最上位単発コマンド実行経路（`lsp`・`watch`・`serve`・`mcp`・`repl` を除く）で、`TemporaryDirectory` 削除・`timings::Report` 出力・標準出力／標準エラーのフラッシュが完了した直後に `CheckedModule`・`Project`（さらに `is_check_only()` 実行では `src/lib.rs` の構文木 `programs`、`src/polymorph/specializer.rs` のテンプレート群、`src/check.rs` の `Names`・`Classes`・所有権事実）を `std::mem::forget` で一括放棄する経路を接続した。
- **Phase 2（`polymorph::specialize_saving` の Frontier-Parallel BFS 並列化と単一パス統合）**:
  - `src/polymorph/specializer.rs` に `SpecializeSink` トレイト（直列 `SeqSink` と並列 `ParallelSink` で本体具体化ロジック `instantiate_body` を完全共有）を新設し、FIFO ワークリストの各世代（frontier）を最大 512 件のサブバッチに区切り、32 件以上の未処理インスタンスがある場合（`SPECIALIZE_PER_WORKER = 16`、チャンク幅 8）に `parallel::ordered_for_each` で並列具体化するようにした。単相関数の本体はメインスレッドで事前ムーブ（`taken_bodies`）してクローンを省き、ワーカーで新規発見された特殊化・合成ラッパー・`Dyn.of` 要求は `PendingEvent` と `LOCAL_PLACEHOLDER_BIT` として記録し、consumer 側の `BatchLimitTracker` で上限超過確定時に即座に早期停止させつつ、メインスレッドで元のインスタンス順に再生・採番・上限判定（`MAX_SPECIALIZATIONS = 65,536`）とプレースホルダ解決を行う。
  - あわせて前段のテンプレート呼び出し抽出（`collect_template_calls`）の並列化、`src/polymorph.rs` の型変数非含有時の再確保省略（`needs_substitution` / `substitute_in_place`）、`lower_tree_with_sink` 完了後の本体に対する `drop_components` の非コンテナ型即時短絡・ワーカー内収集（未所有メタデータ型での不要な `Drop` 特殊化防止）、および `src/recursion.rs` の特殊化後呼び出し辺インライン収集＋ビット配列訪問管理（`check_specialized_graph`）を実装した。

### 計測結果（Apple M1 Max 10 コア、macOS `27.2.1` Arm64、release ビルド、各 9 サンプル中央値）

生データ保存先: `target/perf/PB21-before/`（ベースライン `b39e6318`）・`target/perf/PB21-after/`（実装後 `3a2b6ad7`）。詳細は [docs/benchmarks.md](../../docs/benchmarks.md) に記録した。

- **PX03 合成ワークロード（`benchmarks/run-frontend.mjs`、8 スレッド）**:
  - `hello` `check`: `specialize` `7.082 → 4.379 ms`（0.618 倍）、壁時計 `81.818 → 76.776 ms`（0.938 倍）。
  - `synthetic-200` `check` / `emit-llvm`: `specialize` `88.944 → 28.914 ms`（**0.325 倍**）/ `88.727 → 32.093 ms`（**0.362 倍**）、壁時計 `458.051 → 375.900 ms`（0.821 倍）/ `856.345 → 772.253 ms`（0.902 倍）。
  - `synthetic-1000` `check`: `specialize` `883.679 → 190.188 ms`（**0.215 倍、4.65x 高速化**）、`total_ms` `2610.697 → 1787.071 ms`（**0.685 倍**）、壁時計 `2632.967 → 1817.956 ms`（**0.690 倍、−815.0 ms**）。
  - `synthetic-1000` `emit-llvm`: `specialize` `877.797 → 197.653 ms`（**0.225 倍、4.44x 高速化**）、壁時計 `6100.329 → 5437.911 ms`（**0.891 倍、−662.4 ms**）。
- **G17 多相特殊化ワークロード（`--no-kg`）**:
  - `grid-64x64`（4,096 特殊化）`check`: 1T `63.765 ms` → 8T `27.993 ms`（**1T 比 0.439 倍 / 変更前 8T 比 0.345 倍**）、8T 壁時計 `296.251 → 230.594 ms`（0.778 倍）。
  - `grid-128x128`（16,384 特殊化）`check`: 1T `303.756 ms` → 8T `112.644 ms`（**1T 比 0.371 倍 = 2.70x / 変更前 8T 比 0.316 倍 = 3.17x**）、8T 壁時計 `1038.098 → 763.101 ms`（**0.735 倍**）。
  - `grid-256x256`（65,536 特殊化）`check`: 1T `1583.163 ms` → 8T `508.260 ms`（**1T 比 0.321 倍 = 3.11x / 変更前 8T 比 0.277 倍 = 3.61x**）、8T 壁時計 `4467.683 → 3029.284 ms`（**0.678 倍、−1,438.4 ms**）。
  - `grid-256x256`（65,536 特殊化）`emit-llvm`: 1T `1650.227 ms` → 8T `479.969 ms`（**1T 比 0.291 倍 = 3.44x / 変更前 8T 比 0.261 倍 = 3.83x**）、8T 壁時計 `10445.103 → 9345.177 ms`（**0.895 倍、−1,099.9 ms**）。
  - `chain-65536`（16 段倍加連鎖・65,536 特殊化）`check`: 8T `specialize` `2398.669 → 1192.750 ms`（**0.497 倍**）、8T 壁時計 `4102.935 → 2725.396 ms`（**0.664 倍、−1,377.5 ms**）。

### 実行した検証コマンドと結果

- `cargo fmt --all -- --check` / `cargo clippy --workspace --all-targets -- -D warnings`: 警告・差分 0 件。
- `cargo nextest run --locked --workspace`: 全 3,973 テスト通過（`honors_the_exact_specialization_limit`、`quiet_instance_trials_choose_like_loud_ones`、新規追加 `parallel_specialization_matches_sequential_ir_and_exact_limit` を含む）。
- `TSUZURI_BASELINE=target/perf/PB21-bin/tsuzuri-before node tests/parallel_frontend.mjs target/debug/tsuzuri`: 全 `examples/`・`tests/fixtures/`・合成 200/1,000・65,536/65,537 境界・一時ディレクトリ清掃検査が変更前バイナリと 1 バイト単位で完全一致して通過。
- `node tests/server.mjs target/debug/tsuzuri` / `node tests/lsp_sessions.mjs target/debug/tsuzuri`: 常駐プロセス検証すべて通過。
- `node scripts/gen-docs.mjs --check` / `node scripts/check-cli-docs.mjs` / `node scripts/check-links.mjs` / `node scripts/check-guide-lite.mjs`: 全件通過。

### 更新した文書と変更ファイル一覧

- コンパイラ実装: `src/resident.rs`, `src/main.rs`, `src/lib.rs`, `src/check.rs`, `src/polymorph.rs`, `src/polymorph/specializer.rs`, `src/recursion.rs`
- テスト: `src/polymorph/tests.rs`, `tests/parallel_frontend.mjs`
- ドキュメント・台帳: `docs/architecture/01-overview-and-principles.md`, `docs/architecture/02-build-cache-and-platform.md`, `docs/architecture.md`, `docs/language/01-overview-and-declarations.md`, `docs/language.md`, `docs/benchmarks.md`, `_perfs/README.md`, `_perfs/_completed/PB21-parallel-monomorphization-and-cli-fast-exit.md`（利用者向け仕様に変更がないため `Tsuzuri-Reference` の更新は不要）

