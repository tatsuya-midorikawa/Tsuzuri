# D18: バイト列の非整列ワード読み書き組み込み（`Bytes.load_u{16,32,64}_{le,be}`・`store_*`）

| 項目 | 内容 |
| --- | --- |
| ID | D18 |
| 優先度 | P1（圧縮・暗号・ハッシュ・ネットワーク・バイナリ形式パーサの性能と記述性に直結） |
| 規模 | M |
| 依存 | [C08](C08-mutable-slices.md), [D04](D04-integer-intrinsics.md) |
| 後続 | [C16](../C16-vec-extend-from-within-and-word-push.md) |
| 関連 | [PR09](../../_perfs/_completed/PR09-collection-length-nonnegative-facts.md), [C13](C13-array-bulk-memcpy-and-copy-within.md), [F04](F04-portable-simd-types.md) |
| 状態 | done |
| 起票 | 2026-12-06（`roc-deflate` を参考にした DEFLATE 実装と `libdeflate` v1.25 の比較検証から起票） |
| 承認 | 委任で決定（2026-12-07。std のファイルを持たない組み込みのモジュール `Bytes`、引数は `position [value] bytes`、範囲外は `BoundsCheck`。「実装と検証」の決定 1〜6） |
| 改善する劣位 | バイト配列 `[ubyte]` から 2/4/8 バイト整数を読み書きする標準組み込みがなく、シフト合成を手書きすると LoadCombine 失敗やインライン展開失敗で 4〜8 倍の命令列・関数呼び出しに退化し、コード量も肥大化する |
| 主な影響ファイル | `src/check.rs`, `src/check/builtins.rs`, `src/llvm.rs`, `src/llvm/emitter_builtins.rs`, `src/effects.rs`, `src/pinned_rules.rs`, `src/ownership/call_facts.rs`, `crates/tsuzuri-stdlib/src/lib.rs`, `vsc/src/core.ts`, `tests/bytes.rs`, `tests/std_argument_order.rs`, `tests/features.mjs`, `docs/language.md`, `docs/architecture.md`（`std/Bytes.tz` は作らなかった。決定 1） |

## 目的

バイト列 `ref [ubyte]` および排他スライス `ref mut [ubyte..]` に対する、境界検査 1 回の非整列 16/32/64-bit リトルエンディアン／ビッグエンディアン読み書き組み込みを提供する。全 5 ホストおよび WebAssembly で意味論（エンディアン・範囲外トラップ・評価順序）を完全に一致させつつ、ネイティブ／WASM のいずれでも LLVM の単一非整列ロード／ストア命令（`load/store i{16,32,64}, align 1` + BE は `@llvm.bswap`）へ確実に下降させる。

## 現状

- 現在 Tsuzuri には `[ubyte]` から `i16u`・`i32u`・`i64u` を直接読み書きする組み込みがない（`Simd.load`／`Simd.store` は 16/32 バイトのベクトル型専用で、4/8 バイトには使えず、16 バイト未満の末尾でも使えない）。
- `roc-deflate` 相当の DEFLATE 実装での実測・ARM64 逆アセンブル結果：
  - 8 バイトシフト合成をヘルパー関数 `load_u64` に書くと、LoadCombine 前の IR に 8 個の境界検査ブロックが含まれるため LLVM のインライン閾値を超え、ホットループ内（`Matchfinder.lz_extend`・`Inflate.decompress_into`）で毎ワード `bl load_u64` の関数呼び出しが発生した。
  - 呼び出し側へ手動インライン展開しても、ループ PHI 変数（`Inflate` の `in_next`）では LLVM が結合に失敗し 40 命令の `ldrb` 列が残った。`Simd.load`（`i8ux16`、境界検査 1 回）＋ `Simd.extract` へ迂回して単一 `ldr x` 化したところ、`xml` 展開速度が `1,729 → 2,098 MB/s`（+21%）に改善した。
  - これら自前ヘルパーと手動展開だけで約 150〜200 SLOC を要した。

## 仕様（案）

