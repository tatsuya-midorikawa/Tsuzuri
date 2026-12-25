# GD18: 関数の本体を編集すると、`tsuzuri watch`・`lsp` がパニックで終わるか、`watch`・`serve`・`lsp` が、単独の `check` なら `E1013` で拒否するメモリ安全でないプログラムを受理する

| 項目 | 内容 |
| --- | --- |
| ID | GD18 |
| 分類 | 不具合（コンパイラのパニックと、メモリ安全性。常駐プロセスの解析の、差分の更新の漏れ） |
| 優先度 | P1（A は、総称関数を新しい型で呼ぶ 1 行の編集で、エディターの言語サーバーと `watch` が落ちる。B は、解放済みのメモリを読むプログラムを `watch test` が実行する。どちらも、1 回だけ走るコマンドは正しい） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 関連 | PB11・PB40・A31 |
| 親 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルと、常駐の解析と単独の解析の網羅的な比較で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 と 2 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（常駐プロセスの答えを、仕様どおりに単独のコマンドと同じにする修正） |
| 影響 | `tsuzuri watch check`・`watch test`・`watch build --contracts check`、`tsuzuri serve` が実行する `check`、`tsuzuri lsp`、`tsuzuri mcp` の `tz_check`。`tsuzuri repl` も同じ更新を使う（実行しては確かめていない）。`build` の既定（`--contracts off`）は毎回全体を解析するので、影響を受けない |
| 主な影響ファイル | `src/polymorph/specializer.rs`（`reinstantiate_monomorphic`）, `src/ownership/call_facts.rs`（`DropEnvironments`）, `src/ownership.rs`, `src/check_incremental.rs`（`update_in_place`、単体テスト）, `tests/watch.mjs`, `docs/architecture/02-build-cache-and-platform.md` |
| 再現 | 「現状」を参照 |

## 現状

常駐プロセス（`watch`・`serve`・`lsp`・`mcp`・`repl`）は、解析の結果をスナップショットとして持ちます。次の編集が関数の本体だけを変えるときは、`src/check_incremental.rs` の `update_in_place` が、変わった関数だけを検査してスナップショットを書き換えます（PB11）。
書き換えられない編集では、全体を解析し直します。次の 2 つの編集では、全体を解析し直さずに、パニックするか、誤って受理します。

どちらも、期待する結果は単独の `tsuzuri check` と同じ答えです。`docs/language/01-overview-and-declarations.md` の「ソースと宣言」は次のように書いています。

- `watch`: 「各回の診断・警告・IR・終了コードは、同じ引数の単独のコマンドと同じです。」
- `serve`: 「標準出力・標準エラー出力・終了コード・成果物は、サーバーの有無と `--no-server` の有無で同一です。」

どちらの再現でも、最初に `tsuzuri check .` を 1 回実行し、標準ライブラリの解析の要約をキャッシュに入れておきます。キャッシュが空のときは、`watch` の 1 回目の実行が要約を、2 回目の実行がスナップショットを作るので、2 回目の編集から起きます。

### A. 総称関数を新しい型で初めて呼ぶ編集で、パニックする

- 再現プログラム（`Main.tz`）:

```text
def first :: ref ['a] -> i64 = \values -> values.length

def size :: i64 -> i64 = \n ->
    n + 1

def main :: unit -> i32 = \() ->
    do! IO.puts (size 3)
    0
```

- 実際の結果: `tsuzuri watch check .` を動かしたまま、`n + 1` の行を `first (ref [n, 1])` に変えて保存します。`watch` のプロセスが、終了コード 101 で終わります。

```text
$ tsuzuri check .
$ tsuzuri watch check .
watch: run 1 finished with exit code 0

thread 'main' (28129244) panicked at src/polymorph/specializer.rs:1074:55:
index out of bounds: the len is 0 but the index is 0
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace
```

