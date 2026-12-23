# GC69: 2 つのバッファが 1 つの長さの引数を共有する関数を `tsuzuri bindgen --winmd` で生成すると、長さの引数が宣言から消え、C の関数が短い方の配列の外を読み書きする

| 項目 | 内容 |
| --- | --- |
| ID | GC69 |
| 分類 | 不具合（FFI。長さの情報を失う宣言の生成） |
| 優先度 | P2（警告なしに、配列の長さの条件が分からない宣言になり、長さの違う配列を渡すと C の関数がヒープの外へ書く。起きるのは、この形の関数を生成して呼ぶときだけ） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | W27・W13 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（推測で対応付けないという文書の約束に合わせる） |
| 影響 | `tsuzuri bindgen --winmd` が生成する `extern def`。C ヘッダーからの生成では、対応付けを利用者が `--buffer` で指定するので起きない |
| 主な影響ファイル | `src/bindgen_winmd.rs`（`map_api_function`）, `tests/bindgen_winmd.rs`, `tests/fixtures/winmd/SharedCount.cs`（新規）, `tests/fixtures/winmd/SharedCount.winmd`（新規）, `docs/language/01-overview-and-declarations.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Shared.cs`）:

```text
namespace Windows.Win32.Graphics.Poly
{
    using global::System.Runtime.InteropServices;
    using Windows.Win32.Foundation.Metadata;
    public static unsafe class Apis
    {
        // result と source は、どちらも count 個の要素を持つ
        [DllImport("poly.dll", ExactSpelling = true)]
        public static extern int ScaleInto(
            [Out][NativeArrayInfo(CountParamIndex = 2)] int* result,
            [In][Const][NativeArrayInfo(CountParamIndex = 2)] int* source, int count);
        [DllImport("poly.dll", ExactSpelling = true)]
        public static extern int TextAndWidths(
            [Out][NativeArrayInfo(CountParamIndex = 2)] int* widths,
            [Out][NativeArrayInfo(CountParamIndex = 2)] Windows.Win32.Foundation.PWSTR text, uint count);
        [DllImport("poly.dll", ExactSpelling = true)]
        public static extern int CountFirst(int count,
            [Out][NativeArrayInfo(CountParamIndex = 0)] int* result,
            [In][Const][NativeArrayInfo(CountParamIndex = 0)] int* source);
        [DllImport("poly.dll", ExactSpelling = true)]
        public static extern int OneBuffer([In][Const][NativeArrayInfo(CountParamIndex = 1)] int* source, int count);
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
fixtures=tests/fixtures/winmd    # リポジトリのルートから見たパス
winmd Shared.winmd $fixtures/Fixture.cs Shared.cs
printf 'Windows.Win32.Graphics.Poly.*\n' > api.txt
tsuzuri bindgen --winmd Shared.winmd --api api.txt -o app
```

- 実際の結果: 警告は出ず、`app/Graphics/Poly.tz` は次の宣言になります（`@link` の行は省きました）。`ScaleInto` と `TextAndWidths` には `count` がなく、1 つ目のバッファの長さを決めるものがありません。

```text
@count(2, none)
@count(3, none)
extern "CountFirst" def count_first :: i32 -> ref mut [i32] -> ref [i32] -> i32
@count(1, i32)
extern "OneBuffer" def one_buffer :: ref [i32] -> i32
@count(1, none)
@count(2, i32)
extern "ScaleInto" def scale_into :: ref mut [i32] -> ref [i32] -> i32
@count(1, none)
@count(2, i32u)
extern "TextAndWidths" def text_and_widths :: ref mut [i32] -> ref mut [i16u] -> i32
```

C 側の `ScaleInto` を `for (int i = 0; i < count; i++) result[i] = source[i] * 10;` と書いて、この宣言をリンクし、4 要素の `result` と `n` 要素の `source` を渡した結果です（macOS arm64、`-O0`）。ヒープの外へ書いた後の動作は、ヒープの配置によって変わります。

