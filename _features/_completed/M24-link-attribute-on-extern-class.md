# M24: `extern class`・`extern category` に `@link(framework = "...")`（と `@link("lib")`）を書けない

| 項目 | 内容 |
| --- | --- |
| ID | M24 |
| 優先度 | P2（[M07](M07-apple-sdk-bindgen-and-package.md) の生成物と、言語から独立したライブラリ（M07 の D8）が、framework のリンクを宣言の側で運べない。利用者は `--framework` か `[native] frameworks` を書くしかなく、git・registry のパッケージは `[native]` を書けない（M07 の現状 12）） |
| 規模 | M（parser・構文木と符号化・`link_frameworks`／`link_libraries` への登録・`tsuzuri audit` の行・文書） |
| 依存 | [M01](M01-objc-class-types.md), [M20](M20-macos-framework-link-inputs.md), [W17](W17-link-attribute-dllimport.md) |
| 後続 | M07 の生成器が `extern class` の前に `@link(framework = "<framework>")` を書く（M07 の仕様 5 の起票時の形。生成器の 1 行の変更と期待の更新） |
| 状態 | done（2026-12-05。末尾の「実装と検証（2026-12-05）」。仕様（案）との食い違いは D1〜D4（委任で決定）で仕様を改めた） |
| 起票 | 2026-12-05（M07 の実装中に発見。HEAD `b8f16ee0`） |
| 承認 | 委任で決定（2026-12-05。D-53 の属性の置き場を `extern class` に広げる。M20 の D6 は置き場に M01 の `extern class` を含めていたが、実装されなかった） |
| 主な影響ファイル | `src/parser.rs`（`objc_declaration_attributes`）、`src/syntax.rs`・`src/syntax_codec.rs`（`FRONTEND_FORMAT`）、`src/check.rs`・`src/check/ffi_objc_com.rs`（`link_frameworks` の symbol `OBJC_CLASS_$_<実行時名>`）、`src/audit.rs`、`src/bindgen_objc.rs`、`tests/link_attribute.rs`、`tests/bindgen_objc.rs`、`docs/language.md`、Tsuzuri-Reference の `compiler/objective-c.md`・`compiler/native-interop.md` |

## 現状

- M20 の仕様（`_features/_completed/M20-macos-framework-link-inputs.md` の 230 行・D6）は、`@link(framework = "...")` の置き場を「W17 の規則と M01 の `extern class`（symbol は `OBJC_CLASS_$_<実行時名>`）、M06 のデータシンボル。M01・M06 が後なら、その置き場は M01・M06 が足す」と決めていた。M01・M20 とも完了したが、`extern class` の置き場はどちらも足していない。
- HEAD の `src/parser.rs` の `objc_declaration_attributes` は、`extern class`・`extern category` の前の `@link` を `E0002` `misplaced_link_attribute` で拒む。

```text
$ cat Main.tz
@link(framework = "AppKit")
extern class NSResponder : ObjC.Object

def main :: unit -> i32 = \() -> 0
$ tsuzuri check .
Main.tz:1:1: error[E0002]: '@link' applies to an extern function declaration with a link name; remove it or declare the function with extern "symbol"
```

- このため M07 の生成器は、クラスの前に `@link` を書かず、クラスのあるファイルの先頭に `// link: extern class takes no @link; build with --framework AppKit or [native] frameworks = ["AppKit"]` の行を出している（M07 の「実装と検証」）。

## 仕様（案）

- `extern class`（本体の有無を問わない）の前に `@link(framework = "NAME")`・`@link("NAME")` を 1 つ書ける。symbol は `OBJC_CLASS_$_<実行時名>` で、そのクラスの参照が最終の IR に到達したときだけ M20・W17 と同じくリンク入力を足す。`extern class export` には書けない（`E0002`）。
- `extern category` はクラスの symbol を持たないので、書けない（今の `E0002` のまま）か、カテゴリーのメンバーの送信が到達したときにクラスと同じ規則で足すかを D1 で決める。
- `tsuzuri audit` の `extern` の行（クラスごと）に `link framework NAME`（JSON の `"framework"`）を出す。
- 宣言だけのプログラムの IR・object・header・診断・既定の `.wasm` は変えない。

## 受け入れ条件

