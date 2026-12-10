# G78: `tests/net.mjs` の `portable` の `e25-portable`（512 接続のバースト）が、手元の darwin-arm64 で signal による終了になる

| 項目 | 内容 |
| --- | --- |
| ID | G78 |
| 優先度 | P3（CI の `vscode.yml` の `Net sockets and WebAssembly` は `main` で通過している。失敗は手元の darwin-arm64 だけで、`portable` のブロックがここで止まると、その後ろの検査（E24 の `BufIo` など）が手元で実行されない） |
| 規模 | S（失敗の原因の特定と、検査の前提の修正） |
| 依存 | [E25](_completed/E25-net-listen-options-keepalive-and-context-cancel.md) |
| 後続 | – |
| 関連 | [E26](_completed/E26-net-zero-copy-sendfile.md)（実装中に発見）, [G77](_completed/G77-net-pr11-harness-accept-clock-flaky-on-macos.md) |
| 状態 | todo |
| 起票 | 2026-12-10（E26 の検証で `node tests/net.mjs target/debug/tsuzuri portable` が、E26 の検査の後の既存の `e25-portable` で失敗した。E26 を含まない `main` の `ecdb1cb9` の checkout でも再現したので、分離して起票） |
| 承認 | 不要（原因がテストの前提にある場合。ランタイムの不具合と分かった場合は、その内容で判断する） |
| 主な影響ファイル | `tests/net.mjs` |

## 現状

- 再現: darwin-arm64（macOS 27.2、10 コア、`ulimit -n` は 1048576）で `node tests/net.mjs target/debug/tsuzuri portable`。`main` の `ecdb1cb9` の checkout と、E26 のブランチの両方で失敗した。

```text
AssertionError [ERR_ASSERTION]: /bin/sh -c ulimit -n 4096 2>/dev/null || ulimit -n "$(ulimit -Hn)" 2>/dev/null || true; exec "$1" posix -- …/e25-portable/program-O0
null !== 0
```

- `e25-portable/program-O0` は終了コードを持たずに終わる（signal による終了）。標準出力と標準エラーは空である。プログラムの中の `assert` のトラップと見られるが、どの `assert` かは確かめていない。
- プログラムの最初の検査は「backlog 2048 の listener への 512 本の同時 `connect`」で、`ok_count == 512` と受信の合計を `assert` する。macOS の `kern.ipc.somaxconn` の既定は 128 で、`listen` の backlog はその値に切り詰められる。受け付けが追いつかないと、接続の一部が失敗か時間切れになりうる（仮説。確かめていない）。
- 2026-12-09 の 4 回の実行はすべて失敗した。どれも、ほかの worktree のビルドとテストが同じ機械で動いていた（load average は 60 以上）。負荷のない状態での再現は確かめていない。
- CI は `vscode.yml` の `Net sockets and WebAssembly` が全ホストで `portable` を実行し、`main` の最新（`07d283a0`、run 48300689994）は成功している。

## 進め方

1. 負荷のない状態と負荷のある状態で `e25-portable` を繰り返し、失敗の頻度と、トラップした `assert` の位置（`tsuzuri run` のトラップの報告か、debugger）を記録する。
2. 原因が backlog の切り詰め（`kern.ipc.somaxconn`）と負荷の組み合わせなら、検査を「512 本がすべて成功する」まで時間に依存せずに確かめる形（失敗した `connect` の再試行を数える、接続を段階的に張る、など）にする。`Net.bind_with` の backlog の意味（OS の上限で切り詰められる）が文書に無ければ、`docs/language.md` の該当の段落に足す。
3. 原因がランタイム（E25 の `backlog` の設定、netpoller の起床）にあった場合は、修正と回帰テストをこのチケットで行う。

## 受け入れ条件

- [ ] 失敗の原因（トラップした `assert` と、その理由）を、このチケットに記録している。
- [ ] 負荷のある darwin-arm64 で `node tests/net.mjs target/debug/tsuzuri portable` が 20 回続けて通過する。

## 対象外

- 接続数の上限そのものの変更（`ulimit`・`kern.ipc.somaxconn` を検査の側で書き換えること）。
