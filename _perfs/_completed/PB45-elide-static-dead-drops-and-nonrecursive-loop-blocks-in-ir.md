# PB45: 静的非ヒーププロヴェナンスによるデッド Drop 分岐除去と非再帰関数のダミー loop ブロック廃止

| 項目 | 内容 |
| --- | --- |
| ID | PB45 |
| 分類 | ビルド速度・生成 IR 品質（初期 LLVM IR サイズ削減と CGSCC 再走査誘発エッジの除去） |
| 優先度 | P1 |
| 規模 | M |
| 依存 | PB16, PM12, PM16, PB44 |
| 後続 | – |
| 関連 | PB43 |
| 状態 | done |
| 起票 | 2026-12-13（合成 20 モジュール `Module0.f7` / `f8` の生成 IR 解剖に基づく起票、HEAD `f4245400`） |
| 承認 | 生成 IR の内部簡約化（意味・公開 ABI 不変）のため承認不要 |
| 改善する劣位 | ① 自己末尾再帰を持たない通常の関数でも毎回 `entry: br label %loop` ＋ 単一入力 `phi` ブロックが出力されている。② コンパイル時にヒープ解放不要と確定している文字列リテラル・`str x` スタックフォーマットバッファ・インライン SSO 値・`PM12` スタック昇格配列に対しても、12〜16 命令・4 基本ブロックの動的ポインタ／SSO 判定と `@tz.free` 呼び出しが出力され、初期 IR を約 2〜3 倍に膨張させるとともに LLVM `-O3` の `DevirtSCCRepeatedPass`（コールグラフ更新に伴う再最適化）を誘発している。③ `String.len` / `Array.len` / `Utf8String.len` 呼び出しが `alloca` スピル＋`call fastcc` を生成している |
| 手本にする既存実装 | 直接 SSA ローカル保持: `src/llvm.rs`（`PB16`）。スタック固定長配列昇格: `src/llvm/emitter_expr.rs`（`PM12`） |
| 主な影響ファイル | `src/llvm.rs`, `src/llvm/emitter_expr.rs`, `src/llvm/emitter_builtins.rs`, `tests/direct_locals.rs`, `docs/architecture/04-ownership-and-lowering.md` |
| 計測対象 | 合成 20 モジュール（`Module0.f7`, `f8` 等）の生成 IR バイト数・基本ブロック数・`@tz.free` 呼び出し数、および `-O3` / `-O0` ビルド時間 |

## 実装者向け早見

- 範囲: ① 自己末尾再帰しない関数では `entry` から直接本体を出力し、冗長な `br label %loop` と単一入力 `phi` を廃止する。② `-g` なし時、`FunctionEmitter` 内で「確実にヒープ確保を持たない SSA 値」（静的文字列リテラル、`str x` スタックバッファ記述子、SSO 確定値、`PM12` スタック昇格配列の単一ブロック不変記述子）を記録し、その値に対する Drop コード出力（`@tz.free` 分岐ダイヤモンド）を完全に省略する。③ 標準ライブラリの `String.len` / `Utf8String.len` / `Array.len` 直接呼び出しを `.length` フィールド参照と同様にインライン SSA 命令へ展開する。
- 最初に読む: ① `src/llvm.rs` の関数プロローグ（`loop` ラベルと引数 `phi` 生成部）および `drop_value` / 文字列・配列解放生成部 ② `src/llvm/emitter_expr.rs` の文字列リテラル・`ToString`・`PM12` スタック配列生成部。

## 目的

コンパイラが最初からデッドコードのない簡潔な SSA LLVM IR を出力することで、`emit` の文字列出力コスト・`Cranelift` の翻訳コスト・Clang `-O3` の `SROA` / `SimplifyCFG` / `DevirtSCCRepeatedPass` 負荷を同時に削減する。

## 着手条件と停止条件

### 着手条件
- 同一レーンの `PB44` 完了後に着手すること。

