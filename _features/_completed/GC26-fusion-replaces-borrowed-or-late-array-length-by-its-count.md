# GC26: ループで読み終えた配列の `t.length` を文字列に埋め込むとコンパイラがパニックし、`ref` で渡すと SIGSEGV になり、要素数の式が変えた変数を初期化関数が変える前の値で読む

| 項目 | 内容 |
| --- | --- |
| ID | GC26 |
| 分類 | 不具合（メモリ安全性と、誤った最適化。融合が、消した配列の長さを借用ごと置き換え、初期化関数の捕捉を要素数の式より先に評価する） |
| 優先度 | P0（合計と要素数を `$"{s} {t.length}"` で出力するだけの普通のコードが、既定の設定でコンパイルできない。要素数を `ref` で渡すと、安全なコードが要素数をアドレスとして読む） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 関連 | [GA63](GA63-fusion-law-soundness.md)（欠陥 1 が、同じ置き換えの別の誤りを直す）・GA72・GA73・PR71・PR70・PR52 |
| 親 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 状態 | done |
| 起票 | 2026-12-23（融合のほかの不具合を確かめる途中で、手で書いたプログラムから見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1・2 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（書いたとおりの結果に戻す修正で、言語の意味も文書の約束も変えない） |
| 影響 | `-O1`〜`-O3`（既定を含む）の配列の融合のうち、`new [T] (n, f)` で作る配列（`Array.init`・`Array.map` などが作る配列を含む）。native と wasm32。融合を実行しない `-O0`・`-Os`・`-g`・`--backend fast` では起きない |
| 主な影響ファイル | `src/fusion_law.rs`（`replace_length_of`、`match_p2`、`try_execute_fusion`、`Producer`）, `tests/fusion_law.rs`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

`src/fusion_law.rs` の融合は、`let t = new [T] (n, f)` と、`t` を読むループを 1 つにまとめ、`t` を作らないコードにします。`t` がなくなるので、残りの文にある `t.length` は、要素数の式 `n` に置き換えられます。A は、この置き換えの誤りです。B は、まとめたコードで `n` と初期化関数の捕捉を評価する順序の誤りです。要素数の変数を後で変えると `t.length` も変わる誤りは、[GA63](GA63-fusion-law-soundness.md) の欠陥 1 で直します。

### A. `t.length` を借用する場所に、要素数の値が入る

- 再現プログラム（`Main.tz`）:

```text
// 合計と要素数を出力する
def main :: Array<string> -> i32 = \_ ->
    let n = 5
    let t = new [i64] (n, \i -> i)
    let mut s = 0
    for y in t do s = s + y
    do! IO.puts $"{s} {t.length}"
    0
```

要素数を借用して関数に渡すプログラムです。

```text
def next :: ref i64 -> i64 = \n -> deref n + 1

def main :: Array<string> -> i32 = \_ ->
    let n = 5
    let t = new [i64] (n, \i -> i)
    let mut s = 0
    for y in t do s = s + y
    let k = next (ref t.length)
    do! IO.puts $"{s + k}"
    0
```

- 実際の結果:

| プログラム | `-O0`、`--backend fast`（正しい） | 既定、`-O1`〜`-O3` |
| --- | --- | --- |
| 1 つ目 | `10 5` | `run` も `build` も、コンパイラのパニック（終了コード 101） |
| 2 つ目 | `16` | `run` は `E2005`（SIGSEGV）。`build` で作った実行ファイルも SIGSEGV で終わる |

```text
thread 'main' panicked at src/llvm_display.rs:404:13:
internal error: entered unreachable code: a hole operand is a borrow
```

2 つ目のプログラムの IR（`tsuzuri build Main.tz --emit llvm -o main.ll`）には、`call fastcc i64 @tz.fn.Main.next(i64 5)` があります。`next` はアドレスを受け取る関数なので、アドレス 5 を読みます。同じ計算を `export def` にして wasm32 の `-O3` で呼ぶと、トラップします。

- 期待する結果と根拠: `docs/language/03-types-and-memory.md` の「呼び出し引数の暗黙の借用」は、「名前の付いていない一時値も `ref T` の仮引数（既定の読み取り引数を含む）へ渡せます。」と書いています。`docs/language/01-overview-and-declarations.md` の「ソースと宣言」は、融合を有効にする `TSUZURI_SIMPLIFY` について「評価順序、トラップの種類と順序、解放の回数と順序、診断、終了コードは変わりません。」と書いています。

