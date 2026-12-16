# PR59: 線形所有値による純粋関数型スクラッチ／エポック状態再利用パターンと `tsuzuri_fp` への適用

| 項目 | 内容 |
| --- | --- |
| ID | PR59 |
| 分類 | 実行速度（API・標準ライブラリ改善 / Wave 4 子チケット） |
| 優先度 | P1（`dijkstra` `bidir` の 146 KB × 128 回＝66.3 MB 確保や `regex` クエリごとの再確保を、純粋関数型 `ref mut` ゼロのまま根本解消する） |
| 規模 | M |
| 依存 | [PW03](PW03-wave3-conditional-measures-after-remeasurement.md), ([PR57](../PR57-large-owned-value-internal-abi-and-sret-reuse.md)), ([PR58](PR58-priority-queue-owned-pop-hole-sift-and-tournament.md)) |
| 後続 | [PW04](../PW04-wave4-idiomatic-functional-performance-parity.md) |
| 関連 | [PM28](../PM28-recursive-union-niche-and-padding-tag-packing.md), [PR60](../PR60-functional-bulk-bytes-and-scanner-stdlib-combinators.md) |
| 親 | [PW04](../PW04-wave4-idiomatic-functional-performance-parity.md) |
| 状態 | done |
| 起票 | 2026-12-16（`benchmarks/algorithm` `tsuzuri_fp` の OS `malloc` トレースおよび純粋関数型アルゴリズム設計分析に基づく起票。HEAD `8bd761ec`） |
| 承認 | 不要（純粋関数型の所有値スレッディングによる容量再利用と標準 `Vec` 補助 API の純追加であり、既存 API・意味論・ABI を壊さない。判断を D1〜D4 に記録する） |
| 改善する劣位 | 関数型スタイルでは「クエリごとに新しい `Vec`・`PriorityQueue`・`DfaCache` を作って捨てる」実装になりやすく、命令型が持つ `Scratch` 構造体＋エポックカウンタ（O(1) クリア・0 再確保）に対してメモリ確保・ゼロ初期化コストがそのまま乗る。実際 `dijkstra/tsuzuri_fp` の `bidir`（64 クエリ）では、毎クエリ `Vec<Visit>`（9,131 × 16 B = 146,096 B）を双方向 2 本＝計 **128 回 `malloc`（総確保 66.3 MB vs 命令型 11.9 MB）** している。Tsuzuri には線形所有値があるため、`ref mut` を一切使わず **`own Scratch -> (Result * Scratch)`** で容量を温存再利用でき、かつ `PR57` により受け渡しコストもゼロになるが、それを簡潔に書くための所有値リセット／再充填ヘルパ（例: `Vec.fill_owned` / `Vec.reset_with` 等）と設計慣用句が整っていない。 |
| 手本にする既存実装 | `std/Vec.tz`（`Vec.clear`・`Vec.push_owned`・`Vec.set`）、`std/PriorityQueue.tz`（`PriorityQueue.clear`）、`benchmarks/algorithm/dijkstra/tsuzuri/Dijkstra.tz`（エポック配列再利用のアルゴリズム）、`benchmarks/algorithm/regex/tsuzuri/RegexEngine.tz` |
| 主な影響ファイル | `std/Vec.tz`, `std/Array.tz`, `tests/vec.rs`, `tests/std_argument_order.rs`, `benchmarks/algorithm/dijkstra/tsuzuri_fp/Dijkstra.tz`, `benchmarks/algorithm/dijkstra/tsuzuri_fp/Main.tz`, `benchmarks/algorithm/deflate/tsuzuri_fp/Deflate.tz`, `benchmarks/algorithm/deflate/tsuzuri_fp/Main.tz`, `benchmarks/algorithm/regex/tsuzuri_fp/RegexEngine.tz`, `benchmarks/algorithm/regex/tsuzuri_fp/Main.tz`, `tests/benchmark_algorithm.mjs`, `docs/language/05-control-and-expressions.md` |
| 計測対象 | `benchmarks/algorithm/run.mjs`（`dijkstra` `sssp`/`bidir`、`regex` `dfa`/`captures`、`deflate` の `tsuzuri_fp` 実行時間・RSS・OS `malloc` 回数と総確保量） |

