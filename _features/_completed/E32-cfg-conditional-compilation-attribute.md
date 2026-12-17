# E32: トップレベル宣言の条件付きコンパイル属性 `@cfg(...)`

| 項目 | 内容 |
| --- | --- |
| ID | E32 |
| 優先度 | P2（[E31](E31-manifest-target-sources-and-check-target.md) のディレクトリ単位分離と補完し、共通モジュール内の薄い OS 接着コード・`extern` 宣言・`using`・テストケースをラッパーファイル量産なしに宣言単位で切り替えられるようにする） |
| 規模 | M |
| 依存 | [PW04](../../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md), [E31](E31-manifest-target-sources-and-check-target.md), [G15](G15-platform-targets.md) |
| 後続 | [PW05](../../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md) |
| 関連 | [E15](E15-trust-boundary-and-capabilities.md), [E28](E28-tzlib-portable-package-archive.md), [G17](G17-incremental-compilation.md), [PB20](../../_perfs/_completed/PB20-dependency-package-analysis-and-object-cache.md) |
| 親 | [PW05](../../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md) |
| 状態 | done（2026-12-17。記録は「実装と検証（2026-12-17）」） |
| 起票 | 2026-12-16（HEAD `877dc284`）。2026-12-17 に「ドキュメント」「決定事項」「受け入れ条件」「落とし穴」「対象外」の節を追加 |
| 承認 | 確定（[GUIDE D-74](../GUIDE.md#d-74-ターゲット別ソース選択と条件付きコンパイル属性e31e32)） |
| 手本にする既存実装 | 属性構文解析と配置検証: `src/parser.rs` の `attributes()`・`LinkAttribute`・`CpuAttribute`。AST バイナリ符号化: `src/syntax_codec.rs`（`FRONTEND_FORMAT`）。フォーマッタ属性出力: `src/formatter.rs`。ターゲットプロファイルと非アクティブ `extern` 監査: [E31](E31-manifest-target-sources-and-check-target.md) の `TargetProfile`・`Project::audit` |
| 主な影響ファイル | `crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs`, `src/syntax.rs`, `src/parser.rs`, `src/parse_control.rs`, `src/syntax_codec.rs`, `src/frontend_cache.rs`, `src/formatter.rs`, `src/lib.rs`, `src/driver/project.rs`, `src/check_incremental.rs`, `src/api_diff.rs`, `src/docgen.rs`, `src/lsp.rs`, `src/explain/codes/E0002.md`, `tests/cfg_attribute.rs`（新規）, `tests/suite_frontend.rs`, `tests/package_summary.rs`, `tests/packages.mjs`, `docs/language/01-overview-and-declarations.md`, `docs/language/07-diagnostics.md`, `docs/architecture/02-build-cache-and-platform.md`, `docs/architecture/03-frontend-and-types.md`, `docs/language.md`, `docs/architecture.md`, `README.md`, `_features/README.md`, `_features/GUIDE.md`（2026-12-17 に実装に合わせて訂正。`SourceInput` を作るほかのファイルにもフィールドを 1 つ足した。「実装と検証」） |

## 実装者向け早見

- **Wave 5 の子チケット**: Wave 5（親 [PW05](../../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md)）が子チケットとして引き受ける（2026-12-17）。着手は [PW04](../../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md) の完了の後で、Wave 5 のトレインの 5 番目のコミットにする（`E28` → `E29` → `E30` → `E31` → `E32`）。`docs/language.md`・`docs/architecture.md` の再合成と、`_features/README.md`・`_features/GUIDE.md` の更新は、`PW05` の締めくくりのコミットにまとめる。`E30` のパッケージインスタンスと組み合わせたときの確認は、`PW05` の「コミット順から決まる追加の確認」にある。
- **ゴール**: C/C++ 風のテキストプリプロセッサ（`#ifdef`）ではなく、既存の `@...` 属性構文に統合されたトップレベル宣言用の `@cfg(<predicate>)` 属性を導入する。全ターゲットの宣言を常にパースして構文キャッシュ（`TZFRONT`）・`tsuzuri fmt`・`tsuzuri audit` を全分岐に対して機能させたまま、名前解決・型検査の入口で `TargetProfile` に合致しない宣言を除外する。
- **[E31](E31-manifest-target-sources-and-check-target.md) との責務境界の固定**: ディレクトリ・ファイル単位の物理分離は `Tsuzuri.toml` の `[sources]`（E31）のみが担い、`@cfg(...)` は**ファイル内のトップレベル宣言単位のみ**に付与できるものとする（`namespace` や式・文・フィールド単位には付与しない）。
- **タイポによる静かな無効化の禁止**: `@cfg(os = "win32")` や `@cfg(target_os = "windows")` のような未知のキー・未知のターゲット文字列は、非アクティブな分岐であってもパース時に `E0002` で即座に拒否する。

## 目的

[E31](E31-manifest-target-sources-and-check-target.md) の `[sources]` により数千行規模の OS バックエンドディレクトリはクリーンに分離できるが、共通モジュール（例: `Akari.tz` の起動エントリ、デフォルト修飾キー定数、E2E テスト内の OS 別検証フック）や 1〜2 ファイルで完結する小規模 FFI ライブラリでは、数行の分岐のためだけに全 OS 分のディレクトリと同名中継ファイルを作るのは冗長である。一方、字句解析前にテキストを切り落とす `#ifdef` 方式は、非アクティブ分岐の構文崩壊・`tsuzuri fmt` の破綻・ソース単位キャッシュの分裂を招く。

本チケットでは、[GUIDE D-74](../GUIDE.md#d-74-ターゲット別ソース選択と条件付きコンパイル属性e31e32) の第 2 段階として、パース後・型検査前フィルタ方式の `@cfg(...)` 属性を実装する。

## 着手条件と停止条件

### 着手条件

- [E31](E31-manifest-target-sources-and-check-target.md) が完了していること（`TargetProfile`、`tsuzuri check --target`、ターゲット別 `TZDEPS` キー、非アクティブ `extern` 監査が利用可能であること）。
- GUIDE-LITE §3 の基準コマンドが通り、ベースライン通過件数および現在の `FRONTEND_FORMAT` 値を控えていること。

### 停止条件

- `@cfg` を使用しない既存プログラムの生成 LLVM IR・診断出力・フォーマット結果が 1 byte でも変わる場合。
- 構文キャッシュ `TZFRONT` をターゲットごとに別パックへ複製する必要が生じた場合（`Program` にはフィルタ前の全宣言と `@cfg` 条件を保持し、デコード後にメモリ上でフィルタする）。
- 既存のテストの期待値を書き換える必要が生じた場合。

## 現状

- `src/parser.rs` の `attributes()` は `@trusted`・`@link`・`@weak`・`@last_error`・`@count`・`@c_layout`・`@returns_retained`・`@cpu`・効果属性・`@json`・`@inline`/`@cold` 等を解析するが、ターゲット条件属性 `@cfg` は存在しない。
- 同一ファイル内に `@link(framework = "AppKit") extern class ...` と Windows 専用 `extern interface ...` や同名関数の OS 別実装を並べて書く手段がない。
- **2026-12-17 に訂正**: `@json` は `attributes()` ではなく、`record` のフィールドと `union` のケースの前で `json_attribute` が読む。`attributes()` が読むのは、上の一覧のほかの属性と `@packed`・`@soa` である。

## 変えてはいけない意味

1. `@cfg` 属性を持たないプログラムの構文木・型検査・所有権検査・生成 LLVM IR・`tsuzuri fmt` 出力は従来と 1 byte も変わらない。
2. 新しい予約語は追加しない（`cfg`・`os`・`arch`・`family`・`all`・`any`・`not` はすべて `@cfg(...)` 内部でのみ解釈し、通常の変数名・関数名・フィールド名として引き続き使用できる）。
3. アクティブな `@cfg` 宣言に対する純粋性（`pure def`）・所有権・効果表明（`@no_*`）・`@trusted` 権限検査は、`@cfg` なしの宣言と完全に同一に適用される。

## 仕様

### 前提とする他チケットのインターフェース

- [E31](E31-manifest-target-sources-and-check-target.md): `tsuzuri_diagnostics::target::TargetProfile`、`Project` の非アクティブ AST `extern` 監査統合、ターゲット別 `package_summary` キャッシュキー。

### 1. `@cfg(<predicate>)` の配置規則

1. **付与可能なトップレベル宣言**:
   - `using` 宣言
   - `const` / `const def` 宣言
   - `def` / `pure def` / `export def`（`@cpu` マルチバージョニング関数を含む）
   - `type`（型別名）・`record`・`union` 宣言
   - `.tt` の `class` 宣言および `.tz` の `instance` 宣言
   - `.tc` のコンピュテーションビルダ宣言
   - すべての `extern` 宣言（`extern def`・`extern view`・`extern address`・`extern type`・`extern class`・`extern category`・`extern protocol`・`extern interface`）
   - `test` および `bench` 宣言
2. **付与不可の位置**:
   - `namespace` 宣言、ファイル末尾の孤立属性、関数本体内の式・`let` 文、`record` の個別フィールド、`union` の個別ケース、`class` / `instance` / `extern class` / `extern interface` の個別メンバーへの付与はすべて `E0002`（新規診断 kind `misplaced_cfg_attribute`）で拒否する。
   - **2026-12-17 にレビューで追記**: `extern category`・`extern protocol` のメンバーへの付与も拒否する。メッセージは、`extern class` のメンバーと言わずに、それぞれの宣言を名指す（`a member of an extern category`・`a member of an extern protocol`。「レビュー指摘への対応」の 8）。
3. **複数指定と他属性との併用**:
   - 他の先頭属性（`///` ドキュメントコメント、`@trusted`、`@link`、`@c_layout`、`@cpu`、`@no_*` 等）と任意の順序で並べて記述できる。
   - **2026-12-17 に訂正**: 順序を問わないのは `@` の属性どうしである。ドキュメントコメントは、ほかの属性と同じく、`@cfg` を含む属性より前に書く（属性の後のドキュメントコメントは、`@trusted` などと同じく誤り。`@cfg` の後では `misplaced_doc_comment`）。
   - 1 つの宣言に複数の `@cfg(...)` が付与された場合は、すべての条件式が真のときに限りその宣言を有効とする（暗黙の `all(...)`）。
4. **2026-12-17 に追記（関数の書き方）**: `@cfg` を付けた `def` は、本体を `=` に続けて書く（`def f :: T = \x -> ...`）。本体を `fn f x = ...`・`let f = ...` で別に書くシグネチャ、その実装、括弧の引数の `fn f() -> T { ... }` には付けられない（`misplaced_cfg_attribute`）。`def rec` の組では、最初の宣言の `@cfg` が `and` の宣言に引き継がれ、`and` に書いた `@cfg` は `misplaced_cfg_attribute` である。`.tc` のビルダーの別名（`@alias`）にも付けられない。決定事項 D4・D5。

### 2. 条件式 `<predicate>` の構文と検証

```tsuzuri
@cfg(os = "macos")
@link(framework = "AppKit")
@trusted
extern class NSApplication : ObjC.Object { ... }

@cfg(os = "windows")
def default_shortcut_ctrl :: unit -> bool = \() -> true

@cfg(not(os = "windows"))
def default_shortcut_ctrl :: unit -> bool = \() -> false

@cfg(all(family = "unix", arch = "aarch64"))
def platform_tag :: unit -> string = \() -> "unix-arm64"
```

- **構文**:
  ```text
  predicate := "os" "=" string_literal
             | "arch" "=" string_literal
             | "family" "=" string_literal
             | "all" "(" [predicate ("," predicate)* [","]] ")"
             | "any" "(" [predicate ("," predicate)* [","]] ")"
             | "not" "(" predicate [","] ")"
  ```
- **受理するキーと文字列リテラル値（厳格検査）**:
  - `os`: `"macos"` | `"windows"` | `"linux"`
  - `arch`: `"aarch64"` | `"x86_64"` | `"wasm32"` | `"wasm64"`
  - `family`: `"unix"` | `"windows"` | `"wasm"`
  - これ以外のキー名（例: `target_os`）や構文違反（`not()` に 0 個または 2 個以上の引数など）は `E0002`（`cfg_attribute_syntax`）、既知キーに対する未知の文字列値（例: `os = "win32"`・`os = "darwin"`・補間文字列）は `E0002`（`unknown_cfg_target_value`）として、条件の真偽に関わらずパース時に拒否する。
  - **2026-12-17 にレビューで訂正**: `{...}` を含まない `$"..."` は、字句解析で普通の文字列リテラルになるので、値として受け付ける（`os = $"macos"`）。拒否するのは `{...}` を含む補間文字列とバイト列である（「レビュー指摘への対応」の 8）。
  - 条件式の入れ子深さ上限は `16`、1 つの `all` / `any` の要素数上限は `64` とし、超過時は `E1017`（`cfg_predicate_limit`）とする。
- **評価規則（`CfgExpr::eval(&self, profile: TargetProfile) -> bool`。2026-12-17 に訂正: 名前は設計 1 の `CfgPredicate::eval`）**:
  - `os = v`: `profile.os == Some(v)`（`wasm32` / `wasm64` ではすべての `os = ...` が `false`）
  - `arch = v`: `profile.arch == v`
  - `family = v`: `profile.family == v`
  - `all(ps)`: すべての要素が `true` のとき `true`（空 `all()` は `true`）
  - `any(ps)`: いずれかの要素が `true` のとき `true`（空 `any()` は `false`）
  - `not(p)`: `!p.eval(profile)`

### 3. パイプライン各段での扱い

1. **構文解析・キャッシュ（`src/parser.rs`, `src/syntax.rs`, `src/syntax_codec.rs`, `src/frontend_cache.rs`）**:
   - 全宣言をそのままパースし、`Program` に `@cfg` 条件を保持して `syntax_codec` でバイナリ保存する（`FRONTEND_FORMAT` を現在値から `+1` 更新する）。`TZFRONT` パックはターゲット非依存のまま共有する。
2. **フォーマッタ（`src/formatter.rs`）**:
   - 条件の真偽に関わらず、`@cfg(...)` 属性と対象宣言の両方を正規のインデント・改行・スペース規則（`os = "..."`、`all(a, b)`）で整形出力する。`formatter_changed_semantics` 検査はフィルタ前の AST 一致で検証する。
3. **型検査前の宣言フィルタ（`syntax::filter_cfg`）**:
   - `Project` が `check`・`build`・`test`・`run`・`bench`・`doc`・`api-diff`・`kg`・`lsp` 向けに `Program` 列を組み立てる際、`TargetProfile` で偽となるトップレベル宣言と、その宣言に紐づく脇テーブル要素（`links`・`weaks`・`trusted`・`extern_counts`・`last_error`・`returns_retained`・`c_layouts`・`cpu_attributes`・`codegen_attributes`・`effect_attributes`・`json_attributes`）を一体で除去する。
   - これにより、OS ごとに同名関数・同名型・同名 `using` を `@cfg(os = "macos")` と `@cfg(os = "windows")` で並べて書いても、選択された 1 つだけが名前解決と型検査に渡り重複定義エラー（`E1001`）にならない。
   - **2026-12-17 に訂正と追記**: 脇テーブルに `json_attributes` はない。`@json` の名前は `record` のフィールドと `union` のケースの中にあり、宣言と一緒に除かれる。除いた宣言の `dyn` 型（`Program::dyn_types`）と、関数の残らない active pattern も除く。`@cfg` を付けた宣言どうしの名前は構文解析では比べず、残った宣言の間で型検査の名前の登録が比べる（2 つが同じターゲットに残ると `E1001` `duplicate_name`）。フィルタは `SourceInput::target` で `parse_input` が掛け、`api-diff` と `doc` は project のターゲットで同じフィルタを掛ける。キャッシュは、利用者のソースの本文に `cfg` の語があるプロジェクトでターゲットごとに分かれる（`Project::cache_target`。決定事項 D6）。
   - **2026-12-17 にレビューで追記**: `test --doc`・`prove` は project のターゲットで、`kg diagram transitions` はホストのターゲットで、自分で構文解析した `Program` に同じフィルタを掛ける。語の `cfg` は、直前と直後が ASCII の英字・数字・`_` でない `cfg` である（「レビュー指摘への対応」の 1〜3・6）。
4. **`tsuzuri audit` と `--emit tzlib`**:
   - `audit` はフィルタ後の型付き `CheckedModule` 監査に加え、フィルタ前の `Program` 内で `@cfg` が偽となった `extern` 宣言群の `@trusted` 属性と `ffi` 権限も [E31](E31-manifest-target-sources-and-check-target.md) の非アクティブ `extern` 監査経路へ合流させる。
   - **2026-12-17 に追記**: 合流するので、`W1010` の文と報告の行は E31 の非アクティブなソースのものと同じである（`is in a source for another target`、`other target`、`"inactive":true`）。決定事項 D7。
   - **2026-12-17 にレビューで訂正**: `W1010` の文は `extern function 'f' is left out by '@cfg' on this target and not marked '@trusted'; review its contract and add '@trusted' above its declaration` にした。報告の行（`other target`、`"inactive":true`）は E31 と同じである（「レビュー指摘への対応」の 7、決定事項 D7）。
   - `--emit tzlib` は `@cfg` を含む元ソースをそのままアーカイブへ格納する。

## 設計

1. **`CfgPredicate` の定義と符号化（`src/syntax.rs`, `src/syntax_codec.rs`）**:
   - スタック消費を抑えるため `CfgPredicate` の再帰要素は `Vec<CfgPredicate>` / `Box<CfgPredicate>` で保持し、パース時とデコード時の双方で深さ上限 `16` を強制する。
   - 各トップレベル宣言を識別できるよう、宣言ノードまたは宣言インデックス対応の `cfg_attributes` テーブル（あるいは宣言構造体の `cfg: Vec<CfgPredicate>` フィールド）を持たせ、脇テーブル（`LinkAttribute` 等）も対象宣言の除外と連動して落とせるようにする（宣言の `Span` または宣言 ID で紐づける）。
   - **2026-12-17 に確定**: `Program::cfg_attributes: Vec<CfgAttribute>` に、`@cfg` を持つ宣言ごとに、宣言を持つ列とその添字（`CfgDeclaration`）、`@cfg` ごとの条件、宣言の span を置く。宣言の構造体は変えない。添字で指すのは、`Mode::Interface` の符号が span を持たないためで、どの宣言が条件付きかが interface hash に入る（決定事項 D9）。脇テーブルの要素は、従来どおり宣言の名前の位置で突き合わせる。
2. **`parser` と `formatter` の拡張（`src/parser.rs`, `src/formatter.rs`）**:
   - `attributes()` に `"cfg"` アームを追加し、`using` 宣言の前にも `attributes()`（`@cfg` のみ許可、他属性は既存の misplaced エラー）を受理する入口を設ける。
   - `formatter.rs` で他の先頭属性と同様に `@cfg(...)` を整形出力する。
3. **`filter_cfg` と `Project` 統合（`src/syntax.rs`, `src/driver/project.rs`）**:
   - `Program::filter_cfg(&self, profile: TargetProfile) -> Program`（`@cfg` を 1 つも持たない `Program` はクローンや走査を最小化する高速パス付き）を実装し、解析入口で適用する。
   - **2026-12-17 に訂正**: `Program::filter_cfg(&mut self, profile: TargetProfile) -> Program` にした。残る宣言をその場に残し、除いた宣言と脇テーブルの要素を返す（`audit` が使う）。`cfg_attributes` が空なら何も走査せず、確保もしない（決定事項 D8）。

## 実装手順

1. **ベースライン確認**: 現在の `FRONTEND_FORMAT` 値と、`cargo clippy --workspace --lib --bins -- -D warnings`・`cargo nextest run --locked --test suite_frontend` の通過件数を控える。
2. **`CfgPredicate`・診断 `kind`・パーサ・`syntax_codec` の実装**: `MisplacedCfgAttribute`・`CfgAttributeSyntax`・`UnknownCfgTargetValue`・`CfgPredicateLimit` を登録し、全種類のトップレベル宣言への `@cfg` パース・不正位置/未知値拒否・`syntax_codec` 往復テストを `tests/cfg_attribute.rs` に追加して通す（2026-12-17 に訂正: `syntax_codec` はクレートの外から使えないので、往復と復号の深さのテストは `src/syntax_codec.rs` の単体テストに置いた）。
3. **`formatter` 対応**: `@cfg` 付き宣言（`using`・`def`・`extern class`・`extern interface`・`record`・`test` 等）の整形と冪等性テストを通す。
4. **`filter_cfg`・`check --target`・`audit` 統合**: `TargetProfile` による宣言＋脇属性の一括除外を接続し、同一ファイル内の OS 別同名関数・Objective-C `extern class` と Windows `extern interface` の共存、および `tsuzuri audit` による非アクティブ `@cfg` 分岐の未信頼 `extern` 検出を E2E で検証する。
5. **ドキュメント同期・ゲート検証**: `docs/language.md`・`docs/architecture.md`・`README.md` を更新し、`node scripts/gen-docs.mjs --check`・`node scripts/check-pr-ready.mjs` および T2 テスト（native / WASM × `-O0` / `-O3`）を通す。

## テスト計画

- **単体テスト（`tests/cfg_attribute.rs`）**:
  - `os`・`arch`・`family`・`all`・`any`・`not` の全組み合わせに対する `TargetProfile` ごとの評価結果。
  - 同一モジュール内で `@cfg(os = "macos")` と `@cfg(os = "windows")` と `@cfg(os = "linux")` を付けた同名 `def` / `record` / `using` / `extern` が各ターゲットで衝突せず型検査・IR 生成を通ること。
  - `@cfg(os = "macos") @link(framework = "AppKit")` のリンク属性が Windows / Linux / `wasm32` ターゲットで完全に除去されること。
  - `os = "win32"`（未知値）、`target_os = "windows"`（未知キー）、深さ 17 の入れ子、`namespace` や式・レコードフィールドへの `@cfg` 付与がそれぞれ `E0002` / `E1017` で拒否されること。
  - 通常の識別子 `let cfg = 1`・`let family = "a"` が予約語衝突なく使えること。
- **CLI / E2E テスト（`tests/packages.mjs`）**:
  - `[sources]`（[E31](E31-manifest-target-sources-and-check-target.md)）でディレクトリ分離した `MacOS/`・`Windows/` バックエンドを、ルートファイルの `@cfg(os = "...")` から呼び分けるプロジェクトに対し、`tsuzuri fmt --check`・`tsuzuri check --target aarch64-apple-darwin`・`tsuzuri check --target x86_64-pc-windows-msvc`・`tsuzuri audit` がすべて期待どおり動作すること。

## ドキュメント

- `docs/language/01-overview-and-declarations.md`（`@cfg(...)` の配置規則・条件式・評価規則）、`docs/language/07-diagnostics.md`（診断 kind `misplaced_cfg_attribute`・`cfg_attribute_syntax`・`unknown_cfg_target_value`・`cfg_predicate_limit`）、`docs/architecture/03-frontend-and-types.md`（`CfgPredicate`、`filter_cfg`、`FRONTEND_FORMAT`）を更新し、`node scripts/gen-docs.mjs` で `docs/language.md`・`docs/architecture.md` を再生成する。
- `README.md` の機能の一覧に `@cfg(...)` を足す。
- `Tsuzuri-Reference` を同期する。対象は、`docs/expressions/contracts-and-attributes.md`（「組み込み属性（全 21 種）」の一覧と数）、`docs/compiler/directives.md`（「プリプロセッサを排した理由」「ディレクティブを代替するソース上の宣言と属性」「他言語との対応比較」）、`docs/compiler/diagnostics.md`（診断 kind）である。ほかに記述が要るページ（`@link` と `extern` を説明する `docs/compiler/native-interop.md` など）がないかを、`@cfg`・診断 kind の名前・「プリプロセッサ」で全ページを検索して確かめる。

## 決定事項

- **D1（確定：[GUIDE D-74](../GUIDE.md#d-74-ターゲット別ソース選択と条件付きコンパイル属性e31e32)）**: 全ターゲットの宣言を常にパースし、名前解決と型検査の入口で、`TargetProfile` に合わない宣言を除く。字句解析の前にテキストを切り落とす `#ifdef` 方式は導入しない。非アクティブな分岐の構文エラーの見落とし、`tsuzuri fmt` が整形できなくなること、ソース単位のキャッシュがターゲットごとに分かれることを避けるため。
- **D2（確定：GUIDE D-74）**: `@cfg(...)` を付けられるのは、ファイルの中のトップレベル宣言だけにする。ディレクトリとファイルの単位の分離は、[E31](E31-manifest-target-sources-and-check-target.md) の `[sources]` だけが担う。
- **D3（確定：GUIDE D-74）**: 条件に使える語は、`os`・`arch`・`family` と `all`・`any`・`not` に限る。未知のキーと未知の値は、非アクティブな分岐でも、パース時に `E0002` で拒否する。書き間違いで宣言が気づかれないまま無効になるのを防ぐため。
- **D4（2026-12-17、委任で決定）**: `@cfg` を付けた `def` は、本体を宣言に続けて書いたものに限る。同じ名前の宣言を条件を変えて並べると、別に書いた `fn`・`let` の実装がどのシグネチャのものかを名前で決められないため。括弧の引数の `fn f() -> T { ... }` も、ドキュメントにない古い形なので対象にしない。
- **D5（2026-12-17、委任で決定）**: `def rec` の組の `and` は、組の最初の宣言の `@cfg` を引き継ぎ、自分では書かない。組の一部だけが除かれると、残った関数が除いた関数を呼ぶため。
- **D6（2026-12-17、委任で決定）**: 解析のキャッシュ（manifest `m-`・要約 `s-`・依存パッケージ行 `g-`）をターゲットごとに分けるのは、`[sources]` のターゲットのキーに加えて、利用者のソースの本文に語の `cfg`（直前と直後が ASCII の英字・数字・`_` でない `cfg`）があるプロジェクトとする。要約のキーは構文解析の前に決まるので、本文で判定する。`@cfg` を書けば語の `cfg` が必ずある（`@` と `cfg` の間にコメントを挟んでも同じ）ので取りこぼしはなく、語がほかの意味で現れるだけのソース（コメントの `app.cfg` など）では、キャッシュが分かれるだけで結果は変わらない。構文パック `p-` は分けない。（2026-12-17 にレビューで訂正: 最初の実装は部分文字列で判定したので、`load_cfg` のような識別子だけのソースでもキャッシュが分かれた。「レビュー指摘への対応」の 6）
- **D7（2026-12-17、委任で決定）**: `audit` は、`@cfg` で除いた `extern` の宣言を、E31 の `Analysis::add_inactive_externs` に渡す。E31 の「提供インターフェース」が想定した合流で、報告の行（`other target`、`"inactive":true`）は E31 のものと同じである。（2026-12-17 にレビューで変更: `ExternUse::inactive` を理由（`capabilities::Inactive` の `Source`・`Cfg`）にして、`W1010` の文だけを分けた。`@cfg` の文は `is left out by '@cfg' on this target`、E31 の文 `is in a source for another target` は変えていない。「レビュー指摘への対応」の 7）
- **D8（2026-12-17、委任で決定）**: `filter_cfg` は `&mut self` を取り、残る宣言を複製しない。除いた宣言を返すので、`audit` も同じ関数を使う。
- **D9（2026-12-17、委任で決定）**: `cfg_attributes` は宣言を列と添字で指し、`Mode::Interface` の符号にも含める。span で指すと、interface hash に宣言との対応が入らず、条件を別の宣言に付け替えても hash が変わらない。
- **D10（2026-12-17、委任で決定）**: `tsuzuri fmt` は `@cfg(...)` を `@link(...)` と同じ字句の規則で整形する（`=` の両側と `,` の後に空白、`(` の内側と `,` の前に空白なし）。名前と `(` の間の空白は、`@link` と同じく書いたとおりに残す。

## 受け入れ条件

- [x] 「仕様」1 のすべての種類のトップレベル宣言に `@cfg(...)` を付けられる。付けられない位置（`namespace`、ファイル末尾の孤立属性、式・`let` 文、フィールド、ケース、メンバー）は `E0002`（`misplaced_cfg_attribute`）で拒否する。
- [x] 未知のキーと構文違反（`cfg_attribute_syntax`）、未知の値（`unknown_cfg_target_value`）、入れ子の深さ 16 と要素数 64 の超過（`E1017` `cfg_predicate_limit`）を、条件の真偽にかかわらず、パース時に拒否する。
- [x] `check`・`build`・`test`・`run`・`bench`・`doc`・`api-diff`・`kg`・`lsp` が、`TargetProfile` で偽になる宣言と、その宣言に付く脇テーブルの要素（`@link` など）を、型検査の前に除く。OS 別に並べた同名の `def`・型・`using`・`extern` が、重複定義のエラー（`E1001`）にならない（`check`・`build`・`run`・`test`・`doc`・`api-diff` はテストで確かめた。`bench`・`kg`・言語サーバーは、同じ `parse_input` と `SourceInput::target` を通る。自分で構文解析する `test --doc`・`prove`・`kg diagram transitions` は、レビューの後に直してテストで確かめた）。
- [x] `tsuzuri fmt` が、条件の真偽にかかわらず `@cfg(...)` と対象の宣言を整形し、2 回目の整形で出力が変わらない。
- [x] `tsuzuri audit` が、`@cfg` で偽になった `extern` の `@trusted` と `ffi` 権限も検出する。`--emit tzlib` が、`@cfg` を含む元のソースをそのまま収録する。
- [x] 構文キャッシュ `TZFRONT` をターゲットで分けず、`FRONTEND_FORMAT` を 1 上げている（60 から 61）。
- [x] `@cfg` を使わない既存プログラムの構文木・型検査・所有権検査・生成 LLVM IR・`tsuzuri fmt` の出力が 1 byte も変わらず、既存のテストの期待値を変えていない。`cfg`・`os`・`arch`・`family`・`all`・`any`・`not` を通常の識別子として使える（符号の形式を固定する `syntax_codec::tests::pins_encoding_format` の値だけは、`FRONTEND_FORMAT` を上げる手順どおり 1 byte 更新した。「実装と検証」）。
- [x] 「テスト計画」の項目をすべてテストにして、通過している（native と WASM の `-O0`／`-O3` を含む。macOS arm64 で確かめた。ほかのホストはトレインの CI で確かめる）。
- [x] 「ドキュメント」の文書と `Tsuzuri-Reference` を更新している。`node scripts/check-pr-ready.mjs`、対象の Rust テスト、`node tests/packages.mjs` が通過している（章ファイル、`README.md`、`src/explain/codes/E0002.md` を更新し、`docs/language.md`・`docs/architecture.md` は `PW05` の締めくくりのコミットで作り直した。`Tsuzuri-Reference` はブランチ `docs/wave5-packages-and-targets` で更新し、トレインのマージの後にマージする。トレインで、`check-pr-ready.mjs` の 9 項目、全 Rust テスト 4,730 件、`node tests/packages.mjs` がすべて通過した。詳細は `PW05` の完了の記録の「T2 の検証」にある）。

## 落とし穴

- 宣言を除くときは、その宣言に付く脇テーブルの要素（`links`・`weaks`・`trusted`・`extern_counts`・`last_error`・`returns_retained`・`c_layouts`・`cpu_attributes`・`codegen_attributes`・`effect_attributes`・`json_attributes`）も一緒に除く。`links` が残ると、Windows 向けのビルドが `AppKit` をリンクしようとする（2026-12-17 に訂正: `json_attributes` はない。「仕様」3 の 3 の訂正）。
- `FRONTEND_FORMAT` を上げ忘れると、古い構文キャッシュを新しい形式として読む。
- 入れ子の深さの上限 16 は、パース時だけでなく、構文キャッシュのデコード時にも強制する。壊れたキャッシュの深い入れ子でスタックを使い切らないため。
- `formatter_changed_semantics` の検査は、フィルタの前の AST で比べる。フィルタの後で比べると、非アクティブな分岐の変化を見逃す。
- `@cfg` を 1 つも持たない `Program` は、複製と走査を最小にする高速パスを通す。全ファイルを複製すると、`@cfg` を使わないプロジェクトの検査時間が延びる。
- `using` 宣言の前に受け付ける属性は `@cfg` だけにする。ほかの属性は、既存の misplaced のエラーのままにする。
- 新規の `tests/cfg_attribute.rs` は、`tests/suite_frontend.rs` などの `suite_*.rs` に `#[path]` で登録する。登録しないと実行されないので、`cargo nextest run` の出力でテストの件数を確かめる。

## 対象外

- `namespace`、式・文、`record` のフィールド、`union` のケース、`class`・`instance`・`extern class`・`extern interface` のメンバーへの `@cfg`（`E0002` で拒否する）。
- ディレクトリとファイルの単位の分離。[E31](E31-manifest-target-sources-and-check-target.md) の `[sources]` が担う。
- `os`・`arch`・`family` のほかの条件キーと、「仕様」2 に挙げた値のほかの値。
- C/C++ 風のテキストプリプロセッサ（`#ifdef`）。

## 実装と検証（2026-12-17）

Wave 5（[PW05](../../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md)）のトレインの 5 番目のコミットとして、手順 1〜4 と、手順 5 のうち章ファイル・`README.md` の更新と検証を実装した。E31（`c6343902`）の上に載せてある。着手時の `FRONTEND_FORMAT` は 60 だった。トレインの統合で、レビューの後に修正された E28〜E31（E30 は `b6b996ee`、E31 は `da43068c`）の上に、衝突なしで載せ直した。

### 実装した内容

- `crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs`: `since "2026.12.14+stable.1"` の組に `cfg_attribute_syntax`・`misplaced_cfg_attribute`・`unknown_cfg_target_value`（`E0002`）と `cfg_predicate_limit`（`E1017`）を足した。診断コードの番号は増やしていない。
- `src/syntax.rs`: `CfgKey`・`CfgPredicate`（`eval`）・`CfgDeclaration`・`CfgAttribute`、`MAX_CFG_DEPTH`（16）・`MAX_CFG_PREDICATES`（64）、`Program::cfg_attributes`、`Program::filter_cfg`（そのために `Program` に `Default` を足した）。
- `src/parser.rs`: `attributes()` の `@cfg`（`cfg_attribute`・`cfg_predicate`）、`using` の前の `@cfg`（`using_cfg`）、宣言ごとの記録（`record_cfg`）、`@cfg` の `def`（`ConditionalFunction`。構文解析の最後に、ほかの定義と共通にした `defined_function` で関数にする）、`and` への引き継ぎ（レビューの後は、シグネチャの組の `signature_cfg` と実装の組の `definition_cfg`）、`@cfg` のない `extern` だけとの重複の検査（`plain_extern`）、付けられない位置の `misplaced_cfg_attribute`（フィールド、ケース、メンバー、ファイルの末尾、`namespace`、`@alias`、`fn`・`let`・`and` の実装、本体のない `def`）。`src/parse_control.rs`: 式と文の `@cfg`。
- `src/syntax_codec.rs`: `CfgKey`・`CfgPredicate`（復号が深さ 16 を強制する）・`CfgDeclaration`・`CfgAttribute` と、両方のモードの `Program::cfg_attributes`。`src/frontend_cache.rs`: `FRONTEND_FORMAT` を 61 にした。
- `src/lib.rs`: `SourceInput::target` と、`parse_input` の `filter_cfg`。ライブラリの入口のターゲットは、コンパイラを動かしているマシンにした。`SourceInput` を作るほかのファイル（`src/lsp.rs`・`src/repl.rs`・`src/kg/mod.rs`・`src/kg/std_kg.rs`、単体テスト）にフィールドを足した。`src/check_incremental.rs`: `inputs_key` にターゲットを足した。
- `src/driver/project.rs`: `inputs()` のターゲット、`cache_target` の条件（利用者のソースの本文の語の `cfg`。レビューの後は `has_cfg_word`）、`audit` の `@cfg` で除いた `extern`。`src/api_diff.rs`・`src/docgen.rs`: project のターゲットのフィルタ。`src/formatter.rs`: 指紋で `cfg_attributes` の span を除く。`src/kg_capture.rs`・`src/const_type_expr.rs`: `Program` の新しいフィールド。

### 検証（macOS arm64、dev ビルド）

| コマンド | 結果 |
| --- | --- |
| `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings`、`cargo clippy --workspace --all-targets -- -D warnings` | 警告なし |
| 着手前の `cargo nextest run --locked --lib --bin tsuzuri --test suite_tooling --test suite_frontend --test suite_types --no-fail-fast` | 2,762 件中 2,760 件通過、3 件スキップ（`--lib` 910、`--bin tsuzuri` 53、`suite_tooling` 609、`suite_frontend` 590、`suite_types` 598）。失敗は E31 の記録と同じ `explain::the_docs_list_every_kind`（生成文書の再生成で通る）と `package_summary::a_graph_with_a_dependency_that_reaches_the_root_uses_reduced_analysis`（E30 の修正で通る） |
| 実装後の同じコマンド | 2,780 件中 2,778 件通過、3 件スキップ（`--lib` 912、`--bin tsuzuri` 53、`suite_tooling` 611、`suite_frontend` 604、`suite_types` 598）。失敗は着手前と同じ 2 件。足したテストは 18 件（`cfg_attribute` 14 件、`syntax_codec` の単体テスト 2 件、`package_summary` 2 件）で、その後に足した `cfg_attribute::test_runs_the_tests_of_its_target` を含む `cargo nextest run --locked --test suite_frontend cfg_attribute::` は 15 件とも通過 |
| `node tests/packages.mjs target/debug/tsuzuri`、`node tests/frontend_cache.mjs target/debug/tsuzuri`、`node tests/cache.mjs target/debug/tsuzuri` | 3 件とも通過（`packages.mjs` に E32 の節を足した） |
| `node tests/features.mjs target/debug/tsuzuri effect_attributes`・`active_patterns`・`contracts`・`constants` | 4 件とも通過（native と WASM、`-O0` と `-O3`） |
| 既存の入力 250 件（`examples/`・`benchmarks/algorithm/`・`tests/fixtures/**/Main.tz`）の `--emit llvm` と終了状態・標準出力・標準エラーを、トレインの基点のコンパイラの出力と比較 | 250 件のすべてで差分なし（`diff -rq` が 0 件。245 件がビルドに成功し、5 件は基点のコンパイラでも同じ診断で失敗する） |
| `std/`・`examples/`・`tests/fixtures/` の 429 ファイルの `tsuzuri fmt --check` と `tsuzuri fmt` を、E31 のコンパイラと比較 | 終了状態、標準エラー、整形後のファイルがすべて一致（`--check` が通るのは 198 件で、E31 のコンパイラと同じ） |
| `TSUZURI_BIN=target/debug/tsuzuri node scripts/check-cli-docs.mjs` | 4 検査とも通過 |
| `node scripts/repo-kb.mjs build`、`verify`、`node scripts/check-guide-lite.mjs` | 警告なし、通過 |
| `node scripts/gen-docs.mjs --check` | 失敗（想定どおり。`docs/language.md`・`docs/architecture.md` の再合成と、診断 kind の表の差分だけで、締めくくりのコミットで再生成する） |

### チケットから外れた判断

- 関数の書き方（本体を宣言に続けて書く `def` だけ）、`and` への引き継ぎ、キャッシュをターゲットで分ける条件、`audit` の合流、`filter_cfg` の形、宣言の指し方、`fmt` の空白は、「仕様」「設計」の「2026-12-17 に訂正」「2026-12-17 に追記」と、「決定事項」の D4〜D10 に書いた。
- 既存のテストの期待値で変えたのは、`syntax_codec::tests::pins_encoding_format` の固定値（`SMALL` の `Mode::Full` の符号）だけである。`Program::cfg_attributes` の長さの 1 byte（`00`）が増えた。この値は、符号を変えたときに `FRONTEND_FORMAT` と一緒に更新する決まりで（テストの注釈）、「仕様」3 の 1 が求める符号の変更の結果である。`@cfg` を使わない既存プログラムの IR・診断・整形の結果は変わっていない（上の表）。

### 残した課題

- 同じターゲットに残った同名の宣言の `E1001`（`duplicate_name`）は、最初の宣言の位置（`first defined here`）を関連情報に持たない。`@cfg` のない宣言どうしの重複（構文解析の `duplicate_function_signature` など）は持つ。
- 名前の解決で見つからない名前が、ほかのターゲットだけに残る `@cfg` の宣言にあるとき、`E1002` はそのことを示さない（「ほかのターゲットの `@cfg` の下にある」というヒントがない）。
- 除いた宣言だけが `(A | B)`・`:? T` を書いているとき、`Program::uses_anonymous_unions` は立ったまま残る（構文解析が本体ごとには記録しない）。型検査が匿名共用体の総称の宣言を合成するだけで、使われない宣言は IR に出ない。
- 除いた宣言の中の正規でない書き方（`Program::noncanonical`）は、どのターゲットでも報告される。`tsuzuri fmt` と `tsuzuri fix` は、すべての宣言を対象にする。
- `@cfg` の `def` は、`Program::functions` のほかの関数の後に並ぶ。`@cfg` を使うプログラムでは、IR の関数の順序と、関数ごとの診断の順序が、ソースの順序と違う（どちらも決定的である）。

### 更新した文書

`docs/language/01-overview-and-declarations.md`（節「宣言ごとのターゲットの条件（`@cfg`）」）、`docs/language/07-diagnostics.md`（`E0002`・`E1017`・`W1010` の行）、`docs/architecture/02-build-cache-and-platform.md`（節「Frontend cache（G17）」のファイル名のキー）、`docs/architecture/03-frontend-and-types.md`（節「条件付きコンパイル属性（`@cfg`、E32）」）、`README.md`（パッケージ管理の段落、`tsuzuri audit`）、`src/explain/codes/E0002.md`。`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_features/GUIDE.md`・`_perfs/README.md` と Tsuzuri-Reference は、トレインの締めくくりで更新する。

## レビュー指摘への対応（2026-12-17）

`1501656e` の独立したレビューの指摘 8 件に、次のとおり対応した。トレインの統合（`train/all`）の後で、E32 のコミットを修正した。指摘 1〜7 と指摘 8 の後半（`extern category`・`extern protocol` のメッセージ）は、修正の前のソース（テストだけを新しくしたもの）で、新しいテストが失敗することを確かめた。

1. **`tsuzuri test --doc` が、`@cfg` で除いた宣言の例も集める（不具合）**: 対応した。`doctest::examples_in_source` に引数 `target: TargetProfile` を足し、構文解析の後に `filter_cfg` を掛ける。`doctest::collect` は project のターゲットを渡す。std の例を読むテスト（`tests/std_examples.rs`・`tests/loop_growth.rs`）と単体テストは、ホストを渡す。テストは `doctest::tests::examples_are_those_of_the_declarations_of_the_target`（macOS と Windows のターゲットで、それぞれの宣言の例だけを集める）と `cfg_attribute::doc_examples_are_those_of_the_target`（`test --doc . --list --json` が、このマシンの宣言の例だけを示す）。修正の前は、`--list` が 3 つの宣言の例をすべて示した。
2. **`kg diagram transitions` が、フィルタの前の構文から同じ名前の最初の関数を読む（軽微な不具合）**: 対応した。`diagram::transitions::extract` は、構文解析の後に `filter_cfg(TargetProfile::host())` を掛ける。`kg` のコマンドは、ホストのターゲットで知識グラフを作る（`kg diagram` に `--target` はない）。テストは `diagram::transitions_read_the_declaration_of_this_target`（`family = "wasm"` の宣言を先に書いても、このマシンの宣言の遷移を描く）。ほかのターゲットで書いた知識グラフとの食い違いは、「残した課題」に書いた。
3. **`tsuzuri prove` が、`@cfg` で除いた宣言の `@ensures` の行を示す（軽微な不具合）**: 対応した。`run_prove`（`src/main.rs`）は、`ensures_lines` に渡す前に `filter_cfg(project.target)` を掛ける。テストは `prove::ensures_lines_come_from_the_declarations_of_the_target`（`sat` だけを返す偽のソルバーで、反例の文が、残る宣言の `@ensures \r -> r == x` を示す）。修正の前は、後に書いた、除かれる宣言の `@ensures \r -> r >= 100` を示した。

   指摘 1〜3 と同じ種類の箇所（`parse_input` の外で利用者のソースを構文解析する箇所）を、`src/` の全体で調べた（テストのコードを除く）。
   - フィルタを掛ける: `docgen.rs`（`doc`）、`api_diff.rs`（`api-diff`）、`doctest.rs`（`test --doc`。指摘 1）、`main.rs` の `run_prove`（指摘 3）、`diagram/transitions.rs`（指摘 2）、`driver/project.rs` の `audit` の `@cfg` の節（除いた側を使う）。
   - すべての宣言が要る: `formatter.rs`（`fmt` はすべての宣言を整形し、前後の指紋を比べる）、`frontend_cache.rs`（構文パックはフィルタの前の `Program` を持つ）、`lib.rs` の `parse_input`（読んだ後にフィルタを掛ける）、`driver/project.rs` の `parse_inactive_sources`（ほかのターゲットのソースの構文の検査）と `audit` の非アクティブなソースの節（どの宣言もほかのターゲットのもの）、`repl.rs`（入力の続きの判定、`:type`、入力を名前でまとめて差し替える `classify`）。REPL は、条件の違う同じ名前の宣言を 1 つの項目にまとめて差し替えるので、すべての宣言が要る。解析は、`Project::single_main` のホストのターゲットで `parse_input` を通る。
   - std だけを読む（std は `@cfg` を使わない）: `stdlib.rs` の `cached_program`、`guide_std.rs`、`find.rs` の `OptInNames::read`。
   - `fix`・`find`（利用者のソース）・MCP・言語サーバー・`kg`（`diagram transitions` のほか）・`coverage` は、構文解析器を直接呼ばず、`parse_input` を通った解析の結果を使う。
4. **`def rec` の組の `@cfg` が、組の間の `fn` の実装で失われる（軽微な不具合）**: 対応した。組の条件を、シグネチャの組（`signature_cfg`）と実装の組（`definition_cfg`）に分けて持つ。それぞれ、組の変数（`signature_group`・`definition_group`）を書き換えた宣言だけが書き換える。指摘の配置（`def helper :: i64 -> i64`、`@cfg(os = "macos") def rec even ...`、`fn helper x = x`、`and odd :: ... = ...`）では、1 つだった `group_cfg` を `fn helper` が空にしたので、`and odd` が条件なしで残り、Windows では `E1002`（`'even'`）になった。同じ原因で、`def rec even` と型のない `and odd n = ...` の間にシグネチャを挟むと、`and` の誤り（`misplaced_cfg_attribute`）が出なかったので、実装の組も同じに直した。テストは `cfg_attribute::a_rec_group_keeps_its_cfg_across_other_declarations`（macOS では `even`・`odd` が残り、Windows では両方とも除かれて検査が通る。型のない `and` は、どちらのターゲットでも `misplaced_cfg_attribute`）。
5. **重なる複数ケースの active pattern の重複が、構文解析器の作る名前で報告される（軽微）**: 対応した。`check` の `duplicate` は、構文解析器が作る active pattern の関数（`$active.Even.Odd.total`）と、そのケースの union（`Active$active$Even$Odd$total$result`）の名前を、書いたとおりの `(|Even|Odd|)` で示す（部分 active pattern は `(|Even|_|)`）。テストは、`cfg_attribute::names_meet_only_among_the_declarations_of_one_target` に足した 3 つの形（複数ケース、部分、1 ケース）。最初の宣言の位置の関連情報と、ほかのターゲットの宣言にある名前のヒントは、「残した課題」に書いた。
6. **キャッシュを分ける判定が部分文字列である（性能のリスク）**: 対応した。`driver::project::has_cfg_word` が、直前と直後が ASCII の英字・数字・`_` でない `cfg` を探す。`cache_target` と `audit` の両方が、この関数を使う。`@` と `cfg` の間にコメントを挟んだ `@/* x */cfg(...)` も `@cfg` なので、`@cfg` の形では探さない。テストは `cfg_attribute::only_the_word_cfg_splits_the_caches_by_target`（`load_cfg` だけのソースは `cache_target` が `None`、`@/* a comment */cfg(os = "windows")` のソースは `Some`）。文書の「`cfg` の語」には、語の定義を添えた（D6）。
7. **`@cfg` で除いた `extern` の `W1010` の文（軽微）**: 対応した。`ExternUse::inactive` を、`bool` から理由の `Option<capabilities::Inactive>`（`Source`・`Cfg`）にした。`add_inactive_externs` は引数で理由を受け取り、`Project::audit` の 2 か所が渡す。`untrusted_externs_with_policy` は、`Cfg` のとき `extern function 'f' is left out by '@cfg' on this target and not marked '@trusted'; review its contract and add '@trusted' above its declaration` を出す。E31 の文と、それを固定する `tests/packages.mjs` の期待値は変えていない。報告の `ExternReport::inactive` は `bool` のままである。テストは、`cfg_attribute::audit_reports_the_extern_declarations_that_cfg_leaves_out` に足した文の検査。
8. **`os = $"macos"` を受け付ける（軽微）**: 字句解析は変えず、文書を直した（委任で決定）。`{...}` を含まない `$"..."` は、字句解析で普通の文字列リテラルになるので、ほかの文字列リテラルと区別しない。拒否するのは `{...}` を含む補間文字列とバイト列で、`docs/language/01-overview-and-declarations.md` と「仕様」2 をそう直した。テストは、`cfg_attribute::keys_and_values_are_checked_in_every_branch` に足した `os = $"macos"`。あわせて、`extern category`・`extern protocol` の本体の中の `@cfg` が `a member of an extern class` と報告されていたので、それぞれの宣言を名指すようにした（`objc_member` が `ObjcContainer` で選ぶ）。テストは、`cfg_attribute::cfg_is_rejected_where_no_top_level_declaration_follows` に足した 2 件。

**レビューの後に見つけた不具合（委任で決定）**: `@cfg` を使うプロジェクトでは、ほかのターゲットで書いた知識グラフを、このマシンの `kg` のコマンドが新しいものとして使っていた。`kg::input::source_hash` がターゲットを含まなかったためである（`[sources]` のプロジェクトは、ソースの集合がターゲットで違うので、古いと判定されていた）。`build . --target wasm32 --kg` の後の `kg diagram transitions` は、グラフを作り直さず、wasm の宣言の記号に対して、このマシンの宣言の遷移を描いた。`-O0` のビルドは既定で知識グラフを書くので、`--kg` がなくても起きる。どのコマンドがほかのターゲットのグラフを書くかは E31 が決めたが、1 つのソースの集合がターゲットごとに違うグラフになるのは E32 からなので、E32 の不具合として直した。`source_hash` は、`Project::cache_target` が `Some` のとき、ターゲットの `cache_key()` をハッシュに加える。`None` のプロジェクト（`[sources]` のターゲットのキーも語の `cfg` もない）のハッシュは変わらないので、そのグラフと `manifest.json` は 1 byte も変わらない。テストは `cfg_attribute::a_graph_written_for_another_target_is_rebuilt_for_this_machine`（`build . --target wasm32 --emit llvm --kg` の後で、`kg diagram transitions --no-refresh` が `E2009`（`stale`）で止まり、`--no-refresh` のない実行が、このマシンの宣言でグラフを作り直す）。修正の前は、`--no-refresh` の実行が成功した。文書は、`docs/architecture/02-build-cache-and-platform.md` の「知識グラフのファイル（G27、D-60）」に書いた。

D4、D5（指摘 4 のほか）、D6（取りこぼしがないこと）、D7〜D10 と、固定値のテストの更新は、レビューの判断どおり変えていない。

文書は、`docs/language/01-overview-and-declarations.md`（条件の値、付けられない位置、ターゲットの宣言だけを見るコマンド、`W1010` の文、語の `cfg`）、`docs/architecture/02-build-cache-and-platform.md`（「Frontend cache（G17）」の語の `cfg`、E31 の「キャッシュ」と「監査」の項目）、`docs/architecture/03-frontend-and-types.md`（`and` の引き継ぎ、自分で構文解析するコマンドのフィルタ、監査の理由）を直した。

### 検証（レビューの後、macOS arm64、dev ビルド）

最終版の E28〜E30（E30 は `b6b996ee`）と E31（`da43068c`）の上に載せ直した後で、次を実行した。「載せ直す前」と書いた行は、載せ直す前のトレインで実行したもので、載せ直した後は `cargo clippy --workspace --all-targets` がそのテストのコンパイルを確かめた。

| コマンド | 結果 |
| --- | --- |
| `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings` | 警告なし |
| `cargo nextest run --locked --lib --bin tsuzuri --test suite_tooling --test suite_frontend --test suite_types --test suite_ffi --no-fail-fast` | 3,188 件中 3,187 件通過、3 件スキップ（`--lib` 913、`--bin tsuzuri` 53、`suite_tooling` 620、`suite_frontend` 610、`suite_types` 599、`suite_ffi` 393）。失敗は、生成文書の再生成で通る `explain::the_docs_list_every_kind` だけである。統合の直後（修正の前）は 3,181 件中 3,180 件通過で、足したテストは 7 件（`cfg_attribute` 4 件、`doctest` の単体テスト 1 件、`diagram` 1 件、`prove` 1 件） |
| `cargo nextest run --locked -p tsuzuri-diagnostics` | 39 件とも通過 |
| `node tests/packages.mjs`・`frontend_cache.mjs`・`cache.mjs`・`watch.mjs`（`target/debug/tsuzuri`） | 4 件とも通過 |
| 既存の入力 250 件の `--emit llvm` と終了状態・標準出力・標準エラーを、トレインの基点のコンパイラの出力と比較 | 差分なし（245 件がビルドに成功し、5 件は基点と同じ診断で失敗する） |
| `TSUZURI_BIN=target/debug/tsuzuri node scripts/check-cli-docs.mjs`、`node scripts/repo-kb.mjs build`・`verify`、`node scripts/check-guide-lite.mjs` | すべて通過、警告なし |
| 修正の前のソース（テストだけを新しくしたもの）での、新しいテストと検査を足したテスト（載せ直す前） | 8 件が失敗した（`--list` が 3 件、`'@ensures \r -> r >= 100'`、`E1002` `'even'`、`a member of an extern class`、`'Active$active$Even$Odd$total$result'`、`load_cfg` で `Some`、E31 の文、遷移 `s1 --> s2` がない）。知識グラフのテストは、載せ直した後に、ハッシュの変更を外すと失敗した（`--no-refresh` の終了コードが 0） |
| `cargo nextest run --locked --test suite_stdlib --test suite_ownership` の `std_examples::` と `loop_growth::`（載せ直す前） | 11 件とも通過（`examples_in_source` の引数を足した呼び出し） |
| `node tests/features.mjs target/debug/tsuzuri effect_attributes active_patterns contracts constants`（載せ直す前） | 4 件とも通過 |

### Copilot のレビュー（PR #339、2026-12-18）

トレインの PR #339 への Copilot のレビューの 1 回目が、このコミットのコードに 2 件を指摘した。2 件とも直した。足したテストは、直す前のコードで失敗することを確かめた。

| 指摘 | 対応 | テスト |
| --- | --- | --- |
| 1. ほかのターゲットの監査は、`@cfg` で除いた `extern category` が拡張するクラスを、除いた宣言の中だけで探していた。残る `extern "NSWindow" class Window` と、macOS だけの `extern category Extras : Window` では、Linux の監査が `OBJC_CLASS_$_Window` と報告した | `Analysis::add_inactive_externs` が、ソースの残った extern class（引数 `kept`）も探す。除いた宣言を先に探す | `cfg_attribute::audit_names_the_runtime_class_of_a_category_left_out`。直す前は `OBJC_CLASS_$_Window` だった |
| 2. フィルタは active pattern を関数の名前で残したので、ケースの span は最初の宣言のものだった（構文解析器が、名前ごとに 1 つの `ActivePattern` しか記録しなかった）。`bool` を返す macOS の `(\|Even\|_\|)` の後に、`i64` を返す Windows のものを書くと、Windows の検査が、除いた macOS の宣言の位置に結果の型の誤りを報告した | 同じ名前の 2 つ目からの宣言も、自分の `ActivePattern` を `Program::active_patterns` に持ち、複数ケースの union を自分のケースの span で作る。`filter_cfg` は、ケースのある宣言と一緒に `ActivePattern` を除く。`@cfg` を使わないプログラムの `Program` は変わらない | `cfg_attribute::an_active_pattern_keeps_the_spans_of_its_own_declaration`（部分 active pattern の診断の位置と、複数ケースの active pattern と union のケースの span） |

文書は、`docs/architecture/03-frontend-and-types.md`（「条件付きコンパイル属性（`@cfg`、E32）」の重複の検査と監査）を直した。

**2 回目**: このコミットのコードに 1 件の指摘があった。直した。足したテストは、直す前のコードで失敗することを確かめた。

| 指摘 | 対応 | テスト |
| --- | --- | --- |
| 3. 別のモジュールのクラスを修飾した名前で拡張するカテゴリー（bindgen が書く `extern category TzDrawing : Foundation.NSString`）を除くと、監査が `OBJC_CLASS_$_Foundation.NSString` と報告した。名前を `::` で区切ったのでモジュールの `.` が残り、このソースのクラスだけを探したため | `Project::audit` が、プロジェクトの extern class の実行時の名前を、修飾した名前（`Module.Class`）ごとに集める（除いたクラスとほかのターゲットのソースのクラスを先に、次に解析が見たクラス）。`capabilities::category_class` が、カテゴリーが書いた名前を型検査と同じに解決する（修飾のない名前はカテゴリーのモジュールのクラス、修飾した名前は、カテゴリーのモジュールの名前空間から外側へ順にモジュールを探す。`using` は見ない）。見つからないクラスは、書いた名前の最後の部分にする。1 回目の引数 `kept` は、この集まりに置き換えた | `cfg_attribute::audit_resolves_the_qualified_class_of_a_category_left_out`（別のモジュール `Foundation` の `extern "NSMutableText" class Text` を `Foundation.Text` と書くカテゴリー）。直す前は `OBJC_CLASS_$_Foundation.Text` だった |

2 回目の文書は、`docs/architecture/03-frontend-and-types.md` の監査の項目を直した。

**3 回目**: このコミットのコードに 2 件の指摘があった。2 件とも直した。足したテストは、直す前のコードで失敗することを確かめた。

| 指摘 | 対応 | テスト |
| --- | --- | --- |
| 4. 2 回目の解決は、名前空間のあるモジュールのクラスを見つけなかった。`namespace Acme::UI` の 2 つのファイルで、`Foundation.tz` の `extern "NSMutableText" class Text` を macOS だけのカテゴリーが `Foundation.Text` と書くと、Linux の監査は `OBJC_CLASS_$_Text` と報告した。クラスの表は `.` で区切った内部のモジュールのキーを使い、照合は `::` で区切った名前空間を歩いていたため（`::` で明示した修飾も同じ） | 書いた名前からキーを作り直すのをやめ、言語サーバーと同じモジュールの名前の対応（`lsp::ModuleNames`。名前空間、`using`、パッケージを型検査と同じに扱う）を、ほかのターゲットのソースを含むすべてのソースについて作り（`ModuleNames::of_sources`）、カテゴリーのソースから書いた名前を解決する。2 回目の `capabilities::category_class` は、この解決に置き換えた | `cfg_attribute::audit_resolves_the_class_of_a_category_in_a_namespace`（`Foundation.Text` と `Acme::UI::Foundation.Text` の 2 つのカテゴリー）。2 回目のテストも残した。直す前は `OBJC_CLASS_$_Text` だった |
| 5. 言語サーバーのモジュールの名前（`ModuleNames::from_previous`）は、字句からヘッダーを読む `declared_header` が `@` で止まったので、`@cfg(...)` の下の `using` と、その後のすべての `using` を失い、`Circle.` の補完がメンバーを示さなかった | `declared_header` が、`using` の前の `@cfg(...)` を構文解析器で読み、project のターゲットで評価する。成り立たない `using` は飛ばし、後の `using` を読み続ける。読めない条件のところでヘッダーを終えるので、後の構文エラーからの回復は変わらない | `lsp::a_using_under_cfg_imports_for_completion_on_the_target`（`@cfg(all())` の `using` は補完に効き、`@cfg(any())` の `using` は効かず、その後の `using` は効く）。直す前は、`@cfg(all())` でも補完が空だった |

3 回目の文書は、`docs/architecture/03-frontend-and-types.md`（言語サーバーのヘッダーの読み取りと、監査のカテゴリーのクラスの解決）を直した。4 回目のレビューは求めず、CI の前に直した。
