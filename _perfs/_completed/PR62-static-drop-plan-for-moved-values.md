# PR62: ムーブ済みの値の解放とゼロ書き込みを、関数ごとの解放計画で静的に省く

| 項目 | 内容 |
| --- | --- |
| ID | PR62 |
| 分類 | 実行速度・ビルド速度・サイズ（汎用のコード生成の変更。Wave 6 の子チケット） |
| 優先度 | P0（ムーブと解放の出力方式を変える。出力 IR の解放呼び出しとゼロ書き込みが減り、実行時の `free(NULL)` が LLVM の最適化とビルド構成に左右されなくなる。[PR63](../PR63-owned-aggregate-slot-forwarding-within-functions.md) と [PR64](../PR64-in-place-owned-parameter-result-abi.md) が、この計画の「ムーブ済み」の情報を使う） |
| 規模 | L |
| 依存 | [PW04](PW04-wave4-idiomatic-functional-performance-parity.md), ([PX07](../PX07-owned-handoff-and-drop-measurement.md)), ([PR61](../PR61-inline-null-check-in-free-wrapper.md)) |
| 後続 | [PR63](../PR63-owned-aggregate-slot-forwarding-within-functions.md), [PW06](../PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) |
| 関連 | [PB45](PB45-elide-static-dead-drops-and-nonrecursive-loop-blocks-in-ir.md)（リテラルとスタックバッファの解放の省略。基本ブロックをまたぐデータフローは対象外だった）, [PR57](PR57-large-owned-value-internal-abi-and-sret-reuse.md)（基本ブロック内の `moved_slots`）, [PR56](PR56-match-ref-readonly-copy-payload-views.md), [B07](../../_features/_completed/B07-user-drop.md)（利用者定義の解放と live フラグ）, [PM21](PM21-recursive-union-late-drop-fbip-cell-reuse.md) |
| 親 | [PW06](../PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) |
| 状態 | done |
| 起票 | 2026-12-17（`benchmarks/algorithm` の `Tsuzuri (FP)` の調査に基づく起票。HEAD `97017e1f`、コンパイラ SHA-256 `abe82e4a…`。行番号は HEAD `97017e1f` で確認した。独立レビューは未実施） |
| 承認 | 不要（解放の回数・順序・時点を変えない内部最適化。環境変数 `TSUZURI_DROP_PLAN` を足すので、判断を D1〜D11 に記録する） |
| 改善する劣位 | コード生成は、ムーブを「読み出し＋ゼロ書き込み」、スコープの出口を「全フィールドへの無条件の `@tz.free`」として出力する。「ムーブ済みなので解放しない」という判定は、基本ブロックの中だけで働く。`regex` の `tsuzuri_fp` の出力 IR には `@tz.free` の呼び出しが 5,352 個、ゼロ書き込みが 4,747 個あり、命令型（772 個・1,020 個）の 5〜7 倍である。既定のビルドでは LLVM がこれを消しきれず、1 サンプルあたり 1,867,766 回の `free(NULL)` が実行される。命令型でも `Main.main` に解放の呼び出し箇所が 394 個残る |
| 手本にする既存実装 | `src/last_use.rs`（関数ごとの前処理。`(SpanKey, ローカルの ID)` で引く表を作り、コード生成が引く）、`src/ownership/checker_body.rs:11807`（`Checker::merge`。分岐の合流で「全経路でムーブ済み」を積集合で求める）、`src/llvm_ranges.rs`（`TSUZURI_RANGE_FLAGS` の `off`・`proven`・`audit`） |
| 主な影響ファイル | `src/llvm_drop_plan.rs`, `src/llvm/emitter_expr.rs`, `src/llvm_control.rs`, `src/llvm_exception.rs`, `src/llvm_frame.rs`, `src/llvm_recursive.rs`, `src/llvm_select.rs`, `src/llvm.rs`, `src/last_use.rs`, `src/main.rs`, `src/cache.rs`, `src/server.rs`, `tests/drop_plan.rs`, `tests/fixtures/drop_plan/Main.tz`, `tests/suite_codegen.rs`, `tests/storage.rs`, `tests/objc_weak.rs`, `README.md`, `docs/architecture/01-overview-and-principles.md`, `docs/architecture/04-ownership-and-lowering.md`, `docs/architecture/05-llvm-wasm-and-abi.md`, `docs/language/01-overview-and-declarations.md` |
| 計測対象 | `node benchmarks/run-handoff.mjs --suite algorithm`（出力 IR の `@tz.free` とゼロ書き込みの個数、1 サンプルあたりの実行命令数、`free(NULL)` の回数）、`benchmarks/algorithm/run.mjs`（`-O3` のビルド時間、`__text`、時間）、`benchmarks/run-apps.mjs`、`benchmarks/run-build.mjs` |

## 実装者向け早見

- 新しい前処理 `DropPlan` を足します。関数の本体を 1 回たどり、所有ローカルごとに「どの出口でもムーブ済みか生存かが静的に決まる」かを判定します。決まるローカルを**静的ローカル**、決まらないローカルを**動的ローカル**と呼びます。
- 静的ローカルは、ムーブのときにゼロを書かず、ムーブ済みの出口では解放を出力しません。動的ローカルは、今の方式（ゼロ書き込みと無条件の解放）のままにします。計画に載らないものは必ず今の方式に落ちるので、判定を誤って解放を落とす経路を作らない構造にします。
- 所有権検査の結果（`State.moved`・`moved_always`）はそのまま使いません。検査の後に本体が書き換わり（`gpu_devices::lower_kernels`、`ce_inline::inline_std_sync_ces`）、release のビルドは所有値のない本体の検査を省くからです（D1）。合流の規則だけを手本にします。
- 監査モード `TSUZURI_DROP_PLAN=audit` を足します。今の方式の出力を保ったまま、計画が「ムーブ済み」とした出口で格納場所が null でなければトラップします。
- **最初に読む**: `src/last_use.rs:11-29`・`81-83`、`src/llvm/emitter_expr.rs:2380-2391`（`read_place`）・`8305-8375`（`drop_slot`・`drop_scope`・`drop_all`）・`633-637`（`begin`）、`src/llvm_control.rs:1733-1745`・`1767-1808`、`src/ownership/checker_body.rs:11807`。

