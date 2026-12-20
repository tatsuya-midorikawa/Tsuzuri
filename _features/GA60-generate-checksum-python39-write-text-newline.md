# GA60: `src/runtime/generate_checksum.py` が Python 3.9 で `Path.write_text(..., newline="\n")` により `TypeError` を起こす

| 項目 | 内容 |
| --- | --- |
| ID | GA60 |
| 分類 | 不具合（ツール・テストスクリプトの Python 互換性） |
| 優先度 | P3（macOS システム Python 3.9 環境で `tests/cpu_kernels.mjs` 等の生成物検証が失敗する。Linux CI の Python 3.12 や Python 3.10+ 環境では発生しない） |
| 規模 | S |
| 依存 | [PW07](../_perfs/_completed/PW07-wave7-general-mechanisms-for-functional-style-parity.md) |
| 後続 | – |
| 関連 | [PW07](../_perfs/_completed/PW07-wave7-general-mechanisms-for-functional-style-parity.md) |
| 親 | – |
| 状態 | todo |
| 起票 | 2026-12-21（PW07 Train 3 検証中に macOS システム `/usr/bin/python3` 3.9 上で再現） |
| 承認 | 不要（テスト・生成スクリプトの互換性修正。言語意味論および生成コードは不変） |
| 影響 | `src/runtime/generate_checksum.py` を Python 3.9 で実行する環境 |
| 主な影響ファイル | `src/runtime/generate_checksum.py` |
| 再現 | Python 3.9 環境で `node tests/cpu_kernels.mjs target/release/tsuzuri` を実行 |

## 現状

- `src/runtime/generate_checksum.py:696` が `Path.write_text(..., newline="\n")` を呼び出している。
- `Path.write_text` の `newline` 引数は Python 3.10 で追加されたため、macOS システム Python 3.9 環境では `TypeError: write_text() got an unexpected keyword argument 'newline'` で失敗する。

## 完了条件

- `path.open("w", encoding="utf-8", newline="\n")` を使うことで Python 3.9 以上で CRLF/LF 固定書き込みを保つ。
- Python 3.9 および CI の Python 3.10+ 環境で `node tests/cpu_kernels.mjs` が通過すること。
