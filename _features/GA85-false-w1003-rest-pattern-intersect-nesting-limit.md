# GA85: `match` の到達不能検査（`src/exhaustiveness.rs` の `intersect`）が、先頭側と末尾側の要素が合計 129 個以上になる残りパターン 2 つの AND と、129 バイト以上のバイト列リテラルと同じ長さの配列パターンの AND を「合致する値がない」と扱い、実行時に選ばれる OR パターンの節に誤った `W1003` を出す

| 項目 | 内容 |
| --- | --- |
| ID | GA85 |
| 分類 | 不具合（診断の誤り。実行時に選ばれる節に、到達不能の警告 `W1003` が出る） |
| 優先度 | P3（生成されるコードは正しく、誤るのは警告だけで、129 個以上の要素パターンか 129 バイト以上のリテラルを持つ AND パターンを書いたときに限られる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 関連 | [A03](_completed/A03-match-exhaustiveness.md)（網羅性と到達不能な節の検査）, [A44](_completed/A44-byte-string-and-slice-rest-patterns.md)（残りパターン `[head, ..rest]` とバイト列リテラルのパターン）, [GA67](_completed/GA67-exhaustiveness-long-bytestring-signature.md)（同じ `src/exhaustiveness.rs` の `Search::signature` が、128 バイト以上のバイト列リテラルの後に `[..]` を置いた `match` を誤って `E1021` で拒否する件。原因の関数が異なる） |
| 親 | [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（`docs/language.md` 3855〜3856 行目と `spec/rules/CTL.md` の CTL-016 が定める「前方の節に完全に覆われた節にだけ `W1003` を出す」動作に合わせる修正。言語仕様と診断コードは変えず、`E1021` の判定も変えない） |
| 影響 | 配列・スライスを対象にする `match`・関数ガードの節・`\match` で、OR パターンの片側に次のどちらかの AND パターンを書き、OR のもう片側が前方の節に覆われているプログラム。(1) 残りパターン 2 つの AND で、先頭側の要素数の大きいほうと末尾側の要素数の大きいほうの和が 129 以上のもの（`[_ × 65, ..] & [.., _ × 64]` など）。(2) 129 バイト以上のバイト列リテラル `"..."B` と、同じ長さで残りパターンを持たない配列パターンの AND。コンパイルは成功し、実行結果は正しい。警告に従って節を消すと、プログラムの結果が変わる。`--deny-warnings` を付けた `check` と `run` は終了コード 1 で終わる |
| 主な影響ファイル | `src/exhaustiveness.rs`（`intersect`、`intersect_slices`、`Search::normalize`）, `tests/match_exhaustiveness.rs`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

`Checker::check_coverage`（`src/exhaustiveness.rs:294`）は、節ごとに、パターンを `Search::normalize`（`:938`）で 2 回正規化します。

- `Mode::Query`（`:309`）では、その節が合致する値を表すパターン（問い合わせ）の一覧を作ります。問い合わせのどれか 1 つに、前方の節が覆わない値があれば、節は到達可能です（`:312-321`）。どの問い合わせにもそのような値がなければ、節のパターンの位置に `W1003`（`unreachable match arm; previous patterns already cover this arm`）を出します（`:322`、`:347-351`）。
- `Mode::Row`（`:356`）では、ガードのない節を、後続の節の検査と網羅性の検査に使う行にします。

検査が正確に表せないパターンは、モードごとに逆の向きへ近似する決まりです（`:243-249` と `:94-97` のコメント）。`Mode::Row` では「覆わないかもしれない値は、覆わないとみなす」、`Mode::Query` では「合致するかもしれない値は、合致するとみなす」です。部分アクティブパターンなどは、`Search::opaque`（`:1044-1049`）がこの決まりどおりに、`Mode::Row` では空の一覧を、`Mode::Query` ではワイルドカードを返します。

AND パターン `p & q` は、`normalize` の `CoveragePat::And` の分岐（`:968-985`）が、両辺の選択肢の組ごとに `intersect`（`:1518-1644`）を呼んで作ります。`intersect` はモードを受け取りません。正確に表せない組に、空の一覧（合致する値がない）を返す箇所が 2 つあります（経路 1 と経路 2）。空の一覧は、`Mode::Row` では決まりどおりの近似です。`Mode::Query` では、節が実際に合致する値が問い合わせからなくなります。

OR パターンの節では、AND の側の問い合わせがなくなり、もう片側の問い合わせだけが残ります。残った問い合わせがどれも前方の節に覆われていると、節の全体に `W1003` が出ます。パターンが AND だけの節では問い合わせが 0 個になり、`:312` の `queries.is_empty()` で到達可能と判定されるので、`W1003` は出ません。

再現の共通事項は次のとおりです。

- コマンドの `tsuzuri` は HEAD `e01404da` の `target/debug/tsuzuri`（`tsuzuri 2026.12.22+stable.1`、macOS arm64）です。各プログラムを `Main.tz` だけを置いたディレクトリに保存し、そのディレクトリで実行しました。
- 診断と `Debug.print` の出力は、標準エラー出力に出ます。「数値の行」は、そのうち数字だけの行です。
- `_ × n` は `_` を n 個 `, ` で区切って並べたもの、`AND(p, q)` は `([_ × p, ..] & [.., _ × q])` です。表の中の `\|` は `|` です。
- 再現 1 と対照 1b〜1g は、検証者の 1 人が `tsuzuri check Main.tz`・`tsuzuri run Main.tz -O0`・`tsuzuri run Main.tz -O3` で実行したプログラムです。もう 1 人の検証者は、再現 1・対照 1b・対照 1e と同じ節を持つプログラムを、同じ 3 つのコマンドで実行しました。起票時に前者の 7 本を再実行し、同じ結果を得ました。
- 追加 1h〜1k、経路 2、「同じ箇所による、そのほかの現在の動作」のプログラムと、`--deny-warnings`・`--target wasm32` を付けたコマンドは、起票時に追加して実行したもので、検証者は実行していません。
- `--backend fast` と、`-O0`・`-O3` 以外の最適化レベルでは実行していません。警告は型検査（`tsuzuri check`）が出すもので、`run` の 2 つの最適化レベルで同じでした。

経路 1 の対照と「同じ箇所による、そのほかの現在の動作」の `[i64]` のプログラムは、次の形です。表の「節」は、上から順に `<節 1>`・`<節 2>`・`<節 3>` に入れるパターンです。節の数が 3 より少ないときは、余る節の行を消します。「引数の長さ」は、`Debug.print` の行を長さごとに 1 行ずつ書くときの `<長さ>` で、長さ 0 は `Debug.print (h [])` と書きます。

```text
def h :: ref [i64] -> i64 = \items ->
    match items with
    | <節 1> -> 0
    | <節 2> -> 1
    | <節 3> -> 2

Debug.print (h (Array.init <長さ> (\k -> k)))
```

期待する動作の根拠は次の記述です。

- `docs/language.md` 3855 行目: 「前方に記述されたガードなしの節によって後続の節が完全に覆い隠されてしまう（絶対に到達しない）場合は、到達不能コードとしてコンパイラ警告 `W1003` が発行されますが、コンパイル自体は成功します。」
- `docs/language.md` 3856 行目: 「なお、OR パターン（`|`）の一部の側のみが到達不能である場合には警告は出されません。」
- `spec/rules/CTL.md` 22 行目（CTL-016）: 「An arm fully covered by earlier arms MUST produce warning W1003.」
- `docs/architecture.md` 1043 行目: 「部分アクティブパターン、および戻り値パターンが網羅的でない全域アクティブパターンは、網羅性の行には何も寄与せず、到達可能性の問い合わせにおいては任意の値にマッチし得るものとして扱われます。」
- `docs/architecture.md` 1045 行目は、検査の上限として「1 つの節の正規化が 1024 通りを超えるか、探索の総作業量が $2^{24}$ ステップを超過した場合は `E1017` リソース上限エラーとなります。」だけを挙げています。`docs/language.md`・`docs/architecture.md`・`spec/rules/*.md` で、網羅性と到達不能の検査の説明に `MAX_NESTING` が出てくるのは、`docs/architecture.md` 1042 行目のバイト列リテラルの正規化だけです（`docs/architecture.md` の 787・1059・1625・1631 行目にも `MAX_NESTING` がありますが、定数の評価、ループの所有権検査、匿名共用体の説明です）。128 個を超える要素を持つパターンで `W1003` の判定が変わるとは、この 3 つの文書のどこにも書かれていません。

### 経路 1: 残りパターン 2 つの AND で `hi > MAX_NESTING` のとき（`src/exhaustiveness.rs:1583-1638`）

- 残りパターンは `Constructor::ArrayAtLeast { prefix, suffix, min_len }`（`:130-136`）に正規化されます。長さが `min_len` 以上の配列に合致し、先頭の `prefix` 個と末尾の `suffix` 個の要素を調べるパターンです。
- 2 つの `ArrayAtLeast`（`p1`・`s1`・`m1` と `p2`・`s2`・`m2`）の共通部分は、`lo = max(m1, m2, p1 + s1, p2 + s2)`（`:1603`）と `hi = max(lo, max(p1, p2) + max(s1, s2))`（`:1604`）を使い、長さ `lo` から `hi - 1` までの `ArrayLen` を 1 つずつと、長さ `hi` 以上の `ArrayAtLeast` を 1 つ並べて表します（`:1608-1637`）。
- `hi > MAX_NESTING`（`MAX_NESTING` は 128、`src/syntax.rs:4`）のときは、`:1605-1607` が空の一覧を返します。2 つのパターンの要素のパターンが両立するときは、長さ `lo` 以上の配列がどちらにも合致します。それでも一覧が空なので、`Mode::Query` では、AND に合致する値がないと扱われます。
- 再現 1 の 4 行目は `[] | AND(65, 64)` です。`p1` = 65、`s1` = 0、`m1` = 65、`p2` = 0、`s2` = 64、`m2` = 64 なので、`lo` = 65、`hi` = 65 + 64 = 129 です。AND の側の問い合わせがなくなり、残る `[]` の問い合わせは 3 行目の節が覆います。

再現 1:

```text
def h :: ref [i64] -> i64 = \items ->
    match items with
    | [] -> 0
    | [] | ([_, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, ..] & [.., _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _]) -> 1
    | _ -> 2

Debug.print (h (Array.init 65 (\k -> k)))
Debug.print (h (Array.init 64 (\k -> k)))
Debug.print (h [])
Debug.print (h (Array.init 200 (\k -> k)))
```

`tsuzuri check Main.tz` の結果（終了コード 0。ソースの行は、コンパイラが途中まで表示します）:

```text
./Main.tz:4:7: warning[W1003]: unreachable match arm; previous patterns already cover this arm
  4 |     | [] | ([_, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _,
    |       ^
```

`tsuzuri run Main.tz -O0` と `tsuzuri run Main.tz -O3` は、同じ警告の後に次の数値の行を出力して、終了コード 0 で終わります。

```text
1
2
0
1
```

1 行目と 4 行目の `1` は、警告が到達不能と表示した 4 行目の節を、65 要素と 200 要素の配列が選んだ結果です。期待する結果は、警告が出ずに、同じ 4 行を出力することです。OR の 2 つの側のうち到達不能なのは `[]` だけなので、`docs/language.md` 3856 行目のとおり、警告を出さないのが正しい動作です。

`tsuzuri check Main.tz --deny-warnings` と `tsuzuri run Main.tz --deny-warnings` は、同じ警告を表示して終了コード 1 で終わります。`tsuzuri check Main.tz --target wasm32` も同じ警告を表示します。

対照（どれも `-O0` と `-O3` で数値の行が同じでした）:

| 名前 | 節 | `hi` | 引数の長さ | `tsuzuri check` の結果 | 数値の行 |
| --- | --- | --- | --- | --- | --- |
| 1b | `[]`、`[] \| AND(64, 64)`、`_` | 128 | 65・64・0・63 | 診断なし | `1`・`1`・`0`・`2` |
| 1c | `[]`、`AND(65, 64)`、`_` | 129 | 65・64・0 | 診断なし | `1`・`2`・`0` |
| 1d | `[]`、`[] \| [_ × 65, ..]`、`_` | AND なし | 65・64・0 | 診断なし | `1`・`2`・`0` |
| 1e | `[..]`、`[] \| AND(65, 64)`、`_` | 129 | 65・64・0 | 4 行目と 5 行目に `W1003`（正しい警告） | `0`・`0`・`0` |
| 1f | `[]`、`[] \| AND(100, 29)`、`_` | 129 | 100・99・0 | 4 行目に `W1003`（誤った警告） | `1`・`2`・`0` |
| 1g | `[]`、`[] \| AND(1, 128)`、`_` | 129 | 128・127・0 | 4 行目に `W1003`（誤った警告） | `1`・`2`・`0` |

- 1b は `hi` が 128 で、上限の内側です。1c は、AND だけの節では警告が出ないことを示します。1d は、AND を使わなければ 65 個の要素でも警告が出ないことを示します。
- 1f と 1g では、4 行目の節が 100 要素と 128 要素の配列で選ばれています。

追加の形（どれも誤った `W1003` が出ます。`-O0` と `-O3` で数値の行が同じでした）:

- 追加 1h（AND の両辺が、残りパターンを要素に持つ配列パターン）: 再現 1 の 1 行目の型を `ref [[i64]]` に、4 行目のパターンを `[] | ([[_ × 65, ..]] & [[.., _ × 64]])` に替え、`Debug.print` の行を `Debug.print (h [Array.init 65 (\k -> k)])`・`Debug.print (h [Array.init 64 (\k -> k)])`・`Debug.print (h [])` の 3 行にしたプログラムです。4 行目に `W1003` が出て、数値の行は `1`・`2`・`0` です。要素の組の共通部分は、`intersect_slices`（`:1485-1515`）が `intersect` を呼んで作ります（`:1493`）。要素の結果が空だと、配列パターンの全体が空になります（`:1494-1496`）。両辺を 64 個と 64 個にすると、診断は出ません。
- 追加 1i（関数ガードの節と `\match`）: 再現 1 の関数の本体を、`match items with` の行がない関数ガードの節（`def function_guard :: ref [i64] -> i64 = \items ->` の次の行から `| [] -> 0`・`| [] | AND(65, 64) -> 1`・`| _ -> 2`）にしたものと、`def match_lambda :: ref [i64] -> i64 = \match` に同じ 3 つの節を続けたものです。どちらも 2 番目の節に `W1003` が出て、65 要素の配列で `1` を出力します。
- 追加 1j（両辺とも先頭側だけに要素を持つ形）: 節が `[]`、`[] | ([_ × 129, ..] & [_, ..])`、`_` で、引数の長さが 129・128・0 のプログラムです。`lo` も `hi` も 129 です。4 行目に `W1003` が出て、数値の行は `1`・`2`・`0` です。129 個を 128 個にすると、診断は出ません。
- 追加 1k（再現 1 の AND の両辺を入れ替えた形）: 節が `[]`、`[] | ([.., _ × 64] & [_ × 65, ..])`、`_` で、引数の長さが 65・64・0 のプログラムです。4 行目に `W1003` が出て、数値の行は `1`・`2`・`0` です。

### 経路 2: バイト列リテラルと、同じ長さの配列パターンの AND（`src/exhaustiveness.rs:1642`）

- バイト列リテラル `"..."B` のパターンは、長さが `MAX_NESTING` 以下なら `Constructor::ArrayLen` に、129 バイト以上なら `Constructor::Literal(LiteralKey::Bytes(bytes))` に正規化されます（`:987-1011`）。
- `intersect` には、`Literal(Bytes)` と `ArrayAtLeast` の組の分岐（`:1550-1582`）があります。リテラルの長さと、先頭と末尾のバイトが残りパターンに合うときは、リテラルを返します。
- `Literal(Bytes)` と `ArrayLen` の組の分岐はありません。この組は最後の `_ => Ok(Vec::new())`（`:1642`）に入り、長さと要素が合っていても空の一覧になります。
- 再現 2 の 4 行目は、`""B` と、129 バイトのリテラルと `[_ × 129]` の AND の OR です。AND の側の問い合わせがなくなり、残る `""B` の問い合わせは 3 行目の節が覆います。

再現 2:

```text
def h :: ref [ubyte] -> i64 = \items ->
    match items with
    | ""B -> 0
    | ""B | ("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"B & [_, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _]) -> 1
    | _ -> 2

Debug.print (h "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"B)
Debug.print (h "B"B)
Debug.print (h ""B)
```

`tsuzuri check Main.tz` の結果（終了コード 0）:

```text
./Main.tz:4:7: warning[W1003]: unreachable match arm; previous patterns already cover this arm
  4 |     | ""B | ("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA
    |       ^
```

`tsuzuri run Main.tz -O0` と `tsuzuri run Main.tz -O3` は、同じ警告の後に数値の行 `1`・`2`・`0` を出力して、終了コード 0 で終わります。1 行目の `1` は、警告が到達不能と表示した 4 行目の節を、129 バイトの値が選んだ結果です。期待する結果は、警告が出ずに、同じ 3 行を出力することです。

対照（再現 2 の 3 行目と 4 行目のパターンだけを替えたプログラムです。`A × n` は `A` を n 個並べたものです。どれも `-O0` と `-O3` で数値の行が同じでした）:

| 名前 | 3 行目のパターン | 4 行目のパターン | `tsuzuri check` の結果 | 数値の行 |
| --- | --- | --- | --- | --- |
| 2b | `""B` | `""B \| ("A × 128"B & [_ × 128])`（1 つ目の `Debug.print` の引数も 128 バイト） | 診断なし | `1`・`2`・`0` |
| 2c | `""B` | `""B \| ("A × 129"B & [65, _ × 128])` | 4 行目に `W1003`（誤った警告） | `1`・`2`・`0` |
| 2d | `""B` | `""B \| ("A × 129"B & [66, _ × 128])` | 4 行目に `W1003`（正しい警告。AND の側に合致する値がない） | `2`・`2`・`0` |
| 2e | `""B` | `""B \| ("A × 129"B & [_ × 130])` | 4 行目に `W1003`（正しい警告。長さが合わない） | `2`・`2`・`0` |
| 2f | `[..]` | `""B \| ("A × 129"B & [_ × 129])` | 4 行目と 5 行目に `W1003`（正しい警告） | `0`・`0`・`0` |
| 2g | `""B` | `("A × 129"B & [_ × 129])` | 診断なし | `1`・`2`・`0` |
| 2h | `""B` | `""B \| ([_ × 129] & "A × 129"B)`（再現 2 の AND の両辺を入れ替えた形） | 4 行目に `W1003`（誤った警告） | `1`・`2`・`0` |

2b のリテラルは `ArrayLen(128)` に正規化されるので、`:1639-1641` の同じコンストラクタの分岐が共通部分を作ります。[GA67](_completed/GA67-exhaustiveness-long-bytestring-signature.md) の「進め方」1 は、`ArrayLen` に正規化する上限を 127 バイトに下げる案を挙げています。その案を採ると、2b も `:1642` に入ります。

### 同じ箇所による、そのほかの現在の動作

`:1605-1607` と `:1642` が空の一覧を返すことで、必要な `W1003` が出ない場合（3a・3b・3f）と、今の結果が正しい場合（3c・3d・3e）があります。修正後に期待する結果を右の列に書きます。3b と 3e の関数の型は、再現 2 と同じ `ref [ubyte] -> i64` です。

| 名前 | 節 | 引数 | 現在の `tsuzuri check` の結果 | 修正後に期待する結果 |
| --- | --- | --- | --- | --- |
| 3a | `[..]`、`AND(65, 64)` | 長さ 65・0 | 診断なし（数値の行は `0`・`0`） | 4 行目に `W1003`。2 番目の節は 1 番目の節に完全に覆われているので、CTL-016 により警告が必要です。`AND(64, 64)` では、今も 4 行目に `W1003` が出ます |
| 3b | `[..]`、`("A × 129"B & [_ × 129])` | `"A × 129"B`・`""B` | 診断なし（数値の行は `0`・`0`） | 4 行目に `W1003`（3a と同じ理由） |
| 3c | `[_, ..]`、`[_] \| AND(65, 64)`、`[]` | 長さ 65・1・0 | 4 行目に `W1003`（正しい警告。数値の行は `0`・`0`・`2`） | 今と同じ |
| 3d | `AND(65, 64)` だけ | 長さ 65 | `E1021`（`match is not exhaustive; missing: _`）。長さ 64 以下の配列を覆う節がないので、拒否は正しい判定です | 今と同じ |
| 3e | `("A × 129"B & [_ × 129])`、`[..]` | `"A × 129"B`・`""B` | 診断なし（数値の行は `0`・`1`） | 今と同じ |
| 3f | `[]`、`[_, ..]`、`AND(65, 64)` | 長さ 65・0 | 診断なし（数値の行は `1`・`0`） | 5 行目に `W1003`（3a と同じ理由）。`E1021` にはなりません |

3c の 2 番目の節は、1 要素の配列も 65 要素以上の配列も 1 番目の節が覆うので、実際に到達不能です。今は AND の側の問い合わせがなくなることで、この警告が出ています。

### 形式モデルでの反例

Lean のモデル（`MatchCompile.lean`）は、`normalize`・`intersect`・`Search::run`・`check_coverage` を写したものです。F* のモデル（`MatchCompileSpec.fst` の 2 節）は、`intersect` の残りパターンの長さの計算（`:1603-1607`）だけを写しています。`real` は `MAX_NESTING` を 128 にした設定で、`cutArms n m` は `| [] -> .. | [] | AND(n, m) -> ..` の 2 つの節です。Lean の次の定理は、検査が 2 番目の節を到達不能と報告し（`unreachable = [false, true]`）、65 要素の配列がその節を選ぶこと（`specReachable`）を述べます。

```text
theorem cex_limit_false_unreachable_real :
    (checkCoverage real (cutArms 65 64)).unreachable = [false, true]
      ∧ specReachable [.arr (List.replicate 65 (.b true))] (cutArms 65 64) 1 = true
```

F* の次の補題は、`:1605-1607` が空を返す（`None`）ときに、2 つの残りパターンの両方が受け付ける長さが必ずあること（上限と 2 つのパターンによらない）と、再現 1 と対照 1b の値での結果を述べます。

```text
let isect_cut_loses_values (limit: nat) (a: alen{AtLeast? a}) (b: alen{AtLeast? b})
  : Lemma (requires None? (isect_at_least limit a b))
          (ensures (exists (l: nat). len_ok a l && len_ok b l))
let cex_cut_real ()
  : Lemma (isect_at_least 128 (AtLeast 65 0 65) (AtLeast 0 64 64) == None
           /\ len_ok (AtLeast 65 0 65) 65 /\ len_ok (AtLeast 0 64 64) 65
           /\ isect_at_least 128 (AtLeast 64 0 64) (AtLeast 0 64 64) == Some (64, 128))
```

Lean の `small_limit_exhaustive_sound` は、上限を 3 にしたモデルで、AND・OR・残りパターンを持つ 46561 個の `match` のどれでも、検査が非網羅の `match` を受理しないことを証明しています。この範囲では、空の一覧を返す処理が、非網羅の `match` を受理させることはありません。Lean の `limit_boundary_ok` は、`cutArms 64 64` ではどちらの節も到達不能と報告されないことを、F* の `isect_exact` は、上限の内側では長さの結果が 2 つのパターンの共通部分と一致することを、上限と 2 つのパターンによらず証明しています。モデルはバイト列リテラル（`LiteralKey::Bytes`）を写していないので、経路 2 に当たる定理はありません。

## 進め方

1. **`intersect` と `intersect_slices` にモードを渡します（`src/exhaustiveness.rs`）**
   - `intersect(left, right, wild)`（`:1518`）と `intersect_slices(ctor, left, right, wild)`（`:1485`）に、引数 `mode: Mode` を足します。`Mode` は `Copy` です（`:243`）。
   - 呼び出しは、`normalize` の `:976`（`normalize` が受け取った `mode` を渡します）、`intersect_slices` の中の `:1493`、`intersect` の中の `:1534`・`:1548`・`:1612`・`:1624`・`:1640` です。
   - `Mode::Row` の結果は、どの分岐でも今と同じにします。行が増えると、`E1021` の判定が変わるためです。`Search::signature`（`:1347`）は、列に `min_len` が 128 を超える `ArrayAtLeast` があると、列の全体を不完全と判定します（`:1394-1396`）。列の最初のコンストラクタが `Literal(Bytes)` のときも同じです（`:1406-1408`、[GA67](_completed/GA67-exhaustiveness-long-bytestring-signature.md)）。この 2 つの判定から、行を足すと、今は受理される 3e と 3f が `E1021` になると読めます（コードの読み取りによる見込みで、実行した結果ではありません）。今も、3e の AND の右辺を `[_, ..]` に替えた `match` は、`:1550-1582` が行にリテラルを返すので `E1021` になります（起票時に確認しました）。
2. **経路 1: `hi > MAX_NESTING` のとき、`Mode::Query` では左辺を返します（`:1605-1607`）**
   - `Mode::Row` では、今と同じ空の一覧を返します。
   - `Mode::Query` では、左辺の残りパターンの最小長を `lo` に上げた 1 つのパターン、`ArrayAtLeast { prefix: p1, suffix: s1, min_len: lo }` と `l_args` を返します。このパターンは右辺の要素の検査を持たないので、合致する値の集合は共通部分を含みます。`:243-249` の決まり（合致するかもしれない値は、合致するとみなす）に合います。`lo >= p1 + s1` なので、`:130-131` のコメントの条件 `min_len >= prefix + suffix` も満たします。
   - 監査の報告は、`ArrayAtLeast { prefix: max_p, suffix: max_s, min_len: lo }` を返す案を挙げています。この案は採りません。`lo < max_p + max_s`（再現 1 では 65 < 129）のときに、`min_len >= prefix + suffix` を満たさないパターンができます。
   - ワイルドカード（`Search::opaque` と同じ）を返す案も採りません。再現 1 の警告はなくなりますが、今は出ている 3c の正しい `W1003` も出なくなります。3c では、ワイルドカードの問い合わせに、1 番目の節が覆わない `[]` があるためです。
   - 左辺を返すと、再現 1・1f・1g では、3 行目の `[]` の行が問い合わせ（長さ 65・100・128 以上）を覆わないので、節は到達可能になります。1e・3a・3c・3f では、`[..]` と `[_, ..]` の行が問い合わせを覆うので、`W1003` が出ます。
3. **経路 2: `ArrayLen` と `Literal(Bytes)` の組の分岐を足します（`:1642` の前）**
   - `Mode::Query` で、`bytes.len()` が `ArrayLen` の長さと同じで、配列パターンの各要素がリテラルの同じ位置のバイトに合うときに、`:1575-1578` と同じ `Literal(Bytes)` のパターンを返します。要素の比較は、`variadic_matches_bytes(args, n, 0, bytes)`（`:1474-1483`）で書けます。両辺の順序が逆の組も同じ分岐にします。
   - 長さか要素が合わないときと、`Mode::Row` のときは、今と同じ空の一覧を返します。2d と 2e の警告と、3e の受理は変わりません。
   - 分岐はバイト列の長さで分けません。[GA67](_completed/GA67-exhaustiveness-long-bytestring-signature.md) が正規化の上限を変えても、2b の結果は変わりません。
4. **入れ子の位置の結果を確かめます**
   - `intersect_slices` は、要素の結果が空のときに全体を空にします（`:1494-1496`）。`Mode::Row` ではこの動作のままにします。`Mode::Query` では、2 で返したパターンが要素になり、追加 1h の問い合わせは `ArrayLen(1)` の中に左辺の残りパターンを持つ形になります。
   - `CoveragePat::Total(Some(payload))`（`:1019-1031`）は、ペイロードを `Mode::Row` で正規化します。この箇所は変えません。
5. **回帰テストを足します（`tests/match_exhaustiveness.rs`、`suite_frontend` に入っています）**
   - 新しい `#[test]` を 1 つ足し、パターンは `["_"; 65].join(", ")` と `"A".repeat(129)` で組み立てます。ヘルパーは既存の `accepts`（警告なしで受理し、Native と wasm のコードを生成する）・`unreachable`（`W1003` が付いたソースの範囲を返す）・`missing`（`E1021` の欠けている値を確かめる）を使います。
   - `accepts` で確かめるもの: 再現 1、1b、1c、1d、1f、1g、追加 1h〜1k、再現 2、2b、2c、2g、2h、3e。
   - `unreachable` で確かめるもの: 1e・2f（2 番目と 3 番目の節）、2d・2e・3a・3b・3c（2 番目の節）、3f（3 番目の節）。
   - `missing(source, "_")` で確かめるもの: 3d。
6. **文書を更新します**
   - `docs/architecture/03-frontend-and-types.md` の 175 行目（部分アクティブパターンの扱いの文）の後に、次の内容を足します。残りパターン 2 つの AND で `hi` が `MAX_NESTING` を超えるものと、`MAX_NESTING` を超える長さのバイト列リテラルと固定長の配列パターンの AND は、網羅性の行には何も寄与しません。到達可能性の問い合わせでは、前者は最小長を `lo` に上げた左辺として、後者は要素が合うときにリテラルとして扱います。
   - `node scripts/gen-docs.mjs` で `docs/architecture.md` を作り直します。
   - `docs/language/*.md` と `tsuzuri-docs`（`docs/expressions/pattern-matching.md` の「到達不能アーム警告（W1003）」の節）は、記述どおりの動作になるだけなので変えません。PR の説明に、利用者向けの更新するページがないと書きます。
7. **T2 の検証を実行します**（`AGENTS.md` の Verification）。`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo nextest run --locked --workspace`、`node scripts/gen-docs.mjs --check`、`node scripts/check-pr-ready.mjs` を実行します。

## 受け入れ条件

- [ ] 再現 1 を `tsuzuri check Main.tz` で検査すると、診断が出ません。`tsuzuri run Main.tz -O0` と `-O3` は、数値の行 `1`・`2`・`0`・`1` を出力して終了コード 0 で終わります。`tsuzuri check Main.tz --deny-warnings` も終了コード 0 で終わります。
- [ ] 対照 1f・1g と追加 1h〜1k を `tsuzuri check Main.tz` で検査すると、診断が出ません。
- [ ] 再現 2 と対照 2c・2h を `tsuzuri check Main.tz` で検査すると、診断が出ません。`tsuzuri run Main.tz -O0` と `-O3` は、数値の行 `1`・`2`・`0` を出力します。
- [ ] 対照 1b・1c・1d・2b・2g は、修正前と同じく診断が出ません。
- [ ] 対照 1e・2f は 4 行目と 5 行目に、対照 2d・2e は 4 行目に、修正前と同じ `W1003` が出ます。
- [ ] 3a と 3b は 4 行目に、3f は 5 行目に `W1003` が出ます。3f は `E1021` になりません。3c は、修正前と同じく 4 行目に `W1003` が出ます。
- [ ] 3d は、修正前と同じ `E1021`（`match is not exhaustive; missing: _`）です。3e は診断なしで受理され、`tsuzuri run Main.tz -O0` が `0`・`1` を出力します。
- [ ] `tests/match_exhaustiveness.rs` に「進め方」5 のテストがあり、`cargo nextest run --locked --test suite_frontend` が通ります。
- [ ] `docs/architecture/03-frontend-and-types.md` に「進め方」6 の記述があり、`node scripts/gen-docs.mjs --check` が通ります。
- [ ] `cargo nextest run --locked --workspace` と `node scripts/check-pr-ready.mjs` が通ります。

## 対象外

- 網羅的な `match` が、`Search::signature` の `split_len > MAX_NESTING`（`src/exhaustiveness.rs:1394-1396`）によって `E1021` で拒否される件は扱いません。検証者の 1 人が、`[]` から `[_ × 64]` までの 65 個の節に `[_ × 65, ..] & [.., _ × 64]` の節を続けた `match` が `E1021`（`missing: _`）になることを確認しました（64 個の節と `[_ × 64, ..] & [.., _ × 64]` では受理されます）。この `match` は、`intersect` が共通部分を正確に返しても、`split_len` が 129 になるので拒否されます。起票時に、AND を使わない `| [] -> 0 | [_, ..] -> 1 | [_ × 129, ..] -> 2` も同じ `E1021` になることを確認しました（`[_ × 128, ..]` では受理され、3 番目の節に `W1003` が出ます）。この件のチケットはまだありません。
- 128 バイト以上のバイト列リテラルの後に `[..]` を置いた `match` が `E1021` になる件は、[GA67](_completed/GA67-exhaustiveness-long-bytestring-signature.md) で扱います。このチケットと同じ `src/exhaustiveness.rs` と `tests/match_exhaustiveness.rs` を変えるので、同じ作業レーンで続けて直せます。
- `Mode::Row` で、上限を超える AND の共通部分を行に足すことは扱いません。上の 2 つの件が直るまでは、行を足すと、今は受理される 3e と 3f が `E1021` になる見込みです（「進め方」1）。
- `Mode::Query` で、経路 1 の問い合わせを左辺より狭くすることは扱いません。前方の節が、右辺の要素の検査に合う値だけを覆っている場合は、修正後も `W1003` が出ません。
- `MAX_NESTING`（128）の値と、`E1017` の上限（1024 通り、$2^{24}$ ステップ）は変えません。
- 丸括弧のパターンの中の負のリテラルが式として読まれる件は [GA80](_completed/GA80-parenthesized-pattern-nested-negative-literal.md)、`i128` のリテラルの `match` が `-O0` で別の節を選ぶ件は [GA75](_completed/GA75-match-i128-switch-wrong-arm-at-o0-aarch64.md)、`match` の節を書き換えずに残す単純化によるコンパイラのパニックは [GA76](_completed/GA76-simplifier-unsubstituted-inlined-parameter-panics.md) で扱います。

## 追加の調査結果（2026-12-23）

HEAD `53d32133` のコンパイラ（`2026.12.22+stable.1`、macOS arm64）で確かめました。「進め方」1〜3 は、ソースの複製に当てて試しました。再現 1・2、対照 1b・1c・1e〜1g・2b〜2h、追加 1h・1j・1k、3a〜3f の `tsuzuri check` は、期待する結果になります。

### 同じ誤りは、匿名共用体の `&` でも起きる（経路 3）

`intersect` は、型テストとリテラルの組と、匿名共用体のリテラルどうしの組にも、空の一覧を返します。

```text
def kind :: (i64 | string) -> i64 = \value ->
    match value with
    | :? string -> 0
    | :? string | (:? i64 & 1) -> 1
    | _ -> 2

def main :: unit -> i32 = \() ->
    do! IO.puts $"{kind 1} {kind 2} {kind "a"}"
    0
```

4 行目に `W1003` が出ますが、`kind 1` は 4 行目を選び、出力は `1 2 0` です。`(1 & :? i64)` と `(1 & 1)` でも同じです。匿名共用体のリテラルを比べるキーが今はないので、GC47 がキーを足すときに、このチケットの `mode` を使って直します。

### GA67 の「追加の調査結果」の規則と組み合わせるとき

GA67 の「追加の調査結果」は、`Search::signature` と `Search::run` から `MAX_NESTING` との比較を除く規則を勧めています。この規則の後は、`Mode::Row` に行を足しても 3e と 3f は受理されます。そこで、経路 1 と経路 2 を次の規則にすると、「対象外」の 2 つの `E1021` も消えます。

- 経路 1: `hi - lo` が `MAX_NESTING` 以下なら、どちらのモードでも今と同じ式で正確な共通部分を返します。それより大きければ、「進め方」2 のとおりにします（`Mode::Row` は空、`Mode::Query` は左辺）。
- 経路 2: どちらのモードでも、合うときに `Literal(Bytes)` を返します。

`hi` の上限をすべて除いてはいけません。`[_ × 1100, ..] & [.., _ × 1100]` を試すと、長さごとの選択肢が 1,024 通りを超え、今受理される `match` が `E1017` で拒否されました。600 個ずつでも、作業量の上限で `E1017` になります。上の規則では、どちらも受理されます。

試した結果、`[]` から `[_ × 64]` までの 65 個の節に `[_ × 65, ..] & [.., _ × 64]` を続けた `match` は、警告なしで受理されました。`[]`・`[_, ..]`・`[_ × 129, ..]` も受理され、3 番目の節に `W1003` が出ます。3d の診断は `missing: []` に変わるので、受け入れ条件と回帰テストの 3d の文を合わせます。ほかの表の結果は、「進め方」1〜3 だけのときと同じです。

### 追加する受け入れ条件

- [ ] GA67 の規則と両方が入った後、「対象外」の 2 つの `match` が受理され、3d が `missing: []` の `E1021` になる。
- [ ] 節が `[]`、`[_ × 1100, ..] & [.., _ × 1100]`、`_` の `match` が、今と同じく診断なしで受理される。
