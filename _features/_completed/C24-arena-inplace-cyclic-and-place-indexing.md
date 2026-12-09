# C24: Arena のインプレース更新・スロット先行予約循環構築・プレース添字と多成分排他借用添字

| 項目 | 内容 |
| --- | --- |
| ID | C24 |
| 優先度 | P1 |
| 規模 | L |
| 依存 | [C10](C10-shared-ownership.md), [NC18](NC18-multi-axis-bracket-indexing.md), [NC20](NC20-compound-assignment-and-mutable-index-views.md) |
| 後続 | A54, A55 |
| 状態 | done |
| 主な影響ファイル | `std/Arena.tz`, `src/stdlib.rs`, `src/check/checker_expr.rs`, `src/polymorph/classes.rs`, `src/llvm/emitter_expr.rs`, `tests/arena.rs`, `tests/std_examples.rs`, `tests/fixtures/arena/Main.tz`, `docs/language/05-control-and-expressions.md` |

## 実装者向け早見

- 範囲: (1) `std/Arena.tz` の正準更新 API（`Arena.insert`・`Arena.remove`・`Arena.update`）を `ref mut Arena<'a>` を受け取るインプレース操作に刷新し、従来の消費型パイプライン API を `Arena.insert_owned`・`Arena.remove_owned`・`Arena.update_owned` として併設する。(2) 要素排他参照 `Arena.at_mut`・`Arena.get_mut` を追加する。(3) `Maybe` 型への汚染なしに循環・相互参照グラフを構築する先行予約 API `Arena.reserve`・`Arena.put` を追加する。(4) 単一ハンドルのプレース添字（`g[h]`・`ref g[h]`・`ref mut g[h]`・`g[h].field = v`・`g[h] = v`・`g[h].count += 1`）および 2〜4 要素ハンドルタプルによる同時共有・排他借用添字（`ref g[h1, h2]`・`ref mut g[h1, h2]`）を実装する。
- 非競合境界（厳守）: Lane 1（`G80`）との衝突を防止するため、`Cargo.toml`、`Cargo.lock`、`crates/*/Cargo.toml`、`src/lib.rs`、`src/package.rs`、`src/main.rs`、`src/driver*`、`src/guide*`、`src/fix.rs`、`src/canonical.rs`、`src/parse_canonical.rs`、`vsc/**`、`guide/**`、`scripts/**`、`spec/**`、`tests/conformance/**`、`tests/suite_frontend.rs`、`docs/stability.md`、`docs/language/01-*`、`docs/language/03-*`、`docs/language/04-*`、`README.md`、および遅延合成ホットスポット（`docs/language.md`、`docs/architecture.md`、`docs/benchmarks.md`、`_features/README.md`、`_perfs/README.md`、`_features/GUIDE.md`、`_features/GUIDE-LITE.md`）は編集しないこと。

## 目的

世代付きハンドルコンテナ `Arena<'a>` において、ノード挿入ごとのタプル `match` 分解、単一フィールド変更のためのクロージャ＋レコード再構築、および循環辺を張るための `Maybe<Arena.Handle<T>>` ダミー仮登録ボイラープレートを解消し、所有権と借用検査の安全性を完全に維持したまま配列・レコードと同等の簡潔な記述を可能にする。

## 着手条件と停止条件

### 着手条件

- `origin/main` から分岐した `train/batch-11-lane-2` worktree 上で作業する。
- 重い `cargo`・テスト実行は `node scripts/slot.mjs --` 経由で行う。

### 停止条件

- `unsafe` Rust や新規 C ランタイム関数の追加が必要に見えた場合。
- 非競合境界で禁止したファイルの編集が必要になった場合。

## 仕様

### 1. インプレース正準 API と消費型 `*_owned` の併設（D-59 準拠：対象 `Arena` は常に最終引数）