- 標準ライブラリ規約（D-59: **対象コレクションを最後の引数にする**）に従う。`tests/std_argument_order.rs` の `MODULES` 表へ登録する。
- 候補 API（モジュール名は `Bytes` または `Array` 配下を着手前に確定する）：
  - 読み取り（`pos: i64` の位置から `W` バイトを読み取る。`pos < 0` または `pos > bytes.length - W` は `TrapKind::BoundsCheck` でトラップ）：
    - `Bytes.load_u16_le :: own i64 -> ref [ubyte] -> i16u` / `load_u16_be`
    - `Bytes.load_u32_le :: own i64 -> ref [ubyte] -> i32u` / `load_u32_be`
    - `Bytes.load_u64_le :: own i64 -> ref [ubyte] -> i64u` / `load_u64_be`
    - 必要に応じて符号付き版（`load_i16_le` 等）または `as i32` キャスト利用を判断する。
  - 書き込み（`pos: i64` の位置へ `W` バイトを書き込む。範囲外は `TrapKind::BoundsCheck` でトラップ。書き込み失敗時は 1 バイトも書き換えない）：
    - `Bytes.store_u16_le :: own i64 -> own i16u -> ref mut [ubyte..] -> unit` / `store_u16_be`
    - `Bytes.store_u32_le :: own i64 -> own i32u -> ref mut [ubyte..] -> unit` / `store_u32_be`
    - `Bytes.store_u64_le :: own i64 -> own i64u -> ref mut [ubyte..] -> unit` / `store_u64_be`
- 評価順序は左から右。すべての引数を評価した後に 1 回だけ範囲検査（`bytes.length >= W && pos >= 0 && pos <= bytes.length - W`、あるいは符号なし 1 回の比較に等価な安全式）を行う。
- 効果解析（A20）では `@no_alloc`・`@no_copy`・`@terminates` を満たす（境界外トラップしうるため `trap` 効果は持つ）。`store_*` は数値のみを書き込むため `Simd.store` と同様に借用を格納しない（`src/ownership/call_facts.rs`）。

## 設計

1. `src/check/builtins.rs` に組み込みバリアントを追加し、型スキームと標準ライブラリラッパー（`std/Bytes.tz` 等）を整備する。
2. `src/llvm/emitter_builtins.rs` で `Simd.load`／`Simd.store` と同じ構造で下降する：
   - 長さから `W` を引いた安全な 1 回の境界検査（`sub` + 符号なし比較）を `guard(..., TrapKind::BoundsCheck)` で発行。
   - `getelementptr inbounds i8, ptr %data, i64 %pos` に対して `load i{16,32,64}, ptr %p, align 1` / `store i{16,32,64} %v, ptr %p, align 1` を発行。
   - ターゲットエンディアンと異なる場合のみ `@llvm.bswap.i{16,32,64}` を挟む（x86-64 / arm64 / wasm32・wasm64 はいずれもリトルエンディアンなので LE は 0 オーバーヘッド、BE は `rev` / `bswap` 1 命令）。
3. `src/ranges.rs`・`src/ownership/call_facts.rs`・`src/pinned_rules.rs`・`src/effects.rs` に新組み込みを登録する。
4. `docs/language.md`・`Tsuzuri-Reference`・`scripts/gen-docs.mjs` を更新する。

## テスト計画

- 正常ケース（先頭・中間・非整列アドレス `pos = 1, 3, 5, 7`・末尾ちょうど `len - W`）の LE/BE 往復とビットパターン一致を native・WASM の `-O0`・`-O3` で検証する。
- 境界トラップ（空配列、`len == W - 1`、`pos = -1`、`pos = len - W + 1`、`pos = i64::MAX` による加算オーバーフロー誘発）がすべて `TrapKind::BoundsCheck` でトラップし、`store_*` のトラップ時に配列内容が変化しないことを確認する。
- `-O3` の生成 IR／オブジェクトで、1 回の境界検査＋`load/store ..., align 1`（BE は `llvm.bswap`）が生成され、呼び出し元へインライン化されることを確認する。
- `tests/std_argument_order.rs` が通ることを確認する。

## 受け入れ条件

- [x] `load_u{16,32,64}_{le,be}` と `store_u{16,32,64}_{le,be}` が全 5 ホストおよび WebAssembly の `-O0`・`-O3` で同一結果を返す（手元は macOS arm64 と wasm32。IR はどの native のターゲットでも同じで、ほかのホストは CI の `features.mjs` の `bytes` で確かめる）。
- [x] 範囲外（負位置・末尾超過・`i64::MAX` 付近のラップ境界）が確実に `BoundsCheck` でトラップし、不正書き込みが起きない。
- [x] 最適化ビルドで `load/store ..., align 1` の単一命令に下降する。
- [x] `docs/language.md`・`Tsuzuri-Reference`・`tests/std_argument_order.rs` が更新・通過している（`docs/language.md` は章のファイルを直し、`node scripts/gen-docs.mjs` で組み立てる）。

