# PB20: 依存パッケージ（`Tsuzuri.toml` `[dependencies]`）の事前解析要約・オブジェクトキャッシュ

| 項目 | 内容 |
| --- | --- |
| ID | PB20 |
| 分類 | ビルド速度（外部パッケージ依存を含むプロジェクトの型検査・コード生成スケーラビリティ） |
| 優先度 | P2 |
| 規模 | XL（Phase 1 は依存パッケージ単位のフロントエンド署名・型要約キャッシュ、Phase 2 は依存パッケージ内の非ジェネリック関数のオブジェクト事前ビルド共有） |
| 依存 | [E04](../../_features/_completed/E04-packages.md), [G17](../../_features/_completed/G17-incremental-compilation.md), [PB07](PB07-incremental-codegen.md), (PB11) |
| 後続 | [PB27](PB27-dependency-summary-for-kg-and-resident.md), [PB28](PB28-dependency-body-skipping-in-builds.md) |
| 関連 | [M07](../../_features/_completed/M07-apple-sdk-bindgen-and-package.md), [M13](../../_features/_completed/M13-desktop-os-services-package.md), [M14](../../_features/_completed/M14-tls-http-packages.md), [W27](../../_features/_completed/W27-win32-package-from-winmd.md), [PB09](PB09-fast-backend-unit-cache.md) |
| 状態 | done（Phase 1: `check` の縮小解析と要約 `<cache>/frontend/s-<project key>.tzs`。Phase 2: unit の object の project 横断の共有は PB07 の鍵で成立済みで、検査 C20 を追加。build・run・test の解析の省略は [PB28](PB28-dependency-body-skipping-in-builds.md)、知識グラフを構築する `check`・常駐プロセス・言語サーバーは [PB27](PB27-dependency-summary-for-kg-and-resident.md) へ分離） |
| 起票 | 2026-11-30（PB09〜PB16 に続く追加ビルド律速調査に基づく起票） |
| 承認 | D1 は 2026-12-03 の依頼（全フェーズの実装と設計判断の委任）で承認済み。起票時の内容: D1（`<cache>/packages/` のキャッシュ形式と、依存パッケージの非公開・内部検査の再実行省略規則。ルートパッケージから見える診断・警告 `W1005`・権限検査 `E1036`・生成コードの意味論は一切変えない） |
| 改善する劣位 | 現在 `Project::load` は `Tsuzuri.toml` の `[dependencies]` にある全依存パッケージの `.tz` / `.tt` / `.tc` ファイルをルートパッケージのソースと同じ配列に並べて毎回 `check_modules_collect`（全関数の本体検査・所有権検査・単相化・IR 生成）にかけている。今後 `M07`（Apple SDK バインディング）・`W27`（Win32 メタデータ生成パッケージ）・`M13`・`M14`（デスクトップ／TLS／HTTP）のような **数万〜数十万行の外部パッケージ** を依存に追加すると、ユーザー自身のコードが 50 行でも毎回 SDK パッケージ全体をコンパイルし直すことになる |
| 手本にする既存実装 | パッケージ解決・ロック・依存グラフと `PackageId`: `src/driver.rs`・`src/fetch.rs`（E04）。権限ポリシーとパッケージ境界の検査: `src/capabilities.rs`（E15）。非推奨警告 `W1005` のパッケージ境界判定: `src/warnings.rs`（G19）。AST バイナリ符号化: `src/syntax_codec.rs`（G17）。unit オブジェクトキャッシュ: `src/driver/units.rs`（PB07） |
| 主な影響ファイル | `src/driver.rs`, `src/frontend_cache.rs`, `src/check.rs`, `src/polymorph.rs`, `src/capabilities.rs`, `src/warnings.rs`, `src/llvm.rs`, `src/driver/units.rs`, `src/cache.rs`, `tests/packages.rs`, `tests/frontend_cache.mjs`, `docs/architecture.md`, `docs/benchmarks.md`, `_perfs/README.md` |
| 計測対象 | 大規模依存パッケージ（例: 500 モジュール・7 万行のライブラリ／SDK バインディングパッケージ）を参照する小規模ルートアプリ（1〜10 モジュール）における、初回ビルド後・ルート 1 行編集後の `check` / LSP `refresh` / `build -O0` / `build -O3` の時間と最大 RSS |

## 実装者向け早見

