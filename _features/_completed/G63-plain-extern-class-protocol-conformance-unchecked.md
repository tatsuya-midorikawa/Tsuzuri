# G63: 通常の `extern class` に `with P` を書いても、プロトコルの必須メンバーの適合を検査しない

| 項目 | 内容 |
| --- | --- |
| ID | G63 |
| 優先度 | P3（`extern class export` は検査される。通常のクラスでは宣言の誤りが検査されず、`ObjC.upcast` でプロトコルの型に変えた値に、宣言のない必須メンバーを送れる） |
| 規模 | S（`src/check/ffi_objc_com.rs` の適合の検査を通常のクラスにも当てる。文書の記述どおりにする） |
| 依存 | [M03](_completed/M03-objc-classes-defined-in-tsuzuri.md) |
| 後続 | – |
| 状態 | done（2026-12-06。適合の検査を関数に分け、通常の `extern class` にも当てた。末尾の「実装と検証（2026-12-06）」） |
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

- [x] 通常の `extern class` の `with P` が、文書どおり必須メンバーの欠落と型の不一致を報告する。
- [x] `node tests/objc_export_classes.mjs`（macOS）と `tests/bindgen_objc.rs` が通る。

## 実装と検証（2026-12-06）

- `src/check/ffi_objc_com.rs`: `validate_objc_exports` の中にあった適合の検査を `check_objc_protocol_conformance` に分けた。`with` に書いたプロトコルとその基底プロトコルの `optional` でない各メンバーを、クラスの連鎖（`ObjcClasses::chain`）から同じセレクター・同じ種類（インスタンスメソッドかクラスメソッドか）で探し、無ければ `E1008` `objc_protocol_member_missing`、型が違えば `E1003` `objc_protocol_member_mismatch` を出す。`export` に固有の `@returns_retained`・`@returns_not_retained` の拒否（`objc_export_family_unsupported`）は引数 `export` が真のときだけ行う。`extern class export` の診断の種類・文・順序は変えていない。
- 通常の `extern class` は、新しい `validate_objc_conformance` が `src/check.rs` の `validate_objc_exports` の直後に検査する（`with` のないクラスと `export` のクラスは飛ばす）。欠落の文は、実装を結ばない通常のクラスに合わせて「neither it nor a superclass declares required selector」にした。
- 変更の範囲: 今まで `check` を通っていた、必須メンバーを宣言しない（または型の違う）通常の `extern class` の `with P` が、`E1008`・`E1003` になる。リポジトリの中の `with P` を書く通常のクラスは `tests/bindgen_objc.rs` と `tests/fixtures/bindgen_objc/` の生成物だけで、どちらも新しい検査を通る（生成器は本体を出すクラスに必須メンバーを混ぜる。M07）。
- テスト: `tests/objc_export_classes.rs` の `plain_extern_classes_check_protocol_conformance`（このチケットの 2 つのクラス、基底プロトコルのメンバーの欠落、スーパークラスの型の違うメンバー、インスタンスメソッドでは満たせないクラスメソッド、`extern category` のメンバーでは満たせないこと（カテゴリーは別の名前空間で、`export` の検査も数えていなかった）、受理する場合（クラス自身・スーパークラス・基底プロトコル・`Self` を返すクラスメソッド・`optional` の省略））。このテストは検査の呼び出しを外すと失敗することを確かめた。
- レビューで直したこと（委任で決定）:
  - 型の比較（`conforming_member`）: 例外の境界の `Result<R, ObjC.Exception>`（M05）は呼び出しの下げ方だけを変えるので、結果は境界を外して比べる（API 一覧の `catch` を付けたメンバーが、プロトコルの `unit` のメンバーを満たす）。また Clang のオーバーライドと同じく、プロトコルの結果 `Maybe<T>` に対する `T` と、プロトコルの引数 `T` に対する `Maybe<T>` を受理する。SDK の `objc/NSObject.h` の `NSObject` プロトコルは nullability を書かず（`description :: unit -> Maybe<NSString>`）、`NSArray`・`NSString`・`NSData` などは `description` を nonnull で宣言し直すので、これを拒否すると生成した宣言が通らない。メンバーの型に書ける `Maybe` は物体・クラス・セレクター・Block のものだけ（スカラーの `Maybe` は `E1008`）で、どちらも 1 つのポインターで渡るので、表現は変わらない。`extern class export` にも同じ比較を使う。
  - `resolve_objc_member_types` は `Self` を、メンバーのモジュールから名前で引かず、解決の後にクラスの型へ置き換える。別モジュールのプロトコルの `unit -> Self` に対し、非公開のクラスの `unit -> i64` が可視性の誤りで比較を飛ばし、不一致を見逃していた（`extern class export` にもあった誤り。手元の main の binary では `E1003` が出ず、このブランチでは出る）。
  - `tsuzuri bindgen --objc` の生成器（`src/bindgen_objc.rs` の `body_members`）は、採用したプロトコルの基底プロトコルのうち、一覧に `@protocol` で書いた（本体を出す）ものの required のメンバーも、クラスの本体に混ぜる。本体を出さない基底プロトコルはメンバーを宣言しないので要らない。名前を決める `Namer` は、名前が一覧に依らないように、すべての基底プロトコルを数える。実 SDK の `node tests/bindgen_objc.mjs` の出力は変わらない（AppKit.tz 1,414 行、Foundation.tz 547 行）。一覧の `-[C sel]`（`catch` を含む）も、一覧のすべての `@protocol` の行を先に読んだ集合で本体のメンバーを探すので、基底プロトコルから混ぜたメンバーを行の順序によらず指せる（レビュー 2）。
  - 見つけた別の不具合: `private extern class` のメンバーの型がそのクラスを書くと、合成した送信の関数の `E1022` になる。[G66](../G66-private-extern-class-member-names-the-class-e1022.md) に起票した。
- 文書: `docs/language.md`（と `docs/language/01-overview-and-declarations.md`）の記述に、探す範囲（スーパークラス。`extern category` は数えない）と基底プロトコル、型の比較（例外の境界と nullability）を書き足し、bindgen の一覧の説明に基底プロトコルのメンバーを足した（`docs/architecture.md` の `Namer` の説明も）。Tsuzuri-Reference の `docs/compiler/objective-c.md` に検査と診断を書いた。
