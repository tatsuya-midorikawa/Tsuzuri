# E37: `@cfg`（E32）の残り: 同じターゲットに残った同名の宣言の `E1001` に最初の宣言の位置がなく、ほかのターゲットの `@cfg` の下にある名前の `E1002` にヒントがない。除いた宣言の匿名共用体の印、`@cfg` の `def` の IR の順序

| 項目 | 内容 |
| --- | --- |
| ID | E37 |
| 分類 | 機能の追補（診断の関連情報と help、構文解析の結果の後始末、`audit` のクラスの解決。E32 の残り） |
| 優先度 | P3（コンパイルの結果は誤らない。診断が原因の場所を示さないか、関数の順序がソースと違う。6 は `audit` の報告のクラスの名前を誤るが、監査のターゲットで成り立たない `@cfg` の `using` だけで届くクラスに限る） |
| 規模 | M（診断の関連情報 1 か所と help 1 つ、除いた宣言の名前の受け渡し、匿名共用体の印の計算、`@cfg` の `def` の並べ方、`audit` がクラスを解決するターゲット、テスト、文書） |
| 依存 | [PW05](../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md), ([E36](E36-diagnostics-and-editor-for-names-out-of-package-scope.md)) |
| 後続 | [E33](E33-isolate-packages-whose-source-namespaces-collide.md), [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md) |
| 関連 | [E32](_completed/E32-cfg-conditional-compilation-attribute.md)（「残した課題」の 5 つと、レビュー指摘への対応の 5。6 は、PR #339 の Copilot の 3 回目のレビューを直したときに残した制限）, [GA43](GA43-build-and-test-for-another-target-rewrite-the-knowledge-graph.md)（E32 の統合の報告の残り 2 つ（ほかのターゲットの知識グラフの `E2009` の理由と `test --affected`）は、知識グラフのファイルを変えるので GA43 に入れた。D1）, [E36](E36-diagnostics-and-editor-for-names-out-of-package-scope.md)（見つからない名前の help を同じ場所で足す）, [A22](_completed/A22-edition-2027-canonical-forms.md)（`W1007`）, [A24](_completed/A24-anonymous-unions.md)（匿名共用体） |
| 親 | [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md)（Wave 9。トレイン 2 の 4 番目のコミット） |
| 状態 | done |
| 起票 | 2026-12-18（Wave 5（PW05）の実装・レビューで見つけた問題。HEAD `f934cba6` と Wave 5 のトレイン（E32 の最終版 `92a45343`）） |
| 承認 | 不要（診断の関連情報と help を足し、`@cfg` の `def` をソースの順に並べる。受理するプログラムと、`@cfg` を使わないプログラムの出力は変えない）。`W1007` の扱いは D2 |
| 手本にする既存実装 | 最初の宣言の位置: `src/check/ffi_objc_com.rs` の `duplicate_of`（record の重複が使う）と、構文解析の `duplicate_function`（`src/parser.rs`）。除いた宣言: `Program::filter_cfg` が返す除いた宣言（`audit` が使う）。6: `Project::audit`（`src/driver/project.rs`）が除いたカテゴリーのクラスの解決に使う `lsp::ModuleNames::of_sources` と、ソースを選ぶターゲットの判定 `SourcesSettings::selects`（`src/package.rs`） |
| 主な影響ファイル | `src/parser.rs`, `src/syntax.rs`, `src/lib.rs`, `src/check.rs`, `src/check/ffi_objc_com.rs`, `src/check/checker_expr.rs`, `src/find.rs`, `src/driver/project.rs`, `src/lsp.rs`, `tests/cfg_attribute.rs`, `docs/language/01-overview-and-declarations.md`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 実装者向け早見

- **Wave 9 の子チケット**: Wave 9（親 [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md)）が子チケットとして引き受ける（2026-12-18）。トレイン 2 の 4 番目のコミットにする（`PB52` → `E35` → `E36` → `E37` → `E33` → `E34`）。`_features/README.md`・`_perfs/README.md` の行の更新と、`docs/language.md`・`docs/architecture.md` の再合成は、トレインの最後のコミットにまとめる。
- 5 つの項目は独立しています（「修正方針」の 1〜4 と 6）。`@cfg` を使わないプログラムの診断・IR・構文キャッシュは変えません（1 の、E32 より前からある重複の関連情報を除く）。

## 現状

再現（2026-12-18、macOS Arm64。Wave 5 のトレインの release のビルド `tsuzuri-train-release`。「`main`」の列は `main` の release のコンパイラ `PW05-base`）。1〜5 は、どれもマニフェストのない 1 ファイルのプロジェクトの `tsuzuri check <dir> --no-kg` で、ホスト（macOS）では `os = "macos"` と `family = "unix"` が成り立つ。6 は、ビルドとコマンドが違う（「6.」）。

