# PR68: 所有リストの `h :: t` パターンで、対象が最後の使用のとき、tail が残りのリストを引き継ぐ

| 項目 | 内容 |
| --- | --- |
| ID | PR68 |
| 分類 | 実行速度（汎用のコード生成の変更。Wave 7 の子チケット） |
| 優先度 | P0（所有リストをパターンで分解する再帰は、関数型の書き方の基本形である。今は要素数の 2 乗の命令数と確保バイト数がかかる） |
| 規模 | M |
| 依存 | [PW06](_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md), ([PX08](PX08-paired-style-benchmarks-and-special-case-ledger-test.md)), ([PR62](_completed/PR62-static-drop-plan-for-moved-values.md)) |
| 後続 | [PW07](PW07-wave7-general-mechanisms-for-functional-style-parity.md) |
| 関連 | [PM04](_completed/PM04-list-representation.md)（リストの chunk の表現。所有する tail の束縛を独立したリストにすると決めた）, [PR56](_completed/PR56-match-ref-readonly-copy-payload-views.md)（読み取り専用の束縛をビューにする判定。同じ `src/last_use.rs`）, [PR63](_completed/PR63-owned-aggregate-slot-forwarding-within-functions.md)（32 B を超える集約値の格納場所の引き継ぎ。リストは対象外）, [A44](../_features/_completed/A44-byte-string-and-slice-rest-patterns.md)（配列の残りパターン） |
| 親 | [PW07](PW07-wave7-general-mechanisms-for-functional-style-parity.md) |
| 状態 | todo |
| 起票 | 2026-12-17（関数型と手続型の書き方の対を測った調査に基づく起票。HEAD `83f62df9`、コンパイラ `tsuzuri 2026.12.14+stable.1`。独立レビューは未実施） |
| 承認 | Phase 1 は不要（値の意味を変えない。複製が起きる条件と計算量の記述が変わるので、判断を D1〜D5 に記録する）。Phase 2 は**要承認**（今は `E1012` で拒否している、非 Copy の要素のリストからの束縛の move を受理する。言語仕様の所有権の規則が変わる。D6） |
| 改善する劣位 | 所有リストの `v :: rest` で束縛した `rest` を所有値として使うと、残りの要素全部を新しい chunk へ複製する。対象のリストがその後どこからも読まれないときも複製する。組み込みの `List.tail` は同じ操作が O(1) なので、書き方によって計算量が変わっている |
| 手本にする既存実装 | `src/llvm.rs:10499-10505`（`Builtin::ListTail`。`list_pop_front` で先頭を外す）、`src/llvm_list.rs:676-704`（`list_pop_front`）、`src/last_use.rs:887-926`（`record_bindings`。束縛を move にする判定）、`src/llvm_control.rs:1733-1745`（束縛を値にする出力と `moving_bindings`） |
| 主な影響ファイル | `src/last_use.rs`, `src/llvm_control.rs`, `src/llvm/emitter_expr.rs`, `src/copies.rs`, `src/ownership/checker_body.rs`, `src/control.rs`, `tests/lists.rs`, `tests/last_use.rs`, `tests/copy_inventory.rs`, `tests/effects_attributes.rs`, `tests/ownership.rs`, `tests/features.mjs`, `tests/fixtures/list_chunks/Main.tz`, `docs/language/05-control-and-expressions.md`, `docs/architecture/04-ownership-and-lowering.md` |
| 計測対象 | [PX08](PX08-paired-style-benchmarks-and-special-case-ledger-test.md) の「所有リストをパターンで分解する再帰」の対、「現状と計測」のプログラムの実行命令数（要素数を変えた伸び方）と確保の回数・バイト数、`benchmarks/run-apps.mjs`（遅くならないことの確認） |

## 実装者向け早見

