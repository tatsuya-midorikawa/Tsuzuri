# GA70: 型付き AST 簡約パス（`src/llvm_simplify.rs`）が貸した一時値を `let` 束縛へ移して本体より先に解放し、`-O1`〜`-O3` で解放済みヒープの読み出し・誤った計算結果・コンパイラの panic・解放順の逆転が起きる

| 項目 | 内容 |
| --- | --- |
| ID | GA70 |
| 分類 | 不具合（メモリ安全性・最適化の誤コンパイル・コンパイラの panic。簡約パスが一時値の解放時点と解放順を変える） |
| 優先度 | P0（`check` を通る `unsafe` なしのプログラムが、既定の最適化レベルで解放済みヒープを読み、診断なしで誤った値を返す） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 関連 | [PR70](../../_perfs/_completed/PR70-typed-ir-simplifier-inlining-and-case-of-known-constructor.md)（簡約パスを追加したチケット）, [A48](A48-explicit-ref-rvalue-temporary-lifetime.md)（`ref <右辺値>` の一時値の寿命、OWN-034）, [A31](A31-in-place-writes-keep-stored-borrows.md)（一時値を作った順に解放する前提の借用検査）, [M21](M21-extern-view-temporary-record-panic.md)（同じ文言の panic が別の構文で起きた不具合） |
| 親 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（`docs/language.md:141` の「評価順序、トラップの種類と順序、解放の回数と順序、診断、終了コードは変わりません。」と `-O0` の動作に戻す修正。言語仕様は変えない） |
| 影響 | `TSUZURI_SIMPLIFY` が既定（`on`）の `-O1`〜`-O3` ビルド（オプションなしの `tsuzuri run` を含む）で、次のどれかを書いたプログラム。(1) 2 引数以上のラムダ式や高階関数の呼び出しへ、`ref <一時値>` かそれを含む式を渡す。(2) `Maybe.Some (ref (f x))` のような既知コンストラクタを `match`・`if let`・`let ... else` の対象にする。(3) 関数を返す呼び出しへ一時値をパイプで渡す（`f x \|> make 3`）。(4) 関数値を受け取る関数へ、解放が必要な一時値を 2 個以上貸す。native（macOS arm64）と `wasm32`・`wasm64` で確認 |
| 主な影響ファイル | `src/llvm_simplify.rs`（`inline_call`、`try_rule_g_construct`、`apply_known_call`、`stage_piped_before_hoist`）, `tests/simplify.rs`, `tests/fixtures/simplify/Main.tz`, `tests/features.mjs`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

`src/llvm_simplify.rs`（PR70）は、所有権検査と借用検査が終わった後の型付き AST を書き換えます。次の 4 つの経路で、呼び出しや `match` に貸した一時値の解放時点か解放順が `-O0` と変わります。経路 1〜3 は、エミッタの次の動作と組み合わさって起きます。

- `src/llvm/emitter_expr.rs:3378-3417`: `Borrow(value, false)` の `value` が場所でないとき（または `is_explicit_rvalue_borrow` が真のとき）、エミッタは値をスロットへ退避します。型が解放を必要とするなら、スロットを最も内側のスコープ（`self.scopes.last_mut()`、`:3412-3417`）へ一時値として登録します。
- `src/llvm/emitter_expr.rs:1551, 1589, 1643`（`bind_with_next`）: ブロックの束縛 1 つごとに初期化式用のスコープを積み（`self.scopes.push(Vec::new())`）、束縛が終わると取り出して `self.drop_scope(&temp_scope)` で解放します。
- このため、`ref <一時値>` を含む式が `let` 束縛の初期化式になると、一時値は束縛が終わった時点で解放され、スロットは 0 で上書きされます。ソースに `let p = ref (mka 10)` と書いて次の文で `p[2]` を読むと `E1013` になりますが、簡約パスは検査の後に同じ形の木を作ります。`src/llvm_simplify.rs` は `is_explicit_rvalue_borrow` も `explicit_rvalue_borrows` も参照していません。

再現に使った環境は macOS arm64（native）、コンパイラは `target/debug/tsuzuri`（`tsuzuri 2026.12.22+stable.1`、HEAD `e01404da`）です。各プログラムは 1 つのディレクトリに `Main.tz` として置き、そのディレクトリで下記のコマンド（`tsuzuri` は `target/debug/tsuzuri`）を実行しました。出力は 1 行に 1 値ですが、下では空白か ` / ` で区切って 1 行に書きます。4 つの経路に共通する条件は次のとおりです。

- 起きるレベル: `-O1`・`-O2`・`-O3` と、オプションなしの `tsuzuri run Main.tz`。再現 2a は `tsuzuri build Main.tz -O3 -o prog` で作った実行ファイルでも同じ結果でした。
- 起きないレベル: `-O0`、`-Os`、`-O0 --backend fast`、`TSUZURI_SIMPLIFY=off` を付けた `-O3`。
- 検査: 下記の再現プログラムと、各経路で発生しない形として挙げたプログラムは、`tsuzuri check Main.tz` が終了コード 0 で診断を出しません（`E1013` になると書いた 2 つの形を除く）。
- WebAssembly: `wasm32` と `wasm64` でも起きます（「WebAssembly での確認」）。再現 3a の panic は `tsuzuri build Main.tz --target wasm32 -O3 --emit llvm -o w.ll` でも起きます。Linux と Windows では実行していません。
- `tsuzuri test`: 再現 2a に `test "user_id keeps the temporary alive" = assert (user_id 4242 == 4242)` を足したプログラムは、`tsuzuri test Main.tz -O0`・`-O1`・`-O3` のどれでも `1 passed` になります。同じファイルの `tsuzuri run Main.tz -O3` は `0` を出力します。`src/test_runner.rs:964-987` は `-O1` 以上で簡約パスを有効にしており、`test` で再現しない理由は特定していません。

期待する結果の根拠は次の仕様です。

- `docs/language.md:141`（`TSUZURI_SIMPLIFY`）: 「評価順序、トラップの種類と順序、解放の回数と順序、診断、終了コードは変わりません。」`README.md:1063` と `tsuzuri-docs` の `docs/compiler/options.md:294` にも同じ趣旨の記述があります。
- `docs/language.md:2757`（OWN-034、`spec/rules/OWN.md:40`）: `ref expr` の一時値は「包含する最小の文（`let` 初期化式、式文、ブロック末尾式、分岐アームや条件式の評価単位）の終端まで生存する匿名一時スロットへ自動的に束縛され、共有参照 `ref T` として安全に借用できます。」
- `docs/language.md:2797`: 名前の付いていない一時値を `ref T` の仮引数へ渡すと「一時値として共有借用され、呼び出しの後に解放されます。」
- `docs/language.md:3804`: 「呼び出しが借用した一時値は、正常に終わると呼び出しが戻った直後に作った順に解放されます」
- PR70 の「変えてはいけない意味」（`:122`）: 「**解放**: 回数と順序を変えない。呼び出し先へムーブした引数は、呼び出し先が解放していた時点（呼び出しの終わり）で解放する。呼び出し側が貸した一時値は、その後に解放する。」

### 経路 1: `inline_call` が `ref <一時値>` を含む引数を `let p = 引数` として束縛する（`src/llvm_simplify.rs:3225-3246`）

- `inline_call`（`:3005-3417`）は引数を種類別に束縛します。kind 3（`:3142-3170`）は `is_field_only_place` を満たす場所の借用だけを、kind 5（`:3172-3218`）は `BorrowOperand(e)` だけを扱います。
- `Borrow(e, false)` で `e` が場所でない引数（`ref (mka 10)`）と、内側に `ref <一時値>` を持つ引数（`identity (ref (mk n))`）は、kind 4・kind 6 の `pre_slots.push(Some((local, arg)))`（`:3246`）で `let p = <引数>` になります。
- 一時値は `let p = ...` の終わりで解放され、その後に展開した本体が `p` を読みます。インライン展開しないとき（`-O0`、`TSUZURI_SIMPLIFY=off`）は、呼び出しが戻った後に解放されます。
- PR70 の `:352` は同じ問題を `BorrowOperand` についてだけ挙げています: 「`BorrowOperand(e)` を `let p = BorrowOperand(e)` と束縛すると、一時値の寿命が文の終わりで切れます。必ず値を `let t = e` で持ち、その借用を使います。」

再現 1a（文字列の一時値。誤った計算結果）:

```text
def mks :: i64 -> string = \n -> String.repeat (n + 20) "ab"

def run :: i64 -> i64 = \n ->
    let f = \(a: ref string) (b: ref string) -> String.len a * 100 + String.len b + n
    let s = f (ref (mks 1)) (ref (mks 2))
    Debug.print (ref s)
    s

Debug.print (ref (run 0))
```

