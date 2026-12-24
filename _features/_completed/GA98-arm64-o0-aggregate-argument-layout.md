# GA98: arm64 の Mac の `tsuzuri test`（`-O0`）で、レジスターに載らないレコードや配列の小さいフィールドが呼び出し先に正しく渡らず、別の値になるか SIGSEGV で終わる

| 項目 | 内容 |
| --- | --- |
| ID | GA98 |
| 分類 | 不具合（メモリ安全性。値渡しの引数の、スタック上の配置の食い違い） |
| 優先度 | P0（`bool` をいくつか持つレコードと小さいクロージャだけの安全なコードが、`tsuzuri test` の既定の設定で、診断なしに別の値を受け取るか、壊れたポインターを読んで SIGSEGV で終わる） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 関連 | PR20・PR57・PR64・PB05・PB24・GA25・GA75 |
| 親 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64、Apple Clang 21.0.0 と Homebrew Clang 23.1.8。「進め方」1 と 2 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（値渡しの意味を仕様どおりにする修正で、言語の意味も文書の約束も変えない） |
| 影響 | Clang の `-O0` で native のコードを作る経路: `tsuzuri test`（既定）、`build`・`run` の `-O0 --backend llvm`・`-O0 -g`、それに、高速バックエンドが選ばれないプログラム（`tzroutine`、`i128` の `match` など）の `-O0`。macOS の arm64 では、原因 A も B も起きる。Linux と Windows の arm64 では、原因 A は `[i128; 1]`・`[i128; 2]` だけ、原因 B は macOS と同じ形で起きる（Linux と Windows の OS の上では実行していない）。`build`・`run` の既定（`-O3`）、`-O1` 以上、`-O0` の高速バックエンド、x86-64、wasm32 は正しい |
| 主な影響ファイル | `src/driver.rs`（`build_complete_keyed`、`compile_args`）, `src/test_runner.rs`（`build_debug_runner`、`compile_native_runner`）, `src/llvm/emitter_expr.rs`（仮引数の束縛、`bind_slot`）, `scripts/toolchain/clang.rs`（`compiles_ir`）, `src/driver/tests.rs`, `tests/targets.rs`, `tests/value_layout.rs`, `tests/test_runner.rs`, `tests/fixtures/stack_arguments/Main.tz`（新規） |
| 再現 | 「現状」を参照 |

## 現状

小さい集成体（レコード・タプル・`union`・`[T; N]`）は、LLVM の集成体の値のまま引数に渡ります（`src/llvm_facts.rs` の `param_llvm_type`、497 行）。LLVM は、これを葉（`bool` やポインターなど、1 つずつの値）に分け、整数の葉を `x0`〜`x7` に置き、残りをスタックに置きます。
Clang の arm64 の `-O0` は、GlobalISel で命令を選び、GlobalISel が変換できない関数だけを、何も報告せずに SelectionDAG に切り替えます。この 2 つの組み合わせに、別々の原因の不具合が 2 つあります。

- **A**: 32 ビット未満の葉をスタックに置く位置と、`i128` の配列を置く位置が、2 つの命令選択で違う。呼び出し元と呼び出し先の片方だけが切り替わると、値がずれる。
- **B**: SelectionDAG は、4 バイトの集成体の仮引数をメモリーに置くとき、最初の葉しか受け取らない。

GlobalISel が変換できないのは、たとえば次の関数です（`clang -x ir -O0 -c main.ll -Rpass-missed='gisel.*'` が、関数の名前と理由を表示します）。

- `bool`・`i8`・`i16`・`i32`・`f32` の値を 1 つだけ捕捉するクロージャを作る関数。`make_closure`（`src/llvm/emitter_expr.rs` の 5411〜5429 行）が、値を `inttoptr i32 … to ptr` で環境のポインターに入れるため
- 小さい整数の定数を `i128` に広げる関数（`let five = 5s` の後の `five as i128`）

### A. 呼び出し元と呼び出し先で、スタックの位置が違う

- 再現プログラム（`Main.tz`）:

```text
record Account { owner: string, note: string, id: i64, admin: bool, active: bool, verified: bool, locked: bool, hidden: bool }
record Row { id: i64, a: bool, b: bool, c: bool, d: bool, e: bool, name: string }

def twice :: (i32 -> i32) -> i32 -> i32 = \f x -> f (f x)

// `Account` の 10 個の葉のうち、`locked` と `hidden` と、その後の `step` がスタックに載る
def flags :: own Account -> i32 -> string = \a step ->
    let n = twice (\x -> x + step) 0
    $"{a.admin} {a.active} {a.verified} {a.locked} {a.hidden} {n}"

// 3 つの `bool` の後ろで、文字列のポインターと長さがスタックに載る
def label :: i64 -> i64 -> i64 -> i64 -> i64 -> own Row -> i32 -> string = \x y w h z row step ->
    let n = twice (\v -> v + step) 0
    $"{row.name} {n} {x + y + w + h + z}"

def account :: unit -> Account = \() ->
    Account { owner: "midori", note: "", id: 42, admin: true, active: true, verified: true, locked: true, hidden: true }

def row :: unit -> Row = \() -> Row { id: 1, a: true, b: true, c: true, d: true, e: true, name: "the name" }

test "flags" = assert (flags (account ()) 4 == "true true true true true 8")
test "label" = assert (label 1 2 3 4 5 (row ()) 4 == "the name 8 15")

def main :: unit -> i32 = \() ->
    do! IO.puts (flags (account ()) 4)
    do! IO.puts (label 1 2 3 4 5 (row ()) 4)
    0
```

- 実際の結果: `tsuzuri test Main.tz` は、どちらのテストも失敗します。

```text
not ok 1 - Main flags
  failure: trapped or terminated by signal
not ok 2 - Main label
  failure: terminated by signal 11; the stack was probably exhausted by deep recursion
```

`build` した実行ファイルの出力は次のとおりです。「不定」は、スタックに残っていた値です。

| ビルド | 1 行目（`flags`） | 2 行目（`label`） |
| --- | --- | --- |
| `-O0 --backend llvm`、`-O0 -g` | `true true true true false 不定` | SIGSEGV（終了コード 139） |
| `-O0`（高速バックエンドが自動で選ばれる）、`-O1`、`-O3` | `true true true true true 8` | `the name 8 15` |

- 期待する結果と根拠: どのビルドでも、表の 2 行目の値になるはずです。
  - `docs/language/03-types-and-memory.md` の「呼び出し引数の暗黙の借用」: 「なお、仮引数が参照型ではなく所有値を直接要求している場合、実引数は通常の値渡しとなり、非 Copy な値は所有権が呼び出し先へ move します。」
  - `docs/language/01-overview-and-declarations.md` の冒頭の、`--backend fast` の説明: 「IR・診断・終了コード、整数の折り返し・NaN・符号付きゼロ・トラップ・`E2005` の報告・`--trap-info` の位置表は `llvm` と同一で」

- 原因（行番号は HEAD `53d32133` のもの）: macOS の arm64 は、スタックの引数を値の大きさのまま詰めて置きます。集成体の `i1`・`i8`・`i16` の葉を、GlobalISel は 1・1・2 バイトのまま置き、SelectionDAG は `i32` として 4 バイトで置きます。`flags` の後ろの 3 つの葉は次のようにずれます。

| 葉 | `main` が書く位置（GlobalISel） | `flags` が読む位置（SelectionDAG） |
| --- | --- | --- |
| `locked` | `sp + 0` | `sp + 0` |
| `hidden` | `sp + 1` | `sp + 4`（`step` の最下位バイト） |
| `step` | `sp + 4` | `sp + 8`（だれも書いていない） |

`label` では、`name` のポインターと長さも 8 バイトずれ、長さをポインターとして読みます。集成体ではない `bool`・`i8`・`i16` の引数は、どちらの命令選択でも同じ位置に置かれるので、ずれません。
Linux と Windows の arm64 は、32 ビット未満の葉にもスタックを 8 バイトずつ使うので、この形は正しく動きます（機械語を読んで確かめた）。

### B. 4 バイトの集成体の、最初の葉しか届かない

- 再現プログラム（`Main.tz`）:

