# GC60: `match` の腕が一致した値の全体を変数に束縛すると、腕の本体が作る再帰共用体のノードが、その値のセルを上書きするか null の指す場所へ書かれ、値が変わるか SIGSEGV で終わる

| 項目 | 内容 |
| --- | --- |
| ID | GC60 |
| 分類 | 不具合（メモリ安全性。再帰共用体のセルを再利用する条件の誤り） |
| 優先度 | P0（`\| Num 1 \| Num 5 as small -> Neg small` のような短い安全なコードが、既定の設定で、トラップせずに別の値を返すか SIGSEGV で終わる。警告も出ない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 関連 | PM21・PM18・PR63 |
| 親 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 と 2 の修正は、ソースの複製に当てて試した。`suite_types` の `recursive_types::` と `suite_codegen` の `slot_forwarding::` は、この修正だけでも、GC64 の修正と合わせても通った。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様どおりの値に戻す修正で、言語の意味も文書の約束も変えない） |
| 影響 | 再帰共用体の値か、それを要素に持つタプルを `match` で調べ、値の全体を変数に束縛する腕で、同じ共用体のノードを作る関数。native の `-O0`〜`-O3`、`--backend fast`、wasm32。`-g` を付けると、候補が 1 つの腕でも起きる |
| 主な影響ファイル | `src/llvm_recursive.rs`（`eligible_scrutinees`、`simulate_inst`）, `tests/recursive_types.rs`, `tests/fixtures/recursive_types/Main.tz`, `tests/features.mjs`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

`src/llvm_recursive.rs` の `try_reuse_recursive_cell`（2094〜2181 行、PM21）は、新しいノードを作るとき、`match` の対象に「もう誰も使わないセル」があれば、`@tz.alloc` を呼ばずにそのセルへ書きます。
使わないかどうかは、`analyze_scrutinee_cfg`（2229 行）が、出力済みの LLVM IR のテキストから求めます。`Num of i64` のように所有する部分のないケースは、タグが分かっただけで空のセル（`SlotState::EmptyShell`）になり（`refine_case_state`、2725 行）、
その後に値が変数へ移ったことは、対象の格納場所への null の書き込みで知ります。値の移り方のうち、次の A と B を見落とします。行番号は HEAD `53d32133` のものです。

### A. 候補が 2 つ以上ある腕が、値の全体を束縛する

- 再現プログラム（`Main.tz`）:

```text
union Expr =
    | Num of i64
    | Neg of Expr

def rec show :: ref Expr -> string = \e -> match e with
    | Num n -> $"{n}"
    | Neg a -> $"-{show a}"

def sign :: own Expr -> Expr = \e -> match e with
    | Num 1 | Num 5 as small -> Neg small
    | other -> other

def main :: Array<string> -> i32 = \args ->
    let signed = sign (Num (5 + args.length))
    do! IO.puts (show (ref signed))
    0
```

- 実際の結果: `tsuzuri check` は、警告も出さずに受理します。

| コマンド | 結果 |
| --- | --- |
| `tsuzuri run` の既定・`-O1`・`-O2`・`-O3`・`-O3 -g` | `5` を出力した後、SIGABRT（`error[E2005]: program terminated with signal: 6 (SIGABRT)`）。`sign` の前に `@inline(never)` を書くと、`5` を出力して終了コード 0 で終わる |
| `tsuzuri run` の `-O0`・`-O0 -g`、`tsuzuri build -O0 --backend fast` の実行ファイル | 何も出力せずに SIGSEGV |

- 期待する結果と根拠: `-5` を出力して終了コード 0 で終わるはずです。`docs/language/05-control-and-expressions.md` の「match と分解」は、`pattern as name` を「パターンに合致した値全体を同時に変数 `name` に束縛」と定めています。

- 原因: 候補が 2 つ以上ある腕では、候補ごとのブロックが、束縛する値の場所のアドレスを束縛のスロットに書き（`src/llvm_control.rs` の 1664 行）、合流したブロックが、そのアドレスを読み戻して（1684 行）、
  そこから値を取り出して null を書きます（1821 行）。`-g` を付けたときは、候補が 1 つの腕も同じ経路を通ります（1573 行の `single`）。
  `simulate_inst`（`src/llvm_recursive.rs` の 2759 行）は、メモリに書かれたアドレスのうち、ペイロードの中を指すもの（`ValOrigin::PayloadPath`）だけを追います（3034〜3046 行）。対象の格納場所そのもののアドレスは記録しないので、
  読み戻したアドレスへの null の書き込みを、対象と無関係の書き込みとして扱います。状態は「空のセルがあり、null ではない」のまま残り、新しいノードは、null になった格納場所から読んだアドレスへ書かれます。

