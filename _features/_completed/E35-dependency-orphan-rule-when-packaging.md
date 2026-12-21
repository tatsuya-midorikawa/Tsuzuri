# E35: `--emit tzlib`・`publish` と、`.tzlib` を入力にした `check`・`audit` で、依存パッケージのインスタンスの規則（E30 の `E1016`）を使う（今は、利用者が依存にしたときに初めて `E1016` になる）

| 項目 | 内容 |
| --- | --- |
| ID | E35 |
| 分類 | 機能の追補（E30 の決定の残り。パッケージを作る時点の検査） |
| 優先度 | P2（`--emit tzlib` と `publish` が、依存にするとどの利用者でも `E1016` になるパッケージを、エラーなしで作って公開する） |
| 規模 | M（解析の入口から `validate_orphan_instance` まで、ルートを依存として扱う指定を通す。4 つのコマンドでの指定、テスト、文書） |
| 依存 | [PW05](../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md), ([PB52](../../_perfs/_completed/PB52-reduced-analysis-root-name-rule-under-package-scope.md)) |
| 後続 | [E36](E36-diagnostics-and-editor-for-names-out-of-package-scope.md), [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md) |
| 関連 | [E30](_completed/E30-package-series-isolation-and-scoped-deps.md)（仕様 3 の 2026-12-17 の訂正と、「残した制約」の 1 つ目）, [E28](_completed/E28-tzlib-portable-package-archive.md)・[E29](_completed/E29-tzlib-distribution-registry-and-mvs.md)（`--emit tzlib`・`publish`・`.tzlib` の入力）, [GA37](GA37-check-audit-and-fix-refuse-a-library-directory-without-main.md)（ライブラリのディレクトリの `check`） |
| 親 | [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md)（Wave 9。トレイン 2 の 2 番目のコミット） |
| 状態 | done |
| 起票 | 2026-12-17（Wave 5（PW05）の実装・レビューで見つけた問題。HEAD `f934cba6` と Wave 5 のトレイン） |
| 承認 | 不要（依存として読まれると必ず `E1016` になるパッケージを、作る時点で拒否する。ルートとして検査するプログラムとアプリケーションの規則は変えない）。パッケージの作成の拒否が増えるので、PR の説明に書く |
| 手本にする既存実装 | 依存パッケージの規則: `src/polymorph.rs` の `validate_orphan_instance` と `declaring_module`、`src/check/names_lookup.rs` の `Names::owner`・`Names::dependency`。解析の入口に情報を通す形: E30 が `SourceInput::scope`・`ModuleInput::scope` を足した経路 |
| 主な影響ファイル | `src/polymorph.rs`, `src/polymorph/classes.rs`, `src/check.rs`, `src/check/names_lookup.rs`, `src/lib.rs`, `src/driver.rs`, `src/main.rs`, `tests/packages.rs`, `docs/language/01-overview-and-declarations.md`, `docs/language/07-diagnostics.md`, `src/explain/codes/E1016.md` |
| 再現 | 「現状」を参照 |

## 実装者向け早見

- **Wave 9 の子チケット**: Wave 9（親 [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md)）が子チケットとして引き受ける（2026-12-17）。トレイン 2 の 2 番目のコミットにする（`PB52` → `E35` → `E36` → `E37` → `E33` → `E34`）。`_features/README.md`・`_perfs/README.md` の行の更新と、`docs/language.md`・`docs/architecture.md` の再合成は、トレインの最後のコミットにまとめる。
- 1 行では直りません。`dependency_package`（または `Names::dependency`）がルートを返すようにする変更では、エクスポートの絞り込み、`W1005`、`package_summary::is_root` の判定も変わるので、使いません（E30 のレビュアーの注記）。インスタンスの規則だけが読む指定を、解析の入口から通します。

## 現状

- 再現（2026-12-17、macOS Arm64、Wave 5 のトレインの E31 の dev ビルド）:

```text
mono/Tsuzuri.toml   [package] name = "mono"、version = "1.0.0"
mono/Sum.tz         instance Monoid<i64> {
                        let empty = \() -> 0
                        fn combine a b = a + b
                    }
                    def twice :: i64 -> i64 = \x -> x * 2

$ tsuzuri build mono --emit tzlib -o app/vendor/mono.tzlib        # 終了コード 0
$ tsuzuri check app/vendor/mono.tzlib                              # 終了コード 0
$ tsuzuri publish mono --tzlib-url file:///…/mono.tzlib            # 終了コード 0（index の項目を出す）
$ tsuzuri check app --no-kg        # app の [dependencies] に mono = { path = "vendor/mono.tzlib" }
…/packages/tzlib/f001cb35…/Sum.tz:1:10: error[E1016]: Monoid<i64> needs a class or a type declared in this package; an instance belongs to the package of its class or of its type
```

- 同じインスタンスを書いたマニフェストのない単一のプログラムは、`main` でも Wave 5 でも通ります（ルートには規則を使わない。E30 の訂正）。
- 原因（E30 の仕様 3 の 2026-12-17 の訂正）: パッケージ単位の規則は、依存パッケージ（`Names::dependency` が `Some` のモジュール）だけに使います。`--emit tzlib`・`publish`・`.tzlib` の入力の `check`・`audit` では、パッケージはルートとして解析されます。`.tzlib` と公開したパッケージは、ほかのプロジェクトの依存としてしか使われません。

