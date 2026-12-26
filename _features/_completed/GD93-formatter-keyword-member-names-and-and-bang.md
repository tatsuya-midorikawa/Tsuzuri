# GD93: `tsuzuri fmt` が、`Set.union(a, b)` や `pick::<Maybe<i64>>(x, 9)` の `(` の前に空白を入れ、行頭の `and!` をトップレベルの宣言として列 0 に出力するため、正しいファイルが `E2000` で拒否されるか、字下げの規則と違う形に書き換えられる

| 項目 | 内容 |
| --- | --- |
| ID | GD93 |
| 分類 | 不具合（整形。正しいファイルの拒否と、規則と違う空白・字下げの出力） |
| 優先度 | P2（該当する形が 1 か所あると、そのファイルを整形できない。書き込まれた出力の意味は変わらず、別の書き方で避けられる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 関連 | [GC38](GC38-fmt-refuses-accepted-layouts.md)（`src/formatter.rs` の `spacing`・`Layout::before`・`Layout::token` を変更する）・[GC51](GC51-fmt-prefix-operator-in-parentheses.md)（`Hints::prefixes` の作り方を変更する。`spacing` は変えない）・[GD94](_completed/GD94-space-before-bang-read-as-computation-keyword.md)（`spacing` の `:1011` に `Match` を足す）。3 つとも原因が違うので、順序は問わない, [G05](_completed/G05-formatter.md)（空白の規則）, [G46](_completed/G46-formatter-elif-after-else-less-if.md)（同じ種類の不具合）, [G72](_completed/G72-contextual-keywords-in-member-and-field-names.md)（`to`・`downto` のメンバー名）, [B05](_completed/B05-computation-expression-extensions.md)（`and!`）, [B09](_completed/B09-local-let-rec.md)（`let rec ... and` の字下げ） |
| 親 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（整形の結果を `docs/language.md:241-242` の規則に合わせる修正。言語の構文と意味は変えない） |
| 影響 | `tsuzuri fmt`・`fmt --check` と、同じ関数を使う言語サーバーの整形。`union`・`new`・`yield` という名前のメンバー、入れ子の型引数の `>>`・`>>>`、`u8"..."B` の直後に `(` か `[` を続けた式と、行頭に `and!` を書いた束縛のグループ。コンパイルの結果には影響しない |
| 主な影響ファイル | `src/formatter.rs`（`Hints`、`Canonical::expression`、`Canonical::computation`、`Layout::before`、`Layout::token`、`spacing`）, `tests/formatter.rs`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

`tsuzuri fmt` は、トークンの列を `spacing`（`src/formatter.rs:906-1040`）と `Layout::before`（`:603-752`）の規則で出力し、出力を構文解析し直して、整形前の構文木と比べます（`:32-49`）。出力が構文エラーになるか、構文木が違えば、`E2000` を報告してファイルを書き込みません。構文木が同じなら、規則と違う空白や字下げもそのまま書き込みます。

期待する動作は `docs/language.md` が定めています。

- `:241`: 「4 スペースのインデント、演算子や区切り記号の周囲の空白、コメント外の行末空白の除去、およびファイル末尾の単一改行を適用します。」
- `:242`: 「明示的な関数呼び出しや添字アクセスと、空白区切りの引数適用の構文的差異は確実に保持されます。」
- `:244`: 意味が変わるときに書き込まないための検査として、構文木の比較を説明しています。正しいファイルを拒否してよいとは書いていません。

ディレクトリを渡した `tsuzuri fmt .` は、`E2000` になるファイルが 1 つあると、整形が必要なほかのファイルも書き込まずに終了コード 1 で終わります。言語サーバーは、`E2000` のとき整形の結果に `null` を返します（`format_document`、`src/lsp.rs:3610-3631`）。

再現プログラムは macOS arm64 で実行しました。Linux と Windows では実行していません。整形の処理に、ホストやターゲットで変わる部分はありません。

### 欠陥 1: キーワードのメンバー名と `>>`・`>>>` の直後の `(` の前に空白が入る