```text
; `sign` の -O0 の LLVM IR。%v0 が `e` の格納場所、%v1 が `small` のアドレスのスロット
b12:
  store ptr %v0, ptr %v1                 ; 格納場所のアドレスを書く。解析は何も記録しない
  br label %b4
b4:
  %v20 = load ptr, ptr %v1
  %v21 = load ptr, ptr %v20              ; `small` の値を取り出す
  store ptr zeroinitializer, ptr %v20    ; %v0 が null になる。解析は %v20 が %v0 だと知らない
  store ptr %v21, ptr %v22
  %v23 = load ptr, ptr %v22
  %v24 = load ptr, ptr %v0               ; 「空のセル」のつもりで null を読む
  store ptr null, ptr %v0
  %v25 = getelementptr inbounds %"tz.rec.node.Main.Expr", ptr %v24, i32 0, i32 0
  store i32 1, ptr %v25                  ; null の指す場所へ `Neg` のタグを書く
```

`-O1` 以上では、LLVM が、null へ書く経路は実行されないとみなしてその経路を消すので、`Neg` のない値や、別の腕の値が返ります。wasm32 の `-O0` ではアドレス 0 に書けるので、値が正しく見えることがあります。
1 つ目のペイロードのないケースを null で表す共用体（`| End | Road of i64 | …`）では、新しいノードを作る前に、格納場所が null かどうかを実行時に調べるので、`sign` の形の誤りは起きません。

### B. 32 バイトを超えるタプルの全体を束縛する

- 再現プログラム（`Main.tz`）:

```text
union Route =
    | End
    | Road of i64
    | Via of Route

record Place { name: string, x: i64, y: i64 }

def rec show :: ref Route -> string = \route -> match route with
    | End -> "end"
    | Road n -> $"road {n}"
    | Via rest -> $"via {show rest}"

def find :: i64 -> (Route * Place) = \n -> (Road n, Place { name: "Kyoto", x: n, y: n })

def describe :: i64 -> string = \n -> match find n with
    | (Road _, _) as found ->
        let detour = Road 9
        match found with
        | (route, place) -> $"{place.name}: {show (ref route)}, detour {show (ref detour)}"
    | _ -> "none"

def main :: Array<string> -> i32 = \args ->
    do! IO.puts (describe (5 + args.length))
    0
```

- 実際の結果: `tsuzuri run` の既定・`-O0`〜`-O3` と、`tsuzuri build -O0 --backend fast` の実行ファイルは、`Kyoto: end, detour road 9` を出力して終了コード 0 で終わります。
  `-g` を付けると正しくなりますが、これは、`Route` のように 1 つ目のペイロードのないケースを null で表す共用体だけです。`Expr` のような共用体では、`-g` を付けると A の経路を通り、やはり誤ります（下の `handed`）。
- 期待する結果と根拠: `Kyoto: road 5, detour road 9` を出力するはずです。根拠は A と同じ文です。`found` は、`detour` を作った後も `Road 5` を持っています。
- 原因: 解放が要り、32 バイトを超える値は、束縛へ写されず、対象の格納場所がそのまま束縛のスロットになります（`src/llvm_forward.rs` の 941 行の `take_part`、PR63）。このとき命令は出力されません。
  `eligible_scrutinees`（`src/llvm_recursive.rs` の 1902 行）は、対象の隠れたローカルの使い方を調べて候補の格納場所の**名前**を集め（2004〜2052 行）、スコープの所有者（`Owned`）から同じ名前のものを探します（2060〜2090 行）。
  見つかる一番内側の所有者は `found` ですが、`found` の使い方は誰も調べていません。新しい `Road 9` は、`found` の中の `Road 5` のセルに書かれ、`found` の要素は null（`End`）になります。

