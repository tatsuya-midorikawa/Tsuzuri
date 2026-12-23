# GC76: `tsuzuri bindgen --winmd` が、名前の衝突した宣言を警告なしに `_2` へ改名する。`--api` の一覧に 1 行足すと、既存の呼び出しが別の関数を呼ぶ

| 項目 | 内容 |
| --- | --- |
| ID | GC76 |
| 分類 | 不具合（生成器。文書の命名規則と、名前の衝突の扱いの違い） |
| 優先度 | P3（snake_case にすると同じになる 2 つの名前が、1 つの名前空間にあるときだけ起きる。実際の `Windows.Win32.winmd` に例があるかは確かめていない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | W27・E11 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（自作のメタデータで仕様の文を確かめて見つけ、起草の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。名前の衝突した宣言は、先に割り当てたものだけを生成し、残りを `W2002` で省く |
| 影響 | `tsuzuri bindgen --winmd` が生成する関数、定数、enum の定数、型、構造体のフィールドの名前 |
| 主な影響ファイル | `src/bindgen_winmd.rs`（`ModuleNames`、`generate_winmd`、`emit_api_constant`、`map_struct_fields`）, `tests/bindgen_winmd.rs`, `tests/fixtures/winmd/Names.cs`（新規）, `tests/fixtures/winmd/Names.winmd`（新規） |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Names.cs`）:

```text
namespace Windows.Win32.Probe
{
    using global::System.Runtime.InteropServices;
    public enum MODE : uint { LIMIT = 1 }
    public struct Item_Data { public int a; }
    public struct ItemData { public long b; }
    public struct Size { public int cbSize; public int cb_size; }
    public static class Apis
    {
        public const uint LIMIT = 9;
        [DllImport("USER32.dll", ExactSpelling = true)] public static extern int OpenPath(int id);
        [DllImport("USER32.dll", ExactSpelling = true)] public static extern int open_path(int id);
        [DllImport("USER32.dll", ExactSpelling = true)] public static extern int SetMode(MODE m);
        [DllImport("USER32.dll", ExactSpelling = true)] public static extern int UseA(Item_Data a);
        [DllImport("USER32.dll", ExactSpelling = true)] public static extern int UseB(ItemData b);
        [DllImport("USER32.dll", ExactSpelling = true)] public static extern int closePath(string name);
        [DllImport("USER32.dll", ExactSpelling = true)] public static extern int close_path(int id);
    }
}
```

- `Names.winmd` は C# のコンパイラーで作ります。次のコマンドは .NET SDK だけを使います（.NET 11.0.101 で確かめました。Windows の `csc.exe` を使う方法は `tests/fixtures/winmd/README.md` にあります）。

```sh
sdk=$(dotnet --list-sdks | tail -1 | sed -E 's/^([^ ]+) \[(.*)\]$/\2\/\1/')
rt=$(dotnet --list-runtimes | grep Microsoft.NETCore.App | tail -1 | sed -E 's/^[^ ]+ ([^ ]+) \[(.*)\]$/\2\/\1/')
dotnet exec "$sdk/Roslyn/bincore/csc.dll" -nologo -noconfig -nostdlib -unsafe -deterministic -target:library "-r:$rt/System.Private.CoreLib.dll" -out:Names.winmd Names.cs
```

- 呼び出す側（`app/Main.tz`）:

```text
def main :: unit -> i32 = \_ -> Probe.open_path 1
```

- 実際の結果: 一覧 `api.txt` を変えて `tsuzuri bindgen --winmd Names.winmd --api api.txt -o app` を実行しました。どちらも警告なしに終了コード 0 で終わり、`tsuzuri check app --target x86_64-pc-windows-msvc` も通ります。`Main.tz` は変えていません。

| `api.txt` | `app/Probe.tz` の宣言 | `Main.tz` の `Probe.open_path 1` が呼ぶ関数（`--emit llvm` の出力） |
| --- | --- | --- |
| `open_path` | `extern "open_path" def open_path` | `@open_path` |
| `open_path` と `OpenPath` | `extern "OpenPath" def open_path`、`extern "open_path" def open_path_2` | `@OpenPath` |

- 同じ原因のほかの形: 一覧を `Windows.Win32.Probe.*` にすると、定数、型、構造体のフィールドでも起きます。

| メタデータの名前 | 生成される宣言 |
| --- | --- |
| `Apis` の定数 `LIMIT`（9） | `const LIMIT: i32u = 9i32u` |
| enum `MODE` の定数 `LIMIT`（1） | `const LIMIT_2: i32u = 1i32u` |
| 構造体 `ItemData` | `record ItemData { b: i64 }` |
| 構造体 `Item_Data` | `record ItemData_2 { a: i32 }` |
| 構造体 `Size` のフィールド `cbSize` と `cb_size` | `record Size { cb_size: i32, cb_size_2: i32 }` |

- 同じ一覧で、`closePath` は引数の型 `string` に対応しないので、`W2002` で省かれます。このとき、省かれない `close_path` も `close_path_2` になります。省いた関数が名前を使用済みにするためです。

- 期待する結果: 衝突した宣言が、`// skipped` の行と `W2002` で省かれます。`close_path` は、衝突する相手が省かれるので、`close_path` の名前で生成されます。根拠は `docs/language/01-overview-and-declarations.md` の 2 つの文です。
  - 「win32metadata（`.winmd`）からの生成」: 「命名規則は C ヘッダー生成と同一（関数・フィールド・メソッドは snake_case、型は PascalCase、定数は元の名前、COM 継承連鎖の同名メソッドは派生側に `_2`・`_3` を付与）です」。`_2` を付けるのは COM のメソッドだけです。
  - 「C ヘッダーからの生成」: 「名前の衝突、（中略）は `W2002` で省きます」。
