# PR09: 配列・スライス・`Vec`・文字列の `.length >= 0` 不変条件の LLVM 伝達

| 項目 | 内容 |
| --- | --- |
| ID | PR09 |
| 分類 | 実行速度（LLVM 境界検査除去・LoadCombine・自動ベクトル化） |
| 優先度 | P1（言語仕様・API を変えずに既存の全コードの生成命令を改善できる） |
| 規模 | S |
| 依存 | [PR01](PR01-ownership-facts.md), [F12](../../_features/_completed/F12-bounds-check-elimination.md) |
| 後続 | [PR10](PR10-bounds-check-assert-mask-and-field-length.md), [PR31](../PR31-wasm32-padded-descriptor-reloads.md) |
| 関連 | [PR02](PR02-integer-ranges.md), [D18](../../_features/_completed/D18-unaligned-byte-word-load-store.md) |
| 状態 | done |
| 起票 | 2026-12-06（`roc-deflate` を参考にした DEFLATE 実装と `libdeflate` v1.25 の比較検証・ARM64 逆アセンブルから起票） |
| 承認 | 不要（意味論・トラップ・ABI を変えない内部 LLVM IR の事実付与） |
| 改善する劣位 | 内部関数で配列・スライスの長さ `len` が非負（`0 <= len <= i64::MAX`）であることを LLVM が知らず、`pos <= data.length - N` のような範囲判定から後続の境界検査を消せず、LoadCombine（4/8 バイト結合ロード）も失敗する |
| 主な影響ファイル | `src/llvm/emitter_expr.rs`, `src/llvm.rs`, `src/llvm_facts.rs`, `tests/bounds_checks.rs`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/control`, `benchmarks/bounds_shapes`, バイト列スキャン／ハッシュチェーン走査の小規模カーネル（native `-O3` および WASM `-O3`） |

## 目的

配列 `[T]`・スライス（`ref [T]`・`ref mut [T..]`）・`Vec<T>`・`string`・`utf8string` の長さフィールドは、言語の不変条件として常に非負（`0 <= len <= i64::MAX`）である。この事実を内部関数の LLVM IR へ `!range` メタデータまたは `@llvm.assume` で伝達し、利用者が関数入口に手動で `assert (xs.length >= N)` を書かなくても LLVM の境界検査除去・LoadCombine・ループベクトル化が機能するようにする。

## 現状

- `export` 関数の公開 ABI 入口（`src/llvm_abi.rs`）では、ホストから受け取るバッファ記述子の長さに対して負値チェック（`tbnz x1, #0x3f, trap`）が入るため、公開ラッパー直下では LLVM が `len >= 0` を知る。
- 一方、内部関数では配列・スライス記述子 `{ ptr, i64 }` の長さ（`extractvalue ..., 1` や引数経由のロード）に非負の事実が付かない。
- `roc-deflate` 相当の DEFLATE 実装を Apple M1 Max（Apple Clang 21、`-O3`）で逆アセンブルした結果、内部関数 `hc_longest_match` 内で `if pos >= 0 && pos <= data.length - 4` と書いても、LLVM は `data.length < 0` による `data.length - 4` のアンダーフローを否定できず、4 バイト合成が単一の `ldr w` に結合されず 4 回の `ldrb` ＋ 6 回の境界検査（20 命令超）に残った。
- 関数入口に `assert (input.length >= 4)` 等を手動追加するだけで、同箇所が単一の `ldr w` へ縮退し、`canterbury.bin` の L1 圧縮が `178.0 → 240.2 MB/s`（+35%）、L6 が `67.3 → 82.9 MB/s`（+23%）へ改善した。
- `@llvm.assume(i1)` の宣言と発行自体は `src/llvm_control.rs` の `narrow_range_loop` で既に使用実績がある。

## 仕様（案）

