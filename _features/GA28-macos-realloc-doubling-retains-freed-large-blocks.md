# GA28: macOS で、`Vec` などを再確保の 2 倍の伸長で約 6 MiB 以上にしてから解放すると、そのメモリがプロセスに残り続ける（libc の `realloc` がその場で伸ばした大きい領域は、`free` の後も返らず再利用もされない。`@tz.realloc` は libc の `realloc` をそのまま呼ぶ）

| 項目 | 内容 |
| --- | --- |
| ID | GA28 |
| 分類 | 不具合（ランタイムのメモリの使い方。原因は macOS の libc のアロケータの挙動で、Tsuzuri のランタイムがそれを避けていない） |
| 優先度 | P1（確保と解放の回数は合っているのに、物理メモリの使用量が処理の回数に比例して増える。100 万要素の `Vec<i64>` を作って捨てる処理を 40 回くり返すと 312 MiB になる。長く動くプログラムと、大きいバッファをくり返し作るプログラムで、メモリが足りなくなる。`Vec.with_cap` で先に容量を取れば起きない） |
| 規模 | M（ランタイムの `@tz.realloc` の 2 つの変種と C ランタイムの 2 か所、ターゲットの判定の受け渡し、テスト、計測） |
| 依存 | [PW04](../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md) |
| 後続 | [PW08](../_perfs/PW08-wave8-defects-found-by-the-functional-style-audit.md) |
| 関連 | [F13](_completed/F13-custom-allocators.md)（アロケータの選択）, [PM05](../_perfs/_completed/PM05-small-allocator.md)・[PM15](../_perfs/_completed/PM15-default-compact-strings-and-small-allocator-on-native-exe.md)（native の既定の `small` アロケータ。512 B を超える確保は libc へ渡す）, [PR23](../_perfs/_completed/PR23-vec-push-hot-cold-split-and-single-check.md)（`Vec.push` の再確保の経路）, [PX07](../_perfs/PX07-owned-handoff-and-drop-measurement.md)（RSS の増分を測る。この現象と区別する必要がある）, [PW06](../_perfs/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md)（原因 C の根拠に RSS の増分を使っている）, [PX08](../_perfs/PX08-paired-style-benchmarks-and-special-case-ledger-test.md)（書き方の対の計測で、この増分を書き方の差と取り違えない） |
| 親 | [PW08](../_perfs/PW08-wave8-defects-found-by-the-functional-style-audit.md)（Wave 8。トレイン 1 のレーン B） |
| 状態 | todo |
| 起票 | 2026-12-17（関数型と手続型の書き方の対を測る調査の中で見つけた既存の問題。HEAD `83f62df9`。独立レビューは未実施） |
| 承認 | 不要（確保と解放の回数、`Vec` の容量の規則、公開 API を変えない。ランタイムの内部で、大きい領域の再確保の方法を変える。判断を D1〜D5 に記録する） |
| 影響 | macOS（Arm64、macOS 27.2.1 で確認）の native の実行ファイル・共有ライブラリのうち、`@tz.realloc` で 1 MiB 以上の領域を伸ばすもの。`Vec.push`・`Vec.push_mut`・`Vec.push_owned`、`Vec` を使う std（`ByteWriter`、`Array.filter`、`Array.scan`、`Iter.to_vec` など）、C ランタイムの読み込みバッファ（`src/runtime/os.c:300`）と子プロセスの出力の取り込み（`src/runtime/os.c:1041`）。`--allocator system` と既定の `small` の両方で起きる。Linux と Windows は未確認 |
| 手本にする既存実装 | `heap_native_tracked`（`src/llvm.rs:2055-2063`。ヒープのランタイムのテキストを置換して変種を作る）、`darwin_report_in_place`（`src/llvm.rs:258`、呼び出しは `src/driver.rs:4742-4747`。Mach-O のターゲットのときだけ IR を書き換える） |
| 主な影響ファイル | `src/runtime/heap-native.ll`, `src/runtime/heap-small-native.ll`, `src/runtime/os.c`, `src/llvm.rs`, `src/driver.rs`, `tests/allocator.mjs`, `tests/small_allocator.mjs`, `tests/allocator.rs`, `docs/architecture/05-llvm-wasm-and-abi.md` |
| 再現 | 「現状」の「再現」を参照 |

