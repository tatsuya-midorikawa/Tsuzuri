# GB08: 128 KiB のスタックで動く `tzroutine` が溢れた状態で `Net.read` を呼ぶと、エラーにならずに、受信したデータがほかの `tzroutine` のスタックに書き込まれる

| 項目 | 内容 |
| --- | --- |
| ID | GB08 |
| 分類 | 不具合（メモリ安全性。ランタイムの `tzroutine` のスタックのガードが、C の関数の frame より小さい） |
| 優先度 | P1（`extern` のない安全なコードが、既定の設定で、ほかの `tzroutine` のローカル変数を黙って書き換える。起きるのは、`Net.read` の上で約 80 KiB のスタックを使い、しかも見積もりが約 26 KiB 以下になるときだけなので、P0 にはしない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 関連 | PM13・TZ02・TZ08 |
| 親 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 状態 | done |
| 起票 | 2026-12-23（実行で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（スタックが溢れたらトラップで終わるという、文書の約束のとおりにする） |
| 影響 | `tzroutine` の中で `Net.read`・`Net.read_ctx`・`Net.recv_from` を呼ぶ native のプログラム。macOS arm64 の `-O0`・`-O3`・`tsuzuri test` で確かめた。Linux は同じコードを使うが、確かめていない。Windows の `tzroutine` は OS のファイバーのスタックを使い、この割り当てを通らない（確かめていない）。WebAssembly には関係しない |
| 主な影響ファイル | `src/runtime/tzroutine.c`（`tzr_init`）, `src/llvm_tzroutine_stack.rs`（`bounded_runtime_helper_bytes` のコメント）, `tests/tzroutine_runtime.c`, `tests/tzroutine_runtime.mjs`, `docs/architecture/05-llvm-wasm-and-abi.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）: `keeper` は自分の配列を 9 で埋めて待ち、9 でなくなった要素を数えます。`layer1` は別の `tzroutine` で 1 回だけ受信します。2 つの `tzroutine` は、配列を共有しません。

```text
// 21,600 バイトの表を使う計算。`-O3` では、下の 4 つの関数のそれぞれにインライン展開される
def digest :: i64 -> i64 = \seed ->
    let mut table: [i64; 2700] = FixedArray.init (\i -> i * seed % 1009)
    let mut at = seed % 2700
    for _ in 0 ..< 3000 do
        table[at] = table[at] + 1
        at = (at * 7 + table[at]) % 2700
    table[at]

@inline(never)
def layer4 :: Net.TcpStream -> i64 -> i64 = \stream seed ->
    let key = digest (seed + 4)
    let! request = Net.read stream 64 None
    key + (Result.get request).length

@inline(never)
def layer3 :: Net.TcpStream -> i64 -> i64 = \stream seed -> layer4 stream (digest (seed + 3)) + 1

@inline(never)
def layer2 :: Net.TcpStream -> i64 -> i64 = \stream seed -> layer3 stream (digest (seed + 2)) + 1

@inline(never)
def layer1 :: Net.TcpStream -> i64 -> i64 = \stream seed -> layer2 stream (digest (seed + 1)) + 1

// 自分の配列を 9 で埋めて合図を待ち、9 でなくなった要素を数える
def keeper :: ref Channel<unit> -> i64 = \signal ->
    let mut notes: [ubyte; 12000] = FixedArray.init (\_ -> 9uy)
    let _ = Channel.recv signal
    let mut changed = 0
    for i in 0 ..< 12000 do
        if notes[i] != 9uy then changed = changed + 1
    notes[0] = 9uy
    changed

def main :: unit -> i32 = \() ->
    let! bound = Net.bind (Maybe.get (Net.parse_address (ref "127.0.0.1:0")))
    let listener = Result.get bound
    let! connected = Net.connect (Net.local_addr listener) None
    let client = Result.get connected
    let! accepted = Net.accept listener None
    let server = Result.get accepted
    let signals: Channel<unit> = Channel.make 1
    let results: Channel<i64> = Channel.make 2
    let signal = Channel.share (ref signals)
    let changed = Channel.share (ref results)
    let answer = Channel.share (ref results)
    tzroutine { Channel.send (ref changed) (keeper (ref signal)) }
    tzroutine { Channel.send (ref answer) (layer1 server 1) }
    Time.sleep (20 * Time.millisecond())
    let! _ = Net.write client [65uy, 66uy, 67uy, 68uy] None
    let _ = Channel.recv (ref results)
    Channel.send (ref signals) ()
    do! IO.puts $"changed {Maybe.or (-1) (Channel.recv (ref results))}"
    0
