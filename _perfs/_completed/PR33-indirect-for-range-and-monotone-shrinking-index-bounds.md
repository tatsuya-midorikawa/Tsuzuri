# PR33: 非ゼロ変数範囲 `for idx in beg ..< fin`（CSR 走査）と単調縮小添字 `(i - 1) >>> K`（ヒープ／木構造）の境界検査除去

| 項目 | 内容 |
| --- | --- |
| ID | PR33 |
| 分類 | 実行速度（フロントエンド境界検査除去：疎グラフ CSR／部分範囲ループとヒープ・木構造の単調縮小添字） |
| 優先度 | P1（CSR グラフ探索・疎行列演算・4 分／2 分ヒープのホットループに残存していた境界検査を静的に消去し、Safe Rust との残り約 4.5% 差を埋める） |
| 規模 | M |
| 依存 | [F12](../../_features/_completed/F12-bounds-check-elimination.md), [PR02](PR02-integer-ranges.md), [PR09](PR09-collection-length-nonnegative-facts.md), [PR10](PR10-bounds-check-assert-mask-and-field-length.md) |
| 後続 | – |
| 関連 | [PR15](PR15-loop-slack-margin-bounds-proofs.md), [PR24](../PR24-dynamic-bitmask-else-branch-and-string-vec-bounds.md), [C22](../../_features/_completed/C22-priority-queue-four-ary-heap.md), [A20](../../_features/_completed/A20-effect-summary-and-checked-attributes.md) |
| 状態 | done |
| 起票 | 2026-12-07（`langs-bench-dijkstra` 最速 CSR＋4 分ヒープ実装の `-O3` LLVM IR 精査と `src/ranges.rs`・`src/ranges_flow.rs` の未証明パターン特定から起票） |
| 承認 | 不要（トラップの有無・種類・評価順序を一切変えない健全な範囲証明規則の追加） |
| 改善する劣位 | ① `src/ranges.rs` の `half_open_loop_kind` が `0 ..< xs.length`（始点リテラル `0`・終端 `xs.length`）しか扱えず、CSR やスライス窓の `for idx in beg ..< fin` で毎回境界検査が残る点、② `sift_up` 等の単調縮小添字 `p = (i - 1) >>> K`（`0 < i < data.length`）が `let mut` 変更で棄却され毎段 2 回の `@llvm.trap` 分岐が残る点 |
| 主な影響ファイル | `src/ranges.rs`, `src/ranges_flow.rs`, `src/ranges_intervals.rs`, `tests/bounds_checks.rs`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | CSR グラフ探索（Dijkstra / BFS）・疎行列 CSR 積・4 分ヒープ `PriorityQueue`（[C22](../../_features/_completed/C22-priority-queue-four-ary-heap.md)）の残存 `@llvm.trap` 数と `-O3` 実行時間（native / WASM） |

## 目的

既存の境界検査除去チケット群（[PR10](PR10-bounds-check-assert-mask-and-field-length.md) の定数マスクと `assert`、[PR15](PR15-loop-slack-margin-bounds-proofs.md) の `pos + K <= xs.length` 前進スラック証明、[PR24](../PR24-dynamic-bitmask-else-branch-and-string-vec-bounds.md) の動的ビットマスク `x & mask`・`else` 枝・`Vec` 対応）がいずれも対象としていない、**グラフ・数値線形代数・木／ヒープデータ構造の 2 大頻出ループパターン**を静的に範囲内証明し、`unsafe` を導入せずに Safe Rust 同等以上のコード生成を達成する。

## 現状

`langs-bench-dijkstra` の最速実装（CSR 隣接配列＋オープンアドレス表＋4 分ヒープ）の LLVM IR（`tsuzuri build -O3 --emit llvm`）を精査した結果、ハッシュ表プローブは [PR10](PR10-bounds-check-assert-mask-and-field-length.md) により `@llvm.trap` が 0 個になった一方、探索ホットループ（20 回で Safe Rust 比 `+26 ms` / `+4.5%`）には以下の **2 種類の境界検査がすべて残存**していた：

1. **非ゼロ始点・間接終端の半開／閉区間 `for` ループ（CSR・セグメント走査）**:
   ```tsuzuri
   let beg = head[here_i] as i64
   let fin = head[here_i + 1] as i64
   assert (beg >= 0 && fin <= edges.length)
   for idx in beg ..< fin do
       let edge = edges[idx]   // ← 現状は毎反復 BoundsCheck が残る！
   ```
   - `src/ranges.rs`（503 行 `half_open_loop_kind` / `loop_kind`）は、始点がリテラル `0` かつ終端が `xs.length` そのもの（または定数リテラル）であるループしか `below_length` に登録しない。
   - CSR（Compressed Sparse Row）グラフ・疎行列積（SpMV / SpMM）・バケット分割配列では、始点 `beg` も終端 `fin` もオフセット配列から読んだ実行時変数であるため、直前に `if` や `assert` で `0 <= beg && fin <= edges.length` を保証しても `edges[idx]` の検査がフロントエンドで消えない（20 探索で 2,070 万回実行）。
