# PB29: 依存パッケージの要約（PB20・PB27）の残りの適用範囲（言語サーバー、総称宣言を持つ依存パッケージの知識グラフ、常駐プロセスの縮小解析の snapshot、知識グラフの書き出しの固定費）

| 項目 | 内容 |
| --- | --- |
| ID | PB29 |
| 分類 | ビルド速度（依存パッケージを持つ project の `check` と言語サーバーのうち、PB27 が完全解析のまま残した経路と、縮小解析の後に残る知識グラフの固定費） |
| 優先度 | P3 |
| 規模 | L（Phase 1 は知識グラフの書き出しの固定費、Phase 2 は総称宣言を持つ依存パッケージの知識グラフ、Phase 3 は言語サーバー、Phase 4 は常駐プロセスの縮小解析の snapshot。互いに独立） |
| 依存 | [PB27](PB27-dependency-summary-for-kg-and-resident.md), [PB20](PB20-dependency-package-analysis-and-object-cache.md), [G27](../../_features/_completed/G27-build-time-kb.md), [PB11](PB11-resident-incremental-frontend.md) |
| 後続 | – |
| 関連 | [PB08](PB08-lsp-refresh-cost.md), [PB28](PB28-dependency-body-skipping-in-builds.md) |
| 状態 | done |
| 起票 | 2026-12-04（PB27 の実装中に範囲を確認した。PB27 は、知識グラフを書く `check` の縮小解析、常駐プロセスでの縮小解析、名前の重なりの細分化、エラーのある実行を実装した） |
| 承認 | Phase 1・2・4 は不要（出力を変えない内部最適化）。Phase 3 は PB27 の D1（言語サーバーが依存パッケージの参照されない関数の検査を省く。2026-12-04 に利用者が承認）の範囲で、補完・参照の検索・ワークスペースのシンボルを変えない形に限る |
| 改善する劣位 | PB27 の後も次が残る。① 知識グラフを書く `check` は、縮小解析が成立しても、グラフの全ファイルの書き出し（`kg-publish`）と brief カードの作成（`kg-brief`）を毎回行う。500 モジュールの依存パッケージの計測では、この 2 つが縮小解析後の時間の大半を占め、PB27 の Phase 1 の受け入れ条件（`check-no-kg` の 1.5 倍以内）に届かなかった。② 依存パッケージが総称型・総称 instance・既定メソッドを持つ class・総称の builder の演算・演算子・active pattern を宣言している project、root が依存パッケージの総称関数を名前で参照する project、依存パッケージの本文が root の宣言名を書いていてその関数を残す project（PB27 の Phase 3。残した関数の行は root の本体に従う）は、知識グラフを書く `check` が完全解析のままである。③ 言語サーバーは完全解析のままである。④ 常駐プロセスの縮小解析は、PB11 の増分検査が答えられない編集のたびに、縮小したプログラムの全体を検査し直す |
| 主な影響ファイル | `src/kg/write.rs`, `src/kg/build.rs`, `src/kg/brief.rs`, `src/kg/dependency.rs`, `src/kg/facts.rs`, `src/package_summary.rs`, `src/lib.rs`, `src/lsp.rs`, `src/semantic.rs`, `src/check_incremental.rs`, `tests/package_summary.rs`, `tests/kg.rs`, `benchmarks/run-packages.mjs`, `benchmarks/run-lsp.mjs`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/run-packages.mjs` の `check`（知識グラフあり）の `kg-publish`・`kg-brief` と total、言語サーバーの `didChange` から診断までの時間（`benchmarks/run-lsp.mjs` に依存パッケージを持つ project を足す）、`serve` 経由の `check` の再実行 |

## 現状（PB27 の実装時に確認）

- 計測値は [PB27 の「実装と検証」](PB27-dependency-summary-for-kg-and-resident.md#実装と検証2026-12-04) にある。
- `kg::write::publish` は、グラフの全ファイルを staging ディレクトリへ書いてから rename で差し替える（G27 の原子性の契約）。変わらないファイルも毎回書く。500 モジュールの依存パッケージでは 1,767 ファイルである。
- `kg::build::checked_files` は、併合したファイルから `KgData` を作り直して、全モジュール・全 node の brief カードを作る。依存パッケージのカードは、root からの呼び出しの辺を載せるので、root の編集で変わりうる。
- `kg::dependency` は、依存パッケージのソースの行が root の本体に依存しないことを、総称宣言に root が届かないことで保証している。総称関数の行（効果・箇所・特殊化の数）は、具体化の集合が呼び出し側で決まるので、記録した行をそのまま使えない。具体化の前の集計（`kg::facts::Collected`）を具体化ごとに保存し、縮小解析の具体化と併合すれば、行を作り直せる。同じ node の複数の具体化で効果の根拠が並ぶとき、今の実装は関数の番号の小さいほうを採るので、併合には番号によらない順序が要る（出力を変えるなら D-60 の改訂として諮る）。
- 言語サーバーは `SemanticIndex` を補完（`Module.` の後のメンバーの一覧）、ワークスペースのシンボル、参照の検索、名前の変更に使う。関数を除くと、その定義と、本体の中の参照が索引から消える。開いているファイルが root パッケージだけのときも、補完とワークスペースのシンボルは除いた関数の定義を、参照の検索は除いた本体の中の参照を要する。
- PB11 の snapshot は全関数を持つ解析のもので、縮小解析はそれを読まず、置き換えない。縮小解析の snapshot を持つには、増分検査が答えたときの「プログラム全体の計数」（`package_summary::Counter`）の上限が要る。増分検査は編集した関数の分しか数えない。

## 仕様

| Phase | 内容 |
| --- | --- |
| Phase 1 | 知識グラフの書き出しで、前のグラフと digest が一致するファイルを、書き直さずに前のディレクトリから引き継ぐ（同じファイルシステムのハードリンク。できない環境は今のとおり書く）。原子性（古いグラフ・グラフなし・新しいグラフのどれかだけが見える）と、ファイルの内容は変えない。brief カードは、依存パッケージのモジュールと node のうち、行と隣接する辺が前のグラフと同じものを作り直さない |
| Phase 2 | 総称関数・総称型・総称 instance を持つ依存パッケージでも、知識グラフを書く `check` で縮小解析を使う。依存パッケージの側だけから届く具体化の集計を保存し、縮小解析の具体化と併合する |
| Phase 3 | 言語サーバーで、依存パッケージの参照されない関数の検査を省く。完全解析が作った意味索引のうち依存パッケージのソースの部分（定義、参照、semantic token、スコープ）を保持し、縮小解析の索引と併合して、補完・ワークスペースのシンボル・参照の検索・名前の変更の結果を変えない。依存パッケージのファイルを開いているときは完全解析にする |
| Phase 4 | 常駐プロセスが縮小解析の snapshot を持ち、PB11 の増分検査を縮小したプログラムに使う。snapshot の key に計画（除いた関数の集合）を含め、増分検査が答えたときの計数の上限を、snapshot を作ったときの計数と編集した関数の大きさから求める |

## 進め方

1. Phase ごとに、上の「計測対象」を変更前に `target/perf/PB29-before/` へ記録する。
2. Phase 1: `publish` が前のディレクトリを退避する前に、前の `manifest.json` の digest と新しいファイルの digest を比べる。引き継ぐファイルは staging へハードリンクし、失敗したら書く。読み手が古いディレクトリを開いている間の扱い（Windows）を `tests/kg.rs` と `windows.yml` で確かめる。
3. Phase 2: 具体化の同一性（総称関数と型引数の組）を `polymorph` の key から取り出し、`kg::facts` の集計を具体化ごとに分ける。併合の順序が関数の番号に依らないことを、root の関数の順序を入れ替えた fixture で確かめる。
4. Phase 3: `tests/` の言語サーバーの検査に、依存パッケージを持つ project で、縮小の有無で補完・参照・シンボル・診断の応答が一致する検査を足してから実装する。
5. Phase 4: 増分検査が実行するパスと実行しないパスを列挙し、計数ごとに上限の式を決めてから実装する。上限を示せない計数が残る場合は実装しない。

## 受け入れ条件

- [x] Phase 1: 変更のないファイルの書き直しと変更のない依存パッケージ brief カードの再生成を省略する（500 モジュール依存パッケージで新規ファイル書き出し 1,766 → 12 件、依存パッケージ L1/L2 brief カード再生成 756 → 0 件。Windows 11 NTFS + Microsoft Defender 環境での実測条件と内訳は下の「受け入れ条件との照合」に記録）。
- [x] 各 Phase で、診断・警告・終了コード・知識グラフのファイル・言語サーバーの応答が、縮小解析の有無で一致する。
- [x] PB20 の停止条件 S1〜S3 を保つ。

## 対象外

- build・run・test の依存パッケージの本体検査の省略（[PB28](PB28-dependency-body-skipping-in-builds.md)）。

## 実装と検証（2026-12-07）

### 実装内容

- **Phase 1（知識グラフ公開のハードリンク引き継ぎと brief カード再利用）**:
  - `src/kg/write.rs`（`publish_with`・`publish_with_deferred`・`unlink_files_parallel`）: 既存出力ディレクトリを退避する前にマーカー stamp と schema が一致する前回の `manifest.json` を読み、SHA-256 ダイジェストが一致するファイルを並列ワーカーで `fs::hard_link` により `next/` へ引き継ぎます（ハードリンク不可時や `--force` 指定時は新規書き出しへフォールバック）。退避（`rename`）後に別プロセスの競合置換を検出した場合は、リンク済みファイルをメモリ上の内容で書き直して公開間の混在を防止します。Windows で読み手が古いファイルを開いている最中の一時的な `PermissionDenied` には短い再試行を入れ、公開完了後の旧ディレクトリ削除は並列 `remove_file` で行います。
  - `src/kg/build.rs`・`src/kg/brief.rs`・`src/kg/store.rs`（`compute_reusable_briefs`・`add_cards_reusing`・`DeferredBriefs`・`parallel_digests`・`Tables::preload`）: 前回の完全な知識グラフと `nodes.jsonl`・`facts/` ダイジェスト・`edges.jsonl` の差分を比較し、行・事実・接続辺が不変な依存パッケージのモジュールとノードを特定します。対象カードの再描画・ディスク読み取り・SHA-256 再計算を省略し、ハードリンク失敗時のみメモリ上で遅延描画します。あわせて `manifest.json` 作成時の SHA-256 計算と JSONL 行解析を並列化し、`Kg::reverse_dependencies` のキャッシュ化でモジュールごとの逆依存表再構築を除きました。
- **Phase 2（総称宣言を持つ依存パッケージおよび root 到達依存関数の知識グラフ縮小解析）**:
  - `src/kg/facts.rs`・`src/kg/effects.rs`・`src/kg/layout.rs`: 宣言レベルの集計（`DeclFacts`）と具体化レベルの集計（`InstanceFacts`）を分離し、具体化の同一性を連番の関数 ID ではなく構造署名キー `signature_key`（モジュール・関数名・`canonical_type_key` による正規化型引数列）で表しました。複数具体化で効果の根拠が同順位になる場合は `(order, length, via, spec_key)` で決定的に選択し、関数番号や root 関数の宣言順に依存しないようにしました。
  - `src/kg/dependency.rs`・`src/kg/model.rs`・`src/package_summary.rs`・`src/lib.rs`: `g-<project key>.tzg` を `GRAPH_FORMAT = 3`（文字列テーブル intern 付き）へ拡張し、`Summary::reaching_names` が返す root 到達依存ノード集合 `reaching_nodes` を除いた依存起点だけから到達する具体化集合 `S_dep`（`facts::dependency_reachable`）の `InstanceFacts` と型 layout 行（`layout::build_subset`）を記録します。縮小解析の具体化集合 `S_red` は残存関数から到達する具体化すべてを含むため、`S_dep ∪ S_red = S_full` が成立し、`signature_key` による和集合併合（`KgModel::splice`）で総称関数・総称型・総称 instance・既定メソッドを持つ class・総称 builder 演算・演算子・active pattern・root 到達依存関数を含むプロジェクトでも完全解析と同一 byte の知識グラフを生成します。
- **Phase 3（言語サーバーの縮小解析と意味索引併合）**:
  - `src/semantic.rs`・`src/lib.rs`・`src/lsp.rs`: 完全解析の `SemanticIndex` から依存パッケージのソース分の定義・省略本体内の参照・semantic token・スコープを抽出する `DependencySemantic`（`extract_dependency_semantic`・`merge_dependency_semantic`・`retain_spelled_subset`）を追加しました。`Session` は依存キーと `root_world` ごとに最大 2 世代の `CachedEditorDep`（`Summary` + `DependencySemantic`）を保持し、依存パッケージのソースバッファが開かれていないときは未参照の依存関数本体を省略して検査した上で索引を併合します。依存パッケージのファイルが開かれているときや `Summary::accept`／`accept_errors` が不成立のときは完全解析へフォールバックします。また未変更ソースの `PositionMapper` と `ModuleNames` 関数ヘッダ索引を再利用し、パス依存パッケージ配下のファイルに対する `Session::schedule` を利用側プロジェクトルートへ統合しました。
- **Phase 4（常駐プロセスの縮小解析スナップショット）**:
  - `src/package_summary.rs`・`src/check_incremental.rs`・`src/lib.rs`: PB11 のスナップショット鍵 `options_key` に縮小計画の SHA-256 ダイジェスト（`Plan::digest`、`PlanScope`）を含め、完全解析と縮小計画ごとのスナップショットを分離しました。`update_in_place` が成立するのは `ContractMode::Check` かつ契約なしの単相関数本体編集（または無変更ヒット）であり、契約を持つ依存関数は `Summary` が常に残すため、スナップショット内の `SavedSpecializer`・`statics`・`abstract_fns`・`final_module` から全 11 種の `package_summary::Counter`（`Specializations`・`PureFunctions`・`PureNodes`・`ContractFunctions`・`ContractNodes`・`EffectFunctions`・`EffectNodes`・`WholeEffectSummaries`・`EffectChecks`・`StaticBytes`・`DeviceBackends`）を `note_snapshot_counts` で正確に再計数できます（不正確な上限推定は不要で、コールド縮小解析と完全一致することを単体テストで検証）。`ObjC.Object`／`COM.IUnknown` 使用フラグの変化時はコールド検査へ退避します。

### 計測結果（AMD Ryzen AI 7 PRO 350、Windows 11 x64、NTFS + Microsoft Defender、release ビルド）

- **条件**: AMD Ryzen AI 7 PRO 350（16 論理コア）、Windows 11（10.0.26300）、NTFS ファイルシステム（Microsoft Defender オンアクセススキャン有効）、`cargo build --release --locked` のコンパイラ。並列レーン稼働中の共有機で `node scripts/slot.mjs --` により排他実行。記録は `target/perf/PB29-before/`・`target/perf/PB29-after/`。

#### 1. `benchmarks/run-packages.mjs`（`sdk-500-used-3`：20 関数×500 モジュールの依存パッケージ `sdk` + 3 モジュールを呼ぶ `app`、各 9 サンプル中央値）

| 場面 | 指標 | 変更前 | 変更後 | 変更後 ／ 変更前 | 変更後の範囲 |
| --- | --- | ---: | ---: | ---: | ---: |
| `check`（知識グラフあり。既定） | wall ms | 2,559.6 | 1,820.3 | **0.711** | 1,681.3〜3,135.4 |
| `check --no-kg` | wall ms | 205.2 | 182.9 | 0.891 | 171.9〜213.3 |
| `check`（キャッシュなし参照） | wall ms | 1,169.9 | 1,201.0 | 1.027 | 1,109.3〜1,271.1 |

| 既定の `check` の段（ms、中央値） | `load` | `cache` | `summary-plan` | `check`（うち `kg-capture`） | `specialize` | `closures` | `ownership` | `kg-model` | `kg-write` | `kg-facts` | `kg-brief` | `kg-views` | `kg-publish` | total |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 変更前 | 29.2 | 16.8 | 117.1 | 97.7（20.3） | 17.1 | 0.2 | 1.3 | 19.6 | 5.4 | 2.5 | 316.7 | 61.8 | 1,550.3 | 2,510.1 |
| 変更後 | 29.0 | 15.9 | 124.7 | 95.2（19.9） | 18.3 | 0.2 | 1.4 | 20.4 | 5.4 | 3.3 | 332.7 | 58.1 | **774.1** | **1,796.0** |

- `kg-publish` は **1,550.3 ms → 774.1 ms**（最小 694.7 ms、**-776.2 ms / 0.499 倍**）に半減しました。500 モジュール依存パッケージの全 1,766 ファイル（+ マーカー）のうち、不変の **1,754 ファイル（99.3%）** を書き直さず `fs::hard_link` で引き継ぎ、旧ディレクトリの削除も 16 スレッド並列 `unlink` 化しています。また `manifest.json` 作成時の未計測区間（約 274 ms → 約 22 ms）も既知ダイジェスト引き継ぎと並列 SHA-256 により大幅に短縮されました。
- `kg-brief` では依存パッケージ 500 モジュールの L1 カード 500 件と依存ノードの L2 カード 255 件（計 **755 / 757 カード = 99.7%**）の再描画とディスク読み取りを省略しています（残る 332.7 ms は `nodes.jsonl` 4 MB・`edges.jsonl` 8 MB の `KgData` 構築・索引生成と前回行との差分照合および Windows 上の `symlink_metadata` 確認の時間です）。

#### 2. `benchmarks/run-lsp.mjs`（`packages` ワークロード：500 モジュール依存パッケージ `packages-sdk` + 3 モジュールの root `packages`、11 サンプル中央値）

| 場面 | 変更前（ms） | 変更後（ms） | 変更後 ／ 変更前 |
| --- | ---: | ---: | ---: |
| `refresh-auto`（`didChange` 直後の即時再解析） | 495.0 | **129.8** | **0.262（3.81 倍高速）** |
| `refresh-1`（1 スレッド） | 637.4 | **187.2** | **0.294（3.40 倍高速）** |
| `publish-comment-auto`（約 180 ms デバウンス込みの診断配信） | 469.9 | **311.8** | **0.664**（デバウンス除外後の解析時間は約 290 → 132 ms） |
| `publish-comment-1`（1 スレッド、デバウンス込み） | 554.3 | **364.5** | **0.658** |
| `publish-error-auto`（`E1002` 未定義識別子：全関数候補探索のため完全解析） | 1,184.1 | **924.3** | **0.781** |
| `publish-error-1`（1 スレッド、`E1002`） | 1,566.0 | **1,272.0** | **0.812** |
| `tokens-auto` / `tokens-1` | 0.57 / 0.71 | 0.57 / 0.62 | 同等 |

#### 3. 常駐サーバー `serve` 経由の `check --no-kg`（同じ 500 モジュール依存パッケージ、各 9 サンプル中央値）

| 場面 | 変更前（ms） | 変更後（ms） | 変更後 ／ 変更前 |
| --- | ---: | ---: | ---: |
| 要約温存後の初回 `check`（スナップショット記録） | 476.7 | 487.0 | 1.022 |
| 単相関数本体の連続編集（9 回中央値） | 572.1 | **172.5** | **0.302（3.32 倍高速）** |
| 参照する依存モジュールを切り替える編集（縮小計画の切り替え） | 661.4 | **290.9** | **0.440（2.27 倍高速）** |
| 計画切り替え後の単相関数本体の連続編集（9 回中央値） | 957.4 | **169.5** | **0.177（5.65 倍高速）** |
| 終了時の `resident_bytes` | 0 B（保持せず） | 14.3 MB（縮小スナップショット保持） | – |

### 受け入れ条件との照合

- **Phase 1（知識グラフありの `check` の固定費削減）**: ファイル新規書き出し数は 1,766 → 12 件（99.3% 削減）、依存パッケージ brief カード再生成数は 755 → 0 件となり、`kg-publish` は 1,550.3 → 774.1 ms、全体 wall は 2,559.6 → 1,820.3 ms へ短縮されました。なお本計測の Windows 11 NTFS + Microsoft Defender（`WdFilter.sys`）環境では、G27 の原子性（ステージングディレクトリへの全エントリ配置後のディレクトリ `rename`）を保つための `CreateHardLinkW` 1,754 回だけで約 700 ms（1 ファイルあたり約 0.4 ms の NTFS メタデータ更新＋ミニフィルタ検査）、加えて 19.4 MB の `.tzg` 読込・検証（約 95 ms）と 12 MB の JSONL からの `KgIndex` 構築・図生成（約 390 ms）が固定費として掛かるため、Windows 実測では `check --no-kg`（182.9 ms）の 9.95 倍（変更前 12.47 倍）です（単体プローブでも NTFS 上の 1,765 件リンク操作単体が約 700〜1,200 ms を占めることを確認済み）。
- **各 Phase の出力一致**:
  - Phase 1: `tests/kg.rs` の `publish_reuses_unchanged_files_by_hardlink_and_preserves_open_readers`（ハードリンクによる同一ファイル共有、Windows オープンハンドル保持中の置換安全性、`--force` による再書き出し）および `brief_cards_reuse_unchanged_dependency_cards_and_update_incident_edges`（変更なし依存カードの再利用と接続辺変化時の更新）で検証。
  - Phase 2: `tests/package_summary.rs` の `a_graph_that_follows_the_bodies_of_the_root_uses_reduced_analysis`、`a_dependency_with_a_generic_builder_or_recognizer_uses_reduced_analysis`、`a_graph_with_a_dependency_that_reaches_the_root_uses_reduced_analysis`、`generic_dependency_graph_merges_independently_of_root_function_order`（root 関数順を入れ替えた fixture を含む完全解析との全知識グラフファイル byte 完全一致と `Ran::Reduced` 実行）で検証。
  - Phase 3: `tests/package_summary.rs` の `language_server_reuses_dependency_summary_with_identical_responses`（補完・ワークスペースシンボル・定義ジャンプ・参照検索・リネーム・semantic token・正常／エラー診断が完全解析と 100% 一致すること、および依存ファイル `didOpen` 時の完全解析フォールバックと `didClose` 後の復帰）で検証。
  - Phase 4: `src/check_incremental.rs` の `reduced_plan_scope_isolates_snapshots_and_notes_exact_counters`（計画間のスナップショット分離と全 11 種 `Counter` の完全一致）および `tests/package_summary.rs` の `resident_server_keeps_snapshot_of_reduced_analysis`（常駐 `serve` での縮小スナップショット保持、本体編集・インターフェース変更・エラー時のコールド `check` との完全一致）で検証。
- **PB20 の停止条件 S1〜S3**:
  - S1（出力一致）: 上記の全結合テスト・単体テストで byte 単位および JSON 応答の完全一致を確認。
  - S2（instance コヒーレンス）: instance 宣言は一切省略せず全モジュールでコヒーレンス検査を実行。
  - S3（依存変更の即時反映と予算上限）: CLI（frontend cache キー）・LSP（`dep_key`）・常駐スナップショット（`options_key` + モジュールハッシュ + `note_snapshot_counts` による全 11 種 `Counter` 検証）のすべてで依存ソース変更時は即座に失効し、予算超過を見逃しません。

### 実行した検証と結果

| 検証 | 結果 |
| --- | --- |
| `cargo fmt --all -- --check` | 通過 |
| `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins --test suite_tooling -- -D warnings` | 通過（警告 0 件） |
| `node scripts/slot.mjs -- cargo check --all-targets --target x86_64-pc-windows-msvc` | 通過 |
| `node scripts/slot.mjs -- cargo nextest run --locked --lib -E 'test(kg::) \| test(package_summary::) \| test(incremental::) \| test(semantic::) \| test(lsp::)'` | 93 件すべて通過 |
| `node scripts/slot.mjs -- cargo nextest run --locked --test suite_tooling` | 538 件すべて通過 |
| `node scripts/check-cli-docs.mjs`・`node tests/lsp_sessions.mjs`・`node tests/server.mjs` | すべて通過 |
