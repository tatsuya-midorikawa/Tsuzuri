# PB56: 単発 CLI `tsuzuri check` のディスク永続ルート増分検査（関数本体編集）とルート KG 再利用

| 項目 | 内容 |
| --- | --- |
| ID | PB56 |
| 分類 | 性能（開発速度・1 モジュール編集時 `check` の $O(\text{変更モジュール})$ 化） |
| 優先度 | P1（デーモンなしの単発 CLI `tsuzuri check` でも 1 モジュール関数本体編集を $O(\text{編集モジュール})$ へ縮小し、20 モジュール Blood 38.3 ms を下回るとともに 200〜1,000 モジュールへスケールさせる） |
| 規模 | L |
| 依存 | [PB55](PB55-pre-analysis-warm-check-short-circuit.md), [GD18](../_features/_completed/GD18-resident-body-edit-panics-or-misses-e1013.md), [GD19](../_features/_completed/GD19-resident-knowledge-graph-loses-tests.md), ([GC82](../_features/_completed/GC82-affected-tests-ignore-const-type-manifest-changes.md)) |
| 後続 | [PW29](PW29-wave29-blood-benchmark-performance-and-incremental-check.md) |
| 関連 | [PB11](_completed/PB11-resident-incremental-frontend.md)・[PB20](_completed/PB20-dependency-package-analysis-and-object-cache.md)・[PB35](_completed/PB35-kg-incremental-publish-and-packed-briefs.md)・[PB40](_completed/PB40-lsp-code-action-direct-fix-all-and-resident-reuse.md)・[G17](../_features/_completed/G17-incremental-compilation.md) |
| 親 | [PW29](PW29-wave29-blood-benchmark-performance-and-incremental-check.md) |
| 状態 | todo |
| 起票 | 2026-12-25（Blood `v0.0.22` 横断ベンチマーク比較・`build20` 20 モジュール計測・HEAD `15d56e32` / `2026.12.22+stable.1` / Apple M1 Max から起票） |
| 承認 | 不要（診断・終了コード・KG 出力を完全解析と 1 バイト一致させるフロントエンドキャッシュ拡張） |
| 主な影響ファイル | `src/check_incremental.rs`, `src/frontend_cache.rs`, `src/lib.rs`, `src/ownership.rs`, `src/polymorph/specializer.rs`, `src/kg/build.rs`, `tests/incremental_check.rs` |

## 目的

Tsuzuri のクリーンフロントエンドは Blood より **4.4 倍高速**（`build20` 78.1 ms vs 341.9 ms）だが、非デーモン CLI の 1 モジュール関数本体編集 `tsuzuri check` はルート全体を再検査している。メモリ常駐専用の [PB11](_completed/PB11-resident-incremental-frontend.md) 増分検査基盤をディスク永続化・スライス分離し、さらに既定 KG 有効時のルートモジュール再生成も局所化することで、Blood のコンテンツアドレス増分 `check` を上回る応答速度を単発 CLI でも実現する。

## 現状

`build20`（20 モジュール・400 関数 DAG、Apple M1 Max、非デーモン CLI）:

| 項目 | Tsuzuri | Blood `0.0.22` |
| --- | ---: | ---: |
| クリーン `check` | **78.1 ms / 47.2 MiB** | 341.9 ms / 115.4 MiB |
| 1 モジュール本体編集 `check` | ~78 ms / ~47 MiB（200〜1,000 モジュールでは線形増） | **38.3 ms / 32.9 MiB** |

未対応の理由:

1. `FrontendDelta`（`m-<selected_hash>.json`）は `src/lib.rs:1022, 1141, 1666` で即座に破棄されており、未型付け AST パック（`.tzp`）以降にルートプロジェクトの検査結果は保存されない。
2. [PB11](_completed/PB11-resident-incremental-frontend.md) の `ResidentSnapshot`（`src/resident.rs:149`）は常駐メモリ専用であり、`tsuzuri serve` なしでは動かない。
3. 既定の KG 有効 `check`（`src/kg/build.rs:394-400, 490`）の `compute_reusable_briefs` は `module.origin.starts_with("dependency:")` のみ再利用し、全ルートモジュールの brief カード・行・事実を毎回再生成する。

