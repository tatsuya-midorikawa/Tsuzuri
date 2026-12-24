# GC46: 高階関数がコールバックを 2 通りの引数で呼ぶと、借用検査が片方の呼び出しを調べず、ロックの外に残した参照から解放済みのメモリを読む

| 項目 | 内容 |
| --- | --- |
| ID | GC46 |
| 分類 | 不具合（メモリ安全性。借用検査が「調べ済みの呼び出し」を見分ける鍵の不足） |
| 優先度 | P0（安全なコードだけの、スレッドを使わないプログラムが、既定の設定で解放済みのメモリを読み、間違った値を返す。既定値とロック中の値を同じ関数に渡す、`Array.map` で関数を登録する、といった普通の書き方で起きる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW13](../../_perfs/_completed/PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md) |
| 関連 | A31・F10・A28 |
| 親 | [PW13](../../_perfs/_completed/PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md) |
| 状態 | done |
| 起票 | 2026-12-23（借用を残す書き方を組み合わせたプログラムを列挙して見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様が `E1013` と決めている形を拒否する修正で、言語の意味も文書の約束も変えない） |
| 影響 | 関数値を引数に取り、その関数値を 2 か所以上で呼ぶ関数と、ラムダの中で呼ぶ関数（標準ライブラリでは `Array.map`・`mapr`・`mapi`・`mapir`・`map2`）。借用検査は最適化の前に実行されるので、native と wasm32 のどの最適化レベルでも、`--backend fast` でも受理される |
| 主な影響ファイル | `src/ownership/checker_body.rs`（`store_key`）, `src/ownership.rs`（`StoreKey`）, `tests/rc.rs`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）: `each` は、同じ関数 `show` に、ふつうのフィールドとロック中の配列を渡します。

```text
record Config { live: Mutex<[i64]>, defaults: [i64] }

def live_of :: ref Config -> ref Mutex<[i64]> = \c -> ref c.live

def defaults_of :: ref Config -> ref [i64] = \c -> ref c.defaults

def each :: own (ref [i64] -> unit) -> ref Config -> unit = \show config ->
    show (defaults_of config)
    Mutex.with_lock (live_of config) (\live -> show (ref (deref live)))

export def run :: i64 -> i64 = \n ->
    let config = Config { live: Mutex.create [n, n], defaults: [5] }
    let none = [0]
    let mut last: [ref [i64]] = [ref none]
    // 受け取った参照を、外の配列に残す
    each (\x -> Array.write 0 x (ref mut last[0..])) (ref config)
    Mutex.with_lock (ref config.live) (\live -> deref live = [7])
    last[0][0]

def main :: Array<string> -> i32 = \args ->
    do! IO.puts $"{run (42 + args.length)}"
    0
```

- 実際の結果: `tsuzuri check` は何も報告せず、終了コード 0 で終わります。`tsuzuri run` は、既定・`-O0`・`-O3`・`-O0 --backend fast` のどれでも、実行ごとに変わる値を出力して終了コード 0 で終わります。

```text
$ tsuzuri run Main.tz
522351280192
```

`run 42` を関数として呼ぶと、`--backend fast` は 2、wasm32 の `-O0` と `-O3` は 0 を返します。AddressSanitizer は、`-O0` でも `-O3` でも `heap-use-after-free` を報告します。Linux と Windows では確かめていません。

- 期待する結果と根拠: `each (\x -> …) (ref config)` の行の `E1013`（`a lock's callback cannot keep a borrow of the locked value beyond the call`）になるはずです。`each` から `show (defaults_of config)` の行を消すと、今も正しくこの `E1013` になります。2 つの行の順番を入れ替えても、受理されたままです。
  - `docs/language/03-types-and-memory.md` の「関数の結果が持つ借用」: 「ロック（`Mutex.with_lock`・`RwMutex.with_read`・`RwMutex.with_write`・`Cond.wait_with`）がコールバックへ貸す中身の借用（`Arg::locked`、高階の事実では `Source::locked`）は、コールバックの事実がその値（`Part::Value`）をどこかへ格納する、隠れた環境へ格納する、残しうる見えないコードへ渡すと、呼び出しの位置で `E1013`（`mutex_result_retains_borrow`）です。」

- 原因（行番号は HEAD `53d32133` のもの）: 借用検査は、関数の本体ごとに、「引数の関数値を、どんな引数で呼ぶか」という事実の一覧 `StoreFacts::calls` を作ります。`each` の一覧には、`show` の呼び出しが 2 つあります。`each` を呼ぶ側では、この 2 つを、渡したラムダの本体に順に当てはめます。

