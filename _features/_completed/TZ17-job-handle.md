# TZ17: 単一の結果を返す 1 回消費の並行ジョブハンドル（`Job<'a>`）

| 項目 | 内容 |
| --- | --- |
| ID | TZ17 |
| 優先度 | P2（異種型の並行処理で単一の結果を受け取る定型記述を省き、送信忘れと二重待機を型で静的に防ぐ） |
| 規模 | S |
| 依存 | TZ02, TZ03, A30 |
| 後続 | – |
| 状態 | done |
| 起票 | 2026-11-29（[GUIDE D-68](GUIDE.md#d-68-単一結果の並行ジョブハンドル-jobtz17)。利用者の依頼「案C + Job<'a> を定義する方向で進めてほしい。実現のための開発チケットを _features に作成して。」から起票。HEAD `77689df5` で確認） |
| 承認 | 承認済み（2026-11-29、D-68。案 C の維持と `Job<'a>` の追加、D-55 の登録を承認。決定事項 D1〜D6 は既定案） |
| 改善する劣位 | C# の `Task<T>`・Rust の `JoinHandle<T>`・Kotlin の `Deferred<T>` 比: `tzroutine { ... }` の型は `unit` であり、同種要素には `Routine.scope`・`Parallel.*`、最初の誤りには `ErrGroup` がある一方、異なる型を返す複数の並行処理（例: `User` と `[Order]`）を待ち合わせるには、型ごとに容量 1 の `Channel` を作って `share`・`send`・`recv`・`Maybe.get` を手書きする必要があり、子の中で `send` を忘れると閉じられていない `recv` が待ち続ける |
| 手本にする既存実装 | `std/ErrGroup.tz`（`Owned.Function` を新しい tzroutine で `Owned.call` する opt-in の純 Tsuzuri モジュール）、`std/Channel.tz`・`std/SendOnly.tz`・`std/ReceiveOnly.tz`（TZ03 Phase 2 の単方向ハンドルと `Channel.Received`）、`std/ExternAddr.tz`・`tests/std_argument_order.rs`（D-59 の `subject(&["Job"])`）、`src/pinned_rules.rs` の `is_std_spawn_wrapper`（M09・W19 のスレッド拘束ハンドルの検査）、`src/diagram/concurrency.rs`（並行図の生成呼び出し） |
| 主な影響ファイル | `std/Job.tz`（新規）、`src/stdlib.rs`・`src/check.rs`・`src/pinned_rules.rs`・`src/diagram/concurrency.rs`・`tests/job.rs`（新規）・`tests/fixtures/job/Main.tz`（新規）・`tests/tzroutine.mjs`・`tests/thread_bound_handles.rs`・`tests/diagram.rs`・`tests/std_argument_order.rs`・`tests/std_examples.rs`・`vsc/src/core.ts`・`scripts/check-cli-docs.mjs`・`guide/language.md`・`docs/language.md`・`spec/rules/TSK.md`・`tests/conformance/TSK/`（および Tsuzuri-Reference リポジトリの stdlib/sync/job.md・concurrency/tzroutine.md・stdlib/conventions.md・index.md・scripts/check-cli-docs.mjs） |

## 実装者向け早見

- 範囲: 言語構文・組み込み関数・C ランタイム・診断コードを増やさず（案 C）、opt-in の標準ライブラリモジュール `std/Job.tz` として 1 回消費の単一結果ハンドル `Job<'a>`（`Job.spawn`・`Job.wait`・`Job.try_wait`・`Job.into_channel`）を追加する。
- 最初に読む: ① [GUIDE D-68](GUIDE.md#d-68-単一結果の並行ジョブハンドル-jobtz17) ② 仕様 1〜4 ③ `std/ErrGroup.tz` 1〜190 行と `src/stdlib.rs` の `OPT_IN`・`opaque_record` ④ `src/pinned_rules.rs` の `is_std_spawn_wrapper`（984 行付近）と `src/diagram/concurrency.rs`（110 行付近）。
- 最初に書くテスト: `tests/job.rs` の `checks_types_and_rejects_second_wait_and_borrow_capture` → `tests/tzroutine.mjs` の E2E。
- 触ってはいけない: `Job` を参照しないプログラムの IR・object・header・既定の `.wasm`（1 byte も変えない）。`tzroutine`・`Channel`・`SendOnly`・`ReceiveOnly`・`ErrGroup`・`OnceValue` の API と意味。削除済み `Task`・`Async` の `E1040`。
- 完了の見分け方: 次のプログラムが `tsuzuri run`（native の `-O0`・`-O3`）と `--target wasm32 --wasm-feature jspi --emit bindings-js` の両方で `alice:3` を出し、確保追跡が `live == 0` で終わる。

```tsuzuri
let name_job = Job.spawn (Owned.function (\() -> "alice"))
let count_job = Job.spawn (Owned.function (\() -> 1 + 2))
$"{Job.wait name_job}:{Job.wait count_job}"
```

## 目的

C# の `Task<T>` の検討（[GUIDE D-68](GUIDE.md#d-68-単一結果の並行ジョブハンドル-jobtz17)）において、`async`/`await` ステートマシンや継続モナドは「関数の色分け」の再発や GC なしアフィン所有権との矛盾を招くため導入しない（案 C: `tzroutine` 一本化の維持）と決めた。一方で、異なる型を返す複数の並行処理を起動してそれぞれの単一結果を受け取る場面では、毎回容量 1 の `Channel` を作って `Channel.share`・`Channel.send`・`Channel.recv`・`Maybe.get` を書く定型コードが発生し、子の中で `send` を忘れるバグも型だけでは防げない。

本チケットは、既存の `Channel`（容量 1）・`SendOnly`・`ReceiveOnly`・`Owned.Function`・`tzroutine { ... }` の上に純粋な Tsuzuri で書かれた opt-in モジュール `std/Job.tz` を追加し、コンパイラやランタイムを複雑化させずに「1 つの値 `'a` を確実に生成し、1 回だけムーブで受け取る並行ジョブハンドル `Job<'a>`」を提供する。

## 着手条件と停止条件

### 着手条件

- [TZ02](_completed/TZ02-tzroutine-spawn.md)・[TZ03](_completed/TZ03-channel.md)・[A30](_completed/A30-owned-function-from-borrowing-value.md) が done（HEAD `77689df5` でいずれも done）。
- 共有の数を着手時点の HEAD から読む（GUIDE-LITE §11）:
  - `grep -n "RESERVED_MODULES.len()" src/stdlib.rs`（起票時 `91`）
  - `tests/std_examples.rs` の `FLOORS` と `tests/std_argument_order.rs` の `MODULES`

### 停止条件

- **S1** `Job` を参照しないプログラム（既存の `tests/fixtures/*`・`examples/*` のうち識別子 `Job` を含まないもの）の生成 IR・object・header・既定の `.wasm` が 1 byte でも変わる。
- **S2** `Job<(i64 -> i64)>`（結果の型 `'a` が借用を持たない関数値）や `Job<string>`・利用者定義 `Drop` 型の `Job.spawn` / `Job.wait` が、所有権検査（`ChannelItemHoldsBorrow` や `TaskCaptureRetainsBorrow`）で誤って `E1013` になる。
- **S3** 識別子 `Job` を自身のローカル型名（`record Job`・`union Job`）として宣言している既存テスト（下の「現状」4）が失敗し、ファイル自身の型宣言を優先する規則だけで吸収できない。
- **S4** 新しい組み込み関数・C ランタイム関数・診断コード・予約語の追加が必要に見える。
- **S5** GUIDE-LITE §9 の共通の条件。

## 現状（HEAD `77689df5` で確認）

1. **並行結果の受け取り手段**:
   - `tzroutine { ... }` と `Routine.go` の結果型は `unit`（`TSK-014`）。
   - `Routine.scope` と `Parallel.*` は同じ型の要素配列 `['a]` を返す同期フォーク・ジョインであり、異なる型の組（`User` と `[Order]` など）や、起動だけ先に済ませて後から任意のタイミングで待つ形には使えない。
   - `ErrGroup<'e>`（`std/ErrGroup.tz`）は `Owned.Function<unit, Result<unit, 'e>>` を受け取って最初の誤り `Result<unit, 'e>` を返すもので、成功値 `'a` は運ばない。
   - `OnceValue<'a>`（`std/OnceValue.tz`）は初回の `OnceValue.get` で評価が始まる遅延（Cold）セルであり、結果も `Sync<'a>` を要求する共有借用 `ref 'a` になる。
2. **`Owned.Function` と所有権検査（A30 以降）**:
   - `src/ownership.rs:931-939`: `Owned.Function` は作成時（`Owned.function`）に借用の保持を拒否するため（A30）、`carries_loans_beside_owned_functions` が偽となり、`own Owned.Function<unit, 'a>` 引数は呼び出し元の loan を持たない。したがって `std/Job.tz` の `spawn` 内の `tzroutine { ... }`（または `Routine.go`）で `work` をそのまま捕捉できる。
   - `src/ownership.rs:14872-14876, 15135-15136`: 2 引数を渡した `Owned.call (ref work) ()` の完全適用は `owned_call` が真となり、`ref work` の借用を結果へ伝播しない。そのため `'a` が関数型（例: `i64 -> i64`）であっても、借用を持たない関数を返す `Owned.Function` なら `SendOnly.send tx (Owned.call (ref work) ())` は `ChannelItemHoldsBorrow` にならない。
3. **スレッド拘束ハンドルと並行図の検査**:
   - `src/pinned_rules.rs:984-992`: `is_std_spawn_wrapper` が `ErrGroup.go`・`ErrGroup.try_go`・`Context.after_func` を登録しており、完全適用時に引数へ `visit_spawned_arg` を適用して `extern type local` / `main`・`extern class main` の使用を `E1013`（`pinned_code_spawned` / `main_thread_code_spawned`）で拒否する。`Job.spawn` もここへ足す必要がある（足さないと `main_thread_function_value` になり、他の起動 API と kind が揃わない）。
   - `src/diagram/concurrency.rs:111-125`: `tsuzuri kg diagram concurrency` が `Routine.go`・`ErrGroup.go` などを並行生成エッジとして描く。`Job.spawn` も同じ一覧に足す。
4. **既存テスト内の識別子 `Job`**:
   - `tests/`・`examples/`・`benchmarks/` に `Job.tz` / `Job.tc` / `Job.tt` ファイルは存在しない。
   - ローカルな `record Job` / `union Job` の宣言が `tests/thread_bound_handles.rs:428`、`tests/rc.rs:1306-1633`（7 件）、`tests/tzroutine.rs:284, 310`、`tests/fixtures/data_channel_threads/Main.tz:25` にある。`reserved_type_name`（`src/check.rs:13778`）は `RESERVED_MODULES` を予約型名にしないため、`Main.tz` 内の `record Job` / `union Job` は引き続きファイル自身の型 `Main.Job` として優先解決される（`data_channel_threads` で未到達の `std/Job.tz` が読み込まれても、`--wasm-feature threads` の到達記号検査には影響しないことを手順 2 で確かめる）。

## 変えてはいけない意味

- D-61 のすべての決定（境界での全 tzroutine 完了待機 `TSK-012`、デッドロック判定、WASM の `--wasm-feature jspi` 要件、削除済み `Task`・`Async` の `E1040`）。
- D-59 の標準ライブラリの引数順序規約（新しい免除 `Exempt` は追加しない）。
- `Job` を参照しないプログラムの出力（IR・object・header・`.wasm`・診断）。

## 仕様

### 1. モジュールと型（`std/Job.tz`）

- モジュール名: `Job`（`std/Job.tz`、opt-in の予約モジュール。利用者の `Job.tz` や先頭セグメント `Job` のパッケージ名前空間は `E1011` / `ReservedPackageNamespace`）。
- 型 `Job<'a>`: 非 `Copy` の不透明なレコード `record Job<'a> { rx: ReceiveOnly<'a> }`（`stdlib::opaque_record` に `"Job.Job"` を登録）。
  - 利用者コードからのレコード構築・フィールド参照・パターン分解・レコード更新は `E1022`、公開 ABI（`export def` / `extern def`）での使用は `E1008`、`const` の初期化は `E1026`。
  - `Eq`・`Ord`・`Hash`・`Display` のインスタンスは持たない。
  - `ReceiveOnly<'a>` を 1 つ持つため、`Job<'a>` は `Send` かつ `Sync` であり、再利用可能な関数値への捕捉は `E1005`（`tzroutine { ... }` や `Owned.function` への所有ムーブは可）。
  - 利用者定義の `instance Drop<Job<'a>>` は書かず、フィールド `rx: ReceiveOnly<'a>` の自動 drop に任せる（`into_channel` がパターン分解で `rx` をムーブできるようにするため）。

### 2. 公開 API

| 関数 | 型シグネチャ | 意味 |
| --- | --- | --- |
| `Job.spawn` | `Send<'a> => own Owned.Function<unit, 'a> -> Job<'a>` | `work` を新しい tzroutine で起動し、完了を待たずに `Job<'a>` を即座に返す。子の tzroutine は `Owned.call (ref work) ()` の結果 1 件を内部の容量 1 チャネルへ送信して送信端を閉じる |
| `Job.wait` | `own Job<'a> -> 'a` | `job` の完了を待って消費し、結果 `'a` をムーブで返す。同じ `Job` の 2 回目の待機は `E1012` |
| `Job.try_wait` | `own Job<'a> -> Result<'a, Job<'a>>` | ブロックせずに完了を確かめる。結果が届いていれば `job` を消費して `Result.Ok value` を返し、未完了なら `Result.Error job` としてハンドルを呼び出し元へ返す |
| `Job.into_channel` | `own Job<'a> -> ReceiveOnly<'a>` | `job` を消費し、結果 1 件を受け取った直後に閉鎖される `ReceiveOnly<'a>`（容量 1）へ変換する。`select` 式でタイマーや `Context.done`・他のチャネルと同時に待つときに使う |

- **引数の順序（D-59）**: 4 関数すべて 1 引数であり、`Job<'a>` を取る 3 関数（`wait`・`try_wait`・`into_channel`）はいずれも `Job<'a>` が最後の引数であるため、免除なしで D-59（`subject(&["Job"])`）を満たし、`job |> Job.wait` や `Owned.function (\() -> ...) |> Job.spawn |> Job.into_channel` とパイプラインで書ける。
- **`into_channel` を消費型にする理由（D3）**: 借用 `ref Job<'a> -> ReceiveOnly<'a>` でハンドルを複製させると、複製した `ReceiveOnly` から先に要素を抜いたあと元の `Job` に `Job.wait` を呼べてしまい、閉じた空チャネルからの受信となって `wait` がトラップする。`own Job<'a>` を消費して変換することで、`Job.wait` が常に要素を受け取れる不変条件を静的に守る。

### 3. 所有権・効果・待機と解放の規則

- **捕捉と結果の検査**: `Job.spawn` の引数は `Owned.Function<unit, 'a>` であるため、借用を捕捉したラムダや借用を保持する関数値は `Owned.function` の時点で `E1013`（`owned_function_captures_reference`）になる。`'a` が非 `Send`（`Rc` など）のときは `E1013`（ジェネリック関数経由でも具体化ごとに検査される）。
- **スレッド拘束ハンドル**: `Job.spawn` に `pinned` または `main_thread` 効果を持つ処理を渡すと、`Routine.go`・`ErrGroup.go` と同じく `E1013`（`pinned_code_spawned` / `main_thread_code_spawned`）で静的に拒否される。部分適用や関数値化は `pinned_function_value` / `main_thread_function_value` になる。
- **未待機での破棄（Drop）**: `Job<'a>` を `wait` せずにスコープを抜けて drop しても、呼び出し元はブロックしない。内部チャネルの容量は `1` なので、子の tzroutine の `SendOnly.send` もブロックせずに完走して `tx` を閉じ、最後に残った側のハンドルが drop される時点で未受信の `'a` がちょうど 1 回 drop されてチャネルブロックが解放される。`main`・`export`・`test`・`bench` の境界は `TSK-012` により子の tzroutine の終了を待つため、`live == 0` が保たれる。
- **デッドロックとトラップ**: 子の tzroutine が永久に完了せず他のすべての tzroutine も眠った場合、`Job.wait` は `ReceiveOnly.recv` の待ちとしてランタイムのデッドロック判定（`all tzroutines are asleep - deadlock!`）でトラップする。子の本体でのトラップは通常の tzroutine と同じくプロセス全体の失敗となる。
- **効果と権限**: `Job.spawn` は効果 `task`・`alloc` を持ち（`pure def` 内は `E1029`、`@no_alloc` 内は `E1031`）、OS 権限（`[capabilities]`）は要求しない。`Job.wait` は待ちを含む不純な呼び出し（`pure def` 内は `E1029`）で確保は行わない。

### 4. 対応ターゲット

`Job.spawn` は内部で `tzroutine { ... }` と `Channel` を使うため、ターゲット規則は TZ02・TZ03・TZ09 と完全に一致する。

| ターゲット・オプション | 挙動 |
| --- | --- |
| ネイティブ 5 環境（macOS Arm64、Linux x64/Arm64、Windows x64/Arm64） | 動作する |
| `--target wasm32 --wasm-feature jspi` | 動作する（JSPI 上で協調実行） |
| `jspi` のない `wasm32` / `wasm64`（`Job.spawn` に到達するとき） | `E2000`（`option_requires_option`） |
| `--wasm-feature threads` / `--freestanding` / `--trap-mode return`（`Job.spawn` に到達するとき） | `E2000`（`option_conflict` / `--freestanding cannot use tzroutine`） |

## 設計

### `std/Job.tz` の実装

```tsuzuri
/// A handle to one concurrent computation on a tzroutine that produces a single value of type `'a`
/// (TZ17, D-68). `Job.spawn` starts the function immediately on a new tzroutine, and `Job.wait`
/// consumes the handle once and returns its value. Dropping a `Job` without waiting does not block:
/// the tzroutine still finishes before the enclosing boundary (`main`, `export`, `test`, `bench`)
/// returns, and the unreceived value is dropped once with the channel.
record Job<'a> { rx: ReceiveOnly<'a> }

/// Starts `work` on a new tzroutine and returns a handle to its single result without waiting.
///
/// ```tsuzuri run=42
/// let job = Job.spawn (Owned.function (\() -> 20 + 22))
/// Job.wait job
/// ```
def spawn :: Send<'a> => own Owned.Function<unit, 'a> -> Job<'a>
fn spawn work =
    let ch: Channel<'a> = Channel.make 1
    let tx = Channel.send_only ch
    let rx = Channel.receive_only ch
    tzroutine {
        SendOnly.send tx (Owned.call (ref work) ())
        SendOnly.close tx
    }
    Job { rx: rx }

/// Waits until `job` finishes, consumes it, and returns its result. Waiting on the same `Job` a
/// second time is rejected (`E1012`).
///
/// ```tsuzuri run=hello%207
/// let left = Job.spawn (Owned.function (\() -> "hello"))
/// let right = Job.spawn (Owned.function (\() -> 3 + 4))
/// $"{Job.wait left} {Job.wait right}"
/// ```
def wait :: own Job<'a> -> 'a
fn wait job =
    match ReceiveOnly.recv (ref job.rx) with
    | Maybe.Some value -> value
    | Maybe.None -> unreachable ()

/// Checks whether `job` has finished without blocking: `Ok value` when the result is ready
/// (consuming `job`), or `Error job` so the caller keeps the handle and can wait later.
///
/// ```tsuzuri run=done
/// let ch: Channel<string> = Channel.make 1
/// let tx = Channel.share ch
/// let job = Job.spawn (Owned.function (\() -> Maybe.default_value "" (Channel.recv ch)))
/// match Job.try_wait job with
/// | Result.Ok v -> v
/// | Result.Error pending ->
///     Channel.send tx "done"
///     Job.wait pending
/// ```
def try_wait :: own Job<'a> -> Result<'a, Job<'a>>
fn try_wait job =
    match ReceiveOnly.try_recv (ref job.rx) with
    | Channel.Item value -> Result.Ok value
    | _ -> Result.Error job

/// Consumes `job` and returns its receiving channel handle (`ReceiveOnly<'a>`, capacity 1, closed
/// right after the single result is sent) for waiting in a `select` expression alongside timers,
/// `Context.done`, or other channels.
///
/// ```tsuzuri run=fast
/// let rx = Job.spawn (Owned.function (\() -> "fast")) |> Job.into_channel
/// let timer = Timer.create (60 * Time.second())
/// let timeout = Timer.channel timer
/// select
/// | recv item from rx ->
///     let _stopped = Timer.stop timer
///     Maybe.default_value "" item
/// | recv _ from timeout -> "timeout"
/// ```
def into_channel :: own Job<'a> -> ReceiveOnly<'a>
fn into_channel job =
    match job with
    | Job { rx: rx } -> rx
```

### ファイルごとの変更一覧

| ファイル | 変更内容 |
| --- | --- |
| `std/Job.tz`（新規） | 上の `record Job<'a>` と公開 4 関数（`spawn`・`wait`・`try_wait`・`into_channel`） |
| `src/stdlib.rs` | `SOURCES` に `("std/Job.tz", include_str!("../std/Job.tz"))`、`RESERVED_MODULES` に `"Job"`（件数の `assert_eq!` を +1）、`opaque_record` に `"Job.Job"`、`OPT_IN` に `OptIn { module: "Job", names: &["Job"], aliases: &[], uses: &["Channel", "SendOnly", "ReceiveOnly"] }` |
| `src/check.rs` | `Type::is_mutable_cell` の std レコード名一覧（1076 行付近）に `"Job.Job"` を追加 |
| `src/pinned_rules.rs` | `is_std_spawn_wrapper`（984 行付近）に `\|\| name.starts_with("Job.spawn")` を追加 |
| `src/diagram/concurrency.rs` | 並行生成呼び出しの `matches!`（112 行付近）に `"Job.spawn"` を追加 |
| `vsc/src/core.ts` | `libraryModules`（443 行付近）に `Job` を追加 |
| `tests/std_argument_order.rs` | `MODULES` に `("Job", subject(&["Job"]))` を辞書順で追加 |
| `tests/std_examples.rs` | `FLOORS` に `("Job", 4)` を辞書順で追加 |
| `scripts/check-cli-docs.mjs` | `STD_PAGES` に `Job: 'stdlib/sync/job.md'` を辞書順で追加 |
| `tests/job.rs`（新規） | 型検査・所有権・不透明性・opt-in 読み込み・ターゲット拒否・IR 不変性の単体テスト |
| `tests/thread_bound_handles.rs`・`tests/diagram.rs` | `Job.spawn` の `pinned_code_spawned` / `main_thread_code_spawned` 検査と、並行図のエッジ検査を追加 |
| `tests/fixtures/job/Main.tz`（新規）・`tests/tzroutine.mjs`（および `tests/tzroutine_wasm.mjs`） | native（`-O0` / `-O3`、`P=1` / `P=4`、`live == 0`）と wasm32 JSPI の E2E |
| `spec/rules/TSK.md`・`tests/conformance/TSK/` | `Job.wait` の単一結果受け取り・未待機 drop の適合性規則（実装時点の次の空き番号）を追加 |
| `guide/language.md`・`docs/language.md`・Tsuzuri-Reference | 並行処理の案内と `Job` モジュール仕様・リファレンスページを追加 |

## 前提とする他チケットのインターフェース

- TZ02 の `tzroutine { ... }` と境界待機（`TSK-012`）、TZ03 Phase 2 の `Channel`・`SendOnly`・`ReceiveOnly`、A30 の `Owned.function` 借用検査と `carries_loans_beside_owned_functions`。

## 他チケットへ提供するインターフェース

- opt-in モジュール `Job`（`Job<'a>`、`Job.spawn`・`Job.wait`・`Job.try_wait`・`Job.into_channel`）。

## 実装手順

### 手順 1: `std/Job.tz` とコンパイラ表の登録

- **変更**: ブランチ `feat/tz17-job-handle`。`std/Job.tz`、`src/stdlib.rs`、`src/check.rs`、`src/pinned_rules.rs`、`src/diagram/concurrency.rs`、`tests/std_argument_order.rs`、`tests/std_examples.rs`、`vsc/src/core.ts`。
- **確認**:
  - `cargo test --locked stdlib`（`opt_in_modules_are_reached_only_through_their_names`・`every_std_module_type_checks_when_named`・`reserves_the_d07_table` が通る）
  - `cargo test --locked --test std_argument_order`・`cargo test --locked --test std_examples`
  - `cargo test --locked honors_the_exact_specialization_limit`（GUIDE §11.1）

### 手順 2: 単体テストと既存テストの確認

- **変更**: `tests/job.rs`（新規）、`tests/thread_bound_handles.rs`、`tests/diagram.rs`。
- **確認**:
  - `cargo test --locked --test job`・`cargo test --locked --test thread_bound_handles`・`cargo test --locked --test diagram`
  - `node scripts/slot.mjs -- cargo nextest run --locked`（`record Job` を持つ `tests/rc.rs`・`tests/tzroutine.rs` を含む全件が通る）

### 手順 3: E2E（native・WASM JSPI・doc test）と適合性テスト

- **変更**: `tests/fixtures/job/Main.tz`、`tests/tzroutine.mjs`、`tests/tzroutine_wasm.mjs`、`spec/rules/TSK.md`、`tests/conformance/TSK/`。
- **確認**:
  - `cargo build && target/debug/tsuzuri test --doc std`
  - `node tests/tzroutine.mjs target/debug/tsuzuri`、`node tests/tzroutine_wasm.mjs target/debug/tsuzuri`、`node tests/wasm_threads.mjs target/debug/tsuzuri`（`data_channel_threads` の `union Job` に影響がないこと）
  - `node scripts/conformance.mjs --area TSK`・`node scripts/check-spec.mjs --require-markers`

### 手順 4: 文書・ガイド・全体検証

- **変更**: `docs/language.md`、`guide/language.md`、`scripts/check-cli-docs.mjs`、および別リポジトリ `Tsuzuri-Reference`（`docs/stdlib/sync/job.md` ほか）。
- **確認**:
  - `cargo fmt --all -- --check`、`cargo clippy --all-targets -- -D warnings`
  - `TSUZURI_BIN=target/debug/tsuzuri node scripts/check-guide.mjs`（D-56 の文字数上限を含む）
  - `node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs --reference-dir ../Tsuzuri-Reference`、`node scripts/check-links.mjs`
  - `Tsuzuri-Reference` 側で変更ページの `node scripts/check-docs.mjs`

## テスト計画

### Rust 単体テスト（`tests/job.rs`）

- 型とパイプライン: `Job.spawn`・`Job.wait`・`Job.try_wait`・`Job.into_channel` の型検査、`Owned.function (...) |> Job.spawn |> Job.wait`。
- 多様な結果型: `i64`（`Copy`）、`string`・`Vec<i64>`（非 `Copy`）、利用者定義 `Drop` 型、借用を持たない関数値 `i64 -> i64`。
- 所有権と拒否:
  - 同じ `Job` に対する 2 回の `Job.wait`（および `into_channel` 後の `wait`）→ `E1012`。
  - `Job<'a>` の再利用可能ラムダへの捕捉 → `E1005`。
  - `Rc<i64>` を返す `Job.spawn`（直接およびジェネリック関数経由）→ `E1013`。
  - 借用を捕捉したラムダ／関数値の `Job.spawn` → `E1013`。
  - `Job { rx: ... }`・`job.rx`・パターン分解・レコード更新 → `E1022`、`export def` → `E1008`、`const` → `E1026`、利用者のファイル `Job.tz` → `E1011`。
  - `pure def` 内の `Job.spawn` / `Job.wait` → `E1029`、`@no_alloc` 内の `Job.spawn` → `E1031`。
  - `jspi` なし WASM・`--wasm-feature threads`・`--freestanding`・`--trap-mode return` での `Job.spawn` → `E2000`。
- opt-in と IR 不変性: `Job` を名指さないソースでは `std/Job.tz` が読み込まれず、生成 IR が byte 単位で一致する。

### E2E（`tests/tzroutine.mjs`・`tests/tzroutine_wasm.mjs`）

- 異種型の複数の `Job`（例: `string` と `[i64]` と利用者 `Drop` 型）を並行起動して `Job.wait` で回収（`live == 0`）。
- `Job.try_wait` で未完了時に `Result.Error pending` を受け取り、合図を送った後に `Job.wait pending` で完了値を回収。
- `Job` を `wait` せずにその場で drop しても呼び出し元がブロックせず、境界終了後に子の値とチャネルが 1 回だけ解放される（`live == 0`）。
- `Job.into_channel` と `Timer` / `Context.done` を `select` で同時待機。
- 満たされない待ちをする `Job` を `Job.wait` したときのデッドロック報告（`all tzroutines are asleep - deadlock!`）。

## ドキュメント

- `docs/language.md`: 「並列実行」および `tzroutine` / `Channel` 周辺の節に `Job<'a>`（`Job.spawn`・`wait`・`try_wait`・`into_channel`）の仕様と規則マーカーを追記する。旧 `Task<T>` の移行案内の表に、単一結果の受け取り手段として `Job` も案内してよい（`E1040` の診断メッセージ自体は不要に変えない。D5）。
- `guide/language.md`: 並行処理の箇条書きに `Job` を短く加える（D-56 の `language` 8,500 字上限を守る）。
- `Tsuzuri-Reference`:
  - 新規 `docs/stdlib/sync/job.md`（要点、基本例、`try_wait`、`into_channel` と `select`、未待機 drop と境界待機、所有権・スレッド制約、「引数の順序」節、公開 API 表）。
  - `docs/concurrency/tzroutine.md`（結果受け渡しの節に `Job` の紹介）、`docs/stdlib/conventions.md`、`docs/index.md`、`scripts/check-cli-docs.mjs` の `STD_PAGES`。

## 受け入れ条件

- [x] 仕様 1〜4 のとおりに動作し、native（5 環境の対象構成）と wasm32 JSPI の E2E で `live == 0` を満たす。
- [x] `Job` を参照しないプログラムの IR・object・header・既定の `.wasm` が 1 byte も変わらない（S1）。
- [x] `std_argument_order`・`std_examples`・`test --doc std`・`conformance`・`check-spec`・`check-guide`・`check-cli-docs` がすべて緑。
- [x] `docs/language.md` を同期した（`Tsuzuri-Reference` は別リポジトリ）。

## 実装と検証（2026-11-30）

- **実装**: `std/Job.tz`（`Job<'a>`、`Job.spawn`・`Job.wait`・`Job.try_wait`・`Job.into_channel`）を追加し、`src/stdlib.rs`（`RESERVED_MODULES`・`OPT_IN`・`opaque_record`）、`src/check.rs`（`is_mutable_cell`）、`src/pinned_rules.rs`（`is_std_spawn_wrapper`）、`src/diagram/concurrency.rs`、`vsc/src/core.ts`、`scripts/check-cli-docs.mjs`、`spec/rules/TSK.md`（`TSK-032`・`TSK-033`）、`guide/language.md`、`docs/language.md` を更新した。
- **検証中に修正した既存不具合**: Windows 環境で子プロセス終了直後に `.tsuzuri-*` 一時ディレクトリの即時削除が共有違反（`os error 32`）で失敗することがあったため、`src/driver.rs` の `TemporaryDirectory::drop` に指数バックオフ付きリトライ（`remove_dir_all_retrying`）を追加して解消した。
- **検証**: `tests/job.rs`・`tests/thread_bound_handles.rs`・`tests/main_thread_handles.rs`・`tests/diagram.rs`・`tests/std_argument_order.rs`・`tests/std_examples.rs`、`tests/tzroutine.mjs`（142 実行、native `-O0`/`-O3`、`P=1`/`P=4`、`live == 0`）、`tests/tzroutine_wasm.mjs`（WASM JSPI `-O0`/`-O3`）、`TSK-032`/`TSK-033` 適合性検査の全件通過を確認した。


## 落とし穴

- **`Job.wait` で `Maybe.get` を呼ばない**: `match ReceiveOnly.recv (ref job.rx) with | Maybe.Some value -> value | Maybe.None -> unreachable ()` と直接書くことで、利用者の特殊化予算（`honors_the_exact_specialization_limit`）を `Maybe.get` の分だけ消費しない。
- **`into_channel` の doc テストで短いタイマー競合を作らない**: 共有 CI ランナーでは新規 tzroutine のスケジュールが数十 ms 遅れることがあるため、doc テストや E2E の成功系では 60 秒タイマー＋`Timer.stop` または閉じない空チャネルを使い、時間競合によるフレークを入れない。
- **`instance Drop<Job<'a>>` を定義しない**: `Drop` インスタンスを持つ型からはフィールドをパターン分解でムーブできなくなる（B07 D4）。`rx: ReceiveOnly<'a>` のフィールド drop に任せることで、未消費時の自動解放と `into_channel` でのムーブ取り出しを両立させる。

## 対象外

- C# 風の `async` / `await` 構文、`.tc` コンピュテーション式ビルダー（`Job.Bind`）、ステートマシン変換（D-68: 入れない）。
- 同じ `Job<'a>` を複数回待機する機能（GC なしの単一所有権では、複数消費者へのメモ化共有は `Arc<OnceValue<'a>>` の責務）。
- 外部スレッド／コールバックから手動で完了させる Promise / `TaskCompletionSource` 型（必要になった場合は `Job` とは別の opt-in チケットとして検討する）。
- UI メインスレッド（`MainThread`）上での非ブロッキング待機や自動スレッド復帰（メインスレッドでの `Job.wait` は `Channel.recv` と同じく RunLoop を止めるため、文書で明確に注意喚起する）。

## 決定事項

| ID | 決定 | 理由 | 状態 |
| --- | --- | --- | --- |
| D1 | 言語構文・組み込み関数・C ランタイムを増やさず、opt-in の `std/Job.tz` として実装する | D-68（案 C + `Job<'a>`）。既存の `Channel`・`SendOnly`・`ReceiveOnly`・`Owned.Function`・`tzroutine` で安全かつ十分に表現でき、未使用プログラムへの影響が 0 になる | 承認済み（D-68） |
| D2 | モジュール名と型名は `Job` / `Job<'a>` とし、`RESERVED_MODULES` に追加する | 旧 `Task` は `E1040` の移行診断対象であり、冷たい遅延評価や C# の複数回 `await` 可能な `Task` との混同を避けるため | 承認済み（D-68） |
| D3 | 待機 `Job.wait` と `select` 変換 `Job.into_channel` はどちらも `own Job<'a>` を消費し、`try_wait` は未完了時に `Result.Error job` で所有権を返す | 非 `Copy` の結果 `'a` を複製なしで返し、二重待機や「チャネルから先に抜いた後の `wait` トラップ」をコンパイル時に排除するため | 既定案 |
| D4 | 公開関数は `spawn`・`wait`・`try_wait`・`into_channel` の 4 つに絞り、同種配列の並列は `Routine.scope` / `Parallel.*` に任せる | すべて 1 引数で D-59（`subject(&["Job"])`）を免除なしで満たし、既存 API と責務が重ならない最小の直交セットになるため | 既定案 |
| D5 | 既存の `E1040`（`removed_task_*` / `removed_async`）の診断メッセージ文字列は変更しない | 既存のテスト（`tests/removed_features.rs`）と診断契約を保ち、一般的な移行先である直接呼び出し・`tzroutine`・`Channel` の案内を維持するため（リファレンスの解説側で `Job` を案内する） | 既定案 |
| D6 | `Job.ready`（`own 'a -> Job<'a>`）は設けない | 裸の型変数 `'a` を直接チャネルへ送る関数は、`Owned.Function` を介さないため `'a` が関数型のときに呼び出し元の仮 loan で `ChannelItemHoldsBorrow` に当たる。即時値が必要な場面も `Job` を作らず値を直接使えば足りる | 既定案 |
