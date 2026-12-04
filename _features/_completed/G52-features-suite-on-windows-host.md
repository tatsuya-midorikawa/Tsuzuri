# G52: `tests/features.mjs` の全スイート実行が Windows ホストで `debug_output` と `stdlib` の検査で失敗する

| 項目 | 内容 |
| --- | --- |
| ID | G52 |
| 優先度 | P3（CI は緑のまま。`windows.yml` は `features.mjs` のスイートを名前で選んで実行し、この 2 つを選んでいない。Windows の開発機で T2 の `node tests/features.mjs target/debug/tsuzuri` を引数なしで実行すると、最初の失敗で全体が止まり、後続のスイートを 1 つずつ指定して実行し直す必要がある） |
| 規模 | S（`tests/features.mjs` の 2 か所） |
| 依存 | – |
| 後続 | – |
| 状態 | done（2026-12-04） |
| 起票 | 2026-12-03（[PB15](../../_perfs/_completed/PB15-deduplicate-identical-generated-functions.md) のローカル検証で発見。Windows 11 x64、LLVM/Clang 22.1.8、`lld-link`。基準コンパイラ（`main` の `8e7debc0` の dev ビルド）でも同じ 2 か所で失敗し、生成 IR は PB15 の前後で byte 単位で同一なので、PB15 とは無関係） |
| 承認 | 不要（テストの移植性の修正。コンパイラ・生成コード・診断は変えない） |
| 改善する劣位 | 開発速度: Windows ホストで `tests/features.mjs` の全スイートを 1 回の実行で確かめられない |
| 手本にする既存実装 | `tests/features.mjs` の `executableSuffix`（`process.platform === "win32" ? ".exe" : ""`）と、それを使うほかの native 実行の検査 |
| 主な影響ファイル | `tests/features.mjs` |

## 観測

Windows 11 x64 で `node tests/features.mjs target/debug/tsuzuri <スイート名>` を 98 スイートについて 1 つずつ実行すると、次の 2 つだけが失敗する。

1. `debug_output`: `debugOutputChecks` が `join(directory, "debug-0")` を `-o` に渡して実行ファイルを作り、同じパスを `execute` で起動する。拡張子がないので `spawnSync … ENOENT` になる。

   ```text
   Error: spawnSync C:\Users\…\Temp\tsuzuri-debug-output-…\debug-0 ENOENT
       at debugOutputChecks (tests/features.mjs)
   ```

2. `stdlib`: `inspect` の正規表現 `^define internal i64 @tz\.builtin\.unreachable\.i64\(i8 %unit\) noreturn nounwind \{` が 0 件になる（`unreachable is defined once`、`0 !== 1`）。Windows の IR の定義は `… noreturn nounwind uwtable {` で、`uwtable` が正規表現にない。

引数なしの実行では、スイートの定義順で先にある `debug_output` の失敗で全体が終了する。

このほか、`sync_types` が 1 回だけ、検査がすべて通った後の一時ディレクトリの削除（`run` の `finally` の `rmSync`）で `EPERM, Permission denied` になった。ほかのビルドとテストを並行して動かしていた間のことで、単独の再実行は 2 回とも通った。終了した実行ファイルの解放が遅れる Windows では、削除の再試行（`rmSync` の `maxRetries`）がないと起きうる。

## 進め方

1. `debugOutputChecks` の出力パスに `executableSuffix` を付ける。
2. `stdlib` の `inspect` の `unreachable` の正規表現で、`nounwind` と `{` の間の `uwtable` を任意にする（同じ `inspect` の `Math.zero`・`Math.identity_f64` の正規表現は属性の列を見ていないので、そのままで合う）。
3. 一時ディレクトリの削除に再試行（`maxRetries`・`retryDelay`）を付ける。
4. Windows ホストで `node tests/features.mjs target/debug/tsuzuri` を引数なしで実行し、ほかに Windows だけの失敗が残っていないことを確かめる（この 2 つより後のスイートは、1 つずつの実行ではすべて通っている）。

## 受け入れ条件

- [x] Windows x64 のホストで `node tests/features.mjs target/debug/tsuzuri debug_output` と `… stdlib` が通る。
- [x] Windows x64 のホストで引数なしの `node tests/features.mjs target/debug/tsuzuri` が最後まで通る。
- [x] macOS・Linux の結果が変わらない（`ci.yml` の `suites`）。

## 実装と検証（2026-12-04）

- `tests/features.mjs`:
  - `debugOutputChecks` の 3 つの native 出力パス（`debug-*`・`parallel-*`・`short-*`）に `executableSuffix` を付与。
  - `stdlib` の `inspect` における `unreachable` 検査正規表現を `noreturn nounwind(?: uwtable)? \{` へ変更。
  - 一時ディレクトリ削除を `removeDirectory`（`rmSync(..., { recursive: true, force: true, maxRetries: 10, retryDelay: 50 })`）へ統一。
- Windows x64 ホストで `node tests/features.mjs target/debug/tsuzuri debug_output`・`stdlib` および引数なしの全スイート実行が最後まで通過（`features: 28058 cases passed`）することを確認。

## 対象外

- `windows.yml` が実行する `features.mjs` のスイートの選択の見直し（CI の時間との兼ね合いなので、必要なら別に決める）。
