# GA60: `src/runtime/generate_checksum.py` が Python 3.9 で `Path.write_text(..., newline="\n")` により `TypeError` を起こす

| 項目 | 内容 |
| --- | --- |
| ID | GA60 |
| 分類 | 不具合（ツール・テストスクリプトの Python 互換性） |
| 優先度 | P3（macOS システム Python 3.9 環境で `tests/cpu_kernels.mjs` 等の生成物検証が失敗する。Linux CI の Python 3.12 や Python 3.10+ 環境では発生しない） |
| 規模 | S |
| 依存 | [PW07](../../_perfs/_completed/PW07-wave7-general-mechanisms-for-functional-style-parity.md) |
| 後続 | – |
| 関連 | [PW07](../../_perfs/_completed/PW07-wave7-general-mechanisms-for-functional-style-parity.md) |
| 親 | – |
| 状態 | done |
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

## 実装と検証（2026-12-23）

### 変更内容

- `src/runtime/generate_checksum.py` の `main()` 直上に、`src/runtime/generate_utf.py` と同じパターンで LF 固定書き込みヘルパー `write_lf(path: Path, text: str) -> None`（`path.open("w", encoding="utf-8", newline="\n")`）を追加した。
- `main()` 内の 4 箇所の `.write_text(..., encoding="utf-8", newline="\n")`（`checksum_scalar.ll`、`checksum_v128.ll`、`checksum_cpu.ll`、`cpu.c`）をすべて `write_lf(out_dir / "...", ...)` に置き換えた。他のロジックおよび生成物は変更していない。
- 本チケットを `_features/_completed/` へ移動し、状態を `done` に更新し、`依存`・`関連` 行の `PW07` 相対リンクを `../../_perfs/_completed/...` へ修正した。
- 共有ホットスポット（`_features/README.md`、`_perfs/_completed/PW07-...`、`_perfs/_completed/PR71-...`）は統合時の更新対象として本コミットでは変更していない。

### 検証環境とコマンド・結果

検証した Python バージョン:

- `/usr/bin/python3`: `Python 3.9.6`
- Python 3.10+ はローカル環境に未導入（`python3.10`、`python3.11`、`python3.12`、`python3.13`、`/opt/homebrew/bin/python3`、`/usr/local/bin/python3*`、`/opt/homebrew/Cellar` 内の python、`/Library/Frameworks/Python.framework/Versions`、`$HOME/.pyenv/versions`、`$HOME/.local/share/uv/python` のいずれも不在）。CI の Python 3.10+ 環境での検証はプルリクエスト統合後の CI で確認する。

実行したコマンドと結果（作業ディレクトリ: `/Users/taz/Documents/github/Tsuzuri-lane-a`）:

- `/usr/bin/python3 --version` → `Python 3.9.6`（exit 0）
- `/usr/bin/python3 -m py_compile src/runtime/generate_checksum.py` → 出力なし（exit 0）
- `sh scripts/check-runtime-includes.sh` → `runtime includes are tracked: 72 files`（exit 0）
- `/usr/bin/python3 src/runtime/generate_checksum.py target/scratch/ga60-check` および `cmp -s` によるバイト比較 → `cpu.c`、`checksum_scalar.ll`、`checksum_v128.ll`、`checksum_cpu.ll` の全 4 ファイルで差分なし（exit 0、比較後に一時ディレクトリを削除）
- `node scripts/slot.mjs -- env TSUZURI_PYTHON=/usr/bin/python3 node tests/cpu_kernels.mjs /Users/taz/Documents/github/tsuzuri-lang/target/debug/tsuzuri` → exit 0
  - `cpu_kernels: generic -O0 features=0 matches the BigInt reference`
  - `cpu_kernels: generic -O3 features=0 matches the BigInt reference`
  - `cpu_kernels: native -O0 features=0 matches the BigInt reference`
  - `cpu_kernels: native -O3 features=0 matches the BigInt reference`
  - `cpu_kernels: Linux x86 variants cross-compiled; execution requires an x86 host`

### ドキュメント更新

- `docs/language.md` および `tsuzuri-docs`: 更新不要（生成スクリプトの Python 3.9 互換性修正であり、言語仕様・CLI・標準ライブラリ・診断コード・生成コードへの変更なし）。

### 変更ファイル

- `src/runtime/generate_checksum.py`
- `_features/_completed/GA60-generate-checksum-python39-write-text-newline.md`（`_features/GA60-generate-checksum-python39-write-text-newline.md` から移動）
