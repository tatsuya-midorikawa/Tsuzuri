# F17: 配列キャッシュプリフェッチヒント組み込み（`Array.prefetch_read`・`Array.prefetch_write`）

| 項目 | 内容 |
| --- | --- |
| ID | F17 |
| 優先度 | P1（L1/L2 キャッシュミス律速のハッシュ表・圧縮・探索カーネルの C 比ギャップを直接縮める） |
| 規模 | S |
| 依存 | [C03](C03-slices.md), [C08](C08-mutable-slices.md) |
| 後続 | – |
| 関連 | [F04](F04-portable-simd-types.md), [PR10](../../_perfs/_completed/PR10-bounds-check-assert-mask-and-field-length.md) |
| 状態 | done |
| 起票 | 2026-12-06（`roc-deflate` を参考にした DEFLATE 実装と `libdeflate` v1.25 の比較検証から起票） |
| 承認 | 委任で決定（2026-12-07。API 名と配置はコンパイラ組み込みの `Array.prefetch_read` / `prefetch_write`、locality 引数の形は設けない。「実装と検証」の決定 1・2） |
| 改善する劣位 | C/C++（`__builtin_prefetch`）や `roc-deflate`（`List.prefetched`）が持つキャッシュプリフェッチ手段が Tsuzuri になく、128〜256 KiB ハッシュ表をランダム参照する DEFLATE L1（+35.4%）／L6（+32.1%）等でメモリレイテンシを隠蔽できない |
| 主な影響ファイル | `src/check.rs`, `src/check/builtins.rs`, `src/llvm.rs`, `src/effects.rs`, `src/pinned_rules.rs`, `crates/tsuzuri-fast-backend/src/intrinsics.rs`, `crates/tsuzuri-fast-backend/src/wasm/intrinsics.rs`, `tests/array_bulk.rs`, `tests/effects_trap.rs`, `tests/fast_backend_ops.rs`, `tests/features.mjs`, `docs/language.md`, `docs/architecture.md` |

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
  - （任意拡張: locality 0〜3 を取る `prefetch_read_with` 等を入れるかは着手時に要否判断。既定は T0 = locality 3, data cache = 1）→ 入れない（委任で決定。「実装と検証」の決定 2）
- **安全性と意味論（重要）**:
  - プリフェッチは観測可能な副作用を一切持たない純粋な性能ヒントとする。
  - `index < 0 || index >= values.length` の場合は**トラップせず何もしない（no-op）**（あるいは配列が有効範囲内であることを確認してからのみ `@llvm.prefetch` を呼ぶ。境界外アドレスを渡しても CPU はフォールトしない仕様だが、LLVM の `getelementptr` の UB 回避のため `inbounds` なしで計算するか、範囲内のみ発行する設計を徹底する）。
  - WebAssembly や非対応ターゲット（および `--backend fast`）では no-op として受理し、全 5 ホスト＋WASM でプログラムの観測結果とトラップは 100% 同一とする。
- **効果解析（A20）**: `@no_alloc`・`@no_copy`・`@no_trap`・`@terminates` のすべてを満たし、`pure def` からも呼べる（`prefetch_read`）。

## 設計

1. `src/check/builtins.rs` に `ArrayPrefetchRead`・`ArrayPrefetchWrite` を追加し、`std/Array.tz` へ公開ラッパーと doc-test・`@complexity O(1)` を追加する。→ 実装では `Array.write` と同じくコンパイラ組み込みを直接公開し、`std/Array.tz` のラッパーは作らない（委任で決定。「実装と検証」の決定 1）。
2. `src/llvm/emitter_builtins.rs` で次のように下降する：
   - ネイティブの `-O1` 以上: 範囲チェック（`icmp ult i64 %idx, %len`）または安全ガードの元で `getelementptr inbounds <elem_ty>, ptr %data, i64 %idx` を求め、`call void @llvm.prefetch.p0(ptr %addr, i32 0|1, i32 3, i32 1)` を発行する（宣言は `unique_declarations` で重複排除）。
   - `-O0`・WebAssembly・`--backend fast`: 引数を評価するのみで何もしない（WASM に余計な import や命令を増やさない）。→ 実装では WebAssembly だけ IR に組み込みを出さず、ネイティブは `-O0` でも出し、`--backend fast` の翻訳器が `llvm.prefetch` を何も出さずに受理する（委任で決定。「実装と検証」の決定 3・4）。
