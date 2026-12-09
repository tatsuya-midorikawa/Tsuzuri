# A50: 整数基底の型安全なビットパック値型（`packed record`）

| 項目 | 内容 |
| --- | --- |
| ID | A50 |
| 優先度 | P3（DFA 遷移表のタグ埋め込み・Huffman エントリ・Unicode 表・プロトコルヘッダでの手書きシフト＆マスクとビット幅バグを一掃する） |
| 規模 | M |
| 依存 | [D04](D04-integer-intrinsics.md), [A07](A07-deriving.md), ([D23](D23-bitwise-shift-compound-assign-and-shift-rhs.md)) |
| 後続 | – |
| 関連 | [PM01](../../_perfs/_completed/PM01-value-layout.md), [D11](D11-const-evaluation.md) |
| 状態 | done |
| 起票 | 2026-12-07（`std/Regex.tz`・`std/Unicode.tz`・試作 `tz-regex` における手動ビットパッキングの SLOC・可読性分析から起票） |
| 承認 | 自律確定（`@packed(U)` 属性とフィールド記法 `field: W`／`field: IntType @bits(W)`／無注釈型全幅、下位 `W` ビットマスク構築、および `as U`／`as Packed` 相互変換を採用） |
| 改善する劣位 | 1 レジスタ・1 メモリロードに複数フィールドを詰める最適化のたびに `(s <<< 16) \|\|\| (e &&& 65535)` や `scalar * 8 + width` のようなマジックナンバー演算と補助関数群を手書きする必要があり、SLOC 増とビットシフトバグの原因になっている |
| 主な影響ファイル | `src/syntax.rs`, `src/parser.rs`, `src/syntax_codec.rs`, `src/frontend_cache.rs`, `src/formatter.rs`, `src/check.rs`, `src/check/checker_expr.rs`, `src/control.rs`, `src/polymorph.rs`, `src/abi.rs`, `src/derive.rs`, `src/const_machine.rs`, `src/const_rules.rs`, `src/const_static.rs`, `src/llvm.rs`, `src/llvm_layout.rs`, `src/llvm/emitter_expr.rs`, `src/llvm/constants.rs`, `src/llvm_control.rs`, `src/llvm_debug.rs`, `src/llvm_facts.rs`, `src/llvm_frame.rs`, `src/semantic.rs`, `src/docgen.rs`, `src/api_diff.rs`, `tests/generic_records.rs`, `tests/formatter.rs`, `tests/lsp.rs`, `docs/language/01-overview-and-declarations.md`, `docs/language/03-types-and-memory.md`, `docs/architecture/03-frontend-and-types.md` |

## 目的

符号なし整数型（`i8u`, `i16u`, `i32u`, `i64u`, `i128u`）をそのまま実行時表現として持ちつつ、論理的なビット幅付きフィールドとして型安全に構築・読み出し・更新できる **`packed record`**（Zig の `packed struct(u32)` 相当）を導入し、**1 命令ロード／ゼロパディングの究極のメモリ密度と通常のレコード構文の可読性・短い SLOC を両立**させる。

## 現状

Tsuzuri の標準ライブラリや高性能カーネルでは、キャッシュ効率と 1 ロード化のために手動の整数ビットパックが多用されている：
- `std/Regex.tz`（60 行・195 行）: UTF-8/16 デコード結果 `scalar * 8 + width`、文字クラス範囲ソートキー `ranges[2 * i] * 2097152 + ranges[2 * i + 1]`
- `std/Unicode.tz`（46 行）: カテゴリラン `entry >>> 5` と `entry &&& 31`
- `tz-regex`（`NodeArena.tz` / `Dfa.tz`）: RefSet ペア `(start <<< 16) ||| (end &&& 65535)`、および DFA 遷移表 `i16u` エントリへの状態番号（12 bit）＋nullability（2 bit）＋skip 種別（2 bit）のパック
- DEFLATE（`Inflate`）: 1 つの `i32u` テーブルエントリへのシンボル番号・ビット長・サブテーブルオフセット・フラグのパック

