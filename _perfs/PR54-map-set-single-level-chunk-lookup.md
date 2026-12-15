# PR54: `Map`・`Set` の探索で、チャンク記述子をたどる外側の段をなくす（小さいマップの単層表現、またはチャンク末尾のエントリのフェンス配列）

| 項目 | 内容 |
| --- | --- |
| ID | PR54 |
| 分類 | 実行速度（`Map`・`Set` の探索で、チャンク記述子をたどる依存した読み出しをなくす。既定案では `SINGLE_LIMIT` 以下のマップの探索を 1 段にする） |
| 優先度 | P2 |
| 規模 | M（Phase 1 の計測と、表現を変えない外側の探索の分岐の除去は S。Phase 2 の表現の変更は M） |
| 依存 | [PW02](_completed/PW02-wave2-runtime-and-formatter-measures.md), [PR38](_completed/PR38-persistent-map-set-inplace-chunk-ops-and-single-pass-update.md), [PR45](_completed/PR45-map-branchless-binary-search-bounds-proof-and-single-pass-update.md) |
| 後続 | [PW03](PW03-wave3-conditional-measures-after-remeasurement.md) |
| 関連 | [PM21](_completed/PM21-recursive-union-late-drop-fbip-cell-reuse.md) |
| 親 | [PW03](PW03-wave3-conditional-measures-after-remeasurement.md) |
| 状態 | todo |
| 起票 | 2026-12-14（性能改善計画（改訂 2）の独立検証に基づく起票。HEAD `81f331fe`。2026-12-15 のレビューで、題名、doctest の確かめ方、案 A の比較の回数と境界検査、案 F の drop の順序、Phase 2 の位置の読み替えと容量、章の原稿と `README.md` の範囲、古い公開値の是正の担当（PX06）を改めた。HEAD `c4c1db8e`） |
| 承認 | 要（D1: オペークな `Map`・`Set` の内部表現（`rest` が空の間の `head` の上限、またはチャンクの構造）を変える。PR45 の停止条件 S2（`MAX_CHUNK = 512` を維持し、`std/Map.tz:84-88` の `chunk_count` の doctest を壊さない）と、`docs/language.md:4287-4288`（章の原稿 `docs/language/05-control-and-expressions.md:930-931`）のチャンクの記述に触れる。Phase 1 の計測と、表現を変えない外側の探索の分岐の除去（D2）は承認不要で、PR38 の Phase 1 の前例に倣う） |
| 改善する劣位 | apps の `map_count`（200,000 回の更新、1,024 種のキー）が 4.55 ms で、Rust の 3.52 ms に劣後する（C 4.97・C++ 4.81 ms には勝つ。`benchmarks/results.md:121`）。差は `Map` の側にあり（`Map` だけで 3.55〜3.58 対 Rust 2.63〜2.65 ms、`Set` だけは同等）、1,024 キーで 3 つのチャンクになる `Map` の 2 段の探索が原因である。同じ `Map` のコードを 1 チャンクに収めると 4.84 → 3.09 ms（−36%）になる（起票時の調査、高負荷下） |
| 手本にする既存実装 | 表現を変えない探索の高速化: PR45 の分岐のない二分探索（`std/Map.tz:94-108` の `search_slice` と、`src/ranges.rs`・`src/ranges_flow.rs` の境界の証明）と、チャンクが 1 つのときの外側の探索の短絡（`std/Map.tz:110-121` の `locate_slices` の `rest_len > 0`）。その場の値の置換: PR38 の `replace_value`（`std/Map.tz:203-215`）。チャンクの規則と不変条件: C12 の仕様 §1〜§6。大きさを振った計測: C12 の付録 D（`benchmarks/ordered/Main.tz`） |
| 主な影響ファイル | `std/Map.tz`, `std/Set.tz`, `tests/map_set.rs`, `tests/map_set_chunks.rs`, `tests/fixtures/map_set_chunks/Main.tz`, `tests/features.mjs`, `benchmarks/ordered/Main.tz`, `benchmarks/run-apps.mjs`, `docs/language/05-control-and-expressions.md`, `docs/architecture/03-frontend-and-types.md`, `README.md`（案 F を選ぶ場合は natvis と LLDB の表示のファイルも変わるので、この欄に足してレーンを計画し直す。計測の公開先は「ドキュメント」の節） |
| 計測対象 | `benchmarks/run-apps.mjs` の `map_count`（実行時間・確保回数・確保バイト数・ピーク RSS）。`benchmarks/ordered/Main.tz` の `lookup_random`・`update_counter`・`insert_random`・`remove_random`・`insert_ascending`・`set_algebra` と、足す `churn`（`Map`）・`set_churn`（`Set`）（大きさ 256・512・1,024・2,048・4,096・10^4・10^5） |

## 実装者向け早見

