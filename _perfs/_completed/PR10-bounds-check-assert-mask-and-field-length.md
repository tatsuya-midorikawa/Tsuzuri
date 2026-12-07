# PR10: `ranges.rs` の境界検査除去の拡張（`assert` ガード・定数ビットマスク `& C`・レコード内不変長配列フィールド）

| 項目 | 内容 |
| --- | --- |
| ID | PR10 |
| 分類 | 実行速度（フロントエンド境界検査除去・表引きカーネル） |
| 優先度 | P1（ハッシュ表・Huffman 表・DP 表など表引き中心のホットループに広く効く） |
| 規模 | M |
| 依存 | [F12](../../_features/_completed/F12-bounds-check-elimination.md), [PR02](PR02-integer-ranges.md), ([PR09](PR09-collection-length-nonnegative-facts.md)) |
| 後続 | [F19](../../_features/_completed/F19-simd-bitmask-reduction-and-bounds.md), [PR14](../PR14-const-array-length-facts-and-static-indexing.md) |
| 関連 | [D18](../../_features/_completed/D18-unaligned-byte-word-load-store.md), [F17](../../_features/_completed/F17-array-cache-prefetch-hints.md) |
| 状態 | done |
| 起票 | 2026-12-06（`roc-deflate` を参考にした DEFLATE 実装と `libdeflate` v1.25 の比較検証・ARM64 逆アセンブルから起票） |
| 承認 | 不要（トラップの有無・種類・位置を一切変えない健全な証明規則の追加。既存規則の緩めは行わない） |
| 改善する劣位 | `tab[hash & 0x7FFF]`、`table[(bitbuf & mask) as i64]`、`st.tab[slot0]`（`ref mut` レコード内の長さ不変配列フィールド）、および `assert (tab.length >= 65536)` 以降の添字に境界検査が残り、ハッシュ探索や Huffman 復号のホットループで毎反復 `cmp + b.hs` が発生する |
| 主な影響ファイル | `src/ranges.rs`, `src/ranges_intervals.rs`, `src/interval.rs`, `src/llvm/emitter_expr.rs`, `tests/bounds_checks.rs`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/bounds_shapes`, `benchmarks/control`, ハッシュ表プローブ・Huffman 表引きの小規模ベンチマーク（native `-O3`・`-O0` および WASM `-O3`） |

## 目的

[F12](../../_features/_completed/F12-bounds-check-elimination.md) が導入した `src/ranges.rs` の境界検査除去（`RangeFacts::index_in_bounds`）を拡張し、実際のバイナリ処理・表引きカーネルで頻出する以下の 3 パターンをトラップの意味論を保ったまま静的に証明できるようにする。

1. `assert (cond)` の後続スコープへの条件事実（`guards` と区間絞り込み）の伝播。
2. 定数ビットマスク添字（`expr & C`、`((x & C) <<< K)` や符号なし整数からのキャストを含む）の上界 `[0, C]` と、既知長・`assert` 下界配列との照合。
3. 配列自体を再代入しない `ref mut` レコードの配列フィールド（例: `st.tab[i]`）の `.length` 不変性。

## 現状

- `src/ranges.rs` の `RangeFacts::index_in_bounds` は現在、添字式が `TypedExprKind::Local`（`i64`）または定数整数リテラルであり、配列式が変更されない単一ローカル（`stable`）の場合に限定されている。
- `src/interval.rs` には既に `bit_and` の区間解析が実装されているが、`index_in_bounds` から参照されておらず、また `TypedExprKind::Call(Builtin::Assert, [cond])` を `enter_condition` 相当で後続文へ伝播する経路がない。
- `roc-deflate` 相当の DEFLATE 実装を ARM64（`-O3`）で逆アセンブルしたところ、以下の箇所で不要な境界検査が残存していた：
  - `CompressFast`: `st.tab[slot0]`（`slot0 = (nh & 0x7FFF) <<< 1`）と `st.freqs_litlen[lit]`（`lit = (seq & 0xFF) as i64`）。ループ内で別関数を呼ぶと LLVM が `ref mut FastState` 経由の配列長の不変性を失い、`cmp + b.hs` が毎リテラルで実行されていた。
  - `Inflate`: `litlen_table[(bitbuf & litlen_mask_u) as i64]`（入口で `assert (litlen_mask >= 0 && litlen_mask < litlen_table.length)` を表明しても、符号なしビット積と `as i64` を挟むため毎シンボルに境界検査が残存）。
  - `CompressOptimal.find_min_cost_path`: `cost_literal[literal]`・`cost_offset_slot[slot]` 等で入口 `assert` がないと全参照に境界検査が残り、あっても一部のインデックス計算で残存。

## 仕様（案）

- 以下の 3 規則を `RangeFacts` に健全に追加する（証明できない場合は従来どおり境界検査を残す）：
  1. **`assert` ガードの伝播**: ブロック内の文 `assert (cond)` が通過した後の同一ブロック内の後続文では、`if cond then ...` の `then` 枝と同じ条件事実（`enter_condition`）を有効にする（対象のローカルが再代入・`ref mut` 借用された時点で無効化）。
  2. **定数マスク・非負区間添字**: `index` 式が静的解析で非負区間 `[0, high]`（例: `x & C`、`u8 as i64`（`[0, 255]`）、`(x & C) <<< K`、`((x & C) + D)` でオーバーフローなし）に収まり、対象配列 `array` の長さが定数長または `assert`/`if` で `array.length > high`（あるいは `array.length >= high + 1`）と証明済みなら `index_in_bounds` を `true` にする。
  3. **要素更新のみの配列・レコード内配列フィールドの長さ不変性**: `[T]` は要素への代入（`arr[i] = v`、`Array.write` 等）や排他スライス `ref mut arr[..]` では長さが変わらない。配列束縛・`ref mut [T..]`・および配列フィールド全体を再代入しないレコード経路（`st.tab`）を「長さ安定（length-stable）」として扱い、`assert (st.tab.length >= N)` の事実をループ内の他関数呼び出し（`st` 自体を書き換えない、または `st.tab` 全体を再代入しない範囲）を跨いで保持する。
- 従来の `NODE_BUDGET`（65,536）と非再帰走査を保ち、解析コストを線形に抑える。
- トラップが発生しうる入力では 1 件たりとも境界検査を削らない。
- 規則 3 の「ループ内の他関数呼び出し」は、`st` を可変で貸さない呼び出しを指す（委任で決定。下の「決定事項」の D3）。`ref mut st` を受け取る関数の呼び出しは、関数間の要約がない限り `st.tab` 全体の置き換えを否定できないので、その関数の `st` の事実を使わない。
- 規則 2 には、定数のマスクのほかに、`assert (m >= 0 && m < table.length)` で守った不変のローカル `m` でのマスク（`table[(bits & (m as i64u)) as i64]`。「現状」の `Inflate` の形）を含める（委任で決定。D4）。

## 決定事項（実装時、委任で決定）

- D1: 流れに沿った証明は、`ranges::analyze` の中で本体を emitter と同じ評価順に 1 回歩いて求め、証明した添字式をその式のアドレスで `RangeFacts::proven` に記録する（`src/ranges_flow.rs`）。emitter・効果の要約（`@no_trap`）・知識グラフの 3 つの歩行にそれぞれ `assert` の扱いを足す案は採らない。理由: 3 つは同じ本体の同じ添字に `index_in_bounds` を問うだけになり、判定が食い違う余地がない。`src/llvm/emitter_expr.rs` を変えずに済む（並行する lane と衝突しない）。アドレスは問われる本体そのものから取るので、emitter が別の本体（特殊化の複製など）を出すときも、その本体の `analyze` が同じ本体を歩く。
- D2: 区間は PR02 の `ranges_intervals.rs` を使い、この歩行専用に 2^20 ステップの予算を与えて、`TSUZURI_RANGE_FLAGS` のモードによらず求める。旗（`nsw`／`nuw`）は従来どおりモードだけが決める。理由: 既定の `off` で検査が消えなければ効果がなく、モードで消える検査が変わると `-O0`／`-O3`・native／WASM の判定の一致を保ちにくい。配列の添字を持たない関数は歩かない（`Scan::indexes`）。
- D3: 長さの安定は関数全体で流れに依存せず判定する。ローカルの全体の代入・可変借用は `stable` から外し（従来どおり）、フィールド全体の代入・可変借用はその経路を `replaced` に記録し、その経路を接頭辞に持つ配列だけを不安定とする。要素への書き込み（`Index`・`ListTail`・`UnionPayload` を経る場所）は何も不安定にしない。設計 1 の `length_stable` の集合と設計 2 の `BTreeMap<Target, u64>` は、この 2 つと、`guards` と同じ内側が後ろのスコープ付きの `Vec<(Target, u64)>`（`min_lengths`）で実装した。
- D4: 守られた変数でのマスク（記号的な上界）を規則 2 に足す。`x & y` は `y` の符号ビットが 0 なら `x` によらず `[0, y]` に入り、64 bit 以上の整数型への `as` は `[0, 2^63)` の値を変えないので、守り `0 <= m < len` の `m` まで `let` の写し・`as`・`&` をたどれれば健全。
- D5: `@requires` の検査（`Builtin::ContractRequires`）も `assert` と同じく後続の文の事実にする。どちらも偽ならトラップし、型付き IR にあれば必ず生成される（契約の有無は解析の時点の `ContractMode` が決める）。
- D6: R5 の守りの `0 <= i` は、同じ条件の `i >= 0` のほかに、区間（前の `assert` や外側の条件の絞り込み）が示す下限でもよいとした（`assert (i >= 0)` と `assert (i < xs.length)` を分けて書く形）。

## 設計

（実装は「決定事項」の D1〜D3 のとおり。下は起票時の案）

1. `src/ranges.rs` の `Scan` を拡張し、`stable`（値も長さも不変）とは別に「長さ不変（`length_stable`）」なローカル／フィールド経路を保守的に収集する（`arr[i] = v`・`Array.write`・排他スライス作成は長さを変えないが、配列全体への代入 `arr = ...` や `ref mut [T]`（配列全体の排他参照）への貸出は長さを変えうるため除外）。
2. `RangeFacts` に `min_lengths: BTreeMap<Target, u64>`（`assert (a.length >= C)`・`if a.length > C`・静的定数配列長から導く下界）を追加し、ブロック内の `assert` 文を通過した後にスコープ終了まで有効化する。
3. 添字式の非負上界を `src/interval.rs` の `Interval`（`bit_and`・`cast`・シフト・加算）で評価し、`0 <= low && high < min_length` のときだけ `index_in_bounds` を `true` にする。
4. `src/effects.rs`（`@no_trap`）および `src/kg/sites.rs`（`bounds_check` の `proven` 記録）との整合性を確認する。

## テスト計画

- `tests/bounds_checks.rs` に以下のポジティブ・ネガティブ（境界外トラップ保持）テストを追加する：
  - `assert (tab.length >= 65536)` + `tab[h & 0xFFFF]`（検査消去）と `tab.length == 65535` での `assert` トラップ。
  - `u8 as i64` による 256 要素テーブル参照（検査消去）と 255 要素テーブルでの範囲外トラップ。
  - `ref mut Record` 内配列フィールドの要素更新ループでの長さ不変性と、フィールド全体置換後の再検査（健全性テスト）。
  - `assert` 後に配列変数が再代入された場合に事実が無効化される負例テスト。
  - `@no_trap` と `kg` の `bounds_check` 出力への影響確認。
- 既定ベンチマーク（`benchmarks/bounds_shapes`・`benchmarks/control`）と表引きカーネルで `-O3` の実行時間・残存 `brk`/比較命令数を前後計測する。

## 受け入れ条件

- [x] `assert (tab.length >= N)` 以降のマスク添字 `tab[h & (N-1)]`、`ubyte as i64` 添字、`ref mut` レコード内配列フィールド（全体置換なし）の境界検査が安全に除去される。
- [x] 配列全体の再代入・`ref mut [T]` 経由の変更・境界ぎりぎりの負例で境界検査が誤って消えないことをテストで検証している。
- [x] native / WASM（`-O0` / `-O3`）の全テストと `@no_trap`・`kg` テストが通過し、IR 出力が決定的である（この lane では対象のテストを実行した。ワークスペース全体の `cargo nextest` はバッチトレインの統合ブランチで実行する）。

## 対象外

- 利用者が境界検査を強制無効化する `unchecked` API やコンパイラフラグの追加（`AGENTS.md` および `_features/README.md` の非採用方針）。
- 複雑な多面体解析や SMT ソルバーによる境界検査除去（`tsuzuri prove` とは分離を保つ）。

## 実装と検証（2026-12-07）

仕様の 3 規則と、「決定事項」の D1〜D6 を実装した。

### 実装

- `src/ranges.rs`: 配列を `Target`（ローカルと、そこからのレコードのフィールドの経路）で表し、`below_length`・`guards`・`length_root` などを `Target` にした。`Scan::mutate` は、場所が要素の中（`Index`・`ListTail`・`UnionPayload` を経る）なら何も不安定にせず、フィールドの経路なら `replaced` に、ローカル自体なら従来どおり `unstable` に記録する。`length_stable`・`min_length`・`array_target` を足し、`enter_condition` は区間の絞り込みを先に行って、守りの `0 <= i` に区間の下限も使い、長さの下限（`length_term`）を `min_lengths` に積む（`Entered::lengths` で戻す）。`index_in_bounds` は `proven` にある添字式か、従来の規則（`local_proof`）で判定する。`root` は `target` になり、参照の `Dereference` だけをたどる（`ref mut [T]` の参照も配列として扱う）。
- `src/ranges_flow.rs`（新規）: `prove` が本体を評価順に、再帰しない作業スタックで 1 回歩く。`if` の then 枝・ブロックの `assert`／`@requires` の束縛の後（`Open`／`Close` でブロックの終わりまで）・`let` の値と `for` のカウンターの区間を積み、添字ごとに `local_proof`、守られたマスク（`masked`）、区間と長さの下限（`interval`・`min_length`）で判定する。ラムダの本体は歩かない。
- `src/ranges_intervals.rs`: `interval` を試験専用から `pub(super)` にした。`src/kg/mod.rs`: `sites` を `pub(crate)` にし、`called_builtin` を `assert` の判定に使う。
- `src/llvm/emitter_expr.rs`・`src/effects.rs`・`src/kg/sites.rs` は変えていない（同じ `index_in_bounds` を問う）。

### 検証

- `cargo test --locked --lib ranges::`: 20 件成功（新規 5 件: `asserts_prove_the_rest_of_their_block`・`masks_and_narrow_casts_prove_indices_below_a_known_length`・`a_guarded_mask_bounds_what_it_masks`・`array_fields_keep_their_length_until_replaced`・`element_writes_keep_an_array_length`。各行を区間ありとなしの両モードで同じ判定になることも確かめる）。
- `cargo nextest run --locked --test suite_numeric bounds_checks::`: 10 件成功（新規 3 件: 証明で検査が消える 4 形、検査が残る 6 形（短い `assert`・255 要素の表・可変で貸したフィールド・置き換えたフィールド・`assert` の後の再代入・`m >= 0` のないマスク）、`llvm.assume`・`!range` を足さないこと。native と WebAssembly の trap サイトの一致と IR の決定性も確かめる）。`suite_numeric` 全体も実行した（下の「T1 の全体」）。
- `effects_trap::masks_lengths_and_array_fields_prove_indices`（新規、`@no_trap`）、`kg::trap_sites_proven_by_asserts_and_masks`（新規、知識グラフの `bounds_check` の `proven`）: 成功。変更前に、関連する `bounds_checks`・`control`・`effects_trap`・`effects_summary`・`effects_attributes`・`kg`・`extern_ref_mut`・`range_family`・`trap_locations`・`integer_ranges` の 170 件も成功（`effects_trap` のコーパスの検査は、IR に残る論理トラップがすべて効果の要約の `trap` サイトにあることを確かめる）。
- `node tests/features.mjs target/debug/tsuzuri bounds_checks`（native と WASM の `-O0`／`-O3`）: 59 件成功（28 → 59。`TSUZURI_RANGE_FLAGS=proven` でも成功）。期待値は JavaScript の BigInt で独立に計算した。`trapKind: "index out of bounds"` を足し、残した検査と前提の `assert`（`assertion failed`）のトラップの種別も確かめる。`in_place_writes`（85）・`mutable_slices`（49）・`fixed_arrays`（23）・`array_bulk`（20）・`slices`（11）・`borrowed_records`（59）・`param_facts`（118）も成功。
- `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings`、`cargo clippy -p tsuzuri --lib --tests --test suite_numeric --test suite_types --test suite_tooling -- -D warnings`、`node scripts/gen-docs.mjs --check`: 成功。
- Tsuzuri-Reference: `check-docs.mjs` で変更した 3 ページ（16 例、native の `-O0`／`-O3` で 30 回の実行）が成功。

### 計測（Apple M1 Max、Apple Clang 21、`--release` のコンパイラ。前は PR09 の木の release ビルド、後はこの木）

- 計測した時間帯は他の作業が同じ機械で動いていた（load average 90〜155）。時間は交互に実行した 10 標本の最小値と中央値。
- `benchmarks/table_lookup`（今回追加。4 MiB の乱数のバイト列に、`ref mut` のレコードの 2 つの配列フィールドへのバイトの計数と 15 bit のハッシュの挿入（`compress`）、ホストの 4096 要素の表を守ったマスクで引く復号（`decode`）。`compress`・`decode` を IR で `noinline` にして単独の関数として測る）native `-O3`: 9.291 ms → 9.146 ms（最小、−1.6%。中央値 9.379 → 9.211 ms、−1.8%）。チェックサムは同じ。Clang `-O3` の後の IR で、検査の分岐（`llvm.trap` の塊への `br i1`）は `compress` 3 → 2・`decode` 2 → 1（残りは `assert` の 2 項と 1 項）。AArch64 の asm で、`compress` のループに残っていた `freqs[b]` の `cmp`＋`b.hi` が消え、LLVM がループを 4 回展開する（`compress` の命令数 55 → 140、`brk` 2 → 1）。
- 同 wasm32 `-O3`（Clang の後の IR、`noinline`）: 検査の分岐は `compress` 6 → 2・`decode` 2 → 1。ドライバーが作る `.wasm`（`compress`・`decode` は `tz_run` へ inline される）を Node.js 20 の V8 で測ると 11.783 ms → 11.589 ms（最小、−1.6%。中央値 12.049 → 12.036 ms で差は雑音の範囲）。`.wasm` は 3,574 → 3,659 バイト。
- inline された形（ドライバーの `--emit object -O3`）では、状態の欄がレジスターに載り、LLVM が `compress` の検査を自分で消す（前後とも）。差は、ホストの表を引く `decode` の検査だけ。
- `benchmarks/bounds_shapes`・`control`・`length_facts`: `-O3` と `-O0` の object の `__text`、`--emit llvm -O3` の IR が前後で同じ（`llvm.trap` の数も同じ）。`benchmarks/apps`: IR の `llvm.trap` 274 → 272、`-O0` の `__text` 136,752 → 136,692 バイト、`-O3` の `__text` は同じ（21,644 バイト）。
- ビルドの CPU 時間（`benchmarks/apps` の `--emit llvm -O0`、user + sys、5 回）: 中央値 0.28 s → 0.28 s。有意な差はない。
- x86_64 の速度は実機がなく未計測。

### 更新した文書

- `docs/architecture/03-frontend-and-types.md`: 「境界検査の省略」に PR10 の流れに沿った証明（歩行・事実・2 つの規則・健全性・`@no_trap` と知識グラフとの一致）と、配列の安定（`Target`・`replaced`・要素の書き込み）を書き、解析対象外の一覧と検証のコマンドを直した。「整数の範囲証明（PR02）」に、`assert` の絞り込みは添字の証明だけが使うことを足した。
- `docs/architecture/04-ownership-and-lowering.md`: 狭い型の添字が区間で証明できること。
- `docs/architecture/01-overview-and-principles.md`: モジュール表の `src/ranges.rs` の行と、`src/ranges_flow.rs` の行。
- `docs/language/05-control-and-expressions.md`: `.length` の段落の後に、境界検査を省ける添字（F12 と PR10）と条件。
- Tsuzuri-Reference: `docs/stdlib/collections/array.md`（境界検査の除去の段落と実行例）、`docs/expressions/contracts-and-attributes.md`（`@no_trap` の許可の表）、`docs/overview/design-philosophy.md`（証明付き境界検査の項）。
- `docs/benchmarks.md`・`_perfs/README.md` はバッチトレインの統合で更新する。

### 変更したファイル

- コンパイラ: `src/ranges.rs`、`src/ranges_flow.rs`（新規）、`src/ranges_intervals.rs`、`src/kg/mod.rs`
- テスト: `tests/bounds_checks.rs`、`tests/effects_trap.rs`、`tests/kg.rs`、`tests/features.mjs`、`tests/fixtures/bounds_checks/Main.tz`
- 計測: `benchmarks/table_lookup/Main.tz`、`benchmarks/table_lookup/bench.c`（新規）
- 文書: `docs/architecture/01-overview-and-principles.md`、`docs/architecture/03-frontend-and-types.md`、`docs/architecture/04-ownership-and-lowering.md`、`docs/language/05-control-and-expressions.md`
- チケット: `_perfs/PR10-bounds-check-assert-mask-and-field-length.md`（`_perfs/_completed/` へ移動）
