# PR20: 大サイズ不変 `Copy` 引数（32B 超のレコード・タプル・`[T; N]`）の内部読み取り専用ポインタ渡し昇格

| 項目 | 内容 |
| --- | --- |
| ID | PR20 |
| 分類 | 実行速度・スタック効率（内部関数呼び出し時の大構造体・固定長配列の暗黙メモリコピー除去） |
| 優先度 | P2（状態レコードや数 KiB の固定長配列 `[T; N]` を値で受け取る内部関数のスタックコピーをゼロにする） |
| 規模 | M |
| 依存 | [PR01](_completed/PR01-ownership-facts.md), [A16](../_features/_completed/A16-fixed-arrays.md), ([PR17](PR17-internal-fastcc-and-small-aggregate-ssa.md)), ([A45](../_features/A45-fixed-array-const-expr-length-and-byte-limit.md)) |
| 後続 | – |
| 関連 | [PM07](_completed/PM07-copy-elision.md), [PM09](_completed/PM09-stack-and-tail-calls.md), [PB07](_completed/PB07-incremental-codegen.md) |
| 状態 | todo |
| 起票 | 2026-12-07（`roc-redis` を参考にした Redis デコーダの 128B 状態レコード受け渡しと [PR17](PR17-internal-fastcc-and-small-aggregate-ssa.md)・[A45](../_features/A45-fixed-array-const-expr-length-and-byte-limit.md) の境界調査から起票） |
| 承認 | 不要（言語の値渡し意味論・公開 ABI・評価順序を一切変えない内部 LLVM シグネチャ最適化） |
| 改善する劣位 | `Copy` 型の大きなレコード（例: `Limits` 48B、`State` 128B）や固定長配列 `[T; N]`（最大 64 KiB）を値引数で取る内部関数が非インライン呼び出しされるたび、フレーム間で丸ごとバイトコピーが発生する |
| 主な影響ファイル | `src/llvm.rs`, `src/llvm/emitter_expr.rs`, `src/llvm_split.rs`, `src/backend/mod.rs`, `tests/param_facts.rs`, `tests/fixed_arrays.rs`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | 48B〜32 KiB の `Copy` レコードおよび `[T; N]` を受け取る `@inline(never)` 関数の呼び出しスループットとスタック使用量（全 5 ホスト＋WASM） |

## 目的

[PR17](PR17-internal-fastcc-and-small-aggregate-ssa.md) が扱う「内部関数の `fastcc` 化と 32B 以下の小規模集成体のレジスタ展開」とは逆側のサイズ領域として、**レジスタに収まらない大サイズ（例: 32 bytes 超〜64 KiB）の読み取り専用・値渡し内部関数パラメータ**を、LLVM IR レベルでコピーなしの読み取り専用ポインタ（`ptr readonly nocapture nonnull align A dereferenceable(S)`）渡しへ自動昇格させる。

## 現状

- Edition 2027 以降でも、`Copy` 型（スカラーのみからなる `record`・タプル・固定長配列 `[T; N]`）の仮引数や `own` 指定された仮引数は LLVM IR 上で値型 `%tz.record.*` / `[N x T]` としてシグネチャに出力される。
- Redis クライアント実装では `Decoder.Limits`（6 × `i64` = **48 bytes**）を含む状態構造体（約 **128 bytes**）を `step_byte`・`fast_value`・`complete_value` 間で受け渡しており、さらに [A45](../_features/A45-fixed-array-const-expr-length-and-byte-limit.md) により最大 **64 KiB** の `[T; N]` 固定長配列も扱われるようになる。
- これらがインライン展開されない内部関数へ渡されるたび、呼び出し側と被呼び出し側の間で数十バイト〜数十 KiB のスタックコピーと `alloca` が発生する。

## 仕様（案）

