# GA61: `benchmarks/run-apps.mjs` の `assertStrictFloatIR` が Homebrew LLVM 23.1.7 の `<2 x double>` `fdiv` 出力で失敗する

| 項目 | 内容 |
| --- | --- |
| ID | GA61 |
| 分類 | 不具合（ベンチマーク検証スクリプトの LLVM バージョン追従） |
| 優先度 | P3（回避策は `TSUZURI_CLANG=/usr/bin/clang` の指定。Apple clang 21.0.0 では通過する） |
| 規模 | S |
| 依存 | [PW07](../_perfs/_completed/PW07-wave7-general-mechanisms-for-functional-style-parity.md) |
| 後続 | – |
| 関連 | [PW07](../_perfs/_completed/PW07-wave7-general-mechanisms-for-functional-style-parity.md) |
| 親 | – |
| 状態 | todo |
| 起票 | 2026-12-21（PW07 Train 3 計測中に Apple M3 + Homebrew clang 23.1.7 環境で再現） |
| 承認 | 不要（ベンチマーク検査スクリプトの修正。生成コードの IEEE 754 厳密性は維持する） |
| 影響 | LLVM 23 以降の Clang を `TSUZURI_CLANG` に指定した `benchmarks/run-apps.mjs` 実行 |
| 主な影響ファイル | `benchmarks/run-apps.mjs` |
| 再現 | Homebrew LLVM 23.1.7 環境で `node benchmarks/run-apps.mjs target/release/tsuzuri --languages tsuzuri` を実行 |

## 現状

- Homebrew LLVM 23.1.7 で `benchmarks/run-apps.mjs` を実行すると、`assertStrictFloatIR` が `<2 x double>` に対する厳密 IEEE 754 ベクトル `fdiv`（fast-math フラグなし）を許容せず失敗する。
- `TSUZURI_CLANG=/usr/bin/clang`（Apple clang 21.0.0）を指定すると全 11 種目で通過する。

## 完了条件

- LLVM 23.1.7 が生成する `<2 x double>` `fdiv` が fast-math / reassociation を含まない厳密 IEEE 754 命令であることを確認した上で、`assertStrictFloatIR` のパターンを修正する。
- `TSUZURI_CLANG=/usr/bin/clang` および Homebrew LLVM 23.1.7 の双方で `benchmarks/run-apps.mjs` が通過すること。
