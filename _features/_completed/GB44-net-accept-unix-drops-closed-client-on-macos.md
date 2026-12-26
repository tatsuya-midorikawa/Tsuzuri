# GB44: macOS で、Unix ソケットのクライアントが書き込んですぐ閉じると、`Net.accept_unix` がその接続を届いたデータごと捨て、次の接続を待ち続ける

| 項目 | 内容 |
| --- | --- |
| ID | GB44 |
| 分類 | 不具合（データの消失。`accept` の後の `setsockopt` の失敗を、切れた接続とみなす判断の誤り） |
| 優先度 | P1（接続し、1 回書いて閉じるだけのクライアントのデータが、クライアントにもサーバーにもエラーが出ないまま消える。待っているサーバーでも、100 件のうち 0〜1 件しか届かなかった。macOS の Unix ソケットだけで起きるので、P0 にはしない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 関連 | E09・E23 |
| 親 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 状態 | done |
| 起票 | 2026-12-23（`accept` のループの Lean 4 のモデルと実行で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 と 2 の修正とテストは、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様のとおりに接続を返す修正で、文書の約束を変えない） |
| 影響 | macOS の native の `Net.accept_unix`・`accept_unix_ctx`・`with_unix_accepted`。`-O0`・`-O3`・`--backend fast` のどれでも同じ（原因はランタイムの C にある）。Linux と Windows には、原因の `setsockopt` の呼び出しがない（ソースで確かめた。実行はしていない） |
| 主な影響ファイル | `src/runtime/net.c`（`tz_net_prepare`、`tz_net_accept_impl`、`tz_net_accept_unix_impl`）, `tests/net_runtime.c`, `tests/net.mjs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）: クライアントが 5 バイトを書いて閉じた後で、サーバーが `accept` します。

```text
def main :: unit -> i32 = \() ->
    let! bound = Net.bind_unix "once.sock"
    let listener = Result.get bound
    let! sent = Net.with_unix_connection "once.sock" (Maybe.Some 1000) (\client -> Net.write_unix client "hello"B (Maybe.Some 1000))
    do! IO.puts $"client sent: {Result.is_ok (ref (Result.get sent))}"
    let! got = Net.with_unix_accepted listener (Maybe.Some 500) (\server -> Net.read_unix server 64 (Maybe.Some 500))
    match got with
    | Result.Ok (Result.Ok bytes) -> do! IO.puts $"server read: {bytes.length} bytes"
    | Result.Ok (Result.Error e) -> do! IO.puts $"read failed: {Net.error_kind e}"
    | Result.Error e -> do! IO.puts $"accept failed: {Net.error_kind e}"
    0
```

- 実際の結果: 既定・`-O0`・`-O3`・`--backend fast` のどれでも、クライアントの書き込みは成功し、サーバーは時間切れになります。時間制限が `Maybe.None` なら、次の接続が来るまで待ち続けます。

```text
$ rm -f once.sock; tsuzuri run Main.tz
client sent: true
accept failed: TimedOut
```

- 期待する結果と根拠: 2 行目は `server read: 5 bytes` になるはずです。
  - `docs/language/02-io-trap-debug-test.md` の「ネットワーク（Net）」: 「`accept` は、相手が `accept` の前に切った接続（`ECONNABORTED`。Windows は `WSAECONNRESET`）をエラーにせず、次の接続を返します。」飛ばしてよいのは、OS が `ECONNABORTED` を返した接続だけです。この例では、OS の `accept` は接続を返し、データも読めます。
  - `std/Net.tz` の `accept_unix`: "Accepts an incoming connection from `listener` within `timeout`."
  - 同じ手順の TCP（`Net.with_connection` と `Net.with_accepted`）は 5 バイトを読みます。同じ手順を Python の `socket` で書いたサーバーは、macOS の Unix ソケットでも `b'hello'` を読みます。

- 原因（行番号は HEAD `53d32133` のもの）:

1. macOS では、OS の `accept` が返した記述子に、`tz_net_prepare`（`src/runtime/net.c` の 1061〜1083 行）が `SO_NOSIGPIPE` を設定します（1079 行）。
2. macOS の `setsockopt` は、送信も受信もできなくなったソケットで `EINVAL` になります。Unix ソケットは、相手が正常に閉じただけでこの状態になります。TCP は、相手が RST で切ったときだけなります。
3. `tz_net_accept_unix_impl` は、`EINVAL` を「切れた接続」とみなし、記述子を閉じて次の `accept` へ進みます（1445〜1451 行）。未読のデータも、ここで捨てられます。

この判断は `tz_net_accept_impl`（1391〜1399 行）と同じで、そこのコメントは「macOS refuses a socket option (EINVAL) on a connection that the peer has already reset」と説明しています。TCP では正しい説明ですが、Unix ソケットでは誤りです。

この `setsockopt` は、失敗しても問題がありません。listener には `tz_net_create` が `SO_NOSIGPIPE` を設定済みで、macOS は `accept` したソケットにその設定を引き継ぎます。C のプログラムで、`accept` の直後の状態を確かめた結果は次のとおりです。

| 接続 | `getsockopt(SO_NOSIGPIPE)` | `setsockopt(SO_NOSIGPIPE)` | `read` | その後の `write` |
| --- | --- | --- | --- | --- |
| Unix、相手が書いて閉じた | 有効 | `EINVAL` | 5 バイト | `EPIPE`（`SIGPIPE` は起きない） |
| TCP、相手が書いて閉じた | 有効 | 成功 | 5 バイト | 成功 |
| TCP、相手が書いて RST で切った | 有効 | `EINVAL` | 5 バイト | `EPIPE`（`SIGPIPE` は起きない） |

- 同じ原因のほかの形:
  - サーバーが先に `accept` で待っていても起きます。次のプログラムで 100 件のうち届いたのは、3 回の実行で 0 件・1 件・0 件でした（件数は実行ごとに変わります）。クライアントが、`accept` と `setsockopt` の間か、それより前に閉じ終わるからです。

```text
def main :: unit -> i32 = \() ->
    let! bound = Net.bind_unix "log.sock"
    let listener = Result.get bound
    let count: Channel<i64> = Channel.make 1
    let out = Channel.share count
    tzroutine {
        let mut received = 0
        let mut running = true
        while running do
            let! got = Net.with_unix_accepted listener (Maybe.Some 1000) (\server -> Net.read_unix server 64 (Maybe.Some 1000))
            match got with
            | Result.Ok _ -> received = received + 1
            | Result.Error _ -> running = false
        Channel.send out received
    }
    for _ in 0 ..< 100 do
        let! sent = Net.with_unix_connection "log.sock" (Maybe.Some 1000) (\client -> Net.write_unix client "hello"B (Maybe.Some 1000))
        assert (Result.is_ok (ref (Result.get sent)))
    do! IO.puts $"received {Maybe.get (Channel.recv count)} of 100"
    0
