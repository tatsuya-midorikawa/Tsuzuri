# GD24: レコードの関数が、捕捉したセルに書き込む関数を作ってコールバックに渡すと、呼び出しがセルに残した借用が記録されず、解放後の配列を読む

| 項目 | 内容 |
| --- | --- |
| ID | GD24 |
| 分類 | 不具合（メモリ安全性。環境へ書き込む関数値の型を集める走査が、捕捉した値から作った関数を渡す形を数えない） |
| 優先度 | P1（書き込み用の関数をコールバックに渡すレコードで、安全なコードが検査を通り、既定の設定で解放後の使用になる。同じモジュールに、環境へ直接書き込む同じ型の関数値がなければ起きる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 関連 | A31 |
| 親 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様どおりに拒否する修正で、言語の意味も文書の約束も変えない） |
| 影響 | 捕捉した `Mutex` などのセルに書き込む関数を、本体の中で作って、受け取った関数に渡す関数値と、その呼び出し元。検査の誤りなので、native と wasm32 のすべての最適化レベルと `--backend fast` で起きる |
| 主な影響ファイル | `src/ownership/call_facts.rs`（`sink_flags` の `site`）, `tests/mutable_slices.rs`, `docs/language/03-types-and-memory.md`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

再現プログラム（`Main.tz`）です。

```text
record Log { with_writer: ((ref i64 -> unit) -> unit) -> unit }

def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

def zero :: unit -> i64 = \() -> 0

// `price` の借用を持つ関数を `seen` の中に残す
def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \seen price ->
    Mutex.with_lock seen (\slot -> Array.write 0 (\() -> deref price) slot)

// `with_writer` は、`seen` に書き込む関数を作って `use` に渡す
def log_of :: ref Mutex<[unit -> i64]> -> Log = \seen -> Log { with_writer: \use -> use (\price -> keep seen price) }

def main :: unit -> i32 = \() ->
    let mut prices = numbers 10
    let first = ref prices[0]
    let seen = Mutex.create [zero]
    let log = log_of (ref seen)
    log.with_writer (\write -> write first)
    prices = []
    let other = numbers 900
    do! IO.puts $"{Mutex.with_lock (ref seen) (\slot -> slot[0] ())} {other.length}"
    0
```

- 実際の結果: `tsuzuri check` は受理します。`tsuzuri run` は、既定・`-O0`・`-O3`・`--backend fast` のどれでも `900 20` を表示します。`seen` に残った関数は、解放された `prices` の場所に作られた `other` の先頭を読んでいます。
- 期待する結果と根拠: `prices = []` が `E1014` になるはずです。`docs/language/03-types-and-memory.md` の「関数の結果が持つ借用」は、「所有権検査は言語のすべての格納を追跡します。」とし、本体が見えない関数値については、関数値の環境へ書き込む関数値がモジュールにあれば、呼び出しが、引数の借用を関数値の環境にも足すと定めています。
- 対照: 次の 2 つは、同じ `prices = []` の行で、正しく `E1014` になります。
  - `with_writer` を、レコードを使わない名前付き関数 `def with_writer :: ref Mutex<[unit -> i64]> -> ((ref i64 -> unit) -> unit) -> unit` にして、直接呼ぶ。
  - `log_of` の中で、書き込む関数を先に `let w = \(price: ref i64) -> keep seen price` に束縛し、`Log { with_writer: \use -> use w }` とする。
- 原因: `log.with_writer` は本体の見えない関数値です。検査は、その型が「環境へ書き込む関数値の型」の集合（`CallFacts::sink_types`）にあるときだけ、引数の借用を環境の先（`seen`）に足します。この集合に、`with_writer` の型が入りません。
  - 集合を作るのは、`sink_flags`（`src/ownership/call_facts.rs` の 1969 行から）の `site`（2036〜2072 行）です。ラムダの事実に「捕捉した値を、受け取った関数に渡す」という高階の呼び出しがあれば数えますが、渡した値の **型** を通して書き込みが届きうるとき（`Source::target`、2053 行）に限ります。
  - `\price -> keep seen price` の型は関数です。関数の型では `target` が偽になるので、数えられません。
  - コメント（2043〜2047 行）は、数えない理由を「a bound function value is stored into only by its own code, which is a site of its own too, and this value holds it (the holders below)」と書いています。
    これは、捕捉した **関数値** をそのまま渡すときの理由です。ここで捕捉したのはセルで、書き込む関数は、呼び出しの中で作られます。その関数が書き込む `seen` は `with_writer` の環境にあるのに、`with_writer` が捕捉した値に関数はないので、holders の規則（2329〜2341 行）も働きません。
  - 仕様の「捕捉した関数値を渡すだけのものは数えない」も、捕捉した関数値についての文です。

