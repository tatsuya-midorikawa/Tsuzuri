# GA16: macOS の同梱ツールチェーン（VSIX）で作る実行ファイルが、zig のリンカーのために 16 KiB の `__DATA` ページを余分に持ち、PM17 のサイズ削減が届かない

| 項目 | 内容 |
| --- | --- |
| ID | GA16 |
| 優先度 | P3（サイズだけの問題で、実行結果は変わらない。macOS で VSIX の同梱ツールチェーンを使う利用者の小さな実行ファイルが 16 KiB 大きくなる。`examples/hello` の `-O3` では 34,776 B が 51,368 B（+47.7%）になる） |
| 規模 | M（同梱構成のサイズ計測を `tests/size.mjs` に足して CI で走らせる部分は S。Mach-O の最終リンクを chained fixups を出せるリンカーへ切り替える部分は、launcher の変更と同梱構成の native の検査の確認を含む） |
| 依存 | [PW00](../../_perfs/_completed/PW00-wave0-measurement-correction-and-rebaseline.md) |
| 後続 | [PW01](../../_perfs/_completed/PW01-wave1-approval-free-p0-measures.md) |
| 関連 | [PM17](../../_perfs/_completed/PM17-elide-unused-blocking-hooks-and-const-writeln-binary-size.md)（非並行の実行ファイルから `__DATA,__data` を除いた。その削減は開発構成でだけ確かめている）, [GA15](GA15-macos-bundled-zig-link-leaves-relocated-constants-writable.md)（クロージャの記述子が同梱構成で `__DATA,__const` に入る問題。このチケットの既定案 C は、その置き場所も Apple ld と同じにする）, [PM08](../../_perfs/_completed/PM08-binary-size.md)（`tests/size.mjs`）, [PB13](../../_perfs/_completed/PB13-parallel-thinlto-and-lto-cache.md)（launcher の ThinLTO が同梱の LLD を使う経路）, [PB03](../../_perfs/_completed/PB03-llvm-handoff.md)（`TSUZURI_LINKER`） |
| 親 | [PW01](../../_perfs/_completed/PW01-wave1-approval-free-p0-measures.md) |
| 状態 | done |
| 起票 | 2026-12-14（リリースビルド時間とバイナリサイズの調査で発見。HEAD `81f331fe`。同梱構成は同日 17:41 に `main` から作った `vsc/toolchain` で計測） |
| 承認 | 不要（言語の意味と利用者が書くものは変えない。同梱ツールチェーンの Mach-O のリンク経路と検査の変更。ただし Apple の `ld` を使う案を選ぶ場合は、同梱構成の出力が利用者の環境に依存するようになるので、その判断を記録する） |
| 主な影響ファイル | `tests/size.mjs`, `.github/workflows/targets.yml`, `scripts/toolchain/clang.rs`, `scripts/toolchain/smoke.mjs`, `src/cache.rs`（LLD の識別をキーに入れる）, `src/driver.rs`（コメント）, `src/main.rs`（`TSUZURI_LINKER` のヘルプ）, `docs/architecture/02-build-cache-and-platform.md`, `docs/architecture/01-overview-and-principles.md`, `docs/benchmarks.md`, `benchmarks/results.md`, `benchmarks/results.html`, `_features/GUIDE.md`, `_features/README.md`, `vsc/Development.md` |

## 現状

このチケットは性能改善計画（改訂 2）の Wave 1（親 [PW01](../../_perfs/_completed/PW01-wave1-approval-free-p0-measures.md)）が子チケットとして引き受ける（2026-12-15）。Wave 1 の [PM22](../../_perfs/_completed/PM22-eliminate-remaining-data-section-in-single-thread-executables.md) が単一スレッドの実行ファイルから `__DATA,__data` を除いても、VSIX の macOS の構成では、このチケットの既定案 C が入るまで `__DATA` のページが残り、削減が利用者に届かないからである。PM22 と `tests/size.mjs`・`src/driver.rs`・`docs/architecture/01-overview-and-principles.md`・`02-build-cache-and-platform.md` を、[PB51](../../_perfs/_completed/PB51-whole-build-cache-evict-scans-metadata-on-every-store.md)・[GA17](GA17-macos-xcrun-shim-tool-memo-ignores-selected-clang.md)・[GA18](GA18-cache-lock-left-by-interrupted-store-blocks-key-for-thirty-days.md) と `src/cache.rs` を共有するので、依存を [PW00](../../_perfs/_completed/PW00-wave0-measurement-correction-and-rebaseline.md) にした。`node scripts/repo-kb.mjs train` は、Wave 0 が閉じた後にこのチケットを選び、これらと同じレーンの最後に置く（PM23 → PM22 → GA17 → GA15 → GA18 → PB51 → GA16。PW01 の設計）。`docs/benchmarks.md`・`_features/GUIDE.md`・`_features/README.md` の部分は、並列のレーンではなく統合したブランチで、このチケットのコミットに入れる。`docs/benchmarks.md` の hello の構成は、Wave 0 の [PX06](../../_perfs/_completed/PX06-measurement-records-config-notes-and-ledger-summary.md) が同じ形ですでに書いていれば、書き直さない。

### 2 つの構成のサイズ

- 開発構成: `target/release/tsuzuri` を Apple clang 21.0.0（`clang-2100.4.1.1`）と Apple の `ld`（`ld-27106.1`、Command Line Tools）で使う。
- 同梱構成: `vsc/toolchain`（`manifest.json` は compiler `tsuzuri 2026.12.14+stable.1`、zig 0.16.0、clang 21.1.8。`bin/tsuzuri` は `target/release/tsuzuri` と同じバイト列）を使う。launcher の `tsuzuri-clang` は macOS で `zig cc -target aarch64-macos.12.0` を起動する（`scripts/toolchain/clang.rs:20-21` の `NATIVE_TARGETS`、`scripts/toolchain/clang.rs:598-599`）。最終リンクは zig 自身の Mach-O リンカーが行う。
- 2 つの構成で同じプログラムを `-O3` でビルドした（キャッシュは空の `TSUZURI_CACHE_DIR`）。サイズはどちらも決まった値で、`examples/io` は同梱構成で 3 回（新しいキャッシュ 2 回と `--no-cache`）ビルドして同じバイト列だった。

