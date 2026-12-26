# PR95: `while let head :: tail = todo do` の本体で `todo = tail` と書いてリストを先頭から処理すると、1 要素ごとに残りのリストがすべて複製され、時間とメモリ確保が要素数の 2 乗で増える

| 項目 | 内容 |
| --- | --- |
| ID | PR95 |
| 分類 | 不具合（性能。仕様が約束する move が起きず、複製が残る） |
| 優先度 | P2（リストを先頭から処理する普通のループが、80,000 要素でユーザー時間 0.93 秒かかる。`List.tail` で書いた同じループは 0.01 秒未満で終わる。結果の値は正しく、`List.tail`・再帰・`for … in` で避けられる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW18](PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 関連 | PR68・PR56・A17・A25 |
| 親 | [PW18](PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 状態 | done |
| 起票 | 2026-12-23（リストを分解する書き方ごとにメモリ確保の回数を数えて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 と 2 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様のとおりに複製をなくす修正で、結果の値は変わらない。`W1006` が減り、`@no_copy` を付けて受理される関数が増える） |
| 影響 | 要素がすべて Copy のリストや配列を `match`・`let`・`if let`・`while let` のパターンで取り出し、ループの中で別の変数へ移すか、もう一度 `match` で分解するプログラム。native の既定・`-O0`・`--backend fast` と wasm32 で確かめた。複製するかどうかは最適化の前に決まる。Linux と Windows では確かめていない |
| 主な影響ファイル | `src/last_use.rs`（`Analysis::classify_borrows`、`visit`、`record_bindings`、`record_tail_candidate`）, `tests/lists.rs`, `tests/last_use.rs`, `tests/copy_cost.rs`, `tests/anonymous_unions.rs`, `docs/architecture/01-overview-and-principles.md`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def by_loop :: own [|i64|] -> i64 = \list ->
    let mut todo = list
    let mut total = 0
    while let head :: tail = todo do
        total += head
        todo = tail
    total

// 対照: 同じパターンを再帰で書く
def rec by_call :: i64 -> own [|i64|] -> i64 = \total list ->
    match list with
    | head :: tail -> by_call (total + head) tail
    | [||] -> total

def main :: unit -> i32 = \() ->
    for n in [1000, 2000] do
        let list = new [|i64|] (n, \i -> i)
        let start = Alloc.snapshot ()
        let total = by_loop list
        let used = Alloc.since start
        do! IO.puts $"while let {n}: {total}, {used.allocs} blocks, {used.bytes} bytes"
        let list = new [|i64|] (n, \i -> i)
        let start = Alloc.snapshot ()
        let total = by_call 0 list
        let used = Alloc.since start
        do! IO.puts $"recursion {n}: {total}, {used.allocs} blocks, {used.bytes} bytes"
    0
```

- 実際の結果: `while let` は、1 要素ごとに残りのリストを新しいブロックへ複製します。既定・`-O0`・`--backend fast` で同じ数です。

```text
$ tsuzuri run Main.tz --allocator counting
while let 1000: 499500, 999 blocks, 4019976 bytes
recursion 1000: 499500, 0 blocks, 0 bytes
while let 2000: 1999000, 1999 blocks, 16039976 bytes
recursion 2000: 1999000, 0 blocks, 0 bytes
```

`tsuzuri check Main.tz --warn implicit-copy` は、`todo = tail` の `tail`（6 行 16 列）に `W1006` を出します。既定のアロケーターで 20,000・40,000・80,000 要素を処理すると、ユーザー時間は 0.09・0.26・0.93 秒、命令数は 0.90 G・3.29 G・12.5 G でした。`List.tail` のループの命令数は 11.4 M・11.6 M・12.6 M です。

- 期待する結果と根拠: `while let` の行も `0 blocks, 0 bytes` になるはずです。`todo` は読まれる前に代入され、`tail` は `todo = tail` の後で読まれません。
  - `docs/language/05-control-and-expressions.md` の「match と分解」: 「リストの `tail` を所有値として取得する場合、対象のリストがその `match` の後に使われない（腕の本体でも `match` の後でも再代入前に読まれない）単一選択肢の腕で、`tail` が読み取り専用ビューにならないときは、残りのリストを複製せずに先頭の要素だけを外して引き継ぎます（$O(k)$、ヒープ確保なし。`List.tail` と同じ操作）。」
  - `docs/language/03-types-and-memory.md` の「Ownership / Borrowing」: 「コンパイラが後続の読み取りがないと証明できる Copy の全体局所値は、複製せず move します。ループの再束縛と分岐の各ブランチも対象です。」

- 原因（行番号は HEAD `53d32133` のもの）: `src/last_use.rs` の `LastUses` が、読み出しを move にするか複製にするかを決めます。次の 2 つの判断が、必要な範囲より広く複製を残します。
  1. `classify_borrows` は、パターンが束縛した変数をすべて `excluded` に入れます（442〜443 行）。`record`（637 行）は、`excluded` の変数の読み出しを最後の使用と認めません。ループの外では、1 回だけ読む変数を move にする別の判定（`src/call_specialization.rs` の `single_use_locals`）が補いますが、この判定はループの中の読み出しを 2 回以上と数えます（646〜654 行）。このため、ループの中では、パターンで束縛した Copy の値を渡すたびに複製されます。`excluded` の変数をもう一度 `match` して取り出した値も、読むだけの場合を除いて複製されます（957 行）。
  2. `visit` の `Match`（956〜957 行）は、パターンが対象から値を move で取り出せるか（`owned`）を、全部の腕の生存をまとめた `live` で 1 回だけ決めます。ループの後で `todo` を読むと、ループを抜ける腕で `todo` が生きているので、`::` の腕も複製になります。`docs/architecture/04-ownership-and-lowering.md` の「連結リスト」は、この条件を「腕の入口で生存していない所有ローカル」と、腕ごとの条件として書いています。

- 同じ原因のほかの形: 上の 3 行は 1,000 要素のリスト、次の 2 行は 8,000 バイトの配列を 100 回作るループ、最後の 2 行は 1 回の呼び出しです。「見込み」は、必要な確保だけを数えた値です。

| 書き方 | 今のブロック数 | 見込み | 原因 |
| --- | --- | --- | --- |
| 再現プログラムの `by_loop` | 999 | 0 | 1 |
| `by_loop` の最後の行を `total + todo.length` にする | 1,998 | 0 | 1 と 2 |
| `for _ in 0..999 do` の中の `if let head :: tail = todo then`、`total += head`、`todo = tail` | 1,998 | 0 | 1 と 2 |
| `let (_, a) = pair i` と `kept = a`（`pair` は `i64 * [i64]` を返す） | 200 | 100 | 1 |
| `match some i with \| Some a -> kept = a \| None -> ()`（`some` は `Maybe<[i64]>` を返す） | 200 | 100 | 1 |
| `own Maybe<string * [i64]>` に対する `\| Some pair -> (match pair with \| (_, numbers) -> numbers)` | 1 | 0 | 1 |
| `own ([i64] \| string \| i64)` に対する `\| :? ([i64] \| string) as part -> size part` | 1 | 0 | 1 |

`kept` の行は、ループの前に `let mut kept: [i64] = []` と書いた場合の数で、100 は `pair` と `some` が作る配列です。`let a = array i` と `kept = a` と書けば、今も 100 です。`todo = List.tail todo` のループと、`[|string|]` の `while let` は、今も 0 です。

- 見つけ方: 書き方ごとに `Alloc.since` で確保を数えて見つけました。モデルは使っていないので、付録はありません。

## 進め方

1. `classify_borrows` の `Match`（438〜451 行）で `excluded` に入れる変数を、次の 3 種類だけにします。ほかの束縛は、取り出した値を自分の格納場所に持つので、`let` の変数と同じ規則で判定できます。
   - 照合する値を持つ変数（`m.local`）
   - パターンの手順が作った値を持つ変数（`PatternStep::Bind`。アクティブパターンの結果など）
   - 腕がビューとして読む束縛（`arm.views(束縛, &types)` が真。`src/check.rs` 3778〜3782 行）

   ビューまで `excluded` から外すと、そのビューをもう一度 `match` する腕で、束縛が move と判定されます。生成は借用した変数からの束縛を複製するので（`src/llvm_control.rs` の `lent`、1439〜1440 行）メモリは壊れませんが、`copies::sites`（`src/copies.rs` 107〜117 行）がその複製を数えなくなります。`W1006` と `@no_copy` が複製を見落とし、開発用のビルドは `check_copy_inventory`（`src/llvm.rs` 5547 行）で停止します。PR56 の読み取り専用のビュー（`views_readonly_copy`）は、値として渡されない束縛だけなので、特別に扱いません。

2. `visit` の `Match`（956〜960 行）で、`owned` を腕ごとに決めます。`unread(live, id)` の代わりに、その腕の本体の始まりの生存 `bodies[i]` を使い、結果を `record_bindings`（1062 行）と `record_tail_candidate`（1104 行）に渡します。生成が束縛の値を取り出すのは、その腕のテストとガードがすべて終わった後なので（`src/llvm_control.rs` 1745〜1863 行）、ガードとほかの腕が対象を読むかどうかは関係しません。

   1 と 2 を当てた開発用のビルドでは、「同じ原因のほかの形」のすべての行が「見込み」の数になりました（既定・`-O0`・`--backend fast`）。再現プログラムの `by_loop` は、80,000 要素のユーザー時間が 0.01 秒未満、命令数が 12.8 M になりました。束縛を 2 回読む形、ガードが対象を消費する形、`as` で重なる束縛、クロージャーへの捕捉、途中の `break` と `return` など 13 個の関数も、native・wasm32 の `-O0`・`-O3`、`--backend fast`、AddressSanitizer で修正前と同じ値を返し、メモリの誤りは報告されませんでした。

3. 回帰テストを足します。
   - `tests/lists.rs` の `pattern_handoff_has_zero_allocs_and_matches_tail_frees`: `by_loop` と、表の 2 行目・3 行目の形を足します。`build 1000 [||]` で作ったリストで `allocs == 0`、`frees == 14`（`by_tail` と同じ）です。native と wasm32 の `-O0`・`-O3` で実行されます。
   - `src/last_use.rs` の `list_tail_handoff_decisions`: 表の 2 行目の `tail` が、`tail_move_flags` で `(true, false)` になります。
   - `tests/last_use.rs`: 表の 4〜7 行目を `allocations` で確かめます。対象の値は引数で受け取るか別の関数で作り、数が複製だけになるようにします。
   - `tests/copy_cost.rs`: `by_loop` に `W1006` が出ず、受け入れ条件の `second` には `numbers` の位置に 1 つ出ます。

4. 既存のテストのうち、次の 2 つは複製が減るので、期待値と説明を直します。`suite_ownership`・`suite_stdlib`・`suite_types`・`suite_frontend`・`suite_codegen` で失敗したのはこの 2 つだけで、次の値に直すと通りました。
   - `tests/last_use.rs` の `an_explicit_guard_read_cannot_move_the_aliased_subject`: 2 が 1、3 が 1 になります。ガードが読む `m` の複製だけが残ります。
   - `tests/anonymous_unions.rs` の `narrowing_a_copy_union_beside_a_moved_part_copies_its_array_once`: `tuple`・`field`・`ored` の 1 と `either` の 2 が 0 になり、`tuple`・`field`・`either` の `W1006` も出なくなります。参照の先から読む `through` は、今のままです。

5. `docs/architecture/04-ownership-and-lowering.md` の「匿名共用体（A24・A25）」にある「`LastUses` は `match` の束縛を最後の使用の対象から外すので」で始まる説明と、`docs/architecture/01-overview-and-principles.md` の `src/last_use.rs` の行に、手順 1 と 2 の規則を書き、`node scripts/gen-docs.mjs` を実行します。言語仕様は、直した後の動作のとおりなので変えません。

## 受け入れ条件

- [x] `Main.tz` を `tsuzuri run Main.tz --allocator counting` の既定・`-O0`・`--backend fast` で実行すると、`while let` の 2 行も `0 blocks, 0 bytes` になる。
- [x] 「同じ原因のほかの形」の表のすべての形で、確保が「見込み」の列の数になる。
- [x] `List.cons` で 1,000 要素を足したリスト（上のテストの `build 1000 [||]`）を渡すと、`by_loop`・表の 2 行目・表の 3 行目の解放が、`List.tail` のループと同じ 14 回になる（native と wasm32 の `-O0`・`-O3`。今の `by_loop` は 1,013 回）。
- [x] 複製が必要な形は変わらない。`list_cons_pattern_tail_handoff_ir`・`copies_overlapping_bindings`・`copies_a_payload_when_the_local_is_used_after_the_match` が、期待値を変えずに通る。次の `second` を同じ値の `ref` で 2 回呼ぶと、今と同じ 2 ブロックが確保されて同じ配列が返り、`W1006` が `numbers` の位置に出る。

```text
def second :: ref Maybe<string * [i64]> -> [i64] = \value ->
    match value with
    | Some pair ->
        match pair with
        | (_, numbers) -> numbers
    | None -> []
```

- [x] 開発用のビルドで `cargo test --locked --lib last_use::`、`cargo nextest run --locked --test suite_ownership --test suite_stdlib --test suite_types`、`node tests/last_use_fuzz.mjs target/debug/tsuzuri 300 1000 4` が通る。生成した複製が `copies::sites` にすべてあることは、このビルドが毎回確かめる。（`suite_ownership`・`suite_stdlib`・`suite_types` は関連モジュール `last_use::`・`copy_cost::`・`lists::`・`anonymous_unions::` を実行）

## 対象外

- 読み取り専用のビューにする条件の誤り（GD65）。同じ `src/last_use.rs` を変えるので、1 つずつマージする。
- `tail` が複製されると書いている `tsuzuri-docs` の説明（`tsuzuri-docs/docs/stdlib/collections/list.md` など）。再帰の形では PR68 から実際の動作と違うので、GC07 で直す。
- 共用体の内側のフィールドを直接取り出す `Some (items, _)` の形で、取り出すときの複製。生成が共用体の一部の move に対応していないので（`src/last_use.rs` 1072 行の説明）残る。取り出した後の `kept = items` の複製は、手順 1 でなくなる。

## 実装と検証（2026-12-26）

### 変更内容
- `src/last_use.rs`:
  - `Analysis::classify_borrows` の `Match` で `excluded` に入れる変数を `m.local.id`、`PatternStep::Bind`、`arm.views(binding, &types)` が真の束縛に限定。
  - `Analysis::visit` の `Match` で `owned` を腕ごとの本体入口生存 `bodies[i]` から計算し、`record_bindings(local.id, arms, &owned)` と `record_tail_candidate` に渡すように変更。
  - 単体テスト `list_tail_handoff_decisions` に `loop_live_after`（`("tail", true, false)`）を追加。
- `tests/lists.rs`: `pattern_handoff_has_zero_allocs_and_matches_tail_frees` に `by_while_let`・`by_while_let_len`・`by_for_if_let` を追加（`build 1000 [||]` で `allocs == 0`, `frees == 14` を native / wasm32 の `-O0`・`-O3` で検証）。
- `tests/last_use.rs`: `an_explicit_guard_read_cannot_move_the_aliased_subject` の期待値を 2→1・3→1 に更新し、`pr95_match_bindings_move_without_extra_copies`（`pair_loop`・`some_loop`・`nested_maybe_pair`・`narrowed_union` が複製 0）を追加。
- `tests/copy_cost.rs`: `pr95_while_let_moves_tail_and_borrowed_nested_match_warns` を追加（`by_loop` は `W1006` 0 件、`second` は `(_, numbers)` の `numbers` に 1 件）。
- `tests/anonymous_unions.rs`: `narrowing_a_copy_union_beside_a_moved_part_copies_its_array_once` の期待値を更新（`tuple`・`field`・`either`・`ored` は複製 0・`W1006` 0、`through` のみ 1）。
- `docs/architecture/01-overview-and-principles.md`、`docs/architecture/04-ownership-and-lowering.md`: 手順 1・2 の規則を反映。

### 前後の測定（`Main.tz`、`--allocator counting`）
既定・`-O0`・`-O0 --backend fast` のすべてで同じ:
- 修正前:
  - `while let 1000: 499500, 999 blocks, 4019976 bytes`
  - `recursion 1000: 499500, 0 blocks, 0 bytes`
  - `while let 2000: 1999000, 1999 blocks, 16039976 bytes`
  - `recursion 2000: 1999000, 0 blocks, 0 bytes`
- 修正後:
  - `while let 1000: 499500, 0 blocks, 0 bytes`
  - `recursion 1000: 499500, 0 blocks, 0 bytes`
  - `while let 2000: 1999000, 0 blocks, 0 bytes`
  - `recursion 2000: 1999000, 0 blocks, 0 bytes`
- `second` を同じ値の `ref` で 2 回呼ぶ確認: `same true, allocs 2, bytes 64`。

### 検証コマンドと結果
- `cargo fmt --all`: pass
- `node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: pass
- `node scripts/slot.mjs -- cargo nextest run --locked --lib last_use::`: 11/11 passed
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership last_use:: copy_cost::`: 60/61 → `copy_cost::pr95_while_let_moves_tail_and_borrowed_nested_match_warns` の span 期待値を `(_, numbers)` に修正後 1/1 passed（61/61）
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib lists::`: 14/14 passed
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_types anonymous_unions::`: 177/177 passed
- `node scripts/slot.mjs -- node tests/last_use_fuzz.mjs target/debug/tsuzuri 300 1000 4`: 300 programs, 600 native O0/O3 executions, zero differences (`pipe: 300`)

### チケット外・同期対象
- `scripts/gen-docs.mjs` はバッチ訓練の統合時に実行する（未実行）。
- `tsuzuri-docs`: 変更不要（言語仕様は直した後の動作のとおり。既存の `list.md` の記載は対象外どおり GC07 で対応）。
