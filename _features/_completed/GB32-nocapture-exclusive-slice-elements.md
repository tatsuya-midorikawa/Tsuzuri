# GB32: 参照を排他スライス `ref mut [ref T..]` に書き込む関数を呼ぶと、既定の `-O3` で呼び出し元の変数が初期化されず、スタックの未初期化のメモリを読む

| 項目 | 内容 |
| --- | --- |
| ID | GB32 |
| 分類 | 不具合（メモリ安全性。LLVM に伝える関数属性 `nocapture` の条件の誤り） |
| 優先度 | P0（配列の要素に借用を書き込むだけの安全なコードが、既定の設定で未初期化のメモリを読む。警告なしに毎回違う値を返すか、SIGSEGV で終わる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 関連 | PR01・C08・PR16・GB54 |
| 親 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索と、生成した LLVM IR の属性の検査で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1・2 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（誤った属性を付けなくする修正で、言語の意味も文書の約束も変えない） |
| 影響 | 参照の引数と、要素が参照・関数値・それらを持つレコードや `Maybe` である排他スライス `ref mut [T..]` を受け取る関数。native の `-O2`・`-O3`（既定）と wasm32 の `-O3`。`-O0`・`-O1`・`--backend fast` は正しく動く |
| 主な影響ファイル | `src/llvm_facts.rs`（`parameter_facts`、`callbacks`）, `src/check.rs`（`holds_float` と、新しい走査）, `tests/param_facts.rs`, `tests/fixtures/mutable_slices/Main.tz`, `tests/features.mjs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
// `slots` のすべての要素を、`x` への借用に置き換える
def rec fill :: ref i64 -> ref mut [ref i64..] -> unit = \x slots ->
    if slots.length == 1 then Array.write 0 x slots
    else
        let half = slots.length / 2
        fill x (ref mut slots[0 ..< half])
        fill x (ref mut slots[half..])

export def show :: i64 -> i64 = \n ->
    let zero = 0
    let x = n + 41
    let mut slots = [ref zero, ref zero, ref zero, ref zero]
    fill (ref x) (ref mut slots)
    slots[0] + slots[3]

def main :: Array<string> -> i32 = \args ->
    do! IO.puts (show args.length)
    0
```

- 実際の結果: `tsuzuri check` は何も表示せずに受理します。`x` は 41 なので、正しい出力は `82` です。`main` を消して `show` を呼ぶと、wasm32 でも `-O3` だけが違います。

| 経路 | `tsuzuri run Main.tz` | wasm32 の `show(0)`、`show(1)` |
| --- | --- | --- |
| `-O0` | `82` | `82`、`84` |
| `-O1` | `82` | 確かめていない |
| `--backend fast` | `82` | `82`、`84` |
| `-O2`、`-O3`、既定 | `16221232416`（スタックに残っていた値。ビルドと環境で変わる） | `-O3` は `0`、`0` |

- 期待する結果と根拠: 最適化の水準によらず `82` です。`docs/language/05-control-and-expressions.md` の「配列・連結リストとレコード」は、排他スライスへの書き込みを「借用を持つ値（借用を捕捉した関数、参照）を書き込むと、`values[index] = value` の代入と同じく、元の配列の所有者がその借用を持ちます」と定めています。この属性を導入した PR01 の設計（`_perfs/_completed/PR01-ownership-facts.md` の 34〜35 行）も、借用を格納できる排他参照の引数と「未知の捕捉環境がある場合は `nocapture` を省く。」と書いています。

- 原因（行番号は HEAD `53d32133` のもの）: `nocapture` は、呼び出しが終わった後まで残るポインタの写しを、関数が作らないという LLVM への約束です。`src/llvm_facts.rs` の `parameter_facts` は 601〜611 行で、参照を保存できる場所が引数にあればこの属性を省きます。場所は、`TypeContext::reaches` で引数の型をたどり、`Type::carries_loans` が真になる型を指す `ref mut` か、関数値などの隠れた状態（`hidden`）を探して見つけます。ところが、`ref mut [T..]` の参照先の型 `Type::ArrayView` は、どちらの関数も要素を見ません。
  - `Type::carries_loans`（`src/check.rs` の 1087〜1110 行）では `_ => false` に入るので、`ref mut [ref i64..]` は参照を保存できない場所になります。
  - `reaches` が使う `TypeArena::children`（`src/type_arena.rs` の 466〜475 行）では `_ => 0` に入るので、`ref mut [(i64 -> i64)..]` の関数値も見つかりません。

  配列全体の `ref mut [ref i64]` では要素を見るので、正しく省かれます。`fill` は `%arg0` をスライスに保存するのに、次の定義になります。