| プログラム（`-O3`） | 開発構成 | 同梱構成 | 差 |
| --- | --- | --- | --- |
| `examples/hello` | 34,776 B | 51,368 B | +16,592 B |
| `examples/point` | 50,328 B | 66,600 B | +16,272 B |
| 浮動小数点の書式（`let text = $"{x:.2}"` を `IO.puts` する 5 行のプログラム） | 68,200 B | 84,600 B | +16,400 B |
| `examples/io` | 69,656 B | 70,008 B | +352 B |

- PM17 の記録は `examples/hello` `-O3` が 34,792 B で、HEAD の開発構成では 34,776 B だった。
- `examples/io` の差が小さいのは、開発構成でも `__DATA,__data`（60 B。`_tsuzuri_trap_hooks`・`_tsuzuri_cpu_features.cached`・`__MergedGlobals`）があり、どちらの構成もこのページを持つからである。
- 以前の調査では、同梱構成の `examples/io` に 71,624 B という値も出ていた。この値は再現しなかった。2026-10-11 に作った古い `target/toolchain` を同じコンパイラーと使うと、`examples/io` は 71,496 B、`examples/hello` は 51,688 B になった。

### 何がページを占めるか（`size -m -l`・`otool -l`・`nm -m`）

- 開発構成の `examples/hello`:
  - `__DATA_CONST`（ファイル位置 16384）は `__const` 56 B（`_tz.desc.Result.get.$mono.1.0`・`_tz.desc.$lambda.2.3`）と `__got` 88 B を持つ。
  - `__DATA` は zerofill の `__bss`（133,192 B）だけで、ファイル上の大きさは 0 である。
  - load command は `LC_DYLD_CHAINED_FIXUPS` と `LC_DYLD_EXPORTS_TRIE`。`LC_BUILD_VERSION` は `minos 12.0`・`sdk 27.2`・`tool 3`（ld）である。
- 同梱構成の `examples/hello`:
  - `__TEXT` に `__stub_helper`（132 B）がある。
  - `__DATA_CONST`（ファイル位置 16384）は `__got` 24 B だけを持つ。
  - `__DATA`（ファイル位置 32768）は次の 3 つの section を持ち、16 KiB のファイルページを 1 つ使う。
    - `__la_symbol_ptr` 72 B。
    - `__const` 56 B。クロージャの記述子（`_tz.desc.*`）で、[GA15](GA15-macos-bundled-zig-link-leaves-relocated-constants-writable.md) の対象である。
    - `__data` 8 B。`dyld_private` と `___dso_handle` が同じアドレスにある。
  - `__LINKEDIT` はファイル位置 49152 から始まる。
  - load command は `LC_DYLD_INFO_ONLY`（古い形式の遅延バインド）で、`LC_BUILD_VERSION` は `minos 12.0`・`sdk 26.4`・`ntools 1`・`tool 5`・`version 0.0` である。`tool 5` は zig の `lib/std/macho.zig` の `TOOL.ZIG`（`// Unofficially Zig`）で、SDK の `mach-o/loader.h` の `TOOL_LD` は 3、`TOOL_LLD` は 4 である。
- 同梱構成の `examples/point` は `__DATA,__const` を持たないが、`__la_symbol_ptr` 24 B と `__data` 8 B（`dyld_private`・`___dso_handle`）のために、同じく 16 KiB のファイルページを持つ。GA15 で記述子を `__DATA` から出しても、このページは残る。
- 対象の版は妨げになっていない。開発構成も同じ `minos 12.0` だが、`LC_DYLD_CHAINED_FIXUPS` を出し、遅延バインドの section を持たない。
- C の `int main(void) { return 0; }` を `-O2` でビルドした結果:
  - `zig cc -target aarch64-macos.12.0` では 49,992 B で、`__DATA_CONST,__got` 8 B、`__DATA,__data` 8 B（`dyld_private`・`___dso_handle`）、`LC_DYLD_INFO_ONLY` を持つ。
  - Apple clang（`-mmacosx-version-min=12.0`）では 16,840 B で、`__TEXT` と `__LINKEDIT` だけを持ち、`LC_DYLD_CHAINED_FIXUPS` を使う。
  - したがって、zig のリンカーは import のないプログラムにも `__data` の `dyld_private` を置く。
- `docs/architecture/01-overview-and-principles.md:253` も、同梱の zig のリンカーが `__dso_handle` を Mach-O のヘッダーではなく `__DATA` に置くと書いている。

### zig 0.16 のリンカーで避けられるか

- `zig cc -target aarch64-macos.12.0` に次のリンカー引数を渡すと、どれも `error: unsupported linker arg: <引数>` で止まる。
  - `-Wl,-fixup_chains`
  - `-Wl,-no_fixup_chains`
  - `-Wl,-bind_at_load`
  - `-Wl,-no_lazy`
  - `-Wl,-data_const`
  - `-Wl,-ld_classic`
- `-Wl,-z,now` は受け付けるが、出力は変わらない。`LC_DYLD_INFO_ONLY`・`__stub_helper`・`__la_symbol_ptr`・`__data` が残り、サイズは 50,072 B から 50,080 B になる（`puts` を呼ぶ C のプログラムで確かめた）。
- `zig build-exe --help` の `(Darwin)` のオプションは 13 個（`-install_name`・`--entitlements`・`-pagezero_size`・`-headerpad`・`-headerpad_max_install_names`・`-dead_strip`・`-dead_strip_dylibs`・`-ObjC`・`-framework`・`-needed_framework`・`-needed_library`・`-weak_framework`・`-F`）で、chained fixups・遅延バインド・`__DATA_CONST` に当たるものはない。
- `zig build-exe -flld -target aarch64-macos.12.0` は `error: using LLD to link macho files is unsupported` で止まる。zig 0.16 の中では、Mach-O を zig 自身のリンカー以外でリンクできない。