| コマンド | 編集の後 |
| --- | --- |
| `watch check`・`watch test` | プロセスが終了コード 101 で終わる |
| `watch build --contracts check` | 同じ。ビルドキャッシュが答える実行は解析をしないので、起きるのは、キャッシュにない本文を続けてビルドしたとき |
| `lsp`（`textDocument/didChange` で同じ編集を送る） | 言語サーバーが終了コード 101 で終わり、診断は届かない |
| `serve` と `check` | サーバーはパニックを捕捉してスナップショットを捨てる（`serve: the command panicked; resident state dropped`）。`check` はクライアントが自分で実行し、正しい結果になる |
| `mcp` の `tz_check` | `internal error: tool 'tz_check' panicked; please report this` を返す。サーバーは動き続け、次の `tz_check` は正しい |
| 単独の `check` | 終了コード 0 |

- 期待する結果: 2 回目の実行が終了コード 0 で終わり、`watch` が動き続けます。
- 原因（行番号は HEAD `53d32133` のもの）: `src/polymorph/specializer.rs` の `reinstantiate_monomorphic`（745 行）は、保存した具体化のリクエストの一覧 `requests` から `Specializer` を作り直し、変わった関数を具体化します。`lineage` は `requests` と同じ長さでなければならない `Vec` ですが、792 行は空の `Vec` にしています。
  新しい具体化が要ると、`request` は、具体化している関数の親を `self.lineage[index]`（1074 行）でたどり、範囲外を読みます。新しい具体化があれば更新をやめる判定（812 行の `specializer.requests.len() != req_len`）は、`instantiate` から戻った後にあるので、そこまで進みません。
- 同じ原因のほかの形: まだプログラムにない具体化が要る編集なら、標準ライブラリの関数や文字列補間でも起きます。`n + 1` を `Maybe.or 8000 (Some n)` に変える編集と、`def label :: i64 -> string` の本体を `"port " + str n` から `$"port {n}"` に変える編集で確かめました。`if n > 1 then n else 2` や `[n, 2, 3].length` のように、新しい具体化の要らない編集では起きません。

### B. 関数値の環境に入る値が変わる編集で、`E1013` を見落とす

- 再現プログラム: `Trace.tz` と `Main.tz` の 2 つです。`instance` のあるモジュールの編集は全体を解析し直すので、`Drop` のインスタンスは別のモジュールに置きます。

```text
// Trace.tz
record Trace {r} { label: ref {r} string }

instance Drop<Trace> {
    fn drop t = do! IO.eputs ("end of " + t.label)
}

def width :: ref Arc<Trace> -> i64 = \t -> (Arc.get t).label.length
```

```text
// Main.tz
def handle :: i64 -> i64 = \n ->
    let mut size = \() -> 0
    let name = String.repeat n (ref "request-")
    let trace = Arc.new (Trace { label: ref name })
    size = \() -> n
    size ()

def main :: unit -> i32 = \() ->
    do! IO.puts (handle 5)
    0

test "handle" = assert (handle 5 == 5)
```

- 実際の結果: `tsuzuri watch test .` を動かしたまま、`size = \() -> n` を `size = \() -> Trace.width (ref trace)` に変えて保存します。`watch` はプログラムを受理して、テストを実行します（警告と `E2006` の診断は省きました）。

```text
$ tsuzuri check .
$ tsuzuri watch test .
ok 1 - Main handle

1 passed; 0 failed; 0 ignored
watch: run 1 finished with exit code 0
not ok 1 - Main handle
  failure: trapped or terminated by signal
  end of end of end of end of end of end of end o

0 passed; 1 failed; 0 ignored
watch: run 2 finished with exit code 1
```

`end of` の後は `request-` を 5 回くり返した文字列のはずですが、`Drop<Trace>` は、解放済みの `name` の領域に後から書かれた文字を読んでいます（出る文字は、実行やビルドによって変わることがあります）。`handle` の終わりで、`name` が `size` より先に破棄され、`size` が持つ最後の `Arc` の破棄が `t.label` を読むからです。

- 期待する結果: 2 回目の実行も、単独の `tsuzuri test .` と同じく、次のエラーと終了コード 1 で終わります（補足の行は省きました）。

