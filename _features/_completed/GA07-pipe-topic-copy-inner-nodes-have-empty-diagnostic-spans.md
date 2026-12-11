# GA07: `$` の複製の内側の節の長さ 0 の Span で、診断の範囲が空になり、`value borrowed here` の注記が落ちる

| 項目 | 内容 |
| --- | --- |
| ID | GA07 |
| 優先度 | P3（診断のコード、文言、行と列は正しい。`check --json` と言語サーバーが返す範囲が空（開始 = 終了）になり、`Rc`・`Arc` の場所では `E1014` の注記が 1 つ出ない） |
| 規模 | S（`src/check/checker_expr.rs` の `rewrite_pipe_topic_tree` と、`src/semantic.rs` の索引の規則。10〜30 行の見込み） |
| 依存 | – |
| 後続 | – |
| 関連 | [A58](A58-pipe-topic-borrows-immutable-place.md)（決定 D4）, [GA06](GA06-pipe-topic-go-to-definition-returns-nothing-for-chain-places.md)（同じ長さ 0 の Span に由来する、定義への移動） |
| 状態 | done |
| 起票 | 2026-12-11（バッチトレイン 13 の後の、統合後の `main` の検証レビューで発見。レビューと反証の検証の 2 回の独立した実行で再現した。A58 の変更に起因し、トレインのチケットの範囲外なので、分離して起票） |
| 承認 | 不要（診断の範囲と注記を、`lhs` を直接書いた場合と同じにする） |
| 主な影響ファイル | `src/check/checker_expr.rs`, `src/semantic.rs`, `src/ownership/checker_body.rs`, `tests/arena.rs`, `tests/lsp.rs` |

## 現状

- 再現（2026-12-11、win32-x64。`main` の `9a4e40dc` と、その直前の `7e2fa907`。`tsuzuri check Main.tz --json`）。共通の定義:

```text
record Bag { label: string, count: i64 }
record Holder {r} { inner: ref {r} Bag, name: string }
def pad :: string -> i64 -> i64 = \s k -> s.length + k
def first :: ref string -> ref string = \text -> text
def consume_holder {r} :: own Holder {r} -> i64 = \h -> h.name.length
def consume_rc :: own Rc<Bag> -> i64 = \b -> b.count
```

- プログラム A（`7e2fa907` でも場所の段）:

```text
def f :: i64 =
    let bag = Bag { label: "ab", count: 1 }
    let h = Holder { inner: ref bag, name: "n" + "m" }
    let k = consume_holder h
    k + (h.inner.label |> pad $ 1)
```

  - `9a4e40dc`: `E1012`（`'h'`）と `E1013` の範囲が空である（`"start":490,"end":490`、列も開始 = 終了）。言語サーバーも空の範囲で公開する。`7e2fa907`: どちらも `$` の 1 文字（`490`〜`491`）。
- プログラム B（`Rc` 越しの場所。A58 で新しく場所の段になった）: `let rc = Rc.new (Bag { … })`、`let n = consume_rc rc`、`n + (rc.label |> pad $ 1)` の `E1012`（`'rc'`）の範囲が、`$` の位置で空である。`pad rc.label 1` と書いた場合は、`rc` の 2 文字を指す。`shelf.rc.label |> pad $ 1`、`rc.label |> { let k = consume_rc rc; k + pad $ 1 }`、`Arc` でも同じである。
- プログラム C（`Rc` 越しの場所）: `let r = rc.label |> first $`、`let n = consume_rc rc`、`r.length + n` の `E1014` に、注記 `value borrowed here` が無い。`first rc.label` と書いた場合と、フィールドの場所の段 `bag.label |> first $` には、注記がある。
- 影響しない形: 単独の局所と、参照外しを通らないフィールドの場所（`s`、`bag.label`、`rc` そのもの）。テキストの診断の行・列とキャレットは、どの形でも `$` を指す。
- 契約: A58 の仕様 1（場所の段の `E1012`・`E1013`・`E1014` の位置は、該当する `$`）と、決定 D4 の理由 2（所有権の診断は各 `$` を正確に指す）。
- 原因の見立て（レビューの読解による）: `rewrite_pipe_topic_tree` が、`$` の複製の最も外側の節だけに `$` の Span を与え、内側の節を長さ 0 にする。所有権の検査が内側の節（共有参照の参照外しのオペランド、`Rc.get`・`Arc.get` の暗黙の借用）で報告すると、その長さ 0 の Span が診断の範囲になる。`E1014` の注記は、`src/ownership/checker_body.rs` の `conflict` が、空の Span の借用を「位置なし」として扱うので落ちる。A59 は、同じ節に `$` の Span を与えていた（`place_at`）。

