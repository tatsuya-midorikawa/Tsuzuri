# GD89: `while let` の「条件が更新されない」警告 `W1003` が、`Array.write` など排他スライスによる配列の更新を数えず、1 回で終わるループを「終わらない」と報告し、`--deny-warnings` では有効なプログラムを拒否する

| 項目 | 内容 |
| --- | --- |
| ID | GD89 |
| 分類 | 不具合（誤った警告。`--deny-warnings` では有効なプログラムの拒否） |
| 優先度 | P2（生成コードは正しいが、標準 API で配列をその場で更新する普通のループに事実と異なる警告が出て、`--deny-warnings` では書き換えるまでコンパイルできないため） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 関連 | [B17](_completed/B17-while-let-conditional-loop.md)（この警告を追加した）, [C08](_completed/C08-mutable-slices.md)（排他スライス `ref mut [T..]`）, [A41](_completed/A41-fixed-array-mutable-slice.md)（配列全体から排他スライスへの変換）, [GD25](_completed/GD25-while-let-in-builder-recurses-instead-of-while.md)（`Maybe { }` などのビルダーの中の `while let` の展開を直す。変えるファイルが違うので、どちらを先に直してもよい） |
| 親 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（`docs/language.md:3801` が定める警告の条件に戻す修正のため） |
| 影響 | `while let` の対象のローカル変数、または `when` ガードが読むローカル変数を、本体で排他スライスとしてだけ更新するプログラム。`Array.write`・`Array.swap_in`・`Array.at_mut`・`Array.sort_mut` や、`ref mut [T..]` の仮引数を持つ関数の呼び出しが当たる。実行結果は変わらない |
| 主な影響ファイル | `src/control.rs`（`collect_while_let_mutations`）, `tests/if_let.rs`, `docs/language/05-control-and-expressions.md` |
| 再現 | 「現状」を参照 |

## 現状

以下の `tsuzuri` は、HEAD `e01404da` の dev ビルド `target/debug/tsuzuri` です。プログラムは 1 つずつ別のディレクトリに `Main.tz` として置きました。実行したホストは macOS（AArch64）だけで、Linux・Windows・x86-64 では実行していません。警告も `Debug.print` の出力も stderr に出ます。

### 欠陥 1: 排他スライスを作る式が「更新」に数えられない

```text
def f :: unit -> i64 = \() ->
    let mut xs = [3, 0]
    let mut n = 0
    while let [3, _] = xs do
        n = n + 1
        Array.write 0 9 xs
    n
Debug.print (f ())
```

```text
$ tsuzuri run Main.tz -O0
./Main.tz:4:24: warning[W1003]: 'while let' condition 'xs' is never updated in the loop body; this loop will not terminate once entered
  4 |     while let [3, _] = xs do
    |                        ^
  help: update the variable inside the loop, add 'break', or use 'if let' to match once
1
```

`Array.write 0 9 xs` で `xs` は `[9, 0]` になり、2 回目の照合が失敗するので、ループは 1 回で終わります。`-O1`・`-O2`・`-O3` と `-O0 --backend fast` でも、同じ警告の後に `1` を出力して終了コード 0 で終わります。同じ関数を `test` 宣言から呼ぶと、`tsuzuri test Main.tz` と `tsuzuri test Main.tz --target wasm32` のどちらでも、警告が出たうえでテストは成功します。

`--deny-warnings` を付けると、`check`・`run`・`build` はどれも終了コード 1 で止まり、`run` はプログラムを実行せず、`build` は成果物を作りません。`W1003` だけを無効にするオプションはありません（`tsuzuri --help`）。

期待する結果は、警告が出ず、`--deny-warnings` でも終了コード 0 になることです。根拠は次の記述です。

- `docs/language.md:3801`: 「`<expr>` がループ本体・ガード内で更新も排他借用もされず `break` 脱出もない単純なローカル変数（またはその共有借用）である場合には、意図しない無限ループを防ぐため到達不能警告 `W1003` が報告されます。」
- `docs/language.md:2774`: 可変な配列を `ref mut [T..]` の位置に渡すと「配列全体の排他スライス（`ref mut values[0..]` と同じ）」に変換されます。`:2829` は `Array.write 0 9 b.xs` を「排他借用」の例に挙げています。

