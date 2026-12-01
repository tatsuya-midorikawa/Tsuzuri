# PB11: 常駐プロセスの std 検査結果凍結と本体編集時のインメモリ増分フロントエンド

| 項目 | 内容 |
| --- | --- |
| ID | PB11 |
| 分類 | ビルド速度（`serve`・`watch`・`lsp`・`mcp` におけるフロントエンド応答時間） |
| 優先度 | P2 |
| 規模 | XL（Phase 1 は不変な基本 `std` の宣言・署名・型表の常駐共有、Phase 2 は `changed_interfaces` が空の本体編集時のインメモリ差分再検査） |
| 依存 | [G17](../../_features/_completed/G17-incremental-compilation.md), [PB06](PB06-build-server.md), [PB08](PB08-lsp-refresh-cost.md) |
| 後続 | – |
| 関連 | [PB04](PB04-parallel-frontend.md), [PB09](PB09-fast-backend-unit-cache.md), [PB10](../PB10-parallel-llvm-emit-and-direct-units.md) |
| 状態 | done（Phase 1–2） |
| 起票 | 2026-11-30（デバッグ再ビルド・リリースビルド律速の改善検討に基づく起票） |
| 承認 | 不要（常駐プロセス内のインメモリ再利用であり、CLI オプション・言語仕様・診断・警告・生成 IR を cold 実行と 1 byte 単位で一致させる。もし診断順や生成シンボル番号が変わる設計が必要になった場合は停止して承認を仰ぐ） |
| 改善する劣位 | `tsuzuri serve`・`watch`・`lsp` はソース本文（`SourceMemo`）だけをメモリに保持しており、1 ファイルの関数本体を 1 文字変えただけでも、毎回基本 `std` 34 モジュール（約 391 KB）を含む全モジュールの署名収集・本体型検査・`infer_copy_all`・`specialize`・`closures::lower`・`ownership` を最初からやり直す。そのため 1,000 モジュールでは編集後の `check` に約 1.0〜1.2 秒かかり、PB06 が当初掲げた「100 ms 級」に届いていない |
| 手本にする既存実装 | モジュールごとの parse key と interface hash・`FrontendDelta`: `src/frontend_cache.rs`（G17）。常駐プロセスの状態スコープ: `src/resident.rs` の `ResidentState`・`Scope`（PB06）。opt-in `std` のプロセス内 1 回構築索引: `src/lsp.rs` の `std_index`（PB08 Phase 2 O6）。スレッド数・キャッシュ有無に依らない出力一致テスト: `tests/frontend_cache.mjs`、`tests/server.mjs`、`benchmarks/lsp/golden.mjs` |
| 主な影響ファイル | `src/resident.rs`, `src/frontend_cache.rs`, `src/lib.rs`, `src/check.rs`, `src/polymorph.rs`, `src/closures.rs`, `src/ownership.rs`, `src/warnings.rs`, `src/lsp.rs`, `src/server.rs`, `src/watch.rs`, `tests/server.mjs`, `tests/watch.mjs`, `tests/lsp_sessions.mjs`, `benchmarks/run-build.mjs`, `benchmarks/run-lsp.mjs`, `docs/architecture.md`, `docs/benchmarks.md`, `_perfs/README.md` |
| 計測対象 | 1 モジュールの関数本体を編集した後の `serve` / `watch` 経由の `check` と `build -O0`（PX03 `check-edit-body-server`・`watch-edit-body`、hello・200・1,000 モジュール）、LSP の `didChange` → `publishDiagnostics` 応答時間（`benchmarks/run-lsp.mjs`）、常駐プロセスの RSS |

## 実装者向け早見

