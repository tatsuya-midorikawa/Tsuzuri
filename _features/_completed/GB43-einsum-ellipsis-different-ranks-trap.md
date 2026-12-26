# GB43: `Linalg.einsum "...i,...i->..."` に、`...` の軸の数が違うオペランドを渡すと、エラーではなくトラップになる

| 項目 | 内容 |
| --- | --- |
| ID | GB43 |
| 分類 | 不具合（誤ったトラップ。`...` を、オペランドの軸の数より多いラベルに置き換える） |
| 優先度 | P1（バッチと 1 つの行列やベクトルの縮約という、`...` の普通の使い方で、正しいプログラムが必ず止まる。`Result` では受け取れない。長さ 1 の軸を足して軸の数をそろえると避けられる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 関連 | NC08 |
| 親 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、`std/Linalg.tz` の複製に当てて試した。複製には、GB40・GB41・GB42 の修正も同時に当て、native と wasm32 の `-O0`・`-O3`、`--backend fast` で直ることを確かめた。`tests/linalg.rs` の native のテスト 4 つと `tests/polynomial.rs` のテスト 4 つのプログラムが、この複製で通った。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（文書に書いてある機能を動くようにするだけである） |
| 影響 | `Linalg.einsum`、`Linalg.einsum_complex`、`Linalg.einsum_path`。2 つ以上のオペランドが `...` を使い、`...` に当たる軸の数がそろっていないとき。native と wasm32 の `-O0`・`-O3`、`--backend fast` でトラップする |
| 主な影響ファイル | `std/Linalg.tz`（`expand_ellipsis`、`parse_einsum`）, `tests/linalg.rs`, `docs/language/05-control-and-expressions.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def show :: own Result<Tensor<i64>, Linalg.Error> -> string = \r ->
    match r with
    | Result.Ok t -> $"{Tensor.as_array (ref t)}"
    | Result.Error e -> $"error: {e}"

def main :: unit -> i32 = \() ->
    // 3 つの点（行）と、1 つの向きの内積
    let points = Tensor.of_array [3, 2] [1, 2, 3, 4, 5, 6]
    let row = Tensor.of_array [1, 2] [10, 1]
    let direction = Tensor.of_array [2] [10, 1]
    do! IO.puts $"[3, 2] [1, 2]: {show (Linalg.einsum "...i,...i->..." [Tensor.view (ref points), Tensor.view (ref row)])}"
    do! IO.puts $"[3, 2] [2]:    {show (Linalg.einsum "...i,...i->..." [Tensor.view (ref points), Tensor.view (ref direction)])}"
    0
```

- 実際の結果（既定、`-O0`、`-O3`、`--backend fast` で同じ。トラップの後に続く `E2005` の診断は省きました）:

```text
$ tsuzuri run Main.tz
[3, 2] [1, 2]: [12, 34, 56]
trap: index out of bounds at ./Main.tz:12:40
```

- 期待する結果と根拠: 2 行目も `[12, 34, 56]` です。長さ 1 の軸を書いた 1 行目と、`...` を使わない `"...i,i->..."` は、今もこの値を返します。
  - `docs/language/05-control-and-expressions.md` の「Linalg」: 「数学的・形状的な失敗はトラップではなく `Result<_, Linalg.Error>`（…）で返します。」と、「明示／暗黙／`...`／最適 2 項縮約木 `einsum_path` 対応の `einsum`・`einsum_complex` を提供します。」
  - `std/Linalg.tz` の `///`: 「(`np.einsum`), supporting explicit `->`, implicit output, `...` batch broadcasting」（1701〜1702 行）
  - `parse_einsum` 自身が、`...` の形を `Tensor.broadcast_shape` でブロードキャストします（1387 行）。この関数は、階数の違う形を右端でそろえます。

