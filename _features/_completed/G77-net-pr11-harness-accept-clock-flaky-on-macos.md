# G77: `tests/net.mjs` の `runtime` の PR11 計装ハーネスが、手元の darwin-arm64 で `tz_pr11_clock_calls == 0` の assert に不安定に失敗する

| 項目 | 内容 |
| --- | --- |
| ID | G77 |
| 優先度 | P3（CI の `vscode.yml` の `Net sockets and WebAssembly` は `main` で通過している。失敗は手元の darwin-arm64 だけで、`runtime` のブロックがこのハーネスで止まると、その後ろの検査が手元で実行されない） |
| 規模 | S（ハーネスの前提「`tsuzuri_net_open` が戻った時点で `accept` が待たずに成功する」を、時間に依存しない形にする） |
| 依存 | [PR11](../../_perfs/_completed/PR11-net-sync-io-fast-path.md) |
| 後続 | – |
| 関連 | [E26](E26-net-zero-copy-sendfile.md)（実装中に発見）, [G78](../G78-net-e25-portable-connect-burst-traps-on-macos.md) |
| 状態 | done（2026-12-10。仮説を計装で確定し、ハーネスが計数の前に listener の記述子の読み取り可能を期限なしの `poll` で待つ形にした。末尾の「調査と実装（2026-12-10）」） |
| 起票 | 2026-12-10（E26 の検証で `node tests/net.mjs target/debug/tsuzuri runtime` が、E26 の検査の後の既存のハーネスで失敗した。E26 を含まない `main` の `ecdb1cb9` の checkout でも再現したので、分離して起票） |
| 承認 | 不要（テストだけの修正。ランタイムの動作は変えない） |
| 主な影響ファイル | `tests/net.mjs` |

## 現状

- 再現: darwin-arm64（macOS 27.2、10 コア）で `node tests/net.mjs target/debug/tsuzuri runtime`。`main` の `ecdb1cb9` の checkout と、E26 のブランチの両方で失敗した。

```text
AssertionError [ERR_ASSERTION]: …/tsuzuri-net-lLEMR4/net-pr11-plain
Assertion failed: (atomic_load(&tz_pr11_clock_calls) == 0), function main, file net-pr11-harness.c, line 97.
```

- 2026-12-09 の 4 回の実行はすべて失敗したが、失敗する build は決まっていない。2 回は `net-pr11-plain` で、1 回は `net-pr11-plain` が通って `net-pr11-address-undefined`（ASan + UBSan の build）で失敗した（残る 1 回は、失敗した build を記録していない）。
- 4 回とも、ほかの worktree のビルドとテストが同じ機械で動いていた（load average は 60 以上）。負荷のない状態での再現は確かめていない。
- 失敗する assert は、`tests/net.mjs` の PR11 の計装ハーネス（`tz_net_now` の呼び出しを数える `tz_pr11_clock_calls`）の最初の検査で、コメントの前提は「3-way handshake は `tsuzuri_net_open` が戻る前に終わっているので、`accept` は待たずに成功する（lock 1 回、clock 0 回）」である。`accept` が 1 回目に `EAGAIN` を返して待機に入ると、期限の計算で `tz_net_now` が呼ばれ、この前提が崩れる。原因がこれであることは確かめていない（仮説）。
- CI は `vscode.yml` の `Net sockets and WebAssembly` が全ホストで `runtime` を実行し、`main` の最新（`07d283a0`、run 48300689994）は成功している。

## 進め方

1. 負荷のない状態と負荷のある状態で `runtime` を繰り返し、失敗の頻度と、失敗した build（plain・sanitizer）を記録する。
2. 失敗時に `accept` が待機に入っているか（`EAGAIN` の回数）を計装で確かめ、仮説を確定する。
3. 仮説どおりなら、計数の前に「接続が accept のキューに入った」ことを待つ（listener が読み取り可能になるまで `poll` する、など）形にし、即時成功の経路の計数（clock 0 回）は保つ。時間の余裕を足すだけの修正は採らない。

