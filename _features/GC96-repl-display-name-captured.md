# GC96: REPL で `let Display = 3` と入力すると、`:reset` するまで、どの式も `E1007` で拒否される

| 項目 | 内容 |
| --- | --- |
| ID | GC96 |
| 分類 | 不具合（正しい入力の拒否。生成したコードの名前が、利用者の名前に隠される） |
| 優先度 | P3（`Display` という名前の `let` だけで起き、`:reset` で戻る。診断は、利用者が書いていないコードの誤りを、正しい式の位置に表示する） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | G13 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（REPL が作るプログラムの名前を調べて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（文書のとおりに式の値を表示する修正） |
| 影響 | `tsuzuri repl` で、`Display` を束縛する `let`（`let (Display, b) = …` と `let rec Display = …` を含む）を受け付けた後の、すべての式。`:type` と、`Display` という名前の `def`・`const`・アクティブパターンでは起きない |
| 主な影響ファイル | `src/repl.rs`（`generate`、単体テスト）, `tests/repl.mjs`, `docs/architecture/02-build-cache-and-platform.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現する入力と、実際の結果:

```text
> let Display = 3
> 1 + 1
input:1:1: error[E1007]: field access requires a record, or '.length' on an array, list, string, or utf8string
  1 | 1 + 1
    | ^
  help: there are no methods; call the module function, as in 'Array.len xs' or 'Array.map f xs'
> :type 1 + 1
i32
```

- 期待する結果と根拠: `it: i32 = 2` と表示されるはずです。同じ 2 行を `Main.tz` に書くと、`tsuzuri run` は `2` を出力します。`tsuzuri-docs/docs/compiler/cli.md` の「`tsuzuri repl`」: 「式は 1 回だけ評価して `it: 型 = 値` を表示します」
- 原因（行番号は HEAD `53d32133` のもの）: `src/repl.rs` の `generate` は、セッションの文、`let it = (式)`、`Display.display (ref it)` をこの順に並べます（991 行）。最後の行はセッションの `let` と同じスコープにあるので、`Display` は型クラスではなく、利用者の `3` を指します。生成した行の誤りを利用者に見せずに型だけを表示する処理（1286〜1292 行）は、`E1005` だけを対象にします。
- 見つけ方: 生成したコードが使う名前を調べて見つけました。利用者が隠せるのは `Display` だけです（`it` はすぐ前で束縛されます）。モデルは関わらないので、付録はありません。

## 進め方

1. `generate` の `Tail::Show` で、セッションか入力の文のテキストに `Display` があるときだけ、宣言の列の最後に次の `def` を足し、最後の行を `show_it (ref it)` に変えます。`def` の本体からは、トップレベルの `let` が見えません。

```text
def show_it :: Display<'a> => ref 'a -> string = \value -> Display.display value
```

   - 生成したプログラムのほかの部分に `show_it` があれば、現れなくなるまで名前に `_` を足します。
   - 足した `def` は `Origin::Wrapper`、最後の行は今と同じ `Origin::Display` にします。`Display` のインスタンスがない型（関数、`IO<unit>` など）の `E1005` は、今と同じく最後の行に付くので、型だけの表示も変わりません。この形のプログラムを `Main.tz` に書いて、整数、文字列、配列、タプル、参照、利用者のインスタンスの表示と、関数、レコード、`IO<unit>` の `E1005` の位置を確かめました。
   - `Display` のないセッションでは、生成するプログラムは 1 バイトも変わりません。
2. `let Display` を入力のときに拒否する直し方は選びません。`tsuzuri run` が受理するファイルを、`:load` が拒否することになるためです。
3. `src/repl.rs` の単体テストに、生成したテキストと名前の衝突を足し、`tests/repl.mjs` に、再現する入力と関数の値の表示を足します。`docs/architecture/02-build-cache-and-platform.md` の「REPL」に、この場合の末尾を書き、`node scripts/gen-docs.mjs` を実行します。

## 受け入れ条件

- [ ] `let Display = 3` の後の `1 + 1` が `it: i32 = 2`、`Display` が `it: i32 = 3`、`"x"` が `it: string = x` になる。`let (Display, b) = (1, 2)` と `let rec Display = \n -> if n == 0 then 0 else Display (n - 1)` の後の `1 + 1` も同じ。
- [ ] `let Display = 3` の後の `\(x: i64) -> x + 1` が、今の `Display` のないセッションと同じく `it: i64 -> i64` になる。
- [ ] `let Display = 3` と `let show_it = 4` の後の `show_it` が `it: i32 = 4` になる。
- [ ] `cargo test --locked --lib repl::` と `node tests/repl.mjs target/debug/tsuzuri` が通る（`generates_declarations_before_bindings` の期待値は変えない）。

## 対象外

- `tsuzuri run` での `let Display` の扱い。
