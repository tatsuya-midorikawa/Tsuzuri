# GC75: `tsuzuri bindgen --winmd` が、使わない属性まですべて復号するので、配列の引数を持つ属性が 1 つあるだけでファイル全体が `E2002` になり、368 KB のファイルで 900 MB 以上のメモリを使う

| 項目 | 内容 |
| --- | --- |
| ID | GC75 |
| 分類 | 不具合（生成器。正しいメタデータの拒否と、過大なメモリ使用量） |
| 優先度 | P3（公開されている `Windows.Win32.winmd` は、W27 の記録では読める。起きるのは、ほかのメタデータと、わざと作ったファイルだけ） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | W27 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（正しい C# から作ったメタデータを読ませて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（壊れていないファイルを受理し、言語と出力は変えない） |
| 影響 | `tsuzuri bindgen --winmd`。一覧にない型に付いた属性でも起きる |
| 主な影響ファイル | `src/winmd.rs`（`custom_attributes_for`、`Cursor::ser_string`、`DecodedAttr`、`AttrValue`）, `src/bindgen_winmd.rs`（属性を読む関数）, `tests/bindgen_winmd.rs`, `tests/fixtures/winmd/ForeignAttributes.cs`（新規）, `tests/fixtures/winmd/ForeignAttributes.winmd`（新規） |
| 再現 | 「現状」を参照 |

## 現状

`.winmd` は C# のコンパイラーで作ります。次のシェル関数は .NET SDK だけを使います（.NET 11.0.101 で確かめました。Windows の `csc.exe` を使う方法は `tests/fixtures/winmd/README.md` にあります）。

```sh
sdk=$(dotnet --list-sdks | tail -1 | sed -E 's/^([^ ]+) \[(.*)\]$/\2\/\1/')
rt=$(dotnet --list-runtimes | grep Microsoft.NETCore.App | tail -1 | sed -E 's/^[^ ]+ ([^ ]+) \[(.*)\]$/\2\/\1/')
winmd() { dotnet exec "$sdk/Roslyn/bincore/csc.dll" -nologo -noconfig -nostdlib -unsafe -deterministic -target:library "-r:$rt/System.Private.CoreLib.dll" "-out:$1" "${@:2}"; }
```

原因の行番号は、HEAD `53d32133` のものです。

### A. 配列の引数を持つ属性が、ファイル全体を拒否させる

- 再現プログラム（`Tags.cs`）:

```text
namespace Vendor
{
    public sealed class TagsAttribute : System.Attribute { public TagsAttribute(int[] ids) { } }
}
namespace Windows.Win32.Unrelated
{
    [Vendor.Tags(new[] { 1, 2 })] public struct NOT_REQUESTED { public int x; }
}
namespace Windows.Win32.Wanted
{
    public static class Apis { public const uint WANTED = 7; }
}
```

```sh
winmd Tags.winmd Tags.cs
printf 'WANTED\n' > api.txt
tsuzuri bindgen --winmd Tags.winmd --api api.txt -o app
```

- 実際の結果: 終了コード 1 で、何も生成されません。属性の行を消すと、`Wanted.tz` が生成されます。

```text
Tags.winmd:1:1: error[E2002]: unreadable winmd metadata: unsupported custom attribute fixed argument type
```

- 期待する結果と根拠: 一覧にない型に付いた、生成器の知らない属性なので、`Wanted.tz` が生成されるはずです。`docs/language/01-overview-and-declarations.md` の「win32metadata（`.winmd`）からの生成」は「破損・切り詰められた `.winmd` は `E2002`（`winmd_unreadable`）でパニックせず報告します。」と書いています。このファイルは壊れていません。属性の引数の配列は、ECMA-335 の II.23.3 が認めています。

- 同じ原因のほかの形（どれも `E2002`）:

| `NOT_REQUESTED` の書き方 | メッセージの最後 |
| --- | --- |
| 名前付きの引数が配列（`[Vendor.Tags(Names = new[] { "a" })]`） | `unsupported custom attribute named argument type 0x1d` |
| 引数が `object`（`TagsAttribute(object value)` と `[Vendor.Tags(1)]`） | `unsupported custom attribute fixed argument type` |
| 名前付きのタプルのフィールド（`public (int width, int height) size;`）。C# のコンパイラーが `TupleElementNamesAttribute(string[])` を付ける | 同上 |

### B. 同じ文字列を指す属性の行の数だけ、文字列が複製される

- 再現プログラム: 100,000 文字の同じ文字列を渡す属性を 8,000 行書きます。C# のコンパイラーは、同じ値を blob ヒープの 1 か所にまとめます。

```sh
long=$(printf 'x%.0s' $(seq 100000))
{ echo 'namespace Vendor {'
  echo '[System.AttributeUsage(System.AttributeTargets.Struct, AllowMultiple = true)]'
  echo 'public sealed class NoteAttribute : System.Attribute { public NoteAttribute(string text) { } }'
  echo "static class Text { public const string LONG = \"$long\"; } }"
  echo 'namespace Windows.Win32.Unrelated {'
  yes '[Vendor.Note(Vendor.Text.LONG)]' | head -8000
  echo 'public struct NOT_REQUESTED { public int x; } }'
  echo 'namespace Windows.Win32.Wanted { public static class Apis { public const uint WANTED = 7; } }'; } > Note.cs
winmd Note.winmd Note.cs
```