- 範囲: 依存パッケージ（`ModuleInput::package.is_some()`、すなわち root パッケージ以外の依存パッケージ）は **ルートパッケージに依存しない有向非巡回グラフ（DAG）の下流ノードであり、通常のアプリ開発中に中身が編集されない不変入力である** ことを活かし、Rust の `.rmeta` + `.rlib` や Go の package export data に相当するパッケージ単位キャッシュを `<cache>/packages/` に導入する。
- ルートパッケージのコンパイルに本当に必要な依存パッケージの情報は以下の 4 つだけである:
  1. **公開インターフェースと型定義**: 名前空間・型（record / union のレイアウトと `Copy`/`Drop` 性質）・型クラスと **全 instance 宣言**（コヒーレンス検査と instance 解決に必要）・公開関数の解決済みシグネチャ・`@deprecated` 印（`W1005` 用）・`const def` 値。
  2. **権限・効果要約（E15 / A19）**: 依存パッケージ内の各公開関数が必要とする `CapabilitySet`・`extern` 一覧（`tsuzuri audit` と `[capabilities]` の `E1036` / `W1010` 検査に必要）。
  3. **ジェネリック関数・インライン候補・`extern` ラッパーの型付き IR テンプレート**: ルート側が具体化するジェネリック関数や、`-O3` でルートへインライン展開される関数の本体。
  4. **到達した単相関数のコード／オブジェクト**: `-O0`（PB07 / PB09）では事前コンパイル済み unit オブジェクト、`-O3` では到達した関数だけの IR（PB03 の到達性剪定により、500 モジュールの SDK のうちアプリが 3 関数しか使わなければ残り 497 モジュールはそもそも IR 生成対象にならない！）。
- つまり最大の無駄は **「使われもしない依存パッケージ内 497 モジュールの何万個もの関数本体に対する毎回の名前解決・型検査・`finish`・`infer_copy_all`・`ownership` 検査」** にあり、これはパッケージの内容ハッシュごとに **最初の 1 回だけ検証して要約（`.tzmeta`）を保存** すれば、2 回目以降は完全にスキップできる！
- 最初に読む: ① `src/driver.rs` の依存パッケージ読み込み処理 ② `src/capabilities.rs`（依存パッケージの `PackageId` と効果集計） ③ `src/warnings.rs`（依存パッケージの診断抑制規則と `W1005`） ④ `src/check.rs` の `ModuleOrigin` / `package` の扱い。

## 着手時の再検討（2026-12-03）

起票時の記述と `main`（`28a40cb6`）のコードを照合し、次の 6 点で設計を改めました。以下の「仕様」「設計」「実装手順」は起票時の文面のまま残し、実際の実装は「実装と検証（2026-12-03）」に記します。

1. **保存先**: `<cache>/packages/` は E10 の git パッケージのストア（`packages/git/<sha256>/`）で、`BuildCache::evict` も frontend cache の掃除も触れない領域です。要約は frontend cache の `frontend/s-<project key>.tzs` に置き、G17 の掃除の規則（合計 1 GiB、30 日）に従わせました（落とし穴の「独立した容量上限」を既存の規則で満たす）。
2. **key の単位**: 起票時は「依存パッケージは root に依存しない DAG の下流」を前提に、パッケージ部分グラフだけの key を想定していました。現在の検査器はパッケージの境界で名前解決を分けません。修飾のない型名とケース名は利用者の全モジュールから解決し（root が `record Pair` を足すと依存パッケージの `Pair` は `E1004` になりうる）、instance の重なりと孤児の規則はプログラム全体で判定します。したがって、依存パッケージの検査結果は root の宣言に依存します。key は「全ソースの並びと依存パッケージの本文」とし、root の全モジュールの interface hash を要約に持たせて照合します。
3. **build への適用**: 未到達の本体を省くと、`.$mono.N` の連番（特殊化要求の FIFO の順）と、実行ファイルに残る名前付き型の集合（PB03 の D1 で削らない）が変わり、IR が byte 単位で一致しません（停止条件 S1）。build・run・test は完全解析のままにし、名前と型の集合を未到達の本体から独立にする変更は PB28 に分けました。
4. **検査済み本体パックと権限要約**: `TypedExpr` の符号化は `syntax_codec` と同規模の符号器を要し、`check` では本体を復号する場面がありません（除く関数は検査しないだけで足ります）。`tsuzuri audit` と強制された `[capabilities]` は全関数の効果を数えるので、完全解析のままにしました（要約に集計値を持たせる案は不採用）。
5. **知識グラフ**: マニフェストのある project では知識グラフ（G27）が既定で有効で、ソースの編集後の `check` は全宣言の捕捉を伴う構築を実行します。この実行は診断だけを出す `check` ではないので、縮小解析の対象外です（PB27）。
6. **Phase 2**: unit の object の鍵（`cache::unit_key`）は unit の本文と Clang の引数・環境だけから作られ、project のパスを含みません。PB07 が連番を持つ名前を本文の hash に付け替えるので、別ディレクトリの project が同じ依存パッケージのモジュールを使うと、その unit は hit します。コードの変更は不要で、検査（`tests/codegen_units.mjs` の C20）を追加しました。