## 実装者向け早見

- 関数型プログラミングにおいて「可変参照（`ref mut`）や破壊的ループ（`while` / `for`）を使わない」ことと「毎クエリでヒープを確保し直す」ことは別問題である。Tsuzuri の所有権システムでは、バッファを包んだ `Scratch` 値を線形に受け渡す `def query :: ref Graph -> ... -> own Scratch -> (Route * Scratch)` が完全に純粋関数型（`let mut` ゼロ・`ref mut` ゼロ・`while`/`for` ゼロ・参照透過）でありながら、ヒープ再確保 0 回・エポックカウンタによる O(1) クリアを達成できる。
- `PR57`（大サイズ所有レコードの move-by-pointer・`sret`・最終使用 `{ s with ... }` インプレース更新）と組み合わさることで、この線形スレッディングの受け渡しオーバーヘッドは実質ゼロになる。
- 本チケットでは：
  1. 線形所有値でのバッファ再利用を書きやすくする最小限の `std/Vec` 所有値ヘルパ（容量を保ったまま要素を上書き・再初期化・切り詰める操作：`Vec.fill` 等、D-59・D-70 準拠）を確認・補完する。
  2. `benchmarks/algorithm/*/tsuzuri_fp/` において、**純粋関数型ルール（コアモジュール内で `let mut` / `ref mut` / `while` / `for` / `break` / `continue` / `return` すべて 0 件）を 100% 維持したまま**、線形所有 `Scratch` / エポック再利用パターンを適用して実証する。
- **最初に読む**: `std/Vec.tz`、 `benchmarks/algorithm/dijkstra/tsuzuri_fp/Dijkstra.tz`、 `benchmarks/algorithm/regex/tsuzuri_fp/RegexEngine.tz`、 `benchmarks/algorithm/deflate/tsuzuri_fp/Deflate.tz`。

## 目的

1. Tsuzuri の所有権に基づく「純粋関数型・ゼロ再確保スクラッチ再利用（`own Scratch -> (Result * Scratch)`）」パターンに必要な `std/Vec` の所有値プリミティブを過不足なく揃える。
2. `dijkstra/tsuzuri_fp`・`regex/tsuzuri_fp`・`deflate/tsuzuri_fp` で毎クエリ／毎ブロックの巨大バッファ再確保と全配列再初期化を純粋関数型のまま除去し、汎用コンパイラ最適化（`PR55`〜`PR57`・`PM28`・`PM29`）との相乗効果で命令型に迫る速度と最小 RSS を実証する。

## 着手条件と停止条件

### 着手条件

- `PW03` が `done` であること（充足済み。Wave 4 トレイン内では `PR57`・`PR58` の後に並べる弱い依存）。
- `tests/benchmark_algorithm.mjs` の純粋関数型制約・境界テスト（28/25/28 件）・1 MiB コーパス完全一致が現行ベースラインで通過すること。

### 停止条件

- **S1**: `tsuzuri_fp` のコアモジュール（`Dijkstra.tz`・`Deflate.tz`・`RegexEngine.tz`）に `let mut`・`ref mut`・`while`・`for`・`break`・`continue`・`return` のいずれかが混入する設計になってしまった場合（絶対に不可：D1）。
- **S2**: `tsuzuri_fp` の再利用導入により、既存の単発呼び出し API（例: テストや境界ケースから 1 回呼ぶ関数）が不便になる、あるいはコードが命令型より複雑化・冗長化する場合（単発 API は `Scratch` 生成の薄いラッパーとして維持し、関数型の簡潔さを損なわないこと：D2）。

## 現状と計測

ベースライン（HEAD `8bd761ec`・Apple M1 Max）：

- **`dijkstra/tsuzuri_fp`**:
  - `bidir`（64 クエリ）の OS `malloc` 回数: **319 回（総確保 66.3 MB）** vs 命令型 48 回（11.9 MB）。うち `malloc(146096)`（9,131 × 16 B `Vec<Visit>`）が **128 回**（約 18.7 MB＋初期化 O(V) × 128 回）を占める。
  - `sssp`（16 クエリ）でも毎クエリ `Vec<Visit>` と `PriorityQueue` を新規確保・全要素初期化している。
