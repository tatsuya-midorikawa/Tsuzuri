# PR29: UTF-8 検証・変換ランタイムの 32-bit Shift-DFA スカラー高速化と SIMD 窓境界跨ぎ継続

| 項目 | 内容 |
| --- | --- |
| ID | PR29 |
| 分類 | 実行速度（既定 `wasm32`・短入力スカラー検証の分岐レス ILP 化、および混在 UTF-8 での SIMD 永久離脱の解消） |
| 優先度 | P1（混在多言語テキストで 1 ブロック目から SIMD が脱落していた構造的ボトルネックと、既定 WASM・短入力のスカラー検証コストを同時に解消する） |
| 規模 | M |
| 依存 | [PR05](PR05-utf-simd.md), ([D19](../../_features/_completed/D19-utf8string-zero-copy-bytes-and-validation.md)) |
| 後続 | ([PR30](PR30-validated-utf8string-fast-decode-and-single-pass-io.md)), ([D32](../../_features/_completed/D32-utf8-error-offset-lossy-and-streaming-decoder.md)) |
| 関連 | [PM03](PM03-compact-strings.md), [F08](../../_features/_completed/F08-wide-simd-multiversioning.md) |
| 状態 | done |
| 起票 | 2026-12-07（[A Better UTF-8 Automaton](https://orlp.net/blog/utf8-dfa/) の検討と `src/runtime/cpu.c`・`src/runtime/generate_utf.py`・`src/runtime/string_scalar.ll` の精査から起票） |
| 承認 | 不要（公開 API・整形式 UTF-8 の受理集合・トラップ条件・確保回数を一切変えないランタイム内部実装の改善） |
| 改善する劣位 | ① 既定 `wasm32`（`simd128` なし）の `@tz.string.validate_utf8` および `< 32` B 短入力／端数経路が 1 文字ずつの分岐多発 `@tz.string.try_decode_utf8` を呼んでいる点、② ネイティブ／SIMD 経路（`TZ_CPU_UTF8`・`@tz.utf8.block`）が 16/32B 窓末尾にマルチバイト文字が掛かった瞬間に `break` して残り全量をスカラー処理へ永久離脱する点 |
| 主な影響ファイル | `src/runtime/string_scalar.ll`, `src/runtime/generate_utf.py`, `src/runtime/string_v128.ll`, `src/runtime/string_cpu.ll`, `src/runtime/cpu.c`, `tests/strings.mjs`, `tests/utf_simd.mjs`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/run-utf.mjs`（90 行、特に `mixed`・`latin`・size 8/64/65,536）、`benchmarks/run-cpp.mjs`（`cpp/utf8_roundtrip`）、既定 `wasm32`／`wasm32+simd128`／native の検証スループットと成果物サイズ（M4） |

## 目的

[PR05](PR05-utf-simd.md) で導入された UTF-8 検証・変換ランタイムの厳格な意味論（過長符号・サロゲート `U+D800..U+DFFF`・`U+10FFFF` 超過・末尾切断の拒否、ガードページ境界安全性、決定的な IR）を 100% 保ったまま、以下の 2 点を改善する：

1. **スカラー検証経路への 32-bit Shift-DFA（＋ASCII 8B SWAR）の導入**: 既定の `wasm32`（D-18 により `v128` 不使用）、ネイティブの `< 32` B 短入力経路、および SIMD 端数検証から不要な `i32` コードポイント復元と文字単位条件分岐を除き、1 KiB 定数表と 1 シフト遷移・`SYNC` 状態 2 ストリーム並列による分岐レス検証へ置き換える。
2. **SIMD 検証・変換における窓境界跨ぎでの永久スカラー脱落の解消**: 16/32B 窓の末尾 1〜3 バイトにマルチバイト文字の先頭バイトが掛かった場合にループ全体から `break` していた挙動を改め、混在 UTF-8 テキスト（日本語＋ASCII・絵文字混在など）の全文にわたって SIMD スループットを維持する。

※ `Utf8String.as_bytes`・`is_valid`・`from_slice` の新設、`Utf8String.from_bytes` の `@tz.string.validate_utf8` 共通化、および `std/Utf8String.tz` 内の二重検証除去は既存の [D19](../../_features/_completed/D19-utf8string-zero-copy-bytes-and-validation.md) が担うため、本チケットには含めない（D19 が共通化した `@tz.string.validate_utf8` 自体も本チケットでそのまま高速化される）。

## 現状

現行ランタイムを精査した結果、以下の 2 つの明確なボトルネックが確認された：

1. **スカラー検証が不要なデコードと多段分岐を行っている**:
   - `src/runtime/string_scalar.ll`（既定 `wasm32` で使用）の `@tz.string.validate_utf8`、および `src/runtime/string_cpu.ll` が `length < 32` で呼ぶ portable 経路の端数処理は、1 スカラーごとに `@tz.string.try_decode_utf8`（`src/runtime/string.ll` 157 行）を呼び出している。
   - `try_decode_utf8` は `ascii` 分岐 → `classify`（2/3/4B 判定）→ `checklength` → 1B ごとの `continuation` ループ → `validate`（最短符号・上限・非サロゲート）と多数の条件分岐を踏んだ上で `i32` スカラー値を組み立てるが、`validate_utf8` はその `i32` 値を捨てて符号ビットだけを見ている。
2. **SIMD 経路が窓境界跨ぎで 1 回目に永久離脱（one-way fallback）している**:
   - `src/runtime/cpu.c`（424 行 `TZ_CPU_UTF8`）および `src/runtime/generate_utf.py`（160 行 `utf8_mixed` → `src/runtime/string_v128.ll` の `@tz.utf8.block`）は、窓末尾の完結性を `complete = v[BYTES-1] < 194 && v[BYTES-2] < 224 && v[BYTES-3] < 240` で判定し、偽になると即座に `break` して残り全量をスカラーの `tz_utf8_scalar` / `@tz.string.try_decode_utf8` で処理し続ける。
   - 実際に `benchmarks/utf/Kernels.tz`（および `benchmarks/cpp/Kernels.tz` の奇数 seed）の混在入力 `"A\0\u03A9\uD83D\uDE00\u4E2Dz\n"` は UTF-8 で **13 バイト周期**であり、16B 窓（ARM64 NEON / SSE4.2 / WASM SIMD128）の `v[15]` が 2 周目の `'Ω'` 第 1 バイト `0xCE (>= 194)` に当たるため、**`i = 0`（最初の 16 バイト目）で `complete` が偽となって即座に SIMD を離脱し、約 100 KB 全量をスカラーで処理していた**。
   - 日本語文章に改行・句読点・ASCII 英数字が混ざる一般的な UTF-8 テキストでも、16B 境界を 3B 文字が跨ぐ確率は 1 ブロックあたり 40〜67% あり、平均 1〜2 ブロックで SIMD から脱落する。`docs/benchmarks.md` で `cpp/utf8_roundtrip` が対 C++ 比 `0.544` に留まっている主要因の一つである。

## 仕様（案）

### 1. スカラー／短入力／既定 `wasm32` 向け 32-bit Shift-DFA バリデータ

Orson Peters の 32-bit Shift-DFA（`uint32_t DFA[256]`、1,024 bytes）を採用する：

- **状態表現と 1 シフト遷移**:
  - 12 個の有効状態（`ACC = 2`, `SYNC = 16`, `1/2`, `1/3`, `2/3`, `1/4`, `2/4`, `3/4`, `E0`, `ED`, `F0`, `F4`）と 20 個の閉じたエラー状態（計 32 状態）を `internal unnamed_addr constant [256 x i32]` に保持する。
  - 1 バイト遷移は `%masked = and i32 %s, 31` → `%next = lshr i32 %word, %masked` とする。
    - **LLVM IR 上の必須規則**: ハードウェア命令（x86 `shrx` / ARM64 `lsrv` / WASM `i32.shr_u`）はシフト量を mod 32 でマスクするが、LLVM IR の `lshr i32` はシフト量 `>= 32` が `poison` となるため、IR 上では必ず `and i32 %s, 31` を出力する（バックエンドの命令選択で全 5 ホスト＋WASM とも 0 命令に畳み込まれることを逆アセンブルで確認する）。
- **長さ別の走査構成**:
  - **短入力（`< 32` B）および末尾端数**: エラー状態が有効状態（特に `DFA_ACCEPT = 2`）へ絶対に戻らない閉集合性質を利用し、**ループ内のエラー分岐を完全に省いて** `s = step(s, buf[i])` のみを最後まで回し、ループ出口で 1 回だけ `(s & 31) == DFA_ACCEPT` を判定する（途中の不正バイトと末尾の途中切断を 1 比較で同時検出）。
  - **中〜長入力（`>= 32` B、既定 `wasm32` 等）**:
    1. `s == DFA_ACCEPT` の間は非整列 `i64` ロードで `(word & 0x8080808080808080) == 0`（8B × 2〜4 塊の ASCII SWAR 高速パス）を優先スキップする。
    2. 非 ASCII 遭遇時は 32B 単位で `s1 = s`（オフセット `0..18` の 18B）と `s2 = DFA_SYNC`（オフセット `14..32` の 18B、重複 4B）の 2 ストリームを並列遷移させ、32B ごとに 1 回だけ `is_error(s1) | is_error(s2)` を判定して `s = s2` へ引き継ぐ（後半 18B がすべて継続バイトで `s2 == DFA_SYNC` に留まる異常入力は、重複 4B で `s1` が必ずエラー状態に落ちるため健全）。

### 2. SIMD 検証・計数・変換の窓境界跨ぎ継続

- **検証および UTF-16 長計数（`output == NULL`）**:
  - `src/runtime/cpu.c` の `TZ_CPU_UTF8` および `src/runtime/generate_utf.py` の `utf8_mixed`（`@tz.utf8.block`）において、窓内に不正バイトはないが末尾 1〜3B が未完結先頭バイト（`v[BYTES-1] >= 194`、`v[BYTES-2] >= 224`、`v[BYTES-3] >= 240`）である場合、`break` してスカラーへ永久脱落させない。
  - 具体的には以下のいずれか（または `M2` 実測でより速く短入力退行のない方）を採る：
    - **方式 A（部分消費境界調整）**: 末尾の不完全先頭バイト開始位置（`BYTES - 1`、`BYTES - 2`、`BYTES - 3` のいずれか）を `consumed` として返し、次の SIMD イテレーションをその文字先頭からそのまま継続する（既存の窓内検査ロジックとレジスタ状態をほぼ変えずに最小差分で継続可能）。
    - **方式 B（Keiser–Lemire 方式の前窓末尾持ち越し）**: 前チャンク末尾 3B ベクトルと未完了マスクを次チャンクへ持ち越し、毎回固定 `BYTES`（16/32/64B）ずつ進み、最終端数のみ `incomplete` 残存を検査する。
- **UTF-8 → UTF-16 書き込み段（`output != NULL`）**:
  - 混在ブロックで `test1`（ASCII）・`test2`（純 2B）・`test3`（純 3B）が外れた際、残り全量を最後までスカラー化するのではなく、1〜数スカラー進めた文字境界から再度 SIMD ブロック（ASCII ランや CJK ラン）へ復帰する構成、または混在 BMP ブロックのベクトル変換を実装し、`M2` 全 90 行で短入力退行がないことを条件に採用する。

## 設計

1. `src/runtime/generate_utf.py` を更新し、`src/runtime/string_scalar.ll` と `src/runtime/string_v128.ll` を決定的に再生成できるように保つ（手書きと生成物の乖離を作らない）。
2. Shift-DFA の `[256 x i32]` 定数表は `internal unnamed_addr constant` として配置し、`validate_utf8`（および後続 [D32](../../_features/_completed/D32-utf8-error-offset-lossy-and-streaming-decoder.md)）が参照しないバイナリでは LLVM GlobalDCE により完全に消去されるようにする。
3. `src/runtime/cpu.c` の `TZ_CPU_UTF8`（`baseline` 16B / `sse42` 16B / `avx2` 32B / `avx512` 64B）に窓跨ぎ継続と Shift-DFA テール検証を反映する。

## テスト計画

- **網羅的正当性検証**:
  - `tests/strings.mjs` および `node tests/utf_simd.mjs --asan --exhaustive`（Unicode 表 3-7 の全境界ケース：過長 2/3/4B、`0xE0 0x80..0x9F`、`0xED 0xA0..0xBF` サロゲート、`0xF0 0x80..0x8F`、`0xF4 0x90..0xBF`、`0xC0..0xC1`、`0xF5..0xFF`、単独継続バイト、4 連続〜32 連続継続バイト、1〜3B 末尾切断、オフセット 0〜31 × 長さ 0〜257）が native（`baseline` / `sse4.2` / `avx2`）・`wasm32`（既定スカラーおよび `simd128`）の `-O0` / `-O3` および `TSUZURI_STRINGS=compact` で 100% 一致すること。
  - **ガードページ検査**: ページ境界直前に配置した長さ 0〜64 B のバッファに対し、範囲外読み出しが 1 バイトも発生しないこと。
  - **機械語確認**: AArch64 / x86-64 / `wasm32` の `-O3` 逆アセンブルで `and i32 %s, 31` がシフト命令に畳み込まれ、既定 `wasm32` 出力に `v128` 命令が 1 つも含まれないこと。
- **ベンチマーク計測（[PR05](PR05-utf-simd.md) 基準）**:
  - `benchmarks/run-utf.mjs`（90 行 × 9 サンプル前後比較）で `mixed`・`latin` の大サイズ改善と size 8 短入力の無退行を確認し、`benchmarks/run-cpp.mjs`（`cpp/utf8_roundtrip`）および既定 `wasm32` の検証時間、ならびに M4 成果物サイズ変化（+1 KiB テーブルの影響）を `docs/benchmarks.md` に記録する。

## 受け入れ条件

- [x] 既定 `wasm32`（`simd128` なし）および短入力／端数の `@tz.string.validate_utf8` が 32-bit Shift-DFA（＋ASCII SWAR）で動作し、`v128` 命令を含まない。
- [x] `TZ_CPU_UTF8` と `@tz.utf8.block` が窓末尾のマルチバイト跨ぎで永久スカラー離脱せず、`utf/*/mixed` 等の混在 UTF-8 で SIMD 経路が維持される。
- [x] 全エッジケース・ガードページ検査・`Alloc.count` 確保数一致・IR 決定性・`sh scripts/check-runtime-includes.sh` が全対応ターゲットで通過している。
- [x] 9 サンプル以上の前後計測と成果物サイズ差が `docs/benchmarks.md` に記録されている（Phase 2 統合時に本チケットの「検証・計測結果」から `docs/benchmarks.md` へ転記）。

## 対象外

- エラー位置（`valid_up_to`）や `U+FFFD` 置換（Lossy 変換）の公開標準ライブラリ API 追加（[D32](../../_features/_completed/D32-utf8-error-offset-lossy-and-streaming-decoder.md) で扱う）。
- 既に整形式不変条件を持つ `utf8string` から `string` への無検証変換最適化と I/O 層の二重検証除去（[PR30](PR30-validated-utf8string-fast-decode-and-single-pass-io.md) で扱う）。

## 決定事項（実装時、委任で決定）

1. **SIMD 窓境界継続の方式選定（方式 B: Keiser–Lemire 前窓末尾持ち越し）**:
   - `src/runtime/cpu.c`（`TZ_CPU_UTF8_SCAN`、`baseline` 16B / `sse42` 16B / `avx2` 32B / `avx512` 64B）および `src/runtime/string_v128.ll`（`generate_utf.py` が生成する `@tz.string.validate_utf8` と `@tz.string.utf8_to_utf16_length`）の双方で、方式 A（毎ブロック `trim` 計算と重複再ロード）と方式 B（前窓ベクトル持ち越し・固定幅進行・ループ外 1 回だけ末尾 `trim` 補正）を比較実装して逆アセンブルと実測で評価した。
   - 方式 A は WASM SIMD128 で毎ブロック 25 命令の `trim` 計算と x86-64 SSE2 でスタック経由のストアフォワーディング停滞を招いたため、**方式 B** を採用した。
   - さらに `TZ_CPU_UTF8_SCAN` では検証専用（`VALIDATE=1`）と計数専用（`VALIDATE=0`）を別関数へ特殊化し、`v ^ 0x80` による符号付き `int8_t` 比較（SSE2/SSE4.2/AVX2 の単一 `pcmpgtb` 化）と `(svector)v < 0` による単一 `pmovmskb` ASCII 判定を適用した。
2. **32-bit Shift-DFA の並列チャンク構成（`string_scalar.ll`）**:
   - Orson Peters の 32-bit Shift-DFA（`DFA_ACCEPT = 2`、`DFA_SYNC = 16`、`VALID_MASK = 0x4459a285`、全 8,192 遷移を RFC 3629 / Table 3-7 に対して Python で網羅検証）を `@tz.utf8.dfa`（`internal unnamed_addr constant [256 x i32]`、1,024 B）として配置し、全 `lshr i32` 直前に `and i32 %s, 31` を出力した。
   - 固定 18 反復ループは LLVM `-O3` が WASM32 で 18 段完全展開して `s1`・`s2` を直列化・コード肥大（+1 KiB）させたため、`rem >= 64` で 64B チャンク（`off2=30`, 34 歩・4B 重複）、`32 <= rem < 64` で 32B チャンク（`off2=14`, 18 歩・4B 重複）を 2 歩交互展開で走らせる単一ループへ統合し、`.wasm` 増加を抑えつつ真の 2 ストリーム ILP を確保した。
   - ASCII SWAR は 8B 初期プローブで非 ASCII 時の無駄ロードを 1 回に抑えつつ、ASCII 連続時は 32B（`i64` × 4）でスキップし、`< 32` B でも 8B SWAR＋分岐レス Shift-DFA テールへ進む。
3. **UTF-8 → UTF-16 書き込み経路（`output != NULL`）の局所復帰と 4B ベクトル化**:
   - `TZ_CPU_UTF8` の `_write` 関数へ純 4B（絵文字）ベクトル変換を追加し、先頭バイト `source[i]` による幅分類で混在ブロックの不要な純 2B/3B/4B プローブを省き、混在窓は非ループ展開の `tz_utf8_decode_one` で 1 窓（`BYTES` バイト境界）だけ処理した後に SIMD ループへ復帰する構成とした。
   - `string_v128.ll` の `@tz.string.from_utf8`（`generate_utf.py` 生成）も同様に混在 16B 窓を局所デコードした後に SIMD `block_loop` へ復帰する。
4. **`generate_utf.py` による整合保証と `tests/strings.mjs` の Windows 対応**:
   - `generate_utf.py` に `@tz.utf8.dfa` 生成と `string_scalar.ll` 先頭の一致検証を組み込み、`string_v128.ll` への決定的再生成を保証した。
   - `tests/strings.mjs` に 4・8 連続継続バイトおよび 14/30B 重複境界レイアウトを追加し、Windows MSVC ツールチェーン（`-pthread`/`-lm` 除外、`0xC000001D` トラップ、`@tz.trap.fail` 定義）でも直接全量検証できるようにした。

## 検証・計測結果

### テスト・静的検査・機械語確認（Windows x64 / MSVC + LLVM 22.1.8）

- **全 8,192 遷移の数学的検証**: Python により 32 状態 × 256 バイト（12 有効状態＋20 閉エラー状態、非 `SYNC` から `SYNC` への遷移不在）を RFC 3629 / Table 3-7 に対して全数検証済み。
- **逆アセンブル確認（`-O3`）**:
  - AArch64 (`--target=aarch64-unknown-none`): Shift-DFA ループ内は `lsr w9, w7, w9` 等のみで `and #0x1f` が 0 命令に畳み込み済み。
  - x86-64 BMI2 (`-mbmi2`): `shrxl %ecx, tz.utf8.dfa(,%r13,4), %ecx` の 1 命令／バイトへ畳み込み済み（非 BMI2 x86-64 も `shrl %cl, %eax` で `and $31` ゼロ）。
  - 既定 `wasm32` (`-mno-simd128`): `i32.shr_u` のみで `i32.and 31` ゼロ、かつ `v128`／`i8x16` 命令 0 個（`tests/utf_simd.mjs` の `llvm-objdump` 検査通過）。
  - **GlobalDCE 確認**: `validate_utf8` を呼ばないモジュールでは `@tz.utf8.dfa`（1,024 B）が完全に除去され成果物増分 0 B。
- **テスト通過一覧**:
  - `cargo fmt --all -- --check`: PASS
  - `cargo clippy --workspace --lib --bins -- -D warnings`: PASS
  - `sh scripts/check-runtime-includes.sh`: PASS（69 files）
  - `cargo test --locked --lib strings`: PASS（10/10、`llvm::strings::tests` のコンパクト文字列層合成を含む）
  - `node tests/utf_simd.mjs`（フル版、非 `--quick`）: PASS（native baseline/auto O0・O3、wasm scalar O0・O3、wasm simd128 O0・O3 の全 6 構成。0〜36 連続継続バイト・16/32/64B 境界跨ぎ・ガードページ 0〜257B・`generate_utf.py` バイト一致・全 28+6 トラップを含む）
  - `node tests/utf_simd.mjs --quick --exhaustive`: PASS（全 16,777,216 通りの 3 バイト列 × 3 位置を native O3 および wasm simd128 O3 で全数検証）
  - `node tests/strings.mjs target/debug/tsuzuri.exe`: PASS（`utf16` 既定および `TSUZURI_STRINGS=compact` の双方で O0/O3、4,772 ケース・75 トラップ・4,344 Unicode 全スカラーバッチ・WASM/WASM-simd128・コンソール入出力が通過）

### 9 サンプル前後計測（中央値、Windows x64 / LLVM 22.1.8 `-O3`、ペア計測）

#### 1. Native `cpu.c`（16B SSE2 baseline、65 KB、`validate_utf8` / `count_utf16`）

| 入力 | 操作 | 変更前 (`ns/B`) | 変更後 (`ns/B`) | 変更後スループット | 倍率 |
| --- | --- | ---: | ---: | ---: | ---: |
| `ascii` (65,536 B) | `validate_utf8` | 0.1601 | **0.0934** | 10.71 GB/s | **1.71×** |
| `ascii` (65,536 B) | `count_utf16` | 0.1558 | **0.1041** | 9.61 GB/s | **1.50×** |
| `latin` (65,527 B) | `validate_utf8` | 1.6699 | **0.3488** | 2.87 GB/s | **4.79×** |
| `latin` (65,527 B) | `count_utf16` | 2.0955 | **0.3897** | 2.57 GB/s | **5.38×** |
| `cjk` (65,520 B) | `validate_utf8` | 0.5241 | **0.3558** | 2.81 GB/s | **1.47×** |
| `cjk` (65,520 B) | `count_utf16` | 0.5211 | **0.3965** | 2.52 GB/s | **1.31×** |
| `emoji` (65,536 B) | `validate_utf8` | 0.7536 | **0.3161** | 3.16 GB/s | **2.38×** |
| `emoji` (65,536 B) | `count_utf16` | 0.6930 | **0.3637** | 2.75 GB/s | **1.91×** |
| `mixed` (65,533 B) | `validate_utf8` | 1.6360 | **0.3352** | 2.98 GB/s | **4.88×** |
| `mixed` (65,533 B) | `count_utf16` | 1.9663 | **0.3658** | 2.73 GB/s | **5.38×** |

#### 2. Native `String.from_utf8`（`benchmarks/utf/Kernels.tz`、9 サンプル中央値 `ns/unit`、サイズ 8 / 64 / 65,536）

| 入力 | size 8（前 → 後） | size 64（前 → 後） | size 65,536（前 → 後） | 65,536 倍率 |
| --- | ---: | ---: | ---: | ---: |
| `ascii` | 20.33 → 15.91 | 2.46 → 1.11 | 2.58 → 1.17 | **2.20×** |
| `latin` | 140.71 → 67.02 | 16.10 → 5.00 | 11.41 → 3.68 | **3.10×** |
| `cjk` | 150.60 → 70.91 | 17.56 → 6.19 | 15.99 → 5.14 | **3.11×** |
| `emoji` | 181.51 → 61.34 | 17.15 → 4.89 | 16.03 → 4.08 | **3.93×** |
| `mixed` | 157.85 → 66.50 | 16.19 → 4.83 | 12.61 → 3.43 | **3.67×** |

※ size 8 短入力を含め全 15 条件で無退行。

#### 3. WebAssembly `validate_utf8`（Node v26.13.0、9 サンプルペア計測中央値）と M4 成果物サイズ

- **既定 `wasm32`（スカラー、`v128` なし）**: 成果物サイズ `1,372 B → 2,718 B`（**+1,346 B**：1,024 B テーブル＋322 B コード、`validate_utf8` 未使用モジュールは GlobalDCE により **+0 B**）
  - `ascii` 24B / 64B / 65,536B: **16.44× / 32.49× / 53.39×**（単体無負荷時 `0.618 → 0.064 ns/B`、`15.67 GB/s`）
  - `latin` 22B / 55B / 65,527B: **2.41× / 2.48× / 2.33×**
  - `cjk` 24B / 48B / 65,520B: **2.54× / 3.52× / 2.24×**
  - `emoji` 16B / 64B / 65,536B: **1.88× / 1.72× / 1.68×**
  - `mixed` 13B / 52B / 65,533B: **1.55× / 2.00× / 2.23×**
- **`wasm32 + simd128`**: 成果物サイズ `3,489 B → 4,625 B`（**+1,136 B**）
  - `ascii` 24B / 64B / 65,536B: **2.54× / 2.65× / 7.35×**（単体無負荷時 `12.67 GB/s`）
  - `latin` 22B / 55B / 65,527B: **3.33× / 3.06× / 2.71×**
  - `cjk` 24B / 48B / 65,520B: **1.33× / 1.53× / 1.88×**
  - `emoji` 16B / 64B / 65,536B: **1.66× / 1.71× / 2.48×**
  - `mixed` 13B / 52B / 65,533B: **2.31× / 1.94× / 4.25×**

