# PR62: ムーブ済みの値の解放とゼロ書き込みを、関数ごとの解放計画で静的に省く

| 項目 | 内容 |
| --- | --- |
| ID | PR62 |
| 分類 | 実行速度・ビルド速度・サイズ（汎用のコード生成の変更。Wave 6 の子チケット） |
| 優先度 | P0（ムーブと解放の出力方式を変える。出力 IR の解放呼び出しとゼロ書き込みが減り、実行時の `free(NULL)` が LLVM の最適化とビルド構成に左右されなくなる。[PR63](PR63-owned-aggregate-slot-forwarding-within-functions.md) と [PR64](PR64-in-place-owned-parameter-result-abi.md) が、この計画の「ムーブ済み」の情報を使う） |
| 規模 | L |
| 依存 | [PW04](_completed/PW04-wave4-idiomatic-functional-performance-parity.md), ([PX07](PX07-owned-handoff-and-drop-measurement.md)), ([PR61](PR61-inline-null-check-in-free-wrapper.md)) |
| 後続 | [PR63](PR63-owned-aggregate-slot-forwarding-within-functions.md), [PW06](PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) |
| 関連 | [PB45](_completed/PB45-elide-static-dead-drops-and-nonrecursive-loop-blocks-in-ir.md)（リテラルとスタックバッファの解放の省略。基本ブロックをまたぐデータフローは対象外だった）, [PR57](_completed/PR57-large-owned-value-internal-abi-and-sret-reuse.md)（基本ブロック内の `moved_slots`）, [PR56](_completed/PR56-match-ref-readonly-copy-payload-views.md), [B07](../_features/_completed/B07-user-drop.md)（利用者定義の解放と live フラグ）, [PM21](_completed/PM21-recursive-union-late-drop-fbip-cell-reuse.md) |
| 親 | [PW06](PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) |
| 状態 | todo |
| 起票 | 2026-12-17（`benchmarks/algorithm` の `Tsuzuri (FP)` の調査に基づく起票。HEAD `97017e1f`、コンパイラ SHA-256 `abe82e4a…`。行番号は HEAD `97017e1f` で確認した。独立レビューは未実施） |
| 承認 | 不要（解放の回数・順序・時点を変えない内部最適化。環境変数 `TSUZURI_DROP_PLAN` を足すので、判断を D1〜D5 に記録する） |
| 改善する劣位 | コード生成は、ムーブを「読み出し＋ゼロ書き込み」、スコープの出口を「全フィールドへの無条件の `@tz.free`」として出力する。「ムーブ済みなので解放しない」という判定は、基本ブロックの中だけで働く。`regex` の `tsuzuri_fp` の出力 IR には `@tz.free` の呼び出しが 5,352 個、ゼロ書き込みが 4,747 個あり、命令型（772 個・1,020 個）の 5〜7 倍である。既定のビルドでは LLVM がこれを消しきれず、1 サンプルあたり 1,867,766 回の `free(NULL)` が実行される。命令型でも `Main.main` に解放の呼び出し箇所が 394 個残る |
| 手本にする既存実装 | `src/last_use.rs`（関数ごとの前処理。`(SpanKey, ローカルの ID)` で引く表を作り、コード生成が引く）、`src/ownership/checker_body.rs:11807`（`Checker::merge`。分岐の合流で「全経路でムーブ済み」を積集合で求める）、`src/llvm_ranges.rs`（`TSUZURI_RANGE_FLAGS` の `off`・`proven`・`audit`） |
| 主な影響ファイル | `src/llvm_drop_plan.rs`, `src/llvm/emitter_expr.rs`, `src/llvm_control.rs`, `src/llvm.rs`, `src/last_use.rs`, `src/main.rs`, `src/cache.rs`, `tests/drop_plan.rs`, `tests/direct_locals.rs`, `tests/tail_recursion.rs`, `tests/user_drop.rs`, `docs/architecture/04-ownership-and-lowering.md`, `docs/architecture/05-llvm-wasm-and-abi.md`, `docs/language/01-overview-and-declarations.md` |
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
4. [PR63](PR63-owned-aggregate-slot-forwarding-within-functions.md) が使う「この読み出しの後、元のローカルは二度と読まれない」という情報を、表として提供する。

## 着手条件と停止条件

### 着手条件

- [PX07](PX07-owned-handoff-and-drop-measurement.md) が `done` であること。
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

計測（条件は [PX07](PX07-owned-handoff-and-drop-measurement.md) の「現状と計測」）:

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
  - ループは、本体の中でムーブされ、本体の中で再び束縛されないループの外のローカルを、ループの入口で `Maybe` にする。
  - `try` の対象の中でムーブされるローカルは `Maybe` にする。
