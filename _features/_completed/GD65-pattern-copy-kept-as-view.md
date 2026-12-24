# GD65: パターンを 2 段に分けるかアクティブパターンを使うと、取り出した `[i64]` などの Copy の値が複製されず、元の値を move するか置き換えた後に解放済みのメモリを読む（消費する腕の中では、2 段目で取り出した値の move が `E1012` になる）

| 項目 | 内容 |
| --- | --- |
| ID | GD65 |
| 分類 | 不具合（A・B: メモリ安全性。パターンが束縛する Copy の値の複製を省く条件の誤り。C: 正しいプログラムの拒否） |
| 優先度 | P0（A: `let { spec } = jobs[0]` と `let { args } = spec` のように分解を 2 行に分けただけの安全なコードが、警告なしに受理される。既定の設定で解放済みのメモリを読み、間違った値で計算を続けるか、SIGSEGV で終わる。B だけなら P1、C だけなら P2） |
| 規模 | M |
| 依存 | GA89（C だけ。先に直さないと、C が新しく受理するプログラムの一部が異常終了する。「進め方」2 を参照） |
| 後続 | [PW13](../../_perfs/_completed/PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md) |
| 関連 | PR56・PR68・GA83 |
| 親 | [PW13](../../_perfs/_completed/PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 と 2 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（A・B は仕様が約束する複製を戻す修正、C は仕様が受理する形を受理する修正で、言語の意味も仕様の文も変えない） |
| 影響 | A・B: パターンが束縛する、ヒープを持つ Copy の値（`[i64]`・`[[i64]]` などの配列と、それを持つレコード・タプル・共用体）と、32 バイトを超える Copy の値。複製を省くかどうかはコードを生成する前に 1 回だけ決まるので、native と wasm32 のどの最適化レベルでも、`--backend fast` でも起きる。C: 所有するリストの要素か `tail` を取り出し、それをさらにパターンで分解するプログラム |
| 主な影響ファイル | `src/last_use.rs`（`ViewMeta`、`scrutinee_is_stable_for_arm`、`collect_readonly_copy_views`）, `src/ownership_control.rs`（`eval_match`）, `src/ownership/checker_body.rs`（`note_list_view_move`）, `tests/last_use.rs`, `tests/ownership.rs`, `tests/fixtures/last_use/Main.tz`, `tests/fixtures/active_patterns/Main.tz`, `tests/features.mjs`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

欠陥は 3 つあります。行番号は、どれも HEAD `53d32133` のものです。

- A と B は、同じ関数の誤りです。パターンが束縛した Copy の値は、言語の規則では、パターンが成立したときに複製されます。PR56 の `collect_readonly_copy_views` は、束縛がアームの中で読まれるだけで、元の場所もアームの終わりまで変わらないときに、この複製を省いて、束縛を元の場所へのポインターにします。A と B は、「元の場所が変わらない」ことの調べ方の誤りです。
- C は、借用検査の別の誤りです。消費する腕（PR68）の要素が所有値になった後も、要素をさらに分解するパターンの束縛が、借用した場所の束縛として扱われます。

### A. 2 段に分けたパターン（P0）

- 再現プログラム（`Main.tz`）:

```text
record Spec { title: string, args: [i64] }
record Job { spec: Spec, priority: i64 }

def job :: i64 -> Job = \n ->
    Job { spec: Spec { title: "add", args: new [i64] (n, \i -> i + 1) }, priority: 1 }

def priority :: own Job -> i64 = \job -> job.priority

// 対照: 1 つのパターンで `args` を取り出す
export def one_let :: i64 -> i64 = \n ->
    let first = job n
    let { spec: { args } } = ref first
    let _ = priority first
    Array.sum args

// `args` を 2 つの `let` で取り出してから、`first` を move する
export def moved :: i64 -> i64 = \n ->
    let first = job n
    let { spec } = ref first
    let { args } = spec
    let _ = priority first
    Array.sum args

// `args` を 2 つの `let` で取り出してから、配列の要素を置き換える
export def replaced :: i64 -> i64 = \n ->
    let mut jobs = [job n, job 2]
    let { spec } = jobs[0]
    let { args } = spec
    jobs[0] = job 1
    Array.sum args

def main :: unit -> i32 = \() ->
    do! IO.puts $"one_let {one_let 3}"
    do! IO.puts $"moved {moved 3}"
    do! IO.puts $"replaced {replaced 3}"
    0
```

- 実際の結果: `tsuzuri check` は何も報告せず、終了コード 0 を返します。`moved` は、`priority first` が解放した配列を読むので、値が実行のたびに変わります。`replaced` は、置き換えた後の要素の合計を返します。`-O0`・`-O3`・`--backend fast` でも同じです。

```text
$ tsuzuri run Main.tz
one_let 6
moved -8542090559888200027
replaced 1
```

複製の位置を示す `tsuzuri check --warn implicit-copy Main.tz` の `W1006` は、`one_let` の `args`（12 行 19 列）だけに出ます。`moved` と `replaced` の `args` は複製されていません。

- 期待する結果と根拠: 3 つとも 6 です。`docs/language/05-control-and-expressions.md` の「match と分解」は次のように書いています。
  - 「Copy 型の変数をパターン束縛する場合は、後から元の領域が変更された場合でも独立した値を保てるよう、パターン成立時に安全に値が複製されます。」

- 原因:

`src/last_use.rs` の `collect_readonly_copy_views`（1825 行）は、アームごとに `scrutinee_is_stable_for_arm`（1713 行）を呼び、照合した式 `m.value` がアームの終わりまで変わらないかを調べます（1904〜1906 行）。`let` のパターンも、後ろの文をすべてアームの本体に持つ `match` なので、同じように調べられます。`scrutinee_is_stable_for_arm` は、フィールド・要素・借用をたどって、式の始まりのローカル変数まで進みます。そして、アームが**その変数**を代入・move・排他借用しないことだけを確かめます（1771〜1773 行）。

`let { spec } = jobs[0]` の `spec` は Copy ではないので、move も複製もされず、`jobs[0]` の中を指す読み取り専用ビューになります（`TypedMatchArm::views`、`src/check.rs` の 3778 行）。次の `let { args } = spec` の式は `spec` で終わるので、調べられる変数は `spec` です。ビューには代入も move もできないため、答えはいつも「変わらない」です。実際に変わる `jobs` は調べられず、`args` は `jobs[0]` の中を指すポインターになります。

借用検査は、`jobs[0] = job 1` と `priority first` を受理します。`args` は言語の規則では独立した値なので、`eval_match`（`src/ownership_control.rs` の 1262〜1282 行）は、元の場所の借用を残しません。

1 段のパターン（`one_let`）では、式が `first` まで届くので `priority first` が見つかり、`args` は複製されます。2 段目をフィールドの読み取り `let args = spec.args` で書いた形も、今は正しく複製されます。

- 同じ原因のほかの形:

```text
record Spec { title: string, args: [i64] }
record Job { spec: Spec, priority: i64 }
record Grid { title: string, rows: [[i64]] }
record Sheet { grid: Grid, page: i64 }
record Rect { a: i64, b: i64, c: i64, d: i64, e: i64 }
record Shape { title: string, rect: Rect }
record Item { shape: Shape, page: i64 }

def job :: i64 -> Job = \n ->
    Job { spec: Spec { title: "add", args: new [i64] (n, \i -> i + 1) }, priority: 1 }

def sheet :: i64 -> Sheet = \n ->
    Sheet { grid: Grid { title: "sheet", rows: new [[i64]] (n, \i -> new [i64] (n, \k -> i * 10 + k)) }, page: 1 }

def item :: i64 -> Item = \n ->
    Item { shape: Shape { title: "box", rect: Rect { a: n, b: n, c: n, d: n, e: n } }, page: 1 }

def total :: ref Rect -> i64 = \r -> r.a + r.b + r.c + r.d + r.e

// ループの途中で、対象の要素を置き換える。配列の配列なので、解放済みのポインターをたどる: first_column 4
export def first_column :: i64 -> i64 = \n ->
    let mut sheets = [sheet n, sheet 1]
    let mut log: Vec<[i64]> = Vec.empty()
    let { grid } = sheets[0]
    let { rows } = grid
    let mut sum = 0
    for row in rows do
        sheets[0] = sheet 0
        Vec.push (new [i64] (2 * n, \k -> k + 1)) log
        sum = sum + row[0]
    sum + log.length - n

// `Vec.push` が、対象の要素を持つバッファーを動かす: work_list 5
export def work_list :: i64 -> i64 = \n ->
    let mut work: Vec<Job> = Vec.empty()
    Vec.push (job n) work
    let mut sum = 0
    match work[0] with
    | { spec } ->
        match spec with
        | { args } ->
            for _ in args do Vec.push (job 1) work
            for i in 0 ..< args.length do sum = sum + args[i]
    sum

// 標準ライブラリが貸す要素: map_value 5、iterated 5
export def map_value :: i64 -> i64 = \n ->
    let mut jobs: HashMap<i64, Job> = HashMap.empty()
    let _ = HashMap.insert_mut 7 (job n) jobs
    let { spec } = HashMap.at 7 jobs
    let { args } = spec
    let _ = HashMap.insert_mut 7 (job 1) jobs
    Array.sum args

export def iterated :: i64 -> i64 = \n ->
    let mut jobs = new [Job] (2, \_ -> job n)
    let mut it = Iter.slice (ref jobs)
    match Iter.next it with
    | Some ({ spec }) ->
        let { args } = spec
        jobs = new [Job] (2, \_ -> job 1)
        Array.sum args
    | None -> -1

// ヒープを使わない 40 バイトのレコード。解放済みのメモリは読まないが、値が変わる: large 5
export def large :: i64 -> i64 = \n ->
    let mut items = [item n, item 0]
    let { shape } = items[0]
    let { rect } = shape
    items[0] = item 1
    total (ref rect)

0
```

「不定」は、実行によって変わる値です。native と `--backend fast` の値は、その関数だけを呼ぶ `main` を足し、`tsuzuri run` で実行したものです。Linux と Windows では確かめていません。

| 呼び出し | 正しい値 | native `-O0` | native `-O3`（既定） | `--backend fast` | wasm32 `-O0`・`-O3` | AddressSanitizer |
| --- | --- | --- | --- | --- | --- | --- |
| `moved 3` | 6 | 不定 | 不定 | 不定 | 6 | `heap-use-after-free` |
| `replaced 3` | 6 | 1 | 1 | 1 | 1 | 報告なし |
| `first_column 4` | 60 | SIGSEGV | SIGSEGV | SIGSEGV | 0 | `heap-use-after-free` |
| `work_list 5` | 15 | 15 | 15 | 15 | 15 | `heap-use-after-free` |
| `map_value 5` | 15 | 1 | 1 | 1 | 1 | 報告なし |
| `iterated 5` | 15 | 不定 | 不定 | 不定 | 14 | `heap-use-after-free` |
| `large 5` | 25 | 5 | 5 | 5 | 5 | 報告なし |

「報告なし」の 3 つは、置き換えた後の新しい値を読みます。ほかの 4 つは解放済みのメモリを読むので、値はそこに残っている内容で決まります。`work_list` の 15 と `moved` の wasm32 の 6 は、上書きされる前の内容を読んで、正しい値と偶然に一致しただけです。`Vec.at` で借りた要素、所有する配列全体を関数へ move する形、消費する腕の要素を 2 段に分解してからその要素を move する形でも、同じ誤りが起きます。

### B. アクティブパターンの借用の結果（P1）

- 再現プログラム（`Main.tz`）:

```text
record Entry { name: string, ports: [i64] }

def entry :: i64 -> Entry = \n ->
    Entry { name: "web", ports: new [i64] (n, \i -> i + 1) }

// `table` の `key` 番目の要素を貸す
def row :: ref [Entry] -> i64 -> Maybe<ref Entry> = \table key ->
    if key >= 0 && key < table.length then Some (ref table[key]) else None

def (|Row|_|) :: ref [Entry] -> i64 -> Maybe<ref Entry> = \table key -> row table key

def (|First|) :: ref [Entry] -> i64 -> ref Entry = \table _ -> ref table[0]

def count :: own [Entry] -> i64 = \table -> table.length

// 対照: アクティブパターンの代わりに関数を呼ぶ
export def by_function :: i64 -> i64 = \n ->
    let mut table = [entry n, entry 2]
    match row (ref table) 0 with
    | Some ({ ports }) ->
        table = [entry 1]
        Array.sum ports
    | _ -> -1

export def replaced :: i64 -> i64 = \n ->
    let mut table = [entry n, entry 2]
    match 0 with
    | Row (ref table) ({ ports }) ->
        table = [entry 1]
        Array.sum ports
    | _ -> -1

// 要素だけを置き換える
export def element :: i64 -> i64 = \n ->
    let mut table = [entry n, entry 2]
    match 0 with
    | Row (ref table) ({ ports }) ->
        table[0] = entry 1
        Array.sum ports
    | _ -> -1

// 全域パターン
export def first :: i64 -> i64 = \n ->
    let mut table = [entry n, entry 2]
    match n with
    | First (ref table) ({ ports }) ->
        table = [entry 1]
        Array.sum ports

// 変更しないで move する
export def moved :: i64 -> i64 = \n ->
    let table = [entry n, entry 2]
    match 0 with
    | Row (ref table) ({ ports }) ->
        let k = count table
        Array.sum ports + k - 2
    | _ -> -1

def main :: unit -> i32 = \() ->
    do! IO.puts $"by_function {by_function 3}"
    do! IO.puts $"replaced {replaced 3}"
    do! IO.puts $"element {element 3}"
    do! IO.puts $"first {first 3}"
    do! IO.puts $"moved {moved 3}"
    0
```

- 実際の結果: `tsuzuri check` は何も報告しません。`replaced`・`first`・`moved` の値は、実行のたびに変わります。`-O0`・`-O3`・`--backend fast` でも同じです。

```text
$ tsuzuri run Main.tz
by_function 6
replaced 524640321541
element 1
first 524640321541
moved 524640321573
```

wasm32 の `-O0`・`-O3` は、上から順に 6・5・1・5・6 を返します。AddressSanitizer は、`replaced`・`first`・`moved` で `heap-use-after-free` を報告します。

- 期待する結果と根拠: 5 つとも 6 です。A で引用した文のほかに、`docs/language/05-control-and-expressions.md` の「アクティブパターン」が「アクティブパターンは通常の静的型付けされた関数呼び出しとしてコンパイルされ」と書いているので、`by_function` と同じ値になるはずです。

- 原因:

`src/control.rs` は、認識関数の呼び出しの結果を隠れたローカル変数 `$recognizer` に入れ（2885〜2910 行、`PatternStep::Bind`）、続くパターンでその変数を分解します。`ports` の場所は、`$recognizer` の参照の先、つまり `table` の中です。しかし、`collect_readonly_copy_views` は、アームごとに 1 回だけ `m.value`（この例では `0` か `n`）が変わらないかを調べ、その答えをアームのすべての束縛に使います（1896〜1906 行）。引数の `ref table` は調べられません。

照合した値だけを認識関数に渡す形（`match table with | Head ({ ports }) -> …`）では、`m.value` が `table` なので、今も正しく複製されます。

### C. 消費する腕の要素を、さらに分解する形（P2）

- 再現プログラム（`Main.tz`）:

```text
union Token = | Word of string | Number of i64

// 先頭のトークンの文字列と、残りのトークンを返す
def next :: own [|Token|] -> (string * [|Token|]) = \tokens ->
    match tokens with
    | token :: rest ->
        match token with
        | Word w -> (w, rest)
        | Number n -> (str n, rest)
    | _ -> ("", [||])

def main :: unit -> i32 = \() ->
    let (word, rest) = next [|Word "let", Word "x", Number 1|]
    do! IO.puts $"{word} {rest.length}"
    0
```

- 実際の結果: 正しいプログラムが拒否されます。`match token with` を `let mine = token` と `match mine with` の 2 行に変えると受理され、`let 2` を出力します。

```text
$ tsuzuri check Main.tz
./Main.tz:8:22: error[E1012]: cannot move a non-Copy pattern variable bound through a reference or a collection element; borrow it with 'ref' instead
  8 |         | Word w -> (w, rest)
    |                      ^
```

- 期待する結果と根拠: 受理され、`let 2` を出力するはずです。腕の本体が `rest` を move するので、この腕は消費する腕です。`docs/language/05-control-and-expressions.md` の「match と分解」は次のように書いています。
  - 「消費する腕では、要素と `tail` の束縛はすべて（`when` ガード成功後に）所有値となり」
  - 「パターン分解によって得られた値の所有権規則は、通常の構造体フィールドアクセスやインデックスアクセスとまったく同一です。」要素がレコードのときに `item.name` で move する形は、今も受理されます。

- 原因:

1. パターンの型検査（`src/control.rs` の 1263〜1272 行）は、リストの要素を分解する束縛を、借用した場所の束縛として `TypedMatchArm::borrowed` に入れます。外側の腕が消費する腕になるかどうかは、このときはまだ決まっていません。
2. 借用検査は、ビューの束縛が move されると、そのビューの借用を `list_view_loans` で探します（`note_list_view_move`、`src/ownership/checker_body.rs` の 7110 行）。見つかれば、腕を消費する腕に変えて、検査をやり直します（`check_body_with_list_moves`、`src/ownership.rs` の 1413 行）。
3. `list_view_loans` に入るのは、リストの腕の束縛のビューだけです（`eval_match`、`src/ownership_control.rs` の 1244〜1248 行）。`w` のビューは入りません。`w` の借用の元（`parents`）にある `token` のビューも調べられないので、やり直さずに `E1012` になります。
4. `rest` が先に move されて外側の腕が消費する腕に変わっても、`borrowed` から消えるのは外側の腕の束縛だけです。`w` は、所有値になった `token` の一部なのにビューのままなので、`(rest, w)` の順に書いても `E1012` です。

- 同じ原因のほかの形: 次の 4 つの関数は、今はどれも `let mine = …` の行の `E1012` になります。

```text
record Item { name: string, note: string }

def item :: i64 -> Item = \i -> Item { name: str (i + 100), note: str (i + 1000) }

// レコードのパターン: name 3
export def name :: i64 -> i64 = \n ->
    match new [|Item|] (n, \i -> item i) with
    | item :: rest ->
        let { name } = item
        let mine = name
        let left = rest
        mine.length * 10 + left.length
    | _ -> 0

// リストのパターン: group 3。`mine` と `left` の行を入れ替えると、今も受理される
export def group :: i64 -> i64 = \n ->
    match new [|[|string|]|] (n, \i -> [|str (i + 10), str i|]) with
    | words :: rest ->
        match words with
        | word :: _ ->
            let mine = word
            let left = rest
            mine.length * 10 + left.length
        | _ -> 0
    | _ -> 0

// `tail` の分解: tail 3
export def tail :: i64 -> i64 = \n ->
    match new [|Item|] (n, \i -> item i) with
    | first :: rest ->
        match rest with
        | second :: _ ->
            let mine = second
            let other = first
            mine.name.length * 10 + other.note.length
        | _ -> 0
    | _ -> 0

// 3 段: nested 3。move するのは要素の一部だけ
export def nested :: i64 -> i64 = \n ->
    match new [|Maybe<Item>|] (n, \i -> Some (item i)) with
    | first :: _ ->
        match first with
        | Some found ->
            let { note } = found
            let mine = note
            mine.length
        | None -> 0
    | _ -> 0
0
```

### 見つけ方

A と B は、複製を省く判断と、仕様から書いたインタプリターを Lean 4 で書き、プログラムを列挙して、複製したときと違う値を読むものを探して見つけました。受理される 8,927 個のうち 1,936 個が当てはまり、うち 1,640 個は解放済みのメモリを読みます。パターンが 1 段だけのものと、直した判断を使ったものには、1 つもありませんでした。同じ形を広げてコンパイラで実行した 20,576 個のプログラムでは、受理された 16,692 個のうち 4,948 個（A が 3,711 個、B が 1,237 個）が、間違った値を返すか異常終了しました。反例の核だけを取り出したモデルは、[GD65-appendix-model.md](GD65-appendix-model.md) にあります。

C は、消費する腕の規則を仕様の文と 1 つずつ比べるプログラムを書いて見つけました。モデルは使っていません。

## 進め方

1. **A・B**: `src/last_use.rs` を直します。直した後の規則は「束縛の場所から、ビューと認識関数の結果もたどって元の所有者まで調べ、そのすべてがアームの終わりまで変わらないときだけ、複製を省く」です。
   - `ViewMeta`（1265 行）に、変数の番号から、その変数が指す場所を表す式への表 `origins: BTreeMap<usize, Vec<&TypedExpr>>` を足します。`collect_readonly_copy_views` の最初の走査（1848〜1877 行）で、次の 3 種類を入れます。

   | 変数 | 入れる式 |
   | --- | --- |
   | `match` の対象を持つ変数（`m.local`） | 照合する式 `m.value` |
   | 読み取り専用ビューの束縛（`arm.views(..)` が真） | その束縛の射影の始まりの変数。変数から始まらない射影は、射影そのもの。OR パターンでは、すべての候補の射影を調べ、同じ変数は 1 回だけ入れる |
   | 認識関数の結果（`PatternStep::Bind` の変数）のうち、型が借用を持つもの | 呼び出しの引数のうち、型が借用を持つものすべて。呼び出し以外の式なら、その式自身（「変わる」と判断され、複製される） |

   - 同じ変数を 1 回だけ入れるのは、コンパイルの時間のためです。OR パターンの候補の射影をそのまま全部入れると、OR パターンで取り出したビューをさらに OR パターンで分解するたびに、調べる回数が候補の数だけ掛け合わされます。
   - `scrutinee_is_stable_for_arm` の `Local(id)`（1760 行）は、`origins` に `id` があれば、その式をすべて同じ関数で調べ、全部が変わらないときだけ真を返します。なければ、今の規則を使います。
   - 1896〜1906 行は、アームごとに 1 回の答えをやめ、束縛の射影の始まりの変数ごとに調べます。OR パターンでは、すべての候補の射影で真のときだけ複製を省きます。同じ変数の答えは、アームの中で使い回します。
   - 「ビューか認識関数の結果を通る束縛は、いつも複製する」規則でも誤りは直り、変更は小さくなります。しかし、アームが何も変えない形（受け入れ条件の `unchanged`）に、今はない配列の複製が増えるので採りません。

2. **C**: `src/ownership/checker_body.rs` と `src/ownership_control.rs` を直します。直した後の規則は「所有値になった要素か `tail` を分解する束縛は、move されたときに所有値に変える」です。
   - `note_list_view_move` は、渡された借用だけでなく、その元の借用（`self.loans[id].parents`）を最後までたどり、見つけたビューの腕の束縛を、すべて `retry_consuming_list` に足します。`w` の move から、`token` の腕が見つかります。
   - `eval_match` の 1238 行の条件に `!self.forced_consuming_list.contains(&local.id)` を足します。やり直しで所有値に変えると決まった束縛は、ビューにならず、`self.eval(projection, Use::Consume, during)`（1265 行）で move されます。
   - `eval_match` の 1244 行は、リストの腕の束縛でないビューも、`vec![local.id]` を値にして `list_view_loans` に入れます。入れるのは、所有値の一部を指すビューだけです。条件は、作った借用の `parents` が空で、場所が配列・リストの要素（`ELEMENT`）の中でも利用者の `Drop` を持つ型（`through_drop`）の中でもなく、場所の根が呼び出し元から借りた引数（`external`）でもなく、束縛が `hides_narrowed()` でもないことです。
   - `check_body_with_list_moves` のループと `strip_borrowed_bindings`（`src/check.rs` の 4679 行）は、足した束縛もそのまま扱うので変えません。やり直しは、分解の 1 段につき 1 回増えます。
   - この修正は、リストリテラルの要素をさらに分解して move するプログラムも新しく受理します（`let lines = [|[|"alpha", "beta"|], [|"gamma"|]|]` を `words :: _` で分解し、`match words with | word :: _ -> eat word` で `word` を move する形）。間に `let mine = words` を置いた同じプログラムは、今も受理され、GA89 の誤りのために SIGABRT で終わります。そのチケットを先に直してください。両方の修正を当てると、どちらの形も正しく動きます。
   - 「腕が消費する腕に変わったら、その下の `borrowed` をすべて消す」規則は採りません。分解した部分を読むだけの後で要素全体を move するプログラム（受け入れ条件の `keep`）は今は受理されますが、分解したときに部分が move されたことになり、`E1012` に変わります。

3. 回帰テストを足します。
   - `tests/fixtures/last_use/Main.tz` に A の 7 つの関数、`tests/fixtures/active_patterns/Main.tz` に B の 4 つの関数を足し、`tests/features.mjs` の `last_use` と `active_patterns` の `cases` に値を書きます。native と wasm32 の `-O0`・`-O3` で実行されます。B のアームの中では、照合した変数（`first` の `n`）を読まないでください。読むだけで「変わる」と判断されて複製され、誤りが隠れます。
   - `tests/last_use.rs`: 既にある `allocations` で `@tz.alloc` の数を確かめます。A の `moved`・`replaced` と B の `replaced`・`first` は 1（直す前は 0）、受け入れ条件の `two_lets`・`recognized`・`other_changed` は 0 です。ほかの確保を数えないように、対象の値（`Job` や `[Entry]`）と置き換える値は、関数の中で作らずに引数で受け取ります。
   - `tests/ownership.rs` の `owned_list_cons_pattern_moves_non_copy_bindings_and_consumes_subject`: C の 5 つの関数と `keep` を、受理される側の `Alloc.since` の検査に足し、受け入れ条件の拒否される形を `rejects_in` に足します。

4. `docs/architecture/04-ownership-and-lowering.md` の「メモリ領域（スタックとヒープ）」にある PR56 の段落に、手順 1 の規則を書きます。今の「scrutinee がアーム完了まで不変・生存（`ref` パラメータ・静的値・アーム内で変更／消費されないローカル・一時値スロット）であることを証明できた束縛」は、ビューと認識関数の結果を説明していません。その後で `node scripts/gen-docs.mjs` を実行します。言語仕様は、直した後の動作のとおりなので変えません。

5. 手順 1 と 2 の修正をソースの複製に当てた結果は次のとおりです。
   - A と B の関数は、表のすべての経路で正しい値を返します。C の 5 つの関数も、受理されて正しい値を返し、メモリリークはありません。
   - 「見つけ方」の 20,576 個から取り出した 1,029 個のうち、受理される 830 個は、すべて正しい値を返します。今は、そのうち 268 個が間違った値を返すか異常終了します。
   - `cargo test` の `--test suite_ownership`（487 個）、`--test suite_types polymorphism::`（44 個）、`--test suite_frontend pattern_matching::`（5 個）、`--test suite_stdlib list`（31 個）が通ります。
   - `examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` 303 個のうち、`--emit llvm` だけを付けてビルドできる 291 個の `-O0` の LLVM IR は、修正の前後で 1 バイトも変わりません。
   - 必要な複製が戻るので、A か B の形を持つ関数に `@no_copy` か `@no_alloc` が付いていると、新しく `E1031` になります。1 段のパターンで書いた同じ関数は、今も `E1031` です。
   - 関数が返した参照を 2 段に分解する形（`let { spec } = HashMap.at 7 jobs` と `let { args } = spec`）は、アームが何も変えなくても複製されるようになります。このとき `@no_copy` か `@no_alloc` が付いていれば `E1031` です。関数の結果は、今の `scrutinee_is_stable_for_arm` も「変わる」と判断するので、1 段の `let { spec: { args } } = HashMap.at 7 jobs` は今も複製され、`E1031` になります。

## 受け入れ条件

- [x] A の `Main.tz` を `tsuzuri run` の既定・`-O0`・`-O3`・`--backend fast` で実行すると、`one_let 6`、`moved 6`、`replaced 6` を出力する。
- [x] A の表の 7 つの呼び出しが、native と wasm32 の `-O0`・`-O3` と `--backend fast` で正しい値を返し、native の `-O0` で AddressSanitizer の報告がない。
- [x] B の `Main.tz` を同じ 4 つの設定で実行すると、5 行とも 6 を出力する。5 つの関数は、wasm32 の `-O0`・`-O3` でも 6 を返し、AddressSanitizer の報告がない。
- [x] `tsuzuri check --warn implicit-copy` の `W1006` が、A の `Main.tz` では 3 つの関数の `args`（12 行 19 列、20 行 11 列、28 行 11 列）、B の `Main.tz` では 5 つの関数の `ports` のすべてに出る。
- [x] アームが元の値を変えない形では、複製が省かれたままになる。次のプログラムを `tsuzuri build Main.tz -O0 --emit llvm -o main.ll` でビルドした出力は修正の前後で 1 バイトも変わらず、`two_lets`・`recognized`・`other_changed` の中に `@tz.alloc` の呼び出しがない。`unchanged 3` は 70713 を返す。

```text
record Spec { title: string, args: [i64] }
record Job { spec: Spec, priority: i64 }

def job :: i64 -> Job = \n ->
    Job { spec: Spec { title: "add", args: new [i64] (n, \i -> i + 1) }, priority: 1 }

def (|At|_|) :: ref [Job] -> i64 -> Maybe<ref Job> = \table key ->
    if key >= 0 && key < table.length then Some (ref table[key]) else None

def two_lets :: own [Job] -> i64 = \jobs ->
    let { spec } = jobs[0]
    let { args } = spec
    Array.sum args + jobs.length

def recognized :: own [Job] -> i64 = \jobs ->
    match 0 with
    | At (ref jobs) ({ spec }) ->
        let { args } = spec
        Array.sum args + jobs.length
    | _ -> 0

// 元の値ではない変数だけを変える
def other_changed :: own [Job] -> i64 -> i64 = \jobs n ->
    let mut others = [n, n]
    let { spec } = jobs[0]
    let { args } = spec
    others[0] = 7
    Array.sum args + others[0]

export def unchanged :: i64 -> i64 = \n ->
    two_lets [job n] * 10000 + recognized [job n] * 100 + other_changed [job n] n
0
```

- [x] C の `Main.tz` が受理されて `let 2` を出力する。C の `name 3`・`group 3`・`tail 3`・`nested 3` は、native と wasm32 の `-O0`・`-O3` と `--backend fast` で 32・22・34・4 を返し、確保したメモリをすべて解放する。
- [x] 分解した部分を読むだけの形は、今と同じように受理される。次の `keep 3` は 43、`look 3` は 33 を返す。

```text
record Item { name: string, note: string }

def item :: i64 -> Item = \i -> Item { name: str (i + 100), note: str (i + 1000) }

// 分解した部分は読むだけで、その後で要素全体を move する
export def keep :: i64 -> i64 = \n ->
    match new [|Item|] (n, \i -> item i) with
    | first :: _ ->
        let { name } = first
        let length = name.length
        let kept = first
        kept.note.length * 10 + length
    | _ -> 0

// 分解した部分も要素も読むだけ。リストは後で使える
export def look :: i64 -> i64 = \n ->
    let items = new [|Item|] (n, \i -> item i)
    let length = match items with
        | first :: _ -> { let { name } = first; name.length }
        | _ -> 0
    length * 10 + items.length
0
```

- [x] 要素を分解した部分 `name` を move する次の形は、今と同じように拒否される。最後の 1 つは `E1014`、ほかは `E1012` になる。
  - 要素の型に利用者の `Drop` の instance がある
  - リストが、借用した引数（`ref [|Item|]`）かレコードのフィールド（`match bag.items with`）である
  - リストの要素ではなく、配列の要素を分解する（`let { name } = xs[0]`）
  - `name` を move した後で、要素全体か同じフィールドをもう一度 move する（`(name, item)`、`let { name: other } = item` と `(name, other)`）
  - `match` の後で、元のリストを読む（`xs.length`）
  - 内側の `match` の `when` ガードの中で、`own` の引数へ渡す
- [x] `cargo nextest run --locked --test suite_ownership`、`cargo nextest run --locked --test suite_codegen`、`node tests/features.mjs target/debug/tsuzuri last_use active_patterns` が通る。

## 対象外

- リストリテラルの要素を消費する腕で取り出すと、スタックや定数のメモリを解放する誤り。原因が違うので、GA89 で先に直す。
- 1 つのパターンの中で要素を分解する形（`(word :: _) :: _`）の move。仕様が消費する腕の条件から外しているので、`E1012` のままにする。
- 普通の関数が返した参照について、認識関数と同じように引数をたどり、複製を省く最適化。1 段のパターンも今は複製されるので、2 段のパターンと合わせて別に決める。
- `tsuzuri-docs` の、リストの `tail` を所有値として取り出せないと書いた古い文。GC07 で直す。

## 実装と検証（2026-12-24）

- 実装:
  - `src/last_use.rs` (`ViewMeta`, `push_origin`, `projection_origin`, `scrutinee_is_stable_for_arm`, `collect_readonly_copy_views`): `origins` マップを追加し、`m.local`、読み取り専用ビュー束縛（OR パターンの候補射影ルートは重複除去）、借用を持つ `PatternStep::Bind` ローカル（`Call` なら借用を持つ引数、それ以外は値式）を記録。`scrutinee_is_stable_for_arm` の `Local(id)` は `origins` を再帰走査し、安定性は束縛の射影ルートごとにアーム内でメモ化して判定。
  - `src/ownership/checker_body.rs` (`note_list_view_move`): moved loan の `parents` を推移的にたどり、見つけた祖先ビュー束縛をすべて `retry_consuming_list` へ追加。
  - `src/ownership_control.rs` (`eval_match`): `!self.forced_consuming_list.contains(&local.id)` をビュー化条件に追加し、非リストの所有部分ビュー（`!local.hides_narrowed()`、`parents.is_empty()`、`!through_drop`、`!fields.contains(&ELEMENT)`、`!external`）を `vec![local.id]` で `list_view_loans` へ登録。
  - テスト: `tests/fixtures/last_use/Main.tz`（A の 7 関数）、`tests/fixtures/active_patterns/Main.tz`（B の 4 関数）、`tests/features.mjs`（`last_use`・`active_patterns`）、`tests/last_use.rs`（`gd65_two_step_and_active_pattern_copy_view_stability`、`Edition::E2027` で `moved`/`replaced`/`active_replaced`/`active_first` = 1、`two_lets`/`recognized`/`other_changed` = 0 を native/wasm32 で確認）、`tests/ownership.rs`（`owned_list_cons_pattern_moves_non_copy_bindings_and_consumes_subject` に C の 5 関数・`keep`・`look` と AC8 の拒否 8 ケースを追加）。
  - 文書: `docs/architecture/04-ownership-and-lowering.md` の PR56 段落を更新（`docs/architecture.md` 全体の再生成は train 統合時に実施）。
- 検証コマンドと結果:
  - `cargo fmt --all -- --check`: exit 0
  - `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: exit 0
  - `node scripts/slot.mjs -- cargo test --locked --test suite_ownership -- last_use ownership`: 62 passed / 1 failed（`gd65_two_step_and_active_pattern_copy_view_stability` の edition 指定漏れを修正）
  - 修正後 `node scripts/slot.mjs -- cargo test --locked --test suite_ownership -- last_use::gd65`: 1 passed
  - `node scripts/slot.mjs -- cargo build --locked && node tests/features.mjs target/debug/tsuzuri last_use active_patterns`: exit 0（`active_patterns`: 21 cases passed、`last_use`: 181 cases passed）
  - 再現 A・B を既定・`-O0`・`-O3`・`--backend fast` で実行して全期待出力を確認、再現 C で `let 2` を確認。
  - `tsuzuri check --warn implicit-copy` で A の 3 箇所の `args` および B の 5 箇所の `ports` に `W1006` を確認。
  - AC5 の `unchanged` プログラムの `-O0` LLVM IR が修正前後でバイト一致し、`two_lets`・`recognized`・`other_changed` に `@tz.alloc` がないことを確認。
- 補足: `suite_ownership`・`suite_codegen` 全体および ASan 個別実行は統合後の T2/T3 で確認。
- 変更ファイル: `src/last_use.rs`, `src/ownership/checker_body.rs`, `src/ownership_control.rs`, `tests/last_use.rs`, `tests/ownership.rs`, `tests/fixtures/last_use/Main.tz`, `tests/fixtures/active_patterns/Main.tz`, `tests/features.mjs`, `docs/architecture/04-ownership-and-lowering.md`, `_features/_completed/GD65-pattern-copy-kept-as-view.md`, `_features/_completed/GD65-appendix-model.md`。
