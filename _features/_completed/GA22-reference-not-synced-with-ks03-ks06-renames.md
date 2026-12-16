# GA22: Tsuzuri-Reference が KS03〜KS06 の改名に追従しておらず、コード例 244 件が E1040 などで `tsuzuri check` に失敗し、本文にも改名前の名前が残る

| 項目 | 内容 |
| --- | --- |
| ID | GA22 |
| 分類 | 文書（Tsuzuri-Reference の同期漏れ） |
| 優先度 | P1（利用者が読む Reference が今はない名前を案内し、88 ページのコード例 244 件が HEAD のコンパイラの `tsuzuri check` に失敗する。Reference 自身の `check-cli-docs.mjs` も 219 件のずれで失敗するので、夜間の `reference.yml` はそこで止まる。この計画で Reference を直すほかのチケット（Wave 0 の GA21 の cli.md と GA23 の file.md、Wave 1 の PM23 の file.md と PB51 の cli.md、Wave 3 の PM26・PM27・PB48・PB50・PR52・PR53・PR54）の Reference の PR は、例が失敗しているページに触れるので、これを直すまで PR の検査に通らない） |
| 規模 | L（Tsuzuri-Reference の 148 ファイルのうち約 110 ファイル。コード例 243 件は `tsuzuri fix` で機械的に直り、修飾付きの旧名 1,316 か所の大半は改名表から作る置き換えで直る。修飾のない旧名 361 か所と固定の文（`E1040` の説明、既知の例外、`IO` の移行表、`String` の行の統合）、置き換えで変わる見出しのアンカーは手で直す。全ページの検査は 675 プロジェクトの `check` と 626 プロジェクトの `-O0`・`-O3` の実行。このリポジトリの変更は検査の表の 5 行とその単体テストだけ） |
| 依存 | [KS03](KS03-std-sys-and-char-simple-names.md), [KS04](KS04-std-core-text-and-bytes-simple-names.md), [KS05](KS05-std-collections-numeric-and-ffi-simple-names.md), [KS06](KS06-io-and-unqualified-builtins-simple-names.md) |
| 後続 | [PW00](../../_perfs/_completed/PW00-wave0-measurement-correction-and-rebaseline.md)。Reference の PR をこのチケットの Reference の PR の後に出すもの: [GA21](GA21-language-docs-call-lto-full-the-default-despite-auto-thinlto.md)（同じ Wave 0。Reference の options.md・cli.md）、[GA23](GA23-macos-file-io-over-int-max-fails-with-einval.md)（同じ Wave 0。file.md）、[PM23](../../_perfs/_completed/PM23-single-buffer-whole-file-read.md)（Wave 1。file.md）、[PB51](../../_perfs/_completed/PB51-whole-build-cache-evict-scans-metadata-on-every-store.md)（Wave 1。cli.md と、このリポジトリの `check-cli-docs.mjs --reference-dir`） |
| 関連 | [GA20](GA20-tensorio-docs-use-pre-ks05-open-mmap-names.md)（このリポジトリの文書に残る旧名。範囲を分けた）, [KS02](KS02-std-formatting-and-style-normalization.md)（Reference の同期は不要だった）, [E17](E17-io-function-names.md)（`IO` の以前の改名と io.md の移行表）, [E18](E18-removed-names-resolve-std-modules.md)（同じ名前のモジュールが見えるときの `E1002`。unions.md の例）, [PM26](../../_perfs/_completed/PM26-wasm-write-only-module-allocator-exports.md)・[PM27](../../_perfs/_completed/PM27-os-decode-ascii-buffer-adoption.md)・[PB48](../../_perfs/_completed/PB48-numeric-runtime-family-partition-for-embedded-builds.md)・[PB50](../../_perfs/_completed/PB50-finer-thinlto-partitions-for-edit-rebuilds.md)・[PR53](../../_perfs/_completed/PR53-closed-world-dyn-devirtualization.md)・[PR54](../../_perfs/_completed/PR54-map-set-single-level-chunk-lookup.md)（Wave 3。今は例が失敗する Reference のページを直す）, [PM15](../../_perfs/_completed/PM15-default-compact-strings-and-small-allocator-on-native-exe.md)（Reference の同期がもう 1 つ漏れている。「対象外」）, [GA25](GA25-parallel-top-level-value-crashes-with-sigbus-on-apple-clang.md)（introduction.md の block-8 の SIGBUS。Wave の外で、Wave 0 の前に単独の PR で直す。D6） |
| 親 | [PW00](../../_perfs/_completed/PW00-wave0-measurement-correction-and-rebaseline.md) |
| 状態 | done |
| 起票 | 2026-12-15（性能改善計画（改訂 2）の起票中の検証で見つけた既存の問題。HEAD `81f331fe`） |
| 承認 | 不要（文書の同期。関数・挙動は変えない。このリポジトリでは、Reference のページを指す検査の表に 5 行と、その単体テストに 1 行を足すだけ） |
| 影響 | コンパイラと std の動作は正しく、旧名は `E1040` と `tsuzuri fix` の確かな修正案で新名に直る。しかし、Reference のコード例を写した利用者は `E1040` で止まり、本文と関数表は今はない名前を案内する（修飾付きの旧名 1,316 か所、98 ファイル）。Reference の夜間の検証は 2026-12-13 から失敗している。後続のチケットの Reference の PR は、例が失敗するページに触れると PR の検査で止まる |
| 手本にする既存実装 | Reference の同期の PR `#44`（KS01）と `#47`（バッチトレイン 23）。改名表 `src/check.rs:5132-5144`（`renamed_io_function`）・`:5153-5159`（`renamed_builtin`）・`:5168-5455`（`renamed_std_function`）と、それが出す `tsuzuri fix` の確かな修正案。既知の例外の書き方は `docs/stability.md:101`、`E1040` の説明は `docs/language/07-diagnostics.md:92`。例の取り出し方は Reference の check-docs.mjs の 107〜125 行目 |
| 主な影響ファイル | `scripts/check-cli-docs.mjs`, `tests/check_cli_docs.mjs`（このリポジトリ）。Tsuzuri-Reference: docs 以下の約 110 ファイル（stdlib の 72 ページ（conventions.md を含む）、expressions の 10 ページ、types の 7 ページ、compiler の 7 ページ（diagnostics・stability・objective-c・cli・options・native-interop・macos-app-bundle）、ownership・syntax の各 4 ページ、concurrency の 3 ページ、modules の 2 ページ、overview の introduction） |
| 再現 | 「現状」の「再現」を参照 |

このチケットは Wave 0（親は [PW00](../../_perfs/_completed/PW00-wave0-measurement-correction-and-rebaseline.md)）の子チケットである。承認の要らない文書の同期で、この計画で Reference を直すほかのチケット（同じ Wave 0 の GA21・GA23、Wave 1 の PM23・PB51、Wave 3 の PM26・PM27・PB48・PB50・PR52・PR53・PR54）は、今は例が失敗するページに触れる。そのため、このチケットを Wave 0 に入れ、それらより先に Reference の PR をマージする。依存は完了済みの KS03〜KS06 だけなので、`node scripts/repo-kb.mjs train` の候補にすぐ入る（候補の順位は優先度、CI の範囲、規模の順に決まる。`scripts/repo-kb/train.mjs:363-367`）。

**範囲の分担（D1）**: GA22 は Tsuzuri-Reference のすべてのページを受け持つ。起票時に GA20 の範囲だった `docs/stdlib/encoding/tensor-io.md`・`tensor-codec.md` もこのチケットが受け持つ。GA20 はこのリポジトリの文書（`docs/language/` の章の原稿、std の doc コメント、`README.md`、`docs/architecture/` の章、`spec/rules/`、コードのコメント）だけを受け持つ。このリポジトリの `scripts/check-cli-docs.mjs` の `STD_PAGES` は Reference のページを指す表なので、このチケットが受け持つ。

## 現状

起票時の調査の条件: 2026-12-15、Tsuzuri の HEAD `81f331fe`、`target/release/tsuzuri`（`2026.12.14+stable.1`）、Tsuzuri-Reference の HEAD `a9928cc`（`#48`）。macOS arm64 の共有の機械で、ほかのセッションの作業と重なった高負荷（負荷平均 13〜46）で測った。時間はすべて参考値である。

### 同期の約束と実際

- KS03〜KS06 は、どれも手順 3 で Reference の同期を予定していた。
  - KS03:115 は「`Tsuzuri-Reference` の 6 ページ（`dir.md`, `file.md`, `path.md`, `env.md`, `time.md`, `char.md`）と `diagnostics.md` も同期する。」と書く。
  - KS06:126-128 は手順 3 の **変更** に「`Tsuzuri-Reference` 全該当ページ」を挙げる。KS04:107・:124（該当 11 モジュールページ）と KS05:106-108・:125 も同じ。
  - KS03:139 と KS04:131 は、受け入れ条件に印を付けたうえで、Reference の同期を「バッチトレイン Phase 2 統合で実施」とした。
- バッチトレインの PR は、同期を約束して先送りした。
  - `#302`（バッチトレイン 18、KS03 を含む。2026-12-12 15:14 UTC にマージ）の本文は「will be synchronized to companion `tatsuya-midorikawa/Tsuzuri-Reference`」と書く。
  - `#305`（バッチトレイン 20、KS04〜KS06。同日 23:12 UTC にマージ）の本文は「Companion `Tsuzuri-Reference` updates for `KS03`-`KS06` are tracked for companion repository sync.」と書く。
- Tsuzuri-Reference の KS の同期は `#44`（KS01、`df27e06`、2026-12-12 06:15 UTC）が最後である。その後の PR は `#45`・`#46`（NL01〜NL04）、`#47`（バッチトレイン 23）、`#48`（版の表記。`[skip ci]`）で、KS03〜KS06 の同期はない。開いている PR もない。KS02 は同期が要らない（KS02:122）。

### Reference 自身の検査

**`check-cli-docs.mjs`（4 つの検査）**: `std` だけが失敗する。

```text
ok cli: 98 flags, 27 commands, 19 variables
ok codes: 74 codes
ok version: tsuzuri 2026.12.14+stable.1 (9 mentions)
FAIL std: 1926 public functions in 74 modules (219 drift)
```

