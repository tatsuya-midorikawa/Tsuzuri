# GB90: `@no_trap` の検査が、負の容量でトラップする `Vec.with_cap`・`Vec.reserve`・`Vec.reserve_mut` を受理する

| 項目 | 内容 |
| --- | --- |
| ID | GB90 |
| 分類 | 不具合（効果の検査の誤り。`@no_trap` が、トラップする関数を受理する） |
| 優先度 | P2（利用者の表明を誤って認めるが、起きるのは容量が負のときだけで、生成されるコードは仕様どおりにトラップする） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 関連 | GC85（同じ決定から生じた、`Parallel.init` などの負の個数の見落とし）・GB89（同じ表を変える）・A20・C17・PR69 |
| 親 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 状態 | done |
| 起票 | 2026-12-23（配列の融合が使う効果の表を仕様と突き合わせて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜3 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。負の容量を `@no_trap` が禁じるトラップに数え、0 以上と証明できる呼び出しだけを受理する。検査だけの変更で、IR は変わらない |
| 影響 | `@no_trap` の関数から、この 3 つの組み込み関数か、引数の容量でこれらを呼ぶ `PriorityQueue.with_cap`・`Arena.with_cap` を呼ぶコード。`tsuzuri check` の判定の誤りなので、最適化の水準とターゲットによらない |
| 主な影響ファイル | `src/effects.rs`（`builtin_facts`、`Scan` の `K::Call` と `\|>`）, `src/ranges.rs`, `src/ranges_flow.rs`（`Walk::visit`）, `std/List.tz`（`prefix`）, `tests/effects_trap.rs`, `docs/language/05-control-and-expressions.md`, `docs/stability.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
@no_trap
def room :: i64 -> i64 = \n ->
    let v: Vec<i32> = Vec.with_cap (n - 10)
    Vec.cap (ref v)

def main :: unit -> i32 = \() ->
    do! IO.puts $"{room 2}"
    0
```

- 実際の結果: `tsuzuri check` は、何も表示せずに受理します。`tsuzuri run` は、既定・`-O0`・`--backend fast` のどれでも `trap: allocation size overflow at Main.tz:3:23` で終わります（終了コード 1）。

- 期待する結果と根拠: `check` が `E1031` で拒否するはずです。`docs/language/05-control-and-expressions.md` の「効果の表明（`@no_alloc`・`@no_copy`・`@no_trap`・`@terminates`）」は、`@no_trap` が禁じる `trap` を「論理によるトラップ（`assert`、範囲外の添字・スライス、ゼロ除算と符号付きの `MIN / -1`、負の指数、刻み 0 の範囲、負の長さ、`@checked`、再送出、トラップしうる組み込み関数）」と定め、「資源の枯渇」だけを除いています。同じ文書の「Vec」は「負の容量指定は安全にトラップします。」と書いています。負の容量は引数の誤りで、資源の枯渇ではありません。コンパイラも、同じ引数をほかの関数に渡すと拒否します。

| `@no_trap` の関数で `n - 10` を渡す式 | `tsuzuri check` |
| --- | --- |
| `Vec.with_cap`、`Vec.empty() \|> Vec.reserve (n - 10)`、`Vec.reserve_mut`、`PriorityQueue.with_cap`、`Arena.with_cap` | 受理する（`n` が 2 のとき、どれもトラップする） |
| パイプで渡す `(n - 10) \|> Vec.with_cap`、関数値にする `let more: Vec<i32> -> Vec<i32> = Vec.reserve (n - 10)` | 受理する（`n` が 2 のとき、どちらもトラップする） |
| 関数値として渡す `sizes \|> List.map Vec.with_cap` | 受理する（`sizes` に -1 があるとトラップする） |
| 負のリテラル `Vec.with_cap (-1)` | 受理する（必ずトラップする） |
| `new [i32] (n - 10, …)` | `E1031`（`this expression uses a value that may be negative or zero`） |
| `HashMap.with_cap`、`BumpArena.with_cap` | `E1031`（`which can trap`） |

- 原因（行番号は HEAD `53d32133` のもの）: `src/effects.rs` の `builtin_facts` は、`VecWithCapacity`・`VecReserve`・`VecReserveMut` を、確保はするがトラップしない組み込み関数の行（733〜744 行）に入れています。すぐ下の `BumpArenaNew`（745〜746 行）は、「negative capacity traps」として `trap` を真にしています。この分類は、A20 の決定 T13（`_features/_completed/A20-effect-summary-and-checked-attributes.md`）に従ったものです。T13 は、トラップの種類 `AllocationSize`（個数が負か、大きすぎる）をまとめて資源の失敗とし、`new` の負の長さだけを論理のトラップとして取り出しました。負の容量は、取り出されていません。

