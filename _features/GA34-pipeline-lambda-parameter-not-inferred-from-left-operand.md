# GA34: パイプラインの右辺の関数に渡すラムダ式で、仮引数の型が左辺から決まらず、`deref` が `E1005` になる（`Iter.slice (ref xs) |> Iter.fold (\acc v -> acc + deref v) 0`。直接の呼び出しの形は通る）

| 項目 | 内容 |
| --- | --- |
| ID | GA34 |
| 分類 | 不具合（型推論の順序。パイプラインの形と直接の呼び出しの形で結果が違う） |
| 優先度 | P2（パイプラインは関数型の書き方の中心の形である。標準ライブラリの引数の順序の規約は、`x \|> M.f a` と `M.f a x` が同じに使えることを前提にしている。ラムダ式の仮引数に型を書くか、直接の呼び出しの形にすれば通る） |
| 規模 | S〜M（原因の特定を含む） |
| 依存 | [PW04](../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md), ([GA31](GA31-inline-partial-application-as-read-callback-fails-with-e1003.md)) |
| 後続 | [GA33](GA33-iter-zip-as-direct-argument-fails-with-e1005.md), [PW08](../_perfs/PW08-wave8-defects-found-by-the-functional-style-audit.md) |
| 関連 | [A58](_completed/A58-pipe-topic-borrows-immutable-place.md)・[A59](_completed/A59-pipe-topic-borrows-immutable-place.md)（パイプラインの左辺の扱い）, [PR55](../_perfs/_completed/PR55-generic-pipeline-callback-specialization-and-uncurried-apply.md)（パイプラインの呼び出しの下降）, [GA27](GA27-iter-filter-over-reference-items-fails-with-e1014-inside-std.md)・[PX08](../_perfs/PX08-paired-style-benchmarks-and-special-case-ledger-test.md)（調査と計測の中で見つけた） |
| 親 | [PW08](../_perfs/PW08-wave8-defects-found-by-the-functional-style-audit.md)（Wave 8。トレイン 1 のレーン A） |
| 状態 | todo |
| 起票 | 2026-12-17（性能の Wave 7 の起票の調査で見つけた既存の問題。HEAD `83f62df9`、`tsuzuri 2026.12.14+stable.1`。独立レビューは未実施） |
| 承認 | 不要（受理するべきプログラムを受理する。推論の規則を文書と違う形に変える必要が分かった場合は、手順 1 で止めて判断を仰ぐ） |
| 影響 | パイプラインの左辺の型から決まる型変数を仮引数に持つラムダ式の本体で、型が決まっていないと検査できない演算（`deref`）を使う形。反復子の要素が参照のとき（`Iter.slice`）に当たる |
| 主な影響ファイル | `src/check/checker_expr.rs`, `tests/frontend.rs`, `tests/iteration_protocol.rs`, `docs/language/05-control-and-expressions.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現（2026-12-17、macOS Arm64、`target/release/tsuzuri check <dir> --no-kg`）:

```text
let xs = [1, 2, 3, 4]
Iter.slice (ref xs) |> Iter.fold (\acc v -> acc + deref v) 0
// 2:57: error[E1005]: 'deref' requires a reference
```

- 範囲（同じ日に確かめた結果）:

| 形 | 結果 |
| --- | --- |
| `Iter.slice (ref xs) \|> Iter.fold (\acc v -> acc + deref v) 0` | `E1005` |
| 左辺を `let it = Iter.slice (ref xs)` と束縛してから `it \|> Iter.fold …` | `E1005` |
| `Iter.slice (ref xs) \|> Iter.each (\v -> Debug.print (deref v))`、`\|> Iter.any …`、`\|> Iter.map (\v -> deref v * 2)` | `E1005` |
| 直接の呼び出し `Iter.fold (\acc v -> acc + deref v) 0 (Iter.slice (ref xs))` | 通る |
| ラムダ式の仮引数に型を書く `\acc (v: ref i64) -> acc + deref v` | 通る |
| `Iter.range 0 4 \|> Iter.filter (\v -> deref v > 1)`（仮引数の型が署名で `ref 'a` と決まっている） | 通る |
| `ps \|> Array.foldr (\acc p -> acc + p.x) 0`（フィールドの参照） | 通る |

- 直接の呼び出しの形では、コールバックの実引数の検査が、ほかの実引数の後に回される（[GA29](GA29-let-bound-lambda-as-callback-fails-with-e1003.md) の調査。`src/check/checker_expr.rs:1434-1443`・`1488-1510`）。パイプラインの形では、左辺を先に検査するのに、右辺のラムダ式の仮引数の型に左辺の型が届いていない。原因の箇所は特定していない。

## 進め方

1. 原因を特定する。パイプラインの検査で、左辺の型が右辺の関数の主語の仮引数と単一化される時点と、右辺のコールバックの実引数が検査される時点を確かめる。
2. 右辺の関数の主語の仮引数を左辺の型と単一化してから、右辺のコールバックの実引数を検査する。評価の順序（左辺が先）は変えない。確認: `cargo nextest run --locked --test suite_frontend frontend::` と `cargo nextest run --locked --test suite_stdlib iteration_protocol::` が通る。
3. 「現状」の表の各行をテストに足す。期待値は、直接の呼び出しの形の結果（合計 10）にする。
4. 言語仕様のパイプラインの節（`docs/language/05-control-and-expressions.md`）に、型推論の順序の記述があれば、直した後の動作に合わせる。

## 受け入れ条件

- [ ] 「現状」の表で `E1005` の形が受理され、直接の呼び出しの形と同じ結果を返す。
- [ ] 表で「通る」の形と、A58・A59 のテストが変わらず通る。
- [ ] パイプラインの評価の順序（左辺、右辺の順）を確かめる既存のテストが変わらず通る。

## 対象外

- `Iter.filter` を参照の要素の反復子に重ねたときの `E1014`（[GA27](GA27-iter-filter-over-reference-items-fails-with-e1014-inside-std.md)）。