3. `src/effects.rs` で `trap` を含む全禁止効果を持たない純粋ヒントとして扱う。
4. `docs/language.md`・`Tsuzuri-Reference`・`scripts/gen-docs.mjs` を更新する。

## テスト計画

- 正常添字・空配列・負添字・範囲外添字でトラップせず正常終了することを native・WASM の `-O0`・`-O3` で確認する。
- `@no_alloc`・`@no_copy`・`@no_trap`・`@terminates`・`pure def` の内部から呼び出せることを確認する。
- native `-O3` の LLVM IR に `@llvm.prefetch` が生成され、ARM64 で `prfm`、x86-64 で `prefetcht0` に落ちること、WASM では import が増えないことを確認する。
- ハッシュ表ランダムプローブのベンチマーク（256 KiB〜2 MiB 表）でプリフェッチ有無の効果を実測する。

## 受け入れ条件

- [x] `Array.prefetch_read`・`Array.prefetch_write` が全 5 ホストおよび WebAssembly で意味論同一に動作し、範囲外・空配列でもトラップしない。
- [x] native `-O3` で `@llvm.prefetch` へ下降し、WASM では追加 import を増やさない。
- [x] `@no_alloc`・`@no_copy`・`@no_trap`・`@terminates`・`pure def`（読み取り側）および `tests/std_argument_order.rs` を満たす。
- [x] `docs/language.md`・`Tsuzuri-Reference` が更新されている。

## 対象外

- ソフトウェアプリフェッチの自動挿入（コンパイラの自動推測によるプリフェッチ）。
- 任意の数値アドレスに対する生ポインタプリフェッチ。

## 実装と検証（2026-12-07）

### 実装

- 組み込み `Builtin::ArrayPrefetchRead`（`Array.prefetch_read :: i64 -> ref ['a] -> unit`）と `Builtin::ArrayPrefetchWrite`（`Array.prefetch_write :: i64 -> ref mut ['a..] -> unit`）を `src/check.rs`・`src/check/builtins.rs`（`ALL`・`name`・`scheme`）に足した。配列は最後の引数（D-59）で、`tests/std_argument_order.rs` の `the_builtins_take_the_subject_last` が組み込みの型で検査する。
- 下降は `src/llvm.rs` の `emit_typed_builtin`。要素型ごとの本体が `icmp ult i64 %arg0, 長さ` の真の枝でだけ `getelementptr inbounds` で要素のアドレスを作り、`call void @llvm.prefetch.p0(ptr, i32 0|1, i32 3, i32 1)` を呼ぶ（宣言は `intrinsics` の集合で 1 つ）。範囲外の添字（負・長さ以上・空配列）は何もしない。`Globals::wasm` のときは本体が引数を受け取って返るだけ。
- 効果の表（`src/effects.rs` の `builtin_facts`）では B1（効果・確保・トラップ・発散なし）、`src/pinned_rules.rs` では `Escaping`（関数値を受け取らない）。`pure_rules` と `kg::effects` は `builtin_facts` から導くので変更なし。
- `--backend fast`: `crates/tsuzuri-fast-backend` の 2 つの翻訳器（Cranelift と WebAssembly の直接の書き出し）が `llvm.prefetch` を何も出さずに受理する（未知の組み込みは `E2002` のため）。

### 決定（委任で決定）