## 目的

1. ムーブ済みであることが静的に決まる値について、解放の呼び出しとゼロ書き込みを出力しない。
2. 実行時の `free(NULL)` を、LLVM の最適化とビルド構成（自動 ThinLTO か `--lto full` か）によらず、なくす。
3. 出力 IR を小さくして、`-O3` のビルド時間と成果物のサイズを減らす。
4. [PR63](../PR63-owned-aggregate-slot-forwarding-within-functions.md) が使う「この読み出しの後、元のローカルは二度と読まれない」という情報を、表として提供する。

## 着手条件と停止条件

### 着手条件

- [PX07](../PX07-owned-handoff-and-drop-measurement.md) が `done` であること。
- before を `target/perf/PR62-before` に取ってあること。

### 停止条件

- **S1**: 監査モードで `cargo nextest run --locked --workspace`、`tsuzuri test --doc std -O0`・`-O3`、`node tests/features.mjs` の全 shard のいずれかがトラップする場合。計画とコード生成の「ムーブ」の判定が食い違っている。原因を直せなければ、該当する構文のローカルを動的に戻す。
- **S2**: 解放の回数を数えるテスト（`tests/user_drop.rs`、`tests/consuming_update.rs`、`tests/vec.rs`、`tests/recursive_types.rs` の `pm18_*`、`tests/last_use.rs`）のどれかが変わる場合。意味が変わっているので、止めて報告する。
- **S3**: `benchmarks/run-build.mjs` の `-O0` のビルド時間、または `benchmarks/algorithm` の命令型 `tsuzuri` の `-O0` のビルド時間が、同じ計測機の 9 サンプルの中央値で 3% を超えて増える場合（前処理の費用が、IR が減る効果を上回っている）。

## 現状と計測

コード生成の現状（HEAD `97017e1f`）:

- ムーブは `read_place` が出力します。値を読み、元の格納場所へ `zeroinitializer` を書きます（`src/llvm/emitter_expr.rs:2386`）。`try` の外でローカル全体を読んだときだけ、格納場所の名前を `moved_slots` に入れます（`2387-2388`）。フィールド単位のゼロ書き込みは `zero_slot_fields`（`898-942`）で、`1714`・`2291`・`2331`・`2352`・`2486` から呼ばれます。
- 解放は `drop_slot`（`8305`）、`drop_scope`（`8352`）、`drop_all`・`drop_all_except` が出力します。`Vec` などは `drop_value`（`3972`）がデータのポインタへ `@tz.free` を出力します。
- `moved_slots`（`src/llvm.rs:9358-9360`）は「現在の基本ブロックで無条件にムーブした格納場所」で、`begin()` が新しいブロックのたびに消します（`src/llvm/emitter_expr.rs:636`）。解放の出力の中の分岐（SSO の判定、利用者定義の解放、共用体のタグの `switch`）も `begin()` を呼ぶので、そこでも消えます。
- `return` の経路（`emit_return`、`src/llvm_control.rs:100-128`）は、一時値を `drop_framed` で解放し、`moved_slots` を見ません。
- 分解パターンの束縛は、`$match` の格納場所のフィールドから値を読み、元をゼロにして、新しい格納場所へ書きます（`src/llvm_control.rs:1733-1745`）。腕の終わり（`1767-1768`）と `match` の後（`1800`）で、`$match` の格納場所の全フィールドを解放します。
- ゼロに頼って読む箇所は、解放の出力のほかに次があります。利用者定義の解放の live フラグ（`4112`）、共有値の null 判定（`src/llvm_shared.rs:154`）、COM の解放（`src/llvm_com.rs:986`）、クロージャの環境の null 判定（`src/runtime/closure.ll:25`）、フレームの判定 `frame_test`（`src/llvm_frame.rs:1447-1475`）、レコードのその場更新が古いフィールドを解放する経路（`2443-2460`）、代入の前の `drop_slot`（`3007`）、`try` の結果のゼロ（`src/llvm_exception.rs:453`）。
- ローカルは関数ごとの連番の ID を持ちます（`src/check/checker_expr.rs:263-271`）。コード生成は `locals: BTreeMap<usize, String>`（`src/llvm.rs:9344`）で ID から格納場所の名前を引きます。スコープは ID ではなく `(格納場所の名前, 型)` を持ちます（`src/llvm.rs:9384`）。別名（`bind_alias`、`src/llvm/emitter_expr.rs:1245`）は格納場所を共有します。

計測（条件は [PX07](../PX07-owned-handoff-and-drop-measurement.md) の「現状と計測」）:

| 指標 | `regex` `tsuzuri` | `regex` `tsuzuri_fp` |
| --- | ---: | ---: |
| 出力 IR の行数 | 69,152 | 116,362 |
| 出力 IR の `call void @tz.free(` | 772 | 5,352 |
| 出力 IR の `zeroinitializer, ptr` | 1,020 | 4,747 |
| 実行ファイルの解放の呼び出し箇所（既定のビルド） | 481 | 861 |
| `-O3` のビルド時間（`PW04-after`） | 1,132.3 ms | 2,541.5 ms |
| `free(NULL)`（1 サンプル、既定のビルド） | 0 | 1,867,766 |

`dfa_fwd_loop`（`benchmarks/algorithm/regex/tsuzuri_fp/RegexEngine.tz:1541`、ソース 24 行）は、出力 IR が 638 行で、`@tz.free` の呼び出しが 96 個あります。自己末尾再帰の戻り辺ごとに 16 個で、内訳は、分解パターンの一時値（`LazyDfa` の 7 フィールドと `Vec` 1 個）と、ムーブ済みの引数 `fwd`・`vis` です。どれも戻り辺ではムーブ済みです。

## 変えてはいけない意味

