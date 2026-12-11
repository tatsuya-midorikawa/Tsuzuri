# PB36: 単発 CLI（check / build / run）における常時ロード std モジュールの事前検査要約と未到達本体検査省略

| 項目 | 内容 |
| --- | --- |
| ID | PB36 |
| 分類 | コンパイル速度・コンパイル時省メモリ（単発 CLI 起動時の固定フロントエンドコスト・ピーク RSS 削減） |
| 優先度 | P1 |
| 規模 | L |
| 依存 | [PB11](_completed/PB11-resident-incremental-frontend.md), [PB20](_completed/PB20-dependency-package-analysis-and-object-cache.md), [PB28](_completed/PB28-dependency-body-skipping-in-builds.md), ([PB27](_completed/PB27-dependency-summary-for-kg-and-resident.md)) |
| 後続 | – |
| 関連 | [PB02](_completed/PB02-frontend-allocation.md), [PB04](_completed/PB04-parallel-frontend.md), [PB34](_completed/PB34-kg-dependency-rows-per-contract-mode.md) |
| 状態 | todo |
| 起票 | 2026-12-11（`v2026.12.10` フロントエンド・ビルド計測における `examples/hello` 固定費監査に基づく起票、HEAD `a285eb64`） |
| 承認 | 不要（診断・警告・型推論結果・生成 IR・知識グラフを 1 バイトも変えないフロントエンド内部キャッシュ拡張） |
| 改善する劣位 | 12 行の `examples/hello` であっても、ウォームキャッシュ時の単発 `tsuzuri check` が 83.8 ms（うち `check` フェーズ単体で 69.6 ms）・ピーク RSS 61.6 MiB を消費している。`src/stdlib.rs` の `OPT_IN` 外にある約 40 個の常時ロード `std` モジュール（`Array`, `Vec`, `String`, `Utf8String`, `Map`, `Set`, `HashMap`, `HashSet`, `List`, `Seq`, `File`, `Path`, `Format`, `Gpu` 等）の関数本体を、単発 CLI のたびに毎回ゼロから型検査しているためである |
| 手本にする既存実装 | 常駐プロセス向け `std` 検査環境凍結: `PB11`。依存パッケージの事前解析要約（`.tzs`）と未到達関数本体スキップ: `src/frontend_cache.rs`・`src/lib.rs` の `plan_reduced`（`PB20`・`PB27`・`PB28`） |
| 主な影響ファイル | `src/stdlib.rs`, `src/lib.rs`, `src/driver.rs`, `src/frontend_cache.rs`, `src/check.rs`, `tests/package_summary.rs`, `benchmarks/run-frontend.mjs`, `docs/architecture/03-frontend-and-types.md`, `docs/benchmarks.md` |
| 計測対象 | `examples/hello`・`examples/*`・合成 20 / 200 モジュールにおける単発 `--no-server` の `tsuzuri check` および `tsuzuri build -O0` の `check` フェーズ所要時間とピーク RSS |

## 実装者向け早見

- 範囲: コンパイラバイナリに対して不変である組み込み `std` ソース群に対し、依存パッケージ縮小解析（`PB20`/`PB28`）と同等の事前要約キャッシュ（またはバイナリダイジェスト紐付きの `<cache>/frontend/std-*.tzs`）を適用し、ユーザーコードから到達しない `std` 関数本体の型検査・単相化走査を省略する。
- 最初に読む: ① `src/stdlib.rs:14-60`（`cached_program` と `OPT_IN`） ② `src/lib.rs` の `plan_reduced` と `analyze_inputs_unannotated` ③ `src/driver/project.rs` の `std` ソース付与経路。

## 目的

単発 CLI（`tsuzuri check` / `build` / `run` / `test`）における組み込み `std` 型検査の固定オーバーヘッド（約 65〜70 ms・RSS 約 45 MiB）を解消し、小〜中規模プロジェクトの単発 `check` ウォールタイムを **30 ms 以下**、コンパイラピーク RSS を **35 MiB 以下**へ半減させる。

## 着手条件と停止条件

### 着手条件
- `examples/hello` および `benchmarks/run-frontend.mjs` の変更前ウォーム／コールド計測値を `target/perf/PB36-before/` に記録していること。

### 停止条件
- **S1**: 要約利用時の診断コード・スパン・型推論結果・単相化後の生成 LLVM IR・知識グラフ出力が、全量 `std` 検査時と 1 バイトでも異なる場合。
- **S2**: ユーザー自身のソースが `std/` 全体を直接検査対象とするテスト（`std` 自体の単体テスト・doc-test・`tests/std_argument_order.rs` 等）で検査漏れが生じる場合。
- **S3**: キャッシュ破損・I/O 失敗時にサイレントミスとして全量検査へフォールバックせずエラー終了してしまう場合。

## 現状と計測

