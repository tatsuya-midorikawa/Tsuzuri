# PM26: 書き出しだけを行う WebAssembly モジュールから `tsuzuri_alloc`・`tsuzuri_free` のエクスポートを外す

| 項目 | 内容 |
| --- | --- |
| ID | PM26 |
| 分類 | 成果物サイズ（WebAssembly） |
| 優先度 | P3（効果は PM24 の後の hello 規模のモジュールで約 1.3〜2.3 KB【推定】。公開 ABI の変更を伴う） |
| 規模 | S |
| 依存 | [PW02](PW02-wave2-runtime-and-formatter-measures.md), [PM24](PM24-literal-and-integer-io-puts-direct-utf8-write.md) |
| 後続 | [PW03](../PW03-wave3-conditional-measures-after-remeasurement.md) |
| 関連 | [PM17](PM17-elide-unused-blocking-hooks-and-const-writeln-binary-size.md), [PM20](PM20-wasm-headerless-small-slab-allocator.md), [PB43](PB43-embedded-ir-runtime-reachability-pruning-and-auto-thinlto-release.md)（`-O1` 以上の剪定）, [GA22](../../_features/_completed/GA22-reference-not-synced-with-ks03-ks06-renames.md)（Reference の `io.md` の改名の同期）, [GA24](../../_features/_completed/GA24-ci-skips-cpu-kernel-dispatch-stack-overflow-and-bindings-suites.md)（`tests/bindings.mjs` を `ci.yml` で走らせる） |
| 親 | [PW03](../PW03-wave3-conditional-measures-after-remeasurement.md) |
| 状態 | done |
| 起票 | 2026-12-14（性能改善計画（改訂 2）の独立検証に基づく起票。HEAD `81f331fe`）。2026-12-15 に、独立したレビュアーのレビューと、それに基づく修正を受けた |
| 承認 | 要（D1: 書き出しだけの WebAssembly モジュールから、公開 ABI（`docs/stability.md:15`）の `tsuzuri_alloc`・`tsuzuri_free` のエクスポートを外す。生成する JS バインディングは `tsuzuri_io` を import するモジュールを受け付けないので影響しないが、利用者が書いたホストが使いうる） |
| 改善する劣位 | `do! IO.puts 5050` だけの wasm32 `-O3` のモジュールが 8,092 B ある（`main = 7` は 61 B）。書き出しだけのモジュールでも `tsuzuri_alloc`・`tsuzuri_free` をエクスポートする。PM24 で出力の経路がヒープを使わなくなった後は、このエクスポートだけがヒープ（PM20 のスラブ層を含む）を生かす見込み【推定】 |
| 手本にする既存実装 | スカラーだけのモジュールはアロケータをエクスポートせず、生成するバインディングも要求しない（`tests/bindings.mjs:439-440`）。JSPI で spawn するだけのモジュールもエクスポートしない（JSPI の runtime はモジュールの中で `tsuzuri_alloc` を呼ぶ。`src/runtime/tzroutine-jspi.h:64-76`）。エクスポートの条件は `src/driver.rs:6949-6960` |
| 主な影響ファイル | `src/driver.rs`, `tests/io.mjs`, `tests/wasm64.mjs`, `tests/os.mjs`, `docs/language/02-io-trap-debug-test.md`, `docs/architecture/02-build-cache-and-platform.md`, `docs/architecture/05-llvm-wasm-and-abi.md`, `docs/stability.md` |
| 計測対象 | `benchmarks/size.mjs`（`node benchmarks/metrics.mjs size` の wasm32 の `wasm_bytes`・`wasm_code_bytes`。`examples/hello`・`examples/io`）と、モジュールのエクスポートの一覧（`WebAssembly.Module.exports`） |

## 実装者向け早見

- 範囲: `--wasm-host` を指定しない wasm32・wasm64 のモジュール（`.wasm`）のうち、標準入出力では書き出し（`tsuzuri_io.write`）だけを使い、ほかにエクスポートの理由（ホスト ABI、`tsuzuri_io.read_line`、OS API、`--wasm-feature net` のソケット、`--allocator counting`）がないものから、`tsuzuri_alloc`・`tsuzuri_free` のエクスポートを外す。引数を受け取るモジュールと JSPI で spawn するモジュールも、書き出しだけなら外す（D2）。変えるのは `src/driver.rs` の `wasm-ld` の引数だけで、IR の weak の定義と `memory` のエクスポートは残す（D3・D5）。
- **要承認（D1）**。承認（または委任による決定）が記録されるまで着手しない。Wave 3 の取捨選択の時点で承認がなければ、状態を `blocked` にし、理由と次に判断する時機を決定事項に書く（`todo` のままだと `node scripts/repo-kb.mjs train` が次のトレインで選ぶ）。
- Wave: Wave 3（親 PW03）の子チケット。Wave 3 は Wave 2 の後の再計測で子チケットを選び、選んだものを 1 つのバッチトレインの PR（AGENTS.md の G70）にまとめる（子チケットごとに 1 つの自己完結したコミット、最後に PW03 の締めくくりのコミット）。Wave 3 の子チケットは Wave 2 の親 PW02 に依存するので、`node scripts/repo-kb.mjs train` は PW02 の完了後にこのチケットを選ぶ。
- レーン: `src/driver.rs`・`docs/architecture/02-build-cache-and-platform.md` を PB48・PB49・PB50 と、`tests/os.mjs`・`docs/language/02-io-trap-debug-test.md` を PM27 と共有するので、`repo-kb train` はこれらと同じレーンに置く。意味の依存はないので、順序はトレインの計画に従う（このチケットの変更はリンクの引数の数行で、衝突は小さい）。
- 最初に読む: ① `src/driver.rs:4853-4854` と `:6949-6960` ② `src/llvm.rs:4210-4225`（IR の定義。変えない） ③ `src/runtime/bindings-core.mjs:338-343`・`:386-397` ④ `docs/language/02-io-trap-debug-test.md:39-43` ⑤ `tests/io.mjs:24-55`。