### 同梱の LLD なら避けられる

- 同梱構成には、多機能の LLD（`bin/wasm-ld`。`-flavor darwin --version` は `Homebrew LLD 23.1.1`）と `lib/…-liblldMachO.23.1.dylib` がすでにある。launcher は ThinLTO の要約の生成でこれを使っている（`scripts/toolchain/clang.rs:517-531`、`:831-835`）。
- zig は `zig/lib/libc/darwin/libSystem.tbd` を同梱している。
- `puts` を呼ぶ C のプログラムを `zig cc -c` でオブジェクトにし、同梱の LLD で zig の `libSystem.tbd` に対してリンクした（`-flavor darwin -arch arm64 -platform_version macos 12.0 12.0 -syslibroot <zig>/lib/libc/darwin -L<zig>/lib/libc/darwin -lSystem`）。
  - `-fixup_chains` を付けないと 50,064 B になった。`LC_DYLD_INFO_ONLY`・`__la_symbol_ptr`・`__data` を持つ。
  - `-fixup_chains` を付けると 33,664 B になった。`LC_DYLD_CHAINED_FIXUPS` を使い、`__DATA` segment を持たない。LLD が ad-hoc で署名し（`flags=0x20002(adhoc,linker-signed)`）、実行すると `hi` を出力した。
- 開発構成で `TSUZURI_LINKER=lld` を使い、`ld64.lld` を同梱の LLD へのシンボリックリンクとして `PATH` に置いて `examples/hello` を `-O3` でビルドした。結果は 51,344 B で、`LC_DYLD_INFO_ONLY`、`__la_symbol_ptr` 72 B、`__data` 8 B（`__dyld_private`）を持った。LLD もこの対象の版では `-fixup_chains` がないと chained fixups を出さない（`minos` が 13.0 以上で既定が変わるかは確かめていない）。
- 一方、LLD はクロージャの記述子を `__DATA_CONST,__const` に置いた。
- レビューで、定数のポインタの表（`static const char *const names[]`）を足した C のプログラムでも確かめた（同じ LLD の引数）。
  - `-fixup_chains` なし: 50,272 B。表は `(__DATA_CONST,__const)` に置かれ、`__DATA` には `__la_symbol_ptr` と `__data` が残った。
  - `-fixup_chains` あり: 33,776 B。表は `(__DATA_CONST,__const)` に置かれ、`__DATA` のセグメントはなかった。
  - `zig cc` でリンクすると 50,136 B で、表は `(__DATA,__const)` に置かれた。
  - したがって、手順 3 の既定案 C は、GA15 の記述子と C ランタイムの表の置き場所も同梱構成で Apple ld と同じにする。GA15 が対象外にした `__la_symbol_ptr` もなくなる。

### 検査が同梱構成を見ていない

- PM17 の検査（`tests/size.mjs:263` の節）は、darwin-arm64 で `examples/hello` `-O3` が 35,000 B 以下であること（`tests/size.mjs:311-312`）と、`size -m` に `Section __data:` と `Section __thread_vars:` がないこと（`tests/size.mjs:313-316`）を確かめる。
- このスイートは第 1 引数のコンパイラーで走る（`tests/size.mjs:13`）。CI では開発構成でしか走らない。
  - darwin: `.github/workflows/targets.yml:514-519`。`target/release/tsuzuri` と `TSUZURI_CLANG="$LLVM_PREFIX/bin/clang"`（Homebrew の `llvm@21`。`targets.yml:136-138`）を使う。
  - Windows: `.github/workflows/windows.yml:378-380`。
- 同梱構成の hello は 51,368 B で `Section __data: 8` を持つので、このスイートを同梱構成のコンパイラーで走らせれば、2 つの検査は失敗するはずである（スイートは走らせていない。確かめていない）。
- 同梱構成を検査するのは `vscode.yml` の `npm run test:toolchain`（`.github/workflows/vscode.yml:196`、`vsc/package.json:127` が `scripts/toolchain/smoke.mjs` を走らせる）と、アーカイブの smoke（`.github/workflows/vscode.yml:214`）である。ほかに `targets.yml` の darwin-arm64 の `suites`・`strings-tools` の job が `scripts/toolchain/bundle.mjs` で `target/toolchain` を作り（`targets.yml:152-155`）、macOS の suite の一部は `TSUZURI_BUNDLED_CLANG` で同梱の launcher でもビルドする（`targets.yml:173`・`:229` など）。どれもサイズは見ない。
- `smoke.mjs` は `-Oz --strip` のビルド（`scripts/toolchain/smoke.mjs:267-271`）を含むが、出力の文字列だけを確かめ、サイズも segment も見ない。
- `tests/size.mjs:3-4` の冒頭のコメントは「size や速度のしきい値は合否の条件にしない」と書いているが、PM17 が足した `<= 35000` の検査（`tests/size.mjs:312`）と食い違っている。

### 説明が実際と食い違っている

- 次の 3 か所は、同梱構成はいつも LLD でリンクすると書いている。しかし macOS の同梱構成は zig 自身の Mach-O リンカーでリンクする（上の `-flld` のエラーと、`LC_BUILD_VERSION` の `tool 5`。Apple ld の出力は `tool 3`、LLD の出力は `tool 4`）。
  - `scripts/toolchain/clang.rs:165-166` の「it brings its own C library, and always links with LLD」。
  - `src/driver.rs:2763` の「The bundled launcher links with LLD whatever it is told」。
  - `src/main.rs:426-428` の `TSUZURI_LINKER` のヘルプの「the bundled Clang always does」。
- 次の箇所の `examples/hello` のサイズは開発構成の値だが、どの構成の値かを書いていない。
  - `docs/benchmarks.md:217` の 34,792 bytes と、それを C の実行ファイル（33,432 bytes）と「同等水準」とする比較。
  - `docs/architecture/02-build-cache-and-platform.md:81-83`。
  - `benchmarks/results.md:20`・`:295`・`:302` の 34,776 B（34.8 KB）と、それを C（33.4 KB）と同等とする比較（`:20` の「C同等」と、`:302` の「PM17 による `__DATA` ページ除去で」C と同等とする文）。
  - `benchmarks/results.html:1487`・`:1492`・`:2312`・`:2338` の 34.8 KB と、それを C（33.4 KB）と「同等水準」とする比較（`:2338`）。