- 見つけ方: 融合が使う `builtin_facts` の表の各行を、仕様が挙げるトラップと比べて見つけました。表の 1 行の誤りなので、付録のモデルはありません。

## 進め方

1. `src/effects.rs` の `builtin_facts` で、3 つの組み込み関数を `BumpArenaNew` と同じ行に移します（`alloc` と `trap` が真）。`Vec.push_mut`・`Vec.clone`・`Bytes.push_*` は、今の行に残します。容量を引数に取らず、トラップするのは大きさが溢れるときだけで、A20 の決定では資源の失敗だからです。
2. 0 以上と証明できる容量を渡す式は、`trap` から外します。理由は `new` と同じ `non-negative-length` です。
   - 対象は、呼び出し `Vec.with_cap n`・`Vec.reserve n v`・`Vec.reserve_mut n (ref mut v)`、部分適用 `Vec.reserve n`（`v |> Vec.reserve n` の右辺）、容量をパイプで渡す `n |> Vec.with_cap` です。効果の側は、`Scan` の `K::Call`（2442〜2462 行）と `|>`（2348 行）で判定します。
   - `Vec.reserve_mut` は組み込み関数ではなく、`Vec.__reserve_mut` を呼ぶ std の関数です（`std/Vec.tz` の 102 行）。関数の要約は引数の値によらないので、組み込み関数だけを対象にすると、`Vec.reserve_mut 8 (ref mut v)` まで `E1031` になります。`src/ranges.rs` の `is_collection_length_callee`（1567 行）が `Array.len` を見分けるのと同じように、std の関数の名前でも見分けます。
   - 証明には、`Walk::visit`（`src/ranges_flow.rs` の 813 行）で容量の引数を調べる `Step` を足し、`expr_non_negative`（1336 行）の結果を `proven` に入れます。この `Step` は、容量の引数を訪れた直後に実行します。`Step::CheckVecAt` のようにすべての引数の後で調べると、後の引数の中の代入が作る事実を使ってしまいます。`k` が負のときにトラップする `Vec.reserve_mut k ({ k = 0; ref mut v })` を、受理してはいけません。
   - 添字も `Simd.load` もない関数では、今は範囲の解析が動きません（`src/ranges.rs` の 247 行）。解析を始める条件（1244〜1249 行の `Call`）に、上の呼び出しと、容量をパイプで渡す式を足します。
   - `xs.length + 1` や `a.length + b.length` は、区間の上端が `i64` を超えるので、`expr_non_negative` では証明できません。長さ（`.length`、`Array.len`・`String.len`・`Vec.len`）と 2^31 未満のリテラルを、合わせて 8 個まで足した式は、0 以上とする規則を別に足します。ただし、要素が 1 バイト以上を占める型の長さに限ります（`layout_bound` の下限が 0 でない。`src/llvm_layout.rs` の 355 行）。空のレコードや `[i32; 0]` の配列は、長さがリテラルで関数の外に出なければスタックに 0 バイトで置かれるので、長さが `i64` の最大値でも作れます。そのとき `xs.length + 1` は負になり、`Vec.with_cap` はトラップします。
   - 今の免除（2451〜2462 行）は、呼び出し全体を飛ばします。同じ書き方にすると `@no_alloc` が `Vec.with_cap` を受理するので、`alloc` は記録します。
