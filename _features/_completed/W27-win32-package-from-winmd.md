# W27: win32metadata（`.winmd`）からの生成器と公式の `win32` パッケージ

| 項目 | 内容 |
| --- | --- |
| ID | W27 |
| 優先度 | P2 |
| 規模 | XL（Phase 1〜3。人間が求めない限り Phase 1 だけを実装する） |
| 依存 | [W01](W01-callback-extern-temporary-string.md), W13, W14, W15, W16, W17, W18, W19, W20, W21, W22, W23, W24, W25（起票時の「W13〜W25」。Phase 1 は W13・W14・W15・W16・W17・W18・W20・W21 の Phase 1・W22。Phase 2 は W19・W23・W24・W25） |
| 後続 | –（弱い後続: [M07](../M07-apple-sdk-bindgen-and-package.md)。M07 はこのチケットの生成器の macOS 版で、生成した宣言の `@trusted` の決定（M07 の D6。2026-12-04 に付けない案で承認）を共有する。配布の形は共有しない（2026-12-04 の方針で、M07 はこのリポジトリで宣言を配布しない）。M07 の旧 Phase 3（ルートが依存の `extern` を信頼する印）は、このチケットの Phase 3 だけが作る） |
| 状態 | done（2026-12-04。Phase 1・Phase 2 生成器機能・Phase 3 `trusted = true` 完遂。公式 `win32` パッケージ本体は S2 および M07 2026-12-04 改訂方針に従い本リポジトリのスコープ外） |
| 起票 | 2026-11-22（D-63。利用者の依頼「X: D13 を狭く改める方針で決定。実現向けたチケットを @_features に W プリフィックスのチケットを作成して」と「リスクについては修正が必要なものは修正用チケットを、改善が必要なものはあなたが考える中で最も良いと考えられる方法での改善チケットを作成して」から起票。HEAD `fa40eede` で確認） |
| 承認 | 要承認（配布の形、生成物の `@trusted`）。決定事項の D1・D3・D5・D9 |
| 改善する劣位 | C#（CsWin32）・Rust（windows-rs）・Zig（zigwin32）比: Win32 の宣言を利用者が手で書くしかなく、型・方向・NULL・長さ・解放関数の誤りが宣言の数だけ入りうる |
| 手本にする既存実装 | `src/bindgen.rs`（`MARKER`・`TRUSTED_NOTE`、名前の変換の規則、`// skipped` の行と `W2002`）、`src/bindgen_driver.rs`（入力の読み込み、`E2002` の kind、出力の保護）、`src/main.rs` の `bindgen_command`、`tests/bindgen.rs`・`tests/bindgen.mjs`。Phase 3: `src/package.rs` の `Dependency::native`（ルートが直接の依存に 1 つずつ許す）、`src/capabilities.rs` の `untrusted_externs` |
| 主な影響ファイル | `src/winmd.rs`（新規。ECMA-335 の読み取り）・`src/bindgen_winmd.rs`（新規。写像と書き出し）・`src/bindgen_driver.rs`・`src/main.rs`・`src/lib.rs`・`src/diagnostic_kinds.rs`、`tests/bindgen_winmd.rs`（新規）・`tests/fixtures/winmd/`（新規: `Fixture.cs`・`Fixture.csproj`・`Fixture.winmd`・`api.txt`・`expected/`）・`tests/bindgen_winmd.mjs`（新規。本物の winmd を渡したときだけ動く）、文書。Phase 2 はこのリポジトリの外の公式パッケージのリポジトリ。Phase 3: `src/package.rs`・`src/driver.rs`・`src/capabilities.rs`・`tests/audit.rs`・`tests/packages.rs` |

## 実装者向け早見

- 範囲: `Windows.Win32.winmd`（ECMA-335 のメタデータ）を新しい crate なしの Rust で読み、利用者が列挙した API とその型の閉包だけを、W13〜W25 の型付きの FFI の宣言として書き出す `tsuzuri bindgen --winmd`。Phase 2 で、同じ生成器で作る公式の git パッケージ（GUI の核の宣言だけ）。Phase 3 で、ルートが依存の `extern` を信頼する印。
- 最初に読む: ① 仕様 1〜5 ② `src/bindgen.rs` の冒頭（`MARKER`・`TRUSTED_NOTE`）と名前の規則（docs/language.md の「C ヘッダーからの生成」の最後の 2 段落）③ ECMA-335 Partition II の §22（表）・§23（blob と署名）・§24（物理配置）④ 写像に使う各チケットの「他チケットへ提供するインターフェース」。
- 最初に書くテスト: `tests/bindgen_winmd.rs` の `reads_the_fixture_tables`（`Fixture.winmd` の TypeDef・MethodDef・ImplMap の行を、`Fixture.cs` から手で数えた値と比べる）。
- 触ってはいけない: C のヘッダーからの `tsuzuri bindgen`（引数・出力・`lp64_target`）、`@trusted` の意味（E15）、D-59、std。
- 完了の見分け方（Phase 1）: 次の `api.txt` から作った `Win32/` を置いたプロジェクトが `check` を通り、Windows で窓を 1 つ出して自分で閉じる（W06 の基盤）。

```text
# api.txt
RegisterClassExW
CreateWindowExW
DefWindowProcW
GetMessageW
TranslateMessage
DispatchMessageW
PostQuitMessage
DestroyWindow
SetTimer
GetModuleHandleW
WM_*
```

```sh
target/debug/tsuzuri bindgen --winmd Windows.Win32.winmd --api api.txt -o app/Win32
target/debug/tsuzuri check app
```

## 目的

W13〜W25 がそろうと、Win32 の API を C と同じ意味で、型付きで宣言できる。しかし宣言そのものを手で書く限り、`[Out]` の付け忘れ、`BOOL` と `bool` の取り違え、長さの型、NULL を取れる引数、解放関数の誤りが、宣言の数だけ入りうる。C#・Rust・Zig は、Microsoft の win32metadata（Win32 の API を ECMA-335 のメタデータで記述したもの）から宣言を生成してこれを避けている。

このチケットは、Tsuzuri の FFI の型で表せる範囲を win32metadata から機械的に生成し、表せない宣言は推測せずに理由付きで省く（GUIDE §1 規則 2、`tsuzuri bindgen` と同じ）。利用者の依頼「改善が必要なものはあなたが考える中で最も良いと考えられる方法で」に従い、生成器の置き場・読み方・配布の形の案を比べて既定案を 1 つにした（決定事項と「採らなかった案」）。

## 着手条件と停止条件

### 着手条件

