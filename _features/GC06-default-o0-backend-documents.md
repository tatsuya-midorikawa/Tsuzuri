# GC06: 言語仕様と README が、`-O0` のビルドの既定のコード生成器を `llvm` と書き、Windows AArch64 では高速バックエンドを使えないと書いている

| 項目 | 内容 |
| --- | --- |
| ID | GC06 |
| 分類 | 不具合（文書。PB42 の変更が反映されていない） |
| 優先度 | P3（2 つのコード生成器の結果の値は同じ。`-O0` の不具合を調べる人が、使われていない Clang の経路を疑う） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW28](../_perfs/PW28-wave28-p3-specification-reference-explain-and-guide-alignment.md) |
| 関連 | PB05・PB24・PB37・PB42 |
| 親 | [PW28](../_perfs/PW28-wave28-p3-specification-reference-explain-and-guide-alignment.md) |
| 状態 | todo |
| 起票 | 2026-12-23（仕様の文とビルドの出力を比べて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（文書を、PB42 で決めた今の動作に合わせるだけ） |
| 影響 | `--backend` を付けない `-O0` の `tsuzuri build` と `tsuzuri run`（native と wasm32） |
| 主な影響ファイル | `docs/language/01-overview-and-declarations.md`, `README.md`, `docs/stability.md` と、`tsuzuri-docs` リポジトリの Windows Arm64 の対応表 |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
export def add :: i64 -> i64 -> i64 = \a b -> a + b
```

- 実際の結果: `--backend` を付けない object と wasm32 のモジュールは、`--backend fast` のものと 1 バイトも違わず、`--backend llvm` のものとは違います。

```text
$ tsuzuri build Main.tz --no-cache -O0 --emit object -o default.o
$ tsuzuri build Main.tz --no-cache -O0 --emit object --backend fast -o fast.o
$ tsuzuri build Main.tz --no-cache -O0 --emit object --backend llvm -o llvm.o
$ shasum default.o fast.o llvm.o
62a4916038aa66686e46f2d8ac9068806041accc  default.o
62a4916038aa66686e46f2d8ac9068806041accc  fast.o
420443faf82ebb537f2911c5b2e6b064576b2d98  llvm.o
```

引数を記録してから Clang を呼ぶスクリプトを `TSUZURI_CLANG` に指定し、Tsuzuri の IR が Clang に渡るかどうかも調べました（`main` と `test` を足したソースを使いました）。スクリプトの名前は `clang` にします。`clang`・`clang-<数字>`・`tsuzuri-clang` 以外の名前では、高速バックエンドが自動で選ばれません（`src/driver.rs` の `is_standard_clang_tool`）。

| コマンド | Clang に渡る IR |
| --- | --- |
| `tsuzuri run Main.tz -O0` | なし（高速バックエンドが変換する） |
| `tsuzuri run Main.tz -O0 --backend llvm` | あり |
| `tsuzuri test Main.tz`（既定は `-O0`） | あり（自動では選ばれない） |
| `tsuzuri test Main.tz --backend fast` | なし |

- 期待する結果: 文書が、この動作と同じことを書いているはずです。`tsuzuri build --help`（「eligible -O0 builds try fast automatically and fall back to llvm」）と、`docs/architecture/02-build-cache-and-platform.md` の「高速デバッグバックエンド（PB05）」（142 行と 146 行）は、正しく書いています。違うのは次の文です（行番号は HEAD `53d32133` のもの）。

| 場所 | 今の文 |
| --- | --- |
| `docs/language/01-overview-and-declarations.md` 54 行（最初の節） | 「既定は `--backend llvm` です。」「フラグ未指定ビルドの IR・object・実行ファイルは不変です。」 |
| 同じ行の、`E2000` になる構成の一覧 | 「および Windows AArch64 は `E2000` となります。」対応するホストの一覧にも Windows AArch64 がない |
| `README.md` 1039 行 | 「コード生成器（既定: `llvm`）」「Windows AArch64 は `E2000` です」。対応するホストの一覧にも Windows AArch64 がない |
| `docs/stability.md` 96 行 | 「`--backend fast`（既定ではない高速バックエンド）」「そのプログラムは既定の `--backend llvm` でビルドしてください」 |
| `tsuzuri-docs/docs/overview/comparison.md` 126 行（Windows Arm64） | 「`--backend fast` は未対応」 |

- 原因: `src/driver.rs` の `auto_fast_eligible`（2410 行）は、`--backend` がない `-O0` のビルドのうち、対応する構成を高速バックエンドに切り替えます。変換できない IR があれば、メッセージを出さずに Clang を使います。`fast_host_supported`（2346 行）は、Windows の `aarch64` も対応するホストに含めます。どちらも PB42 の変更で、上の文は直されませんでした。Windows AArch64 は、ソースと、`.github/workflows/windows.yml` が `win32-arm64` で `--backend fast` を実行していること（363 行）で確かめました。実機では実行していません。
- 見つけ方: 文書と実行結果を直接比べました。モデルの反例ではないので、付録はありません。

## 進め方

1. 01 章の 54 行を、次の内容に直します。
   - `--backend` を省いた `-O0` の `build` と `run` は、対応する構成では `fast` を使い、変換できない IR があれば `llvm` を使う。それ以外（`-O1` 以上、`tsuzuri test`、`-g`、`--trap-mode return`、`--freestanding`、`--overflow-report`、`--cpu native`、`--target TRIPLE`、wasm32 の SIMD などの機能、プロファイル、標準でない名前の `TSUZURI_CLANG`）の既定は `llvm` である。条件の一覧は `auto_fast_eligible` に合わせる。
   - 明示した `--backend llvm` は、いつも Clang を使う。明示した `--backend fast` は、変換できない IR を `E2002` にする。
   - `--emit llvm` の LLVM IR は `--backend` の影響を受けない（`--backend fast` との組み合わせは `E2000`）。object と実行ファイルのバイト列は、コード生成器によって違う。
   - 対応するホストに Windows AArch64 を足し、`E2000` の一覧から消す。`tsuzuri-docs/docs/compiler/options.md` の 35 行と 196 行が、今の動作を正しく書いている。
2. `README.md` の 1039 行、`docs/stability.md` の 96 行、`tsuzuri-docs/docs/overview/comparison.md` の 126 行を、同じ内容に合わせます。`docs/stability.md` では、既定の `-O0` のビルドはこの形で自動的に `llvm` に切り替わるので、`--backend llvm` の指定が要るのは `--backend fast` を明示していたときだけです。
3. `node scripts/gen-docs.mjs` を実行します。

## 受け入れ条件

- [ ] `grep -n "既定は .--backend llvm. です\|フラグ未指定ビルドの IR・object・実行ファイルは不変" docs/language/*.md docs/language.md` が 0 件になる。
- [ ] `grep -n "Windows AArch64 は .E2000." docs/language/*.md docs/language.md README.md` が 0 件になる。
- [ ] `docs/stability.md` に「既定ではない高速バックエンド」がなく、`tsuzuri-docs/docs/overview/comparison.md` の Windows Arm64 の行に「`--backend fast` は未対応」がない。
- [ ] 「現状」の 3 つの object と 4 つのコマンドの結果が、修正の前と同じである（コンパイラの動作は変えない）。
- [ ] 01 章と `README.md` が、`tsuzuri test` では `fast` が自動で選ばれないことを、上の表のとおりに書いている。
- [ ] `node scripts/gen-docs.mjs --check` と `node scripts/check-cli-docs.mjs` が通る。

## 対象外

- `tsuzuri test` でも高速バックエンドを自動で選ぶこと。
- 高速バックエンドが変換できる IR の範囲。
