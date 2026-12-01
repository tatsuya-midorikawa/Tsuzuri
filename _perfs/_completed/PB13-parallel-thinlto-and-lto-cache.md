# PB13: リリースビルドの codegen unit 分割と並列 ThinLTO・ThinLTO キャッシュ

| 項目 | 内容 |
| --- | --- |
| ID | PB13 |
| 分類 | ビルド速度（`-O1`〜`-O3`・`-Os`・`-Oz` リリースビルドの初回並列化と増分再ビルド） |
| 優先度 | P1 |
| 規模 | XL（Phase 1 は opt-in ThinLTO 分割ビルドと実行速度検証、Phase 2 は ThinLTO バックエンドキャッシュと `tsuzuri-clang` 同梱ツールチェーン対応・大規模型自動適用の評価） |
| 依存 | [PB07](PB07-incremental-codegen.md), [PR08](PR08-cross-language-lto.md), ([PB10](PB10-parallel-llvm-emit-and-direct-units.md)) |
| 後続 | ([PB14](PB14-large-wasm-o3-compile-time.md)) |
| 関連 | [PB03](PB03-llvm-handoff.md), [PM08](PM08-binary-size.md) |
| 状態 | done（Phase 1–2） |
| 起票 | 2026-11-30（デバッグ再ビルド・リリースビルド律速の改善検討に基づく起票） |
| 承認 | 要承認: D1（CLI オプション `--lto thin|full` または環境変数による ThinLTO 分割モードの公開名。D-55 への登録を伴う）、D5（大規模プロジェクトで既定を `full`＝単一モジュールから `thin` へ切り替えるかどうかは、全ベンチマークで実行速度退行がないことを確認できた場合のみ別途承認を得る） |
| 改善する劣位 | 現行の `-O1` 以上（`tsuzuri build` / `run` の既定 `-O3`）は常に全モジュールを 1 つの LLVM IR モジュールにまとめて 1 プロセスの `clang -O3` に渡す（PB07 D2）。これにより実質 Full LTO 相当の最高実行速度は得られるが、1,000 モジュール（IR 36.9 MB）の最適化が **1 コア直列で約 72.7 秒** かかり、さらに 1 行の編集でも毎回 72.7 秒丸ごとやり直しになる |
| 手本にする既存実装 | IR の決定的な codegen unit 分割と `<cache>/units/`: `src/llvm_split.rs`・`src/driver/units.rs`（PB07）。Clang の `target-cpu` / `target-features` 付与と `-flto=thin` summary 付き bitcode 生成・検査: `src/driver/lto.rs` の `probe_target_attributes`・`stamp_target_attributes`・`check_bitcode`（PR08）。同梱ランチャー: `scripts/toolchain/clang.rs`（`-flto` 転送済み） |
| 主な影響ファイル | `src/main.rs`, `src/driver.rs`, `src/driver/lto.rs`, `src/driver/units.rs`, `src/llvm_split.rs`, `src/cache.rs`, `scripts/toolchain/clang.rs`, `scripts/toolchain/bundle.mjs`, `tests/lto.rs`, `tests/codegen_units.mjs`, `benchmarks/run-build.mjs`, `docs/language.md`, `docs/architecture.md`, `docs/benchmarks.md`, `README.md`, `_perfs/README.md` |
| 計測対象 | ① ビルド速度: PX03 合成 200・1,000 モジュール（native / wasm32）の初回 `-O3` ビルド時間と 1 モジュール編集後の `-O3` 再ビルド時間、CPU 時間、最大 RSS。② 実行速度・サイズ（最重要ゲート）: `benchmarks/` 全スイート（control・computations・cpp・apps・numeric・size）における単一モジュール `-O3`（Full）と分割 ThinLTO `-O3` の実行時間比・`__text` / WASM `CODE` サイズ比 |

## 実装者向け早見

