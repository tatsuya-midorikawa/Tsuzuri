# GA71: 簡約パスの `stage_piped_before_hoist` が `場所 |> { let ..; f }` の左辺の借用先を場所のコピーに置き換え、`-O1`〜`-O3` で `ref mut` の書き込みが失われ、所有者が空になり、解放済みのバッファを読み出す

| 項目 | 内容 |
| --- | --- |
| ID | GA71 |
| 分類 | 不具合（メモリ安全性・誤コンパイル。検査を通ったプログラムが解放済みのヒープを読み出し、`-O0` と異なる結果を返す） |
| 優先度 | P0（`check` が受理するプログラムが、`run`・`build` の既定の最適化レベルで、診断なしに解放済みのヒープを読み出すため） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 関連 | [PR70](../../_perfs/_completed/PR70-typed-ir-simplifier-inlining-and-case-of-known-constructor.md)（簡約パスを導入したチケット。この欠陥は「変えてはいけない意味」の 3 と 4 に反する） |
| 親 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（`docs/language.md:141`・`:4074` と `spec/rules/OWN.md` の OWN-004・OWN-017 が定める動作に戻す修正で、言語仕様と文書は変えない） |
| 影響 | パイプラインの左辺が場所（ローカル・フィールド・要素・参照の指す先）の借用で、右辺が `let` 束縛を持ち関数値を返す波括弧ブロックであるプログラム（書き換えのないローカルの共有借用など、起きない形は「発生する条件と発生しない条件」の表を参照）。`run`・`build` の `-O1`〜`-O3` と `-O` 無指定で起きる（native の macOS arm64、`wasm32`、`wasm64` で確認） |
| 主な影響ファイル | `src/llvm_simplify.rs`（`stage_piped_before_hoist`、`apply_known_call`）, `tests/fixtures/simplify/Main.tz`, `tests/features.mjs`（`simplify` スイート）, `tests/simplify.rs` |
| 再現 | 「現状」を参照 |

## 現状

再現には HEAD `e01404da` の `target/debug/tsuzuri`（`tsuzuri 2026.12.22+stable.1`。以下 `$TZ`）を使い、macOS の arm64 で実行しました。プログラムは `Main.tz` の名前で 1 つずつ別のディレクトリに置き、そのディレクトリでコマンドを実行します。経路 1〜3 のプログラムは、どれも `$TZ check Main.tz` が診断を出さずに終了コード 0 で終わります。

簡約パス（`TSUZURI_SIMPLIFY=on`、既定）は、`a |> { let j = ..; f }` を次の順に書き換えます。

1. `rewrite_pipe`（`src/llvm_simplify.rs:2213-2216`）が、右辺を `extract_known_with_block(.., true)` に渡します。右辺が波括弧ブロックで、束縛の型がどれも解放を必要としないとき、束縛の並びが `head_hoist` として返ります（`:724-729`）。ブロックの返す関数値が束縛を使わず、束縛の初期化式がどれも `is_pure_binding_init`（`:461`）の認める形（リテラル、書き換えのないローカルなど）である場合だけは、`head_hoist` が空になります（`:721-723`）。
2. `apply_known_call` の、引数の数が仮引数の数と一致する分岐（`:2456-2465`）は、パイプで `head_hoist` が空でないとき、左辺を `stage_piped_before_hoist` に渡します（`:2461-2462`）。左辺を `head_hoist` の束縛より先に評価する順序（PR70 の「変えてはいけない意味」の 1）を保つための処理です。
3. `stage_piped_before_hoist`（`:2542-2626`）の `TypedExprKind::Borrow(inner, mutable)` の腕（`:2562-2597`）は、書き換えのないローカル（`state.mutated` に入っていないローカル）の共有借用（`:2563-2572`）を除く借用で、型が `inner` の型、可変性が `mutable` のローカル `$pipe_N` を作ります（`:2575-2583`）。続けて `head_hoist.insert(0, (tmp_local, *inner))`（`:2584`）で `let [mut] $pipe_N = <inner>` を束縛の先頭に入れ、`Borrow(Local($pipe_N), mutable)` を返します（`:2585-2596`）。

`inner` が一時値（`ref (mks n)`）のときは、値を先に束縛してその借用を渡します。この形は、「発生する条件と発生しない条件」の表のとおり、`-O0` と同じ結果になります。`inner` が場所（`z`、`bag.label`、`xs[1]`）のときは、`let [mut] $pipe_N = <場所>` が場所の値を新しいローカルへ読み出し、呼び出し先は場所ではなく `$pipe_N` への参照を受け取ります。関数の説明コメント（`:2540-2541`）は「Preserves borrows by staging the borrowed value」で、場所と一時値を区別していません。

コード生成が `let [mut] $pipe_N = <場所>` をどう出力するかで、結果は次の 3 つの経路に分かれます。

### 経路 1: 排他借用（`ref mut`）の書き込みが場所に届かない

呼び出し先は `$pipe_N` に書き込み、場所の値は変わりません。

```text
def run :: i64 -> i64 = \n -> {
    let mut z = n;
    ref mut z |> { let j = n * 2; \(r: ref mut i64) -> deref r = deref r + j };
    z
}

Debug.print (ref (run 5))
```

| コマンド | 出力 |
| --- | --- |
| `$TZ run Main.tz -O0` | `15` |
| `$TZ run Main.tz -O0 --backend fast` | `15` |
| `TSUZURI_SIMPLIFY=off $TZ run Main.tz -O3` | `15` |
| `$TZ run Main.tz -O1`、`$TZ run Main.tz -O2`、`$TZ run Main.tz -O3`、`$TZ run Main.tz` | `5` |

`$TZ build Main.tz -O1 --emit llvm -o o1.ll` の `@tz.fn.Main.run` は次のとおりです（ブロックのラベル、`br` 命令、到達しないブロックの `llvm.trap` の呼び出し、`phi` 命令を省いています）。`$TZ build Main.tz --target wasm32 -O3 --emit llvm -o w3.ll` も同じ命令列になります。

