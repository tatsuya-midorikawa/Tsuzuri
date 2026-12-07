# D26: `const def` における一時 `Vec` 構築・文字列走査・`Unicode` 参照と静的 `.rodata` オートマトン／表の生成

| 項目 | 内容 |
| --- | --- |
| ID | D26 |
| 優先度 | P2（正規表現 DFA・パーサ表・SIMD ルックアップ表・完璧ハッシュ表をコンパイル時に構築して `.rodata` に焼き込み、起動コストとヒープ確保をゼロにする） |
| 規模 | L |
| 依存 | [D11](_completed/D11-const-evaluation.md), [D22](_completed/D22-const-def-in-place-mutation-and-pure-builtins.md) |
| 後続 | – |
| 関連 | [D27](D27-regex-hybrid-dfa-and-simd-prefilters.md), [A45](A45-fixed-array-const-expr-length-and-byte-limit.md) |
| 状態 | done（2026-12-07） |
| 起票 | 2026-12-07（`roc-regex` / Rust `regex` との起動コスト比較および `src/const_rules.rs`・`src/const_machine.rs` の機能境界調査から起票） |
| 承認 | 確定（① 1 回の定数評価あたり局所仮想 `Vec` の累積確保上限を `16 MiB`・単一 `Vec` の最大要素数／容量を `262,144` 要素とし超過時は `E1026`、② 静的 `.rodata` 昇格範囲は不変 `[T]`・ネスト配列 `[[T]]`・および `[T]` を含む Copy レコード／タプル／固定長配列／単一ペイロードまたは負長ニッチ union（`Maybe<[T]>` 等）とし、非 Copy の `string`／`utf8string`・`Vec`・`Drop` 型は除外、③ 局所 `Vec` API は Tsuzuri 既存の `.NET` 準拠組み込み群 `Vec.empty` / `with_capacity` / `of_array` / `to_array` / `push`・`push_mut`・`push_owned` / `pop` / `clear` / `truncate` / `reserve` / `set` / `swap` / `get` / `clone` / `length` / `capacity` / `is_empty` および `v[i]`・`v[i] = x`・`for x in v` に対応） |
| 改善する劣位 | 現行の `const def`（D11 / D22 予定分を含む）では `Vec`・`String`/`Utf8String` のバイト／コード単位走査・`Unicode` 分類が `E1025` で禁止されているため、コンパイル時正規表現コンパイルや複雑な静的ルックアップ表を Tsuzuri 自身のコードで生成できない |
| 主な影響ファイル | `src/const_rules.rs`, `src/const_machine.rs`, `src/llvm/constants.rs`, `src/llvm/emitter_expr.rs`, `std/Unicode.tz`, `tests/const_eval.rs`, `docs/language.md`, `docs/architecture.md` |

## 目的

[D22](_completed/D22-const-def-in-place-mutation-and-pure-builtins.md)（`const def` 内でのローカル配列・レコードの in-place 変更と純粋組み込み演算の解禁）の次のステップとして、**`const def` の評価中にローカルな可変長 `Vec<T>` 構築・文字列（`string` / `utf8string`）の読み取り・`std/Unicode` の純粋分類関数を実行でき、最終結果を静的 `.rodata` 定数（不変配列 `[T]` / `[T; N]` / オートマトン構造体）へ昇格（freeze）できる**ようにする。

## 現状

- 正規表現ベンチマークにおいて、パターンコンパイル（AST 解析 → 文字クラス構築 → 先頭リテラル／Teddy マスク構築 → 初期 DFA 構築）は 1 パターンあたり数 µs〜数十 µs かかる。Rust では `regex-automata` の事前構築 DFA や `lazy_static` / `OnceLock`、Zig では `comptime Regex.compile("...")` によって実行時の初期化コストやヒープ確保を排除できる。
- Tsuzuri にはすでに決定的な AST 定数評価器（`src/const_machine.rs`、ステップ上限 1,000,000）があり、[D22](_completed/D22-const-def-in-place-mutation-and-pure-builtins.md) で固定サイズ配列 `Array.make` の in-place 書き換えが計画されているが、以下の 3 点が未対応のため、パーサや DFA ビルダーを `const def` として共有実行することができない：
  1. パターン文字列 `utf8string` / `string` の長さと各バイト／コード単位を読む演算（`Utf8String.length`, `s[i]`, `Utf8String.to_bytes`, `String.length`, `String.code_unit_at` 等）が `const_rules.rs` で許可されていない。
  2. 状態数や AST ノード数が事前に固定できない処理で必須となるローカル `Vec<T>`（`Vec.new`, `Vec.with_capacity`, `Vec.push_mut`, `Vec.pop_mut`, `Vec.to_array`）が `const_machine.rs` にない。
  3. 文字クラス展開に必要な `Unicode` の純粋検索関数が `const def` になっていない。

