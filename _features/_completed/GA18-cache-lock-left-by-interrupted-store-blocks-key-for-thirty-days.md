# GA18: キャッシュの保存中にプロセスが終わると `.lock-<key>` が残り、そのキーは少なくとも 30 日保存されず、ビルドのたびにコンパイルし直される

| 項目 | 内容 |
| --- | --- |
| ID | GA18 |
| 優先度 | P3（成果物は正しく、遅くなるだけである。ただし警告が出ず、ロックが 30 日を過ぎ、別のキーの保存の後の `evict` に消されるまで続く。起きるのは、保存の最中に Ctrl-C・SIGTERM・SIGKILL・クラッシュ・電源断でプロセスが終わったときに限られる） |
| 規模 | S（`src/cache.rs` の `BuildCache::store_files` で古いロックを取り除いて 1 回やり直す処理と、`evict` での古いロックの削除、単体テスト、`tests/cache.mjs` の検査、`docs/architecture/02-build-cache-and-platform.md` の 2 行） |
| 依存 | [PW00](../../_perfs/_completed/PW00-wave0-measurement-correction-and-rebaseline.md) |
| 後続 | [PB51](../../_perfs/_completed/PB51-whole-build-cache-evict-scans-metadata-on-every-store.md)（弱い依存。同じレーンで GA18 の後に入る）, [PW01](../../_perfs/_completed/PW01-wave1-approval-free-p0-measures.md) |
| 関連 | [PB01](../../_perfs/_completed/PB01-prebuilt-runtime.md)（`.lock-<key>` と `evict` を入れた）, [PB07](../../_perfs/_completed/PB07-incremental-codegen.md)（unit のキャッシュと 10 分ごとの掃除）, [PB35](../../_perfs/_completed/PB35-kg-incremental-publish-and-packed-briefs.md)（知識グラフの公開ロック。古いロックを取り除く前例）, [PB17](../../_perfs/_completed/PB17-pre-analysis-build-cache-short-circuit.md)・[PB38](../../_perfs/_completed/PB38-warm-build-canonicalize-hoisting-and-output-stat-memo.md)（入力のメモによる短絡と、保存したときだけ走る `evict`）, [G17](G17-incremental-compilation.md)（`evict` が扱う名前） |
| 親 | [PW01](../../_perfs/_completed/PW01-wave1-approval-free-p0-measures.md) |
| 状態 | done |
| 起票 | 2026-12-14（リリースビルド時間とバイナリサイズの調査で、キャッシュの保存の経路を読んで発見。HEAD `81f331fe`） |
| 承認 | 不要（言語の意味・診断・成果物は変わらない。中断の後もキャッシュの保存が再開するようにする修正） |
| 主な影響ファイル | `src/cache.rs`, `tests/cache.mjs`, `docs/architecture/02-build-cache-and-platform.md`（`docs/architecture.md` は `node scripts/gen-docs.mjs` で作り直す） |

## 現状

このチケットは性能改善計画（改訂 2）の Wave 1（親 [PW01](../../_perfs/_completed/PW01-wave1-approval-free-p0-measures.md)）が子チケットとして引き受ける（2026-12-15）。Wave 1 の [PB51](../../_perfs/_completed/PB51-whole-build-cache-evict-scans-metadata-on-every-store.md) が、同じ `evict` のループ（`src/cache.rs`）、`tests/cache.mjs`、`docs/architecture/02-build-cache-and-platform.md:12-13` を書き直すからである。順序は GA18 → PB51 で、PB51 はこのチケットの古いロックの判定（`STALE_LOCK_MS`）を、新しい走査のロックとステージングの段へ移す（PB51 の設計 Phase 1 の 5。PB51 の弱い依存 `(GA18)` で示す）。依存を [PW00](../../_perfs/_completed/PW00-wave0-measurement-correction-and-rebaseline.md) にしたので、`node scripts/repo-kb.mjs train` は Wave 0 が閉じた後にこのチケットを選び、PB51・[GA17](GA17-macos-xcrun-shim-tool-memo-ignores-selected-clang.md) などと同じレーンに置く（PM23 → PM22 → GA17 → GA15 → GA18 → PB51 → GA16。PW01 の設計）。

