# E36: パッケージの範囲（E30）の外の名前について、診断の候補と案内、言語サーバーの解決を型検査にそろえる（候補と修正案に範囲の外の名前が出る、`[dependencies]` に足す案内がない、言語サーバーが範囲の外のモジュールを解決する）

| 項目 | 内容 |
| --- | --- |
| ID | E36 |
| 分類 | 機能の追補（診断の候補と help、言語サーバー。E30 の残り） |
| 優先度 | P3（受理するプログラムは変わらない。今は、適用すると別のエラーになる修正案と、原因を示さない文が出る） |
| 規模 | M（候補の集め方 2 か所、help 1 つ、言語サーバーの解決 2 か所、テスト、文書） |
| 依存 | [PW05](../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md), ([E35](E35-dependency-orphan-rule-when-packaging.md)) |
| 後続 | [E37](E37-cfg-residuals-duplicate-notes-hints-and-declaration-order.md), [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md) |
| 関連 | [E30](_completed/E30-package-series-isolation-and-scoped-deps.md)（「チケットから外れた判断」の 3 つ目と、「残した制約」の 4 つ目）, [G25](_completed/G25-typed-holes-and-find.md)（名前の候補と typed hole）, [GA29](_completed/GA29-let-bound-lambda-as-callback-fails-with-e1003.md)〜[GA34](_completed/GA34-pipeline-lambda-parameter-not-inferred-from-left-operand.md)（Wave 8 が同じ `src/check/checker_expr.rs` を変える） |
| 親 | [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md)（Wave 9。トレイン 2 の 3 番目のコミット） |
| 状態 | done |
| 起票 | 2026-12-17（Wave 5（PW05）の実装・レビューで見つけた問題。HEAD `f934cba6` と Wave 5 のトレイン） |
| 承認 | 不要（診断の候補と help を変え、言語サーバーの補完と定義の解決を型検査と同じ範囲にする。受理するプログラムと診断のコードは変えない） |
| 手本にする既存実装 | 範囲の判定: `src/check/names_lookup.rs` の `Names::in_sight`・`modules_in_sight`・`module_display_from`（E30）。型の候補の絞り込み: `src/find.rs` の `type_pool`（解決できる名前だけを挙げる）。言語サーバーの範囲: `src/lsp.rs` の `ModuleNames::scoped`（E30） |
| 主な影響ファイル | `src/find.rs`, `src/check/checker_expr.rs`, `src/check/names_lookup.rs`, `src/lsp.rs`, `tests/packages.rs`, `tests/lsp.rs`, `docs/language/01-overview-and-declarations.md`, `docs/language/07-diagnostics.md` |
| 再現 | 「現状」を参照 |

## 実装者向け早見

- **Wave 9 の子チケット**: Wave 9（親 [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md)）が子チケットとして引き受ける（2026-12-17）。トレイン 2 の 3 番目のコミットにする（`PB52` → `E35` → `E36` → `E37` → `E33` → `E34`）。`_features/README.md`・`_perfs/README.md` の行の更新と、`docs/language.md`・`docs/architecture.md` の再合成は、トレインの最後のコミットにまとめる。
- 型検査の名前の解決は変えません。変えるのは、候補・修正案・help と、言語サーバーの解決です。

## 現状

- 再現（2026-12-17、macOS Arm64、Wave 5 のトレインの E31 の dev ビルド）: アプリケーションの `[dependencies]` は `liba`（`.tzlib`）だけで、`liba` が `common` 1.2.0（`Common::Value` に `make`・`token`・`record Token`）に依存する。アプリケーションからは `common` は範囲の外（E30）。`Main.tz` の `let v: i64 = <式>` の `<式>` を変えて `tsuzuri check` した。

| `<式>` | 診断 |
| --- | --- |
| `Value.make 1` | `E1002 unknown value 'Value'`、`help: did you mean 'Common::Value'?`、`fix (maybe): Replace 'Value' with 'Common::Value'`。修正案を当てると、次の行の診断になる |
| `Common::Value.make 1` | `E1002 unknown value 'Common::Value'`、`help: check the spelling, or define the name with 'let' or 'def'` |
| `make 1` | `E1002 unknown value 'make'`、`help: did you mean one of: 'Channel.make', 'Common::Value.make', 'Rational.make'?` |
| `token 1` | `E1002 unknown value 'token'`、`help: did you mean 'Common::Value.token'?`、`fix (maybe): Replace 'token' with 'Common::Value.token'` |
| `Common::Value.mak 1` | `E1002 unknown value 'Common::Value'`、綴りの help だけ |
| 型の注釈 `Token`・`Tokn` | `E1004 unknown record, union, or type alias '…'`、help なし（`type_pool` は解決できる名前だけを挙げる） |

- 原因:
  - 値の候補（`src/find.rs` の `value_pool`）と、モジュールの候補・typed hole の宣言の索引は、すべてのユーザーのモジュールから集め、パッケージの範囲（`Names::in_sight`）で絞っていません。型の候補（`type_pool`）は、解決できる名前だけを挙げます。
  - 範囲の外のパッケージにある名前を書いたときの文は、存在しない名前と同じです（E30 の「チケットから外れた判断」の 3 つ目。案内は別のチケットにすると記録した）。
  - 言語サーバー: `src/lsp.rs` の `ModuleNames::resolve` は、範囲つきの解決（`full(source)`）で見つからないとき、すべてのソースのキーから名前空間のない名前を探します（`self.keys().find(|key| bare && *key == path)`）。`children` も、名前空間のないすべてのキーを補完に足します。依存パッケージのファイルの中で、ルートのモジュールを解決・補完でき、型検査より緩くなります（コードを読んで確かめた）。

