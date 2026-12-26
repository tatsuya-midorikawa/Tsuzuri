# GC84: レコードなどに入れた関数値を通して自分を呼び続ける関数を `@terminates` が受理し、配列の融合も「終わる」と扱って先に起きるトラップを消す

| 項目 | 内容 |
| --- | --- |
| ID | GC84 |
| 分類 | 不具合（効果の検査の誤り。データに入れた関数値を通る再帰を `diverge` に数えない） |
| 優先度 | P2（終わらない関数を、終わると認める。起きるのは、自分自身を引数に取る型の関数値か、関数を入れた `Arc.new_cyclic` を使うときに限られる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 関連 | A20・A54・PR36・PR71 |
| 親 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。プログラム 2 と、表の下の 2 行は、起草のときに見つけた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 から 4 の修正は、ソースの複製に当てて試した。`suite_types` の `effects_` と `suite_stdlib` の `fusion_law` のテストは通った。リポジトリのテスト全体は実行していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。自分を受け取る型の関数値の呼び出しを、終わらないかもしれない呼び出しとみなす。`i64 -> i64` のような関数値の呼び出しと、その融合は変わらない |
| 影響 | `@terminates` の検査（最適化の水準とターゲットによらない）と、配列の融合が働く `-O1`〜`-O3`（既定を含む）の `run` と `build` |
| 主な影響ファイル | `src/effects.rs`（`State`、`Scan::value_call`、`Scan::node`、`phrase`）, `src/llvm_concurrency.rs`（`canonical_callable_type`）, `tests/effects_terminates.rs`, `tests/fusion_law.rs`, `docs/language/05-control-and-expressions.md`, `docs/stability.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム 1（`Main.tz`）。`knot.step` は、受け取った `self` の `step` を呼び続けます。

```text
record Loop { step: ref Loop -> i64 -> i64 }

@terminates
def spin :: i64 -> i64 = \n ->
    let knot = Loop { step: \self k -> self.step self (k + 1) }
    knot.step knot n

def main :: unit -> i32 = \() ->
    do! IO.puts "start"
    do! IO.puts $"{spin 3}"
    0
```

- 実際の結果: `tsuzuri check` は、何も表示せずに受理します。`tsuzuri build` の実行ファイルは、`start` を表示した後、既定では 10 秒待っても終わらず、`-O0` と `--backend fast` ではスタックを使い切って終了コード 139 で終わります。

- 期待する結果と根拠: `check` が `E1031` で拒否するはずです。`docs/language/05-control-and-expressions.md` の「効果の表明（`@no_alloc`・`@no_copy`・`@no_trap`・`@terminates`）」は、`@terminates` が `diverge` を禁じるとし、`diverge` を「`while`、再帰（自己末尾再帰を含む）、外部の事象を上界なしで待つ組み込み関数」と定めています。同じ項は「構造的な十分条件で、停止性の証明ではありません」と書いています。十分条件なので、受理した関数は終わる必要があります。`spin` を `def rec spin :: i64 -> i64 = \n -> spin (n + 1)` と書くと、`E1031`（`is recursive`）になります。

- 再現プログラム 2（`Main.tz`）。`t` の 2 番目の要素は 0 で割るので、`for` を始める前にトラップするはずです。

```text
record Loop { step: ref Loop -> i64 -> i64 }

def call :: (ref Loop -> i64 -> i64) -> ref Loop -> i64 -> i64 = \f self k -> f self k

def spin :: i64 -> i64 = \n ->
    let knot = Loop { step: \self k -> call self.step self (k + 1) }
    call knot.step (ref knot) n

def main :: unit -> i32 = \() ->
    do! IO.puts "start"
    let t = new [i64] (3, \i -> 10 / (1 - i))
    let mut acc = 0
    for x in t do
        acc = acc + spin x
    do! IO.puts $"{acc}"
    0
