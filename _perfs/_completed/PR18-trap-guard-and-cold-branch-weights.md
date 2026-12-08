# PR18: トラップガードおよびコールド異常系分岐への分岐重み（`!prof` `branch_weights`）付与

| 項目 | 内容 |
| --- | --- |
| ID | PR18 |
| 分類 | 実行速度（基本ブロック直線配置・命令キャッシュ効率・分岐予測ヒント） |
| 優先度 | P2（PGO なしの通常 `-O3` ビルドでも、残存する全境界検査・オーバーフロー検査・`@cold` 分岐でホット経路の直線配置を保証する） |
| 規模 | S |
| 依存 | [G04](../../_features/_completed/G04-trap-locations.md), ([PR07](PR07-pgo.md)), ([F18](../../_features/_completed/F18-inline-and-cold-attributes.md)) |
| 後続 | – |
| 関連 | [PB22](PB22-single-pass-ir-emission-without-post-scans.md) |
| 状態 | done（2026-12-08） |
| 起票 | 2026-12-07（`roc-deflate` を参考にした DEFLATE 実装の基本ブロック配置確認と `src/llvm/emitter_expr.rs` の `guard` 調査から起票） |
| 承認 | 不要（値・トラップ動作・PGO 優先度を一切変えない静的分岐確率メタデータの付与） |
| 改善する劣位 | `FunctionEmitter::guard` が出す条件分岐に `!prof` 重みが付いておらず、複数ガードの論理合成やブロック共通化の後でコールド側がフォールスルー配置されたりホット命令列が分断される場合がある |
| 主な影響ファイル | `src/llvm/emitter_expr.rs`, `src/llvm_facts.rs`, `src/llvm.rs`, `tests/param_facts.rs`, `docs/architecture/05-llvm-wasm-and-abi.md` |
| 計測対象 | `benchmarks/control`、`benchmarks/bounds_shapes`、および複数の安全検査・エラー脱出を含むパーサ／デコーダカーネルの `-O3` 実行時間と命令配置 |

## 目的

コンパイラが生成するトラップガード分岐（`TrapKind::BoundsCheck`・`DivisionByZero`・`Overflow`・`AssertionFailed` 等）および [F18](../../_features/_completed/F18-inline-and-cold-attributes.md) の `@cold` 関数呼び出しへ向かう分岐に対し、LLVM の `!prof !{!"branch_weights", ...}` メタデータを決定的に付与し、PGO を使わない通常のリリースビルド（`-O2` / `-O3`）でもホットパスが常に連続した L1 命令キャッシュラインに直線配置（fall-through）されるようにする。

## 現状

- [PR07](PR07-pgo.md) の調査で確認されているとおり、`src/runtime/math.ll` には 31 箇所の `!prof` がある一方、`src/*.rs` が生成するユーザー関数の IR には現在 `!prof`（`branch_weights`）が **0 件**である。
- `src/llvm/emitter_expr.rs`（552 行）の `guard` は単純な `br i1 %valid, label %success, label %failure` を出力している。
  - 単独の `unreachable` ブロック直結であれば LLVM の組み込み静推定もある程度働くが、`--trap-mode return` や Domain 捕捉（B10）、複数のガードが `SimplifyCFG` で `and`/`or` 合成・共有トラップパッド化された後、あるいは `@cold` なエラー処理関数へ抜ける `if` 分岐では、明示的な `branch_weights` がある方が MachineBlockPlacement でのコールドブロック退避（関数末尾配置）が一貫して強く効く。

## 仕様（案）

- **1. トラップガードへの重み付与**:
  - `FunctionEmitter::guard` が出力する `br i1 %valid, label %success, label %failure` に、共通の 1 つのメタデータノード `!prof !<id>`（`!{!"branch_weights", i32 1048575, i32 1}`、LLVM の `unreachable` 分岐重み比率 `1048575 : 1`・分母 `2^20`）を付与する。
  - メタデータ定義自体はモジュールあたり **1 行だけ**生成して全ガードで共有するため、IR サイズ増加はガード 1 箇所あたり `, !prof !N` の十数バイトのみに収まる。
- **2. `@cold` 関数呼び出し枝への伝播**:
  - [F18](../../_features/_completed/F18-inline-and-cold-attributes.md)（未着手 `todo`）が将来導入された際に `@cold` 関数呼び出し側の枝へも LLVM 静推定／分岐重みが適用できるよう、共通の `branch_weights` スロット基盤を整備する。本チケットでは現行のトラップガードおよび組み込みアサーション分岐を対象とする。
- **3. `--profile-use`（PGO）および `--backend fast` との共存（重要）**:
  - **PGO との整合**: `--profile-generate` / `--profile-use`（[PR07](PR07-pgo.md)）有効時に、ソース IR 上の静的 `!prof` が実測プロファイルの重み上書きやプロファイルハッシュ計算を妨げないかを必ず確認する。
  - **`--backend fast` / `-O0` との整合**: `crates/tsuzuri-fast-backend` の IR パーサが末尾 `, !prof !N` を既存の `, !tbaa !N` と同様に無視することを確認する。

## 設計