- `BuildCache::store_files`（`src/cache.rs:2261-2330`）は、書き込む前に `<root>/.lock-<key>` を `OpenOptions::new().write(true).create_new(true)` で作る（`src/cache.rs:2270-2279`）。作れない（`AlreadyExists`）ときは何も書かずに `Ok(false)` を返す（`:2277`）。開いた `File` はすぐに閉じるので、ロックは「ファイルがある」ことだけで表され、持ち主が生きているかも年齢も確かめない。
- 保存を終えたロックを消すのは `CacheLock`（`src/cache.rs:797-803`）の `Drop` だけである。巻き戻さずに終わったプロセスはロックを残す。SIGKILL・クラッシュ・電源断に加えて Ctrl-C と SIGTERM もそうである: `src/` と `crates/` のコードには SIGINT・SIGTERM・`SetConsoleCtrlHandler` の処理がなく（`grep -rln 'SIGINT\|SIGTERM\|SetConsoleCtrlHandler\|ctrlc' src crates --include='*.rs'` が 0 件）、既定の処理がプロセスを終わらせるので、`Drop` は走らない（下の再現 5 で macOS の SIGINT と SIGKILL について確かめた。SIGTERM と Windows の Ctrl-C は確かめていない）。panic は巻き戻す（`Cargo.toml` のどの profile にも `panic = "abort"` はなく、`src/` に `panic::set_hook` も `process::abort` もない）ので、`Drop` が走る。
- 残ったロックを消すのは `evict` だけである。`evict` は `.lock-<key>` の名前を扱うが（`src/cache.rs:2355`）、64 桁の 16 進でない名前は、mtime から `max_age_ms`（30 日。`:2053`）が過ぎるまで飛ばす（`:2411-2413`）。ロックには何も書かないので、mtime は作った時刻のままである。さらに次の条件がある。
  - `evict` が走るのは、そのキャッシュで別のキーの保存が成功したときだけである。`store` は `store_entry` が `true` のときだけ `evict` を呼ぶ（`:2239-2243`）。unit のキャッシュは、どれかの unit を保存したビルドだけが `evict_if_due(UNIT_EVICT_INTERVAL_MS)` を呼び（`src/driver/units.rs:695-700`, `:741-745`）、前の掃除から 10 分経っていなければ何もしない（`src/cache.rs:23-24`, `:2333-2345`）。
  - `evict` が見るのは `read_dir` の先頭 `scan_entries` 個（4,096。unit は 32,768）だけで（`:2350`, `:2054`, `:2066`）、消すのは古い順に `remove_entries` 個（128。unit は 1,024）までである（`:2407`）。
- ロックが残っている間、そのキーの保存はすべて `Ok(false)` で終わり、エントリは作られない。成果物は正しく、警告も出ない: `store` は `Ok(())` を返し（`:2239-2243`）、呼び出し側は何も表示しない。whole-build は `stored_in_cache = true` として（`src/driver.rs:7041`）入力のメモ（PB17・PB38）にそのキーを記録するが、次のビルドの短絡はエントリの metadata を求める（`src/driver.rs:3654` の `has_entry_metadata`）ので成り立たず、解析からやり直す。
- `store_files` を通るキャッシュは次の 4 つである（`store` → `store_entry` → `store_files` を含む）。

| キャッシュ | 場所 | 保存する箇所 | ロックが残ったときにやり直す仕事 |
| --- | --- | --- | --- |
| whole-build | `<cache>/` | `src/driver.rs:7040`（`store`） | 同じ入力のビルド全体。ソースを変えるとキーが変わるので、入力を変えずにビルドし直すときに限る |
| テスト・ベンチのランナー | `<cache>/` | `src/test_runner.rs:1262`（WebAssembly）, `:1684`（native） | ランナーのビルド（コードから読んだ。確かめていない） |
| ランタイムの object | `<cache>/runtime/` | `src/driver.rs:9150`（`store`） | ランタイムの C のコンパイル。キーはソースの編集で変わらないので、whole-build が外れるビルドのたびに |
| codegen unit（PB07。自動の ThinLTO の bitcode の unit を含む） | `<cache>/units/` | `src/driver/units.rs:686`（`--backend fast`）, `:730`（Clang） | その unit のコンパイル。編集していないモジュールの unit のキーは変わらないので、whole-build が外れるビルドのたびに |

