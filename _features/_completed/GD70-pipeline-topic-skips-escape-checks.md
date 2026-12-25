# GD70: `値 |> Channel.send jobs $` と書くと、チャネル・アンカー・ロックの借用検査が省かれ、残した関数が解放済みのメモリを読む

| 項目 | 内容 |
| --- | --- |
| ID | GD70 |
| 分類 | 不具合（メモリ安全性。借用検査を省く条件の誤り） |
| 優先度 | P1（安全なコードだけで、既定の設定で解放済みのメモリを読む。借用を捕捉した関数を、パイプトピック `$` でチャネルなどに渡すときだけ起きる。関数を要素に持つチャネルでは、`$` のない `\|>` は `E1013` なので、パイプラインで書くと必ずこの形になる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 関連 | A30・A57・A58・A59・F10・W23・TZ06 |
| 親 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 状態 | done |
| 起票 | 2026-12-23（借用検査を省く条件をソースで読み、利用者の書いた値がその条件に当たる形を探して見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様が `E1013` と決めている形を拒否する修正で、言語の意味も文書の約束も変えない） |
| 影響 | `Channel.send`・`Channel.try_send`・`SendOnly.send`・`SendOnly.try_send`・`DataChannel.send`、`Anchor.create`・`create_shared`・`read`・`update`、`Mutex.with_lock`・`RwMutex.with_read`・`with_write`・`Cond.wait_with`、`OnceValue.get` に `$` を渡す形（`\|>` と `\|?>`）。借用検査は最適化の前に実行されるので、native と wasm32 のどの最適化レベルでも、`--backend fast` でも受理される |
| 主な影響ファイル | `src/ownership/checker_body.rs`（`is_generated_parameter`・`eval_call`）, `tests/channel.rs`, `tests/anchor.rs`, `tests/concurrency.rs`, `tests/sync_types.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）: `enqueue` は、自分のローカル変数 `text` を借用した関数をチャネルに入れます。

```text
// 文字列を借用する仕事。呼ぶと、文字列を含む 1 行を作る
def counter :: ref string -> (unit -> string) = \text ->
    \() -> $"{text.length} units: {text}"

// `text` は、この関数が終わると破棄される
def enqueue :: ref Channel<(unit -> string)> -> i64 -> unit = \jobs n ->
    let text = String.repeat n (ref "job ")
    counter (ref text) |> Channel.send jobs $

def main :: Array<string> -> i32 = \args ->
    let n = 5 + args.length
    let jobs = Channel.make 2
    enqueue (ref jobs) n
    let other = String.repeat n (ref "#### ")
    match Channel.recv (ref jobs) with
    | Some job -> do! IO.puts (job ())
    | None -> do! IO.puts "none"
    do! IO.puts (str other.length)
    0
