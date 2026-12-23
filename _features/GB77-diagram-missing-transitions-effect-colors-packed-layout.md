# GB77: `tsuzuri kg diagram` の `transitions` が関数のする遷移を省き、`calls` が確保・コピー・トラップの色を付けず、`layout` が `@packed` の位置を誤る

| 項目 | 内容 |
| --- | --- |
| ID | GB77 |
| 分類 | 不具合（ツールの誤った出力。図と表の内容の漏れと誤り） |
| 優先度 | P3（図と表だけの誤りで、`kg show` の件数とコンパイルされるプログラムは正しい） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | G30・G26・A50 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索とソースの読解で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（文書が約束する図と表にする修正。知識グラフの行にはキーを足すだけで、`docs/stability.md` が互換の変更としている） |
| 影響 | `tsuzuri kg diagram transitions`・`calls`（Mermaid と DOT）、`layout`（Markdown）、MCP の `tz_diagram` |
| 主な影響ファイル | `src/diagram/transitions.rs`（`starts`・`ends`・`extract`）, `src/diagram/calls.rs`（`effect_class`）, `src/diagram/layout.rs`（`primitive`・`markdown`）, `src/diagram/input.rs`（`FactRow`・`LayoutRow`）, `src/kg/layout.rs`, `src/kg/model.rs`（`LayoutRow`）, `src/kg/dependency.rs`（`GRAPH_FORMAT`）, `tests/diagram.rs`, `tests/kg.rs` |
| 再現 | 「現状」を参照 |

## 現状

行番号は HEAD `53d32133` のものです。A〜C は別々に直せます。

### A. `transitions` が、関数のする遷移を省く

- 再現プログラム（`Main.tz`）:

```text
union Job =
    | Idle
    | Running of i64
    | Done

def reset :: Job -> i64 -> Job = \job n ->
    match job with
    | Running 0 -> Done
    | Done when n > 0 -> Running n
    | _ -> Idle

def cancel :: Job -> Job = \job ->
    match job with
    | Done -> Idle
    | _other -> Done

def step :: Job -> Job = \job ->
    match job with
    | Idle -> return Running 1
    | rest -> rest

def name :: Job -> string = \job ->
    match job with
    | Idle -> "Idle"
    | Running _ -> "Running"
    | Done -> "Done"

def main :: unit -> i32 = \() ->
    do! IO.puts $"reset (Running 5) 0 = {name (reset (Running 5) 0)}"
    do! IO.puts $"reset Done 0 = {name (reset Done 0)}"
    do! IO.puts $"cancel Idle = {name (cancel Idle)}"
    do! IO.puts $"step Idle = {name (step Idle)}"
    do! IO.puts $"step Done = {name (step Done)}"
    0
```

- 実際の結果: 実行した 5 つの遷移のどれも、図にありません。注記はなく、`--json` の `folded` は `false` です。

```text
$ tsuzuri run .
reset (Running 5) 0 = Idle
reset Done 0 = Idle
cancel Idle = Done
step Idle = Running
step Done = Done
$ tsuzuri kg diagram transitions Job
stateDiagram-v2
    direction LR
    state "Idle" as s1
    state "Running of i64" as s2
    state "Done" as s3
    s1 --> s1 : reset
    s2 --> s3 : reset
    s3 --> s1 : cancel
    s3 --> s2 : reset
```

- 期待する結果と根拠: `tsuzuri-docs` の図のページ（`diagrams.md`） は「その引数を直接 `match` しているアームの入力ケースから返却ケースへの遷移を `stateDiagram-v2` として描画します。」と書いています。`docs/language/05-control-and-expressions.md` の「match と分解」のとおり、テストかガードが成り立たない値は後のアームに進みます。
- 原因（`src/diagram/transitions.rs`）:
  1. `extract`（343〜346 行）は、アームが名指しした case を、ガードやペイロードのテストがあっても `named` に入れます。後の `_` は `named` の case から始まらないので、`reset` の `Running → Idle` と `Done → Idle` がなくなります。
  2. `starts`（131〜137 行）は、小文字で始まる名前だけを「残りのすべて」とします。`_other` は `_` で始まるので、アームごと飛ばされます。未使用の名前の警告 `W1001` の確実な修正案は名前の前に `_` を付けるので、`tsuzuri fix` を実行すると遷移が消えます。
  3. `ends`（163〜200 行）は、case の名前と case を作る呼び出しだけを結果とします。引数そのもの（`job`）、パターンの名前（`rest`、`Red as r` の `r`）、`return e`、`n + 1 |> Running` は捨てられます。
  4. `starts`（135〜137 行）は、`(|Fresh|_|)` のようなアクティブパターンの名前に `None` を返し、`extract`（352 行）はそのアームを飛ばします。`| Fresh -> Done` と `| _ -> Idle` の関数では、`Idle` を `Done` に写しても `Idle → Done` が描かれません。
- 同じ原因のほかの形: すべてのアームが 3. の形の関数しかなければ、あるはずの関数が「見つからない」という誤ったエラーになります。

