# GD37: C の構造体の名前が `Maybe`（`--winmd` では `Result`・`ZString`・`ExternAddr` も）だと、`tsuzuri bindgen` の生成したモジュールの中で標準の型が隠れ、`check` が失敗するか、文字列の引数が別の型になる

| 項目 | 内容 |
| --- | --- |
| ID | GD37 |
| 分類 | 不具合（生成器。予約する型名の抜け） |
| 優先度 | P3（この 4 つの名前の構造体がある入力だけで起きる。`--winmd` の `ZString` のときは、エラーなしで引数の型が変わる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | E11・W27・M07 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（403 個の名前と 10 種類の使い方の組を生成して `check` にかけて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（予約された型名に `_` を付けるという文書の規則の対象を足すだけ） |
| 影響 | `tsuzuri bindgen HEADER` と `tsuzuri bindgen --winmd`。`--objc` も同じ関数で名前を付けるが、確かめていない |
| 主な影響ファイル | `src/bindgen.rs`（`type_name`）, `src/bindgen_winmd.rs`（`ModuleNames::alloc_type`）, `src/bindgen_objc.rs`（`type_name` の呼び出し）, `tests/bindgen.rs`, `tests/bindgen_winmd.rs`, `tests/fixtures/winmd/StdNames.cs`（新規）, `tests/fixtures/winmd/StdNames.winmd`（新規）, `docs/language/01-overview-and-declarations.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`names.h`）:

```text
struct ZString { int x; };
struct Maybe { int x; };
int show(const struct ZString *z, const struct Maybe *m);
```

```sh
mkdir app && echo 'IO.print "ok"' > app/Main.tz
tsuzuri bindgen names.h -o app/Names.tz
tsuzuri check app
```

- 実際の結果: `bindgen` は警告を出さずに終わり、`check` は失敗します。

```text
app/Names.tz:9:27: error[E1004]: type 'Maybe' takes no type arguments, found 1; remove the arguments after it
  9 | extern "show" def show :: Maybe<ref ZString> -> Maybe<ref Maybe> -> i32
    |                           ^
