# GB34: 既定の最適化で、捕捉のないローカルな `let rec` がループにならずスタックがあふれ、関数値を介した再帰呼び出しは逆にループになって `Drop` が早く動く

| 項目 | 内容 |
| --- | --- |
| ID | GB34 |
| 分類 | 不具合（末尾呼び出しの種類。簡約器が、名前での呼び出しと関数値を介した呼び出しを書き換え合う） |
| 優先度 | P1（1 回ごとに文字列などを作る末尾再帰のローカル関数が、約 100,000 回でスタックオーバーフローになる。仕様は 1,000,000 回でもスタックを使わないと約束している。関数値を介した再帰では、`Drop` の本体が、仕様と違う時点で動く） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) |
| 関連 | PR70・PM09・GA30・B09・PR69 |
| 親 | [PW14](../../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 と 2 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様に書いてある末尾呼び出しの扱いに戻す修正で、言語の意味も文書の約束も変えない） |
| 影響 | 型付き AST の簡約（PR70）が動く `-O1`〜`-O3`（既定を含む）の `run`・`build`。`-O0`・`-Os`・`-Oz` と `--backend fast` は正しい |
| 主な影響ファイル | `src/llvm_simplify.rs`（`is_known_fn_allowed`、`run`）, `src/llvm.rs`（`lower_std_builders`、`emit_program_in_sections`）, `tests/fixtures/local_recursion/Main.tz`, `tests/fixtures/simplify/Main.tz`, `tests/fixtures/stack/Main.tz`, `tests/features.mjs`, `tests/stack.mjs`, `tests/simplify.rs`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

末尾呼び出しは、呼び先が関数の名前か、関数値かで扱いが違います。自分自身を名前で呼ぶ末尾呼び出しはループに、同じ再帰グループのほかの関数を名前で呼ぶ末尾呼び出しは「保証された末尾呼び出し」になり、どちらも、残っている値を呼び出しの前に解放します。関数値を介した呼び出しは通常の呼び出しで、値は呼び出しが戻った後に解放します。
簡約器は、呼び先が分かっている呼び出しを組み立て直すときに、この 2 つを区別しません。行番号は HEAD `53d32133` のものです。

### A. 捕捉のないローカルな `let rec` が、ループにならない

- 再現プログラム（`Main.tz`）:

```text
// 1 から 1,000,000 までの数の、桁数の合計
def digits :: unit -> i64 = \() ->
    let rec count = \n total ->
        if n == 0 then total
        else
            let text = $"{n}"
            count (n - 1) (total + text.length)
    count 1000000 0

def main :: unit -> i32 = \() ->
    Debug.print (digits ())
    0
```

- 実際の結果:

| コマンド | 結果 |
| --- | --- |
| `tsuzuri run Main.tz`（既定）、`-O1`、`-O2`、`-O3` | `trap: stack overflow`（`E2005`、SIGABRT） |
| `-O0`、`-O0 --backend fast`、既定で `TSUZURI_SIMPLIFY=off` | `5888896`（正しい） |

  1,000,000 を引数にすると、native の `-O3` は 50,000 回では動き、100,000 回であふれます。wasm32 の `-O3` は 50,000 回でもあふれます。

- 期待する結果と根拠: `docs/language/06-numerics-recursion-abi.md` の「ローカルな `let rec`」は、同じ回数を約束しています。
  - 「グループを定義した本体からクロージャとして呼んだときも最初の反復からループになり、各反復のローカルは次の反復へ進む前に解放されます。`-O0` でも変わらず、深さ 1,000,000 の再帰もスタックを使いません。」
  - 「グループのほかのメンバーへの末尾呼び出しは、グループが何も捕捉しないとき（上の `parity`）に限り、トップレベルの関数と同じく[保証された末尾呼び出し](../../docs/language/06-numerics-recursion-abi.md#再帰とスタック)です。」

- 原因: ローカルな `let rec` の関数は、`$lambda` のモジュールの関数に持ち上げられ、自分自身への呼び出しは名前での呼び出し（`Function(User(id))`）になります。簡約器の `apply_known_call`（`src/llvm_simplify.rs`、2291 行）は、展開しない呼び出しを `materialize`（744 行）で作り直します。`materialize` は、捕捉のない `$lambda` の関数を、元の呼び先が名前でも `Closure(id, [])` と書きます（756〜763 行）。
  ループを作る判定（`src/self_tail.rs` の `is_self_callee`、233 行）は `Function(User(id))` だけを自分自身への呼び出しと見なすので、ループが作られません。相互再帰のグループを数える `tail_groups`（`src/llvm_escape.rs`、573 行）もクロージャを数えないので、グループのほかのメンバーへの呼び出しから `musttail` がなくなります。
  書き換えた本体が使われるのは、簡約器がその関数の本体のどこかを変えたときです（`simplify_function`、367 行）。式が 1 つだけのブロックを外すことも変更に数えるので、本体を次の行から書いた普通の形で起きます。

- 同じ原因のほかの形:
  - 相互再帰のグループ `let rec even = … and odd = …` も、1 回ごとに文字列を作ると 1,000,000 回であふれる。
  - 何かを捕捉する `let rec` とトップレベルの `def rec` は、どちらも正しくループになる。1 回ごとに解放する値がない関数と、`[n, n + 1]` のような短い配列だけを作る関数は、LLVM が自分でループにするので、native の `-O3` では動く。
  - `Drop` を実装した値を 1 回ごとに作ると、解放の順が逆になる。次のプログラムは、`-O0` では（`down` をトップレベルの `def rec` に書くと既定でも）`leave 3`、`leave 2`、`leave 1` の順、既定では `leave 1`、`leave 2`、`leave 3` の順に表示する。すべての値が最後まで残るので、メモリの使用量も回数に比例する。`let _level` を `if` の前に書くと、簡約器が本体を変えないので、正しい順になる。

```text
record Level { depth: i64 }
instance Drop<Level> { fn drop level = Debug.print $"leave {level.depth}" }

def main :: unit -> i32 = \() ->
    let rec down = \n ->
        if n == 0 then 0
        else
            let _level = Level { depth: n }
            down (n - 1)
    Debug.print (down 3)
    0
```

### B. 関数値を介した再帰呼び出しがループに変わり、`Drop` が早く動く

- 再現プログラム（`Main.tz`）:

```text
record Level { depth: i64 }
instance Drop<Level> { fn drop level = Debug.print $"leave {level.depth}" }

def step :: (i64 -> i64) -> i64 -> i64 = \next n -> next n

def rec walk :: i64 -> i64 = \n ->
    let _level = Level { depth: n }
    if n == 0 then 0 else step walk (n - 1)

def main :: unit -> i32 = \() ->
    Debug.print (walk 2)
    0
```

- 実際の結果: 既定・`-O1`〜`-O3` は `leave 2`、`leave 1`、`leave 0`、`0` の順、`-O0`・`-O0 --backend fast`・`TSUZURI_SIMPLIFY=off` は `leave 0`、`leave 1`、`leave 2`、`0` の順（正しい）に表示します。

- 期待する結果と根拠: `walk` が呼ぶのは `step` で、`walk` ではありません。`_level` は、`step` が戻るまで残るはずです。`docs/language/06-numerics-recursion-abi.md` の「再帰とスタック」は、ループにする条件を「関数自身の直接の呼び出しが関数の最終結果となる「末尾呼び出し（tail call）」である場合」とし、その場合に限って、「`Drop` を実装したローカル値の解放時点が「呼び出しからの復帰後」ではなく「次反復へのジャンプ直前」になります」と書いています。保証された末尾呼び出しにも、「関数値（クロージャ）を介した呼び出しと部分適用は対象外です」とあります。

- 原因: 簡約器は、仮引数 `next` が `walk` だと分かると（`extract_known`、558 行）、`step` の本体の `next n` を `walk n` という名前での呼び出しに作り直します。それが `walk` の末尾にあるので、コード生成は自分自身への末尾呼び出しと見なし、`_level` を解放してから先頭へジャンプします（`src/llvm/emitter_expr.rs` の `emit_self_tail_jump`、2241 行）。

- 同じ原因のほかの形: 次の形は、どれも `Drop` が早く動きます。

| 形 | 例 |
| --- | --- |
| ローカル変数に入れた関数 | `let next = walk` の後の `next (n - 1)` |
| パイプ | `(n - 1) \|> step walk`（`step` の 1 つ目の引数を `own (i64 -> i64)` にしたもの） |
| レコードのフィールドにある関数 | `let rule = Rule { apply: walk }` の後の `rule.apply (n - 1)` |
| 合成 | `(dec >> walk) n` |
| 相互再帰 | `even` の `step odd (n - 1)` と、`odd` の `step even (n - 1)` |
| 標準ライブラリの関数（`tsuzuri build` だけ） | `Some (n - 1) \|> Maybe.bind walk`（`walk` は `Maybe<i64>` を返す） |

  - 最後の形は、`tsuzuri run` では正しい順です。`run` は標準ライブラリの関数を展開しないので、同じプログラムの `run` と `build` の結果が違います。
  - `step (\k -> walk k) (n - 1)`、`let next = \k -> walk k` の後の `next (n - 1)`、部分適用した `walk` の呼び出しは、今も正しい順です。

### C. 相互再帰の片方の呼び出しが簡約で消えると、もう片方の末尾呼び出しが保証を失う

- 再現プログラム（`Main.tz`）:

```text
record Part { id: i64 }
instance Drop<Part> { fn drop part = Debug.print $"release {part.id}" }
union Mode = Once | Again

def rec first :: i64 -> i64 = \n ->
    let _part = Part { id: n }
    second (n + 1)
and second :: i64 -> i64 = \n ->
    Debug.print "second"
    let mode = Once
    match mode with
    | Once -> n
    | Again -> first n

def main :: unit -> i32 = \() ->
    Debug.print (first 1)
    0
```

- 実際の結果: 既定・`-O1`〜`-O3` は `second`、`release 1`、`2` の順、`-O0`・`-O0 --backend fast`・`TSUZURI_SIMPLIFY=off` は `release 1`、`second`、`2` の順（正しい）に表示します。

- 期待する結果と根拠: `first` の `second (n + 1)` は、同じ再帰グループの関数を名前で呼ぶ末尾呼び出しです。「再帰とスタック」によると、保証は最適化レベルによらず、「`Drop` を実装した値のデストラクタは、保証された末尾呼び出しでは呼ばれた関数が動く前に、そうでない呼び出しでは動いた後に実行されます」。

- 原因: `src/llvm.rs` は、簡約器が動いた後の関数から再帰グループを数えます（3826〜3827 行）。簡約器が `match` の `Again` のアームを消すと、`second` は `first` を呼ばなくなり、2 つの関数は同じグループではなくなります。`guaranteed_tail`（`src/llvm/emitter_expr.rs`、2047 行。グループの比較は 2122 行）が保証を断ります。グループを出た呼び出しは戻ってこないので、スタックはあふれません。変わるのは `Drop` の時点だけです。

### 見つけ方

簡約器のモデルは再帰を持たないので、反例のモデルはありません。次の比較で見つけました。

- A: 同じ本体を、ローカルな `let rec` とトップレベルの `def rec` に書いたプログラムの組を作り、解放の記録を比べました。224 個のローカル関数のうち 48 個で、既定の結果だけが違いました。
- B: 簡約器のソースを読んで見つけ、再帰する関数を含む無作為なプログラムでも同じ違いを確かめました。
- C: 所有する値を引数に持つ相互再帰の無作為なプログラム 228 個のうち 7 個で、既定の結果だけが違いました。

## 進め方

1. 再帰グループを、簡約器が動く前に数えます。`lower_std_builders`（`src/llvm.rs`、2992 行）で、`run_direct_io` の後、最初の `simplify::run` の前に `escape::tail_groups` を呼び、その表を簡約器とコード生成の両方へ渡します。簡約器が作る関数（表の長さ以降の番号）は、1 つずつ別のグループにします。コード生成は、3826 行で数え直さずにこの表を使います。これで C が直ります。

2. 簡約器で、いま書き換えている関数と同じグループの関数を、「呼び先が分かっている関数値」として扱わないようにします。書き換えている関数の番号を `simplify_function` で覚え、`is_known_fn_allowed`（393 行）で、グループが同じなら `false` を返します。`extract_known` の 3 つの形（名前、クロージャ、部分適用）はすべてこの関数を呼ぶので、1 箇所の変更で済みます。
   - 名前での呼び出しは `Function(User(id))` のまま残るので、A が直ります。
   - 関数値を介した呼び出しは、関数値を介した呼び出しのまま残るので、B が直ります。
   - 簡約の前のグループを使うので、`step walk` のように名前を値として使うだけの関数も同じグループに入ります。`\k -> walk k` のようにラムダの中だけで呼ぶ関数は別のグループなので、今と同じように展開されます。

   `materialize` がいつも `Function(User(id))` を返す案と、`is_self_callee` が `Closure(id, [])` も受け入れる案は、A だけを直し、`let next = count` の後の `next (n - 1)` を新しくループに変えるので（B の誤り）採りません。

3. 回帰テストを足します。
   - `tests/fixtures/local_recursion/Main.tz` と `tests/features.mjs` の `local_recursion`: A の `count` を、回数を引数に取る `export def` にし、`1000000` で `5888896` を返すことを確かめる。native と wasm32 の `-O0`・`-O3` で実行される。
   - `tests/fixtures/stack/Main.tz` と `tests/stack.mjs`: 1 回ごとに文字列を作るローカルな相互再帰のグループを足す（`guaranteedCalls` の数も増やす）。native の `-O0`・`-O3`・`--backend fast` と、wasm32 の `--wasm-feature tail-call` で実行される。wasm32 の既定のビルドは、保証された末尾呼び出しを持たないので、修正の後も 1,000,000 回であふれる。`local_recursion` には入れない。
   - `tests/fixtures/simplify/Main.tz` と `tests/features.mjs` の `simplify`: B の各形と C を、解放の順をログの数字で返す `export def` にする（`tests/fixtures/slot_forwarding/Main.tz` の `Token` と同じ書き方）。
   - `tests/simplify.rs`: A の関数の IR に自分自身への `call` がなく `br label %loop` があること、文字列を作る相互再帰のグループの IR に `musttail` が残ることを確かめる。

4. `docs/architecture/04-ownership-and-lowering.md` の簡約の規則 A〜F の段落に、2 の条件とグループを数える時点を書き、`node scripts/gen-docs.mjs` を実行します。言語仕様は変えません。

5. `walk` の中の `Array.map walk children` のように、自分自身を高階関数へ渡す呼び出しは、簡約器では展開されなくなります。修正を（GB31・GB33・GB45 の修正と一緒に）当て、`benchmarks/`・`examples/`・`tests/fixtures/` の `Main.tz` のうち `-O3 --emit llvm` でビルドできる 249 個の IR を比べると、この規則で変わった関数はありませんでした。

## 受け入れ条件

- [x] A の `Main.tz` は、`tsuzuri run` の既定・`-O0`・`-O1`・`-O2`・`-O3`・`-O0 --backend fast` で `5888896` を表示する。
- [x] A の `count` は、wasm32 の `-O0`・`-O3` でも 1,000,000 回を終える（`node tests/features.mjs target/debug/tsuzuri local_recursion`）。
- [x] 文字列を作るローカルな相互再帰のグループは、1,000,000 回を native の `-O0`・`-O3`・`-O0 --backend fast` と、wasm32 の `--wasm-feature tail-call` の `-O0`・`-O3` で終える（`node tests/stack.mjs target/debug/tsuzuri`）。
- [x] ローカルな `down 3` のプログラムは、上の 6 通りで `leave 3`、`leave 2`、`leave 1`、`0` の順に表示する。
- [x] B の `Main.tz` は、上の 6 通りで `leave 0`、`leave 1`、`leave 2`、`0` の順に表示する。表の各形も `-O0` と同じ順になり、`Maybe.bind` の形は `tsuzuri run` と `tsuzuri build` の結果が同じになる。
- [x] C の `Main.tz` は、上の 6 通りで `release 1`、`second`、`2` の順に表示する。
- [x] 再帰しない関数へ関数値を渡す呼び出しと、`step (\k -> walk k) (n - 1)` のようにラムダを渡す呼び出しは、今と同じように展開される。修正の前からある `tests/fixtures/simplify` の関数の `-O3 --emit llvm` の出力は、1 バイトも変わらない。
- [x] `cargo test --locked --lib llvm::simplify::`、`cargo nextest run --locked --test suite_codegen`、`cargo nextest run --locked --test suite_frontend local_recursion::`、`node tests/stack.mjs target/debug/tsuzuri` が通る。

## 対象外

- `Maybe { }`・`Result { }` の最後の `return!` が、自分自身への末尾呼び出しになること（GB45）。簡約器より前の別のパスで起きる。
- 引数の解放の順（GA70 と GB33）と、保証された末尾呼び出しの条件の誤り（GD04）。
- `src/llvm_simplify.rs` のほかの不具合。同じファイルを変えるので、1 つずつマージする。

## 実装と検証（2026-12-25）

### 変更内容
- `src/llvm.rs`: `lower_std_builders` で `io_direct::run_direct_io` の直後・最初の `simplify::run` の前に `escape::tail_groups` を計算し、簡約器とコード生成（`emit_program_in_sections`）の両方へ渡すよう変更。`simplify::run` が新規作成した `$lambda` には `tail_groups.len()..simplified.functions.len()` の単独グループ番号を追加し、再計算による相互再帰グループの消失（C）を防止。`emit_program_in` / `emit_program_in_sections` のテスト呼び出し（`src/llvm/tests.rs`）には `None` を渡すよう更新。
- `src/llvm_simplify.rs`: `run` に `tail_groups: &[usize]` パラメータを追加（`Simplifier<'a, 'g>` で戻り値のライフタイム `'a` から分離）、`simplify_function` で `self.current_fn = id` を記録し、`is_known_fn_allowed` で `self.tail_group(id) == self.tail_group(self.current_fn)` のとき `false` を返すよう変更。捕捉のないローカル `let rec` の名前呼び出し保持（A）と、関数値経由の再帰呼び出しの直接化防止（B）を実現。モジュール内の 3 つのユニットテスト呼び出しも `&escape::tail_groups(...)` を渡すよう更新。
- `docs/architecture/04-ownership-and-lowering.md`: 簡約の規則 A〜F の段落に、`escape::tail_groups` の計算時点・新規 `$lambda` の単独グループ付与・同一グループの `is_known_fn_allowed` 除外を追記（`docs/architecture.md` の再生成は Phase 2 統合時に実施）。
- 回帰テスト:
  - `tests/fixtures/local_recursion/Main.tz`, `tests/features.mjs` (`local_recursion`): `digit_sum`（`1000000` -> `5888896`）を追加。
  - `tests/fixtures/stack/Main.tz`, `tests/stack.mjs`: 文字列生成を行うローカル相互再帰 `stack_local_string`（`1000000` -> `5888896`）および C の回帰 `stack_gb34_c`（`1` -> `192`）を追加し、`guaranteedCalls` を `5` から `8` へ更新（既定 WASM は保証された末尾呼び出しを持たないため C は `stack` に配置）。
  - `tests/fixtures/simplify/Main.tz`, `tests/features.mjs` (`simplify`): `gb34_down`（`3210`）および B の全 7 形式（`gb34_b_step`, `gb34_b_local`, `gb34_b_pipe`, `gb34_b_field`, `gb34_b_comp`, `gb34_b_mutual`, `gb34_b_maybe`、すべて `1230`）を `Gb84Token` の解放ログで追加。
  - `tests/simplify.rs`: `gb34_preserves_tail_call_kinds_and_still_inlines_lambda_wrappers` を追加し、A の自己末尾ループ化（`br label %loop`、自己 `call` なし）、ローカル相互再帰の `musttail call` 保持（2 件）、`step walk_direct` の非ループ化、`step (\k -> walk_lambda k)` の展開維持、C の `musttail call` 保持を検証。

### 検証結果
- `tests/fixtures/simplify` の修正前後 `-O3 --emit llvm` diff: バイト単位で完全一致（`BYTE-FOR-BYTE IDENTICAL`、20,219 行）。
- 再現プログラム（A, `down`, B, C, `b_local`, `b_pipe`, `b_field`, `b_comp`, `b_mutual`, `b_maybe`）を既定・`-O0`・`-O1`・`-O2`・`-O3`・`-O0 --backend fast`（`b_maybe` は `build -O3` も含む）で実行し、全件期待出力を確認。
- `cargo fmt --all -- --check`: 成功。
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 警告 0 で成功。
- `node scripts/slot.mjs -- cargo test --locked --lib llvm::simplify::`: `16 passed; 0 failed`。
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_codegen`: 終了コード 0。
- `node scripts/slot.mjs -- cargo test --locked --test suite_codegen -- simplify`: `15 passed; 0 failed`。
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_frontend local_recursion::`: 終了コード 0。
- `node scripts/slot.mjs -- cargo test --locked --test suite_frontend -- local_recursion::`: `15 passed; 0 failed`。
- `node tests/features.mjs target/debug/tsuzuri local_recursion simplify`: `local_recursion` 133 件・`simplify` 112 件すべて通過（native/WASM の `-O0`/`-O3`）。
- `TSUZURI_OBJDUMP=/opt/homebrew/Cellar/llvm/23.1.7_1/bin/llvm-objdump node tests/stack.mjs target/debug/tsuzuri`: 全項目通過（native `-O0`/`-O3`/`--backend fast -O0`、wasm32 既定、wasm32 `--wasm-feature tail-call` `-O0`/`-O3`、キャッシュ分離、無効オプション拒否）。

### チケットからの差分・Phase 2 への引き継ぎ
- C の実行時テストは、既定の WASM ビルドが保証された末尾呼び出しを持たないため（`simplify` fixture の WASM `-O0` で `912` になる）、`tests/fixtures/stack/Main.tz`（`stack_gb34_c`）と `tests/stack.mjs` に配置した。IR 検証は `tests/simplify.rs` にも追加した。
- `docs/architecture.md` の再生成（`node scripts/gen-docs.mjs`）、`_features/README.md` 更新、フルワークスペース T2 検証は Phase 2 統合時に実施する。

### 変更ファイル
- `src/llvm.rs`
- `src/llvm_simplify.rs`
- `src/llvm/tests.rs`
- `docs/architecture/04-ownership-and-lowering.md`
- `tests/fixtures/local_recursion/Main.tz`
- `tests/fixtures/stack/Main.tz`
- `tests/fixtures/simplify/Main.tz`
- `tests/features.mjs`
- `tests/stack.mjs`
- `tests/simplify.rs`
- `_features/_completed/GB34-simplifier-keeps-tail-call-kinds.md`