## 実装者向け早見

- 直すのは、ランタイムの `@tz.realloc` です。Mach-O のターゲットでは、元の大きさが 1 MiB 以上の領域を libc の `realloc` へ渡さず、新しい領域を確保して複写し、元の領域を解放します。
- `Vec` の容量の規則（空なら 4、以降は 2 倍。`docs/language/05-control-and-expressions.md:585`）は変えません。
- 原因は Tsuzuri のコードではなく、macOS の libc のアロケータです。C だけの 20 行のプログラムで再現します（「現状」）。
- **最初に読む**: `src/runtime/heap-native.ll:23-39`、`src/runtime/heap-small-native.ll:25-41`、`src/runtime/heap-small.c:281-294`、`src/llvm_bulk.rs:8-48`（`emit_vec_grow_one`）、`src/llvm.rs:4752-4775`（ヒープのランタイムを選ぶ場所）。

## 現状

### 再現

計測条件: 2026-12-17、Apple M1 Max、macOS 27.2.1（26B131）、Apple clang 21.0.0、`target/release/tsuzuri`（`tsuzuri 2026.12.14+stable.1`、`main` の `83f62df9`）。メモリは `/usr/bin/time -l` の `maximum resident set size` と `peak memory footprint` です。

```text
def grow :: own i64 -> i64 = \n ->
    let mut v = Vec.empty()
    for i in 0 ..< n do Vec.push_mut i (ref mut v)
    Vec.len (ref v)

def main :: unit -> i32 = \() ->
    let! args_res = Env.args ()
    match args_res with
    | Result.Error _ -> 2
    | Result.Ok args ->
        let cycles: Maybe<i64> = Parse.parse (ref args[0])
        let count: Maybe<i64> = Parse.parse (ref args[1])
        let mut total = 0
        for _ in 0 ..< Maybe.get cycles do total = total + grow (Maybe.get count)
        do! IO.puts total
        0
```

`tsuzuri build <dir> -O3 --no-kg -o grow` でビルドし、`/usr/bin/time -l ./grow <回数> <要素数>` で測った値:

| `Vec<i64>` の要素数（最後の容量） | 5 回 | 25 回 | 1 回あたりの増分 |
| --- | ---: | ---: | ---: |
| 400,000（4 MiB） | 7.1 MiB | 11.2 MiB | 0.2 MiB |
| 600,000（8 MiB） | 27.0 MiB | 120.9 MiB | 4.7 MiB |
| 1,000,000（8 MiB） | 44.3 MiB | 197.5 MiB | 7.7 MiB |
| 3,000,000（32 MiB） | 120.6 MiB | 578.7 MiB | 22.9 MiB |

- `peak memory footprint` は、どの行も `maximum resident set size` と 0.5 MiB 以内で一致します。増えているのは、圧縮や解放待ちのページではなく、プロセスの物理メモリの使用量です。
- 1 回あたりの増分は、書き込んだバイト数（要素数 × 8 B）とほぼ同じです。
- `--allocator system` でも同じです（100 万要素で、5 回 44.1 MiB、25 回 197.3 MiB、40 回 312.2 MiB）。
- `Vec.with_cap` で先に容量を取ると、再確保が起きず、5 回でも 40 回でも 9.4〜9.5 MiB です。
- `Vec.push_owned` で伸ばす書き方と、`Iter.fold` で `Vec` を畳み込む書き方でも、同じ値になります。書き方によりません。
- `--allocator counting` で数えると、1 回の `grow` は確保 1 回・再確保 8 回・解放 1 回（1,000 要素）で、回数は合っています。Tsuzuri が解放を忘れているのではありません。

### C だけの再現

```c
#include <stdlib.h>
#include <string.h>
int main(void) {
    size_t M = 1048576;
    for (int r = 0; r < 20; r++) {
        char *p = malloc(4 * M);
        memset(p, 1, 4 * M);
        p = realloc(p, 8 * M);      /* 同じアドレスが返る（その場で伸びる） */
        memset(p + 4 * M, 2, 4 * M);
        free(p);
    }
    return 0;                        /* この時点の物理メモリの使用量は 161.5 MiB */
}
```