- [x] `@link(framework = "AppKit") extern class NSWindow : NSResponder` が `check` を通り、NSWindow を使うプログラムが `--framework` なしでリンクできる（macOS）。
- [x] 到達しないクラスの `@link` はリンク入力を足さない。~~macOS 以外の native で到達すれば `E2000` `link_framework_target`、WebAssembly では `link_attribute_wasm`（M20 と同じ）。~~ D2 で改めた: 到達したクラスは Objective-C の使用なので、macOS 以外の native では `E1008` `abi_apple_only`、WebAssembly では `E1008` `abi_native_only`（M01）が先に出る。
- [x] M07 の生成器がクラスの前に `@link` を書き、`// link:` の注記の行をやめる（`tests/bindgen_objc.rs`・`tests/fixtures/bindgen_objc/Fixture.tz.expected` の期待を手で直す）。`extern category` を出すファイルだけは、D1 により注記の行を残す。
- [x] `docs/language.md` と Tsuzuri-Reference を同じ PR で更新する。

## 対象外

- `extern protocol` の `@link`（プロトコルは symbol を参照しない）。

## 決定事項

- **D1（委任で決定（2026-12-05））`extern category` の `@link`**: 決定: 書けない（`E0002` `misplaced_link_attribute` のまま）。生成器は、`extern category` の本体を出すファイルにだけ、先頭に `// link: extern category takes no @link; when the program reaches no extern class of X, build with --framework X or [native] frameworks = ["X"]` の行を出す。採らない案: カテゴリーのメンバーの送信が到達したときに足す。理由: カテゴリーのメンバーの送信はセレクターだけを持つ `objc_msgSend` で、IR にカテゴリーに固有の symbol がない。拡張するクラスの `OBJC_CLASS_$_` を鍵にすると、クラス物体を読むだけで足し（カテゴリーを使わなくても）、インスタンスメソッドだけを送るプログラムでは足さない。到達を symbol で決める W17・M20 の仕組みに乗らず、別の到達の記録を足すのはこのチケットの範囲を超える。
- **D2（委任で決定（2026-12-05））macOS 以外のターゲットの診断**: 決定: 到達したクラスの `@link` に `link_framework_target`・`link_attribute_wasm` を出さず、M01 の `abi_apple_only`・`abi_native_only` のままにする。理由: `OBJC_CLASS_$_` が IR に現れるのは、クラスメソッドの送信・`ObjC.downcast`・`extern class export` の基底の読み出しで、どれも `validate_objc_target` が数える Objective-C の使用である。その検査はリンクの前に出る。受け入れ条件の 2 つ目を改めた。
- **D3（委任で決定（2026-12-05））置き場と符号化**: 決定: parser は `extern class` の前の `@link` を、関数と同じ `Program.links` に、クラスの名前を `target` にして入れる。構文木の形と `syntax_codec` は変えず、`FRONTEND_FORMAT` も上げない（フロントエンドのキャッシュの鍵はコンパイラのファイルの同一性を含む）。検査器は名前と位置で照合し、名前の検査（`link_name_error`。W17・M20 と共通）の後に `ObjcClassInfo::{library, framework}` に持ち、`OBJC_CLASS_$_<実行時名>` を `link_libraries`・`link_frameworks` に登録する。`@weak` と併せて書ける（関数と同じ）。
- **D4（委任で決定（2026-12-05））引用符の名前**: 決定: `RuntimeSymbols` が `@"name"` の名前も集める。理由: IR はクラス物体を `@"OBJC_CLASS_$_NSWindow"` と引用符で書き、HEAD の走査は引用符の名前を読まなかったので、`OBJC_CLASS_$_` を鍵にした登録が見つからなかった。引用符の名前は LLVM が `"` を `\22` と書くので、次の `"` までである。emitter とドライバーが保つ集合は同じ関数で作られ、debug ビルドは全文の読み直しとの一致を検査する。
- `E0002` `misplaced_link_attribute` の文: 置き場の誤りの文に「or to an extern class」を足し、`extern class export`・`extern category`・`extern protocol` の前では、その宣言がリンクする symbol を持たない旨を書く。

## 実装と検証（2026-12-05）

### 実装した範囲

