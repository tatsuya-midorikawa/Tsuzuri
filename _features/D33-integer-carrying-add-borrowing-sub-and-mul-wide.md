# D33: 符号なし多倍長算術プリミティブ（`Int.carrying_add`・`Int.borrowing_sub`・`Int.mul_wide`）の追加

| 項目 | 内容 |
| --- | --- |
| ID | D33 |
| 分類 | 機能（数値組み込み・多倍長算術の低レベル高速経路） |
| 優先度 | P2（`control/integer128_mix` で Blood 0.4756 ms が C/Rust/Tsuzuri 0.508〜0.510 ms を上回った明示的キャリー・ワイド乗算プリミティブを `i128u` まで型安全に提供する） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW29](../_perfs/PW29-wave29-blood-benchmark-performance-and-incremental-check.md) |
| 関連 | [D04](_completed/D04-integer-intrinsics.md)・[D22](_completed/D22-const-def-in-place-mutation-and-pure-builtins.md)・[A23](_completed/A23-integer-overflow-intent.md)・[GA75](_completed/GA75-match-i128-switch-wrong-arm-at-o0-aarch64.md)・[GA87](GA87-checked-lcm-i128-fast-backend-e2002.md) |
| 親 | [PW29](../_perfs/PW29-wave29-blood-benchmark-performance-and-incremental-check.md) |
| 状態 | todo |
| 起票 | 2026-12-25（Blood `v0.0.22` 横断ベンチマーク比較・HEAD `15d56e32` / `2026.12.22+stable.1` / Apple M1 Max / `generic` 計測と AArch64 機械語比較から起票） |
| 承認 | 承認済み（2026-12-25、D-78）: D1（案 A）。符号なし整数 `UnsignedInteger<'a>`（`ubyte`〜`i128u`）を対象に `Int.carrying_add`・`Int.borrowing_sub`・`Int.mul_wide` の 3 公開組み込み関数を追加する |
| 主な影響ファイル | `src/check/builtins.rs`, `src/llvm/emitter_builtins.rs`, `src/const_machine.rs`, `crates/tsuzuri-fast-backend/src/lib.rs`, `docs/language/06-numerics-recursion-abi.md`, `tests/integers.rs` |

## 目的

BigInt・暗号・多倍長 PRNG・128-bit 以上の再帰式において、LLVM の汎用 `i128` 展開に頼らず明示的な `mul_wide` / `carrying_add` / `borrowing_sub` で書ける型安全・トラップなし・定数評価可能な組み込み関数を追加する。

## 現状

`benchmarks/control/Main.tz:151-157` の `control/integer128_mix`（200,000 回依存再帰、Apple M1 Max、`-O3 --cpu generic`）:

| 実装 | 時間 (ms) |
| --- | ---: |
| Blood `0.0.22`（`std.u64.mul_wide` + `carrying_add`） | **0.4756** |
| Rust / C++ / Tsuzuri / C（`i128` / `unsigned __int128`） | 0.5078〜0.5099 |

- Tsuzuri（`src/llvm/emitter_expr.rs:9141-9225`）は `i128` / `i128u` 演算をネイティブ LLVM `i128` 命令へ直接下降しており、Clang C/C++・`rustc` と同一の 10 命令ループ（`mul` + `mul` + `umulh` + `adds` → `adc` → `subs` の NZCV 直列鎖）を生成している。
- Blood は `mul_wide` と `carrying_add` で 128×64 を明示分解しており、AArch64 Firestorm 上で `madd` ＋ `cmp` / `cinc` に融合して反復あたり約 0.55 サイクル高速化している。
- Tsuzuri には `Int.widening_mul`（`src/check/builtins.rs:1062`、上限 `i64 -> i128`）があるが、`carrying_add` / `borrowing_sub` および `i128u` の `(lo, hi)` `mul_wide` が未提供である。

## 仕様

`Int` モジュール（数値関数として `tests/std_argument_order.rs` の演算順免除対象）に、`@no_alloc @no_copy @no_trap @terminates` な純粋・`const def` 評価可能組み込み関数を追加する。対象型は符号なし整数（`ubyte`, `i16u`, `i32u`, `i64u`, `i128u`）。

```text
Int.carrying_add  :: 'a -> 'a -> bool -> ('a * bool)
Int.borrowing_sub :: 'a -> 'a -> bool -> ('a * bool)
Int.mul_wide      :: 'a -> 'a -> ('a * 'a)   // (lo, hi)
```

- `carrying_add a b carry`: `(a + b + carry)` の下位 `W` ビットとキャリー出力 `bool`。
- `borrowing_sub a b borrow`: `(a - b - borrow)` の下位 `W` ビットとボロー出力 `bool`。
- `mul_wide a b`: `a * b` の全 `2W` ビット積を `(lo, hi)` タプルで返す（`i128u` 対応。LLVM は 2×W 乗算、WASM / `--backend fast` / `i256` 非対応ターゲットは 64-bit リム分解）。

## 決定事項

- **D1（承認済み: 2026-12-25、[GUIDE D-78](GUIDE.md#d-78-wave-29-の要承認事項-2-件の承認pm32d33)、案 A 採用）**: `Int` モジュールへ符号なし整数 `UnsignedInteger<'a>` 向けの `carrying_add`・`borrowing_sub`・`mul_wide` の 3 組み込み関数を追加する。`const def`・`--backend fast`・WASM を含む全ターゲットで同一意味とする。なお符号付き `SignedInteger` への `mul_wide` 拡張（案 B）は戻り値型 `(lo, hi)` の符号が非対称となり、64-bit 以下の符号付き拡幅は既存の `Int.widening_mul` で対応済みのため不採用とした。

## 受け入れ条件

- [ ] 全 5 符号なし型（`ubyte`〜`i128u`）の境界値（`0`, `MAX`, `MAX + MAX + true`, `0 - 0 - true`, `MAX * MAX`）が native・wasm32（`-O0` / `-O3`）・`--backend fast`・`const def` で一致する。
- [ ] `i64u` の `mul_wide` + `carrying_add` で記述した 128-bit 混合ループが AArch64 `-O3` で `madd` + `cinc` を生成し、既存 `i128u` 演算の IR を変えない。
- [ ] `docs/language/06-numerics-recursion-abi.md` および `tsuzuri-docs` を同期更新する。
