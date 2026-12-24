# GB68: `Tensor.correlate` の `Same` で、第 1 引数が短くて長さが偶数のとき、結果が 1 つずれた範囲になる

| 項目 | 内容 |
| --- | --- |
| ID | GB68 |
| 分類 | 不具合（誤った結果。切り出す位置の誤り） |
| 優先度 | P3（値は正しく、切り出す範囲だけが 1 つずれる。`Same` で、第 1 引数が短く、長さが偶数のときだけ起きる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW26](../_perfs/PW26-wave26-p3-stdlib-collections-serde-regex-numerics-and-tensor.md) |
| 関連 | NC07 |
| 親 | [PW26](../_perfs/PW26-wave26-p3-stdlib-collections-serde-regex-numerics-and-tensor.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルと小さい入力の列挙で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（説明が挙げる `np.correlate` の規則に合わせる修正） |
| 影響 | `Tensor.correlate Tensor.ConvolveMode.Same` に、長さが偶数で、第 2 引数より短い第 1 引数を渡すプログラム。native の `-O0`・`-O3`・`--backend fast` と wasm32 の `-O0`・`-O3` で同じ結果になる |
| 主な影響ファイル | `std/tensor/06-cumulative-and-statistics.part`（`correlate`、`convolve_raw`）, `std/Tensor.tz`（`std/tensor/` から自動生成される）, `tests/tensor_stats.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）: `[2, 3]` と `[1, 100, 10000]` の相互相関を、両方の順で計算します。

```text
def show :: string -> own Tensor.ConvolveMode -> unit = \name mode ->
    let short = Tensor.of_array [2] [2, 3]
    let long = Tensor.of_array [3] [1, 100, 10000]
    let a = Tensor.to_array (Tensor.correlate mode (Tensor.view (ref short)) (Tensor.view (ref long)))
    let b = Tensor.to_array (Tensor.correlate mode (Tensor.view (ref long)) (Tensor.view (ref short)))
    do! IO.puts $"{name}: short long {a}, long short {b}"

def main :: unit -> i32 = \() ->
    show "Full" Tensor.ConvolveMode.Full
    show "Same" Tensor.ConvolveMode.Same
    show "Valid" Tensor.ConvolveMode.Valid
    0
```

- 実際の結果:

```text
$ tsuzuri run Main.tz
Full: short long [20000, 30200, 302, 3], long short [3, 302, 30200, 20000]
Same: short long [20000, 30200, 302], long short [3, 302, 30200]
Valid: short long [30200, 302], long short [302, 30200]
```

- 期待する結果と根拠: `Same` の `short long` は `[30200, 302, 3]` になるはずです。
  - `correlate` の説明（`std/tensor/06-cumulative-and-statistics.part` 216 行）は「Discrete 1-D cross-correlation of non-empty 1-D tensors `left` and `right` (`np.correlate`).」です。`Same` がどこを切り出すかは、言語仕様にも `tsuzuri-docs` にもないので、`np.correlate` の規則が基準になります。
  - `np.correlate` は、第 1 引数が短いとき、引数を入れ替えて計算し、結果を逆順にします（NumPy の実装の規則。NumPy を実行した比較はしていない）。
  - 実数の相互相関は、引数を入れ替えると逆順になります。上の `Full` と `Valid` はこの関係を満たし、`Same` だけが満たしません。

- 原因（行番号は HEAD `53d32133` のもの）: `correlate`（223 行）は、第 2 引数を反転して `convolve_raw` に渡します。`convolve_raw` の `Same` は、どちらが短くても、`Full` の結果の `(min_mn - 1) / 2` 番目（194 行）から切り出します。畳み込みは引数を入れ替えても同じ列なので、これで正しく動きます。相互相関は逆順になるので、第 1 引数が短いときの開始位置は `min_mn / 2` です。2 つの位置が違うのは、`min_mn` が偶数のときだけです。

- 見つけ方: 長さ 1〜6 のすべての組と 3 つのモードの 108 通りを、`np.correlate` の規則と比べました。違うのは `Same` の 2×3・2×4・2×5・2×6・4×5・4×6（第 1 引数×第 2 引数の長さ）の 6 通りだけです。`convolve` は 108 通りとも正しい結果です。モデルは [GB68-appendix-model.md](GB68-appendix-model.md) にあります。

## 進め方

1. `convolve_raw` の `Same` の開始位置を、呼び出し側から決められるようにします。`convolve` は今の `(min_mn - 1) / 2`、`correlate` は、`left` が `right` より短いときだけ `left` の長さの半分（切り捨て）、それ以外は今の値を渡します。結果を逆順にする必要はありません（付録の `start_of_reversed`）。
2. `correlate` の説明に、`Same` は長い方の長さの結果を返し、引数を入れ替えると逆順になることを書きます。`node scripts/gen-docs.mjs` で `std/Tensor.tz` を作り直します。
3. `tests/tensor_stats.rs` の `cumulative_diff_convolve_interp`（197〜199 行の後）に、再現プログラムの `Same` の 2 通りと、長さ 2×4・4×5 の `Same` が、引数を入れ替えた結果の逆順と等しい確認を足します。

## 受け入れ条件

- [ ] 再現プログラムの `Same` の行が、`-O0`・`-O3`・`--backend fast` で `short long [30200, 302, 3], long short [3, 302, 30200]` になり、`Full` と `Valid` の行は変わらない
- [ ] 長さ 1〜6 のすべての組で、`correlate Same a v` が、`correlate Same v a` の逆順と等しい（同じ長さで偶数の組を除く。今と同じ `(min_mn - 1) / 2` を使うため）
- [ ] `cargo nextest run --locked --test suite_numeric tensor_stats::` が、既存の `convolve`・`correlate` の期待値を変えずに通る

## 対象外

- `convolve` の `Same`。引数を入れ替えても結果は変わらず、列挙した範囲で正しい。