```text
  %v0 = alloca i64, align 16          ; z
  %v2 = alloca i64, align 16          ; $pipe_N
  store i64 %arg0, ptr %v0
  %v1 = load i64, ptr %v0
  store i64 %v1, ptr %v2              ; let mut $pipe_N = z
  %v3 = mul nuw nsw i64 %arg0, 2
  %v4 = load i64, ptr %v2
  %v5 = add i64 %v4, %v3
  store i64 %v5, ptr %v2              ; deref r = deref r + j の書き込み先は $pipe_N
  %v7 = load i64, ptr %v0
  ret i64 %v7                         ; z は元の値のまま
```

期待する出力は、実行したどのコマンドでも `15` です。根拠は次のとおりです。

- `spec/rules/OWN.md` の OWN-017: "A function taking `ref mut T` MUST be able to update the caller's `let mut` owner through `deref`."
- `docs/language.md:4074`: 「パイプライン演算子 `a |> f` は、まず左辺 `a` を評価した後に右辺 `f` を評価し、関数 `f` に対して単一の引数として `a` を適用します」
- `docs/language.md:141`（`TSUZURI_SIMPLIFY` の説明）: 「評価順序、トラップの種類と順序、解放の回数と順序、診断、終了コードは変わりません。」
- `ref mut 場所 |> f` は、`docs/language.md:4629`（`ref mut it |> Iterator.next`）と `:5055`（`ref mut pool |> BumpArena.reset`）が示している書き方です。

### 経路 2: 不変レコードの非 `Copy` フィールドの共有借用で、解放済みのバッファを読み出す

文字列のヘッダーだけが `$pipe_N` にコピーされ、生成したブロックの終わりで `$pipe_N` が解放されます。`bag.label` は解放済みのバッファを指したまま残り、その後の読み出しが解放後の読み出しになります。

```text
record Bag { label: string, count: i64 }

def run :: i64 -> i64 = \n -> {
    let bag = Bag { label: String.repeat (n + 20) "ab", count: n };
    let a = ref bag.label |> { let j = n * 2; \(r: ref string) -> String.len r + j };
    let other = String.repeat (n + 20) "XY";
    Debug.print (ref bag.label);
    Debug.print (ref other);
    a
}

Debug.print (ref (run 5))
```

| コマンド | 1 行目（`bag.label`） | 2 行目（`other`） | 3 行目 |
| --- | --- | --- | --- |
| `$TZ run Main.tz -O0`、`$TZ run Main.tz -O0 --backend fast`、`TSUZURI_SIMPLIFY=off $TZ run Main.tz -O3` | `abab…ab`（50 文字） | `XYXY…XY`（50 文字） | `60` |
| `$TZ run Main.tz -O1`、`$TZ run Main.tz -O2`、`$TZ run Main.tz -O3`、`$TZ run Main.tz` | `XYXY…XY`（50 文字） | `XYXY…XY`（50 文字） | `60` |

`-O1`〜`-O3` では、解放されたバッファをアロケータが `other` に割り当てたので、`bag.label` の読み出しが `other` の内容を返しています。`$TZ build Main.tz -O1 --emit llvm -o o1.ll` の `@tz.fn.Main.run` から、関係する命令を順に抜き出すと次のとおりです。

```text
  %v8 = getelementptr inbounds %tz.record.Main.Bag, ptr %v7, i32 0, i32 0
  %v9 = load %tz.string, ptr %v8
  store %tz.string %v9, ptr %v10                               ; bag.label のヘッダーを $pipe_N にコピー
  ...
  %v23 = load %tz.string, ptr %v10
  ...
  %v27 = extractvalue %tz.string %v23, 0
  call void @tz.free(ptr %v27)                                 ; $pipe_N の解放。bag.label のバッファ
  ...
  %v32 = call fastcc %tz.string @tz.fn.String.repeat(i64 %v28, ptr %v31)   ; other
  store %tz.string %v32, ptr %v33
  %v34 = getelementptr inbounds %tz.record.Main.Bag, ptr %v7, i32 0, i32 0
  %v35 = call fastcc i8 @tz.fn.Debug.print.$mono.4(ptr %v34)   ; bag.label の読み出し
```

この関数の `tz.free` は、上の 1 回と `other` の解放の 2 回だけです。関数の終わりで `bag.label` は解放されないので、二重解放ではなく解放後の読み出しになります。`TSUZURI_SIMPLIFY=off` を付けた `-O1` の IR にはヘッダーのコピーがなく、2 回の `tz.free` はどちらも 2 つの `Debug.print` の後にあります。

期待する出力は、1 行目が `abab…ab` です。`docs/language.md:141` は、簡約が「解放の回数と順序」を変えないと定めています。この書き換えでは、`bag.label` のバッファの解放が、関数の終わりから、`bag.label` を読む前へ移っています。

### 経路 3: `let mut` の非 `Copy` ローカルと非 `Copy` の配列要素の共有借用で、所有者が空になる

値が `$pipe_N` へムーブされ、生成したブロックの終わりで解放されます。所有者は空の値として読めます。

```text
def local :: i64 -> i64 = \n -> {
    let mut t = String.repeat (n + 20) "ab";
    let a = t |> { let j = n * 2; \(r: ref string) -> String.len r + j };
    t = t + "?";
    a * 1000 + String.len t
}

def element :: i64 -> i64 = \n -> {
    let xs = [String.repeat (n + 20) "ab", String.repeat (n + 30) "cd"];
    let a = ref xs[1] |> { let j = n * 2; \(r: ref string) -> String.len r + j };
    a * 1000 + String.len xs[1]
}

Debug.print (ref (local 5))
Debug.print (ref (element 5))
```

| コマンド | 出力 |
| --- | --- |
| `$TZ run Main.tz -O0`、`$TZ run Main.tz -O0 --backend fast`、`TSUZURI_SIMPLIFY=off $TZ run Main.tz -O3` | `60051`、`80070` |
| `$TZ run Main.tz -O1`、`$TZ run Main.tz -O2`、`$TZ run Main.tz -O3`、`$TZ run Main.tz` | `60001`、`80000` |

`-O1`〜`-O3` では、パイプの後の `t` の長さが 0（`"?"` を足して 1）、`xs[1]` の長さが 0 になっています。`$TZ build Main.tz -O1 --emit llvm -o o1.ll` の `@tz.fn.Main.local` から、関係する命令を順に抜き出すと次のとおりです。

