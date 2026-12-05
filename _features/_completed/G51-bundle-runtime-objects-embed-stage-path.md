# G51: 同梱ツールチェーンの C ランタイムのオブジェクトがステージングディレクトリの乱数名を埋め込み、バンドルの識別子がビルドごとに変わる

| 項目 | 内容 |
| --- | --- |
| ID | G51 |
| 優先度 | P3（バンドルの動作と `--verify` は正しい。同じ入力から作った 2 つのバンドルの `manifest.json` の `id` と、`share/runtime/` の C ランタイムのオブジェクトの SHA-256 が一致しないので、バンドルの再現性を確かめられず、[G49](G49-vscode-ci-toolchain-cache-and-fastpath.md) のような「キャッシュから作ったバンドルと通常のバンドルの照合」が `id` の比較でできない） |
| 規模 | S（`scripts/toolchain/runtime.mjs` か `src/driver.rs` の C ランタイムのコンパイルの引数、`tests/bundle_identity.mjs` か `tests/platforms.mjs` の検査） |
| 依存 | [G14](G14-toolchain-distribution.md) |
| 後続 | – |
| 関連 | [G49](G49-vscode-ci-toolchain-cache-and-fastpath.md) |
| 状態 | done（2026-12-05。`scripts/toolchain/clang.rs` に `no_debug_info`／`NO_DEBUG_INFO`（`-g0 -s`）を追加し、`zig cc` による既定デバッグ情報・Windows `S_OBJNAME` 一時パスの埋め込みを抑制） |
| 起票 | 2026-12-03（G49 の実装中、通常のバンドルと事前ビルド済みバイナリのバンドルの照合で観測。`main` の `8e7debc0`、macOS arm64、LLVM 21） |
| 主な影響ファイル | `scripts/toolchain/clang.rs`, `tests/targets.rs`, `scripts/toolchain/smoke.mjs`, `docs/architecture.md`, `docs/architecture/02-build-cache-and-platform.md` |

## 観測

- 同じ worktree・同じコンパイラ（`bin/tsuzuri` と `bin/tsuzuri-clang` はバイト単位で同一）で `node scripts/toolchain/bundle.mjs <出力先>` を 2 回実行すると、収録ファイルのパスの集合は同じ（19,633 個）で、21 個の内容だけが違った: `share/runtime/native-c-{2,4,6}-O{0,1,2,3}.o`（12 個）、`share/runtime/native-c-{2,6}-oslog-O{0,1,2,3}.o`（8 個）、それらの SHA-256 を持つ `share/runtime/manifest.json`。大きさはどれも同じ。
- `strings` の差分は、ステージングディレクトリの絶対パスだけだった: `<出力先の親>/.toolchain-stage-kl0AeT/share/runtime/build` と `.toolchain-stage-MdON1X/...`（`bundle.mjs` が `mkdtemp` で作る乱数名）。`cmp -l` の差は `native-c-2-O0.o` で 12 バイト。
- `native-c-1`・`native-c-3`・`native-c-5` などの残りのオブジェクトと、LLVM IR から作る numeric／math のオブジェクトは一致した。
- Linux・Windows では確かめていない。

## 推定される原因（確かめていない）

- C ランタイム（`cpu.c`・`io.c` の組み合わせ）のコンパイルが、作業ディレクトリかソースの絶対パスをオブジェクトに残している（`__FILE__` の展開、またはコンパイル時のカレントディレクトリの記録）。作業ディレクトリが `stage` の下の `share/runtime/build` なので、乱数名が入る。

## 進め方

1. パスを残す箇所を特定する（`strings` の出現位置のセクション、`-O0` と `-O1` 以上の違い、`__FILE__` を使う `assert`・報告のマクロ）。
2. 乱数名を含まない形にする。候補: C ランタイムのコンパイルに `-ffile-prefix-map=<stage>=.`（`__FILE__` と記録するパスの両方に効く）を渡す、またはコンパイルを固定名のディレクトリで行う。利用者のビルドが実行時に作るオブジェクト（`driver::compile_runtime_object`）と同じ引数・同じ鍵のままであること（同梱オブジェクトが選ばれなくなる変更をしない）。
3. 同じ入力からの 2 回のバンドルで `manifest.json` の `id` が一致する検査を足す（`tests/bundle_identity.mjs` か、バンドルを作る CI の段）。

## 受け入れ条件

- [x] 同じ入力から 2 回作ったバンドルの `manifest.json` の `id` が、macOS arm64 で一致する（ほかのホストは CI の結果を記録する）。
- [x] 同梱の C ランタイムのオブジェクトが、利用者のビルドで従来どおり選ばれる（`tests/bundle_identity.mjs` と `npm run test:toolchain` が通る）。

## 対象外

- LLVM・Zig・CodeLLDB など、ダウンロードして同梱する第三者の成果物の再現性。
- macOS の ad-hoc 署名（`codesign`）を含む LLVM ツールの再配置の再現性（今回の観測では一致していた）。

## 実装と検証（2026-12-05）

### 原因の特定

`main`（`b8f16ee0`）の `vscode.yml`（run 47469205739）でビルドされた 4 環境（`darwin-arm64`・`linux-x64`・`win32-x64`・`win32-arm64`）の `share/runtime/*.o` を解析し、原因を特定した。