- 範囲: Phase 1（承認不要）で、大きさを振った計測をそろえ、3 つの案を `target/scratch/` の写しで試し、表現を変えない案（外側の探索の分岐の除去、D2）だけを `std` に入れる。Phase 2（D1 の承認の後）で、計測で選んだ表現の変更（既定案は小さいマップの単層表現）を `std/Map.tz`・`std/Set.tz` に入れる。
- 前提の訂正: `Map`・`Set` は型の上で一意に所有され、参照カウントも構造の共有もない（`docs/language.md:2192`）。更新は既にその場で行う（PR38 の `Vec.at_mut` による `replace_value`、PR45 の単一探索の `Map.change`）。`map_count(200000)` の確保は全体で 20 回・45,056 B である。計画の初版の「`rc == 1` でのその場の更新」は、対象がないので取り下げた。本チケットはその置き換えである。
- 比較相手: Rust・C・C++ の `map_count` は、どれも平坦なソート済みの配列と二分探索である（`benchmarks/apps/reference.rs:85-120` の `partition_point`、`reference.c:176-237`、`reference.cpp:211-240` の `std::lower_bound`）。BTreeMap や HashMap ではない。
- Wave: 本チケットは Wave 3 の子チケットで、親は PW03。実装は Wave ごとに進め、各 Wave は 1 つのバッチトレインの PR（AGENTS.md の CI 節、G70）にまとめる。子チケットごとに 1 つの自己完結したコミットを作り、最後に PW03 の締めくくりのコミットを置く。本チケットは Wave 2 の親 PW02 に依存するので、`node scripts/repo-kb.mjs train` は Wave 2 が閉じてから本チケットを選ぶ。Wave 3 は Wave 2 の後の再計測で取捨選択する（PW03 の D1）。D1 の承認が得られない場合は、Phase 1 だけで閉じる（D6）。
- レーン: `std/Map.tz`・`std/Set.tz` は他の Wave 3 の子チケットと共有しない。章の原稿の `docs/architecture/03-frontend-and-types.md` を PR53 と、`docs/language/05-control-and-expressions.md` を PR51 と共有するので、`repo-kb train` ではそれらと同じ連結成分（同じレーン）になる。変える行は離れているが、レーンはファイルの単位で決まる。レーンの構成は PW03 の表に従う。
- 計測と CI: before／after は PX01 の形式で `target/perf/PR54-before`・`target/perf/PR54-after` に保存し、`node benchmarks/metrics.mjs report target/perf/PR54-after --baseline target/perf/PR54-before` の表を完了報告に添える。計測は専用の計測機で、負荷のない状態で行い、速度の閾値を共有 CI の合否にしない（AGENTS.md）。効果を計測で確かめられない場合は既定の経路にせず、結果を記録して判断を仰ぐ（`_perfs/README.md` の運用ルール）。std の doctest（`tsuzuri test --doc std`）は `targets.yml` の Documentation examples だけが実行するので、`std/Map.tz`・`std/Set.tz` を変える本チケットを含むトレインには `ci:targets` を付ける（同じトレインに `ci:full` を付ける子チケットがあれば、`ci:full` が含む）。`map_set`・`map_set_chunks` の feature のスイート、`tests/map_set.rs`・`tests/map_set_chunks.rs`、`tests/debugger.mjs` は `ci.yml` で走る。案 F で `src/runtime/tsuzuri.natvis` を変える場合は、`sh scripts/check-runtime-includes.sh` を実行し、Windows の表示に関わるので `ci:full` を付ける。
- `std/` はコンパイラに埋め込まれる（`src/stdlib.rs:1`）。`std` を変えたら `cargo build`（計測は `cargo build --release`）で作り直す。
- 最初に読む: ① `std/Map.tz:1-140`（表現、定数、`search_slice`・`locate_slices`・`locate_checked`・`locate`） ② `:200-270`（`replace_value`・`add_entry`・`beyond_last`・`insert`） ③ `:273-340`（併合・削除・`change`） ④ `:468-499`（`invariants_hold`） ⑤ `std/Set.tz` の同じ部分と `:335-470`（`from_chunks`・`union`・`select`。集合演算のチャンクの作り方） ⑥ C12（`_features/_completed/C12-ordered-map-set-chunked.md`）の仕様 §1〜§6 と決定事項 D3、付録 D（`_features/_completed/C12-appendix.md:970-1016`） ⑦ `tests/fixtures/map_set_chunks/Main.tz:123-127` と `tests/features.mjs:1548-1565`。

## 目的

`Map`・`Set` の探索から、チャンク記述子をたどる外側の段（記述子と最後のキーの依存した読み出しと、データで決まる分岐）をなくし（既定案では `SINGLE_LIMIT` 以下のマップの探索を 1 段にし）、apps の `map_count` を 4.55 ms から約 3.1〜3.3 ms（推定。Rust の 3.52 ms と同等か、やや速い）にする。挿入と削除の多いワークロードを退行させないか、退行するなら大きさと範囲を測って判断を仰ぐ。

## 着手条件と停止条件

### 着手条件

- PW02 が `done` で、Wave 2 の after（`target/perf/PW02-after`）が記録されていること。PW03 の取捨選択で、本チケットを進めると決まっていること（PW03 の D1）。
- 実装手順 1 で `benchmarks/ordered/Main.tz` に `churn`・`set_churn` を足したうえで、`std` を変える前のコンパイラで before を `target/perf/PR54-before` に保存していること。計測は専用の計測機で、負荷のない状態で行う。
- Phase 2: D1 の承認（または委任による決定）が、Phase 1 の計測の表とともに記録されていること。

### 停止条件

- **S1**: Phase 1 の写しの計測で、単層表現（案 B）とフェンス配列（案 F）のどちらも、`map_count` を 3 回の試行の幅を超えて速くしない場合。Phase 2 に進まず、結果を記録して閉じる。
- **S2**: Phase 2 で選ぶ案が、挿入と削除の多いワークロード（`insert_random`・`remove_random`・`churn`・`set_churn` の大きさ 512〜4,096 と 10^4・10^5）を 3 回の試行の幅を超えて遅くする場合。退行の大きさと、退行する大きさの範囲を表にして、D1 の判断を仰ぐ（既定にしない）。
- **S3**: `invariants_hold` の性質テスト、NaN のトラップ（`nan_query`・`nan_stored`）、drop の順序（キーの昇順）、`Map.at` が返す借用の規則のどれかが変わる場合。どれかが変わる場合は、その案を入れない。
- **S4**: 外側の探索の分岐の除去（D2）で、比較の回数が C12 の §6 の上界を超えるか、`map_count` と `lookup_random` が速くならない場合。D2 を入れない。

## 現状と計測

### 表現（HEAD `81f331fe`）

- `record Map<'key, 'value> { head: Vec<Entry<'key, 'value>>, rest: Vec<Vec<Entry<'key, 'value>>>, length: i64 }`（`std/Map.tz:6`）。チャンクは 1〜512 エントリ（`MAX_CHUNK = 512`、:9）、隣り合う 2 つの合計は 256 を超える（`MERGE_LIMIT = 256`、:12）。`Set` も同じ形（`std/Set.tz:4-10`。`union` などが作るチャンクは `BULK_FILL = 384`）。
- 探索（`locate_slices`、`std/Map.tz:110-121`）: `rest` が空でなければ、各チャンクの最後のキーに対する二分探索（`while low < high`。チャンク 0 は `head`、それ以外は `rest[i - 1]` の記述子を読んでから最後のキーを読む）で対象のチャンクを決め、そのチャンクの中を `search_slice`（:94-108。PR45 の分岐のない二分探索）で探す。`rest` が空なら外側の探索を飛ばす（PR45 の短絡）。
  - `-O3` の生成コード（`Map<i64u, i64u>`。2026-12-15 に `target/release/tsuzuri build benchmarks/apps --emit llvm -O3` の IR を `clang -O3 -S` で確かめた）: `locate_slices` は別の関数のまま（3 か所から `bl` で呼ばれる）。外側のループの比較の結果の反映は既に `csel`・`csinc` で、ループに残る条件分岐は、`head` と `rest[middle - 1]` の選び分け（`b.eq`）、2 つの境界検査のトラップ（`rest[middle - 1]` の `b.hs` と、チャンクが空でないことの `cbz`）、回数がデータで決まるループの戻り（`b.lt`）である。
- 更新: 既存キーは `replace_value`（:203-215）でその場で値だけを置き換える（PR38）。新しいキーは対象のチャンクの中を `Vec.__insert_at` でずらし、満ちたチャンクは半分に分けてから入れる（`add_entry`、:217-239）。
- `map_count` の `Map` は 1,024 キーで 3 チャンク（`chunk_count` で確かめた）。`Set` は 256 キーで 1 チャンク。

### 起票時の調査（2026-12-14、HEAD `81f331fe`）

条件: `target/release/tsuzuri`（`2026.12.14+stable.1`）、`-O3 --cpu generic`、Apple M1 Max。複数の計測が重なった高負荷下（負荷平均 10〜44）で測った。絶対値は暫定で、専用の計測機で取り直す。