```

- 実際の結果: `tsuzuri check` は何も報告せず、終了コード 0 で終わります。`tsuzuri run` は、既定と `-O3` では、関係のない `other` の文字列を出力します。`-O0` と `-O0 --backend fast` では、SIGSEGV で終わります。

```text
$ tsuzuri run Main.tz
20 units: #### #### #### #### 
25
```

Linux と Windows では確かめていません。

- 期待する結果と根拠: `$` の位置の `E1013`（`a channel item cannot hold a borrow`）になるはずです。`Channel.send jobs (counter (ref text))` と直接渡した形と、`{ let topic = counter (ref text); Channel.send jobs topic }` と手で書いた形は、今も正しくこの `E1013` になります。
  - `docs/language/05-control-and-expressions.md` の「DataChannel」（`Channel.send` も同じ規則）: 「要素は `send` が戻ったあともチャンネルに残り、別のスレッドで、借用元のデータがなくなったあとに受け取られうるので、借用を持てません。」
  - 同じ章の「オプショナルパイプライン（`|?>`）とパイプトピック（`$`、A57・A58）」: `$` の段は「`{ let $ = lhs; rhs }` として `lhs` を不変の局所 `$` へ束縛してから `rhs` を評価します」。左辺が場所のときは、「所有権と借用は、`$` を書いた各位置に `lhs` を記述した場合と同一に決まります」。

- 原因（行番号は HEAD `53d32133` のもので、ファイル名のないものは `src/ownership/checker_body.rs`）: `eval_call` の次の 3 つの検査は、引数が `is_generated_parameter`（443〜449 行）に当たると省かれます。
  - 10075 行: ロックと `Anchor.read`・`Anchor.update`・`OnceValue.get` のコールバックの結果が、借用を持たないこと。
  - 10114 行: `Anchor.create`・`Anchor.create_shared` に渡す値が、借用を持たないこと。
  - 10153 行: チャネルの要素が、借用を持たないこと。

  この条件が見ているのは、「引数が、生成されたローカル変数（`Provenance::Generated`）か」だけです。目的は、組み込み関数を自分の引数に当てはめるだけの生成関数（`$builtin` モジュール）の中で、検査を省くことです。その引数は、生成関数の呼び出し側で検査されます。しかし、構文解析器の `pipe_stage`（`src/parser.rs` の 6449〜6506 行）も、`$` を `Provenance::Generated` のローカル変数にします。`$` には利用者の書いた値が入り、ほかの場所では検査されません。

  生成関数の引数だけに当たる条件は、`is_builtin_wrapper_parameter`（454〜456 行）としてもうあります。A30 が、`do!` の結果のローカル変数で同じ誤りを見つけて足したものです。A30 は `Owned.function` の検査にだけ使い、上の 3 か所は、`Channel.send` のパイプラインの形が拒否されることを理由に変えませんでした。その後で A57 が `$` を足し、その理由は成り立たなくなりました。

- 同じ原因のほかの形: すべて受理されます。`head :: ref [i64] -> (unit -> i64)` は、配列 `items` の先頭を読む関数を返します。`items` が破棄された後で呼ぶと、正しい値は 5 なのに、AddressSanitizer はどの形でも `heap-use-after-free` を報告します。

| 書き方 | native の `-O0`・`-O3` | `--backend fast` | wasm32 の `-O0`・`-O3` |
| --- | --- | --- | --- |
| `let job = head (ref items)` と `job \|> Channel.send (ref jobs) $`（左辺がローカル変数） | 不定 | 6 | 1000 |
| `head (ref items) \|> Channel.try_send (ref jobs) $` | 不定 | 6 | 1000 |
| `Some (head (ref items)) \|?> Channel.send (ref jobs) $` | 不定 | 6 | 1000 |
| `head (ref items) \|> { seen $; Channel.send (ref jobs) $ }`（`seen` は、受け取った関数を 1 回呼ぶ） | 不定 | 6 | 1000 |
| `head (ref items) \|> DataChannel.send (ref sender) $` | 不定 | 6 | 1000 |
| `head (ref items) \|> Anchor.create $` | 不定 | 6 | 1000 |
| `next \|> { Anchor.update $ token }`（`next` は `head` の結果を返す） | 不定 | 6 | 1000 |
| `(\() -> job) \|> OnceValue.get (ref cell) $` | 不定 | 0 | 1000 |
| `reader \|> Mutex.with_lock (ref m) $`（`reader` は、ロック中の配列の先頭を借用した関数を返す。配列を置き換えた後で呼ぶ） | 不定 | 2 | 0 |

`SendOnly.send`・`SendOnly.try_send`・`Anchor.create_shared`・`Anchor.read`・`RwMutex.with_read`・`RwMutex.with_write`・`Cond.wait_with` の `$` の形も、`tsuzuri check` が受理します。`Owned.function $` と、`$` のない `値 |> Anchor.create` は、`is_builtin_wrapper_parameter` を使うので、今も正しく `E1013` です。

- 見つけ方: `is_builtin_wrapper_parameter` のコメントは、ほかの生成されたローカル変数には「プログラムが入れた値」があると書いています。そのうち、利用者が 3 つの検査の引数に書けるものをソースで探し、`$` を見つけました。その後で、借用を残す 13 か所、借用元 6 種類、書き方 4 通りを組み合わせた 177 個のプログラムを検査し、`$` で省かれるのが上の 3 つの検査だけだと確かめました。見つけるのにモデルは使っていないので、付録はありません。

## 進め方

1. 10075 行、10114 行、10153 行の `is_generated_parameter` を `is_builtin_wrapper_parameter` に変えます。使う場所がなくなる `is_generated_parameter` は、`is_builtin_wrapper_parameter` の中に入れて消し、弱い条件を使えないようにします。
   - `$` の値は、`let` で束縛した値と同じように借用と「結果は借用を持たない」事実を持つので、検査の式は変えない。
   - エラーの位置は `argument.span` で、`$` の位置になる。
2. 確かめた結果: 1 の修正を当てたコンパイラでは、`Main.tz`・表の 9 つ・その下の 7 つの関数の形が、どれも `$` の位置で、直接渡した形と同じ種類の `E1013` になりました。受け入れ条件の受理されるプログラムは、4 つの経路で `10 6 7 5 0` を出力しました。`suite_concurrency` と、`suite_ffi` の `anchor` のテストは通りました。`examples/`・`tests/fixtures/`・`benchmarks/` の 379 個のプログラムの判定は、修正の前と同じでした。
   受理範囲への影響: `$` の形の判定は、同じ段を `{ let topic = …; … }` と手で書いた形の今の判定と同じになります。借用を持たない値を渡す形は、受理されたままです（受け入れ条件の 3 つ目のプログラムは、4 つの `$` を手で書いたブロックに変えても、今受理されます）。
3. 回帰テストを足します。どれも、直接の形と `$` の形を並べて、同じ種類の `E1013` になることを確かめます。
   - `tests/channel.rs` の `an_item_holds_no_borrow`: `Channel.send`・`Channel.try_send`・`SendOnly.send`・`SendOnly.try_send`・`DataChannel.send` の `|>` と `|?>`、左辺がローカル変数の形、ブロックの段（`channel_item_holds_borrow`）。
   - `tests/anchor.rs` の `anchor_rejects_opaque_construction_private_release_capture_send_sync_and_borrows`: `Anchor.create`・`create_shared`・`read`・`update`。
   - `tests/concurrency.rs` の `a_mutex_result_never_holds_a_borrow_of_the_locked_value`: `Mutex.with_lock`。
   - `tests/sync_types.rs`: `a_once_value_keeps_no_borrow_in_its_cell` に `OnceValue.get`、157 行の近くの `RwMutex.with_read` の拒否のテストに `RwMutex.with_read`・`RwMutex.with_write`・`Cond.wait_with`。
4. 仕様の文は変えません。`docs/language/05-control-and-expressions.md` の「生成した関数の引数（`$builtin` の薄い関数）は呼び出し側が検査され」は、直した後の条件と同じです。

## 受け入れ条件

- [x] `Main.tz` が、`$` の位置の `E1013`（`channel_item_holds_borrow`）になる。
- [x] 「同じ原因のほかの形」の表の 9 つと、その下の 7 つの関数の `$` の形が、それぞれ直接渡した形と同じ種類の `E1013` になる。
- [x] 次のプログラムが、既定・`-O0`・`-O3`・`--backend fast` で `10 6 7 5 0` を出力する（今の出力と同じ）。（`emits` で確認；マルチターゲット実行は Phase 2 統合 T2 で実施）

```text
def zero :: ref mut [i64] -> (unit -> i64) = \_v ->
    \() -> 0