```

- 実際の結果: 既定の `-O3` で、`keeper` の配列が約 1,000 要素書き換わり、正常終了します。変わる数は実行ごとに違います（8 回の実行で 1001〜1051）。

```text
$ tsuzuri build Main.tz -o main && ./main; echo $?
changed 1003
0
$ TSUZURI_TZROUTINE_STACK_KIB=1024 ./main
changed 0
```

- 期待する結果と根拠: `changed 0` か、スタックが足りないなら `trap: stack overflow` です。
  - `docs/architecture/05-llvm-wasm-and-abi.md` の「`tzroutine` の静的コールグラフスタック上限解析とサイズクラス別スタックプール（PM13）」: 「各スロット下端のハードウェアガードページ（`PROT_NONE`）を初回切り出し時の 1 回だけ設定して `tsuzuri_tz_stack_guard_hit`（`E2005`）で保護します」
  - PM13 の要件: 「必ず下端にハードウェアガード領域を設け、万一の超過時はメモリ破壊ではなく確実にスタック枯渇トラップ（`E2005`）として捕捉する」

- 原因（行番号は HEAD `53d32133` のもの）: 次の 2 つが重なって起きます。

1. **見積もりが小さい。** 受信する `tzroutine` の要求は 114,552 バイト（`Net.read` の 70 KiB と余裕の 32 KiB を含む）なので、128 KiB のスタックが選ばれます。実際には、`digest` がインライン展開された `layer1`〜`layer4` の frame だけで 86,704 バイトあり、`Net.read` の分が入りません。見積もりの誤りは、GB09 と GB07 で直します。
2. **溢れがガードで止まらない。** このチケットで直すのは、こちらです。`Net.read` の受信のバッファは、C の関数 `tz_net_receive_stream`（`src/runtime/net.c` の 1573 行）の `unsigned char stack[65536]` です。Clang は、約 64 KiB の frame を `sp` から 1 回の引き算で確保し、途中のページに触れません。`tzr_init`（`src/runtime/tzroutine.c` の 1875〜1876 行）は、48 KiB と 128 KiB のスタックのガードを 16 KiB にします。128 KiB のスタックは 2 MiB のスラブから隣り合わせに切り出されるので、`sp` はガードを飛び越えて、下にあるほかの `tzroutine` のスタックの中に入ります。

1098〜1101 行のコメントは「a frame touches the guard instead of jumping over it」と書いていますが、スタックプローブ（`"probe-stack"`）が付くのは、コンパイラが作る IR の関数だけです。C のランタイムには付きません。`-fstack-clash-protection` を付けても、Apple 向けの Clang は `argument unused` の警告を出して無視します。

既定の 1 MiB のスタックのガードは 128 KiB なので、同じことは起きません。`docs/architecture/03-frontend-and-types.md` の「tzroutine のランタイム（TZ01）」も、ガードの大きさを「下端の 128 KiB が `PROT_NONE` のガード（`MAX_FRAME_BYTES` の 64 KiB より大きい）」と説明しています。PM13 が小さいスタックを足したときに、この条件が外れました。

frame が 16 KiB を超え、128 KiB のスタックで動く C の関数は次のとおりです。48 KiB のスタックでは動きません（見積もりに足す大きさと余裕 32 KiB の合計が 48 KiB を超えるため）。

| C の関数 | 呼ぶ API | frame | 見積もりに足す大きさ |
| --- | --- | --- | --- |
| `tz_net_receive_stream` | `Net.read`・`Net.read_ctx` | 65,744（`-O0`）。`-O2` と `-O3` では、次の行の関数と一緒に `tz_net_read_impl`（1609 行）に展開されて 65,968 | 70 KiB |
| `tz_net_receive_datagram`（1531 行） | `Net.recv_from` | 65,904（`-O0`） | 70 KiB |
| `tz_net_file_send`（2116 行） | `Net.send_file` | 16,624（`-O0`）、16,688（`-O2` と `-O3`） | 20 KiB |

- 同じ原因のほかの形: 上の `layer4` の `Net.read` を `Net.recv_from` に替えて UDP で受信する 4 段の関数（既定の `-O3`。5 回とも正常終了し、受信した 4 バイトがほかの `tzroutine` の配列の中にあった）、`[ubyte; 3400]` を `if` で選んでから `Net.read_ctx` を呼ぶ関数（`-O0`。10 回のうち 8 回が、SIGABRT か SIGBUS で何も表示せずに終わった）。1 の修正を当てると、どちらも 3 回とも `trap: stack overflow` になる。隣のスタックが使われていなければ、書き込みは次の利用者が上書きするまで残ります。
- 回避方法: `TSUZURI_TZROUTINE_STACK_KIB=1024` を付けて実行します。
- 見つけ方: スタックの見積もりのモデルが示した「見積もりより大きい frame」を、C の関数の上で実行して見つけました。ガードと frame の大きさはモデルに入っていないので、付録はありません。

## 進め方

1. `src/runtime/tzroutine.c` の `tzr_init` で、128 KiB のスタックのガードを既定のスタックと同じ 128 KiB にします（1876 行）。

   ```c
   tzr_sched.class_guard[TZR_CLASS_MEDIUM] = default_guard;
   ```

   直した後の規則は「1 つの frame が、プローブなしで飛び越えられる大きさより、ガードを大きくする」です。C の関数が呼べる大きさは、128 KiB のスタックでは 70 KiB 以下、48 KiB のスタックでは 16 KiB 未満です。この条件を `class_guard` の設定の行にコメントで書き、`src/llvm_tzroutine_stack.rs` の `bounded_runtime_helper_bytes` にも、「16 KiB 未満の frame だけが 48 KiB のスタックで動く」と書きます。1098〜1101 行のコメントは、プローブがあるのは生成コードだけだと直します。

   1 つのスロットは 144 KiB から 256 KiB に、1 つのスラブに入る数は 14 本から 8 本になります（`tzr_use_slab` の下限の 8 本を満たす）。増えるのは予約したアドレス空間だけです。128 KiB のスタックで待つ `tzroutine` を 5,000 個起動するプログラムの最大 RSS は、修正の前後とも約 250 MB でした。

   採らない案は次の 2 つです。
   - C のランタイムをプローブ付きでコンパイルする: 上のとおり、Apple 向けの Clang ではできません。
   - 受信のバッファをヒープに置く: 受信のたびに確保と解放が増えます。

2. 回帰テストを足します。見積もりの誤りが直ると、上の `Main.tz` はガードに届かなくなるので、C の単体テストで確かめます。`tests/tzroutine_runtime.c` に次を足し、`main` で `child-medium-jump` のときに `medium_jump_body` を呼びます。`tests/tzroutine_runtime.mjs` で、`child-small-overflow` と同じく `guarded` の実行ファイルが SIGABRT で終わり、標準エラーに `trap: stack overflow` を出すことを確かめます。

   ```c
   static unsigned char *volatile frame_address; /* keeps LLVM from splitting the arrays */
   static TZR_NOINLINE void unprobed_frame(void) {
       unsigned char buffer[64 * 1024];
       frame_address = buffer;
       frame_address[0] = 1;
   }
   static void medium_waiter(void *env) { int64_t v; (void)tsuzuri_tz_chan_recv(env, &v, 1); }
   static void medium_jump_routine(void *env) {
       unsigned char used[120 * 1024];
       frame_address = used;
       for (size_t i = sizeof used; i > 0; i -= 4096) frame_address[i - 1] = 1;
       unprobed_frame();
       tsuzuri_tz_chan_close(env);
   }
   static void medium_jump_body(void) {
       tzr_chan *c = chan_make(8, 0);
       void *scope = tsuzuri_tz_scope_enter();
       tsuzuri_tz_spawn_sized(medium_waiter, c, 128 * 1024);
       tsuzuri_tz_spawn_sized(medium_jump_routine, c, 128 * 1024);
       join(scope);
   }
   ```

   HEAD `53d32133` では、3 回ともスタックの溢れに気付かず、`main` の最後まで進んで終了コード 0 で終わりました（標準出力に `all passed`）。修正後は、3 回とも `trap: stack overflow`、終了コード 134 です。既存の `stack_size` と `tiered_stacks` は、P が 1 個でも 4 個でも通りました。`tests/tzroutine.mjs` は、見積もりの 2 つの修正と合わせた版で通りました。`tests/tzroutine_runtime.mjs` の全体は、負荷の高いマシンで 400 秒を過ぎたので打ち切りました。そこまでに失敗はありませんが、最後までは確かめていません。

3. `docs/architecture/05-llvm-wasm-and-abi.md` の PM13 の節の「Class 1」（ガード 16 KiB、合計 144 KiB）と「1 スラブ 14 本」を、128 KiB・256 KiB・8 本に直し、1 の規則を書いて、`node scripts/gen-docs.mjs` を実行します。`src/runtime/tzroutine.c` の 965〜967 行のコメントも直します。言語仕様と `tsuzuri-docs` は変えません。

## 受け入れ条件

- [x] `node tests/tzroutine_runtime.mjs` に足した `child-medium-jump` が、SIGABRT で終わり、標準エラーに `trap: stack overflow` の行を出す。
- [x] `Main.tz` を既定の設定でビルドして 5 回実行すると、どれも `changed 0` を出力するか、`trap: stack overflow` で終わる。`changed` の値が 0 以外になる実行はない（見積もりの誤りが残っている間は、トラップになる）。
- [x] `TSUZURI_TZROUTINE_STACK_KIB=1024` では、`Main.tz` が今と同じ `changed 0` を出力する。
- [x] `node tests/tzroutine_runtime.mjs` の `tiered_stacks`・`stack_size` と、`node tests/tzroutine.mjs target/debug/tsuzuri`（10,000 個の `tzroutine` のテストを含む）が通る（`tests/tzroutine.mjs` は直後の GB09 コミットと同一のランタイムで実行して確認）。

## 対象外

- 見積もりが実際の frame より小さくなる 2 つの誤り（GB09、GB07）。どちらが先でもよい。`src/llvm_tzroutine_stack.rs` で変えるのは、このチケットではコメントだけである。
- `extern` の C の関数が、1 つの frame で 128 KiB を超えて確保する場合。`extern` を呼ぶ `tzroutine` は 1 MiB のスタックで動くが、ガードは同じ 128 KiB である。
- `src/runtime/numeric.c` の `tz_rat_approx_big`。`-O0` の実行ファイル（macOS arm64）では frame が 131,952 バイトあり、128 KiB のガードより 880 バイト大きい。最初の書き込みはガードに当たるので、上限の前後の 76 通りの深さで試した範囲では、どれも `trap: stack overflow` で終わった。

## 実装と検証（2026-12-25）

- 実装:
  - `src/runtime/tzroutine.c`: `tzr_init` で `tzr_sched.class_guard[TZR_CLASS_MEDIUM] = default_guard;`（128 KiB）に変更し、スロット／スラブのコメント（256 KiB スロット・8 スロット／2 MiB スラブ）と、`tzr_stack_map` のスタックプローブ前提コメントを更新。
  - `src/llvm_tzroutine_stack.rs`: `bounded_runtime_helper_bytes` のコメントに、Class 0（16 KiB ガード）で呼べるのは 16 KiB 未満の C フレームだけである制約を明記。
  - `tests/tzroutine_runtime.c`・`tests/tzroutine_runtime.mjs`: `child-medium-jump` を追加。`gb08_waiter_started` で待機 G が先に slot 0 へ配置されたことを保証してから slot 1 の G が 120 KiB 消費後に未プローブ 64 KiB C フレームを呼び出す形にし、`_exit(0)` で回帰時に即終了するよう整理。`guarded` ビルドで SIGABRT + `trap: stack overflow` を検証。
  - `docs/architecture/05-llvm-wasm-and-abi.md`: Class 1 のガード 128 KiB・スロット 256 KiB・1 スラブ 8 本と、プローブなし C フレームとの不変条件を追記（`docs/architecture.md` の再生成はバッチ統合時に実施）。
- 検証（macOS arm64）:
  - 修正前再現: Homebrew LLVM `clang-23`（`___chkstk_darwin` なし）で `child-medium-jump` がガードを飛び越えて終了コード `0` を確認（Apple Clang `/usr/bin/clang` は `___chkstk_darwin` を出すため修正前からトラップ）。
  - 修正後: Homebrew LLVM `clang-23` で `child-medium-jump` が 3/3 回 `rc=134`・`trap: stack overflow`。
  - `sh scripts/check-runtime-includes.sh`: `runtime includes are tracked: 72 files`。
  - `node scripts/slot.mjs -- node tests/tzroutine_runtime.mjs`: `tzroutine runtime: 1216 runs passed`（`child-medium-jump`・`tiered_stacks`・`stack_size` を含む）。
  - `Main.tz`（`-O3` 既定）: 5/5 回 `rc=134`・`trap: stack overflow`、`TSUZURI_TZROUTINE_STACK_KIB=1024` で `changed 0`。
  - `cargo fmt --all -- --check`: 通過。
- `tsuzuri-docs`: 更新不要（文書どおりのスタックオーバーフロー捕捉への修正）。