- コレクション・文字列記述子から長さを取り出す箇所（および内部関数の配列・スライス・文字列・`Vec` 引数の入口）で、値が `0 <= len <= i64::MAX` であることを LLVM へ伝える。
  - メモリ上の `load i64` には LLVM IR の半開区間メタデータ `!range !{i64 0, i64 -9223372036854775808}`（符号付き非負全範囲 `[0, 2^63)`）を付与する。
    - **2026-12-07 改訂（委任で決定）**: 記述子は常に集成体（`load %tz.array, ptr ...` の後の `extractvalue ..., 1`）で読まれ、長さだけを `load i64` で読む箇所はコンパイラにない。LLVM の `!range` は整数（とそのベクトル）の `load` にしか付けられないので、この方式は採らない。
  - 値渡し／参照渡しの記述子から `extractvalue { ptr, i64 } %arg, 1` で得た SSA 値には、関数の入口など一度だけ `@llvm.assume(i1 %nonneg)` を出すか、対応 LLVM で `range(...)` 属性を付与する（同梱 Clang / LLVM 21 の挙動と IR サイズへの影響を確認して選定）。
    - **2026-12-07 改訂（委任で決定）**: `range(...)` 属性も整数の引数・戻り値にしか付けられず、記述子の引数は集成体なので、`@llvm.assume(icmp sge i64 %len, 0)` を採る。書く位置は (1) 内部関数の本体の先頭で、記述子型の引数ごとに 1 回（ループの頭の phi `%pN` について書くので self tail call の各回でも成り立つ）、(2) `.length` の読み出し（`TypedExprKind::Length`・`StringLength`）、(3) `Vec.length` の組み込み、の 3 か所。(2)・(3) はメモリから読んだ記述子（`ref Vec`・`ref string`・record の欄）や呼び出しの結果の長さを覆う。境界検査の箇所（`checked_element_pointer`）には書かない（wasm32 の `ref Vec` で試したが、残る検査の原因は事実の欠如ではなく再読み込みの不一致で、効果がなかった）。リストの長さも同じ不変条件なので含める。
- 意味論（正常時の値・トラップの有無と位置・評価順序・所有権）は一切変えない。
- `-O0`・`--backend fast` のビルド速度や出力サイズを悪化させないよう、命令が増える経路は `-O1` 以上に限定する（メタデータのみの付与なら最適化水準に依らずコストは極小）。
  - **2026-12-07 改訂（委任で決定）**: IR は最適化水準によらず同じに保ち、事実はどの水準でも書く。コード生成は `llvm.assume` もその条件だけに使う `icmp` も出力しないので、`-O0` の機械語は native と WebAssembly のどちらでも変わらない（実測で object の大きさが同じ）。`--backend fast` は `llvm.assume` を読み飛ばす（`crates/tsuzuri-fast-backend/src/parse.rs` の `SKIPPED_INTRINSICS`）。水準で IR を分けると、ドライバーとキャッシュに `suppress_closure_inlining` と同じ分岐が要り、得るものがない。

## 設計

1. 対象ツールチェーン（macOS / Linux / Windows / WASM の LLVM 21 系）で `load` の `!range`、`@llvm.assume`、および引数属性 `range(...)` の受理と `-O3` での LoadCombine・CVP・SCEV 効果を確認する。
2. `src/llvm_facts.rs` と `src/llvm/emitter_expr.rs`（`TypedExprKind::Length`・`checked_element_pointer`・`array_slice`・内部関数入口）で、重複なく決定的に事実を付与する位置を決める。
3. `src/llvm_dedup.rs`（PB15/PB30）および `src/llvm_split.rs`（PB07）がメタデータ番号や属性を正しく扱うことを確認する。
4. 公開 ABI（ホストから負の長さを渡す不正入力を入口でトラップする検査）は絶対に省略せず、検証を通過した後の内部表現でのみ不変条件を表明する。

## テスト計画

- 内部関数で `pos >= 0 && pos <= data.length - 4` / `data.length - 8` を書いた場合に、`-O3` の生成 IR・オブジェクトで余分な境界検査が消え、4/8 バイトロードが単一ロードへ結合されることを `tests/bounds_checks.rs` で検証する。
- 公開 ABI へ負の長さを渡す既存テストが引き続きトラップすることを確認する。
- native・WASM の `-O0`・`-O3`、全 5 ホスト（CI）で既存テストと IR 決定性を確認する。
- `benchmarks/bounds_shapes`・`benchmarks/control` とバイト列スキャンカーネルで前後計測を行う。

