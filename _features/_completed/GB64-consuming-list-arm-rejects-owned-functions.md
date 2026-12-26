# GB64: 所有する `Owned.Function` のリストを `job :: rest` で分解すると、消費する腕にならず `E1012` で拒否される

| 項目 | 内容 |
| --- | --- |
| ID | GB64 |
| 分類 | 不具合（仕様が受理すると書いているプログラムの拒否）と、仕様の記載漏れ（関数値を持つ要素の扱い） |
| 優先度 | P2（後で実行する仕事のリストを先頭から取り出す、普通の再帰が書けない。コンパイル時に拒否されるので、誤った結果にはならない） |
| 規模 | S |
| 依存 | GB63 |
| 後続 | [PW18](../../_perfs/_completed/PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 関連 | PR68・A30・GA83 |
| 親 | [PW18](../../_perfs/_completed/PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 状態 | done |
| 起票 | 2026-12-23（GB63 を実行して確かめる途中で見つけ、起票の担当が再現し、仕様の 2 通りの読み方を調べた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。`Owned.Function` のリストの分解だけを受理し、借用を持ちうるほかの要素を拒否することを仕様に書く |
| 影響 | 要素の型が非 Copy で、その中に関数型か借用がある所有リストを、`p :: rest` や `[\|a, b\|]` で名前に束縛するプログラム。最適化レベルとターゲットによらない |
| 主な影響ファイル | `src/ownership_control.rs`（`eligible_phase2_list_arm`）, `src/llvm_control.rs`（`match_expression`）, `tests/ownership.rs`, `docs/language/05-control-and-expressions.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def rec drain :: own [|Owned.Function<unit, i64>|] -> i64 = \jobs ->
    match jobs with
    | job :: rest ->
        let n = Owned.call (ref job) ()
        n + drain rest
    | [||] -> 0

def main :: unit -> i32 = \() ->
    let a = strdup "abc"
    do! IO.puts (drain [|Owned.function (\() -> a.length), Owned.function (\() -> 4)|])
    0
```

- 実際の結果:

```text
$ tsuzuri run Main.tz
./Main.tz:3:7: error[E1012]: cannot move a non-Copy element out of an array or list; borrow the element instead
  3 |     | job :: rest ->
    |       ^
```

- 期待する結果と根拠: 腕の本体が `rest` をムーブするので「消費する腕」になり、`7` を表示するはずです。`docs/language/05-control-and-expressions.md` の「match と分解」は次のように書いています。
  - 「ただし、所有するリストのローカル変数全体または一時値（参照の先・フィールド・要素・利用者定義 `Drop` 型の内側ではないもの）に対する単一選択肢の腕 `p1 :: … :: pk :: t` または `[|p1, …, pk|]`（要素内に `Borrow`・`Slice`・`ListTail`・`Index`・利用者定義 `Drop` 型の分解を含まないもの）において、腕の本体が非 Copy な要素または `tail` の束縛を 1 つでも move する場合は、その腕は「消費する腕」になります。」
  - 「消費する腕では、要素と `tail` の束縛はすべて（`when` ガード成功後に）所有値となり」

- 仕様の 2 通りの読み方: 上の文は要素の型に条件を付けていません。一方、直前の文は、ビューを「借用参照を含まないもの」に限っています。この条件が消費する腕にもかかると読むと、次の表の下の行（ふつうの関数値など）は約束の外です。`Owned.Function` は、どちらの読み方でも受理されるはずです。`docs/language/03-types-and-memory.md` の「利用者定義の解放（Drop）」が「所有関数値は借用を持たず」と書いているからです。

| 要素の型 | `c :: rest`・`c :: _`・`_ :: rest`・`[\|a, b\|]`・`if let c :: _` | 所有する `Maybe`・タプルの分解 |
| --- | --- | --- |
| `string` を持つレコード、`Vec<i64>` | 受理 | 受理 |
| `Owned.Function`、それを持つレコード | `E1012` | 受理 |
| 関数型のフィールドを持つレコード、`(string * (i64 -> i64))`、`Vec<i64 -> i64>`、`Seq<i64>` | `E1012` | 受理 |

- 原因（行番号は HEAD `53d32133` のもの）:
  1. `src/ownership_control.rs` の `eligible_phase2_list_arm`（1421 行）が、`carries_loans` が真の束縛を持つ腕を、消費する腕の候補から外します。`carries_loans` は `Owned.Function` でも真です（GB63 と同じ誤り）。
  2. その前に、`eval_match`（1238〜1240 行）が同じ理由で束縛をビューにせず、束縛の位置で `E1012` を出します。腕は、本体がビューをムーブしたときに消費する腕へ変わる仕組みなので、本体まで進めません。
  3. `src/llvm_control.rs` の `match_expression`（1555 行）も、`tail` を引き継ぐ条件に `carries_loans` を使っています。

  要素が Copy のとき（`[|i64 -> i64|]` や、関数値と整数だけのレコード）は、束縛がコピーになるので、今も受理されます。

  候補から外す条件は、ふつうの関数値については必要です。消費する腕は、束縛に `Value::default()`（借用なし）を入れる（`eval_match` の 1222〜1226 行）ので、条件だけを外すと、要素の関数値が捕捉した借用の記録が消えます。

- 見つけ方: 5 つのパターンと上の要素の型 8 つの組み合わせをすべて検査しました。モデルは使っていないので、付録はありません。

## 決定事項

- **D1**（既定案）: `Owned.Function` だけを受理します。関数型や借用を持ちうる非 Copy の要素は今と同じく `E1012` にし、仕様に「要素の型が非 Copy で、借用を持ちうる（関数値を含む）ときは、ビューにも消費する腕にもならず、要素と `tail` の名前への束縛は `E1012` です」と書きます。`List.tail` と添字で同じ処理を書けるからです（下の `run_tail`）。
- 別案: 関数型を持つ要素も受理します。所有する `Maybe` の分解と同じく、リストの借用の記録を各束縛へ引き継ぐ必要があります。さらに、本体が読むだけの腕のために、借用を持つ値のビューも作れるようにする必要があり、規模は M になります【推定】。

## 進め方

1. GB63 を先にマージします。原因の 2 はそれで直ります。
2. 原因の 1 と 3 の `carries_loans` を、`carries_loans_beside_owned_functions`（`src/check.rs` の 1119 行）に変えます。両方を同時に変えます。1 だけを変えると、`tail` の引き継ぎが `last_use` の解析の結果だけに頼ることになります（1551〜1552 行のコメント）。
3. `docs/language/05-control-and-expressions.md` の「match と分解」に D1 の文を足し、`node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs/docs/expressions/pattern-matching.md`（「所有値のムーブ分解と借用先のビュー分解」）にも同じ条件を書きます。
4. `tests/ownership.rs` の `owned_list_cons_pattern_moves_non_copy_bindings_and_consumes_subject` に、受け入れ条件のプログラムを足します。このテストは、native と wasm32 の `-O0`・`-O3` で実行し、確保と解放の数を比べます。

## 受け入れ条件

- [x] 再現プログラムが、`tsuzuri run` の既定・`-O0`・`-O0 --backend fast` で `7` を表示する。
- [x] 次のプログラムが、同じ 3 つの設定で `6 2 4 67 8` を表示する。今は 5 つの関数がすべて `E1012` になる。`run` を `name: string`、`Owned.function (…)` を `str id` に替えたものは、今も `6 2 4 67 8` を表示する。

```text
record Job { run: Owned.Function<i64, i64>, id: i64 }

def finish :: own Job -> i64 = \j -> j.id
def job :: i64 -> Job = \id -> Job { run: Owned.function (\n -> n + id), id: id }

def rec drain :: own [|Job|] -> i64 = \l -> match l with | c :: rest -> { let n = finish c; n + drain rest } | [||] -> 0
def rec count :: own [|Job|] -> i64 = \l -> match l with | _ :: rest -> 1 + count rest | [||] -> 0
def head :: own [|Job|] -> i64 = \l -> match l with | c :: _ -> finish c | [||] -> 0
def two :: own [|Job|] -> i64 = \l -> match l with | [|a, b|] -> finish a * 10 + finish b | _ -> 0
def guarded :: own [|Job|] -> i64 = \l -> { if let c :: _ = l then finish c else 0 }

def main :: unit -> i32 = \() ->
    do! IO.puts $"{drain [|job 1, job 2, job 3|]} {count [|job 1, job 2|]} {head [|job 4, job 5|]} {two [|job 6, job 7|]} {guarded [|job 8|]}"
    0
```

- [x] D1 の既定案では、次の `run_all` が `c` の位置の `E1012` のままで、`run_all` を消すと `41` を表示する。

```text
record Command { name: string, run: i64 -> i64 }

def finish :: own Command -> i64 -> i64 = \c x -> c.run x

def rec run_all :: own [|Command|] -> i64 -> i64 = \todo x ->
    match todo with
    | c :: rest -> run_all rest (finish c x)
    | [||] -> x

def rec run_tail :: own [|Command|] -> i64 -> i64 = \todo x ->
    if todo.length == 0 then return x
    let y = todo[0].run x
    run_tail (List.tail todo) y

def main :: unit -> i32 = \() ->
    do! IO.puts (run_tail [|Command { name: "double", run: \n -> n * 2 }, Command { name: "next", run: \n -> n + 1 }|] 20)
    0
```

- [x] 今も受理される、要素が Copy の次のプログラムが、`41 15` を表示するままである。

```text
record Step { run: i64 -> i64, id: i64 }

def rec apply :: own [|i64 -> i64|] -> i64 -> i64 = \fs x ->
    match fs with
    | f :: rest -> apply rest (f x)
    | [||] -> x

def rec total :: own [|Step|] -> i64 -> i64 = \fs x ->
    match fs with
    | s :: rest -> total rest (s.run x)
    | [||] -> x

def main :: unit -> i32 = \() ->
    do! IO.puts $"{apply [|\n -> n * 2, \n -> n + 1|] 20} {total [|Step { run: \n -> n * 3, id: 1 }|] 5}"
    0
```

- [x] `cargo nextest run --locked --test suite_ownership` と `node scripts/gen-docs.mjs --check` が通る（`gen-docs` は統合時のホットスポット合成で実行）。

## 対象外

- 共有借用の先のリストの分解（GB63）。

## 実装と検証（2026-12-26）

- 実装: `src/ownership_control.rs` の `eligible_phase2_list_arm` と `src/llvm_control.rs` の `match_expression`（`tail_handoff` の `owns_non_copy_tail`）の `carries_loans` を、GB63 で導入した `TypedMatchArm::binding_carries_loans` に置き換えた。D-75 D1 に従い、`Owned.Function` を含むリストの消費する腕のみ受理し、通常の関数型や借用を持ちうる非 Copy 要素の拒否（`E1012`）を維持した。
- テスト: `tests/ownership.rs` の `owned_list_cons_pattern_moves_non_copy_bindings_and_consumes_subject` に再現プログラム、`Job` の 5 関数、`Command`（`run_tail` 受理・`run_all` の `E1012` 拒否）、Copy 要素の `apply`/`total` を追加（native / wasm32 の `-O0`・`-O3`、`Alloc.since` で確保・解放一致確認）。`tsuzuri run`（既定・`-O0`・`-O0 --backend fast`）も検証。
- 文書: `docs/language/05-control-and-expressions.md` に D1 の文を追記。`docs/language.md` の再生成（`node scripts/gen-docs.mjs`）は統合時のホットスポット合成で実施する。`tsuzuri-docs/docs/expressions/pattern-matching.md` は後続同期が必要。
- 変更ファイル: `src/ownership_control.rs`, `src/llvm_control.rs`, `docs/language/05-control-and-expressions.md`, `tests/ownership.rs`, `_features/_completed/GB64-consuming-list-arm-rejects-owned-functions.md`