- **win32metadata の利用条件の確認（Phase 2 の前提、Phase 1 の着手前に記録する）**: GitHub の `microsoft/win32metadata` のリポジトリと NuGet の `Microsoft.Windows.SDK.Win32Metadata` の `Windows.Win32.winmd` のライセンスを読み、(a) 生成器がそのファイルを読むこと、(b) そこから生成した `.tz` を公式パッケージとして再配布すること、(c) Tsuzuri の Apache-2.0（`Cargo.toml` の `license`）との組み合わせ、(d) NOTICE などの表示の義務を、このチケットの末尾に記録する。**起票の時点では確かめていない**（未確認）。
- Phase 1: W13・W14・W15・W16・W17・W18・W20・W21 の Phase 1・W22 が done（写像の表の「前提」の列。W14 は生成物と手書きの宣言が同じ symbol で並ぶため）。W01 が done（生成したコールバックの `extern` に文字列の一時値を渡す呼び出しが正しく下がる）。確認: `grep -nE "^\| W(01\|1[3-8]\|2[0-2]) " _features/README.md`。
- Phase 2: W19・W23・W24・W25 の Phase 1 が done（W23 は公式パッケージの例で窓の状態に届く書き方に使う）。Phase 3: 決定事項 D5 の承認。
- 決定事項の D1（D-55 のフラグの登録）・D3（配布の形）が承認済み。
- 本物の `Windows.Win32.winmd` を手元に用意する（版と SHA-256 を記録する。リポジトリには入れない）。

### 停止条件

- **S1** `unsafe` か新しい crate なしには winmd を読めない（GUIDE §1 規則 10）。
- **S2** ライセンスが再配布を許さない。生成器（Phase 1）は利用者が自分の winmd から生成する形として進め、公式パッケージ（Phase 2）は作らずに報告する。
- **S3** 手順 1 の計測で、GUI の核に絞った公式パッケージでも、依存の型検査が利用者の `check` の時間を支配する（hello の数倍）。分け方（D3）を変える前に報告する（CI に速度の閾値は入れない）。
- **S4** 写像の表の型が前提のチケットに無い、または名前が違う。推測で別の型に写さず、その宣言を `// skipped` にする。公式パッケージの核（早見の API）が生成できなくなるなら止めて報告する。
- **S5** GUIDE-LITE §9 の共通の条件。

## 現状（HEAD `fa40eede` で確認）

- **winmd を読む部品はない**。`grep -rn "winmd\|ECMA-335" src` は 0 件。
- **C のヘッダーからの `tsuzuri bindgen` は Windows を受けない**: `bindgen::lp64_target`（`src/bindgen.rs` 246 行）は `windows`・`mingw`・`cygwin` を含む triple を拒み、`src/bindgen_driver.rs` が `E2002`（`bindgen_unsupported_target`、`bindgen supports only 64-bit LP64 targets (Linux x64/ARM64 and macOS ARM64)`）を出す。型の表も LP64（`long` を `i64`。docs/language.md の「C ヘッダーからの生成」）で、Windows の LLP64（`long` は 32 bit）と合わない。
- **bindgen の出力の約束**: 1 行目の `MARKER`（`// Generated by tsuzuri bindgen. Do not edit.`、`src/bindgen.rs` 21 行）、`@trusted` を付けない理由の `TRUSTED_NOTE`（24 行。E15）、表せない宣言の `// skipped <C の名前>: <理由>` と警告 `W2002`（`bindgen_skipped_declaration`）、`MARKER` で始まるファイルだけを上書きする出力の保護（それ以外は `E2003`、`bindgen_output_not_generated`）、名前の変換（関数と field は snake_case、型は PascalCase、定数は C の名前のまま、予約語などは末尾に `_`）。
- **パッケージ**: git の依存はリポジトリのルートの `Tsuzuri.toml` とソースを読む（docs/language.md の「git 依存と Tsuzuri.lock」）。git・registry のパッケージは `[native]` を持てない（`src/driver.rs` の `git and registry packages cannot declare [native] link settings`、公開は `src/fetch.rs` の `a published package cannot declare [native] link settings`）。システムのライブラリの指定は W17 の `@link` が要る。パッケージのグラフのソースは 4,096 個まで（`src/driver.rs` の `load_from_root`）。
- **依存のモジュールはすべて型検査される**: 依存 `lib` の使わないモジュール `Unused.tz` に型の誤り（`def bad :: unit -> i64 = \() -> "x"`）を置くと、`lib/Used.tz` だけを使うアプリの `target/debug/tsuzuri.exe check app` が `lib/Unused.tz` の `E1003` で失敗した。frontend cache は構文解析の結果だけを保存する（`src/frontend_cache.rs` の冒頭の注釈）ので、型検査は毎回走る。
- **大きなモジュールの型検査の目安**（開発版 `target/debug/tsuzuri.exe`、opt-level 1、この作業機、閾値ではない）: `@trusted extern "FnN" def fn_N :: ref Hwnd -> i32u -> i64 -> i64 -> i64` を 5,000 個と `const C_N: i32 = N` を 20,000 個持つ 1 つのモジュール（905 KB）を使うプロジェクトの `check` は、1 回目 3.3 秒、2 回目 1.4 秒。win32metadata の全体の宣言の数はこれより多いと見込むが、数えていない（未確認。手順 1 で数える）。
- **名前空間の外側への補い（再現）**: 一時ディレクトリに `Win32/Foundation.tz`（`record Hwnd { value: i64 }`）、`Win32/System/Foo.tz`（`def x :: unit -> i64 = \() -> 40`）、`Win32/UI/Shell.tz`（`System::Foo.x () + 2` と `Foundation.Hwnd` を使う）、`Win32/UI/Shell/Common.tz`（`System::Foo.x () + UI::Shell.y ()` と `Foundation.Hwnd` を使う）、`Main.tz`（`Win32::UI::Shell::Common.z ()` を返す）を置くと、`check` は 0、`run` の終了コードは 82（= 40 + 42）。2 段の道筋（`System::Foo`）も外側へ補われ、同じ道筋のモジュール（`Win32/UI/Shell.tz`）と名前空間（`Win32/UI/Shell/`）は共存できる。winmd の `Windows.Win32.UI.Shell` と `Windows.Win32.UI.Shell.Common` はこの形になる。
- **条件付きの宣言はない**: target ごとにソースを分ける手段は「別の `--target`。使えない API はエラー」（`_tsuzuri/language-reference/compiler/directives.md` の比較の表）。x64 と ARM64 で配置の違う構造体を 1 つのソースに書けない。
- **std と方針**: std はコンパイラに埋め込まれ、予約モジュール名は 73 個（`src/stdlib.rs`）。std の公開関数は D-59（対象は最後）に従い、`tests/std_argument_order.rs` が検査する。GUI フレームワークの同梱は非目標（strategy.md、`_features/README.md` の「採用しない改善」）。D-63 は Win32 の宣言を std の外の公式パッケージにする案を W27 の既定案とした。
- **`@trusted` と `W1010`**: `@trusted` は「人がその外部関数の契約を確かめた」印で、`tsuzuri bindgen` は付けない（E15、docs/language.md の「ホスト関数のインポート」）。印のない `extern` を `extern` でない関数が参照すると、`tsuzuri audit` は全パッケージの宣言に `W1010` を出す（`src/capabilities.rs` の `untrusted_externs`）。依存のパッケージのソースはルートの作者が書き換えられないので、依存の印のない `extern` の `W1010` はルートからは消せない。
- **import library**: 同梱の zig の `lib/libc/mingw/lib-common/` に 783 個の `.def`（`.def.in` を含む）があり、うち 389 個が `api-ms-win-*`。`user32.def.in`・`gdi32.def`・`comctl32.def`・`comdlg32.def`・`ole32.def.in`・`uiautomationcore.def` などもある。SDK 10.0.26100 の `um/x64` に `Ole32.Lib`・`UIAutomationCore.lib` などがある（W25 の「現状」）。
- **依存できる crate**: `Cargo.toml` の依存は `rustc_apfloat`・`serde_json`（と任意の Cranelift）だけで、新しい crate は足さない（GUIDE §1 規則 10）。`unsafe` は `unsafe_code = "forbid"`。

