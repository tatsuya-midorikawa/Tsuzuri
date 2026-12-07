# PB32: PB30 の後に残る、同一生成関数の統合のパスの時間（`emit` 段の 3% の目標）

| 項目 | 内容 |
| --- | --- |
| ID | PB32 |
| 分類 | ビルド速度（`-O1` 以上の単一モジュールのビルドの `emit` 段） |
| 優先度 | P3 |
| 規模 | M |
| 依存 | [PB30](PB30-dedup-without-reparsing-the-ir.md), [PB28](PB28-dependency-body-skipping-in-builds.md)（PB28 が `src/llvm.rs`・`src/llvm_split.rs` を変えるので、その後に着手する） |
| 後続 | – |
| 関連 | [PB15](PB15-deduplicate-identical-generated-functions.md), [PB22](PB22-single-pass-ir-emission-without-post-scans.md) |
| 状態 | done（2026-12-07） |
| 起票 | 2026-12-06（PB30 の完了時に、届かなかった目標を分けた。PB30 の D4、委任で決定） |
| 承認 | 不要（出力の IR を 1 byte も変えない内部最適化） |
| 改善する劣位 | PB30 の後も、同一の生成関数がないプログラムで統合のパスが `emit` 段の 6% 程度を使う。「重複なし 200 モジュール」の `build -O3 --no-cache --no-kg` で、パスは 2.33 ms、`emit` 段は 37.0 ms（6.3%。load average 約 11、12 回の中央値）で、PB15 からの目標「3% 以下」に届かない |
| 主な影響ファイル | `src/llvm_dedup.rs`, `src/llvm_split.rs`, `src/llvm.rs`, `tests/polymorphism.rs`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | PB30 と同じ。「重複なし 200 モジュール」と PX03 の合成 200・1,000 モジュールの `build -O3 --no-cache --no-kg` の `emit` 段と、パスの時間 |

## 現状（PB30 の完了時に確認）

