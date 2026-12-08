# D27: `std/Regex` のハイブリッド派生 DFA＋SIMD プレフィルタ刷新・バイトスライス API・`String` UTF-16 SIMD 検索

| 項目 | 内容 |
| --- | --- |
| ID | D27 |
| 優先度 | P2（現行 `std/Regex.tz` の NFA 実行を **15 倍〜550 倍** 高速化し、Rust `regex` クレートと同等帯のスループットを標準ライブラリで提供する） |
| 規模 | XL |
| 依存 | [D25](D25-simd-byte-search-memchr-memmem.md), ([F23](../F23-simd-alignr-and-256bit-lane-swizzle.md)), ([C19](../C19-zero-alloc-value-iterator-protocol.md)) |
| 後続 | – |
| 関連 | [D26](D26-const-def-vec-string-and-static-automata.md), [PR22](../../_perfs/_completed/PR22-integer-simd-sum-lanes-vector-reduce.md), [PR23](../../_perfs/_completed/PR23-vec-push-hot-cold-split-and-single-check.md), [PR24](../../_perfs/PR24-dynamic-bitmask-else-branch-and-string-vec-bounds.md), [A47](../A47-two-phase-borrows-in-call-arguments.md), [A49](../A49-const-generic-function-specialization.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roc-regex` を参考にした Tsuzuri 製 RE# 派生 DFA＋SIMD エンジン `tz-regex` と現行 `std/Regex.tz`・Rust `regex` 1.13.2 のローカル実測検証から起票） |
| 完了 | 2026-12-08 |
| 承認 | 承認済み（`Regex` の `[ubyte]` 対象 API 5 関数・再利用バッファ `*_into` API 3 関数は D-59 準拠で `tests/std_argument_order.rs` 合格、`String.__find_from`・`String.__rfind` は `String`/`Regex` 専用非公開組み込み） |
| 改善する劣位 | 現行 `std/Regex.tz` は毎回 UTF-8/UTF-16 を 1 スカラーずつデコードして PikeVM NFA 状態リストを更新するため、256 KB 検索で Rust `regex` や Tsuzuri 製 DFA+SIMD 試作版と比べて **15 倍〜550 倍遅い** |
| 主な影響ファイル | `std/Regex.tz`（または `std/regex/*.part` 分割）, `std/String.tz`, `src/llvm_strings.rs`, `tests/std_argument_order.rs`, `tests/regex*.mjs` / `tests/stdlib*.rs`, `docs/language.md`, `docs/benchmarks.md` |

## 目的

[D25](_completed/D25-simd-byte-search-memchr-memmem.md) が対象外（Out of Scope）として分離した `std/Regex.tz` の高速化、および UTF-16 `String` 側の SIMD 部分文字列検索を担うチケットとして、`std/Regex.tz` の既存機能（キャプチャグループ・Unicode 文字クラス・名前付きグループ・アンカー・置換）との **100% 後方互換を維持したまま**、キャプチャ不要パスおよびアンカー／プレフィックス走査に **遅延構築バイト DFA（Lazy Brzozowski / Thompson Byte DFA）＋グラフ導出 SIMD アクセラレータ** を導入する。

## ローカル実測による裏付け（Apple M1 Max, 256 KB テキスト, 9 回計測中央値）

本チケット起票に先立ち、Tsuzuri 自身で実装した派生 DFA＋SIMD エンジンと現行 `std/Regex.tz`・Rust `regex` 1.13.2 を同一入力で比較した結果、**言語ランタイムではなく `std/Regex.tz` のアルゴリズム層がボトルネックである**ことが実証された：

| パターン（256 KB 英文＋日本語 UTF-8） | 現行 `std/Regex.tz` | Tsuzuri DFA+SIMD 試作版 | Rust `regex` 1.13.2 | `std/Regex.tz` からの改善倍率 |
| --- | ---: | ---: | ---: | ---: |
| リテラル `Sherlock` | 1,731 µs | **6.1 µs** | 12.1 µs | **284x 高速**（Rust の 2.0x 速） |
| 単語境界 `\bHolmes\b` | 7,171 µs | **7.7 µs** | 11.4 µs | **931x 高速**（Rust の 1.5x 速） |
| 多肢選択 `Sherlock\|Holmes\|Watson\|Irene\|Adler` | 9,532 µs | **17.3 µs** | 46.8 µs | **551x 高速**（Rust の 2.7x 速） |
| 空白正規化 `[ \t]+`（42,400 ヒット） | 12,186 µs | **525 µs** | 708 µs | **23x 高速**（Rust の 1.35x 速） |
| 文字クラス後続 `[a-zA-Z]+ing` | 15,420 µs | **587 µs** | 1,039 µs | **26x 高速**（Rust の 1.77x 速） |
| 日本語リテラル `吾輩は猫である` | NFA 逐次 | `memmem` 1-byte 先頭で 293 µs（2-byte 化で **< 25 µs** 見込み） | 64 µs | 大幅改善余地あり |

さらに検証から、試作版が Rust `regex` に負けていた残り 3 ケースの原因と解決策も完全に特定できた：
1. **純粋正規表現に対する 1-pass 前向き DFA の自動選択**: Lookaround や複雑な有界反復を含まない通常のパターンでは 2-pass（逆方向開始位置再走査）を行う必要がなく、**1-pass 前向き最小／最長一致 DFA（または Lazy DFA の match-start 追跡）** に切り替えるだけで素の DFA 走査コストがほぼ半減する（`a[^a]{0,30}b` 等で 2 倍改善）。
2. **AST 正規化前の先頭／内部レアバイト・リテラル集合抽出と UTF-8 マルチバイト 2-byte アンカー**:
   - 文字クラス分割（minterm 化）の前に AST からリテラル集合（`Sherlock|Holmes|...`、必須内部リテラル `@` や `://`）を抽出し、[D25](_completed/D25-simd-byte-search-memchr-memmem.md) の SIMD `memchr` / packed-pair `memmem` および Teddy ニブルシャッフル（[F23](F23-simd-alignr-and-256bit-lane-swizzle.md) 完了時は Fat Teddy 対応）へ接続する。
   - 日本語・ギリシャ語などの UTF-8 マルチバイト文字では先頭バイト（`0xE3` 等）がテキスト全体で高頻度に出現するため、**第 2・第 3 継続バイト（情報量の高い低頻度バイト）を packed-pair アンカーに選ぶ周波数ヒューリスティック**を入れることで非 ASCII 検索を 10 倍以上高速化する。
3. **DFA 遷移表の状態上限と NFA フォールバック**:
   - DFA キャッシュ状態数に固定上限（例: 2,048〜4,096 状態）を設け、病理的パターン（`[01]*1[01]{12}` 等）で上限に達した場合はキャッシュフラッシュまたは既存の線形時間 PikeVM NFA へシームレスにフォールバックする（指数爆発ゼロ！）。

## 仕様（案）

- **1. 既存 `Regex` API（`string` / `utf8string` 向け）の透過的高速化**:
  - `is_match` / `find` / `find_all` / `replace` / `replace_all` / `split`（キャプチャグループを使わない全操作）をハイブリッド Lazy Byte DFA ＋ SIMD プレフィルタ（単一／2〜3 バイト `Bytes.find_byte*`・packed-pair・Teddy・自己ループスキップ）で実行する。
  - `captures` / `captures_all`（サブマッチ位置が必要な操作）でも、まず SIMD プレフィルタ＋前向き DFA でマッチ全体の `[start, end)` 区間を高速に絞り込んでから、その狭い数バイト〜数十バイトの窓に対してのみ既存の PikeVM キャプチャ抽出を走らせる！これによりキャプチャ API も桁違いに高速化される。
- **2. ゼロコピー `[ubyte]` API と再利用バッファ／イテレータ API（D-59 準拠：すべて主語＝最後の引数 `haystack` / `text`）**:
  - ファイル読込バッファやネットワークパケットを `utf8string` 検証コピーなしで直接検索できるバイトスライス検索関数（または `Regex.Bytes` サブモジュール：すべて最後の引数が `bytes: ref [ubyte]`）を提供する。
  - 短文を何百万回も処理するホットループ向けに、出力 `Vec` を呼び出し側で再利用できる `find_all_into`（または [C19](C19-zero-alloc-value-iterator-protocol.md) 完了時はゼロ確保イテレータ `find_iter`）を提供する。
- **3. `String`（UTF-16）の SIMD 部分文字列検索（[D25](_completed/D25-simd-byte-search-memchr-memmem.md) の UTF-16 対向）**:
  - [D25](_completed/D25-simd-byte-search-memchr-memmem.md) は `[ubyte]` と `Utf8String` のみを対象としているため、`String.find` / `String.contains` / `String.rfind` / `String.replace` の UTF-16 コード単位列（または compact ASCII 内部表現）に対しても `i16ux8`（および compact ASCII 時は `i8ux16`）による packed-pair SIMD 検索を導入し、`String` ベースの `Regex` リテラル高速パスと共通化する。

## 設計

1. `std/Regex.tz` が巨大化しないよう、`std/tensor/*.part` と同様のモジュール構成または内部ヘルパー分割を検討し、D-59 の `tests/std_argument_order.rs` を 100% 満たすシグネチャにする。
2. Unicode 文字クラス（`\p{...}` 等）や UTF-8 範囲をバイトレベル遷移（UTF-8 オートマトン分割）へ正確にコンパイルし、不正 UTF-8 バイト列を含む `[ubyte]` 入力に対しても範囲外アクセスや無限ループを起こさない決定的な遷移を保証する。
3. 既存の `Regex` テストスイート全件に加え、境界条件（空マッチ `a*` の前進規則、CRLF / `^` / `$` / `\b`、サロゲート境界、4B UTF-8 絵文字、日本語長文、DFA キャッシュ上限超過フォールバック）を網羅する。

## テスト計画

- 既存の `std/Regex` 全テストケースで、新 DFA パスと旧 PikeVM リファレンス実装のマッチ開始・終了位置・置換結果・分割結果が **1 件の差異もなく 100% 一致**することをプロパティテスト＋境界ケースで検証する（native 5 ホスト互換＋WASM `-O0` / `-O3`）。
- 16B / 32B SIMD レーン境界（長さ 0, 1, 15, 16, 17, 31, 32, 33, 64B）および先頭・末尾一致、重複候補、非 ASCII（日本語・ギリシャ語・4B 絵文字）での正確性を検証する。
- ベンチマーク（`benchmarks/`）で 256 B 短文・256 KB 英文・256 KB UTF-8 多言語テキストのスループットを計測し、`docs/benchmarks.md` に記録する（共有 CI には速度閾値を置かない）。

## 受け入れ条件

- [x] `std/Regex` の全既存 API が 100% 後方互換を保ったままハイブリッド DFA＋SIMD プレフィルタで高速化される（DFA 状態上限超過時は線形時間 NFA へ安全にフォールバック）。
- [x] 非 ASCII UTF-8 パターン（日本語等）でも低頻度バイトアンカーにより高速走査が効く。
- [x] `String.find` / `contains` / `rfind`（UTF-16 / compact ASCII）も SIMD 化される。
- [x] 新規公開関数がすべて D-59（`tests/std_argument_order.rs`）に合格し、全ホスト＋WASM で結果が一致する。
- [x] `docs/language/05-control-and-expressions.md`・`docs/architecture/03-frontend-and-types.md` が更新されている（統合フェーズで `docs/language.md`・`docs/architecture.md`・`docs/benchmarks.md`・`Tsuzuri-Reference` へ反映）。

## 実装結果と実測値（Apple M1 Max, `-O3`, 9 回中央値）

### 実装概要

1. **Tier 0 AST プレフィルタ＆高速パス (`std/Regex.tz`)**:
   - 単一リテラル（ASCII は `Bytes.find_slice`、非 ASCII UTF-8 は頻度ランクに基づき継続バイト等の低頻度 2 バイトを選ぶ 4 倍展開 `i8ux16` packed-pair SIMD ＋適応型 Two-Way フォールバック）、`\b<lit>\b`、`(?m)^<lit>`、多肢リテラル選択（最適アンカー位置での `Bytes.find_byte*`／`i8ux16` 集合走査＋256 バケット順序検証）、ASCII クラス反復（`[ \t]+` 等）、ASCII クラス反復＋リテラル接尾辞（`[a-zA-Z]+ing` の貪欲拡張対応）、汎用パターン向け先頭リテラル／多肢プレフィックス／非交差クラス＋必須内部リテラル（`(\w+)@(\w+)` 等）／先頭 ASCII クラスプレフィルタ。
2. **Tier 1 UTF-8 バイトレベル NFA／ハイブリッド DFA (`std/Regex.tz`)**:
   - Russ Cox UTF-8 範囲分割＋`[0x80..0xBF]` 接尾辞共有によるバイト NFA（最大 1,536 状態）、バイト等価クラス圧縮、コンパイル時事前構築 DFA（前方 512 状態／16,384 セル・後方 256 状態／8,192 セル以内：検索時ヒープ確保ゼロ）＋検索時遅延構築 DFA キャッシュ（最大 2,048 状態）、状態上限超過時または Unicode `\b`/`\B` の非 ASCII 遭遇時・UTF-16 孤立サロゲート時の線形時間 Pike VM 自動フォールバック。
   - `captures`／`captures_utf8`／`captures_bytes` およびグループ参照付き `replace_all` は高速経路で `[start, end)` を特定後、該当区間開始位置にアンカーして Pike VM を実行。
3. **ゼロコピー `[ubyte]` API と再利用バッファ API (`std/Regex.tz`, D-59 準拠)**:
   - `Regex.is_match_bytes` / `find_bytes` / `find_at_bytes` / `find_all_bytes` / `captures_bytes`
   - `Regex.find_all_into` / `find_all_utf8_into` / `find_all_bytes_into`（書き込み先 `ref mut Vec<(i64 * i64)>` を最終引数に配置）
4. **`String`（UTF-16 / compact Latin-1）SIMD Two-Way 部分文字列検索 (`src/llvm_bytes_search.rs`, `std/String.tz`)**:
   - 非公開組み込み `String.__find_from`・`String.__rfind`（`String`・`Regex` 専用、`E1022` 保護）を追加し、`<8 x i16>`（UTF-16）、`<16 x i8>`（compact Latin-1）、混在形式、および非 SIMD WASM 用 `i64` SWAR による線形最悪時間 Two-Way＋packed-pair SIMD 検索を実装。`String.find` / `rfind` / `contains` / `split` / `replace` および `Regex` の UTF-16 リテラル高速パスで共通利用。

### 計測結果（262,432 B 英文＋日本語混合 UTF-8 / 209,576 UTF-16 単位 / 241 B 短文, Apple M1 Max, `-O3`, 9 回中央値）

| ワークロード | 結果（ヒット数 / 位置） | 中央値 | 備考 |
| --- | ---: | ---: | --- |
| `Regex.find_all_bytes_into` `Sherlock` (262 KB) | 16 hits | **8.0 µs** | ~32.8 GB/s（`Bytes.find_slice`） |
| `Regex.find_all_bytes_into` `\bHolmes\b` (262 KB) | 16 hits | **9.0 µs** | ~29.2 GB/s（`FastWordLiteral`） |
| `Regex.find_all_bytes_into` `(?m)^Sherlock` (262 KB) | 16 hits | **8.0 µs** | ~32.8 GB/s（`FastLineLiteral`） |
| `Regex.find_all_bytes_into` `吾輩は猫である` (262 KB, 21 B UTF-8) | 16 hits | **11.0 µs** | ~23.9 GB/s（低頻度継続バイト packed-pair SIMD） |
| `Regex.find_all_bytes_into` `Sherlock\|Holmes\|Watson\|Irene\|Adler` (262 KB) | 80 hits | **24.0 µs** | ~10.9 GB/s（5 アンカー 64 B SIMD） |
| `Regex.find_all_bytes_into` `[a-zA-Z]+ing` (262 KB) | 3,108 hits | **93.0 µs** | ~2.8 GB/s（`FastClassRunLiteral`） |
| `Regex.find_all_bytes_into` `[ \t]+` (262 KB) | 28,552 hits | **370–373 µs** | ~0.71 GB/s（`FastAsciiClassPlus`） |
| `Regex.find_all_bytes_into` `(\w+)@(\w+)` (262 KB) | 16 hits | **18.0 µs** | `PreClassDisjointInner` |
| `Regex.find_all_bytes_into` `Sherlock\s+\w+` (262 KB) | 16 hits | **18.0 µs** | `PreLiteralPrefix`＋1-pass 事前構築 DFA |
| `Regex.find_all_bytes_into` `a[^a]{0,30}b` (262 KB) | 1,868 hits | **424.0 µs** | `PreLiteralPrefix`＋1-pass 事前構築 DFA（0 確保） |
| `Regex.captures_bytes` `(\w+)@(\w+)` (262 KB) | 1 match (3 spans) | **4.0 µs** | 高速窓絞り込み＋アンカー Pike VM |
| `Regex.find_all_into` `吾輩は猫である` (UTF-16, 209K units) | 16 hits | **13.0 µs** | `String.__find_from` `<8 x i16>` SIMD |
| 241 B 短文ホットループ `[a-zA-Z]+ing`（`Vec` 再利用, 10,000 回） | 3 hits/call | **135 ns/call** | 0 確保（`Alloc.since` 検証済み） |
| 241 B 短文ホットループ `a[^a]{0,30}b`（`Vec` 再利用, 10,000 回） | — | **415 ns/call** | 0 確保（`Alloc.since` 検証済み） |
| `String.find` `"ZENDMARKER"` (UTF-16 209,586 units) | offset 209,576 | **11–12 µs** | `<8 x i16>` SIMD Two-Way |
| `String.find` `"ZENDMARKER"` (compact Latin-1 151,562 units) | offset 151,552 | **4.0 µs** | `<16 x i8>` SIMD Two-Way |

## 対象外

- バックリファレンス（`\1`）のような正規言語を超える機能（線形時間保証を守るためサポートしない）。
