# GA17: macOS で xcrun のシム `/usr/bin/clang` のツール識別のメモがシムの stat だけで引かれ、`xcode-select -s` や Command Line Tools・Xcode の更新で走る Clang が変わっても古い識別でキャッシュを再利用する

| 項目 | 内容 |
| --- | --- |
| ID | GA17 |
| 優先度 | P2（キャッシュの正しさの不具合。macOS で同梱ツールチェーンを使わず、`PATH` の `clang` が `/usr/bin/clang` になる環境（この Mac の `command -v clang`）で Xcode や Command Line Tools を切り替えるか更新すると、別の Clang が作ったランタイムのオブジェクト、codegen unit のオブジェクトと bitcode、ビルドの成果物を黙って再利用する。古い Xcode へ切り替えた後の `--lto thin` のリンクは、新しい Clang の bitcode を読めずにキャッシュを消すまで失敗しうる（確かめていない）。同梱ツールチェーン（`tsuzuri-clang`）と Homebrew・LLVM の `clang` は実体を直に呼ぶので、この経路では起きない。xcrun のシムは macOS だけにある） |
| 規模 | S（`src/cache.rs` のメモの署名と検証に xcrun の選択の入力を足す変更、`TOOLCHAINS` をキャッシュキーに足す変更、単体テストと macOS の E2E の回帰テスト、`docs/architecture/02-build-cache-and-platform.md` の 1 段落） |
| 依存 | [PW00](../../_perfs/_completed/PW00-wave0-measurement-correction-and-rebaseline.md) |
| 後続 | [PW01](../../_perfs/_completed/PW01-wave1-approval-free-p0-measures.md) |
| 関連 | [PB18](../../_perfs/_completed/PB18-tool-identity-memo-and-parallel-sha256.md)（`<cache>/tools/` のメモ。停止条件 S2、決定事項 D2）, [PB06](../../_perfs/_completed/PB06-build-server.md)（ビルドサーバーは `TOOLCHAINS` を比べる）, [PB01](../../_perfs/_completed/PB01-prebuilt-runtime.md)（`runtime/`）, [PB07](../../_perfs/_completed/PB07-incremental-codegen.md)（`units/`）, [PB13](../../_perfs/_completed/PB13-parallel-thinlto-and-lto-cache.md)（`ta-*.json` と `thinlto/`）, [PB17](../../_perfs/_completed/PB17-pre-analysis-build-cache-short-circuit.md)（`inputs/`） |
| 親 | [PW01](../../_perfs/_completed/PW01-wave1-approval-free-p0-measures.md) |
| 状態 | done |
| 起票 | 2026-12-14（リリースビルド時間とバイナリサイズの調査で、ツール識別の費用を読んでいて発見。HEAD `81f331fe`） |
| 承認 | 不要（キャッシュの識別を実際に走る Clang に合わせる修正。言語の意味、診断、生成コードは変わらない） |
| 主な影響ファイル | `src/cache.rs`, `tests/cache.mjs`, `docs/architecture/02-build-cache-and-platform.md`（`docs/architecture.md` は `node scripts/gen-docs.mjs` で作り直す） |

## 現状

このチケットは性能改善計画（改訂 2）の Wave 1（親 [PW01](../../_perfs/_completed/PW01-wave1-approval-free-p0-measures.md)）が子チケットとして引き受ける（2026-12-15）。Wave 1 の [PB51](../../_perfs/_completed/PB51-whole-build-cache-evict-scans-metadata-on-every-store.md)（成果物キャッシュの掃除）・[GA18](GA18-cache-lock-left-by-interrupted-store-blocks-key-for-thirty-days.md) と `src/cache.rs`・`tests/cache.mjs`・`docs/architecture/02-build-cache-and-platform.md` を共有するからである（`src/cache.rs` は [GA16](GA16-macos-bundled-toolchain-executables-keep-extra-data-page.md) も変える）。Wave の外に残すと、どの Wave のトレインの計画にも出る（`--exclude` で外すと、このチケットの影響ファイルがロックされ、重なる Wave の子チケットまで選ばれなくなる。[PW00](../../_perfs/_completed/PW00-wave0-measurement-correction-and-rebaseline.md) の D4）。依存を PW00 にしたので、`node scripts/repo-kb.mjs train` は Wave 0 が閉じた後にこのチケットを選び、これらと同じレーンに置く（PM23 → PM22 → GA17 → GA15 → GA18 → PB51 → GA16。PW01 の設計）。

