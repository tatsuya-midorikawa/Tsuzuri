# GB72: wasm32（Node.js）で、`Net.set_keepalive` が 1 秒未満の時間を設定せずに `Ok` を返し、`Net.bind_unix` と `Net.close_unix_listener` の結果も文書と違う

| 項目 | 内容 |
| --- | --- |
| ID | GB72 |
| 分類 | 不具合（文書と違う結果。Node.js のグルーの 3 件） |
| 優先度 | P3（A は、切れた相手に気付くのが 1 秒後でなく 2 時間後になるが、1 秒未満か秒の端数がある値だけで起きる。B はエラーの種類だけ、C はソケットファイルが残るかどうかだけの違い。どれも `--wasm-feature net` のビルドだけで起きる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | E23・E25 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（native と wasm32 の結果を比べる実行で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64、Node.js 26.15。「進め方」1 と 2 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 要承認: D1（`close_unix_listener` がソケットファイルを消すことを、wasm32 の違いとして文書に書くか、消さないようにするか）。A と B は、文書のとおりにするだけなので不要 |
| 影響 | `--wasm-feature net` の wasm32 の `Net.set_keepalive`・`Net.bind_unix`（`bind_unix_with`・`with_unix_listener` を含む）・`Net.close_unix_listener`。native は文書のとおりに動く |
| 主な影響ファイル | `src/runtime/bindings-net.mjs`（`option`、`openUnixImpl`）, `src/runtime/bindings-net-host.mjs`, `tests/net_wasm.mjs`, `std/Net.tz`（doc コメント）, `docs/language/02-io-trap-debug-test.md`。ほかに `tsuzuri-docs` の `net.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）: 空のディレクトリに置いて実行します。

```text
def name :: own Result<Net.UnixListener, Os.Error> -> string
fn name bound =
    match bound with
    | Result.Ok _ -> "Ok"
    | Result.Error e ->
        match e.kind with
        | Os.NotFound -> "NotFound"
        | Os.PermissionDenied -> "PermissionDenied"
        | Os.AlreadyExists -> "AlreadyExists"
        | _ -> $"code {e.code}"

// A. 開始時間を 500・1500・5000 ミリ秒にした接続を 4 秒の間、開いておく
export def keepalive :: i64 -> string = \_ ->
    let! bound = Net.bind (Maybe.get (Net.parse_address "127.0.0.1:0"))
    let listener = Result.get bound
    let mut text = "A:"
    for ms in [500, 1500, 5000] do
        let! connected = Net.connect (Net.local_addr listener) (Maybe.Some 2000)
        let client = Result.get connected
        let! set = Net.set_keepalive client (Maybe.Some ms)
        text = text + $" {ms} on port {Net.port (Net.stream_local_addr client)} is_ok {Result.is_ok (ref set)};"
    let _ = Channel.recv (Time.after (4 * Time.second()))
    text

// B と C. 空のディレクトリで実行する
export def unix :: i64 -> string = \_ ->
    let! missing = Net.bind_unix "missing/s.sock"
    let! bound = Net.bind_unix "s.sock"
    let! _ = Net.close_unix_listener (Result.get bound)
    let! again = Net.bind_unix "s.sock"
    $"B: {name missing}; C: {name again}"
