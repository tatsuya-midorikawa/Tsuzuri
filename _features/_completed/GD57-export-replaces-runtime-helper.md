# GD57: `export def bid64_mul` のように、公開名がランタイムの内部関数と同じになると、`-O0` では関係のない計算の結果が黙って変わり、既定の設定ではビルドできない

| 項目 | 内容 |
| --- | --- |
| ID | GD57 |
| 分類 | 不具合（黙って間違った値・メモリの破壊・正しいプログラムをビルドできない。シンボル名の衝突） |
| 優先度 | P1（`check` は通り、`-O0` では利用者の関数がランタイムの関数の代わりに呼ばれて、間違った値を出力するか、不正なアドレスに書く。既定の設定では clang の内部のメッセージで失敗し、原因が公開名だと分からない。当たる名前は 229 個で、`math_tan`・`math_sin`・`fix_parse` のような普通の名前を含む） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW16](../../_perfs/_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) |
| 関連 | E05・PR04・D17・PM05・PB05・PB48 |
| 親 | [PW16](../../_perfs/_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) |
| 状態 | done |
| 起票 | 2026-12-23（公開 ABI の名前と `src/runtime/` の定義を突き合わせて見つけ、別の担当が最初から再現して確かめた。229 個の名前は、起票のときに 1 つずつビルドして数えた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64 と wasm32。「進め方」1・2・4・5 の D1 の既定案の修正は、ソースの複製に当てて試した。`.ll` は、生成スクリプトを使わずに文字列の置き換えで直した。リポジトリのテスト全体は実行していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。ランタイムの関数の名前を `tsuzuri_` に変え、利用者の公開名を制限しない |
| 影響 | `export def` を持つプログラムとライブラリの `run`・`build`。すべてのターゲット。間違った値とメモリの破壊は、`-O0` が使う高速バックエンドだけ。それ以外は `E2002` |
| 主な影響ファイル | `src/runtime/numeric.c`, `src/runtime/numeric.ll`, `src/runtime/math.c`, `src/runtime/math_ext.c`, `src/runtime/math.ll`, `src/runtime/heap-small.c`, `src/runtime/heap-small.ll`, `src/runtime/heap-small-native.ll`, `src/runtime/generate_math.py`, `src/runtime/generate_heap.py`, `src/llvm.rs` と `src/llvm_*.rs`・`src/llvm/`, `src/runtime_cache.rs`, `src/driver.rs`, `src/driver/prune.rs`, `src/abi.rs`, `scripts/toolchain/runtime.mjs`, `crates/tsuzuri-fast-backend/src/module.rs`, `tests/host_abi.rs`, `tests/fast_backend.mjs`, `tests/fixtures/export_runtime_names/Main.tz`（新規）, `docs/language/06-numerics-recursion-abi.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
export def bid64_mul :: i64 -> i64 -> i64 = \a b -> a * b

def area :: d64 -> d64 -> d64 = \w h -> w * h

def main :: unit -> i32 = \() ->
    do! IO.puts (area 2.5d64 4.0d64)
    0
```

- 実際の結果: `area` は `bid64_mul` を呼んでいないのに、`bid64_mul` の名前で結果が変わります。

| コマンド | 結果 |
| --- | --- |
| `tsuzuri check` | 終了コード 0 |
| `tsuzuri run -O0` | `-1e-190` を出力し、終了コード 0 |
| `tsuzuri run`（既定） | `E2002`: `error: invalid redefinition of function 'tz_bid64_mul'` |
| `tsuzuri run -O0 --backend llvm` | 同じ `E2002` |

- 期待する結果と根拠: どの設定でも `10` を出力するはずです。`bid64_mul` を `bid64_product` に変えると、`-O0` と既定の両方で `10` になります。`docs/language/06-numerics-recursion-abi.md` の「公開 ABI」は、次のように書いています。使えない公開名の一覧はありません。
  - 「`export def name` によって外部公開された関数のシンボル名は、ネイティブ環境および WASM 環境の双方において一貫して `tz_name` と命名されます。」
  - 「このプレフィックスによって、C 言語の予約語、エントリーポイント `main`、および C 標準ランタイム関数との名前衝突が確実に防止されます。」

