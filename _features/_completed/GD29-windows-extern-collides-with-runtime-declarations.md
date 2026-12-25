# GD29: Windows 向けで、`GetStdHandle`・`WriteFile`・`RaiseFailFastException` などを `@link("kernel32")` 付きの `extern` で宣言して使うと、ビルドが `invalid redefinition` で失敗する

| 項目 | 内容 |
| --- | --- |
| ID | GD29 |
| 分類 | 不具合（正しいプログラムをビルドできない。LLVM IR の宣言の重複） |
| 優先度 | P1（コンソールやデバッグ出力でよく使う Win32 の関数を、文書のとおりに宣言すると必ず失敗する。`check` は通り、エラーは clang の内部のメッセージなので、直し方が分からない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW16](../../_perfs/_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) |
| 関連 | D12・W04・W07・W14・W17・W32 |
| 親 | [PW16](../../_perfs/_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) |
| 状態 | done |
| 起票 | 2026-12-23（ランタイムが宣言する Win32 の関数と、利用者が宣言できる名前を突き合わせて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64 からのクロスコンパイル。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行しておらず、Windows では実行していない） |
| 承認 | 不要（仕様が受理すると決めている宣言を、ビルドできるようにする修正） |
| 影響 | `--target x86_64-pc-windows-msvc` と `aarch64-pc-windows-msvc` の `build`・`run`・`test`・`bench`。Windows のホストと MinGW では確かめていないが、同じ関数を通る |
| 主な影響ファイル | `src/llvm.rs`（`windows_abi`）, `src/llvm_traps.rs`（`ensure_windows_report_writer`）, `src/llvm/tests.rs`, `tests/windows.mjs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
@link("kernel32")
extern "RaiseFailFastException" def fail_fast :: i64 -> i64 -> i32u -> unit

export def divide :: i32 -> i32 -> i32 = \a b ->
    if a < 0 then fail_fast 0 0 1i32u
    a / b
```

- 実際の結果: `tsuzuri check Main.tz --target x86_64-pc-windows-msvc` は終了コード 0 です。次のコマンドは、Windows の SDK のない macOS でも失敗します。

```text
$ tsuzuri build Main.tz --target x86_64-pc-windows-msvc --emit object -o main.obj
error[E2002]: …
error: invalid redefinition of function 'RaiseFailFastException'
declare void @RaiseFailFastException(ptr, ptr, i32)
```

- 期待する結果と根拠: オブジェクトファイルができます。`docs/language/01-overview-and-declarations.md` の「リンク名」（1 つ目と 2 つ目）と「リンク入力」（3 つ目）の規則は次のとおりです。
  - 「LLVM IR の外部 `declare` 命令はシンボルごとに 1 行へ正規化され」
  - 「生成 IR や同梱ランタイムが内部で使用する予約 C シンボル名（`malloc`、`free`、`write` など）は `E1008` エラーとして拒否されます。」 下の表の 9 つの名前は拒否されず、使うと失敗します。
  - 「Windows ターゲットでは `@link("名前")` を持つシンボルの宣言は `declare dllimport` になります。」
- 起きる名前（どれも `@link("kernel32")` を付けて宣言し、到達する所で呼んだとき）:

| 名前 | 失敗する出力 |
| --- | --- |
| `RaiseFailFastException` | 実行ファイルと、トラップするコードを含むオブジェクト |
| `GetStdHandle`・`WriteFile`・`OutputDebugStringW`・`MultiByteToWideChar` | 実行ファイルと、トラップするコードを含み、`--trap-info` を付けたオブジェクト |
| `OutputDebugStringW`・`_get_osfhandle`・`_set_thread_local_invalid_parameter_handler` | `Debug.print` を使うオブジェクト（`--trap-info` は不要） |
| `SetThreadStackGuarantee`・`AddVectoredExceptionHandler` | 実行ファイル |

  実行ファイルは、macOS ではランタイムの C のコンパイルに Windows の SDK が要るので、その部分だけを空のオブジェクトに置き換え、プログラムの LLVM IR が同じエラーになることを確かめました。`GetTickCount` のような、ランタイムが宣言しない関数は失敗しません。`OutputDebugStringW` を `@link` なしで宣言した形も失敗しません。
- 原因（行番号は HEAD `53d32133` のもの）:
  - ランタイムの Win32 の宣言は、`src/llvm.rs` の `windows_abi`（555〜600 行）と、`src/llvm_traps.rs` の `ensure_windows_report_writer`（1172〜1188 行）が、`if !output.contains(declaration)` で足します。`declaration` は `declare ptr @GetStdHandle(i32)` のような決まった 1 行です。
  - 利用者の宣言は `src/llvm_imports.rs` の `extern_declare`（49〜77 行）が出力し、`declare dllimport i64 @GetStdHandle(i32)` のように、`dllimport` が付くか、ハンドルの型が `i64` になります。文字列が一致しないので、2 行目の `declare` が足されます。
  - 1 つのシンボルの宣言を 1 行にする `unique_declarations`（`src/llvm.rs:5495`）は、`windows_abi` より前に終わっています。
- 見つけ方: ランタイムが足す宣言の一覧と、`E1008` で拒否される名前の一覧（`src/abi.rs` の `RESERVED_HOST_SYMBOLS`）を比べました。モデルは使っていないので、付録はありません。

## 進め方