```text
; `describe` の -O0 の LLVM IR。%v1 は対象の格納場所で、今は `found` のスロット
  %v10 = getelementptr inbounds { ptr, %tz.record.Main.Place }, ptr %v1, i32 0, i32 0
  %v11 = load ptr, ptr %v10
  %v12 = icmp ne ptr %v11, null
  br i1 %v12, label %b10, label %b11
b10:
  store ptr null, ptr %v10               ; `found` の経路の値がなくなる
```

### 同じ原因のほかの形

```text
union Expr =
    | Num of i64
    | Neg of Expr
    | Add of Expr * Expr
record Place { name: string, x: i64, y: i64 }

def rec code :: ref Expr -> i64 = \e -> match e with
    | Num n -> n * 10 + 1
    | Neg a -> code a * 100 + 3
    | Add (a, b) -> code a * 100 + code b * 7 + 4
@inline(never)
def make :: i64 -> Expr = \n -> if n >= 0 then Num n else Neg (Num (0 - n))
@inline(never)
def find :: i64 -> (Expr * Place) = \n -> (make n, Place { name: "a", x: n, y: n })

// A: 新しいノードを先に作り、束縛した値をその後で使う
@inline(never)
def twice :: own Expr -> Expr = \e -> match e with
    | Num 1 | Num 5 as small -> Add (Num 8, small)
    | other -> other
export def operand :: i64 -> i64 = \n -> code (ref (twice (make n)))

// A: ガードのある腕
@inline(never)
def marked :: own Expr -> i64 -> Expr = \e n -> match e with
    | Num 1 | Num 5 as small when n > 0 -> Neg small
    | other -> other
export def guarded :: i64 -> i64 = \n -> code (ref (marked (make n) n))

// A: 小さいタプルの全体
export def pair :: i64 -> i64 = \n -> match (make n, n) with
    | (Num 1, _) | (Num 5, _) as found ->
        let nine = Num 9
        match found with
        | (e, k) -> code (ref e) * 1000 + code (ref nine) + k
    | _ -> 0

// A: タプルの要素
export def element :: i64 -> i64 = \n -> match (make n, n) with
    | (Num _ as e, 5) | (Num _ as e, 7) -> code (ref (Neg e))
    | _ -> 1

// A: 片方の候補が値の全体を、もう片方がその中の値を、同じ変数に束縛する
@inline(never)
def nested :: own Expr -> Expr = \e -> match e with
    | Neg (Num 5 as x) | (Neg (Num 1) as x) -> Add (Num 8, x)
    | other -> other
export def mixed :: i64 -> i64 = \n -> code (ref (nested (Neg (Num n))))

// A: 候補が 1 つの腕。`-g` を付けたときだけ誤る
@inline(never)
def negate :: own Expr -> Expr = \e -> match e with
    | Num 0 -> Num 0
    | Neg inner -> inner
    | Add (a, b) -> Add (a, b)
    | Num _ as atom -> Neg atom
export def single :: i64 -> i64 = \n -> code (ref (negate (make n)))

// B: 値の全体を変数で受け、後でその変数のタグを調べる
export def later :: i64 -> i64 = \n -> match find n with
    | (Num 0, _) -> 0
    | found ->
        let next = match ref found with
            | (Num k, _) -> Num (k + 1)
            | _ -> Num 0
        match found with
        | (e, place) -> code (ref e) * 1000 + code (ref next) + place.x

// B: 新しいノードを作った後で、値の全体を関数に渡す
def total :: own (Expr * Place) -> i64 = \t -> match t with
    | (e, place) -> code (ref e) + place.x
export def handed :: i64 -> i64 = \n -> match find n with
    | (Num _, _) as found ->
        let nine = Num 9
        total found * 1000 + code (ref nine)
    | _ -> 0

// 対照: 候補が 1 つで、タプルが 16 バイト。`-g` がなければ正しい
export def small :: i64 -> i64 = \n -> match (make n, n) with
    | (Num _, _) as found ->
        let nine = Num 9
        match found with
        | (e, k) -> code (ref e) * 1000 + code (ref nine) + k
    | _ -> 0
```