- 対象は、所有するリストの `match` で、腕のパターンが `p1 :: … :: pk :: t` の形のものです。`t` を所有値として使う腕で、対象のリストが腕の本体でも `match` の後でも読まれないとき、`t` の複製をやめて、対象のリストから先頭の `k` 個を外した残りを `t` に渡します。外す操作は `List.tail` と同じ `list_pop_front` です。
- 判定は `LastUses`（`src/last_use.rs`）に足します。対象が「一時値か、腕の入口で生存していないローカル」であることは、`record_bindings` の引数 `owned` がすでに持っています（`src/last_use.rs:781-782`）。新しい解析は足しません。
- 出力は `match_expression`（`src/llvm_control.rs:1694-1746`）の、束縛を値にするループを変えます。先頭の要素の束縛を先に値にし、最後に対象のリスト全体をムーブして `list_pop_front` を `k` 回出力します。
- 対象が生存している、借用されている、`t` が読み取り専用のビューで済む、のいずれかのときは、今の出力のままです。
- Phase 1 は Copy の要素のリスト（今も受理される形）です。Phase 2（要承認）は、非 Copy の要素のリストで、先頭の要素と tail の move を受理します。
- **最初に読む**: `src/llvm_list.rs:1-22`・`585-620`・`676-704`・`784-806`、`src/control.rs:2105-2139`、`src/llvm/emitter_expr.rs:2369-2424`・`3896-3910`、`src/llvm_control.rs:1386-1405`・`1586-1588`・`1685-1746`、`src/last_use.rs:766-792`・`887-926`・`1448-1492`・`1594-1618`、`src/copies.rs:86-107`。

## 目的

1. 所有リストをパターンで分解する再帰の命令数と確保バイト数を、要素数に比例する量にする。
2. パターンの `t` と組み込みの `List.tail` が、同じ条件で同じ費用になるようにする。
3. 暗黙の複製の一覧（`W1006`、`@no_copy`）が、出力と同じ判定を使うようにする。

## 着手条件と停止条件

### 着手条件

- [PW06](_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) が `done` であること。[PR62](_completed/PR62-static-drop-plan-for-moved-values.md) が入っているときは、ムーブの記録の関数（`read_place` に足されたもの）を確かめておく。
- before の値を取ってあること（「現状と計測」のプログラム。[PX08](PX08-paired-style-benchmarks-and-special-case-ledger-test.md) が `done` ならそのランナーも使う）。

### 停止条件

- **S1**: `node tests/features.mjs` の `list_chunks`・`last_use`、`node tests/last_use_fuzz.mjs`、`TSUZURI_ASAN=1 node tests/user_drop.mjs target/debug/tsuzuri` のいずれかで、`live != 0`、二重解放、解放後の読み出しが出る場合。引き継ぎの条件が足りない。原因の形を特定できなければ、その形を今の複製へ戻す。
- **S2**: `benchmarks/run-apps.mjs` の 11 種目、または `benchmarks/algorithm` の `tsuzuri`・`tsuzuri_fp` のいずれかが、同じ計測機の 9 サンプルの中央値で 2% を超えて遅くなる場合。
- **S3**: Phase 2 で、所有権検査の変更が、今は受理しているプログラムを拒否する場合。Phase 2 は、受理する範囲を広げるだけにする。直せなければ Phase 2 を止めて報告する。

## 現状と計測

コード生成と仕様の現状（HEAD `83f62df9`）:

- リストは `%tz.list = { ptr, i64 }`（先頭の chunk と長さ）で、suffix は同じ chunk に短い長さを組み合わせたものです（`src/llvm_list.rs:1-22`）。
- `p :: t` は、`src/control.rs:2105-2139` で、検査 `length >= 1`、先頭の射影 `Index(対象, 0)`、tail の射影 `ListTail(対象, 1)` になります。`a :: b :: t` は入れ子で、`t` は `ListTail(ListTail(対象, 1), 1)` です。
- `ListTail` の場所は、`list_skip` で作ったビュー（chunk を所有しない）を一時の格納場所へ置きます（`src/llvm/emitter_expr.rs:3896-3910`）。束縛は、腕の入口でこの格納場所の別名になります（`src/llvm_control.rs:1586-1588`、`bind_alias`）。
- 束縛を値にするとき（`src/llvm_control.rs:1733-1745`）、`rest` は借用した場所の別名なので、`read_place` が `clone_value` を呼びます（`src/llvm/emitter_expr.rs:2381-2384`）。リストの `clone_value` は `list_clone` で（`4286`）、残りの要素を 1 つの chunk へ複製します。対象のリストは、自己末尾呼び出しの前（ほかの形ではスコープの出口）で全体を解放します。`-O0` の IR で、1 回の反復に `@tz.alloc`、chunk ごとの `llvm.memcpy`、元のリストの `@tz.free` があることを確かめました。
- `LastUses::record_bindings`（`src/last_use.rs:887-926`）は、束縛を move にする条件を `owned && disjoint && !arm.borrowed.contains(..) && movable` としています。tail の束縛は `arm.borrowed` に入り（`src/control.rs:1263-1272`）、`projection`（`src/last_use.rs:1594-1618`）は `Index`・`ListTail` に `None` を返すので `disjoint` も偽です。tail の束縛が move になることはありません。
- 組み込みの `List.tail` は、対象を消費して `list_pop_front` を出力します（`src/llvm.rs:10499-10505`）。先頭の要素を解放し、先頭の chunk が空になればその chunk を解放します。
- 要素が非 Copy のリストでは、`s :: rest` の `s` と `rest` を所有値として使うと `E1012`（`cannot move a non-Copy pattern variable bound through a reference or a collection element`、`src/ownership/checker_body.rs:1231-1240`・`7128-7137`）です。
- 言語仕様の記述は `docs/language/05-control-and-expressions.md:168` です。「リストの `tail` を所有値として取得したい場合は要素型に対して `Copy` 制約が要求され、残りの要素が独立した新しいリスト（1 つの chunk）にディープコピーされます（そのため、巨大なリストを走査する場合は、tail のコピーを繰り返す再帰ではなく、計算量 $O(n)$ の `for…in` ループを使用することで不要なメモリコピーを完全に回避できます）。」`164` 行目は、非 Copy の値の束縛を読み取り専用のビューと定めています。
- 暗黙の複製の一覧（`src/copies.rs:86-107`）は、tail の束縛の読み出し（`CopyKind::Tail`、`src/ownership.rs:2770`）を、`moves_binding` に関係なく複製として数えます。

計測に使ったプログラム（`main` は、引数で種類と要素数を受け取り、`build n [||]` で作ったリストを 1 回たどる）:

```tsuzuri
def rec by_pattern :: own [|i64|] -> own i64 -> i64 = \xs acc ->
    match xs with
    | [||] -> acc
    | v :: rest -> by_pattern rest (acc + v)

def rec by_tail :: own [|i64|] -> own i64 -> i64 = \xs acc ->
    if List.is_empty (ref xs) then acc
    else
        let v = List.head (ref xs)
        by_tail (List.tail xs) (acc + v)

def rec build :: own i64 -> own [|i64|] -> [|i64|] = \n acc ->
    if n == 0 then acc else build (n - 1) (List.cons n acc)
```

計測条件: Apple M1 Max、macOS（Darwin 27.2.0）、Apple clang 21.0.0、`--no-kg`、負荷平均 160〜210。値は `/usr/bin/time -l` の実行命令数（3 回の最小値）で、プロセスの起動とリストの構築を含みます。

| 形 | 水準 | 8,000 要素 | 16,000 要素 | 32,000 要素 |
| --- | --- | ---: | ---: | ---: |
| 構築だけ | `-O3` | 15.80 M | 15.50 M | 15.80 M |
| `v :: rest` の再帰 | `-O3` | 73.16 M | 232.79 M | 840.18 M |
| `List.tail` の再帰 | `-O3` | 15.48 M | 16.17 M | 16.63 M |
| `List.fold` | `-O3` | 15.35 M | 15.83 M | 15.88 M |
| 構築だけ | `-O0` | 15.79 M | 16.62 M | 17.76 M |
| `v :: rest` の再帰 | `-O0` | 74.20 M | 234.14 M | 841.62 M |
| `List.tail` の再帰 | `-O0` | 17.10 M | 18.65 M | 21.46 M |