- 原因（行番号は HEAD `53d32133` の `std/Linalg.tz` のもの）: `parse_einsum` は、項の `...` をバッチ軸のラベル `-1000`、`-999`、… に置き換えます。1393 行は、どのオペランドの `...` も、ブロードキャストの結果の階数 `ell_rank` 個のラベルに置き換えます。そのオペランドが `...` に使う軸の数 `ell_len`（1377 行）が `ell_rank` より少ないと、ラベルの列が形より長くなります。
  上の例では、`direction` の形が `[2]` で軸が 1 本なのに、ラベルは `[-1000, i]` の 2 個です。ラベルの位置で形を読む `sh[ax]`（1408・1412 行）が範囲外になります。`...` の後に名前のあるラベルがない項では、`simplify_single_operand` の `sh0[ax]`（1533 行）が範囲外になります。どちらも境界検査が止めるので、範囲外のメモリは読みません。

- 同じ原因のほかの形: どれもトラップします。右の列は、直した後の値です。

| 呼び出し | 形 | 直した後の値 |
| --- | --- | --- |
| `einsum "...i,...i"`（暗黙の出力） | `[3, 2]` と `[2]` | `[12, 34, 56]` |
| `einsum "...i,...i->"`（`...` の軸も足す） | `[3, 2]` と `[2]` | `[102]` |
| `einsum "...,...->..."` | `[3, 2]` と `[]`（値は 2） | 2 倍した `[2, 4, 6, 8, 10, 12]` |
| `einsum "i...,i...->..."` | `[3, 2]` と `[3]`（値はすべて 1） | `[9, 12]` |
| `einsum "...ij,...jk->...ik"` | `[2, 2, 2]` と `[2, 2]` | `Linalg.matmul` と同じ値 |
| `einsum_path "...i,...i->..."` | `[3, 2]` と `[2]` | `[(0, 1)]` |
| `einsum_complex "...i,...i->..."` | `[2, 1]` と `[1]` | `Ok` |

- 見つけ方: `parse_einsum` と縮約を Lean 4 のモデルに写し、定義どおりの和と比べました。`...` を含む 2 項の 1,016,064 通りのうち 482,272 通りがトラップし、すべて `...` の軸の数が違う組です。軸の数がそろった組と、`...` のない 2・3 項と 1 項の式の 2,876,846 通りは、定義と一致しました。ラベルの位置が形に収まるのは軸の数がそろっているときだけであることの証明は、[GB43-appendix-model.md](GB43-appendix-model.md) にあります。
- 今のテストで見つからなかった理由: `tests/linalg.rs` に、`...` を使う `einsum` のテストがありません。

## 進め方

1. `...` を、そのオペランドの軸の数だけのラベルに、右端をそろえて置き換えます。
   - `expand_ellipsis`（1319 行）の引数を、`raw`、ブロードキャストの階数 `full`、置き換える個数 `own_rank` の 3 つにする。ラベルを `-1000 + (full - own_rank) + b`（`b` は 0 から `own_rank - 1`）にし、`out_len` を `raw.length - 1 + own_rank` にする。
   - 1393 行は、`own_rank` に `shapes[i].length - raw_in_arr[i].length + 1`（1377 行の `ell_len` と同じ値）を渡す。`...` のない項は、今と同じくそのまま返る。
   - 1427 行（出力の項）は、`own_rank` に `ell_rank` を渡す。暗黙の出力（1450 行）は変えない。

   片方のオペランドにないラベルを、縮約の関数（`contract_einsum_pair`）は、もう片方だけの軸として扱います。長さ 1 の軸を広げる処理（1530〜1539 行）もそのまま使えるので、ほかに変える場所はありません。

2. 回帰テストを `tests/linalg.rs` に足します。再現プログラムと表の値に加えて、オペランドの形を、先頭の側に長さ 1 の軸を足して軸の数をそろえた形と比べます。手順 1 の修正を複製で試すと、2 項の 8 種類の式と `...` の形 12 種類の組 1,152 通り（軸の数が違う 720 通りを含む）と、3 項の `"...ij,...jk,...k->...i"` の 1,728 通りのすべてで、形、値、エラーになるかどうかが一致しました。

