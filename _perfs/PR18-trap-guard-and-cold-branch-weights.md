# PR18: トラップガードおよびコールド異常系分岐への分岐重み（`!prof` `branch_weights`）付与

| 項目 | 内容 |
| --- | --- |
| ID | PR18 |
| 分類 | 実行速度（基本ブロック直線配置・命令キャッシュ効率・分岐予測ヒント） |
| 優先度 | P2（PGO なしの通常 `-O3` ビルドでも、残存する全境界検査・オーバーフロー検査・`@cold` 分岐でホット経路の直線配置を保証する） |
| 規模 | S |
| 依存 | [G04](../_features/_completed/G04-trap-locations.md), ([PR07](_completed/PR07-pgo.md)), ([F18](../_features/F18-inline-and-cold-attributes.md)) |
| 後続 | – |
| 関連 | [PB22](_completed/PB22-single-pass-ir-emission-without-post-scans.md) |
| 状態 | todo |
| 起票 | 2026-12-07（`roc-deflate` を参考にした DEFLATE 実装の基本ブロック配置確認と `src/llvm/emitter_expr.rs` の `guard` 調査から起票） |
| 承認 | 不要（値・トラップ動作・PGO 優先度を一切変えない静的分岐確率メタデータの付与） |
| 改善する劣位 | `FunctionEmitter::guard` が出す条件分岐に `!prof` 重みが付いておらず、複数ガードの論理合成やブロック共通化の後でコールド側がフォールスルー配置されたりホット命令列が分断される場合がある |
| 主な影響ファイル | `src/llvm/emitter_expr.rs`, `src/llvm_facts.rs`, `src/llvm_control.rs`, `tests/bounds_checks.rs`, `tests/pgo.mjs`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/control`、`benchmarks/bounds_shapes`、および複数の安全検査・エラー脱出を含むパーサ／デコーダカーネルの `-O3` 実行時間と命令配置 |

## 目的

コンパイラが生成するトラップガード分岐（`TrapKind::BoundsCheck`・`DivisionByZero`・`Overflow`・`AssertionFailed` 等）および [F18](../_features/F18-inline-and-cold-attributes.md) の `@cold` 関数呼び出しへ向かう分岐に対し、LLVM の `!prof !{!"branch_weights", ...}` メタデータを決定的に付与し、PGO を使わない通常のリリースビルド（`-O2` / `-O3`）でもホットパスが常に連続した L1 命令キャッシュラインに直線配置（fall-through）されるようにする。

## 現状

- [PR07](_completed/PR07-pgo.md) の調査で確認されているとおり、`src/runtime/math.ll` には 31 箇所の `!prof` がある一方、`src/*.rs` が生成するユーザー関数の IR には現在 `!prof`（`branch_weights`）が **0 件**である。
- `src/llvm/emitter_expr.rs`（552 行）の `guard` は単純な `br i1 %valid, label %success, label %failure` を出力している。
  - 単独の `unreachable` ブロック直結であれば LLVM の組み込み静推定もある程度働くが、`--trap-mode return` や Domain 捕捉（B10）、複数のガードが `SimplifyCFG` で `and`/`or` 合成・共有トラップパッド化された後、あるいは `@cold` なエラー処理関数へ抜ける `if` 分岐では、明示的な `branch_weights` がある方が MachineBlockPlacement でのコールドブロック退避（関数末尾配置）が一貫して強く効く。

## 仕様（案）

- **1. トラップガードへの重み付与**:
  - `FunctionEmitter::guard` が出力する `br i1 %valid, label %success, label %failure` に、共通の 1 つのメタデータノード `!prof !<id>`（`!{!"branch_weights", i32 1048576, i32 1}`、Clang の `__builtin_expect` 相当の比率 `2000 : 1` または `1048576 : 1`）を付与する。
  - メタデータ定義自体はモジュールあたり **1 行だけ**生成して全ガードで共有するため、IR サイズ増加はガード 1 箇所あたり `, !prof !N` の十数バイトのみに収まる。
- **2. `@cold` 関数呼び出し枝への伝播**:
  - [F18](../_features/F18-inline-and-cold-attributes.md) で `@cold` が付いた関数を直接呼ぶ片枝を持つ `if` / `match` についても、LLVM の Static Branch Probability Heuristics（`cold` 属性関数呼び出しを含むブロックの確率低下）が確実に効くこと（必要なら明示 `!prof` 付与）を確認する。
- **3. `--profile-use`（PGO）および `--backend fast` との共存（重要）**:
  - **PGO との整合**: `--profile-generate` / `--profile-use`（[PR07](_completed/PR07-pgo.md)）有効時に、ソース IR 上の静的 `!prof` が実測プロファイルの重み上書きやプロファイルハッシュ計算を妨げないかを必ず確認する！もし `-fprofile-generate` / `-fprofile-use` 時に静的 `!prof` が干渉する場合は、`Profile` 未使用ビルドでのみ付与する（または Clang 21 の挙動を確認して決定する）。
  - **`--backend fast` / `-O0` との整合**: `-O0` や `--backend fast` では不要なメタデータ解析を増やさないよう省略可能とする（あるいは `crates/tsuzuri-fast-backend` の IR パーサが末尾 `, !prof !N` を既存の `, !tbaa !N` と同様に無視することを確認する）。

## 設計

1. `src/llvm_facts.rs`（`DeferredOp` 対応を含む）に共通の `unlikely` 分岐重みメタデータスロットを 1 つ追加する。
2. `FunctionEmitter::guard`（または条件付き分岐ヘルパー）で重みを出力し、`llvm_dedup.rs`（PB15/PB30/PB32）の同一関数統合および `llvm_split.rs`（PB07）のユニット分割でメタデータ番号が正しく正規化・引き継がれることを確認する。
3. Clang 21 `-O3` の ARM64 / x86-64 出力で、ガード失敗パスが関数末尾にまとめられホットループ内に不要な無条件ジャンプが残らないことを確認する。

## テスト計画

- `tests/bounds_checks.rs`・`tests/pgo.mjs`・`tests/fast_backend_ops.rs`・`tests/codegen_units.mjs` で、メタデータ付与後の IR 決定性・PB15 重複統合・PB07 分割キャッシュ・PGO 計装／適用がすべて正常に動作することを検証する。
- `benchmarks/control`・`benchmarks/bounds_shapes` で変更前後の `-O3` 実行時間・`emit` 段時間を計測し、ビルド速度の退行がなく実行時間が同等以上であることを確認する。

## 受け入れ条件

- [ ] トラップガード分岐に決定的な `branch_weights` メタデータが付与され、モジュール内で単一メタデータ定義が共有される。
- [ ] PB07 分割ビルド・PB15/PB32 関数統合・`--backend fast`・`--profile-generate` / `--profile-use`（PR07）と 100% 互換である。
- [ ] native / WASM 全テストが通過し、IR 出力が決定的である。

## 対象外

- ユーザー向けの細粒度確率指定構文（`@branch_weight(0.99)` 等）の追加。
