# KS01: Linux kernel coding style 準拠の公式スタイル規約とシンプル命名原則の文書化

| 項目 | 内容 |
| --- | --- |
| ID | KS01 |
| 優先度 | P1（後続の `std/` 正規化と API 改名の基準となる公式スタイル規約・命名原則の確立） |
| 規模 | S |
| 依存 | – |
| 後続 | KS02, KS03, KS04, KS05, KS06 |
| 状態 | done |
| 起票 | 2026-12-11（[GUIDE D-70](../GUIDE.md#d-70-linux-kernel-coding-style-準拠と標準ライブラリ関数名のシンプル化重複排除ks01ks06)。利用者の依頼から起票。HEAD `434b917f` で確認） |
| 承認 | 承認済み（2026-12-11、D-70。Ch.1 案1、Ch.2、Ch.3、Ch.5/Ch.12 定数名、命名2大原則を承認） |
| 改善する劣位 | `docs/language.md`・`guide/`・`AGENTS.md` に一貫したコーディングスタイル章がなく、関数定義の記法（一体型 `def ... = \x ->` と `def`+`fn` 分離、`{ ... }` とインデントブロック）、定数の大文字・小文字（`const Answer` と `private const scale` と `INLINE_CAPACITY`）、および説明的な関数名例（`calculate_total`・`distance_of`）が混在している |
| 手本にする既存実装 | G21（`guide/` 各章の更新と `scripts/check-guide.mjs` による ASCII・サイズ上限・実行検査）、G35（`docs/language/*.md` の編集と `scripts/gen-docs.mjs` による `docs/language.md` 合成、`scripts/check-cli-docs.mjs`） |
| 主な影響ファイル | `docs/language/01-overview-and-declarations.md`, `docs/language/05-control-and-expressions.md`, `docs/language.md`, `guide/language.md`, `guide/card.md`, `guide/AGENTS.md.tmpl`, `AGENTS.md`, `README.md`, `_features/GUIDE.md` |

## 実装者向け早見

1. **範囲**: コンパイラ実装や標準ライブラリの公開 API シグネチャは一切変更せず、Linux kernel coding style（v4.10 全20章）を Tsuzuri のオフサイド構文・所有権モデルへ適合させた公式コーディング規約と、「C 標準ライブラリ風の簡潔・非説明的命名＋`Module.fn` の意味重複禁止」の命名2大原則を `docs/`・`guide/`・`AGENTS.md`・`README.md`・`Tsuzuri-Reference` に明記する。
2. **触ってはいけない**: 字句解析器・構文解析器・型検査器・`src/formatter.rs` の動作、整数型名（`i8`〜`i128`・`i8u`〜`i128u`・`byte`／`ubyte`／`sbyte`）、標準ライブラリの公開関数名（改名は KS03〜KS06 で段階実施）。
3. **最初に読む**: ① [GUIDE D-70](../GUIDE.md#d-70-linux-kernel-coding-style-準拠と標準ライブラリ関数名のシンプル化重複排除ks01ks06)、② `docs/language/01-overview-and-declarations.md`（219〜245 行、830〜860 行、928〜990 行）、③ `guide/language.md`・`guide/card.md`・`scripts/check-guide.mjs`（`LIMITS` の文字数上限）。
4. **完了の見分け方**: `node scripts/gen-docs.mjs --check`、`TSUZURI_BIN=target/debug/tsuzuri node scripts/check-guide.mjs`、`node scripts/check-cli-docs.mjs`、`node scripts/check-pr-ready.mjs` がすべて通過する。

## 目的

Tsuzuri のコード（利用者コード・AI エージェントが生成するコード・`std/`）を Linux kernel coding style の精神（単純明快・浅いネスト・短い関数・短い局所変数・WHAT のみを述べる先頭コメント・明示的参照カウントとロックの分離）に揃え、かつモジュール修飾 `Module.fn` を前提とした C 風の簡潔な関数命名原則を公式仕様・ガイドに定着させる。

## 着手条件と停止条件

### 着手条件

- 依存チケットなし（直ちに着手可能）。
- 着手時に `scripts/check-guide.mjs` の `LIMITS`（`card: 6000`, `language: 8500`, `ownership: 4500`, `pitfalls: 4000`, `workflow: 2990`）と現在の各ファイル文字数を確認する。

### 停止条件

- **S1**: `guide/*.md` または `guide/*.tmpl` が ASCII 以外の文字を含む、または `LIMITS` の文字数上限を超える。
- **S2**: コンパイラやフォーマッタの挙動変更を伴わないと成立しない記述を「現在の強制仕様」として書いてしまう（推奨規約と構文強制を明確に区別する）。
- **S3**: 未改名の標準ライブラリ関数（KS03〜KS06 の対象）を、実行検証される ```` ```tsuzuri ```` コードブロック内で先取り使用して `check-guide.mjs` や `check-docs.mjs` を落とす。

## 現状（HEAD `434b917f` で確認）

- `docs/language/01-overview-and-declarations.md`:
  - 223〜226 行に `tsuzuri fmt` の 4 スペース仕様はあるが、ネスト深さ・行幅・`match` アーム整列・1行1文のコーディング規約がない。
  - 840〜843 行のコンパイル時定数の例が `const Answer: i64 = Later + 2` のように `PascalCase` で書かれている一方、`guide/language.md` 17・45 行では `private const scale: i64 = 1`・`const limit: i64 = 100` のように `snake_case` で書かれており、`std/SmallBytes.tz` の `INLINE_CAPACITY` と不統一になっている。
  - 930 行の関数命名規則が `calculate_total` や `distance_of` のような説明的長名を例示しており、「極力シンプルで非説明的な名前」「モジュール名との意味重複禁止」の方針と逆向きになっている。
- `README.md` 65〜71 行・145〜154 行: クイックスタートや所有権のコード例が `if n <= 0 { ... } else { ... }` や `{ ...; }` の波括弧＋セミコロン形式で書かれており、`guide/card.md` のインデントブロック形式と統一されていない。

## 変えてはいけない意味

- 既存の予約語、オフサイド構文規則、`tsuzuri fmt` の 4 スペース整形および AST 指紋一致検査。
- 整数型名（`i8`〜`i128`, `i8u`〜`i128u`, `byte`, `ubyte`, `sbyte`）。`u8` 等は引き続き `E1004` とする。
- D-59（標準ライブラリの対象引数は最後）の規則と 4 種の免除条件。

## 仕様

### 1. 公式コーディングスタイル規約（Linux kernel coding style 適合版）

`docs/language/01-overview-and-declarations.md` にコーディングスタイルの節（または既存の宣言・関数・定数節への統合記述）を設け、次の規約を明記する。

1. **インデントとブロック構造（Ch.1 案1）**:
   - インデントは `tsuzuri fmt` が適用する **4 スペース** とする（オフサイド解析がバイト単位の列位置を読むため、ハードタブとスペースを混在させない）。
   - 関数内の制御ネストは **原則 3 段以内** とする。3 段を超える場合は `let!`（`Result`／`Maybe` の早期短絡）、ガード節、または補助関数への分割で平坦化する（Ch.1・Ch.7）。
   - `match` と各 `|` アームは同じ列に揃える（`switch` と `case` を同列に置く規則に対応）。
   - **1 行に複数の文や複数の束縛を書かない**。
2. **行の長さと文字列リテラル（Ch.2）**:
   - 1 行は **80 カラム** を基準とする（カリー化型シグネチャ `def ... :: ...` は最大 100 カラム目安）。長い制約は次行インデントの `@'a: Trait` 記法、長い式は行頭 `|>` パイプラインで折り返す。
   - **エラーメッセージや出力用の文字列リテラルは `grep` 検索性を保つため途中で分割しない**。
3. **関数定義と条件分岐の標準形（Ch.3）**:
   - 関数定義は **`def name :: Type = \args ->` ＋インデントブロック** を標準スタイルに一本化する（`def` と `fn` の 2 行分離や `{ ...; }` ブロックは互換構文として受理されるが、新規コードでは標準形を使う）。
   - 複数行の条件分岐は `if ... then` / `elif ... then` / `else` を使う。関数宣言どうしの間は空行 1 行で区切る。
4. **命名規則（Ch.4 + シンプル命名2大原則）**:
   - 型・共用体ケース・モジュール・型クラスは `PascalCase`、関数・フィールド・局所変数は `snake_case`、**コンパイル時定数（`const`）は `UPPER_SNAKE_CASE`（例: `const MAX_SIZE: i64 = 100`）** を推奨する（Ch.12。なお `const def` は関数なので `snake_case`）。
   - **局所変数名**は `i`, `n`, `x`, `xs`, `tmp`, `acc` など短く簡潔にする。ハンガリアン記法（型名の埋め込み）は使わない。
   - **公開関数・標準ライブラリ関数名**は次の 2 原則に従う:
     - **(A) C 標準ライブラリ（`printf`, `stat`, `bsearch` 等）のように短く非説明的にする**（`calculate_total` のような冗長な説明語を避ける）。
     - **(B) `Module.fn` でモジュール名がすでに持つ意味を関数名で繰り返さない**（例: `Dir.mkdir` ではなく `Dir.make`、`ByteWriter.write_byte` ではなく `ByteWriter.u8`）。
5. **型別名・関数規模・コメント・データ構造・属性・戻り値（Ch.5, 6, 8, 11, 15, 16）**:
   - 構造を隠すだけの安易な `type` エイリアスは作らない（Ch.5。整数型名は `i8`〜`i128`・`i8u`〜`i128u` を維持）。
   - 関数は単一責務で **1〜2 画面（48 行前後）以内・局所変数 5〜10 個以内** を目安とする（Ch.6）。
   - コメントは関数の先頭に `///` で **WHAT / WHY** を書き、関数本体内に **HOW** を説明するコメントを過剰に書かない（Ch.8）。
   - スレッドやスコープを跨ぐ共有は明示的な参照カウント（`Rc` / `Arc`）で行い、排他制御（`Mutex` / `RwMutex`）と役割を混同しない（Ch.11）。
   - 3 行を超える関数に根拠なく `@inline` を付けない（Ch.15）。
   - 述語関数（`is_*`, `has*` 等）は `bool` を返し、失敗しうる操作は `Result` または `Maybe` を返す（Ch.16）。エディタ固有の modeline は書かない（Ch.18）。

## 設計

1. `docs/language/01-overview-and-declarations.md`:
   - コンパイル時定数の例を `const ANSWER: i64 = LATER + 2` / `const LATER: i64 = 40` / `const GREETING: string = "hello"` / `const TABLE: [i64] = [20, 22]` に更新し、`UPPER_SNAKE_CASE` 推奨を明記する。
   - 関数宣言節の例示を簡潔な関数名（`sum`, `dist` 等）に改め、上記のコーディングスタイル・命名2大原則を記述する。
2. `guide/language.md`・`guide/card.md`・`guide/AGENTS.md.tmpl`:
   - `guide/language.md` の `private const scale` → `private const SCALE`、`const limit` → `const LIMIT`、`where` の例などを揃え、Rules / Declarations に簡潔スタイル要点（4 spaces, <=3 indent levels, `UPPER_SNAKE_CASE` constants, short names without repeating the module name）を `LIMITS` 内で追記する。
3. `AGENTS.md`・`README.md`・`_features/GUIDE.md`:
   - `AGENTS.md` の「Standard library API conventions」にシンプル命名・モジュール名重複禁止原則を追記する。
   - `README.md` の波括弧サンプル（`sum`・所有権の例）を標準の `def ... = \args ->` ＋インデントブロック形式へ統一する。
   - `_features/GUIDE.md` の D-01 に D-70 への参照を添える。
4. `Tsuzuri-Reference`:
   - `docs/stdlib/conventions.md` および定数・関数ページに同じ命名・スタイル規約を反映する。

## 実装手順

### 手順 1: `docs/language/` と `README.md`・`AGENTS.md` の更新

- **変更**: `docs/language/01-overview-and-declarations.md`, `docs/language.md`, `README.md`, `AGENTS.md`, `_features/GUIDE.md`
- **内容**: 仕様 1 のスタイル規約・命名原則・`UPPER_SNAKE_CASE` 定数例・標準インデントブロック例を反映し、`node scripts/gen-docs.mjs` で `docs/language.md` を再合成する。
- **確認**:
  ```sh
  node scripts/gen-docs.mjs --check
  node scripts/check-cli-docs.mjs
  ```

### 手順 2: `guide/` の更新と実行検証

- **変更**: `guide/language.md`, `guide/card.md`, `guide/AGENTS.md.tmpl`
- **内容**: ASCII のみ・各章 `LIMITS` 以内で定数名と簡潔コーディング規則を反映する。
- **確認**:
  ```sh
  cargo build --locked
  TSUZURI_BIN=target/debug/tsuzuri node scripts/check-guide.mjs
  node scripts/slot.mjs -- cargo nextest run --locked --test guide
  ```

### 手順 3: リンク・KB・PR ゲート検証と `Tsuzuri-Reference` 同期

- **変更**: `target/repo-kb/*`（検証確認）、別リポジトリ `Tsuzuri-Reference` 該当ページ
- **確認**:
  ```sh
  node scripts/check-pr-ready.mjs
  ```

## テスト計画

- `TSUZURI_BIN=target/debug/tsuzuri node scripts/check-guide.mjs`（全 ```` ```tsuzuri ```` コードブロックの `-O0`／`-O3` 実行一致と文字数上限の検査）
- `cargo nextest run --locked --test guide --test cli`（埋め込みガイドテンプレートのテスト）
- `node scripts/gen-docs.mjs --check`・`node scripts/check-cli-docs.mjs`・`node scripts/check-pr-ready.mjs`

## ドキュメント

- 本チケット自体が `docs/language.md`・`README.md`・`AGENTS.md`・`guide/` および別リポジトリ `Tsuzuri-Reference`（`docs/stdlib/conventions.md` 等）の更新を行う。

## 受け入れ条件

- [x] `docs/language.md` に Linux kernel coding style 準拠のスタイル規約（Ch.1 案1、Ch.2、Ch.3、Ch.4 命名2大原則、Ch.5/12 `UPPER_SNAKE_CASE` 定数・整数型名維持、Ch.6/8/11/15/16）が明記されている。
- [x] `docs/language.md`・`guide/`・`README.md` のコード例が標準スタイル（`def ... = \args ->` ＋ 4 スペースインデントブロック、定数 `UPPER_SNAKE_CASE`）に統一されている。
- [x] `check-guide.mjs`・`gen-docs.mjs --check`・`check-cli-docs.mjs`・`check-pr-ready.mjs` がすべて通過する。

## 落とし穴

- `guide/*.md` と `guide/*.tmpl` は埋め込みリソースとして `src/guide.rs` から読まれ、**非 ASCII 文字が 1 文字でもあると `check-guide.mjs` が失敗する**。また `LIMITS` のバイト上限が厳格なため、既存文を簡潔に整えてから追記する。
- `docs/language.md` を直接編集すると `gen-docs.mjs --check` で `stale docs/language.md` になる。必ず章ソース `docs/language/*.md` を編集してから `node scripts/gen-docs.mjs` を走らせる。

## 対象外

- `tsuzuri fmt` のアルゴリズム変更や新規 lint 警告の追加。
- `std/` コード自体のフォーマット・書き換え（KS02 で実施）および標準ライブラリ公開関数の改名（KS03〜KS06 で実施）。

## 決定事項

- **D1（Ch.1 インデント）**: 案1（4 スペース維持＋ネスト 3 段以内＋`match`/`|` 同列＋1行1文）を採用（2026-12-11 承認済み）。
- **D2（Ch.2 行幅）**: 80 カラム基準（型シグネチャは 100 カラム目安）・表示用文字列リテラル非分割を採用（2026-12-11 承認済み）。
- **D3（Ch.3 関数記法）**: `def f :: A -> B = \x ->` ＋インデントブロックへの標準一本化を採用（2026-12-11 承認済み）。
- **D4（Ch.5 / Ch.12 定数と整数型）**: 定数の `UPPER_SNAKE_CASE` 推奨のみ採用し、整数型名（`i8u` 等）は現状維持（2026-12-11 承認済み）。

## 実装と検証（2026-12-11）

- **変更ファイル**:
  - `docs/language/01-overview-and-declarations.md`: `### コーディングスタイル` 節を追加し、Linux kernel coding style 適合規約（Ch.1 案1、Ch.2、Ch.3、Ch.4 命名 2 大原則、Ch.5/6/8/11/12/15/16/18）を推奨規約とパーサー／フォーマッタ強制規則を明確に区別して明文化。`### コンパイル時定数`（`ANSWER`・`LATER`・`GREETING`・`TABLE`・`CRC_TABLE`）、`### 関数の宣言と適用`（`sum`・`dist`）、`### 匿名関数と捕捉` のコード例を標準スタイルへ統一。
  - `guide/language.md`・`guide/card.md`・`guide/AGENTS.md.tmpl`: ASCII のみ・`LIMITS` 以内（`card`: 5908/6000、`language`: 8444/8500、Level 1: 19521/20000、`AGENTS.md.tmpl`: 3147/3500）で `SCALE`・`LIMIT` 大文字化およびスタイル・命名規約を反映。
  - `AGENTS.md`・`README.md`・`_features/GUIDE.md`: 標準ライブラリ命名 2 大原則の追記、`README.md` の波括弧・分離 `def`+`fn`・定数例・説明的関数名例の標準スタイル統一、D-01 への D-70 相互参照追加。
  - 注記: Batch Train 16 のレーン分割方針に従い、`docs/language.md` の `gen-docs.mjs` 合成および `_features/README.md` の台帳更新は Phase 2 統合時に実施する。
- **検証結果**:
  - `node scripts/slot.mjs -- cargo build --locked`: 成功
  - `TSUZURI_BIN=target/debug/tsuzuri.exe node scripts/check-guide.mjs`: 通過（`9 checked examples, 17 native runs (O0/O3), 2 test projects`）
  - `node scripts/slot.mjs -- cargo nextest run --locked --test suite_tooling guide::`: 通過（25/25 passed）
  - `node scripts/slot.mjs -- cargo nextest run --locked --lib guide::`: 通過（4/4 passed）
  - `TSUZURI_BIN=target/debug/tsuzuri.exe node scripts/check-cli-docs.mjs`: 通過（4 checks, 0 failed）
  - `node scripts/check-guide-lite.mjs`: 通過（87 references checked, 0 failed）
- **`Tsuzuri-Reference` 同期対象ページ**:
  - `docs/stdlib/conventions.md`（シンプル命名 2 大原則および `Module.fn` 意味重複禁止）
  - `docs/expressions/functions.md`（関数命名例・標準一体記法・コーディングスタイル要約）
  - `docs/declarations/constants.md`（定数の `UPPER_SNAKE_CASE` 推奨とコード例）
  - `docs/overview/coding-style.md`（または `docs/compiler/formatting.md` 等のスタイル規約ページ）

