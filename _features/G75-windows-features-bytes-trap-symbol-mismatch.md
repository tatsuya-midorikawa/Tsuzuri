# G75: Windows MSVC ホストで `tests/features.mjs` の `bytes` スイートが `@llvm.trap()` シンボル不一致で失敗する

| 項目 | 内容 |
| --- | --- |
| ID | G75 |
| 優先度 | P2（Windows ホスト上で `node tests/features.mjs target/debug/tsuzuri bytes` を直接実行した際、IR 文字列検査のみがホスト変換差で失敗する） |
| 規模 | S |
| 依存 | [G74](_completed/G74-features-suites-not-run-in-ci.md) |
| 後続 | – |
| 関連 | [G52](_completed/G52-features-suite-on-windows-host.md), [D25](_completed/D25-simd-byte-search-memchr-memmem.md) |
| 状態 | todo |
| 起票 | 2026-12-08（G74 の全 111 スイート検証において、Linux・macOS・WebAssembly では通過する `bytes` スイートが Windows MSVC ホストで失敗することから分離起票） |
| 承認 | 不要（テストハーネスのホスト別トラップ呼び出し記号照合の修正） |
| 改善する劣位 | `tests/features.mjs` の `bytes` スイート（`inspect`・`bytesChecks`）が `@llvm.trap()` リテラルのみを期待するため、`llvm::windows_abi` が `@llvm.trap()` を `@tz.trap.fail(i32 0)` へ置換する Windows MSVC ターゲットで誤失敗する |
| 主な影響ファイル | `tests/features.mjs`, `windows.yml`（任意） |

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

- [ ] Windows MSVC ホストで `node tests/features.mjs <tsuzuri> bytes` が通過する。
- [ ] Linux・macOS・WebAssembly での境界検査検証精度が低下しない。

## 対象外

- `llvm::windows_abi` のトラップ下降方式自体の変更。