| 計測 | 方法 | 結果 |
| --- | --- | --- |
| 同じプロセスでの `map_count` | `tsuzuri build benchmarks/apps --emit object -O3 --cpu generic` と C・C++・Rust の参照を 1 つのホストにリンクし、`./mc_host 200000 41` を 2 回 | C 5.18／5.23、C++ 5.05／5.14、Rust 3.68／3.67、Tsuzuri 4.74／4.68 ms（中央値） |
| `Map` と `Set` への分解（61 サンプル） | `map_count` を `Map` だけ・`Set` だけに分けた Tsuzuri と Rust の版 | `Map` だけ: Tsuzuri 3.55／3.58、Rust 2.63／2.65 ms。`Set` だけ: Tsuzuri 1.085／1.101、Rust 1.088／1.103 ms |
| 平坦な配列の上限 | Tsuzuri で書いた平坦な SoA（キーと値を別の配列）のソート済み配列（`Map` と `Set` の両方） | 2.905／2.922 ms |
| `locate_slices` のインライン化（61 サンプル × 3） | `std` の `Map` の写し（std だけの `Vec` の内部関数を公開の関数に置き換えた。両方の変種で同じ置き換え）に `@inline(always)` を付けた版と付けない版 | 4.50〜4.87 対 4.69〜5.01 ms（ノイズの範囲。`bl locate_slices` は消えた） |
| 2 段の探索の費用（61 サンプル × 3） | 同じ写しで `MAX_CHUNK` を 512 から 2,048 にし、1,024 キーを 1 チャンクに収めた版 | 3 チャンク 4.837／4.877／4.881 ms、1 チャンク 3.087／3.141／3.140 ms。チェックサムは同じ（`6b8e1f664de95646`） |
| 確保 | `DYLD_INSERT_LIBRARIES` の malloc の interposer で `tz_map_count(200000, 42)` を数えた | malloc 2、realloc 18、calloc 0、free 5、45,056 B（PR38 の記録と同じ） |

- 時間を使っているのは、チャンク記述子の外側の探索（`rest[i - 1]` の記述子 → 最後のキーの依存する読み出しと、データで決まる分岐）と、それに依存する内側の探索である。関数呼び出しの費用ではない（インライン化で変わらない）。
- C12 の付録 D（PR38・PR45 より前）も、1,024 キーで既存キーの置換が 1 チャンクの場合の約 2.1 倍（チャンクが 2 つになり、`rest` 側を経由する）と記録している。C12 の決定事項 D3 は `MAX_CHUNK` を 128〜2,048 で振って 512 を選んだが、その計測は PR38（その場の置換）と PR45（分岐のない内側の探索）より前で、置換の費用の内訳が今と違う。結論をそのまま使わず、測り直す。

### 期待効果

| 指標 | 今 | 本チケットの後 |
| --- | --- | --- |
| apps `map_count` | 4.55 ms（公開値） | 約 3.1〜3.3 ms【推定】。上限は同じコードを 1 チャンクにした −36%【実測】 |
| Rust の `map_count` | 3.52 ms（公開値） | ― |
| 外側の探索の分岐の除去だけ（D2） | ― | 【未計測】（Phase 1 で測る） |
| 513〜上限のエントリのマップの挿入・削除（案 B） | ― | 遅くなる（1 回の挿入でずらすエントリが最大 511 から最大で上限 − 1 になる）【未計測】 |
| 上限を超えるマップ（案 B） | ― | 0（上限を超えるときに 1 回だけチャンクに分ける費用が加わる） |

### 計画の初版からの訂正（実装に関わるもの）

- 計画の初版にあった「`rc == 1` でのその場の更新」で 2.7 ms とする案は、前提が誤りで、取り下げた。参照カウントも構造の共有もなく、更新は既にその場で、確保は全体で 20 回である。
- 「Rust は BTreeMap・HashMap」は誤り。Rust・C・C++ は平坦なソート済みの配列と二分探索である。
- 「2.7 ms で 1 位」は根拠がない。2.9 ms は、キーと値を別の配列にした平坦な表現（SoA）の値で、本チケットの範囲より大きい表現の変更である（対象外）。
- 誤りの出所: `_perfs/README.md:40` の「残課題は…永続 `Map` の更新コスト」（2026-12-11）は PR38・PR45 より前の記述で、PR45 の「`Vec.set` in-place CoW 意味論」も言葉が緩い。`Map`・`Set`・`Vec` に CoW はない。`_perfs/README.md` の最新実測サマリーは、Wave 0 の [PX06](_completed/PX06-measurement-records-config-notes-and-ledger-summary.md) が新しくする。

## 変えてはいけない意味

- `Map`・`Set` の公開 API、結果、キーの昇順の走査（`fold`・`iter`・`keys`・`values`・`to_array`）、drop の順序（キーの昇順）。
- 既存キーの挿入は古いキーを残して値だけを置き換える（C12 の §4.2）。
- NaN のトラップ（`locate`・`beyond_last` が入力のキーと、1 エントリのマップの格納済みのキーに `assert (Eq.eq k k)` を行う。`std/Map.tz:134-139`・`:242-252`）と、その位置。
- `Map.at` が返す借用の規則（借用が生きている間はマップを動かせない）と、`E1014` の条件。
- 検索の計算量（$O(\log n)$ 回の比較で確保なし）。`docs/language/05-control-and-expressions.md:931` の計算量の表と、`std` の `@complexity` の記述。
- 型がオペークであること（`E1022`）と、C ABI に出せないこと。
- `invariants_hold`・`chunk_count` の公開の型（値は「実装の詳細で、将来の版で変わりえます」と文書化されている: `docs/language/05-control-and-expressions.md:930`）。

## 仕様

### 前提とする他チケットのインターフェース

- C12: チャンクの構造、不変条件 I1〜I5、比較の回数の上界（§6）、`invariants_hold`・`chunk_count`。
- PR38: `replace_value` のその場の置換、`Vec.__insert_at`・`Vec.__remove_at`・`Vec.__split_off`・`Vec.__append`。
- PR45: 分岐のない二分探索の境界の証明（`src/ranges.rs`・`src/ranges_flow.rs`）、`Map.change`、`rest` が空のときの短絡。
- PW02: Wave 2 の after の基準値。

### 後続に提供するインターフェース

- 大きさを振った `Map`・`Set` の計測の組（`benchmarks/ordered/Main.tz` の `churn`・`set_churn` を含む）と、その手順。
- Phase 2 の後の不変条件（I2 の変更）と、それに合わせた `invariants_hold`・比較の回数の上界。

## 設計

### Phase 1: 計測と、表現を変えない外側の探索の分岐の除去（承認不要）