### 再現

```sh
R=/path/to/Tsuzuri; S=<作業ディレクトリ>; T=$R/vsc/toolchain   # npm run toolchain で作った配布物
mkdir -p $S/dist/bin && cp $R/target/release/tsuzuri $S/dist/bin/
for f in $(ls $T/bin); do [ "$f" != tsuzuri ] && ln -sf $T/bin/$f $S/dist/bin/$f; done
for f in zig lib licenses share manifest.json; do ln -sf $T/$f $S/dist/$f; done
TSUZURI_CACHE_DIR=$S/cache-dev    $R/target/release/tsuzuri build $R/examples/hello -O3 -o $S/hello-dev
TSUZURI_CACHE_DIR=$S/cache-bundle $S/dist/bin/tsuzuri       build $R/examples/hello -O3 -o $S/hello-bundle
stat -f %z $S/hello-dev $S/hello-bundle          # 34776 / 51368
size -m -l $S/hello-bundle | grep -E 'Segment|Section'
otool -l $S/hello-bundle | grep -E 'cmd LC_DYLD'    # LC_DYLD_INFO_ONLY（開発構成は LC_DYLD_CHAINED_FIXUPS）
nm -m $S/hello-bundle | grep -E '__DATA,__(data|const)'
# zig のリンカーの引数と、同梱 LLD の -fixup_chains（main.c は puts を呼ぶ C のプログラム）
export ZIG_GLOBAL_CACHE_DIR=$S/zig-global ZIG_LOCAL_CACHE_DIR=$S/zig-local
$T/zig/zig cc -target aarch64-macos.12.0 -O2 main.c -Wl,-fixup_chains -o a   # error: unsupported linker arg: -fixup_chains
$T/zig/zig cc -target aarch64-macos.12.0 -O2 -c main.c -o main.o
$T/bin/wasm-ld -flavor darwin -arch arm64 -platform_version macos 12.0 12.0 \
  -syslibroot $T/zig/lib/libc/darwin -L$T/zig/lib/libc/darwin -lSystem -fixup_chains main.o -o b   # 33,664 B、__DATA なし
```

## 原因

- zig 0.16 の Mach-O リンカーは、import の呼び出しに古い形式の遅延バインドを使う。そのため次の 3 つを出す。
  - `LC_DYLD_INFO_ONLY`
  - `__TEXT,__stub_helper`
  - `__DATA,__la_symbol_ptr`
- さらに、`dyld_private` と `___dso_handle` を `__DATA,__data` に置く。
- 書き込める `__DATA` にファイル上の中身があるので、Mach-O の 16 KiB のページが 1 つ増える。
- Apple の `ld` は `minos 12.0` の arm64 で chained fixups を出し、`__DATA_CONST` の `__got` で import を解決する。したがって、PM17 が `__DATA,__data` を除いた実行ファイルには、ファイル上の `__DATA` が残らない。
- zig 0.16 には、この形式を変えるオプションも、Mach-O を LLD でリンクする道もない（「現状」）。
- [GA15](GA15-macos-bundled-zig-link-leaves-relocated-constants-writable.md) の記述子の置き場所は別の要因である。GA15 を直しても、`__la_symbol_ptr` と `__data` のためにページは残る（`examples/point` がその例）。

## 進め方

1. **同梱構成のサイズ計測を足す（このチケットの必ず出す成果物。リンカーの変更より先に入れる）。**
   - 既定案: `tests/size.mjs` に同梱構成のモードを足す。理由は 2 つある。
     - PM17 の検査（35,000 B 以下、`__data` なし）がこのスイートにある。
     - 開発構成の値と並べて読める。
   - モードは明示の引数（たとえば `node tests/size.mjs <配布物>/bin/tsuzuri --bundle`）で選ぶ。`<コンパイラー>/../../manifest.json` がなければ失敗させ、構成の取り違えを防ぐ。ただし配布物と認められても、環境に `TSUZURI_CLANG` があれば、コンパイラーは同梱の launcher ではなくそれを使う（`src/driver.rs:9168-9171`。`tests/size.mjs:18` は `process.env` を引き継ぎ、`targets.yml:517` は `TSUZURI_CLANG` を export する）。同梱モードでは `TSUZURI_CLANG` を環境から除き（手順 3 の後は、launcher が LLD を選ぶ `TSUZURI_LLD`・`TSUZURI_WASM_LD` も除く）、`<コンパイラー> toolchain info` が `TSUZURI_CLANG: bundled` と出すことも確かめる。
   - このモードは darwin-arm64 で、`examples/hello`・`examples/point`・浮動小数点の書式のプログラムを `-O3` でビルドする。プログラムごとに次の 4 つを出力する。
     - ファイルサイズ。
     - `__DATA` segment のファイル上の大きさ（`otool -l` の `filesize`）。
     - `__DATA` の section の一覧。
     - `LC_DYLD_INFO_ONLY` と `LC_DYLD_CHAINED_FIXUPS` のどちらを持つか。
   - 速度のしきい値は入れない。サイズの検査は手順 4 で入れる（AGENTS.md）。
   - `targets.yml` の darwin-arm64 の `strings-tools` の job に、開発構成の `node tests/size.mjs`（`targets.yml:514-519`）の後でこのモードを走らせる step を足す（D2）。
   - 代わりに `scripts/toolchain/smoke.mjs` にサイズの報告を足す案もある。しかし `smoke.mjs` は配布物が動くことを確かめるスクリプトで、開発構成の値と並ばないので、既定案にしない。
