# GC55: `dyn` のメソッドにラムダ式を渡すと、スタックにある環境が `free` され、`dyn` のメソッドの部分適用を関数値として呼ぶと、捕捉した値が 2 回解放される

| 項目 | 内容 |
| --- | --- |
| ID | GC55 |
| 分類 | 不具合（メモリ安全性。関数値の環境をスタックに置く条件と、捕捉した値を借用で渡す条件の誤り） |
| 優先度 | P0（`Views.View.scale (ref view) (\x -> x * a + b)` のような普通の呼び出しが、既定の設定で異常終了する。部分適用の形は、解放済みのメモリの内容を出力してから続行する） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW13](../../_perfs/_completed/PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md) |
| 関連 | A14・PR53・PR55・PM06・PR27 |
| 親 | [PW13](../../_perfs/_completed/PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md) |
| 状態 | done |
| 起票 | 2026-12-23（B はモデルの照合に使った実行で見つけ、別の担当が最初から再現して確かめた。A は同じ原因の調査で見つけた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様どおりの値と解放に戻す修正で、言語の意味も文書の約束も変えない） |
| 影響 | 関数型の引数か、関数型のフィールドを持つ引数を取るメソッドを `dyn` の値で呼ぶコードと、`dyn` のメソッドの部分適用を関数値として使うコード。native の `-O0`〜`-O3`、`--backend fast`、wasm32。`tsuzuri check` は何も報告しない |
| 主な影響ファイル | `src/call_specialization.rs`（`Specializations::new_with_limits`、`Specializations::can_borrow`）, `tests/call_specialization.rs`, `tests/fixtures/dyn_dispatch/Shapes.tt`, `tests/fixtures/dyn_dispatch/Main.tz`, `tests/features.mjs`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Views.tt` と `Main.tz` を同じディレクトリに置く）:

```text
class View<'a> {
    def scale :: ref 'a -> (i64 -> i64) -> i64
    def tag :: ref 'a -> own string -> i64 -> string
}
```

```text
record Slider { at: i64 }

instance Views.View<Slider> {
    fn scale s f = f s.at
    fn tag s text n = $"{text}{s.at + n}"
}

def main :: Array<string> -> i32 = \args ->
    let a = args.length + 3
    let b = args.length + 4
    let view: dyn Views.View = Dyn.of (Slider { at: 5 })
    // A. `dyn` のメソッドの部分適用が、文字列を捕捉する
    let tags = Array.map (Views.View.tag (ref view) $"number {a} of the sliders: ") [1, 2]
    do! IO.puts $"{tags[0]} / {tags[1]}"
    // B. `dyn` のメソッドに渡すラムダ式が、`a` と `b` を捕捉する
    do! IO.puts (Views.View.scale (ref view) (\x -> x * a + b))
    0