## 受け入れ条件

- [x] 内部関数の配列・スライス・`Vec`・文字列の長さに対して非負の事実が LLVM へ渡され、手動 `assert (xs.length >= 0)` なしで `pos >= 0 && pos <= xs.length - 4` 内の境界検査除去およびロード結合が機能する。（native はすべて。wasm32 の `ref Vec` だけは詰め物のある集成体の再読み込みが原因で検査が残り、[PR31](../PR31-wasm32-padded-descriptor-reloads.md) として起票）
- [x] 公開 ABI の負長トラップを含む既存の境界検査・トラップ位置テストがすべて維持される。
- [x] 全テスト（native / WASM、`-O0` / `-O3`）が通り、IR 出力が決定的である。（この Mac の全 Rust テストと関係する Node の suite。5 ホストの CI はバッチトレインの PR で確かめる）
- [x] `-O0` ビルド時間および既存ベンチマークに有意な退行がない。

## 対象外

- 算術演算への無条件の `nsw`／`nuw` 付与（[PR02](PR02-integer-ranges.md) の範囲）。
- 利用者定義の整数型の値域制約や、`unsafe` な未検査添字 API の導入。

## 実装と検証（2026-12-07）

### 実装

- `src/llvm_facts.rs`: `has_length_word`（Tsuzuri の型で記述子を判定。`Maybe<[T]>`・`Maybe<string>` は `None` が負の長さのニッチなので除く）、`FunctionEmitter::assume_length`（`icmp sge i64 <語>, 0` と `call void @llvm.assume(i1 ...)`、宣言は `intrinsics` の集合で 1 つ）、`assume_parameter_lengths`（内部関数の本体の先頭で、記述子型の引数ごとに 1 回）。`memory_free_call` に `llvm.assume` を足し、PR01 のメモリ効果の要約と戻り値の `noundef` を事実が消さないようにした（Clang も `__builtin_assume` を含む `const` 関数に `memory(none)` を付ける）。副作用として、narrow な範囲ループ（以前から `llvm.assume` を使う）を持つ scalar 関数も、`defined_result` の条件を満たせば戻り値に `noundef` を得る（仮定は構成上つねに真で、poison を作らない）。
- `src/llvm/emitter_expr.rs`: `emit` の本体の前で `assume_parameter_lengths`、`TypedExprKind::Length`・`StringLength` の `extractvalue` の後で `assume_length`（PR12 と競合しないよう、長さを読む 3 か所だけを変更）。
- `src/llvm_bulk.rs`: `Vec.length` の組み込みで `assume_length`。
- 公開 ABI のラッパー（`tz_*`・`tz.callback.*`）は `auxiliary` で作るので事実を持たず、従来どおり `icmp ule`（負の長さも拒む）で検査してから内部関数を呼ぶ。

### 委任で決定

- `!range` と `range(...)` は使わない（仕様の改訂の注を参照）。LLVM の制約で集成体には付けられない。
- 事実は最適化水準によらず書く（仕様の改訂の注を参照）。`-O0` の機械語は native・wasm32 とも PR09 の前と同じ（`-O0` の object の大きさを比較）。
- リストの長さも含める（`.length` は同じ `Length` の経路で、不変条件 I2 により長さは負でない）。`Vec` は容量に事実を付けない（長さだけ）。
- 境界検査の箇所には書かない。wasm32 の `ref Vec` で残る検査は事実の欠如ではなく、詰め物のある集成体の再読み込みが統合されないことが原因で、試しても消えなかった（[PR31](../PR31-wasm32-padded-descriptor-reloads.md) として起票）。

### 既存テストへの影響

