# KS06: `IO` モジュールと無修飾組み込み関数の C 風シンプル化

| 項目 | 内容 |
| --- | --- |
| ID | KS06 |
| 優先度 | P2（全ファイル・全サンプルに現れる標準入出力と無修飾変換組み込みを C 風の最短語彙 `print`/`puts`/`gets`/`str`/`strdup`/`int`/`flt` に仕上げる） |
| 規模 | L（変更自体は単純だが、リポジトリ内の約 380 ファイル・KG golden・VS Code 拡張・全ガイド例の呼び出し箇所を一括更新するため独立チケットとする） |
| 依存 | KS05 |
| 後続 | – |
| 状態 | done（2026-12-13。`std/IO.tc` 公開入出力 10 関数を `print`/`puts`/`eprint`/`eputs`/`gets` と `try_` 版へ改名して旧 18 名を `renamed_io_function` で直接写像し、無修飾組み込み 4 関数を `strdup`/`str`/`int`/`flt` へ改名して `E1040` `renamed_builtin` + `tsuzuri fix` 1 ラウンド移行を実装。公開ホスト ABI・局所シャドウイングを保全してリポジトリ全体・KG golden・VS Code 拡張・ガイド・分割仕様書を一括更新） |
| 起票 | 2026-12-11（[GUIDE D-70](../GUIDE.md#d-70-linux-kernel-coding-style-準拠と標準ライブラリ関数名のシンプル化重複排除ks01ks06)。HEAD `434b917f` で確認） |
| 承認 | 承認済み（2026-12-11、D-70。改名一覧および `docs/stability.md` の「既知の例外」扱いを承認） |
| 改善する劣位 | 無修飾組み込み `clone_string`・`to_string`・`to_int`・`to_float` が C 風命名（`strdup`・`str`・`int`・`flt`）に比べて説明的で長く、`IO` も `write_errln` / `try_write_errln` より C 標準入出力の `print` / `puts` / `eprint` / `eputs` / `gets` の方が簡潔で直感的である |
| 手本にする既存実装 | [E17](E17-io-function-names.md)（`std/IO.tc` の一括改名・KG golden 更新・`tsuzuri_io.*` ホスト ABI 保全・`vsc/` 補完テスト更新） |
| 主な影響ファイル | `std/IO.tc`, `std/*.tz`, `src/check/builtins.rs`, `src/check/checker_expr.rs`, `src/diagnostic_kinds.rs`, `src/constants.rs`, `src/ownership/checker_body.rs`, `src/hints.rs`, `src/explain/codes/E1040.md`, `tests/removed_features.rs`, `tests/fixtures/capabilities/std-table.txt`, `tests/capabilities.rs`, `tests/audit.rs`, `tests/kg_query.rs`, `tests/golden/kg/**`, `tests/io.mjs`, `vsc/src/test/extension.test.ts`, `vsc/README.md`, `vsc/Development.md`, `guide/card.md`, `guide/language.md`, `guide/ownership.md`, `guide/AGENTS.md.tmpl`, `docs/stability.md`, `docs/language/*.md`, `docs/language.md`, `README.md`, `_features/GUIDE.md` |

## 実装者向け早見

1. **範囲**:
   - `std/IO.tc` の公開入出力 10 関数を C 風の `print` / `puts` / `eprint` / `eputs` / `gets` とその `try_` 版 5 関数へ改名する（重複別名は作らない）。E17 以前の旧 8 名（`write_line` 等）と E17 後の旧 10 名（`writeln` 等）の両方が `E1040`（`renamed_io_function`）で最終新名へ 1 ラウンド変換されるようにする。
   - 無修飾組み込み 4 関数を `clone_string` → `strdup`, `to_string` → `str`, `to_int` → `int`, `to_float` → `flt` へ改名し、未解決の無修飾識別子に対して `E1040`（新しい kind `renamed_builtin`）＋ `tsuzuri fix` を提供する。
2. **触ってはいけない**:
   - 公開 ABI・WASM import 名 `tsuzuri_io.read_line` / `tsuzuri_io.write`、C ランタイム関数 `tsuzuri_io_read_line` / `tsuzuri_io_write`、内部組み込み `IO.__read_line` / `IO.__write`（`docs/stability.md` の公開 ABI 契約）。
   - Rust コンパイラ自身の `.to_string()` メソッド呼び出し（`src/**/*.rs` に多数存在するため、全文置換は厳禁！）。
   - 利用者が定義した局所変数・仮引数・モジュール内関数（例: `let to_string = ...` や `ZString.str` / `ByteWriter.str`）の名前解決優先順位。
3. **最初に読む**: ① [GUIDE D-70](../GUIDE.md#d-70-linux-kernel-coding-style-準拠と標準ライブラリ関数名のシンプル化重複排除ks01ks06)、② [E17](E17-io-function-names.md) 全文（更新対象ファイル群・KG golden・WASM import の注意点が完全に共通）、③ `src/check/checker_expr.rs`（14495〜14515 行の無修飾組み込み解決順序）。
4. **完了の見分け方**: リポジトリ内の Tsuzuri コード・doc 例・ガイドから旧 `IO.*` 10 名および無修飾 `clone_string`/`to_string`/`to_int`/`to_float` が（`E1040` テストと説明を除き）0 件になり、T2・`tests/io.mjs`・`vsc` 単体テスト・`check-guide.mjs`・`check-pr-ready.mjs` がすべて通る。

## 目的

もっとも出現頻度の高い入出力操作と基本変換組み込みを、C 言語プログラマにとって馴染み深く説明語のない最短の名前（`IO.puts`, `IO.print`, `IO.gets`, `strdup`, `str`, `int`, `flt`）に統一し、KS01〜KS05 と合わせて Tsuzuri 全体のコーディング体験を完成させる。

## 着手条件と停止条件

### 着手条件

- KS05 までが `done` であること（他モジュールの改名と分離し、380 ファイル規模の機械的更新によるコンフリクトを防ぐ）。

### 停止条件

- **S1**: `tsuzuri_io.read_line` / `tsuzuri_io.write` の WASM import 名や `tsuzuri_io_*` C シンボルが変わる。
- **S2**: 利用者が `let str = "abc"` や `let int = 1`、あるいは `let to_string = \x -> ...` と局所束縛したコードが誤って `E1040` になる、または組み込みに横取りされる（現行の `checker_expr.rs` どおり「局所束縛 → モジュール内 `def` → `Builtin::ALL` → 未解決時のみ `renamed_builtin`」の優先順を厳守する）。
- **S3**: `tsuzuri fix` 適用後、1 ラウンドで全箇所が新名へ置き換わらない。

## 現状（HEAD `434b917f` で確認）

- Tsuzuri コード・文書内の出現規模（履歴ディレクトリを除く。Rust の `.to_string()` を含む単純一致では 381 ファイル / 3,594 件だが、`.to_string(` を除いた Tsuzuri 側の `to_string ` / `clone_string` / `to_int` / `to_float` と `IO.*` 228 ファイル / 1,709 件が実際の更新対象）。
- コンパイラ内部で無修飾組み込み名を文字列参照している箇所:
  - `src/check/builtins.rs`（`Builtin::ToFloat`, `ToInt`, `CloneString`, `ToString`）
  - `src/constants.rs`（`clone_string`, `to_int` 等の定数評価）
  - `src/ownership/checker_body.rs`（コメント・診断メッセージ内の `clone_string` 案内！）
  - `src/hints.rs`（`"Display.to_string"` ヒントや `"print-macro"` ヒントの案内文！）

## 変えてはいけない意味

- `IO<T>` の遅延評価・行末 LF/CRLF 処理・フラッシュ・エラー型 `IO.Error`・`stdio` 権限導出。
- `strdup`（`string -> string` の明示複製）、`str`（`Display<'a> => 'a -> string`）、`int`（`f64 -> i64`）、`flt`（`i64 -> f64`）の型・丸め・トラップ・所有権意味論。

## 仕様

### 1. `std/IO.tc` の公開入出力関数（10 関数）

| 現行名（E17 後） | E17 以前の旧名 | **新関数名** | シグネチャ |
| --- | --- | --- | --- |
| `write` | `write` | **`print`** | `(Display<'a>, Capture<'a>) => own 'a -> IO<unit>` |
| `writeln` | `write_line` | **`puts`** | `(Display<'a>, Capture<'a>) => own 'a -> IO<unit>` |
| `write_err` | `write_error` | **`eprint`** | `(Display<'a>, Capture<'a>) => own 'a -> IO<unit>` |
| `write_errln` | `write_error_line` | **`eputs`** | `(Display<'a>, Capture<'a>) => own 'a -> IO<unit>` |
| `readln` | `read_line` | **`gets`** | `own unit -> IO<Maybe<string>>` |
| `try_write` | `try_write` | **`try_print`** | `(Display<'a>, Capture<'a>) => own 'a -> IO<Result<unit, Error>>` |
| `try_writeln` | `try_write_line` | **`try_puts`** | `(Display<'a>, Capture<'a>) => own 'a -> IO<Result<unit, Error>>` |
| `try_write_err` | `try_write_error` | **`try_eprint`** | `(Display<'a>, Capture<'a>) => own 'a -> IO<Result<unit, Error>>` |
| `try_write_errln` | `try_write_error_line` | **`try_eputs`** | `(Display<'a>, Capture<'a>) => own 'a -> IO<Result<unit, Error>>` |
| `try_readln` | `try_read_line` | **`try_gets`** | `own unit -> IO<Result<Maybe<string>, Error>>` |

- `renamed_io_function` は「現行名 10 個」と「E17 以前の旧名 8 個」の**計 18 個すべて**を最終新名（`print` / `puts` / `eprint` / `eputs` / `gets` と `try_` 版）へ直接写像する（2 段階の `tsuzuri fix` を不要にする）。

### 2. 無修飾組み込み関数（4 関数）と `E1040`（`renamed_builtin`）

| 現行名 | **新関数名** | シグネチャ |
| --- | --- | --- |
| `clone_string` | **`strdup`** | `ref string -> string` |
| `to_string` | **`str`** | `Display<'a> => own 'a -> string` |
| `to_int` | **`int`** | `f64 -> i64` |
| `to_float` | **`flt`** | `i64 -> f64` |

- `src/diagnostic_kinds.rs`（および D-55）に `(RenamedBuiltin, "renamed_builtin", "E1040")` を追加する。
- `checker_expr.rs` で無修飾識別子 `name` が局所変数・型パラメータ・アクティブパターン・同一モジュール内 `def`・`Builtin::ALL`・共用体ケースのいずれにも解決しなかったとき、`name.text` が `"clone_string"` / `"to_string"` / `"to_int"` / `"to_float"` のいずれかであれば `unknown_value`（`E1002`）の代わりに `E1040`（`renamed_builtin`）を報告する:
  - メッセージ: `'{old}' is now '{new}'`
  - 修正案: title `"write '{new}'"`, `Applicability::Certain`, `Edit { span: name.span, text: new.to_owned() }`
  - `self.recovering` 時は対応する `Builtin` として型検査を続行し、1 パスで全箇所を報告・置換可能にする。
- 併せて `Display.to_string` に対する既存ヒント（`src/hints.rs`）や `E1012` の複製案内文（`clone_string` → `strdup`）も新名へ更新する。

## 設計

1. **同一モジュール内の同名 `def` との優先順位チェック**:
   - KS04 で `ZString.str` や `ByteWriter.str` を定義しているため、`std/ZString.tz`・`std/ByteWriter.tz` の内部から無修飾 `str` を呼ぶと `self.names.local_function` により自身の関数を指す。当該モジュール内では `Display.display` または文字列補間 `$"{x}"` を使用していることを確認する。
2. **KG golden・権限表・VS Code 拡張の更新**:
   - E17 と同様に、`tests/fixtures/capabilities/std-table.txt`（`IO.eprint`, `IO.eputs`, `IO.gets`, `IO.print`, `IO.puts` と `try_` 版）、`tests/kg_query.rs`、`tests/golden/kg/**`（span 列位置の変化を含む）、`vsc/src/test/extension.test.ts`（補完候補 `'puts'` 等）を更新する。

## 実装手順

### 手順 1: `std/IO.tc`・無修飾組み込み・`E1040`・診断ヒントの更新

- **変更**: `std/IO.tc`, `std/*.tz`, `src/diagnostic_kinds.rs`, `src/check/builtins.rs`, `src/check/checker_expr.rs`, `src/constants.rs`, `src/ownership/checker_body.rs`, `src/hints.rs`, `src/explain/codes/E1040.md`, `tests/removed_features.rs`
- **確認**:
  ```sh
  cargo nextest run --locked --test std_argument_order --test std_examples --test std_tags --test removed_features --test hints --test explain
  ```

### 手順 2: `src/` 単体テスト・`tests/`・KG golden・`examples/`・`benchmarks/`・`vsc/` の一括更新

- **変更**: `src/{stdlib,repl,llvm_split,ownership,check_incremental,computation,overflow}.rs`, `src/kg/*.rs`, `tests/**`, `examples/**`, `benchmarks/**`, `scripts/toolchain/smoke.mjs`, `vsc/**`
- **確認**:
  ```sh
  cargo build --locked
  target/debug/tsuzuri test --doc std
  node scripts/slot.mjs -- cargo nextest run --locked --workspace
  node tests/io.mjs target/debug/tsuzuri
  node tests/os.mjs target/debug/tsuzuri
  node tests/repl.mjs target/debug/tsuzuri
  node tests/script.mjs target/debug/tsuzuri
  node scripts/conformance.mjs --bin target/debug/tsuzuri
  ```

### 手順 3: `guide/`・`docs/`・`README.md`・`Tsuzuri-Reference` の更新と最終検証

- **変更**: `guide/{card,language,ownership,AGENTS.md.tmpl}`, `docs/stability.md`, `docs/language/*.md`, `docs/language.md`, `README.md`, `_features/GUIDE.md`, `Tsuzuri-Reference` 全該当ページ
- **確認**:
  ```sh
  node scripts/gen-docs.mjs --bin target/debug/tsuzuri
  TSUZURI_BIN=target/debug/tsuzuri node scripts/check-guide.mjs
  node scripts/check-cli-docs.mjs --bin target/debug/tsuzuri
  node scripts/check-pr-ready.mjs
  ```

## テスト計画

- `tests/removed_features.rs`: `IO` 旧名 18 個すべて＋無修飾旧名 4 個すべての `E1040`・`tsuzuri fix`、および `let to_string = \n -> "x"` のような局所シャドウイングがエラーにならないことのテスト。
- `tests/io.mjs`: native / WASM × `-O0` / `-O3` で新名 10 関数の全入出力・EOF・エラー・トラップ・`tsuzuri_io.read_line` import 名不変の検証。
- `vsc`: `npm run check-types && npm run lint && npm run test:unit`。

## ドキュメント

- `docs/stability.md`, `docs/language.md`, `README.md`, `guide/*`, `vsc/README.md`, `vsc/Development.md`, `Tsuzuri-Reference`（`stdlib/sys/io.md` ほかコード例を含む全ページ）。

## 受け入れ条件

- [x] `IO` の 10 関数と無修飾組み込み 4 関数が新名で動作し、旧名はすべて `E1040` + `tsuzuri fix` で 1 ラウンド変換される。
- [x] `tsuzuri_io.read_line` / `tsuzuri_io.write` の WASM import 名と C ランタイム ABI が一切変わっていない。
- [x] 局所変数 `str` / `int` / `flt` / `strdup` / `to_string` 等のシャドウイング規則が壊れていない。
- [x] T2 全テスト・Node E2E・`vsc` 単体テスト・`check-guide.mjs`・`check-pr-ready.mjs` がすべて通過する。

## 落とし穴

- **Rust の `.to_string()` を絶対に置換しない**: `src/**/*.rs` や `tests/**/*.rs` の Rust コードには `.to_string()` が大量にある。Tsuzuri ソースファイル（`.tz`/`.tt`/`.tc`）は `tsuzuri fix` を使い、Rust / JS 内のインライン Tsuzuri 文字列は正規表現（前に `.` がない `\bto_string\s+` 等）とコンパイル検査で慎重に更新する。
- `vsc/` に触れるため、PR の CI スコープには `ci:vscode` が必要になる（`check-pr-ready.mjs` がローカルでも `vsc` の type-check / lint / unit test を自動実行する）。

## 対象外

- C の `%d` 書式文字列パーサの導入（Tsuzuri では既存の型安全な文字列補間 `$"x = {x}, {f:.2}"` と組み合わせて `do! IO.puts $"x = {x}"` / `do! IO.print $"..."` と書けるため、実行時フォーマット文字列解析のオーバーヘッドと型不安全は持ち込まない）。

## 決定事項

- **D1**: `IO` は `print` / `puts` / `eprint` / `eputs` / `gets`（＋`try_` 版）、無修飾組み込みは `strdup` / `str` / `int` / `flt` とする（2026-12-11 承認済み、D-70）。
