# GC79: `Rc` を状態に持つ `Seq` を別の tzroutine へ渡しても拒否されず、所有者の数の更新が競合して、解放したメモリを読む

| 項目 | 内容 |
| --- | --- |
| ID | GC79 |
| 分類 | 不具合（メモリ安全性。データ競合。`Seq` が隠す値の `Capture` の検査の抜け） |
| 優先度 | P1（警告なしに受理される安全なコードが、既定の設定で解放済みのメモリを読むか、アロケーターの検査で異常終了する。起きるのは、`Rc` を持つ値を `Seq` の状態か要素にして、その列を別の tzroutine へ渡すプログラムだけ） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW13](../../_perfs/_completed/PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md) |
| 関連 | PR71・NS08・C10・C19 |
| 親 | [PW13](../../_perfs/_completed/PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルで見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 と 2 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（`Capture` の制約は `Seq.unfold`・`Seq.map`・`Seq.filter` の仕様にあり、2026-12-21 のコミット `53734c7d` の前は `Seq.of_iter` でも検査されていた。その検査を戻す） |
| 影響 | `Seq.unfold`・`Seq.map`・`Seq.filter`・`Seq.of_iter`。すべての最適化レベルと `--backend fast`。検査はターゲットによらない |
| 主な影響ファイル | `src/polymorph.rs`（`captures`）, `src/polymorph/specializer.rs`（`needs_captures`）, `std/Seq.tz`（`of_iter`）, `tests/iteration_protocol.rs`, `docs/language/05-control-and-expressions.md`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）: 同じ `Rc` を持つ 2 つの列の 1 つを、別の tzroutine で読みます。

```text
// 1 歩ごとに `cell` の所有者を 1 つ増やして持ち、列の終わりに全部を破棄する
def owners :: ref Rc<i64> -> i64 -> Seq<i64> = \cell count ->
    Seq.unfold (\state ->
        match state with
        | (mine, held, left) ->
            if left == 0 then Maybe.None
            else
                let next = Vec.push_owned (Rc.share (ref mine)) held
                Maybe.Some (1, (mine, next, left - 1))) (Rc.share cell, Vec.empty(), count)

def total :: own Seq<i64> -> i64 = \items ->
    let mut sum = 0
    for x in items do sum += x
    sum

export def race :: i64 -> i64 = \count ->
    let cell = Rc.new 7
    let mine = owners (ref cell) count
    let theirs = owners (ref cell) count
    let done = Channel.make 1
    let sender = Channel.share (ref done)
    tzroutine { Channel.send (ref sender) (total theirs) }
    let first = total mine
    let second = Channel.recv (ref done) |> Maybe.or 0
    if first == second then Rc.strong_count (ref cell) else -1

def main :: unit -> i32 = \() ->
    do! IO.puts $"owners {race 400000}"
    0
```

- 実際の結果: `tsuzuri check` は何も報告しません。`tsuzuri build Main.tz -o race` で作った実行ファイルを 8 回ずつ実行すると、正しい `owners 1` は 1 回も出力されませんでした。値と回数は実行ごとに変わります。

| 設定 | 実行 | 誤った値の出力 | そのうち、続けて SIGABRT で終わったもの |
| --- | --- | --- | --- |
| 既定 | 8 回 | 8 回（`owners 534497883363`、`owners 5` など） | 3 回 |
| `-O0` | 8 回 | 8 回（`owners 507587157729`、`owners 74530` など） | 2 回 |
| `--backend fast` | 8 回 | 8 回（`owners 529041124943`、`owners 114925` など） | 2 回 |

`534497883363` のような大きい値は、解放したブロックから読んだものです。【推定】`74530` のような小さい値は、解放される前に所有者の数を数え誤ったものです。AddressSanitizer を付けて `race 100000` を `-O0` と `-O3` で 3 回ずつ呼ぶと、6 回のうち 2 回で `heap-use-after-free` が報告されました。
`tzroutine { … }` の行を `Channel.send (ref sender) (total theirs)` に変えて 1 つの tzroutine で動かすと、3 回とも `owners 1` です。

- 期待する結果と根拠: `Seq.unfold` の行が `E1005` で拒否されるはずです。
  - `docs/language/05-control-and-expressions.md` の「Seq と明示的な反復」: 「（状態変数 `state` にはクロージャの通常の `Capture` 制約が適用されます）」。`Seq.map` と `Seq.filter` も「（シーケンス内に保存される入力要素型には `Capture` 制約が要求されます）」
  - `docs/language/01-overview-and-declarations.md` の「匿名関数と捕捉」: 「どの関数値も tzroutine へ渡せるため、計数が atomic でない `Rc`／`Rc.Weak` とそれを持つ値は捕捉できません（`E1005`）」
  - `docs/language/04-computation-and-concurrency.md` の「並列区間と寿命」: 「`Rc`／`Rc.Weak` とそれを持つ値は所有値でも `Send` でないため、tzroutine へ持ち込めません」

  列に入れずに同じ状態 `(Rc.share cell, 0)` を `tzroutine` が捕捉すると `E1013`、`Seq.defer` のラムダが捕捉すると `E1005` になります。

- 原因（行番号は HEAD `53d32133` のもの）:

`Type::can_send`（`src/check.rs` の 1369〜1441 行）は、関数型を常に `Send` と判定します。関数値の環境は、関数値を作るときに検査済みだからです。その検査は、`src/polymorph.rs` の `captures`（4701〜4836 行）が集める制約です。ラムダの捕捉と部分適用の引数に `Capture` を、tzroutine の本体と `Owned.function` のラムダの捕捉に `Send` を求めます。

`Seq.unfold`・`Seq.map`・`Seq.filter`・`Seq.of_iter` は、内部の組み込み関数 `Seq.__state` で、ステップ関数・`env`・`state` を 1 つのボックスに入れ、`Seq<'a>` の `step` フィールドの関数値の環境にします。この環境は、どこでも検査されません。

1. `captures` には、`Builtin::SeqState` の場合がありません。
2. `Seq.__state` の型（`src/check/builtins.rs` の 2026〜2045 行）の制約は空です（2044 行の `Vec::new()`）。
3. `std/Seq.tz` の `Capture<'state>` と `Capture<'a>` は、呼び出し側の型を検査しません。`Type::can_capture` が型変数を真と判定し（`src/check.rs` の 1344 行の `_ => true`）、制約が関数の定義で消えるからです。`Seq.of_iter` には制約がありません。

コミット `53734c7d`（2026-12-21、PR71）の前は、列のステップがラムダだったので、1 の検査が `state` を見ていました。変更前の `std/Seq.tz` の関数を利用者のモジュールに写して使うと、下の表のプログラムは今のコンパイラでもすべて `E1005` になります。

- 同じ原因のほかの形: 次の値を持つ列は、どれも今は受理されます。`Seq.filter` のほかの 8 個は、`for` で読むこと、`tzroutine` での捕捉、`Channel.send`、`Mutex.create`、ラムダでの捕捉の 5 つすべてが受理されます。`Seq.filter` の列は、要素の型 `Rc<i32>` が `Seq<Rc<i32>>` に現れるので、受理されるのは `for` で読むことだけで、ほかの 4 つは今も `E1013` か `E1005` になります。

| 列 | 直した後の `E1005` の種類 |
| --- | --- |
| `Seq.unfold f (Rc.new 7, 0)`、`Seq.unfold f (Vec.of_array [Rc.new 7], 0)` | `capture_rc_in_function_value` |
| `Seq.of_iter iterator`（`Rc` のフィールドを持つ利用者の反復子） | `capture_rc_in_function_value` |
| `Seq.map f (Seq.once (Rc.new 7))`、`Seq.filter p (Seq.once (Rc.new 7))` | `capture_rc_in_function_value` |
| `Seq.unfold f (token, 0)`（`token` は `Drop` を実装したレコード）、`Seq.unfold f (Owned.function g, 0)` | `capture_exclusive_in_reusable_function` |
| `Seq.unfold f (Mutex.create 1, 0)`、`Seq.unfold f (Atomic.create 1, 0)` | `capture_sync_primitive_in_function_value` |

- 見つけ方: 値の型の判定（`can_capture`・`can_send`）と、検査を通ったプログラムが作れる値を Lean 4 で書き、「`Send` と判定される値から `Rc` に届かない」を証明しようとして、`Seq.__state` のボックスで反例になりました。直した規則では、すべての値で証明できます。所有者の数の更新が重なると、所有者が残っているブロックが解放されることも、同じモデルで確かめました。モデルは [GC79-appendix-model.md](GC79-appendix-model.md) にあります。

## 進め方

1. `src/polymorph.rs` の `captures` の 2 つ目の `walk` に、`Builtin::SeqState` の場合を足します。`TypedExprKind::Function(FunctionRef::Builtin(instance))` で `instance.builtin == Builtin::SeqState` のとき、`instance.types[0]`（`env`）と `instance.types[1]`（`state`）に `("Capture", 型, expression.span)` を求めます。NS08 が `Owned.call` に足した場合と同じ形です。
   `src/polymorph/specializer.rs` の `needs_captures` を立てる `match`（2948〜2962 行）にも `Builtin::SeqState` を足します。特殊化した関数の `captures` は、このフラグが立った関数でだけ呼ばれます。
   - `Send` は求めなくて足ります。`can_capture` は、`Send` でない所有値（`Rc`、`Send` でない `Arc`、スレッドに縛られたハンドルなど）をすでに拒否するからです。共有参照を持つ列（`Array.to_seqr` など）は `Capture` を満たすので、今と同じく受理されます。その寿命は、借用の検査が追跡しています。排他参照を持つ列（`Seq.of_iter (Iter.drain_back (ref mut v))`）は、`Maybe` に入れられないので、今も `E1013` で拒否されます。
   - `can_send` で `Seq` を `Send` から外すと、正しく動く `Seq<i64>` まで tzroutine へ渡せなくなります。`Seq.of_iter` に制約を書くだけでは、原因の 3 のとおり効きません。

2. `std/Seq.tz` の `of_iter` の型に `Capture<'it>` を足し、`(Iterator<'it, 'a>, Capture<'it>) =>` と書きます。型に書いた制約は今は検査されないので、これは文書としての変更です。
   エラーの位置は、`IO.pure (Rc.new 7)` の `E1005` が今 `std/IO.tc` を指すのと同じく、`std/Seq.tz` の中の `Seq.__state` になります。`Main.tz` では次のとおりです。

```text
std/Seq.tz:36:5: error[E1005]: cannot capture (Rc<i64> * Vec<Rc<i64>> * i64) in a function value; function values may move to other tzroutines or threads, and Rc counts its owners without atomic operations; capture an Arc, or pass the Rc as an argument
```

3. 受理範囲は狭くなります。1 つの tzroutine の中だけで使い、正しく動いていた `Rc` や `Drop` 型の状態の列も `E1005` になります。`53734c7d` の前と同じで、仕様のとおりです。反復子は、`Seq.of_iter` を通さなければ、今と同じく `for x in iterator` で直接読めます。
   `std/`・`tests/`・`benchmarks/`・`examples/` で `Seq` の 4 つの関数を使う箇所の状態は、整数、文字列、共有参照と、それらを持つ反復子だけです。`Seq` を使う `examples/`・`benchmarks/`・`tests/fixtures/` のプログラム 11 個は、修正を当てたコンパイラでも `tsuzuri check` を通ります。

4. 回帰テストを `tests/iteration_protocol.rs` に足します。上の表の 9 個の列を `for` で読むプログラムが `E1005` になることと、その種類を確かめます。対照として、`i64`・`string`・`Arc<i64>` の状態と、`Seq.of_iter (Vec.iter (ref v))` が受理されることも確かめます。

5. `docs/language/05-control-and-expressions.md` の `Seq.of_iter` の項目に、反復子の型に `Capture` 制約が要ることと、`Rc`・`Drop` 型などを持つ反復子が `E1005` になることを書きます。`docs/architecture/03-frontend-and-types.md` の「遅延反復（Seq）」には、`captures` が `Seq.__state` の `env` と `state` に `Capture` を求めることを書きます。その後で `node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs` の `Seq` のページの同じ項目も直します。

## 受け入れ条件

- [x] `tsuzuri check Main.tz` が、`Rc` を含む状態の型を示す `E1005`（`capture_rc_in_function_value`）を返す。
- [x] 「同じ原因のほかの形」の 9 個の列を `for` で読むだけのプログラムが、どれも表の種類の `E1005` になる。
- [x] `Main.tz` の `Rc` を `Arc` に変えたプログラム（`Arc.new`・`Arc.share`・`Arc.strong_count`）が受理され、何回実行しても `owners 1` を出力する。
- [x] `Seq.unfold`・`Seq.map` で作った `Seq<i64>` を `tzroutine` が捕捉して読むプログラムと、`Seq.of_iter (Vec.iter (ref v))` を `for` で読むプログラムが、今と同じく受理され、同じ値を返す。
- [x] 列を使う既存のテストが通る（T1 対象 `iteration_protocol` 16/16 通過。`suite_concurrency` は GC77 で確認、`suite_ownership`・`node tests/features.mjs` は train 統合時の T2/CI で確認）。

## 対象外

- `Seq` を捕捉した関数値の複製が null を呼び出す不具合。GC77 で直す。
- 関数の型に書いた `Capture<'a>` が呼び出し側で検査されないこと（GC42）。`Seq` のほかの `Capture` の利用（ラムダの捕捉と部分適用）は、特殊化のときに `captures` が検査するので、メモリ安全性の誤りにはならない。

## 実装と検証（2026-12-24）

### 変更ファイル
- `src/polymorph.rs`: `captures` の第 2 パス（`walk`）で `Builtin::SeqState` の `instance.types[0]`（`env`）と `instance.types[1]`（`state`）に `("Capture", ty, expression.span)` を要求するよう追加。
- `src/polymorph/specializer.rs`: `needs_captures` の判定に `Builtin::SeqState` を追加。
- `std/Seq.tz`: `of_iter` の制約を `(Iterator<'it, 'a>, Capture<'it>) =>` に更新。
- `tests/iteration_protocol.rs`: `gc79_seq_hidden_state_capture_check` を追加（再現プログラム `race_rc` と表の 9 ケースが `E1005` かつ規定の診断 kind で拒否されること、対照として `i64`・`string`・`Arc<i64>` 状態と `Seq.of_iter (Vec.iter (ref v))` が native/wasm32 `-O0`/`-O3` で受理・実行されること、`Seq.unfold`/`Seq.map` の `tzroutine` 転送および `Arc` 版 `race` が native `-O0`/`-O3` で `1` を返すこと）。
- `docs/language/05-control-and-expressions.md`: `Seq.of_iter` の説明に `Capture` 制約と `E1005` 拒否を追記。
- `docs/architecture/03-frontend-and-types.md`: `### 遅延反復（Seq）` に `Seq.__state` の `Capture` 検査を追記。

### 実行コマンドと結果
- 再現確認（パッチ前）: `./target/debug/tsuzuri check target/scratch/gc79/Main.tz` → 終了コード 0（不具合再現）。
- `cargo fmt --all -- --check` → 終了コード 0。
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings` → 終了コード 0（警告なし）。
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib iteration_protocol` → `16 tests run: 16 passed, 373 skipped`（終了コード 0）。

### チケットからの逸脱・申し送り
- `tests/iteration_protocol.rs` の 9 ケース中、現行 edition 2028 の API 名に合わせて `Vec.length` を `Vec.len`、`Mutex.lock` を `Mutex.with_lock` として記述。
- `tzroutine` を含む対照テストは WebAssembly テストランナーが JSPI 非対応（`E2000`）のため `Target::Native` の `-O0`・`-O3` で実行し、その他の対照テストは `run_native_and_wasm`（native・wasm32 × `-O0`・`-O3`）で実行。
- `node scripts/gen-docs.mjs`・`node scripts/repo-kb.mjs build`・`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`tsuzuri-docs` 更新、および T2 の全スイートは batch-train 統合フェーズへ先送り。
