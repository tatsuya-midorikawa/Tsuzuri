# D26: `const def` における一時 `Vec` 構築・文字列走査・`Unicode` 参照と静的 `.rodata` オートマトン／表の生成

| 項目 | 内容 |
| --- | --- |
| ID | D26 |
| 優先度 | P2（正規表現 DFA・パーサ表・SIMD ルックアップ表・完璧ハッシュ表をコンパイル時に構築して `.rodata` に焼き込み、起動コストとヒープ確保をゼロにする） |
| 規模 | L |
| 依存 | [D11](_completed/D11-const-evaluation.md), [D22](_completed/D22-const-def-in-place-mutation-and-pure-builtins.md) |
| 後続 | – |
| 関連 | [D27](D27-regex-hybrid-dfa-and-simd-prefilters.md), [A45](A45-fixed-array-const-expr-length-and-byte-limit.md) |
| 状態 | todo |
| 起票 | 2026-12-07（`roc-regex` / Rust `regex` との起動コスト比較および `src/const_rules.rs`・`src/const_machine.rs` の機能境界調査から起票） |
| 承認 | 要確認（`const` 評価器内でのローカル仮想 `Vec` の最大要素数／メモリ上限と、`const` の最終戻り値型として静的スライス／不変配列への昇格を認める範囲の確定） |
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

- [ ] `const def` 内でローカル `Vec`・文字列走査・`Unicode` 分類を用いたコンパイル時テーブル／オートマトン構築が動作する。
- [ ] 生成された不変配列・構造体が `.rodata` 静的定数に出力され、実行時確保 0 回かつ RC / Drop と衝突しない（ASan / TSan 通過）。
- [ ] 5 ホスト＋WASM で生成 IR と実行結果が 100% 一致し、`docs/language.md`・`Tsuzuri-Reference` が更新されている。

## 対象外

- `const def` 内でのファイル I/O・環境変数参照・非決定的処理。
