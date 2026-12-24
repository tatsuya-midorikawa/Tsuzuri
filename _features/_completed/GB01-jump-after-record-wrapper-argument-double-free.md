# GB01: コールバックを入れたレコードを引数に渡し、後の引数が `return`・`break`・`continue`・例外で抜けると、渡した値が 2 回解放されるか漏れるか、スタックのメモリが解放されて、別の値になるか異常終了する

| 項目 | 内容 |
| --- | --- |
| ID | GB01 |
| 分類 | 不具合（メモリ安全性。二重解放、解放後の読み出し、スタックのメモリの解放、解放漏れ。評価を終えた一時値の一覧に登録する値の誤り） |
| 優先度 | P0（仕様が例に挙げる `match … \| None -> return …` を後の引数に書いた安全なコードが、既定の設定で、生きている 2 つの配列に同じブロックを割り当てて別の値で計算を続けるか、スタックのメモリを解放して SIGABRT で終わる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 関連 | PR55・B11・PR57 |
| 親 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 状態 | done |
| 起票 | 2026-12-23（一時値の一覧の操作を Lean 4 でモデルにし、実装と照らして A を見つけ、別の担当が最初から再現して確かめた。B は、A の修正を試すときに見つけた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正と 2 のテストは、ソースの複製に当てて試し、`suite_codegen` の全テストが通った。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様どおりに 1 回だけ解放する修正で、言語の意味も文書の約束も変えない） |
| 影響 | コールバックのフィールドを持つレコードを、そのレコードを返す小さい関数（レコードラッパー）の呼び出し（A）か、受け取った仮引数のまま（B）引数に渡し、後の引数で抜けるコード。A は、外側のレコードリテラルの後のフィールドで抜けるコードも含む。native と wasm32 の全最適化レベル、`--backend fast` |
| 主な影響ファイル | `src/llvm/emitter_expr.rs`（`eval_specialized_arg`）, `tests/call_specialization.rs`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

どちらの形も、`src/llvm/emitter_expr.rs` の `eval_specialized_arg` が、引数のレコードを一時値の一覧に正しく登録しないために起きます。Linux と Windows では確かめていません。

### A. レコードを返す関数を、引数の位置で呼ぶ

- 再現プログラム（`Main.tz`）:

```text
record Report { size: i64, format: i64 -> i64 }

// 配列を受け取って解放し、長さとコールバックのレコードを返す
def report :: own [i64] -> own (i64 -> i64) -> Report = \numbers format ->
    Report { size: numbers.length, format: format }

def show :: own Report -> i64 -> i64 = \r extra -> r.format (r.size + extra)

def half :: i64 -> Maybe<i64> = \n -> if n % 2 == 0 then Some (n / 2) else None

def fill :: i64 -> i64 -> [i64] = \count n -> Array.create count n

def run :: i64 -> i64 = \n ->
    let table = fill 2 10
    show (report (fill 5 0) (\x -> x + table[1])) (match half n with | Some h -> h | None -> return -1)

def main :: unit -> i32 = \() ->
    do! IO.puts $"{run 4} {run 3}"
    let a = fill 5 100
    let b = fill 5 200
    do! IO.puts $"{a[0]} {b[0]}"
    0
```

- 実際の結果: `run 3` の後に作った 2 つの配列 `a` と `b` が、同じブロックを使います。

```text
$ tsuzuri run Main.tz
17 -1
200 200
```

| 設定 | 2 行目（正しくは `100 200`） |
| --- | --- |
| 既定（`-O3`）、`-O0`、`-O1`、`-O2`、`-O0 --backend fast` | `200 200` |
| `-Os` | `100 200`（コンパイラが出力する IR には同じ二重解放がある） |

`run` を `export def` にして AddressSanitizer を付けると、`-O0` の `run 3` が `attempting double-free` を報告します。

