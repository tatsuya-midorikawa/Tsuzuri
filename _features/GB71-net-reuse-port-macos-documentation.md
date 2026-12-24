# GB71: `Net.ListenOptions` の `reuse_port` は macOS でも接続を負荷分散すると文書にあるが、実際は、最後に `bind` した listener がすべての接続を受け取る

| 項目 | 内容 |
| --- | --- |
| ID | GB71 |
| 分類 | 不具合（文書の誤り。実装は変えない） |
| 優先度 | P3（ポートを共有した listener のうち 1 つしか働かないが、接続は失われない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW28](../_perfs/PW28-wave28-p3-specification-reference-explain-and-guide-alignment.md) |
| 関連 | E25 |
| 親 | [PW28](../_perfs/PW28-wave28-p3-specification-reference-explain-and-guide-alignment.md) |
| 状態 | todo |
| 起票 | 2026-12-23（文書の約束を 1 つずつ実行して見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（文書を今の動作に合わせる。違いを文書に書くことは、完了した E25 の計画にあった） |
| 影響 | macOS の native の `Net.bind_with`・`Net.with_listener_with` を `reuse_port = true` で使うプログラム。`-O0`・`-O3`・`--backend fast` で同じ |
| 主な影響ファイル | `std/Net.tz`（`ListenOptions` の doc コメント）, `docs/language/02-io-trap-debug-test.md`。ほかに `tsuzuri-docs` の `net.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）: 2 つの listener が同じポートを共有し、クライアントが 40 回接続してから、それぞれの listener に届いた接続を数えます。

```text
def accepted :: own Net.TcpListener -> IO<i64> = \listener ->
    let mut count = 0
    let mut more = true
    while more do
        let! got = Net.accept listener (Maybe.Some 200)
        match got with
        | Result.Ok _ -> count = count + 1
        | Result.Error _ -> more = false
    IO.pure count

def connect_40 :: own Net.Address -> IO<unit> = \address ->
    for _ in 0 ..< 40 do
        let! client = Net.connect address (Maybe.Some 1000)
        assert (Result.is_ok (ref client))
    IO.pure ()

def main :: unit -> i32 = \() ->
    let options = { Net.default_listen_options() with reuse_port = true }
    let! a = Net.bind_with options (Maybe.get (Net.parse_address "127.0.0.1:0"))
    let first = Result.get a
    let address = Net.local_addr first
    let! b = Net.bind_with options address
    let last = Result.get b
    do! connect_40 address
    let! n1 = accepted first
    let! n2 = accepted last
    do! IO.puts $"first {n1}, last {n2}"
    let! _ = Net.close_listener last
    do! connect_40 address
    let! n1 = accepted first
    do! IO.puts $"after close of the last: first {n1}"
    0
```

- 実際の結果（macOS。3 回とも同じ）: listener を 3 つにしたプログラムでも、最後の 1 つがすべての接続を受け取りました。

```text
$ tsuzuri run Main.tz
first 0, last 40
after close of the last: first 40
```

- 期待する結果と根拠: 次の 2 つの文は、macOS でも接続が listener に分配されると読めます。
  - `std/Net.tz` の `ListenOptions`（316〜318 行）: "whether `SO_REUSEPORT` is enabled on platforms that provide safe kernel load-balancing (Linux and macOS; rejected with `InvalidInput` on Windows and WebAssembly, never falling back to `SO_REUSEADDR`)"
  - `tsuzuri-docs/docs/stdlib/sys/net.md` の「バインド設定と `ListenOptions`」: 「`reuse_port: true` はカーネル負荷分散を提供する Linux と macOS で `SO_REUSEPORT` を有効化し」

- 原因: 上の 2 つの文です。`src/runtime/net.c` の `tz_net_open_impl`（1236〜1237 行）は `SO_REUSEPORT` を設定するだけで、`docs/language/02-io-trap-debug-test.md` の「`reuse_port: true` は Linux・macOS で `SO_REUSEPORT` を有効化し」のとおりに動きます。macOS の `setsockopt(2)` の説明は「enables duplicate address and port bindings」で、同じポートへの重複した `bind` を許すことだけを書き、接続の分配には触れていません。Python の `socket` で同じシステムコールを呼んでも、最後の listener がすべてを受け取ります。

- 見つけ方: 文書の約束を実行して見つけました。モデルには関わりません。Linux では実行していません。Linux が複数の listener に接続を分配することは、`socket(7)` の `SO_REUSEPORT` の説明によります。

## 進め方

1. `std/Net.tz` の `ListenOptions` の doc コメントを、次の内容に直します。
   - Linux と macOS で `SO_REUSEPORT` を有効にする。Windows と WebAssembly は今の説明のまま。
   - Linux は、ポートを共有する listener に新しい接続を分配する。
   - macOS は、同じポートへの `bind` を許すだけで、最後に `bind` した listener が新しい接続をすべて受け取る。その listener を閉じると、残った listener のうち最後に `bind` したものが受け取る。
2. `docs/language/02-io-trap-debug-test.md` の「ネットワーク（Net）」の `reuse_port: true` の文の後に、Linux と macOS の違いを 1 文足し、`node scripts/gen-docs.mjs` を実行します。
3. `tsuzuri-docs/docs/stdlib/sys/net.md` の文を、1 と同じ内容に直します。複数の CPU を使うサーバーは、macOS では 1 つの listener で `accept` し、接続ごとに `tzroutine` を起動するように書きます。

## 受け入れ条件

- [ ] `std/Net.tz` と `tsuzuri-docs` に、macOS の `SO_REUSEPORT` が負荷分散をすると読める文が残っていない（`rg -n "load-balanc" std/Net.tz` と `rg -n "負荷分散" ../tsuzuri-docs/docs/stdlib/sys/net.md` の結果が、Linux についての文だけになる）。
- [ ] 3 つの文書のどれにも、macOS では最後に `bind` した listener が新しい接続をすべて受け取ると書かれている。
- [ ] `node scripts/gen-docs.mjs --check` が通る。`tsuzuri-docs` で、`net.md` を渡した `node scripts/check-docs.mjs` が通る。

## 対象外

- macOS で接続を分配する機能（`SO_REUSEPORT` では分配されないので、ランタイムで作ることになる）。
- 接続の数を数える自動テスト。分配は OS の動作で、CI の OS の版によって変わることがある。
