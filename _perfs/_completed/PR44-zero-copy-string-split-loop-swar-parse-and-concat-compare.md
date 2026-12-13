# PR44: 非エスケープ String.split ループのゼロコピー借用走査化・8桁 SWAR 整数パース・一時文字列連結の直接比較下降

| 項目 | 内容 |
| --- | --- |
| ID | PR44 |
| 分類 | 実行速度・省メモリ（`apps/format_join` の対 C++ 速度・RSS 劣位および `cpp/utf16_compare` の対 V8 劣位の解消） |
| 優先度 | P1 |
| 規模 | L |
| 依存 | PR04, PM03, PM16, PR39, PR40, PR43 |
| 後続 | – |
| 関連 | F11 |
| 状態 | done |
| 起票 | 2026-12-13（[results.html](../benchmarks/results.html) における `apps/format_join` および `cpp/utf16_compare` 分析に基づく起票、HEAD `f4245400`） |
| 承認 | 言語表面仕様および外部観測意味論を完全に保つコンパイラ下降・ランタイム高速化のため承認不要 |
| 改善する劣位 | ① `apps/format_join`（100,000 要素）において、64-bit `u64` 10 進文字列（19〜20 文字）が 15B SSO を超過するため `String.split` で 100,000 個の 32B ヒープ文字列が確保され、Tsuzuri（`7.35 ms` / RSS `14.22 MiB`）が 22B SSO を持つ C++20（`6.24 ms` / RSS `8.27 MiB`）に速度・メモリ双方で劣後している。また `@tz.integer.parse.latin1` が 1 桁ずつのスカラー走査である。② `cpp/utf16_compare`（26,215 文字）で `left == right`（`left = strdup ref text + "a"`）が 52 KB バッファをヒープ確保・コピーしてから比較するため、ロープ構造 `ConsString` を持つ V8（`0.0086 ms` vs Tsuzuri `0.0093 ms`）に劣後している |
| 手本にする既存実装 | 単一パス SIMD `String.split`: `src/llvm_strings.rs`・`src/runtime/string_compact.ll`（`PR40`）。一時連結 `.length` の確保除去と WASM 上限検査: `src/llvm/emitter_expr.rs`（`PR39`） |
| 主な影響ファイル | `src/llvm_strings.rs`, `src/llvm/emitter_expr.rs`, `src/runtime/integer.ll`, `src/runtime/integer_compact.ll`, `tests/strings.rs`, `docs/architecture/04-ownership-and-lowering.md` |
| 計測対象 | `apps/format_join` のウォールタイム・ピーク RSS・確保回数、および `cpp/utf16_compare` のウォールタイム・確保回数 |

## 実装者向け早見

- 範囲: ① `let fields = String.split (ref sep) (ref text); for field in fields do ...`（または `for field in String.split (ref sep) (ref text) do ...`）において、`fields` がその `for` ループ以外で使用されず、ループ変数 `field` が読み取り専用（`ref field` での非エスケープ借用または `.length` のみ）で消費され、ループ中に `text`・`sep` が変更されない場合、配列＋各要素文字列のヒープ確保を省略して `text` バッファ上をインプレース走査し非所有 `%tz.string` スライス記述子を `field` へ束縛する。② `@tz.integer.parse.latin1` の 10 進パースループに 8 バイト一括 SWAR 数値変換ファストパスを導入する。③ 比較演算（`==`, `!=`, `<`, `<=`, `>`, `>=`）の直接オペランド（または単一使用 `let` 束縛）としてのみ消費される一時文字列連結 `a + b` を、ヒープ確保・コピーなしの 2 セグメント連続比較ヘルパーへ下降する（WASM では `F11` 上限検査を維持）。
- 最初に読む: ① `src/llvm/emitter_expr.rs` の `for` ループ下降と文字列連結 `PR39` 最適化箇所 ② `src/llvm_strings.rs` ③ `src/runtime/integer.ll`・`src/runtime/integer_compact.ll`。