## 目的

数万〜数十万行規模のライブラリや OS SDK パッケージ（`M07`・`W27`・`M13`・`M14` 等）を `Tsuzuri.toml` の `[dependencies]` に追加しても、2 回目以降の `check`・LSP・`build` の待ち時間とメモリ使用量が **ルートパッケージ自身の規模と実際に呼び出した API の分だけに比例する** ようにする。

## 着手条件と停止条件

### 着手条件

- `E04`・`G17`・`PB07` が `done` であること。
- D1 の承認を得ていること。
- 手順 1 で 500 モジュールの依存パッケージを持つテストベンチマークを作成し、`target/perf/PB20-before/` にベースラインを記録していること。

### 停止条件

- **S1**: パッケージ要約キャッシュを使ったビルドと使わないビルド（`--no-cache` / `TSUZURI_CACHE_DIR=`）で、診断・`W1005` 非推奨警告・`E1036` / `W1010` 権限診断・`tsuzuri audit` の JSON Lines（`effects` カウントや `extern` 一覧を含む）・生成 IR が 1 byte でも食い違う。
- **S2**: 依存パッケージ A と依存パッケージ B（またはルート）の間の型クラス instance の重なり（orphan / coherence 違反 `E1016`）を見逃す。要約には公開・非公開を問わずコヒーレンスに関わる全 instance 頭部を含めること。
- **S3**: パス依存（`path = "../mylib"`）で開発者が依存パッケージ側のソースを編集したときにキャッシュが無効化されない（パッケージキーはバージョン番号ではなく、そのパッケージとその推移的依存の全ソース・マニフェスト・edition・コンパイラ識別の SHA-256 とすること）。

## 現状と計測

- 現行では依存パッケージのエラーは最初の 1 回通れば以後そのパッケージの内容が変わらない限り永久に成功するにもかかわらず、ルート側の `Main.tz` を 1 文字変えるたびに依存パッケージ全モジュールの全関数本体の型検査・網羅性検査・所有権検査・`unused_private` を毎回実行している。
- `capabilities.rs` の `tsuzuri audit` は「ジェネリック関数を含む書かれた宣言ごとの効果数」を集計するため、要約ファイルにパッケージごとの `audit` 集計値と公開関数ごとの不動点 `CapabilitySet` を記録しておけば、関数本体を再走査せずに `check_capabilities` も `tsuzuri audit` も即座に計算できる。

## 変えてはいけない意味

- パッケージ間の可視性規則、名前空間解決、edition ごとの引数規約（依存パッケージは自身の `Tsuzuri.toml` の `edition` で解決される規則）。
- コヒーレンス検査（`E1016`）、権限ポリシー検査（`E1036`・`W1010`）、`tsuzuri audit` レポート、`W1005` 非推奨警告。
- 単一モジュール `-O3` における依存パッケージ関数のインライン展開（到達した関数の型付き IR 本体はオンデマンドまたは要約から復元されるため、`-O3` の実行速度は 1% も落ちない）。

## 仕様

### 前提とする他チケットのインターフェース

- `E04`: パッケージ DAG と依存順トポロジカルソート。
- `G17`: `syntax_codec` と `compiler_identity`、`<cache>/` ディレクトリ管理。
- `PB07` / `PB09`: `<cache>/units/` によるモジュール別オブジェクト再利用。

### 後続に提供するインターフェース

- `<cache>/packages/` のパッケージ要約キャッシュ（`M07` Apple SDK パッケージや `W27` Win32 パッケージが巨大バインディングを実用速度で提供する基盤になる）。

### Phase 分割

| Phase | 内容 |
| --- | --- |
| Phase 1 | 依存パッケージ部分グラフごとの検証済み要約（公開・型レイアウト・`Copy` 推論結果・instance 頭部・権限要約・到達関数のみを遅延復号できる検査済み本体パック）を `<cache>/packages/` に保存し、2 回目以降は依存パッケージ内の未参照単相関数の本体検査・所有権検査・AST 構築を完全にスキップする |
| Phase 2 | `-O0`（および `PB13` の `--lto thin`）において、依存パッケージの到達モジュール unit オブジェクトをプロジェクト横断で共有キャッシュ（`<cache>/units/` のキーからプロジェクト固有パスを除きパッケージ相対識別にする）し、別プロジェクトから同じ依存パッケージを使う際にも再コンパイル不要にする |

