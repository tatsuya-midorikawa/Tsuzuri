# GB10: `$"{price:.2} …"` のように `d128`・`f128` を小数の桁数付きで埋め込み、同じ補間の後のプレースホルダーで `return`・`break`・`continue`・例外が起きると、書式のバッファ（`d128` では約 6 KB）が毎回漏れる

| 項目 | 内容 |
| --- | --- |
| ID | GB10 |
| 分類 | 不具合（メモリの解放漏れ。評価を終えた一時値の一覧への登録漏れ） |
| 優先度 | P1（`d128`・`f128` の桁数付きの書式と、後のプレースホルダーの途中で抜けるコードの組み合わせに限られる。wasm32 では、既定の設定で 2,600 回抜けると 16 MiB の上限に達し、正しいプログラムがトラップする。native ではメモリが増え続ける） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW16](../../_perfs/_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) |
| 関連 | PM03（D18 に、この登録漏れを「直していない」と記録している）・PR04・D13・B11 |
| 親 | [PW16](../../_perfs/_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) |
| 状態 | done |
| 起票 | 2026-12-23（一時値の一覧に登録されない確保を探して見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正と 2 のテストは、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様どおりに解放する修正で、言語の意味も文書の約束も変えない） |
| 影響 | `$"…"` と `u8$"…"` の、書式のバッファが 512 バイトを超えるプレースホルダー。native と wasm32 の全最適化レベル、`--backend fast` |
| 主な影響ファイル | `src/llvm_display.rs`（`number_piece`）, `tests/fixtures/interpolation_temporaries/Main.tz`, `tests/features.mjs`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
// `n` が奇数のときは、2 つ目のプレースホルダーの途中で関数を抜ける
def label :: d128 -> i64 -> i64 = \price n ->
    let text = $"{price:.2} x {({ if n % 2 == 1 then return 0; n })}"
    text.length

def main :: unit -> i32 = \() ->
    let start = Alloc.snapshot ()
    let stay = label 12.5qm 4
    let middle = Alloc.since start
    let leave = label 12.5qm 5
    let all = Alloc.since start
    do! IO.puts $"4: {stay}, allocated {middle.allocs}, freed {middle.frees}"
    do! IO.puts $"5: {leave}, allocated {all.allocs - middle.allocs}, freed {all.frees - middle.frees}"
    0
```

- 実際の結果: 既定、`-O0`、`-O3`、`-O0 --backend fast` で同じです。値は正しく、途中で抜けた呼び出しだけ、確保した 1 つが解放されません。

```text
$ tsuzuri run Main.tz --allocator counting
4: 9, allocated 1, freed 1
5: 0, allocated 1, freed 0
```

wasm32 では、漏れたバッファがメモリの上限（既定は 16 MiB）に達すると、確保がトラップします。次のテストは native では 2 つとも通り、wasm32 では `leave` が失敗します。

```text
def label :: d128 -> i64 -> i64 = \price n ->
    let text = $"{price:.2} x {({ if n % 2 == 1 then return 0; n })}"
    text.length

def total :: i64 -> i64 -> i64 = \rounds n ->
    let mut sum = 0
    for _ in 0 ..< rounds do
        sum = sum + label 12.5qm n
    sum

test "stay" = assert (total 100000 4 == 900000)
test "leave" = assert (total 3000 5 == 0)
```

```text
$ tsuzuri test Main.tz --target wasm32
ok 1 - Main stay
not ok 2 - Main leave
  failure: trapped or exited with code 1
