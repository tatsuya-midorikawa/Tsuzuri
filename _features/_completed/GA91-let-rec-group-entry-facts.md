# GA91: `if` の両側からローカルな `let rec … and …` の別々の関数を呼ぶと、then 側で分かった値の範囲が else 側の値にも使われ、既定のビルドが誤った値を返すか配列の外を読み書きする

| 項目 | 内容 |
| --- | --- |
| ID | GA91 |
| 分類 | 不具合（誤った値とメモリ安全性。関数の入口で成り立つ事実を集める規則の誤り） |
| 優先度 | P1（トラップしない正しいプログラムが、既定の `-O3` で誤った値を返し、範囲外の添字は検査なしで読み書きされる。`tsuzuri test` は通る。ただし、1 つの値を捕捉するローカルな `let rec … and …` の別々の関数へ、その値の範囲が分かる場所と分からない場所から入るときだけ起き、`std/`・`examples/`・`benchmarks/` にローカルな `and` のグループはない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) |
| 関連 | [GA62](GA62-ranges-flow-cfg-soundness.md)（`src/ranges_flow.rs` の誤った事実が、同じ入口の事実に入る別の誤り）、PR72・PR70 |
| 親 | [PW14](../../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様どおりの値とトラップに戻す修正で、言語の意味も文書の約束も変えない） |
| 影響 | 整数か、配列などの共有参照を捕捉する、ローカルな `let rec … and …` のグループ。簡約（PR70）を実行する `-O1`〜`-O3` の `tsuzuri run` と `tsuzuri build`（既定は `-O3`）。native と wasm32。簡約を実行しない `-O0`・`-Os`・`-Oz`・`-O0 --backend fast` では起きない |
| 主な影響ファイル | `src/ranges_entry.rs`（`entry_table_within`、`finalize_function`）, `tests/simplify.rs`, `tests/fixtures/simplify/Main.tz`, `tests/features.mjs`, `docs/architecture/05-llvm-wasm-and-abi.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
// 負の `amount` では `debit` から入り、`debit` は同じ `amount` のまま `credit` を呼ぶ。
// どの経路も |amount * 100| を返す
def cents :: i64 -> i64 -> i64 = \amount n ->
    let rec credit = \k -> if k == 0 then Int.abs (amount * 100) else debit k
    and debit = \k -> credit (k - 1)
    if amount >= 0 && amount <= 1000000 then credit n else debit n

const TABLE: [i64] = [10, 20, 30]

// 表の外の `i` では `skip` から入り、`skip` は同じ `i` のまま `read` を呼ぶ
def item :: i64 -> i64 -> i64 = \i n ->
    let rec read = \k -> if k == 0 then TABLE[i] else skip (k - 1)
    and skip = \k -> if k == 0 then 0 else read (k - 1)
    if i >= 0 && i < TABLE.length then read n else skip n

def main :: Array<string> -> i32 = \args ->
    let n = args.length + 1
    do! IO.puts $"cents {cents (4 + n) n} {cents (-4 - n) n}"
    do! IO.puts $"item {item (1 + n) 0} {item (2 + n) n}"
    0
```

- 実際の結果: 既定の `-O3` では、`cents (-5) 1` が -500 になり、`item 3 1` は 3 要素の `TABLE` の外を読みます。`item 3 1` の値は、実行やビルドによって変わります（トラップの後に続く `E2005` の診断は省きました）。

```text
$ tsuzuri run ./Main.tz
cents 500 -500
item 30 3616444583815151626
$ tsuzuri run -O0 ./Main.tz
cents 500 500
trap: index out of bounds at ./Main.tz:12:41
```

`-O1` と `-O2` は既定と同じように誤ります。`-Os`・`-Oz`・`-O0 --backend fast` と、環境変数 `TSUZURI_SIMPLIFY=off` を付けた既定のビルドは、`-O0` と同じです。`TSUZURI_RANGE_FLAGS=off` を付けると、`cents` は正しくなりますが、`item` は `TABLE` の外を読んだままです。
`amount` が負だと LLVM に分かる `cents (-5 - args.length) (args.length + 1)` は、既定では SIGSEGV で終わり、`-O1` では `18446744073709551116` を出力します。
`tsuzuri test` では、`-O3` でもこの誤りを見つけられません。`[5, -5]` の要素ごとの `cents amount 1` の和を返す関数は、`tsuzuri run` では既定で 0、`-O0` で 1000 になりますが、結果を 1000 と比べるテストは通ります。`tsuzuri test` は、オーバーフローの報告を有効にするので（`src/main.rs` の 2594〜2599 行）、簡約を実行しないためです（`src/test_runner.rs` の 983〜986 行）。
Linux・Windows・wasm64 では確かめていません。

- 期待する結果と根拠: `cents (-5) 1` は、`debit 1`、`credit 0`、`Int.abs (-5 * 100)` の順に進み、500 になるはずです。`item 3 1` は、`skip 1`、`read 0`、`TABLE[3]` の順に進み、12 行目でトラップするはずです。仕様は次のように書いています。
  - `docs/language/05-control-and-expressions.md` の「配列・連結リストとレコード」: 「配列の添字が範囲内と証明できるとき、コンパイラは LLVM の最適化の前にその境界検査を生成しません（F12・PR10・PR72。`-O0`／`-O3`、ネイティブと WASM で同じ判定です）。」、「したがって、負のインデックス、`length` 以上の範囲外アクセス、そして `i64` に収まらない値（`i64u` の $2^{63}$ 以上、`i128` の $2^{64} + 1$ など）は、下位ビットへ折り返して別の要素を読むことなく、安全にトラップします」
  - `docs/language/01-overview-and-declarations.md` の「ソースと宣言」: 簡約の説明に「評価順序、トラップの種類と順序、解放の回数と順序、診断、終了コードは変わりません。」、証明できた演算に LLVM の `nsw`／`nuw` を書く環境変数 `TSUZURI_RANGE_FLAGS`（既定は `proven`）の説明に「整数は常に型の幅で折り返し、計算の結果、診断、終了コードはどのモードでも同じです。」

- 原因（行番号は HEAD `53d32133` のもの）:

1. 簡約は、再帰する `read` を呼び出し `read n` に展開できないので、そのクロージャを呼び出しの位置で作り直します（`src/llvm_simplify.rs` の `apply_known_call`、2508〜2510 行）。`if` の前にあった元のクロージャは使われなくなり、束縛ごと消えます（1145〜1152 行）。その結果、`read` を作る場所は then ブランチだけに、`skip` を作る場所は else ブランチだけになります。`-O0` では、どちらも `if` の前で作るので、`i` の範囲は分かりません。

2. PR72 の `src/ranges_entry.rs` は、関数に入るすべての場所で成り立つ事実を、その関数の入口の事実にします。グループの中の `skip` から `read` への呼び出しは、捕捉した `i` を同じ変数のまま渡すので、`entry_table_within` が「引き継ぎ」の印を付けます（647〜674 行の `same_owner` と `flags`）。`finalize_function` は、引き継ぎの引数を飛ばします（797〜799 行）。

3. 誤りは、ほかの関数からの引き継ぎまで飛ばすことです。自分自身への呼び出しなら、渡る値は自分がすでに受け取った値なので、飛ばしても正しいままです。`skip` から `read` へ渡るのは `skip` が受け取った値で、`read` を作る場所には現れません。`read` の入口の事実は then ブランチの `0 <= i <= 2` だけから作られ、`skip` から来た `i = 3` にも使われます。

この事実で、`TABLE[i]` の境界検査が消えます。`cents` では、`credit` の入口の事実が `0 <= amount <= 1000000` になり、`amount * 100` が `mul nuw nsw` で出力されます。LLVM は、この積を 0 以上とみなして `Int.abs` の符号の反転を省きます。
`docs/architecture/05-llvm-wasm-and-abi.md` の「末尾再帰」も、誤った規則を「同一関数（または同一 `origin.parent` の `$lambda` 同士）で同一仮引数ローカル ID をそのまま渡す実引数は引き継ぎとして除外し」と説明しています。

- 同じ原因のほかの形:

```text
const TABLE: [i64] = [10, 20, 30]

export def percent :: i32 -> i64 -> i32 = \part n ->
    let rec credit = \k -> if k == 0 then part * 10 / 100 else debit k
    and debit = \k -> credit (k - 1)
    if part >= 0 && part <= 100 then credit n else debit n

// 配列への書き込み
export def write :: i64 -> i64 -> i64 = \i n ->
    let rec put = \k ->
        let mut cells = [0i64, 0, 0, 0]
        cells[i] = 5
        if k == 0 then Array.sum cells else skip (k - 1)
    and skip = \k -> if k == 0 then 0 else put (k - 1)
    if i >= 0 && i < 4 then put n else skip n

// 借用した配列と添字の組
def pick :: ref [i64] -> i64 -> i64 -> i64 = \xs i n ->
    let rec read = \k -> if k == 0 then xs[i] else skip (k - 1)
    and skip = \k -> if k == 0 then 0 else read (k - 1)
    if i >= 0 && i < xs.length then read n else skip n
export def lent :: i64 -> i64 -> i64 = \i n ->
    let xs = [10i64, 20, 30]
    pick (ref xs) i n

// 借用した配列の長さの下限
def third :: ref [i64] -> i64 -> i64 = \xs n ->
    let rec read = \k -> if k == 0 then xs[2] else skip (k - 1)
    and skip = \k -> if k == 0 then 0 else read (k - 1)
    if xs.length >= 3 then read n else skip n
export def short :: i64 -> i64 -> i64 = \len n ->
    let xs = Array.init len (\k -> 10 * k + 10)
    third (ref xs) n

// 範囲の分からない関数を `if` の前に呼ぶ
export def before :: i64 -> i64 -> i64 = \i n ->
    let rec read = \k -> if k == 0 then TABLE[i] else skip (k - 1)
    and skip = \k -> if k == 0 then 0 else read (k - 1)
    let head = skip n
    if i >= 0 && i < TABLE.length then head + read n else head

// 3 つの関数。`skip` は `pass` を通って `read` に着く
export def three :: i64 -> i64 -> i64 = \i n ->
    let rec read = \k -> if k == 0 then TABLE[i] else skip (k - 1)
    and pass = \k -> if k == 0 then 0 else read (k - 1)
    and skip = \k -> if k == 0 then 0 else pass (k - 1)
    if i >= 0 && i < TABLE.length then read n else skip n

// `when` のガード
export def arm :: i64 -> i64 -> i64 = \i n ->
    let rec read = \k -> if k == 0 then TABLE[i] else skip (k - 1)
    and skip = \k -> if k == 0 then 0 else read (k - 1)
    match n with
    | m when i >= 0 && i < TABLE.length -> read m
    | m -> skip m
```

「不定」は、実行やビルドによって変わる値です。

| 呼び出し | 正しい結果 | native `-O3`（既定） | wasm32 `-O3` |
| --- | --- | --- | --- |
| `percent (-50) 1` | -5 | 429496724 | 429496724 |
| `write 4 1` | トラップ | 0（AddressSanitizer は `stack-buffer-overflow`） | 0 |
| `write 1000000000 1` | トラップ | SIGBUS | `memory access out of bounds` |
| `lent 3 1`、`lent (-1) 1` | トラップ | 不定 | 0 |
| `short 2 1` | トラップ | 0（AddressSanitizer は `heap-buffer-overflow`） | 0 |
| `before 3 1`、`three 3 2`、`arm 3 1` | トラップ | 不定 | 1050976 |

`-O0 --backend fast` と wasm32 の `-O0` では、どれも正しい結果になります。`Vec` と文字列の添字、`if i < 0 || i >= TABLE.length then skip n else read n` と書いた形も、`-O3` で同じように検査が消えます。
`and` のない `let rec`、トップレベルの `def rec … and …`、同じ関数で作った配列を捕捉するグループは、今も正しくトラップします。

- 見つけ方: 入口の事実を作る規則と、関数に届く値の集合を Lean 4 で書き、1 つの値を捕捉するグループを列挙して、入口の事実に反する値で実行される関数を探しました。関数 2 個のグループでは 4,356 個（うち、捕捉した値の事実があるもの 1,856 個）のうち 704 個、関数 3 個のグループでは 3,087 個（同 1,128 個）のうち 300 個で、事実が誤っていました。「進め方」1 の規則では、どちらも 0 個になります。反例の核だけを取り出したモデルと、直した規則がモデルのすべてのグループで正しいことの証明は、[GA91-appendix-model.md](GA91-appendix-model.md) にあります。

## 進め方

1. `src/ranges_entry.rs` で、捕捉した値の入口の事実を、グループの**どれかの**関数に外から入る場所のすべてで成り立つものだけにします。グループの中の呼び出しは捕捉した値をそのまま渡すので、どの関数にも、この場所のどれかの値しか届きません。
   - `entry_table_within`（652〜673 行の `flags`）: ほかの関数からの呼び出しを引き継ぎと認める条件に、呼び出し元でも**捕捉した値**であること（`caller.parameters` のうち `capture_count` より前）を足します。呼び出し元の自分の引数を捕捉した値として渡す形では、その引数の値は `finalize_function` に渡す場所に現れないためです。この形で検査が消えるプログラムは見つかりませんでした（簡約は、再帰する関数の本体を展開しない）が、下の規則が正しい根拠はこの条件です。
   - `entry_table_within`（688〜708 行のループ）: `finalize_function` に渡す場所に、同じ成分（`component`）で、同じ関数から持ち上げたほかのラムダの場所を足します。同じ関数から持ち上げたかどうかは、今の `same_owner` の 648〜651 行の条件で決めます。場所の表から外した関数（505〜512 行）は成分に入らず、そこからの呼び出しは外からの場所になるので、見落とす場所はありません。
   - `finalize_function`: ほかの関数の場所では、引数の番号を、同じローカル ID を持つ自分の捕捉の番号に読み替えます。捕捉ではない引数は読み飛ばします。この読み替えは、成分の中の場所（789〜815 行）、区間と長さの下限（826〜872 行）、添字と配列の組（874〜917 行）の全部で使います。`carry_over_flags` は、その場所が呼ぶ関数（`site.target_id`）で引きます。自己末尾ループの候補（`self_tail_updated`）は、自分への呼び出しでだけ立てます。
   - グループの場所の合計が `MAX_SITES`（1,024）を超えたら、入口の事実を付けません。

   どの関数も 1 回だけ歩くので、PR72 の D6（反復による不動点の計算をしない）は変わりません。

2. グループのほかの関数への呼び出しを引き継ぎにしない直し方（648〜651 行の条件を消す）は選びません。誤りは防げますが、受け入れ条件の `both` のように、どの場所でも範囲内と分かっているグループの検査まで戻ります（付録の `kept`）。

3. 回帰テストを足します。
   - `tests/simplify.rs`: `llvm::emit_simplified` の IR で、`@llvm.trap` を持つラムダが、`pick` では 1 個、`both_of`（受け入れ条件）では 0 個。
   - `tests/fixtures/simplify/Main.tz` と `tests/features.mjs` の `simplify`: `cents` と `item` を足し、`cents 5 1` と `cents (-5) 1` の 500、`item 2 2` の 30、`item 3 0` の 0 を `cases` に、`item 3 1` を `traps` に書く。native と wasm32 の `-O0`・`-O3` で実行される。配列は、定数か `ref [T]` の引数にする。同じ関数で作った配列では、直す前でも通ってしまう。

4. `docs/architecture/05-llvm-wasm-and-abi.md` の「末尾再帰」にある引き継ぎの規則を、手順 1 の規則に直し、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

5. 性能への影響は、手順 1 の修正をソースの複製に当てて確かめました。`examples/`・`benchmarks/`・`tests/fixtures/` のプログラム 327 個のうち、ビルドできる 307 個の `-O3` の LLVM IR は、1 バイトも変わりません。グループのほかの関数を、自分で範囲を確かめてから呼ぶ形（`pick` の `skip` を `if i >= 0 && i < xs.length && k > 0 then read (k - 1) else 0` にしたもの）は、今は正しく検査が消えますが、直した後は検査が残ります。値は変わりません。

## 受け入れ条件

- [x] `Main.tz` を `tsuzuri run` の既定・`-O1`・`-O2` で実行すると、`-O0` と同じく、`cents 500 500` を出力した後に `trap: index out of bounds at ./Main.tz:12:41` で終わる。環境変数 `TSUZURI_RANGE_FLAGS=audit` を付けても同じ結果になる（今は、誤った入口の事実の検査が 4 行 28 桁でトラップする）。
- [x] `cents (-5 - args.length) (args.length + 1)` を出力するプログラムが、既定と `-O1` で 500 を出力する。
- [x] 「同じ原因のほかの形」の表の呼び出しが、native と wasm32 の `-O3` で「正しい結果」の列のとおりになる。範囲内の `percent 50 1` と `write 3 2` は 5、`lent 2 2`・`short 3 2`・`before 2 2`・`three 2 3`・`arm 2 2` は 30 を返す。（T1 では native `-O3` の全 16 ケースを個別確認し、`tests/features.mjs simplify` で `cents`／`item` の native・wasm32 `-O0`／`-O3` を確認。全表の wasm32 個別確認は Phase 2 T2／CI 対象）
- [x] どの場所でも範囲内と分かっているグループの証明が残り、次のプログラムを `tsuzuri build Main.tz -O3 --emit llvm -o both.ll` でビルドした IR に、今と同じく `call void @llvm.trap` がない。

```text
def both_of :: ref [i64] -> i64 -> i64 -> i64 = \xs i n ->
    let rec read = \k -> if k == 0 then xs[i] else skip (k - 1)
    and skip = \k -> if k == 0 then xs[i] else read (k - 1)
    if i >= 0 && i < xs.length then (if n > 3 then read n else skip n) else 7
export def both :: i64 -> i64 -> i64 = \i n ->
    let xs = [10i64, 20, 30]
    both_of (ref xs) i n
```

- [x] `cargo test --locked --lib ranges::`、`cargo nextest run --locked --test suite_numeric bounds_checks::`、`cargo nextest run --locked --test suite_codegen simplify::`、`cargo nextest run --locked --test suite_frontend local_recursion::`、`node tests/features.mjs target/debug/tsuzuri simplify` が通る。（T1 では `ranges::`・`suite_codegen simplify`・`features.mjs simplify` を確認済み。`bounds_checks::`・`local_recursion::` およびワークスペース全体の T2 は Phase 2 で実行）

## 対象外

- 手順 5 の、自分で範囲を確かめてからほかの関数を呼ぶ形の証明を残すこと。グループの中を反復して事実を求める必要があり、PR72 の D6 を変える。
- `src/ranges_flow.rs` の `mut_locals` を使う証明の誤り。[GA62](GA62-ranges-flow-cfg-soundness.md) と GA68 で直す。GA62 の「進め方」5 は、誤った事実が `src/ranges_entry.rs` へ渡らないことを確かめるだけで、グループの関数の間の引き継ぎは扱わない。

## 実装と検証（2026-12-24）

### 変更内容
- `src/ranges_entry.rs`:
  - `same_lambda_owner` ヘルパーを抽出し、他関数からの呼び出しを引き継ぎと判定する条件に「呼び出し元・呼び出し先の双方が捕捉パラメータであること（`caller.parameters.iter().take(caller.capture_count)` および `param_idx < target.capture_count`）」を追加。
  - `entry_table_within` の `for component in sccs` ループで、同一 SCC かつ同一 `origin.parent` の兄弟 `$lambda` のサイトを統合して `finalize_function` へ渡すように変更。合計サイト数が `MAX_SITES`（1,024）を超えた場合は入口の事実を付与しない。
  - `finalize_function` で、`capture_by_local` と `map_param` により兄弟サイトの捕捉パラメータ番号を対象関数の捕捉パラメータ番号へ読み替え（非捕捉パラメータおよび型・可変性不一致は除外）。区間・長さの下限・`(p, k)` ペアのすべてで同じ読み替えを適用し、`carry_over_flags` は `site.target_id` で参照、`self_tail_updated` は `site.caller_id == target_id && site.target_id == target_id` の自己呼び出しでのみ設定。
- `tests/simplify.rs`: `ga91_let_rec_group_entry_facts_union_sibling_sites` を追加（`pick` の `@llvm.trap` を持つラムダ数が 1、`both_of` が 0）。
- `tests/fixtures/simplify/Main.tz`, `tests/features.mjs`（`simplify`）: `cents`（`5 1` / `-5 1` -> `500`）と `item`（`2 2` -> `30`, `3 0` -> `0`, `3 1` -> trap）を追加。
- `docs/architecture/05-llvm-wasm-and-abi.md`: `### 末尾再帰` の PR72 引き継ぎ規則の記述を更新（`gen-docs.mjs` は統合フェーズで実行）。

### 検証（T0 / T1）
- 修正前の再現確認: `target/debug/tsuzuri run` で既定 `-O3` が `cents 500 -500` / `item 30 3616444583815151626`（exit 0）、`-O0` が `cents 500 500` + trap（line 12:41）、`TSUZURI_RANGE_FLAGS=audit` が line 4:28 で overflow trap。
- `cargo fmt --all -- --check`: passed
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: passed
- `node scripts/slot.mjs -- cargo test --locked --lib ranges::`: `32 passed; 0 failed`
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_codegen simplify`: exit 0（`tests/simplify.rs` 13 テスト含む。nextest 集約行はログ上非表示）
- `node scripts/slot.mjs -- cargo build --locked && node tests/features.mjs target/debug/tsuzuri simplify`: `simplify: native/WASM at O0/O3 passed`, `features: 58 cases passed`
- 個別受け入れ確認（`target/debug/tsuzuri`）:
  - `Main.tz` の既定・`-O1`・`-O2`・`TSUZURI_RANGE_FLAGS=audit` すべて `cents 500 500` + `trap: index out of bounds at .../Main.tz:12:41`（exit 1）。
  - `cents (-5 - args.length) (args.length + 1)` の既定・`-O1`: `500`。
  - `both_of` `-O3 --emit llvm`: `call void @llvm.trap` 件数 `0`。
  - 「同じ原因のほかの形」native `-O3`: `percent 50 1`=`5`, `write 3 2`=`5`, `lent 2 2`=`30`, `short 3 2`=`30`, `before 2 2`=`30`, `three 2 3`=`30`, `arm 2 2`=`30`, `percent (-50) 1`=`-5`、範囲外 8 ケースすべて `rc=133`（SIGTRAP）。

### チケットからの逸脱・補足
- 兄弟間の引き継ぎ判定で、呼び出し元だけでなく呼び出し先も `param_idx < target.capture_count` であることを確認し、`map_param` でも `!site_param.mutable && !target_param.mutable && site_param.ty == target_param.ty` を確認する最小ガードを入れた。
- `bounds_checks::`・`local_recursion::`・全表の wasm32 個別実行・`docs/architecture.md` 再生成・ワークスペース T2 は統合 Phase 2 / CI で実施する。