## 仕様

### Phase の範囲

| Phase | 内容 | 規模 | 前提 |
| --- | --- | --- | --- |
| 1 | `src/winmd.rs` の読み取り、`tsuzuri bindgen --winmd`、関数・定数・enum・ハンドル・構造体・コールバックの写像、`@link`・`@last_error`、許可の一覧と閉包、`// skipped` | L | W01・W13・W15〜W18・W20・W21 Phase 1・W22 |
| 2 | COM の interface（`extern interface`）、RAIIFree の包み、メッセージの `lParam` の `extern view`、公式パッケージのリポジトリと GUI の核の一覧 | L | W19・W24・W25 |
| 3 | ルートが依存の `extern` を信頼する印（`trusted = true`）と `audit` の表示 | S | D5 の承認 |

### 1. コマンド（Phase 1）

```text
tsuzuri bindgen --winmd FILE --api LIST -o DIR [--json]
```

- `--winmd` は C のヘッダーの位置引数と同時に書けない（`E2000`、既存の `bindgen_argument_error`）。`--include-dir`・`--buffer`・`--consume` も `--winmd` とは使えない（`E2000`）。`--api` と `-o` は必須。
- Clang を使わないので、どの OS の上でも動く（`lp64_target` の判定は通らない）。生成物の対象は Windows の x86-64 と AArch64。
- `--json` は既存の bindgen と同じく診断を JSON にする。

### 2. 許可の一覧（`--api`。Phase 1）

- 1 行に 1 つ。`#` から行末は注釈。空行は読み飛ばす。
- 形: 完全な名前（`CreateWindowExW`・`WNDCLASSEXW`・`IFileOpenDialog`・`WM_PAINT`）、末尾の `*` の接頭辞（`WM_*`。定数と関数だけ）、名前空間（`Windows.Win32.UI.Shell.*`）。
- 閉包: 一覧の関数・構造体・interface が署名と field で参照する型（構造体・ハンドル・enum・コールバック・基底の interface）を推移的に足す。定数は自動では足さない（一覧に書いたものだけ）。
- 一覧の名前が winmd に無い・形が誤り（`E2000`、kind 案 `bindgen_unknown_api`）。閉包が 65,536 個を超える（`E1017`、`bindgen_api_limit`）。

### 3. 出力の配置と名前（Phase 1）

- winmd の名前空間 1 つにつき 1 つのモジュール。`Windows.Win32.` を除いた残りの最後の要素がモジュール名、その前がディレクトリ（`Windows.Win32.UI.WindowsAndMessaging` → `DIR/UI/WindowsAndMessaging.tz`）。公式パッケージは `namespace = "Win32"` のマニフェストと `-o .` で、利用者のプロジェクトでは `-o Win32` で、どちらも `…::Win32::UI::WindowsAndMessaging` になる。
- モジュール名が std の予約名（`Com`・`IO`・`Time` など。生成の時点の `RESERVED_MODULES` と、W25 が足す `Com`）と同じなら末尾に `_`（`System/Com_.tz`）。
- 別のモジュールの名前は、ルート `Win32` からの名前空間の道筋で書く（`Foundation.Hwnd`、`System::Com_.IStream`）。名前空間は外側へ順に補って解決される（docs/language.md の「名前空間」と現状の再現）ので、どちらの置き場でも同じ宣言に届く。生成器は、ある参照がより内側の生成したモジュールに先に当たらないことを自分の出力の全体で確かめ、当たるなら `E2002`（kind 案 `bindgen_ambiguous_module`）で止める。
- 宣言の名前は `tsuzuri bindgen` と同じ規則（関数・field・メソッドは snake_case、型は PascalCase、定数は C の名前のまま、衝突と予約は末尾に `_`）。interface の連鎖の中で同じ名前になるメソッド（Direct2D の派生の `CreateBitmap` など）は、派生の側に `_2`・`_3` を付ける（W25 の `E1001` を避ける）。

### 4. 写像（Phase 1 と Phase 2）