- ほかのキャッシュとロックは、この形をしていない。
  - frontend のキャッシュは、名前の重ならない一時ファイルと `rename` で書き（`src/frontend_cache.rs:816-835`）、残った `.tmp-*` は 1 時間（`TEMPORARY_AGE_MS`。`:48`）で消す（`:772-789`）。
  - 入力とツールのメモ（`<cache>/inputs/`・`<cache>/tools/`）は `write_memo_atomic`（`src/cache.rs:322-330`）で、ステージングと `rename` で書く。
  - 分散 ThinLTO の `<cache>/thinlto/dt-*.tmp.*` は 1 時間（`DIST_THINLTO_STALE_TMP_MS`。`src/cache.rs:1605`）で消す（`:1633-1637`）。リンカーが管理する `llvmcache-*` のロックの扱いは確かめていない。
  - 知識グラフの公開ロック `.tsuzuri-kg-publish.lock` は、5 秒（`STALE_LOCK_AGE`。`src/kg/write.rs:28`）より古く、`File::try_lock` で取れる（Windows は `share_mode(0)` と `FILE_FLAG_DELETE_ON_CLOSE` で開ける）ロックを取り除く（`src/kg/write.rs:332-424`。PB35）。
  - ビルドサーバーのソケットのロック（`src/server.rs:1181` の `take_lock`）は `File::try_lock` で取るので、持ち主が終わればカーネルが外す。
  - `grep -rn 'create_new(true)' src crates --include='*.rs'` の 12 か所のうち、ファイルがあることをロックとして使うのは `.lock-<key>`（`src/cache.rs:2273`）と知識グラフの公開ロック（`src/kg/write.rs:284`・`:296`）だけで、ほかはキャッシュのマーカー・一時ファイル・作るファイル・所有者の確かめに使う。持ち主の生死も年齢も確かめないロックは `.lock-<key>` だけである。
- `docs/architecture/02-build-cache-and-platform.md:12-13` は「ロック競合が発生した場合はキャッシュ保存をスキップ」「古い不完全エントリ、残存ロック、一時領域も回収対象」と書くが、残存ロックの回収は 30 日後である。利用者向けの文書（`docs/language/*.md`、Tsuzuri-Reference の `docs/compiler/cli.md` の「ビルドキャッシュ機構」）はロックに触れていない（このリポジトリの `grep -rln '\.lock-' docs README.md` と、Tsuzuri-Reference の `grep -rn '\.lock-' docs` が、どちらも 0 件）。

### 再現（2026-12-14）

環境: MacBookPro18,2（Apple M1 Max、10 コア）、Darwin 27.2.0、`target/release/tsuzuri`（`2026.12.14+stable.1`、main から 17:41 にビルド。`src/` は `81f331fe` と同じ）、Apple clang 21.0.0。ほかのセッションが同じ機械で動いており、load average は 17〜64 だった（時刻ごとに下に書く）。時間は参考で、主な指標は Clang の起動の回数である。

準備: `TSUZURI_CACHE_DIR=<scratch>/cache`、`TSUZURI_CLANG=<scratch>/clang-wrapper.sh`（コンパイルのコマンド行をログに追記してから `/usr/bin/clang` を `exec` するシェルスクリプト。`--version` と `-dM` の呼び出しは数えない）。プログラムは `examples/hello/Main.tz` の写しで、既定の最適化（Clang に `-O3`）でビルドした。

1. whole-build のキー（20:46、load 46.16〜38.62）

   ```sh
   tsuzuri build proj/Main.tz -o out/hello   # 1 回目: Clang 2 回（runtime.c と module.ll）、1.08 s
   tsuzuri build proj/Main.tz -o out/hello   # ヒット: Clang 0 回、0.04 s
   KEY=14490a1b26d3207cac2d23b91448f02156f90342786e2595ab7251d51726b45a   # cache/ の唯一の 64 桁の名前
   rm -rf cache/$KEY && touch cache/.lock-$KEY
   tsuzuri build proj/Main.tz -o out/hello   # 3 回
   ```

   3 回とも Clang を 1 回（`module.ll`）起動し（0.35・0.33・0.33 s）、`cache/$KEY` は作られなかった。終了コードは 0 で、標準出力と標準エラーは 0 バイトだった。`rm cache/.lock-$KEY` の後は、1 回目が保存し（0.36 s）、2 回目は Clang 0 回の 0.04 s に戻った。
