# F17: 配列キャッシュプリフェッチヒント組み込み（`Array.prefetch_read`・`Array.prefetch_write`）

| 項目 | 内容 |
| --- | --- |
| ID | F17 |
| 優先度 | P1（L1/L2 キャッシュミス律速のハッシュ表・圧縮・探索カーネルの C 比ギャップを直接縮める） |
| 規模 | S |
| 依存 | [C03](_completed/C03-slices.md), [C08](_completed/C08-mutable-slices.md) |
| 後続 | – |
| 関連 | [F04](_completed/F04-portable-simd-types.md), [PR10](../_perfs/PR10-bounds-check-assert-mask-and-field-length.md) |
| 状態 | todo |
| 起票 | 2026-12-06（`roc-deflate` を参考にした DEFLATE 実装と `libdeflate` v1.25 の比較検証から起票） |
| 承認 | 要確認（API 名・配置先 `Array.prefetch_read` / `prefetch_write`、および locality 引数の有無） |
| 改善する劣位 | C/C++（`__builtin_prefetch`）や `roc-deflate`（`List.prefetched`）が持つキャッシュプリフェッチ手段が Tsuzuri になく、128〜256 KiB ハッシュ表をランダム参照する DEFLATE L1（+35.4%）／L6（+32.1%）等でメモリレイテンシを隠蔽できない |
| 主な影響ファイル | `std/Array.tz`, `src/check/builtins.rs`, `src/llvm/emitter_builtins.rs`, `src/ownership/call_facts.rs`, `src/effects.rs`, `src/pinned_rules.rs`, `tests/std_argument_order.rs`, `tests/features.mjs`, `docs/language.md`, `docs/architecture.md` |

## 目的

配列・スライス内の指定要素アドレスをキャッシュへ先読みする純粋な性能ヒント組み込みを提供し、安全性・決定性・移植性（全 5 ホスト + WebAssembly）を一切損なわずに、ハッシュ表・二分探索木・グラフ探索・圧縮アルゴリズムのメモリアクセス遅延を隠蔽できるようにする。

## 現状

- Tsuzuri にはキャッシュプリフェッチを発行する組み込み関数がない。
- `libdeflate` v1.25（`libdeflate.a`、ARM64）を逆アセンブルしたところ、ハッシュバケット・チェーン次スロット先読みのために **34 箇所の `prfm`** 命令が使われていた。
- `roc-deflate` でも `List.prefetched` を導入して次位置のバケット先読みを行っている。
- 今回の Silesia 12 ファイル計測では、Tsuzuri の展開（+6.0%）や L9（+11.8%）が `libdeflate` に極めて近かったのに対し、128〜256 KiB のハッシュ表へのランダムアクセスが支配的な L1（+35.4%）と L6（+32.1%）で最もギャップが大きかった。

## 仕様（案）

- 標準ライブラリ規約（D-59: 対象配列を最後の引数）に従う：
  - `Array.prefetch_read :: own i64 -> ref ['a] -> unit`
  - `Array.prefetch_write :: own i64 -> ref mut ['a..] -> unit`
  - （任意拡張: locality 0〜3 を取る `prefetch_read_with` 等を入れるかは着手時に要否判断。既定は T0 = locality 3, data cache = 1）
- **安全性と意味論（重要）**:
  - プリフェッチは観測可能な副作用を一切持たない純粋な性能ヒントとする。
  - `index < 0 || index >= values.length` の場合は**トラップせず何もしない（no-op）**（あるいは配列が有効範囲内であることを確認してからのみ `@llvm.prefetch` を呼ぶ。境界外アドレスを渡しても CPU はフォールトしない仕様だが、LLVM の `getelementptr` の UB 回避のため `inbounds` なしで計算するか、範囲内のみ発行する設計を徹底する）。
  - WebAssembly や非対応ターゲット（および `--backend fast`）では no-op として受理し、全 5 ホスト＋WASM でプログラムの観測結果とトラップは 100% 同一とする。
- **効果解析（A20）**: `@no_alloc`・`@no_copy`・`@no_trap`・`@terminates` のすべてを満たし、`pure def` からも呼べる（`prefetch_read`）。

## 設計

1. `src/check/builtins.rs` に `ArrayPrefetchRead`・`ArrayPrefetchWrite` を追加し、`std/Array.tz` へ公開ラッパーと doc-test・`@complexity O(1)` を追加する。
2. `src/llvm/emitter_builtins.rs` で次のように下降する：
   - ネイティブの `-O1` 以上: 範囲チェック（`icmp ult i64 %idx, %len`）または安全ガードの元で `getelementptr inbounds <elem_ty>, ptr %data, i64 %idx` を求め、`call void @llvm.prefetch.p0(ptr %addr, i32 0|1, i32 3, i32 1)` を発行する（宣言は `unique_declarations` で重複排除）。
   - `-O0`・WebAssembly・`--backend fast`: 引数を評価するのみで何もしない（WASM に余計な import や命令を増やさない）。
3. `src/effects.rs` で `trap` を含む全禁止効果を持たない純粋ヒントとして扱う。
4. `docs/language.md`・`Tsuzuri-Reference`・`scripts/gen-docs.mjs` を更新する。

## テスト計画

- 正常添字・空配列・負添字・範囲外添字でトラップせず正常終了することを native・WASM の `-O0`・`-O3` で確認する。
- `@no_alloc`・`@no_copy`・`@no_trap`・`@terminates`・`pure def` の内部から呼び出せることを確認する。
- native `-O3` の LLVM IR に `@llvm.prefetch` が生成され、ARM64 で `prfm`、x86-64 で `prefetcht0` に落ちること、WASM では import が増えないことを確認する。
- ハッシュ表ランダムプローブのベンチマーク（256 KiB〜2 MiB 表）でプリフェッチ有無の効果を実測する。

## 受け入れ条件

- [ ] `Array.prefetch_read`・`Array.prefetch_write` が全 5 ホストおよび WebAssembly で意味論同一に動作し、範囲外・空配列でもトラップしない。
- [ ] native `-O3` で `@llvm.prefetch` へ下降し、WASM では追加 import を増やさない。
- [ ] `@no_alloc`・`@no_copy`・`@no_trap`・`@terminates`・`pure def`（読み取り側）および `tests/std_argument_order.rs` を満たす。
- [ ] `docs/language.md`・`Tsuzuri-Reference` が更新されている。

## 対象外

- ソフトウェアプリフェッチの自動挿入（コンパイラの自動推測によるプリフェッチ）。
- 任意の数値アドレスに対する生ポインタプリフェッチ。