- 出口（スコープの終わり、`return`、自己末尾再帰の戻り辺、保証された末尾呼び出しの前、`break`・`continue`、腕の終わり）ごとに、その出口で解放の対象になる各ローカルの状態を記録します。
- **静的ローカル**は、すべての出口の状態が `Live` か `Moved` で、次のどれにも当たらないローカルです。
  - 型が利用者定義の解放を持つ（live フラグを持つ）。
  - 格納場所が別名・ビュー・フレームの格納場所・非所有（PB45）である。
  - 型が共有値、COM の値、クロージャ、弱参照を直接持つ（解放の出力が null を判定して読む型）。
  - `{ s with ... }` のその場更新の基底になる。
  - フィールド単位でムーブされる（Phase 2 で扱う）。
- 表のキーは、出口は `(出口の種類, SpanKey)`、ローカルは ID にします。`SpanKey` は `src/last_use.rs:11-12` の型を使います。

### コード生成の変更（Phase 1）

- 静的ローカルの読み出しがムーブのとき、ゼロ書き込みを出力しない。
- 出口で、静的ローカルの状態が `Moved` なら、その格納場所の解放を出力しない。`Live` なら今と同じ解放を出力する。
- 動的ローカルと、計画に載っていない格納場所（一時値、`ce_inline` が足したローカルで計画の対象にできないもの）は、今の出力のままにする。
- `moved_slots` は動的ローカルのために残す。
- 分解パターンの一時値（`$match` の格納場所）は、所有フィールドがすべて束縛へムーブされるとき、静的に `Moved` として扱う。腕の終わりと `match` の後の解放（`src/llvm_control.rs:1767-1768`・`1800`・`1804-1808`）とゼロ書き込みを出力しない。
- スコープは `(格納場所の名前, 型)` を持つので、格納場所の名前からローカルの ID を引く表を、`bind_slot`・`bind_storage` で埋める。

### コード生成の変更（Phase 2）

- レコードとタプルのフィールド単位のムーブを、フィールドの経路つきの状態で扱う。経路の表し方は、所有権検査の `Place { root, fields }`（`src/ownership.rs:61-77`）にそろえる。共用体のペイロードとコレクションの要素は対象にしない。
- 出口で、フィールドごとに `Moved` なら、そのフィールドの解放を出力しない。

### 環境変数 `TSUZURI_DROP_PLAN`

- 値は `static`（既定）・`off`・`audit` です。ほかの値は `TSUZURI_RANGE_FLAGS` と同じ形のエラーにします（`src/llvm_ranges.rs:52`）。
- `off` は計画を使いません。`audit` は今の出力（ゼロ書き込みと無条件の解放）を保ち、計画が `Moved` とした出口で、格納場所のヒープのポインタが null でなければ `llvm.trap` を呼びます。
- ビルドキャッシュのキーに含めます（`TSUZURI_RANGE_FLAGS` と同じ扱い。`src/cache.rs:55`・`1005`）。

### 後続へ提供するインターフェース

- `DropPlan::moved_at(exit, local) -> bool` と `DropPlan::is_static(local) -> bool`。
- `DropPlan::dead_after(read) -> bool`: ムーブの読み出しの後、同じ値が解放を含めてどこからも読まれないとき真。[PR63](PR63-owned-aggregate-slot-forwarding-within-functions.md) が、格納場所を引き継げるかの判定に使う。

## 設計

- **所有権検査の結果を使わない理由（D1）**: 検査は単相化とクロージャの持ち上げの後の本体を見ますが（`src/check.rs:9695`）、その後に `gpu_devices::lower_kernels`（`src/check.rs:9759`）と `ce_inline::inline_std_sync_ces`（`src/llvm.rs:2827`・`5383`）が本体を書き換え、後者は新しいローカルの ID を作ります（`src/llvm_ce_inline.rs:240-252`）。release のビルドは `ownership_free` の本体の検査を省きます（`src/ownership.rs:1063-1066`）。検査の `moved_always` はローカル全体だけを持ち、出口ごとの記録もありません。
- **安全側に倒す構造**: 計画は「省いてよい」ものだけを列挙します。表に載らないもの、判定できない構文、対象外の型は、今の出力になります。計画の誤りは「省きすぎ」だけが危険なので、監査モードがそれを検出します。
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