したがって、上の `xs` は本体で排他借用されており、警告の条件を満たしません。

#### 原因

`collect_while_let_mutations`（`src/control.rs:3199-3234`）は、本体とガードの型付き木をたどって、更新されるローカル変数を集めます。

- 更新として `mutated` に入れるのは、`Assign(target, _)` と `Borrow(target, true)` の根だけです（`:3207-3211`）。
- `BorrowOperand` と対象以外の `Local` は、型と一緒に `borrow_operands` に入ります（`:3212-3216`、`:3225-3228`）。`check_coverage` は、その型が `ref mut` のときだけ更新と数えます（`src/exhaustiveness.rs:363-367`）。
- 対象の `Local` は `direct_local_use` を立てるだけです（`:3221-3224`）。`check_coverage` は、対象のローカル変数自身の型が `ref mut` のときだけ更新と数えます（`src/exhaustiveness.rs:368-375`）。

一方、`ref mut [T..]` の位置に配列を渡すと、`whole_view`（`src/check/checker_expr.rs:13079-13092`）が、`Borrow(_, true)` ではなく、型が `Reference(ArrayView(_), true)` の `TypedExprKind::Slice { value, start: None, end: None }` を作ります。このプログラムの引数は `coerce_slice_argument`（`:13132-13181`）が変換し、V8 のような明示的な `ref mut xs` は `exclusive_borrow`（`:13097-13119`）が扱います。どちらも `whole_view` を呼びます。範囲を書いた `ref mut xs[0..1]` も、同じ型の `Slice` になります（`slice_expr_inner`、`:12990-12999`）。

この `Slice` に対応する分岐がないので、処理は `_ => {}`（`src/control.rs:3229`）を通って子に進み、`xs` は値の使用としてだけ記録されます。その結果、`xs` が `mutated` に入らず、`src/exhaustiveness.rs:387` の判定で警告が出ます。

対象が `ref mut [i64]` や `ref mut [i64..]` の仮引数のときは、`Slice` の中が `Dereference(Local)` になります。この形は `:3217-3220` の分岐で `direct_local_use` を立てずに戻るので、同じ警告が出ます。

`src/closures.rs:474` の `mutated_outer_locals` は、同じ目的の走査で `TypedExprKind::Slice { value: place, .. } if expr.ty.is_view()` を更新と数えています。

#### 条件

次の表は、再現プログラムの `Array.write 0 9 xs` の行（または `while let` の行）を置き換えた結果です。「警告」は `tsuzuri check` の `W1003` の有無です。

誤った警告が出る形です。どれも `-O0` と `-O3` で `1` を出力し、終了コード 0 で終わります。

| ID | 置き換えた内容 | 警告 | 期待 |
| --- | --- | --- | --- |
| V1 | `Array.swap_in 0 1 xs` | あり | なし |
| V2 | `let p = Array.at_mut 0 xs` と `deref p = 9` | あり | なし |
| V3 | `match Array.try_at_mut 0 xs with`、`\| Some p -> deref p = 9`、`\| None -> ()` | あり | なし |
| V4 | `let (a, _) = Array.split_at_mut 1 xs` と `Array.write 0 9 a` | あり | なし |
| V5 | `Array.sort_mut xs`、`Array.fill 0 2 9 xs`（`std/Array.tz` の関数） | あり | なし |
| V6 | `xs \|> Array.write 0 9` | あり | なし |
| V7 | `if n > 0 then Array.write 0 9 xs`、`Array.iter (\i -> Array.write 0 i xs) [7]` | あり | なし |
| V8 | `Array.write 0 9 (ref mut xs)` | あり | なし |
| V9 | `let w = ref mut xs[0..1]` と `Array.write 0 9 w`、`let s: ref mut [i64..] = ref mut xs` と `s[0] = 9` | あり | なし |
| V10 | `poke xs`（`def poke :: ref mut [i64..] -> unit = \a -> Array.write 0 9 a`） | あり | なし |
| V11 | 対象が `record R { xs: [i64] }` の `let mut r`。`while let R { xs: [3, _] } = r do` と `Array.write 0 9 r.xs` | あり（`r`） | なし |
| V12 | `while let [3, _] = ref xs do` | あり | なし |
| V13 | 対象が仮引数 `xs: ref mut [i64]`、`xs: ref mut [i64..]`、`r: ref mut R` | あり | なし |
| V14 | `let m = Maybe.Some 1`、`let mut ys = [0, 0]`、`while let Some _ = m when ys[0] < 1 do`、`Array.write 0 5 ys`（`ys: [i64; 2]` でも同じ） | あり（`m`） | なし |
| V15 | `IO { ... }` の中の同じループ | あり | なし |