## 設計

1. **パッケージ部分グラフキー `package_cache_key`**:
   - パッケージ `P` のキー = `Sha256(compiler_identity, package_format_version, P の manifest + edition + 全ソース内容と相対パス, P が依存する全下流パッケージ Q の package_cache_key)`。
   - これにより `path = "..."` のローカル依存でも git / レジストリ依存でも、1 バイトでも変われば確実にキーが変わり、変わらなければ別ワークツリーや別アプリからも安全に共有できる。
2. **オンデマンド本体ロード（Lazy Body Decoding）**:
   - 500 モジュールある SDK パッケージのうちルートが 2 関数しか呼ばない場合、残り 498 モジュールの `TypedExpr` 本体をメモリに展開すること自体が無駄（RSS 数百 MB）になる。
   - 要約ヘッダーには全モジュールの型・クラス・instance・関数シグネチャ・呼び出しグラフ辺・効果／権限セットだけを小さく持ち、関数の検査済み `TypedExpr`（または再検査用 `FunctionDecl` スライス）は **到達性閉包（`program_reach` 相当の呼び出し到達）に入った関数だけ** をパックから復号する。

## 実装手順

1. **変更**: なし（ベンチマーク作成とベースライン計測）。**内容**: 500 モジュール（1 モジュール 20 関数）の依存パッケージ `sdk` と、そのうち 3 モジュールを呼ぶルートパッケージ `app` を生成するスクリプトを用意し、`check`・LSP `refresh`・`build -O0`・`build -O3` の時間と RSS を `target/perf/PB20-before/` に記録する。**確認**: ベースラインの記録完了。
2. **変更**: `src/frontend_cache.rs`・`src/check.rs`・`src/capabilities.rs`（Phase 1 前半）。**内容**: 依存パッケージ単体（＋その下流依存）での事前検証と要約データ構造（型・署名・`Copy` 要件・instance・権限要約・関数インデックス）の符号化／復号を実装する。**確認**: 単体テストで要約あり／なしの型検査・権限検査結果が完全一致すること。
3. **変更**: `src/check.rs`・`src/polymorph.rs`・`src/ownership.rs`（Phase 1 後半）。**内容**: ルート解析時にキャッシュ済み依存パッケージから要約と到達関数本体のみを読み込み、未到達の依存関数の本体検査・所有権検査をスキップする。**確認**: T0・T1、`tests/packages.rs`・`capabilities` テスト・`audit` テスト通過、500 モジュール依存 `app` の `check` 時間と RSS の大幅削減を確認。
4. **変更**: `src/llvm_split.rs`・`src/driver/units.rs`（Phase 2）。**内容**: 依存パッケージ関数の unit キャッシュキー（デバッグ情報なし時）がルートプロジェクトのパスに依存せず共有されることを確認・調整する。**確認**: 別ディレクトリの 2 つのアプリが同じ依存パッケージをビルドしたとき、2 つ目のアプリで依存 unit がキャッシュヒットすること。
5. **変更**: `docs/architecture.md`・`docs/benchmarks.md`・`_perfs/README.md`。**内容**: アーキテクチャ不変条件と計測結果を記録する。**確認**: T2 の全チェック通過。

## テスト計画

- **意味完全一致テスト**: 依存パッケージを跨ぐジェネリック関数、型クラス instance、コヒーレンス違反（`E1016`）、異なる edition（依存 2026・ルート 2027）、`@deprecated`（`W1005`）、`[capabilities]` 拒否（`E1036`）、`tsuzuri audit --json`、利用者定義 `Drop`、Objective-C `extern class export`（暗黙到達根）のすべてで、キャッシュ有無の出力が 1 byte 一致すること。
- **パス依存編集テスト**: `path` 依存先の関数本体・公開型・マニフェストを書き換えた直後にキャッシュが確実に無効化されること。

## ドキュメント

- `docs/architecture.md`: 「パッケージ」および「Frontend cache（G17）」の節に、依存パッケージ要約キャッシュ（`<cache>/packages/`）と到達関数の遅延復号の不変条件を記載する。
- `docs/benchmarks.md`: 500 モジュール依存パッケージでの `check` / `build` 時間と最大 RSS の前後比較を記録する。

## 受け入れ条件

- 500 モジュールの依存パッケージ中 3 モジュールのみを使うアプリの 2 回目以降の `check` 時間と最大 RSS が、変更前の **0.20 倍以下（5 倍以上の改善）** になること。
- キャッシュ有無（`TSUZURI_CACHE_DIR=` との比較）で、すべての診断・警告・`audit` 出力・生成 IR が一致すること。
- T1・T2 がすべて通ること。