- [docs/architecture/04-ownership-and-lowering.md](../docs/architecture/04-ownership-and-lowering.md) の「所有権」「メモリ領域（スタックとヒープ）」「利用者定義の解放（B07）」と、[docs/architecture/05-llvm-wasm-and-abi.md](../docs/architecture/05-llvm-wasm-and-abi.md) の「LLVM」に、解放計画、静的ローカルと動的ローカル、ゼロ書き込みを省く条件を書く。
- [docs/language/01-overview-and-declarations.md](../docs/language/01-overview-and-declarations.md) の `TSUZURI_RANGE_FLAGS` の説明（113 行付近）の隣に、`TSUZURI_DROP_PLAN` を足す。
- `Tsuzuri-Reference` の `docs/compiler/options.md` の環境変数の表に `TSUZURI_DROP_PLAN` を足す。
- Wave の締めくくりで `docs/language.md`・`docs/architecture.md` を再合成する。

## 受け入れ条件

- [ ] `regex` `tsuzuri_fp` の `--emit llvm` の出力で、`call void @tz.free(` が 5,352 個の半分以下、`zeroinitializer, ptr` が 4,747 個の半分以下になる。命令型 `tsuzuri` でも減る。
- [ ] [PR61](PR61-inline-null-check-in-free-wrapper.md) の null 判定を外したランタイムでも、既定のビルドの `regex` `tsuzuri_fp` の `free(NULL)` が 1 サンプルあたり 1,000 回未満になる。
- [ ] `TSUZURI_DROP_PLAN=off` の出力 IR が変更前とバイト一致し、`audit` で S1 のスイートがトラップなしで通る。
- [ ] 解放の回数を数えるテスト、`live == 0` のスイート、サニタイザのスイートが通る。
- [ ] `benchmarks/algorithm` の `tsuzuri`・`tsuzuri_fp` と `benchmarks/run-apps.mjs` が遅くならず、`-O3` のビルド時間と `__text` の before／after を記録してある。
- [ ] `DropPlan::dead_after` を [PR63](PR63-owned-aggregate-slot-forwarding-within-functions.md) が呼べる。

## 落とし穴

- コード生成がムーブにするかクローンにするかは、`moving_bindings`・`single_use`・`borrowed_locals` の状態にも依存します（`src/llvm/emitter_expr.rs:2412-2424`）。計画は同じ入力で同じ述語を呼びます。述語を写して書くと食い違います。
- ゼロ書き込みを省いた格納場所は、ムーブの後も古いポインタを持ちます。その格納場所を後から読む経路（代入の前の `drop_slot`、その場更新、フレームの判定）が 1 つでもあるローカルは、静的にしてはいけません。
- 自己末尾再帰の戻り辺では、引数の評価の後に `drop_all` が走り、その後に仮引数へ新しい値が入ります（`src/llvm/emitter_expr.rs:2033-2069`）。仮引数の状態は、戻り辺の時点では `Moved`、ループの先頭では `Live` です。
- `ce_inline` が足したローカルは ID が新しいので、最終の本体から計画を作れば載ります。検査の時点の表を引き継ぐ設計にすると漏れます。
- デバッグ情報（`-g`）で、ムーブ済みの変数がデバッガに古い値を見せます。LLDB の表示のテスト（`tests/debugger.mjs`）で、ムーブ済みの変数の表示を確かめ、問題があれば `-g` のときだけゼロ書き込みを残します。

## 対象外

- 共用体のペイロードとコレクションの要素のムーブ。
- 利用者定義の解放を持つ型の live フラグの除去。
- 所有値の複写をなくすこと（[PR63](PR63-owned-aggregate-slot-forwarding-within-functions.md)・[PR64](PR64-in-place-owned-parameter-result-abi.md)）。
- 型付き AST と LLVM IR の間に、汎用の中間表現を足すこと。

## 決定事項

- **D1**（委任で決定）: 解放計画は、所有権検査の結果を引き継がずに、コード生成の直前に最終の本体から求める。合流の規則は `Checker::merge` にそろえる。
- **D2**（委任で決定）: 判定できないものは動的ローカルにして今の出力に落とす。Phase 1 はローカル全体と分解パターンの一時値、Phase 2 はフィールド単位にする。
- **D3**（委任で決定）: ループは固定点計算を行わず、本体の中でムーブされるループの外のローカルを入口で `Maybe` にする。
- **D4**（委任で決定）: 切り替えと監査のために環境変数 `TSUZURI_DROP_PLAN`（`static`・`off`・`audit`）を足し、ビルドキャッシュのキーに入れる。`TSUZURI_RANGE_FLAGS` の前例にそろえる。
- **D5**（委任で決定）: 型付き AST と LLVM IR の間の汎用の中間表現は作らない。前処理の表をコード生成が引く、`LastUses` と同じ構造にする。性能改善計画の B-05（独自 MIR と libLLVM の同梱。見送り）とは別の話で、LLVM はそのまま使う。