これらはすべて手書きのシフト・マスク関数と定数リテラルで記述されており、フィールド幅を 1 ビット変更するだけでも全箇所のマスク定数を書き直す必要がある。なお C 言語のビットフィールドはエンディアンやコンパイラ ABI によってビット配置が未規定で移植性がないが、**整数値上の LSB 起点の論理ビットシフト**として定義すれば全 5 ホスト＋WASM で 100% 決定的に一致する。

## 仕様（案）

- **1. 宣言とメモリ表現**:
  ```tsuzuri
  @packed(i16u)
  record TransEntry {
      state: 12,      // bits 0..11 (i16u として読み書き、または bool: 1)
      null_kind: 2,   // bits 12..13
      skip_mode: 2,   // bits 14..15
  } deriving (Eq, Copy)
  ```
  （または `field: i16u @bits(12)` / `bool` は自動で 1 bit など、既存の型注釈文法と最も馴染む記法を着手前に 1 つ確定する）。
  - フィールドの合計ビット数は基底符号なし整数型 `U` のビット幅（8 / 16 / 32 / 64 / 128）以下でなければならない（超過時はコンパイルエラー。未満の場合は上位の未使用ビットを常に `0` に保つ）。
  - **実行時表現と ABI**: LLVM IR 上の表現は基底整数型 `U`（`i16`, `i32`, `i64` 等）そのもの（1 スカラーレジスタ、`Copy`・`Send`・`Capture` 自動実装、配列 `[TransEntry]` も隙間ゼロの `i16` 配列！）とする。
- **2. プラットフォーム非依存の決定的ビット配置**:
  - 先頭フィールドを最下位ビット（bit 0）から順に詰める**算術的定義**（`raw = (f0 & mask0) | ((f1 & mask1) << w0) | ...`）とする。メモリアドレスのバイト順ではなく整数値 `U` のビット位置として定義するため、全ホスト・WASM で `to_bits` / `of_bits` の値も **1 bit の狂いもなく 100% 一致**する。
- **3. 読み書き・レコード更新・変換**:
  - フィールド読み出し `e.state`: `(raw >>> offset) &&& mask`（単一の `ubfx` / `lsr + and` 命令へ下降！）。
  - レコード更新 `{ e with skip_mode = 1 }` / 可変フィールド代入 `e.skip_mode = 1`: `(raw &&& clear_mask) ||| ((val &&& mask) <<< offset)`（ARM64 `bfi` 1 命令へ下降！）。
  - 構築・代入時に値がフィールド幅 `W` を超える場合の扱い（下位 `W` ビットでマスクするか、あるいは境界検査トラップにするか）を明確に仕様化する。
  - 基底整数との無コスト相互変換（`as i16u` / 未使用上位ビットをマスクまたは検査する `of_bits`）を提供する。

## 設計

1. パーサ・型検査器で `@packed(U)` レコードのビット幅合計・対象フィールド型（符号なし整数・符号付き 2 の補数整数・`bool`）を検証し、各フィールドの `(bit_offset, bit_width)` を `RecordDecl` に記録する。
2. `src/llvm/emitter_expr.rs` で `@packed(U)` レコードの構築・フィールド射影・レコード更新 `{ r with ... }`・フィールド代入 `r.f = v` を整数シフト＆マスク IR へ下降させる（`const def` の `const_machine.rs` でも同一のビット演算を行う）。
3. `deriving (Eq, Ord, Hash, Default)` に対応する（未使用上位ビットが常に `0` であるため、`Eq` と `Hash` は基底整数 `U` 1 回の比較・ハッシュだけで済む！）。

## テスト計画

- 8 / 16 / 32 / 64 / 128-bit の各 `@packed` レコードで、構築・全フィールド読み出し・`{ r with f = v }`・`r.f = v`（隣接フィールドを 1 bit も破壊しないこと！）・配列 `[TransEntry]` 格納・`const def` 評価が native（ARM64 / x86-64）および WASM の `-O0`・`-O3` で完全一致することを検証する。
- ARM64 `-O3` 逆アセンブルでフィールド読み出しが `ubfx` / `lsr`、単一フィールド更新が `bfi` に下降し、`sizeof` が基底整数と同一であることを確認する。
- 合計ビット幅超過（例: `i16u` に合計 17 bits）や幅 `0` 指定が明確なコンパイルエラーで拒否されることを確認する。

## 受け入れ条件