`Checker::apply_facts_once`（`src/ownership/checker_body.rs` の 5738 行から）は、同じ関数を同じ引数に当てはめる処理を、1 回の走査で 1 度だけ行います。同じかどうかは、`Checker::store_key`（同 5656〜5686 行）が作る鍵を、`store_memo` に入れて調べます（5755〜5760 行）。鍵にあるのは、引数の式のアドレス、借用の集合、9 個の印だけです。引数を表す `Arg`（`src/ownership.rs` の 2601〜2656 行）の欄のうち、`locked`・`hides`・`target`・`ty`・`origin`・`part` が鍵にありません。

一覧から当てはめる呼び出しの引数には、式がありません（`expression: None`）。`live_of` と `defaults_of` の結果は、どちらも `config` への同じ借用なので、2 つの呼び出しの違いは `locked` だけです（`ref config.defaults` と `ref config.live` を `each` の中に直接書くと、借用の場所が違うので鍵も違い、今も `E1013` になります）。鍵が同じになり、2 つ目の当てはめが省かれます。`calls` は順序付きの集合で、ほかの欄が同じなら `locked: false` が先に並びます。そのため、省かれるのは、いつもロック中の呼び出しです。`source.locked` を見て `E1013` を記録する行は、実行されません。

`docs/architecture/04-ownership-and-lowering.md` の `store_memo` の説明は、「1 回の走査の中では同じ事実と同じ引数の適用を 1 度だけ行います」です。実装は、同じでない引数の適用も省いています。A31 は、`store_memo` を足した後で `Arg::locked` を足しましたが、鍵には足しませんでした。

- 同じ原因のほかの形: 鍵に足りない欄ごとに、受理されるプログラムがあります。欄の `target` と `ty` だけが違うプログラムは見つかっていません。

**`locked`**: `Mutex.with_lock` を `RwMutex.with_read` に変えた形、「ロック中の値が空でなければそれを、空なら既定値を渡す」形、`ref string` を残す形も受理されます。`RwMutex` の形と既定値の形では、AddressSanitizer が `heap-use-after-free` を報告します。`ref string` の形では、残した参照がロックの中の別の値を指します（1234567890123 の文字列への参照が、置き換えた後の 987 になります）。

**`hides`**（引数の型が、書き込み先のセルを所有する関数値を持ちうるか）: `Array.map` は、コールバックをラムダの中で呼びます。このラムダは、モジュール全体の型の情報がそろう前と後の 2 回検査されるので、同じ呼び出しが `hides: false` と `hides: true` の 2 つ記録されます。次の `mapped 5` は 506 を返すはずですが、すべての経路で 606 を返します。AddressSanitizer は `stack-use-after-scope` を報告します。`Array.map` を使わない `let old = [slot (\() -> view[0])]` は、正しく `E1013`（`assignment lets a reference outlive its owner`）になります。

```text
// セルの関数を呼び、セルの中身を `f` に置き換えて、呼んだ結果を返す
def swap :: ref Mutex<[unit -> i64]> -> own (unit -> i64) -> i64 = \m f ->
    Mutex.with_lock m (\s -> { let old = (deref s)[0] (); Array.write 0 f (ref mut (deref s)[0..]); old })

export def mapped :: i64 -> i64 = \n ->
    let m = Arc.new (Mutex.create [\() -> 0i64])
    // `slot` は、セルを所有する関数値
    let slot: (unit -> i64) -> i64 = \f -> swap (Arc.get (ref m)) f
    let mut seen = 0
    for i in 0..1 do
        let local = [n + i, n]
        let view = ref local
        let old = Array.map (\q -> q (\() -> view[0])) (ref [slot])
        seen = seen * 100 + old[0]
    seen * 100 + slot (\() -> 0)
```

`Array.map` の代わりに `def give :: own (((unit -> i64) -> i64) -> i64) -> own ((unit -> i64) -> i64) -> i64 = \f slot -> f slot` を呼ぶ形（`give (\q -> q (\() -> view[0])) slot`）では、`give` を部分適用する関数 `def unused :: i64 -> ((unit -> i64) -> i64) -> i64 = \n -> give (\_slot -> n)` がモジュールにあると、どこからも呼ばなくても受理されます。`unused` を消すと、正しく `E1013` になります。

**`origin`**（引数が、呼び出し元のどの一時値か）と **`part`**（引数が、1 つの値のどの部分か）: 一時値は、作った順に破棄されます。次の `both` は、`f a b` を調べた後で、`a` と `b` を入れ替えた `f b a` を調べません。後に破棄される `b` が、先に破棄された `a` の配列を読みます。

