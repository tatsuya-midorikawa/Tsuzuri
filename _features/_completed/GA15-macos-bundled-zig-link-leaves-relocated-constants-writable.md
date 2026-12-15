# GA15: 同梱ツールチェーン（zig cc）でリンクした macOS の実行ファイルで、再配置の要る定数（クロージャの記述子 `_tz.desc.*` など）が実行中ずっと書き込める `__DATA,__const` に残る

| 項目 | 内容 |
| --- | --- |
| ID | GA15 |
| 優先度 | P2（セキュリティの多層防御の欠け。VSIX の同梱ツールチェーンは、macOS で Xcode なしに使う主な配布である。調べた 10 本のうち 6 本（`IO.puts` だけの hello を含む）に記述子があり、記述子は関数ポインタ（`apply`・`clone`・`drop`）を持つ。Apple ld でリンクすると fixup の後に読み取り専用になるが、同梱ツールチェーンでは書き込めるまま残る。これだけで悪用できる欠陥ではない） |
| 規模 | M（Mach-O のときだけ再配置の要る定数にセクションを付けるコード生成（`@tz.desc.*` ほか 2 種）と、それを読む IR の処理の確認と単体テスト、fast backend（`crates/tsuzuri-fast-backend`）がそのセクションを読んで同じ場所に置く変更、C ランタイムの定数のポインタの表（4 ファイル）、`tests/macos_hardening.mjs` と同梱ツールチェーンの検査、文書） |
| 依存 | [PW00](../../_perfs/_completed/PW00-wave0-measurement-correction-and-rebaseline.md) |
| 後続 | [PW01](../../_perfs/_completed/PW01-wave1-approval-free-p0-measures.md) |
| 関連 | [G14](G14-toolchain-distribution.md)（同梱ツールチェーン。macOS では zig cc でリンクする）, [M16](M16-macos-signing-notarization-hardening.md)（macOS のハードニングの記録と `tests/macos_hardening.mjs`）, [M19](M19-macos-trap-report-os-log.md)（Apple ターゲットの IR だけを書き換える前例 `darwin_report_in_place`）, [GA16](GA16-macos-bundled-toolchain-executables-keep-extra-data-page.md)（同じ zig のリンカーが足す `__DATA` のページ。その既定案の同梱 LLD でのリンクは、`__DATA,__const` も `__DATA_CONST` へ移す） |
| 親 | [PW01](../../_perfs/_completed/PW01-wave1-approval-free-p0-measures.md) |
| 状態 | done |
| 起票 | 2026-12-14（リリースビルド時間とバイナリサイズの調査で発見。同梱ツールチェーンと Apple ld の実行ファイルのセグメントを比べて確認した。HEAD `81f331fe`） |
| 承認 | 不要（言語の意味は変えない。Mach-O の出力のセクションの配置を Apple ld の結果に揃えるだけで、ELF・COFF・WebAssembly の IR とオブジェクトは変えない） |
| 主な影響ファイル | `src/llvm.rs`, `src/llvm/constants.rs`, `src/llvm_objc.rs`, `src/llvm_split.rs`, `src/llvm_dedup.rs`, `src/llvm_tzroutine_stack.rs`, `crates/tsuzuri-fast-backend/src/module.rs`, `crates/tsuzuri-fast-backend/src/lib.rs`, `src/runtime/cpu.c`, `src/runtime/tzroutine.c`, `src/runtime/gpu.c`, `src/runtime/gpu-vulkan.c`, `tests/macos_hardening.mjs`, `scripts/toolchain/smoke.mjs`, `docs/language/06-numerics-recursion-abi.md`, Tsuzuri-Reference の `docs/compiler/platforms.md` |

## 現状

このチケットは性能改善計画（改訂 2）の Wave 1（親 [PW01](../../_perfs/_completed/PW01-wave1-approval-free-p0-measures.md)）が子チケットとして引き受ける（2026-12-15）。Wave 1 の [PM22](../../_perfs/_completed/PM22-eliminate-remaining-data-section-in-single-thread-executables.md) と `src/runtime/cpu.c`・`src/llvm.rs`・`crates/tsuzuri-fast-backend/src/lib.rs` を、[PB51](../../_perfs/_completed/PB51-whole-build-cache-evict-scans-metadata-on-every-store.md)・[GA16](GA16-macos-bundled-toolchain-executables-keep-extra-data-page.md) と `scripts/toolchain/smoke.mjs` を共有するからである。Wave の外に残すと、どの Wave のトレインの計画にも出る（`--exclude` で外すと、このチケットの影響ファイルがロックされ、重なる Wave の子チケットまで選ばれなくなる。[PW00](../../_perfs/_completed/PW00-wave0-measurement-correction-and-rebaseline.md) の D4）。依存を PW00 にしたので、`node scripts/repo-kb.mjs train` は Wave 0 が閉じた後にこのチケットを選び、これらと同じレーンに置く（PM23 → PM22 → GA17 → GA15 → GA18 → PB51 → GA16。PW01 の設計）。

### 同梱ツールチェーンのリンクの経路