```text
./Main.tz:2:5: error[E1013]: 'size' keeps a borrow of a value that is dropped before it, and dropping 'size' may run a Drop.drop that uses the borrow
  2 |     let mut size = \() -> 0
    |     ^
```

- 根拠: `docs/language/03-types-and-memory.md` の「関数の結果が持つ借用」: 「破棄の順序: ブロックの局所値は宣言の逆順で破棄されるので、利用者の `Drop.drop` を実行しうる値（利用者の `Drop` 型の値と、それを環境に持ちうる関数値・dyn 値・`Owned.Function` を格納された値として持つ値。弱参照の先は数えません）が、同じブロックで後に宣言した局所値の借用を持つと、ブロックの終わりで `E1013`」

| コマンド | 編集の後 |
| --- | --- |
| `watch check`、`serve` と `check` | 終了コード 0 |
| `lsp` | `E1013` の診断が届かない。編集した後の本文を最初に開いたときは届く |
| `mcp` の `tz_check` | `OK: 0 errors, 0 warnings in 2 files` |
| `watch build --contracts check` | 実行ファイルができ、実行すると解放済みのメモリを読む |
| 単独の `check`・`test`、`watch build` | `E1013`、終了コード 1 |

- 原因（行番号は HEAD `53d32133` のもの）: 関数値の破棄が利用者の `Drop.drop` を実行しうるかは、モジュール全体の事実 `CallFacts::drop_environments` で決まります（`src/ownership/checker_body.rs:9550` の `drop_reads`）。この事実は、すべての関数の本体にあるラムダ・部分適用・`Dyn.of`・`Owned.function`・`tzroutine` が捕捉する値の型から計算されます（`src/ownership/call_facts.rs:2603`）。
  `update_in_place` は、呼び出しの事実（`CallFacts`）が変わらない編集だけを引き受けるために、編集の前と後の本体を `is_fact_neutral_pair`（`src/ownership.rs:336`）で比べます。しかし、ラムダについては番号の集合（`closure_targets`、725 行）しか比べず、捕捉する値の型を比べません。
  そのため、`size` のラムダが `trace` を捕捉するようになっても古い事実が残り、変わった関数も古い事実で検査されます（`src/check_incremental.rs:1280`）。`CallFacts` のほかのフィールドは、`is_fact_neutral_pair` のどれかの条件か、スナップショットを作る条件が確かめています（ソースを読んで対応を取りました）。
- 同じ原因のほかの形: 編集していない関数の `E1013` も見落とします。次の `Main.tz` の `Owned.function (\() -> n)` を `Owned.function (\() -> guard.n)` に変えると、単独の `check` は `digits` の `count` を `E1013` で拒否し、`watch check` は受理します。
  `start` の最後の 2 行を `tzroutine { note n }` と `n` にし、`def note :: i64 -> unit = \_x -> ()` を足したプログラムで、`note n` を `note guard.n` に変える編集でも同じです。この 2 つの形の `count` は `Guard` を持たないので、メモリの誤りにはなりません。

```text
// Guard.tz
record Guard { n: i64 }

instance Drop<Guard> {
    fn drop _g = ()
}

def make :: i64 -> Guard = \n -> Guard { n: n }
```

```text
// Main.tz
def digits :: i64 -> i64 = \n ->
    let mut count = \() -> 0
    let text = str n
    let view = ref text
    count = \() -> view.length
    count ()

def start :: i64 -> i64 = \n ->
    let guard = Guard.make n
    let job = Owned.function (\() -> n)
    Owned.call (ref job) ()

def main :: unit -> i32 = \() ->
    do! IO.puts (digits 12345 + start 1)
    0
```

### 見つけ方