### 1. 重複の関連情報

| ソース | トレイン | `main` |
| --- | --- | --- |
| `@cfg(os = "macos") def f …` と `@cfg(family = "unix") def f …` | `E1001` `duplicate or reserved name 'f'`（2 つ目の `f`）。`first defined here` なし | （`@cfg` なし） |
| `@cfg` のない `def f` を 2 つ | `E1001` `duplicate function signature` と `note: first defined here`（構文解析が報告する） | 同じ |
| `union U` を 2 つ | `E1001` `duplicate or reserved name 'U'`。`first defined here` なし | 同じ |
| `record T` と `type T = i64` | `E1001` `duplicate or reserved name 'T'`。`first defined here` なし | 同じ |
| `record R` を 2 つ | `E1001` と `note: first defined here` | 同じ |

- 原因: 構文解析は、`@cfg` を付けた宣言どうしの名前を比べません（ターゲットで分かれるため）。2 つが同じターゲットに残ると、型検査の名前の登録が `duplicate`（`src/check/ffi_objc_com.rs`）で報告し、最初の宣言の位置を付けません。関数・union・型の別名・クラス・ハンドルの登録はこの形で、record の登録だけが `duplicate_of` で位置を付けます。
- union と型の別名の重複に位置がないのは、E32 より前からです（`main` でも同じ）。E32 は、関数の重複もこの経路に乗せました。

### 2. ほかのターゲットの名前

| ソース | ホスト（macOS） | `--target x86_64-pc-windows-msvc` |
| --- | --- | --- |
| `@cfg(os = "windows") def only_win …` を `main` が呼ぶ | `E1002 unknown value 'only_win'`、`help: check the spelling, or define the name with 'let' or 'def'` | 通る |
| `@cfg(os = "windows") record WinRect …` を `def width :: WinRect -> i64` が使う | `E1004 unknown record, union, or type alias 'WinRect'`、help なし | 通る |

- 原因: `parse_input` が名前の解決の前に `filter_cfg` で宣言を除き、除いた宣言は `audit` のほかでは捨てられます。名前の候補と help は、除いた宣言を知りません。

### 3〜5. 構文解析の結果の残り

- **匿名共用体の印**: 除く宣言 `@cfg(os = "windows") def g :: (i64 | string) -> i64 = …` だけが匿名共用体を書くプログラムと、その宣言を書かないプログラムの `--emit llvm -O3` は、同じバイト列でした。`Program::uses_anonymous_unions` は立ったままで（`src/parser.rs` が本体ごとに記録しない）、型検査が匿名共用体の総称の宣言を合成します（`src/check.rs`）。出力は変わらず、合成の手間が残ります。
- **正規でない書き方**: 現行の仕様では `W1007` は出ません（`docs/language/07-diagnostics.md`: 予約済み）。正規でない書き方は `E0004` です。除く宣言 `@cfg(os = "windows") def h …` の中の `let add = x -> x + 1` は、macOS の `check` でも `E0004`（`'x ->' is not allowed; write '\x ->'`）で止まります。すべての宣言を構文解析する E32 の D1 と同じ結果です。
- **`@cfg` の `def` の順序**: `@cfg(os = "macos") def a` の後に `def b` を書いたプログラムの `--emit llvm -O0` は、`@tz.fn.Main.b` を 17 行目、`@tz.fn.Main.a` を 47 行目に定義します（ソースと逆）。構文解析が `@cfg` の `def`（`ConditionalFunction`）を、ほかの関数の後に足すためです（`src/parser.rs`）。同じ形の 2 つの型エラー・2 つの警告の表示、`tsuzuri doc` の並び、知識グラフの node は、ソースの順でした。

### 6. 除いた `extern category` のクラスと `@cfg` の `using`

再現（2026-12-18、macOS Arm64。PR #339 の Copilot の 3 回目のレビューを直した後の Wave 5 のトレイン（E32 `da20beb0`）の dev のビルド）。`Foundation.tz` に `namespace Acme::UI` と、`@trusted` を付けた `extern "NSMutableText" class Text : ObjC.Object` を置き、`Main.tz` に `def main :: unit -> i32 = \() -> 0` を置いて（`Main.tz` のないディレクトリの `audit` は `E2001`。[GA37](GA37-check-audit-and-fix-refuse-a-library-directory-without-main.md)）、`tsuzuri audit <dir> --target <triple>` の `externs` の行（`--json` では `symbol`）を比べた。