- C ヘッダーの生成との比較: `int OpenPath(int id);` と `int open_path(int id);` のヘッダーを `tsuzuri bindgen` に渡すと、`OpenPath` だけを `open_path` として生成し、2 つ目には `W2002` と次の行を出します。

```text
// skipped open_path: name 'open_path' collides with an earlier declaration
```

- 同じく、`struct Size { int cbSize; int cb_size; };` のヘッダーでは、レコード全体を省きます（`// skipped Size: field 'cb_size' collides with an earlier field as 'cb_size'`）。`int openFile(long double x);` と `int open_file(int id);` のヘッダーでは、省いた `openFile` が名前を使用済みにせず、`open_file` が元の名前で生成されます。

- 原因（`src/bindgen_winmd.rs`。行番号は HEAD `53d32133` のもの）: `ModuleNames::alloc_value`（1021 行）と `alloc_type`（1007 行）は、使用済みの名前に `_2`・`_3` を付けて返します。衝突したことを呼び出し側に伝えないので、警告も出ません。名前は、一覧から選ばれた宣言だけを元の名前の順に並べて割り当てます（関数は 1554〜1556 行）。大文字が先に並ぶので、`OpenPath` を足すと `open_path` の名前を取ります。構造体のフィールドの `_2` は、`map_struct_fields` の 2201〜2211 行が別に付けます。
- 見つけ方: 仕様の文から入力を作って確かめました。モデルは使っていないので、付録はありません。

## 決定事項

- **D1**（既定案）: C ヘッダーの生成と同じ規則にする。名前を先に割り当てた宣言だけを生成し、残りを `W2002` で省く。割り当ての順は今と同じ（関数、`Apis` の定数、`CLSID_*`、enum の定数の順。同じ種類の中は元の名前の順）。フィールドが衝突した構造体は、全体を省く。仕様の文を変えずに済む。省かれた関数は、利用者が `extern "open_path" def` を別の名前で書けば使える。一覧に足した宣言が名前を取る点は変わらないが、`W2002` で分かる。
- **D2**: `_2` を残し、改名したことを警告で知らせ、仕様に書く。どの宣言も使えるが、C ヘッダーの生成と規則が分かれ、`W2002`（省いた宣言）とは別の警告が要る。

## 進め方

