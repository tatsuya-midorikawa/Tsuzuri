# GC86: `@no_trap` の検査が、トラップしない配列パターン `[.., last]`・`[head, ..rest]` を拒否し、逆に、アクティブパターンの引数にある範囲外の添字を受理する

| 項目 | 内容 |
| --- | --- |
| ID | GC86 |
| 分類 | 不具合（効果の検査の誤り。正しい関数の拒否と、トラップする関数の受理） |
| 優先度 | P2（A は、添字で書き直せば避けられる拒否。B は、トラップする関数を `@no_trap` と認め、既定の最適化でトラップの種類も変えるが、起きるのは、アクティブパターンの引数にリテラルの添字を書いたときに限られる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 関連 | A20・A44・PR71 |
| 親 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 状態 | done |
| 起票 | 2026-12-23（A は、配列パターンの書き方の列挙で見つけ、別の担当が最初から再現して確かめた。B は起草のときに見つけた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 と 2 の修正は、ソースの複製に当てて試した。`suite_types` の `effects_` と `suite_stdlib` の `fusion_law` のテストは通った。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（どちらも、仕様が決めている判定に合わせる修正。B の修正で、トラップしうる関数が新しく `E1031` になる） |
| 影響 | `@no_trap` の検査（最適化の水準とターゲットによらない）。B は、配列の融合が働く `-O1`〜`-O3`（既定を含む）の `run` と `build` でも起きる |
| 主な影響ファイル | `src/effects.rs`（`Scan::node` の `K::Call`・`K::Index`・`K::Slice`）, `tests/effects_trap.rs`, `tests/fusion_law.rs` |
| 再現 | 「現状」を参照 |

## 現状

### A. 範囲内と決まっている要素とスライスを拒否する

- 再現プログラム（`Main.tz`）:

```text
@no_trap
def last_or :: i64 -> ref [i64] -> i64 = \fallback xs ->
    match xs with
    | [] -> fallback
    | [.., last] -> last

def main :: unit -> i32 = \() ->
    do! IO.puts $"{last_or 0 (ref [4, 8, 15])} {last_or 0 (ref (new [i64] (0, \i -> i)))}"
    0
```

- 実際の結果: `tsuzuri check` が `last` の位置を拒否します。パターンには条件を書けないので、表示される対処（`if` で囲む）は使えません。`@no_trap` を外すと、既定と `-O0` のどちらでも `15 0` を表示します。

```text
./Main.tz:5:12: error[E1031]: 'Main.last_or' is marked '@no_trap' but this expression indexes without a proof that the index is in range; guard it ('if i >= 0 && i < xs.length then xs[i] else ...') or use 'Array.try_item' and match the Maybe
```

- 期待する結果と根拠: 受理するはずです。`docs/language/05-control-and-expressions.md` のパターンの表は、残りパターンが「長さ `>= prefix + suffix` に一致し」と定めているので、一致した後の要素とスライスは必ず範囲内です。同じ文書の「効果の表明（`@no_alloc`・`@no_copy`・`@no_trap`・`@terminates`）」は、`trap` に「網羅された `match` は含めません」と書いています。

| `@no_trap` の関数の配列パターン | `tsuzuri check` |
| --- | --- |
| `[a, b]`、`[head, ..]`、`[..rest]`、`[head, .._]`、`["GET"B, ..]`、リストの `head :: rest` | 受理する |
| `[head, ..rest]`（`rest` を使わなくても同じ）、`[.., last]`、`[..init, last]`、`[a, .., z]`、`[a, ..mid, z]`、`[.., 0]`、`[.., "X"B]` | `E1031` |
| 上の行の形を、レコードのフィールド・`Some`・ほかの配列パターンの中、`as`、OR パターン、`let [head, ..rest] = xs else return 0` に書いたもの | `E1031` |

### B. アクティブパターンの引数の、範囲外の添字を受理する

- 再現プログラム（`Main.tz`）:

```text
def (|Above|_|) :: i64 -> i64 -> bool = \limit value -> value > limit

@no_trap
def grade :: ref [i64] -> i64 -> i64 = \limits score ->
    match score with
    | Above (limits[1] * 10) -> 2
    | Above (limits[0] * 10) -> 1
    | _ -> 0

def main :: unit -> i32 = \() ->
    do! IO.puts $"{grade (ref [5, 8]) 63}"
    do! IO.puts $"{grade (ref [5]) 63}"
    0
```

- 実際の結果: `tsuzuri check` は、何も表示せずに受理します。`tsuzuri run` は、既定・`-O0`・`--backend fast` のどれでも、`1` を表示した後に `trap: index out of bounds at ./Main.tz:6:14` で終わります。