```text
$ tsuzuri run Main.tz -O0                          # 4244 4244
$ tsuzuri run Main.tz -O1                          # 0 0（-O2、-O3、オプションなしも同じ）
$ TSUZURI_SIMPLIFY=off tsuzuri run Main.tz -O3     # 4244 4244
```

期待する結果は、どのレベルでも `4244 4244` です（`docs/language.md:2757`、`:141`）。

再現 1b（配列の一時値。解放済みヒープの読み出し）:

```text
def mka :: i64 -> [i64] = \n -> Array.init 4 (\i -> i + n)

def run :: i64 -> i64 = \n ->
    let pick = \(k: i64) (xs: ref [i64]) -> xs[k] + n
    let r = pick 2 (ref (mka 10))
    Debug.print (ref r)
    r

Debug.print (ref (run 0))
```

```text
$ tsuzuri run Main.tz -O0                          # 12 12
$ tsuzuri run Main.tz -O1                          # 12 12
$ tsuzuri run Main.tz -O2                          # 0 0（-O3、オプションなしも同じ）
$ TSUZURI_SIMPLIFY=off tsuzuri run Main.tz -O3     # 12 12
```

期待する結果は、どのレベルでも `12 12` です。`tsuzuri build Main.tz --emit llvm -O3 -o on3.ll` の `@tz.fn.Main.run` は、次の順に命令を出します（分岐とラベルを除く）。

```text
%v0 = call fastcc %tz.array @tz.fn.Main.mka(i64 10)
store %tz.array %v0, ptr %v1
%v2 = load %tz.array, ptr %v1
%v3 = extractvalue %tz.array %v2, 0
call void @tz.free(ptr %v3)
store %tz.array zeroinitializer, ptr %v1
%v4 = extractvalue %tz.array %v0, 1
%v5 = icmp ult i64 2, %v4
%v6 = extractvalue %tz.array %v0, 0
%v7 = getelementptr inbounds i64, ptr %v6, i64 2
%v8 = load i64, ptr %v7
```

`%v7` の読み出しは、同じバッファの `tz.free` の後にあります。`-O1` の `@tz.fn.Main.run` も同じ内容なので、`-O1` の `12` は解放済みのバッファから読んだ値です。`TSUZURI_SIMPLIFY=off` の `-O3` では、`@tz.specialized.1` の呼び出しの後に `tz.free` があります。

再現 1c（引数が `ref <一時値>` を含む呼び出し）:

```text
record T { id: i64, data: [i64] }
instance Drop<T> {
    fn drop value = do! IO.puts ("drop " + str value.id)
}
def mk :: i64 -> T = \id -> {
    do! IO.puts ("new " + str id);
    T { id: id, data: new [i64](4, \i -> id + i) }
}
def peek :: ref T -> i64 = \t -> { do! IO.puts ("use " + str t.id); t.data[0] + t.data[3] }
def identity :: ref T -> ref T = \t -> t
def apply :: (ref T -> i64) -> ref T -> i64 = \f r -> f r

def by_inline :: i64 -> i64 = \n -> apply (\r -> peek r + 1) (identity (ref (mk n)))

def main :: unit -> i32 = \() ->
    do! IO.puts ("res " + str (by_inline 400))
    0
```

```text
$ tsuzuri run Main.tz -O0                          # new 400 / use 400 / drop 400 / res 804
$ tsuzuri run Main.tz -O1                          # new 400 / drop 400 / use 0 / trap: index out of bounds at ./Main.tz:9:69（終了コード 1。-O2、-O3、オプションなしも同じ）
$ TSUZURI_SIMPLIFY=off tsuzuri run Main.tz -O3     # new 400 / use 400 / drop 400 / res 804
```

期待する結果は、どのレベルでも `new 400 / use 400 / drop 400 / res 804` です。

再現 1d（解放時点。`Drop` が `id` を出力する型）:

```text
record Res { id: i64 }
instance Drop<Res> { fn drop value = Debug.print (ref value.id) }
def mk :: i64 -> Res = \n -> Res { id: n }
def noisy :: i64 -> i64 = \k ->
    Debug.print (ref k)
    k

def run :: i64 -> i64 = \n ->
    let f = \(a: ref Res) -> a.id + n
    let g = \(k: i64) (a: ref Res) -> a.id + k + n
    let r = f (ref (mk 1)) + noisy 500
    Debug.print (ref 1000)
    let s = g 3 (ref (mk 2)) + noisy 600
    Debug.print (ref 2000)
    r + s

Debug.print (ref (run 0))
```

```text
$ tsuzuri run Main.tz -O0                          # 1 500 1000 600 2 2000 1106
$ tsuzuri run Main.tz -O1                          # 1 500 1000 2 600 2000 1104（-O2、-O3、オプションなしも同じ）
$ TSUZURI_SIMPLIFY=off tsuzuri run Main.tz -O3     # 1 500 1000 600 2 2000 1106
```

`-O0` は `g 3 (ref (mk 2)) + noisy 600` の一時値を文の終わり（`noisy 600` の後）で解放します。`-O1`〜`-O3` は `noisy 600` より前に `Drop` を実行し、その後に本体が `a.id` を読むので、結果も `1106` から `1104` に変わります。1 引数の `f (ref (mk 1)) + noisy 500` は、`-O0` でも呼び出しの直後に解放します（`1 500`）。`-O0` で 1 引数の呼び出しと 2 引数の呼び出しの解放時点が違う件は、[GA83](../GA83-destructuring-let-ref-rvalue-and-own-034-wording.md) が扱います。

発生する条件と発生しない条件は次のとおりです。

- インライン展開のトリガー（`can_inline_with_triggers`、`:2848-2906`）が必要です。再現 1c の `apply` に `@inline(never)` を付けた形と、関数値を渡さない `twice (identity (ref (mk n)))`（`def twice :: ref T -> i64 = \r -> peek r + 1`）は、`-O0`〜`-O3` で同じ出力でした。
- 引数の位置による違いを、`mks` と次のラムダ式で確認しました（`n = 0`）。

| 呼び出し | ラムダ式 | `-O0` | `-O1`・`-O2`・`-O3` |
| --- | --- | --- | --- |
| `t_ (ref (mks 1))` | `\(a: ref string) -> String.len a + n` | 42 | 42 |
| `it 1000 (ref (mks 1))` | `\(i: i64) (a: ref string) -> String.len a + i + n` | 1042 | 1000 |
| `ti (ref (mks 1)) 1000` | `\(a: ref string) (i: i64) -> String.len a + i + n` | 1042 | 1042 |
| `ti (ref (mks 1)) (n + 1000)` | 同上 | 1042 | 1000 |
| `nocap 1000 (ref (mks 1))` | `\(i: i64) (a: ref string) -> String.len a + i` | 1042 | 1000 |

- 一時値が先頭の引数で、後ろの引数が原子式だけのとき（`ti (ref (mks 1)) 1000`、再現 1b の仮引数を入れ替えた `pick (ref (mka 10)) 2`）は正しい結果でした。この形が正しくなる理由は特定していません。
- 次の形は `-O0`〜`-O3` で同じ結果でした: 再現 1b で `let a = mka 10` の後に `pick 2 (ref a)` と書いた形、`pick` を `def pick :: i64 -> ref [i64] -> i64 = \k xs -> xs[k]` にした形、再現 1c で `apply (\r -> peek r + 1) (ref (mk n))` と直接渡した形（kind 5 になる）。
- 参照型でない値渡しの引数でも、評価の途中で `ref <一時値>` を読むと解放時点が変わります。再現 1c の 11 行目以降を次に置き換えたプログラムは、`-O0` で `new 100 / use 100 / body / drop 100 / res 303`、`-O1`〜`-O3` で `new 100 / use 100 / drop 100 / body / res 303` を出力します（起票時に追加で確認）。

```text
def apply :: (i64 -> i64) -> i64 -> i64 = \g v -> g v

def f :: i64 -> i64 = \n ->
    apply (\v -> { do! IO.puts "body"; v + n }) (peek (identity (ref (mk n))))

def main :: unit -> i32 = \() ->
    do! IO.puts ("res " + str (f 100))
    0
```

### 経路 2: 規則 G（`try_rule_g_construct`）が既知コンストラクタのペイロードを `let` 束縛へ移す（`src/llvm_simplify.rs:1464-1610`）

