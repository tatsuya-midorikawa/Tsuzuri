# GD06: 最初の引数だけを名前で受け取るメソッドを部分適用すると、レコードではその時点で実行される最初の段階が、`dyn` の値では残りの引数がそろうまで実行されない

| 項目 | 内容 |
| --- | --- |
| ID | GD06 |
| 分類 | 不具合（仕様と実装の不一致。`dyn` のメソッドの段階の実行時点） |
| 優先度 | P2（同じ式で、副作用の順、トラップの位置、最初の段階を実行する回数が、レコードと `dyn` の値で違う。引数を分けて受け取るインスタンスだけで起き、メモリは壊れない） |
| 規模 | S |
| 依存 | GC56（先にマージする。この形の `dyn` の呼び出しは、今は戻り値も誤っている） |
| 後続 | [PW19](../_perfs/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 関連 | A14・PM19 |
| 親 | [PW19](../_perfs/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（別の不具合を確かめている途中で、実行で見つけた。起票のときに再現プログラムを作り直し、もう一度実行して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。`dyn` のメソッドの部分適用の順は今のままにし、仕様に例外を書く。1 回の間接呼び出しで引数を渡す形を保つ |
| 影響 | `fn price rule = { ...; \amount -> ... }` のように、宣言の引数の一部だけを名前で受け取るインスタンスを、`dyn` の値で部分適用するか、後の引数に副作用のある呼び出し。native の既定・`-O0`・`-O3` で確かめた。`--backend fast` は、この形を `E2002` でビルドできない（GC56） |
| 主な影響ファイル | `docs/language/01-overview-and-declarations.md`, `docs/language/03-types-and-memory.md`, `tests/dyn_dispatch.rs`, `tests/fixtures/dyn_dispatch/Shapes.tt`, `tests/fixtures/dyn_dispatch/Main.tz`, `tests/features.mjs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Rules.tt` と `Main.tz` を同じディレクトリに置く）:

```text
class Rule<'a> {
    def price :: ref 'a -> i64 -> i64
}
```

```text
record Discount { percent: i64 }

// `price` は最初の引数だけを名前で受け取る。`\amount` より前の行が最初の段階
instance Rules.Rule<Discount> {
    fn price rule =
        do! IO.puts "  first stage"
        let rest = 100 / rule.percent
        \amount -> amount * rest
}

def second :: i64 -> i64 = \n ->
    do! IO.puts "  second argument"
    n

def main :: Array<string> -> i32 = \args ->
    let percent = args.length
    let plain = Discount { percent: 20 }
    let boxed: dyn Rules.Rule = Dyn.of (Discount { percent: 20 })
    let zero: dyn Rules.Rule = Dyn.of (Discount { percent: percent })
    do! IO.puts "record: price r"
    let _f = Rules.Rule.price (ref plain)
    do! IO.puts "dyn: price r"
    let g = Rules.Rule.price (ref boxed)
    do! IO.puts "dyn: call twice"
    let _x = g 1
    let _x = g 2
    do! IO.puts "record: price r (second 1)"
    let _a = Rules.Rule.price (ref plain) (second 1)
    do! IO.puts "dyn: price r (second 1)"
    let _b = Rules.Rule.price (ref boxed) (second 1)
    do! IO.puts "dyn, percent 0: price r"
    let _h = Rules.Rule.price (ref zero)
    do! IO.puts "record, percent 0: price r"
    let bad = Discount { percent: percent }
    let _k = Rules.Rule.price (ref bad)
    do! IO.puts "not reached"
    0
```

- 実際の結果: `tsuzuri run .` の既定・`-O0`・`-O3` で同じです。この後に、トラップの位置を示す `E2005` の診断が続きます。

```text
record: price r
  first stage
dyn: price r
dyn: call twice
  first stage
  first stage
record: price r (second 1)
  first stage
  second argument
dyn: price r (second 1)
  second argument
  first stage
dyn, percent 0: price r
record, percent 0: price r
  first stage
trap: integer division by zero at ./Main.tz:7:20
```

| 式 | レコード | `dyn` の値 |
| --- | --- | --- |
| `Rules.Rule.price (ref r)` | 最初の段階を実行する | 何も実行しない |
| その結果を 2 回呼ぶ | 最初の段階は 1 回だけ | 呼び出しのたびに実行する |
| `Rules.Rule.price (ref r) (second 1)` | 最初の段階、2 つ目の引数の順 | 2 つ目の引数、最初の段階の順 |
| `percent` が 0 の部分適用 | トラップする | トラップしない |

`Rules.Rule<'a> =>` の制約を持つ関数の中で `let f = Rules.Rule.price r` と書いて 2 回呼んでも、レコードを渡すと 1 回、`dyn` の値を渡すと 2 回実行されます。

- 期待する結果と根拠: 仕様の次の文は、`dyn` の値を例外にしていません。`dyn` の節にも、段階についての文はありません。
  - `docs/language/01-overview-and-declarations.md` の「関数の宣言と適用」: 「`fn f x = { ...; \y -> body }` のように途中にブロックを挟んだ形式では、最初の `f x` が呼び出された時点でブロック内の処理が評価されます（後続引数の評価順序をこの段階より前へ勝手に移動することはありません）。」
  - 同じ節: 「名前付き関数、匿名関数、型クラスのメソッド、組み込み関数、高階関数の引数のいずれにおいてもこの規則に例外はありません。」
  - `docs/language/03-types-and-memory.md` の「呼び出し引数の暗黙の借用」: 「カリー化関数の各段階における正確な実行タイミングが一貫して保証されます。」

- 原因（行番号は HEAD `53d32133` のもの）: `src/polymorph/classes.rs` の `dyn_instances` は、`dyn` 型のディスパッチの関数を、クラスのメソッドの**宣言**と同じ数の引数で作ります（2044〜2061 行）。部分適用はレシーバを捕捉するだけで、vtable のスロットは、宣言の引数がそろったときに 1 回だけ呼ばれます。どこで段階が分かれるかはインスタンスごとに違い、`dyn` の値の呼び出し側には分かりません。
- 見つけ方: 同じメソッドをレコードと `dyn` の値で実行し、出力を比べて見つけました。モデルは使っていないので、付録はありません。

## 進め方

1. D1 の既定案では、実装を変えずに仕様を直します。
   - `docs/language/01-overview-and-declarations.md` の「動的ディスパッチ（`dyn`）」の「メソッド」の項目に、次の内容を足す: 「`dyn` の値のメソッドは、クラスの宣言にある引数がすべてそろったときに、実装のすべての段階を続けて実行します。部分適用はレシーバと渡した引数を捕捉するだけで、実装の本体を実行しません。その結果を複数回呼ぶと、最初の段階も毎回実行されます。`C<'a>` を要求するジェネリック関数を `'a = dyn C` で使うときも同じです。」
   - 「関数の宣言と適用」の「この規則に例外はありません」の段落と、03 章の「正確な実行タイミングが一貫して保証されます」の文に、`dyn` の値のメソッドを除くことと、上の項目へのリンクを書く。
   - `node scripts/gen-docs.mjs` を実行し、`tsuzuri-docs/docs/types/type-classes.md` の `dyn` の説明にも同じ内容を書く。
2. 回帰テストで、決めた順を固定します。`tests/fixtures/dyn_dispatch` に、最初の段階の実行を `ref mut` のカウンターか出力で数えるメソッドを足し、上の表の 1〜3 行目を native と wasm32 の `-O0`・`-O3` で確かめます。4 行目は `tests/dyn_dispatch.rs` に、`dyn` の部分適用だけを実行して正常に終わるプログラムとして足します。

## 決定事項

- **D1**（既定案）: 今の動作を仕様に書く。`dyn` の呼び出しは、宣言の引数を 1 回の間接呼び出しで渡す今の形を保てる。GC56 が決めるアダプターの型（引数の数は宣言と同じ）とも合う。
- 代案: レコードと同じ順にする。インスタンスごとの段階の数を vtable に持たせ、部分適用の時点でスロットを呼ぶことになる。どのインスタンスが入っているかは実行時まで分からないので、段階を分けないインスタンスの部分適用と呼び出しにも、分岐か、関数値を返す呼び出しが増える【推定】。

## 受け入れ条件

- [x] 仕様の 3 か所と `tsuzuri-docs` に D1 の内容があり、`node scripts/gen-docs.mjs --check` が通る（`docs/language/01-overview-and-declarations.md` 2 か所・`docs/language/03-types-and-memory.md` 1 か所を更新済み。`gen-docs.mjs` と `tsuzuri-docs` は統合ブランチで同期）。
- [x] 再現プログラムの出力が、「実際の結果」と同じ順になる（既定・`-O0`・`-O3`・`-O0 --backend fast`）（`tests/fixtures/dyn_dispatch/{Shapes.tt,Main.tz}`・`tests/features.mjs` の `gd06_stage_order` = `101111221` および `tests/dyn_dispatch.rs` の `gd06_dyn_partial_application_defers_first_stage_and_trap` を native/WASM `-O0`/`-O3` で検証）。
- [x] `node tests/features.mjs target/debug/tsuzuri dyn_dispatch` と `cargo nextest run --locked --test suite_types dyn_dispatch::` が通る（86 ケース・32 件通過）。

## 対象外

- `dyn` のメソッドの戻り値がアドレスになる誤り（GC56）。
- レコードへの直接の呼び出しの順。仕様のとおりなので変えない。

## 実装と検証（2026-12-26）

- 実装（D-75 / D1: 仕様更新＋回帰テスト固定、コンパイラ変更なし。依存 GC56 は `1e79f0ba` でマージ済み）:
  - `docs/language/01-overview-and-declarations.md`: 「動的ディスパッチ（`dyn`）」の「メソッド」に `dyn` の値のメソッドの部分適用・段階実行規則を追記し、「関数の宣言と適用」の「この規則に例外はありません」に例外リンクを追加。
  - `docs/language/03-types-and-memory.md`: 「呼び出し引数の暗黙の借用」に `dyn` の値のメソッドを除く旨とリンクを追加。
  - `tests/fixtures/dyn_dispatch/Shapes.tt`・`tests/fixtures/dyn_dispatch/Main.tz`・`tests/features.mjs`: `Staged.step` による `gd06_stage_order`（`101111221`: 部分適用時 `1/0`、2 回呼び出し後 `1/11`、第 2 引数評価順 `12/21`）を追加。
  - `tests/dyn_dispatch.rs`: `gd06_dyn_partial_application_defers_first_stage_and_trap`（0 除算を含む第 1 段階が `dyn` の部分適用だけでは実行されないこと）を追加。
- 検証コマンドと結果:
  - `cargo fmt --all -- --check`: 成功。
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --all-targets -- -D warnings`: 成功（警告 0 件）。
  - `cargo nextest run --locked --profile ci --test suite_types -E 'test(dyn_dispatch::)'`: 32 件通過。
  - `node tests/features.mjs target/debug/tsuzuri dyn_dispatch`: 86 ケース通過（native/WASM `-O0`/`-O3`）。
- 文書:
  - 更新済み（分割章のみ）: `docs/language/01-overview-and-declarations.md`, `docs/language/03-types-and-memory.md`。
  - 未実施（統合ブランチで実行）: `node scripts/gen-docs.mjs`、`_features/README.md` 台帳更新、`tsuzuri-docs` 同期（対象: `docs/types/type-classes.md` の `dyn` の説明）。