- 原因（行番号は HEAD `53d32133` のもの）:
  1. 公開関数は `@tz_<name>` で出力されます（`src/llvm_abi.rs` 1918 行）。10 進・固定小数点・有理数・数学関数・`--allocator small` のランタイムの関数も `tz_` で始まります（`tz_bid64_mul`、`tz_math_tan`、`tz_small_alloc`）。`src/abi.rs` 54〜56 行のコメントは「`tz_` names exports, `tsuzuri` the runtime」と決めていますが、これらのファイルは守っていません。C ランタイムの残りの外部関数は `tsuzuri_` で始まります。
  2. `src/check.rs` 7631〜7638 行の `DuplicateExportName` は、公開名を別の公開名とだけ比べます。
  3. LLVM は同じ名前の 2 つ目の定義を断るので、`E2002` になります。
  4. 高速バックエンドの `add_symbol`（`crates/tsuzuri-fast-backend/src/module.rs` 586 行）は、定義済みの名前に 2 つ目の定義が来ると、何も言わずに捨てます。公開関数はモジュールの先頭にあるので、ランタイムの定義が捨てられ、ランタイムへの呼び出しがすべて利用者の関数へ届きます。
  5. 必要なランタイムは、出力に現れたシンボルの接頭辞で選ばれます（`src/llvm.rs` 4935 行の `prefix("tz_math_")`、`src/runtime_cache.rs` 588 行の `PREFIXES`）。公開関数の名前もこれに当たるので、数学関数を使わない 1 行のモジュール `export def math_tan :: i64 -> i64 = \n -> n + 1` も、既定の設定で `E2002` になります。

- 同じ原因のほかの形（すべて `check` は終了コード 0）:

| 公開名と、一緒に使う機能 | `-O0` | 既定 |
| --- | --- | --- |
| `math_sinh_f64`。本体は `Math.sinh x` | 自分自身を呼び続けて SIGSEGV | `E2002` |
| `math_exp_data`（関数ではなく数表の名前）。`Math.exp 1.0` | `-2.773222365755178e-137`（正しくは `2.718281828459045`） | `E2002` |
| `small_alloc`。ヒープに置く長さの補間文字列 | 利用者の関数の戻り値がアドレスとして使われ、SIGSEGV | `E2002` |
| `small_free`。同じ文字列 | 出力は正しいが、解放がすべて利用者の関数へ届く。200 万個の文字列を作ると約 100 MB 残る（正しくは 1.5 MB） | `E2002` |

  ライブラリでは、次のモジュールの `cents 4` が、500 ではなく `-9223372036854775808` を返します。`-O0` の `--emit object` を C から呼んでも、wasm32 の `-O0` を JavaScript から呼んでも同じです。エラーも警告も出ません。

```text
export def bid64_add :: i64 -> i64 -> i64 = \a b -> a + b

export def cents :: i64 -> i64 = \n ->
    let price = 1.25d64
    let mut total = 0.0d64
    for _i in 1 ..= n do
        total = total + price
    (total * 100.0d64) as i64
```

- 当たる名前: `src/runtime/*.ll` が `tz_` で始まる名前で定義する 216 個の関数と 13 個の数表です（数表を含めて、`math_` 106、`bid` 59、`rat` 25、`fix` 14、`soft_` 13、`small_` 11、`format_` 1）。1 つずつ `export def` にした 1 行のモジュールを `--emit object -O3` でビルドすると、229 個すべてが `check` を通り、190 個が `E2002` になりました。残りの 39 個は、`small_*` と、公開名だけではランタイムが選ばれない内部関数です。`small_*` は、プログラムがヒープを使うと衝突します。
- 見つけ方: 名前の一覧を突き合わせました。論理の誤りではないので、モデルの付録はありません。

## 進め方

名前の空間を分けます。`tz_` は公開関数だけ、`tsuzuri_` はランタイムだけにすれば、利用者がどの名前を選んでも衝突しません。`extern` の明示のシンボルは、今も `tsuzuri` で始まる名前を使えません（`RESERVED_SYMBOL_PREFIXES`）。`tsuzuri_math_*`・`tsuzuri_soft_*`・`tsuzuri_bid*`・`tsuzuri_fix*`・`tsuzuri_rat*`・`tsuzuri_small_*`・`tsuzuri_format_*` という名前は、今のランタイムにありません。

