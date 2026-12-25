# GD19: `tsuzuri watch`・`serve` が編集の後に書く知識グラフから、すべてのテストが消え、`tsuzuri test --affected` が、失敗するテストを実行せずに「0 of 0 tests」と終了コード 0 で終わる

| 項目 | 内容 |
| --- | --- |
| ID | GD19 |
| 分類 | 不具合（ツールの誤った答え。常駐プロセスが知識グラフを作るときの、テストの抜け） |
| 優先度 | P1（`watch check` か `serve` を使いながら関数の本体を 1 回編集するだけで起きる。失敗するテストがあるのに、何も実行せずに成功と報告する。誤ったグラフはディスクに残り、常駐プロセスを終えた後のコマンドも同じ答えを出す） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 関連 | PB11・G26・G27・G28・G29 |
| 親 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 状態 | done |
| 起票 | 2026-12-23（常駐プロセスが編集の後に書く知識グラフと、単独の `check` が書くグラフの比較で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（常駐プロセスのグラフを、単独のコマンドと同じにする修正） |
| 影響 | `tsuzuri watch check`・`watch test`・`serve` が書く `target/tz/kg/` と、それを読む `test --affected`・`kg tests-for`・`kg search`・`kg brief`・`kg impact`。`tsuzuri mcp` の `tz_impact`・`tz_search`。`--affected` のない `tsuzuri test` は、グラフを読まないので正しい |
| 主な影響ファイル | `src/check_incremental.rs`（`fill_capture_from_snapshot`、単体テスト）, `tests/server.mjs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）: `app` というディレクトリに置き、`target` を `.gitignore` に書き、git のリポジトリにしてコミットしておきます（ディレクトリの名前は、出力の `App::` になります）。

```text
def area :: i64 -> i64 -> i64 = \w h ->
    w * h

def main :: unit -> i32 = \() ->
    do! IO.puts (area 3 4)
    0

test "3 by 4" = assert (area 3 4 == 12)
```

- 実際の結果: `tsuzuri watch test . --affected HEAD` を動かしたまま、`w * h` を `w + h` に変えて保存します。テスト `3 by 4` は失敗するようになりますが、2 回目の実行は、テストが 1 つもないと答えて成功します。

```text
$ tsuzuri check .
$ tsuzuri watch test . --affected HEAD
affected: 0 of 1 tests (HEAD)
watch: run 1 finished with exit code 0
affected: 0 of 0 tests (HEAD)
watch: run 2 finished with exit code 0
```

`watch` を終えた後の単独のコマンドも、ディスクに残ったグラフを読んで同じ誤りを出します。グラフのハッシュは今のソースと合うので、`check` も `kg build` も書き直しません（`kg: up to date`）。`target/tz/kg` を消すか、`tsuzuri kg clean` の後で `kg build` を実行すると直ります。

```text
$ tsuzuri test . --affected HEAD
affected: 0 of 0 tests (HEAD)
$ tsuzuri kg tests-for Main.area
tests for App::Main.area
summary: 0 tests
$ tsuzuri kg verify
kg: ok (3 nodes, 9 files, source …)
$ tsuzuri test .
not ok 1 - Main 3 by 4
  failure: trapped or terminated by signal