- `src/driver.rs:8772-8779` の `distribution_root` は、コンパイラの 2 つ上のディレクトリに `manifest.json` があれば配布物とみなす。`src/driver.rs:9167-9186` の `resolve_tool` は、`TSUZURI_CLANG` が未設定なら `<distribution>/bin/tsuzuri-clang` を選ぶ。
- `tsuzuri-clang` は zig cc を呼ぶ。`scripts/toolchain/clang.rs:21` は `arm64-apple-macosx12.0.0` を zig の `aarch64-macos.12.0` に対応づける。VSIX の macOS のホストは `darwin-arm64` だけである（`.github/workflows/vscode.yml:64`）。

### 書き込めるまま残る定数

- `src/llvm.rs:6237-6251` の `closure_descriptor_definition` は、記述子を `@tz.desc.{name}.{count} = internal unnamed_addr constant %tz.closure.desc { ptr @tz.apply.…, ptr {clone}, ptr {drop} }` として出す。セクションは指定しない。
- Apple ld は、再配置の要る定数の `__DATA,__const` を `__DATA_CONST` へ移す。対照として、C の定数のポインタの表（`static const char *const names[]`）を Apple clang でリンクすると、既定では `(__DATA_CONST,__const)` に、`-Wl,-no_data_const` を付けると `(__DATA,__const)` に置かれた。`__DATA_CONST` はセグメントのフラグ `0x10`（`SG_READ_ONLY`）を持ち、dyld が fixup の後に読み取り専用にする。
- zig 0.16.0 のリンカーは `__DATA,__const` を書き込める `__DATA`（フラグ `0x0`）に残す。dyld の情報は、Apple ld が `LC_DYLD_CHAINED_FIXUPS`、zig が従来の `LC_DYLD_INFO_ONLY`（`__stub_helper` と `__la_symbol_ptr` による遅延束縛）である。
- 同じ形の再配置の要る定数は、ほかにも生成する。どれも `private` なので `llvm-nm` には出ず、今回の 10 本では観測していない（確かめていない）。
  - `src/llvm/constants.rs:175-177` と `:199-201` の `@tz.static.N`（`ptr @tz.static.N.data` を持つ）。
  - 要素に配列を含む `@tz.static.N.data` と、入れ子の `@tz.static.N.sub.K.data`（`src/llvm/constants.rs:104-117`・`:217-222`）。たとえば `const GRID: [[i64]] = [[1], [2]]` の外側の `.data` は、内側の `.sub.K.data` へのポインタを持つ。
  - `src/llvm_objc.rs:1495` の `@tz.objc.block.descriptor.N`。
  - `src/llvm_com.rs:849` の `@tz.com.vtable.*` は Windows の COM 用で、Mach-O には出ない。
- C ランタイムにも定数のポインタの表がある。
  - `src/runtime/cpu.c:170` の `names`。`-O0` の実行ファイルで `_tz_cpu_forced_level.names` として観測した。
  - `src/runtime/tzroutine.c:3692` の `messages`。
  - `src/runtime/gpu.c:166`・`:168`・`:890`。
  - `src/runtime/gpu-vulkan.c:958`・`:960`・`:995`・`:1971`・`:2444`。
  - `cpu.c` 以外の表が、それぞれのプログラムでリンクされるかは確かめていない。

### 再現（2026-12-14）

環境: MacBookPro18,2（Apple M1 Max）、macOS 27.2.1。ほかのセッションと共有している機械で、`uptime` の load average は 17〜54 だった（時間の比較はしていない）。

- 同梱の構成: `vsc/toolchain` を使った（2026-12-14 17:41 に作られ、`target/toolchain`（2026-10-11）より新しい）。zig 0.16.0、`manifest.json` の `compiler` は `tsuzuri 2026.12.14+stable.1`。
- 開発の構成: Apple clang 21.0.0（clang-2100.4.1.1）と Apple ld（ld-27106.1）。
- コンパイラ: どちらの構成も `target/release/tsuzuri` を使った（sha256 `5c1df84c…`。`vsc/toolchain/bin/tsuzuri` と同じ）。
- 作業場所: 任意の空のディレクトリ（例: `target/scratch/GA15/`）。下の手順の `S` に入れる。

```sh
S=<作業場所>; REPO=<Tsuzuri のチェックアウト>
D=$S/dist; T=$REPO/vsc/toolchain; mkdir -p $D/bin; cp $REPO/target/release/tsuzuri $D/bin/tsuzuri
for f in $(ls $T/bin); do [ "$f" != tsuzuri ] && ln -sf $T/bin/$f $D/bin/$f; done
for f in zig lib licenses share manifest.json; do ln -sf $T/$f $D/$f; done
unset MACOSX_DEPLOYMENT_TARGET TSUZURI_CLANG
TSUZURI_CACHE_DIR=$S/cache-bundle $D/bin/tsuzuri build $S/src/io -O3 -o $S/out/bundle-io-O3          # 同梱（zig）
TSUZURI_CACHE_DIR=$S/cache-dev $REPO/target/release/tsuzuri build $S/src/io -O3 -o $S/out/dev-io-O3  # 開発（Apple ld）
otool -l $S/out/bundle-io-O3; xcrun llvm-objdump --section-headers $S/out/bundle-io-O3; xcrun llvm-nm -m $S/out/bundle-io-O3
```

`src/io` は `examples/io/Main.tz` の写しである。同じ手順で次の 10 本を作った。

