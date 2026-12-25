# GD21: 引数の参照をローカル変数のレコードに入れてコールバックに貸すと、コールバックが書き込んだ借用を呼び出し元が記録せず、解放後の配列を読む

| 項目 | 内容 |
| --- | --- |
| ID | GD21 |
| 分類 | 不具合（メモリ安全性。書き込みの事実（A31）が、ローカル変数を通して引数の先に届く書き込みを記録しない） |
| 優先度 | P1（書き込み先を包んだレコードをコールバックに貸す、`with_…` の形の普通の関数で、安全なコードが検査を通り、既定の設定で解放後の使用になる。コールバックが借用を書き込まなければ起きない） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 関連 | A31 |
| 親 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様どおりに拒否する修正で、言語の意味も文書の約束も変えない） |
| 影響 | 値で受け取った引数か、引数を入れたローカル変数の参照を、コールバックに渡す関数と、その呼び出し元。型検査が作るアダプターの関数も含む。検査の誤りなので、native と wasm32 のすべての最適化レベルと `--backend fast` で起きる |
| 主な影響ファイル | `src/ownership.rs`（`Source`、`Arg`）, `src/ownership/checker_body.rs`（`source_of`、`record_higher`、`apply_facts_once`、`apply_opaque`、`store_key`）, `src/ownership/call_facts.rs`（`sink_flags`）, `tests/mutable_slices.rs`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

再現プログラム（`Main.tz`）です。

```text
record Sink { r } { slots: ref mut { r } [ref i64..], used: i64 }

def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

// 呼び出し元のスライスをローカル変数 `sink` に入れ、その参照を `fill` に渡す
def with_sink :: ref mut [ref i64..] -> (ref mut Sink -> unit) -> unit = \slots fill ->
    let mut sink = Sink { slots: slots, used: 0 }
    fill (ref mut sink)

def main :: unit -> i32 = \() ->
    let mut prices = numbers 10
    let first = ref prices[0]
    let zero = 0i64
    let mut seen = [ref zero]
    with_sink (ref mut seen[0..]) (\sink -> Array.write 0 first sink.slots)
    prices = []
    let other = numbers 900
    do! IO.puts $"{deref seen[0]} {other.length}"
    0
```

- 実際の結果: `tsuzuri check` は受理します。`tsuzuri run` は、既定・`-O0`・`-O3`・`--backend fast` のどれでも `900 20` を表示します。`seen[0]` は、解放された `prices` の場所に作られた `other` の先頭を読んでいます。
- 期待する結果と根拠: `prices = []` が `E1014` になるはずです。`docs/language/03-types-and-memory.md` の「関数の結果が持つ借用」は、書き込みの事実（A31）を次のように定めています。
  - 「所有権検査は言語のすべての格納を追跡します。」
  - 「呼び出しの位置（直接の完全適用、パイプラインの完成、コールバックや関数値の引数として渡した名前付き関数・ラムダ・部分適用の置き換え）では、書き込み先のオーナーへ借用を足します。」
- 対照: コールバックを使わずに、`with_sink` の中で `fill price (ref mut sink)`（`def fill :: ref i64 -> ref mut Sink -> unit`）を直接呼ぶと、`prices = []` は正しく `E1014` になります。
- 原因: `with_sink` の本体を検査するとき、`fill (ref mut sink)` は高階の事実（`HigherOrderCall`）として記録され、`main` で `fill` がラムダに置き換えられます。引数 `ref mut sink` の記録（`Source`）が、`slots` に届くことを落とします。
  - `source_of`（`src/ownership/checker_body.rs` の 4686〜4807 行）は、借用の場所が引数のものでなければ `source.local = true` とだけ記録します（4770〜4773 行）。`ref mut sink` は `sink` の場所の借用なので、`sink` が持つ `slots` の借用は記録に残りません。
  - `main` の `apply_facts_once`（5987〜6098 行）は、記録にある引数の値だけから、ラムダに渡る値を作ります。`seen` の借用がないので、ラムダの書き込み先はなく、`seen` は `first` の借用を持たないことになります。
  - 直接の呼び出しが正しいのは、`with_sink` の本体の中で書き込みを適用する `apply_store_within`（3553〜3706 行）が、`sink` の持つ借用をたどって `slots` に届くためです。

