# GA31: `Array.map`・`List.map` の引数に部分適用を直接書くと `E1003` になる（`Array.map (add 3) xs`。`let` に束縛するか、ラムダ式で包むと通る）

| 項目 | 内容 |
| --- | --- |
| ID | GA31 |
| 分類 | 不具合（型検査。受理するべきプログラムを拒否する） |
| 優先度 | P2（部分適用をコールバックに渡す書き方は、関数型の書き方の基本の形である。`let add3 = add 3` と束縛するか、`\\v -> add 3 v` と書けば通る） |
| 規模 | S（型検査の、呼び出しの結果への期待型の伝播の 1 経路の見込み。原因の特定を含む） |
| 依存 | [PW04](../../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md), ([GA29](GA29-let-bound-lambda-as-callback-fails-with-e1003.md)) |
| 後続 | [GA34](GA34-pipeline-lambda-parameter-not-inferred-from-left-operand.md), [PW08](../../_perfs/_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md) |
| 関連 | [GA29](GA29-let-bound-lambda-as-callback-fails-with-e1003.md)（`let` に束縛したラムダ式を同じ位置へ渡すと `E1003` になる。経路が別）, [G99](G99-generic-call-result-as-ref-argument-fails-with-e1003.md)（借用の仮引数への期待型の早い単一化）, [A27](A27-call-argument-reference-hint.md), [PW07](../../_perfs/_completed/PW07-wave7-general-mechanisms-for-functional-style-parity.md)（関数型の書き方の計測） |
| 親 | [PW08](../../_perfs/_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md)（Wave 8。トレイン 1 のレーン A） |
| 状態 | done |
| 起票 | 2026-12-17（性能の Wave 7 の起票の調査で見つけた既存の問題。HEAD `83f62df9`、`tsuzuri 2026.12.14+stable.1`。独立レビューは未実施） |
| 承認 | 不要（受理するべきプログラムを受理する。仕様どおりの動作だった場合は、手順 1 で記録して閉じる） |
| 影響 | edition 2027 以降で、名前 `Array.map`・`List.map` は、要素を借用で読む版（`Array.mapr` など）に解決される（[GA29](GA29-let-bound-lambda-as-callback-fails-with-e1003.md) の「原因」）。この位置に、2 引数以上の関数の部分適用を直接書くと拒否される |
| 主な影響ファイル | `src/check/checker_expr.rs`, `tests/parameter_conventions.rs`, `tests/frontend.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現（2026-12-17、macOS Arm64、`target/release/tsuzuri check <dir> --no-kg`）:

```text
def add :: i64 -> i64 -> i64 = \a b -> a + b
let xs = [1, 2, 3]
Array.sum (ref (Array.map (add 3) (ref xs)))
// 3:27: error[E1003]: expected ref an undetermined type, found i64
```

- 範囲（同じ日に確かめた結果）:

| 形 | 結果 |
| --- | --- |
| `Array.map (add 3) (ref xs)`、`xs \|> Array.map (add 3) \|> Array.sum` | `E1003` |
| `List.map (add 3) (ref xs)` | `E1003` |
| `let add3 = add 3` の後に `Array.map add3 (ref xs)` | 通る |
| `Array.map (\v -> add 3 v) (ref xs)` | 通る |
| `Array.fold add 0 (ref xs)`、`Array.filter (gt 1) (ref xs)`、`Iter.map (add 3) …`、`Maybe.map (add 3) …` | 通る |

- 見込みの原因（[GA29](GA29-let-bound-lambda-as-callback-fails-with-e1003.md) の調査による。確かめていない）: 呼び出しの式 `add 3` の結果の型を、実引数の検査の前に、期待型（要素を借用で読むコールバックの型）とそのまま単一化する（`call_expression_with_soft`、`src/check/checker_expr.rs:1291` から）。`let` に束縛した形は、期待型なしで `i64 -> i64` に決まってから、コールバックの規約の変換（adapter）を通る。

## 進め方

1. 原因を特定する。`Array.map (add 3) (ref xs)` の検査で、`ref` が入る場所を確かめる。仕様どおりの拒否だった場合は、理由をこのチケットに記録して閉じる。
2. 直接書いた部分適用を、`let` に束縛した形と同じ型に決め、同じ規約の変換を通す。[GA29](GA29-let-bound-lambda-as-callback-fails-with-e1003.md) の D1（adapter の 1 回目の試しを、制約が保たれるときだけ成功にする）と同じ関数を変える見込みなので、GA29 の後に着手する。確認: `cargo nextest run --locked --test suite_ownership parameter_conventions::` と `cargo nextest run --locked --test suite_frontend frontend::` が通る。
3. 「現状」の表の各行をテストに足す（`tests/parameter_conventions.rs`）。期待値は、`let` に束縛した形と同じ結果（`[4, 5, 6]` の合計 15）にする。

## 受け入れ条件

- [x] 「現状」の表で `E1003` の 3 つの形が受理され、`let` に束縛した形と同じ結果を返す（Native と `wasm32`、`-O0` と `-O3`）。
- [x] 表で「通る」の形と、G99・A27 のテストが変わらず通る。

## 対象外

- `let` に束縛したラムダ式（[GA29](GA29-let-bound-lambda-as-callback-fails-with-e1003.md)）。
- 部分適用をコールバックに渡したときの性能（[PR70](../../_perfs/_completed/PR70-typed-ir-simplifier-inlining-and-case-of-known-constructor.md)）。

## 実装と検証（2026-12-18）

GA29 のコミット `8fa3cac9` の上で、手順 1〜3 を実装した。

### 原因（手順 1）

- GA29 の修正の後の dev ビルドでも、「現状」の 3 つの形は同じ `E1003` になった。GA29 が変えた `callback_adapter` に届く前に失敗していたためである。
- 見込みのとおり、`call_expression_with_soft`（`src/check/checker_expr.rs`）が、呼び出しの結果の型を、実引数を検査する前に期待型と単一化していた。実引数の位置では `argument_hint` が関数型の期待型をそのまま返すので、`add 3` の結果の型 `i64 -> i64` が読み取り callback の型 `ref 'a -> 'b` と比べられ、`i64` と `ref 'a` の単一化が失敗する。`ref` は期待型の仮引数から入る（edition 2027 以降の `Array.map` は `Array.mapr` に解決される。GA29 の「原因」の 1）。
- `let add3 = add 3` の形では、名前が期待型なしで検査され（`place_argument`）、`coerce_argument` が `callback_adapter` を呼ぶ。adapter の 2 回目の試しが、要素の参照から値を読む adapter を作る。直接書いた呼び出しも、最後に `coerce_argument`（実引数の位置）か `finish_expression_with_soft`（`if` の枝など）で `callback_adapter` を通るが、その前の単一化で失敗していた。
- 仕様どおりの拒否ではない。言語仕様の callback の段落（`docs/language/03-types-and-memory.md`）は、adapter が関数値の構築を 1 回だけ評価すると書いており、部分適用を直接渡す形を除外していない。
- 同じ単一化で、表にない形も失敗していた（HEAD の CLI で確かめた）。
  - 明示参照 callback（`Array.mapr (add 3)`、利用者の `own (ref 'a -> 'b)`）、`fold` への部分適用（`Array.fold (weigh 2) 0`）、`if` の枝の部分適用は `E1003` になった。
  - 総称の組み込み関数の部分適用（`Array.map (Int.max 2) xs`）は、単一化が `'a` を `ref i64` に決めるので、結果の型に `ref` が入った（`let probe: [i64] = ys` が `E1003`。配列リテラルのスクリプトでは `E1005 no instance for Integer<ref i32>`）。

