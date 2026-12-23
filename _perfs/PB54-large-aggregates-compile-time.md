# PB54: 要素が 1,024 個を超える固定長配列を持つ値を返すか、`Vec.push`・関数値・`dyn` のメソッドに渡すか、代入の右辺の `if` で選ぶか、その型に `Drop` を付けると、最適化ビルドの時間が数秒から 1 分以上になる

| 項目 | 内容 |
| --- | --- |
| ID | PB54 |
| 分類 | 性能（コンパイル時間。大きい値を `memcpy` に書き換える処理の対象の漏れ） |
| 優先度 | P2（2 KB のページや 1,500 バイトのパケットをレコードに入れるだけで起きる。生成したプログラムの値は正しい） |
| 規模 | L |
| 依存 | GC32（「進め方」3 だけ。1 と 2 は先に直せる） |
| 後続 | [PW14](PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | A16・A45・PM28・PB46・TZ02 |
| 親 | [PW14](PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（配列の長さを変えてビルド時間を測って見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64、LLVM 23.1.8。修正は試していない。同じ規則を、コンパイラーが出した LLVM IR の複製に手で当てて、Clang の時間と、できたプログラムの出力だけを確かめた） |
| 承認 | 不要（受理するプログラムも、言語の意味も変わらない） |
| 影響 | `-O1`〜`-O3` の `build`・`run`・`test`。`-O0` は影響を受けない。`-Os`・`-Oz`・`--lto` は確かめていない |
| 主な影響ファイル | `src/llvm_return_slot.rs`（`rewrite_large_aggregates`）, `src/llvm_layout.rs`（`tag_in_padding_layout`、`type_has_padding`。必要なときだけ）, `src/llvm_wide_params.rs`（新規。GC32 で作る）, `src/llvm.rs`, `tests/fixed_arrays.rs`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

時間は、どれも `tsuzuri build --no-cache Main.tz` と、そこから起動される Clang の CPU 時間（`/usr/bin/time -p` の `user` と `sys` の和）です。ほかの処理が動いているマシンで 1 回ずつ測ったので、桁の違いだけを見てください。

### A. 要素が多く、4,096 バイト以下の値

```text
record Block { data: [ubyte; 1536], used: i64 }

def fresh :: own i64 -> Block = \k -> Block { data: FixedArray.init (\i -> (i % 251) as ubyte), used: k }

def main :: unit -> i32 = \() ->
    let block = fresh 7
    do! IO.puts (str ((block.data[100] as i64) * 100 + block.used))
    0
```

どのビルドも、実行すると正しく `10007` を出力します。`i16` の行は、`ubyte` を 2 か所とも `i16` に変えた結果です。

| `data` の型 | `Block` の大きさ | 既定（`-O3`） |
| --- | --- | --- |
| `[ubyte; 1024]` | 1,032 バイト | 0.7 秒 |
| `[ubyte; 1536]` | 1,544 バイト | 5.1 秒（`-O1` は 5.2 秒、`-O0` は 0.4 秒） |
| `[i16; 2044]` | 4,096 バイト | 8.3 秒 |
| `[i16; 2045]` | 4,104 バイト | 0.8 秒 |
| `[ubyte; 4200]` | 4,208 バイト | 0.6 秒 |

### B. 値のまま渡す引数と、値のまま返す結果

要素を受け取る組み込み、関数値と `dyn` のメソッドの呼び出し、借用を持つレコードの引数です。大きさが 4,096 バイトを超えても遅いままです。

```text
record Row { cells: [i64; 2000] }

def row :: own i64 -> Row = \k -> Row { cells: FixedArray.init (\i -> i + k) }

def main :: unit -> i32 = \() ->
    let mut rows: Vec<Row> = Vec.empty()
    for k in 0 ..< 2 do Vec.push (row k) rows
    do! IO.puts (str rows[1].cells[3])
    0
```

このプログラムは `4` を出力します。ビルドは 6.4 秒かかります。`[i64; 1000]` なら 1.1 秒、`-O0` なら 0.4 秒です。
関数値の呼び出しも同じです。次のプログラムは `234` を出力します。ビルドは、`[ubyte; 5000]` で 41.8 秒、`[ubyte; 1500]` で 10.0 秒、`[ubyte; 1024]` で 2.3 秒かかります。

```text
record Packet { length: i64, bytes: [ubyte; 5000] }

def receive :: own i64 -> Packet = \seed -> Packet { length: 100 + seed, bytes: FixedArray.init (\i -> (i + seed) as ubyte) }

def width :: own Packet -> i64 = \packet -> packet.length + (packet.bytes[3] as i64)
def header :: own Packet -> i64 = \packet -> packet.length + (packet.bytes[1] as i64)

@inline(never)
def apply :: own (Packet -> i64) -> own Packet -> i64 = \read packet -> read packet

@inline(never)
def pick :: own i64 -> (Packet -> i64) = \n -> if n > 5 then header else width

def main :: unit -> i32 = \() ->
    do! IO.puts (str (apply (pick 3) (receive 7) + apply (pick 9) (receive 8)))
    0
```

関数値が大きい値を**返す**ときも同じです。次のプログラムは `10` を出力します。ビルドは、`[ubyte; 2000]` で 15.9 秒、`[ubyte; 1000]` で 2.0 秒、`-O0` で 0.5 秒です。`[ubyte; 5000]` は、IR を翻訳する Clang だけで 74 秒かかります。

```text
record Packet { id: i64, bytes: [ubyte; 2000] }

@inline(never)
def packet :: own i64 -> Packet = \k -> Packet { id: k, bytes: FixedArray.init (\i -> (i + k) as ubyte) }

@inline(never)
def other :: own i64 -> Packet = \k -> Packet { id: k + 1, bytes: FixedArray.init (\i -> (i * k) as ubyte) }

@inline(never)
def pick :: own i64 -> (i64 -> Packet) = \n -> if n > 5 then other else packet

def main :: unit -> i32 = \() ->
    let made = (pick 7) 3
    do! IO.puts (str (made.id + (made.bytes[2] as i64)))
    0
```

| ほかの形 | 大きさ | 既定（`-O3`） |
| --- | --- | --- |
| `dyn` のメソッド `def step :: ref 'a -> own [ubyte; 2000] -> i64` を、`[dyn Step]` の要素で呼ぶ | 2,000 バイト | 15.6 秒（`-O0` は 0.4 秒） |
| 借用を持つレコード `record View { row: Row, source: ref [i64] }` を、`@inline(never)` の `def at :: own View -> i64 -> i64` に渡す。`Row` は `i64` と `[ubyte; 5000]` | 5,024 バイト | 40.2 秒 |

### C. 分岐の合流でできる値

`Drop` のある型です。

```text
record Page { id: i64, cells: [i64; 2048] }
instance Drop<Page> { fn drop page = do! IO.puts $"free {page.id}" }

def page :: i64 -> Page = \id -> Page { id: id, cells: FixedArray.init (\i -> i) }

def main :: unit -> i32 = \() ->
    let all = [page 1, page 2]
    do! IO.puts (str all[1].cells[3])
    0
```

このプログラムは `3`、`free 1`、`free 2` を出力します。ビルドは 3.0 秒かかります。`instance` の行を消すと 0.6 秒、`-O0` なら 0.4 秒です。`[i64; 4096]` にすると 85.3 秒になります。

`if` の値を、既にある変数に代入するときも同じです。次のプログラムは `8` を出力します。ビルドは、`[ubyte; 2000]` で 18.1 秒、`[ubyte; 1000]` で 1.5 秒、`-O0` で 0.4 秒です。`[ubyte; 5000]` は、IR を翻訳する Clang だけで 93 秒かかります。

```text
record Packet { id: i64, bytes: [ubyte; 2000] }

@inline(never)
def packet :: own i64 -> Packet = \k -> Packet { id: k, bytes: FixedArray.init (\i -> (i + k) as ubyte) }

@inline(never)
def choose :: own bool -> own Packet -> Packet = \keep given ->
    let mut result = packet 5
    result = if keep then given else result
    result

def main :: unit -> i32 = \() ->
    let chosen = choose true (packet 3)
    do! IO.puts (str (chosen.id + (chosen.bytes[2] as i64)))
    0
```

### 期待する結果と根拠

どれも、要素が 1,024 個以下のときと同じ程度の時間で終わるはずです。`docs/language/05-control-and-expressions.md` の「固定長配列 `[T; N]`」は、65,536 要素または 64 KiB までの型を受理すると決めています。
長さの上限を 1,024 から上げた A45 の受け入れ条件は「大要素数の固定長配列で IR 膨張やコンパイル時間悪化が起きず、native / WASM 全テストが通過する。」です。仕様には、ビルド時間の約束も制限もありません。

### 原因（行番号は HEAD `53d32133` のもの）

集約型の値を丸ごと `load`・`store` する LLVM IR は、命令選択で要素 1 個ずつの命令に分かれ、その整理（`DAG Combining 1`）の時間が、要素数の増加より速く増えます。A の LLVM IR を `clang -O3 -ftime-report` で翻訳すると、命令選択の 4.13 秒のうち 4.12 秒がこの処理です。
配列の要素が 1,024 個以下なら、その前に LLVM の InstCombine が `store` を要素ごとに分けるので（オプション `instcombine-maxarray-size`。既定値は 1,024）、A の形は遅くなりません。A の IR に `-mllvm -instcombine-maxarray-size=4096` を付けると、Clang の時間は 4.4 秒から 0.3 秒になります。

`src/llvm_return_slot.rs` の `rewrite_large_aggregates`（105 行）は、これを防ぐために、大きい型の `load`・`insertvalue`・`extractvalue`・`store` を、スタックの領域と `llvm.memcpy` に書き換えます。次の 3 つの漏れがあります。

- **A**: 対象を、要素数ではなくバイト数（`LARGE_AGGREGATE_BYTES = 4096`、106 行と 246 行）で選びます。`fresh` には `insertvalue %tz.record.Main.Block zeroinitializer, [1536 x i8] %v6, 0` と `store %tz.record.Main.Block %v8, ptr %tz.sret` が残ります。
- **B**: 書き換えるのは、プログラムの関数の本体だけです（`src/llvm/emitter_expr.rs` の 330 行から呼ぶ）。組み込みの本体と関数値の受け口は `auxiliary_with`（190 行）で出力するので、通りません。
  `@tz.builtin.Vec.push_mut.Main.Row(%tz.record.Main.Row %arg0, ptr %arg1)` は `store %tz.record.Main.Row %arg0` を実行します（`src/llvm_bulk.rs` の 993 行。`Vec.push` のほかの形は 937 行と 1022 行）。
  関数値の受け口（引数も結果も値）は `src/llvm.rs` の `@tz.apply.*`（6878〜6884 行と 7016〜7031 行）、呼ぶ側は `src/llvm/emitter_expr.rs` の `apply_value`（5603 行）です。呼ぶ側の関数は書き換えの対象ですが、引数が値なので、`memcpy` の後で値を丸ごと `load` し直します（`rewrite_large_aggregates` の手順 5）。`dyn` のメソッドの受け口は `@"tz.dyn.slot.*"`（`src/llvm.rs` の 7475 行）です。借用を持つ型は、`src/llvm_facts.rs` の `promoted_param`（119 行）が `None` を返すので、名前で呼ぶ関数でも値で渡ります。
- **C**: 関数の中にその型の `phi` が 1 つでもあると、その関数では型ごと対象から外します（247〜251 行）。`Drop` の呼び出しを出力する `user_drop`（`src/llvm/emitter_expr.rs` の 4551 行）は、生存フラグで分岐した後、`Drop.drop` を呼んだ値と呼ばない値を `phi` でつなぎます（4566 行）。
  そのため、値を破棄する関数では書き換えが止まります。`main` には、`Page` を丸ごと読み書きする `load` が 6 個、`store` が 4 個、`phi` が 2 個残ります。`instance` の行を消すと、どれも 0 個です。
  `if` の値の `phi` は、`src/llvm/emitter_expr.rs` の 3692 行が作ります。`if` が関数の結果か `let` の右辺なら、`[ubyte; 5000]` で `phi` も丸ごとの `load`・`store` もできないので、A を直すだけで足ります【推定】。

配列を入れ子にすると、配列 1 つが 1,024 要素以下でも遅くなります。A の `data` を `[[ubyte; 48]; 80]`（3,840 要素）にすると 8.5 秒、`[[ubyte; 48]; 90]`（4,320 バイト）にすると 0.6 秒です。
1 つのレコードに `[ubyte; 1000]` を 3 つ並べると、A の形は 0.8 秒ですが、関数値が返す形は 17.2 秒です。そのため、配列 1 つの長さではなく、値全体の要素の合計で判定します。
要素が 1,024 個を超えても、LLVM が呼び出しをインライン化して値を消せる形は遅くなりません（A の `[ubyte; 1025]` は 0.6 秒）。

見つけ方: 配列の長さと要素の型を変えて、ビルド時間を測りました。モデルは使っていないので、付録はありません。

## 進め方

1. **A**: 「4,096 バイトを超えるか、スカラーの要素の合計が 1,024 個を超える」型を対象にします。判定は `is_large_aggregate(ty, module)` のような 1 つの関数にし、手順 2 と 3 でも使います。要素の合計は、固定長配列なら長さと要素の型の数の積、レコードとタプルならフィールドの和、ユニオンなら LLVM の型の要素数です。
   1,024 は、`instcombine-maxarray-size` と同じ値です。小さくすると、今は速く翻訳できる値まで書き換わります。
   `instcombine-maxarray-size` を大きくするだけの案は採りません。65,536 にしても、C の `Drop` の IR は 2.8 秒のままで、配列を入れ子にした A（`[[ubyte; 48]; 80]`）は 5 秒を超えます。

   **タグをパディングに置くユニオンを壊さないこと**: `Maybe<Cell>`（`record Cell { used: i64, data: [ubyte; 1537] }`）は、`Cell` の末尾のパディングにタグを置きます（PM28 の `TagInPadding`）。`Cell` の大きさの `memcpy` で中身だけを書き換えると、タグも上書きされます。
   `src/llvm_layout.rs` の 971〜973 行は、`TagInPadding` を 4,096 バイト以下に限ることで、書き換えの対象と重ならないようにしています。手順 1 はこの前提をなくします。
   `ref mut` を通す代入は `store_preserving_padding`（1596 行）がフィールドごとに分けるので、フィールドの `memcpy` だけになり、タグは残ります【推定】。`deref cell = make k` のように呼び出しの結果を代入する形と、`ref mut Cell` を別の関数に渡して代入する形も、結果を一時領域に受けてからフィールドごとに書くことを、今の IR で確かめました。`Cell` を丸ごと書く `store` が、ユニオンの中を指すポインターに対して残っていないことを確かめます。
   残っていれば、971〜973 行・907 行・1033 行の上限も `is_large_aggregate` に変えます（その型のユニオンは、タグの分だけ大きくなる）。971 行のコメントも直します。
2. **C**: `phi` があると型ごと除外する条件（247〜251 行）をやめ、`rewrite_large_aggregates` が大きい型の `phi` も書き換えます。規則は次のとおりです。`user_drop` と `if` のほか、`match`（`src/llvm_control.rs` の 1943 行）などの `phi` にも同じ規則が効きます【推定】。
   - `phi` ごとに、合流用の領域を関数の先頭に 1 つ作ります。合流元の各ブロックの終端命令の直前で、そのブロックから来る値を合流用の領域へ `llvm.memcpy`（`zeroinitializer` なら `llvm.memset`）で写します。
   - 合流先では、`phi` の並びの直後で、合流用の領域から別の領域へ写し、以後はその領域を `phi` の値として使います。合流用の領域をそのまま使うと、ループの次の周の書き込みで、まだ使う値が変わります。
   - 合流元の値は、テキストの後ろで定義されることがあります（ループの後戻りの辺）。先に全部の `phi` に領域を割り当て、値の置き場所が全部決まってから、写す命令を挿入します。
   - 呼び出しの結果のように、置き場所のない大きい値は、定義の直後に 1 回だけ領域へ `store` します。この `store` は手順 3 で消えます。
3. **B**: GC32 の `src/llvm_wide_params.rs`（新規。関数の引数を、値からポインターに変えるパス）を native でも呼びます。対象は `is_large_aggregate` の引数だけです。関数値・`dyn` の受け口・組み込み・借用を持つ型の引数は、どれもこの 1 つのパスで変わります。受ける側の `store T %arg0, ptr %p` と、呼ぶ側の `load` は、同じチケットの規則で `llvm.memcpy` になります。
   同じパスで、`is_large_aggregate` の結果も変えます。定義は `void` を返し、結果を書く場所のポインターを先頭の引数で受け取り、`ret T %v` の代わりにそこへ写します。呼ぶ側は、結果の使い道が直後の `store T %v, ptr %p` だけなら `%p` を、それ以外なら先頭に作った領域を渡します。名前で呼ぶ関数の結果は、既に `sret` のポインターなので変わりません。
   このパスは LLVM の型だけで判定するので、`is_large_aggregate` と同じ結果になる判定を、型の文字列からも計算します。定義・`declare`・直接と間接の呼び出しの全部を同じ規則で変えないと、引数の渡し方が食い違います。`extern` と `export def` の ABI は変えません。
4. 回帰テストを `tests/fixed_arrays.rs` に足します。時間ではなく、`--emit llvm` の IR を調べます。「現状」の 6 つのプログラムと、`dyn` のメソッド、借用を持つレコードで、大きい型の `load`・`store`・`phi`・値の引数・値の結果が 0 個であることと、native と wasm32 の `-O0`・`-O3` の値を確かめます。ループの中で大きい値の `if` を代入し、前の周の値も使うプログラムも入れます。
5. `docs/architecture/03-frontend-and-types.md` の「共用体の再帰ニッチとパディング内タグ配置（PM28）」の近くに、`is_large_aggregate` の規則と `TagInPadding` との関係を書き、`node scripts/gen-docs.mjs` を実行します。

LLVM IR の複製で、丸ごとの `load`・`store` を `llvm.memcpy` に、値の引数と結果をポインターに、`phi` を領域に手で変えると、`clang -O3 -c` の CPU 時間は次のようになりました。変えた IR を `-O0` と `-O3` でリンクして実行すると、6 つとも「現状」に書いた値を出力しました。

| プログラム | 変える前 | 変えた後 |
| --- | --- | --- |
| A | 4.7 秒 | 0.2 秒 |
| B の `Vec.push` | 6.5 秒 | 0.2 秒 |
| B の関数値の引数（`[ubyte; 5000]`） | 測っていない（ビルド全体で 41.8 秒） | 0.2 秒 |
| B の関数値の結果（`[ubyte; 5000]`） | 74 秒 | 0.2 秒 |
| C の `Drop` | 2.7 秒 | 0.2 秒 |
| C の `if`（`[ubyte; 5000]`） | 93 秒 | 0.2 秒 |

## 受け入れ条件

- [ ] 「現状」の 6 つのプログラムの `tsuzuri build --emit llvm` の出力に、`Block`・`Row`・`Page`・`Packet` を丸ごと扱う `load`・`store`・`phi`・`insertvalue` と、値のままの引数と結果がない。`dyn` のメソッドと、借用を持つレコードを渡すプログラムも同じである。
- [ ] 6 つのプログラムの既定のビルドの CPU 時間が、どれも 2 秒以内である（「現状」と同じ程度の負荷の macOS arm64 で 1 回測る。CI の合否にはしない）。
- [ ] 6 つのプログラムが、native の `-O0`・`-O3`・`--backend fast` で、`10007`、`4`、`234`、`10`、`3`・`free 1`・`free 2`、`8` を出力する。
- [ ] 次のプログラムが、`-O0`・`-O3`・`-O0 --backend fast` で今と同じ `7` を出力する（タグが壊れると `none` になるか、トラップする）。

```text
record Cell { used: i64, data: [ubyte; 1537] }

def fill :: ref mut Maybe<Cell> -> i64 -> unit = \slot k ->
    match slot with
    | Some cell -> deref cell = Cell { used: k, data: FixedArray.init (\i -> (i + k) as ubyte) }
    | None -> ()

def main :: unit -> i32 = \() ->
    let mut slot = Maybe.Some (Cell { used: 1, data: FixedArray.init (\i -> i as ubyte) })
    fill slot 7
    let text = match slot with | Some cell -> str cell.used | None -> "none"
    do! IO.puts text
    0
```

- [ ] A の `data` を `[ubyte; 1000]` に、B の `cells` を `[i64; 500]` に変えたプログラムの `--emit llvm` の出力が、修正の前後で変わらない。
- [ ] `cargo nextest run --locked --test suite_stdlib --test suite_types --test suite_ownership --test suite_codegen` と、`node tests/features.mjs target/debug/tsuzuri fixed_arrays unions vec` が通る。

## 対象外

- WebAssembly の、引数が 1,000 個を超えるモジュール（GC32）。
- 固定長配列の要素が 1,024 個以下の値を、関数値で渡すか返すときの時間（`[ubyte; 1000]` で約 2 秒）。
