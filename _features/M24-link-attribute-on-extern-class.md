# M24: `extern class`・`extern category` に `@link(framework = "...")`（と `@link("lib")`）を書けない

| 項目 | 内容 |
| --- | --- |
| ID | M24 |
| 優先度 | P2（[M07](_completed/M07-apple-sdk-bindgen-and-package.md) の生成物と、言語から独立したライブラリ（M07 の D8）が、framework のリンクを宣言の側で運べない。利用者は `--framework` か `[native] frameworks` を書くしかなく、git・registry のパッケージは `[native]` を書けない（M07 の現状 12）） |
| 規模 | M（parser・構文木と符号化・`link_frameworks`／`link_libraries` への登録・`tsuzuri audit` の行・文書） |
| 依存 | [M01](_completed/M01-objc-class-types.md), [M20](_completed/M20-macos-framework-link-inputs.md), [W17](_completed/W17-link-attribute-dllimport.md) |
| 後続 | M07 の生成器が `extern class` の前に `@link(framework = "<framework>")` を書く（M07 の仕様 5 の起票時の形。生成器の 1 行の変更と期待の更新） |
| 状態 | todo |
| 起票 | 2026-12-05（M07 の実装中に発見。HEAD `b8f16ee0`） |
| 承認 | 要（D-53 の属性の置き場を広げる。M20 の D6 は置き場に M01 の `extern class` を含めていたが、実装されなかった） |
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

- [ ] `@link(framework = "AppKit") extern class NSWindow : NSResponder` が `check` を通り、NSWindow を使うプログラムが `--framework` なしでリンクできる（macOS）。
- [ ] 到達しないクラスの `@link` はリンク入力を足さない。macOS 以外の native で到達すれば `E2000` `link_framework_target`、WebAssembly では `link_attribute_wasm`（M20 と同じ）。
- [ ] M07 の生成器がクラスの前に `@link` を書き、`// link:` の注記の行をやめる（`tests/bindgen_objc.rs`・`tests/fixtures/bindgen_objc/Fixture.tz.expected` の期待を手で直す）。
- [ ] `docs/language.md` と Tsuzuri-Reference を同じ PR で更新する。

## 対象外

- `extern protocol` の `@link`（プロトコルは symbol を参照しない）。