```

`run.mjs`（Node.js 24 以降）:

```js
import { readFileSync } from "node:fs";
import { load } from "./out.mjs";
const { exports } = await load(readFileSync("out.wasm"));
console.log(await exports.unix(0n));
console.log(await exports.keepalive(0n));
process.exit();
```

- 実行の手順（macOS）: `lsof` は、OS が持っている keep-alive の開始時間をミリ秒で示します。値は数十ミリ秒大きいことがあるので、下の表では端数を省きました。

```text
$ tsuzuri build Main.tz --target wasm32 --wasm-feature jspi --wasm-feature net -o out.wasm
$ tsuzuri build Main.tz --target wasm32 --wasm-feature jspi --wasm-feature net --emit bindings-js -o out.mjs
$ node run.mjs & sleep 2; lsof -nP -a -p $! -i TCP -T fs | grep KEEPALIVE; wait
```

- 結果: native は、`main` から `unix 0` と `keepalive 0` を呼んだ結果です。wasm32 の B と C は `-O0` と `-O3` で同じです。

| 呼び出し | native（文書のとおり） | wasm32 |
| --- | --- | --- |
| A. `set_keepalive client (Maybe.Some 500)` | `Ok`、`KEEPALIVE=1000` | `Ok`、`KEEPALIVE=7200000`（OS の既定の 2 時間） |
| A. `Maybe.Some 1500` | `Ok`、`KEEPALIVE=2000` | `Ok`、`KEEPALIVE=1000` |
| A. `Maybe.Some 5000` | `Ok`、`KEEPALIVE=5000` | `Ok`、`KEEPALIVE=5000` |
| B. ないディレクトリへの `bind_unix` | `NotFound` | `PermissionDenied` |
| C. `close_unix_listener` の後の、同じパスへの `bind_unix` | `AlreadyExists`（ファイルが残っている） | `Ok`（ファイルが消えている） |

- 期待する結果と根拠: `docs/language/02-io-trap-debug-test.md` の「ネットワーク（Net）」は次のように書いています。同じ節の「wasm32（Node.js）」にある native との違いの一覧に、この 3 件はありません。
  - A: 「`Some idle_ms` は `1..=2147483647` ミリ秒を有効値とし、Linux `TCP_KEEPIDLE`・macOS `TCP_KEEPALIVE` では秒単位へ切り上げ」
  - B: 「不在パスは `NotFound`」
  - C: 「クローズ後も残存するソケットファイルの削除は利用者の `File.rm` に委ねます」。`std/Net.tz` の `UnixListener` も "Closing the listener does not unlink the socket file on disk" と書いています。

- 原因（行番号は HEAD `53d32133` の `src/runtime/bindings-net.mjs` のもの）:
  - A: `option` は、ミリ秒の値をそのまま `socket.setKeepAlive` に渡します（996 行）。Node.js は 1000 で割って切り捨てるので、500 は 0 秒になります。0 秒の設定は `EINVAL` で失敗しますが、Node.js はこのエラーを捨てます。`SO_KEEPALIVE` だけが有効になり、時間は OS の既定のままです。native の `src/runtime/net.c` は `(value + 999) / 1000` で切り上げています。
  - B: Node.js が使う libuv は、`bind` の `ENOENT` を `EACCES` に置き換えます。`openUnixImpl` は、その番号をそのまま返します（923 行）。
  - C: Node.js の `server.close()` は、`listen` に渡したパスのファイルを消します（176 行と 635 行）。消すかどうかはパスだけで決まるので、別のプロセスが同じパスに新しいソケットを作っていると、そのファイルを消します。古いサーバーが閉じる前に、新しいサーバーが同じパスで待ち始めた実行では、その後のクライアントの接続が `ENOENT` で失敗しました（native の古いサーバーでは成功します）。

- 見つけ方: 同じプログラムを native と wasm32 で実行し、結果を比べて見つけました。モデルには関わりません。

## 決定事項

- **D1**（既定案）: C は、動作を変えずに、wasm32 の違いとして文書に書く。
  - `--wasm-feature net` のプログラムは `File` を使えない（`File.rm` を呼ぶと `E2000`。`--wasm-host wasi` とも併用できない）。ファイルを残すと、そのプログラムは同じパスで待ち直せなくなり、消す方法もない。
  - 採らない案: 別の名前で `listen` し、`fs.linkSync` で本来のパスに置いてから、別の名前を消す。閉じてもファイルが残ることは macOS で確かめた。native と同じ結果になるが、上の理由で使いにくくなり、別の名前もパスの長さの上限（macOS は 103 バイト）に収める必要がある。

## 進め方

1. A: `option` で、秒に切り上げた値を渡します。上限は `net.c` と同じ（macOS は 2,147,483 秒、ほかは 32,767 秒）にします。上限を超える値を Linux が拒否し、Node.js がそのエラーも捨てることは【推定】で、確かめていません。

```js
const limit = os.platform() === "darwin" ? 2147483 : 32767;
entry.socket.setKeepAlive(true, Math.min(Math.ceil(Number(value) / 1000), limit) * 1000);
```

2. B: `openUnixImpl` の `listen` が `EACCES` で失敗したら、パスのディレクトリを `fs.statSync` で調べ、`ENOENT` なら `ENOENT` を返します。ほかの場合は、今と同じく `EACCES` を返します。ディレクトリの部分がないパスは `.` を調べます。`node:fs` は、`src/runtime/bindings-net-host.mjs` の `NODE_NET` と、`src/runtime/bindings-net.mjs` の 11 行の分割代入に足します。修正を当てたグルーは、ないディレクトリ・2 段以上ないパス・リンク先のないシンボリックリンクで `NotFound`、権限のないディレクトリで `PermissionDenied`、ディレクトリの位置に普通のファイルがあるパスで `NotFound`、既にあるファイルで `AlreadyExists` を返し、どれも native と同じでした。

3. C（D1）: 次の文書に、wasm32（Node.js）では `close_unix_listener` と `with_unix_listener` がソケットファイルを消すことと、そのパスに別のプロセスが作ったファイルも消すことを書きます。
   - `std/Net.tz` の `UnixListener`（312〜313 行）と `close_unix_listener`（1195 行）の doc コメント
   - `docs/language/02-io-trap-debug-test.md` の「wasm32（Node.js）」の、native との違いの一覧（`node scripts/gen-docs.mjs` を実行する）
   - `tsuzuri-docs/docs/stdlib/sys/net.md` の「ソケットファイルの削除」と、`Net.close_unix_listener` の行

4. `tests/net_wasm.mjs` に case を足します。
   - A: `net.Socket.prototype.setKeepAlive` を記録する関数で包み、`500`・`1500`・`5000` のときに渡る値が 1000・2000・5000 であることを確かめる（`lsof` を使わず、どの OS でも同じ結果になる）。
   - B と C（`process.platform !== "win32"` のとき）: 一時ディレクトリで `unix` を呼ぶ。

## 受け入れ条件

- [ ] macOS で、上の手順の wasm32 の `KEEPALIVE` が、`500`・`1500`・`5000` に対して 1000・2000・5000（差は 100 未満）になる。
- [ ] wasm32 の `unix` が `B: NotFound; C: Ok` を返す。native の結果は変わらない。
- [ ] wasm32 で、書き込みの権限がないディレクトリへの `bind_unix` は、今と同じく `PermissionDenied` になる。
- [ ] 手順 3 の 3 つの文書に、wasm32 の違いが書かれている。`node scripts/gen-docs.mjs --check` が通る。
- [ ] `node tests/net_wasm.mjs target/debug/tsuzuri` が、足した case を含めて通る（`accept_flood` は、修正前のコンパイラでも macOS で失敗することがある。macOS が 200 件の接続の一部を切ると、200 件を待つこの case が時間切れになるためである。この case だけが失敗したときは、修正前のコンパイラでも失敗することを確かめる）。

## 対象外

- 待っている `read` と `write` を `close` が起こすときの結果（GB58）。同じファイルを変えるので、1 つずつマージする。
- 文書に約束がない、ほかの違い（2 回目の `shutdown` の `Write` など）。
