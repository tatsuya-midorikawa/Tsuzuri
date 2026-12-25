# GD23: 引数で受け取った関数に、ローカル変数の借用を渡す関数を渡すと、その借用が呼び出し元の関数のローカル変数に残っても拒否されず、解放後の配列を読む

| 項目 | 内容 |
| --- | --- |
| ID | GD23 |
| 分類 | 不具合（メモリ安全性。書き込みの事実（A31）の置き換えが、借用の持ち主と書き込み先が別の関数のローカル変数であることを区別しない） |
| 優先度 | P1（繰り返しの関数を引数で受け取り、受け取った値をローカル変数に集める普通の形で、安全なコードが検査を通り、既定の設定で解放後の使用になる。渡された借用を複製せずに残さなければ起きない） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 関連 | A31 |
| 親 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様どおりに拒否する修正で、言語の意味も文書の約束も変えない） |
| 影響 | 関数を引数で受け取り、その関数に、値を残すコールバックを渡す関数と、その呼び出し元。検査の誤りなので、native と wasm32 のすべての最適化レベルと `--backend fast` で起きる |
| 主な影響ファイル | `src/ownership.rs`（`Source`、`Arg`）, `src/ownership/checker_body.rs`（`record_higher`、`apply_facts_once`、`apply_higher_once`、`apply_opaque`、`store_key`）, `tests/mutable_slices.rs`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

再現プログラム（`Main.tz`）です。

```text
def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

// `price` を `out` に書き込む
def put :: ref i64 -> ref mut [ref i64..] -> unit = \price out -> Array.write 0 price out

// 自分のローカル変数 `page` の要素の借用を `use` に渡す
def open_page :: ref mut [ref i64..] -> (ref i64 -> ref mut [ref i64..] -> unit) -> unit = \out use ->
    let page = numbers 10
    use (ref page[0]) out

// `each` が `put` に渡したものは、`first` のローカル変数 `seen` に残る
def first :: (ref mut [ref i64..] -> (ref i64 -> ref mut [ref i64..] -> unit) -> unit) -> i64 = \each ->
    let zero = 0i64
    let mut seen = [ref zero]
    each (ref mut seen[0..]) put
    let other = numbers 900
    deref seen[0] + 0 * other[0]

def main :: unit -> i32 = \() ->
    do! IO.puts $"{first open_page}"
    0
```

- 実際の結果: `tsuzuri check` は受理します。`tsuzuri run` は、既定・`-O0`・`-O3`・`--backend fast` のどれでも `900` を表示します。`seen[0]` は、`open_page` が戻るときに解放した `page` の場所に作られた `other` の先頭を読んでいます。
- 期待する結果と根拠: `first open_page` が `E1013`（`store_local_borrow_through_reference`）になるはずです。`docs/language/03-types-and-memory.md` の「関数の結果が持つ借用」は、次のように定めています。
  - 「本文が自分の局所値の借用を外部の書き込み先（`ref mut` の引数の先、呼び出し元から来たセル）へ格納すると、その位置で `E1013`（`store_local_borrow_through_reference`）です。」
  - `open_page` にとって、`out` は `ref mut` の引数の先です。
- 対照: `first` の中で、`each` の代わりに `open_page` を直接呼ぶ（`open_page (ref mut seen[0..]) put`）と、その位置で正しく `E1013` になります。
- 原因: 誤りが見つかるのは、`open_page` と `put` の両方が分かる所、つまり `main` で `first` の事実を置き換える所だけです。その時点で、`page` と `seen` の区別がなくなっています。
  - `first` の本体は、`each` の呼び出しを高階の事実として記録します。`source_of`（`src/ownership/checker_body.rs` の 4686〜4807 行）は、`ref mut seen[0..]` を `local = true` とだけ記録し、`first` のローカル変数であることも、書き込み先になることも残しません（4770〜4773 行）。
  - `main` は、`each` を `open_page` に、その `use` を `put` に置き換えます。`put` の事実「引数 0 を引数 1 の先に書き込む」に当てはめる引数は、どちらも `local` です。
  - `apply_facts_once` は、`source.local && target.external` のときだけ `E1013` にします（5791 行）。`external` は、`main` から来た値にだけ付くので、`page` の借用を `seen` に書き込むことは調べられません。`main` には `seen` がないので、借用も記録されません。
  - 本体が見えない関数の規則 `apply_opaque`（6725〜6760 行）にも、同じ条件があります。

