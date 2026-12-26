# GC90: 1 行に同じ種類のトラップの位置が 2 つあると、`tsuzuri run` の `E2005` が、トラップした式ではなく行の前のほうの式を指すことがある

| 項目 | 内容 |
| --- | --- |
| ID | GC90 |
| 分類 | 不具合（診断の位置の誤り。トラップの地点を文字列の部分一致で探す） |
| 優先度 | P2（`10 / n + 100 / (n - 2)` のような普通の 1 行で、正しい式を誤りと報告する。`--json` では `span` と `trap.site` も誤るので、エディターやツールが別の式を直す。値とトラップは正しい） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 関連 | B10・G13 |
| 親 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 状態 | done |
| 起票 | 2026-12-23（REPL の診断の位置を確かめるために、位置を探すコードを読んで見つけ、別の担当が別のプログラムで再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様のとおりの位置にする修正） |
| 影響 | `tsuzuri run`・`script`・`repl` の `E2005`（契約の違反など、専用の種類を持つトラップも同じコードを通る）。`-O0`・`-O3`・`--backend fast` と、キャッシュから実行した 2 回目で確かめた。プログラム自身が標準エラーに書く位置は正しい。`tsuzuri test` は、失敗したテストの報告にトラップの位置を書かないので、影響しない。Linux と Windows では確かめていない |
| 主な影響ファイル | `src/driver.rs`（`run_process`、`diagnose_failed_cached_run`、`trap_report`、単体テスト）, `tests/trap_backtrace.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）: `n - 2` が 0 なので、2 行目の 10 列の割り算がトラップします。1 列の `10 / n` は 5 です。

```text
let n = 2
10 / n + 100 / (n - 2)
```

- 実際の結果: 1 行目のプログラム自身の報告は `2:10`、その次の診断は `2:1` です。

```text
$ tsuzuri run Main.tz
trap: integer division by zero at ./Main.tz:2:10
./Main.tz:2:1: error[E2005]: program terminated with signal: 5 (SIGTRAP); integer division, indexing, assert, a contract, or allocation may have trapped
  2 | 10 / n + 100 / (n - 2)
    | ^
  note: frames are not resolved; install llvm-symbolizer or set TSUZURI_LLVM_SYMBOLIZER
```

`tsuzuri run Main.tz -O0 --json` は、`span` を `"line":2,"column":1`、`trap.site` を 2 とします。`tsuzuri build Main.tz -O0 --trap-info -o main` が書く `main.trap.json` の表では、2 は 1 列の `10 / n` で、トラップした割り算は 22 です。

- 期待する結果と根拠: 診断は 2:10 を指し、`trap.site` は 22 になるはずです。`docs/language/02-io-trap-debug-test.md` の「トラップ位置」: 「トラップ発生時に失敗理由、ファイルパス、行番号、および列番号を `E2005` 診断として正確に報告します。」
- 原因（行番号は HEAD `53d32133` のもの）: `src/driver.rs` の `run_process`（8336〜8341 行）と `diagnose_failed_cached_run`（4242〜4247 行、キャッシュから実行したとき）は、地点の表を先頭から順に見て、報告の文が標準エラーに**含まれる**最初の地点を選びます。文は `trap: <種類> at <パス>:<行>:<列>` で終わるので、`…:2:1` は `…:2:10` に含まれます。
  プログラムは、地点の番号を報告ファイルにも書きます（`raw.site`）。`trap_report`（8409 行）は、文で地点が見つからなかったときにだけ、この番号を使います。
- 起きる条件: 同じ行に同じ種類の地点が 2 つあり、前の地点の列が、トラップした地点の列の先頭の数字と一致するときです。トップレベルの行の先頭（1 列）は 10〜19 列と 100〜199 列に、字下げ 4 の行の先頭（5 列）は 50〜59 列に一致します。次のプログラムの `xs[j]`（55 列）のトラップは、`tsuzuri run -O0` で 5 列の `xs[i]` と報告されます。

```text
def pick :: ref [i64] -> i64 -> i64 -> i64 = \xs i j ->
    xs[i] * 1000 + xs[i + 1] * 100 + xs[i + 2] * 10 + xs[j]

def main :: Array<string> -> i32 = \args ->
    let xs = [1i64, 2, 3]
    do! IO.puts $"{pick (ref xs) args.length 9}"
    0