3. 文書: `docs/language/05-control-and-expressions.md` の「Linalg」、`einsum` の `///`、`tsuzuri-docs` の「Linalg」の `einsum` の行に、「`...` に当たる軸の数は、オペランドごとに違ってよい。右端をそろえてブロードキャストされる」を足し、`node scripts/gen-docs.mjs` を実行します。

## 受け入れ条件

- [x] 再現プログラムが、`tsuzuri run` の既定、`-O0`、`-O3`、`--backend fast` で、2 行とも `[12, 34, 56]` を出力する。
- [x] 「同じ原因のほかの形」の表の呼び出しが、native と wasm32 の `-O0`・`-O3` で、右の列の値を返す。
- [x] `...` の形が `[]`、`[1]`、`[2]`、`[3]`、`[0]`、`[1, 2]`、`[2, 1]`、`[2, 2]`、`[3, 2]`、`[2, 3]`、`[1, 1]`、`[2, 1, 3]` のすべての組で、`"...ij,...jk->...ik"`、`"i...j,...j->i..."`、`"...ij,...jk->ik"`、`"...ii,...i->...i"` の結果が、長さ 1 の軸を足して軸の数をそろえた形の結果と一致する。
- [x] ブロードキャストできない組（`"...i,...i->..."` に `[3, 2]` と `[2, 2]`）は、今と同じ `InvalidEinsum` を返す。
- [x] `cargo nextest run --locked --test suite_numeric linalg::` が通る。

## 対象外

- `einsum_path` が、かけ算の回数が最小の順を選ばないこと。PR93 で扱う。

## 実装と検証（2026-12-26）

- 実装した内容（「進め方」1〜3）:
  - `std/Linalg.tz`: `expand_ellipsis` に `full_rank` と `own_rank` を渡すように変更し、`-1000 + (full_rank - own_rank) + b`（長さ `own_rank`）へ右端そろえで展開するようにした。入力項は `shapes[i].length - raw_in_arr[i].length + 1`、出力項は `ell_rank` を渡す。
  - `std/Linalg.tz` の `einsum` の `///` と `docs/language/05-control-and-expressions.md` の「Linalg」に、`...` の軸数がオペランドごとに異なってよく右端そろえでブロードキャストされる旨を追記した（`docs/language.md` の再生成は train 統合時に実施）。
  - `tests/linalg.rs`: `einsum_ellipsis_different_ranks` を追加（再現・表の全 7 行・`InvalidEinsum` を Native / Wasm32 の `-O0`・`-O3` で検証し、さらに `...` の形 12 種類の全 144 組 × 4 式で左端に長さ 1 の軸を足した形と一致検証）。
- 実行したコマンドと結果:
  - `cargo fmt --all -- --check`: 成功
  - `node scripts/slot.mjs -- cargo nextest run --locked --test suite_numeric linalg polynomial --no-fail-fast`: 15 passed, 0 failed（10.269s。`linalg::*` 10 件、`polynomial::*` 5 件すべて通過）
  - 再現プログラム（`target/debug/tsuzuri run` 既定・`-O0`・`-O3`・`--backend fast`）: 4 通りすべて 2 行とも `[12, 34, 56]`
- チケットから外れた判断: なし（`docs/language.md` と `scripts/gen-docs.mjs` はバッチ統合時の担当のため本コミットでは未更新）。なお `tests/linalg.rs` では、表の `i...,i...->...`（`[3, 2]` と `[3]`）で全要素 1 の場合（`[3, 3]`）と `[1, 2, 3, 4, 5, 6]` の場合（`[9, 12]`）の両方を厳密に検証した。
- 更新した文書: `docs/language/05-control-and-expressions.md`（`tsuzuri-docs` の `docs/stdlib/numeric/linalg.md` は別リポジトリで要同期）。
- 変更ファイル: `std/Linalg.tz`, `tests/linalg.rs`, `docs/language/05-control-and-expressions.md`, `_features/_completed/GB43-einsum-ellipsis-different-ranks-trap.md`, `_features/_completed/GB43-appendix-model.md`。