- 期待する結果と根拠: `check` が `E1031` で拒否するはずです。`limits[1]` は利用者が書いた添字で、仕様の `trap` の「範囲外の添字」に当たります。同じ式をガード（`n when n > limits[1] * 10`）かアームの本体に書くと、今も `E1031` です。

- 配列の融合への影響: 融合は同じ要約を読み、トラップしない関数を呼ぶループだけを、配列を作るループとまとめます（`src/effects.rs` の 4673 行の `FUSION_FORBIDDEN_FOLD`）。`grade` がトラップしないとみなされるので、次のプログラムでは、`t` の 2 番目の要素を作る前に `grade` が呼ばれ、トラップの種類が変わります。属性は要りません。

```text
def (|Above|_|) :: i64 -> i64 -> bool = \limit value -> value > limit

def grade :: ref [i64] -> i64 -> i64 = \limits score ->
    match score with
    | Above (limits[1] * 10) -> 2
    | Above (limits[0] * 10) -> 1
    | _ -> 0

def main :: unit -> i32 = \() ->
    let limits = [5]
    let t = new [i64] (3, \i -> 10 / (1 - i))
    let mut acc = 0
    for x in t do
        acc = acc + grade (ref limits) x
    do! IO.puts $"{acc}"
    0
```

| `tsuzuri run` の設定 | 結果 |
| --- | --- |
| `-O0`、`--backend fast`、`TSUZURI_SIMPLIFY=off` の `-O3` | `trap: integer division by zero at ./Main.tz:11:33`（正しい。`t` を先に作り終える） |
| 既定、`-O1`、`-O3` | `trap: index out of bounds at ./Main.tz:5:14` |

  条件をガードで書いた `grade` では、`-O3` でも `integer division by zero` です。`docs/language/01-overview-and-declarations.md` の「ソースと宣言」は、融合を有効にする `TSUZURI_SIMPLIFY` について「評価順序、トラップの種類と順序、解放の回数と順序、診断、終了コードは変わりません。」と書いています。

- 受理される形: 引数の中の、リテラルの添字すべて。`Above (if v > 3 then xs[5] else 0)`、`Above (0 + (match v with | 3 -> xs[5] | _ -> 0))`、`Above (id2 xs[5])`、`Maybe` を返す認識器、必ず一致する認識器（`(|Split|)`）、ジェネリックな認識器、別のモジュールの認識器（`Lib.Above`）の引数、`utf8string` の添字も同じです。`match` のほかに、`for`・`let`・`let … else` のパターンと、OR・AND パターンの中でも起きます。引数の中のリテラルでない添字、スライス、除算は、今も `E1031` です。

### 原因（行番号は HEAD `53d32133` のもの）

`src/effects.rs` の `Scan::node` は、`match` のアームの条件と束縛の式を、`pattern` の印を付けて調べます（2728〜2761 行）。`K::Index`（2856〜2892 行）は、この印があり、添字がリテラルなら `pattern-projection` として免除します（2864 行）。この条件は、2 つの点で誤っています。

- A: パターンの展開が作る式は、リテラルの添字だけではありません。A44 で足した残りパターンは、`last` を `xs[xs.length - 1]`、`rest` をスライスにします（`src/control.rs` の `PatternKind::ArrayRest`、1977 行から）。どちらも長さの検査の後にあるのに、添字は免除の条件に合わず、`K::Slice`（2893〜2913 行）には免除がありません。
- B: `pattern` の印は、子の式へそのまま渡ります。アクティブパターンの認識器の呼び出しも条件の式なので、利用者が書いた引数（`src/control.rs` の 2848〜2889 行で、一致させる値の前に並べる）まで、パターンの展開が作った式とみなされます。

A は配列パターンの書き方を列挙して `check` に渡し、B は `ctx.pattern` を読む行を調べて見つけました。モデルは使っていないので、付録はありません。

## 進め方

1. `src/effects.rs` の `Scan::node` の `K::Call` で、呼び出し先が認識器なら、最後の引数（一致させる値）だけに `ctx.pattern` の印を渡し、それより前の引数には `pattern: false` を渡します。認識器は、名前が `$active.` で始まる関数です（`src/parse_control.rs` の 52 行が付け、`src/check.rs` の 5683 行と 7624 行も同じ条件で見分けています）。これで、印の付いた式は、パターンの展開が作った式だけになります。
   - 認識器でない呼び出しでは、今と同じく、すべての引数に印を渡します。要素のパターンが配列のリテラルのとき（`["GET"B, ..]`）は、その比較が `Eq` のメソッドの呼び出しに展開され、パターンが取り出した要素が 1 番目の引数になるからです。呼び出し先を区別せずに最後の引数だけへ印を渡すと、今受理される `["GET"B, ..]` が `E1031` になります（試して確かめた）。