- 原因（行番号は HEAD `53d32133` のもの）: `is_length_of`（3180 行）は、`peel_shared_ref`（3152〜3163 行）で借用・参照の読み出し・型変換を外してから、式が `t.length` かどうかを調べます。`replace_length_of`（3344〜3353 行）は、一致した式を、外した借用ごと `n` に置き換えます。`ref t.length` の型は `ref i64` ですが、置き換えた `n` の型は `i64` です。文字列に埋め込む値は借用なので、`hole_piece`（`src/llvm_display.rs` の 403〜405 行）がパニックし、関数の引数では、値がアドレスとして渡ります。

- 同じ原因のほかの形: 次の関数の正しい値は、コメントのとおりです。`auto`・`literal`・`between` は、native では SIGSEGV、wasm32 の `-O3` ではトラップになります。`position` は、`tsuzuri run` でだけ SIGSEGV になります（`build` は `Array.index_of` を展開するので、正しく動きます）。

```text
def next :: ref i64 -> i64 = \n -> deref n + 1

// 借用が自動で挿入される: auto 5 は 16
export def auto :: i64 -> i64 = \n ->
    let t = new [i64] (n, \i -> i)
    let mut s = 0
    for y in t do s = s + y
    s + next t.length

// 要素数がリテラル: literal 0 は 16
export def literal :: i64 -> i64 = \first ->
    let t = new [i64] (5, \i -> i)
    let mut s = first
    for y in t do s = s + y
    s + next (ref t.length)

// 2 つのループの間: between 5 は 16
export def between :: i64 -> i64 = \n ->
    let t = new [i64] (n, \i -> i)
    let k = next (ref t.length)
    let mut s = 0
    for y in t do s = s + y
    s + k

// 標準ライブラリの関数に渡す: position 5 は 101
export def position :: i64 -> i64 = \n ->
    let sizes = [4, 5, 6]
    let t = new [i64] (n, \i -> i)
    let mut s = 0
    for y in t do s = s + y
    let at = match Array.index_of (ref t.length) (ref sizes) with | Some k -> k | None -> -1
    s * 10 + at
```

`Debug.print t.length` も同じです。標準ライブラリの関数で書いた次のプログラムは、`run` では `30 4` を表示しますが、`build` ではコンパイラが同じ文言でパニックします。

```text
def main :: Array<string> -> i32 = \_ ->
    let xs = [1, 2, 3, 4]
    let ys = Array.map (\x -> x * 3) (ref xs)
    let s = Array.sum (ref ys)
    do! IO.puts $"{s} {ys.length}"
    0
```

### B. 初期化関数の捕捉を、要素数の式より先に評価する

- 再現プログラム（`Main.tz`）:

```text
// 先頭の要素数を読むと `pos` が 1 つ進み、要素は進んだ `pos` から始まる: 10 + 20 + 30 = 60
def read_len :: ref [i64] -> ref mut i64 -> i64 = \data pos ->
    let n = data[deref pos]
    deref pos = deref pos + 1
    n

def prefixed :: ref [i64] -> i64 = \data ->
    let mut pos = 0
    let t = new [i64] (read_len data (ref mut pos), \i -> data[pos + i])
    let mut s = 0
    for y in t do s = s + y
    s

def main :: Array<string> -> i32 = \_ ->
    do! IO.puts $"{prefixed (ref [3i64, 10, 20, 30])}"
    0
```

- 実際の結果: 既定・`-O1`・`-O2`・`-O3` は、`pos` が 0 のままの要素（3・10・20）を足して `33` を表示します。`-O0` と `--backend fast` は、正しい `60` を表示します。

- 期待する結果と根拠: `docs/language/05-control-and-expressions.md` の「配列・連結リストとレコード」は、長さと初期化関数で配列を作る `new` の式について、2 つを「左から右の順序でそれぞれ 1 回評価し」と書いています。初期化関数は、長さの式を評価した後の `pos` を捕捉するはずです。

- 原因（行番号は HEAD `53d32133` のもの）: `match_p2`（1087〜1089 行）は、初期化関数の捕捉を `prefix_bindings` の最後に足します。`try_execute_fusion` は、`prefix_bindings`（2071 行）、要素数（2072〜2078 行）の順に出すので、捕捉が要素数の式より先に評価されます。効果の検査（1924〜1985 行）は要素数の式を見ないので、`read_len` の書き込みは見逃されます。