- 「74 modules」は検査した std のモジュールの数である。219 件は 28 モジュール・27 ページにある。
- ページごとの件数: fft 44、byte-writer 34、bytes 22、buf-io 15、priority-queue 14、char 12（`Char` 6・`Utf8Char` 6）、io 10、file 8、tensor-io 6、result 5、small-bytes 5、utf8string 4、tensor-codec 4、json 4、time・path・env・dir・tensor・matrix-view・bump-arena・small-vec 各 3、syncmap・arena・maybe 各 2、zutf8string・iter 各 1。
- この検査は、新名がモジュールのページに出ているかだけを見る（Reference の check-cli-docs.mjs の 197〜214 行目。`` `name` `` か `Module.name` があれば通る）。そのため、次のずれは 219 件に入らない。
  - `#48` で再生成した `complexity:*` の生成ブロックは新名を持つ。array・vec・map・set・hashmap・hashset・list・string の 8 ページは、本文と例が旧名でもこの検査に通る。たとえば vec.md は修飾付きの旧名を 47 か所（`Vec.*` が 43 か所）持つが、`Vec.each` は生成ブロックの中（vec.md:411-412）にしか出ない。
  - 新名が `tsuzuri doc std` に出ない改名 24 組（コンパイラの組み込み: `String.of_u16`・`to_u16`、`Utf8String.of_str`、`Bytes.find`・`find_from`・`rfind`・`find_sub`・`rfind_sub`、`Vec.len`・`cap`・`with_cap`、`Channel`・`ReceiveOnly`・`SendOnly` の `len`・`cap`、`ObjC` の 7 関数）。旧名は 22 ファイルに 163 か所ある。
  - 旧名が残っていることは、どの検査も見ない。

**`gen-docs.mjs --check`**: `gen-docs: 9 blocks checked, 0 stale`。`#48` で `complexity:*` を再生成したので通る。

**`check-docs.mjs`**: 最初の失敗で止まる（Reference の check-docs.mjs の 134〜174 行目。`Promise.all`）。file.md と dir.md を渡すと、次のどちらかで止まる。ワーカーが並列に動くので、どちらが先に出るかは実行ごとに変わる。

```text
Error: docs/stdlib/sys/dir.md (block-1): …/Main.tz:20:14: error[E1040]: 'File.remove' is now 'File.rm'
Error: docs/stdlib/sys/file.md (block-1): …/Main.tz:12:14: error[E1040]: 'File.remove' is now 'File.rm'
```

### すべてのコード例の検査（失敗しても続ける走査）

check-docs.mjs と同じ規則で ` ```tsuzuri ` のブロックをプロジェクトにまとめ、失敗しても続けて `tsuzuri check` した（「作業用のスクリプト」の `examples.mjs check`。49.8 秒、実測・高負荷下）。

- 148 ファイル、696 ブロック、675 プロジェクトのうち、88 ページの 244 プロジェクトが失敗する。
  - 243 件は `E1040` だけ（診断 715 個）。
  - 1 件は `E1002`（unions.md の block-7。`union 'Main.Maybe' has no case 'default_value'`）。`Maybe` がローカルの `union Maybe` に解決するので、改名の検査は働かず、ケースの探索の `E1002` になる（`E1040` は、書いたモジュールが std のモジュールに解決するときだけ出る。`docs/language/07-diagnostics.md:92`、E18）。`tsuzuri fix` は直さない。
  - tensor-io.md と tensor-codec.md を除くと、86 ページの 235 プロジェクト（`E1040` 672 個）。
- 失敗するページ（失敗 / プロジェクト数）:
  - compiler: cli 2/3、macos-app-bundle 1/1、objective-c 3/9
  - concurrency: select 2/5、tzroutine 1/3
  - expressions: active-patterns 2/5、bindings-and-values 2/15、computation-expressions 6/8、contracts-and-attributes 1/8、error-handling 3/4、functions 1/12、lambdas 2/11、loops 1/10、operators 3/14、resources-and-assertions 3/6
  - modules: namespaces-and-modules 2/5。overview: introduction 1/10。ownership: borrowing 1/12、drop 5/5
  - stdlib: conventions 1/3
  - stdlib/collections: array 1/16、hashmap 5/6、hashset 4/6、iter 5/5、priority-queue 5/5、set 2/4、small-bytes 5/5、small-vec 1/4、vec 6/9
  - stdlib/core: debug 2/2、domain 1/2、exception 2/3、maybe 7/10、result 5/8
  - stdlib/encoding: byte-writer 7/7、bytes 10/16、cbor 2/2、json 7/7、tensor-codec 7/8、tensor-io 2/2
  - stdlib/memory: anchor 2/3、arena 6/7、bump-arena 4/5、owned 2/4、rc 2/8
  - stdlib/numeric: fft 9/9、matrix 2/3、matrix-view 3/3、random-tensor 5/5、slice 1/2、tensor 2/8
  - stdlib/sync: channel 1/6、context 1/3、datachannel 1/3、job 2/3、mainthread 1/2、once 1/2、parallel 1/6、routine 2/4、rwmutex 1/2、syncmap 2/2、timer 2/3
  - stdlib/sys: buf-io 5/6、dir 1/1、env 2/2、file 5/5、io 5/5、net 10/10、os 1/1、path 1/1、process 1/1、random 8/8、time 2/2
  - stdlib/testing: alloc 1/2、bench 1/2、gen 1/3、test 1/3
  - stdlib/text: char 2/2、format 1/2、regex 3/6、text 1/3、unicode 1/5、zutf8string 2/2
  - types: casts 2/7、generics 1/7、tuples 1/6、type-classes 1/4、unions 2/9
- 失敗するプロジェクトのうち 8 件は `Main.tz` を持たないテストだけのプロジェクトで（iter.md の `iter_zero_alloc`、byte-writer.md の `byte_writer_zero_alloc`、bump-arena.md の `bump_arena_reuse`、buf-io.md の `bufio_zero_alloc`、alloc.md の `alloc_measure`、bench.md の `bench_demo`、gen.md の `prop_comb`、test.md の `trap_check`）、2 件は複数のファイルのプロジェクトである（computation-expressions.md の `CustomBag`、generics.md の `hkt-demo`）。

**`tsuzuri fix` で直した後**（起票時に Reference の写しで試した）:

- 失敗したプロジェクトだけ、ファイルごとに `tsuzuri fix` を実行して元のブロックに戻すと（`examples.mjs fix`。72.1 秒、実測・高負荷下）、88 ページの書き換えになり、243 件が `check` に通る。
- unions.md の block-7 は、最後の行を `left + std::Maybe.or 0 std_val` にすると通り、`-O0`・`-O3` で `42` を出す（`Maybe.or 0 std_val` でも通る。D4）。
- その後、675 プロジェクトがすべて `check` に通った。`run=` を持つ 626 プロジェクトは、`-O0` で 625 件が期待どおりの出力を出した（残る 1 件は unions.md で、手で直した後に `42`）。`-O3` では 626 件のうち 625 件が期待どおりで、残る 1 件は改名と関係のない introduction.md の block-8 だった（下の段落。192.5 秒、3 並列、実測・高負荷下）。`test "…"` を持つ 17 プロジェクトはすべて `tsuzuri test` に通った。
- 直した 10 ページ（file・dir・io・os・unions・cli・type-classes・set・tensor-io・tensor-codec）で公式の `check-docs.mjs` を走らせると、`Docs: 10 pages, 163 links, 42 checked examples, 80 native runs (O0/O3), 1 test projects, 1 generated blocks.` で通った（29.1 秒）。
- `tsuzuri fix` は、警告の確かな修正案も同時に適用する。失敗したプロジェクト（net.md の block-4）の net.md:126 で、使わない引数 `\client` を `\_client` に書き換えた（`W1001` の修正案）。すべてのプロジェクトに `fix` をかけると、通っている blas-lapack.md:59 の `problem` も `_problem` になる。どちらも改名ではない（D3）。
- `tsuzuri fix` はコードの名前だけを直す。mermaid の図（dir.md:76 の `Dir.list`）と文字列（alloc.md:56 のテスト名 `"Vec.with_capacity で…"`）の旧名は残る。
- 手順 3 の置き換え（`old-names.mjs --write`）は見出しも変える。起票時は compiler/objective-c.md:140 の見出し ``## Autorelease Pool（`ObjC.with_autorelease_pool`）`` だけが変わり、アンカーが `#autorelease-poolobjcwith_autorelease_pool` から `#autorelease-poolobjcpool` になる。元のアンカーを指す 4 つのリンク（stdlib/sync/routine.md:108、compiler/objective-c.md:308・:451・:494）が切れ、`check-docs.mjs` は `missing heading #autorelease-poolobjcwith_autorelease_pool` で止まる（起票後のレビューで見つけた）。4 つを直した写しでは、check-docs.mjs と同じ規則で調べた全ページのリンク 2,207 個がすべて通った。
- 手順 2・3 とこのアンカーの修正の後の写しで、Reference の `check-cli-docs.mjs` は `check-cli-docs: 4 checks, 0 failed`、`gen-docs.mjs --check` は `gen-docs: 9 blocks checked, 0 stale`、`examples.mjs check` は `0 projects failed check` を出した（31.7 秒、実測・高負荷下）。レビューでは、introduction.md を除く 147 ページで公式の `check-docs.mjs` が通った（`Docs: 147 pages, 2182 links, 665 checked examples, 1232 native runs (O0/O3), 17 test projects, 9 generated blocks.`。5 分 17 秒、`--jobs 3`、実測・高負荷下）。

**改名と関係のない失敗（このチケットの対象外）**: `-O3` の走査で、overview/introduction.md の block-8（136〜139 行目の `let totals = Parallel.init 3 (\index -> (index + 1) * 7)`、`run=42`）が `error[E2005]: program terminated with signal: 10 (SIGBUS); the stack was probably exhausted by deep recursion` で止まった。

- この例は改名と関係がなく、今の Reference でも同じく止まる。
- macOS arm64 の `target/release/tsuzuri` で、`Parallel.init n` が `n` ≤ 64 のとき `-O1`・`-O2`・`-O3` で毎回止まる（`n` = 256 以上と `-O0` は通る）。`Parallel.init` を `Array.init 3` に置き換えた形（プログラムのどこにも `Parallel.*` と spawn がない）は通る（ほかに `Parallel.*` か spawn を持つプログラムでは、`Array.init 3` の形も `-O1` で落ちる。GA25 の「範囲」の p1・p2）。
- Linux では確かめていない。2026-12-12 の夜間の検証（Linux、`#302` より前の main）はこの例を通した。
- [GA25](GA25-parallel-top-level-value-crashes-with-sigbus-on-apple-clang.md) で扱う（D6）。GA25 の調査では、落ちるのは macOS（Arm64）で既定の Apple clang 21 を使う構成で、同梱ツールチェーンと Homebrew の LLVM では落ちず、Linux でも落ちないと推定している。