| winmd | 生成する Tsuzuri | 前提 |
| --- | --- | --- |
| `Apis` の関数と ImplMap（DllImport） | `extern "<EntryPoint>" def <snake>`、ImplMap の ModuleRef から `@link("<名前>")`（`USER32.dll` → `user32`。`api-ms-win-*` の写し先は手順 1 で両方のツールチェーンで確かめた表） | W17 |
| ImplMap の `SupportsLastError` | `@last_error`、結果の型は `R * i32u`（共通契約の `(R, i32u)` は値の書き方） | W16 |
| `PCWSTR` の引数（`[Optional]` なら） | `ref ZString`（`Maybe<ref ZString>`） | W20・W15 |
| `PWSTR` の `[Out]` と `[NativeArrayInfo(CountParamIndex = n)]` | `ref mut [i16u]` と `@count(n + 1, <長さの引数の型>)` | W13 |
| スカラーの配列のポインターと `NativeArrayInfo` | `ref [T]`（`[In]`）・`ref mut [T]`（`[Out]`）と `@count` | W13 |
| `[Out]` のスカラー・ハンドルのポインター | `ref mut T` | W13 |
| `[In]`・`[Const]` の構造体のポインター（`[Optional]` なら） | `ref S`（`Maybe<ref S>`） | W21・W15 |
| `[In][Out]`・`[Out]` の構造体のポインター | `ref mut S` | W13・W21 |
| `void *`・`LPARAM`・`LONG_PTR`・`INT_PTR` | `i64`（アドレスは `i64`。D-63） | – |
| `WPARAM`・`UINT_PTR`・`ULONG_PTR` | `i64u` | – |
| `BOOL` | `i32`（`GetMessageW` の `-1` を区別するため。`bool` にしない） | – |
| `BOOLEAN`・`WCHAR`・`HRESULT`・`NTSTATUS` | `i8u`・`i16u`・`i32`・`i32` | – |
| 順に並ぶ構造体（ClassLayout の `PackingSize`） | `@c_layout record`（`pack = n`） | W21 |
| 固定長の配列の field `T[N]` | `[T; N]` | W21 |
| `[NativeTypedef]` のハンドル（`RAIIFree` なし） | `extern type copy H`。スレッドに結び付くハンドルの表（`HDC`・`HGLRC` から始め、手順で確かめて足す）にあるものは `extern type local H` | W18・W19 |
| `[RAIIFree("F")]` のハンドル | `extern type copy H` に加えて、`record OwnedH { handle: H }` と `F` を呼ぶ `instance Drop<OwnedH>`。利用者は所有するときだけ `OwnedH { handle: h }` で包む（メタデータは関数ごとの所有を表さないので、生の署名の型は `copy` のまま） | W18 |
| `[InvalidHandleValue(0)]` の結果と `[Optional]` のハンドル | `Maybe<H>` | W15 |
| `[UnmanagedFunctionPointer]` の delegate の引数 | コールバックの関数型（静的コールバック。E12 D8。寿命は W22 が前提にする W12 の契約） | – |
| delegate の field | `FnPtr<F>` | W22・W21 Phase 2 |
| enum | 各要素の `const NAME: T`（T は基底の型） | – |
| 整数の定数 | `const NAME: T` | – |
| `CLSID_*` の GUID の定数 | `const NAME: string = "<GUID>"`（W25 の `Com.create` が `const` の文字列を取る）。Phase 2 | W25 |
| `Windows.Win32.System.Com.IUnknown`（IID `00000000-0000-0000-C000-000000000046`。winmd では自分の 3 つの MethodDef を持つ TypeDef） | 生成しない。参照はすべて W25 の組み込みの `Com.IUnknown` に写し、その 3 つのメソッドを派生の interface のスロットに数えない（数えると全スロットが 3 ずれる）。名前ではなく IID で見分ける | W25 |
| COM の interface（`[Guid]`・InterfaceImpl・メソッドの並び） | `extern interface I : <基底> "<IID>" { … }`。最後の `[ComOutPtr]`・`[RetVal]` の interface は `Result<J, i32>`、`[Optional]` の interface は `Maybe<ref J>`、`REFIID riid` と `[ComOutPtr] void **` は `Com.Iid<Com.IUnknown>` と `Result<Com.IUnknown, i32>`（W25 の Phase 2 が出荷されていれば）。Phase 2 | W25 |
| メッセージの `lParam` が指す構造体（`NMHDR`・`MINMAXINFO`・`CREATESTRUCTW` などの表） | `extern view def read_<snake> :: i64 -> S`（と書き込み）。Phase 2 | W24 |

- 生成した宣言に `@trusted` を付けない（E15。決定事項 D4）。ファイルの先頭に `TRUSTED_NOTE` と同じ趣旨の行を置く。

### 5. 生成しないもの（`// skipped` と `W2002`。Phase 1）

推測で別の型に写さず、宣言の位置に `// skipped <名前>: <理由>` を書いて `W2002`（既存の `bindgen_skipped_declaration`）を出す。

| 対象 | 理由の文（案） |
| --- | --- |
| ANSI の関数（`PSTR`・`PCSTR` を取る `…A`） | `ANSI variant; use the W function` |
| union と、union の field を持つ構造体（明示の FieldLayout） | `union (no union layout in Tsuzuri)` |
| x64 と ARM64 で配置か存在が違う宣言（`[SupportedArchitecture]`） | `architecture-specific layout` |
| 可変長引数、値で返す構造体、値で渡す構造体（[W36](W36-c-layout-by-value.md) が入る前。入った後は、W36 が対応する target では `ref` の無い `@c_layout` record に写す） | `by-value struct` など |
| `INVALID_HANDLE_VALUE`（-1）を失敗の値に持つハンドルの結果 | `invalid handle value -1 is not representable` |
| `[NullNullTerminated]`・`[MemorySize]` の buffer、`[NativeArrayInfo]` の無いポインター | `pointer without a length` |
| 文字列の定数 | `string constant`（`ZString` の定数の形が決まるまで） |
| 前提のチケットの型が無い宣言 | `needs <W番号>`（S4） |

### 6. 決定性と出力の保護（Phase 1）

- 各ファイルの先頭: `MARKER`、`// winmd: <ファイル名> sha256=<16 進>`、`// api: <一覧のファイル名> sha256=<16 進>`、`// target: windows x86_64 aarch64`、`TRUSTED_NOTE` の趣旨の行。絶対パス・日時を入れない。
- 宣言の並びは winmd の表の順ではなく、名前空間ごとに種類（定数 → enum → ハンドル → 構造体 → コールバック → interface → 関数）と名前のバイト順で決める（`BTreeMap`）。同じ入力から同じバイト列。
- `MARKER` で始まるファイルだけを上書きし、それ以外は `E2003`（`bindgen_output_not_generated`）。一覧から外れて生成しなくなったモジュールの古いファイル（`MARKER` で始まるもの）は消す。

### 7. 読み取り（`src/winmd.rs`。Phase 1）

- PE のヘッダー → CLI ヘッダー（データディレクトリ 14） → メタデータのルート（`BSJB`） → ストリーム `#~`・`#Strings`・`#Blob`・`#GUID`。
- `#~` のヒープの大きさの印と行の数から、ECMA-335 II.22 のすべての表（0x00〜0x2C）の行の大きさと coded index の幅を求める（使わない表も、後ろの表の位置を求めるために大きさを知る）。使う表は Module・TypeRef・TypeDef・Field・MethodDef・Param・InterfaceImpl・MemberRef・Constant・CustomAttribute・ClassLayout・FieldLayout・ModuleRef・TypeSpec・ImplMap・NestedClass。
- 署名（II.23.2）: メソッド・field の署名と型の符号化（`ELEMENT_TYPE_*`、`PTR`、`VALUETYPE`・`CLASS` の TypeDefOrRef、`ARRAY`・`SZARRAY`）。カスタム属性（II.23.3）: prolog `0x0001`、構築子の署名による固定引数、名前付きの引数。win32metadata の属性（`NativeTypedefAttribute`・`RAIIFreeAttribute`・`NativeArrayInfoAttribute`・`ConstAttribute`・`ComOutPtrAttribute`・`SupportedArchitectureAttribute`・`GuidAttribute` など）は完全な名前で照合する（名前と引数の並びは手順 1 で本物の winmd の CustomAttribute 表から確かめる）。
- 安全: すべての読み出しは範囲を検査して `Result` を返す（`unsafe` なし）。ファイルは 256 MiB まで（`bindgen::MAX_AST_BYTES` と同じ）、署名の入れ子は 32 まで、行の番号は表の行の数を超えない。違反は `E2002`（kind 案 `winmd_unreadable`、位置は入力のファイル）。

### 8. Phase 2: 公式パッケージ