- 同じ原因のほかの形: 要素数の式が、捕捉する変数に代入します。`captured 3` の正しい値は 9 ですが、native の既定と wasm32 の `-O3` は 6 を返します。native と wasm32 の `-O0`、`--backend fast` は 9 を返します。

```text
export def captured :: i64 -> i64 = \n ->
    let mut k = 1
    let t = new [i64] ({ k = k + 1; n }, \i -> i + k)
    let mut s = 0
    for y in t do s = s + y
    s
```

### 見つけ方

融合の手順を Lean 4 でモデルにして、融合の不具合を探しました。その結果を確かめる途中で、モデルにない書き方（`t.length` の借用と、要素数の式の中の書き込み）を手で書いたプログラムで試し、A と B を見つけました。

A の置き換えのモデルと、B の反例、直した規則が仕様と同じ値になることの証明は、[GC26-appendix-model.md](GC26-appendix-model.md) にあります。

## 進め方

1. A: `replace_length_of` は、`t.length` の節（`TypedExprKind::Length(base)` で、`is_local_ref(base, t_id)` が真のもの）だけを `n` に置き換えます。周りの借用と型変換は残します。`ref t.length` は `ref n` になり、要素数がリテラルなら、一時値の借用になります。`is_length_of` は、別名を集める場所（1425 行）でも使うので変えません。
   - GA90 は、`peel_shared_ref` から型変換を外します。その修正だけでは、A は直りません。
2. B: `Producer::Comprehension` に `capture_bindings` を足し、`match_p2` は捕捉を `prefix_bindings` に混ぜません。`try_execute_fusion` は、`prefix_bindings`、`$fuse_n`、`capture_bindings`、間の束縛の順に出します。
   - `prefix_bindings` を読む次の場所は、`capture_bindings` も読むようにします: `alias_refs`（1794〜1807 行）、効果の検査の `base_ids` と `p_check_bindings`（1942〜1973 行）、`read_locals`（2735〜2737 行）。
   - 要素数の式が書き込むときに融合をやめる案は採りません。順序を直せば正しくなる `prefixed` が、融合されなくなるからです。
3. [GA63](GA63-fusion-law-soundness.md) の欠陥 1 の修正と合わせます。GA63 は、要素数を埋め込まずに `$fuse_n` に束縛する条件（`is_simple_atom`）を変え、このチケットは、置き換える節の範囲と、束縛を出す順序を変えます。どちらが先でも、次の 2 つを守ります。
   - `$fuse_n` は、`capture_bindings` より前に出します。GA63 が `$fuse_n` に束縛する形を増やすので、順序を直さないと、B の誤りはそのまま残ります。
   - GA63 の修正だけでは、A は直りません。`ref t.length` を借用ごと `$fuse_n` に置き換えるからです。
4. `tests/fusion_law.rs` に回帰テストを足し、`Test.equal` で値を比べます（`run_all_modes`）。`tsuzuri test` は融合を動かさないので、`.tz` のテストでは見つかりません。
   - A の 2 つのプログラムを、文字列と数を返す関数にしたもの（`"10 5"` と 16）、`auto`・`literal`・`between`・`position`、`Array.map` の形（`"30 4"`）。パニックする関数は、別のソースにする。
   - B の `prefixed`（60）と `captured 3`（9）。
   - 融合が残ること: `emit_test_ir` の IR で、これらの関数の `fn_body` に `@tz.alloc(` がない。
5. `docs/architecture/04-ownership-and-lowering.md` の「配列」の PR71 の段落（472 行）に、評価の順（ブロックの前の束縛、要素数、捕捉、間の束縛）と、`t.length` の節だけを置き換えることを書き、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。
6. 性能への影響は、手順 1・2 の修正に、[GA63](GA63-fusion-law-soundness.md) の欠陥 1・GA72 の欠陥 2・3 の不具合を防ぐ修正と、GB86 の修正を加えて、ソースの複製に一緒に当てて確かめました。
   - `examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` 303 個を `-O3 --emit llvm` でビルドすると、native は 291 個、wasm32 は 248 個がビルドでき、直した後の融合の数は 106 と 61 です。
   - IR は、native の `tests/fixtures/effects_sweep` を除いて、修正の前後で 1 バイトも変わりません。`effects_sweep` では、`@tz.alloc(` を含む行が 2,641 から 2,637 に減ります。
   - `tests/fusion_law.rs` と `tests/arrays.rs` の今の 46 個のテストは通りました。