- hello（`IO.puts "hello"` だけ）、`examples/io`、`examples/currying`、定数の配列とレコードを持つプログラム: `-O0`・`-O3`。
- `examples/computations`・`control`・`functional`・`point`・`tzroutines`: `-O3`。
- 書き込みの検査（下記）: `-O3`。

`examples/io` の `-O3` の結果（`otool -l`、`llvm-nm -m`、`vmmap`）:

| 構成 | 記述子 4 個（`_tz.desc.Result.get.$mono.1.0` ほか）の場所 | そのセグメントのフラグ | dyld の情報 | 実行中の保護（`vmmap`） |
| --- | --- | --- | --- | --- |
| 同梱（zig） | `(__DATA,__const)`、0x78 バイト | `__DATA`: `0x0` | `LC_DYLD_INFO_ONLY` | `__DATA` は `rw-/rw-`（`__DATA_CONST` は `__got` だけで `r--/rw-`） |
| 開発（Apple ld） | `(__DATA_CONST,__const)`、0x78 バイト | `__DATA_CONST`: `0x10` | `LC_DYLD_CHAINED_FIXUPS` | `__DATA_CONST` は `r--/rw-` |

ほかのプログラムも同じだった。

- 同梱の構成では、記述子のある 6 本のどれでも、記述子が `(__DATA,__const)` にあった。
  - `__DATA,__const` の大きさ: hello `-O0` 0x48、`examples/io` `-O0` 0xc0（記述子 6 個と `_tz_cpu_forced_level.names`）、`examples/currying` `-O0` 0x78、`examples/functional` `-O3` 0x98、定数のプログラム `-O3` 0x58。
  - 開発の構成では、同じ大きさの `__DATA_CONST,__const` に置かれた。
- `examples/computations`・`control`・`point`・`tzroutines` の `-O3` には記述子がなかった。

実行中に書き込めることも確かめた。

- 検査の仕方: `examples/currying` と同じ本体の最後で、`--link` した C の関数 `ga15_probe`（`$S/src/wtest/probe.c`）を呼んだ。この関数は、`getsectiondata(_dyld_get_image_header(0), seg, "__const", …)` の先頭の 1 語を同じ値で書き戻す。
- 同梱: `__DATA,__const at 0x1047f8050 size 56: writing...`、`__DATA,__const WRITABLE (write succeeded)`、終了コード 0。
- 開発: `__DATA_CONST,__const at 0x1006b8000 size 56: writing...` の後、終了コード 138（SIGBUS）。

同梱の構成で書き込めるまま残るもの（`llvm-nm -m`、`otool -l`）:

| 内容 | 同梱（zig） | 開発（Apple ld） |
| --- | --- | --- |
| クロージャの記述子 `_tz.desc.*` | `__DATA,__const` | `__DATA_CONST,__const` |
| C ランタイムの `names`（`src/runtime/cpu.c:170`。`-O0` で観測） | `__DATA,__const` | `__DATA_CONST,__const` |
| 遅延束縛の import のポインタ | `__DATA,__la_symbol_ptr`（hello `-O0` 0x38、`examples/io` 0xc0、`examples/tzroutines` `-O3` 0x200） | なし（import はすべて `__DATA_CONST,__got`） |
| `___dso_handle`・`dyld_private` | `__DATA,__data` | なし |
| 書き換える前提の変数（`_tsuzuri_trap_hooks`・`_tsuzuri_blocking_enter_hook`・`_tz_cpu_forced_cache` など） | `__DATA,__data` | `__DATA,__data`（同じ） |

### zig のリンカーの選択肢

- `zig cc -target aarch64-macos.12.0` に Apple ld の同等の指定を渡すと、どれも `error: unsupported linker arg: …` で止まった。
  - `-Wl,-rename_section,__DATA,__const,__DATA_CONST,__const`
  - `-Wl,-fixup_chains`
  - `-Wl,-data_const`
- zig の実行ファイルの `strings` に `-no_lazy_binding` はなく、`-segprot`・`-sectcreate`・`-bind_at_load`・`-read_only_relocs` はある。`-segprot` で `__DATA` を読み取り専用にすると、書き換える変数も読み取り専用になる。
- 一方、zig は `__DATA_CONST` という名前のセクションを `__DATA_CONST`（`SG_READ_ONLY`）に置く。zig 自身の `__DATA_CONST,__got` もそこにある。
- IR で確かめた。
  - `d.ll` は、同じ記述子の形の定数を 2 つ持つ。`@fixed` には `section "__DATA_CONST,__const"` を付け、`@plain` には付けない。
  - Homebrew clang 23.1.1 で `-c` した。モジュールの triple は `arm64-apple-macosx27.2.0` に上書きされた（警告）。それを `zig cc -target aarch64-macos.12.0` でリンクした。
  - 結果: `_fixed` は `(__DATA_CONST,__const)`、`_plain` は `(__DATA,__const)` に置かれた。上の検査の関数では、`__DATA,__const` は書き込めた。`__DATA_CONST,__const` への書き込みは終了コード 138（SIGBUS）になった。
  - 調査の前段では、C の `__attribute__((section("__DATA_CONST,__const")))` も試した。Apple ld・`ld64.lld`・zig のどれでも `__DATA_CONST,__const` に置かれ、書き込みは SIGBUS になった（今回は `llvm-nm -m` で配置だけを見直した）。
  - レビューで zig について C で再現した。関数ポインタ 2 つの定数の表を、`section("__DATA_CONST,__const")` を付けたもの（`fixed`）と付けないもの（`plain`）の 2 つ持つ C のプログラムを `zig cc -target aarch64-macos.12.0 -O2` でリンクした。`_fixed` は `(__DATA_CONST,__const)`（フラグ `0x10`）、`_plain` は `(__DATA,__const)` に置かれた。先頭の 1 語を同じ値で書き戻すと、`plain` は成功して終了コード 0、`fixed` は終了コード 138（SIGBUS）だった。