1. **計測の組**: `benchmarks/ordered/Main.tz` に `churn`（大きさ N のマップを作った後、存在するキーの削除と新しいキーの挿入を交互に行い、大きさを N に保つ。1 回の更新ごとのずらす量を測る）と、同じ形の `Set` の `set_churn` を足す（D4 で `Set` にも同じ規則を入れるが、今の `benchmarks/ordered` で `Set` を使うのは `set_algebra` だけで、`Set` の挿入・削除を測る版がない）。既存の 6 つのワークロードの出力は変えない。大きさは 256・512・1,024・2,048・4,096・10^4・10^5 で、C12 の付録 D（5 回ずつ交互）にならい、各ワークロードと大きさを 9 回ずつ交互に走らせ、中央値と範囲を記録する。走らせる手順（ドライバーのスクリプトかシェルのループ）は、リポジトリにないので表とともにこのチケットに記録する。
2. **写しでの試作**（`target/scratch/PR54/`。std は変えない）: 起票時の調査と同じく、`std/Map.tz`・`std/Set.tz` を利用者のモジュールとして写し、std だけの `Vec` の内部関数を公開の関数に置き換える（すべての変種で同じ置き換えにする）。計時の C のホストは、`benchmarks/apps/host.c` の `map_count` の計時を手本に `target/scratch/PR54/` に書き、その内容と実行の手順を表とともにこのチケットに記録する（起票時の調査のホストはリポジトリにない）。次の 3 つを、写しのままの版と比べる。
   - **案 A（外側の探索の分岐の除去）**: 外側の探索のループから、`head` と `rest[i]` の選び分けの分岐と、回数がデータで決まる戻りの分岐をなくし、境界検査の分岐も残さないことを目指す（今の生成コードは「現状と計測」のとおりで、比較の結果の反映は既に `csel`）。探す範囲は今と同じく、論理チャンクの最後（`c - 1` 番）を既定にし、それより前の `c - 1` 個（`head` と、最後を除く `rest` のチャンク）の最後のキーとする。比較の回数は C12 の §5・§6 の `L(c) = ⌊log2 (c − 1)⌋ + 1` を超えてはならない。たとえば、最初の 1 回で範囲を 2 のべきにそろえてから半分ずつ減らす形は、回数が `c` だけで決まり、比較は `L(c)` 回である。`search_slice` の形（`while rem > 1` の後にもう 1 回比べる）は `⌈log2 (c − 1)⌉ + 1` 回で、`c − 1` が 2 のべきでないと 1 回多い（`c = 4` で 3 回対 2 回）ので使わない。`head` と `rest[i]` の選び分けは分岐のない選択にする。表現は変えない。境界検査のトラップの分岐が残る場合は、落とし穴のとおり扱う。
   - **案 B（小さいマップの単層表現）**: `rest` が空の間は、`head` に `SINGLE_LIMIT`（仮の名前。`MAX_CHUNK` の倍数で 1,024・2,048・4,096 を試す）エントリまで置く。満ちた `head` に入れるときに、先に `MAX_CHUNK` ずつの満ちたチャンクに分ける（Phase 2 の設計）。
   - **案 F（フェンス配列。キーを複写しない形）**: 各チャンクの最後のエントリをチャンクから外し、連続した `fences: Vec<Entry<'key, 'value>>` に置く（B+ 木の区切りのキーを親に置く形）。外側の探索は連続したフェンスのキーを分岐なしで探し、記述子の依存する読み出しがなくなる。挿入・削除・分割・併合・走査（チャンクの後にそのフェンス）・`invariants_hold` をすべて書き直す必要がある。drop の順序（キーの昇順。C12 の §8）を保つには、チャンクとそのフェンスを交互に解放する drop が要る（フィールドの順の drop では、チャンクの本体とフェンスが別々に解放され、昇順にならない）。保てない場合は意味の変更になるので、D1 で諮る。
3. **案 A を std に入れるか**: 案 A が `map_count` と `lookup_random` を 3 回の試行の幅を超えて速くし、他のワークロードを遅くしない場合だけ、`std/Map.tz`・`std/Set.tz` の `locate_slices` に入れる（D2）。表現も文書化された記述も変わらないので、承認は要らない。境界検査が残って分岐のない形にならない場合も、本チケットでは `src/ranges.rs`・`src/ranges_flow.rs` を変えず、その形のまま測ってこの条件で判断する（コンパイラの変更は別のチケットにする）。案 A だけで `map_count` が 3.3 ms 以下になれば、Phase 2 は要らない（S1 と同じく記録して閉じる）。
4. **Phase 2 の案の選び方**: 案 B が S2 に当たらなければ案 B、当たれば、案 F の計測（挿入の費用は今と同じで、探索だけ速くなる見込み）とともに、D1 の判断を仰ぐ。

### Phase 2: 内部表現の変更（D1 の承認の後。既定案は案 B）

案 B の規則（`Map` と `Set` に同じ規則を入れる。D4）:

- **定数**: `SINGLE_LIMIT`（名前は実装者が `UPPER_SNAKE_CASE` で決める）。値は Phase 1 の計測で決める（D3）。`MAX_CHUNK = 512` と `MERGE_LIMIT = 256` は、チャンクが 2 つ以上のときの規則として変えない。
- **不変条件**: I2 を「`rest` が空なら `head` は 1〜`SINGLE_LIMIT` エントリ、`rest` が空でなければ各チャンクは 1〜512 エントリ」に変える。I1・I3・I4 は変えない。I5（隣り合う 2 つの合計は 256 を超える）はチャンクが 2 つ以上のときだけ（今と同じ）。チャンクの数の上界 `c ≤ 2n/257 + 1` は保たれる。
- **挿入**（`add_entry`・`Set` の `add_key`）: `rest` が空で `head` が `SINGLE_LIMIT` 未満なら、`head` に `insert_at` する（分けない）。`rest` が空で `head` が `SINGLE_LIMIT` に満ちていれば、先に `head` を `MAX_CHUNK` ずつの満ちたチャンク（`SINGLE_LIMIT / MAX_CHUNK` 個。`split_off` で後ろから切り出す）に分け、そのあと今の規則（満ちたチャンクは半分に分けてから入れる。最後のチャンクの末尾なら新しいチャンクを始める）で入れる。
  - 位置の読み替え: `add_entry`・`add_key` は、分ける前に `locate`（または `beyond_last` の経路）が求めた `(0, offset)` を受け取る（`std/Map.tz:217-239`。`Map.change` の `:336` からも、`std/Set.tz:171` の `add_key` も同じ）。分けた後は、`offset < SINGLE_LIMIT` なら `(offset / MAX_CHUNK, offset % MAX_CHUNK)` に、末尾（`offset == SINGLE_LIMIT`）なら最後のチャンクの末尾に読み替えるか、分けた後に探し直す。
  - 容量: `split_off` は切り出した後ろの部分だけを新しい `Vec` にするので、分けた後の `head` には `SINGLE_LIMIT` 分の容量が残る（`SINGLE_LIMIT = 4,096` で 16 B のエントリなら、512 エントリに対して約 56 KiB が余る）。C12 の D5 は、満ちたチャンクの容量の倍化による 8 KiB の無駄を避けた。分けるときに `head` を作り直す（`MAX_CHUNK` の容量の `Vec` に移す）か、残る量を測って記録する。