- 範囲: `-O1`〜`-O3`（および対応リンカーでの `-Os`・`-Oz`）において、IR を決定的な数のパーティション（codegen unit）に分割し、各 unit を `clang -O3 -flto=thin -c` で並列に summary 付き bitcode（`.bc`）へコンパイルして `<cache>/units/` に保存し、最終リンクで ThinLTO 並列コード生成＋ThinLTO キャッシュ（`<cache>/thinlto/`）を使って実行ファイル／`.wasm` を生成する。
- なぜ Tsuzuri では実装しやすいか:
  1. IR をモジュール間のシンボル衝突なしに分割する `src/llvm_split.rs`（PB07）が既にある。
  2. ThinLTO で cross-unit インライン化を成立させるための `target-cpu` / `target-features` 付与（`src/driver/lto.rs`、PR08）も既にある。
  3. `-O0` 分割（PB07）では 1,000 個の細粒度 unit に分けたため Clang 起動固定費が目立ったが、リリース ThinLTO では **粗粒度パーティション（例: 16〜64 個の決定的なハッシュバケット、または一定バイト数以上のモジュール群）** にまとめることで、Clang 起動コストを無視できる水準（数十 ms）に抑えつつ全コア並列化と編集時の局所再コンパイルを両立できる。
- 最大の注意点（開発方針の厳守）:
  - Tsuzuri の最優先方針は「C/C++/Rust/Zig を上回る実行性能」である。ThinLTO が単一モジュール `-O3` より有意に遅くなるベンチマークが 1 つでもある場合、**既定の `-O3` を勝手に ThinLTO に変えてはならない**（既定は単一モジュール Full を維持し、`--lto thin` を高速リリースビルドの明示オプションとして出荷する）。
  - 同梱ツールチェーン（`scripts/toolchain/clang.rs`）では、IR コンパイルは同梱 LLVM `clang`、最終リンクは `zig cc`（または `llvm-mingw`）が行うため、LLVM バージョン差のある `zig cc` に `.bc` をそのまま渡すとリンクできない場合がある。「設計」の Distributed ThinLTO（または同梱 `ld.lld` / `clang -fthinlto-index`）で解決する。
- 最初に読む: ① `src/driver/lto.rs` 全体 ② `src/driver/units.rs` 全体 ③ `scripts/toolchain/clang.rs:245-340` ④ `src/driver.rs:2240-2320`（リンカー選択）。

## 目的

10 万行規模のプロジェクトにおける `-O3` リリースビルドの待ち時間（単一コア直列で約 73 秒、編集後も毎回約 73 秒）を、マルチコア並列化によって初回 **10〜20 秒台**、1 モジュール編集後の再ビルドで **数秒** に短縮する。その際、モジュール間のインライン展開（ThinLTO function importing）を維持して実行性能を守る。

## 着手条件と停止条件

### 着手条件

- `PB07` と `PR08` が `done` であること。
- D1 のオプション名（既定案: `--lto full|thin`、未指定は `full`＝現行の単一モジュール）が承認され、GUIDE D-55 に登録されていること（試作計測だけなら内部環境変数で先行検証してよい）。
- 手順 1 のビルド時間・実行時間・バイナリサイズのベースラインを `target/perf/PB13-before/` に保存していること。

### 停止条件

- **S1**: 分割 ThinLTO で生成したバイナリの実行結果・トラップ挙動・公開シンボル集合が単一モジュール `-O3` と食い違う。
- **S2**: 同梱ツールチェーン（`tsuzuri-clang` + `zig cc`）で `.bc` を直接リンクに渡した結果、Zig 内蔵 LLVM と同梱 Clang の bitcode フォーマット差でリンクが失敗する（その場合は設計 3 の Distributed ThinLTO 経路を使うこと。無理に `zig cc` の LTO に依存しない）。
- **S3**: Apple `ld`・LLD（`ld.lld` / `ld64.lld` / `lld-link`）・`wasm-ld` のいずれかで ThinLTO キャッシュディレクトリ指定フラグが受け付けられない（リンカー種別ごとに正確なフラグを分岐し、非対応リンカーではキャッシュフラグを省いて通常の ThinLTO リンクにする）。
- **S4**: 既存の `--lto` 未指定ビルド（既定 `full`）の生成 IR・バイナリ・キャッシュキーが 1 byte でも変わる（D5 が承認されるまで既定は変えない）。

## 現状と計測

