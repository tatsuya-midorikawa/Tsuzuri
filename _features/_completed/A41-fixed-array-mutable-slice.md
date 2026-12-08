# A41: 固定長配列 `[T; N]` から排他スライス `ref mut [T..]` への変換

| 項目 | 内容 |
| --- | --- |
| ID | A41 |
| 優先度 | P2（スタック固定長配列とヒープ配列でインプレース更新関数を共有でき、ゼロ確保コードの再利用性が上がる） |
| 規模 | M |
| 依存 | [A16](A16-fixed-arrays.md), [C08](C08-mutable-slices.md), [A39](A39-field-exclusive-borrow.md) |
| 後続 | – |
| 関連 | [A31](A31-in-place-writes-keep-stored-borrows.md), [C13](C13-array-bulk-memcpy-and-copy-within.md) |
| 状態 | done（2026-12-08） |
| 起票 | 2026-12-06（`roc-deflate` を参考にした DEFLATE 実装と `libdeflate` v1.25 の比較検証から起票） |
| 承認 | 委任で決定（2026-12-08。[A16](A16-fixed-arrays.md) の「固定長配列の排他スライスは `E1005`」を改訂し、`slice_of_fixed_array` を退役させて可変固定長配列からの排他スライスを受理） |
| 改善する劣位 | 固定長配列 `[T; N]` から共有スライス `ref [T]` は作れるのに排他スライス `ref mut [T..]` が作れず、`Array.write`・`Array.fill`・`Array.sort_in_place`・`Simd.store` 等のインプレース関数をスタック配列へそのまま渡せない |
| 主な影響ファイル | `src/check/checker_expr.rs`, `src/ownership/checker_body.rs`, `src/ownership/call_facts.rs`, `src/llvm/emitter_expr.rs`, `tests/fixed_arrays.rs`, `docs/language.md`, `docs/architecture.md` |

## 目的

名前付きの可変な固定長配列（`let mut a: [T; N]`、`ref mut [T; N]`、および A39 の可変レコードフィールド経路）から、共有スライス `ref a[start..end]` と対称に**排他スライス `ref mut [T..]`** を作成・変換できるようにする。これにより、`Array.fill`・`Array.blit`・`Array.sort_in_place`・`Simd.store` や利用者定義の `ref mut [T..]` ヘルパー関数を、ヒープ確保なしのスタック固定長配列に対してもそのまま呼び出せるようにする。

## 現状

- `docs/language.md`（固定長配列 `[T; N]` の節）では、名前付きの固定長配列から `ref values[a..b]` で `ref [T]` を作れ、`ref [T]` 引数へ自動変換できる一方、「固定長配列の排他スライスは作れません（`E1005`）」と定められている。
- 今回の DEFLATE 実装では、Huffman 構築の作業領域 `len_counts: [i64; 18]`・`precode_lens: [ubyte; 19]` をヒープ確保ゼロの固定長配列へ移した際、読み取り側の `gen_codewords`／`build_decode_table` には `ref len_counts[0..<18]` で渡せたのに対し、書き込み側の `compute_length_counts` へは `ref mut [i64..]` として渡せず、固定長配列専用のシグネチャ `ref mut [i64; 18]` へ書き直す必要があった。
- 一方、可変配列 `[T]` のスタックリテラルから排他スライスを作る際のヒープ昇格は、スライスの記述子 `{ ptr, i64 }` が要素ポインタを直接指すためだが、固定長配列 `[T; N]` 自体は値型の連続領域であり、借用生存期間中は所有者スロットのアドレスが固定されているため、`Array.write` 等によるインプレース上書き（旧要素の drop ＋新要素の書き込み）はヒープ昇格なしで直接スタック領域に対して安全に実行できる。

## 仕様（案）

- 以下の 2 箇所で固定長配列から排他スライス `ref mut [T..]` を受理する：
  1. 明示的排他スライス式: `ref mut values[start..<end]`（edition 2028 の閉区間 `..`・`<..`・`<..<`・`^k` を含む）。対象は `let mut` の固定長配列束縛、`ref mut [T; N]`、または A39 が許す可変レコードフィールドの固定長配列。範囲外は通常の排他スライスと同様に `TrapKind::BoundsCheck` でトラップ。
  2. 全体排他スライスへの自動変換: `ref mut [T..]` を期待する関数実引数や束縛へ、`ref mut values` または `let mut` 固定長配列（既存 `[T]` と同じ規則）を渡した場合、`[0, N)` を指す `ref mut [T..]` へ変換する。
- 一時値の固定長配列・不変束縛 `let`・共有参照 `ref [T; N]`・`const` 静的データからの排他スライスは従来どおり `E1014`／`E1013` で拒否する。
- 排他スライス生存中の元配列への読み書き・move・重複借用は `E1014` で拒否し、書き込みによる借用伝播（A31）も配列 `[T]` の排他スライスと同一規則を適用する。
- `Array.split_at_mut`・`Array.write`・`Array.swap_in`・`Array.sort_in_place`・`Simd.store` 等の全排他スライス API がそのまま動作する。
- （あわせて検討）`docs/language.md` の `N <= 1024` 上限（`E1010`）の緩和要否は、スタック消費（特に WASM の 16 MiB・64 KiB tzroutine スタック）への影響を踏まえて別途判断し、本チケットの必須範囲とは分ける。

## 設計