`spacing` の `:984-1008` は、`(`・`[`・`[|` の直前のトークンが一覧にある種類のときだけ、元のソースの隣接を保ちます。一覧にない種類の後では、`:1039` の `" "` を返します。構文解析器は、直前の式に隣接する `(`・`[` を、トークンの種類によらず呼び出し・添字として読み（`src/parser.rs:6309-6315`）、離れた `(a, b)` をタプル 1 個の引数として読みます（`Parser::application`）。一覧には、式の末尾になる次の種類がありません。

- `New`・`Union`・`Yield`: `.` の後のメンバー名になります（`is_dot_member`、`src/parser.rs:6874-6884`。`docs/language.md:168-169`）。G72 は、同じ関数が受け付ける `To`・`Downto` だけを一覧に足しました。
- `DoubleGreater`・`TripleGreater`: 入れ子の型引数を閉じます。`generic_tokens` はどちらも閉じ括弧として数えますが（`src/formatter.rs:891-898`）、`:985` の条件は `Greater` だけを調べます。
- `ScalarString`: `u8"abc"B` です。

`Main.tz`:

```text
let a = Set.singleton 1
let b = Set.singleton 2
let c = Set.union(a, b)
Debug.print (Set.len (ref c))
```

```sh
tsuzuri run -O0 Main.tz
tsuzuri fmt --check Main.tz
```

- 実際: `tsuzuri run` は標準エラーに `2` を表示します。`tsuzuri fmt --check` と `tsuzuri fmt` は、`Main.tz:1:1: error[E2000]: formatter would change program semantics; please report a bug` を報告し、終了コード 1 で終わります。
- 期待: `fmt --check` は何も報告せず、終了コード 0 で終わる。

次の形も、どれも `tsuzuri run` は成功します。期待する結果は、整形しても変わらないことです。

| 形 | 今の `fmt` |
| --- | --- |
| `pick::<Maybe<i64>>(Maybe.Some 3, 9)`、`pick::<Maybe<Maybe<i64>>>(none, 9)`、`Merge.yield(1, 2)`（`Merge.tz` の関数） | `E2000`（構文木が変わる） |
| `Set.union(Set.singleton 2)(a)`、`items::<Maybe<i64>>(Maybe.Some 3)[1]`、`u8"abc"B[1]` | `E2000`（同上） |
| `ref Set.union(Set.singleton 1, Set.singleton 2)` | `E2000`（出力が構文エラーになる） |
| `Arc.new(5)`、`Rc.new(5)`、`pick::<Maybe<i64>>(Maybe.Some 3)` | `Arc.new (5)` のように空白を足して書き込む |
| 宣言 `fn union(x: i64, y: i64) -> i64 {` | `fn union (x: ...` と書き込む |
| `h(1, 2)`、`Set.insert(2, a)`、`pick::<i64>(3, 9)`、`"abc"B[1]`、`fn plain(x: i64) -> i64 {` | 変わらない |

引数が 1 個の呼び出しでは、呼び出しと空白適用の構文木が同じなので、比較で見つかりません。

### 欠陥 2: 行頭の `and!` がトップレベルの宣言として扱われる

`Layout::before` の `:638-661` は、括弧の外で行頭にある `And` などのキーワードを宣言の始まりとみなし、字下げの段を最上位まで捨てて列 0 に出力します。`and` の例外は `let rec` のグループの `and`（`group_member`、`:636-637`）だけです。`and!` では次のトークンが名前ではなく `Bang` なので、例外になりません。

`spacing` の `:1009-1015` は、`!` を `let`・`do`・`return`・`yield`・`use` の後では詰めますが、`and` の後では詰めず、`and !` と出力します。

`Main.tz`:

```text
def both :: bool -> Maybe<i64> -> Maybe<i64> -> Maybe<i64> = \c a b ->
    if c then
        let! x = a
        and! y = b
        return x + y
    else
        Maybe.None
Debug.print (both true (Maybe.Some 1) (Maybe.Some 2))
```

実行と整形のコマンドは欠陥 1 と同じです。