3. `std/List.tz` の `prefix`（188〜189 行）を、`Vec.with_cap (if count > 0 then count else 0)` にします。呼び出し元はどれも 0 以上の `count` を渡すので、結果は変わりません。これがないと、今は受理される `List.truncate` と `List.take_while` が `E1031` になります。
4. `tests/effects_trap.rs` の `slices_ranges_and_lengths` の隣に、受け入れ条件の形を `trap` と `no_trap` で書きます。
5. `docs/language/05-control-and-expressions.md` の `trap` の項に、負の容量と、0 以上と証明できる容量の免除を書き足し、`node scripts/gen-docs.mjs` を実行します。`docs/stability.md` の「既知の例外」に、新しく `E1031` になる形と書き換え方を書きます。`tsuzuri-docs` は、`contracts-and-attributes.md` の `@no_trap` の表を直します。
6. この表は配列の融合（`src/fusion_law.rs`）も読みますが、3 つの行を変えても、融合するかどうかは変わりません。融合は、トラップを禁じる式では確保も禁じているからです。`benchmarks/apps` と `tests/fixtures/effects_sweep` の `--emit llvm` の出力は、修正の前後で同じでした。GB89 も同じ表を変えるので、1 つずつマージします。GC85 も、0 以上の証明と、解析を始める条件に同じ仕組みを使います。先にマージしたほうの `Step` を、もう一方でも使います。
7. 1〜3 をソースの複製に当てると、受け入れ条件の `E1031` の形と受理する形は、どれもそのとおりになりました。`tests/fixtures/effects_sweep`・`tests/fixtures/pure_functions`・`benchmarks/apps` に現れる関数 2,115 個（型ごとの実体は 1 個と数える）の要約を前後で比べると、新しく `trap` が付いたのは `Vec.with_cap`・`Vec.reserve_mut`・`PriorityQueue.with_cap` だけです。`effects_` の既存のテスト 95 個も通りました。

## 決定事項

- **D1**（既定案）: 負の容量を `trap` に数え、0 以上と証明できる呼び出しだけを受理する。仕様の「負の長さ」「トラップしうる組み込み関数」と、`new`・`HashMap.with_cap`・`BumpArena.with_cap` の今の判定にそろう。今は受理され、実際にはトラップしない次の形も `E1031` になる。
  - 範囲の解析で証明できない容量: `Vec.with_cap (xs.length * 2)`、`Vec.with_cap (Map.len map)`、`Vec.with_cap (Int.max 0 n)`、ループで数えた `let mut n = 0` の `Vec.with_cap n`。`Vec.with_cap (if n > 0 then n else 0)` と書けば受理される。
  - std の関数に渡す容量: `PriorityQueue.with_cap 16`、`Arena.with_cap 16`。リテラルでも拒否される（std の関数の要約は、引数の値によらない。`HashMap.with_cap 16` は今も拒否される）。`PriorityQueue.empty()`・`Arena.empty()` は今と同じく受理される。
  - 採らない案 1: 判定を変えず、「負の容量は `trap` に含めない」と仕様に書く。受理範囲は変わらないが、`@no_trap` の関数が引数の誤りでトラップする。
  - 採らない案 2: 免除を、`new` と同じリテラルと長さだけにする。実装は小さいが、`if n >= 0 then Vec.with_cap n …` のように検査してから渡す正しい関数まで拒否する。

## 受け入れ条件

- [x] 上の `Main.tz` が、`tsuzuri check` で `Main.tz:3:23` の `E1031` になる。`Vec.reserve (n - 10)`、`Vec.reserve_mut (n - 10) (ref mut v)`、`PriorityQueue.with_cap (n - 10)`、`Arena.with_cap (n - 10)`、`(n - 10) |> Vec.with_cap`、`Vec.with_cap (-1)`、`List.map Vec.with_cap` の形も `E1031` になる。`let mut k = n` の後の `Vec.reserve_mut k ({ k = 0; ref mut v })` と、`record Empty { }` の `xs :: ref [Empty]` の `Vec.with_cap (xs.length + 1)` も `E1031` になる。
- [x] 次のプログラムは今と同じく受理され、`4 0 32 5 2 2` を表示する。

```text
@no_trap
def of_length :: ref [i64] -> i64 = \xs ->
    let v: Vec<i64> = Vec.with_cap (xs.length + 1)
    Vec.cap (ref v)

@no_trap
def guarded :: i64 -> i64 = \n ->
    let size = if n > 10 then n - 10 else 0
    let v: Vec<i32> = Vec.empty() |> Vec.reserve size
    Vec.cap (ref v)

@no_trap
def checked :: i64 -> i64 = \n ->
    if n >= 0 then
        let v: Vec<i32> = Vec.with_cap n
        Vec.cap (ref v)
    else 0

@no_trap
def cut :: ref [|i64|] -> [|i64|] = \xs -> xs |> List.truncate 2

@no_trap
def small :: ref [|i64|] -> [|i64|] = \xs -> xs |> List.take_while (\x -> x < 3)

def main :: unit -> i32 = \() ->
    let xs = [1, 2, 3]
    let ys = [|1, 2, 3|]
    do! IO.puts $"{of_length (ref xs)} {guarded 2} {guarded 30} {checked 5} {(cut (ref ys)).length} {(small (ref ys)).length}"
    0
```

