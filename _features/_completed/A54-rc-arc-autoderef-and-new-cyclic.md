# A54: Rc / Arc の後置読み取り自動参照外し（autoderef）と循環弱参照構築 new_cyclic

| 項目 | 内容 |
| --- | --- |
| ID | A54 |
| 優先度 | P1 |
| 規模 | M |
| 依存 | [C10](C10-shared-ownership.md), [C24](C24-arena-inplace-cyclic-and-place-indexing.md) |
| 後続 | A55 |
| 状態 | done |
| 主な影響ファイル | `src/check.rs`, `src/check/builtins.rs`, `src/check/checker_expr.rs`, `src/recursive.rs`, `src/llvm_shared.rs`, `src/effects.rs`, `src/pinned_rules.rs`, `tests/rc.rs`, `tests/fixtures/rc/Main.tz`, `tests/features.mjs`, `docs/language/05-control-and-expressions.md` |

## 実装者向け早見

- 範囲: (1) 読み取り専用の後置射影（`.field`・`.length`・読み取り `[index]`・共有スライス `ref shared_arr[a..b]`）において、`Rc<'a>` および `Arc<'a>`（とそれらの参照）を `Rc.get` / `Arc.get` 相当で自動参照外し（`autoderef`）する。(2) 自己・相互の弱参照 `Rc.Weak<'a>` / `Arc.Weak<'a>` を持つ共有ノードを `Mutex<Maybe<Weak<...>>>` なしで 1 回構築できる組み込み関数 `Rc.new_cyclic`・`Arc.new_cyclic` を追加する。
- 非競合境界（厳守）: Lane 1（`G80`）との衝突を防止するため、`Cargo.toml`、`Cargo.lock`、`crates/*/Cargo.toml`、`src/lib.rs`、`src/package.rs`、`src/main.rs`、`src/driver*`、`src/guide*`、`src/fix.rs`、`src/canonical.rs`、`src/parse_canonical.rs`、`vsc/**`、`guide/**`、`scripts/**`、`spec/**`、`tests/conformance/**`、`tests/suite_frontend.rs`、`docs/stability.md`、`docs/language/01-*`、`docs/language/03-*`、`docs/language/04-*`、`README.md`、および遅延合成ホットスポットは編集しないこと。

## 目的

`Rc` / `Arc` を用いた共有オブジェクトグラフにおいて、フィールド参照や添字アクセスのたびに必要だった `(Rc.get (ref node)).field`・`(Arc.get p).id` のボイラープレートを、参照カウントの暗黙増減を一切導入せずに解消する。あわせて、構築時点で自身の `Weak` を子ノードや自身のフィールドに保持できる `new_cyclic` を提供する。

## 着手条件と停止条件

### 着手条件

- `C24` のコミットが完了した `train/batch-11-lane-2` 上で続けて実装する。

### 停止条件

- `Rc` / `Arc` に対する暗黙の参照カウント加算（暗黙 `share`）が発生する設計になった場合。
- `new_cyclic` のコールバック実行中に `upgrade` を呼んだ際、未初期化の値領域が読み取られる経路が存在する場合。

## 仕様

### 1. `Rc<'a>` / `Arc<'a>` の読み取り後置自動参照外し

- 対象位置:
  - フィールドアクセス `expr.field` および組み込み `.length`（`checker_expr.rs::field_access`）
  - 読み取り添字アクセス `expr[key]` および共有スライス `ref expr[a..b]` のベース式