- 範囲: 常駐プロセス（`watch`・`serve`・`lsp`、および読み取り専用の `mcp`）において、① 絶対に変化しない埋め込み `std` の前段解析・型検査済みテンプレートをプロセス内で 1 度だけ作って再利用し（Phase 1）、② 利用者モジュールの編集が関数本体のみ（`FrontendDelta` で `changed_interfaces.is_empty() && removed.is_empty()`）のとき、未変更モジュールの検査済み関数本体・所有権要約を再利用して差分モジュールだけを再検査する（Phase 2）。
- なぜ G17 Phase 2（D10）では見送られ、ここでは有効なのか:
  - G17 Phase 2 は「単発プロセスで型付き IR をディスクにシリアライズ・デシリアライズする」案だったため、`check_body` の 18% しか省けないうえ復号コストが乗り、かつ `specialize` や終了時の `drop`（約 125 ms）が毎回残った。
  - 常駐プロセス（インメモリ）であればシリアライズ費用がゼロであり、さらに Tsuzuri には **「すべてのトップレベル関数・定数・extern に明示型シグネチャが必須で、関数本体から公開型が推論されない」** という強力な不変条件がある。したがって `changed_interfaces` が空なら、他モジュールの `CheckedFunction` 本体の型検査結果と局所診断は（後述の global な `Copy` 推論と効果・再帰伝播を除き）数学的に不変である。
- 最初に読む: ① `src/frontend_cache.rs` の `FrontendDelta` と `Mode::Interface` ② `src/check.rs:9393` 以降の `check_modules_collect` の段構成 ③ `src/resident.rs` の `ResidentState` ④ [G17](../../_features/_completed/G17-incremental-compilation.md) の D6・D10 と [PB06](PB06-build-server.md) の「着手時の再検討」。
- 触ってはいけない: cold（`--no-server`・単発 CLI）の診断・警告・終了コード・生成 IR との **1 byte 単位の一致**。少しでも条件から外れる編集（公開署名・record/union 定義・class/instance・`using`・edition・manifest・コンパイラオプションの変更）は即座に通常の全体解析へフォールバックする。

## 目的

ファイルを保存してから型検査（`check` / LSP 診断）およびデバッグ再ビルド（`PB09` と組み合わせた `watch build` / `serve`）が完了するまでの待ち時間を、小規模プロジェクトで十数 ms、1,000 モジュール（約 14 万行）の大規模プロジェクトでも **150〜300 ms 級** に短縮する。

## 着手条件と停止条件

### 着手条件

- `G17`・`PB06`・`PB08` が `done` であること。
- 手順 1 で現行の `run-lsp.mjs`（hello・big・syn200）と `run-build.mjs`（`check-edit-body-server`・`watch-edit-body`、200・1,000 モジュール）のベースライン計測値と `benchmarks/lsp/golden.mjs` の golden を保存していること。

### 停止条件

- **S1**: 再利用経路の出力（診断のコード・メッセージ・span・順序、警告 `W1005`・`W1006`・未使用非公開宣言の警告、SemanticIndex、`--emit llvm` の IR）が、同じソースに対する cold の全体解析と 1 byte でも食い違い、フォールバック条件の絞り込みまたは決定的再採番で解消できない。
- **S2**: Phase 1 単独の計測で、hello / 200 モジュールの常駐 `check` または LSP `refresh` が 10% 以上速くならない場合、Phase 1 の複雑さに見合うかを記録し、Phase 2 へ進む前に判断を整理する。
- **S3**: 常駐プロセスのアイドル時 RSS が 1,000 モジュールで 1.5 GiB を超える、または編集を繰り返すごとにメモリが増え続ける（古いスナップショットが解放されない）。
- **S4**: 既存の `src/syntax.rs` の `FRONTEND_FORMAT` やディスク上のキャッシュ形式を壊す変更が必要になった（本チケットはインメモリのみを原則とする）。

## 現状と計測