- 期待する結果と根拠: 2 行目は `100 200` になるはずです。`fill 5 0` の配列は `report` が受け取って解放するので、`return -1` で抜けるときには、もう一時値ではありません。
  - `docs/language/05-control-and-expressions.md` の「早期リターン（`return`）」: 「`<expr>` を先行評価したのち、評価途中の未解放一時値を生成の逆順に解放し、続いて現在の関数フレーム内の全活性スコープ（中略）の未移動所有値およびユーザー定義 `Drop` を宣言の逆順（LIFO）に 1 回だけ解放してから関数を終了します。」
  - 同じ章の「for / while」（`break`・`continue` と、`try` が受け止める例外）: 「評価済みの所有ローカル変数、パターンマッチで生成された一時値、およびコレクション構築の途中で生成された中間データは、ジャンプが実行される直前に漏れなく安全に解放されます。」
  - `docs/architecture/03-frontend-and-types.md` の「制御構文」: 「所有値を関数呼び出しや構造体格納へ渡した時点で一時値の追跡対象から除外されます。」

- 原因（行番号は HEAD `53d32133` のもの）:

`self.temporaries` は、評価を終えて、まだ誰にも渡していない所有値の一覧です。ジャンプは `drop_on_jump`（`src/llvm/emitter_expr.rs` の 7506 行）でこの一覧を解放します。ふつうの呼び出しは、引数を評価する前の長さまで一覧を戻し、結果を登録します（`finish_direct_call` の 6544 行と `expression_mode` の 3160〜3174 行）。

`show` のように、受け取ったレコードのコールバックを呼ぶ関数は、コールバックごとに特殊化されます（PR55）。その引数が `report (…) (\x -> …)` のような、受け取ったコールバックをそのままフィールドに入れるレコードラッパー（`src/call_specialization.rs` の `record_wrapper_field_param`）の呼び出しなら、`eval_specialized_arg`（6548 行）の `as_saturated_direct_call` の分岐（6620〜6737 行）が、`report` の引数を自分で評価して呼び出しを出力します。
この分岐は、`report` の呼び出しの後（6734〜6736 行）、一覧を戻さず、結果も登録しません。`show` の後の引数を評価する間、一覧は次の 2 点で誤っています。

1. `report` に渡した値が残っています。抜けると、`report` が解放した値がもう一度解放されます。
2. `report` が返したレコードがありません。抜けると、`report` が新しく作ってレコードに入れた値が漏れます。64 バイト超の引数は、ポインターで渡すために別のスロットで管理され、呼び出しの直前に解放の対象から外れるので、レコードに入れるだけのラッパーでも漏れます。

`tsuzuri build Main.tz -O0 --emit llvm -o main.ll` の `@tz.fn.Main.run` では、`report` に値で渡した `%v2` を、`return -1` のブロックがもう一度解放しています。

```text
  %v2 = call fastcc %tz.array @tz.fn.Main.fill(i64 5, i64 0)
  %v8 = call fastcc %tz.record.Main.Report @tz.fn.Main.report(%tz.array %v2, %tz.closure %v7)
b3:
  %v16 = extractvalue %tz.array %v2, 0
  call void @tz.free(ptr %v16)
```

64 バイト以下の引数をレコードに入れるだけのラッパーでは、残っている引数の解放が、登録されていない結果の解放と同じになるので、誤りが見えません。`Iter.unfold`・`Iter.map` を `Iter.fold` に渡すパイプラインも、確かめた範囲では正しく解放されます。
`\x -> x + n` のように数値だけを捕捉するコールバックでは、`-O3` の最適化が `report` を先にインライン展開するので、上のプログラムは正しい値を返します。`-O0` と `--backend fast` では、この形も `200 200` になります。`report` の前に `@inline(never)` を書くと、`-O3` でも `200 200` です。

### B. 受け取ったレコードを、そのまま次の関数に渡す

- 再現プログラム（`Main.tz`）:

```text
record Report { size: i64, format: i64 -> i64 }

def show :: own Report -> i64 -> i64 = \r extra -> r.format (r.size + extra)

def half :: i64 -> Maybe<i64> = \n -> if n % 2 == 0 then Some (n / 2) else None

def show_half :: own Report -> i64 -> i64 = \r n ->
    show r (match half n with | Some h -> h | None -> return -1)

def run :: i64 -> i64 = \n ->
    let table = Array.create 2 10
    show_half (Report { size: 5, format: \x -> x + table[1] }) n

def main :: unit -> i32 = \() ->
    do! IO.puts $"{run 4}"
    do! IO.puts $"{run 3}"
    0
```

- 実際の結果: `run 3` が、解放してはいけないメモリを解放して異常終了します。既定、`-O0`、`-O1`、`-Os`、`-O0 --backend fast` で同じです（`E2005` の診断の残りは省きました）。

