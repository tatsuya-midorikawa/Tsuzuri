# B14: 既存の可変プレース群へのタプル一括代入 `(a, b) = expr`

| 項目 | 内容 |
| --- | --- |
| ID | B14 |
| 優先度 | P2（状態機械・探索ループ・ビットストリーム処理で多値ヘルパーの結果を既存 `let mut` 変数群へ一時変数なしで更新できる） |
| 規模 | M |
| 依存 | [NS04](_completed/NS04-irrefutable-binding-patterns.md), [A38](_completed/A38-index-evaluation-order.md), [B07](_completed/B07-user-drop.md) |
| 後続 | – |
| 関連 | [A31](_completed/A31-in-place-writes-keep-stored-borrows.md), [C15](_completed/C15-record-field-punning.md), [NC20](_completed/NC20-compound-assignment-and-mutable-index-views.md) |
| 状態 | todo |
| 起票 | 2026-12-07（`roc-deflate` を参考にした DEFLATE 実装の `CompressLazy`・`CompressOptimal`・`Inflate` のループ記述から起票） |
| 承認 | 要確認（許容する左辺要素の形: 任意の代入可能プレース＋`_` ワイルドカード、および評価・エイリアス検査規則の確定） |
| 改善する劣位 | `let (a, b) = f ()` は書けるが、ループ外で宣言済みの可変変数に対する `(a, b) = f ()` が書けず、毎回一時変数への分解束縛＋個別代入への展開が要る |
| 主な影響ファイル | `src/parser.rs`, `src/syntax.rs`, `src/syntax_codec.rs`, `src/formatter.rs`, `src/check/checker_expr.rs`, `src/ownership/checker_body.rs`, `src/llvm/emitter_expr.rs`, `tests/tuples.rs`, `tests/types_ownership.rs`, `docs/language.md`, `docs/architecture.md` |

## 目的

既に宣言されている `let mut` 変数や可変フィールド・配列要素・排他参照先などの代入可能な場所（プレース）の組に対し、タプルを返す式の結果を **`(p1, p2, ...) = expr`**（不要要素の `_` 破棄や入れ子タプルを含む）で一括代入できるようにする。

## 現状

- [NS04](_completed/NS04-irrefutable-binding-patterns.md) により、新規束縛 `let (len, off) = hc_longest_match ...` は簡潔に書けるようになった。
- しかし、`while` / `for` ループを跨いで状態を保持する `let mut found_len`・`let mut found_offset`・`let mut bitbuf`・`let mut bitcount` をループ内部で多値関数呼び出しによって更新しようとすると、`src/parser.rs` / `src/check/checker_expr.rs` の代入左辺が単一プレースしか受理しないため、DEFLATE 実装の複数箇所で毎回以下のように 3〜4 行へ展開する必要があった：
  ```tsuzuri
  let (next_len, next_off) = hc_longest_match ...
  found_len = next_len
  found_offset = next_off
  ```
- スワップ `(a, b) = (b, a)` やフィボナッチ・並列状態更新 `(prev, curr) = (curr, next)` も同様に一時変数が必須になっている。

## 仕様（案）

- **1. 構文**:
  - 代入式 `left = right` の `left` として、2 要素以上のタプル形 `(lhs_1, lhs_2, ..., lhs_k)`（入れ子のタプル `(a, (b, c))` を含む）を受理する。
  - 各葉 `lhs_i` は、通常の単一ターゲット代入 `lhs_i = v` で有効な可変プレース（`let mut` ローカル、可変レコードフィールド `r.f`、配列／スライス／`Vec`／`IndexMut` 添字 `a[idx]`、`deref p`）または破棄ワイルドカード `_` とする。
  - 式の型は通常の代入と同じく `unit` とする。