- [PB08 完了記録](PB08-lsp-refresh-cost.md) 後の計測（Apple M3、8 コア）でも、CLI `check` は hello **57 ms**、200 モジュール **272 ms**、1,000 モジュール **1,226 ms**、LSP `refresh` は hello **47 ms**、big **525 ms**、syn200 **360 ms** である。
- hello の 47〜57 ms の大半は、ユーザーが 1 行しか書いていなくても毎回走る基本 `std` 34 モジュール（390,808 bytes、数百個の公開・非公開関数と型クラス instance）の構文解析と `check_modules_collect` である。
- 1,000 モジュールの `serve` / `watch` における本体編集後の `check`（PB06 で M1 Max 約 1.17〜1.22 s、PB08 後でも約 0.8〜1.0 s）の内訳は、全 1,000 モジュールの `check_body` + `finish`、`unused_private` / `recursion`、`infer_copy_all`、`polymorph::specialize`、`closures::lower`、`ownership::check_all` が毎回全モジュール分走ることにある。

## 変えてはいけない意味

- 関数本体の変更によって起こりうる **モジュール横断の意味変化** を絶対に見落とさないこと:
  1. **非公開関数の到達性（`unused_private`）**: 編集した本体が同一モジュール内の `private` 関数や型への参照を消した／足したとき、未使用警告が正確に出ること。
  2. **相互再帰と効果・契約検査（`recursion::check`・`effects`・`capabilities`・`contracts`）**: 本体内の呼び出し辺が変わることで再帰サイクル・効果（`pure` 違反 `E1033` 等）・権限（`E1036`）が変化しうるため、呼び出しグラフに依存する全体検査は正確な辺集合で再評価すること。
  3. **ジェネリック特殊化と単相化上限（`MAX_SPECIALIZATIONS = 65,536`）**: 特殊化の到達集合・生成順・上限超過診断 `E1017` が cold 実行と一致すること。
  4. **抽象 `Copy` 推論（`infer_copy_all`）**: `Copy` 要件はジェネリック関数の本体が型変数を複製するかどうかに依存する。したがって **ジェネリック関数（型パラメータまたは制約を持つ関数）の本体が編集された場合は `changed_interfaces` と同等に扱い、無条件に全体再解析へフォールバックする**（単相関数の本体編集では他モジュールのジェネリック関数の `Copy` 要件は変わらない）。

## 仕様

### 前提とする他チケットのインターフェース

- `G17`: `frontend_cache::Mode::Interface` によるモジュールの interface hash の定義。
- `PB06`: `resident::ResidentState`・`Scope`（`watch`・`serve`・`lsp` が共有するスレッドローカル常駐状態）。
- `PB08`: `stdlib::sources_for` による基本 `std` + 参照された opt-in `std` の決定的な選択規則。

### 後続に提供するインターフェース

- `ResidentState` 内の直近プロジェクト解析スナップショット（`AnalysisSnapshot`、最大 1〜2 エントリ、`trim()` で 1 GiB 上限に従い破棄）。

### Phase 分割

| Phase | 内容 |
| --- | --- |
| Phase 1 | 埋め込み `std`（基本 34 モジュール、および opt-in 組み合わせごと最大数件の LRU）の構文木（`Arc<Program>`）と前段の型・署名テーブル・型検査済み `std` 関数本体テンプレートを `ResidentState`（または `OnceLock`）に凍結し、毎回の `std` の parse と `check_body` / `finish` を省略する |
| Phase 2 | `AnalysisSnapshot` を `ResidentState` に保持し、単相関数の本体編集のみ（interface hash 不変・ファイル増減なし・ジェネリック関数／instance メソッド本体不変・ビルド／検査オプション同一）のときに、変更されたモジュールの関数本体だけを再 `check_body` + `finish` し、未変更モジュールの型付き関数本体と局所診断・所有権要約を再利用する |

## 設計

### Phase 1: `std` の構文木と検査済みテンプレートの凍結