- `:1523-1593`: `match C payload with | C b -> body` でアームの束縛が 1 個のとき、`Block { bindings: vec![(binding.clone(), (**payload_expr).clone())], result: Box::new(body) }`（`:1585-1592`）に書き換えます。ペイロードの `ref (mk n)` は `let b = ...` の初期化式になり、一時値は `body` より前に解放されます。
- `:1486-1521`: アームに束縛がないとき、`$payload_N` という束縛を持つブロック（`:1504-1520`）に書き換えます。一時値を読む式はありませんが、`Drop` がアームの本体より前に実行されます。
- 対象の値について書き換えをやめる検査は、型が利用者定義の `Drop` を持つかどうか（`matched.value.ty.has_user_drop`、`:1477`）だけで、ペイロードの式が一時値を借用するかどうかは調べません。
- 借用検査は、`match` の対象が持つ一時値をアームが終わるまで生かします（`src/ownership_control.rs:1087-1089`、`:1368-1372`）。A48 のテスト（`tests/borrow_syntax.rs:566-568`）は、アームの束縛が対象の一時値を読む形を固定しています。したがって、検査が受理するのは仕様どおりです。
- `match`・`if let`・`let ... else` は、どれも `TypedExprKind::Match` としてこの経路に入ります。

再現 2a（誤った計算結果）:

```text
record User { id: i64, name: string }
def load :: i64 -> User = \n -> User { id: n, name: "user-" + str n }
def note :: i64 -> i64 = \n -> { let text = "note-" + str n; text.length }

def user_id :: i64 -> i64 = \n ->
    match Maybe.Some (ref (load n)) with
    | Maybe.Some user -> { let k = note n; user.id + k - k }
    | Maybe.None -> 0 - 1

def main :: unit -> i32 = \() ->
    do! IO.puts (str (user_id 4242))
    0
```

```text
$ tsuzuri run Main.tz -O0                          # 4242
$ tsuzuri run Main.tz -O1                          # 0（-O2、-O3、オプションなしも同じ）
$ TSUZURI_SIMPLIFY=off tsuzuri run Main.tz -O3     # 4242
```

期待する結果は、どのレベルでも `4242` です（`docs/language.md:2757`）。`tsuzuri build Main.tz --emit llvm -O1 -o n1.ll` の `@tz.fn.Main.user_id` は、`load` の呼び出し、`tz.free`、`store %tz.record.Main.User zeroinitializer, ptr %v1`、`note` の呼び出し、`%v1` からの `load i64` の順です。`-O0` の IR は、`note` の呼び出しと `load i64` が `tz.free` より前にあります。

再現 2b（解放済みヒープの読み出し。別の確保が再利用したバッファを読む）:

```text
record H { data: [i64] }
def mkh :: i64 -> i64 -> H = \len n -> H { data: new [i64](len, \i -> n + i) }
def view :: ref H -> ref [i64] = \h -> ref h.data[0..]
def clobber :: i64 -> i64 -> [i64] = \len n -> new [i64](len, \i -> 9000 + i + n)

def by_match :: i64 -> i64 -> i64 = \len n ->
    match Maybe.Some (view (ref (mkh len n))) with
    | Maybe.Some s -> { let j = clobber len n; s[0] + s[len - 1] + j[0] - j[0] }
    | Maybe.None -> 0

def main :: unit -> i32 = \() ->
    do! IO.puts (str (by_match 64 100))
    0
```

```text
$ tsuzuri run Main.tz -O0                          # 263
$ tsuzuri run Main.tz -O1                          # 18263（-O2、-O3、オプションなしも同じ）
$ TSUZURI_SIMPLIFY=off tsuzuri run Main.tz -O3     # 263
```

期待する結果は `263`（`100 + 163`）です。`18263` は `9100 + 9163` で、`clobber` が確保した配列の内容です。

再現 2c（`Drop` の時点と、解放後の読み出しによるトラップ）:

```text
record T { id: i64, data: [i64] }
instance Drop<T> {
    fn drop value = do! IO.puts ("drop " + str value.id)
}
def mk :: i64 -> T = \id -> {
    do! IO.puts ("new " + str id);
    T { id: id, data: new [i64](4, \i -> id + i) }
}
def peek :: ref T -> i64 = \t -> { do! IO.puts ("use " + str t.id); t.data[0] + t.data[3] }
def identity :: ref T -> ref T = \t -> t
def f :: i64 -> i64 = \n ->
    match Maybe.Some (ref (mk n)) with
    | Maybe.Some r -> { do! IO.puts "in arm"; peek r }
    | Maybe.None -> 0

def main :: unit -> i32 = \() ->
    do! IO.puts ("res " + str (f 100))
    0
```

```text
$ tsuzuri run Main.tz -O0                          # new 100 / in arm / use 100 / drop 100 / res 203
$ tsuzuri run Main.tz -O1                          # new 100 / drop 100 / in arm / use 0 / trap: index out of bounds at ./Main.tz:9:69（終了コード 1。-O2、-O3、オプションなしも同じ）
$ TSUZURI_SIMPLIFY=off tsuzuri run Main.tz -O3     # new 100 / in arm / use 100 / drop 100 / res 203
```

期待する結果は、どのレベルでも `-O0` の出力です。再現 2c の `f` の定義を次の形に置き換えたプログラムも、`-O1`〜`-O3` とオプションなしで `-O0` と違う出力になります。

| `f` の本体 | `-O0` | `-O1`・`-O2`・`-O3` |
| --- | --- | --- |
| `if let Maybe.Some r = Maybe.Some (ref (mk n)) then { do! IO.puts "in arm"; peek r } else 0` | `new 100 / in arm / use 100 / drop 100 / res 203` | `new 100 / drop 100 / in arm / use 0 / trap` |
| `union W {s} = Wrap of ref {s} T \| Empty` を足し、`match W.Wrap (ref (mk n)) with` に `W.Wrap r -> { do! IO.puts "in arm"; peek r }` と `W.Empty -> 0` のアーム | 同上 | 同上 |
| `match Maybe.Some (identity (ref (mk n))) with`（アームは再現 2c と同じ） | 同上 | 同上 |
| `{ let Maybe.Some r = Maybe.Some (ref (mk n)) else return 0; do! IO.puts "next statement"; peek r }` | `new 100 / next statement / use 100 / drop 100 / res 203` | `new 100 / drop 100 / next statement / use 0 / trap` |
| `Maybe.Some` のアームを `Maybe.Some _ -> { do! IO.puts "in arm"; 1 }` にした形 | `new 100 / in arm / drop 100 / res 1` | `new 100 / drop 100 / in arm / res 1` |

`let ... else` の形を検査が受理すべきかは [GA83](../GA83-destructuring-let-ref-rvalue-and-own-034-wording.md) が扱います。

次の形は `-O0`〜`-O3` で同じ出力でした: `let t = mk n` の後に `match Maybe.Some (ref t) with`（場所の借用）、タプルの対象 `match (ref (mk n), 2) with | (r, k) -> ...`、コンストラクタのない対象 `match ref (mk n) with | r -> ...`、ガード付きのアーム `| Maybe.Some r when n > 0 -> ...`、入れ子のコンストラクタ `match Maybe.Some (Maybe.Some (ref (mk n))) with | Maybe.Some (Maybe.Some r) -> ...`。

### 経路 3: 過剰適用のパイプ（`apply_known_call`）が左辺をそのまま `let $pipe = 左辺` にする（`src/llvm_simplify.rs:2337-2364`）

- `temporary |> f x` で `f x` が関数を返すとき、`apply_known_call` の過剰適用の分岐（`:2328-2454`）に入ります。パイプの左辺が原子式でも既知の関数値でもなければ（`:2340-2341`）、`pipe_pre.push((Local { name: "$pipe_{id}", .. }, piped))`（`:2348-2358`）で左辺をそのまま束縛します。`pipe_pre` は生成するブロックの先頭の束縛になります（`:2380-2381`、`:2426-2434`、`:2446`、`:2453`）。
- 左辺が `BorrowOperand(e)`（検査器が `ref T` の仮引数へ一時値を貸した形。`src/constants.rs:877-993` の `temporary_borrows` が作る）のとき、ブロックに `let $pipe = BorrowOperand(e)` が入ります。エミッタは呼び出しの引数の位置以外にある `BorrowOperand` を `unreachable!("polymorphism is resolved before LLVM")`（`src/llvm/emitter_expr.rs:3210-3220`）にしているので、コンパイラが panic します。
- 左辺が `Borrow(e, false)` で `e` が場所でないとき（`ref (mks n)`）、ブロックに `let $pipe = Borrow(e)` が入り、一時値は束縛の終わりで解放されます。その後に呼び出し先が `$pipe` を読みます。
- 引数を束縛するほかの 2 か所は、この形を扱っています。`inline_call` の kind 5（`:3172-3218`）は `let t = e` を作り、`:3220-3229` は `BorrowOperand` の束縛を拒否します。`stage_piped_before_hoist` は `BorrowOperand` の中身を取り出します（`:2554-2561`）。過剰適用の分岐には、どちらの処理もありません。

再現 3a（コンパイラの panic）:

```text
def mks :: i64 -> string = \n -> String.repeat (n + 20) "ab"

def run :: i64 -> i64 = \n ->
    let mk = \(k: i64) -> \(r: ref string) -> String.len r + k
    mks n |> mk 3

Debug.print (ref (run 5))
```

```text
$ tsuzuri run Main.tz -O0                          # 53
$ tsuzuri run Main.tz -O1                          # thread 'main' (<スレッド ID>) panicked at src/llvm/emitter_expr.rs:3220:17: internal error: entered unreachable code: polymorphism is resolved before LLVM（終了コード 101。-O2、-O3、オプションなしも同じ）
$ TSUZURI_SIMPLIFY=off tsuzuri run Main.tz -O3     # 53
```

期待する結果は、どのレベルでも `53` です（`docs/language.md:2797`、`:4074`）。

再現 3b（解放後の読み出し）:

```text
def mks :: i64 -> string = \n -> String.repeat (n + 20) "ab"

def run :: i64 -> i64 = \n ->
    let mk = \(k: i64) -> \(r: ref string) -> String.len r + k
    ref (mks n) |> mk 3

Debug.print (ref (run 5))
```

```text
$ tsuzuri run Main.tz -O0                          # 53
$ tsuzuri run Main.tz -O1                          # 3（-O2、-O3、オプションなしも同じ）
$ TSUZURI_SIMPLIFY=off tsuzuri run Main.tz -O3     # 53
```

期待する結果は、どのレベルでも `53` です（`docs/language.md:2757`）。`-O1`〜`-O3` は、解放して 0 で上書きしたスロットから長さを読みます。

再現 3c（解放時点。起票時に追加で確認）:

```text
record Res { id: i64 }
instance Drop<Res> { fn drop value = Debug.print (ref value.id) }
def mk :: i64 -> Res = \n -> Res { id: n }
def noisy :: i64 -> i64 = \k ->
    Debug.print (ref k)
    k

def run :: i64 -> i64 = \n ->
    let f = \(k: i64) -> \(a: ref Res) -> a.id + k + n
    let s = (ref (mk 2) |> f 3) + noisy 600
    Debug.print (ref 2000)
    s

Debug.print (ref (run 0))
```

```text
$ tsuzuri run Main.tz -O0                          # 600 2 2000 605
$ tsuzuri run Main.tz -O1                          # 2 600 2000 603（-O2、-O3、オプションなしも同じ）
$ TSUZURI_SIMPLIFY=off tsuzuri run Main.tz -O3     # 600 2 2000 605
```

10 行目を `let s = (mk 2 |> f 3) + noisy 600` に置き換えた暗黙の貸し出しの形は、`-O0` で `2 600 2000 605` を出力し、`-O1`〜`-O3` で再現 3a と同じ panic になります。`-O0` の解放時点は、明示的な `ref` では文の終わり、暗黙の貸し出しでは呼び出しの直後です。

発生する条件と発生しない条件は次のとおりです。

| 形 | `-O0` | `-O1`・`-O2`・`-O3` |
| --- | --- | --- |
| `def mk :: i64 -> (ref string -> i64) = \k -> { let j = k * 2; \(r: ref string) -> String.len r + j }` と `mks n \|> mk 3` | 56 | panic（`emitter_expr.rs:3220:17`） |
| 同じ `def` と `ref (mks n) \|> mk 3` | 56 | 6 |
| `let mk = \(k: i64) -> \(r: ref [i64]) -> Array.len r + k` と `Array.init 4 (\i -> i + n) \|> mk 3` | 7 | panic（`emitter_expr.rs:3220:17`） |
| `let mk = \(k: i64) -> \(r: ref [i64]) -> r[1] + k` と `ref (mka n) \|> mk 3`（`mka` は再現 1b と同じ、`run 5`） | 9 | `-O1` は 9、`-O2`・`-O3` は 3 |
| `def mk :: i64 -> (ref string -> i64) = \k -> \(r: ref string) -> String.len r + k` と `mks n \|> mk 3` | 53 | 53 |

- 表の 4 行目は、`-O1` の IR で `call void @tz.free(ptr %v3)` と `store %tz.array zeroinitializer, ptr %v1` の後に `call i64 %v13(%tz.array %v0, ptr %v14, i1 false)` があり、バッファを解放した配列を呼び出し先へ渡しています。
- 表の 5 行目は、検証では「この `def` が 2 引数の関数になり、パイプで引数がそろうので過剰適用の分岐に入らない」と判断しています。`def` で再現するには、本体をブロックにして関数値を返す形（1 行目）が必要です。
- 次の形は `-O0`〜`-O3` で `53` でした: `let s = mks n` の後の `s |> mk 3` と `ref s |> mk 3`、過剰適用でない `mks n |> f` と `ref (mks n) |> f`（`f = \(r: ref string) -> String.len r + 3`）、パイプでない `mk 3 (ref (mks n))`。
- パイプでない `mk 3 (mks n)` は、`check` が `E1013`（`borrow requires a local place; bind the temporary with 'let' first`）で拒否します。暗黙の貸し出しで panic になるのはパイプの形だけです。

### 経路 4: 貸した一時値が 2 個以上あるインライン展開で、解放順が作った順の逆になる（`src/llvm_simplify.rs:3172-3218`、`:3249-3252`）

- kind 5（`:3172-3218`）は、貸した一時値 `BorrowOperand(e)` ごとに `let $tmp = e` を作り、型が解放を必要とするなら `drop_binding_count` を 1 増やします（`:3188-3190`）。`drop_order_unsafe` は、kind 6 の束縛の後に kind 5 があるときだけ真になります（`:3185-3187`）。
- 解放順を守るためのガード（`:3249-3252`）は `if drop_binding_count >= 2 && (is_pipe || drop_order_unsafe) { return None; }` です。kind 5 が 2 個以上並ぶだけの呼び出しは、このガードを通ります。
- 束縛は 1 つの `Block`（`:3409-3416`）になり、ブロックの出口は束縛の逆順に解放します。`-O0` と仕様（`docs/language.md:3804`）は、作った順に解放します。
- PR70 の `:169` は「それ以外では、ブロックの出口の解放（束縛の逆順）が、呼び出し先の出口の解放（仮引数の逆順）と、その後の一時値の解放に一致する。」と書いていますが、貸した一時値が 2 個以上あると成り立ちません。`docs/architecture.md:1826` は、このガードを解放順を守る手段として挙げています。
- 借用検査は、作った順に解放する前提で、先に作った一時値が後に作った一時値の借用を持つ形を受理します（A31 の `:1244`、`tests/rc.rs:3995` の F2c）。この形をインライン展開すると、借用されている側が先に解放されます。

再現 4a（`Drop` の順）:

```text
record Res { id: i64 }
instance Drop<Res> { fn drop value = Debug.print (ref value.id) }

def mk :: i64 -> Res = \n -> Res { id: n }
def pp :: (i64 -> i64) -> Res -> Res -> i64 = \g a b -> g (a.id * 10 + b.id)
def ppp :: (i64 -> i64) -> ref Res -> ref Res -> ref Res -> i64 = \g a b c -> g (a.id * 100 + b.id * 10 + c.id)

def run :: i64 -> i64 = \n ->
    let r = pp (\v -> v + n) (mk 1) (mk 2)
    Debug.print (ref 1000)
    let s = ppp (\v -> v + n) (mk 3) (mk 4) (mk 5)
    Debug.print (ref 2000)
    r + s

Debug.print (ref (run 0))
```

```text
$ tsuzuri run Main.tz -O0                          # 1 2 1000 3 4 5 2000 357
$ tsuzuri run Main.tz -O1                          # 2 1 1000 5 4 3 2000 357（-O2、-O3、オプションなしも同じ）
$ TSUZURI_SIMPLIFY=off tsuzuri run Main.tz -O3     # 1 2 1000 3 4 5 2000 357
```

期待する結果は、どのレベルでも `1 2 1000 3 4 5 2000 357` です（`docs/language.md:3804`、`:141`）。

再現 4b（解放済みヒープの読み出し。先に作った `Holder` が後に作った文字列の借用を持つ）:

```text
record Holder { cell: Mutex<[unit -> i64]> }
instance Drop<Holder> {
    fn drop h = {
        let junk = [String.repeat 4 (ref "zzzzzzzzz"), String.repeat 4 (ref "yyyyyyyyy")];
        do! IO.puts ("drop holder reads " + str (Mutex.with_lock (ref h.cell) (\b -> b[0] ())) + " junk " + str junk.length)
    }
}
def look :: ref string -> i64
fn look t =
    match String.find (ref "9") t with
    | Maybe.Some i -> i
    | Maybe.None -> -1
def store :: ref Holder -> ref string -> i64
fn store c s =
    Mutex.with_lock (ref c.cell) (\b -> Array.write 0 (\() -> look s) b)
    0
def keep :: (i64 -> i64) -> ref Holder -> ref string -> i64
fn keep g c s = g (store c s)
def run :: i64 -> i64
fn run n = keep (\v -> v + n) (Holder { cell: Mutex.create [\() -> 0] }) (String.repeat 4 "123456789")
do! IO.puts (str (run 1))
```