- `tests/bounds_checks.rs` の `range_proofs_add_no_llvm_facts` は「IR に `llvm.assume` と `!range` がない」を検査していた。意図（F12 の証明が未定義動作を招きうる事実を足さない）を保ち、「`!range` がなく、`llvm.assume` はすべて PR09 の長さの事実（`extractvalue %tz.<記述子> ..., 1` に対する `icmp sge ..., 0`）」に改めた（`assumes_beyond_lengths`）。
- `tests/compact_strings.rs` の `raw_word_uses`（compact 形式で長さの語を数として使っていないかを見る lint）は、語の符号の検査として `icmp slt <語>, 0`（`Maybe<string>` のニッチ）だけを許していた。PR09 の `icmp sge <語>, 0` も符号の検査なので許可に加えた。
- `tests/strings.rs` の `module_length_functions_borrow_and_reuse_property_lowering` は `String.length` の本体に `call ` がないことを検査していた。実行時の呼び出しがないという意図を保ち、`call void @llvm.assume(` だけを許した。
- `tests/features.mjs` の `bounds_checks` の `inspect` も同じ理由で、PR09 の長さの事実を除いてから `llvm.assume`・`!range`・旗がないことを検査する（`withoutLengthFacts`）。

### 追加したテスト

- `tests/bounds_checks.rs` の `lengths_are_assumed_not_negative_after_the_public_checks`: native と WASM の IR で、記述子の引数の事実が本体の先頭（phi の直後）に 1 回あること、`ref string`・`Vec.length` の読み出しに事実があること、公開ラッパー `tz_total` に事実がなく `icmp ule i64 %arg0_len, ...` の検査が残ること、`llvm.assume` の宣言が 1 つで、すべての `llvm.assume` が長さの事実であること。
- 同 `llvm_removes_the_checks_that_a_guarded_length_covers`: 6 つの関数を `noinline` にして Clang `-O3` を通し、`pos <= length - 4`／`- 8`／`- 2` で守った読み出し（`ref [ubyte]` の 4・8 バイト、所有する `[ubyte]`、`ref Vec<ubyte>`、`ref string`）の境界検査がすべて消え、守りの足りない対照（`length - 3` で 4 バイト）には残ることを native と WASM の IR で、4・8 バイトの読み出しが 1 回（`i64.load32_u`・`i64.load`）になることを WebAssembly の asm で確かめる。wasm32 の `vec4` は例外（PR31）。
- 2 つのテストは PR09 の前のコンパイラ（ソースを戻した木）では失敗する（`slice8` は 8 つの検査が残る）。

### 検証

- `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings`: 成功。
- `cargo nextest run --locked --test suite_numeric`: 184 件成功（`bounds_checks::` は 7 件。追加 2 件）。`TSUZURI_CLANG` を Homebrew の Clang 23 にした実行と、`TSUZURI_STRINGS=compact` の実行でも 7 件成功。
- `cargo nextest run --locked --lib`: 829 件成功。
- `cargo nextest run --locked --workspace --no-fail-fast`: 4,154 件中、失敗は `gpu_spirv::integer_kernels_match_the_reference_on_a_vulkan_device`（この Mac の `main` でも失敗する既知の G71）と、上の 2 件の string の検査（修正後に `suite_stdlib` の 231 件がすべて成功）。
- `node tests/features.mjs target/debug/tsuzuri <suite>`（native と WASM の `-O0`／`-O3`）: `bounds_checks`（`TSUZURI_RANGE_FLAGS=proven` でも）、`value_layout`（`Maybe<[T]>`・`Maybe<string>` のニッチ）、`vec`、`slices`、`mutable_slices`、`in_place_writes`、`maybe_result`、`string_library`、`param_facts`、`array_bulk`、`fixed_arrays`、`chars` がすべて成功。`node tests/compact_strings.mjs`・`node tests/control.mjs`（711 件）も成功。
- `node scripts/gen-docs.mjs --check`: 成功（集約した `docs/language.md`・`docs/architecture.md` はバッチトレインの統合で更新するため戻した）。

### 計測（Apple M1 Max、Apple Clang 21、`--release` のコンパイラ。前後とも同じ木でソースだけを戻して作った）