- `v :: rest` の再帰から構築だけの値を引くと、`-O3` で 57.4 M・217.3 M・824.4 M で、要素数が 2 倍になるごとに 3.8 倍になります。
- 1,000,000 要素と 2,000,000 要素では、`List.tail` の再帰から構築だけを引いた値は、`-O3` で 17.9 M・35.5 M、`-O0` で 112.7 M・224.0 M です（2 倍の要素で 1.98 倍）。
- `--allocator counting` と `Alloc.snapshot`・`Alloc.since` で測った 1,000 要素のリスト（chunk 14 個）の確保は、`v :: rest` の再帰が 999 回・4,019,976 バイト（解放 1,013 回）、`a :: b :: rest` の再帰が 499 回（解放 513 回）、`List.tail` の再帰が 0 回（解放 14 回）です。`-O0` と `-O3` で同じです。
- `while let v :: rest = xs do … xs = rest` も、反復ごとに `@tz.alloc` と `llvm.memcpy` を出力します（IR で確かめた）。
- 配列の `[v, ..rest]` を `own [i64]` で受けて `rest` を渡す再帰も、同じ伸び方です（`-O3` で 72.2 M・230.3 M・834.3 M）。`ref [i64]` で受ける形は線形で、2,000,000 要素で完了します。`Vec` は配列のパターンを受け付けません（`E1003`）。
- `ref [|i64|]` で受けて `by_ref_pattern (ref rest) (acc + v)` と再帰する形は、32,000 要素まで線形ですが、1,000,000 要素では `-O0` でも `-O3` でも `trap: stack overflow` になります。tail のビューが呼び出し元のフレームの格納場所にあり、自己再帰がループにならないためです。
- 測っていないもの: WebAssembly、実行時間、非 Copy の要素のリスト（今はコンパイルできない）。

## 変えてはいけない意味

1. `match` が選ぶ腕、束縛の値、評価の順序、ガードの評価の回数を変えない。ガードが偽になった腕は、対象のリストを変えない。
2. 各要素の解放は 1 回だけにする。Phase 1 の要素は Copy 型で、Copy 型は利用者定義の `Drop` を持てない（`docs/language/03-types-and-memory.md:360`）ので、解放の時点が早まっても利用者のコードは実行されない。Phase 2 の解放の順序は「仕様」で定める。
3. 対象が `match` の後に読まれる場合、借用した値の場合、参照の先・フィールド・要素の場合は、今と同じビューと複製にする。
4. `ref` のパターン、`for`、`List.fold`、`List.tail` の出力を変えない。
5. Native と WebAssembly、`-O0` と `-O3`、fast バックエンド、`-g` で同じ意味にする。IR は決定的に保つ。

## 仕様

### Phase 1: Copy の要素のリスト

**引き継ぎの条件**（すべて満たすとき、その腕の tail の束縛 `t` は残りのリストを引き継ぐ）:

1. `match` の対象が、一時値か、腕の入口で生存していない所有ローカルである（`record_bindings` の `owned`。腕の本体でも `match` の後でも、代入される前に読まれない）。
2. 腕の選択肢が 1 つである。
3. 射影が「`ListTail` を 1 個以上重ねたもの」で、いちばん内側が対象のローカルである束縛が、ちょうど 1 つある。これを `t`、`ListTail` の個数の合計を `k` とする。
4. ほかの束縛の射影は、どれも対象の先頭 `k` 個の要素（`Index(ListTail…(対象), i)`）か、その内側のフィールド・ペイロードである。対象の全体や、別の tail を束縛していない。
5. `t` の型が、Copy で解放が要る型である（Copy の要素のリスト）。
6. `t` が、その腕で読み取り専用のビューにならない（`TypedMatchArm::views` と `LastUses::views_readonly_copy` がどちらも偽）。

**出力**:

- 引き継ぐ腕では、`t` 以外の束縛を先に、今と同じ方法で値にする（先頭の要素は複製になる）。この腕の束縛は、読み取り専用のビュー（PR56）にしない。
- その後で、対象のリスト全体をムーブする。`read_place`（`src/llvm/emitter_expr.rs:2369`）を、対象のローカルを `moving_bindings` に入れた状態で、`take = true`・`relocate = true` で呼ぶ。対象の格納場所にはゼロが書かれ、スタック上のリテラルのリストはヒープへ移る。
- ムーブした値に `list_pop_front` を `k` 回出力し、結果を `t` に束縛する。
- 出力の時点で次のどれかに当たる腕は、引き継がずに今の複製を出力する: 対象が借用したローカルである（`lent`、`src/llvm_control.rs:1392-1393`）。対象が SSA の値で持たれている（`ssa_place_value` が値を返す）。このとき、`t` を `moving_bindings` に入れない。

**暗黙の複製の一覧**: `src/copies.rs:99-107` の条件に `CopyKind::Tail` を足す。引き継ぐ `t` の読み出しは、`W1006`・`@no_copy`（`E1031`）・LSP の表示・KG の事実に複製として出ない。

**計算量**: 対象の最後の使用のとき、`p1 :: … :: pk :: t` の `t` の束縛は O(k) で、確保しない。それ以外のときは今と同じ O(残りの要素数) の複製である。

### Phase 2: 非 Copy の要素のリスト（要承認）

- 対象が、所有するリストのローカル全体か一時値で、参照の先・フィールド・要素・利用者定義の `Drop` を持つ型の内側ではないとき、選択肢が 1 つの腕 `p1 :: … :: pk :: t`（または `[|p1, …, pk|]`）で、要素と tail を通る非 Copy の束縛を所有値として使える。
- 腕の本体が、そうした束縛を 1 つでも move するとき、その腕を「消費する腕」と呼ぶ。消費する腕では、要素と tail を通る束縛がすべて所有値になる。束縛は、パターンとガードが成立した後に、先頭の要素から順に move し、最後に `t` が残りを引き継ぐ。束縛しなかった先頭の要素は、`t` が引き継ぐ時点で、先頭から順に解放する。`t` を束縛しなかった腕では、残りのリストは今と同じ時点（腕の終わり）で解放する。
- 消費する腕を持つ `match` は、対象を消費する。`match` の後で対象を読むと、既存の `E1012`（move 済みの値の使用）になる。ガードの中では、束縛は今と同じ読み取り専用のビューである。
- 消費しない腕（束縛を読むだけの腕）は、今と同じビューである。今コンパイルできるプログラムの意味は変わらない。
- 出力は Phase 1 と同じ経路を使う。先頭の要素の束縛は、要素の格納場所から値を読んでゼロを書く（`read_place` のムーブ）。`list_pop_front` は、ゼロになった要素を解放しても何も起きない。

## 設計

- **判定の置き場所**: `LastUses::with_budget`（`src/last_use.rs:36-79`）は、今は「束縛の move」→「読み取り専用のビュー」の順に求めています。引き継ぎは、次の順に足します。
  1. `record_bindings` が、条件 1〜5 を満たす腕の「候補」（`t` の span と、同じ腕のほかの束縛の ID）を記録する。
  2. `collect_readonly_copy_views` を今と同じ引数で呼ぶ。
  3. 候補のうち、`t` が読み取り専用のビューにならなかったものを確定する。確定した `t` の span を `bindings` に足し、同じ腕のほかの束縛を `readonly_views` から外す。
- **出力側の判定**: `match_expression` は、「束縛の射影が `ListTail` の連鎖」「`moves_binding(binding.span)` が真」「`lent` でない」で引き継ぎを選びます。`k` は射影から数えます。`LastUses` に新しい問い合わせは要りません。
- **先頭の要素を先に値にする理由**: `list_pop_front` は、先頭の chunk が空になるとその chunk を解放します。先頭の要素の別名（`list_locate` が返したポインタ）は、その後は使えません。束縛の一覧を 2 回たどり、1 回目で `t` 以外、2 回目で `t` を処理します。
- **PR62・PR63 との関係**: 対象のムーブは `read_place` を通すので、[PR62](_completed/PR62-static-drop-plan-for-moved-values.md) の解放計画には、通常のローカル全体のムーブとして見えます。空リストの腕では対象が生存し、`::` の腕ではムーブ済みなので、対象は PR62 の「動的ローカル」になり、出口の解放は null の判定だけで終わります（`list_free_chunks`、`src/llvm_list.rs:758-780`）。「対象が `match` の後に読まれない」の判定は `LastUses` の生存の情報を使い、`DropPlan::dead_after` と同じ内容の解析を足しません。[PR63](_completed/PR63-owned-aggregate-slot-forwarding-within-functions.md) は 32 B を超える集約値が対象で、16 B のリストの記述子には触れません。
- **名前による特別扱いとの関係**: 今は、`List.tail` という名前の組み込みを呼んだときだけ O(1) です。この変更で、同じ操作をパターンで書いても同じ `list_pop_front` に乗ります。`Builtin::ListTail` は公開 API なので残します。