V14 の対象 `m` は更新されませんが、ガードが読む `ys` が更新されるので、ループは終わります。`docs/language.md:3801` には、ガードが読む変数の規定がありません。期待値の根拠は、B17 の実装記録（`_features/_completed/B17-while-let-conditional-loop.md:74`）が「ガード変数更新」のないことを警告の条件に挙げていることと、`tests/if_let.rs:433` が、ガードの読む `i` を本体で更新するループに警告が出ないことを確かめていることです。`Array.write 0 5 ys` を `ys[0] = 5` に替えると、今も警告は出ません。

警告が出ない対照です。どれも `-O0` と `-O3` で `1` を出力します。

| ID | 置き換えた内容 |
| --- | --- |
| C1 | `xs[0] = 9`、`xs[0] += 6` |
| C2 | `poke xs`、`poke (ref mut xs)`（仮引数が `ref mut [i64]` の場合） |
| C3 | `set9 (ref mut xs[0])`（`def set9 :: ref mut i64 -> unit = \p -> deref p = 9`） |
| C4 | `let r = ref mut xs` と `poke r`（仮引数は `ref mut [i64..]`） |
| C5 | `union Holder = Boxed of [i64]` の仮引数 `h: ref mut Holder` に対する `while let Boxed ([3, _] as xs) = h do` と `Array.write 0 9 xs` |

V10 と C2 の違いは、仮引数の型の `..` だけです。

警告が正しく出る対照です（ループが終わらないので `check` だけを実行しました）。

| ID | 置き換えた内容 |
| --- | --- |
| N1 | 更新の行を消した本体 |
| N2 | `Debug.print xs[0]`、`Debug.print xs.length`、`Debug.print (Array.sum xs)` |
| N3 | `let w = ref xs[0..1]` と `Debug.print w[0]`（共有スライス） |
| N4 | `let mut ys = [1, 2]`、`Array.write 0 9 ys`、`Debug.print ys[0]`（別の配列の更新） |
| N5 | V14 の更新の行を `Debug.print ys[0]` に替えた本体 |

次の 2 つは、ループが実際に終わらず、今は警告が出ます。`xs` は本体で排他借用されているので、`docs/language.md:3801` の条件では警告の対象外です。

| ID | 置き換えた内容 | 同じ意味で、今も警告が出ない形 |
| --- | --- | --- |
| D1 | `Array.write 1 9 xs`（パターンが調べない要素の更新） | `xs[1] = 9` |
| D2 | `n = n + look xs`（`def look :: ref mut [i64..] -> i64 = \a -> a[0]`） | `look` の仮引数が `ref mut [i64]` の場合 |

### 形式モデルでの反例

`collectImpl`・`arg_seen_impl` は `src/control.rs:3199-3234` の走査を写したもの、`warns` は `src/exhaustiveness.rs` の判定です。Lean 4 の定理は次のとおりです（`cexWrite` は `Array.write 0 9 xs` に当たる本体）。

```text
theorem cex_array_write_warns : warns owned collectImpl 0 [] cexWrite = true
theorem cex_array_write_terminates :
    cexWriteCond cexWriteStart = true ∧ cexWriteCond (iterate cexWrite 1 cexWriteStart) = false
```

F* の補題は、すべての場所 `p` について、`p` の排他スライスを通した更新が記録されず、`p` の根の値は変わることを示します。

```text
let impl_misses_every_slice (p: place) (st: state)
  : Lemma (seen arg_seen_impl (Call true [ExclSlice p]) (root p) = false /\
           (fst (run (Call true [ExclSlice p]) [] st)) (root p) == st (root p) + 1)
```