### 変更（手順 2）

- `src/check/checker_expr.rs` に補助関数 `leaves_hint_to_adapter` を足し、`call_expression_with_soft` の、実引数の前の単一化の条件に加えた。
  - 読み取りの規約がある版（2027 以降）で、呼び出しの結果と期待型がどちらも関数型のときだけ判定する。edition 2026 のモジュールは変わらない。
  - 推論の状態の複製で `callback_adapter` の最初の試しと同じ規則（単一化が成功し、`keeps_candidates` が真。GA29 の D1）を試し、期待型をそのまま受け取れるかを調べる。
  - 受け取れないときは、実引数の前の単一化を飛ばす。呼び出しは期待型なしで検査され、最後の `coerce_argument` か `finish_expression_with_soft` が `callback_adapter` を呼ぶ。`let` に束縛した形と同じ経路である。adapter は呼び出しの結果を局所に束縛して 1 回だけ評価し、それを捕捉するクロージャになる（参照を 1 段外して渡す。GA29 の D4）。
  - 受け取れるとき（`ref i64 -> i64` を返す部分適用、制約が保たれる総称の関数の呼び出し）は、今までどおり実引数の前に単一化する。実引数のラムダが期待型から仮引数の型を受け取る形（`def apply :: own ('a -> 'b) -> own 'a -> 'b` の `Array.map (apply (\p -> p.age)) ps`）は、このため変わらない。
  - adapter を作れないとき（`[string]` の要素へ `add 3` を渡すなど）は、最後の単一化が同じ `E1003` を同じ位置（呼び出し）に出す。