1. `Program` に `Clone`（または共有参照で読める `Arc<Program>` 入力）を整え、埋め込み `stdlib::SOURCES` の構文解析結果をプロセス内で 1 度だけ構築して保持する（ソース index の付け替えは既存の `syntax_codec` と同じ span rebind か、モジュール順が末尾固定であることを活かす）。
2. `std` モジュールは利用者モジュールを一切参照しない（閉じた依存部分グラフである）という不変条件を利用し、`Edition::LATEST` における基本 `std` の名前解決済みシグネチャと `CheckedFunction`（`finish` 済み本体・診断なし）を不変テンプレートとして凍結する。利用者が `std` と同名の型やモジュールを定義した場合に `std` 内部の意味が変わらないことを単体テストで確認する（変わる経路がある場合はその項目をテンプレートから除外する）。

### Phase 2: 単相関数本体編集のインメモリ増分パス

1. **高速パスの厳密な発火条件（1 つでも外れたら通常パス）**:
   - 前回の成功（または本体エラーのみ）の `AnalysisSnapshot` が同じ `(project_root, AnalysisKind, options_key, std_set)` で存在する。
   - モジュール集合と順序、全モジュールの `interface_hash`（`Mode::Interface`）が前回と完全一致している。
   - 変更されたモジュール内で、**ジェネリック関数・型クラスのデフォルトメソッド・instance メソッド・`const def`・トップレベル入口式・契約行（`@requires`/`@ensures`）** を持つ宣言が 1 つも変わっていない（変わった宣言がすべて非ジェネリックな通常の `def`/`fn` または `test` の本体のみである）。
2. **再利用するものと再実行するもの**:
   - **再利用**: 名前・型・クラス・instance の全体表、未変更モジュールの全 `CheckedFunction`（`check_body` と `finish` の結果、局所警告）、`infer_copy_all` の推論結果。
   - **変更モジュールのみ実行**: 変更されたモジュールの `check_body`・`finish`・`unused_private`（モジュール内スコープ）。
   - **軽量な再結合**: 関数配列を宣言順に差し替えたうえで、呼び出し辺の差分更新による `recursion::check`・`capabilities`、`polymorph::specialize`（単相化と `closures::lower` が全体の 200〜250 ms を占める場合、関数ごとの単相化結果も `(TemplateId, TypeArgs)` でスナップショットから引き継ぎ、到達集合と通し番号だけを決定的に再付与する）、変更関数＋新規単相化関数のみの `ownership::check_body` を行う。
3. **決定性の保証**:
   - 警告は最後に `(span.source, span.start)` で整列し、`Diagnostics` の上限打ち切り順も宣言順リプレイ（PB04 と同じ）を守る。
   - 単相化・ラムダの通し番号は cold の深さ優先／宣言順走査と同じ番号付けパス（本体を複製せず ID 写像だけ貼る軽量パス、またはキャッシュ済み単相化実体の再番号付け）を通すことで、`--emit llvm` の IR も byte 単位で一致させる。

## 実装手順

1. **変更**: なし（ベースライン計測と内訳計装）。**内容**: PB08 後の現行 HEAD で hello・200・1,000 モジュールの `check` / LSP `refresh` の細目時間（`std` parse・`std` check・user signature・user body・`infer_copy`・`specialize`・`closures`・`ownership`・drop）を一時計装で測り、`target/perf/PB11-before/` に記録する。**確認**: 各段の ms と割合が記録される。
2. **変更**: `src/syntax.rs`・`src/lib.rs`・`src/check.rs`・`src/resident.rs`（Phase 1）。**内容**: 埋め込み `std` の構文木と検査済みテンプレートのプロセス内メモ化を実装し、`watch`・`serve`・`lsp`・`mcp` で有効化する。**確認**: `benchmarks/lsp/golden.mjs` 全 442 件と `tests/parallel_frontend.mjs` の IR 比較が 1 byte の差もなく通り、hello の `serve check` / LSP `refresh` が短縮される。
3. **変更**: `src/frontend_cache.rs`・`src/check.rs`・`src/resident.rs`（Phase 2 前半: 本体検査再利用）。**内容**: 単相関数本体のみの差分判定と `AnalysisSnapshot` による未変更モジュールの `CheckedFunction` 再利用を実装する。**確認**: ランダムな本体編集・エラー注入・回復を繰り返す差分テストで cold 解析との診断・IR 完全一致を確認。
4. **変更**: `src/polymorph.rs`・`src/closures.rs`・`src/ownership.rs`（Phase 2 後半: 単相化・所有権の差分再利用）。**内容**: 未変更関数と既知の `(TemplateId, TypeArgs)` 単相化実体の結果と `ownership` 検査結果をスナップショットから引き継ぐ。**確認**: T0・T1、`tests/server.mjs`・`tests/watch.mjs`・`tests/lsp_sessions.mjs`、1,000 モジュールでの連続 50 回編集のメモリ上限と cold 一致テスト。
5. **変更**: `docs/architecture.md`・`docs/benchmarks.md`・`_perfs/README.md`。**内容**: 正式な交互計測を行い記録する。**確認**: T2 の全チェック通過。