- 対象型: `Rc<T>`・`Arc<T>`（`Type::Shared(inner, SharedKind::Rc | SharedKind::Arc)`）およびそれらへの参照（`ref Rc<T>`、`Rc<Rc<T>>` 等の多段連鎖を含む）。`Rc.Weak` / `Arc.Weak` は失敗しうるため対象外とする。
- lowering と借用検査:
  - 各 `Rc<T>` / `Arc<T>` の段を `Rc.get` / `Arc.get`（ベースが一時値の場合は一時局所スロットへの共有借用 `BorrowOperand` を経由）へと展開し、返却参照がベースの loan を正確に引き継ぐ（借用中に元の `Rc`/`Arc` を move すれば `E1014`、一時値からの借用脱出は `E1013`）。
  - 参照カウントの増減・ヒープ確保・トラップは一切発生しない（`@no_alloc`・`@no_copy`・`@no_trap`）。
  - 左辺への代入（`rc_node.field = 1`、`rc_arr[0] = 1`）や `ref mut rc_arr[0..1]` は共有不変のため従来どおりコンパイルエラーとする。

### 2. `Rc.new_cyclic` / `Arc.new_cyclic`

- シグネチャ:
  - `Rc.new_cyclic :: (Rc.Weak<'a> -> 'a) -> Rc<'a>`
  - `Arc.new_cyclic :: (Arc.Weak<'a> -> 'a) -> Arc<'a>`
- 動作とメモリ順序:
  1. `Rc.new` / `Arc.new` と同一のレイアウト（再帰型を含む場合は先頭に `%tz.rec.header` を持つ `shared_block`）を `@tz.alloc` で 1 回確保する。
  2. カウンタを `strong = 0`、`weak = 2`（強い所有者グループが保持する基準カウント `1` ＋ コールバック引数として渡す所有 `Weak<'a>` の `1`）で初期化する。
  3. 確保したブロックポインタを `Rc.Weak<'a>` / `Arc.Weak<'a>` 値として初期化関数 `init` を 1 回呼び出す。
     - `init` 実行中は `strong == 0` であるため、`Rc.strong_count` は `0`、`Rc.weak_count` は `1` を返し、`Rc.upgrade` / `Arc.upgrade` は既存の 0 判定により必ず `Maybe.None` を返す（未初期化の値領域は絶対に読まれない）。
     - `init` が引数の `Weak` を破棄した場合は `weak` が `2 -> 1` に減るだけでブロックは解放されない。`init` が引数の `Weak` を戻り値 `'a` 内に保持した場合は `weak == 2`（公開 `weak_count == 1`）が維持される。
  4. `init` が返した `'a` をブロックの値フィールドへ格納した後、`strong` を `1` に設定する（`Rc` は通常 store、`Arc` は他スレッドへの値公開を保証するため `store atomic i64 1, ptr %strong release, align 8`）。
  5. 構築された `Rc<'a>` / `Arc<'a>` を返す。
- 効果・所有権分類:
  - `effects.rs`: `Effect::Rc`、`alloc = true`、コールバック呼び出し効果を伝播する（`Array.init` 等のコールバック受け取り組み込みと同様）。
  - `call_facts.rs` / `pinned_rules.rs` / `builtins.rs`: `Builtin::RcNewCyclic`・`Builtin::ArcNewCyclic` を全表へ漏れなく登録する。

## 設計

- `checker_expr.rs` に読み取り専用の自動参照外しヘルパー `autoderef_read(&mut self, value: TypedExpr) -> TypedExpr` を設け、`Type::Reference` は `Dereference` で、`Type::Shared(inner, Rc | Arc)` は `BorrowOperand` + `Builtin::RcGet` / `Builtin::ArcGet` + `Dereference` で剥がす構造にすると、既存の `TypedExpr` 所有権検査・LLVM 生成が変更なしでそのまま動作する！

## 実装手順