### 文と表に残る旧名

- 改名表の 300 個の旧名（`IO` の 18 個と `renamed_std_function` の 282 個）を修飾付き（`File.remove`・`std::Maybe.default_value` など）で探すと（`old-names.mjs`）、98 ファイルに 1,316 か所ある。
  - そのうち 690 か所は ` ```tsuzuri ` のブロックの中で、`tsuzuri fix` が 688 か所を直す（残る 2 か所は alloc.md:56 のテスト名と unions.md:134）。ブロックの外の 626 か所は、文・表と mermaid の図（dir.md:76 の 1 か所）にある。
  - KS ごと: KS03 149 か所（15 ファイル）、KS04 475 か所（58 ファイル）、KS05 413 か所（37 ファイル）、KS06 279 か所（37 ファイル）。
  - tensor-io.md と tensor-codec.md の 2 ページには、修飾付きの旧名が 54 か所ある（tensor-io.md 25 か所・tensor-codec.md 29 か所。`IO.writeln`・`File.remove` などを含む）。TensorIO・TensorCodec 自身の旧名（`open_mmap_*`・`*_safetensors`。修飾のない名前とブロックの中を含む）がある行は、tensor-io.md の 16 行（10・13・60・64・71・81・101・114・128・143〜145・151・155〜157 行目）と、tensor-codec.md の 12 行（62・129・130・135・136・138・202・235〜238・266 行目）である。`with_mmap_npy` は改名していない。
  - 新名はほとんど出てこない（`IO.puts`・`File.reads`・`Fft.fwd`・`Vec.len` は 0 か所）。`IO.writeln` か `IO.write` を使うファイルは 36、`IO` の旧名を使うファイルは 37 ある。
- 例を直した後は 628 か所が残る。改名表から作った置き換え（`old-names.mjs --write`）で、文・表・mermaid の図の 603 か所が直り、次の 11 行（25 か所）が残る。
  - 書き直す行: diagnostics.md:160、io.md:146・:150-153。
  - 手で直す行: alloc.md:56（テスト名）、unions.md:134（`E1002` の例）。
  - 意図して残す行: conventions.md:8・:147、syntax/lexical-structure.md:104（「`ByteWriter.write_byte` ではなく `ByteWriter.u8`」という命名規約の否定例）。
- 修飾のない旧名（`` `fft` ``・`` `execute_into` ``・`` `to_string` `` など）は、ブロックの外に 48 ファイル・361 か所ある（`bare-names.mjs`）。機械的には直せない（「落とし穴」）。
  - 352 か所は、今の std のどのモジュールの関数名でもない旧名 234 個を、すべてのページで探したもの。多いのは fft.md 54、bytes.md 49、priority-queue.md 31、byte-writer.md 20、buf-io.md 18、array.md 14、vec.md 13。
  - 9 か所は、ほかのモジュールが今も使う旧名 11 個（`write`・`create`・`remove`・`write_bytes`・`write_text` など）を、改名したモジュールのページ（Reference の `STD_PAGES`）でだけ探したもの（io.md:11・:125、dir.md:86・:89・:92、file.md:9・:13（2 か所）・:53）。dir.md:86・:89・:92 と file.md:13 には、ほかの旧名がない。起票後のレビューで見つけ、`bare-names.mjs` に足した。
- 組み込みの旧名（`to_string`・`to_int`・`to_float`・`clone_string`）は、ブロックの中に 15 ファイル・27 か所（`tsuzuri fix` が直す）、文の中に 19 ファイル・36 か所ある（上の 352 か所に含む）。
- 修飾のない旧名は 8 つの見出しにもある（format.md:21 の `to_string`、bytes.md:213・:240、buf-io.md:126・:128、priority-queue.md:97、syncmap.md:32、types/casts.md:127 の `to_float`・`to_int`）。起票時、これらのアンカーを指すリンクはなかった。
- 旧名でできた総称（`` `write_*_ascii` ``・`` `rfind_*` ``・`` `slice_write_*` ``・`` `open_mmap_*` ``・`` `Utf8Char.is_ascii_*` `` など）は、どちらの探し方でも見つからない。起票時は 4 ファイル・14 行にある（bytes.md:9・:12・:17・:18・:23・:153-155・:335・:385、byte-writer.md:169、tensor-io.md:13・:151、expressions/bindings-and-values.md:322）。
- 今の名前の総称は直さない。tensor.md:13・:23・:320 の `*_in_place` は、今の `Tensor.add_in_place` など 10 関数を指す（KS05 が改名したのは `Tensor.map_in_place`・`map2_in_place` だけ。`src/check.rs:5436-5437`）。fft.md の `*_parallel`（新名も `fwd_parallel` など）、regex.md の `*_bytes`、net.md の `write_slice*`、json.md:198 の `write_*` も今の名前である。
- 修飾付きの旧名、失敗する例、修飾のない旧名のどれかを持つファイルは 109 ある。これに既知の例外の項目を足す compiler/stability.md を加えた約 110 ファイルが対象である。

### 名前の置き換えでは済まない文

- **compiler/diagnostics.md:160**（`E1040` の行）: 「旧 `IO.write_line` 等 8 関数 → `IO.writeln` 等」と書き、KS03〜KS06 の改名（`renamed_std_function`・`renamed_builtin`）と、`IO` の今の名前（`IO.puts` など）を書いていない。生成ブロックの kind の一覧（:247）は、もう `renamed_builtin`・`renamed_io_function`・`renamed_std_function` を持つ。
- **compiler/stability.md**: 「標準ライブラリ拡張に伴う既知の例外」（:48、項目は :52-57）に KS03〜KS06 の項目がない。このリポジトリの `docs/stability.md:101` にはある。Reference の前置き（:50）は「標準ライブラリは削除や破壊的変更を行いませんが、以下の拡張は…」と書くので、改名の項目を足すと前置きと食い違う（このリポジトリの `docs/stability.md:85` は「公開 API は削除しませんが、以下の変更は…」）。
- **stdlib/sys/io.md:144-153**（「旧関数名からの移行（`E1040`）」）: E17 以前の 8 個の名前から E17 の名前（`IO.readln`・`IO.writeln` など）への表で、その E17 の名前も今は旧名である。:146 の「`IO.write` と `IO.try_write` は変更ありません」は誤りになった（KS06 で `IO.print`・`IO.try_print`）。
- **stdlib/text/string.md:36-37**: `String.length` と `String.char_count` の 2 行がある。KS04 は両方を `String.len` に統合した（`src/check.rs` の改名表で、多対一の改名はこの組だけ）。置き換えだけでは同じ名前の行が 2 つになる。:41 の `char_count` の説明も同じ。
- **stdlib/text/text.md**: `Text` の型クラスのメソッドは改名していない（`std/Text.tt:21` の `length`、`:75` の `starts_with`、`:82` の `ends_with`、`:153` の `to_ascii_lower`、`:160` の `to_ascii_upper`）。表（:58・:65-66・:75-76）の `Text.*` の列はそのままで、`String.*`・`Utf8String.*` の列だけが旧名である。:108 は `String.char_count` と `Utf8String.char_count` の違いを説明しており、`String.len` と `Utf8String.count_chars` に合わせて書き直す。
- **stdlib/conventions.md**: :23 の `Result.map_error`、:26 の `Fft.fft_axis` と修飾のない `execute_into`、:111 の `Bytes.find_slice`・`Bytes.rfind_slice`、:138 の `ObjC.load_weak`・`ObjC.copy_weak` が旧名である。:8 と :147 は意図した否定例である。
- **`.length`**: 配列・リスト・文字列のメンバーの `.length` は今も有効である（`s.len` は `E1007`）。string.md:36 の「`.length` と等価」などは変えない。

### Reference の CI

- `reference.yml` は、PR と push では変えたページだけを `check-docs.mjs` に渡し（Reference の reference.yml の 42〜58 行目）、`gen-docs.mjs --check` と `check-cli-docs.mjs` は全ページの実行（schedule・`workflow_dispatch`、または `scripts/` を変えた PR）でだけ走らせる（同 93〜97 行目）。そのため `#45`〜`#47` は通った。
- 夜間の実行（`cron: "17 18 * * *"`）は、2026-12-13（run `49082619003`）と 2026-12-14（run `49239937214`）に `gen-docs.mjs --check` の古い `complexity:*` で失敗し、`check-docs.mjs` は飛ばされた。最後に通った夜間の実行は 2026-12-12 09:41 UTC（run `48959029789`、`#302` のマージより前）である。そのときの所要時間は、コンパイラのビルドが 3 分 20 秒、例の検査が 4 分 0 秒だった。
- `#48` で `complexity:*` を再生成したので、次の夜間の実行は `check-cli-docs.mjs`（219 件）で止まり、例の検査はまた飛ばされる。

### ほかのチケットの Reference の編集

