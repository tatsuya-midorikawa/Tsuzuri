# GB60: `tsuzuri kg diagram ownership` が、受理されたプログラムの変数を「移動か解放の後に借用した」と描き、100 件より後の出来事を知らせずに省く

| 項目 | 内容 |
| --- | --- |
| ID | GB60 |
| 分類 | 不具合（ツールの誤った出力。所有権の図と表） |
| 優先度 | P2（`if`・`match` の片方で移動するだけのコードで、`E1012` になるはずの遷移が描かれる。B〜E だけなら P3。コンパイルされるプログラムは誤らない） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 関連 | G30・G26 |
| 親 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索とソースの読解で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。`Moved` と `Dropped` の後の出来事をその前の状態から描き、図が静的近似であることを文書に書く |
| 影響 | `tsuzuri kg diagram ownership` と MCP の `tz_diagram`。B は `target/tz/kg/facts/*.jsonl` の `drop` の位置も誤る |
| 主な影響ファイル | `src/diagram/ownership.rs`（`variable_diagram`・`markdown`）, `src/diagram/input.rs`（`Param`・`FactRow`）, `src/ownership_control.rs`（`finish_return_scope`）, `src/kg/dependency.rs`（`GRAPH_FORMAT`）, `tests/diagram.rs`, `tests/kg.rs` |
| 再現 | 「現状」を参照 |

## 現状

再現プログラム（フォルダー `own` の `Main.tz`。`tsuzuri run .` は `9` を出力します）:

```text
def eat :: own string -> i64 = \s -> s.length

def look :: ref string -> i64 = \s -> s.length

def push :: ref mut Vec<i64> -> unit = \v -> Vec.push 1 v

def (|Short|_|) :: ref string -> bool = \text -> text.length < 3

// A
def branch :: bool -> i64 = \c ->
    let s = "a" + "b"
    if c then
        eat s
    else
        look s

// B
def tail :: unit -> i64 = \() ->
    let s = "a" + "b"
    return look s

// D
def fill :: ref mut Vec<i64> -> unit = \v -> push v

// E
def size :: unit -> i64 = \() ->
    let s = "a" + "bcd"
    match s with
    | Short -> 1
    | _ -> 2

def main :: unit -> i32 = \() ->
    let mut v: Vec<i64> = Vec.empty()
    fill v
    do! IO.puts (branch true + branch false + tail () + size () + v.length)
    0
```

`tsuzuri kg diagram ownership <関数>` の結果です。行番号は HEAD `53d32133` のものです。

| 関数 | 描かれる状態の列 | 正しい状態の列 |
| --- | --- | --- |
| `branch` | `Owned → Moved → Borrowed` | `Owned → Moved` と `Owned → Borrowed` |
| `tail` | `Owned → Dropped → Borrowed → Owned → Dropped` | `Owned → Borrowed → Owned → Dropped` |
| `fill` | `Owned → Borrowed` | `BorrowedMut → BorrowedMut` |

### A. 別のパスの出来事を 1 本の列につなぐ

- 期待する結果と根拠: `docs/language/03-types-and-memory.md` の「Ownership / Borrowing」は「すでに所有権を他者へ移動させた後の変数を再度読み取ろうとするコードは、コンパイル時に `E1012` エラーとして厳密に拒否されます。」と書いています。受理されたプログラムに `Moved → Borrowed` はありません。
- 原因: `src/diagram/ownership.rs` の `markdown` は出来事をソースの位置の順に並べ（137 行）、`variable_diagram`（64〜97 行）は、どの出来事も 1 つ前の出来事の状態から始めます。`then` で移動した後に、`else` の借用が続きます。事実の行には、分岐の情報も、代入の出来事もありません。
- 同じ原因のほかの形（`s` は文字列のローカル変数）:

| コード | 描かれる状態の列 |
| --- | --- |
| `match n with \| 0 -> eat s \| _ -> look s` | `Owned → Moved → Borrowed` |
| `if n < 0 then return 0` の後に `look s + n` | `Owned → Dropped → Borrowed → Owned → Dropped` |
| `let n = eat s`、`s = "c" + "d"`、`n + look s` | `Owned → Moved → Borrowed → Owned → Dropped` |
| `let n = eat s`、`let s = "c" + "d"`、`n + look s`（別の変数が 1 つの図になる） | 同上 |
| ループの本体の `t = t + eat s` と `s = "c" + "d"` | `Owned → Moved → Dropped` |

