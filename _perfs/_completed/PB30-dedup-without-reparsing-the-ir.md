# PB30: PB15 の同一生成関数の統合が IR のテキストを解析し直す時間の削減

| 項目 | 内容 |
| --- | --- |
| ID | PB30 |
| 分類 | ビルド速度（`-O1` 以上の単一モジュールのビルドの `emit` 段） |
| 優先度 | P3 |
| 規模 | M |
| 依存 | [PB15](PB15-deduplicate-identical-generated-functions.md), [PB22](PB22-single-pass-ir-emission-without-post-scans.md) |
| 後続 | [PB32](../PB32-dedup-pass-share-after-pb28.md)（届かなかった 3% の目標。PB28 の後に案 A などを比べる） |
| 関連 | [PB07](PB07-incremental-codegen.md), [PB10](PB10-parallel-llvm-emit-and-direct-units.md) |
| 状態 | done（2026-12-06。案 B（D1）に、関数の走査を作業スレッドに分ける形（D2）を足した。出力の IR は 247 プロジェクト × 10 構成で同一。重複なし 200 モジュールのパスは 5.98 → 3.64 ms（`emit` 段の 11.2% → 6.6%、load average 102〜161 の共有機）、load average 約 11 の再計測で 5.47 → 2.33 ms（13.4% → 6.3%）で、3% の目標には届いていない。目標は PB32 に分けた（D4） |
| 起票 | 2026-12-05（PB22 の実装中に範囲を分けた。PB22 のチケットの 2026-12-03 の追記は、この解析を PB22 の出力時の統合の対象に含めていたが、下の「現状」の理由で PB22 では扱わなかった） |
| 承認 | 不要（出力の IR を 1 byte も変えない内部最適化） |
| 改善する劣位 | `llvm::deduplicate_generated_functions` は、emit の後の IR のテキストを `llvm_split::parse` で解析し直してから候補を絞る。同一の生成関数がないプログラムでも解析は毎回走る。PB15 の計測では、7.6 MB の IR でパスが 15.2 ms（`emit` 段の 4.2〜4.6%）、うち解析が 9〜11 ms、合成 1,000 モジュールの `-O3` では 175 ms（`emit` 段の 3.4%）だった |
| 主な影響ファイル | `src/llvm_dedup.rs`, `tests/polymorphism.rs`, `docs/architecture.md`, `docs/benchmarks.md`（起票時の候補の `src/llvm_split.rs`・`src/llvm.rs`・`src/driver.rs` は変えなかった） |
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

- [ ] 「重複なし 200 モジュール」の `-O3` で、パスの時間が `emit` 段の 3% 以下（PB15 の目標）。**未達**: 5.98 → 3.64 ms、`emit` 段の 11.2% → 6.6%。load average 約 11 の再計測で 5.47 → 2.33 ms、13.4% → 6.3%（「実装と検証」）。目標は [PB32](../PB32-dedup-pass-share-after-pb28.md) に分けた（D4）。
- [x] 全構成の IR が前後で同一。
- [x] T1・T2 が通る。

## 対象外

- 統合の判定そのものの変更（PB15 の範囲）。

## 決定事項