1. 生存している値は、今と同じ時点・同じ順序で、ちょうど 1 回解放する。ムーブ済みの値は解放しない。
2. 利用者定義の解放（B07）の呼び出し回数と順序を変えない。live フラグを持つ型のローカルは、Phase 1 では動的ローカルにする。
3. トラップ、`try` の例外経路、早期の `return`、`break`・`continue` での解放を変えない。`try` の対象の中でムーブされるローカルは動的ローカルにする。
4. `TSUZURI_DROP_PLAN=off` の出力は、このチケットの前の出力とバイト一致する。
5. Native と WebAssembly（`wasm32`・`wasm64`）、`-O0` と `-O3`、fast バックエンド、分割コード生成で同じ意味にする。IR は決定的に保つ。

## 仕様

### 解放計画（`DropPlan`）

- 関数ごとに、コード生成の直前（`LastUses::analyze` を呼ぶ `src/llvm/emitter_expr.rs:195-196` と同じ場所）で求めます。入力は、書き換えが済んだ最終の本体です。
- ローカルごとの状態は 3 つです。`Live`（必ず生存）、`Moved`（必ずムーブ済み）、`Maybe`（経路による）。
- 状態の進め方:
  - 束縛と代入で `Live` にする。
  - コード生成がムーブとして出力する読み出しで `Moved` にする。ムーブかどうかは、コード生成と同じ述語（`clones_on_take`、`expr_moves_local`、`LastUses::moves_read`）で決める。
  - `if`・`match` の合流では、全経路が同じ状態ならその状態、違えば `Maybe` にする。発散する腕（`return`・トラップ・`break`）は合流に入れない。
  - ループは本体を 1 回だけたどり、次の周の始めの状態が最初の周と変わるローカルを動的にする（本体の中でムーブされ、代入し直されないループの外のローカルなど）。
  - `try` の対象の中でムーブか代入をされる、`try` の外のローカルは、ハンドラーの入口で `Maybe` にする。対象の中で束縛したローカルは、例外を送出する途中のジャンプを計画が扱わないので、ムーブの後に例外の送出を書いた時点でコード生成が動的にする。
- 出口（スコープの終わり、`return`、自己末尾再帰の戻り辺、保証された末尾呼び出しの前、`break`・`continue`、腕の終わり）ごとに、その出口で解放の対象になる各ローカルの状態を記録します。
- **静的ローカル**は、すべての出口の状態が `Live` か `Moved` で、次のどれにも当たらないローカルです。
  - 型が利用者定義の解放の live フラグを、格納場所の中に持つ（D9）。
  - 格納場所が別名・ビュー・フレームの格納場所である。
  - 共用体のペイロードか要素が、ムーブで取り出される。
  - ループの次の周の始めの状態が、最初の周と変わる。
- 共有値、COM の値、クロージャ、弱参照を持つ型と、`{ s with ... }` の基底は、静的ローカルになれます（D7・D8）。
- 表のキーは、出口は `(出口の種類, SpanKey)`、ローカルは ID にします。`SpanKey` は `src/last_use.rs` の型を使います。スコープの終わりだけは、ローカルごとに 1 つしかないので、ローカルの ID をキーにします。`match` の束縛が対象から値を取り出すムーブは、束縛の ID をキーにします（D10）。

### コード生成の変更（Phase 1）

- 静的ローカルの読み出しがムーブのとき、ゼロ書き込みを出力 IR に残さない。本体を書く間は今と同じく書き、書き終えた後に、静的のまま残ったローカルの分だけを取り除く（D6）。
- 出口で、静的ローカルの状態が `Moved` なら、その格納場所の解放を出力しない。`Live` なら今と同じ解放を出力する。どちらも、計画が挙げるムーブをコード生成が実際に書いたことを確かめてから行い、食い違えばそのローカルを動的にする（D6）。
- 動的ローカルと、計画に載っていない格納場所（一時値、`ce_inline` が足したローカルで計画の対象にできないもの）は、今の出力のままにする。
- `moved_slots` は動的ローカルのために残す。
- 分解パターンの一時値（`$match` の格納場所）は、所有フィールドがすべて束縛へムーブされるとき、静的に `Moved` として扱う。腕の終わりと `match` の後の解放（`src/llvm_control.rs:1767-1768`・`1800`・`1804-1808`）とゼロ書き込みを出力しない。
- スコープは `(格納場所の名前, 型)` を持つので、格納場所の名前からローカルの ID を引く表を、`bind_slot`・`bind_storage` で埋める。

### コード生成の変更（Phase 2）

- レコードとタプルのフィールド単位のムーブを、フィールドの経路つきの状態で扱う。経路の表し方は、所有権検査の `Place { root, fields }`（`src/ownership.rs:61-77`）にそろえる。共用体のペイロードとコレクションの要素は対象にしない。
- 出口で、フィールドごとに `Moved` なら、そのフィールドの解放を出力しない。

### 環境変数 `TSUZURI_DROP_PLAN`

- 値は `static`（既定）・`off`・`audit` です。ほかの値は `TSUZURI_RANGE_FLAGS` と同じ形のエラーにします（`src/llvm_ranges.rs:52`）。
- `off` は計画を使いません。`audit` は今の出力（ゼロ書き込みと無条件の解放）を保ち、計画が `Moved` とした出口で、格納場所のヒープのポインタが null でなければ `llvm.trap`（`TrapKind::Assert`）を呼びます。所有するポインタは、解放と同じ型の規則（`drop_value`）で探します。
- ビルドキャッシュのキーに含めます（`TSUZURI_RANGE_FLAGS` と同じ扱い。`src/cache.rs:55`・`1005`）。

### 後続へ提供するインターフェース

- `DropPlan::moved_at(exit, local) -> bool` と `DropPlan::is_static(local) -> bool`。
- `DropPlan::dead_after(read) -> bool`: ムーブの読み出しの後、同じ値が解放を含めてどこからも読まれないとき真。[PR63](../PR63-owned-aggregate-slot-forwarding-within-functions.md) が、格納場所を引き継げるかの判定に使う。

## 設計

