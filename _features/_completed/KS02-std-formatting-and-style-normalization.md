# KS02: `std/` コードベースのスタイル正規化（4スペース統一・`private const` 大文字化・一体記法整理）

| 項目 | 内容 |
| --- | --- |
| ID | KS02 |
| 優先度 | P1（後続 KS03〜KS06 の関数改名前に `std/` のフォーマット・定数命名・関数構文を正規化し、改名差分と整形差分を分離する） |
| 規模 | M |
| 依存 | (KS01) |
| 後続 | KS03, KS04, KS05, KS06 |
| 状態 | done |
| 起票 | 2026-12-11（[GUIDE D-70](../GUIDE.md#d-70-linux-kernel-coding-style-準拠と標準ライブラリ関数名のシンプル化重複排除ks01ks06)。HEAD `434b917f` で確認） |
| 承認 | 承認済み（2026-12-11、D-70） |
| 改善する劣位 | `std/` 104 ファイルのうち 24 ファイルがハードタブ、1 ファイル（`HashMap.tz`）がタブ・スペース混在になっており、`private const` 78 個が `PascalCase`、さらに `def` + `fn` 2行分離（1,829箇所）と `def ... =` 一体記法（1,669箇所）が混在している |
| 手本にする既存実装 | `std/SmallBytes.tz`（`private const INLINE_CAPACITY` と 4 スペース整形）、`scripts/gen-tensor-operators.mjs`（`std/tensor/*.part` からの `std/Tensor.tz` 生成）、`tests/std_argument_order.rs`・`tests/std_examples.rs`・`tests/std_tags.rs` |
| 主な影響ファイル | `std/*.tz`, `std/*.tt`, `std/*.tc`, `std/tensor/*.part`, `tests/std_argument_order.rs` |

## 実装者向け早見

1. **範囲**: 公開 API の名前・型シグネチャ・意味論・生成 IR を一切変えずに、`std/` 全体の ① 4 スペースインデント完全統一（`tsuzuri fmt`）、② 全 `private const` 78 個の `UPPER_SNAKE_CASE` 化、③ `def` + `fn` 分離記法から `def name :: Type = \args ->` 一体記法への統一整理を行う。
2. **触ってはいけない**: `std/` の公開関数名・公開型名・引数順序（D-59）、`///` ドキュメントコメント内の `@complexity`・`@since`・`@see` タグと doc-test の期待出力、`const def` 関数名（関数なので `snake_case` 維持）。
3. **最初に読む**: ① [GUIDE D-70](../GUIDE.md#d-70-linux-kernel-coding-style-準拠と標準ライブラリ関数名のシンプル化重複排除ks01ks06)、② `tests/std_argument_order.rs`（`fn` 行／ラムダ引数の末尾仮引数名を検査しているロジックの確認！）、③ `scripts/gen-tensor-operators.mjs`。
4. **完了の見分け方**: `target/debug/tsuzuri fmt --check std`（および全 `.tz`/`.tt`/`.tc`）が差分 0 で通り、`std/` 内の非コメント行のハードタブが 0 行、非 `UPPER_SNAKE_CASE` の `const` 値宣言が 0 件になり、全テストと doc-test が通る。

## 目的

KS03〜KS06 で標準ライブラリの関数名を変更する前に、`std/` 内部のインデント（タブ混在の解消）・内部定数命名・関数記述スタイルを D-70 の規約へ統一しておくことで、後続 PR の diff を純粋な API 改名だけに保ち、レビューと bisect を容易にする。

## 着手条件と停止条件

### 着手条件

- KS01 は弱依存（スタイル基準は D-70 で確定済みのため独立着手も可能）。

### 停止条件

- **S1**: `tsuzuri fmt` 適用時に `E2000`（`formatterInvalidOutput` または `formatterChangedSemantics`）が発生するファイルがある場合は、手で強引に書き換えずフォーマッタ側の原因を確認して報告する。
- **S2**: 公開 API の差分検査（`tsuzuri api-diff`）で 1 件でも breaking / non-breaking の変化が出る。
- **S3**: 既存の `tests/fixtures/*` の生成 LLVM IR が変化する（内部ローカル変数名や行番号に依存する `--trap-info` / `-g` テストを除き、通常ビルドの実行意味論と公開 ABI は完全不変であること）。

## 現状（HEAD `434b917f` で確認）

1. **インデントの不統一**:
   - ハードタブ使用（24 ファイル）: `Arena.tz`, `ByteWriter.tz`, `Bytes.tz`, `Cbor.tz`, `Checksum.tz`, `Dir.tz`, `Env.tz`, `File.tz`, `Format.tz`, `Gen.tz`, `HashSet.tz`, `Json.tz`, `Map.tz`, `Net.tz`, `Os.tz`, `Path.tz`, `Process.tz`, `Random.tz`, `Regex.tz`, `Set.tz`, `String.tz`, `Time.tz`, `Unicode.tz`, `Utf8String.tz`。
   - タブと 4 スペースの混在（1 ファイル）: `HashMap.tz`。
2. **`private const` の命名**:
   - `SmallBytes.tz`（`INLINE_CAPACITY`）のみ `UPPER_SNAKE_CASE`。
   - 残り 6 ファイル・78 定数は `PascalCase` になっている:
     - `Blas.tz`（4個: `RowMajor`, `NoTrans`, `Trans`, `Limit`）
     - `Lapack.tz`（1個: `Limit`）
     - `Map.tz`（2個: `MaxChunk`, `MergeLimit`）
     - `Set.tz`（3個: `MaxChunk`, `MergeLimit`, `BulkFill`）
     - `Unicode.tz`（22個: `CategoryRuns`〜`FullPool`）
     - `Regex.tz`（66個: `OpMatch`〜`DfaMatchDead`）
   - 公開の `const` 値宣言は `std/` 内に 0 個である（`Utf8Char.tz`・`Unicode.tz` の `const def` は関数）。
3. **`def` + `fn` 分離と一体記法の混在**:
   - `std/` 全体で `def` + `fn` 分離が 1,829 箇所、`def ... =` 一体記法が 1,669 箇所混在している。
   - **重要**: `tests/std_argument_order.rs` が `String`・`Utf8String`・`Regex`・`Bytes`・`Iter` などの同型複数引数関数について、実装側の最後の仮引数名（`text`, `parts`, `bytes`, `iter`, `output`）を検査している。一体記法 `\a b text -> ...` に変換する際も、`std_argument_order.rs` のパーサがラムダ仮引数名を正しく読めるか確認し、必要なら `tests/std_argument_order.rs` の仮引数抽出を一体記法・分離記法の双方に対応させる。

## 変えてはいけない意味

- すべての公開型・公開関数・コンピュテーション式ビルダー操作の名前・シグネチャ・引数順序・効果・権限。
- `std/Tensor.tz` と `std/tensor/*.part` の一致不変条件（`node scripts/gen-tensor-operators.mjs --check`）。

## 仕様

1. **4 スペース統一**: `std/*.tz`・`std/*.tt`・`std/*.tc` および `std/tensor/*.part` のすべてで、コメント・文字列リテラル外にハードタブ `\t` を残さず、`tsuzuri fmt --check` が全ファイルで成功する状態にする。
2. **`private const` の `UPPER_SNAKE_CASE` 化**: 上記 6 ファイル（`Blas`, `Lapack`, `Map`, `Set`, `Unicode`, `Regex`）のすべての `private const` を `UPPER_SNAKE_CASE`（例: `ROW_MAJOR`, `MAX_CHUNK`, `OP_MATCH`, `CATEGORY_RUNS`）へ改名する。
3. **関数定義の一体記法化**: `def name :: Type` と直後の `fn name a b = body` に分かれている宣言を、`def name :: Type = \a b -> body`（引数なし定数関数は `def name :: Type = body`、再帰は `def rec name :: Type = \a b -> body`）へ統一する（ただし単一引数パターン分解や `where` ガード等で `fn` が必要な箇所がある場合は構文規則に従う）。

## 設計

- `std/Tensor.tz` は直接編集せず、`std/tensor/01-types-and-views.part`〜`07-sorting-and-sets.part` を編集したうえで `node scripts/gen-tensor-operators.mjs` を実行して再生成する。
- `tests/std_argument_order.rs` が `fn name ...` 行だけでなく `def name :: ... = \params ->` のラムダ仮引数リストからも最後の仮引数名を取得できるよう、手順 1 で先にテストハーネスを確認・対応させる。

## 実装手順

### 手順 1: `private const` の `UPPER_SNAKE_CASE` 化と `tsuzuri fmt` 適用

- **変更**: `std/{Blas,Lapack,Map,Set,Unicode,Regex}.tz`, タブを含む `std/*.tz` 25 ファイル
- **内容**:
  1. 6 ファイルの `private const` と同一ファイル内の参照箇所を `UPPER_SNAKE_CASE` に書き換える。
  2. `cargo build --locked` 後、`target/debug/tsuzuri fmt std` を実行して `std/` 全ファイルのインデントを 4 スペースに揃える。
- **確認**:
  ```sh
  target/debug/tsuzuri fmt --check std
  node scripts/gen-tensor-operators.mjs --check
  cargo nextest run --locked --test std_argument_order --test std_examples --test std_tags
  ```

### 手順 2: `def` + `fn` 分離記法の一体記法への整理

- **変更**: `tests/std_argument_order.rs`（必要な場合）, `std/*.tz`, `std/*.tc`, `std/tensor/*.part`
- **内容**:
  1. `tests/std_argument_order.rs` の末尾仮引数名検査が `def ... = \... ->` 形式も検査することを確認・対応する。
  2. `std/` 内の `def` + `fn` 分離宣言を `def ... = \... ->` に統一し、`std/tensor/*.part` 更新後に `node scripts/gen-tensor-operators.mjs` と `tsuzuri fmt` を実行する。
- **確認**:
  ```sh
  target/debug/tsuzuri fmt --check std
  node scripts/gen-tensor-operators.mjs --check
  node scripts/gen-docs.mjs --check --bin target/debug/tsuzuri
  cargo nextest run --locked --test std_argument_order --test std_examples --test std_tags
  ```

### 手順 3: 全体回帰検証（doc-test・行番号依存テスト確認）

- **変更**: `std/` の行番号を固定期待値として持つテストがあれば行番号のみ更新（意味・コードは不変）
- **確認**:
  ```sh
  target/debug/tsuzuri test --doc std
  node scripts/slot.mjs -- cargo nextest run --locked --workspace
  node scripts/check-pr-ready.mjs
  ```

## テスト計画

- `target/debug/tsuzuri fmt --check std`（全 `std` ファイルが正準 4 スペースであること）
- `cargo nextest run --locked --workspace`（特に `std_argument_order`, `std_examples`, `std_tags`, `honors_the_exact_specialization_limit`, `trap_locations`）
- `target/debug/tsuzuri test --doc std`

## ドキュメント

- 公開 API やユーザー向け仕様の変更はないため `docs/language.md`・`Tsuzuri-Reference` の本文変更は不要（`gen-docs.mjs --check` で `complexity:*` 表が完全に同一であることを確認する）。

## 受け入れ条件

- [x] `std/` 全ファイルで `tsuzuri fmt --check` が通過し、コメント・文字列外のハードタブが 0 行である。
- [x] `std/` 内の全 `private const` が `UPPER_SNAKE_CASE` になっている。
- [x] `def` + `fn` 分離記法が標準の `def ... =` 一体記法へ整理されている。
- [x] `node scripts/gen-docs.mjs --check`・`tsuzuri test --doc std`・全 Rust テスト・`node scripts/check-pr-ready.mjs` が通過する。

## 落とし穴

- `fn f () = ...`（`unit` パターン引数）を一体記法にする際は `= \() -> ...` と書く（`\()` の括弧を落とさない）。引数なし関数 `def empty :: Vec<'a>` + `fn empty = ...` はラムダではなく `def empty :: Vec<'a> = ...` になる（`unit -> T` と引数なし `T` を取り違えると公開シグネチャが変わるため絶対に混同しない！）。
- `std/` 内の行番号が変わると、`--trap-info` や KG golden（`tests/golden/kg/**`）で `std/` 内の span を記録しているテストが反応する可能性がある。その場合は span 数値のみが変わっていることを確認して更新する。

## 対象外

- 標準ライブラリの公開関数名・型名の変更（KS03〜KS06 で実施）。

## 決定事項

- **D1**: 公開シグネチャを 1 つも変えず、フォーマット・内部定数名・一体記法化のみを先行 PR（またはトレインの先頭コミット）として分離する（D-70）。