## 目的

書き出しだけを行うモジュールが、ホストに使われないアロケータを公開しないようにし、PM24 の後の hello の wasm32 モジュールを約 150〜250 B にする【推定】。読み込み・ホスト ABI・OS API・ソケット・`--allocator counting`・`--wasm-host wasi` のモジュールの ABI は変えない。

## 着手条件と停止条件

### 着手条件

- PW02 が `done` で、Wave 2 の after（`target/perf/PW02-after`）が記録されていること。
- D1 の承認（または委任による決定）が記録されていること。
- PM24 が `done` で、hello の wasm32 のモジュールの大きさと、その中でアロケータのエクスポートだけが生かしている関数（ヒープとスラブ層）の大きさを測ってあること。エクスポートを外すとヒープがリンクされなくなることを、試作で確かめてあること。試作は、2 つの `--export=tsuzuri_alloc`・`--export=tsuzuri_free` だけを落として `wasm-ld` を呼ぶラッパーを `TSUZURI_WASM_LD` に指定すれば足りる（「現状と計測」の再計測と同じ方法）。PM24 が `rejected` になった場合、このチケットの効果は 1 モジュールあたり数十 B（起票時の HEAD で −74 B【実測】）に留まるので、PW03 の取捨選択で見送りを判断する。
- 変更前の計測を `target/perf/PM26-before` に保存していること。

### 停止条件

- **S1**: リポジトリの WebAssembly のホスト（`tests/io.mjs`、`tests/host_imports.mjs`、`tests/bindings.mjs`、`tests/host_bindings.mjs`、`tests/os.mjs`（`--wasm-host wasi` の節は `tests/os-wasi-host.mjs` をホストに使う）、`tests/net.mjs` の `address` の節、`tests/net_wasm.mjs`、`tests/tzroutine_wasm.mjs`、`tests/wasm_threads.mjs`、`tests/fast_backend.mjs` の `wasm`）のどれかが、エクスポートがないために失敗する場合。判定の誤りなので、直すまで先へ進まない。
- **S2**: PM24 の後でも、書き出しだけのモジュールにヒープが残る（ほかの参照がある）など、計測で効果が確かめられない場合。既定の出力を変えず、結果を記録して判断を仰ぐ（`_perfs/README.md` の運用ルール）。見送ると決めたら、状態を `rejected` にして `_completed/` へ移し、親 PW03 の依存を同じコミットで直す。

## 現状と計測

起票時の調査（2026-12-14、HEAD `81f331fe`）。リリースビルド `tsuzuri 2026.12.14+stable.1`、`-O3 --cpu generic --no-kg --target wasm32`。サイズはバイト単位で再現した【実測】。

| プログラム | モジュール | import | export |
| --- | ---: | --- | --- |
| `examples/hello`（`do! IO.puts (answer())`） | 8,146 B（CODE 7,663 B） | `tsuzuri_io.write` | `memory`・`tz_answer`・`tsuzuri_main`・`tsuzuri_alloc`・`tsuzuri_free` |
| `do! IO.puts 5050` だけ | 8,092 B | `tsuzuri_io.write` | `memory`・`tsuzuri_main`・`tsuzuri_alloc`・`tsuzuri_free` |
| `def main :: own unit -> i32 = \() -> 7` | 61 B | なし | `memory`・`tsuzuri_main` |

`main = 7` が示すとおり、`memory` は `wasm-ld` が既定でエクスポートする。

### エクスポートだけを外した再リンク（レビューでの再計測）

2026-12-15、HEAD `c4c1db8e`（`81f331fe` からソースの変更はない）、同じリリースビルド、`--cpu generic --no-kg --no-cache`。`TSUZURI_WASM_LD` に Homebrew の lld 23.1.1 の `wasm-ld` を呼ぶラッパーを指定し、`--export=tsuzuri_alloc`・`--export=tsuzuri_free` の 2 つだけを落とした（IR とほかの引数は同じ）。どのモジュールもリンクでき、検証（`WebAssembly.Module`）を通った。JSPI のもの以外は、`write` だけを渡すホストで出力が同じだった【実測】。