- **`regex/tsuzuri_fp`**:
  - マッチ／キャプチャ反復ごとに一時 `Vec`・`DfaCache` の状態再利用余地があり、線形スレッディングで容量温存すれば再確保とコピーが減る。
- **`deflate/tsuzuri_fp`**:
  - 圧縮ブロック間の作業バッファ（頻度テーブル・トークンバッファ）を線形スレッディングで `Vec.clear` 再利用することでブロックごとの再確保を消せる。

## 変えてはいけない意味

1. **純粋関数型コーディング規律の厳守（`tsuzuri_fp` コア）**: `Dijkstra.tz`・`Deflate.tz`・`RegexEngine.tz` には `let mut`, `ref mut`, `while`, `for`, `break`, `continue`, `return` を一切書かない（`tests/benchmark_algorithm.mjs` の静的検査を追加・維持して機械的に保証する：D1）。
2. **エポックオーバーフローの安全性**: エポックカウンタ（例: `i32` / `i64`）がラップアラウンドする境界（`epoch == MAX`）では全スロットを安全にクリアして `epoch = 1` に戻す処理を入れ、長時間実行でも誤ヒットが絶対に起きないこと（D3）。
3. **既存 `std/Vec` API の不変性と D-59 / D-70 規約**: 追加する `std/Vec` 関数は subject（`values`）を最後とし、`tests/std_argument_order.rs` と `docs/language/`・`Tsuzuri-Reference` を完全に揃える。
4. **ベンチマークの同一入力・同一出力契約**: `dijkstra`・`deflate`・`regex` 全 28/25/28 境界ケースおよび 1 MiB コーパスのチェックサム・圧縮バイト数が命令型とビット単位で完全一致すること。

## 仕様

### 1. `std/Vec` の線形再利用向け所有値プリミティブ確認・補完

- 既存の `Vec.clear`（容量を保って長さ 0 にする）・`Vec.truncate`・`Vec.set` に加え、以下の不足分を精査して最小限のみ追加する（D4）：
  - `Vec.fill :: Copy<'a> => own 'a -> own Vec<'a> -> Vec<'a>`（既存長を保ったまま全要素を単一値で埋める所有値版。`Array.fill` 相当のバルク／`memset` 最適化経路へ下降）。
  - `Vec.resize :: Copy<'a> => own i64 -> own 'a -> own Vec<'a> -> Vec<'a>`（必要に応じて容量を再利用しつつ長さを合わせ、伸長分を初期値で埋める所有値版）。
  - 既存の `Vec.clear` と `PriorityQueue.clear` が確実に**ヒープ再確保ゼロ（`cap` 不変）**であることを回帰テストで保証する。

### 2. 純粋関数型 `Scratch` / エポック再利用パターンの `tsuzuri_fp` 適用

- **`dijkstra/tsuzuri_fp`**:
  - `record SearchScratch { epoch: i32, stamp_f: Vec<i32>, dist_f: Vec<i32>, prev_f: Vec<i32>, stamp_b: Vec<i32>, dist_b: Vec<i32>, prev_b: Vec<i32>, pq_f: PriorityQueue<i32, i32>, pq_b: PriorityQueue<i32, i32> }`（または `Visit` にエポックを持たせた `Vec<EpochVisit>`）を線形所有値として `sssp_with` / `bidir_with :: ref Graph -> ... -> own SearchScratch -> (Route * SearchScratch)` でスレッディングする。
  - 各クエリ先頭では `epoch + 1` と `PriorityQueue.clear` のみ（O(1)、`malloc` 0 回！）。`epoch == 0x7fffffff` 時のみ `Vec.fill 0` でリセット。
  - `Main.tz` の 16 / 64 クエリ計測ループも `Iter.fold` で `(checksum, scratch)` を純粋関数型に畳み込む。単発関数 `sssp` / `bidir` は `make_scratch` を使う薄いラッパーとして維持。
- **`deflate/tsuzuri_fp`**:
  - 複数ブロック圧縮で `tokens: Vec<Token>` や作業テーブルを `Vec.clear` で線形再利用する（16 ブロック × 再確保の削減）。