## 実装手順

1. before を取る。「現状と計測」のプログラムを `target/scratch/PR68/` に書き、`-O0`・`-O3` の命令数と、`--allocator counting` の確保の回数を控える。
2. `src/last_use.rs` に候補の記録と確定を足す。確認: `cargo nextest run --locked --test suite_ownership last_use::`（足したテスト: 引き継ぐ形で `moves_binding` が真、対象が生存する形・`as` で全体を束縛する形・選択肢が 2 つの形・`t` が読むだけの形で偽）。
3. `match_expression` と `read_place` の呼び出しを変える。確認: `cargo nextest run --locked --test suite_stdlib lists:: list_fsharp::`、`cargo nextest run --locked --test suite_frontend pattern_matching:: if_let::`、`cargo nextest run --locked --test suite_codegen tail_recursion:: stack_frames::`。
4. `src/copies.rs` を変える。確認: `cargo nextest run --locked --test suite_ownership copy_inventory:: copy_cost::`、`cargo nextest run --locked --test suite_types effects_attributes::`。
5. `cargo build` の後、`node tests/features.mjs target/debug/tsuzuri list_chunks`・`last_use`・`if_let`、`node tests/last_use_fuzz.mjs target/debug/tsuzuri 300 1000 4`、`TSUZURI_ASAN=1 node tests/user_drop.mjs target/debug/tsuzuri` を通す。S1 を判定する。
6. after を取り、受け入れ条件の値と S2 を判定する。
7. Phase 1 の文書を更新する。ここまでを 1 つのコミットにする。
8. （Phase 2、承認の後）`src/control.rs` と `src/ownership/checker_body.rs` で、消費する腕の束縛を所有値として受理する。`src/last_use.rs` の条件 5 を非 Copy の型へ広げ、先頭の要素の束縛を move にする。確認: `cargo nextest run --locked --test suite_ownership ownership:: user_drop:: last_use::` と手順 3・5 のテスト。

## テスト計画

- `tests/lists.rs`（`emit_library`、`247` 行目の補助関数を使う）:
  - `by_pattern` の IR に、`@tz.alloc` と `llvm.memcpy` がなく、`loop:` へ戻る前に対象の格納場所へ `store %tz.list zeroinitializer` がある。
  - `a :: b :: rest` で、chunk を解放する分岐（`icmp eq i64 …, 1` と `@tz.free`）が 2 組ある。
  - 対象を `match` の後で読む関数、対象が `ref` の関数、`(v :: rest) as all` の形、OR パターンの腕、`rest` を `List.len (ref rest)` で読むだけの腕は、IR が変更前と同じである。
  - ガードのある腕（`v :: rest when v > 0`）で、引き継ぎの命令がガードの成立のブロックより後にある。
  - 2 回の出力が一致する。
- 実行のテスト（`tests/fixtures/list_chunks/Main.tz` と `tests/features.mjs` の `list_chunks` に足す。Native の `-O0`・`-O3` と `wasm32`、`live == 0`）:
  - chunk の境界をまたぐ長さ（`i64` で 1・2・4・7・11・4,093・4,094 個の前後）で、`v :: rest`・`a :: b :: rest`・`let v :: rest = xs else …`・`if let`・ガードのある腕の合計が、JavaScript の BigInt の参照と一致する。
  - 要素が `[i64]`（Copy で解放が要る）のリストで、同じ形の結果が一致する。
  - `Alloc.snapshot`・`Alloc.since` で、1,000 要素の `by_pattern` の確保が 0 回、解放が chunk の個数と同じである（`List.tail` の形と同じ値）。
  - スタック上のリテラル `let xs = [|1, 2, 3|]` を対象にした形が、正しい値を返す。
