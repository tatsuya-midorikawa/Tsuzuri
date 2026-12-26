# PR87: 借用した引数のどちらかを返す関数の結果を続けて使うと、同じ場所の借用が増え続け、`tsuzuri check` の時間が 1 行ごとに約 2.8 倍になる

| 項目 | 内容 |
| --- | --- |
| ID | PR87 |
| 分類 | 性能（コンパイル時間。所有権検査が、同じ場所の借用をまとめていない） |
| 優先度 | P2（`ref` を 2 つ取って片方を返すふつうの関数を 14 回続けて使うと 2 秒、20 回では実用的な時間で終わらない。検査の結果は正しい） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW18](PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 関連 | A28・A31・A34 |
| 親 | [PW18](PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 状態 | done |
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

- [x] 連鎖を 40 回にしたプログラムの `tsuzuri check` が受理して終わり、命令数が 8 回のときの 3 倍以内である（手元で測る。CI の合否にはしない）。実行すると `3` を出力する。
- [x] `p` と `q` に交互に代入する 20 組と、`longer r r` を 40 回続ける形も、受理して終わる。
- [x] 「進め方」2 のプログラムが受理され、`3` を出力する（今は `right = "new"` で `E1014`）。
- [x] 次のプログラムは、今と同じく `longer a b` の 2 つ目の呼び出しの `a` と `b` の位置で `E1014` になる。

```text
def longer :: ref mut i64 -> ref mut i64 -> ref mut i64 = \s t -> if deref s > deref t then s else t

def twice :: ref mut i64 -> ref mut i64 -> unit = \a b ->
    let r = longer a b
    let t = longer a b
    deref r = 1
    deref t = 2

def main :: unit -> i32 = \() -> 0
```

- [x] `cargo nextest run --locked --test suite_ownership --test suite_types` が、期待するエラーの位置を変えずに通る（Option A1 適用後、結果を下に追記）。

## 対象外

- 違う場所の借用を n 個持つ値（n 個の `ref` の配列など）を、n 個の文が読む形。場所が n 個あるので、まとめても借用は減りません。
- ループの `E1017` の上限（`LoanGrowth`）の値。手順 1 で、今は止まるループが収束することはありますが、上限は変えません。

## 実装と検証（2026-12-26）

### 実装内容

- `src/ownership_control.rs`:
  - `loan_key` の可視性を `pub(in crate::ownership)` に広げた。
  - **Option A1**: `LOOP_GROWING_LARGE` を `(8, 200)` から `(12, 200)` に引き上げた（コメントも `9`→`13`、`8`→`12` に更新）。理由: 共有借用の重複排除後、既存の安全な収束ループ `masked_loopplace(10, 2, 32, true)`（`tests/rc.rs`）で、重複 `i0` 借用による初期差分の膨らみが消えて実態どおり各反復 `+32` が 8 回以上続き、`state_faster = 0` のまま旧 `(8, 200)` に誤停止したため。
- `src/ownership/checker_body.rs`: `place` の `E::Dereference` / `E::ReferenceOperand` アームで、共有借用（`!loan.mutable`）について `(self.loan_key(*id, value.through.contains(id), value.stored.contains(id)), loan.view.clone(), exclusive_via)`（`exclusive_via` は `via` 内の `mutable == true` の借用 ID 列）をキーにした `BTreeMap` で挿入順を保って重複を統合し、統合先の `via` を和集合（`places[index].1.extend(via)`）にした。排他借用（`loan.mutable == true`）は統合しない。
- `tests/loop_growth.rs`:
  - `chained_shared_borrows_merge_without_losing_conflicts` を追加し、14 回／40 回の連鎖、交互代入 20 組、`longer r r` 40 回、`Two {r s}` の受け入れ、および `twice` の 2 箇所（2 つ目の呼び出しの `a` と `b`）での `E1014` を検証した。
  - `the_statistic_counts_what_the_stops_count`: `state_machine(16, 72, 6, 2)` を `growing = 4`・`[105, 645, 675, 705, 735, 765, 795]`、`pipeline(16, 2, 4)` を `growing = 15`・先頭 `71`／末尾 `131` に更新した。また元の `copy_chain(25, 0)`・`copy_chain(9, 200)` が収束して受理されることを確認し、各 `u0..u{n-1}` を毎反復読む `copy_chain_each` で `growing` の一致（`n = 12` では `made > 25` のため `growing_large = 11`）および `copy_chain_each(25, 0)`・`copy_chain_each(13, 200)` の `E1017` 停止を確認するように更新した。
- `tests/rc.rs`:
  - `a_loop_whose_settling_locals_hide_its_loopplace_growth_stops_soon` は変更せず、3 ケースすべて通過することを確認した。
  - `a_loop_that_grows_once_settles_and_one_that_keeps_growing_stops`: 元の `copy_chain(25, 0)`・`copy_chain(9, 200)` の受理を確認し、`copy_chain_each(25, 0)`（`33:9`、24 反復）と `copy_chain_each(13, 200)`（`21:9`、12 反復）で `E1017` 停止を確認するように更新した。
- `docs/language/07-diagnostics.md`: `E1017` `loop_ownership_limit` の説明を `8 回続けて` → `12 回続けて` に更新した。
- `docs/architecture/03-frontend-and-types.md`: `LoanKey` 比較の段落に参照外しでの共有借用統合規則を追記し、`LOOP_GROWING_LARGE` の記述（`8 回`→`12 回`、`8 回目`→`12 回目`、`9 個以上`→`13 個以上`）を更新した（`node scripts/gen-docs.mjs` はバッチトレイン統合時に実行するため未実行）。

### 計測結果（dev profile `opt-level = 1`、macOS arm64、`/usr/bin/time -l ./target/debug/tsuzuri check Main.tz` の 2 回目実行）

| 入力 | 修正前 命令数 | 修正前 real / user | 修正後 命令数 | 修正後 real / user |
| --- | ---: | ---: | ---: | ---: |
| `chain_8` | 491,306,389 | 0.06s / 0.06s | 435,206,377 | 0.05s / 0.06s |
| `chain_12` | 4,765,863,959 | 0.90s / 0.47s | 447,203,563 | 0.05s / 0.06s |
| `chain_14` | 38,158,518,212 | 3.30s / 2.89s | 453,867,135 | 0.04s / 0.06s |
| `chain_40` | 未計測（指数時間） | – | 883,331,730 | 0.08s / 0.10s |
| `same_8` | 1,565,811,073 | 0.09s / 0.11s | 435,183,040 | 0.04s / 0.06s |
| `same_10` | 25,648,856,616 | 1.43s / 1.45s | 440,475,213 | 0.04s / 0.06s |
| `same_40` | 未計測（指数時間） | – | 900,262,130 | 0.08s / 0.10s |
| `alt_6` | 6,116,249,403 | 0.37s / 0.39s | 447,324,879 | 0.04s / 0.06s |
| `alt_7` | 50,199,718,476 | 7.35s / 5.52s | 461,726,044 | 0.05s / 0.06s |
| `alt_20` | 未計測（指数時間） | – | 1,030,943,271 | 0.09s / 0.11s |

`chain_40 / chain_8` = `2.03x`（受け入れ基準 3.0x 以内）。

### 検証コマンドと結果

- `cargo fmt --all -- --check`: 成功
- `cargo clippy --locked --workspace --lib --bins -- -D warnings`: 成功
- `cargo test --locked --test suite_ownership chained_shared_borrows_merge_without_losing_conflicts`: 1 passed; 0 failed
- `cargo build --locked`: 成功
- `chain_40` 実行: `3`
- `two`（`Two {r s}`）: 修正前 `9:5` で `E1014` → 修正後 `check` 受理・実行結果 `3`
- `twice`: 修正前後とも `5:20`（`a`）と `5:22`（`b`）で `E1014`
- `cargo nextest run --locked --test suite_ownership --test suite_types --no-fail-fast`: 1143 passed; 0 failed; 1 skipped（409.83s、全 4 コーパスシャード・`the_margins_fail_at_their_fractions`・`a_loop_whose_settling_locals_hide_its_loopplace_growth_stops_soon`・`a_loop_that_grows_once_settles_and_one_that_keeps_growing_stops` を含む）

### チケットから外れた判断

- 共有借用の重複排除により、これまで重複借用で隠れていた安全な 10 段収束ループ（`masked_loopplace(10, 2, 32, true)`）が旧 `LOOP_GROWING_LARGE = (8, 200)` に当たって `E1017` になったため、承認済みの Option A1 により `(12, 200)` に引き上げ、`docs/language/07-diagnostics.md`・`docs/architecture/03-frontend-and-types.md`・`tests/rc.rs`・`tests/loop_growth.rs` を整合させた。
- `docs/architecture.md`・`docs/language.md` の再生成（`node scripts/gen-docs.mjs`）は、バッチトレインの共有ホットスポット制約により統合時に一括実行する。
- `tsuzuri-docs` は変更なし（`docs/compiler/diagnostics.md` および `docs/ownership/lifetimes.md` には `8 回` の記載なし）。

### 変更したファイル

- `src/ownership_control.rs`
- `src/ownership/checker_body.rs`
- `tests/loop_growth.rs`
- `tests/rc.rs`
- `docs/language/07-diagnostics.md`
- `docs/architecture/03-frontend-and-types.md`
- `_perfs/_completed/PR87-borrow-checker-duplicate-loans.md`（`_perfs/` から移動）
- `_perfs/_completed/PR87-appendix-model.md`（`_perfs/` から移動）