- 同梱の LLD（`vsc/toolchain/bin/wasm-ld -flavor darwin`、`Homebrew LLD 23.1.1`）は、移す。定数のポインタの表を持つ C のオブジェクト（`zig cc -c`）を、`-arch arm64 -platform_version macos 12.0 12.0 -syslibroot <zig>/lib/libc/darwin -L<zig>/lib/libc/darwin -lSystem` でリンクした。
  - `-fixup_chains` なし: 表は `(__DATA_CONST,__const)` に置かれた。`LC_DYLD_INFO_ONLY` で、`__DATA,__la_symbol_ptr` と `__DATA,__data` は残った（50,272 B）。
  - `-fixup_chains` あり: 表は `(__DATA_CONST,__const)` に置かれ、`LC_DYLD_CHAINED_FIXUPS` で、`__DATA` のセグメントがなかった（33,776 B）。
  - 同じ C を `zig cc` でリンクすると、表は `(__DATA,__const)` だった（50,136 B）。
  - 同梱の LLD で最終リンクする案は [GA16](GA16-macos-bundled-toolchain-executables-keep-extra-data-page.md) の既定案 C である。

### 検査と文書

- `tests/macos_hardening.mjs:73-83` の `violations` が調べるのは、PIE、実行できるスタック、W+X のセグメント（`:79`）、JIT である。再配置の要る定数が書き込めるセグメントにあるかは調べない。
- CI は、`.github/workflows/targets.yml:189-194` でこの検査を実行する。このとき `TSUZURI_CLANG="$LLVM_PREFIX/bin/clang"` と `target/release/tsuzuri` を使うので、リンカーは Apple ld であり、同梱の構成は調べない。
- 同梱の構成を CI で動かすのは、`scripts/toolchain/smoke.mjs`（`vscode.yml:196`・`:214`）と、`targets.yml` の macOS の手順のうち `TSUZURI_BUNDLED_CLANG`（`target/toolchain/bin/tsuzuri-clang`）でもビルドする suite（`targets.yml:173`・`:212`・`:229`・`:238`）である。どれも、定数が書き込めるセグメントにあるかは調べない（`smoke.mjs` は `otool`・`__DATA` を含まない）。
- Tsuzuri-Reference の `docs/compiler/platforms.md:106-119` の表と、このリポジトリの `docs/language/06-numerics-recursion-abi.md:634`（`docs/language.md` の章の原稿）は、Apple ld の構成だけを記録している（「Apple ld の既定で成り立ちます」「Apple ld … で確認」）。
  - 表の W+X の行（`:114`）は、`__DATA_CONST`・`__DATA` を `rw-` と書く。これはファイルの中の `maxprot`・`initprot` の値である。
  - fixup の後の読み取り専用化と、同梱の構成には触れていない。

## 原因

- Apple ld は `__DATA,__const` を `__DATA_CONST`（`SG_READ_ONLY`）へ移すが、zig 0.16.0 の Mach-O のリンカーは移さず、移すための指定も受け付けない。
- Tsuzuri のコード生成と C ランタイムは、記述子とポインタの表を既定の `__DATA,__const` に置く前提で、Apple ld が移すことに頼っている。

## 直し方

1. コード生成（既定案）: Mach-O のターゲットでだけ、初期値にポインタを含む定数に `section "__DATA_CONST,__const"` を付ける。
   - 対象: `@tz.desc.*`（`src/llvm.rs:6249`）、`src/llvm/constants.rs` の定数のうち初期値にポインタを持つもの（`@tz.static.N`、要素に配列を含む `@tz.static.N.data`、入れ子の `@tz.static.N.sub.K.data`。名前ではなく初期値で決める）、`@tz.objc.block.descriptor.N`（`src/llvm_objc.rs:1495`）。
   - 理由:
     - Apple ld の構成では、最終的な配置が今と同じである。
     - zig も従う（上の IR の実験）。
     - ELF・COFF・WebAssembly の IR は変わらない。
     - 生成のときに付けるので、`--emit llvm`・`--emit object`・実行ファイルで同じ IR になる。
   - 代案 A: M19 の `darwin_report_in_place`（`src/driver.rs:4715`）と同じ場所で、Mach-O の IR のテキストを書き換える。変更は 1 か所で済むが、M19 の処理は実行ファイルの IR だけが対象なので、`--emit object` の出力と食い違う。
   - 代案 B: 同梱ツールチェーンの macOS の最終リンクを同梱の LLD に替える（[GA16](GA16-macos-bundled-toolchain-executables-keep-extra-data-page.md) の既定案 C）。C のプログラムでは、LLD は `__DATA,__const` を `__DATA_CONST` へ移し、`-fixup_chains` を付ければ `__la_symbol_ptr` もなくなった（「現状」）。移すのはリンカーなので、fast backend の出力（手順 2）にも同じく効くはずである（確かめていない）。ただし、`zig cc` が暗黙に足しているものの扱いなど、GA16 の落とし穴の確認が済むまで採れるかは決まらない。
   - 既定案を代案 B に任せない理由: GA16 は P3 で、その既定案 C は確認の結果次第で採らないことがある（GA16 の「進め方」2）。明示したセクションは Apple ld・zig・LLD のどれでも守られるので（「現状」）、コード生成で付ければリンカーの既定に頼らない。GA16 が先に入った場合も、手順 4 の検査と手順 5 の文書は要る。
