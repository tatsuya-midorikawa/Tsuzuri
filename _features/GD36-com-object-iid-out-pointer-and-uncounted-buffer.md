# GD36: `Com.object` が、IID の重なり、失敗したときの出力ポインター、長さのないバッファの 3 つで、COM の約束と違う動きを診断なしにする

| 項目 | 内容 |
| --- | --- |
| ID | GD36 |
| 分類 | 不具合（COM オブジェクトの実装。検査の不足と、thunk の早期の戻り） |
| 優先度 | P3（A は GUID を写し間違えた宣言、B は NULL を渡すホスト、C は長さを渡さない宣言でだけ起きる。正しい宣言と正しいホストだけなら起きない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | W25・W26・W27 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（`QueryInterface` の表と、メソッドの引数の NULL の組み合わせを列挙して実行し、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。`@count(k, none)` のバッファを持つメソッドを、`Com.object` で実装できないようにする |
| 影響 | `Com.object` を使うネイティブのプログラム。`-O0` と `-O3` |
| 主な影響ファイル | `src/check/ffi_objc_com.rs`（`Builtin::ComObject` の検査）, `src/llvm_com.rs`（`emit_com_object_classes`）, `crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs`, `tests/com_objects.rs`, `tests/com_objects.mjs`, `docs/language/01-overview-and-declarations.md` |
| 再現 | 「現状」を参照 |

## 現状

根拠の文は、すべて `docs/language/01-overview-and-declarations.md` の「COM オブジェクトの実装（W26）」のもの、行番号は HEAD `53d32133` のものです。モデルは使っていないので、付録はありません。

### A. 同じ IID を持つ 2 つのインターフェースを、1 つのオブジェクトに実装できる

```text
extern interface IA : Com.IUnknown "11111111-1111-1111-1111-111111111111" {
    a :: unit -> i32
}
extern interface IB : Com.IUnknown "11111111-1111-1111-1111-111111111111" {
    b :: unit -> i32
    c :: unit -> i32
}
def fa :: ref IA -> i64 -> i32 = \_self _token -> 1i32
def fb :: ref IB -> i64 -> i32 = \_self _token -> 2i32
def fc :: ref IB -> i64 -> i32 = \_self _token -> 3i32
def main :: unit -> i32 = \() ->
    let object: IA = Com.object 7 (IA.Methods { a: FnPtr.of fa }, IB.Methods { b: FnPtr.of fb, c: FnPtr.of fc })
    let found: Result<IB, i32> = Com.cast (ref object)
    match found with
    | Ok other -> do! IO.puts $"b = {IB.b (ref other)}"
    | Error code -> do! IO.puts $"error {code}"
    0
```

- 実際の結果: 診断はなく、`b = 1` を表示します（`IA.a` が呼ばれる）。`IB.b` を `IB.c` に変えると、`IA` の vtable の外を読む未定義の動作になります。`-O0` では不定の値を表示した実行と SIGSEGV で終わった実行があり、`-O3` では SIGTRAP で終わりました。2 つ目のインターフェースの IID を `Com.IUnknown` の `00000000-0000-0000-c000-000000000046` にした形でも、`b = 1` を表示します。
- 期待する結果: `Com.object` の位置の `E1008`。「同一インターフェースの重複は `E1008` `com_duplicate_interface`、一方の継承祖先が他方に含まれる冗長指定は `E1008` `com_redundant_interface`」とあり、COM ではインターフェースの同一性を IID が決めます。
- 原因: `src/check/ffi_objc_com.rs` の 3250〜3273 行は、インターフェースの名前だけを比べます。`src/llvm_com.rs` の 273〜283 行は、`QueryInterface` の表を作るときに、`seen_iids` にある IID の 2 つ目を黙って捨てます。

### B. NULL の引数で `E_POINTER` を返すとき、出力のインターフェースポインターに NULL を書かない

- 再現: `@c_layout record P { x: i32 }` と、メソッド `b :: ref P -> Result<IB, i32>` を持つオブジェクトを作ります。C のホストが、`IB *out = (void *)16;` のように古い値の入った変数を渡し、`ref P` の引数に NULL を渡します。
- 実際の結果: 戻り値は `-2147467261`（`E_POINTER`）で、`out` は `0x10` のままです。実装が `Error -9` を返したときは、`out` は NULL になります。
- 期待する結果: `out` が NULL になります。COM は、失敗したメソッドが `[out]` のインターフェースポインターを NULL にすることを求めます。`QueryInterface` は「`ppv` 非 NULL なら先に `*ppv = NULL` を設定」と書かれていて、そのとおりに動きます。この検査については、文書に記述がありません。
- 原因: `src/llvm_com.rs` の thunk は、NULL の検査に失敗すると `ret_ep` で `E_POINTER` を返します（739 行）。`out` に NULL を書くのは、その後に呼ぶラッパーです（`src/llvm_abi.rs:1349`〜1358）。`%com_out` の検査も最後にあります。`@count` 付きのバッファが NULL のときと、長さが負のときも、同じ `ret_ep` を通ります。

### C. `@count(k, none)` のバッファが、いつも空のスライスで届く

```text
extern interface IWriter : Com.IUnknown "11111111-1111-1111-1111-111111111111" {
    @count(1, none)
    write :: ref [i32] -> i32
}
def write_impl :: ref IWriter -> i64 -> ref [i32] -> i32 = \_self _token values -> values.length as i32
def main :: unit -> i32 = \() ->
    let writer: IWriter = Com.object 1 (IWriter.Methods { write: FnPtr.of write_impl })
    IWriter.write (ref writer) (ref [5i32, 6i32])
```