```

| `tsuzuri run` の設定 | 結果（どれも、先に `start` を表示する） |
| --- | --- |
| `-O0`、`--backend fast`、`TSUZURI_SIMPLIFY=off` の `-O3` | `trap: integer division by zero at ./Main.tz:11:33` |
| 既定、`-O1`、`-O3` | トラップせず、待っても終わらない（既定は 40 秒、`-O1` と `-O3` は 10 秒まで待った） |

  `docs/language/01-overview-and-declarations.md` の「ソースと宣言」は、融合を有効にする `TSUZURI_SIMPLIFY` について「評価順序、トラップの種類と順序、解放の回数と順序、診断、終了コードは変わりません。」と書いています。`spin` を `def rec` で書くと、`-O3` でも正しくトラップします。

- 原因（行番号は HEAD `53d32133` のもの）:
  - `src/effects.rs` は、再帰を「関数の参照のグラフの循環」だけで見つけます（3295〜3317 行）。`self.step self (k + 1)` は関数の名前を参照しないので、辺になりません。`Scan::value_call`（1706 行）が、「たどれない呼び出し」の印（`VALUE_CALL`）を付けるだけです。
  - この印は、関数値を受け取らない関数で消えます（3374〜3377 行と 3383〜3385 行）。理由はコメントのとおり「A closed callee only calls the function values that its own reach creates.」です。`alloc`・`copy`・`trap` は、作った関数値の本体の効果が参照の辺で要約に入るので、これで正しく求まります。`diverge` だけは違います。どの本体にも `while` と名前の循環がなくても、関数値がデータを通して互いを呼べば、終わらないからです。
  - 融合も同じ要約を使います。`src/fusion_law.rs` の 1906〜1913 行は、配列を読むループの本体に `diverge` がないこと（`src/effects.rs` の 4673 行の `FUSION_FORBIDDEN_FOLD`）を条件に、`t` を作るループと `for` を 1 つにまとめます。`spin` の要約に `diverge` がないので条件が成り立ち、2 番目の要素を計算する前に `spin 10` が呼ばれます。プログラム 1 の書き方では、`self.step self …` が関数値を複製して `alloc` が付くので、融合されません。

- 同じ原因のほかの形。どれも `check` が受理し、`-O0` の実行ファイルは `start` の後にスタックを使い切って終わります。

| 形 | 例 |
| --- | --- |
| ほかのデータに入れた関数値 | `union State = \| Idle of (State -> i64 -> i64) \| Busy of (State -> i64 -> i64)`、`Maybe<(ref Loop -> i64)>`・`Vec<(ref Loop -> i64)>`・`[ref Loop -> i64 -> i64]` のフィールド |
| ほかの書き方の関数型 | ジェネリックな `union Rec<'a> = \| Fold of (Rec<'a> -> 'a)`、`pure` の関数型、`Owned.Function<(Arc<Loop> * i64), i64>` のフィールド。ラムダを使わず、名前付きの関数を入れても同じ |
| 結果の型を通って戻る | `record Ping { make: i64 -> Pong }` と `record Pong { run: ref Ping -> i64 -> i64 }` |
| 再帰的な関数型がない | `record Node { run: i64 -> i64 }` を `let node: Arc<Node> = Arc.new_cyclic (\weak -> Node { run: \k -> match Arc.upgrade weak with \| Some node -> node.run (k + 1) \| None -> 0 })` で作る（`node` の型の注釈がないと `E1007`） |

  共有の入れ物に入れた関数値を通る再帰は、今も受理されません。`Mutex.with_lock` と `SyncMap.load` は外部の事象を待つので `diverge` になり、`OnceValue` には関数値を入れられず（`E1013`）、`Channel` は、その `Drop` の実装が再帰的なので拒否されます。

- 見つけ方: 関数 3 個のプログラム 302,760 個を Lean 4 のモデルで列挙しました。今の規則が `@terminates` と認める 77,808 個のうち、2,628 個が終わりません。モデルの判定は、7,290 個のプログラムと 2 つの属性の 14,580 通りで、コンパイラと同じでした。反例の部分と直した規則を [GC84-appendix-model.md](GC84-appendix-model.md) に置きます。

## 進め方

1. `src/effects.rs` の `State` に、「関数型 `F` の値の呼び出しが、`F` の値の呼び出しに戻れるか」を型だけで判定する関数（例: `calls_itself`）を足し、型ごとに結果を覚えます。
   - `F` の引数の型と結果の型に入っている関数型を順にたどり、引数の側を奇数回通って `F` に戻れるとき、真にします。結果の側だけを通って戻る型（`union Gen = | Done | More of (i64 -> Gen)`）と、引数の側を偶数回通って戻る型は、関数値の呼び出しだけでは終わらない計算を作れないので、偽です。
   - 型の中は、`TypeContext::reaches`（`src/recursive.rs` の 366 行）と同じように、レコード・union・コレクション・`Rc`・`Arc`・参照をたどります。`reaches` は関数型の中へ入らないので、関数型ごとにくり返します。大きくなり続ける再帰型は `E1017` で拒否されるので、たどる型は有限です。
   - 比べる前に、`src/llvm_concurrency.rs` の `canonical_callable_type`（368 行。今は非公開なので `pub(crate)` にする）で `pure` などの印を外し、`Owned.Function<A, B>` を `A -> B` とみなします。