```

- 期待する結果と根拠: `record Maybe_` が生成され、`check` を通るはずです。`docs/language/01-overview-and-declarations.md` の「C ヘッダーからの生成」は「予約された型名（`Vec`、組み込みクラス名など）には末尾に `_` を付けます。」と書き、「win32metadata（`.winmd`）からの生成」は、命名規則を C ヘッダーの生成と同じにしています。

- 原因（行番号は HEAD `53d32133` のもの）: `src/bindgen.rs` の `type_name`（1927〜1933 行）は、キーワードと `crate::check::reserved_type_name` の名前だけに `_` を付けます。`Maybe`・`Result`・`ZString`・`ExternAddr` は標準ライブラリの型で、利用者が同じ名前の型を宣言できるので、そこには入っていません。しかし生成器は、標準の型をモジュール名なしで書きます。C ヘッダーの生成が書くのは `Maybe` だけ（2064 行）、`--winmd` が書くのは 4 つ全部、`--objc` が書くのは `Maybe`・`Result`・`ExternAddr` です（`src/bindgen_objc.rs` の 1494・3567・4002 行）。同じモジュールに同じ名前の `record` があると、そちらに解決されます。

- 同じ原因のほかの形（`--winmd`。型と、それを使う宣言が同じ名前空間にあるとき）: 次の `StdNames.cs` を、リポジトリの `tests/fixtures/winmd/` にある `Fixture.cs` と一緒にコンパイルして確かめました。

```text
namespace Windows.Win32.Names.A
{
    using global::System.Runtime.InteropServices; using Windows.Win32.Foundation; using Windows.Win32.Foundation.Metadata;
    public struct Maybe { public int x; }
    public static class Apis { [DllImport("USER32.dll")] public static extern int Show([In][Const][Optional] PWSTR text, Maybe value); }
}
namespace Windows.Win32.Names.B
{
    using global::System.Runtime.InteropServices; using Windows.Win32.Foundation; using Windows.Win32.Foundation.Metadata;
    public struct Result { public int x; }
    [Windows.Win32.Foundation.Metadata.Guid(0x11111112, 0x2222, 0x3333, 0x44, 0x44, 0x55, 0x55, 0x55, 0x55, 0x55, 0x55)]
    public unsafe interface INamed : Windows.Win32.System.Com.IUnknown { HRESULT GetName([Out] PWSTR* name); }
}
namespace Windows.Win32.Names.C
{
    using Windows.Win32.Foundation;
    public struct ExternAddr { public int x; }
    public struct NMHDR { public HWND hwndFrom; public ulong idFrom; public uint code; }
}
namespace Windows.Win32.Names.D
{
    using global::System.Runtime.InteropServices; using Windows.Win32.Foundation; using Windows.Win32.Foundation.Metadata;
    public struct ZString { public int x; }
    public static class Apis { [DllImport("USER32.dll")] public static extern int Show([In][Const] PWSTR text, ZString value); }
}
namespace Windows.Win32.Names.E
{
    using global::System.Runtime.InteropServices; using Windows.Win32.Foundation.Metadata;
    [NativeTypedef][InvalidHandleValue(0)] public struct Maybe { public nint Value; }
    public static class Apis { [DllImport("USER32.dll")] public static extern int Use([Optional] Maybe value); }
}
```

`.winmd` は C# のコンパイラーで作ります。次のコマンドは .NET SDK だけを使い、リポジトリのルートで実行します（.NET 11.0.101 で確かめました）。`A` を `B`〜`E` に変えると、残りの形になります。

```sh
fixtures=tests/fixtures/winmd
sdk=$(dotnet --list-sdks | tail -1 | sed -E 's/^([^ ]+) \[(.*)\]$/\2\/\1/')
rt=$(dotnet --list-runtimes | grep Microsoft.NETCore.App | tail -1 | sed -E 's/^[^ ]+ ([^ ]+) \[(.*)\]$/\2\/\1/')
dotnet exec "$sdk/Roslyn/bincore/csc.dll" -nologo -noconfig -nostdlib -unsafe -deterministic -target:library "-r:$rt/System.Private.CoreLib.dll" -out:StdNames.winmd $fixtures/Fixture.cs StdNames.cs
echo 'Windows.Win32.Names.A.*' > api.txt
tsuzuri bindgen --winmd StdNames.winmd --api api.txt -o out
echo 'IO.print "ok"' > out/Main.tz
tsuzuri check out --target x86_64-pc-windows-msvc
```

| 名前空間 | 型の名前 | 生成された宣言 | `check` の結果 |
| --- | --- | --- | --- |
| `A` | `Maybe` | `extern "Show" def show :: Maybe<ref ZString> -> Maybe -> i32` | `E1004` `type 'Maybe' takes no type arguments, found 1` |
| `B` | `Result` | COM のメソッド `get_name :: unit -> Result<ZString, i32>` | `E1004` `type 'Result' takes no type arguments, found 2` |
| `C` | `ExternAddr` | `extern view def read_nmhdr :: ExternAddr -> NMHDR` | `E1008` |
| `D` | `ZString` | `extern "Show" def show :: ref ZString -> ZString -> i32`（1 つ目は `PCWSTR`） | 終了コード 0。文字列の引数の型が、構造体 `ZString` への参照になる |
| `E` | `Maybe`（ハンドル） | `extern "Use" def use :: Maybe<Maybe> -> i32` | `E1004` `type 'Maybe' takes no type arguments, found 1` |

C ヘッダーでは、`Result`・`ZString`・`ExternAddr` という構造体は今も正しく `check` を通ります。上の `names.h` で失敗するのも `Maybe` だけです。

- 見つけ方: 名前と使い方の組を列挙して見つけました。モデルは使っていないので、付録はありません。

## 進め方

1. `src/bindgen.rs` の `type_name` に、呼び出す生成器がモジュール名なしで書く標準の型の一覧を渡す引数を足し、一覧にある名前にも `_` を付けます。一覧は生成器ごとの定数にします。C ヘッダーは `Maybe`、`--winmd` は `Maybe`・`Result`・`ZString`・`ExternAddr`、`--objc` は `Maybe`・`Result`・`ExternAddr` です。「生成器が新しい標準の型を修飾なしで書くときは、ここに足す」とコメントに書きます。【推定】
   3 つの生成器で 4 つの名前を一律に予約する案は採りません。C ヘッダーの `struct Result` は今 `record Result` として正しく使えるので、生成し直した利用者のコードが壊れます。
2. `reserved_type_name` には足しません。利用者が自分のコードで `Maybe` という型を宣言できなくなります。
3. `tests/bindgen.rs` に `names.h` の生成と型検査を足します。`StdNames.cs` と `.winmd` を `tests/fixtures/winmd/` に足し、`tests/bindgen_winmd.rs` で上の表の 5 つの形を、名前空間ごとに確かめます。
4. 「C ヘッダーからの生成」の「予約された型名（`Vec`、組み込みクラス名など）」に `Maybe` を足し、「win32metadata（`.winmd`）からの生成」に残りの 3 つを書き、`node scripts/gen-docs.mjs` を実行します。

## 受け入れ条件

- [ ] `names.h` から `record ZString`・`record Maybe_` と `extern "show" def show :: Maybe<ref ZString> -> Maybe<ref Maybe_> -> i32` が生成され、`tsuzuri check app` が終了コード 0 で終わる。
- [ ] 上の表の 5 つの形で、型の名前に `_` が付き、`check --target x86_64-pc-windows-msvc` が通る。`D` の `PCWSTR` の引数は、標準の `ZString` への参照になる（`show :: ref ZString -> ZString_ -> i32`）。
- [ ] C ヘッダーの `struct Result`・`struct ExternAddr` からは、今と同じ `record Result`・`record ExternAddr` が生成され、`check` を通る。
- [ ] `tests/fixtures/winmd/api.txt` からの出力が、修正の前後で 1 バイトも変わらない。
- [ ] `cargo nextest run --locked --test suite_ffi bindgen` が通る。

## 対象外

- 生成器が書く標準の型を、モジュール名で修飾する書き方に変えること。今ある生成物がすべて変わる。
