# PR87: 借用した引数のどちらかを返す関数の結果を続けて使うと、同じ場所の借用が増え続け、`tsuzuri check` の時間が 1 行ごとに約 2.8 倍になる

| 項目 | 内容 |
| --- | --- |
| ID | PR87 |
| 分類 | 性能（コンパイル時間。所有権検査が、同じ場所の借用をまとめていない） |
| 優先度 | P2（`ref` を 2 つ取って片方を返すふつうの関数を 14 回続けて使うと 2 秒、20 回では実用的な時間で終わらない。検査の結果は正しい） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW14](PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | A28・A31・A34 |
| 親 | [PW14](PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（プログラムの形と大きさを変えて `check` の時間を測り、Lean 4 のモデルで増え方を確かめ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64、LLVM 23.1.8。修正は試していない） |
| 承認 | 不要（今受理するプログラムは、すべて受理されたままになる。「進め方」2 の形だけは、今の `E1014` が消えて受理される【推定】。安全なプログラムなので、仕様には反しない） |
| 影響 | 所有権検査を使うすべてのコマンド（`check`・`build`・`run`・`test`）とエディターの診断。同じ参照を何度も使う直線的なコード |
| 主な影響ファイル | `src/ownership/checker_body.rs`（`place`、`access_except`、`active`、`read_places`）, `src/ownership_control.rs`（`loan_key`）, `tests/loop_growth.rs`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

時間は、`/usr/bin/time -l tsuzuri check Main.tz` の CPU 時間と命令数です。ほかの処理が動いているマシンで 1 回ずつ測ったので、桁と増え方だけを見てください。

- 再現プログラム（`Main.tz`。`longer` を 14 回呼ぶ）:

```text
def longer :: ref string -> ref string -> ref string = \s t -> if s.length > t.length then s else t

def last :: ref string -> ref string -> i64 = \a b ->
    let r0 = longer a b
    let r1 = longer b r0
    let r2 = longer r0 r1
    let r3 = longer r1 r2
    let r4 = longer r2 r3
    let r5 = longer r3 r4
    let r6 = longer r4 r5
    let r7 = longer r5 r6
    let r8 = longer r6 r7
    let r9 = longer r7 r8
    let r10 = longer r8 r9
    let r11 = longer r9 r10
    let r12 = longer r10 r11
    let r13 = longer r11 r12
    r13.length

def main :: unit -> i32 = \() ->
    let x = "abc"
    let y = "de"
    do! IO.puts (str (last (ref x) (ref y)))
    0
```

- 実際の結果: 正しく受理され、`tsuzuri run` は `3` を出力します。`check` の時間は、呼び出しの数で次のように増えます。

| 呼び出しの数 | 命令数 | CPU 時間 |
| --- | --- | --- |
| 8 | 0.38 G | 0.06 秒 |
| 12 | 2.48 G | 0.27 秒 |
| 14 | 18.67 G | 2.04 秒 |

12 回から 14 回では 1 回ごとに約 2.8 倍なので、20 回では 10 分を超えます【推定】。

- 期待する結果と根拠: `docs/language/03-types-and-memory.md` の「関数の結果が持つ借用」は、「名前付きリージョンのない関数の呼び出しの結果は、型が参照を含むとき（`ref T`、`Maybe<ref T>`、参照を持つレコードなど）、すべての入力引数の借用を持ちます。」と書いています。どの `r` も、借りている場所は `a` と `b` の先の 2 つだけです。
  借用の数は呼び出しの数で増えないはずです。ループの中で借用が増え続ける形には `E1017` の上限がありますが（`src/ownership_control.rs` の `LoanGrowth`）、直線的なコードには、まとめる処理も上限もありません。
- 原因（行番号は HEAD `53d32133` の `src/ownership/checker_body.rs` のもの）:
  1. `place` の参照外しのアーム（2459〜2492 行）は、参照 `r` が持つ借用 1 つごとに、場所と経路の組（`(place, via)`）を 1 つ返します。同じ場所でもまとめません。それを借りる式（10842 行）と読む式（7253 行）は、組ごとに新しい借用を作ります。呼び出しの結果は、両方の引数の借用の和を持つので、`r(k)` の借用の数は `r(k-1)` と `r(k-2)` の数の和（フィボナッチ数）になります。
  2. `access_except`（1610 行）は、組ごとに `active`（1538 行）を呼び（1990 行）、生きているすべての借用とその親をたどり直します。時間は、1 の数のほぼ 2 乗で増えます。
- 同じ原因のほかの形:

| 形 | 結果 |
| --- | --- |
| `let r0 = longer a b` の後に `let r1 = longer r0 r0`、`let r2 = longer r1 r1`、…（回数は `r0` を含む） | 8 回で 0.14 秒、10 回で 1.49 秒 |
| `p = longer p q` と `q = longer q p` を交互に書く（`let mut p = a`、`let mut q = b`） | 6 組で 0.36 秒、7 組で 2.84 秒 |
| 12 個の `ref string` を、短い方と長い方を返す 2 つの関数で並べ替える（Batcher の比較器 42 個、84 回の呼び出し） | 3.30 秒 |
| `r(k+1) = longer r(k) b`（片方だけを続けて使う）を 16 回 | 0.09 秒（遅くならない） |

- 見つけ方: 参照の渡し方と回数を変えて測りました。借用の数の増え方、直した規則の上限、まとめるときに必要な条件を示すモデルは、[PR87-appendix-model.md](PR87-appendix-model.md) にあります。

## 進め方

1. `place` の参照外しのアームで、`places` に足す前に、同じ場所の組を 1 つにまとめます。まとめてよいのは、次のすべてが成り立つ 2 つの借用だけです。まとめた組の `via` は、2 つの `via` の和にします。
   - `loan_key`（`src/ownership_control.rs` の 821 行。場所、可変性、6 個の印）が等しく、`view` の型も等しい。
   - どちらも共有の借用である（`mutable` が偽）。
   - `via` に含まれる排他の借用（`mutable` が真のもの）の集合が等しい。

   新しい借用は、まとめた組ごとに 1 つになります。呼び出しの結果が持つ借用は、引数ごとに「場所と、経路の排他の借用」の組の数以下になり、呼び出しの数では増えません（付録の `merged_bounded`）。
2. 3 つ目の条件は省けません。`access_except` は、`via` に含まれる借用を競合から除きます（1992 行）。経路の排他の借用が違う組を 1 つにすると、片方の経路にだけある借用との競合が見えなくなり、`E1014` になるはずのプログラムを受理します（付録の `place_only_is_wrong`）。
   共有の読み取りと競合するのは排他の借用だけなので（1996 行）、条件を満たす組では、まとめても競合の検査の結果は変わりません（付録の `same_verdict`）。`view` の型と `through` の印は、後の検査が読むので、違えばまとめません。
   組が 1 つになると、`read_places` の `single`（7161 行）と、レコードの更新の基底を読む処理の `single`（1209 行）が真になり、名前付きリージョンを 2 つ以上持つレコードから、読んだフィールドの借用だけを取り出します（`stored_value`、997 行）。
   そのため、次の `u` は `right` の借用を持たなくなり、今の `E1014` が消えます【推定】。`x.a` と、引数が 1 つの関数を通した `(same (ref x)).a` は、今も受理されます。場所は `x` の 1 つだけなので、受理しても安全です。

```text
record Two {r s} { a: ref {r} string, b: ref {s} string }
def either :: ref Two -> ref Two -> ref Two = \s t -> if s.a.length > t.a.length then s else t

def f :: unit -> i64 = \() ->
    let left = "abc"
    let mut right = "de"
    let x = Two { a: ref left, b: ref right }
    let u = (either (ref x) (ref x)).a
    right = "new"
    u.length

def main :: unit -> i32 = \() ->
    do! IO.puts (str (f ()))
    0
```

3. まとめる処理は、`via` の排他の借用の集合を含むキーの `BTreeMap` で、挿入の順序を保って書きます。`E1014` が指す借用は番号の小さいものから選ばれるので、順序を変えると診断の位置が変わります。
4. 手順 1 だけで、上の 4 つの形の借用の数は増えなくなります【推定】。`active` を呼ぶ回数を減らす変更（組のループの前で 1 回だけ計算して渡す）は、手順 1 の後に測り、残る時間がまだ大きいときだけ足します。
5. 借用の数に上限を置く直し方は採りません。安全なプログラムを拒否することになります。
6. 回帰テストを `tests/loop_growth.rs` に足します。14 回と 40 回の連鎖、交互に代入する 20 組が受理されること、受け入れ条件の `twice` が `E1014` になることを確かめます。
7. `docs/architecture/03-frontend-and-types.md` の、ループの借用の増え方を説明する段落に、手順 1 の規則を書き、`node scripts/gen-docs.mjs` を実行します。言語仕様は変えません。

## 受け入れ条件

- [ ] 連鎖を 40 回にしたプログラムの `tsuzuri check` が受理して終わり、命令数が 8 回のときの 3 倍以内である（手元で測る。CI の合否にはしない）。実行すると `3` を出力する。
- [ ] `p` と `q` に交互に代入する 20 組と、`longer r r` を 40 回続ける形も、受理して終わる。
- [ ] 「進め方」2 のプログラムが受理され、`3` を出力する（今は `right = "new"` で `E1014`）。
- [ ] 次のプログラムは、今と同じく `longer a b` の 2 つ目の呼び出しの `a` と `b` の位置で `E1014` になる。

```text
def longer :: ref mut i64 -> ref mut i64 -> ref mut i64 = \s t -> if deref s > deref t then s else t

def twice :: ref mut i64 -> ref mut i64 -> unit = \a b ->
    let r = longer a b
    let t = longer a b
    deref r = 1
    deref t = 2

def main :: unit -> i32 = \() -> 0
```

- [ ] `cargo nextest run --locked --test suite_ownership --test suite_types` が、期待するエラーの位置を変えずに通る。

## 対象外

- 違う場所の借用を n 個持つ値（n 個の `ref` の配列など）を、n 個の文が読む形。場所が n 個あるので、まとめても借用は減りません。
- ループの `E1017` の上限（`LoanGrowth`）の値。手順 1 で、今は止まるループが収束することはありますが、上限は変えません。