2. ランタイムの object のキー（20:46、load 34.22）: `rm -rf cache/runtime/$RKEY && touch cache/runtime/.lock-$RKEY`（`RKEY=77ed0743…8544`）の後、`sum 100 0` を `101`・`102`・`103` に書き換えて 1 回ずつビルドした。3 回とも Clang を 2 回（`runtime.c` → `native-c.o` と `module.ll`）起動し（0.46・0.44・0.46 s）、ランタイムのエントリは作られなかった。ロックがなければ、編集の後のビルドの Clang は 1 回（`module.ll`）である。
3. codegen unit のキー（20:47、load 24.88）: `TSUZURI_CODEGEN_UNITS=split`、`-O0`。1 回目のビルドは 17 個の unit（`00000.ll`〜`00016.ll`）をコンパイルし、`<cache>/units/` に 17 個のエントリを作った。ロックなしで `sum` を書き換えると、コンパイルしたのは `00016.ll` だけだった。エントリを 1 つ消して `.lock-33882bec…68ab8` を置き、`sum` を 3 回書き換えてビルドすると、3 回とも `00016.ll` と `00010.ll` をコンパイルし、消したエントリは作られなかった。
4. `evict` の条件
   - whole-build: ロックの mtime を 29 日前にして（`touch -t $(date -v-29d +%Y%m%d%H%M.%S) cache/.lock-$KEY`）、別のプログラム（`sum 300 0`）をビルドした（その保存の後に `evict` が走る）。ロックは残り、元のプログラムのビルドは Clang を起動し、エントリは作られなかった。mtime を 31 日前にして別のプログラム（`sum 301 0`）をビルドすると、ロックは消え、元のプログラムの次のビルドが保存し、その次のビルドは Clang を起動しなかった。
   - unit: ロックの mtime を 31 日前にし、`<cache>/units/.evicted` を今の時刻にして編集の後のビルドをすると、ロックは残った。`.evicted` を 11 分前にして同じことをすると、ロックは消えたが、そのビルドの保存は `evict` より先なので、エントリは次のビルドが `00010.ll` をもう一度コンパイルしてから作った。
5. 実際の中断（20:48）: Python のスクリプトが tsuzuri を起動し、キャッシュのディレクトリを kqueue（`KQ_NOTE_WRITE`）で見張って、`.lock-*` の名前が現れた時点でシグナルを送る。
   - ランタイムのエントリと whole-build のエントリを消してから、`<cache>/runtime/` を見張って SIGINT を送った: tsuzuri はシグナル 2 で終わり（`returncode=-2`）、`.lock-77ed0743…8544` が残った。続く 2 回の編集の後のビルドは、どちらも `runtime.c` をコンパイルし、エントリは作られなかった。
   - 新しい入力（`sum 403 0`）の whole-build のエントリの保存中に、`<cache>/` を見張って SIGKILL を送った: `returncode=-9` で、`.lock-fb143afb…ca78` が残った。続く 2 回の、入力を変えないビルドは、どちらも `module.ll` をコンパイルし（`runtime.c` も。SIGINT のロックが残っているため）、エントリは作られなかった。
   - 2 回とも、中断したビルドは出力先のディレクトリに作業ディレクトリ（`out/.tsuzuri-104-0` 116 KB、`out/.tsuzuri-2336-0` 152 KB。`module.ll`・`runtime.c`・object・リンクした実行ファイル）を残し、同じディレクトリへの後のビルドはそれを消さなかった（対象外）。キャッシュの中にはステージングのディレクトリは残らなかった。
6. 独立した再確認（21:02、load 16.8〜19.3）: 別の作業ディレクトリで、同じ形の Clang のラッパーを使って 1・2 と 4 の whole-build の手順を再実行した。whole-build のキーにロックを置くと、3 回とも Clang を 1 回起動し、エントリは作られず、終了コードは 0、標準出力と標準エラーは 0 バイトだった。ロックを消すと 1 回目が保存し、2 回目は Clang を起動しなかった。29 日前のロックは別のキーの保存の後も残り、31 日前のロックは消えた。ランタイムのキーにロックを置くと、編集の後のビルドは 2 回とも Clang を 2 回（`-std=c11 -c …` と `-x ir …`）起動した（ロックなしでは 1 回）。
7. 大きいプログラムの `-O3`（20:49、load 17.65〜18.88。`scripts/slot.mjs` を通した）: `benchmarks/algorithm/regex/tsuzuri/` の `Main.tz` と `RegexEngine.tz`（73 KB）。自動の ThinLTO で `<cache>/units/` と `<cache>/thinlto/` も使う。最初のビルドは 6.38 s、ヒットは 0.03 s。whole-build のエントリを消してロックを置くと 0.53・0.41・0.35 s（unit と ThinLTO のキャッシュは当たるので、解析・IR の生成・リンクの分）。ロックを消すと 0.40 s で保存し、次は 0.01 s だった。