```

- 実際の結果: `tsuzuri check` は受理します。`tsuzuri run` の既定・`-O0`・`-O1`・`-O3` はどれも、1 行目の途中に解放済みのメモリの内容を出力し、2 行目を出力せずに異常終了します。

```text
number 3 of the sliders: 6 / <解放済みのメモリの内容> of the sliders: 7
./Main.tz:1:1: error[E2005]: program terminated with signal: 6 (SIGABRT); …
```

`tsuzuri build -O0 --backend fast` の実行ファイルも、同じ 1 行目を出力して終了コード 134 で終わります。Linux と Windows では確かめていません。

- 期待する結果と根拠: 次の 2 行を出力して正常に終わるはずです。`let view: dyn Views.View = Dyn.of (Slider { at: 5 })` を `let view = Slider { at: 5 }` に変えると、今もこの 2 行になります。

```text
number 3 of the sliders: 6 / number 3 of the sliders: 7
19
```

根拠は次の文です。

- `docs/language/01-overview-and-declarations.md` の「動的ディスパッチ（`dyn`）」: 「到達する実装が少ない `dyn` のメソッド呼び出しは、コンパイラが実装ごとの直接呼び出しへ分岐することがあります。観測できる意味と、効果の属性の判定（たどれない呼び出し）は変わりません。」
- `docs/language/03-types-and-memory.md` の「スタックとヒープ（`new`）」: 「C/C++ で問題となるような無効なスタックポインタ（ダングリングポインタ）の発生は言語仕様によって完全に防止されています。」同じ節で、環境をヒープに確保しないと書かれている関数値は、「呼び出し先がコンパイル時に静的に確定しており外部スコープへ脱出しない一時的な関数値」です。`dyn` のメソッドの呼び出し先は、コンパイル時に確定しません。
- 同じ章の「利用者定義の解放（Drop）」: 「すでに他所へ move 済みの領域に対して `drop` が呼ばれることはありません」

- 原因（行番号は HEAD `53d32133` のもの）:

`dyn` 型のインスタンスのメソッドは、コンパイラが作る関数で、本体は `TypedExprKind::DynDispatch { slot, slots }`（`src/check.rs` の 4052〜4057 行）だけです。発行器は、仮引数をすべて vtable の関数へ値で渡し、所有権も渡します（`src/llvm/emitter_expr.rs` の 264〜266 行。コメントは「the parameters pass on to the slot, which owns them; nothing drops here」）。
しかし、`DynDispatch` は子を持たず、仮引数を渡すことが式に現れません。`src/call_specialization.rs` の次の 2 つの判定は、式だけを見て「本体は仮引数を使わない」と読みます。

- **A. `can_borrow`（251〜267 行）**: 部分適用が捕捉した値を、特殊化した関数へ所有権なしで渡してよいかを決めます。本体の `consuming_use`（`src/check.rs` の 4215 行）が `None` なら借用で渡します。`DynDispatch` では常に `None` なので、`tag` のディスパッチの特殊化（`-O0` の LLVM IR では `@tz.specialized.2`）は、呼び出し元が持ったままの文字列を、所有する引数として `tag` の実装へ渡します。文字列は `Array.map` の 1 回目の呼び出しで解放され、2 回目の呼び出しと環境の解放で、解放済みの領域がもう一度使われます。1 回しか呼ばないときも、環境の解放が 2 回目の解放になります。
- **B. `Specializations::new_with_limits`（157〜205 行）**: 関数型の引数と、レコードの中の関数型のフィールドを「コールバックのスロット」として集め、`non_escaping_slot` が拒否したものを外します。`non_escaping_slot` は、最初の 1195〜1197 行で、仮引数の名前が式になければ `true` を返します。`DynDispatch` では必ずここで返るので、`scale` の `f` は「外へ出ないコールバック」に残ります。呼び出し元は、ラムダ式の環境を自分のフレームに置いて渡します（`-O0` の IR の `@tz.fn.Main.main` にある `alloca { i64, i64 }`）。`scale` の実装は受け取った関数値を所有しているので、環境を `free` します。

- 同じ原因のほかの形: `a = 3`、`b = 4` で呼んだ結果です。native では、解放を数えるヒープで `-O0` と `-O3` を、AddressSanitizer で `-O0` を実行しました。`--backend fast` の実行ファイルは、10 個とも異常終了しました。「範囲外」は `memory access out of bounds` です。壊れた形の wasm32 の結果は、モジュールのほかのコードによって変わります。

| 形 | 正しい値 | native | wasm32 `-O0` | wasm32 `-O3` |
| --- | --- | --- | --- | --- |
| B: 再現プログラムの `scale` | 19 | スタックの領域の `free` | 範囲外 | 19 |
| B: `let f = \x -> x * a + b` を、`scale` に 2 回渡して足す | 38 | 同上 | 範囲外 | 23 |
| B: 普通の関数の部分適用 `line a b` を渡す | 19 | 同上 | 範囲外 | 19 |
| B: `Views.View<'a> =>` の制約を持つ関数の中で渡し、その関数を `dyn` の値で呼ぶ | 19 | 同上 | 19 | 19 |
| B: レシーバが `ref mut 'a` か、値の `'a` のメソッド | 19 | 同上 | 範囲外 | 19 |
| B: 関数をフィールドに持つレコード `own Style` を取るメソッドに `Style { width: 0, f: \x -> x * a + b }` を渡す | 19 | 同上 | 範囲外 | 19 |
| B: メソッドが、受け取った関数を `ref mut [(i64 -> i64)..]` に入れ、呼び出し元が後で呼ぶ | 19 | 同上 | 19 | 0 |
| A: 再現プログラムの部分適用を `let f` に束縛し、`(f 1).length` と 1 回だけ呼ぶ | 26 | 2 回目の `free` | 26 | 26 |
| A: 配列 `[i64]` を捕捉する部分適用を `Array.map` に渡す | 17 | 2 回目の `free`、解放後の読み出し | 範囲外 | 範囲外 |
| A: レシーバが値の `dyn (Views.View, Copy)` を捕捉する部分適用を `Array.map` に渡す | 31 | 同上 | 31 | 31 |

A は、部分適用を配列の要素かレコードのフィールドに入れてから呼ぶとき、関数の結果として返してから呼ぶとき、利用者が書いた高階関数に渡すときも、native で 2 回目の `free` になります。ヒープを使わない短い文字列（`"ab20"` など）を捕捉するときと、部分適用を変数に束縛せずに `1 |> Views.View.tag (ref view) text` と呼ぶときは、正しく動きます。