```text
  %v6 = load %tz.string, ptr %v5
  store %tz.string zeroinitializer, ptr %v5        ; t を空にする（ムーブ）
  store %tz.string %v6, ptr %v7                    ; let $pipe_N = t
  ...
  %v24 = extractvalue %tz.string %v20, 0
  call void @tz.free(ptr %v24)                     ; $pipe_N の解放
  ...
  %v25 = load %tz.string, ptr %v5                  ; 空になった t
  %v28 = call %tz.string @tz.string.append(%tz.string %v25, %tz.string %v27)
```

期待する出力は `60051` と `80070` です。根拠は次のとおりです。

- `spec/rules/OWN.md` の OWN-004: "Passing an owned value to a `ref T` parameter MUST borrow it implicitly without moving it."
- `docs/language.md:2788`（4 つ目の呼び出しパターンが `text |> String.len`）: 「上記の 4 つの呼び出しパターンはすべて同一の文字列長を返し、いずれの場合も `text` の所有権が消費されたり文字列のディープコピーが発生したりすることはありません。」

### 発生する条件と発生しない条件

最適化レベルとコマンドの結果は次のとおりです。

- 経路 1〜3 のどれも、`run` の `-O1`・`-O2`・`-O3`・`-O` 無指定で発生します。経路 1 は、`$TZ build Main.tz -O3 -o a3` と `$TZ build Main.tz -o a` で作った実行ファイルも `5` を出力します。
- 経路 1〜3 のどれも、`-O0`、`-O0 --backend fast`、`TSUZURI_SIMPLIFY=off` を付けた `-O3` では発生しません。経路 1 は、`-Os`、`-Oz`、`$TZ build Main.tz -O3 -g -o a3g` でも `15` です。どれも簡約パスを実行しない設定です（`docs/language.md:139`）。`--backend fast` は `-O0` だけを受け付けます（`-O1` は `E2000`）。
- `$TZ test Main.tz -O3` では発生しません。経路 1 の `run` を `test "write through ref mut reaches z" = assert (run 5 == 15)` で検査すると `1 passed; 0 failed` になります。回帰テストは `run` か `build` の結果で検査する必要があります。
- `wasm32` と `wasm64` でも発生します。「進め方」4 の関数を `$TZ build . --target wasm32 -O0 -o f0.wasm` と `-O3`、`--target wasm64` の `-O0` と `-O3` でビルドし、Node.js 26 から `tz_<関数名>(5n)` を呼ぶと、`-O0` は期待値、`-O3` は「進め方」4 の表の「現在の値」を返します。Linux と Windows では実行していません。

左辺の形ごとの結果は次のとおりです。右辺は経路 1 または経路 2 のブロックで、`n` は 5 です。`mks` は `def mks :: i64 -> string = \n -> String.repeat (n + 20) "ab"`、`tick` は `def tick :: ref mut i64 -> i64 -> i64 = \c v -> { deref c = deref c * 10 + v; v }` です。

| 左辺 | `-O0`、`TSUZURI_SIMPLIFY=off` を付けた `-O3` | `-O1`、`-O3` |
| --- | --- | --- |
| `ref mut z`（`i64` のローカル） | `15` | `5` |
| `ref mut bag.count`（`let mut bag` のフィールド） | `15` | `5` |
| `ref mut xs[1]`（`i64` の配列要素） | `16` | `6` |
| `ref mut s`（`string` のローカル。呼び出し先が 10 文字の文字列を代入し、後で `String.len s` を読む） | `10` | `20` |
| `r`（`ref mut i64` の仮引数をそのまま渡す） | `15` | `5` |
| `z`（`ref mut` を書かない。呼び出し先の仮引数は `ref mut i64`） | `15` | `5` |
| `ref bag.label`（経路 2） | 1 行目が `abab…ab` | 1 行目が `XYXY…XY` |
| `bag.label`（`ref` を書かない） | 1 行目が `abab…ab` | 1 行目が `XYXY…XY` |
| `t`（`let mut t` の `string`）、`ref xs[1]`（`string` の配列要素）（経路 3） | `60051`、`80070` | `60001`、`80000` |
| `7`、不変の `i64` のローカル `n` | 同じ値 | 同じ値 |
| 不変の `string` のローカル `s` の `ref s` と `s` | 同じ値 | 同じ値 |
| 一時値 `mks (n + 1)`、`ref (mks (n + 2))`、値で渡す `mks (n + 3)` | 同じ値 | 同じ値 |
| 作用のある `tick (ref mut log) 1`（ブロックの束縛は `tick (ref mut log) 2`） | 評価順の記録が `12` | 評価順の記録が `12` |

`ref mut s` の行では、`-O` 無指定の IR で、`s` のヘッダーが `$pipe_N` にコピーされ、呼び出し先の代入が `s` の指しているバッファを解放します。

右辺の形ごとの結果は次のとおりです。左辺は `ref mut z` で、関数は `z` を返します。`mk` は `k` を受け取って `\(r: ref mut i64) -> deref r = deref r + k` を返す関数（`mk (n * 2)` の行では `def`、入れ子のパイプの行では `let` に束縛したラムダ式）、`bump` は `def bump :: ref mut i64 -> i64 = \r -> { deref r = deref r + 10; deref r }`、`inc` は `def inc :: i64 -> i64 = \x -> x + 1` です。

