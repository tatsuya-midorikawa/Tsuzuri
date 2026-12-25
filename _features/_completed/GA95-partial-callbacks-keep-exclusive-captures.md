# GA95: `new [T] (n, f)` に引数が 1 つ多いラムダを渡すと、排他で捕捉した変数を持つ関数が配列に残り、要素の中で別の要素を呼ぶと解放した配列を読む

| 項目 | 内容 |
| --- | --- |
| ID | GA95 |
| 分類 | 不具合（メモリ安全性。借用検査が、部分適用として残るラムダに排他借用の捕捉を許す条件の抜け） |
| 優先度 | P1（関数の配列を作る初期化関数が外側の `let mut` 変数を書き換え、その要素を別の要素の中で呼ぶ安全なコードが検査を通り、既定の設定で解放後の使用になる。要素を順に呼ぶだけなら起きない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 関連 | A52・GA74 |
| 親 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1・2 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様どおりに拒否する修正で、言語の意味も文書の約束も変えない） |
| 影響 | 外側の変数を書き換えるラムダを、配列とリストの初期化子、`Array.init`、`FixedArray.init`、`Array.update`、`Routine.with_locked_thread` に渡すコード。検査の誤りなので、native と wasm32 のすべての最適化レベルと `--backend fast` で起きる |
| 主な影響ファイル | `src/ownership.rs`（`Checker` の `approved_exclusive_callback`）, `src/ownership/checker_body.rs`（`is_serial_callback_slot`、`eval`、`eval_piped_arguments`、`E::NewArray` とパイプラインの検査）, `src/ownership/call_facts.rs`（`is_serial_call_slot_under`、`body_uses_callback_serially`）, `tests/ownership.rs`, `tests/conformance/OWN/OWN-036-scoped-callback-partial-rejected.tz`（新規）, `spec/rules/OWN.md`, `docs/language/03-types-and-memory.md` |
| 再現 | 「現状」を参照 |

## 現状

再現プログラム（`Main.tz`）です。

```text
def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

def main :: unit -> i32 = \() ->
    let mut stock = numbers 10
    // ラムダの引数は 2 つ、`new` が渡す引数は 1 つ。各要素は、`stock` の排他借用を持ったままの部分適用になる
    let handlers = new [(unit -> i64) -> i64] (2, \id next ->
        if id == 0 then
            let first = ref stock[0]
            let _ = next ()
            let other = numbers 900
            deref first + 0 * other[0]
        else
            stock = []
            0)
    // 0 番の要素が `first` を使い終わる前に、1 番の要素が `stock` を置き換える
    do! IO.puts $"{handlers[0] (\() -> handlers[1] (\() -> 0))}"
    0
```

- 実際の結果: `tsuzuri check` は受理します。`tsuzuri run` は、既定・`-O0`・`-O3`・`--backend fast` のどれでも `900` を表示します。`first` は、解放された `stock` の場所に作られた `other` の先頭を読んでいます。
- 期待する結果と根拠: 6 行 51 列のラムダが `E1005`（`capture_exclusive_in_reusable_function`）になるはずです。`docs/language/03-types-and-memory.md` の「排他借用フィールド」は、排他借用を捕捉できるラムダを次のように限っています。
  - 「呼び出し区間内で呼び出し元と同一の実行コンテキスト上で同期的・直列にのみ実行され、呼び出し完了後に決して保持されない非エスケープコールバック引数」
  - 「変数束縛・返却・遅延列（`Seq.map` 等）・再入・並行文脈での排他借用捕捉は `E1005`／`E1013`／`E1014` として静的に拒否されます。」
- 対照: 同じラムダを次の 2 つに渡すと、正しくその `E1005` になります。
  - `let ids = [0i64, 1]` の後の `Array.map (\id next -> …) ids`
  - `def both :: own (i64 -> (unit -> i64) -> i64) -> [(unit -> i64) -> i64] = \f -> [f 0, f 1]`
- 原因: `new [T] (n, f)` は、`f` に添字を 1 つ渡し、返った値を要素にします。`\id next -> …` は引数が 2 つなので、添字だけを渡した結果は部分適用です。要素は、ラムダの環境が持つ `stock` の排他借用を持ったまま配列に残り、後から何度でも、別の要素の中でも呼べます。
  `E::NewArray` と `E::NewList` の検査（`src/ownership/checker_body.rs` の 11751〜11756 行）は、初期化関数に書いたラムダなら、引数の数を見ずに排他借用の捕捉を許します（`approved_exclusive_callback = true`。使う所は 7362〜7384 行）。
  組み込み関数のコールバックを判定する `is_serial_callback_slot`（7295〜7321 行）も、組み込み関数に渡す引数の数だけを比べ、ラムダの引数の数は比べません。
  検査は、`handlers` が `stock` を借りていることは記録します（配列が残っている間に `stock` を直接使うと `E1014`）。しかし、要素はふつうの関数値として扱うので、要素の中で別の要素を呼ぶことは止めません。