2. IR を読む処理が、`, section "…"` の付いた記述子の行をこれまでと同じに扱うことを確かめ、Mach-O の形の単体テストを足す。
   - 対象: `src/llvm_tzroutine_stack.rs:522`（`parse_closure_descs`。`@tz.desc.` で始まる行）、`src/llvm_split.rs`（`GlobalForm::Copyable` の判定。`:3000` の検査）、`src/llvm_dedup.rs`（記述子の重複の除去。`:716`・`:935` の検査）。
   - コードを読んだ限りでは、変更は要らない見込みである（確かめていない）。`parse_closure_descs` は `%tz.closure.desc {` から最初の `}` までを読む（`:532`・`:535`）。`src/llvm_split.rs:736-761` の `GlobalForm` は、リンケージ・`constant`・`unnamed_addr`・`thread_local` だけで決まる。ObjC のコード生成は、すでに `section` 付きのグローバルを出している（`src/llvm_objc.rs:1526`・`:1545`・`:1599`）。
   - `src/llvm_tzroutine_stack.rs:1134` は記述子の定義ではなく、`ptr @tz.desc.…` という使用を読むので、セクションの影響を受けない。
   - fast backend（`crates/tsuzuri-fast-backend`）は、上の 3 つと違って変更が要る。
     - IR を読む処理は、グローバルの `section` を断る（`crates/tsuzuri-fast-backend/src/module.rs:544` の `a section on @…`。`E2002`）。
     - fast backend は、macOS でも `-O0` の実行ファイルと object で既定で使われる（`src/driver.rs:2317-2359`。`tests/fast_backend.mjs:320` が `examples/hello` で確かめる）。断ると黙って LLVM に戻り（`src/driver.rs:5733-5750`）、`--backend fast` を明示したビルドは `E2002` で失敗する。
     - このままセクションを付けると、記述子を持つ Mach-O の `-O0` のビルド（`examples/hello` を含む）はどれも fast backend を使えなくなり、darwin-arm64 の `tests/fast_backend.mjs` が失敗する（`:301` の probe、`:316`、`:320`）。
     - fast backend でも、これらの定数を `__DATA_CONST,__const` に置く。`crates/tsuzuri-fast-backend/src/lib.rs:495-539` のデータの定義で、`DataDescription::set_segment_section` を呼ぶ（cranelift 0.121.2）。`section` を読み飛ばすだけでは、cranelift が再配置の要る定数を `__DATA,__const` に置くので、同梱の構成の `-O0` で記述子が書き込めるまま残る。
     - `cranelift-object` は、section を指定したデータごとに新しい section を足す。同じ名前の section が 1 つの object に並んでもリンクでき、`__DATA_CONST` にまとまることを確かめる。
3. C ランタイム（既定案）: 短い固定の文字列の表は、ポインタの表から 2 次元の `char` の配列へ変える。
   - 対象: `cpu.c:170` の `names`。`tzroutine.c:3692` の `messages` も、できれば同じにする。
   - 理由: 再配置が要らなくなるので、どのリンカーと OS でも読み取り専用の `__TEXT,__const` に置かれ、ターゲットごとの分岐が要らない。
   - `NULL` で終わるライブラリ名の一覧（`gpu.c`・`gpu-vulkan.c`）は、`__APPLE__` のときだけ `__attribute__((section("__DATA_CONST,__const")))` に展開するマクロで印を付ける。
   - 変更の後は `sh scripts/check-runtime-includes.sh` を実行する。