## 落とし穴

- **暗黙の到達根（`user_drops` と `objc.exported_implementations`）**: 直接の関数呼び出しがなくても、依存パッケージの型が `Drop` を持つ場合や `extern class export` を持つ場合は実行時に呼ばれるため、`program_reach` と同じ暗黙根の規則を必ず共有すること。
- **`BuildCache::evict` との共存**: `<cache>/packages/` を独立した容量上限（例: 1 GiB・30 日）で掃除し、他のキャッシュ領域と干渉させないこと。

## 対象外

- 事前コンパイル済みバイナリパッケージのネットワーク配布（ソース配布＋ローカルキャッシュのモデルを維持する）。

## 決定事項

- **D1（2026-12-03 の委任で承認）**: 依存パッケージの要約を保存し、`check` は未参照の依存関数の検査を省く。保存先は `<cache>/frontend/s-<project key>.tzs`（起票時の `<cache>/packages/` から変更。着手時の再検討 1）。
- **D2（既定案のまま）**: `TSUZURI_CACHE_DIR=` のときは要約を読み書きせず、全ソースを一括解析する（`check` は `--no-cache` を受け付けない）。
- **D3**: 対象は診断だけを出す単発の `check`（`resident::is_check_only` かつ常駐状態でない）に限る。build・run・test・doc・audit・言語サーバー・`watch`・`serve` は完全解析（着手時の再検討 3〜5）。
- **D4**: 縮小解析の結果は、エラーがなく、依存パッケージのソースの警告が記録と一致し（記録にない警告は未使用の `private` 宣言の `W1002` だけを捨て、ほかは不採用の理由にする）、プログラム全体の計数（特殊化、純粋性と効果の走査、静的データ、device の backend）の和が上限未満のときだけ採用する。それ以外は完全解析を実行する（`docs/architecture.md` の「依存パッケージの要約（PB20）」）。
- **D5**: 除いた関数が root のコードへ到達しないことを、依存パッケージの単語表と root の宣言名が重ならないこと、および root の instance が root だけが指せるクラス（root のモジュール名で修飾した root のクラス）か型（修飾なしで書いた root の型で、同名の別名がないもの）に対するものであることで保証する。成立しない project では何も除かない（細分化は PB27 の Phase 3）。
- **D6**: 依存パッケージのマニフェストの変更のうち、解析の入力（パッケージ名＝名前空間、edition、ソースの集合）を変えるものだけが key を変える。版番号だけの変更は解析結果を変えないので、要約を使い続ける。

## 実装と検証（2026-12-03）

### 実装した内容

- `src/package_summary.rs`（新規）: key（`dependency_key`）、root の interface の hash（`root_world`）、要約（`Summary::build`・`encode`・`decode`）、除く関数の計画（`Summary::plan`。単語の閉包と `RootNames`）、結果の採否（`Summary::accept`）、全体上限の計数（`note`・`counts`）。
- `src/lib.rs`: `analyze_inputs_unannotated` が、対象の実行で要約を読み、`analyze_reduced`（root の構文解析 → interface の照合 → 計画 → 全ソースの構文解析と関数の除去 → 検査 → 採否）を試す。成立しなければ従来の経路で完全解析し、成功したら要約を記録する。
- `src/frontend_cache.rs`: `s-<project key>.tzs` の読み書きと掃除の対象への追加。
- `src/polymorph/specializer.rs`・`src/pure_rules.rs`・`src/effects.rs`・`src/constants.rs`・`src/check/ffi_objc_com.rs`・`src/gpu_devices.rs`: プログラム全体の計数の記録（特殊化の数、純粋性と効果の走査の関数とノードの数、静的データの量、device の backend を組み立てる本体の有無）。効果の走査・静的データ・device の backend・`W1008` の扱いは PR のレビューの 1 往復目、契約の条件の走査・全関数の効果の要約の有無・型の別名の扱いは 2 往復目、instance の所有の判定（修飾した名前と同名の別名）・計画の索引・警告の区間の探索は 3 往復目の指摘で足しました。
- `tests/package_summary.rs`（新規、`suite_tooling`）: cache の有無で終了コード・標準出力・標準エラーが byte 単位で一致することと、どの解析が走ったか（`TSUZURI_TIME_PASSES=1` の段）を 7 件で検査する（root の本体が決める依存パッケージの警告 `W1008` と、device の backend を含む）。パッケージをまたぐジェネリック関数、instance、`E1016`、edition（依存 2026・root 2027、依存 2027）、`W1005`、依存パッケージの警告、`--deny-warnings`、`--json`、強制された `[capabilities]`（`E1036`）、`audit --json`、`--emit llvm` の IR、利用者の `Drop`、Objective-C の `extern class export`、パス依存の本体・公開型・マニフェスト・ソースの増減、root の interface の変更、壊れた要約ファイル。
- `tests/codegen_units.mjs` の C20（Phase 2）: 別ディレクトリの 2 つの project が同じ依存パッケージを使うとき、2 つ目は unit を 1 つもコンパイルせず、root の本体を編集した後は root の unit だけをコンパイルする。
- `benchmarks/run-packages.mjs`（新規）: 下の計測。

