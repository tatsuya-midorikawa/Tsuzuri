# PR09: 配列・スライス・`Vec`・文字列の `.length >= 0` 不変条件の LLVM 伝達

| 項目 | 内容 |
| --- | --- |
| ID | PR09 |
| 分類 | 実行速度（LLVM 境界検査除去・LoadCombine・自動ベクトル化） |
| 優先度 | P1（言語仕様・API を変えずに既存の全コードの生成命令を改善できる） |
| 規模 | S |
| 依存 | [PR01](_completed/PR01-ownership-facts.md), [F12](../_features/_completed/F12-bounds-check-elimination.md) |
| 後続 | [PR10](PR10-bounds-check-assert-mask-and-field-length.md) |
| 関連 | [PR02](_completed/PR02-integer-ranges.md), [D18](../_features/D18-unaligned-byte-word-load-store.md) |
| 状態 | todo |
| 起票 | 2026-12-06（`roc-deflate` を参考にした DEFLATE 実装と `libdeflate` v1.25 の比較検証・ARM64 逆アセンブルから起票） |
| 承認 | 不要（意味論・トラップ・ABI を変えない内部 LLVM IR の事実付与） |
| 改善する劣位 | 内部関数で配列・スライスの長さ `len` が非負（`0 <= len <= i64::MAX`）であることを LLVM が知らず、`pos <= data.length - N` のような範囲判定から後続の境界検査を消せず、LoadCombine（4/8 バイト結合ロード）も失敗する |
| 主な影響ファイル | `src/llvm/emitter_expr.rs`, `src/llvm.rs`, `src/llvm_facts.rs`, `tests/bounds_checks.rs`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/control`, `benchmarks/bounds_shapes`, バイト列スキャン／ハッシュチェーン走査の小規模カーネル（native `-O3` および WASM `-O3`） |

## 目的

配列 `[T]`・スライス（`ref [T]`・`ref mut [T..]`）・`Vec<T>`・`string`・`utf8string` の長さフィールドは、言語の不変条件として常に非負（`0 <= len <= i64::MAX`）である。この事実を内部関数の LLVM IR へ `!range` メタデータまたは `@llvm.assume` で伝達し、利用者が関数入口に手動で `assert (xs.length >= N)` を書かなくても LLVM の境界検査除去・LoadCombine・ループベクトル化が機能するようにする。

## 現状

- `export` 関数の公開 ABI 入口（`src/llvm_abi.rs`）では、ホストから受け取るバッファ記述子の長さに対して負値チェック（`tbnz x1, #0x3f, trap`）が入るため、公開ラッパー直下では LLVM が `len >= 0` を知る。
- 一方、内部関数では配列・スライス記述子 `{ ptr, i64 }` の長さ（`extractvalue ..., 1` や引数経由のロード）に非負の事実が付かない。
- `roc-deflate` 相当の DEFLATE 実装を Apple M1 Max（Apple Clang 21、`-O3`）で逆アセンブルした結果、内部関数 `hc_longest_match` 内で `if pos >= 0 && pos <= data.length - 4` と書いても、LLVM は `data.length < 0` による `data.length - 4` のアンダーフローを否定できず、4 バイト合成が単一の `ldr w` に結合されず 4 回の `ldrb` ＋ 6 回の境界検査（20 命令超）に残った。
- 関数入口に `assert (input.length >= 4)` 等を手動追加するだけで、同箇所が単一の `ldr w` へ縮退し、`canterbury.bin` の L1 圧縮が `178.0 → 240.2 MB/s`（+35%）、L6 が `67.3 → 82.9 MB/s`（+23%）へ改善した。
- `@llvm.assume(i1)` の宣言と発行自体は `src/llvm_control.rs` の `narrow_range_loop` で既に使用実績がある。

## 仕様（案）

- コレクション・文字列記述子から長さを取り出す箇所（および内部関数の配列・スライス・文字列・`Vec` 引数の入口）で、値が `0 <= len <= i64::MAX` であることを LLVM へ伝える。
  - メモリ上の `load i64` には LLVM IR の半開区間メタデータ `!range !{i64 0, i64 -9223372036854775808}`（符号付き非負全範囲 `[0, 2^63)`）を付与する。
  - 値渡し／参照渡しの記述子から `extractvalue { ptr, i64 } %arg, 1` で得た SSA 値には、関数の入口など一度だけ `@llvm.assume(i1 %nonneg)` を出すか、対応 LLVM で `range(...)` 属性を付与する（同梱 Clang / LLVM 21 の挙動と IR サイズへの影響を確認して選定）。
- 意味論（正常時の値・トラップの有無と位置・評価順序・所有権）は一切変えない。
- `-O0`・`--backend fast` のビルド速度や出力サイズを悪化させないよう、命令が増える経路は `-O1` 以上に限定する（メタデータのみの付与なら最適化水準に依らずコストは極小）。

## 設計

1. 対象ツールチェーン（macOS / Linux / Windows / WASM の LLVM 21 系）で `load` の `!range`、`@llvm.assume`、および引数属性 `range(...)` の受理と `-O3` での LoadCombine・CVP・SCEV 効果を確認する。
2. `src/llvm_facts.rs` と `src/llvm/emitter_expr.rs`（`TypedExprKind::Length`・`checked_element_pointer`・`array_slice`・内部関数入口）で、重複なく決定的に事実を付与する位置を決める。
3. `src/llvm_dedup.rs`（PB15/PB30）および `src/llvm_split.rs`（PB07）がメタデータ番号や属性を正しく扱うことを確認する。
4. 公開 ABI（ホストから負の長さを渡す不正入力を入口でトラップする検査）は絶対に省略せず、検証を通過した後の内部表現でのみ不変条件を表明する。

## テスト計画

- 内部関数で `pos >= 0 && pos <= data.length - 4` / `data.length - 8` を書いた場合に、`-O3` の生成 IR・オブジェクトで余分な境界検査が消え、4/8 バイトロードが単一ロードへ結合されることを `tests/bounds_checks.rs` で検証する。
- 公開 ABI へ負の長さを渡す既存テストが引き続きトラップすることを確認する。
- native・WASM の `-O0`・`-O3`、全 5 ホスト（CI）で既存テストと IR 決定性を確認する。
- `benchmarks/bounds_shapes`・`benchmarks/control` とバイト列スキャンカーネルで前後計測を行う。

## 受け入れ条件

- [ ] 内部関数の配列・スライス・`Vec`・文字列の長さに対して非負の事実が LLVM へ渡され、手動 `assert (xs.length >= 0)` なしで `pos >= 0 && pos <= xs.length - 4` 内の境界検査除去およびロード結合が機能する。
- [ ] 公開 ABI の負長トラップを含む既存の境界検査・トラップ位置テストがすべて維持される。
- [ ] 全テスト（native / WASM、`-O0` / `-O3`）が通り、IR 出力が決定的である。
- [ ] `-O0` ビルド時間および既存ベンチマークに有意な退行がない。

## 対象外

- 算術演算への無条件の `nsw`／`nuw` 付与（[PR02](_completed/PR02-integer-ranges.md) の範囲）。
- 利用者定義の整数型の値域制約や、`unsafe` な未検査添字 API の導入。