## 対象外

- 境界検査を省略する `unchecked` 版の追加。
- 任意構造体の生バイト再解釈（`transmute`／`unsafe` キャスト）。

## 実装と検証（2026-12-07）

### 実装

- 組み込み `Builtin::BytesLoadU16Le`〜`BytesLoadU64Be`・`BytesStoreU16Le`〜`BytesStoreU64Be`（12 個）を `src/check.rs`・`src/check/builtins.rs`（`ALL`・`name`・`scheme`、`Int` の組み込みの直後）に足した。型は `Bytes.load_uN_xx :: i64 -> ref [ubyte] -> iNu`、`Bytes.store_uN_xx :: i64 -> iNu -> ref mut [ubyte..] -> unit`（型変数なし）。`Builtin::bytes_word` が幅・バイト順・書き込みかを返し、型スキームと下降がそれを読む。
- 下降は `src/llvm.rs` の `emit_builtin`・`emit_typed_builtin` から `src/llvm/emitter_builtins.rs` の `FunctionEmitter::bytes_word_access`。`Simd.load`・`Simd.store` と同じ形の `icmp uge i64 長さ, W`・`sub i64 長さ, W`・`icmp ule i64 位置, 差` の論理積を `guard(…, TrapKind::BoundsCheck)` で 1 回検査し、`getelementptr inbounds i8` の番地へ `load`・`store` の `iN ..., align 1` を 1 回出す。対応するすべてのターゲットがリトルエンディアンなので、`_be` だけが `@llvm.bswap.iN` を挟む（宣言は `intrinsics` の集合で幅ごとに 1 つ）。
- 効果の表（`src/effects.rs` の `builtin_facts`）は B4（トラップだけ）、`src/pinned_rules.rs` は `Escaping`。`src/ownership/call_facts.rs` の `store_seed` の監査の一覧に「整数だけを書くので借用を持たない」として足した（種にはしない）。`src/ranges.rs` には組み込みごとの表がなく、変更は要らなかった（設計 3 の `src/ranges.rs` は不要）。生成ブロックの元（std のタグ）もないので `scripts/gen-docs.mjs` の変更も要らなかった（設計 4）。
- `Bytes` を予約モジュール名にした（`crates/tsuzuri-stdlib/src/lib.rs` の `RESERVED_MODULES`、`vsc/src/core.ts` の `libraryModules`）。`tests/std_argument_order.rs` の `the_builtins_take_the_subject_last` は `Bytes` の組み込みの型にも「対象（バイト列）が最後」を当てる。`scripts/check-cli-docs.mjs` の `STD_PAGES` に Reference のページを足した。
- `tests/constants.rs` の `static_data_has_the_bits_of_its_constants` は定数 `Bytes` を `Bytes.length` で読んでいたので、名前を `Octets` に変えた（予約モジュール名の `X.y` はモジュールの関数と解釈され `E1002` になる。`Simd`・`Owned` などの名前の定数と同じ振る舞い）。

### 決定（委任で決定）

1. **モジュールは std のファイルを持たない組み込みのモジュール `Bytes`（`Array` の下にしない）。** 関数は `[ubyte]` 専用で、`Array` の関数のような要素の型変数を持たない。チケットの名前と後続の [C16](../C16-vec-extend-from-within-and-word-push.md) も `Bytes` を前提にしている。公開の組み込みにしたのは、std に公開のラッパーを置くと `-O0` で呼び出しが 1 段増え、非公開の組み込みの `E1022` の仕組みも要るため（`Int`・`Simd` と同じ組み込みだけのモジュール）。C16 などで std の関数が要るようになれば、`Char` のように組み込みと std のファイルを同じモジュールに併せ持てる。代わりに `Bytes` は予約名になり、利用者の `Bytes.tz` は `E1011`、同名の定数を `Bytes.x` で読むことはできない。
2. **符号付き版（`load_i16_le` など）は足さない。** 同じ幅の `as` の変換がビットをそのまま読むので（`(Bytes.load_u16_le 0 bytes) as i16`）、関数を倍にする理由がない。
3. **位置は `i64` だけ。** std の関数の添字・個数の引数が `i64` である規約に合わせた（`Array.write` と同じ）。
4. **引数は `position [value] bytes`（D-59）。** 読み取りは共有の参照 `ref [ubyte]`（配列全体・スライス・固定長配列）、書き込みは排他スライス `ref mut [ubyte..]` で、`Array.write` と同じく前の引数は同じバイト列を読める。
5. **範囲外は `TrapKind::BoundsCheck`（`index out of bounds`）、検査は `W <= length && position <=u length - W`。** `Simd.load` と同じ式で、位置を符号なしで比べるので負の位置と `position + W` の折り返しを加算なしに落とす。すべての引数の評価の後に 1 回だけ検査し、書き込みは検査の後なので範囲外では 1 バイトも書かない。
6. **Reference のページは `docs/stdlib/encoding/bytes.md`（「データシリアライズ・符号化」）。** バイナリ形式の符号化・解析のための関数なので、`Cbor`・`TensorCodec` と同じ分類に置いた。

