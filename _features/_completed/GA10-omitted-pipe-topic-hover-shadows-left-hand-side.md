# GA10: `$` を省略した `|?>` の左辺のホバーが、左辺の型ではなく、ペイロードの型を表示する

| 項目 | 内容 |
| --- | --- |
| ID | GA10 |
| 優先度 | P3（エディタのホバーの型の表示だけが違う。型検査、定義への移動、補完の結果は正しい） |
| 規模 | S（省略した `$` を、意味索引が書いた式と区別できるようにする。`src/parser.rs` か `src/check/checker_expr.rs` の印と、`src/semantic.rs` の 1 か所の見込み） |
| 依存 | – |
| 後続 | – |
| 関連 | [GA08](GA08-hover-shows-auto-dereferenced-type-instead-of-written-expression.md)（現状 (3)。GA08 の修正で直らなかったので分離した）, [GA07](GA07-pipe-topic-copy-inner-nodes-have-empty-diagnostic-spans.md)（`$` の複製の節を、Span の長さ以外の方法で索引から外す方式。同じ印を使える可能性がある）, [A57](A57-optional-pipe-and-pipe-topic.md) |
| 状態 | done |
| 起票 | 2026-12-11（バッチトレイン 15 の GA08 の手順 3 で、(3) の原因を調べた際に、左辺が単独の局所でない `|?>` 一般に及ぶことを確かめた。GA08 の修正（同じ Span の暗黙の参照外しの優先度）とは別の原因なので、分離して起票） |
| 承認 | 不要（ホバーは、その位置に書いた式の型を表示する） |
| 主な影響ファイル | `src/parser.rs`（`pipe_stage`）, `src/check/checker_expr.rs`, `src/semantic.rs`, `tests/lsp.rs` |

## 現状

- 再現（2026-12-11、win32-x64。バッチトレイン 15 の `train15/lane-1` の GA08 の修正の後。言語サーバー `tsuzuri lsp` へ `textDocument/hover` を送った）:

```text
record Bag { label: string, count: i64 }
record Holder {r} { slot: ref {r} Maybe<Bag>, n: i64 }
record Plain { opt: Maybe<Bag>, n: i64 }
def count_of :: Bag -> i64 = \b -> b.count
def len :: string -> i64 = \s -> s.length
def run :: i64 =
    let m = Maybe.Some (Bag { label: "opt", count: 4 })
    let h = Holder { slot: ref m, n: 1 }
    let p = Plain { opt: Maybe.Some (Bag { label: "plain", count: 7 }), n: 2 }
    let nested = Maybe.Some (Maybe.Some "deep")
    let a = Maybe.default_value 0 (h.slot |?> count_of)
    let b = Maybe.default_value 0 (p.opt |?> count_of)
    let c = Maybe.default_value 0 (m |?> count_of)
    let d = Maybe.default_value 0 (nested |?> ($ |?> len))
    a + b + c + d + h.n + p.n
```

| 位置 | ホバー | 書いた式の型 |
| --- | --- | --- |
| `h.slot \|?> count_of` の `slot` | `ref Main.Bag` | `ref Maybe<Main.Bag>` |
| `p.opt \|?> count_of` の `opt` | `ref Main.Bag` | `Maybe<Main.Bag>` |
| `m \|?> count_of` の `m` | `m: Maybe<Main.Bag>`（正しい） | `Maybe<Main.Bag>` |
| `nested \|?> ($ \|?> len)` の 1 つ目の `$` | `string` | `Maybe<string>` |

- `$` を書いた形（`h.slot |?> count_of $`、`nested |?> ($ |?> $.length)`）は、書いた式の型を表示する。
- 原因（読解による）: `src/parser.rs` の `pipe_stage` は、右辺が `$` を含まない `|?>` の本体を `$ |> right` にし、その `$` の名前に左辺の Span を与える。束縛の段では、その `$` は段の局所（優先度 0 の項目）になり、左辺の式（優先度 1）より先に選ばれる。場所の段（左辺が `$` のとき）では、省略した `$` の複製の最も外側の節が左辺と同じ Span・同じ優先度を持ち、索引の走査の順で先に入る。左辺が単独の局所のときは、局所の項目どうしで、左辺の局所が先に選ばれる。

## 進め方

1. `tests/lsp.rs` に、上の 4 つの位置のホバーを検査として書き、今の結果を記録する。
2. 省略した `$` を、意味索引が書いた式と区別できるようにする。候補: (a) 束縛の段では、段の局所の使用の Span が段の局所の宣言の Span（左辺）と一致するときを省略した `$` とみなし、ホバーの項目を作らない（参照の記録は残す）。(b) 構文解析か検査で、省略した `$` に印を付ける（[GA07](GA07-pipe-topic-copy-inner-nodes-have-empty-diagnostic-spans.md) の `$` の複製の印と共通にできるか確かめる）。診断の Span（左辺を指す）は変えない。
3. `$` を書いた形と、単独の局所の左辺のホバーが変わらないことを確かめる。

## 受け入れ条件

- [x] 上の表の 4 つの位置のホバーが、書いた式の型を表示する。
- [x] `$` を書いた形のホバー、定義への移動、参照の検索、名前の変更の結果と、診断の範囲が変わらない（`cargo nextest run --locked --test suite_tooling`）。

## 対象外

- `|>` の段（`$` を省略した `|>` は `$` を作らない）。

## 実装・検証記録（2026-12-11）

- **実装（`src/semantic.rs`、および先行コミットの GA07 `NameTarget::PipeTopic`）**:
  - 場所段の省略 `$`（`nested |?> ($ |?> len)` の内側の `$`）は、GA07 で導入した `NameTarget::PipeTopic` を明示記述 `$`（`name.span != place.span`）に限定したことで、最初の `$` の `NameTarget::PipeTopic`（`Maybe<string>`）のみが索引化される。加えて `src/semantic.rs` の `index_function` で、同じ `Span` を持つ合成 `UnionPayload` 項目（`value.span == expression.span`）もスキップするようにした。
  - 束縛段の省略 `$`（`h.slot |?> count_of`・`p.opt |?> count_of`・`nested_copy |?> ($ |?> inc)` 等）は、`src/semantic.rs` の `index_function` で `TypedExprKind::Local(id)` が生成局所 `$`（`local.provenance == Provenance::Generated && local.name == crate::parser::PIPE_TOPIC`）かつ使用位置が宣言位置（左辺）と一致する場合（`expression.span == local.span`）にホバー項目を作らないようにした。診断の `Span` や明示記述された `$` のホバー・定義ジャンプ・リネームには影響しない。
- **検証**:
  - `tests/lsp.rs` に `ga10_omitted_pipe_topic_hover_shows_left_hand_side_type` を追加し、表の 4 位置（`slot` → `ref Maybe<Main.Bag>`、`opt` → `Maybe<Main.Bag>`、`m` → `m: Maybe<Main.Bag>`、1 つ目の `$` → `Maybe<string>`）、`Maybe<Maybe<i64>>` および `ref Maybe<Maybe<string>>` の入れ子省略 `$`、明示 `$`（`h.slot |?> count_of $`・`nested |?> ($ |?> $.length)`）のホバー・定義ジャンプ、`m` のリネーム、`h.slot |?> take_bag` の `E1012` 診断範囲（`h.slot`）を検証した。
  - `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo nextest run --locked --test suite_tooling --test suite_ownership`（1003 件）全件通過を確認した。