### 計測結果（Apple M1 Max、macOS 27.2、release ビルド。計測中の load average は 14〜18 で、時間は参考値）

- **条件**: Apple M1 Max（10 コア）、macOS 27.2、Apple Clang 21、`cargo build --release` のコンパイラ。変更前は `main` の `28a40cb6`、変更後はブランチの `d3e07124`（レビューの指摘を反映した後）。`node benchmarks/run-packages.mjs COMPILER --out DIR`: `benchmarks/build/generate.mjs` のモジュール（各 20 関数）500 個の依存パッケージ `sdk`（パス依存、1.8 MB）と、そのうち 3 モジュール（`Module0`・`Module166`・`Module333`）の `run` を呼ぶ root パッケージ `app`。場面ごとに、root の関数本体の数値リテラルを 1 つ変えてからコマンドを実行する操作を 10 回行い、最初の 1 回（cache と要約を作る）を捨てた 9 回の中央値です。cache は計測ごとに空のディレクトリから始めます。記録は `target/perf/PB20-before/`・`target/perf/PB20-after/`（PX01 の形式）です。
- **負荷**: ほかの作業と共有した機械で、計測中の 1 分の load average は 14〜18 でした。絶対値は負荷で延びるので、同じ場面の比を読みます。変更前と変更後は続けて 1 回ずつ測りました（順番を入れ替えた反復はしていません）。専用機の測定と、共有 CI の速度の合否閾値はありません。

| 場面 | 指標 | 変更前 | 変更後 | 変更後 ／ 変更前 | 変更後の範囲 |
| --- | --- | ---: | ---: | ---: | ---: |
| `check`（知識グラフあり。既定） | wall ms | 2,655 | 2,639 | 0.994 | 2,604〜2,732 |
| `check`（知識グラフあり。既定） | CPU ms（user+sys） | 3,910 | 3,900 | 0.997 | 3,860〜4,050 |
| `check`（知識グラフあり。既定） | 最大 RSS MB | 687 | 683 | 0.993 | 674〜696 |
| `check --no-kg` | wall ms | 806 | 175 | **0.217** | 173〜196 |
| `check --no-kg` | CPU ms（user+sys） | 1,810 | 320 | **0.177** | 320〜340 |
| `check --no-kg` | 最大 RSS MB | 410 | 89 | **0.216** | 88〜90 |
| `check --no-kg`、`TSUZURI_CACHE_DIR=`（参照） | wall ms | 815 | 807 | 0.990 | 792〜854 |
| `check --no-kg`、`TSUZURI_CACHE_DIR=`（参照） | CPU ms（user+sys） | 1,870 | 1,830 | 0.979 | 1,790〜1,890 |
| `check --no-kg`、`TSUZURI_CACHE_DIR=`（参照） | 最大 RSS MB | 402 | 405 | 1.006 | 401〜407 |
| `build -O0` | wall ms | 3,188 | 3,241 | 1.017 | 3,128〜3,287 |
| `build -O0` | CPU ms（user+sys） | 4,440 | 4,440 | 1.000 | 4,410〜4,510 |
| `build -O0` | 最大 RSS MB | 686 | 680 | 0.990 | 676〜693 |
| `build -O3` | wall ms | 3,375 | 3,382 | 1.002 | 3,234〜4,326 |
| `build -O3` | CPU ms（user+sys） | 4,610 | 4,630 | 1.004 | 4,490〜4,780 |
| `build -O3` | 最大 RSS MB | 689 | 685 | 0.994 | 678〜701 |

| `check --no-kg` の段（ms、中央値） | `load` | `cache` | `parse` | `summary-plan` | `check` | `specialize` | `closures` | `ownership` | total |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 変更前 | 49 | 8 | 13 | – | 476 | 72 | 21 | 104 | 779 |
| 変更後 | 47 | 9 | – | 29 | 53 | 5 | 0 | 1 | 150 |