- このリポジトリと同じ所有者の別の git リポジトリ（名前は D9 で決める）。ルートに `Tsuzuri.toml`（`name = "win32"`、`namespace = "Win32"`、版）、`api.txt`（GUI の核の一覧）、生成したモジュール、出どころ（winmd の版と SHA-256、生成に使った `tsuzuri` の版）とライセンスの表示（着手条件の記録に従う）を書いた README。
- GUI の核: wWinMain を持つ C のアプリと同じことに要る宣言（窓・メッセージ・GDI の描画・タイマー・DPI・コモンコントロール・ファイルダイアログ・COM の初期化）。正確な一覧は手順 1 の計測（S3）で決め、記録する。それ以外の API は、利用者が `tsuzuri bindgen --winmd` で自分のプロジェクトに生成する。
- 生成はそのリポジトリの CI が、記録した版の `tsuzuri` と winmd で行い、生成物に差が出ないこと（`git diff --exit-code`）と、Windows で小さな GUI のアプリ（W06 の基盤の形）が `check`・`build`・実行できることを確かめる。
- 利用: アプリのマニフェストに `win32 = { git = "https://…", rev = "<40 桁>", capabilities = ["ffi"] }`（権限のポリシーを有効にするとき）。`[native]` は要らない（W17 の `@link`）。`tsuzuri publish` の条件（`[native]` なし）も満たす。

### 9. Phase 3: ルートが依存の `extern` を信頼する印（決定事項 D5）

- ルートのマニフェストの直接の依存の項目に `trusted = true`（`native = true` と同じく、ルートが 1 つずつ書く。依存の依存は自分では書けない）。
- 意味: その依存が宣言した `@trusted` のない `extern`（関数・`extern view`・`extern interface`）について、`tsuzuri audit` は `W1010` を出さず、`extern` の行の `trusted` を `"dependency"`（text は `trusted (dependency)`）にする。`--warn untrusted-extern`（ルートの宣言だけ）と `@trusted` の性質の効果（E15 の Phase 4）は変えない。`tz-audit/1` には値を足すだけ。
- 依存の版（`rev`・`version`）を変えたとき、印は残る。印は「この出どころの公開者の確認を受け入れる」ことで、`audit` の報告は版を表示し続ける。

## 設計

### 置き場

| ファイル | 内容 |
| --- | --- |
| `src/winmd.rs`（新規、`pub mod winmd`） | `Metadata::read(&[u8]) -> Result<Metadata, WinmdError>`、表の行の型（`TypeDef`・`MethodDef`・`Param`・`ImplMap`・`CustomAttribute` など）、署名と属性の解読。写像を知らない |
| `src/bindgen_winmd.rs`（新規） | 許可の一覧の読み取り、閉包、写像（仕様 4）、名前の変換（`src/bindgen.rs` の関数を共有する）、モジュールの書き出し、`// skipped` |
| `src/bindgen_driver.rs` | `--winmd` の経路（ファイルの読み込み、`E2002`・`E2003`、出力の保護と古いファイルの削除） |
| `src/main.rs` | `bindgen` の引数の解析（`--winmd`・`--api`）、HELP、`rejects_ambiguous_or_unused_arguments` |
| `src/diagnostic_kinds.rs` | `bindgen_unknown_api`（`E2000`）・`bindgen_api_limit`（`E1017`）・`winmd_unreadable`・`bindgen_ambiguous_module`（`E2002`） |

### テストの入力（`tests/fixtures/winmd/`）

- `Fixture.cs`: win32metadata の属性の型（同じ完全な名前）を自分で定義し、表のすべての行を 1 つ以上含む小さな API を書く（DllImport と SetLastError の関数、`PCWSTR` と `[Optional]`、`[Out]`、NativeArrayInfo、pack 付きの構造体、RAIIFree のハンドル、delegate、enum、定数、IID `00000000-0000-0000-C000-000000000046` の `IUnknown` とそれを基底にする `[Guid]` の COM の interface、union、ANSI の関数、`SupportedArchitecture` の違う構造体）。
- `Fixture.winmd`: `Fixture.csproj` を `dotnet build` した出力（数 KB）をコミットし、テストが SHA-256 を照合する（作り直しは README の手順。.NET SDK は作り直す人だけが要る）。C# のコンパイラが作るメタデータは、読み取りの独立した参照になる（GUIDE-LITE §2 規則 10）。
- `api.txt` と `expected/**.tz`: 期待の出力を手で書く（コンパイラの出力を写さない）。

### 採らなかった案

| 案 | 採らなかった理由 |
| --- | --- |
| winmd を別の前処理で JSON にしてから読む（.NET の `System.Reflection.Metadata` の小さな道具、または第三者の JSON の写し） | 生成に .NET SDK か第三者のデータの版と利用条件が加わり、利用者が自分で生成できなくなる。JSON は winmd より大きく、版のずれも生む。ECMA-335 の読み取りは表・署名・属性の 3 つで、範囲を検査する Rust で書ける |
| 生成器をこのリポジトリの保守の道具だけにする（`tsuzuri` に入れない） | 依存のモジュールはすべて型検査されるので（現状）、公式パッケージは核に絞るしかない。核にない API を使う利用者は自分で生成できなければ手で書くことになる。CsWin32 と同じく、利用者が一覧を書いて生成する形が要る |
| win32metadata の全体を 1 つの公式パッケージにする | 毎回の `check` で数万の宣言を型検査する（現状の目安）。モジュールを分けても依存のモジュールはすべて検査される |
| std の `Win32` にする | GUI の非目標（strategy.md）、D-59（C の順の引数を std に入れるには 5 つ目の例外が要る）、std はコンパイラに埋め込まれ Windows 以外でも配られる |
| コンパイラに依存のモジュールの遅延の読み込みを足す | 「すべてのモジュールを検査する」規則（docs/language.md の「1 ファイル = 1 モジュール」）を変える大きな変更で、このチケットの範囲を出る |
| 生成器が `@trusted` を付ける／生成したファイルの印で `W1010` を消す | `@trusted` は人が確かめた印（E15）で、メタデータは返したハンドルの所有やコールバックの寿命を表さない。ファイルの中の印はパッケージの自己申告で、信頼の根拠にならない（D5 はルートが決める） |

## 前提とする他チケットのインターフェース