- **昇順の追加**（`beyond_last` の経路）: `rest` が空なら、`head` が `SINGLE_LIMIT` に満ちるまで `head` に足す。満ちていれば上と同じく分けてから新しいチャンクを始める。
- **削除**: `rest` が空なら `head` から除くだけ（併合なし。今と同じ）。チャンクが 2 つ以上のときの併合（`shrink`）は今と同じ。併合で `rest` が空になった `head`（256 以下）は、以後 `SINGLE_LIMIT` まで伸びてよい。分けるのは `SINGLE_LIMIT` を超える挿入のときだけで、分けた後の満ちたチャンク（`SINGLE_LIMIT / MAX_CHUNK` 個）が 1 つに戻るには、隣り合う 2 つの合計が 256 以下になるまでの多くの削除が要るので、境目の近くで分割と併合を繰り返すことはない。
- **`Set.union`・`intersect`・`difference`**: 結果の大きさは併合が終わるまで分からない（`union` は最初のチャンクの容量を `left_count + right_count` から決め、`select` は `BULK_FILL` ずつのチャンクを作りながら進む。`std/Set.tz:359`・`:405-450`）。そこで、結果の上界（`union` は `left_count + right_count`、`intersect` は小さい方の大きさ、`difference` は左の大きさ）が `SINGLE_LIMIT` 以下なら、1 つのチャンク（単層）で作る。上界が `SINGLE_LIMIT` を超え、結果がそれを下回る場合は、今と同じく 384 ずつのまま（D4）にするか、最後に 1 つにつなぐ。どちらにしたかと理由を記録する。
- **`invariants_hold`**: 新しい I2 を検査する。
- **比較の回数の上界**: `rest` が空のマップのチャンク内の二分探索は、最大 ⌊log2 `SINGLE_LIMIT`⌋ + 1 回（1,024 で 11 回、2,048 で 12 回）になる。`tests/fixtures/map_set_chunks/Main.tz:123-127` の `lookup_bound`・`insert_bound`（今はチャンクの数だけから求める）を、最大のチャンクの大きさからも求めるように直し、C12 の §6 の導出を更新する。テストの目的（線形探索や余分な比較への退化を検出する）は変えない。
- **変えないもの**: レコードのフィールド（`head`・`rest`・`length`）は変えない。LLDB の `is_collection`（`scripts/lldb/tsuzuri_lldb.py:412` のフィールド名の判定）と natvis（`src/runtime/tsuzuri.natvis:64-107`）はチャンクを長さで読むので、変えずに済む。案 F を選んだ場合はフィールドが増えるので、両方を直し、`ci:full` を付ける。

## 実装手順

### Phase 1（承認不要）

1. **変更**: `benchmarks/ordered/Main.tz`。**内容**: `churn`・`set_churn` を足す（設計 1）。そのうえで、`std` を変える前のコンパイラで before を測る。**確認**: `target/release/tsuzuri build benchmarks/ordered -O3 -o target/scratch/PR54/ordered`、`target/scratch/PR54/ordered churn 1024` と `target/scratch/PR54/ordered set_churn 1024`（チェックサムと時間が出る）、専用の計測機で `node benchmarks/run-apps.mjs target/release/tsuzuri --metrics target/perf/PR54-before` と、各ワークロード × 大きさを 9 回ずつ交互に走らせた表を `target/perf/PR54-before/ordered.txt` に保存する。
2. **変更**: なし（`target/scratch/PR54/` の写しだけ）。**内容**: 案 A・案 B（1,024・2,048・4,096）・案 F の写しを作り、`map_count` と同じ手順の計測と、設計 1 のワークロードを測る。どの変種もチェックサムが同じであることを確かめる。結果の表と、計時の C のホストの内容と実行の手順（設計 2）をこのチケットに記録する。**確認**: 起票時の調査と同じ手順（`tsuzuri build <写しのディレクトリ> --emit object -O3 --cpu generic`、C のホストで 61 サンプル × 3）。
3. **変更**: `std/Map.tz`、`std/Set.tz`、`tests/map_set.rs`。**内容**: 案 A が設計 3 の条件を満たす場合だけ、`locate_slices` に入れる。外側の探索の境界検査が front end の IR から消えた場合は、PR45 のテスト（`tests/map_set.rs:311` の `map_change_and_branchless_binary_search_preserve_semantics_without_slice_traps`）と同じ形で、`locate_slices` の IR に `@llvm.trap(` がないことを検査に足す。**確認**: `cargo build`、`node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib -E 'test(/map_set|std_examples/)'`（`std_examples` は doctest の数を数えるだけで、実行しない）、`node tests/features.mjs target/debug/tsuzuri map_set map_set_chunks`（native と WASM の `-O0`・`-O3`）、`target/debug/tsuzuri test --doc std --filter Map -O0`（同じく `-O3`。`--filter Set` も）、`node benchmarks/run-apps.mjs target/debug/tsuzuri --quick --artifacts target/scratch/PR54/apps-a`（新しいディレクトリ）が書く `apps.optimized.ll`（`clang -O3`）と `apps.s` の `locate_slices`（`-O3` でも別の関数のまま、`bl` で呼ばれる）で、外側のループに `head` と `rest` の選び分けの分岐と境界検査の分岐がなく、残る条件分岐が `c` だけで決まるループの戻りだけであることを確かめる（`--emit llvm` の IR は最適化の前なので、PR45 の分岐のない `search_slice` も `br i1` のままである）。
4. **変更**: なし。**内容**: Phase 1 の after を測り、案 B・案 F の表とともに D1 の判断を仰ぐ（Phase 2 に進むか、どの案か、`SINGLE_LIMIT` の値）。案 A を入れた場合は、その before／after の表を完了報告の前半とする。**確認**: `node benchmarks/run-apps.mjs target/release/tsuzuri --metrics target/perf/PR54-phase1`、`node benchmarks/metrics.mjs report target/perf/PR54-phase1 --baseline target/perf/PR54-before`。

### Phase 2（D1 の承認の後）