## 仕様（案）

- **1. `const def` 内で解禁する純粋操作**:
  - **文字列読み取り**: `string` / `utf8string` の長さ取得、境界検査付き添字読み取り、スライス切り出し、`Utf8String.decode_at`、`Utf8String.to_bytes`（評価器内の不変 `[ubyte]` 値として表現）。
  - **評価器内ローカル `Vec<T>`**: `const def` の実行フレーム内部で `Vec.new` / `Vec.with_capacity` / `Vec.length` / `Vec.push` / `Vec.push_mut` / `Vec.pop_mut` / `Vec.clear_mut` / `v[i]` / `v[i] = x` / `Vec.to_array` を許可する。
    - **重要**: 実行時ヒープポインタと混ざらないよう、`const` の**最終定数値（トップレベル `const` の型）には可変 `Vec<T>` 自体は残せず、`Vec.to_array` 等で不変 `[T]`（またはレコード内に不変 `[T]` / `[T; N]` / 数値フィールドを持つ構造体）へ変換された値のみを静的定数として確定**させる！
  - **`std/Unicode` 純粋分類関数**: 静的テーブル二分探索のみを行う純粋関数を `const def` として呼び出し可能にする。
- **2. 静的 `.rodata` 出力と参照カウント安全性（最重要！）**:
  - `const` で生成された不変配列 `[T]` やネスト構造体は、文字列リテラル定数と同様に **静的寿命タグ（解放時に `@tz.free` されない `.rodata` ヘッダ表現、またはリテラル静的オブジェクト規約）** として LLVM グローバル定数に出力する。
  - これにより、プログラム全体で何度もその `const RE: CompiledRegex` を値コピー・参照渡し・スコープ終了させても、**実行時 `malloc` / `free` は 0 回、ダングリングや不正 `free` も 0 件、かつ複数スレッド（`tzroutine`）からロックなしで同時共有可能**になる！
- **3. 決定性とリソース保護**:
  - 既存のステップ数上限に加え、`const` 評価 1 回あたりの仮想確保総バイト数上限（例: 16 MiB）を設け、暴走 `Vec.push_mut` を明確な診断 `E1026` で停止させる。ホストエンディアンに依存しない決定的出力を守る。

## 設計

1. [D22](_completed/D22-const-def-in-place-mutation-and-pure-builtins.md) の完了後、`src/const_rules.rs` と `src/const_machine.rs` に文字列読み取りと `ConstValue::Vec`（容量上限付き）を追加する。
2. `src/llvm/constants.rs` で `ConstValue::Array`（不変 `[T]` ヘッダ＋要素配列の静的定数表現。ランタイムの静的リテラル判定ビット／RC 不変規約と 100% 一致させること！）をグローバル `.rodata` 定数として出力する。
3. `std/Unicode.tz` の分類関数群を `const` 対応にし、`docs/language.md`・`Tsuzuri-Reference` を更新する。

## テスト計画

- コンパイル時に文字列パターンを解析して `Vec` で状態遷移表を組み上げ、`Vec.to_array` で閉じた `const TABLE` を生成し、実行時に `Alloc.count == 0` のまま検索が動き、スコープ脱出や関数返却でクラッシュ・リークしないことを全ホスト＋WASM（ASan 含む）で検証する。
- 複数 `tzroutine` から同一 `const` 配列含有構造体を並列にコピー・読み取りしてもデータ競合（TSan）や RC 破壊が起きないことを検証する。
- 仮想メモリ上限超過時・可変 `Vec` を `const` 最終値として露出しようとした際に明確なコンパイルエラーが出ることを検証する。

## 受け入れ条件

- [x] `const def` 内でローカル `Vec`・文字列走査・`Unicode` 分類を用いたコンパイル時テーブル／オートマトン構築が動作する。
- [x] 生成された不変配列・構造体が `.rodata` 静的定数に出力され、実行時確保 0 回かつ RC / Drop と衝突しない（ASan / TSan 通過）。
- [x] 5 ホスト＋WASM で生成 IR と実行結果が 100% 一致し、`docs/language.md`・`Tsuzuri-Reference` が更新されている（バッチトレイン統合前に分割章 `docs/language/01-overview-and-declarations.md`・`docs/architecture/{01,03,04}-*.md` を更新済み）。