- 実際の結果: 終了コードは 0 です（`values.length` が 0）。C のホストから呼んでも同じです。`ref mut [i32]` のバッファに書いた値は、ホストに戻りません。診断はありません。
- 期待する結果: 長さが分からないことが、コンパイル時に分かります。「数値バッファと可変借用の引数」の「`none` は長さの引数を渡しません（ポインターだけ）」は、プログラムからホストを呼ぶ向きの規則です。ホストから呼ばれる向きについては、文書に記述がありません。
- 原因: `src/llvm_com.rs:490` の `Some(crate::syntax::CountLength::None) => "0".to_owned()` が、長さを 0 と決めています。`tsuzuri bindgen --winmd` も、長さの引数がポインターの直後にないメソッドに `none` を書きます（`src/bindgen_winmd.rs:2840` と 2861。コードを読んだだけで、実行しては確かめていません）。

## 進め方

1. A: 3250 行からの検査に、「すべての引数の継承の連鎖（`Com.IUnknown` を含む）を通して、名前が違って IID が同じインターフェースがあれば `E1008` `com_duplicate_interface`」を足します。`QueryInterface` の表は `Com.IUnknown` の IID から始まるので、利用者のインターフェースが同じ IID を持つ形も拒否します。名前が同じ祖先（2 つの引数に共通の基底）は受理します。文面には 2 つの名前と IID を入れます。1 つのオブジェクトに入れない限り、同じ IID の宣言が複数あることは、手書きと生成物の併用で起きるので、今と同じに受理します。
2. B: `slot.com_out` があるとき、`%com_out` の検査を `null_checks` の先頭に移し、NULL でないことが分かった直後に `store ptr null, ptr %com_out` を出力します。`%com_out` 自体が NULL のときは、今と同じ `E_POINTER` です。結果が `Result<ZString, i32>` のメソッドは `Com.object` で実装できない（`E1008`）ので、`%com_out` の先はいつもインターフェースポインターで、NULL を書いても別の型の値を壊しません。
3. C: D1 に従い、`Com.object` に渡すインターフェースのスロットの `counts` に `CountLength::None` があれば、新しい種類の `E1008`（`com_uncounted_buffer`）にします。文面で、引数を `i64`（アドレス）と宣言したインターフェースを使うように案内します。宣言だけのときと、プログラムから呼ぶだけのときは、今と同じに受理します。`src/llvm_com.rs:490` は `unreachable!` にします。
4. 文書の「COM オブジェクトの実装（W26）」に 3 つの規則を足し、`node scripts/gen-docs.mjs` を実行します。
5. 回帰テストを足します。`tests/com_objects.rs` に A と C の拒否と、受理される形を、`tests/com_objects.mjs` の C のホストに B の 3 つの形（NULL のレコード、NULL のバッファ、負の長さ）を入れます。

1〜3 の修正を試すと、A と C の再現プログラムは期待する `E1008` になり、B の 3 つの形は `-O0` と `-O3` で `out` が NULL になりました。共通の基底を持つ 2 つのインターフェース、同じ IID を別々のオブジェクトに実装した形、`@count(1, none)` のメソッドを呼ぶだけの形の結果は変わらず、`tests/com_objects.mjs` も通りました。

## 決定事項

- **D1**（既定案）: `@count(k, none)` のバッファを持つメソッドを、`Com.object` で実装できないようにします。空のスライスは、どのホストに対しても誤った値だからです。引数を `i64` にした宣言なら、実装はアドレスを受け取れます（動くことを確かめました）。
  - 別の案は、空のスライスで届くことを文書に書き、今の動きを残すことです。`bindgen --winmd` の生成物を手で直さずに実装できますが、そのメソッドが呼ばれたときに、データがないのか、長さが分からないのかを区別できません。

## 受け入れ条件

- [ ] A: 再現プログラムと、2 つ目の IID を `Com.IUnknown` のものにした形が、`Com.object` の位置の `E1008`（`com_duplicate_interface`）になる。
- [ ] A: 同じ IID の 2 つを別々のオブジェクトに実装したプログラムと、共通の基底を持つ 2 つを 1 つのオブジェクトに実装したプログラムは、今と同じに動く。
- [ ] B: NULL のレコード、NULL のバッファ（長さ 1）、負の長さのどれでも、戻り値が `E_POINTER` で、`out` が NULL になる（`-O0` と `-O3`）。`out` に NULL を渡すと `E_POINTER` を返す。
- [ ] C: 再現プログラムが `E1008`（`com_uncounted_buffer`）になる。`@count(1, none)` のメソッドを持つインターフェースを宣言して呼ぶだけのプログラムは、今と同じに受理される。
- [ ] `@count(1, i32)` のバッファと、出力ポインターを持つ今の fixture（`tests/fixtures/com_objects/Main.tz`）が、同じ結果で通る。
- [ ] `cargo nextest run --locked --test suite_ffi com_` と `node tests/com_objects.mjs target/debug/tsuzuri` が通る。

## 対象外

- ホストが渡した長さと、実際のバッファの大きさの食い違い。
- `none` のバッファの長さを、ほかの引数から求める仕組み。