### 同じ原因のほかの形

「現状」のプログラムを次のように替えても、受理されて `900 20` を表示します。

- ラムダを部分適用 `(fill first)` に替える（`fill` は対照と同じ関数）。
- `with_sink` を、レコードを値で受け取る関数に替える。`def with_sink :: own Sink -> (ref mut Sink -> unit) -> unit` の本体で `let mut sink = given` と `fill (ref mut sink)` を実行し、`main` で `with_sink (Sink { slots: ref mut seen[0..], used: 0 }) (…)` と呼ぶ。

書き込み先を入れるローカル変数は、可変のレコードに限りません。`ref Mutex<[unit -> i64]>` を持つ不変のレコード、タプル、`Vec` に入れて参照を渡す形も、コールバックをパイプラインで渡す形も、繰り返しの中で呼ぶ形も、同じように受理されて `900 20` を表示します。

書き込み先が関数の環境でも起きます。次のプログラムは、値で受け取った関数 `k` を `g` に貸します。

```text
def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

def zero :: unit -> i64 = \() -> 0

// `price` の借用を持つ関数を `seen` の中に残す
def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \seen price ->
    Mutex.with_lock seen (\slot -> Array.write 0 (\() -> deref price) slot)

// 値で受け取った `k` を `g` に貸す
def relay :: own (ref i64 -> unit) -> (ref (ref i64 -> unit) -> unit) -> unit = \k g -> g (ref k)

def main :: unit -> i32 = \() ->
    let mut prices = numbers 10
    let first = ref prices[0]
    let seen = Mutex.create [zero]
    let rseen = ref seen
    relay (\price -> keep rseen price) (\k -> (deref k) first)
    prices = []
    let other = numbers 900
    do! IO.puts $"{Mutex.with_lock (ref seen) (\slot -> slot[0] ())} {other.length}"
    0
```

`def with_cell :: own Arc<Mutex<[unit -> i64]>> -> (ref Arc<Mutex<[unit -> i64]>> -> unit) -> unit = \cell use -> use (ref cell)` に `Arc.share (ref seen)` を渡し、`use` の中で `keep (Arc.get cell) first` を呼ぶ形も同じです。

利用者がローカル変数を書かなくても、型検査が作るアダプターで起きます。次のプログラムの `source.each store 1` では、フィールドの関数に合わせるため、`callback_adapter`（`src/check/checker_expr.rs` の 10249 行）が、`store` を値で受け取って参照で渡す関数を作ります。

```text
record Source { each: (ref i64 -> unit) -> i64 -> unit }

def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

def zero :: unit -> i64 = \() -> 0

// `price` の借用を持つ関数を `seen` の中に残す
def keep :: ref Mutex<[unit -> i64]> -> ref i64 -> unit = \seen price ->
    Mutex.with_lock seen (\slot -> Array.write 0 (\() -> deref price) slot)

def feed :: ref i64 -> (ref i64 -> unit) -> i64 -> unit = \price use _times -> use price

def main :: unit -> i32 = \() ->
    let mut prices = numbers 10
    let first = ref prices[0]
    let seen = Mutex.create [zero]
    let rseen = ref seen
    let store = \(price: ref i64) -> keep rseen price
    let source = Source { each: feed first }
    source.each store 1
    prices = []
    let other = numbers 900
    do! IO.puts $"{Mutex.with_lock (ref seen) (\slot -> slot[0] ())} {other.length}"
    0
```

どの形も、AddressSanitizer を付けて `-O0` と `-O3` でビルドすると `heap-use-after-free` になります。wasm32 の `-O0` と `-O3` では 900 を返します。

### 見つけ方

拒否されるプログラムの書き方を、同じ意味の別の書き方に替えて、判定が変わるものを探しました。
その後、関数値が関数値を呼ぶプログラムを、ラムダ 4 個まで Lean 4 で列挙しました（18,666 個）。今の規則が受理する誤ったプログラムのうち、値で受け取った引数の参照を渡すことが原因のものは、ラムダ 3 個で 7 個、4 個で 105 個です。実際のコンパイラの判定は、比べた 4,342 個すべてで一致しました。
反例の核だけを取り出したモデルと、直した規則の証明は、[GD21-appendix-model.md](GD21-appendix-model.md) にあります。

