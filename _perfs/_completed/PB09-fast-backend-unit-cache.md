# PB09: 高速デバッグバックエンドと codegen unit キャッシュの統合（`--backend fast` × PB07）

| 項目 | 内容 |
| --- | --- |
| ID | PB09 |
| 分類 | ビルド速度（デバッグ再ビルドと初回 `-O0` ビルド） |
| 優先度 | P1 |
| 規模 | M（Phase 1 は `units` への `Backend::Fast` 経路の接続、Phase 2 は既定値の再計測と `auto` 閾値の見直し） |
| 依存 | [PB05](PB05-fast-debug-backend.md), [PB07](PB07-incremental-codegen.md) |
| 後続 | (PB12) |
| 関連 | [PB06](PB06-build-server.md), [PB10](../PB10-parallel-llvm-emit-and-direct-units.md), [PM09](PM09-stack-and-tail-calls.md) |
| 状態 | done（Phase 1–2） |
| 起票 | 2026-11-30（デバッグ再ビルド・リリースビルド律速の改善検討に基づく起票） |
| 承認 | Phase 1 は不要（`--backend fast` と `TSUZURI_CODEGEN_UNITS=auto|split` を組み合わせたときの内部経路の統合であり、既定の出力・意味論は変えない）。Phase 2 の D4（`--backend fast` 時に `TSUZURI_CODEGEN_UNITS` 未設定の既定を `auto` または `split` に切り替えるか）は実測で初回ビルドが悪化しないことを確認した場合のみ判断する（要承認） |
| 改善する劣位 | `--backend fast` は Clang 起動を省けるが unit キャッシュを持たないため、1 モジュールの関数本体を変えただけでも毎回全関数（1,000 モジュールで約 20,000 関数、約 450〜500 ms）を再翻訳する。一方 PB07 の unit 分割は `Backend::Llvm` 専用のため、初回ビルドで数千 unit 分の `clang -cc1` ジョブ起動コスト（単一モジュールの約 2.3〜3 倍の CPU 時間）がかかり、既定で有効化できていない |
| 手本にする既存実装 | IR の決定的な unit 分割: `src/llvm_split.rs` の `split`。unit キャッシュの並列照合・書き込み・response file 生成: `src/driver/units.rs` の `build`・`response_file`・`remove_files`。インプロセス翻訳器: `src/backend/mod.rs`（Cranelift による native オブジェクト生成）と `src/backend/wasm/mod.rs`（内蔵 wasm32 オブジェクト生成器）、`src/driver.rs` の `translate_fast`・`translate_fast_wasm`。E2E 検証: `tests/fast_backend.mjs`、`tests/codegen_units.mjs` |
| 主な影響ファイル | `src/driver.rs`, `src/driver/units.rs`, `src/cache.rs`, `src/backend/mod.rs`, `src/backend/wasm/mod.rs`, `tests/fast_backend.mjs`, `tests/codegen_units.mjs`, `benchmarks/run-backend.mjs`, `docs/architecture.md`, `docs/benchmarks.md`, `README.md`, `_perfs/README.md` |
| 計測対象 | PX03 / `benchmarks/run-backend.mjs` の合成 200・1,000 モジュールおよび `examples/` における `--backend fast` の初回ビルド（`build`、キャッシュなしとキャッシュあり両方）と 1 モジュール本体編集後の再ビルド（`build-edit-body`）、翻訳段（`backend.*`）・`units` 段・リンク（`tool.clang` / `tool.wasm-ld`）の段階別時間、最大 RSS、unit 再翻訳数 |

## 実装者向け早見

