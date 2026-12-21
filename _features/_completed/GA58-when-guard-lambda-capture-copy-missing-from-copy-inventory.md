# GA58: `match` の `when` ガードの中のラムダ式が、束縛した変数を捕捉して呼び出すと、暗黙の複製が `copies::sites` に載らず、dev ビルドのコンパイラが panic する

| 項目 | 内容 |
| --- | --- |
| ID | GA58 |
| 分類 | 不具合（複製の一覧の漏れ。dev ビルドの内部検査が panic する） |
| 優先度 | P3（release ビルドは panic せず、プログラムの結果も正しい。複製を数える診断が、この複製を報告しない見込みである） |
| 規模 | S |
| 依存 | [PW06](../../_perfs/_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) |
| 後続 | [PW11](../../_perfs/_completed/PW11-wave11-follow-ups-from-the-wave6-implementation-and-reviews.md) |
| 関連 | [PR65](../../_perfs/_completed/PR65-consuming-call-at-last-use-of-closure-values.md)（関数値の最後の呼び出しの複製。PR65 の再確認の独立レビューで見つけたが、`main` の古い dev ビルドでも同じで、PR65 が持ち込んだものではない）, [PM07](../../_perfs/_completed/PM07-copy-elision.md)（`copies::sites` の複製の一覧を使う） |
| 親 | [PW11](../../_perfs/_completed/PW11-wave11-follow-ups-from-the-wave6-implementation-and-reviews.md) |
| 状態 | done |
| 起票 | 2026-12-19（PR65 の再確認の独立レビューで、生成プログラムの比較が dev ビルドの内部検査で止まった 5 件（seed 91036・91163・91170・95064・95133）を調べて、最小のプログラムにした。`main` の古い dev ビルド `c57944a8b` でも同じである。独立レビューは未実施） |
| 承認 | 不要（診断の漏れの修正。生成するコードと結果は変えない） |
| 影響 | コンパイラの dev ビルド（`debug_assertions`）。release ビルドは検査を走らせない |
| 主な影響ファイル | `src/copies.rs`（`sites`）, `src/llvm.rs`（`check_copy_inventory`）, `tests/` のうち複製の一覧を調べるもの（手順 1 で決める） |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def total_vec :: own Vec<i64> -> i64 = \v ->
    let mut t = 0
    for i in 0 ..< Vec.len (ref v) do t = (t * 31 + v[i]) % 1000003
    t
def eat_vec :: own i64 -> (i64 -> i64) = \n ->
    let v = Vec.of_array [n, n + 1, n * 2]
    \x -> total_vec (Vec.push_owned x v)

@inline(never)
def t :: own i64 -> i64 = \n ->
    match Some (eat_vec n) with
    | Some h2 when (Array.fold (\(x3: i64) (y4: i64) -> (h2 y4 + x3) % 1000003) 0 [1, 2]) % 2 == 0 -> 7
    | Some _ -> n
    | None -> n
def main :: unit -> i32 = \() ->
    Debug.print $"{t 3}"
    0
```

- dev ビルド（`cargo build`）のコンパイラで `tsuzuri run . -O0` を実行すると、panic します。

```text
thread 'main' panicked at src/llvm.rs:5348:5:
implicit clone at Some(0):359..361 in Main.t is missing from copies::sites
```

  release ビルドのコンパイラ（`main` の `f74e03dd`）は、`3` を出力します。手計算の結果も 3 です（`h2 1` が 93404、`h2 2` が 93405 で、折り畳みの値は 186809 になり、奇数なのでガードは偽です）。
- `check_copy_inventory`（`src/llvm.rs`、`#[cfg(debug_assertions)]`）は、コード生成が書く暗黙の複製がすべて `copies::sites` にあるかを確かめます。doc コメントのとおり、`copies::sites` は `W1006` と PM07 が使う一覧です。release ビルドは検査を走らせないので、この複製は一覧に載らないままです。複製を数える診断（`W1006`、`@no_copy` など）が、この形の複製を報告しない見込みですが、確かめていません。
- ガードの中のラムダ式が、パターンで束縛した変数（ここでは `h2`）を捕捉して呼び出すときに起きます。生成プログラムの比較で同じ検査が止めた 5 件（seed 91036・91163・91170・95064・95133）も、この形で説明できると、レビュー担当は判断しました。

