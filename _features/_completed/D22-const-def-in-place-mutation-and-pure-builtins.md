# D22: `const def` における局所 `let mut` 配列・レコードの要素更新と純粋組み込み関数の解禁

| 項目 | 内容 |
| --- | --- |
| ID | D22 |
| 優先度 | P2（順不同のルックアップ表・静的 Huffman デコード表・CRC 表をコンパイル時に `.rodata` へ生成し、実行時遅延初期化を不要にする） |
| 規模 | M |
| 依存 | [D06](D06-compile-time-constants.md), [D11](D11-const-evaluation.md), [D04](D04-integer-intrinsics.md), ([A16](A16-fixed-arrays.md)) |
| 後続 | – |
| 関連 | [A45](A45-fixed-array-const-expr-length-and-byte-limit.md), [PR14](../../_perfs/_completed/PR14-const-array-length-facts-and-static-indexing.md), [G36](G36-language-differential-fuzz.md) |
| 状態 | done（2026-12-07） |
| 起票 | 2026-12-07（`roc-deflate` を参考にした DEFLATE 実装の `DeflateTables`・`Inflate` 静的テーブル構築と `src/const_rules.rs` 調査から起票） |
| 承認 | 要確認（`const def` 内で解禁する純粋組み込み関数のホワイトリスト範囲の確定） |
| 改善する劣位 | `const def` 内で `table[i] = v` や `r.f = v` が `E1026` で拒否され、`Int.reverse_bits`・`Int.leading_zeros`・`FixedArray.init`・`|>` も使えないため、添字順でないルックアップ表をコンパイル時に構築できない |
| 主な影響ファイル | `src/const_rules.rs`, `src/const_machine.rs`, `src/constants.rs`, `tests/constants.rs`, `tests/const_fuzz.rs`, `docs/language.md`, `docs/architecture.md` |

## 目的

[D11](D11-const-evaluation.md) で導入されたコンパイル時関数 `const def` の表現力を拡張し、以下を可能にする。

1. `const def` 内部の局所 `let mut` 変数に対する**配列要素・固定長配列要素・レコードフィールドのインプレース代入および複合代入**（`table[codeword] = entry`、`state.count += 1`）。
2. 副作用を持たず全ターゲットで決定的な**純粋組み込み関数・パイプライン演算子**（`Int` のビット操作・大小比較・検査付き算術、`FixedArray.init`、`|>`、スライス読み取り等）の `const def` / `const` 内での使用。

## 現状

- `src/const_rules.rs`（285 行）は `K::Assign(target, value)` において `target` が単純な `K::Local(_)` でない限り `DiagnosticKind::ConstAssignmentTarget`（`E1026: "a const def assigns only to a 'let mut' variable, not to a field or an element"`）で拒否している。
- また `src/constants.rs` / `src/const_rules.rs` は、`const def` 以外の呼び出し（すべての `Builtin` と `std` 純粋関数）およびパイプ演算子 `|>` を拒否している。
- 実際の DEFLATE 実装で直面した制約：
  1. `DeflateTables.tz` で符号語をビット反転する際、標準の `Int.reverse_bits` が `const def` で呼べないため 16 反復の `while` ループ `rev16` を手書きする必要があった。
  2. RFC 1951 固定 Huffman ブロック用のデコードテーブル（2,342 要素＋402 要素）は、ビット反転した符号語 `codeword` を添字として `table[codeword + stride] = entry` と順不同に埋めるアルゴリズムであるため、`new [i32u](n, \i -> ...)` の 1 パス関数では書けず、`table[idx] = ...` が禁止されているせいでコンパイル時 `.rodata` 定数にできなかった。結果として `Inflate.Decompressor` に `static_loaded: bool` を持たせて実行時に構築せざるを得なかった。

## 仕様（案）

- **1. 局所 `let mut` 値への要素・フィールド代入と複合代入**:
  - `const def` のシグネチャ規則（引数・戻り値は参照や関数を含まない平たい値型、`user_drop` なし）はそのまま維持する。そのため、`const_machine.rs` 内の局所変数は外部とエイリアスを一切持たない純粋な木構造 `Value` である。
  - 左辺のルートが同一 `const def` 内の `let mut` ローカル変数である場所経路（`arr[i] = v`、`mat[i][j] = v`、`rec.field = v`、`rec.arr[i] += v` 等）への代入および複合代入を許可する。
  - 範囲外添字（`i < 0 || i >= len`）や複合代入の算術オーバーフロー・ゼロ除算は、既存の `const_machine.rs` の実行時トラップと同様にコンパイル時評価エラー（診断に位置と理由を表示）として報告する。
  - 既存のステップ上限（無限ループ防止）および静的データ総量上限（`MAX_STATIC_BYTES = 4 MiB`）は一切緩和せずそのまま適用する。
- **2. 純粋・決定的な組み込み操作の許可**:
  - パイプ演算子 `e |> f`（`f e` と完全等価）。
  - `FixedArray.init`（長さ `N` の固定長配列生成）。
  - `Int` 系の純粋組み込みおよび薄い `std/Int.tz` 純粋関数（`leading_zeros`, `trailing_zeros`, `count_ones`, `reverse_bits`, `swap_bytes`, `rotate_left`, `rotate_right`, `min`, `max`, `clamp`, `abs`, `checked_*`, `wrapping_*`, `saturating_*`）。
  - 配列・固定長配列・文字列に対する共有スライス読み取り `xs[a..<b]`（コピーまたはビュー読み取り）。