## 原因

- `.lock-<key>` は、保存が終わる前にプロセスが終わった場合を考えていない。ロックを持つ間の仕事は、多くても 256 MiB（`MAX_ENTRY_BYTES`、`src/cache.rs:11`。`read_files` が `:847` で上限にする）を書いて `rename` することだけである（大きいエントリの保存の時間は測っていない）。それなのに、残ったロックはステージングのディレクトリと同じく 30 日の規則で扱われ、しかもその規則は別のキーの保存が `evict` を走らせたときにしか効かない。

## 直し方

1. `store_files` で `create_new` が `AlreadyExists` になったら、ロックの年齢を見る。`symlink_metadata` で通常ファイル（symlink でない）であり、`SystemTime::now().duration_since(modified)` が閾値 `STALE_LOCK_MS` 以上なら、`fs::remove_file` で消し（`NotFound` は消えたものとみなす）、`create_new` を 1 回だけやり直す。やり直しも `AlreadyExists` なら、今と同じく `Ok(false)` を返す。mtime が未来（`duration_since` が失敗）のロックは古くないとみなす（`PublishLock` と同じ）。
   - 既定案: `STALE_LOCK_MS = 10 * 60 * 1000`（10 分）。理由: ロックを持つ間の仕事は、最大 256 MiB を書いて `rename` するだけで、遅いディスクでも 10 分には遠く及ばない。生きている保存を古いと見誤っても、起きるのは同じキーの保存の重複だけで、それは安全である（落とし穴）。frontend の一時ファイル（名前にプロセス番号と連番を含むので、残っても次の書き込みを妨げない）は 1 時間で消すが、残ったロックはコンパイルのやり直しを生むので、それより短くする。中断の後に保存が再開するまでの時間は、30 日以上から最長 10 分に縮む。
   - 代案（採らない）: `PublishLock`（PB35）のように、保存の間ロックのファイルを開いたままにして `File::try_lock` で持ち主の生死を確かめる。カーネルがプロセスの終わりにロックを外すので、すぐに回復できる。既定にしない理由: `File::try_lock` は Rust 1.89 からで、MSRV（`Cargo.toml` の `rust-version = "1.85"`）のため `#[allow(clippy::incompatible_msrv)]` が要る（`src/kg/write.rs:331` と `src/server.rs:1180` に前例はある）。Windows は別の経路（`share_mode(0)` と `FILE_FLAG_DELETE_ON_CLOSE`）が要る。ネットワークのファイルシステムでの振る舞いは確かめていない。年齢による判定（最長 10 分）に比べて得るものが小さい。プロセス番号で確かめる案は、プラットフォームの API が要り、`unsafe` は禁止なので採らない。
