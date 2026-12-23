# GC73: `tsuzuri bindgen --winmd` が型検査の上限や範囲を超える宣言を警告なしに書き出し、その 1 つのために生成したモジュール全体が `check` で拒否される

| 項目 | 内容 |
| --- | --- |
| ID | GC73 |
| 分類 | 不具合（生成器。省く条件の抜け） |
| 優先度 | P3（どの形もまれで、利用者にはエラーが見える。起きると、一覧からその API を外すまで、同じモジュールの宣言をどれも使えない） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | W27・A45・W14 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（生成した宣言の形を列挙して `check` にかけて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（表せない宣言を `W2002` で省くという文書の約束に合わせる） |
| 影響 | `tsuzuri bindgen --winmd` の出力（x86-64 で確かめた。生成されるモジュールは AArch64 と共通） |
| 主な影響ファイル | `src/bindgen_winmd.rs`（`map_struct_fields`、`emit_api_constant`、`map_api_function`、`map_callback_sig`、COM のメソッドの生成、`generate_winmd`）, `tests/bindgen_winmd.rs`, `tests/fixtures/winmd/Limits.cs`（新規）, `tests/fixtures/winmd/Limits.winmd`（新規） |
| 再現 | 「現状」を参照 |

## 現状

- 再現手順: 下の A〜D の C# を `X.cs` に書き、次のコマンドを実行します。

`.winmd` は C# のコンパイラーで作ります。次のシェル関数は .NET SDK だけを使います（.NET 11.0.101 で確かめました。Windows の `csc.exe` を使う方法は `tests/fixtures/winmd/README.md` にあります）。

```sh
sdk=$(dotnet --list-sdks | tail -1 | sed -E 's/^([^ ]+) \[(.*)\]$/\2\/\1/')
rt=$(dotnet --list-runtimes | grep Microsoft.NETCore.App | tail -1 | sed -E 's/^[^ ]+ ([^ ]+) \[(.*)\]$/\2\/\1/')
winmd() { dotnet exec "$sdk/Roslyn/bincore/csc.dll" -nologo -noconfig -nostdlib -unsafe -deterministic -target:library "-r:$rt/System.Private.CoreLib.dll" "-out:$1" "${@:2}"; }
```

```sh
fixtures=tests/fixtures/winmd    # リポジトリのルートから見たパス
winmd X.winmd $fixtures/Fixture.cs X.cs
printf 'Windows.Win32.Shapes.*\n' > api.txt
tsuzuri bindgen --winmd X.winmd --api api.txt -o app
echo 'IO.print "ok"' > app/Main.tz
tsuzuri check app --target x86_64-pc-windows-msvc
```

- 実際の結果: A〜D のどれでも、`bindgen` は警告を出さずに終了コード 0 で終わり、`check` は生成したモジュールの位置のエラーで終わります。
- 期待する結果と根拠: 問題の宣言だけが `// skipped` と `W2002` になり、残り（`OTHER`）は使えるはずです。`docs/language/01-overview-and-declarations.md` の「win32metadata（`.winmd`）からの生成」は、表せない宣言を「推測せず `// skipped <名前>: <理由>` と警告 `W2002` を出力します。」と書いています。

原因の行番号は、HEAD `53d32133` のものです。

### A. 合計が 64 KiB を超える構造体（`E1010`）

```text
namespace Windows.Win32.Shapes
{
    using global::System.Runtime.InteropServices; using Windows.Win32.Foundation; using Windows.Win32.Foundation.Metadata;
    [StructLayout(LayoutKind.Sequential)]
    public unsafe struct FRAME_TABLE { public fixed long a[5000]; public fixed long b[5000]; }
    public static class Apis { public const uint OTHER = 1; }
}
```

```text
app/Shapes.tz:10:8: error[E1010]: value layout exceeds 65536 bytes; use smaller value types
```