### コード

- `src/cache.rs:366` の `tool_identity_with_path` は、同梱の launcher でなく、呼び出すパスと実体のパスがどちらも native の実行ファイル（`is_native_binary_file`、`:148-168`）のツールについて、`<cache>/tools/t-<署名>.json` のメモを引く（`:376-432`）。署名は `tool_memo_signature`（`:233-255`）が作り、入力は `kind`・`cpu-native` と、呼び出すパスの `symlink_metadata` と実体の `metadata` の `hash_file_metadata`（`:197-231`。パス・`len`・`mtime`・Unix の `dev`・`ino`・`ctime`）だけである。
- メモに当たると、記録した `tool-path`・`tool-binary`・`tool-version-stdout`・`tool-version-stderr` を返し、ツールを起動しない（`:383-431`）。外れると `read_identity`（`:523-530`）が呼び出すパスで `--version` を実行し、実体のパスを `file_digest` で SHA-256 して、`RACY_NS` の外ならメモを書く（`:433-474`）。
- この識別は次のキーに入る。どれもメモの識別をそのまま使う。
  - ビルドの成果物: `build_key_chunks`（`:1108-1116`）と、解析の前に成果物を返す `input_build_key`（`:1827-1835`。`src/driver.rs:3617`）。
  - ランタイムのオブジェクト（`runtime/`）: `runtime_key`（`:613-640`。`src/driver.rs:5311-5330`・`:9101`）。
  - codegen unit のオブジェクトと `--lto thin` の bitcode（`units/`）: `unit_key_prefix`（`:649-679`。`src/driver/units.rs:469`）。
  - `test`・`bench` のランナー: `runner_build_key`（`:711-760`。`src/test_runner.rs:589`・`:1071`・`:1403`）。
  - `--lto thin` と `--emit bitcode` の target 属性のメモ（`ta-*.json`）: `memoized_target_attributes`（`:1666`）。
  - `-g` の macOS の `dsymutil`（`TSUZURI_DSYMUTIL`、`:1093`）も、下のとおり同じシムである。
  - `thinlto/` はリンカーに渡すだけで（macOS の ld は `-Wl,-cache_path_lto,<dir>`、`src/driver.rs:9009`）、この識別をキーに入れない（`thinlto_cache_dir_for`（`src/cache.rs:1579`）が分けるのは PGO のプロファイルだけ）。項目はリンカーの LTO が自分のキーで引く（そのキーの中身は確かめていない）。その入力の bitcode は `units/` から来る。
- `KEY_ENVIRONMENT`（`:28-50`）は `PATH`（`:34`）・`SDKROOT`（`:36`）・`DEVELOPER_DIR`（`:46`）を含み、ビルドの成果物・入力・ランタイム・unit・ランナーの 5 つのキーはこれを入れる（`:1053`・`:1788`・`:629`・`:668`・`:734`）。`ta-*.json` のキーは識別とフラグだけで（`:1675-1683`）、これを入れない。メモの署名にも入らない。`TOOLCHAINS` はキーにも署名にも入らない。ビルドサーバーは `TOOLCHAINS` を比べる変数に数え（`src/server.rs:368`、`is_relevant_variable` は `:380`）、値が違うクライアントを断るが、断られたクライアントがプロセス内で行うビルドは同じキーを使う。
- PB18 の前は `read_identity` が毎回 `--version` を実行していた。`--version` の最後の行 `InstalledDir:` は選ばれた developer dir を示すので、`xcode-select -s` で識別が変わっていた（Xcode 側の出力は確かめていない。この Mac では Xcode の使用許諾が未同意で実行できない）。

### この Mac の環境（読み取りだけで確かめた）