## 受け入れ条件

- [x] 負荷のある darwin-arm64 で `node tests/net.mjs target/debug/tsuzuri runtime` が 20 回続けて通過する（load average 25〜106 で 20 回。同じ時間帯の修正前は 10 回中 10 回失敗）。
- [x] 即時成功の経路で clock の呼び出しが 0 回であることの検査（PR11 の受け入れ条件）が残っている（`accept` の直後の `tz_pr11_clock_calls == 0` と `tz_pr11_lock_calls == 1` は変えていない）。

## 対象外

- `src/runtime/net.c` の動作の変更（原因がランタイムにあると分かった場合は、その内容で別に判断する）。

## 調査と実装（2026-12-10）

### 原因（仮説の確定）

- 計装: ハーネスが使う計装済みの `net.c` の `tz_net_accept_impl` に、`accept` が `EAGAIN` を返した回数の計数を足し、「`connect`（`tsuzuri_net_open` の op 0）→ 計数のリセット → `tsuzuri_net_accept`」だけを繰り返すプログラムで、clock の呼び出しと並べて数えた（darwin-arm64、macOS 27.2、10 コア、load average 17〜22）。
  - 1 プロセスで 500 回: `accept` が `EAGAIN` を返した回が 331、clock の呼び出しが 0 でなかった回が 331、両方が起きた回が 331（完全に一致）。
  - プロセスを 300 回起動して各 1 回（ハーネスの最初の検査と同じ条件）: 300 回中 222 回で、`EAGAIN` と clock の呼び出しが両方起きた。
- つまり、loopback の `connect` が戻った時点（クライアント側の handshake の完了）では、接続はまだ listener の accept のキューに入っていないことがある。その `accept` は `EAGAIN` を受けて待機に入り、期限の計算で `tz_net_now` を 1 回呼ぶ（PR11 の設計どおりの動作で、ランタイムの誤りではない）。ハーネスのコメントの前提「3-way handshake は `tsuzuri_net_open` が戻る前に終わっているので、`accept` は待たずに成功する」が誤りだった。
- 頻度: 修正前の `node tests/net.mjs target/debug/tsuzuri runtime` は、load average 30〜65 で 10 回中 10 回、同じ assert（`net-pr11-plain` の `tz_pr11_clock_calls == 0`）で失敗した。負荷のない状態は、ほかの worktree の作業が続いていたので測っていない（load average 17 が今回の最小）。

### 修正

- `tests/net.mjs` の PR11 のハーネスに `tz_wait_acceptable` を足した。計数をリセットする前に、listener の記述子が読み取り可能になる（接続が accept のキューに入る）まで、期限なしの `poll`（Windows は `WSAPoll`）で待つ。待つ時間に上限を置かないので、時間の余裕には依存しない。
- 記述子はハンドルからは見えないので、計装済みの `net.c` の末尾に、ハンドルから記述子を返す `tz_pr11_descriptor`（`tz_net_find` の結果を返すだけ）を足した。`src/runtime/net.c` は変えていない。
- 即時成功の経路の検査（`accept` の後の clock 0 回・lock 1 回）はそのまま残る。待った後の `accept` は 1 回目の `accept(2)` で成功するので、この検査は「キューにある接続の `accept` は時計を読まない」を、時間に依存せずに確かめる。

### 検証

- 修正後: `node scripts/slot.mjs -- node tests/net.mjs target/debug/tsuzuri runtime` を 20 回続けて実行し、20 回とも通過した（plain と ASan + UBSan。load average 25〜106。ほかのレーンの `cargo` のビルドとテストが同じ機械で動いていた）。
- Windows の分岐（`WSAPoll`）は手元でコンパイルできない。`vscode.yml` の `Net sockets and WebAssembly`（Windows）で確認する。