| プログラム（wasm32） | 今 | 2 つの `--export` を落とす | 差 | 落とした後の export |
| --- | ---: | ---: | ---: | --- |
| `examples/hello`（`-O3`） | 8,146 B | 8,072 B | −74 B | `memory`・`tz_answer`・`tsuzuri_main` |
| `do! IO.puts 5050`（`-O3`） | 8,092 B | 8,018 B | −74 B | `memory`・`tsuzuri_main` |
| `$"n = {n}"` を `IO.puts`（`-O3`） | 8,637 B | 8,563 B | −74 B | `memory`・`tsuzuri_main` |
| `def main :: own [string] -> i32` で `args.length` を `IO.puts`（`-O3`） | 8,243 B | 8,169 B | −74 B | `memory`・`tsuzuri_main` |
| `tzroutine { () }` と `IO.puts 5050`（`-O3 --wasm-feature jspi`） | 13,603 B | 13,572 B | −31 B | `memory`・`tsuzuri_main`・`tsuzuri_tz_entry`・`tsuzuri_tz_fire` |
| `do! IO.puts 5050`（`-O0 --backend llvm`） | 12,677 B | 12,589 B | −88 B | `memory`・`tsuzuri_main` |
| `do! IO.puts 5050`（`-O0 --backend fast`） | 15,899 B | 15,769 B | −130 B | `memory`・`tsuzuri_main` |

- 起票時の HEAD では `IO.puts` の文字列への変換がヒープを使うので、外れるのは 2 つの小さな関数だけである。ヒープごと外れるのは PM24 の後の見込みである【推定】。
- 高速バックエンドも LLVM と同じ `wasm-ld` の引数でリンクする（ラッパーの記録で確かめた）。
- `IO.gets` を使うモジュール（`tsuzuri_io.read_line` を import）は 10,266 B で、`tsuzuri_alloc`・`tsuzuri_free` をエクスポートする。
- `--wasm-host wasi` の `do! IO.puts 5050` のリンクにも `--export=tsuzuri_alloc`・`--export=tsuzuri_free`・`--export-memory` が渡り、エクスポートは `memory`・`tsuzuri_alloc`・`tsuzuri_free`・`_start`・`tsuzuri_main` である。wasm32 の `--emit object` は、書き出しだけのプログラムでも `tsuzuri_alloc`・`tsuzuri_free` を weak で定義する（`llvm-nm` で `W`）【実測】。

### 定義とエクスポートの条件

- IR は、`tsuzuri_io_`・`tsuzuri_os_`・`tsuzuri_net_`・`tsuzuri_arguments` に到達したとき、ホスト ABI を使うとき、`--allocator counting` のとき、WebAssembly で spawn するときに `tsuzuri_alloc`・`tsuzuri_free` を weak で定義する（`src/llvm.rs:4210-4225`。WebAssembly では `host_abi::allocator()`、`src/llvm_abi.rs:1077-1079`）。
- IR は `--wasm-host` を知らない。WASI への書き換え（`llvm::with_wasi_host_in_place`）は、IR を作った後にドライバーが行う（`src/driver.rs:4717-4721`）。`src/llvm.rs`・`src/llvm_*.rs`・`src/llvm/` に `wasm_host` の参照はない。
- モジュールのリンク（`src/driver.rs:6876` からの `Emit::Wasm` の節）では、`uses_host_abi(module) || io_runtime || os_runtime || (wasm_net && net_runtime) || counting` のときに `--export=tsuzuri_alloc`・`--export=tsuzuri_free`・`--export-memory` を渡す（`src/driver.rs:6949-6960`）。`io_runtime` は `runtime_symbols.prefix("tsuzuri_io_")`（`src/driver.rs:4853`）なので、書き出しだけでも真になる。`tsuzuri_io_` の関数は `read_line` と `write` の 2 つだけである（`src/llvm_io.rs:51-62`）。
- 引数と spawn はエクスポートの条件にない。引数を受け取って書き出すモジュールと、spawn して書き出すモジュールが今アロケータをエクスポートするのは、`io_runtime` が真だからである。
- エクスポートがあると、`tsuzuri_alloc` から届くヒープ（`@tz.alloc` と PM20 のスラブ層）がガベージコレクションで外れない。定義は weak なので、エクスポートせず、ほかに参照がなければ `wasm-ld` が外す。
- `--emit object`・`--emit llvm` はモジュールのリンクの段を通らない。テストの実行ファイル（`tsuzuri test --target wasm32`）は自前のリンクの引数を持ち、アロケータをエクスポートしない（`src/test_runner.rs:1188-1210`）。

### 誰がアロケータを使うか

