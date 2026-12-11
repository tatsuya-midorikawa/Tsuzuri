# G98: macOS で、`Net` の通知用の pipe を作る `pipe` と `fcntl` の間に起動した子プロセスが、pipe の記述子を引き継ぎうる

| 項目 | 内容 |
| --- | --- |
| ID | G98 |
| 優先度 | P3（子プロセスに、記述子が 2 個漏れる。親プロセスの待機と `close` の動作は変わらない。窓は、プロセスで最初の `poll` の待機の、システムコール 2 回の間だけである） |
| 規模 | S（`src/runtime/net.c` の通知用の記述子の作成の 1 か所） |
| 依存 | [G83](G83-net-poll-fallback-wait-not-woken-by-close.md) |
| 後続 | – |
| 関連 | – |
| 状態 | done |
| 起票 | 2026-12-10（バッチトレイン 13 の G83 の独立レビューで指摘。動作への影響が軽微で、ほかの記述子の作成の箇所と合わせて直す方がよいので、分離して起票） |
| 承認 | 不要（文書化された動作は変えない） |
| 主な影響ファイル | `src/runtime/os.c`, `tests/os_runtime.c`（`src/runtime/net.c` は変更なし） |

## 現状

- G83 は、`poll` に回る待機を `Net.close` から起こすために、プロセスに 1 つの通知用の記述子を作る。Linux は `pipe2(O_CLOEXEC | O_NONBLOCK)`、macOS は `pipe2` が無いので、`pipe` の後に `fcntl` で close-on-exec と非ブロッキングを設定する。
- macOS では、`pipe` と `fcntl` の間に、別のスレッドが `Process.run` などで子プロセスを起動すると、子プロセスが pipe の 2 つの記述子を引き継ぐ（コードの読解による。実行では確かめていない）。
- `exec` を伴わない `fork` の子は、pipe を親と共有する（ランタイムが `exec` なしの `fork` を行う箇所があるかは確かめていない）。

## 進め方

1. `src/runtime/` で、macOS の記述子の作成（`socket`・`open`・`pipe`）が close-on-exec をどう設定しているかと、子プロセスの起動（`posix_spawn` か `fork`）が、引き継ぐ記述子を制限しているか（`POSIX_SPAWN_CLOEXEC_DEFAULT` など）を確かめる。
2. 子プロセスの起動の側で、引き継ぐ記述子を明示する形になっていれば、漏れは起きないので、その事実を記録して閉じる。なっていなければ、起動の側を直す（個々の作成の箇所の窓をまとめて塞ぐ）。

## 受け入れ条件

- [x] 子プロセスが通知用の pipe を引き継がないこと（または、引き継がない理由）を、このチケットに記録している。
- [x] 直した場合、`tests/os.mjs` か `tests/os_runtime.c` に、子プロセスの開いている記述子の数の検査がある。

## 対象外

- Linux と Windows（`pipe2` と、引き継がないソケットで作成している）。

## 調査・実装・検証（2026-12-11）

### 記述子の作成と子プロセス起動の調査

- リポジトリ全体に `exec` を伴わない `fork`・`vfork`・`popen`・`system` の呼び出しは存在せず、POSIX の子プロセス起動は `src/runtime/os.c` の `tz_os_spawn_now`（`posix_spawnp`）のみである。
- macOS には `pipe2`・`SOCK_CLOEXEC`・`accept4`・`kqueue1` が無いため、`src/runtime/net.c`（通知用 `pipe`、`socket`、`accept`）、`src/runtime/tzroutine.c`（`kqueue`）、`src/runtime/os.c`（`tz_os_make_pipe` の `pipe`）はいずれも記述子の作成から `fcntl(..., F_SETFD, FD_CLOEXEC)` までの間に `FD_CLOEXEC` 未設定の窓を持つ（`tz_os_open` の `open(..., O_CLOEXEC)`、`opendir`、`fcntl(..., F_DUPFD_CLOEXEC, 0)` は作成時点で close-on-exec が設定される）。

### 実装（`src/runtime/os.c`）

- `__APPLE__` の `tz_os_spawn_now` で `posix_spawnattr_t` を初期化し、`POSIX_SPAWN_CLOEXEC_DEFAULT` を設定して `posix_spawnp` に渡した（`posix_spawnattr_init` のエラー伝播と `posix_spawnattr_destroy` による解放を含む）。これにより、別スレッドで `pipe`・`socket`・`accept`・`kqueue` と `fcntl(FD_CLOEXEC)` の窓にある記述子を含め、`actions` で明示した標準入出力（0, 1, 2）以外の親プロセスの全記述子が子プロセスで自動的に閉じられる。
- 境界条件: Darwin の `posix_spawn_file_actions_adddup2` は `source == target`（親プロセスで 0/1/2 が閉じていて `tz_os_make_pipe` の端点が 0/1/2 自身に割り当てられた場合）に `FD_CLOEXEC` を解除せず、`POSIX_SPAWN_CLOEXEC_DEFAULT` 下でも継承対象にならないことを `darwin-arm64` 実機で確認した。そのため、`__APPLE__` で `source == target` の場合は `posix_spawn_file_actions_addinherit_np` で該当記述子を継承対象に設定する（`tz_os_spawn_stdio`）。

### 検証（`darwin-arm64` 実機）

- `tests/os_runtime.c`（`stage = "spawn"`）に、親プロセスで `FD_CLOEXEC` 未設定の生 `pipe`（作成直後の窓の模擬）と `File.open` ハンドルを保持したまま、親の標準入出力 `{0, 1, 2}` の開閉の全 8 通り（`mask = 0..7`、`source == target` を含む）で `tsuzuri_os_spawn` を呼び出し、子プロセスで開いている記述子が `0, 1, 2` の 3 個のみであり標準入出力の送受信が成立することを検証する検査を追加した。
- `src/runtime/os.c` の修正前は未設定 `pipe` の 2 記述子が子プロセスへ引き継がれて検査が失敗し、修正後は全 8 通りで通過した。
- `sh scripts/check-runtime-includes.sh`、`cargo nextest run --locked --test suite_stdlib os_api`、`node tests/os.mjs target/debug/tsuzuri` が通過した。
