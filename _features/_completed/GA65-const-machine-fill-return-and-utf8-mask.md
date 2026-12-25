# GA65: コンパイル時評価（`src/const_machine.rs`）の `Task::Fill` が `return` 境界を積まず、実行時と異なる値に評価する・不正 LLVM IR を生成する問題と、`Utf8StringValidateDetail` の負値未マスク

| 項目 | 内容 |
| --- | --- |
| ID | GA65 |
| 分類 | 不具合（コンパイル時評価の誤評価・型混同による不正 LLVM IR 生成・内部不変条件違反） |
| 優先度 | P1（診断なしに実行時と異なる定数へ誤評価され、戻り値型が異なる場合は不正 LLVM IR により `E2002` で clang が失敗する） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) |
| 関連 | [D11](D11-const-evaluation.md), [GA57](GA57-const-evaluation-jump-in-while-condition-targets-the-while.md)（同じ `src/const_machine.rs` の制御フロー評価器バグ） |
| 親 | [PW14](../../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証 `D3_ConstMachine.lean`・`D3_ConstMachine.fst` で発見し、HEAD `bcec3845` のコンパイラで欠陥 1 の症状を実証済み。欠陥 2 に再現プログラムはない。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（コンパイル時評価を実行時の意味論と内部表現の不変条件にそろえる修正） |
| 影響 | `const def` 内の `new [T](n, \i -> ...)`、および `const` / `const def` 内の `FixedArray.init (\i -> ...)` の初期化ラムダ式に `return` を書くプログラム。欠陥 2 で結果が変わるプログラムは見つかっていない（「現状」の欠陥 2 を参照） |
| 主な影響ファイル | `src/const_machine.rs`（`fill`、`Utf8StringValidateDetail`）, `tests/const_eval.rs` |
| 再現 | 「現状」を参照 |

## 現状

Lean 4（`D3_ConstMachine.lean::fill_return_bisimulation_refuted`, `fill_type_escape_refuted`, `utf8_validate_detail_unmasked`）および F*（`D3_ConstMachine.fst`）による、CEK 機械と実行時意味論の結果が一致するかの検証で、`src/const_machine.rs` に 2 件の欠陥を発見しました。欠陥 1 は HEAD `bcec3845` のコンパイラで再現を確認しました。欠陥 2 はソースコードの記述で確認しました。

### 欠陥 1: `Task::Fill` がコールフレーム / `Task::Return` 境界を積まない（`src/const_machine.rs:1822-1835`）

- `new [T](n, \i -> body)` および `FixedArray.init (\i -> body)` を評価する `Run::fill`（`:1793-1879`）は、初期化子がインラインラムダ `TypedExprKind::Lambda(lam)` のとき（`:1822-1835`）、新たな `Frame` と `Task::Return` を積まずに、呼び出し元フレームへ直接パラメータを束縛して `Task::Eval(body)` を積みます。`Task::Fill` を積むのは `fill_start`（`:1782`）と `start_fixed_array_init`（`:1752`）です。
- 実行時では `\i -> body` は独立したクロージャであり、本体内の `return expr` はその要素の値を返すだけです。一方、コンパイル時評価では `return` が `Task::Fill` を破棄して**外側の `const def` 関数そのものから脱出**します。
- 再現 1a（同じ戻り値型 → 診断なしの誤評価）:

```text
const def sum_fill :: i64 -> i64 = \n ->
    let xs = new [i64](n, \i -> if i == 1 then return 99 else i)
    xs[0] + xs[1] + xs[2]

const def sum_fixed :: unit -> i64 = \_ ->
    let xs: [i64; 3] = FixedArray.init (\i -> if i == 1 then return 77 else i)
    xs[0] + xs[1] + xs[2]

const A: i64 = sum_fill 3
const B: i64 = sum_fixed ()

Debug.print $"fill compile={A} runtime={sum_fill 3}"
Debug.print $"fixed_fill compile={(B)} runtime={sum_fixed ()}"
```

  実行すると `fill compile=99 runtime=101`・`fixed_fill compile=77 runtime=79` となり、診断なしで誤った定数が埋め込まれます。

- 再現 1b（戻り値型が異なる → 型混同による不正 LLVM IR・`E2002`）:

```text
const def fill_type_escape :: i64 -> [i64] = \n ->
    new [i64](n, \i -> if i == 1 then return 99 else i)

const ESCAPED: [i64] = fill_type_escape 3

Debug.print ESCAPED[1]
```

  `const` の結果として `[i64]` ではなく `Int(99)` が返り、コード生成で `%v0 = extractvalue %tz.array @tz.static.1, 1` のような不正 LLVM IR を出力して clang が `E2002` で失敗します。

- 再現 1c（トップレベル `const` で外側に `const def` がない場合 → 誤った `E1026`）:
  `const C: [i64; 3] = FixedArray.init (\i -> if i == 1 then return 99 else i)` は `return` の巻き戻し先フレームがなく、`E1026`（`this operation is not allowed in a const def; move it to a runtime def`）で拒否されます。`return` のない `const C: [i64; 3] = FixedArray.init (\i -> i * 2)` は受理されて `[0, 2, 4]` になり、実行時の `let c: [i64; 3] = FixedArray.init (\i -> if i == 1 then return 99 else i)` は `[0, 99, 2]` になります。`const C: [i64] = new [i64](3, \i -> i)` のように `const` の初期化式へ `new` 式を直接書くと、`return` がなくても `E1026` になります。これは仕様（`docs/language/01-overview-and-declarations.md` の「コンパイル時定数」）どおりの動作で、この欠陥には含めません。

### 欠陥 2: `Utf8StringValidateDetail` の負の `i64` 未マスク（`src/const_machine.rs:3972`）

- `src/const_machine.rs` 全体で `TypedExprKind::Int(raw)` は `raw < 2^bits`（`i64` なら 64-bit にマスク済み）を不変条件としており、他箇所では `(val as u64) as u128` を使っています。
- しかし `:3956-3960, 3972` の `Utf8StringValidateDetail` だけが `TypedExprKind::Int((code as i128) as u128)` と書かれており、末尾が途切れた不完全な UTF-8 バイト列（`err.error_len() == None`、例: `[0xE3uy, 0x81uy]`）で `code = -1i64` になった際に `u128::MAX`（`2^128 - 1 >= 2^64`）を格納して不変条件に違反します（有効 UTF-8 は `code = 0i64`）。
- ただし、この腕にはユーザーのプログラムから到達できません。`Utf8String.__validate_detail` を直接呼ぶと `E1022` になり、`Utf8String.validate` は `const def` の中で `E1026`（`'validate' is not a const def`）になります。`Utf8String.valid_up_to` は `ConstStdOp::Utf8StringValidUpTo`（`src/const_rules.rs:159`、`src/const_machine.rs:3527-3539`）で処理され、`code` を使いません。`std/` で `__validate_detail` を呼ぶのは `pure def` だけです（`std/Utf8String.tz:37, 68, 148, 210`）。そのため、コンパイル時と実行時の結果が食い違うプログラムは作れていません。

## 進め方

1. **`Run::fill`（`src/const_machine.rs:1793-1879`）に呼び出しフレーム境界を導入する**:
   - `TypedExprKind::Lambda(lam)` を直接展開する際、通常のクロージャ適用と同じく新しい `Frame`（呼び出し元のローカル環境・捕捉を引き継ぎ、パラメータを束縛）と `Task::Return`（`stack` 基底・フレーム復元付き）を積んでから `Task::Eval(body)` を評価する。
   - あわせて `new [|T|](n, \i -> ...)` など他に同様のインラインラムダ評価パス（`Task::Fill` 以外のタスク）がないかを `src/const_machine.rs` 全体で監査し、同じ問題があれば合わせて直す。
2. **`Utf8StringValidateDetail`（`src/const_machine.rs:3972`）のマスク修正**:
   - `(code as i128) as u128` を `(code as u64) as u128` へ修正し、`raw < 2^64` 不変条件を回復する。
3. **回帰テストの追加（`tests/const_eval.rs`、`src/const_machine.rs` の単体テスト）**:
   - `new [T](n, \i -> ... return ...)`・`FixedArray.init (\i -> ... return ...)` の 3 ケース（同型での実行時一致、異型での型混同解消、トップレベル `const` の初期化式に直接書いた `FixedArray.init` の受理）と、外側 `const def` 側の可変変数の読み書きやネストした `return` を含むケースを追加する。
   - 末尾が途切れた不完全 UTF-8 バイト列（例: `[0xE3uy, 0x81uy]`）の `Utf8StringValidateDetail` 定数評価で、負値 `code = -1i64` の内部表現 `TypedExprKind::Int(raw)` が `u64::MAX as u128`（`2^64 - 1`）にマスクされることを、`src/const_machine.rs` の単体テストで確認する（「現状」の欠陥 2 のとおり、`tests/const_eval.rs` のプログラムはこの腕に到達できない）。

## 受け入れ条件

- [x] `sum_fill 3` がコンパイル時・実行時とも `101`、`sum_fixed ()` がコンパイル時・実行時とも `79` に一致する。
- [x] `const ESCAPED: [i64] = fill_type_escape 3` が不正 LLVM IR を生成せず、`[0, 99, 2]` として正常にビルド・実行できる。
- [x] トップレベルの `const C: [i64; 3] = FixedArray.init (\i -> if i == 1 then return 99 else i)` が `E1026` にならず `[0, 99, 2]` になる。
- [x] `src/const_machine.rs:3972` が `(code as u64) as u128` で 64-bit マスク不変条件を満たす。
- [x] 既存の `tests/const_eval.rs`（`suite_frontend`）がすべて通過する。

## 対象外

- `while` 条件内の `break`・`continue`（[GA57](_completed/GA57-const-evaluation-jump-in-while-condition-targets-the-while.md) で修正済み）。

## 追加の調査結果（2026-12-23）

欠陥 1（初期化ラムダの `return`）について、HEAD `53d32133` のコンパイラ（`2026.12.22+stable.1`、macOS arm64）で確かめました。修正は、ソースの複製に当てて試しました。

### 型が違っても clang が失敗せず、範囲外を読む

`E2002` で止まるのは、配列・文字列・union の場所に別の型の値が入ったときだけです。`i64` の定数に `bool` の値が入ると、診断なしで実行ファイルができ、1 バイトの静的データを 8 バイトとして読みます。

```text
const def primes :: i64 -> i64 = \n ->
    let prime = new [bool] (n, \i ->
        if i < 2 then return false
        for d in 2 ..< i do
            if i % d == 0 then return false
        true)
    let mut count = 0
    for p in prime do
        if p then count = count + 1
    count

const COUNT: i64 = primes 100

def read :: ref i64 -> i64 = \value -> deref value

def main :: unit -> i32 = \() ->
    do! IO.puts $"{read (ref COUNT)} {primes 100}"
    0
```

`primes 100` は、どの経路でも 25 です。`read (ref COUNT)` は、隣の静的データで決まる値になり、native の `-O0`・`-O3`、`--backend fast`、wasm32 の `-O0`・`-O3` のどれでも 25 になりません。AddressSanitizer は `-O0`・`-O3` とも `global-buffer-overflow` を報告します。
普通の初期化ラムダの `return false` だけで、安全なコードが範囲外を読むので、優先度は P1 でなく P0 が合います。ほかの形は次のとおりです。

| `const def` の結果 | `return` の値 | 結果 |
| --- | --- | --- |
| `[i64]`（2 要素） | 200,000 バイトの `[ubyte]` | 長さが 200000 になる。最後の要素を読むと、`-O0` は SIGSEGV、`--backend fast` は SIGBUS |
| `Point { x: i64, y: i64 }` | `i64` の 5 | 既定の設定は SIGABRT。`-O0` と `--backend fast` は `x` が 5、`y` が不定の値 |
| `i64` | `[i64]` | `E2002`。定数を `export def` の結果にすると、コンパイラがパニックする（`src/llvm/emitter_expr.rs:4136`） |
| `i64`（`const N` を `[i64; N]` の長さに使う） | `i64` の 1 | 正しい長さ 3 が 1 になる |
| `i64`（同上） | `bool` | `E1005`（`constant 'N' cannot be a length; …`） |

### 「進め方」1 は、フレームを積まずに実装する

「進め方」1 のとおりに、呼び出し元のローカル変数を複製した `Frame` と `Task::Return` を積むと、値は正しくなりますが、2 つの問題が起きます。

- `const def` の呼び出しの深さの上限 128 は、フレームの数で数えられます（`call`、`src/const_machine.rs:1438`）。初期化ラムダの中で自分を呼ぶ `const def` は、1 段で 2 フレームを使います。今は受理されて 101 になる次の `DEPTH` が、`E1026`（`128 nested const def calls`）で拒否されました。
- 複製は要素ごとに行われ、予算からも引かれません。`return` のない初期化ラムダも遅くなります。`let base = new [i64] (n, \i -> i * 3)` の後の `let twice = new [i64] (n, \i -> base[i] * 2)` で、`tsuzuri check` の CPU 時間が、`n` が 16,000 で 3.0 秒、32,000 で 11.2 秒と 2 乗で増えました。今は 0.07 秒、下の修正では 0.10 秒です（どちらの `n` でも）。

```text
const def rec down :: i64 -> i64 = \n ->
    if n == 0 then return 1
    let below = new [i64] (1, \i -> down (n - 1) + i)
    below[0] + 1

const DEPTH: i64 = down 100
```

次の修正は、フレームを変えません。

1. `Task` に `LambdaReturn(usize)`（ラムダの本体を始めたときのスタックの高さ）を足し、`fill` のラムダの分岐（1833 行）で、`Task::Eval(body)` の前に `Task::LambdaReturn(self.stack.len())` を積みます。
2. `Task::EarlyReturn`（506〜516 行）は、捨てたタスクが `Task::LambdaReturn(height)` なら、スタックを `height` に切り詰めて値を積み、そこで止まります。フレームは外しません。
3. `step` で `Task::LambdaReturn` を実行したときは、何もしません。

スタックの切り詰めは省けません。`1 + (if i == 2 then return 500 else i)` のように式の途中で `return` すると、先に評価した `1` が残り、`Task::Fill` が取り出す要素の数が合わなくなります。

この修正を当てたコンパイラで、上のすべての形と `sum_fill`・`sum_fixed`・`fill_type_escape` の定数が、実行時の呼び出しと同じ値になり、`read (ref COUNT)` は全経路で 25、AddressSanitizer の報告はなくなりました。`tests/features.mjs` の `const_functions` に `primes` を足したものと `const_statics` も、native と WebAssembly の `-O0`・`-O3` で通りました。`suite_stdlib`（380 件）と `suite_frontend`（635 件）も通りました。

### テストと受け入れ条件に足す形

- [x] 上の `primes` の `COUNT` が 25 で、`read (ref COUNT)` に AddressSanitizer の報告がない。`tests/fixtures/const_functions/Main.tz` に入れ、WebAssembly でも確かめる。
- [x] 上の表の 5 つの形が、実行時の呼び出しと同じ値になる。
- [x] `for`・`while`・`match`・二項演算の右辺・`const def` の引数・配列リテラルの要素で `return` しても、また `new` のラムダを 3 段入れ子にして各段で `return` しても、`(\i -> …) |> FixedArray.init` と書いても、定数が実行時の呼び出しと等しい。
- [x] `down 100` の定数が、今と同じく 101 になる。上の `base` と `twice` の検査の CPU 時間が、`n` を 16,000 から 32,000 にしても 2 倍以下である（CI 閾値には追加せず手元計測で確認）。
- [x] ラムダを介さない `const X: i64 = if true then return 5 else 1` は、今と同じく `E1026` で拒否される。

### 反例のモデル

反例の核を Lean 4 で書いたモデルは [GA65-appendix-model.md](GA65-appendix-model.md) にあります。

## 実装と検証（2026-12-24）

- **変更内容（フレームなし `Task::LambdaReturn(usize)` 方式）**:
  - `src/const_machine.rs`: `Task::LambdaReturn(usize)` を追加し、`Run::fill` のインラインラムダ分岐（`src/const_machine.rs` 全体で `TypedExprKind::Lambda` はこの 1 箇所のみであることを監査済み）で `Task::Eval(body)` の前に `Task::LambdaReturn(self.stack.len())` を積むよう変更。`Task::EarlyReturn` は `Task::LambdaReturn(height)` を pop したときに `self.stack.truncate(height)` して戻り値を積み、`Frame` を外さずに停止する。通常 `step` での `Task::LambdaReturn` は何もしない。
  - `src/const_machine.rs`: `Utf8StringValidateDetail` の `(code as i128) as u128` を `(code as u64) as u128` に修正。
  - テスト追加: `src/const_machine.rs` 単体テスト（`utf8_validate_detail_masks_negative_code_to_64_bits`）、`tests/const_eval.rs`（`ga65_fill_lambda_return_stays_in_element_and_preserves_depth`）、`tests/fixtures/const_functions/Main.tz` & `tests/features.mjs`（`const_functions` キーの `primes_count`）。
- **検証結果（T0/T1）**:
  - 再現確認（修正前 HEAD）: `ga65_fill_lambda_return_stays_in_element_and_preserves_depth` が `E1005: constant 'NB' cannot be a length` で失敗することを確認。
  - `cargo fmt --all -- --check`: OK
  - `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: OK
  - `cargo test --locked --lib utf8_validate_detail_masks_negative_code_to_64_bits`: 1 passed; 0 failed
  - `cargo test --locked --test suite_frontend const_eval`: 10 passed; 0 failed
  - `node tests/features.mjs target/debug/tsuzuri const_functions`: `native/WASM at O0/O3 passed`（`features: 20 cases passed`）
  - スケーリング確認（`base`/`twice` の `tsuzuri check`、dev バイナリ）: `n=16000` 0.097s / `n=32000` 0.114s（比 1.18x）。
  - ワークスペース全体 T2 は統合 Phase 2 で実行予定。AddressSanitizer の実行は対象外（テストで `read_i64 (ref COUNT) == 25` を `-O0`/`-O3`・WASM で検証）。
- **変更ファイル**: `src/const_machine.rs`, `tests/const_eval.rs`, `tests/fixtures/const_functions/Main.tz`, `tests/features.mjs`, `_features/_completed/GA65-const-machine-fill-return-and-utf8-mask.md`, `_features/_completed/GA65-appendix-model.md`