- 計測した時間帯は他の作業が同じ機械で動いていた（load average 70〜115）。時間は交互に実行した標本の最小値で比べる。
- `benchmarks/length_facts`（今回追加。DEFLATE の `longest_match` の形の hash chain の探索、1 MiB のテキスト風の入力、候補 16 個まで）、native `-O3`: 124.5 ms → 99.5 ms（12 標本の最小。中央値 126.3 → 100.8 ms、−20%）。チェックサムは同じ。最適化後の IR の `llvm.trap` の呼び出しは 24 → 15、AArch64 の asm は `ldrb` 16 → 10、レジスター添字の `ldr w` 0 → 12、`brk` 3 → 2。検査の出口が減ったループを LLVM が展開・複製するので、`__TEXT` は 984 → 1,416 バイトに増える。
- 同 wasm32 `-O3`（Node.js 20 の V8、7 回の最小）: 156.1 ms → 126.0 ms（−19%）。`.wasm` は 4,284 → 3,986 バイト。
- `benchmarks/bounds_shapes` `-O3`: asm はラベル名を除いて同じ（公開の入口が長さを検査済みなので、PR09 の事実は何も足さない）。`-O0` の object も同じ大きさ。
- `benchmarks/control`（`run-control.mjs --baseline`、15 標本の中央値）: 16 種目の比（前／後）は 0.988〜1.011 で、差は雑音の範囲。`benchmarks/control` の `-O3` の object は同じ大きさ（3,872 バイト）。
- `-O0` の機械語: `benchmarks/length_facts`・`bounds_shapes`・`control`・`apps` の `-O0` の object の `__TEXT` は前後で同じ（22,364・20,044・26,580・138,924 バイト）。
- IR の大きさ（`--emit llvm -O3`）: `benchmarks/apps` +1.1%、`tests/fixtures/slices` +1.1%、`vec` +1.4%、`string_library` +2.1%、`array_bulk` +2.7%、`benchmarks/build/generate.mjs --modules 200` +0.06%。
- ビルドの CPU 時間（`/usr/bin/time` の user + sys、5 回）: 200 モジュールの `-O0` は中央値 2.21 s → 2.17 s、`benchmarks/apps` の `-O0` は 0.32 s → 0.32 s、`-O3` は 0.61 s → 0.62 s。有意な差はない。
- x86_64 の速度は実機がなく未計測。

### 更新した文書

- `docs/architecture/03-frontend-and-types.md`: 「境界検査の省略」の `llvm.assume`・`!range` の記述を実際の挙動に直し、新しい節「長さの非負の事実（PR09）」（位置・Tsuzuri の型での判定・公開 ABI・メモリ効果の要約・`-O0` の機械語・wasm32 の限界・検証のコマンド）を足した。
- `docs/architecture/01-overview-and-principles.md`: モジュール表の `src/llvm_facts.rs` の行。
- `docs/language/05-control-and-expressions.md`: `.length` の段落に、長さが常に 0 以上であることを LLVM に伝え、`-O2` 以上で守った読み出しの検査を除けること。
- Tsuzuri-Reference: `docs/stdlib/collections/array.md`（境界検査の除去の段落の後）。
- `docs/benchmarks.md`・`_perfs/README.md` はバッチトレインの統合で更新する。

### 変更したファイル

- コンパイラ: `src/llvm_facts.rs`、`src/llvm/emitter_expr.rs`、`src/llvm_bulk.rs`
- テスト: `tests/bounds_checks.rs`、`tests/compact_strings.rs`、`tests/strings.rs`、`tests/features.mjs`
- 計測: `benchmarks/length_facts/Main.tz`、`benchmarks/length_facts/bench.c`（新規）
- 文書: `docs/architecture/01-overview-and-principles.md`、`docs/architecture/03-frontend-and-types.md`、`docs/language/05-control-and-expressions.md`
- チケット: `_perfs/PR09-collection-length-nonnegative-facts.md`（`_perfs/_completed/` へ移動）、`_perfs/PR31-wasm32-padded-descriptor-reloads.md`（新規）
