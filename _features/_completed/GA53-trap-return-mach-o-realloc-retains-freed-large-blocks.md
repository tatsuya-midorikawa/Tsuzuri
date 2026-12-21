# GA53: `--trap-mode return` の Mach-O では、`Vec` などを再確保の 2 倍の伸長で大きくしてから解放すると、そのメモリがプロセスに残り続ける（GA28 の確保・複写・解放の経路を、追跡ヒープでは使えない）

| 項目 | 内容 |
| --- | --- |
| ID | GA53 |
| 分類 | 不具合（実行時。メモリの使用量） |
| 優先度 | P3（`--trap-mode return` でビルドした macOS のライブラリだけに当たる。通常のビルドは GA28 で直った） |
| 規模 | S〜M |
| 依存 | [PW08](../../_perfs/_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md) |
| 後続 | [PW10](../../_perfs/_completed/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md) |
| 関連 | [GA28](_completed/GA28-macos-realloc-doubling-retains-freed-large-blocks.md)（通常のヒープを直した。追跡ヒープでこの経路を外した理由が「Copilot のレビュー（PR #342）」にある） |
| 親 | [PW10](../../_perfs/_completed/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md) |
| 状態 | done |
| 起票 | 2026-12-18（PR #342 の Copilot のレビューで、GA28 が追跡ヒープにも使った確保・複写・解放の経路が、外側のトラップのドメインの領域を内側のドメインへ移すことが分かり、追跡ヒープでは外した。追跡ヒープは Wave 8 の前と同じく libc の `realloc` を使うので、GA28 の「現状」のメモリの問題が残る。独立レビューは未実施） |
| 承認 | 不要（実行時の内部の変更） |
| 影響 | `--trap-mode return` でビルドした macOS のライブラリ |
| 主な影響ファイル | `src/runtime/trap.c`, `tests/domain_runtime.c`, `tests/trap_return.mjs` |
| 再現 | 「現状」を参照 |

## 現状

- `--trap-mode return` の追跡ヒープでは、`@tz.realloc` が `tsuzuri_tracked_realloc`（`src/runtime/trap.c`）を呼び、その中で libc の `realloc` が呼ばれます。GA28 の「現状」のとおり、macOS の libc の `realloc` がその場で伸ばした大きい領域は、`free` の後もページが OS へ返らず、後の確保にも使われません。
- GA28 は当初、追跡ヒープでも `@tz.realloc` の中で `tsuzuri_tracked_malloc`・`llvm.memcpy`・`tsuzuri_tracked_free` で領域を移していました。`tsuzuri_tracked_realloc` は領域を追跡しているドメインに領域を残しますが、`tsuzuri_tracked_malloc` は新しい領域をいちばん内側のドメインに登録します。外側のドメインの領域を内側のドメインの中で伸ばすと領域が内側へ移り、内側がトラップしたときに、外側の持ち主がまだ持っている領域が解放されます。PR #342 で、追跡ヒープではこの経路を外しました。

## 進め方

1. `tsuzuri_tracked_realloc` の中で、macOS のときだけ、1 MiB 以上の領域を `TZ_TRAP_MALLOC`・`memcpy`・`TZ_TRAP_FREE` で移す。追跡の記録は、今の `realloc` の後と同じく、領域を追跡しているドメインのまま新しいポインタへ付け替える。元の大きさを `@tz.realloc` から渡すか、macOS の `malloc_size` で求めるかを決める。
2. `tests/domain_runtime.c` の、外側の領域を内側のドメインで伸ばしてからトラップさせる検査（`host_cross_realloc`）を、1 MiB 以上の領域でも行う。確認: `node tests/trap_return.mjs target/debug/tsuzuri`。
3. GA28 の再現と同じ伸長を `--trap-mode return` で行い、値と `peak memory footprint` を確かめる検査を足す（macOS だけ）。

## 受け入れ条件

- [x] macOS の `--trap-mode return` で、GA28 の再現と同じ処理の 25 回の `peak memory footprint` が、5 回の値の 2 倍未満になる。（`5 cycles=16646528 B, 25 cycles=16712064 B`）
- [x] 外側のドメインの 1 MiB 以上の領域を内側のドメインで伸ばし、内側がトラップした後も、外側の領域を使える（`tests/domain_runtime.c`）。（`-O0`・`-O3`・ASan+UBSan・TSan の全 4 ビルドで通過）

## 実装と検証

- `src/runtime/trap.c`: `__APPLE__` のみ `<malloc/malloc.h>` を include し、静的ヘルパ `tz_trap_realloc_raw` を追加。`malloc_size(pointer) >= 1048576u` のときに `TZ_TRAP_MALLOC`・`memcpy`・`TZ_TRAP_FREE` で領域を移し、既存の追跡ドメインと 2 引数 ABI を維持したまま `tsuzuri_tracked_realloc` の 2 箇所の `TZ_TRAP_REALLOC` を置換。
- `tests/domain_runtime.c`: `host_cross_realloc_large`（1 MiB → 2 MiB のドメイン越え伸長と内側トラップ後の外側生存確認・外側成功解放および外側トラップ解放時の `live == 0`）と `host_large_shrink`（2 MiB → 512 KiB の縮小と先頭バイト保持）を追加。
- `tests/trap_return.mjs`: macOS 限定で `--emit object --trap-mode return -O3` の `grow_cycles` を C ホストから `/usr/bin/time -l` で 5 回と 25 回実行し、値と `twentyFive < 2 * five` の `peak memory footprint` を検証・出力。
- `tests/allocator.rs`: 追跡ヒープの macOS 大領域移動が `src/runtime/trap.c` 側で行われるようコメントを更新（IR 検証は維持）。
- 検証（macOS）:
  - `sh scripts/check-runtime-includes.sh`: `runtime includes are tracked: 72 files`
  - `node tests/domain.mjs target/debug/tsuzuri`: `domain: 12 cases`
  - `node tests/trap_return.mjs target/debug/tsuzuri`: pass（4 runtime builds・4 domain runtime builds、ASan+UBSan・TSan 含む）
    - `trap_return darwin footprint: 5 cycles=16646528 B, 25 cycles=16712064 B`
  - `suite_ownership allocator::`: 14 passed, 0 failed

## 対象外

- 通常のヒープと `--allocator small`（GA28 で直した）。
