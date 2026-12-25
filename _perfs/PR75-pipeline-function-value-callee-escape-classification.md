# PR75: `staying_locals_with`（`src/llvm_escape.rs`）がパイプライン `x |> f` の左辺と右辺を呼び出し `f x` と別の位置として分類し、右辺が関数値のときに左辺の文字列をスタックのバッファからヒープへコピーし直し、右辺のクロージャの捕捉環境をヒープに確保し、`@no_alloc` の検査は確保する関数を受理する

| 項目 | 内容 |
| --- | --- |
| ID | PR75 |
| 分類 | 性能改善（コード生成・エスケープ解析による領域選択）。同じ原因の不具合（`@no_alloc` の検査が、確保する関数を受理する）を含む |
| 優先度 | P2（意味が同じ `f x` と `x \|> f` が別の性能経路を選び、`-O3` でも、文字列の経路は user 時間が 14〜16 % 長く、分岐で選んだクロージャの捕捉環境は呼び出しごとに 1 回ヒープに確保されるため。経路 3（`@no_alloc` の検査が、確保する関数を受理する）は起票時に見つけたもので、検証者の優先度の判断には入っていない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW21](PW21-wave21-p2-codegen-tail-calls-wasm-coverage-and-compile-time.md) |
| 関連 | [PM06](_completed/PM06-allocation-elimination.md)（`staying_locals` の規則を定めた）, [PR27](_completed/PR27-higher-order-builtin-direct-call-and-stack-env.md)（`BinaryOp::Pipe` の腕を足した。コミット `78352ff8`）, [PR55](_completed/PR55-generic-pipeline-callback-specialization-and-uncurried-apply.md)（右辺が名前付き関数の飽和呼び出しになるパイプラインを、呼び出しと同じ引数位置で分類した）, [PR65](_completed/PR65-consuming-call-at-last-use-of-closure-values.md)（`borrows_callee`。呼び出しとパイプラインの下降が共有する）, [PR52](_completed/PR52-three-stage-array-pipeline-fusion.md)（「同じ意味の書き方は同じ性能の経路を選ぶ」を呼び出しとパイプラインに適用した）, [A20](../_features/_completed/A20-effect-summary-and-checked-attributes.md)（`@no_alloc`。`alloc` の規則が `staying_locals` を読む）, [PR74](PR74-drop-plan-short-circuit-self-tail.md)（同じ監査で起票した、等価な 2 つの書き方の性能差） |
| 親 | [PW21](PW21-wave21-p2-codegen-tail-calls-wasm-coverage-and-compile-time.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証 `EscapePipe.lean`・`EscapePipe.fst` で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（意味論・公開 API・ABI を変えない。領域の選択を `docs/language.md` 2574〜2575 行の配置の規則と `AGENTS.md` 7〜9 行の「Equivalent builtin and operator forms must not accidentally select different performance paths」に合わせ、`@no_alloc` の判定を `docs/language.md` 4555 行の `alloc` の規則に合わせる。経路 3 の形の `@no_alloc` の関数は、修正後に `E1031` になる） |
| 影響 | (1) immutable な `let` に束縛した `string`・`utf8string` の連結か `str n` を、右辺が名前付き関数の飽和呼び出しにならないパイプライン（右辺が仮引数・ローカル・レコードのフィールドの関数値、`if` 式、飽和しない名前付き関数）の左辺に置く関数。(2) 捕捉環境を持つクロージャ（再現では整数 2 個を捕捉）を immutable な `let` に束縛し、左辺が `string`・`utf8string` 以外のパイプラインの右辺に置く関数。(3) `@no_alloc` を付け、空でない `string`・`utf8string` のリテラルを `let` に束縛して、パイプラインで値渡しする関数。(1) と (2) は、実行した範囲で、2 つの形式が出力する値は同じ |
| 改善する劣位 | `f x` と `x \|> f` が別の領域を選ぶ。(1) 呼び出し形式は連結を `tz.string.concat` でヒープに 1 回作るが、パイプライン形式は 256 bytes のスタックのバッファへ作った後で `tz.string.new` でヒープへコピーする（`-O3` の user 時間が、最小値の比で 14〜16 % 長い）。(2) 呼び出し形式は捕捉環境を `alloca` に置くが、パイプライン形式は `tz.alloc` で確保する（`-O0` で呼び出し 1 回につき 1 回。分岐で選んだクロージャは `-O1`〜`-O3` でも 1 回）。(3) `@no_alloc` の検査が同じ分類を読み、文字列リテラルをヒープへコピーする関数を受理する |
| 手本にする既存実装 | `src/llvm_escape.rs:138-141`（`Call` の腕。callee は読むだけの位置、実引数はエスケープする位置）、`src/llvm_escape.rs:98-115`（PR55。右辺が名前付き関数のパイプラインを、呼び出しと同じ引数位置で分類する）、`src/llvm_drop_plan.rs:952-955` と `:966-971`（解放計画は `Pipe` の右辺と `Call` の callee を同じ `Planner::callee` で扱う）、`src/llvm/emitter_expr.rs:3641-3655`（パイプラインの下降は、呼び出しと同じ `borrows_callee` を使う） |
| 主な影響ファイル | `src/llvm_escape.rs`（`staying_locals_with` の `:130-141` と単体テスト）, `tests/storage.rs`, `tests/closure_representation.rs`, `tests/call_specialization.rs`, `tests/effects_alloc.rs`, `docs/architecture/04-ownership-and-lowering.md` |
| 計測対象 | 下掲のプログラムの `--emit llvm` の IR で、関数ごとの `alloca [256 x i8]`・`alloca [40 x i8]`・`@tz.string.concat_into(`・`@tz.string.new(`・`@tz.alloc(` の件数。`--allocator counting` での `Alloc.since` の確保回数。経路 1 の計測プログラムの `-O3` の user 時間 |
| 再現 | 「現状」を参照 |

## 現状

`staying_locals_with`（`src/llvm_escape.rs:47-152`）は、ブロックの immutable な `let` 束縛のうち、出現がすべて「読むだけの位置」にあるローカルを「関数のフレームに留まる」と判定します（[PM06](_completed/PM06-allocation-elimination.md)・[PR27](_completed/PR27-higher-order-builtin-direct-call-and-stack-env.md)・[PR55](_completed/PR55-generic-pipeline-callback-specialization-and-uncurried-apply.md)）。走査は `(式, inspected)` の組を積み、`inspected` が偽の `TypedExprKind::Local` を「エスケープする」と記録します（`:83-89`）。この判定を読む場所は 2 つあります。

- コード生成: `bind_with_next` は、留まるローカルの初期化式を `heap_initializer = false` で評価します（`src/llvm/emitter_expr.rs:1537-1540`）。このとき `emit_frame_inner`（`src/llvm_frame.rs:293`）は、文字列の連結を 256 bytes のスタックのバッファへ（`:338-354`）、`str n` を 40 bytes のバッファへ（`:302-337`）、クロージャの捕捉環境をフレームへ（`:355-381`）置きます。
- `@no_alloc` の検査: `src/effects.rs:3612-3613` が `staying_locals(&function.body)` を呼び、`:2782` が、留まるローカルの初期化式を「読み取りの位置」として調べます。

パイプライン `left |> right` のうち、右辺が名前付き関数の飽和呼び出しになるものは、`as_saturated_direct_call`（`src/call_specialization.rs:874-921`。パイプラインの腕は `:879-906`）が `Some` を返し、`src/llvm_escape.rs:98-115` が呼び出しと同じ引数位置で分類します。次のパイプラインは、`:116-148` の `match` へ進みます。

- コード生成で、`as_saturated_direct_call` が `None` を返すもの（右辺が仮引数・ローカル・レコードのフィールドの関数値、`if` 式、パイプラインで飽和しない名前付き関数）。
- `@no_alloc` の検査が読む `staying_locals` では、すべてのパイプライン（`context` が `None` なので、`:98-115` を通りません）。

この `match` は、パイプラインを呼び出し `right left` と別の位置として分類します。

```rust
// src/llvm_escape.rs:130-141
TypedExprKind::Binary(_, left, right) if left.ty.is_string() => {
    pending.push((left, true));
    pending.push((right, true));
}
TypedExprKind::Binary(BinaryOp::Pipe, left, right) => {
    pending.push((left, false));
    pending.push((right, false));
}
TypedExprKind::Call(callee, arguments) => {
    pending.push((callee, true));
    pending.extend(arguments.iter().map(|argument| (argument, false)));
}
```

| 式 | 左辺（実引数） | 右辺（callee） | 一致する腕 |
| --- | --- | --- | --- |
| `f x`（`Call`） | エスケープする | 読むだけ | `:138-141` |
| `x \|> f`、`x` の型が `string`・`utf8string` | 読むだけ | 読むだけ | `:130-133`（演算子を調べず、`BinaryOp::Pipe` の腕より前にある。`is_string` は `src/check.rs:764-766`） |
| `x \|> f`、`x` がそれ以外の型 | エスケープする | エスケープする | `:134-137` |

エスケープ解析の結果は領域の選択だけに使われ、ムーブの前のフレーム検査が値をヒープへ写します（`docs/architecture.md` 94 行: 「PM06／PM12 の領域選択だけに使い、正しさは frame の移送・解放で保証」）。経路 1 と経路 2 は費用の差で、実行した範囲では 2 つの形式が出力する値は同じでした。経路 3 は `@no_alloc` の判定の誤りです。

再現の共通事項は次のとおりです。

- コマンドの `tsuzuri` は HEAD `e01404da` の `target/debug/tsuzuri`（`tsuzuri 2026.12.22+stable.1`、macOS arm64）です。各プログラムを `Main.tz` だけを置いたディレクトリに保存し、そのディレクトリで実行しました。
- 再現を確認した検証者は、経路 1 の IR（`-O0`）と `-O3` の時間、経路 2 のラムダを直接束縛する形（`-O0`・`-O3`）、左辺の型による違い、右辺が `if` 式と飽和しない名前付き関数の形を実行しました。仕様を確認した検証者は、経路 1 の IR（`-O0` と `--emit llvm -O3`）と時間、経路 2 の 2 つの形（`-O0`・`-O3`）、`@no_alloc` を付けた 9 個の関数を実行しました。起票時に、再現を確認した検証者のプログラムと、仕様を確認した検証者の分岐で選ぶクロージャと `@no_alloc` のプログラムを再実行しました。IR の件数、確保回数、診断は検証者の結果と同じでした。時間は再現 1b に書きます。
- 「起票時に追加」と書いた項目は起票時に実行したもので、検証者は実行していません。経路 3 は全体が起票時の追加です。「レビュー時に追加」と書いた項目は、起票後のレビューで同じコンパイラを使って実行したものです。
- native Windows では実行していません。`docs/language.md` 2580 行は、native Windows がローカル束縛の初期化で使う追加領域のスタック配置を無効にすると定めています。
- IR の件数は、次のシェル関数で数えました。

```sh
count() {
  ir=$1; shift
  for f in "$@"; do
    body=$(awk "/^define .*@tz.fn.Main.$f\\(/,/^}/" "$ir")
    printf "%-11s lines=%-3s buf256=%s buf40=%s concat=%s concat_into=%s string.new=%s tz.alloc=%s env=%s\n" "$f" \
      "$(echo "$body" | wc -l | tr -d ' ')" \
      "$(echo "$body" | grep -c 'alloca \[256 x i8\]')" \
      "$(echo "$body" | grep -c 'alloca \[40 x i8\]')" \
      "$(echo "$body" | grep -c '@tz.string.concat(')" \
      "$(echo "$body" | grep -c '@tz.string.concat_into(')" \
      "$(echo "$body" | grep -c '@tz.string.new(')" \
      "$(echo "$body" | grep -c '@tz.alloc(')" \
      "$(echo "$body" | grep -c 'alloca { i64, i64 }')"
  done
}
```

期待する動作の根拠は次の記述です。

- `AGENTS.md` 7〜9 行: 「Equivalent builtin and operator forms must not accidentally select different performance paths.」
- `docs/language.md` 4074 行: 「パイプライン演算子 `a |> f` は、まず左辺 `a` を評価した後に右辺 `f` を評価し、関数 `f` に対して単一の引数として `a` を適用します（結果がカリー化の残りの関数値となる場合もあります）。」
- `docs/language.md` 2574〜2575 行: 「エスケープしない連結の結果は、関数の入口に置く 256 bytes の領域（UTF-16 は 128 code unit、UTF-8 は 256 bytes）に収まればそこに置き、超えれば通常のヒープへ確保します。エスケープしないローカルの関数値の捕捉環境も、保守的な大きさが 1 KiB 以下ならスタックに置きます。」
- `docs/language.md` 2593 行は、値を束縛から外へ移す操作として、戻り値、値渡し引数、別の束縛への move、キャプチャ、コレクションの要素への格納を挙げます。ローカルの関数値を呼ぶことは含みません。
- PM06 の 193〜197 行（`staying_locals` の規則）: 留まる位置は「文字列の `Binary(_, a, b)` の `a` または `b`」と「`Call(callee, _)` の `callee`（場所の callee は `apply_value` へ `borrowed = true` で渡り、環境を消費しない）」で、「値渡しの実引数」は留まりません。
- PR52 の 312 行: 「「同じ意味の書き方は同じ性能の経路を選ぶ」（AGENTS.md）。入れ子の呼び出しとパイプライン、`filter` と `where`、`map` と `map_owned` で、融合の有無が変わらないようにする。」
- `docs/language.md` 4551 行: 「コンパイラは関数の**効果の要約**を推論し、属性が禁じる効果がないことを検査します。」
- `docs/language.md` 4555 行（`alloc` の規則）: 「空でない配列・リスト・文字列のリテラルは、読み取りの位置か、その場に留まる不変の束縛の初期化子で、木の大きさが 64 KiB 以下（関数ごとの合計も 64 KiB 以下）なら確保しません。」

仕様を確認した検証者が調べた範囲（`docs/language.md`、`docs/architecture.md`、PM06・PR27・PR55 のチケット）では、右辺が関数値のパイプラインに別の領域を使うと定める記述は見つかりませんでした。PR55 の対象は「右辺が既知の直接関数適用」（同チケット 72 行）です。それ以外の右辺を扱う腕は、PM06 の文字列の演算子の腕と、PR27 の `BinaryOp::Pipe` の腕のままです。

### 経路 1: 左辺が文字列のパイプラインで、値渡しする左辺のローカルを「留まる」と判定する

- `s |> f` の `s` の型が `string` か `utf8string` のとき、`:130-133` の腕が左辺を `inspected = true` で積みます。`s` はエスケープすると記録されず、留まるローカルになります。
- コード生成は `s` の初期化式をスタックのバッファへ作ります（`tz.string.concat_into`。`str n` は `tz.integer.format`）。パイプラインの下降は左辺を値として評価します（`src/llvm/emitter_expr.rs:3641`）。ムーブの前のフレーム検査が、文字列がバッファにあると判定し、`tz.string.new` でヒープへコピーします。連結の形（`pipe_param`）では、呼び出しの後にも 2 回目のフレーム検査と、条件つきの `tz.free` が残ります。`str n` の形（`pipe_strn`）の呼び出しの後には、この 2 つはありません。
- 呼び出し形式 `f s` は、`:138-141` の腕が実引数を `inspected = false` で積むので、`s` はエスケープします。初期化式は `tz.string.concat` でヒープに 1 回だけ作られます。

再現 1a（IR の形）:

```text
@inline(never)
def ident :: own string -> string = \x -> x

// 呼び出し形式（比較の基準）
@inline(never)
def call_param :: (string -> string) -> string -> string -> string = \f a b ->
    let s = a + b
    f s

// パイプライン形式: 右辺が関数値の仮引数
@inline(never)
def pipe_param :: (string -> string) -> string -> string -> string = \f a b ->
    let s = a + b
    s |> f

// 対照: 右辺が仮引数 1 個の名前付き関数
@inline(never)
def pipe_named :: string -> string -> string = \a b ->
    let s = a + b
    s |> ident

// 整数の文字列化（40 bytes のスタックバッファを使う形）
@inline(never)
def call_strn :: (string -> string) -> i64 -> string = \f n ->
    let s = str n
    f s

@inline(never)
def pipe_strn :: (string -> string) -> i64 -> string = \f n ->
    let s = str n
    s |> f

Debug.print [call_param (\x -> x) "xy" "zw", pipe_param (\x -> x) "xy" "zw", pipe_named "xy" "zw", call_strn (\x -> x) 42, pipe_strn (\x -> x) 42]
```

```sh
tsuzuri run Main.tz -O0
tsuzuri build Main.tz --emit llvm -O0 -o "$PWD/out.ll"
count out.ll call_param pipe_param pipe_named call_strn pipe_strn
```

結果:

```text
["xyzw", "xyzw", "xyzw", "42", "42"]
call_param  lines=15  buf256=0 buf40=0 concat=1 concat_into=0 string.new=0 tz.alloc=0 env=0
pipe_param  lines=61  buf256=1 buf40=0 concat=0 concat_into=1 string.new=1 tz.alloc=0 env=0
pipe_named  lines=12  buf256=0 buf40=0 concat=1 concat_into=0 string.new=0 tz.alloc=0 env=0
call_strn   lines=13  buf256=0 buf40=0 concat=0 concat_into=0 string.new=0 tz.alloc=0 env=0
pipe_strn   lines=47  buf256=0 buf40=1 concat=0 concat_into=0 string.new=1 tz.alloc=0 env=0
```

期待する結果は、`pipe_param` の行が `call_param` と、`pipe_strn` の行が `call_strn` と、関数名を除いて同じになることです。`pipe_named` は今も `call_param` と同じ経路（`concat=1`、バッファなし）です。

- `--emit llvm -O3` の IR も同じ件数でした。`--target wasm32` の `-O0` の IR（起票時に追加）は、`pipe_param` が 46 行、`pipe_strn` が 44 行で、`buf256`・`buf40`・`concat_into`・`string.new` の件数は native と同じでした。呼び出し形式は 15 行と 13 行です。
- `TSUZURI_DROP_PLAN=off`・`static`・`audit` を付けた `tsuzuri run Main.tz -O0`（起票時に追加）は、3 つとも同じ出力でした。

右辺と束縛の形を変えた結果は次のとおりです。行数は `-O0` の IR の関数本体の行数です。

| 形 | 呼び出し形式 | パイプライン形式 |
| --- | --- | --- |
| 右辺がローカルの関数値（`let f = if k > 0 then (\x -> x + "?") else (\x -> x)`） | 31 行、`concat=1` | 77 行、`buf256=1 concat_into=1 string.new=1` |
| 右辺がレコードのフィールド（`s \|> h.run`） | 16 行、`concat=1` | 62 行、`buf256=1 concat_into=1 string.new=1` |
| 右辺が `if` 式（`s \|> (if c then f else g)`） | 25 行、`concat=1` | 71 行、`buf256=1 concat_into=1 string.new=1` |
| 右辺が飽和しない名前付き関数（`let g = s \|> two`、`two :: own string -> i64 -> string`） | 60 行、`concat=1` | 70 行、`buf256=1 concat_into=1 string.new=1` |
| `utf8string` の連結で、右辺が仮引数（起票時に追加） | 19 行、バッファなし | 50 行、`alloca [256 x i8]` と `.concat_into(` と `.new(` が 1 件ずつ |
| 対照: 右辺が仮引数 1 個の名前付き関数 | 12 行 | 12 行（メタデータの番号を除いて同じ本体） |
| 対照: `let mut s = a + b` の後に `s = s + "!"`（起票時に追加） | 20 行 | 20 行（件数が同じ） |
| 対照: 束縛しない `(a + b) \|> f`（起票時に追加） | 12 行 | 12 行（件数が同じ） |

再現 1b（`-O3` の時間）。次のファイルを `pipe/Main.tz` に保存します。`call/Main.tz` は、4 行目を `    f s` に替えたものです。

```text
@inline(never)
def glue :: (string -> string) -> string -> string -> string = \f a b ->
    let s = a + b
    s |> f

@inline(never)
def pick :: i64 -> (string -> string) = \k -> if k > 0 then (\x -> x) else (\x -> x + "#")

def main :: unit -> i32 = \() ->
    let f = pick 1
    let head = "pack my box with five dozen "
    let tail = "liquor jugs before the sun sets"
    let mut sum = 0
    let mark = Alloc.snapshot ()
    for i in 0 ..< 20000000 do
        let text = glue f head tail
        sum = sum + text.length + (i % 3)
    let used = Alloc.since mark
    do! IO.puts (str sum + " allocs " + str used.allocs + " bytes " + str used.bytes)
    0
```

```sh
for form in call pipe; do tsuzuri build $form/Main.tz -O3 --allocator counting -o "$PWD/$form/app"; done
./call/app; ./pipe/app
for round in 1 2 3 4 5 6 7 8; do
  for form in call pipe; do
    { /usr/bin/time -p ./$form/app >/dev/null; } 2>&1 | awk -v form=$form '/^user/ {print form, $2}'
  done
done
```

- 2 つの実行ファイルは、どちらも `1199999999 allocs 20000000 bytes 1180000000` を出力します。確保の回数とバイト数は同じで、差はバッファからヒープへのコピーとフレーム検査の時間です。
- 起票時の計測（Apple Silicon の macOS。ほかのジョブと共有するマシン）は、`call` が 0.61〜0.73 秒（中央値 0.635 秒）、`pipe` が 0.71〜0.81 秒（中央値 0.72 秒）でした。2 回目は `call` が 0.64〜0.73 秒、`pipe` が 0.74〜0.89 秒でした。最小値の比は、どちらも +16 % です。
- 再現を確認した検証者の計測は、`call` が 0.55〜0.56 秒、`pipe` が 0.64〜0.65 秒（+16 %）でした。仕様を確認した検証者と監査者は、関数名、文字列の内容、合計に足す `i % 2` が違う同じ形のプログラム（出力は `1230000000 allocs 20000000 bytes 1220000000`）で計測し、+15 % と +14 % でした。
- 期待する結果は、パイプライン形式の `glue` が呼び出し形式と同じ経路（`tz.string.concat` が 1 回で、バッファなし）になり、時間の差がなくなることです。

### 経路 2: 左辺が文字列以外のパイプラインで、右辺のローカルを「エスケープする」と判定する

- `x |> f` の `x` の型が `string`・`utf8string` 以外のとき、`:134-137` の腕が右辺を `inspected = false` で積みます。`f` がローカルのクロージャなら、エスケープすると記録されます。捕捉環境は `tz.alloc` で確保されます。
- 呼び出し形式 `f x` は、`:138-141` の腕が callee を `inspected = true` で積むので、捕捉環境は `alloca` に置かれます。
- 下降は、どちらの形式でも場所にある関数値を同じ規則で読みます。パイプラインの下降（`src/llvm/emitter_expr.rs:3576-3656`）は `:3628` と `:3647` で `borrows_callee`（`:6887-6899`）を呼び、一般の呼び出しの下降（`FunctionEmitter::call`、`:6224`）と比較の呼び出しの下降（`comparison_call`、`:5674`）も同じ関数を呼びます。`borrows_callee` は、捕捉環境がフレームにあり、本体が捕捉を借用で読める関数値を、借用で呼ぶと判定します（`is_lent_or_framed`、`:6932-6947`）。解放計画も、`Pipe` の右辺（`src/llvm_drop_plan.rs:952-955`）と `Call` の callee（`:966-971`）を同じ `Planner::callee`（`:896-902`）で扱います。2 つの形式を区別するのは、エスケープの走査だけです。
- 左辺が文字列のときは、`:130-133` の腕が右辺も `inspected = true` で積むので、右辺のクロージャの捕捉環境はフレームに残ります。

再現 2（確保回数）:

```text
// クロージャをラムダ式で直接束縛する（捕捉は整数 2 個）
@inline(never)
def call_known :: i64 -> i64 -> i64 = \n m ->
    let g = \x -> x * n + m
    g 3 + g 9

@inline(never)
def pipe_known :: i64 -> i64 -> i64 = \n m ->
    let g = \x -> x * n + m
    (3 |> g) + (9 |> g)

// クロージャを分岐で選ぶ
@inline(never)
def call_chosen :: i64 -> i64 -> i64 -> i64 = \k n m ->
    let f = if k % 3 > 0 then (\x -> x * n + m) else (\x -> x + n - m)
    f 5 + f 7

@inline(never)
def pipe_chosen :: i64 -> i64 -> i64 -> i64 = \k n m ->
    let f = if k % 3 > 0 then (\x -> x * n + m) else (\x -> x + n - m)
    (5 |> f) + (7 |> f)

def main :: unit -> i32 = \() ->
    let mut total = 0
    let s0 = Alloc.snapshot ()
    for i in 0 ..< 1000000 do
        total = total + call_known i 2
    let a = Alloc.since s0
    let s1 = Alloc.snapshot ()
    for i in 0 ..< 1000000 do
        total = total + pipe_known i 2
    let b = Alloc.since s1
    let s2 = Alloc.snapshot ()
    for i in 0 ..< 1000000 do
        total = total + call_chosen i i 4
    let c = Alloc.since s2
    let s3 = Alloc.snapshot ()
    for i in 0 ..< 1000000 do
        total = total + pipe_chosen i i 4
    let d = Alloc.since s3
    do! IO.puts ("call_known  allocs " + str a.allocs + " bytes " + str a.bytes)
    do! IO.puts ("pipe_known  allocs " + str b.allocs + " bytes " + str b.bytes)
    do! IO.puts ("call_chosen allocs " + str c.allocs + " bytes " + str c.bytes)
    do! IO.puts ("pipe_chosen allocs " + str d.allocs + " bytes " + str d.bytes)
    do! IO.puts (str total)
    0
```

| コマンド | `call_known` | `pipe_known` | `call_chosen` | `pipe_chosen` |
| --- | --- | --- | --- | --- |
| `tsuzuri run Main.tz -O0 --allocator counting` | 0 回 | 1,000,000 回（16,000,000 bytes） | 0 回 | 1,000,000 回（16,000,000 bytes） |
| `tsuzuri run Main.tz -O0 --backend fast --allocator counting`（起票時に追加） | 0 回 | 1,000,000 回 | 0 回 | 1,000,000 回 |
| `tsuzuri run Main.tz -O3 --allocator counting`（`-O1`・`-O2` も同じ。この 2 つは起票時に追加） | 0 回 | 0 回 | 0 回 | 1,000,000 回（16,000,000 bytes） |

どのコマンドも、最後の行に `20666660666668` を出力します。期待する結果は、4 つの関数がどのコマンドでも 0 回になることです。

- `tsuzuri build Main.tz --emit llvm -O0 --allocator counting -o "$PWD/out.ll"` の後の `count out.ll call_known pipe_known call_chosen pipe_chosen` は、次の結果でした。プログラムが `Alloc` を読むので、`--allocator counting` を付けないと `E1018` になります。

```text
call_known  lines=45  buf256=0 buf40=0 concat=0 concat_into=0 string.new=0 tz.alloc=0 env=1
pipe_known  lines=36  buf256=0 buf40=0 concat=0 concat_into=0 string.new=0 tz.alloc=1 env=0
call_chosen lines=76  buf256=0 buf40=0 concat=0 concat_into=0 string.new=0 tz.alloc=0 env=2
pipe_chosen lines=59  buf256=0 buf40=0 concat=0 concat_into=0 string.new=0 tz.alloc=2 env=0
```

- 呼び出し形式の `call_known` と `call_chosen` の本体にも、`@tz.closure.drop(` が 1 件ずつあります（`pipe_known` は 1 件、`pipe_chosen` は 0 件）。`call_known` では、フレーム検査（`icmp eq ptr %v26, %v4`）で捕捉環境がフレームにないと判定した分岐にあり、この関数では実行されません。`@tz.closure.drop(` がないことは、修正の確認に使えません。
- `pipe_known` の確保が `-O1`〜`-O3` で 0 回になるのは、`tsuzuri run` で実行した場合です。`tsuzuri test`（起票時に追加。「進め方」4 のテスト）では、native と wasm32 の `-O0` と `-O3` のどれでも、パイプライン形式の 3 回の呼び出しが 3 回確保し、呼び出し形式は 0 回でした。
- 4 つの関数だけを残し、末尾を `Debug.print [call_known 2 3, pipe_known 2 3, call_chosen 1 2 3, pipe_chosen 1 2 3]` に替えたプログラムの `--target wasm32` の IR（起票時に追加）は、native と同じ件数でした。
- `TSUZURI_DROP_PLAN=off`・`static`・`audit` を付けた `-O0` の実行（起票時に追加）は、3 つとも同じ出力でした。

確保の差が出ない形は次のとおりです。

- 捕捉が整数 1 個のクロージャ（`let g = \x -> x * n`）は、native では捕捉を環境のスロットに直接入れるので、2 つの形式とも確保は 0 回でした（`-O0`）。`--target wasm32` の `-O0` の IR では、この形でもパイプライン形式の本体に `@tz.alloc(` が 1 件あり、呼び出し形式は 0 件でした（レビュー時に追加）。
- 左辺が `string` で、右辺が整数 2 個を捕捉するローカルのクロージャ（`a |> g`）は、2 つの形式とも本体が 43 行で、`@tz.alloc(` は 0 件でした。整数 2 個を捕捉するクロージャで左辺が `i64` のときは、パイプライン形式が 28 行で `@tz.alloc(` が 1 件、呼び出し形式が 37 行で 0 件でした。
- 右辺が名前付き関数の飽和する部分適用（`a |> apply2 n m`）は、本体が 5 行で、`@tz.alloc(` は 0 件でした。

### 経路 3: `@no_alloc` の検査が経路 1 の分類を読み、確保する関数を受理する（起票時に追加）

- `@no_alloc` の検査は `staying_locals(&function.body)` を使います（`src/effects.rs:3612-3613`）。`context` が `None` なので、右辺が名前付き関数のパイプラインも `src/llvm_escape.rs:130-133` の腕に一致し、文字列の左辺 `s` は留まるローカルになります。
- 検査は、留まるローカルの初期化式を読み取りの位置として調べます（`src/effects.rs:2782` の `stays`）。空でない文字列リテラル（`:2248`）は、`literal`（`:2138-2154`）が読み取りの位置では `alloc` を記録しません。
- コード生成は `staying_locals_in` を使うので、右辺が名前付き関数の `s |> takes` に `as_saturated_direct_call` が `Some` を返し、`s` を値渡しの実引数として扱います。`own string` の仮引数へ渡すとき、リテラルを `tz.string.new` でヒープへコピーします。
- 呼び出し形式 `takes s` は、`:138-141` の腕で `s` がエスケープするので、検査がリテラルを `string-literal-moved` として報告します（`src/effects.rs:3801-3802` のメッセージ）。

再現 3:

```text
@inline(never)
def takes :: own string -> i64 = \s -> s.length

@no_alloc
@inline(never)
def pipe_lit :: i64 -> i64 = \n ->
    let s = "hello, this literal is longer than the inline form"
    (s |> takes) + n

def main :: unit -> i32 = \() ->
    let before = Alloc.snapshot ()
    let r = pipe_lit 3
    let spent = Alloc.since before
    do! IO.puts ("pipe_lit " + str r + " allocs " + str spent.allocs + " bytes " + str spent.bytes)
    0
```

| コマンド | 結果 |
| --- | --- |
| `tsuzuri check Main.tz` | 診断を出さず、終了コード 0 |
| `tsuzuri run Main.tz -O0 --allocator counting`（`-O1`・`-O2`・`-O3`、`-O0 --backend fast` も同じ） | `pipe_lit 53 allocs 1 bytes 50` を出力し、終了コード 0 |

期待する結果は、`tsuzuri check Main.tz` が `pipe_lit` を `E1031` で拒否することです（`docs/language.md` 4551 行と 4555 行。`s` は値渡しされるので、その場に留まる束縛ではありません）。`--emit llvm -O0 --allocator counting` の IR では、`pipe_lit` の本体が `call %tz.string @tz.string.new(ptr @tz.literal.0, i64 4611686018427387954)` の後に `@tz.fn.Main.takes` を呼びます。

形を変えた結果は次のとおりです。

| 変更 | `tsuzuri check Main.tz` | 実行時の確保 |
| --- | --- | --- |
| 8 行目を `takes s + n` に替える（呼び出し形式） | 7 行目 13 桁に `E1031`（`this expression leaves its slot, so it is copied to the heap`）、終了コード 1 | – |
| `takes` の型を `string -> i64`（借用）に替える | 受理 | 0 回（受理が正しい。呼び出し形式も受理で 0 回） |
| リテラルを `"hello"` に替える | 受理 | 0 回（この長さの文字列では、実行時の確保なし。呼び出し形式は `E1031`） |
| リテラルを `u8"…"`、`takes` を `own utf8string -> i64` に替える | 受理 | 1 回（50 bytes） |
| 右辺をコンストラクタに替える（`match s \|> Maybe.Some with`） | 受理 | 1 回（50 bytes）。呼び出し形式 `Maybe.Some s` は `E1031` |
| 束縛を `let s = if n > 0 then "…" else "…"` に替える | 受理 | 1 回（50 bytes） |
| 右辺を捕捉のないローカルのラムダに替える（`let f = \(x: string) -> x.length` を束縛し、`(s \|> f) + n`） | 受理 | 1 回（50 bytes）。呼び出し形式 `f s + n` は `E1031` |
| 対照: 配列リテラル `let xs = [1, …, 12]` を `total :: own [i64] -> i64` へ `xs \|> total` で渡す | 7 行目 14 桁に `E1031`（同じメッセージ） | – |

- `main` を `test` 宣言に替え、`assert (spent.allocs == 0)` を置いたプログラムは、`tsuzuri test Main.tz` が native と wasm32 の `-O0` と `-O3` のどれでも失敗しました。`assert (spent.allocs == 1)` に替えると、4 つとも通りました。
- 右辺が、呼び出し元の選ぶ関数値（仮引数、レコードのフィールド）のパイプラインを持つ `@no_alloc` の関数は、関数値の呼び出しについての別の規則で `E1031` になります。再現 3 の右辺を、関数値の仮引数 `f` とレコードのフィールド `r.run` に替えた関数は、`this expression copies a function value, whose environment may be heap allocated` と `it runs a function value that its caller can choose` で拒否されました（レビュー時に追加）。
- 仕様を確認した検証者が実行した 9 個の関数は、すべて `E1031` でした。捕捉のあるクロージャを束縛する関数が 2 個、`str n` を束縛する関数が 7 個で、文字列リテラルを束縛する関数はありません。
- 受理されたのは、文字列リテラルを束縛し、右辺が名前付き関数、コンストラクタ、捕捉のないローカルのラムダのときです。

### 形式モデルでの反例

モデル（`EscapePipe.lean` と `EscapePipe.fst`）は、`src/llvm_escape.rs:84-148` の走査を、ローカル・関数値の呼び出し・パイプライン・文字列の連結・`.length` について写した `implEscaping`（F* は `impl`）と、パイプラインを「右辺を左辺に適用する呼び出し」と読む `specEscaping`（F* は `spec`）を比べます。次の定理と補題は、左辺が文字列のとき実装が左辺 `0` をエスケープとせず、左辺が文字列以外のとき実装が右辺 `1` もエスケープとすることを述べます。

```text
theorem cex_string_pipe :
    implEscaping (.pipe (.loc 0 .str) (.loc 1 .other)) false = [] ∧
    specEscaping (.pipe (.loc 0 .str) (.loc 1 .other)) false = [0]
theorem cex_callee_pipe :
    implEscaping (.pipe (.loc 0 .other) (.loc 1 .other)) false = [0, 1] ∧
    specEscaping (.pipe (.loc 0 .other) (.loc 1 .other)) false = [0]
```

```text
let pipe_of_locals (x_ty: ty) (id: nat)
  : Lemma (let e = Pipe (Loc 0 x_ty) (Loc 1 Other) in
           (x_ty = Str ==> impl e false id = false) /\
           (x_ty = Other ==> impl e false id = (id = 0 || id = 1)) /\
           spec e false id = (id = 0))
```

Lean の `impl_eq_spec` と F* の `impl_is_spec` は、モデルが扱う 5 種類の式のうちパイプラインを含まない式では、実装の結果が仕様と一致することを証明しています。`spec_forms_agree` は、仕様が `x |> f` と `f x` に同じ集合を与えることを証明しています。モデルは走査の分類だけを扱い、フレームの配置、実行時の費用、`@no_alloc` の検査（経路 3）は含みません。呼び出しとパイプラインの結果の型は文字列以外として扱うので、文字列を返す呼び出しを左辺に置くパイプラインも含みません。

## 進め方

1. **`staying_locals_with` の `match` を、パイプラインを呼び出しと同じ位置で分類するように直します（`src/llvm_escape.rs:130-141`）**
   - 文字列の演算子の腕に、演算子が `BinaryOp::Pipe` でない条件を足します。
   - `BinaryOp::Pipe` の腕を `Call` の腕と同じ分類にします。左辺は実引数（`inspected = false`）、右辺は callee（`inspected = true`）です。

   ```rust
   TypedExprKind::Binary(operator, left, right)
       if *operator != BinaryOp::Pipe && left.ty.is_string() =>
   {
       pending.push((left, true));
       pending.push((right, true));
   }
   TypedExprKind::Binary(BinaryOp::Pipe, left, right) => {
       pending.push((left, false));
       pending.push((right, true));
   }
   ```

   - 2 つの変更は同じコミットに入れます。1 つ目だけを入れると、左辺が文字列で右辺がローカルのクロージャのパイプライン（経路 2 の「確保の差が出ない形」の 2 番目）が `:134-137` の腕へ移り、今はフレームにある捕捉環境がヒープへ移ります。
   - 借用で渡す左辺（仮引数が `own` でない `string`）が、修正後も留まることを確かめます。今の `:134-137` の腕（左辺が `inspected = false`）を通る配列リテラルは、借用の `[i64]` の仮引数へパイプラインで渡しても留まります（`@no_alloc` の関数が受理され、確保は 0 回。起票時に確認）。連結を束縛した `s` を借用の `takes :: string -> i64` へ `s |> takes` で渡す関数は、今のコード生成で、実引数を `inspected = false` で積む `:98-115` を通っても、`s` がスタックのバッファに留まります（`buf256=1`、`string.new=0`。レビュー時に追加）。右辺が関数値のパイプラインでも同じ結果になる見込みです。
   - `staying_array_locals`（`BinaryOp::Pipe` の腕は `:243`）と `staying_vec_locals`（同 `:384`）は、パイプラインの腕を別に持つので変えません。
2. **下降が 2 つの形式で同じ IR を出すことを確かめます**
   - 下降のコードは変えない想定です。修正後に、再現 2 の `pipe_known` と `call_known`、`pipe_chosen` と `call_chosen` の本体を比べます。`@tz.alloc(` の件数、`alloca { i64, i64 }` の件数、間接呼び出しの末尾の `i1 true`・`i1 false` が同じになることを確かめます。今の `pipe_chosen` は、最後の `7 |> f` が関数値を消費します（`i1 false`）。`call_chosen` は 2 回とも借用です（`i1 true`）。
   - 差が残るときは、パイプラインの下降（`src/llvm/emitter_expr.rs:3576-3656`）のどの分岐を通ったかを調べます。分岐は、`chained_closure_call`（`:3607-3623`）、左辺が `BorrowOperand` のときの `borrows_callee`（`:3624-3640`）、`prepare_known_call`（`:3642-3646`）、`borrows_callee`（`:3647-3655`）の順です。
3. **`@no_alloc` の判定が変わる範囲を確かめます**
   - `src/effects.rs` は変えない想定です。手順 1 の後は、再現 3 の `s` が留まるローカルでなくなり、`:2248` が `string-literal-moved` を記録します。
   - `tests/effects_alloc.rs` と `tests/effects_alloc_conservative.rs` を実行します。新しく `E1031` になる `@no_alloc` の関数は、実行時に確保している関数です。検査を弱めず、その関数を直します（文字列を借用で渡すか、属性を外します）。`std/` に `@no_alloc` を付けた関数はありません（`grep -rn "@no_alloc" std/` が 0 件）。
   - `tsuzuri-docs` の `docs/` を `grep -rln "no_alloc" docs/` で探し、文字列リテラルの束縛をパイプラインで値渡しする `@no_alloc` の例がないことを確かめます。変更したページは `scripts/check-docs.mjs` で検査します。更新するページがなければ、PR の説明にそう書きます。
4. **回帰テストを足します**
   - `src/llvm_escape.rs` の `mod tests`（`staying_locals_accept_reads_and_reject_moves`、`:600` の隣）: `let s = a + b` と `let g = \x -> x * n + m` を持つ関数を、呼び出し形式（`f s`、`g 3`）とパイプライン形式（`s |> f`、`3 |> g`）で解析します。`staying_locals(&function.body)` が、どちらの形式でも `s` を含まず `g` を含むことを確かめます。左辺が文字列で右辺が `g` のパイプライン（`a |> g`）でも `g` を含むことを確かめます。
   - `tests/storage.rs` の `escaping_concatenation_keeps_the_heap`（`:341`）: `joined` をパイプラインで渡すソースを足します。右辺は、関数値の仮引数、`if` で選んだローカルの関数値、レコードのフィールド、`if` 式、飽和しない名前付き関数の 5 つです。`utf8string` の連結も足します。期待は既存の項目と同じ（`alloca [256 x i8]` がなく、`.append(` か `.concat(` がある）です。`let s = str n` を `s |> f` で渡す関数には、`alloca [40 x i8]` がないことを確かめます。
   - `tests/closure_representation.rs` の `CALLS`（`:813-841`）: `framed`（`:837-840`）の最後の行を `10 |> f` に替えた `framed_piped` を足します。`a_call_consumes_a_function_value_at_its_last_use`（`:861`）で、`framed` と同じ期待（呼び出しが借用かどうかは `[!windows]`、`@tz.alloc(` があるのは `windows` のときだけ）を確かめます。今の `framed_piped` の native の IR は、`@tz.alloc(` が 2 件で、呼び出しは `i1 false` です。`piped`（`:822`）は右辺が `own` の仮引数で、`let` の束縛ではないので、期待は変わりません。
   - `tests/call_specialization.rs` の `pr55_pipe_evaluation_order_and_execution_native_and_wasm`（`:852`）の隣: `Target::Native` と `Target::Wasm32` の `-O0` と `-O3` で、次の `test` を実行します。今は、4 つの組み合わせのどれでも最後の `assert` で失敗します（`pipe.allocs` は 3 です）。

   ```text
   @inline(never)
   def call_known :: i64 -> i64 -> i64 = \n m ->
       let g = \x -> x * n + m
       g 3 + g 9

   @inline(never)
   def pipe_known :: i64 -> i64 -> i64 = \n m ->
       let g = \x -> x * n + m
       (3 |> g) + (9 |> g)

   @inline(never)
   def call_chosen :: i64 -> i64 -> i64 -> i64 = \k n m ->
       let f = if k % 3 > 0 then (\x -> x * n + m) else (\x -> x + n - m)
       f 5 + f 7

   @inline(never)
   def pipe_chosen :: i64 -> i64 -> i64 -> i64 = \k n m ->
       let f = if k % 3 > 0 then (\x -> x * n + m) else (\x -> x + n - m)
       (5 |> f) + (7 |> f)

   test "a closure local called through a pipeline stays in the frame" =
       let start = Alloc.snapshot ()
       let a = call_known 2 3 + call_chosen 1 2 3 + call_chosen 3 2 3
       let call = Alloc.since start
       let middle = Alloc.snapshot ()
       let b = pipe_known 2 3 + pipe_chosen 1 2 3 + pipe_chosen 3 2 3
       let pipe = Alloc.since middle
       assert (a == b)
       assert (call.allocs == pipe.allocs)
   ```

   - `Target::Wasm32` と、Windows 以外のホストの `Target::Native` では、ソースの `test` の末尾に `assert (pipe.allocs == 0)` を足します。native Windows は留まるローカルの集合を空にするので（`src/llvm/emitter_expr.rs:229-233`。`tests/closure_representation.rs:908-914` も `framed` にヒープの確保を期待します）、2 つの形式の確保回数が等しいことだけを確かめます。
   - 同じテストに、次の 2 つの `test` を足します。
     - 文字列のパイプライン: 再現 1a の `call_param` と `pipe_param` を、`\x -> x`（文字列を返す）と `\x -> x + "!"` の関数値、128 code unit を超える連結（バッファに収まらない長さ）で呼びます。2 つの形式の結果が等しく、`Alloc.since` の `allocs` と `frees` が形式の間で等しいことを確かめます。確保と解放の回数は今も 2 つの形式で同じなので、この `test` は修正の前も通ります（レビュー時に追加。native と wasm32 の `-O0` と `-O3` で確認）。
     - 捕捉をムーブするクロージャ: `let items = Vec.of_array [n, n + 1]`、`let extra = Vec.of_array [n + 2]`、`let f = \x -> Vec.len (ref (Vec.push_owned x items)) + Vec.len (ref extra)` を束縛し、`f 1` と `1 |> f` で 1 回だけ呼ぶ 2 つの関数を比べます。結果が等しく、`allocs == frees` であることを確かめます。今は、2 つの形式とも結果が 4、確保 3 回、解放 3 回で、`TSUZURI_DROP_PLAN=off`・`static`・`audit` の `-O0` と `-O3` で同じです（起票時に確認）。
   - `tests/effects_alloc.rs` の `moved_string_literal_is_alloc`（`:80`）: `PRELUDE` に `def owns :: own string -> i64 = \\s -> s.length` を足し、`let s = "hello"` を `(s |> owns) + n` で渡す関数、`match s |> Maybe.Some with` で渡す関数、捕捉のないローカルのラムダ（`let f = \(x: string) -> x.length`）へ `(s |> f) + n` で渡す関数が、`leaves its slot` で拒否されることを確かめます。`string_literal_read_in_place_is_not_alloc`（`:74`）に、`(s |> takes) + n`（`takes` は借用の `string -> i64`）が受理されることを足します。
5. **計測と文書**
   - 再現 1b の 2 つのファイルの `--emit llvm -O3 --allocator counting` の IR で、`count` の `glue` の行が同じになることを確かめ、8 回ずつの user 時間を PR の説明に書きます。今は、`call` が `lines=15 buf256=0 concat=1 concat_into=0 string.new=0`、`pipe` が `lines=61 buf256=1 concat=0 concat_into=1 string.new=1` です（レビュー時に追加）。CI に時間のしきい値は足しません。
   - `docs/language.md` の変更は要りません（2574〜2575 行と 4555 行の記述に実装を合わせる修正です）。`docs/architecture/04-ownership-and-lowering.md` 254 行（PR55 の段落）に、`as_saturated_direct_call` が `None` を返すパイプラインも `Call` と同じ位置で分類することを 1 文で足し、`node scripts/gen-docs.mjs` で `docs/architecture.md` を作り直します。

## 受け入れ条件

件数と回数を 0 と書いた項目（`buf256=0`、`tz.alloc=0`、`allocs 0` など）の値は、WebAssembly と、Windows 以外のホストの native のものです。native Windows は留まるローカルのスタック配置を無効にするので（`src/llvm/emitter_expr.rs:229-233`）、native Windows では、パイプライン形式の値が呼び出し形式の値と等しいことを確かめます。

- [ ] 再現 1a のプログラムで、`count out.ll call_param pipe_param call_strn pipe_strn` の `pipe_param` の行が `call_param` の行と、`pipe_strn` の行が `call_strn` の行と、関数名を除いて同じ（`buf256=0 buf40=0 concat_into=0 string.new=0`）。`--target wasm32` の IR でも同じ。
- [ ] `cargo nextest run --locked --test suite_ownership storage` が通り、「進め方」4 で `tests/storage.rs` に足したソース（右辺が関数値の仮引数、`if` で選んだローカルの関数値、レコードのフィールド、`if` 式、飽和しない名前付き関数の 5 つ、`utf8string` の連結、`str n`）の `f` の本体に、スタックのバッファがない。
- [ ] 再現 2 のプログラムで、`tsuzuri run Main.tz -O0 --allocator counting`、`-O0 --backend fast --allocator counting`、`-O3 --allocator counting` の出力の 4 行がすべて `allocs 0 bytes 0` で、最後の行が `20666660666668`。
- [ ] 再現 2 の IR で、`count out.ll call_known pipe_known call_chosen pipe_chosen` の `pipe_known` の行が `call_known` の行と、`pipe_chosen` の行が `call_chosen` の行と、関数名を除いて同じ（`tz.alloc=0`）。
- [ ] `cargo nextest run --locked --test suite_codegen closure_representation` が通り、`framed_piped` が `framed` と同じ期待を満たす。
- [ ] `cargo nextest run --locked --test suite_codegen call_specialization` が通り、「進め方」4 の 3 つの `test` が native と wasm32 の `-O0` と `-O3` で通る。
- [ ] 再現 3 のプログラムで、`tsuzuri check Main.tz` が 7 行目 13 桁に `E1031` を報告し、終了コード 1 で終わる。`takes` の型を `string -> i64` に替えたプログラムは、受理されて `pipe_lit 53 allocs 0 bytes 0` を出力する。
- [ ] `cargo nextest run --locked --test suite_types effects_alloc` が通る（`tests/effects_alloc.rs` と `tests/effects_alloc_conservative.rs`）。
- [ ] `cargo nextest run --locked --lib staying_locals` が通る（`src/llvm_escape.rs` の単体テスト）。
- [ ] `TSUZURI_DROP_PLAN=off`・`static`・`audit` を付けた `tsuzuri run Main.tz -O0 --allocator counting` が、再現 2 のプログラムで 3 つとも同じ出力になる。
- [ ] 再現 1b の `call/Main.tz` と `pipe/Main.tz` の `--emit llvm -O3 --allocator counting` の IR で、`count` の `glue` の行が同じ（`buf256=0 concat=1 concat_into=0 string.new=0`）。8 回ずつの user 時間を PR の説明に記録している。
- [ ] `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo nextest run --locked --workspace`、`node tests/strings.mjs target/debug/tsuzuri`、`node tests/e2e.mjs target/debug/tsuzuri`、`node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs`、`node scripts/check-pr-ready.mjs` が通る。

## 対象外

- 右辺が名前付き関数の飽和呼び出しになるパイプラインのコード生成。`as_saturated_direct_call` が `Some` を返す形で、経路 1 の表の対照（右辺が仮引数 1 個の名前付き関数）では、2 つの形式の本体が今もメタデータの番号を除いて同じです。
- `staying_array_locals` と `staying_vec_locals` のパイプラインの腕。
- 関数値の呼び出しそのものの費用（間接呼び出し、アダプター）と、`-O0` の IR に残るフレーム検査の削減。
- `@no_alloc` の検査（`src/effects.rs`）が、関数値の仮引数を右辺に置くパイプラインを拒否する件。`@no_alloc` を付けた `def pipe_p :: (i64 -> i64) -> i64 -> i64 = \f n -> n |> f` は `E1031`（`this expression copies a function value, whose environment may be heap allocated`）になり、同じ意味の `\f n -> f n` は受理されます（起票時に観測）。`f` は仮引数で、`staying_locals_with` の分類の対象ではありません。`_features/` と `_perfs/` の未完了のチケットに、この違いを扱うものはありません。
- 簡約パス（`src/llvm_simplify.rs`）がパイプラインを `let` 束縛へ書き換えるときの不具合は、[GA70](../_features/_completed/GA70-simplifier-lent-temporary-lifetime-and-release-order.md) と [GA71](../_features/_completed/GA71-simplifier-pipe-block-copies-borrowed-place.md) が扱います。
- 純粋性の検査（`src/pure_rules.rs`）がパイプラインの右辺を調べない不具合は、[GA64](../_features/_completed/GA64-pure-rules-pipe-and-comprehension-bypass.md) が扱います。
- 解放計画が `&&`・`||` の自己末尾再帰を扱わない性能差は、[PR74](PR74-drop-plan-short-circuit-self-tail.md) が扱います。