### 同じ原因のほかの形

「現状」の `new [(unit -> i64) -> i64] (2, \id next -> …)` を次の式に替えても、受理されて `900` を表示します。

- `new [|(unit -> i64) -> i64|] (2, \id next -> …)`
- `Array.init 2 (\id next -> …)`
- `FixedArray.init (\id next -> …)`（`handlers` の型は `[(unit -> i64) -> i64; 2]`）
- `(\(id: i64) (next: unit -> i64) -> …) |> Array.init 2`
- `run_all (\id next -> …)`。`def run_all :: (i64 -> (unit -> i64) -> i64) -> i64` は、本体で `new [(unit -> i64) -> i64] (2, f)` を作り、同じように呼ぶ

関数が 1 つだけでも、引数で動作を分ければ起きます。次の 2 つの `export def` は、引数に `0` を渡すと正しく 10 を返し、`1` を渡すと解放した配列を読みます（wasm32 の `-O0` と `-O3` では 900 を返します）。

```text
def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

export def locked :: i64 -> i64 = \n ->
    let mut stock = numbers 10
    let step = Routine.with_locked_thread (\() outer (next: unit -> i64) ->
        if outer then
            let first = ref stock[0]
            let _ = next ()
            let other = numbers 900
            deref first + 0 * other[0]
        else
            if n > 0 then stock = []
            0)
    step true (\() -> step false (\() -> 0))

export def update :: i64 -> i64 = \n ->
    let mut stock = numbers 10
    let start = [\(_outer: bool) (next: unit -> i64) -> next ()]
    let steps = Array.update 0 (\_old outer next ->
        if outer then
            let first = ref stock[0]
            let _ = next ()
            let other = numbers 900
            deref first + 0 * other[0]
        else
            if n > 0 then stock = []
            0) start
    steps[0] true (\() -> steps[0] false (\() -> 0))
```

`update` の `Array.update 0 (…) start` を `start |> Array.update 0 (…)` と書いても同じです。
AddressSanitizer を付けたビルドの `-O0` と `-O3` では、ここまでのどの形も `heap-use-after-free` になります。

利用者の関数の中で、コールバックを呼ぶ別のラムダが部分適用として残る形もあります。次のプログラムも `900` を表示します。`main` のラムダの引数の数は `f` の型と合っていて、部分適用として残るのは `nested` の中のラムダです。

```text
def numbers :: i64 -> [i64] = \first -> Array.init 20 (\i -> first + i)

// `f` を呼ぶラムダを `new` に渡す。ラムダの引数は 3 つ、`new` が渡す引数は 1 つ
def nested :: (bool -> (unit -> i64) -> i64) -> i64 = \f ->
    let step = new [bool -> (unit -> i64) -> i64] (1, \_i outer next -> f outer next)
    step[0] true (\() -> step[0] false (\() -> 0))

def main :: unit -> i32 = \() ->
    let mut stock = numbers 10
    let result = nested (\outer next ->
        if outer then
            let first = ref stock[0]
            let _ = next ()
            let other = numbers 900
            deref first + 0 * other[0]
        else
            stock = []
            0)
    do! IO.puts $"{result}"
    0
```

コールバックの仮引数を直列に使うかどうかは、`src/ownership/call_facts.rs` の `body_uses_callback_serially` が判定します。`f` を直接呼ぶ所では引数の数を比べますが（520 行）、`f` を `new` か組み込み関数に渡す所（473〜475・583 行）と、`f` を使うラムダを渡す所（498〜512 行）では比べません。

### 見つけ方

コールバックを使う関数の本体 354 個（入れ子の深さ 2 まで）を Lean 4 で列挙し、`body_uses_callback_serially` の規則と実行を比べました。引数が 2 つのコールバックでは、直列と判定される 105 個のうち 10 個で部分適用が残り、入れ子に呼べます。引数が 1 つのコールバックでは 0 個です。実際のコンパイラの判定も、比べられる 369 個のプログラムで一致しました。
反例の核だけを取り出したモデルと、直した規則が正しいことの証明は、[GA95-appendix-model.md](GA95-appendix-model.md) にあります。

## 進め方