### B. `return` の `drop` が、返す式より前に来る

- 期待する結果と根拠: 同じ節の「変数がスコープを抜ける際に自動的にデストラクタが起動して解放されます。」のとおり、`tail` の `s` は `look s` の後に 1 回だけ解放されます。`return` を消した `look s` だけの本体では、正しい列になります。
- 原因: `src/ownership_control.rs` の `finish_return_scope` は、`drop_events` に `return e` 全体の範囲を渡します（653 行）。`tail` の事実は、`drop` が 398〜411 バイト、`borrow` が 410〜411 バイトで、位置の順では `drop` が先です。ほかの 2 つの呼び出し（`src/ownership.rs` の 1471〜1476 行、`src/ownership/checker_body.rs` の 8389〜8394 行）は、
  スコープの末尾の 1 点を渡します。2 つ目の `drop` は、後者が本体の終わり（411〜411 バイト）に記録したものです。
- 同じ原因のほかの形: `if k > 0 then return look s` のような途中の `return` でも、`drop`、`borrow` の順になります。

### C. 101 件目からの出来事が、知らせずに消える

- 再現: フォルダー `own100` の `Main.tz`。`look s` を 100 回呼びます。

```text
def look :: ref string -> i64 = \s -> s.length

def eat :: own string -> i64 = \s -> s.length

def long :: unit -> i64 = \() ->
    let s = "a" + "b"
    let mut n = 0
    n += look s + look s + look s + look s + look s + look s + look s + look s + look s + look s
    n += look s + look s + look s + look s + look s + look s + look s + look s + look s + look s
    n += look s + look s + look s + look s + look s + look s + look s + look s + look s + look s
    n += look s + look s + look s + look s + look s + look s + look s + look s + look s + look s
    n += look s + look s + look s + look s + look s + look s + look s + look s + look s + look s
    n += look s + look s + look s + look s + look s + look s + look s + look s + look s + look s
    n += look s + look s + look s + look s + look s + look s + look s + look s + look s + look s
    n += look s + look s + look s + look s + look s + look s + look s + look s + look s + look s
    n += look s + look s + look s + look s + look s + look s + look s + look s + look s + look s
    n += look s + look s + look s + look s + look s + look s + look s + look s + look s + look s
    let t = "c" + "d"
    n += eat t
    n + eat s

def main :: unit -> i32 = \() ->
    do! IO.puts (long ())
    0
```

- 実際の結果: `tsuzuri kg diagram ownership long` の表は 100 行で、変数 `t` と 2 つの `move` がありません。注記はなく、`--json` の末尾は `"nodes":1,"folded":false}` です。
- 期待する結果と根拠: `docs/architecture/02-build-cache-and-platform.md` の「知識グラフの図」は「省いたときは `folded` です」と書いています。
- 原因: `src/kg/facts.rs` の `limit`（344〜352 行、`ARRAY_LIMIT` は 100）は、出来事を 100 件に切り、事実の行に `"truncated":{"ownership":2}` を書きます。`src/diagram/input.rs` の `FactRow`（56〜60 行）はこのキーを読みません。

### D. 借用の引数を `Owned` から始める

- 期待する結果と根拠: `docs/language/03-types-and-memory.md` の「型とメモリ」の表は `ref T` と `ref mut T` を「共有借用および排他借用参照」としています。`fill` は `v` を所有しません。`ref string` の引数と、借用として渡される修飾なしの `string` の引数も `Owned` から始まります。
- 原因: `variable_diagram` は、最初の状態を必ず `Owned` にします（51 行と 56 行）。`reborrow` は、今の状態が `BorrowedMut` でなければ `Borrowed` になります（86〜93 行）。`nodes.jsonl` の `params[].conv` は `own`・`ref`・`ref_mut` を区別しますが、`src/diagram/input.rs` の `Param`（13〜16 行）はこのキーを読みません。

### E. アクティブパターンの名前の `|` で表の列がずれる

- 実際の結果: `size` の表の行は `| 1 | 29 | s | borrow | Own::Main.(|Short|_|) | borrowed_here |` です。Markdown では `|` が列の区切りなので、`to` の列は `Own::Main.(`、`diagnostic role` の列は `Short` になり、`borrowed_here` は表示されません。
- 期待する結果: 見出しと同じ 6 列。
- 原因: `markdown` は `event.to` をそのまま書きます（219 行）。`src/diagram/layout.rs` の `cell_type`（22〜24 行）は、型の `|` を `\|` に置き換えます。