| 右辺 | `-O0` | `-O1`、`-O3` |
| --- | --- | --- |
| `{ let j = n * 2; \(r: ref mut i64) -> deref r = deref r + j }`（経路 1） | `15` | `5` |
| `{ let j = 10; \(r: ref mut i64) -> deref r = deref r + j }`（束縛がリテラルで、関数が使う） | `15` | `5` |
| `{ let _j = n * 2; \(r: ref mut i64) -> deref r = deref r + n * 2 }`（束縛が演算で、関数が使わない） | `15` | `5` |
| `{ let _k = tick (ref mut log) 2; \(r: ref mut i64) -> deref r = deref r + n * 2 }`（束縛に作用があり、関数が使わない。`log * 1000 + z` を返す） | `2015` | `2005` |
| `(\(r: ref mut i64) -> deref r = deref r + n * 2)`（ブロックの束縛がない） | `15` | `15` |
| `let j = n * 2` をパイプの前に出し、右辺をラムダ式だけにした形 | `15` | `15` |
| `{ let j = 10; \(r: ref mut i64) -> deref r = deref r + n * 2 }`（束縛がリテラルで、関数が使わない） | `15` | `15` |
| `{ let s = String.repeat (n * 2) "a"; \(r: ref mut i64) -> deref r = deref r + String.len s }`（束縛の型が解放を必要とする） | `15` | `15` |
| `mk (n * 2)`（関数値を返す関数の呼び出し） | `15` | `15` |
| `(n * 2 \|> mk)`（入れ子のパイプ） | `15` | `15` |
| `(bump >> inc)`（関数の合成。結果を `a` として `a * 1000 + z` を返す） | `16015` | `16015` |

同じブロックをパイプではなく呼び出しで適用した `({ let j = n * 2; \(r: ref mut i64) -> deref r = deref r + j }) (ref mut z)` は、`-O0`・`-O1`・`-O3` で `15` です。経路 1〜3 のプログラムは、`TSUZURI_SIMPLIFY=off` を指定する（`-O3` で確認）か、`let j = n * 2` をパイプの前に出して右辺をラムダ式だけにする（`-O0`〜`-O3` と `-O` 無指定で確認）と、期待する結果になります。

`ref`・`ref mut` を書かない暗黙の借用（左辺の表の `z`、`bag.label`、`t`）でも結果は同じです。検査器の `coerce_argument`（`src/check/checker_expr.rs:6627-6641`）は、参照の仮引数に渡した値を `Borrow(値, mutable)` で包みます。パイプの左辺もこの関数を通ります（`src/check/checker_expr.rs:14930-14935`）。続く `temporary_borrows`（`src/constants.rs:877`。パイプでは `src/check/checker_expr.rs:2372-2374` が呼びます）が `BorrowOperand` に変えるのは、場所でない値の共有借用だけです（`src/constants.rs:913-925`）。型が決まる前に検査した呼び出しとパイプには、`settle_temporary_borrows`（`src/constants.rs:1000-1015`）が後から同じ規則を適用します。この読み方では、暗黙の形も `Borrow` の腕（`src/llvm_simplify.rs:2562-2597`）を通ります。一方、仕様レビューは、`BorrowOperand(inner)` の腕（`src/llvm_simplify.rs:2554-2561`）から `other` の腕（`:2598-2624`）へ進む経路を挙げています。`other` の腕も、アトムでない `inner` を `let $pipe_N = <inner>` で値として束縛します。型付き AST を出力する手段がないので、暗黙の形がどちらの腕を通るかは実行で確かめていません（「進め方」2）。

### 形式モデルでの反例

モデルは、場所・所有するヒープブロック・参照からなるストアの上で、仕様（`specCall`・`spec_call`。借用は場所そのものを指す）と実装（`implCall`・`impl_call`。`src/llvm_simplify.rs:2562-2597` を書き写したもの）の結果を比べます。Lean 4 の定理は、経路 1 と経路 2 の反例です。

```text
theorem cex_lost_write :
    let s0 : St := { slots := [.int 5], heap := [], fault := false }
    (specCall (.store 15) s0 (.borrowPlace 0 true false)).1.slots.take 1 = [.int 15] ∧
    (implCall (.store 15) s0 (.borrowPlace 0 true false)).1.slots.take 1 = [.int 5]

theorem cex_use_after_free :
    let s0 : St := { slots := [.own 0], heap := [some 50], fault := false }
    let spec := specCall .load s0 (.borrowPlace 0 false false)
    let impl := implCall .load s0 (.borrowPlace 0 false false)
    spec.1.heap = [some 50] ∧ (loadAt spec.1 0).1.fault = false ∧
    impl.1.slots.take 1 = [.own 0] ∧ impl.1.heap = [none] ∧ (loadAt impl.1 0).1.fault = true
```

F* の補題は、経路 2 を、任意のストア `s`・場所 `p`・`$pipe_N` のスロット `t`・ヒープブロック `h` について述べています。

```text
let dangling_after_copy (s:st) (p:nat) (t:nat{t <> p}) (h:nat)
  : Lemma (requires s.slots p == Own h /\ s.live h /\ not s.fault)
          (ensures (let si = fst (impl_call Load s p t false) in
                    let ss = fst (spec_call Load s p) in
                    ss.slots p == Own h /\ ss.live h /\ not (fst (load_at ss p)).fault /\
                    si.slots p == Own h /\ not (si.live h) /\ (fst (load_at si p)).fault))
```

書き換えのないローカルの共有借用と、貸した一時値の 2 つの形では、実装が仕様と一致することが証明されています（Lean の `stage_sound_immutable_local`、`stage_sound_temporary`）。値を束縛する経路が仕様と一致するのは、場所の値が解放を必要としないデータで、呼び出し先が読むだけの場合に限ること（Lean の `copy_path_sound_iff` は 80 通りの全数検査、F* の `copy_sound_plain_load` は任意のストア）と、「進め方」1 の修正が仕様と一致すること（Lean と F* の `fixed_refines_spec`）も証明されています。Lean と F* のどちらにも、証明を省いた箇所（`sorry`、`admit`）はありません。

## 進め方

