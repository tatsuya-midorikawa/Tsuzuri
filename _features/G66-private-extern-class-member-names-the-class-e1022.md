# G66: `private extern class` のメンバーの型がそのクラスを書くと、合成した送信の関数の `E1022` になる

| 項目 | 内容 |
| --- | --- |
| ID | G66 |
| 優先度 | P3（`private extern class` のメンバーが `Self` かそのクラスを結果か引数に書くと、利用者の関数がなくても `check` が通らない。回避策はクラスを公開にすること） |
| 規模 | S（メンバーの送信のために合成する関数の可視性を、クラスの可視性に合わせる） |
| 依存 | [M01](_completed/M01-objc-class-types.md), [M02](_completed/M02-objc-typed-message-send.md) |
| 後続 | – |
| 状態 | todo |
| 起票 | 2026-12-06（[G63](_completed/G63-plain-extern-class-protocol-conformance-unchecked.md) の実装中に発見。HEAD `e143fba5`） |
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

- [ ] 上の例が `check` を通る。非公開のクラスを別モジュールから名前で使うと、今のとおり可視性の誤りになる。
- [ ] 公開のクラスの生成 IR が変わらない。