2. **リンカーを選ぶ。** 次の 3 案を比べる。

   | 案 | 結果 | 利点 | 欠点 |
   | --- | --- | --- | --- |
   | A. zig 0.16 のリンカーのまま、上流の対応を待つ | 変わらない | 何も変えない | zig にオプションがなく（「現状」）、時期を決められない |
   | B. Xcode か Command Line Tools があれば、Apple の `ld` で最終リンクする | 開発構成と同じ（hello 34,776 B） | 開発構成とバイト列が近づく | 同じ VSIX でも、Command Line Tools の有無と版（`ld-27106.1`、`LC_BUILD_VERSION` の `sdk 27.2`）で出力が変わる。今の同梱構成は、framework をリンクするときだけ `xcrun --show-sdk-path` を使う（`docs/language/01-overview-and-declarations.md:588`）。B ではそれが常に要る。ないときは今の大きさに戻る。キャッシュのキーとバンドルの同一性（`src/cache.rs`・`src/bundle_identity.rs`）に外部のリンカーを入れる必要がある |
   | C. 同梱の LLD（`wasm-ld -flavor darwin`）で、zig の `libSystem.tbd` に対して `-fixup_chains` を付けて最終リンクする | C のプログラムで 33,664 B、`__DATA` なし（「現状」） | 配布物だけで閉じ、利用者の環境に依らない。LLD と `liblldMachO` はすでに同梱している。再配置の要る定数も `__DATA_CONST` に入る（GA15 の配置が Apple ld と同じになる。「現状」） | launcher に Mach-O のリンク行を組み立てる処理が要る。`zig cc` が暗黙に足しているものを同じにする必要がある（「落とし穴」） |

   - 既定案は C である。配布物だけで決まる出力（再現性）と、Xcode を求めない今の前提を保ったまま、PM17 の削減を VSIX の利用者に届けられるからである。
   - C が「落とし穴」の項目（compiler-rt の関数、framework、共有ライブラリ、ThinLTO、`-g` の dSYM）のどれかで成り立たないと分かったら、B か A に切り替える前に止めて報告する。そのときは、手順 1 の計測と、手順 5 の文書の更新（同梱構成の値と差を書く）だけで閉じる。
3. **既定案 C を実装する。**
   - `scripts/toolchain/clang.rs` の launcher は、Mach-O の最終リンクのとき（`-c`・`-S`・`-E`・`-r` がなく、対象が `aarch64-macos.*` のとき）だけ、`zig cc` ではなく同梱の LLD を起動する。`--emit object` が C ランタイムや codegen unit を 1 つの object にまとめる `-r -nostdlib` のリンク（`src/driver.rs:6797-6809`）は、今のまま `zig cc` で行う。同梱の LLD 23.1.1 は `-r` を「not yet implemented」と警告して無視し、実行ファイルとしてリンクしようとする。リンカーの場所は、ThinLTO と同じく `TSUZURI_LLD` か `TSUZURI_WASM_LD`、なければ `bin/wasm-ld` とする。
   - LLD には次の引数を渡す。
     - `-flavor darwin -arch arm64`
     - `-platform_version macos <最小の版> <SDK の版>`
     - `-syslibroot` と `-L`（zig の `libc/darwin`）
     - `-lSystem`
     - `-fixup_chains`
     - `-dead_strip`（コンパイラーが求めたとき）
     - コンパイラーが渡したオブジェクトとリンク引数
   - C のコンパイルと、Mach-O 以外のリンクは今のまま `zig cc` で行う。
4. **計測を検査にする。** C を入れたら、手順 1 の同梱モードで次を確かめる。
   - `examples/hello` `-O3` が 35,000 B 以下である。
   - `size -m` に `Section __data:` と `Section __la_symbol_ptr:` がない。
   - `otool -l` に `LC_DYLD_CHAINED_FIXUPS` がある。
   - 3 つのプログラムの `__DATA` のファイル上の大きさが 0 である。
   - このとき `tests/size.mjs:3-4` の冒頭のコメントを、サイズの検査を合否に使う今の実際に合わせて直す。
5. **文書と説明を直す。**
   - `scripts/toolchain/clang.rs:165-166`・`src/driver.rs:2763`・`src/main.rs:426-428` の LLD の記述と、`_features/GUIDE.md:2226`・`_features/README.md:1518` の「同梱の zig（lld）」、`vsc/Development.md:119` の「C runtime とリンクは SDK を内包する Zig が担当します」を、実際のリンカーに合わせる。
   - `docs/architecture/01-overview-and-principles.md:253` の `__dso_handle` の記述は、zig のリンカーで Mach-O をリンクしなくなったら書き直す。
   - `docs/architecture/02-build-cache-and-platform.md:81-83`、`docs/benchmarks.md:217`、`benchmarks/results.md:20`・`:295`・`:302`、`benchmarks/results.html:1487`・`:1492`・`:2312`・`:2338` には、サイズがどの構成（Apple の `ld` でリンクする開発構成）の値かを書く。同梱構成の値は `docs/architecture/02-build-cache-and-platform.md` にだけ書く（`docs/benchmarks.md`・`benchmarks/results.md` の計測の手順は変えない）。
   - 利用者に見える `TSUZURI_LINKER` の説明を変えるなら、`docs/language.md` の章の原稿と Tsuzuri-Reference の `docs/compiler/options.md:225` も確かめる。

## 受け入れ条件

- [x] `node tests/size.mjs <配布物>/bin/tsuzuri --bundle`（または手順 1 で決めた形）が darwin-arm64 で、`examples/hello`・`examples/point`・浮動小数点の書式のプログラムの `-O3` について、次を出力する。`targets.yml` の darwin-arm64 の `strings-tools` の job がそれを走らせる。
  - ファイルサイズ。
  - `__DATA` のファイル上の大きさ。
  - dyld の情報の形式（`LC_DYLD_INFO_ONLY` か `LC_DYLD_CHAINED_FIXUPS`）。
- [x] 既定案 C を入れた場合、同梱構成の `examples/hello` `-O3` は次を満たし、同梱モードがそれを検査する。
  - 35,000 B 以下である。
  - `size -m` に `Section __data:` と `Section __la_symbol_ptr:` がない。
  - `otool -l` に `LC_DYLD_CHAINED_FIXUPS` がある。