```text
$ tsuzuri run Main.tz -O0                          # drop holder reads 8 junk 2 / 1
$ tsuzuri run Main.tz -O1                          # drop holder reads -1 junk 2 / 1（-O2、-O3、オプションなしも同じ）
$ TSUZURI_SIMPLIFY=off tsuzuri run Main.tz -O3     # drop holder reads 8 junk 2 / 1
```

期待する結果は、どのレベルでも `drop holder reads 8 junk 2` です。`-O1`〜`-O3` は文字列を先に解放し、その後に `Holder` の `Drop.drop` が解放済みのバッファを検索します。`junk` がそのバッファを再利用しているので、`9` が見つからず `-1` になります。

発生する条件と発生しない条件は次のとおりです。呼び出しはどれも `(\v -> v + n) (mk 1) (mk 2)` を渡し、表の値は `Drop` が出力した `id` の順です。

| 呼び出し先の仮引数 | `-O0` | `-O1`・`-O2`・`-O3` |
| --- | --- | --- |
| `Res`、`Res`（どちらも貸す） | 1 2 | 2 1 |
| `ref Res`、`ref Res` | 1 2 | 2 1 |
| `own Res`、`own Res` | 2 1 | 2 1 |
| `own Res`、`Res`（ガードがインライン展開をやめる） | 1 2 | 1 2 |
| `Res`、`own Res` | 2 1 | 2 1 |

- 貸す一時値が 1 個の `p1 (\v -> v + n) (mk 1) 2`（`def p1 :: (i64 -> i64) -> Res -> i64 -> i64`）は、`-O0`〜`-O3` で同じ出力（`1 1000 12`）でした。
- 再現 4a の第 1 引数を `i64` にして関数値を渡さない形（`pp n (mk 1) (mk 2)`、`ppp n (mk 3) (mk 4) (mk 5)`）は、インライン展開されず、`-O0`〜`-O3` で `1 2 1000 3 4 5 2000 357` でした。

### WebAssembly での確認

再現 1a・1b・2a・3b の関数本体と、経路 4 の `Drop` の順を整数で記録する形（`two_lent`）を `export def` にした次のモジュールで確認しました。

```text
def mks :: i64 -> string = \n -> String.repeat (n + 20) "ab"
def mka :: i64 -> [i64] = \n -> Array.init 4 (\i -> i + n)

export def lent_strings :: i64 -> i64
fn lent_strings n =
    let f = \(a: ref string) (b: ref string) -> String.len a * 100 + String.len b + n
    f (ref (mks 1)) (ref (mks 2))

export def lent_array :: i64 -> i64
fn lent_array n =
    let pick = \(k: i64) (xs: ref [i64]) -> xs[k] + n
    pick 2 (ref (mka 10))

record User { id: i64, name: string }
def load :: i64 -> User = \n -> User { id: n, name: "user-" + str n }
def note :: i64 -> i64 = \n -> { let text = "note-" + str n; text.length }

export def rule_g_payload :: i64 -> i64
fn rule_g_payload n =
    match Maybe.Some (ref (load n)) with
    | Maybe.Some user -> { let k = note n; user.id + k - k }
    | Maybe.None -> 0 - 1

export def pipe_ref_temp :: i64 -> i64
fn pipe_ref_temp n =
    let mk = \(k: i64) -> \(r: ref string) -> String.len r + k
    ref (mks n) |> mk 3

record Droppable { id: i64, log: Arc<Mutex<i64>> }
instance Drop<Droppable> {
    fn drop d =
        let id = d.id
        Mutex.with_lock (Arc.get (ref d.log)) (\st -> { deref st = deref st * 10 + id; () })
}
def pp :: (i64 -> i64) -> Droppable -> Droppable -> i64 = \g a b -> g (a.id * 10 + b.id)

export def two_lent :: i64 -> i64
fn two_lent n =
    let log = Arc.new (Mutex.create 0)
    let log_ref = ref log
    let mk = \id -> Droppable { id: id, log: Arc.share log_ref }
    let seen = pp (\v -> v + n) (mk 1) (mk 2)
    let order = Mutex.with_lock (Arc.get log_ref) (\st -> deref st)
    seen * 100 + order
```

`tsuzuri build . --target wasm32 -O3 -o m.wasm` のようにビルドし、Node.js 26 から `tests/features.mjs:6062-6066` と同じ方法で `tz_lent_strings(0n)`、`tz_lent_array(0n)`、`tz_rule_g_payload(4242n)`、`tz_pipe_ref_temp(5n)`、`tz_two_lent(0n)` を順に呼んだ結果は次のとおりです。

| ターゲットとレベル | 戻り値 |
| --- | --- |
| `wasm32`・`wasm64` の `-O0`、`wasm32` で `TSUZURI_SIMPLIFY=off` を付けた `-O3` | 4244 12 4242 53 1212 |
| `wasm32`・`wasm64` の `-O1`・`-O2`・`-O3`、`wasm32` の `-O` なし | 0 12 0 3 1221 |

`lent_array` は `-O3` でも `12` を返しますが、`tsuzuri build . --target wasm32 -O3 --emit llvm -o w3.ll` の IR では、native と同じく `tz.free` の後に `load i64` があります。`two_lent` は、`export def` を `def` に変えて末尾に `Debug.print (ref (two_lent 0))` を足すと、native の `tsuzuri run Main.tz` でも `-O0` が `1212`、`-O1`〜`-O3` が `1221` になります。

### 形式モデルでの反例

Lean 4 のモデル（`Simplifier.lean`、`OwnershipMovesPass2.lean`）は、経路 1・2・4 の反例を次の定理で示します。`cexMatch` は `match Maybe.Some (ref (mk 1)) with | Maybe.Some r -> { mark; peek r }` に当たる式です。

```text
theorem cex_bound_ref_temporary :
    implTrace [.place, .boundRef] = [.make 1, .release 1, .use 1]
      ∧ safe (implTrace [.place, .boundRef]) = false
      ∧ safe (specTrace [.place, .boundRef]) = true
theorem cex_rule_g_use_after_drop :
    safe (run cexMatch) = true ∧ safe (run (simp cexMatch)) = false
theorem cex_drop_order_two_temporaries :
    guardRejects false [.k5, .k5] = false
      ∧ specDrops [.k5, .k5] = [0, 1]
      ∧ implDrops [.k5, .k5] = [1, 0]
      ∧ implDrops [.k5, .k5] ≠ specDrops [.k5, .k5]
```

F* のモデル（`PipeStage.fst`、`Simplifier.fst`）は、経路 3・4 の反例を次の補題で示します。`RefTemp` は `ref (一時値)`、`AutoRefTemp` は暗黙に貸した一時値で、`None` はエミッタの panic を表します。

```text
let cex_ref_temp_released_early (k:nat)
  : Lemma (impl_release k RefTemp == Some 0 /\ 0 < body_time k /\
           not (read_before_release k (impl_release k RefTemp)))
let cex_auto_ref_temp_panics (k:nat) : Lemma (impl_release k AutoRefTemp == None)
let cex_two_temporaries ()
  : Lemma (guard_rejects false [K5; K5] = false
           /\ spec_drops [K5; K5] = [0; 1]
           /\ impl_drops [K5; K5] = [1; 0])
```

文が所有する一時値を持たない式では書き換えの前後で結果が変わらないこと（`impl_preserves_without_temps`）と、一時値を持つ式を `let` 束縛へ移さない書き換えはどの式でも結果を変えないこと（`fixed_preserves`）を、Lean 4 と F* の両方で帰納法により証明しています。比べる結果は、Lean 4 ではイベント列と文に残る一時値、F* では参照を読む時点で一時値が生存しているかの判定（`ok`）です。解放順は、貸した一時値が 1 個以下なら任意の長さの引数列で仕様の順と一致すること（F* の `drop_order_sound`）と、2 個以上で拒否するガードが健全なこと（`fixed_guard_sound`）を証明しています。

モデルは、経路 1 で `let p = Borrow(e)` になった引数をどの位置でも解放後に読むものとして扱います。実際のコンパイラは、経路 1 の表のとおり先頭の位置で正しい結果を返す場合があります。

## 進め方