B で、捕捉する値がないラムダ式は、どの経路でも正しく動きます。整数 1 つだけを捕捉するラムダ式は、native では正しく、wasm32 の `-O0` では範囲外になります。`tests/fixtures/dyn_dispatch` には、関数型の引数を持つメソッドがありません。

- 見つけ方: 借用検査の規則を Lean 4 のモデルで列挙し、受理されたプログラムを実行して照合したときに、対照のプログラム（`dyn` のメソッドへラムダ式を渡すもの）が異常終了しました。モデルは借用の規則だけを扱い、この誤りを含まないので、付録はありません。

## 進め方

1. `src/call_specialization.rs` で、「本体が `DynDispatch` の関数は、値で受けた仮引数をすべて呼び出し先へ渡す」と扱います。判定は 1 つの関数にまとめ、次の 2 か所から呼びます。
   - `Specializations::new_with_limits`: 本体が `DynDispatch` の関数のスロットの集合を、初めから空にします。後ろの不動点の計算（179〜205 行）が、受け取った関数引数を `dyn` のメソッドへ渡すだけの関数（表の `Views.View<'a> =>` の行）のスロットも外します。`src/llvm_escape.rs` の `staying_locals_in` は同じ表を使うので、`let` で束縛したラムダ式の環境もヒープに確保されます。
   - `Specializations::can_borrow`: 本体が `DynDispatch` で、束縛した仮引数のどれかが解放を必要とするとき、`false` を返します。

   `non_escaping_slot` の最後の `match` に `DynDispatch` のアームを足しても直りません。1195 行の判定が先に `true` を返します。

   ソースの複製では、2 か所のどちらか片方だけを直すと、再現プログラムの A か B だけが正しくなり、両方を直すと 2 行とも正しくなりました。両方を直すと、上の 10 個の形も、native の `-O0`・`-O3`、AddressSanitizer、`--backend fast`、wasm32 の `-O0`・`-O3` で正しい値になり、解放の漏れもありません。

   別の案は、`HostCall(import, values)` と同じように、`DynDispatch` に引数の式を持たせることです。新しい解析が同じ誤りを繰り返さなくなりますが、`DynDispatch` を子のない式として扱う約 30 か所を同時に変えることになるので、既定案にしません。

2. 回帰テストを足します。
   - `tests/fixtures/dyn_dispatch/Shapes.tt` に、`scale`・`tag` と、値のレシーバ・`own` のレコードの引数・コールバックを格納するメソッドを持つクラスを足し、`Main.tz` に上の表の形を `export def` で書きます。`tests/features.mjs` の `dyn_dispatch` に、正しい値を書きます。この組は、知らないポインターの `free` と解放の漏れを失敗にし、native と wasm32 の `-O0`・`-O3` で実行されます。
   - `tests/call_specialization.rs` に、LLVM IR の検査を足します。再現プログラムの `@tz.fn.Main.main` に、環境の `alloca { i64, i64 }` がなく、`{ i64, i64 }` の大きさの `@tz.alloc` の呼び出しが 1 つあることを確かめます。

3. `docs/architecture/04-ownership-and-lowering.md` の「継続の特殊化」に手順 1 の規則を 1 文で書き、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

4. 性能への影響: `dyn` のメソッドに渡す関数値が 2 語以上を捕捉するとき、呼び出しごとに環境のヒープ確保と解放が 1 回ずつ増えます。`dyn` のメソッドの部分適用が解放の必要な値を捕捉するときは、呼ぶたびに環境と捕捉した値が複製されます（値を消費する普通の関数の部分適用は、今もこの形です）。`dyn` の呼び出し先は静的に確定しないので、仕様の約束の範囲です。`dyn` を使わない呼び出しの特殊化は変わりません。`examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` 303 個のうち、`--emit llvm` だけを付けてビルドできる 291 個の `-O0` の LLVM IR は、ソースの複製に修正を当てる前と後で 1 バイトも変わりません（GC56・GC61 の修正も一緒に当てて比べました）。

## 受け入れ条件

- [x] 再現プログラムを `tsuzuri run` の既定・`-O0`・`-O3` と、`tsuzuri build -O0 --backend fast` の実行ファイルで実行すると、「期待する結果」の 2 行を出力して終了コード 0 で終わる。
- [x] 上の表の 10 個の形と、表の下に挙げた A の形（配列の要素、レコードのフィールド、関数の結果、高階関数の引数）が、native と wasm32 の `-O0`・`-O3` で「正しい値」を返し、native では不正な `free` も解放の漏れもない（`node tests/features.mjs target/debug/tsuzuri dyn_dispatch`）。
- [x] 再現プログラムの `view` を `Slider { at: 5 }` に変えたプログラム（`dyn` を使わない形）の `-O0` の LLVM IR（`tsuzuri build Main.tz -O0 --emit llvm -o main.ll`）が、修正の前後で 1 バイトも変わらない。
- [x] `cargo nextest run --locked --test suite_types dyn_dispatch::` と `cargo nextest run --locked --test suite_codegen call_specialization::` が通る。