- **所有権検査の結果を使わない理由（D1）**: 検査は単相化とクロージャの持ち上げの後の本体を見ますが（`src/check.rs:9695`）、その後に `gpu_devices::lower_kernels`（`src/check.rs:9759`）と `ce_inline::inline_std_sync_ces`（`src/llvm.rs:2827`・`5383`）が本体を書き換え、後者は新しいローカルの ID を作ります（`src/llvm_ce_inline.rs:240-252`）。release のビルドは `ownership_free` の本体の検査を省きます（`src/ownership.rs:1063-1066`）。検査の `moved_always` はローカル全体だけを持ち、出口ごとの記録もありません。
- **安全側に倒す構造**: 計画は「省いてよい」ものだけを列挙します。表に載らないもの、判定できない構文、対象外の型は、今の出力になります。経路の誤りは危険です。生存している値をムーブ済みとすれば解放を落とし、ムーブ済みの値を生存とすれば、ゼロ書き込みが消えているので 2 回解放します。監査モードが両方を実行時に検出します（D12）。
- **前処理の費用**: `LastUses` と同じく本体を 1 回たどります。ループの固定点計算は行いません（ループの入口で `Maybe` にするだけ）。
- **`return` の経路**: `emit_return` の `drop_framed` は一時値だけを扱うので、Phase 1 では変えません。

## 実装手順

1. before を取る: `node benchmarks/run-handoff.mjs target/release/tsuzuri --suite algorithm --metrics target/perf/PR62-before`、`node benchmarks/run-algorithm.mjs target/release/tsuzuri --languages tsuzuri,tsuzuri_fp --metrics target/perf/PR62-before`。
2. `src/llvm_drop_plan.rs` を作り、`DropPlan::analyze` と単体テストを書く（`if`・`match` の合流、発散する腕、ループ、`try`、影になる束縛、自己末尾再帰）。確認: `cargo nextest run --locked -p tsuzuri drop_plan`（`running N tests` の N が 0 でないことを見る）。
3. `TSUZURI_DROP_PLAN` を読み、キャッシュキーに入れる。`--help` の「Code generation」に 1 項目足す。確認: `node scripts/check-cli-docs.mjs`。
4. 監査モードを先に実装する（出力は今のまま、トラップだけ足す）。確認: S1 のスイートを `TSUZURI_DROP_PLAN=audit` で通す。
5. `static` を実装する（Phase 1）。確認: `TSUZURI_DROP_PLAN=off` の `--emit llvm` の出力が、変更前のコンパイラの出力とバイト一致する（`benchmarks/algorithm` の 6 プロジェクトと `examples/` で比べる）。S2 のテストが通る。
6. Phase 1 の after を取り、S3 を判定する。
7. Phase 2（フィールド単位）を実装し、手順 4〜6 を繰り返す。
8. 文書を更新する。

## テスト計画

- `tests/drop_plan.rs`（新規。`tests/param_facts.rs:4-13` の `emit` と同じ形で IR を取り出す）:
  - 所有ローカルをムーブして関数を抜けるとき、その格納場所への `zeroinitializer` の書き込みと `@tz.free` の呼び出しが IR にないこと。
  - `if` の片方の腕だけでムーブするローカルは、今の出力（ゼロ書き込みと解放）のままであること。
  - `Vec` を 2 個持つレコードを受け取って返す自己末尾再帰で、戻り辺に `@tz.free` がないこと。
  - `let (a, b) = f x` で、`$match` の格納場所の解放が IR にないこと。
  - `TSUZURI_DROP_PLAN=off` と `audit` の IR が、ゼロ書き込みと解放を持つこと。
- 実行のテスト: 解放を数える `Drop` つきの型を、ムーブ・分岐・ループ・早期の `return`・`try` で使うプログラムを、Native の `-O0`・`-O3` と `wasm32` で実行し、`static`・`off`・`audit` の出力が一致すること。
- 既存のテスト: `tests/direct_locals.rs`（`pb45_…`）、`tests/tail_recursion.rs`（`drops_owned_locals_before_guaranteed_tail_calls`・`keeps_owned_temporaries_in_entry_and_drops_on_back_edges`）、`tests/storage.rs:281`、`tests/objc_weak.rs:536` は、今の IR の形を固定しています。静的ローカルになる箇所は期待値を更新し、動的のまま残る箇所は変えません。
- 確保の釣り合い: `node tests/primitives.mjs`・`node tests/json.mjs`・`node tests/progfuzz.mjs`（`live == 0`）、`TSUZURI_ASAN=1 node tests/user_drop.mjs`。
- 分割コード生成: `node tests/codegen_units.mjs target/release/tsuzuri`。

## ドキュメント

- [docs/architecture/04-ownership-and-lowering.md](../../docs/architecture/04-ownership-and-lowering.md) の「所有権」「メモリ領域（スタックとヒープ）」「利用者定義の解放（B07）」と、[docs/architecture/05-llvm-wasm-and-abi.md](../../docs/architecture/05-llvm-wasm-and-abi.md) の「LLVM」に、解放計画、静的ローカルと動的ローカル、ゼロ書き込みを省く条件を書く。
- [docs/language/01-overview-and-declarations.md](../../docs/language/01-overview-and-declarations.md) の `TSUZURI_RANGE_FLAGS` の説明（113 行付近）の隣に、`TSUZURI_DROP_PLAN` を足す。
- `Tsuzuri-Reference` の `docs/compiler/options.md` の環境変数の表に `TSUZURI_DROP_PLAN` を足す。
- Wave の締めくくりで `docs/language.md`・`docs/architecture.md` を再合成する。

## 受け入れ条件

- [x] `regex` `tsuzuri_fp` の `--emit llvm` の出力で、`call void @tz.free(` が 5,352 個の半分以下、`zeroinitializer, ptr` が 4,747 個の半分以下になる。命令型 `tsuzuri` でも減る。
- [x] [PR61](../PR61-inline-null-check-in-free-wrapper.md) の null 判定を外したランタイムでも、既定のビルドの `regex` `tsuzuri_fp` の `free(NULL)` が 1 サンプルあたり 1,000 回未満になる。
- [x] `TSUZURI_DROP_PLAN=off` の出力 IR が変更前とバイト一致し、`audit` で S1 のスイートがトラップなしで通る。
- [x] 解放の回数を数えるテスト、`live == 0` のスイート、サニタイザのスイートが通る。
- [ ] `benchmarks/algorithm` の `tsuzuri`・`tsuzuri_fp` と `benchmarks/run-apps.mjs` が遅くならず、`-O3` のビルド時間と `__text` の before／after を記録してある。
- [x] `DropPlan::dead_after` を [PR63](../PR63-owned-aggregate-slot-forwarding-within-functions.md) が呼べる。