- macOS（Darwin 27.2.0）、Apple M1 Max（10 コア）。Xcode 27.2（27B52、使用許諾は未同意）と Command Line Tools 27.2.0 が入っている。`xcode-select -p` は `/Library/Developer/CommandLineTools`、`/var/db/xcode_select_link -> /Library/Developer/CommandLineTools`、`xcrun --find clang` は `/Library/Developer/CommandLineTools/usr/bin/clang`。
- `/usr/bin/clang` は 200,560 B の Mach-O universal の multicall のシムで、ハードリンクが 78 個ある（`/usr/bin/dsymutil`・`/usr/bin/ld` と同じ inode、mtime は 2026-11-06）。シンボリックリンクではないので、`real_path` も `/usr/bin/clang` である。実体の Clang は `/Library/Developer/CommandLineTools/usr/bin/clang`（124,520,368 B、mtime は 2026-10-20）と `/Applications/Xcode.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain/usr/bin/clang` で、この Mac では 2 つが同じ内容である（`cmp`）。そのため、ここでは切り替えても走るコンパイラの中身は変わらない。
- `man xcrun` のとおり、xcrun は `DEVELOPER_DIR`（なければ `xcode-select` の設定、つまり `/var/db/xcode_select_link`）で developer dir を、`TOOLCHAINS` で toolchain を選ぶ。どれもシムの stat を変えない。Command Line Tools や Xcode の更新が `/usr/bin` のシムを書き換えないこと（`/usr/bin` は読み取り専用のシステムボリュームにある）は、確かめていない。
- `TOOLCHAINS=does.not.exist /usr/bin/clang --version` は既定の Clang の版を出す（この Mac には `/Library/Developer/Toolchains` も `~/Library/Developer/Toolchains` もない）。toolchain を入れた環境で `TOOLCHAINS` が走る Clang を変えることは、確かめていない。

### 再現（2026-12-14、`target/release/tsuzuri`（`2026.12.14+stable.1`）、load average 17〜27 / 10 コア）

作業ディレクトリは任意の空のディレクトリ（例: `target/scratch/GA17/`。以下 `$S`）。メモの `tool_path`・`version_stdout`・`version_stderr` は UTF-8 の hex で書かれているので、`Buffer.from(<hex>, "hex").toString("utf8")`（Node）などで文字列に戻して読む。

1. メモの中身: `TSUZURI_CACHE_DIR=$S/cacheA tsuzuri build --no-server --backend llvm -O1 $S/proj/Main.tz -o $S/out-a1`（`examples/hello/Main.tz` の写し）の後の `$S/cacheA/tools/t-5385bff4….json` は次のとおり。`tool_binary` は `shasum -a 256 /usr/bin/clang` と一致し、シムの SHA-256 である。
   - `tool_path` = `/usr/bin/clang`
   - `tool_binary` = `ed6f5284033aa2aae6a58427c25ba3ab119947b40365627b24e5d51a4b70a1cd`
   - `version_stdout` = `Apple clang version 21.0.0 (clang-2100.4.1.1)\nTarget: arm64-apple-darwin27.2.0\nThread model: posix\nInstalledDir: /Library/Developer/CommandLineTools/usr/bin\n`

   同じ名前 `t-5385bff4….json` のメモは、この調査のどのキャッシュにも、既定のキャッシュ（`~/Library/Caches/tsuzuri/build-cache/tools/`、2026-12-13 21:57 に書かれたもの）にもある。名前はシムの stat だけで決まる。
