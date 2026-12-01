# PB20: 依存パッケージ（`Tsuzuri.toml` `[dependencies]`）の事前解析要約・オブジェクトキャッシュ

| 項目 | 内容 |
| --- | --- |
| ID | PB20 |
| 分類 | ビルド速度（外部パッケージ依存を含むプロジェクトの型検査・コード生成スケーラビリティ） |
| 優先度 | P2 |
| 規模 | XL（Phase 1 は依存パッケージ単位のフロントエンド署名・型要約キャッシュ、Phase 2 は依存パッケージ内の非ジェネリック関数のオブジェクト事前ビルド共有） |
| 依存 | [E04](../_features/_completed/E04-packages.md), [G17](../_features/_completed/G17-incremental-compilation.md), [PB07](_completed/PB07-incremental-codegen.md), (PB11) |
| 後続 | – |
| 関連 | [M07](../_features/M07-apple-sdk-bindgen-and-package.md), [M13](../_features/M13-desktop-os-services-package.md), [M14](../_features/M14-tls-http-packages.md), [W27](../_features/W27-win32-package-from-winmd.md), [PB09](_completed/PB09-fast-backend-unit-cache.md) |
| 状態 | todo |
| 起票 | 2026-11-30（PB09〜PB16 に続く追加ビルド律速調査に基づく起票） |
| 承認 | 要承認: D1（`<cache>/packages/` のキャッシュ形式と、依存パッケージの非公開・内部検査の再実行省略規則。ルートパッケージから見える診断・警告 `W1005`・権限検査 `E1036`・生成コードの意味論は一切変えない） |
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

- **D1（要承認）**: `<cache>/packages/` に依存パッケージ部分グラフ単位の検証済みインターフェース・権限要約・遅延復号本体パックを保存し、ルート解析時は未到達の依存単相関数の再検査を省く。
- **D2（既定案）**: `TSUZURI_CACHE_DIR=` または `--no-cache` 指定時は `<cache>/packages/` を読み書きせず、従来どおり全ソースを一括解析する（常に検証可能な参照経路として残す）。