判定は、関係のない関数にも左右されます。どこからも呼ばれない関数 `unused` を足すと、`with_writer` の型が集合に入り、「現状」のプログラムは正しく `E1014` になります。
`unused` は `def unused :: ref Mutex<[unit -> i64]> -> ref i64 -> Log = \seen price -> Log { with_writer: \_use -> keep seen price }` です。

### 同じ原因のほかの形

「現状」のラムダ `use (\price -> keep seen price)` を次のように替えても、受理されて `900 20` を表示します。

- `use (keep seen)`（部分適用）
- 別の関数が作った関数を、`let` に束縛してから渡す形

```text
record Log { with_writer: ((ref i64 -> unit) -> unit) -> unit }

def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

def zero :: unit -> i64 = \() -> 0

// `price` の借用を持つ関数を `seen` の中に残す
def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \seen price ->
    Mutex.with_lock seen (\slot -> Array.write 0 (\() -> deref price) slot)

def writer :: ref Mutex<[unit -> i64]> -> (ref i64 -> unit) = \seen -> (\price -> keep seen price)

// `with_writer` は、`seen` に書き込む関数を作って `use` に渡す
def log_of :: ref Mutex<[unit -> i64]> -> Log = \seen -> Log { with_writer: \use -> { let w = writer seen; use w } }

def main :: unit -> i32 = \() ->
    let mut prices = numbers 10
    let first = ref prices[0]
    let seen = Mutex.create [zero]
    let log = log_of (ref seen)
    log.with_writer (\write -> write first)
    prices = []
    let other = numbers 900
    do! IO.puts $"{Mutex.with_lock (ref seen) (\slot -> slot[0] ())} {other.length}"
    0
```

どの形も、AddressSanitizer を付けて `-O0` と `-O3` でビルドすると `heap-use-after-free` になります。wasm32 の `-O0` と `-O3` では 900 を返します。

### 見つけ方

関数値が関数値を呼ぶプログラムを、ラムダ 4 個まで Lean 4 で列挙しました（18,666 個）。ほかの原因を直した規則でも受理される誤ったプログラムが、ラムダ 3 個で 2 個、4 個で 56 個残りました。モデルが先に示した形を、実際のコンパイラで確かめたものが、このチケットのプログラムです。実際のコンパイラの判定は、比べた 4,342 個すべてで一致しました。
反例の核だけを取り出したモデルと、直した規則の証明は、[GD24-appendix-model.md](GD24-appendix-model.md) にあります。

## 進め方

1. **渡した値が関数値を持ちうるときは、捕捉した値の型も見る**。`site` の高階の呼び出しの条件（2051〜2058 行）を変えます。渡した値ごとに、`source.parameters` のうち番号が束縛した値の数より小さいものについて、次のどちらかなら数えます。
   - `source.target` が真（今と同じ）。
   - 渡した値の型（`Source::ty`。`None` なら、持ちうると見なす）が関数値を持ちえて（`hides_environment(&without_views(ty))`、`src/ownership.rs` の 2719 行）、その捕捉した値の型が `may_reach_store_beside_code`（同じファイルの 2745 行）を満たす。セルか、セルへの参照か、排他参照を捕捉し、それから作った関数を渡す形が、これに当たります。
   - 捕捉した値が関数値だけなら、今と同じく数えません。その関数値が環境へ書き込むなら、型の集合を holders の規則が広げます。
   - コメント（2043〜2047 行）も、この区別に合わせて書き直します。