2. `DEVELOPER_DIR` は走る Clang を変える: `DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer /usr/bin/clang --version` は Xcode の使用許諾の文を出して失敗し、同じ設定の `tsuzuri build` は `error[E2002]: 'clang' failed (exit status: 69)` になる。
3. 実体だけを差し替える模擬: `sudo` を使わずに xcrun に別の Clang を選ばせるため、Command Line Tools の形の developer dir を `$S/root/Library/Developer/CommandLineTools` に作った。`usr/bin/clang` は引数を `$S/fakeclang.log` に記録し、`--version` には `Fake clang version 99.0.0 (GA17 demo <v>)` を出し、それ以外は Command Line Tools の Clang を `exec` するスクリプトである。ほかに `usr/lib/libxcrun.dylib`（Command Line Tools のもの）・`usr/bin/xcrun`（`/usr/bin/xcrun`）・`SDKs` へのリンクを置いた。`DEVELOPER_DIR=<この dir> /usr/bin/clang --version` は偽の版を出す。`<v>` は `$S/fake-version` から読むので、`v1` を `v2` に書き換えると、シムにも `DEVELOPER_DIR` にも触れずに走る Clang の版だけが変わる。`xcode-select -s` や更新と同じく、メモの署名の入力もキーの環境変数も変わらない形である。

   | 手順（どれも `--no-server --backend llvm -O1`） | 偽の Clang の呼び出し | うち `--version` | 結果 |
   | --- | --- | --- | --- |
   | 1. 既定（Command Line Tools）でビルドしたキャッシュで、`DEVELOPER_DIR=<模擬の dir>` | 2（`-std=c11 -c …` と `-x ir …`） | 0 | メモに当たり、識別は `Apple clang version 21.0.0 …` のまま。`DEVELOPER_DIR` はキーに入るので `runtime/` は 2 件になる |
   | 2a. 新しいキャッシュ、`DEVELOPER_DIR=<模擬の dir>`、`v1` | 3 | 1 | メモは `Fake clang version 99.0.0 (GA17 demo v1)` |
   | 2b. `v2` に変え、同じソース | 0 | 0 | `v1` が作った成果物をそのまま返す |
   | 2c. `v2`、ソースを変える（`sum 100 0` → `sum 101 0`） | 1（`-x ir …` だけ） | 0 | メモは `v1` のまま。`runtime/` は 1 件のままで、`v1` が作ったランタイムのオブジェクトを使う |
   | 3. 対照: 新しいキャッシュ、`v2` | 3 | 1 | メモは `v2` |

   どの手順も終了コード 0 で、実行ファイルは `5050`（2c と 3 は `5151`）を出す。

   独立した再確認（2026-12-14 21:02、load average 16.8〜19.3）: 別の作業ディレクトリで、`--version` に `Review clang version 77.0.0 (<v>)` を出す同じ形の developer dir を作り直し、手順 1・2a〜2c・3 を再実行した。結果は上の表と同じだった。メモの名前は、既定の Clang、模擬の `v1`、模擬の `v2` のどれでも `t-5385bff43bdae027….json` だった。2c では偽の Clang の呼び出しが 1 回（`-x ir …`）、`--version` は 0 回で、メモは `v1` のまま、`runtime/` は 1 件のままだった。手順 1 では呼び出しが 2 回、`--version` は 0 回で、メモは 1 件、`runtime/` は 2 件だった。

### 人が行う再現（`sudo` が要る。この起票では実施していない）

1. 使用許諾に同意した Xcode と Command Line Tools を入れ、`xcode-select -p` が Command Line Tools を指す状態にする。2 つの Clang の版が違うと、下の 5 も確かめられる。
2. `export TSUZURI_CACHE_DIR=$(mktemp -d)` の後、`tsuzuri build --no-server --backend llvm -O1 Main.tz -o a` を実行する。
3. `sudo xcode-select -s /Applications/Xcode.app/Contents/Developer` を実行する。
4. `Main.tz` を変えて同じビルドをする。不具合があれば、`$TSUZURI_CACHE_DIR/tools/t-*.json` は増えず、その `version_stdout` は `InstalledDir: /Library/Developer/CommandLineTools/usr/bin` のままで、`$TSUZURI_CACHE_DIR/runtime/` の件数も変わらない。
5. Xcode の Clang が Command Line Tools の Clang より古い場合、2 の後、3 の前に、同じ `TSUZURI_CACHE_DIR` で `-O2 --lto thin` でもビルドしておき、3 の後にソースを変えて同じビルドをすると、`units/` の新しい bitcode を古い ld の LTO が読めずにリンクが失敗するか（確かめていない）。
6. `sudo xcode-select -s /Library/Developer/CommandLineTools` で戻す。

### 費用（2026-12-14、load average 19.7 / 10 コア。負荷で子プロセスの時間は膨らんでいる）

- メモが省く `/usr/bin/clang --version`: 44.4 ms/回（20 回の平均）。
- `xcrun --find clang`: 33.9 ms/回（20 回の平均）。ビルドごとに起動すると、メモが省いた費用とほぼ同じだけかかる。
- `readlink("/var/db/xcode_select_link")` と `stat` 2 回: 12.7 µs/回（perl で 100,000 回）。
- 実体の Clang（124 MB）の SHA-256: 前回の調査で 0.9〜1.2 秒（純 Rust の `cache::Sha256`。この起票では測り直していない。PB18 は Phase 2 の前の速さを約 200 MB/s と記録しており、その速さでも 0.6 秒になる）。