- [W13](W13-extern-ref-mut-and-mutable-buffers.md): `ref mut T`・`ref mut [T]`・`Buffer::{I16U, I32, I32U}`・`@count`。[W15](W15-abi-nullable-handles.md): `Maybe<H>`・`Maybe<ref R>`・`Maybe<ref ZString>`。[W16](W16-last-error-attribute.md): `@last_error` と結果の組の型 `R * i32u`。[W17](W17-link-attribute-dllimport.md): `@link("name")`（git・registry の依存からも使える）。[W18](W18-copy-extern-type.md): `extern type copy`・`HandleKind::Copy`。[W19](W19-thread-bound-handles.md): `extern type local`。[W20](W20-zstring.md): `ZString`・`ref ZString`。[W21](W21-c-layout-records.md): `@c_layout`・`pack`・固定長の配列の field（Phase 2 で `FnPtr` の field）。[W22](W22-fnptr-values.md): `FnPtr<F>`。[W24](W24-extern-view.md): `extern view` の宣言の形。[W25](W25-extern-interface-com.md): `extern interface`、`Result<J, i32>`、`Com.create` の `const` の CLSID、`Com.Iid<I>`、連鎖の中の同じ名前の `E1001`。
- [W14](W14-extern-multiple-declarations.md): 利用者が同じ symbol を別の型で宣言しても衝突しない（生成物と手書きの宣言が並ぶ）。
- [W23](W23-anchor-state.md)（Phase 2）: `Anchor.create`・`Anchor.token`・`Anchor.read`・`Anchor.update`。公式パッケージの例（ウィンドウプロシージャから `GWLP_USERDATA` の鍵で窓の状態に届く書き方）に使う。生成器の写像には使わない。
- [W01](W01-callback-extern-temporary-string.md): コールバックを取る `extern` に一時値を渡す呼び出しが正しく下がる。
- [W06](W06-windows-gui-test-harness.md): 窓を出して自分で閉じる検査（早見の完了の見分け方、公式パッケージの CI）。

## 他チケットへ提供するインターフェース

- なし（後続はない）。`tsuzuri::winmd::Metadata` は、将来の WinRT の生成や別の名前空間の生成が再利用できる形にしておく（写像を持たない）。

## 実装手順

### Phase 1

1. **変更**: なし（ブランチ `feat/w27-winmd-bindgen`、`target/scratch/w27/`）。**内容**: `node scripts/repo-kb.mjs brief W27`。着手条件のライセンスの記録。本物の winmd の版と SHA-256、CustomAttribute 表に現れる属性の名前と引数の並び、ImplMap の ModuleRef の名前の一覧を下書きで数える。`api-ms-win-*` の名前ごとに、同梱の MinGW（`-l <名前>`）と MSVC の SDK でリンクできる写し先を確かめて表にする。早見の一覧の宣言を手で書いたモジュールで `check` の時間を測り、GUI の核の大きさの見当を付ける（S3）。**確認**: 記録をこのチケットに書いた。
2. **変更**: `src/winmd.rs`、`tests/fixtures/winmd/Fixture.cs`・`Fixture.csproj`・`Fixture.winmd`。**内容**: 仕様 7。**確認**: `tests/bindgen_winmd.rs` の `reads_the_fixture_tables`・`decodes_signatures_and_attributes`・`rejects_truncated_input`（切り詰めた・壊した入力が `E2002` でパニックしない。1 バイトずつ切った全長で回す）。
3. **変更**: `src/bindgen_winmd.rs`。**内容**: 許可の一覧と閉包（仕様 2）。**確認**: 閉包の検査（関数 1 つから field の構造体とハンドルが足される、定数は足されない、上限で `E1017`）。
4. **変更**: `src/bindgen_winmd.rs`。**内容**: 写像（仕様 4 の Phase 1 の行）と `// skipped`（仕様 5）、名前（仕様 3）。**確認**: `expected/**.tz` とのバイトの一致、`W2002` の件数、出力を `tsuzuri check` が通す。
5. **変更**: `src/bindgen_driver.rs`・`src/main.rs`・`src/diagnostic_kinds.rs`。**内容**: 仕様 1・6（引数、保護、古いファイルの削除）。**確認**: CLI の検査（`tests/bindgen_winmd.rs` の子プロセス。手書きのファイルへの出力は `E2003`、2 回の生成で同じバイト列、一覧から外したモジュールのファイルが消える）。`rejects_ambiguous_or_unused_arguments`。
6. **変更**: `tests/bindgen_winmd.mjs`。**内容**: 本物の winmd を引数で渡したときだけ動く検査（早見の一覧で生成 → `check` → Windows なら W06 の形で窓を出して閉じる）。**確認**: 手元で実行して結果をこのチケットに記録する（CI では動かさない。winmd をリポジトリに入れない）。
7. **変更**: 文書。**確認**: T2、`node scripts/check-docs.mjs <変更したページ>`、`node scripts/check-cli-docs.mjs`（新しいフラグ）。PR に `ci:full`（Windows の段を動かす）。

### Phase 2・3

- Phase 2: COM の interface の写像 → RAIIFree の包み → `extern view` の表 → 公式パッケージのリポジトリ（D9 の承認の後に作る）と CI。Phase 3: `src/package.rs` の `Dependency::trusted`、`src/driver.rs` の読み込み、`src/capabilities.rs` の `untrusted_externs` と報告、`tests/audit.rs`・`tests/packages.rs`。

## テスト計画

| テスト | 内容 | 期待 |
| --- | --- | --- |
| `reads_the_fixture_tables` | `Fixture.winmd` の TypeDef・MethodDef・Param・ImplMap・ClassLayout の行 | `Fixture.cs` から手で数えた値 |
| `decodes_signatures_and_attributes` | 署名の型、`NativeArrayInfo` の `CountParamIndex`、`RAIIFree` の関数名、`Guid` の IID | 手で書いた値 |
| `rejects_truncated_input` | 1 バイトずつ切り詰めた入力と、行の数・オフセットを壊した入力 | すべて `E2002`、パニックなし |
| `generates_the_fixture_modules` | `api.txt` から生成 | `expected/**.tz` とバイトで一致、`W2002` の件数と理由 |
| `generated_modules_type_check` | 生成物を置いたプロジェクトの `check` | 成功 |
| `generation_is_deterministic` | 2 回の生成、一覧の行の順の入れ替え | 同じバイト列 |
| `protects_hand_written_files` | `MARKER` のないファイルへの出力 | `E2003` |
| `rejects_bad_arguments` | ヘッダーと `--winmd` の両方、`--api` なし、知らない名前 | `E2000` |
| `tests/bindgen_winmd.mjs`（任意） | 本物の winmd と早見の一覧 | 生成・`check` が成功、Windows で窓を出して閉じる |

- Phase 3: `tests/audit.rs` に、`trusted = true` の依存の `extern` が `trusted (dependency)` になり `W1010` が出ないこと、印のない依存と依存の依存は今どおり `W1010`、`--warn untrusted-extern` が変わらないこと。`tests/packages.rs` に、依存の依存が書いた `trusted = true` を拒むこと（`native = true` と同じ `E2000`）。

## ドキュメント

- `_tsuzuri/language-reference/compiler/native-interop.md`: 新しい節「win32metadata からの生成」（コマンド、一覧、写像の表、生成しないもの、公式パッケージの使い方、`@trusted` を付けない理由と Phase 3 の印）。
- `_tsuzuri/language-reference/compiler/option.md` と `README.md` の CLI の表（`--winmd`・`--api`）。`docs/language.md` の「C ヘッダーからの生成」の後に小節。
- `_tsuzuri/language-reference/compiler/diagnostics.md` と `docs/language.md` の診断の表（新しい kind）（kind の表は `<!-- generated:diagnostic-kinds -->` の生成の部分なので手で書かず、`src/diagnostic_kinds.rs` に登録してから `node scripts/gen-docs.mjs`）。Phase 3 は `docs/language.md` の「権限（E15）」の段落と `docs/stability.md`（マニフェストのキーの追加）。
- `docs/architecture.md`: `src/winmd.rs` の構造と上限。