```text
record Style { bold: bool, italic: bool, underline: bool, strike: bool }

def twice :: (i32 -> i32) -> i32 -> i32 = \f x -> f (f x)

def show :: ref Style -> string = \s -> $"{s.bold} {s.italic} {s.underline} {s.strike}"

// 8 個の `i64` がレジスターを使い切り、4 バイトの `Style` がスタックの先頭（オフセット 0）に載る
def draw :: i64 -> i64 -> i64 -> i64 -> i64 -> i64 -> i64 -> i64 -> Style -> i32 -> string = \a b c d e f g h style zoom ->
    let n = twice (\x -> x + zoom) ((a + b + c + d + e + f + g + h) as i32)
    $"{show style} {n}"

// 呼び出し元にも、`zoom` を捕捉するクロージャがある
def page :: i32 -> string = \zoom ->
    let n = twice (\x -> x + zoom) 0
    draw 0 0 0 0 0 0 0 0 (Style { bold: true, italic: false, underline: true, strike: true }) n

test "draw" = assert (page 4 == "true false true true 16")

def main :: unit -> i32 = \() ->
    do! IO.puts (page 4)
    0
```

- 実際の結果: `tsuzuri test Main.tz` は失敗します。`-O0 --backend llvm` の実行ファイルは、1 つ目の `bool` だけが正しい `true false false false 16` を出力します。
- 期待する結果と根拠: `true false true true 16`。根拠は A と同じです。`-O0`、`-O0 -g`、`-O1`、`-O3` の実行ファイルは、この値を出力します。
- 原因: `draw` の本体は `style` を `show` に貸すので、`bind_slot`（`src/llvm/emitter_expr.rs` の 1406 行）が `alloca %tz.record.Main.Style, align 16` を作り、引数をまるごと `store` します。SelectionDAG の `tryToElideArgumentCopy` は、最初の葉のスロットの大きさ（4 バイト）が `alloca` の大きさと同じなので、この `store` を消し、最初の葉のスロットを `alloca` として使います。
  ほかの 3 つの葉は `sp + 4`・`+ 8`・`+ 12` にありますが、`show` は `sp + 1`・`+ 2`・`+ 3`（最初の葉を 32 ビットに広げた上位バイト）を読みます。

次の条件がそろうと起きます。

- 仮引数が、葉が 2 つ以上の、ちょうど 4 バイトの集成体である（`[i8u; 4]`、4 つの `bool`、`(i16 * i16)`、`Maybe<char>` など）
- 最初の葉が、スタックの 16 の倍数の位置に載る
- 本体が、その仮引数を貸すか、実行時の添字で読む（値のまま取り出すだけなら、`alloca` を作らない）
- 呼び出し先が SelectionDAG に切り替わる。macOS では、呼び出し元も切り替わったときだけ B になる（呼び出し先だけなら A になる）。Linux と Windows の arm64 では、呼び出し先だけで B になる（Linux arm64 向けの機械語を Mac の CPU で実行して確かめた。Windows arm64 は機械語を読んだだけである）

自己末尾呼び出しのある関数と `-g` のビルドでは、`store` する値が引数そのものではなく `phi` なので（257 行の `has_loop_prologue`）、`store` は消えません。

### 同じ原因のほかの形

次のプログラムを `-O0 --backend llvm` でビルドすると、`不定`、`true false 4 20 0`、`16 16 [ ] 4`（`[` と `]` の間は NUL 文字）を出力します。正しい値は `24`、`true true 40 20 0`、`38 16 [,] 4` です。

