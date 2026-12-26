# GB63: 借用した `Maybe`・リスト・配列の中の `Owned.Function` を、パターンで変数に束縛すると `E1012` で拒否される

| 項目 | 内容 |
| --- | --- |
| ID | GB63 |
| 分類 | 不具合（仕様が受理すると書いているプログラムの拒否。型が借用を持つかの判定の誤り） |
| 優先度 | P2（登録したコールバックを `ref Maybe<Owned.Function<…>>` から呼ぶだけの関数が書けない。コンパイル時に拒否されるので、誤った結果にはならない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW18](../../_perfs/_completed/PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 関連 | A30・B01・GA83 |
| 親 | [PW18](../../_perfs/_completed/PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 状態 | done |
| 起票 | 2026-12-23（所有する値の入れ物を Lean 4 のモデルと比べる途中で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（仕様が受理すると書いているプログラムを受理する修正） |
| 影響 | `Owned.Function` と、それを含むレコード・タプル・共用体などを、共有借用の先・コレクションの要素・リストの `tail` からパターンで束縛するプログラム。型検査の後の所有権の検査で拒否されるので、最適化レベルとターゲットによらない |
| 主な影響ファイル | `src/check.rs`（`TypedMatchArm::views`）, `src/ownership_control.rs`（`eval_match`）, `tests/ownership.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def size :: ref Maybe<string> -> i64 = \slot ->
    match slot with
    | Maybe.Some text -> text.length
    | Maybe.None -> -1

def fire :: ref Maybe<Owned.Function<i64, i64>> -> i64 -> i64 = \slot x ->
    match slot with
    | Maybe.Some f -> Owned.call (ref f) x
    | Maybe.None -> -1

def main :: unit -> i32 = \() ->
    let text = Maybe.Some (strdup "four")
    let slot = Maybe.Some (Owned.function (\n -> n * 2))
    do! IO.puts $"{size (ref text)} {fire (ref slot) 21}"
    0
```

- 実際の結果: 同じ形の `size` は受理され、`fire` だけが拒否されます。`f` は `ref` で貸しているだけで、ムーブする式はありません。

```text
$ tsuzuri run Main.tz
./Main.tz:8:18: error[E1012]: cannot move a non-Copy value out of a reference
  8 |     | Maybe.Some f -> Owned.call (ref f) x
    |                  ^
```

- 期待する結果と根拠: 受理され、`4 42` を表示するはずです。
  - `docs/language/05-control-and-expressions.md` の「match と分解」: 「借用参照の先、コレクションの要素内、あるいはリストの `tail` の位置に存在する非 Copy な値（借用参照を含まないもの）は、マッチ節内でのみ有効な読み取り専用ビューとして安全に束縛できます。」
  - `docs/language/03-types-and-memory.md` の「利用者定義の解放（Drop）」: 「所有関数値は借用を持たず、本体は捕捉した値への参照を返せないため」

- 原因（行番号は HEAD `53d32133` のもの）: 束縛をビューにする条件が、`Type::carries_loans`（`src/check.rs` の 1087 行）を使っています。この関数は `Owned.Function` のレコードの中を調べ、関数型のフィールドを見つけて「借用を持ちうる」と答えます。`Owned.Function` を借用なしと数える `carries_loans_beside_owned_functions`（同 1119 行。A30）は、引数と捕捉の検査（`src/ownership.rs` の 1697 行、`src/ownership/call_facts.rs` の 1471 行）だけが使います。束縛をビューにする条件は、2 か所に別々に書いてあります。
  1. `src/ownership_control.rs` の `eval_match`（1238〜1240 行）。偽になると、1265 行が束縛の式を `Use::Consume` で評価し、`read_places`（`src/ownership/checker_body.rs` の 7144・7182・7193 行）が `E1012` を報告します。**このエラーを出しているのはここです。**
  2. `src/check.rs` の `TypedMatchArm::views`（3778〜3782 行）。コード生成（`src/llvm_control.rs` の 1761 行、`src/llvm_drop_plan.rs` の 1287 行）と `src/last_use.rs` が、束縛がビューか所有値かをこれで決めます。

- 同じ原因のほかの形: 次の 10 個の束縛は、すべて `E1012` です。`run` の型を `string` に、`job` の中の値を `str id` に替えると、すべて受理され、`1 12 3 1 5` と `16 1 1 8 1` の 2 行を表示します。`ref mut Maybe<Job>` の照合、`for x in xs`、所有する `Maybe<Job>` の照合は、今も受理されます。

```text
record Job { run: Owned.Function<i64, i64>, id: i64 }

def generic :: ref 'a -> i64 = \_ -> 1
def seen :: ref Maybe<'a> -> i64 = \slot -> match slot with | Maybe.Some x -> generic (ref x) | Maybe.None -> 0

def payload :: ref Maybe<Job> -> i64 = \m -> match m with | Maybe.Some x -> x.id | Maybe.None -> 0
def tuple :: ref (Job * i64) -> i64 = \p -> match p with | (x, k) -> x.id + k
def head :: ref [|Job|] -> i64 = \l -> match l with | x :: _ -> x.id | [||] -> 0
def tail :: ref [|Job|] -> i64 = \l -> match l with | _ :: t -> t.length | [||] -> 0
def first :: ref [Job] -> i64 = \a -> match a with | [x, ..] -> x.id | [] -> 0
def sum :: ref [(Job * i64)] -> i64 = \v -> { let mut n = 0; for (x, k) in v do n = n + x.id + k; n }
def guarded :: ref Maybe<Job> -> i64 = \m -> { if let Maybe.Some x = m then x.id else 0 }
def unwrapped :: ref Maybe<Job> -> i64 = \m -> { let Maybe.Some x = m else return 0; x.id }
def tested :: ref (i64 | Job) -> i64 = \u -> match u with | :? Job as x -> x.id | _ -> 0

def job :: i64 -> Job = \id -> Job { run: Owned.function (\n -> n + id), id: id }

def main :: unit -> i32 = \() ->
    let some = Maybe.Some (job 1)
    let pair = (job 2, 10)
    let list = [|job 3, job 4|]
    let array = [job 5]
    let pairs = [(job 6, 1), (job 7, 2)]
    let either: (i64 | Job) = job 8
    do! IO.puts $"{payload (ref some)} {tuple (ref pair)} {head (ref list)} {tail (ref list)} {first (ref array)}"
    do! IO.puts $"{sum (ref pairs)} {guarded (ref some)} {unwrapped (ref some)} {tested (ref either)} {seen (ref some)}"
    0
```

- 見つけ方: 入れ物の操作の列を Lean 4 のモデルと比べるプログラムを、要素の型を変えて作りました。`Owned.Function` を持つ要素だけが拒否されました。モデルは反例に関わらないので、付録はありません。

## 進め方

1. `TypedMatchArm::views` と `eval_match` の `carries_loans` を、`carries_loans_beside_owned_functions` に変えます。2 か所がまた食い違わないように、「束縛の型は借用を持たない」の判定を 1 つの関数にまとめ、両方から呼びます。Copy の判定は、型変数の扱いが違う（`eval_match` は所有権の検査の `is_copy` を使う）ので、今のまま別々に残します。
   - 片方だけを変えてはいけません。`views` だけなら `E1012` が残ります。`eval_match` だけなら、コード生成がビューを所有値として扱い、借用元と二重に解放します【推定】。
   - `carries_loans` そのものは変えません。ほかの多くの検査と LLVM の属性の判定が使っています。
   - `src/control.rs` の `:?` の絞り込み（1420 行と 2538 行）も `carries_loans` を使いますが、変えません。借用を持ちうる共用体では、束縛をビューにせず、絞り込んだ値をコピーします。`Owned.Function` を持つ共用体でもこの処理は正しく動いていて、`E1012` の原因ではありません。
2. `tests/ownership.rs` に、上の 2 つのプログラムと、受け入れ条件の `Gate` のプログラムと拒否される形を足します。実行は、同じファイルの `owned_list_cons_pattern_moves_non_copy_bindings_and_consumes_subject` と同じく、native と wasm32 の `-O0`・`-O3` で行い、確保と解放の数も比べます。
3. 言語仕様は、直した後の動作のとおりなので変えません。`tsuzuri-docs/docs/expressions/pattern-matching.md` と `tsuzuri-docs/docs/types/unions.md` も同じです。

## 受け入れ条件

- [x] 再現プログラムが、`tsuzuri run` の既定・`-O0`・`-O0 --backend fast` で `4 42` を表示する。
- [x] 「同じ原因のほかの形」のプログラムが、同じ 3 つの設定で `1 12 3 1 5` と `16 1 1 8 1` の 2 行を表示する。
- [x] 次のプログラムの `ref mut` を 3 つとも `ref` に変えたものが、変える前と同じく `42 2`、`drop 2` の順に 1 回ずつ表示する（今は、変えると `E1012`）。

```text
record Gate { id: i64 }

instance Drop<Gate> {
    fn drop gate =
        do! IO.puts $"drop {gate.id}"
}

def fire :: ref mut Maybe<Owned.Function<i64, i64>> -> i64 -> i64 = \slot x ->
    match slot with
    | Maybe.Some f -> Owned.call f x
    | Maybe.None -> -1

def main :: unit -> i32 = \() ->
    let gate = Gate { id: 2 }
    let mut slot = Maybe.Some (Owned.function (\n -> n * gate.id))
    do! IO.puts $"{fire (ref mut slot) 21} {fire (ref mut slot) 1}"
    0
```

- [x] ビューのムーブは拒否されたままである。再現プログラムの 8 行目の本体を `{ Owned.drop f; x }` に替えると、本体の `f` の位置で `E1012` になる（`Maybe<string>` の今の動作と同じ）。
- [x] 今も受理される次の絞り込みが、`5 0` を表示するままである。

```text
record Job { run: Owned.Function<i64, i64>, id: i64 }

def number :: ref (i64 | bool | Job) -> i64 = \u ->
    match u with
    | :? (i64 | bool) as x -> (match x with | :? i64 as n -> n | :? bool as _b -> 1)
    | _ -> 0

def main :: unit -> i32 = \() ->
    let a: (i64 | bool | Job) = 5
    let b: (i64 | bool | Job) = Job { run: Owned.function (\n -> n + 1), id: 8 }
    do! IO.puts $"{number (ref a)} {number (ref b)}"
    0
```

- [x] `cargo nextest run --locked --test suite_ownership` が通る。

## 対象外

- 所有するリストの `job :: rest` で `Owned.Function` をムーブする形。別の条件（`eligible_phase2_list_arm`）が拒否しているので、GB64 で直す。
- ふつうの関数値を持つ値（`record Command { name: string, run: i64 -> i64 }`）のビュー。関数値は借用を持ちうるので、今と同じく `E1012` のままにする。仕様への記載は GB64 の D1 で決める。

## 実装と検証（2026-12-26）

- 実装: `src/check.rs` に `TypedMatchArm::binding_carries_loans`（`ty.carries_loans_beside_owned_functions(types)`）を追加し、`TypedMatchArm::views` と `src/ownership_control.rs` の `eval_match` の両方から呼ぶように統一した。`Owned.Function` を借用なしと数える判定だけで、通常の関数型や借用を含む値のビューは引き続き `E1012` のまま。
- テスト: `tests/ownership.rs` に `gb63_pattern_view_of_owned_function_is_accepted_and_stays_readonly` を追加し、再現プログラム・10 個の関連形・絞り込み（native / wasm32 の `-O0`・`-O3`、`Alloc.since` で確保と解放の一致確認）、`Owned.drop f` の `E1012` 拒否、`Gate` の `42 2` / `drop 2`（既定・`-O0`・`-O0 --backend fast`）を検証した。
- 文書: 既存の言語仕様・`tsuzuri-docs` と合致するため文書変更は不要。
- 変更ファイル: `src/check.rs`, `src/ownership_control.rs`, `tests/ownership.rs`, `_features/_completed/GB63-pattern-view-of-owned-function-rejected.md`