## 修正方針

1. 値・モジュールの候補と typed hole の索引を、参照元のパッケージから名指せる名前（`Names::in_sight`）に絞る。修正案（`fix`）は、絞った候補からだけ作る。
2. 書いた名前が、範囲の外のパッケージで解決できるときは、help でそのパッケージを示し、`[dependencies]` に足すことを勧める（例: `help: 'Common::Value' is in package 'common', which this package does not name in [dependencies]; add it to Tsuzuri.toml to use it`）。診断のコードと位置は変えない（D1）。型の注釈（`E1004`）も同じ。
3. 言語サーバーの `ModuleNames::resolve` の最後の探索と `children` の名前空間のないキーを、参照元のパッケージの範囲（`scoped`）に絞る。マニフェストのないプロジェクトとパッケージが 1 つのプロジェクトの動作は変えない（E30 と同じく、範囲はパッケージが 2 つ以上のときだけ）。
4. `docs/language/01-overview-and-declarations.md` の「名指しできない名前の診断は、存在しない名前と同じ文」の記述と、`docs/language/07-diagnostics.md` を合わせる。

## 変えてはいけない意味

- 型検査の名前の解決と、受理するプログラム。
- 範囲の中の名前の候補と修正案、パッケージが 1 つ以下のプロジェクトの診断（JSON を含めてバイト列が同じ）。
- 診断のコードと位置。値のない診断の JSON（D-51）。

## テスト計画

- `tests/packages.rs`: 「現状」の表の 6 行を、それぞれ期待する候補・help・修正案で確かめる。範囲の外の候補が出ないこと、修正案を当てたソースが別のエラーにならないこと（修正案が出ないことを含む）、help がパッケージの名前を示すこと。パッケージが 1 つのプロジェクトの同じ形の診断が、修正の前と同じであること。
- `tests/lsp.rs`: 依存パッケージのファイルの中で、ルートのモジュールの名前が定義へ解決されず、補完にも出ないこと。ルートのファイルの動作は変わらないこと（E30 の `packages_of_one_namespace_resolve_in_the_package_of_each_file` の隣）。

## 受け入れ条件

- [x] 範囲の外の名前が、候補と修正案に出ない。
- [x] 範囲の外のパッケージにある名前には、そのパッケージと `[dependencies]` を示す help が出る。
- [x] 言語サーバーの解決と補完が、型検査と同じ範囲になる。
- [ ] 文書と Tsuzuri-Reference（`docs/compiler/diagnostics.md`・`docs/modules/packages.md`）が同じ内容になっている。（本リポジトリの `docs/language/01-overview-and-declarations.md`・`docs/language/07-diagnostics.md` は更新済み。`docs/language.md` の再合成と別リポジトリ `Tsuzuri-Reference` の同期は統合ステップで実施）

## 実装と検証

- `src/check.rs`: `Names::package_names` に各依存パッケージのマニフェスト名（`PackageScope::index` 別）を記録した。
- `src/check/names_lookup.rs`: `out_of_scope_help`・`out_of_scope_value_help`・`out_of_scope_type_help` を追加（`module_display` + `without_instance` でセグメントを出さない。単一パッケージでは `None` を返しバイト列不変）。`type_head` と `named_type` の `E1004` に help を接続した。
- `src/find.rs`: `value_pool`・`function_pool`・`hole_candidates` を `Names::in_sight_module` で絞り、範囲外の名前が候補と修正案に出ないようにした。
- `src/check/checker_expr.rs`: `qualified_function` と `unknown_value` の `E1002` に `out_of_scope_value_help` の help を接続した。
- `src/lsp.rs`: `ModuleNames::resolve` の裸キー探索と `ModuleNames::children` の裸キー列挙を、`!self.scoped.is_empty()` のときは `full` / `written` の値に含まれるモジュールだけに絞った（`std` モジュールと単一パッケージは不変）。
- `tests/packages.rs`: 「現状」の表の 6 行と単一パッケージ不変を確かめる `out_of_scope_diagnostics_hide_candidates_and_explain_dependencies` を追加。
- `tests/lsp.rs`: 依存ファイルがルートの `Main` を解決・補完できないことを確かめる `dependency_file_cannot_resolve_or_complete_root_module` を追加。

## 落とし穴

- Wave 8 の GA29〜GA34 も `src/check/checker_expr.rs` を変える。Wave 8 のトレインと同じトレインに入れず、後から始める方は、先のトレインがマージされた `main` から始める（PW09 の「ほかの Wave との関係」）。
- help の文は、範囲の外の名前を参照元が書ける名前で示す（`Names::module_display_from`。2 つの系列が共存するときにセグメントを出さない）。

## 対象外

- 範囲の外の名前を、自動で `[dependencies]` に足す修正（マニフェストの編集）。

## 決定事項

- **D1**（委任で決定。既定案）: 範囲の外のパッケージにある名前は、今のコード（`E1002`・`E1004`）のまま help を足す。新しい診断のコードや kind は足さない。理由: 名前が解決できないことは同じで、利用者に必要なのは原因（範囲）と直し方（`[dependencies]`）である。
