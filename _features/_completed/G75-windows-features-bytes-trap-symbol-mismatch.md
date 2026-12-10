# G75: Windows MSVC ホストで `tests/features.mjs` の `bytes` スイートが `@llvm.trap()` シンボル不一致で失敗する

| 項目 | 内容 |
| --- | --- |
| ID | G75 |
| 優先度 | P2（Windows ホスト上で `node tests/features.mjs target/debug/tsuzuri bytes` を直接実行した際、IR 文字列検査のみがホスト変換差で失敗する） |
| 規模 | S |
| 依存 | [G74](G74-features-suites-not-run-in-ci.md) |
| 後続 | – |
| 関連 | [G52](G52-features-suite-on-windows-host.md), [D25](D25-simd-byte-search-memchr-memmem.md) |
| 状態 | done |
| 起票 | 2026-12-08（G74 の全 111 スイート検証において、Linux・macOS・WebAssembly では通過する `bytes` スイートが Windows MSVC ホストで失敗することから分離起票） |
| 承認 | 不要（テストハーネスのホスト別トラップ呼び出し記号照合の修正） |
| 改善する劣位 | `tests/features.mjs` の `bytes` スイート（`inspect`・`bytesChecks`）が `@llvm.trap()` リテラルのみを期待するため、`llvm::windows_abi` が `@llvm.trap()` を `@tz.trap.fail(i32 0)` へ置換する Windows MSVC ターゲットで誤失敗する |
| 主な影響ファイル | `tests/features.mjs`, `.github/workflows/windows.yml` |

## 目的

Windows MSVC ホスト上で `node tests/features.mjs <tsuzuri> bytes` を実行した際にも、`llvm::windows_abi` によるトラップ関数置換と整合して通過するようにする。

## 現状

- `tests/features.mjs` の `bytes` スイート内の IR 検査（`inspect`・`bytesChecks`）は、境界検査残存確認のために生成 LLVM IR 中の `@llvm.trap()` 出現を固定文字列で検査している。
- Windows MSVC ターゲットでは、`llvm::windows_abi` が SEH 終了コード一貫性のため `@llvm.trap()` を `@tz.trap.fail(i32 0)` へ書き換えるため、Linux・macOS・WebAssembly と同一の意味論でありながら文字列照合のみが失敗する。

## 仕様（案）

- `tests/features.mjs` の該当 IR 検査で、ターゲットが Windows ネイティブの場合は `@tz.trap.fail`（または共通ヘルパーによるトラップ命令パターン）も受理するように更新する。

## テスト計画

- Windows ホストおよび Linux / macOS ホストの双方で `node tests/features.mjs target/debug/tsuzuri bytes` が通過することを確認する。

## 受け入れ条件

- [x] Windows MSVC ホストで `node tests/features.mjs <tsuzuri> bytes` が通過する。
- [ ] Linux・macOS・WebAssembly での境界検査検証精度が低下しない。（WebAssembly は Windows ホスト上の実行で確認済み。Linux・macOS のネイティブは差分からの論証のみであり、Linux は CI の `ci.yml`（`suites`）で確定する。macOS で `bytes` を実行する CI ジョブは存在しない。）

## 対象外

- `llvm::windows_abi` のトラップ下降方式自体の変更。

## 決定事項（2026-12-10）

1. **照合パターンはターゲット別の排他選択とする。** `tests/features.mjs` に `trapCall(target = "native")` を追加した。Windows ネイティブ（`target === "native"` かつ `process.platform === "win32"`）は `/call [^\n]*@tz\.trap\.fail\(/g`、それ以外（Linux・macOS のネイティブ、WebAssembly）は従来と同一の `/call void @llvm\.trap\(\)/g` を返す。両方を受理する和集合にはしない: 非 Windows ターゲットの照合文字列を 1 文字も変更せず、WebAssembly が Windows 形式を受理することも防止する。既存の共通ヘルパーは `tests/` に存在しなかった（`@tz.trap.fail` を参照するのは `tests/strings.mjs` の IR 断片と `tests/windows.mjs` の unwind 表検査のみ）。
2. **Windows 側のパターンは呼び出し規約と引数を固定しない。** `--emit llvm` の出力は `call void @tz.trap.fail(i32 0)` だが、`bytesChecks` が検査する `clang -O3` 後の IR は `tail call fastcc void @tz.trap.fail()` になる（内部関数の定数引数の除去と呼び出し規約の変更。clang 22.1.8 で確認）。この形は LLVM の版に依存するため、「同一行の `call` から `@tz.trap.fail(` まで」を 1 件として数える。件数が 1 であることの検査は従来どおり。
3. **`bytes_search` の否定検査にも `@tz.trap.fail(` を追加する。** `/@llvm\.trap|…/` の不在検査は、Windows ネイティブではトラップ呼び出しが `@tz.trap.fail` に置換済みのため、境界検査が混入しても検出不能だった（失敗ではなく検査の空洞化。原因は本チケットと同一で、変更は 1 行）。`@tz.trap.fail` は `llvm::windows_abi` のみが出力するため、非 Windows ターゲットの判定は不変。
4. **`windows.yml` に `bytes` のステップを追加する。** `tests/platforms.mjs` の網羅検査は「全スイートがいずれかのワークフローで実行されること」のみを要求し、`ci.yml` の 4 シャード（linux-x64）で充足する。一方 `windows.yml` は Windows 固有の経路を持つスイートのみを名前で列挙する。本修正の Windows 分岐（`@tz.trap.fail` の照合）を実行する CI ホストはほかに存在しないため、`gate` グループ（win32-x64・win32-arm64）に `node tests/features.mjs target/release/tsuzuri.exe bytes` を 1 ステップ追加した。`bytes_search` は追加しない（否定検査の 1 語の追加のみで、Windows 固有の肯定経路を持たない）。