1. 宣言があるかどうかを、行の文字列ではなくシンボルの名前で判定します。
   - `src/llvm.rs` に、「`declared_symbol`（5254 行）が同じ名前を返す行が `output` になければ、宣言を足す」関数を作り、`windows_abi` の 3 つのループと最後の 1 つ、`ensure_windows_report_writer` のループをこれに置き換えます。
   - 利用者の宣言が残り、ランタイムの呼び出しも同じシンボルを使います。ランタイムの `call ptr @GetStdHandle(i32 -12)` と利用者の `declare dllimport i64 @GetStdHandle(i32)` のように型が違っても、LLVM の検証は通り、`ptr` と `i64` は Windows の x64 と arm64 で同じレジスターで渡ります。
2. 名前を予約して `E1008` で拒否する案は採りません。`GetStdHandle` や `OutputDebugStringW` を直接呼べなくなり、今動いている `@link` なしの宣言も壊れるためです。
3. 回帰テストを足します。
   - `src/llvm/tests.rs`: 表の 9 つの名前のそれぞれを `@link` 付きで宣言したプログラムに `windows_abi` を当て、`duplicate_declarations` が空であること。`Debug.print` の有無、トラップの報告の有無、`executable` の真と偽のすべての組み合わせで調べます。`PlatformScope::enter` で `x86_64-pc-windows-msvc` に入ってから IR を作ります。入らないと `dllimport` が付かず、修正の前でも通るテストになります。
   - `tests/windows.mjs`: `GetStdHandle` と `WriteFile` で `hello` を標準出力に書くプログラムを、`-O0` と `-O3` で実行すること。同じプログラムのゼロ除算のトラップの報告が、標準エラーに出ること。

1 の修正を試すと、9 つの名前のオブジェクトは、x86_64 と aarch64 の両方で、`--trap-info` の有無に関係なくビルドできました。`tests/fixtures/com_objects` の Windows 向けの IR は、修正の前後で同じでした。1 の規則を LLVM IR の複製に手で当てた `-O3` のアセンブリーでは、利用者の呼び出しもランタイムの呼び出しも `__imp_` の同じシンボルを通ります。

## 受け入れ条件

- [x] 再現プログラムの `--emit object` が、`x86_64-pc-windows-msvc` と `aarch64-pc-windows-msvc` の `-O0` と `-O3` で、終了コード 0 で終わる。
- [x] 表の 9 つの名前のそれぞれで、`windows_abi` の出力の `duplicate_declarations` が空になる（`executable` が真と偽の両方）。
- [ ] Windows で、`GetStdHandle` と `WriteFile` を宣言したプログラムが標準出力に書け、同じプログラムのトラップの報告が今と同じ文面で標準エラーに出る（`tests/windows.mjs` に回帰テストを追加済み。macOS 実行環境のため Windows CI で実行予定）。
- [x] これらの名前を宣言しないプログラムの IR は変わらない（既存の `windows_*` 単体テスト通過）。
- [x] `cargo test --locked --lib windows` が通る。

## 対象外

- `export def` の名前が、ランタイムの補助関数の名前と衝突する問題。宣言ではなく定義の重複で、判定する場所が違います（GD57）。
- Windows 以外のターゲットのランタイムの宣言。

## 実装と検証（2026-12-25）

- 実装:
  - `src/llvm.rs`: `declared_symbol` に基づいて重複宣言を抑止する `push_declaration_if_missing(output, declaration)` を追加し、`windows_abi` の 3 か所のランタイム宣言追加（`OutputDebugStringW`・`MultiByteToWideChar`・`GetStdHandle`・`_get_osfhandle`・`_set_thread_local_invalid_parameter_handler`・`RaiseFailFastException`・`AddVectoredExceptionHandler`・`SetThreadStackGuarantee`）を置換。
  - `src/llvm_traps.rs`: `ensure_windows_report_writer` の 4 つの Win32 宣言追加を `crate::llvm::push_declaration_if_missing` へ置換。
  - `src/llvm/tests.rs`: `gd29_windows_extern_deduplicates_runtime_declarations`（9 シンボル × `Debug.print` 有無 × `--trap-info` 有無 × `executable` 真偽の 72 通りで `dllimport` 保持と `duplicate_declarations` 空を検証）を追加。
  - `tests/windows.mjs`: `@link("kernel32")` の `GetStdHandle` / `WriteFile` で標準出力へ `hello\n` を書き、ゼロ除算トラップの報告を標準エラーへ出す回帰テスト（`-O0`・`-O3`）を追加。
- チケットから外れた判断:
  - macOS 環境では `tests/windows.mjs` が実行できないため（Windows ホスト必須）、`node --check tests/windows.mjs` と 4 つの MSVC クロスコンパイルおよび `cargo test --locked --lib windows` で検証した。実機実行は Windows CI（`ci:windows`）で実行予定。
- 更新した文書:
  - なし（既存仕様のとおりに動作させる修正）。
- 検証コマンドと結果:
  - `cargo fmt --all -- --check`: 通過
  - `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 通過
  - `node scripts/slot.mjs -- cargo test --locked --lib windows`: 通過（15 passed; 0 failed）
  - `x86_64-pc-windows-msvc` / `aarch64-pc-windows-msvc` × `-O0` / `-O3` の `--emit object --no-cache`: 4 通りすべて通過（`GD29 cross-compile OK`）
  - `node --check tests/windows.mjs`: 通過
- 変更したファイル:
  - `src/llvm.rs`
  - `src/llvm_traps.rs`
  - `src/llvm/tests.rs`
  - `tests/windows.mjs`
  - `_features/_completed/GD29-windows-extern-collides-with-runtime-declarations.md`