1. 229 個の名前の接頭辞を `tz_` から `tsuzuri_` に変えます（`tz_bid64_mul` → `tsuzuri_bid64_mul`）。C のソースを直し、`numeric.ll`・`math.ll`・`heap-small.ll` は、Clang と `llvm-link` の 22.1.8 を指定した `generate.py`・`generate_math.py`・`generate_heap.py`（`src/runtime/`）で作り直します。`generate_math.py`（72〜78 行）と `generate_heap.py`（16〜19・81〜84・105 行）は名前を文字列で持つので、先に直します。手で置き換えると、名前の長さや順序で差が出ることがあるので、最後に `generate.py` と `generate_math.py` の `--check` を通します。`generate_heap.py` には `--check` も版の検査もないので、`TSUZURI_CLANG` に 22.1.8 の Clang を指定し、名前のほかに差分がないことを確かめます。`heap-small-native.ll` も同じ名前に直します。`numeric.c`・`math_ext.c`・`heap-small.c` の `static` 関数も変えます。`.ll` の内部関数として利用者のモジュールに入り、同じように衝突するからです。`os.c`・`net.c`・`cpu.c` などの `static` 関数は、別のオブジェクトになって衝突しないので、変えません。
2. 名前を文字列で見ている場所を直します。取りこぼすと、ランタイムが選ばれずにリンクで失敗するか、最適化が外れます。候補は `rg "tz_(math|soft|bid|fix|rat|small|format)" src crates scripts tests benchmarks README.md` で探し、229 個の名前と、文字列を組み立てる接頭辞（`tz_math_{name}_f{bits}` など）、型の名前（`%struct.tz_small_state` など）、`"alloc-family"="tz_small"` だけを変えます。この検索には、変えてはいけない名前も出ます。MCP のツール `tz_fix_plan`（`src/mcp/`）と、テストやベンチマークの `export def` の公開名（`tz_math_checks`、`tz_math_casts_and_d32`、`tz_format_check` など）です。接頭辞だけで一括して置き換えると、`tests/prebuilt_runtime.mjs` と `tests/decimal_fast_path.mjs` が失敗しました。
   - `heap-small` の IR の書き換え: `src/llvm.rs` 327〜372 行（`single_thread_small_heap_in_place`）と 5096〜5097 行。前者は、文字列が一致しなくてもエラーにならず、1 スレッドのプログラムの最適化が外れるだけなので、取りこぼしに気付きにくい
   - ランタイムの選択: `src/llvm.rs` 4935・5181〜5185 行、`src/driver.rs` 9467 行、`src/runtime_cache.rs`（`inline_math`、`external_math`、`NumericFamily::classify`、`PREFIXES`）、`scripts/toolchain/runtime.mjs` 12・31 行
   - 使わない定義の削除: `src/driver/prune.rs` 223・303・512・513 行（`tz_small_stats` と `tz.weak.tz_small_stats`）
   - スタックの見積もり: `src/llvm_tzroutine_stack.rs` 338 行（`@tz_math_`）と 354〜367 行（`@tz_small_*`、`@tz_soft_format_fixed_small`）。一致しなくなると、見積もりが変わる
   - 呼び出しを出力するコード: `src/llvm_math.rs`・`src/llvm_hash.rs`・`src/llvm_display.rs`・`src/llvm_simd.rs`・`src/llvm_exception.rs`（315 行）・`src/llvm/emitter_expr.rs`・`src/llvm/emitter_builtins.rs`
   - トラップの位置の表示: `crates/tsuzuri-diagnostics/src/trap.rs` 337・377 行。`tz_` で始まるフレームを公開関数とみなし、公開関数の一覧にない名前を除いている。変更の後はランタイムの名前がここに来ないので、除外が要らなくなる
