# GA09: 読み取り専用ビューの局所に対する `|?>` で、ペイロードが `Copy` の段の生成 IR が変わった（A58 の仕様の中の矛盾）

| 項目 | 内容 |
| --- | --- |
| ID | GA09 |
| 優先度 | P3（受理・型・出力は変わらない。生成 IR が変わり、`-O3` の後のループの形が変わる。A58 の停止条件 1 と受け入れ条件は「`Copy` の段の IR は 1 バイトも変えない」と定め、同じチケットの仕様 2.1 は「ビューの局所はすべて借用の経路」と定める） |
| 規模 | S（`src/check/checker_expr.rs` の `optional_pipe_expression` の 1 つの条件。決定と計測を含む） |
| 依存 | – |
| 後続 | – |
| 関連 | [A58](_completed/A58-pipe-topic-borrows-immutable-place.md)（停止条件 1、範囲 3、仕様 2.1、受け入れ条件） |
| 状態 | todo |
| 起票 | 2026-12-11（バッチトレイン 13 の後の、統合後の `main` の検証レビューで発見。2 つの観点のレビューが独立に実行して同じ差を報告した。反証の検証は行っていない。A58 の変更に起因し、トレインのチケットの範囲外なので、分離して起票） |
| 承認 | 要（`Copy` のペイロードのビューの局所を、(a) A58 の前の経路（値として受け取る）へ戻すか、(b) 借用の経路のままにして、A58 の停止条件・受け入れ条件と `docs/language/05-control-and-expressions.md` の文を直すか。手順 2 の計測の後に決める） |
| 主な影響ファイル | `src/check/checker_expr.rs`, `tests/arena.rs`, `docs/language/05-control-and-expressions.md`, `_features/_completed/A58-pipe-topic-borrows-immutable-place.md` |

## 現状

- 再現（2026-12-11、win32-x64。`main` の `9a4e40dc` と、その直前の `7e2fa907`。`tsuzuri build Main.tz --emit llvm -o out.ll`、および `--target wasm32`）:

```text
def total :: [Maybe<i64>] -> i64 = \maybes ->
    let mut sum = 0
    for m in maybes do
        sum = sum + Maybe.default_value 0 (m |?> $ + 1)
    sum

def main :: unit -> i32 = \() ->
    do! IO.writeln (to_string (total [Maybe.Some 1, Maybe.None, Maybe.Some 3]))
    0
```

- どちらのコンパイラも受理し、`6` を出力する。診断も同じである。
- 生成 IR が違う（レビューの報告による）: native は 213,849 バイトから 213,692 バイト、wasm32 は 161,687 バイトから 161,530 バイト。`tz.fn.Main.total` は、`7e2fa907` では要素をスタックの領域へ複製し、タグとペイロードを複製から読む。`9a4e40dc` では、要素のポインタを通して読む（借用の経路、`owned = false`）。
- `clang -O3` の後のループの本体（同上）: `7e2fa907` は分岐が無い（`load {i8,i64}` 1 回と `select`）。`9a4e40dc` は、要素ごとに条件分岐があり、ペイロードの読み取りが分岐の中に入る。実行時間は計測していない。
- 同じ差が出る形: `m |?> inc`、`m |?> sub $ 1`、`Maybe<ref Bag>` のペイロード、パターンで束縛したビュー（`match box with | Box.Full m -> m |?> $ + 1`、`box: ref Box`）、`[Maybe<(i64 * i64)>]`。
- 差が出ない形: `let m: Maybe<i64> = …; m |?> $ + 1`（所有の局所。バイト単位で一致）。
- 契約の中の矛盾: A58 の停止条件 1・範囲 3・受け入れ条件（チェック済み）と、`docs/language/05-control-and-expressions.md` の「`Copy` の `T` の `Maybe<T>` は段の入口で値として受け取る」は、`Copy` のペイロードの段を変えないと定める。A58 の仕様 2.1 は、ビューの局所（`Checker::borrowed`）を、`Copy` の制限なしに借用の経路へ送ると定め、実装はこちらに従っている。

## 進め方

1. 上のプログラムと「同じ差が出る形」の、`7e2fa907` と `9a4e40dc` の IR の差を、検査として記録する（`tests/arena.rs`。関数の本体の比較）。
2. `benchmarks/` の方法で、上のループの実行時間を、2 つの経路で計測する（native の `-O3`、WebAssembly）。`docs/benchmarks.md` の制約に従い、速度の合否の閾値は CI に入れない。
3. 承認の決定のとおりにする。(a) の場合は、ペイロードが `Copy` と分かるビューの局所を、A58 の前の経路へ戻す。(b) の場合は、A58 のチケットの停止条件 1・受け入れ条件と、言語の章の文を直し、計測の結果を記録する。

## 受け入れ条件

- [ ] 決定と、その根拠の計測の結果を、このチケットに記録している。
- [ ] (a) の場合: 上のプログラムの生成 IR が、`7e2fa907` とバイト単位で一致する。(b) の場合: A58 のチケットと `docs/language.md` の文が、実装と一致する。

## 対象外

- 非 `Copy` のペイロードのビューの局所（A58 が `E1012` を解消した対象。借用の経路のままにする）。
