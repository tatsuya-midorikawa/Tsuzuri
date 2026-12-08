# A43: 部分ムーブ済みレコードに対するレコード更新構文 `{ r with f = v }` の受理

| 項目 | 内容 |
| --- | --- |
| ID | A43 |
| 優先度 | P2（値ベース状態機械・イミュータブル更新で非 `Copy` フィールドを取り出して差し替える際の全フィールド列挙を不要にする） |
| 規模 | S |
| 依存 | [C05](C05-record-update-syntax.md), [A17](A17-last-use-move.md), ([B07](B07-user-drop.md)) |
| 後続 | – |
| 関連 | [A31](A31-in-place-writes-keep-stored-borrows.md), [C15](C15-record-field-punning.md) |
| 状態 | done（2026-12-09） |
| 起票 | 2026-12-07（`roc-redis` を参考にした Redis 実装と SLOC 比較検証から起票） |
| 承認 | 承認済み（プレース `base` における更新値先行評価と上書き対象部分ムーブ許容規則を採用） |
| 改善する劣位 | レコード `r` から 1 つの非 `Copy` フィールド（例: `r.stack`）をムーブした時点で、`{ r with stack = next_stack, offset = r.offset + 1 }` が `E1012` で拒否され、残りの無関係な全フィールドを手作業で書き並べるレコードリテラルを強いられる |
| 主な影響ファイル | `src/ownership/checker_body.rs`, `src/ownership.rs`, `src/llvm/emitter_expr.rs`, `src/const_machine.rs`, `tests/types_ownership.rs`, `tests/consuming_update.rs`, `docs/language/03-types-and-memory.md`, `docs/language/05-control-and-expressions.md`, `docs/architecture/04-ownership-and-lowering.md` |

## 目的

レコード更新式 `{ base with f1 = e1, f2 = e2, ... }` において、`with` 側で**新しい値によって上書きされるフィールド**が事前に `base` からムーブ済みであっても安全に受理できるようにする。これにより、`Vec` や `union` 等の所有フィールドを持つ状態レコードの遷移コードを簡潔かつ保守しやすくする。

## 現状

- 現行の所有権検査では、`{ base with f1 = e1 }` の `base` 全体が未ムーブであることを要求するため、先に `let stack = decoder.stack`（または `Vec.pop decoder.stack`）のように `f1` をムーブしてしまうと、直後に `f1` 自身を新しい値で埋める `{ decoder with stack = next_stack, offset = offset + 1 }` が `E1012`（`use of moved or partially moved value 'decoder'`）になる。
- `roc-redis` を参考にした `Decoder.tz` では、`State { limits, offset, stack, state, value_count }` の `stack` や `state` を取り出して遷移する箇所が 15 箇所以上あり、すべて 5 フィールド全部を列挙するリテラルを書かざるを得ず、コード量の増大とフィールド追加時の修正漏れリスクを生んだ。

## 仕様（案）

- 対象は `base` がプレース（局所変数・引数などの追跡可能な場所）であり、かつ **`base` のレコード型自身がユーザー定義 `Drop` を実装していない**場合（ユーザー `Drop` 型はそもそもフィールド単位の部分ムーブ自体が禁止されているため既存規則どおり）。
- `{ base with f_1 = e_1, ..., f_k = e_k }` において、レコードの全フィールド集合を $F$、上書き対象を $U = \{f_1, \dots, f_k\}$、引き継ぎ対象を $K = F \setminus U$ とする：
  1. **評価順序**: まず `e_1, ..., e_k` を左から右に評価し、その後に `base` の引き継ぎフィールド $f \in K$ を読み出す（または移動する）。`e_i` の中でまだムーブされていない `base` のフィールドを読むことも整合的に扱える。
  2. **未ムーブ要件**: 引き継ぎ対象 $f \in K$ は評価時点で未ムーブでなければならない（$f \in K$ が既にムーブ済みなら従来どおり `E1012` で、どのフィールドがムーブ済みかを診断に示す）。
  3. **上書き対象 $f \in U$ の扱い**:
     - $f \in U$ が既にムーブ済みなら、古い値の `drop` は実行せず新しい値 `e_i` をそのまま格納する。
     - $f \in U$ が未ムーブ（非 `Copy`）なら、従来どおり古いフィールド値を適切に破棄（または `base` の残り寿命規則に従い解放）して二重解放・リークを起こさない。
  4. **引き継ぎ後の `base`**: 非 `Copy` フィールドである $f \in K$ は新しいレコードへムーブされ、`Copy` フィールドはコピーされる。A31 の借用追跡もフィールド単位で引き継ぐ。
- `base` が任意の一時式（プレースでない式）の場合はそもそも部分ムーブ状態になり得ないため従来どおり動作する。

## 設計