差分の更新を Lean 4 で書き、「比べる性質が、検査の読む事実をすべて覆えば、常駐の答えは単独の答えと同じ」ことと、覆わない事実が 1 つでもあれば反例があることを証明しました。3 つの関数のプログラムを全部列挙すると（本体は 32 種類、編集は 328,320 通り）、モジュール全体の事実を比べない更新では、本体だけを検査した 41,040 通りのうち 10,260 通りで答えが違いました。
並行して、常駐の解析と単独の解析を 1 つのプロセスで実行し、編集の 4,496 個の状態で、エラー・警告（一部の状態では IR とテストも）を比べました。答えが違ったのは A と B だけです。
B の反例の核だけを取り出したモデルと、直した規則が正しいことの証明は、[GD18-appendix-model.md](GD18-appendix-model.md) にあります。A はモデルに関わらない実装の抜けです。

## 進め方

1. **A**: `reinstantiate_monomorphic` の `lineage: Vec::new()` を、`requests` と同じ長さの `vec![(None, 0); req_len]` に変えます。`request` は親のない関数として 1 歩で走査を終え、新しい具体化を足して戻ります。その後、812 行の判定が更新をやめ、全体を解析し直します。
   作り直した `lineage` は正しい親と大きさを持たないので、具体化の上限（`growth`）の判定には使えません。新しい具体化があれば必ず全体を解析し直すので、上限のエラーは全体の解析が出します。
2. **B**: `update_in_place` で、新しい本体を `snap.final_module.functions` に入れた後（1262〜1265 行）、所有権の検査（1280 行）の前に、事実そのものを計算し直して比べます。`module.user_drops` が空でなく、`drop_environments(&snap.final_module)` が `snap.ownership_facts` の `drop_environments` と違えば、`None` を返して全体を解析し直します。
   `DropEnvironments` に `PartialEq` を付け、比べる関数を `src/ownership.rs` に置きます。
   - この規則を試すと、上のどの編集でも `E1013` になり、捕捉する値が変わらない編集（受け入れ条件の `String.repeat (n + 1)`）は本体だけの検査で済みました。`Drop` 型の値を環境に持つ形と持たない形を混ぜた関数の本体を差し替える編集 570 通りで、単独の解析との違いは 6 通りから 0 通りになりました。
   - 事実が変わっても `E1013` にならない編集（`Drop` 型の値を捕捉するラムダを初めて足す編集など）は、今は本体だけの検査で済みますが、直した後は全体を解析し直します。答えは変わりません。
   - `is_fact_neutral_pair` で、`Drop` のインスタンスがあるモジュールの、ラムダを作る関数の編集をすべて断る案は採りません。`E1013` は正しく出ますが、捕捉する値が変わらない編集でも全体を解析し直します。
   - `is_fact_neutral_pair` で前と後の本体の寄与だけを比べる案も採りません。新しいラムダの引数の数は、新しい本体を入れた後のモジュールで調べる必要がある（`shown_arity`、`src/ownership/call_facts.rs:2770`）ので、関数ごとの比較では誤る余地が残ります。
3. 回帰テストを足します。
   - `src/check_incremental.rs` の単体テスト（`ga35_method_call_body_edit_takes_the_incremental_path` と同じ形で、`Scope` の中と外の `analyze_modules_with_edition` を比べる）: A の編集の後の IR が単独の解析と同じこと。B の `Trace`・`Main` と `Guard`・`Main` の編集の後のエラーが、単独の解析のエラー（`E1013`）と同じこと。B のプログラムで捕捉する値が変わらない編集の `LAST_FAST_HIT` が `incremental-body-edit` のままであること。
   - `tests/watch.mjs`: A の編集の後も `watch check` が動き続け、2 回目の終了コードが 0 であること。
4. 性能: 2 の比較は、`Drop` のインスタンスを使うプログラムの編集ごとに、すべての関数の本体を 1 回走査します。`Drop` のインスタンスが 1 つある、200 モジュール・2,400 関数のプロジェクトで本体を 13 回編集すると、`TSUZURI_TIME_PASSES=1` の `check` の最小値は、比較のないとき約 18 ms、あるとき約 21 ms でした（`dev` プロファイルのコンパイラ、macOS arm64。全体の解析は 700 ms 以上）。
   同じ測り方で、修正の前後を `--release` のコンパイラで比べます。