- [x] 既定案 C を入れた場合、同梱構成の `examples/point` と浮動小数点の書式のプログラムの `-O3` も、ファイル上の `__DATA` を持たない（今はそれぞれ 66,600 B と 84,600 B）。
- [x] 同梱構成で `examples/io` を、毎回新しい空の `TSUZURI_CACHE_DIR` で 2 回と `--no-cache` で 1 回ビルドすると、3 つが同じバイト列になる（`cmp`。「現状」と同じ手順。同じキャッシュでの 2 回目はキャッシュの成果物を返し、リンクしない）。
- [x] `vscode.yml` のすべてのホストの `npm run test:toolchain`（同梱構成の `scripts/toolchain/smoke.mjs`）と、`targets.yml`・`windows.yml` の `node tests/size.mjs`（開発構成）が、今までどおり通る。
- [x] `scripts/toolchain/clang.rs`・`src/driver.rs`・`src/main.rs` の、同梱構成のリンカーについての記述が、macOS の Mach-O の最終リンクの実際と一致する。
- [x] `docs/benchmarks.md`・`docs/architecture/02-build-cache-and-platform.md`・`benchmarks/results.md`・`benchmarks/results.html` の `examples/hello` のサイズに、どの構成の値かが書いてある。

## 対象外

- [GA15](GA15-macos-bundled-zig-link-leaves-relocated-constants-writable.md) のクロージャの記述子の置き場所（同梱構成で `__DATA,__const` に入る）の検査と文書。既定案 C は結果としてその置き場所も変えるが（「現状」）、書き込めないことの検査は GA15 で行う。
- ランタイムを変えて `__DATA,__data` の中身を減らし、`__DATA` のページをなくすこと（開発構成の `examples/io` の `_tsuzuri_trap_hooks` などのページ）。このチケットは、リンカーが足すページだけを扱う。
- ベンチマークの計測の手順（測る構成・表）を変えること。
- Linux と Windows の同梱構成の ELF・PE のレイアウト（計測していない）。
- 開発構成で `TSUZURI_LINKER=lld` を使ったときにも同じページが付くこと（「現状」）。直すなら別のチケットにする。
- zig の上流への変更の提案と、zig の版の更新。
- macOS の最小の版（12.0）の変更。
- 遅延バインドと chained fixups の起動時間の比較。測っていない。性能を主張するなら、別に計測する。

## 落とし穴

- **計測には同じコミットの配布物を使う。** 2026-10-11 の `target/toolchain` を今のコンパイラーと使うと、サイズが変わる（`examples/io` 71,496 B、`examples/hello` 51,688 B）。`npm run toolchain` で作り直した配布物を使い、どれを使ったかを記録する。
- **`zig cc` が暗黙に足しているものを確かめる。** たとえば zig の compiler-rt（`f128`・`i128` の演算などの関数）、`libSystem` 以外の stub、`-dead_strip` の扱い、署名がある。LLD に切り替えた後に未定義のシンボルが出ないか（`nm -u`）と、同梱構成の native の検査がすべて通るかで確かめる。何を足しているかは確かめていない。
- **framework のリンクを確かめる。** 同梱構成は framework をリンクするとき `xcrun --show-sdk-path` から `-F`・`-L` を補う（`docs/language/01-overview-and-declarations.md:588`）。LLD のリンク行でも同じ探索になることを確かめる。
- **launcher の他の経路と同時に確かめる。** 次の経路を、新しいリンク行と一緒に確かめる。
  - `--emit shared` の共有ライブラリ（`-dylib`、install name、export）。
  - `-r` の再配置可能なリンク。`ld64.lld` はこれをできない（`src/driver.rs:2757`）。
  - ThinLTO（`-flto=thin`）。LLD で要約を作った後に `zig cc` がリンクしている（`scripts/toolchain/clang.rs:517-531`）。
  - `-g` の dSYM（`dsymutil`）。
  - `--strip` の後の署名の検査（`tests/size.mjs` の `--strip` の節）。
- **PIE のままにする。** 同梱の LLD は arm64 で `-no_pie` を無視し（`wasm-ld: warning: -no_pie ignored for arm64`）、`-fixup_chains` と一緒に渡しても、`PIE` のフラグと `LC_DYLD_CHAINED_FIXUPS` を持つ実行ファイルを作った（レビューで C のプログラムで確かめた）。新しいリンク行でも `tests/macos_hardening.mjs` の PIE の検査が通ることを確かめる。同梱構成でこの suite を走らせると、リンカーに関係なく、`-O3` の C ランタイムの `___stack_chk_guard` の検査（`tests/macos_hardening.mjs:126-128`）で止まる（同梱の runtime の object は `-O0` のものだけがスタック保護を持つ）。PIE の判定（`violations`）は、その前にすべてのプログラムで済んでいる。
- **キャッシュを入れ替える。** launcher（`tsuzuri-clang`）と、`bin/wasm-ld`・`lib/` の LLD の dylib が変わると、バンドルの同一性が変わり、キャッシュも入れ替わる（`src/bundle_identity.rs`。`bin`・`lib` の直下のファイルは署名に入る）。しかし、`TSUZURI_LLD`・`TSUZURI_WASM_LD` が指す配布物の外の LLD は、native のキーに入らない。`TSUZURI_LLD` は `KEY_ENVIRONMENT`（`src/cache.rs:28-50`）になく、`TSUZURI_WASM_LD` は値だけが入り、`wasm-ld` の識別を入れるのは WebAssembly のビルドだけである（`src/cache.rs:1084-1086`・`:1813-1815`）。手順 3 で最終リンクにこの 2 つの変数の LLD を使うなら、`TSUZURI_LLVM_CLANG`・`TSUZURI_ZIG` の上書きのバイナリ（`src/cache.rs:540-558`）と同じく、その LLD の識別を、同梱の launcher でリンクする native の実行ファイル・共有ライブラリ・ランナーのキー（`build_key_chunks`・`input_build_key`・`runner_build_key`）に入れる。変数が未設定のときは何も足さず、今のキーを変えない。LLD の識別は WebAssembly のビルドの `wasm-ld` と同じく `tool_identity`（`<cache>/tools/` のメモ）で求め、上書きのようにバンドルのメモを外さない（`src/cache.rs:373-375`）。外すと、`TSUZURI_WASM_LD` を設定した環境（`targets.yml:139` は macOS の job の後の step すべてに設定する）では、キャッシュを使う同梱の launcher のビルドのたびに配布物全体を読み直す。古いキャッシュの native の成果物が、新しいリンク行や別の LLD の結果として再利用されないことを確かめる。今の ThinLTO のリンク（`scripts/toolchain/clang.rs:521-530`）も同じ変数で LLD を選ぶので同じ欠けがあり、この変更で一緒に直る。
- **計測の値を前後で比べる。** 計測が CI に入る手順 1 の時点では、同梱構成の値は今の大きさのままなので、手順 4 の検査はまだ有効にしない。手順 1 の出力で今の値（hello 51,368 B）を記録し、手順 3 の後の値と比べる。