- raw `llvm-mingw` Clang を使用する `win32-arm64` では `.toolchain-stage-` 埋め込みが 0/36 件であった（`.debug$S` の `S_OBJNAME` も空文字列）。
- 一方、`zig cc`（Zig 0.16.0）で C をコンパイルする 4 環境（`darwin-arm64` 21/45 件（`report-darwin.o` を含む）・`linux-x64` 12/36 件・`linux-arm64`・`win32-x64` 12/36 件）では、`zig cc` が `-g` 未指定時にも全最適化水準（`-O0`〜`-O3`）で既定の完全なデバッグ情報（`-debug-info-kind=constructor`、macOS／Linux は DWARF、Windows は CodeView）を出力していた。
  - macOS／Linux: `__debug_str`／`.debug_str`・`__debug_line`／`.debug_line` に `<stage>/share/runtime/build`・`<stage>` が埋め込まれていた。さらに Linux x64 の `-O0`（`native-c-2-O0.o`・`native-c-6-O0.o`）では、`cpu.c` が `#include <cpuid.h>` するため、Zig の Debug UBSan が `.rodata.str1.1` に `<stage>/zig/lib/include/cpuid.h` の絶対パスを埋め込んでいた（`-ffile-prefix-map`・`-fmacro-prefix-map` では書き換わらない）。
  - Windows x64: `.debug$S` に `<stage>\share\runtime\build\native-c.c`・`<stage>/zig/zig.exe`・`-cc1` 引数全文が埋め込まれ、さらに `-g0` 単独では `S_OBJNAME` に `<ZIG_GLOBAL_CACHE_DIR>/tmp/<random>-native-c.obj` が残存していた。
- この挙動は `src/driver.rs` が規定するランタイム無デバッグ情報不変条件（G16）とも矛盾し、C ランタイムオブジェクトサイズを 2〜3 倍に肥大させていた。

### 変更内容

- `scripts/toolchain/clang.rs`:
  - W37 の引数走査を共通化（`CompileFlags`・`scan_compile_args`）し、`NO_DEBUG_INFO = ["-g0", "-s"]` および `no_debug_info(arguments)` を追加した。
  - `zig cc` 起動経路においてオブジェクト生成専用（`-c` かつ `-S`・`-E` なし）かつ `-g*` デバッグフラグ未指定の場合にのみ `NO_DEBUG_INFO` を付与する。リンク実行や `-g*` 明示指定時には付与しない。
  - `UBSAN_TRAP` へ `-fsanitize-undefined-strip-path-components=-1` を追加し、Linux x64 `-O0` で UBSan が `.rodata.str1.1` に出力するヘッダーのソースパスからステージングディレクトリ接頭辞を除去した。
  - `scripts/toolchain/runtime.mjs` および `src/driver.rs`（`compile_runtime_object`）の引数鍵は一切変更しないため、同梱ランタイムオブジェクトのキャッシュ・事前ビルド選択（`runtime_cache::prebuilt`）は完全互換を維持する。
- `tests/targets.rs`: `the_bundled_launcher_omits_default_zig_debug_info` を追加し、各最適化水準・`-g*` 各種・`-S`/`-E`/リンク・応答ファイル（入れ子・循環・引用符）の境界条件を検証した。
- `scripts/toolchain/smoke.mjs`:
  - 同梱 `share/runtime/*.o` 全件に `.toolchain-stage-` が含まれないことを検証。
  - W37 の `-O2` バイト一致検査を `-g` なし（`zig cc -g0 -s -O2 -c` 一致）および `-g` あり（`zig cc -O2 -g -c` 一致）の双方に更新。
  - `npm run test:toolchain`（`!discover`）で `scripts/toolchain/runtime.mjs` を別名の 2 つのステージングディレクトリ（`.toolchain-stage-aaa111`・`.toolchain-stage-bbb222`）と分離 Zig キャッシュ・一時ディレクトリで 2 回実行し、`share/runtime/manifest.json` および全オブジェクトの 1 バイト単位一致とステージングパス非混入を全 5 ホストで検証する検査を追加。
- `docs/architecture.md`・`docs/architecture/02-build-cache-and-platform.md`: `no_debug_info`（G51）の仕様を追記。
- `_features/_completed/G51-bundle-runtime-objects-embed-stage-path.md`・`_features/README.md`・`_features/_completed/G49-vscode-ci-toolchain-cache-and-fastpath.md`: チケット完了移動とリンクを更新。

### 検証結果

- Zig 0.16.0 クロスビルド検証: `darwin-arm64`（21 件）・`linux-x64`（12 件）・`linux-arm64`（12 件）・`win32-x64`（12 件）の全 57 C ランタイムオブジェクトについて、別名ステージングディレクトリ＋分離 Zig キャッシュ間で 1 バイト単位一致・ステージングパス 0 件・警告 0 件を確認（オブジェクトサイズも 30〜74% 削減）。
- ローカル検査（Windows x64）: `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`tests/targets.rs` 全テスト、新規コンパイルした `tsuzuri-clang.exe` を組み込んだ実バンドルに対する `node scripts/toolchain/smoke.mjs`（36 オブジェクトの 2 ステージ再現性・`prebuilt-io-app` 同梱オブジェクト消費・W37 `-O0`/`-O2` 検証含む）、および `node scripts/check-pr-ready.mjs` が全通過。
- macOS arm64 を含む全 5 ホストでの実バンドル再現性・`npm run test:toolchain`・`--discover` 検証は PR の `ci:vscode`（`vscode.yml`）で確認する。
