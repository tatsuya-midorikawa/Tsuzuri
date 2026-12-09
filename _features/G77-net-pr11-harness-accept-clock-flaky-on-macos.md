# G77: `tests/net.mjs` の `runtime` の PR11 計装ハーネスが、手元の darwin-arm64 で `tz_pr11_clock_calls == 0` の assert に不安定に失敗する

| 項目 | 内容 |
| --- | --- |
| ID | G77 |
| 優先度 | P3（CI の `vscode.yml` の `Net sockets and WebAssembly` は `main` で通過している。失敗は手元の darwin-arm64 だけで、`runtime` のブロックがこのハーネスで止まると、その後ろの検査が手元で実行されない） |
| 規模 | S（ハーネスの前提「`tsuzuri_net_open` が戻った時点で `accept` が待たずに成功する」を、時間に依存しない形にする） |
| 依存 | [PR11](../_perfs/_completed/PR11-net-sync-io-fast-path.md) |
| 後続 | – |
| 関連 | [E26](_completed/E26-net-zero-copy-sendfile.md)（実装中に発見）, [G78](G78-net-e25-portable-connect-burst-traps-on-macos.md) |
| 状態 | todo |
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

- [ ] 負荷のある darwin-arm64 で `node tests/net.mjs target/debug/tsuzuri runtime` が 20 回続けて通過する。
- [ ] 即時成功の経路で clock の呼び出しが 0 回であることの検査（PR11 の受け入れ条件）が残っている。

## 対象外

- `src/runtime/net.c` の動作の変更（原因がランタイムにあると分かった場合は、その内容で別に判断する）。