1. `src/llvm_facts.rs`（`Metadata::trap_branch_weights`・`concrete_trap_branch_weights`）および `src/llvm.rs`（`DeferredOp::TrapBranchWeights`・`DeferredGlobals::local_trap_branch_weights`・`Globals::trap_branch_weights`・`emit_typed_builtin` の `definitions`/`next_metadata`/`facts` 引き継ぎ）に共通のトラップ分岐重みメタデータスロットを 1 つ追加する。
2. `FunctionEmitter::guard`（`src/llvm/emitter_expr.rs`）および `Builtin::Assert`／`ContractRequires`／`ContractEnsures`・`Builtin::ArenaNextId`（`src/llvm.rs`）の分岐命令に `, !prof !{id}` を付与する。`llvm_dedup.rs`（PB15/PB30/PB32）の同一関数統合および `llvm_split.rs`（PB07）のユニット分割でメタデータ番号が正しく正規化・引き継がれることを確認する。
3. Clang 21 `-O3` の ARM64 / x86-64 / wasm32 出力および LLVM 21 `opt -passes='print<branch-prob>,print<block-freq>'` で、ガード失敗パスが関数末尾に配置されホットループが直線配置を維持することを確認する。

## テスト計画

- `tests/param_facts.rs`・`tests/pgo.mjs`・`tests/fast_backend.rs`・`tests/fast_backend_ops.rs`・`tests/codegen_units.mjs` で、メタデータ付与後の IR 決定性・並列 emit（`DeferredOp`）・PB15 重複統合・PB07 分割キャッシュ・`--trap-mode return`・`-g` デバッグ情報・`--backend fast`・PGO 計装／適用がすべて正常に動作することを検証する。
- `benchmarks/control`・`benchmarks/bounds_shapes` および複数ガードを含むデコーダカーネルで変更前後の `-O3` 実行時間・`emit` 段時間を計測し、ビルド速度の退行がなく実行時間が同等以上であることを確認する。

## 受け入れ条件

- [x] トラップガード分岐に決定的な `branch_weights` メタデータが付与され、モジュール内で単一メタデータ定義が共有される。
- [x] PB07 分割ビルド・PB15/PB32 関数統合・`--backend fast`・`--profile-generate` / `--profile-use`（PR07）と 100% 互換である。
- [x] native / WASM 全テストが通過し、IR 出力が決定的である。

## 実装結果・検証・計測

- **重み選定の根拠（LLVM 21 `opt` 検証）**:
  - `!{!"branch_weights", i32 1048575, i32 1}`（`src/llvm_preempt.rs` と同一比率・分母 `2^20`）を採用した。LLVM 21 `opt -passes='print<branch-prob>,print<block-freq>'` により、`2000 : 1` では 2 ガードを含むループの BFI 推定頻度が `31.998 -> 31.039` に希釈される一方、`1048575 : 1` は LLVM の `unreachable` 既定確率（`0x7ffff800 / 0x80000000`、`31.998`）と厳密一致しつつ、`--trap-mode return` や失敗ドメイン（B10）等 `unreachable` で終端しない失敗ブロックでも同一のコールド確率（`0x00000800 / 0x80000000`）を保持することを確認した。
  - LLVM 21 固有の `!"expected"` フィールドは含めず、LLVM 17〜22+ の全バージョンで受理される形式とし、LLVM 21 `-fprofile-generate`／`-fprofile-use` において CFG ハッシュ（`0x0209aa3e3852da94`）および計測カウンタが完全一致し、実測プロファイル重みで上書きされることを確認した。
- **検証結果（Apple Silicon macOS / Homebrew LLVM 21）**:
  - `cargo fmt --all -- --check`: PASS
  - `cargo clippy --workspace --all-targets -- -D warnings`（通常および `--features fast-backend`）: PASS
  - `cargo nextest run --locked --lib -E 'test(llvm::)'`: 152/152 PASS
  - `cargo nextest run --locked --test suite_ownership param_facts`（通常および `--features fast-backend`）: 18/18 PASS（Native/WASM `-O0`/`-O3`・`--backend fast`・PB07 分割・PB15 重複統合・`--trap-mode return`・`-g`・72 関数並列 emit の単一ノード共有を含む）
  - `cargo nextest run --locked --features fast-backend --test fast_backend`: 17/17 PASS
  - `cargo nextest run --locked --features fast-backend --test fast_backend_ops`: 3/3 PASS
  - `node tests/pgo.mjs target/debug/tsuzuri`: 18 sections passed, 0 skipped, 0 failed
  - `node tests/codegen_units.mjs target/debug/tsuzuri`（`llvm-dwarfdump`・`llvm-objcopy` 有効）: 32 cases passed
- **計測・逆アセンブリ確認（ARM64 Clang 21 `-O3`）**:
  - `benchmarks/bounds_shapes`（200 calls × 1M 要素、スロット内交互計測）:
    - `sum_all`: `22.425 ms -> 22.241 ms`
    - `sum_first`: `22.392 ms -> 21.818 ms`
    - `sum_checked`: `22.531 ms -> 22.259 ms`
    - `sum_while`: `22.351 ms -> 22.012 ms`
  - 複数境界検査＋除算ガードを含む `decode_step` カーネル（200 calls × 50,000 反復、スロット内交互計測）: `54.693 / 53.783 ms -> 54.071 / 53.300 ms`。逆アセンブリで全ガード失敗パスが関数末尾の `brk #0x1` に集約され、ホットループ（`0x60..0xc8`）が直線配置されることを確認。13 箇所の全ガードが単一の `!621 = !{!"branch_weights", i32 1048575, i32 1}` を共有。
  - `benchmarks/control` `--emit llvm -O3 --no-cache`（10 回計測）: emit 中央値 `102.39 ms -> 94.57 ms`（退行なし）、IR サイズ `121,823 B -> 121,943 B`（`+120 B` / `+0.10%`、6 箇所の `, !prof !623` と 1 行の共有メタデータ定義のみ）。

## 対象外

- ユーザー向けの細粒度確率指定構文（`@branch_weight(0.99)` 等）の追加。