## 実装と検証（2026-12-10）

### 実装

- `tests/features.mjs`: `trapCall` を追加し、`bytes` の `inspect`（`--emit llvm` の IR、ビルトイン 12 個）と `bytesChecks`（`clang -O3` 後の IR、`native` と WebAssembly）の `@llvm.trap()` 固定照合を `trapCall()`・`trapCall(target)` に置換した。`bytes_search` の `inspect` の否定パターンに `trap\.fail` を追加した。
- `.github/workflows/windows.yml`: ステップ `Bytes bounds checks in the Windows IR (G75)` を追加した。
- 言語・生成コード・診断は不変のため、`docs/language.md` と `Tsuzuri-Reference` に更新対象のページはない。

### 検証（Windows 11 x64、MSVC 14.44、clang 22.1.8、Node.js 26.13.0、dev ビルド）

- 修正前: `node tests/features.mjs target/debug/tsuzuri bytes` が `AssertionError [ERR_ASSERTION]: @tz.builtin.Bytes.load_u16_le(`（`inspect`、`actual: undefined`、`expected: 1`）で終了コード 1。
- 修正後: 同コマンドが通過（392 cases、`bytes: stores out of range write nothing on WASM; one access per call at -O3`）。`TSUZURI_TEST_WASM_SIMD=1` と `TSUZURI_TEST_WASM_TARGET=wasm64` でも通過（各 392 cases）。`node tests/features.mjs target/debug/tsuzuri bytes_search` が通過（45 cases）。`node tests/platforms.mjs` が通過。
- 検査の有効性（`tests/features.mjs` の一時的な複製に変異を 1 件ずつ加えて実行し、複製は削除済み。すべて終了コード 1 を確認）:
  - `inspect` の本体からトラップ呼び出しを除去 → `actual: undefined`。本体を 2 回連結 → `actual: 2`。
  - `bytesChecks` の `native` `-O3` 本体からトラップ呼び出しを除去 → `bytes native -O3: Bytes.load_u16_le` で失敗。
  - `bytesChecks` の WebAssembly `-O3` 本体の `call void @llvm.trap()` を `call void @tz.trap.fail(i32 0)` に置換 → `bytes wasm32 -O3: Bytes.load_u16_le` で失敗（WebAssembly は Windows 形式を受理しない）。
  - `trapCall` の Windows 分岐を無効化（非 Windows ホストと同一のパターン） → 修正前と同一の失敗（非 Windows 分岐が従来の固定照合と同一であることの確認）。
  - `bytes_search` の本体に `call void @tz.trap.fail(i32 0)` を追加 → `doesNotMatch` で失敗。
- 未検証: Linux・macOS のネイティブ実行、win32-arm64、CI の clang 21.1.8 による `-O3` 後の呼び出し形（決定事項 2 のパターンは `(i32 0)` 付きの形も受理する）。`windows.yml` の実行には PR ラベル `ci:windows` が必要。

### CI の最初の実行での失敗と修正（2026-12-10）

- PR #283 の最初の `windows.yml`（clang 21.1.8）で、`gate` の新しい step が win32-x64 と win32-arm64 の両方で失敗した（`bytes native -O3: Bytes.load_u16_le`、`undefined !== 1`）。
- 原因: `bytesChecks` は、`clang -O3 -S -emit-llvm -o -` の標準出力を読み、関数の本体を、行末が LF である前提の正規表現で切り出す。Windows の clang 21.1.8 は、標準出力へ CRLF で書くので、切り出しが空になった。clang 22.1.8 は標準出力へ LF で書くので、手元の検証では通過していた（ファイルへの出力は逆で、21 が LF、22 が CRLF である。[GA03](../GA03-bounds-checks-tests-fail-on-windows-host-crlf.md)）。
- 修正: `bytesChecks` が、clang の標準出力の CRLF を LF に正規化する。拡張機能に同梱の clang 21.1.8 を `TSUZURI_CLANG` に指定して失敗を再現し、修正の後に clang 21.1.8 と 22.1.8 の両方で `bytes` が通過することを確認した。トラップの呼び出しの形は、clang 21.1.8 でも `tail call fastcc void @tz.trap.fail()` で、決定事項 2 のパターンに合う。

### 変更したファイル

- `tests/features.mjs`
- `.github/workflows/windows.yml`
- `_features/_completed/G75-windows-features-bytes-trap-symbol-mismatch.md`（`_features/` から移動）