- 実際の結果（`/usr/bin/time -l` の最大常駐メモリ）:

| 属性の行 | 文字列 | ファイル | 最大常駐メモリ |
| --- | --- | --- | --- |
| 10 | 100,000 バイト | 304 KB | 5.9 MB |
| 2,000 | 100,000 バイト | 320 KB | 235 MB |
| 8,000 | 100,000 バイト | 368 KB | 927 MB |
| 8,000 | 1,000 バイト | 55 KB | 14 MB |

生成器が読む属性 `RAIIFreeAttribute` を 8,000 行にしても、同じ 928 MB です。

- 期待する結果: 仕様はメモリの上限を約束していませんが、ファイルの大きさに比例する量で足りるはずです。

### 原因

- `Index` を作るとき、一覧を見る前に、すべての型を `classify_type` で分類します（`src/bindgen_winmd.rs` の 455 行付近）。そこで、型の属性（471 行）と構造体のフィールドの属性（691 行）を `custom_attributes_for` で読みます。
- `custom_attributes_for`（`src/winmd.rs` の 2118〜2183 行）は、名前が分かった後も、生成器が使わない属性の引数を全部復号します。`decode_attr_value`（2034 行）と `decode_named_attr_type`（2072 行）には配列と `object` の場合がなく、`Err` を返します（A）。
- `ser_string`（715 行）は、文字列を `to_owned` で複製します（B）。1 つの型の属性は 1 つの `Vec` に入るので、行の数だけ複製が同時に残ります。

- 見つけ方: ECMA-335 の属性の形と、同じ blob を共有する行を作って見つけました。モデルは使っていないので、付録はありません。

## 進め方

1. `custom_attributes_for` で、`attr_ctor_info` が返した名前空間と名前が、生成器の読む属性の表にないときは、blob を復号せずに飛ばします（A と、`Vendor.Note` の B が直ります【推定】）。
   - 表は名前空間と名前の組で書きます。名前空間だけでは足りません。`FixedBufferAttribute` と `TupleElementNamesAttribute` は、どちらも `System.Runtime.CompilerServices` にあります。
   - 表に入れるのは、`Windows.Win32.Foundation.Metadata` の `SupportedArchitecture`・`Guid`・`NativeTypedef`・`InvalidHandleValue`・`RAIIFree`・`NativeBitfield`・`FlexibleArray`・`NativeArrayInfo`・`Constant`・`Const`・`ComOutPtr`・`MemorySize`・`NullNullTerminated`・`Ansi`（どれも後ろに `Attribute` が付く）と、`System.Runtime.InteropServices.UnmanagedFunctionPointerAttribute`、`System.Runtime.CompilerServices.FixedBufferAttribute` です。`is_win32_attr`・`has_win32_attr`・`attr_is` の呼び出しがこの表にない名前を使わないことを、単体テストか `debug_assert!` で確かめます。
2. `DecodedAttr`（名前空間と名前を含む）と `AttrValue` の文字列を、`Metadata` からの借用（`&str`）にします。`ser_string` は blob の一部を返すので、複製は要りません。これで、表にある `RAIIFreeAttribute` の行も、文字列の長さによらない量になります。【推定】
3. 配列の復号を足す案は採りません。配列を取る属性を、生成器は 1 つも読みません。飛ばせば、`object` などの残りの形も同時に直ります。
4. `Tags.cs` に上の表の 3 つの形を加えたものを、`tests/fixtures/winmd/` に `ForeignAttributes.cs` として、`.winmd` と一緒に足し、`tests/bindgen_winmd.rs` で `WANTED` の生成を確かめます。

表にない属性の blob が壊れていても、`E2002` にならなくなります。出力には影響しません。

## 受け入れ条件

- [ ] `Tags.cs` と表の 3 つの形のどれでも、`bindgen` が警告なしに終了コード 0 で終わり、`Wanted.tz` に `const WANTED: i32u = 7i32u` がある。
- [ ] B の 8,000 行・100,000 バイトのファイルで、`Vendor.Note` でも `RAIIFreeAttribute` でも、最大常駐メモリが 50 MB 以下になる（手元で 1 回測る。CI の条件にはしない）。
- [ ] 表にある属性の blob が壊れたファイルは、今と同じように `E2002` になる（`tests/bindgen_winmd.rs` の `rejects_truncated_and_corrupted_input`）。
- [ ] `tests/fixtures/winmd/api.txt` からの出力が、修正の前後で 1 バイトも変わらない。
- [ ] `cargo nextest run --locked --test suite_ffi bindgen_winmd::` が通る。

## 対象外

- 一覧から届く型だけを分類する変更。上の修正で、使わない属性は読まれなくなる。