`map_struct_fields`（2130 行。`fixed` のフィールドは 2162〜2180 行、配列のフィールドは 2250〜2262 行）は、1 つの配列のフィールドだけを `MAX_VALUE_BYTES` と比べ、構造体の合計を比べません。型検査は、フィールドごとの大きさを 16 バイトの倍数に切り上げた合計で判定します（`src/check.rs` の `Layouts::record`、12104 行）。そのため、`i32` のフィールドが 4,097 個の構造体、ハンドルのフィールドが 2,049 個の構造体、40,000 バイトの構造体を 2 つ含む構造体でも起きます。

### B. 型の範囲に入らない `[Constant("…")]`（`E1009`）

```text
namespace Windows.Win32.Shapes
{
    using global::System.Runtime.InteropServices; using Windows.Win32.Foundation; using Windows.Win32.Foundation.Metadata;
    public static class Apis
    {
        [Constant("256")] public static readonly BOOLEAN FLAG;
        public const uint OTHER = 1;
    }
}
namespace Windows.Win32.Foundation.Metadata { public sealed class ConstantAttribute : global::System.Attribute { public ConstantAttribute(string v) { } } }
```

```text
app/Shapes.tz:7:19: error[E1009]: integer literal is outside the range of i8u
```

`emit_api_constant`（2012〜2028 行）は、符号なしの型では `u64` に収まるかだけを調べ、符号付きの型では何も調べません。`HRESULT` の定数を `[Constant("2147942405")]` と符号なしで書いたときも、`2147942405i32` を出力して同じエラーになります。`"-2147024891"` は正しく通ります。

### C. C の型が違う、同じ entry point の関数（`E1008`）

```text
namespace Windows.Win32.Shapes
{
    using global::System.Runtime.InteropServices; using Windows.Win32.Foundation; using Windows.Win32.Foundation.Metadata;
    public static class Apis
    {
        [DllImport("USER32.dll", EntryPoint = "Transfer")] public static extern int TransferInt(int value);
        [DllImport("USER32.dll", EntryPoint = "Transfer")] public static extern int TransferReal(double value);
        public const uint OTHER = 1;
    }
}
```

```text
app/Shapes.tz:12:23: error[E1008]: extern symbol 'Transfer' has a different C ABI here: parameter 1 is a 64-bit float, but a 32-bit integer in the first declaration; declarations of one symbol may differ only in types that pass the same way
```

`map_api_function` は関数を 1 つずつ調べ、ほかの関数の entry point と比べません。戻り値の型だけが違うとき、値で渡す構造体の形が違うとき、2 つの関数が別の名前空間（別のモジュール）にあるときも、同じエラーになります。引数が `HWND`・`long`・`ulong` の 3 つの関数のように、渡し方が同じなら、同じ entry point でも今のまま `check` を通ります。

### D. 引数が 129 個以上の関数（`E0002`）

```sh
{ echo 'namespace Windows.Win32.Shapes { using global::System.Runtime.InteropServices; public static class Apis { public const uint OTHER = 1;'
  echo "[DllImport(\"USER32.dll\")] public static extern int Wide($(seq 1 129 | sed 's/^/int a/' | paste -sd, -)); } }"; } > X.cs
```

```text
app/Shapes.tz:10:930: error[E0002]: too many function parameters
```

構文解析は、関数の型の引数を `MAX_NESTING`（128。`src/syntax.rs` の 4 行）までに制限します（`src/parser.rs` の 4382 行付近）。生成器は数を調べません。128 個なら通ります。COM のメソッドとコールバックの型も同じで、129 個の引数で `E0002` になり、128 個なら通ります（コールバックを構造体のフィールドに置いたときのメッセージは `syntax nesting exceeds 128` です）。

制限されるのは、生成した宣言の引数の数です。C の引数が 129 個でも、長さの引数が 1 つバッファにまとめられて 128 個になる関数は、今も `check` を通ります。

- 見つけ方: パラメーター・フィールド・定数・名前の形を列挙して生成し、出力を `check` にかけて見つけました。モデルは使っていないので、付録はありません。