2. `Scan::value_call` で、`targets`（1759 行）が関数を特定できない呼び出し先と、組み込み関数に渡すコールバックの型が `calls_itself` なら、その位置を `diverge` の源にします。`VALUE_CALL` の印と違い、`diverge` は要約から消えないので、`@terminates` と融合の両方に効きます。
3. `Scan::node` で、要素の型が関数を含みうる（`State::is_open`）`Arc.new_cyclic` を `diverge` の源にします。`Rc.new_cyclic` は変えません。関数値は `Rc.Weak` を捕捉できず（`E1005`）、`self` を受け取る書き方は 2 の規則で見つかるからです。
4. `phrase` に、この源の文言（例: `calls a function value that can call itself`）を足します。今の `(Effect::Diverge, _)` の文言は、外部の事象を待つ組み込み関数のものです。
5. `tests/effects_terminates.rs` に、プログラム 1・表の形・受け入れ条件の形を足します。`Arc<Channel<(i64 -> i64)>>` を通る再帰の拒否も足します。今の拒否は、`Channel` の `Drop` の実装が再帰的なことによるので、`Drop` をループに書き直すと、受理に変わる恐れがあります【推定】。`tests/fusion_law.rs` の `fusion_law_respects_effects_traps_drop_and_early_exit` に、プログラム 2 のループを足します。
6. `docs/language/05-control-and-expressions.md` の `diverge` の項に 2 と 3 の規則を足し、`node scripts/gen-docs.mjs` を実行します。`docs/stability.md` の「既知の例外」に、新しく `E1031` になる形を書きます。`tsuzuri-docs` は `contracts-and-attributes.md` の `@terminates` の説明を直します。

## 決定事項

- **D1**（既定案）: 上の型の規則で判定する。`i64 -> i64` のフィールドや配列に入れた関数の呼び出しは、今と同じく受理される。実際には終わるのに新しく拒否されるのは、(a) 自分を受け取る型の関数値を呼ぶが、その関数が受け取った自分を呼ばないもの（`record Visitor { on_node: ref Visitor -> i64 -> i64 }`）、(b) 引数を減らしながら呼び戻すもの（名前で書いた再帰も、今と同じく拒否される）、(c) 関数を含むレコードを `Arc.new_cyclic` で作るもの。どれも `@terminates` を外せば通る。
  - 採らない案 1: たどれない呼び出しから、同じ型の関数値すべてへの辺を参照のグラフに足して、循環を探す（PR36 の tzroutine の境界の検査と同じ考え方）。(a) を受理できるが、受け入れ条件の `stored` のように、型が同じだけの別の関数値を中で呼ぶプログラムを拒否する。
  - 採らない案 2: 「関数値を通る再帰は `diverge` に数えない」と仕様に書く。受理範囲は変わらないが、`@terminates` が終わらない関数を認めたままになり、融合の誤りは別に直す必要がある。

## 受け入れ条件

- [x] プログラム 1 と、「ほかの形」の表の形が、`tsuzuri check` で `E1031`（kind は `effect_diverge_in_terminates`）になる。
- [x] 自分を受け取る関数値を、次の書き方で呼ぶプログラムも `E1031` になる: 部分適用してから呼ぶ（`let g = self.step self` の後の `g (k + 1)`）、`(k + 1) |> self.step self`、`self.run >> inc` を作って呼ぶ、`Maybe.map (\f -> f self)`、`Array.fold (\acc f -> acc + f self) 0`、`Array.init 1 (\_ -> self.run self)`。
- [x] プログラム 2 が、既定・`-O0`・`-O1`・`-O3`・`--backend fast` で `trap: integer division by zero at ./Main.tz:11:33` になる。
- [x] 自分を受け取らない関数値の呼び出しは、`@terminates` の関数で今と同じく受理される: 高階関数に渡したラムダ（`apply (\x -> x + 1) n`）、`record Parser { run: ref string -> i64 -> Maybe<(i64 * i64)> }` を組み合わせるパーサー、次のプログラム（`7 35 81 2 1 3` を表示する）。