```text
union Job =
    | Idle
    | Done

def finish :: Job -> Job = \job ->
    match job with
    | Idle -> return Done
    | Done -> job
```

`tsuzuri kg diagram transitions Job` は `E2000`（`no function of type … with a 'match' over its first parameter was found`）です。

- 見つけ方: 3 つの case の共用体を写す、1〜2 個のアームの関数 3,192 個を Lean 4 で列挙すると、2,334 個で遷移が足りません。直した規則では 0 個です。原因の 4. は、ソースを読んで見つけ、実行して確かめました。モデルは [GB77-appendix-model.md](GB77-appendix-model.md) にあります。

### B. `calls` が、確保・コピー・トラップの色を付けない

- 再現プログラム:

```text
def grow :: i64 -> [i64] = \n -> new [n, n + 1]

def dup :: ref [i64] -> [i64] = \xs -> deref xs

def div :: i64 -> i64 -> i64 = \a b -> a / b

def safe :: i64 -> i64 = \n -> n / 2

pure def twice :: i64 -> i64 = \n -> n * 2

def main :: unit -> i32 = \() ->
    let xs = grow 4
    let ys = dup (ref xs)
    do! IO.puts (div ys[1] (twice 1) + safe 2)
    0
```

- 実際の結果: `tsuzuri kg diagram calls main` で色のクラスが付くのは、`main`（`io`）、`twice`（`pure`）と、`IO.puts` などの外部の関数（`ext`）だけです。DOT でも同じです。`kg show` は `grow` を `alloc 1`、`dup` を `copy 1`、`div` を `trap 2` と表示するので、知識グラフは情報を持っています。
- 期待する結果と根拠: `diagrams.md` は「確保・暗黙コピーは黄、トラップ候補ありは赤」と書いています。`grow` と `dup` は `alloc`、`div` は `trap` です。`safe` は、2 つのトラップの候補がどちらも起きないと証明されている（`"proven":true`）ので、色は付きません。
- 原因: `src/diagram/calls.rs` の `effect_class`（36〜39 行）は、事実の行の `effects` から `alloc`・`copy`・`trap`・`diverge` を探します。`src/kg/effects.rs` の先頭（1〜6 行）が書いているとおり、この 4 つは `effects` に決して書かれません。情報は `alloc_sites`・`copy_sites`・`trap_sites` にあり、`src/diagram/input.rs` の `FactRow`（56〜60 行）はこれを読みません。
  `tests/diagram.rs` の `effect_class_follows_the_table` は、実際にはない `"effects":["copy","trap"]` の行で試すので通ります。

### C. `layout` が、`@packed` の位置を誤り、符号なし整数の位置を `?` にする

- 再現プログラム:

```text
@packed(i32u)
record Flags { on: bool, level: i8, code: i16 }

record Header { id: i32u, len: i32, crc: i32 }

def main :: unit -> i32 = \() ->
    do! IO.puts (Flags { on: false, level: 1, code: 0 } as i32u)
    do! IO.puts (Flags { on: false, level: 0, code: 1 } as i32u)
    let h = Header { id: 1, len: 2, crc: 3 }
    do! IO.puts (h.len + h.crc)
    0
```

- 実際の結果: 実行すると `2`、`512`、`5` が出力されるので、`level` はビット 1、`code` はビット 9 から始まります。`tsuzuri kg diagram layout Flags` の表は、バイト 1 と 2（ビット 8 と 16）と書きます。空いている 7 ビットも、`@packed` であることも書きません。

```text
| slot | field | type | size | align | offset |
| --- | --- | --- | --- | --- | --- |
| 0 | on | `bool` | 1 | 1 | 0 |
| 1 | level | `i8` | 1 | 1 | 1 |
| 2 | code | `i16` | 2 | 2 | 2 |
| - | (tail padding) | - | 0 | - | 4 |
```

`Header` の表は、3 つのフィールドの `size`・`align`・`offset` がすべて `?` です。`id` を `i32` にすると数値が出ます。

- 期待する結果と根拠: `docs/language/01-overview-and-declarations.md` の「整数基底ビットパックレコード（`@packed`）」: 「先頭フィールドを最下位ビット（bit 0）から昇順に詰める」
- 原因: `src/diagram/layout.rs` の `markdown`（66〜105 行）は、どの record にも、フィールドの型の大きさと整列から求めたバイト位置を書きます。`src/kg/layout.rs` が作る行に、`@packed` の印とビットの位置がありません。`primitive`（10〜18 行）は `u8`〜`u64` を探しますが、言語と知識グラフの名前は `i8u`〜`i64u` です。

## 進め方