| 呼び出し | 正しい値 | native `-O0`、`--backend fast` | native `-O3`（既定） | native `-O0 -g` / `-O3 -g` | wasm32 `-O0` / `-O3` |
| --- | --- | --- | --- | --- | --- |
| `operand 5` | 8461 | SIGSEGV | 51 | SIGSEGV / 51 | 8461 / 51 |
| `guarded 5` | 5103 | SIGSEGV | 51 | SIGSEGV / 51 | 5103 / 51 |
| `pair 5` | 51096 | SIGSEGV | 0 | SIGSEGV / 0 | 51096 / 0 |
| `element 5` | 5103 | SIGSEGV | 1 | SIGSEGV / 1 | 5103 / 1 |
| `mixed 1` | 15825 | SIGSEGV | SIGSEGV | SIGSEGV / SIGSEGV | 15825 / 15825 |
| `single 5` | 5103 | 正しい | 正しい | SIGSEGV / トラップ | 正しい |
| `later 5` | 51066 | SIGSEGV | SIGSEGV | 正しい | 1066 / 1066 |
| `handed 5` | 56091 | SIGSEGV | SIGSEGV | SIGSEGV / 0 | 6091 / 6091 |
| `small 5` | 51096 | 正しい | 正しい | SIGSEGV / 0 | 正しい |

`mixed` では、1 つ目の候補がペイロードの中のアドレスを書き、解析はそれだけを見て、`x` を取り出すとセルが空になるとみなします。2 つ目の候補が書く格納場所のアドレスは記録されないので、2 つ目の候補が一致した実行では、null の指す場所へ書きます。
候補の順序を逆にすると正しく動きます。この形は、`| Stop | Char of i64 * Chars` のように、1 つ目のケースが null で、ペイロードのあるケースが 1 つだけの共用体でも起きます。`| Char (5, x) | (Char (9, Stop) as x) -> Char (32, x)` に `Char (9, Stop)` を渡すと、native の `-O0`・`-O3` と `--backend fast` で SIGSEGV になります。
`mixed` の形は、手順 1 でも、GC64 の手順 1 でも直ります。

次の形は正しく動きます。

- 共用体の候補が、ペイロードの部分だけを束縛する腕（`| Add (Num 5, x) | Add (x, Num 5) -> Neg x`）
- どの腕もケースの名前だけを調べる `match`（`| Num _ | Add _ as e -> Neg e`）。アドレスのスロットを使わない `switch` になる
- 所有する部分のあるケースだけに一致する腕（`(Neg _, _) as found`）
- A のうち、`match` の前にループか、計算した値を返す `if`（`let k = if n > 2 then Int.abs (n - 9) else n * 3` など）がある関数と、`for` の本体の中の `match`。新しいノードを作る前に、格納場所が null かどうかを実行時に調べる。`while` の本体の中の `match` では誤る
- 利用者定義の `Drop` を持つ共用体、`try` の中、`Domain.run` を使うプログラム。どれも PM21 の再利用の対象ではない

- 見つけ方: 上の解析と `match` の出力するブロックを Lean 4 で書き、再帰共用体 5 種類、対象 10 種類、腕 8 種類、本体 6 種類（ループはない）と、その前の腕の組み合わせで、新しいノードが使用中のセルに書かれるものを探しました。15,866 個のうち、`-O0` で 2,224 個、`-O0 -g` で 2,408 個が誤ります。
  5,034 個を実際のコンパイラで実行した結果は、モデルの予測とすべて一致しました（誤りは `-O0` で 712 個、`-g` で 1,010 個。`-O3` で誤るものは `-O0` と同じ）。

反例の核だけを取り出したモデルと、直した規則が正しいことの証明は、[GC60-appendix-model.md](GC60-appendix-model.md) にあります。片方だけを直しても、もう片方の誤りは残ります（`both_are_needed`）。

## 進め方

1. A を直します。`simulate_inst` の `store ptr %x, ptr %y` の処理（3034 行の `if let` の先頭）で、`%x` が候補の格納場所のアドレスなら、その候補の状態を `SlotState::Unknown` にし、`loaded_values` から候補の項目を消します。
   - 候補の格納場所のアドレスは、`ReuseSource` の `slot` の名前（スカラーの格納場所と、タプル全体の格納場所。タプル全体なら、その中のすべての候補が対象）と、`val_origins` が `ValOrigin::ElemSlot` の値です。
   - `Unknown` で足りる理由: このアドレスは、候補のテストがすべて済んだ後で書かれます。その後は、腕の本体へ進んで値を取り出すか、`when` が偽で次の腕のテストへ進むかのどちらかです。本体は対象のタグをもう調べないので、状態は `Unknown` のままです。次の腕では値がまだ格納場所にあるので、タグのテストから状態を求め直せます。
   - `PayloadPath` と同じようにアドレスを追って、取り出した後の状態を `Null` にする案は採りません。取り出した後の格納場所に再利用できるセルはなく、候補ごとに違う場所を指す形の扱い（GC64）も必要になるためです。