```

反復が 2,500 回なら通り、2,600 回で失敗します。`--wasm-max-memory 32MiB` を付けると、3,000 回でも通ります。native の既定の設定で 100,000 回抜けると、常駐メモリの最大値は 732 MB です（抜けない場合は 1.5 MB）。Linux と Windows では確かめていません。

- 期待する結果と根拠: 途中で抜けた呼び出しも、確保した数と同じ数を解放するはずです。`docs/language/05-control-and-expressions.md` は次のように書いています。
  - 「早期リターン（`return`）」: 「`<expr>` を先行評価したのち、評価途中の未解放一時値を生成の逆順に解放し、続いて（中略）解放してから関数を終了します。」
  - 「for / while」（`break`・`continue` と、`try` が受け止める例外）: 「評価済みの所有ローカル変数、パターンマッチで生成された一時値、およびコレクション構築の途中で生成された中間データは、ジャンプが実行される直前に漏れなく安全に解放されます。」

- 原因（行番号は HEAD `53d32133` のもの）: `src/llvm_display.rs` の `number_piece`（481 行）は、`format_capacity`（31 行）が 512 バイトを超えると、`@tz.alloc` でバッファを確保します（489 行）。バッファは `Piece` の `owned`（`Owned::Buffer`）にだけ入り、すべてのプレースホルダーを評価して結果へコピーした後に解放されます（`interpolation` の 169 行、`compact_interpolation` の 317 行）。
後のプレースホルダーで抜けるとき、`drop_on_jump`（`src/llvm/emitter_expr.rs` の 7506 行）が解放するのは、`self.temporaries` の値とスコープの変数だけです。表示した文字列は `remember_temporary` で登録されます（448・475・599 行）が、このバッファは登録されません。

バッファの大きさは、固定小数の書式（`.2`・`.3f`）では「16 + 型ごとの桁数 + 精度」です。`d128`（6145 桁）と `f128`（4933 桁）はどの精度でも 512 バイトを超えます。`f64` は精度 188 以上、`d64` は 112 以上、`f64` の指数形式（`.489e`）は 489 以上で超えることを、実行して確かめました。

- 同じ原因のほかの形: 引数が奇数なら後のプレースホルダーで抜け、偶数なら抜けません。

```text
def by_return :: i64 -> i64 = \n -> ($"{12.5qm:.2} {({ if n % 2 == 1 then return 0; n })}").length
def by_raise :: i64 -> i64 = \n ->
    match (try $"{12.5qm:.2} {@checked (n % 2 * 4611686018427387904 * 2)}" with | e -> e) with
    | Ok text -> text.length
    | Error _ -> 0
def by_continue :: i64 -> i64 = \n ->
    let mut sum = 0
    for i in 0 ..< 10 do
        sum = sum + ($"{12.5qm:.2} {({ if n % 2 == 1 then continue; i })}").length
    sum
def by_break :: i64 -> i64 = \n ->
    let mut sum = 0
    for i in 0 ..< 10 do
        sum = sum + ($"{12.5qm:.2} {({ if n % 2 == 1 then break; i })}").length
    sum
def two_buffers :: i64 -> i64 = \n ->
    let wide: f128 = 1.5
    ($"{12.5qm:.2} {wide:.3f} {({ if n % 2 == 1 then return 0; n })}").length
def inner_literal :: i64 -> i64 = \n -> ($"{12.5qm:.2} {$"{12.5qm:.3} {({ if n % 2 == 1 then return 0; n })}"}").length
def utf8_literal :: i64 -> i64 = \n -> (u8$"{12.5qm:.2} {({ if n % 2 == 1 then return 0; n })}").length
def long_f64 :: i64 -> i64 = \n -> ($"{1.5:.188} {({ if n % 2 == 1 then return 0; n })}").length
def long_d64 :: i64 -> i64 = \n -> ($"{1.5m:.112} {({ if n % 2 == 1 then return 0; n })}").length
def long_exponent :: i64 -> i64 = \n -> ($"{1.5:.489e} {({ if n % 2 == 1 then return 0; n })}").length

def lost :: own (i64 -> i64) -> i64 -> i64 -> i64 = \f n expected ->
    let start = Alloc.snapshot ()
    let value = f n
    let spent = Alloc.since start
    assert (value == expected)
    spent.allocs - spent.frees