- `clang -O0` でビルドします（`-O2` は、読まれない `memset` を消すので再現しません）。
- 20 回の後、`task_info` の `phys_footprint` は 161.5 MiB で、`malloc_zone_statistics` の使用中のバイト数は 0 です。
- `malloc_zone_pressure_relief(NULL, 0)` が返す値は 0 で、使用量は減りません。
- その後に 200 MiB を新しく確保して書き込むと、使用量は 361.6 MiB になります。残った領域は再利用されません。
- `vmmap --summary` は、残った領域を `Malloc Large (empty)` の 160.0 MiB・40 個と表示します。1 回の伸長が、元の 4 MiB と足した 4 MiB の 2 つの領域を残しています。

`realloc` の元と先の大きさを変えて、1 回あたりの増分を測った値（20 回の平均、`clang -O0`）:

| 元 → 先 | 増分 | 残るか |
| --- | ---: | --- |
| 2 MiB → 4 MiB | 0.40 MiB | 残らない |
| 3 MiB → 5 MiB、4 MiB → 7 MiB | 0.25〜0.35 MiB | 残らない |
| 8 MiB → 12 MiB、16 MiB → 24 MiB、16 MiB → 20 MiB、8 MiB → 9 MiB | 0.45〜1.20 MiB | 残らない |
| 1 MiB → 8 MiB、2 MiB → 8 MiB | 0.50〜0.71 MiB | 残らない |
| 3 MiB → 6 MiB | 6.02 MiB | 残る |
| 4 MiB → 8 MiB、4 MiB → 9 MiB | 8.02 MiB、9.02 MiB | 残る |
| 5 MiB → 10 MiB、6 MiB → 12 MiB | 10.02 MiB、12.02 MiB | 残る |
| 8 MiB → 16 MiB、12 MiB → 24 MiB、32 MiB → 64 MiB | 16.02 MiB、24.03 MiB、64.05 MiB | 残る |
| 16 MiB → 8 MiB、16 MiB → 4 MiB（縮小） | 10.26 MiB、8.82 MiB | 残る |

- 「残らない」行の 0.2〜1.2 MiB は、アロケータが 1 個だけ持つ解放済みの領域を 20 で割った値で、回数に比例して増えるものではありません。`malloc` と `free` だけのくり返しでも同じ値が出ます（8 MiB で 0.16 MiB、50 回の平均）。
- 残るのは、元が約 3 MiB 以上で、先が元の 2 倍以上のときです。元の半分以下への縮小でも残ります。残る量は、先の領域のうち書き込んだページの全部です。
- `realloc` を使わず、新しい領域を `malloc` で確保して `memcpy` し、元を `free` する形にすると、4 MiB → 8 MiB でも 16 MiB → 32 MiB でも残りません。
- `MallocNanoZone=0` を指定しても変わりません。

### Tsuzuri がこの経路を通る理由

- `Vec` の伸長は、容量を 2 倍にして `@tz.realloc` を呼びます（`src/llvm_bulk.rs:28-38`。空のときは 4）。要素が 8 B なら、容量は 32 B × 2 の累乗になり、4 MiB → 8 MiB の伸長を必ず通ります。
- `--allocator system` の `@tz.realloc` は、libc の `realloc` をそのまま呼びます（`src/runtime/heap-native.ll:23-39`）。
- 既定の `small` の `@tz.realloc` は `tz_small_realloc` を呼び（`src/runtime/heap-small-native.ll:25-41`）、`tz_small_realloc` は、512 B を超える領域を libc の `realloc` へ渡します（`src/runtime/heap-small.c:281-294` の `if (!found) return realloc(old, size);`）。
- `@tz.realloc` を呼ぶ場所は、`src/llvm_bulk.rs:38`・`1048`・`1291`・`1617`・`1749`・`1809` と `src/llvm_bytes_search.rs:1373` です。どれも元の大きさ `old_size` を渡しています。
- C ランタイムにも、容量を 2 倍にして `realloc` を呼ぶ場所があります。大きさの分からない入力の読み込み（`src/runtime/os.c:300`）と、子プロセスの出力の取り込み（`src/runtime/os.c:1041`）です。ほかの `realloc`（`src/runtime/os.c:345`・`678`、`src/runtime/tzroutine.c`、`src/runtime/gpu.c`）は小さい表の伸長で、3 MiB に届きません。
- `--trap-mode return` の追跡つきのアロケータ（`src/runtime/trap.c:371-398` の `tsuzuri_tracked_realloc`）も、`TZ_TRAP_REALLOC`（libc の `realloc`）を呼びます。