### 同じ原因のほかの形

「現状」の `open_page` を、同じ本体のラムダ `(\out use -> { let page = numbers 10; use (ref page[0]) out })` に替えても、受理されて `900` を表示します。

書き込み先が、コールバックの捕捉したセルでも起きます。

```text
def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

def zero :: unit -> i64 = \() -> 0

// `price` の借用を持つ関数を `seen` の中に残す
def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \seen price ->
    Mutex.with_lock seen (\slot -> Array.write 0 (\() -> deref price) slot)

def each_page :: (ref i64 -> unit) -> i64 -> unit = \use first -> { let page = numbers first; use (ref page[0]) }

// ラムダは、`collect` のローカル変数 `seen` に書き込む
def collect :: ((ref i64 -> unit) -> i64 -> unit) -> i64 = \each ->
    let seen = Mutex.create [zero]
    let rseen = ref seen
    each (\price -> keep rseen price) 10
    let other = numbers 900
    Mutex.with_lock rseen (\slot -> slot[0] ()) + 0 * other[0]

def main :: unit -> i32 = \() ->
    do! IO.puts $"{collect each_page}"
    0
```

残すコールバックを、別の関数が返した関数にしても起きます。`collect each_page` のプログラムに `def same :: own (ref i64 -> unit) -> (ref i64 -> unit) = \f -> f` を足し、`each (same (\price -> keep rseen price)) 10` と呼ぶと、受理されて `900` を表示します。この形では、`collect` の本体を検査するときに、渡した関数の本体が見えません。

貸すものがローカル変数でなくても起きます。次の 2 つは、ロックの中身の借用を貸す形と、貸した後で貸した場所を置き換える形です。どちらも `900` を表示します。

```text
def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

def zero :: unit -> i64 = \() -> 0

// `price` の借用を持つ関数を `seen` の中に残す
def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \seen price ->
    Mutex.with_lock seen (\slot -> Array.write 0 (\() -> deref price) slot)

def locked :: ref Mutex<[i64]> -> (ref mut [i64] -> unit) -> unit = \prices use -> Mutex.with_lock prices use

def collect :: (ref Mutex<[i64]> -> (ref mut [i64] -> unit) -> unit) -> i64 = \edit ->
    let prices = Mutex.create (numbers 10)
    let seen = Mutex.create [zero]
    let rseen = ref seen
    edit (ref prices) (\all -> keep rseen (ref all[0]))
    edit (ref prices) (\all -> deref all = [])
    let other = numbers 900
    Mutex.with_lock rseen (\slot -> slot[0] ()) + 0 * other[0]

def main :: unit -> i32 = \() ->
    do! IO.puts $"{collect locked}"
    0
```

```text
def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

def zero :: unit -> i64 = \() -> 0

// `price` の借用を持つ関数を `seen` の中に残す
def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \seen price ->
    Mutex.with_lock seen (\slot -> Array.write 0 (\() -> deref price) slot)

// 要素を `use` に貸した後で、配列を置き換える
def lend_first :: ref mut [i64] -> (ref i64 -> unit) -> unit = \all use -> { use (ref all[0]); deref all = [] }

def collect :: (ref mut [i64] -> (ref i64 -> unit) -> unit) -> i64 = \lend ->
    let mut prices = numbers 10
    let seen = Mutex.create [zero]
    let rseen = ref seen
    lend (ref mut prices) (\price -> keep rseen price)
    let other = numbers 900
    Mutex.with_lock rseen (\slot -> slot[0] ()) + 0 * other[0]

def main :: unit -> i32 = \() ->
    do! IO.puts $"{collect lend_first}"
    0
```

どの形も、AddressSanitizer を付けて `-O0` と `-O3` でビルドすると `heap-use-after-free` になります。wasm32 の `-O0` と `-O3` では 900 を返します。ただし、ロックの形は、wasm32 ではトラップします（ロックの中で、`keep` が別のロックを取るため）。