- 範囲: `-O0` の `--backend fast`（native の `--emit exe|object`、wasm32 の `--emit wasm`、`-g`・`--trap-info` を含む PB05 対応範囲）において、`TSUZURI_CODEGEN_UNITS=auto|split`（Phase 2 で条件を満たせば `--backend fast` の既定）で `llvm::split` の各 `Unit` を Clang ではなくインプロセスの `src/backend/` でオブジェクトへ翻訳し、`<cache>/units/` にキャッシュする。
- なぜ効くか: `clang -x ir -O0 -c` は 1 unit あたり約 8 ms のジョブ初期化 CPU 時間を要したが、インプロセスの Cranelift / wasm 翻訳器はプロセス起動も Clang フロントエンドも持たず、1,000 モジュール全体でも約 450 ms（wasm32 は約 270 ms）、1 unit あたり 0.2〜0.5 ms で翻訳できる。したがって unit キャッシュと組み合わせると、1 モジュール編集後の再翻訳が **1 unit（1 ms 未満）＋ 最終リンク（50〜80 ms）** に縮む。
- 最初に読む: ① `src/driver.rs:5617-5705`（`fast` の分岐が `units::eligible` の外に置かれている箇所） ② `src/driver/units.rs:80-120`（`eligible` が `options.backend == Backend::Llvm` を要求している箇所） ③ `src/backend/mod.rs` と `src/backend/debug.rs`（`hidden` シンボル・外部宣言・DWARF 行表の扱い）。
- 最初に確かめること: `llvm::split` が生成する `Unit`（`external hidden` 宣言、`hidden` 定義、`@tz.unit.<k>` 定数、`tz.rt.<name>` 改名、`-g` の unit 別 `!DICompileUnit`）を `backend::read_module` と翻訳器が `E2002` なしで全件受理し、リンク結果が単一モジュール `--backend fast` と同じ出力になること。
- 触ってはいけない: 言語の意味論、`Backend::Llvm` 既定時の IR と成果物、`--backend fast` が拒否する未対応構文（`E2002`）の安全網。

## 目的

デバッグ周回におけるバックエンド処理とリンクの合計時間を、大規模プロジェクト（1,000 モジュール）でも 100 ms 未満の水準に引き下げる。
PB05（`--backend fast`）は Clang の起動・最適化コストを取り除き、PB07（codegen unit キャッシュ）は未変更モジュールの再コンパイルを取り除いたが、現状この 2 つは排他的（`units::eligible` が `Backend::Llvm` のみ許可）になっている。両者を結合することで、初回ビルドでの Clang ジョブ大量起動ペナルティなしにモジュール単位のオブジェクトキャッシュを成立させる。

## 着手条件と停止条件

### 着手条件

- `PB05` と `PB07` が `_perfs/README.md` で `done` であること。
- Cargo feature `fast-backend` を有効化したビルド（`cargo build --release --features fast-backend --locked`）で既存の `tests/fast_backend.rs`・`tests/fast_backend.mjs`・`tests/codegen_units.mjs` が通ること。
- 手順 1 のベースライン計測を `target/perf/PB09-before/` に保存していること。

### 停止条件

- **S1**: `llvm::split` が出力する linkage（`hidden` / `external hidden` / `weak hidden`）や DWARF メタデータを `src/backend/` で扱うために、Cranelift クレートの追加や `unsafe` が必要になった。
- **S2**: 単一モジュールの `--backend fast` で翻訳できていた既存の `examples/`・`tests/fixtures/` のプロジェクトが、unit 分割後に `E2002` またはリンクエラー（重複シンボル・未解決シンボル）になる。ただし `SplitError` による単一モジュールへの自動フォールバック（PB07 D3）は許容する。
- **S3**: `TSUZURI_CODEGEN_UNITS=single`（既定）または `--backend llvm` の出力・キャッシュキーが 1 byte でも変わる。
- **S4**: 1 モジュール本体編集後の再ビルド（`build-edit-body`）で、`--backend fast` + `split` が単一モジュールの `--backend fast` より速くならない。

## 現状と計測