2. **単調縮小する可変インデックスと親ノード計算 `(i - 1) >>> K` / `i / D`（ヒープ・木構造）**:
   ```tsuzuri
   def sift_up :: ref mut [i64u..] -> own i64 -> own i64u -> unit
   fn sift_up data start_i v =
       assert (start_i >= 0 && start_i < data.length)
       let mut i = start_i
       while i > 0 do
           let p = (i - 1) >>> 2
           let pv = data[p]    // ← BoundsCheck 1 回目
           ...
           data[i] = pv        // ← BoundsCheck 2 回目
           i = p
       data[i] = v             // ← BoundsCheck 3 回目
   ```
   - 数学的には、ループ入口で `0 <= i < data.length` が成立し、`while i > 0` 内では `i >= 1` なので `0 <= i - 1 < i`、したがって正のシフト量 `K >= 1` に対する算術右シフト `(i - 1) >>> K`（および正定数 `D >= 1` による除算 `(i - 1) / D`）は **常に `0 <= p < i < data.length`** を満たし、`i = p` の再代入後も不変条件 `0 <= i < data.length` が帰納的に保存される！
   - 同様に `sift_down` でも `assert (n >= 0 && n < data.length)` の下で `c_end = if c0 + 4 < n then c0 + 4 else n` とした部分範囲 `c0 + 1 ..< c_end` は `c_end <= n < data.length` の推移律により常に `< data.length` である。
   - しかし現行の `src/ranges.rs`（273 行）は `self.stable.contains(&index)`（一度も再代入されない変数のみ）を条件としており、ヒープ `sift_up` の約 4,000 万ステップで計 8,000 万回の境界検査分岐を生成していた。

## 仕様（案）

健全性（1 件たりとも範囲外アクセスを見逃さないこと）を絶対条件として、`src/ranges_flow.rs` のフロー解析に以下の 2 規則を追加する：

### 1. 一般区間 `ForRange`（`start ..< finish` / `start ..= finish`、ステップ `+1` または正定数）の境界証明

- `TypedExprKind::ForRange`（昇順 `descending == false`、正の定数ステップ `step >= 1`）の評価時点（`start`・`finish` 評価直後、ループ本体開始前）において、長さ不変の配列ターゲット `arr` に対し：
  - **半開範囲 `start ..< finish`（`exclusive == true`）**:
    - ループ本体が実行されるのは `start < finish` のときに限られ、ループ不変のカウンタ `local` は常に `start <= local <= finish - 1` を満たす。
    - したがって、ループ入口の事実（先行する `assert`・外側の `if` 条件・型／区間解析）から **`0 <= start`** かつ **`finish <= len(arr)`**（例えば `assert (beg >= 0 && fin <= arr.length)`、または `fin = if end < arr.length then end else arr.length` のような `min` 形！）が証明できれば、ループ本体内で `local` は **`0 <= local < len(arr)`** を 100% 満たす！
  - **閉範囲 `start ..= finish`（`exclusive == false`）**:
    - 同様に `0 <= start` かつ **`finish < len(arr)`**（`finish <= arr.length - 1`、ただし `arr.length == 0` のとき `arr.length - 1 == -1 < 0 <= start` ならループ 0 回でやはり健全！）が証明できれば、`0 <= local < len(arr)` を満たす。
- 推移的上界の連結：`n < len(arr)`（または `n <= len(arr)`）が既知の不変ローカル `n` に対して、`c_end = if x < n then x else n`（`min` イディオム）が `c_end <= n <= len(arr)` を持つことも区間・上界表で伝播させる（これにより `sift_down` の子ループ `for c in c0 + 1 ..< c_end` も `c0 >= 0` と合わせて一発で証明される！）。

### 2. 単調非増加（縮小）ループ変数の帰納的上界保存とシフト／除算縮小式