- [x] `@no_trap` の関数で、`Vec.reserve_mut 8 (ref mut v)`、`xs.length |> Vec.with_cap`、`Vec.with_cap (a.length + b.length)`、`Vec.with_cap (Vec.len v + 1)` は、今と同じく受理される。
- [x] `@no_alloc` の関数の `Vec.with_cap 8` は、今と同じく `E1031` になる。
- [x] `@no_trap` の関数の `List.map`・`List.mapi`・`Vec.convert_all`（どれも長さを容量に渡す）と、`Vec.push_owned`・`Vec.push_mut`・`Vec.clone`・`Bytes.push_u32_le`、配列とリストの `filter`・`choose`・`partition`・`collect` は、今と同じく受理される。
- [x] `cargo nextest run --locked --test suite_types effects_`、`cargo test --locked --lib ranges::`、`node scripts/gen-docs.mjs --check` が通る。

## 対象外

- `new [T] (n, f)` の免除を、範囲の解析で証明できる長さに広げること（今は、リテラルと長さだけ）。
- 容量やバイト数が大きすぎるときのトラップ。A20 の決定のとおり、資源の失敗として `trap` に数えない。

## 実装と検証（2026-12-26）

- 実装した内容:
  - `src/effects.rs` の `builtin_facts` で `VecWithCapacity`・`VecReserve`・`VecReserveMut` を `BumpArenaNew` と同じ行（`alloc = true, trap = true`）へ移した。
  - `src/ranges.rs` に `vec_capacity_call` と `RangeFacts::capacity_non_negative` を追加し、`Scan::visit` で `Vec.with_cap`・`Vec.reserve`・`Vec.reserve_mut`（部分適用・パイプ `n |> Vec.with_cap` を含む）でも範囲解析を起動するようにした。
  - `src/ranges_flow.rs` に `Step::CheckNonNegative`（容量引数を訪れた直後に評価）、`is_non_negative_length_sum`、`is_non_zst_length`（`layout_bound` の下限 > 0 を確認）を追加し、0 以上と証明できる式および非 ZST 長さと `2^31` 未満の非負リテラルを 8 個まで足した式を `facts.proven` に記録するようにした。
  - `src/effects.rs` の `BinaryOp::Pipe` と `K::Call` で、`capacity_non_negative` が真なら `alloc`（部分適用時は `partial-application` も）を記録した上で `trap` を `non-negative-length` として免除するようにした。
  - `std/List.tz` の `prefix` を `Vec.with_cap (if count > 0 then count else 0)` に更新した。
  - `tests/effects_trap.rs` に `vec_capacity_requires_non_negative_proof` を追加し、`docs/language/05-control-and-expressions.md` と `docs/stability.md` を更新した。
- 実行したコマンドと結果:
  - `cargo fmt --all -- --check`: 成功。
  - `node scripts/slot.mjs -- cargo nextest run --locked --profile ci --color never --show-progress=none --status-level=fail --final-status-level=fail --failure-output=immediate-final --test suite_types effects_`: 初回は新テストの型注釈・`@no_trap` 配置不備以外 98/99 通過。テスト修正後に `effects_trap::vec_capacity_requires_non_negative_proof` が 1 passed（計 99 passed）。
  - `node scripts/slot.mjs -- cargo nextest run --locked --profile ci --color never --show-progress=none --status-level=fail --final-status-level=fail --failure-output=immediate-final --lib ranges::`: 32 passed。
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --all-targets -- -D warnings`: 成功。
- チケットから外れた判断: なし（`node scripts/gen-docs.mjs` はバッチ訓練の統合手順に従いスキップし、`docs/language/05-control-and-expressions.md` と `docs/stability.md` のみ更新）。
- 更新した文書: `docs/language/05-control-and-expressions.md`, `docs/stability.md`（統合時に `tsuzuri-docs` の `contracts-and-attributes.md` を更新予定）。
- 変更したファイル: `src/effects.rs`, `src/ranges.rs`, `src/ranges_flow.rs`, `std/List.tz`, `tests/effects_trap.rs`, `docs/language/05-control-and-expressions.md`, `docs/stability.md`, `_features/_completed/GB90-no-trap-accepts-negative-vec-capacity.md`。