| チケット（その記述の節） | Wave | 直す Reference のページ | そのページの失敗する例（起票時） |
| --- | --- | --- | --- |
| [GA21](GA21-language-docs-call-lto-full-the-default-despite-auto-thinlto.md)（「進め方」の 5・「落とし穴」） | 0 | compiler/options.md、compiler/cli.md | cli.md 2/3 |
| [GA23](GA23-macos-file-io-over-int-max-fails-with-einval.md)（「進め方」の 5・D5・「落とし穴」） | 0 | stdlib/sys/file.md | 5/5 |
| [PM23](../../_perfs/_completed/PM23-single-buffer-whole-file-read.md)（「ドキュメント」・D6） | 1 | stdlib/sys/file.md | 5/5 |
| [PB51](../../_perfs/_completed/PB51-whole-build-cache-evict-scans-metadata-on-every-store.md)（「実装手順」の 6） | 1 | compiler/cli.md | 2/3 |
| [PM26](../../_perfs/_completed/PM26-wasm-write-only-module-allocator-exports.md)（「ドキュメント」） | 3 | stdlib/sys/io.md、compiler/webassembly.md、compiler/stability.md | io.md 5/5 |
| [PM27](../../_perfs/_completed/PM27-os-decode-ascii-buffer-adoption.md)（「ドキュメント」） | 3 | stdlib/sys/file.md | 5/5 |
| [PB50](../../_perfs/_completed/PB50-finer-thinlto-partitions-for-edit-rebuilds.md)（「ドキュメント」） | 3 | compiler/options.md、compiler/cli.md | cli.md 2/3 |
| [PB48](../../_perfs/_completed/PB48-numeric-runtime-family-partition-for-embedded-builds.md)（「ドキュメント」、条件付き） | 3 | compiler/cli.md | 2/3 |
| [PR53](../../_perfs/_completed/PR53-closed-world-dyn-devirtualization.md)（「ドキュメント」） | 3 | types/type-classes.md | 1/4 |
| [PR54](../../_perfs/_completed/PR54-map-set-single-level-chunk-lookup.md)（「ドキュメント」） | 3 | stdlib/collections/map.md、set.md | set.md 2/4 |
| [PR52](../../_perfs/_completed/PR52-three-stage-array-pipeline-fusion.md)（「ドキュメント」。項目 A） | 3 | stdlib/collections/array.md、list.md、expressions/contracts-and-attributes.md | array.md 1/16、contracts-and-attributes.md 1/8（2026-12-15 に同じ条件で追加） |

- このほかに Reference を直すチケットのページには、失敗する例がない（2026-12-15 に「起票時の調査の条件」と同じコンパイラと Reference で確かめた）: [PR51](../../_perfs/_completed/PR51-gpu-matmul-register-blocked-tiles.md)（Wave 3。stdlib/numeric/gpu.md 0/3）、[PB49](../../_perfs/_completed/PB49-dominant-codegen-unit-deterministic-split.md)（Wave 3。compiler/options.md 0/1）、[GA15](GA15-macos-bundled-zig-link-leaves-relocated-constants-writable.md)（Wave 1。compiler/platforms.md、例なし）、[GA16](GA16-macos-bundled-toolchain-executables-keep-extra-data-page.md)（Wave 1。変える場合だけ compiler/options.md 0/1）。どれも Wave の順でこのチケットの後に入る。
- Reference の PR の検査は変えたページの例をすべて検査するので、これらの PR はこのチケットの Reference の PR より後に出す。
- PB51 の「実装手順」の 6 は、このリポジトリで `node scripts/check-cli-docs.mjs --reference-dir ../Tsuzuri-Reference` を走らせる。その `std` の検査は、このチケットの `STD_PAGES` の 5 行と Reference の同期の後でなければ通らない。
- PM26 は、このチケットが項目を足す compiler/stability.md の「既知の例外」の節に、別の告知を足す。

### このリポジトリの検査の表

- `scripts/check-cli-docs.mjs:94` の `STD_PAGES` は、`BufIo`・`BumpArena`・`PriorityQueue`・`SmallBytes`・`SmallVec` を持たない。Reference の同じ表（Reference の check-cli-docs.mjs の 105・106・156・173・174 行目）は持つ。
- `node scripts/check-cli-docs.mjs --only std --bin $B --reference-dir ../Tsuzuri-Reference` は、`FAIL` の行を 184 行、標準エラーに出す（「has N public functions but no page in STD_PAGES」5 行と、「is not mentioned」179 行）。5 つのモジュールは、`stdPage`（`:191`）が `stdlib/bufio.md` のような存在しないページを返すので、判定できない。
- 起票後に、`STD_PAGES` に Reference と同じ 5 行を足して `checkStd` を呼ぶと、今の Reference では Reference 自身の検査と同じ 219 件を報告し、手順 2・3 の後の写しでは 0 件だった。
- `docs.yml` の Drift checks（`.github/workflows/docs.yml:78-82`）は `--reference-dir` なしで走るので、CI はこの検査をしない。

### 再現

```sh
R=/path/to/Tsuzuri; REF=/path/to/Tsuzuri-Reference; B=$R/target/release/tsuzuri   # 2026.12.14+stable.1
S=$R/target/scratch/GA22   # 「作業用のスクリプト」の 3 つを置く
git -C $REF log --oneline | grep -E 'KS0[1-6]'                  # df27e06 (#44, KS01) だけ
gh pr list -R tatsuya-midorikawa/Tsuzuri-Reference --state open  # なし
cd $REF
TSUZURI_BIN=$B TSUZURI_REPO=$R node scripts/check-cli-docs.mjs  # FAIL std: 1926 public functions in 74 modules (219 drift)
TSUZURI_BIN=$B TSUZURI_REPO=$R node scripts/gen-docs.mjs --check  # gen-docs: 9 blocks checked, 0 stale
TSUZURI_BIN=$B TSUZURI_REPO=$R node scripts/check-docs.mjs docs/stdlib/sys/file.md docs/stdlib/sys/dir.md
#   dir.md か file.md の block-1 で止まる（例: Error: docs/stdlib/sys/dir.md (block-1): …/Main.tz:20:14: error[E1040]: 'File.remove' is now 'File.rm'）
node $S/examples.mjs check $REF $B $S/work         # 244 projects failed check（unions.md (block-7) だけ E1002）
node $S/old-names.mjs $R $REF > /dev/null          # 300 old names, 1316 occurrences
node $S/bare-names.mjs $R $REF $B > /dev/null      # 234 old names that no std module uses now, 11 more on their own module pages, 361 occurrences …
gh run list -R tatsuya-midorikawa/Tsuzuri-Reference --workflow reference.yml --event schedule --limit 3
#   2026-12-14 と 2026-12-13 は failure（gen-docs --check）、2026-12-12 は success
cd $R && node scripts/check-cli-docs.mjs --only std --bin $B --reference-dir $REF 2>&1 | grep -c 'no page in STD_PAGES'   # 5（FAIL の行は標準エラーに出る）
```

## 原因

1. **計画した同期が先送りされ、そのまま落ちた。** KS03〜KS06 は手順 3 で Reference の同期を予定し、KS03・KS04 は「バッチトレイン Phase 2 統合で実施」として受け入れ条件に印を付けた。バッチトレインの PR（`#302`・`#305`）は同期を約束しただけで、Reference の PR は出なかった。
2. **Reference の CI がずれを示さなかった。** PR と push の検査は変えたページだけを見る。全ページの検査は夜間だけで、2026-12-13 と 12-14 の夜間は、先に `gen-docs.mjs --check`（古い `complexity:*`）で失敗した。`check-docs.mjs` は最初の失敗で止まるので、全ページを検査しても失敗の総数は分からない。
3. **`check-cli-docs.mjs` の `std` の検査は旧名を見ない。** 新名がページに出ているかだけを見るので、生成ブロックに新名があるページ（array・vec など 8 ページ）と、新名が組み込みのページ（vec・channel・objective-c・bytes など）のずれを見逃す。
4. **このリポジトリの検査も Reference を見ていない。** `docs.yml` は `--reference-dir` なしで `check-cli-docs.mjs` を走らせ、`STD_PAGES` は 5 つのモジュールを持たない。
5. 名前の正は `src/check.rs` の改名表である（`renamed_io_function` `:5132-5144` の 18 個、`renamed_builtin` `:5153-5159` の 4 個、`renamed_std_function` `:5168-5455` の 282 個）。

## 進め方

この手順は起票時に Reference の写しで試し、手順 2〜3 の結果は「現状」の数のとおりになった。Reference の作業は 1 つの Reference の PR にまとめ、手順ごとにコミットを分ける（D2）。

1. **準備する。**
   - Tsuzuri を最新の `main` にし、dev のコンパイラを作る（Reference の CI は Tsuzuri の `main` を dev でビルドして使う）: `node scripts/slot.mjs -- cargo build --locked`。以下 `B=$R/target/debug/tsuzuri`。
   - Reference の作業ブランチを作る: `git -C $REF fetch && git -C $REF checkout -B docs/ga22-ks-renames origin/main`。
   - 「作業用のスクリプト」の 3 つを `target/scratch/GA22/`（以下 `$S`）に置く。
   - **確認**: 「再現」のコマンドで、基準の数（219 件、244 プロジェクト、1,316 か所、361 か所）を記録する。数が違えば、Reference か Tsuzuri の `main` が変わっているので、その差を PR の本文に書く。
2. **コード例を `tsuzuri fix` で直す。**
   - `node $S/examples.mjs fix $REF $B $S/work` を実行する。失敗したプロジェクトだけ、ファイルごとに `tsuzuri fix` をかけて元のブロックに戻す（`tsuzuri fix <ディレクトリ>` は `Main.tz` を要るので使わない）。
   - `git -C $REF diff --word-diff=plain` で、改名表にない書き換えを探して元に戻す。起票時は net.md:126 の `\client` → `\_client` があった（D3）。
   - unions.md:134 を `left + std::Maybe.or 0 std_val` にする（D4）。
   - alloc.md:56 のテスト名の `Vec.with_capacity` を `Vec.with_cap` にする。
   - **確認**: `node $S/examples.mjs check $REF $B $S/work` が `0 projects failed check` を出す。変えたページの `run=` の例を、ディレクトリごとに公式の検査で `-O0`・`-O3` の両方で確かめる（例: `TSUZURI_BIN=$B TSUZURI_REPO=$R node $R/scripts/slot.mjs -- node scripts/check-docs.mjs --jobs 3 docs/stdlib/sys/*.md`）。最初の失敗で止まるので、ディレクトリに分けると次へ進める。
