# GD28: tzroutine の中で Objective-C のオブジェクトを手放すと、`-dealloc` から呼ばれたコールバックがスレッドの固定なしに待ち、ホストの autorelease したオブジェクトが先に解放されるか、プロセスが異常終了する

| 項目 | 内容 |
| --- | --- |
| ID | GD28 |
| 分類 | 不具合（メモリ安全性。ホストの frame を持つ tzroutine が OS スレッドを手放す） |
| 優先度 | P1（オブジェクトの解放が Block を呼ぶのは、`NSData` の `deallocator:` など Cocoa の普通の形。コールバックが yield か待機をするか、10 ms 以上走ってプリエンプトされると、ホストの解放済みメモリの読み出しか SIGABRT になる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW16](../../_perfs/_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) |
| 関連 | M10・TZ08・TZ10・M04・M23 |
| 親 | [PW16](../../_perfs/_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（文書が約束している固定を、オブジェクトの解放でも守る修正） |
| 影響 | tzroutine（`tzroutine { … }`・`Routine.scope`・`Parallel.*` のワーカー）の中で、`extern class sync` の値、`ObjC.Exception`、`ObjC.Block`、それらを持つレコード・ユニオン・`Vec`・チャネルを解放するプログラム。macOS の `-O0` と `-O3`。`main` のスレッドでの解放と、COM の `Release` は影響を受けない |
| 主な影響ファイル | `src/runtime/tzroutine.c`（`tsuzuri_tz_callback_enter`・`tsuzuri_tz_callback_exit`）, `tests/tzroutine_runtime.c`, `tests/tzroutine_runtime.mjs`, `tests/objc_pools.mjs`, `tests/objc_pools_host.m`, `tests/objc/pools/Main.tz`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

### 再現プログラム

ホスト（`host.m`。`clang -fno-objc-arc -c host.m -o host.o` でコンパイルします）は、`-dealloc` で通知の Block を呼ぶクラスです:

```objc
#import <Foundation/Foundation.h>

@interface Probe : NSObject { @public BOOL *freed; }
@end
@implementation Probe
- (void)dealloc { *freed = YES; [super dealloc]; }
@end

@interface Notifier : NSObject { void (^note)(void); BOOL pool; }
@end
@implementation Notifier
+ (instancetype)newWithNote:(void (^)(void))block pool:(BOOL)pool {
    Notifier *it = [self new];
    it->note = [block copy];
    it->pool = pool;
    return it;
}
- (void)fire {
    if (pool) { @autoreleasepool { note(); } return; }
    BOOL *freed = calloc(1, sizeof(BOOL));    // -fire が戻った後の -dealloc も書くので、スタックには置かない
    Probe *probe = [[Probe new] autorelease]; // この呼び出しを囲む pool が pop されるまで生きる
    probe->freed = freed;
    note();
    puts(*freed ? "probe: freed" : "probe: alive");
}
- (void)dealloc { [self fire]; [note release]; [super dealloc]; }
@end
```

`Main.tz` は、同じ `-fire` を、メッセージと、オブジェクトの解放の 2 通りで呼びます:

```text
@trusted
extern class NSObject : ObjC.Object
@trusted
extern class sync Notifier : NSObject {
    class "newWithNote:pool:" make :: ref ObjC.Block<(unit -> unit)> -> bool -> Self
    fire :: unit -> unit
}

def on_note :: i64 -> unit = \_token -> Routine.yield ()

def drop_now :: own Notifier -> unit = \_object -> ()

def main :: Array<string> -> i32 = \_args ->
    tzroutine {
        let block = ObjC.block on_note 0
        let object = Notifier.make (ref block) false
        Notifier.fire (ref object)
        drop_now object
    }
    0
```

### 実際の結果

`tsuzuri run Main.tz --link host.o --framework Foundation` を、`-O0` と `-O3` で実行した結果です（どちらも同じ）。

| 形 | 期待 | 実際 |
| --- | --- | --- |
| `Notifier.fire (ref object)`（メッセージ） | `probe: alive` | `probe: alive` |
| `drop_now object`（解放 → `-dealloc` → `-fire`） | `probe: alive` | `probe: freed`。`-fire` が持っているポインターの先は、もう解放されている |
| `make` の `false` を `true` に変え、`Notifier.fire` の行を除く（`-dealloc` が自分の `@autoreleasepool` の中で Block を呼ぶ） | 終了コード 0 | `objc[…]: Invalid or prematurely-freed autorelease pool`。`SIGABRT`（`error[E2005]` の signal 6） |
| 上の形で、`on_note` を待機のない長い計算に変え、24 個の tzroutine を起動する（下のプログラム） | 終了コード 0 | 同じ `SIGABRT`。プリエンプションだけで起きる |
| `tzroutine` を使わず、`main` で解放する | `probe: alive` | `probe: alive` |

4 行目の形のプログラムは、`Main.tz` の `on_note` と `main` を次のように変えたものです:

```text
def rec fib :: i64 -> i64 = \n -> if n < 2 then n else fib (n - 1) + fib (n - 2)
def on_note :: i64 -> unit = \_token -> { let n = fib 38; if n < 0 then Routine.yield () }

def main :: Array<string> -> i32 = \_args ->
    let s = 0i64
    let r = Routine.scope (ref s) 24 (\_s id ->
        let block = ObjC.block on_note 0
        let object = Notifier.make (ref block) true
        drop_now object
        id)
    do! IO.puts $"{r.length}"
    0
```

ホストのコードなしでも起きます。`NSData` の `initWithBytesNoCopy:length:deallocator:` に渡した Block が、`Routine.yield ()` の前後で `pthread_self` を比べると、800 回の解放で 0〜320 回、`-dealloc` の途中で OS スレッドが変わりました（回数は実行ごとに変わります）。

### 期待する結果と根拠

- `docs/language/04-computation-and-concurrency.md` の「tzroutine」: 「呼び出しの中のコールバックと、ホストが呼び出しの中から呼ぶ `export` 関数は、P を取り戻し、ホストの frame を持つ OS スレッドに固定されて走ります」
- `docs/language/01-overview-and-declarations.md` の「Objective-C のクラスとメッセージ送信」（tzroutine の実行区間の pool）: 「OS スレッドに固定された tzroutine（`ObjC.pool`・`Routine.with_locked_thread`・コールバックの中）はスレッドを手放さないので、その間は区間の pool も pop されません。」
- 同じ節の「そこから呼ばれる Tsuzuri のコールバックは待たないようにします。」は、区間の pool が pop で呼ぶ `dealloc` だけの制限です。プログラムが値を解放して呼ばれる `dealloc` には、制限が書かれていません。

### 原因

行番号は HEAD `53d32133` のものです。

- `extern` 関数の呼び出しとメッセージは、`src/llvm.rs` の `with_blocking_externs`（3440〜3554 行）が、`tsuzuri_tz_blocking_enter` と `_exit` で囲みます。解放は、`src/llvm_objc.rs` の `objc_release`（666 行）と `objc_release_block`（710〜721 行）が出力する `call void @objc_release`・`call void @_Block_release` で、囲まれません。`objc_storeStrong`（673 行）が古い値を解放するときも同じです。
- コールバックの入口の `tsuzuri_tz_callback_enter`（`src/runtime/tzroutine.c:2876`〜2884）は、`m->syscall_depth == 0` なら、`tzr_lockm` を呼ばずに 0 を返します（2878 行）。0 の意味を「コールバックがほかの所（ホストのスレッドか pseudo-G）で走っている」と決めているためです。解放から呼ばれたコールバックは、tzroutine の上で走っているのに深さが 0 なので、固定されません。
- 固定されない tzroutine が yield・待機・プリエンプションをすると、`tzr_execute`（1531〜1579 行）に戻り、区間の pool が pop されます。その上に積まれたホストの pool と、autorelease されたオブジェクトも一緒に解放されます。続きは、別の OS スレッドで走ることがあります。

### 同じ原因のほかの形

解放がどこから来ても同じです。`Vec`・レコード・ユニオン・チャネルに入った値の解放と、代入で置き換えられた値の解放も、同じ 3 つの関数を通ります（これらの形は、コードを読んで確かめました）。`instance Drop` の本体から `extern def` を呼ぶ形は、その呼び出しが囲まれるので、固定されます。COM のハンドルは、`Routine.with_locked_thread` の外の tzroutine では使えず（`E1013`）、その中では OS スレッドがすでに固定されているので、影響を受けません。

### 見つけ方

2 本の OS スレッドの pool の積み重ね、`syscall_depth`、コールバックの入口の規則を Lean 4 で写し、出来事の列を探索しました。メッセージから入る列は、11 個までのすべて（873,329 状態）で問題がなく、解放から入る列は 5 個で反例が見つかりました。反例と、直した規則がどの長さの列でも安全なことの証明は [GD28-appendix-model.md](GD28-appendix-model.md) にあります。

## 進め方

1. `src/runtime/tzroutine.c` のコールバックの入口と出口を変えます。規則は「tzroutine の上で走るコールバックは、`syscall_depth` に関係なく OS スレッドに固定する」です。

```c
TZR_API int32_t tsuzuri_tz_callback_enter(void) {
    tzr_m *m = tzr_this_m();
    if (m == NULL || m->curg == NULL) return 0;
    if (m->syscall_depth == 0) { /* オブジェクトの解放から呼ばれた: P は手放していない */
        tzr_lockm(m, m->curg);
        return -1;
    }
    int32_t depth = m->syscall_depth;
    m->syscall_depth = 0;
    tzr_exitsyscall_for(m, 1);
    tzr_lockm(m, m->curg);
    return depth;
}

TZR_API void tsuzuri_tz_callback_exit(int32_t depth) {
    if (depth == 0) return;
    tzr_m *m = tzr_this_m();
    tzr_unlockm(m->curg);
    if (depth < 0) return;
    tzr_entersyscall(m);
    m->syscall_depth = depth;
}
```

   - 生成コードは、入口の結果をそのまま出口へ渡すだけなので、変わりません。`src/runtime/tzroutine-jspi.h` の入口（392 行）はいつも 0 を返し、スレッドが 1 本なので変えません。
   - `tzr_lockm` は回数を数えるので、入れ子のコールバックと `ObjC.pool` の中でも、内側の出口で固定が解けません。
   - 区間の pool が pop で呼ぶ `dealloc` は、`m->curg == NULL` なので今と同じです。
   - 関数の上のコメント（2871〜2875 行）の「0 when the callback runs elsewhere」と、`docs/architecture/03-frontend-and-types.md` の TZ08 と M10 の項目に、解放から呼ばれる場合を足し、`node scripts/gen-docs.mjs` と `sh scripts/check-runtime-includes.sh` を実行します。
2. `objc_release` と `_Block_release` を `tsuzuri_tz_blocking_enter` と `_exit` で囲む案は採りません。コールバックを呼ばない解放（ほとんどの解放）のすべてに、2 回の呼び出しが加わるためです。1 の案は、コールバックが呼ばれたときだけ働きます。
3. 回帰テストを足します。`tests/objc_pools_host.m` に上の `Probe` と `Notifier` を、`tests/objc/pools/Main.tz` に 4 つの形（メッセージ、解放、pool のある解放、プリエンプションによる解放）を足し、`tests/objc_pools.mjs` で `-O0` と `-O3` の出力を調べます。`tests/tzroutine_runtime.c` に、`syscall_depth` が 0 の tzroutine で入口を 2 重に呼び、内側の出口の後も yield と sleep をまたいで同じ OS スレッドに残ることと、外側の出口の後に `locks`・`lockedm`・`syscall_depth` が元に戻ることを調べる項目を足します。`NSData` の形は回数が一定でないので、「1 回もスレッドが変わらない」を条件にします。

1 の修正を試すと、上の 4 つの形と `NSData` の形は、`-O0` と `-O3` の 10 回ずつの実行で、すべて期待する結果になりました。`tests/objc_pools.mjs` と `tests/tzroutine_runtime.mjs` も通りました。`tests/tzroutine_runtime.c` に足す項目は、`TSUZURI_MAXPROCS` が 1・2・4 のどれでも通り、修正の前のランタイムでは、tzroutine が別の OS スレッドへ移って失敗しました。

## 受け入れ条件

- [x] 再現プログラムが、`-O0` と `-O3` で `probe: alive` を 2 行表示し、終了コード 0 で終わる。
- [x] `true` に変えた形と、プリエンプションの形（24 個の tzroutine）が、`-O0` と `-O3` で 10 回続けて終了コード 0 で終わる。
- [x] `NSData` の `deallocator:` の Block の中で `Routine.yield ()` を呼んでも、800 回の解放で `pthread_self` が 1 回も変わらない（`-O0` と `-O3`）。
- [x] `ObjC.pool` の中で解放し、コールバックが `Routine.yield ()` を呼ぶ形が、終了コード 0 で終わる（固定の入れ子）。
- [x] 固定がコールバックの後に残らない: `tests/tzroutine_runtime.c` に足す項目で、外側の出口の後に `locks` が 0、`lockedm` が NULL、`syscall_depth` が 0 になる（`TSUZURI_MAXPROCS` が 1・2・4）。
- [x] `node tests/objc_pools.mjs target/debug/tsuzuri`、`node tests/tzroutine_runtime.mjs`、`cargo test --locked --test suite_ffi objc_` が通る。
- [x] コールバックを呼ばない解放の生成コードは変わらない（`src/llvm*.rs` は無変更。`tests/objc/pools/Main.tz` に追加したのは GD28 検証用の新ケースのみ）。

## 対象外

- 解放から呼ばれた `-dealloc` が OS を待つ間、ほかの tzroutine に P を渡すこと。今も渡していません。`-dealloc` が長く待つプログラムでは、ほかの tzroutine の開始が遅れますが、結果は変わりません。
- 区間の pool が pop で呼ぶ `dealloc` の中のコールバック（文書が「待たないようにします」と決めている）。

## 実装と検証（2026-12-25）

- 実装:
  - `src/runtime/tzroutine.c`: `tsuzuri_tz_callback_enter` で `m != NULL && m->curg != NULL && m->syscall_depth == 0` のとき（オブジェクト解放の `-dealloc` 等）、`tzr_lockm(m, m->curg)` を掛けて `-1` を返すよう変更。`tsuzuri_tz_callback_exit` では `tzr_unlockm(m->curg)` 後に `depth < 0` なら `tzr_entersyscall` を呼ばず復帰。コメントも更新。
  - `tests/tzroutine_runtime.c`: `test_callback_release_pin`（`syscall_depth == 0` で二重 `enter` → 内側 `exit` → `yield`/`sleep` をまたいでも同一 M → 外側 `exit` 後に `locks == 0`・`lockedm == NULL`・`syscall_depth == 0`）を追加。
  - `tests/objc_pools_host.m`・`tests/objc/pools/Main.tz`・`tests/objc_pools.mjs`: `TzProbe`・`TzNotifier`・`tzpool_make_data`（`NSData initWithBytesNoCopy:length:deallocator:`、`@returns_retained`）を追加し、`dealloc_probe`・`dealloc_pool`（10 回）・`dealloc_preempt`（24 tzroutine、10 回）・`dealloc_nested_pool`・`dealloc_nsdata`（800 回解放で `0 0 800`）を `-O0`・`-O3` で検証。
- チケットから外れた判断:
  - `dealloc_preempt` のビジーループは `-O0` 実行時間抑制のため `fib_spin 36`（24 tzroutine × 10 回 × `-O0`/`-O3`）を使用。
  - 統合ブランチでまとめて実行するため、`node scripts/gen-docs.mjs` は本コミットでは未実行（章ソースのみ更新）。
- 更新した文書（章ソース）:
  - `docs/architecture/03-frontend-and-types.md`（TZ08 および M10 の項目）
- 検証コマンドと結果:
  - `cargo fmt --all -- --check`: 通過
  - `sh scripts/check-runtime-includes.sh`: 通過（`runtime includes are tracked: 72 files`）
  - `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 通過
  - `node scripts/slot.mjs -- cargo build --locked`: 通過
  - `node scripts/slot.mjs -- node tests/tzroutine_runtime.mjs target/debug/tsuzuri`: 通過（1132 runs passed）
  - `node scripts/slot.mjs -- node tests/objc_pools.mjs target/debug/tsuzuri`: 通過（129 checks）
  - `node scripts/slot.mjs -- cargo test --locked --test suite_ffi objc_`: 通過（88 passed; 0 failed）
  - Phase 2 のワークスペース T2・`gen-docs.mjs` は統合ブランチで実行予定。
- 変更したファイル:
  - `src/runtime/tzroutine.c`
  - `tests/tzroutine_runtime.c`
  - `tests/objc_pools_host.m`
  - `tests/objc/pools/Main.tz`
  - `tests/objc_pools.mjs`
  - `docs/architecture/03-frontend-and-types.md`
  - `_features/_completed/GD28-pin-callbacks-called-from-objc-release.md`
  - `_features/_completed/GD28-appendix-model.md`
