# GC74: `tsuzuri bindgen --winmd` が x86 だけの定数を省かずに生成し、x86 の値が元の名前を取る。省いた関数も名前を取り、使える方が `_2` になる

| 項目 | 内容 |
| --- | --- |
| ID | GC74 |
| 分類 | 不具合（生成器。`SupportedArchitecture` の確認の抜けと、名前を割り当てる順の誤り） |
| 優先度 | P3（定数は警告なしに誤った値になるが、定数にこの属性を付けたメタデータの実例は確かめていない。関数は名前が変わるだけで、正しい関数を呼ぶ） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | W27 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（自作のメタデータで仕様の文を 1 つずつ確かめて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（文書のとおりに省き、文書のとおりの名前を付ける） |
| 影響 | `tsuzuri bindgen --winmd` の出力。直した後は、`_2` の付いていた関数と定数の名前が変わることがある |
| 主な影響ファイル | `src/bindgen_winmd.rs`（`emit_api_constant`、`ModuleNames`、`generate_winmd`）, `tests/bindgen_winmd.rs`, `tests/fixtures/winmd/Arch.cs`（新規）, `tests/fixtures/winmd/Arch.winmd`（新規） |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Arch.cs`）:

```text
namespace Windows.Win32.Foundation.Metadata
{
    public enum Architecture { X86 = 1, X64 = 2, Arm64 = 4 }
    public sealed class SupportedArchitectureAttribute : System.Attribute
    {
        public SupportedArchitectureAttribute(Architecture value) { }
    }
    public sealed class AnsiAttribute : System.Attribute { }
}
namespace Windows.Win32.Probe
{
    using global::System.Runtime.InteropServices;
    using Windows.Win32.Foundation.Metadata;
    using Architecture = Windows.Win32.Foundation.Metadata.Architecture;
    public static class Apis
    {
        [SupportedArchitecture(Architecture.X86)] public const uint ALIGN_OF_A = 8;
        [SupportedArchitecture(Architecture.X64 | Architecture.Arm64)] public const uint ALIGN_OF_B = 16;
        [SupportedArchitecture(Architecture.X64)] public const uint ONLY_X64 = 64;

        [SupportedArchitecture(Architecture.X86)][DllImport("USER32.dll", ExactSpelling = true)]
        public static extern int QueryArea(int id);
        [SupportedArchitecture(Architecture.X64 | Architecture.Arm64)][DllImport("USER32.dll", ExactSpelling = true)]
        public static extern int QueryArea(long id);

        [Ansi][DllImport("USER32.dll", ExactSpelling = true)] public static extern int openPath(int id);
        [DllImport("USER32.dll", ExactSpelling = true)] public static extern int open_path(int id);
    }
}
```

`.winmd` は C# のコンパイラーで作ります。次のシェル関数は .NET SDK だけを使います（.NET 11.0.101 で確かめました。Windows の `csc.exe` を使う方法は `tests/fixtures/winmd/README.md` にあります）。

```sh
sdk=$(dotnet --list-sdks | tail -1 | sed -E 's/^([^ ]+) \[(.*)\]$/\2\/\1/')
rt=$(dotnet --list-runtimes | grep Microsoft.NETCore.App | tail -1 | sed -E 's/^[^ ]+ ([^ ]+) \[(.*)\]$/\2\/\1/')
winmd() { dotnet exec "$sdk/Roslyn/bincore/csc.dll" -nologo -noconfig -nostdlib -unsafe -deterministic -target:library "-r:$rt/System.Private.CoreLib.dll" "-out:$1" "${@:2}"; }
```

```sh
winmd Arch.winmd Arch.cs
# C# では同じ名前のフィールドを 2 つ書けないので、コンパイルした後で名前をそろえる
perl -pi -e 's/ALIGN_OF_B/ALIGN_OF_A/' Arch.winmd
printf 'Windows.Win32.Probe.*\n' > api.txt
tsuzuri bindgen --winmd Arch.winmd --api api.txt -o app
```

- 実際の結果: `QueryArea` と `openPath` の `W2002` だけが出て、終了コード 0 で終わります。`app/Probe.tz` の宣言は次のとおりです。

```text
const ALIGN_OF_A: i32u = 8i32u
const ALIGN_OF_A_2: i32u = 16i32u
const ONLY_X64: i32u = 64i32u

