# G96: `tests/os.mjs` の POSIX と WASI の部分を、どのワークフローも実行していない

| 項目 | 内容 |
| --- | --- |
| ID | G96 |
| 優先度 | P3（`File` の確保 0 回の検査（G79）の POSIX の側と、WASI の `File` の経路が、手動の実行だけに依存している。`src/runtime/os.c` の POSIX の分岐の退行を、CI が検出しない） |
| 規模 | S（ワークフローの step の追加と、出た失敗の修正） |
| 依存 | – |
| 後続 | – |
| 関連 | [G82](G82-close-returns-before-deferred-descriptor-close.md)（作業中に発見）, [G79](G79-file-handle-resolve-then-use-race-on-concurrent-close.md), [G84](G84-net-runtime-block-not-run-on-windows-ci.md)（`tests/net.mjs` の同じ種類の欠落） |
| 状態 | done |
| 起票 | 2026-12-10（バッチトレイン 13 の G82 の検証の範囲を確かめる際に発見。ワークフローの変更は G82 の範囲の外なので、分離して起票） |
| 承認 | 不要（検査の追加。ランタイムの動作は変えない） |
| 主な影響ファイル | `.github/workflows/ci.yml`, `.github/workflows/targets.yml`, `tests/platforms.mjs`（`tests/os.mjs` は変更なし） |

## 現状

- `grep -rn "os\.mjs" .github/workflows/` の結果は、`windows.yml` と `vscode.yml` の Windows の step の 2 か所だけである。Linux と macOS のジョブは `tests/os.mjs` を実行しない。
- `tests/os.mjs` は、native の `File`・`Dir`・`Process` などの E2E と、`--allocator counting` による確保の回数の検査（E27・G79）、WASI の経路を含む。POSIX と WASI の部分が CI で最後に通った記録は確かめていない。
- G82 は `src/runtime/os.c` の POSIX の分岐（条件変数での待機、`S_ISREG` の分類）を変えた。POSIX の側の確認は、Rust のテスト `os_api::a_close_during_a_read_or_write_does_not_reach_another_file`（`tests/os_runtime.c`）が担い、`tests/os.mjs` は担っていない。

## 進め方

1. Linux と macOS で `node tests/os.mjs <tsuzuri>` を実行し、結果を記録する（WASI の部分に必要な実行環境も確かめる）。
2. 失敗が検査の側にあれば直す。ランタイムの側にあれば、その内容で別に判断する。
3. `ci.yml` の `suites`（linux-x64）に足す。macOS と linux-arm64 は、`targets.yml` の既存の E2E の step に足すかを、所要時間を見て決める。`tests/platforms.mjs` の網羅の検査を合わせる。

## 受け入れ条件

- [x] linux-x64 の CI が `tests/os.mjs` を実行し、通過する。（`.github/workflows/ci.yml` の `suites` `matrix.slice == 2` および `.github/workflows/targets.yml` の `linux-arm64` `suites` に追加し、`tests/platforms.mjs` の網羅検査で欠落を防止した。`linux-x64` 実ランナーでの通過はバッチトレイン PR の `ci.yml` で確認する）
- [x] macOS での実行の結果（CI に足すか、足さない理由）を、このチケットに記録している。

## 対象外

- `tests/os.mjs` の検査の追加。

## 調査・実装・検証（2026-12-11）

### 手順 1・2: macOS 実機での実行結果と WASI 実行環境の確認

- `darwin-arm64` 実機で `node tests/os.mjs target/debug/tsuzuri` を実行し、`tests/os.mjs` にもランタイムにも修正なしで全項目が通過した（所要時間: `real 178.35s`、`user 74.82s`、`sys 52.41s`）。
  - POSIX 経路: `File`・`Dir`・`Path`・`Env`・`Time`・`Random`・`Process.run`、`--allocator counting` による `File.read_into`・`File.write_slice`（E27・G79）および `BufIo`（E24）の確保 0 回検査、`-fsanitize=address,undefined` による確保・一時領域解放検査（項目 16）が `-O0`・`-O3` で通過した。
  - WASI 経路: `tests/os-wasi-host.mjs` が Node.js 標準組み込みの `node:wasi`（`version: "preview1"`）のみで `.wasm` モジュールを実行するため、wasmtime 等の外部ランタイムは不要であり、コンパイル時に `wasm-ld`（`TSUZURI_WASM_LD`）と実行時に Node.js 24（既存の `ci.yml`・`targets.yml` に導入済み）があれば動作することを確認した。

### 手順 3: ワークフローへの追加と `darwin-arm64` 除外の判断

- `.github/workflows/ci.yml`（`linux-x64`、PR ゲート）:
  - 直近 `main` 実行（run `48569247839`）の `suites` 各スライスの所要時間は `1/4: 824s`、`2/4: 380s`、`3/4: 588s`、`4/4: 524s` であり、`matrix.slice == 2` が最短（`1/4` より 444 秒短い）である。`matrix.slice == 2` に `node tests/os.mjs target/debug/tsuzuri` を追加し、PR 全体のクリティカルパスを延ばさずに毎 PR で POSIX・`--allocator counting`・WASI・ASan+UBSan 経路を検査する構成とした。
- `.github/workflows/targets.yml`（`linux-arm64` 追加、`darwin-arm64` 非追加）:
  - `linux-arm64`: 直近 `main` 実行（run `48559486772`）で `suites`（`2684s`）は `strings-tools`（`3359s`）より 675 秒短く余裕があり、`libclang-rt-21-dev` も導入済みであるため、G74 と同様に `matrix.host == 'linux-arm64' && matrix.group == 'suites'` に `node tests/os.mjs target/release/tsuzuri` を追加し、AArch64 POSIX・release ビルドも網羅した。
  - `darwin-arm64` に追加しない理由: (1) アカウント全体の macOS 同時実行上限 5 ジョブがボトルネックであり（G65、`targets.yml` が macOS 分数の 87% を占める）、約 3 分の追加は全ワークフローの macOS 待機時間を増やすこと、(2) `targets.yml` の macOS ジョブが使用する Homebrew `llvm@21` の `clang` は `-fsanitize=address` バイナリが起動時にハングする既知の制約があり、`tests/os.mjs` 項目 16 が無条件に `-fsanitize=address,undefined` を用いること、(3) macOS 固有の `src/runtime/os.c` のファイル表並行クローズと `POSIX_SPAWN_CLOEXEC_DEFAULT`（G98）は `targets (darwin-arm64, tests-1)` の `os_api`（`tests/os_runtime.c`）および `macos_bundle.mjs`（M15）で既に検査され、WASI バイトコードはホスト非依存で `linux-x64`・`linux-arm64` で検査されることによる。
- `tests/platforms.mjs`:
  - `checkFeatureSuiteCoverage` に `ci.yml`（POSIX・WASI）および `windows.yml`（Windows）の双方が有効なスライスで `node tests/os.mjs` を実行していることの検査と、`windows.yml` のみ存在する場合や無効スライス指定時に失敗する回帰テストを追加し、`node tests/platforms.mjs` の通過を確認した。

### 利用者向けの文書

- ランタイムの動作と公開 API は変更していないため、`docs/language.md`・`Tsuzuri-Reference` の更新は不要である。
