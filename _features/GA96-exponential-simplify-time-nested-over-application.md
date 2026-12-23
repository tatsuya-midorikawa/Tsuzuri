# GA96: 関数を返す関数の呼び出しを引数の中に重ねると、既定の設定のビルド時間が 1 段ごとに 2 倍になる

| 項目 | 内容 |
| --- | --- |
| ID | GA96 |
| 分類 | 不具合（コンパイル時間。簡約器が、書き換え済みの引数を捨てて、もう一度書き換える） |
| 優先度 | P3（捕捉のあるラムダを `own` で受け取って 2 回使い、関数を返す関数を、18 段以上重ねて呼ぶコードに限られる。22 段で CPU 時間 11 秒、40 段では 50 秒でも終わらない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | PR70・GA70 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（出力するコードを変えずに、同じ計算の繰り返しを除く修正である） |
| 影響 | 型付き AST の簡約（PR70）が動く `-O1`〜`-O3`（既定を含む）の `run`・`build` のコンパイル時間。結果の値は正しい |
| 主な影響ファイル | `src/llvm_simplify.rs`（`rewrite_call`、`rewrite_pipe`、`apply_known_call`）, `tests/simplify.rs`, `tests/fixtures/simplify/Main.tz`, `tests/features.mjs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム: `stage` は関数を返し、呼び出しは残りの引数 1 個も同時に渡します。次は 3 段で、`9` を表示します。

```text
def pick :: (i64 -> i64) -> i64 = \f -> f 1

def stage :: own (i64 -> i64) -> i64 -> (i64 -> i64) = \f start ->
    let offset = pick f + pick f + start
    \z -> z + offset

def main :: Array<string> -> i32 = \args ->
    let k = args.length
    do! IO.puts $"{stage (\y -> y + k) (stage (\y -> y + k) (stage (\y -> y + k) (k) 0) 1) 2}"
    0