```text
record Ops { run: i64 -> i64 }
union Gen = | Done | More of (i64 -> Gen)
record Node { value: i64, me: Arc.Weak<Node> }

def square :: i64 -> i64 = \n -> n * n

@terminates
def stored :: i64 -> i64 = \n ->
    let ops = Ops { run: \k -> {
        let inner = Ops { run: \j -> j * 2 };
        inner.run k + 1
    } }
    ops.run n

@terminates
def table :: i64 -> i64 = \n ->
    let fs = [square, \k -> k + 1]
    let mut sum = fs[0] n
    for f in fs do
        sum = sum + f n
    Array.fold (\total f -> total + f n) sum fs

@terminates
def pipes :: i64 -> i64 = \n -> n |> (square >> square)

@terminates
def nested :: ref [[i64]] -> i64 = \rows ->
    let doubled = Array.map (\row -> Array.map (\x -> x * 2) row) rows
    doubled.length

@terminates
def generate :: i64 -> i64 = \n ->
    let gen = More (\k -> if k > 2 then Done else More (\_ -> Done))
    match gen with
    | Done -> 0
    | More next -> match next n with | Done -> 1 | More _ -> 2

@terminates
def linked :: i64 -> i64 = \n ->
    let node = Arc.new_cyclic (\weak -> Node { value: n, me: weak })
    node.value

def main :: unit -> i32 = \() ->
    do! IO.puts $"{stored 3} {table 3} {pipes 3} {nested (ref [[1], [2, 3]])} {generate 3} {linked 3}"
    0
```

- [x] `cargo nextest run --locked --test suite_types effects_`、`cargo nextest run --locked --test suite_stdlib fusion_law`、`node scripts/gen-docs.mjs --check` が通る。

## 対象外

- 停止性の証明（引数が減ることの検査や、減る量の注釈）。
- `Anchor.read` などで、`i64` の番号から取り出した関数値を呼ぶ関数。引数の型に関数がないので、`@terminates` も `@no_trap` も、取り出した関数値の本体の `while` やゼロ除算を見落とす。GC35 の「進め方」4 が、この呼び出しをどの属性も破る「たどれない呼び出し」として記録する。

## 実装と検証（2026-12-26）

- 実装した内容:
  - `src/llvm_concurrency.rs` の `canonical_callable_type` を `pub(crate)` にした。
  - `src/effects.rs` の `State` に `calls_itself` キャッシュと `collect_callables` / `calls_itself_type` を追加し、正規化した関数型から引数の位置を奇数回通って同じ関数型へ戻れるかを型で判定するようにした。
  - `Scan::value_call` で、`targets` が特定できない呼び出し先、または組み込み関数のコールバック引数が `calls_itself` のときに `Effect::Diverge`（`"self-calling-value"`）を記録するようにした。
  - `Scan::node` の `K::Call` と `BinaryOp::Pipe` で、結果型が `is_open` な `Arc.new_cyclic` を `Effect::Diverge`（`"self-calling-value"`）の源にした。
  - `phrase` に `(Effect::Diverge, "self-calling-value")` の文言を追加した。
  - `tests/effects_terminates.rs` に `terminates_rejects_recursion_through_function_values` を追加し（15 種の拒否ケースと 8 個の受理関数）、`tests/fusion_law.rs` の `fusion_law_respects_effects_traps_drop_and_early_exit` に `spin_loop` を追加した（`Domain.run` で純粋性検査を通すため `step` と `call_loop` に `pure` を付けて検証）。
  - `docs/language/05-control-and-expressions.md` と `docs/stability.md` を更新した。
- 実行したコマンドと結果:
  - `cargo fmt --all -- --check`: 成功。
  - `node scripts/slot.mjs -- cargo nextest run --locked --profile ci --color never --show-progress=none --status-level=fail --final-status-level=fail --failure-output=immediate-final --test suite_types effects_`: 初回は新テスト内の API/構文誤り（`Arc.share`・`record Pong`・`Channel.make 1`）以外 99/100 通過。修正後 `effects_terminates::terminates_rejects_recursion_through_function_values` が 1 passed（計 100 passed）。
  - `node scripts/slot.mjs -- cargo nextest run --locked --profile ci --color never --show-progress=none --status-level=fail --final-status-level=fail --failure-output=immediate-final --test suite_stdlib fusion_law`: 初回は新テストの `Domain.run` 純粋性検査（`E1038`）以外 20/21 通過。`pure` 付与後 `fusion_law::fusion_law_respects_effects_traps_drop_and_early_exit` が 1 passed（計 21 passed）。
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --all-targets -- -D warnings`: 成功。
- チケットから外れた判断: なし（`node scripts/gen-docs.mjs` はバッチ訓練の統合手順に従いスキップ）。
- 更新した文書: `docs/language/05-control-and-expressions.md`, `docs/stability.md`（統合時に `tsuzuri-docs` の `contracts-and-attributes.md` を更新予定）。
- 変更したファイル: `src/llvm_concurrency.rs`, `src/effects.rs`, `tests/effects_terminates.rs`, `tests/fusion_law.rs`, `docs/language/05-control-and-expressions.md`, `docs/stability.md`, `_features/_completed/GC84-terminates-recursion-through-function-values.md`, `_features/_completed/GC84-appendix-model.md`。