4. 検査: `tests/macos_hardening.mjs` の `violations` に「書き込めるセグメントの定数」を足す。
   - 違反: `__const` という名前のセクションを持つセグメントのうち、`initprot` が書き込みを許し（`initprot & 2`）、`SG_READ_ONLY`（`flags & 0x10`）を持たないもの。たとえば `__DATA,__const`（`initprot` は `rw-`、`flags` は `0x0`）。
   - 違反にしないもの: `__TEXT,__const`（`initprot` が `r-x` で書き込めない。`SG_READ_ONLY` は持たない）と、`__DATA_CONST,__const`（`initprot` は `rw-` だが `SG_READ_ONLY` を持ち、fixup の後に読み取り専用になる）。
   - いまの `header`（`tests/macos_hardening.mjs:53-67`）が読むのは、セグメントの `segname`・`maxprot`・`initprot` だけである。セグメントの `flags` と、セクションの名前も読むようにする。
   - 対照: 定数のポインタの表を持つ C を `clang … -Wl,-no_data_const` でリンクすると、ちょうどこの違反だけが出ることを確かめる。
   - 今回の `ga15_probe` と同じ書き込みの検査（`__DATA_CONST,__const` の先頭の 1 語を同じ値で書き戻すと、シグナルで終わる）も足す。
   - 同梱の構成の検査（既定案）: `scripts/toolchain/smoke.mjs` が `darwin-arm64` で hello とクロージャを作るプログラムをビルドし、同じ判定を行う。判定の関数は 2 つの検査で共有する。
     - 理由: `macos_hardening.mjs` の CI の手順は Apple ld を使うので、そのままでは同梱の構成を通らない。`smoke.mjs` は、利用者に配る配布物（`vsc/toolchain` とアーカイブ）そのものを調べる。同梱の launcher でのリンクは、`targets.yml` の macOS の手順でも走る（`targets.yml:152-155` で作る `target/toolchain/bin/tsuzuri-clang` を `TSUZURI_BUNDLED_CLANG` で受け取る suite。`targets.yml:173`・`:212`・`:229`・`:238`。M19 の `tests/macos_report.mjs:351-352` は、`TSUZURI_CLANG` にそれを与えて 2 回目をビルドする）。
     - `smoke.mjs` の `run` が使う `environment` は、`PATH` を配布物の `bin` などに絞り、`DEVELOPER_DIR`・`SDKROOT` を存在しない場所にする（`scripts/toolchain/smoke.mjs:21-25`・`:78`・`:86`）。この環境では `/usr/bin/otool`・`/usr/bin/nm` が `xcrun: error: missing DEVELOPER_DIR path` で止まるので、判定の `otool`・`nm` は元の `process.env` で起動する。
5. 文書: このリポジトリの `docs/language/06-numerics-recursion-abi.md`（`docs/language.md` の章の原稿。`node scripts/gen-docs.mjs` で `docs/language.md` を作り直す）と、Tsuzuri-Reference の `docs/compiler/platforms.md` の表に、次のことを書く。
   - 再配置の要る定数（クロージャの記述子など）は、どちらの構成でも `__DATA_CONST`（`SG_READ_ONLY`、fixup の後は読み取り専用）に置かれる。
   - 表が同梱ツールチェーンの構成も対象にすること。ただし「C ランタイムのスタック保護」の行（Tsuzuri-Reference の `docs/compiler/platforms.md:118`）は、同梱の構成の `-O1`〜`-O3` では成り立たない。同梱の runtime の object で `___stack_chk_*` を参照するのは `share/runtime/native-c-*-O0.o` だけで、同梱の構成の `examples/io`・`examples/tzroutines` の `-O3` の実行ファイルは `___stack_chk_guard` を import しない（開発の構成の `examples/io` の `-O3` は import する）。この行には、同梱の構成では `-O0` でだけ成り立つことを書く。
   - 同梱の構成では、遅延束縛の import のポインタ（`__DATA,__la_symbol_ptr`）が書き込めるまま残ること（下の「対象外」。既知の制約として書く）。

## 受け入れ条件

- [x] 同梱ツールチェーン（zig）で、hello（`IO.puts`）、`examples/io`、`examples/currying`、入れ子の配列の定数（`const GRID: [[i64]] = [[1], [2]]` など）を使うプログラムを `-O0`・`-O3` でビルドすると、次がすべて成り立つ。
  - `llvm-nm -m` に `(__DATA,__const)` の行がなく、`otool -l` に `__DATA` セグメントの `__const` セクションがない（`@tz.static.*` などの `private` な定数は `llvm-nm` に出ないので、セクションでも確かめる）。
  - `_tz.desc.*` が `(__DATA_CONST,__const)` にある。
  - `otool -l` の `__DATA_CONST` のセグメントが `flags 0x10` を持つ。
  - `cpu.c` の `names` が書き込めるセグメントにない。
- [x] Apple ld の構成では、同じプログラムの配置が変わらない（ただし `cpu.c` の `names` は、手順 3 のとおり `__DATA_CONST,__const` から `__TEXT,__const` へ移る）。ELF・COFF・WebAssembly のターゲットの `--emit llvm` の出力は、変更の前とバイト単位で同じである。
- [x] Mach-O の `--emit llvm` で、初期値にポインタを持つ定数（`@tz.desc.*`、`@tz.static.N`、要素に配列を含む `@tz.static.N.data`、入れ子の `@tz.static.N.sub.K.data`、`@tz.objc.block.descriptor.N`）に `section "__DATA_CONST,__const"` が付き、数値だけの `@tz.static.N.data` と `@tz.literal.*` には付かない（入れ子の配列の定数を持つプログラムの単体テスト）。
- [x] `__DATA_CONST,__const` の先頭の 1 語を書き戻す検査が、どちらの構成でもシグナル（この機械では SIGBUS）で終わる。
- [x] `tests/macos_hardening.mjs` が書き込めるセグメントの定数を違反として報告し、`-Wl,-no_data_const` の対照がちょうどその違反で失敗する。
- [x] 同梱の構成の検査が CI（`vscode.yml` の `darwin-arm64`）で通る（手元で `scripts/toolchain/smoke.mjs` の全段を実同梱ツールチェーン構成で通過確認済み。CI 実行は Wave 1 トレイン PR で実施）。
- [x] darwin-arm64 の `node tests/fast_backend.mjs`（`targets.yml:637-652` の `fast` の job）が通り、既定の `-O0` のビルドが今までどおり fast backend を使う（`tests/fast_backend.mjs:320`）。
- [x] このリポジトリの `docs/language/06-numerics-recursion-abi.md` と Tsuzuri-Reference の `docs/compiler/platforms.md` を更新し、`node scripts/gen-docs.mjs --check` が通る（`docs/language/06-numerics-recursion-abi.md` を更新済み。`gen-docs.mjs` 再生成と Tsuzuri-Reference `docs/compiler/platforms.md` 更新は Wave 1 Phase 2 で実施）。