| `n` | 通常のビルド | AddressSanitizer |
| --- | --- | --- |
| 4 | 正しく終わる | 正しく終わる |
| 6 | エラーなしで終わる（`result` の外へ 2 要素を書く） | `heap-buffer-overflow`（`WRITE of size 4`） |
| 100000 | 不定（手元ではエラーなしで終わった） | `heap-buffer-overflow`（`WRITE of size 4`） |
| 3000000 | SIGBUS | 確かめていない |

- 期待する結果と根拠: `CountFirst` と同じように、`count` が引数として残るはずです。`docs/language/01-overview-and-declarations.md` の「win32metadata（`.winmd`）からの生成」は「長さ不明ポインター、文字列定数などは推測せず `// skipped <名前>: <理由>` と警告 `W2002` を出力します。」と書き、「数値バッファと可変借用の引数」は「`none` は長さの引数を渡しません（ポインターだけ）。」と書いています。`none` だけを付けて長さの引数を消すと、利用者は長さの条件に気づけません。

- 原因（行番号は HEAD `53d32133` のもの）: `src/bindgen_winmd.rs` の `map_api_function` は、長さの引数がバッファの直後にあると（`count_idx == idx + 1`。`[Out] PWSTR` は 2832 行付近、スカラーのポインターは 2853 行付近）、`absorbed_count_indices` に入れて宣言から消し、そのバッファの長さを渡します。同じ長さの引数を、前のバッファも指しているかは調べません。前のバッファは、直後の条件に合わないので `@count(k, none)` になっています。

- 見つけ方: 上の対応付けを Lean 4 で書き、引数が整数かバッファだけのシグネチャを、1〜5 個の引数で全部（8,476 個）調べました。長さが失われるものは 393 個で、引数が 2 個以下にはありません。どれも、2 つ以上のバッファが同じ長さの引数を指し、その 1 つが長さの直前にある形です。直した条件では 0 個になります。モデルは [GC69-appendix-model.md](GC69-appendix-model.md) にあります。

## 進め方

1. `map_api_function` で、引数のループの前に、`native_array_count_param` が各引数を指す回数を数えます。長さの引数を消してバッファにまとめるのは、今の条件に加えて、指すバッファが 1 つだけのときにします。2 つ以上のときは、どのバッファも `@count(k, none)` にし、長さの引数を残します。数えるときは、型によらず全部の引数を見ます。2 か所の条件は同じなので、1 つの関数にまとめます。`ScaleInto` は `ref mut [i32] -> ref [i32] -> i32 -> i32` になります。【推定】
2. 関数全体を `// skipped` にする案は採りません。`CountFirst` のように、長さの引数が離れているときは今も残す形で生成しているので、それにそろえます。
3. 上の `Shared.cs` を、`tests/fixtures/winmd/` に `SharedCount.cs` として、`.winmd` と一緒に足します。`Fixture.cs` に足すと、行の数と SHA-256 を照合するテストが変わるので、別のファイルにします。`tests/bindgen_winmd.rs` で 4 つの宣言を照合し、`README.md` に作り直しのコマンドを足します。
4. 「win32metadata（`.winmd`）からの生成」に、2 つ以上のバッファが共有する長さは引数として残すことを書き、`node scripts/gen-docs.mjs` を実行します。

## 受け入れ条件

- [ ] `ScaleInto` と `TextAndWidths` の宣言は、どちらのバッファも `@count(…, none)` になり、最後の引数に `i32` と `i32u` が残る。`W2002` は出ない。
- [ ] `CountFirst` と `OneBuffer` の宣言は、今と 1 バイトも変わらない。
- [ ] 生成したモジュールが `tsuzuri check app --target x86_64-pc-windows-msvc` と `--target aarch64-pc-windows-msvc` を通る（`app/Main.tz` に `IO.print "ok"` を置く）。
- [ ] `tests/fixtures/winmd/api.txt` からの出力が、修正の前後で 1 バイトも変わらない。
- [ ] `cargo nextest run --locked --test suite_ffi bindgen_winmd::` が通る。

## 対象外

- 長さの引数と、渡したスライスの `length` を実行時に比べる検査を生成すること。機能の追加になる。