## 進め方

1. `copies::sites` が、`when` ガードの中のラムダ式の捕捉（`h2` の複製）を数えない理由を、`src/copies.rs` で特定する。
2. 一覧に載せる。dev ビルドの検査が通ることと、同じ形の複製を `@no_copy` の関数が報告することを確かめる（手順 1 で原因が決まってから、報告する診断を決める）。
3. 回帰テストを足す。上の再現プログラムで、dev ビルドの検査が通ることと、結果が 3 になることを確かめる（`tests/` は dev ビルドで走る）。

## 受け入れ条件

- [x] 上の再現プログラムが、dev ビルドで panic せず、`3` を出力する。
- [x] `when` ガードの中のラムダ式が捕捉した変数の複製が、`copies::sites` に載る。
- [x] 生成する IR と実行結果が、変わらない（`-O0`・`-O3`、Native と WebAssembly）。

## 対象外

- 関数値の最後の呼び出しの複製を省く規則（PR65）。

## 完了の記録（2026-12-21）

- 原因: `src/closures.rs` が `when` ガード内のラムダ式でパターン束縛 `h2` をキャプチャするとき、`local_value(h2)` が束縛本体のスパン（`h2.span`）を引き継ぐ。ガード評価中は `h2` が `self.state.aliases` に置かれるため、`ownership` は `local: None, binding: None` の `CopyRead` を記録する。`src/copies.rs` の `sites_of` が `read.local.is_none()` を条件に `last_uses.moves_binding(read.span)` で除外していたため、パターン束縛の具象化（`src/ownership_control.rs` の `note_copy`、唯一の `binding: Some(local.id)` コールサイト）ではないガード内キャプチャの複製まで欠落していた。
- 修正: `src/copies.rs` の `moves_binding` による除外条件を `read.local.is_none()` から `read.binding.is_some()` に限定した。コード生成は `copies::sites` を参照しない（`#[cfg(debug_assertions)]` の `check_copy_inventory` と診断・解析用途のみ）ため、生成する IR と実行結果は不変である。
- 診断の挙動: `src/effects.rs` は `CopyCost::Length`（配列・リスト等）を `Effect::Copy` と `Effect::Alloc` に、`CopyCost::Environment`（クロージャ環境）を `Effect::Alloc` に計上する。そのため、ガード内ラムダ式による配列束縛キャプチャは `W1006` と `@no_copy`（`E1031` `effect_copy_in_no_copy`）で報告される。
- テストケース:
  - `tests/copy_cost.rs`: `ga58_when_guard_lambda_capture_copy_is_listed_and_runs`（`Main.t` の `h2` スパンの `CopySite`、dev ビルドの `llvm::emit_target` の決定性と `check_copy_inventory` 通過、`Target::Native` / `Target::Wasm32` の `-O0`・`-O3` での実行結果 `3`、および `tsuzuri run -O0` / `-O3 --no-cache --backend llvm` での `stderr` 出力 `3` を検証）、`ga58_when_guard_lambda_capture_of_array_reports_w1006`（配列束縛キャプチャでの `W1006` 報告と `llvm::emit_target` 通過を検証）。
  - `tests/effects_attributes.rs`: `no_copy_rejects_when_guard_lambda_capture_of_pattern_binding`（`@no_copy` 関数内の `when` ガードラムダ式による配列束縛キャプチャが `E1031` `effect_copy_in_no_copy` で拒否されることを検証）。
- 検証結果:
  - `cargo test --locked --lib copies`（7 passed）
  - `cargo test --locked --test suite_ownership copy_cost`（19 passed）
  - `cargo test --locked --test suite_types effects_attributes`（20 passed）
  - `cargo fmt --all -- --check`・`cargo clippy --workspace --lib --bins -- -D warnings`（passed）