- PB30 は案 B を採った。候補は関数だけから選び、関数は `define ` の行で分けた断片ごとに作業スレッドで読み、ほかの実体は 3 段の鍵を共有する候補が残ったときだけ記録した位置から読む（[PB30 の D1〜D3](PB30-dedup-without-reparsing-the-ir.md#決定事項)）。
- PB30 の 1 スレッドの内訳（LTO なしの release）は、関数の読み取りと 1 段目の鍵が 4.1 ms、2 段目の鍵が 2.1 ms、3 段目が 1.3 ms で、10 スレッドでは計 2.8 ms だった。残る時間は、IR のテキストの関数の範囲を求める走査と、鍵の計算である。
- 同一の組があるプログラムでは、実体の終わりを、関数の読み取りのときと実体を読み直すときの 2 回求める（合成 1,000 モジュールの IR で約 5 ms、1 スレッドのとき）。除くには `llvm_split::parse_entities_into` を実体ごとの関数に分ける必要がある。
- PB30 が採らなかった案 A（`emit_program` の後処理を関数単位の書き換えに寄せ、emitter が後処理の後の関数・大域変数・定数の範囲を渡す）は、走査そのものをなくせる。PB30 では、PB28 が同じ `src/llvm.rs` を変える最中だったので採らなかった。

## 仕様（案）

- PB28 が `main` に入った後に、次を出力を変えないことを条件に比べる。
  - A: PB30 の案 A。`limit_worker_inlining` の後に同一になる組を取りこぼさないことを、[PB30](PB30-dedup-without-reparsing-the-ir.md) の「現状」の条件で確かめる。
  - C: `parse_entities_into` を実体ごとの関数に分け、関数の読み取りが求めた実体の終わりを、実体を読み直すときに使う。
- 出力の IR は PB30 の後と 1 byte も変えない。PB30 と同じく、`examples/`・`tests/fixtures/`・`benchmarks/` の全プロジェクトの `--emit llvm` の出力と、Clang に渡す IR（`TSUZURI_CLANG` に置いた記録用の wrapper で写す）を前後で比べる。
- 計測は、2 つのコンパイラを交互に走らせ、load average を記録する。PB30 の計測の 1 つは load average 102〜161 の下で、作業スレッドに分けた段がコアを待つ時間を含んでいた。

## 受け入れ条件

- [x] 「重複なし 200 モジュール」の `-O3` で、パスの時間が `emit` 段の 3% 以下。2.70 → 1.17 ms、`emit` 段の 6.2% → 2.7%（「実装と検証」）。
- [x] 全構成の IR が前後で同一。
- [x] T1・T2 が通る。

## 対象外

- 統合の判定そのものの変更（PB15 の範囲）。

## 決定事項

| ID | 決定 | 理由（採らない案を含む） | 状態 |
| --- | --- | --- | --- |
| D1 | 仕様の案 A・C のどちらも採らず、PB28 の後の `main` で測って見つけた重い処理を `src/llvm_dedup.rs`・`src/llvm_split.rs` の中で軽くする（D2〜D5） | 着手時の計測（「重複なし 200 モジュール」、コマンドラインと同じ 8 スレッド）では、パス 2.35 ms のうち関数の読み取りと 1 段目の鍵が 1.35 ms、2 段目が 0.53 ms、3 段目が 0.37 ms で、1 スレッドでは 1 段目の鍵（名前ごとに `Vec` と `String` を 3 回確保する）だけで 1.5 ms、2・3 段目の字句の走査（局所名も切り出す）が 3.1 ms だった。A は PB22 の後も `src/llvm.rs` のテキスト全体の後処理（`reuse_pure_calls`・`limit_worker_inlining`・`unique_declarations`・`with_vector_alignment`・probe）すべてに関数の範囲を引き継がせる必要があり、なくせるのは関数の範囲の走査だけで鍵の計算は残る。C は同一の組があるプログラムの読み直しだけを減らすので、目標の「重複なし」には効かない | 委任で決定（2026-12-07） |
| D2 | 鍵の字句の走査は、局所名と、字句を始めない byte を 8 byte ずつ読み飛ばす `scan_global` を使う。通し番号を除いた名前の鍵は、名前を書かずに部分ごとに `Key` へ流し込む（`Stream`、`serial_free_parts`）。`classify` は通し番号の判定を `Vec` なしで行い、`.$test.` の照合に検索器を作らない。`bracket_depth` は文字列と注釈のない行を分岐なしで数える | どれも鍵と字句と括弧の値を変えない（局所名の byte は `@`・`#`・`!`・`"`・`;` を含まず、`%"…"` の引用符は `scan` でも文字列）。鍵の値が同じなので、候補の絞り込みは前と同じになる。単体テストが `scan` との字句の一致、`Key::bytes` との一致、手で数えた括弧の数を確かめる | 委任で決定（2026-12-07） |
| D3 | 鍵を 3 段から 2 段にする。名前の鍵を skeleton の種にしたものを 1 つ目の鍵とし、関数を読む作業スレッドが求める。2 つ目の鍵（`callees`）は、候補の呼び出し先を、名指す候補が 1 つ目の鍵を共有するかどうかによらず、その 1 つ目の鍵で表す | skeleton は名前の鍵を種にするので、skeleton を共有する候補は名前の鍵も共有する（64 bit の衝突を除く。衝突は候補を足すだけで、最後の SHA-256 の比較が判定する）。同一のものがない候補の 1 つ目の鍵はその候補だけのものなので、名前で表したときと同じに分かれる。3 つの合成テキストで、2 つ目の鍵まで残る候補の数は前と同じ（4,000・1,606・6,518 と 0・1,206・4,518） | 委任で決定（2026-12-07） |
| D4 | テキストを作業スレッドあたり 4 つの断片に分け、呼び出し元のスレッドが断片を順に受け取りながら名前の表と 1 つ目の鍵の数え上げを進める。関数は断片ごとの表のまま持ち、2 つの鍵を共有する候補が残ったときだけ 1 つにまとめる。表は 512 byte に 1 項目で予約する | 断片が作業スレッドの数と同じだと、候補の多い断片を読む作業スレッドを他が待つ。断片を受け取った後に名前の表を作ると、その 0.2 ms が逐次に残る。1 回だけ呼ばれる実際のビルドは新しいメモリーへの最初の書き込みで 0.1〜0.3 ms 長くかかるので、関数（1 つ 128 byte）を 1 つの表に写さず、表を項目の数に近い大きさにする（256 byte に 1 項目では 2 の冪に切り上げて項目の約 4 倍になった）。採らない案: 1 つ目の断片の関数の数から予約する（重複なし 200 モジュールは先頭の約 1.4 MB に大きい関数 404 個だけが並び、そこから見積もった表は何度も大きくし直された） | 委任で決定（2026-12-07） |
| D5 | 2 つ目の鍵を、断片を読んだのと同じ `ordered_for_each` の項目（断片ごとに 1 つ）で求める。その項目は、呼び出し元のスレッドがすべての断片を受け取って 1 つ目の鍵を共有する候補を決めるまで待つ（`Entered`）。断片が読めなかったとき・呼び出し元のスレッドが panic したとき（`Release`）は、待っている作業スレッドを空の結果で終わらせる | 作業スレッドを起動する並列の段は、仕事がなくても 8 スレッドで約 0.13 ms かかる。断片の項目はすべて 2 つ目の鍵の項目より先に取られ、断片を読む作業スレッドは待たないので、すべての断片が読まれ、待ちは必ず終わる。作業スレッドが 1 つのときは、呼び出し元のスレッドが項目を順に計算するので待たない。採らない案: 汎用のスレッドプールを足す（チケットの範囲を超える抽象化） | 委任で決定（2026-12-07） |

## 実装と検証（2026-12-07）

### 実装した範囲

- `src/llvm_split.rs`: `scan` の本体を `scan_tokens::<LOCALS>` にし、局所名を報告しない `scan_global` を足した（`next_global` が `@`・`#`・`!`・`"`・`;` を 8 byte ずつ探す）。`first_symbol` も同じ読み飛ばしを使う。`bracket_depth` は文字列と注釈のない行を分岐なしで数える。`component_ranges` を `components` の反復子から作り、`classify` は通し番号の判定を反復子で行い、`.$test.` を `rsplit_once('.')` と `strip_suffix` で照合する。`without_serials` を `serial_free_parts` から作る（D2）。
- `src/llvm_dedup.rs`: 1 つ目の鍵 `key`（名前の鍵を `Stream` で求め、skeleton の種にする）を断片を読む作業スレッドが求める（D3）。`functions_in` は断片（作業スレッドあたり 4 つ）と 2 つ目の鍵の項目を 1 つの `ordered_for_each` で処理し、呼び出し元のスレッドが断片を受け取りながら名前の表と鍵の数え上げを進める（D4・D5）。関数は `Functions` の断片ごとの表に持ち、`into_parsed` が同一の組の候補が残ったときだけ 1 つにまとめる。断片が読めないときは、前と同じくテキストを 1 つの断片として読み直す。`callees` は自身の名前を表を引く前に比べ、候補の呼び出し先を 1 つ目の鍵で表す。
- 統合の判定（PB15 の範囲）と `src/llvm.rs`・`src/driver.rs` は変えていない。
- テスト: `src/llvm_split.rs` の単体テスト 2 件と追記 1 件（`scan_global` と `scan` の字句の一致を、境目の位置を 16 通りずらした 9 つのテキストで確かめる。括弧の数え方。`without_serials`・`component_ranges`・`classify` の空の部分・括弧の中の点・`$test.` の境界）、`src/llvm_dedup.rs` の単体テスト 3 件と変更 1 件（`Stream` と `Key::bytes` の一致をすべての分け方で確かめる。`key` と名前を書いて求めた鍵の一致。呼び出し元のスレッドの panic で待っている作業スレッドが終わること。断片の数 1〜96 と作業スレッドの数 1〜4 の組で、候補と 2 つ目の鍵が 1 つの断片のときと一致すること）。期待値は `scan`・`Key::bytes`・`without_serials` の元の計算と、手で数えた値から作った。

### 受け入れ条件の結果

| 条件 | 結果 |
| --- | --- |
| 「重複なし 200 モジュール」の `-O3` で、パスが `emit` 段の 3% 以下 | 達成。パスは 2.70 → 1.17 ms（中央値、12 回ずつ交互、load average 3.2〜3.4）、`emit` 段の 6.2% → 2.7%。同一の組がある合成 200・1,000 モジュールも 20.99 → 18.97 ms、96.16 → 88.74 ms |
| 全構成の IR が前後で同一 | 達成。248 プロジェクト × 10 構成（PB30 と同じ）の 2,066 ファイル、unit に分ける 2 構成（`-O0` の分割、`--lto thin`）の 496 のビルドの unit の IR 3,020 ファイル、断片に分けて読む 3 つの合成プロジェクトの `-O3`・`-Os` を `TSUZURI_THREADS` の 3 通りで、と合成 2 つの unit への分割 |
| T1・T2 が通る | 下の「実行した検証」 |

### 計測

[docs/benchmarks.md](../../docs/benchmarks.md#同一生成関数の統合の鍵と作業スレッドの組み直しpb322026-12-07) に表と段階ごとの値と条件を書いた。計測のために、パスの時間を標準エラーに書く一時的な計装（`src/driver.rs`）と、書き出した IR で段ごとの時間を測る一時的なテストを使った（どちらもコミットしていない）。

### 実行した検証

macOS 27.2.1（Apple M1 Max）、Apple Clang 21.0.0。基準は `main` の最新の `ci.yml`。

- `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`: 差分・警告 0 件。
- `cargo nextest run --locked --workspace`: 4,152 件のうち 4,151 件が通過。残る 1 件（`gpu_spirv::integer_kernels_match_the_reference_on_a_vulkan_device`）は、Vulkan の device がある機械での `main` の既存の失敗で、G67 が足した 32 bit のカーネル 3 件を期待値が数えていない。PB32 は GPU のカーネルと検査を変えていないので、[G71](../../_features/_completed/G71-gpu-spirv-integer-kernel-count-after-g67.md) に起票した。
- `cargo nextest run --locked --lib`（統合と字句の単体テスト）: 17 件。`cargo nextest run --locked --test suite_types polymorphism::`: 44 件。
- `node tests/codegen_units.mjs target/debug/tsuzuri`: 32 件（DWARF の検査は `llvm-dwarfdump` がないので skip）。
- 出力の同一性: 上の「受け入れ条件の結果」。比べたコンパイラは計測と同じ 2 つ。

### 更新した文書と変更ファイル

- コンパイラ: `src/llvm_dedup.rs`、`src/llvm_split.rs`
- テスト: 両ファイルの単体テスト
- 文書: `docs/architecture.md`・`docs/architecture/02-build-cache-and-platform.md`（「単一モジュールでの同一生成関数の統合（PB15）」の鍵の段落とテストの段落）、`docs/benchmarks.md`（PB32 の節と、PB30 の節からの参照）、`_perfs/README.md`、[PB30](PB30-dedup-without-reparsing-the-ir.md)・[PB33](../PB33-on-demand-closure-adapters.md) のリンク
- `docs/language.md`・`Tsuzuri-Reference`: 更新なし。利用者に見える動作（IR・フラグ・診断・言語の意味）は変わらない