- **`regex/tsuzuri_fp`**:
  - `captures` / `dfa` の反復呼び出しで使い捨てていた一時バッファ・キャッシュを線形所有 `Scratch` として `Iter.fold` で再利用する（命令型と同一条件：クエリ間で再利用して良いのは実行エンジン作業バッファのみであり、入力テキストの前計算キャッシュ等は不正に持たない）。

### 3. `tests/benchmark_algorithm.mjs` への純粋関数型ガード追加

- `tsuzuri_fp` コア 3 ファイルに対して、`let mut`・`ref mut`・`while`・`for` が含まれないことをテストで自動検査し、今後の変更で命令型へ逆戻りしないようにする（D1）。

## 設計

- **命令型との公平性**: ベンチマーク比較の公平性を保つため、`tsuzuri_fp` の `Scratch` 再利用は命令型 `tsuzuri`（および Rust/C++/C）が既に行っているのと同等の「検索エンジン作業バッファのクエリ間再利用」の範囲に厳密に留める（アルゴリズム上の反則や入力ごとの事前キャッシュは一切しない）。
- **`PR57` との連携**: `SearchScratch` や `DeflateScratch` は 128〜300 B 規模の所有レコードになるため、`PR57` の move-by-pointer＋`sret`＋`{ s with ... }` インプレース更新によって、線形スレッディングの受け渡しコストがゼロ（ポインタ渡しと同等）になる。

## 実装手順

1. `std/Vec.tz` に不足する所有値再利用ヘルパ（`Vec.fill`・`Vec.resize`、D4）を D-59・D-70 準拠で実装し、`tests/vec.rs`・`tests/std_argument_order.rs` にテストを追加する。
2. `benchmarks/algorithm/dijkstra/tsuzuri_fp/` にエポック＋`PriorityQueue.clear` 線形 `SearchScratch` パターンを適用する。
3. `benchmarks/algorithm/deflate/tsuzuri_fp/`・`regex/tsuzuri_fp/` の作業バッファを線形再利用へ整理する（純粋関数型規律を厳守）。
4. `tests/benchmark_algorithm.mjs` に `tsuzuri_fp` の純粋関数型静的ガードとエポックラップ境界チェックを追加する。
5. `docs/language/`・`Tsuzuri-Reference` に `Vec.fill` / `Vec.resize` と線形所有スクラッチ再利用イディオムを記載する。

## テスト計画

- **`std/Vec` テスト**（`tests/vec.rs`）:
  - `Vec.fill`・`Vec.resize` の空・縮小・同長・伸長・容量維持（`cap` 不変）・負長トラップの境界テスト。
  - `Vec.clear` と `PriorityQueue.clear` の連続再利用で `cap` が縮まず再確保が発生しないこと。
- **アルゴリズム同値・純粋関数型検証**（`tests/benchmark_algorithm.mjs`）:
  - `dijkstra`（28 境界ケース＋1 MiB コーパス）・`deflate`（25 境界ケース＋1 MiB コーパス）・`regex`（28 境界ケース＋1 MiB コーパス）の全一致。
  - `tsuzuri_fp` コア 3 ファイルに `let mut` / `ref mut` / `while` / `for` が 0 件であることの自動検証。
- **確保回数プローブ**: `dijkstra/tsuzuri_fp` `bidir` の OS `malloc` 回数が 319 回（66.3 MB）から命令型水準（約 50 回・~12 MB 級）へ激減していることを確認。

## ドキュメント

- [docs/language/05-control-and-expressions.md](../../docs/language/05-control-and-expressions.md)（および該当する標準ライブラリ節）に新設 `Vec` 関数を追記し、`Tsuzuri-Reference` の `Vec` ページを同期する（`node scripts/gen-docs.mjs` 実行）。

## 受け入れ条件

- [x] `std/Vec` に `Vec.fill`・`Vec.resize` が D-59・D-70 準拠で追加され、容量温存再利用がテストで保証されている。
- [x] `dijkstra`/`deflate`/`regex` の `tsuzuri_fp` コア実装が `let mut`・`ref mut`・`while`・`for` ゼロの純粋関数型のまま線形 `Scratch` 再利用を行い、全境界ケースおよび 1 MiB コーパス出力が完全一致する。
- [x] `dijkstra/tsuzuri_fp` `bidir` のクエリごと 146 KB `Vec<Visit>` 再確保（128 回）が 0 回になり、`sssp`・`bidir` の速度と総確保量が大きく改善する。
- [x] `tests/benchmark_algorithm.mjs` に純粋関数型規律の自動検査が入り、T2 検証がすべて通過する。