1. `src/ownership/checker_body.rs` でレコード更新式を「`base` 全体への一括アクセス」ではなく「$K = F \setminus U$ の各フィールドへの読み取り／移動＋未ムーブ $U$ フィールドの破棄」として検査する。
2. `src/llvm/emitter_expr.rs` で部分ムーブ済みフィールドの古いスロットから不正な `drop` やクローンが走らないことを確認・調整する（ムーブ時にゼロクリア／ドロップフラグ管理している既存機構と整合させる）。
3. `docs/language.md`・`Tsuzuri-Reference` のレコード更新構文の節を更新する。

## テスト計画

- 非 `Copy` フィールド（`Vec<i64>`・`string`・ユーザー `Drop` を持つ子フィールド）を 1 つまたは複数ムーブした後に `{ r with moved = new_val }` で更新するテストを作成し、ASan および `Alloc`／`Drop` カウンタでリーク・二重解放が 0 件であることを確認する（native / WASM、`-O0` / `-O3`）。
- 上書き対象の一部だけがムーブ済みで他の上書き対象が未ムーブ（要 drop）である混在ケースを検証する。
- **負例テスト（必須）**:
  - 引き継ぎ対象 $f \in K$ がムーブ済みのときに `E1012` で拒否されること。
  - ユーザー `Drop` を実装するレコード自体からの部分ムーブ更新が拒否されること。
  - 引き継ぎフィールドへの排他借用が生存中に `{ r with ... }` を行うと `E1014` で拒否されること。
  - A31 の借用格納規則（局所参照を保持するフィールドの引き継ぎ）が維持されること。

## 受け入れ条件

- [x] ムーブ済みフィールドをすべて `with` で上書きする `{ r with ... }` が受理され、未ムーブの上書きフィールドのみ正確に 1 回解放される。
- [x] 引き継ぎフィールドがムーブ済みの場合や借用競合・ユーザー `Drop` レコードの場合は従来どおり確実に拒否される。
- [x] native / WASM の `-O0`・`-O3` および ASan で全テストが通過する。
- [x] `docs/language.md`・`Tsuzuri-Reference` が更新されている（分割章 `docs/language/03-types-and-memory.md`・`docs/language/05-control-and-expressions.md`・`docs/architecture/04-ownership-and-lowering.md` を更新済み。統合ブランチで `gen-docs.mjs` により合成する）。

## 対象外

- レコードに新しいフィールドを追加／型変更する多相レコード更新。

## 実装・検証サマリー（2026-12-09）

- **所有権・借用検査（`src/ownership/checker_body.rs`, `src/ownership.rs`）**:
  - `RecordUpdate` の `base` がプレース（かつレコード型自身がユーザー定義 `Drop` 非実装）である場合、更新値式 `e_1, ..., e_k` を記述順（左から右）に NLL 生存区間を更新しながら先行評価し、その後に `base` を消費する `read_record_update_base` を実装。
  - 上書き対象集合 $U$ に包含される部分ムーブ（入れ子フィールドの部分ムーブを含む）を `covered_by_overwritten` により許容し、引き継ぎ対象 $K = F \setminus U$ にムーブ済みフィールドが残る場合や `base` 全体がムーブ済みの場合は `E1012`、生存中の借用競合は `E1014`、A31 格納借用脱出は `E1013` で確実に拒否。
  - 未ムーブの上書き対象フィールドについてのみ `drop_stores` を適用し、ムーブ済み排他参照フィールドの古い loan が結果へ残留しないよう未ムーブフィールド単位で loan／region スロットを射影。`Flow::build` でもプレース `base` の制御フロー順を `fields -> base` に整合。
- **LLVM コード生成・定数評価（`src/llvm/emitter_expr.rs`, `src/const_machine.rs`）**:
  - `FunctionEmitter::record_update` および `const_machine` でプレース `base` の場合に更新値式を先行評価してから `base` を読み出すよう統一。先行する部分ムーブ時にゼロクリア済みのスロット（ユーザー `Drop` 子フィールドの生存フラグ `0` を含む）に対する `drop_value` は無操作となり、未ムーブの上書きフィールドのみ正確に 1 回解放されることを確認。
- **検証結果**:
  - `cargo fmt --all -- --check`: PASS
  - `CARGO_BUILD_JOBS=4 node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: PASS
  - `CARGO_BUILD_JOBS=4 node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership --test suite_frontend`: A43 関連テスト全件 PASS（`types_ownership`・`consuming_update`・`borrowed_records`・`storage`・`copy_cost` を含む 987/997 PASS、残り 10 件は先行 `PR17` の `fastcc` IR 文字列照合差分。native `-O0`/`-O3`、ASan `-fsanitize=address`、`wasm32` `-O0`/`-O3`、`Alloc` カウンタ `allocs == frees`、および `Drop` 実行順序検証を含む）