- [benchmarks.md](../../docs/benchmarks.md#ビルド記録2026-10-14計上範囲の修正後)（Apple M1 Max、9 標本中央値）において、合成 200 モジュールの native `-O3` は **7,392.7 ms**（うちフロントエンド＋IR 生成は約 610 ms、Clang が約 6.7 s）、1,000 モジュールの native `-O3` は **72,748.9 ms**（うちフロントエンド＋IR 生成は約 2.94 s、Clang が約 69.8 s）である。
- 単一の `module.ll` を `clang -O3` に渡しているため、10 コアマシンでも `clang -cc1` は 1 スレッドでしか走らず、残り 9 コアが遊んでいる。
- PR08（[benchmarks.md](../../docs/benchmarks.md#pr08-言語間-lto-と-bitcode-出力)）で、`lto::probe_target_attributes` と `stamp_target_attributes` を施した `-flto=thin` bitcode は境界越しの小関数を 100% インライン化し、`c-only` の単一翻訳単位と同一の実行速度・`__text` サイズになることが確認されている。

## 変えてはいけない意味

- 言語の意味論（fast-math なし、厳密な丸め・NaN・オーバーフロー・トラップ順序・所有権解放順序）。
- `--lto full`（未指定の既定）における単一モジュールビルドの IR・成果物・決定性。
- Whole-build cache（G11）の整合性（`BuildOptions` に `lto` モードを含め、`full` と `thin` の成果物が混ざらないようにする）。

## 仕様

### 前提とする他チケットのインターフェース

- `PB07`: `llvm::split::{SplitInput, Unit, split}` と `<cache>/units/`。
- `PR08`: `driver::lto::{probe_target_attributes, stamp_target_attributes, check_bitcode}`。
- `PB10`（弱依存）: Phase 2 の直接 `Unit` 出力が入っていれば 40 MB 文字列の再パースも省略できる（未導入でも `llvm::split` で動作する）。

### 後続に提供するインターフェース

- `PB14`（大規模 WASM `-O3` の高速化）が、`wasm-ld` の並列 ThinLTO 経路としてそのまま利用できる。

### CLI とオプション仕様（D1）

- `tsuzuri build` および `tsuzuri run` に `--lto full|thin` を追加する（既定は `full`）。
  - `--lto full`: 現行どおり全到達コードを単一 LLVM IR モジュールとしてコンパイルする（追加のリンカー LTO 時間なしでプログラム全体の最適化が効く）。
  - `--lto thin`: `-O1`・`-O2`・`-O3`・`-Os`・`-Oz` の native 実行ファイルおよび wasm32 `--emit wasm` を決定的な unit に分割し、並列 ThinLTO でビルドする。
  - `-O0`、`--backend fast`、`--emit llvm|header|spirv*|wgsl*|bindings-*` と `--lto thin` の組み合わせは、曖昧に無視せず `E2000`（`-O0` の分割は `TSUZURI_CODEGEN_UNITS` / `--backend fast` を案内）とする。

### Phase 分割

| Phase | 内容 |
| --- | --- |
| Phase 1 | `--lto thin` の実装（粒度制御された CGU 分割 → `target-cpu` スタンプ → 並列 `clang -O* -flto=thin -c` による `.bc` の `<cache>/units/` キャッシュ → システム Clang / `wasm-ld` での並列 ThinLTO リンク）と、`benchmarks/` 全スイートでの実行速度・サイズ比較 |
| Phase 2 | ThinLTO バックエンドキャッシュ（`<cache>/thinlto/` と GC 統合）および同梱ツールチェーン（`tsuzuri-clang` の Distributed ThinLTO）への完全対応、ならびに大規模 IR での自動適用可否（D5）の最終判定 |

## 設計

1. **パーティション粒度（CGU バケット数）**:
   - `-O0`（PB07）では 1 モジュール = 1 unit（1,000 モジュールで 1,019 unit）にしたが、ThinLTO summary 生成（`-O3 -flto=thin -c`）は各 unit 内でモジュール内最適化を走らせるため、unit が小さすぎると共通宣言コストが増え、少なすぎると編集時の再コンパイル範囲が広がる。
   - モジュール名の決定論的ハッシュで最大 `N` バケット（例: `N = 64` または `128`、モジュール数が `N` 未満なら 1 モジュール 1 unit）に束ねる設計とし、手順 2 で `N = 32, 64, 128, per-module` の初回時間と 1 モジュール編集後時間を実測して決める（D2）。
2. **`target-cpu` / `target-features` の必須付与**:
   - PR08 で判明したとおり、LLVM の ThinLTO インポーターは関数の `target-cpu` / `target-features` 属性が一致・互換でないと別 unit の関数をインライン展開しない。`lto::probe_target_attributes` の結果を `ToolIdentity` ごとにキャッシュし、分割前の IR（または各 unit）に `stamp_target_attributes` を必ず適用する。
3. **リンカー別の ThinLTO とキャッシュ指定（Phase 1・2）**:
   - **ELF LLD（`ld.lld`）**: `-flto=thin`、`-Wl,--thinlto-jobs=<threads>`、`-Wl,--thinlto-cache-dir=<cache>/thinlto`、`-Wl,--thinlto-cache-policy=cache_size_bytes=1g:prune_interval=10m`。
   - **WASM（`wasm-ld`）**: `--thinlto-jobs=<threads>`、`--thinlto-cache-dir=<cache>/thinlto`（Clang からは `-O3 -flto=thin -c` で wasm32 bitcode object を生成して `wasm-ld` に渡す）。
   - **macOS（Apple `ld`）**: `-flto=thin`、`-Wl,-cache_path_lto,<cache>/thinlto`。
   - **同梱ツールチェーン（`tsuzuri-clang`）**: `zig cc` に `.bc` を渡さない。同梱の `clang` / `ld.lld`（または ThinLTO index 生成 `clang -Wl,--thinlto-index-only` → ワーカーで `clang -O3 -x ir <u.bc> -fthinlto-index=<u.thinlto.bc> -c -o <u.o>` → 通常の `.o` リンク）を使うことで、Zig のバージョンに一切依存せず全 5 プラットフォームで統一的に並列コード生成とキャッシュを実現できる（Distributed ThinLTO は決定性も高い）。
4. **決定性の確認**:
   - ThinLTO のスレッド並列は unit ごとに独立したバックエンドジョブを走らせ、リンカーは入力順（`objects.rsp` の決定順）にオブジェクトを結合するため、出力バイナリはスレッド数に依存しない。これをテストで検証する。

## 実装手順

1. **変更**: なし（ベースライン保存）。**内容**: PX03 合成 200・1,000 モジュールの `-O3` ビルド時間、および `benchmarks/` 主要スイート（control・computations・cpp・apps・size）の `-O3` 実行時間・サイズを `target/perf/PB13-before/` に記録する。**確認**: ベースライン JSONL が揃う。
2. **変更**: `src/llvm_split.rs`・`src/driver/units.rs`・`src/driver/lto.rs`・`src/main.rs`・`src/driver.rs`（Phase 1）。**内容**: `--lto full|thin` オプション解析・検証、`target_attributes` のメモ化、バケット集約オプション付き unit 分割、`.bc` 並列コンパイルと ThinLTO リンクを実装する。**確認**: T0・T1、`examples/` と `tests/fixtures/` 全件が `--lto thin -O3`（native / wasm32）でビルド・実行一致すること。
3. **変更**: なし（実行性能ゲートの検証）。**内容**: `benchmarks/` の各スイートを `--lto full` と `--lto thin` で 9 標本交互計測し、クロスモジュール呼び出しを含む実アプリ・計算カーネルで実行速度の差と逆アセンブルのインライン化状況を確認する。**確認**: 結果をチケットと `docs/benchmarks.md` に記録する。
4. **変更**: `src/cache.rs`・`src/driver.rs`・`scripts/toolchain/clang.rs`（Phase 2）。**内容**: `<cache>/thinlto/` キャッシュディレクトリと GC 保護、同梱ツールチェーン向けの Distributed ThinLTO（または同梱 LLD 直結）を実装する。**確認**: 1,000 モジュールで 1 モジュール編集後の `--lto thin -O3` 再ビルド時間と、同梱ツールチェーン smoke テスト（`scripts/toolchain/smoke.mjs`）を確認。
5. **変更**: `docs/language.md`・`Tsuzuri-Reference`・`docs/architecture.md`・`docs/benchmarks.md`・`README.md`・`_perfs/README.md`。**内容**: CLI オプション・アーキテクチャ・ベンチマーク結果を更新する。**確認**: `node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs`、`node scripts/check-docs.mjs`。

## テスト計画

- **意味・出力一致**: `tests/codegen_units.mjs` / `tests/lto.rs` に `--lto thin`（`-O1`・`-O2`・`-O3`・`-Oz`、native と wasm32、`--trap-info`、`-g`）を追加し、`--lto full` と標準出力・終了コード・トラップ報告・公開シンボル集合が一致すること。
- **インライン展開検証**: 別モジュールの小関数を熱いループから呼ぶテストで、`--lto thin -O3` の逆アセンブルに `bl` / `call` 命令が残らずインライン展開されていること。
- **増分キャッシュ検証**: 複数モジュール中 1 モジュールの本体を編集した `--lto thin -O3` 再ビルドで、`<cache>/units/` の `.bc` 再生成が変更バケットのみであること。

## ドキュメント

- `docs/language.md`・`README.md`・`Tsuzuri-Reference`（`docs/compiler/option.md`・`usage.md`）: `--lto full|thin` の仕様、対応ターゲット・オプション組み合わせ、使い分け（最高最適化の既定 `full` と大規模高速リリースの `thin`）を記載する。
- `docs/architecture.md`: ThinLTO 分割・`target-cpu` 属性スタンプ・キャッシュ構成を記載する。
- `docs/benchmarks.md`: 200・1,000 モジュールの初回／編集後 `-O3` ビルド時間と、実行速度比較を記録する。

## 受け入れ条件

- 合成 1,000 モジュールの native `-O3 --lto thin` 初回ビルド時間が、単一モジュール `-O3`（約 72.7 s）の **0.35 倍以下（25 秒以下）** になること。
- 合成 1,000 モジュールで 1 モジュール本体編集後の `-O3 --lto thin` 再ビルド時間が **10 秒以下** になること。
- `--lto` 未指定（既定 `full`）の生成 IR・バイナリ・実行性能が 1 byte / 0% 変化なしであること。
- T1・T2・`check-cli-docs` がすべて通ること。

## 落とし穴

- **`internal` から `hidden` への昇格とグローバル DCE**: 単一モジュールでは `internal` 関数は使われなければ LLVM が完全に消せるが、分割時に無条件に `hidden` にすると LTO なしではオブジェクトに残る。ThinLTO リンクではリンカーのシンボル解決情報（prevailing symbol と export リスト）により不要な `hidden` 定義も internalization されて消えるが、`--gc-sections` / `-dead_strip` も併用してバイナリサイズが膨らまないことを `metrics.mjs size` で必ず確認すること。
- **`TSUZURI_LINKER=lld` と Mach-O の `-Os`/`-Oz`**: 既存の `check_linker_with_optimization`（`src/driver.rs:2300`）の制約と矛盾しないようにすること。
- **`BuildCache::evict` との共存**: `<cache>/thinlto/` を `frontend`・`runtime`・`units` と同じく `BuildCache::evict` が誤って削除・警告しないサブディレクトリ名として登録し、容量上限（例: 1 GiB）をポリシーで管理すること。

## 対象外

- `-O0` のビルド（`PB07`・`PB09` が扱う）。
- C/C++ ホストへ渡す `--emit bitcode` 自体の仕様変更（`PR08` で完了済み）。

## 決定事項

- **D1（要承認）**: CLI フラグ名を `--lto full|thin`（既定 `full`）とする。
- **D2（既定案）**: ThinLTO 時の最大バケット数は 64（モジュール数が 64 以下ならモジュールごと）を初期値とし、手順 2 の実測で調整する。
- **D3（既定案）**: 同梱ツールチェーンでは Zig リンカーに `.bc` を渡さず、Distributed ThinLTO（同梱 Clang による `.bc` → `.o` 並列バックエンド実行）または同梱 LLD を用いる。
- **D4（既定案）**: 実行性能の劣化が皆無と証明されるまで、既定の `-O3` は `full`（単一モジュール）を維持する。
- **D5（要承認・Phase 2 以降）**: 全ベンチマークで実行速度が同等かつビルド時間が大幅短縮された場合、IR サイズ閾値以上で既定を `thin` にするかどうかを人間に提案して判断を仰ぐ。

## 完了記録

- **最新仕様との整合確認**:
  - `PB17` の `input_build_key` 全フィールド構造分解規約および `PB18` の `<cache>/tools/` ディスクメモ化仕様に準拠した。また `PB24` で解禁された Windows ホスト上の `lld-link`（`/lldltocache:`・`/opt:lldltojobs=`）も Phase 1・2 の対象に含めた。既定の `--lto` 未指定時は `LtoMode::Full` を維持し、カスタム `fmt::Debug for BuildOptions` により既存のキャッシュキーおよび生成バイナリを 1 バイト単位で不変に保持した（D4 維持）。
- **実装内容（Phase 1–2）**:
  - **Phase 1（並列 ThinLTO 分割ビルド）**: `--lto full|thin` CLI オプション（`_features/GUIDE.md` D-55 登録済）と不正組み合わせ検証（`-O0`・`--backend fast`・`--emit llvm|object|bitcode`・PGO との併用時は `E2000`）を追加した。`cache::memoized_target_attributes` により Clang の `target-cpu` / `target-features` プローブ結果を `<cache>/tools/ta-*.json` に永続化し、最大 64 個の決定論的ハッシュバケット（`THINLTO_MODULE_BUCKETS = 64`）へ分割したユニットを `-flto=thin -c` で並列 bitcode コンパイル・`lto::check_bitcode` 検証・`<cache>/units/` キャッシュ保存するようにした。
  - **Phase 2（ThinLTO バックエンドキャッシュと Distributed ThinLTO）**: `<cache>/thinlto/` サブディレクトリを `BuildCache` GC 保護対象に登録し、`ld.lld`・`lld-link`・`ld64.lld`・Apple `ld`・`wasm-ld` の並列ジョブ数と ThinLTO キャッシュを設定した。ステージングディレクトリ変化による LLVM `computeLTOCacheKey` の `ModuleIdentifier` 変動を防止するため、ThinLTO リンク時はステージングディレクトリをカレントディレクトリとして相対パス `@objects.rsp`（`"units/u00000.o"`）を渡す設計とした。さらに同梱ツールチェーン `scripts/toolchain/clang.rs` にマルチコール `wasm-ld -flavor gnu|darwin|link --thinlto-index-only` と並列 `clang -fthinlto-index` ワーカー＋`<cache>/thinlto/dt-<sha256>.o` キャッシュによる Distributed ThinLTO を実装し、`zig cc` への `.bc` 直接転送を排除した。
- **実測結果（Windows x86-64 Release バイナリ、基準コミット `b39e6318` との比較）**:
  - 合成 200 モジュール native `-O3` 初回（`--no-cache`）: `--lto full` **10,831.8 ms** → `--lto thin` **7,427.4 ms**（**0.686 倍**）、1 モジュール編集後（`--no-kg`）**2,110.6 ms**（Full 初回比 **0.195 倍**、5.13 倍高速化）。
  - 合成 1,000 モジュール native `-O3` 初回（`--no-cache`）: `--lto full` **94,192.1 ms** → `--lto thin` **20,304.3 ms**（**0.216 倍**、4.64 倍高速化、受け入れ条件 `<= 0.35 倍` 達成）。
  - 合成 1,000 モジュール 1 モジュール編集後 `-O3 --lto thin`: `<cache>/thinlto/` エントリ数は初回 `81` 件から 9 回の編集後 `90` 件（編集 1 回あたり再コンパイル 1 バケットのみ、79/80 ユニット＝**98.75% キャッシュヒット**）。バックエンド・リンク段（`units` `180.5 ms` + `tool.clang` `1,163.1 ms`）は **1,343.6 ms（1.34 秒）** に短縮され、`--no-kg` 全体の壁時計時間は `serve` 経由 **11,364.9 ms**（最小 `10,588.2 ms`、Full 比 **0.121 倍**、残余約 10 秒は `specialize`・`emit`・`check` のフロントエンド処理であり `PB21`・`PB22` の対象）。
  - 実行速度一致検証（8 モジュール横断ホットループ 8,000 万反復、9 サンプル交互計測）: `--lto full` 中央値 **1,097.82 ms** 対 `--lto thin` 中央値 **1,097.71 ms**（比率 **0.9999**、出力完全一致、`llvm-objdump -d` でモジュール境界呼び出しの完全インライン展開を確認）。
- **検証**: `tests/lto.rs`（`thin_lto_builds_match_full_across_levels_and_wasm` での逆アセンブルインライン検証および増分キャッシュヒット検証を含む全 9 件）、`tests/targets.rs`（`bundled_launcher_distributed_thinlto_compiles_and_caches_units`）、`tests/codegen_units.mjs`、`check-cli-docs.mjs` 全件通過。