## 落とし穴

- コード生成がムーブにするかクローンにするかは、`moving_bindings`・`single_use`・`borrowed_locals` の状態にも依存します（`src/llvm/emitter_expr.rs:2412-2424`）。計画は同じ入力で同じ述語を呼びます。述語を写して書くと食い違います。
- ゼロ書き込みを省いた格納場所は、ムーブの後も古いポインタを持ちます。その格納場所を後から読む経路（代入の前の `drop_slot`、その場更新、フレームの判定）が 1 つでもあるローカルは、静的にしてはいけません。
- 自己末尾再帰の戻り辺では、引数の評価の後に `drop_all` が走り、その後に仮引数へ新しい値が入ります（`src/llvm/emitter_expr.rs:2033-2069`）。仮引数の状態は、戻り辺の時点では `Moved`、ループの先頭では `Live` です。
- `ce_inline` が足したローカルは ID が新しいので、最終の本体から計画を作れば載ります。検査の時点の表を引き継ぐ設計にすると漏れます。
- デバッグ情報（`-g`）で、ムーブ済みの変数がデバッガに古い値を見せます。LLDB の表示のテスト（`tests/debugger.mjs`）で、ムーブ済みの変数の表示を確かめ、問題があれば `-g` のときだけゼロ書き込みを残します。

## 対象外

- 共用体のペイロードとコレクションの要素のムーブ。
- 利用者定義の解放を持つ型の live フラグの除去。
- 所有値の複写をなくすこと（[PR63](../PR63-owned-aggregate-slot-forwarding-within-functions.md)・[PR64](../PR64-in-place-owned-parameter-result-abi.md)）。
- 型付き AST と LLVM IR の間に、汎用の中間表現を足すこと。

## 決定事項

- **D1**（委任で決定）: 解放計画は、所有権検査の結果を引き継がずに、コード生成の直前に最終の本体から求める。合流の規則は `Checker::merge` にそろえる。
- **D2**（委任で決定）: 判定できないものは動的ローカルにして今の出力に落とす。Phase 1 はローカル全体と分解パターンの一時値、Phase 2 はフィールド単位にする。
- **D3**（委任で決定）: ループは固定点計算を行わない。本体を 1 回たどった後に、次の周の始めの状態を最初の周と比べ、変わるローカルを動的にする。
- **D4**（委任で決定）: 切り替えと監査のために環境変数 `TSUZURI_DROP_PLAN`（`static`・`off`・`audit`）を足し、ビルドキャッシュのキーに入れる。`TSUZURI_RANGE_FLAGS` の前例にそろえる。
- **D5**（委任で決定）: 型付き AST と LLVM IR の間の汎用の中間表現は作らない。前処理の表をコード生成が引く、`LastUses` と同じ構造にする。性能改善計画の B-05（独自 MIR と libLLVM の同梱。見送り）とは別の話で、LLVM はそのまま使う。
- **D6**（委任で決定）: コード生成は計画を信用せず、自分が書いたコードと照合する。計画は、出口ごとに「どのムーブが値を取り出したか」を持ち、コード生成は、そのすべてをムーブとして書いたときだけ解放を省く。特別な下降（関数値の捕捉を借用で渡す経路など）が計画と違う動きをしたとき、そのローカルは動的になる。すでに省いたゼロ書き込みを後から足すことはできないので、ゼロ書き込みはいつも書き、その行を最後に取り除く。
- **D7**（委任で決定）: 起票時に外していた共有値、COM の値、クロージャ、弱参照を持つ型を、静的ローカルに含める。解放の出力が null を判定して読むのは、解放を出力する出口だけで、静的ローカルのムーブ済みの出口は何も出力しないからである。[PR65](../PR65-consuming-call-at-last-use-of-closure-values.md) が関数値の消費の呼び出しをムーブにすると、そのまま解放が消える。
- **D8**（委任で決定）: 起票時に外していた `{ s with ... }` の基底を、静的ローカルに含める。更新が置き換える古いフィールドの解放を出口の 1 つ（`Overwrite`）として扱い、新しい値が取り出したフィールドの解放を省く。FP 版の主な形なので、外すと効果の多くを失う。
- **D9**（委任で決定）: live フラグで外すのは、フラグが格納場所の中にある型だけにする（レコード・タプル・固定長配列・再帰しない共用体の中を見る）。`Vec<T>` の `T` がフラグを持つときは、`Vec` の格納場所にフラグがないので静的にできる。解放の順序と回数を数えるテストは、この形で静的な経路を通る。
- **D10**（委任で決定）: `match` の束縛のムーブは、位置ではなく束縛の ID で引く。匿名共用体の型変換が作る束縛は、腕の中の読み出しと同じ位置を持ち、位置で引くと、対象のペイロードへのゼロ書き込みを束縛のものとして消してしまう（`tests/anonymous_unions.rs` が wasm32 で検出した）。
- **D11**（委任で決定）: `-g` ではゼロ書き込みを残す。デバッガは、ムーブ済みの変数を今と同じく空の値として表示する。無効な値の診断の kind は、環境変数の設定に共通の `environment_setting_invalid` を使う。
- **D12**（委任で決定。レビューの後）: 監査モードで、残す解放も検査する。静的ローカルごとに、実行したムーブのビット集合を `i64` の変数に持ち、束縛・代入・レコード更新で 0 に戻す。計画が挙げたものと別のムーブを実行した後に、`static` が解放を残す出口へ来たら止める。D6 の照合は、どの読み出しをムーブとして書いたかだけを見るので、経路の誤りを見つけられない。

## 完了の記録（2026-12-19）