1. A: `src/diagram/transitions.rs` を次の規則に変えます。
   - `named` に入れるのは、ガードがなく、ペイロードのパターンが必ず合致する（`_`、名前、それらの `as`・型注釈・タプル・レコード）case だけにします。OR パターンは候補ごとに判定します。
     `| Running true -> …` と `| Running false -> …` のように、ガードのないアームのペイロードが `true` と `false` の両方であれば、その case も `named` に入れます。今の図はこの形で正しく、この規則がないと、後の `_` から実際には起きない遷移が増えます。
   - 名前のパターンは、小文字か `_` で始まれば「残りのすべて」とします。
   - case でも「残りのすべて」でもない名前のパターン（アクティブパターン）は、始点を「残りのすべて」とし、`named` には何も入れません。
   - `ends` に始点の case を渡し、引数の名前と、アームのパターン全体に付いた名前は、その始点の case 自身を結果とします。間のブロックやパターンが同じ名前を束縛したら、別の値とします。`return e` は `e` を調べ、`x |> C` は case `C` とします。
   - それでも結果の分からない式（ほかの関数の呼び出し、ローカル変数）は今と同じく描きません。引数の `match` はあるのに遷移が 1 本もないときは、`E2000` の kind `diagram_unavailable` を保ち、文言を「`match` の結果の case が分からない」と読めるものに変えます。
2. B: `FactRow` で 3 つの配列を読み（なければ空）、`truncated` も読みます。`effect_class` の `alloc` を「`alloc_sites` か `copy_sites` が空でない」、`trap` を「`trap_sites` に `proven` が `false` のものがあるか、`truncated` に `trap_sites` がある」にします（配列は 100 件で切られ、省かれた候補が証明済みかどうかは分からないため）。優先順（`io`、`alloc`、`trap`、`pure`）は変えません。`effects` の 4 つの語の検査は消します。
3. C:
   - `src/kg/layout.rs` で、`module.records[id].packed`（`src/check.rs` の `PackedLayout`）から、行に `"packed":"i32u"`、フィールドに `"bit_offset"` と `"bits"` を足します。`@packed` でない行は変えません。依存パッケージの行は cache にも保存されるので、`src/kg/dependency.rs` の `GRAPH_FORMAT` を上げます。
   - `markdown` は、`packed` のある行では `| packed | i32u |` の項目と、`| slot | field | type | bits | bit offset |` の表と、最後に `| - | (unused) | - | 7 | 25 |` の行を書きます。
   - `primitive` の `u8`・`u16`・`u32`・`u64` を `i8u`・`i16u`・`i32u`・`i64u` に直します。
4. 回帰テスト: `tests/diagram.rs` に上のプログラムの形を足し、`effect_class_follows_the_table` の行を実際の形（`alloc_sites`・`copy_sites`・`trap_sites`）に直します。`tests/kg.rs` に `Flags` の行を足します。
5. 文書: `tsuzuri-docs` の図のページ（`diagrams.md`） に、`transitions` が追わない結果の式、2 つ以上のアームで初めて case を覆うペイロードのテスト（`bool` を除く）の後の `_` から余分な遷移が出ること、`@packed` の表を、`knowledge-graph-format.md` に `layout` の 3 つのキーを書きます。

## 受け入れ条件

- [ ] A のプログラムの図の辺が、次の 9 本になる。

```text
    s1 --> s1 : reset
    s1 --> s2 : step
    s1 --> s3 : cancel
    s2 --> s1 : reset
    s2 --> s2 : step
    s2 --> s3 : cancel, reset
    s3 --> s1 : cancel, reset
    s3 --> s2 : reset
    s3 --> s3 : step
```

- [ ] `finish` だけのプログラムの図の辺が、`Idle → Done` と `Done → Done` の 2 本になる。`Idle -> n + 1 |> Running` のアームから `Idle → Running` の辺が出る。
- [ ] `| Running true -> Done`、`| Running false -> Done`、`| _ -> Idle` の関数（`Running of bool`）の図に、今と同じく `Running → Idle` の辺がない。レコードのペイロード `| At ({ x, y }) -> Done` の後の `_` からも、`At` から始まる辺が出ない。
- [ ] アクティブパターン `(|Fresh|_|)` を使う `| Fresh -> Done`、`| _ -> Idle` の関数の図に、`Idle → Done` の辺がある。
- [ ] ガードもテストもない `light.transitions.mmd` の golden が変わらない。
- [ ] B のプログラムの図で、`grow` と `dup` が `alloc`、`div` が `trap`、`twice` が `pure`、`main` が `io` のクラスになり、`safe` にはクラスがない。DOT も同じ色になる。
- [ ] `Flags` の表が、`on` のビット 0（幅 1）、`level` のビット 1（幅 8）、`code` のビット 9（幅 16）、未使用の 7 ビットを示す。
- [ ] `Header` の表の `offset` が 0、4、8、`(tail padding)` が 0 になる。`layout.packed.md`（`@packed` でない record）の golden が変わらない。
- [ ] `cargo nextest run --locked --test suite_tooling diagram` と `cargo nextest run --locked --test suite_tooling kg` が通る。

## 対象外

- アクティブパターンやガードが成り立つ case を絞り込むこと。図は、起きうる遷移を多めに描く。
- `transitions` がほかの関数やローカル変数を通る値を追うこと。文書は図を「静的近似」としている。
- `pure def` と書かれていない純粋な関数を緑にすること（`effects_complete` は今、常に `false` である）。