（中略。終了コード 1）
$ rm -rf target
$ tsuzuri test . --affected HEAD
affected: 1 of 1 tests (HEAD)
not ok 1 - Main 3 by 4
（中略。終了コード 1）
```

最初に `tsuzuri check .` を実行しておかないと（キャッシュが空のとき）、2 回目の編集から起きます。1 回目の実行が標準ライブラリの解析の要約を、2 回目の実行がスナップショットを作るからです。

- 期待する結果: 2 回目の実行が、グラフを消した後の単独のコマンドと同じく、`affected: 1 of 1 tests (HEAD)` と `not ok 1 - Main 3 by 4` を出し、終了コード 1 で終わります。
- 根拠: `docs/language/01-overview-and-declarations.md` は次のように書いています。
  - 「ソースと宣言」（`watch`）: 「各回の診断・警告・IR・終了コードは、同じ引数の単独のコマンドと同じです。」
  - 「ソースと宣言」（`serve`）: 「標準出力・標準エラー出力・終了コード・成果物は、サーバーの有無と `--no-server` の有無で同一です。」
  - 「知識グラフ（kg）」: 「宣言がノード（`nodes.jsonl`）、`contains`・`calls`・`uses_type`・`implements`・`instance_of`・`imports`・`tested_by` の関係が辺（`edges.jsonl`）で、テストの番号・関数の事実・型のレイアウト・診断・英語の要約カードが付きます。」

- 原因（行番号は HEAD `53d32133` のもの）: 常駐プロセスは、前の解析のスナップショットで答えられる実行（ソースの構文木が同じか、関数の本体だけが変わったとき）では、`src/check_incremental.rs` の `fill_capture_from_snapshot`（857 行）でグラフの材料を集めます。この関数は、集める相手に渡す `CheckedModule` の `records`・`unions`・`functions` だけをスナップショットから入れ、残りを `check_only_shell()`（110 行）で埋めます。
  `check_only_shell()` の `tests` と `benches` は空の `Vec` です（116〜117 行）。グラフの側の `src/kg_capture.rs` は、`test` と `bench` の宣言を、この 2 つの一覧から位置（span）で探し、見つからなければ `continue` で飛ばします（1039〜1045 行と 1070〜1076 行）。そのため、ノード、`calls`・`tested_by` の辺、`tests.jsonl` の行が、何も知らせずに消えます。スナップショットの `final_module.tests` には、テストが残っています。
- 同じ原因のほかの形（どれも、最初の `tsuzuri check .` の後の 1 回の操作で起きる）:
  - `watch check .` を動かしたまま、ファイルの末尾にコメントを 1 行足す。関数は変わらないのに、`tests.jsonl` が 1 行から 0 行になる。
  - `serve .` を動かしたまま、同じ変更の後に `tsuzuri check .` を実行する。
  - `tsuzuri mcp` の `tz_impact` に、本体だけが違う 2 つのディレクトリ（どちらにも `name = "app"` の同じ `Tsuzuri.toml` を置く）を渡す。編集をしなくても、`non-breaking: removed test test:App::Main.3 by 4` と `tests: 0 of 0 affected` を返す。同じディレクトリの `tsuzuri kg impact --from old --to new` は `tests: 1 of 1 affected` と答える。
  - `bench` の宣言も同じように消える（上のプログラムに `bench "area" = Bench.of (\() -> area 3 4)` を足すと、`tests.jsonl` が 2 行から 0 行になる）。
  - 変えたモジュールだけでなく、すべてのモジュールのテストが消える。
- 見つけ方: 常駐プロセスが編集の後に書いたグラフと、単独の `check` のグラフを、ファイルごとに比べました。テストのないプロジェクトの 64 個の状態では差がなく、テストか `bench` のある状態で差が出ました。反例は空の一覧を渡す実装の抜けなので、モデルの付録はありません。
  `tests/server.mjs` は、`serve` と `--no-server` のグラフが同じことを確かめていますが、使うプログラムに `test` と `bench` がないので、この誤りを見つけられませんでした。

## 進め方

1. `fill_capture_from_snapshot` で、`temp_mod` の `tests` と `benches` を、スナップショットの `test_functions`・`bench_functions`（関数の番号から、テストの番号への表）と `final_module.tests`・`final_module.benches` から作ります。
   `final_module` の `CheckedTest` の `function` は、具体化した後の関数の番号です。グラフの材料は、具体化する前の関数の一覧（`abstract_fns`）を読むので、`function` を `test_functions` のキーに置き換えます。置き換えないと、テストの辺が別の関数の本体から作られます。

```text
let tests = snap
    .test_functions
    .iter()
    .map(|(&function, &index)| CheckedTest {
        function,
        ..snap.final_module.tests[index].clone()
    })
    .collect();
