# KS03: OS・パス・環境・時刻・文字モジュールの関数名シンプル化と重複排除

| 項目 | 内容 |
| --- | --- |
| ID | KS03 |
| 優先度 | P1（コンパイラ内部フックを持たない 7 モジュールで `E1040` 汎用改名基盤を確立し、OS・文字系の説明的関数名と意味重複を一掃する） |
| 規模 | M |
| 依存 | KS02 |
| 後続 | KS04 |
| 状態 | done |
| 起票 | 2026-12-11（[GUIDE D-70](../GUIDE.md#d-70-linux-kernel-coding-style-準拠と標準ライブラリ関数名のシンプル化重複排除ks01ks06)。HEAD `434b917f` で確認） |
| 承認 | 承認済み（2026-12-11、D-70。改名一覧および `docs/stability.md` の「既知の例外」扱いを承認） |
| 改善する劣位 | `File.metadata`・`Env.executable_path`・`Time.monotonic_ns`・`Char.is_ascii_alphabetic` のように説明語が長い関数名が多く、また POSIX 名をそのまま持ち込むと `Dir.mkdir` のようにモジュール名と意味が重複する |
| 手本にする既存実装 | [E17](E17-io-function-names.md)（`src/check/checker_expr.rs` の `renamed_io_function`、`src/diagnostic_kinds.rs`、`src/explain/codes/E1040.md`、`tests/removed_features.rs`、`tests/fixtures/capabilities/std-table.txt`） |
| 主な影響ファイル | `std/Dir.tz`, `std/File.tz`, `std/Path.tz`, `std/Env.tz`, `std/Time.tz`, `std/Char.tz`, `std/Utf8Char.tz`, `src/diagnostic_kinds.rs`, `src/check.rs`, `src/check/checker_expr.rs`, `src/explain/codes/E1040.md`, `tests/removed_features.rs`, `tests/fixtures/capabilities/std-table.txt`, `tests/capabilities.rs`, `tests/os.mjs`, `docs/stability.md`, `docs/language/01-overview-and-declarations.md`, `docs/language/02-io-trap-debug-test.md`, `docs/language/07-diagnostics.md`, `docs/language.md`, `guide/language.md`, `README.md`, `_features/GUIDE.md` |

## 実装者向け早見

1. **範囲**:
   - 既存の `IO` 専用改名診断（E17）を一般化し、任意の `std` モジュールの関数改名を `E1040`（新しい kind `renamed_std_function`）＋ `tsuzuri fix`（`Applicability::Certain`）で 1 ラウンド自動置換できる共通テーブル `renamed_std_function(module, name)` を実装する。
   - コンパイラ内部（`src/`）に専用フックを持たない 7 モジュール（`Dir`, `File`, `Path`, `Env`, `Time`, `Char`, `Utf8Char`）の計 32 関数を、C / POSIX 風の簡潔な語彙かつモジュール名との意味重複ゼロの名前へ改名する。
2. **触ってはいけない**: 各関数の引数順序（D-59）、型シグネチャ、エラー条件、権限導出の種別（`fs`, `env`, `time`）、内部組み込み `Os.__*`、ホスト C ランタイム関数名 `tsuzuri_os_*`、組み込み `Time.sleep`（tzroutine ナノ秒待機）。
3. **最初に読む**: ① [GUIDE D-70](../GUIDE.md#d-70-linux-kernel-coding-style-準拠と標準ライブラリ関数名のシンプル化重複排除ks01ks06)、② [E17](E17-io-function-names.md)、③ `src/check/checker_expr.rs`（14335〜14385 行の `renamed_io_function`）と `tests/removed_features.rs`。
4. **完了の見分け方**: リポジトリ全体（`_features/_completed/`・`_specs/`・`E1040` テストと説明を除く）に旧 32 関数名の参照が 0 件になり、`tsuzuri fix` が旧名を 1 ラウンドで新名へ書き換え、T2・`tests/os.mjs`・`check-pr-ready.mjs` がすべて通る。

## 目的

1. 後続の KS04・KS05 でもそのままテーブルに行を足すだけで使える汎用的な `E1040`（`renamed_std_function`）＋ `tsuzuri fix` 基盤を作る。
2. OS・システム・文字モジュールから冗長な説明語（`_bytes`, `_text`, `_path`, `_ns`, `_ascii_`, `file_`）およびモジュール名との意味重複（`Dir` に `dir` を重ねない `Dir.make` / `Dir.rm` など）を取り除く。

## 着手条件と停止条件

### 着手条件

- KS02 が `done` であること（`std/` のフォーマットと一体記法が揃っていること）。

### 停止条件

- **S1**: 利用者が自身の名前空間で定義した同名モジュール（例: `Tools/Dir.tz` や `Tools/Time.tz`）に対する未定義メンバー参照が `E1002` ではなく `E1040` になる。
- **S2**: `Time.msleep`（OS ミリ秒スリープ、`IO<Result<unit, Os.Error>>`）と組み込み `Time.sleep`（tzroutine ナノ秒スリープ、`i64 -> unit`）の意味・権限・WASM 挙動が混同される。
- **S3**: `src/explain/codes/E1040.md` が `tests/explain.rs` の `CODE_PAGE_LIMIT`（1,500 文字）を超える。

## 現状（HEAD `434b917f` で確認）

- 対象 7 モジュールの改名対象関数は、いずれも `src/**/*.rs` からの文字列名参照が **0 件**（純粋な `std/*.tz` 定義のみ）であることを確認済み。
- リポジトリ内の呼び出し規模（履歴ディレクトリを除く）:
  - `File.*`: 31 ファイル / 181 箇所
  - `Dir.*`: 9 ファイル / 51 箇所
  - `Path.*`: 6 ファイル / 22 箇所
  - `Env.*`: 19 ファイル / 72 箇所
  - `Time.*`: 37 ファイル / 117 箇所
  - `Char.*` / `Utf8Char.*`: 9 ファイル / 34 箇所

## 変えてはいけない意味

- `Os.__read`, `Os.__write`, `Os.__open`, `Os.__handle`, `Os.__read_into`, `Os.__write_slice`, `Os.__close`, `Os.__args`, `Os.__os_version`, `Os.__executable_path`, `Os.__clock`, `Os.__sleep` の内部組み込み名・ABI・WASI 下降。
- `Utf8Char` の 6 関数が `const def` であり定数初期化式から呼べること（`src/constants.rs` が関数名を参照している場合は新名へ更新して `const` 評価可能性を維持する！）。

## 仕様

### 1. 確定した改名表（7 モジュール・32 関数）

| モジュール | 旧関数名 | 新関数名 | 維持する公開関数 |
| --- | --- | --- | --- |
| `Dir` | `create`, `remove`, `list` | **`make`**, **`rm`**, **`ls`** | `walk` |
| `File` | `metadata`, `link_metadata`, `remove`, `read_bytes`, `read_text`, `write_bytes`, `write_text`, `append_text` | **`stat`**, **`lstat`**, **`rm`**, **`read_all`**, **`reads`**, **`write_all`**, **`writes`**, **`append`** | `open`, `read`, `write`, `read_into`, `write_slice`, `flush`, `close`, `stdin`, `stdout`, `stderr`, `with_open` |
| `Path` | `file_name`, `parent`, `extension` | **`base`**, **`up`**, **`ext`** | `join` |
| `Env` | `current_dir`, `executable_path`, `os_version` | **`cwd`**, **`exe`**, **`os`** | `args`, `var` |
| `Time` | `monotonic_ns`, `unix_ns`, `sleep_ms` | **`mono`**, **`unix`**, **`msleep`** | `sleep`, `after`, `after_func`, `tick`, `nanosecond`, `microsecond`, `millisecond`, `second`, `minute`, `hour` |
| `Char` | `is_ascii_alphabetic`, `is_ascii_digit`, `is_ascii_lower`, `is_ascii_upper`, `to_ascii_lower`, `to_ascii_upper` | **`is_alpha`**, **`is_digit`**, **`is_lower`**, **`is_upper`**, **`lower`**, **`upper`** | `of_u16`, `to_u16` |
| `Utf8Char` | `is_ascii_alphabetic`, `is_ascii_digit`, `is_ascii_lower`, `is_ascii_upper`, `to_ascii_lower`, `to_ascii_upper` | **`is_alpha`**, **`is_digit`**, **`is_lower`**, **`is_upper`**, **`lower`**, **`upper`** | `of_u32`, `of_u32_unchecked`, `to_u32` |

### 2. `E1040`（`renamed_std_function`）と `tsuzuri fix`

- `src/diagnostic_kinds.rs`（および D-55）に `(RenamedStdFunction, "renamed_std_function", "E1040")` を追加する。
- `self.names.module_path(self.module, spelled)` が標準ライブラリの該当モジュール（`"Dir"`, `"File"`, `"Path"`, `"Env"`, `"Time"`, `"Char"`, `"Utf8Char"`。`std::` 修飾を含む）に解決し、メンバー名が旧名に一致するときに限り `E1040` を出す:
  - メッセージ: `'{spelled}.{old}' is now '{spelled}.{new}'`
  - 修正案: title `"write '{spelled}.{new}'"`, `Applicability::Certain`, `Edit { span: field.span, text: new.to_owned() }`
  - `self.recovering` 時は `field` を新名に差し替えて型検査を続行し、1 パスで全箇所を報告・修正可能にする。
- `QualifiedFunction` 位置（例: 型適用 `Module.old::<...>` や関数値参照）も同じ解決経路を通ることを確認する。

## 設計

1. **定数評価器の連動確認**: `docs/language/01-overview-and-declarations.md` 846 行にあるとおり、`Char`／`Utf8Char` の純粋関数は `const` 初期化式で評価可能である。`src/constants.rs` 内で `"Char.is_ascii_digit"` 等の関数名マッチがあるか `grep` で確認し、あれば新名へ更新する。
2. **権限テーブルの更新**: `tests/fixtures/capabilities/std-table.txt` の `Dir.*`・`Env.*`・`File.*` 行を新名で辞書順に並べ直す（関数総数は不変）。
3. **互換性台帳**: `docs/stability.md` の「既知の例外」に「標準ライブラリ関数名のシンプル化と重複排除（KS03〜KS06 / D-70）」の節を追加する。

## 実装手順

### 手順 1: `renamed_std_function` 基盤と 7 モジュールの改名

- **変更**: `src/diagnostic_kinds.rs`, `src/check.rs`, `src/check/checker_expr.rs`, `src/constants.rs`（該当箇所があれば）, `src/explain/codes/E1040.md`, `std/{Dir,File,Path,Env,Time,Char,Utf8Char}.tz`, 他 `std/*.tz` 内の呼び出し箇所, `tests/removed_features.rs`
- **内容**: 7 モジュールの定義と doc 例を更新し、`renamed_std_function` テーブルと `tests/removed_features.rs` の網羅テスト（全 32 旧名、`std::` 修飾、パイプ、`tsuzuri fix`、利用者同名モジュール `E1002`）を追加する。
- **確認**:
  ```sh
  cargo nextest run --locked --test std_argument_order --test std_examples --test std_tags --test removed_features --test explain
  ```

### 手順 2: リポジトリ内のテスト・例・ベンチマーク・権限表の更新

- **変更**: `tests/fixtures/capabilities/std-table.txt`, `tests/**`, `examples/**`, `benchmarks/**`, `scripts/**`
- **内容**: 既存コードに対してビルドした `tsuzuri fix` または正確なモジュール限定置換を適用し、テスト文字列を更新する。
- **確認**:
  ```sh
  cargo build --locked
  target/debug/tsuzuri test --doc std
  node scripts/slot.mjs -- cargo nextest run --locked --workspace
  node tests/os.mjs target/debug/tsuzuri
  node scripts/conformance.mjs --bin target/debug/tsuzuri
  ```

### 手順 3: `docs/`・`guide/`・`README.md`・`Tsuzuri-Reference` の更新

- **変更**: `docs/stability.md`, `docs/language/{01-overview-and-declarations,02-io-trap-debug-test,07-diagnostics}.md`, `docs/language.md`, `guide/language.md`, `README.md`, `_features/GUIDE.md`
- **内容**: 文書を更新し、`node scripts/gen-docs.mjs --bin target/debug/tsuzuri` で `diagnostic-kinds` 生成ブロックを更新する。`Tsuzuri-Reference` の 6 ページ（`dir.md`, `file.md`, `path.md`, `env.md`, `time.md`, `char.md`）と `diagnostics.md` も同期する。
- **確認**:
  ```sh
  TSUZURI_BIN=target/debug/tsuzuri node scripts/check-guide.mjs
  node scripts/gen-docs.mjs --check --bin target/debug/tsuzuri
  node scripts/check-cli-docs.mjs --bin target/debug/tsuzuri
  node scripts/check-pr-ready.mjs
  ```

## テスト計画

- `tests/removed_features.rs`: 32 個すべての旧名が `E1040`（`renamed_std_function`）を報告し、`tsuzuri fix` 1 回でエラー 0 になること、および利用者定義の `Tools/Dir.tz` 等では `E1002` のままであること。
- `tests/capabilities.rs`: `std-table.txt` の権限導出が一致すること。
- `node tests/os.mjs target/debug/tsuzuri` および `tests/features.mjs` の文字・定数スイート（native / WASM × `-O0` / `-O3`）。

## ドキュメント

- `docs/stability.md`（「既知の例外」追記）、`docs/language.md`（OS API 表・`const` 許容関数・`E1040`）、`guide/language.md`、`README.md`（`Env.exe ()` 等）、`Tsuzuri-Reference` 対応ページ。

## 受け入れ条件

- [x] 7 モジュール 32 関数が仕様 1 の新名で動作し、旧名は `E1040` + `tsuzuri fix` で自動移行できる。
- [x] `Dir.mkdir` のようなモジュール名重複が一切ない。
- [x] `Utf8Char` / `Char` の新名関数が `const` 初期化式で引き続き評価できる。
- [x] T2 全テスト、`tests/os.mjs`、`tsuzuri test --doc std`、`check-guide.mjs`、`check-pr-ready.mjs` が通過する（共有ホットスポット合成 `gen-docs.mjs`・`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_features/GUIDE.md` および `Tsuzuri-Reference` 同期はバッチトレイン Phase 2 統合で実施）。

## 検証結果（2026-12-12）

- `cargo fmt --all -- --check`・`cargo clippy --workspace --all-targets -- -D warnings`・`cargo check --locked --all-targets --target x86_64-pc-windows-msvc`: すべて警告 0 で通過。
- `cargo nextest run`: `suite_frontend`・`suite_types`・`suite_tooling`（`docs/language.md` 合成待ちの `explain::the_docs_list_every_kind` 1 件を除き全通過）、関連テスト 247/247（`std_argument_order`, `std_examples`, `std_tags`, `os_api`, `net_api`, `timers`, `const_eval`, `chars`, `windows`, `effects_*`, `audit`, `find`, `kg_std`）および `removed_features` 5 新規 KS03 テスト全通過。
- `target/debug/tsuzuri test --doc std`: 1,884 passed, 0 failed。
- `node tests/os.mjs target/debug/tsuzuri`: native・wasm32（`-O0`/`-O3`）全通過。
- `node tests/tensor_io.mjs target/debug/tsuzuri`: 347 checks 全通過（native・WASI, `-O0`/`-O3`）。
- `TSUZURI_BIN=target/debug/tsuzuri node scripts/check-guide.mjs`: 9 checked examples, 17 native runs, 2 test projects 全通過。
- `node scripts/conformance.mjs target/debug/tsuzuri`: 283/283 passed。
- `src/explain/codes/E1040.md`: 1,245 文字（上限 1,500 文字以内）。

## 落とし穴

- `Os.__executable_path` や `Os.__os_version`、C ランタイムの `tsuzuri_os_*`、Rust 側の `std::env::current_dir` 等を誤って一括置換しないよう、必ず `Env.` / `File.` / `Dir.` / `Path.` / `Time.` / `Char.` / `Utf8Char.` 修飾付きの Tsuzuri コードだけを対象にする。
- `std/Format.tz` や `std/String.tz` などの内部で `Char.is_ascii_digit` 等を呼んでいる箇所も忘れず更新する。

## 対象外

- `Process.run`（すでに最短で重複なしのため維持）、`Os` モジュールの関数、`Net` モジュールの関数。

## 決定事項

- **D1**: `Dir` は `mkdir` / `rmdir` ではなく `make` / `rm` / `ls` とし、`File.rm` と動詞 `rm` を揃える（2026-12-11 承認済み、D-70）。
- **D2**: `Path.parent` はディレクトリ判定と紛らわしい `dir` を避け `Path.up` とする（2026-12-11 承認済み、D-70）。
