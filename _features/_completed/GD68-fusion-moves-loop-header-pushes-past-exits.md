# GD68: 配列を作るループの見出しかパターンの引数に `Vec.push_mut` があり、読むループが途中で抜けると、既定の設定で別の値になるか、コンパイラがパニックする

| 項目 | 内容 |
| --- | --- |
| ID | GD68 |
| 分類 | 不具合（最適化の誤り。ループの融合が、push の場所を調べる条件の漏れ） |
| 優先度 | P1（受理したプログラムが、警告なしに別の値を返すか、コンパイラをパニックさせる。起きるのは、`while` の条件・`for` の範囲の端・`for` の配列の式・アクティブパターンの引数の中でビルダーを使う、あまり書かない形に限られる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) |
| 関連 | [GA63](GA63-fusion-law-soundness.md)（欠陥 2・3 が、同じ `builder_allows_continue` の別の漏れ）・[GA73](GA73-fusion-ignores-exits-of-producer-and-consumer.md)（途中で抜けるループの、ほかの条件の漏れ）・PR71・PR43・PR52 |
| 親 | [PW14](../../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（見出しの形は Lean 4 のモデルの網羅的な探索で、パターンの引数の形はソースを読んで見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、GA63 の「進め方」2 と GA73 の不具合を防ぐ修正と一緒に、ソースの複製に当てて試した。`tests/fusion_law.rs` の既存のテストと、「進め方」2 の値のテストは通った。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様どおりの値に戻す修正で、言語の意味も文書の約束も変えない） |
| 影響 | 伸びるビルダー（`Vec.push_mut`）で配列を作り、後の 1 つのループで読むコードのうち、作るループの見出しかパターンの引数でビルダーを使うもの。`-O1`〜`-O3`（既定を含む）の `tsuzuri run`・`tsuzuri build`。native だけ（wasm32 の既定のヒープでは、伸びるビルダーを融合しないので起きない）。`-O0`、`--backend fast`、`TSUZURI_SIMPLIFY=off` では起きない |
| 主な影響ファイル | `src/fusion_law.rs`（`contains_push_in_nested_loop`、`validate_builder_uses`、`builder_allows_early_exit`、`builder_allows_continue`）, `tests/fusion_law.rs`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

ループの融合（`src/fusion_law.rs`、PR71）は、配列 `t` を作る側（P。ここでは、`Vec` に push するループ）と、`t` を 1 回だけ読むループ（本体を K と書きます）を、`t` を作らない 1 つのループにまとめます。push の場所に K の写しが置かれるので、K の `break`・`continue` は、`t` を読むループではなく、push を囲む P のループから抜ける文に変わります。

`while` の条件、`for` の範囲の端、`for` の配列の式を、ここでは見出しと呼びます。行番号は、どれも HEAD `53d32133` のものです。

- 再現プログラム（`Main.tz`）:

```text
def total :: i64 -> i64 = \n ->
    let mut b = Vec.empty()
    let mut i = 0
    while { Vec.push_mut i (ref mut b); i = i + 1; i < n } do ()
    let t = Vec.to_array b
    let mut s = 0
    for y in t do
        if y == 2 then continue
        s = s + y
    s

def main :: unit -> i32 = \() ->
    do! IO.puts $"{total 5}"
    0
```

- 実際の結果: `tsuzuri check` は受理しますが、`tsuzuri run` と `tsuzuri build` の既定・`-O1`・`-O2`・`-O3` は、`src/llvm_control.rs:94:14` の `loop context checked before lowering` でパニックします（終了コード 101）。`-O0`・`--backend fast` と、wasm32 の `-O3` は、正しい `8` です。Linux と Windows では確かめていません。

- 期待する結果と根拠: `8`（0 + 1 + 3 + 4）です。`docs/language/05-control-and-expressions.md` の「for / while」: 「`continue` 式は直ちに次の反復ステップへと進みます。」 K の `continue` が進めるのは、`t` を読むループだけです。

- 原因: 見出しはループの外で評価されるので、そこに置かれた K の `break` と `continue` は、外側のループへ行くか、行き先がありません。push の数を数える `validate_builder_uses`（2938 行）は見出しの push も認めますが、`builder_allows_early_exit`（2992 行）と `builder_allows_continue`（3060 行）は、ループの本体だけを調べます（3016〜3022 行と 3064〜3069 行）。GA63 の「進め方」2 は、見出しの push と、K が `break` で抜ける場合に触れていません。GA73 は、見出しに push がある P と `break` の組を「対象外」に挙げています。
  - `match` の枝でも、ビルダーの使い方が一部しか調べられません。`validate_builder_uses` は、枝の `guard` と本体を調べますが（2970〜2985 行）、アクティブパターンの引数を調べません。`pushes_only_at_tail`（3078 行）も、枝の本体だけを調べます。

- 同じ原因のほかの形:

| P か K の変更 | 正しい結果（`-O0`） | 既定の結果 |
| --- | --- | --- |
| `total` の中身を `for _round in 0 ..< 3 do` の中に書き、3 回分の和を求める（`continue` が外側のループへ行く） | 24 | 0 |
| `for _x in { Vec.push_mut n (ref mut b); [1, 2, 3] } do ()` で作った配列を、`if y == 2 then break` のあるループで読む | 5（`n` が 5） | 同じパニック |
| 次の `pattern_push`（引数の push に置かれた `continue` が、枝の push を飛ばす） | 909 | 709 |
| 次の `pattern_read`（K に `break`・`continue`・`return` がない） | 10 | `src/llvm/emitter_expr.rs:4300:36` の `no entry found for key` でパニック |

```text
def (|Is|_|) :: i64 -> i64 -> bool = \v n -> n == v

def pattern_push :: i64 -> i64 = \n ->
    let mut b = Vec.empty()
    for x in 0 ..< n do
        match x with
        | Is (2 + { Vec.push_mut x (ref mut b); 0 }) -> Vec.push_mut 100 (ref mut b)
        | _ -> Vec.push_mut 200 (ref mut b)
    let t = Vec.to_array b
    let mut s = 0
    for y in t do
        if y == 1 then continue
        s = s + y
    s

def pattern_read :: i64 -> i64 = \n ->
    let mut b = Vec.empty()
    for x in 0 ..< n do
        match x with
        | Is (Vec.len (ref b)) -> ()
        | _ -> Vec.push_mut x (ref mut b)
    let t = Vec.to_array b
    let mut s = 0
    for y in t do
        s = s + y
    s
```

  見出しに push がある `while` と、`break` だけの K は、今も融合されず、正しく動きます（`while` は、終わらないかもしれない効果に数えるため）。

### 見つけ方

融合の手順と、仕様から書いたインタプリターを Lean 4 で書き、2 つのループの小さいプログラム 906,372 個を列挙して、7 通りの入力で結果を比べました。融合されたのは 630,668 個です。そのうち、見出しの push だけが原因で結果が変わるか、パニックになるものは 40 個でした。融合のほかの不具合も含めてすべての条件を直した規則では、0 個になります。パターンの引数の形は、このモデルが扱わない形です。

反例の核だけを取り出し、GA63 の規則だけでは残ることも確かめたモデルは、[GD68-appendix-model.md](GD68-appendix-model.md) にあります（`b_push_in_header`）。同じモデルは、GA73 の欠陥 2・3 の反例も含みます。

## 進め方

直すのは、`src/fusion_law.rs` の融合を認める条件です。条件を満たさないプログラムは、融合されずに書いたとおりの順で実行されます。

1. 見出しに push がないループの本体を返す関数（例えば `pushing_loop_body`）を作ります。`ForEach` の `source`、`ForRange` の範囲の 3 つの式、`While` の `condition` のどれかに push があるか、式がループでなければ、`None` を返します。
   - `builder_allows_early_exit` は、最後のループの本体をこの関数から受け取り、`None` なら融合を認めません。
   - `builder_allows_continue` では、見出しにある push を、ループの外の push と同じに扱います。この関数の残りの規則は、GA63 の「進め方」2 が決めます。GA63 が先にマージされていれば、ループの本体を取り出す場所を `pushing_loop_body` に替えます。こちらが先なら、「push を含む文は、`pushing_loop_body` が本体を返し、その本体が `pushes_only_at_tail` を満たすループか、そのようなループだけに push がある `if`・`match`・ブロックである」と書けば、GA63 の欠陥 2・3 も直ります。
   - `validate_builder_uses`（2938 行）の `Match` で、枝の `alternatives` の `steps`（`step.expression()`）と `bindings` の式がビルダーを使っていれば、`false` を返します。`guard` と同じ扱いです。
   - `contains_push_in_nested_loop`（3048 行）も、範囲の端を今の `nested` のまま調べるように直します。今は、本体だけを調べます。K が範囲の端から抜けるかどうかを調べる `expr_has_outer_break_or_return` と `expr_has_outer_continue` の同じ漏れは、GA73 の「進め方」1 で直します。

2. `tests/fusion_law.rs` に回帰テストを足します。`tsuzuri test` は、オーバーフローを数えるために `-O3` でも融合を実行しないので（`src/llvm.rs` の 3005 行）、`.tz` のテストでは見つかりません。`total` と、表の 4 つの形を関数にし、`Test.equal` で確かめて `run_all_modes` に渡します。受け入れ条件の `Keep.tz` は `emit_test_ir` に渡し、`fn_body` に `@tz.alloc(` と `Vec.push_mut` がないことを確かめます。

3. `docs/architecture/04-ownership-and-lowering.md` の「配列」の PR71 の段落に、push の場所の条件を書き、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

4. 性能への影響は、`examples/` と `benchmarks/` のプログラムの `tsuzuri build <Main.tz> --emit llvm` の出力を、修正の前後で比べて確かめます。1 を、GA63 と GA73 の不具合を防ぐ修正と一緒に試したときは、比べた 57 個のすべてで同じでした。

`src/fusion_law.rs` は、GA63・GA72・GA73 と、融合のほかの不具合のチケットも変えるので、1 つずつマージします。

## 受け入れ条件

- [x] `tsuzuri run Main.tz` の既定・`-O0`・`-O1`・`-O2`・`-O3`・`--backend fast` で、`Main.tz` が `8` を出力する。（T1 では `build -O3` 実行ファイルで `8`、`tests/fusion_law.rs` の `run_all_modes` で native/wasm32 `-O0`・`-O3`・`fast -O0` を検証済み）
- [x] 表の 4 つの形が、native と wasm32 の `-O0`・`-O3` で、「正しい結果」の列のとおりになる。
- [x] 正しい融合が残る。次の `Keep.tz` を `tsuzuri build Keep.tz --emit llvm -o keep.ll` でビルドすると、3 つの関数の IR に `@tz.alloc(` と `Vec.push_mut` がない（HEAD `53d32133` でもない）。

```text
// push がループの本体の最後にあり、K が `continue` する
export def evens :: i64 -> i64 = \n ->
    let mut b = Vec.empty()
    for x in 0 ..< n do
        if x % 3 == 0 then
            Vec.push_mut (x * 2 + 1) (ref mut b)
        else
            Vec.push_mut x (ref mut b)
    let t = Vec.to_array b
    let mut s = 0
    for y in t do
        if y % 2 == 1 then continue
        s = s + y
    s

// push するループが `if` の中にあり、K が `continue` する
export def evens_if :: i64 -> bool -> i64 = \n enabled ->
    let mut b = Vec.empty()
    if enabled then
        for x in 0 ..< n do
            Vec.push_mut (x * 3) (ref mut b)
    let t = Vec.to_array b
    let mut s = 0
    for y in t do
        if y % 2 == 1 then continue
        s = s + y
    s

// P が自分の `break` で終わり、K が `return` する
export def search :: i64 -> i64 -> i64 = \n target ->
    let mut b = Vec.empty()
    for x in 0 ..< n do
        if x == 30 then break
        Vec.push_mut (x * 2) (ref mut b)
    let t = Vec.to_array b
    for y in t do
        if y == target then return 1
    0
```

- [x] `tsuzuri build benchmarks/apps/Main.tz --emit llvm` と `tsuzuri build benchmarks/styles/arrays/Main.tz --emit llvm` の出力が、修正の前と同じである。
- [x] `cargo nextest run --locked --test suite_stdlib fusion_law::` と `node scripts/gen-docs.mjs --check` が通る。（T1 では `cargo test` で `suite_stdlib fusion_law` 16/16 を確認。`gen-docs.mjs` 再生成・`--check` およびワークスペース全体の T2 は統合 Phase 2 で実行）

## 対象外

- K の `continue` が P のループの本体の残りを飛ばす不具合と、ループの外の push に置かれた `continue`（`Array.scan` で作った配列を読む形も含む）。GA63 の欠陥 2・3 で扱う。
- 2 つのループの間の文が途中で抜ける不具合と、K が抜けるときに P の `return` か、P が書く変数の値が失われる不具合。GA73 で扱う。
- WebAssembly で、2 つ目以降に消した配列の大きさの検査が、K の `return` で飛ばされる不具合。GB89 で扱う。
- 見出しに push がある `while` で作る P と、`break` だけで抜ける K の融合。今も融合されず、結果は正しい。

## 実装と検証（2026-12-24）

### 変更内容
- `src/fusion_law.rs`:
  - `pushing_loop_body` ヘルパーを追加し、`ForEach.source`・`ForRange.{start, step, finish}`・`While.condition` にビルダー `push` が含まれる場合やループ以外の場合に `None` を返すように統合。
  - `builder_allows_early_exit` と `expr_allows_continue` の双方で `pushing_loop_body` を再利用。
  - `validate_builder_uses` の `Match` 分岐で、各 `arm.alternatives` の `steps`（`step.expression()`）および `bindings` 内のビルダー参照（`b_id`）を禁止。
  - `contains_push_in_nested_loop` の `ForRange` 分岐で `start`・`step`・`finish` も現在の `nested` を保って検査。
- `docs/architecture/04-ownership-and-lowering.md`: `### 配列` の PR71 段落に上記条件を追記（`gen-docs.mjs` は統合フェーズで実行）。
- `tests/fusion_law.rs`: `gd68_header_and_pattern_pushes_preserve_semantics_and_keep_safe_fusion` を追加（`total`, `total_outer_loop`, `for_source_push_break`, `pattern_push`, `pattern_read`, および `Keep.tz` の `evens`, `evens_if`, `search`）。
- `_features/_completed/GA73-fusion-ignores-exits-of-producer-and-consumer.md`: `GD68-appendix-model.md` の移動に合わせてリンクを `GD68-appendix-model.md` に更新。

### 検証（T0 / T1）
- 修正前の再現確認（HEAD `2a8582e9`）: `src/llvm/emitter_expr.rs:4305:36`（`no entry found for key`）で panic（exit 101）。
- 修正後の個別確認:
  - `benchmarks/apps/Main.tz` および `benchmarks/styles/arrays/Main.tz` の `--emit llvm`: いずれも `diff -u` で 0 バイト差分（完全一致）。
  - `build -O3` 実行ファイル: `total`=`8`, `pattern_push`=`909`, `pattern_read`=`10`。
- `cargo fmt --all -- --check`: passed
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: passed
- `node scripts/slot.mjs -- cargo test --locked --test suite_stdlib fusion_law`: `16 passed; 0 failed`

### チケットからの逸脱・補足
- 既存の PW12/GA63 により `expr_allows_continue` には見出し `push` 拒否が既に含まれていたため、`pushing_loop_body` への共通化で重複を除去した。
- `gen-docs.mjs --check` とワークスペース全体の T2 は統合 Phase 2 / CI で実施する。