- **単調縮小式の認識**:
  - ある式 `v` が上限 `< len(arr)`（かつ `>= 0`）を持つ値 `x` から以下のいずれかで構成されるとき、`0 <= v <= x < len(arr)` が成立する：
    1. `x >>> K`（`x: i64` で `0 <= x` が証明済み、かつシフト量式が非負 — `i64` の `>>>` は `count & 63` でマスクされるため、`x >= 0` なら任意のシフト量に対して必ず `0 <= (x >>> k) <= x` が恒真！）。
    2. `(x - C) >>> K`（定数 `C >= 1` かつ条件 `x >= C`（例: `while i > 0` で `C = 1`！）が当該地点で証明済みのとき、`0 <= x - C < x < len(arr)` より `0 <= ((x - C) >>> k) < x < len(arr)` が恒真！）。
    3. `x / D` または `(x - C) / D`（定数 `D >= 1`、`0 <= x` または `x >= C` が証明済みのとき、ゼロ方向切り捨て除算により `0 <= result <= x < len(arr)` が恒真！）。
    4. `x & mask`（`0 <= x` が証明済みで `mask >= 0`、または任意の `mask` に対し `x >= 0 && mask >= 0` なら `(x & mask) <= min(x, mask)`）。
- **可変ローカル `let mut i` の帰納的 `[0, len(arr) - 1]` 不変条件**:
  - `let mut i = init` が宣言時点で `0 <= init < len(arr)` を満たし（例: `assert (start_i >= 0 && start_i < data.length)` の後の `let mut i = start_i`、またはリテラル `0` で `0 < len(arr)` が証明済み）、かつ関数（または対象ブロック／ループ）内における `i` への**すべての代入 `i = rhs`**（`ref mut i` の貸し出しがないこと）が「現在の `i` が `0 <= i < len(arr)` であると仮定した下で `0 <= rhs < len(arr)` と証明できる式」（上記の縮小式 `(i - 1) >>> 2` や、既に `0 <= best < n <= len(arr)` が証明された `best`！）である場合、**`i` の全読み出し地点（ループ内およびループ脱出直後の `data[i] = v` を含む！）で `0 <= i < len(arr)` が数学的帰納法により 100% 成立**する！

## 設計

1. `src/ranges.rs`・`src/ranges_flow.rs` にローカル変数の上界関係グラフ（`local <= bound_local` / `local < len(target)`、`if a < b then a else b` の `min` 上界引き継ぎを含む）を追加する。
2. `ForRange` の `enter_counter` を拡張し、`start` の非負性と `finish` の `<= len(target)`（閉区間は `< len(target)`）から `below_length` 相当のスコープ限定ガードを発行する。
3. `let mut` ローカルに対する軽量な不動点（または 1 パス仮定＋反証破棄：`F19` の `counters` / `broken` と同じ簡潔で決定的な構造！）により、「初期値および全代入右辺が `[0, len(target) - 1]` を保つ `let mut` 変数」の添字を `proven` に記録する。
4. `@no_trap`（`src/effects.rs`）および知識グラフのトラップ事実も同じ `RangeFacts` を参照するため自動的に一貫する。

## テスト計画

- **正例テスト（`tests/bounds_checks.rs`）**:
  - CSR 形：`assert (beg >= 0 && fin <= edges.length)` の直後の `for idx in beg ..< fin do edges[idx]` から `llvm.trap` が消えること。
  - `min` クランプ形：`let c_end = if c0 + 4 < n then c0 + 4 else n`（`assert (c0 >= 0 && n <= data.length)`）の `for c in c0 + 1 ..< c_end do data[c]` から `llvm.trap` が消えること。
  - 4 分ヒープ `sift_up`（`while i > 0` 内の `p = (i - 1) >>> 2`、`data[p]`、`data[i]`、ループ後の `data[i]`）および `sift_down`（`i = best`）から `llvm.trap` が消えること。
- **最重要の健全性・負例テスト（すべて `BoundsCheck` が残り確実にトラップすること！）**:
  - `beg >= 0` の保証がない `assert (fin <= edges.length); for idx in beg ..< fin do edges[idx]` で `beg = -1, fin = 1` を渡したとき確実にトラップすること！
  - `fin <= edges.length` で閉区間 `for idx in beg ..= fin do edges[idx]`（`..=` で 1 要素はみ出す誤り！）を書いたとき検査が消えず確実にトラップすること！
  - `while i >= 0`（`i == 0` のとき `(i - 1) >>> 2` は算術右シフトで **`-1` になる**！）に対して `p = (i - 1) >>> 2; data[p]` の検査が**絶対に消えず** `-1` で確実にトラップすること！
  - ループ内の 1 箇所でも `i = i + 1` のような非縮小代入が混ざっている場合、帰納的不変条件が破棄されて全検査が維持されること！

## 受け入れ条件

- [x] `0 <= beg && fin <= xs.length` が証明された `for idx in beg ..< fin` 内の `xs[idx]` の境界検査が除去される。
- [x] `sift_up` / `sift_down` のような単調縮小・有界再代入ループの `data[p]`・`data[i]` の境界検査が除去される。
- [x] `beg < 0`・閉区間上限ずれ・`i == 0` での `(i - 1) >>> 2 == -1`・非縮小代入混在の全負例で確実に `BoundsCheck` トラップが維持される。
- [x] `@no_trap`・native / WASM（`-O0` / `-O3`）全テストが通過し、IR 出力が決定的であり、計測結果が記録されている（`docs/architecture/01-overview-and-principles.md` を更新。統合ファイル `docs/architecture.md`・`docs/benchmarks.md` はバッチトレイン統合時に反映）。