## 原因

- PB18 の署名は、「native の実行ファイルの振る舞いはそのファイルで決まる」ことを前提にしている。PB18 の D2 は、外部のファイルや環境変数で振る舞いが変わるラッパースクリプトをメモの対象から外したが（`src/cache.rs:145-147` の説明）、`is_native_binary_file` は先頭の magic だけを見るので、xcrun のシムは native の実行ファイルとして通る。シムは、環境変数（`DEVELOPER_DIR`・`TOOLCHAINS`・`SDKROOT`）、`/var/db/xcode_select_link`、選ばれた developer dir の中身で走るツールを決めるので、ラッパースクリプトと同じ扱いが要る。
- 実際に走るツールが置き換わっても古いメモを使うのは、PB18 の停止条件 S2 が防ぐはずの状態である。

## 直し方

1. macOS で、実体のパスが `/usr/bin` の直下のツール（Apple の xcrun のシムはここにある。tsuzuri が識別するツールのうち、この Mac の `/usr/bin` にあるのはシムの `clang` と `dsymutil` だけで、`wasm-ld`・`wasm-opt`・`llvm-link`・`llvm-bolt` はない）を、xcrun のシムとして扱う。そのツールのメモについて、次を足す（既定案。下の理由）。
   - 署名（`tool_memo_signature`）に、`/var/db/xcode_select_link` の `readlink` の結果（ないときは決まった印）と、`DEVELOPER_DIR`・`TOOLCHAINS`・`SDKROOT` の値（未設定と空を区別する）を入れる。`TOOLCHAINS` が設定されているときは、toolchain を置く `/Library/Developer/Toolchains` と `~/Library/Developer/Toolchains` の stat も入れる（toolchain を足すか除くと変わる）。
   - メモが外れたときだけ、同じ環境で `xcrun --find <ツール名>` を実行して、xcrun が走らせる実体のパスを得る。そのパスと、`hash_file_metadata` と同じ stat の署名（シンボリックリンクならリンクと先の両方）をメモに記録する。`xcrun --find` が失敗するか、実体が native の実行ファイルでなければ、メモを書かない（毎回 `--version` を実行する PB18 の前の扱い）。
   - メモに当たったときは、記録した実体のパスを `stat` し直して記録と比べ、違うかなければ外れとして扱う。
   - `racy` の判定（`:246-247`）に、実体のパスの新しさも入れる。
   - 識別のフィールド（`tool-path`・`tool-binary`・`tool-version-*`）は変えない。変わらない環境ではキャッシュキーも変わらず、メモの名前が変わる分だけ、更新後の最初のビルドがツールごとに 1 回 `--version` と `xcrun --find` を実行する。シムでないツールのメモの名前と中身は変えない。
   - 既定案の理由: ビルドごとの追加は `readlink` 1 回、環境変数の読み出し、`stat` 1〜3 回（上の計測で 10 µs 程度）で、子プロセスを起動しない。実体を xcrun 自身に探させるので、xcrun の探索の順序や `TOOLCHAINS` の別名の解決（toolchain の `Info.plist`）を作り直さずに済む。別案の「`<developer dir>/Toolchains/XcodeDefault.xctoolchain/usr/bin/<名前>` と `<developer dir>/usr/bin/<名前>` の stat を署名に入れる」は xcrun を起動しないが、`TOOLCHAINS` を扱えず、xcrun の探索の順序に頼る。ビルドごとに `xcrun --find` を実行する案は、毎回 34 ms ほどかかり、メモの効果を消す。