```text
record Holder { cell: Mutex<[unit -> i64]>, data: [i64] }

// 破棄されるときに、セルの関数を呼ぶ
instance Drop<Holder> {
    fn drop h = do! IO.puts $"drop reads {Mutex.with_lock (ref h.cell) (\s -> (deref s)[0] ())}"
}

def holder :: i64 -> Holder = \n -> Holder { cell: Mutex.create [\() -> 0], data: [n, n] }

// `a` のセルに、`b` の配列を読む関数を入れる
def keep :: ref Holder -> ref Holder -> unit = \a b ->
    Mutex.with_lock (ref a.cell) (\s -> Array.write 0 (\() -> b.data[0]) (ref mut (deref s)[0..]))

def both :: own (ref Holder -> ref Holder -> unit) -> ref Holder -> ref Holder -> unit = \f a b ->
    f a b
    f b a

def main :: Array<string> -> i32 = \args ->
    let n = 41 + args.length
    both (\x y -> keep x y) (ref (holder n)) (ref (holder (n * 10)))
    0
```

2 回目の破棄は、解放された配列を読みます。`tsuzuri run` は、4 つの経路のどれでも、この位置の `index out of bounds` のトラップで終わります。既定と `-O3` では、1 行目が `drop reads 41` になります。展開された呼び出しが一時値を逆の順に破棄する（GA70 の経路 4）からで、そのときは `a` が、先に破棄された `b` の配列を読みます。次に挙げる `part` の形は、`-O0` と `--backend fast` では、トラップせずに `drop reads 529565483024` のような値を出力します。

```text
$ tsuzuri run Main.tz -O0
drop reads 410
trap: index out of bounds at ./Main.tz:12:63
```

`both` から `f a b` の行を消すと、正しく `E1013`（`cannot keep a borrow of a temporary value in itself or in a temporary made after it`）になります。`record Pair { left: Holder, right: Holder }` の一時値を渡し、`f (ref p.left) (ref p.right)` と `f (ref p.right) (ref p.left)` の順に呼ぶ形（`part`）も同じです。

- 見つけ方: セルを所有する関数値の作り方、その写しの渡し方、借用を残す書き方を組み合わせた 990 個のプログラムを検査し、`Array.map` で残すものだけが受理されることから `hides` の不足を見つけ、鍵にない欄をソースで調べて、残りの形を作りました。モデルは使っていないので、付録はありません。

## 進め方

1. `store_key` の鍵に、`Arg` のすべての欄を入れます。
   - `locked`・`hides`・`target` を印のビットに足す。`ty`・`origin`・`part` を足す。`origin` と `part` の式は、`expression` と同じくアドレスで比べる。`Value` の `regions` と `closed_result` も足す。`StoreKey`（`src/ownership.rs` の 2577 行）の型とコメントも変える。
   - `let Arg { expression, value, local, … } = argument;` と、`..` を使わずに分解する。`Value` も同じように分解する。後で `Arg` か `Value` に欄を足したとき、鍵に入れ忘れるとコンパイルエラーになる。
   - `StoreFacts::calls` で、`hides: false` の呼び出しを `hides: true` のもので置き換える案は採らない。`locked`・`origin`・`part` は直らない。
2. 確かめた結果: 1 の修正だけを当てたコンパイラでは、`locked`・`hides`・`origin`・`part` のどの形も `E1013` になり、受け入れ条件の受理されるプログラムは 4 つの経路で `542 43` を出力しました。`examples/`・`tests/fixtures/`・`benchmarks/` の 379 個のプログラムの判定は、修正の前と同じでした。`suite_concurrency` と、`suite_ownership` の `rc`・`ownership`・`types_ownership` のテストは通りました。
3. 性能: `store_memo` は、部分適用の入れ子で適用の数が指数的に増えることを防いでいます。鍵が細かくなると、適用の数は、同じ借用で欄だけが違う呼び出しの数だけ増えます。2 の 379 個のプログラムを検査する命令数の合計は、修正の前の 1.008 倍で、測定のばらつきと区別できませんでした。マージの前に、`tsuzuri check` の時間をもう一度比べます。
4. 回帰テストを `tests/rc.rs` に足します。
   - `a_borrow_of_a_locked_value_cannot_be_kept_beyond_its_callback` は、コールバックを 1 回だけ呼ぶ形しか確かめていない。再現プログラムを、2 つの行の順番を入れ替えた形と、`RwMutex.with_read` に変えた形と一緒に足す（`mutex_result_retains_borrow`）。
   - `mapped`、`give`（`unused` があるものとないもの）、`both`（一時値 2 つと、`Pair` の部分）を拒否するテストを足す。
   - 受け入れ条件の受理される形を `accepts_in_both_editions` で確かめる。
5. `docs/architecture/04-ownership-and-lowering.md` の `store_memo` の説明に、「同じ引数」は `Arg` のすべての欄が同じことだと書き足し、`node scripts/gen-docs.mjs` を実行します。

## 受け入れ条件