- 文書化されたホストの契約（`docs/language/02-io-trap-debug-test.md:39-42`）: `read_line` は改行を除いた行を、ホストが `tsuzuri_alloc` で確保した所有バッファで返す。`write` は借用したバイト列を受け取るだけで、確保しない。書き出しだけのモジュールのホストに要るのは `memory` だけである。
- リポジトリのテストのホスト（`tests/io.mjs:24-55`）も、`tsuzuri_alloc` を `read_line` の中でだけ呼ぶ。`tests/net.mjs` の `address` の節（`:339-353`）は、`tsuzuri_io.write` だけを import するモジュールを `write` と `memory` だけで動かす。
- 生成する JS バインディングが `memory`・`tsuzuri_alloc`・`tsuzuri_free` を要求するのは `TABLE.hostAbi` のとき（`src/runtime/bindings-core.mjs:391`）で、`hostAbi` は `llvm::uses_host_abi(module)`（`src/bindings.rs:368`。Net のグルーは真にする。`src/bindings.rs:496`）である。さらにバインディングは `tsuzuri_io` を import するモジュールを受け付けない（`src/runtime/bindings-core.mjs:338-339` の `UNSUPPORTED`）。したがって生成するバインディングは、書き出しだけのモジュールのエクスポートに依存しない。依存しうるのは、利用者が自分で書いたホストである。
- 引数: WebAssembly の `def main :: own [string] -> i32` の引数は、WASI 以外ではモジュールの中の weak の空の `tsuzuri_arguments` が作る（`src/llvm.rs:10372-10395`）。ホストは引数を渡さず、アロケータを呼ばない。WASI では `src/runtime/arguments.c` が読む（同じ箇所の注記）。
- JSPI の spawn: runtime はモジュールの中で `tsuzuri_alloc` を呼ぶ（`src/runtime/tzroutine-jspi.h:64-76`）。spawn するだけで IO のないモジュール（`export def f` の中で `tzroutine { () }`、`-O3 --wasm-feature jspi`）のエクスポートは `memory`・`tz_f`・`tsuzuri_tz_entry`・`tsuzuri_tz_fire` で、アロケータを含まない【実測】。このようなモジュールは、今も `tests/tzroutine_wasm.mjs` のグルーで動く。
- WASI: `src/runtime/os-wasi.c` は標準入出力と OS API の中で `tsuzuri_alloc`・`tsuzuri_free` を呼ぶ（`:40-41` の宣言、`:300` ほか）。
- 先例: スカラーだけのモジュールは既にアロケータをエクスポートせず、バインディングも要求しない（`tests/bindings.mjs:439-440`）。

### 公開 ABI

`docs/stability.md:15` は、`tsuzuri_` で始まる記号を安定として保つ公開 ABI とする。今まで書き出しだけのモジュールがエクスポートしていた 2 つを外すのは、利用者のホストから見える変更なので、承認を要する（D1）。

### 期待効果

| 指標 | PM24 の後（見込み） | このチケットの後（見込み） |
| --- | ---: | ---: |
| hello wasm32 `-O3` | 約 1.5〜2.5 KB【推定】 | 約 150〜250 B【推定】 |
| 確保のないモジュールの下限 | 61 B【実測】 | 61 B【実測】 |
| 動的な文字列を出力するモジュール | ― | −74 B（ヒープは文字列のために残り、外れるのは 2 つの関数だけ。起票時の HEAD で 8,637 → 8,563 B【実測】） |
| PM24 なしでこのチケットだけを入れた hello | ― | −74 B（8,146 → 8,072 B【実測】） |

性能改善計画（改訂 2）の初版の「WASM 約 140 B」は、このチケットが前提だった（PM24 だけでは届かない）。

## 変えてはいけない意味

- `tsuzuri_io.read_line` を import するモジュール、ホスト ABI（バッファを受け渡す `export def` と extern）を使うモジュール、OS API・`--wasm-feature net` のソケット・`--allocator counting` を使うモジュールの import とエクスポート。
- `--wasm-host wasi` のモジュールの import とエクスポート（D4）。
- `memory` のエクスポート（ホストが `write` の借用バイト列を読む）。
- `tsuzuri_main`・`tz_<name>`・`tsuzuri_trap_site`・`tsuzuri_tz_entry`・`tsuzuri_tz_fire` などのほかのエクスポート。
- IR と、`--emit object`・`--emit llvm` の出力（weak の `tsuzuri_alloc`・`tsuzuri_free` の定義を含む）。`tsuzuri test --target wasm32` の実行ファイル。
- 書き出しの結果: 出力のバイト列、`write` が失敗・不在を返したときの結果、`main` の値。
- native の実行ファイル・オブジェクト・共有ライブラリの記号（このチケットは WebAssembly のモジュールのリンクだけを変える）。

## 仕様

### 前提とする他チケットのインターフェース

- PM24: リテラルと整数・`bool` の `IO.puts` などが `tsuzuri_io_write` を直接呼ぶ（整数は `@tz.io.write_integer.*` の中で 1 回）。`-O1` 以上の書き出しだけのモジュールでは、剪定（PB43）の後の IR とリンクの結果に、文字列とヒープの経路が残らない。`-O0` と `--emit llvm` の IR には、呼ばれない単相化の定義が残る（`-O0` の効果はこのチケットの見込みに含めない）。
- PW02: Wave 2 の after の基準値。

### 後続に提供するインターフェース

- ドライバーの判定 `io_reads`（`runtime_symbols.contains("tsuzuri_io_read_line")`）と、それを使うアロケータのエクスポートの条件。エクスポートを決めるのはドライバーの `Emit::Wasm` のリンクだけで、IR の定義の条件（`src/llvm.rs:4210-4225`）は変えない。後でエクスポートの理由を足すときは、IR の定義の条件にも同じ理由があることを確かめる（エクスポートを定義の部分集合に保つ）。

## 設計