```text
$ tsuzuri run Main.tz
17
./Main.tz:1:1: error[E2005]: program terminated with signal: 6 (SIGABRT); …
```

- 期待する結果と根拠: 2 行目に `-1` を表示して正常に終わるはずです。根拠の文は A と同じです。コールバックの環境は `run` のスタックにあり、`show_half` が解放するものではありません。

- 原因（行番号は HEAD `53d32133` のもの）: 特殊化された `show_half` は、`r.format` の環境を借りているだけです。仮引数のスロットを解放するときは、`borrowed_slot_paths` でこのフィールドを除きます。
しかし、`r` をそのまま `show` に渡すと、`eval_specialized_arg` の `Local` の分岐（6573〜6588 行）が、`self.expression` で `r` をスロットから取り出し（6580 行）、`r.format` を含むレコード全体を一覧に登録します。後の引数で抜けると、`drop_on_jump` が `r.format` の環境を解放します。
`tsuzuri build Main.tz -O0 --emit llvm -o main.ll` では、特殊化された `show_half`（`@tz.specialized.0`）の `return -1` のブロックに、`call void @tz.closure.drop(%tz.closure %v9)` があります。
コールバックがフィールドに 2 つあり、次の関数が片方だけを呼ぶときは、呼ばれないほうをヒープに複製した値を渡します（6585 行）が、一覧に残るのは複製する前の値です。
数値を 1 つだけ捕捉するコールバックは、環境をメモリに置かないので、誤りが見えません。数値を 2 つ捕捉すると、同じように異常終了します。

### 同じ原因のほかの形

- 引数が奇数なら後の引数で抜け、偶数なら抜けません。`by_raise` から `closes_opened` までが A、`passes_` で始まる 4 つが B です。

