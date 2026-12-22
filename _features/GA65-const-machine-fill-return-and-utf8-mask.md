# GA65: コンパイル時評価（`src/const_machine.rs`）の `Task::Fill` が `return` 境界を積まず実行時と乖離・不正 LLVM IR を生成する問題と、`Utf8StringValidateDetail` の負値未マスク

| 項目 | 内容 |
| --- | --- |
| ID | GA65 |
| 分類 | 不具合（コンパイル時評価の誤評価・型混同による不正 LLVM IR 生成・内部不変条件違反） |
| 優先度 | P1（診断なしに実行時と異なる定数へ誤評価され、戻り値型が異なる場合は不正 LLVM IR により `E2002` で clang が失敗する） |
| 規模 | S |
| 依存 | – |
| 関連 | [D11](_completed/D11-const-evaluation.md), [GA57](_completed/GA57-const-evaluation-jump-in-while-condition-targets-the-while.md)（同じ `src/const_machine.rs` の制御フロー評価器バグ） |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証 `D3_ConstMachine.lean`・`D3_ConstMachine.fst` で発見し、HEAD `eaa1f001` のコンパイラで全症状を実証済み） |
| 承認 | 不要（コンパイル時評価を実行時の意味論と内部表現の不変条件にそろえる修正） |
| 影響 | `const` / `const def` 内の `new [T](n, \i -> ...)`・`FixedArray.init (\i -> ...)` の初期化ラムダ式に `return` を書くプログラム、および `Utf8String` 検証の定数評価 |
| 主な影響ファイル | `src/const_machine.rs`（`fill`、`Utf8StringValidateDetail`）, `tests/const_eval.rs` |
| 再現 | 「現状」を参照 |

## 現状

Lean 4（`D3_ConstMachine.lean::fill_return_bisimulation_refuted`, `fill_type_escape_refuted`, `utf8_validate_detail_unmasked`）および F*（`D3_ConstMachine.fst`）による CEK 機械と実行時意味論の双模倣検証により、`src/const_machine.rs` に 2 件の欠陥を発見し、HEAD `eaa1f001` のコンパイラで再現を確認しました。

### 欠陥 1: `Task::Fill` がコールフレーム / `Task::Return` 境界を積まない（`src/const_machine.rs:1782-1850`）

- `new [T](n, \i -> body)` および `FixedArray.init (\i -> body)` を評価する `Machine::fill`（`:1791-1850`）は、初期化子がインラインラムダ `TypedExprKind::Lambda(lam)` のとき、新たな `Frame` と `Task::Return` を積まずに、呼び出し元フレームへ直接パラメータを束縛して `Task::Eval(body)` を積みます。
- 実行時では `\i -> body` は独立したクロージャであり、本体内の `return expr` はその要素の値を返すだけです。一方、コンパイル時評価では `return` が `Task::Fill` を突き抜けて**外側の `const def` 関数そのものから脱出**します。
- 再現 1a（同じ戻り値型 → サイレントな誤評価）:

```text
const def sum_fill :: i64 -> i64 = \n ->
    let xs = new [i64](n, \i -> if i == 1 then return 99 else i)
    xs[0] + xs[1] + xs[2]

const def sum_fixed :: unit -> i64 = \_ ->
    let xs: [i64; 3] = FixedArray.init (\i -> if i == 1 then return 77 else i)
    xs[0] + xs[1] + xs[2]

const A: i64 = sum_fill 3
const B: i64 = sum_fixed ()
```

  実行すると `fill compile=99 runtime=101`・`fixed_fill compile=77 runtime=79` となり、診断なしで誤った定数が埋め込まれます。

- 再現 1b（戻り値型が異なる → 型混同による不正 LLVM IR・`E2002`）:

```text
const def fill_type_escape :: i64 -> [i64] = \n ->
    new [i64](n, \i -> if i == 1 then return 99 else i)

const ESCAPED: [i64] = fill_type_escape 3
```

  `const` の結果として `[i64]` ではなく `Int(99)` が返り、コード生成で `%v68 = extractvalue %tz.array @tz.static.2, 1` のような不正 LLVM IR を出力して clang が `E2002` で失敗します。