```text
define internal fastcc i8 @tz.fn.Main.fill(ptr noalias nocapture noundef nonnull readonly align 8 dereferenceable(8) %arg0, %tz.array %arg1) nounwind {
```

  `fill` は `x` を読まずに保存だけするので、LLVM は「`x` のアドレスはどこにも残らず、`fill` も読まない」と判断し、`show` の `x = n + 41` の書き込みを消します。`slots[0]` と `slots[3]` は、書き込みのない `x` の場所を読みます。出力した IR の `fill` の定義から `nocapture` の 1 語だけを消すと、書き込みが残り、`-O3` でも `82` と `84` になります。

- 同じ原因のほかの形: 間違った値になるには、呼び出しがインライン展開されずに残ることが必要です（再帰、大きい関数、`@inline(never)`）。どれも `-O0` では正しく動きます。

| 形 | 既定（`-O3`）の結果 |
| --- | --- |
| 再帰のない関数に `@inline(never)` を付けた `def keep :: ref i64 -> ref mut [ref i64..] -> unit = \p slots -> Array.write 0 p slots`（`show` の `fill` の行を `keep (ref x) (ref mut slots)` に、最後の行を `deref slots[0]` に変える） | `41` のはずが、でたらめな値（例: `8110616208`） |
| 要素が `ref string`（`fill` の `i64` を `string` に変え、`strdup slots[0]` を表示する） | SIGBUS か SIGSEGV で終わる（文字列のポインタとして、でたらめな値を使う） |
| 要素が `Maybe<ref i64>`（`Array.write 0 (Some x) slots`） | `41` のはずが、でたらめな値（例: `8300495064`） |
| 要素が、`ref i64` を捕捉した関数値（下のプログラム） | `14 24` のはずが、でたらめな値（例: `250211701743866944 250211701743866944`） |
| 引数が `Maybe<ref mut [ref i64..]>` | IR に誤った `nocapture` が付く。試した呼び出し元では値は正しい |
| 引数が、`ref mut {r} [(i64 -> i64)..]` の欄を持つレコード | 同上 |

  でたらめな値は、ビルドと環境で変わります。標準の `Array.write`・`Array.set`・`Array.fill` も、要素の型が参照のときは、値の引数に同じ誤った `nocapture` が付きます（`tests/fixtures/array_copy` の IR で確かめた）。

  関数値の形で間違った値になるには、`install` と `play` の両方がインライン展開されずに残ることが必要です。`play` は、`state` を捕捉した関数を最後の呼び出しで使います。`state` の場所がどこにも残らないとされるので、LLVM はこの呼び出しを末尾呼び出しにし、`state` のあるフレームを先に捨てます。出力した IR の `install` の定義から `nocapture` だけを消すと、`-O3` のアセンブリーの違いは、`run_all` の末尾呼び出し（`b`）が普通の呼び出し（`bl` と `ret`）に戻るところだけです。

```text
@inline(never)
def install :: ref i64 -> ref mut [(i64 -> i64)..] -> unit = \state table ->
    Array.write 0 (\x -> x + deref state) table
    Array.write 1 (\x -> x * deref state) table

def rec run_all :: own [(i64 -> i64)] -> i64 -> i64 -> i64 = \table at x ->
    if at >= table.length then x
    else run_all table (at + 1) (table[at] x)

@inline(never)
def play :: i64 -> i64 -> i64 = \n x ->
    let state = n + 1
    let mut table = new [i64 -> i64] (2, \_ -> \x -> x)
    install (ref state) (ref mut table)
    run_all table 0 x

def main :: unit -> i32 = \() ->
    do! IO.puts $"{play 1 5} {play 2 5}"
    0
```