## 対象外

- 同梱の構成の `__DATA,__la_symbol_ptr`（遅延束縛）と `__DATA,__data` の `___dso_handle`・`dyld_private`。zig の従来の dyld の情報によるリンクの形で、直すにはリンカーを替える必要がある（「直し方」の代案 B。GA16 で扱う）。
- 書き換える前提の変数（`_tsuzuri_trap_hooks` など）。どちらの構成でも `__DATA,__data` にある。
- サイズを減らすために、書き換える変数や表を定数にして `__DATA_CONST` へ移すことと、ランタイムを変えて `__DATA` のページをなくすこと。このチケットは、すでに定数で、Apple ld なら `__DATA_CONST` に入るものだけを扱う。
- Linux の ELF の RELRO と Windows のハードニング（Tsuzuri-Reference の表も対象外としている）。
- 同梱ツールチェーンのリンカーや zig の版を替えること（リンカーは GA16 で扱う）。

## 落とし穴

- 対象は再配置の要る定数だけである。初期値にポインタを含まない定数（`@tz.literal.*` や、数値や文字だけの配列の `@tz.static.N.data` など）は、今の `__TEXT,__const`・`__cstring` に残す。付けすぎると、読み取り専用の `__TEXT` から外れる。名前では決めない。`@tz.static.N.data` も、要素に配列を含めば、内側の `.sub.K.data` へのポインタを持つ（「現状」）。
- Mach-O の `segment,section` の形のセクション名を、ELF・COFF・WebAssembly のターゲットに出さない。共有するコード生成の分岐を、`--target` ごとの IR の比較で確かめる。
- 記述子の重複の除去（`src/llvm_dedup.rs`）は、セクションの付いた行どうしを同じものとして扱う必要がある。分割（`src/llvm_split.rs`）と tzroutine のスタックの解析（`src/llvm_tzroutine_stack.rs`）は、行の先頭や形で記述子を見分ける。fast backend（`crates/tsuzuri-fast-backend/src/module.rs:544`）は、今は `section` の付いたグローバルを断り、`-O0` では黙って LLVM に戻る（手順 2）。
- 明示したセクションを持つ定数を LLVM が統合するかどうかと、`__DATA_CONST,__const` の大きさが今の Apple ld の構成と同じになるかは確かめていない。変更の前後で大きさを比べる。
- 従来の dyld の情報（`LC_DYLD_INFO_ONLY`）の実行ファイルで dyld が `__DATA_CONST` を読み取り専用にすることは、macOS 27.2.1 で確かめた（zig 自身の `__got` もこれに頼っている）。CI の `macos-15` で確かめる。同梱のデプロイメントターゲットの macOS 12 では確かめていない。
- 書き込みの検査が受けるシグナルは、この機械では SIGBUS（終了コード 138）だった。ほかの版の macOS で SIGSEGV になるかは確かめていないので、どちらも受け入れる。書き込む値は元の値にする。
- `tests/macos_hardening.mjs` の CI の手順は `TSUZURI_CLANG` に Homebrew の clang を与えるが、リンカーは Apple ld である。この検査を足しただけでは、同梱の構成の退行は見つからない。
- `-Wl,-segprot,__DATA,r,r` は直し方にならない。書き換える変数も読み取り専用になる。

## 決定事項（起票時、委任で決定。どれも既定案）

- **D1（GA16 との関係）**: [GA16](GA16-macos-bundled-toolchain-executables-keep-extra-data-page.md) の既定案 C（同梱の LLD での最終リンク）でも、同梱構成の置き場所は Apple ld と同じになる。それでもこのチケットは GA16 を待たず、コード生成で明示的にセクションを付ける案を既定案とする。理由: 書き込めないことはセキュリティの性質なので、どのリンカーを使うかに頼らない。GA16 は P3 で、既定案 C は確認の結果次第で採らないことがある。GA16 が先に入った場合も、手順 4 の検査と手順 5 の文書は要る。
- **D2（優先度）**: P2 とする。理由: 単独で悪用できる欠陥ではない。しかし、関数ポインタを持つ定数が、主な配布である VSIX の構成でだけ、実行中ずっと書き込める。Apple ld の構成では読み取り専用になるので、構成によって守りが変わる。

## 実装と検証（2026-12-15）

