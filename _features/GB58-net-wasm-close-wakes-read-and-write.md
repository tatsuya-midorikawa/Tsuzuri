# GB58: wasm32（Node.js）で、ほかの `tzroutine` がソケットを閉じると、待っている `Net.read` は「相手の送信終了」を返し、待っている `Net.write` は終わらない

| 項目 | 内容 |
| --- | --- |
| ID | GB58 |
| 分類 | 不具合（誤った結果と、終わらない待機。Node.js のグルーの、閉じたハンドルの扱い） |
| 優先度 | P2（途中で切った受信を、最後まで受け取ったものと区別できない。書き込みは、時間制限が `None` で相手が読まなければ、いつまでも待つ。`--wasm-feature net` のビルドだけで起きる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | E09・E22・E23・E25 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（グルーの Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64、Node.js 26.15。「進め方」1 と 2 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様のとおりにする。native と同じ結果になる） |
| 影響 | `--wasm-feature net` の wasm32（`-O0`〜`-O3`）。A: TCP と Unix ソケットの `read`・`read_ctx`。B: `write`・`write_slice`・`write_vectored` と、それぞれの `_ctx`。native は正しい |
| 主な影響ファイル | `src/runtime/bindings-net.mjs`（`read`、`readCtx`、`write`、`writeCtx`、`writeVectored`、`writeVectoredCtx`）, `tests/net_wasm.mjs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
// `run 0` は読み取り、`run 1` は書き込みで待ち、別の tzroutine が同じソケットを閉じる
export def run :: i64 -> string = \call ->
    let! bound = Net.bind (Maybe.get (Net.parse_address "127.0.0.1:0"))
    let listener = Result.get bound
    let! connected = Net.connect (Net.local_addr listener) (Maybe.Some 2000)
    let _client = Result.get connected // 何も送らず、何も読まない
    let! accepted = Net.accept listener (Maybe.Some 2000)
    let server = Result.get accepted
    tzroutine {
        Time.sleep (300 * Time.millisecond())
        let! _ = Net.close server
        ()
    }
    if call == 0 then
        let! got = Net.read server 64 Maybe.None
        match got with
        | Result.Ok bytes -> $"read: Ok, {bytes.length} bytes"
        | Result.Error e -> $"read: Error, code {e.code}"
    else
        let! sent = Net.write server (Array.init 8000000 (\_ -> 1uy)) Maybe.None
        match sent with
        | Result.Ok _ -> "write: Ok"
        | Result.Error e -> $"write: Error, code {e.code}"
```

`run.mjs`（Node.js 24 以降）:

```js
import { readFileSync } from "node:fs";
import { load } from "./out.mjs";
const { exports } = await load(readFileSync("out.wasm"));
for (const call of [0n, 1n]) {
  const late = new Promise(resolve => setTimeout(resolve, 5000, "no answer after 5 s"));
  console.log(await Promise.race([exports.run(call), late]));
}
process.exit();
```

- 実際の結果: `-O0` と `-O3` で同じです。

```text
$ tsuzuri build Main.tz --target wasm32 --wasm-feature jspi --wasm-feature net -o out.wasm
$ tsuzuri build Main.tz --target wasm32 --wasm-feature jspi --wasm-feature net --emit bindings-js -o out.mjs
$ node run.mjs
read: Ok, 0 bytes
no answer after 5 s
```

- 期待する結果と根拠: `read: Error, code 9` と `write: Error, code 9`（`EBADF`）になるはずです。`main` から `run 0` と `run 1` を呼ぶ native のプログラムは、この 2 行を出します。
  - `docs/language/02-io-trap-debug-test.md` の「ネットワーク（Net）」: 「待機中の呼び出しは、別のスレッドや tzroutine の `close` で起床して `InvalidInput`（`EBADF`）を返します。期限の無い待機（`None`）も `close` で終わります。」
  - 同じ節: 「`read` は 1 回の受信で得た分だけを返し、空の配列は相手の送信終了です。」
  - 同じ節の「wasm32（Node.js）」は native との違いを列挙しています。書き込みの期限が送信を取り消さないことと、`close` が受け取ったデータを送り終えてから閉じることは書かれていますが、上の 2 つは書かれていません。