5. **変更**: `std/Map.tz`、`std/Set.tz`。**内容**: 承認された案を入れる（既定案は案 B。設計の Phase 2）。`MAX_CHUNK` と `MERGE_LIMIT` の doc コメント、レコードの doc コメント（`std/Map.tz:3-5`、`std/Set.tz:1-3`）、`invariants_hold` の doc コメント（`std/Map.tz:468-477`、`std/Set.tz:490-499`）、`chunk_count` の doctest（`std/Map.tz:84-88`、`std/Set.tz:93-97`。600 エントリの昇順の挿入で 2 チャンクという前提が変わる）を新しい規則に合わせる。**確認**: `cargo build`、`node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib -E 'test(/map_set|std_examples|std_argument_order/)'`、`target/debug/tsuzuri test --doc std --filter Map -O0`（同じく `-O3`。`--filter Set` も。doctest を実行するのはこのコマンドだけで、`tests/std_examples.rs` は数を数えるだけである）。
6. **変更**: `tests/fixtures/map_set_chunks/Main.tz`、`tests/features.mjs`（`map_set_chunks` の case、:1548-1565）、`tests/map_set.rs`、`tests/map_set_chunks.rs`。**内容**: チャンクの数の期待値（`ascending`・`descending`・`middle_split`・`merge_after_removals`・`head_deleted`・`tail_deleted`・`set_algebra_chunks` と、Rust のテストの `chunk_count` の比較）を新しい規則で求め直し、`SINGLE_LIMIT` と `SINGLE_LIMIT + 1` の境目、単層から多層への分割、併合で単層に戻った後の伸長の case を足す。比較の回数の上界（設計の Phase 2）を直す。期待値は JavaScript の独立したモデル（`model_map`・`model_set`・`model_algebra`）と照合する。`tests/map_set.rs` の所有する値のテストのキーの数と、drop の順序の case はテスト計画のとおり。**確認**: `node tests/features.mjs target/debug/tsuzuri map_set map_set_chunks`、`node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib -E 'test(/map_set/)'`、macOS で `node tests/debugger.mjs target/debug/tsuzuri`（LLDB の表示が単層の大きな `head` でも正しいこと）。
7. **変更**: `benchmarks/run-apps.mjs`（結果の JSON の `note`。起票時の :358）。**内容**: Wave 0 の PX06 が書き分けた `note`（Tsuzuri はチャンクに分けたソート済みの配列、他の言語は平坦なソート済みの配列）を、Phase 2 の表現に合わせる（例: Tsuzuri は `SINGLE_LIMIT` 以下で単層のソート済みの配列、それを超えるとチャンクに分けた配列）。`note` の外の行、ワークロード、記録のキーは変えない（PX06 の D9 と同じ扱い）。`_perfs/README.md` の「同じ仕事で比べる。そろえられない差は結果の表に明記する」に従う。**確認**: `node --check benchmarks/run-apps.mjs`、`node benchmarks/run-apps.mjs target/release/tsuzuri --quick`。
8. **変更**: なし。**内容**: Phase 2 の after を測る。**確認**: `node benchmarks/run-apps.mjs target/release/tsuzuri --metrics target/perf/PR54-after`、`node benchmarks/metrics.mjs report target/perf/PR54-after --baseline target/perf/PR54-before`、`benchmarks/ordered` の表（手順 1 と同じ手順）を `target/perf/PR54-after/ordered.txt` に保存する。
9. **変更**: `docs/language/05-control-and-expressions.md`、`docs/architecture/03-frontend-and-types.md`、`README.md`（と Tsuzuri-Reference）。**内容**: 「ドキュメント」の節のとおり直す。**確認**: `node scripts/gen-docs.mjs`、`node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs`、Tsuzuri-Reference で `TSUZURI_BIN=<path/to/tsuzuri> TSUZURI_REPO=<path/to/Tsuzuri> node scripts/check-docs.mjs docs/stdlib/collections/map.md docs/stdlib/collections/set.md`。
10. **変更**: なし。**内容**: T2 を実行する。**確認**: `cargo clippy --workspace --all-targets -- -D warnings`、`node scripts/slot.mjs -- cargo nextest run --locked --workspace`、`node scripts/check-pr-ready.mjs`。

## テスト計画

- **性質テスト**: `map_set_chunks` の `model_map`・`model_set`・`model_algebra`（4 つのプロファイル）が、新しい規則でも JavaScript のモデルと一致し、`invariants_hold` が毎回真であること。`SINGLE_LIMIT` をまたぐ大きさ（`SINGLE_LIMIT - 1`・`SINGLE_LIMIT`・`SINGLE_LIMIT + 1`・`2 × SINGLE_LIMIT`）を含める。
- **境目**: 昇順・降順・中央への挿入で、`SINGLE_LIMIT` までは `chunk_count == 1`、`SINGLE_LIMIT + 1` で `MAX_CHUNK` ずつの満ちたチャンクに分かれること。併合で単層に戻った後に `SINGLE_LIMIT` まで伸びること。`SINGLE_LIMIT` に満ちた単層の `head` への挿入を、先頭・`MAX_CHUNK` の倍数の位置・その前後・末尾で行い、`Map.change` と `Set.insert` の経路でも同じに行う（分けた後の位置の読み替え。設計の Phase 2）。
- **比較の回数**: `comparison_bounds 32768` と `set_algebra_bounds 16384` が、直した上界で通ること。単層の大きな `head` を含む大きさでも 1 回あたりの上界を超えないこと。
- **NaN・借用**: `nan_query`・`nan_stored` のトラップと、`Map.at` の借用が生きている間の `insert` が `E1014` のままであること。
- **所有する値のリーク**: `tests/map_set.rs` の `owned_map_heavy_churn_leaks_zero_and_nan_traps_preserved` は 700 キーで分割を起こす前提（`:135` の注記）で、`SINGLE_LIMIT` が 1,024 以上だと分割を通らない。キーの数を `SINGLE_LIMIT` を超える数（たとえば `SINGLE_LIMIT + 300`）にし、単層から多層への分割、上書き、併合で単層に戻る削除、空にする削除を、所有する `string`・`Vec<string>` で通してリークが 0 件であること（`Set<string>` の半分も同じ）。
- **drop の順序**: `Drop` を持つ値で、`SINGLE_LIMIT` とチャンクの境目をまたぐマップを作って捨て、drop がキーの昇順であることを `tests/map_set.rs` で確かめる（nextest で `ci.yml` が実行する）。`tests/user_drop.mjs` は 3 エントリのマップで 2 つのチャンクにまたがらず、CI では `targets.yml` の fast バックエンドの parity でだけ走るので、これだけでは足りない。
- **doctest**: `chunk_count` の doctest（`std/Map.tz:84-88`・`std/Set.tz:93-97`）を含む std の doctest が、`tsuzuri test --doc std` で `-O0`・`-O3` に通ること。この機械のネイティブで走り、`--target` は取らない（`--target wasm32` は `E2000`）。CI では `targets.yml` の Documentation examples だけが実行する。
- **native と WASM**: `node tests/features.mjs target/debug/tsuzuri map_set map_set_chunks` が native と WASM の `-O0`・`-O3` で通ること（`std` の変更は共通の下降の入力を変えるので、AGENTS.md の条件に当たる）。
- **案 A**: 最適化の後の IR とアセンブリ（`run-apps.mjs --artifacts` の `apps.optimized.ll`・`apps.s`）で、`locate_slices` の外側のループに残る条件分岐が、`c` だけで決まるループの戻りだけであることを確かめて記録する。front end の IR で外側の探索の境界検査（`@llvm.trap(`）が消えた場合は、PR45 のテストと同じ形の検査を `tests/map_set.rs` に足す（残る場合は落とし穴のとおり記録する）。

