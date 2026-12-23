# GD12: モジュールと同じ名前の共用体は、ほかのファイルに `Shape.Circle` と書いてあるだけで、言語サーバーの名前の変更が `E1002` か `E1020` を理由に拒否される

| 項目 | 内容 |
| --- | --- |
| ID | GD12 |
| 分類 | 不具合（言語サーバー。モジュール名としても読める修飾子を書き換える） |
| 優先度 | P3（できるはずの名前の変更が拒否される。誤った編集は返さない。手で変えれば避けられる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | G12・C15・GB61 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（別の不具合を確かめている途中で、実行で見つけた。起票のときに再現プログラムを作り直し、もう一度実行して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（拒否していた正しい変更を返す修正で、言語の意味は変えない） |
| 影響 | `tsuzuri lsp` の `textDocument/rename`。コンパイル結果には関わらない |
| 主な影響ファイル | `src/lsp.rs`（`Session::rename`、`verify_edits`）, `tests/lsp.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Shape.tz` と `Main.tz`）:

```text
union Shape = Circle of i64 | Dot
```

```text
def main :: unit -> i32 = \() ->
    let s = Shape.Circle 3
    do! IO.puts (match s with | Shape.Circle n -> n | Shape.Dot -> 0)
    0
```

- 実際の結果: `Shape.tz` の `Shape` にカーソルを置き、名前の変更（VS Code では `F2`）で `Figure` にすると、次のエラーになります。

```text
rename would change the meaning of the program (E1002: unknown value 'Figure'); choose another name or rename manually
```

- 期待する結果と根拠: `Shape.tz` の宣言だけが編集されるはずです。変更後の `Main.tz` の `Shape.Circle` は、モジュール `Shape` の case `Circle` として読めます。手で宣言だけを `Figure` に変えると、`Main.tz` はそのままでコンパイルでき、出力も `3` のままです。`tsuzuri-docs` の CLI のページは、言語サーバーの機能に「安全なリネーム」を挙げています。
  `Shape.Circle` は特別な書き方ではありません。`Shape.Shape.Circle` と書くと、コンパイラが `E1004` で「the union 'Shape' shares its module's name, so write 'Shape.Circle'」と求めます。
- 同じ共用体のほかの形:

| `Main.tz` の使い方 | 名前の変更の結果 |
| --- | --- |
| パターンだけに `Shape.Circle n` がある | 拒否（`E1020`: `unknown union case or active pattern 'Figure.Circle'`） |
| 式だけに `Shape.Circle 3` か `Shape . Circle 3`（`.` の前後に空白）がある | 拒否（`E1002`） |
| 型の位置の `Shape`（`def show :: Shape -> i64`）だけがある | 受理。`Figure` に変わり、出力は同じ |
| 型の位置の `Shape` と、式の `Shape.Circle 3` がある | 拒否（`E1002`） |
| 共用体 `Shape` を `Ty.tz` に置き、`Ty.Circle` と書く | 受理。`Main.tz` は変わらない |
| `Shape.tz` の中だけで `Shape.Circle` と書く | 受理。`Figure.Circle` に変わる |

- 原因（行番号は HEAD `53d32133` のもの）: 検査は、`Shape.Circle` の修飾子が共用体の名前と同じ綴りなら、共用体への参照として記録します（`src/check/checker_expr.rs` の `note_case` 164〜186 行と `note_case_path` 190〜208 行の `NameTarget::Union`）。`Session::rename`（`src/lsp.rs`）は、共用体への参照をすべて新しい名前に置き換えるので、`Main.tz` は `Figure.Circle` になります。ほかのモジュールでは `Figure.Circle` と書けず（書けるのは `Shape.Circle` か `Shape.Figure.Circle`）、編集後の再解析（`verify_edits`、1355 行）が拒否します。
- 見つけ方: 名前の変更を実際の言語サーバーで実行し、編集の前後のプログラムを比べて見つけました。モデルは使っていないので、付録はありません。

## 進め方

1. `Session::rename` で、次の 3 つをすべて満たす参照を編集から外し、そのまま残します。
   - 名前を変える定義が共用体で、その名前が、宣言したモジュールの名前の最後の部分と同じである。
   - 参照が、宣言したモジュールと別のモジュールのファイルにある。
   - 参照の後ろの空白・改行・コメントを飛ばすと、次の文字が `.` である（case の修飾子。型の位置の `Shape` は `.` が続かないので、今と同じく書き換える）。直後の 1 文字だけを調べると、`Shape . Circle 3` が今と同じく拒否される。
2. 残した参照の範囲を `verify_edits` に渡し、編集前の索引から作る `expected` から除きます。編集後の索引では、その位置は共用体への参照ではないからです。隣の `Circle` が同じ case を指すことは、case の参照の比較が今と同じく確かめます。
3. 検査が記録する参照（`note_case`・`note_case_path`）は変えません。記録をやめると、`Main.tz` の `Shape` からの定義への移動と、共用体の参照の検索が使えなくなります。
4. `tests/lsp.rs` に、上の再現プログラムと表のすべての形を足します。`rename_request` で変更を送り、編集されるファイルと件数を確かめます。

## 受け入れ条件

- [ ] 再現プログラムの変更が受理され、編集は `Shape.tz` の 1 か所だけになる。編集後のプログラムの出力は `3` である。
- [ ] 表のどの形も受理される。型の位置の `Shape` と `Shape.Circle` の両方を `Main.tz` に書くと、型だけが `Figure` に変わる。
- [ ] 名前を変える前の `Main.tz` の `Shape.Circle` の `Shape` から、共用体の定義へ移動できる。参照の検索の結果も、今と同じ 4 件（宣言と `Main.tz` の 3 か所）である。
- [ ] `cargo nextest run --locked --test suite_tooling lsp::` が通る。

## 対象外

- 索引が使用を落とすために、名前の変更がプログラムの意味を変える誤り（GB61）。同じ `Session::rename` を変えるので、1 つずつマージする。
- 共用体の名前を、モジュールと違う名前から同じ名前に変えること。