| ソース | `--target x86_64-unknown-linux-gnu` | `--target aarch64-apple-darwin` |
| --- | --- | --- |
| `[sources]` に `macos = ["MacOS"]` を書いたパッケージの `MacOS/Drawing.tz` に、`@cfg(os = "macos") using Acme::UI` と `extern category Drawing : Foundation.Text`（`Foundation.tz` は `Kit/` に置く） | `Drawing -> "OBJC_CLASS_$_Text"`（`other target`） | `Drawing -> "OBJC_CLASS_$_NSMutableText"` |
| 上の `using` から `@cfg` を外す | `OBJC_CLASS_$_NSMutableText` | 同じ |
| マニフェストのない `Main.tz` に、`@cfg(os = "macos") using Acme::UI` と `@cfg(os = "macos") extern category Drawing : Foundation.Text` | `OBJC_CLASS_$_Text` | `OBJC_CLASS_$_NSMutableText` |
| 上の `using` から `@cfg` を外す | `OBJC_CLASS_$_NSMutableText` | 同じ |

- 原因: `Project::audit` は、除いたカテゴリー（ほかのターゲットのソースのものと、`@cfg` で除いたもの）のクラスを、`lsp::ModuleNames::of_sources` のモジュールの名前の対応で解決します。この対応は `declared_header` が読む `using` から作られ、`using` の `@cfg` は監査のターゲット（`Project::target`）で評価されます。除いたカテゴリーは監査のターゲットに残らない宣言なので、同じターゲットのための `using` も読み飛ばされ、`Foundation` がモジュールに解決されません。見つからないクラスは、書いた名前（`Text`）で報告されます。
- 3 回目のレビューの対応で、`@cfg` のない `using` と、監査のターゲットで成り立つ `@cfg` の `using` は使われるようになりました。それより前の解決は `using` を使いませんでした。

## 修正方針

1. **重複の関連情報**: 型検査の名前の登録が出す `E1001`（`duplicate_name`）に、同じモジュールの先の宣言の位置を `first defined here`（`RelatedRole::FirstDefinedHere`）として付ける（`duplicate_of`）。対象は、関数（`src/check.rs` の関数の登録）、union、型の別名、クラス、ハンドルの重複で、先の宣言が同じ名前のケースか組み込み関数なら、その宣言の位置を付けるか（ケース）、付けない（組み込み関数）。2 つが `@cfg` を持つときは、もう 1 つの関連情報で、どちらの条件もこのターゲットで真であることを示す（例: `note: both @cfg(os = "macos") and @cfg(family = "unix") hold for aarch64-apple-darwin`）。
2. **ほかのターゲットの名前のヒント**: `parse_input` が `filter_cfg` で除いた宣言の名前と `@cfg` の条件を、モジュールごとに解析へ渡す（型検査・IR・interface hash には使わない）。見つからない名前（`E1002`・`E1004`）が、同じパッケージの除いた宣言の名前と一致するときは、`help` でその宣言と条件を示す（例: `help: 'only_win' is declared under @cfg(os = "windows"), which does not hold for aarch64-apple-darwin`）。関連情報に、その宣言の位置を付ける。修正案は出さない。[E36](E36-diagnostics-and-editor-for-names-out-of-package-scope.md) の、範囲の外のパッケージの名前の help と同じ場所で足す。
3. **匿名共用体の印**: `filter_cfg` の後で、残る宣言が `(A | B)`・`:? T` を書いているときだけ `Program::uses_anonymous_unions` を立てる（除いた宣言だけが書いているときは下ろす）。構文の符号（`FRONTEND_FORMAT`）を変えずに済むように、`cfg_attributes` が空でなく印が立っているときだけ、残る宣言を走査して求める。
4. **`@cfg` の `def` の順序**（利用者に見えるのは IR の関数の順序だけで、表示する診断はソースの順に並ぶ）: 構文解析の最後に後ろへ足している `@cfg` の `def`（`ConditionalFunction`）を、ソースの位置に並べる（`program.functions` の、その宣言の前にある関数の後）。`CfgDeclaration::Function` の添字は、並べた後の添字にする。`@cfg` を使わないプログラムの関数の順序は変えない。
5. 除いた宣言の中の正規でない書き方は、今のとおり、どのターゲットでも `E0004` にする（D2）。`docs/language/01-overview-and-declarations.md` の `@cfg` の節の「すべての宣言は、どのターゲットの実行でも構文解析されます」の後に、構文の誤りと正規でない書き方は条件にかかわらず報告されることを書く。
6. **除いたカテゴリーのクラスの解決**: `audit` が除いた `extern category` のクラスを、カテゴリーが残るターゲットの `using` で解決する。カテゴリーが残るターゲットは、`[sources]` がそのソースを選び（`SourcesSettings::selects`）、カテゴリーの `@cfg` が成り立つターゲットである。`using` の `@cfg` は、そのターゲットで評価する（`declared_header` と `ModuleNames` に、監査のターゲットの代わりにそのターゲットを渡す）。候補のターゲットは、`TargetProfile::from_target` で作れるもの（`Triple::ALL` と `wasm32`・`wasm64`）から選ぶ。名前の対応は、除いたカテゴリーが使うターゲットの分だけ作る。