## ドキュメント

- `docs/language/05-control-and-expressions.md:930-931`（`docs/language.md:4287-4288` の生成元）のチャンクの記述（「キーの昇順に並べた 1〜512 エントリのチャンクの列」「1 チャンク内の移動（最大 511 エントリ）」「チャンクが 512 エントリで満ちたら次のチャンクを始めます」）を、Phase 2 の規則に合わせる。単層のときの移動の上限（`SINGLE_LIMIT - 1` エントリ）を書く。計算量の $O(\log n)$ は変わらない。
- `docs/architecture/03-frontend-and-types.md:376-378`（`docs/architecture.md` の生成元。「各チャンクは 1〜512 エントリ」「チャンクの最後のキーに対する二分探索と、チャンク内の二分探索」「`Set.union` は…384 エントリずつの逆順のチャンクを作った後に反転します」）を直す。`Set.union`・`intersect`・`difference` が小さい結果を 1 つのチャンクで作ることも書く。案 A だけを入れた場合は、外側の探索が分岐のない形になったことだけを書く。
- `README.md:173`（順序付きマップ・セット）の「1〜512 エントリのチャンクの列」「1 チャンク内の移動（最大 511 エントリ）」を Phase 2 の規則に合わせる（AGENTS.md: README の機能の一覧を誤りにする変更は、同じ PR で README を直す）。案 A だけなら変えない。
- 生成は `node scripts/gen-docs.mjs` で行う（バッチトレインでは統合したブランチで 1 回。AGENTS.md の G70）。`docs/language.md`・`docs/architecture.md` を直接編集しない。`std` の `@complexity` を変えた場合は、生成される計算量の表も `gen-docs` で更新される。
- Tsuzuri-Reference の `docs/stdlib/collections/map.md`（:3、:113、:115-117 の「1〜512エントリごとの整列済みチャンク配列」「検索はチャンク末尾キーに対する二分探索とチャンク内二分探索の2段階」）と `docs/stdlib/collections/set.md`（:3、:103、:107）を、同じ PR で直す。Phase 1 の案 A だけなら、Reference の記述は正しいままである。
- 古い値と誤った記述（`docs/benchmarks.md:189` の `map_count` の行の 12.743 ms と「永続関数型チャンク B-Tree」、`benchmarks/run-apps.mjs:358` の「sorted-vector Map/Set … in every language」）は、Wave 0 の [PX06](_completed/PX06-measurement-records-config-notes-and-ledger-summary.md) が直す（PX06 の D9。値は書き換えずに出所を書き、誤った記述を「Tsuzuri はチャンクに分けたソート済みの配列、他の言語は平坦なソート済みの配列」に直す）。本チケットでは直さない。
- 本チケットの後の値（`benchmarks/results.md:121` の `map_count` と表の注記、`docs/benchmarks.md` の `map_count` の行の構造の記述）は、PW03 の締めくくりのコミットで Phase 2 の表現と after の値に合わせる（`docs/benchmarks.md` は G70 の共有ホットスポット）。`benchmarks/run-apps.mjs` の `note` は、Phase 2 で表現を変えた場合に本チケットが直す（実装手順 7）。

## 受け入れ条件

- [ ] Phase 1 の計測の表（案 A・案 B・案 F と写しのままの版、`map_count` と設計 1 のワークロード）がこのチケットに記録され、D1 の判断の材料になっていること。
- [ ] 案 A を入れた場合、表現と文書化された記述が変わらず、比較の回数の上界を満たし、`map_count` が before より 3 回の試行の幅を超えて速いこと。
- [ ] Phase 2 を行った場合、`map_count` の after が before より 3 回の試行の幅を超えて速く、`insert_random`・`remove_random`・`churn`・`set_churn` の退行がないか、退行の大きさと範囲が記録され、D1 で判断されていること。分けた後の `head` に残る容量の扱い（作り直したか、残る量）が記録されていること。
- [ ] `map_set`・`map_set_chunks` のスイートと `tests/map_set.rs`・`tests/map_set_chunks.rs` が、native と WASM の `-O0`・`-O3` で通ること。std の doctest（`tsuzuri test --doc std`。この機械のネイティブで `-O0`・`-O3`）が通ること。`invariants_hold` が新しい不変条件を検査すること。
- [ ] NaN のトラップ、`Map.at` の借用の規則、drop の順序（`SINGLE_LIMIT` とチャンクの境目をまたぐマップで確かめる）、所有する値のリークが 0 件であることが変わらないこと。
- [ ] 言語の文書の章の原稿、アーキテクチャの文書、`README.md`、Tsuzuri-Reference の `map.md`・`set.md` が実装と一致していること。
- [ ] before／after の比較表（PX01 の形式）が完了報告にあること。

## 落とし穴

