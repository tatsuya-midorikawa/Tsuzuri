# PB32: PB30 の後に残る、同一生成関数の統合のパスの時間（`emit` 段の 3% の目標）

| 項目 | 内容 |
| --- | --- |
| ID | PB32 |
| 分類 | ビルド速度（`-O1` 以上の単一モジュールのビルドの `emit` 段） |
| 優先度 | P3 |
| 規模 | M |
| 依存 | [PB30](_completed/PB30-dedup-without-reparsing-the-ir.md), [PB28](PB28-dependency-body-skipping-in-builds.md)（PB28 が `src/llvm.rs`・`src/llvm_split.rs` を変えるので、その後に着手する） |
| 後続 | – |
| 関連 | [PB15](_completed/PB15-deduplicate-identical-generated-functions.md), [PB22](_completed/PB22-single-pass-ir-emission-without-post-scans.md) |
| 状態 | todo |
| 起票 | 2026-12-06（PB30 の完了時に、届かなかった目標を分けた。PB30 の D4、委任で決定） |
| 承認 | 不要（出力の IR を 1 byte も変えない内部最適化） |
| 改善する劣位 | PB30 の後も、同一の生成関数がないプログラムで統合のパスが `emit` 段の 6% 程度を使う。「重複なし 200 モジュール」の `build -O3 --no-cache --no-kg` で、パスは 2.33 ms、`emit` 段は 37.0 ms（6.3%。load average 約 11、12 回の中央値）で、PB15 からの目標「3% 以下」に届かない |
| 主な影響ファイル | `src/llvm_dedup.rs`, `src/llvm_split.rs`, `src/llvm.rs`, `tests/polymorphism.rs`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | PB30 と同じ。「重複なし 200 モジュール」と PX03 の合成 200・1,000 モジュールの `build -O3 --no-cache --no-kg` の `emit` 段と、パスの時間 |

## 現状（PB30 の完了時に確認）

- PB30 は案 B を採った。候補は関数だけから選び、関数は `define ` の行で分けた断片ごとに作業スレッドで読み、ほかの実体は 3 段の鍵を共有する候補が残ったときだけ記録した位置から読む（[PB30 の D1〜D3](_completed/PB30-dedup-without-reparsing-the-ir.md#決定事項)）。
- PB30 の 1 スレッドの内訳（LTO なしの release）は、関数の読み取りと 1 段目の鍵が 4.1 ms、2 段目の鍵が 2.1 ms、3 段目が 1.3 ms で、10 スレッドでは計 2.8 ms だった。残る時間は、IR のテキストの関数の範囲を求める走査と、鍵の計算である。
- 同一の組があるプログラムでは、実体の終わりを、関数の読み取りのときと実体を読み直すときの 2 回求める（合成 1,000 モジュールの IR で約 5 ms、1 スレッドのとき）。除くには `llvm_split::parse_entities_into` を実体ごとの関数に分ける必要がある。
- PB30 が採らなかった案 A（`emit_program` の後処理を関数単位の書き換えに寄せ、emitter が後処理の後の関数・大域変数・定数の範囲を渡す）は、走査そのものをなくせる。PB30 では、PB28 が同じ `src/llvm.rs` を変える最中だったので採らなかった。

## 仕様（案）

- PB28 が `main` に入った後に、次を出力を変えないことを条件に比べる。
  - A: PB30 の案 A。`limit_worker_inlining` の後に同一になる組を取りこぼさないことを、[PB30](_completed/PB30-dedup-without-reparsing-the-ir.md) の「現状」の条件で確かめる。
  - C: `parse_entities_into` を実体ごとの関数に分け、関数の読み取りが求めた実体の終わりを、実体を読み直すときに使う。
- 出力の IR は PB30 の後と 1 byte も変えない。PB30 と同じく、`examples/`・`tests/fixtures/`・`benchmarks/` の全プロジェクトの `--emit llvm` の出力と、Clang に渡す IR（`TSUZURI_CLANG` に置いた記録用の wrapper で写す）を前後で比べる。
- 計測は、2 つのコンパイラを交互に走らせ、load average を記録する。PB30 の計測の 1 つは load average 102〜161 の下で、作業スレッドに分けた段がコアを待つ時間を含んでいた。

## 受け入れ条件

- [ ] 「重複なし 200 モジュール」の `-O3` で、パスの時間が `emit` 段の 3% 以下。
- [ ] 全構成の IR が前後で同一。
- [ ] T1・T2 が通る。

## 対象外

- 統合の判定そのものの変更（PB15 の範囲）。