## 健全性要件（必須前提）

- **[GD18](../_features/_completed/GD18-resident-body-edit-panics-or-misses-e1013.md) の解消が必須**:
  - Part A: `reinstantiate_monomorphic`（`src/polymorph/specializer.rs:792`）の `lineage` 空初期化パニックを直す。
  - Part B: `ownership::is_fact_neutral_pair`（`src/ownership.rs:365-417`）に `CallFacts::drop_environments`（`src/ownership/call_facts.rs:2603`）の不変検査を組み込み、モジュール A の本体編集がモジュール B の `Drop` 環境捕捉に及ぼす影響を形式的に健全化する。
- **[GD19](../_features/_completed/GD19-resident-knowledge-graph-loses-tests.md) の解消が必須**:
  - `fill_capture_from_snapshot`（`src/check_incremental.rs:857-897`）が `tests` / `benches` を落とさないようにする。
- `const`・`const def`・ジェネリック関数本体（`ownership::infer_copy_all` 経由で `'a: Copy` が他モジュールへ漏れうる）・インスタンスメソッド・契約・効果属性宣言が変わった場合は完全解析へフォールバックする。

## 進め方

1. **ヘッダ／本体スライス分離のディスク永続スナップショット（`<cache>/frontend/`）**:
   - コンパクトなヘッダ（宣言・`Names`・`Classes`・`Scheme`・`CheckedRecord`/`CheckedUnion`・`SavedConstants`・`CallFacts`（`drop_environments` 含む）・`call_targets`・`SavedSpecializer` 鍵とジェネリックテンプレート・関数単位の `pure` / `pinned` / `domain` / 契約 / `@cpu` / 警告要約）を保存し、未編集関数の `TypedExpr` 本体を読み直さずに要約検査を済ませる。
   - 各モジュールの本体スライス（`encoded_eq` と `is_fact_neutral_pair` 用）を分離保存し、[PB40](_completed/PB40-lsp-code-action-direct-fix-all-and-resident-reuse.md) の `user_text_hashes` 方式で変更ファイルのみパース・ロードする。
2. **単発 CLI からの増分本体編集パス**:
   - `Mode::Interface` と `module_body_only_eligible` が不変かつ単相関数本体のみ変更されたとき、`check_body` → 増分 `specialize` → `closures::lower` → `is_fact_neutral_pair`（`drop_environments` 含む）→ `ownership::check_subset_with_facts` → グラフ／要約検査のみを実行し、不変条件が崩れた場合は完全解析へフォールバックする。
3. **ルートモジュール単位の KG 再利用（`src/kg/build.rs`）**:
   - ノード署名・事実・接続辺が不変な未変更ルートモジュールの検証済み行・事実・L1/L2 brief カードを `target/tz/kg/` から再利用する（[GC82](../_features/_completed/GC82-affected-tests-ignore-const-type-manifest-changes.md) の `manifest.json` ハッシュと整合させる）。

## 受け入れ条件

- [ ] `build20` の 1 モジュール関数本体編集 `tsuzuri check`（非デーモン CLI）が 35 ms 未満（Blood `38.3 ms` 未満）になり、200 / 1,000 モジュールで完全解析比大幅短縮を確認する。
- [ ] `GD18` の `lineage` パニックおよび他モジュール `E1013` 見逃しが再現しないこと、`GD19` の `tests.jsonl` が保たれることを `tests/incremental_check.rs`（新規）で検証する。
- [ ] `const` / `const def` / ジェネリック本体 / シグネチャ / インスタンス変更時の完全解析フォールバック結果、診断、終了コード、KG 出力が完全解析と 1 バイト一致する。