- 実際: `tsuzuri run` は標準エラーに `Some 3` を表示します。`tsuzuri fmt --check` と `tsuzuri fmt` は、`E2000`（`formatter produced invalid syntax: expected the end of the file; declarations must precede the entry-point code; please report a bug`）を報告し、終了コード 1 で終わります。
- 期待: `fmt --check` は何も報告せず、終了コード 0 で終わる。

構文解析器は、`and!` の列も、`and` と `!` の間の空白も調べません（`src/parser.rs:6005-6007`）。そのため、関数の本体の直下では、列 0 に動かした出力の構文木が元と同じになり、書き込まれます。

| `and!` の位置 | 今の `fmt` |
| --- | --- |
| `match` のアームの中 | `E2000`（上と同じ） |
| `@checked let! x = ...` の次の行 | `E2000`（出力が構文エラーになる） |
| 関数とラムダの本体の直下 | 列 0 の `and ! y = b` を書き込む。`and! y =` の次の行に書いた右辺も 4 列左へ動く。2 回目の `fmt --check` は終了コード 0 |
| `Maybe { ... }` と `{ ... }` の中 | 列は変わらず、`and ! y = b` を書き込む |
| `Maybe { ... }` の中で、`let!` より 2 列浅い | `and ! y = b` を `let!` の列に書き込み、次の `return` を 4 列右へ動かす |
| `let! x = a and! y = b`（1 行） | `let! x = a and ! y = b` を書き込む |
| `let!` を 2 つ続けた形、`if` の分岐の中の `let rec ... and ...` | 変わらない |

`tests/fixtures/computations/Main.tz` を整形すると、290 行目の `    and! second = Maybe.Some 21` が、列 0 の `and ! second = Maybe.Some 21` になります。`corpus_is_idempotent_and_semantically_unchanged`（`tests/formatter.rs:443`）は、構文木と 2 回目の整形の結果だけを比べるので、この変化を見つけません。

`and!` の行の期待する位置は、同じグループの `let!` の行の字下げです。`docs/language.md:6560` は、`let rec` のグループについて「`and` を `let rec` と同じインデントに置きます」と定めています。`!` を詰める形は、`use ! value` を `use! value` に整形する `tests/formatter.rs:111-114` と同じです。

### 形式モデルでの反例

```text
theorem cex_keyword_member_call :
    K.endsOperand .kwMember false = true
      ∧ spacing .kwMember .lparen ⟨false, false, false, false, false⟩ = .space
      ∧ ¬ KeepsCallForm .kwMember ⟨false, false, false, false, false⟩
      ∧ parseCall (spacing .kwMember .lparen ⟨false, false, false, false, false⟩) 2
          ≠ parseCall (sepOf false) 2

let cex_and_bang_leaves_block (block_indent: pos)
  : Lemma (line_indent AndKw true false false block_indent = 0 /\
           line_indent AndKw true false false block_indent < block_indent) = ()
```

`spacing` と `line_indent` は `src/formatter.rs` の規則を、`parseCall` は構文解析器の読み方を写したものです。一覧にある種類と 1 つの `>` の後では呼び出しの形が保たれることと、宣言のキーワードで始まらない行がブロックの字下げを保つことも証明しています。

## 進め方

修正後の動作についての説明は、ソースを読んで求めたものです。試作はしていません。

1. **呼び出しと添字の開き括弧を、構文木から決めます（欠陥 1）。**
   - `Hints`（`src/formatter.rs:490`）に `postfix_opens: BTreeSet<usize>` を足します。`Canonical::expression` は、範囲を消す前に、`Call(callee, _)` の `callee.span.end` と、`Index`・`Slice`・`MultiIndex` の対象の `span.end` を入れます。型引数の付いた呼び出しでは、`TypeApply` の範囲は閉じる `>>` の終わりまであります（`Parser::postfix`、`src/parser.rs:6996-7014`）。
   - 関数とメソッドの宣言名の `span.end` も入れます（`canonicalize` の `canonical.ident(&mut function.name)` と、`class`・`instance` の `method.name`）。
   - `spacing` は、`current` が `LeftParen` か `LeftBracket` で、`current.span.start` がこの集合にあれば、`:984` の判定より前に `""` を返します。空白適用では `(` が呼び出し先の終わりより後ろにあるので、一致しません。
   - `:984-1008` の一覧は、式ではない位置のために残します。一覧に `New` と `DoubleGreater` を足すだけの方法は採りません。`new[i64](3, f)` を `new [i64](3, f)` に、`f >>(add 1)` を `f >> (add 1)` に直す今の動作が変わるためです。