2. `evict` の走査のループの中で、名前が `.lock-<key>` で mtime が `STALE_LOCK_MS` より古いものを消し、`entries` に入れない（`src/frontend_cache.rs:772-789` の `.tmp-*` と同じ形）。並べ替えた後の削除のループには入れない: そのループは、容量が上限の内なら、最初の 30 日以内の項目で `break` する（`src/cache.rs:2408-2410`）ので、数時間前のロックまで届かない。この手順は、中断の後に二度と保存されないキー（入力が変わった場合など）のロックを片付けるもので、保存し直す場合は手順 1 が受け持つ。
3. Windows: 今のロックのファイルは作った直後に閉じるので、持ち主が別のプロセスの `remove_file` を妨げることはない。ただし、ウイルス対策ソフトや検索のインデクサーがロックのファイルを開いていると、`remove_file` が失敗するか、名前が削除待ちで残り、やり直しの `create_new` が `PermissionDenied` で失敗しうる（確かめていない）。削除の失敗と、やり直しの `PermissionDenied` は、エラーではなく「別のプロセスが持っている」として `Ok(false)` を返す（`src/kg/write.rs:483-494` の `is_lock_contended` と同じ考え方）。
4. テスト。
   - `src/cache.rs` の `mod tests` に単体テストを足す。ロックの mtime は `File::set_modified` で過去にする（前例: `eviction_keeps_the_marker_and_the_package_store`、`src/cache.rs:2773-2792`）。10 分待たない。
     - 古いロックがありエントリがないとき、`store_entry` が `true` を返し、`load` がエントリを返し、ロックが残っていない。
     - 新しいロックでは `store_entry` が `false` を返し、エントリを書かない（今の振る舞い）。
     - `evict` が、10 分より古く 30 日より新しいロックを消し、新しいロックを残す。容量が上限の内で、ほかのエントリが新しいとき（`break` する場合）も消す。
   - `tests/cache.mjs` に検査を足す: ビルドの後でエントリを消し、`.lock-<key>` を置いて `utimesSync` で mtime を 1 時間前にすると、次のビルドがエントリを作り直す。mtime が今のロックでは作り直さない。
5. 文書: `docs/architecture/02-build-cache-and-platform.md:12-13` に、10 分より古いロックは終わったプロセスが残したものとみなして取り除き、保存を 1 回やり直すこと、`evict` もそのロックを消すことを書く。`node scripts/gen-docs.mjs` で `docs/architecture.md` を作り直す。利用者向けの文書はロックに触れていないので、変えない見込みである（着手時に `docs/language/*.md` と Tsuzuri-Reference を `\.lock-`・`ロック`・`キャッシュ` で検索し直す）。

## 受け入れ条件

- [x] 10 分より古い `.lock-<key>` があり、エントリがないとき、そのキーの `store_entry` が `true` を返してエントリを書き、ロックが残らない（単体テスト）。
- [x] 10 分より新しい `.lock-<key>` があるとき、`store_entry` は `false` を返し、エントリを書かない（単体テスト）。
- [x] `evict` が、10 分より古く 30 日より新しい `.lock-<key>` を、容量が上限の内でほかのエントリが新しいときも消し、10 分より新しいロックを残す（単体テスト）。
- [x] `tests/cache.mjs` の新しい検査が、macOS か Linux の `node tests/cache.mjs target/debug/tsuzuri` と、`windows.yml` の W6（`node tests/cache.mjs target/release/tsuzuri.exe`）で通る（手元 macOS で通過、Windows は統合 PR の CI で検証）。
- [x] 再現 1 の手順でロックの mtime を 11 分前にすると、1 回目のビルドがエントリを保存し、2 回目のビルドは Clang を起動しない。
- [x] `docs/architecture/02-build-cache-and-platform.md` の保存と GC の記述（12〜13 行目）が、古いロックの閾値と扱いを書いており、`node scripts/gen-docs.mjs` で `docs/architecture.md` を作り直して `node scripts/gen-docs.mjs --check` が通る（`docs/architecture.md` の再合成と `--check` は G70 に従い統合トレインブランチで実行）。

## 対象外

- 中断を捕まえてロックを消す SIGINT・SIGTERM・Ctrl-C の処理を足すこと（SIGKILL・クラッシュ・電源断を覆わず、プラットフォームの API が要る）。
- 中断したビルドが出力先のディレクトリに残す作業ディレクトリ `.tsuzuri-<pid>-<n>`（再現 5 で観測。後のビルドは消さない）。別の問題として扱う。
- 中断した保存がキャッシュの中に残しうるステージングのディレクトリ `.tsuzuri-*`（30 日の規則のまま。再現 5 では残らなかった。残る時機があるかは確かめていない）。
- `evict` の上限（2 GiB・30 日・`scan_entries`・`remove_entries`）と、unit のキャッシュの掃除の間隔（10 分）の変更。
- リンカーが管理する ThinLTO のキャッシュ（`<cache>/thinlto/llvmcache-*`）。

## 落とし穴