- 補助関数と呼び出しの変更は、GA29 が変えた範囲（`callback_adapter`・`keeps_candidates`・`takes_by_value`）の外に置いた。D2 の行には触れていない。

### 追加したテスト（手順 3）

- `tests/parameter_conventions.rs` の末尾の `inline_partial_applications_pass_read_callbacks_like_their_let_forms`
  - 「現状」の表で `E1003` の 3 つの形と、同じ原因の 4 つの形（`Array.mapr (add 3)`、`Array.fold (weigh 2) 0`、`if` の枝の部分適用、`Array.map (Int.max 2)`）を、`open_callback_programs` の 2 つの形（`ref [i64]` の仮引数と配列リテラル）で、edition 2027 と 2028 で受理する。結果の型は `let probe: [i64] = ys` で確かめる。
  - 表で「通る」の 6 つの形（`let add3 = add 3`、ラムダで包む形、`Array.fold add 0`、`Array.filter (gt 1)`、`Iter.map (add 3)`、`Maybe.map (add 3)`）を同じように受理する。
  - 「現状」のスクリプトの 3 つの形（配列リテラルとリストリテラル）を 2026・2027・2028 で受理する。
  - `[string]` の要素へ `add 3` を渡す形が、呼び出しの位置で `E1003` になる。
- `tests/fixtures/conventions/Main.tz` の `inline_partial_callbacks` と、`tests/features.mjs` の `conventions` の 3 件（入力 0・1・5）。直接書いた 3 つの形、`Array.mapr`・`Array.fold`・`Int.max` の部分適用、配列リテラル `[1, 2, 3]` に 3 を足した合計（15）、`let` に束縛した形の 8 つの値を 1 つの整数にまとめる。期待値は BigInt の式から計算する（`3 + v` の合計は `3n + 12`、`List.map` の合計は `2n + 7` など）。

### 実行したコマンドと結果

重いコマンドはすべて `node scripts/slot.mjs --` を通して実行した。