- **実装内容**:
  - `src/llvm_drop_plan.rs` に `DropPlan::analyze` を足した。最終の本体を評価の順に 1 回たどり、静的ローカル、ムーブの位置、出口ごとの状態を求める。Phase 1（ローカル全体と分解パターンの一時値）と Phase 2（レコードとタプルのフィールド単位）の両方を入れた。
  - コード生成（`src/llvm/emitter_expr.rs`、`src/llvm_control.rs` など）は、計画が挙げるムーブを実際に書いたことを確かめた出口でだけ解放を省き、本体を書き終えた後に、静的ローカルのゼロ書き込みを取り除く（D6）。食い違えば、そのローカルは変更前の出力に戻る。
  - `TSUZURI_DROP_PLAN`（`static`・`off`・`audit`）を足し、ビルドキャッシュのキー、`--help`、`README.md`、`docs/language/`、`docs/architecture/` に反映した。
  - 後続のチケットのために、`is_static`・`moved_at`・`dead_after` を用意した。使い方と、新しい形のムーブを計画に教える方法（[PR65](../PR65-consuming-call-at-last-use-of-closure-values.md) 用）は、モジュールの先頭のコメントに書いてある。
- **起票時の仕様との違い**: 共有値・COM の値・クロージャ・弱参照（D7）と `{ s with ... }` の基底（D8）も静的ローカルにした。ゼロ書き込みは、書かないのではなく、書いてから取り除く（D6）。`match` の束縛のムーブは、束縛の ID で引く（D10）。`-g` ではゼロ書き込みを残す（D11）。
- **計測条件**: 2026-12-19、Apple M1 Max、macOS 27.2.1、Apple clang 21.0.0（`TSUZURI_CLANG` は未設定、`distribution: none`）、`-O3 --cpu generic --no-kg`、9 標本の中央値。
  - 変更前: `origin/main` の `f74e03dd0` の release ビルド（SHA-256 `4a1b5073c1e0a8ad8baf70af50cf90785e47c99c115ed2e239e9abafe0038646`）。値は [PX07](../PX07-owned-handoff-and-drop-measurement.md) の完了の記録の「Wave 6 の before」を使った。
  - 変更後: `f74e03dd0` にこのチケットだけを加えた release ビルド（SHA-256 `67ef234f7c65d37a3efb5efd8765db8ab060b13fddaa2caa4332a6c7d90be77d`、`target/perf/PR62-compiler/tsuzuri`）。[PR61](../PR61-inline-null-check-in-free-wrapper.md) の null 判定は入っていない。負荷（`uptime`）は `17.71 33.56 45.74` → `61.91 41.02 45.21`。生データは `target/perf/PR62-after`（コミットの前に測ったので `dirty: true`）。
  - 変更後のソースツリー識別: `src` `78b4b885cc0f7653af8d7862dbebbe1f4bdcb79d` / `crates` `4288fcf4a56938be68192d16e2dc3148937e3162` / `std` `258cc3772ac4c4ce43232e83d5c64131c7b24c50` / `guide` `99f96874e6acde8d434b0a7ad795a3dddecb646e` / `Cargo.toml` `34233528ee5ec5a076e76ff4961444fa13f694ed` / `Cargo.lock` `cc9a51e3395a56916ccf890a39198987f21bf659`
- **出力 IR**（`--emit llvm -O3`。変更前 → 変更後）:

| スイート・実装 | 行数 | `call void @tz.free(` | `zeroinitializer, ptr` |
| --- | ---: | ---: | ---: |
| `deflate` `tsuzuri` | 58,870 → 58,474 | 326 → 292 | 492 → 265 |
| `deflate` `tsuzuri_fp` | 71,060 → 68,380 | 949 → 527 | 1,439 → 379 |
| `regex` `tsuzuri` | 69,193 → 67,408 | 772 → 587 | 1,005 → 231 |
| `regex` `tsuzuri_fp` | 116,840 → 92,681 | 5,392 → 1,048 | 4,643 → 684 |
| `dijkstra` `tsuzuri` | 56,661 → 55,762 | 399 → 339 | 659 → 253 |
| `dijkstra` `tsuzuri_fp` | 67,891 → 63,439 | 1,084 → 420 | 1,315 → 283 |

  - `dfa_fwd_loop` は、638 行・解放 96 個・ゼロ書き込み 60 個から、248 行・0 個・0 個になった。
- **`benchmarks/run-handoff.mjs` の結果**（1 サンプルあたり）:

| スイート・実装 | ビルド | 命令数（変更前） | 命令数（変更後） | 差 | `free(NULL)`（変更前 → 変更後） |
| --- | --- | ---: | ---: | ---: | ---: |
| `deflate` `tsuzuri` | 既定 | 113.53 M | 113.50 M | −0.03% | 0 → 0 |
| `deflate` `tsuzuri` | `--lto full` | 116.75 M | 116.74 M | −0.01% | 0 → 0 |
| `deflate` `tsuzuri_fp` | 既定 | 164.32 M | 152.85 M | **−7.0%** | 362,687 → 9 |
| `deflate` `tsuzuri_fp` | `--lto full` | 153.24 M | 153.21 M | −0.02% | 9 → 9 |
| `regex` `tsuzuri` | 既定 | 31.51 M | 31.49 M | −0.06% | 0 → 0 |
| `regex` `tsuzuri` | `--lto full` | 31.65 M | 31.64 M | −0.03% | 0 → 0 |
| `regex` `tsuzuri_fp` | 既定 | 95.86 M | 64.04 M | **−33.2%** | 1,868,137 → 13 |
| `regex` `tsuzuri_fp` | `--lto full` | 60.64 M | 60.60 M | −0.07% | 13 → 13 |
| `dijkstra` `tsuzuri` | 既定 | 79.61 M | 79.60 M | −0.01% | 0 → 0 |
| `dijkstra` `tsuzuri` | `--lto full` | 74.92 M | 74.88 M | −0.05% | 0 → 0 |
| `dijkstra` `tsuzuri_fp` | 既定 | 128.46 M | 128.25 M | −0.2% | 3 → 0 |
| `dijkstra` `tsuzuri_fp` | `--lto full` | 127.28 M | 127.26 M | −0.02% | 0 → 0 |

  - `handoff` の呼び出し 1 回あたりの命令数は、`fp` が 305.2 → 303.0（既定）・304.0 → 299.3（`--lto full`）、`imp` が 37.8 → 37.9・38.1 → 37.4 である。複写はこのチケットの対象外なので、ほとんど変わらない。
  - `benchmarks/run-apps.mjs` の 11 件は、プロセス全体の命令数の差が −1.05%〜+0.41% で、同じ実行ファイルどうしの差（−0.69%〜+0.59%）と同じ大きさである。39 個の関数のうち 34 個の機械語は変更前と同じで、残る 5 個は短くなった。