- `tsuzuri 2026.12.10`（Apple M1 Max、Release）における `examples/hello`（12 行）の `TSUZURI_TIME_PASSES=1` 実測値:
  - コールド `check`: `total_ms = 175.5 ms`（`parse` `17.1 ms`, `check` `97.6 ms`, RSS `64.9 MiB`）
  - ウォーム `check`: `total_ms = 83.8 ms`（`parse` `3.9 ms`, **`check` `69.6 ms`**, `specialize` `5.1 ms`, **RSS `61.6 MiB`**）
- `src/stdlib.rs` の `cached_program` は AST デコードのみをメモ化しており、全 96 個の `std` ファイルのうち `OPT_IN`（47 個）を除いた **49 個の常時ロードモジュール**の全関数本体が毎回 `Checker` を通過している。また `Gpu.tz`・`BigInt.tz`・`Cbor` 以外のシリアライズ補助など、多くのプログラムが一切参照しない大型モジュールも常時ロード側に残っている。

## 変えてはいけない意味

- 予約モジュール名規則（`RESERVED_MODULES`）、名前空間解決優先順位、暗黙インポートされる組込み型・型クラスインスタンスの可視性。
- フロントエンドキャッシュの不変条件（破損やバージョン不一致は常にサイレントミスとして完全解析へフォールバックし、出力を変えない）。

## 仕様

### 前提とする他チケットのインターフェース
- `PB20` / `PB27` / `PB28` / `PB34`: 縮小解析プランナー、到達関数決定と `EmittedNames` 正規化、契約モード別グラフ行記録。

### 後続に提供するインターフェース
- 単発 CLI・バッチ実行・CI テスト実行のすべてで共有可能な組み込み `std` 要約キャッシュ（コンパイラ SHA-256 キー付き）。

## 設計

1. **安全な追加 `OPT_IN` 化の棚卸し（Phase 1）**:
   - 現在常時ロードされている 49 モジュールのうち、プリミティブ型の型クラスインスタンスを提供せずモジュール修飾名（`Gpu.*`, `BigInt.*`, `Random.*`, `Process.*`, `Env.*`, `Dir.*` 等）からのみ到達可能なモジュールを特定し、`opt_in_modules_are_reached_only_through_their_names` の不変条件検査を通過する範囲で `OPT_IN` へ移行する。
2. **常時ロード `std` 群の要約キャッシュと未到達本体検査スキップ（Phase 2）**:
   - 残るコア `std` モジュール群（`Maybe`, `Result`, `Array`, `Vec`, `String`, `Utf8String`, `List`, `Map`, `Set`, `HashMap`, `HashSet`, `IO` 等）を一種の不変ベースライン依存レイヤとして扱い、コンパイラ自身のダイジェスト＋選択 `OPT_IN` ビットマスク（または共通コア集合）をキーに `<cache>/frontend/` へ要約 `.tzs` / `.tzg` を保存する。
   - 2 回目以降の単発 CLI 実行では、ユーザーモジュールから到達可能な総称 `std` 関数および必要な型クラスインスタンスのみを展開し、未到達な `std` 関数本体の再検査を省略する。

## 実装手順

1. **変更**: `src/stdlib.rs`, `src/driver/tests.rs`。**内容**: 安全性検査を通過する独立 `std` モジュールを `OPT_IN` に追加し、到達性単体テストで完全性を検証する。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_frontend --test suite_tooling`。
2. **変更**: `src/lib.rs`, `src/frontend_cache.rs`。**内容**: コア `std` レイヤに対する要約生成・読込・未到達関数本体スキップを統合し、IR 1 バイト一致を確認する。**確認**: `node benchmarks/run-frontend.mjs target/release/tsuzuri --quick --out target/scratch/pb36-check`。

## テスト計画

- 全 `examples/` および `tests/fixtures/` プロジェクトに対し、キャッシュなし（完全検査）と `std` 要約キャッシュありで診断出力・生成 LLVM IR・知識グラフが 1 バイト単位で一致することを検証する。
- `std/` 自身を変更・検査するテスト（doc-test 等）では完全検査が使われることを確認する。

## ドキュメント

- `docs/architecture/03-frontend-and-types.md` および `docs/benchmarks.md` のフロントエンド性能表を更新する。

## 受け入れ条件

- [ ] `examples/hello` のウォーム単発 `tsuzuri check --no-server` のウォールタイムが `35 ms` 以下、ピーク RSS が `35 MiB` 以下になること。
- [ ] 全統合テストおよび `tests/frontend_cache.mjs` の IR 完全一致検査が通過すること。

## 落とし穴

- プリミティブ型や組込み型に対する `Display` / `Eq` / `Ord` / `Hash` 等のインスタンスを定義しているモジュールを誤って `OPT_IN` に入れると、モジュール名を書かないプログラムでインスタンス解決が失敗するため、必ず既存の網羅性テストで機械検証すること。

## 対象外

- LSP 常駐プロセス内部の `ResidentSnapshot` 機構そのものの再設計（`PB11` で実装済み）。

## 決定事項

- **D1（既定案）**: Phase 1（ゼロリスクの `OPT_IN` 拡充）と Phase 2（コア `std` の要約キャッシュ化）の 2 段階で進め、各段階で IR 1 バイト一致をゲートとする。
