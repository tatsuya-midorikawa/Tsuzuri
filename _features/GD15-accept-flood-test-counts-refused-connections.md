# GD15: `tests/net_wasm.mjs` の `accept_flood` が、macOS が接続を 1 つでも切ると、コンパイラが正しくても失敗する

| 項目 | 内容 |
| --- | --- |
| ID | GD15 |
| 分類 | 不具合（テスト。OS に切られた接続を、届いたものとして数える） |
| 優先度 | P3（プログラムと JavaScript のグルーは正しい。関係のない変更の CI と手元の検証が、ときどき失敗する） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | E09、GB58、GB72 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（テストを実行して見つけ、別の担当が再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64、Node.js 26.15.1。「進め方」の修正は、テストの複製に当てて、この case だけを実行した） |
| 承認 | 不要（テストだけの変更） |
| 影響 | macOS で実行する `node tests/net_wasm.mjs`。`.github/workflows/vscode.yml` の 324 行も macOS で実行する |
| 主な影響ファイル | `tests/net_wasm.mjs`（`accept_flood` の case） |
| 再現 | 「現状」を参照 |

## 現状

この case は、プログラムが `accept` しないリスナーに 200 個の接続を送り、グルーのキューが 128 個で止まることを確かめます。200 個がリスナーに届いたら、テストがリスナーに `EMFILE` のエラーを起こし、2 つ目のポートに接続してプログラムの待ちを終わらせます。期待する値は、128 × 1000 + `EMFILE`（24）の 128024 です。

- 再現: macOS で `node tests/net_wasm.mjs target/debug/tsuzuri` を実行すると、ときどき失敗します。この case だけにした複製では、5 回のうち 2 回失敗しました。

```text
Net wasm: FAIL accept_flood -O0
+ 128000n
- 128024n
```

- 必ず再現する方法: `accept_flood` の、`ports[0]` に接続する行（427 行）のポートを `clients.length < 10 ? 1 : ports[0]` に変え、最初の 10 個を閉じたポートへ送ります。`-O0` と `-O3` の両方で、同じ失敗になります。
- 期待する結果: OS が接続を切っても、グルーが正しければ 128024 になるはずです。`docs/language/02-io-trap-debug-test.md` は「上限を超える数の接続が同時に届いたときの扱いは OS に従います。macOS は、`connect` と最初の `write` が成功した接続を切ることがあり」と書いています。
- 原因（行番号は HEAD `53d32133` のもの）:
  - 430 行は、`connect` と `error` のどちらでも、クライアントを接続済みとして数えます。失敗したクライアントの代わりは作りません。
  - 434 行は、リスナーに 200 個が届くまで待ちます。1 個でも切られると、20 秒で時間切れになり、435〜440 行の `EMFILE` と 2 つ目の接続が実行されません。プログラムの最初の `accept` は 30 秒で時間切れになり、エラーの番号のない 128000 を返します。
  - 442 行の `flow.catch(() => {})` のために、時間切れの文は表示されません。
  - 423〜424 行のコメントは、40 個ずつなら OS のキューがあふれないと書きますが、macOS では正しくありません。Tsuzuri を使わず、同じ数の接続を Node.js だけで送るプログラムでも、18 回のうち 10 回、200 個のうち 1〜15 個が切られました。10 個ずつに減らしても、20 回のうち 2 回は 2〜6 個が切られたので、まとめる数を減らすだけでは直りません。
- 見つけ方: モデルは使わず、テストを実行して見つけました。付録はありません。

## 進め方

1. 419〜434 行を、リスナーに 200 個が届くまで、足りない数のクライアントを作り直すループに変えます。`everyone` は要らなくなります。200 個を超えて届いても、キューの上限は 128 個なので、期待する値は変わりません。

```js
const flooded = made.servers.at(-2);
flooded.on("connection", socket => queued.push(socket));
// The system may refuse or reset some of them (macOS does), so each round opens a client for every connection that is missing.
const deadline = Date.now() + 20_000;
while (queued.length < 200 && Date.now() < deadline) {
  const connecting = [];
  const missing = Math.min(40, 200 - queued.length);
  for (let index = 0; index < missing; index++) {
    const client = net.connect({ host: "127.0.0.1", port: ports[0] });
    client.on("error", () => {});
    clients.push(client);
    connecting.push(new Promise(resolveConnect => { client.once("connect", resolveConnect); client.once("error", resolveConnect); }));
  }
  await within(Promise.all(connecting), "a batch of clients to connect");
  await pause(10);
}
assert.ok(queued.length >= 200, `the listener saw ${queued.length} of 200 connections`);
```

2. 445〜446 行の順を変え、`call("accept_flood")` の結果を変数に入れ、`await flow` の後で比べます。接続が足りなかったときに、値の違いではなく、1 の `assert.ok` の文が表示されます。

この修正を当てた複製は、そのままでも、最初の 10 個を閉じたポートへ送っても、`-O0` と `-O3` で通りました。すべてを閉じたポートへ送ると、`the listener saw 0 of 200 connections` で失敗しました。

## 受け入れ条件

- [ ] 「必ず再現する方法」の変更を、直したテストの同じ行に一時的に入れても、`accept_flood` が `-O0` と `-O3` で通る。
- [ ] すべてのクライアントを閉じたポートへ送る一時的な変更では、`the listener saw 0 of 200 connections` で失敗する。
- [ ] macOS で `node tests/net_wasm.mjs target/debug/tsuzuri` を 5 回続けて実行し、`accept_flood` が 1 回も失敗しない。
- [ ] 期待する値が、128024（Linux と Windows では、128000 にその OS の `EMFILE` を足した値）のままである。

## 対象外

- グルー（キューの上限と `EMFILE` の扱い）とプログラム（`tests/fixtures/net_wasm/Main.tz`）の変更。どちらも正しい。
- GB58 と GB72 の受け入れ条件にある、この case についての注意。このチケットを先にマージすれば、要らなくなる。