## 変えてはいけない意味

- `@cfg` を使わないプログラムの構文キャッシュ・型検査・生成 IR・診断（1 の重複の関連情報が増えることを除く）。
- どの宣言がどのターゲットに残るか（E32 の評価規則）と、`@cfg` で除いた宣言を名前の解決に使わないこと。2 のヒントは診断の help だけで、名前を解決しない。
- `@cfg` の `def` の IR は、並べ方のほかは変えない。どちらの並べ方も決定的である。
- 6 は `audit` の報告だけを変える。型検査・IR・言語サーバーの名前の解決（`using` の `@cfg` を project のターゲットで評価する）と、監査のターゲットに残る宣言の報告は変えない。

## テスト計画

- `tests/cfg_attribute.rs`:
  - 同じターゲットに残った同名の `@cfg` の `def` の `E1001` に `first defined here` と条件の注記があること。`@cfg` のない union・型の別名・クラスの重複にも `first defined here` があること（E32 より前からの不足。JSON の `related` で確かめる）。
  - ほかのターゲットの `@cfg` の下にある関数と型を呼ぶと、`E1002`・`E1004` の help がその宣言と条件を示すこと。どのターゲットにもない名前の help は今のままであること。
  - 除いた宣言だけが `(A | B)` を書くプログラムで、`uses_anonymous_unions` が下りること（単体テスト）と、生成 IR が、その宣言を書かないプログラムと同じであること。
  - `@cfg` の `def` を間に挟んだプログラムで、`--emit llvm` の関数の定義がソースの順に並ぶこと（「現状」の `a`・`b`）。
  - 除いた宣言の中の正規でない書き方が、どのターゲットでも `E0004` になること（D2 の固定）。
  - 「現状」の 6 の 2 つの形（ほかのターゲットだけが選ぶソースと、`@cfg` で除いたカテゴリー）で、`audit --target x86_64-unknown-linux-gnu --json` の `Drawing` の `symbol` が `OBJC_CLASS_$_NSMutableText` になること。`@cfg` のない `using` の形（既存の `audit_resolves_the_class_of_a_category_in_a_namespace` など）の報告が変わらないこと。
- 既存の `cfg_attribute` のテストと、`@cfg` を使わない既存の入力 250 件の IR・診断が変わらないこと（E32 と同じ比較）。

## 受け入れ条件

- [x] 「現状」の再現のうち 1〜4 と 6 の形が、「修正方針」のとおりに動く。
- [x] `@cfg` を使わないプログラムの出力が変わらない（1 の関連情報を除く）。
- [ ] 言語仕様の `@cfg` の節と `docs/language/07-diagnostics.md`、設計文書の「条件付きコンパイル属性（`@cfg`、E32）」、Tsuzuri-Reference（`docs/expressions/contracts-and-attributes.md`・`docs/compiler/diagnostics.md`）が同じ内容になっている。（本リポジトリの `docs/language/01-overview-and-declarations.md`・`docs/architecture/03-frontend-and-types.md` は更新済み。`docs/language.md`・`docs/architecture.md` の再合成と別リポジトリ `Tsuzuri-Reference` の同期は統合ステップで実施）

## 落とし穴

- 4 で関数の添字が変わると、`cfg_attributes` の添字（interface hash に入る。E32 の D9）も変わる。`@cfg` を使うプログラムの構文キャッシュのキーは、ソースが同じなら変わらない（キーはソースの本文から作る）が、符号の中身が変わるので、`FRONTEND_FORMAT` を上げるかを確かめる。
- 2 の除いた宣言の名前は、ターゲットごとのキャッシュ（E32 の D6）に入れない。診断の help のためだけに使い、要約（`package_summary`）とキャッシュの鍵を変えない。
- [E36](E36-diagnostics-and-editor-for-names-out-of-package-scope.md) が同じ help の経路を変える。E36 の後に着手する（弱い依存）。
- 6 で、1 つのソースを複数のターゲットが選び（`linux` のキーなら `x86_64-unknown-linux-gnu` と `aarch64-unknown-linux-gnu` など）、`using` の条件が `arch` で分かれると、ターゲットによってクラスの解決が違うことがある。監査の行は宣言ごとに 1 つなので、どのターゲットの解決を報告するかを着手時に決め、決定事項に書く（案: `Triple::ALL` の順で最初に解決できたターゲット）。