### 停止条件
- **S1**: ヒープ確保された可能性が 1% でもある値（分岐 `phi` 合流後、関数呼び出し戻り値、再代入可能な `mut` スロット等）の `@tz.free` を誤って省略し、Counting アロケータテストでメモリリークが発生する場合（必ず「生成直後の不変 SSA レジスタ名」のみを対象とし、合流やメモリスロット経由は従来通り動的検査を残すこと）。
- **S2**: `-g` デバッグ情報出力（`tests/debug_info.rs` / `tests/debugger.mjs`）のプロローグ行番号や変数可視性が崩れる場合。

## 現状と計測

- `syn20` の `Module0.f7`（`"m0-" + str x` の長さ計算）は 3 行のソースに対し **102 行・3,056 B・17 基本ブロック** の IR を生成しており、うち 12 基本ブロックがリテラル `"m0-"` とスタックバッファ `str x` 等に対するデッド `@tz.free` 判定である。

## 変えてはいけない意味

- 所有値の解放タイミング・Counting アロケータでの確保／解放一致（リーク 0・二重解放 0）。
- 自己末尾再帰関数のループ化（`PM09`, `PR35`）および `-g` デバッグ情報の正確性。

## 仕様

### 前提とする他チケットのインターフェース
- `PB16`: 不変ローカルの SSA レジスタ保持。
- `PM12`: 非エスケープ小定数長配列のスタック `alloca` 昇格。

### 後続に提供するインターフェース
- スリム化された `FunctionEmitter` の SSA 出力（後続の `PR43`・`PR44` と同一レーンで統合）。

## 設計

1. **非再帰関数のダミー `loop` ブロック除去**:
   - 関数本体に自己末尾呼び出し（`self_tail_call`）が存在しない場合（かつ `-g` でプロローグ分離が不要な場合）、`entry` ブロック末尾の `br label %loop` と単一入力 `phi` を作らず、仮引数 `%argN` をそのまま SSA 値として束縛する。
2. **不変 SSA レジスタの非ヒーププロヴェナンス追跡（`unowned_ssa: HashSet<String>`）**:
   - `FunctionEmitter` に `unowned_ssa: BTreeSet<String>`（または `HashSet<String>`）を持たせ、以下の生成結果 SSA 値名のみを登録する：
     - 文字列リテラル記述子（`@tz.literal.*` を指す `%tz.string`）
     - スタック一時バッファを指す `%tz.string`（例：`str x` が `%buf = alloca [40 x i8]` 上に構築した非エスケープ値）
     - `PM12` スタック昇格配列記述子（`%arr = insertvalue %tz.array ... ptr %stack_alloca` で構築され、一度もメモリスロットで書き換えられない SSA 値）
   - `drop_value` 等で `%val` が `unowned_ssa` に含まれる場合、`@tz.free` 分岐ブロックを出力せず（`PM12` で `llvm.lifetime.end` が必要な場合はそれのみ出力して）即リターンする。
3. **`String.len` / `Array.len` / `Utf8String.len` の直接 SSA 展開**:
   - `std` のこれら 1 式アクセサ関数への直接呼び出しを、`alloca` への一時退避＋`call fastcc` ではなく、対象記述子の長さワード抽出命令としてインライン出力する。

## 実装手順

1. **変更**: `src/llvm.rs`, `src/llvm/emitter_expr.rs`, `src/llvm/emitter_builtins.rs`。**内容**: 非再帰関数の `loop` ブロック省略、`unowned_ssa` によるデッド `@tz.free` 分岐省略、`len` 直接展開を実装する。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_codegen -E 'test(/direct_locals/)'`。
2. **変更**: `tests/direct_locals.rs`, `docs/architecture/04-ownership-and-lowering.md`。**内容**: リテラル連結やスタック配列関数で不要な `br label %loop` とデッド `@tz.free` が出力されないこと、およびヒープ文字列は確実に解放されることを検証する回帰テストを追加し、文書を更新する。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_codegen --test suite_stdlib`。

## テスト計画