## 受け入れ条件

- [x] 着手条件のライセンスの記録がこのチケットにある。
- [x] 生成器を使わないプログラムの IR・object・header・診断が変わらない（`tests/fixtures/*`・`examples/*` の `--emit llvm` と `check --json` を着手前と比べた）。Phase 3 では、`trusted = true` を書かないプロジェクトの `tsuzuri audit` の text と JSON が着手前と 1 byte も違わない。
- [x] Phase 1 の仕様 1〜7 のとおりに動き、`tests/bindgen_winmd.rs` が通る（`running 10 tests` を確かめた）。
- [x] 切り詰めた・壊した入力でパニックせず、`unsafe` と新しい crate を使っていない。
- [x] 生成が決定的で、手書きのファイルを上書きしない。
- [x] C のヘッダーからの `tsuzuri bindgen` の出力と診断が変わらない（`tests/bindgen.rs`・`node tests/bindgen.mjs`）。
- [x] 本物の winmd での `tests/bindgen_winmd.mjs` の結果（版・SHA-256・生成した宣言と省いた宣言の数）をこのチケットに記録した。
- [x] `node scripts/check-cli-docs.mjs` と T2 が通る。PR に `ci:full` を付けた。

## 落とし穴

- **`IUnknown` を普通の interface として生成しない**: winmd の `IUnknown` は自分の `QueryInterface`・`AddRef`・`Release` を MethodDef として持つ。`extern interface IUnknown : Com.IUnknown` を出すと、それを基底にする全 interface のスロットが 3 ずれ、すべての呼び出しが別のメソッドに飛ぶ。IID で見分けて `Com.IUnknown` に写す。`IDispatch` などほかの基底は普通に生成する。テストの `Fixture.cs` にも同じ IID の `IUnknown` を置き、派生のスロットの番号を確かめる。
- **`BOOL` は `i32`**: `bool` にすると `GetMessageW` の `-1`（失敗）が真になる。
- **`LPARAM`・`WPARAM` の符号**: `LPARAM` は `LONG_PTR`（符号あり）、`WPARAM` は `UINT_PTR`（符号なし）。
- **`[Optional]` と NULL**: `[Optional]` の無いポインターに NULL を渡せる API もある（文書だけで許すもの）。メタデータに従い、推測で `Maybe` にしない。
- **ハンドルの所有**: メタデータの `RAIIFree` は型の性質で、関数ごとの所有ではない（`GetStockObject` の結果を `DeleteObject` してはいけない）。生の型を `copy` にし、包みは利用者が明示する。
- **ImplMap の名前**: 関数の名前と `EntryPoint` が違うことがある。リンク名は `EntryPoint` を使う。
- **api-set の DLL**: `api-ms-win-*` の名前は MinGW と MSVC で使える import library が違いうる。手順 1 の表で写す。
- **アーキテクチャ**: x64 と ARM64 で違う構造体を 1 つのソースに書けない。片方だけを生成しない（`// skipped`）。
- **予約名**: 生成の時点の `RESERVED_MODULES` を見る。W25 の `Com` のように、後から予約名が増えると生成物のモジュール名が `E1011` になるので、公式パッケージの CI が新しい `tsuzuri` で生成し直す。
- **一覧の閉包の大きさ**: 名前空間を丸ごと書くと大きくなる。上限は `E1017` で止める。

## 対象外

- WinRT（`Windows.winmd`、`HSTRING`、activation factory）、`Windows.Wdk`（ドライバー）の名前空間。
- C のヘッダーからの `tsuzuri bindgen` の LLP64 への対応（winmd の方が型の情報が多い）。
- union の配置、値で返す構造体（W36 の後の `extern def` と、W25 の Phase 3 の interface のメソッドを除く）、可変長引数。
- 公式パッケージの宣言に人が `@trusted` を付けていく作業と、宣言の上の安全な包み（GUI のフレームワーク。非目標）。
- 公式パッケージを std や同梱のツールチェーンに含めること。

## 決定事項

| ID | 決定 | 理由 | 状態 |
| --- | --- | --- | --- |
| D1 | 生成器は `tsuzuri bindgen --winmd FILE --api LIST -o DIR` として `tsuzuri` に入れる。フラグ `--winmd`・`--api` を D-55 に登録する | 依存のモジュールはすべて型検査されるので公式パッケージは核に絞るしかなく（現状）、それ以外の API は利用者が生成する（CsWin32 と同じ形）。既存の `tsuzuri bindgen` の約束（`MARKER`・`TRUSTED_NOTE`・`// skipped`・`W2002`・保護）をそのまま使える | 承認済み（2026-12-04 委任による決定。D-55 へ登録） |
| D2 | winmd は新しい crate なしの Rust（`src/winmd.rs`）で直接読む | 外部の道具（.NET）や第三者のデータに頼らず、利用者がどの OS でも生成できる。範囲を検査する読み取りで `unsafe` も要らない（「採らなかった案」） | 既定案（実装済み） |
| D3 | 配布の形: 本リポジトリ・Tsuzuri 配布物には `.winmd` および生成済み `win32` パッケージを同梱・再配布せず、生成器（`tsuzuri bindgen --winmd`）のみを本体に提供する | ライセンス確認結果（停止条件 S2: `Windows.Win32.winmd` はプロプライエタリな Windows SDK ライセンス `sdk_license.txt` 下にあり Apache-2.0 の本体リポジトリへ同梱・再配布不可）および M07 の 2026-12-04 改訂方針（OS SDK 宣言パッケージは言語本体から分離し独立ライブラリとして管理）と一致 | 決定済み（2026-12-04。S2 + M07 方針改訂に整合） |
| D4 | 生成した宣言に `@trusted` を付けず、ファイルの先頭で確認を促す | E15 の「人が確かめた印」。メタデータは所有と寿命の契約を表さない。`tsuzuri bindgen` の前例 | 既定案（実装済み） |
| D5 | `W1010` から外す印は、生成物の中ではなく、ルートの依存の項目の `trusted = true` にする（Phase 3） | 信頼はルートが直接の依存ごとに決める（`native = true`・`capabilities` と同じ）。ファイルの中の印は自己申告で根拠にならない。生成物にも手書きの FFI のパッケージにも同じく効く。E15 の `audit` の意味と D-55 のマニフェストのキーの改訂 | 承認済み（2026-12-04 委任による決定。D-55 へ登録・実装済み） |
| D6 | 写像の選択: `BOOL` は `i32`、ハンドルは既定で `copy`（表にあるものは `local`）、RAIIFree は明示の `Owned…` の包み、ANSI・union・アーキテクチャで違う宣言は省く。W36 完了に伴い値渡し `@c_layout` 構造体に対応し、NS07 完了に伴い `extern view` は `ExternAddr` を用いる | GUIDE §1 規則 2（推測で写さない）。メタデータが表さない所有を型に入れない。完了済みの W36・NS07 仕様と整合させる | 既定案（実装済み） |
| D7 | 出力は winmd の名前空間ごとのモジュールで、参照は `Win32` からの名前空間の道筋で書く。予約名は末尾に `_` | 名前空間の外側への補いは 2 段の道筋にも効き、同じ道筋のモジュールと名前空間が共存できる（現状の再現）ので、公式パッケージと利用者のプロジェクトのどちらの置き場でも同じ宣言に届く。4,096 個の上限に余裕がある | 既定案（実装済み） |
| D8 | テストの winmd は C# のソースから作った小さなファイルをコミットし、本物の winmd の検査は引数で渡したときだけ動かす | C# のコンパイラの出力は読み取りの独立した参照になる。本物の winmd は大きく、Windows SDK ライセンスによりリポジトリへ入れない | 既定案（実装済み） |
| D9 | 公式パッケージのリポジトリの名前・置き場・ライセンス | D3（S2 および M07 2026-12-04 改訂方針）により、本リポジトリのスコープ外へ分離（独立ライブラリ側で管理） | スコープ外（2026-12-04） |

