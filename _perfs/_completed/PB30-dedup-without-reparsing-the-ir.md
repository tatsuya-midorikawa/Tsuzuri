# PB30: PB15 の同一生成関数の統合が IR のテキストを解析し直す時間の削減

| 項目 | 内容 |
| --- | --- |
| ID | PB30 |
| 分類 | ビルド速度（`-O1` 以上の単一モジュールのビルドの `emit` 段） |
| 優先度 | P3 |
| 規模 | M |
| 依存 | [PB15](_completed/PB15-deduplicate-identical-generated-functions.md), [PB22](_completed/PB22-single-pass-ir-emission-without-post-scans.md) |
| 後続 | – |
| 関連 | [PB07](_completed/PB07-incremental-codegen.md), [PB10](_completed/PB10-parallel-llvm-emit-and-direct-units.md) |
| 状態 | todo |
| 起票 | 2026-12-05（PB22 の実装中に範囲を分けた。PB22 のチケットの 2026-12-03 の追記は、この解析を PB22 の出力時の統合の対象に含めていたが、下の「現状」の理由で PB22 では扱わなかった） |
| 承認 | 不要（出力の IR を 1 byte も変えない内部最適化） |
| 改善する劣位 | `llvm::deduplicate_generated_functions` は、emit の後の IR のテキストを `llvm_split::parse` で解析し直してから候補を絞る。同一の生成関数がないプログラムでも解析は毎回走る。PB15 の計測では、7.6 MB の IR でパスが 15.2 ms（`emit` 段の 4.2〜4.6%）、うち解析が 9〜11 ms、合成 1,000 モジュールの `-O3` では 175 ms（`emit` 段の 3.4%）だった |
| 主な影響ファイル | `src/llvm_dedup.rs`, `src/llvm_split.rs`, `src/llvm.rs`, `src/driver.rs`, `tests/polymorphism.rs`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | 合成 1,000 モジュール（PX03）と PB15 の「重複なし 200 モジュール」の `build -O3 --no-cache` の `emit` 段と、パスの時間 |

## 現状（PB22 の実装時に確認。`main` の `385b46f5`）

- 統合は `build_complete` が emit の直後に呼ぶ。入力のテキストは、emitter が関数を書いた後に `emit_program` の後処理（`facts::reuse_pure_calls`、`limit_worker_inlining`、`unique_declarations`、`with_vector_alignment`、tzroutine を起動するプログラムの probe）を通ったもので、関数の本文と位置は emitter が書いたときと違う。
- `limit_worker_inlining` は、参照の数を数えてから worker の `alwaysinline` を外す。emitter が書いた時点では異なる 2 つの本文が、この後処理の後に同一になりうるので、emitter が書いた本文から候補を絞ると、統合する組を取りこぼして出力が変わる。
- `Parsed` は関数の範囲だけでなく、大域変数・定数・属性グループ・メタデータの節を持ち、`Builder::hash_text` の正規化（番地の意味を持たない定数は内容に、属性グループとメタデータは内容に置き換える）がそれを読む。PB22 の追記にある「関数ごとの名前・リンケージ・本文の範囲」だけでは足りない。

## 仕様（案）

- 次の 2 案を、出力を変えないことを条件に比べる。
  - A: `emit_program` の後処理を関数単位の書き換えに寄せ、emitter が関数・大域変数・定数の範囲を後処理の後の位置で渡す（`Parsed` を作る材料を出力時に揃える）。
  - B: `parse` のうち、統合に要らない部分（候補になりえない関数の本文の走査、候補が 1 つしかない名前の鍵の計算）を省く。
- 出力の IR は PB15 の後と 1 byte も変えない。PB22 と同じく、`examples/`・`tests/fixtures/`・`benchmarks/` の全プロジェクトの `--emit llvm` の出力と、Clang に渡す IR（`TSUZURI_CLANG` に置いた記録用の wrapper で写す）を前後で比べる。

## 受け入れ条件

- [ ] 「重複なし 200 モジュール」の `-O3` で、パスの時間が `emit` 段の 3% 以下（PB15 の目標）。
- [ ] 全構成の IR が前後で同一。
- [ ] T1・T2 が通る。

## 対象外

- 統合の判定そのものの変更（PB15 の範囲）。