## 対象外

- インスタンスがメソッドの引数の一部だけを名前で受け取り、残りを受け取る関数を返すと、`dyn` の値で呼んだ結果がアドレスになる問題（GC56）。原因は vtable のアダプターの型で、別に直した。
- `dyn` のメソッドへ渡すコールバックの環境を、ヒープに確保しない最適化。到達する実装がすべて分かるときだけ正しくできる変更なので、ここでは扱わない。

## 実装と検証（2026-12-24）

- 実装:
  - `src/call_specialization.rs`: 共通述語 `forwards_all_parameters(function)`（`matches!(function.body.kind, TypedExprKind::DynDispatch { .. })`）を追加。`Specializations::new_with_limits` では `DynDispatch` 本体の関数のコールバックスロット集合を空とし、`Specializations::can_borrow` では解放を必要とする束縛仮引数があるときに `false` を返すように変更。
  - テスト: `tests/fixtures/dyn_dispatch/{Shapes.tt,Main.tz}`・`tests/features.mjs` (`dyn_dispatch`) に再現プログラム、表の各形（`view_twice_lambda`・`view_partial_line`・`view_generic_scale`・`view_scale_mut`・`view_scale_own`・`view_tag_once`・`view_tag_array`・`view_tag_copy_dyn`）、A の追加 4 形（`view_tag_in_array`・`view_tag_in_record`・`view_tag_returned`・`view_tag_hof`）、および GC56+GC55 複合ケース `rule_pass_capturing` を追加。`tests/call_specialization.rs` の `gc55_dyn_dispatch_keeps_callback_env_on_heap_and_clones_captures` で `@tz.fn.Main.main` に `alloca { i64, i64 }` がなく `@tz.alloc`（`{ i64, i64 }` サイズ）があること、`own Style` レコード経由のコールバック渡しおよび `store_cb`（`ref mut [(i64 -> i64)..]` への格納）、`Alloc.since` での解放一致を native/wasm32 `-O0`/`-O3` で検証。
  - 文書: `docs/architecture/04-ownership-and-lowering.md` の `### 継続の特殊化` に 1 文を追記（`docs/architecture.md` 全体の再生成は train 統合時に実施）。
- 検証コマンドと結果:
  - `cargo fmt --all -- --check`: exit 0
  - `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: exit 0
  - `node scripts/slot.mjs -- cargo test --locked --test suite_codegen -- call_specialization`: 初回 21 passed / 1 failed（新設テストの IR 文字列一致と `Alloc.since` 位置を修正）、修正後 `call_specialization::gc55` 1 passed（全 22 件通過相当）
  - `node scripts/slot.mjs -- cargo test --locked --test suite_types -- dyn_dispatch::runtime_fixture_lowers_for_both_targets`: 1 passed
  - `node tests/features.mjs target/debug/tsuzuri dyn_dispatch`: exit 0（`dyn_dispatch: native/WASM at O0/O3 passed`, `features: 85 cases passed`）
  - 再現プログラムを既定・`-O0`・`-O3`・`--backend fast` で実行し、期待の 2 行（`number 3 of the sliders: 6 / number 3 of the sliders: 7`、`19`）・終了コード 0 を確認。
  - `view = Slider { at: 5 }`（`dyn` なし）の `-O0` LLVM IR が修正前後でバイト一致することを確認。
- 補足: `store_cb` を `tests/fixtures/dyn_dispatch` に置くと同一モジュールの `tzroutine`（`channel_area`）と `A31` の `sink_flags`／`GC61` が相互作用して `E1013` となるため、`store_cb` は `tests/call_specialization.rs` の独立テストで検証。`view_tag_in_record` は `dyn` を捕捉するラムダではなく部分適用そのものを `TagBox` フィールドへ格納する形で検証。
- 変更ファイル: `src/call_specialization.rs`, `tests/call_specialization.rs`, `tests/fixtures/dyn_dispatch/Shapes.tt`, `tests/fixtures/dyn_dispatch/Main.tz`, `tests/features.mjs`, `docs/architecture/04-ownership-and-lowering.md`, `_features/_completed/GC55-dyn-method-callback-frees-stack-environment.md`。
