# G94: Windows の MSVC の SDK で、`tsuzuri build` がランタイムの `getenv`・`strcat` に非推奨の警告を出す

| 項目 | 内容 |
| --- | --- |
| ID | G94 |
| 優先度 | P3（ビルドは成功し、実行結果も変わらない。利用者のビルドの出力に、利用者のコードと無関係な警告が毎回出る） |
| 規模 | S（警告の箇所の特定と、呼び出しの置き換えか、ランタイムのコンパイルに限った定義の追加） |
| 依存 | – |
| 後続 | – |
| 関連 | [G87](G87-net-pr26-keepalive-flaky-on-linux-x64-ci.md)（作業中に発見） |
| 状態 | todo |
| 起票 | 2026-12-10（バッチトレイン 13 の G87 の手元の検証で発見。G87 と無関係なので、分離して起票） |
| 承認 | 不要（ランタイムの動作は変えない） |
| 主な影響ファイル | `src/runtime/`（`getenv`・`strcat` の呼び出し箇所）, `src/` のランタイムのコンパイルの引数, `tests/windows.rs` |

## 現状

- 再現（報告による。起票の時点で、警告の全文と箇所は記録していない）: win32-x64、MSVC 14.44 と Windows SDK 10.0.26100、clang 22.1.8。tzroutine を使うプログラムを `target/debug/tsuzuri.exe build <project>` でビルドすると、インライン展開された `runtime.c` の `getenv` と `strcat` の呼び出しに、`-Wdeprecated-declarations` の警告が 6 件出る。ビルドは成功する。
- MSVC の CRT は、`_CRT_SECURE_NO_WARNINGS` が無いと、これらの関数を非推奨として宣言する。MinGW の toolchain で出るかは確かめていない。

## 進め方

1. 警告の全文と、`src/runtime/` の該当の呼び出し箇所を記録する。MSVC と MinGW、`-O0` と `-O3` で出るかを確かめる。
2. 直し方を決める。候補: ランタイムのコンパイルに `_CRT_SECURE_NO_WARNINGS` を定義する（呼び出しが安全であることを、箇所ごとに確かめた後でだけ採る）。長さを検査する形に呼び出しを置き換える。
3. ランタイムのビルドが、Windows の MSVC で警告なしになることを、`tests/windows.rs` か `tests/windows.mjs` の既存の検査に足して固定する。

## 受け入れ条件

- [ ] 警告の箇所と条件を、このチケットに記録している。
- [ ] Windows の MSVC で、ランタイムを含むビルドが警告を出さない（検査で固定）。
- [ ] ほかのホストのビルドと実行結果が変わらない。

## 対象外

- 利用者の `extern` の C コードへの警告。