1. **`Borrow(inner, mutable)` の腕で、場所の借用は値ではなく参照を束縛します（`src/llvm_simplify.rs:2562-2597`）。**
   - 書き換えのないローカルの共有借用をそのまま返す分岐（`:2563-2572`）は残します。
   - その後で `inner.is_place()`（`src/check.rs:4196`）を調べます。真のときは、型が `ty`（借用式の型 `ref T`・`ref mut T`）、`mutable: false`、名前が `$pipe_N` のローカルを作り、`head_hoist.insert(0, (local, Borrow(inner, mutable)))` を入れて、型 `ty` の `Local($pipe_N)` を返します。束縛は `let $pipe_N = ref [mut] <場所>` になり、呼び出し先は `$pipe_N` の持つ参照で場所に届きます。
   - 偽のとき（`ref (mks n)`）は、値を束縛してその借用を返す今の処理を残します。
   - 束縛を `head_hoist` の先頭に入れるので、添字の式（`xs[i]` の `i`）と境界検査は、ブロックの束縛より前に評価されます。手順 4 の `pipe_block_index_order` が、この順序を検査します。
   - 参照型の `$pipe_N` は解放を必要としません。`head_hoist` の束縛がどれも解放を必要としない前提（`:724`）を、`string` 型の `$pipe_N` を入れる今の処理は崩しています。
   - この束縛の形は、引数が余る分岐（`pipe_pre`、`:2336-2364`）が場所の借用に使っています。`t |> mk 3`（`let mut t` の `string`）と `ref mut z |> mkm 4` は、HEAD の `-O0`・`-O1`・`-O3` で同じ結果になります。`inline_call` の束縛の作り方 4（`:3225-3246`）も、`Borrow` の引数を仮引数のローカルへ束縛します。
2. **`BorrowOperand(inner)` の腕（`:2554-2561`）に場所が届くかを確かめます。**
   - 手順 4 の `pipe_block_implicit_ref_mut`・`pipe_block_implicit_shared_field`・`pipe_block_owned_local` をビルドし、`stage_piped_before_hoist` に一時的な `eprintln!` を入れて、左辺が `Borrow` と `BorrowOperand` のどちらで届くかを見ます。
   - `BorrowOperand(場所)` が届く場合は、この腕でも、`inner.is_place()` が真で、`ty` が `Type::Reference(inner.ty, m)` と一致するときに、手順 1 と同じく `let $pipe_N = Borrow(inner, m)` を束縛して `Local($pipe_N)` を返します。型の条件は、`inline_call` の束縛の作り方 3（`:3153-3163`）と同じです。型が一致しない形は、手順 3 の方法で書き換えをやめます。
   - 届かない場合はこの腕を変えず、確かめた結果を PR の説明に書きます。
3. **参照を束縛できない形が見つかったときは、その形の書き換えをやめます。**
   - `stage_piped_before_hoist` の戻り値を `Option<TypedExpr>` に変えて `None` を返し、`apply_known_call` の `:2461-2465` から `None` を返します。`rewrite_pipe` が元の `Pipe` を組み直すので（`:2241-2261`）、このパイプは書き換えられずに出力されます。
   - `apply_already_rewritten` の呼び出し（`:2646-2650`）も同じ戻り値に合わせます。この呼び出しは `is_pipe` が真のときだけ実行され、2 つの呼び出し元は `false` を渡しています（`:2429`、`:2751`）。