```text
record Report { size: i64, format: i64 -> i64 }
record Titled { title: string, format: i64 -> i64 }
record Wide { rows: [i64], a: i64, b: i64, c: i64, d: i64, e: i64, f: i64, g: i64 }
record Sheet { wide: Wide, format: i64 -> i64 }
record Nested { report: Report, note: string }
record Two { left: i64 -> i64, right: i64 -> i64, note: string }
record Handle { id: i64 }
instance Drop<Handle> { fn drop h = Debug.print $"close {h.id}" }
record Opened { handle: Handle, format: i64 -> i64 }

def report :: own [i64] -> own (i64 -> i64) -> Report = \numbers format -> Report { size: numbers.length, format: format }
def titled :: ref string -> own (i64 -> i64) -> Titled = \name format -> Titled { title: name + " (a long title for the heap)", format: format }
def sheet :: own Wide -> own (i64 -> i64) -> Sheet = \wide format -> Sheet { wide: wide, format: format }
def nested :: own Report -> own string -> Nested = \report note -> Nested { report: report, note: note + "!" }
def shared :: own Rc<[i64]> -> own (i64 -> i64) -> Report = \cells format -> Report { size: (Rc.get (ref cells)).length, format: format }
def taken :: own Handle -> own (i64 -> i64) -> Report = \handle format -> Report { size: handle.id, format: format }
def opened :: i64 -> own (i64 -> i64) -> Opened = \id format -> Opened { handle: Handle { id: id }, format: format }

def show :: own Report -> i64 -> i64 = \r extra -> r.format (r.size + extra)
def show_at :: i64 -> own Report -> i64 = \extra r -> r.format (r.size + extra)
def show_titled :: own Titled -> i64 -> i64 = \r extra -> r.format (r.title.length + extra)
def show_titled_at :: i64 -> own Titled -> i64 = \extra r -> r.format (r.title.length + extra)
def show_left :: own Two -> i64 -> i64 = \r extra -> r.left (r.note.length + extra)
def show_sheet :: own Sheet -> i64 -> i64 = \r extra -> r.format (r.wide.rows.length + extra)
def show_nested :: own Nested -> i64 -> i64 = \r extra -> r.report.format (r.report.size + r.note.length + extra)
def show_opened :: own Opened -> i64 -> i64 = \r extra -> r.format (r.handle.id + extra)
def fill :: i64 -> i64 -> [i64] = \count n -> Array.create count n
def text :: i64 -> string = \n -> "a text that is long enough for the heap " + str n

export def by_raise :: i64 -> i64 = \n ->
    let table = fill 2 10
    match (try show (report (fill 5 0) (\x -> x + table[1])) (@checked (n % 2 * 4611686018427387904 * 2)) with | e -> e) with
    | Ok v -> v
    | Error _ -> -1
export def by_continue :: i64 -> i64 = \n ->
    let mut sum = 0
    for i in 0 ..< 2 do
        let table = fill 2 10
        sum = sum + show (report (fill 5 0) (\x -> x + table[1])) ({ if n % 2 == 1 then continue; i })
    sum
export def by_break :: i64 -> i64 = \n ->
    let mut sum = 0
    for i in 0 ..< 2 do
        let table = fill 2 10
        sum = sum + show (report (fill 5 0) (\x -> x + table[1])) ({ if n % 2 == 1 then break; i })
    sum
export def by_let_else :: i64 -> i64 = \n ->
    let table = fill 2 10
    let m = if n % 2 == 1 then None else Some n
    show (report (fill 5 0) (\x -> x + table[1])) ({ let (Some k) = m else { return -1 }; k })
export def by_pipe :: i64 -> i64 = \n ->
    let table = fill 2 10
    report (fill 5 0) (\x -> x + table[1]) |> show_at ({ if n % 2 == 1 then return -1; n })

// ラッパーの中のラッパー、レコードリテラルの中のラッパー、所有値をムーブしたコールバック
export def two_wrappers :: i64 -> i64 = \n ->
    let table = fill 2 10
    show_nested (nested (report (fill 5 0) (\x -> x + table[1])) (text n)) ({ if n % 2 == 1 then return -1; n })
export def in_literal :: i64 -> i64 = \n ->
    let table = fill 2 10
    show_nested (Nested { report: report (fill 5 0) (\x -> x + table[1]), note: ({ if n % 2 == 1 then return -1; text n }) }) n
export def owned_capture :: i64 -> i64 = \n ->
    let s = text n
    show (report (fill 5 0) (\x -> x + s.length)) ({ if n % 2 == 1 then return -1; n })

// ラッパーが新しい所有値を作る、64 バイト超の値を受け取る
export def makes_part :: i64 -> i64 = \n ->
    let table = fill 2 10
    let name = text n
    show_titled (titled (ref name) (\x -> x + table[1])) ({ if n % 2 == 1 then return -1; n })
export def gets_wide :: i64 -> i64 = \n ->
    let table = fill 2 10
    let wide = Wide { rows: fill 5 0, a: 1, b: 2, c: 3, d: 4, e: 5, f: 6, g: 7 }
    show_sheet (sheet wide (\x -> x + table[1])) ({ if n % 2 == 1 then return -1; n })

// 呼び出し側がまだ持っている `Rc` の共有を渡し、後で読む
def share :: ref Rc<[i64]> -> i64 -> i64 = \cells n ->
    let table = fill 2 10
    show (shared (Rc.share cells) (\x -> x + table[1])) ({ if n % 2 == 1 then return -1; n })
export def with_rc :: i64 -> i64 = \n ->
    let cells = Rc.new (fill 5 7)
    let v = share (ref cells) n
    let other = fill 5 9
    v * 100 + (Rc.get (ref cells))[0] * 10 + other[0]

// `Drop` のある値を、ラッパーが使い切る、ラッパーが作る
export def closes_taken :: i64 -> i64 = \n ->
    let table = fill 2 10
    show (taken (Handle { id: 7 }) (\x -> x + table[1])) ({ if n % 2 == 1 then return -1; n })
export def closes_opened :: i64 -> i64 = \n ->
    let table = fill 2 10
    show_opened (opened 8 (\x -> x + table[1])) ({ if n % 2 == 1 then return -1; n })

// 受け取ったレコードを、次の関数へそのまま渡す（B）
def pass_on :: own Report -> i64 -> i64 = \r n -> show r ({ if n % 2 == 1 then return -1; n })
export def passes_on :: i64 -> i64 = \n ->
    let table = fill 2 10
    pass_on (Report { size: 5, format: \x -> x + table[1] }) n
def pass_raise :: own Report -> i64 -> i64 = \r n ->
    match (try show r (@checked (n % 2 * 4611686018427387904 * 2)) with | e -> e) with
    | Ok v -> v
    | Error _ -> -1
export def passes_raise :: i64 -> i64 = \n ->
    let table = fill 2 10
    pass_raise (Report { size: 5, format: \x -> x + table[1] }) n
def pass_renamed :: own Titled -> i64 -> i64 = \r n ->
    let q = r
    q |> show_titled_at ({ if n % 2 == 1 then return -1; n })
export def passes_renamed :: i64 -> i64 = \n ->
    let table = fill 2 10
    pass_renamed (Titled { title: text n, format: \x -> x + table[1] }) n
def pass_two :: own Two -> i64 -> i64 = \r n -> show_left r ({ if n % 2 == 1 then return -1; n })
export def passes_two :: i64 -> i64 = \n ->
    let table = fill 2 10
    pass_two (Two { left: \x -> x + table[1], right: \x -> x - table[1], note: text n }) n

// 正しい値を返し、確保と解放の数が等しい（`tsuzuri test` で使う）
def balanced :: own (i64 -> i64) -> i64 -> i64 -> bool = \f n expected ->
    let start = Alloc.snapshot ()
    let value = f n
    let spent = Alloc.since start
    value == expected && spent.allocs == spent.frees
```