- 手順 1（新しいテストだけを足し、`src/` を GA29 のままにした状態）: `cargo nextest run --locked --test suite_ownership parameter_conventions::inline_partial` は、最初の形の `E1003 expected ref i64, found i64` で失敗した。テストの 13 行を 2 つの形で CLI（edition 2028）に 1 つずつ通すと、同じ原因の 7 行（14 個のプログラム）はすべて `E1003` になり、「通る」の 6 行（12 個）は通った。
- 手順 2・3 の後: 同じ 26 個のプログラムがすべて通った。
- `cargo nextest run --locked --no-fail-fast --test suite_ownership --test suite_frontend --test suite_concurrency --test suite_stdlib parameter_conventions:: user_drop:: reference_operands:: frontend:: borrow_syntax:: currying:: parallel:: arrays::` は 199 件すべてが通った（`parameter_conventions` 62 件、`user_drop` 29 件、`reference_operands` 16 件、`frontend` 11 件、`borrow_syntax` 15 件、`currying` 18 件、`parallel` 9 件、`arrays` 17 件、名前が一致した `fixed_arrays` 22 件）。G99・A27 のテストは `parameter_conventions`・`frontend`・`borrow_syntax`・`user_drop`・`parallel` にある。
- `cargo build` の後の `node tests/features.mjs target/debug/tsuzuri conventions` は「conventions: native/WASM at O0/O3 passed」「features: 72 cases passed」だった（GA29 の後の 69 件に、このチケットの 3 件を足した）。GA29 のままのバイナリでは、`inline_partial_callbacks` の行が `E1003` になることも確かめた。
- T0: `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings`、`cargo clippy --locked --test suite_ownership -- -D warnings` が通った。
- CLI（edition 2028）: 「現状」の再現のプログラムは `15` を出力した。パイプラインの形と `List.map` の形も `15` で、`let` に束縛した形とラムダで包む形の `15` と同じだった。
- GA29 の D2（`reads_value`）を一時的に無効にしたビルドでも、このチケットのテストは通り、`inline_partial_callbacks` の値（入力 0・1・5、ネイティブの `-O0` と `-O3`）は期待値と一致した。`parameter_conventions` で失敗したのは D2 のテスト `unconstrained_open_callbacks_take_scalar_values_at_read_positions` だけだった。このチケットの変更は D2 に依存しない。

### チケットからの逸脱

- 「現状」の表にない、同じ原因の形（明示参照 callback・`fold`・`if` の枝・総称の組み込み関数の部分適用）も直った。同じ単一化を通るので、同じ変更で直る。テストにも足した。
- テストは `tests/parameter_conventions.rs` だけに足し、`tests/frontend.rs` には足していない。
- 文書は変えていない。仕様は adapter が関数値の構築を 1 回だけ評価すると書いており、直接書いた部分適用を除外していないので、実装を仕様に合わせる変更である。

### 直していない形と、結果が変わるほかの形

- 総称の高階関数の部分適用の中に部分適用を書いた形（`def twice :: own ('a -> 'a) -> own 'a -> 'a` の `Array.map (twice (add 3)) xs`）は、今までどおり `E1003` になる。外側の `twice (add 3)` の単一化は制約に反しないので実引数の前に行われ、`'a` が `ref i64` に決まる。そのため、内側の `add 3` は `ref i64 -> ref i64` にならない。`let t = twice (add 3)` の形は通る。
- `Eq`・`Ord` の制約を持つ総称の関数の部分適用を直接渡す形は、要素が `i64` のとき（`def same_as :: Eq<'a> => own 'a -> own 'a -> bool` の `Array.map (same_as 2) xs`）は `E1013` から受理に変わり、要素が `string` のとき（`Array.map (same_as "a") texts`）は `E1013` から `E1012` に変わった。`E1012` は `let` に束縛した形と同じ診断である。

### 確かめていないこと

- `cargo nextest run --locked --workspace`、`cargo clippy --workspace --all-targets -- -D warnings`、`node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs`、`node scripts/check-pr-ready.mjs`。レーンの検証は T0・T1 に限り、統合のときに実行する。
- Tsuzuri-Reference。直すページはない見込みである（`docs/stdlib/collections/array.md` は、部分適用を配列の高階操作へ直接渡す形を書いている）。
- 性能と生成コード。このチケットは型検査だけを直す。adapter は、`let` に束縛した形と同じく、部分適用を捕捉するクロージャになる。