2. `TOOLCHAINS` をキャッシュキーに入れる。値が設定されて空でないときだけ入れる（既定案）。未設定のときに何も足さない形は、`TSUZURI_LINKER` の先例（`src/cache.rs:1060-1068`）と同じで、既存のキーを変えない。`KEY_ENVIRONMENT` に足すと、どの OS でもすべてのキャッシュが 1 回捨てられる。入れる場所は `KEY_ENVIRONMENT` を入れる 5 か所（`build_key_chunks` の `:1053`、`input_build_key` の `:1788`、`runtime_key` の `:629`、`unit_key_prefix` の `:668`、`runner_build_key` の `:734`）で、1 つの関数にまとめる。`src/server.rs` の `VARIABLES` はすでに `TOOLCHAINS` を含むので、変えない。
3. 単体テスト（`src/cache.rs` の `tests`）: 署名の関数は、環境変数と `readlink` の結果を引数で受け取る形にする（edition 2024 では `std::env::set_var` が `unsafe` で、workspace は `unsafe_code = "forbid"`）。シムについては、`DEVELOPER_DIR`・`TOOLCHAINS`・`SDKROOT`・リンクの先のどれを変えても署名が変わること、シムでないパスと macOS 以外では署名が変更前と同じであることを確かめる。`TOOLCHAINS` を設定したときだけ 5 つのキーが変わることも確かめる。
4. E2E（`tests/cache.mjs`、macOS だけ）: 上の再現の 3 と同じ形の developer dir を作り、`usr/bin/clang` には既存の PB18 の検査（`tests/cache.mjs:212-264`）と同じく C で作った native の偽の Clang を置く（`--version` を記録し、版の文字列をバイナリに埋め込む）。それ以外の呼び出しで `exec` する先は、テストのプロセスで模擬の `DEVELOPER_DIR` を付けずに `xcrun --find clang` を実行して得た実体の Clang にする（PB18 の検査の `realClang` は `which clang` で、この Mac では `/usr/bin/clang` のシムなので、模擬の `DEVELOPER_DIR` の下ではシムが偽の Clang をまた起動し、`exec` が終わらない）。`DEVELOPER_DIR` を固定して、(a) 2 回目のビルドで `--version` を起動しないこと、(b) 偽の Clang を別の版のバイナリに置き換える（inode が変わる）と次のビルドで `--version` を 1 回起動し、`runtime/` に新しい項目ができること、(c) 2 つの developer dir の間で `DEVELOPER_DIR` を切り替えると、それぞれのメモの `version_stdout` がそのとき走る偽の Clang の版になることを確かめる。`/usr/bin/clang` がシムでない環境と、xcrun がこの developer dir を受け付けない環境では、理由を出して飛ばす。
5. `docs/architecture/02-build-cache-and-platform.md:8` の `<cache>/tools/` の段落に、xcrun のシムの署名に入れるものと、当たったときの実体の再確認を書く。利用者向けの `docs/compiler/cli.md`（Tsuzuri-Reference）の「ツール版・関連環境変数」の記述は修正後に正しくなるので、変更は要らない見込みである（`xcode-select`・`TOOLCHAINS`・`DEVELOPER_DIR` は Tsuzuri-Reference の `docs/` に現れないことを確かめた）。

## 受け入れ条件

- [x] macOS で `/usr/bin/clang` を使うとき、`/var/db/xcode_select_link` の先、`DEVELOPER_DIR`、`TOOLCHAINS`、`SDKROOT` のどれかが変わると、メモの署名が変わる（単体テスト）。
- [x] xcrun が走らせる実体が置き換わると、次のビルドで `--version` を 1 回実行し、新しい識別でキーを作る。2 つの developer dir を `DEVELOPER_DIR` で切り替えると、それぞれのメモの `version_stdout` がそのとき走る Clang のものになる（macOS の手元の `node tests/cache.mjs target/debug/tsuzuri` の新しい E2E）。
- [x] 変わらない環境での 2 回目以降のビルドは、`clang --version` を起動しない（同じ E2E の呼び出しの記録）。macOS で `/usr/bin/clang` を使う環境（`TSUZURI_CLANG` を設定せず、`command -v clang` が `/usr/bin/clang`）での `examples/hello` の warm ビルドの `cache` 段の時間（`TSUZURI_TIME_PASSES=1` の報告の `cache`）が、変更前と比べて計測の揺れの範囲にあることを、手元の計測（release のバイナリ、中央値と負荷を記録。CI には閾値を置かない）で示す。
- [x] `TOOLCHAINS` を設定しないとき、すべてのキャッシュキーと、シムでないツールのメモの名前は変更前と同じである。設定すると build・input・runtime・unit・runner のキーが変わる（単体テスト。既存の `runtime_keys_follow_contents_flags_and_tool_identity`（`src/cache.rs:2951`）などは無修正で通る）。
- [x] `docs/architecture/02-build-cache-and-platform.md` が新しい署名と再確認を書いており、`node scripts/gen-docs.mjs --check` が通る（`docs/architecture.md` の再合成と `--check` は G70 に従い統合トレインブランチで実行）。