- `tests/copy_inventory.rs`: 引き継ぐ `rest` が複製の一覧に出ず、対象が生存する形の `rest` は `tail` として出る。`@no_copy` を付けた `by_pattern` が受理される（`tests/effects_attributes.rs`。`@no_copy` の検査は `src/effects.rs` が同じ一覧 `copies::sites` を使う）。
- Phase 2: `tests/ownership.rs` で、`[|string|]` の `s :: rest` の move が受理され、`match` の後の対象の読み出しが `E1012` になる。`tests/fixtures/list_chunks/Main.tz` の `tracked_*`（解放を数える要素）の形で、各要素の解放が 1 回で、順序が「仕様」のとおりである。

## ドキュメント

- [docs/language/05-control-and-expressions.md](../docs/language/05-control-and-expressions.md) の `168` 行目を書き換える: 対象がその `match` の後に使われないとき、tail は残りのリストを複製せずに引き継ぐ（O(1)、確保なし）。対象を後で使うときは、今と同じ複製になる。`467` 行目の `tail` の説明の隣に、パターンでも同じ費用になることを書く。Phase 2 で、`162`・`164` 行目に、所有リストを消費する腕の規則を足す。
- [docs/architecture/04-ownership-and-lowering.md](../docs/architecture/04-ownership-and-lowering.md) の「連結リスト」の節（`455` 行目の suffix の説明）と「所有権」の節に、引き継ぎの条件と出力を書く。
- `Tsuzuri-Reference`: `docs/expressions/pattern-matching.md`（`191`・`208` 行目の tail の説明）、`docs/stdlib/collections/list.md`（`42` 行目）、`docs/ownership/ownership-and-move.md`（`W1006` の節）を同じ内容に直す。
- `docs/language.md`・`docs/architecture.md` は Wave の締めくくりで再合成する。

## 受け入れ条件

- [ ] `by_pattern` の実行命令数から構築だけの値を引いた値が、16,000 要素と 32,000 要素、1,000,000 要素と 2,000,000 要素のそれぞれで、2.2 倍未満の伸びになる（起票時は 3.8 倍）。`-O0` と `-O3` の両方で確かめる。
- [ ] 2,000,000 要素で、`by_pattern` の値が `by_tail` の値の 1.2 倍以下になる（どちらも構築だけの値を引く）。
- [ ] 1,000 要素の `by_pattern` と `a :: b :: rest` の形の確保が 0 回で、解放の回数が `by_tail` と同じになる（起票時は 999 回と 499 回）。
- [ ] `list_chunks`・`last_use` のスイートが、Native の `-O0`・`-O3` と `wasm32` で `live == 0` で通る。サニタイザのスイートが通る。
- [ ] 対象が生存する形、借用の形、読むだけの形の IR が変更前と一致する。
- [ ] 暗黙の複製の一覧と出力が一致する（引き継ぐ `rest` に `W1006` が出ない）。
- [ ] `benchmarks/run-apps.mjs` と `benchmarks/algorithm` が遅くならない（S2）。
- [ ] （Phase 2）承認の記録があり、非 Copy の要素のリストで各要素の解放が 1 回であることを、解放を数える要素のテストで確かめてある。

## 落とし穴

