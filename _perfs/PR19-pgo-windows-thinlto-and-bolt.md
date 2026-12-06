# PR19: ユーザービルドの PGO 対象拡大（Windows・`--lto thin` 対応）と Linux Post-Link 最適化（BOLT）

| 項目 | 内容 |
| --- | --- |
| ID | PR19 |
| 分類 | 実行速度（プロファイル誘導最適化・リンク後バイナリ配置最適化） |
| 優先度 | P3（Huffman 復号や状態機械・インタプリタ等の分岐密集アプリで `-O3` 超えの最後の +5〜+12% を引き出す） |
| 規模 | L |
| 依存 | [PR07](_completed/PR07-pgo.md), [PB13](_completed/PB13-parallel-thinlto-and-lto-cache.md), [PB25](_completed/PB25-compiler-binary-pgo-and-bolt.md), [G10](../_features/_completed/G10-windows.md) |
| 後続 | – |
| 関連 | [G14](../_features/_completed/G14-toolchain-distribution.md), [PR18](PR18-trap-guard-and-cold-branch-weights.md) |
| 状態 | todo |
| 起票 | 2026-12-07（DEFLATE 展開・最適圧縮のさらなる高速化検討と [PR07](_completed/PR07-pgo.md)・[PB25](_completed/PB25-compiler-binary-pgo-and-bolt.md) の未対応範囲確認から起票） |
| 承認 | 要確認（Post-Link 最適化の CLI オプション名: `--emit-relocs` / `--bolt-use <fdata>` の設計と対応ホスト範囲の確定） |
| 改善する劣位 | [PR07](_completed/PR07-pgo.md) の `--profile-generate`／`--profile-use` が現在 Windows ホストで `E2000` 拒否されており、また [PB25](_completed/PB25-compiler-binary-pgo-and-bolt.md) で効果が実証された `llvm-bolt`（機械語レベル基本ブロック再配置）を Tsuzuri ユーザーアプリに適用するビルド手段がない |
| 主な影響ファイル | `src/profile.rs`, `src/driver.rs`, `src/driver/lto.rs`, `src/main.rs`, `src/cache.rs`, `tests/pgo.mjs`, `tests/windows.mjs`, `docs/language.md`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | 分岐密集ワークロード（`benchmarks/control` の `match_dispatch`・DEFLATE 展開／最適圧縮相当のテーブル駆動デコーダ）の PGO および PGO + BOLT 前後比較 |

## 目的

1. [PR07](_completed/PR07-pgo.md) Phase 1 で対象外（`E2000`）として残されていた **Windows ホスト（`win32-x64`・`win32-arm64`）** および **`--lto thin`（PB13 分割 ThinLTO）** での `--profile-generate` / `--profile-use` を解禁する。
2. [PB25](_completed/PB25-compiler-binary-pgo-and-bolt.md) でコンパイラ自身のビルドに導入して効果を確認した **Linux Post-Link Optimizer（`llvm-bolt`）** 連携を、利用者のネイティブ実行ファイルビルドにもオプトインで適用できるようにする。

## 現状

- **PGO の未対応領域**:
  - `src/profile.rs`（[PR07](_completed/PR07-pgo.md) D12）では、Windows ターゲット（`win32-x64` / `win32-arm64`）に対する `--profile-generate`・`--profile-use` が未検証のため `E2000` で拒否されている（一方、`PB25` では Windows x64 上で LLVM `llvm-profdata` による PGO が正常動作し 9〜17% の高速化を達成済みである）。
  - また大規模プロジェクトで必須の `--lto thin`（[PB13](_completed/PB13-parallel-thinlto-and-lto-cache.md)）と PGO を組み合わせた際のユニットキャッシュ・ThinLTO インデックスへのプロファイル受け渡しを整備する必要がある。
- **Post-Link 最適化（BOLT）の不在**:
  - Clang `-O3` + PGO でも、リンク後の最終機械語配置やランタイム C オブジェクト（`net.c`・`tzroutine.c` 等）を跨ぐホット／コールド基本ブロック分離・ICF・PLT 除去までは届かない。
  - Linux ELF 環境で `llvm-bolt` を使うには、リンク時に `-Wl,--emit-relocs` を渡して再配置情報を残す必要があるが、現在 `tsuzuri build` には再配置保持リンクや `llvm-bolt` 呼び出しオプションがない。