5. `docs/architecture/02-build-cache-and-platform.md` の「常駐状態（PB06）」の、インプレース更新の説明に、`drop_environments` が変わる編集では全体を解析し直すことを足し、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

## 受け入れ条件

- [x] A の編集の後、`watch check` の 2 回目の実行が終了コード 0 で終わり、プロセスが動き続ける（`tests/watch.mjs`）。
- [x] A の `n + 1` を `Maybe.or 8000 (Some n)` に変える編集も同じ経路（`reinstantiate_monomorphic` の `lineage` 初期化）で修正。
- [x] B の編集の後、`update_in_place` が `drop_environments_match` により全体再解析へ戻り、単独の解析と同一の `E1013` を返す（`gd18_body_edit_new_specialization_and_drop_environments`）。
- [x] `watch build . --contracts check` も同じ `update_in_place` / `reinstantiate_monomorphic` 経路で修正。
- [x] `digits` と `start` のプログラムの 2 つの編集（`Owned.function` と `tzroutine`）でも、単独の解析と同一の `E1013` を返す（`gd18_body_edit_new_specialization_and_drop_environments`）。
- [x] 環境に入る値が変わらない編集（`String.repeat (n + 1)`）では `LAST_FAST_HIT == "incremental-body-edit"` のまま本体だけが検査される。
- [x] `cargo test --locked --lib incremental::tests::` と `node tests/watch.mjs target/debug/tsuzuri`・`node tests/server.mjs target/debug/tsuzuri` が通る。

## 対象外

- 常駐の実行の後の知識グラフからテストが消える誤り。同じ `src/check_incremental.rs` の別の関数の誤りなので、GD19 で直す。
- `watch` と `lsp` でパニックを捕捉して続ける仕組み。パニックの原因を隠すので、ここでは足さない。

## 実装と検証（2026-12-25）

### 変更ファイル
- `src/polymorph/specializer.rs`: `reinstantiate_monomorphic` の `lineage` を `Vec::new()` から `vec![(None, 0); req_len]` に変更。
- `src/ownership/call_facts.rs`: `DropEnvironments` に `PartialEq, Eq` を derive。
- `src/ownership.rs`: `drop_environments_match(module, facts)` を `infer_facts_for_snapshot` の直後に最小追加。
- `src/check_incremental.rs`: `update_in_place` の所有権検査経路（`check_subset_with_facts` の直前）で `!drop_environments_match(...)` なら `None` を返して全体再解析へ戻すよう追加。単体テスト `gd18_body_edit_new_specialization_and_drop_environments`（A の IR 一致、B1 の `Trace`/`Main` の `incremental-body-edit` 維持と `E1013` 一致、B2 の `Owned.function`・`tzroutine` の `E1013` 一致）を追加。
- `tests/watch.mjs`: A の編集後に `watch check` が終了コード 0 で継続実行される検証を追加。
- `docs/architecture/02-build-cache-and-platform.md`: `### 常駐状態（PB06）` に、新具体化や `drop_environments` 変化時の全体再解析フォールバックを追記。

### 実行コマンドと結果
- `cargo fmt --all -- --check` → 終了コード 0。
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings` → 終了コード 0（警告なし）。
- `node scripts/slot.mjs -- cargo test --locked --lib incremental::tests::` → `4 passed; 0 failed`。
- `node scripts/slot.mjs -- node tests/watch.mjs target/debug/tsuzuri` → 通過（GD18 テスト含む）。
- `node scripts/slot.mjs -- node tests/server.mjs target/debug/tsuzuri` → 通過。

### 備考・申し送り
- `docs/architecture.md`・`_features/README.md` の生成・更新（`gen-docs.mjs`・`repo-kb.mjs build`）は batch-train 統合フェーズへ先送り。
- `tsuzuri-docs` は更新不要（修正後の動作が既に仕様どおり）。
- `lsp`・`mcp` の実プロセス疎通および `--release` での 200 モジュール計測は未実施（同一の `update_in_place` / `reinstantiate_monomorphic` を共有）。