3. **文と表の修飾付きの旧名を置き換える。**
   - `node $S/old-names.mjs $R $REF --write` を実行する。` ```tsuzuri ` の外（文・表・mermaid の図）の旧名を新名にし、意図して旧名を持つ行（`KEEP`）は変えずに一覧に出す。`--write` は手順 5 の前に 1 回だけ走らせる（「落とし穴」）。
   - 見出しの旧名を置き換えると、アンカーが変わる（アンカーは見出しを小文字にし、文字・数字・空白・`_`・`-` 以外を除き、空白を `-` にしたもの。Reference の check-docs.mjs の 32〜44 行目）。変わった見出しを `git -C $REF diff -U0 | grep -E '^[-+]#{1,6} '` で一覧にし、元のアンカーを指すリンクを同じコミットで直す。起票時は objective-c.md:140 の見出しだけが変わるので、`#autorelease-poolobjcwith_autorelease_pool` を指す 4 つのリンク（stdlib/sync/routine.md:108、compiler/objective-c.md:308・:451・:494）を `#autorelease-poolobjcpool` にする。
   - 差分（`git -C $REF diff --word-diff=plain`）を全部読み、次を手で直す。
     - string.md:36-37 の 2 行を `String.len` の 1 行にまとめ、:41 の `char_count` を直す（D7）。
     - text.md は `Text.*` の列を変えず、:108 を `String.len`・`Utf8String.count_chars` に合わせて書き直す。
     - 置き換えで同じ名前が並んだ所（`String.length`・`String.char_count` が `String.len`・`String.len` になった列挙など）を 1 つにする。
   - **確認**: `node $S/old-names.mjs $R $REF` が、diagnostics.md:160、io.md:146・:150-153、conventions.md:8・:147、lexical-structure.md:104 だけを出す（手順 5 の前）。`grep -rn 'autorelease-poolobjcwith_autorelease_pool' README.md docs` が何も出さない。起票時の写しでは、この時点で `TSUZURI_BIN=$B TSUZURI_REPO=$R node scripts/check-cli-docs.mjs` が `check-cli-docs: 4 checks, 0 failed` を出した。
4. **修飾のない旧名を手で直す。**
   - `node $S/bare-names.mjs $R $REF $B` の 361 か所を、ページの文脈で 1 つずつ直す。モジュールのページの関数名（fft.md の `` `rfft` `` など）は、そのモジュールの新名にする。ほかのモジュールが今も使う旧名（`write`・`create`・`remove`・`write_bytes`・`write_text` など）は、改名したモジュールのページでだけ出る（io.md の `write`、dir.md の `create`・`remove`、file.md の `write_bytes`・`write_text`）。起票時、ほかのページにあるそれらの名前は、どれもほかのモジュールの今の名前（`HashMap.remove`・`Timer.create`・`Net.write`・`BufIo.read_line` など）だった。
   - 見出しの旧名（「現状」の 8 つ）を直すときも、先に元のアンカーを指すリンクを `grep -rn '#<元のアンカー>' README.md docs` で探して、同じコミットで直す（起票時はリンクなし）。
   - 同じ旧名でも、モジュールで新名が違うことがある。`char_count` は `String` では `len`、`Utf8String` では `count_chars`。`to_utf8string` は `ZUtf8String` では `utf8`、`Json` では `to_utf8`。`list`・`create` は `Dir` だけ、`remove` は `Dir`・`File` だけの改名である（`List` モジュール、`Map.remove`、ほかのモジュールの `create` は今の名前）。
   - 次は直さない: `Text` の型クラスのメソッド（`length` など。「現状」）、`.length` のメンバー、ほかの言語の名前（Rust の `to_string()` など）。
   - conventions.md:26 の `execute_into` を `exec_into` にする。
   - 旧名でできた総称は、``grep -rnoE '`[A-Za-z0-9_.]*\*[A-Za-z0-9_.*]*`' README.md docs`` の結果から探して直す（起票時の 14 行は「現状」）。たとえば bytes.md の `write_*_ascii` は `put_*` にし、`rfind_*` は `rfind`・`rfind_sub` を並べる。新しい名前の総称が別の関数も含む場合は、関数を並べて書く。たとえば byte-writer.md:169 の `slice_write_*` を `buf_*` にすると、`Result` を返さない `buf`・`buf_len`・`buf_rem`・`buf_bytes` も含む。bytes.md:153 の `*_i64_ascii` を `*_i64` にすると `digits_i64` も含む。`Utf8Char.is_ascii_*` のように新名に共通の形がないものも、関数を並べて書く。tensor.md の `*_in_place` は今の名前なので変えない。
   - **確認**: もう一度 `bare-names.mjs` と上の `grep` を走らせ、残った行ごとに残す理由を Reference の PR の本文に書く。
5. **固定の文を書き直す。**
   - compiler/diagnostics.md:160 の `E1040` の行を、`docs/language/07-diagnostics.md:92` に合わせて書き直す。次の 5 つを書く。
     - `renamed_to_data_channel`（旧 `Channel.bounded` など → `DataChannel`）。
     - `renamed_io_function`（以前の 18 個 → `IO.gets`・`IO.print`・`IO.puts`・`IO.eprint`・`IO.eputs` と `try_` 版）。
     - `renamed_std_function`（KS03〜KS05 の簡潔な名前）。
     - `renamed_builtin`（`clone_string`・`to_string`・`to_int`・`to_float` → `strdup`・`str`・`int`・`flt`）。
     - 廃止した `Task`・`Async`・`Net.*_async`。
   - :247 の生成ブロックは手で変えない。
   - compiler/stability.md の「既知の例外」（:52-57）に、`docs/stability.md:101` に合わせた KS03〜KS06 の項目を足す。前置き（:50）を、拡張だけでなく改名も告知する書き方にする（`docs/stability.md:85` に合わせる）。
   - stdlib/sys/io.md:144-153 の移行の節を、以前の 18 個の名前（E17 の名前と E17 より前の名前）から今の名前への表にする。:146 の「`IO.write` と `IO.try_write` は変更ありません」を消す（D5）。
   - conventions.md:8・:147 と lexical-structure.md:104 の否定例は残す（D5）。
   - **確認**: `node $S/old-names.mjs $R $REF` が、D5 の行（diagnostics.md の `E1040` の行、io.md の移行の表、conventions.md:8・:147、lexical-structure.md:104）だけを出す。
6. **関数表のずれをなくす。**
   - 起票時の写しでは、手順 2・3 の後に `check-cli-docs.mjs` のずれは 0 件になった（手順 3 の確認）。ずれが残っていれば直す。tensor-io.md・tensor-codec.md の表（tensor-io.md:143-145・:155-157、tensor-codec.md:235-238）は、関数名の列だけでなく、シグネチャが HEAD の `std/TensorIO.tz`（`:130`・`:143`・`:153`・`:285`・`:296`・`:307`）と `std/TensorCodec.tz`（`:1537`・`:1686`・`:1712`・`:1777`）と同じかも確かめる。`with_mmap_npy` は変えない。
   - **確認**: `TSUZURI_BIN=$B TSUZURI_REPO=$R node scripts/check-cli-docs.mjs` が `check-cli-docs: 4 checks, 0 failed` を出す。
7. **全ページを確かめる。**
   - 次を Reference のディレクトリで実行する。

     ```sh
     TSUZURI_BIN=$B TSUZURI_REPO=$R node scripts/gen-docs.mjs --check
     TSUZURI_BIN=$B TSUZURI_REPO=$R node scripts/check-cli-docs.mjs
     TSUZURI_BIN=$B TSUZURI_REPO=$R node $R/scripts/slot.mjs -- node scripts/check-docs.mjs --jobs 3
     node $S/examples.mjs check $REF $B $S/work      # 0 projects failed check
     node $S/old-names.mjs $R $REF                   # D5 の行だけ
     node $S/bare-names.mjs $R $REF $B               # PR の本文で説明した行だけ
     ```

   - 全ページの `check-docs.mjs` は、`run=` の 626 プロジェクトを `-O0`・`-O3` でビルドして走らせる（約 1,250 回）。手元では `slot.mjs` を通す。
   - macOS では introduction.md の block-8 が `-O3` で止まる（「現状」）。そのときは introduction.md を除いたページで走らせる。zsh は変数の値を単語に分けないので、ページの一覧は `xargs` で渡す。

     ```sh
     { echo README.md; find docs -name '*.md' ! -path docs/overview/introduction.md | sort; } \
       | TSUZURI_BIN=$B TSUZURI_REPO=$R xargs node $R/scripts/slot.mjs -- node scripts/check-docs.mjs --jobs 3
     ```

     起票後のレビューでは、この形で 147 ページが通った（「現状」）。
   - introduction.md は `--jobs 1` で走らせ、止まるのが block-8 の `-O3` であることを確かめる。その後の block-9 と `shop`（10・11 番目のブロック）は、`examples.mjs check` と、作業ディレクトリでの `-O0`・`-O3` の実行で確かめる（D6）。

     ```sh
     TSUZURI_BIN=$B TSUZURI_REPO=$R node scripts/check-docs.mjs --jobs 1 docs/overview/introduction.md   # block-8 の -O3 で E2005（SIGBUS）
     for p in block-9 shop; do for o in -O0 -O3; do $B run $S/work/examples/docs_overview_introduction_md/$p $o; done; done   # sum=42 と 42 を 2 回ずつ
     ```

8. **このリポジトリの表を直す。**
   - `scripts/check-cli-docs.mjs` の `STD_PAGES` に、Reference と同じ 5 行（`BufIo: 'stdlib/sys/buf-io.md'`、`BumpArena: 'stdlib/memory/bump-arena.md'`、`PriorityQueue: 'stdlib/collections/priority-queue.md'`、`SmallBytes: 'stdlib/collections/small-bytes.md'`、`SmallVec: 'stdlib/collections/small-vec.md'`）をアルファベット順の位置に足す。
   - `tests/check_cli_docs.mjs` の `stdPage` の検査（`:82-83`）に、`stdPage('PriorityQueue')` が `stdlib/collections/priority-queue.md` を返すことを足す。
   - **確認**: `node tests/check_cli_docs.mjs`。Reference の作業ブランチ（またはマージ後の `main`）を `../Tsuzuri-Reference` に置いて、`node scripts/check-cli-docs.mjs --only std --bin $B --reference-dir ../Tsuzuri-Reference` が `ok std` を出す（`--bin` も `TSUZURI_BIN` もないと `target/release/tsuzuri` を使う。`scripts/check-cli-docs.mjs:264`）。`node scripts/check-pr-ready.mjs` が通る（`tests/check_cli_docs.mjs` を走らせる）。