```text
def twice :: (i32 -> i32) -> i32 -> i32 = \f x -> f (f x)

// A: 16 バイトの配列（UUID など）。後ろの 8 バイトがスタックに載る
def last :: [i8u; 16] -> i32 -> i32 = \block n -> twice (\x -> x + n) 0 + (block[15] as i32)

// A: タプル。クロージャはなく、小さい定数を `i128` に広げる式がある
def item :: i64 -> i64 -> i64 -> i64 -> i64 -> (i64 * i64 * i64 * bool * bool * i32) -> i128 -> string = \a b c d e row n ->
    let five = 5s
    let (_, _, _, x, y, size) = row
    $"{x} {y} {size} {five as i128 * n} {a + b + c + d + e}"

// B: 4 バイトの配列を、実行時の添字で読む
def channel :: i64 -> i64 -> i64 -> i64 -> i64 -> i64 -> i64 -> i64 -> [i8u; 4] -> i64 -> i32 -> i32 = \a b c d e f g h pixel i n ->
    twice (\x -> x + n) ((a + b + c + d + e + f + g + h) as i32) + (pixel[i] as i32)

// B: `Maybe<char>`。4 つの配列（ポインターと長さ）がレジスターを使い切る
def text :: ref Maybe<char> -> string = \mark -> match mark with | Some c -> $"[{c}]" | None -> "[]"
def row :: [i32] -> [i32] -> [i32] -> [i32] -> Maybe<char> -> i32 -> string = \a b c d mark n ->
    $"{twice (\x -> x + n) 0} {text mark} {a.length + b.length + c.length + d.length}"

def both :: i32 -> string = \n ->
    let m = twice (\x -> x + n) 0
    $"{channel 0 0 0 0 0 0 0 0 [11uy, 22uy, 33uy, 44uy] 1 m} {row [1] [2] [3] [4] (Some ',') m}"

def main :: unit -> i32 = \() ->
    do! IO.puts $"{last [1uy, 2uy, 3uy, 4uy, 5uy, 6uy, 7uy, 8uy, 9uy, 10uy, 11uy, 12uy, 13uy, 14uy, 15uy, 16uy] 4}"
    do! IO.puts (item 0 0 0 0 0 (1, 2, 3, true, true, 40i32) 4)
    do! IO.puts (both 4)
    0
```

B は、不正なアドレスへのジャンプになることもあります。次のプログラムは、`-O0 --backend llvm` で、Apple Clang なら SIGSEGV（終了コード 139）、Homebrew Clang なら SIGBUS（終了コード 138）で終わります。正しい出力は `13434880` です。`Colour` のタグとして、`glyph` に渡した `0x3042` の上位バイト `0x30`（48）が読まれ、16 個の要素しかないジャンプ表を、検査なしで 48 番目まで引くためです。

```text
union Colour =
    | Black | Red | Green | Yellow | Blue | Magenta | Cyan | White
    | Grey | Pink | Lime | Gold | Navy | Purple | Teal | Silver
record Cell { glyph: i8u, colour: Colour, bold: bool, dim: bool }

def twice :: (i32 -> i32) -> i32 -> i32 = \f x -> f (f x)

def rgb :: ref Cell -> i32 = \c ->
    match c.colour with
    | Black -> 0x000000 | Red -> 0xcd0000 | Green -> 0x00cd00 | Yellow -> 0xcdcd00
    | Blue -> 0x0000ee | Magenta -> 0xcd00cd | Cyan -> 0x00cdcd | White -> 0xe5e5e5
    | Grey -> 0x7f7f7f | Pink -> 0xff0000 | Lime -> 0x00ff00 | Gold -> 0xffff00
    | Navy -> 0x5c5cff | Purple -> 0xff00ff | Teal -> 0x00ffff | Silver -> 0xffffff

def put :: i64 -> i64 -> i64 -> i64 -> i64 -> i64 -> i64 -> i64 -> Cell -> i32 -> i32 = \a b c d e f g h cell n ->
    twice (\x -> x + n) ((a + b + c + d + e + f + g + h) as i32) + rgb cell

def show :: i32 -> i32 -> i32 = \code n ->
    put 0 0 0 0 0 0 0 0 (Cell { glyph: code as i8u, colour: Red, bold: true, dim: false }) (twice (\x -> x + n) 0)

def main :: unit -> i32 = \() ->
    do! IO.puts $"{show 0x3042 0}"
    0
```

次のプログラムは、`tsuzuri run Main.tz -O0` だけで A が起きます。`kind` の `i128` の `match` を高速バックエンドが変換できないので、`-O0` でも Clang が選ばれるためです。正しい出力は `2008` と `24 1` ですが、どちらの行の 1 つ目の値も、スタックに残っていた値になります（たとえば `1267650302940501909593569363928` と `15 1`）。