- **対象パラメータの厳密な条件（意味論 100% 保持）**:
  1. ホストに露出しない内部関数 `@tz.fn.*`（`export`・`extern`・コールバックラッパーは対象外。クロージャアダプタ `@tz.apply.*` との整合はシグネチャ決定規則から一意に導出する）。
  2. パラメータ型のターゲット下界サイズが閾値（例: `> 32` bytes）を超え、内部可変性を持たず（`Type::is_frozen`）、かつ関数本体内でそのパラメータスロットが書き換えられずアドレスも外部へ逃げない（または型シグネチャのみで判定できるよう「読み取り専用 `Copy` 値パラメータは呼び出し側スロットを直接指す `readonly nocapture` ポインタを渡し、被呼び出し側で `mut` 再代入がある場合のみ関数入口で局所コピーを作る」形にすれば、**PB07 のモジュール間分割コンパイルでも被呼び出し側の本文を見ずに型だけで決定的に呼び出し規約が決まる**）。
- **エイリアシング安全性の絶対条件（重要）**:
  - 呼び出し側で実引数 `x` を渡す際、同じ関数呼び出しの**他の引数（`ref mut` やクロージャ・ロック等）が呼び出し実行中に `x` のメモリを書き換えうる場合**は、呼び出し元の `x` の生アドレスをそのまま渡すと値渡し意味論（「呼び出し時点でコピーされたスナップショットを読む」）が壊れる！
  - ただし Tsuzuri の所有権・借用規則では、`x` が他から排他借用されている最中に `x` を値として読むこと自体が既に `E1014` で禁止されている（共有セル `Rc`/`Arc`/`Mutex` の中身を直接指す一時場所でないことだけを確認し、必要なら一時スロットに置く）。この不変条件をテストで徹底検証する。
- [PM09](_completed/PM09-stack-and-tail-calls.md) の末尾呼び出し（`tail call` / `musttail`）では、呼び出し元のスタック `alloca` ポインタを `tail` 呼び出し先へ渡すとフレーム解放後参照（Use-After-Return）になるため、**末尾呼び出し位置では呼び出し元の `alloca` を渡さず `tail` を外すか受け取った引数ポインタの転送時のみ `tail` を許可する**（ASan stack-use-after-return で必ず検査する）。

## 設計

1. 型情報のみから決定的に判定できる昇格条件（`size_lower_bound > 32 && ty.is_frozen()` 等）を定め、PB07 の別 codegen unit 呼び出しとも宣言が完全一致するようにする。
2. 呼び出し側での実引数アドレス受け渡し（左から右の評価順序維持）と、末尾呼び出し時のスタック寿命安全ガードを `src/llvm/emitter_expr.rs` に実装する。
3. `--backend fast` および `-g`（DWARF / CodeView 引数ロケーション）との整合性を確認する。

## テスト計画

- 64B レコードおよび `[i64; 512]`（4 KiB）を引数に取る非インライン関数で、LLVM IR と逆アセンブルから呼び出し時の `memcpy` が消えてポインタ 1 レジスタ渡しになることを確認する。
- **安全性テスト（必須）**:
  - 相互再帰・末尾呼び出し位置でローカル変数を大レコード引数に渡した際に Use-After-Return が起きないことを ASan（`detect_stack_use_after_return=1`）で検証する。
  - 被呼び出し側で引数を変更（または別ローカルへコピー変更）しても呼び出し元の変数が一切変化しないことを検証する。

## 受け入れ条件

- [ ] 32B 超の不変 `Copy` 引数が内部関数間でコピーなしの `readonly nocapture` ポインタとして渡され、スタックコピーが消える。
- [ ] 末尾呼び出し安全性（ASan UAR ゼロ）・評価順序・PB07 分割ビルド・全 5 ホスト＋WASM のテストが通過する。
- [ ] 生成 IR が決定的である。

## 対象外

- 内部関数の `fastcc` 化および 32B 以下の小規模集成体のレジスタ展開（[PR17](PR17-internal-fastcc-and-small-aggregate-ssa.md) の範囲）。
- 公開 C ABI（`export` / `extern`）の変更。