## 決定事項（起票時、委任で決定。どれも既定案）

- **D1（リンカー）**: 進め方 2 の既定案は C（同梱の LLD に `-fixup_chains` を付けて最終リンクする）とする。理由: 出力が配布物だけで決まり、Xcode を求めない今の前提を保てる。C のプログラムでしか確かめていないので、落とし穴の項目のどれかで成り立たなければ、止めて報告する。
- **D2（計測の場所。PR のレビューで改めた）**: 同梱構成のサイズ計測は、`targets.yml` の darwin-arm64 の `strings-tools` の job で、開発構成の `node tests/size.mjs`（`targets.yml:514-519`）の後に走らせる。理由: その job は、VS Code 拡張と同じ `scripts/toolchain/bundle.mjs` と、`vscode.yml` と同じ LLVM 21・Homebrew の `lld` で `target/toolchain` を作る（`targets.yml:131-139`・`:150-155`）。開発構成の値と同じログに並ぶ。`targets.yml` は、`src/`・`tests/`・`scripts/toolchain/` などを変えた `main` へのマージの後と、`ci:targets`・`ci:full` のラベルを付けた PR で走る。PR で確かめるときは、ラベルを付ける。起票時は `vscode.yml` の darwin-arm64 の job としていたが、「同梱の配布物を作るのはその job だけ」という前提が誤っていた。
- **D3（GA15 との順序）**: [GA15](GA15-macos-bundled-zig-link-leaves-relocated-constants-writable.md) とは独立に進める。GA15 はコード生成で記述子の置き場所を直し、このチケットはリンカーが足すページを扱う。どちらが先に入ってもよい。

## 実装と検証（2026-12-15）

### 実装の概要（既定案 C）

- **`tests/size.mjs` `--bundle` モード & `.github/workflows/targets.yml`（手順 1・4）**:
  - `node tests/size.mjs <配布物>/bin/tsuzuri --bundle` を追加した。`<compiler>/../../manifest.json` の存在を必須とし、子環境から `TSUZURI_CLANG`・`TSUZURI_LLD`・`TSUZURI_WASM_LD` を除去して `<compiler> toolchain info` が `TSUZURI_CLANG: bundled` を報告することを確認したうえで、`darwin-arm64` にて `examples/hello`・`examples/point`・5 行の浮動小数点書式プログラムを `-O3` でビルド・実行し、ファイルサイズ・`__DATA` `filesize`・`__DATA` セクション一覧・dyld コマンドを出力する。
  - `examples/hello <= 35,000 B`、全 3 プログラムで `__DATA` `filesize == 0`、`LC_DYLD_CHAINED_FIXUPS`、`size -m` に `Section __data:` と `Section __la_symbol_ptr:` が無いことをアサートする。冒頭コメントも現行仕様へ更新した。
  - `.github/workflows/targets.yml` の `darwin-arm64` `strings-tools` ジョブに開発構成の `node tests/size.mjs` の直後で `node tests/size.mjs target/toolchain/bin/tsuzuri --bundle` を実行するステップを追加した（D2）。
- **`scripts/toolchain/clang.rs`（手順 3）**:
  - `plan_macho_lld_link` / `execute_macho_lld_link` を追加し、`aarch64-macos.*` の最終リンク（`-c`・`-S`・`-E`・`-r`・サニタイザ・問い合わせフラグ等がない場合）を同梱のマルチコール LLD（`TSUZURI_LLD` → `TSUZURI_WASM_LD` → `bin/wasm-ld`）へ `-flavor darwin -arch arm64 -platform_version macos <min> <sdk> -syslibroot <darwin_dir> -L<darwin_dir> -fixup_chains ... -lSystem` として直接ディスパッチするようにした（`SDKSettings.json` の `MinimalDisplayName` を参照し、不在時は `<min>` を使用）。
  - `-Wl,...`・`-Xlinker`・`-dynamiclib`/`-shared`（`-dylib`）・`-F`/`-L`/`-l`/`-framework`/`-weak_framework`/`-rpath`/`-install_name`/`-exported_symbols_list`/`-oso_prefix` 等を翻訳し、macOS の `libSystem` エイリアス（`-lm`・`-lc`・`-lpthread`・`-ldl` 等）と `-pthread` は `-lSystem` に統合した。同一リンク行に混在する C ソース（`stack.c`・`backtrace.c`・`smoke.mjs` の `ub-main.c`）は `zig cc -target <zig_target> -c`（`UBSAN_TRAP` / `NO_DEBUG_INFO` 適用）でオブジェクト化してから LLD に渡す。`-r -nostdlib`・C コンパイル・非 Mach-O リンクは従来どおり `zig cc` に残した。