| ID | 決定 | 理由（採らない案を含む） | 状態 |
| --- | --- | --- | --- |
| D1 | 案 B を採る。統合の候補は関数だけから選び、関数の範囲・名前・1 段目の鍵（通し番号を除いた名前）だけを読む。ほかの実体（定数・宣言・型・属性グループ・メタデータ）は位置だけを記録し、3 段の鍵を共有する候補が残ったときに、記録した位置から読んで `parse` と同じ `Parsed` を作る（名前の表に入る順だけが違い、1 つの名前を 2 度定義するテキスト（LLVM が拒む）でなければ結果に現れない） | 案 A は、`emit_program` の後処理（`reuse_pure_calls`・`limit_worker_inlining`・`unique_declarations`・`with_vector_alignment`・probe）を関数単位の書き換えに作り直し、emitter が後処理の後の位置を渡す形で、`src/llvm.rs` の広い範囲を変える（PB28 の作業と同じファイル）。案 B は後処理の後のテキストをそのまま読むので、`limit_worker_inlining` の後に同一になる組を取りこぼすおそれがない。着手前の計測（「重複なし 200 モジュール」、1 スレッド、release）では、`parse` の 3.7 ms のうち関数の範囲を求める走査が 2.3〜2.5 ms、関数以外の実体の解析と名前の表が残りだった | 委任で決定（2026-12-06） |
| D2 | 関数の走査は、テキストを `define ` で始まる行の位置で断片（256 KiB 以上）に分け、ビルドの作業スレッドが断片ごとに行う。断片の境目の行がほかの実体の一部なら、その実体が断片の終わりで閉じないので読み取りが失敗し、テキストを 1 つの断片として読み直す | 1 スレッドの走査が、B の後に残る逐次の処理の大半だった（同上）。境目が関数の始まりなら、各断片の読み取りは、テキストを先頭から読んだときの同じ範囲の読み取りと同じ計算をするので、すべての断片が読めれば結果は 1 つで読んだときと同じになる。境目を実体の途中に置いた断片は、その実体の終わり（本体の行頭の `}`、括弧が閉じる行）を見つけられずに失敗する。採らない案: 境目の行を `define ` の検索だけで信じる（複数行の実体の途中の行を関数と取り違えたとき出力が変わる） | 委任で決定（2026-12-06） |
| D3 | 1 段目の鍵は、断片を読む作業スレッドが関数ごとに求める。`in_order` の chunk は、作業スレッドごとに 4 つ程度の大きさ（32 以上）にする | 鍵の段ごとに作業スレッドを起動し、32 項目ごとに結果を lock で渡していたので、1 項目が 1 µs に満たない段では起動と受け渡しの時間が計算の時間に近かった。段を 1 つ減らし、受け渡しの回数を減らす。結果は項目の順に集めるので、出力は変わらない | 委任で決定（2026-12-06） |
| D4 | 3% の目標に届かないまま、このチケットを done にし、目標は後続の [PB32](../PB32-dedup-pass-share-after-pb28.md) に分ける。PB32 は PB28 が `main` に入った後に、案 A（emitter が後処理の後の範囲を渡す）と、`parse_entities_into` を実体ごとの関数に分ける案を比べる | パスの時間は負荷の低い再計測でも 57% 減り（5.47 → 2.33 ms）、出力の IR は 1 byte も変わらない。残りを縮める 2 つの案は、どちらも PB28 が変えている `src/llvm.rs`・`src/llvm_split.rs` を大きく変える。PB15 も 3% の目標に届かないまま done にし、残りを PB30 に分けた（同じ扱い）。負荷の高い計測の誤差ではないことは、load average 約 11 の再計測（割合 6.3%）で確かめた | 委任で決定（2026-12-06） |

## 実装と検証（2026-12-06）

### 実装した範囲

- `src/llvm_dedup.rs`: `functions`・`functions_in`・`piece_functions` が、関数の範囲・名前と、ほかの実体の位置を `parse_entities_into` と同じ規則で求める。テキストは `define ` で始まる行の位置で、作業スレッドの数まで（256 KiB 以上ずつ）の断片に分け、断片ごとに関数と 1 段目の鍵（`name_key`）を求める（D2・D3）。断片の 1 つが失敗すれば、テキストを 1 つの断片として読み直す。3 段の鍵を共有する候補が残ったときだけ、`complete` が記録した位置の実体を `parse_entities_into` で読み、`finalize_parsed` で `parse` と同じ `Parsed` にする。`in_order` の chunk は作業スレッドごとに 4 つ程度（32 以上）にした（D3）。
- `src/llvm_split.rs`・`src/llvm.rs`・`src/driver.rs` は変えていない（PB28 が同じファイルを変える）。統合の判定（PB15 の範囲）も変えていない。
- テスト: `src/llvm_dedup.rs` の単体テスト 3 件（断片の数 1〜96 で、関数・名前の表・実体と `parse` の結果が一致すること、実体（複数行の定数、本体の行が `define ` で始まる関数）の途中で終わる断片が読めないこと、記録した位置の定数・メタデータを読んで統合すること）、`tests/polymorphism.rs` の 2 件（名前ごとに候補が 1 つのラムダとアダプタはそのまま、40 モジュールの長い IR を断片に分けて読んでも、40 個の同一のラムダが 1 つになり、ほかの 760 個は残ること。期待値はプログラムの作りから数えた）。