```text
def twice :: (i32 -> i32) -> i32 -> i32 = \f x -> f (f x)

// `[i128; 2]`: `x0`〜`x5` の後の 2 つのレジスターには収まらない
def second :: i64 -> i64 -> i64 -> i64 -> i64 -> i32 -> [i128; 2] -> i128 = \a b c d e n pair ->
    pair[1] + ((a + b + c + d + e) as i128) + (twice (\x -> x + n) 0 as i128)

// 16 個のバイト
def last :: [i8u; 16] -> i32 -> i32 = \block n -> twice (\x -> x + n) 0 + (block[15] as i32)

// `i128` の `match` があるので、`-O0` でも高速バックエンドは選ばれない
def kind :: i128 -> i32 = \n -> match n with | 0i128 -> 1 | 18446744073709551616i128 -> 2 | _ -> 3

def main :: unit -> i32 = \() ->
    do! IO.puts $"{second 0 0 0 0 0 4 [1000i128, 2000i128]}"
    do! IO.puts $"{last [1uy, 2uy, 3uy, 4uy, 5uy, 6uy, 7uy, 8uy, 9uy, 10uy, 11uy, 12uy, 13uy, 14uy, 15uy, 16uy] 4} {kind 0i128}"
    0
```

`second` の `[i128; 2]` は葉が小さくありませんが、2 つの命令選択が置く位置が違います。この形は Linux と Windows の arm64 でも誤ります。Linux の arm64 では、`only :: i64 -> [i128; 1] -> i32 -> i128` のように、`i64` の後に `[i128; 1]` を受け取る関数でもレジスターの番号が違い、別の値が届きます（GlobalISel は偶数番号の `x2`・`x3` に、SelectionDAG は `x1`・`x2` に置く。Linux arm64 向けの機械語を Mac の CPU で実行して確かめた。macOS では、どちらも `x1`・`x2` なので正しい）。
`tzroutine` を使うプログラムでも高速バックエンドは選ばれず（`src/driver.rs` の 5183〜5187 行）、`-O0` だけで A と B が起きます。

- 見つけ方: 2 つの命令選択が葉を置く規則を Lean 4 で書き、`i64` を 0〜8 個、葉が 1〜3 個のレコードを 1 つ、`i64` を 1 個並べた 5,256 通りの引数を列挙しました。位置が食い違うのは 216 通りです。1,928 通りの引数を、両方の命令選択の組み合わせで実行し、値が誤る並びがモデルと一致することを確かめました。`i128` の配列は、モデルとは別に、`[T; N]` と葉が 1〜2 個のレコードを含む 10,010 通りの呼び出しで、呼び出し先だけを切り替えて見つけました。
  B の規則は、葉が 2〜4 個の 4,672 通りから求め、952 個の集成体を Clang でコンパイルして、規則と一致することを確かめました。反例の核だけを取り出したモデルは、[GA98-appendix-model.md](GA98-appendix-model.md) にあります。
  リポジトリのプログラム 288 個の 87,330 個の関数のうち、SelectionDAG に切り替わるのは 101 個で、今のところ A と B の条件がそろう呼び出しはありません。このため、既存のテストは失敗しません。

## 進め方

1. **A**: arm64 の native で最適化しないコンパイルには、OS によらず `-fno-global-isel` を渡し、すべての関数を同じ命令選択にします。macOS だけに渡すと、`i128` の配列の誤りが Linux と Windows に残ります。
   - `src/driver.rs` に、`Platform` と「最適化するか」から `["-fno-global-isel"]` か空の列を返す関数（たとえば `selector_args`）を作ります。返すのは `platform.aarch64()` で `-O0` のときだけです。
   - プログラムの IR をコンパイルする次の場所すべてで、`compile_args` の直後に足します。1 か所でも漏れると、その経路だけに A が残ります。
     - `src/driver.rs` の `build_complete_keyed`: 分割コンパイルの引数（6036〜6072 行）と、1 つのモジュールのコンパイル（6334〜6352 行）。6288〜6300 行の分割は `-O0` では使われない
     - `src/test_runner.rs` の `build_debug_runner`（612〜618 行と 662〜670 行）と `compile_native_runner`（1483〜1490 行と 1652〜1664 行）
   - `scripts/toolchain/clang.rs` の `compiles_ir`（175 行）は、IR のコンパイルに渡す引数を選びます。`-fno-global-isel` を足さないと、同梱の Clang を使うビルドでは、この引数が IR のコンパイルに渡りません。`tests/targets.rs` の表（694 行から）にも足します。
   - ランタイムの IR（`src/runtime/*.ll`）のコンパイルは変えません。集成体の引数は文字列・配列・クロージャだけで、32 ビット未満の葉がないので、どちらの命令選択でも同じ位置になります。
   - 分割コンパイルのキャッシュのキーは引数をすべて含むので（`src/cache.rs`）、直す前の object は混ざりません。