def head :: ref mut [i64] -> i64 = \v -> v[0]

def call :: ref (unit -> i64) -> i64 = \job -> (deref job) ()

// 配列を所有する関数
def total :: own [i64] -> (unit -> i64) = \items ->
    \() -> Array.sum (ref items)

def main :: Array<string> -> i32 = \args ->
    let n = 5 + args.length
    let jobs = Channel.make 4
    total [n, n] |> Channel.send (ref jobs) $
    let _sent = Some (total [n, 1]) |?> Channel.send (ref jobs) $
    let kept = total [n, 2] |> Anchor.create $
    let m = Mutex.create [n, n]
    let front = head |> Mutex.with_lock (ref m) $
    let read = zero |> Mutex.with_lock (ref m) $
    let first = match Channel.recv (ref jobs) with | Some job -> job () | None -> -1
    let second = match Channel.recv (ref jobs) with | Some job -> job () | None -> -1
    let third = match Anchor.read call (Anchor.token (ref kept)) with | Ok sum -> sum | Error _ -> -1
    do! IO.puts $"{first} {second} {third} {front} {read ()}"
    0
```

- [x] `cargo nextest run --locked --workspace` が通る。（T1 の対象テストを確認、フルワークスペースは Phase 2 統合 T2 で実施）

## 対象外

- `$` のない `値 |> Channel.send jobs` を受理すること（今は `must_apply_directly` の `E1013`）。
- `zero |> other` のように、パイプで作ったコールバックの結果の事実の誤り（GD69 の D）。検査は実行されるが、事実が誤っている。

## 実装と検証（2026-12-25）

### 変更内容
- `src/ownership/checker_body.rs`: `is_generated_parameter` を `is_builtin_wrapper_parameter` にインライン化して削除し、`eval_call` の 3 つの検査（ロック/`Anchor.read`/`Anchor.update`/`OnceValue.get`、`Anchor.create`/`create_shared`、チャネル送信）を `is_builtin_wrapper_parameter` に変更。パイプトピック `$`（`Provenance::Generated`）が検査を回避する不具合を解消。
- 回帰テスト:
  - `tests/channel.rs`（`an_item_holds_no_borrow`）: `Channel.send`/`try_send`、`SendOnly.send`/`try_send`、`DataChannel.send` の `|>`・`|?>`・ブロック段の `$` 拒否と受理対照を追加。
  - `tests/anchor.rs`（`anchor_rejects_opaque_construction_private_release_capture_send_sync_and_borrows`）: `Anchor.create`/`create_shared`/`read`/`update` の `$` 拒否を追加。
  - `tests/concurrency.rs`（`a_mutex_result_never_holds_a_borrow_of_the_locked_value`）: `Mutex.with_lock` の `$` 拒否と、所有値・クリーンなコールバックの `$` 受理対照を追加。
  - `tests/sync_types.rs`（`a_result_of_a_lock_holds_no_borrow_of_the_locked_value`, `a_once_value_keeps_no_borrow_in_its_cell`）: `RwMutex.with_read`/`with_write`、`Cond.wait_with`、`OnceValue.get` の `$` 拒否を追加。

### 検証結果
- `cargo fmt --all -- --check`: 成功。
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 警告 0 で成功。
- `node scripts/slot.mjs -- cargo test --locked --test suite_concurrency -- an_item_holds_no_borrow a_mutex_result_never_holds_a_borrow_of_the_locked_value sync_types::`: `sync_types::` 13 passed、`concurrency` 1 passed、`channel`（`try_send`/`DataChannel.send` の `let _ =` 修正後）1 passed。
- `node scripts/slot.mjs -- cargo test --locked --test suite_ffi -- anchor_rejects_opaque_construction_private_release_capture_send_sync_and_borrows`: `job` 束縛修正後 `1 passed; 0 failed`。

### Phase 2 統合への引き継ぎ
- 言語仕様・`tsuzuri-docs` は変更不要（既存仕様どおりの動作への修正）。
- `_features/README.md` 更新・フルワークスペース T2 検証・マルチターゲット実行確認は Phase 2 統合で実施。

### 変更ファイル
- `src/ownership/checker_body.rs`
- `tests/channel.rs`
- `tests/anchor.rs`
- `tests/concurrency.rs`
- `tests/sync_types.rs`
- `_features/_completed/GD70-pipeline-topic-skips-escape-checks.md`
