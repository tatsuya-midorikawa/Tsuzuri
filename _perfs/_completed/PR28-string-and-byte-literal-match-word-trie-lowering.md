# PR28: 文字列・バイト列リテラル群に対する `match` の「長さ `switch` ＋ 非整列 2/4/8B ワード比較決定木（Trie）」への自動下降

| 項目 | 内容 |
| --- | --- |
| ID | PR28 |
| 分類 | 実行速度（HTTP メソッド・パス・ヘッダ名・予約語ディスパッチの $O(K)$ 線形比較から $O(1)$ レジスタ比較木への変換） |
| 優先度 | P2（手書きのバイト長分岐＋1 バイトずつの `&&` 比較ボイラープレートを不要にし、直感的な `match` 式で C 最速手書きコードと同等の機械語を得る） |
| 規模 | M |
| 依存 | [A03](../../_features/_completed/A03-match-exhaustiveness.md), [C03](../../_features/_completed/C03-slices.md), ([A44](../../_features/_completed/A44-byte-string-and-slice-rest-patterns.md)), ([D18](../../_features/_completed/D18-unaligned-byte-word-load-store.md)) |
| 後続 | – |
| 関連 | [PR12](PR12-flat-array-slice-memcpy-and-memcmp.md), [PM03](PM03-compact-strings.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roux-webserver` の HTTP ルーティング・メソッド判定・JSON キー照合の機械語分析から起票） |
| 承認 | 不要（`match` の評価順序・ガード式・フォールスルー意味論を一切変えない `src/llvm_control.rs` の内部下降最適化） |
| 改善する劣位 | `src/llvm_control.rs` が文字列／バイト列リテラルパターンの `match` を上から順の `@tz.string.eq` / 要素比較の `if-else` 連鎖へ下降するため、腕が 5〜20 個あるルータやレキサで毎回関数呼び出しと線形比較が発生する |
| 主な影響ファイル | `src/llvm_control.rs`, `tests/pattern_matching.rs`, `tests/strings.rs`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | HTTP パス／メソッド（5〜16 アーム）・言語予約語（20〜40 アーム）・JSON フィールド名の `match` ディスパッチ時間と生成命令数（native `-O3`・WASM） |

## 目的

`string`・`utf8string`・および `[ubyte]` / `ref [ubyte]`（[A44](../../_features/_completed/A44-byte-string-and-slice-rest-patterns.md) の `"..."B` パターンおよび固定長バイト配列パターン `[71ubyte, 69ubyte, 84ubyte]`）に対する複数リテラル腕の `match` 式を、コンパイラ（`src/llvm_control.rs`）が自動的に **「① 長さによる LLVM `switch` 分岐 → ② 同一長グループ内での非整列 2/4/8 バイト整数ロード比較（または識別バイト位置での `switch` 決定木）」** へ下降する。

これにより、利用者は次のように最も読みやすい宣言的な `match` を書くだけで、手書きの長さチェック＋`Bytes.load_u64_le` 定数比較と同じ **1〜2 レジスタ比較・関数呼び出しゼロ** の機械語を得られる：

```tsuzuri
match path with
| "/plaintext"B -> handle_plaintext ...
| "/catalog"B   -> handle_catalog ...
| "/echo"B      -> handle_echo ...
| "/sse"B       -> handle_sse ...
| _             -> handle_404 ...
```

## 現状

- `roux-webserver` 検証では、`/plaintext`（10B）・`/catalog`（8B）・`/echo`（5B）・`/sse`（4B）や `"GET"` / `"POST"`、JSON フィールド名 `"category"` / `"search"` / `"min_price"` を高速に振り分けるため、`if len == 10 && buf[0] == 47ubyte && ...` のような低水準バイト比較を数十行手書きする必要があった。
- 現行の `src/llvm_control.rs` では、文字列リテラルパターンはアームごとに `@tz.string.eq`（または `utf8string` 比較）を順番に呼ぶ線形 `br` 連鎖を生成する。また [A44](../../_features/_completed/A44-byte-string-and-slice-rest-patterns.md) 単体でもアームごとの `@memcmp` 呼び出しになるため、例えば 12 個のヘッダ／ルート名があると不一致パスで最大 12 回の長さ比較・ポインタ比較が直列に走る。
- Clang / LLVM は整数 `switch` はジャンプテーブル／二分探索へ最適化できるが、`@tz.string.eq` 呼び出し連鎖や別々の基本ブロックに分かれた可変長 `@memcmp` 連鎖を後から長さ別ワード Trie へ組み替えることはできない（特に `PM03` のコンパクト文字列モードでは `utf16` / `latin1` タグ分岐が混ざるためフロントエンドでの構造化が不可欠）。

## 仕様（案）

### 変えてはいけない意味

1. **上から下への優先順位と `when` ガードの評価順序**:
   - `when` ガードを持たない純粋な定数リテラル腕の連続ブロック（またはガードなし腕の集合）を対象とし、**重複リテラルがある場合は必ず最初に書かれた腕が選ばれる**（到達不能警告 `W1003` はフロントエンドで従来どおり報告）。
   - 途中に `when` ガード付きの腕がある場合、ガードの副作用や失敗後の次アームへのフォールバック順序が 1 ミリも変わらないよう、ガード付き腕の前後でグループを区切るか、同一リテラルの失敗先を正確に次候補ブロックへ接続する。
2. **コンパクト文字列（`PM03`: `TSUZURI_STRINGS=compact`）と通常 UTF-16 文字列の両対応**:
   - `utf8string` および `[ubyte]` / `ref [ubyte]` は常に連続 `i8` 配列であるため、全モードで無条件に長さ `switch` ＋ 8/4/2/1 バイト非整列整数比較へ下降できる。
   - `string` は既定モード（`utf16`）では連続 `i16` コード単位配列（文字数 `len` × 2 バイト）としてそのまま長さ `switch` ＋ 8/4/2 バイト比較（4/2/1 UTF-16 単位一括比較！）へ下降できる。`TSUZURI_STRINGS=compact` 有効時はタグ検査または `@tz.string.eq` フォールバックと正確に整合させる。
3. **メモリアクセス安全性（ページ境界超過の完全防止）**:
   - 長さ `switch` で **`scrutinee.length == L` が確定した基本ブロック内でのみ** `[0, L)` の範囲内オフセットから `load i{64,32,16,8}, align 1` を発行する。`L` バイトを 1 バイトでも超えるオーバーリード（例: 5 バイト文字列に対する 8 バイトロード）は ASan 違反およびページ境界 SIGSEGV を起こすため**絶対に行わない**。
   - 例: `L == 10`（`"/plaintext"B`）なら `offset 0` の `load i64, align 1` と `offset 2` の重複 `load i64, align 1`（または `offset 8` の `load i16, align 1`）の **2 ロード＋OR 結合比較 1 回** で 10 バイト全体を完全に照合できる！

### 下降アルゴリズム

1. 連続するリテラルパターン腕（OR パターン `"GET"B | "HEAD"B` を含む）が閾値（例: 2 アーム以上、または 1 アームでも短リテラル `<= 32B` のインラインワード比較）を満たす場合：
2. まず `scrutinee` の長さとデータポインタを 1 度だけ取り出し、候補長さ集合に対する LLVM `switch i64 %len, label %default [ ... ]` を出力する。
3. 同じ長さ `L` に属する候補が 1 つだけなら、上述の重複許容インライン `i64`/`i32`/`i16`/`i8` ロード（`L <= 32` バイト程度まで。それ以上の長大リテラルは単一 `@memcmp`）で一括検証して腕へ分岐する。
4. 同じ長さ `L` に複数の候補がある場合（例: 8 バイトの `"/catalog"B` と `"/metrics"B` と `"/profile"B`）：
   - 候補間で値が異なる最初のワード（または識別力の高いバイト位置）を選んで `switch i64 %word` / `switch i8 %discriminant` で $O(1)$ 分岐し、残りの未検証バイトのみをリーフで比較する決定木を決定的に生成する（マップは `BTreeMap` を使用し IR の決定性を厳守する）。

## テスト計画

- 長さ `0`（空文字列／空バイト列）〜 `33` バイトまでの全モジュロ長（`0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 15, 16, 17, 31, 32, 33`）のリテラル照合と、1 バイトだけ異なる不一致入力（先頭・中間・最終バイト違い）を native（arm64 / x64）・WASM・`TSUZURI_STRINGS=compact`・ASan 有効環境で徹底検証する。
- OR パターン（`"a" | "bb" | "ccc"`）、途中に `when` ガードを挟む `match`、サロゲートペア・非 ASCII UTF-8 / UTF-16 リテラルでの意味一致を検証する。
- `-O3` 生成 IR に `switch i64` と `load i64, ptr ..., align 1` が出力され、`@tz.string.eq` 呼び出しが消えていることを確認する。

## 受け入れ条件

- [x] `utf8string`・`string`・バイト列リテラルの `match` が長さ `switch` ＋ 範囲内ワード比較木へ下降し、32B 以下のリテラル照合に関数呼び出しが発生しない。
- [x] `when` ガード順序・重複アーム優先順位・`TSUZURI_STRINGS=compact`・ASan（1 バイトのオーバーリードもなし）・WASM のすべてで意味が 100% 保たれる。
- [x] 生成 IR が決定的であり、HTTP ルータ／トークナイザ型ベンチマークで線形 `if-else` 連鎖に対する高速化が確認される。

## 対象外

- 大文字小文字を区別しないパターン照合（[D30](../../_features/_completed/D30-bytes-zero-copy-split-trim-and-ascii-case-ops.md) の `Bytes.eq_ignore_ascii_case` で扱う）。