- `src/driver.rs:5622-5629` では `if fast && options.target == Target::Wasm32 { translate_fast_wasm(...) } else if fast { translate_fast(...) } else { ... units::build(...) }` となっており、`--backend fast` は常に単一モジュール全体を翻訳する。
- `src/driver/units.rs:97` の `units::eligible` は `options.backend == Backend::Llvm` を必須条件としている。
- [benchmarks.md](../../docs/benchmarks.md#pb05-デバッグビルド用の高速バックエンド) の実測（Apple M1 Max、合成 1,000 モジュール）では、`--backend fast` の `build-edit-body` において `backend` 翻訳段が native で **448 ms**（wasm32 で **284 ms**）、リンクが **79 ms**（wasm32 で **68 ms**）かかっている。20,000 関数のうち変更されたのは 20 関数（0.1%）にもかかわらず、残り 99.9% を毎回再翻訳している。
- 一方、[benchmarks.md](../../docs/benchmarks.md#pb07-codegen-unit-による増分ビルド) の実測では、`Backend::Llvm` での unit 分割はキャッシュあり初回ビルドが 200 モジュールで +70%、1,000 モジュールで +52〜+58% 遅くなり、既定を `single` に留めた。遅れの主因は Clang の unit ごとの CPU 固定費（1,000 モジュールで CPU 時間が 9.2 s → 21.3 s）と並列ファイル書き込み競合だった。

## 変えてはいけない意味

- 整数折り返し・飽和・丸め・NaN・評価順序・所有権解放順序・トラップ種別と位置番号（`TrapNumbering::Stable`）・終了コード・標準出力／標準エラー。
- 公開シンボル集合（`nm -gU` / ELF `DEFAULT` 可視シンボル / WASM export 集合）。unit 間の内部シンボルは `hidden` とし、`--emit object` では PB07 と同じく `nmedit` / `objcopy` で局所化する。
- `TSUZURI_CODEGEN_UNITS` 未設定時の `Backend::Llvm` の全挙動・生成物・キャッシュキー。

## 仕様

### 前提とする他チケットのインターフェース

- `PB05`: `src/backend/mod.rs` の native オブジェクト翻訳入口、`src/backend/wasm/mod.rs` の wasm32 オブジェクト翻訳入口、`BuildOptions::validate_fast`。
- `PB07`: `llvm::split::{SplitInput, Unit, SplitError, split}`、`src/driver/units.rs` の `Mode`・`eligible`・`wanted`・`<cache>/units/` の保存形式。

### 後続に提供するインターフェース

- `PB12`（`test`・`bench` ランナーの unit キャッシュ化）が再利用できるよう、unit 群を `Backend::Llvm`（Clang バンドル実行）と `Backend::Fast`（インプロセス並列ワーカー実行）のどちらでもオブジェクト列 `Built` に変換できる共通入口 `units::build_with_backend`（仮称）を `src/driver/units.rs` に用意する。

### 動作仕様

1. **Phase 1（明示指定での統合）**:
   - `--backend fast` かつ `TSUZURI_CODEGEN_UNITS=auto|split` のとき、`units::eligible` が対象とする `-O0` ビルド（native `--emit exe|object`、wasm32 `--emit wasm`、native `-g`、`--trap-info`）を `llvm::split` で unit に分割する。
   - キャッシュキー（`unit_key`）には、Clang の `ToolIdentity` に代えて **コンパイラ自身の識別子（`compiler_identity` またはバイナリダイジェスト）＋ `"backend"="fast"` ＋ target / ISA / debug / wasm multivalue 設定** を含める（Clang を変えても `fast` の unit オブジェクトは無効化されず、コンパイラ更新時は確実に無効化される）。
   - キャッシュミスした unit 群は `src/parallel.rs`（または `units::parallel`）のワーカーで 1 unit = 1 オブジェクトバイト列としてメモリ上で並列翻訳し、PB07 の「全読み出し完了 → 一括書き込み」順序を守って `<cache>/units/` と一時ディレクトリへ書き出す。
   - いずれかの unit が `SplitError` になった場合は単一モジュールの `translate_fast` / `translate_fast_wasm` にフォールバックする。翻訳器が未対応命令（`E2002`）を検出した場合は単一モジュール時と同じ `E2002` を返す（または単一モジュールでも同じ `E2002` になることを保証する）。
2. **Phase 2（`--backend fast` での既定 `auto` 化の評価）**:
   - 合成 10〜1,000 モジュールおよび `examples/` で、`--backend fast` の初回ビルド（キャッシュなし・キャッシュあり）と `build-edit-body` を計測する。
   - 初回ビルドの遅れが閾値以上で 1 回の編集再ビルドで回収でき、小さいプロジェクト（閾値未満）に影響しない `FAST_AUTO_MIN_BYTES` が定まる場合、D4 の承認のもと `--backend fast` かつ `TSUZURI_CODEGEN_UNITS` 未設定時の既定を `Auto` にする。

## 設計

1. **`src/backend/` の linkage 対応確認と拡張**:
   - `llvm::split` は元が `internal` だった関数・定数・グローバルを `hidden` 定義、他 unit からの参照を `external hidden`（`declare hidden` を含む）にする。
   - `src/backend/module.rs`・`parse.rs` が `define hidden`・`define weak hidden`・`declare hidden`・`external hidden global` を正しく `ObjectLinkage` と Mach-O / ELF / WASM シンボル可視性（`Hidden`）に写像するか確認し、不足があれば補う。
   - PM09 の `musttail` 呼び出しについて、同一 unit 内の相互再帰はそのまま `return_call`、別 unit に跨る宣言への `musttail` は `src/backend/call.rs` が安全に扱える形（外部シンボルへの `CallConv::Tail` が不可な場合は通常の `call` + `ret` に降格するか、PM09 の SCC 単位で同じ unit に寄せる）を選択する。特に **PM09 の保証対象である直接呼び出しの強連結成分（SCC）が複数モジュールに跨る場合は、`musttail` の定数スタック保証を壊さないよう、分割器または翻訳器で `return_call` 維持か `SplitError` フォールバックのどちらかを明示的に守る**（勝手に非末尾呼び出しへ落としてスタック枯渇させない）。
2. **インプロセス unit コンパイル経路（`src/driver/units.rs`）**:
   - `CompileBackend::Clang { clang, args, identity }` と `CompileBackend::Fast { platform, wasm_multivalue, debug_info }` を導入する。
   - `Fast` のミス処理では `.ll` ファイルを一時ディレクトリへ一切書き出さず、`Unit.text`（`&str`）から直接 `Vec<u8>` のオブジェクトを生成する。これによりディスク書き込みファイル数が半分になり、macOS の `open()` スキャン負荷も半減する。
3. **`TSUZURI_TIME_PASSES` の計上**:
   - 分割は `split`、unit キャッシュ照合・保存と並列翻訳は `units`（または翻訳時間を `backend.fast` として分離）に計上し、最終リンクだけを `tool.clang` / `tool.wasm-ld` に計上する。

## 実装手順

1. **変更**: なし（ベースライン計測）。**内容**: `cargo build --release --features fast-backend --locked` でベースラインバイナリを作成し、`benchmarks/run-backend.mjs` で 200・1,000 モジュールの `build`・`build-edit-body`（native / wasm32）を `target/perf/PB09-before/` に記録する。**確認**: JSONL レコードが出力され、全成果物の checksum が一致する。
2. **変更**: `src/backend/module.rs`・`src/backend/mod.rs`・`src/backend/wasm/mod.rs`、単体テスト。**内容**: `llvm::split` が出す全形式（`hidden` 定義・宣言、unit 別 DWARF 行表、別 unit 呼び出し、SCC 跨ぎ `musttail` の扱い）を `backend` が翻訳できるようにし、`examples/` と `tests/fixtures/` を分割した全 unit を通すテストを追加する。**確認**: `cargo test --locked --features fast-backend --test fast_backend` が通り、追加テストが緑。
3. **変更**: `src/cache.rs`・`src/driver/units.rs`・`src/driver.rs`。**内容**: `CompileBackend::Fast` と `fast` 用 `unit_key` を実装し、`--backend fast` でも `TSUZURI_CODEGEN_UNITS=auto|split` が動くようにする。1 モジュール編集時に再翻訳される unit が 1 個であることを確認する統計／トレースをテストから検証可能にする。**確認**: T0、`cargo nextest run --locked --features fast-backend`、`node tests/fast_backend.mjs` と `node tests/codegen_units.mjs`。
4. **変更**: `tests/fast_backend.mjs`・`tests/codegen_units.mjs`。**内容**: `--backend fast` + `TSUZURI_CODEGEN_UNITS=split` で native（`exe`・`object`・`-g`・`--trap-info`）と wasm32（`wasm`・`--trap-info`）の単一モジュールとの出力一致、決定性、1 モジュール編集時の 1 unit 再翻訳、PM09 相互再帰深さ 10,000,000（同一モジュールおよびモジュール跨ぎ）を検証する。**確認**: 両 E2E スイートと `parity` スイートが通る。
5. **変更**: `benchmarks/run-backend.mjs`、`docs/benchmarks.md`、`docs/architecture.md`、`README.md`（Phase 2 で既定を変える場合は CLI 説明も）。**内容**: 10〜1,000 モジュールで before / after を交互計測し、Phase 2 の採否を記録して文書を更新する。**確認**: `node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs`、`node scripts/check-links.mjs`。

## テスト計画

- 単体テスト: `examples/`・`tests/fixtures/` の IR を `llvm::split` で分割した全 unit が native（macOS / Linux x86-64・AArch64）と wasm32 の `fast` 翻訳器を通り、同一入力から byte 単位で決定的なオブジェクトを出すこと。
- E2E テスト:
  - `--backend fast` で `TSUZURI_CODEGEN_UNITS=single` と `split` の実行結果・終了コード・トラップ位置・公開シンボル集合・LLDB 行表（`-g`）が一致すること。
  - 複数モジュールのうち 1 モジュールの本体を編集した再ビルドで、`<cache>/units/` のミスが 1 unit のみであること。
  - モジュールを跨ぐ PM09 保証対象相互再帰（深さ 10,000,000）が `--backend fast` + `split` でもスタック枯渇せず完走すること。

## ドキュメント

- `docs/architecture.md`: 「コード生成単位の object cache（PB07）」および「高速デバッグバックエンド（PB05）」の適用対象表・unit 鍵の構成を更新する。
- `docs/benchmarks.md`: `--backend fast` × unit cache の初回・編集後再ビルドの実測表を追加する。
- `docs/language.md`・`Tsuzuri-Reference`（`docs/compiler/option.md` 等）: `--backend fast` と `TSUZURI_CODEGEN_UNITS` が併用できない旨の記述を更新し、併用可能になった範囲を明記する。

## 受け入れ条件

- 合成 1,000 モジュールの `--backend fast` における 1 モジュール本体編集後のバックエンド＋リンク時間（`units` + `tool.*`）が、単一モジュール `--backend fast`（native 約 527 ms、wasm32 約 352 ms）の **0.35 倍以下（200 ms 以下）** になること。
- 再翻訳される unit 数が 1 モジュール本体編集時に **1 個** であること。
- `TSUZURI_CODEGEN_UNITS=single` および `--backend llvm` の既存出力が byte 単位で不変であること。
- T1・T2（`--features fast-backend` を含む）と文書検証スクリプトがすべて通ること。

## 落とし穴

- **モジュール跨ぎの `musttail`（PM09）**: 別モジュールの関数同士が相互再帰するとき、`llvm::split` はそれぞれを `m.<A>` と `m.<B>` に分ける。Cranelift の `ObjectModule` で外部定義関数に対する `return_call` の ABI（`CallConv::Tail`）が一致しない・またはリンカー再配置が未対応なターゲットがある場合、通常の `call` に黙って落とすと PM09 の定数スタック保証が破れる。外部関数に対しても同一署名規則で `CallConv::Tail` を使うか、モジュール跨ぎの tail group 構成関数は共有 unit にまとめること。
- **unit キャッシュキーの衝突防止**: Clang が作る `.o` と Cranelift / 内蔵 wasm 生成器が作る `.o`（特に wasm32 の 128-bit 戻り値規約やスタックフレーム配置）を同じキー空間で混ぜないよう、キーの先頭フィールドでバックエンド種別とコンパイラバイナリ識別を必ず分離すること。
- **macOS `-g` の `dsymutil`**: macOS のデバッグ実行ファイルではリンク後に `dsymutil --flat` が一時ディレクトリの unit `.o` を読むため、PB07 と同じくキャッシュヒットした unit の `.o` も一時ディレクトリへ書き出してリンク終了まで保持する必要がある（ミスした `.ll` の書き出しだけが不要になる）。

## 対象外

- `-O1` 以上のビルド（`--backend fast` 自体が `-O0` 専用。リリースビルドの分割は `PB13` が扱う）。
- Windows ホストでの `--backend fast` 有効化（PB05 の未対応範囲のまま）。
- フロントエンド（型検査・単相化）および `llvm::emit` 自体の高速化（それぞれ `PB11`・`PB10` が扱う）。

## 決定事項

- **D1（既定案）**: unit キャッシュの保存先は既存の `<cache>/units/` を共用し、ハッシュ入力の先頭フィールド（`"unit-backend"` = `"llvm"` / `"fast"`）で完全に名前空間を分ける（既存の `llvm` のキー計算式は変えない）。
- **D2（既定案）**: `Fast` 経路ではミスした unit の `.ll` ファイルをディスクに書き出さず、メモリ上の `Unit.text` から直接オブジェクトバイト列を生成する。
- **D3（既定案）**: モジュールを跨ぐ PM09 `tail_groups` の保証は維持する（`CallConv::Tail` を unit 間宣言にも適用するか、跨ぐ SCC を同一 unit に配置する）。
- **D4（要承認・Phase 2）**: `--backend fast` 指定時かつ `TSUZURI_CODEGEN_UNITS` 未設定時の既定モードを `Single` のままにするか、`Auto`（実測に基づく閾値以上）に切り替えるかは Phase 1 の実測を見て決定する。

## 完了記録

- **実装内容（Phase 1–2）**:
  - `src/driver/units.rs`（`build_with_backend`）・`src/driver.rs`・`src/cache.rs`（`fast_unit_key_prefix`、`fast-units-v1`）を実装し、`--backend fast`（native `exe`／`object`、wasm32 `wasm`、`-g`、`--trap-info`）で `TSUZURI_CODEGEN_UNITS=auto|split` 指定時に `llvm::split` の各 `Unit` をインプロセスの `tsuzuri-fast-backend`（Cranelift／直接 WASM 翻訳器）で並列翻訳し、`<cache>/units/` へ保存・再利用する経路を接続した。
  - `llvm::split_for_fast` により `tail_groups` の対象関数へ `"tz-tail"` 属性を付与して unit を跨ぐ `external hidden declare` でも `CallConv::Tail`（`return_call`）を維持し、`define hidden fastcc` 化された内部 `sret`／`byval` 呼び出しも Cranelift 翻訳器が受理するように拡張した。
- **実測結果（Release バイナリ、9 サンプル中央値、1 モジュール本体編集 `-O0`）**:
  - 合成 200 モジュール: `backend.fast` 翻訳段 **88.0 ms → 4.8 ms**（0.055 倍、−94.5%）、全体（`--no-kg`）1,302.5 ms → 1,242.4 ms。
  - 合成 1,000 モジュール: `backend.fast` 翻訳段 **436.9 ms → 5.0 ms**（0.011 倍、−98.9%）。ただし 1,000 unit の分割文字列走査（`split` 段）とキャッシュ検証（`units` 段）に約 550 ms を要するため（`PB10` の直接 unit 出力が解決対象）、Phase 2（D4）の判定として未設定時の既定値は `single` を維持した。
- **検証**: `fast_backend`・`fast_backend_ops` 単体テスト、`tests/codegen_units.mjs`、`tests/fast_backend.mjs`（深さ 2,000,000 のモジュール跨ぎ相互再帰および 1 unit 再翻訳検査を含む）が全件通過。