## 目的

所有権・借用の静的保証を活かして不要な中間部分文字列確保・一時連結コピーをコンパイル時に完全除去し、`apps/format_join` で C++20 の 22B SSO を速度・省メモリ（RSS）ともに凌駕し、`cpp/utf16_compare` でも JavaScript（V8 `ConsString`）を上回る全言語最速を達成する。

## 着手条件と停止条件

### 着手条件
- 同一レーンの `PB44`・`PB45`・`PR43` 完了後に着手すること。

### 停止条件
- **S1**: `for field in fields` 内で `field` が移動・クローン・外部保存されるケースや、`sep` が空文字列 `""` のエッジケースで `String.split` 本来の仕様（空区切り時の 1 コードユニット分割等）と 1 ケースでも結果が異なる場合（1 文字以上の非空区切りまたは確実な条件に絞るか、空区切り分岐も正確に扱うこと）。
- **S2**: WASM ターゲットで `F11` 線形メモリ上限を超えるべき巨大文字列連結や `String.split` がトラップしなくなる場合（WASM 非 Host アロケータ時は `@tz.wasm.heap_fits` 検査を保持するか Native 限定／上限検査付きとすること）。

## 現状と計測

- `apps/format_join`: Tsuzuri `7.35 ms` / RSS `14.22 MiB` vs C++ `6.24 ms` / RSS `8.27 MiB`（`String.split` だけで 100,000 回のヒープ確保＋解放）。
- `cpp/utf16_compare`: Tsuzuri `0.00931 ms` vs JavaScript `0.00864 ms`。

## 変えてはいけない意味

- `String.split` の区切り仕様（末尾空トークン保持、空文字列入力、Latin-1 / UTF-16 両対応）。
- `Parse.parse` のアンダースコア区切り（`"1_000"`：SWAR で非数字バイトを検出したら即座に既存スカラーパスへ継続すればアンダースコア・オーバーフロー境界とも 100% 互換！）・基数プレフィックス・符号・型範囲検査。
- 文字列比較の UTF-16 コードユニット辞書順意味論と WASM メモリ上限トラップ（`F11`）。

## 仕様

### 前提とする他チケットのインターフェース
- `PB44`: 単一 `Compact` 文字列表現。
- `PB45`: 非所有 `%tz.string` 値の Drop 省略。

### 後続に提供するインターフェース
- ゼロコピー `String.split` ループ走査、SWAR 整数パーサ、2 セグメント連結比較。

## 設計

1. **非エスケープ `String.split` ループのゼロコピー走査下降**:
   - `for item in String.split (ref sep) (ref text)`（および単一使用の不変 `let items = String.split ...; for item in items`）を検出し、`item` がループ本体で移動・エスケープせず（`ref item` のみ）、`text` と `sep` がループ中に生存・不変である場合（WASM メモリ制限対象外または上限チェック済み）：
   - `sep` が長さ 1 の Latin-1 文字かつ `text` が Latin-1（または SSO）であるホットパスでは、`memchr` / 16B SIMD スキャンで次の区切り位置 `next` を見つけ、`{ ptr = text_ptr + pos, len = (next - pos) | LATIN1_BIT }` の非所有 `%tz.string` をスタックスロットに置いてループ本体を実行する（`text` が UTF-16 または `sep.length != 1` の場合は汎用スライス検索または既存 `@tz.string.split` へフォールバックさせれば実装が極めて簡潔かつ 100% 安全！）。