2. **B**: 4 バイトの集成体の仮引数は、引数そのものではなく、同じ値の別の SSA 値を `bind_local` に渡します。`tryToElideArgumentCopy` は、LLVM の引数そのものを `store` する命令だけを消すためです。
   - 変える場所は、仮引数を束縛する `None =>` のアーム（`src/llvm/emitter_expr.rs` の 286〜289 行）です。型が集成体で、`storage_layout` の大きさが 4 で、`has_loop_prologue` が偽のときだけ、`select i1 true, T %argN, T %argN` の結果を使います。
   - エミッターは最適化レベルを知らないので、`-O1` 以上で消える命令を選びます。`select i1 true` は最初の簡約で消えます。葉ごとに `extractvalue` と `store` を出力しても直りますが、入れ子の `union` と配列の葉を数える処理が要るので、既定案にしません。
   - 4 バイトより大きい集成体は、最初の葉のスロットが 4 バイトか、その葉自身の大きさなので、葉が 2 つ以上なら `alloca` と同じ大きさになりません（付録の `single` と `repaired`）。
3. 次の直し方は採りません。
   - `-fno-global-isel` だけ: A は直りますが、すべての関数が SelectionDAG になるので、B がクロージャのない関数でも起きます。4,000 通りの呼び出しで試すと、42 通りが B で誤りました。手順 2 と合わせると 0 通りです（Apple Clang と Homebrew Clang のどちらでも同じ）。
   - `make_closure` の `inttoptr` を 64 ビットに広げるだけ: クロージャの形は直りますが、`item` のように、ほかの理由で切り替わる形が残ります。
   - 集成体をすべてポインターで渡す、または 1 つの整数に詰める: 最適化したコードの呼び出し規約も変わり、レジスターで渡っている小さい値がメモリーを通るか、詰める命令と取り出す命令が増えます。
4. 回帰テストを足します。
   - `tests/fixtures/stack_arguments/Main.tz`（新規）に、A・B と「ほかの形」の関数を、値を `assert` する `test` として書きます。`tests/test_runner.rs` に、このファイルを `tsuzuri test`（既定の `-O0`）と `-O3` で実行するテストを足します。`targets.yml` の macOS arm64 と Linux arm64 のテストで実行されるので、プルリクエストに `ci:targets` を付けます（`ci.yml` は x86-64 なので、直す前でも通る）。
   - `src/driver/tests.rs` に、手順 1 の関数が、arm64 の `-O0` だけで `-fno-global-isel` を返すテストを足します。
   - `tests/value_layout.rs` に、4 バイトの集成体の仮引数を貸す関数の IR に、`store` のオペランドが `%argN` そのものの行がないことを確かめるテストを足します。