3. `tz_soft_*` と `tz_small_*` は弱い定義なので、同じホストにリンクした複数のオブジェクトで 1 つにまとめられます。古いコンパイラーのオブジェクトと新しいコンパイラーのオブジェクトを `--allocator small` で混ぜると、ヒープの状態が 2 つになります【推定。確かめていない】。リリースノートに、オブジェクトを同じ版で作り直すように書きます。
4. `add_symbol` を `Result` にし、定義済みの名前に 2 つ目の定義が来たら `bail!` します。LLVM も、弱い定義を含めて、1 つのモジュールの 2 つ目の定義を断るので、受け付ける IR が LLVM とそろいます。高速バックエンドが自動で選ばれたときは LLVM へ切り替わり、`--backend fast` ではエラーになります。今は捨てられている重複がほかにもあると、そのプログラムの `-O0` のビルドが遅くなるか、失敗します。1 の変更の後に `tests/fixtures` と `examples` から選んだ実行ファイル 65 個とライブラリ 159 個を `--backend fast` でビルドした範囲では、重複は 1 つもありませんでした。ほかの環境は `node tests/fast_backend.mjs programs` で確かめます。
5. 同じ誤りが戻らないように、`src/abi.rs` の `reserved_symbols_cover_the_runtime_names`（2160 行）を広げます。ランタイムの `.ll` が `tz_` で始まる名前を 1 つでも定義したら失敗させます。`--trap-mode return` の公開関数は `tsuzuri_try_<name>` という名前なので、`tsuzuri_try_` で始まる定義も失敗させます（今は 1 つもありません）。今の一覧にない `heap-small.ll` と `heap-small-native.ll` も加えます。
6. 端から端までのテストを足します。`tests/fixtures/export_runtime_names/Main.tz`（新規）に、「再現プログラム」・表の 4 つの形・`cents` を 1 つにまとめたプログラムを置きます。`tests/fast_backend.mjs programs` が、`-O0` の 2 つのバックエンドの出力を比べます。`tests/host_abi.rs` には、同じプログラムを既定の設定と wasm32 でビルドして実行するテストを足します。
7. `docs/language/06-numerics-recursion-abi.md`（`--emit bitcode` の `tz_soft_*`・`tz_small_*` と、`--allocator small` の `tz_small_stats`）と `docs/architecture/` の名前を直し、`node scripts/gen-docs.mjs` を実行します。「公開 ABI」には、「`tz_` で始まるシンボルは公開関数だけで、ランタイムのシンボルは `tsuzuri` で始まる」と書きます。

`.ll` の文字列が変わるので、ランタイムのオブジェクトのキャッシュは作り直されます。配布する toolchain に入っているビルド済みのランタイムは、ソースのハッシュが合わないと使われません（`src/runtime_cache.rs` 850〜853 行）。toolchain も同じコミットから作り直します。

## 決定事項

- **D1**（既定案）: ランタイムの名前を `tsuzuri_` に変える。利用者の公開名には制限がなく、上に引用した仕様の文がそのまま正しくなる。変更するファイルは多いが、ほとんどが名前の置き換えである。仕様に書かれた弱いシンボル `tz_small_stats` などを使っているホストは、新しい名前に直す。
- 代案: `check` で、229 個の名前を持つ `export def` を `E1001` で断る。変更は `src/check.rs` と名前の一覧だけで済む。ただし、今は `-O0` で動いているライブラリの公開名（`math_tan` など）が使えなくなり、ランタイムに関数を足すたびに、使えない名前が増える。仕様の「確実に防止されます」も書き直す。

どちらを選んでも、「進め方」4 の `add_symbol` は直します。

## 受け入れ条件

- [x] 「再現プログラム」が、`-O0`・既定・`-O0 --backend llvm` で `10` を出力し、終了コード 0 で終わる（`tests/host_abi.rs` の `gd57_exports_matching_runtime_names_do_not_collide` で検証）。
- [x] `math_sinh_f64` は `1.1752011936438014` を、`math_exp_data` のプログラムは `2.718281828459045` を、`small_alloc` と `small_free` のプログラムは補間した文字列を、`-O0` と既定の両方で出力する（同テストで `system` / `small` 両方検証）。
- [x] `cents 4` が、ネイティブと wasm32 の `-O0`・`-O3` で 500 を返す（同テストで検証）。
- [x] 229 個の名前を 1 つずつ `export def` にした 1 行のモジュールが、`--emit object -O3` ですべてビルドできる（全 229 個を一括ビルドして確認済み。リポジトリーのテストには 7 系統の代表各 1 個を収録）。
- [x] `src/runtime/*.ll` に `tz_` か `tsuzuri_try_` で始まる定義を 1 つ足すと、`reserved_symbols_cover_the_runtime_names` が失敗する（`heap-small.ll`・`heap-small-native.ll` を追加して検査を拡張済み）。
- [x] 同じ名前の強い定義を 2 つ持つ LLVM IR を高速バックエンドに渡すと、エラーになる（`crates/tsuzuri-fast-backend/src/module.rs` の `rejects_duplicate_strong_and_weak_definitions` で強い定義・弱い定義の双方を検証）。
- [x] 公開関数のないプログラムの `--emit llvm` の出力は、`-O0`・`-O3` と `--allocator system`・`small` のどの組でも、名前の置き換えだけが違う（`numeric.ll`・`math.ll`・`heap-small.ll`・`heap-small-native.ll` すべてで接頭辞以外の差分が 0 であることを検証）。`node tests/prebuilt_runtime.mjs target/debug/tsuzuri`・`node tests/small_allocator.mjs target/debug/tsuzuri`・`node tests/fast_backend.mjs`（`programs` を含む）が通過（`cargo nextest run --locked --workspace` は統合フェーズの T2 で実施）。