2. **`and!` をグループの `let!` の行にそろえます（欠陥 2）。**
   - `Hints` に `and_groups: BTreeMap<usize, usize>` を足します。`Canonical::computation`（`:1655`）は、範囲を消す前に、`LetAnd` の文の `span.start` から `span.end` への対応を入れます。`@checked let!` の文の `span` も `let` から始まります（`checked_computation_statement`、`src/parser.rs:5735`）。
   - `Layout::token`（`:764`）は、`and_groups` にある `let` を処理するとき、その `let` が行の先頭か、行頭の `@checked` の直後にあれば、行の字下げ（引数 `indent`）を記録します。
   - `Layout::before` は、行頭の `And` の次が `Bang` のとき、その位置を含む `and_groups` の範囲のうち、開始が最も後ろのものを選びます。字下げの記録があれば、`levels` を変えずにその値を返します。`let!` の右辺の中に別のグループがあるときは、内側のグループが選ばれます。
   - 記録がないとき（`Maybe { let! x = a` の次の行に `and!` を書いた形）は、`:638-661` の分岐に入らず、ほかの文と同じ規則を使います。
   - `:638-661` の例外に `and!` を足すだけの方法は採りません。今の `fmt` がすでに列 0 に書き込んだ `and !` が元の位置に戻らず、`Maybe { ... }` の中で浅い列に書いた `and!` の次の行も右へ動いたままになります。
   - `spacing` の `:1011` に `And` を足します。
3. **回帰テスト（`tests/formatter.rs`）**
   - `formatted_in`（`:717`）で、「受け入れ条件」の各プログラムの整形の結果を期待する文字列と比べます。この関数は、2 回目の整形の結果と、整形の前後の構文木も比べます。
   - `fingerprints_ignore_positions_but_preserve_program_structure`（`:415`）に、`Set.union (a, b)` と `Set.union(a, b)` の `assert_ne!` を足します。
   - `tests/fixtures/computations/Main.tz` を整形しても、行頭の `and!` の行が変わらないことを確かめます。
4. **文書**: `docs/architecture/03-frontend-and-types.md:72` に、呼び出しと添字の開き括弧と、`and!` のグループの位置を構文木から求めることを足し、`node scripts/gen-docs.mjs` を実行します。`docs/language/*.md` と `tsuzuri-docs` は、書かれている動作に戻るだけなので変えません。

## 受け入れ条件

- [x] 欠陥 1・2 の再現プログラムで、`tsuzuri fmt --check Main.tz` が何も報告せず、終了コード 0 で終わる。
- [x] 欠陥 1 の表の形が、整形しても 1 バイトも変わらない。
- [x] `match` のアーム、`@checked let!` の次の行、関数の本体、型を書かないラムダの本体、`Maybe { ... }`、`{ ... }`、1 行の `let! x = a and! y = b` で、`let!` と同じ字下げに書いた `and! y = b` が変わらない。`and! y =` の次の行に書いた右辺も変わらない。
- [x] 今の `fmt` の出力を元に戻せる。関数の本体で列 0 に書いた `and ! y = b` が、整形で `    and! y = b` になる。`let!` より 2 列深い `and!` と 2 列浅い `and!` も、関数の本体と `Maybe { ... }` の中で `let!` と同じ列になり、次の `return` の列は変わらない。
- [x] `let! x = Maybe { ... }` の `{ ... }` の中に別の `let!`・`and!` のグループがあり、その後に `and! y = b` が続くプログラムで、それぞれの `and!` が自分のグループの `let!` の列になる。
- [x] 次のプログラムは、今も `fmt --check` が終了コード 0 で、`tsuzuri run -O0` が標準エラーに `Some 3`・`13`・`2` を表示する。修正後も同じになる。

  ```text
  def pick<'a> :: 'a -> 'a = \x -> x
  def add :: i64 -> i64 -> i64 = \x y -> x + y
  def neg :: bool -> i64 = \flag ->
      let r = match !flag with | true -> 1 | false -> 2
      r
  let xs = new [i64](3, \i -> i)
  let r = Arc.new (5)
  let c = Set.union (Set.singleton 1) (Set.singleton 2)
  let twice = pick::<i64> >> (add 1)
  Debug.print (pick::<Maybe<i64>> (Maybe.Some 3))
  Debug.print (xs[1] + deref (Arc.get (ref r)) + Set.len (ref c) + twice 4)
  Debug.print (neg true)
  ```