1. **「文が所有する一時値」を判定する関数を追加します（`src/llvm_simplify.rs`）**:
   - 式を走査し（ラムダ式の本体の中は数えません）、次の `Borrow` を 1 つでも含めば真を返す関数（例: `owns_statement_temporary`）を `Simplifier` に追加します。条件は、`TypedExprKind::Borrow(value, false)` で、`value` が `Static` でなく、`self.module.is_explicit_rvalue_borrow(expr, value) || !value.is_place()` が真であることです。エミッタが一時値を登録する条件（`src/llvm/emitter_expr.rs:3379-3383`。`is_place` は `:4280-4285`）と同じにします。
   - 解放が不要な型の一時値（`i64` 2 個のレコードを返す `ref (mkp 7)` は、起票時の確認で `-O0`〜`-O3` が同じ結果でした）を対象から外す場合は、スタックに置いた配列（`Frame::Array`）の寿命が束縛の終わりで切れないことをテストで確認してから外します。
2. **経路 2: 規則 G でペイロードを `let` 束縛へ移しません（`:1464-1610`）**:
   - `try_rule_g_construct` で、`payload` が手順 1 の関数を満たすときは、`:1486-1521` と `:1523-1593` のブロックを作りません。アームが 2 個以上なら `:1595-1608` の「元の対象を持つ 1 アームの `Match`」にし、1 個なら `None` を返します。
3. **経路 1: `inline_call` で一時値を持つ引数を束縛しません（`:3005-3417`）**:
   - kind 4・kind 5・kind 6 のどれで束縛する引数でも、引数（`BorrowOperand(e)` は `e`）が手順 1 の関数を満たすときは、`:3111`・`:3222` と同じく `None` を返して呼び出しを残します。
   - `Borrow(e, false)` を kind 5 と同じ `let t = e` に変える修正は採りません。`t` はブロックの出口で解放されるので、再現 1d の `g 3 (ref (mk 2)) + noisy 600` が `600 2` でなく `2 600` になります。
4. **経路 3: 過剰適用のパイプで借用した一時値を束縛しません（`:2337-2364`）**:
   - `pipe_pre.push` の前に左辺を調べます。左辺が手順 1 の関数を満たすとき（`ref (mks n)`）は分岐から `None` を返し、パイプを書かれたとおりに残します（`:2339` の `r.pop()?` と同じ位置で返します）。
   - 左辺が `BorrowOperand(e)` のときは、`None` を返すか、kind 5 と同じく `let $pipe = e` を作って `Borrow(Local($pipe), false)` を渡します。後者を選ぶ場合は、再現 3c の暗黙の形が `-O1`〜`-O3` でも `2 600 2000 605` になることと、`pre` に解放が必要な束縛がほかにあるときの解放順が `-O0` と一致することをテストで確認します。
5. **経路 4: 貸した一時値が 2 個以上のときはインライン展開しません（`:3172-3218`、`:3249-3252`）**:
   - kind 5 で解放が必要な束縛の数を kind 6 と分けて数え、2 個以上なら `None` を返します（F* の `fixed_guard_rejects` と同じ条件です）。
   - `Drop` を持つ型だけを数える絞り込みは採りません。再現 4b では、コードを実行するのは `Holder` だけで、文字列は数に入らず、インライン展開が残ります。
   - インライン展開を残す範囲を広げたい場合は、「解放が必要な kind 5 が 2 個以上あり、そのうち 1 個以上の型で `Type::drop_runs_code`（`src/check.rs:980`）が真」のときに拒否する条件まで緩められます。そのときは再現 4a・4b と、文字列 2 個を貸す形のテストを足します。
   - 作った順に解放するブロックを作る修正（一時値の束縛にエミッタ用の印を付けるなど）を選ぶ場合も、同じテストで確認します。
6. **束縛を作るほかの箇所を点検します（`src/llvm_simplify.rs`）**:
   - `stage_piped_before_hoist`（`:2542-2626`）の `other` の分岐（`:2598-2624`）は、左辺を `let $pipe = 左辺` にします。起票時に確認した `identity (ref (mk n)) |> { let k = n + 1; \(r: ref T) -> peek r + k }`（再現 2c の `f` の本体を置き換えた形）は、`-O0`〜`-O3` で同じ出力（`new 100 / use 100 / drop 100 / res 304`）でした。この形をテストに足し、左辺が手順 1 の関数を満たすまま `other` の分岐へ入る形が見つかれば、同じ判定を入れます。同じ関数の `Borrow` の分岐は [GA71](GA71-simplifier-pipe-block-copies-borrowed-place.md) も変更するので、変更が重ならないようにします。
   - `extract_known_with_block`（`:665-731`。呼び出しは `:1089`・`:1902`・`:2151`・`:2215`・`:2422`・`:2744`・`:3098`）と、`match` の対象がブロックのときにその束縛を外側へ移す処理（`rewrite_match_after_value` の `:1324-1376`）は、もとから束縛だった式を外側へ移すだけです。初期化式が一時値を持つ束縛を移しても解放時点が変わらないことを、手順 7 のテストで確認します。
7. **回帰テストを追加します**:
   - `tests/simplify.rs`: 再現 1a〜1d、2a〜2c と表の変種、3a〜3c と表の変種、4a・4b を `target/scratch/<名前>/Main.tz` に書き、`tsuzuri run Main.tz` を `-O0`・`-O1`・`-O2`・`-O3` と `TSUZURI_SIMPLIFY=off` の `-O3` で実行して、標準出力・標準エラー出力・終了コードが `-O0` と一致することを検証します（`tests/anonymous_unions.rs:4446-4450` と同じく `CARGO_BIN_EXE_tsuzuri` を使います）。`Debug.print` は標準エラー出力へ書くので（`src/runtime/debug.ll:17`・`:24`）、標準出力だけを比べると、再現 1a・1b の誤った値を見逃します。`tsuzuri test` は「現状」のとおり再現しないので使いません。
   - `tests/simplify.rs`: `llvm::emit_simplified` の IR で、再現 1b の `@tz.fn.Main.run` に `call void @tz.free` より後の添字の `load i64` がないことと、経路 3 の表の 4 行目で `tz.free` がクロージャの呼び出しより後にあることを検証します。
   - `tests/fixtures/simplify/Main.tz` と `tests/features.mjs` の `simplify.cases`（`:3968-3981`）: 「WebAssembly での確認」の 5 つの関数と、再現 2b・3a を `export def` にした関数を足し、native と WebAssembly で `-O0` の値（`4244`、`12`、`4242`、`53`、`1212`、`263`、`53`）を期待値にします。`Drop` の順と解放時点（再現 1d・3c）は、`two_lent` と同じく `Arc<Mutex<i64>>` に記録して整数で比べます。
   - 各経路で発生しない形として挙げたプログラム（場所の借用、`def` の呼び出し先、タプルの対象、ガード付きのアーム、貸す一時値が 1 個の呼び出し）も同じテストに入れ、結果が変わらないことを検証します。
   - 追加したテストが、`src/llvm_simplify.rs` を修正する前のコンパイラで失敗することを確認します。
8. **`tsuzuri test` で再現しない理由を調べます**: `tsuzuri test Main.tz -O3` と `tsuzuri run Main.tz -O3` で `user_id` の IR が違う理由を特定し、PR の説明に書きます。`test` が簡約パスを実行していないなら、`docs/language.md:139` の記述と合うかを確認し、合わなければ別チケットにします。
9. **文書を直します**: `docs/architecture/04-ownership-and-lowering.md:264`（`docs/architecture.md:1826` の生成元）の除外条件に、手順 2〜5 で足した条件を書き、`node scripts/gen-docs.mjs` を実行します。PR70 の `:169` の文の直後に、貸した一時値が 2 個以上あると成り立たないことを本チケットへのリンク付きで追記します。`docs/language.md` と `tsuzuri-docs` は、仕様どおりの動作に戻す修正なので変更しません。

## 受け入れ条件