### 受け入れ条件の結果

| 条件 | 結果 |
| --- | --- |
| 「重複なし 200 モジュール」の `-O3` で、パスが `emit` 段の 3% 以下 | **未達**。パスは 5.98 → 3.64 ms（中央値、9 回ずつ交互）、`emit` 段の 11.2% → 6.6%。負荷が下がった後の再計測（同じ 2 つのコンパイラ、12 回ずつ交互、load average 10.6〜11.5）では 5.47 → 2.33 ms、`emit` 段 40.7 → 37.0 ms、13.4% → 6.3% で、やはり届かない（D4。目標は PB32 に分けた）。計測した共有機の load average は 102〜161 で、作業スレッドに分けた段がコアを待つ時間を含む。静かな機械では測れていない。生成器はリポジトリにないので PB15 の記述どおりに作り直した（IR 3.8 MB。PB15 は 7.6 MB）。macOS の `emit` 段は 54 ms で、PB15 の Windows の `emit` 段（330〜364 ms。Windows の ABI の変換を含む）より短いので、割合は PB15 の値と直接比べられない |
| 全構成の IR が前後で同一 | 達成。247 プロジェクト × 10 構成の `--emit llvm` の出力と Clang に渡す IR の 2,058 ファイル、断片が複数になる 3 つの合成プロジェクトの `-O3`・`-Os` |
| T1・T2 が通る | 下の「実行した検証」 |

### 計測

[docs/benchmarks.md](../../docs/benchmarks.md#同一生成関数の統合の関数だけの読み取りpb302026-12-06) に表と条件を書いた。合成 200・1,000 モジュール（同一の組があり、記録した位置から実体を読み直す）は、前後の差が揺れの範囲だった（27.6 → 25.9 ms、127.2 → 124.9 ms）。1 スレッドでは、実体の終わりを 2 回求める分（合成 1,000 モジュールの IR で約 5 ms）遅くなる。これを除くには `parse_entities_into` を実体ごとの関数に分ける必要があり、PB28 と同じ `src/llvm_split.rs` を大きく変えるので行わなかった。

### 実行した検証

macOS 27.2.1（Apple M1 Max）、Apple Clang 21.0.0。基準は `main` の最新の `ci.yml`（`e143fba5`、成功）。

- `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`: 差分・警告 0 件。
- `cargo nextest run --locked --lib dedup`: 10 件（統合の単体テスト 9 件。うち PB30 の 3 件）。`cargo nextest run --locked --test suite_types polymorphism::`: 44 件（PB30 の 2 件を含む）。
- `node tests/codegen_units.mjs target/debug/tsuzuri`: 32 件（DWARF の検査は `llvm-dwarfdump` がないので skip）。
- 出力の同一性: 上の「受け入れ条件の結果」。比べたコンパイラは計測と同じ 2 つ。

### 更新した文書と変更ファイル

- コンパイラ: `src/llvm_dedup.rs`
- テスト: `src/llvm_dedup.rs` の単体テスト、`tests/polymorphism.rs`
- 文書: `docs/architecture.md`・`docs/architecture/02-build-cache-and-platform.md`（「単一モジュールでの同一生成関数の統合（PB15）」の鍵の段落とテストの段落）、`docs/benchmarks.md`（PB30 の節と、PB15 の節からの参照）、`_perfs/README.md`
- `docs/language.md`・`Tsuzuri-Reference`: 更新なし。利用者に見える動作（IR・フラグ・診断・言語の意味）は変わらない