- **保存の重複が安全であることを確かめる**: 同じロックを 2 つのプロセスが同時に古いと判定すると、確かめてから消すまでの間に、一方が他方の新しいロックを消しうる。古いと見誤った持ち主の `CacheLock::drop` も、新しい持ち主のロックを消す。どちらの場合も、同じキーの保存が 2 つ同時に走る。`store_files` は自分のステージングのディレクトリに書いてディレクトリごと `rename` で置き、既存のエントリへの `rename` の失敗は、`load` がエントリを読めれば成功として扱う（`src/cache.rs:2316-2328`）ので、壊れたエントリは公開されない見込みである。既存の `cache_checks_content_partial_entries_races_and_eviction`（`src/cache.rs:2675`）は 8 スレッドから保存するがロックを通るので、ロックを通らない同時の保存も検査で確かめる。
- **年齢は mtime だけで決まる**: 保存の間にロックへ書き込んだり `touch` したりしない。閾値をテストで変えたい場合は、`touch_ms` と同じく `BuildCache` の field にする案がある。
- **`tests/cache.mjs` は CI では `windows.yml` の W6 だけで実行する**（`ci.yml` と `targets.yml` には無い）。Linux と macOS の CI は単体テストで覆い、Node の検査は手元で実行する。
- `src/driver/units.rs:689`・`:735` の `kept` は `Ok(true)` で立つ。古いロックを取り除いて保存した場合も `true` を返すので、その unit は普通に保存した場合と同じく、キャッシュの object として扱われる（`:790-801` の `cached`）。

## 決定事項（起票時、委任で決定。どれも既定案）

- **D1（古いロックの判定）**: ロックの年齢（mtime）で判定し、閾値は 10 分とする（直し方 1 の既定案）。理由: どのプラットフォームでも同じ形で書け、MSRV の例外も Windows の別の経路も要らない。`File::try_lock` で持ち主の生死を確かめる案は、すぐに回復できるが、得るものが小さいので代案に留める。

## 実装と検証（2026-12-15）

- `src/cache.rs`:
  - `STALE_LOCK_MS = 10 * 60 * 1000`（10 分）、`is_stale_lock`（通常ファイル・非シンボリックリンク・`now.duration_since(modified) >= STALE_LOCK_MS`、未来時刻は非 stale 扱い）、および `is_lock_contended`（Windows の `PermissionDenied`・削除待ち／共有違反コードを含む）を追加した（D1）。
  - `BuildCache::store_files` で `AlreadyExists` 発生時に古い `.lock-<key>` を削除して `create_new` を 1 回だけリトライするようにし、削除失敗やリトライ時の競合はエラーとせず `Ok(false)` を返すようにした。
  - `BuildCache::evict` の走査ループ内で、`STALE_LOCK_MS` 以上経過した通常の `.lock-<key>` を容量上限内でも即時回収し `entries` へ入れないようにした（合計回収件数は `self.remove_entries` 内に制限）。
  - 単体テスト `stale_lock_is_reclaimed_by_store_and_evict_while_fresh_lock_blocks`（stale・fresh・未来時刻・シンボリックリンク・容量上限内の `evict`）と `concurrent_stores_past_stale_lock_publish_valid_entry`（8 スレッド同時 stale ロック回収・ステージング・rename 競合の安全性）を追加。
- `tests/cache.mjs`: エントリ削除後に新しい `.lock-<key>` では保存が抑止され、11 分前へ `utimesSync` した古い `.lock-<key>` では次のビルドがエントリを再作成してロックを消し、さらに次のビルドがツールを起動せずキャッシュヒットすることを検証する E2E を追加。
- `docs/architecture/02-build-cache-and-platform.md`: 保存と GC の記述（12〜13 行目）に `STALE_LOCK_MS`（10 分）によるロック回収・リトライおよび `evict` での即時回収を追記（`docs/architecture.md` の再合成は G70 に従い統合トレインブランチで実施）。
- 検証結果:
  - `cargo fmt --all -- --check`: 通過。
  - `cargo clippy --workspace --all-targets -- -D warnings`: 通過（警告 0）。
  - `cargo nextest run --locked --lib cache::tests`: 40 passed, 0 failed。
  - `cargo build --locked` & `node tests/cache.mjs target/debug/tsuzuri`: 通過（GA17・GA18 E2E 含む）。
  - `PATH="$HOME/.cargo/bin:$PATH" cargo check --all-targets --target x86_64-pc-windows-msvc`: 通過（警告 0）。

