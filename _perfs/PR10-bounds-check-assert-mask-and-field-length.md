# PR10: `ranges.rs` の境界検査除去の拡張（`assert` ガード・定数ビットマスク `& C`・レコード内不変長配列フィールド）

| 項目 | 内容 |
| --- | --- |
| ID | PR10 |
| 分類 | 実行速度（フロントエンド境界検査除去・表引きカーネル） |
| 優先度 | P1（ハッシュ表・Huffman 表・DP 表など表引き中心のホットループに広く効く） |
| 規模 | M |
| 依存 | [F12](../_features/_completed/F12-bounds-check-elimination.md), [PR02](_completed/PR02-integer-ranges.md), ([PR09](PR09-collection-length-nonnegative-facts.md)) |
| 後続 | – |
| 関連 | [D18](../_features/D18-unaligned-byte-word-load-store.md), [F17](../_features/F17-array-cache-prefetch-hints.md) |
| 状態 | todo |
| 起票 | 2026-12-06（`roc-deflate` を参考にした DEFLATE 実装と `libdeflate` v1.25 の比較検証・ARM64 逆アセンブルから起票） |
| 承認 | 不要（トラップの有無・種類・位置を一切変えない健全な証明規則の追加。既存規則の緩めは行わない） |
| 改善する劣位 | `tab[hash & 0x7FFF]`、`table[(bitbuf & mask) as i64]`、`st.tab[slot0]`（`ref mut` レコード内の長さ不変配列フィールド）、および `assert (tab.length >= 65536)` 以降の添字に境界検査が残り、ハッシュ探索や Huffman 復号のホットループで毎反復 `cmp + b.hs` が発生する |
| 主な影響ファイル | `src/ranges.rs`, `src/ranges_intervals.rs`, `src/interval.rs`, `src/llvm/emitter_expr.rs`, `tests/bounds_checks.rs`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/bounds_shapes`, `benchmarks/control`, ハッシュ表プローブ・Huffman 表引きの小規模ベンチマーク（native `-O3`・`-O0` および WASM `-O3`） |

## 目的

[F12](../_features/_completed/F12-bounds-check-elimination.md) が導入した `src/ranges.rs` の境界検査除去（`RangeFacts::index_in_bounds`）を拡張し、実際のバイナリ処理・表引きカーネルで頻出する以下の 3 パターンをトラップの意味論を保ったまま静的に証明できるようにする。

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

## 設計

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

- [ ] `assert (tab.length >= N)` 以降のマスク添字 `tab[h & (N-1)]`、`ubyte as i64` 添字、`ref mut` レコード内配列フィールド（全体置換なし）の境界検査が安全に除去される。
- [ ] 配列全体の再代入・`ref mut [T]` 経由の変更・境界ぎりぎりの負例で境界検査が誤って消えないことをテストで検証している。
- [ ] native / WASM（`-O0` / `-O3`）の全テストと `@no_trap`・`kg` テストが通過し、IR 出力が決定的である。

## 対象外

- 利用者が境界検査を強制無効化する `unchecked` API やコンパイラフラグの追加（`AGENTS.md` および `_features/README.md` の非採用方針）。
- 複雑な多面体解析や SMT ソルバーによる境界検査除去（`tsuzuri prove` とは分離を保つ）。