- `tests/direct_locals.rs` での生成 IR 検査（非再帰関数に単一入力 `phi` がないこと、`"m0-" + str x` のリテラル・スタックオペランドに `@tz.free` がないこと）。
- Counting アロケータを用いる `tests/compact_strings.mjs --quick` および `suite_stdlib` でメモリリーク・二重解放が 0 件であること。

## ドキュメント

- `docs/architecture/04-ownership-and-lowering.md` を更新する。

## 受け入れ条件

- [x] 非自己末尾再帰関数で冗長な `br label %loop` と単一入力 `phi` が除去されていること。
- [x] `"prefix-" + str x` 等のリテラル・スタック一時値に対するデッド `@tz.free` 分岐が除去され、生成 IR サイズが縮小していること。
- [x] 全既存の所有権・アロケータ・デバッグ情報テストが退行なく通過すること。

## 結果と実測

- **実装内容**:
  - `src/llvm/emitter_expr.rs`・`src/llvm_strings.rs`・`src/llvm_facts.rs` で、自己末尾呼び出しバックエッジを持たない通常関数（`-g` 無効時）の `entry` ブロックから冗長な `br label %loop` および単一入力 `phi` 命令を除去し、仮引数 `%argN` を直接 SSA 値として束縛するよう変更した（自己末尾再帰関数および `-g` デバッグ情報出力時は従来のプロローグ構造を保持）。
  - `FunctionEmitter` に `unowned_ssa` / `unowned_slots` を導入し、生成時点でヒープ確保を一切持たない値（`@tz.literal.*` 静的文字列・バイトリテラル、`str <int>` の 40B スタックバッファ記述子、64-bit インライン SSO 確定文字列リテラル、`Copy` 要素の PM12 スタック配列記述子）のデッド `@tz.free` 分岐ダイヤモンドを出力時点で除去した（128B 超過時にヒープ確保へフォールバックしうる `concat_into` 戻り値や `phi` 合流値は保守的に除外し、`PM12` スタック配列の `llvm.lifetime.end.p0` マーカーは維持）。
  - `String.len`・`Utf8String.len`・`Array.len`（単相化インスタンス `len.$mono.*` を含む）の直接呼び出しおよびパイプライン呼び出しを、一時 `alloca` スピル＋`call fastcc` を介さずディスクリプタの長さワード抽出命令へ直接インライン展開した。
- **検証結果**:
  - `"m0-" + str x` に対する `String.len` 関数（`prefix_len`）では、リテラルおよび 40B 整数バッファのデッド `@tz.free` 分岐と `String.len` 呼び出しが完全に除去された。静的リテラル連結のみの関数（`pr39_literal_concat_fold` の `folded`）ではデッド `@tz.free` が 0 個となり、ヒープランタイム自体の不要リンクも解消された。
  - `suite_codegen` 全 242 件（`direct_locals` 追加回帰テスト・`debug_info`・`tail_recursion`・`stack_frames`・`call_specialization`・`param_facts`）、`tsuzuri-fast-backend` 全 19 件、`suite_stdlib`（`strings`・`arrays`・`compact_strings` 78 件）、`suite_numeric`（30 件）が全件通過し、Counting アロケータ検査でメモリリーク・二重解放 0 件を確認した。

## 落とし穴

- `concat_into(ptr %v0, ...)` の **戻り値** `%v14` は、合計長がスタックバッファ容量（128 B）を超えた場合にヒープ確保ポインタを返すため、`%v14` 自体は `unowned_ssa` に入れてはならない（従来の `%v41 == %v0` 検査＋`@tz.free` 分岐が必要！省略できるのは入力オペランドのリテラル `%v2` と 40B 整数バッファ `%v13` である）。
- `PM12` スタック配列に所有要素（`string` 等）が入っている場合、バッファ自体の `@tz.free` は不要でも **各要素の Drop ループ** は必要である点に注意すること（スカラー `Copy` 要素配列のみ Drop 全体が不要）。

## 対象外

- 複数の基本ブロック（`phi` 合流）を跨ぐ汎用エスケープ・プロヴェナンスデータフロー解析。
