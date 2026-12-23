# PR85: 値を破棄する場所ごとに、型の木全体の解放コードが展開され、0.7 KB のプログラムのビルドに 87 秒かかることがある

| 項目 | 内容 |
| --- | --- |
| ID | PR85 |
| 分類 | 性能（コンパイル時間と生成コードの大きさ。型ごとの解放関数がない） |
| 優先度 | P2（`Vec` を入れ子にしたふつうのレコードを `own` で受け取る関数が増えるたびに、ビルドが遅くなる。生成したプログラムの値は正しい） |
| 規模 | M |
| 依存 | –（PR86 を先に直すと、「進め方」1 の重みを同じ仕組みで記憶できる） |
| 後続 | [PW14](PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | A04・PM18・PB15・PB45・PR62 |
| 親 | [PW14](PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（型の入れ子の深さと、破棄する関数の数を変えてビルドを測って見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64、LLVM 23.1.8。修正は試していない） |
| 承認 | 不要（値、解放の順序、受理するプログラムは変わらない） |
| 影響 | 所有値を含むレコード・タプル・ユニオン・配列・`Vec` を破棄するか複製する場所。LLVM IR の大きさはすべての最適化レベル、Clang の時間は主に `-O1`〜`-O3`。wasm32 と `--backend fast` の時間は確かめていない |
| 主な影響ファイル | `src/llvm/emitter_expr.rs`（`drop_value`、`clone_value`、`drop_slot_by_field`）, `src/llvm_shared.rs`（`drop_shared`）, `src/llvm_recursive.rs`（補助関数の出力）, `src/llvm.rs`（`Globals`）, `tests/drop_plan.rs`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

時間は、`/usr/bin/time -l` で測った CPU 時間（`user` と `sys` の和。起動された Clang を含む）です。ほかの処理が動いているマシンで 1 回ずつ測ったので、桁と増え方だけを見てください。

- 再現プログラム（`Main.tz`）:

```text
record Tag { key: string, value: string }
record Address { street: string, city: string, tags: Vec<Tag>, notes: Vec<string> }
record Person { name: string, home: Address, work: Address, tags: Vec<Tag> }
record Team { lead: Person, members: Vec<Person>, alumni: Vec<Person>, tags: Vec<Tag> }
record Dept { head: Person, teams: Vec<Team>, labs: Vec<Team>, sites: Vec<Address> }
record Company { ceo: Person, depts: Vec<Dept>, closed: Vec<Dept>, boards: Vec<Team> }

@inline(never)
def count0 :: own Vec<Company> -> i64 = \all -> all.length * 2
@inline(never)
def count1 :: own Vec<Company> -> i64 = \all -> all.length * 3

def main :: unit -> i32 = \() ->
    do! IO.puts (str (count0 (Vec.empty()) + count1 (Vec.empty())))
    0
```

- 実際の結果: 実行すると正しく `0` を出力します。`tsuzuri build Main.tz --emit llvm -O1 -o o.ll` の IR では、`all.length` を読むだけの `count0` と `count1` が、どちらも 4,583 行で、`@tz.free` の呼び出しを 373 個ずつ持ちます。関数を増やすと、次のように増えます。

| `count` の数 | IR（`-O1`） | `tsuzuri build --no-cache Main.tz`（`-O3`） |
| --- | --- | --- |
| 1 | 0.44 MB | 1.3 秒 |
| 2 | 0.59 MB | 1.5 秒 |
| 10 | 1.75 MB | 3.4 秒（`-O0` は 0.5 秒） |

同じ型を 2 回使うレコードが重なると、深さ 1 段ごとにコードが 2 倍になります。`record P0 { name: string }` と `record P(i+1) { a: Vec<Pi>, b: Vec<Pi> }` を `Pn` まで並べ、`@inline(never)` の `def size :: own Pn -> i64 = \p -> p.a.length + p.b.length` を 1 つ書き、`main` で `let p = Pn { a: Vec.empty(), b: Vec.empty() }` と `do! IO.puts (str (size p))` を実行するプログラムの結果です。どれも正しく `0` を出力します。

| n | ソース | `-O1` の IR 全体の `@tz.free` の呼び出し | IR | 既定のビルド |
| --- | --- | --- | --- | --- |
| 4 | 0.4 KB | 82 | 0.3 MB | 0.6 秒 |
| 8 | 0.5 KB | 802 | 0.7 MB | 1.8 秒 |
| 12 | 0.7 KB | 12,322 | 6.4 MB | 87.5 秒、610 MB（`-O0` は 1.3 秒） |

- 期待する結果と根拠: 生成コードは、所有値を持つ型の数と、破棄する場所の数の和に比例するはずです。上の型は、`docs/language/01-overview-and-declarations.md` の「型展開の最大深度 128、名前付き具象型の上限 4096 件の制限も厳格に維持されます。」の範囲内です。
  仕様はビルド時間を約束していませんが、`AGENTS.md` の Development policy は「Tsuzuri aims for maximum practical performance」をコンパイラーにも求めています。再帰的なユニオンは、すでに型ごとに 1 つの解放関数（`tz.drop.rec.*`）を呼びます。
- 原因（行番号は HEAD `53d32133` のもの）: `src/llvm/emitter_expr.rs` の `drop_value`（4412 行）は、レコード・タプル・ユニオン・配列・`Vec`・固定長配列のアームで、フィールドか要素の型について自分自身を呼び、その結果を今の関数に直接書きます。関数の呼び出しになるのは、再帰的なユニオン（`drop_recursive`）・関数値・`dyn` だけです。
  書かれる量は型の木の経路の数なので、同じ型を 2 回使う段が重なると 2 倍ずつ増えます。`clone_value`（4592 行）、`drop_slot_by_field`（7376 行）、`src/llvm_shared.rs` の `drop_shared`（150 行）も同じ形です。
  `src/llvm_dedup.rs`（PB15）がまとめるのは、丸ごと同じ関数だけなので、これを減らせません。
- 見つけ方: 型の形、深さ、関数の数を変えて、IR の大きさと時間を測りました。原因はソースと IR で直接確かめられるので、付録はありません。

## 進め方

1. 解放コードの重み `drop_weight(ty)` を足します。インラインに書いたときの解放の呼び出しの数で、`string`・関数値・再帰的なユニオンは 1、`Vec<T>`・`[T]`・リストは 1 と `T` の重みの和、レコード・タプル・ユニオンはフィールドかペイロードの重みの和です。`codegen_identity` をキーに `Globals` へ記憶し、飽和加算にします。記憶しないと、この計算も経路の数だけかかります。
2. `drop_value` は、重みが 8 を超える型では、`call void @tz.drop.<型の名前>(ptr <値の領域>)` を書きます。
   - 補助関数は、今の `drop_value` のアームと同じ順序で解放します。中のフィールドにも同じ規則を使うので、1 つの関数の大きさは、直接のフィールドの数に比例します【推定】。上のプログラムでは、`Tag`（2）と `Address`（7）はインラインのまま、`Person`（18）から上が関数になります。
   - 引数は値ではなくポインターにします。大きいレコードを値で渡すと、引数の数が増え、集約型の `load` も増えます。
   - 利用者定義の `Drop` の呼び出し（`user_drop`）も補助関数の中に入れます。呼ぶ順序は今と同じです。
   - 補助関数は、`src/llvm_recursive.rs` の `recursive_types` と同じく、必要になった型を `Globals` の集合に入れ、出力がなくなるまで繰り返して作ります（444 行のループ）。並列に出力した部分の `Globals` をまとめる場所（`src/llvm.rs` の 6194 行と 10877 行）にも足します。
3. 次の場合は、今のインラインの形を残します。
   - `drop_pending` か `clone_pending` があるとき。再帰的なユニオンの解放関数の中では、子のノードをスタックを使わずにキューへ入れる必要があり、値のポインターだけを取る補助関数ではキューを渡せません。この関数は型ごとに 1 つなので、破棄する場所の数では増えません。
   - `auditing` が真のとき（`TSUZURI_DROP_PLAN=audit`）。解放の代わりに、値が空であることを調べるコードを書くためです。
   - `drop_slot_by_field` に、ムーブ済みの部分（`moved`）が渡されたとき。フィールドごとに分け、ムーブ済みの部分がないフィールドから先だけに手順 2 を使います。
4. `clone_value` にも同じ規則で `@tz.clone.<型の名前>`（結果の領域と元の領域のポインターを取る）を足します。`drop_shared` は、中の値を `drop_value` で解放するので、手順 2 で直ります。
5. 重みの境目 8 は【推定】です。小さくすると、LLVM がムーブ済みのゼロの値の解放を消せなくなり（`drop_slot_by_field` のコメント）、実行時間が延びます。`benchmarks/` のうち所有値のレコードを使うものを、境目 8 と 16 で比べて決めます。
6. 回帰テストを `tests/drop_plan.rs` に足します。上のプログラムの IR で `count0` の中の `@tz.free` の呼び出しが 8 個以下であることと、値を入れた `Vec<Company>` の破棄と複製で、確保と解放の数が一致することを確かめます。
7. `docs/architecture/04-ownership-and-lowering.md` の「解放計画（PR62）」の近くに規則を書き、`node scripts/gen-docs.mjs` を実行します。

## 受け入れ条件

- [ ] 上のプログラムの `-O1` の IR で、`count0` と `count1` の中の `@tz.free` の呼び出しがそれぞれ 8 個以下である（今は 373 個）。プログラムは `-O0`・`-O3`・`--backend fast` で `0` を出力する。
- [ ] `P0`〜`P12` のプログラムの IR が 1 MB 以下で、既定のビルドの CPU 時間が n = 4 のときの 2 倍以内である（手元で測る。CI の合否にはしない）。
- [ ] `Tag` と `Address` だけを破棄する関数の IR が、修正の前後で変わらない（小さい型はインラインのまま残る）。
- [ ] `record A { x: D, y: Vec<D> }`（`D` は `Drop.drop` で名前を出力する型）を破棄したときの出力の順序が、修正の前後で同じである。
- [ ] 100 万ノードの再帰的なユニオンをフィールドに持つレコードを破棄しても、スタックオーバーフローにならない。
- [ ] `cargo nextest run --locked --test suite_codegen --test suite_types --test suite_ownership` が通る。

## 対象外

- 再帰的なユニオンの解放関数の中に展開される、再帰しない部分のコード（型ごとに 1 回だけ書かれる）。
- 型の性質を調べる処理が `check` で経路の数だけかかること（PR86）。
- 固定長配列を持つ大きい値の `load` と `store` の時間（PB54）。