## 対象外

- `pos + K <= xs.length` の前進スラック証明（[PR15](PR15-loop-slack-margin-bounds-proofs.md) の範囲）および動的ビットマスク `x & mask`・`Vec` 対応（[PR24](../PR24-dynamic-bitmask-else-branch-and-string-vec-bounds.md) の範囲 — PR24 完了後は本チケットの規則も自動的に `Vec` へ波及する）。

## 決定事項（実装時、委任で決定）

- `src/ranges.rs` に 3 つのスコープ付き構造を追加した：不変 `i64` ローカルの推移的上界表 `upper_bounds`（`BoundTarget::{Length, Local}` + `strict`）、フロー感応下限 `floors`（`Floor { base, min, live }`、PR15 の `Window` と同じ `Fork`/`Join`/`Loop`/`Assigned` 規則）、および `flow::prove` 内でのみ有効化する帰納的有界可変ローカル表 `bounded`。`RangeFacts::enter_condition` / `leave_condition` の外部呼び出し（エミッターや効果要約）は未検証の帰納仮定を参照しないよう分離した。
- `src/ranges_flow.rs` で一般 `ForRange`（昇順正定数ステップ・降順 `-1` ステップ、`start_open`・`exclusive` 対応、`if a < b then a else b` の純粋式 `min` イディオム認識、推移的上界グラフ走査）を実装した。`for c in c0 + 1 ..< c_end` は `c0 = i64::MAX` での折り返しを防ぐため `c0 < n` 等で `c0 + 1` の非負性が区間解析で証明できる場合のみ許可し、未証明の折り返しケースは必ず検査を残す。
- 帰納的有界 `let mut` ローカルは最大不動点（反証時クリーン再走査、上限 16 パス、超過時は帰納証明を無効化して安全側フォールバック）で検証する。単調縮小式 `x >>> k`・`Bits.ushr`・`x / d`（`d >= 1`）・`x - c`（`x >= c`）・`x & y` を再帰的に判定し、`Index` 検証は配列・添字両方の評価後に実行して副作用代入による古くなった下限の誤用を防いだ。また `expr_in_bounds` / `masked` が時間依存の状態を参照して過去の `let` 定義を再解釈しない設計とし、時系列エイリアス負例も遮断した。
- `src/ranges.rs` の既存単体テスト `asserts_prove_the_rest_of_their_block` の `required`（`assert (i >= 0 && i < values.length); if i > 0 then values[i - 1]`）は PR33 により健全に証明されるようになったため期待値を `[true, true]` に更新し、対照負例 `required_zero`（`if i >= 0 then values[i - 1]` → `[false, true]`）を追加した。

## 検証・計測結果

- `cargo fmt --all -- --check`: 通過
- `cargo clippy --workspace --lib --bins -- -D warnings`: 通過
- `cargo nextest run --locked --lib ranges`: 24/24 通過（新設 `indirect_for_range_and_min_clamp_prove_indices` 13 関数、`monotone_shrinking_and_inductive_loops_prove_indices` 19 関数を含む）
- `cargo nextest run --locked --test suite_numeric -E 'test(/bounds_checks|integer_ranges/) and not test(/llvm_removes_the_checks_that_a_guarded_length_covers/)'`: 34/34 通過
  - `indirect_for_range_and_shrinking_loops_emit_no_bounds_guard`: CSR 半開・`min` クランプ子ループ・4 分ヒープ `sift_up` / `sift_down`・除算縮小・シフト縮小の 6 形で native / WASM 双方とも `BoundsCheck` サイト 0 件、IR 決定性確認、追加 `llvm.assume`/`!range` 0 件、および `@no_trap` 通過を確認
  - `unsound_indirect_ranges_and_shrinking_loops_keep_bounds_guards`: 負例 9 形すべてで `BoundsCheck` 維持を確認
  - `pr33_runtime_values_and_traps_agree_on_native_and_wasm_at_o0_and_o3`: native / WebAssembly 双方の `-O0`・`-O3` 実行バイナリで正常値（`csr_ok`, `sift_ok`）および全 5 種の負例トラップ（`neg_start`, `closed_oob`, `ge_zero`, `wrap_c0`, `upward`）を確認
- 注記: Windows 上の既存の `bounds_checks::llvm_removes_the_checks_that_a_guarded_length_covers` は `clang.exe -emit-llvm` の CRLF 出力に対する既存の `\n}\n` 検索（PR33 無関係）で失敗する。