## 対象外

- 実体の Clang（124 MB）を SHA-256 して識別に入れること（1 回のメモの外れに 0.6〜1.2 秒かかる）。`--version` の文が同じまま実体だけが変わる更新は、PB18 の前と同じく、キーでは見分けない（メモの外れは stat で検知する）。
- SDK（`SDKROOT`・xcrun が選ぶ `MacOSX.sdk`）の中身が同じパスのまま更新される場合の検知。PB18 の前からキーに入っていない別の問題である。
- 同梱ツールチェーン（`tsuzuri-clang`、`bundle_identity`）と、Homebrew・LLVM の `clang` のメモ（実体を直に呼ぶので、今の stat の署名で更新を検知できる）。
- リンカーの LTO が自分のキーで引く `thinlto/` のキャッシュ。
- コンパイルやリンクで xcrun のシムを通らずに実体のツールを直に起動すること（別の提案）。この修正は `xcrun --find` の結果を識別の確かめに使うだけで、起動するパスは `/usr/bin/clang` のまま変えない。
- ccache のように、`PATH` の別のコンパイラを起動する native のディスパッチャーを `clang` として使う場合（Linux を含む）。同じ形の問題がありうるが、確かめていない。

## 落とし穴

- 再現の 3 の developer dir の作り方は、xcrun の文書にない検査に頼る。この Mac（Darwin 27.2）で 1 つずつ足して試すと、`usr/bin/xcrun` がないと `xcrun: error: invalid DEVELOPER_DIR path (…), missing xcrun at: …/usr/bin/xcrun`、それを足しても `usr/lib/libxcrun.dylib` がないと `xcode-select: error: malformed developer path`、両方あってもパスが `Library/Developer/CommandLineTools` で終わらないと `unable to find Xcode installation from active developer path` で失敗し、3 つがそろって初めて受け付けた。GitHub の macOS の runner では Xcode が選ばれていると見られるので（確かめていない）、`libxcrun.dylib` は `$(xcode-select -p)/usr/lib/libxcrun.dylib` から取る（この Mac の Xcode 27.2 にもある）。受け付けられなければ E2E を飛ばし、失敗にしない。
- 偽の Clang は、置き換えるたびに自分のファイルを変える（inode と `ctime` が変わる）native の実行ファイルにする。再現の 3 のように版を別のファイルから読むスクリプトは、stat のどの署名でも検知できない（PB18 の D2 と同じ理由。修正後も、xcrun の実体がスクリプトならメモを書かない）。
- 修正の前に切り替えを経験したキャッシュには、別の Clang が作った項目が古い識別のキーで残る。修正後に元の Clang へ戻すと、それに当たりうる。キーの空間を変える（`FORMAT`・`RUNTIME_FORMAT`・`UNIT_FORMAT` を上げる）とすべての利用者のキャッシュを捨てるので、既定案では上げず、PR の説明に「Xcode を切り替えたことがあれば `TSUZURI_CACHE_DIR` の下を一度消す」と書く。
- `xcrun --find` は、tsuzuri がツールを起動するときと同じ環境で実行する（`DEVELOPER_DIR`・`TOOLCHAINS`・`SDKROOT` を落とさない）。
- **`tests/cache.mjs` は CI では `windows.yml` の W6 だけで実行する**（`ci.yml` と `targets.yml` には無い。`grep -rn 'cache\.mjs' .github` で確かめた）。macOS だけの新しい E2E は CI では走らないので、Linux と macOS の CI は単体テストで覆い、E2E は macOS の手元で実行して PR に結果を書く。

## 決定事項（起票時、委任で決定。どれも既定案）

