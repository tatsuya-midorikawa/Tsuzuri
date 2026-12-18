# GA54: Windows（MSVC）の `tsuzuri run` が、リンカーの「Creating library … artifact.lib and object … artifact.exp」の行を標準エラーに出す

| 項目 | 内容 |
| --- | --- |
| ID | GA54 |
| 分類 | 不具合（CLI の出力） |
| 優先度 | P3（プログラムの出力に、利用者が書いていない行が混ざる。終了コードと標準出力は正しい） |
| 規模 | S（原因の特定を含む） |
| 依存 | [PW08](../_perfs/_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md) |
| 後続 | [PW10](../_perfs/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md) |
| 関連 | [GA32](_completed/GA32-two-parameter-lambda-calling-debug-print-fails-with-e1015.md)（そのテストの CI で見つけた） |
| 親 | [PW10](../_perfs/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md) |
| 状態 | todo |
| 起票 | 2026-12-18（PR #342 の CI（`windows.yml` の win32-x64 tests-2）で、GA32 のテストが比べた `tsuzuri run` の標準エラーに、この行が入っていた。Wave 8 の変更は Windows のリンクに触れていない。原因は調べていない） |
| 承認 | 不要 |
| 影響 | Windows（MSVC）で `tsuzuri run` を使うすべての利用者（条件は手順 1 で確かめる） |
| 主な影響ファイル | 手順 1 で決める（Windows のリンクの呼び出し） |
| 再現 | 「現状」を参照 |

## 現状

- PR #342 の CI（run 50235905131、ジョブ `Windows MSVC (win32-x64, tests-2)`）で、`tests/parameter_conventions.rs` の `open_value_expressions_are_lent_to_reference_parameters` が `tsuzuri run --no-cache -O0 Main.tz` の標準エラーを比べたところ、プログラムの `Debug.print` の出力の後に次の行がありました。

```text
Creating library C:\Users\runneradmin\AppData\Local\Temp\.tsuzuri-6512-1\.tsuzuri-6512-2\artifact.lib and object C:\Users\runneradmin\AppData\Local\Temp\.tsuzuri-6512-1\.tsuzuri-6512-2\artifact.exp
```

- MSVC の `link.exe` は、実行ファイルがシンボルを export するときに、この行を出します。`tsuzuri run` は、それを標準エラーへ渡しています。
- ほかのテストは `tsuzuri run` の標準エラーを比べないので、どのプログラムで出るのか（すべての実行ファイルか、export を持つ実行ファイルだけか）は分かっていません。GA32 のテストは、この行を除いて比べるようにしました。

## 進め方

1. Windows で、`tsuzuri run` と `tsuzuri build` がこの行を出す条件と、実行ファイルが export するシンボルを確かめる。
2. 実行ファイルに export が要らなければ、export をなくす。要るときは、import library を作らない（`/NOIMPLIB`・`/NOEXP`）か、成功したリンクの出力を利用者へ渡さない。
3. GA32 のテストから、この行を除く処理を外す。確認: Windows の CI の `cargo nextest run --locked --test suite_ownership parameter_conventions::`。

## 受け入れ条件

- [ ] Windows の `tsuzuri run` の標準エラーに、成功したリンクの行が出ない。
- [ ] `open_value_expressions_are_lent_to_reference_parameters` が、標準エラーをそのまま比べて Windows の CI で通る。
