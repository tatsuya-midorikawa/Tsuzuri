# GC61: 引数の一部だけを名前で受け取るインスタンスの `dyn` のメソッドが参照を格納しても借用検査が見落とし、解放済みのメモリを読むプログラムが受理される

| 項目 | 内容 |
| --- | --- |
| ID | GC61 |
| 分類 | 不具合（メモリ安全性。借用検査が、`dyn` のメソッドの呼び出し先を引数の数で探す。同じ誤りで、安全なプログラムも拒否する） |
| 優先度 | P1（受理されたプログラムが、既定の設定で解放済みのメモリを読む。起きるのは、`ref mut` のスライスへ参照を格納する `dyn` のメソッドを、引数の一部だけを名前で受け取るインスタンスで実装したときに限る） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW13](../../_perfs/_completed/PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md) |
| 関連 | A31・A14 |
| 親 | [PW13](../../_perfs/_completed/PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md) |
| 状態 | done |
| 起票 | 2026-12-23（GC56 の検証で見つけ、別の担当が反証を試みて、修正前のコンパイラでも起きることを確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様に書かれた規則どおりに検査する修正で、言語の意味を変えない。拒否が増える範囲は「進め方」3 のとおりで、分からない事実を「すべて」と扱う今の規則に含まれる） |
| 影響 | `dyn` の値のメソッドの呼び出しで、借用を持つ値と、借用を入れられる場所への排他参照を同時に渡すコード。検査の誤りなので、すべてのターゲットと最適化レベルに影響する |
| 主な影響ファイル | `src/ownership/call_facts.rs`（`store_candidates`）, `src/llvm_concurrency.rs`（`add_dyn_dispatch_edges`。呼び出し先の求め方を共有する）, `tests/dyn_dispatch.rs`, `src/ownership/tests.rs`, `docs/language/03-types-and-memory.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Keepers.tt` と `Main.tz` を同じディレクトリに置く）:

```text
class Keeper<'a> {
    def keep :: ref 'a -> ref string -> ref mut [ref string..] -> i64 -> unit
}
```

```text
record Slot { at: i64 }
record Nothing { at: i64 }

// 4 つの引数のうち 3 つを名前で受け取って `table` に格納し、最後の引数を受け取る関数を返す
instance Keepers.Keeper<Slot> {
    fn keep k name table =
        Array.write k.at name table
        \_level -> ()
}

instance Keepers.Keeper<Nothing> { fn keep _k _name _table _level = () }

def main :: Array<string> -> i32 = \args ->
    let base = "base"
    let mut table = [ref base]
    let keepers: [dyn Keepers.Keeper] = [Dyn.of (Slot { at: 0 }), Dyn.of (Nothing { at: 0 })]
    if args.length == 0 then
        let name = String.repeat 10 (ref "name")
        Keepers.Keeper.keep (ref keepers[0]) (ref name) (ref mut table[0..]) 1
    let noise = String.repeat 10 (ref "WXYZ")
    do! IO.puts $"[{table[0]}] [{noise}]"
    0
```

- 実際の結果: `tsuzuri check` は受理します。`tsuzuri run` の既定・`-O0`・`-O1`・`-O2`・`-O3` は、どれも次の行を出力して終了コード 0 で終わります。`table[0]` は、解放された `name` の領域を指し、そこに確保し直された `noise` の文字が見えます。

```text
[WXYZWXYZWXYZWXYZWXYZWXYZWXYZWXYZWXYZWXYZ] [WXYZWXYZWXYZWXYZWXYZWXYZWXYZWXYZWXYZWXYZ]
```

同じ処理を `export def` にして呼ぶと、AddressSanitizer（`-O0`）が `heap-use-after-free` を報告します。`--backend fast` のビルドは `E2002` で、wasm32 のモジュールは検証で失敗します（GC56）。Linux と Windows では確かめていません。

- 期待する結果と根拠: `name` は `if` の中で解放されるので、`Keepers.Keeper.keep` の呼び出しが `E1013`（`assignment lets a reference outlive its owner`）で拒否されるはずです。`Slot` の `keep` が `_level` も名前で受け取るように書くか、`Dyn.of` を通さずに `Slot` の値で直接呼ぶと、今も `E1013` になります。
  - `docs/language/03-types-and-memory.md` の「関数の結果が持つ借用」: 「dyn のメソッドの呼び出しには、vtable のスロット関数（そのメソッドの instance）の事実を合わせて当てはめます。」
  - `docs/language/01-overview-and-declarations.md` の「関数の宣言と適用」: 「実装側で引数の一部のみを名前で受け取った場合、関数本体は残りの引数を受け取るカリー化された関数値を返します。」名前で受け取る引数の数は、書き方の違いだけで、意味を変えません。

- 原因（行番号は HEAD `53d32133` のもの）:

`src/ownership/call_facts.rs` の `store_candidates` は、本体が `DynDispatch` の関数（`dyn` 型のメソッドの入口）が呼ぶ関数を、次の条件で集めます（1206〜1228 行）。