### 検証

- `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings`・`--all-targets`: 通過。
- `cargo nextest run --locked --lib`: 829 件通過（`every_builtin_has_a_verdict` などの組み込みの表の検査を含む）。
- `cargo nextest run --locked --test suite_stdlib`: 238 件通過。足したテストは `tests/bytes.rs` の 3 件（12 関数の型と、配列全体・スライス・固定長配列・`ref mut` の配列全体の排他スライス・パイプライン・前の引数がバイト列を読む形の受理、`pure def` と `@no_alloc @no_copy @terminates` の受理、引数順の取り違え・`[i64]`・`[i8]`・`i32` の位置・符号付きの結果・幅の違う値・共有参照への書き込みの `E1003`、`let` の配列とパイプラインで後ろの引数が読む形の `E1014`、`@no_trap` の `E1031`、未知の関数の `E1002`、IR の決定性と native・WebAssembly で同じ本体、検査の 5 命令・`getelementptr inbounds i8`・1 回の `align 1` のアクセス・`_be` だけの `llvm.bswap` と幅ごとに 1 つの宣言）と、`std_argument_order::the_builtins_take_the_subject_last` の `Bytes` の追加。
- `cargo nextest run --locked --test suite_types`: 557 件通過（`effects_alloc_conservative` などの効果の検査が新しい fixture をコーパスに含む）。`suite_frontend` の `constants::` 33 件通過（定数名の変更）。
- `node tests/features.mjs target/debug/tsuzuri bytes`（新しい suite と `tests/fixtures/bytes/Main.tz`）: 392 件が native（macOS arm64）・WASM（wasm32）の `-O0`・`-O3` で通過し、確保の追跡（`live == 0`）と WASM のインポートなしも確かめた。期待値はすべて JavaScript の参照模型（バイト列の配列とバイト順の並べ替え）から求めた。読み取りは長さ `W`・9・17 のすべての位置（先頭・奇数の非整列の位置・末尾ちょうど `length - W`）とスライスの中の位置、書き込みは同じ位置に 6 種の値（全ビット 1、0、最上位ビットだけ、など）を書いた後の配列全体のチェックサム、同じ順の往復、LE で書いて BE で読む入れ替え、前の引数がバイト列を読む形・パイプライン・固定長配列。トラップは 6 種それぞれ 10 の範囲外（`-1`、`length - W + 1`、`length`、`i64` の最大値と最小値、`2^62`、`i64::MAX - W + 2`、空の配列、長さ `W - 1`、長さ `W - 1` での `-1`）を読み取りと書き込みで、スライスでも確かめ、wasm32 の `--trap-info` で種類が `index out of bounds` であること、値の計算のゼロ除算が範囲外の位置より先にトラップすること（評価順序、`integer division by zero`）も照合した。
- 範囲外の書き込みが何も書かないこと: wasm32 の `-O0`・`-O3` で、種の値から実行時に作った 16 バイトの配列への範囲外の書き込み（`16 - W + 1`・15・16・-1）がトラップした後、インスタンスのメモリに 16 バイトがそのまま残ることを走査で確かめた（範囲内の書き込みでは元の並びが消えることも確かめ、走査が書き込みを見分けることを示した）。native はトラップでプロセスが終わるので、IR の検査（検査の分岐がアクセスより前）で確かめた。
- `-O3` の生成コード: 上の suite が fixture の IR の組み込みを外部の定義にして `clang -O3 -S -emit-llvm` に通し、native と wasm32 のどちらでも、12 の本体がそれぞれ 1 回の `load`・`store`（`align 1`）、`_be` だけ 1 回の `llvm.bswap`、1 回の `llvm.trap` であり、fixture のすべての呼び出しがインライン展開されること（`@tz.builtin.Bytes.` の呼び出しが残らない）を確かめた。手で見たアセンブリ（`clang -O3`）は、AArch64 で `ldr w8, [x1, x0]` + `rev w0, w8`（`load_u32_be`）・`ldr x0, [x1, x0]`（`load_u64_le`）、x86-64 で `movl (%rsi,%rdi), %eax` + `bswapl %eax`・`movq (%rsi,%rdi), %rax`、wasm32 で `i32.load 0:p2align=0`（`_be` はローテートと論理演算の入れ替え）・`i64.load 0:p2align=0` だった。
- 全 5 ホストのうち手元で実行したのは macOS arm64 だけ。IR は native のどのターゲットでも同じ（リトルエンディアンだけを仮定する）で、Linux・Windows の結果は CI の `features.mjs` で確かめる。`--backend fast`（`--features fast-backend` のコンパイラ）でも、12 関数を使う例の `tsuzuri run` の結果が LLVM の `-O0`・`-O3` と Python の参照値に一致し、wasm32 では fixture の `load`・`store`・`round_trip` の 234 の呼び出しが LLVM の WASM と一致し、範囲外がトラップした（翻訳器は `align 1` の `i16`〜`i64` の読み書きと `llvm.bswap` を既に扱っており、変更は要らなかった）。

