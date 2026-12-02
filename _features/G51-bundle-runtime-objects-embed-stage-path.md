# G51: 同梱ツールチェーンの C ランタイムのオブジェクトがステージングディレクトリの乱数名を埋め込み、バンドルの識別子がビルドごとに変わる

| 項目 | 内容 |
| --- | --- |
| ID | G51 |
| 優先度 | P3（バンドルの動作と `--verify` は正しい。同じ入力から作った 2 つのバンドルの `manifest.json` の `id` と、`share/runtime/` の C ランタイムのオブジェクトの SHA-256 が一致しないので、バンドルの再現性を確かめられず、[G49](_completed/G49-vscode-ci-toolchain-cache-and-fastpath.md) のような「キャッシュから作ったバンドルと通常のバンドルの照合」が `id` の比較でできない） |
| 規模 | S（`scripts/toolchain/runtime.mjs` か `src/driver.rs` の C ランタイムのコンパイルの引数、`tests/bundle_identity.mjs` か `tests/platforms.mjs` の検査） |
| 依存 | [G14](_completed/G14-toolchain-distribution.md) |
| 後続 | – |
| 関連 | [G49](_completed/G49-vscode-ci-toolchain-cache-and-fastpath.md) |
| 状態 | todo |
| 起票 | 2026-12-03（G49 の実装中、通常のバンドルと事前ビルド済みバイナリのバンドルの照合で観測。`main` の `8e7debc0`、macOS arm64、LLVM 21） |
| 主な影響ファイル | `scripts/toolchain/runtime.mjs`, `scripts/toolchain/bundle.mjs`, `src/driver.rs` |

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

- [ ] 同じ入力から 2 回作ったバンドルの `manifest.json` の `id` が、macOS arm64 で一致する（ほかのホストは CI の結果を記録する）。
- [ ] 同梱の C ランタイムのオブジェクトが、利用者のビルドで従来どおり選ばれる（`tests/bundle_identity.mjs` と `npm run test:toolchain` が通る）。

## 対象外

- LLVM・Zig・CodeLLDB など、ダウンロードして同梱する第三者の成果物の再現性。
- macOS の ad-hoc 署名（`codesign`）を含む LLVM ツールの再配置の再現性（今回の観測では一致していた）。