## 対象外

- Windows の `extern` が、ランタイムの宣言する Win32 の関数と衝突する問題（GD29）。衝突するのは `extern` の宣言で、公開名ではない。
- リンクする C のライブラリが定義する `tz_` で始まるシンボルと、公開関数の衝突。リンカーがエラーにする。

## 実装と検証（2026-12-25）

承認済みの D-75（D1）に従い、埋め込みランタイムの内部関数・大域変数・型・`alloc-family` の接頭辞 `tz_`（`math`・`soft`・`bid`・`fix`・`rat`・`small`・`format` の 229 定義）を `tsuzuri_` へ一括改名し、高速バックエンドの重複定義拒否および `reserved_symbols_cover_the_runtime_names` の再発防止検査を追加しました。

### 主な変更
- ランタイム定義・生成スクリプト:
  - `src/runtime/{numeric.c,math.c,math_ext.c,heap-small.c,heap-small-native.ll,generate_math.py,generate_heap.py}` の `tz_(math|soft|bid|fix|rat|small|format)*` 定義・型・`"alloc-family"="tsuzuri_small"`・`tsuzuri_small_cache`・`tsuzuri_small_stats` を改名。
  - Homebrew LLVM 22.1.8（`TSUZURI_CLANG=/opt/homebrew/opt/llvm@22/bin/clang`、`TSUZURI_LLVM_LINK=/opt/homebrew/opt/llvm@22/bin/llvm-link`）で `generate.py`・`generate_math.py` を再生成し、`--check` が終了コード 0 かつ `HEAD` に対して純粋な名前置換のみであることを確認。
  - `generate_heap.py` も LLVM 22.1.8 で実行して全検証・全 6 ターゲットのアセンブル通過を確認したうえで、LLVM 21 → 22 の無関係な GEP / `cmpxchg` 番号差を避け受け入れ条件の純粋リネームを満たすため、`src/runtime/heap-small.ll` は `HEAD` からの純粋な 61 箇所の名前置換で保持しました。