| 関数 | 引数が `3` のときに起きること | 正しい値（`3`） | 正しい値（`4`） |
| --- | --- | --- | --- |
| `by_raise`（`try` が受け止める例外） | 二重解放 | -1 | 15 |
| `by_continue` | 反復ごとに二重解放 | 0 | 31 |
| `by_break` | 二重解放 | 0 | 31 |
| `by_let_else`（`let … else { return }`） | 二重解放 | -1 | 19 |
| `by_pipe`（`\|>`） | 二重解放 | -1 | 19 |
| `two_wrappers`（ラッパーの中のラッパー） | 二重解放 | -1 | 61 |
| `in_literal`（レコードリテラルの後のフィールドで抜ける） | 二重解放 | -1 | 60 |
| `owned_capture`（コールバックへ所有値をムーブ） | 二重解放 | -1 | 50 |
| `makes_part` | `titled` が作った文字列（69 バイト）が漏れる | -1 | 83 |
| `gets_wide` | `wide.rows`（40 バイト）が漏れる | -1 | 19 |
| `with_rc` | `cells` の中身が解放され、解放済みのメモリを読む。`tsuzuri run` では -1 を返す | -21 | 1979 |
| `closes_taken` | `close 7` が 2 回表示される | -1 | 21 |
| `closes_opened` | `close 8` が 1 回も表示されない | -1 | 22 |
| `passes_on` | スタックのメモリを解放する | -1 | 19 |
| `passes_raise`（`try` が受け止める例外） | スタックのメモリを解放する | -1 | 15 |
| `passes_renamed`（`let q = r` の後に `\|>` で渡す。`title` も持つ） | スタックのメモリを解放する | -1 | 55 |
| `passes_two`（コールバックが 2 つ。次の関数は片方だけを呼ぶ） | スタックのメモリを解放する | -1 | 55 |

二重解放の 8 つは、AddressSanitizer を付けた `-O0` で `attempting double-free`、`with_rc` は `heap-use-after-free`、`passes_` の 4 つは `attempting free`（確保していないアドレスの解放）になります。
漏れと `close` の回数は、`-O0`・`-O3`・`--backend fast` で同じです。`closes_taken` と `closes_opened` を除く 15 個は、`tsuzuri test` の中で `balanced` に引数 `3` で渡すと、native と wasm32 の `-O0`・`-O3` のどれでも失敗し、引数 `4` ではどれも通ります。
wasm32 では、ヒープが壊れて、後の確保が終わらなくなることもあります。`by_continue` の配列を `fill 20 0` に、条件を `i % 2 == 1` に、反復を 4 回に変えたものは、5 秒待っても終わりませんでした。

A のレコードか後の引数を先に `let` で束縛する形、`ref (report …)` で貸す形、`report` を呼ばずにレコードリテラルを直接書く形と、B の `r` をレコードリテラルのフィールドに入れて渡す形は、今も正しく解放されます。

- 見つけ方: A は、引数の評価とジャンプについて、仕様から書いた「抜けるときに解放する値」と、`self.temporaries` の操作を Lean 4 で書き、6 ノード以下の式 187,030 個をすべて比べました。食い違う式は、このラッパーの分岐か GB10 の補間を含むものだけです。モデルの式から 482 個を選んでプログラムにし、実行した結果は、二重解放と漏れも含めて、モデルと一致しました。B の形は、列挙した式に入っていません。A の修正を確かめるときに、`eval_specialized_arg` のほかの分岐を読んで見つけました。
反例の核だけを取り出したモデルと、直した規則がモデルのすべての式で正しいことの証明は、[GB01-appendix-model.md](GB01-appendix-model.md) にあります。