1. 型検査（`src/check/checker_expr.rs`）: 排他スライス式と `ref mut [T..]` 変換の対象型に `Type::FixedArray(element, len)` を追加する（一時値・不変値の拒否は維持）。
2. 所有権・借用検査（`src/ownership/checker_body.rs`, `src/ownership/call_facts.rs`）: 固定長配列からの排他スライス借用を `[T]` と同一の排他 loan として記録し、A31 の格納借用追跡（非平たい要素への書き込み）も固定長配列の所有者に正しく結び付ける。
3. LLVM 下降（`src/llvm/emitter_expr.rs`）: 固定長配列のスタック／フィールドスロット先頭ポインタと静的長 `N` から範囲検査を行い、`{ gep(base, start), end - start }` の `{ ptr, i64 }` 記述子を作る（ヒープ確保ゼロ）。`Drop` を持つ要素型でも、固定長配列の所有者が破棄時に `[0, N)` を昇順 drop するため、`Array.write` が旧要素を drop して新要素を書き込む契約と完全に整合する。
4. `docs/language.md`・`Tsuzuri-Reference` の固定長配列および排他スライスの節を更新する。

## テスト計画

- `tests/fixed_arrays.rs` に、固定長配列から `ref mut arr[a..<b]`・`ref mut arr` を作って `Array.write`・`Array.fill`・`Array.sort_in_place`・`Array.split_at_mut`・`Simd.store`・ユーザー定義 `ref mut [T..]` 関数へ渡すテストを追加する（native / WASM、`-O0` / `-O3`）。
- 非 `Copy` 要素（`string`、ユーザー `Drop` 型）を持つ固定長配列の排他スライス書き換えで二重解放・リークがないことを ASan を含め検証する。
- 借用違反（排他スライス生存中の元固定長配列読み取り・move、不変固定長配列・一時値からの `ref mut` スライス、A31 の局所借用格納）が正しく `E1013`／`E1014` になることを確認する。
- ヒープ確保が 0 回であること（`Alloc.count`／`@no_alloc`）を検証する。

## 受け入れ条件

- [x] 名前付きの可変な固定長配列 `[T; N]`（および `ref mut [T; N]`・A39 の可変フィールド）から `ref mut [T..]` 排他スライスを作成・変換でき、ヒープ確保なしで動作する。
- [x] `Copy`・非 `Copy`・ユーザー `Drop`・借用含有要素のすべてでメモリ安全性と A31 の借用規則が保たれる。
- [x] 不変値・一時値・重複借用が引き続き `E1013`／`E1014` で拒否される。
- [x] `docs/language.md`・`Tsuzuri-Reference` が更新されている（分割章ソース `docs/language/03-types-and-memory.md`・`docs/architecture/04-ownership-and-lowering.md` を更新。合成はバッチトレイン統合時に実施）。

## 対象外

- 固定長配列の静的サイズ上限（`1024`、`E1010`）およびフレーム上限（`64 KiB`）の変更。
- 固定長配列から配列全体置換を許す `ref mut [T]` への変換（長さが変わりうるため不可）。

## 実装・検証結果

- **実装内容**:
  1. 型検査（`src/check/checker_expr.rs`）: `slice_expr_inner`・`whole_view`・`exclusive_borrow`・`coerce_slice_argument`・`apply_piped`・`argument_hint` および記号借用 `&mut` の期待型ヒントを `Type::FixedArray(element, _)` へ拡張し、明示的排他スライス（`ref mut arr[a..<b]`、edition 2028 の `..`・`<..`・`<..<`・`^k` を含む）・全体排他スライス変換（`ref mut arr`・`&mut arr`・実引数補完・パイプライン `|>`）・A39 可変レコードフィールド経路を受理するようにした。`DiagnosticKind::SliceOfFixedArray` はレジストリ互換性維持のため `RETIRED` へ移行し、全体置換を許す `ref mut [T]` への変換は従来どおり `E1003` で拒否した。
  2. 所有権・借用検査（`src/ownership/checker_body.rs`, `src/ownership/call_facts.rs`）: 既存の `exclusive_slice`・A39 フィールド借用規則・A31 格納借用規則をそのまま適用し、`sink_type` の正規化にも `Type::FixedArray` を追加した。不変束縛・共有参照・一時値・`const` 定数・排他借用生存中の競合アクセス・A31 局所借用格納がすべて `E1014`／`E1013` で拒否されることを確認した。
  3. LLVM 下降（`src/llvm/emitter_expr.rs`, `src/llvm_frame.rs`）: 固定長配列スロット先頭ポインタと静的長 `N` から境界検査を経て `{ gep(base, start), end - start }` の `%tz.array` 記述子をヒープ確保ゼロで構築し、定数文字列フレームや入れ子スタック配列を含む場合のみ `own_heap_storage` で安全に移送した。
- **検証結果**:
  - `cargo fmt --all -- --check`・`cargo clippy --locked --workspace --lib --bins -- -D warnings` 通過。
  - `cargo nextest run --locked --test suite_stdlib --test suite_ownership --test suite_frontend` 全 1,301 件通過（`tests/fixed_arrays.rs` の Native / WASM `-O0`・`-O3` E2E・`Alloc.since` ヒープ確保 0 回・ユーザー `Drop` 解放順序・A31/借用拒否網羅テスト、および `tests/diagnostic_kinds.rs` 含む）。
  - `node tests/features.mjs target/debug/tsuzuri fixed_arrays` 全 24 ケース＋境界外トラップ 8 件（Native / WASM `-O0`・`-O3`、`live == 0` リーク検査付き）通過。