- 再現 1c（トップレベル `const` で外側に `const def` がない場合 → 誤った `E1026`）:
  `const C: [i64] = new [i64](3, \i -> if i == 1 then return 99 else i)` は `return` の巻き戻し先フレームがなく、`E1026` で拒否されます。

### 欠陥 2: `Utf8StringValidateDetail` の負の `i64` 未マスク（`src/const_machine.rs:3972`）

- `src/const_machine.rs` 全体で `TypedExprKind::Int(raw)` は `raw < 2^bits`（`i64` なら 64-bit にマスク済み）を不変条件としており、他箇所では `(val as u64) as u128` を使っています。
- しかし `:3956-3960, 3972` の `Utf8StringValidateDetail` だけが `TypedExprKind::Int((code as i128) as u128)` と書かれており、末尾が途切れた不完全な UTF-8 バイト列（`err.error_len() == None`、例: `[0xE3uy, 0x81uy]`）で `code = -1i64` になった際に `u128::MAX`（`2^128 - 1 >= 2^64`）を格納して不変条件に違反します（有効 UTF-8 は `code = 0i64`）。

## 進め方

1. **`Machine::fill`（`src/const_machine.rs:1791-1850`）に呼び出しフレーム境界を導入する**:
   - `TypedExprKind::Lambda(lam)` を直接展開する際、通常のクロージャ適用と同じく新しい `Frame`（呼び出し元のローカル環境・捕捉を引き継ぎ、パラメータを束縛）と `Task::Return`（`stack` 基底・フレーム復元付き）を積んでから `Task::Eval(body)` を評価する。
   - あわせて `new [|T|](n, \i -> ...)` など他に同様のインラインラムダ評価パス（`Task::Fill` 以外のタスク）がないかを `src/const_machine.rs` 全体で監査し、同じ問題があれば合わせて直す。
2. **`Utf8StringValidateDetail`（`src/const_machine.rs:3972`）のマスク修正**:
   - `(code as i128) as u128` を `(code as u64) as u128` へ修正し、`raw < 2^64` 不変条件を回復する。
3. **回帰テストの追加（`tests/const_eval.rs`）**:
   - `new [T](n, \i -> ... return ...)`・`FixedArray.init (\i -> ... return ...)` の 3 ケース（同型での実行時一致、異型での型混同解消、トップレベル `const` の受理）と、外側 `const def` 側の可変変数の読み書きやネストした `return` を含むケースを追加する。
   - 末尾が途切れた不完全 UTF-8 バイト列（例: `[0xE3uy, 0x81uy]`）の `Utf8StringValidateDetail` 定数評価で、負値 `code = -1i64` の内部表現 `TypedExprKind::Int(raw)` が `u64::MAX as u128`（`2^64 - 1`）にマスクされ、実行時結果とも一致することを確認する。

## 受け入れ条件

- [ ] `sum_fill 3` がコンパイル時・実行時とも `101`、`sum_fixed ()` がコンパイル時・実行時とも `79` に一致する。
- [ ] `const ESCAPED: [i64] = fill_type_escape 3` が不正 LLVM IR を生成せず、`[0, 99, 2]` として正常にビルド・実行できる。
- [ ] トップレベル `const` 内の `new [i64](3, \i -> if i == 1 then return 99 else i)` が `E1026` にならず `[0, 99, 2]` になる。
- [ ] `src/const_machine.rs:3972` が `(code as u64) as u128` で 64-bit マスク不変条件を満たす。
- [ ] 既存の `tests/const_eval.rs`（`suite_frontend`）がすべて通過する。

## 対象外

- `while` 条件内の `break`・`continue`（[GA57](_completed/GA57-const-evaluation-jump-in-while-condition-targets-the-while.md) で修正済み）。