- **2. 評価順序とエイリアス・所有権規則（意味論の厳格化）**:
  1. **右辺先行評価**: [A38](_completed/A38-index-evaluation-order.md) の単一代入規則（右辺が先）と一貫させ、まず右辺 `expr` を完全に評価して一時タプル値 `(v_1, ..., v_k)` を得る。これにより **`(a, b) = (b, a)` が一時変数なしで安全に値の交換として動作**する。
  2. **左辺プレース評価と重複禁止**: 左辺の添字式等がある場合は左から右へ評価する。同一の一括代入内で同じ場所（または重なり合うパス、例: `(x, x) = (1, 2)` や `(r, r.f) = ...`）へ複数回書き込む形は、所有権・借用検査で明確に拒否（`E1014`）する（配列の動的添字 `(a[i], a[j]) = ...` は順次更新として左から右に `a[i] = v_1; a[j] = v_2` とするか、`Array.swap_in` との関係を明確に定義する。最も単純で健全な定義は「右辺を一時束縛 `let ($t1, ..., $tk) = right` に評価した後、左から右へ `lhs_1 = $t1; ...; lhs_k = $tk` を順次実行する脱糖」であり、これなら `(a, b) = (b, a)` も `(a[i], a[j]) = ...` も非 `Copy` / `Drop` 型の破棄順序も A31 の格納借用規則も既存の単一代入規則から 100% 自動的に導かれる！ただし無意味でバグになりやすい同一ローカル変数 `(x, x) = ...` だけは診断または警告を出すと親切）。
  3. **ワイルドカード `_`**: 対応する要素 `v_i` が `Drop` を要する型である場合、取りこぼしなく適切に `drop` されること（一時束縛脱糖ならスコープ終端で自動解放される）。

## 設計

1. `src/parser.rs`・`src/formatter.rs` で `(p1, p2) = expr`（および `_` を含むタプル左辺）をパース・整形できるようにする（通常の括弧付き式 `(x) = expr` やタプル式 `(a, b)` との先読み衝突がないことを確認）。
2. 型検査・所有権検査・LLVM 下降では、`{ let $rhs = right; lhs_1 = $rhs.0; lhs_2 = $rhs.1; ... }` 相当の型付き構造へ正規化（または専用ノードで同一順序を実装）し、`const def`（[D22](_completed/D22-const-def-in-place-mutation-and-pure-builtins.md) 含む）でもそのまま動くようにする。
3. 同一の単純変数に対する重複指定 `(x, x) = ...` を検査して診断する。
4. `docs/language.md`・`Tsuzuri-Reference` を更新する。

## テスト計画

- `(a, b) = f ()`、`(a, b) = (b, a)`（`i64` および非 `Copy` の `string` / ユーザー `Drop` 型での交換）、`(a, _, c) = triple`（真ん中の `Drop` 要素がリークせずちょうど 1 回解放されること）、入れ子 `(a, (b, c)) = nested`、`while` ループ内での状態更新を native / WASM（`-O0` / `-O3`、ASan）で検証する。
- フィールド・配列要素を含む `(r.x, arr[i]) = pair` の評価順序と境界外トラップ動作を確認する。
- **負例テスト**: 不変 `let` 変数を含む `(immut_x, mut_y) = (1, 2)` の拒否、型不一致、要素数不一致、A31 局所借用格納違反（`(outer_ref, _) = (ref local, 0)` が `E1013` になること）、および `(x, x) = (1, 2)` の診断を確認する。
- `tsuzuri fmt` の往復テストを追加する。

## 受け入れ条件

- [ ] 既存の可変プレース群に対する `(p1, p2, ...) = expr`（`_`・入れ子・`(a, b) = (b, a)` スワップを含む）が動作する。
- [ ] 非 `Copy`・ユーザー `Drop`・A31 借用追跡でリーク・二重解放・ダングリングが一切起きない。
- [ ] `tsuzuri fmt`・LSP・native / WASM 全テストが通過し、`docs/language.md`・`Tsuzuri-Reference` が更新されている。

## 対象外

- 失敗しうる（refutable）パターン `Some x = expr` の再代入（網羅できないため不可）。