```

  `n` 段の式は、`e` を `k` から始めて、`i` が 0 から `n - 1` まで `e = stage (\y -> y + k) (e) i` を繰り返すと作れます。22 段は `275`、40 段は `860` になります。

- 実際の結果: `tsuzuri build Main.tz --emit llvm -O1 -o main.ll` のユーザー CPU 時間（秒）です。既定と `TSUZURI_SIMPLIFY=off` の差は、段が 1 つ増えるごとに約 2 倍になります。「進め方」1 の列だけは、最適化の弱い開発用のビルド（`cargo build`）のコンパイラの値です。

| 段 | 既定 | `TSUZURI_SIMPLIFY=off` | 「進め方」1 の修正 |
| --- | --- | --- | --- |
| 14 | 0.45 | 0.40 | 0.62〜0.65 |
| 18 | 1.04 | 0.38 | 0.62〜0.65 |
| 20 | 2.85 | 0.37 | 0.62〜0.65 |
| 22 | 10.86 | 0.37 | 0.62〜0.65 |
| 40 | 50 秒の上限で打ち切り | 0.39 | 0.62〜0.65 |

  `tsuzuri check` は 40 段でも 0.1 秒で終わり、`tsuzuri run -O0` は正しい値を表示します。

- 同じ原因のほかの形: 引数に `e` をパイプで重ねる `i |> stage (\y -> y + k) (e)` と、関数を返す関数を返す関数の呼び出しも、20 段でどちらも 3.0 秒かかります。最後の引数（`stage f 0 (e)`）か、パイプの左辺（`(e) |> stage f 0`）に重ねると、20 段で 0.4 秒のままです。

- 期待する結果と根拠: 呼び出しの数に比例する時間で終わるはずです。`docs/architecture/04-ownership-and-lowering.md` の「継続の特殊化」は、簡約器に深さとノード数の上限を置き、「上限超過時は当該関数の書き換えをその時点で停止し、エラーにしません。」と書いています。この繰り返しは式を深くも大きくもしないので、どちらの上限にも当たりません。

- 原因（行番号は HEAD `53d32133` のもの）: `src/llvm_simplify.rs` の `apply_known_call` は、関数を返す関数の呼び出しを、`stage f start`（引数がそろった呼び出し）と残りの引数に分け、先に `f` と `start` を書き換えます（2374〜2377 行）。次に `inline_call` で展開を試みますが、捕捉のあるクロージャを、呼ばずに 2 回以上使う関数は展開しないので（3106〜3112 行）、`None` が返ります。2410 行の `?` は、この `None` で `apply_known_call` 全体を終わらせ、書き換え済みの引数を捨てます。呼び出し元の `rewrite_call` は、元の引数をもう一度書き換えます（2174〜2183 行）。引数の中の呼び出しも同じことを繰り返すので、`n` 段で 2 の `n` 乗回になります。
  引数がちょうどそろう呼び出しの枝は、`None` のときに書き換え済みの引数から呼び出しを組み立てるので（2508〜2536 行）、この問題はありません。

- 見つけ方: 簡約器の規則を Lean 4 で書き、引数に穴を 1 つ置いた呼び出しと `match` の式を列挙しました。穴に、同じ式か、2 つの式を交互に入れて 9〜10 段まで重ね、`rewrite` の呼び出し回数を数えました。呼び出し先の本体が 2 ノード以下の 2,964 通りでは 6 通り、3 ノード以下の 344 通り（同じ式の繰り返しだけ）では 2 通りが、1 段ごとに 2 倍になり、どれもこの枝を通る形でした。原因は 1 か所の `?` なので、付録は付けません。

## 進め方

1. 展開を断られた `apply_known_call` が、書き換え済みの引数を呼び出し元へ返すようにします。
   - `apply_known_call` に `done: &mut Vec<TypedExpr>` を足します。2383 行の `inline_call` には `sat_args.clone()` を渡し、`None` が返ったら、`done` に `sat_args` を入れてから `None` を返します。`is_pipe` のときは、`rest_prepared` も書き換え済みなので、最後の要素（パイプの左辺）を除いて `done` に続けます。
   - `rewrite_call` の 2174〜2183 行と `rewrite_pipe` の 2242〜2251 行は、引数を前から順に `done` から取り、`done` にない残りの引数だけを `rewrite` に渡します。

   組み立てる式は今と同じで、式を書き換える回数だけが減ります。14・18・20・22 段の IR と、`examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` のうち `-O3 --emit llvm` だけを付けてビルドできる 291 個の IR は、修正の前後で 1 バイトも変わりませんでした。

   `None` のときに、引数がちょうどそろう枝（2508〜2536 行）と同じように `Call` を組み立てて先へ進む直し方は使えません。パイプの左辺が `$pipe` に束縛されるようになり、今は動く次の関数で、コンパイラが `src/llvm/emitter_expr.rs` の 3220 行のパニックで終わります（GA70 の経路 3 と同じパニックです）。

```text
def pick :: (i64 -> i64) -> i64 = \f -> f 1

def twice :: own (i64 -> i64) -> (ref string -> i64) = \f ->
    let offset = pick f + pick f
    \text -> text.length + offset

// by_pipe 4 = 18
export def by_pipe :: i64 -> i64 = \k ->
    let size = String.repeat k "ab" |> twice (\y -> y + k)
    size
```

2. 回帰テストを足します。
   - `tests/simplify.rs`: 40 段の式を組み立て、`emit_simplified` が終わることを確かめる。直す前は終わらず、CI の `nextest` が 15 分で止める。時間の上限はテストに書かない。
   - `tests/fixtures/simplify/Main.tz` と `tests/features.mjs` の `simplify`: `by_pipe` を足す。

## 受け入れ条件

- [ ] 40 段の `Main.tz` を、`tsuzuri build --emit llvm -O1` が、`TSUZURI_SIMPLIFY=off` を付けたときの 2 倍以内の時間でコンパイルする（手元で測る。CI の条件にはしない）。
- [ ] 3 段・22 段・40 段の `Main.tz` が、`tsuzuri run` の既定と `-O0` で、`9`・`275`・`860` を表示する。
- [ ] `by_pipe 4` が、native と wasm32 の `-O0`・`-O3` で `18` を返す（`node tests/features.mjs target/debug/tsuzuri simplify`）。
- [ ] 40 段のテストを含めて、`cargo nextest run --locked --test suite_codegen simplify::` が通る。
- [ ] 関数を返す関数の展開が残る: `by_pipe` を足す前の `tests/fixtures/simplify/Main.tz`（`over_applied_fn` を含む）の `-O3 --emit llvm` の出力が、修正の前後で 1 バイトも変わらない。

## 対象外

- 展開を断る条件（3106〜3112 行）を変えること。
- 展開できるかどうかを調べる前に、呼び出し先の関数全体を複製する処理（2301 行）の時間。