### 見つけ方

置き換えが引数の持ち主を区別しないことを、コードを読んで見つけました。
その後、関数値が関数値を呼ぶプログラムを、ラムダ 4 個まで Lean 4 で列挙しました（18,666 個）。今の規則が受理する誤ったプログラムのうち、途中の関数のローカル変数に残ることが原因のものは、ラムダ 3 個で 68 個、4 個で 832 個です。実際のコンパイラの判定は、比べた 4,342 個すべてで一致しました。
反例の核だけを取り出したモデルと、直した規則の証明は、[GD23-appendix-model.md](GD23-appendix-model.md) にあります。

## 進め方

1. **置き換えで、値の持ち主の深さを区別する**。`Arg` に 2 つのフィールドを足します。
   - `level`: 引数が持つローカル変数・ロックの中身・後で置き換える場所の借用のうち、最も内側の本体の深さ。`main` の値は 0、`main` が呼ぶ関数の本体は 1、その本体が呼ぶ関数の本体は 2 です。
   - `keeps`: 引数を通した書き込みが、どの深さの本体のローカル変数に届くか（最も外側のもの。届かなければ `None`）。
   - `apply_facts_once` は、事実の `local`・`overwritten`・`dying`・`locked` から仮の引数を作る所（5993〜6094 行）で、今の置き換えの深さを `level` に入れます。
2. **事実に、書き込み先になるローカル変数を記録する**。`Source` に `keeps`（本体のローカル変数へ、この引数を通して書き込みが届きうる）を足し、`record_higher`（6311〜6398 行）で入れます。
   - `ref mut seen[0..]` のように、場所が借用を持てるローカル変数の排他の借用と、可変セルへの借用で真にします。
   - `\price -> keep rseen price` のような関数では、その事実が引数を環境へ書き込むか、別の関数値に渡すときだけ真にします。本体が見えない関数では真にします。
   - `same (\price -> …)` のように、名前付き関数のすべての引数を渡した呼び出しの結果は、本体が見えない関数です。引数の数が仮引数より少ない呼び出しだけを、部分適用として `same` の事実で判断します。両方を部分適用と見なすと、`same` は引数を書き込まないので偽になり、上の `same` の形が残ります（試して確かめました）。
   - 置き換えで `keeps` を受け継ぐのは、渡す値の型を通して書き込みが届きうるとき（`may_reach_store`）だけにします。`ref i64` を渡しただけのときに、その先を書き込み先と数えないためです。
3. **検査の条件に、深さの比較を足す**。借用の `level` が、書き込み先の `keeps` より大きいとき、`E1013` にします。足す所は、`apply_facts_once` の格納のループ（5791 行）と、`apply_opaque` のローカル変数の検査（6725〜6745 行）・ロックの検査（6750〜6760 行）です。
   - 同じ深さの本体どうしの書き込みは受理します。`\use -> { let page = …; let mut mine = …; use (ref page[0]) (ref mut mine[0..]) }` の順序は、その本体を検査するときに調べるので、置き換えでは見ません。
   - `target.external` の条件は、`keeps` が 0 の場合と同じです。1 つの条件にまとめられます【推定】。
4. `Source` と `Arg` のフィールドを足すので、格納を覚えるキー（`store_key`、5656 行）にも `level` と `keeps` を入れます。入れないと、違う深さの呼び出しを同じものと見なします。GC46 は、`Arg` のすべてのフィールドをキーに入れます。先に入っていれば、足したフィールドも同じように入れるだけです。
5. 使わない案と理由です。
   - `source.local && target.local` をすべて拒否する案は、使いません。3 で受理すると書いた、同じ本体の 2 つのローカル変数の間の書き込みが拒否されます。
   - `first` の本体の検査で拒否する案は、使いません。`each` が貸す値が呼び出し元のもの（受け入れ条件の 1 つ目の正しいプログラム）でも拒否されます。