- **ビルドの費用（S3）**: S3 には当たらない。コンパイラのプロセスの命令数（`-O0` では fast バックエンドの機械語の生成を含む）、CPU 時間（`clang` とリンカを含む）、`__text` を、変更前後のビルドを交互に 11 回ずつ実行して測った（キャッシュなし、負荷 31〜46。表の値は中央値の差）。

| プロジェクト | `-O0` の命令数 | `-O0` の CPU 時間 | `-O0` の `__text` | `-O3` の命令数 | `-O3` の CPU 時間 | `-O3` の `__text` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `deflate` `tsuzuri` | −0.35% | 0.0% | 157,072 → 151,184 | +0.02% | −0.4% | 71,892 → 71,828 |
| `deflate` `tsuzuri_fp` | −3.3% | −1.3% | 309,092 → 251,492 | −0.9% | +0.3% | 84,820 → 85,076 |
| `regex` `tsuzuri` | −1.0% | −1.4% | 231,332 → 214,564 | −0.3% | −0.9% | 99,476 → 96,788 |
| `regex` `tsuzuri_fp` | −14.3% | −9.0% | 760,932 → 479,588 | −8.2% | −4.2% | 167,188 → 160,148 |
| `dijkstra` `tsuzuri` | −0.9% | 0.0% | 152,912 → 144,400 | −0.5% | 0.0% | 67,284 → 67,156 |
| `dijkstra` `tsuzuri_fp` | −4.5% | −1.4% | 261,648 → 209,040 | −2.5% | −0.7% | 83,092 → 82,708 |

  - `-O3` のビルドの経過時間の中央値は、`regex` の `tsuzuri_fp` が 2,470 → 2,339 ms（−5.3%）だった。
  - `benchmarks/run-build.mjs` と同じ 100 モジュールの合成プロジェクトと `examples/` の 4 件の `-O0` の命令数は、−0.04%〜+0.19% の差である。
  - 経過時間の差は、負荷のためにこの判定には使えない。同じコンパイラを 2 つの場所に置いて比べても、`-O0` の中央値の差が −0.5%〜+5.2% になった。
  - ビルドの費用、`run-apps.mjs`、次の PR61 と合わせた値は、`src/llvm_drop_plan.rs` のコメントだけが違う直前のビルド（SHA-256 `d3e63dca932116bc1be6d0c4de7e5eee90806685eb77f319b0306c1a9a1496af`）で測った。`benchmarks/algorithm` の 6 件の出力 IR は、2 つのビルドでバイト単位で一致する。
- **PR61 の null 判定と合わせた値**（[PR61](../PR61-inline-null-check-in-free-wrapper.md) の D3 の判断材料）: このチケットのコンパイラが書く `@tz.free` に、`clang` という名前のラッパーで PR61 と同じ null 判定を足して測った。1 サンプルあたりの命令数は、既定のビルドの `regex` `tsuzuri_fp` が 62.16 M、`deflate` `tsuzuri_fp` が 152.63 M、`dijkstra` `tsuzuri_fp` が 128.25 M、`--lto full` の `regex` `tsuzuri_fp` が 60.85 M である。null の解放がなくなった後も、既定のビルドの `regex` `tsuzuri_fp` は判定があるほうが 3% 少ない（5 標本の中央値。同じラッパーを変更前のコンパイラに使うと、PR61 のコンパイラの値と `__text` が再現する）。
- **`off` の一致**: `TSUZURI_DROP_PLAN=off` の `--emit llvm` の出力は、変更前のコンパイラの出力とバイト単位で一致した。`benchmarks/algorithm` の 6 件、`examples/`、`tests/fixtures/` の 206 プロジェクトを、`-O3`・`-O0 -g`・`--target wasm32` の 317 ビルドで比べた（どちらのコンパイラでもビルドできない 15 件を除く）。
- **テスト結果**:
  - `static`（既定）: `cargo nextest run --locked` の `suite_*` の 9 バイナリ 3,713 件、`fast_backend`・`fast_backend_ops` の 21 件、`--lib` の 932 件が通る。`node tests/features.mjs` の全 112 スイート、`user_drop`・`computations`・`control`・`primitives`・`json`・`debugger`・`codegen_units`・`fast_backend`・`objc_*` の 8 件、`benchmarks/run-apps.mjs --quick`（残る確保が 0）が通る。`TSUZURI_ASAN=1` の `user_drop`・`computations`・`control` と、`features` の所有権に関係する 39 スイート（`ASAN_OPTIONS=detect_stack_use_after_return=1`）も通る。
  - `audit`: `suite_*`・`fast_backend`・`fast_backend_ops` と、ワークスペースの `--lib --bins` の 4,785 件のうち 4,777 件が通る。失敗する 8 件は、監査が足したトラップと残したゼロ書き込みを IR の中で数えるテスト（`closure_representation::closure_values_are_a_descriptor_and_an_environment`、`storage::string_identity_keeps_literal_and_length_only_optimizations`、`effects_trap::ir_trap_sites_are_covered_by_the_rule_1_of_6`〜`6_of_6`）で、実行中のトラップはない。`tsuzuri test --doc std` の `-O0`・`-O3`（各 1,888 件）と、`node tests/features.mjs` の全 112 スイート、`user_drop`・`computations`・`control`・`primitives`・`json`・`debugger`・`objc_*` の 8 件もトラップなしで通る。
  - ランダムなプログラム: `tests/progfuzz.mjs`（`owned` 100 本・`values` 60 本）と `tests/last_use_fuzz.mjs`（60 本）が、`static` と `audit` で通る。所有値の分岐・ループ・早期の脱出・`try`・レコード更新を組み合わせた 717 個の関数を、3 つのモードの `-O0`・`-O3` で実行し、解放の順序と確保の釣り合いに差はなかった（この生成器はリポジトリに入れていない）。
  - 期待値を変えた既存のテストは 2 件である。`tests/storage.rs` の `moved` は、ムーブ済みの引数のゼロ書き込みがないことと、解放が 1 回であることを確かめる。`tests/objc_weak.rs` の `move_big` は、両方の経路が同じ解放に着く形に変え、動的ローカルのゼロ書き込みを今までどおり確かめる。