## 対象外

- `const def` 内でのファイル I/O・環境変数参照・非決定的処理。

## 実装と検証（2026-12-07）

- **設計確定事項**:
  - 局所仮想 `Vec<T>` 上限: 1 回の定数評価あたり累積仮想確保上限 `MAX_CONST_VIRTUAL_BYTES = 16 MiB`（16,777,216 バイト）、単一 `Vec` の要素数／容量上限 `MAX_CONST_VEC_ELEMENTS = 262,144` 要素（既存の総ステップ上限 1,048,576・再帰深度 128・静的データ総量 4 MiB と併用）。超過時は `E1026`（`ConstLimitExceeded`）で停止。
  - 最終戻り値の静的 `.rodata` 昇格範囲: Copy な `[T]`・ネスト配列 `[[T]]`・および `[T]` を含む Copy レコード／タプル／固定長配列／単一ペイロードまたは負長ニッチ union（`Maybe<[T]>` 等）。`Vec<T>` を `const`／`const def` の型または最終値として露出する記述は `E1026` で拒否し、`Vec.to_array` での凍結を強制。
  - 解放安全性: Tsuzuri の所有権モデル（線形所有＋借用非解放・Copy 複製時のみヒープ確保）に従い、静的 `.rodata` 構造体・配列は `ref` 借用・添字・フィールド参照・`for` 反復で実行時確保 0 回・解放 0 回とし、所有値取得時（`deref (ref C)` や `let t = C.field` 等）のみ `clone_value` が新規ヒープへ複製するため `@tz.free` が `.rodata` ポインタへ到達しない。
- **主な実装変更**:
  - `src/const_rules.rs`・`src/constants.rs`・`src/const_machine.rs`: `body_value_type` で `const def` フレーム内限定の `Vec<T>` を受理し、`EvalValue`（`Rc<Vec<EvalValue>>` ベースの `ConstVec`、局所 `Vec` の O(1) ムーブ、借用読み取り・`ref mut` インプレース更新、失敗マッチガード保全、使用後ムーブ時の `E1012` 診断フォールバック）を実装。全 `Vec.*` 組み込み・`String`/`Utf8String`/`Char`/`Utf8Char` 読み取り変換・`Unicode.__table_length`/`__table_entry`/`property_ranges`（`src/runtime/unicode.ll` を `OnceLock` で遅延パースしランタイムと単一ソース共有）に対応。
  - `src/const_static.rs`・`src/llvm/constants.rs`（新規）・`src/llvm.rs`・`src/llvm_layout.rs`・`src/llvm/emitter_expr.rs`: 入れ子 `[T]` 含有構造体・ネスト配列・`Maybe<[T]>` を `@tz.static.<id>.sub.<k>.data` ＋ `@tz.static.<id>` の `private unnamed_addr constant` へ決定的に出力し、静的バイト数計数へ入れ子配列バッファを算入。`emitter_expr.rs` の `TypedExprKind::Static` に所有値取得時の複製ガードを追加。
  - `std/Unicode.tz`・`std/Utf8Char.tz`: `Unicode.version`・`category`・`simple_case_folding` および内部テーブル探索関数を `const def` 化し、純粋スカラー分類関数 `is_alphabetic`・`is_whitespace`・`is_cased`・`is_case_ignorable`・`is_join_control`・`simple_case_fold`（各 doctest 付き）を `const def` として追加。`Utf8Char` の ASCII 判定・変換 6 関数も `const def` 化。
  - `tests/const_eval.rs`（`tests/suite_frontend.rs` に統合）: 局所 `Vec` 構築→`to_array` 凍結、UTF-8／UTF-16 走査、`Unicode` 分類テーブル生成（ランタイム表未リンク確認）、コンパイル時 DFA オートマトン＋ネスト配列＋`Maybe<[T]>` の `.rodata` IR 検査（`@tz.alloc`/`@tz.free` 0 回・native/WASM IR 一致）、ネイティブ `-O0`/`-O3`（`--allocator counting` による `Alloc.measure` 確保 0 回・複製/Drop の `allocs == frees`・4 `tzroutine` ＋ `Parallel.init 4` 並列読み取り複製）および `wasm32` `-O0`/`-O3` 実行一致、負例診断（`Vec` 露出・16 MiB／262,144 上限・各種トラップ・`E1012`/`E1014`）を検証。