## 進め方

1. A: `StructBody` に、型検査と同じ数え方の大きさを足します。フィールドごとに、スカラーと `FnPtr` は 16、`Maybe<…>` は 32、固定長配列は全体のバイト数を 16 の倍数に切り上げた値、フィールドの型が構造体ならその `StructBody` の大きさです。合計が `MAX_VALUE_BYTES` を超えたら、`struct exceeds 65536 bytes` で省きます。省いた構造体を参照する宣言は、今ある仕組みで省かれます。
2. B: 値がスカラーの型の範囲に入らないときは、符号の有無によらず、今ある理由 `constant value out of range` で省きます。符号なしの値を負の値に読み替えることはしません（推測になるため）。名前を割り当てる `alloc_value` は、範囲を調べた後に呼びます。
3. C: `MappedFunction` に C のシグネチャ（`src/abi.rs` の `CSignature`）を足します。型検査の `c_signature` は検査済みの型を受け取るので使えません。同じ対応（32 ビット以下の整数と `bool` は `I32`、ハンドルとポインターと `i64` は 64 ビット、値で渡す構造体はフィールドの並び）を生成器で作り、バッファにまとめた長さの引数も数えます。関数を今の順（モジュール、名前、行の順）に見て、同じ entry point の最初の関数と `CSignature::mismatch` で比べ、違うものを `entry point has a different signature` で省きます。比べるのは `fn_by_win32_name` に入れる前にします。後にすると、省いた解放関数を呼ぶ `Owned…` の `Drop` が残ります。宣言の文字列では比べません。渡し方が同じで今は通る関数まで省いてしまいます。
4. D: 生成する型の引数の数（まとめた長さの引数は数えない）が `MAX_NESTING` を超える関数、COM のメソッドを持つインターフェース、コールバックの型を `too many parameters` で省きます。
5. 1 つの `.winmd` に A〜D の宣言と、上限ちょうどの対照を入れて `tests/fixtures/winmd/` に足します。`tests/bindgen_winmd.rs` で、省かれた名前と理由を照合し、残りの出力を型検査にかけます。

## 受け入れ条件

- [ ] A〜D のどれでも、`bindgen` が問題の宣言（`FRAME_TABLE`、`FLAG`、`TransferReal`、`Wide`）の `W2002` を 1 つ出し、`check` が終了コード 0 で終わり、`OTHER` が残る。
- [ ] A の本文の最後に挙げた 3 つの構造体（4,097 個の `i32`、2,049 個の `HWND`、入れ子）も `W2002` になり、`check` が通る。
- [ ] 別の名前空間にある C の 2 つの関数、129 個の引数を持つ COM のメソッドのインターフェース、129 個の引数のコールバックの型も `W2002` になり、`check` が通る。C で省いた関数が `[RAIIFree]` の解放関数のとき、`Owned…` のラッパーを生成しない。
- [ ] 次の対照は今と同じように生成され、`check` を通る: `long` が 4,000 個の配列を 2 つ持つ構造体、4,096 個の `i32` の構造体、2,048 個の `HWND` の構造体、`[Constant("-2147024891")]` の `HRESULT`、C の `HWND`・`long`・`ulong` の 3 つの関数、引数が 128 個の関数と COM のメソッドとコールバックの型、C の引数が 129 個で長さの引数を 1 つまとめる関数。
- [ ] `tests/fixtures/winmd/api.txt` からの出力が、修正の前後で 1 バイトも変わらない。
- [ ] `cargo nextest run --locked --test suite_ffi bindgen_winmd::` が通る。

## 対象外

- `Maybe`・`Result`・`ZString`・`ExternAddr` という名前の型があると `check` が失敗すること。原因が名前の付け方にあり、C ヘッダーの生成でも起きるので、GD37 で直す。
- 128 個の引数と 64 KiB の上限を上げること。