| 関数 | 型シグネチャ | 動作と無効ハンドル時の挙動 |
| --- | --- | --- |
| `Arena.insert` | `own 'a -> ref mut Arena<'a> -> Arena.Handle<'a>` | 要素をインプレース挿入し新規ハンドルを返す |
| `Arena.insert_owned` | `own 'a -> own Arena<'a> -> (Arena<'a> * Arena.Handle<'a>)` | 従来の所有値消費・タプル返却版 |
| `Arena.remove` | `own Arena.Handle<'a> -> ref mut Arena<'a> -> Maybe<'a>` | 要素を swap-remove で取り出し `Some` で返す（無効・予約中ハンドルは無変更で `None`） |
| `Arena.remove_owned` | `own Arena.Handle<'a> -> own Arena<'a> -> (Arena<'a> * Maybe<'a>)` | 従来の所有値消費版 |
| `Arena.update` | `own Arena.Handle<'a> -> own ('a -> 'a) -> ref mut Arena<'a> -> unit` | 要素を変換関数でインプレース置換（無効・予約中ハンドルは関数未呼出のままトラップ） |
| `Arena.update_owned` | `own Arena.Handle<'a> -> own ('a -> 'a) -> own Arena<'a> -> Arena<'a>` | 従来の所有値消費版 |
| `Arena.at_mut` | `own Arena.Handle<'a> -> ref mut Arena<'a> -> ref mut 'a` | 要素への排他参照を返す（無効・予約中ハンドルはトラップ） |
| `Arena.get_mut` | `own Arena.Handle<'a> -> ref mut Arena<'a> -> Maybe<ref mut 'a>` | 有効なら `Some (ref mut 'a)`、無効・予約中なら `None` |
| `Arena.reserve` | `ref mut Arena<'a> -> Arena.Handle<'a>` | 値を格納せずスロットと世代のみ予約しハンドルを発行する |
| `Arena.put` | `own Arena.Handle<'a> -> own 'a -> ref mut Arena<'a> -> unit` | 予約中スロットへ値をムーブ格納して有効化する（予約中でない・別アリーナ・世代不一致はトラップ） |

### 2. スロット先行予約（`reserve` / `put`）の内部不変条件

- `Slot` の状態表現:
  - **使用中（初期化済み）**: `position >= 0`（`values` 内の密インデックス）、`generation >= 0`
  - **予約中（未投入）**: `position == -2`、`generation >= 0`（`values`・`owners` にはまだ要素を積まない）
  - **空きスロット**: `position` は次の空きスロット番号（末尾 `-1`）、`generation <= -2`（`-1 - next_generation`）
  - **退役スロット**: `position == -1`、`generation == -1`
- この表現により、既存の `position arena handle` は予約中スロットに対して `-2`（`< 0`）を返すため、`contains` は `false`、`get` / `get_mut` / `remove` は `None`、`at` / `at_mut` / `update` は `assert (index >= 0)` で確実にトラップし、未初期化メモリ参照は構造上発生しない。また予約したまま `put` せずに `Arena` が `Drop` された場合も、`values` には初期化済み要素のみが密に並んでいるため安全に解放される。

### 3. 単一ハンドルのプレース添字と多成分排他借用添字

- **単一ハンドル添字 `g[h]`**（`g: Arena<'a>` またはその参照、`h: Arena.Handle<'a>`）:
  - 読み取り: `'a` が `Copy` なら値を返し、`g[h].field` のようなフィールド射影やメソッド実引数暗黙借用では非 `Copy` の `'a` でもコピー・ヒープ確保 0 回で要素を参照する（`Arena.at` と同一のトラップ条件・借用追跡）。
  - 明示借用: `ref g[h]` は `ref 'a`、`ref mut g[h]` は `ref mut 'a` を返す。
  - 左辺プレース代入（`borrows_parameters` 有効時）: `g[h] = val`、`g[h].field = val`、`g[h].count += 1`、タプル代入左辺を受理する。評価順は既存のプレース代入と同じく右辺先行（EVL-012）とし、`g[h1].value = g[h2].value + 1` が借用競合（`E1014`）なしで成立すること。
- **多成分ハンドル添字（2〜4 要素タプルキー）**:
  - `std/Arena.tz` に 2・3・4 個の `Handle<'a>` タプルキーに対する `Index`（出力 `(ref 'a * ref 'a)` 等）および `IndexBorrowMut`（出力 `(ref mut 'a * ref mut 'a)` 等）のインスタンスを実装する。
  - 各ハンドルが有効かつ互いに異なる密位置を指すことを検証し（重複ハンドルまたは無効ハンドルはトラップ）、`Vec.as_mut_slice` と `Array.split_at_mut` を用いて安全な互いに素な排他参照タプルを構築する。
  - D-66d 規則により、`let (a, b) = ref g[h1, h2]` および `let (a, b) = ref mut g[h1, h2]` として記述でき、`ref` / `ref mut` なしの `g[h1, h2]` は `E1042` となる。

## 設計

- 単一ハンドルのプレース添字は、`checker_expr.rs` の添字解決・左辺プレース検査・複合代入検査において `Arena` + `Arena.Handle` を `Arena.at` / `Arena.at_mut` の参照外しプレース（`TypedExprKind::Dereference`）へ型検査段階で脱糖するか、`Index` / `IndexBorrowMut` と統合することで、LLVM バックエンドや高速バックエンドへの新規命令追加を最小化する（`Dereference(Call(Arena.at_mut, ...))` が左辺プレース・A31 格納借用追跡・評価順規則を満たすことを確認し、不足箇所のみ `checker_expr.rs` / `ownership` を拡張する）。
- 新規追加する公開関数の `///` コメントには実行可能な doc-test 例を付与する。

## 実装手順

