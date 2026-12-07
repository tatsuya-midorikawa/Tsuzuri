# PR12: 平たい `Copy` 配列の複製・スライス実体化の `@llvm.memcpy` 下降と構造的 `Eq`/`Ord` の `memcmp` 化

| 項目 | 内容 |
| --- | --- |
| ID | PR12 |
| 分類 | 実行速度（配列・スライス複製およびバイト列比較のコード生成） |
| 優先度 | P1（プロトコルパーサのペイロード切り出し・検証・文字列／バイト列処理全般に直結） |
| 規模 | M |
| 依存 | [C03](../../_features/_completed/C03-slices.md), [A11](../../_features/_completed/A11-borrowed-comparisons.md), ([C13](../../_features/_completed/C13-array-bulk-memcpy-and-copy-within.md)) |
| 後続 | – |
| 関連 | [PM07](PM07-copy-elision.md), [PR05](PR05-utf-simd.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roc-redis` を参考にした Redis 実装と `redis-rs` 1.6.0 の比較・LLVM IR 検査から起票） |
| 承認 | 不要（値・NaN／`-0.0`・トラップ・評価順序を一切変えない内部コード生成の最適化）。仕様の細部は委任で決定（2026-12-07。「実装と検証」の決定 1〜8） |
| 改善する劣位 | `deref slice`（`Array.sub`／`Array.copy` の本体）や `Array.append`／`Array.concat` が 1 要素ずつのスカラー `phi` ループを生成し、`[ubyte] == [ubyte]` 等の配列等値比較も `@memcmp` を使わず要素ループになる |
| 主な影響ファイル | `src/llvm.rs`, `src/llvm_bulk.rs`, `src/llvm/emitter_expr.rs`, `tests/arrays.rs`, `tests/array_bulk.rs`, `tests/slices.rs`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | バイト・整数スライスの切り出し（`Array.sub`）・連結（`Array.append`/`concat`）・等値比較（`==`）の `-O0`・`-O3`・`--backend fast`・WASM ベンチマーク |

## 目的

[C13](../../_features/_completed/C13-array-bulk-memcpy-and-copy-within.md)（`Array.blit`・`Array.fill`・`Array.copy_within`）と補完関係にあるコンパイラ内部の配列生成・比較経路を最適化し、以下を実現する。

1. 平たい `Copy` 要素型の配列複製・共有スライスからの `deref`（`Array.copy`・`Array.sub`・`Array.take`・`Array.skip` の実体）・`Array.append`・`Array.concat` を、要素ループではなく `@llvm.memcpy` へ直接下降する。
2. ビット表現と値等価が 1 対 1 に対応する要素型の配列 `Eq`（および `ubyte` 配列の辞書順 `Ord`）を、長さ比較＋`@memcmp` へ直接下降する。

## 現状

- Redis デコーダ実装の LLVM IR（`tz-redis.ll` の `@tz.fn.Decoder.slice_copy`）を確認したところ、`deref (ref chunk[start ..< start + len])` が確保後に 4 基本ブロックの 1 バイトずつの `load i8` / `store i8` ループを生成していた。
- 単純な関数単体かつ `-O3` では LLVM の LoopIdiomRecognize が `_memcpy` に置換できる場合があるが、`-O0`・`--backend fast`・WASM・複雑な周囲制御や複合要素型ではスカラーコピーのまま残る。一方、`src/llvm_bulk.rs` には既に `vector_copy_slots` による安全な `@llvm.memcpy` 発行ヘルパーが存在する。
- また `[i8u] == [i8u]`（`BulkString` ペイロード検証や共用体の `deriving (Eq)` 内部）も 1 要素ずつのループで出力されており、SIMD 最適化された libc / ランタイムの `memcmp` が使われていない。

## 仕様（案）

- **`@llvm.memcpy` 下降の対象条件**:
  - 要素型 `T` が `Copy` であり、内部に所有ヒープポインタやクローン処理を要するフィールドを持たない（`clone_value` が恒等コピーである平たい型: 整数・浮動小数点・`bool`・`char`・`utf8char`・それらのタプル／平たいレコード／固定長配列）。
  - 長さ `0` のときはヌル／ダミーポインタを `@llvm.memcpy` に渡さないよう `vector_copy_slots` と同じ `bytes != 0` 分岐（または非 null 保証）を守る。
- **`@memcmp` 下降の対象条件（意味論の厳守）**:
  - **等値比較 `Eq`（`==` / `!=`）**: パディングバイトを持たず、かつ全ビット表現が正規化されておりビット一致 ⇔ `Eq` 一致が成り立つ型に**厳密に限定**する。
    - 対象: `i8`/`i16`/`i32`/`i64`/`i128` および符号なし版、`char`、`utf8char`。~~`i8`/`i8u` の固定長配列~~（固定長配列は `Eq` を持たないので対象外。委任で決定 4）・~~`bool`~~（LLVM の `i1` はメモリー上の残りのビットが未規定なので要素の loop のまま。委任で決定 4）。
    - **除外（絶対に `memcmp` にしない型）**: 浮動小数点（`NaN != NaN` かつ `+0.0 == -0.0`）・10 進浮動小数点（コホート差）・有理数・ユーザー定義 `Eq` を持つ型・パディングを含むタプル／レコード／共用体。
  - **順序比較 `Ord`（`<` / `<=` / `>` / `>=`）**: エンディアンと符号に依存しない **`i8u`（`ubyte`）配列のみ**（共通長 `min(len_a, len_b)` の `@memcmp` → 0 なら長さ比較）を対象とし、マルチバイト整数や符号付き `i8` は従来ループを維持する。
  - ~~WebAssembly ターゲットでも既存のランタイム `@memcmp` 宣言（`llvm_preempt.rs` 等と整合）がリンクされることを確認する。~~ 着手時の HEAD に `@memcmp` を宣言・定義するランタイムはなく（`llvm_preempt.rs` は待たない関数の一覧に名前を持つだけ）、WebAssembly は C ライブラリを連結せず既定で何も import しないので、WebAssembly の比較は要素の loop のまま、`@memcmp` はネイティブのターゲットだけで呼ぶ（委任で決定 3）。

## 設計

1. `Type` に「恒等バイトコピー可能（trivially copyable）」判定と「バイト列 `memcmp` 等価可能（unique-representation byte-comparable）」判定を明示的な網羅 `match` で定義する。
2. `src/llvm/` の配列クローン・スライス `deref`・`ArrayConcat`（および `std/Array.tz` の `append` 経路）を `vector_copy_slots` 経由の `@llvm.memcpy` に接続する。
3. 構造的配列比較生成部を拡張し、条件を満たす配列 `Eq` と `[ubyte]` `Ord` で長さ確認＋`@memcmp` を出力する（宣言は `intrinsics` の集合に 1 つ入れ、`unique_declarations` の後段の重複除去にも頼らない）。

## テスト計画

- 空配列・1 要素・非整列スライス・長いバイト配列（4 KiB〜1 MiB）の複製・連結・`==`・`<` を native（全 5 ホスト）および WASM の `-O0`・`-O3` で検証する。
- **境界・意味論保護テスト（必須）**: `[f64]` の `[0.0] == [-0.0]`（`true`）・`[nan] == [nan]`（`false`）、符号付き `[i8]` の `[-1i8] < [0i8]`（`true`、符号なし `memcmp` 誤適用なら逆転するケース）、パディングを持つタプル配列の `==` がすべて正しく動作することを検証する。
- `--emit llvm` で `[ubyte]` のスライス `deref` に `@llvm.memcpy`、`==` に `@memcmp` が出力されることを確認する。

## 受け入れ条件

- [x] 平たい `Copy` 型のスライス `deref`（`Array.sub`／`Array.copy`）・`Array.concat` が `@llvm.memcpy` を出力する（`Array.append`・`Vec.clone` も）。
- [x] `[ubyte]` 等の正規整数配列の `==`／`!=` と `[ubyte]` の順序比較が `@memcmp` を出力する（ネイティブのターゲット。WebAssembly は決定 3 のとおり要素の loop）。
- [x] 浮動小数点（NaN・符号付きゼロ）・符号付き整数順序・パディング含有型・ユーザー定義 `Eq` の意味論が 100% 保たれる。
- [x] native / WASM の `-O0`・`-O3` 全テストが通り、IR 出力が決定的である（native は macOS arm64 で確認。ほかの 4 ホストは CI）。

## 対象外

- `Array.blit`・`Array.fill`・`Array.copy_within` の API と下降（[C13](../../_features/_completed/C13-array-bulk-memcpy-and-copy-within.md) の範囲）。

## 実装と検証（2026-12-07）

### 実装

- `src/llvm_bulk.rs`: C13 の「平たい」要素型の判定（`!needs_drop && !carries_loans`）を `plain_element` にまとめ（`array_bulk_write` もこれを使う）、新しい `clone_slots`（平たい要素型なら `vector_copy_slots` の `llvm.memcpy`、ほかは要素ごとの `clone_value` の loop で新しい記憶域へ写す）を足した。`copy_vector`（`Vec.clone` とクロージャ環境の `Vec` の複製）、`Array.concat` の行ごとの複写、新しい組み込み `Array.__append` の下降がこれを使う。
- `src/llvm/emitter_expr.rs`: `clone_value` の `Type::Array` を `clone_slots` にした。共有スライスの値の `deref`（`Array.copy`・`Array.sub`・`Array.take`・`Array.skip`・`Array.tail`・`Array.split_at` などの本体）と配列の暗黙の複製がここを通る。
- 組み込み `Builtin::ArrayAppend`（`Array.__append :: Copy<'a> => ref ['a] -> ref ['a] -> ['a]`）を `src/check.rs`・`src/check/builtins.rs`（`ALL`・`name`・`scheme`、どれも `ArrayConcat` の隣）、`src/effects.rs`（`Array.concat` と同じ B6）、`src/pinned_rules.rs`、`src/llvm.rs` の `emit_builtin`、`src/capabilities.rs` の `PRIVATE_WITHOUT_CAPABILITY`（56 → 57）に足した。下降は 1 回の確保（`allocate_array`。合計の長さは符号なしの `allocation_size` の検査も受ける）のあと、左右を `clone_slots` で順に写す。
- `std/Array.tz`: `Array.append` は従来の `assert` のあと `Array.__append left right` を呼ぶ（以前は要素ごとにクロージャを呼ぶ `new ['a](n, ...)`）。`Array.equal` は `Eq.eq left right`（構造的な比較）にした。
- `src/llvm_compare.rs`: `structural_compare` の配列（リストではない）の分岐で、`compares_as_bytes` が認め、かつ WebAssembly でないとき、要素の loop の代わりに `compare_bytes` を呼ぶ。`compare_bytes` は共通の長さのバイト数が 0 でなければ `call i32 @memcmp(ptr, ptr, i64)`（宣言は `intrinsics` の集合に 1 つ）、0 なら呼ばずに 0。`==` は長さの一致を先に確かめたあと結果が 0 か、`!=` はその否定、順序は結果が 0 でなければ符号（`slt`／`sgt`）、0 なら従来の長さの比較。`compares_as_bytes` は、等否では整数（8〜128 bit）・`char`（`i16`）・`utf8char`（`i32`）、順序では `i8u` だけを認める。

### 決定（委任で決定）

1. **平たい型は C13 と同じ `!needs_drop && !carries_loans`。** `needs_drop` でない型の `clone_value` は値そのものなので `needs_drop` だけでも正しいが、レーンの指示どおり C13 の判定を共有し、借用を持つ要素（`[ref T]` など）は従来の loop のままにした（結果は同じ）。
2. **`Array.append` は非公開の組み込み `Array.__append` にした。** std の `new ['a](n, \index -> if ... then left[index] else right[...])` は要素ごとにクロージャと分岐を通り、`-O3` でも `memcpy` にならない（下の測定で 27.1 µs）。`Array.concat` に 2 行を渡す形は左右の `deref` で 2 回複写し 3 回確保するので採らなかった。`Array.__sort_with` と同じく利用者のコードからの呼び出しは拒まない（`bool` を返す C13 の組み込みと違い、`Array.append` から `assert` を除いただけの完全な関数で、合計の長さは `allocation_size` が検査する）。
3. **WebAssembly は `memcmp` を使わない。** 仕様（案）の「既存のランタイム `@memcmp` 宣言がリンクされる」は HEAD と食い違っていた（`@memcmp` を宣言・定義するランタイムはなく、`llvm_preempt.rs` は待たない関数の一覧に名前を持つだけ）。WebAssembly は C ライブラリを連結せず既定のモジュールは何も import しないので、要素の loop を移植可能な経路として残した（`tests/features.mjs` が import のないことを確かめる）。仕様を直した。
4. **`bool` と固定長配列は `memcmp` にしない。** `bool` は LLVM の `i1` で、メモリー上の残りの 7 bit は LangRef で未規定（ホストの渡す配列も 0／1 とは限らない）。固定長配列は `Eq` を持たない（`no instance for Eq<[i8u; 2]>`）ので対象がない。
5. **順序は `i8u` だけ。** `i8`・2 バイト以上の整数・`char`・`utf8char` の順序は、符号とリトルエンディアンのためバイトの順と一致しないので要素の loop のまま（`[127i8] < [-128i8]` 相当、`[1] < [256]` を E2E で確かめる）。
6. **`Array.equal` を構造的な比較にした。** 等価な形（`a == b` と `Array.equal a b`）が別の性能の経路を選ばないため（AGENTS.md）。意味は同じ（長さ、次に要素ごとの `Eq`）。副作用として `Array.equal` は `while` を含まなくなり、`@terminates` の関数から呼べる（従来は `E1031`）。文書とテストに書いた。
7. **`Vec.clone` も `clone_slots` にした。** `copy_vector` は配列の複製と同じ形の loop で、同じ helper で直る。
8. **Linux の `bcmp`。** LLVM は Linux のターゲットで結果を 0 との等否だけに使う `memcmp` を `bcmp` に置き換える（macOS と Windows は置き換えない。`clang -O3 --target=x86_64-unknown-linux-gnu` で確認）。`--freestanding` の文書の「参照する関数」に `bcmp` の注記を足し、`tests/allocator.mjs` の許可の一覧にも足した（今の fixture は配列を比較しないので結果は変わらない）。

### 既存のテストの変更

- `tests/mutable_slices.rs` の `writes_that_main_rejects_keep_their_diagnostics` は `std/Array.tz` の中の診断の行番号を固定しているので、`Array.equal` の本体が 5 行から 1 行になった分（4 行）だけ戻した（2040 → 2036、2121 → 2117、2135 → 2131。診断の種類と列は同じ）。
- `tests/allocator.mjs` の freestanding の許可の一覧に `bcmp` を足した（決定 8）。

### 検証

- `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings`、`cargo clippy --test suite_stdlib --test suite_ownership -- -D warnings`: 通過。
- `cargo nextest run --locked --lib`: 829 件通過（ピン留めした件数の変更なし）。
- `cargo nextest run --locked --test suite_stdlib`: 240 件通過（足したテストは `array_bulk::copies_of_plain_elements_lower_to_memcpy`（`Array.append`・`Array.concat`・`Vec.clone`・スライスの `deref` の `memcpy` の数、`icmp ne` の 0 バイトの guard、行の配列の要素ごとの複製、ヘッダーを写す `memcpy` がないこと、native の `i64` と wasm32 の `i32`、宣言 1 つ、決定的な IR）と `array_bulk::structural_comparisons_read_bytes_only_where_the_bytes_order_as_the_values`（29 の要素型と演算子の組で `memcmp` の有無を native と wasm32 で照合、宣言 1 つ、`Array.equal` の `@terminates`）。`display_parse`・`string_interpolation` の「`@memcmp` を含まない」検査も通過）。
- `cargo nextest run --locked --test suite_ownership`: 397 件中 396 件通過。失敗の 1 件 `alloc_contracts::std_allocation_contracts_hold_on_native_and_wasm32_at_o0_and_o3` は、ほかの worktree と共有した機械の負荷で WASM `-O3` の 3 例（`Array.update_at`・`Array.filter`・`Array.sort_in_place`。この変更の経路を通らない）が 1 例 30 秒の時間切れになったもので、単独の再実行では 10 秒で通過した（足したテストは `slices::value_dereference_of_a_slice_copies_plain_elements_with_memcpy`）。
- `cargo nextest run --locked --features fast-backend --test fast_backend_ops --test fast_backend`: 19 件通過。`tsuzuri run --backend fast` でも `memcmp` と `memcpy` を使う例の結果が LLVM のバックエンドと一致した。
- `node tests/features.mjs target/debug/tsuzuri array_bytes`（新しい suite と `tests/fixtures/array_bytes/Main.tz`）: 999 件が native・WASM の `-O0`・`-O3` で通過し、`TSUZURI_ASAN=1` の native でも通過した。複写は 10 種の要素型（`i64`・`ubyte`・`i32u`・`f64`（`-0.0` を含む）・`bool`・数値のレコード・`i128`、平たくない `[i64]`・配列を持つレコード・関数）で、空・先頭からでないスライス・全体・長さ 64 と 300 の `deref` と `Array.copy`、`Array.sub`、空を含む `Array.append`・`Array.concat`、`Vec.clone`。比較は 11 種の要素型（`ubyte`・`i8`・`i32`・`i64`・`f64`・`char`・`utf8char`・`bool`・パディングのある `(i8 * i64)`・`i128`・`i16u`）で、添字 1 から始まるスライスを `Eq.eq`・`Eq.ne`・`Ord.lt`・`le`・`gt`・`ge`・`Array.equal`・複製の `<` で比べる。空どうし・空と非空・等しい接頭辞で長さの違うもの・等しい配列（4,097 要素まで）、最初の違いが先頭・中央・末尾（4,096 要素まで）・短い側の後ろ、バイトの順と値の順が食い違う値の組（`127` と `128`、`1` と `256`、`-1` と `0`、NaN と NaN、`-0.0` と `0.0`）を両方の順で。期待値は JavaScript で要素ごとに比べる模型から求めた。`Array.sub` の `assert` のトラップ 8 件を native と WASM で、wasm32 の `--trap-info` で種類も確かめた。`compares_as_bytes` を全整数の順序と `f64` の等否に広げると `[127i8] < [-128i8]` の例で失敗することも確かめた（変異の検査）。
- 同じ機械で `array_bulk`（20 件）・`array_copy`（441 件）・`slices`（11 件）・`mutable_slices`（49 件）・`deriving`（209 件）・`borrowed_comparisons`（10 件）・`vec`（15 件）・`in_place_writes`（85 件）・`explicit_copy`（10 件）・`last_use`（174 件）・`display_parse`（10 件）・`string_interpolation`（82 件）・`stdlib`（3 件）・`fixed_arrays`（23 件）・`consuming_update`（11 件）・`bytes`（392 件）が native・WASM の `-O0`・`-O3` で通過。
- `TSUZURI_CLANG=$(brew --prefix llvm)/bin/clang target/debug/tsuzuri test --doc std --filter Array -O0`・`-O3`: どちらも 156 件通過。
- IR: `clang -O3` の後も、旧コンパイラーでは `Array.append` は要素ごとの loop、`[ubyte]` の `==`・`<` と `[i64]` の `==` は要素の loop のまま（スライスの `deref` だけ LLVM のループイディオム認識が `memcpy` にしていた）。新しいコンパイラーでは `Array.append` に `memcpy` が 2 つ、比較に `memcmp` が 1 つ（Linux のターゲットでは等否が `bcmp`）。wasm32 のモジュールは `memory.copy` を使い、`memcmp` を持たない。
- Tsuzuri-Reference: `TSUZURI_BIN=… TSUZURI_REPO=… node scripts/check-docs.mjs`（`array.md`・`operators.md`・`options.md`）通過。

### 性能

Apple M1 Max、Homebrew Clang 23.1.1、他の作業と共有した機械、`tsuzuri bench --samples 11` の中央値。同じプログラム（`ubyte`・`i64` の配列、比較は毎回 `Bench.consume 0` のメモリー障壁の後）を、この train の前の release のコンパイラー（2026-12-06 のビルド。旧 std の本体と旧コード生成）と、この変更の release のコンパイラーでビルドして比べた。

| 作業 | `-O0` 前 | `-O0` 後 | `-O3` 前 | `-O3` 後 |
| --- | ---: | ---: | ---: | ---: |
| スライスの `deref`（`ubyte`、64 要素） | 140.5 ns | 34.7 ns | 24.5 ns | 25.1 ns |
| スライスの `deref`（`ubyte`、65,536 要素） | 89.93 µs | 1.33 µs | 1.36 µs | 1.34 µs |
| スライスの `deref`（`i64`、65,536 要素） | 94.23 µs | 9.38 µs | 9.52 µs | 9.24 µs |
| `Array.append`（`ubyte`、32,768 + 32,768） | 256.44 µs | 1.29 µs | 27.13 µs | 1.29 µs |
| `Array.concat`（`ubyte`、4 × 16,384） | 98.60 µs | 1.32 µs | 1.25 µs | 1.28 µs |
| `==`（`ubyte`、64 要素、等しい） | 237.1 ns | 10.9 ns | 34.7 ns | 3.0 ns |
| `==`（`ubyte`、65,536 要素、等しい） | 249.43 µs | 2.06 µs | 29.82 µs | 1.77 µs |
| `<`（`ubyte`、65,536 要素、最後の要素で決まる） | 244.31 µs | 1.79 µs | 21.51 µs | 1.77 µs |
| `==`（`i64`、65,536 要素、等しい） | 245.86 µs | 15.83 µs | 30.93 µs | 13.98 µs |

`-O3` の `deref` と `concat` は、旧コードでも LLVM のループイディオム認識が `memcpy` にしていたので差は誤差の範囲。障壁がないと、新しい比較は `memcmp` が読むだけで必ず戻る関数なので LLVM が計測の loop の外へ出し（0.3 ns）、旧い loop は出せないので、比較の計測には障壁を入れた。