- **3. 引き続き禁止するもの**:
  - I/O、乱数、時刻、OS・FFI 呼び出し、ヒープアドレス観測、`FnPtr`、クロージャ値の返却、並行プリミティブ。

## 設計

1. `src/const_rules.rs` で左辺プレース鎖（`Local` を根とする `Index` / `Field` の連なり）と `CompoundAssign`、`|>`、および対象 `Builtin` 群を受理するよう拡張する。
2. `src/const_machine.rs` にプレース経路に沿った `Value::Array`（`Rc::make_mut` または `Vec` 更新）・`Value::Record` の要素更新と対象 `Builtin` の評価実装を追加する。
3. **最重要検証（[G36](G36-language-differential-fuzz.md) 整合）**: コンパイル時評価器の結果と実行時コード生成（native / WASM、`-O0` / `-O3`）の結果が全境界値（負数シフト、最小値 `abs`、飽和演算、入れ子更新、範囲外エラー）で **1 bit の狂いもなく一致**することを差分テストで確認する。
4. `docs/language.md`・`Tsuzuri-Reference` のコンパイル時評価の節を更新する。

## テスト計画

- `const def` 内で `let mut table = new [i32u](256, \_ -> 0i32u)` を確保し、順不同添字 `table[Int.reverse_bits (i as i8u) as i64] = ...` で構築した `const` テーブルが、同じ関数を実行時に呼んだ結果と全要素一致することを検証する。
- 入れ子レコード・多次元配列 `grid[y][x] += 1`、固定長配列 `[i32u; 64]` の要素更新、`Int` 全組み込みの境界値（`0`, `MAX`, `MIN`）を検証する。
- **負例テスト**: `const def` 内の範囲外要素代入 `table[256] = 1`・負添字 `table[-1] = 1`・オーバーフロー複合代入がコンパイルエラーとして正確に報告され、不変 `let` 配列への `table[0] = 1` が `E1014` で拒否されることを確認する。
- `tests/const_fuzz.rs`（G36 差分ファズ）が新構文を含めて通過することを確認する。

## 受け入れ条件

- [x] `const def` 内で `let mut` 配列・固定長配列・レコードの要素／フィールド代入および複合代入が動作し、実行時評価と 100% 同一の結果になる。
- [x] `Int` の純粋ビット／算術組み込み・`FixedArray.init`・`|>` が `const` / `const def` で使用できる。
- [x] 範囲外添字・オーバーフロー・ステップ上限超過がコンパイル時に決定的に診断される。
- [x] `docs/language.md`・`Tsuzuri-Reference` が更新されている（バッチトレイン統合前に章ソース `docs/language/01-overview-and-declarations.md`・`docs/architecture/03-frontend-and-types.md` を更新済み）。

## 対象外

- `const def` での高階関数値（任意のクロージャ引数）や `Vec` / `HashMap` の直接返却。

## 実装と検証（2026-12-07）

- `src/const_rules.rs`・`src/constants.rs`:
  - `K::Assign` の左辺として同一 `const def` 内の局所 `Local` を根とする `Field`／`Index` プレース鎖を許可し、複合代入（`Block`＋`Assign` へ脱糖済み）もそのまま通過させた。
  - パイプライン演算子 `|>`（`Function`・部分適用 `Call`・`CaseConstructor`・`FixedArray.init` を右辺に取る形式を含む）、全 36 種の `Int.*` 純粋組み込み、`not`、`FixedArray.init`、`String.slice`／`String.sub`、`Utf8String.slice`／`Utf8String.sub`、共有スライス `ref xs[a..<b]`（および `deref`・`for` 反復）、文字列連結 `+` を `const`・`const def` の双方で解禁した。
- `src/const_machine.rs`:
  - `Task::AssignPlace` で局所 `Value`（`Array`・固定長配列 `Tuple`・`Record`）の要素・フィールドをインプレース更新し、他のローカル束縛との値分離および実行時と同一の評価順序（単純代入は右辺先行、複合代入は hoisted 添字 1 回評価後に右辺評価）を維持した。
  - `Task::FinishPipe`（左辺先行評価）、`Task::SlicePlace`／`Task::SliceConst`（全体複製を伴わない共有スライス抽出と `0 <= start <= end <= len` 境界検査）、`FixedArray.init`、全 `Int.*` 組み込み（`clamp` 逆転トラップ・`wrapping_pow` 負指数トラップ・`div_floor`／`rem_floor` ゼロ除算および `MIN / -1` トラップ・`i128` 検査付き／飽和乗算を含む）の決定論的評価を実装した。
- 検証:
  - `tests/constants.rs`: ビット反転 Huffman 風順不同ルックアップ表の `.rodata` 静的データ化、値分離・入れ子更新・評価順序・全境界値・範囲外およびゼロ除算／`MIN / -1`／ステップ上限／不変 `let` 代入の負例を検証。
  - `tests/const_fuzz.rs`: 全整数幅境界マトリクスおよび SplitMix64 による 32 本×3 入力のランダム生成 `const def` プログラムについて、独立 Rust 参照評価器・`const` 評価・native `-O0`／`-O3`・`wasm32` `-O0`／`-O3` の 6 経路が 1 bit の差異もなく一致することを確認。
  - `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins --test suite_frontend -- -D warnings`、`cargo nextest run --locked --test suite_frontend` が全件通過。