- コンパイラ・ツール・テスト・文書:
  - `src/llvm.rs`（`single_thread_small_heap_in_place` およびランタイム選択）、`src/driver.rs`、`src/driver/prune.rs`、`src/runtime_cache.rs`、`scripts/toolchain/runtime.mjs`、`src/llvm_tzroutine_stack.rs`、`src/llvm_{math,hash,display,simd,exception,cpu,preempt,split}.rs`、`src/llvm/emitter_{expr,builtins}.rs`、`src/llvm/tests.rs`、`src/constants.rs`、`src/driver/tests.rs`、`crates/tsuzuri-fast-backend/src/coff.rs` を更新。
  - `crates/tsuzuri-diagnostics/src/trap.rs` のコメントを更新（別オブジェクトの C ランタイム `static` 関数は引き続き `tz_` の可能性があるため除外判定は維持）。
  - `crates/tsuzuri-fast-backend/src/module.rs`: `add_symbol` を `Res<()>` に変更し、強い定義・弱い定義を問わず重複定義で `bail!("duplicate definition of '@{}'", sym.name)` するよう修正。単体テスト `rejects_duplicate_strong_and_weak_definitions` を追加。
  - `src/abi.rs`: `reserved_symbols_cover_the_runtime_names` に `heap-small.ll`・`heap-small-native.ll` を追加し、`tz_` または `tsuzuri_try_` で始まるランタイム定義を拒否。
  - テストハーネス・回帰テスト: `tests/display_parse_exhaustive.{c,mjs}`（旧 `@tz_soft_` と新 `@tsuzuri_soft_` の両 baseline に対応）、`tests/display_parse_runtime.c`、`tests/display_parse.mjs`、`tests/integer_format_runtime.c`、`tests/integer_format.mjs`、`tests/heap_small_test.c`、`tests/fma_runtime.c`、`tests/fast_backend.mjs`（line 911 の `/^_?tsuzuri_(?:soft_|bid|fix|rat)/` を修正）、その他 `tests/*.rs` / `tests/*.mjs`、`benchmarks/`（公開名 `tz_format_parse*`・`tz_math_intrinsics` は維持）。MCP の `tz_fix_plan` およびテストの公開関数名（`tz_math_checks`・`tz_math_casts_and_d32`・`tz_format_check`・`tz_fixed_init_guarded`・`tz_soft`）は維持。
  - 新規テスト: `tests/fixtures/export_runtime_names/Main.tz` および `tests/host_abi.rs` の `gd57_exports_matching_runtime_names_do_not_collide`。
  - 章ドキュメント: `docs/language/{01,05,06}-*.md`、`docs/architecture/{01..06}-*.md`、`README.md` を更新（統合ファイルと `repo-kb` の再生成は統合フェーズで実施）。

### 検証コマンドと結果
- `TSUZURI_CLANG=/opt/homebrew/opt/llvm@22/bin/clang python3 src/runtime/generate.py --check`: 通過（`numeric.ll` 純粋置換）
- `TSUZURI_CLANG=/opt/homebrew/opt/llvm@22/bin/clang TSUZURI_LLVM_LINK=/opt/homebrew/opt/llvm@22/bin/llvm-link python3 src/runtime/generate_math.py --check`: 通過（`math.ll` 純粋置換）
- `sh scripts/check-runtime-includes.sh`: `runtime includes are tracked: 72 files`
- `cargo fmt --all -- --check`: 通過
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 通過
- `cargo test --locked -p tsuzuri-fast-backend`: `28 passed; 0 failed`
- `cargo test --locked --lib reserved_symbols_cover_the_runtime_names`: `1 passed; 0 failed`
- `cargo test --locked --test suite_ffi host_abi`: `8 passed; 0 failed`
- `node tests/prebuilt_runtime.mjs target/debug/tsuzuri`: 通過（PB01+PB48 全項目）
- `node tests/small_allocator.mjs target/debug/tsuzuri`: 通過（O0/O3/ASan+UBSan/TSan/threaded/nested）
- `node tests/decimal_fast_path.mjs target/debug/tsuzuri`: 通過
- `node tests/display_parse.mjs target/debug/tsuzuri`（ローカル `/usr/bin/python3` 3.9.6 に `set_int_max_str_digits` のみ補う一時ラッパーを使用）: 通過（O0/O3）
- `node tests/integer_format.mjs target/debug/tsuzuri`（同一一時ラッパーを使用）: 通過（O0/O3/Os/Oz）
- `tests/display_parse_exhaustive.c` + 新 `numeric.ll` + 旧 `@tz_base_` baseline のリンク確認: 通過
- `node tests/fast_backend.mjs target/debug/tsuzuri`: 14/14 項目通過
- `node tests/fast_backend.mjs programs target/debug/tsuzuri`: `same-output=42 same-exports=160 differ=0 skipped=35 refused-by-value=2`
- 全 229 名の 1 行 `export def` `--emit object -O3 --no-cache` ビルド: `OK: all 229 names built cleanly`

### 申し送り
- 統合フェーズで `node scripts/gen-docs.mjs` + `--check`、ワークスペース全体の `cargo nextest run --locked --workspace`、および `tsuzuri-docs` の更新（`docs/compiler/native-interop.md` の `tz_soft_*` / `tz_small_*` / `tz_small_stats` → `tsuzuri_*`、`--emit bitcode` と公開 ABI 命名規則の記述）が必要です。
- 配布用 toolchain のビルド済みランタイムはソースハッシュ変更により自動的に作り直されます。リリースノートで、`--allocator small` 利用時の既存オブジェクトを同一バージョンで再ビルドする旨の案内を推奨します。
