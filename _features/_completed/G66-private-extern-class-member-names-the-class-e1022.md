# G66: `private extern class` のメンバーの型がそのクラスを書くと、合成した送信の関数の `E1022` になる

| 項目 | 内容 |
| --- | --- |
| ID | G66 |
| 優先度 | P3（`private extern class` のメンバーが `Self` かそのクラスを結果か引数に書くと、利用者の関数がなくても `check` が通らない。回避策はクラスを公開にすること） |
| 規模 | S（メンバーの送信のために合成する関数の可視性を、クラスの可視性に合わせる） |
| 依存 | [M01](M01-objc-class-types.md), [M02](M02-objc-typed-message-send.md) |
| 後続 | – |
| 状態 | done（2026-12-07） |
| 起票 | 2026-12-06（[G63](G63-plain-extern-class-protocol-conformance-unchecked.md) の実装中に発見。HEAD `e143fba5`） |
| 承認 | 不要（今は拒否しているプログラムを受理する修正。既定の出力は変えない） |
| 主な影響ファイル | `src/check/ffi_objc_com.rs`（送信の関数の合成）、`tests/objc_classes.rs` |

## 現状

- メンバーの送信は、関数 `Main.$objc$Main$C$value` を合成して型を検査する。この関数は公開として扱われるので、`private extern class` のメンバーの型がそのクラスを書くと、公開の関数から非公開の型が漏れるという `E1022` になる。利用者はこの関数を書いておらず、直す手段がない。

```text
$ cat Main.tz
private extern class C : ObjC.Object {
    "value" value :: unit -> Self
}
def main :: unit -> i32 = \() -> 0
$ tsuzuri check .
Main.tz:2:13: error[E1022]: private type 'B::Main.C' leaks from public function 'Main.$objc$Main$C$value'; make the function private or expose a public type
```

- `extern class export` でも同じ（`private extern class export C : NSObject { "value" value :: unit -> Self = imp }`）。

## 進め方

1. 合成する送信の関数（`$objc$...`）の可視性を、メンバーを宣言したクラス（とカテゴリー）の可視性にする。公開のクラスの出力は変えない。
2. 上の例と、別モジュールのプロトコルの `Self` を非公開のクラスが満たす例（G63 のテストの残り）を `tests/objc_classes.rs`（または `tests/objc_export_classes.rs`）で確かめる。

## 受け入れ条件

- [x] 上の例が `check` を通る。非公開のクラスを別モジュールから名前で使うと、今のとおり可視性の誤りになる。
- [x] 公開のクラスの生成 IR が変わらない。

## 実装と検証（2026-12-07）

- `src/check/ffi_objc_com.rs`: `declare_objc_sends` が合成するメッセージ送信補助関数（`$objc$...`・`$objc_super$...`）の可視性を、公開クラス・公開カテゴリー（かつ対象クラスも公開）・公開プロトコルの場合にのみ `Visibility::Public` とし、クラス・カテゴリー・対象クラス・プロトコルのいずれかが `private` である場合は `Visibility::Private` に設定した。また非公開クラスが他モジュールの基底クラスから継承したメソッドを呼ぶ際にも `Self`／レシーバの非公開型解決および ARC メソッドファミリ判定が通るよう、非公開側の宣言モジュールで型解決するよう調整した（公開クラス・公開カテゴリー・公開プロトコルの AST および生成 IR は無変更）。
- `tests/objc_classes.rs`: `private_extern_classes_categories_and_protocols_keep_synthesized_sends_private` を追加し、`private extern class`、`private extern class export`、`private extern category`、`private extern class` 上のカテゴリー、`private extern protocol`、他モジュールの `Self` 返却プロトコルへの適合・継承メソッド呼び出し、他モジュールからの可視性拒否（`E1022`）、公開クラスからの非公開型漏洩検出（`E1022`）、および公開クラスの `apple_ir` 不変性を検証。
- `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins --test suite_ffi -- -D warnings`、`cargo nextest run --locked --test suite_ffi` が全件通過。

