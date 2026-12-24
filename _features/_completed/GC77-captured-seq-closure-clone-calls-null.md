# GC77: `Seq.map` や `Seq.unfold` の列を捕捉した関数値を 2 回呼び出すか複製すると、null を呼び出して異常終了するか、何も出力せずに終了コード 0 で終わる

| 項目 | 内容 |
| --- | --- |
| ID | GC77 |
| 分類 | 不具合（メモリ安全性。`Seq` の状態のボックスを複製する関数の抜け） |
| 優先度 | P0（列をラムダで捕捉して 2 回呼び出すだけの安全なコードが、警告なしに受理され、既定の設定で毎回異常終了する。計算と出力を行わずに終了コード 0 で終わることもある） |
| 規模 | S |
| 依存 | GC79（先に直す。`Capture` の検査がないまま複製の関数だけを足すと、`Drop` 型か `Owned.function` を状態に持つ列を使うだけのプログラムで、コンパイラがパニックする） |
| 後続 | [PW13](../../_perfs/_completed/PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md) |
| 関連 | PR71・PM02・PM13・PR65・C19 |
| 親 | [PW13](../../_perfs/_completed/PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルで見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 と 2 の修正は、GC79 の修正と一緒に、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様どおりに環境を複製する修正で、言語の意味も文書の約束も変えない） |
| 影響 | `Seq.unfold`・`Seq.map`・`Seq.filter`・`Seq.of_iter`・`Array.to_seq`・`Array.to_seqr`・`List.to_seq`・`List.to_seqr` の列を捕捉した関数値と、`IO`・コンピュテーション式の本体。native と wasm32 のすべての最適化レベルと `--backend fast` |
| 主な影響ファイル | `src/llvm/emitter_builtins.rs`（`sequence_state`）, `src/llvm_tzroutine_stack.rs`, `tests/iteration_protocol.rs`, `docs/architecture/03-frontend-and-types.md`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def total :: own Seq<i64> -> i64 = \items ->
    let mut sum = 0
    for x in items do sum += x
    sum

def main :: unit -> i32 = \() ->
    let doubled = Seq.map (\n -> n * 2) (Seq.once 21)
    let scaled = \scale -> total doubled * scale
    do! IO.puts $"first {scaled 1}"
    do! IO.puts $"second {scaled 10}"
    0
```

- 実際の結果: `tsuzuri check` は何も報告しません。実行すると、1 行も出力せずに異常終了します（ソースを示す 2 行は省きました）。

```text
$ tsuzuri run Main.tz
./Main.tz:1:1: error[E2005]: program terminated with signal: 5 (SIGTRAP); integer division, indexing, assert, a contract, or allocation may have trapped
```

既定・`-O1`・`-O2` は SIGTRAP、`-O0` と `--backend fast` は SIGSEGV です。`-O0` の診断は `the stack was probably exhausted by deep recursion` と書きますが、スタックは溢れていません。

次のプログラムは、既定の設定では、**何も出力せずに**終了コード 0 で終わります。`-O0` では SIGSEGV です。

```text
IO {
    let numbers = Seq.unfold (\n -> if n < 5 then Maybe.Some (n, n + 1) else Maybe.None) 0
    let count = \() -> (Seq.to_array numbers).length
    do! IO.puts $"{count ()} {count ()}"
}
```

- 期待する結果と根拠: 1 つ目は `first 42` と `second 420`、2 つ目は `5 5` を出力するはずです。
  - `docs/language/01-overview-and-declarations.md` の「匿名関数と捕捉」: 「関数値自体は Copy 特性を持ちますが、環境を保持している場合は、文字列、集約値、および内包する関数値を含めて、完全に独立した環境スナップショットをディープコピーして複製します（関数を呼び出すために値を取り出す際も同一の規則が適用されます）。」「これにより、内部で所有値を消費するような匿名関数であっても安全に繰り返し呼び出すことが可能です」
  - `docs/language/04-computation-and-concurrency.md` の「構文・評価順序・所有権」: 「クロージャ自身の複製は独立したキャプチャ環境のスナップショットとなります」

  1 つ目のプログラムの `Seq.map` を、コミット `53734c7d`（2026-12-21、PR71）の前の `std/Seq.tz` から写した同じ働きの関数に置き換えると、今のコンパイラでも期待どおりに出力します。

- 原因（行番号は HEAD `53d32133` のもの）:

`Seq<'a>` は `head` と `step` を持つレコードで、`step` は関数値です。8 つの関数は、内部の組み込み関数 `Seq.__state` で、ステップ関数・`env`・`state` を 1 つのボックスに入れ、それを `step` の環境にします。

関数値は、環境のほかに、`code`・`clone`・`drop` の 3 つの関数を持つディスクリプタを指します。`src/llvm/emitter_builtins.rs` の `sequence_state`（92 行〜）は、このディスクリプタの `clone` を null にします（288 行の `ptr {apply_sym}, ptr null, ptr {drop_sym}`）。

一方、関数値の複製 `@tz.closure.clone`（`src/runtime/closure.ll` の 1〜20 行）が、環境を複製せずに同じ値を返すのは、環境が null のときと、`drop` が null のとき（環境の欄に値そのものを入れる即値の捕捉）だけです。ほかは `clone` を読んで呼び出します（14〜17 行）。`Seq` のボックスは `drop` を持つので、null を呼び出します。
`-O3` では、null の呼び出しが LLVM の未定義動作として扱われ、トラップになるか、後ろのコードごと消えます。

`clone` が null で `drop` だけを持つ関数値は、ほかに tzroutine の本体と `Owned.function` の関数があります（`src/llvm.rs` の `closure_slots`、6724〜6746 行）。この 2 つは型が違い、複製されません。`Seq` の `step` は普通の関数型なので、`Type::can_capture`（`src/check.rs` の 1344 行の `_ => true`）が捕捉を許し、捕捉した関数値の複製が `step` を複製します。

- 同じ原因のほかの形: 列を作る 8 つの関数（「影響」の行）のどれで作っても同じです。`Seq.once` と `Seq.defer` はボックスを使わないので、正しく動きます。次の使い方は、どれも列を捕捉した関数値を複製します。`items` は `Seq.unfold` の列、`total` は上の関数です。

| 使い方 | native `-O0` | native `-O3`（既定） | `--backend fast` | wasm32 `-O0`・`-O3` |
| --- | --- | --- | --- | --- |
| 2 回呼び出す（列を作る 8 つの関数すべて） | SIGSEGV | SIGTRAP | SIGSEGV | トラップ |
| 呼び出さずに複製する（`let f = \() -> total items` の後の `let g = f` と `(f, g)`） | SIGSEGV | SIGSEGV | SIGSEGV | トラップ |
| 関数値を持つレコードを複製する | SIGSEGV | SIGSEGV | SIGSEGV | トラップ |
| ライブラリのコールバックにする（`Array.map (\x -> total items * x) xs`） | SIGSEGV | SIGSEGV | SIGSEGV | トラップ |
| 列を先に渡した部分適用 `let add = add_total items` を 2 回使う | SIGSEGV | SIGTRAP | SIGSEGV | トラップ |
| ループの中で 1 回だけ呼び出す | SIGSEGV | SIGTRAP | SIGSEGV | トラップ |
| 配列に入れた関数値を `for f in fs` で 1 回ずつ呼び出す | SIGSEGV | SIGTRAP | SIGSEGV | トラップ |

2 回呼び出す形の wasm32 のトラップは、`function signature mismatch` です。関数値を 1 回だけ呼び出し、それが最後の使用になる形は、環境がムーブされるので正しく動きます。

  - **1 回しか実行しない `IO` の本体**も落ちます。`Rc`・`Arc`（`Channel` を含む）・`Drop` を実装した値のどれかを扱うプログラムでは、最後の呼び出しも環境を複製するからです（01 章の「匿名関数と捕捉」）。次のプログラムは、`Channel` の 3 行がなければ `0 1 2 3 end` を出力しますが、このままでは既定で SIGTRAP、`-O0` で SIGSEGV になります。

```text
def show :: own Seq<i64> -> IO<unit> = \items -> IO {
    for x in items do
        do! IO.print $"{x} "
    do! IO.puts "end"
}

def main :: unit -> i32 = \() ->
    do! show (Seq.unfold (\n -> if n < 4 then Maybe.Some (n, n + 1) else Maybe.None) 0)
    let done = Channel.make 1
    Channel.send (ref done) 7
    do! IO.puts $"{Channel.recv (ref done) |> Maybe.or 0}"
    0
```

  - 利用者のビルダーの `for` の本体に `yield! tail`（`tail` は外側の `Seq.unfold` の列）を書くと、`For` が本体を 2 回以上呼び出すので、SIGSEGV になります。

- **tzroutine のスタックの見積もりの漏れ**: `src/llvm_tzroutine_stack.rs` は、`@tz.closure.drop` と `@tz.closure.clone` が呼び出す関数として、名前が `@tz.env.drop.`・`@tz.env.clone.` で始まるものだけを集めます（1495〜1498 行）。`Seq` のボックスを破棄する `@tz.seq.drop.*` は入っていません。入れ子の列の破棄は再帰しますが、見積もりは有界と判定します。

```text
def nested :: i64 -> Seq<i64> = \depth ->
    let mut items = Seq.once 1i64
    for _ in 0 ..< depth do items = Seq.map (\x -> x + 1) items
    items

def drop_it :: own Seq<i64> -> unit = \_ -> ()

def main :: Array<string> -> i32 = \args ->
    tzroutine { drop_it (nested (3000 + args.length)) }
    0
```

このプログラムは、既定・`-O0`・`--backend fast` で `trap: stack overflow` を出力して SIGABRT で終わります。`-O0` の LLVM IR は、39,040 バイトのスタックを要求しています（`@tsuzuri_tz_spawn_sized(…, i64 39040)`）。環境変数 `TSUZURI_TZROUTINE_STACK_KIB=1024` を付けると、正しく終わります。`docs/architecture/05-llvm-wasm-and-abi.md` の「`tzroutine` の静的コールグラフスタック上限解析とサイズクラス別スタックプール（PM13）」は、「再帰 SCC（直接・相互・クロージャ環境解放経由を含む）」に届く tzroutine を、既定の 1 MiB のスタックで動かすと書いています。
下の手順 1 で足す複製の関数も、同じ一覧に入れないと、同じ漏れになります。

- 見つけ方: 関数値の環境とディスクリプタを Lean 4 で書き、「捕捉できる値は、何回でも複製できる」を証明しようとして、`Seq.__state` のボックスで反例になりました。直した規則では、すべての値で証明できます。モデルは [GC77-appendix-model.md](GC77-appendix-model.md) にあります。スタックの見積もりの漏れは、`closure.ll` を読む処理をソースで調べて見つけました。

## 進め方

1. `src/llvm/emitter_builtins.rs` の `sequence_state` で、`@tz.seq.drop.{key}` と並べて `ptr @tz.seq.clone.{key}(ptr %env)` を出力し、288 行の `clone` の null をこの関数に変えます。中身は、`src/llvm.rs` の `closure_wrappers` が出力する `@tz.env.clone.*`（6801〜6825 行）と同じ手順です。
   - `@tz.alloc` で新しいボックスを確保し、`step`・`env`・`state` の 3 つを読み、それぞれ `clone_value` で複製して新しいボックスに書き、新しいボックスを返します。元のボックスは変えません。
   - `state` が別の列のとき（`Seq.map` の上の `Seq.map` など）は、`clone_value` が内側のボックスも複製します。
   - `clone_value` は、`Drop` 型と `Owned.function` を渡されると `Drop types and owned functions are never cloned` でパニックします。複製の関数は列を作るたびに出力されるので、`Capture` の検査がないと、そのような状態の列を `for` で読むだけの、今は正しく動くプログラムもコンパイルできなくなります。GC79 を先にマージするのはこのためです。
   - この修正を試したコンパイラでは、8 つの作り方の 2 回の呼び出しと、表の残りの 6 つの使い方のすべてが、native・`--backend fast`・wasm32 で正しい値を返しました（要素数 0〜3）。要素が `string` の `Seq.map` の重なり、途中まで読んだ列の捕捉、`break` で抜ける読み出しも含めて、AddressSanitizer の報告も、終了時に残るヒープもありません。
   - `Seq` を捕捉できない型にする案は採りません。`IO` の本体で引数の列を読む形など、仕様が認めていて今は正しく動くプログラムまで `E1005` になるからです。

2. `src/llvm_tzroutine_stack.rs` の 1495〜1498 行で、`@tz.seq.drop.` で始まる名前を `env_drops` に、`@tz.seq.clone.` で始まる名前を `env_clones` に入れます。ファイルの先頭と 1478 行のコメントも直します。列を使うプログラムでは、関数値を破棄する tzroutine が 1 MiB のスタックに戻ることがあります。関数値を捕捉した関数値があるプログラムと同じ扱いです。

3. 回帰テストを `tests/iteration_protocol.rs` に足します。`run_native_and_wasm` に渡す `test` のブロックで書くと、native と wasm32 の `-O0`・`-O3` で実行されます。
   - 8 つの作り方で、列を捕捉した関数値を 2 回呼び出した結果
   - 上の表の残りの 6 つの使い方と、`Arc` を扱うプログラムで、列を読む関数値を 1 回だけ呼び出す形
   - 要素が `string` の `Seq.map` の上の `Seq.map` を捕捉して 2 回呼び出し、`Alloc.since` の `allocs` と `frees` が等しいこと
   - `llvm::emit_target` の IR で、`@tz.desc.seq_state.` で始まるディスクリプタの `clone` が null でないこと
   - スタックの見積もりは、`src/llvm_tzroutine_stack.rs` の単体テストに、`@tz.seq.drop.*` が自分を呼び出す IR が有界と判定されない場合を足します。

4. `docs/architecture/03-frontend-and-types.md` の「遅延反復（Seq）」に、ボックスの `clone` が 3 つの値を複製することを書きます。`docs/architecture/04-ownership-and-lowering.md` の「関数値の表現（PM02）」には、`drop` を持ち `clone` が null の関数値は、型の規則で複製されないものだけであることを書きます。その後で `node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

5. 列を複製しないプログラムの確保の回数は変わりません。既存の `pr71_phase4_state_machine_seq_constant_allocs_and_collection_iterators` が、`Seq.unfold`・`Seq.map`・`Seq.filter` のパイプラインの確保が要素数によらず 4 回以下であることを確かめます。修正を当てた複製では、`suite_concurrency`（162 件）、`suite_ownership`（487 件）、`suite_stdlib` の `iteration_protocol::`・`std_*::`、`suite_codegen` の `call_specialization::`・`closure_representation::`・`drop_plan::`、`tests/features.mjs` の `iteration_protocol`・`value_layout` が通りました。

## 受け入れ条件

- [x] `Main.tz` を `tsuzuri run` の既定・`-O0`・`-O1`・`-O2`・`--backend fast` で実行すると、`first 42` と `second 420` を出力して終了コード 0 で終わる。
- [x] 「現状」の 2 つ目のプログラムが、既定と `-O0` で `5 5` を出力する。
- [x] `Channel` を使うプログラムが、既定と `-O0` で `0 1 2 3 end` と `7` を出力する。
- [x] 8 つの作り方と、表のすべての使い方のテストが、native と wasm32 の `-O0`・`-O3` で通る（`cargo nextest run --locked --test suite_stdlib iteration_protocol::`）。
- [x] 入れ子の列を破棄する tzroutine のプログラムが、`TSUZURI_TZROUTINE_STACK_KIB` を付けずに、既定と `-O0` で終了コード 0 で終わる。`-O0` の LLVM IR で、`main` がこの tzroutine を `@tsuzuri_tz_go` で起動する。
- [x] 既存の `pr71_phase4_state_machine_seq_constant_allocs_and_collection_iterators` と `cargo nextest run --locked --test suite_concurrency`、`cargo test --locked --lib tzroutine_stack::` が通る（4 件以上が実行される）。

## 対象外

- `Rc`・`Drop` 型などを状態に持つ列を `E1005` で拒否すること。GC79 で直す。
- 列を捕捉した関数値の複製を減らすこと。複製する時点は PR65 の規則のままにする。

## 実装と検証（2026-12-24）

### 変更ファイル
- `src/llvm/emitter_builtins.rs`: `sequence_state` で `@tz.seq.clone.{key}`（`@tz.alloc` で新ボックスを確保し、`step`・`env`・`state` の 3 要素を `clone_value` で複製）を出力し、`@tz.desc.seq_state.{key}` の `clone` スロットを `ptr null` から `ptr {clone_sym}` に変更。
- `src/llvm_tzroutine_stack.rs`: `@tz.seq.drop.` を `env_drops`、`@tz.seq.clone.` を `env_clones` に追加し、コメントを更新。再帰的 `@tz.seq.drop.*` が有界判定されない単体テスト `recursive_seq_drop_is_not_bounded` を追加。
- `tests/iteration_protocol.rs`: `gc77_captured_seq_closure_clone_and_stack_bound` を追加（8 つの生成関数 × 2 回呼び出し、複製・レコード保持・コールバック・部分適用・ループ内呼び出し・配列経由の各パターン、`string` の入れ子 `Seq.map` 2 回呼び出しでの `allocs == frees`、`Arc`/`Channel` 併用時の単回呼び出しを native/wasm32 `-O0`/`-O3` で実行。さらに `@tz.desc.seq_state.*` の非 null `clone` スロットと、入れ子 `Seq.map` 破棄 tzroutine の `@tsuzuri_tz_go` 選択を IR で検証）。
- `docs/architecture/03-frontend-and-types.md`: `### 遅延反復（Seq）` に `@tz.seq.clone.*` と `llvm_tzroutine_stack.rs` の追跡を追記。
- `docs/architecture/04-ownership-and-lowering.md`: `### 関数値の表現（PM02）` に、`clone` が null で `drop` を持つ関数値は型の規則で複製されないものに限られることを追記。

### 実行コマンドと結果
- 再現確認（パッチ前）: `./target/debug/tsuzuri run target/scratch/gc77/Main.tz` → `error[E2005]: program terminated with signal: 5 (SIGTRAP)`（不具合再現）。
- `cargo fmt --all -- --check` → 終了コード 0。
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings` → 終了コード 0（警告なし）。
- `node scripts/slot.mjs -- cargo test --locked --lib tzroutine_stack::` → `5 passed; 0 failed`（終了コード 0）。
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib iteration_protocol` → `17 tests run: 17 passed, 373 skipped`（終了コード 0）。
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_concurrency` → `162 tests run: 162 passed, 0 skipped`（終了コード 0）。
- CLI 受け入れ確認（`./target/debug/tsuzuri run`）:
  - `Main.tz`（既定・`-O0`・`-O1`・`-O2`・`--backend fast`）→ いずれも `first 42` / `second 420`（終了コード 0）。
  - 2 つ目の `IO` プログラム（既定・`-O0`）→ いずれも `5 5`。
  - `Channel` プログラム（既定・`-O0`）→ いずれも `0 1 2 3 end` / `7`。
  - 入れ子 `Seq.map` 破棄の `tzroutine` プログラム（`env -u TSUZURI_TZROUTINE_STACK_KIB`、既定・`-O0`）→ いずれも終了コード 0。

### 備考・申し送り
- テスト 3（入れ子 `string` `Seq.map`）は、同一プログラム内に `Arc`/`Channel` を含むテスト 4 が存在すると PR65 の `io_direct::watches` によりクロージャが最終呼び出し時も複製され関数終了時に解放されるため、`nested_string_counts ()` ヘルパー関数でラップして `Alloc.since` の前にクロージャを破棄させ `allocs == frees`（11 == 11）を確認。
- `node scripts/gen-docs.mjs`・`node scripts/repo-kb.mjs build`・`docs/architecture.md`・`_features/README.md` の統合更新は batch-train 統合フェーズへ先送り。