- [x] `new[i64](3, f)` は `new [i64](3, f)` に、`f >>(add 1)` は `f >> (add 1)` に整形されるまま変わらない。
- [x] `std/`・`examples/`・`benchmarks/`・`tests/fixtures/` の各ファイルの整形の結果で、修正の前後に違うのは、`and!` の列と `and !` の空白だけである。
- [x] `cargo nextest run --locked --test suite_frontend formatter::` が、既存の期待値を変えずに成功する。
- [ ] `node scripts/gen-docs.mjs --check` が成功する。

## 対象外

- `match! m with` を `match ! m with` に書き換える動作と、`match !e`・`return !e`・`yield !e`・`do !e` の読み方。[GD94](_completed/GD94-space-before-bang-read-as-computation-keyword.md) の「進め方」4 が、`spacing` の同じ条件に `Match` を足します。GD94 は、この案で承認済みです（D-76）。
- 縦に揃えた `match!` のアーム、`{` で始まるプレースホルダー、`~ ~ ~n` などの `E2000`。[GC38](GC38-fmt-refuses-accepted-layouts.md) が直します。
- `f (-1)` を `f (- 1)` に書き換える動作。[GC51](GC51-fmt-prefix-operator-in-parentheses.md) が直します。
- `E2000` の診断に原因の行を付けることと、拒否されたファイルを飛ばしてディレクトリの残りを整形すること。

## 実装と検証（2026-12-26）

- 欠陥 1: `Hints::postfix_opens` に `Call` の `callee.span.end`、`Index`/`Slice`/`MultiIndex` の対象 `span.end`、および関数・クラスメソッド・デフォルトメソッド・インスタンスメソッド宣言名の `span.end` を登録し、`spacing` で直後の `(`/`[` に `""` を返すようにした（`new[i64]` と `f >>(add 1)` は対象外のまま）。
- 欠陥 2: `Hints::and_groups` に `LetAnd` 文の `(start, end)` を登録し、`Layout::token` で行頭または行頭 `@checked` 直後の `let` の字下げを記録、`Layout::before` で行頭 `and!` を最内グループの `let!` の列に揃えるようにした。`spacing` の `!` 密着条件に `And` を追加した。
- 文書: `docs/architecture/03-frontend-and-types.md` を更新（`docs/architecture.md` の再生成は統合時に実施）。
- 回帰テスト: `tests/formatter.rs`（`gd93_formats_postfix_keyword_members_and_and_bang_groups`、`fingerprints_ignore_positions_but_preserve_program_structure`）。
- 検証結果:
  - `cargo fmt --all -- --check` 通過
  - `cargo clippy --locked --workspace --all-targets -- -D warnings` 通過
  - `suite_frontend` (`formatter::`): 48 passed（既存 47 + 新規 1）
  - `gen-docs.mjs --check` はバッチトレイン統合時に実行予定。
- 変更ファイル: `src/formatter.rs`, `tests/formatter.rs`, `docs/architecture/03-frontend-and-types.md`, `_features/_completed/GD93-formatter-keyword-member-names-and-and-bang.md`。