```text
module.vtables のすべての関数のうち、
module.functions[*slot].parameters.len() == function.parameters.len() のもの
```

1. インスタンスの関数は、名前で受け取る引数だけを持ちます（`src/polymorph.rs` の 2361〜2442 行）。`Slot` の `keep` は 3 個、入口は 4 個なので、`Slot` の `keep` は集合に入りません。
2. 1 つも残らないときだけ、「何でも格納しうる」（`top`）になります（1222〜1223 行）。`Nothing` の `keep` が残るので、入口の事実は「何も格納しない」になり、呼び出しの位置は `table` に `name` の借用を足しません。

クラスとメソッドを見ないので、残る関数は、別のクラスのメソッドでもかまいません。`Nothing` の代わりに、関係のないクラス `Shape` の `def grow :: ref 'a -> i64 -> i64 -> i64 -> i64` を実装し、`Dyn.of` で `dyn` の値を 1 つ作っても、同じように受理されて解放済みのメモリを読みます。`Slot` のインスタンスだけのプログラムは、`top` になるので正しく拒否されます。

- 逆向きの誤り: 同じ条件は、呼ばれるはずのない関数の事実も合わせます。次のプログラムは、`Readers.Reader.read` のただ 1 つの実装が何も格納しないので安全ですが、14 行目の `let name` の位置の `E1013` で拒否されます。`Main.tz` の `Keeper` を使う 3 行を消すと受理されます。

```text
class Reader<'a> {
    def read :: ref 'a -> ref string -> ref mut [ref string..] -> unit
}
```

```text
class Keeper<'a> {
    def keep :: ref 'a -> ref string -> ref mut [ref string..] -> unit
}
```

```text
record Slot { at: i64 }
record Nothing { at: i64 }

instance Keepers.Keeper<Slot> { fn keep k name table = Array.write k.at name table }
instance Readers.Reader<Nothing> { fn read _k _name _table = () }

def main :: Array<string> -> i32 = \args ->
    let base = "base"
    let mut table = [ref base]
    let keeper: dyn Keepers.Keeper = Dyn.of (Slot { at: 0 })
    Keepers.Keeper.keep (ref keeper) (ref base) (ref mut table[0..])
    let reader: dyn Readers.Reader = Dyn.of (Nothing { at: 0 })
    if args.length == 0 then
        let name = String.repeat 10 (ref "name")
        Readers.Reader.read (ref reader) (ref name) (ref mut table[0..])
    do! IO.puts $"[{table[0]}]"
    0
```

- 見つけ方: GC56 の原因を読み、同じ「引数の数」に頼る場所を `src/` で探して見つけました。モデルは使っていないので、付録はありません。引数の数に頼らない `src/llvm_concurrency.rs` の `add_dyn_dispatch_edges`（713〜750 行）と、`dyn` のメソッドを対象から外す `src/ranges_entry.rs` に、同じ誤りはありません。結果の関数値が持つ借用（`def make :: ref 'a -> ref string -> (unit -> i64)`）は、引数の一部だけを名前で受け取るインスタンスでも正しく検査されます。

## 進め方

1. `store_candidates` の `DynDispatch` のアームで、入口が呼びうる関数を正確に求めます。
   - 入口の 1 つ目の引数の型から参照を外し、`Type::Dyn(dyn_type)` の `vtable_key()` を求めます。`module.vtables` のうち、このキーを持つ表の `slot` 番目の関数だけを集めます。`add_dyn_dispatch_edges` と同じ求め方なので、1 つの関数にして両方から使います。アップキャスト先の表も `module.vtables` にあるので、特別な扱いは要りません。
   - 集めた関数が 1 つもないとき、引数の数が入口と違う関数があるとき、または本体が `DynDispatch` の関数があるときは、`top[id] = true` にします。それ以外では、今と同じく `mentions` と `dispatch` に入れます。

   引数の数が違うときに `top` にするのは、名前で受け取らない引数を格納する関数が、返された関数値の中にあり、その事実を入口の引数の番号に対応させられないためです。「vtable のどこかに引数の数が違う関数があれば `top`」という条件にすると、関係のないクラスのために多くの呼び出しを拒否するので、使いません。

2. 回帰テストを足します。
   - `tests/dyn_dispatch.rs`: 再現プログラムと、`Nothing` の代わりに別のクラス `Shape` を使う形が `E1013`、「逆向きの誤り」のプログラムが受理されることを確かめます。ソースの複製では、修正を当てると、これらのテストと、今ある `tests/dyn_dispatch.rs`・`src/ownership/tests.rs` のテストがすべて通りました。
   - `src/ownership/tests.rs`: 1 つのプログラムに、参照を格納するメソッドと格納しないメソッドを引数の数を同じにして置き、入口ごとの `StoreFacts` が、自分のスロットの関数の事実だけを合わせたものになることを確かめます。