1. **std のラッパーを作らず、組み込みを直接公開する。** `Array.write`・`Array.swap_in`・`Array.split_at_mut` と同じ形で、`std/Array.tz` の generic なラッパーは特殊化の予算を使い、`-O0` で呼び出しが 1 段増えるだけで得るものがない。そのため doc-test と `@complexity` のタグはなく、計算量 $O(1)$ は `docs/language.md` と Reference の Array のページの手書きの文に書いた（組み込みの `Array.write` などと同じ扱い）。
2. **locality を選ぶ形（`prefetch_read_with` など）は設けない。** 動機の `libdeflate`（`prefetchr`/`prefetchw` は `__builtin_prefetch(addr, 0|1)`）も `roc-deflate` も既定の locality 3 だけを使う。必要になったら別チケットで足せる。
3. **ネイティブは最適化の水準に依らず `@llvm.prefetch` を出す。** 生成 IR は最適化の水準を知らず（`EmitOptions` に水準がない）、`-O0` でも先読みは観測できる違いを生まないので、`-O0` のためだけに IR を分けない。WebAssembly は IR に出さない（先読みの命令がなく、余計な命令も import も増やさない）。
4. **`--backend fast` は翻訳器で受理する。** IR は LLVM のバックエンドと共通のまま、Cranelift と WebAssembly の書き出しに先読みの命令がないので何も出さない。
5. **既存の不具合の修正（範囲が小さく、この機能の受け入れ条件に必要）**: 効果の要約（A20）が、`ref mut values` を `ref mut [T..]` へ渡すときの配列全体の排他スライス（境界のない `TypedExprKind::Slice`、`whole_view`）を `trap` の源（`slices without a proof`）に数えていたため、`@no_trap` の関数から `Array.prefetch_write`（や排他スライスを取る任意の関数）へ配列や排他スライスの仮引数を渡せなかった。境界のないスライスは `0..length` で常に有効なので、`whole-view` として免除した（`src/effects.rs`）。明示の境界を持つスライスは従来どおり源。

### 検証

- `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings`: 通過。
- `cargo nextest run --locked --lib`: 829 件通過。
- `cargo nextest run --locked --test suite_stdlib`: 233 件通過（追加した `array_bulk::prefetch_hints_take_the_array_last_and_carry_no_effect`・`prefetch_hints_lower_to_the_intrinsic_natively_and_to_nothing_on_wasm` を含む）。
- `cargo nextest run --locked --test suite_types`: 557 件通過（`effects_trap::slices_ranges_and_lengths` に足した配列全体の排他スライスの免除と明示の境界の検査、新しい fixture を含むコーパスの `ir_trap_sites_are_covered_by_the_rule_*` を含む）。
- `TSUZURI_BIN=target/debug/tsuzuri node scripts/gen-docs.mjs --check`・`node scripts/check-cli-docs.mjs`: 通過。
- `cargo nextest run --locked --features fast-backend --test fast_backend_ops --test fast_backend`: 19 件通過（`operations_agree_with_clang`・`wasm_operations_agree_with_clang` に足した `prefetch hints` の例が、Clang の結果と Cranelift・WebAssembly の翻訳器の結果で一致する）。
- `node tests/features.mjs target/debug/tsuzuri prefetch`: 31 件、native・WASM の `-O0`・`-O3` で通過（IR の決定性、宣言の重複なし、確保の追跡 `live == 0`、WASM の import なしを含む）。期待値は先読みのない計算として手で求めた値と、ハッシュ表の歩行は JavaScript の BigInt の模型。
- 生成コード: `tests/fixtures/prefetch` の IR を Homebrew の Clang 23.1.1 の `-O3` で 5 ターゲットへ下ろし、arm64-apple-macos・aarch64-linux-gnu・aarch64-pc-windows-msvc で `prfm pldl1keep`・`prfm pstl1keep`、x86_64-linux-gnu・x86_64-pc-windows-msvc で `prefetcht0` を確認した。`walk` のループでは LLVM が `slot < 長さ` を証明して範囲の検査を消すので、ループには `prfm` 2 つが分岐なしで入る。WebAssembly の IR に `llvm.prefetch` はない。
- 性能: DEFLATE 風のハッシュチェーン探索（4 文字のアルファベットの擬似乱数 4,000,003 byte、3 byte の乗算ハッシュ、深さ 8、窓 32 Ki、次の位置のバケットを `prefetch_write`）を `tsuzuri bench -O3 --samples 11` で表の大きさ 256 KiB・2 MiB・16 MiB・64 MiB について 2 回測った（Apple M1 Max、他の作業と共有した機械）。先読みの有無の中央値の差は回ごとに符号が変わる ±10% 以内で、一貫した効果は見えなかった（M1 Max のハードウェアの先読みと大きな命令窓が待ち時間を隠していると考えられる）。速くなるという主張はしない。

### 文書

- `docs/language/05-control-and-expressions.md`（配列・リスト API、効果の表明の `trap` の免除）、`docs/architecture/03-frontend-and-types.md`（排他配列ビュー）。`docs/language.md`・`docs/architecture.md` は `node scripts/gen-docs.mjs` で組み立てる。
- Tsuzuri-Reference: `docs/stdlib/collections/array.md`、`docs/ownership/borrowing.md`、`docs/expressions/contracts-and-attributes.md`。