1. **判定**: ドライバーに `io_reads`（`runtime_symbols.contains("tsuzuri_io_read_line")`）を足す（`src/driver.rs:4853` の `io_runtime` の隣）。`runtime_symbols` は、`-O1` 以上では剪定の後のテキストから集め直したものである（`src/driver.rs:4767-4785`）。
2. **IR の定義**: 変えない（native・WebAssembly・object のどれも。D3）。
3. **エクスポート**（`src/driver.rs:6949-6960`）: 1 つの分岐を 2 つに分ける。
   - `--export-memory`: 今の条件のまま（`io_runtime` を含む。D5）。
   - `--export=tsuzuri_alloc`・`--export=tsuzuri_free`: 条件の `io_runtime` を、`options.wasm_host == Some(WasmHost::Wasi)` のときは `io_runtime`、それ以外は `io_reads` に替える。ほかの項（`uses_host_abi(module)`、`os_runtime`、`options.wasm_net && net_runtime`、counting）はそのまま残す。引数と spawn は、今と同じくエクスポートの理由にしない（D2）。
4. **`--wasm-host wasi`**: 変えない（D4）。
5. **文書**: ホストの契約に「書き出しだけのモジュールは `tsuzuri_alloc`・`tsuzuri_free` をエクスポートしない」を足す（「ドキュメント」の節）。

採らない案:

- **IR の定義の条件を WebAssembly だけ変える（起票時の設計）**: IR は `--wasm-host` を知らないので、WASI の書き出しだけのモジュールからも定義が消える。D4 のとおりドライバーが WASI でエクスポートし続けると、`wasm-ld` は `symbol exported via --export not found: tsuzuri_alloc` で失敗し、`os-wasi.c` の参照も満たせない。wasm32 の `--emit object` からも公開 ABI の weak の定義が消える（D1 の範囲の外の変更）。効果はエクスポートを外すだけで得られる（「現状と計測」）。
- オプトインのオプション（たとえば最小のエクスポートを選ぶフラグ）: 利用者に見える新しい CLI の仕様になり、文書と検査が増える。効果は hello 規模のモジュールに限られるので、既定案にしない（D1 の代替案として示す）。

## 実装手順

1. **変更**: なし。**内容**: 変更前の計測を保存する。hello・`do! IO.puts 5050`・`examples/io` の wasm32 のエクスポートの一覧も保存する（`node -e` で `WebAssembly.Module.exports` を出す）。着手条件の試作（`TSUZURI_WASM_LD` のラッパー）で、PM24 の後の hello からヒープが外れることを確かめる。**確認**: `node benchmarks/metrics.mjs size target/release/tsuzuri --out target/perf/PM26-before`。
2. **変更**: `src/driver.rs`。**内容**: 設計 1・3。**確認**: `cargo fmt --all -- --check`、`node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`、hello の wasm32 のエクスポートが `memory`・`tz_answer`・`tsuzuri_main` だけになること、`--wasm-host wasi` の書き出しだけのモジュールのエクスポートが変わらないこと。
3. **変更**: `tests/io.mjs`、`tests/wasm64.mjs`、`tests/os.mjs`。**内容**: テスト計画の検査を足す。**確認**: `node scripts/slot.mjs -- cargo build` の後に、`node tests/io.mjs target/debug/tsuzuri`、`node tests/wasm64.mjs target/debug/tsuzuri`（memory64 のある Node.js 24 以降。`tests/wasm64.mjs:8-11`）、`node tests/os.mjs target/debug/tsuzuri`。
4. **変更**: なし。**内容**: WebAssembly のホストを持つスイートを通す。**確認**: `node tests/bindings.mjs target/debug/tsuzuri`、`node tests/host_imports.mjs target/debug/tsuzuri`、`node tests/host_bindings.mjs target/debug/tsuzuri`、`node tests/net.mjs target/debug/tsuzuri address`、`node tests/net_wasm.mjs target/debug/tsuzuri` と `node tests/tzroutine_wasm.mjs target/debug/tsuzuri`（JSPI のある Node.js 24 以降）、`node tests/wasm_threads.mjs target/debug/tsuzuri`、`node tests/fast_backend.mjs wasm target/debug/tsuzuri`。`tests/wasm_heap.mjs` は、コンパイラーを使わずにヒープの IR を clang と `wasm-ld` で直接作るので、この変更の確認にならない（`tests/wasm_heap.mjs:9-15`）。
5. **変更**: `docs/language/02-io-trap-debug-test.md`、`docs/architecture/02-build-cache-and-platform.md`、`docs/architecture/05-llvm-wasm-and-abi.md`、`docs/stability.md`、Tsuzuri-Reference の該当ページ。**内容**: 「ドキュメント」の節のとおり直す。章の原稿だけを直し、`docs/language.md`・`docs/architecture.md` の再生成は、統合したトレインのブランチで 1 回行う（AGENTS.md の G70。PW03 の締めくくり）。**確認**: Reference で `TSUZURI_BIN=<コンパイラー> TSUZURI_REPO=<このリポジトリ> node scripts/check-docs.mjs docs/stdlib/sys/io.md docs/compiler/webassembly.md docs/compiler/stability.md`。`node scripts/gen-docs.mjs --check`・`node scripts/check-cli-docs.mjs`・`node scripts/check-pr-ready.mjs` は、再生成の後に統合したブランチで通す。
6. **変更**: なし。**内容**: リリースビルドで変更後を測り、比較の表を完了報告に添える。**確認**: `node scripts/slot.mjs -- cargo build --release --locked`、`node benchmarks/metrics.mjs size target/release/tsuzuri --out target/perf/PM26-after`、`node benchmarks/metrics.mjs report target/perf/PM26-after --baseline target/perf/PM26-before`。

