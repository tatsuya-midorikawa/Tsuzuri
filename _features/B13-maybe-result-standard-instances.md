# B13: `Maybe<'a>` と `Result<'a, 'e>` の標準型クラスインスタンス（`Eq`・`Ord`・`Display`・`Hash`・`Default`）

| 項目 | 内容 |
| --- | --- |
| ID | B13 |
| 優先度 | P1（単体テストの `assert (f x == Ok y)`・構造体の `deriving`・コレクションのキー／要素比較の基礎） |
| 規模 | S |
| 依存 | [B01](_completed/B01-option-result.md), [A06](_completed/A06-typeclass-extensions.md), [A07](_completed/A07-deriving.md), [D01](_completed/D01-display-parse-format.md) |
| 後続 | – |
| 関連 | [C06](_completed/C06-map-set.md), [C09](_completed/C09-hash-map.md) |
| 状態 | todo |
| 起票 | 2026-12-07（`roc-redis` を参考にした Redis 実装の単体テスト記述から起票） |
| 承認 | 要確認（`Ord` のケース順序 `None < Some` / `Ok < Error` と `Display` の書式の確定） |
| 改善する劣位 | `std/Maybe.tc` と `std/Result.tc` に `Eq`・`Ord`・`Display`・`Hash`（および `Maybe` の `Default`）がなく、`assert (res == Result.Ok expected)` や `Maybe`/`Result` フィールドを持つ型の比較・表示・ハッシュ化が `E1005` で失敗する |
| 主な影響ファイル | `std/Maybe.tc`, `std/Result.tc`, `std/Slice.tz`, `src/parser.rs`（`.tc` で `instance`/`deriving` を書く場合、または補助モジュール）, `tests/maybe_result.rs`, `tests/deriving.rs`, `docs/language.md`, `docs/architecture.md` |

## 目的

標準ライブラリの `Maybe<'a>` と `Result<'a, 'e>` に対して、F# / Rust と整合する条件付き標準型クラスインスタンス（`Eq`・`Ord`・`Display`・`Hash`、および `Maybe<'a>` の `Default`）を提供し、テスト記述（`assert (actual == Result.Ok expected)`）、`Map`/`Set`/`HashMap`/`HashSet` のキー利用、および `Maybe`/`Result` をフィールドに持つレコード／共用体の `deriving` をそのまま機能させる。

## 現状

- `std/Maybe.tc`（`union Maybe<'a> = | None | Some of 'a`）および `std/Result.tc`（`union Result<'a, 'e> = | Ok of 'a | Error of 'e`）には現在 `deriving` も `instance` 宣言も存在しない。
- 実際、標準ライブラリ自身の `std/Slice.tz`（15 行）でも `Maybe<i64>` を比較するために `private pure def maybe_eq` を手書きしている。
- 今回の Redis 実装でも、`assert (encode_one_bounded (ref p) 14 == Result.Ok (...))` が `error[E1005]: no instance for Eq<Result<[i8u], Command.EncodeError>>` で失敗し、すべての単体テストを複数行の `match` に書き換える必要があった。

## 仕様（案）

- 通常の `union` に対する `deriving (Eq, Ord, Display, Hash)`（[A07](_completed/A07-deriving.md)）と完全に一致する意味論とする：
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

## 設計

1. `.tc` ファイルで `deriving` または `instance` を直接書けるか確認し、書ける場合は `std/Maybe.tc`・`std/Result.tc` に定義、`.tc` の構文制約がある場合はパーサで許可するか適切な標準ファイルに配置する。
2. `std/Slice.tz` の `maybe_eq` のような不要になった重複ヘルパーを整理できるか確認する（生成 IR や既存契約を変えない範囲）。
3. `PM15`/`PB28` 等の到達性・不要コード除去により、未使用プログラムのバイナリサイズ（hello）が増えないことを確認する。
4. `docs/language.md`・`Tsuzuri-Reference`（`maybe.md`・`result.md`）を更新する。

## テスト計画

- `Maybe`・`Result` 単体での `==` / `!=`、`<` / `<=` / `>` / `>=`（`NaN` を含む `Maybe<f64>` での `Ord`/`Eq` 規則検証を含む）、`to_string` / `$"..."`、`HashMap` / `Map` のキー格納、`Default.default () : Maybe<string>` を native・WASM の `-O0`・`-O3` で検証する。
- `Maybe<'a>` や `Result<'a, 'e>` をフィールドに持つユーザー定義 `record` / `union` で `deriving (Eq, Ord, Display, Hash)` がそのまま通ることを検証する。
- A31 の借用規則（演算子インスタンスが被演算子を借用するだけなので余分な格納借用を生まないこと）を確認する。

## 受け入れ条件

- [ ] `Maybe<'a>` に `Eq`・`Ord`・`Display`・`Hash`・`Default`、`Result<'a, 'e>` に `Eq`・`Ord`・`Display`・`Hash` が提供され、`deriving` を含む全組み合わせで動作する。
- [ ] 浮動小数点 `NaN`・`-0.0` を包んだ `Maybe<f64>` / `Result<f64, _>` の比較意味論が言語仕様と一致する。
- [ ] 既存の全テストスイートが通過し、未使用プログラムの生成コードサイズを悪化させない。
- [ ] `docs/language.md`・`Tsuzuri-Reference` が更新されている。

## 対象外

- `IO<'a>` や `Seq<'a>` への `Eq` 等の付与（関数値を含むため比較不能）。