- 原因（行番号は HEAD `53d32133` のもの）: `src/runtime/bindings-net.mjs` の `close`（622〜654 行）は、ハンドルを表から消し、`entry.readShut = true` にし、`notify(entry)` で `entry.waiters` の待機を起こします。
  - A. `read`（533〜548 行）と `readCtx`（696〜715 行）は、起きた後に、まず `readNow` を呼び、その後で「ハンドルがまだ開いているか」を調べます。`takeStream` は `readShut` のソケットに空の配列を返すので（310 行）、ハンドルの検査まで進みません。`readInto` と `readIntoCtx` は、先にハンドルを調べるので正しく動きます。
  - B. 4 つの書き込みの関数（601〜620 行、744〜771 行、793〜808 行、810〜834 行）は、`socket.write` のコールバックと、時間制限か `Context` だけを待ちます。`entry.waiters` に入らないので、`notify(entry)` が届きません。`close` が呼ぶ `socket.end` も同じデータの送信を待つので、コールバックも来ません。時間制限が `Some` なら、`close` の時点ではなく期限まで待ち、`EBADF` ではなく `ETIMEDOUT` を返します。

- 見つけ方: グルーの待機と、仕様から書いた規則を Lean 4 で書き、データの到着・相手の終了・リセット・`close`・`shutdown`・取り消し・時間切れの列（長さ 6 まで）をすべて比べました。`read` は 937,924 通りのうち、`None` で 58,068 通り、時間制限ありで 47,271 通り、`Context` で 38,268 通りが違い、どれも `EBADF` の代わりに送信終了を返す違いです。`read_into` は 0 通りです。書き込みは 19,531 通りのうち、`None` で 2,667 通り、時間制限と `Context` でそれぞれ 543 通りが、`close` の後も待ち続けます。原因は処理の順序だけで説明できるので、モデルの付録は付けていません。

## 進め方

1. `read` と `readCtx` のループで、`if (find(handle, kind) !== entry) return BAD_HANDLE;` を `readNow` の前に移します。閉じる前に届いていて、まだ読まれていないデータは渡さなくなります。`readInto` と同じ動作です。

2. 4 つの書き込みの関数の、`entry.error` の検査から後の部分を、共通の関数 `writeStream(entry, handle, bytes, timeout, ctxPtr)` にまとめます。
   - 待つものに「ハンドルが閉じられた」を足します。`entry.waiters` に、`find(handle, 0) !== entry` のときだけ `BAD_HANDLE` で終わる関数を入れます。`notify` はデータの到着や `drain` でも呼ばれるので、条件の検査が必要です。
   - 終わったら、その関数・タイマー・`Context` の待機をすべて外し、`release(entry)` を呼びます。

   Node.js が受け取ったデータは、書き込みがエラーで終わった後も、相手が読めば最後まで送られます。修正を当てたグルーで、8,000,000 バイトがすべて相手に届くことを確かめました。文書にある `close` の動作（「受け取ったデータを送り終えてから閉じ」）のとおりなので、変えません。

3. `tests/net_wasm.mjs` に case を足します。`read`・`read_ctx`・`write_slice`・`write_slice_ctx`・`write_vectored`・`write_vectored_ctx` と、それぞれの `_unix` を、時間制限が `None` の形と `Some` の形で待たせ、別の `tzroutine` で閉じます。答えは `within` で待ち、`EBADF` であることを確かめます。

4. 仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

## 受け入れ条件

- [ ] 上の手順が、`-O0` と `-O3` で `read: Error, code 9` と `write: Error, code 9` を出す。
- [ ] 手順 3 のすべての形が、`close` の後に `EBADF` の `Error` を返す（修正前のグルーでは、読み取りは `Ok` の 0 バイトを返す。書き込みは、時間制限が `None` と `Context` の形では答えを返さず、`Some` の形では期限に `ETIMEDOUT` を返す）。
- [ ] `Net.read` が、相手の送信終了と、自分の `Net.shutdown server Net.Read` の後では、今と同じく `Ok` の 0 バイトを返す。
- [ ] 時間切れになった `write` と、取り消した `write_ctx` の結果が変わらない。
- [ ] `node tests/net_wasm.mjs target/debug/tsuzuri` が、足した case を含めて通る（`accept_flood` は、修正前のコンパイラでも macOS で失敗することがある。macOS が 200 件の接続の一部を切ると、200 件を待つこの case が時間切れになるためである。この case だけが失敗したときは、修正前のコンパイラでも失敗することを確かめる）。

## 対象外

- `Net.shutdown` の後の、待っている `write`。約束が文書に書かれていない。
- UDP の `send_to`。Node.js のコールバックは、相手が受け取らなくても呼ばれる。