- **`src/cache.rs`（落とし穴: 外部 LLD 上書きのキャッシュキー）**:
  - `TSUZURI_LLD` を `KEY_ENVIRONMENT` に追加し、`ToolIdentity::is_bundled_launcher` と `bundled_lld_override_with` を追加した。同梱ランチャーのネイティブ実行ファイル・共有ライブラリ・テスト／ベンチマークランナー（`build_key_chunks`・`input_build_key`・`runner_build_key`）で `TSUZURI_LLD` または `TSUZURI_WASM_LD` が非空のときのみ、`<cache>/bundle/` メモを無効化せずに `tool_identity_of`（`<cache>/tools/` メモ経由。汎用 `lld` バイナリ向けの `-flavor darwin --version` フォールバック付き）をキーに含める。未設定・空のときは追加しない。
- **文書・ヘルプ・ベンチマーク構成注記（手順 5）**:
  - `scripts/toolchain/clang.rs`・`src/driver.rs`・`src/main.rs`（`TSUZURI_LINKER` ヘルプ）・`docs/architecture/01-overview-and-principles.md`・`docs/architecture/02-build-cache-and-platform.md`・`vsc/Development.md`・`_features/GUIDE.md`・`_features/README.md` のリンカー記述を実態へ更新した。
  - `benchmarks/results.md`・`benchmarks/results.html` の `examples/hello` サイズ表記に Apple `ld` 開発構成である旨を明記した（`docs/benchmarks.md` は PX06 記載済みの開発構成注記を保持）。`Tsuzuri-Reference/docs/compiler/options.md:225` は同梱 Clang が常に LLD を使うとは書いておらず更新不要（`TSUZURI_LINKER` の説明変更なし）。

### 同梱構成サイズ前後比較（`darwin-arm64`、`-O3`、`wave1/all` コンパイラ + `vsc/toolchain` ベース）

| プログラム（`-O3`） | 変更前（旧 `tsuzuri-clang` / zig リンカー） | 変更後（新 `tsuzuri-clang` / 同梱 LLD `-fixup_chains`） | 差分 | 変更後 `__DATA` `filesize` / セクション / dyld |
| --- | ---: | ---: | ---: | --- |
| `examples/hello` | 51,368 B（`filesize=80`, `LC_DYLD_INFO_ONLY`） | **34,704 B**（`--strip`: 33,968 B） | **−16,664 B（−32.4%）** | `0 B` / `[__bss]` / `LC_DYLD_CHAINED_FIXUPS` |
| `examples/point` | 66,600 B（`filesize=32`, `LC_DYLD_INFO_ONLY`） | **50,368 B** | **−16,232 B（−24.4%）** | `0 B` / `[]` / `LC_DYLD_CHAINED_FIXUPS` |
| 浮動小数点の書式（5 行） | 84,616 B（`filesize=88`, `LC_DYLD_INFO_ONLY`） | **68,128 B** | **−16,488 B（−19.5%）** | `0 B` / `[__bss]` / `LC_DYLD_CHAINED_FIXUPS` |
| `examples/io` | 70,008 B（`filesize=200`, `LC_DYLD_INFO_ONLY`） | **69,504 B**（3 回 `cmp` 0 B 差） | **−504 B** | `0 B` / `[__bss]` / `LC_DYLD_CHAINED_FIXUPS` |

- `examples/io` は `__DATA` のファイル裏付けページが完全に消えた（`filesize=0`）一方、LLD の `__unwind_info`（4,200 B）により `__TEXT` が 32 KiB 境界を約 1 KiB 跨いで 49,152 B（3 ページ）となったため合計差分は −504 B となった。新しい空の `TSUZURI_CACHE_DIR` 2 回と `--no-cache` 1 回の 3 ビルドはすべて 69,504 B で `cmp` 差分 0 バイトだった。

### 検証結果

- `node tests/size.mjs <staged>/bin/tsuzuri --bundle`（親環境に `TSUZURI_CLANG` / `TSUZURI_LLD` / `TSUZURI_WASM_LD` を混入した状態でも通過、非配布物 `target/debug/tsuzuri --bundle` は `manifest.json` 不在で拒否）: PASS
- `node tests/size.mjs target/debug/tsuzuri`（開発構成 21 セクション）: PASS
- `node scripts/toolchain/smoke.mjs <staged>` および `--discover`（53 事前ビルドランタイム、`--strip`・`-g` dSYM・Debug UBSan トラップ・GA15 `__DATA_CONST`・G51 再現性・PB51 空キャッシュ）: PASS
- macOS 同梱構成 E2E スイート（`TSUZURI_BUNDLED_CLANG` / `TSUZURI_CROSS_CLANG`）: `tests/macos_link_inputs.mjs`, `tests/weak_import.mjs`, `tests/macos_report.mjs`（63 ケース）, `tests/objc_classes.mjs`, `tests/objc_send.mjs`, `tests/objc_export_classes.mjs`, `tests/objc_blocks.mjs`, `tests/objc_exceptions.mjs`, `tests/objc_pools.mjs`, `tests/objc_out_params.mjs`, `tests/objc_weak.mjs`, `tests/main_thread.mjs`, `tests/data_symbols.mjs`, `tests/targets.mjs`（9 ターゲット、6 クロスリンク）, `tests/macos_hardening.mjs`, 実行時 `i128` 除算（`___divti3` / `___udivti3`）, `--emit shared`, `-g` dSYM, `--strip`（ローカルシンボル 0・`codesign -v` OK）: ALL PASS
- `tests/cache.mjs`, `tests/bundle_identity.mjs`, `tests/handoff_tools.mjs`, および実配布物での `TSUZURI_LLD` 同パス上書きによるキャッシュ無効化 E2E: PASS
- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo nextest run --locked --lib -E 'test(cache::tests) | test(server::tests::every_environment_variable)'`（46/46 PASS）, `cargo nextest run --locked --workspace -E 'test(bundled_launcher)'`（10/10 PASS）, `cargo check --all-targets --target x86_64-pc-windows-msvc`: PASS
- `node tests/platforms.mjs`, `node scripts/check-cli-docs.mjs --bin target/debug/tsuzuri`, `node scripts/check-guide-lite.mjs`: PASS