## 進め方

1. **`Source` に、ローカル変数を通して届く引数の集合を足す**。`Source::reaches`（引数の番号の集合）を作り、`record_higher`（6311〜6398 行）で、引数の値の借用が指すローカル変数の中身を、`apply_store_within` と同じ順にたどって求めます。
   - たどる対象は、値で受け取った引数だけでなく、すべてのローカル変数です。値で受け取った引数だけを見る直し方では、「現状」のプログラムが残ります。
   - `local` はそのまま残します。ローカル変数の借用を外へ書き込む誤り（`E1013`）の検査に使われています。
2. **置き換えで、その引数の値を書き込み先に足す**。`apply_facts_once` の置き換えで、`reaches` の引数の値を `Arg` の新しいフィールド（`reach`）に集めます。`reach` は、書き込み先を決める所だけで使い、書き込む値には足しません。
   - `reach` を集めるのは、渡す値の型（`Source::ty`。`None` なら集める）を通して書き込みが届きうるとき（`may_reach_store`、`src/ownership.rs` の 2729 行）だけにします。`ref i64` を渡しただけのときに、その先を書き込み先と数えないためです。
   - 使う所は、`apply_facts_once` の格納のループ、`apply_opaque`（6660〜6850 行）の書き込み先（`reached`）と環境（`environment`）、ローカル変数の借用・ロックの中身の借用・一時値の借用の検査です。
   - `reach` を、`main` の値を指す引数（`Arg::external`）として扱ってはいけません。試したところ、`source.each store 1` の正しいプログラム（受け入れ条件の最後の正しいプログラム）が `E1013` で拒否されました。アダプターが貸すローカル変数の借用と、そのローカル変数を通して届く先が、同じ引数の中にあるためです。
     ローカル変数の借用の検査では、借用を持つ引数と、`reach` を持つ引数が別のときだけ数えます。
3. **`sink_flags` でも数える**。関数値が、捕捉した値を入れたローカル変数の参照をコールバックに渡すとき、その関数値の型も「環境へ書き込む関数値の型」（`CallFacts::sink_types`）に入れます。`site`（`src/ownership/call_facts.rs` の 2036〜2072 行）の条件に、`reaches` の番号が束縛した値の数より小さいものを足します。
4. `Source` と `Arg` のフィールドを足すので、格納を覚えるキー（`store_key`、`src/ownership/checker_body.rs` の 5656 行）にも `reach` を入れます。入れないと、違う値の呼び出しを同じものと見なします。GC46 は、`Arg` のすべてのフィールドをキーに入れます。先に入っていれば、`reach` も同じように入れるだけです。
5. 回帰テストを `tests/mutable_slices.rs` に足します。`rejects_at` で「現状」と「同じ原因のほかの形」のプログラムの位置を、`accepts_in_both` で受け入れ条件の正しいプログラムを確かめます。
6. `docs/architecture/04-ownership-and-lowering.md` の A31 の説明（高階の事実の段落）に、ローカル変数を通して届く引数を書き足し、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は、今の文のとおりになるので変えません。
7. GD22・GD23・GD24 は、同じ `apply_opaque`・`apply_facts_once`・`sink_flags` を変えます。1 つずつマージし、後からマージする方で、4 つの回帰テストが通ることを確かめます。
8. 上の修正を、GD20・GD22・GD23・GD24 の修正と一緒にソースの複製に当てて、次のことを確かめました。
   - 受け入れ条件の誤ったプログラムはどれも、条件に書いた位置のエラーになり、正しいプログラムは受理されます。このチケットの修正だけを有効にしても、結果は同じです。
   - 「見つけ方」の列挙をやり直すと、5 つの修正を合わせた規則は、ラムダ 3 個までの誤ったプログラム 1,126 個と、4 個のものから取り出した 459 個を、すべて拒否します。
   - `examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` 303 個で、判定も診断も変わりません。`tests/` のソースから取り出したプログラム 1,348 個でも、判定は変わりません。診断が変わるのは 1 個だけで、原因は GD20 の修正です。
   - `cargo test --test suite_ownership` の 487 個のテストが通ります（5 つを合わせた修正での結果です。1 つずつでは実行していません）。
   - `tests/fixtures/` と `examples/` の 5 個のプログラムで、`tsuzuri check` が実行する命令数の増加は 1% 未満です。