## テスト計画

- `tests/io.mjs` に節を足し、wasm32 の `-O0`・`-O3` で確かめる（`-O0` は `--backend` を指定しないので、条件を満たせば高速バックエンドになる。`src/driver.rs:2317-2357`）。`tests/io.mjs` はモジュールを `--target wasm32` で作り、`TSUZURI_TEST_WASM_TARGET`（`tests/features.mjs:39` だけが読む）の影響を受けない。
  - 書き出しだけのモジュール（`IO.puts` のリテラル・整数、`IO.eputs`、`$"…"` の動的な文字列）: エクスポートに `tsuzuri_alloc`・`tsuzuri_free` がなく、`memory` と `tsuzuri_main` があること。`write` だけを渡すホストで出力が今と同じで、`writeFailure`・`writeUnavailable` の結果も今と同じであること。
  - 書き出しと引数（`def main :: own [string] -> i32`）: エクスポートがなく、出力と `main` の値が今と同じであること（WASI 以外では引数は空）。
  - 書き出しと JSPI の spawn（`--wasm-feature jspi`）: エクスポートが `memory`・`tsuzuri_main`・`tsuzuri_tz_entry`・`tsuzuri_tz_fire` で、`tsuzuri_alloc`・`tsuzuri_free` がないこと。モジュールが検証を通ること（`WebAssembly.validate`）。実行には JSPI のホストが要り、生成するグルーは `tsuzuri_io` を import するモジュールを受け付けないので、ここでは動かさない（spawn だけのモジュールは、今もエクスポートなしで `tests/tzroutine_wasm.mjs` のグルーで動く）。
  - `IO.gets` を使うモジュール: 今までどおり `tsuzuri_alloc`・`tsuzuri_free` をエクスポートし、`read_line` のホストが動くこと。
  - `--allocator counting`、ホスト ABI の `export def`（`string` の引数）、`--wasm-feature net`（`--wasm-feature jspi` と一緒に）のモジュール: エクスポートが変わらないこと。
  - `--emit llvm --target wasm32` の書き出しだけのプログラム: IR が今と同じく `define weak ptr @tsuzuri_alloc`・`define weak void @tsuzuri_free` を持つこと（IR の定義を変えないことの検査。wasm32 の `--emit object` はこの IR から作り、モジュールのリンクの段を通らない）。
- wasm64: `tests/wasm64.mjs` に、書き出しだけのモジュールのエクスポートの一覧（`tsuzuri_alloc`・`tsuzuri_free` がなく、`memory`・`tsuzuri_main` がある）と、`IO.gets` を使うモジュールが今までどおりエクスポートすることの検査を足す。
- WASI: `tests/os.mjs` の段 18 で、`exit-3i32`（`say` すなわち `IO.puts` だけの書き出しのプログラム）の `-O0`・`-O3` のモジュールが、今と同じく `memory`・`tsuzuri_alloc`・`tsuzuri_free`・`_start`・`tsuzuri_main` をエクスポートすること（`wasiImports` の検査（`:2492`）の隣に、エクスポートの一覧の検査を足す。D4）。
- 高速バックエンド: `node tests/fast_backend.mjs wasm target/debug/tsuzuri` が、LLVM と高速バックエンドの `-O0` のモジュールの import・export が同じであることを確かめる（`tests/fast_backend.mjs:1352-1389`）。リンクは両方のバックエンドで同じ引数を使う【実測】ので、このスイートの変更は要らない。
- 既存のホストのスイート（実装手順 4）がすべて通ること。`tests/bindings.mjs:439-440` の先例の検査はそのまま通る。
- CI: `tests/io.mjs`・`tests/host_imports.mjs`・`tests/host_bindings.mjs` は `targets.yml` の strings-tools のグループ（`tests/compact_strings_modes.mjs` の quick）で走る（`host_bindings.mjs` は `windows.yml` でも）。`tests/bindings.mjs` は GA24（Wave 0）が `ci.yml` に足す。`tests/os.mjs`・`tests/wasm64.mjs`・`tests/tzroutine_wasm.mjs` は `ci.yml`、`tests/fast_backend.mjs wasm` は `targets.yml` の fast のグループ、`tests/net.mjs`・`tests/net_wasm.mjs` は `vscode.yml`、`tests/wasm_threads.mjs` は `windows.yml` で走る。Wave 3 の PR は `ci:full`（PW03 の設計）なので、これらはすべて走る。PM26 だけを別の PR にする場合も、`ci:targets`・`ci:windows`・`ci:vscode` のすべてが要るので `ci:full` を付ける。
- T2 の全体（AGENTS.md）。

## ドキュメント

