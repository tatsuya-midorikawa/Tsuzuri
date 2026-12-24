# PR79: `Vec.push_n`・`Vec.resize`・`Vec.extend_within`・`HashMap.reserve_mut` が、必要な個数の 2 倍近い容量を確保し、WebAssembly では収まるはずの大きさでトラップする

| 項目 | 内容 |
| --- | --- |
| ID | PR79 |
| 分類 | 性能（メモリの使用量。標準ライブラリが、仕様と違う容量の規則を使う） |
| 優先度 | P3（値は正しい。確保する容量は必要な個数の 2 倍未満だが、既定の 16 MiB の wasm32 では、8.8 MB で足りる `Vec` を作れない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW26](PW26-wave26-p3-stdlib-collections-serde-regex-numerics-and-tensor.md) |
| 関連 | C16・C23・PR59・PR60 |
| 親 | [PW26](PW26-wave26-p3-stdlib-collections-serde-regex-numerics-and-tensor.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 で書いた容量の規則と実際の容量を比べて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、`main` の `5ff7a166` の複製に当て、容量とトラップの種類を確かめた。`suite_stdlib` の 380 個のテストが通った。リポジトリのテスト全体は実行していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。`push_n`・`resize`・`extend_within`・`HashMap.reserve_mut` の容量を仕様の規則に合わせ、`reserve` の規則は例外として仕様に書く。使うメモリが減る |
| 影響 | 1 回で 2 倍を超えて伸ばす `Vec.push_n`・`Vec.resize`・`Vec.extend_within`（周期の複製になる形）・`HashMap.reserve_mut`・`HashSet.reserve_mut`。native と wasm32 の全最適化レベルと `--backend fast` |
| 主な影響ファイル | `std/Vec.tz`（`resize`、`extend_within`、`push_n`）, `std/HashMap.tz`（`reserve_mut`）, `tests/fixtures/vec_dotnet/Main.tz`, `docs/language/05-control-and-expressions.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
// 長さと容量が 3 の Vec に、10 個分の容量を足す。必要な個数は 13
def full :: unit -> Vec<i64> = \_ -> Vec.of_array [1, 2, 3]

def main :: unit -> i32 = \_ ->
    let more = new [i64] (10, \i -> i)
    let grow = full () |> Vec.grow 13 |> Vec.cap
    let add_range = full () |> Vec.add_range (ref more) |> Vec.cap
    let push_n = full () |> Vec.push_n 10 0 |> Vec.cap
    let resize = full () |> Vec.resize 13 0 |> Vec.cap
    let extend_within = full () |> Vec.extend_within 0 10 |> Vec.cap
    let reserve = full () |> Vec.reserve 10 |> Vec.cap
    do! IO.puts $"grow {grow}, add_range {add_range}"
    do! IO.puts $"push_n {push_n}, resize {resize}, extend_within {extend_within}, reserve {reserve}"
    0
```

- 実際の結果: `tsuzuri run` の既定・`-O0`・`-O3`・`--backend fast` で同じです。

```text
$ tsuzuri run Main.tz
grow 13, add_range 13
push_n 24, resize 24, extend_within 24, reserve 24
```

1,000 個の `Vec` に 100,000 個を足すと、`push_n`・`resize`・`extend_within` の容量は 128,000、`grow` は 101,000 です。空の `HashMap<i64, i64>` に `HashMap.reserve_mut 1100` を呼ぶと、
`--allocator counting` の `Alloc.since` の `bytes` は 57,344 で、`HashMap.with_cap 1100` の 34,592 より多くなります。

次の `fill 1100000` は 8,800,000 バイトで足りますが、容量が 2,097,152 個（16 MiB）になるので、wasm32 の `-O0` と `-O3` でトラップします。native では 1100007 を返します。
`Vec.grow n` の後に `Vec.push_mut` を `n` 回呼ぶ形に変えると、wasm32 でも 1100007 を返します。

```text
export def fill :: i64 -> i64 = \n ->
    let v: Vec<i64> = Vec.empty() |> Vec.push_n n 7
    Vec.len (ref v) + v[n - 1]
```

- 期待する結果と根拠: 4 つの関数の容量も 13 になるはずです。`docs/language/05-control-and-expressions.md` の「Vec」は、「内部バッファの容量は .NET の `List<T>` と同じ規則（空なら 4、以降は 2 倍、足りなければ必要な個数）で増え」と書いています。
  この規則の例外は、仕様にはありません。`Vec.reserve` と `Vec.reserve_mut` が必要な個数に届くまで 2 倍にすることは、`docs/architecture/03-frontend-and-types.md` の「共有配列ビュー」（「`reserve` は従来どおり、必要な個数に届くまで 2 倍にします」）、
  `std/Vec.tz:92` のコメント、`tsuzuri-docs/docs/stdlib/collections/vec.md` の「容量の拡張規則」が書いています。`push_n`・`resize`・`extend_within`・`HashMap.reserve_mut` が同じ規則を使うことは、どこにも書いてありません。

- 原因（行番号は HEAD `53d32133` のもの）: 容量の規則は 2 つあります。`src/llvm_bulk.rs` の `grow_vector`（1792 行）は仕様の規則（`max(容量の 2 倍, 必要な個数)`。空なら `max(4, 必要な個数)`）で、`reserve_vector`（1742 行）は、必要な個数に届くまで 2 倍にするループです。
  必要な個数が分かっているのに `reserve_vector` の側（`Vec.reserve_mut`）を呼ぶ箇所が、次の 4 つです。`HashSet.reserve_mut` は `HashMap.reserve_mut` を呼びます。
  - `std/Vec.tz:210`（`resize`）、`std/Vec.tz:303`（`extend_within` で、複製する範囲が末尾を越える形）、`std/Vec.tz:328`（`push_n`）
  - `std/HashMap.tz:670`（`reserve_mut`）

- 見つけ方: 仕様の規則と `reserve_vector` の規則を Lean 4 で書き、`Vec` の操作 3 回の列をすべて実際のプログラムの容量と比べました。仕様の規則と違ったのは、容量を予約する操作だけです。実装の規則を写すだけのモデルなので、付録は付けません。

## 決定事項

- **D1**（既定案）: `Vec.reserve`・`Vec.reserve_mut` の規則は変えず、仕様に例外として書きます。上の 4 か所は、仕様の規則（`Vec.grow_mut`）に変えます。`Vec.insert_range_seq` は、1 個ずつの挿入と同じ容量にするために `Vec.reserve` を使う（`std/Vec.tz` のコメント）ので、変えません。
- **D2**: `reserve_vector` を `grow_vector` の規則に変え、規則を 1 つにします。仕様の文は今のままで正しくなりますが、文書に書いた `reserve` の容量（`Vec.reserve_mut 5` の例の 8）が 7 に変わり、`insert_range_seq` に別の実装が要ります。定数の評価器の `vec_reserve_capacity`（`src/const_machine.rs:3268`）も変えます。

## 進め方

1. 4 か所の `Vec.reserve_mut` を、全体の個数を渡す `Vec.grow_mut` に変えます。
   - `resize`: `Vec.grow_mut length (ref mut owned)`
   - `extend_within`・`push_n`: 次の補助関数で `grow_by_mut count (ref mut owned)`
   - `HashMap.reserve_mut`: `Vec.grow_mut needed (ref mut map.entries)`（`needed` は、直前の `assert` で上限を確かめてある）

   ```text
   private def grow_by_mut :: own i64 -> ref mut Vec<'a> -> unit = \count values ->
       let length = Vec.len values
       if count > 9223372036854775807 - length then Vec.reserve_mut count values
       else Vec.grow_mut (length + count) values
   ```

   合計が `i64` を超えるときは `Vec.reserve_mut` を呼び、今と同じ kind 4（`allocation size overflow`）でトラップさせます。`Vec.grow_mut (length + count)` と直接書くと、合計が負に折り返し、`Vec.grow_mut` の `assert (capacity >= 0)` に当たって、種類が kind 0（`assertion failed`）に変わります。
   トラップの種類は、`--trap-mode return` の `tsuzuri_trap_info` でホストから見えます。

   `Vec.grow_mut` も容量が足りないときは 2 倍以上にするので、`push_n 1` を繰り返す形の償却計算量は変わりません。
2. `docs/language/05-control-and-expressions.md` の「Vec」の容量の文に、`reserve`・`reserve_mut`・`insert_range_seq` は必要な個数に届くまで 2 倍にすると書き足し、`node scripts/gen-docs.mjs` を実行します。
   `tsuzuri-docs/docs/stdlib/collections/vec.md` の「容量の拡張規則」の表では、「一括要求反映」の行に `push_n`・`resize`・`extend_within` を足します。
3. 回帰テストを `tests/fixtures/vec_dotnet/Main.tz` の `ensure_capacity, add_range, insert_range and insert grow by the same rule` の隣に足します。長さ 3 の `Vec` に 1 個と 10 個を足した `push_n`・`resize`・`extend_within` の容量が、6 と 13 になることを確かめます。トラップの種類は、`--trap-mode return` で書き出した関数を C から呼んで確かめます。

## 受け入れ条件

- [ ] `Main.tz` を既定・`-O0`・`-O3`・`--backend fast` で実行すると、2 行目が `push_n 13, resize 13, extend_within 13, reserve 24` になる。
- [ ] `fill 1100000` が、native と、既定のメモリ上限の wasm32 の `-O0`・`-O3` で 1100007 を返す。
- [ ] 空の `HashMap<i64, i64>` への `HashMap.reserve_mut 1100` の `Alloc.since` の `bytes` が、`HashMap.with_cap 1100` と同じになる。
- [ ] 空の `Vec` に `Vec.push_n 1 0` を 1,000 回繰り返すと、容量は 1,024 になる（2 倍の規則が残る）。
- [ ] `--trap-mode return` で書き出した関数の中の `Vec.of_array [1i64] |> Vec.push_n n 0`、`Vec.of_array [1i64, 2] |> Vec.extend_within 0 n`、`Vec.of_array [1i64] |> Vec.resize n 0` が、`n` が 9223372036854775807 のとき、今と同じく kind 4（`allocation size overflow`）でトラップする（`-O0` と `-O3`）。
- [ ] `cargo nextest run --locked --test suite_stdlib` が通る。

## 対象外

- 1 個ずつの `Vec.push` で伸ばした `Vec` が、wasm32 で 16 MiB を使い切ること。仕様の 2 倍の規則どおりなので変えない。