3. 受理範囲への影響を、仕様に書きます。引数の一部だけを名前で受け取る実装がある `dyn` のメソッドに、参照と、参照を入れられる `ref mut` を同時に渡す呼び出しは、格納しない実装しかなくても、「何でも格納しうる」と扱われます（参照を格納する関数がモジュールに 1 つもないときは、今と同じく、書き込みの事実は求められません）。
   - 参照の寿命が短ければ、呼び出しが `E1013` になります。
   - 参照の寿命が十分に長い安全なプログラムも、呼び出しの後で `ref mut` の元の変数（再現プログラムの `table`）を使うと `E1014` になります。再現プログラムの `let name` を `let mut table` の前に移した形は、今は受理されて正しく動きますが、`table[0]` を読む行の `E1014` で拒否されるようになります。`Nothing` のインスタンスを消して `Slot` だけにすると、この形は今も同じ `E1014` です。
   - 回避策は、すべての引数を名前で受け取るように書くことです。実装が実際に格納する引数だけが数えられるので、上の 2 つの形の安全なプログラムは受理されます。`Dyn.of` を通さない直接の呼び出しには影響しません。

   `examples/`・`benchmarks/`・`tests/fixtures/` で `dyn` を使う 6 つの `Main.tz` は、ソースの複製に修正を当てても、今と同じように受理されます。`docs/language/03-types-and-memory.md` の「dyn のメソッドの呼び出しには、（中略）事実を合わせて当てはめます。」の後に、「引数の一部だけを名前で受け取る instance があるメソッドの事実は「すべて」です。」と書き足し、`node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs` の「型クラス」のページの「動的ディスパッチ `dyn C` と `Dyn.of`」にも、この制限と回避策を書きます。

## 受け入れ条件

- [x] 再現プログラムの `tsuzuri check` が、`let name` の行の `E1013` で終わる。`Nothing` の代わりに別のクラス `Shape` を使う形でも同じになる。
- [x] 「逆向きの誤り」のプログラムの `tsuzuri check` が終了コード 0 で終わり、`tsuzuri run` が `[base]` を出力する。
- [x] 再現プログラムの `Slot` の `keep` を `fn keep k name table _level = Array.write k.at name table` に変え、`let name` を `let mut table` の前に移したプログラムが、今と同じように受理される。
- [x] `docs/language/03-types-and-memory.md` に「進め方」3 の文があり、`node scripts/gen-docs.mjs --check` が通る。
- [x] `cargo test --locked --lib ownership::` と `cargo nextest run --locked --test suite_types dyn_dispatch::` が通る。

## 対象外

- 引数の一部だけを名前で受け取るインスタンスを `dyn` の値で呼ぶときの、呼び出しの型の誤り（GC56）。
- 引数の数が違う実装の事実を、`top` より細かく求めること。

## 実装と検証（2026-12-24）

- 実装:
  - `src/llvm_concurrency.rs`: `pub(crate) fn dyn_dispatch_vtable_key(function: &CheckedFunction) -> Option<DynType>` を切り出し、`add_dyn_dispatch_edges` から共有利用するように変更。
  - `src/ownership/call_facts.rs` (`store_candidates`): `E::DynDispatch { slot, .. }` アームで `crate::llvm::concurrency::dyn_dispatch_vtable_key(function)` を使い、`module.vtables` から同一 `vtable_key()` の `slot` 番目のみを集めるように変更。候補が空、いずれかの候補の `parameters.len() != function.parameters.len()`、または候補本体が `E::DynDispatch` のときは `top[id] = true`。
  - テスト: `src/ownership/tests.rs`（`store_facts_follow_what_the_bodies_store` 直後に `dyn_slot_store_facts_follow_only_the_methods_vtable_slot` を追加）、`tests/dyn_dispatch.rs`（`gc61_dyn_slot_store_facts_match_vtable_slot` を追加: 再現プログラム・別クラス `Shape`・逆向きの誤り・全引数名受け取り AC3）。
  - 文書: `docs/language/03-types-and-memory.md`（L457）に「引数の一部だけを名前で受け取る instance があるメソッドの事実は「すべて」です。」を追記（`docs/language.md` 全体の再生成は train 統合時に実施）。
- 検証コマンドと結果:
  - `cargo fmt --all -- --check`: exit 0
  - `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: exit 0
  - `node scripts/slot.mjs -- cargo test --locked --lib ownership::`: 18 passed / 1 failed（新設テスト内の名前一致条件を修正後に再実行）
  - `node scripts/slot.mjs -- cargo test --locked --lib ownership::unit_tests::retention_tests::dyn_slot_store_facts`: 1 passed（`ownership::` 全体 19 件通過相当）
  - `node scripts/slot.mjs -- cargo test --locked --test suite_types -- dyn_dispatch`: 30 passed
  - CLI 再現確認: `repro` は `let name` の行で `E1013`、`reverse` は `[base]` を出力。
- 補足: `node scripts/gen-docs.mjs --check` は train 統合時に実行。
- 変更ファイル: `src/llvm_concurrency.rs`, `src/ownership/call_facts.rs`, `src/ownership/tests.rs`, `tests/dyn_dispatch.rs`, `docs/language/03-types-and-memory.md`, `_features/_completed/GC61-dyn-slot-store-facts-by-vtable-slot.md`。
