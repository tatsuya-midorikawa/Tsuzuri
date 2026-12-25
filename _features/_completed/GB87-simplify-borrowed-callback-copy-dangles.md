# GB87: 借りた関数 `ref f` をそのまま返す関数を呼ぶと、既定の最適化で、結果が解放済みのコピーを指し、呼び出すとクラッシュする

| 項目 | 内容 |
| --- | --- |
| ID | GB87 |
| 分類 | 不具合（メモリ安全性。型付き AST の簡約が、借りた関数値を、寿命の短いコピーに置き換える） |
| 優先度 | P1（既定の設定で、安全なコードが SIGSEGV かトラップで終わるか、誤った値を返す。ただし、起きるのは、`ref (A -> B)` を受け取り、同じ参照を返す関数に限る） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) |
| 関連 | PR70・GA70（同じ `inline_call` を変えるので、1 つずつマージする） |
| 親 | [PW14](../../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。簡約器のほかの 3 つの修正も当てた状態で、`cargo test` の `llvm::simplify::`・`simplify::`・`fusion_law::` と、`tests/features.mjs` の `simplify` は通った。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様どおりの値に戻す修正で、言語の意味も文書の約束も変えない） |
| 影響 | 型付き AST の簡約（PR70）が動く `-O1`〜`-O3`（既定を含む）の `run`・`build`。native と wasm32 の両方。`-O0`・`-Os` と `--backend fast` は正しい |
| 主な影響ファイル | `src/llvm_simplify.rs`（`inline_call`）, `tests/fixtures/simplify/Main.tz`, `tests/features.mjs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
// `action` をそのまま返す
def traced :: ref (i64 -> i64) -> i64 -> ref (i64 -> i64) = \action id ->
    do! IO.puts $"call {id}"
    action

def run :: i64 -> i64 -> i64 = \a b ->
    let scale = \x -> x * a + b
    let action = traced (ref scale) 1
    (deref action) 10 * 1000 + (deref action) 100

def main :: Array<string> -> i32 = \args ->
    do! IO.puts $"run {run (7 + args.length) 5}"
    0
```

- 実際の結果:

| コマンド | 出力 | 終了コード |
| --- | --- | --- |
| `tsuzuri run Main.tz`（既定）、`-O1`、`-O2`、`-O3` | `call 1` の後、`E2005`（`program terminated with signal: 5 (SIGTRAP)`） | 1 |
| `tsuzuri build Main.tz`（既定）の実行ファイル | `call 1` の後、SIGTRAP | 133 |
| `-O0`、`-Os`、`--backend fast`、既定で `TSUZURI_SIMPLIFY=off` | `call 1`、`run 75705` | 0 |

- 期待する結果と根拠: `run 75705` です。`action` は `scale` の借用で、`scale` は `run` の終わりまで生存します。
  - `docs/language/03-types-and-memory.md` の「呼び出し引数の暗黙の借用」: 「関数の戻り値や部分適用されたクロージャが借用参照を内部に保持して脱出する場合は、その戻り値やクロージャが最終使用される位置まで借用期間が自動的に延長されます。」
  - `docs/language/01-overview-and-declarations.md` の「ソースと宣言」（簡約の説明）: 「評価順序、トラップの種類と順序、解放の回数と順序、診断、終了コードは変わりません。」

- 原因（行番号は HEAD `53d32133` のもの）: `src/llvm_simplify.rs` の `inline_call` は、どの関数か分かっている引数を種別 1 として扱います（3095〜3130 行）。本体を展開した後に、仮引数が値として残っていると、借用の引数では、クロージャを新しい変数 `$fn` に作り直し、仮引数をその借用に置き換えます（3303〜3343 行）。上の `traced` の呼び出しは、次の式になります。

```text
{
    let $fn = \x -> x * a + b     // `scale` のコピー
    let action = ref $fn
    do! IO.puts $"call {1}"
    action                        // `$fn` の借用。ブロックの終わりで `$fn` は解放される
}
```

  元の引数は `ref scale` なので、結果は `scale` の借用でなければなりません。`$fn` は展開したブロックの中の変数なので、本体の値が仮引数の借用なら、結果は解放済みの `$fn` を指します。場所の借用をそのまま渡す種別 3（3142〜3170 行）は正しく動きますが、種別 1 が先に調べられます。

- 同じ原因のほかの形: `-O0` と `--backend fast` は、どの関数でもコメントの値を返します。

```text
def first :: ref (i64 -> i64) -> i64 -> ref (i64 -> i64) = \action _ -> action
def pick :: ref (i64 -> i64) -> ref (i64 -> i64) -> i64 -> ref (i64 -> i64) = \f g id -> if id > 0 then f else g
def kept :: ref (i64 -> i64) -> i64 -> Maybe<ref (i64 -> i64)> = \f id ->
    if id > 0 then Maybe.Some f else Maybe.None

// 引数をそのまま返す: returned 5 = 56
export def returned :: i64 -> i64 = \n ->
    let m = n + 1
    let scale = \x -> x * n + m
    let action = first (ref scale) 0
    (deref action) 10

// パイプ: piped 5 = 56
export def piped :: i64 -> i64 = \n ->
    let m = n + 1
    let scale = \x -> x * n + m
    let action = 0 |> first (ref scale)
    (deref action) 10

// 2 つの借用の一方を返す: picked 5 = 56
export def picked :: i64 -> i64 = \n ->
    let m = n + 1
    let scale = \x -> x * n + m
    let shift = \x -> x + n * m
    let action = pick (ref scale) (ref shift) n
    (deref action) 10

// 共用体に入れて返す: in_union 5 = 56
export def in_union :: i64 -> i64 = \n ->
    let m = n + 1
    let scale = \x -> x * n + m
    match kept (ref scale) n with
    | Maybe.Some action -> (deref action) 10
    | Maybe.None -> 0

// 捕捉する値が 1 つ: single 5 = 53
export def single :: i64 -> i64 = \n ->
    let scale = \x -> x * n + 3
    let action = first (ref scale) 0
    (deref action) 10

// 返した借用を、もう一度渡す: again 5 = 56
export def again :: i64 -> i64 = \n ->
    let m = n + 1
    let scale = \x -> x * n + m
    let action = first (first (ref scale) 1) 0
    (deref action) 10

// レコードのフィールドの借用: in_record 5 = 56
record Ops { scale: i64 -> i64 }
export def in_record :: i64 -> i64 = \n ->
    let m = n + 1
    let ops = Ops { scale: \x -> x * n + m }
    let action = first (ref ops.scale) 0
    (deref action) 10
```

| 呼び出し | 正しい値 | native の既定 | wasm32 `-O3` |
| --- | --- | --- | --- |
| `returned 5`、`piped 5`、`picked 5`、`again 5`、`in_record 5` | 56 | SIGSEGV かトラップ | トラップ |
| `in_union 5` | 56 | 0 か SIGSEGV | 0 |
| `single 5` | 53 | 53（偶然） | トラップ |

  本体が引数を呼ぶだけで、参照を返さない関数は、正しく動きます。

- 見つけ方: 簡約器の規則と、借用が指す変数の寿命を Lean 4 で書き、小さいプログラムを列挙して、簡約の後で、破棄された変数を読むものを探しました。
反例の核だけを取り出したモデルと、今の規則が誤るのは本体の値が引数の借用になるときに限ることの証明は、[GB87-appendix-model.md](GB87-appendix-model.md) にあります。

## 進め方

1. `src/llvm_simplify.rs` の `inline_call` で、場所の借用で渡された関数は、コピーを作らずに、その借用へ仮引数を束縛します。
   - 種別 1 の記録 `kind1_entries` に、元の引数の式を足します。引数がブロックなら、束縛は今のとおり `hoisted` として外へ移るので、最後の結果の式を取ります。
   - `known.borrowed` が真で、その式が変数（`Local`）か、場所の借用（`Borrow(place, false)`）なら、3309 行の分岐で `$fn` を作らずに、`let action = ref scale` のように、その式を仮引数の `let` の初期化式にします。
   - それ以外（一時値の借用）は、今のまま `$fn` を作ります。

   本体の中で引数を直接呼ぶ式は、今と同じくラムダの本体に置き換わります。仮引数が残らないときは、`let` も作られません。

2. 別の案として、`$fn` の束縛を呼び出しの外のブロックへ移す案があります。クロージャの確保が増え、解放の時点も `scale` と別になるので、採りません。

3. 回帰テストを足します。`tests/fixtures/simplify/Main.tz` と `tests/features.mjs` の `simplify` に、上の 7 つの関数を置きます。native と wasm32 の `-O0`・`-O3` で実行されます。

4. 性能への影響は、手順 1 の修正をソースの複製に当てて確かめました。`examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` のうち、`-O3 --emit llvm` だけを付けてビルドできる 273 個で、この修正により LLVM IR が変わるのは `tests/fixtures/gpu_device_forms` の 1 個です。Clang の `-O3` が作る arm64 のアセンブリは 1 行も変わりません。
   言語仕様と `docs/architecture/` は、直した後の動作のとおりなので変えません。

## 受け入れ条件

- [x] `Main.tz` は、`tsuzuri run` と `tsuzuri build` の既定・`-O0`・`-O1`・`-O2`・`-O3`・`--backend fast` で、`call 1` と `run 75705` を表示し、終了コード 0 で終わる。
- [x] 「同じ原因のほかの形」の 7 つの関数は、native と wasm32 の `-O0`・`-O3` でコメントの値を返す（`node tests/features.mjs target/debug/tsuzuri simplify`）。`TSUZURI_ASAN=1` を付けて実行しても、何も報告されない。
- [x] 引数の関数を呼ぶだけの本体の書き換えが残る。修正の前からある `tests/fixtures/simplify/Main.tz` の `-O3 --emit llvm` の出力は 1 バイトも変わらず、`cargo test --locked --lib llvm::simplify::` と `cargo nextest run --locked --test suite_codegen simplify::` が通る。（T1 では `cargo test` で `llvm::simplify::` 13/13・`suite_codegen simplify::` 13/13 を確認。ワークスペース全体の T2 は Phase 2 で実行）

## 対象外

- 一時値の借用で渡した関数（`(deref (first (ref (\x -> x * n + m)) 0)) 10`）が、使う前に解放されること（GA70 の追加の調査結果）。元の変数がないので、手順 1 では直らない。
- 引数で受け取った関数を別の関数へ渡すと、クロージャの値が参照として使われ、`E2002` になること（GA93）。このチケットを先にマージする。

## 実装と検証（2026-12-24）

### 変更内容
- `src/llvm_simplify.rs`（`inline_call`）:
  - `kind1_entries` に元の引数式（`Option<TypedExpr>`）を追加（`known.bound` 由来は `None`）。
  - 引数が `TypedExprKind::Block` の場合は、`hoisted` に移されなかった束縛ローカルを結果式が参照していないことを `skipped` 集合で確認したうえで、最内層の `result` 式を記録。
  - `known.borrowed` が真で元の引数式が `Local(_)` または `Borrow(place, false)`（`place.is_place()`）であれば、一時変数 `$fn` のコピーを作らず元の引数式をそのまま `pre_slots[slot_idx]` に束縛。
- `tests/fixtures/simplify/Main.tz`, `tests/features.mjs`（`simplify`）: `gb87_returned`, `gb87_piped`, `gb87_picked`, `gb87_in_union`, `gb87_single`, `gb87_again`, `gb87_in_record` の 7 ケースを追加。
- 文書章の更新は不要（仕様どおりの動作への復帰）。

### 検証（T0 / T1）
- 修正前の再現確認: `target/debug/tsuzuri run`（既定 `-O3`）が `call 1` 後に `E2005`（SIGTRAP、exit 1）、`-O0` が `call 1` / `run 75705`（exit 0）。
- 修正後の個別確認:
  - `tests/fixtures/simplify/Main.tz`（GB87 テスト追加前）の `-O3 --emit llvm`: `diff -u` で 0 バイト差分（完全一致）。
  - `Main.tz` の `run`（既定・`-O0`・`-O1`・`-O2`・`-O3`・`--backend fast`）および `build -O3` 実行ファイル: すべて `call 1` / `run 75705`（exit 0）。
- `cargo fmt --all -- --check`: passed
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: passed
- `node scripts/slot.mjs -- cargo test --locked --lib llvm::simplify::`: `13 passed; 0 failed`
- `node scripts/slot.mjs -- cargo test --locked --test suite_codegen simplify::`: `13 passed; 0 failed`
- `node tests/features.mjs target/debug/tsuzuri simplify`: `simplify: native/WASM at O0/O3 passed`, `features: 72 cases passed`
- `TSUZURI_ASAN=1 node tests/features.mjs target/debug/tsuzuri simplify`: `simplify: native/WASM at O0/O3 passed`, `features: 72 cases passed`

### チケットからの逸脱・補足
- `extract_known_with_block` が純粋ブロック（`all_pure && !mentions_block_local`）で `hoisted` を空にして返す場合に未束縛の `Local` を残さないよう、`skipped` ローカル集合を差し引いて検証するガードを入れた。
- ワークスペース全体の T2 は統合 Phase 2 / CI で実施する。