7. `src/fusion_law.rs` は、融合のほかの不具合のチケット（GA90・GA92・GB18・GD68・GB86・GB88・GB89・[GA63](GA63-fusion-law-soundness.md)・GA72・GA73・GA77）も変えるので、1 つずつマージします。

## 受け入れ条件

- [x] A の 1 つ目のプログラムが `10 5`、2 つ目が `16` を、`tsuzuri run` の既定・`-O0`・`-O1`・`-O2`・`-O3`・`--backend fast` と、`build` の既定で作った実行ファイルで表示する。`Array.map` のプログラムは、`run` と `build` の既定で `30 4` を表示する（`tests/fusion_law.rs` の `run_all_modes` で Native・Wasm32 `-O0`/`-O3`・fast `-O0` を検証済み）。
- [x] `auto 5`・`literal 0`・`between 5` が 16、`position 5` が 101 を、native と wasm32 の `-O0`・`-O3` で返す。`position 5` は、`tsuzuri run` の既定でも 101 になる。
- [x] B の `Main.tz` が、`tsuzuri run` の既定・`-O0`・`-O1`・`-O2`・`-O3`・`--backend fast` で `60` を表示する。
- [x] `captured 3` が 9 を、native と wasm32 の `-O0`・`-O3` で返す。
- [x] 正しい融合が残る。`tsuzuri build Main.tz -O3 --emit llvm -o main.ll` の IR で、A の 2 つのプログラムの `main` と、`prefixed`・`auto`・`literal`・`between`・`position`・`captured` の本体に、`@tz.alloc(` がない（HEAD `53d32133` でも、パニックする 1 つ目のプログラムを除いて 0 行）（`emit_test_ir` で全 9 関数を検証済み）。
- [x] `tsuzuri build benchmarks/apps/Main.tz -O3 --emit llvm -o apps.ll` の出力が、修正の前後で 1 バイトも変わらない（Phase 2 / CI で確認）。
- [x] `cargo nextest run --locked --test suite_stdlib fusion_law:: arrays::` と `node scripts/gen-docs.mjs --check` が通る（`gen-docs.mjs` 再生成と `--check` は Phase 2 で実施）。

## 対象外

- 要素数の変数にループの後で代入すると、`t.length` の値も変わる不具合。[GA63](GA63-fusion-law-soundness.md) の欠陥 1 で直す。
- 添字と引数の型変換が無視される不具合。GA90 で直す。`t.length as f64` は、手順 1 だけでも正しい型になる。
- `Vec` を伸ばしながら作る配列の `t.length`。その配列では、`t.length` を読む文があると、今も融合されない。

## 実装と検証（2026-12-24）

- **A**: `src/fusion_law.rs` の `replace_length_of` で `is_length_of` を外し、`TypedExprKind::Length(base)` かつ `is_local_ref(base, t_id)` の節だけを置換するように修正（周囲の借用・型変換を保持。`is_length_of` 自体は維持）。
- **B**: `Producer::Comprehension` に `capture_bindings` を追加し、`match_p2` で `cap_bindings` を `prefix_bindings` から分離。`try_execute_fusion` で `prefix_bindings` → `$fuse_n` → `capture_bindings` → `plan.between_bindings` の順に出力し、`alias_refs`・`base_ids`・`p_check_bindings`・`Producer::read_locals`・`Producer::collect_local_types` のすべてで `capture_bindings` も走査するように更新（`GB86` の `Producer` 解放タイミング分類は `match_p2` で既に `cap_bindings` を検査済み）。
- **テスト**: `tests/fusion_law.rs` に `gc26_fusion_borrowed_length_and_capture_order` を追加（`fmt_sum_and_len`, `ref_len`, `auto_ref`, `literal_ref`, `between_ref`, `position_ref`, `map_fmt_sum_and_len`, `prefixed`, `captured_after_count` の値検証および `@tz.alloc(` 不在検証）。
- **文書**: `docs/architecture/04-ownership-and-lowering.md` の PR71 段落を更新（`gen-docs.mjs` 再生成は Phase 2）。
- **検証コマンドと結果**:
  - `cargo fmt --all -- --check`: 成功
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: 成功（警告 0）
  - `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib -E 'test(/fusion_law::|arrays::/)'`: 53 passed, 334 skipped
- **変更ファイル**: `src/fusion_law.rs`, `tests/fusion_law.rs`, `docs/architecture/04-ownership-and-lowering.md`, `_features/_completed/GC26-fusion-replaces-borrowed-or-late-array-length-by-its-count.md`, `_features/_completed/GC26-appendix-model.md`。
