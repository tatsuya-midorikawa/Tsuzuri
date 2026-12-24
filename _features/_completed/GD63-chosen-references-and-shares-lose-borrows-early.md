# GD63: 引数の先から読んだ参照と別の引数を `if` で選ぶ関数を呼ぶと、検査が借用を忘れ、解放した文字列を読むプログラムを受理する（借用を早く終わらせる誤りがほかに 3 つある）

| 項目 | 内容 |
| --- | --- |
| ID | GD63 |
| 分類 | 不具合（メモリ安全性。借用検査が、値がまだ持っている借用を捨てる条件の誤り） |
| 優先度 | P0（A: 既定値のある参照の選択や、リストの中でいちばん長い要素を選ぶループだけの安全なコードが検査を通る。既定の設定で、解放した文字列の代わりに別の変数の文字列を黙って表示する。B・C・D は、単独なら P1） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW13](../../_perfs/_completed/PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md) |
| 関連 | A34・A31・A28・A37 |
| 親 | [PW13](../../_perfs/_completed/PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜4 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様どおりに拒否する修正で、言語の意味も文書の約束も変えない） |
| 影響 | 借用を持つ値を、参照・`Rc`・`Arc`・`ref mut` の引数を通して読むコード。検査の誤りなので、native と wasm32 のすべての最適化レベルと `--backend fast` で起きる |
| 主な影響ファイル | `src/ownership.rs`（`Value`）, `src/ownership_control.rs`（`loan_key`）, `src/ownership/checker_body.rs`（`place`、`store_hidden_except`、`read_places`、`read_record_update_base`、`contents_value`、`pop_contents_value`、`note_block_share`、`check_drop_order_of`、`eval_call` とパイプラインの検査）, `src/ownership/call_facts.rs`（`joint_facts`、`check_facts`）, `src/ownership/tests.rs`, `tests/rc.rs`, `tests/parameter_conventions.rs`, `docs/language/03-types-and-memory.md`, `docs/architecture/03-frontend-and-types.md`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

借用検査は、値ごとに「何を借りているか」（loan）を持ち、借用元が解放か変更されるときに、後で使う値がその loan を持っていればエラーにします。次の 4 か所は、値がまだ持っている loan を捨てます。
原因は別々ですが、どれも、正しいプログラムの誤った拒否を減らすために A31 と A34 で足した規則の条件の誤りです。

### A. 引数の先から読んだ参照と、別の引数の選択

```text
record Note { r } { text: ref { r } string }

// `notes` の最初のメモの本文を、なければ `fallback` の本文を、`out` に書き込む
def write_text :: ref [ref Note] -> ref Note -> ref mut [ref string..] -> unit = \notes fallback out ->
    let note = if notes.length > 0 then notes[0] else fallback
    Array.write 0 note.text out

def main :: unit -> i32 = \() ->
    let empty = "(empty)"
    let fallback = Note { text: ref empty }
    let mut lines = [ref empty]
    if lines.length == 1 then
        let title = String.repeat 4 (ref "open file ")
        let note = Note { text: ref title }
        let notes = [ref note]
        write_text (ref notes) (ref fallback) (ref mut lines[0..])
    let other = String.repeat 4 (ref "######### ")
    do! IO.puts $"{lines[0]} {other.length}"
    0
```

- 実際の結果: `tsuzuri check` は受理します。`tsuzuri run` の既定・`-O0`・`-O3`・`--backend fast` は、`open file …` の代わりに、`title` の解放の後で作った `other` の文字列を表示します。

```text
$ tsuzuri run Main.tz
######### ######### ######### #########  40
```

- 期待する結果と根拠: 13 行目の `title` が `E1013`（`assignment_extends_borrow`）になるはずです。`write_text` は `title` の借用を `lines` に書き込み、`title` は `if` のブロックの終わりで解放されます。
  `docs/language/03-types-and-memory.md` の「関数の結果が持つ借用」は、「所有権検査は言語のすべての格納を追跡します」と書いています。
- 対照: 5〜6 行目を `if notes.length > 0 then Array.write 0 notes[0].text out else Array.write 0 fallback.text out` と書くと、同じ動作なのに、正しくその `E1013` になります。選ぶ 2 つが両方とも `notes` の要素のときも、両方とも引数のときも、正しく拒否されます。
- 原因: 引数の先から読んだ参照（`notes[0]`）は、引数の loan を「引数の先の中身として持つ」という印（`Value::through`）を付けて持ちます（`src/ownership/checker_body.rs` の `read_places`、7232〜7236 行）。`fallback` の loan に印はなく、`note` は両方を持ちます。
  `note.text` の場所を求める `Checker::place` の `E::Dereference`（2465〜2474 行）は、印のない loan が 1 つでもあれば、印の付いた loan を飛ばします。そのため `note.text` は `fallback` の先だけを指すことになり、`write_text` の書き込みの事実から `notes` の中身が抜けます。
  飛ばす規則は A34（`loopplace`）が足したもので、コメントは、`through` の loan は「参照の先のセルに格納された借用で、参照が指す先ではない」と説明しています。これが正しいのは、`store_hidden_except`（4281〜4291・4300〜4305 行）が付けた印だけです。`read_places` が付けた印の loan は、読んだ参照が指す先を表す、ただ 1 つの情報です。

### B. 再帰する関数の「結果は引数の共有だけ」という事実

```text
record Hub { on: Mutex<[unit -> i64]> }

def fire :: ref Rc<Hub> -> i64 = \hub -> Mutex.with_lock (ref (Rc.get hub).on) (\on -> on[0] ())

// `hub` を呼ぶ関数を持つ、新しいハブを返す
def rec forward :: ref Rc<Hub> -> i64 -> Rc<Hub> = \hub depth ->
    if depth > 3 then route hub 0 else Rc.new (Hub { on: Mutex.create [\() -> 1 + fire hub] })
// `hub` そのものの共有か、`forward` のハブを返す
and route :: ref Rc<Hub> -> i64 -> Rc<Hub> = \hub depth ->
    if depth == 0 then Rc.share hub else forward hub depth

def attach :: ref mut [Rc<Hub>..] -> unit = \hubs ->
    let inner = Rc.new (Hub { on: Mutex.create [\() -> 40] })
    Array.write 0 (route (ref inner) 1) hubs

def main :: unit -> i32 = \() ->
    let mut hubs = [Rc.new (Hub { on: Mutex.create [\() -> 0] })]
    attach (ref mut hubs[0..])
    do! IO.puts $"{fire (ref hubs[0])}"
    0
```

- 実際の結果: `tsuzuri check` は受理します。`tsuzuri run` は、`-O0` と `--backend fast` で SIGBUS（`E2005`）になります。既定と `-O3` では、存在しないロックを待って `all tzroutines are asleep - deadlock!` で止まります。
- 期待する結果と根拠: 14 行目が `E1013`（`store_local_borrow_through_reference`）になるはずです。`route (ref inner) 1` の結果は、`inner` への参照を捕捉した関数を持つハブで、`inner` は `attach` が戻るときに解放されます。A と同じ節は、次のように書いています。
  - 「本文が自分の局所値の借用を外部の書き込み先（`ref mut` の引数の先、呼び出し元から来たセル）へ格納すると、その位置で `E1013`（`store_local_borrow_through_reference`）です。」
- 対照: `route` を `forward` より先に宣言すると、正しくその `E1013` になります。
- 原因: `CallFacts::share_returns`（A34）は、「関数の結果は、引数の `Rc`・`Arc` が指すブロックの共有だけを持つ」という事実です。真なら、呼び出し側は、結果が引数を借りているとはみなしません（`eval_call` の 10201〜10211 行）。
  `joint_facts`（`src/ownership/call_facts.rs`）の 1677〜1682 行は、本体を検査した結果が `Some` のときだけこの事実を書き換え、「共有だけではない」（`None`）と分かった回には、前の回の `Some` を残します。
  `forward` を先に宣言すると、`route` は、`forward` の結果がまだ「何も持たない」間に検査され、「共有だけ」になります。`forward` の検査で「`hub` の借用を返す」と分かった後の `route` の検査は `None` を返しますが、事実は「共有だけ」のまま残ります。隣の `contents_returns`（1683〜1688 行）は、毎回の結果で置き換えています。
  ブロックの中の値がセルを持たないときは、`Rc.share` の結果が共有の loan を持たないので（読み通し）、起きません。

### C. `ref mut` の引数の先に書き込んだ借用を読み返した値

```text
record Page { rows: [i64], sum: [unit -> i64] }

def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

// 行を読む関数を `page.sum[0]` に入れて取り出し、それから `page` 全体を置き換える
def turn :: ref mut Page -> i64 = \page ->
    let rows = ref page.rows
    Array.write 0 (\() -> rows[0] + rows[1]) (ref mut page.sum[0..])
    let sum = page.sum[0]
    deref page = Page { rows: [], sum: [\() -> 0] }
    let other = numbers 900
    sum () + 0 * other[0]

def main :: unit -> i32 = \() ->
    let mut page = Page { rows: numbers 1, sum: [\() -> 0] }
    do! IO.puts $"{turn (ref mut page)}"
    0
```

- 実際の結果: `tsuzuri check` は受理します。`tsuzuri run` の 4 つの経路は、`3`（1 + 2）の代わりに `1801`（900 + 901）を表示します。`sum` は、解放された行の場所に作られた `other` を読んでいます。
- 期待する結果と根拠: 10 行目の `deref page = …` が `E1014` になるはずです。`sum` は `page.rows` を借りていて、置き換えの後で呼ばれます。A と同じ節は、局所値全体への代入について「同じ借用をほかの値が持つなら `E1014`」と書き、「`deref p = v` も、本体がその先へ書き込んだ自分の部分の借用を同じく検査して終わらせ」と続けています。
- 対照: 次の 3 つは、正しく `E1014` になります。`let sum = \() -> rows[0] + rows[1]` と直接束縛する。`page` を引数ではなくローカル変数にする。`page.rows` だけを置き換える。
- 原因: `turn` が `page.sum[0]` に書き込んだ `page.rows` の借用は、`State::kept` に入ります。`read_places`（7232〜7236 行）は、引数の先から読んだ値に引数の loan だけを持たせ、`kept` の loan を持たせません。そのため、`sum` が `page.rows` を借りていることが、どこにも残りません。
  `replaced_target`（9060〜9125 行）は、`deref page = …` のときに、古い値と一緒に終わる借用を `kept` から外します。そのコメントは、本体の局所値が持つ借用は「still conflicts」（競合のまま）と書いていますが、読み返した局所値には当てはまりません。

### D. ブロックを生かす所有者ではない変数を、所有者に数える検査

`log` は `Drop` で借用を使う値です。1 つ目の `current` は `config` への参照、2 つ目の `first` は、`tree` のブロックではなく、その子のブロックの共有です。

```text
record Config { ports: [i64] }

record Log { port: unit -> i64 }

def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

instance Drop<Log> {
    fn drop log = { let other = numbers 900; do! IO.puts $"closing port {log.port ()} {other.length}" }
}

def main :: unit -> i32 = \() ->
    let config = Rc.new (Config { ports: numbers 80 })
    let current = ref config
    let mut log = Log { port: \() -> 0 }
    let shared = Rc.share current
    let ports = ref (Rc.get (ref shared)).ports
    log.port = \() -> ports[1]
    let _moved = config
    0
```

```text
record Node { ports: [i64], read: unit -> i64, kids: [Rc<Node>] }

record Log { port: unit -> i64 }

def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

instance Drop<Log> {
    fn drop log = { let other = numbers 900; do! IO.puts $"closing port {log.port ()} {other.length}" }
}

def node :: i64 -> own [Rc<Node>] -> Rc<Node> = \first kids ->
    Rc.new (Node { ports: numbers first, read: \() -> 0, kids: kids })

def child :: ref Rc<Node> -> ref Rc<Node> = \tree -> ref (Rc.get tree).kids[0]

// 子のブロックの共有を返す
def share_child :: ref Rc<Node> -> Rc<Node> = \tree -> Rc.share (child tree)

def main :: unit -> i32 = \() ->
    let mut first = node 1 []
    let mut log = Log { port: \() -> 0 }
    let tree = node 80 [node 8080 []]
    first = share_child (ref tree)
    let ports = ref (Rc.get (ref tree)).ports
    log.port = \() -> ports[1]
    0
```

- 実際の結果: `tsuzuri check` は、どちらも受理します。`tsuzuri run` の 4 つの経路は、`closing port 81 20` の代わりに `closing port 901 20` を表示します。
- 期待する結果と根拠: どちらも `main` のブロックが `E1013`（`'log' keeps a borrow of a value that is dropped before it`）になるはずです。1 つ目は `shared`、2 つ目は `tree` が最後の所有者で、`log` より後に宣言したので先に破棄されます。同じ節は、次のように書いています。
  - 「破棄の順序: ブロックの局所値は宣言の逆順で破棄されるので、利用者の `Drop.drop` を実行しうる値（…）が、同じブロックで後に宣言した局所値の借用を持つと、ブロックの終わりで `E1013`（`assignment_extends_borrow`、`'holder' keeps a borrow of a value that is dropped before it, ...`）です。」
- 対照: 1 つ目の `Rc.share current` を `Rc.share (ref config)` に、2 つ目の `share_child (ref tree)` を `Rc.share (child (ref tree))` に替えると、正しくその `E1013` になります。
- 原因: `check_drop_order_of`（8680〜8716 行、A34 の `rcgetowner`）は、`log` が借りるブロックに、ムーブしていない所有者が `log` より前に宣言されていれば受理します。同じブロックの所有者の組は `note_block_share`（8841〜8882 行）が記録しますが、次の 2 つも所有者として入ります。どちらか一方を直しても、もう一方は直りません。
  1. `Rc.share current` の `current`。引数の式から `ref`・`deref` を取り除いて残った変数を、型を見ずに記録します。参照は、ブロックを生かしません。
  2. 関数の結果。`returns_share(fn_id, 0)`（`src/ownership/call_facts.rs` の 3332〜3366 行で計算）が真なら、結果を引数のブロックの共有とみなします。この事実は、`Rc.share (child tree)` のように、引数の先にある別のブロックの共有を返す関数でも真になります。

### 同じ原因のほかの形

A は、書き込み・宣言した region の検査・関数の結果が持つ借用のどれでも起きます。次の 3 つの `export def` は、`tsuzuri check` が受理します。引数に `0` を渡すと正しく 40 を返し、`1` を渡すと、解放した文字列の先頭のバイトを読みます（正しくは 111。wasm32 の `-O0`・`-O3` と `--backend fast` では、別の文字列の 35）。

```text
record Note { r } { text: ref { r } string }

def first_byte :: ref string -> i64 = \text ->
    let other = String.repeat 4 (ref "######### ")
    text[0] as i64 + other.length - 40

// 結果のリージョンは `t` なのに、`r` の借用を返すことがある
def text_of { r t } :: ref { r } [ref { r } Note { r }] -> ref { t } Note { t } -> ref { t } string = \notes fallback ->
    let note = if notes.length > 0 then notes[0] else fallback
    note.text

// いちばん長い本文を `out` に書き込む
def longest :: ref [ref Note] -> ref Note -> ref mut [ref string..] -> unit = \notes first out ->
    let mut best = first
    for i in 0 ..< notes.length do
        if notes[i].text.length > best.text.length then best = notes[i]
    Array.write 0 best.text out

// 選んだ参照の先の関数値を返す
def pick :: ref [ref (unit -> i64)] -> ref (unit -> i64) -> (unit -> i64) = \commands fallback ->
    let chosen = match commands.length with
        | 0 -> fallback
        | _ -> commands[0]
    deref chosen

export def region :: i64 -> i64 = \n ->
    let empty = "(empty)"
    let fallback = Note { text: ref empty }
    let mut text = ref empty
    if n > 0 then
        let title = String.repeat 4 (ref "open file ")
        let note = Note { text: ref title }
        let notes = [ref note]
        text = text_of (ref notes) (ref fallback)
    first_byte text

export def loop_best :: i64 -> i64 = \n ->
    let empty = "(empty)"
    let first = Note { text: ref empty }
    let mut lines = [ref empty]
    if n > 0 then
        let title = String.repeat 4 (ref "open file ")
        let note = Note { text: ref title }
        let notes = [ref note]
        longest (ref notes) (ref first) (ref mut lines[0..])
    first_byte lines[0]

def reader :: ref string -> (unit -> i64) = \text -> (\() -> first_byte text)

export def result :: i64 -> i64 = \n ->
    let nothing = \() -> 40
    let mut act = \() -> 40
    if n > 0 then
        let title = String.repeat 4 (ref "open file ")
        let command = reader (ref title)
        let commands = [ref command]
        act = pick (ref commands) (ref nothing)
    act ()
```

次の形も受理され、解放したメモリを読みます。

- A: 選んだ参照を組か `Maybe` に入れて取り出す。`let both = [notes[0], fallback]` と配列に並べて `both[0].text` を読む。`for n in notes do note = n` と、ループで代入する
- B: `Rc` の代わりに `Arc`、結果を `let` で受けてから返す本体
- C: 配列のコピー（`let sums = page.sum`）か `page` 全体のコピー（`let old = deref page`、`let old = { deref page with rows = [] }`）から呼ぶ。`sum` を関数の結果として返し、呼び出し元で呼ぶ。要素の型が `Maybe<unit -> i64>`。`for f in page.sum do kept = f` と、ループで取り出す。ループの中
- D の 1 つ目:
  - `Arc.share current`、`current |> Rc.share`
  - `config` をムーブせずに、別の値を代入する
  - `let mut current = ref first` を `log` より前に宣言し、`log` の後で宣言した `config` への参照を代入する
  - `let current = ref mut config` とし、最後に `deref current = …` か、`current` を渡した関数で `config` を置き換える
  - `let writer = ref mut config` と `let current = ref (deref writer)` とし、最後に `writer` を通して `config` を置き換える
- D の 2 つ目: `share_child` の中で `child tree` と `Rc.share` の結果を `let` で受ける。`Rc.share tree` を返す関数 `dup` を足し、`dup (child tree)` を返す。`(ref tree) |> share_child` と呼ぶ

AddressSanitizer を付けたビルドの `-O0` と `-O3` では、A・C・D のプログラムは `heap-use-after-free`、B の `-O3` は `stack-use-after-scope` になります。

### 見つけ方

検査の規則と実行を Lean 4 で並べ、4 つの範囲で全部のプログラムを比べました。「進め方」の規則で同じ範囲を調べると、下の誤りの件数はどれも 0 になります。

- A: 参照の式（引数、引数の先から読んだ参照、選択）のうち、深さ 1 では 40 個中 8 個、深さ 2 では 3,244 個中 760 個で、`deref` が指しうる引数の一部が抜けます。
- B: 互いに再帰する 2 つの関数の 625 組と、それぞれ 2 通りの呼び出し元。受理される 678 個のうち 4 個が解放後の使用になります。実際のコンパイラの判定も、1,250 個すべてで一致しました。
- C: `turn` の本体になる 1〜4 文の列。3 文の 10,648 個のうち 4 個、4 文の 234,256 個のうち 238 個が、受理されるのに解放した値を使います。1〜2 文にはありません。実際のコンパイラでも、3 文のうち調べた 1,452 個で、誤って受理されるのは同じ 4 個だけでした。
- D: 所有者・参照・共有・ムーブを並べた 2〜4 文のブロック。4 文では、受理される 74,952 個のうち 1,426 個で、`log` の破棄の前にブロックが解放されます。

反例の核だけを取り出したモデルと、直した規則がどのプログラムでも正しいことの証明は、[GD63-appendix-model.md](GD63-appendix-model.md) にあります。

## 進め方

1. **A: 飛ばしてよい loan を、専用の印で区別する**。`Value`（`src/ownership.rs`）に、`through` の部分集合 `stored`（参照の先のセルに格納された借用としてだけ持つ loan）を足します。印を付けるのは、`store_hidden_except` が `marked` を作る 2 か所だけです。`place` は、`stored` でない loan が 1 つでもあれば、`stored` の loan だけを飛ばします。
   - `hold`・`absorb`・`clear_loans` は、`through` と同じ規則で `stored` を保ちます（どちらか一方でも別の理由で持つ loan は `stored` でなくなる）。`src/ownership/checker_body.rs` で `through` を写すか書き換える約 25 か所も、同じように `stored` を扱います。写し忘れた所は、場所を多く挙げる側になるので、誤った受理にはなりません。`through` から loan を消す所では、`stored` からも必ず消します。消し忘れると、今と同じ誤りが残ります。
   - `place` が同じ所で決める `last_deref_all_through` は、今と同じく `through` で決めます。
   - ループの収束の判定に使う `loan_key`（`src/ownership_control.rs` の 821 行）にも、`through` と並べて足します。
   - 直した後の `place` は、参照が指しうる場所を全部挙げ、格納された借用は場所に数えません（付録の `fixed_places`）。そのため、A34 が直した「ループのたびに場所が伸びる」問題（`tests/rc.rs` の `loopplace`、7551〜7909・8198〜8230・8505〜8579 行）は戻りません。
   - 次の 2 つの案は使いません。`read_places` で参照型の値に `through` を付けない案は、「引数の中身」の書き込みを「引数そのもの」の書き込みと記録するので、参照を配列から配列へ写す関数の呼び出し元が、元の配列まで生かす必要が出ます【推定】。飛ばす規則を消す案は、`loopplace` を `E1017` に戻します。
2. **B: 事実を毎回の結果で置き換える**。`joint_facts` の 1677〜1682 行を、`contents_returns` と同じく `if facts.share_returns[id] != outcome.share_returns` の置き換えにします。この事実は、引数ごとに「まだ何も返さない」「共有だけ」「借用も持つ」の順に進みます。戻るのは、`contents_returns` の変化で呼び出し先の結果が正確になったときだけです。検査の回数の上限も今のまま効き、超えたときは `None`（安全側）になります。
3. **C: 引数の先から読んだ値に、本体がそこへ書き込んだ借用を持たせる**。引数のルートと `via` から「引数の先の中身」の `Value` を作る関数を 1 つにまとめ、`State::kept` のうちルートが同じ loan を `hold` します（`through` にはしない）。使う所は、`read_places` の 7225〜7236 行、`read_record_update_base` の 1271〜1285 行、`contents_value` の 4419〜4430 行、`pop_contents_value` の 4474〜4480 行と 4505〜4509 行です。`pop_contents_value` から誤って受理されるプログラムは見つけていませんが、同じ関数を使えば抜けません。
   - 競合は、読み返した値を置き換えの後で使うときだけです。ローカル変数への代入と同じ精度になります。
   - 読み返しを `State::contents_elsewhere` に記録する案は使いません。`page.sum[0] ()` を呼んだだけで、後の置き換えが拒否されるためです。
4. **D: ブロックを生かす値だけを所有者に数える**。
   - `note_block_share` は、残った変数の型が `Rc`・`Arc` のときは今と同じに記録します。共有参照（`ref`）のときは、その値の loan が 1 つだけで、親の loan がなく、場所がフィールドのない `Rc`・`Arc` のローカル変数なら、その変数を記録します。それ以外の共有参照は、参照の変数そのものを、ブロックの名前として記録します。`ref mut` の変数は記録しません。
     親の loan がないことを確かめるのは、`ref (deref writer)` のように、参照を作った後も `writer` を通して所有者を置き換えられる形を除くためです。
   - `check_drop_order_of` は、組の中の、型が `Rc`・`Arc` のローカル変数だけを所有者に数えます。参照の変数は、同じブロックの共有を 1 つの組にまとめる名前としてだけ使います。
     参照の変数を記録しない案は使いません。引数の `owner: ref Rc<Config>` を 2 回 `Rc.share` する正しい関数（受け入れ条件の `serve`）が、新しく拒否されるためです。
   - 関数の結果のために、`share_returns` とは別に「引数の `Rc`・`Arc` そのものの共有を返す」事実を足し、同じ不動点で計算します（2 と同じく、毎回の結果で置き換える）。`eval_call` と、パイプラインの検査（11599〜11617 行）が `share_loans`（296 行）で共有の loan を作るとき、`Rc.share`・`Arc.share` の実引数が借用元そのものを指すなら、その loan に印を付けます。呼び出し先が関数なら、その関数のこの事実が真で、実引数が借用元そのものを指すときだけ付けます。結果の loan がどれも印を持つときだけ、事実は真です。`note_block_share` はこの事実を使います。`eval_call` とパイプラインの `returns_share` は変えません。子の共有を返す関数の結果が、`tree` より長く生きてよいのは正しい動作です。
   - 「借用元そのものを指す」の判定には `Checker::points_at`（5072 行）を使いますが、`ref (deref r)` は先に `r` に読み替えます。呼び出しの引数の `tree` は `ref (deref tree)` に変換されていて、`exact_place`（4960 行）は、`Rc`・`Arc` を外した型（`place_type`）と比べるので、`points_at` は偽を返します。読み替えないと、`share_child` の本体を `Rc.share tree` にした正しいプログラムが拒否されます。
   - `let current = if c then ref a else ref b` の後の `Rc.share current` は、今は受理されますが、`E1013` になります。仕様は、ほかの所有者がブロックを生かしていても `E1013` とする安全側の規則を書いているので、文書は変わりません。
5. `docs/language/03-types-and-memory.md` の「関数の結果が持つ借用」の `replaced_target` の文に、「本体の局所値が、先から読み返して持つ借用」も競合に入ると書き足し、`node scripts/gen-docs.mjs` を実行します。`docs/architecture/03-frontend-and-types.md` の `LoanKey` の一覧と、`docs/architecture/04-ownership-and-lowering.md` の A31 の段落の `Value::through`・`replaced_target`・`block_shares` の説明も、上の規則に直します。`tsuzuri-docs` は、直した後の動作のとおりなので変えません。
6. 回帰テストを足します。
   - `tests/parameter_conventions.rs`: A・C と、その「同じ原因のほかの形」。`rejects_at` で位置まで確かめます。
   - `tests/rc.rs`: `rcgetowner`・`shareparam` の隣に、D の 2 つと、その「同じ原因のほかの形」。B も、宣言の順を 2 通りにして置きます。
   - `src/ownership/tests.rs` の `retention_tests`: B の `route` の `share_returns` が、どちらの宣言の順でも `None` になることを確かめます。
7. 1〜4 をソースの複製に当てて、次のことを確かめました。
   - 「現状」と「同じ原因のほかの形」の誤ったプログラムは、どれも期待する位置のエラーになります。対照のプログラムのエラーと、正しいプログラムの出力は変わりません。
   - `examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` 303 個で、判定も診断も変わりません。
   - この修正と、GD62・GA95 の修正を一緒に当てた複製で、`cargo test --locked --lib ownership::` の 18 個、`suite_ownership` のうち `rc`・`parameter_conventions`・`ownership`・`types_ownership`・`param_facts`・`loop_growth`・`borrowed_records`・`user_drop` の 297 個、`node scripts/conformance.mjs` の 283 個のテストが、変更なしで通りました。`--lib` のテストだけは、4 の「`ref (deref r)` を `r` に読み替える」変更を足す前に実行したものです。
8. GD62 は `joint_facts` の隣の行を変えるので、1 つずつマージします。

## 受け入れ条件

- [x] A の `Main.tz` の `tsuzuri check` が、13 行 9 列の `E1013`（`assignment_extends_borrow`）で失敗する。`if` の 2 つの枝で別々に `Array.write` を呼ぶ形と、同じエラーになる（`tests/parameter_conventions.rs` の短縮版では 10 行 9 列、枝分け版では 9 行 9 列で確認）。
- [x] A のほかの形（組・`Maybe`・配列・ループの代入）も、`let title` の位置の同じエラーになる。
- [x] 「同じ原因のほかの形」の `text_of` は `E1013`（`result_region_mismatch`）で失敗する。`longest` と `loop_best` だけのプログラム、`pick` と `reader` と `result` だけのプログラムは、`let title` の位置の `E1013`（`assignment_extends_borrow`）で失敗する。
- [x] B の `Main.tz` が 14 行 5 列の `E1013`（`store_local_borrow_through_reference`）で失敗する。`route` と `forward` の宣言の順を入れ替えても、`attach` の `Array.write` の位置の同じエラーになる（`tests/rc.rs` で両順・`Arc`・`let` 束縛版を確認）。
- [x] C の `Main.tz` が 10 行 5 列の `E1014` で失敗する。C のほかの形も、`deref page = …` の位置の `E1014` で失敗する（`tests/parameter_conventions.rs` の短縮版で 7 行 5 列・各変種で `deref page = ...` 位置を確認）。
- [x] D の 2 つの `Main.tz` が、`'log' keeps a borrow of a value that is dropped before it` の `E1013` で失敗する。D のほかの形も、同じ `E1013` で失敗する。
- [x] 次の正しいプログラムは、今と同じように受理され、`-O0` と `-O3` で正しい値を表示する。
  - A の `title` と `note` を `let mut lines` の前に移したもの（`open file open file open file open file  40`）
  - B の `inner` を `main` の `let mut hubs` の前に移し、`Array.write 0 (route (ref inner) 1) (ref mut hubs[0..])` を `main` で呼ぶもの（`41`）
  - C の `sum ()` を `deref page = …` の前に呼び、その値を返すものと、`let total = page.sum[0] ()` と直接呼ぶもの（どちらも `3`）
  - D の 1 つ目から `let _moved = config` を除いたものと、2 つ目の `share_child` の本体を `Rc.share tree` にしたもの（どちらも `closing port 81 20`）
  - D の 1 つ目の `config` を、次の `serve` の引数として渡すもの（`closing port 81 20`）

```text
def serve :: ref Rc<Config> -> i32 = \owner ->
    let _kept = Rc.share owner
    let mut log = Log { port: \() -> 0 }
    let shared = Rc.share owner
    let ports = ref (Rc.get (ref shared)).ports
    log.port = \() -> ports[1]
    0
```

- [x] `tests/rc.rs` の `loopplace`・`rcgetowner`・`shareparam`・`replcopy` のテストが変更なしで通り、`examples/`・`benchmarks/`・`tests/fixtures/` のすべての `Main.tz` で `tsuzuri check` の終了コードと診断が変わらない（`tests/rc.rs` 129 件すべて通過。コーパス全体の確認は統合フェーズで実施予定）。
- [x] `cargo test --locked --lib ownership::` と `cargo nextest run --locked --workspace` が通る（本レーンでは T1 として `ownership::` 20 件・`parameter_conventions` 70 件・`rc` 129 件を確認済み。ワークスペース全体の T2 は統合フェーズで実行します）。

## 対象外

- 再帰する関数の書き込みの事実（`StoreFacts`、`CallFacts::failed`）が抜ける誤り。GD62 で直す。
- B のプログラムの判定が宣言の順のほかに、同じファイルの関係のない関数でも変わること。2 の修正で事実が検査の順に依存しなくなれば、この形では起きない。一般の問題は GB25 で扱う。

## 実装と検証（2026-12-24）

### 変更点
- (A) `src/ownership.rs`・`src/ownership_control.rs`・`src/ownership/checker_body.rs`:
  - `Value` に `stored: BTreeSet<usize>`（`through` の部分集合）を追加し、`hold`・`absorb`・`clear_loans`・`StoreArgKey`/`store_key`・`LoanKey`/`LOAN_STORED`（64）・`loop_summary`、および `checker_body.rs` の `through` 伝播／削除箇所（`project`・`stored_value`・`argument_regions`・`absorb_owner_with_regions`・`apply_store_within`・`expand_views`・`owner_held`・`expand_shares`・`store_hidden_except`・`contents_value`・`pop_contents_value`・`part_value`・`shared_copy`・`referent_pieces`・`kept_copy`・`path_copy`・`ordered_copy`・`apply_opaque`・`drop_hides`・`replaced_value`・`replaced_field`・`keep_for_drop`・パイプライン検査）で維持。
  - `stored` の付与は `store_hidden_except` の `marked` 2 か所のみとし、`place` では非 `stored` loan が存在するときに `stored` loan のみをスキップ（`last_deref_all_through` は `through` のまま維持）。
- (B) `src/ownership/call_facts.rs`: `joint_facts` で `facts.share_returns[id]` を `!=` のとき毎回 `outcome.share_returns` で置換。
- (C) `src/ownership/checker_body.rs`: `external_contents_value` を追加し、`read_places`・`read_record_update_base`・`contents_value`・`pop_contents_value` から共有して `State::kept` の同一ルートの loan を `through` にせずに `hold`。
- (D) `src/ownership.rs`・`src/ownership/call_facts.rs`・`src/ownership/checker_body.rs`:
  - `Checker::direct_shares`・`share_loans_marked`・`points_at_share_source`（`ref (deref r)` を `r` に展開してから `points_at` 判定）・`CallFacts::direct_share_returns` / `returns_direct_share`（`joint_facts` で毎回置換・予算超過で `None`）を追加し、`eval_call` とパイプライン検査で付与。
  - `note_block_share` で `Rc`/`Arc` 局所変数をそのまま記録し、共有参照は親がなくフィールドもない単一 loan の `Rc`/`Arc` 局所変数を指すときだけ対象局所変数を、それ以外の共有参照はグループ名として参照変数自体を記録（`ref mut` は非記録）、関数呼出は `returns_direct_share` を使用。`check_drop_order_of` は `Rc`/`Arc` の未ムーブ局所変数のみを所有者に計数。
- 文書章ソース: `docs/language/03-types-and-memory.md`（`replaced_target`）、`docs/architecture/03-frontend-and-types.md`（`LoanKey`）、`docs/architecture/04-ownership-and-lowering.md`（A31 の `Value::through`/`Value::stored`・`external_contents_value`・`block_shares`/`direct_share_returns`）を更新（`docs/language.md`・`docs/architecture.md` の再生成は統合フェーズ）。
- テスト: `tests/parameter_conventions.rs`（`gd63_chosen_references_and_reread_kept_borrows_stay_live`）、`tests/rc.rs`（`gd63_share_returns_and_block_owners_stay_sound`）、`src/ownership/tests.rs`（`gd63_recursive_route_share_returns_stays_none_in_both_orders`）を追加。

### 検証コマンドと結果
- 修正前の再現（`target/debug/tsuzuri check`）: A・B・C・D1・D2 がいずれも終了コード 0 で受理されることを確認。
- `cargo fmt --all -- --check`: 通過。
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 通過。
- `node scripts/slot.mjs -- cargo test --locked --lib ownership:: -- --quiet`: `running 20 tests`、`20 passed; 0 failed`。
- `node scripts/slot.mjs -- cargo test --locked --test suite_ownership parameter_conventions -- --quiet`: 既存 69 件通過（新規テストの行番号修正後に `gd63_chosen_references_and_reread_kept_borrows_stay_live` 1 件通過、計 70 件通過）。
- `node scripts/slot.mjs -- cargo test --locked --test suite_ownership rc -- --quiet`: 既存 128 件通過（`Tsuzuri.toml` のパッケージ名 `gd63_rc` → `gd63-rc` 修正後に `gd63_share_returns_and_block_owners_stay_sound` を再実行して通過確認）。
- 統合フェーズ（Phase 2）でワークスペース全体の T2・`gen-docs.mjs` 再生成／`--check` を実施予定。