- `docs/language/02-io-trap-debug-test.md:39-43`（WebAssembly の標準入出力のホストの契約）: `--wasm-host` のないモジュールは、`read_line` を import するとき（またはほかの理由: ホスト ABI・OS API・`--wasm-feature net`・`--allocator counting`）だけ `tsuzuri_alloc`・`tsuzuri_free` をエクスポートし、書き出しだけのモジュールのホストは `memory` から借用のバイト列を読むだけであることを足す。
- `docs/architecture/02-build-cache-and-platform.md:382`（「メモリ／アロケータを必要時のみエクスポート」）と `docs/architecture/05-llvm-wasm-and-abi.md:160`（拡張 ABI の公開アロケータ）・`:205-206`（既存の export と `wasm-ld` の引数）に、エクスポートの条件（ドライバーの `io_reads`。WASI は従来どおり）と、IR の weak の定義は残ることを書く。
- 章の原稿を直し、`docs/language.md`・`docs/architecture.md` は統合したトレインのブランチで `node scripts/gen-docs.mjs` によって 1 回だけ再生成する（G70。生成後のファイルは直接編集しない）。
- D1 が承認されたら、`docs/stability.md` の「既知の例外」（`:83` から）に、書き出しだけのモジュールのエクスポートの変更をリリースノートの告知として書く。
- Tsuzuri-Reference（同じ PR で同期する）: `docs/stdlib/sys/io.md:172`（WebAssembly の標準入出力の注記）、`docs/compiler/webassembly.md`（`:8` のバインディングの説明と `:82` の生の ABI の注意）、`docs/compiler/stability.md`（「標準ライブラリ拡張に伴う既知の例外」の節に同じ告知）。`grep -rnE "tsuzuri_alloc|tsuzuri_free|tsuzuri_io" docs/` で他のページも確かめる。
  - `docs/stdlib/sys/io.md` の例は、起票時（Reference の HEAD `a9928cc`）に KS06 の改名前の名前（`IO.writeln` 15 か所、`IO.readln` など）を使い、`check-docs.mjs` が `E1040` で失敗する。Wave 0 の [GA22](../../_features/_completed/GA22-reference-not-synced-with-ks03-ks06-renames.md) が Reference 全体の改名を同期する。PM26 の Reference の PR の前に、Reference の HEAD でこのページの `check-docs.mjs` が通ることを確かめる。通らなければ GA22 の状態を確かめ、改名の同期は PM26 では行わない。`docs/compiler/webassembly.md`・`docs/compiler/stability.md` は起票時も通る。
- `docs/benchmarks.md` の hello の WebAssembly のサイズは共有のホットスポットなので、PW03 の締めくくりのコミットで更新する。

## 受け入れ条件

- [x] D1 の承認（または委任による決定）が決定事項に記録されていること。
- [x] `--wasm-host` のない書き出しだけの wasm32・wasm64 のモジュール（引数を受け取るもの、JSPI で spawn するものを含む）が `tsuzuri_alloc`・`tsuzuri_free` をエクスポートせず、`memory` をエクスポートすること。出力・エラーの結果・`main` の値が今と同じであること（`-O0`・`-O3`）。
- [x] 読み込み・ホスト ABI・OS API・`--wasm-feature net` のソケット・`--allocator counting`・`--wasm-host wasi` のモジュールのエクスポートが変わらないこと。
- [x] IR と wasm32 の `--emit object` の weak の `tsuzuri_alloc`・`tsuzuri_free` の定義が変わらないこと。
- [x] hello の wasm32 のモジュールの大きさを before／after の表に記録していること（見込み約 150〜250 B。閾値にはしない）。
- [x] 章の原稿・`docs/stability.md`・Tsuzuri-Reference を同じ PR で直していること。
- [x] T2 が通ること。

## 落とし穴

- **`memory` を消さない**: `--export-memory` は今、アロケータのエクスポートと同じ分岐で渡している（`src/driver.rs:6955-6959`）。分岐を分けるときに `memory` まで外すと、ホストが `write` のバイト列を読めない（`wasm-ld` は既定で `memory` をエクスポートするが、D5 のとおり明示し続ける）。
- **IR の定義の条件を変えない**: IR は native・WebAssembly・object で共有し、`--wasm-host` を知らない（「現状と計測」）。WASI の `os-wasi.c`・`arguments.c` と JSPI の runtime は、モジュールの中で `tsuzuri_alloc` を呼ぶ。条件を変えると、未定義の記号や、`--export` の対象がないリンクの失敗になる。
- **エクスポートを定義の部分集合に保つ**: IR が定義しない記号をドライバーがエクスポートすると、`wasm-ld` が `symbol exported via --export not found` で失敗する。このチケットは条件を狭めるだけなので成り立つ。後でエクスポートの理由を足すときは、IR の定義の条件（`src/llvm.rs:4212-4219`）にも同じ理由があることを確かめる。
- **WASI の判定はドライバーにしかない**: `options.wasm_host` はドライバーだけが知る。WASI では `io_runtime` のままにする（D4）。
- **効果の前提**: PM24 の前、または動的な文字列を書くモジュールでは、ヒープは文字列のために残るので、サイズの差は 2 つの関数の分（起票時の HEAD で −74 B【実測】）だけである。効果を測るのは PM24 の後の hello である。

## 対象外