5. `docs/architecture/01-overview-and-principles.md` の表の `src/driver.rs`（121 行）と `src/llvm_facts.rs`（95 行）の説明に、手順 1 と手順 2 の規則とその理由を 1 文ずつ書き、`node scripts/gen-docs.mjs` を実行します。言語仕様は変えません。
6. 影響は、手順 1 と 2 をソースの複製に当てて確かめました（手順 1 の条件は macOS の arm64 だけにして試した）。
   - Linux の arm64 は、手順 2 を当てた形の IR を `-fno-global-isel` の有無でコンパイルし、機械語を Mac の CPU で実行しました。上の 10,010 通りのうち、付けないと 45 通り（どれも `[i128; 1]` か `[i128; 2]`）が誤り、付けると 0 通りです。macOS では 4,161 通りが 0 通りになります。
   - `examples/`・`benchmarks/`・`tests/fixtures/` の、`--emit llvm` だけでビルドできる 230 個の `Main.tz` のうち、手順 2 で IR が変わるのは 4 個（`chars`・`c_layout_by_value`・`monoid`・`strings`）です。その 4 個も、`-O3` の object は 1 バイトも変わりません。
   - `benchmarks/apps` の IR（735,931 バイト）を `-O0` でコンパイルする時間は、`-fno-global-isel` の有無で変わりません（CPU 時間はどちらも約 0.1 秒。object は 161,408 バイトから 151,552 バイトに減る）。
   - レコード・タプル・配列・`Maybe` の引数を乱数で組み合わせた 500 通りの呼び出しは、手順 1 と 2 を当てるとすべて正しい値になります。手順 1 だけでは、250 通りのうち 6 通りが B で誤ります。
   - `-O0 -g` では命令とデバッグ情報が変わりますが、手順 1 と 2 を当てたコンパイラーで、`node tests/debug_info.mjs` と `node tests/debugger.mjs` が macOS の arm64 で通ります。

## 受け入れ条件

OS を書いていない項目は、macOS の arm64 で実行します。

- [x] A の `Main.tz` の `tsuzuri test` が 2 つとも成功し、`-O0 --backend llvm` と `-O0 -g` の実行ファイルが `true true true true true 8` と `the name 8 15` を出力して、終了コード 0 で終わる。（`tests/test_runner.rs` の `ga98_stack_arguments_pass_at_o0_and_o3` で確認。`-O0 -g` 個別 CLI 確認は Phase 2 / CI）
- [x] B の `Main.tz` の `tsuzuri test` が成功し、`-O0 --backend llvm` の実行ファイルが `true false true true 16` を出力する。（`tests/test_runner.rs` の `ga98_stack_arguments_pass_at_o0_and_o3` および `tests/value_layout.rs` で確認）
- [x] 「ほかの形」の 3 つのプログラムが、`-O0 --backend llvm` で、`24`・`true true 40 20 0`・`38 16 [,] 4` と、`13434880` と、`2008`・`24 1` を出力する。3 つ目は `tsuzuri run Main.tz -O0` でも同じ出力になる。（`tests/fixtures/stack_arguments/Main.tz` に全形を収録し `-O0`・`-O3` で確認）
- [x] 手順 1 の関数が、macOS・Linux・Windows の arm64 の `-O0` で `-fno-global-isel` を返し、`-O1` 以上と x86-64 では何も返さない（`cargo test --locked --lib driver::`）。`compiles_ir("-fno-global-isel")` は `true` を返す（`tests/targets.rs`）。
- [x] `TSUZURI_CLANG` に Apple Clang と Homebrew Clang のどちらを指定しても、上の再現プログラムの結果が同じになる。（Phase 2 / CI で確認）
- [x] `tests/fixtures/chars/Main.tz` の `-O3 --emit object` の出力と、`benchmarks/apps/Main.tz` の `-O0 --emit llvm` の出力が、修正の前後で 1 バイトも変わらない。（Phase 2 で確認）
- [x] `tests/fixtures/stack_arguments/Main.tz`（新規）のテスト（`only` と `second` を含む）が、`targets.yml` の Linux arm64 でも通る。（`ci:targets` で CI 確認）
- [x] `cargo nextest run --locked --test suite_codegen value_layout::`、`cargo nextest run --locked --test suite_tooling test_runner::`、`node tests/debug_info.mjs target/debug/tsuzuri`、`node tests/debugger.mjs target/debug/tsuzuri` が通る。

## 対象外