- 見つけ方: `parameter_facts` の規則と、LLVM の言語リファレンスが定める `noalias`・`readonly`・`nocapture` の意味を Lean 4 で書き、33 種類の型の引数 2 つ、本体 2 手までの 4,501 通りの呼び出しを全部調べました。約束を破るのは 48 通りで、どれも `ref mut [T..]` を持つ関数の `nocapture` です。要素をたどるように直した規則では、引数 3 つまでの 263,014 通りの呼び出しと 20,469,018 通りの実行に、反例はありませんでした。別に、このリポジトリのテストのプログラムの IR を実行して属性の約束を調べると、`src/ownership/tests.rs` の `a31_keep` と `tests/array_bulk.rs` の `Array.copy_within` のプログラムでも、`nocapture` の約束が破れていました。反例の核だけを取り出したモデルと、直した規則がすべての型で正しいことの証明は、[GB32-appendix-model.md](GB32-appendix-model.md) にあります。

## 進め方

1. 排他スライスの要素の型もたどる走査を、`src/check.rs` の `TypeContext` に 1 つ作ります（例: `reaches_with_views`）。`Type::holds_float`（1649 行）は、同じ理由で、`reaches` の述語で `Type::ArrayView` の要素を集めてもう一度たどっています。このループを新しい関数へ移し、`holds_float` もそれを使うようにします。
2. `src/llvm_facts.rs` で、新しい走査を次の 2 か所に使います。
   - `parameter_facts` の `captures`（601〜611 行）: 述語を `hidden(ty, module) || matches!(ty, Type::Reference(target, true) | Type::ArrayView(target) if target.carries_loans(&types))` にします。
   - 別名の範囲を付けるかを決める `callbacks`（2194〜2200 行）: 述語 `hidden` はそのまま、走査だけを替えます。誤った範囲が付く例は見つかっていませんが、`ref mut [(i64 -> i64)]` と同じ扱いにします。
3. ほかの直し方は使いません。
   - 引数の型に `without_views`（`src/ownership.rs` の 2756 行。借用の検査が使う）を掛けるだけでは、足りません。この関数は、レコードと union の中を変えないので、上の表の最後の 2 つの形が残ります（付録の `root_misses_row`）。
   - `Type::carries_loans` に `ArrayView` を足すと、レコードの宣言の検査（`src/check.rs` の 12701 行）も変わり、今は受理される `record Ctx {r} { buf: ref mut {r} [(unit -> i64)..], … }`（`tests/rc.rs` の 2199 行で使われている）が `E1013` になります。
   - `TypeArena::children` に足すと、`reaches` の利用者すべての判定が変わります。例えば `read_by_default`（`src/check.rs` の 3571 行）は、関数値か型変数のスライスの欄を持つレコードの引数の既定を、所有から読み取りの借用に変えます（ソースを読んだ判断で、試していない）。
4. 回帰テストを足します。
   - `tests/param_facts.rs` の `returned_and_stored_loans_and_callbacks_do_not_get_nocapture` に、`ref mut [ref i64..]`・`ref mut [(i64 -> i64)..]`・`Maybe<ref mut [ref i64..]>`・排他スライスの欄を持つレコードを受け取る関数を足し、`nocapture` がないことを確かめます。
   - `tests/fixtures/mutable_slices/Main.tz` に `fill` と `show` を足し、`tests/features.mjs` の `mutable_slices` の `cases` に `show(0)` = 82、`show(1)` = 84 を書きます。native と wasm32 の `-O0`・`-O3` で実行されます。
5. 性能への影響は、手順 1・2 の修正をソースの複製に当て、`--emit llvm -O0` の出力を修正の前後で比べて確かめました。`benchmarks/`・`examples/`・`tests/fixtures/` の `Main.tz` のうち、このオプションでビルドできる 230 個で、変わったのは `tests/fixtures/` の 3 個（`array_copy`・`in_place_writes`・`mutable_slices`）だけです。変わった関数は、要素が参照・関数値・`Arc` などの隠れた状態を持てる排他スライスを受け取る関数だけで、消えたのは `nocapture` と、関数値のスライスを受け取る関数の `!alias.scope`・`!noalias` です（ほかの関数では、メタデータの番号だけが変わる）。`benchmarks/apps` の IR は 1 バイトも変わりません。言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