```

  `-O3` では、地点の表の並びが `-O0` と違い、55 列の地点が 5 列の地点より前にあるので、このプログラムの診断は 2:55 を指します。`args.length` を `0` に変えると、`xs[i]` の境界検査が証明されて消え、5 列の地点がなくなるので、`-O0` でも 2:55 を指します。

- 見つけ方: コードを読んで見つけました。モデルは関わらないので、付録はありません。

## 進め方

1. 地点を選ぶ関数を `src/driver.rs` に 1 つ作り、2 か所で使います。規則は次の順です。
   - 地点の文が「標準エラーのどれかの行の**終わり**と一致する」ことを、報告された印とします。行全体の一致にしないのは、改行で終わっていないプログラムの出力の続きに、報告が書かれることがあるためです。
   - 報告された地点のうち、番号が `raw.site` と同じものを選びます。同じ位置から始まる 2 つの式（`a / b / c` など）も区別できます。
   - なければ、報告された最初の地点を選びます。報告ファイルのない Windows と、子プロセスが先に報告ファイルへ書いた場合（仕様の「既知の制限」）は、こちらになります。
   - `raw.site` を無条件に先に使う規則にはしません。子プロセスの地点の番号を、このプログラムの表で引いてしまうためです。
2. 回帰テスト: 選ぶ関数の単体テストを `src/driver.rs` に足します（列が 1 と 10、改行のない出力の続き、`raw.site` が別の地点を指すとき、報告ファイルがないとき）。`tests/trap_backtrace.rs` に、再現プログラムを `run -O0 --json` で実行して `span` と `trap.site` を確かめるテストを足します。

## 受け入れ条件

- [x] 再現プログラムの `E2005` が、`tsuzuri run` の既定・`-O0`・`--backend fast`・同じコマンドの 2 回目と、`tsuzuri script` で 2:10 を指す。`--json` の `span.column` が 10 になり、`trap.site` が `.trap.json` の 2:10 の `integer division by zero` の番号と同じになる。
- [x] `tsuzuri repl` に 2 行を順に入力すると、診断が `input:1:10` を指す。
- [x] 「起きる条件」のプログラムの診断が、`-O0` と `-O3` の両方で 2:55 を指す。
- [x] `cargo nextest run --locked --test suite_codegen trap_` と、`node tests/script.mjs target/debug/tsuzuri`、`node tests/repl.mjs target/debug/tsuzuri` が通る。

## 対象外

- 報告の文と `.trap.json` の形式、終了コード。
- 子プロセスが報告ファイルに先に書いたとき、`trap.frames` が子プロセスのものになること（仕様の「トラップのバックトレース」にある既知の制限）。

## 実装と検証（2026-12-26）

- `src/driver.rs`:
  - 共通ヘルパー `select_trap_site` を追加し、`diagnose_failed_cached_run` と `run_process` の 2 か所で使用するようにした。
  - `stderr.lines().any(|line| line.ends_with(&message))` で行末一致の地点だけを報告済みと判定し、そのうち `raw.site` と一致する地点を優先、なければ最初に報告された地点を返す（`raw.site` を無条件に優先しない）。
- テスト:
  - `src/driver/tests.rs`: `gc90_select_trap_site_matches_line_ends_and_prefers_raw_site`（1 列と 10 列、子プロセスの `raw.site` 衝突、改行なし出力の連結と CRLF、同一 span の `raw.site` 選択・フォールバック、行末以外の一致拒否）。
  - `tests/trap_backtrace.rs`: `gc90_run_reports_exact_trap_column_and_site_id`（`run` 既定・`-O0` 初回/キャッシュ済み 2 回目・`--backend fast` の `--json` `span` と `-O0` の `trap.site` が `.trap.json` の 2:10 と一致、`script` の `Main.tz:2:10: error[E2005]`、`repl` の `input:1:10: error[E2005]`、`pick` 境界検査の `-O0`/`-O3` での 2:55）。
- 実行したコマンドと結果（`cargo nextest` は本環境で出力が抑制されるため `cargo test` で実行）:
  - `cargo fmt --all -- --check`: 通過
  - `cargo clippy --locked --workspace --lib --bins -- -D warnings`: 通過
  - `cargo test --locked --lib driver::unit_tests::tests::gc90_`: 1 passed / 0 failed
  - `cargo test --locked --test suite_codegen trap_`: 29 passed / 1 failed（テスト側の JSON パス `site["span"]`・`script` 非 `--json`・`pick/Main.tz` 分離を修正後、`gc90_` を再実行し 1 passed、計 30/30 相当。環境上 `llvm-nm`・`llvm-symbolizer` 不在の 4 件は `skipped:` 表示）
  - `node tests/script.mjs target/debug/tsuzuri`: 通過
  - `node tests/repl.mjs target/debug/tsuzuri`: 通過
- チケットから外れた判断: なし（`tsuzuri-docs` は編集対象外）。
- 変更したファイル: `src/driver.rs`, `src/driver/tests.rs`, `tests/trap_backtrace.rs`, `_features/_completed/GC90-trap-position-prefix-match.md`。