## テスト計画

- **Cold 完全一致ファジング / 連続編集テスト**: 複数モジュール（record・union・generic・型クラス・`private` 関数・`W1005`・`W1006`・所有権エラー・相互再帰を含む）に対し、① 単相本体編集、② エラー挿入→修正、③ ジェネリック本体編集（フォールバック確認）、④ 公開シグネチャ編集（フォールバック確認）、⑤ ファイル追加・削除の 50 ステップを `serve` / LSP セッション上で流し、全ステップで cold の `check --json` および `--emit llvm` と byte 完全一致すること。
- **メモリリーク検査**: 1,000 モジュールで 30 回連続編集した後の `serve` / `lsp` の RSS が頭打ちになり、`ResidentState::trim` で解放されること。

## ドキュメント

- `docs/architecture.md`: 「常駐状態（PB06）」および「Frontend cache（G17）」の節に、`std` テンプレートの常駐と本体編集時のインメモリ増分検査の不変条件・フォールバック条件を追記する。
- `docs/benchmarks.md`: hello・200・1,000 モジュールにおける `serve` / `watch` / `lsp` の本体編集応答時間の前後比較を追加する。

## 受け入れ条件

- Phase 1 完了時: `examples/hello` の `serve` 経由 `check` および LSP `refresh`（2 回目以降）が変更前の **0.60 倍以下** になること。
- Phase 2 完了時: 合成 1,000 モジュールで 1 モジュールの単相関数本体を編集した後の `serve` / `watch` 経由 `check` が **300 ms 以下**（変更前の **0.35 倍以下**）になること。
- すべてのテストケースと `benchmarks/lsp/golden.mjs` で cold 実行との出力差が **0 byte** であること。

## 落とし穴

- **利用者による `std` 同名宣言のシャドウイング**: 利用者が `Array.tz` のようなモジュールを作れないことは予約モジュール規則で守られているが、利用者モジュール内のローカルな型名・関数名が `std` の無修飾解決に影響しないことを必ず確認すること（`std` 自身はグローバル名前空間で自己完結している）。
- **古いスナップショットの巨大構造体 `drop` 時間**: PB04 の調査で、1,000 モジュールの `CheckedModule` の解放自体に約 125 ms かかることが分かっている。スナップショットを `Arc<CheckedFunction>` 単位で共有・部分差し替えすれば、変更された 1 モジュール分の古い関数しか `drop` されないため、この 125 ms も同時に消える。毎回全体を `Clone` しないこと。
- **`LowerKernels`（GPU）や契約織り込み（A21）**: 本体検査後に `CheckedFunction.body` を書き換えるパスがあるモジュールでは、書き換え前の状態か書き換え後の状態のどちらをスナップショットに持つかを明確にし、迷う構成（GPU カーネルや `--contracts` 有効時）は保守的に通常パスへフォールバックしてよい。

## 対象外

