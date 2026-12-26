# GB46: 自分で宣言したアクティブパターンのケース名（`Empty` など）が、ほかのモジュールの `private` な共用体のケース名と同じだと、パターンに書けず `E1022` になる

| 項目 | 内容 |
| --- | --- |
| ID | GB46 |
| 分類 | 不具合（正しいプログラムの拒否。名前の解決の順序の誤り） |
| 優先度 | P2（`Empty` という普通のケース名が、使っていない `HashMap` の内部の名前のせいで拒否される。`Main.Empty` と修飾するか、名前を変えると避けられる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW19](../_perfs/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 関連 | A02・B04・E01 |
| 親 | [PW19](../_perfs/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルと照合するプログラムを書くときに見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（仕様に書かれた解決の順序に合わせる修正で、今受理されるプログラムの意味は変わらない） |
| 影響 | アクティブパターンのケースを修飾せずに書くパターン（`match`、ラムダの引数、`let`、`for`）。型検査の誤りなので、最適化レベルとターゲットによらない |
| 主な影響ファイル | `src/control.rs`（`Checker::pattern_case`）, `tests/control.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def (|Empty|Word|) :: ref string -> 'T = \text ->
    if text.length == 0 then Empty else Word text.length

def show :: ref string -> string = \text ->
    match text with
    | Empty -> "empty"
    | Word n -> $"{n} characters"
    | _ -> "?"

def main :: unit -> i32 = \() ->
    do! IO.puts (show (ref "hello"))
    0
```

- 実際の結果: 既定・`-O0`・`-O3`・`--backend fast` のどれでも拒否されます。

```text
$ tsuzuri run Main.tz
./Main.tz:6:7: error[E1022]: private union case 'HashMap.Empty' is only visible inside module 'HashMap'; expose a public wrapper or move the use into the same module
```

- 期待する結果と根拠: `5 characters` と出力するはずです。6 行目を `| Main.Empty ->` に変えるか、`Empty` をすべて `Blank` に変えると、そうなります。
  - `docs/language/05-control-and-expressions.md` の「アクティブパターン」: 「名前の探索優先順位は、自モジュール内、可視なインポート元ユーザーモジュールで一意に確定する名前、標準ライブラリの順序で解決されます。」
  - `docs/language/01-overview-and-declarations.md` の「共用体（union）」: 「パターン内の名前解決では、まず union の case コンストラクタとしての解決を試み、次いでアクティブパターン、最後に新しいローカル変数の束縛として解釈されます。」と「無修飾の case 名は、自モジュール内の宣言、次いでプロジェクト全体で一意に定まる public な case の順序で解決され」。`private` なケースは候補に入らないので、次のアクティブパターンに進むはずです。

- 原因（行番号は HEAD `53d32133` のもの）: `Names::case`（`src/check/names_lookup.rs` の 1815〜1853 行）は、名前に合うケースがほかのモジュールの `private` なものだけのとき（`Choice::Hidden`、1838 行）、`E1022` のエラーを返します。`Checker::pattern_case`（`src/control.rs` の 2147〜2168 行）は、2148 行の `?` でそのエラーをそのまま返します。そのため、呼び出し元の `PatternKind::Binding`（1728 行）と `PatternKind::Apply`（1754 行）は、続くアクティブパターンの検索に進みません。

- 同じ原因のほかの形（どれも、ケース名を指して `E1022` になります）:

| 形 | 隠すケース |
| --- | --- |
| 上のプログラムの `Empty` を `B1` に変える | `HashMap.B1`（`std/HashMap.tz` の 3 行目の `Empty`・`B1`・`B2`・`B4`・`B8`） |
| 部分アクティブパターン `def (\|B1\|_\|) :: ref string -> Maybe<i64>` を `\| B1 n -> n` と使う | `HashMap.B1` |
| `(\|Empty\|Word\|)` をモジュール `Words`（`Words.tz`）に置き、`Main.tz` から修飾せずに使う | `HashMap.Empty` |
| 1 つのケースだけの `def (\|B1\|) :: i64 -> i64` を、`\(B1 x) -> x` か `let (B1 y) = 4i64` と使う | `HashMap.B1` |
| `Empty` を `Hollow` に変え、`private union Kind = Hollow \| Solid of i64` を持つ `Shapes.tz` を足す | `Shapes.Hollow`（標準ライブラリに限らない） |

- 見つけ方: 値の破棄のモデルと照合するプログラムを書いたときに、このエラーになりました。モデルは名前の解決を扱わないので、付録はありません。

## 進め方

1. `src/control.rs` の `Checker::pattern_case` で、修飾のない名前（`.` も `:` も含まない）について `case_path` が `E1022` を返したときは、すぐに返さず、`self.active_recognizer(name)?` を調べます。
   - アクティブパターンが見つかれば `Ok(None)` を返します。呼び出し元の今の処理が、そのアクティブパターンを使います。
   - 見つからなければ、元の `E1022` を返します。`match n with | Empty -> 1 | _ -> 0` だけを書いたプログラムの診断は変わりません。
   - 候補が複数あって曖昧なときは、`active_recognizer` の `E1004` を返します。

   `Names::case` は式の名前の解決も使うので、変えません。修飾した名前（`HashMap.Empty`）の `E1022` も残します。`public` なケースと自分のアクティブパターンが重なったときの `E1004`（`names both the union case … and an active pattern`）も、仕様どおりなので残します。
2. `tests/control.rs` の `active_aliases_follow_module_origin_and_report_ambiguity` の隣にテストを足します。再現プログラムと上の表の 5 つの形が受理されること、アクティブパターンのない `| Empty ->` と、修飾した `| HashMap.Empty ->` が `E1022` のままであることを確かめます。

仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

## 受け入れ条件

- [x] 再現プログラムを `tsuzuri run` の既定・`-O0`・`-O3`・`--backend fast` で実行すると、`5 characters` と出力する。
- [x] 「同じ原因のほかの形」の 5 つを、`tsuzuri check` が受理する。
- [x] `| HashMap.Empty ->` と修飾したパターンは、今と同じ `E1022` になる。
- [x] `def f :: i64 -> i64 = \n -> match n with | Empty -> 1 | _ -> 0` は、今と同じ `E1022` になる。
- [x] `(|None|Word|)` を宣言して `| None ->` と書くと、今と同じ `E1004`（`qualify the case as 'Maybe.None'`）になる。
- [x] `cargo nextest run --locked --test suite_frontend control:: visibility::` が通る。

## 対象外

- 標準ライブラリの `private` なケースの名前を変えること。名前が増えるたびに同じ誤りが起きるので、解決の規則を直す。
- `public` なケース（`Maybe.None` など）と重なるアクティブパターンの扱い。

## 実装と検証（2026-12-26）

- 実装: `src/control.rs` の `Checker::pattern_case` で、修飾のない名前（`.` も `:` も含まない）に対して `Names::case_path` が `DiagnosticKind::PrivateNameAccess`（`E1022`）を返したとき、`self.active_recognizer(name)?` を確認し、`Some(_)` なら `Ok(None)`（呼び出し元でアクティブパターンとして解決）、`None` なら元の `E1022` を返すように変更した。曖昧なアクティブパターン（`E1004`）はそのまま返す。`Names::case` や修飾付きパターン・`public` ケースとの衝突（`E1004`）の扱いは変更していない。
- テスト: `tests/control.rs` の `active_aliases_follow_module_origin_and_report_ambiguity` の隣に `private_union_case_does_not_hide_active_pattern` を追加し、再現プログラム、表の 5 形（`B1`・部分 `(|B1|_|)`・別モジュール `Words`・単一ケース `(|B1|)` のラムダと `let`・ユーザーモジュール `Shapes` の `private union`）、修飾 `HashMap.Empty`（`E1022`）、アクティブパターンなしの `Empty`（`E1022`）、`public` ケース `Maybe.None` との衝突（`E1004`）、複数アクティブパターンの曖昧性（`E1004`）を確認した。
- 実行したコマンドと結果:
  - `cargo fmt --all -- --check`: 成功
  - `cargo clippy --locked --workspace --lib --bins -- -D warnings`: 成功
  - `cargo nextest run --locked --test suite_frontend control:: visibility::`: 52 passed (0 failed; `control::` 41 / `visibility::` 11)
  - `target/debug/tsuzuri run`（既定・`-O0`・`-O3`・`--backend fast`）で再現プログラムがいずれも `5 characters` を出力することを確認。
  - `target/debug/tsuzuri check` で「同じ原因のほかの形」の 5 つが受理され、`HashMap.Empty`（`E1022`）、アクティブパターンなしの `Empty`（`E1022`）、`(|None|Word|)`（`E1004` / `qualify the case as 'Maybe.None'`）が期待通り拒否されることを確認。
- チケットから外れた判断: なし（`error.kind == Some(DiagnosticKind::PrivateNameAccess.id())` で判定）。
- 更新した文書のページ: なし（仕様と `tsuzuri-docs` は修正後の動作と一致）。
- 変更したファイル: `src/control.rs`, `tests/control.rs`, `_features/_completed/GB46-private-case-hides-own-active-pattern.md`（`_features/` から移動）。