- 見つけ方: 文字列の変数 1 つに対する `eat s`・`look s`・`return look s` と `if` からなる 1〜2 文の本体 342 個を Lean 4 で列挙すると、受理される 198 個のうち 140 個で、実際のパスにない遷移が描かれます（A と B）。写したモデルと直した規則は [GB60-appendix-model.md](GB60-appendix-model.md) にあります。C〜E はソースを読んで見つけました。

## 決定事項

- **D1**（既定案）: 図の作り方だけを直す。`Moved` と `Dropped` の後の出来事を、その前の状態から始める。描かれる遷移はどれも実際に起きるものになるが、図は出来事をソースの順に並べたもので、分岐・ループ・代入・同じ名前の別の変数を区別しない。このことを `diagrams.md` に「静的近似」として書く。変更が `src/diagram/` で終わり、事実の形式が変わらないので、これを既定にする。
- **D2**: 事実の出来事に、変数の宣言の位置と、直前の出来事の一覧を足し、実際のパスをそのまま描く。所有権の検査の状態（`State`）に出来事を持たせて `merge` で合わせ、ループの戻りの辺と代入の出来事も記録する。図は正確になるが、検査器の変更が大きい（規模 L）【推定】。

## 進め方

1. A（D1）: `variable_diagram` で、`Moved` か `Dropped` の状態を足した後は、次の出来事の始まりを、その出来事の直前の状態（`release` の後の `Owned`）に戻します。`--> [*]` は、出る遷移のないすべての状態から引きます。終わりの矢印が 2 本以上になるので、`Moved` か `Dropped` の状態を足すたびに、その終わりの矢印も `MAX_EDGES` の計算（62 行と 68 行）に数えます。
2. B: `finish_return_scope` で、`drop_events` に `Span { start: span.end, ..span }` を渡します。診断に使う `span` は変えません。本体の末尾の `return` では、本体の終わりの `drop` と同じ範囲になり、`src/ownership.rs` の 1498 行の `dedup` で 1 つになります【推定】。本体が `return look s` を囲む `{ … }` のブロックのときは、終わりの位置が違うので、実行されない `drop` がもう 1 つ残ります。D1 ではどちらの `drop` も `Owned` から始まるので、`Dropped → Borrowed` は描かれません。
   事実の行が変わり、依存パッケージの行は cache に保存されるので、`src/kg/dependency.rs` の `GRAPH_FORMAT` を上げます（同じ定数を GB77 も上げます）。`checker_body.rs` の 8388 行に「到達できるとき」の条件を足す直し方は使いません。`break` で終わるループの本体では、
   そこの `drop` だけが記録されるので、消えてしまいます。
3. C: `FactRow` で `truncated.ownership` を読み（なければ 0）、0 でなければ表の後に `{n} more events are not recorded.` の行を足して、`folded` を `true` にします。
4. D: `Param` で `conv` を読み（なければ `own`）、引数の最初の状態を `ref` は `Borrowed`、`ref_mut` は `BorrowedMut`、ほかは `Owned` にします。`release` は最初の状態に戻る遷移にし、最初の状態にいるときは入れません。`ref` の引数では最初の状態と借用の後の状態がどちらも `Borrowed` という名前になるので、「最初の状態にいるか」は名前ではなく、借用の出来事で状態を足したかどうかで判定します。
5. E: 表の `to` の `|` を `\|` に置き換えます。
6. 回帰テスト: `tests/diagram.rs` に、`owning` で作った出来事で A・C・D・E を足します（`owning` に `conv` と `truncated` を渡せるようにする）。`tests/kg.rs` に、`tail` の事実が `borrow`、`drop` の 2 件で、`drop` の `start` と `end` が等しいことを足します。
7. 文書: `tsuzuri-docs` の図のページ（`diagrams.md`） の `ownership` の説明に、D1 の近似と 100 件の上限を書きます。事実のキーと行の形は変わりません。

## 受け入れ条件

