# E32: トップレベル宣言の条件付きコンパイル属性 `@cfg(...)`

| 項目 | 内容 |
| --- | --- |
| ID | E32 |
| 優先度 | P2（[E31](_completed/E31-manifest-target-sources-and-check-target.md) のディレクトリ単位分離と補完し、共通モジュール内の薄い OS 接着コード・`extern` 宣言・`using`・テストケースをラッパーファイル量産なしに宣言単位で切り替えられるようにする） |
| 規模 | M |
| 依存 | [PW04](../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md), [E31](_completed/E31-manifest-target-sources-and-check-target.md), [G15](_completed/G15-platform-targets.md) |
| 後続 | [PW05](../_perfs/PW05-wave5-package-distribution-and-target-conditional-sources.md) |
| 関連 | [E15](_completed/E15-trust-boundary-and-capabilities.md), [E28](_completed/E28-tzlib-portable-package-archive.md), [G17](_completed/G17-incremental-compilation.md), [PB20](../_perfs/_completed/PB20-dependency-package-analysis-and-object-cache.md) |
| 親 | [PW05](../_perfs/PW05-wave5-package-distribution-and-target-conditional-sources.md) |
| 状態 | todo |
| 起票 | 2026-12-16（HEAD `877dc284`）。2026-12-17 に「ドキュメント」「決定事項」「受け入れ条件」「落とし穴」「対象外」の節を追加 |
| 承認 | 確定（[GUIDE D-74](GUIDE.md#d-74-ターゲット別ソース選択と条件付きコンパイル属性e31e32)） |
| 手本にする既存実装 | 属性構文解析と配置検証: `src/parser.rs` の `attributes()`・`LinkAttribute`・`CpuAttribute`。AST バイナリ符号化: `src/syntax_codec.rs`（`FRONTEND_FORMAT`）。フォーマッタ属性出力: `src/formatter.rs`。ターゲットプロファイルと非アクティブ `extern` 監査: [E31](_completed/E31-manifest-target-sources-and-check-target.md) の `TargetProfile`・`Project::audit` |
| 主な影響ファイル | `crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs`, `src/syntax.rs`, `src/parser.rs`, `src/syntax_codec.rs`, `src/frontend_cache.rs`, `src/formatter.rs`, `src/driver/project.rs`, `src/api_diff.rs`, `src/docgen.rs`, `src/lsp.rs`, `tests/cfg_attribute.rs`（新規）, `tests/packages.mjs`, `docs/language/01-overview-and-declarations.md`, `docs/language/07-diagnostics.md`, `docs/architecture/03-frontend-and-types.md`, `docs/language.md`, `docs/architecture.md`, `README.md`, `_features/README.md`, `_features/GUIDE.md` |

## 実装者向け早見

- **Wave 5 の子チケット**: Wave 5（親 [PW05](../_perfs/PW05-wave5-package-distribution-and-target-conditional-sources.md)）が子チケットとして引き受ける（2026-12-17）。着手は [PW04](../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md) の完了の後で、Wave 5 のトレインの 5 番目のコミットにする（`E28` → `E29` → `E30` → `E31` → `E32`）。`docs/language.md`・`docs/architecture.md` の再合成と、`_features/README.md`・`_features/GUIDE.md` の更新は、`PW05` の締めくくりのコミットにまとめる。`E30` のパッケージインスタンスと組み合わせたときの確認は、`PW05` の「コミット順から決まる追加の確認」にある。
- **ゴール**: C/C++ 風のテキストプリプロセッサ（`#ifdef`）ではなく、既存の `@...` 属性構文に統合されたトップレベル宣言用の `@cfg(<predicate>)` 属性を導入する。全ターゲットの宣言を常にパースして構文キャッシュ（`TZFRONT`）・`tsuzuri fmt`・`tsuzuri audit` を全分岐に対して機能させたまま、名前解決・型検査の入口で `TargetProfile` に合致しない宣言を除外する。
- **[E31](_completed/E31-manifest-target-sources-and-check-target.md) との責務境界の固定**: ディレクトリ・ファイル単位の物理分離は `Tsuzuri.toml` の `[sources]`（E31）のみが担い、`@cfg(...)` は**ファイル内のトップレベル宣言単位のみ**に付与できるものとする（`namespace` や式・文・フィールド単位には付与しない）。
- **タイポによる静かな無効化の禁止**: `@cfg(os = "win32")` や `@cfg(target_os = "windows")` のような未知のキー・未知のターゲット文字列は、非アクティブな分岐であってもパース時に `E0002` で即座に拒否する。

## 目的

[E31](_completed/E31-manifest-target-sources-and-check-target.md) の `[sources]` により数千行規模の OS バックエンドディレクトリはクリーンに分離できるが、共通モジュール（例: `Akari.tz` の起動エントリ、デフォルト修飾キー定数、E2E テスト内の OS 別検証フック）や 1〜2 ファイルで完結する小規模 FFI ライブラリでは、数行の分岐のためだけに全 OS 分のディレクトリと同名中継ファイルを作るのは冗長である。一方、字句解析前にテキストを切り落とす `#ifdef` 方式は、非アクティブ分岐の構文崩壊・`tsuzuri fmt` の破綻・ソース単位キャッシュの分裂を招く。

本チケットでは、[GUIDE D-74](GUIDE.md#d-74-ターゲット別ソース選択と条件付きコンパイル属性e31e32) の第 2 段階として、パース後・型検査前フィルタ方式の `@cfg(...)` 属性を実装する。

## 着手条件と停止条件

### 着手条件

- [E31](_completed/E31-manifest-target-sources-and-check-target.md) が完了していること（`TargetProfile`、`tsuzuri check --target`、ターゲット別 `TZDEPS` キー、非アクティブ `extern` 監査が利用可能であること）。
- GUIDE-LITE §3 の基準コマンドが通り、ベースライン通過件数および現在の `FRONTEND_FORMAT` 値を控えていること。

### 停止条件

- `@cfg` を使用しない既存プログラムの生成 LLVM IR・診断出力・フォーマット結果が 1 byte でも変わる場合。
- 構文キャッシュ `TZFRONT` をターゲットごとに別パックへ複製する必要が生じた場合（`Program` にはフィルタ前の全宣言と `@cfg` 条件を保持し、デコード後にメモリ上でフィルタする）。
- 既存のテストの期待値を書き換える必要が生じた場合。

## 現状

- `src/parser.rs` の `attributes()` は `@trusted`・`@link`・`@weak`・`@last_error`・`@count`・`@c_layout`・`@returns_retained`・`@cpu`・効果属性・`@json`・`@inline`/`@cold` 等を解析するが、ターゲット条件属性 `@cfg` は存在しない。
- 同一ファイル内に `@link(framework = "AppKit") extern class ...` と Windows 専用 `extern interface ...` や同名関数の OS 別実装を並べて書く手段がない。

## 変えてはいけない意味

1. `@cfg` 属性を持たないプログラムの構文木・型検査・所有権検査・生成 LLVM IR・`tsuzuri fmt` 出力は従来と 1 byte も変わらない。
2. 新しい予約語は追加しない（`cfg`・`os`・`arch`・`family`・`all`・`any`・`not` はすべて `@cfg(...)` 内部でのみ解釈し、通常の変数名・関数名・フィールド名として引き続き使用できる）。
3. アクティブな `@cfg` 宣言に対する純粋性（`pure def`）・所有権・効果表明（`@no_*`）・`@trusted` 権限検査は、`@cfg` なしの宣言と完全に同一に適用される。

## 仕様

### 前提とする他チケットのインターフェース

- [E31](_completed/E31-manifest-target-sources-and-check-target.md): `tsuzuri_diagnostics::target::TargetProfile`、`Project` の非アクティブ AST `extern` 監査統合、ターゲット別 `package_summary` キャッシュキー。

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
3. **複数指定と他属性との併用**:
   - 他の先頭属性（`///` ドキュメントコメント、`@trusted`、`@link`、`@c_layout`、`@cpu`、`@no_*` 等）と任意の順序で並べて記述できる。
   - 1 つの宣言に複数の `@cfg(...)` が付与された場合は、すべての条件式が真のときに限りその宣言を有効とする（暗黙の `all(...)`）。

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
  - 条件式の入れ子深さ上限は `16`、1 つの `all` / `any` の要素数上限は `64` とし、超過時は `E1017`（`cfg_predicate_limit`）とする。
- **評価規則（`CfgExpr::eval(&self, profile: TargetProfile) -> bool`）**:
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
4. **`tsuzuri audit` と `--emit tzlib`**:
   - `audit` はフィルタ後の型付き `CheckedModule` 監査に加え、フィルタ前の `Program` 内で `@cfg` が偽となった `extern` 宣言群の `@trusted` 属性と `ffi` 権限も [E31](_completed/E31-manifest-target-sources-and-check-target.md) の非アクティブ `extern` 監査経路へ合流させる。
   - `--emit tzlib` は `@cfg` を含む元ソースをそのままアーカイブへ格納する。

## 設計

1. **`CfgPredicate` の定義と符号化（`src/syntax.rs`, `src/syntax_codec.rs`）**:
   - スタック消費を抑えるため `CfgPredicate` の再帰要素は `Vec<CfgPredicate>` / `Box<CfgPredicate>` で保持し、パース時とデコード時の双方で深さ上限 `16` を強制する。
   - 各トップレベル宣言を識別できるよう、宣言ノードまたは宣言インデックス対応の `cfg_attributes` テーブル（あるいは宣言構造体の `cfg: Vec<CfgPredicate>` フィールド）を持たせ、脇テーブル（`LinkAttribute` 等）も対象宣言の除外と連動して落とせるようにする（宣言の `Span` または宣言 ID で紐づける）。
2. **`parser` と `formatter` の拡張（`src/parser.rs`, `src/formatter.rs`）**:
   - `attributes()` に `"cfg"` アームを追加し、`using` 宣言の前にも `attributes()`（`@cfg` のみ許可、他属性は既存の misplaced エラー）を受理する入口を設ける。
   - `formatter.rs` で他の先頭属性と同様に `@cfg(...)` を整形出力する。
3. **`filter_cfg` と `Project` 統合（`src/syntax.rs`, `src/driver/project.rs`）**:
   - `Program::filter_cfg(&self, profile: TargetProfile) -> Program`（`@cfg` を 1 つも持たない `Program` はクローンや走査を最小化する高速パス付き）を実装し、解析入口で適用する。

## 実装手順

1. **ベースライン確認**: 現在の `FRONTEND_FORMAT` 値と、`cargo clippy --workspace --lib --bins -- -D warnings`・`cargo nextest run --locked --test suite_frontend` の通過件数を控える。
2. **`CfgPredicate`・診断 `kind`・パーサ・`syntax_codec` の実装**: `MisplacedCfgAttribute`・`CfgAttributeSyntax`・`UnknownCfgTargetValue`・`CfgPredicateLimit` を登録し、全種類のトップレベル宣言への `@cfg` パース・不正位置/未知値拒否・`syntax_codec` 往復テストを `tests/cfg_attribute.rs` に追加して通す。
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
  - `[sources]`（[E31](_completed/E31-manifest-target-sources-and-check-target.md)）でディレクトリ分離した `MacOS/`・`Windows/` バックエンドを、ルートファイルの `@cfg(os = "...")` から呼び分けるプロジェクトに対し、`tsuzuri fmt --check`・`tsuzuri check --target aarch64-apple-darwin`・`tsuzuri check --target x86_64-pc-windows-msvc`・`tsuzuri audit` がすべて期待どおり動作すること。

## ドキュメント

- `docs/language/01-overview-and-declarations.md`（`@cfg(...)` の配置規則・条件式・評価規則）、`docs/language/07-diagnostics.md`（診断 kind `misplaced_cfg_attribute`・`cfg_attribute_syntax`・`unknown_cfg_target_value`・`cfg_predicate_limit`）、`docs/architecture/03-frontend-and-types.md`（`CfgPredicate`、`filter_cfg`、`FRONTEND_FORMAT`）を更新し、`node scripts/gen-docs.mjs` で `docs/language.md`・`docs/architecture.md` を再生成する。
- `README.md` の機能の一覧に `@cfg(...)` を足す。
- `Tsuzuri-Reference` を同期する。対象は、`docs/expressions/contracts-and-attributes.md`（「組み込み属性（全 21 種）」の一覧と数）、`docs/compiler/directives.md`（「プリプロセッサを排した理由」「ディレクティブを代替するソース上の宣言と属性」「他言語との対応比較」）、`docs/compiler/diagnostics.md`（診断 kind）である。ほかに記述が要るページ（`@link` と `extern` を説明する `docs/compiler/native-interop.md` など）がないかを、`@cfg`・診断 kind の名前・「プリプロセッサ」で全ページを検索して確かめる。

## 決定事項

- **D1（確定：[GUIDE D-74](GUIDE.md#d-74-ターゲット別ソース選択と条件付きコンパイル属性e31e32)）**: 全ターゲットの宣言を常にパースし、名前解決と型検査の入口で、`TargetProfile` に合わない宣言を除く。字句解析の前にテキストを切り落とす `#ifdef` 方式は導入しない。非アクティブな分岐の構文エラーの見落とし、`tsuzuri fmt` が整形できなくなること、ソース単位のキャッシュがターゲットごとに分かれることを避けるため。
- **D2（確定：GUIDE D-74）**: `@cfg(...)` を付けられるのは、ファイルの中のトップレベル宣言だけにする。ディレクトリとファイルの単位の分離は、[E31](_completed/E31-manifest-target-sources-and-check-target.md) の `[sources]` だけが担う。
- **D3（確定：GUIDE D-74）**: 条件に使える語は、`os`・`arch`・`family` と `all`・`any`・`not` に限る。未知のキーと未知の値は、非アクティブな分岐でも、パース時に `E0002` で拒否する。書き間違いで宣言が気づかれないまま無効になるのを防ぐため。

## 受け入れ条件

- [ ] 「仕様」1 のすべての種類のトップレベル宣言に `@cfg(...)` を付けられる。付けられない位置（`namespace`、ファイル末尾の孤立属性、式・`let` 文、フィールド、ケース、メンバー）は `E0002`（`misplaced_cfg_attribute`）で拒否する。
- [ ] 未知のキーと構文違反（`cfg_attribute_syntax`）、未知の値（`unknown_cfg_target_value`）、入れ子の深さ 16 と要素数 64 の超過（`E1017` `cfg_predicate_limit`）を、条件の真偽にかかわらず、パース時に拒否する。
- [ ] `check`・`build`・`test`・`run`・`bench`・`doc`・`api-diff`・`kg`・`lsp` が、`TargetProfile` で偽になる宣言と、その宣言に付く脇テーブルの要素（`@link` など）を、型検査の前に除く。OS 別に並べた同名の `def`・型・`using`・`extern` が、重複定義のエラー（`E1001`）にならない。
- [ ] `tsuzuri fmt` が、条件の真偽にかかわらず `@cfg(...)` と対象の宣言を整形し、2 回目の整形で出力が変わらない。
- [ ] `tsuzuri audit` が、`@cfg` で偽になった `extern` の `@trusted` と `ffi` 権限も検出する。`--emit tzlib` が、`@cfg` を含む元のソースをそのまま収録する。
- [ ] 構文キャッシュ `TZFRONT` をターゲットで分けず、`FRONTEND_FORMAT` を 1 上げている。
- [ ] `@cfg` を使わない既存プログラムの構文木・型検査・所有権検査・生成 LLVM IR・`tsuzuri fmt` の出力が 1 byte も変わらず、既存のテストの期待値を変えていない。`cfg`・`os`・`arch`・`family`・`all`・`any`・`not` を通常の識別子として使える。
- [ ] 「テスト計画」の項目をすべてテストにして、通過している（native と WASM の `-O0`／`-O3` を含む）。
- [ ] 「ドキュメント」の文書と `Tsuzuri-Reference` を更新している。`node scripts/check-pr-ready.mjs`、対象の Rust テスト、`node tests/packages.mjs` が通過している。

## 落とし穴

- 宣言を除くときは、その宣言に付く脇テーブルの要素（`links`・`weaks`・`trusted`・`extern_counts`・`last_error`・`returns_retained`・`c_layouts`・`cpu_attributes`・`codegen_attributes`・`effect_attributes`・`json_attributes`）も一緒に除く。`links` が残ると、Windows 向けのビルドが `AppKit` をリンクしようとする。
- `FRONTEND_FORMAT` を上げ忘れると、古い構文キャッシュを新しい形式として読む。
- 入れ子の深さの上限 16 は、パース時だけでなく、構文キャッシュのデコード時にも強制する。壊れたキャッシュの深い入れ子でスタックを使い切らないため。
- `formatter_changed_semantics` の検査は、フィルタの前の AST で比べる。フィルタの後で比べると、非アクティブな分岐の変化を見逃す。
- `@cfg` を 1 つも持たない `Program` は、複製と走査を最小にする高速パスを通す。全ファイルを複製すると、`@cfg` を使わないプロジェクトの検査時間が延びる。
- `using` 宣言の前に受け付ける属性は `@cfg` だけにする。ほかの属性は、既存の misplaced のエラーのままにする。
- 新規の `tests/cfg_attribute.rs` は、`tests/suite_frontend.rs` などの `suite_*.rs` に `#[path]` で登録する。登録しないと実行されないので、`cargo nextest run` の出力でテストの件数を確かめる。

## 対象外

- `namespace`、式・文、`record` のフィールド、`union` のケース、`class`・`instance`・`extern class`・`extern interface` のメンバーへの `@cfg`（`E0002` で拒否する）。
- ディレクトリとファイルの単位の分離。[E31](_completed/E31-manifest-target-sources-and-check-target.md) の `[sources]` が担う。
- `os`・`arch`・`family` のほかの条件キーと、「仕様」2 に挙げた値のほかの値。
- C/C++ 風のテキストプリプロセッサ（`#ifdef`）。