## ライセンス確認記録（2026-12-04）

- **`microsoft/win32metadata` リポジトリ (`LICENSE`)**: MIT License（Copyright (c) Microsoft Corporation）。冒頭に DISCLAIMER: *「This repository does not change the licenses of the original SDK headers used to generate the metadata. Any such artifacts checked into this repository support metadata production only and do not imply a change of their original licenses.」* を記載。
- **NuGet `Microsoft.Windows.SDK.Win32Metadata` (`71.0.45-preview`)**: `.nuspec` は `<requireLicenseAcceptance>true</requireLicenseAcceptance>`・`<license type="file">sdk_license.txt</license>` を指定。同梱 `sdk_license.txt` は **MICROSOFT SOFTWARE LICENSE TERMS — MICROSOFT WINDOWS SOFTWARE DEVELOPMENT KIT (SDK) FOR WINDOWS 10** (`EULAID:WIN10SDK.RTM.AUG_2018_en-US`) であり、§1.a で Microsoft OS 向けプログラムの設計・開発・テスト用途を許諾する一方、§7 で第三者へのコピー公開 (`publish the software for others to copy`) を禁止している。
- **帰結**:
  - (a) 利用者が自身で取得した `Windows.Win32.winmd` を `tsuzuri bindgen --winmd` が読み込んでプロジェクト内に `.tz` モジュールを生成することは、§1.a およびパッケージ説明（*「intended to be used as the basis for generating language-specific projections」*）に合致する。
  - (b)(c) `.winmd` 本体および生成済み宣言パッケージを Apache-2.0 の本リポジトリ・配布物として同梱・再配布することは停止条件 S2 に該当し、M07 の 2026-12-04 改訂方針とも一致するため、本リポジトリでは生成器（Phase 1・2）および `trusted = true`（Phase 3）のみを実装し、公式パッケージ本体の配布はスコープ外とした。

## 実装と検証（2026-12-04）

- **実物 `Windows.Win32.winmd` 調査結果**:
  - 版: `Microsoft.Windows.SDK.Win32Metadata` `71.0.45-preview`（リポジトリには未コミット）
  - SHA-256: `b9e476a81e14060040804e4cf09b2973fc53a174befc7b3b670d4db72eef55af`
  - 規模: `TypeDefs=36,984`, `MethodDefs=70,262`, `Fields=245,817`, `CustomAttributes=151,689`, ユニーク `ImplMap` モジュール `368`（うち `api-ms-win-*` 73 種を確認し、同梱 MinGW `.def` との突き合わせに基づき `map_import_library` 写像表を実装）。
  - `PCWSTR` は `Windows.Win32.Foundation.PWSTR` + `ConstAttribute`、`LOGFONTW.lfFaceName` は ECMA-335 `ELEMENT_TYPE_ARRAY`（C# 出力フィクスチャーでは `FixedBufferAttribute`）、`HANDLE`/`HDC` は `InvalidHandleValue(-1)` と `0` の両方を保持、`FileOpenDialog` は空構造体 + `GuidAttribute` であることを確認し全パターンに対応。
- **実物 `tests/bindgen_winmd.mjs` 結果（Windows 11 x64）**:
  - 早見の 11 項目（`RegisterClassExW`, `CreateWindowExW`, `DefWindowProcW`, `GetMessageW`, `TranslateMessage`, `DispatchMessageW`, `PostQuitMessage`, `DestroyWindow`, `SetTimer`, `GetModuleHandleW`, `WM_*`）から生成: `files=16`, `externs=23`, `consts=486`, `skipped=0`。
  - `tsuzuri check` および Windows 実機での GUI ウィンドウ生成・`SetTimer`（20 ms）・`GetMessageW`・`DispatchMessageW`・`PostQuitMessage`・`DestroyWindow` が終了コード `0` で完走。
  - 追加確認（`PtInRect`, `LOGFONTW`, `NMHDR`, `MINMAXINFO`, `IShellItem`, `FileOpenDialog`）でも `extern view def read_nmhdr :: ExternAddr -> NMHDR`・`CLSID_FileOpenDialog`・値渡し `PtInRect`・固定長配列 `LOGFONTW` が生成され、`tsuzuri check` が終了コード `0` で通過。
- **テストとゲート**:
  - `cargo test --locked --test suite_ffi bindgen_winmd::`: 10 passed（`Fixture.winmd` SHA-256 `abe05064e236e0bc91615f09b4bfdec65300455db0890f856f1f27599af273fb` のテーブル照合、署名・属性解読、全バイト長切り詰め・`#~` 実ストリーム行数改ざん・破損属性 blob・非圧縮 `#-` ストリーム拒否、4 モジュール生成と型検査通過、決定性、閉包、`E2003` 保護・ケース無視ファイルシステム別名保持と不要ファイル削除、不正引数・不正名前空間・衝突・明示 ClassSize・未対応パッキングサイズ・要素数 1024 超過固定長配列・未対応 NativeArrayInfo・COM メソッド単位 `SupportedArchitecture`・COM `[In, Out]`・ハンドル戻り値コールバック・予約シンボル／接頭辞・不正 `@link` ライブラリ名拒否、スレッド束縛ハンドル `local` の借用引数と解放関数の所有消費・型検査通過、Phase 3 `trusted = true` の `audit` text/JSON・`W1010` 抑制・非ルート拒否 `E2000`）。
  - `cargo test --locked --test suite_ffi bindgen::`: 32 passed、`cargo test --locked --test suite_types audit::`: 7 passed。