## 仕様（案）

- **Phase 1: Windows（`win32-x64` / `win32-arm64`）および `--lto thin` での PGO 解禁**:
  - システム LLVM Clang（`clang_rt.profile-*.lib` と `llvm-profdata.exe` が揃っている環境）での Windows `--profile-generate`・`--profile-use` を有効化する。プロファイルランタイムまたは `llvm-profdata` が欠けている環境（同梱 `tsuzuri-clang` ランチャーを含む）では、`AGENTS.md` の原則どおり黙って無視せず明確な `E2002` エラーと導入案内を返す。
  - `--lto thin` 併用時に、計装ビルドと適用ビルドで関数プロファイルハッシュが一致し（`W2001` ハッシュ不一致が出ないこと）、`<cache>/thinlto/` のキャッシュキーに indexed profile の SHA-256 が確実に含まれるようにする。
- **Phase 2: Linux Post-Link 最適化（BOLT）サポート**:
  - Linux ELF 実行ファイル（`x86_64-unknown-linux-gnu` / `aarch64-unknown-linux-gnu`）向けに、以下のいずれか（または両方）のオプトイン旗を提供する：
    - `--emit-relocs`（リンカへ `-Wl,--emit-relocs` を渡し、外部の `perf2bolt` / `llvm-bolt` ワークフローをそのまま使えるようにする最小プリミティブ）。
    - `--bolt-use <profile.fdata>`（内部で `-Wl,--emit-relocs` リンク後に `TSUZURI_LLVM_BOLT` / `llvm-bolt` を呼び出して `-reorder-blocks=ext-tsp -reorder-functions=cdsort -split-functions -split-all-cold -icf=1` を適用する統合フロー。非 Linux または `llvm-bolt` 不在時は明確なエラーを返す）。
  - プログラムの意味論・数値精度・トラップ・スタックトレース整合性を 100% 維持する。

## 設計

1. `src/profile.rs`・`src/driver.rs` で Windows MSVC ターゲットの `clang_rt.profile` リンクと `.profraw` 出力パス処理（Windows パス正規化 `cache::real_path` 準拠）を確認・有効化する。
2. `src/driver/lto.rs`・`src/cache.rs` で `--lto thin` 時の `-fprofile-generate` / `-fprofile-use` 伝播とキャッシュキー包含を実装する。
3. Linux 向けに `--emit-relocs`（および承認後に `--bolt-use`）を追加し、`check-cli-docs.mjs`・`docs/language.md`・`Tsuzuri-Reference` を更新する。

## テスト計画

- `tests/pgo.mjs` を Windows（LLVM 導入環境）および `--lto thin` 構成にも拡張し、計装実行 → `.profraw` 生成 → 自動マージ → `--profile-use` ビルド → 出力一致とキャッシュヒットを検証する。
- 同梱ツールチェーンや未対応ターゲットで指定した際に黙って素通りせず `E2000` / `E2002` になる負例テストを確認する。
- Linux 環境で `--emit-relocs`（および `llvm-bolt`）を通したバイナリが全テストケースで通常ビルドと 100% 同一の出力・終了コード・トラップ報告を返すことを確認し、前後速度を記録する。

## 受け入れ条件

- [ ] Windows（`win32-x64` / `win32-arm64`）および `--lto thin` で `--profile-generate`・`--profile-use` が動作し、キャッシュキーと `W2001` 検査が正しく機能する。
- [ ] Linux ELF で Post-Link 最適化（`--emit-relocs` / `llvm-bolt`）が利用可能になり、実行意味論とトラップ動作が 100% 保たれる。
- [ ] `check-cli-docs.mjs`・`docs/language.md`・`Tsuzuri-Reference` が更新・通過している。

## 対象外

- 同梱ツールチェーン配布物への `llvm-profdata`・`llvm-bolt`・各ターゲット用 `libclang_rt.profile` の新規バンドル（配布サイズ肥大化を避けるためシステム LLVM 利用を維持）。