```

  - `Net.accept_unix_ctx` も、同じ手順で `TimedOut` になります。
  - TCP でも、相手が書いてから RST で切った接続は、macOS では届いた 5 バイトごと捨てられます。仕様は「切った接続」を飛ばしてよいとしているので、これだけなら不具合ではありません。

- 見つけ方: `accept` のループを Lean 4 で書き、OS の答え 6 種類（接続、書いて閉じた接続、`ECONNABORTED`、`EINTR`、`EAGAIN`、`EMFILE`）の長さ 0〜5 の列 9,331 通りで、OS が渡した接続がすべて返るかを調べました。macOS の `setsockopt` の手順があると 5,425 通りで接続が失われ、最短は「書いて閉じた接続が 1 つ」です。この手順を除くと 0 通りです。最小のモデルと、直した規則の証明は、[GB44-appendix-model.md](GB44-appendix-model.md) にあります。

## 進め方

1. `src/runtime/net.c` を次のように変えます。
   - `tz_net_prepare`: `setsockopt(SO_NOSIGPIPE)` が失敗したら、`getsockopt` で同じオプションを読みます。有効なら成功とし、無効か読めなければ、元の `errno` で失敗にします。

```text
    if (setsockopt(descriptor, SOL_SOCKET, SO_NOSIGPIPE, &enable, sizeof enable) != 0) {
        int error = errno;
        int enabled = 0;
        socklen_t size = sizeof enabled;
        if (getsockopt(descriptor, SOL_SOCKET, SO_NOSIGPIPE, &enabled, &size) != 0 || enabled == 0) {
            errno = error;
            return -1;
        }
    }