### 未確認の点

- Linux（glibc・musl）と Windows（UCRT）で同じことが起きるか。C の再現プログラムを各ホストで走らせて確かめます（進め方の手順 1）。
- x86-64 の macOS と、macOS 27.2.1 より前の版で起きるか。
- `benchmarks/algorithm` の FP 版で、サンプル数を増やすと最大 RSS が増える現象（[PW06](../_perfs/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) の原因 C）のうち、この現象の分がどれだけあるか。

## 原因

macOS の libc の `realloc` は、大きい領域を 2 倍以上へ伸ばすとき、後ろの空いたアドレスに領域を足して同じアドレスを返します。この形で伸ばした領域を `free` すると、アロケータは「空」として記録しますが、ページを OS へ返さず、後の確保にも使いません。Tsuzuri のランタイムは、大きい領域の再確保を libc の `realloc` に任せているので、容量を 2 倍にする `Vec` の伸長が、この挙動に毎回当たります。

## 仕様（直した後の振る舞い）

- Mach-O のターゲット（`platform.mach_o()`。`src/driver.rs:4742`）の `@tz.realloc` は、`old` が null でなく、`new_size` が 0 でなく、`old_size` が 1,048,576 B 以上のとき、libc の `realloc` を呼ばない。次の順に行う。
  1. `new_size` バイトを、同じアロケータの確保の関数で確保する（`heap-native.ll` は `malloc`、`heap-small-native.ll` は `tz_small_alloc`）。失敗したらトラップする（今の `@tz.realloc` と同じ）。
  2. `old_size` と `new_size` の小さい方のバイト数を、`llvm.memcpy` で複写する。
  3. 元の領域を、同じアロケータの解放の関数で解放する。
- それ以外の再確保（`old_size` が 1 MiB 未満、ほかのターゲット、WebAssembly、`--allocator host`）は、今のままにする。
- `--allocator counting` は、対象のヒープを `counted_base` で改名して下に置くので（`src/llvm.rs:2068-2072`）、下のヒープの変更がそのまま効く。数える値（確保・再確保・解放の回数、要求量）は変えない。
- C ランタイムの 2 か所（`src/runtime/os.c:300`・`1041`）は、`__APPLE__` のときだけ、容量が 1 MiB 以上の伸長を「確保・複写・解放」にする。
- `Vec` の容量の値、`Vec.cap`・`set_cap`・`grow`・`shrink` の結果、確保失敗のトラップの種類は変えない。

## 進め方

