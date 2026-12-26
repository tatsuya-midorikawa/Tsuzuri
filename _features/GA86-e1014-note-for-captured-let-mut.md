# GA86: 匿名関数・`let rec`・`tzroutine` の本体から捕捉した `let mut` 変数全体へ書き込むと、`E1014` の note が `let mut` の宣言を指して「`mut` なしで宣言した」と表示し、help がすでに書いてある `let mut` を勧める

| 項目 | 内容 |
| --- | --- |
| ID | GA86 |
| 分類 | 不具合（診断の内容の誤り。`E1014` の `related` と `help` が、指している宣言と合わない） |
| 優先度 | P3（プログラムは仕様どおり `E1014` で拒否され、誤るのは note と help の内容だけ） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 関連 | [G22](_completed/G22-diagnostic-v2.md)（note と help を付ける条件を決めたチケット）, [A39](_completed/A39-field-exclusive-borrow.md)（フィールドを経由する経路だけ、捕捉を判定するように直したチケット）, [A52](_completed/A52-scoped-callback-exclusive-borrow-capture.md)（直列コールバックに直接書いたラムダから外側の `let mut` へ書けるようにしたチケット） |
| 親 | [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（`E1014` での拒否、コード、kind、主の位置は変えない。`related` と `help` を G22 と A39 が決めた条件にそろえる修正で、文言は `docs/stability.md:40` で保証の対象外） |
| 影響 | 関数値にする匿名関数（`let` で束縛する、結果として返す）、ローカルな `let rec`、`tzroutine` の本体で、捕捉した変数そのもの（フィールドや要素を経由しない）へ代入・複合代入するか、`ref mut` を取るプログラム。テキスト出力の `note:`・`help:` と、`--json` の `related`・`help` が誤る（`tsuzuri lsp` の `relatedInformation` は未確認） |
| 主な影響ファイル | `src/ownership/checker_body.rs`（`access_except` の `MutateImmutableValue` の組み立て、`:1848-1988`）, `tests/diagnostic_v2.rs`, `src/explain/mutate_immutable_value.md`, `docs/language/07-diagnostics.md` |
| 再現 | 「現状」を参照 |

## 現状

捕捉した変数への書き込みを拒否することは、`docs/language.md:1394` が定めています。

> 捕捉された変数は環境内部で常に不変（immutable）として扱われます。外側スコープで宣言された可変変数 `let mut` を捕捉した場合であっても、匿名関数の内部からその外側の変数を再代入して書き換えることはできません。

コンパイラはこの書き込みを `E1014`（kind `mutate_immutable_value`）で拒否します。コード・kind・主の位置は正しく、誤っているのは、診断に付く `related`（テキスト出力の `note:`）と `help` です。

再現は、HEAD `e01404da` の `target/debug/tsuzuri`（`tsuzuri 2026.12.22+stable.1`、macOS arm64）で、プログラムを 1 個ずつ別のディレクトリに `Main.tz` として置き、そのディレクトリで実行した結果です。マニフェストのないソースは edition 2028 で読まれます（`src/syntax.rs:37` の `Edition::LATEST`）。`Debug.print` は標準エラー出力へ書きます。

### 欠陥 1: フィールドのない経路が捕捉を判定せず、`let mut` の宣言に「`mut` なしで宣言した」の note を付ける（`src/ownership/checker_body.rs:1849-1880`）

- 所有権検査は、ラムダの本体を、捕捉・`let rec` グループの関数・仮引数をこの順に仮引数とする関数として検査します（`src/ownership/checker_body.rs:10441-10458`。`Contract { captures: captured, .. }`）。`capture_roots` は、先頭 `contract.captures` 個の仮引数の集合です（`src/ownership.rs:1603-1607`）。
- 捕捉は外側の局所変数の複製で、名前と宣言の span を保ち、`mutable` が `false` になります（`src/closures.rs:296-303`。`let mut capture = local.clone();` と `capture.mutable = false;`。その間の行が書き換える `capture` のフィールドは、型の `ty` だけです）。
- `access_except`（`src/ownership/checker_body.rs:1610`）は、排他のアクセスと書き込みで、根の局所変数が可変でないとき `MutateImmutableValue` を作ります（`:1848`）。経路にフィールドがない場合（`:1849-1880`、`if !has_fields`。`k = v`、`k += v`、`ref mut k`）は、根の局所変数が `via.is_empty() && !local.mutable && local.span.end > local.span.start && !local.name.starts_with('$')` を満たすと（`:1855-1865`）、`RelatedRole::DeclaredHere` の `'{}' is declared here without 'mut'` を `local.span` に付け、help を `declare '{}' with 'let mut', or take it by 'ref mut'` にします（`:1866-1876`）。この分岐は `self.capture_roots` を調べません。
- 捕捉は `!local.mutable` を満たし、span は外側の宣言の位置です。そのため、`let mut k` の `k` を指して「`mut` なしで宣言した」と表示し、help の前半はすでに書いてある `let mut` を勧めます。
- フィールドを経由する場合（`:1925-1986`。`self.field_borrows` が真の分岐）は、`captured_name`（`:1931-1949`）が `self.capture_roots` を調べ、捕捉なら related を付けずに、help を `a closure captures '{name}' as an immutable value; pass it by 'ref mut' as an argument instead` にします（`:1953-1957`）。[A39](_completed/A39-field-exclusive-borrow.md) が足した判定です。
- [A39](_completed/A39-field-exclusive-borrow.md) は、この原因を `_features/_completed/A39-field-exclusive-borrow.md:165` に「捕捉した持ち主は持ち主と同じ名前と宣言の位置を持つ不変の局所なので、今の related の条件（7435〜7457 行）をそのまま使うと、`let mut b` を指して「`mut` なしで宣言した」と誤って書く。」と書いたうえで、フィールドを経由する経路だけを直し、「経路にフィールドがない場合は今のまま（baseline）」としました。理由は、`let x = 1` の `x = 2` の出力（`tests/diagnostic_baseline/mutate_immutable_value`）を変えないことです（`:166`）。捕捉の場合の出力を残すとは決めていません。
- 捕捉の場合の出力を検査するテストはありません。`tests/diagnostic_v2.rs:697-712` と `tests/diagnostic_baseline/baseline.jsonl:25` は、捕捉のない `let` だけを検査します。help の `as an immutable value` を検査するテストもありません。

再現 1a（`let` で束縛したラムダの中の代入）:

```text
def t :: i64 -> i64 = \n ->
    let mut k = 1
    let f = \x ->
        k = k + x
        k
    f n
Debug.print (t 2)
```

コマンド: `target/debug/tsuzuri check Main.tz`

観測した結果（終了コード 1）:

```text
./Main.tz:4:9: error[E1014]: mutable access requires 'let mut' or an exclusive reference ('ref mut' or '&mut'); record fields, array elements, and list elements are immutable
  4 |         k = k + x
    |         ^
  note: 'k' is declared here without 'mut'
    --> ./Main.tz:2:13
  2 |     let mut k = 1
    |             ^
  help: declare 'k' with 'let mut', or take it by 'ref mut'
```

`target/debug/tsuzuri check Main.tz --json` の結果（終了コード 1、1 行）:

```text
{"severity":"error","code":"E1014","message":"mutable access requires 'let mut' or an exclusive reference ('ref mut' or '&mut'); record fields, array elements, and list elements are immutable","path":"./Main.tz","span":{"start":72,"end":81,"line":4,"column":9,"end_line":4,"end_column":18},"kind":"mutate_immutable_value","related":[{"role":"declared_here","message":"'k' is declared here without 'mut'","path":"./Main.tz","span":{"start":40,"end":41,"line":2,"column":13,"end_line":2,"end_column":14}}],"help":"declare 'k' with 'let mut', or take it by 'ref mut'"}
```

期待する結果は、同じ位置の `E1014`（kind `mutate_immutable_value`）で、`related` を持たず、help がフィールドを経由する経路と同じ `a closure captures 'k' as an immutable value; pass it by 'ref mut' as an argument instead` であることです。根拠は次のとおりです。

- `docs/language.md:6881` は、関連する位置を持つ診断として「`let` で宣言した変数への可変アクセス（宣言）」を挙げています。同じ文書は、可変の宣言を「可変変数 `let mut`」と書き分けています（`:1394`）。`let mut` で宣言した変数の捕捉は、この一覧に入りません。
- `docs/language.md:6876` は、`help` を「1 行の直し方」と定めています。help の前半（`declare 'k' with 'let mut'`）は、プログラムがすでに満たしています。後半（`take it by 'ref mut'`）は、`ref mut k` を引数として渡す形（対照 C）なら通りますが、`let r = ref mut k` を関数値で捕捉する形は `E1005` です（`docs/language.md:1416`）。
- `_features/_completed/G22-diagnostic-v2.md:238` は、note の条件を「アクセスする場所が `let` で宣言した immutable な局所変数（`via` が空、フィールドなし、名前が `$` で始まらず、span が空でない）なら `DeclaredHere`: `'{name}' is declared here without 'mut'`」と決めています。`let mut k` はこの変数に当たりません。
- `_features/_completed/A39-field-exclusive-borrow.md:165` は、同じ出力を「誤って書く」と書いています（上の引用）。

再現 1b（捕捉した変数の `ref mut` を関数へ渡す）:

```text
def bump :: ref mut i64 -> unit = \r -> { deref r = deref r + 1 }
def t :: i64 -> i64 = \n ->
    let mut k = 1
    let f = \x ->
        bump (ref mut k)
        k + x
    f n
Debug.print (t 2)
```

再現 1c（ローカルな `let rec` の中の代入）:

```text
def t :: i64 -> i64 = \n ->
    let mut k = 1
    let rec go = \m ->
        if m == 0 then k
        else
            k = k + m
            go (m - 1)
    go n
Debug.print (t 2)
```

再現 1d（`tzroutine` の本体の中の代入）:

```text
def t :: i64 -> i64 = \n ->
    let mut k = 1
    let h = tzroutine {
        k = k + n
    }
    k
Debug.print (t 2)
```

再現 1e（トップレベルの文）:

```text
let mut n = 0
let bump = \x -> n = n + x
bump 2
n
```

再現 1f（ラムダの中のラムダ）:

```text
def t :: i64 -> i64 = \n ->
    let mut k = 1
    let f = \x ->
        let g = \y ->
            k = k + y
            k
        g x
    f n
Debug.print (t 2)
```

再現 1g（関数の結果として返すラムダ）:

```text
def mk :: unit -> (i64 -> i64) = \() ->
    let mut k = 1
    \x ->
        k = k + x
        k
Debug.print ((mk ()) 2)
```

再現 1h（レコードの変数全体への代入）:

```text
record P { x: i64, y: i64 }
def t :: i64 -> i64 = \n ->
    let mut p = P { x: 1, y: 2 }
    let f = \d ->
        p = P { x: d, y: 2 }
        p.x
    f n
Debug.print (t 2)
```

再現 1b〜1h と次の変形は、`target/debug/tsuzuri check Main.tz` で、どれも `E1014` を 1 件だけ報告して終了コード 1 で終わります。主のメッセージは再現 1a と同じです。note は `'<変数名>' is declared here without 'mut'`、help は `declare '<変数名>' with 'let mut', or take it by 'ref mut'` で、note の位置は `let mut` の宣言の変数名です。

| 形 | プログラム | `E1014` の位置 | note の位置（その行） |
| --- | --- | --- | --- |
| `ref mut` | 再現 1b | 5:14 | 3:13（`let mut k = 1`） |
| `let rec` | 再現 1c | 6:13 | 2:13（`let mut k = 1`） |
| `tzroutine` | 再現 1d | 4:9 | 2:13（`let mut k = 1`） |
| トップレベル | 再現 1e | 2:18 | 1:9（`let mut n = 0`） |
| 入れ子のラムダ | 再現 1f | 5:13 | 2:13（`let mut k = 1`） |
| 返すラムダ | 再現 1g | 4:9 | 2:13（`let mut k = 1`） |
| レコード全体 | 再現 1h | 5:9 | 3:13（`let mut p = P { x: 1, y: 2 }`） |
| 複合代入 | 再現 1a の 4 行目を `        k += x` に替える | 4:9 | 2:13（`let mut k = 1`） |
| 型注釈のある束縛 | 再現 1a の 3 行目を `    let f: i64 -> i64 = \x ->` に替える | 4:9 | 2:13（`let mut k = 1`） |
| `string` の変数 | 再現 1a の 2 行目を `    let mut s = "a"`、4 行目を `        s = "bb"`、5 行目を `        s.length + x` に替える | 4:9 | 2:13（`let mut s = "a"`） |
| `let rec` の複合代入 | 再現 1c の 6 行目を `            k += m` に替える | 6:13 | 2:13（`let mut k = 1`） |
| `let rec` が借用で捕捉する `string`（`docs/language.md:6553`） | 再現 1c の 2 行目を `    let mut s = "a"`、4 行目を `        if m == 0 then s.length`、6 行目を `            s = "bb"` に替える | 6:13 | 2:13（`let mut s = "a"`） |

起きる条件と起きない条件は次のとおりです。

- 起きるのは、`let` で束縛するラムダ（型注釈の有無によらず、入れ子も含む）、関数の結果として返すラムダ、ローカルな `let rec`、`tzroutine { ... }` のどれかの本体に、捕捉した変数そのものへの代入・複合代入・`ref mut` の取得がある場合です。関数の中でもトップレベルの文でも起きます。
- 再現 1a・1b・1c・1e・1f・1h と複合代入の形は、2 つの指摘の検証者（再現の検証者と仕様の検証者）の少なくとも 1 人が実行しました。起票時にこれらを再実行して同じ結果を得たうえで、再現 1d・1g と表の残りの変形を足しました。検証者の `tzroutine` のプログラムは本体の最後の式が `i64` で `E1003` も出るので、再現 1d は本体を代入だけにしています。
- 再現 1a は、`check Main.tz --target wasm32`・`--target wasm64` と `run Main.tz -O0`・`-O3` でも同じ診断で、終了コード 1 でした。診断は所有権検査が出すので、実行した範囲では、ターゲットと最適化レベルによる違いはありません。
- フィールド・要素を経由する書き込みでは起きません（対照 A、次の表）。
- 捕捉がなければ起きません（次の表）。
- 呼び出しの実引数として直接書いたラムダは、別の経路で検査されます。直列コールバックの位置なら、外側の `let mut` への代入は受理されます（[A52](_completed/A52-scoped-callback-exclusive-borrow-capture.md)、`docs/language.md:2984` の OWN-036、`src/closures.rs:264-286`。対照 B）。直列と示せない位置（`Seq.once n |> Seq.map (\x -> { k = k + x; x })`）は `E1005`（`cannot capture ref mut i64 in a reusable function; exclusive borrows can only be captured by synchronous, non-escaping, serial callbacks`）です。

対照 A（フィールドを経由する書き込み。捕捉を示す help が出て、note は出ない）:

```text
record P { x: i64, y: i64 }
def t :: i64 -> i64 = \n ->
    let mut p = P { x: 1, y: 2 }
    let f = \d ->
        p.x = p.x + d
        p.x
    f n
Debug.print (t 2)
```

`target/debug/tsuzuri check Main.tz` の結果（終了コード 1）:

```text
./Main.tz:5:9: error[E1014]: mutable access requires 'let mut' or an exclusive reference ('ref mut' or '&mut')
  5 |         p.x = p.x + d
    |         ^
  help: a closure captures 'p' as an immutable value; pass it by 'ref mut' as an argument instead
```

`--json` の出力は `related` キーを持ちません。再現 1h と対照 A は、同じ捕捉した変数 `p` への書き込みで、違いは経路にフィールドがあるかどうかだけです。

対照 B（直列コールバックに直接書いたラムダ。受理される）:

```text
def apply :: (i64 -> unit) -> i64 -> unit = \f x -> f x
def t :: i64 -> i64 = \n ->
    let mut k = 1
    apply (\x -> { k = k + x }) n
    k
Debug.print (t 2)
```

`target/debug/tsuzuri run Main.tz` は `3` を出力します（終了コード 0）。

対照 C（`ref mut` を引数として渡す。受理される）:

```text
def t :: i64 -> i64 = \n ->
    let mut k = 1
    let f = \(r: ref mut i64) x ->
        deref r = deref r + x
        ()
    f (ref mut k) n
    k
Debug.print (t 2)
```

`target/debug/tsuzuri run Main.tz` は `3` を出力します（終了コード 0）。フィールドを経由する経路の help（`pass it by 'ref mut' as an argument instead`）が勧める形です。

そのほかの対照の結果です。

| 形 | プログラム | 結果 |
| --- | --- | --- |
| 要素への代入 | 再現 1a の 2 行目を `    let mut xs = [1, 2, 3]`、4 行目を `        xs[0] = x`、5 行目を `        xs[0]` に替える | `E1014`（4:9）、note なし、help は `a closure captures 'xs' as an immutable value; pass it by 'ref mut' as an argument instead` |
| フィールドの `ref mut` | 再現 1b の 3 行目を `    let mut p = P { x: 1, y: 2 }`、5 行目を `        bump (ref mut p.x)`、6 行目を `        p.x + x` に替え、先頭に `record P { x: i64, y: i64 }` の行を足す | `E1014`（6:14）、note なし、help は `a closure captures 'p' as an immutable value; ...` |
| 読むだけのラムダ | 再現 1a の 4〜5 行目を `        k + x` の 1 行に替える | 診断なし（終了コード 0） |
| 捕捉のない `let mut` | 再現 1a の 3〜6 行目を `    k = k + n` と `    k` の 2 行に替える | 診断なし（終了コード 0） |
| 捕捉のない `let` | 上の形の 2 行目を `    let k = 1` に替える | `E1014`（3:5）、note は 2:9（`let k = 1`）、help は `declare 'k' with 'let mut', or take it by 'ref mut'`。note は事実と合う |
| `Array.iter` へ直接書いたラムダ | 対照 B の 4 行目を `    Array.iter (\x -> { k = k + x }) [n, n]` に替え、1 行目（`def apply` の行）を削る | 受理。`run Main.tz` は `5` を出力 |
| `ref mut` の束縛を捕捉 | 再現 1a の 3 行目の前に `    let r = ref mut k` を足し、ラムダの本体を `        deref r = deref r + x` と `        deref r` に替える | `E1005`（`cannot capture ref mut i64 in a reusable function; ...`） |

### 欠陥 2: 捕捉した `let`（`mut` なし）と捕捉した仮引数では、help の前半に従っても `E1014` が残る（`src/ownership/checker_body.rs:1866-1876`）

欠陥 1 と同じ分岐が、捕捉した変数の宣言に `mut` がない場合も同じ note と help を付けます。この場合、note は事実と合います。help の前半（`declare 'k' with 'let mut'`）に従って宣言を `let mut` にすると再現 1a のプログラムになり、`E1014` は消えません。

再現 2a（捕捉した `let`）:

```text
def t :: i64 -> i64 = \n ->
    let k = 1
    let f = \x ->
        k = k + x
        k
    f n
Debug.print (t 2)
```

コマンド: `target/debug/tsuzuri check Main.tz`

観測した結果（終了コード 1）:

```text
./Main.tz:4:9: error[E1014]: mutable access requires 'let mut' or an exclusive reference ('ref mut' or '&mut'); record fields, array elements, and list elements are immutable
  4 |         k = k + x
    |         ^
  note: 'k' is declared here without 'mut'
    --> ./Main.tz:2:9
  2 |     let k = 1
    |         ^
  help: declare 'k' with 'let mut', or take it by 'ref mut'
```

再現 2b（捕捉した仮引数）:

```text
def t :: i64 -> i64 = \n ->
    let f = \x ->
        n = n + x
        n
    f 1
Debug.print (t 2)
```

`target/debug/tsuzuri check Main.tz` は、3:9 に同じ `E1014` を報告し、note（`'n' is declared here without 'mut'`）は 1:24 の仮引数 `n` を指し、help は `declare 'n' with 'let mut', or take it by 'ref mut'` です（終了コード 1）。

期待する結果は、欠陥 1 と同じく、`related` を持たず、help が `a closure captures '<変数名>' as an immutable value; pass it by 'ref mut' as an argument instead` であることです。根拠は次のとおりです。

- `docs/language.md:6876` は `help` を「1 行の直し方」と定めています。書き込みを拒否する理由は捕捉であり（`docs/language.md:1394`）、宣言に `mut` を足しても直りません。
- フィールドを経由する経路は、捕捉した変数の宣言に `mut` がない場合も、note を付けずに捕捉の help を出します。再現 2a の 4 行目を `p.x = p.x + x`（`p` は `let p = P { x: 1, y: 2 }`）の形にしたプログラムと、仮引数 `p: P` を捕捉して `p.x = p.x + d` と書いたプログラムで確認しました。[A39](_completed/A39-field-exclusive-borrow.md) の決定（`_features/_completed/A39-field-exclusive-borrow.md:361`）は、「閉包が捕捉した持ち主」に related を付けないことを、宣言の `mut` の有無で分けていません。

起きる条件は欠陥 1 と同じで、捕捉した変数の宣言が `let`（`mut` なし）か仮引数である点だけが違います。検証者が再現 2a と再現 2b を実行し、起票時に再実行して同じ結果を得ました。捕捉でない変数（ラムダ自身の仮引数 `x` への `x = x + 1`、捕捉のない `let k`）の note と help は、このチケットで変えません。

### 形式モデルでの反例

Lean 4 のモデルは 2 つあり、どちらも `src/ownership/checker_body.rs:1848-1986` の条件を真偽値の関数に写したものです。1 つ目（`SelfTail.lean` の E 節）の `implNoteNoField` はフィールドのない経路が note を付ける条件（`:1855-1865`）、`noteIsTrue` は「宣言に `mut` がない」を表します。2 つ目（`TypeInferencePass2.lean` の Part G）の `diag` は、note を付けるかどうかと help の種類の組を返し、`truthful` は「note が付くなら宣言に `mut` がない」を表します。次の定理は、捕捉した `let mut` の変数で、note が付き、その内容が偽になることを述べます。

```text
def cexCapture : RootLocal :=
  { mutableHere := false, isCapture := true, declaredMut := true, spanNonEmpty := true,
    dollarName := false }
theorem cex_no_field_note_on_captured_mut :
    cexCapture.wf = true ∧ implNoteNoField true cexCapture = true ∧ noteIsTrue cexCapture = false
theorem cex_note_false_for_captured_let_mut :
    truthful { hasFields := false, captured := true, declMut := true } = false ∧
    diag { hasFields := false, captured := true, declMut := true } = (true, .declareLetMut)
```

F* の次の補題（`ConventionsAndRollback.fst` の Part G と `SelfTailF.fst` の E 節）は、同じ反例と、偽の note が付く変数は捕捉に限ることを述べます。

```text
let cex_note_false_for_captured_let_mut ()
  : Lemma (let a = { has_fields = false; captured = true; decl_mut = true } in
           (diag a).note /\ a.decl_mut /\ (diag a).text == DeclareLetMut)
let lemma_no_field_false_note_is_capture (via_empty: bool) (l: wf_local)
  : Lemma ((impl_note_no_field via_empty l /\ l.declared_mut) ==> l.is_capture)
```

同じモデルで、フィールドを経由する経路の note は偽にならないこと（`field_path_note_is_true`、`note_truthful_on_field_paths`）、捕捉でない変数の note は偽にならないこと（`note_truthful_without_capture`）、捕捉を先に判定する規則なら偽の note が付かず、捕捉でない変数の診断は変わらないこと（`fixed_no_field_note_is_true`、`fixed_note_truthful`、`fixed_agrees_where_truthful_and_uncaptured`）が証明されています。モデルは 1 つの条件を 3〜5 個の真偽値で表したもので、検証者はモデルの条件がソースの条件と一致することを読み合わせて確認しました。

## 進め方

1. **捕捉の判定を 2 つの経路で共有する（`src/ownership/checker_body.rs:1931-1949`）**
   - `captured_name` の計算（`via` が空なら根の局所変数が `capture_roots` にあるか、空でなければ `via` の loan の根が `capture_roots` にあるか。名前が `$` で始まるものは除く）を、`Checker` のメソッドに取り出す（名前の例: `captured_owner_name(&self, place: &Place, via: &BTreeSet<usize>) -> Option<String>`）。フィールドを経由する経路（`:1931-1957`）は、このメソッドを呼ぶ形に替える。
   - help の文 `a closure captures '{name}' as an immutable value; pass it by 'ref mut' as an argument instead` を作る箇所も 1 つにする。2 つの経路の文言が再び分かれないようにするためである。
2. **フィールドのない経路で、捕捉を先に判定する（`:1849-1880`）**
   - 手順 1 のメソッドが `Some(name)` を返したら、`declared`（`:1855-1865`）を使わず、related を付けずに手順 1 の help を付ける。`None` のときは、今の `match declared`（`:1866-1880`）をそのまま使う。
   - 主のメッセージ（`:1852`）、kind、コード、主の位置は変えない。`tests/mutable_slices.rs` などがメッセージの断片 `mutable access requires 'let mut'` を照合している。
   - この変更で、欠陥 1（宣言が `let mut`）と欠陥 2（宣言が `let`・仮引数）の両方が、フィールドを経由する経路と同じ出力になる。捕捉のない `let x = 1` の `x = 2` は `None` の側を通るので、出力は変わらない。
   - フィールドのない経路は、今は `via` が空でないと `write through a 'let mut' variable ...` の help を出す。メソッドの共有で、`via` の loan の根が捕捉のときは捕捉の help に変わる。この変更で期待値が変わる既存のテストがあれば、PR の説明に書く。
   - 表の「`let rec` が借用で捕捉する `string`」の形は、`via` が空で note が付いている（根は捕捉の仮引数そのもの）。この形でメソッドが `Some` を返すことを、手順 3 のテストで確認する。返さない場合は、根が `capture_roots` に入る条件を調べ、メソッドの判定を足す。
3. **回帰テストを追加する（`tests/diagnostic_v2.rs`。`suite_frontend` に含まれる）**
   - 再現 1a〜1h、表の変形 5 個、再現 2a・2b のそれぞれについて、`first(SOURCE, "E1014")` の `related` が空で、`help` が `a closure captures '<変数名>' as an immutable value; pass it by 'ref mut' as an argument instead` であること、主の span の行が「現状」に書いた位置の行（再現 1a・2a・2b は観測した結果、ほかは表）と一致することを確認する。既存の `immutable_access_names_the_declaration`（`:697-712`）と同じ書き方にする。
   - 対照 A と、要素への代入・フィールドの `ref mut` の対照が、今と同じ出力（related なし、捕捉の help）であることを確認する。この help を検査するテストは今はない。
   - 捕捉のない `let`（`immutable_access_names_the_declaration` の `BORROW3`）の note と help が変わらないことを確認する。ラムダ自身の仮引数への代入（`let f = \x ->` の本体の `x = x + 1`）が、今と同じ note（`'x' is declared here without 'mut'`）と help のままであることを足す。
   - 再現 1a を `check_cli(&[("Main.tz", SOURCE)], true)`（`:520-549`）で実行し、JSON の行が `related` キーを持たないことを確認する。
   - 対照 B・対照 C・`Array.iter` の対照が診断なしで通ることを、`analyze_all(SOURCE)` が `Ok` を返すことで確認する。
   - `tests/diagnostic_baseline/baseline.jsonl` には捕捉の場合を足さない。このファイルは G23 より前のコンパイラの出力の記録で、`tests/diagnostic_kinds.rs:268-278` が 48 件であることを検査している。`mutate_immutable_value` の行（`:25`）は捕捉のない `let` なので、変更は要らない。
4. **`tsuzuri explain` の説明を更新する（`src/explain/mutate_immutable_value.md`）**
   - `## Why` に、関数値・`let rec`・`tzroutine` の本体が捕捉した変数は宣言が `let mut` でも不変であること、`ref mut` の引数で渡すか、直列コールバックの位置にラムダを直接書けば外側の `let mut` へ書けることを、英語で 1〜2 文足す。`## Bad` と `## Good` の例は変えない。`tests/explain.rs`（`pages_have_the_required_shape`、`every_page_example_behaves`）が通ることを確認する。
5. **文書を更新する**
   - `docs/language/07-diagnostics.md:43`（`docs/language.md:6881` の元）の「`let` で宣言した変数への可変アクセス（宣言）」に、捕捉した変数への可変アクセスは関連する位置を持たず、`help` が捕捉を示すことを書き足す。`node scripts/gen-docs.mjs` で `docs/language.md` を作り直す。
   - `tsuzuri-docs` は、`grep -rnE "E1014|let mut" docs/expressions/lambdas.md docs/concurrency/tzroutine.md docs/compiler/diagnostics.md` で該当箇所を探す。`docs/expressions/lambdas.md:148` は「再利用可能な関数値内での書き換えは `E1005`」と書いているが、`let` で束縛したラムダの中の代入（再現 1a）にコンパイラが報告するのは `E1014` である（`docs/concurrency/tzroutine.md:99` は `E1014` と書いている）。`E1005` になるのは、直列と示せないコールバックの位置に直接書いたラムダである。この行を、2 つの場合を書き分ける形に直す。note と help の文言を引用しているページはない。
6. **検証する**
   - `cargo nextest run --locked --test suite_frontend` と `cargo nextest run --locked --test suite_ownership` を実行する。続けて AGENTS.md の T2（`cargo clippy --workspace --all-targets -- -D warnings`、`cargo nextest run --locked --workspace`、`node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs`）と `node scripts/check-pr-ready.mjs` を実行する。

## 受け入れ条件

- [ ] 再現 1a〜1h と「現状」の表の変形 5 個で、`target/debug/tsuzuri check Main.tz` が「現状」と同じ位置（再現 1a は 4:9、ほかは表の位置）の `E1014` を 1 件だけ報告し、出力に `note:` の行がなく、`help:` の行が `a closure captures '<変数名>' as an immutable value; pass it by 'ref mut' as an argument instead` である（終了コード 1）。
- [ ] 再現 1a の `target/debug/tsuzuri check Main.tz --json` の行が、`"code":"E1014"` と `"kind":"mutate_immutable_value"` を持ち、`related` キーを持たず、`help` が上の文である。
- [ ] 再現 2a・2b で、`target/debug/tsuzuri check Main.tz` が同じ位置（4:9、3:9）の `E1014` を報告し、`note:` の行がなく、`help:` の行が上の文（変数名は `k`、`n`）である。
- [ ] 対照 A、要素への代入の対照、フィールドの `ref mut` の対照の出力が、「現状」に書いた出力と同じである。
- [ ] 捕捉のない `let` の対照が、今と同じ note（2:9）と help（`declare 'k' with 'let mut', or take it by 'ref mut'`）を出す。`git diff --exit-code tests/diagnostic_baseline/baseline.jsonl` が差分なしで終わる。
- [ ] 対照 B・対照 C・`Array.iter` の対照で、`target/debug/tsuzuri run Main.tz` が `3`・`3`・`5` を出力する（終了コード 0）。読むだけのラムダと捕捉のない `let mut` の対照が、`check Main.tz` で診断なしで終わる。
- [ ] `cargo nextest run --locked --test suite_frontend` が、追加したテストと `diagnostic_v2::immutable_access_names_the_declaration`・`diagnostic_kinds::baseline_diagnostics_are_unchanged` を含めて通る。`cargo nextest run --locked --test suite_ownership` が通る。
- [ ] `target/debug/tsuzuri explain mutate_immutable_value` の `## Why` が捕捉した変数の場合を説明している。
- [ ] `node scripts/gen-docs.mjs --check` と `node scripts/check-cli-docs.mjs` が通る。

## 対象外

- 捕捉した変数への書き込みを `E1014` で拒否する規則（`docs/language.md:1394`）と、直列コールバックに直接書いたラムダが外側の `let mut` へ書ける規則（OWN-036）は変えません。直列コールバックの解析が `match` のパターンにあるアクティブパターンの呼び出しを調べない欠陥は [GA74](_completed/GA74-serial-callback-analysis-skips-active-pattern-steps.md) が扱います。
- `let mut` のレコードのフィールドへの複合代入が `E1014`・`E1012` で拒否される欠陥と、その help が原因と合わない点は [GA81](_completed/GA81-compound-assignment-to-let-mut-record-field.md) が扱います。
- 主のメッセージ（`mutable access requires 'let mut' or an exclusive reference ...`）の文言は変えません。
- `tzroutine` の本体に合わせた help の文言は扱いません。`tzroutine` の本体は引数を取らないので、`pass it by 'ref mut' as an argument instead` はそのままでは使えません。フィールドを経由する経路は、HEAD でも `tzroutine` の本体にこの help を出します（再現 1d の 4 行目を、レコード `p` のフィールドへの `p.x = p.x + n` に替えた形で確認しました）。このチケットは 2 つの経路の出力をそろえるところまでを扱い、`tzroutine` 用の文言は別に判断します。
- 捕捉でない変数（ラムダ自身の仮引数、捕捉のない `let`）の note と help は変えません。
- 共有参照を捕捉して `deref r = x` と書く形は、kind `mutate_through_shared_reference` の別の診断（`cannot mutate or exclusively reborrow through a shared reference`）で、このチケットの対象ではありません。

## 追加の調査結果（2026-12-23）

HEAD `53d32133` のコンパイラ（`2026.12.22+stable.1`、macOS arm64）で確かめました。「進め方」1・2 の修正は、ソースの複製に当てて試しました。

### 呼び出しの実引数に直接書いたラムダでも起きる

「現状」の「直列と示せない位置（…）は `E1005`」は、呼び出し先が組み込み関数のときには成り立ちません。次のプログラムは、欠陥 1 と同じ誤った `note` と `help` を付けた `E1014`（3:36）になります。

```text
def main :: unit -> i32 = \() ->
    let mut seen = 0
    let _r = Parallel.map (\x -> { seen += 1; x }) [10, 20, 30]
    0
```

`let mut seen` へ `seen += 1` と書くラムダを、組み込みの関数に直接渡した結果です。

| 呼び出し | 今の結果 |
| --- | --- |
| `Parallel.map`、`Parallel.init`、`Domain.run` | `E1014` と、誤った `note`・`help` |
| `List.map`、`List.fold` | 同じ。ただし、拒否すること自体が誤りで、GB15 が受理するように直す |
| `Array.map`、`Array.filter`、`Array.init`、`Array.sort_by`、`List.filter`、`List.exists`、`Maybe.map`、`FixedArray.init`、`new [i64] (3, …)`、`Mutex.with_lock` | 受理 |
| `IO.map` | `E1005` |

そのため、「進め方」5 で `tsuzuri-docs/docs/expressions/lambdas.md` を直すときは、「直列と示せない位置に直接書いたラムダは `E1005`」とだけ書かず、`Parallel.*` と `Domain.run` のコールバックの中の代入が `E1014` になることも書きます。同じページの 131 行は並行の境界を `E1013`、170 行は `Parallel.*` を `E1013`、`Domain.run` を `E1005` と書いていて、外側の `let mut` への代入が `E1014` になることを書いていません。

### 修正を試した結果

- 再現 1a〜1h、表の変形 5 個、再現 2a・2b と、上の表の `E1014` の 5 個は、どれも同じ位置の `E1014` のまま、`note` がなくなり、`help` が捕捉の文になりました。「`let rec` が借用で捕捉する `string`」の形も、`captured_name` の今の計算のままで直るので、「進め方」2 の最後の項目の追加の判定は要りません。
- `capture_roots` が持つのは `usize::MAX - 変数の番号` です。`place.root` をそのまま探すと見つからないので、1932 行の変換も一緒にメソッドへ移します。
- 対照 A・B・C、要素への代入、捕捉のない `let`、ラムダ自身の仮引数の出力は変わりませんでした。
- `suite_frontend` の `diagnostic_v2::`・`diagnostic_kinds::`・`diagnostics::`・`explain::`・`compound_assignment::` は、期待値を変えずに通りました。

### 追加の受け入れ条件

- [ ] 上の `Parallel.map` のプログラムと、`Parallel.map` の行を `let _r = Domain.run (\() -> { seen += 1; 1 })` に替えたプログラムが、今と同じ位置（3:36、3:35）の `E1014` のまま、`note:` の行を出さず、`help:` の行が `a closure captures 'seen' as an immutable value; pass it by 'ref mut' as an argument instead` になる。
- [ ] `tsuzuri-docs/docs/expressions/lambdas.md` が、`Parallel.*` と `Domain.run` のコールバックの中の代入のコードを `E1014` と書いている。