## 進め方

1. 上の A・B・C を検査として書く（`tests/arena.rs` で範囲と注記、`tests/lsp.rs` で公開される範囲）。
2. `rewrite_pipe_topic_tree` で、所有権の検査が値として読む節と、借用を作る節（`Dereference` のオペランドの連鎖、`Rc.get`・`Arc.get` の `Call` と `Borrow`）に、`$` の Span を与える。
3. 意味索引は、それらの節を、Span の長さ以外の方法でホバーから外す（GA02 のホバーの結果を保つ。`a58_pipe_topic_hover_definition_and_rename`）。[GA06](GA06-pipe-topic-go-to-definition-returns-nothing-for-chain-places.md) と同じ箇所なので、一緒に直す方がよい。

## 受け入れ条件

- [x] A・B の診断の範囲が、`$` の 1 文字である（`check --json` と言語サーバー）。
- [x] C の `E1014` に、`$` を指す注記 `value borrowed here` がある。
- [x] GA02 のホバーの結果が変わらない（`cargo nextest run --locked --test suite_tooling`）。

## 対象外

- 束縛の段の診断（`'$'` を名前に出し、左辺を指す。今のまま）。

## 実装・検証記録（2026-12-11）

- **実装（`src/check.rs`, `src/check_std_template.rs`, `src/polymorph.rs`, `src/check/checker_expr.rs`, `src/semantic.rs`）**:
  - `rewrite_pipe_topic_tree`（`instantiate_pipe_topic`）が `$` の複製内のすべてのノード（`Dereference` オペランド連鎖・`Rc.get` / `Arc.get` の `Call` と `Borrow` を含む）に `$` の 1 文字の `Span`（`dollar_span`）を付与するように変更した。これにより所有権チェッカの `E1012`・`E1013` の診断範囲が `$` の 1 文字になり、`conflict` の `created.span.end > created.span.start` を満たして `Rc` / `Arc` の `E1014` に `$` を指す `value borrowed here` 注記が出力される。
  - セマンティックインデックス側では、長さ 0 の `Span` に依存せず `NameTarget::PipeTopic { ty, root, single_local }` を追加し、明示記述された場所段の `$`（`name.span != place.span`）ごとに型・根変数・単独局所フラグを記録（推論解決は `src/polymorph.rs`、標準テンプレートのリマップは `src/check_std_template.rs` で実施）。`src/semantic.rs` の `index_function` は記録された `$` の `Span` 上の内側ノードを走査から除外し、`NameTarget::PipeTopic` から単一のホバー／定義ジャンプ項目とドット補完レシーバを生成する（不要となった `pipe_topic_root` を削除）。
- **検証**:
  - `tests/arena.rs` に `ga07_pipe_topic_copy_diagnostic_spans_and_borrowed_note`（A・B（`Rc`・`Shelf.rc`・ブロック内ムーブ・`Arc`）・C（`Rc`・`Arc`））を追加し、`tsuzuri check --json` でも A・B の 1 文字 `$` 範囲および C の `borrowed_here` 注記を確認した。
  - `tests/lsp.rs` に `ga07_pipe_topic_copy_lsp_diagnostic_ranges_and_hover`（A・B・C の `publishDiagnostics` 範囲／`relatedInformation`、および `r |> ...`・`(deref r) |> ...`・`r_mut |> ...` のホバー）を追加した。
  - `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings`、`cargo nextest run --locked --test suite_ownership --test suite_tooling`（1001 件、GA02・GA06・GA08 テスト含む）全件通過を確認した。