排他スライスの分岐を足した走査では、条件が対象とガードの変数だけで決まるとき、警告の出たループが何回繰り返しても終わらないことを、2 つのモデルの `fixed_sound` がすべての本体について証明しています。8,372 個の小さい本体の全数検査では、足した分岐で判定が変わるのは、対象の排他スライスを含む本体だけでした（`fixed_differs_only_on_slices`）。`break`・`return` と、V13 の `ref mut` 型の対象はモデルに含まれていません。

## 進め方

1. **`src/control.rs` の `collect_while_let_mutations` に、排他スライスの分岐を足します**。`:3207-3211` の分岐の後に次を置きます。

   ```rust
           // `whole_view` and `ref mut xs[a..b]` borrow the place exclusively (C08).
           TypedExprKind::Slice { value, .. } if expr.ty.is_view() => {
               if let Some(root) = root_local_of_place(value) {
                   mutated.insert(root);
               }
           }
   ```

   - `is_view`（`src/check.rs:419-421`）は、`Reference(ArrayView(_), true)` だけで真になります。排他スライスの型は `whole_view` と `slice_expr_inner` が直接書くので、要素の型が未確定でも判定できます。共有スライスの型は `Reference(Array(_), false)` なので、N3 の警告は残ります。
   - `root_local_of_place`（`:2981-2996`）は `Field`・`Index`・`Dereference` を通るので、V11 と V13 もこの分岐で直ります。V13 では、子の `Dereference(Local)` に進む前に根が記録されます。
   - ガードも同じ関数でたどり（`:3288-3296`）、V14 の判定は `mutated` と `guard_locals` の共通部分を見る（`src/exhaustiveness.rs:383-387`）ので、`src/exhaustiveness.rs` は変えません。
   - `root_local_of_place` に `Slice` を通す分岐は足しません。`Slice` が場所の内側にあるときも、走査は子に進んで `Slice` 自体を調べるからです。
   - この変更は警告を減らすだけで、受理するプログラムと生成コードは変わりません。D1 と D2 の警告は出なくなります。`xs[1] = 9` と同じ扱いになり、`docs/language.md:3801` の条件に合うので、これを防ぐ判定は足しません。
2. **回帰テストを `tests/if_let.rs` に足します**（`suite_frontend` に入っています）。`b17_while_let_warns_on_irrefutable_pattern_and_unchanged_local`（`:390`）の後に新しい `#[test]` を置き、`analyze_with_edition(source, Edition::E2027)` の `warnings` を調べます。
   - 再現プログラムと V1〜V15、C1〜C5 は、`warnings` が空になることを確かめます。
   - N1〜N5 は、`W1003` が 1 件だけ出て、メッセージが `'while let' condition 'xs' is never updated`（N5 は `'m'`）を含むことを確かめます。既存の `bad_src` の一覧は変数名 `opt` を固定で照合しているので（`:419-425`）、別の一覧にします。
   - D1 と D2 は、`warnings` が空になることを、`xs[1] = 9` と並べて確かめます。
   - このテストはプログラムを解析するだけで実行しないので、終わらないループを書いてもテストは終わります。
3. **仕様を更新します**。`docs/language/05-control-and-expressions.md:79` の `W1003` の文の後に、次の 2 点を書き、`node scripts/gen-docs.mjs` で `docs/language.md` を作り直します。どちらも、修正後のコンパイラの動作の説明です。
   - `Array.write 0 9 v` のように、`v` やそのフィールドを `ref mut [T..]` の引数として渡す式と、`ref mut v[a..b]` は、排他借用に数えます。
   - `<guard>` が読むローカル変数をループ本体・ガード内で更新または排他借用する場合は、報告されません。
4. **`tsuzuri-docs` の `docs/expressions/loops.md:225` に、手順 3 と同じ 2 点を足します**。`TSUZURI_BIN` と `TSUZURI_REPO` を指定して `node scripts/check-docs.mjs docs/expressions/loops.md` を実行します。
5. **T2 の検証を実行します**（`AGENTS.md` の Verification）。

## 受け入れ条件