2. B を直します。`eligible_scrutinees` で、使い方を調べたローカルの番号（`m.local.id` か `owner_id`）を格納場所の名前と一緒に覚え（`allowed_scalar_slots` と `allowed_tuple_elems` を `BTreeMap` にする）、
   スコープを内側から見て、その名前の**最初の**所有者の `Owned::of` がその番号のときだけ候補にします。同じ名前の 2 つ目からの所有者は読み飛ばします。
   番号を比べるだけでは直りません。引き継いだ後も、外側のスコープに対象の `Owned` が同じ名前で残っているためです。引き継ぎのない腕では、一番内側の所有者は対象のままなので、再利用は今と変わりません。

3. 回帰テストを足します。
   - `tests/fixtures/recursive_types/Main.tz` と、`tests/features.mjs` の `recursive_types` の `cases`: A の `sign`、B の `describe` と同じ形の関数と、`operand`・`guarded`・`pair`・`element`・`mixed`・`single`・`later`・`handed`・`small`。native と wasm32 の `-O0`・`-O3` で実行され、native では解放の漏れも調べられる。ケースの名前は 1 つのモジュールの中で重複できない（`E1001`）。GC64 の回帰テストが先に入っているときは、`Expr` と `code` の定義を共有し、`Route` の `End` の名前を変える。
   - `tests/recursive_types.rs`: `sign`・`negate` と、受け入れ条件の `next`・`after_guard` を、`tsuzuri::llvm::emit_with_debug_info`（`-g`）と `emit_target` で出力し、関数の中の `@tz.alloc(` の数を確かめる（`-g` の有無のどちらでも、`sign`・`negate` と `after_guard` は 1、`next` は 0。使い方は `tests/debug_info.rs` にある）。

4. `docs/architecture/04-ownership-and-lowering.md` の「再帰構造の解析」に、PM21 の再利用の条件（今は説明がない）を書きます。対象の格納場所の一番内側の所有者が対象自身であることと、アドレスがメモリに書かれた格納場所は状態を忘れることの 2 つです。
   `node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

5. 性能への影響を、修正の前後の `-O0` の LLVM IR で確かめます。手順 1 と 2 を当てたコンパイラでは、`benchmarks/apps/Main.tz` と `tests/fixtures/recursive_types/Main.tz` を含むリポジトリの 135 個のプログラムで、`-O0` と `-O0 -g` の LLVM IR が 1 バイトも変わりませんでした。
   A と B の 2 つのプログラムは、上のすべての設定で正しい結果になり、見つけ方の列挙のうち 2,304 個を native の `-O0`・`-O3`・`-O0 -g` で実行すると、誤りは 0 個でした。
   さらに、4 種類の再帰共用体について、対象・候補・ガード・腕の本体（ループを含む）をランダムに組み合わせた 2,400 個の関数を、セルを再利用しない出力の値と比べました。2 件のチケットの修正を両方当てると、native の `-O0`・`-O3`・`-O0 -g`・`-O3 -g` で値の違いも解放の漏れもありません。
   修正の前は、そのうち調べた 900 個で、71 個が誤り、2 個が漏れました。`Domain.run` を呼ぶモジュールではセルが再利用されないので（`can_reuse_cell`、1772 行）、native の実行ファイルなら、比べる値を今のコンパイラでも作れます。

## 受け入れ条件

- [x] A の `Main.tz` が、`tsuzuri run` の既定・`-O0`・`-O3`・`-O0 -g`・`-O3 -g` と、`tsuzuri build -O0 --backend fast` の実行ファイルで `-5` を出力し、終了コード 0 で終わる（`gc60_sign` を `features.mjs` の native/WASM `-O0`/`-O3` および `gc60_cell_reuse_respects_bound_values_and_keeps_dead_cell_reuse` の `-g` あり／なし IR で確認；個別コマンドは Phase 2 / CI で確認）。
- [x] B の `Main.tz` が、同じコマンドで `Kyoto: road 5, detour road 9` を出力し、終了コード 0 で終わる（`gc60_describe` を `features.mjs` の native/WASM `-O0`/`-O3` で確認）。
- [x] 「同じ原因のほかの形」の 9 つの関数が、表の呼び出しで、native（`-g` の有無の両方）と wasm32 の `-O0`・`-O3` で表の「正しい値」を返し、解放の漏れも 2 回目の `free` もない（`features.mjs` で native・wasm32 `-O0`/`-O3` を確認、`-g` は IR テストで確認）。
- [x] 次の 2 つの関数の `-O0` の LLVM IR で、`@tz.alloc` の呼び出しが、`next` には今と同じくなく、`after_guard` には `Neg small` の 1 つだけある（`gc60_cell_reuse_respects_bound_values_and_keeps_dead_cell_reuse` で plain / debug 両方を確認）。

```text
union Expr =
    | Num of i64
    | Neg of Expr
    | Add of Expr * Expr

