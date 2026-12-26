# PR97: 変数を束縛する OR パターンが重なるたびに `tsuzuri check` の時間が候補の数だけ掛け合わされ、`let A n | B n | C n | D n = … else return` を 7 行続けた正しい関数が `E1017` で拒否される

| 項目 | 内容 |
| --- | --- |
| ID | PR97 |
| 分類 | 性能（コンパイル時間。所有権検査がアームの本体を候補ごとに調べ直す） |
| 優先度 | P2（入れ子のない 9 行の関数でも、正しいプログラムが、出口が多すぎるという事実と違うエラーで拒否される。関数を分ければ避けられ、受理されたプログラムの動作は正しい） |
| 規模 | M |
| 依存 | GD65（同じ `eval_match` の別の行を変える。優先度が高いので、先にマージする） |
| 後続 | [PW18](PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 関連 | A25・A26・A42・B11 |
| 親 | [PW18](PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 状態 | done |
| 起票 | 2026-12-23（コンパイル時間を測って見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（言語の意味も、受理するプログラムの規則も変えない。誤って拒否していたプログラムを受理する） |
| 影響 | `check`・`build`・`run`・`test` と、エディターの診断。変数を束縛する候補が 2 つ以上あるアームの本体に、同じ形のアームがある関数。`let … else` の後の文は、すべてそのアームの本体になる |
| 主な影響ファイル | `src/ownership_control.rs`（`eval_match`、`same_bindings`、`same_projection`）, `src/ownership.rs`（`State::same`）, `tests/pattern_matching.rs`, `tests/ownership.rs`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
union Token = A of i64 | B of i64 | C of i64 | D of i64 | End

def read :: ref [Token] -> i64 = \ts ->
    let A n0 | B n0 | C n0 | D n0 = ts[0] else return 0
    let A n1 | B n1 | C n1 | D n1 = ts[1] else return 1
    let A n2 | B n2 | C n2 | D n2 = ts[2] else return 2
    let A n3 | B n3 | C n3 | D n3 = ts[3] else return 3
    let A n4 | B n4 | C n4 | D n4 = ts[4] else return 4
    let A n5 | B n5 | C n5 | D n5 = ts[5] else return 5
    let A n6 | B n6 | C n6 | D n6 = ts[6] else return 6
    n0 + n1 + n2 + n3 + n4 + n5 + n6

def main :: unit -> i32 = \() ->
    let ts = [A 1, B 2, C 3, D 4, A 5, B 6, C 7]
    do! IO.puts $"{read (ref ts)}"
    0
```

- 実際の結果: `tsuzuri check Main.tz` は、7 個しかない `return` を「多すぎる」と報告します。

```text
Main.tz:10:48: error[E1017]: too many return exit paths; split the function body
```

`let … else` の行と要素を減らすと受理されますが、1 行ごとに増える仕事が約 4 倍になります。値は `/usr/bin/time -l` の命令数です（2 回目の実行。検査以外の分が約 0.35 G ある）。

| 行の数 | 3 | 4 | 5 | 6 | 7 |
| --- | --- | --- | --- | --- | --- |
| 命令数 | 0.37 G | 0.45 G | 0.79 G | 2.36 G | `E1017` |

- 期待する結果と根拠: 受理され、`28` を出力します。`docs/language/05-control-and-expressions.md` の「match と分解」が OR パターンに求める条件は「各分岐側は完全に同一の変数名および型を束縛する必要があります。」だけで、このプログラムは満たしています。出口の数の上限は、仕様に書かれていません。
- 原因（行番号は HEAD `53d32133` のもの）: `src/ownership_control.rs` の `eval_match`（1070 行）は、アームの候補ごとのループ（1104 行）の中で、ガード（1179 行）とアームの本体（1308 行）を検査します。本体の中に同じ形のアームがあると、最も内側の本体を調べる回数は、候補の数の積になります。
  - `eval_return`（557 行）は、調べた回数だけ出口を記録し、4096 個で `E1017` にします。上の関数の出口は 1 + 4 + 16 + … + 4096 = 5461 個と数えられます。ループの `break`・`continue`（514 行。`too many loop exit paths`）と、`try` の中の例外（403 行。`too many raise points in one try`）も同じです。
  - A25 は、直前の候補と「同じ場所に束縛し、状態も同じ」候補では調べ直さない規則（1145〜1155 行、`same_bindings`、`State::same`）を足しました。`A n | B n` は、ペイロードを読むケースが違うので `same_projection`（361 行）が偽になり、この規則に当たりません。`docs/architecture/03-frontend-and-types.md` の「制御構文」も、「束縛する場所が代替ごとに違う OR パターン（`Some x | Ok x`）は、従来どおり代替ごとに調べます」と書いています。
  - コード生成は、候補ごとにテストと束縛の場所だけを出力し、すべての候補を 1 つのブロックに合流させてから、ガードと本体を 1 回だけ出力します（`src/llvm_control.rs` の 1589〜1673 行）。検査だけが合流していません。
- 同じ原因のほかの形: どれも、入れ子（`let … else` では行）が 1 段増えるごとに、時間が候補の数の倍になります。
  - 再帰的な共用体を `| A v1 | B v1 -> match v1 with …` とたどる入れ子の `match`。`ref`・`ref mut`・`own` のどれでも同じです。`ref` では、候補 2 個の 14 段が約 42 G 命令（CPU 時間 3〜4 秒）、候補 8 個の 6 段が約 133 G 命令（約 10 秒）です。
  - `if let`、アクティブパターン（`| Even x | Three x`）、リスト（`| 1 :: rest | 2 :: rest`）、タプルの位置が違う束縛（`| L (x, _) | R (_, x)`）、`when` のあるアーム、`when` の式の中の入れ子の `match`。
  - `else return` を `else continue` に変えた 7 行のループと、7 段の入れ子の各段に `@checked (n + 1i64)` を書いた `try` は、上の 2 つの上限の `E1017` になります。
- 見つけ方: 候補の数と段の数を変えて `check` の時間を測り、プロファイルで `eval_match` の再帰を確かめました。モデルは使っていないので、付録はありません。

## 進め方

1. `eval_match` を、コード生成と同じ場所で候補が合流するように変えます。直した後の規則は「同じ変数を同じ場所に束縛する候補は、状態を 1 つに合わせて、ガードと本体を 1 回だけ検査する」です。場所が違う候補も、下の「合わせない候補」のほかは合わせます。
   - 候補ごとのループは 2 つに分けます。1 つ目はテストとガード用の束縛（1105〜1177 行）、2 つ目は本体用の束縛（1195〜1294 行）だけを実行し、それぞれの後で状態を合わせます。ガードは 2 つのループの間で（`protect` で照合する値を保護したまま）、本体は 2 つ目のループの後で検査します。ガードの後は、ガード用の束縛を消してから、すべての状態を 1 つに合わせます。
   - 状態は `merge` で合わせます。ただし `merge` は `if` の合流用で、次の 3 つを合わせないので、別に扱います。
     - 束縛の値: `join` を使います（`merge` は、参照のリージョンごとの表 `regions` が違うと捨てる）。
     - 片方の候補だけにある一時変数（アクティブパターンの結果）: 残します。
     - `aliases`: 同じ変数の同じ場所について、借用の集合を合わせます。
   - 状態を合わせるときに、同じ変数の借用で、場所・排他かどうか・親・ビューの型が同じものは、先の候補の借用の番号に置き換えます。置き換えないと、`ref mut` の対象の `A x | B x` で、`x` が同じ場所への 2 つの排他の借用を持ち、`deref x = …` が自分自身と衝突します。
   - **合わせない候補**: 次の候補は別の状態として残し、今と同じように、ガードか本体をその状態でも検査します。
     - 本体の前: `ref mut` の対象の束縛（A42）が作った排他の借用に、先の状態の借用へ置き換えられないものがある候補（`One x | Left (x, _)`、`Left (x, y) | Right (y, x)`、`Left (x, _) | Right (_, x)`）。
     - ガードの前: `aliases` の場所か、`ref mut` の代わりに作る共有の借用の場所が、先の状態と違う候補。
   - 合わせない候補を合わせると、次の 2 つが起きます。`ref` と `own` の対象の束縛は、本体ではビューか所有値になり、変数自身が場所の始まりになるので、場所が違っても合わせられます。
     - 場所が重なる 2 つの形は、正しいプログラムが `E1014` になります（受け入れ条件の `inside`・`swapped`）。
     - 場所が重ならない `Left (x, _) | Right (_, x)` も、`x` の指す場所が 1 段ごとに 2 倍になり、今より遅くなります。`ref mut` の入れ子を開発用ビルドで測ると、10 段が 2.2 G から 26 G 命令に、12 段が 9 G から 540 G 命令に増えました。
   - `same_bindings`・`same_projection`・`Checked`・`State::same` は不要になるので消します。A25 と A26 の `nested_*_check_each_body_once`（`tests/anonymous_unions.rs`）は、新しい規則でも通ります。
2. 上限の 4096 を増やす案は採りません。拒否が 1〜2 行先に延びるだけで、時間は変わりません。
3. 回帰テストを足します。受理されるものは `tests/pattern_matching.rs` に置き、`run_native_and_wasm` で実行します。
   - 再現プログラムの `read`、`else continue` の形、`try` の形を 20 行か 20 段にしたもの（今は `E1017`）と、`when` の中に候補 2 個の `match` を 20 段入れ子にしたもの（今は開発用ビルドの 14 段で 101 G 命令・8 秒、2 段ごとに約 4.6 倍なので、10 分以上かかる【推定】）。
   - 受け入れ条件の `same`・`inside`・`swapped`・`depth`。拒否される 3 つの関数は、`tests/ownership.rs` の `rejects_in` で確かめます。
4. `docs/architecture/03-frontend-and-types.md` の「制御構文」の、`same_bindings` を説明する段落を手順 1 の規則に書き換え、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は変えません。
5. 手順 1 の修正をソースの複製に当てた結果は次のとおりです。
   - 再現プログラムは `28` を出力します（既定、`-O0`、`-O3`、`--backend fast`）。命令数は、7 行でも 20 行でも、候補が 1 個だけの同じ関数の 1.1 倍以内です。「同じ原因のほかの形」は、20 段でも 0.7 G 命令以下です。「合わせない候補」の入れ子は、今の 1.2 倍以内です。
   - OR パターンを 1〜3 段入れ子にした関数を乱数で 5,000 個作り（`own`・`ref`・`ref mut`、ガード、ループ、ラムダ、`try`、利用者の `Drop` を含む）、修正の前後を比べました。受理と拒否、エラーのコード・メッセージ・位置はすべて同じで、受理された 1,835 個の `-O0` の LLVM IR も同じです。違ったのは、アームの中の `E1012` の補足（`part of the value moved here`）が、最初の候補ではなく最後の候補の束縛を指すことだけです。
   - `examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` 303 個のうち、`--emit llvm` だけを付けてビルドできる 291 個の `-O0` の LLVM IR は、1 バイトも変わりません。
   - `cargo test` の `--test suite_ownership`（487 個）、`--test suite_types anonymous_unions::`（177 個）、`--test suite_frontend` の `pattern_matching::`（5 個）と `match_exhaustiveness::`（11 個）、`--lib ownership`（20 個）が通ります。
   - GD65 の修正にも、そのまま重ねられます。両方を当てたコンパイラは、2 つのチケットの再現プログラムで正しい値を出力し、乱数の関数 1,500 個で、そちらの修正だけを当てたコンパイラと同じ判定と LLVM IR になりました。

## 受け入れ条件

- [x] 再現プログラムが、`tsuzuri run` の既定・`-O0`・`-O3`・`--backend fast` で `28` を出力する。
- [x] 手順 3 の 20 行と 20 段のテストが通る（`cargo nextest run --locked --test suite_frontend pattern_matching::`）。時間の上限は書かない。
- [x] 次のプログラムが、今と同じく `1 1 1` と `5 5 7 5` を出力する（借用の番号を置き換えず、「合わせない候補」も合わせると、3 つの関数がどれも `E1014` になる）。

```text
union Tree = Leaf of i64 | One of Tree | Left of (Tree * Tree) | Right of (Tree * Tree)

def set :: ref mut Tree -> i64 = \t ->
    deref t = Leaf 5
    1

// どの候補も `x` を同じ場所に束縛する
def same :: ref mut Tree -> i64 = \t ->
    match t with
    | Left (x, _) | Right (x, _) ->
        deref x = Leaf 7
        set x
    | _ -> 0

// `x` の場所が、ほかの候補の `x` の場所を含む
def inside :: ref mut Tree -> i64 = \t ->
    match t with
    | One x | Left (x, _) ->
        deref x = Leaf 7
        set x
    | _ -> 0

// `x` と `y` の場所が、候補によって入れ替わる
def swapped :: ref mut Tree -> i64 = \t ->
    match t with
    | Left (x, y) | Right (y, x) ->
        let z = ref mut (deref x)
        deref y = Leaf 7
        set z
    | _ -> 0

def main :: unit -> i32 = \() ->
    let mut a = Left (Leaf 1, Leaf 2)
    let mut b = One (Leaf 1)
    let mut c = Right (Leaf 1, Leaf 2)
    do! IO.puts $"{same (ref mut a)} {inside (ref mut b)} {swapped (ref mut c)}"
    match (a, b, c) with
    | (Left (Leaf p, _), One (Leaf q), Right (Leaf r, Leaf s)) -> do! IO.puts $"{p} {q} {r} {s}"
    | _ -> ()
    0
```

- [x] 上の `Tree`・`set` と `def eat :: own Tree -> i64 = \t -> 1` に次の関数を 1 つずつ足すと、今と同じく、`alias` は `deref x = Leaf 7` で `E1014`、`twice` は 2 つ目の `eat x` の `x` で `E1012`、`after` は `eat t` の `t` で `E1012` になる。

```text
def alias :: ref mut Tree -> i64 = \t ->
    match t with
    | Left (x, _) | Right (_, x) ->
        let z = ref mut (deref x)
        deref x = Leaf 7
        set z
    | _ -> 0

def twice :: own Tree -> i64 = \t ->
    match t with
    | Left (x, _) | Right (_, x) -> eat x + eat x
    | _ -> 0

def after :: own Tree -> i64 = \t ->
    let n = match t with | Left (x, _) | Right (_, x) -> eat x | _ -> 0
    n + eat t
```

- [x] 上の `Tree` に、`let Left (t1, _) | Right (_, t1) = t0 else return 0` の形の行を `t0` から `t12` まで 12 行続けた関数 `depth :: ref mut Tree -> i64` を足すと、今と同じく受理され、`check` の命令数が、同じ種類のビルドの修正前の 1.5 倍以内である（開発用ビルドでは、修正前が 9.1 G、手順 5 の修正が 9.9 G。場所が違う候補も合わせると、50 倍以上になる）。
- [x] `cargo nextest run --locked --test suite_ownership` と `cargo nextest run --locked --test suite_types anonymous_unions::` が通る（結果を下に追記）。

## 対象外

- 「合わせない候補」の入れ子の時間。`ref mut` の対象の `| Left (x, _) | Right (_, x)` と、`when` の中の入れ子で束縛の場所が違う形は、今と同じく 1 段ごとに候補の数の倍になり、`depth` を 13 行にすると今と同じ `E1017` になる。`ref mut` の束縛を、ビューのように変数自身が始まりの場所として扱えば合わせられる【推定】が、借用をアームの外へ返す規則も変わるので、ここでは扱わない。
- 種類の違う共用体の型を深く入れ子にした関数で、型の走査が経路の数だけ増えること（PR86）。
- `if` の両方のブランチが同じ場所を排他に借用した後の書き込み（`let x = if c then ref mut xs[0] else ref mut xs[0]` の後の `deref x = 5`）が `E1014` になること。受理する規則を増やす変更なので、ここでは扱わない。

## 実装と検証（2026-12-26）

### 実装内容

- `src/ownership_control.rs`:
  - `eval_match` のアーム候補ループを 2 つに分割した。1 つ目はパターンテストと（`arm.guard.is_some()` のときのみ）ガード用束縛を実行し、ガード前に `aliases` の場所および `ref mut` 用共有借用の場所が一致する候補を `alt_loan_remap`・`remap_state`・`merge_alt_state` で統合する。ガード評価後に束縛を除去し、`failed` 状態と単一の `post_guard` 状態へ統合する。2 つ目は `post_guard` 状態から本体用束縛・`subject_value.clear_loans()`・`retain_live_loans` を実行し、`ref mut` 対象束縛（A42）が作った排他借用が `(place, mutable, parents, view)` で置き換えられる候補を統合してから本体を検査する。
  - `merge_alt_state` では束縛の値に `join`（`regions` 保持と `closed_result` の論理積）を使い、片方の候補にだけある一時変数を残し、`aliases` は `(変数, 場所)` ごとに `via` の和集合を取る。`pointing` エントリも `MergedAlt` ごとに退避・復元・統合する。
  - 不要になった `Checked`・`same_bindings`・`same_projection` を削除した。
- `src/ownership.rs`: 不要になった `State::same` を削除した。
- `tests/pattern_matching.rs`: `pr97_nested_or_patterns_merge_states_and_preserve_ref_mut_semantics` を追加し、20 行の `read20`・`cont20`、20 段の `try20`（`@checked (n + 1i64)`）・`when20`、および `same`・`inside`・`swapped` を native と WASM で検証した。
- `tests/ownership.rs`: `pr97_unmerged_or_patterns_still_reject_alias_and_moves` を追加し、`alias`（`E1014`）・`twice`（`E1012`）・`after`（`E1012`）の拒否を検証した。
- `tests/loop_growth.rs`: ガードなしアームでガード専用 `alias_source` を省いた結果、`keeping_interpreter(20, 4, 4)` の反復借用数が `[180, 716, 720, 724, 728]` → `[140, 516, 520, 524, 528]` に減った（20 個の `Op{j}` の 2 要素 × 場所数）ため期待値を更新した。
- `docs/architecture/03-frontend-and-types.md`: `same_bindings` の段落を手順 1 の合流規則へ更新した（`node scripts/gen-docs.mjs` はバッチトレイン統合時に実行するため未実行）。

### 計測結果（dev profile `opt-level = 1`、macOS arm64、`/usr/bin/time -l ./target/debug/tsuzuri check Main.tz` の 2 回目実行）

| 入力 | 修正前 命令数 | 修正前 real / user | 修正後 命令数 | 修正後 real / user |
| --- | ---: | ---: | ---: | ---: |
| `read_3` | 464,055,079 | 0.02s / 0.03s | 435,120,572 | 0.04s / 0.06s |
| `read_4` | 579,315,081 | 0.02s / 0.04s | 435,895,265 | 0.04s / 0.06s |
| `read_5` | 1,140,920,344 | 0.05s / 0.07s | 442,751,076 | 0.04s / 0.05s |
| `read_6` | 3,771,519,207 | 0.21s / 0.22s | 447,033,120 | 0.04s / 0.05s |
| `read_7` | 6,264,110,389 (`E1017`) | 0.35s / 0.36s | 452,585,433 (rc=0) | 0.03s / 0.05s |
| `read_20` | 未計測（`E1017` / 指数時間） | – | 552,489,890 (rc=0) | 0.04s / 0.07s |
| `depth_12` | 18,845,615,039 | 1.04s / 1.05s | 20,441,509,124 | 1.73s / 1.55s |

`depth_12` 比 = `1.085x`（受け入れ基準 1.5x 以内）。

### 検証コマンドと結果

- `cargo fmt --all -- --check`: 成功
- `cargo clippy --locked --workspace --lib --bins -- -D warnings`: 成功
- `cargo test --locked --lib ownership`: 23 passed; 0 failed
- `cargo test --locked --test suite_frontend -- --exact pattern_matching::pr97_nested_or_patterns_merge_states_and_preserve_ref_mut_semantics`: 1 passed; 0 failed（native + WASM）
- 既存 `pattern_matching::` 5 件（修正前の初回実行）: 5 passed; 0 failed
- `cargo build --locked`: 成功
- `read_7` 実行（既定・`-O0`・`-O3`・`--backend fast`）: すべて `28`
- `same`/`inside`/`swapped` 実行: `1 1 1` および `5 5 7 5`
- `alias`: `9:9`（`deref x = Leaf 7`）で `E1014`
- `twice`: `5:49`（2 つ目の `eat x` の `x`）で `E1012`
- `after`: `5:13`（`eat t` の `t`）で `E1012`（補足 `4:52`）
- `cargo nextest run --locked --test suite_ownership --no-fail-fast`: 506 passed; 1 failed（`loop_growth::the_statistic_counts_what_the_stops_count` の `keeping_interpreter` 借用数低下）、1 skipped → 期待値更新後 `cargo test --locked --test suite_ownership -- --exact loop_growth::the_statistic_counts_what_the_stops_count`: 1 passed; 0 failed
- `cargo nextest run --locked --test suite_types anonymous_unions:: --no-fail-fast`: 177 passed; 0 failed

### チケットから外れた判断

- `docs/architecture.md` の再生成（`node scripts/gen-docs.mjs`）は、バッチトレインの共有ホットスポット制約により統合時に一括実行する。
- `tsuzuri-docs` は変更なし。

### 変更したファイル

- `src/ownership_control.rs`
- `src/ownership.rs`
- `tests/pattern_matching.rs`
- `tests/ownership.rs`
- `tests/loop_growth.rs`
- `docs/architecture/03-frontend-and-types.md`
- `_perfs/_completed/PR97-nested-or-patterns-exponential-ownership-check.md`（`_perfs/` から移動）