- `map_count` のキーは 1,024 種なので、`SINGLE_LIMIT = 1,024` はこのベンチマークにちょうど合う。値は `map_count` ではなく、大きさを振った計測（`lookup_random`・`update_counter`・`insert_random`・`churn`・`set_churn` の 513〜4,096）で決め、その表を記録する（D3）。
- `SINGLE_LIMIT` を大きくすると、挿入・削除でずらすエントリが増える（`Entry<i64u, i64u>` は 16 B で、2,048 エントリの単層では 1 回に最大 32 KiB）。C12 の D3 の計測でも、チャンクの最大長を大きくするとランダムな挿入が遅くなった。挿入と削除の多いワークロードを必ず測る。
- フェンス配列をキーの写しで作ると、`Map.insert` には `Copy<'key>` の制約がないので、`string` などのキーで複写（確保）が要る。案 F は、最後のエントリをチャンクからフェンスへ動かす形（複写しない）に限る。
- `std/Map.tz` の `take_chunk`・`put_chunk` の「穴」の規則（C12 の設計 2）: 穴がある間に `chunk_of`・`chunk_total` を呼ばない。単層から多層へ分けるときも、穴を埋めてから `rest` に差し込む。
- `head` だけのマップでは `rest` が空で、`locate_slices` の外側の探索を飛ばす（PR45 の短絡）。案 B はこの短絡に依存して速くなる。短絡の条件を変えない。
- `Set` の `union`・`intersect`・`difference` は `from_chunks` でチャンクを作る。単層の規則を入れ忘れると、結果の `invariants_hold` は真でも、小さい結果が多層になり、探索が 2 段のままになる。
- `std` の doctest（`std/Map.tz:84-88`・`std/Set.tz:93-97` など）は `tsuzuri test --doc std` が実行する（`tests/std_examples.rs` は数を数えるだけ。`tests/std_examples.rs:1-6`）。この機械のネイティブだけで走り、`--target` は取らない。CI では `targets.yml` の Documentation examples だけが実行するので、`ci:targets` を付け、手元でも `-O0`・`-O3` で確かめる。doctest の期待値を変えるときは、言語の文書の「診断用の個数は実装の詳細で、将来の版で変わりえます」の記述と矛盾しないようにする。
- 案 A の外側の探索は `rest[i - 1]` と `chunk[chunk.length - 1]` を読み、どちらにも境界検査のトラップの分岐が残っている（現状と計測）。チャンクが空でないこと（I2）はデータの不変条件で、`src/ranges.rs` からは見えないので、書き方を変えても残りうる。PR45 は、ループの中のトラップの分岐が `csel` への変換を妨げたと記録している。分岐のない形にならない場合も、本チケットでは `src/ranges.rs`・`src/ranges_flow.rs` を変えない（コンパイラの変更は別のチケットにする）。その形のまま測り、速くならなければ D2 を入れない（S4）。
- `--emit llvm` の IR は最適化の前で、PR45 の分岐のない `search_slice` も `br i1` のままである。分岐の有無は `run-apps.mjs --artifacts` が書く `apps.optimized.ll`・`apps.s` で確かめる。`-O3` でも `locate_slices` は別の関数のまま（`bl` で呼ばれる）なので、その関数の本体を見る。
- `add_entry`（`insert` と `Map.change` から）と `Set` の `add_key` は、分ける前の `locate` の位置を受け取る。単層の `head` を分けた後は、その位置を読み替えるか探し直す（設計の Phase 2）。読み替えを忘れると、誤ったチャンクに入れて昇順が崩れる。
- 写しでの試作では、std だけの `Vec` の内部関数（`Vec.__insert_at` など）を公開の関数に置き換えるので、絶対値は std の `Map` と違う。変種どうしの比較だけに使い、std に入れた後に測り直す。

## 対象外

- キーと値を別の配列にする表現（SoA。平坦な SoA の試作は 2.9 ms）。案 B・案 F より大きい表現の変更で、別のチケットにする。
- `MAX_CHUNK` をすべてのマップで大きくすること（C12 の D3 の計測と、挿入の費用の増加）。
- 参照カウントや構造の共有の導入（`docs/language.md:2192` の所有の規則の変更）。
- `HashMap`・`HashSet`・`Vec` の変更。
- `src/ranges.rs`・`src/ranges_flow.rs` の境界の証明の拡張（案 A で要る場合は別のチケットにする）。
- PM21 の FBIP のセルの再利用（再帰する共用体のセルが対象で、`Vec` のチャンクには当たらない）。

## 決定事項

- **D1（要承認）**: `Map`・`Set` の内部表現の変更（Phase 2）。
  - 既定案: 案 B（小さいマップの単層表現）。`rest` が空の間は `head` に `SINGLE_LIMIT` エントリまで置き、超えるときに `MAX_CHUNK` ずつのチャンクに分ける。レコードのフィールドは変えない。
  - 代案: 案 F（各チャンクの最後のエントリを、複写せずに連続した `fences` へ動かす）。挿入の費用を今と同じに保てるが、ほぼすべての操作とデバッガの表示を書き直す。案 B が停止条件 S2 に当たる場合に、計測とともに諮る。
  - 変わるもの: PR45 の停止条件 S2 の前提（600 エントリの昇順の挿入で 2 チャンク）、`chunk_count` の値、言語の文書・`README.md`・Tsuzuri-Reference のチャンクの記述。`MAX_CHUNK = 512` は、チャンクが 2 つ以上のときの上限として残す。
  - C12 の判断の見直し: C12 の D1 は「平らな `Vec` とチャンクの 2 形式を大きさで切り替える」案を、コードが 2 倍になるとして退けた（`_features/_completed/C12-ordered-map-set-chunked.md:710`）。案 B はレコードとチャンクの規則を共有し、足すのは単層の `head` を分ける経路と、集合演算の単層の結果だけなので、この判断の見直しとして諮る。C12 の D3 の `MAX_CHUNK` の振りは PR38・PR45 より前の計測なので、Phase 1 の表で測り直した値を添える。
- **D2（既定案。承認不要の判断の記録）**: Phase 1 の案 A（外側の探索の分岐の除去）は、既定の生成 IR（`Map`・`Set` を使うプログラムの探索のコード）を変えるが、表現と文書化された記述を変えないので、承認なしで入れてよい。計測で効果を確かめられた場合だけ入れる。
  - 理由: PR38 の Phase 1（`std/Map.tz`・`std/Set.tz` の内部の高速化は、公開仕様の変更がないので承認不要）と、PR45 の分岐のない内側の探索、PR13・PR17 の前例（観測できる意味を変えない内部の下降）に倣う。
- **D3（既定案）**: `SINGLE_LIMIT` は、Phase 1 の大きさを振った計測で、探索の得と挿入・削除の損が釣り合う値を `MAX_CHUNK` の倍数から選ぶ。`map_count` の値だけでは決めない。
- **D4（既定案）**: `Set` にも同じ規則を入れ、`union`・`intersect`・`difference` の結果が `SINGLE_LIMIT` 以下なら単層で作る。
  - 理由: `Map` と `Set` は同じ構造を共有し（C12）、文書も同じ記述を持つ。ずらすと、同じ大きさのコンテナで探索の段数が異なる。
- **D5（既定案）**: ベンチマークの記述のデータ構造の違い（Tsuzuri はチャンクに分けたソート済みの配列、他の言語は平坦なソート済みの配列）は、Wave 0 の PX06 が書く（PX06 の D9）。Phase 2 で表現を変えた場合は、本チケットが `benchmarks/run-apps.mjs` の `note` を新しい表現に合わせ（実装手順 7）、`docs/benchmarks.md`・`benchmarks/results.md` の記述は PW03 の締めくくりで after の値とともに直す。
  - 理由: `_perfs/README.md` の「同じ仕事で比べる。そろえられない差は結果の表に明記する」。`docs/benchmarks.md` は G70 の共有ホットスポットで、統合したブランチでだけ直す。
- **D6（既定案）**: Phase の分け方。
  - Phase 1（計測・写しの試作・案 A）は承認なしで進める。Phase 2 は D1 の承認の後に、Phase 1 の表で選んだ案だけを行う。D1 が承認されない場合は、Phase 1 の結果を記録して閉じる。
  - コミット: Phase 1 と Phase 2 を同じトレインで行う場合は、本チケットの 1 つの自己完結したコミットにまとめる（G70）。D1 の判断がトレインの PR の前に出なければ、Phase 1 だけを本チケットのコミットにして閉じ、Phase 2 は承認の後に新しいチケットで扱う（Phase 1 の表と、本チケットの設計の Phase 2 を引き継ぐ。PW03 の D2 で別のトレインにしてよい）。