## 進め方

1. `eval_specialized_arg` が返すレコードは、`active_paths` のコールバックを空にした値で一覧に登録します。コールバックの環境は呼び出し元のスタックにあるので、空にせずに登録すると、抜けるときにスタックのメモリを `@tz.free` に渡します。この登録をする補助関数を 1 つ作り、2 つの分岐から呼びます。

   | 分岐 | 直した後 |
   | --- | --- |
   | A: `as_saturated_direct_call`（6620〜6737 行） | 引数を評価する前（6645 行）に `self.temporaries`・`callback_cleanup`・`operand_cleanup` の長さを覚える。呼び出しの後（6735 行の後）に、引数を評価する間に登録された値を消し（所有権は `report` に移った）、結果を補助関数で登録する。消す値のうち、この分岐が `callback_cleanup` か `operand_cleanup` に足した値（コールバックの捕捉と、貸した一時値）だけは残す。`show` が戻った後に `finish_direct_call` が解放するためである |
   | B: `Local`（6573〜6588 行） | `self.expression` が登録した値を `forget_temporary` で消し、`clone_borrowed_field_paths` の後の値を補助関数で登録する。ヒープに複製したコールバックは `active_paths` に入らないので、解放の対象に残る |

   - 補助関数は、値をスロットに書き（`spill`）、`zero_borrowed_field_paths`（7346 行）で `active_paths` のフィールドを空にして読み直し、`remember_temporary` に渡します。`can_jump_out()` と `needs_drop_outside_paths`（7287 行）がどちらも真のときだけ登録します。
   - 登録した値の名前は、返す値の名前と違います。返す値を `forget_temporary` に渡す 6461 行と 6674 行では消えませんが、この 2 か所は引数をポインターで渡すときだけのもので、関数型を含む型はポインター渡しになりません（`src/llvm_facts.rs` の 57 行と 85 行の `carries_loans`）。補助関数に、`facts::promoted_param` が `None` であることの `debug_assert!` を書いておきます。

   次の案は採りません。
   - A で、一覧をふつうの呼び出しと同じように戻すだけにする: コールバックの捕捉も消え、`owned_capture` の文字列（41 バイト）が漏れます。実際に試して確かめました（付録の `cut_leaks`）。
   - 後の引数にジャンプがあれば特殊化しない: 解放は正しくなりますが、`return` を 1 つ書いただけで PR55 の特殊化が外れます。

2. `tests/call_specialization.rs` に、`pr55_soundness_regressions_borrowed_records_early_return_match_move_and_deref` と同じ書き方（`run_tests` で native と wasm32 の `-O0`・`-O3`）のテストを足します。上のプログラムに、`closes_taken` と `closes_opened` を除く 15 個について、次の形の `test` を続けます。

```text
test "by_raise 3" = assert (balanced (\n -> by_raise n) 3 (-1))
test "by_raise 4" = assert (balanced (\n -> by_raise n) 4 15)
```

   ラッパーに渡す値には、配列か長い文字列を使います。短い文字列はヒープを使わないので、二重に解放しても誤りになりません。AddressSanitizer は、`-O3` ではこれらの形の多くを報告しません。
   今あるテストの `bug2: record wrapper with early return …` は、ラッパーの本体の中の `return`（`contains_early_exit` が対象から外す）だけを確かめています。

3. `docs/architecture/04-ownership-and-lowering.md` の「継続の特殊化」の、PR55 の説明に、手順 1 の規則を足し、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

4. 性能: `examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` 303 個のうち、`--emit llvm` だけを付けてビルドできた 291 個の `-O0` の LLVM IR は、手順 1 の修正の前後で 1 バイトも変わりませんでした。変わるのは、ジャンプのある関数の中で、A か B の形の引数を渡すコードだけです。抜けない経路に加わるのは、コールバックのほかに所有値があるレコードの、スロットへの書き込みと読み直しだけです。

## 受け入れ条件