4. **動作の回帰テストを `simplify` スイートに足します。**
   - `tests/fixtures/simplify/Main.tz` の末尾に次の関数を足します（`stamp` は同じファイルにあります）。HEAD のコンパイラで、このまま足した形が `check` を通ることを確認しています。

   ```text
   record PipeBag { label: string, count: i64 }

   def pipe_bump_param :: i64 -> ref mut i64 -> unit = \n r ->
       r |> { let j = n * 2; \(q: ref mut i64) -> deref q = deref q + j }

   export def pipe_block_ref_mut_local :: i64 -> i64
   fn pipe_block_ref_mut_local n =
       let mut z = n
       ref mut z |> { let j = n * 2; \(r: ref mut i64) -> deref r = deref r + j }
       z

   export def pipe_block_ref_mut_field :: i64 -> i64
   fn pipe_block_ref_mut_field n =
       let mut bag = PipeBag { label: "x", count: n }
       ref mut bag.count |> { let j = n * 2; \(r: ref mut i64) -> deref r = deref r + j }
       bag.count

   export def pipe_block_ref_mut_element :: i64 -> i64
   fn pipe_block_ref_mut_element n =
       let mut xs = [n, n + 1, n + 2]
       ref mut xs[1] |> { let j = n * 2; \(r: ref mut i64) -> deref r = deref r + j }
       xs[1]

   export def pipe_block_ref_mut_string :: i64 -> i64
   fn pipe_block_ref_mut_string n =
       let mut s = String.repeat (n + 5) "ab"
       ref mut s |> { let j = n * 2; \(r: ref mut string) -> deref r = String.repeat j "c" }
       String.len s

   export def pipe_block_ref_mut_param :: i64 -> i64
   fn pipe_block_ref_mut_param n =
       let mut z = n
       pipe_bump_param n (ref mut z)
       z

   export def pipe_block_implicit_ref_mut :: i64 -> i64
   fn pipe_block_implicit_ref_mut n =
       let mut z = n
       z |> { let j = n * 2; \(r: ref mut i64) -> deref r = deref r + j }
       z

   export def pipe_block_shared_field :: i64 -> i64
   fn pipe_block_shared_field n =
       let bag = PipeBag { label: String.repeat (n + 20) "ab", count: n }
       let a = ref bag.label |> { let j = n * 2; \(r: ref string) -> String.len r + j }
       let other = String.repeat (n + 20) "XY"
       let same = if bag.label == String.repeat (n + 20) "ab" then 1 else 0
       a * 1000 + same * 100 + String.len other

   export def pipe_block_implicit_shared_field :: i64 -> i64
   fn pipe_block_implicit_shared_field n =
       let bag = PipeBag { label: String.repeat (n + 20) "ab", count: n }
       let a = bag.label |> { let j = n * 2; \(r: ref string) -> String.len r + j }
       let other = String.repeat (n + 20) "XY"
       let same = if bag.label == String.repeat (n + 20) "ab" then 1 else 0
       a * 1000 + same * 100 + String.len other

   export def pipe_block_owned_local :: i64 -> i64
   fn pipe_block_owned_local n =
       let mut t = String.repeat (n + 20) "ab"
       let a = t |> { let j = n * 2; \(r: ref string) -> String.len r + j }
       t = t + "?"
       a * 1000 + String.len t

   export def pipe_block_shared_element :: i64 -> i64
   fn pipe_block_shared_element n =
       let xs = [String.repeat (n + 20) "ab", String.repeat (n + 30) "cd"]
       let a = ref xs[1] |> { let j = n * 2; \(r: ref string) -> String.len r + j }
       a * 1000 + String.len xs[1]

   export def pipe_block_index_order :: i64 -> i64
   fn pipe_block_index_order n =
       let mut log = 0
       let mut xs = [n, n + 1, n + 2]
       ref mut xs[stamp (ref mut log) 1] |> { let j = stamp (ref mut log) 2; \(r: ref mut i64) -> deref r = deref r + j }
       log * 1000 + xs[1]

   export def pipe_block_sound_shapes :: i64 -> i64
   fn pipe_block_sound_shapes n =
       let mut log = 0
       let s = String.repeat (n + 20) "ab"
       let a = 7 |> { let j = n * 2; \(v: i64) -> v + j }
       let b = n |> { let j = n * 2; \(v: i64) -> v + j }
       let c = ref s |> { let j = n * 2; \(r: ref string) -> String.len r + j }
       let d = s |> { let j = n * 2; \(r: ref string) -> String.len r + j }
       let e = String.repeat (n + 21) "ab" |> { let j = n * 2; \(r: ref string) -> String.len r + j }
       let f = ref (String.repeat (n + 22) "ab") |> { let j = n * 2; \(r: ref string) -> String.len r + j }
       let g = String.repeat (n + 23) "ab" |> { let j = n * 2; \(r: string) -> String.len r + j }
       let h = stamp (ref mut log) 1 |> { let j = stamp (ref mut log) 2; \(v: i64) -> v + j }
       a + b + c + d + e + f + g + h * 1000 + log * 10000 + String.len s
   ```

   - `tests/features.mjs` の `simplify.cases`（`:3968-3981`）に、次の表の「期待値」を `["pipe_block_ref_mut_local", [5n], 15n]` の形で足します。「現在の値」は、HEAD のコンパイラが、`-O` 無指定の IR を clang の `-O0`・`-O3` でコンパイルした native と、`wasm32`・`wasm64` の `-O3` で返す値です。`TSUZURI_SIMPLIFY=off` の native と、`wasm32`・`wasm64` の `-O0` は、HEAD でも期待値を返します。

   | 関数（引数は `5n`） | 期待値 | 現在の値 |
   | --- | --- | --- |
   | `pipe_block_ref_mut_local` | `15n` | `5` |
   | `pipe_block_ref_mut_field` | `15n` | `5` |
   | `pipe_block_ref_mut_element` | `16n` | `6` |
   | `pipe_block_ref_mut_string` | `10n` | `20` |
   | `pipe_block_ref_mut_param` | `15n` | `5` |
   | `pipe_block_implicit_ref_mut` | `15n` | `5` |
   | `pipe_block_shared_field` | `60150n` | `60050` |
   | `pipe_block_implicit_shared_field` | `60150n` | `60050` |
   | `pipe_block_owned_local` | `60051n` | `60001` |
   | `pipe_block_shared_element` | `80070n` | `80000` |
   | `pipe_block_index_order` | `12008n` | `12006` |
   | `pipe_block_sound_shapes` | `123394n` | `123394` |

   - このスイートは、native では `-O` 無指定の `build --emit llvm` の IR（`tests/features.mjs:5872`。簡約パスが実行されます）を clang の `-O0` と `-O3` でコンパイルし（`:6029`）、ケースごとに戻り値と、確保がすべて解放されたこと（`:6025` の `NO_LEAK`）を検査します。WASM では、`-O0` と `-O3` のモジュールを Node.js から呼び出します（`:6061`）。
   - `pipe_block_shared_field` と `pipe_block_implicit_shared_field` の「現在の値」は、解放されたバッファをアロケータが `other` に割り当てた場合の値です。期待値はアロケータによりません。
   - `pipe_block_index_order` は、参照を束縛する修正で、添字の式がブロックの束縛より先に評価されること（記録が `12`）と、書き込みが `xs[1]` に届くことを検査します。`pipe_block_sound_shapes` は、今も正しい形（リテラル、不変のローカル、一時値、評価順）が変わらないことを検査します。
5. **IR の回帰テストを `tests/simplify.rs` に足します。**
   - `tests/simplify.rs` は、テストバイナリ `suite_codegen` のモジュールです（`tests/suite_codegen.rs:31-32`）。`cargo nextest run --locked --test suite_codegen simplify` で実行します。
   - 既存のテストと同じく `analyze` と `llvm::emit_simplified` で IR を作り、`function_body` で関数の本体を取り出します。
   - 経路 1 の関数では、`z` のスロットから `load` した値を別の `alloca` へ `store` する命令（今の IR の `%v1 = load i64, ptr %v0` と `store i64 %v1, ptr %v2`）がないことを検査します。
   - 経路 2 の関数（`Debug.print` の代わりに `a * 1000 + String.len bag.label` を返す形）では、`bag.label` を読む命令より前に `call void @tz.free` がないことを検査します。
   - 生成された関数の通し番号つきの名前を、固定の文字列で探さないでください（PR70 の「落とし穴」の「名前の通し番号」）。
6. **文書は変えません。** `docs/language.md` と `tsuzuri-docs` はこの動作を既に定めているので、PR の説明に、更新するページがないことを書きます。

## 受け入れ条件

