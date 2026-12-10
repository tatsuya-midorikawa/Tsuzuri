# G88: レコードのフィールドが持つ排他参照の再借用が生きている間に、レコード全体を排他借用できる

| 項目 | 内容 |
| --- | --- |
| ID | G88 |
| 優先度 | P1（所有権検査が、同じ配列への排他の経路 2 本の同時の生存を受理する。「排他参照は 1 本だけ」という健全性の前提が崩れ、最適化が別名なしを仮定する箇所で、誤った結果になりうる） |
| 規模 | M（所有権検査の、参照の出どころの追跡に、レコードのフィールド経由の再借用を足す。受理される範囲が狭くなるので、既存のテストと fixture の確認が要る） |
| 依存 | – |
| 後続 | – |
| 関連 | [G86](_completed/G86-compound-assign-index-reads-rebindable-base-after-key.md)（実装中に発見）, [G91](G91-compound-assign-through-record-held-reference-moves-the-reference.md) |
| 状態 | todo |
| 起票 | 2026-12-10（バッチトレイン 13 の G86 の実装で発見。G86 の修正の前後で同じ動作の既存の不具合なので、分離して起票） |
| 承認 | 不要（文書の規則「排他の借用が生きている間は、同じ場所へのほかのアクセスは `E1014`」の適用漏れの修正。新しく拒否される形は、この規則がすでに禁じている） |
| 主な影響ファイル | `src/ownership/`, `tests/ownership.rs`（か、借用の検査の既存のテスト）, `docs/language/`（規則の例の追記が要る場合） |

## 現状

- 再現（2026-12-10、win32-x64、`main` の `c7720c40` に G86 を載せたコンパイラと、2026-12-09 の `main` のコンパイラ。どちらも同じ結果）:

```text
record Cell {r} { items: ref mut {r} [i64], tag: i64 }

def poke :: ref mut Cell -> i64 = \cell ->
    (deref cell.items)[0] = 99
    0

def main :: unit -> i32 = \() ->
    let mut xs = [1, 2, 3]
    let mut cell = Cell { items: ref mut xs, tag: 0 }
    let q = ref mut (deref cell.items)
    let k = poke (ref mut cell)
    (deref q)[k] += 50
    do! IO.writeln ($"{xs[0]}")
    0
```

- 受理され、`149` を出力する。`q`（`cell.items` の先の再借用）が生きている間に、`poke` が `cell` の排他借用を通して同じ配列へ書き込み、その後で `q` を通して書き込んでいる。
- レコードを介さない同じ形（局所の参照 `r` に対する `let q = ref mut (deref r)` の後の、`r` の排他借用）は `E1014` になる（G86 の実装者の報告による。起票の時点で、その形のプログラムは記録していない）。
- 派生: `(deref cell.items)[poke (ref mut cell)] += 50` は、G86 の修正の前は `E1012`（[G91](G91-compound-assign-through-record-held-reference-moves-the-reference.md) の原因による）、修正の後は受理されて `149` を出力する。このチケットを直せば `E1014` になる。

- この修正で新しく拒否される、今は正しく動く形（G86 の独立レビューの報告による）: `(deref cell.items)[0][tick (ref mut cell)] += 50`（要素が `IndexMut` の型で、`tick` は `cell.tag` だけを変える）は、G86 の前後とも受理されて正しい結果を出す。G86 の後は、キーの `ref mut cell` が参照の固定（再借用）の対象になるので、この穴を通ってだけ受理されている。直すと `E1014` になる。文書に、キーを先に `let` で束縛する書き方を示すこと。

## 進め方

1. 上のプログラムと、局所の参照の同じ形を検査として書き、今の結果を記録する。フィールドが共有参照の場合、入れ子のレコード、タプル、`Maybe` の中の参照、仮引数として受け取ったレコードの場合も並べる。
2. `src/ownership/` で、`ref mut (deref place)` の再借用が、`place` の根の局所へ貸し出しを記録する経路を確かめ、`place` がフィールドを通る場合に記録が欠ける箇所を特定する。
3. 再借用が生きている間の、根の局所の排他借用・代入・ムーブを `E1014` にする。再借用の最後の使用の後は、今のとおり受理する。
4. 新しく拒否されるプログラムが、`tests/`・`std/`・`benchmarks/`・`Tsuzuri-Reference` の例に無いことを確かめる。

## 受け入れ条件

- [ ] 上のプログラムが `E1014` になり、メッセージが `cell` の借用の位置を示す。
- [ ] 再借用の最後の使用の後の `poke (ref mut cell)` は、今のとおり受理される。
- [ ] 手順 1 で並べた形（共有参照、入れ子、仮引数）の結果が、局所の参照の同じ形と一致する。
- [ ] `cargo nextest run --locked --workspace` が通過し、標準ライブラリとベンチマークのプログラムが変更なしでコンパイルできる。

## 対象外

- 複合代入の評価順と、キーの評価中のガード（[G89](G89-compound-assign-key-evaluates-without-shared-guard-on-base.md)・[G90](G90-compound-assign-rhs-or-later-key-changes-earlier-index.md)）。