2. 使わない案と理由です。
   - 高階の呼び出しに渡した式が、ラムダか部分適用のときだけ数える案は、使いません。`let w = writer seen; use w` の形が残ります。
   - 捕捉した値の型だけを見て、渡した値の型を見ない案は、使いません。試したところ、受け入れ条件の最後のプログラム（セルを持つレコードを捕捉し、数の借用だけを渡す `View`）が、`prices = []` の `E1014` で拒否されました。
   - `source.target` の条件を消す案は、使いません。捕捉した値を渡すだけの関数値がすべて数えられます。A31 では、そのために `i64 -> i64` の型が集合に入り、正しいプログラムが拒否されたので、この条件が足されました。
3. 回帰テストを `tests/mutable_slices.rs` に足します。`rejects_at` で「現状」と「同じ原因のほかの形」の 3 つの位置を、`accepts_in_both` で受け入れ条件の正しいプログラムを確かめます。
4. `docs/language/03-types-and-memory.md` の「関数の結果が持つ借用」の「（捕捉した関数値を渡すだけのものは数えない: …）」の後に、「捕捉したセルか排他参照から作った関数を渡すものは数える」と書き足します。`docs/architecture/04-ownership-and-lowering.md` の同じ説明も直し、`node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs` には、この走査の説明がないので変えません。
5. GD21・GD22 も `site` を変えます。1 つずつマージし、後からマージする方で、すべての回帰テストが通ることを確かめます。このチケットは変更が最も小さく、GD22 が使う `sink_types` を正しくするので、最初に入れます。
6. 上の修正を、GD20・GD21・GD22・GD23 の修正と一緒にソースの複製に当てて、次のことを確かめました。
   - 受け入れ条件の誤ったプログラムはどれも、条件に書いた位置のエラーになり、正しいプログラムは受理されます。このチケットの修正だけを有効にしても、結果は同じです。
   - 「見つけ方」の列挙をやり直すと、5 つの修正を合わせた規則は、ラムダ 3 個までの誤ったプログラム 1,126 個と、4 個のものから取り出した 459 個を、すべて拒否します。
   - `examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` 303 個で、判定も診断も変わりません。`tests/` のソースから取り出したプログラム 1,348 個でも、判定は変わりません。診断が変わるのは 1 個だけで、原因は GD20 の修正です。
   - `cargo test --test suite_ownership` の 487 個のテストが通ります（5 つを合わせた修正での結果です。1 つずつでは実行していません）。
   - `tests/fixtures/` と `examples/` の 5 個のプログラムで、`tsuzuri check` が実行する命令数の増加は 1% 未満です。

## 受け入れ条件

- [x] 「現状」のプログラムの `tsuzuri check` が、20 行 5 列（`prices = []`）の `E1014` で失敗する。`unused` を足しても足さなくても、結果が変わらない。
- [x] `use (keep seen)` に替えたプログラムが 20 行 5 列、`let w = writer seen` のプログラムが 22 行 5 列の `E1014` で失敗する。
- [x] 次の正しいプログラムは、今と同じように受理され、`-O0` と `-O3` で正しい値を表示する。
  - 「現状」の `let mut prices` を `let prices` に替え、`prices = []` を消したもの（`10 20`）
  - 次のプログラム（`7 20`）。`with_writer` が渡す関数は、借用ではなく、読んだ値を残す

```text
record Log { with_writer: ((ref i64 -> unit) -> unit) -> unit }

def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

// 借用ではなく、足した値を `sum` に残す
def add :: ref Mutex<[i64]> -> ref i64 -> unit = \sum price ->
    Mutex.with_lock sum (\slot -> Array.write 0 (slot[0] + deref price) slot)

def log_of :: ref Mutex<[i64]> -> Log = \sum -> Log { with_writer: \use -> use (\price -> add sum price) }

def main :: unit -> i32 = \() ->
    let mut prices = numbers 7
    let first = ref prices[0]
    let sum = Mutex.create [0i64]
    let log = log_of (ref sum)
    log.with_writer (\write -> write first)
    prices = []
    let other = numbers 900
    do! IO.puts $"{Mutex.with_lock (ref sum) (\slot -> slot[0])} {other.length}"
    0
```

