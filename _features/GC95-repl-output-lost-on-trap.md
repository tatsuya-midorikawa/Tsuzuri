# GC95: REPL で `do!` のアクションがトラップするか時間切れになると、それまでに表示した出力が捨てられる

| 項目 | 内容 |
| --- | --- |
| ID | GC95 |
| 分類 | 不具合（出力の消失） |
| 優先度 | P3（トラップの位置と時間切れは報告される。失われるのは、どこまで進んだかを示す出力） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | G13・G34 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（REPL の実行の経路を読んで見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1・2 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（文書のとおりに出力を表示する修正） |
| 影響 | `tsuzuri repl` で、`do!`・`let!` を含む入力（アクション）と、それを含むファイルの `:load`。最適化レベルによらない。`tsuzuri run`・`script` は正しい |
| 主な影響ファイル | `src/driver.rs`（`run_captured`、`run_process`、`capture`）, `src/repl.rs`（`source`、`evaluate`）, `tests/repl.mjs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Act.tz`）:

```text
let xs = [1, 2, 3]
do! IO.puts "before"
do! IO.puts $"{1 / (xs.length - 3)}"
```

- 実際の結果: `Main.tz` に置いて `tsuzuri run` で実行すると、`before` の後にトラップが報告されます。REPL の `:load` では、標準出力は 0 バイトです。

```text
> :load Act.tz
trap: integer division by zero at <repl>/Main.tz:3:16
Act.tz:3:16: error[E2005]: program terminated with signal: 5 (SIGTRAP); integer division, indexing, assert, a contract, or allocation may have trapped
  3 | do! IO.puts $"{1 / (xs.length - 3)}"
    |                ^
  note: frames are not resolved; install llvm-symbolizer or set TSUZURI_LLVM_SYMBOLIZER
```

次の `Spin.tz` を `tsuzuri repl --timeout 3` で `:load` すると、`evaluation exceeded the 3-second limit and was stopped` の `E2005` だけが表示され、`before` は表示されません。ファイルへの書き込みなど、標準出力のほかの効果は残ります。

```text
def spin :: i64 -> i64 = \n ->
    let mut k = n
    while k != 0 do
        k = if k > 1000 then 1 else k + 1
    k
do! IO.puts "before"
do! IO.puts $"{spin 1}"
```

- 期待する結果と根拠: どちらでも、診断の前に `before` が表示されるはずです。`tsuzuri-docs/docs/compiler/cli.md` の「`tsuzuri repl`」: 「`IO<T>` アクションは `do!` 等で実行したときのみ標準出力をそのまま流します」
- 原因（行番号は HEAD `53d32133` のもの）: `src/driver.rs` の `capture`（8541 行）は、子プロセスの標準出力をスレッドで集めます。
  - トラップでは、`capture` は集めた出力を返しますが、`run_process` の失敗の分岐（`if !status.success()`、8334 行から）が、診断だけを返して捨てます。
  - 時間切れでは、`capture` が、集めた出力を受け取らずに `Err` を返します。
  - そのため、`src/repl.rs` の `evaluate`（1337 行）には診断しか届きません。
- 見つけ方: コードを読んで見つけました。モデルは関わらないので、付録はありません。

## 進め方

1. `run_captured` に、失敗したときの標準出力を受け取る引数（`&mut Vec<u8>`）を足し、`RunStdio::Capture` を通して `run_process` と `capture` に渡します。戻り値の型を変えないので、ビルドの失敗など、ほかの `Err` の経路は変わりません。
   - トラップと 0 でない終了コードでは、`capture` が返した出力を入れます。
   - 時間切れでは、それまでに集めた出力を入れます。読み取りのスレッドを `join` して受け取る方法は使いません。プログラムが起動した別のプロセスがパイプを持ち続けると、`join` が終わらないためです（`capture` が猶予を 500 ms に限っているのも同じ理由）。集める先を `Arc<Mutex<Vec<u8>>>` にして、猶予の後にその時点の内容を取り出します。
   - 出力が 16 MiB を超えて止めたときは、今と同じく表示しません。`tests/repl.mjs` の `R11` がこの動作を確かめています。
2. `src/repl.rs` の `source` は、`Body::Action` のときだけ、この出力を診断より先に書き、`flush` します（改行で終わらない出力が、診断の後に回らないようにするため）。式と `let` の入力では、標準出力は値の表示だけに使われるので、変えません。
3. `run_captured_quiet`（文書の例のテスト、G34）の結果は変えません。
4. `tests/repl.mjs` に、`Act.tz` の `:load` と、`Spin.tz` を `--timeout 1` で止める入力の、標準出力を確かめるテストを足します。

## 受け入れ条件

- [ ] `Act.tz` の `:load` が、標準出力に `before` の 1 行を書き、標準エラーに今と同じ `Act.tz:3:16: error[E2005]` を書く。セッションには何も残らない。
- [ ] `Spin.tz` の `:load` で、`before` が標準出力に書かれ、制限時間から 2 秒以内に次の入力に進む。
- [ ] `let z = 1 / (xs.length - 3)` のように、式と `let` がトラップしたときの標準出力は、今と同じく空のまま。
- [ ] `node tests/repl.mjs target/debug/tsuzuri` と `cargo nextest run --locked --workspace` が通る。

## 対象外

- 実行中の出力を 1 行ずつ表示すること。今と同じく、プログラムが終わってからまとめて表示する。プログラム自身が標準エラーに書く `trap:` の行は、今と同じく実行中に表示されるので、端末では `before` より前に出る。