9. **PR を出す順序。**
   - Reference の PR を先に出す。改名はもう Tsuzuri の `main` にあるので、Wave 0 のトレインを待たずに検証してマージできる。
   - PR の本文には、手順ごとのコミット、意図して残した旧名（D5）、`bare-names.mjs` で残した行とその理由、introduction.md の block-8 の扱い（D6）を書く。
   - PR の検査は変えたページ（約 110 ページ）を `-O0`・`-O3` で検査する。`check-cli-docs.mjs` と `gen-docs.mjs --check` は全ページの実行でしか走らないので、`gh workflow run reference.yml -R tatsuya-midorikawa/Tsuzuri-Reference --ref docs/ga22-ks-renames` で全ページの実行を 1 回走らせる。PR の検査が introduction.md の block-8 で止まったら（Linux でも再現した場合）、D6 のとおり introduction.md を PR から外し、GA22 は `doing` のままにする。
   - このリポジトリの変更（手順 8）は、Wave 0 のトレインの 1 つのコミットにする。トレインの PR 本文に Reference の PR を書く。
   - GA21・GA23 の Reference の変更と、後の Wave の Reference の PR は、この Reference の PR の後に重ねる。

作業が終わったら `target/scratch/GA22/` を消す。スクリプトはこのチケットの本文に残っている（D8）。

### 作業用のスクリプト（起票時に試したもの）

`target/scratch/GA22/` に置いて使う。どれも Reference と `src/check.rs` を読むだけで、`--write`・`fix` のときだけ Reference のページを書き換える。

`examples.mjs`（コード例の検査と `tsuzuri fix`。プロジェクトのまとめ方は Reference の check-docs.mjs の 107〜125 行目と同じ）:

```js
// node examples.mjs check|fix <Tsuzuri-Reference> <tsuzuri> <作業ディレクトリ>
// check: すべての例を check-docs.mjs と同じ規則でプロジェクトにまとめ、失敗しても続けて `tsuzuri check` する。
// fix:   check に失敗したプロジェクトだけ、ファイルごとに `tsuzuri fix` を実行し、結果を同じコードブロックに戻す。
import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join, relative } from 'node:path';
const [mode, ref, bin, work] = process.argv.slice(2);
const FENCE = /^```tsuzuri(?: ([^\n]+))?\n([\s\S]*?)^```\s*$/gm; // check-docs.mjs:109 と同じ
const env = { ...process.env, TSUZURI_KG: '0', TSUZURI_CACHE_DIR: join(work, 'cache') };
rmSync(join(work, 'examples'), { recursive: true, force: true }); // 前の実行のファイルを残さない
const tsuzuri = (...args) => { try { execFileSync(bin, args, { env, stdio: 'pipe' }); return ''; } catch (e) { return String(e.stderr); } };
const pages = [join(ref, 'README.md')];
const walk = (d) => readdirSync(d, { withFileTypes: true }).forEach((e) => e.isDirectory() ? walk(join(d, e.name)) : e.name.endsWith('.md') && pages.push(join(d, e.name)));
walk(join(ref, 'docs'));
let failed = 0;
for (const page of pages.sort()) {
    if (existsSync(join(dirname(page), '.tsuzuri-docs'))) continue;
    const label = relative(ref, page);
    const source = readFileSync(page, 'utf8');
    const fences = [...source.matchAll(FENCE)].map((m, i) => {
        const opt = Object.fromEntries((m[1] ?? '').split(/\s+/).filter(Boolean).map((o) => o.split(/=(.*)/s)));
        return { project: opt.project ?? `block-${i + 1}`, file: opt.file ?? 'Main.tz', body: m[2] };
    });
    const dirOf = (f) => join(work, 'examples', label.replace(/[/.]/g, '_'), f.project);
    for (const f of fences) { mkdirSync(dirname(join(dirOf(f), f.file)), { recursive: true }); writeFileSync(join(dirOf(f), f.file), f.body); }
    for (const project of new Set(fences.map((f) => f.project))) {
        const files = fences.filter((f) => f.project === project);
        const input = (files.find((f) => f.file === 'Main.tz') ?? files[0]).file; // check-docs.mjs:159 と同じ
        const errors = tsuzuri('check', join(dirOf(files[0]), input));
        if (!errors) continue;
        failed += 1;
        console.log(`${label} (${project}): ${[...new Set(errors.match(/error\[[EW]\d{4}\]/g))].join(' ')}`);
        if (mode === 'fix') for (const f of files) tsuzuri('fix', join(dirOf(f), f.file)); // `fix <dir>` は Main.tz を要る
    }
    if (mode !== 'fix') continue;
    let i = 0;
    const updated = source.replace(FENCE, (whole, info, body) => {
        const fixed = readFileSync(join(dirOf(fences[i]), fences[i++].file), 'utf8');
        const open = whole.slice(0, whole.indexOf('\n') + 1);
        return open + fixed + whole.slice(open.length + body.length);
    });
    if (updated !== source) writeFileSync(page, updated);
}
console.error(`${failed} projects failed check`);
```

`old-names.mjs`（改名表から作る修飾付きの旧名の検索と置き換え。受け入れ条件の検索にも使う）:

```js
// node old-names.mjs <Tsuzuri> <Tsuzuri-Reference> [--write]
// src/check.rs の改名表から、修飾付きの旧名（`IO.writeln`・`std::Maybe.default_value` など）を探して 1 行ずつ出す。
// --write: ```tsuzuri の外（文・表・mermaid の図）の旧名を新名に置き換える。KEEP の行は変えずに KEEP として出す。
import { readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { join, relative } from 'node:path';
const [repo, ref, write] = process.argv.slice(2);
const src = readFileSync(join(repo, 'src/check.rs'), 'utf8');
const part = (f) => src.slice(src.indexOf(`fn ${f}(`), src.indexOf('_ => return None', src.indexOf(`fn ${f}(`)));
const table = new Map();
for (const m of part('renamed_io_function').matchAll(/^\s+((?:"\w+"(?: \| )?)+) => "(\w+)"/gm)) {
    for (const old of m[1].match(/\w+/g)) table.set(`IO.${old}`, `IO.${m[2]}`);
}
for (const m of part('renamed_std_function').matchAll(/\("(\w+)", "(\w+)"\) => "(\w+)"/g)) table.set(`${m[1]}.${m[2]}`, `${m[1]}.${m[3]}`);
const re = new RegExp(`(?<![\\w.])(?:${[...table.keys()].map((k) => k.replace('.', '\\.')).join('|')})(?!\\w)`, 'g');
const KEEP = [/^\| `E1040` \|/, /旧来の長大な関数名|^\| `IO\.(read_line|write_line|write_error|write_error_line)`/, /`\w+\.\w+` ではなく `\w+\.\w+`/];
const pages = [join(ref, 'README.md')];
const walk = (d) => readdirSync(d, { withFileTypes: true }).forEach((e) => e.isDirectory() ? walk(join(d, e.name)) : e.name.endsWith('.md') && pages.push(join(d, e.name)));
walk(join(ref, 'docs'));
let total = 0;
for (const page of pages) {
    let code = false;
    const source = readFileSync(page, 'utf8');
    const lines = source.split('\n').map((line, i) => {
        if (line.startsWith('```')) { code = !code && line.startsWith('```tsuzuri'); return line; }
        const hits = line.match(re) ?? [];
        if (!hits.length) return line;
        total += hits.length;
        const keep = code || !write || KEEP.some((k) => k.test(line));
        console.log(`${keep && write ? 'KEEP ' : ''}${relative(ref, page)}:${i + 1}: ${hits.join(' ')}`);
        return keep ? line : line.replace(re, (name) => table.get(name));
    });
    if (write && lines.join('\n') !== source) writeFileSync(page, lines.join('\n'));
}
console.error(`${table.size} old names, ${total} occurrences`);
```

`bare-names.mjs`（修飾のない旧名の候補。手で確かめるための一覧。今の std のどこかで使っている名前は、改名したモジュールのページでだけ探す。起票後のレビューで 2 の探し方を足した）:

```js
// node bare-names.mjs <Tsuzuri> <Tsuzuri-Reference> <tsuzuri>: 文中の修飾のない旧名（`old`）を探す。手で確かめる候補の一覧
// 1. 今の std のどのモジュールも使わない旧名は、すべてのページで探す。
// 2. ほかのモジュールが今も使う旧名（`write`・`create`・`remove` など）は、改名したモジュールのページ（STD_PAGES）でだけ探す。
import { readFileSync, readdirSync } from 'node:fs';
import { join, relative } from 'node:path';
const [repo, ref, bin] = process.argv.slice(2);
const { createContext } = await import(join(ref, 'scripts/gen-docs.mjs'));
const { STD_PAGES } = await import(join(ref, 'scripts/check-cli-docs.mjs'));
const std = createContext({ root: ref, compiler: bin, tsuzuriRepo: repo }).std();
const current = new Set(Object.values(std).flat().map((e) => e.name));
const src = readFileSync(join(repo, 'src/check.rs'), 'utf8');
const part = (f) => src.slice(src.indexOf(`fn ${f}(`), src.indexOf('_ => return None', src.indexOf(`fn ${f}(`)));
const renames = [
    ...[...part('renamed_io_function').matchAll(/^\s+((?:"\w+"(?: \| )?)+) =>/gm)].flatMap((m) => m[1].match(/\w+/g).map((name) => ['IO', name])),
    ...[...part('renamed_std_function').matchAll(/\("(\w+)", "(\w+)"\) =>/g)].map((m) => [m[1], m[2]]),
    ...[...part('renamed_builtin').matchAll(/"(\w+)" => \(/g)].map((m) => ['', m[1]]),
];
const pattern = (names) => new RegExp('`(' + [...names].join('|') + ')(?=[` ])', 'g');
const old = new Set(renames.map(([, name]) => name).filter((name) => !current.has(name)));
const own = new Map(); // ページ → そのページのモジュールの旧名のうち、ほかのモジュールが今も使う名前
for (const [module, name] of renames) {
    if (!STD_PAGES[module] || old.has(name) || std[module]?.some((e) => e.name === name)) continue;
    const page = join(ref, STD_PAGES[module]);
    own.set(page, new Set([...(own.get(page) ?? []), name]));
}
const pages = [join(ref, 'README.md')];
const walk = (d) => readdirSync(d, { withFileTypes: true }).forEach((e) => e.isDirectory() ? walk(join(d, e.name)) : e.name.endsWith('.md') && pages.push(join(d, e.name)));
walk(join(ref, 'docs'));
let total = 0;
for (const page of pages) {
    const patterns = [pattern(old), ...(own.has(page) ? [pattern(own.get(page))] : [])];
    let fence = false;
    readFileSync(page, 'utf8').split('\n').forEach((line, i) => {
        if (line.startsWith('```')) fence = !fence && line.startsWith('```tsuzuri');
        else if (!fence) for (const re of patterns) for (const m of line.matchAll(re)) { total += 1; console.log(`${relative(ref, page)}:${i + 1}: ${m[1]}`); }
    });
}
console.error(`${old.size} old names that no std module uses now, ${[...own.values()].reduce((n, s) => n + s.size, 0)} more on their own module pages, ${total} occurrences outside the tsuzuri fences`);
```

### 検証の場所

- **Reference の PR の CI**（`reference.yml`、ubuntu-24.04、Tsuzuri の `main` の dev ビルド）: 変えたページの例の `check`、`run=` の `-O0`・`-O3`、`test`。
- **Reference の全ページの実行**（`workflow_dispatch` と夜間）: 加えて `gen-docs.mjs --check` と `check-cli-docs.mjs`。
- **このリポジトリ**: T0 は `node tests/check_cli_docs.mjs`。T2 は Wave 0 の統合したブランチで PW00 がまとめて行い、このチケットの分は `node scripts/check-pr-ready.mjs`（`tests/check_cli_docs.mjs` を走らせる）と `node scripts/check-cli-docs.mjs --bin $B`。CI では `docs.yml` の Drift checks（`.github/workflows/docs.yml:78-82`。`scripts/check-cli-docs.mjs`・`tests/check_cli_docs.mjs` の変更で走る）。
- コンパイラ・ランタイム・生成コードは変えないので、native と WASM の `-O0`・`-O3` の検査、IR の決定性の検査、`sh scripts/check-runtime-includes.sh`、`ci:full` のラベルは要らない。

## 受け入れ条件

- [x] Reference の `check-cli-docs.mjs`（`TSUZURI_BIN`・`TSUZURI_REPO` を Tsuzuri の `main` に向ける）が 4 つの検査をすべて通す（`ok std`、ずれ 0 件）。
- [x] Reference の `check-docs.mjs` が全ページで通る（675 プロジェクトの `check`、`run=` の `-O0`・`-O3`、`test`、リンクとアンカー）。macOS の手元では、手順 7 のとおり introduction.md を除いた 147 ページで通り、introduction.md は block-8 の `-O3` だけが止まる（D6 の例外の経路で introduction.md を PR から外した場合は、block-7 の `IO.writeln` も `E1040` で止まる）。その扱い（D6）を Reference の PR の本文に書く。
- [x] Reference の `gen-docs.mjs --check` が通る。
- [x] Reference の `reference.yml` の全ページの実行（`workflow_dispatch` か、マージ後の夜間。Linux）が通る。Linux でも introduction.md の block-8 で止まる場合は、D6 のとおり GA22 を `doing` のままにし、SIGBUS の修正（GA25）と introduction.md の小さな PR のマージの後に、この項目を確かめる。PW00 の締めくくりが introduction.md を理由付きの例外とした場合（PW00 の S3）は、その例外と理由をこの項に書いて、満たしたものとする。
- [x] 見出しを変えたページへのリンクが切れていない（`grep -rn 'autorelease-poolobjcwith_autorelease_pool' README.md docs` が何も出さず、全ページの `check-docs.mjs` に `missing heading` がない）。
- [x] `tsuzuri fix` が入れた、改名表にない書き換えが残っていない（net.md:126 の `\client` は元のまま）。
- [x] `node $S/examples.mjs check $REF $B $S/work` が `0 projects failed check` を出す。
- [x] `node $S/old-names.mjs $R $REF` が、D5 の行（diagnostics.md の `E1040` の行、io.md の移行の表、conventions.md:8・:147、lexical-structure.md:104）だけを出す。
- [x] `node $S/bare-names.mjs $R $REF $B` で残った行は、すべて Reference の PR の本文に残す理由がある（`Text` のメソッド、`.length`、ほかの言語の名前など）。
- [x] compiler/diagnostics.md の `E1040` の行が、`renamed_io_function`・`renamed_std_function`・`renamed_builtin` と今の名前（`IO.puts` など、`strdup`・`str`・`int`・`flt`）を書いている。
- [x] compiler/stability.md の「既知の例外」に KS03〜KS06 の改名の項目があり、`docs/stability.md:101` と食い違わない。
- [x] stdlib/sys/io.md の移行の表が、以前の 18 個の名前から今の名前へ写す。string.md の `String.len` の行は 1 つである。
- [x] このリポジトリの `STD_PAGES` が 5 つのモジュールを持ち、`node tests/check_cli_docs.mjs` が通る。マージ後の Reference に対して `node scripts/check-cli-docs.mjs --only std --bin $B --reference-dir ../Tsuzuri-Reference` が `ok std` を出す。
- [x] Wave 0 のトレインの PR 本文に、マージした Reference の PR が書いてある（マージ済み Reference PR: `tatsuya-midorikawa/Tsuzuri-Reference#49`）。

## 対象外

- このリポジトリの文書に残る旧名（[GA20](GA20-tensorio-docs-use-pre-ks05-open-mmap-names.md) が扱う）: `docs/language/` の章の原稿（Fft の節を含む）、std の doc コメント、`README.md`、`docs/architecture/` の章、`spec/rules/STD.md:13`。
- GA21 の Reference の変更（options.md:43 の `--lto` の既定と、cli.md の「ビルドキャッシュ機構」の表）。このチケットも同じページ（options.md:55 の `Result.get_error` → `Result.err`、cli.md:169・:383 のコード例）を直すが、行は重ならない。
- 関数の改名・シグネチャ・動作の変更。`with_mmap_npy` の改名（KS05 の表にない）。
- 改名のずれを防ぐ新しい検査（Reference の CI で `old-names.mjs` を走らせる、トレインの統合で Reference の全ページを検査する、`docs.yml` で `--reference-dir` を使う）。後続のチケットにする（D8）。
- PM15 の Reference の同期の漏れ。Reference の compiler/options.md:77 は `--allocator` の既定を `system` と書くが、コンパイラの `--help` は「default: small for standalone native executables without Domain」と書く（`#302` が約束した同期のもう 1 つ）。ほかのトレイン 18・20 の同期の漏れも含めて、別に扱う。
- introduction.md の block-8 の `Parallel.init` の SIGBUS（「現状」）。[GA25](GA25-parallel-top-level-value-crashes-with-sigbus-on-apple-clang.md)（Wave の外。Wave 0 の前に単独の PR で直す）が直す。例を書き換えて隠さない（D6）。
- Reference の check-docs.mjs で、`--jobs` が 2 以上のとき最初の失敗が後始末の `ENOTEMPTY` に隠れること（「落とし穴」）。Reference のスクリプトの改善として別に扱う。
- 生成ブロック（`complexity:*`・`diagnostic-kinds`）の手での編集。`gen-docs.mjs` だけが作る。

## 落とし穴

- **旧名を一括で置き換えない。** 修飾のない `length`・`capacity`・`remove`・`list`・`create`・`parent`・`metadata` は、引数・フィールドの名前や、ほかのモジュールの今の名前（`Map.remove`、`List` モジュール、`Text` のメソッド）でもある。`.length` のメンバーも今の名前である。修飾付きの名前は改名表から作る置き換えで、修飾のない名前は手で直す。
- **`tsuzuri fix` は警告の修正案も適用する。** 改名表にない書き換え（`\client` → `\_client` など）を差分で探して戻す。通っているプロジェクトには `fix` をかけない（`examples.mjs fix` はかけない）。
- **`tsuzuri fix <ディレクトリ>` は `Main.tz` を要る。** テストだけの 8 プロジェクトと複数のファイルの 2 プロジェクトがあるので、ファイルごとに `fix` する。
- **`E1002` の例は `tsuzuri fix` が直さない。** unions.md の block-7 のように、同じ名前のローカルの共用体が見える所は、`E1040` にならない（E18）。
- **コードの外の旧名は `tsuzuri fix` が直さない。** mermaid の図（dir.md:76）、文字列（alloc.md:56 のテスト名）、コードのコメントを確かめる。`run=` の期待値に旧名が入る例はなかったが、文字列を変えるときは期待値と一緒に変える。
- **多対一の改名がある。** `String.length` と `String.char_count` は両方 `String.len` になる。`Utf8String.char_count` は `count_chars` で、`len` ではない（`Utf8String.len` はバイト数）。
- **`check-cli-docs.mjs` のずれ 0 件だけでは足りない。** 生成ブロックに新名があるページと、新名が組み込みのページは、旧名が残っていても通る。受け入れ条件の `old-names.mjs` と `bare-names.mjs` で確かめる。
- **生成ブロックを手で直さない。** `complexity:*` と diagnostics.md の `diagnostic-kinds` は `gen-docs.mjs` が作る。
- **`check-docs.mjs` は最初の失敗で止まる。** さらに `--jobs` が 2 以上だと、後始末の `rmSync` が `ENOTEMPTY` で失敗し、最初のエラーが隠れることがある（起票時に全ページの実行で 1 回起きた。失敗の後もほかのワーカーが作業用のディレクトリに書き続けるためと推定）。数を知るには `examples.mjs check` を使い、1 ページの原因は `--jobs 1` で確かめる。失敗や中断した実行は `$TMPDIR/tsuzuri-ref-docs-*` を残すことがある（起票時、この機械には 23 個、合計約 50 MB が残っていた）。自分の実行が残したものだけを消す。
- **見出しの名前を変えるとリンクが切れる。** `check-docs.mjs` は `missing heading #…` で止まる。手順 3 の置き換えは objective-c.md:140 の見出しを変える（「現状」）。手順 4 で見出しの修飾のない旧名を直すときも、先に元のアンカーへのリンクを探す。Reference の PR の検査は変えたページのリンクだけを見るので、変えていないページから変えた見出しへのリンクは、全ページの実行か手順 7 の全ページの検査でしか見つからない。
- **`old-names.mjs --write` は手順 5 の前に 1 回だけ走らせる。** io.md では、`KEEP` は今の移行の表の行（E17 より前の 4 つの名前で始まる行）と :146 しか守らない。手順 5 で書き直した移行の表の行（`IO.readln`・`IO.write` などで始まる行）は守らないので、手順 5 の後に走らせると表の旧名を新名に書き換えて壊す。走らせ直すときは、io.md の移行の節を `KEEP` に足す。
- **Reference の PR の検査は、変えたページだけを見る。** `check-cli-docs.mjs` と `gen-docs.mjs --check` は全ページの実行でしか走らない。手元で走らせ、PR では `workflow_dispatch` で全ページの実行を 1 回走らせる。
- **Reference の CI は、その時点の Tsuzuri の `main` を使う。** 作業中に `main` で名前が変わった場合は、手順 1 の数を取り直す。
- **後の Reference の PR と衝突する。** options.md（GA21・PB50 は :43、このチケットは :55）、cli.md（GA21・PB51・PB48・PB50 は「ビルドキャッシュ機構」の表、このチケットはコード例）、file.md（GA23・PM23・PM27）、io.md（PM26）、compiler/stability.md（PM26 は「既知の例外」の節に告知を足す）などを後の PR も直す。この Reference の PR を先にマージし、後の PR はその上に重ねる。
- **全ページの検査は重い。** `run=` の 626 プロジェクトを `-O0`・`-O3` でビルドする（約 1,250 回）。手元では `node scripts/slot.mjs --` と `--jobs 3` で走らせる。CI の全ページの実行は、2026-12-12 の例で 4 分 0 秒だった。
- **トレインでは Reference の同期が漏れやすい。** KS03〜KS06 の同期が落ちたのも、トレインの PR が約束だけをしたためである。Wave 0 のトレインの PR 本文にマージした Reference の PR を書き、PW00 の締めくくりで確かめる。

## 決定事項（起票時、委任で決定。どれも既定案）

- **D1（範囲の分担）**: GA22 は Tsuzuri-Reference のすべてのページ（tensor-io.md・tensor-codec.md を含む）と、このリポジトリの `STD_PAGES` を受け持つ。GA20 はこのリポジトリの文書だけを受け持つ。理由: Reference の例を直す方法（`tsuzuri fix` とページごとの検査）と、検査の場所（Reference の CI）が同じで、2 つのチケットに分けると同じページを 2 つの PR が直す。`STD_PAGES` は Reference のページを指す表で、Reference の同期と同時に正しくなる。
- **D2（Reference の PR の単位と順序）**: Reference の変更は GA22 だけの 1 つの PR にし、手順 2〜6 をコミットに分ける。Wave 0 のほかの Reference の変更（GA21・GA23）と後の Wave の Reference の PR は、その後に重ねる。理由: 約 110 ページの差分は、ほかの変更と混ぜるとレビューできない。改名は `main` にあるので、トレインを待たずに検証できる。
- **D3（コード例の直し方）**: 失敗したプロジェクトだけに、ファイルごとに `tsuzuri fix` をかけ、改名表にない書き換えは戻す。例のほかの部分は変えない。理由: 確かな修正案はコンパイラ自身の写し方なので、名前を手で書き換えるより誤りが少ない。警告の修正（`_` を付けるなど）は、例の書き手の意図を変える。
- **D4（unions.md の block-7）**: 最後の行を `left + std::Maybe.or 0 std_val` にする。理由: その節の規則 2（unions.md:121）が、ローカルの `union Maybe` があるときは `std::Maybe` と書くと説明している。`Maybe.or 0 std_val` も通るが、規則と合わない。
- **D5（意図して残す旧名）**: 旧名を残すのは次の 3 種類の行だけにする。
  - diagnostics.md の `E1040` の行（改名の説明）。
  - io.md の移行の表（以前の 18 個の名前から今の名前へ。E17 からある節を、KS06 に合わせて書き直す）。
  - conventions.md:8・:147 と lexical-structure.md:104 の否定例（`ByteWriter.write_byte` ではなく `ByteWriter.u8`）。
  - stability.md の新しい項目は、`docs/stability.md:101` と同じくモジュールと数で書き、修飾付きの旧名を並べない。
  - 理由: 移行の表と否定例は旧名がなければ意味をなさない。それ以外に旧名が残ると、利用者が写して `E1040` になる。
- **D6（改名と関係のない失敗。2026-12-15 のレビューで、Linux でも止まる場合の完了の条件を足した）**: introduction.md の block-8 の `-O3` の SIGBUS は、このチケットで直さず、例も書き換えない。[GA25](GA25-parallel-top-level-value-crashes-with-sigbus-on-apple-clang.md)（Wave の外。Wave 0 の前に単独の PR で直す）で直す。
  - Linux（Reference の CI）で通る場合: introduction.md も Reference の PR に含める。手元の macOS では、手順 7 のとおり introduction.md を除いたページの検査と、introduction.md のプロジェクトごとの確認で代える。
  - Linux でも止まる場合: introduction.md の改名（block-7 の `IO.writeln`）を Reference の PR から外し、SIGBUS を直した後の小さな PR で入れる。ほかのページは先にマージする。このとき全ページの検査は、introduction.md の block-7（改名による `E1040`）でも止まる。そのため GA22 は `doing` のままにし、SIGBUS の修正と introduction.md の小さな PR のマージの後に `done` にする。PW00 の締めくくりは、それを待つか、introduction.md の 1 ページを理由付きの例外として記録する。PW00 の締めくくりが例外を選んだ場合は、この例外を記録して GA22 を `done` にする。
  - 理由: 例を書き換えるとコンパイラの不具合が見えなくなる。introduction.md を含めたままでは、PR の検査がそのページで止まる。
- **D7（`String` の行）**: string.md の `String.length` と `String.char_count` の行を、`String.len` の 1 行にまとめる。理由: KS04 が 2 つを 1 つの関数に統合した。同じ名前の行が 2 つあると読み手が迷う。
- **D8（新しい検査は足さない）**: 改名のずれを防ぐ検査（Reference の CI で `old-names.mjs` を走らせる、`docs.yml` で `--reference-dir` を使うなど）は、このチケットでは足さず、後続のチケットにする。このチケットは、その検査の材料（3 つのスクリプトと、意図して残す行の一覧）を本文に残す（作業用の `target/scratch/GA22/` は消す）。新しい検査のチケットを起票するかは、PW00 の締めくくりで決める。理由: Reference の CI の設計と、このリポジトリの CI に Reference を取り込む設計は、同期とは別に決める必要がある。
- **D9（優先度）**: P1 とする。理由: 利用者が読む Reference の例の 36% が失敗し、Reference の夜間の検証が止まり、この計画の後続の Wave の Reference の PR が検査に通らない。コンパイラの動作は正しいので、P0 にはしない。

## 実装と検証（2026-12-15）

### `Tsuzuri-Reference` の同期 PR（マージ済み）

- PR: [tatsuya-midorikawa/Tsuzuri-Reference#49](https://github.com/tatsuya-midorikawa/Tsuzuri-Reference/pull/49)（rebase マージ、HEAD `c2911d8e4ab49b88b9d6f951c035665ce2c18970`、108 ファイル変更）
- コミット構成（D2）:
  1. `8a807fc` — `tsuzuri fix` による E1040 243 プロジェクトのコード例更新、`net.md:126` 警告由来書き換え除外（D3）、`unions.md` block-7（`std::Maybe.or`、D4）と `alloc.md:56` 手動更新
  2. `b4dcd4d` — 修飾付き旧名の一括置換、`#autorelease-poolobjcpool` アンカーリンク 4 か所更新、`string.md` `String.len` 行統合（D7）と `text.md` 更新
  3. `b63fd85` — 無修飾旧名（`bare-names.mjs` 358 件）・旧名総称 14 行・`text` フェンス／式内の旧組み込み名（`casts.md`・`exception.md`・`format.md`・`anonymous-unions.md`）の手動更新
  4. `c2911d8` — `compiler/diagnostics.md`（`E1040`）・`compiler/stability.md`（既知の例外）・`stdlib/sys/io.md`（旧 18 名 → 現行 10 名の移行表）の更新
- `reference.yml`（Linux / ubuntu-24.04）:
  - PR 実行（[run 49410735622](https://github.com/tatsuya-midorikawa/Tsuzuri-Reference/actions/runs/49410735622)）: 成功
  - 全ページ `workflow_dispatch`（[run 49410737127](https://github.com/tatsuya-midorikawa/Tsuzuri-Reference/actions/runs/49410737127)）: **`docs/overview/introduction.md` を含む全 148 ページ通過**
    - `gen-docs: 9 blocks checked, 0 stale`
    - `check-cli-docs: 4 checks, 0 failed`（`ok cli: 98 flags, 27 commands, 19 variables` / `ok codes: 74 codes` / `ok version: tsuzuri 2026.12.14+stable.1 (9 mentions)` / `ok std: 1926 public functions in 74 modules`）
    - `Docs: 148 pages, 2207 links, 675 checked examples, 1252 native runs (O0/O3), 17 test projects, 9 generated blocks.`
- ローカル検証（macOS arm64、コンパイラ `7530e6af`）:
  - `examples.mjs check`: `0 projects failed check`（244 → 0）
  - `old-names.mjs`: 23 件（D5 意図行のみ: `diagnostics.md:160`・`io.md:150-154`・`conventions.md:8,:147`・`lexical-structure.md:104`）
  - `bare-names.mjs`: 41 件（すべて意図行として PR #49 本文へ記録）
  - `check-docs.mjs --jobs 3`（`introduction.md` を除く 147 ページ）: `Docs: 147 pages, 2182 links, 665 checked examples, 1232 native runs (O0/O3), 17 test projects, 9 generated blocks.`
  - `introduction.md`（`--jobs 1`）: `block-1`〜`block-7` 通過、`block-8` `-O3` のみ GA25 SIGBUS、`block-7`/`block-8`(`-O0`)/`block-9`/`shop` 個別実行確認

### このリポジトリの変更と検証

- `scripts/check-cli-docs.mjs`: `STD_PAGES` に 5 モジュール（`BufIo`・`BumpArena`・`PriorityQueue`・`SmallBytes`・`SmallVec`）を追加
- `tests/check_cli_docs.mjs`: `stdPage('PriorityQueue')` の単体テストを追加
- `node tests/check_cli_docs.mjs`: 全 8 テスト通過
- `node scripts/check-cli-docs.mjs --only std --bin <tsuzuri> --reference-dir ../Tsuzuri-Reference`（マージ後 `main` `c2911d8` に対して）: `ok std: 1926 public functions in 74 modules`（`check-cli-docs: 1 checks, 0 failed`）