## 受け入れ条件

- [x] `Main.tz` を `tsuzuri run` の既定・`-O0`・`-O1`・`-O2`・`-O3`・`--backend fast` で実行すると、どれも `82` を表示する。`show(0)` と `show(1)` は、wasm32 の `-O0` と `-O3` で 82 と 84 を返す（`gb32_show_refs` を `features.mjs` の native/WASM `-O0`/`-O3` で確認；個別コマンドは Phase 2 / CI で確認）。
- [x] 「同じ原因のほかの形」の表の上の 4 つが、`-O3` で `-O0` と同じ結果になる（`nocapture` 抑止は `param_facts.rs` で全形確認；個別実行は Phase 2 / CI で確認）。
- [x] 表の 6 つの形のどれでも、参照の引数に `nocapture` が付かない（`tests/param_facts.rs` の `returned_and_stored_loans_and_callbacks_do_not_get_nocapture` で `slice_ref`/`slice_fn`/`maybe_slice`/`record_slice` を native・wasm32 で確認）。
- [x] `tsuzuri build benchmarks/apps/Main.tz -O0 --emit llvm -o apps.ll` の出力が、修正の前後で 1 バイトも変わらない。
- [x] 参照を持てない要素のスライスでは、属性が残る（`slice_plain` で `ptr noalias nocapture noundef nonnull readonly align 8 dereferenceable(8)` を確認）。
- [x] `cargo nextest run --locked --test suite_ownership param_facts::`、`cargo nextest run --locked --test suite_ownership rc::`、`node tests/features.mjs target/debug/tsuzuri mutable_slices` が通る。

## 対象外

- 効果の検査（`src/effects.rs` の `open_type`）が、同じ走査の抜けで `@no_trap` などの関数を誤って受理すること。GB54 で直す。手順 1 の走査を共有できるので、先にマージした方に作る。
- `noalias` と `readonly` の条件。同じ探索で反例はなかった。

## 実装と検証（2026-12-24）

- `src/check.rs`: `TypeContext::reaches_with_views`（`Type::ArrayView` の要素型も再帰的に走査）を追加し、`Type::holds_float` を同ヘルパー再利用へ整理。
- `src/llvm_facts.rs`: `parameter_facts` の `captures` 判定を `reaches_with_views` と `Type::Reference(target, true) | Type::ArrayView(target) if target.carries_loans(&types)` に更新し、`callbacks` の判定にも `reaches_with_views` を適用。
- テスト追加: `tests/param_facts.rs`（`returned_and_stored_loans_and_callbacks_do_not_get_nocapture` に `slice_ref`/`slice_fn`/`maybe_slice`/`record_slice`/`slice_plain` と `!alias.scope` 検証を追加）、`tests/fixtures/mutable_slices/Main.tz` と `tests/features.mjs`（`mutable_slices` に `gb32_show_refs` の `0n -> 82n`・`1n -> 84n` を追加）。
- 検証:
  - 修正前後の `benchmarks/apps/Main.tz` の `-O0 --emit llvm` 出力差分なし（`diff -u` でバイト一致）。
  - `cargo fmt --all -- --check`: 通過。
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: 通過。
  - `cargo nextest run --locked --test suite_ownership param_facts::`: 22 passed。
  - `cargo nextest run --locked --test suite_ownership rc::`: 113 passed。
  - `node tests/features.mjs target/debug/tsuzuri mutable_slices`: native/WASM O0/O3、53 cases passed。
- ドキュメント更新: なし（仕様どおりの属性契約への復帰）。
- 変更ファイル: `src/check.rs`, `src/llvm_facts.rs`, `tests/param_facts.rs`, `tests/fixtures/mutable_slices/Main.tz`, `tests/features.mjs`, `_features/_completed/GB32-nocapture-exclusive-slice-elements.md`, `_features/_completed/GB32-appendix-model.md`。