2. **`@tz.integer.parse.latin1` の 8 桁 SWAR 高速パス**:
   - 10 進（`base == 10`）かつ残りバイト数 `>= 8` かつ現在値 `acc <= (u64::MAX - 99_999_999) / 100_000_000` の間、リトルエンディアン 8 バイト `w` をロードし、`((w - 0x3030303030303030) | (0x3939393939393939 - w)) & 0x8080808080808080 == 0` で 8 文字すべてが `'0'..'9'` であることを 4 命令で判定する。真なら SWAR 乗算（`0xa01`, `0x640001`, `0x271000000001`）で 8 桁の整数値 `chunk` を一括算出し `acc = acc * 100_000_000 + chunk; idx += 8` で進める。偽（`_` や非数字を含む場合）または残り `< 8` 桁は既存の 1 バイトスカラー検証ループへそのまま合流する（意味論 100% 同一！）。
3. **一時文字列連結の直接比較下降**:
   - `(a + b) == (c + d)` / `(a + b) < (c + d)`（および片側のみ連結、または直前の単一使用不変 `let left = a + b; let right = c + d; if left == right ...`）で `left`/`right` が以降使用されない場合、WASM 上限チェック（必要時）のみ行ったうえで、2 セグメントイテレータ比較 `@tz.string.compare_concat2` / `@tz.string.equal_concat2`（長さ不一致は $O(1)$ 即決、共通プレフィックス `a` と `c` が同一ポインタまたは等値なら末尾 `b` と `d` のみ比較！）を呼び出し、52 KB の確保・コピー・解放を完全に除去する。

## 実装手順

1. **変更**: `src/runtime/integer.ll`, `src/runtime/integer_compact.ll`（および `llvm_strings.rs` の Latin-1 パーサ生成部）。**内容**: 10 進 8 桁 SWAR ファストパスを導入する。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib -E 'test(/strings|parse/)'` および `node tests/integer_format.mjs target/debug/tsuzuri`。
2. **変更**: `src/llvm_strings.rs`, `src/llvm/emitter_expr.rs`, `tests/strings.rs`, `docs/architecture/04-ownership-and-lowering.md`。**内容**: 非エスケープ `String.split` `for` ループのゼロコピー走査化および一時連結の直接比較下降を実装し、Counting アロケータによる確保 0 回テスト・境界テストを追加する。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib` および `node tests/compact_strings.mjs target/debug/tsuzuri --quick`。

## テスト計画

- `tests/strings.rs`: ① `String.split` ループで空文字列・連続区切り・先頭／末尾区切り・UTF-16 絵文字文字列・空区切り `""` の全境界検証と Counting アロケータ確保削減検証、② 1〜20 桁・アンダースコア入り・最大値境界（`18446744073709551615`, `18446744073709551616` 失敗）の SWAR パース検証、③ `(a + b) == (c + d)` / `<` の Latin-1・UTF-16 混在比較と確保 0 回検証。

## ドキュメント

- `docs/architecture/04-ownership-and-lowering.md` を更新する。

## 受け入れ条件

- [x] `apps/format_join` の `String.split` ループで要素文字列のヒープ確保が除去され、実行時間・ピーク RSS ともに大幅改善すること。
- [x] `@tz.integer.parse.latin1` の SWAR 高速パスにより 64-bit 整数パースが高速化され、全境界テストを通過すること。
- [x] `cpp/utf16_compare` パターンの一時文字列連結比較でヒープ確保が除去され、実行時間が改善すること。

## 結果と実測