- [x] 再現プログラムで `tsuzuri check Main.tz` を実行すると、診断が出ません。`tsuzuri check Main.tz --deny-warnings` は終了コード 0 で終わります。
- [x] 再現プログラムで `tsuzuri run Main.tz -O0 --deny-warnings` と `-O3 --deny-warnings` を実行すると、stdout は空、stderr は `1` だけになり、終了コード 0 で終わります。
- [x] V1〜V15 を `tsuzuri check Main.tz` で検査すると、`W1003` が出ません。
- [x] C1〜C5 は、修正前と同じく診断が出ません。
- [x] N1〜N5 は、修正前と同じ位置に `W1003` が 1 件出ます。
- [x] `tests/if_let.rs` に「進め方」2 のテストがあり、手順 1 の分岐を外すと失敗します。`cargo nextest run --locked --test suite_frontend if_let` が、既存の `b17_*` のテストを含めて通ります。
- [x] `docs/language/05-control-and-expressions.md` に「進め方」3 の記述があり、`node scripts/gen-docs.mjs --check` が通ります。
- [ ] `node scripts/slot.mjs -- cargo nextest run --locked --workspace` と `node scripts/check-pr-ready.mjs` が通ります。

## 対象外

- 更新した要素がパターンやガードの結果を変えるかどうかの判定は扱いません（D1・D2）。今の警告も、`xs[1] = 9` のような更新を値まで調べずに「更新」と数えます。
- 残りパターン（`..`）の AND で、到達可能な節に誤った `W1003` が出る件は [GA85](GA85-false-w1003-rest-pattern-intersect-nesting-limit.md) で扱います。原因は `src/exhaustiveness.rs` の `intersect` で、このチケットの変更とは重なりません。匿名共用体と `BigInt` の `match` で必要な `W1003` が出ない件は [GC47](GC47-missing-unreachable-warning-anonymous-union-bigint.md) で扱います。
- `Maybe { }` の中の `while let` で、対象が更新されないときも `W1003` が出ないことは変えません。[GD25](_completed/GD25-while-let-in-builder-recurses-instead-of-while.md) も、これを対象外としています。
- `while let head :: tail = todo do` の本体の `todo = tail` が残りのリストを複製する件は [PR95](../_perfs/_completed/PR95-list-tail-consumed-in-loops-copies-the-rest.md) で扱います。
- `while let` の `break`・早期 `return` の判定（`exits_while_let`）と、ガードに呼び出しがあるときに警告しない判定（`guard_has_call_or_wait`）は変えません。
- 警告を種類ごとに無効にするオプションは追加しません。

## 実装と検証（2026-12-26）

- `src/control.rs` の `collect_while_let_mutations` に、`TypedExprKind::Slice { value, .. } if expr.ty.is_view()` の分岐を追加し、`root_local_of_place(value)` を `mutated` に記録するようにした。
- `docs/language/05-control-and-expressions.md` の `W1003` 説明を更新（`docs/language.md` の再生成と `tsuzuri-docs` の `docs/expressions/loops.md` 同期は統合時に実施）。
- `tests/if_let.rs` に `gd89_while_let_counts_exclusive_slice_updates` を追加（再現・V1〜V15・C1〜C5・D1〜D2 が警告なし、N1〜N5 が `W1003` 1 件。Edition 2027 の `W1013` を避けるため V9・N3 のスライス表記は `0..<1`）。
- 検証結果:
  - `cargo fmt --all -- --check` 通過
  - `cargo clippy --locked --workspace --all-targets -- -D warnings` 通過
  - `suite_frontend` (`if_let::`): 12 passed（既存 11 + 新規 1）
  - CLI 再現（`check --deny-warnings`、`run -O0 --deny-warnings`、`run -O3 --deny-warnings`）: すべて終了コード 0、出力 `1`
  - 全ワークスペース nextest および `gen-docs.mjs` / `check-pr-ready.mjs` はバッチトレイン統合時に実行予定。
- 変更ファイル: `src/control.rs`, `tests/if_let.rs`, `docs/language/05-control-and-expressions.md`, `_features/_completed/GD89-while-let-false-w1003-on-in-place-slice-update.md`。