- [x] `branch` の図の遷移が `[*] --> s0`、`s0 --> s1 : L13 move …`、`s0 --> s2 : L15 borrow …`、`s1 --> [*]`、`s2 --> [*]` の 5 本になる。A の表の 5 つの関数の図に、`Moved` か `Dropped` の状態から `[*]` 以外へ出る遷移がない。
- [x] `tail` の図が、`return` を消した関数と同じ `Owned → Borrowed → Owned → Dropped` になり、表が `borrow`、`drop` の 2 行になる。
- [x] `if k > 0 then return look s` の後に `look s` が続く関数の表が、`borrow`、`drop`、`borrow`、`drop` の 4 行になる。
- [x] `while true do` の本体が `let s = "a" + "b"`、`n = n + look s`、`break` の関数の表が、今と同じ `borrow`、`drop` の 2 行である。
- [x] `long` の出力に `2 more events are not recorded.` があり、`--json` の `folded` が `true` になる。
- [x] `fill` の図の状態が 2 つとも `BorrowedMut` になる。`def plain :: string -> i64 = \s -> look s` の図は `Borrowed` から、`def owned :: own string -> i64 = \s -> look s` の図は今と同じく `Owned` から始まる。
- [x] `size` の表の 1 行目が `| 1 | 29 | s | borrow | Own::Main.(\|Short\|_\|) | borrowed_here |` になる。
- [x] `cargo nextest run --locked --test suite_tooling diagram` が、`own.ownership.md` の golden を変えずに通る。`cargo nextest run --locked --test suite_tooling kg` が通る。

## 対象外

- 必ず `return` で終わるブロックの終わりに記録される、実行されない `drop` を消すこと。
- どこかの枝で移動した変数に `drop` の出来事がないこと。G26 が決めた動作である。
- 事実の配列の上限（100 件）を増やすこと。

## 実装と検証（2026-12-26）

- A（D1）: `src/diagram/ownership.rs` の `variable_diagram` で、`Moved` / `Dropped` を追加した後は `states.current` と `states.last` を直前の状態へ戻し、出辺を持たない全終端状態から `--> [*]` を引くように変更。`last_has_outgoing` を用いて `MAX_EDGES` の計算に終端矢印の増分を含めた。
- B: `src/ownership_control.rs` の `finish_return_scope` が `drop_events` に `Span { start: span.end, ..span }` を渡すよう変更し、事実行の変更に合わせて `src/kg/dependency.rs` の `GRAPH_FORMAT` を `3` から `4` へ上げた。
- C: `src/diagram/input.rs` の `FactRow` に `truncated_ownership` を追加して `truncated.ownership` を読み、`src/diagram/ownership.rs` で 0 より大きければ表の後に `{n} more events are not recorded.` を出力して `folded` を `true` にする。
- D: `src/diagram/input.rs` の `Param` に `conv` を追加し、`variable_diagram` の初期状態を `ref` -> `Borrowed`、`ref_mut` -> `BorrowedMut`、その他 -> `Owned` に設定。`active_borrow` で借用中かどうかを追跡し、`release` が初期状態に戻るようにした（初期状態の `s0` も `borrowed` クラスへ登録）。
- E: `src/diagram/ownership.rs` の Markdown 表で `event.to` の `|` を `\|` にエスケープ。
- テスト: `tests/diagram.rs` に `gb60_ownership_diagram_restarts_after_terminal_reports_truncation_params_and_escapes_pipe`、`tests/kg.rs` に `gb60_return_drop_span_is_point_at_end_and_preserves_early_return_and_break_loop` を追加。
- 検証:
  - `cargo fmt --all -- --check`: 成功
  - `cargo clippy --locked --workspace --all-targets -- -D warnings`: 成功
  - `cargo nextest run --locked --profile ci --color never --show-progress=none --status-level=fail --final-status-level=fail --failure-output=immediate-final --test suite_tooling -E "test(diagram) | test(kg)"`: 214 passed / 215（新規 `diagram` テストの `validate_mermaid` 呼び出しを `mermaid_blocks(&out.text)` に修正し 1 passed / 1、計 215 passed）
- 文書: 統合時に `tsuzuri-docs` の `diagrams.md` の `ownership` の説明へ D1 の静的近似と 100 件の上限を追記する必要がある。
- 変更ファイル: `src/diagram/input.rs`, `src/diagram/ownership.rs`, `src/kg/dependency.rs`, `src/ownership_control.rs`, `tests/diagram.rs`, `tests/kg.rs`, `_features/_completed/GB60-diagram-ownership-false-transitions-and-lost-events.md`, `_features/_completed/GB60-appendix-model.md`。