- `--wasm-host wasi` のモジュール（D4）。
- native の実行ファイル・オブジェクト・共有ライブラリの記号。
- IR の定義の条件（`src/llvm.rs:4210-4225`）と、wasm32 の `--emit object`・`--emit llvm` の出力。
- `tsuzuri_io.read_line` を使うモジュールの最小化（ホストの契約が `tsuzuri_alloc` を要る）。
- PM20 のスラブ層そのものの大きさ。

## 決定事項

- **D1（要承認 — 2026-12-16 承認済）**: 2026-12-16 の利用者による `PW03`（Wave 3）完遂指示により承認。書き出しだけの WebAssembly モジュール（`--wasm-host` なし。引数を受け取るもの、JSPI で spawn するものを含む。D2）から、公開 ABI の `tsuzuri_alloc`・`tsuzuri_free` のエクスポートを外す。`docs/stability.md` の「既知の例外」へ告知を記録済み。
- **D2（既定案。2026-12-15 のレビューで改めた、委任で決定）**: エクスポートの判定は、今の条件（`src/driver.rs:6949-6953`）の `io_runtime` を `io_reads`（`tsuzuri_io_read_line` に到達する）に替えたものとする（`--wasm-host wasi` を除く）。「書き出しだけ」は、`tsuzuri_io_write` に到達し、`tsuzuri_io_read_line` に到達せず、ほかのエクスポートの理由（ホスト ABI、OS API、`--wasm-feature net` のソケット、counting）もないこととする。引数と JSPI の spawn は今もエクスポートの理由ではない（WebAssembly の引数は WASI 以外ではモジュールの中の weak の空の実装、spawn は JSPI の runtime がモジュールの中で呼ぶ）ので、書き出しと引数・spawn だけを使うモジュールもエクスポートを外す。
- **D3（既定案。2026-12-15 のレビューで改めた、委任で決定）**: IR の定義の条件は変えず、判定はドライバーの `Emit::Wasm` のリンクだけに置く。理由: IR は `--wasm-host` を知らず（`src/driver.rs:4717-4721` で後から書き換える）、WebAssembly のときだけ定義を外すと、WASI の書き出しだけのモジュールのリンクが失敗し、wasm32 の object から公開 ABI の weak の定義が消える。エクスポートしない weak の定義は `wasm-ld` が外すので、効果は同じである（起票時の HEAD で 2 つの `--export` だけを落とすと 8,092 → 8,018 B【実測】）。native は変えない（native の公開アロケータは、使われなければリンカーが除くので、サイズの効果がない）。
- **D4（既定案）**: `--wasm-host wasi` は変えない。WASI の標準入出力・引数・OS API は、`os-wasi.c`・`arguments.c` がモジュールの中で `tsuzuri_alloc` を呼ぶ。エクスポートを外してもリンクはできるが、WASI のモジュールを埋め込むホストがアロケータを使うかを確かめていない。効果も hello 規模に限られる。
- **D5（既定案）**: `tsuzuri_io` を import するモジュールでは、`--export-memory` を明示して渡し続ける（`wasm-ld` の既定に頼らず、ホストが `memory` を読めることを明示する）。

## 計測の記録（2026-12-16、PW02 + PM24 後）

計測環境: Apple M1 Max（arm64）、macOS 27.2.1、`target/release/tsuzuri`、`benchmarks/metrics.mjs size`（`target/perf/PM26-before` vs `target/perf/PM26-after`）。

| プロジェクト / 最適化（wasm32） | before `wasm_bytes` (`CODE` / `DATA`) | after `wasm_bytes` (`CODE` / `DATA`) | 変化 | after export |
| --- | ---: | ---: | ---: | --- |
| `examples/hello` `-O3` | 4,547 B (4,357 / 13 B) | **194 B** (82 / 0 B) | **-95.7% (0.043x)** | `memory`, `tz_answer`, `tsuzuri_main` |
| `examples/hello` `-Os` | 3,482 B (3,284 / 13 B) | **194 B** (82 / 0 B) | **-94.4% (0.056x)** | `memory`, `tz_answer`, `tsuzuri_main` |
| `examples/hello` `-Oz` | 3,455 B (3,256 / 13 B) | **194 B** (82 / 0 B) | **-94.4% (0.056x)** | `memory`, `tz_answer`, `tsuzuri_main` |
| `examples/hello` `-O0` | 7,986 B (7,518 / 238 B) | **2,102 B** (1,727 / 210 B) | **-73.7% (0.263x)** | `memory`, `tz_answer`, `tsuzuri_main` |
| `examples/io` `-O3` (`IO.gets` あり) | 11,618 B (11,244 / 100 B) | 11,618 B (11,244 / 100 B) | 0 B (1.000x) | `tsuzuri_alloc`/`tsuzuri_free` 保持 |
| native `examples/hello`・`examples/io` | 全水準同一 | 全水準同一 | 0 B (1.000x) | 不変 |

- 全 11 件の WebAssembly ホストスイート（`io.mjs`・`wasm64.mjs`（Node 24）・`os.mjs`・`bindings.mjs`・`host_imports.mjs`・`host_bindings.mjs`・`fast_backend.mjs wasm`・`net.mjs address`・`net_wasm.mjs`（Node 24）・`tzroutine_wasm.mjs`（Node 24）・`wasm_threads.mjs`）が全通過。

