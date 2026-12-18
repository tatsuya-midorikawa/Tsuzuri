# GA32: 引数を 2 つ取るラムダ式の本体で `Debug.print` に式を渡すと、`let` の行で `E1015`（infinite inferred type）になる

| 項目 | 内容 |
| --- | --- |
| ID | GA32 |
| 分類 | 不具合（型検査。原因と関係の薄い文言のエラーになる） |
| 優先度 | P3（`let show: i64 -> i64 -> unit = …` と型を書けば通る。起きる形が狭い） |
| 規模 | S（原因の特定を含む） |
| 依存 | [PW04](../../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md), ([GA33](GA33-iter-zip-as-direct-argument-fails-with-e1005.md)) |
| 後続 | [PW08](../../_perfs/_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md) |
| 関連 | [GA29](GA29-let-bound-lambda-as-callback-fails-with-e1003.md)（調査の中で見つけた）, [G99](G99-generic-call-result-as-ref-argument-fails-with-e1003.md)（`Debug.print` の借用の仮引数への期待型） |
| 親 | [PW08](../../_perfs/_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md)（Wave 8。トレイン 1 のレーン A） |
| 状態 | done |
| 起票 | 2026-12-17（性能の Wave 7 の起票の調査で見つけた既存の問題。HEAD `83f62df9`、`tsuzuri 2026.12.14+stable.1`。独立レビューは未実施） |
| 承認 | 不要（受理するべきプログラムを受理する。仕様どおりの動作だった場合は、手順 1 で記録して閉じる） |
| 影響 | 型注釈のない 2 引数のラムダ式の本体で、未確定の型の式を `Debug.print` へ渡す形 |
| 主な影響ファイル | `src/check/checker_expr.rs`, `tests/frontend.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現（2026-12-17、macOS Arm64、`target/release/tsuzuri check <dir> --no-kg`）:

```text
let show = \a b -> Debug.print (a + b)
show 1 2
// 1:32: error[E1015]: infinite inferred type
```

- 範囲（同じ日に確かめた結果）:

| 形 | 結果 |
| --- | --- |
| `let show = \a b -> Debug.print (a + b)` | `E1015`（`let` の行） |
| `let show = \a b -> Debug.print a` の後に `show 1 2` | `E1013`（`borrow requires a local place`。呼び出しの行） |
| `let show = \a -> Debug.print a` の後に `show 1` | 通る |
| `let show: i64 -> i64 -> unit = \a b -> Debug.print (a + b)` | 通る |
| `let add = \a b -> a + b`、`let f = \a b -> String.len (a + b)` | 通る |
| 利用者の `def g :: ref i64 -> i64` に対する `let f = \a b -> g (a + b)` | 通る |

- 見込みの原因（[GA29](GA29-let-bound-lambda-as-callback-fails-with-e1003.md) の調査による。確かめていない）: `coerce_argument`（`src/check/checker_expr.rs:6386` から）が、型変数のままの値の型を、`Debug.print` の仮引数の `ref 'a` と単一化する。

## 進め方

1. 原因を特定する。2 行目の形の `E1013` が同じ原因かも確かめる。仕様どおりの拒否だった場合は、理由と、利用者に見せる文言の改善案をこのチケットに記録する。
2. 型が未確定の値の式を借用の仮引数へ渡すとき、型変数を参照の型に決めない。G99 の修正（値の式の実引数への、外側の借用のヒントの早い単一化をやめる）と同じ扱いにする。確認: `cargo nextest run --locked --test suite_frontend frontend::` が通る。
3. 「現状」の表の各行をテストに足す（`tests/frontend.rs`）。

## 受け入れ条件

- [ ] 「現状」の表の 1 行目と 2 行目の形が受理され、`show 1 2` が `3`（2 行目は `1`）を出力する。
- [x] G99 のテスト（`g99_generic_call_result_as_borrowed_argument_borrows_temporary`）が変わらず通る。

## 対象外

- `Debug.print` 以外の組み込み関数で同じ形が起きるかの網羅。手順 1 で、原因の経路から対象を決める。

## 実装と検証（2026-12-18）

### 原因（手順 1）