## 落とし穴

- **ベンチマークの公平性違反**: `Main.tz` でグラフや DFA テーブル自体は計測外セットアップとして命令型と同じ位置で 1 回作り、計測区間内のクエリループで `Scratch` のみを線形スレッディングすること（命令型と計測条件を完全一致させる）。
- **SLOC 膨張**: `tsuzuri_fp` の強みである簡潔さ（`dijkstra` で −43.5% SLOC）を壊すような過剰なボイラープレートを書かないこと。

## 対象外

- 暗黙のグローバル状態や `ref mut` を使う命令型キャッシュ。
- 新規言語構文（線形型注釈やアフィン型修飾子等）の追加（既存の `own` 型システムだけで実現する）。

## 決定事項

- **D1**: `tsuzuri_fp` コア 3 ファイルの純粋関数型規律（`let mut`・`ref mut`・`while`・`for`・`break`・`continue`・`return` 禁止）は一切緩めず、`tests/benchmark_algorithm.mjs` で機械検査する。
- **D2**: 単発呼び出し API（`sssp`, `bidir`, `compress`, `find_at` 等）の利便性を維持しつつ、`*_with` の線形 `Scratch` 版を提供する二重 API 設計とする。
- **D3**: エポックカウンタには上限ラップ時の全クリアフォールバックを必須とする。
- **D4**: `std/Vec` に追加するのは汎用性の高い `Vec.fill`・`Vec.resize` のみに絞り、ベンチマーク特化の専用型は `std/` に入れない。

## 完了の記録（2026-12-16）

- `std/Vec.tz`: D-59・D-70 準拠の所有値容量再利用プリミティブ `Vec.fill :: Copy<'a> => own 'a -> own Vec<'a> -> Vec<'a>`（`Array.fill` 経由のバルク／`memset` 経路）および `Vec.resize :: Copy<'a> => own i64 -> own 'a -> own Vec<'a> -> Vec<'a>`（既存容量温存・負長トラップ）を `@complexity`・`@since`・doctest 付きで追加。
- 純粋関数型 `tsuzuri_fp` への線形所有 `Scratch`／エポック再利用適用（`let mut`・`ref mut`・`while`・`for`・`break`・`continue`・命令型 `return` すべて 0 件）：
  - `benchmarks/algorithm/dijkstra/tsuzuri_fp/{Dijkstra,Main}.tz`: `SearchScratch`（`0x7fffffff` エポックラップ時 `Vec.fill 0` リセット＋`PriorityQueue.clear`）と `sssp_with` / `bidir_with` / `run_sssp_batch_with` / `run_bidir_batch_with` を導入し、単発 API は薄いラッパーとして維持。
  - `benchmarks/algorithm/deflate/tsuzuri_fp/{Deflate,Main}.tz`: `CompressScratch` と `compress_fast_with` / `compress_default_with` を導入し、ブロック間およびサンプル間で `tokens`（`Vec.clear`）・`freq_ll`/`freq_d`/`head`/`prev`（`Vec.fill`）を線形再利用。
  - `benchmarks/algorithm/regex/tsuzuri_fp/{RegexEngine,Main}.tz`: `DfaCache` に再利用用 `work_slots`/`out_slots` を追加し、`bump_gen` の `Vec.fill` 化、`onepass_exec_anchored_into` による毎一致 0 確保、`scan_stats_with` の線形スレッディングを実施。
- `tests/benchmark_algorithm.mjs`: コメント・文字列・CE ブロックを考慮した純粋関数型静的ガード（自己テスト付き）を追加。
- テスト・検証: `tests/vec.rs`（`Vec.fill`・`Vec.resize`・`Vec.clear`/`PriorityQueue.clear` 0 再確保・エポックラップ境界）・`tests/std_argument_order.rs`・`tests/std_tags.rs`・`tsuzuri test --doc std`・`tests/benchmark_algorithm.mjs` すべて通過。`docs/language/05-control-and-expressions.md` 更新済み。
