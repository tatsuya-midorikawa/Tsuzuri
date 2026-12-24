# GD11: タプルの引数で受け取ったレコードの排他参照に `deref c.value = v` と書き込むと、排他参照なのに「排他参照が必要」という `E1014` で拒否される

| 項目 | 内容 |
| --- | --- |
| ID | GD11 |
| 分類 | 不具合（正しいプログラムの拒否と、誤った説明の診断） |
| 優先度 | P3（安全なコードが拒否されるが、レコードを単独の引数にするか、取り出した `c` を別の関数へ渡せば避けられる） |
| 規模 | S |
| 依存 | GD48（先にマージする。理由は「進め方」1）、GB14（同じく「進め方」3） |
| 後続 | [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 関連 | A13・A46 |
| 親 | [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 状態 | todo |
| 起票 | 2026-12-23（別の不具合を確かめている途中で、実行で見つけた。起票のときに再現プログラムを作り直し、もう一度実行して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。`own` のタプルの引数にも排他の印を付け、成分を通した書き込みを受理する |
| 影響 | 排他参照か、排他参照のフィールドを持つレコードを成分に持つタプルを、`own` の引数（ラムダの引数も）で受け取る関数。借用検査の誤りなので、すべての経路とターゲットに共通 |
| 主な影響ファイル | `src/ownership/checker_body.rs`（`external_loans`）, `tests/borrowed_records.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
record Counter {r} { value: ref mut {r} i64, step: i64 }

def set_pair {r} :: own (Counter {r} * i64) -> unit = \(c, amount) ->
    deref c.value = amount

def main :: unit -> i32 = \() ->
    let mut n = 1
    set_pair (Counter { value: ref mut n, step: 1 }, 7)
    do! IO.puts n
    0
```

- 実際の結果:

```text
$ tsuzuri check Main.tz
./Main.tz:4:5: error[E1014]: mutable access requires 'let mut' or an exclusive reference ('ref mut' or '&mut'); record fields, array elements, and list elements are immutable
  4 |     deref c.value = amount
    |     ^
  help: write through a 'let mut' variable that holds the whole value, or take it by 'ref mut'
```

- 期待する結果と根拠: 受理され、`7` を出力するはずです。`docs/language/03-types-and-memory.md` の「排他借用フィールド」は、排他借用を保持するレコードと共用体について「ローカル変数、引数、戻り値、およびタプルの成分にはできます。」と書き、続けて「`counter.value` を `ref mut i64` の引数に渡す操作や `ref mut counter.value` は一段の再借用（Rust の `&mut *counter.value`）であり、レコードを束縛する変数に `mut` は要りません。」と書いています。タプルの引数を除く文はありません。
- 原因（行番号は HEAD `53d32133` のもの）: `src/ownership/checker_body.rs` の `external_loans`（629 行から）は、呼び出し元の借用を表す loan を、引数ごとに作ります。この loan に排他の印を付けるのは、引数の型が参照・レコード・共用体のときだけです。タプルは 659 行の `_ => (0, Vec::new())` に入り、共有の loan になります。書き込みを調べる `access`（1826〜1843 行）は、その場所に届く loan がすべて排他であることを求めるので、拒否します。
  A13 は、このことを「対象外」に「タプル型のパラメーターを通した排他参照の変更（既存のタプルと同じく共有の外部 loan）」と書いて残しました。仕様には書かれていません。A13 が理由に挙げたのは、`ref (ref mut T)` を持つタプルで、共有参照を通した変更が受理されることです。今は `deref r = n`・`add_to r n`・`ref mut r` のどれも、この印とは別の検査（`cannot mutate or exclusively reborrow through a shared reference`）が `E1014` で拒否します。ただし、配列の要素への書き込みには、この別の検査が働きません（GD48）。
- 同じ原因のほかの形: `c` は `Counter`、`add_to :: ref mut i64 -> i64 -> unit` です。

| `own` のタプルの引数の使い方 | 今の結果 |
| --- | --- |
| `match pair with \| (c, n) -> add_to c.value n`、`add_to c.value n`、`let mut d = c` の後の `deref d.value = n` | `E1014` |
| 入れ子のタプル `((c, m), n)`、ラムダの引数 `\((c, k): Counter * i64) -> deref c.value = k` | `E1014` |
| 成分が排他参照そのもの: `own (ref mut i64 * i64)` の `deref r = n` と `add_to r n` | `E1014` |
| `c` を `own Counter` の関数へ渡し、その関数が書き込む | 受理され、書き込まれる |
| 同じタプルを、ローカル変数か関数の結果から分解する | 受理され、書き込まれる |

  下の 2 行のとおり、`c` を通した書き込みそのものは今もできるので、これらの形の拒否は安全性に役立っていません。
- 見つけ方: 引数・ローカル変数・関数の結果で同じタプルを使い、受理を比べて見つけました。モデルは使っていないので、付録はありません。

## 進め方

1. 先に GD48 をマージします。共有参照を通した要素への書き込み（`ref [i64]` を通した `r[0] = 1`）を今拒否しているのは、共有の loan だけです。このため、2 の印だけを足すと、次の `f` が受理され、共有参照の先の配列を書き換えます【推定】。そのチケットの修正は、loan の印によらず、参照の型を見て拒否します。

   ```text
   def f :: own (ref [i64] * ref mut i64) -> unit = \(r, n) -> { r[0] = 1 }
   ```

2. `external_loans` の `match &parameter.ty` に、`Type::Tuple(_)` の枝を足します。排他の印は、リージョンのない共用体と同じく `RegionMask::from(parameter.ty.reaches_exclusive(&self.module.types()))` とし、リージョンの一覧は空にします。loan は今と同じくタプル全体で 1 つです。
   `own` を付けない引数 `(Counter * i64)` は、共有参照として渡されるので、参照の枝に入り、今と同じく拒否されます。`tests/borrowed_records.rs` の「A tuple parameter keeps its shared external loan」（977 行）は、この形なので変えずに通ります【推定】。コメントは「`own` でないタプルの引数」に直します。
3. GB14 を先にマージします。その「進め方」1 は、タプルの引数の loan に排他の印がないことを前提に、引数の型も調べる条件を足します。この修正の後も、その条件は同じ答えを返すので【推定】、変えません。
4. 共有参照と排他参照を両方持つタプルでは、1 つの loan が両方を表します。排他の印を付けても、共有参照の成分のコピーが今と同じく受理されることを、受け入れ条件の `both` で確かめます。拒否されるようになったときは、印を付ける案をやめ、`E1014` の `help` を「レコードを単独の引数で受け取る」に変え、理由をこのチケットに書きます。
5. `tests/borrowed_records.rs` に、上の表の形と受け入れ条件のプログラムを足します。仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

## 決定事項

- **D1**（既定案）: `own` のタプルの引数にも排他の印を付ける。仕様の文と一致し、ローカル変数のタプルとの違いがなくなる。
- 代案: 拒否を残し、「排他借用フィールド」の節に「`own` のタプルの引数の成分を通した書き込みはできない」と書き、診断の `help` に回避策を書く。

## 受け入れ条件

- [ ] `Main.tz` が受理され、`-O0`・`-O3` で `7` を出力する。表の `E1014` の形もすべて受理され、書き込んだ値が呼び出し元の変数に入る。
- [ ] 次のプログラムが、今と同じく受理されて `3 6` を出力する。

```text
record Counter {r} { value: ref mut {r} i64, step: i64 }
def bump {r} :: own Counter {r} -> i64 -> unit = \c t -> deref c.value = t
def both :: own (Counter * ref string) -> i64 = \(c, text) ->
    let first = text
    bump c text.length
    first.length + text.length
def main :: unit -> i32 = \() ->
    let mut n = 1
    let title = "abc"
    let total = both (Counter { value: ref mut n, step: 1 }, ref title)
    do! IO.puts $"{n} {total}"
    0
```

- [ ] 次の `two` は、今と同じく `bump c n` の `c` の `E1014`（`cannot move an exclusive reference while it is reborrowed`）になる。

```text
record Counter {r} { value: ref mut {r} i64, step: i64 }
def bump {r} :: own Counter {r} -> i64 -> unit = \c t -> deref c.value = t
def two {r} :: own (Counter {r} * i64) -> i64 = \(c, n) ->
    let held = ref (deref c.value)
    bump c n
    deref held
def main :: unit -> i32 = \() ->
    let mut n = 1
    let total = two (Counter { value: ref mut n, step: 1 }, 7)
    do! IO.puts $"{n} {total}"
    0
```

- [ ] 「進め方」1 の `f` と、本体を `r[0] += 1`・`{ let x = ref mut r[0]; deref x = 1 }` に変えたものが、どれも `E1014` になる。
- [ ] `own` を付けない `def bad :: (Counter * i64) -> unit` の成分への書き込みは、`E1014` のままである。
- [ ] `cargo nextest run --locked --test suite_ownership` が通る。

## 対象外

- タプルの成分ごとに別の loan を作り、排他参照を再借用している間も共有参照の成分を使えるようにすること。