## 修正方針

1. 解析の入口に、「インスタンスの規則では、ルートのパッケージを依存パッケージとして扱う」指定を足す（たとえば `ModuleInput` の 1 つのフィールド）。指定を読むのは `validate_orphan_instance` のパッケージ単位の規則だけにする。エクスポートの絞り込み、`W1005`、縮小解析（`package_summary::is_root`）、権限の検査は、今のとおりルートとして扱う。
2. 指定を付けるのは、`build --emit tzlib`、`publish`（`--git` と `--tzlib-url` の両方。型検査の段）、入力が `.tzlib` の `check` と `audit` にする（D1）。
3. 診断は E30 の `E1016`（`orphan_instance`）と同じ kind・文・help にし、位置はパッケージのファイルのインスタンスにする。`--emit tzlib` は何も書かない。
4. 言語仕様の E30 の節（依存パッケージのインスタンスの規則）と `docs/language/07-diagnostics.md` の `E1016` の行、`src/explain/codes/E1016.md` に、パッケージを作るコマンドでも規則を使うことを書く。

## 変えてはいけない意味

- ルートとして検査するアプリケーションと、マニフェストのないプログラムのインスタンスの規則（E30 の訂正の理由 (1)・(2)。`package_summary::instances_of_the_root_and_the_dependency_are_checked_together` が通る）。
- 依存パッケージの規則そのもの（どのインスタンスが `E1016` になるか）。
- 生成 IR、`.tzlib` のバイト列（作れるパッケージについて）。

## テスト計画

- `tests/packages.rs`:
  - 「現状」の `mono` で、`build --emit tzlib`（ファイルを書かない）、`publish --tzlib-url`、`publish --git`、`check mono.tzlib`、`audit mono.tzlib` が `E1016` になり、位置が `Sum.tz` のインスタンスであること。
  - 自分の型か自分のクラスのインスタンスだけを持つライブラリは、今のとおり 5 つとも通ること。
  - 同じインスタンスを書いたアプリケーション（ルート）の `check`・`build` は通ること。
  - E30 のテスト（`packages_name_their_direct_dependencies_and_own_their_instances` など）が、期待値を変えずに通ること。

## 受け入れ条件

- [x] 「現状」の `mono` を、`--emit tzlib`・`publish`・`.tzlib` の入力の `check`・`audit` が `E1016` で拒否する。
- [x] ルートとして検査するプログラムの動作と、依存パッケージの規則が変わらない。
- [ ] 言語仕様・診断の表・`E1016.md`・Tsuzuri-Reference（`docs/modules/packages.md`・`docs/compiler/diagnostics.md`）が同じ内容になっている。（本リポジトリの `docs/language/01-overview-and-declarations.md`・`docs/language/07-diagnostics.md`・`src/explain/codes/E1016.md` は更新済み。`docs/language.md` の再合成と別リポジトリ `Tsuzuri-Reference` の同期は統合ステップで実施）

## 実装と検証

- `SourceInput::orphan_as_dependency`・`ModuleInput::orphan_as_dependency`・`Project::orphan_as_dependency` を追加し、`Names::orphan_package`（`src/check/names_lookup.rs`）が `validate_orphan_instance`（`src/polymorph.rs`）でのみルートを依存パッケージとして扱うようにした（`Names::dependency`・エクスポート・`W1005`・`package_summary::is_root`・権限検査は不変）。
- `src/check_incremental.rs` の `options_key`・`inputs_key` に `orphan-dep` を含め、常駐スナップショットがディレクトリ `check` と混同しないようにした。
- `src/main.rs` で、`publish`（`--git`・`--tzlib-url`）、`build --emit tzlib`、`.tzlib` を入力とする `check`・`audit` にだけ `orphan_as_dependency = true` を設定した（`doc` およびディレクトリの `check`・`test`・`build`・`run` は `false` のまま）。
- `tests/packages.rs` に `packaging_commands_enforce_dependency_orphan_instance_rule` を追加（`mono` の 5 コマンドすべてが `Sum.tz` で `E1016`、`--emit tzlib` はファイル未作成、自前型のライブラリは 5 コマンドすべて成功、ルート app の `check`・`build` は成功）。

## 対象外

- ライブラリのディレクトリ（[GA37](GA37-check-audit-and-fix-refuse-a-library-directory-without-main.md) の後の `check <dir>`）・`test`・`doc` に規則を使うこと（D1）。
- 規則そのものの変更（どのインスタンスを許すか）。

## 決定事項

- **D1**（委任で決定。既定案）: 規則を使うのは、作ったものが依存としてしか使われないコマンド（`--emit tzlib`、`publish`、入力が `.tzlib` の `check`・`audit`）だけにする。ライブラリのディレクトリの `check`・`test`・`doc` には使わない。理由: ディレクトリはアプリケーションの開発中のこともあり、ルートの規則（E30 の訂正）を変えない。別案: `Main.tz` のないディレクトリの `check` にも使う（`test` との結果の違いが生じる）。
