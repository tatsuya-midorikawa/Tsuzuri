# D25: SIMD バイト・部分列検索標準 API（`Bytes.find_byte`・`find_byte2`・`find_byte3`・`find_slice` = `memchr` / `memmem` 族）

| 項目 | 内容 |
| --- | --- |
| ID | D25 |
| 優先度 | P1（手書きの 64B SIMD ループ 30〜50 SLOC を 1 行の標準呼び出しに置き換え、ループ内境界検査ゼロで最速のデリミタ探索を提供する） |
| 規模 | M |
| 依存 | [C03](C03-slices.md), [F04](F04-portable-simd-types.md), ([D18](D18-unaligned-byte-word-load-store.md)), ([F19](F19-simd-bitmask-reduction-and-bounds.md)) |
| 後続 | – |
| 関連 | [D02](D02-string-library.md), [D19](D19-utf8string-zero-copy-bytes-and-validation.md), [F08](F08-wide-simd-multiversioning.md), [PR05](../../_perfs/_completed/PR05-utf-simd.md), [C16](C16-vec-extend-from-within-and-word-push.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roc-redis` を参考にした Redis 行終端スキャンと Rust `memchr` クレートの SLOC・速度比較から起票） |
| 承認 | 委任で決定（配置先は組み込みのモジュール `Bytes`、戻り値は `Maybe<i64>`、`find_byte_from` の範囲外は下の「決定事項」の D1〜D3） |
| 改善する劣位 | バイトスライスから `\r`／`\n`・区切り文字・マルチバイト境界 `"\r\n\r\n"B` を高速検索する標準 API がなく、利用者が毎回 `Simd` ベクトルループと端数処理を 30〜50 行手書きする必要がある |
| 主な影響ファイル | `src/check.rs`, `src/check/builtins.rs`, `src/llvm.rs`, `src/llvm_bytes_search.rs`（新規）, `src/effects.rs`, `src/pinned_rules.rs`, `std/Utf8String.tz`, `tests/bytes.rs`, `tests/strings.rs`, `tests/std_argument_order.rs`, `tests/features.mjs`, `tests/fixtures/bytes_search/Main.tz`（新規）, `docs/language.md`, `docs/architecture.md` |

## 目的

バイトスライス `ref [ubyte]` 上で 1〜3 個のターゲットバイト（前方・後方）および任意長のバイト部分列を検索する高速プリミティブ（C の `memchr` / `memrchr` / `memmem`、Rust の `memchr` クレート相当）を標準提供し、プロトコル・テキスト処理の速度と記述簡潔さを同時に引き上げる。

## 現状

- `redis-rs`（および内部の `combine` クレート）が短いコードで高いスループットを出している大きな要因の 1 つは、`\r\n` 探索を SIMD 最適化済みの `memchr` クレート 1 呼び出しに任せている点にある。
- 一方 Tsuzuri では、`Array.find_index` は汎用コールバックのスカラー走査であり、`std/Utf8String.tz`（19 行 `matches_at`）の `find` / `rfind` / `split` も **1 オフセットずつずらして内側の `while` を回す素朴な $O(N \cdot M)$ スカラー探索** になっている！
- 今回の Redis デコーダでも `\r` または `\n` を探すためだけに 64B 手動展開 NEON コード（約 30 SLOC）を自前で書く必要があり、しかも言語レベルから `Simd.load` を 4 回呼ぶためループ内に境界検査も残っていた。
- 照合（着手時、委任で訂正）: [D18](D18-unaligned-byte-word-load-store.md) と [C16](C16-vec-extend-from-within-and-word-push.md) の `Bytes` は std のファイルを持たない組み込みのモジュールで、起票時の「`std/Bytes.tz`（D18）」は存在しない（C16 の照合と同じ）。下降も `src/llvm/emitter_builtins.rs`（D18 の読み書き）ではなく、新しい `src/llvm_bytes_search.rs` に置いた。`Utf8String.find` などは `matches_at` を 1 オフセットずつ呼ぶ $O(N \cdot M)$ の探索で、添字の境界の検査が残るので `@no_trap` でもなかった。

## 仕様

[D18](D18-unaligned-byte-word-load-store.md) の組み込みのモジュール `Bytes` に置き、標準ライブラリ規約（D-59: 検索されるバイト列 `ref [ubyte]` を最後の引数、戻り値は `Array.index_of` / `Utf8String.find` と揃えた `Maybe<i64>`）に従う：

1. **単一・複数バイト前方／後方検索**:
   - `Bytes.find_byte :: ubyte -> ref [ubyte] -> Maybe<i64>`（およびオフセット指定 `find_byte_from :: i64 -> ubyte -> ref [ubyte] -> Maybe<i64>`。負の開始位置は 0、長さ以上は `None`。D3）
   - `Bytes.find_byte2 :: ubyte -> ubyte -> ref [ubyte] -> Maybe<i64>`（`\r` または `\n`、`"` または `\` 等、最初に現れた位置を返す）
   - `Bytes.find_byte3 :: ubyte -> ubyte -> ubyte -> ref [ubyte] -> Maybe<i64>`
   - `Bytes.rfind_byte :: ubyte -> ref [ubyte] -> Maybe<i64>`（後方検索 `memrchr`）
2. **部分バイト列検索（`memmem` 相当）**:
   - `Bytes.find_slice :: ref [ubyte] -> ref [ubyte] -> Maybe<i64>`（引数順: `needle` → 検索されるバイト列。空 `needle` は `Some 0`）
   - `Bytes.rfind_slice :: ref [ubyte] -> ref [ubyte] -> Maybe<i64>`（空 `needle` は `Some length`。D4）
   - 先頭・末尾のバイトの対をベクトルの走査で絞り込み、Two-Way 法で照合して、周期入力でも最悪計算量が $O(N + M)$ に収まる実装とする（悪意ある反復入力での $O(N \cdot M)$ DoS を防ぐ。D6・D7）。
3. **既存 `std/Utf8String.tz` への還流**:
   - `Utf8String.find`・`rfind`・`contains`・`split`・`replace` の内部検索をこの `Bytes.find_slice` / `rfind_slice` に置き換え、既存の UTF-8 検索も同時に SIMD + $O(N + M)$ 化する（結果は従来と同じ。D9）。
4. **全ターゲット一致と効果**:
   - 全ホスト（ARM64 NEON / x86-64 SSE2）および WebAssembly（simd128 有効・無効とも）で戻り値が一致し、確保・複製・トラップのどれもしない純粋な関数として `pure def` と `@no_alloc`・`@no_copy`・`@no_trap`・`@terminates` の関数から呼べる。

## 決定事項（実装時、委任で決定）

- D1: **配置は組み込みのモジュール `Bytes` の公開の組み込み 7 つで、`std/Bytes.tz` は作らない**。理由: D18・C16 と同じ配置で、`RESERVED_MODULES` と `vsc` の `libraryModules` にもう `Bytes` がある。`Array` に置く案は `[ubyte]` 専用の関数を要素の型変数を持つモジュールに混ぜる。Two-Way を Tsuzuri の std で書く案も採らない。添字 `needle[i]`・`bytes[j + i]` の関係は範囲の事実（`src/ranges.rs`）で証明できず、境界の検査が残って `@no_trap` を満たせず、照合のループも遅くなる。LLVM IR の組み込みならすべての番地がバイト列の中にあることを生成の段階で保証でき、検査のないループになる。
- D2: **戻り値は `Maybe<i64>`**（`Utf8String.find`・`Array.index_of` と同じ）。`-1` は `Maybe` で失敗を表す std の規約に反し、`Utf8String.find` からそのまま返せなくなる。
- D3: **`find_byte_from start` は「`start` 以上の最初の位置」**: 負の `start` は 0 と同じ、`start >= length` は `None`。Java の `String.indexOf(ch, fromIndex)` と JavaScript の `indexOf(search, position)` と同じ規則で、トラップせず、`find_byte_from (i + 1)` のループを境界の判定なしに書ける。負の値で `None` を返す案は、定義（`start` 以上の位置）から外れるので採らない。
- D4: **`rfind_slice` の空の `needle` は `Some length`**（`Utf8String.rfind` と同じ）、`find_slice` は `Some 0`。バイト列より長い `needle` は `None`。
- D5: **走査の単位は 16 バイトのベクトル（native と `--wasm-feature simd128`）と、simd128 のない WebAssembly の 8 バイトの SWAR の語**。LLVM はベクトルの命令のない WebAssembly でベクトルを 1 バイトずつに分解するため、語の各バイトが 0 かを厳密に求める SWAR のマスク（`~(((x & 0x7F…) + 0x7F…) | x | 0x7F…)`。バイトの間の桁上がりがないので論理積も正確）にした。native の IR はターゲットに依らない（x86-64 のベースラインは SSE2）ので AVX2 の 32 バイトは使わない。マスクのビット列は F19 の `Simd.to_bitmask` と同じ `bitcast <16 x i1> to i16`（AArch64 の `shrn` のニブルマスクは採らない）。64 バイト以上が残る間は 4 ブロックの論理和を 1 回の `@llvm.vector.reduce.or.v16i1` で調べ、最後のブロックは直前と重ねて読む（端数の 1 バイトずつのループを持たない）。
- D6: **`find_slice` は glibc の `two_way_short_needle`（記憶つきの Two-Way）に、記憶が 0 のときだけ `needle` の先頭と末尾のバイトの対のベクトル走査で次の候補へ進む前処理を加えた**。記憶が 0 なら位置について何も分かっていないので、候補でない位置を飛ばしても正しく、比較は `2n` 未満のまま。Rust の `memchr` のレアバイトの頻度表は使わない（256 バイトの表とその根拠のデータが要り、`\r\n`・区切り・単語の検索では先頭と末尾のバイトで十分）。glibc の長い `needle` 用の悪文字の表（`two_way_long_needle`）も使わない（256 語の作業領域が要り、走査が同じ役割を担う）。長さ 1 の `needle` はバイトの走査、`rfind_slice` は同じ生成を逆順の読み出し（`View::reverse`）で行い、Rust の `TwoWaySearcher::next_back` のような後方専用の分解を別に書かない。
- D7: **走査の有効性の規則**: 50 回の走査の前進が平均 8 バイト未満なら、その呼び出しでは走査をやめて Two-Way だけで進む（Rust の `memchr` の `PrefilterState` と同じ値）。計測で、先頭と末尾のバイトがすべての位置で一致する入力（`a^16 b a^15` を `a^65536` で探す）は規則なしでは従来の素朴な探索より 3.9 倍遅かった（841 µs 対 217 µs）。規則ありでは 69 µs（3.1 倍速い）。
- D8: **効果は B1**（`builtin_facts`: 純粋で、確保もトラップもしない）、W19 は `Escaping`。`ref mut` の引数がないので A31 の監査（`call_facts::store_seed`）の対象外で、結果の `Maybe<i64>` は借用を持たない。純粋なので `builtin_impure` の数（205）は変わらない。
- D9: **`Utf8String` の `find`・`rfind` は `Bytes.find_slice`・`rfind_slice` の 1 回の呼び出し、`contains` は従来どおり `find`、`split`・`replace` は非公開の `next_match` で前の一致の終わりから次の一致を求める**。整形式の UTF-8 では整形式の `needle` の一致はスカラー境界で始まって終わるので、結果は従来と同じ（空の `needle`、重ならない一致、確保の回数も同じ）。空の `needle` の `replace` の一致の数は、従来の文字ごとのループと同じ値の `char_count text + 1` にした。`starts_with`・`ends_with` は $O(m)$ の `matches_at` のまま。
- D10: **`tests/std_argument_order.rs` は D18・C16 の `Bytes` の規則がそのまま当てはまる**（最後の引数が `ref [ubyte]`）ので、規則のコメントに D25 を足しただけ。仮引数名（`text`）の検査は std のファイルの `fn` 行だけが対象で、組み込みには名前がない（文書では `needle`・`bytes` と書く）。

## 設計

（実装は「決定事項」のとおり。起票時の案から、`std/Bytes.tz` を使わない点、下降を `src/llvm_bytes_search.rs` に置いた点、`Simd.to_bitmask` の std の関数ではなく同じ形の IR を直接出す点を直した）

1. `src/check.rs`・`src/check/builtins.rs` に `BytesFindByte`〜`BytesRfindSlice`（`BytesPushU64Be` の後）と判別の `Builtin::is_bytes_search` を足し、`emit_typed_builtin` から `FunctionEmitter::bytes_search` へ下降する。走査（`scan_first`・`scan_last`）はバイト列の外を読まないブロックだけを読むので、ループに境界の検査がない。
2. `find_slice` はベクトルの先頭・末尾フィルタ＋Two-Way の線形時間の保証を持ち、`std/Utf8String.tz` の `find` / `rfind` / `split` / `replace` から呼ばれる。
3. `tests/std_argument_order.rs`（`Bytes` の規則）・`docs/language.md`・`Tsuzuri-Reference` を更新する。

## テスト計画

- 長さ `0..=200` の全長さと全ヒット位置 `0..len`（16B / 64B 境界をまたぐ 2 つ目のバイト、開始位置 0〜16 の非整列スライス、スライスの外のすべてのバイトを探すバイトにした配置、ヒットなし）で、構成から分かる位置と一致することを native と WASM（スカラー）の `-O0`・`-O3` で、JavaScript の参照のチェックサムと一致することを native と WASM（スカラー / simd128）の `-O0`・`-O3` で検証する。部分列は 10 文字までの 2 文字のすべての文字列と 5 文字までのすべての `needle` の組、疑似乱数の文字列を素朴な探索と照合する。
- 素朴な探索では約 $10^{12}$ 回のバイト比較になる大きさ（4 MiB の文字列と 512 KiB の `needle`）の周期的な入力で `find_slice`・`rfind_slice` と `Utf8String` の検索が終わることを確かめる（時間は測らない。二次時間の探索は終わらないので、実行が終わることが検査）。

## 受け入れ条件

- [x] `find_byte`・`find_byte2`・`find_byte3`・`rfind_byte`・`find_slice`・`rfind_slice`（と `find_byte_from`）が全ホスト・WASM・全アラインメント境界で正確に動作する（手元は macOS arm64 と wasm32 の simd128 の有無。IR は native のターゲットに依らず、x86-64 の Linux・Windows・macOS と Linux Arm64 の native と simd128 なしの wasm32 の実行は CI の `cargo nextest`（`tests/bytes.rs`）で確かめる。`features.mjs` の `bytes_search`・simd128 の実行・wasm64 はどのワークフローでも実行されない（[G74](../G74-features-suites-not-run-in-ci.md)）。統合後のセルフレビューで、wasm64 の `-O3` も総当たりの照合で確かめた）。
- [x] `find_slice` と `Utf8String.find` が SIMD 加速かつ最悪 $O(N + M)$ 時間を保証する。
- [x] すべて `@no_alloc`・`@no_trap`・`pure` を満たし（`@no_copy`・`@terminates` も）、`tests/std_argument_order.rs`・`docs/language.md`・`Tsuzuri-Reference` が通過する（`docs/language.md` は章のファイルを直し、生成はバッチトレインの統合で行う）。

## 対象外

- 正規表現検索の置換（`std/Regex.tz` の範囲）。
- `String`（UTF-16）の `find` などの線形時間化（コード単位の検索で、別のチケットの範囲）。
- 開始位置つきの後方検索（`rfind_byte_from`）と、2・3 種類のバイトの後方検索。受け入れ条件になく、スライス `ref bytes[0 ..< end]` で書ける。

## 実装と検証（2026-12-07）

### 実装

- 組み込み（`src/check.rs`・`src/check/builtins.rs`）: `BytesFindByte`・`BytesFindByteFrom`・`BytesFindByte2`・`BytesFindByte3`・`BytesRfindByte`・`BytesFindSlice`・`BytesRfindSlice`（`BytesPushU64Be` の後。`Bytes.find_byte` など）。型スキームは探すバイト（`ubyte`）・開始位置（`i64`）・`needle`（`ref [ubyte]`）の後に検索されるバイト列 `ref [ubyte]`、結果は `Maybe<i64>`。判別は `Builtin::is_bytes_search`。効果は B1（`src/effects.rs`）、W19 は `Escaping`（`src/pinned_rules.rs`）。振り分けは `src/llvm.rs` の `emit_builtin`・`emit_typed_builtin` に各 1 行。
- 下降（`src/llvm_bytes_search.rs`、新規）: `FunctionEmitter::bytes_search`。走査の単位 `Lanes`（`Vector`: `<16 x i8>`、`Word`: SWAR の `i64`。`Globals::wasm` と `wasm_simd128` で選ぶ）、検索の条件 `Pattern`（距離・バイト・反復したバイトの組と論理和か論理積か）、`scan_first`・`scan_last`（幅に満たない範囲は 1 バイトずつ、64 バイトの 4 ブロックのループ（`Vector` だけ）、1 ブロックのループ、終わりに接して重ねたブロックのマスク）、`slice_search`（空・長い・長さ 1 の `needle`）、`two_way`（`maximal_suffix` を 2 つの順序で、周期性の検査、記憶、候補の走査とその有効性の規則、`View` の逆順の読み出し）。すべての読み出しはバイト列の中のブロックか 1 バイトで、`@llvm.trap` も呼び出しもない（intrinsic の `@llvm.vector.reduce.or.v16i1`・`@llvm.cttz`・`@llvm.ctlz` だけ）。
- std（`std/Utf8String.tz`）: `find`・`rfind` は `Bytes.find_slice`・`rfind_slice` の 1 回の呼び出し、`split`・`replace` は非公開の `next_match`（D9）。`find`・`rfind`・`contains` の doc コメントに空の `needle` と線形時間を追記した。
- テスト: `tests/bytes.rs`（4 件）、`tests/strings.rs`（2 件）、`tests/features.mjs` の新しい suite `bytes_search` と `tests/fixtures/bytes_search/Main.tz`（新規）、`tests/std_argument_order.rs`（`Bytes` の規則のコメント）。

### 検証

- `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings`、`cargo clippy --workspace --all-targets -- -D warnings`: 通過。
- `cargo nextest run --locked --lib`: 834 件通過（1 件は既定で skip。`every_builtin_has_a_verdict`・`builtin_classification_covers_every_production_variant`（不純な組み込みは 205 のまま）・`honors_the_exact_specialization_limit` を含む）。
- `cargo nextest run --locked --test suite_stdlib`: 264 件通過（追加 6 件）。`tests/bytes.rs` の 4 件: 型（7 関数 × 配列・スライス・固定長配列・パイプライン・前の引数が同じバイト列を読む形、`pure def` と `@no_alloc @no_copy @no_trap @terminates` の受理）、拒否（引数の取り違え・`i64` のバイト・`[i8]`・`i32` の開始位置・`[i64]` の `needle`・`Vec<ubyte>`・結果を `i64` に束縛・未知の関数）、IR（native と simd128 の WebAssembly で同じ本体、`load <16 x i8>`・`align 1`・`icmp eq <16 x i8>`・`@llvm.vector.reduce.or.v16i1`、呼び出しは intrinsic だけで `@llvm.trap`・`unreachable` なし、simd128 のない WebAssembly はベクトルなしで `load i64` と SWAR の定数、Two-Way の 2 つの順序 `icmp ult i8`・`icmp ugt i8`、intrinsic の宣言は各 1 回、決定的）、実行（fixture の 4 つのテストを native・wasm32 の `-O0`・`-O3` で）。`tests/strings.rs` の 2 件: `Utf8String.find`・`rfind`・`next_match` が `Bytes.find_slice`・`rfind_slice` を呼び、バイトの比較のループを持たず、`split`・`replace` が `next_match` を呼ぶこと、`find`・`rfind`・`contains` を `@no_alloc @no_copy @no_trap @terminates` と `pure def` から呼べること、手で書いた期待値（最初と最後の一致・空の `needle` の 0 と長さ・重ならない一致の `split`（`"aa"` で `"aaaaa"` は `["", "", "a"]`）と `replace`（`"bba"`）・空の `needle`・複数バイトの文字）と、4 MiB の周期的な文字列の `find`・`rfind`・`contains`・`split`・`replace` を native・wasm32 の `-O0`・`-O3` で。`std_argument_order::the_builtins_take_the_subject_last` は 7 関数も検査する。
- fixture の内容（`tests/fixtures/bytes_search/Main.tz` の 4 つのテスト）: 開始位置 0〜16 のスライスで長さ 0〜200 のすべての長さ × 探すバイトのすべての位置とヒットなし（スライスの外のバイトはすべて探すバイト。外を読めば結果が変わる）、2 つ目のバイトを距離 ±1・±15・±16・±17・63・64・−65 に置いた `find_byte2`・`find_byte3`（両方の順序）と 2 つの同じバイトの `find_byte`・`rfind_byte`・`find_byte_from`、開始位置 −2〜長さ＋2 の `find_byte_from`。期待値は構成から分かる位置。10 文字までの a・b のすべての文字列（2047 個）× 5 文字までのすべての `needle`（63 個）の `find_slice`・`rfind_slice` を素朴な探索と照合。疑似乱数の 2・4 文字の文字列（最大 515 バイト、各 200 個）から切り出した `needle`・周期的にした `needle`・末尾を変えた `needle` を 4 つのスライスで照合。周期的な入力 6 種類（`a^k b a^(k-1)` を `a^n` で、`a^m` を `(a^(m-1) b)*` で、`a^(m-1) b` を `a^(n-1) b` で、`b a^(m-1)` を `b a^(n-1)` で、`(ab)*` の末尾を変えたもの、`a^m` を 4 つの `a^(m-1) b` の後の `a^m` で。`n = 4 MiB`、`m = 512 KiB`）の両方向。素朴な探索ではどれも約 $10^{12}$ 回のバイト比較になる大きさで、時間は測らず、実行が終わることを検査にした（Copilot のレビューの規則）。
- `node tests/features.mjs target/debug/tsuzuri bytes_search`（新しい suite）: 45 件が native・wasm32 の `-O0`・`-O3` で通過し、`TSUZURI_TEST_WASM_SIMD=1`（simd128 の WebAssembly）でも 45 件通過。期待値は JavaScript の素朴な探索で同じデータから求めたチェックサム（`byte_scan`: 5 関数 × 0x00・0x7F/0x80・0xFF をまたぐ 2〜4 文字と 64・200 文字の 5 つの形 × 開始位置 0・1・3・15・16 の長さ 0〜200 のスライス、`slice_scan`: 2 関数 × 4 つの形 × 長さ 0〜200 × `needle` 10 種類の長さ × 4 か所 × 3 種類、`periodic`: 6 種類 × 2 方向）。`inspect` は 7 つの本体が `load <16 x i8>` と縮約を持ち、トラップと確保を持たないことを確かめる。確保の追跡（`live == 0`）と WebAssembly のインポートなしも通過。
- 対照: 最後のブロックの走査済みの位置のマスクを外し、周期的でない `needle` にも記憶を残すように下降を壊したコンパイラでは、fixture の 4 つのテストがすべて失敗し、`features.mjs` の `byte_scan` も失敗した。
- 既存の suite: `bytes`（392 件）・`string_library`（3230 件。`TSUZURI_TEST_WASM_SIMD=1` でも通過）・`text_class`（4595 件）・`vec_extend_words`（967 件）通過、`node tests/strings.mjs` 通過。`node tests/text_class.mjs` は main と同じ既存の失敗で止まる（`String.join`・`concat` の instance の本体の、配列の長さの `llvm.assume` を呼び出しと数えて「makes one call: 2 !== 1」。main の `targets.yml`（f45be594）でも赤）ので、同じ検査を intrinsic を除いて手で行い（40 の instance の本体がそれぞれ関数の呼び出しを 1 回だけ持つ）、後半の `text_class_stages` も `-O0`・`-O3` で手で実行した（`221 343`）。`cargo nextest run --locked --test suite_types effects_alloc_conservative:: capabilities:: effects_alloc:: effects_trap:: effects_summary:: effects_attributes:: effects_terminates::`: 92 件通過（新しい fixture もコーパスに入る）。`TSUZURI_CLANG=$(brew --prefix llvm)/bin/clang target/debug/tsuzuri test --doc std --filter Utf8String`: `-O0`・`-O3` で 22 件通過。
- wasm64（Node.js 24 が要る）と Linux・Windows・x86-64 macOS は手元で実行していない（統合後のセルフレビューで、wasm64 の `-O3` の総当たりの照合は Node.js 20 で通った。`-O0` は Node.js 20 が 64 bit の表を扱えず読み込めない）。native の IR はターゲットに依らず、ほかのホストの native と simd128 なしの wasm32 の実行は CI の `cargo nextest`（`tests/bytes.rs`）が確かめる。`features.mjs` の `bytes_search`・simd128 の実行・wasm64 はどのワークフローでも実行されない（[G74](../G74-features-suites-not-run-in-ci.md)）。ワークスペース全体の `cargo nextest` はバッチトレインの統合ブランチで実行した。

### 生成コード（`-O3`）

- AArch64（`tsuzuri build --emit object -O3`、`llvm-objdump -d`）: `find_byte` の 64 バイトのループは `add x12, x0, x10`・`ldp q0, q1, [x12]`・`cmeq.16b` ×2・`ldp q3, q4, [x12, #0x20]`・`cmeq.16b` ×2・`orr.16b` ×3・`umaxv.16b`・`fmov`・`tbnz`・`add x10, x10, #0x40`・`cmp`・`b.lt` の 14 命令で、境界の検査（`brk`）はない。16 バイトのループは `ldr q2, [x0, x9]`・`cmeq`・`umaxv`・`fmov`・`tbnz` と添字の更新、最後のブロックは `ldr q0, [x0, x8]`（`x8 = n - 16`）とマスクの `lsl`・`and`・`rbit`・`clz`。ヒットしたブロックのビット列は `and.16b`＋`ext`＋`zip1`＋`addv.8h`（LLVM の `bitcast <16 x i1> to i16` の既定の下降。F19 と同じ）。`find_slice` の候補の走査の 64 個の候補のループは `ldp` ×4（先頭と末尾の 2 本ずつ）・`cmeq` ×8・`and.16b` ×4・`orr` ×3・`umaxv` で、検査はない。
- x86-64（同じ IR を Homebrew Clang 23 の `--target=x86_64-unknown-linux-gnu -O3`）: `movdqu` ×4・`pcmpeqb` ×4・`por` ×3・`pmovmskb`・`testl`・`jne` と添字の更新（17 命令で 64 バイト）、16 バイトのループは `movdqu`・`pcmpeqb`・`pmovmskb`・`testl`。
- WebAssembly（`llvm-objdump -d`）: simd128 では `v128.load`・`i8x16.eq`・`v128.or`・`v128.and`・`v128.any_true`・`i8x16.bitmask`、simd128 なしではベクトルの命令がなく `i64.load`・`i64.xor`・`i64.and`・`i64.add`・`i64.or`・`i64.ctz`（SWAR）。

### 計測（Apple M1 Max、dev のコンパイラ。生成コードはコンパイラのビルドの種類に依らない）

`tsuzuri bench --samples 11`（`-O0` は `--samples 7`）の中央値。64 KiB の文字列（単語と空白、最後のバイトが改行、先頭のバイトが `#`）。計測中は同じ機械でほかの 2 つの lane のビルドが動いていた（load average 約 40〜155）。「従来」は D25 の前の `Utf8String.find`・`split` を利用者のコードに写したもの（`split` は非公開の複製の代わりに公開の `Utf8String.slice`）、「スカラー」は `while index < bytes.length && bytes[index] != byte` の 1 バイトずつのループ。

| 処理（64 KiB） | `-O0` | `-O3` |
| --- | --- | --- |
| `Bytes.find_byte`（最後の改行） | 2.34 µs | 0.758 µs |
| スカラーのループ | 116.7 µs | 21.1 µs |
| `Bytes.find_byte2 13 10` | 2.35 µs | 1.41 µs |
| スカラーのループ（2 つのバイト） | 190.2 µs | 29.5 µs |
| `Bytes.rfind_byte`（先頭の `#`） | 3.98 µs | 0.762 µs |
| スカラーの後方のループ | 111.3 µs | 21.1 µs |
| `Utf8String.find`（ない 14 バイトの `needle`） | 2.98 µs | 1.44 µs |
| 従来の `Utf8String.find` | 471.1 µs | 42.3 µs |
| `Utf8String.find`（`a^31 b` を `a^65535 b` で） | 3.68 µs | 1.49 µs |
| 従来 | 7.45 ms | 368.7 µs |
| `Utf8String.find`（`a^16 b a^15` を `a^65536` で。候補がすべての位置） | 264.3 µs | 69.2 µs |
| 従来 | 3.79 ms | 212.0 µs |
| `Utf8String.split u8", "` | 81.4 µs | 27.5 µs |
| 従来の `split` | 939.5 µs | 87.2 µs |

`-O3` で `find_byte` はスカラーのループの 27.8 倍、`find_byte2` は 21 倍、`rfind_byte` は 27.7 倍、ない `needle` の `Utf8String.find` は従来の 29 倍、周期的な入力は 248 倍、候補がすべての位置にある入力は 3.1 倍（D7 の規則がない版は従来の 3.9 倍遅い 841 µs だった）、`split` は 3.2 倍速い。

WebAssembly（Node.js 20、`-O3`、64 KiB で同じ形、400 回の 7 標本の中央値（最小）。負荷のため揺れが大きい）: simd128 なしでは `find_byte` 8.71 µs（4.64）対スカラー 15.0 µs（15.0）、ない 5 バイトの `find_slice` 13.8 µs（8.61）対素朴な探索 70.1 µs（32.6）。simd128 では `find_byte` 1.57 µs（1.20）対 19.4 µs（15.0）、`find_slice` 3.56 µs（3.55）対 41.4 µs（32.6）。性能の合否の閾値はテストに入れていない。

### 更新した文書

- `docs/language/05-control-and-expressions.md`（Bytes の節の見出しを「バイト列のワードの読み書きと検索」に、概要・例・型の表・検索の規則・効果・生成コード・Two-Way と候補の走査の項目）、`docs/language/01-overview-and-declarations.md`（その見出しへのリンク）、`docs/language/03-types-and-memory.md`（部分文字列の検索の計算量: `String` は $O(n \cdot m)$ のまま、`Utf8String` は $O(n + m)$ と効果）、`docs/architecture/03-frontend-and-types.md`（見出しを「バイト列のワードと検索（Bytes、D18・D25）」に、下降・効果・Two-Way・検証の段落）。`docs/language.md`・`docs/architecture.md` はバッチトレインの統合で `node scripts/gen-docs.mjs` が組み立てる。
- Tsuzuri-Reference: `docs/stdlib/encoding/bytes.md`（概要・要点・引数の順序・新しい節「検索」（実行する例 2 つ）・関数一覧（18 → 25）・効果と属性（実行する例）・生成コードと性能・関連項目）、`docs/stdlib/text/utf8string.md`（`find`・`rfind`・`contains`・`split`・`replace` の計算量を $O(n + m)$（`split`・`replace` は $+ k$）に、実装と効果の段落）、`docs/stdlib/conventions.md`（`Bytes` の行と同型引数の段落）、`docs/index.md`（`Bytes` の説明）。`check-docs.mjs` で 4 ページ（15 例、native の `-O0`/`-O3` で 28 回の実行）が通過。

### 変更したファイル

- コンパイラ: `src/check.rs`、`src/check/builtins.rs`、`src/effects.rs`、`src/pinned_rules.rs`、`src/llvm.rs`、`src/llvm_bytes_search.rs`（新規）
- std: `std/Utf8String.tz`
- テスト: `tests/bytes.rs`、`tests/strings.rs`、`tests/std_argument_order.rs`、`tests/features.mjs`、`tests/fixtures/bytes_search/Main.tz`（新規）
- 文書: `docs/language/01-overview-and-declarations.md`、`docs/language/03-types-and-memory.md`、`docs/language/05-control-and-expressions.md`、`docs/architecture/03-frontend-and-types.md`
- チケット: `_features/D25-simd-byte-search-memchr-memmem.md`（`_features/_completed/` へ移動）
