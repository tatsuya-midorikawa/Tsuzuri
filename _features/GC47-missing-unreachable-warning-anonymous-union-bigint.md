# GC47: 匿名共用体と `BigInt` の `match` で、前のアームに覆い隠されたリテラルのアームに、到達不能の警告 `W1003` が出ない

| 項目 | 内容 |
| --- | --- |
| ID | GC47 |
| 分類 | 不具合（到達不能の警告の抜け。網羅性検査が、リテラルどうしと、型テストとリテラルを比べていない） |
| 優先度 | P3（警告が出ないだけで、選ばれるアームと結果は正しい。リテラルの重複や、型テストの後に置いたリテラルに気づけない） |
| 規模 | S |
| 依存 | GA85（`intersect` に渡す `mode` を使う。「進め方」3） |
| 後続 | [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 関連 | A03・A24・A26・GA67・GA85 |
| 親 | [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 状態 | todo |
| 起票 | 2026-12-23（同じアームの並びを、型だけ変えて比べて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜4 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様が出すと決めている警告を出す修正で、受理するプログラムも結果も変えない） |
| 影響 | 匿名共用体か `BigInt` の値をリテラルのパターンで照合する `match` と関数ガード。型検査の警告なので、ターゲットと最適化レベルによらない |
| 主な影響ファイル | `src/exhaustiveness.rs`（`LiteralKey`、`Checker::literal`、`Search::specialize`、`intersect`）, `src/exceptions.rs`（`bigint_literal` の隣に、リテラルのキーを読む関数を足す）, `tests/match_exhaustiveness.rs`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

`404` を 2 回書き、`:? string` の後に文字列のリテラルを置いた `match` です。

```text
def label :: (i64 | string) -> string = \status ->
    match status with
    | 200 -> "ok"
    | 404 -> "not found"
    | 404 -> "missing"
    | :? string -> "text"
    | "timeout" -> "timeout"
    | _ -> "other"

def main :: unit -> i32 = \() ->
    do! IO.puts $"{label 404} {label "timeout"} {label 500}"
    0
```

- 実際の結果: 警告は出ません。`"missing"` と `"timeout"` のアームは、どの値でも選ばれません。

```text
$ tsuzuri run Main.tz
not found text other
```

- 期待する結果と根拠: 5 行目の `404` と 7 行目の `"timeout"` に `W1003` が出るはずです。`docs/language/05-control-and-expressions.md` の「match と分解」は「前方に記述されたガードなしの節によって後続の節が完全に覆い隠されてしまう（絶対に到達しない）場合は、到達不能コードとしてコンパイラ警告 `W1003` が発行されますが、コンパイル自体は成功します」とし、「定数パターンの重複判定は実行時の等価比較と同一のルールで行われ」るとしています。同じアームを名前付きの union（`union Status = Code of i64 | Text of string`）で書くと、`Code 404` の 2 つ目と `Text "timeout"` に `W1003` が出ます。
- 同じ原因のほかの形: どれも、最後に挙げたアームに `W1003` が出るはずで、今は出ません。

| 対象の型 | アームの並び（後に `_` のアームがある） |
| --- | --- |
| `(i64 \| string)` | `1`・`1`、`1`・`2`・`1`、`-1`・`-1`、`1i64`・`1`、`16`・`0x10`、`"a"`・`"a"`、`:? i64`・`1` |
| `(f64 \| string)` | `0.0`・`-0.0` |
| `(f64 \| i64 \| string)` | `:? (i64 \| f64)`・`1i64` |
| `(i64 \| bool)`、`(i64 \| unit)` | `true`・`true`、`:? unit`・`()` |
| `([ubyte] \| i64)` | `"a"B`・`"a"B` |
| `((i64 \| string) * bool)` | `(1, true)`・`(1, true)`、`(:? i64, _)`・`(1, true)` |
| `Maybe<(i64 \| string)>` | `Some 1`・`Some 1`、`Some (:? i64)`・`Some 1` |
| `BigInt` | `5`・`5`、`-5`・`-5`、`5`・`6`・`5` |

- 原因（`src/exhaustiveness.rs`。行番号は HEAD `53d32133` のもの）: 検査は、リテラルのパターンを `LiteralKey`（145 行）に直し、キーが等しいアームを同じ値と見なします。`Checker::literal`（753 行）は、キーにできない式に、ほかのどれとも等しくない `#1`・`#2`… を付けます（814 行の `_ => None` と 820〜823 行）。次の 2 つがこれに当たります。
  - 匿名共用体へのリテラルは、要素を選んで包んだ `TypedExprKind::Construct` です。包んだ中のリテラルは読まれません。さらに、型テスト `:? i64` は `Constructor::Union`、リテラルは `Constructor::Literal` なので、`specialize`（1239 行）は別の値と見なし、型テストの行を捨てます。
  - `BigInt` のリテラルは、`bigint_literal`（`src/exceptions.rs:200`）が作る `BigInt.make` の呼び出しです。
- 逆に、匿名共用体の `&` を `|` の片側に書くと、選ばれるアームに誤った `W1003` が出ます。`:? string`・`:? string | (:? i64 & 1)`・`_` の 2 番目のアームは、値 `1` で選ばれますが、到達不能と報告されます。`(1 & :? i64)`・`(1 & 1)` でも同じです。`intersect`（1518 行）が、型テストとリテラルの組と、匿名共用体のリテラルどうしの組に「合う値がない」と答えるためです。配列のパターンの同じ誤りは GA85 が直します。
- 見つけ方: 同じリテラルのアームを 2 つ並べた `match` を、型だけ変えて比べました。`string`・`utf8string`・`char`・`utf8char`・`i64`・`i8`・`i128u`・`f64`・`f16`・`f128`・`fix64<2>`・`r64`・`d64`・`bool`・`unit` では `W1003` が出て、匿名共用体と `BigInt` では出ません。原因は上の 2 か所の抜けで、モデルは要らないので付録はありません。

## 進め方

1. `LiteralKey` に、匿名共用体の要素の値を表す `Member { union_id, case_id, value: Box<Constructor> }` を足します。`Checker::literal` は、`Construct` のペイロードを同じ関数で構築子に直して `value` に入れ、`Constructor::Literal(Member { .. })` を返します。ペイロードがバイト列のときは `LiteralKey::Bytes` を使います。`true` と `()` も `Member` で包みます。包まずに `Constructor::Bool` を返すと、`true`・`false` で `bool` の要素を覆ったことになり、`_` のアームが要るという仕様（`docs/language/01-overview-and-declarations.md` の「匿名共用体」）と `E1021` の判定が変わります。
2. `specialize` に、調べる構築子が `Member { union_id, case_id, .. }` で、行の先頭が同じ `union_id`・`case_id` の `Constructor::Union`（ペイロードは `_`）のとき、その行を残す規則を足します。`:? i64` の後の `1` が、これで覆われます。
3. `intersect`（1518 行）は、GA85 が足す `mode` で結果を分けます。GA85 を先にマージします。
   - `Mode::Query`（アームに届くかを調べる側）: 等しい `Member` どうしと、同じ `union_id`・`case_id` の `Constructor::Union` と `Member` の組は、その `Member` を返します。
   - `Mode::Row`（アームが覆う値を表す側）: 今と同じく空にします。構築子が等しい組を残す最後の規則（1639 行）に `Member` が当たるので、その前で空を返します。`signature`（1347 行）は、先頭の行がリテラルだと、後ろの型テストを見ずに「網羅していない」と答えます。`&` から新しい行を作ると、今は受理される `:? i64 & 1`・`:? i64`・`:? string` と `1 & 1`・`:? i64`・`:? string` が、`E1021` で拒否されます。
4. `BigInt` は、`bigint_literal` の隣に置いた関数で `BigInt.make` の引数（符号と、10^9 ごとの桁）を読み、キーにします。0 の符号は `bigint_literal` が外しているので、`0` と `-0` は同じキーになります。
5. `docs/architecture/03-frontend-and-types.md` の、定数キーの正規形を説明する文に、匿名共用体の要素と `BigInt` のキーを足し、`node scripts/gen-docs.mjs` を実行します。言語の仕様と `tsuzuri-docs` は、今の文のままで正しくなります。
6. 回帰テストは `tests/match_exhaustiveness.rs` に足します。上の表の並びを `unreachable` で、受け入れ条件の警告を出さない並びを `unreachable` の空の結果で、`E1021` の並びを `missing` と `accepts` で確かめます。

## 受け入れ条件

- [ ] 上のプログラムの `tsuzuri check` が、5 行 7 桁と 7 行 7 桁に `W1003` を出し、終了コード 0 になる。`tsuzuri run` の出力は変わらない。
- [ ] 表のどの並びでも、最後に挙げたアームに `W1003` が出る。関数ガードで書いた `404`・`404` と、`BigInt` の `5`・`5` にも出る。
- [ ] 次の並びには `W1003` が出ない: `(i64 | string)` の `1 when b`・`1`、`:? i64 when b`・`1`、`1`・`2`、`1`・`:? i64`、`1`・`:? i64`・`:? string`・`_`。`(f64 | i64 | string)` の `1i64`・`1.0`。`(i64 | bool)` の `true`・`false`。`BigInt` の `5`・`-5`。
- [ ] `E1021` の判定が変わらない。`1`・`:? i64`・`:? string` は `missing: _`、`(i64 | bool)` の `:? i64`・`true`・`false` は `missing: :? bool` で拒否され、`:? string`・`1`・`:? i64` と、「進め方」3 の `&` の 2 つの並びは受理される。
- [ ] `(i64 | string)` の `:? string`・`:? string | (:? i64 & 1)`・`_` と、`&` の側を `(1 & :? i64)`・`(1 & 1)` にした並びに、`W1003` が出ない。`:? i64`・`:? i64 & 1`・`_` の 2 番目のアームには `W1003` が出る。
- [ ] 今ある期待値を変えずに、`cargo nextest run --locked --test suite_frontend match_exhaustiveness::` と `cargo nextest run --locked --test suite_types anonymous_unions::` が通る。`node scripts/gen-docs.mjs --check` も通る。

## 対象外

- `1`・`:? i64`・`:? string` は `E1021` で拒否され、`:? string`・`1`・`:? i64` は受理されるという、アームの順序による違い。仕様は、リテラルを型テストと並べたら `_` のアームが要るとし、拒否される側は `tests/anonymous_unions.rs` の期待値にもなっています。