- **D1（`TOOLCHAINS` をキーに入れる条件）**: 設定されて空でないときだけ入れる（直し方 2 の既定案）。理由: 設定していない利用者のキーは変わらず、すべてのキャッシュを捨てずに済む。`TSUZURI_LINKER` の先例と同じ形である。
- **D2（キャッシュの形式の番号）**: `FORMAT`・`RUNTIME_FORMAT`・`UNIT_FORMAT` は上げない（落とし穴の既定案）。理由: 上げると、すべての利用者のキャッシュを捨てることになる。修正の前に Xcode を切り替えたことがある利用者には、キャッシュを一度消すよう、PR の説明とリリースノートで伝える。

## 実装と検証（2026-12-15）

- `src/cache.rs`:
  - macOS で実体パスが `/usr/bin` 直下のツールを xcrun シム（`is_xcrun_shim`）として判定し、`tool_memo_signature_with_xcrun` の署名へ `/var/db/xcode_select_link` の `readlink` 結果、`DEVELOPER_DIR`・`TOOLCHAINS`・`SDKROOT`（未設定と空を区別）、および `TOOLCHAINS` 設定時の `/Library/Developer/Toolchains`・`~/Library/Developer/Toolchains` の stat（と `racy` 判定）を追加した。非シムと macOS 以外では従来と同一の署名・メモ形式を維持。
  - `tool_identity_with_path` でシムのメモがミスしたときのみ `/usr/bin/xcrun --find <ツール名>` を実行し、実体がネイティブ実行ファイルかつ非 `racy` の場合に限り `xcrun_target_path`・`xcrun_target_sig`（`xcrun_target_signature`、シンボリックリンクはリンクと先の両方）を checksum 付きでメモへ記録し、ヒット時に実体パスを再 stat して一致を検証するようにした。
  - 5 つのキャッシュキー（`runtime_key`・`unit_key_prefix`・`runner_build_key`・`build_key_chunks`・`input_build_key`）の環境変数ハッシュを `hash_key_environment_with` へ統合し、`TOOLCHAINS` が設定されて空でないときだけハッシュに含めるようにした（D1、`src/server.rs` の動的 `var_os(` 検査件数も統合に合わせて更新）。
  - 単体テスト `xcrun_shim_memo_signature_tracks_selection_and_leaves_non_shims_unchanged` および `toolchains_env_changes_all_five_cache_keys_only_when_non_empty` を追加。
- `tests/cache.mjs`: macOS 専用の xcrun シム E2E 回帰テストを追加し、(a) 同一 `DEVELOPER_DIR` での 2 回目以降のビルドが `--version` を起動しないこと、(b) 実体バイナリ差し替え（inode 変更）で `--version` を 1 回再実行し `runtime/` に新規エントリが作成されること、(c) 2 つの `DEVELOPER_DIR` 切替でそれぞれのメモの `version_stdout` が一致することを検証。
- `docs/architecture/02-build-cache-and-platform.md`: `<cache>/tools/` メモ段落に xcrun シム署名・実体再確認・`TOOLCHAINS` キー反映を追記（`docs/architecture.md` の再合成は G70 に従い統合トレインブランチで実施）。
- 検証結果:
  - `cargo fmt --all -- --check`: 通過。
  - `cargo clippy --workspace --all-targets -- -D warnings`: 通過（警告 0）。
  - `cargo nextest run --locked --lib -E 'test(cache::tests) | test(server::tests::every_environment_variable)'`: 39 passed, 0 failed。
  - `cargo build --locked` & `node tests/cache.mjs target/debug/tsuzuri`: 通過（GA17 macOS xcrun シム E2E 実行・通過）。
  - `PATH="$HOME/.cargo/bin:$PATH" cargo check --all-targets --target x86_64-pc-windows-msvc`: 通過（警告 0）。
  - Release バイナリ warm ビルド `cache` 段計測（`examples/hello` `-O1`、`/usr/bin/clang`、`TSUZURI_CLANG` 未設定、9 標本交互実行、前後 `load averages: 62.33 165.65 230.51`）: before（PW00）中央値 `2.48 ms [2.07..4.13]` に対し after（GA17）中央値 `2.29 ms [2.12..190.25]`（計測の揺れの範囲内）。