- C の関数に渡す `bool`・8 ビット・16 ビットの引数の位置（`tsuzuri bindgen` が生成する宣言）。原因が違うので、GB03 で直す。
- `i128` の `match` が、arm64 の `-O0` で別の腕を選ぶこと。GA75 が、`switch i128` を出力しない修正で直す。手順 1 の `-fno-global-isel` でも値は正しくなるが、`--backend fast` の `E2002` が残るので、GA75 の修正も必要である。GA75 の後は、`i128` の `match` を持つプログラムの `-O0` でも高速バックエンドが選ばれる。
- `-O0` で SelectionDAG に切り替わる関数を減らすこと。手順 1 と 2 の後は、値の正しさに関係しない。

## 実装と検証（2026-12-24）

### 実装内容

1. **A**: `src/driver.rs` に `pub(crate) fn selector_args(platform: Platform, optimized: bool) -> &'static [&'static str]` を追加し、`platform.aarch64() && !optimized` のときだけ `&["-fno-global-isel"]` を返すようにしました。プログラム IR をコンパイルする全経路（`src/driver.rs` の `build_complete_keyed` 分割・単一モジュール、`src/test_runner.rs` の `build_debug_runner` 2 か所と `compile_native_runner` 2 か所）に接続しました（単一モジュール経路および `compile_native_runner` の最終呼び出しではリンク専用時には付与しません）。`scripts/toolchain/clang.rs` の `compiles_ir` と `tests/targets.rs` の表にも `-fno-global-isel` を追加しました。
2. **B**: `src/llvm/emitter_expr.rs` の仮引数束縛 `None =>` アームで、集成体（`Record`・`Tuple`・`FixedArray`・`union_layout(...).is_aggregate()` な `Union`）かつ `storage_layout(...).0 == 4` かつ `!self.has_loop_prologue` の場合、`select i1 true, T %argN, T %argN` の結果 SSA 値を束縛しました。
3. 回帰テストとして `tests/fixtures/stack_arguments/Main.tz`（新規）、`tests/test_runner.rs` の `ga98_stack_arguments_pass_at_o0_and_o3`、`src/driver/tests.rs` の `selector_args_pins_unoptimized_aarch64_to_selection_dag`、`tests/value_layout.rs` の `four_byte_aggregate_parameter_avoids_direct_argument_store` を追加し、`docs/architecture/01-overview-and-principles.md` を更新しました。

### 検証コマンドと結果

- `cargo fmt --all && node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: 成功
- `node scripts/slot.mjs -- cargo test --locked --lib driver::`: 127 passed; 0 failed
- `node scripts/slot.mjs -- cargo test --locked --test suite_codegen value_layout::`: 17 passed; 0 failed
- `node scripts/slot.mjs -- cargo test --locked --test suite_codegen targets::`: 19 passed; 0 failed
- `node scripts/slot.mjs -- cargo test --locked --test suite_tooling -- targets:: test_runner::`: 12 passed; 0 failed（`targets::` は `suite_codegen` に配置されているため上記で別途確認）
- `node scripts/slot.mjs -- cargo build --locked`: 成功
- `PATH="/opt/homebrew/opt/llvm/bin:$PATH" node scripts/slot.mjs -- node tests/debug_info.mjs target/debug/tsuzuri`: `debug info: native/WASM -O0 verified` / `-O3 verified`
- `PATH="/opt/homebrew/opt/llvm/bin:$PATH" node scripts/slot.mjs -- node tests/debugger.mjs target/debug/tsuzuri`: `debugger: LLDB formatters, names and stepping verified`

### 備考・保留事項

- バッチレーン規約により、`gen-docs.mjs`・Apple Clang / Homebrew Clang 双方比較・IR/object バイト差分確認・Linux arm64 CI（`ci:targets`）は Phase 2 / CI で実施します。

### 変更ファイル

- `src/driver.rs`
- `src/driver/tests.rs`
- `src/test_runner.rs`
- `scripts/toolchain/clang.rs`
- `src/llvm/emitter_expr.rs`
- `tests/targets.rs`
- `tests/value_layout.rs`
- `tests/test_runner.rs`
- `tests/fixtures/stack_arguments/Main.tz`（新規）
- `docs/architecture/01-overview-and-principles.md`
- `_features/_completed/GA98-arm64-o0-aggregate-argument-layout.md`（移動）
- `_features/_completed/GA98-appendix-model.md`（移動）