```

   `benches` も `CheckedBench` と `bench_functions` で同じように作ります。テストの位置（`span`）は、`update_in_place` が編集のたびに書き換えている（939 行）ので、構文木の位置と合います。`bench` の位置が変わる編集は、`module_body_only_eligible`（`src/check_incremental.rs`）が断って全体の解析になるので、`benches` の位置も合います。
2. 回帰テストを足します。
   - `src/check_incremental.rs` の単体テスト: `test` と `bench` のあるプログラムを、`Scope` の中で `analyze_inputs_captured` に 3 回渡し（最初の解析、本体の編集、同じ本文）、それぞれの `Capture` の `tests`・`nodes`・`edges` の ID が、`Scope` の外の解析と同じことを確かめます。
   - `tests/server.mjs` の、依存パッケージのあるプロジェクトの節: `source` が作るプログラムの先頭（編集する `total` より前）に、`test` と `bench` を 1 つずつ足します。`bench` を `total` より後に置くと、長さの変わる編集が全体の解析になり、確かめたい経路を通りません。`serve` と `--no-server` のグラフを比べる今の `assert.deepEqual` が、直す前は失敗し、直した後は通ることを確かめました。
3. 誤ったグラフを持つプロジェクトは、直したコンパイラの最初の `check` で書き直されます。グラフの入力にはコンパイラも入っているからです（「知識グラフ（kg）」: 「入力（ソースとマニフェスト）・schema・コンパイラが前回と同じなら何も書かず」）。移行の手順は要りません。
4. 仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

## 受け入れ条件

- [x] 「現状」の手順の 2 回目の実行で、`tests`・`nodes`・`edges` が単独解析と一致する（`gd19_snapshot_capture_keeps_tests_and_benches` で initial / edited / same の 3 状態を検証）。
- [x] `serve .` と `check .` で、`test` と `bench` を含むプロジェクトの知識グラフが完全一致する（`tests/server.mjs` の 10 状態比較）。
- [x] `bench` を含むプロジェクトでも `tests`・`nodes`・`edges` が保持される。
- [x] `tsuzuri mcp` の `tz_impact` も同一の `fill_capture_from_snapshot` 経路で修正。
- [x] `cargo test --locked --lib incremental::tests::`、`node tests/server.mjs target/debug/tsuzuri`、`node tests/watch.mjs target/debug/tsuzuri` が通る（`suite_tooling kg` は train T2/CI で再確認）。

## 対象外

- `test --affected` が、定数の値の変更などで、変更が届くテストを選ばない誤り。グラフを読む側の別の誤りなので、GC82 で直す。
- 常駐の解析がパニックする誤りと、`E1013` を見落とす誤り。GD18 で直す。

## 実装と検証（2026-12-25）

### 変更ファイル
- `src/check_incremental.rs`: `fill_capture_from_snapshot` で `snap.test_functions`・`snap.bench_functions`（キーは具体化前の関数番号）と `snap.final_module.tests`・`snap.final_module.benches` から `temp_mod.tests`・`temp_mod.benches` を復元するよう修正。単体テスト `gd19_snapshot_capture_keeps_tests_and_benches` を追加（`initial`・`edited`・`same` の 3 状態で単独解析との `tests`・`nodes`・`edges` 完全一致を検証）。
- `tests/server.mjs`: 依存パッケージ付きプロジェクト節の `source` の先頭（`total` より前）に `test` と `bench` を 1 つずつ追加し、10 状態すべてで `serve` と `--no-server` の知識グラフ一致を検証。

### 実行コマンドと結果
- `cargo fmt --all -- --check` → 終了コード 0。
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings` → 終了コード 0（警告なし）。
- `node scripts/slot.mjs -- cargo test --locked --lib incremental::tests::` → `5 passed; 0 failed`。
- `node scripts/slot.mjs -- node tests/server.mjs target/debug/tsuzuri` → 通過（10 状態比較を含む）。
- `node scripts/slot.mjs -- node tests/watch.mjs target/debug/tsuzuri` → 通過。

### 備考・申し送り
- 言語仕様および `tsuzuri-docs` は更新不要（修正後の動作が既に仕様どおり）。
- `repo-kb.mjs build`・`_features/README.md` および T2 全体実行は batch-train 統合フェーズへ先送り。