1. **ラムダの引数の数を、呼び出し先が渡す引数の数と比べる**。`approved_exclusive_callback` を `bool` から `Option<usize>`（呼び出し先がコールバックに渡す引数の数）に変えます。`eval` の `E::Lambda` と `E::Closure` は、捕捉を除いたラムダの引数の数がその数以下のときだけ、排他借用の捕捉を許します。
   - 渡す数は、`E::NewArray` と `E::NewList` では 1、組み込み関数では `scheme()` のコールバックの型の引数の数、利用者の関数ではコールバックの仮引数の型の引数の数です。`is_serial_callback_slot` がこの数を返すようにします。
   - 許可を設定する所は 4 つあります。呼び出しの引数（`src/ownership/checker_body.rs` の 9987 行）、`|>` の左辺（11484 行）、`E::NewArray` と `E::NewList`（11753 行）、`eval_piped_arguments`（121 行）です。最後の 1 つは `is_serial_callback_slot` を使わず `serial_callbacks` を直接読むので、同じ数を返す関数を共用します。
   - 組み込み関数と、それを包む `$builtin` モジュールの関数では、特殊化した後の型から数えません。`'a` が関数型のとき、特殊化した `i64 -> 'a` は `i64 -> (unit -> i64) -> i64` になり、2 つと数えてしまうためです。
   - 「同じ数のとき」ではなく「その数以下のとき」にします。`\i -> …` の本体が別の関数を返すラムダは、呼び出しの中で本体が終わるので安全で、今も受理されています（受け入れ条件の 3 つ目のプログラム）。
2. **利用者の関数の判定にも同じ規則を入れる**。`is_serial_call_slot_under` が渡す引数の数を返すようにし、`body_uses_callback_serially` の `approved_closure_slot` もその数にします。`f` 自身を渡すときは `f` の引数の数を、`f` を使うラムダかクロージャを渡すときはそのラムダの引数の数を比べます。
3. 型検査の `can_pass_scoped_callback`（`src/check/checker_expr.rs` の 6040 行）は変えません。ここで外すと、`\id -> \next -> …` と書いたときと同じく、`stock` の代入の位置で「declare 'stock' with 'let mut'」という誤った助言の `E1014` になります。所有権検査の `E1005` は、ラムダの位置で理由を示します。
4. `docs/language/03-types-and-memory.md` の「排他借用フィールド」の A52 の文に、「ラムダの引数の数が、呼び出し先が渡す引数の数より多いときは、部分適用が残るので対象外」と書き足し、`node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs` の借用のページ（`ownership/borrowing.md`）の、スコープ付きのコールバックの段落にも同じ文を足します。
5. 回帰テストを足します。`tests/ownership.rs` の `scoped_callbacks_reject_escape_aliasing_reentrancy_and_concurrency` に「現状」のプログラムと「同じ原因のほかの形」を、受理する側のテストに受け入れ条件の 3 つのプログラムを足します。`tests/conformance/OWN/` には「現状」の 1 つ目を足し、`spec/rules/OWN.md` の `OWN-036` の行にそのファイル名を書き足します（`node scripts/check-spec.mjs` が対応を調べます）。
6. 1・2 をソースの複製に当てて、次のことを確かめました。
   - 「現状」と「同じ原因のほかの形」の誤ったプログラムは、どれもラムダの位置の `E1005` になります。`nested` のプログラムも同じです。受け入れ条件の正しいプログラムの出力は変わりません。
   - `examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` 303 個で、判定も診断も変わりません。
   - この修正と、GD62・GD63 の修正を一緒に当てた複製で、`cargo test --locked --lib ownership::` の 18 個、`suite_ownership` のうち `rc`・`parameter_conventions`・`ownership`・`types_ownership`・`param_facts`・`loop_growth`・`borrowed_records`・`user_drop` の 297 個、`node scripts/conformance.mjs` の 283 個のテストが、変更なしで通りました。
7. GB15 は、同じ関数の、直列と認める範囲を広げます。1 つずつマージし、後からマージする方で、両方の回帰テストが通ることを確かめます。GA74（`match` のパターンに書いた認識関数の呼び出しを調べない誤り）も `body_uses_callback_serially` の `E::Match` の分岐を変えるので、同じように 1 つずつマージします。

## 受け入れ条件

- [x] 1 つ目の `Main.tz` の `tsuzuri check` が、6 行 51 列の `E1005`（`capture_exclusive_in_reusable_function`）で失敗する。
- [x] 2 つ目の `Main.tz` が、10 行 25 列（`nested` に渡すラムダの前の `(`）の同じ `E1005` で失敗する。
- [x] 「同じ原因のほかの形」の 5 つの式に替えたプログラムと、`locked`・`update`、`start |> Array.update 0 (…)` と書いた `update` が、外側の変数を捕捉するラムダの位置の同じ `E1005` で失敗する。
- [x] 次の正しいプログラムは、今と同じように受理され、`-O0` と `-O3` で正しい値を表示する。
  - `let sums = new [i64] (4, \i -> …)` の本体で `total += i` として `total` を返し、`sums[1]`・`sums[2]`・`sums[3]`・`total` を表示する（`1 3 6 6`）
  - `let adders = new [i64 -> i64] (3, \i -> …)` の本体で `total += i` と `let base = total` の後に `\x -> x + base` を返し、`adders[1] 10` と `adders[2] 10` を表示する（`11 13`）
  - `def twice :: (i64 -> i64 -> i64) -> i64 = \f -> f 1 2 + f 3 4` に、`total += i` の後に `\x -> x + 1` を返す `\i -> …` を渡し、結果と `total` を表示する（`8 4`）