- **ゼロコピー `String.split` ループ走査下降**: `src/llvm.rs`・`src/llvm/emitter_expr.rs`（`try_defer_split_loop` / `try_emit_split_for_each` / `emit_split_scan_loop`）を実装し、`for field in String.split sep text` および単一消費の不変 `let fields = String.split sep text` 束縛（途中の純粋束縛・ネストブロックを跨ぐ形を含む）について、ループ変数が非エスケープ読み取り（参照借用・長さ取得・文字列比較）のみで入力文字列が不変の場合に、長さ 1 の Latin-1 区切り文字かつ空または Latin-1 入力のホットパスを `<16 x i8>` SIMD スキャンによる非所有 `%tz.string` スライス記述子走査へ下降させた（空区切り・複数コード単位区切り・UTF-16 文字列は `@tz.fn.String.split` へフォールバックし、WASM 制限ヒープでは `@tz.wasm.heap_fits` 検査を保持）。
- **8 桁 SWAR 基数 10 整数パーサ**: `src/runtime/integer_compact.ll` の `@tz.integer.parse.latin1` において、基数 10 かつ先頭 19 桁以内の残り 8 バイト以上の区間を非整列 8 バイトロードと SWAR 乗算（`2561`, `6553601`, `42949672960001`）で一括数値化するファストパスを導入し、アンダースコア・非数字・最終桁境界は既存のスカラーオーバーフロー検査ループへそのまま合流させた。
- **2 セグメント仮想文字列連結の直接比較下降**: `src/llvm_strings.rs`（`@tz.string.subview` / `@tz.string.equal_concat2` / `@tz.string.compare_concat2`）および `src/llvm/emitter_expr.rs`（`plan_virtual_concats` / `try_emit_concat_comparison`）を実装し、比較演算（`==`, `!=`, `<`, `<=`, `>`, `>=`）および長さ参照のみで消費される不変 `let` 連結束縛（生存保証された不変ローカルに対する `strdup (ref x)` のクローン省略を含む）およびインライン `a + b` 比較を、ヒープアロケーション・メモリコピーなしの 2 セグメント比較（長さ不一致および共有バッファポインタの $O(1)$ 短絡判定付き）へ下降させた。
- **実測値（Apple Silicon macOS `-O3`）**:
  - `apps/format_join`（100,000 要素, `seed = 42`）: リファレンスチェックサム完全一致（`18058652880764232075`）、実行時間中央値 `7.35 ms` → **`4.714 ms`**（min `4.577 ms`、C++20 `6.24 ms` を大幅に凌駕）、アロケーション回数 `alloc_calls = 99,998` / `alloc_bytes = 5,579,515 B`（`String.split` 起因の 100,001 回のヒープアロケーションを 100% 除去）。
  - `cpp/utf16_compare`（`count = 20,000`, `seed = 3`）: 実行時間中央値 `9.31 us` → **`4.356 us`**（min `4.279 us`、約 53% 短縮し V8 `ConsString` の `8.64 us` を約 2 倍上回る高速化。`make_text` 後の比較区間アロケーション 0 回）。
- **検証**: `sh scripts/check-runtime-includes.sh`、`tests/strings.rs`（`pr44_zero_copy_split_loop_swar_parse_and_concat2_compare`、Native / Wasm32 × `-O0` / `-O3`、Counting アロケータ検証および WASM `F11` 上限トラップ検証）を含む `suite_stdlib`（`strings` / `compact_strings` 44 件）、`tests/integer_format.mjs`（71,235 パースケース × `O0`/`O3`/`Os`/`Oz` × Native/WASM）、`tests/compact_strings.mjs --quick` が全件通過。

## 落とし穴

- SWAR の 8 バイト整数ロードはビッグエンディアン環境ではバイト順が逆転するが、サポート対象 5 ホスト＋WASM はすべてリトルエンディアンである（念のため `align 1` で未整列ロードとすること）。また `signed` 型の最小値 `i64::MIN`（`-9223372036854775808`）等の最終桁境界を壊さないよう、SWAR は `acc <= 180_000_000_000`（上限まで十分な余裕がある範囲）のときのみ回し、最後の数桁は既存スカラーオーバーフロー検査ループに任せるのが最も安全でバグが起きない！
- `String.split` ゼロコピー走査で `text` がインライン SSO（`<= 15B`）の場合、`text` が一時式だとポインタ先が消えるため、`text` を必ず関数ローカルの `alloca %tz.string` スロットに保持してそのデータポインタ（SSO 時はスロット内バイト列、非 SSO 時はバッファポインタ）を参照すること。

## 対象外

- 表面言語への新しいスライス型キーワード追加（既存コード無変更で自動的に効くコンパイラ最適化として実装する）。
