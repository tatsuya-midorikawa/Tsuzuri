# A51: 配列・排他スライス・固定長配列の要素単位排他借用（`Array.at_mut`・`Array.try_at_mut` および `ref mut arr[i]`）

| 項目 | 内容 |
| --- | --- |
| ID | A51 |
| 優先度 | P1（構造体配列の要素をインプレース更新するたびに 10 本の並列配列へ手動分解するボイラープレートを解消する） |
| 規模 | M |
| 依存 | [C08](_completed/C08-mutable-slices.md), [A31](_completed/A31-in-place-writes-keep-stored-borrows.md), [A39](_completed/A39-field-exclusive-borrow.md), ([A41](_completed/A41-fixed-array-mutable-slice.md)) |
| 後続 | – |
| 関連 | [C14](_completed/C14-vec-bulk-extend-and-slice-views.md), [NC20](_completed/NC20-compound-assignment-and-mutable-index-views.md), [C20](C20-soa-multi-vec-container.md), [PR16](../_perfs/_completed/PR16-record-field-and-byte-slice-scoped-noalias.md) |
| 状態 | todo |
| 起票 | 2026-12-07（`roux-webserver` 検証の `tsuzuri-kqueue` で `Conn` レコード配列要素の `ref mut` が取れず 10 配列へ手動分解した実例から起票） |
| 承認 | 要確認（公開関数名 `Array.at_mut` / `try_at_mut` と edition 2027 以降の場所構文 `ref mut arr[i]`・`ref mut arr[i].field` の範囲の確定） |
| 改善する劣位 | `Vec` には [C14](_completed/C14-vec-bulk-extend-and-slice-views.md) で `Vec.at_mut` が予定され、`Tensor` には [NC20](_completed/NC20-compound-assignment-and-mutable-index-views.md) の `IndexBorrowMut` がある一方、基本の配列 `[T]`・排他スライス `ref mut [T..]`・固定長配列 `[T; N]` から 1 要素の排他借用 `ref mut T` を取る手段がない |
| 主な影響ファイル | `std/Array.tz`, `src/check/builtins.rs`, `src/check/checker_expr.rs`, `src/ownership/checker_body.rs`, `src/ownership/call_facts.rs`, `src/llvm_bulk.rs`, `src/llvm/emitter_expr.rs`, `tests/mutable_slices.rs`, `tests/borrow_syntax.rs`, `tests/std_argument_order.rs`, `docs/language.md`, `docs/architecture.md` |

## 目的

可変な配列 `let mut arr: [T]`・排他スライス `ref mut [T..]`・固定長配列 `let mut fix: [T; N]` に対して、**1 要素への排他借用 `ref mut T` をヒープ確保・要素コピーゼロで取得できる標準関数（`Array.at_mut`・`Array.try_at_mut`）および場所借用構文（`ref mut arr[i]` / `ref mut arr[i].field`）** を提供する。

## 現状

- 現行の Tsuzuri では：
  - `arr[i] = v` や `arr[i].field = v`（edition 2027）のような直接代入文は書けるものの、要素そのものを `ref mut Conn` として関数 `handle_conn :: ref mut Conn -> ...` に渡したり、`let conn = ref mut conns[fd]` として複数フィールドを読み書きしたりする手段が存在しない（`ref mut conns[fd..fd + 1]` で長さ 1 の排他スライスを作ることはできても、`ref mut Conn` には変換できない）。
  - また `conns = Array.update fd (\c -> ...) conns` を使うと、要素 `Conn` が内部に `rbuf: [ubyte]` や `wbuf: [ubyte]` などの所有バッファを持つ場合や捕捉変数がある場合にムーブ出し入れ・クロージャ確保コストが発生する。
- そのため `roux-webserver` 検証の `tsuzuri-kqueue` 実装では、本来なら `let mut conns: [Conn]` 1 本で済む接続スラブを、`conns_state`・`conns_rlen`・`conns_wlen`・`conns_wpos`・`conns_rbuf`・`conns_wbuf`… という **10 本の個別配列に人間が分解して全関数へ 10 引数引き回す** 必要があり、約 110 SLOC の冗長コードが発生した。

## 仕様（案）

1. **標準ライブラリ関数（D-59 準拠：対象の排他スライスを最後の引数）**:
   - `Array.at_mut :: own i64 -> ref mut ['a..] -> ref mut 'a`（`@complexity O(1)`、`@no_alloc`・`@no_copy`）
     - `0 <= index < values.length` なら `values` の `index` 番目要素への排他参照 `ref mut 'a` を返す。範囲外は `Array.get` / `Array.write` と同一の `TrapKind::BoundsCheck` でトラップする。
     - `[T]` や `[T; N]`（[A41](_completed/A41-fixed-array-mutable-slice.md) 完了後）からも既存の排他スライス引数変換により `Array.at_mut i (ref mut arr)` としてそのまま呼べる。
   - `Array.try_at_mut :: own i64 -> ref mut ['a..] -> Maybe<ref mut 'a>`（`@complexity O(1)`、`@no_alloc`・`@no_copy`・`@no_trap`）
     - 範囲内なら `Some (ref mut elem)`、負数または `>= length` ならトラップせず `None` を返す（[B15](B15-let-else-diverging-guard-binding.md) の `let Some conn = Array.try_at_mut fd (ref mut conns) else return ()` と組み合わせると境界検査 1 回で安全に取り出せる！）。
