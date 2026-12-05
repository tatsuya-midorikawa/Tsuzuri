# G63: 通常の `extern class` に `with P` を書いても、プロトコルの必須メンバーの適合を検査しない

| 項目 | 内容 |
| --- | --- |
| ID | G63 |
| 優先度 | P3（`extern class export` は検査される。通常のクラスでは宣言の誤りが検査されず、`ObjC.upcast` でプロトコルの型に変えた値に、宣言のない必須メンバーを送れる） |
| 規模 | S（`src/check/ffi_objc_com.rs` の適合の検査を通常のクラスにも当てる。文書の記述どおりにする） |
| 依存 | [M03](_completed/M03-objc-classes-defined-in-tsuzuri.md) |
| 後続 | – |
| 状態 | todo |
| 起票 | 2026-12-05（M07 の実装中に発見。HEAD `b8f16ee0`） |
| 承認 | 不要（文書が述べる検査を実装に合わせる。ただし、今まで通っていた宣言が `E1008` になりうるので、変更の範囲を PR に記す） |
| 主な影響ファイル | `src/check/ffi_objc_com.rs`、`tests/objc_export_classes.rs`、`docs/language.md`（記述が正しければ変更なし） |

## 現状

- `docs/language.md`（「Objective-C のクラス定義とプロトコル（M03 Phase 1・Phase 2）」）は「`with P` を宣言したクラス（通常の `extern class` を含む）は必須メンバーのシグネチャ整合検査（欠落 `E1008` `objc_protocol_member_missing`、不一致 `E1003` `objc_protocol_member_mismatch`）を受け」と書く。
- HEAD の `src/check/ffi_objc_com.rs` の検査（2510 行付近）は `extern class export` の検査の中にだけあり、通常の `extern class` では、必須メンバーが無くても型が違っても `check` が通る。

```text
$ cat Main.tz
extern protocol Q {
    "q" q :: unit -> i64
}
extern class NSObject : ObjC.Object
extern class Thing : NSObject with Q
extern class Thing2 : NSObject with Q {
    "q" q :: unit -> i32
}
def f :: ref Thing -> unit = \t ->
    let _ = Q.q (ObjC.upcast t)
    ()
def main :: unit -> i32 = \() -> 0
$ tsuzuri check .
$ echo $?
0
```

## 進め方

1. 適合の検査（基底のプロトコルを含む必須メンバーを、クラスの連鎖から探す）を通常の `extern class` にも当てる。`export` に固有の検査（`@returns_retained` の拒否など）は分ける。
2. 上の 2 つのクラスがそれぞれ `E1008` `objc_protocol_member_missing`・`E1003` `objc_protocol_member_mismatch` になることを `tests/objc_export_classes.rs`（または通常のクラスの検査のファイル）で確かめる。
3. [M07](_completed/M07-apple-sdk-bindgen-and-package.md) の生成器は、本体を出すクラスに採用したプロトコルの必須メンバーを混ぜてから `with P` を書くので、生成物が新しい検査を通ることを `tests/bindgen_objc.rs` の `generated_modules_type_check` で確かめる（本体のないクラスには `with` を書かない）。

## 受け入れ条件

- [ ] 通常の `extern class` の `with P` が、文書どおり必須メンバーの欠落と型の不一致を報告する。
- [ ] `node tests/objc_export_classes.mjs`（macOS）と `tests/bindgen_objc.rs` が通る。