- 1 行目の `E1015` の原因は、見込みのとおりでした。`Debug.print` の仮引数は `ref 'a`（`Display<'a>`）です。`a + b` のような値の式は、`temporary_argument` が参照先の `'a` を期待型として検査するので、演算子が結果の型を `'a` と単一化します。その後の `coerce_argument` は、型が型変数のままの値を仮引数の型 `ref 'a` 全体と単一化していました。これは `'a` と `ref 'a` の単一化なので、出現検査が `E1015` を報告します。一時的なデバッグ出力で、値の型 `Infer(3)` と期待型 `Reference(Infer(3), false)` を確かめました。
- 同じ経路で失敗する形は、ほかにもありました。
  - 引数が 1 つのラムダ: `\a -> Debug.print (a + a)`・`\a -> Debug.print (-a)` も `E1015` でした（`\a -> Debug.print (a + 1)` は、値の型が数値リテラルの型になって別の経路で貸されるので、通っていた）。
  - `Debug.print` 以外の総称関数: 利用者の `def twice :: Add<'a> => ref 'a -> 'a` に対する `\a b -> twice (a + b)` も `E1015` でした。`ref 'a` の仮引数を持つ総称関数すべてが対象です。
  - 参照先と同じ型変数の型を持つ場所: `def pair :: Display<'a> => own 'a -> ref 'a -> unit` に対する `\a b -> pair (a + b) a` の 2 つ目の `a` と、`def set_to :: own 'a -> ref mut 'a -> unit` に対する `\mut a b -> { set_to (a + b) a; a }` の 2 つ目の `a` も `E1015` でした。
- 2 行目の `E1013` は別の原因で、文書化された規則どおりの拒否です。
  - `Debug.print a` の `a` は場所なので、`coerce_argument` は `a` の型変数を `ref 'a` と単一化し、`show` の型は `ref 'a -> 'b -> unit` になります。1 引数の `\a -> Debug.print a` が `ref 'a -> unit` になるのと同じ通常の単一化です。この型のため、`let s = "hi"` の後の `show s 1` と `show s 2` は `s` を move せずに通ります。
  - `show 1 2` は、一時値 `1` をこの `ref 'a` の仮引数へ貸す呼び出しです。`Checker::temporary_borrows`（`src/constants.rs`）は、呼ばれるものが関数値（局所変数・フィールド・関数型の引数）のとき、引数が 1 個の呼び出しだけを「すべての引数を一度に適用する呼び出し」と数えます（`docs/architecture/03-frontend-and-types.md` の「ほかの呼ばれるものと同じ規則（引数 1 個だけ）」）。関数値は引数を段階に分けて受け取る実装のことがあり、一時値を `BorrowOperand` にすると、後の引数が最初の段階より前に評価されるためです。借用は `Borrow` のまま残り、所有権検査が `E1013`（`borrow_of_temporary`）を報告します。
  - 型を書いた `let show: ref i64 -> i64 -> unit = \a b -> Debug.print a`、`\(a: ref i64) (b: i64) -> Debug.print a`、`let f = \a b -> String.len a + b` の後の `f "xyz" 2` も、同じ理由で `E1013` です。`let one = 1` の後の `show one 2` と、`\(a: i64) b -> Debug.print a` の `show 1 2` は通り、`1` を出力します。
- 2 行目を受理する方法として次の 2 つを検討し、このチケットでは見送りました。
  - 仮引数 `a` を値の型に決める（手順 2 の扱いを場所にも広げる）: 上の `show s 1` が `s` を move するようになり、通っていたプログラムが `E1012` になります。GA29 が D2 を見送ったのと同じ種類の問題です。
  - 不変の `let` でラムダを束縛した局所変数の呼び出しを、引数の数がラムダの引数の数と同じなら、`def` と同じく一度に適用する呼び出しと数える: 2 個以上の一時値を貸す呼び出しは、これまで名前付き関数・メソッド・組み込み関数を呼ぶものだけでした。関数値の呼び出しでも、所有権検査の一時値の解放順序の規則（A31。`tests/parameter_conventions.rs` の `PairOk` の検査）が健全かを、独立したレビューで確かめる必要があります。規模がこのチケットを超えるので、別チケットとして起票することを提案します。
- 利用者に見せる文言の改善案: 型検査が、この規則（引数が 2 個以上の関数値の呼び出し）だけを理由に `BorrowOperand` にしなかった借用の位置を記録し（`compound_assigns.chained_window_helps` と同じ形）、所有権検査の `borrow_of_temporary` がその位置の `E1013` に次の help を付けます。
  `a function value called with more than one argument does not borrow a temporary, because it may take its arguments in stages; bind the value with 'let' first, or give the parameter a value type`

### 変更