6. 回帰テストを `tests/mutable_slices.rs` に足します。`rejects_at` で「現状」と「同じ原因のほかの形」のプログラムの位置を、`accepts_in_both` で受け入れ条件の正しいプログラムを確かめます。
7. `docs/architecture/04-ownership-and-lowering.md` の A31 の説明（高階の事実の段落）に、深さの比較を書き足し、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は、今の文のとおりになるので変えません。
8. GD21・GD22・GD24 は、同じ関数を変えます。1 つずつマージし、後からマージする方で、4 つの回帰テストが通ることを確かめます。
9. 上の修正を、GD20・GD21・GD22・GD24 の修正と一緒にソースの複製に当てて、次のことを確かめました。
   - 受け入れ条件の誤ったプログラムはどれも、条件に書いた位置のエラーになり、正しいプログラムは受理されます。このチケットの修正だけを有効にしても、結果は同じです。
   - 「見つけ方」の列挙をやり直すと、5 つの修正を合わせた規則は、ラムダ 3 個までの誤ったプログラム 1,126 個と、4 個のものから取り出した 459 個を、すべて拒否します。
   - `examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` 303 個で、判定も診断も変わりません。`tests/` のソースから取り出したプログラム 1,348 個でも、判定は変わりません。診断が変わるのは 1 個だけで、原因は GD20 の修正です。
   - `cargo test --test suite_ownership` の 487 個のテストが通ります（5 つを合わせた修正での結果です。1 つずつでは実行していません）。
   - `tests/fixtures/` と `examples/` の 5 個のプログラムで、`tsuzuri check` が実行する命令数の増加は 1% 未満です。

## 受け入れ条件

- [x] 「現状」のプログラムの `tsuzuri check` が、20 行 20 列（`first open_page`）の `E1013`（`store_local_borrow_through_reference`）で失敗する。
- [x] `open_page` をラムダに替えたプログラムと、`collect each_page` のプログラムが、20 行 20 列の同じ `E1013` で失敗する。`collect each_page` のプログラムで、`each` に渡す関数を `same (…)` で包んだ形も、`collect each_page` の位置の `E1013` で失敗する（`same` の定義と空行を `each_page` の前に足すと、22 行 20 列）。
- [x] `collect locked` と `collect lend_first` のプログラムが、21 行 20 列の `E1013` で失敗する。
- [x] 次の正しいプログラムは、今と同じように受理され、`-O0` と `-O3` で `10` を表示する。1 つ目は `each` が呼び出し元の値を貸し、2 つ目は 1 つの本体の 2 つのローカル変数を渡し、3 つ目は値を足すだけで借用を残さない。3 つ目は、`each` に渡す関数を `same (…)` で包んでも受理される。

```text
def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

// `price` を `out` に書き込む
def put :: ref i64 -> ref mut [ref i64..] -> unit = \price out -> Array.write 0 price out

def lend :: ref i64 -> ref mut [ref i64..] -> (ref i64 -> ref mut [ref i64..] -> unit) -> unit = \price out use -> use price out

// `each` が `put` に渡したものは、`first` のローカル変数 `seen` に残る
def first :: (ref i64 -> ref mut [ref i64..] -> (ref i64 -> ref mut [ref i64..] -> unit) -> unit) -> i64 = \each ->
    let page = numbers 10
    let zero = 0i64
    let mut seen = [ref zero]
    each (ref page[0]) (ref mut seen[0..]) put
    let other = numbers 900
    deref seen[0] + 0 * other[0]

def main :: unit -> i32 = \() ->
    do! IO.puts $"{first lend}"
    0
```

```text
def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

def put :: ref i64 -> ref mut [ref i64..] -> unit = \price out -> Array.write 0 price out

// 借用と書き込み先が、どちらも `fill` のローカル変数
def fill :: (ref i64 -> ref mut [ref i64..] -> unit) -> i64 = \use ->
    let page = numbers 10
    let zero = 0i64
    let mut mine = [ref zero]
    use (ref page[0]) (ref mut mine[0..])
    deref mine[0]

def go :: ((ref i64 -> ref mut [ref i64..] -> unit) -> i64) -> i64 = \f -> f put

def main :: unit -> i32 = \() ->
    do! IO.puts $"{go fill}"
    0
```