- [x] 次の正しいプログラムも、今と同じように受理され、`-O0` と `-O3` で `7 20` を表示する。`each` は、`Mutex` を持つ `slots` を捕捉しているが、`use` に渡すのは数の借用だけなので、`hooks` に何も残らない。

```text
record Slots { hooks: Mutex<[unit -> i64]>, names: [i64] }
record View { each: (ref i64 -> unit) -> unit }

def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

def zero :: unit -> i64 = \() -> 0

// `price` の借用を持つ関数を `seen` の中に残す
def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \seen price ->
    Mutex.with_lock seen (\slot -> Array.write 0 (\() -> deref price) slot)

// `each` は、`names` の要素だけを `use` に渡す。`hooks` には届かない
def view :: ref Slots -> View = \slots -> View { each: \use -> use (ref slots.names[0]) }

def main :: unit -> i32 = \() ->
    let mut prices = numbers 10
    let first = ref prices[0]
    let base = numbers 7
    let slots = Slots { hooks: Mutex.create [zero], names: numbers 1 }
    keep (ref slots.hooks) (ref base[0])
    let v = view (ref slots)
    v.each (\name -> { let _sum = deref name + deref first; () })
    prices = []
    let other = numbers 900
    do! IO.puts $"{Mutex.with_lock (ref slots.hooks) (\hooks -> hooks[0] ())} {other.length}"
    0
```

- [ ] `examples/`・`benchmarks/`・`tests/fixtures/` のすべての `Main.tz` で、`tsuzuri check` の終了コードと診断が修正の前後で変わらない。（Phase 2 統合時に確認）
- [ ] `cargo nextest run --locked --test suite_ownership` が通る。（T1 で `mutable_slices` 25 件通過。全件は Phase 2 統合時に確認）

## 対象外

- 本体が見えない関数値が、自分のローカル変数の借用を渡す誤り。GD22 で直す。

## 実装と検証（2026-12-25）

- 実装:
  - `src/ownership/call_facts.rs`: `sink_flags` の `site` で、高階の呼び出しに渡す値の型（`Source::ty`、不明なときは持ちうると見なす）が `hides_environment(&without_views(ty), &types)` を満たし、捕捉した値の型（`bound[*parameter].ty`）が `may_reach_store_beside_code` を満たす場合も `sink` に計上。
  - `docs/language/03-types-and-memory.md`: 「関数の結果が持つ借用」の書き込みの事実（A31）に、捕捉したセルか排他参照から作った関数を渡すものを数える旨を追記。
  - `docs/architecture/04-ownership-and-lowering.md`: `sink_flags` の `site` 説明を更新。
  - `tests/mutable_slices.rs`: `gd24_function_value_handing_out_writer_counts_as_sink` を追加（拒否 4 件・受理 3 件を Edition 2026/2027/2028 で検証）。
- 検証（T0/T1）:
  - `cargo fmt --all -- --check`: 成功
  - `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 成功
  - `node scripts/slot.mjs -- cargo test --locked --test suite_ownership -- mutable_slices`: `25 passed; 0 failed`
  - `./target/debug/tsuzuri run -O0 / -O3` で受け入れ条件の正しいプログラム 3 件を実行: それぞれ `10 20` / `7 20` / `7 20`
- 備考:
  - `tsuzuri-docs` はこの走査の説明を持たないため変更不要。
  - 統合時の全ワークスペース検証（`suite_ownership` 全件・`examples/`/`benchmarks/`/`tests/fixtures/` 比較・`gen-docs.mjs`）は Phase 2 統合時に実施。
- 変更ファイル: `src/ownership/call_facts.rs`, `docs/language/03-types-and-memory.md`, `docs/architecture/04-ownership-and-lowering.md`, `tests/mutable_slices.rs`, `_features/_completed/GD24-function-value-handing-out-writer-is-no-sink.md`, `_features/_completed/GD24-appendix-model.md`。