- [x] `examples/`・`benchmarks/`・`tests/fixtures/` のすべての `Main.tz` で、`tsuzuri check` の終了コードと診断が修正の前後で変わらない。（Phase 2 統合 T2 で全体を確認）
- [x] `cargo nextest run --locked --test suite_ownership`、`node scripts/conformance.mjs target/debug/tsuzuri --rule OWN-036`、`node scripts/check-spec.mjs` が通る。（T1 では `suite_ownership -- ownership` 25/25 と `OWN-036` 5/5・`check-spec.mjs` を確認、全 `suite_ownership` は Phase 2 統合 T2 で実施）

## 対象外

- 直列に使うコールバックを直列と認めず、正しいプログラムを拒否する誤り（コールバックを別の関数へ渡す関数、`List.fold`）。GB15 で直す。
- 関数の配列が残っている間に外側の変数を直接使えないこと。今と同じく `E1014` にする。

## 実装と検証（2026-12-25）

### 変更内容
- `src/ownership.rs`: `Checker::approved_exclusive_callback` を `bool` から `Option<usize>`（呼び出し先がコールバックへ渡すパラメータ数）へ変更。
- `src/ownership/call_facts.rs`: `builtin_serial_callback_arity`・`user_serial_callback_arity`・`serial_call_slot_arity` を追加し（組み込み関数と `$builtin` ラッパーは特殊化後の型ではなく `scheme()` からパラメータ数を取得）、`body_uses_callback_serially` の `approved_closure_slot` を `Option<usize>` 化して `E::Local`/`E::Closure`/`E::Lambda`/`E::NewArray`/`E::NewList` で渡される引数の数以下であることを検査。
- `src/ownership/checker_body.rs`: `eval_piped_arguments`・`serial_callback_arity`（旧 `is_serial_callback_slot`）・`eval_call`・`BinaryOp::Pipe`・`E::NewArray`/`E::NewList` が `Option<usize>` を設定し、`eval` の `E::Lambda`/`E::Closure` が捕捉を除いたパラメータ数が渡される数以下の場合のみ排他借用の捕捉を許可するよう変更。
- `docs/language/03-types-and-memory.md`: A52 の段落に部分適用が残るコールバックを除外する旨を追記（`docs/language.md` の再生成は Phase 2 統合で実施）。
- `tests/ownership.rs`: 拒否 10 件（`new [T]`/`new [|T|]`/`Array.init`/`FixedArray.init`/パイプ/`run_all`/`locked`/`update`/パイプ `update`/`nested`）を E2026・E2027 で、受理 3 件（`ga95 sums`/`ga95 adders`/`ga95 twice`）を native/wasm32 の `-O0`/`-O3` で追加。
- `tests/conformance/OWN/OWN-036-scoped-callback-partial-rejected.tz`, `spec/rules/OWN.md`, `spec/README.md`: 適合テストを追加し `check-spec.mjs --write` で同期。

### 検証結果
- `cargo fmt --all -- --check`: 成功。
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 警告 0 で成功。
- `node scripts/slot.mjs -- cargo build --locked --bin tsuzuri`: 成功。
- `node scripts/slot.mjs -- cargo test --locked --test suite_ownership -- ownership`: `25 passed; 0 failed`（native/wasm32 `-O0`/`-O3` を含む）。
- `node scripts/conformance.mjs target/debug/tsuzuri --rule OWN-036`: `5 tests, 5 ok, 0 failed`。
- `node scripts/check-spec.mjs`: 成功（0 errors）。

### Phase 2 統合への引き継ぎ
- `docs/language.md` 再生成、`_features/README.md` 更新、`examples/`・`benchmarks/`・`tests/fixtures/` 全件確認、全 `suite_ownership` およびフルワークスペース T2 検証は Phase 2 統合で実施。

### 変更ファイル
- `src/ownership.rs`
- `src/ownership/call_facts.rs`
- `src/ownership/checker_body.rs`
- `docs/language/03-types-and-memory.md`
- `spec/rules/OWN.md`
- `spec/README.md`
- `tests/conformance/OWN/OWN-036-scoped-callback-partial-rejected.tz`
- `tests/ownership.rs`
- `_features/_completed/GA95-partial-callbacks-keep-exclusive-captures.md`
- `_features/_completed/GA95-appendix-model.md`
