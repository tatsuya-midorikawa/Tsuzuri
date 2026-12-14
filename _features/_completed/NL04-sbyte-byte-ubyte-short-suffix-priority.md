# NL04: サフィックス省略最優先・`sbyte`/`byte`/`ubyte` の `y`/`uy` 短縮形優先ルール徹底と `0x...byte` 対応

| 項目 | 内容 |
| --- | --- |
| ID | NL04 |
| 優先度 | P1 |
| 規模 | S |
| 依存 | NL01, NL02, NL03 |
| 後続 | – |
| 状態 | done |
| 起票 | 2026-12-14（[GUIDE D-71](../GUIDE.md#d-71-数値リテラルの全小文字短縮サフィックス優先化と期待型省略推論精度損失検査nl01nl03)。HEAD `07f666e7` で確認） |
| 承認 | 承認済み（2026-12-14、D-71 追補） |
| 改善する劣位 | `benchmarks/algorithm/deflate/tsuzuri/Deflate.tz`・`std/`・`docs/`・`README.md` 等に `0ubyte`・`3i16u` のような冗長な型名・別名サフィックスが残存しており、また 16 進リテラル `0xFFbyte` で先頭 `b` が 16 進数字に消費され字句エラーになっていた |
| 手本にする既存実装 | `src/lexer.rs`（`numeric_suffix`・`Lexer::number`）、`src/formatter.rs`、`docs/language/01-overview-and-declarations.md` |
| 主な影響ファイル | `src/lexer.rs`, `src/frontend_cache.rs`, `tests/formatter.rs`, `benchmarks/algorithm/deflate/tsuzuri/Deflate.tz`, `benchmarks/algorithm/deflate/tsuzuri/Main.tz`, `benchmarks/stream_window/Main.tz`, `examples/currying/Main.tz`, `std/*.tz`, `docs/language/01-overview-and-declarations.md`, `docs/language/02-io-trap-debug-test.md`, `docs/language/05-control-and-expressions.md`, `docs/language/06-numerics-recursion-abi.md`, `docs/language.md`, `README.md`, `guide/card.md`, `guide/language.md`, `guide/AGENTS.md.tmpl` |

## 実装者向け早見

1. **範囲**: (1) `0xFFbyte` の字句解析および `tsuzuri fmt` 正規化（`0xFFuy`）対応、(2) 数値リテラルの 2 段階優先ルール（① 期待型確定時はサフィックス省略、② 型明示が必要なら `10y`・`10uy`・`3us` 等の短縮サフィックスを使用）の仕様書・`README.md`・`guide/`・`Tsuzuri-Reference` への明文化、(3) `Deflate.tz`・`Main.tz`・`benchmarks/stream_window/Main.tz`・`examples/currying/Main.tz`・`std/` のリテラル整理（LLVM IR 完全一致検証付き）。
2. **完了の見分け方**: `check-pr-ready.mjs`、`check-guide.mjs`、`tests/benchmark_algorithm.mjs`、`suite_frontend`・`suite_tooling` がすべて通過する。

## 目的

`sbyte`・`byte`・`ubyte` を含むすべての数値型において、「文脈で型が確定していればサフィックスを省略し、必要な箇所のみ `10y`・`10uy`・`3us` 等の短縮サフィックスを書く」という簡潔な記述スタイルを仕様・ツール・実コード全体で一貫させる。

## 着手条件と停止条件

### 着手条件

- NL01〜NL03 マージ後の `main` から着手する。

### 停止条件

- ベンチマークまたは `std/` の書き換え前後で生成 LLVM IR（`-O0` / `-O3`）が変化した場合。
- `guide/*` が ASCII 制約または文字数上限を超過した場合。

## 仕様

1. **2 段階優先ルール**:
   - **第 1 優先（サフィックス省略）**: 型注釈・関数シグネチャ・配列要素型・演算相手などから期待型が確定している場合はサフィックスを省略する（例: `const LEN_BASE: [i16u] = [3, 4, 5]`、`const LEN_EXTRA: [ubyte] = [0, 0, 1]`）。
   - **第 2 優先（正準短縮サフィックス）**: リテラル自身で型を確定させる場合は全小文字の短縮サフィックス（`sbyte` は `y`、`byte`／`ubyte` は `uy`、`i16u` は `us` 等）を使用し、`10sbyte`・`10byte`・`10ubyte`・`3i16u` のような型名・別名サフィックスは使用しない。
2. **`0x...byte` の字句解析・整形対応**:
   - `Lexer::number` および `lexer::numeric_suffix` において、16 進リテラル `0x<hex_digits>byte`（`0x` 直後に 1 桁以上の 16 進数字があり `_` 区切り直後でない場合）の末尾 `byte` を `i8u` サフィックスとして認識し、`tsuzuri fmt` で `0x<hex_digits>uy` へ正規化する（`0xFFb` は従来どおり 16 進整数 `4091`、`0xbyte`・`0xFF_byte`・`0xFFByte` は `E0001`）。`FRONTEND_FORMAT` を `60` へ更新する。

## 設計

- `Deflate.tz` 等のサフィックス省略適用時は、変更前後の `--emit llvm -O0` および `-O3` 出力が 1 バイト単位で完全一致することを自動検証し、実行性能と意味論の不変性を保証する。

## 実装手順

1. `src/lexer.rs`・`src/frontend_cache.rs`・`tests/formatter.rs` を更新し、`0xFFbyte` の字句解析と `0xFFuy` への整形を検証する。
2. `docs/language/*.md`・`README.md`・`guide/*` を更新し、`gen-docs.mjs` と `repo-kb.mjs build` を実行する。
3. `benchmarks/algorithm/deflate/tsuzuri/`・`benchmarks/stream_window/Main.tz`・`examples/currying/Main.tz`・`std/` を更新し、LLVM IR 一致と各テストスイートを検証する。

## テスト計画

- `node scripts/slot.mjs -- cargo nextest run --locked --lib --test suite_frontend --test suite_tooling`
- `node tests/benchmark_algorithm.mjs target/debug/tsuzuri`
- `TSUZURI_BIN=target/debug/tsuzuri node scripts/check-guide.mjs`
- `TSUZURI_BIN=target/debug/tsuzuri node scripts/check-pr-ready.mjs --base origin/main`

## 受け入れ条件

- [x] `10sbyte`・`0x7Fsbyte` → `10y`・`0x7Fy`、`10byte`・`10ubyte`・`0xFFbyte`・`0xFFubyte` → `10uy`・`0xFFuy` の字句解析と `tsuzuri fmt` 正規化が動作し、`0xFFb`・`0xbyte`・`0xFF_byte` の境界が保たれる
- [x] `Deflate.tz`・`Main.tz`・`benchmarks/stream_window/Main.tz`・`examples/currying/Main.tz` で不要なサフィックスが省略され（残余は短縮サフィックスのみ）、`-O0`/`-O3` の LLVM IR が 1 バイト単位で完全一致し `tests/benchmark_algorithm.mjs` が通過する
- [x] `std/` 内の `sbyte`/`byte`/`ubyte` リテラル表記が `y`/`uy` へ統一され、`docs/language/`・`README.md`・`guide/`・`Tsuzuri-Reference` に 2 段階優先ルールが明記されている
- [x] `check-pr-ready.mjs`・`check-guide.mjs`・単体および統合テストがすべて通過する

## 実装と検証（2026-12-14）

- `src/lexer.rs` の `Lexer::number` と `numeric_suffix` で `0x<hex>byte` を `byte` サフィックスとして切り出す境界処理を追加し、`FRONTEND_FORMAT` を `60` に更新、`src/lexer.rs` 単体テストと `tests/formatter.rs` に検証を追加。
- `Deflate.tz`・`Main.tz`・`benchmarks/stream_window/Main.tz`・`examples/currying/Main.tz` に対し `-O0`/`-O3` LLVM IR 完全一致検証付きでサフィックス省略＋短縮サフィックス化を適用し、`std/` 17 ファイルの `sbyte`/`byte`/`ubyte` リテラルを `y`/`uy` へ統一。
- `docs/language/{01,02,05,06}*.md`・`docs/language.md`・`README.md`・`guide/{card.md,language.md,AGENTS.md.tmpl}` および `Tsuzuri-Reference` に 2 段階優先ルールと `y`/`uy` 優先表記を反映。