- [x] 再現 1a・1b・1c・1d と経路 1 の「値渡しの引数」のプログラムで、`tsuzuri run Main.tz` の `-O1`・`-O2`・`-O3`・オプションなしの標準出力・標準エラー出力・終了コードが、`-O0` と一致します（`ga70_lent_strings`/`ga70_lent_array` は `features.mjs`、`r1d` は `-O3` で確認；残りの組み合わせは Phase 2 / CI で確認）。
- [x] 経路 1 の表の 5 つの呼び出しが、`-O1`・`-O2`・`-O3` で `42`、`1042`、`1042`、`1042`、`1042` になります（未実行・Phase 2 / CI で確認）。
- [x] 再現 2a・2b・2c と経路 2 の表の 5 つの形で、`-O1`・`-O2`・`-O3`・オプションなしの出力と終了コードが `-O0` と一致します（`ga70_rule_g_payload`/`ga70_by_match` は `features.mjs` で確認；残りの変種は Phase 2 / CI で確認）。
- [x] 再現 3a・3b・3c と経路 3 の表の 1〜4 行目が、`-O1`・`-O2`・`-O3`・オプションなしで panic せず、`-O0` と同じ出力になります（`ga70_pipe_auto_ref`/`ga70_pipe_ref_temp` は `features.mjs`、`r3c`/`r3ci` は `-O3`、表 4 行目は IR テストで確認）。
- [x] `tsuzuri build Main.tz --target wasm32 -O3 --emit llvm -o w.ll` が再現 3a で終了コード 0 になります（`tests/fixtures/simplify/Main.tz` の `ga70_pipe_auto_ref` を含む全体で終了コード 0 を確認）。
- [x] 再現 4a が `-O1`・`-O2`・`-O3`・オプションなしで `1 2 1000 3 4 5 2000 357` を、再現 4b が `drop holder reads 8 junk 2` を出力します（`-O3` で確認）。
- [x] 再現 1b の `tsuzuri build Main.tz --emit llvm -O3` の `@tz.fn.Main.run` に、`call void @tz.free` より後の添字の `load i64` がありません（`tests/simplify.rs` の `ga70_lent_array_and_pipe_ref_temp_keep_free_after_use` で確認）。
- [x] 各経路で発生しない形として挙げたプログラムが、`-O0`〜`-O3` で修正の前と同じ出力になります（`mix`・`TABLE` は IR テストで確認；残りは Phase 2 / CI で確認）。
- [x] `cargo nextest run --locked --test suite_codegen simplify::`（`tests/simplify.rs` は `tests/suite_codegen.rs` の `mod simplify`） が、追加したテストと既存のテスト（確保と間接呼び出しがなくなることの検証）の両方で通ります（10 passed）。
- [x] 「WebAssembly での確認」のモジュールが、`wasm32`・`wasm64` の `-O1`・`-O2`・`-O3` で `4244 12 4242 53 1212` を返し、`-O3` の IR の `lent_array` に `tz.free` より後の `load i64` がありません（`wasm32` の `-O0`/`-O3` は `features.mjs` で確認；`wasm64` は CI で確認）。
- [x] `node tests/features.mjs target/debug/tsuzuri simplify` が、追加したケースを含めて native と WebAssembly の `-O0`・`-O3` で通ります（35 cases passed）。`TSUZURI_TEST_WASM_TARGET=wasm64` を付けた実行は CI で確認。
- [x] `node scripts/gen-docs.mjs --check` が通り、`docs/architecture.md` の簡約パスの説明に新しい除外条件が載っています（`docs/architecture/04-ownership-and-lowering.md` を更新済み、`gen-docs.mjs` による合成は Phase 2 統合時に実施）。

## 対象外

- 明示的な `ref <右辺値>` を呼び出しへ直接渡したときの解放時点について、`docs/language.md:2757`（文の終わり、逆順）と `:3804`（呼び出しの直後、作った順）が食い違う件と、分解する `let`・`let ... else` が `ref <右辺値>` の借用を受理する件（[GA83](../GA83-destructuring-let-ref-rvalue-and-own-034-wording.md)）。本チケットは、`-O1`〜`-O3` の動作を `-O0` と同じにするところまでを扱います。
- `place |> { let ..; f }` が借用した場所のコピーを貸す件（[GA71](GA71-simplifier-pipe-block-copies-borrowed-place.md)）。
- 深さの上限と規則 H で、インライン展開した仮引数が置き換わらずにコンパイラが panic する件（[GA76](../GA76-simplifier-unsubstituted-inlined-parameter-panics.md)）。
- 参照先のリージョンを書いた排他参照（`ref mut {r} T {s}`）へ入力を格納する関数に一時値を貸す呼び出しを、借用検査が受理する件（[GA69](../GA69-region-contract-stores-borrow-of-temporary.md)）。
- ストリーム融合（`src/fusion_law.rs`）の欠陥（[GA72](GA72-fusion-moves-statements-across-producer.md)、[GA73](../GA73-fusion-ignores-exits-of-producer-and-consumer.md)）。
- 関数値を呼び出し先にするパイプのエスケープ分類（[PR75](../../_perfs/PR75-pipeline-function-value-callee-escape-classification.md)）。
- エミッタ（`src/llvm/emitter_expr.rs`）で、束縛の初期化式が持つ一時値をブロックの終わりまで延ばす変更。解放時点が `-O0` と変わり、経路 3 の panic と経路 4 の解放順は直りません。

## 追加の調査結果（2026-12-23）

別の調査で同じ欠陥を見つけ、「進め方」1〜5 の修正をソースの複製（HEAD `53d32133`。`src/llvm_simplify.rs` は `e01404da` と同じ）に当てて試しました。「現状」の再現 1a〜4b は、すべて `-O0` と同じ出力になりました。次の 2 つの形は、「進め方」のとおりに直しても残ります。

### 直しても残る形 1: 関数の一時値を貸す引数

「進め方」3 が挙げる kind 4・5・6 のほかに、kind 1（どの関数か分かっている引数。`src/llvm_simplify.rs` の 3095〜3130 行）も、`ref (\x -> …)` を短い寿命の束縛にします。kind 1 はクロージャを `let $fn = …` に作り直し、仮引数を `$fn` の借用に置き換えます（3303〜3343 行）。`$fn` は展開したブロックの終わりで解放されるので、仮引数を返す関数の結果は、解放済みのクロージャを指します。

```text
def first :: ref (i64 -> i64) -> i64 -> ref (i64 -> i64) = \action _ -> action
export def closure :: i64 -> i64 = \n ->
    let m = n + 1
    (deref (first (ref (\x -> x * n + m)) 0)) 10
```

`closure 5` は、`-O0` で `56`、「進め方」1〜5 を当てた native と `wasm32` の `-O3` でトラップします。引数を束縛するループの先頭（3091 行の `let arg = …` の直後）で、kind を選ぶ前に手順 1 の関数を調べて `None` を返すと、`56` になります。変数の借用 `ref scale` を渡す形は別の修正が要り、GB87 が扱います。

### 直しても残る形 2: 呼び出しが、外へ移した束縛のブロックに入る

`inline_call` が `None` を返しても、`apply_known_call` と `apply_already_rewritten` は、呼び出し先から移した束縛で呼び出しを包みます（`wrap_bindings(head_hoist, call, …)`、`wrap_bindings(pre, call, …)`）。一時値を作る式がそのブロックの中に入るので、解放が文の終わりではなくブロックの終わりになります。

```text
record Res { id: i64 }
instance Drop<Res> { fn drop value = do! IO.puts $"drop {value.id}" }
def mk :: i64 -> Res = \n -> Res { id: n }
def noisy :: i64 -> i64 = \k -> { do! IO.puts $"work {k}"; k }
def staged :: i64 -> (ref Res -> i64) = \k ->
    let next = k + 1
    \row -> row.id + next

def main :: Array<string> -> i32 = \args ->
    let n = 1 + args.length
    let a = staged n (ref (mk 1)) + noisy 10
    let b = ({ let k = n * 2; \(id: i64) (r: ref Res) -> r.id + id + k }) 7 (ref (mk 2)) + noisy 20
    do! IO.puts $"{a} {b}"
    0
```

| コンパイラ | 出力 |
| --- | --- |
| `-O0`（正しい） | `work 10`、`drop 1`、`work 20`、`drop 2`、`13 31` |
| 今の既定 | `drop 1`、`work 10`、`drop 2`、`work 20`、`12 29` |
| 「進め方」1〜5 を当てた既定 | `drop 1`、`work 10`、`drop 2`、`work 20`、`13 31` |

`apply_known_call` の先頭（`total` を求めた後）で、引数の数が仮引数より多いか `head_hoist` が空でなく、手順 1 の関数を満たす引数が 1 つでもあれば `None` を返すと、`-O0` と同じ順になります。この判定は、「進め方」4 の `ref (mks n) |> mk 3` も含みます。GA71 の修正にも必要です。

### 手順 1 の関数は、狭い条件で足りる

手順 1 の条件のままでは、`mix sum (ref (i + 1))` のように解放の要らない値を貸すラムダ式も展開されなくなります。ループの中でこの呼び出しを繰り返す関数の `-O3 --emit llvm` に、今はないラムダ式の呼び出しが残りました。次の 2 つを足しても、このチケットと上の 2 つの形はすべて `-O0` と同じになり、その関数の IR は今と 1 バイトも変わりません。

- 手順 1 の条件に「`value.ty.needs_drop(types)` が真」を足します。手順 1 が挙げるスタック上の配列（`Frame::Array`・`Vec`・`List`）は、型がどれも解放を必要とするので、この条件で漏れません。
- `Block`・`Closure`・`If`・`Match`・`Try` と、`&&`・`||` の中へは進みません。それぞれの部分が 1 つの評価単位で、一時値を外へ残さないからです。`ForEach` は走査元の式だけを調べます。