```

   - `tz_net_accept_impl` と `tz_net_accept_unix_impl`: `error != TZ_NET_E_INVAL &&` の条件（1395 行・1447 行）と、1393〜1394 行のコメントを消します。`tz_net_prepare` の `EINVAL` を、接続を黙って捨てる理由にしないためです。

   `accept` したソケットへの設定を省く案は採りません。設定の引き継ぎは OS の動作に頼るもので、引き継がない OS では `SIGPIPE` でプロセスが終わるからです。上の形なら、有効なことを毎回確かめられます。`setsockopt` が成功する接続では、システムコールの数も今と同じです。

   macOS の TCP でも、RST で切れた接続が `accept` から返るようになります。届いたデータが読め、書き込みは `ConnectionReset` の `Error` です（修正を当てたランタイムで確かめました）。`tests/net_runtime.c` の `test_accept_reset` と、`tests/net.mjs` の `accept_reset` のプログラムは、切れた接続が返る場合も受け入れるように書かれています。

2. 回帰テストを足します。
   - `tests/net_runtime.c`: 接続し、`tsuzuri_net_write_vectored` で 1 バイト書き、閉じてから `tsuzuri_net_accept_unix` を呼ぶ関数。接続が返り、`tsuzuri_net_read_into` が 1、次に 0 を返し、返った接続への書き込みが `SIGPIPE` を起こさずに `EPIPE` で失敗することを確かめる。
   - 同じファイルの 688 行の `static int refuse_sendfile;` に `__attribute__((unused))` を付ける。macOS では代入だけされる変数なので、LLVM 23 の clang は `-Wunused-but-set-global` の警告を出し、`-Werror` を付ける `runtime` の block は、修正前からコンパイルできない（Apple clang 21 では通る）。
   - `test_accept_reset` のコメント（277〜278 行）の「macOS drops it or refuses an option on it」を、直した後の動作に合わせる。
   - `tests/net.mjs` の `portable`（`process.platform !== "win32"` のとき）: 上の 2 つのプログラム。

3. 仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

4. 1 と 2 を当てた複製で、`tests/net.mjs` の `runtime`（AddressSanitizer と UndefinedBehaviorSanitizer を含む）・`portable`（`accept_reset` を含む）・`sockets`・`tzroutine` が macOS で通ることを確かめました。足した C のテストは、修正前の `net.c` では `accept` の時間切れで失敗します。Linux の `tz_net_prepare` は、`accept` したソケットで失敗することがないので、動作は変わりません。Windows では、`ioctlsocket` が `WSAEINVAL` で失敗したときだけ、接続を捨てずに `Error` を返すようになります（この失敗が起きる条件は見つけていません）。

## 受け入れ条件

- [x] macOS で、`Main.tz` が既定・`-O0`・`-O3`・`--backend fast` のどれでも `client sent: true` と `server read: 5 bytes` を出す。
- [x] macOS で、2 つ目のプログラムが 3 回続けて `received 100 of 100` を出す。
- [x] macOS で、`Net.accept_unix_ctx`（500 ms の `Context.with_timeout`）が、書いて閉じた接続を返し、5 バイトを読める。
- [x] 手順 2 の C のテストが、修正前の `net.c` では macOS で失敗し、修正後は通る（LLVM 23 の clang でもコンパイルできる。ローカルの clang で `tests/net_runtime.c` の plain / ASan+UBSan が通過）。
- [x] `node tests/net.mjs target/debug/tsuzuri runtime` と `node tests/net.mjs target/debug/tsuzuri portable` が通る（`accept_reset` と、相手が切れたソケットへの書き込みが `ConnectionReset` になる既存の case を含む）。

## 実装と検証（2026-12-25）

- 実装した内容:
  - `src/runtime/net.c`: `tz_net_prepare` で `setsockopt(SO_NOSIGPIPE)` が失敗したら `getsockopt(SO_NOSIGPIPE)` を読み、有効なら成功とし、無効または読み取り失敗時のみ元の `errno` で失敗を返す。
  - `src/runtime/net.c`: `tz_net_accept_impl` と `tz_net_accept_unix_impl` から `error != TZ_NET_E_INVAL &&` と旧コメントを削除し、`tz_net_prepare` の `EINVAL` で接続を黙って捨てないようにした。
  - `tests/net_runtime.c`: `test_accept_unix_closed_client` を追加し、`refuse_sendfile` に `__attribute__((unused))` を付与し、`test_accept_reset` のコメントを修正後の動作へ合わせた。
  - `tests/net.mjs`: `portable` 節の非 Windows 経路に `once/Main.tz`（再現プログラム 1）と `burst/Main.tz`（再現プログラム 2、3 回反復）を追加した。
- 変更前再現（HEAD `6a84cf85`、macOS arm64）:
  - 再現プログラム 1: `client sent: true` / `accept failed: TimedOut`。
  - 再現プログラム 2: `received 0 of 100`。
- 変更後検証（macOS arm64）:
  - 再現プログラム 1（既定・`-O0`・`-O3`・`--backend fast`）: 全 4 条件とも `client sent: true` / `server read: 5 bytes`。
  - 再現プログラム 2（3 回連続）: 3/3 で `received 100 of 100`。
  - `Net.accept_unix_ctx`（500 ms `Context.with_timeout`）: `client sent: true` / `server read: 5 bytes`。
  - `sh scripts/check-runtime-includes.sh`: `runtime includes are tracked: 73 files`。
  - `node tests/net.mjs target/debug/tsuzuri runtime`: 通過（plain + ASan/UBSan）。
  - `node tests/net.mjs target/debug/tsuzuri portable`: 通過（GD02・GB44・`accept_reset`・E24・E26 を含む）。
- `tsuzuri-docs` 同期: 不要（既存の `docs/language/02-io-trap-debug-test.md` の記載どおり）。
- 変更したファイル: `src/runtime/net.c`, `tests/net_runtime.c`, `tests/net.mjs`, `_features/_completed/GB44-net-accept-unix-drops-closed-client-on-macos.md`。

## 対象外

- `backlog` を超える数の接続が同時に届いたときに、macOS が接続を切る動作。仕様に「OS に従います」と書かれている。
- wasm32（Node.js）の `accept_unix`。`src/runtime/net.c` を使わない。