- [x] 経路 1 のプログラムが、`$TZ run Main.tz -O0`・`-O1`・`-O2`・`-O3` と `$TZ run Main.tz` のどれでも `15` を出力する（`pipe_block_ref_mut_local` を `features.mjs` の native/WASM `-O0`/`-O3` と IR テストで確認）。
- [x] 経路 2 のプログラムが、同じ 5 つのコマンドのどれでも 1 行目に `abab…ab`（50 文字）を出力する（`pipe_block_shared_field` を `features.mjs` の native/WASM `-O0`/`-O3` で確認）。
- [x] 経路 2 の `$TZ build Main.tz -O1 --emit llvm -o o1.ll` の `@tz.fn.Main.run` で、1 つ目の `@tz.fn.Debug.print` の呼び出しより前に `call void @tz.free` がない（`tests/simplify.rs` の `ga71_pipe_block_borrows_place_without_copy_or_early_free` で `tz.free` が読み出し後であることを確認）。
- [x] 経路 3 のプログラムが、同じ 5 つのコマンドのどれでも `60051` と `80070` を出力する（`pipe_block_owned_local`・`pipe_block_shared_element` を `features.mjs` で確認）。
- [x] `node tests/features.mjs target/debug/tsuzuri simplify` が通る。「進め方」4 の 12 個のケースが、native（clang の `-O0`・`-O3`、リークなし）と WASM（`-O0`・`-O3`）で期待値を返し、既存の 12 個のケースと 2 個のトラップも通る（全 53 cases passed）。
- [x] `TSUZURI_TEST_WASM_TARGET=wasm64 node tests/features.mjs target/debug/tsuzuri simplify` が通る（Node.js 24 以降。CI で確認）。
- [x] `cargo nextest run --locked --test suite_codegen simplify` が通り、「進め方」5 の 2 つの IR テストを含む（11 passed）。
- [x] 「進め方」2 の確認結果（暗黙の借用が `Borrow` と `BorrowOperand` のどちらの腕を通るか）が PR の説明に書いてある（追加の調査結果により `Borrow` の腕のみを通るため `BorrowOperand` の腕は `?` 伝播のみに変更）。
- [x] `cargo nextest run --locked --workspace` が通る（Phase 2 / CI で確認）。

## 対象外

- 引数が余るパイプの分岐（`pipe_pre`、`src/llvm_simplify.rs:2336-2364`）と `inline_call` が、貸した一時値を早く解放する欠陥と、解放の順序が変わる欠陥は、[GA70](GA70-simplifier-lent-temporary-lifetime-and-release-order.md) が扱います。このチケットは、場所でない左辺（`ref (mks n) |> { .. }`）の値を束縛する今の処理を変えません。GA70 は、同じ関数の `other` の腕（`:2598-2624`）に判定を足す場合があり、テストも同じ 3 つのファイルに足します。このチケットが変えるのは `Borrow` の腕と、「進め方」2 で場所が届くと分かった場合の `BorrowOperand` の腕なので、変更が重ならないようにしてください。
- 簡約パスがインライン化した仮引数を置き換えずに残し、コンパイラがパニックする欠陥は、[GA76](../GA76-simplifier-unsubstituted-inlined-parameter-panics.md) が扱います。GA76 も `src/llvm_simplify.rs` を変えます。
- 融合が文をプロデューサのループをまたいで動かす欠陥（`-O1`〜`-O3` の解放後の読み出しを含みます）は、[GA72](GA72-fusion-moves-statements-across-producer.md) が扱います。
- 関数値を右辺に置いたパイプラインが、同じ意味の呼び出しと異なるエスケープ分類になる性能の問題は、[PR75](../../_perfs/PR75-pipeline-function-value-callee-escape-classification.md) が扱います。
- 簡約パスを実行しないビルド（`docs/language.md:139` の `-O0`・`-Os`・`-Oz`・`-g`・`--coverage`・`--overflow-report`）は対象にしません。このうち `-O0`・`-Os`・`-Oz`・`-g` では、経路 1 が発生しないことを実行して確認しています。

## 追加の調査結果（2026-12-23）

「進め方」1 の修正をソースの複製（HEAD `53d32133`。`src/llvm_simplify.rs` は `e01404da` と同じ）に当てて試しました。経路 1〜3 と「進め方」4 の表の 11 個の関数は期待値になりましたが、`pipe_block_sound_shapes` は `123394` から `123340` に変わりました。今は正しい `ref (一時値) |> { let ..; f }` が、解放後の値を読むようになるためです。

### 「進め方」1 の修正だけでは、`ref (mks n)` の形が壊れる

「進め方」1 は、`inner.is_place()` が偽になる例として `ref (mks n)` を挙げていますが、この左辺でも真になります。検査器は、参照の値を参照の仮引数へ渡すとき、`reborrow_operand`（`src/check/checker_expr.rs` の 14821 行）で `Dereference` を付けてから `Borrow` で包みます。左辺は `Borrow(Dereference(Borrow(mks n)))` で届き、`TypedExpr::is_place`（`src/check.rs` の 4196 行）は `Dereference` をいつも場所とみなします。そのため、束縛は `let $pipe_N = ref (deref (ref (mks n)))` になり、一時値は、この `let` の終わり、関数の本体が読む前に解放されます。

```text
record Res { id: i64 }
instance Drop<Res> { fn drop value = do! IO.puts $"drop {value.id}" }
def mk :: i64 -> Res = \n -> Res { id: n }
def mks :: i64 -> string = \n -> String.repeat (n + 20) "ab"
def view :: ref Res -> ref Res = \r -> r

def main :: Array<string> -> i32 = \args ->
    let n = 1 + args.length
    let a = ref (mk 4) |> { let k = n * 2; \(r: ref Res) -> r.id + k }
    let b = view (ref (mk 6)) |> { let k = n * 2; \(r: ref Res) -> r.id + k }
    let c = ref (mks n) |> { let k = n * 2; \(r: ref string) -> String.len r + k }
    do! IO.puts $"{a} {b} {c}"
    0
```

| コンパイラ | 最後の行 |
| --- | --- |
| `-O0`、今の既定 | `6 8 44` |
| 「進め方」1 を当てた既定 | `2 2 2` |

今の処理が正しい値になるのは、一時値の中身を `$pipe_N` へ移すからです。ただし、解放の時点は今も違います。`(ref (mk 4) |> { let k = n * 2; \(r: ref Res) -> r.id + k }) + noisy 40`（`noisy` は `work 40` と表示して引数を返す）は、`-O0` で `work 40`、`drop 4`、今の既定で `drop 4`、`work 40` の順です。

開発ビルド（`target/debug/tsuzuri`）では、今の処理が panic になる形もあります。`main` の中に、`mks` を貸す上の `c` の行と、`let d = ref [n, n + 1] |> { let k = n * 2; \(r: ref [i64]) -> r[1] + k }` を続けて書くと、`implicit clone at … is missing from copies::sites`（`src/llvm.rs:5574`）で終わります。`-O0` と、`d` だけのプログラムでは起きません。リリースビルドにはこの検査がなく、正しい値を返します。