// skipped QueryArea: architecture-specific layout
@link("user32")
extern "QueryArea" def query_area_2 :: i64 -> i32
// skipped openPath: ANSI variant; use the W function
@link("user32")
extern "open_path" def open_path_2 :: i32 -> i32
```

- 期待する結果: 次の表のとおりです。

| 宣言 | 今 | 正しい結果 |
| --- | --- | --- |
| x86 だけの `ALIGN_OF_A`（8） | 元の名前で生成 | `// skipped` と `W2002` |
| x64 と Arm64 の `ALIGN_OF_A`（16） | `ALIGN_OF_A_2` | `ALIGN_OF_A` |
| x64 だけの `ONLY_X64` | 生成 | `// skipped` と `W2002` |
| x64 と Arm64 の `QueryArea` | `query_area_2` | `query_area` |
| `open_path` | `open_path_2` | `open_path` |

- 根拠: `docs/language/01-overview-and-declarations.md` の「win32metadata（`.winmd`）からの生成」は、「x64/Arm64 非両立（`SupportedArchitecture`）」を、`// skipped` と `W2002` で省くものに挙げ、定数を除いていません。また、命名規則を C ヘッダーの生成と同じ snake_case とし、`_2` を付けるのは COM のメソッドの継承の列だけです。

- 原因（`src/bindgen_winmd.rs`。行番号は HEAD `53d32133` のもの）:
  1. `emit_api_constant`（1942 行）は、フィールドの属性を 1952 行で読みますが、`supports_x64_and_arm64`（348 行）を呼びません。型（472 行）、COM のメソッド（2411 行）、関数（2735 行）では呼んでいます。
  2. 関数の名前は、`generate_winmd` の 1556 行の `alloc_value` で割り当ててから、`map_api_function` で省くかどうかを決めます。省いた関数の名前も使用済みになります。省いた理由によらず起きるので、`openPath`（ANSI）でも `open_path` が `_2` になります。使える方の行が先にあれば起きません。

- 見つけ方: 仕様の文から入力を作って確かめました。モデルは使っていないので、付録はありません。

## 進め方

1. `emit_api_constant` で属性を読んだ直後に `supports_x64_and_arm64` を呼び、偽なら `architecture-specific layout` で省きます。名前の割り当てより前なので、定数の `_2` もなくなります。
2. `ModuleNames::alloc_value` を、空いている名前を返すだけの関数と、使用済みにする関数に分けます。1556 行では空いている名前を `map_api_function` に渡し、`Ok` のときだけ使用済みにします。`map_api_function` が省く理由は、渡した名前に依りません。これで `query_area` と `open_path` が元の名前になります。【推定】
3. 上の `Arch.cs` と、名前をそろえた `.winmd` を `tests/fixtures/winmd/` に足し、`tests/bindgen_winmd.rs` で上の表を確かめます。`README.md` に、名前をそろえるコマンドも書きます。

言語仕様の文は、直した後の動作のとおりなので変えません。

## 受け入れ条件

- [ ] `Arch.winmd` から `const ALIGN_OF_A: i32u = 16i32u`、`def query_area :: i64 -> i32`、`def open_path :: i32 -> i32` が生成され、`_2` で終わる名前がない。
- [ ] `ALIGN_OF_A`・`ONLY_X64`・`QueryArea`・`openPath` の `W2002` が 1 つずつ出る。
- [ ] 省かれない 2 つの関数の名前が衝突するとき（属性のない `openPath` と `open_path`）は、今と同じように片方が `open_path_2` になる。
- [ ] `tests/fixtures/winmd/api.txt` からの出力が、修正の前後で 1 バイトも変わらない。
- [ ] `cargo nextest run --locked --test suite_ffi bindgen_winmd::` が通る。

## 対象外

- 省かれない 2 つの宣言の名前が衝突したとき、警告なしに `_2` を付けること。生成済みの名前が変わる別の判断なので、GC76 で扱う。
- 省いた構造体が型の名前を取ること。フィールドの型のために省いた `FOOT` の後の `FOO_T` は、`FOOT_2` になる。型の名前は、省くかどうかを決める前に、ほかの宣言から参照するために割り当てるので、関数とは別の変更になる。
- x86 向けの生成。