1. **ほかのホストの確認**: 「C だけの再現」のプログラムに `phys_footprint` の代わりに各ホストの常駐メモリの読み取りを足し、linux-x64（glibc）と Windows x64 で 4 MiB → 8 MiB を 20 回くり返す。確認: 増分が回数に比例するかを記録する。比例するホストがあれば、仕様の「Mach-O のターゲット」にそのホストを足し、D2 を書き直す。
2. **ターゲットの受け渡し**: ヒープのランタイムを選ぶ場所（`src/llvm.rs:4752-4775`）が、Mach-O かどうかを知るようにする。`src/driver.rs:4742` の `platform.mach_o()` と同じ判定を、`llvm::Instrumentation` に 1 つのフィールドで渡す。確認: `cargo clippy --workspace --lib --bins -- -D warnings` が通る。
3. **`heap-native.ll`**: `@tz.realloc` の `resize` のブロックを、「仕様」の形にした変種を作る。Mach-O のときだけその変種を使う（`heap_native_tracked` と同じく、テキストから作る）。`--trap-mode return` の変種（`heap_native_tracked`）にも同じ変更が効くことを確かめる。確認: `node tests/allocator.mjs target/debug/tsuzuri` が通る。
4. **`heap-small-native.ll`**: `@tz.realloc` に同じ分岐を足す。1 MiB 以上の領域は `small` の区分（512 B 以下）に入らないので、確保は `tz_small_alloc`（libc の `malloc` へ進む）、解放は `tz_small_free` でよい。確認: `node tests/small_allocator.mjs target/debug/tsuzuri` が通る。
5. **C ランタイム**: `src/runtime/os.c:300`・`1041` を「仕様」の形にする。確認: `sh scripts/check-runtime-includes.sh` と、`File`・`Process` を使う既存のスイート（`node tests/os.mjs target/debug/tsuzuri`、`cargo nextest run --locked --test suite_ownership allocator::`）が通る。
6. **テストの追加**（「テスト計画」）。
7. **計測**: 「再現」の表を同じ計測機で取り直し、`benchmarks/run-apps.mjs` と `benchmarks/algorithm/run.mjs` の時間と最大 RSS を前後で比べる。`benchmarks/algorithm` の FP 版は、サンプル数 20 と 40 の最大 RSS の差を前後で記録する（「未確認の点」の 3 つ目）。
8. **文書**（「ドキュメント」）。

## テスト計画

- **メモリの使用量**（`tests/allocator.mjs` に足す。macOS のホストだけで走る）: 「再現」のプログラムを 100 万要素で 5 回と 25 回走らせ、`/usr/bin/time -l` の `peak memory footprint` を読む。25 回の値が 5 回の値の 2 倍未満であることを確かめる。変更の前は 4.5 倍（197.5 MiB と 44.3 MiB）なので、境界に余裕がある。既定のアロケータと `--allocator system` の両方で行う。速度の閾値ではないので、共有 CI に入れてよい。
- **IR の検査**（`tests/allocator.rs`。`tests/suite_ownership.rs` が取り込む）: Mach-O のターゲットの IR の `@tz.realloc` に、`old_size` と 1048576 の比較と `llvm.memcpy` があること。ほかのターゲットの IR にはないこと。
- **意味の検査**: `Vec` を 1 MiB の前後（要素数 131,071・131,072・131,073 の `Vec<i64>`）と 16 MiB まで伸ばし、全要素の値が保たれること。`--allocator counting` の `live == 0` と、確保・再確保・解放の回数が変更の前と同じであること。期待値は要素の添字から計算する。
- **既存のスイート**: `node tests/small_allocator.mjs target/debug/tsuzuri`、`node tests/allocator.mjs target/debug/tsuzuri`、`node tests/os.mjs target/debug/tsuzuri`、`cargo nextest run --locked --test suite_ownership allocator::`、`TSUZURI_ASAN=1 node tests/user_drop.mjs target/debug/tsuzuri`。
- **CI**: ランタイムと全ホストに触れるので、`ci:full` を付ける。`tests/small_allocator.mjs` は `targets.yml` が走らせる（`.github/workflows/targets.yml:442`）。

## ドキュメント

- [docs/architecture/05-llvm-wasm-and-abi.md](../docs/architecture/05-llvm-wasm-and-abi.md) の「allocator の選択（F13）」に、Mach-O のターゲットの `@tz.realloc` が 1 MiB 以上の領域を「確保・複写・解放」で再確保することと、その理由を書く。
- [docs/language/05-control-and-expressions.md](../docs/language/05-control-and-expressions.md) の `Vec` の容量の規則の段落（585 行）は、容量の規則が変わらないので、変更は要らない。大きい `Vec` を伸ばすときに一時的に元と先の両方の領域が要ること（今の `realloc` が領域を移すときと同じ）を 1 文で足すかを、D5 で決める。
- `Tsuzuri-Reference` は、利用者から見える振る舞いが変わらないので、更新は要らない。PR の説明にそう書く。

## 受け入れ条件