- `list_pop_front` は、長さが 1 以上であることを前提にします。パターンの検査 `length >= k` が通った後にだけ出力します。
- `record_bindings` は、ループの再走査などで同じ束縛を複数回たどります。`bindings` が `and_modify` で「すべての回で move」のときだけ真にしているのと同じく、候補も、すべての回で条件を満たしたときだけ残します。
- `read_place` は、対象のローカルが `borrowed_locals` に入っていると複製します（`clones_on_take`、`2412-2424`）。`match` の対象が場所のとき、`match_expression` は対象の別名を `borrowed_locals` に入れています（`1394-1396`）。ムーブにするには、束縛のムーブと同じく `moving_bindings` に入れてから呼びます。
- 引き継がない腕で `t` を `moving_bindings` に入れると、`read_place` が `list_skip` のビューの記述子をそのまま所有値として返します。対象と `t` の両方が同じ chunk を解放し、二重解放になります。`src/llvm_control.rs:1738-1740` の既存の分岐は、射影が `ListTail` の連鎖の束縛を通さないようにします。
- `-g` のビルドでは、束縛が格納場所を経由します（`src/llvm_control.rs:1505`）。引き継ぎは別名に依らないので同じ出力になりますが、デバッガで `rest` の値が見えることを `node tests/debugger.mjs` で確かめます。
- 自己末尾再帰では、戻り辺の前に対象の仮引数を解放します。引き継いだ後の格納場所はゼロなので、解放は何もしません。ゼロを書き忘れると二重解放になります。
- `while let v :: rest = xs do … xs = rest` の形は、本体が全経路で `xs` へ代入するときだけ、対象が「後で読まれない」になります。判定は `LastUses` の生存の情報に任せ、構文の形で特別扱いしません。
- 引き継ぎで確保がなくなるので、複製の確保の失敗によるトラップも起きなくなります。確保の回数を固定している既存のテストがあれば、期待値を独立に数え直します。

## 対象外

- 配列の残りパターン `[v, ..rest]` を所有の配列として渡す再帰。同じ 2 乗の伸び方だが、配列は確保の先頭のポインタでしか解放できず、`Array.tail` も O(n) である。O(1) で消費する相手の操作がないので、表現を変えない限り同じ方法は使えない。`ref [T]` で受ける形は線形である。
- `ref [|T|]` で受けて `(ref rest)` を渡す再帰が、1,000,000 要素でスタックをあふれさせること。計測で見つけた事実として報告する。
- 対象がフィールドや参照の先にある場合の引き継ぎ。
- 先頭の chunk を残したまま長さだけを縮める表現（解放を遅らせる方式）。
- Phase 1 で、Copy で解放が要る要素（配列など）の先頭の束縛を move にすること。Phase 2 の経路ができた後に同じ条件へ広げる。

## 決定事項

- **D1**（委任で決定）: PM04 の「所有する tail のパターン束縛は独立したノード列を作る」（`_perfs/_completed/PM04-list-representation.md:222`）を、対象の最後の使用のときに限って改める。リストは共有されないので、対象がその後読まれないとき、複製と引き継ぎは値として区別できない。変わるのは費用（確保の回数、計算量）だけである。
- **D2**（委任で決定）: 「対象が最後の使用である」は、`LastUses` の既存の生存の情報（`record_bindings` の `owned`）で判定する。PR56 と同じ前処理に置き、出力と暗黙の複製の一覧が同じ結果を使う。
- **D3**（委任で決定）: 引き継ぐ腕では、同じ腕の束縛を読み取り専用のビューにしない。ビューを残すと、先頭の chunk の解放の後にビューが無効になる。先頭の要素の複製（要素 1 個分）より、tail の複製（残り全部）をなくすほうを優先する。
- **D4**（委任で決定）: `t` が読むだけで済む腕は、PR56 のビューのままにする。どちらも確保しないので、今の出力を変えない。
- **D5**（委任で決定）: 引き継ぐ `t` を、`W1006`・`@no_copy` の複製の一覧から外す。一覧の定義（実際に起きる、要素数に比例する暗黙の複製）は変えない。複製が起きなくなった位置が一覧から消える。
- **D6**（要承認）: 非 Copy の要素のリストで、先頭の要素と tail の束縛の move を受理する（Phase 2）。今は `E1012` で、`docs/language/05-control-and-expressions.md:162`・`164` が禁止を定めている。受理する条件、解放の順序、`match` の後の対象の扱いは「仕様」の Phase 2 のとおりで、承認までは実装しない。