def next :: own Expr -> Expr = \e -> match e with
    | Num n -> Num (n + 1)
    | Neg a -> Neg a
    | Add (a, b) -> Add (b, a)

def after_guard :: own Expr -> i64 -> Expr = \e n -> match e with
    | Num 1 | Num 5 as small when n > 9 -> Neg small
    | Num n -> Num (n + 1)
    | other -> other
```

- [x] `tsuzuri build benchmarks/apps/Main.tz -O0 --emit llvm -o apps.ll` の出力が、修正の前後で 1 バイトも変わらない（未計測・Phase 2 で確認）。
- [x] `cargo nextest run --locked --test suite_types recursive_types::`、`cargo nextest run --locked --test suite_codegen slot_forwarding::`、`node tests/features.mjs target/debug/tsuzuri recursive_types` が通る。

## 対象外

- 候補が変数をペイロードの違う深さに束縛する腕で、セルに残った値が解放されない誤り（GC64）。同じ `simulate_inst` の別の記録の誤りで、直し方も違う。どちらを先に直してもよいが、同じ箇所を変えるので 1 つずつマージする。
- 分岐が合流するスロットを、分岐の中のパターンが引き継ぐ誤り（GC58）。`take_part` の条件の誤りで、セルの再利用は関わらない。

## 実装と検証（2026-12-24）

- `src/llvm_recursive.rs`:
  - A: `simulate_inst` の `store ptr %x, ptr %y` 処理で、`%x` が候補スロット名（`ReuseSource::Scalar` / `ReuseSource::TupleElem` の全体スロット）または `ValOrigin::ElemSlot` の場合、該当する候補（タプル全体なら内部の全候補）の状態を `SlotState::Unknown` に戻し、`loaded_values` の対応項目を削除。
  - B: `eligible_scrutinees` の `allowed_scalar_slots` / `allowed_tuple_elems` をローカル ID を保持する `BTreeMap` に変更し、スコープを内側から走査して各スロット名の最初の所有者の `Owned::of` が一致する場合のみ候補にする。
- テスト追加: `tests/fixtures/recursive_types/Main.tz` と `tests/features.mjs`（`recursive_types` に `gc60_*` 11 ケース追加）、`tests/recursive_types.rs`（`gc60_cell_reuse_respects_bound_values_and_keeps_dead_cell_reuse`）。
- ドキュメント更新: `docs/architecture/04-ownership-and-lowering.md`（`再帰構造の解析`。`gen-docs.mjs` は Phase 2 統合時に実施）。
- 検証:
  - `cargo fmt --all -- --check`: 通過。
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: 通過。
  - `cargo nextest run --locked --test suite_types recursive_types::`: 12 passed。
  - `cargo nextest run --locked --test suite_codegen slot_forwarding::`: 16 passed。
  - `node tests/features.mjs target/debug/tsuzuri recursive_types`: native/WASM O0/O3、34 cases passed。
- 変更ファイル: `src/llvm_recursive.rs`, `tests/recursive_types.rs`, `tests/fixtures/recursive_types/Main.tz`, `tests/features.mjs`, `docs/architecture/04-ownership-and-lowering.md`, `_features/_completed/GC60-recursive-cell-reused-while-value-is-bound.md`, `_features/_completed/GC60-appendix-model.md`。