- [ ] macOS（Arm64）で、「再現」のプログラムの 100 万要素・25 回の `peak memory footprint` が、5 回の値の 2 倍未満になる（既定のアロケータと `--allocator system`）。
- [ ] 同じ計測機で、300 万要素・25 回の値が、5 回の値の 2 倍未満になる。
- [ ] `Vec` の容量の値と、`--allocator counting` の回数が変わらない。
- [ ] `benchmarks/run-apps.mjs` の 11 種目と `benchmarks/algorithm` の命令型の 3 スイートが、同じ計測機の 9 サンプルの中央値で 2% を超えて遅くならない。遅くなる種目があれば、閾値（D3）を見直して記録する。
- [ ] linux-x64 と Windows x64 で C の再現プログラムを走らせた結果が、このチケットに記録してある。
- [ ] `tests/allocator.mjs`・`tests/small_allocator.mjs`・`tests/allocator.rs` の追加分と既存分が通る。

## 対象外

- `Vec` の伸長の倍率を変えること（言語仕様に書いた規則なので、変えない）。
- macOS の libc のアロケータの挙動を直すこと。Apple への報告は、利用者の判断で行う。
- 1 MiB 未満の領域の再確保。計測では残らない。
- WebAssembly のヒープ（`heap-wasm.ll`・`heap-wasm64.ll`）と `--allocator host`。libc の `realloc` を使わない。
- `Vec.with_cap` を使うように std の関数を書き換えること（`Array.scan` など）。性能の Wave 7 の [PR71](../_perfs/PR71-single-law-stream-fusion-and-state-machine-seq.md) が、大きさのヒントで扱う。

## 落とし穴

- C の再現プログラムを `-O2` でビルドすると、`free` の前の `memset` が消えて、ページに書き込まれません。増分が 0 に見えます。`-O0` でビルドするか、書いた値を読んで出力に使ってください。
- 残らない行にも、0.2〜1.2 MiB の増分が出ます。アロケータが 1 個だけ持つ解放済みの領域で、回数を増やしても増えません。回数を 2 通りにして比べてください。
- ランタイムの `.ll` には、ビルド時に埋め込まれる経路と、事前ビルドのキャッシュの経路があります。変更の後は、`TSUZURI_CACHE_DIR` を空のディレクトリにして測ってください。
- 「確保・複写・解放」は、一時的に元と先の両方の領域を持ちます。`realloc` が領域を移すときと同じ量ですが、その場で伸びていたときより多くなります。確保失敗のトラップの位置は変わりません。
- `heap-small.ll` は `src/runtime/generate_heap.py` が `heap-small.c` から作るターゲット中立のファイルです。`__APPLE__` で分ける変更を `heap-small.c` に入れると、生成物がホストによって変わります。分岐は、手書きの `heap-small-native.ll` に入れてください。

## 決定事項

- **D1**（委任で決定）: 直す場所は `@tz.realloc` にする。`Vec` の伸長のコード生成（`src/llvm_bulk.rs`）は変えない。再確保を呼ぶ 7 か所すべてに 1 回の変更で効き、`old_size` が引数にあるので、追加の情報が要らない。
- **D2**（委任で決定）: 対象は Mach-O のターゲットだけにする。glibc の `realloc` は大きい領域をページの付け替えで移すので、ほかのホストで「確保・複写・解放」にすると遅くなる。進め方の手順 1 で、ほかのホストに同じ現象が見つかったら、そのホストを足す。
- **D3**（委任で決定）: 閾値は 1 MiB にする。計測で残るのは元が約 3 MiB 以上のときで、2 MiB → 4 MiB は残らない。境界が OS の版で変わっても当たらないように、余裕を取る。1 MiB 以上の再確保は、伸長の倍率によらず libc の `realloc` を使わない。2 倍未満の伸長は残らないが、条件を増やさないほうが確かめやすい。
- **D4**（委任で決定）: C ランタイムは、容量を 2 倍にして 3 MiB を超えうる 2 か所（`os.c:300`・`1041`）だけを変える。小さい表の伸長は変えない。
- **D5**（委任で決定）: 言語仕様の `Vec` の段落には何も足さない。容量の規則も、利用者から見える振る舞いも変わらないためである。
