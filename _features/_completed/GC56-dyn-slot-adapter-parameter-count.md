# GC56: インスタンスがメソッドの引数の一部だけを名前で受け取り、残りを受け取る関数を返すと、`dyn` の値で呼んだ結果がメモリのアドレスになるか、異常終了する

| 項目 | 内容 |
| --- | --- |
| ID | GC56 |
| 分類 | 不具合（誤った値とメモリ安全性。vtable のアダプターの型が、ディスパッチの呼び出しの型と違う） |
| 優先度 | P0（`fn price rule = times rule.percent` のような、仕様に書かれた形のインスタンスを `dyn` の値で呼ぶと、診断も出ずに、終了コード 0 で誤った数を返す。結果が文字列のメソッドは、不正な `free` で異常終了する） |
| 規模 | S |
| 依存 | GC61（先にマージする。理由は「進め方」1） |
| 後続 | [PW13](../../_perfs/_completed/PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md) |
| 関連 | A14・PM19・PR53 |
| 親 | [PW13](../../_perfs/_completed/PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md) |
| 状態 | done |
| 起票 | 2026-12-23（モデルの照合に使った実行で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」2 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様と設計文書のとおりの型に戻す修正で、言語の意味も文書の約束も変えない） |
| 影響 | クラスのメソッドの引数のうち、最初のいくつかだけを名前で受け取るインスタンスと既定メソッドを、`dyn` の値で呼ぶコード。`-> (i64 -> i64)` のように結果の型を関数型で書いたメソッドは、その先の引数も数えるので、書いた引数をすべて名前で受け取っても壊れる。native の `-O0`〜`-O3`、`--backend fast`、wasm32。`tsuzuri check` は何も報告しない |
| 主な影響ファイル | `src/llvm.rs`（`emit_dyn_tables`、`dyn_adapter`）, `src/check.rs`（`DynLayout`）, `src/polymorph/specializer.rs`（`dyn_layouts`）, `tests/dyn_dispatch.rs`, `tests/fixtures/dyn_dispatch/Shapes.tt`, `tests/fixtures/dyn_dispatch/Main.tz`, `tests/features.mjs`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Rules.tt` と `Main.tz` を同じディレクトリに置く）:

```text
class Rule<'a> {
    def price :: ref 'a -> i64 -> i64
}
```

```text
record Discount { percent: i64 }

// `price` の 2 つの引数のうち 1 つだけを名前で受け取り、残りを受け取る関数を返す
instance Rules.Rule<Discount> {
    fn price rule =
        let rest = 100 - rule.percent
        \amount -> amount * rest / 100
}

def main :: Array<string> -> i32 = \args ->
    let discount = Discount { percent: 20 + args.length }
    let rule: dyn Rules.Rule = Dyn.of (Discount { percent: 20 + args.length })
    do! IO.puts (Rules.Rule.price (ref discount) 500)
    do! IO.puts (Rules.Rule.price (ref rule) 500)
    0
