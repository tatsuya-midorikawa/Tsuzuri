# PB33: 未使用のカリー化・クロージャアダプタ（`@tz.apply.*`・`@tz.env.*`・`@tz.desc.*`）のオンデマンド生成

| 項目 | 内容 |
| --- | --- |
| ID | PB33 |
| 分類 | ビルド速度・IR サイズ（フロントエンド `emit` 段および Clang 入力モジュール縮小） |
| 優先度 | P2（多引数ヘルパー関数を多用するライブラリの生成 IR 行数と `-O0`〜`-O3` コンパイル時間を削減する） |
| 規模 | M |
| 依存 | [PM02](PM02-closure-representation.md), [PB07](PB07-incremental-codegen.md), ([PB28](PB28-dependency-body-skipping-in-builds.md)) |
| 後続 | – |
| 関連 | [PB15](PB15-deduplicate-identical-generated-functions.md), [PB22](PB22-single-pass-ir-emission-without-post-scans.md), [PB32](PB32-dedup-pass-share-after-pb28.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roc-redis` を参考にした Redis 実装の LLVM IR 検査から起票） |
| 承認 | 不要（実行結果・公開 ABI・分割コンパイル互換性を変えない不要内部シンボルの生成抑止） |
| 改善する劣位 | 直接完全適用でしか呼ばれない内部関数や組み込みラッパーに対しても `closure_wrappers` が無条件に全段の `@tz.apply.*`・`@tz.env.clone.*`・`@tz.env.drop.*`・`@tz.desc.*` を生成し、IR テキストと Clang の解析コストを膨らませている |
| 主な影響ファイル | `src/llvm.rs`, `src/llvm_split.rs`, `src/llvm_dedup.rs`, `tests/closure_representation.rs`, `tests/currying.rs`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | PX03 の合成 200・1,000 モジュールおよび実アプリ／標準ライブラリ使用プロジェクトの `--emit llvm` 行数・`emit` 段時間・`tool.clang` 時間（`-O0` / `-O3`） |

## 目的

名前付き関数および組み込みラッパー関数に対するクロージャ記述子・段階適用アダプタ（`@tz.desc.<name>.<k>`・`@tz.apply.<name>.<k>`・`@tz.env.clone.<name>.<k>`・`@tz.env.drop.<name>.<k>`）を、実際にクロージャ値や部分適用として参照されうる関数に限定して出力し、生成 IR サイズとフロントエンド／LLVM バックエンド双方のビルド時間を削減する。

## 現状

- Redis クライアント実装の `--emit llvm`（`tz-redis.ll`）を調査したところ、常に全引数を与えて直接 `call @tz.fn.*` されるだけの 3 引数内部関数（`Decoder.slice_copy`・`Decoder.scan_line_terminator` 等）や、組み込みラッパー（`$builtin.Simd.load`・`$builtin.Simd.eq` 等）に対しても、`src/llvm.rs` の `closure_wrappers` が 1 関数あたり 5〜7 個の内部関数定義と複数の `@tz.desc.*` 定数を出力していた。
- 単一モジュール `-O3` では最終的に LLVM の Dead Global Elimination で除去されるが、それに至るまでに (1) Tsuzuri 側の IR 文字列構築・後処理走査（PB15/PB30 の関数走査対象数を含む）、(2) LLVM IR パーサの読み込み、(3) インライナ・GlobalDCE の初期走査のすべてが全アダプタを処理している。
- しかも codegen unit 分割ビルド（PB07 / PB13 ThinLTO）では、他ユニットから参照される可能性を考慮して `hidden` リンケージになるシンボルはユニット単体コンパイル時に消せない場合がある。

## 仕様（案）

- **単一モジュール出力（`-O1`〜`-O3 --lto full`、`--emit llvm` 等）**:
  - 到達した式木の中で、関数 `f` が関数値（未飽和参照・部分適用・クロージャ生成・`tzroutine` 起動アダプタ等、`@tz.desc.<f>.0` または `@tz.apply.<f>.*` を参照する箇所）として一度も使われていない場合、`f` の `closure_wrappers` 出力を丸ごと省略する（ラムダ `$lambda.*` や `once` 等、元々クロージャとして作られるものは従来どおり出力）。
- **分割コンパイル出力（PB07 codegen unit 分割 / `--lto thin`）**:
  - `private` 関数およびモジュール内生成ヘルパー（他モジュールから名指せない関数）は、自モジュール内で関数値化されていなければ省略できる。
  - 他モジュールの unit から関数値として参照されうる公開関数については、(a) プログラム全体の軽量ビット集合（どの関数 ID が関数値化されたか）を使う場合は unit キャッシュキー（PB07）の独立性を壊さない範囲に限定するか、(b) 呼び出し側 unit に `linkonce_odr` / 局所アダプタを出すか、(c) まずは `private` 関数＋単一モジュール経路＋`$builtin.*` の未参照分のみ省略するかのいずれかを計測して決定する（PB07 の他モジュール編集時 unit キャッシュヒット率を絶対に悪化させないことを必須条件とする）。
- 実行時の動作・ABI・トラップ位置・デバッグ情報・IR 決定性は 100% 維持する。

## 設計

1. `CheckedModule`（または `emit_program` の到達走査）で、`@tz.desc.<name>.*`／`@tz.apply.<name>.*` を実際に必要とする関数 ID 集合を決定的に収集する。
2. 単一モジュール経路と PB07 分割経路の境界条件（`llvm_split.rs` のユニット分割規則とシンボル可視性）を照合し、リンク欠落（undefined symbol）が絶対に起きない条件を定める。
3. `llvm_dedup.rs`・`llvm_preempt.rs`・`llvm_traps.rs` の既存テストでアダプタ存在を前提にしている単体テストを確認し、関数値使用ケースと直接呼び出しケースの双方を検証する。

## テスト計画

- 直接呼び出しのみの多引数関数で `@tz.apply.*`・`@tz.env.*`・`@tz.desc.*` が出力されないこと、同じ関数を部分適用または高階関数へ渡した瞬間に正しく出力・実行されることを `tests/currying.rs`・`tests/closure_representation.rs` で検証する。
- PB07 分割ビルド（`-O0`・`-O3 --lto thin`・`--debug-map`）で、別モジュール公開関数を直接呼ぶケース・部分適用するケース・1 モジュール編集後の再ビルドキャッシュ再利用がすべて正常に通ることを確認する（`tests/codegen_units.mjs`）。
- PX03 ベンチマークおよび実プロジェクトで `--emit llvm` サイズ・`emit` 段・`tool.clang` 時間を前後比較する。

## 受け入れ条件

- [x] 直接完全適用のみで呼ばれる関数の不要な `@tz.apply.*`・`@tz.env.*`・`@tz.desc.*` が安全に省略され、生成 IR サイズと関数定義数が減少する。
- [x] 部分適用・高階関数渡し・コールバック・`tzroutine`・PB07 分割コンパイル・unit キャッシュ独立性がすべて壊れない。
- [x] 全テスト（native / WASM、`-O0` / `-O3`、`--lto full` / `thin`）が通過し、IR 出力が決定的である。

## 実装結果

- **オンデマンド生成（`src/llvm.rs`, `src/llvm/emitter_expr.rs`）**: `FunctionEmitter::closure_descriptor` および `FunctionEmitter::routine_go` が実際に参照した関数 ID のみを `Globals::closure_wrappers`（並列ワーカー経路は `WorkerFunctionChunk::closure_wrappers` 経由でマージ）へ記録し、`emit_program_in_sections` で `call_specialization::emit_workers` と不動点ループを組んで `(emitted_names.order_pos[id], id)` の決定的順序で `closure_wrappers` を出力するよう変更した（トラップ位置追跡の `marks.source` も維持）。
- **IR 縮小実測（PX03 合成プロジェクト、`--emit llvm -O0`）**:
  - 480 モジュール: 従来 16.9 MB（約 34.8 KB/モジュール）→ **13.17 MB（26.79 KB/モジュール、-23.0%）**、全 480 モジュール中の `@tz.apply.*`・`@tz.desc.*` は実際にクロージャ値化されるラムダ等のみへ削減。
  - 200 モジュール: 5.53 MB（27.00 KB/モジュール、199,522 行、6,723 関数定義、うち `@tz.apply.*` 参照 812 箇所）。
  - 直接呼び出しのみの多引数関数・再帰関数・`export def`・`new [T](n, \i -> ...)` 初期化ラムダで `@tz.apply.*` / `@tz.env.*` / `@tz.desc.*` が完全に 0 件となることを `tests/closure_representation.rs` および `tests/currying.rs` で検証。
- **PB07 分割コンパイル・テスト調整**: `tests/llvm_handoff.rs` の未到達削除差分期待値（`Main.unused` の未使用アダプタ非生成）と `tests/codegen_units.mjs` の C6 `auto` 16 MB 閾値サンプルモジュール数（480 → 620 モジュール、17.0 MB）を PB33 後の実測に合わせて更新し、32 ケース全通過および無関係モジュール unit のバイト一致を確認した。

## 対象外

- クロージャ表現そのもの（`%tz.closure` / `%tz.closure.desc` のレイアウト変更、PM02 の範囲）。
