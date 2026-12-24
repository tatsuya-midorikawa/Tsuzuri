# GE10: `Fft.fwd2_parallel`・`Fft.inv2_parallel` が、最後の 2 軸の長さがどちらも 0 のとき、`Fft.fwd2`・`Fft.inv2` と違う軸番号の `EmptyAxis` を返す

| 項目 | 内容 |
| --- | --- |
| ID | GE10 |
| 分類 | 不具合（標準ライブラリ。並列版と直列版のエラー値の不一致） |
| 優先度 | P3（最後の 2 軸がどちらも空の入力に限られ、違うのはエラー値の軸番号だけで、どちらの軸も実際に空である） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW26](../_perfs/PW26-wave26-p3-stdlib-collections-serde-regex-numerics-and-tensor.md) |
| 関連 | [NC09](_completed/NC09-fft-and-polynomial.md)（直列版と並列版を追加した）, [GD52](GD52-fft-real-transforms-empty-axes.md)（実数の変換の 0 除算と、`c2r`・`h2r` が `EmptyAxis` の代わりに返す `InvalidLength (-2)` を直す）, [GD55](GD55-fft-huge-plan-length-and-real-transform-overflow.md)（計画の長さの無限ループと、実数の変換のオーバーフローを直す） |
| 親 | [PW26](../_perfs/PW26-wave26-p3-stdlib-collections-serde-regex-numerics-and-tensor.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（並列版の結果が直列版と同じだとする文書とテストに合わせる修正。直列版の値、受理するプログラム、公開する型は変えない） |
| 影響 | 最後の 2 軸の長さがどちらも 0 の複素数のテンソルを `fwd2_parallel`・`inv2_parallel` に渡し、エラーの軸番号を使うか、直列版の結果と `==` で比べるプログラム |
| 主な影響ファイル | `std/Fft.tz`（`parallel_2d`、`:1500-1520`）, `tests/fft.rs`, `tests/fixtures/fft/Main.tz`, `tests/fft-polynomial-cases.mjs`, `docs/language/05-control-and-expressions.md` |
| 再現 | 「現状」を参照 |

## 現状

以下の結果は、`target/debug/tsuzuri`（`tsuzuri 2026.12.22+stable.1`、macOS arm64）で、プログラムを 1 個ずつ別のディレクトリに `Main.tz` として置いて実行したものです。Linux、Windows、x86-64、wasm64 では実行していません。

### 欠陥 1: `parallel_2d` が空の軸を調べる順序が、直列版と逆になっている

- `fwd2`・`inv2`（`std/Fft.tz:698`・`:710`）は、軸の並び `[-2, -1]` を `resolve_nd` へ渡します。`resolve_nd` のループ（`:539-544`）は、並びの順に長さを調べて最初の失敗を残すので、軸 `rank - 2` を先に報告します。
- `fwd2_parallel`・`inv2_parallel` が使う `parallel_2d` は、`resolve_nd` を通らず、最後の軸を先に調べます（`:1503-1505`）。

```text
    if rank < 2 then Result.Error (Error.InvalidAxis (-2, rank))
    elif shape[rank - 1] == 0 then Result.Error (Error.EmptyAxis (rank - 1))
    elif shape[rank - 2] == 0 then Result.Error (Error.EmptyAxis (rank - 2))
```

空の軸が 1 つなら、どちらの順でも同じ軸を報告します。両方が空のときだけ、報告する軸が違います。

再現プログラムは次のとおりです。

```text
let none: [Complex<f64>] = []
let t = Tensor.of_array [0, 0] none
let v = Tensor.view t
Debug.print (Fft.fwd2 v)
Debug.print (Fft.fwd2_parallel v)
Debug.print (Fft.fwd2 v == Fft.fwd2_parallel v)
```

`tsuzuri run Main.tz -O0` は、標準エラー出力に次を書き、終了コード 0 で終わります（標準出力は空）。`-O1`・`-O2`・`-O3` と `-O0 --backend fast` でも同じでした。

```text
Error axis 0 has no elements to transform
Error axis 1 has no elements to transform
false
```

期待する結果は、2 行目が 1 行目と同じ `Error axis 0 has no elements to transform`、3 行目が `true` です。根拠は次のとおりです。

- `std/Fft.tz:1544-1545`・`:1555-1556`: `fwd2_parallel` は「the same bits as `fwd2`」、`inv2_parallel` は「the same bits as `inv2`」。
- `docs/language.md:4809`: 「各線の計算は直列版と同じなので結果はビットまで同じで、スレッドのない WebAssembly では逐次に実行します」。
- `tsuzuri-docs` の `docs/stdlib/numeric/fft.md:200`: 「得られる結果は `fwd` / `fwd2` とビット単位で一致します」。
- `tests/fft.rs:684-694`: 並列版のエラー値を確かめるテストの名前が `parallel errors are the serial ones`。

2 つ以上の変換軸が空のときに `EmptyAxis` がどの軸を示すかを、直接定めた文はありません。上の文を変換後の値だけの説明と読むと、文書はこの入力について何も定めていないことになります。このチケットは、同じ関数の並列版だという位置づけと、既存のテストの名前に従い、直列版の順序を基準にします。

入力の形ごとの結果です。`Fft.Error` と `Tensor` は `Eq` を持つので、「一致」は 2 つの `Result` の `==` で調べました。

| 入力の形 | `fwd2`・`inv2` | `fwd2_parallel`・`inv2_parallel` | 一致 |
| --- | --- | --- | --- |
| `[0, 0]` | `EmptyAxis 0` | `EmptyAxis 1` | しない |
| `[3, 0, 0]`、`[0, 0, 0]` | `EmptyAxis 1` | `EmptyAxis 2` | しない |
| `[2, 3, 0, 0]` | `EmptyAxis 2` | `EmptyAxis 3` | しない |
| `[0, 4]` | `EmptyAxis 0` | `EmptyAxis 0` | する |
| `[4, 0]`、`[3, 0, 4]` | `EmptyAxis 1` | `EmptyAxis 1` | する |
| `[3, 4, 0]` | `EmptyAxis 2` | `EmptyAxis 2` | する |
| `[0, 2, 3]` | `Ok`、形 `[0, 2, 3]` | `Ok`、形 `[0, 2, 3]` | する |
| `[5]`、`[0]` | `InvalidAxis (-2, 1)` | `InvalidAxis (-2, 1)` | する |
| 階数 0 | `InvalidAxis (-2, 0)` | `InvalidAxis (-2, 0)` | する |

- この表は native の `-O0` で調べました。`[0, 0]`・`[3, 0, 0]`・`[0, 4]`・`[4, 0]`・`[0, 2, 3]` の一致と不一致は、native と wasm32 の `-O0`・`-O3` で同じです。
- 1 軸の `fwd_parallel`・`inv_parallel` は、階数 1 以上の空の形（上の表から `[5]` を除いたもの）で、`fwd`・`inv` と一致します。

既存のテスト `parallel errors are the serial ones` は、形 `[3, 0]`・`[0, 3]`・`[5]`・階数 0 だけを、期待するエラー値を書いて調べます。`tests/fixtures/fft/Main.tz` の `parallel_agrees` は空でない形だけを比べるので、どちらもこの不一致を検出しません。

### 形式モデルでの反例

Lean 4 の定理です。`fwd2Err` は `resolve_nd` のループを、`fwd2ParallelErr` は `parallel_2d` の検査を、階数 2 の形について書き写したものです。

```text
theorem fwd2_err_agree (rows cols : Int) (h : ¬ (rows = 0 ∧ cols = 0)) :
    fwd2Err rows cols = fwd2ParallelErr rows cols
theorem cex_fwd2_err_order :
    fwd2Err 0 0 = some (.emptyAxis 0) ∧ fwd2ParallelErr 0 0 = some (.emptyAxis 1)
```

F* の補題です。

```text
let cex_fwd2_err_order () : Lemma (fwd2_err 0 0 == Some 0 /\ fwd2_parallel_err 0 0 == Some 1)
```

2 つの軸の少なくとも一方が空でなければエラーが一致することを、両方のモデルで証明しました。

## 進め方

1. **`parallel_2d` の 2 つの検査を入れ替えます（`std/Fft.tz:1504-1505`）**。`rank < 2` の検査は先頭のままにします。

   ```text
       if rank < 2 then Result.Error (Error.InvalidAxis (-2, rank))
       elif shape[rank - 2] == 0 then Result.Error (Error.EmptyAxis (rank - 2))
       elif shape[rank - 1] == 0 then Result.Error (Error.EmptyAxis (rank - 1))
   ```

   `std/Fft.tz` を複製した利用者モジュールにこの変更を加えると、上の表の `[5]` と階数 0 を除く 10 個の形で、`fwd2`・`inv2`・`fwd`・`inv` の並列版と直列版がすべて一致しました（native、`-O0`）。`std/Fft.tz` 自体の変更とコンパイラの再ビルドは試していません。
2. **`tests/fft.rs` に回帰テストを足します（`suite_numeric` の `fft` モジュール）**。`parallel_transforms_give_the_bits_of_the_serial_ones` の `parallel errors are the serial ones` に、次の 2 つを足します。
   - 形 `[0, 0]` の `fwd2_parallel`・`inv2_parallel` が `EmptyAxis 0`、形 `[3, 0, 0]` では `EmptyAxis 1` を返す。
   - 上の表のすべての形で、`Fft.fwd2_parallel v == Fft.fwd2 v` と `Fft.inv2_parallel v == Fft.inv2 v` が成り立つ。
3. **`-O3` と wasm32 の検査を足します**。`tests/fft.rs` は `tsuzuri test` の既定（native の `-O0`）だけを実行するためです。`tests/fixtures/fft/Main.tz` の `error_codes` に、形 `[0, 0]` のテンソルを渡す `fwd2_parallel`（`which` が 8）と `inv2_parallel`（`which` が 9）を、最後の `else` の前に足します。`tests/fft-polynomial-cases.mjs:114` の `error_codes` には、入力 `[8]`・`[9]` と期待値 `100n`・`100n` を足します。
4. **文書に 1 文を足します**。`docs/language/05-control-and-expressions.md:1087` の並列版の項目に「エラーの値も直列版と同じです」と書き、`node scripts/gen-docs.mjs` で `docs/language.md` を作り直します。`tsuzuri-docs` の `docs/stdlib/numeric/fft.md:200` の段落にも同じ文を足します。

[GD52](GD52-fft-real-transforms-empty-axes.md) と [GD55](GD55-fft-huge-plan-length-and-real-transform-overflow.md) も `std/Fft.tz` と `tests/fft.rs` を変えますが、直す関数は `parallel_2d` と重なりません。マージの順序は問いません。

## 受け入れ条件

- [ ] 再現プログラムが、`-O0`・`-O3` と `-O0 --backend fast` で、標準エラー出力の 1 行目と 2 行目に `Error axis 0 has no elements to transform`、3 行目に `true` を書き、標準出力は空のまま終了コード 0 で終わる。
- [ ] 上の表のすべての形で、`Fft.fwd2_parallel v == Fft.fwd2 v` と `Fft.inv2_parallel v == Fft.inv2 v` が成り立つ。`fwd2`・`inv2` の列の値は変わらない。
- [ ] `cargo nextest run --locked --test suite_numeric fft::` が通る。
- [ ] `cargo build` の後の `node tests/features.mjs target/debug/tsuzuri fft` が、足した `error_codes` の 2 件を含めて通る。
- [ ] `target/debug/tsuzuri test --doc std --filter Fft` が通る。
- [ ] `node scripts/gen-docs.mjs --check` が通り、`tsuzuri-docs` で `node scripts/check-docs.mjs docs/stdlib/numeric/fft.md`（`TSUZURI_BIN` と `TSUZURI_REPO` を指定）が通る。

## 対象外

- 実数・エルミートの変換が長さ 0 の軸で 0 除算のトラップになることと、`c2r`・`h2r` が `InvalidLength (-2)` を返すこと（[GD52](GD52-fft-real-transforms-empty-axes.md)）。
- 計画の長さが大きいときの無限ループと、`r2c`・`c2r` の途中の値のオーバーフロー（[GD55](GD55-fft-huge-plan-length-and-real-transform-overflow.md)）。
- 2 つ以上の変換軸が空のときに、直列版の `fwd2`・`fwdn_with` などが報告する軸の選び方。今の値を変えません。