2. `K::Index` の免除から「添字がリテラル」の条件を外し、`ctx.pattern` だけで `pattern-projection` とします。`K::Slice` にも、全体のスライス（`whole-view`）の次に同じ免除を足します。1 を先に入れます。2 だけでは、B の受理される形が増えます。
3. `tests/effects_trap.rs` の `matches_do_not_trap` に、A の表の形（`no_trap`）と、B の形（`trap`）を足します。`tests/fusion_law.rs` の `fusion_law_respects_effects_traps_drop_and_early_exit` に、B のループを足します。
4. 仕様の文は変わりません。`docs/stability.md` の「既知の例外」に、B の形が `E1031` になることを書きます。`tsuzuri-docs` は、`contracts-and-attributes.md` の `@no_trap` の表に、パターンが取り出す要素と残りのスライスは受理されることを足します。

## 受け入れ条件

- [x] A のプログラムが受理され、`15 0` を表示する。A の表で `E1031` の形と、要素に認識器を使う `[.., Above 3]` が、すべて受理される。
- [x] B のプログラムが、`Main.tz:6:14` の `E1031` になる。「受理される形」の各行も `E1031` になる。
- [x] B の融合の例が、既定・`-O0`・`-O1`・`-O3`・`--backend fast` で `trap: integer division by zero at ./Main.tz:11:33` になる。
- [x] 今受理される `[a, b]`・`[head, ..]`・`["a", ..]`・`[1.5, ..]`・`["GET"B, ..]`・`[|a, b|]`・`head :: rest` と、要素に認識器を使う `[Above 3, ..]`、範囲の解析が証明する引数 `Above (if xs.length > 5 then xs[5] else 0)` が、`@no_trap` の関数で受理される。
- [x] `cargo nextest run --locked --test suite_types effects_`、`cargo nextest run --locked --test suite_stdlib fusion_law` が通る。

## 対象外

- 範囲の解析が証明する添字の形を増やすこと。
- `xs[..<xs.length - 1]` のように、利用者が書いたスライスの範囲の証明を広げること。

## 実装と検証（2026-12-26）

- 実装した内容:
  - `src/effects.rs` の `Scan::node` の `K::Call` で、呼び出し先がアクティブパターンの認識器（関数名が `$active.` で始まる）のときは最後の引数（一致させる値）だけに `ctx.pattern` を渡し、利用者記述の先行引数には `pattern: false` を渡すようにした。
  - `K::Index` の `pattern-projection` 免除条件からリテラル添字の制限を外し、`K::Slice` の `whole-view` の次に `ctx.pattern` による `pattern-projection` 免除を追加した。
  - `tests/effects_trap.rs` の `matches_do_not_trap` に A の各配列残りパターン形・既存受理形・証明付きアクティブパターン引数と、B の各アクティブパターン引数添字形（`match`/`for`/`let ... else`/OR/AND/`Maybe`/total/generic）を追加した。
  - `tests/fusion_law.rs` の `fusion_law_respects_effects_traps_drop_and_early_exit` に `active_grade_loop` を追加し、生産ループと消費ループが融合されず Native `-O0`・`-O3` とも `division by zero` でトラップすることを検証した。
  - `docs/stability.md` の「既知の例外」に GC86 の変更を追記した。
- 実行したコマンドと結果:
  - `cargo fmt --all -- --check`: 成功。
  - `node scripts/slot.mjs -- cargo nextest run --locked --profile ci --color never --show-progress=none --status-level=fail --final-status-level=fail --failure-output=immediate-final --test suite_types effects_`: 初回は新テストの型/構文誤り（`ref [[ubyte]]`・`[||]`・括弧・`for` 網羅性）以外 98/99 通過。修正後 `effects_trap::matches_do_not_trap` が 1 passed（計 99 passed）。
  - `node scripts/slot.mjs -- cargo nextest run --locked --profile ci --color never --show-progress=none --status-level=fail --final-status-level=fail --failure-output=immediate-final --test suite_stdlib fusion_law`: 初回は新 IR アサーションがスタック `alloca [3 x i64]` を考慮していなかった以外 20/21 通過。修正後 `fusion_law::fusion_law_respects_effects_traps_drop_and_early_exit` が 1 passed（計 21 passed）。
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --all-targets -- -D warnings`: 成功。
- チケットから外れた判断: なし。
- 更新した文書: `docs/stability.md`（統合時に `tsuzuri-docs` の `contracts-and-attributes.md` を更新予定）。
- 変更したファイル: `src/effects.rs`, `tests/effects_trap.rs`, `tests/fusion_law.rs`, `docs/stability.md`, `_features/_completed/GC86-no-trap-array-rest-and-active-pattern-index.md`。