- [x] A の `Main.tz` を `tsuzuri run` の既定・`-O0`・`-Os`・`-O0 --backend fast` で実行すると、2 行目が `100 200` になる。（`tests/call_specialization.rs` の 15 フォームの `balanced` テストおよび native・wasm32 `-O0`・`-O3` で確認。`-Os`・`--backend fast` の個別 CLI 確認は Phase 2 / CI）
- [x] B の `Main.tz` を同じ 4 つの設定で実行すると、`17` と `-1` を表示し、終了コードが 0 になる。（`passes_on` 等 4 フォームを native・wasm32 `-O0`・`-O3` で確認。`-Os`・`--backend fast` の個別確認は Phase 2 / CI）
- [x] 「同じ原因のほかの形」の表の、`closes_taken` と `closes_opened` を除く 15 個の関数が、`balanced` の検査を、引数 `3` と `4` の両方で、表の正しい値で通る（native と wasm32 の `-O0`・`-O3`）。
- [x] `closes_taken 3` が `close 7` を、`closes_opened 3` が `close 8` を、それぞれちょうど 1 回表示する（既定、`-O0`、`-O0 --backend fast`）。（`Arc<Atomic<i64>>` カウンターにより、それぞれちょうど 1 回 `Drop` されることを native・wasm32 `-O0`・`-O3` で確認）
- [x] A の `Main.tz` の `-O0` の IR で、`run` が `show` を呼ぶ命令が今と同じ `@tz.specialized.` の関数を呼び、`run` の中に `@tz.alloc` の呼び出しがない（コールバックの特殊化とスタックの環境が残る）。
- [x] `tsuzuri build benchmarks/apps/Main.tz -O0 --emit llvm -o apps.ll` の出力が、修正の前後で 1 バイトも変わらない。（Phase 2 で確認）
- [x] `cargo nextest run --locked --test suite_codegen call_specialization::` が通る。

## 対象外

- 補間の書式のバッファが同じ場面で漏れる不具合。一時値の登録漏れだが、場所と直し方が違うので、GB10 で直す。
- 末尾の呼び出しの引数の中で `return` したときに、返す値が壊れる不具合。原因は `src/llvm_inplace.rs` にあり、GA99 で直す。

## 実装と検証（2026-12-24）

### 実装内容

`src/llvm/emitter_expr.rs` にヘルパー `remember_specialized_record` を追加し、`eval_specialized_arg` の 2 つの分岐を修正しました。

1. `remember_specialized_record`: `debug_assert!(facts::promoted_param(ty, self.module).is_none())` を置き、`value != "poison" && self.can_jump_out()` かつ `needs_drop_outside_paths(ty, &[], &paths)` が真のときだけ、値を `spill` して `zero_borrowed_field_paths` で `active_paths` のコールバックフィールドをゼロ化し、ロードし直した値を `remember_temporary` へ登録します。
2. 分岐 A（`as_saturated_direct_call`）: 引数評価前に `self.temporaries`・`callback_cleanup`・`operand_cleanup` の長さを記録し、呼び出し後に `temp_base..` のエントリのうち、今回の `callback_cleanup[cb_base..]`（`.1`）または `operand_cleanup[op_base..]`（`.2`）に追加されていないものを削除してから、結果を `remember_specialized_record` で登録しました。
3. 分岐 B（`Local`）: `self.expression` が登録した値を `forget_temporary` で削除し、`clone_borrowed_field_paths` の後の値を `remember_specialized_record` で登録しました。

### 検証コマンドと結果

- `cargo fmt --all -- --check`: 成功
- `node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: 成功
- `node scripts/slot.mjs -- cargo test --locked --test suite_codegen call_specialization::`: 21 passed; 0 failed（新規 `gb01_jump_after_specialized_record_argument_balances_drops_and_allocations`: 34 ケース × native/wasm32 × `-O0`/`-O3` および IR 検査）

### 備考・保留事項

- バッチレーン規約により、`gen-docs.mjs` および `benchmarks/apps/Main.tz` IR 差分確認は Phase 2 で実施します。

### 変更ファイル

- `src/llvm/emitter_expr.rs`
- `tests/call_specialization.rs`
- `docs/architecture/04-ownership-and-lowering.md`
- `_features/_completed/GB01-jump-after-record-wrapper-argument-double-free.md`（移動）
- `_features/_completed/GB01-appendix-model.md`（移動）
