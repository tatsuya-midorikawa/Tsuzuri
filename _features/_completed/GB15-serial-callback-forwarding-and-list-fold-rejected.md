# GB15: コールバックを `Array.iter` に渡すだけの関数と、`List.map`・`List.fold` に、外側の `let mut` を変えるラムダを渡すと拒否される

| 項目 | 内容 |
| --- | --- |
| ID | GB15 |
| 分類 | 不具合（正しいプログラムの拒否。直列に実行されるコールバックを見分ける判定の不足） |
| 優先度 | P2（`Array.iter` を包むだけの関数や `List.fold` という普通のコードが拒否される。誤ったコードは受理しない。別の書き方で回避できる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW18](../../_perfs/_completed/PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 関連 | A52・GA29・GA46・GA47・PR52・GA74・GA86 |
| 親 | [PW18](../../_perfs/_completed/PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 状態 | done |
| 起票 | 2026-12-23（A は Lean 4 のモデルと実際の検査を比べる途中で見つけ、別の担当が最初から再現して確かめた。B はその確認中に見つけた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（A52 が決めた条件を満たすコールバックを受理する修正で、受理していたプログラムの意味は変わらない） |
| 影響 | 外側の `let mut` か `ref mut` を捕捉するラムダを渡す呼び出し。型検査と借用検査の誤りなので、すべての経路とターゲットに共通 |
| 主な影響ファイル | `src/ownership/call_facts.rs`（`body_uses_callback_serially`）, `src/check.rs`（`scoped_serial_builtin_callback_params`）, `tests/ownership.rs`, `docs/language/03-types-and-memory.md` |
| 再現 | 「現状」を参照 |

## 現状

行番号は HEAD `53d32133` のものです。

### A. コールバックを `Array.iter` などに渡すだけの関数

- 再現プログラム（`Main.tz`）:

```text
def each :: own (i64 -> unit) -> ref [i64] -> unit = \action values -> Array.iter action values

def main :: unit -> i32 = \() ->
    let mut sum = 0
    let values = [10, 20, 30]
    each (\x -> sum += x) (ref values)
    do! IO.puts sum
    0
```

- 実際の結果: 呼び出し側のラムダが拒否されます。

```text
$ tsuzuri check Main.tz
./Main.tz:6:10: error[E1005]: cannot capture ref mut i64 in a reusable function; exclusive borrows can only be captured by synchronous, non-escaping, serial callbacks
  6 |     each (\x -> sum += x) (ref values)
    |          ^
```

- 期待する結果と根拠: 受理され、`60` を出力するはずです。`each` の本体を `Array.iter (\x -> action x) values` に変えると、今も受理されて `60` を出力します。
  `docs/language/03-types-and-memory.md` の「排他借用フィールド」（A52）は、コールバック仮引数が「返却・格納・部分適用・並列実行（`Parallel.*`・`tzroutine`）・ホスト関数渡し・同一呼び出し内での重複渡し・自己再入呼び出し（`f (... f ...)`）のいずれも行われないと証明された非 `pure` 関数パラメータ」で捕捉を許し、その例に `Array.iter` と「利用者定義の直列高階関数」を挙げています。
- 原因: 既定のエディションでは、`Array.iter` は、要素を `ref` で渡す `Array.iterr` の呼び出しになります（`src/check.rs` の `BORROWING_APIS`、5586 行から）。値を取る関数値 `action` を渡すと、`callback_adapter`（`src/check/checker_expr.rs` の 10427〜10455 行）が `{ let captured = action; \x -> captured (deref x) }` というブロックに包みます。
  直列かどうかを調べる `body_uses_callback_serially`（`src/ownership/call_facts.rs`）の `E::Block`（586〜596 行）は、ブロックの中の束縛の値も結果も、「コールバックを渡してよい場所ではない」（`approved_closure_slot` に `false`）として調べます。そのため、コンパイラが足した `let captured = action` が格納とみなされます。
  手で `Array.iterr (\x -> action (deref x)) values` と書くと受理され、`Array.iterr ({ let g = action; \x -> g (deref x) }) values` と書くと同じ `E1005` になります。
- 同じ原因のほかの形: `each` の本体で次を呼ぶ形も `E1005` です。`Array.map`・`mapi`・`iteri`・`fold`・`fold_back`、`List.iter`・`iteri`・`mapi`・`fold_back`・`map`・`fold`（最後の 2 つは B の修正も必要）、パイプライン `values |> Array.iter action`、`Copy<'a>` のジェネリックな `each`。`Array.iter_owned action values` は受理されます。

### B. `List.map`・`List.fold` の直接の呼び出し

- 再現プログラム（`Main.tz`）:

```text
def main :: unit -> i32 = \() ->
    let mut seen = 0
    let values = [|10, 20, 30|]
    let sum = List.fold (\acc x -> { seen += 1; acc + x }) 0 (ref values)
    do! IO.puts $"{sum} {seen}"
    0
```

- 実際の結果: 拒否されます。`seen` には `let mut` があるので、補足（`note`）と助言（`help`）も誤りです。

```text
$ tsuzuri check Main.tz
./Main.tz:4:38: error[E1014]: mutable access requires 'let mut' or an exclusive reference ('ref mut' or '&mut'); record fields, array elements, and list elements are immutable
  4 |     let sum = List.fold (\acc x -> { seen += 1; acc + x }) 0 (ref values)
    |                                      ^
  note: 'seen' is declared here without 'mut'
    --> ./Main.tz:2:13
  2 |     let mut seen = 0
    |             ^
  help: declare 'seen' with 'let mut', or take it by 'ref mut'
```

- 期待する結果と根拠: 受理され、`60 3` を出力するはずです。`List.fold` を `List.fold_owned` に変えると、今も受理されて `60 3` を出力します。
  A と同じ文は、`List` の関数を、許す側にも許さない側にも挙げていません。しかし、`List.fold` は A52 の条件をすべて満たし、`Array.fold`・`Array.map`・`List.iter`・`List.mapi`・`List.fold_back` は受理されます。
- 原因: `List.fold` は組み込み関数 `List.foldr`（`ListFoldRef`）の、`List.map` は `List.mapr`（`ListMapRef`）の呼び出しになり、`List.map_owned` は `ListMap` です。組み込み関数は本体を調べず、`scoped_serial_builtin_callback_params`（`src/check.rs` の 3275〜3293 行）の一覧だけで判定します。この 3 つは一覧にありません。
  コード生成（`src/llvm_bulk.rs` の 2302〜2408 行）は、3 つとも、コールバックを先頭の要素から 1 つずつ呼び、最後に破棄します。保存も並列実行もしません。
- 同じ原因のほかの形: `List.map`・`List.mapr`・`List.map_owned`・`List.foldr` と、`values |> List.map (\x -> …)` も、同じ `E1014` です。

### 見つけ方

A は、コールバックを使う関数の本体を Lean 4 のモデルで列挙し、実際の検査と比べたときに、`Array.map` へ渡す形だけ判定が違うことから見つけました。モデルには `callback_adapter` の書き換えがなく、B も一覧の抜けなので、付録はありません。

## 進め方

1. **A**: `body_uses_callback_serially` の `E::Block` を、次の規則に変えます。
   - 束縛の値がコールバックそのもの（`is_param_ref_expr`）なら、束縛した変数を新しいコールバックとして、残りの束縛と結果を同じ関数で調べる。残りに元のコールバックがもう 1 度現れるときは、今と同じく `false` にする（`g (f 1)` のような再入を見落とさないため）。
   - ブロックの結果は、`false` ではなく、ブロック自身の `approved_closure_slot` で調べる。束縛の値は、今と同じ `false` で調べる。

   `callback_adapter` が `let` を作らない案は採りません。渡す値が呼び出しなどの式のとき、値を 1 回だけ評価するために `let` が必要です。
2. **B**: `scoped_serial_builtin_callback_params` の `&[0]` の腕に、`ListMap`・`ListMapRef`・`ListFoldRef` を足します。型検査の `can_pass_scoped_callback` と借用検査の両方がこの一覧を使うので、変えるのは 1 か所です。捕捉した変数への借用を返すコールバックは、ラムダの本体の検査（`checker_body.rs` の `check_result`、732 行）が呼び出し先によらず拒否するので、一覧に足しても受理されません【推定】。
3. `ListFoldRef` のコード生成は、コールバックを状態と要素の 2 段階で当てはめます（`apply_value` が 2 回）。部分適用した値は次の要素の前に使い終わるので、排他の捕捉と両立するはずです【推定】。ヒープ確保の数と値を、手順 4 のテストで確かめます。
4. 回帰テストを `tests/ownership.rs` に足します。`scoped_callbacks_capture_exclusive_borrows_zero_alloc_native_and_wasm` に A と B の受理される形を、`scoped_callbacks_reject_escape_aliasing_reentrancy_and_concurrency` に受け入れ条件の拒否される形を足します。
5. `docs/language/03-types-and-memory.md` の A52 の文の「同期直列組み込み」の一覧に `List.map`・`List.mapr`・`List.map_owned`・`List.fold`・`List.foldr` を足し、`node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs` の借用のページ（`ownership/borrowing.md`）の、スコープ付きのコールバックの段落も直します。
6. GA95 は同じ関数の判定を厳しくします。1 つずつマージし、後からマージする方で両方の回帰テストを確かめます。同じ関数の `E::Match` の分岐を変える GA74 とも、1 つずつマージします。

## 受け入れ条件

- [x] A の `Main.tz` が `60`、B の `Main.tz` が `60 3` を、native と wasm32 の `-O0` と `-O3` で出力する。
- [x] A と B の「同じ原因のほかの形」がすべて受理される。
- [x] A の `each` を次の本体に替えたプログラムが、今と同じくラムダの位置の `E1005` になる。
  - `{ let g = action; let kept = [g]; kept[0] values[0] }`（配列に入れる）
  - `Array.iterr ({ let g = action; \x -> { g (deref x); action 1 } }) values`（元の名前も使う）
- [x] `def twice :: own (i64 -> i64) -> ref [i64] -> i64 = \f xs -> { let g = f; g (g xs[0]) }` に `\x -> { sum += x; x }` を渡すプログラムが、今と同じく `E1005` になる。
- [x] `let mut text = u8"init"` を捕捉するコールバック `\x -> { text = u8"re-" + u8"buf"; ref text }` を `List.map` に渡すプログラムが、`Array.map` に渡したときと同じ `E1013`（`a callback that captures an exclusive borrow cannot return a value that borrows from that exclusive capture` で始まる診断）になる。`List.fold` の状態として返す形も同じである。
- [x] `cargo nextest run --locked --test suite_ownership` が通る。（`node scripts/gen-docs.mjs --check` は列車統合時に実行）

## 対象外

- 外側の `let mut` を変えられないラムダの診断が「`mut` がない」と説明すること（GA86）。B では診断そのものがなくなるので、GA86 のテストには、直した後も拒否される `Parallel.map` などを使う。
- `Seq`・`Parallel` など、直列でないか、コールバックを保持する関数。今と同じく拒否する。

## 実装と検証（2026-12-25）

- 実装した変更:
  - `src/ownership/call_facts.rs`: `body_uses_callback_serially` の `E::Block` 分岐で、束縛 `local = value` が不変かつ別 ID で `is_param_ref_expr(value, active)` のときに残りの束縛と結果に旧 `active` が現れなければ `active = local.id` へ切り替え、ブロックの結果を親の `approved_closure_slot` で検査するように変更（束縛値の検査は `None` を維持）。
  - `src/check.rs`: `scoped_serial_builtin_callback_params` の `&[0]` に `Builtin::ListMap`・`Builtin::ListMapRef`・`Builtin::ListFoldRef` を追加。
  - `docs/language/03-types-and-memory.md`: A52 の同期直列組み込み一覧に `List.map`・`List.mapr`・`List.map_owned`・`List.fold`・`List.foldr` を追記（`docs/language.md` の再生成と `gen-docs.mjs --check` は列車統合時に実行）。
  - `tests/ownership.rs`: `scoped_callbacks_capture_exclusive_borrows_zero_alloc_native_and_wasm` に A・B の全ケース（native・wasm32 × `-O0`・`-O3`）を追加し、`scoped_callbacks_reject_escape_aliasing_reentrancy_and_concurrency` に配列保存・元名重複・二重適用（`E1005`）および `List.map`・`List.fold` からの排他捕捉借用返却（`E1013`）を追加。
- 実行したコマンドと結果:
  - `cargo fmt --all -- --check`: 成功
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: 成功
  - `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership --profile ci`: `504 passed (4 slow), 1 skipped`
- `tsuzuri-docs` で同期が必要なページ（別リポジトリのため未編集）:
  - `docs/ownership/borrowing.md`（スコープ付きコールバックの同期直列組み込み一覧）
- チケットから外れた判断:
  - 列車統合ルールに従い `docs/language.md` の直接編集と `scripts/gen-docs.mjs` の実行は保留した。