### 性能

Apple M1 Max（ほかの作業と共有した機械）、Homebrew Clang、`tsuzuri bench --samples 11` の中央値。同じ 64 KiB のバイト列で、手で書いた合成（8 回・4 回の添字の読み取りとシフト・論理和を `def` のヘルパーに置いたもの、書き込みは 8 回の `Array.write`）と `Bytes` を比べた（結果が同じことは同じプログラムの `test` で確かめた）。生成コードはコンパイラのビルドの種類に依らないので、dev のコンパイラで測った。

| 処理（64 KiB） | `-O0` 手書き | `-O0` `Bytes` | `-O3` 手書き | `-O3` `Bytes` |
| --- | --- | --- | --- | --- |
| すべての位置の `u64` LE の和 | 634.0 µs | 213.6 µs | 82.3 µs | 9.43 µs |
| すべての位置の `u32` BE の和 | 387.8 µs | 247.7 µs | 15.6 µs | 8.83 µs |
| 4 バイトおきの `u64` LE の書き込み | 537.2 µs | 136.6 µs | 15.1 µs | 3.97 µs |

`-O3` の差は、手書きの合成を LLVM が 1 回のロードにまとめられるかどうかで変わる。単純な export の関数のループでは手書きも 1 回の `ldur` にまとまり、`Bytes` とほぼ同じ命令列になった。ベンチマークのようにクロージャを通して呼ぶループでは手書きのまとめが起きず、バイトごとの `ldrb` とベクトルの並べ替えに展開された（関数全体で 376 命令と 78 命令）。`Bytes` はどちらの文脈でも 1 回のロード・ストアになる。性能の合否の閾値はテストに入れていない。

### 文書

- `docs/language/05-control-and-expressions.md`（新しい節「Bytes（バイト列のワードの読み書き）」、標準ライブラリの引数の順序の対象と検査の範囲）、`docs/language/01-overview-and-declarations.md`（予約モジュール名の一覧と D18 の追加）、`docs/architecture/03-frontend-and-types.md`（新しい節「バイト列のワード（Bytes、D18）」）。`docs/language.md`・`docs/architecture.md` は `node scripts/gen-docs.mjs` で組み立てる。
- Tsuzuri-Reference: 新しいページ `docs/stdlib/encoding/bytes.md`（「引数の順序」の節を含む）、`docs/stdlib/conventions.md`（引数の順序の表）、`docs/index.md`、`docs/modules/namespaces-and-modules.md`（予約モジュール名と組み込みのモジュール）、`docs/modules/imports-and-visibility.md`（常時可視のモジュール）、`docs/stdlib/numeric/int.md`（関連項目）、`scripts/check-cli-docs.mjs`（`STD_PAGES`）。