## 対象外

- ほかのターゲットの知識グラフを読んだときの `E2009` の理由の文と、`test --affected` の比較（[GA43](GA43-build-and-test-for-another-target-rewrite-the-knowledge-graph.md) に入れた。D1）。
- `@cfg` の条件の語と値を増やすこと（E32 の対象外）。

## 決定事項

- **D1**（委任で決定）: E32 の統合の報告にあった知識グラフの 2 つの項目（ほかのターゲットのグラフの `E2009` の理由が `sources changed` になること、`test --affected` の BASE がほかのターゲットのグラフのときの比較）は、このチケットでなく [GA43](GA43-build-and-test-for-another-target-rewrite-the-knowledge-graph.md) に入れる。どちらも `manifest.json` にターゲットを記録する GA43 の変更が要り、同じファイル（`src/kg/manifest.rs`・`src/main.rs`）を変えるためである。
- **D2**（委任で決定。既定案）: 除いた宣言の中の正規でない書き方は、今のとおり、どのターゲットでも `E0004` で報告する（E32 の記録の `W1007` は、現行の仕様では出ない）。理由: 正規でない書き方はソースの構文の規則で、すべての宣言を構文解析する E32 の D1 と同じく、書き誤りをどのターゲットでも見つける。`tsuzuri fmt` と `tsuzuri fix` もすべての宣言を書き直す。別案: ターゲットに残る宣言の中のものだけを報告する（ターゲットによって通るソースが変わる）。
- **D3**（委任で決定）: PR #339 の Copilot の 3 回目のレビューを直したときに残した `audit` の制限（6）は、新しいチケットにせず、このチケットに入れる。理由: E32 の残りで、`@cfg` の条件を宣言が残るターゲットで評価する後始末であり、同じ `tests/cfg_attribute.rs` と `docs/architecture/03-frontend-and-types.md` を変えるためである。
- **D4**（委任で決定）: 項目 6 で 1 つの除いた `extern category` を複数のターゲットが選ぶ場合、`TargetProfile::ALL`（`macos-aarch64`・`linux-aarch64`・`linux-x86_64`・`windows-aarch64`・`windows-x86_64`・`wasm32`・`wasm64` の正規順）で、`SourcesSettings::selects` がソースを選び、かつカテゴリーの `@cfg` が成り立つターゲットを順に調べ、`ModuleNames::of_sources_for_target` を必要なターゲット分だけ遅延構築し、クラスを最初に解決できたターゲット（どれでも解決できなければ最初の一致ターゲット）の結果を採用する。

## 実装と検証

- `crates/tsuzuri-diagnostics/src/target.rs`: 共有契約どおり `TargetProfile::ALL`（7 プロファイル）と `TargetProfile::from_cache_key` を追加。
- **項目 1**: `Names::decl_spans`・`Names::duplicate_decl`・`Names::duplicate_with` を追加し、関数・union・ケース・型の別名・クラス・ハンドル・`extern category` の `E1001` に `first defined here` を付与。両方が `@cfg` を持つときは `both @cfg(...) and @cfg(...) hold for <cache_key>` の注記を追加。
- **項目 2**: `Program::filter_cfg_with_diagnostics` と診断専用の `CfgDiagnostics`（キャッシュ・要約・IR・interface hash には格納しない）を追加し、`E1002`・`E1004` が同一パッケージ（または可視モジュール）の除外宣言と一致したときに help と `declared_here` の関連位置を付与（修正案は消去）。
- **項目 3**: `filter_cfg_with_diagnostics` で宣言が除外され `uses_anonymous_unions` が真のとき、`Program::has_anonymous_unions` で残る宣言を再走査して印を正確に更新。
- **項目 4**: `src/parser.rs` で `ConditionalFunction` を `name.span.start` 順で `program.functions` に差し込み、`CfgDeclaration::Function` 添字をずらすよう変更。`src/frontend_cache.rs` の `FRONTEND_FORMAT` を `61` → `62` に更新。
- **項目 5**: `docs/language/01-overview-and-declarations.md` に構文誤りと `E0004` が `@cfg` 条件にかかわらず報告されること（D2）を明記。
- **項目 6**: `lsp::ModuleNames::of_sources_for_target` と `Project::audit` の D4 遅延ターゲット解決を実装。
- `tests/cfg_attribute.rs`: 項目 1〜6 すべての回帰テストを追加。
