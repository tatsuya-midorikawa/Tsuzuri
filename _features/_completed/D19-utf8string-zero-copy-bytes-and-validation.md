# D19: `Utf8String` と `[ubyte]` のゼロコピー借用・非消費 UTF-8 検証（`as_bytes`・`is_valid`・`from_slice`）

| 項目 | 内容 |
| --- | --- |
| ID | D19 |
| 優先度 | P1（ネットワーク・ファイル・バイナリプロトコルと UTF-8 テキスト間の不要なヒープ複製と二重検証を解消する） |
| 規模 | M |
| 依存 | [D02](D02-string-library.md), [C03](C03-slices.md), ([PR05](../../_perfs/_completed/PR05-utf-simd.md)) |
| 後続 | – |
| 関連 | [D14](D14-text-class.md), [PR12](../../_perfs/_completed/PR12-flat-array-slice-memcpy-and-memcmp.md), [E22](../E22-net-buffer-io-and-nodelay.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roc-redis` を参考にした Redis 実装と `std/Utf8String.tz`・`src/llvm_bulk.rs` の調査から起票） |
| 承認 | 委任で決定（公開関数名はこのチケットの `Utf8String.as_bytes`・`is_valid`・`from_slice` のとおり。2026-12-07） |
| 改善する劣位 | `Utf8String.to_bytes`／`from_bytes` がともに所有権消費のみのため借用変換に毎回コピーが要り、さらに `Utf8String.slice`／`trim`／`split` が境界確認済み部分列を 1 バイトずつ push した上で UTF-8 全体を再検証している |
| 主な影響ファイル | `std/Utf8String.tz`, `src/check/builtins.rs`, `src/llvm_bulk.rs`, `src/ownership/call_facts.rs`, `src/effects.rs`, `src/pinned_rules.rs`, `tests/strings.rs`, `tests/strings.mjs`, `tests/std_argument_order.rs`, `docs/language.md`, `docs/architecture.md` |

## 目的

1. `ref utf8string` の内部 UTF-8 バイト列をヒープ確保・コピーなしで `ref [ubyte]` として借りる `Utf8String.as_bytes`、および借用バイトスライス `ref [ubyte]` を消費せずに検証・構築する `Utf8String.is_valid`・`Utf8String.from_slice` を提供する。
2. `std/Utf8String.tz` 内部で既に有効な UTF-8 であることが不変条件により保証されている操作（`slice`・`sub`・`trim*`・`split`・`join`・`to_ascii_lower`・`to_ascii_upper`・`repeat`・`replace`）から、1 バイトずつの `Vec.push_owned` ループと冗長な `from_bytes` 再検証を除去する。

## 現状

- `Utf8String` のバイト変換 API は現在 `from_bytes :: [i8u] -> Maybe<utf8string>` と `to_bytes :: utf8string -> [i8u]` の 2 つだけで、どちらも所有値を消費する（`src/llvm_bulk.rs` 58〜90 行では `from_bytes` 失敗時に渡された配列ポインタを `@tz.free` する）。
- そのため、Redis の `BulkString (bytes: [ubyte])` を借用したまま UTF-8 妥当性を検査したり（`roc-redis` の `Reply.utf8` 相当）、逆に `ref utf8string` のコマンド名・引数をソケット送信やバイナリバッファへ書き込んだりする際、必ず `Utf8String.clone` や配列丸ごとコピーが発生した。
- さらに `std/Utf8String.tz`（90〜100 行ほか）を読むと、`Utf8String.slice` は `boundary text first && boundary text last` で文字境界を確認した後、`append_range` で 1 バイトずつ `Vec.push_owned` してコピーし、最後に `Utf8String.from_bytes` を呼んで `@tz.string.try_decode_utf8` ループによる UTF-8 検証を最初からやり直している。また `from_bytes` 自体も [PR05](../../_perfs/_completed/PR05-utf-simd.md) の SIMD UTF-8 検証ではなく 1 文字ずつの `try_decode_utf8` ループになっている。

## 仕様（案）

標準ライブラリ規約（D-59: 対象を最後の引数）に従う：

1. **新規公開 API**:
   - `Utf8String.as_bytes :: ref utf8string -> ref [ubyte]`
     - 受け取った `ref utf8string` と同じメモリ領域・長さを指す共有スライス `ref [ubyte]` を返す。`@no_alloc`・`@no_copy`・`@no_trap`・`@terminates`・`pure`。
     - 返却スライスは元の `utf8string` の共有借用を保持する（A28 / C03 と同一規則で、一時値から外へ逃がすと `E1013`、生存中の変更は `E1014`）。
   - `Utf8String.is_valid :: ref [ubyte] -> bool`
     - `bytes` が整形式 UTF-8（サロゲート符号位置 `U+D800..U+DFFF`・過長符号・`U+10FFFF` 超過を含まない）であるかを判定する。`@no_alloc`・`@no_copy`・`@no_trap`・`@terminates`・`pure`。
   - `Utf8String.from_slice :: ref [ubyte] -> Maybe<utf8string>`
     - `is_valid bytes` のときのみ 1 回確保＋`@llvm.memcpy` で `Some utf8string` を返し、不正な場合は**一切ヒープ確保を行わずに** `None` を返す。
2. **既存 `from_bytes` と `std/Utf8String.tz` 内部の高速化**:
   - `is_valid`・`from_slice`・`from_bytes` の検証経路に [PR05](../../_perfs/_completed/PR05-utf-simd.md) の高速 UTF-8 バリデータ（ASCII / マルチバイト SIMD 経路、全ホスト＋WASM で 100% 同一判定）を用いる。
   - `std/Utf8String.tz` 専用の非公開組み込み（例: `Utf8String.__from_valid_slice :: own i64 -> own i64 -> ref utf8string -> utf8string` および所有バッファを検証なしで包む内部関数）を用意し、文字境界確認済みの `slice`・`trim*`・`split` や ASCII 変換済みの `to_ascii_lower`／`upper` で二重検証と 1 バイト push ループをなくす（公開 API には未検証変換を絶対に出さない）。

### 決定事項（委任で決定、2026-12-07）

- **公開 API はコンパイラ組み込み**: `as_bytes`・`is_valid`・`from_slice` は、既存の `Utf8String.to_bytes`・`from_bytes`・`decode_at` と同じく `Builtin`（`Utf8StringAsBytes`・`Utf8StringIsValid`・`Utf8StringFromSlice`）として公開し、`std/Utf8String.tz` の包み関数は置かない。理由: バイト変換の API が同じ場所にそろい、`-O0` でも呼び出しが 1 段で済む。`as_bytes` の結果の借用は、参照を返す組み込みの通常の規則（結果は参照の引数の借用を保持する）で成り立つので、`src/ownership/call_facts.rs` の登録は要らない（設計 2 は不要になった）。`from_slice` の結果 `Maybe<utf8string>` は借用を持てない型なので、引数の借用を保持しない。
- **非公開の組み込みは 2 つ**: `Utf8String.__from_valid_slice :: i64 -> i64 -> ref utf8string -> utf8string`（仕様の例のとおり）と `Utf8String.__from_valid_bytes :: [ubyte] -> utf8string`（所有バッファを検証なしで包む）。std の `Utf8String` 以外からは `E1022`。`__from_valid_slice` は呼び出し元が文字境界を確認済みでも `0 <= first <= last <= length` を符号なし比較で検査し、違反はトラップする（UTF-8 の検証はしないが、範囲外の読み出しは起こさない。`slice` では直前の検査と重なるので `-O3` で消える）。
- **std の内部**: 1 バイトずつの `Vec.push_owned` の `append_range` は、`as_bytes` のスライスを C14 の `Vec.extend_slice`（`llvm.memcpy`）へ渡す形に替えた。`slice`・`split`・`trim*` は `__from_valid_slice`、`join`・`concat`・`replace`・`repeat`（1 回の繰り返しごとに 1 回の `extend_slice`）・`to_ascii_lower`／`upper` は `__from_valid_bytes` で結果を作る。`replace` は一致の間のバイトを 1 範囲ずつ複製する。
- **効果**: `as_bytes`・`is_valid`・`__from_valid_bytes` は B1（純粋・確保なし・トラップなし）、`from_slice` は B6（確保）、`__from_valid_slice` は確保とトラップ（`TensorCodec.__of_bytes` と同じ）。`@terminates` も満たす。

## 設計

1. `src/check/builtins.rs`・`src/llvm_bulk.rs` に `Utf8StringAsBytes`・`Utf8StringIsValid`・`Utf8StringFromSlice`（および `std/Utf8String.tz` 専用の内部スライス切り出し組み込み）を追加する。
2. `src/ownership/call_facts.rs` で `Utf8String.as_bytes` が引数 0 の共有借用を結果スライスへ引き継ぐ（`Array.at` / スライス式と同じ扱い）ことを登録する。
3. 既存の UTF-8 検証ランタイム（`strings.ll` / PR05 SIMD 経路）を `is_valid`・`from_slice`・`from_bytes` で共通利用する。
4. `docs/language.md`・`Tsuzuri-Reference`・`tests/std_argument_order.rs` を更新する。

## テスト計画

- `Utf8String.as_bytes` がヒープ確保 0 回（`Alloc.count`）で動作し、一時値 `Utf8String.as_bytes (Utf8String.clone s)` を関数外へ返そうとすると `E1013` で拒否されることを確認する。
- `is_valid`・`from_slice`・`from_bytes` が有効な ASCII / 多言語 UTF-8、不正な継続バイト、過長エンコード、サロゲート半分、`0xF4 0x90 ...`、末尾切断のすべてで一致し、不正入力時の `from_slice` のヒープ確保回数が `0` であることを検証する（native / WASM、`-O0` / `-O3`、`compact` 文字列モード含む）。
- `Utf8String.slice`・`trim`・`split`・`to_ascii_lower` の全境界テスト（文字途中オフセットで `None` になるケースを含む）が維持されることを確認する。

## 受け入れ条件

- [x] `Utf8String.as_bytes`・`Utf8String.is_valid`・`Utf8String.from_slice` が実装され、借用安全性と全エッジケースの UTF-8 判定が既存仕様と完全一致する。
- [x] 不正バイト列に対する `from_slice` が確保 0 回で `None` を返し、`as_bytes` も確保・コピー 0 回で動作する。
- [x] `Utf8String.slice` 等の標準関数から 1 バイト push ループと二重 UTF-8 検証が除去されている。
- [x] `tests/std_argument_order.rs`・`docs/language.md`・`Tsuzuri-Reference` が更新・通過している（`docs/language.md` は章ファイル `docs/language/03-types-and-memory.md` を更新し、バッチトレインの統合ブランチで `node scripts/gen-docs.mjs` が組み立てる）。

## 対象外

- 不正バイト列を未検証で `utf8string` に変換する公開 `unsafe` 関数（`utf8string` の整形式不変条件を守るため公開しない）。

## 実装と検証（2026-12-07）

- 組み込み（`src/check.rs`・`src/check/builtins.rs`）: 公開の `Utf8StringAsBytes`（`Utf8String.as_bytes`）・`Utf8StringIsValid`（`is_valid`）・`Utf8StringFromSlice`（`from_slice`）と、非公開の `Utf8StringFromValidSlice`（`__from_valid_slice`）・`Utf8StringFromValidBytes`（`__from_valid_bytes`）を `Utf8StringFromBytes` の後に足し、効果（`src/effects.rs`: 決定事項のとおり）、W19 の位置（`src/pinned_rules.rs`: Escaping）、非公開の検査（`src/polymorph.rs`: `E1022`）、能力のない非公開の組み込みの一覧（`src/capabilities.rs`、57 → 59）、生成の振り分け（`src/llvm.rs` の 2 か所）に登録した。純粋な組み込みなので、`src/effects.rs`・`src/pure_rules.rs`・`src/kg/effects.rs` の固定の件数は変わらない。
- 生成（`src/llvm_bulk.rs` の `string_buffer_builtin`）: `as_bytes` は記述子の詰め直しだけ。`is_valid`・`from_slice`・`from_bytes` は PR05 の `@tz.string.validate_utf8` を 1 回呼ぶ（`from_bytes` の `try_decode_utf8` のループを置き換え、補助 `return_none_unless_utf8` を共有）。`from_slice` は検証の後でだけ `@tz.utf8string.allocate` と `llvm.memcpy`（`vector_copy_slots`）を行う。`__from_valid_slice` は範囲を検査してから同じ複製、`__from_valid_bytes` は記述子の移し替え。
- std（`std/Utf8String.tz`）: 決定事項のとおり。公開関数の型・doc テストは変えていない。
- 追加したテスト: `tests/strings.rs` に 4 件（借用の受理と拒否: `E1013` 2 例・`E1014` 3 例・`E1022` 2 例・`E1003` 1 例、`from_slice` の結果が借用を保持しないこと、パイプ・関数値・`Vec.as_slice` からの受け渡し／`@no_alloc`・`@no_trap`・`@no_copy`・`@terminates` の受理と `from_slice` の `E1031`／IR: 3 つの検証が `validate_utf8` を 1 回ずつ呼び `try_decode_utf8` を持たないこと、`from_slice` が検証の後で確保し `llvm.memcpy` で複製すること、`as_bytes` が呼び出しを持たないこと、std の 10 関数が `from_bytes`・検証を呼ばず、1 バイトの `Vec.push` が IR に残らないこと／native・wasm32 の -O0・-O3 の `tsuzuri test` 相当（Unicode 標準の表 3-7 から手で書いた 22 種の列（整形式 5、先頭のない継続バイト 3、過長 4、サロゲート 2、U+10FFFF 超と現れないバイト 3、末尾の切断 3、継続のない先頭 2）を前 0〜64 バイト・後 0〜40 バイトの ASCII で挟んだ 528 通りで 3 つの判定が一致すること、不正な `from_slice` の確保 0 回・正しい 3 バイトの確保 1 回 3 バイト・空の確保 0 回、`as_bytes` と再スライスの検証の確保 0 回、`slice`・`trim`・`join`・`replace`・`repeat`・`to_ascii_upper` が結果ごとに確保 1 回で再確保 0 回、文字の途中の `slice` が `None`））。`tests/strings.mjs` と `tests/fixtures/strings/Main.tz` に `utf8_validity`（46 の列 × 15 の配置（前置きの文字 `a`・`é`・`日`・`😀` の 0〜64 個、後置き 0〜64 バイト）＝ 690 件。期待値は WHATWG の UTF-8 復号器（`TextDecoder` の fatal）。native（追跡する確保で漏れなし）と既定の WASM の -O0・-O3 に加え、`--wasm-feature simd128` の WASM でも同じ 690 件）。`tests/std_argument_order.rs` に `ref bytes |> Utf8String.as_bytes |> Utf8String.from_slice` のパイプを 1 件。
- 実行したコマンドと結果: `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings`、`cargo nextest run --locked --lib`（829 件通過）、`cargo nextest run --locked --test suite_stdlib`（242 件通過）、`cargo clippy --test suite_stdlib -- -D warnings`、`suite_types` の `capabilities::`・`effects_alloc`（42 件通過）、`node tests/strings.mjs target/debug/tsuzuri`（-O0・-O3 とも 4633 件と trap 75 件。`TSUZURI_STRINGS=compact` でも同じ）、`node tests/compact_strings.mjs`（12 のビルドの組み合わせが一致）・`node tests/compact_strings_raw.mjs`（`TSUZURI_OBJDUMP` に Homebrew の `llvm-objdump` を指定。WASM の scalar・simd128 の -O0・-O3 で 177469 件）、`node tests/features.mjs target/debug/tsuzuri string_library`（native・WASM の -O0・-O3 通過）、`tsuzuri test --doc std` の `Utf8String`（22 件）・`Cbor`・`Json`・`Regex`・`TensorCodec`・`Unicode`・`Text`・`RegexText`（-O0・-O3 とも全件通過）、手元の E2E（native・WASM の -O0・-O3 と `TSUZURI_STRINGS=compact` で 4 件通過）、`node scripts/gen-docs.mjs --check`（0 stale）、Tsuzuri-Reference の `check-docs.mjs`（3 ページ、12 例、native の -O0・-O3 で 24 回）。
- 性能（Apple M1 Max、Homebrew clang、`tsuzuri bench -O3`、11 標本の中央値。開発版のコンパイラで作ったが、生成 IR はコンパイラのビルドの種類によらない）: 4096 バイトの混在文（`abcé日😀xy` の繰り返し）の `Utf8String.slice 0 4096` は 101 ns、旧経路と同じ「1 バイトずつの `Vec.push_owned` ＋ `from_bytes`」は 8.45 µs（約 83 倍。旧 `from_bytes` の検証は 1 文字ずつの復号で、この入力では PR05 の検証器と同程度）。1 MiB の ASCII の `is_valid` は 35.6 µs、1 文字ずつの `decode_at` のループ（旧 `from_bytes` の検証と同じ走査）は 766 µs（約 21 倍）。1 MiB の混在文では `is_valid` 1.80 ms、1 文字ずつの走査 1.89 ms で同程度（PR05 の検証器は最初の非 ASCII の窓の後をスカラーで続けるため）。4096 バイトの `from_slice` は 112 ns で `Utf8String.clone`（102 ns）と同程度（確保 1 回と `llvm.memcpy`）。CI に速度の閾値は入れない。
- 更新した文書: `docs/language/03-types-and-memory.md`（`string` と `utf8string` の節: 借用・非消費検証 API の表、借用規則、整形式の判定、効果、std 関数が再検証しないこと、`from_bytes` の検証器）、`docs/architecture/04-ownership-and-lowering.md`（文字列の lowering）、`docs/architecture/02-build-cache-and-platform.md`（位置で読む組み込みの一覧）。Tsuzuri-Reference の `docs/stdlib/text/utf8string.md`（要点・引数の順序・切り出しの節・新しい節「バイト列の借用と非消費の検証」）、`docs/syntax/strings.md`、`docs/stdlib/text/text.md`。
- 変更したファイル: `src/check.rs`、`src/check/builtins.rs`、`src/effects.rs`、`src/pinned_rules.rs`、`src/polymorph.rs`、`src/capabilities.rs`、`src/llvm.rs`、`src/llvm_bulk.rs`、`std/Utf8String.tz`、`tests/strings.rs`、`tests/strings.mjs`、`tests/fixtures/strings/Main.tz`、`tests/std_argument_order.rs`、上の文書、このチケット。