1. `Builtin::RcNewCyclic`・`Builtin::ArcNewCyclic` と `SharedOperation::NewCyclic` を `src/check.rs`・`src/check/builtins.rs`・`src/llvm_shared.rs`・`src/effects.rs`・`src/ownership/*`・`src/pinned_rules.rs` に実装する。
2. `src/check/checker_expr.rs` の読み取り後置射影（`field_access`、読み取り `index_access_inner`、共有 `slice`）に `Rc` / `Arc` の自動参照外しを導入する。
3. `tests/rc.rs` および `tests/fixtures/rc/Main.tz` に、多段 `Rc`/`Arc` の `.field`・`.length`・`[i]` アクセス、借用寿命検査（`E1013` / `E1014`）、代入拒否、`Rc.new_cyclic` / `Arc.new_cyclic`（コールバック中の `upgrade == None`、構築後の `upgrade == Some`、反復解放、リーク 0）のテストを追加する。
4. `docs/language/05-control-and-expressions.md` の `### Rc / Arc` 節を更新する。
5. 対象テスト通過を確認し、本チケットを `_features/_completed/` へ移動して状態を `done` にしコミットする（末尾 `[skip ci]`）。

## テスト計画

- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership rc`
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_types effects`
- `node scripts/slot.mjs -- cargo build --locked --bin tsuzuri && node tests/features.mjs target/debug/tsuzuri rc`

## 受け入れ条件

- [x] `Rc<Record>` / `Arc<Record>` / `ref Arc<Record>` に対する `.field`、および `Rc<[T]>` / `Arc<[T]>` に対する `.length`・`[i]`・`ref ...[a..b]` が `Rc.get` / `Arc.get` なしで動作し、参照カウントを増減しない
- [x] `Rc` / `Arc` 経由のフィールド代入・要素代入はコンパイルエラーとして拒否される
- [x] `Rc.new_cyclic` / `Arc.new_cyclic` が構築中の `upgrade` で `None`、構築後の `upgrade` で `Some` を返し、破棄時にメモリリークしない
- [x] native と WebAssembly（`-O0` / `-O3`）で全テストが通過する

## 実装と検証（2026-12-10）

- **`Rc` / `Arc` の読み取り専用後置自動参照外し（`src/check/checker_expr.rs`）**:
  - `Checker::autoderef_read` を実装し、読み取り専用の `field_access`（`.field`・`.length`）、読み取り `index_access_inner`／`multi_index_inner`（`rc_arr[i]`・`rc_arena[h]`・`ref rc_tensor[...]`）、および共有 `slice_expr_inner`（`ref rc_arr[a..b]`）において `Type::Reference` と `Type::Shared(inner, SharedKind::Rc | SharedKind::Arc)` の多段連鎖を `Rc.get`／`Arc.get`＋`Dereference` へ展開（`Rc.Weak`／`Arc.Weak` は対象外）。
  - 参照カウント操作・ヒープ確保・トラップを一切発生させず（`@no_alloc`・`@no_copy`・`@no_trap`）、ベースの loan 継承・一時値寿命検査（`E1013`）・借用中の移動拒否（`E1014`）・書き込み／`ref mut` 拒否を維持。
- **循環弱参照構築 `Rc.new_cyclic` / `Arc.new_cyclic`（`src/check.rs`・`src/check/builtins.rs`・`src/recursive.rs`・`src/llvm_shared.rs`・`src/effects.rs`・`src/pinned_rules.rs`）**:
  - `Builtin::RcNewCyclic`・`Builtin::ArcNewCyclic` および `SharedOperation::NewCyclic` を全表へ追加し、`src/recursive.rs` の有限値検査で `Rc.Weak`／`Arc.Weak` 経由の自己・相互参照レコードを `Maybe` ラッパーなしで許容（強い `Rc`／`Arc` 単独循環は引き続き `E1010`）。
  - `src/llvm_shared.rs` で `strong = 0`・`weak = 2` のブロックを 1 回確保して `init` を呼び出し（`init` 実行中の `upgrade` は `strong == 0` により常に `None`）、返却値格納後に `Rc` は通常 store、`Arc` は `store atomic i64 1, ptr %strong release, align 8` で公開。
- **検証**:
  - `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`suite_ownership`（`rc` 全 124 件）、`suite_types`（`effects` 全件含む）、および `node tests/features.mjs target/debug/tsuzuri rc`（Native／WASM／WASM threads `-O0`／`-O3` 全 43 ケース＋リーク検査）PASS。