1. `std/Arena.tz` に `insert` / `insert_owned`、`remove` / `remove_owned`、`update` / `update_owned`、`at_mut`、`get_mut`、`reserve`、`put`、および 1〜4 ハンドルの `Index` / `IndexBorrowMut` 補助実装を追加する。
2. `src/check/checker_expr.rs`（および必要な箇所）で `Arena` の単一ハンドルプレース添字（`g[h]`、`g[h].field`、`ref g[h]`、`ref mut g[h]`、`g[h] = v`、`g[h].field = v`、`g[h].field += v`）を接続する。
3. `tests/arena.rs`（`analyze_with_edition(..., Edition::E2028)` を併用）および `tests/fixtures/arena/Main.tz` を新 API に更新し、先行予約循環構築・プレース添字・多成分排他借用・無効／重複ハンドルトラップ・借用競合 `E1014` のテストを追加する。
4. `docs/language/05-control-and-expressions.md` の `### Arena` 節を最新仕様に更新する。
5. 対象テスト通過を確認し、本チケットを `_features/_completed/` へ移動して状態を `done` にしコミットする（末尾 `[skip ci]`）。

## テスト計画

- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership arena`
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib std_argument_order`
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib std_examples`
- `node scripts/slot.mjs -- cargo build --locked --bin tsuzuri && node tests/features.mjs target/debug/tsuzuri arena`

## 受け入れ条件

- [x] `Arena.insert`・`remove`・`update` がインプレース動作し、`*_owned`・`at_mut`・`get_mut`・`reserve`・`put` が仕様通り動作する
- [x] `reserve` 中のハンドルに対する読み書き・削除が未初期化メモリに触れず安全にトラップまたは `None` となる
- [x] `g[h].field`、`ref g[h]`、`ref mut g[h]`、`g[h].field = rhs`、`g[h1].value = g[h2].value + 1`、`let (n1, n2) = ref mut g[h1, h2]` が動作し、重複ハンドルはトラップ、借用競合は `E1014` となる
- [x] native と WebAssembly（`-O0` / `-O3`）で E2E テストが通過し、リークが 0 である

## 実装と検証（2026-12-10）

- **標準ライブラリ `std/Arena.tz` のインプレース API・先行予約 API・多成分借用添字**:
  - 正準 API（`Arena.insert`・`Arena.remove`・`Arena.update`）を `Vec.__push_mut`・`Vec.pop_mut`・`Vec.as_mut_slice`・`Array.swap_in` による `ref mut Arena<'a>` インプレース操作へ刷新し、所有値消費版を `Arena.insert_owned`・`Arena.remove_owned`・`Arena.update_owned` として併設（全公開関数で D-59 の末尾対象引数規則と実行可能な `tsuzuri run=...` 例を維持）。
  - 要素排他参照 `Arena.at_mut`・`Arena.get_mut`、および未初期化スロットを `Slot { position: -2, generation }` で表現する先行予約 `Arena.reserve`・`Arena.put` を実装し、予約中スロットに対する `contains`（`false`）・`get`／`get_mut`／`remove`／`remove_owned`（無変更で `None`）・`at`／`at_mut`／`update`／`update_owned`／二重 `put`（即時トラップ）および未投入のまま破棄された `Arena` の安全な解放を保証。
  - 1〜4 要素の `Handle<'a>` キーに対する `Index`・`IndexBorrowMut` インスタンス（`Array.split_at_mut` による互いに素な排他参照分割、重複・無効・予約中ハンドルのトラップ検証）および `src/polymorph.rs` の参照・参照タプル出力に対する領域パラメータ付与を実装。
- **単一ハンドルのプレース添字 `g[h]`（`src/check/checker_expr.rs`・`src/ownership/checker_body.rs`）**:
  - `Arena<'a>` + `Arena.Handle<'a>` の単一添字を `Arena.at`／`Arena.at_mut` 呼び出しの参照外しプレースへ型検査段階で脱糖し、非 `Copy` 要素に対するゼロコピー・ゼロ確保フィールド射影（`g[h].field`）、`ref g[h]`、`ref mut g[h]`、`ref mut g[h].field`、Edition 2027 以降の右辺先行プレース代入（`g[h] = val`・`g[h].field = val`・`g[h].count += 1`・文字列複合代入・タプル代入左辺の静的重複検出と互いに素な要素代入許可）および A31 格納借用追跡を接続。
- **検証**:
  - `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`suite_ownership`（`arena`・`mutable_slices`）、`suite_stdlib`（`std_argument_order`・`std_examples`）、`honors_the_exact_specialization_limit`、`stdlib` 単体テスト、`tsuzuri test --doc std --filter Arena`（27 件 PASS）、および `node tests/features.mjs target/debug/tsuzuri arena`（Native／WASM `-O0`／`-O3` 29 ケース＋12 トラップ＋リーク検査）全件 PASS。