```

- 実際の結果: `tsuzuri check` は受理します。Linux と Windows では確かめていません。

| 実行方法 | 1 行目（レコードへの直接の呼び出し） | 2 行目（`dyn` の値） |
| --- | --- | --- |
| `tsuzuri run` の既定・`-O0`・`-O1`・`-O3` | 400 | `4366123056` など、実行のたびに変わるアドレス。終了コードは 0 |
| `tsuzuri build -O0 --backend fast` | ビルドが `E2002`（`cannot translate a call of … with 2 arguments for 1 parameters`）で失敗する | 同じ |
| `tsuzuri build --target wasm32 -O0`（2 つの呼び出しを `export def` にしたもの） | 400 | `function signature mismatch` のトラップ |
| `tsuzuri build --target wasm32 -O3`（同上） | ビルドは終了コード 0 で終わるが、モジュールの検証に失敗し、どの関数も実行できない | 同じ |

- 期待する結果と根拠: 2 行とも `400` になるはずです。
  - `docs/language/01-overview-and-declarations.md` の「関数の宣言と適用」: 「実装側で引数の一部のみを名前で受け取った場合、関数本体は残りの引数を受け取るカリー化された関数値を返します。」
  - 同じ節: 「名前付き関数、匿名関数、型クラスのメソッド、組み込み関数、高階関数の引数のいずれにおいてもこの規則に例外はありません。」
  - `docs/architecture/03-frontend-and-types.md` の「dyn 値」: 「adapter は `(ptr data, 残りの引数) -> 結果` の型で、（中略）そのためディスパッチ側の間接呼び出しの型はメソッドだけで決まり、WASM の `call_indirect` の型検査と一致します。」

- 原因（行番号は HEAD `53d32133` のもの）:

`-O0` の LLVM IR（`tsuzuri build Main.tz -O0 --emit llvm -o main.ll`）では、同じ関数の呼び出しと定義の型が違います。

```text
%v5 = call i64 @"tz.dyn.slot.Main.$instance.819.price"(ptr %arg0, i64 %arg1)
define internal %tz.closure @"tz.dyn.slot.Main.$instance.819.price"(ptr %data) nounwind {
```

1. `instance_function`（`src/polymorph.rs` の 2361〜2442 行）は、インスタンスのメソッドを、定義が名前で受け取る引数だけを持つ関数にし、残りの引数は結果の関数型に入れます。直接の呼び出しは、返った関数に残りの引数を適用するので、正しく動きます。
2. `dyn` 型のディスパッチの関数は、クラスのメソッドの宣言と同じ数の引数を持ちます（`src/polymorph/classes.rs` の 2044〜2061 行）。呼び出しの型も、この関数から決まります（`src/llvm/emitter_expr.rs` の `dyn_dispatch`、689 行から）。
3. `dyn_adapter`（`src/llvm.rs` の 7405〜7478 行）は、アダプターの引数を、インスタンスの関数の `function.signature.parameters` から作ります（7459〜7462 行）。1 の関数には残りの引数がないので、アダプターは `(ptr) -> %tz.closure` になります。返った関数値に残りの引数を適用するループ（7469〜7471 行）はありますが、`values` の数がいつも `function.parameters.len()` と同じなので、1 度も実行されません。

呼び出し側は、関数値の先頭の語（関数の表へのポインター）を結果の整数として読みます。

- 同じ原因のほかの形: `rule.percent` が 20 のときの結果です。native の `-O0` と `-O3` で実行しました。`--backend fast` のビルドは `E2002` で失敗し、これらの関数を含む wasm32 の `-O0` のモジュールは検証に失敗しました。

| 形 | 正しい値 | native の結果 |
| --- | --- | --- |
| 普通の関数の部分適用を返す（`fn price rule = times rule.percent`、`Rules.Rule.price (ref rule) 3`） | 60 | アドレス |
| `Rules.Rule<'a> =>` の制約を持つ関数の中で呼び、その関数に `dyn` の値を渡す | 60 | アドレス |
| メソッドを部分適用した値 `let f = Rules.Rule.price (ref rule)` を後で呼ぶ | 60 | アドレス |
| 3 つの引数のうち 1 つだけを名前で受け取り、`\x y -> k + x + y` を返す（`Rules.Rule.sum (ref rule) 1 2`） | 23 | アドレス |
| `def make :: ref 'a -> (unit -> i64)` のインスタンスが、`let` の後に `\() -> k` を返す | 20 | アドレス |
| `def pass :: ref 'a -> (i64 -> i64) -> (i64 -> i64)` のインスタンスが `fn pass _rule f = f` で、`let f = Rules.Rule.pass (ref rule) times20` の後に `f 3` と呼ぶ（`times20` は 20 倍する関数） | 60 | アドレス |
| クラスの既定メソッドが、`let` の後にラムダ式を返す | 120 | アドレス |
| `def label :: ref 'a -> own string -> string` のインスタンスが、`let` の後に `\text -> …` を返す | `rate 20: text` | 関数値の 2 語を文字列として読み、不正な `free` で異常終了する |

次の形は、今も正しく動きます。

- すべての引数を名前で受け取る（回避策になる）
- 本体がすぐにラムダ式で始まる（`fn price rule = \amount -> amount * rule.percent`。コンパイラがラムダ式の引数を関数の引数に含める）
- 結果の型を別名で書いたメソッド（`type Step = i64 -> i64` と `def step :: ref 'a -> Step`）。クラスの宣言の引数が 1 つなので、アダプターの型も合う

- 見つけ方: 借用検査の規則を Lean 4 のモデルで列挙し、受理されたプログラムを実行して照合したときに、`dyn` のメソッドを使うプログラムの値が違いました。モデルは借用の規則だけを扱い、この誤りを含まないので、付録はありません。

## 進め方

1. **先に GC61 をマージします。** 借用検査器は、この形のインスタンスが引数の `ref mut` のスライスに参照を格納することを見落とします。アダプターだけを直すと、残りの引数を受け取る関数の中の格納も実行されるようになり、解放済みのメモリを読むプログラムが増えます。

2. アダプターの型を、クラスの宣言の引数の数で決めます。
   - `DynLayout`（`src/check.rs`）に、スロットごとの引数の数を足します。`dyn_layouts`（`src/polymorph/specializer.rs` の 914〜922 行）が、`by_reference` と同じ場所で、`classes.declarations[class_id].methods[method_idx].signature` の `parameters.len()` を入れます。ディスパッチの関数の引数の数（`src/polymorph/classes.rs` の 2044〜2047 行）と同じ値です。
   - `emit_dyn_tables` がその数を `dyn_adapter` へ渡します。`dyn_adapter` は、`function.signature.as_type()` の引数の型を先頭からその数だけ取って `parameters` と `values` を作り、最初の `function.parameters.len()` 個で実装を呼びます。残りは、今あるループが `apply_value` で適用します。返った関数値の環境は、`apply_value` の最後の引数が `false` なので、最後の適用で解放されます。

   ソースの複製では、再現プログラムが `400` を 2 行出力し、上の表の 8 つの形と、今も正しい 3 つの形が、native の `-O0`・`-O3`、AddressSanitizer、`--backend fast`、wasm32 の `-O0`・`-O3` で正しい値になりました。解放の漏れもありません。

   関数型を平らにした引数の数（`price` なら `i64 -> i64` の先まで数えた数）を使ってはいけません。結果の型を別名で書いた `step` は、今は正しく動きますが、アダプターの引数がディスパッチより多くなって壊れます。ソースの複製で試すと、引数の一部だけを名前で受け取る 3 つのプログラムは直り、結果の型を別名で書いたプログラムが、不正なアドレスへのアクセス（SIGSEGV か SIGBUS）で異常終了しました。

3. 同じ食い違いを発行の時点で見つけるために、アダプターの定義とディスパッチの呼び出しの LLVM の型を、同じ関数（クラスのメソッドの型と `by_reference` から作る）で作るか、2 つが等しいことを `assert_eq!` で確かめます。

4. 回帰テストを足します。
   - `tests/fixtures/dyn_dispatch` と `tests/features.mjs` の `dyn_dispatch`: 再現プログラムの 2 つの呼び出し、上の表の 8 つの形、今も正しく動く 3 つの形を `export def` で足し、値を書きます。native と wasm32 の `-O0`・`-O3` で実行され、不正な `free` と解放の漏れも失敗になります。
   - `tests/dyn_dispatch.rs`: 再現プログラムの LLVM IR で、`@"tz.dyn.slot.…price"` の定義が `i64 (ptr, i64)` の型を持つことを確かめます。

5. `docs/architecture/03-frontend-and-types.md` の「dyn 値」の、アダプターの説明に「引数の数はクラスの宣言で決まり、実装が名前で受け取らない引数は、実装が返した関数へ適用する」と書き足し、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は変えません。

## 受け入れ条件

- [x] 再現プログラムを `tsuzuri run` の既定・`-O0`・`-O3` と、`tsuzuri build -O0 --backend fast` の実行ファイルで実行すると、`400` を 2 行出力して終了コード 0 で終わる。
- [x] 上の表の 8 つの形が、native と wasm32 の `-O0`・`-O3` で「正しい値」を返し、解放の漏れがない（`node tests/features.mjs target/debug/tsuzuri dyn_dispatch`）。
- [x] すべての引数を名前で受け取る形、本体がラムダ式で始まる形、結果の型を別名で書いた形が、今と同じ値（どれも 60）を返す。
- [x] 今ある `tests/fixtures/dyn_dispatch` のプログラムの `-O0` の LLVM IR が、フィクスチャを変える前のファイルで比べて、修正の前後で 1 バイトも変わらない。
- [x] `cargo nextest run --locked --test suite_types dyn_dispatch::` が通る。

## 対象外

- `dyn` のメソッドの部分適用を作った時点では、インスタンスの本体の `let` は実行されず、残りの引数がそろったときに実行される。レコードへの直接の呼び出しでは部分適用のときに実行されるので、`let` の中がトラップするときの位置が違う。この修正では変えない。
- `dyn` のメソッドへ渡すラムダ式の環境と、メソッドの部分適用が捕捉する値の解放（GC55）。別の原因である。上の表の `pass` に、`p` と `k` を捕捉するラムダ式 `\n -> n * p + k` を渡すプログラムには両方の誤りがある。ソースの複製では、この修正だけを当てると、値の代わりにアドレスを返していた呼び出しが二重解放で異常終了し、両方の修正を当てると正しい値になった。どちらを先にマージしてもよいが、このプログラムのテストは、後にマージする方に入れる。

## 実装と検証（2026-12-24）

- 実装:
  - `src/check.rs` (`DynLayout`): クラス宣言のメソッドごとの引数数を保持する `parameter_counts: Vec<usize>` を追加。
  - `src/polymorph/specializer.rs` (`dyn_layouts`): `by_reference` と同じ場所で `classes.declarations[class_id].methods[method_idx].signature.as_ref().map_or(1, |sig| sig.parameters.len())` を設定。
  - `src/llvm.rs` (`emit_dyn_tables`, `dyn_adapter`): `layout.parameter_counts[slot_idx]`（および検証用の `key`・`slot_idx`）を `dyn_adapter` へ渡し、`function.signature.as_type()` から先頭 `param_count` 個の引数型を取り出してアダプター署名を作成。`function.parameters.len()` 個で実装を呼び、残りは既存の `apply_value(..., false)` ループで適用。さらに対応する `DynDispatch` 関数と LLVM 引数型・戻り値型が一致することを `assert_eq!` で検証。
  - テスト: `tests/fixtures/dyn_dispatch/{Shapes.tt,Main.tz}`・`tests/features.mjs` (`dyn_dispatch`) に再現プログラムおよび表の 7 形＋既知の 2 形を追加（`type Step = i64 -> i64` は `.tt` が型エイリアス禁止・`.tz` が `class` 禁止のため、`tests/dyn_dispatch.rs` の `gc56_dyn_slot_adapter_matches_class_parameter_count` でアダプター署名検査とともに native/wasm32 `-O0`/`-O3` で実行検証）。
  - 文書: `docs/architecture/03-frontend-and-types.md` の `### dyn 値` を更新（`docs/architecture.md` 全体の再生成は train 統合時に実施）。
- 検証コマンドと結果:
  - `cargo fmt --all -- --check`: exit 0
  - `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: exit 0
  - `node scripts/slot.mjs -- cargo test --locked --test suite_types -- dyn_dispatch`: 31 passed
  - `node tests/features.mjs target/debug/tsuzuri dyn_dispatch`: exit 0（`dyn_dispatch: native/WASM at O0/O3 passed`, `features: 70 cases passed`）
  - 再現プログラムを既定・`-O0`・`-O3`・`--backend fast` で実行し、すべて `400` 2 行・終了コード 0 を確認（修正前は 2 行目がアドレス値）。
  - フィクスチャ変更前の `tests/fixtures/dyn_dispatch/{Shapes.tt,Main.tz}` 退避コピーの `-O0` LLVM IR が修正前後でバイト一致することを確認。
- 変更ファイル: `src/check.rs`, `src/polymorph/specializer.rs`, `src/llvm.rs`, `tests/dyn_dispatch.rs`, `tests/fixtures/dyn_dispatch/Shapes.tt`, `tests/fixtures/dyn_dispatch/Main.tz`, `tests/features.mjs`, `docs/architecture/03-frontend-and-types.md`, `_features/_completed/GC56-dyn-slot-adapter-parameter-count.md`。