- **レビューの指摘と対応**（2026-12-19。独立したレビューが、全経路の検査と乱数のプログラムで見つけた）:
  - **二重解放（`static` だけ）**: `while` の条件式の中の `break`・`continue` を、`Planner::repeat` が、外側のループではなくその `while` を抜けるものとして扱っていた。外側のループを抜けた時点でムーブ済みのローカルを、計画が生存としたため、ゼロ書き込みの消えた格納場所を 2 回解放した。条件式をたどった後にループの文脈を積むように直した。
  - **条件式の中のジャンプの後の読み出し**: `src/last_use.rs` の `loop_round` に同じ誤りがあった（変更前の `main` にもある）。外側のループの後で読む配列を、条件式の中の読み出しがムーブしていた（`off` でも誤る）。同じく直した。
  - **メモリ**: `Planner::leave` が、`break`・`continue` のたびに、スコープにあるすべてのムーブ済みローカルの状態を複写していた。ジャンプが離れるスコープのローカルだけを記録するように直した。ムーブ済みのローカル 2,000 個と `break` 2,000 個の関数を `-O0` で `--emit llvm` するときの最大常駐量は、変更前のコンパイラが 2.98 GB、修正前が 4.81 GB、修正後が 2.98 GB である。`return` と `match` の腕では、どちらも変更前を下回る（2.58 GB → 1.94 GB、2.57 GB → 1.93 GB）。
  - **安全性の説明**: 「計画が誤っていても解放を落としたり二重に解放したりしない」という説明は、経路の誤りには当てはまらない。モジュールのコメントと `docs/architecture/` を、照合する内容に合わせて書き直し、監査モードに残す解放の検査を足した（D12）。計画の経路の扱いを 6 通りに壊したコンパイラで `tests/fixtures/drop_plan` を実行すると、監査モードは 6 通りすべてで止まる。
  - **CI**: `targets.yml` の linux-arm64 で、所有権のプログラムの差分ファズ（`tests/progfuzz.mjs` の `owned`、20 本）を `TSUZURI_DROP_PLAN=audit` で実行する。
  - **回帰テスト**: `tests/fixtures/drop_plan` に条件式の中のジャンプと、腕ごとに状態が違う `match` を、`tests/drop_plan.rs` に監査が足す検査の形を、`tests/last_use.rs` に条件式の中の `break` を、`src/llvm_drop_plan.rs` に、条件式の中のジャンプと、ジャンプが記録するローカルの単体テストを足した。
  - **修正後の検証**: `--lib` と `suite_codegen`・`suite_ownership` の 1,677 件が `static` で通る。`audit` では、`suite_codegen`・`suite_ownership`・`suite_stdlib`・`suite_types`・`suite_concurrency` の 1,866 件のうち、監査が足す命令を IR の中で数える 9 件だけが失敗し、実行中のトラップはない。`TSUZURI_DROP_PLAN=off` と `static` の出力 IR は、条件式の中にジャンプを持つ `tests/fixtures/drop_plan` を除く 150 ビルド（`benchmarks/algorithm` の 6 件、`examples/`、`tests/fixtures/` の半分）で、修正前とバイト単位で一致する。レビューの全経路の検査（`off` と `static` の IR を関数ごとに並べ、省いたゼロ書き込みと解放が正しいかをすべての経路で調べる道具）は、`tests/fixtures/`・`examples/`・`benchmarks/` の 277 プロジェクトの 84,401 関数で指摘が 0 件である（並べられない 7 関数を除く）。
- **監査モードの誤検出**（2026-12-19。PR64 の乱数プログラム（`pr62-drop-plan-fuzz.mjs` の seed 2020）が見つけた）: `try` の中のループで、呼び出しがローカルをムーブした後の引数が例外を送出しうる形（`v = keep v (@checked n + 1)`）を、`audit` だけが `Assert` で止めた。この形の出力は、`static`・`off`・変更前の `main` で、値、解放の順序、確保の釣り合いまで一致する。止まったのは `static` の誤りではなく、`audit` の誤検出である。
  - **原因**: 例外を送出する経路は、ムーブを書いた後のローカルを `make_dynamic` で動的にする。動的になった後に書く代入は、`DropPlan::part` が静的なローカルしか返さないので、ムーブの記録（D12 のビット集合）を 0 に戻さなかった。ローカルが静的な間に書いた、ループの先頭の代入の検査が、次の周で前の周のムーブのビットを読んで止まった。計画の主張（そこでは生存）も実行時の状態も正しい。
  - **修正**: `drop_replaced` と `drop_replaced_field` は、書き込む場所のローカルを `call_specialization::field_root` で求め、静的かどうかによらず 0 に戻す。`static` と `off` の出力 IR は変わらない。
  - **回帰テスト**: `tests/fixtures/drop_plan` の `raised_in_a_loop`（例外がなく 2 周する場合と、1 周目で送出する場合。解放の順序を手で求めた）。修正前の `audit` は、前者で止まる。後者は前の周がないので止まらない。
- **残した項目**:
  - 受け入れ条件の「遅くならず」は、命令数でだけ確かめた。`benchmarks/run-algorithm.mjs` と `benchmarks/run-apps.mjs` の時間の比較は、負荷の低い状態で行う Wave の締めくくりの計測（9 標本）に残す。
  - `Tsuzuri-Reference` の `docs/compiler/options.md` への追記と、`docs/language.md`・`docs/architecture.md` の再合成は、Wave の締めくくりで行う。