- `src/parser.rs`: `export` でない `extern class` の前の `@link` を `Program.links` に入れる。`extern class export`・`extern category`・`extern protocol` の前は `E0002`（文を改めた）。
- `src/check.rs`・`src/check/ffi_objc_com.rs`・`src/objc.rs`: `link_name_error`（W17・M20 の名前の検査を 1 つにした）、`ObjcClassInfo::{library, framework}`、`resolve_objc_classes` の後に `OBJC_CLASS_$_<実行時名>` を登録。
- `src/runtime_cache.rs`: `RuntimeSymbols::extend` が `@"name"` を読む（D4）。
- `src/capabilities.rs`: `tsuzuri audit` のクラスの行に `link <名前>`・`link framework <名前>`（JSON の `"link"`・`"framework"`）。
- `src/bindgen_objc.rs`: クラスの前（`@weak` の後）に `@link` を書き、`// link:` の行は `extern category` の本体を出すファイルだけにする（D1）。

### 実行したコマンドと結果

- `cargo nextest run --locked --test suite_ffi link_attribute:: bindgen_objc::`: 50 件すべて成功（`link_attribute` に 3 件を足した: 宣言と診断、到達したクラスだけの framework と macOS 以外の診断、監査の行。`bindgen_objc` は 3 件の期待を手で直した）。
- `cargo test --locked --lib runtime_symbols_ignore`: 成功（引用符の名前と文字列定数の中の `@` の区別を足した）。
- `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo nextest run --locked --workspace`（4,129 件）: 成功。
- `node tests/macos_link_inputs.mjs`・`objc_classes.mjs`・`objc_send.mjs`・`objc_export_classes.mjs`・`weak_import.mjs`・`bindgen.mjs`（dev のバイナリ）: 成功。
- 宣言だけのプログラムと `@link` を書かないプログラムが変わらないこと: `origin/main`（`5b98b898`）から作った基準のコンパイラと、`examples/*`・`tests/fixtures/*` の 184 プロジェクトの `check --json`、そのうちビルドできる 182 プロジェクトの `build --emit llvm` がバイト単位で一致した（D4 の走査の変更が、ランタイムの断片の選択を変えないことも含む）。
- `node scripts/gen-docs.mjs --check`・`node scripts/check-cli-docs.mjs`: 成功。Tsuzuri-Reference の変更した 3 ページは `node scripts/check-docs.mjs` で成功（例 24）。
- `node tests/bindgen_objc.mjs target/debug/tsuzuri`（macOS、Apple clang 21、SDK macosx27.2）: 成功。窓のプログラムは `Tsuzuri.toml` に `[native]` を書かず、`--framework` もなしでビルドし、headless で終了コード 0、プロセスは残らない。`AppKit.tz` は `@link(framework = "AppKit")\nextern class main NSWindow : NSResponder` を含む。

### レビュー（PR #223）で直した点

- 1 回目（Copilot、2 件。すべて採用）: 文書が「生成した宣言を使うプログラムは framework の指定が要らない」と書いていたのを、クラス物体か C の symbol に到達するときに限ると改めた（インスタンスメソッドの送信と `ObjC.literal` はクラス物体を読まない）。`resolve_objc_classes` がクラスごとにモジュールの `@link` を先頭から探していた（生成器はクラスごとに 1 つ書くので、N 個のクラスで N(N+1)/2 回の比較）のを、モジュールごとに名前の位置で引く表を 1 回作る形にした。

### 更新した文書

- `docs/language/01-overview-and-declarations.md` と、それを連結した `docs/language.md`（`@link` の置き場、生成器のリンクの行、Objective-C のリンクの注記）。`docs/architecture.md`・`docs/architecture/02-build-cache-and-platform.md`（`RuntimeSymbols` の引用符の名前）。`_features/GUIDE.md`（新しい構文の表の `@link` の行）、`_features/README.md`（M24 の行）、M07 の D16（M24 が解消した旨）。
- Tsuzuri-Reference: `compiler/objective-c.md`・`compiler/native-interop.md`・`expressions/contracts-and-attributes.md`。

### 変更したファイル

`src/parser.rs`、`src/check.rs`、`src/check/ffi_objc_com.rs`、`src/objc.rs`、`src/runtime_cache.rs`、`src/capabilities.rs`、`src/bindgen_objc.rs`、`tests/link_attribute.rs`、`tests/bindgen_objc.rs`、`tests/bindgen_objc.mjs`、`tests/fixtures/bindgen_objc/Fixture.tz.expected`、上の文書。

