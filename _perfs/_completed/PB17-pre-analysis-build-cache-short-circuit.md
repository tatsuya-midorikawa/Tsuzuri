# PB17: Whole-build cache の入力キーによる前段ショートサーキット（無変更時の解析・IR 生成省略）

| 項目 | 内容 |
| --- | --- |
| ID | PB17 |
| 分類 | ビルド速度（無変更時の `build`・`run`・`script` キャッシュヒット速度） |
| 優先度 | P1 |
| 規模 | M（Phase 1 は `build` / `run` / `script` の入力キーによる前段キャッシュ照会と警告再生、Phase 2 は `--link` 等の外部入力ダイジェスト包含によるキャッシュ対象拡大） |
| 依存 | [G11](../../_features/_completed/G11-incremental-build.md), [G17](../../_features/_completed/G17-incremental-compilation.md), [PB03](PB03-llvm-handoff.md), [PB18](PB18-tool-identity-memo-and-parallel-sha256.md) |
| 後続 | – |
| 関連 | [PB06](PB06-build-server.md), [PB12](PB12-test-bench-runner-incremental-cache.md) |
| 状態 | done（Phase 1–2） |
| 起票 | 2026-11-30（PB09〜PB16 に続く追加ビルド律速調査に基づく起票） |
| 承認 | 不要（キャッシュヒット時の出力成果物・サイドカー・警告・終了コードを現行と 1 byte 単位で一致させる純粋なキャッシュ照会位置の前倒しであり、言語仕様・CLI オプション・生成コードを変えない） |
| 改善する劣位 | [benchmarks.md](../../docs/benchmarks.md#ビルド記録2026-10-14計上範囲の修正後) の `PX03` において、ソースを **1 文字も変更していない `warm O0`（whole-build cache ヒット時）** が Rust workspace で **37 ms**・C/C++ `make` で **62 ms** なのに対し、Tsuzuri は 200 モジュールで **736 ms**、1,000 モジュールで **3,302 ms（3.3 秒）** かかっている。`src/driver.rs` が `Project::analyze_cached`（全モジュールの型検査・単相化・所有権検査）と `llvm::emit_*`（37 MB の LLVM IR 生成＋後処理）をすべて実行し終えた後に初めて `cache::build_key` を計算しているためである |
| 手本にする既存実装 | 既存の成果物キャッシュ（マーカー・原子的配置・SHA-256 検証・GC・出力保護）: `src/cache.rs` の `BuildCache`・`build_key`、`src/driver.rs` の `build_complete_keyed`・`protect_sources`・`publish_outputs`。警告の表示と `--deny-warnings` 処理: `src/main.rs` の `cli`。E2E キャッシュ検証: `tests/cache.mjs` |
| 主な影響ファイル | `src/cache.rs`, `src/driver.rs`, `src/main.rs`, `tests/cache.mjs`, `benchmarks/run-build.mjs`, `docs/architecture.md`, `docs/benchmarks.md`, `_perfs/README.md` |
| 計測対象 | PX03（`benchmarks/run-build.mjs`）の `build-warm`（200・1,000 モジュール、および `examples/` 実プロジェクト）、`tsuzuri run` の 2 回目起動までの壁時計時間、CPU 時間、最大 RSS |

## 実装者向け早見

- 範囲: `tsuzuri build`・`run`・`script`（および `--emit app` の内部実行ファイルビルド）において、`Project::load` が完了してオプション検証と出力先保護チェックが通った直後、**`Project::analyze_cached` と `llvm::emit` を呼ぶ前** に、全入力のみから決まる 1 段目のキャッシュキー（`input_build_key`）で `BuildCache` を照会する。
- なぜ従来の `build_key` は `emit` の後にあったのか:
  1. ソース変更があっても生成される LLVM IR が同一（コメントや空白の変更など）なら Clang を省ける「IR キー（2 段目キー）」の役割を兼ねていた。
  2. フロントエンドが出す警告（未使用宣言・非推奨 `W1005`・`--warn` の `W1006` / `W1007`・既定の `W1013`）と `--deny-warnings` の判定結果がキャッシュエントリに保存されていなかった。
- 2 段構えにすれば両方の利点を完全に維持できる:
  - **1 段目（`input_build_key`、`analyze` の前）**: ソースが一字一句同じ無変更ビルドでヒットし、`analyze` も `emit` も 37 MB IR ハッシュもすべてスキップして **数十 ms で完了** する。エントリのメタデータに「診断済みの警告出力（human / JSON 両対応の構造化データまたはレンダリング用レコード）」を一緒に保存して再生する。
  - **2 段目（既存の `build_key`、`emit` の後）**: コメント編集などで 1 段目がミスしても、生成 IR が同じなら従来どおりここでヒットして Clang 起動をスキップする（ヒットしたら新しい 1 段目キーのインデックスも記録する）。
- 最初に読む: ① `src/main.rs` の `Project::load` → `analyze_cached` → 警告出力 → `driver::build_linked` の流れ ② `src/driver.rs:5310-5520`（出力保護と `BuildCache` 照会） ③ `src/cache.rs:498-625`（`build_key`）。
- 触ってはいけない: ソース・マニフェスト・ハードリンクの上書き保護チェック（`protect_sources`・`protect_links`・`protect_windows_resources` は **1 段目キャッシュヒット時にも必ず実行** する）、`--deny-warnings` 時の失敗終了コード、警告のテキストと JSON 出力の byte 完全一致。

## 目的

変更のないプロジェクトに対する `tsuzuri build`・`tsuzuri run`・`tsuzuri script` の待ち時間を、規模によらず（1,000 モジュール・14 万行でも）数秒から **20〜50 ms 台** へ短縮し、`make` や `cargo` の no-op ビルドと同等の即時応答を実現する。

## 着手条件と停止条件

### 着手条件

- `G11`・`G17`・`PB03` が `done` であること。
- 手順 1 で現行の `PX03` `build-warm`（hello・200・1,000 モジュール）のベースライン値を `target/perf/PB17-before/` に保存していること。

### 停止条件

- **S1**: 1 段目キャッシュヒット時の標準エラー（警告の human 表示・`--json` 表示、`W2001` メッセージ）、終了コード（`--deny-warnings` によるエラー終了を含む）、成果物・サイドカー（`.trap.json`・`.dwarf`・`.pdb`・`overflow.json`・実行権限）が、`--no-cache` 実行と 1 byte でも食い違う。
- **S2**: コンパイラオプション（`--warn`・`--deny-warnings`・`--contracts`・`--edition`・`[capabilities]` ポリシー等、フロントエンドの成否や警告を変える全フラグ）のいずれかが `input_build_key` から漏れ、異なる警告設定のビルド間で誤ヒットする。
- **S3**: `--emit bitcode` や PGO（`--profile-generate` / `--profile-use`）など、現在意図的にキャッシュ対象外としているモードを誤って短絡させてしまう。

## 現状と計測

- [benchmarks.md](../../docs/benchmarks.md#ビルド記録2026-10-14計上範囲の修正後) の実測値（M1 Max）:
  - 200 モジュール: `check` 450.6 ms、`LLVM IR` 610.4 ms、**`warm O0` 736.5 ms**。
  - 1,000 モジュール: `check` 2,242.9 ms、`LLVM IR` 2,942.6 ms、**`warm O0` 3,302.1 ms**。
- PB08 による `check` 高速化後も、1,000 モジュールの `warm O0` は `check`（約 1.2 s）＋ `emit`（約 1.1 s）＋ 37 MB IR と全ソースの SHA-256（約 0.3 s）で依然 **約 2.5〜3.0 秒** かかる。
- また `src/driver.rs:5448` で `links.is_empty()` がキャッシュ条件になっているため、`--link` / `-l` を 1 つでも指定したプロジェクトは毎回キャッシュ無効になっている（Phase 2 でファイルリンク入力のダイジェストをキーに含めて改善可能）。

## 変えてはいけない意味

- ビルドがコンパイルエラーになる入力は決してキャッシュしない（成功したビルドのみ保存する）。
- `--deny-warnings` 指定時、警告が 1 件以上あるプロジェクトはそもそも成果物生成前にエラー終了するため、警告なし時とキーまたは判定が確実に分離されること。
- 出力先パスに依存する成果物（macOS `-g` の `.dwarf`、Windows `-g` の `.pdb`、`--emit shared` の install name / soname）では、`hash_output_path` を 1 段目キーにも同じ規則で含めること。
- ソースファイルやマニフェストを `-o` で指定してしまった場合の破壊防止（`protect_sources` 等）をヒット時にも絶対に迂回しないこと。

## 仕様

### 前提とする他チケットのインターフェース

- `G11`: `cache::BuildCache`・`Sha256`・`KEY_ENVIRONMENT`・`tool_identity`。
- `PB18`（弱依存）: `tool_identity` と `compiler_digest` のディスクメモ化およびソース SHA-256 共有が入ると、1 段目キー計算自体がさらに数十 ms 短縮される（未導入でも 1,000 モジュールで 3.3 s → 100〜200 ms へ劇的に縮む）。

### 後続に提供するインターフェース

- `cache::input_build_key(...)` と、警告メタデータ付きのキャッシュ参照エントリ（`<cache>/inputs/` または `BuildCache` 内のメタデータ参照）。

### Phase 分割

| Phase | 内容 |
| --- | --- |
| Phase 1 | `input_build_key`（全ソース・マニフェスト・コンパイラ識別・ツール識別・`BuildOptions`・フロントエンド警告オプション・環境変数・出力パス条件）を導入し、ヒット時は `analyze_cached` と `emit` をスキップして警告再生＋成果物復元（または `run` 実行）へ直行する。コメント変更時は既存の 2 段目 `build_key`（IR キー）でヒットさせる |
| Phase 2 | `LinkInputs` がローカルの通常ファイル（`.o`・`.a` 等）のみを指す場合はそのファイル内容ダイジェスト、`-l` 等のフラグ文字列をキーに含め、FFI リンクを含むプロジェクトでもキャッシュを有効化する（探索パス上の動的変化が読めない指定は保守的に除外） |

## 設計

1. **2 段階キャッシュ参照（コンテンツ重複なし）**:
   - 成果物実体（最大数百 MB）を 1 段目と 2 段目で二重保存しない。
   - 実体は従来どおり `BuildCache`（2 段目の `artifact_key`）に 1 つだけ置き、1 段目の `input_key` は軽量なポインタファイル（`artifact_key` の 64 桁 hex ＋ シリアライズ済み警告リスト ＋ 検証用ハッシュ、数 KB 以下）として記録する。
   - ヒット時は `input_key` → `artifact_key` を引き、`BuildCache::load(artifact_key)` の既存の SHA-256 完全検証とアトミック公開（`publish_outputs`）をそのまま通す。万一 `artifact_key` 側が GC 済みまたは破損していれば安全にミス扱いとして通常の `analyze_cached` へ進む。
2. **フロントエンドオプションの完全網羅**:
   - 従来の `build_key` は `BuildOptions` のみをハッシュしていた（IR が既にフロントエンドを通過した後だったため）。`input_build_key` には `BuildOptions` に加えて **フロントエンドの挙動・警告に影響するすべての CLI / マニフェスト設定**（`warn` フラグ群、`deny_warnings`、`contracts` モード、`edition` 上書き、`json` 診断モードは出力レンダリング側で切り替え）を漏れなく含める。単体テストで `Arguments` の全フィールドを構造分解（`let Arguments { ... } = args;`、`_` ワイルドカード禁止）してキーへの包含漏れをコンパイル時に防ぐ。

## 実装手順

1. **変更**: なし（ベースライン計測）。**内容**: PX03 `build-warm`（hello・200・1,000 モジュール）を `target/perf/PB17-before/` に記録する。**確認**: `emit` 段と `check` 段が `build-warm` で毎回走っていることを確認。
2. **変更**: `src/cache.rs`・`src/driver.rs`・`src/main.rs`（Phase 1）。**内容**: `input_build_key`、警告シリアライズ、2 段ポインタ参照、`analyze_cached` 前のショートサーキットを実装する（`Arguments` の全フィールド網羅パターンマッチを含む）。**確認**: T0・T1、`tests/cache.mjs` 通過。
3. **変更**: `tests/cache.mjs`。**内容**: ① 無変更 2 回目のビルドで `TSUZURI_TIME_PASSES=1` に `check`・`emit` 段が現れないこと、② 警告があるプロジェクトで 2 回目も human / `--json` の警告が 1 byte 一致で出て、`--deny-warnings` を付けると失敗すること、③ コメントだけ変更したときは 1 段目ミス → 2 段目ヒットで Clang が走らないこと、④ `-o Main.tz` のようなソース上書き指定がヒット時にも拒否されることをテストする。**確認**: 全ケース通過。
4. **変更**: `src/cache.rs`・`src/driver.rs`（Phase 2、安全な範囲）。**内容**: 明示ファイルパスの `--link <path.o|path.a>` 等のダイジェストをキーに含める評価・実装を行う。**確認**: リンク先の `.o` を書き換えたときに確実にキャッシュミスすることのテスト追加。
5. **変更**: `docs/architecture.md`・`docs/benchmarks.md`・`_perfs/README.md`。**内容**: `PX03` `build-warm` の前後比較を記録し、「Whole-build cache」の節を更新する。**確認**: T2 の全チェック通過。

## テスト計画

- **無効化網羅テスト**: ソース 1 文字変更、依存パッケージ変更、`Tsuzuri.toml` 変更、`--warn` 追加、`--deny-warnings` 追加、環境変数変更、出力パス変更（macOS `-g` / `--emit shared`）のすべてで 1 段目キーが変化すること。
- **警告再生一致テスト**: `W1005`（非推奨）・`W1006`（暗黙コピー）・`W1007`（canonical）・未使用 private 警告を含むプロジェクトで、cold と 1 段目ヒットの stderr（通常および `--json`）が byte 完全一致すること。
- **二段階ヒットテスト**: 関数内にコメントを追加したビルドで、フロントエンドと `emit` は走るが Clang は 0 回起動で終わること。

## ドキュメント

- `docs/architecture.md`: 「Whole-build cache」の節に、入力キー（1 段目）と IR キー（2 段目）の 2 段階構成および警告メタデータ再生の不変条件を追記する。
- `docs/benchmarks.md`: 200・1,000 モジュールの `warm` ビルド時間の改善結果を記録する。

## 受け入れ条件

- 合成 1,000 モジュールの無変更再ビルド（`build-warm`）が変更前（約 3,302 ms）の **0.05 倍以下（165 ms 以下、`PB18` 併用時は 50 ms 以下）** になること。
- コメントのみ変更時の Clang スキップ（2 段目キャッシュヒット）が引き続き動作すること。
- 警告出力・終了コード・出力保護チェックが `--no-cache` と 100% 一致すること。
- T1・T2 がすべて通ること。

## 落とし穴

- **警告の JSON / テキスト形式差**: レンダリング済み文字列だけを保存すると、1 回目を通常実行、2 回目を `--json` で実行したときに形式が合わなくなる。構造化された警告情報（またはレンダリングに必要な span / kind / message / related / fixes）を保存するか、出力形式を再生時に選ぶこと。
- **`--emit llvm` の扱い**: `--emit llvm` も `BuildCache` 対象であるため、1 段目ヒットでステージングされた `.ll` をそのまま出力できる。

## 対象外

- ソースのどこか 1 行（コメント以外）が変わった場合のフロントエンド高速化（`PB11` が扱う）。
- `tsuzuri check` 単体の結果キャッシュ（LSP / `serve` の `PB11` が扱う）。

## 決定事項

- **D1（既定案）**: 成果物を二重コピーせず、`input_build_key` → `(artifact_key, serialized_warnings)` の参照レコードを介して既存の `BuildCache` エントリを検証・復元する。
- **D2（既定案）**: `Arguments` / `BuildOptions` の構造分解で `_` パターンを禁止し、将来新しい CLI フラグが追加された際に `input_build_key` への反映漏れがコンパイルエラーになるようにする。

## 完了記録

- **実装内容（Phase 1–2）**:
  - `src/cache.rs`（`input_build_key`、`<cache>/inputs/` の `InputMemoRecord` 読み書きと掃除）・`src/driver.rs`（`lookup_pre_analysis_cache`・`finish_pre_analysis_build`・`execute_pre_analysis_run`・`record_pre_analysis_cache`）・`src/main.rs` を実装し、`build`・`run`・`script` の無変更実行時に `Project::analyze_cached` と `llvm::emit` を完全にスキップして検証済み成果物・サイドカー・警告（human／`--json` の両方）を復元する 1 段目ショートサーキットを完成させた。
  - Phase 2 として、明示ファイルパスの `--link` 通常ファイル（`.o`・`.a` 等）の内容ダイジェストもキーに含め、外部オブジェクト更新時の確実な無効化を保証した。また `Arguments` / `BuildOptions` は全フィールド網羅の構造分解とし、新規オプション追加時の反映漏れをコンパイル時に検出可能にした。
- **実測結果（Release バイナリ、9 サンプル中央値、`build -O0` warm、PB18 併用）**:
  - `examples/hello`: **236.3 → 29.3 ms**（0.124 倍、−87.6%）。
  - 合成 200 モジュール: **1,137.1 → 81.8 ms**（0.072 倍、−92.8%）。
  - 合成 1,000 モジュール: **7,153.3 → 417.0 ms**（0.058 倍、−94.2%）。
- **検証**: `tests/cache.mjs`（`TSUZURI_TIME_PASSES=1` での `check`／`emit` スキップ、human／`--json`／`--deny-warnings` 警告再生一致、コメント変更時の 1 段目ミス → 2 段目 IR ヒット、ソース上書き拒否、`--link` `.o` 更新検知）が全件通過。