## 受け入れ条件

- [x] 「現状」のプログラムの `tsuzuri check` が、16 行 5 列（`prices = []`）の `E1014` で失敗する。
- [x] 部分適用に替えた形、レコードを値で受け取る形、`relay`、`with_cell`、`source.each` の 5 つの形が、`prices = []` の行の `E1014` で失敗する（`relay` は 18 行 5 列、`source.each` は 21 行 5 列）。
- [x] 次の正しいプログラムは、今と同じように受理され、`-O0` と `-O3` で `10 20` を表示する。
  - 「現状」のプログラムの `let mut prices` を `let prices` に替え、`prices = []` を消したもの
  - `source.each` のプログラムを同じように替えたもの
- [ ] `examples/`・`benchmarks/`・`tests/fixtures/` のすべての `Main.tz` で、`tsuzuri check` の終了コードと診断が修正の前後で変わらない。（Phase 2 統合時に確認）
- [ ] `cargo nextest run --locked --test suite_ownership` が通る。（T1 で `mutable_slices` 26 件通過。全件は Phase 2 統合時に確認）

## 対象外

- 本体が見えない関数値が、自分のローカル変数の借用を渡す誤り。GD22 で直す。
- コールバックが、貸されたレコードの中の借用を読んで残す形（`\b -> keep rseen b.price`）。今は `E1013` で拒否される。安全なプログラムも拒否するが、判定は変えない。

## 実装と検証（2026-12-25）

- 実装:
  - `src/ownership.rs`: `Source` に `reaches: BTreeSet<usize>`、`Arg` に `reach: Value`、`StoreArgKey` に `reach: Vec<usize>` を追加。
  - `src/ownership/checker_body.rs`:
    - `store_key` で `reach` を網羅的に分解してキーへ格納。
    - `record_higher` で `reaches_of` を追加し、`apply_store_within` と同じ順序でローカル変数のオーナーをたどって `self.parameter_roots` に届く仮引数番号を記録（`own_cell` と自己借用サイクルを除外）。
    - `apply_facts_once` の高階呼び出し構築と `apply_higher_once` の `bound` で、`may_reach_store` の型の値に沿って `Arg::reach` を収集。
    - `Arg::reach` を `apply_facts_once` の格納ループ・一時値検査・ローカル借用検査（`from != to`）、`apply_opaque` の `reached`・`environment`・ローカル借用検査（別オペランド同士、`callee` 側は `sink` 時のみ）・ロック検査へ接続。
  - `src/ownership/call_facts.rs`: `sink_flags` の `site` に `source.reaches.iter().any(|parameter| *parameter < count)` を追加。
  - `docs/architecture/04-ownership-and-lowering.md`: A31 の高階事実記述に `Source::reaches` / `Arg::reach` を追記。
  - `tests/mutable_slices.rs`: `gd21_callback_store_through_local_wrapper_keeps_borrow` を追加（拒否 6 件・受理 2 件を Edition 2026/2027/2028 で検証）。
- 検証（T0/T1）:
  - `cargo fmt --all -- --check`: 成功
  - `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 成功
  - `node scripts/slot.mjs -- cargo test --locked --test suite_ownership -- mutable_slices`: `26 passed; 0 failed`
  - `./target/debug/tsuzuri run -O0 / -O3` で受け入れ条件の正しいプログラム 2 件を実行: ともに `10 20`
- 備考:
  - 言語仕様書・`tsuzuri-docs` は既存記述と整合するため変更不要。
  - 統合時の全ワークスペース検証（`suite_ownership` 全件・`examples/`/`benchmarks/`/`tests/fixtures/` 比較・`gen-docs.mjs`）は Phase 2 統合時に実施。
- 変更ファイル: `src/ownership.rs`, `src/ownership/checker_body.rs`, `src/ownership/call_facts.rs`, `docs/architecture/04-ownership-and-lowering.md`, `tests/mutable_slices.rs`, `_features/_completed/GD21-callback-store-through-local-wrapper-lost.md`, `_features/_completed/GD21-appendix-model.md`。