- 診断だけを出す `check`（`--no-kg`）は、wall が 0.217 倍、CPU 時間が 0.177 倍、最大 RSS が 0.216 倍になりました。`TSUZURI_TIME_PASSES=1` の total は 779 → 150 ms（0.193 倍）です。
- 縮小解析の残りは、要約では減らない固定費です。`load`（500 個のソースの読み込み。47 ms）、`summary-plan`（key の SHA-256・要約の読み込みと復号・計画・構文解析の復号。29 ms）、`check`（std と、500 モジュールに残る型・定数・関数以外の宣言。53 ms）。wall には、段の外のプロセスの起動と終了（約 25 ms）が加わります。最大 RSS の 89 MB には、std の解析（依存モジュールが 3 個の同じ project で 56 MB）、残る宣言、検査が終わるまで保持する frontend cache のパック（5.2 MB）が入ります。
- 知識グラフを構築する既定の `check` と `build` は、変更前と同じです（0.99〜1.02 倍。差は負荷の範囲）。既定の `check` は total 2,618 ms のうち知識グラフの段（`kg-*`）が 1,369 ms、完全解析の段が 1,023 ms です。縮小解析を知識グラフの構築と両立させる作業は PB27、build の解析の省略は PB28 に分けました。
- 要約の記録（`summary-record`）は、完全解析 1 回あたり 20〜28 ms（別に測った 4 回）で、要約ファイルは 701 KB でした。記録するのは、要約がない・依存パッケージが変わった・root の interface が変わった・縮小解析の結果を採用できなかった後の `check` だけです。

### 受け入れ条件との照合

- 「2 回目以降の `check` 時間と最大 RSS が変更前の 0.20 倍以下」: **`--no-kg` の `check` で、CPU 時間は 0.177 倍で達成、wall は 0.217 倍、最大 RSS は 0.216 倍で僅かに未達**です。原因は上の固定費（ソースの読み込み、std、残る宣言）で、関数の検査の省略では減りません。知識グラフを構築する既定の `check` は 1.0 倍で、未達です（PB27）。
- 「cache の有無で、すべての診断・警告・`audit` 出力・生成 IR が一致」: 達成（`tests/package_summary.rs` の 7 件、`benchmarks/run-packages.mjs` の `check` の診断の照合）。`audit`・生成 IR は完全解析の経路のままです。
- 「T1・T2 がすべて通る」: 下の「実行した検証と結果」。
- 停止条件 S1（出力の一致）・S2（全 instance でのコヒーレンスの検査。instance は除かない）・S3（パス依存の編集で key が変わる）は成立しています。
- Phase 2 の確認条件「別ディレクトリの 2 つのアプリが同じ依存パッケージをビルドしたとき、2 つ目のアプリで依存 unit が hit する」: 達成（コードの変更なし。`tests/codegen_units.mjs` の C20）。500 モジュールの依存パッケージで `TSUZURI_CODEGEN_UNITS=split` の `build -O0 --no-kg` を変更前のコンパイラで試した結果: 1 つ目の project で unit 22 個、別ディレクトリの同じ内容の project で新規 0 個、root の本体のリテラルだけを変えた project で新規 1 個、使うモジュールを 1 つ替えた project で新規 5〜10 個（新しいモジュール、root、型の名前で決まる bucket）。ただし unit への分割は opt-in です（`TSUZURI_CODEGEN_UNITS=auto` は IR が 16 MB 以上のときだけ分割し、この project の IR は到達性の剪定の後で小さいので分割されません）。

### 既知の制約

- 対象は診断だけを出す単発の `check` です。マニフェストのある project の既定（知識グラフあり）ではソースの編集後に知識グラフを構築するので、`--no-kg` か `TSUZURI_KG=0` のときだけ効きます。
- 依存パッケージの本文（comment・文字列を含む）が root の宣言名（`Main` などのモジュール名、型名、ケース名など）と同じ単語を含む project、root がほかのパッケージの型にほかのパッケージの型クラスの instance を宣言する project では、何も除きません。依存パッケージが `Main.tz` を持つ場合もこれに当たります。
- 依存パッケージか root の本体が device の backend（`Gpu.WebGpu` など）を組み立てる project では、何も除きません。
- 依存パッケージの効果の属性（`@no_alloc` など）を持つ総称関数を、除かれる依存関数だけが具体化している project では、縮小解析が記録にない `W1008` を出すので、毎回完全解析に戻ります（診断は変わりません）。
- エラーのある実行は、縮小解析の後に完全解析を実行するので、完全解析だけの実行より遅くなります（この計測の project で縮小解析 1 回は約 0.2 秒）。
- root の interface を変えた後の最初の `check` は完全解析です。