1. `alloc_value` と `alloc_type` の戻り値を `Result<String, String>` にし、使用済みの名前なら、`name '<名前>' collides with an earlier declaration` を `Err` で返します。文は `src/bindgen.rs` の 2725 行と同じにします。
2. 呼び出し側は、`Err` を既存の省く理由と同じ経路（`skipped_comment` と `WinmdSkipped`）に渡します。
   - 関数（1556 行）: `FnPlan` の `lines` を `Err` にします。名前を使用済みにするのは、`map_api_function` が `Ok` を返した後にします。今の順のまま `Err` を返すと、今は `close_path_2` として使える `close_path` が、省いた `closePath` と衝突したことになって省かれます。x86 用の関数を省いて x64 用の同じ名前の関数を生成する場合も同じです。
   - 定数（`emit_api_constant` の 1959・1986・2014 行）、enum の定数（1686 行）、`CLSID_*`（1652 行）、メッセージの構造体の `read_*`・`write_*`（1777・1779 行）、`Owned*`（1719 行）: その宣言だけを省きます。2014 行は、値の範囲の検査で省くことがあるので、検査の後で名前を割り当てます。
   - 構造体のフィールド（2201 行）: C ヘッダーの生成（`src/bindgen.rs` の 2235 行）と同じ文の `Err` を返し、構造体を省きます。
   - 型（1278 行）: `type_plans` の項目は残し、`emitted` を `false` のままにします。項目を消すと、`type_plans[&key]` で引く後の処理がパニックします。ハンドル（1299 行）、デリゲート（1318 行）、構造体（1348 行）は、`emitted` を `true` にする前に除きます。COM のインターフェースだけは、`IUnknown` に届くかの検査（1443 行まで）の後で `emitted` を `false` に戻します。検査の前に除くと、派生したインターフェースを省く理由が `interface does not inherit from IUnknown` になります。
   - 省いた理由は、`struct_bodies`・`delegate_sigs`・`iface_methods` に `Err` で入れます。入れないと、構造体とデリゲートは出力の処理が何も書かず、`W2002` も出ません。ハンドルの出力（1699 行から）は `emitted` を見ずに `extern type` を書くので、省く処理を足します。
   - 衝突した型を参照する関数と構造体は、`emitted` を見る既存の処理で省かれます。先に名前を取った型が別の理由で後から省かれても、衝突した型は省いたままにします。型の名前は、どの型を生成できるかが決まる前に割り当てるためです。今は `_2` の名前で使える型が、この場合に省かれます。
3. COM のメソッドの `_2` は別の関数が付けるので、変えません。
4. `Names.cs` と `Names.winmd` を `tests/fixtures/winmd/` に足し、`tests/bindgen_winmd.rs` で受け入れ条件の出力を確かめます。

GC74 も、省いた関数が名前を使用済みにしないように、同じ `alloc_value` を変えます。先に直した方の変更を、もう一方で使います。そのチケットの受け入れ条件には「片方が `open_path_2` になる」とあるので、このチケットを後に直すときは、そのテストを `W2002` に変えます。先に直すときは、そのチケットの条件を変えます。

## 受け入れ条件

- [ ] `api.txt` が `open_path` と `OpenPath` の 2 行のとき、`extern "OpenPath" def open_path` だけが生成され、`open_path` の `// skipped` の行と `W2002` が 1 つ出る。
- [ ] `api.txt` が `open_path` だけのとき、出力の宣言が今と同じで、警告が出ない。
- [ ] `Windows.Win32.Probe.*` のとき、`_2` で終わる名前が出力にない。`MODE` の `LIMIT`、`Item_Data`、`Item_Data` を引数に取る `UseA`、`Size`、`open_path`、`closePath` の `// skipped` の行と `W2002` が、1 つずつ出る。
- [ ] 同じ出力に、`extern "close_path" def close_path` がある。
- [ ] ハンドル、デリゲート、COM のインターフェースの名前が衝突したときも、2 つ目の `// skipped` の行と `W2002` が出て、`bindgen` がパニックしない（`Names.cs` に 1 組ずつ足して確かめる）。
- [ ] そのときの出力が `tsuzuri check --target x86_64-pc-windows-msvc` を通る。
- [ ] `tests/fixtures/winmd/api.txt` からの出力が、修正の前後で 1 バイトも変わらない（COM のメソッドの `get_value_2` を含む）。
- [ ] `cargo nextest run --locked --test suite_ffi bindgen_winmd::` が通る。

## 対象外

- 定数の `SupportedArchitecture` の確認。GC74 で扱う。
- Objective-C の生成（`--objc`）の `_2`。別の規則が文書にある。
