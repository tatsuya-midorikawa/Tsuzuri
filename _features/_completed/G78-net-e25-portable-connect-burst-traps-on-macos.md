# G78: `tests/net.mjs` の `portable` の `e25-portable`（512 接続のバースト）が、手元の darwin-arm64 で signal による終了になる

| 項目 | 内容 |
| --- | --- |
| ID | G78 |
| 優先度 | P3（CI の `vscode.yml` の `Net sockets and WebAssembly` は `main` で通過している。失敗は手元の darwin-arm64 だけで、`portable` のブロックがここで止まると、その後ろの検査（E24 の `BufIo` など）が手元で実行されない） |
| 規模 | S（失敗の原因の特定と、検査の前提の修正） |
| 依存 | [E25](E25-net-listen-options-keepalive-and-context-cancel.md) |
| 後続 | – |
| 関連 | [E26](E26-net-zero-copy-sendfile.md)（実装中に発見）, [G77](G77-net-pr11-harness-accept-clock-flaky-on-macos.md) |
| 状態 | done（2026-12-10。原因は、macOS が backlog を `kern.ipc.somaxconn`（128）に切り詰め、あふれた接続を `connect` と `write` の成功の後に切ること。ランタイムの誤りではない。検査を「全クライアントが listener の応答を受け取るまで」に変えた。末尾の「調査と実装（2026-12-10）」） |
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

- [x] 失敗の原因（トラップした `assert` と、その理由）を、このチケットに記録している（「調査と実装（2026-12-10）」）。
- [x] 負荷のある darwin-arm64 で `node tests/net.mjs target/debug/tsuzuri portable` が 20 回続けて通過する（load average 33〜166 で 20 回。同じ時間帯の修正前は 5 回中 5 回失敗）。

## 対象外

- 接続数の上限そのものの変更（`ulimit`・`kern.ipc.somaxconn` を検査の側で書き換えること）。

## 調査と実装（2026-12-10）

### 原因

- トラップしたのは `assert` ではなく、受け付けのループの `let s = Result.get s_res`（`Net.accept listener (Maybe.Some 15000)` の結果の取り出し）である。debugger で止めると、停止位置は `tz.builtin.unreachable.Net.TcpStream`（`Result<Net.TcpStream, _>` の `Result.get` のトラップ）で、プログラムは開始から約 15.9 秒で終わる。つまり、listener に届いた接続が 512 本に満たず、最後の `accept` が 15 秒の期限で `TimedOut`（`ETIMEDOUT` = 60）を返していた。
- 計測（darwin-arm64、macOS 27.2、10 コア、`kern.ipc.somaxconn` = 128、load average 27〜39）: 検査の 1 段目を、結果を数えて出力する形に変えたプログラムで確かめた。
  - 512 本のクライアントは、すべて `connect` に成功し、すべて `write` に成功した（`connect` の失敗 0、`write` の失敗 0）。一方、listener が `accept` できたのは 512 本のうち 268〜467 本（13 回の実行）だった。
  - `accept` の時間切れの直後に、待たない `accept`（`Maybe.Some 0`）を失敗するまで繰り返しても、キューに残っていた接続は 0 本だった。netpoller の起床の取りこぼしではなく、接続そのものが OS の側で失われている。
  - 同時接続の数を変えると、64・100・128・160・200 本は全部 `accept` でき、256 本は 213 本、512 本は上のとおりだった。backlog 2048 の指定が `kern.ipc.somaxconn` の 128 に切り詰められている（未完了の接続を含めてその 1.5 倍程度まで）ことと合う。
  - `src/runtime/net.c` の `tz_net_listen_socket` は、指定の 2048 をそのまま `listen` に渡している（コードの読解）。ランタイムの誤りではない。
- クライアントが listener の応答を待つ形にすると、失われた接続のクライアントは、`connect` と `write` の成功の後の読み取りで `ECONNRESET`（54）を受けた（2 回の実行で 275 本と 307 本）。さらに、そのうちの一部（1 回の実行で 3 本、別の実行で 76 本）は、クライアントがリセットを受けた後で、listener の `accept` に届き、クライアントが書いた 1 byte も読めた。listener の側で数えても、クライアントの側で `connect` の成功を数えても、「全部が届いた」ことは確かめられない。
- CI（`vscode.yml` の `Net sockets and WebAssembly`）で通過しているのは、runner のコアが少なく、512 本の `connect` が同時に進む度合いが低いためと見られる（確かめていない）。
- 修正前の頻度: 単体のプログラムで 5 回中 5 回、`node tests/net.mjs target/debug/tsuzuri portable` で 5 回中 5 回（load average 34〜70）失敗した。負荷のない状態は、ほかの worktree の作業が続いていたので測っていない。

### 修正（`tests/net.mjs` の `e25-portable` の 1 段目）

- クライアントは、`connect`・1 byte の `write` の後、listener の応答（1 byte）を読めた時点で完了とする。接続が失われた（`Net.error_kind` が `ConnectionReset`・`ConnectionRefused`）か、応答の前に閉じられたか、呼び出しの期限が過ぎた（`TimedOut`）ときは、つなぎ直す。それ以外のエラーは、エラー番号を `Debug.print` で出してトラップする。
- listener は、「応答を受け取ったクライアントの数が 512 になるまで」受け付けと応答を続ける。listener の側の数は使わない（上のとおり、リセットされた接続の一部も `accept` に届くので）。`accept` の期限（100 ms）は、クライアントの数を見直す間隔で、過ぎても次の `accept` に進むだけである。届いた byte が 42 であること、応答が 7 であること、最後に完了の数が 512 であることを確かめる。
- どの期限も、過ぎたときに行うのは再試行だけで、合否を決めない（時間の余裕を足す修正ではない）。`ulimit`・`kern.ipc.somaxconn` は変えていない。
- 委任で決定: チケットの例（再試行を数える、段階的に張る）のうち、再試行の形を採った。段階的に張る形は「512 本の同時接続」という検査の内容を変え、`kern.ipc.somaxconn` が 100 前後より小さい環境ではやはり失敗するため。再試行の数は、OS の設定で変わる値で合否に使えないので、数えていない。

### 文書

- `docs/language/02-io-trap-debug-test.md`（統合時に `docs/language.md`）の `bind_with` の段落に、`backlog` が OS の上限（macOS は `kern.ipc.somaxconn`、Linux は `net.core.somaxconn`）に切り詰められること、macOS では上限を超えた同時接続が `connect` と最初の `write` の成功の後に切られうること、接続の成立は相手の応答で確かめることを足した。`Tsuzuri-Reference` の `docs/stdlib/sys/net.md` にも同じ内容を足した。

### 検証

- 修正後の単体のプログラム: load average 130 で 8 回続けて通過（各 1 秒以内）。
- `node scripts/slot.mjs -- node tests/net.mjs target/debug/tsuzuri portable` を 20 回続けて実行し、20 回とも通過した（`-O0` と `-O3`。load average 33〜166）。
- Linux と Windows は、backlog の上限が大きく（Linux の `net.core.somaxconn` の既定は 4096、Windows は `SOMAXCONN_HINT`）、つなぎ直しは起きない見込みである。`vscode.yml` の `Net sockets and WebAssembly` で確認する。