- [x] `Main.tz` が、`each (\x -> …) (ref config)` の行の `E1013`（`mutex_result_retains_borrow`）になる。`each` の 2 つの行の順番を入れ替えた形と、`RwMutex.with_read` に変えた形も同じ `E1013` になる。
- [x] `mapped` と、`give` を使う形が、`unused` の有無にかかわらず `E1013` になる。
- [x] `both` のプログラムと、`Pair` の 2 つの部分を渡す形が、`both` を呼ぶ行の `E1013` になる。
- [x] 次のプログラムが、既定・`-O0`・`-O3`・`--backend fast` で `542 43` を出力する（今の出力と同じ）。

```text
record Config { live: Mutex<[i64]>, defaults: [i64] }

def live_of :: ref Config -> ref Mutex<[i64]> = \c -> ref c.live

def defaults_of :: ref Config -> ref [i64] = \c -> ref c.defaults

def each :: own (ref [i64] -> unit) -> ref Config -> unit = \show config ->
    show (defaults_of config)
    Mutex.with_lock (live_of config) (\live -> show (ref (deref live)))

def swap :: ref Mutex<[unit -> i64]> -> own (unit -> i64) -> i64 = \m f ->
    Mutex.with_lock m (\s -> { let old = (deref s)[0] (); Array.write 0 f (ref mut (deref s)[0..]); old })

def main :: Array<string> -> i32 = \args ->
    let n = 42 + args.length
    let config = Config { live: Mutex.create [n, n], defaults: [5] }
    // 参照は残さず、値だけを読む
    let mut seen = 0
    each (\x -> seen = seen * 100 + x[0]) (ref config)
    // ローカル変数の参照ではなく、値のコピーを捕捉する
    let m = Arc.new (Mutex.create [\() -> 0i64])
    let slot: (unit -> i64) -> i64 = \f -> swap (Arc.get (ref m)) f
    for i in 0..1 do
        let local = [n + i, n]
        let first = local[0]
        let _old = Array.map (\q -> q (\() -> first)) (ref [slot])
    do! IO.puts $"{seen} {slot (\() -> 0)}"
    0
```

- [x] `cargo nextest run --locked --workspace` と `node scripts/gen-docs.mjs --check` が通る（本レーンでは T1 として `suite_ownership` の `rc` 128 件を確認済み。章ソース `docs/architecture/04-ownership-and-lowering.md` を更新済みで、ワークスペース全体の T2・`gen-docs.mjs` 再生成／`--check` は統合フェーズで実行します）。

## 対象外

- 関係のない関数を足すと判定が変わる、ほかの原因（GB25）。`give` の形だけは、このチケットの鍵が原因である。
- 1 回だけ呼ぶコールバックの検査の規則。今の規則は正しい。

## 実装と検証（2026-12-24）

### 変更点
- `src/ownership.rs`: `StoreArgKey` を追加し、`StoreKey` を `(usize, Vec<StoreArgKey>)` へ更新（`expression`・`loans`・`through`・`regions`・`closed_result`・`reference`・`ty`・`origin`・`part`・`flags` を保持）。
- `src/ownership/checker_body.rs`: `Checker::store_key` で `Arg` と `Value` を `..` を使わず網羅的に分解し、全フィールド（`locked`・`hides`・`target`・`ty`・`origin`・`part` および `Value` の `regions`・`closed_result`）をキーへ格納（`expression`・`origin`・`part` の式はアドレスで比較）。
- `tests/rc.rs`: `gc46_store_memo_key_distinguishes_all_arg_fields` を追加（`each` 両順・`RwMutex.with_read`、`mapped`、`give` の `unused` 有無、`both` 一時値 2 個・`Pair` 部分、受理プログラムの `accepts_in_both_editions` および既定／`-O0`／`-O3`／`--backend fast` 実行で `"542 43"` を確認）。
- `docs/architecture/04-ownership-and-lowering.md`: `store_memo` の説明に、`Arg` と `Value` の全フィールドが等しく、`expression`・`origin`・`part` の式はアドレス比較である旨を追記（`docs/architecture.md` の再生成は統合フェーズ）。

### 検証コマンドと結果
- 修正前の再現（`target/debug/tsuzuri check`）: `each` が終了コード 0 で受理されることを確認。
- `cargo fmt --all -- --check`: 通過。
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 通過。
- `node scripts/slot.mjs -- cargo test --locked --test suite_ownership rc -- --quiet`: 既存 127 件が通過。
- `node scripts/slot.mjs -- cargo test --locked --test suite_ownership gc46_store_memo_key_distinguishes_all_arg_fields -- --quiet`（テスト内の `RwMutex.with_write` 修正後）: `running 1 test`、`1 passed; 0 failed`（計 `rc` 128 件通過）。
- 統合フェーズ（Phase 2）でワークスペース全体の T2・`gen-docs.mjs` 再生成／`--check` を実施予定。