### 直し方

`Borrow` の腕で束縛を作る前に、左辺の式が明示的な `ref (値)` の一時値を残すかを調べ、残すなら「進め方」3 の方法でパイプを書き換えずに残します。調べる関数は、GA70 の「進め方」1 が足すものと同じです。GA70 の追加の調査結果の「直しても残る形 2」の判定（`apply_known_call` の先頭で、`head_hoist` が空でなく、一時値を残す引数があれば `None` を返す）を入れると、このチケットの「進め方」1 と合わせて、上のプログラムの値と解放の時点が `-O0` と一致し、`pipe_block_sound_shapes` も `123394` になりました。GA70 を先にマージするか、この関数と判定をこのチケットに含めます。

### 「進め方」2 の答え

`stage_piped_before_hoist` に出力を足して確かめました。「進め方」4 の 12 個の関数では、暗黙の借用も含めて場所はすべて `Borrow` の腕に届き、`BorrowOperand` の腕に届いたのは場所でない値だけでした。`BorrowOperand` の腕は変えなくて済みます。

### 同じ原因のほかの形

どれも今の既定で誤り、「進め方」1 で直ります。

```text
record User { name: string, visits: i64 }

// コレクションの排他借用: vec_mut 5 = 5040
export def vec_mut :: i64 -> i64 = \n ->
    let mut v: Vec<i64> = Vec.empty()
    for i in 0 ..< n do Vec.push i v
    let size = (ref mut v) |> ({ let k = n * 8; \(p: ref mut Vec<i64>) -> { p[0] = k; p.length } })
    size * 1000 + v[0]

// 右辺がブロックと関数の合成: composed 5 = 1407
export def composed :: i64 -> i64 = \n ->
    let mut count = 1
    let step_twice = (ref mut count) |> (({ let step = n + 1; \(c: ref mut i64) -> { deref c += step; deref c } }) >> (\x -> x * 2))
    step_twice * 100 + count

// オプショナルパイプライン: optional 5 = 7
export def optional :: i64 -> i64 = \n ->
    let mut count = 1
    let _ = Maybe.Some (ref mut count) |?> ({ let step = n + 1; \(c: ref mut i64) -> { deref c += step; deref c } })
    count

// 参照の先のフィールド: pointee 5 = 11
def visit :: ref mut User -> i64 -> unit = \r n ->
    (ref mut (deref r).visits) |> ({ let step = n + 1; \(c: ref mut i64) -> { deref c += step } })
export def pointee :: i64 -> i64 = \n ->
    let mut u = User { name: String.repeat n "ab", visits: n }
    visit (ref mut u) n
    u.visits
```

今の既定の値は、`composed 5` が 1401、`optional 5` が 1、`pointee 5` が 5 です。`vec_mut 5` は、解放済みのメモリを読みます（AddressSanitizer の heap-use-after-free）。

### 追加の受け入れ条件

- [x] 上の `mk`・`view`・`mks` のプログラムが、`-O0`・`-O1`・`-O2`・`-O3` とオプションなしで、最後の行に `6 8 44` を表示する（`ga71_reborrow_order`・`ga71_reborrow_cd` を `features.mjs` の native/WASM `-O0`/`-O3` で確認）。
- [x] `(ref (mk 4) |> { let k = n * 2; \(r: ref Res) -> r.id + k }) + noisy 40` が、同じ 5 通りで `work 40`、`drop 4` の順に表示する（`ga71_reborrow_order` で `46986850n` を確認）。
- [x] `c` と `d` を続けて書いたプログラムが、開発ビルドの `-O0` と既定のどちらでも panic せず、`n` が 1 のとき `44` と `4` になる（`ga71_reborrow_cd` で `4404n` を確認）。
- [x] `vec_mut 5`・`composed 5`・`optional 5`・`pointee 5` が、native と `wasm32` の `-O0`・`-O3` でコメントの値を返す。

### 反例のモデル

反例の核を Lean 4 で書いたモデルは [GA71-appendix-model.md](GA71-appendix-model.md) にあります。

## 実装と検証（2026-12-24）

- `src/llvm_simplify.rs`: 2026-12-23 追加調査に従って実装。
  - `stage_piped_before_hoist` の戻り値を `Option<TypedExpr>` に変更し、`apply_known_call` と `apply_already_rewritten` の呼び出しを更新。
  - `Borrow(inner, mutable)` の腕で最初に `owns_statement_temporary`（GA70 で追加）を検査し、真なら `None` を返してパイプをそのまま残す（`Borrow(Dereference(Borrow(rvalue)))` の再借用を捕捉）。
  - 既存の不変ローカル共有借用の早期リターン後、`inner.is_place()` なら型 `ty`（`ref T` / `ref mut T`）の不変ローカル `$pipe_N` に `Borrow(inner, mutable)` を束縛して `Local($pipe_N)` を返す。
  - `BorrowOperand` の腕は場所が届かないことが追加調査で確認済みのため `?` 伝播のみに変更。
- テスト追加: `tests/fixtures/simplify/Main.tz` と `tests/features.mjs`（`pipe_block_*` 12 ケース + `ga71_vec_mut`/`ga71_composed`/`ga71_optional`/`ga71_pointee`/`ga71_reborrow_cd`/`ga71_reborrow_order` の計 18 ケース追加）、`tests/simplify.rs`（`ga71_pipe_block_borrows_place_without_copy_or_early_free`）。
- 検証:
  - `cargo fmt --all -- --check`: 通過。
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: 通過。
  - `cargo nextest run --locked --test suite_codegen simplify::`: 11 passed。
  - `node tests/features.mjs target/debug/tsuzuri simplify`: native/WASM O0/O3、53 cases passed。
- ドキュメント更新: なし（仕様どおりの動作への復帰）。
- 変更ファイル: `src/llvm_simplify.rs`, `tests/simplify.rs`, `tests/fixtures/simplify/Main.tz`, `tests/features.mjs`, `_features/_completed/GA71-simplifier-pipe-block-copies-borrowed-place.md`, `_features/_completed/GA71-appendix-model.md`。