- `src/check/checker_expr.rs` の `Checker::coerce_argument`: 型変数のままの値の型が、仮引数の参照型の参照先の型と同じとき（`referent`）は、参照型と単一化せずに、数値リテラルの型の値と同じ経路で借用します。`ref mut 'a` のときは、その後の `require_mutable_reference` が可変の場所を求めます（`mut` のない `\a b -> { set_to (a + b) a; a }` は、`E1015` ではなく `E1014` になる）。変わるのは、単一化すると出現検査で必ず `E1015` になる場合だけなので、これまで受理していたプログラムの型付けと生成コードは変わりません。
- `docs/language/03-types-and-memory.md`: 一時値の段落に、型がまだ決まっていない演算の結果は `ref 'a` の仮引数へ `'a` の値として貸されることを足しました。また、関数値の呼び出しで一時値を貸せるのは引数が 1 個の呼び出しだけという規則（これまで `docs/architecture` にだけ書いてあった）と、`show 1 2` の例と回避方法を足しました。

### テスト

- `tests/parameter_conventions.rs` の `open_value_expressions_are_lent_to_reference_parameters`（1 件）:
  - 修正前に `E1015` だった 6 つの形（`\a b -> Debug.print (a + b)`、`\a -> Debug.print (a + a)`、`\a -> Debug.print (-a)`、`\a b -> pair (a + b) a`、`\a b -> twice (a + b)`、`\mut a b -> { set_to (a + b) a; a }`）と、「現状」の表の通る形（3〜6 行目）を 1 つのスクリプトにまとめます。6 つの形が 2026・2027・2028 で、スクリプト全体が 2027・2028 で受理されること（2026 は数値リテラルを参照の仮引数へ貸さないので、3 行目の `show 1` が通らない。この版の既存の規則で、リテラルは `coerce_argument` へ届く前に `E1003` になる）、IR が決定的なこと、`tsuzuri run --no-cache -O0` の標準エラー出力が `3`・`42`・`-5`・`9`・`8`・`1`・`7`、標準出力が `84` になることを確かめます。期待値は式から手で計算した値です（`1 + 2`、`21 + 21`、`-5`、`8 + 1` と `8`、`1`、`3 + 4`、`3 + 3 + 30 + (6 + (41 + 1))`）。
  - 2 行目の形が 2027・2028 で `E1013`（`borrow_of_temporary`。`show 1 2` の `1` の位置）になることと、`let one = 1` の後の `show one 2`、`\(a: i64) b -> Debug.print a` の `show 1 2` が受理されることを確かめます。
  - 修正前のコンパイラ（`a11e3c78` から作ったもの）では、このスクリプトの 6 つの形の行がすべて `E1015` になり、通る形の行にはエラーがないことを確かめました。

### 実行したコマンドと結果

- `cargo fmt --all -- --check`: 通過
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 通過
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership parameter_conventions::`: 64 件通過（既存の 63 件と、足した 1 件）
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_frontend frontend::`: 11 件通過（G99 の `g99_generic_call_result_as_borrowed_argument_borrows_temporary` を含む）
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_types`: 599 件通過（`coerce_argument` は型検査の中心にあるので、追加で実行した）
- 手元: 上のスクリプトを native の `-O0`・`-O3` で実行し、同じ出力になることを確かめました。

### チケットからの逸脱

- テストは `tests/frontend.rs` ではなく `tests/parameter_conventions.rs` に足しました。並行する GA33・GA34 が `tests/frontend.rs` の末尾へテストを足すためです（トレインの指示）。
- 受け入れ条件の 1 つ目は、1 行目の形だけを満たします。2 行目の形は手順 1 の「仕様どおりの拒否」として、理由と文言の改善案を上に記録し、チェックを付けていません。
- 「主な影響ファイル」にない `docs/language/03-types-and-memory.md` を更新しました。

### 確かめていないこと

- WebAssembly での実行（`tsuzuri run` は native だけを実行します。変更は型検査だけで、一時値の借用の生成コードは既存の経路です）。
- T2（ワークスペース全体のテスト）。トレインの統合後に実行します。
- Tsuzuri-Reference の更新。このレーンでは編集せず、統合のときに `docs/ownership/lifetimes.md` の「一時値の寿命規則と `E1013`」へ関数値の規則を足します。

### CI（PR #342）で直したこと

- Windows（win32-x64）で `open_value_expressions_are_lent_to_reference_parameters` が失敗した。`tsuzuri run` の標準エラーに、MSVC のリンカーが import library を報告する行（`Creating library … artifact.lib and object … artifact.exp`）が入り、`Debug.print` の出力との完全一致が崩れたためである。テストはこの行を除いて比べるようにした。`tsuzuri run` がこの行を出す件は [GA54](../GA54-windows-run-prints-linker-import-library-line.md) にした。