2. **場所の排他借用構文（edition 2027 以降、[A39](_completed/A39-field-exclusive-borrow.md) と統一）**:
   - 可変な配列 `[T]`・排他スライス `ref mut [T..]`・固定長配列 `[T; N]` の場所 `p` に対し、`ref mut p[i]`（およびそれに続くフィールド経路 `ref mut p[i].field`）を受理する。
   - 評価順序は [A38](_completed/A38-index-evaluation-order.md) と完全に揃え、土台 `p` を共有ガードした状態で添字 `i` を評価し（`p[bump (ref mut p)]` のような添字内での競合変更は `E1014`！）、境界検査の後に要素ポインタ `gep(data, i)` を `ref mut` として貸し出す。
   - **重要（C01 配列リテラル共有／スタックフレーム配列との整合）**: 可変束縛 `let mut arr = [a, b]` がまだスタックフレーム表現の場合や複数参照共有状態の場合、`ref mut arr[a..b]`（C08）と全く同じ一意ヒープ実体化／インプレース規則を適用し、返された `ref mut 'a` が指すアドレスが借用生存中に決して移動・解放されないことを保証する。
3. **所有権・借用規則（A31 完全準拠）**:
   - 返された `ref mut 'a` はコンテナ全体の排他 loan を保持する（同一配列の異なる 2 要素を同時に排他借用したい場合は既存の `Array.split_at_mut` を使うため、実行時のエイリアス衝突は静的に 0 件！）。
   - 返された `ref mut 'a` を通じて借用を含む値を書き込んだ場合、[A31](_completed/A31-in-place-writes-keep-stored-borrows.md) の格納借用規則により元の配列／スライスの所有者に借用が確実に記録される。

## 設計

1. `src/check/builtins.rs`・`src/llvm_bulk.rs` に `ArrayAtMut`・`ArrayTryAtMut` を追加する（`Maybe<ref mut 'a>` は非 Null ポインタの niche 最適化 `PM01` により単一ポインタ `ptr` になり、範囲外は `null` を返すだけの極小コードになる！）。
2. `src/check/checker_expr.rs`・`src/ownership/checker_body.rs`・`src/llvm/emitter_expr.rs` の [A39](_completed/A39-field-exclusive-borrow.md) 排他場所経路に配列・排他スライス・固定長配列の単一添字投影を追加する。
3. `src/ownership/call_facts.rs` で `Array.at_mut` / `try_at_mut` の返り値参照を通じた書き込みがコンテナ所有者へ伝播することを登録・検証する。
4. `docs/language.md`・`Tsuzuri-Reference`・`tests/std_argument_order.rs` を更新する。

## テスト計画

- レコード配列 `let mut conns: [Conn]`（所有 `[ubyte]` や `string` フィールドを持つ非 `Copy` レコード）に対して `ref mut conns[i]` / `Array.at_mut` で要素を関数へ渡し、フィールドと内部スライスをインプレース書き換えした際に `Alloc.count` の追加確保が `0` 回で、リーク・二重解放が起きないことを native / WASM × `-O0` / `-O3`（ASan 含む）で検証する。
- `Array.try_at_mut (-1)`・`try_at_mut len` がトラップせず `None` を返し、`Array.at_mut (-1)`・`at_mut len` が `BoundsCheck` でトラップすることを検証する。
- **安全性テスト（必須）**:
  - `let e = ref mut arr[0]` の生存中に `arr` を読む／書く／move する／もう 1 回 `ref mut arr[1]` を取るコードがすべて `E1014` で拒否されること。
  - `ref mut arr[mutate (ref mut arr)]` の添字評価中の自己変更が `E1014` で拒否されること。
  - 局所変数の参照 `ref local` を `deref (Array.at_mut 0 (ref mut outer)) = ref local` で外側配列へ格納してスコープを抜ける不正コードが `E1013`（A31）で拒否されること。

## 受け入れ条件

- [ ] `Array.at_mut`・`Array.try_at_mut` および `ref mut arr[i]`（と `ref mut arr[i].field`）が `[T]`・`ref mut [T..]`・`[T; N]` に対して確保ゼロで動作する。
- [ ] A31（格納借用追跡）・A38（添字評価中の土台保護）・C08（一意実体化）のすべてのメモリ安全性不変条件が保たれている。
- [ ] `tests/std_argument_order.rs`・`docs/language.md`・`Tsuzuri-Reference`・`gen-docs.mjs --check` が通過する。

## 対象外

- ランタイムで添字 `i != j` を検査して 2 要素を同時に借りる `get_many_mut`（既存のゼロコストな `Array.split_at_mut` で安全に表現できるため対象外）。