```text
def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

def each_page :: (ref i64 -> unit) -> i64 -> unit = \use first -> { let page = numbers first; use (ref page[0]) }

def total :: ((ref i64 -> unit) -> i64 -> unit) -> i64 = \each ->
    let sum = Mutex.create [0i64]
    let rsum = ref sum
    each (\price -> Mutex.with_lock rsum (\slot -> Array.write 0 (slot[0] + deref price) slot)) 10
    Mutex.with_lock rsum (\slot -> slot[0])

def main :: unit -> i32 = \() ->
    do! IO.puts $"{total each_page}"
    0
```

- [ ] `examples/`・`benchmarks/`・`tests/fixtures/` のすべての `Main.tz` で、`tsuzuri check` の終了コードと診断が修正の前後で変わらない。（Phase 2 統合時に確認）
- [ ] `cargo nextest run --locked --test suite_ownership` が通る。（T1 で `mutable_slices` 24 件通過。全件は Phase 2 統合時に確認）

## 対象外

- 本体が見えない関数値が、自分のローカル変数の借用を渡す誤り。GD22 で直す。
- 自分自身を呼ぶ関数が、その呼び出しに、自分のローカル変数に値を残すコールバックを渡す形。試した修正の後も受理されます。原因は再帰する関数の事実を求める所にあり、GD62 の修正で直ります【推定】。

## 実装と検証（2026-12-25）

- 実装:
  - `src/ownership.rs`: `Source` に `keeps: bool`、`Arg` に `level: usize`・`keeps: Option<usize>`、`StoreArgKey` に `level`・`keeps` を追加。
  - `src/ownership/checker_body.rs`:
    - `store_key` で `level`・`keeps` を網羅的に分解してキーへ格納。
    - `record_higher` で `keeps_local`・`keeps_function` により `Source::keeps` を設定（借用を保持できるローカル変数の参照／セル、引数を環境へ書き込むか別の関数値へ渡すクロージャ、本体が見えない関数値。完全適用の戻り値 `same (...)` は本体が見えない扱い）。
    - `apply_facts_once` で仮引数の `level`（`local || overwritten || locked` なら `depth + 1` と引数の最大値）と `keeps`（`source.keeps` なら `depth + 1`、および `may_reach_store` の型の値に沿って引数の最小値）を伝播し、`apply_higher_once` の `bound` にも引き継ぎ。
    - `apply_facts_once` の格納検査で `target.external || target.keeps.is_some_and(|k| k < source.level)` を `E1013` とし、`apply_opaque` のローカル検査・ロック検査にも同じ深さ比較を追加（`callee.keeps` は `sink` が真のときのみ判定し、`total each_page` の `same` 包みを維持）。
    - 補足: `collect_locked` は `prices` 由来の `local` 借用が `all`（`level = 2`）として渡るため、`apply_opaque` のローカル検査から `E1013`（`store_local_borrow_through_reference`）で拒否。
  - `docs/architecture/04-ownership-and-lowering.md`: A31 の `overwritten` 記述直後に `level`・`keeps` による深さ比較と `store_key` 更新を追記。
  - `tests/mutable_slices.rs`: `gd23_lender_parameter_rejects_outer_local_storage` を追加（拒否 6 件・受理 4 件を Edition 2026/2027/2028 で検証）。
- 検証（T0/T1）:
  - `cargo fmt --all -- --check`: 成功
  - `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 成功
  - `node scripts/slot.mjs -- cargo test --locked --test suite_ownership -- mutable_slices`: `24 passed; 0 failed`
  - `./target/debug/tsuzuri run -O0 / -O3` で受け入れ条件の正しいプログラム 4 件（`first lend`, `go fill`, `total each_page`, `total each_page` + `same`）を実行: すべて `10`
- 備考:
  - 言語仕様書・`tsuzuri-docs` は既存記述と整合するため変更不要。
  - 統合時の全ワークスペース検証（`suite_ownership` 全件・`examples/`/`benchmarks/`/`tests/fixtures/` 比較・`gen-docs.mjs`）は Phase 2 統合時に実施。
- 変更ファイル: `src/ownership.rs`, `src/ownership/checker_body.rs`, `docs/architecture/04-ownership-and-lowering.md`, `tests/mutable_slices.rs`, `_features/_completed/GD23-lender-parameter-keeps-callee-local.md`, `_features/_completed/GD23-appendix-model.md`。