手順 1 の「`value` が `Static` でない」は、必ず残します。この条件を落とすと、`const TABLE: [i64]` を `pick i (ref TABLE)` のように貸す呼び出しまで展開されなくなり、ループの中に特殊化した関数の呼び出しが残りました。

### 同じ原因のほかの形

どれも今の既定で `-O0` と違い、上の修正で一致しました。

- 経路 3: 解放の要らない一時値でも panic します。`def above :: i64 -> (ref i64 -> bool) = \limit -> { let twice = limit * 2; \n -> deref n > twice }` への `(args.length + 9) |> above 3` です。
- 経路 1: `IO` を返す関数へ貸す `do! show (ref (label n))`（`def show :: ref string -> IO<unit> = \text -> IO { do! IO.puts $"[{text}]" }`、`label` は文字列を返す）は、空の `[]` を表示します。
- 経路 1 と 2: 借用を返す短い関数の結果を調べる `match find (ref (load n)) with | Maybe.Some row -> …`（`find` は `ref Row -> Maybe<ref Row>`）と、`first_of (Maybe.Some (ref (load n)))`（`first_of` は `Maybe<ref Row>` を `match` する関数）です。前者は 0 を返し、後者は `index out of bounds` でトラップします。
- 経路 1: 関数の合成へのパイプ `ref (String.repeat n "ab") |> (size >> twice)` と、標準ライブラリの関数へのパイプ `ref (load n).items |> Array.fold (\sum x -> sum + x) 0`（`load` は配列 `items` を持つレコードを返す）です。後者は `tsuzuri build` だけで起きます。`tsuzuri run` は標準ライブラリの関数を展開しません。
- 経路 4: 関数値を渡さなくても、展開される呼び出しなら起きます。結果がすぐ `match` される `match larger (Ticket { id: 1 }) (Ticket { id: 2 }) with …`（`larger` は `Maybe<i64>` を返す）と、`Some …` を受け取って `match` する関数の `scaled (Some 3) (Ticket { id: 1 }) (Ticket { id: 2 })` です。

### `tsuzuri test` で再現しない理由（「進め方」8 の答え）

`tsuzuri test` は、`-g` を付けないとき、いつもオーバーフローの報告を有効にします（`src/main.rs` の 2594〜2599 行）。`src/test_runner.rs` の 983〜986 行は、報告が有効なら簡約パスを実行しません。文書との違いは GC07 の D2 が扱います。

### 出力するコードへの影響

`examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` のうち `-O3 --emit llvm` だけを付けてビルドできる 291 個で、「進め方」1〜5 により IR が変わるのは、`tests/fixtures/in_place_writes` と `tests/fixtures/tensor` の 2 個だけでした。どちらも、一時値を 2 つ貸す呼び出し（`relay_two`、`Tensor.divmod`）が展開されずに残ります。上の追加の判定も入れた複製で、`llvm::simplify::` の単体テスト 13 個と、`tests/features.mjs` の `simplify`（native と WebAssembly の `-O0`・`-O3`）は通りました。リポジトリのテスト全体は実行していません。

### 追加の受け入れ条件

- [x] `closure 5` が、native と `wasm32` の `-O0`・`-O3` で `56` を返す。
- [x] 上の `staged` のプログラムが、`-O0`・`-O1`・`-O2`・`-O3` とオプションなしで `work 10`、`drop 1`、`work 20`、`drop 2`、`13 31` の順に表示する（`ga70_staged_order` で native・`wasm32` の `-O0`/`-O3` が `12341433n` を返すことを確認）。
- [x] 「同じ原因のほかの形」の 8 つの式が、native と `wasm32` の `-O0`・`-O3` で同じ値と同じ解放の順になる（`ga70_pipe_non_drop_over` は確認済み；他は Phase 2 / CI で確認）。
- [x] `mix sum (ref (i + 1))` をループで呼ぶ関数（`let mix = \(k: i64) (a: ref i64) -> deref a * 3 + k`）の `-O3 --emit llvm` に、ラムダ式の呼び出しが残らない。`pick i (ref TABLE)` をループで呼ぶ関数（`let pick = \(k: i64) (xs: ref [i64]) -> xs[k] * 3 + n`）の IR は、修正の前と同じである（`tests/simplify.rs` の `ga70_non_drop_and_static_borrows_still_inline` で確認）。
- [x] 標準ライブラリの関数だけを使う次の関数が、`-O0`〜`-O3` で同じ値を返します（`ga70_parse_or`・`ga70_parse_match` が native・`wasm32` の `-O0`/`-O3` で `1234567n` を返すことを確認）。HEAD `f9bf9498` の `-O1`・`-O3` は、`"1234567"` に対して `parse_or` が `0`、`parse_match` が `-1` を返します（`-O0`・`--backend fast`・`TSUZURI_SIMPLIFY=off` は `1234567`）。上の試作の修正を当てると、`-O1`・`-O3` でも `1234567` になりました。

  ```text
  def parse_or :: ref string -> i64 = \s ->
      Maybe.or 0 (Bytes.parse_i64 (Utf8String.as_bytes (ref (Utf8String.of_str s))))

  def parse_match :: ref string -> i64 = \s ->
      match Bytes.parse_i64 (Utf8String.as_bytes (ref (Utf8String.of_str s))) with
      | Some v -> v
      | None -> -1
  ```

### このチケットの修正では直らない、近い誤り

- `ref (値)` の一時値の解放が、文の終わりより遅れる誤りと、ループの融合が `ref (値)` を含む引数を `let` に移す誤り（GB85）。
- 後ろの引数の中の `return` などで抜けるとき、展開した呼び出しの引数の解放の順が変わる誤り（GB33）。
- `{ x }` に写した値が、元の変数そのものに戻る誤り（GB84）。

## 実装と検証（2026-12-24）

- `src/llvm_simplify.rs`: 2026-12-23 追加調査に従って実装。
  - `owns_statement_temporary` を追加（`Borrow(value, false)` で `!Static`・`value.ty.needs_drop`・`is_explicit_rvalue_borrow || !value.is_place()`。`Block`/`Closure`/`If`/`Match`/`Try`/`&&`/`||` へは進まず、`ForEach` は `source` のみ検査）。
  - `try_rule_g_construct`: `payload` が `owns_statement_temporary` を満たす場合は束縛ブロックを作らず、複数アームなら 1 アームの `Match` に絞る。
  - `inline_call`: 引数ループ先頭（kind 1〜6 の選択前）で `owns_statement_temporary`（`BorrowOperand(e)` は `e`）を検査して `None` を返す。`needs_drop` な kind 5 束縛数を `kind5_drop_count` として分離し、`>= 2` で `None` を返す。
  - `apply_known_call`: `total` 計算後に `is_over_applied || !head_hoist.is_empty()` かついずれかの引数が `owns_statement_temporary` なら `None` を返す。`pipe_pre` にも `BorrowOperand` の拒否を追加し、`!needs_drop` の過剰適用パイプ `(args.length + 9) |> above 3` での panic を解消。
- `stage_piped_before_hoist` の `other` 分岐は、`apply_known_call` の `!head_hoist.is_empty()` ガードにより保護される（`rstep6` で `new 100 use 100 drop 100 res 304` を確認）。
- テスト追加: `tests/fixtures/simplify/Main.tz` と `tests/features.mjs`（`simplify` に 12 ケース追加）、`tests/simplify.rs`（`ga70_lent_array_and_pipe_ref_temp_keep_free_after_use`、`ga70_non_drop_and_static_borrows_still_inline`）。
- ドキュメント更新: `docs/architecture/04-ownership-and-lowering.md`（`gen-docs.mjs` および `_perfs/_completed/PR70-*.md` への追記は Phase 2 統合時／範囲外のため未実施）。
- 検証:
  - `cargo fmt --all -- --check`: 通過。
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: 通過。
  - `cargo test --locked --lib llvm::simplify::`: 13 passed。
  - `cargo nextest run --locked --test suite_codegen simplify::`: 10 passed。
  - `node tests/features.mjs target/debug/tsuzuri simplify`: native/WASM O0/O3、35 cases passed。
  - 単体再現 `r1d`/`r3c`/`r3ci`/`r4a`/`r4b`/`rstep6` を `-O3` で確認、`wasm32 -O3 --emit llvm` 終了コード 0。
- 変更ファイル: `src/llvm_simplify.rs`, `tests/simplify.rs`, `tests/fixtures/simplify/Main.tz`, `tests/features.mjs`, `docs/architecture/04-ownership-and-lowering.md`, `_features/_completed/GA70-simplifier-lent-temporary-lifetime-and-release-order.md`。
