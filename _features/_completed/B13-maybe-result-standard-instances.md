# B13: `Maybe<'a>` と `Result<'a, 'e>` の標準型クラスインスタンス（`Eq`・`Ord`・`Display`・`Hash`・`Default`）

| 項目 | 内容 |
| --- | --- |
| ID | B13 |
| 優先度 | P1（単体テストの `assert (f x == Ok y)`・構造体の `deriving`・コレクションのキー／要素比較の基礎） |
| 規模 | S |
| 依存 | [B01](B01-option-result.md), [A06](A06-typeclass-extensions.md), [A07](A07-deriving.md), [D01](D01-display-parse-format.md) |
| 後続 | – |
| 関連 | [C06](C06-map-set.md), [C09](C09-hash-map.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roc-redis` を参考にした Redis 実装の単体テスト記述から起票） |
| 承認 | 委任で決定（2026-12-07。`Ord` は宣言順の `None < Some` / `Ok < Error`、`Display` は A07 の導出表示。下の「決定事項」） |
| 改善する劣位 | `std/Maybe.tc` と `std/Result.tc` に `Eq`・`Ord`・`Display`・`Hash`（および `Maybe` の `Default`）がなく、`assert (res == Result.Ok expected)` や `Maybe`/`Result` フィールドを持つ型の比較・表示・ハッシュ化が `E1005` で失敗する |
| 主な影響ファイル | `std/Maybe.tc`, `std/Result.tc`, `std/Slice.tz`, `tests/maybe_result.rs`, `tests/deriving.rs`, `tests/fixtures/maybe_result_instances/Main.tz`, `tests/features.mjs`, `docs/language.md`, `docs/architecture.md`（`.tc` は `deriving` をそのまま書けるので `src/parser.rs` は変えない） |

## 目的

標準ライブラリの `Maybe<'a>` と `Result<'a, 'e>` に対して、F# / Rust と整合する条件付き標準型クラスインスタンス（`Eq`・`Ord`・`Display`・`Hash`、および `Maybe<'a>` の `Default`）を提供し、テスト記述（`assert (actual == Result.Ok expected)`）、`Map`/`Set`/`HashMap`/`HashSet` のキー利用、および `Maybe`/`Result` をフィールドに持つレコード／共用体の `deriving` をそのまま機能させる。

## 現状

- `std/Maybe.tc`（`union Maybe<'a> = | None | Some of 'a`）および `std/Result.tc`（`union Result<'a, 'e> = | Ok of 'a | Error of 'e`）には現在 `deriving` も `instance` 宣言も存在しない。
- 実際、標準ライブラリ自身の `std/Slice.tz`（15 行）でも `Maybe<i64>` を比較するために `private pure def maybe_eq` を手書きしている。
- 今回の Redis 実装でも、`assert (encode_one_bounded (ref p) 14 == Result.Ok (...))` が `error[E1005]: no instance for Eq<Result<[i8u], Command.EncodeError>>` で失敗し、すべての単体テストを複数行の `match` に書き換える必要があった。

## 仕様（案）

- 通常の `union` に対する `deriving (Eq, Ord, Display, Hash)`（[A07](A07-deriving.md)）と完全に一致する意味論とする：
  - **`Maybe<'a>`**:
    - `Eq<'a> => Eq<Maybe<'a>>`: `None == None`、`Some a == Some b` ⇔ `a == b`、その他 `false`。
    - `Ord<'a> => Ord<Maybe<'a>>`: 宣言順に従い `None < Some _`、`Some a` と `Some b` は `a` と `b` の比較（NaN 等の半順序の扱いは A07 の導出規則と完全一致させる）。
    - `Display<'a> => Display<Maybe<'a>>`: A07 の導出表示と同一（`None` / `Some ...`、既存テストやスナップショットとの互換を着手時に全件確認）。
    - `Hash<'a> => Hash<Maybe<'a>>`: タグと中身を組み合わせた決定的ハッシュ。
    - `Default<Maybe<'a>>`: `None`（型変数 `'a` に `Default` 制約を要求しない）。
  - **`Result<'a, 'e>`**:
    - `(Eq<'a>, Eq<'e>) => Eq<Result<'a, 'e>>`
    - `(Ord<'a>, Ord<'e>) => Ord<Result<'a, 'e>>`（宣言順に従い `Ok _ < Error _`）
    - `(Display<'a>, Display<'e>) => Display<Result<'a, 'e>>`
    - `(Hash<'a>, Hash<'e>) => Hash<Result<'a, 'e>>`
- **既存コードとの互換性確認（重要）**:
  - 既存の `tests/`・`examples/`・`std/` の中に、利用者側で独自に `instance Eq<Maybe<MyType>>` 等を定義している箇所（orphan 規則導入前のテストコードなど）がないか着手時に全件検索し、重複インスタンス衝突（`E1001`/`E1016`）が起きないことを確認する。
  - 着手時の確認結果（2026-12-07、仕様を更新）: `std/`・`examples/`・Tsuzuri-Reference には無かったが、`tests/` に利用者インスタンス `Eq<Maybe<…>>` が 3 件（`tests/fixtures/typeclasses/Main.tz`、`tests/polymorphism.rs`、`tests/operator_extension.rs` の P18）あり、標準インスタンスと重なって `E1016`（`overlapping_instance`、`related` に std の宣言）になる。重なりは仕様どおりの `E1016` とし、これらのテストは標準インスタンスを使う形と、`Eq` を持たない std の型（`Seq`。「対象外」のとおり `Eq` を付けない）を使う形へ書き換えた。`Eq<Maybe<i64>>` の欠落を `E1005` の例に使っていた `tests/anonymous_unions.rs` の 1 件も `std::Seq<i64>` に替えた（A26 の診断が `Type::display` で型を書くことの検査は保つ）。
  - もう 1 つの目に見える変化: トップレベルの結果式は `Display` を持つ型なら表示する規則なので、`Some 1` のような `Maybe`・`Result` の結果式は、これまでの「捨てる」から「`Some 1` を出力する」に変わる（`tests/specs.rs` の `entry_values_print_through_display_or_are_dropped` を更新）。

## 設計

1. `.tc` ファイルで `deriving` または `instance` を直接書けるか確認し、書ける場合は `std/Maybe.tc`・`std/Result.tc` に定義、`.tc` の構文制約がある場合はパーサで許可するか適切な標準ファイルに配置する。
2. `std/Slice.tz` の `maybe_eq` のような不要になった重複ヘルパーを整理できるか確認する（生成 IR や既存契約を変えない範囲）。
3. `PM15`/`PB28` 等の到達性・不要コード除去により、未使用プログラムのバイナリサイズ（hello）が増えないことを確認する。
4. `docs/language.md`・`Tsuzuri-Reference`（`maybe.md`・`result.md`）を更新する。

## 決定事項（委任で決定）

- **D1 定義の場所と方法**: `std/Maybe.tc` の union 宣言に `deriving (Eq, Ord, Display, Hash, Default)`、`std/Result.tc` に `deriving (Eq, Ord, Display, Hash)` を付ける。`.tc` は union と `deriving` を書けるのでパーサは変えない。手書きの `instance` にしないのは、A07 の導出と意味論（ケース順序・NaN の扱い・表示・ハッシュの正準ストリーム）が定義上一致し、二重に保守する実装を持たないため。
- **D2 `Ord` のケース順序**: 宣言順（`None < Some _`、`Ok _ < Error _`）。A07 の導出規則そのもので、F# の `Option`（`None` が最小）・Rust の `Option`／`Result`（`Ok < Err`）とも一致する。
- **D3 `Display` の書式**: A07 の導出表示そのもの（`None`・`Some 42`・`Some "text"`・`Ok 7`・`Error "bad"`）。ペイロードが union なら括弧を付けない（`Some Some 1`）点も、利用者の union と揃える（括弧を足すなら A07 全体の変更として別に扱う）。
- **D4 `Default`**: `Maybe` だけに付け、先頭ケースの `None` なので `'a` に `Default` を要求しない。`Result` には付けない（先頭ケースの `Ok` は `Default<'a>` を要求し、既定の成功値は意味が曖昧なため）。
- **D5 `std/Slice.tz` の整理**: `Axis` の手書きの `Eq`（`maybe_eq`・`axis_eq` と `instance Eq<Axis>`）を `deriving (Eq)` に置き換えた。同じファイルの `Resolved`・`Pos`・`Bound`・`Sel` と同じ書き方で、比較の意味は変わらない（`Axis` を比べるプログラムの IR は導出の形になる）。

## テスト計画

- `Maybe`・`Result` 単体での `==` / `!=`、`<` / `<=` / `>` / `>=`（`NaN` を含む `Maybe<f64>` での `Ord`/`Eq` 規則検証を含む）、`to_string` / `$"..."`、`HashMap` / `Map` のキー格納、`let value: Maybe<string> = Default.default()` を native・WASM の `-O0`・`-O3` で検証する。
- `Maybe<'a>` や `Result<'a, 'e>` をフィールドに持つユーザー定義 `record` / `union` で `deriving (Eq, Ord, Display, Hash)` がそのまま通ることを検証する。
- A31 の借用規則（演算子インスタンスが被演算子を借用するだけなので余分な格納借用を生まないこと）を確認する。

## 受け入れ条件

- [x] `Maybe<'a>` に `Eq`・`Ord`・`Display`・`Hash`・`Default`、`Result<'a, 'e>` に `Eq`・`Ord`・`Display`・`Hash` が提供され、`deriving` を含む全組み合わせで動作する。
- [x] 浮動小数点 `NaN`・`-0.0` を包んだ `Maybe<f64>` / `Result<f64, _>` の比較意味論が言語仕様と一致する。
- [x] 既存の全テストスイートが通過し、未使用プログラムの生成コードサイズを悪化させない（利用者インスタンスで `Maybe` を比べていた既存テスト 4 件は「仕様」の確認結果のとおり書き換えた。全体の T2 はバッチトレインの統合ブランチで実行する）。
- [x] `docs/language.md`・`Tsuzuri-Reference` が更新されている（`docs/language.md` は章ファイル `docs/language/01`・`03` を更新し、統合ブランチの `node scripts/gen-docs.mjs` で組み立てる）。

## 対象外

- `IO<'a>` や `Seq<'a>` への `Eq` 等の付与（関数値を含むため比較不能）。

## 実装と検証（2026-12-07）

- 実装: `std/Maybe.tc` に `deriving (Eq, Ord, Display, Hash, Default)`、`std/Result.tc` に `deriving (Eq, Ord, Display, Hash)` を付けた（D1）。`std/Slice.tz` の `Axis` は手書きの `maybe_eq`・`axis_eq`・`instance Eq<Axis>` を `deriving (Eq)` に替えた（D5）。コンパイラのコードは変えていない。
- 既存テストの書き換え（「仕様」の確認結果）: `tests/fixtures/typeclasses/Main.tz`（利用者の `Eq<Maybe<'a>>` を削除し `optional_values` は標準インスタンスで比べる）、`tests/polymorphism.rs`（同じインスタンスは `E1016`、標準インスタンスでの比較を受理）、`tests/operator_extension.rs`（P18 は `Eq<Seq<Tag>>` で受理を保ち、`Eq<Maybe<Tag>>` は `E1016` と `related` の std の宣言を検査）、`tests/anonymous_unions.rs`（`E1005` の例を `std::Seq<i64>` に）、`tests/specs.rs`（`Some 1` の結果式は表示、`Some (R { x: 1 })` は捨てる）。
- 追加テスト: `tests/maybe_result.rs` の `standard_instances_follow_the_rules_of_deriving`（受理 14 件と IR の決定性・native/WASM、`E1005` 5 件・`E1016` 3 件、使わないプログラムの IR に `Maybe.$instance`・`Result.$instance` が無いこと）、`tests/deriving.rs` の `derives_through_standard_maybe_and_result_instances`（`Maybe`・`Result` のフィールドとペイロードの導出 4 件、`E1025` 2 件）、E2E の suite `maybe_result_instances`（`tests/fixtures/maybe_result_instances/Main.tz`、219 件。順序のフラグ・NaN と -0.0・ハッシュの正準ストリーム・表示の文字列・`HashMap`／`Map` のキー・被演算子の借用・`Default` の期待値は `tests/features.mjs` の JavaScript で宣言順と IEEE の規則から求めた）。
- 生成コードの大きさ: `examples/hello` を変更前後のコンパイラ（dev）でビルドし、native の `-O0`・`-O3`・`-Oz`（52,696・50,648・50,616 バイト）と WASM `-O3`（7,045 バイト、バイト単位で同一）が変わらないことを確かめた。LLVM IR の差は、インスタンスの数が増えた分の組み込みの関数の番号（`$intrinsic.Display.display.937` → `.954`）だけ。
- 実行したコマンドと結果:
  - `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings`: 通過。
  - `cargo nextest run --locked --test suite_stdlib --test suite_types`: 790 件すべて通過（`suite_stdlib` 232 件、`suite_types` 558 件。`effects_trap`・`effects_alloc_conservative` は新しい fixture も読む）。
  - `cargo nextest run --locked --lib`: 829 件通過（1 件 skip）。
  - `node tests/features.mjs target/debug/tsuzuri <suite>`（native/WASM の `-O0`・`-O3`）: `maybe_result_instances` 219 件、`typeclasses` 39 件、`deriving` 209 件、`maybe_result` 26 件、`slices` 11 件、`multi_index` 16 件、すべて通過。
  - `node tests/docgen.mjs`・`node tests/examples.mjs`・`node tests/display_parse.mjs`（dev バイナリ）: 通過。
  - `tsuzuri test --doc std -O0`: 1,551 件通過。`-O3`: 1,551 件通過。
  - Tsuzuri-Reference の `check-docs.mjs`（`maybe.md`・`result.md`・`gen.md`・`type-classes.md`）: 4 ページ、56 リンク、23 例、40 回の native 実行（O0/O3）が通過。
- 更新した文書: `docs/language/03-types-and-memory.md`（「Maybe と Result」に標準インスタンスの表と規則）、`docs/language/01-overview-and-declarations.md`（自動導出の節に注記）、`docs/architecture/03-frontend-and-types.md`（導出の節に std の導出と `$intrinsic` 番号の注記）。Tsuzuri-Reference: `docs/stdlib/core/maybe.md`、`docs/stdlib/core/result.md`、`docs/stdlib/testing/gen.md`、`docs/types/type-classes.md`。
- 変更したファイル: `std/Maybe.tc`、`std/Result.tc`、`std/Slice.tz`、`tests/maybe_result.rs`、`tests/deriving.rs`、`tests/fixtures/maybe_result_instances/Main.tz`（新規）、`tests/features.mjs`、`tests/fixtures/typeclasses/Main.tz`、`tests/polymorphism.rs`、`tests/operator_extension.rs`、`tests/anonymous_unions.rs`、`tests/specs.rs`、上記の文書、このチケット。