- [x] `@packed` レコードが基底整数と同一のレジスタ／配列レイアウトで動作し、全ホスト・WASM・`const def` で 1 bit 単位で同一結果を返す。
- [x] フィールド読み出し・部分更新が隣接フィールドを汚染せず、`Eq` / `Hash` / `tsuzuri fmt` / LSP hover（ビット位置・幅の表示）が正しく動作する。
- [x] `docs/language.md`・`Tsuzuri-Reference` が更新されている（バッチトレイン規約に従い分割章ソース `docs/language/01-overview-and-declarations.md`・`docs/language/03-types-and-memory.md`・`docs/architecture/03-frontend-and-types.md` を更新済み；`docs/language.md`・`docs/architecture.md`・`Tsuzuri-Reference` 合成は統合ブランチで一括実施）。

## 実装サマリー

- **構文解析・AST・フロントエンドキャッシュ・フォーマッタ**:
  - `src/syntax.rs` に基底符号なし整数幅 `PackedWidth`（`i8u`..`i128u`）・`RecordDecl.packed`・`Parameter.bits`（`@bits(W)`）を追加し、`src/parser.rs` で `@packed(U)` 属性および 3 形式のフィールド記法（`field: IntType @bits(W)`・短縮記法 `field: W`・無注釈 `field: IntType`／`bool`、任意の `mut`・`@json` 併用）を実装。`src/syntax_codec.rs`（`FRONTEND_FORMAT = 54`）と `src/formatter.rs` で往復符号化・インターフェースハッシュ反映・整形べき等性を実装。
- **型検査・ビット配置検証・借用規則・自動導出**:
  - `src/check.rs`（`PackedLayout`・`PackedField`・`build_packed_records`）で LSB 起点の決定的ビット配置・フィールド型制約（符号なし／2 の補数符号付き整数・`bool` 以外を `E1003`）・ビット幅境界（幅 `0`、フィールド型ビット幅超過、合計ビット幅 `U` 超過を `E1010`）・`Drop` 実装拒否（`E1016`）・FFI 直接境界拒否（`E1008`）を実装。
  - `src/check/checker_expr.rs`・`src/control.rs`・`src/ownership/call_facts.rs` で基底整数とのゼロコスト変換 `as U`／未使用上位ビットをゼロマスクする `as Packed`、排他借用 `ref mut r.field` の拒否（`E1005`）、共有借用 `ref r.field` の一時スロットスピル（借用脱出 `E1013` 検査維持）、および可変束縛上の `r.field = v`・`r.field += v`・タプル分割代入を実装。`src/derive.rs` で `Eq`・`Hash`・`Default` を単一基底整数比較・ハッシュ・ゼロ初期化へ下降。
- **定数評価・LLVM／DWARF／内部関数事実・LSP／Docgen／API Diff**:
  - `src/const_machine.rs`・`src/const_rules.rs`・`src/const_static.rs` と `src/llvm*.rs` で 8〜128 bit 全幅の構築・符号なし／符号付き抽出・部分ビット更新・パターン分解・静的 `.rodata` 定数を共通の算術シフト＆マスク定義で統一し、DWARF 基本型（`DW_ATE_unsigned`）および `llvm_facts` スカラー TBAA／`noundef` に対応。`src/semantic.rs`・`src/docgen.rs`・`src/api_diff.rs` で `@packed(U)` ヘッダとビット範囲（`bits 0..11, 12 bits` 等）の LSP ホバー・ドキュメント出力・公開 API 差分検出を実装。
- **検証**:
  - `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`syntax_codec` 単体テスト、`suite_types`（Native `-O0`/`-O3`・`-g`・WASM `-O0`/`-O3`・`--backend fast`・`const def` 完全一致、および ARM64 `-O3` 逆アセンブルでの `ubfx`・`sbfx`・`bfi`・2 バイトストライド `ldrh` 確認）、`suite_frontend`（`formatter`）、`suite_tooling`（`lsp`）、`fast_backend` 全件 PASS。

## 対象外

- 参照やヒープ所有型を含むレコードへの `@packed` 指定（コンパイルエラーで拒否）。
- C 言語の未規定 ABI ビットフィールドとの直接 FFI マッピング（FFI 境界では明示的に基底整数 `uint32_t` 等として受け渡す）。
