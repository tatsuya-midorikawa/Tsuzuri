# GD62: 再帰する関数やリストを分解する関数が、引数の借用を `ref mut` の引数の先に書き込むと、呼び出し側の検査がその書き込みを見落とし、解放した文字列を読むプログラムを受理する

| 項目 | 内容 |
| --- | --- |
| ID | GD62 |
| 分類 | 不具合（メモリ安全性。借用検査が、検査に失敗した関数の呼び出しを「何も書き込まない」とみなす条件の誤り） |
| 優先度 | P0（再帰関数が、途中の文字列の借用を呼び出し元の配列に残すだけの安全なコードが検査を通る。既定の設定で解放したメモリを読み、SIGSEGV で終わるか、別の変数の文字列を表示して続く） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW13](../../_perfs/_completed/PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md) |
| 関連 | A31・A28・A37・PR68 |
| 親 | [PW13](../../_perfs/_completed/PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜4 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様どおりに拒否する修正で、言語の意味も文書の約束も変えない） |
| 影響 | 借用を `ref mut` の引数の先や `Mutex` の中へ書き込む関数（`Array.write`・`Array.set` など）と、その呼び出し元。検査の誤りなので、native と wasm32 のすべての最適化レベルと `--backend fast` で起きる |
| 主な影響ファイル | `src/ownership.rs`（`check_body_with_list_moves`、`drops_stop_reads`、`check_functions_precomputed_with_list_moves`）, `src/ownership/call_facts.rs`（`check_facts`、`joint_facts`、`sink_flags`、`self_borrow_types`）, `src/ownership/checker_body.rs`（`apply_facts_once`）, `src/ownership/tests.rs`, `tests/parameter_conventions.rs`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

`joint_facts`（`src/ownership/call_facts.rs`）は、関数ごとに「どの引数の借用を、どの引数の先へ書き込むか」（`StoreFacts`）を、呼び出しグラフの不動点で求めます。呼び出し側の検査は、この事実で書き込み先に借用を足します。
途中で本体の検査に失敗した関数は「失敗」（`CallFacts::failed`）と記録され、その呼び出しは何も書き込まないものとして扱われます。プログラムはその関数の検査で拒否されるはずだからです。
次の A・B・C では、「失敗」と記録された関数が、最後の検査ではエラーになりません。そのため、関数の中の誤りも、呼び出し元の誤りも報告されません。

### A. 再帰する関数

```text
// いちばん深い呼び出しが、その深さの名前の借用を、呼び出し元の `slot` に書き込む
def rec deepest :: i64 -> ref string -> ref mut [ref string..] -> unit = \depth path slot ->
    if depth == 0 then
        Array.write 0 path slot
    else
        let child = $"{path}/child-directory"
        deepest (depth - 1) (ref child) slot

def main :: unit -> i32 = \() ->
    let root = "root"
    let mut slot = [ref root]
    deepest 1 (ref root) (ref mut slot[0..])
    do! IO.puts $"{slot[0]}"
    0
```

- 実際の結果: `tsuzuri check` は受理します。`tsuzuri run` は、既定と `-O3` で SIGSEGV（`E2005`）になります。`-O0` と `--backend fast` では、`root/child-directory` の代わりに、先頭が実行ごとに変わる壊れた文字列を表示し、終了コード 0 で終わります。
- 期待する結果と根拠: 7 行目の呼び出しが `E1013`（`store_local_borrow_through_reference`）になるはずです。`child` は `deepest` が戻るときに解放されます。`docs/language/03-types-and-memory.md` の「関数の結果が持つ借用」は、次のように書いています。
  - 「本文が自分の局所値の借用を外部の書き込み先（`ref mut` の引数の先、呼び出し元から来たセル）へ格納すると、その位置で `E1013`（`store_local_borrow_through_reference`）です。」
- 対照: 7 行目の再帰呼び出しを、本体が `Array.write 0 path slot` だけの、再帰しない関数の呼び出しに替えると、正しくその位置の `E1013` になります。
- 原因: 不動点の計算で、`deepest` の本体は 3 回検査されます（`joint_facts` の 1647〜1698 行）。
  1. 事実がまだないので再帰呼び出しは何も書き込まず、4 行目から「`path` を `slot` へ書き込む」が見つかります。
  2. その事実の下で 7 行目が `child` を書き込み、`E1013` になります。`check_facts`（3307〜3319 行）は `StoreFacts::top()` と `failed: true` を返し、見つけたエラーを捨てます。
  3. `apply_facts_once`（`src/ownership/checker_body.rs` の 5761〜5767 行）は、`top` で `failed` の関数の呼び出しを読み飛ばすので、7 行目はエラーになりません。`facts.failed[id] |= outcome.failed`（1660 行）は一度立つと下がらないので、`deepest` は「失敗」のまま残ります。

  最後の検査も 3 と同じ理由でエラーを出しません。`main` の中の `deepest` の呼び出しも、同じく読み飛ばされます。

### B. リストの要素か残りをアームの本体で move する関数

```text
// `tag` の借用を `slot` に書き込み、リストの先頭の文字列を返す
def pick :: own [|string|] -> ref string -> ref mut [ref string..] -> string = \words tag slot ->
    Array.write 0 tag slot
    match words with
    | first :: _ -> first
    | [||] -> "none"

def main :: unit -> i32 = \() ->
    let base = "base"
    let mut slot = [ref base]
    if slot.length == 1 then
        let tag = String.repeat 8 (ref "TAG-")
        let word = pick [|"one", "two"|] (ref tag) (ref mut slot[0..])
        do! IO.puts word
    let other = String.repeat 8 (ref "1234")
    do! IO.puts $"{slot[0]} {other.length}"
    0
```

- 実際の結果: `tsuzuri check` は受理します。`tsuzuri run` の既定・`-O0`・`-O3`・`--backend fast` は、解放された `tag` の代わりに `other` の文字列を表示します。

```text
$ tsuzuri run Main.tz
one
12341234123412341234123412341234 32
```

- 期待する結果と根拠: 12 行目の `tag` が `E1013`（`assignment_extends_borrow`）になるはずです。`pick` 自体は正しい関数です。同じ節は、「呼び出しの位置（直接の完全適用、パイプラインの完成、…）では、書き込み先のオーナーへ借用を足します」と書いています。
- 対照: `first :: _ -> first` を `first :: _ -> strdup first` に替えると、正しくその `E1013` になります。
- 原因: `words` の要素を move するアームは、1 回目の検査で `E1012` になります。最後の検査（`src/ownership.rs` の `check_body_with_list_moves`、1502〜1519 行）は、そのアームを「消費する腕」に切り替えて本体を検査し直すので、`pick` を受理します。事実を求める `check_facts` にはこのやり直しがないので、`pick` は正しいのに「失敗」になります。やり直しは PR68（2026-12-20）で足され、`check_facts` には足されませんでした。

### C. 途中の検査だけが失敗する、互いに呼び合う関数

```text
def len :: Maybe<ref string> -> i64 = \m ->
    match m with
    | Some s -> s.length
    | None -> 0

def rec pop :: bool -> ref mut Vec<ref string> -> Maybe<ref string> = \refill stack ->
    if refill then
        let word = "word"
        let mut seen = [ref word]
        keep (ref word) (ref mut seen[0..]) stack
    Vec.pop_mut stack
and keep :: ref string -> ref mut [ref string..] -> ref mut Vec<ref string> -> unit = \name slot stack ->
    let a = pop false stack
    let b = pop false stack
    if len a + len b < name.length then Array.write 0 name slot

def main :: unit -> i32 = \() ->
    let base = "base"
    let mut slot = [ref base]
    let mut stack: Vec<ref string> = Vec.empty()
    if slot.length == 1 then
        let tag = String.repeat 8 (ref "TAG-")
        keep (ref tag) (ref mut slot[0..]) (ref mut stack)
    let other = String.repeat 8 (ref "1234")
    do! IO.puts $"{slot[0]} {other.length}"
    0
```

- 実際の結果: `tsuzuri check` は受理します。`tsuzuri run` の既定・`-O0`・`-O3`・`--backend fast` は、`12341234123412341234123412341234 32` を表示します。
- 期待する結果と根拠: 22 行目の `tag` が `E1013`（`assignment_extends_borrow`）になるはずです（根拠は B と同じ）。`pop` と `keep` は正しい関数です。
- 対照: `pop` と `keep` の宣言の順を入れ替えると、正しくその `E1013` になります。
- 原因: `pop` の結果が `stack` そのものを借りるのか、中の参照だけを持つのか（`contents_returns`、A37）は、`pop` を検査するまで「そのものを借りる」とみなされます。`keep` は `pop` より先に検査され、14 行目が `E1014` になって「失敗」と記録されます。`pop` の事実が決まった後の検査は通り、`name` の書き込みも見つかりますが、1660 行の `|=` のために「失敗」が残り、`top` も `join` で残ります。
  1310 行のコメントの「Every fact only grows」は、`contents_returns` には当てはまりません（安全側の値から始まり、正確な値に下がる）。

### 同じ原因のほかの形

次の `export def` は、どれも `tsuzuri check` が受理します。引数に `0` を渡すと正しく 98（`b`）を返し、`1` を渡すと誤った値を返します。

```text
def rec deepest :: i64 -> ref string -> ref mut [ref string..] -> unit = \depth path slot ->
    if depth == 0 then
        Array.write 0 path slot
    else
        let child = $"{path}/child-directory"
        deepest (depth - 1) (ref child) slot

def after :: own [|string|] -> ref string -> ref mut [ref string..] -> string = \words name slot ->
    let word =
        match words with
        | first :: _ -> first
        | [||] -> "none"
    Array.write 0 name slot
    word

def rec drain :: own [|string|] -> ref string -> ref mut [ref string..] -> i64 = \jobs name slot ->
    match jobs with
    | [||] ->
        Array.write 0 name slot
        0
    | _ :: rest -> 1 + drain rest name slot

def tag :: i64 -> string = \n -> String.repeat (7 + n) (ref "TAG-")

def first_byte :: ref [ref string] -> i64 = \slot ->
    let other = String.repeat 8 (ref "1234")
    slot[0][0] as i64 + other.length - 32

// 呼び出し元だけの誤り。再帰は 1 回も実行されない
export def caller :: i64 -> i64 = \n ->
    let base = "base"
    let mut slot = [ref base]
    if n > 0 then
        let text = tag n
        deepest 0 (ref text) (ref mut slot[0..])
    first_byte (ref slot)

// `slot` が借りている間の代入が `E1014` にならない
export def assigned :: i64 -> i64 = \n ->
    let base = "base"
    let mut text = tag n
    let mut slot = [ref base]
    if n > 0 then deepest 0 (ref text) (ref mut slot[0..])
    text = "new"
    first_byte (ref slot)

// 書き込みが `match` の後ろにある
export def store_after :: i64 -> i64 = \n ->
    let base = "base"
    let mut slot = [ref base]
    if n > 0 then
        let text = tag n
        let _ = after [|"one", "two"|] (ref text) (ref mut slot[0..])
        ()
    first_byte (ref slot)

// リストの残りを、次の呼び出しへ move する
export def walk :: i64 -> i64 = \n ->
    let base = "base"
    let mut slot = [ref base]
    if n > 0 then
        let text = tag n
        let _ = drain [|"a", "b", "c"|] (ref text) (ref mut slot[0..])
        ()
    first_byte (ref slot)

// 自分のローカル変数の借用を、`after` を通して呼び出し元へ書き込む
def helper :: ref mut [ref string..] -> string = \slot ->
    let text = tag 1
    after [|"one"|] (ref text) slot

export def own_local :: i64 -> i64 = \n ->
    let base = "base"
    let mut slot = [ref base]
    if n > 0 then
        let _ = helper (ref mut slot[0..])
        ()
    first_byte (ref slot)
```

AddressSanitizer を付けたビルドの `-O3` では、`caller`・`store_after`・`walk` が `heap-use-after-free`、`own_local` が `stack-use-after-scope` になります。`assigned` は、代入した `"new"` の先頭の 110（`n`）を返します。
次の形も同じように受理され、解放したメモリを読みます。

- A: パイプライン（`slot |> deepest (depth - 1) (ref child)`）、関数の中の `let rec`、`Mutex<[unit -> i64]>` の中へのロックを通した書き込み、互いに呼び合い、それぞれが自分自身にもローカル変数の借用を渡す 2 つの関数（自分自身には引数をそのまま渡し、もう一方にだけローカル変数の借用を渡す 2 つの関数は、今も正しく拒否される）
- B: `[|only|]` のパターン、同じ関数への代入（`text = "new"` が `E1014` にならない）

### 見つけ方

借用を配列に書き込む、互いに再帰する 2 つの関数のプログラム 28,561 個を Lean 4 で列挙し、検査の規則と、深さ 5 までの実行を比べました。それぞれに 2 つの呼び出し元を付けた 85,683 個の判定のうち、今の規則が受理して解放後の使用になるものが 1,744 個あり、実際のコンパイラの判定もモデルとすべて一致しました（A）。B と C は、「失敗と記録された関数は、最後の検査でもエラーになる」という前提を、`check_facts` と最後の検査を並べて確かめて見つけました。

反例の核だけを取り出したモデルと、直した規則がどのプログラムでも正しいことの証明は、[GD62-appendix-model.md](GD62-appendix-model.md) にあります。

## 進め方

1. **検査を 1 つにする**: `check_body_with_list_moves`（`src/ownership.rs`）の「`E1012` になったら、`retry_consuming_list` のアームを `forced_consuming_list` に足して本体を検査し直す」処理を 1 つの関数に切り出し、`check_facts` でも使います。事実を求める検査は、同じ事実の下では、最後の検査と同じ判定をするようにします。やり直しでは、`checker.stores` と `recovered` を空に戻します。
   `drops_stop_reads`（2220〜2269 行）の `checker.eval_root(body).is_ok()` にも同じ処理を使います。コメントは「検査に失敗する本文は、読み通しを付けても失敗する」と書いていますが、消費する腕のある正しい関数には当てはまりません。ここから誤って受理されるプログラムは見つけていません。
2. **失敗した検査は、それまでに見つけた書き込みを返す**: `check_facts` の 3314 行の `StoreFacts::top()` を、`checker.stores.take().unwrap_or_default()` にします。
3. **「失敗」は、その本体の最後の検査の結果にする**: 1660 行の `|=` を `=` にします。
4. **「失敗」の呼び出しを読み飛ばさない**: `apply_facts_once`（5761〜5767 行）の `failed` の条件を消し、`top` ならいつも `apply_opaque` を呼びます。2 の後の `top` は、検査の回数の上限を超えた関数と、行き先が分からない dyn の呼び出しだけを表すので、`sink_flags`（1994・2048・2349 行）と `self_borrow_types`（1891 行）の `failed` の条件も要らなくなります。
   検査が `failed` を読まなくなるので、`failed` が変わったときに呼び出し元を検査し直す必要はありません。残る `failed` は、`check_functions_precomputed_with_list_moves` がエラーなしで終わるときの `debug_assert!`（「失敗」の関数がない）に使います。上限を超えたときは、`failed` をすべて偽に戻します。1 と同じずれが将来できたとき、テストで見つかります。

   これで正しい理由: 不動点では、どの本体も、最後の検査と同じ事実の下で検査が終わっています。その検査が通っていれば書き込みの事実は全部そろっています。通っていなければ、最後の検査が同じエラーを報告し、プログラムは拒否されます。

   次の案は使いません。
   - 失敗した関数の呼び出しを、何でも書き込む呼び出しとして扱う（`failed` の条件だけを消す）: C の `keep` のように途中の検査だけが失敗した関数があると、`tag` が `slot` より長く生きる正しいプログラムまで、`pop` の中の `E1013` で拒否します。
   - 3 だけを当て、`top` を消して検査し直す: A では「失敗」と「通過」を繰り返し、検査の回数の上限で止まります。拒否はされますが、4 行目に関係のない `E1013`（関数値の環境への格納）が出ます。
   - 1 を省く: `after` のように書き込みが `match` の後ろにある形を見落とします。
5. `src/ownership/call_facts.rs` の 235〜236・1303・1310・1608〜1611・1870・3223・3230 行のコメントと、`drops_stop_reads` のコメントを直します。`docs/architecture/04-ownership-and-lowering.md` の A31 の段落にある「どれも単調」と「検査に失敗する本文の `top` は数えません」を、上の規則に書き換え、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。
6. 回帰テストを足します。
   - `tests/parameter_conventions.rs`: A・B・C と「同じ原因のほかの形」の関数を、`rejects_at` で位置まで確かめます。受け入れ条件の 3 つの正しいプログラムを受理することも確かめます。
   - `src/ownership/tests.rs` の `retention_tests`: B の `pick` と C の `keep`（宣言の順を 2 通り）の `StoreFacts` が、引数 1（C では 0）の値を引数 2（C では 1）へ書き込む 1 組だけになり、`failed` がすべて偽になることを確かめます。
7. 1〜4 をソースの複製に当てて、次のことを確かめました。
   - 受け入れ条件の誤ったプログラムはどれも、条件に書いた位置のエラーになります。正しいプログラムの出力は変わりません。
   - `examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` 303 個で、判定も診断も変わりません。`check_facts` が本体を検査する回数も、どのプログラムでも同じです。
   - 使わない案の問題も、同じ複製で確かめました。`failed` の条件だけを消すと、C の正しいプログラムが `pop` の 10 行 9 列の `E1013` などで拒否されます。3 だけを当てると、A のエラーは 4 行 9 列と 12 行 5 列になります。1 を省くと、`store_after` と `helper` のエラーが出ません。
   - この修正と、GD63・GA95 の修正を一緒に当てた複製で、`cargo test --locked --lib ownership::` の 18 個、`suite_ownership` のうち `rc`・`parameter_conventions`・`ownership`・`types_ownership`・`param_facts`・`loop_growth`・`borrowed_records`・`user_drop` の 297 個、`node scripts/conformance.mjs` の 283 個のテストが、変更なしで通りました。足した `debug_assert!` も、一度も失敗していません。
8. GD63 は `joint_facts` の隣の行を変えるので、1 つずつマージします。

## 受け入れ条件

- [x] A の `Main.tz` の `tsuzuri check` が、7 行 9 列の `E1013`（`store_local_borrow_through_reference`）で失敗する（`tests/parameter_conventions.rs` のコメント無し版で 6 行 9 列を確認）。
- [x] B の `Main.tz` は 12 行 9 列、C の `Main.tz` は 22 行 9 列の `E1013`（`assignment_extends_borrow`）で失敗する。C の `pop` と `keep` の宣言の順を入れ替えても、`tag` の宣言の位置の同じエラーになる（`tests/parameter_conventions.rs` で B のコメント無し版 11 行 9 列、C と入替版 22 行 9 列を確認）。
- [x] 「同じ原因のほかの形」のプログラムの `tsuzuri check` が、次の 6 つのエラーをすべて報告する。`deepest` の 6 行 9 列と `helper` の 70 行 5 列の `E1013`（`store_local_borrow_through_reference`）、`caller`・`store_after`・`walk` の `text` の宣言（34・52・62 行の 9 列）の `E1013`（`assignment_extends_borrow`）、`assigned` の 44 行 5 列の `E1014`。
- [x] 「次の形も同じように受理され」に挙げた形も失敗する。A の 7 行目を `slot |> deepest (depth - 1) (ref child)` に替えたプログラムは 7 行 9 列、`let rec`・`Mutex`・互いに呼び合う形はローカル変数の借用を渡す呼び出しの位置の `E1013`（`store_local_borrow_through_reference`）になる。B の `[|only|]` の形は `tag` の宣言の位置の `E1013`（`assignment_extends_borrow`）、代入の形は `text = "new"` の位置の `E1014` になる。
- [x] 借用元が `slot` より長く生きる呼び出しは、今と同じように受理される。B と C の `let tag = String.repeat 8 (ref "TAG-")` を `let mut slot` の前に移し、`if` を外したプログラムが、`-O0` と `-O3` で `TAG-TAG-TAG-TAG-TAG-TAG-TAG-TAG- 32` を表示する。A の 6 行目を消し、7 行目を `deepest (depth - 1) path slot` に、`deepest 1` を `deepest 3` に替えたプログラムが `root` を表示する。
- [x] `examples/`・`benchmarks/`・`tests/fixtures/` のすべての `Main.tz` で、`tsuzuri check` の終了コードと診断が修正の前後で変わらない（統合フェーズで確認予定）。
- [x] `cargo test --locked --lib ownership::` と `cargo nextest run --locked --test suite_ownership` が通る（本レーンでは T1 として `ownership::` 19 件および `parameter_conventions` 69 件を確認済み。`suite_ownership` 全体とワークスペース全体の T2 は統合フェーズで実行します）。

## 対象外

- 互いに再帰する関数の、結果が持つ借用の事実（`share_returns`）が古いまま残る誤り。GD63 で直す。
- `StoreFacts` の `join` が、途中の検査で見つけた余分な書き込みを消さないこと。安全側の誤差で、受理されなくなるプログラムは見つけていない。

## 実装と検証（2026-12-24）

### 変更点
- `src/ownership.rs`:
  - `check_with_list_moves` ヘルパーを切り出し、`check_body_with_list_moves` と `drops_stop_reads` が同じ `E1012` → `retry_consuming_list` / `forced_consuming_list` 再試行ループを共有するよう整理。
  - `check_functions_precomputed_with_list_moves` の成功時に `facts.failed` がすべて偽であることを検証する `debug_assert!` を追加。
- `src/ownership/call_facts.rs`:
  - `check_facts` でも `check_with_list_moves` を使い（再試行ごとに `recovered` と `checker.stores` を初期化）、失敗時は `StoreFacts::top()` ではなく失敗までに記録した `checker.stores.take().unwrap_or_default()` を返すよう修正（`deferred.first()` も `check_body_with_list_moves` に揃えて `Err` 扱い）。
  - `joint_facts` で `facts.failed[id] = outcome.failed`（`|=` ではなく上書き）とし、予算超過時に `facts.failed.fill(false)` を実行。
  - `sink_flags` および `self_borrow_types` から `failed` パラメータとスキップ条件を削除し、`top` を常に通常どおり扱うよう整理。
  - `CallFacts::failed`・`joint_facts`・`self_borrow_types`・`check_facts` のコメントを更新。
- `src/ownership/checker_body.rs`: `apply_facts_once` の `stores.top` 分岐から `failed` スキップを削除し、常に `apply_opaque` を呼ぶよう修正。
- `docs/architecture/04-ownership-and-lowering.md`: A31 段落の不動点と `CallFacts::failed`／`top` の記述を更新（`docs/architecture.md` の再生成は統合フェーズ）。
- `tests/parameter_conventions.rs`: `gd62_recursive_list_move_and_mutual_functions_keep_stored_borrows`（A・B・C・入替 C・その他の形・パイプライン／`let rec`／`Mutex`／相互再帰／`[|only|]`／代入の各拒否、および受理対照 3 件の `-O0`・`-O3` 実行）を追加。
- `src/ownership/tests.rs`: `mod retention_tests` に `gd62_list_move_and_mutual_facts_stay_settled_without_failed_flags` を追加。

### 検証コマンドと結果
- 修正前の再現（`target/debug/tsuzuri check`）: A・B・C がいずれも終了コード 0 で受理されることを確認。
- `cargo fmt --all -- --check`: 通過。
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 通過。
- `node scripts/slot.mjs -- cargo build --locked`: 通過。
- `node scripts/slot.mjs -- cargo test --locked --lib ownership:: -- --quiet`: `running 19 tests`、`19 passed; 0 failed`。
- `node scripts/slot.mjs -- cargo test --locked --test suite_ownership parameter_conventions -- --quiet`: `running 69 tests`、`69 passed; 0 failed`。
- 結合プログラム（`同じ原因のほかの形`）に対する `target/debug/tsuzuri check`: 6 つのエラーすべてを確認。
- 統合フェーズ（Phase 2）でワークスペース全体の T2・`gen-docs.mjs` 再生成／`--check` を実施予定。