```

`lost (\n -> by_return n) 3 0` のように、引数 `3` で呼んだときに解放されない数は次のとおりです（既定、`-O0`、`-O0 --backend fast` で同じ）。引数 `4` では、どれも 0 です。

| 関数 | 解放されない数（`3`） | 値（`3`） | 値（`4`） |
| --- | --- | --- | --- |
| `by_return` | 1 | 0 | 7 |
| `by_raise`（`try` が受け止める例外） | 1 | 0 | 7 |
| `by_continue` | 10（反復ごとに 1） | 0 | 70 |
| `by_break` | 1 | 0 | 70 |
| `two_buffers` | 2 | 0 | 13 |
| `inner_literal`（プレースホルダーの中の補間で抜ける） | 2 | 0 | 14 |
| `utf8_literal` | 1 | 0 | 7 |
| `long_f64` | 1 | 0 | 192 |
| `long_d64` | 1 | 0 | 116 |
| `long_exponent` | 1 | 0 | 495 |

抜けるプレースホルダーが書式付きのプレースホルダーより前にある形、後の値を先に `let` で束縛する形、桁数のない `{price}`、512 バイト以下の書式（`f64` の `.2` など）は漏れません。

- 見つけ方: コード生成が `self.temporaries` に登録せずに持つ確保のうち、持ったまま別の式を評価するものを、ソースを読んで探しました。配列・リストのリテラル、`Rc.new`、`dyn` の作成、出力の関数は正しく、見つかったのは `number_piece` だけです（一括処理の `src/llvm_bulk.rs` と `Parallel` は調べていません）。プレースホルダーを左から右へ評価する短いモデルと、直した規則ではどの並びのどの位置で抜けても漏れないことの証明は、[GB10-appendix-model.md](GB10-appendix-model.md) にあります。

## 進め方

1. `number_piece` の、`@tz.alloc` で確保する分岐で、バッファを一時値として登録します。
   - `can_jump_out()` が真のときだけ、`Type::Array(Type::Integer(8, false))` の値（データが `buffer`、長さが `capacity`）を `insertvalue` で作り、`remember_temporary` に渡します。この型の解放は、データのポインターを `@tz.free` に渡すだけなので、`Owned::Buffer` の解放と同じです。
   - 補間の最後の `@tz.free`（169・317 行）は変えません。その後は、補間の式が終わるまでジャンプがなく、式が終わると `expression_mode` が一覧を元の長さに戻すので、二重には解放されません。
   - 数値の書式を、すべてのプレースホルダーを評価した後に作る案は採りません。登録は要らなくなりますが、`interpolation` と `compact_interpolation` の両方で、プレースホルダーの走査を 2 回に分ける必要があります。

2. 回帰テスト: `tests/fixtures/interpolation_temporaries/Main.tz` に、上の 10 個の関数と、`by_return 3` を 3,000 回呼ぶ `leave_loop` を `export def` で足し、`tests/features.mjs` の `interpolation_temporaries` の `cases` に、引数 `3` と `4` の値を書きます。native の `-O0`・`-O3` では呼び出しごとに解放漏れが検査され、wasm32 では `leave_loop` がトラップしないことが検査されます。直す前のコンパイラは、native の解放漏れの検査で失敗します。

3. `docs/architecture/03-frontend-and-types.md` の「文字列補間と書式指定」に、`@tz.alloc` で確保した作業バッファも、後のプレースホルダーで抜けるときに解放する一時値として登録することを足し、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

4. 性能: `examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` 303 個のうち、`--emit llvm` だけを付けてビルドできた 291 個の `-O0` の LLVM IR は、手順 1 の修正の前後で 1 バイトも変わりませんでした。

## 受け入れ条件

- [x] `Main.tz` を `tsuzuri run --allocator counting` の既定・`-O0`・`-O0 --backend fast` で実行すると、2 行目が `5: 0, allocated 1, freed 1` になり、1 行目は変わらない。
- [x] `stay` と `leave` のテストが、`tsuzuri test` の native と `--target wasm32` の両方で通る。
- [x] 表の 10 個の関数が、引数 `3` と `4` で表の値を返し、解放されない数がどれも 0 になる（`node tests/features.mjs target/debug/tsuzuri interpolation_temporaries`）。
- [x] `tsuzuri build benchmarks/apps/Main.tz -O0 --emit llvm -o apps.ll` の出力が、修正の前後で 1 バイトも変わらない。
- [x] ジャンプもループもない関数の `$"{price:.2}"` の `-O0` の IR が、修正の前後で変わらない。
- [x] `cargo nextest run --locked --test suite_frontend string_interpolation::` が通る（本レーンでは `cargo test --locked --test suite_frontend string_interpolation::` で検証、ワークスペース全体の T2 は Phase 2 で実行）。

## 対象外

- コールバックを入れたレコードの引数が、同じ場面で二重に解放されるか漏れる不具合。GB01 で直す。
- `format_capacity` の見積もりを小さくして、`d128`・`f128` のバッファをスタックに置くこと。確保の回数を減らす変更で、漏れの修正とは別に考える。

## 実装と検証（2026-12-25）

- 実装:
  - `src/llvm_display.rs`（`number_piece`）: `@tz.alloc` で作業バッファ（`capacity > 512`）を確保する分岐で、`self.can_jump_out()` が真のときに `%tz.array`（field 0: `ptr {buffer}`, field 1: `i64 {capacity}`）を `insertvalue` で構築し、`Type::Array(Box::new(Type::Integer(8, false)))` として `self.remember_temporary(&byte_array, &array, &[])` に登録するようにした。
  - 補間末尾の `@tz.free` はそのまま残し、通常の完了経路では `expression_mode` が `self.temporaries` を元の長さへ戻すため二重解放は起きない。
  - テスト: `tests/fixtures/interpolation_temporaries/Main.tz` に `gb10_by_return`, `gb10_by_raise`, `gb10_by_continue`, `gb10_by_break`, `gb10_two_buffers`, `gb10_inner_literal`, `gb10_utf8_literal`, `gb10_long_f64`, `gb10_long_d64`, `gb10_long_exponent`, `gb10_leave_loop` を追加し、`tests/features.mjs`（`interpolation_temporaries`）に全ケースを追加した。
  - 文書: `docs/architecture/03-frontend-and-types.md`（「文字列補間と書式指定」）にヒープ領域の作業バッファ登録を追記した。`docs/architecture.md` と `node scripts/gen-docs.mjs` は統合フェーズへ遅延。言語仕様・`tsuzuri-docs` は修正後の動作と一致するため変更なし。
- 検証コマンドと結果:
  - 再現確認（修正前 `74bfa6c3`）: `tsuzuri run target/scratch/gb10/repro/Main.tz --allocator counting` -> `4: 9, allocated 1, freed 1` / `5: 0, allocated 1, freed 0`。
  - `cargo fmt --all -- --check`: passed。
  - `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: passed。
  - `node scripts/slot.mjs -- cargo build --locked`: passed。
  - `tsuzuri run target/scratch/gb10/repro/Main.tz`（既定 / `-O0` / `-O0 --backend fast`、`--allocator counting`）: すべて `4: 9, allocated 1, freed 1` / `5: 0, allocated 1, freed 1`。
  - `tsuzuri test target/scratch/gb10/wasm/Main.tz`（native / `--target wasm32`）: どちらも `2 passed; 0 failed; 0 ignored`。
  - `diff -u apps-before.ll apps-after.ll` / `diff -u nojump-before.ll nojump-after.ll`（`-O0 --emit llvm`）: 差分 0 バイト。
  - `node tests/features.mjs target/debug/tsuzuri interpolation_temporaries`: `native/WASM at O0/O3 passed`、`features: 60 cases passed`。
  - `cargo test --locked --test suite_frontend string_interpolation::`: `18 passed; 0 failed; 0 ignored`。
- 変更ファイル:
  - `src/llvm_display.rs`
  - `tests/fixtures/interpolation_temporaries/Main.tz`
  - `tests/features.mjs`
  - `docs/architecture/03-frontend-and-types.md`
  - `_features/_completed/GB10-jump-leaks-formatted-hole-buffer.md`
  - `_features/_completed/GB10-appendix-model.md`
- チケットからの逸脱: なし（`cargo nextest` の代わりに `cargo test --locked --test suite_frontend string_interpolation::` を実行。`gen-docs.mjs` とワークスペース全体 T2 は Phase 2 で実行）。