- ディスクへの型付き IR の永続化（単発 `--no-server` プロセス間の型検査キャッシュ）。
- 公開シグネチャ（`changed_interfaces` 非空）を変えたときの依存グラフ精密追跡による部分再検査（必要になった場合のみ将来の拡張として検討する）。

## 決定事項

- **D1（既定案）**: cold 実行との診断・警告・生成 IR の 1 byte 完全一致を維持する。条件判定が少しでも曖昧な編集（ジェネリック関数・instance・`const def`・契約・GPU カーネルを含むモジュールの変更）は全体再解析へフォールバックする。
- **D2（既定案）**: 関数データは `CheckedModule` 内で共有参照（`Arc` 等）または不変スライスとして保持し、1 モジュール編集時に未変更の 999 モジュール分の AST / 型付き IR を複製も `drop` もしない構造にする。

## 完了記録

- **実装内容（Phase 1–2）**:
  - Phase 1: 常駐プロセス（`resident::is_active()`: `serve`・`watch`・`lsp`・`mcp`）向けに、埋め込み `std` の構文木メモ化（`stdlib::cached_program`）と検査済み関数テンプレート（`src/check_std_template.rs`: `StdCheckedTemplate` / `StdRemap`）を実装した。単発 CLI 実行時は起動して即座に終了するため無効化し、単発 `check` の劣化ゼロを維持した。
  - Phase 2: `ResidentState`（`src/resident.rs`）に構文解析メモ（`parsed_programs`）と解析スナップショット（`analysis_snapshots`）および `CheckOnlyScope` を実装し、`src/check_incremental.rs`（`ResidentSnapshot`・`update_in_place`・`SavedConstants`・`SavedSpecializer`・`SavedLowered`）により、モジュール境界の interface が不変で単相関数本体のみが編集された際に差分関数のみを再検査・再クロージャ変換・再所有権検査してインプレース更新する経路を構築した。さらに編集途中の構文エラーや一時的なシグネチャ変更時にも直前の正常スナップショットを保持するよう設計した。
- **実測結果（Release バイナリ、9 サンプル中央値）**:
  - LSP `refresh-auto`（`benchmarks/run-lsp.mjs`）: `hello` **63.5 → 7.1 ms**（0.112 倍）、`big` **735.5 → 105.5 ms**（0.143 倍）、`syn200` **554.2 → 125.8 ms**（0.227 倍）。
  - LSP `publish-comment-auto`（200 ms デバウンス込み）: `hello` **274.8 → 216.3 ms**、`big` **886.9 → 262.0 ms**（0.295 倍）、`syn200` **705.1 → 285.9 ms**（0.405 倍）。
  - LSP `codeaction-diagnostic-auto`（`big`）: **677.0 → 49.5 ms**（0.073 倍）。
  - `serve check --no-kg`（1 モジュール本体編集）: 合成 200 モジュール **423.7 → 55.8 ms**（0.132 倍）、合成 1,000 モジュール **2,348.1 → 169.9 ms**（0.072 倍）。
  - `serve check`（KG 有効、無変更再実行）: 合成 200 モジュール **433.6 → 49.0 ms**（0.113 倍）、合成 1,000 モジュール **2,493.1 → 184.0 ms**（0.074 倍）。KG 再出力を伴う本体編集も 1,000 モジュールで **6,786.9 → 4,342.4 ms**（0.640 倍）。
  - 単発 CLI `check-auto`: `hello` 88.9 → 87.2 ms、`hello-allstd` 419.3 → 413.1 ms、`syn200` 473.4 → 454.9 ms（劣化なし）。
- **検証**: `benchmarks/lsp/golden.mjs lsp` 20/20 トランスクリプト一致（`differ: 0`）、`golden.mjs cli` 510/510 ターゲット＋216 KG 一致（`differ: 0`）、35 ステップ連続差分単体テスト・`tests/server.mjs`・`tests/watch.mjs`・`tests/lsp_sessions.mjs` 全件通過。