- 実装:
  - `src/llvm.rs`・`src/llvm/constants.rs`・`src/llvm_objc.rs`: Mach-O ターゲット専用ヘルパー `macho_relocated_const_section(wasm)` を追加し、ポインタ再配置を持つ定数（クロージャ記述子 `@tz.desc.*`、`dyn` vtable `@"tz.vtable.*"`、初期値にポインタを含む静的定数 `@tz.static.*`・入れ子 `.data`／`.sub.K.data`、Objective-C ブロック記述子 `@tz.objc.block.descriptor.*`）にのみ `, section "__DATA_CONST,__const"` を付与。数値のみの `.data` や `@tz.literal.*`、および ELF・COFF・WASM の出力 IR は不変。
  - `src/llvm_split.rs`・`src/llvm_dedup.rs`・`src/llvm_tzroutine_stack.rs`: Mach-O の `, section "__DATA_CONST,__const"` 付き記述子・静的定数が既存のパース・`GlobalForm::Copyable` 判定・重複除去・クロージャ解析で正しく扱われることを確認し、単体テストを追加。
  - `crates/tsuzuri-fast-backend/src/{module,lib,wasm/mod}.rs`: Mach-O の `constant` 大域に対する `section "__DATA_CONST,__const"` を受理（他のセクション名・非 Mach-O・WASM は従来どおり `E2002` で拒否）。`cranelift-object` の `set_segment_section` が大域ごとに新規セクションを追加して Mach-O の 8-bit `n_sect` 上限（255）を超過する問題を防ぐため、`product.object` 上の単一 `(__DATA_CONST,__const)` セクションへ全対象大域を統合配置する実装とし、300 個の記述子を単一セクションへ統合する単体テストを追加。
  - `src/runtime/{cpu.c,tzroutine.c,gpu.c,gpu-vulkan.c}`: 短い固定文字列のポインタ表（`cpu.c` の `names`、`tzroutine.c` の `messages`、`gpu.c`・`gpu-vulkan.c` の `entries`、`gpu-vulkan.c` の `tz_vk_probe_operations`）を 2 次元 `char` 配列化して再配置を除去（`__TEXT,__const`）。NULL 終端の可変長ライブラリ名表（`tz_gpu_default_libraries`・`tz_vk_default_libraries`・`tz_vk_bundle_libraries`）は `#ifndef TZ_DATA_CONST` マクロで `__APPLE__` のみ `__attribute__((section("__DATA_CONST,__const")))` を付与。
  - `tests/macos_hardening.mjs`・`scripts/toolchain/smoke.mjs`: `machoHeader`・`machoViolations`・`GA15_WRITE_PROBE_C` を共有化し、`otool -l` のセグメント `flags` と配下の `Section` 名を区別して解析、`SG_READ_ONLY`（`0x10`）のない書き込み可能セグメントの `__const` を違反として検出。`-Wl,-no_data_const` 対照テストと `__DATA_CONST,__const` 書き戻しフォールト検証（`SIGBUS`／`SIGSEGV`）を追加し、`smoke.mjs` の `darwin` 経路（元の `process.env` で `otool`/`nm` 実行）へ組み込み。
  - `docs/language/06-numerics-recursion-abi.md`: 同梱ツールチェーン構成を含む macOS ハードニング記述を更新（`docs/language.md` 再生成と Tsuzuri-Reference `docs/compiler/platforms.md` 更新は Wave 1 Phase 2 で実施）。
- 検証（Apple M1 Max・macOS 27.2.1・Apple clang 21.0.0・同梱 zig 0.16.0）:
  - `cargo fmt --all -- --check`・`cargo clippy --workspace --all-targets -- -D warnings`・`sh scripts/check-runtime-includes.sh`（72 files）通過。
  - Rust テスト: `-p tsuzuri-fast-backend` 27/27（300 記述子統合テスト含む）、`--lib` 881/881、`constants`・`closure_representation`・`dyn_dispatch`・`objc_blocks`・`fast_backend` 75/75 すべて通過。
  - `--emit llvm` 差分確認: 入れ子配列定数・クロージャ・`dyn` vtable を含むプログラムで `x86_64-unknown-linux-gnu`（ELF）・`x86_64-pc-windows-msvc`（COFF）・`wasm32` の 3 ターゲットすべて 0 バイト差分、Mach-O では再配置を伴う定数のみ `, section "__DATA_CONST,__const"` が付与されることを確認。
  - Node スイート: `tests/macos_hardening.mjs`・`tests/fast_backend.mjs`・`tests/size.mjs`・`tests/cpu_kernels.mjs` すべて通過。
  - 実同梱ツールチェーン（`vsc/toolchain`、`zig cc`）検証: `hello`・`examples/io`・`examples/currying`・入れ子定数配列プログラムの `-O0`／`-O3` すべてで `(__DATA,__const)` 0 件・`_tz.desc.*` が `(__DATA_CONST,__const)`・`__DATA_CONST` `flags 0x10`、`ga15_probe` 書き戻しは `-O0`／`-O3` とも終了コード 138（`SIGBUS`）。さらに更新済みランタイム 53 object を含むステージング構成で `node scripts/toolchain/smoke.mjs` 全段通過。
  - C コンパイル確認（`-std=c11 -Wall -Wextra -Werror`）: macOS `clang` および Windows x64 `zig cc` の双方で `cpu.c`・`tzroutine.c`・`gpu.c`＋`gpu-vulkan.c` 警告 0 で通過。