### 実行した検証と結果

全体の検証は、ブランチの `13b21cbd` に文書とチケットの更新を足した状態（`main` の `28a40cb6` が基点）で実行しました。レビューの指摘の修正（3 往復。`2627744a`・`d3e07124` とその後の 1 コミット、`main` の `672e8729` を併合）の後は、`cargo clippy --all-targets`、`src/package_summary.rs` の単体テスト、`tests/package_summary.rs`、`tests/time_passes.rs`、`tests/modules.rs`、`node scripts/check-pr-ready.mjs` を再実行し、全体は CI で確かめます。

- `cargo fmt --all -- --check`、`cargo clippy --locked --workspace --all-targets -- -D warnings`: 通過。
- `cargo nextest run --locked --workspace`: 4,037 件が通過、4 件は skip（1,790 秒。共有機の負荷による）。`tests/package_summary.rs` の 7 件と `src/package_summary.rs` の単体テスト 14 件（当時は 13 件）を含みます。
- dev バイナリの Node スイート: `node tests/codegen_units.mjs target/debug/tsuzuri`（30 件。C20 を含む。`llvm-dwarfdump` のない機械なので DWARF の 2 項目は skip）、`node tests/frontend_cache.mjs target/debug/tsuzuri`、`node tests/benchmark_report.mjs`: 通過。
- `node scripts/gen-docs.mjs --check`（11 blocks、0 stale）、`node scripts/check-cli-docs.mjs`（4 checks、0 failed）、`node scripts/check-pr-ready.mjs`: 通過。
- 計測スクリプトの中の照合: `benchmarks/run-packages.mjs` は、`check` の 3 つの場面（知識グラフあり・`--no-kg`・cache なし）の診断が全標本で同じであることを確かめます。
- 実行していない検証（手元）: `llvm-dwarfdump` を要する `codegen_units.mjs` の項目、release バイナリでの Node スイート全体。

### CI の結果と観測（PR #193）

- 1 回目（先頭 `fc183af3`。ラベル `ci:targets`・`ci:windows`）: `Tsuzuri CI`（`lint`・`build-tests`・`rust` 1/4〜4/4・`suites`）、`docs`、`check-spec`、`Windows MSVC` の全 job、`targets` の 13 job のうち 11 job が成功。失敗は 3 種類。
  - `repo-kb`（Node 20・24）: `tests/repo_kb.mjs` の「every kind site is inside a function」。`DiagnosticKind` をモジュール直下の定数に書いたため。関数の中へ移して修正（`b523f50e`）。`scripts/check-pr-ready.mjs` はこの検査を実行しない。
  - `targets (linux-x64, fast)`: `DIFFER fixtures/overflow_report: tz_tail32 … fast {"timeout":true}`。既知の [G56](../../_features/_completed/G56-fast-wasm-parity-export-timeout.md) で、PB20 の変更とは無関係。2 回目は再実行なしで成功。
  - `targets (darwin-arm64, tests-1)`（run 47144445448）: `tsuzuri tests::examples_and_fixtures_analyze_identically_on_every_thread_count_2_of_2` が 3.9 秒で SIGABRT（標準エラーは空）。手元（macOS arm64、同じブランチ）で、`cargo nextest run --lib` の該当 2 件を 6 回、テストバイナリを直接 20 回（4 並列、標準エラーを保存）、`--lib --profile ci -j 3` の全 804 件を 1 回実行し、再現しなかった。2 回目の CI の同じ job は成功。この検査は cache なしの解析で、PB20 の縮小解析の経路を通らない（通るのは計数の記録だけ）。原因は特定できていない。1 回だけ起きた abort として記録する（同じ検査の 1 件の失敗の記録は A31 のチケットにもある）。
- 2 回目（先頭 `b523f50e`。ラベル `ci:targets`。`Windows MSVC` は 1 回目で成功済みのため外した）: `Tsuzuri CI`・`docs`・`check-spec`・`repo-kb`・`targets` の全 job が成功。


## 起票時の決定事項（参考）


- **D1（要承認）**: `<cache>/packages/` に依存パッケージ部分グラフ単位の検証済みインターフェース・権限要約・遅延復号本体パックを保存し、ルート解析時は未到達の依存単相関数の再検査を省く。
- **D2（既定案）**: `TSUZURI_CACHE_DIR=` または `--no-cache` 指定時は `<cache>/packages/` を読み書きせず、従来どおり全ソースを一括解析する（常に検証可能な参照経路として残す）。
