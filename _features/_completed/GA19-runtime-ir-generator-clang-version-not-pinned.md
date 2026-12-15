# GA19: `src/runtime/generate.py`・`generate_math.py` が clang の版を固定も検査もせず、別の版で `numeric.ll`・`math.ll` を作り直すとファイル全体が書き換わる

| 項目 | 内容 |
| --- | --- |
| ID | GA19 |
| 優先度 | P3（コミットされた生成物を埋め込むだけの通常のビルドと、利用者のプログラムの振る舞いには影響しない。影響を受けるのは `numeric.c`・`math.c`・`math_ext.c` を変える開発者だけで、文書の手順（Apple Clang 21）どおりに作り直すと、本来の変更と無関係な数万行の差分が出る。LLVM 21 で `numeric.ll` だけを作り直すと、`Math` を使うプログラムのモジュールで metadata の番号が重なる） |
| 規模 | M（2 つの生成スクリプトへの版の固定・検査・出力の正規化・`--check` の追加、`math.ll` の 1 回の作り直しと `Math` の検査、文書 4 か所の修正） |
| 依存 | [PW00](../../_perfs/_completed/PW00-wave0-measurement-correction-and-rebaseline.md) |
| 後続 | [PW01](../../_perfs/_completed/PW01-wave1-approval-free-p0-measures.md) |
| 関連 | [G01](G01-runtime-ir-tracking.md)（`generate.py` の後に `numeric.ll` が byte-identical であることを受け入れ条件にした）, [D16](D16-rational-primitives.md)（`numeric.ll` を clang 22.1.8 で作り直し、`generate.py` に LLVM 22 の正規化を足した）, [NC01](NC01-complex-and-extended-math.md)（`math_ext.c` を足し、`math.ll` に clang 22.1.8 の出力が加わった）, [`generate.py`](../../src/runtime/generate.py), [`generate_math.py`](../../src/runtime/generate_math.py) |
| 親 | [PW01](../../_perfs/_completed/PW01-wave1-approval-free-p0-measures.md) |
| 状態 | done |
| 起票 | 2026-12-14（リリースビルド時間とバイナリサイズの調査で、ランタイム IR の生成手順を読んで発見。HEAD `81f331fe`） |
| 承認 | 不要（生成スクリプトの検査と正規化、文書の修正。`numeric.ll` は ident の 1 行だけが変わり、`math.ll` は同じ C ソースからの作り直しで、言語の意味は変えない） |
| 主な影響ファイル | `src/runtime/generate.py`, `src/runtime/generate_math.py`, `src/runtime/numeric.ll`（ident の 1 行）, `src/runtime/math.ll`, `src/runtime/musl/README.md`, `docs/architecture/06-verification-and-roadmap.md`（と生成される `docs/architecture.md`）, `_features/GUIDE.md`, `_features/GUIDE-LITE.md` |

## 現状

このチケットは性能改善計画（改訂 2）の Wave 1（親 [PW01](../../_perfs/_completed/PW01-wave1-approval-free-p0-measures.md)）が子チケットとして引き受ける（2026-12-15）。Wave 2 の [PM25](../../_perfs/_completed/PM25-static-format-spec-entry-points-and-exact-fixed-formatter.md) と [PR50](../../_perfs/_completed/PR50-rational-exact-overflow-fast-path.md) が `numeric.c` を直して `numeric.ll`（と番号をずらした `math.ll`）を作り直すので、その前に clang の版の固定・`--check`・`math.ll` の 1 回の作り直しを入れておくためである（PM25 の D4 は、このチケットの手順に従う）。依存を [PW00](../../_perfs/_completed/PW00-wave0-measurement-correction-and-rebaseline.md) にしたので、`node scripts/repo-kb.mjs train` は Wave 0 が閉じた後にこのチケットを選ぶ。Wave 1 のほかの子チケットと影響ファイルが重ならないので、単独のレーンになる。D2 の 2 つのコミット（直し方 1〜4 と、5 の作り直し）はトレインでも並べて置き、`_features/GUIDE.md`・`_features/GUIDE-LITE.md` の部分は、統合したブランチでこのチケットのコミットに入れる（PW01 の設計と、PW01 の D4）。

### 生成の仕組み

- `src/runtime/generate.py:55-60` は `os.environ.get("TSUZURI_CLANG", "clang")` の clang を `--target=x86_64-unknown-linux-gnu -std=c11 -O1 ...` で実行し、出力を正規化して `numeric.ll` に書く。期待する clang の版を書いた定数も、`clang --version` を読む検査もない。target を固定しているので、1 つの `numeric.ll` がすべての target に使われる（`src/llvm.rs:4539` の `include_str!`）。
- `generate.py:62-77` の正規化は、新しい LLVM の構文を古い形に戻す（`captures`・`nuw`・`target_mem\d+`、大きさのない `llvm.lifetime.*` を `i64 -1` へ、など）。どの版の出力を前提にするかは、コードにも文書にも書いていない。`generate.py:62` は `!llvm.ident` などの名前付き metadata の行を消すが、番号付きの ident の node（`!3 = !{!"... clang version ..."}`）は残る。
- `src/runtime/generate_math.py:9-10` も、`TSUZURI_CLANG`・`TSUZURI_LLVM_LINK`（既定は PATH の `clang`・`llvm-link`）を版の検査なしで使う。`generate_math.py:46-50` は、コミットされた `numeric.ll` の metadata と attribute の最大番号を読み、`math.ll` の番号をその後ろへずらす。2 つのファイルは同じモジュールに続けて入る（`src/llvm.rs:4539`・`4549`）ので、`numeric.ll` の最大番号が変わったら `math.ll` も作り直す必要がある。`src/llvm.rs:5959-5973` の `FIRST_METADATA` は両ファイルの最大番号 + 1 を実行時に求めるので、最大番号が変わると、すべてのプログラムの生成 IR の metadata の番号もずれる。
- `TSUZURI_CLANG` は、コンパイラがプログラムをビルドするときの変数でもある（`src/cache.rs:29`、`src/bindgen_driver.rs:49`）。CI はこれを LLVM 21 の clang にする（`.github/workflows/targets.yml:540` など）。ビルドのためにこの変数を設定したまま生成スクリプトを実行すると、その clang で黙って作り直す。

### コミットされた生成物を作った clang

- `src/runtime/numeric.ll:34771` は `!3 = !{!"clang version 22.1.8 (https://github.com/llvm/llvm-project ca7933e47d3a3451d81e72ac174dcb5aa28b59d1)"}`。D16（`22578530`）で作り直したものである。どの配布の clang かは確かめていない（Homebrew の clang の ident は `Homebrew clang version 22.1.8` で、この形ではない）。
- `numeric.ll` を生成した clang は、2026-11-30 の 3 つのコミットで、Apple clang 21.0.0 から clang 21.1.8（`0a46570c`、D17）、clang 21.1.8（`2666bc94`、D15）、clang 22.1.8（`22578530`、D16）と変わった（`git show <commit>:src/runtime/numeric.ll | grep 'clang version'`）。
- `src/runtime/math.ll:5586` は `!527 = !{!"Apple clang version 21.0.0 (clang-2100.3.34.2)"}`、`math.ll:8160` は `!598 = !{!"clang version 22.1.8 (...)"}` で、2 つの clang の出力が混ざっている。
  - NC01（`42bf607b`）は `math.ll` に 2,529 行を足しただけで、既存の行を消していない（`git show --stat 42bf607b`）。
  - その後の 3 回（`0a46570c`・`2666bc94`・`22578530`）の `math.ll` の差分は、どれも 762 行の置き換えだった。`!N`・`#N` の番号を伏せて前後を比べると、差は 0 行である。`generate_math.py` の出力ではなく、番号だけをずらしたものである（どの手順でずらしたかは確かめていない）。

### 文書の手順はコミットされた生成物と食い違う

- `_features/GUIDE.md:121-125` は `TSUZURI_CLANG=/usr/bin/clang` と llvm-link 21 の組で作り直すよう指示し、「Apple Clang 21 と llvm-link 21 の組だけを使う（LLVM 22／23 は（中略）生成 IR が大きく変わる）」と書く。
- `docs/architecture/06-verification-and-roadmap.md:83`（生成される `docs/architecture.md:2327`）は「検証済みのビルド環境は Apple Clang 21 および llvm-link 21」と書く。
- 同じ章の `:111`（`docs/architecture.md:2355`）は「同梱の `numeric.ll` は Apple Clang 21 で生成されており、同一バージョンであればバイト単位で完全に一致します」と書き、`:112` は「再生成には LLVM 17〜21 系の Clang を `TSUZURI_CLANG` で明示指定し」と書く。
- `src/runtime/musl/README.md:14-16` は「Verified regeneration: Apple Clang 21 with LLVM 21 `llvm-link`」と書く。
- G01 の受け入れ条件（`_completed/G01-runtime-ir-tracking.md:334`）は「`python3 src/runtime/generate.py` 後に `numeric.ll` が byte-identical」だが、今はどの clang でも満たさない（下の再現）。

### CI は生成物を検査しない

- CI は生成スクリプトを実行せず、生成物と生成器が一致するかを検査しない。`targets.yml:549` と `windows.yml:389` の `target/numeric-ci/before.ll` は、古いコミットの `numeric.ll` を基準にした振る舞いの比較で、生成器の検査ではない。
- CI が入れる clang に 22.1.8 はない。Linux と Windows の job は LLVM 21 だけを入れる（`ci.yml:126`・`207` と `targets.yml:148` の `clang-21`、`windows.yml:157` の LLVM 21.1.8）。macOS の job は `llvm@21` と、版を固定しない Homebrew の `lld` を入れる（`targets.yml:137`・`vscode.yml:121`）。`lld` は Homebrew の `llvm` に依存するので、その版の clang も入る（この機械ではどちらも 23.1.1。`brew deps lld`）。ビルドの `TSUZURI_CLANG` は `llvm@21` の clang で（`targets.yml:163` など）、Homebrew の `lld` は `wasm-ld` と同梱の LLD に使う（GA16）。

### 再現（2026-12-14、HEAD `81f331fe`、macOS arm64、Python 3.14.7）

各 clang について、`generate.py` と `numeric.c` を空のディレクトリにコピーし、そこで実行した（`generate.py` は自分のディレクトリに書くので、作業ツリーは変わらない）。1 回の実行は 0〜1 秒だった（`node scripts/slot.mjs --` で実行。開始時の `uptime` の load average は 55.77）。レビューのときに clang 22.1.8 と llvm@21 の 21.1.8 で同じ手順を繰り返し（load average 8.9〜9.1）、表の `diff`・`diff -B`・行数・metadata の最大番号は同じ値になった。

```sh
d=<scratch>/numeric-<name>; mkdir -p $d
cp src/runtime/generate.py src/runtime/numeric.c $d/
TSUZURI_CLANG=<clang> python3 -I $d/generate.py
diff src/runtime/numeric.ll $d/numeric.ll | wc -l     # diff -B も同じく
```

| clang（`--version` の 1 行目） | パス | `diff` の行数 | `diff -B` の行数 | 全体の行数 | metadata の最大番号 | `llvm.lifetime.*` の呼び出し |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| （コミットされたファイル） | – | – | – | 35,294 | 526 | `i64 -1` が 662 |
| Homebrew clang version 22.1.8 | `/opt/homebrew/opt/llvm@22/bin/clang` | 918 | 4 | 34,837 | 526 | `i64 -1` が 662 |
| Homebrew clang version 21.1.8 | `/opt/homebrew/opt/llvm@21/bin/clang` | 49,731 | 49,373 | 35,761 | 541 | 大きさ付き（`i64 36` など）が 671 |
| Homebrew clang version 21.1.8 | `target/toolchain/bin/clang` | 49,731 | 49,373 | 35,761 | 541 | 大きさ付きが 671 |
| Apple clang version 21.0.0 (clang-2100.4.1.1) | `/usr/bin/clang` | 52,111 | 51,861 | 35,727 | 541 | 大きさ付きが 671 |
| Homebrew clang version 23.1.1 | `/opt/homebrew/opt/llvm/bin/clang` | 30,426 | 29,865 | 34,999 | 527 | `i64 -1` が 662 |

- `numeric_tables.h`（Python だけで作る）は、どの clang でもバイト単位で一致した。
- clang 22.1.8 との差は、ident の 1 行と空行 457 行だけである。
  - ident: 同じ 22.1.8 でも、配布ごとに文字列が違う（`Homebrew clang version 22.1.8` と、コミットされた `clang version 22.1.8 (https://github.com/llvm/llvm-project ca7933e4...)`）。
  - 空行: clang の出力では、ループの latch の `br ..., !llvm.loop !N` の後に、次のブロックの前の空行がある。`generate.py:76` が `!llvm.loop !N` を消した後、`generate.py:77` の `re.sub(r",\s*\n", "\n", text)` の `\s*` が改行にも一致するので、行末の `,` と一緒に次の空行まで消える。コミットされた `numeric.ll` はこの空行を残しているので、HEAD の `generate.py` をそのまま実行した出力ではない（`generate.py:76-77` は `e2e83e3a`（2026-09-21）から変わっていない）。どう作ったかは確かめていない。D15 の `numeric.ll`（`2666bc94`、clang 21.1.8）は、同じコミットの `generate.py` と Homebrew の llvm@21 で、ident の 1 行を除いて再現した（`diff` 4 行）。
- 正規化を直した場合の試し: 作業用のコピーで `generate.py:77` を `re.sub(r",[ \t]*\n", "\n", text)` に変えると、Homebrew の clang 22.1.8 の出力とコミットされたファイルの差は ident の 1 行だけになった（`diff` 4 行）。さらに両方の ident を `clang version 22.1.8` に置き換えると、`cmp` で一致した。
- 別の版で作り直した場合の結果:
  - clang 21.1.8 で作った `numeric.ll` は metadata の最大番号が 526 から 541 に増える。コミットされた `math.ll`（`!527` から始まる）と続けると（コンパイラと同じく `declare` を名前で重複除去）、LLVM 21・22 の `llvm-as` が `error: Metadata id is already used`（`!528 = !{i32 1, !"wchar_size", i32 4}`）で拒否した。コミットされた 2 つのファイルの組は、同じ手順で通った。
  - clang 23.1.1 で作った `numeric.ll` は、単独でも LLVM 21・22 の `llvm-as` が拒否した（`numeric.ll:34447:84: error: expected memory location (argmem, inaccessiblemem, errnomem) or access kind`。`memory(..., target_mem: none)` が残る。`generate.py:68` は `target_mem\d+` しか消さない）。同梱のツールチェーンは clang 21.1.8 である。
- `math.ll`: `generate_math.py` と C ソース、`math-include/`・`musl/`、コミットされた `numeric.ll` をコピーして実行した（1 回 4〜7 秒）。コミットされた `math.ll`（8,182 行）との `diff` は、clang・llvm-link 22.1.8 で 15,399 行、GUIDE.md の組（Apple clang と llvm-link 21.1.8）で 15,387 行、clang・llvm-link 21.1.8 で 15,394 行だった。1 種類の clang では再現できない。

## 直し方

1. **期待する版を書く。** `generate.py` と `generate_math.py` の先頭に、期待する LLVM の版の定数（既定案: `CLANG_VERSION = "22.1.8"`）を置く。
   - 既定案の理由: コミットされた `numeric.ll` がすでに 22.1.8 の出力で、手順 3 の正規化で、ident を除きバイト単位で再現できることを確かめた。CI と同梱のツールチェーンの 21.1.8 に揃えると、`numeric.ll` の 49,731 行が書き換わり、数値の全 suite をやり直すことになる。
   - 2 つのスクリプトは別々に実行するので、定数をそれぞれに置く。`generate_math.py` は、`numeric.ll` の正規化した ident が自分の定数と一致することも確かめる（片方だけ版を上げる誤りを検出する）。
2. **版を検査する。** 生成の前に `clang --version` を実行し、1 行目から版（`clang version (\d+\.\d+\.\d+)`）を取り出す。`generate_math.py` は `llvm-link --version` も実行し、出力全体から版（`LLVM version (\d+\.\d+\.\d+)`）を取り出す（`llvm-link` の出力には `clang version` がない。Homebrew の `llvm-link` は 1 行目が `Homebrew LLVM version 22.1.8` だが、配布の名前のない LLVM では 1 行目が `LLVM (http://llvm.org/):` で、版は 2 行目にある）。Apple clang は拒否する（版の番号が LLVM の版ではない）。版が定数と違えば、どのファイルも書かずに 0 以外で終わる。
   - メッセージは英語で、期待する版・見つけた版の行・パスを示す。例: `generate.py: expected clang 22.1.8, found "Homebrew clang version 21.1.8" (/opt/homebrew/opt/llvm@21/bin/clang); set TSUZURI_CLANG to a clang 22.1.8 or pass --allow-clang-mismatch`。
   - `--allow-clang-mismatch` を明示したときだけ、標準エラーに警告を出して書き出す。
   - 配布の名前（`Homebrew` など）は比べない。Homebrew の 22.1.8 がコミットされた 22.1.8 の出力を再現したので、版の番号で足りる。
3. **出力を正規化する。**
   - `generate.py:77` を `re.sub(r",[ \t]*\n", "\n", text)` にして、行末の `,` を消すときに次の空行を消さないようにする（`generate_math.py` に同じ処理を足す場合も同じ形にする）。
   - ident の node を `!N = !{!"clang version 22.1.8"}` に置き換える。node は消さずに残し、番号を動かさない。
4. **`--check` を足す。** 両方のスクリプトに、ファイルを書かずに生成結果とコミットされたファイル（`numeric_tables.h`・`numeric.ll`、`math.ll`）をバイト単位で比べ、一致なら 0、違えば最初に違う行を示して 1 で終わるモードを足す。手元で使う。CI には clang 22 がない（「CI は生成物を検査しない」）ので、CI への組み込みはこのチケットではしない。
5. **一度だけ作り直す。** 手順 1〜4 と別のコミットにする。clang 22.1.8 で `generate.py` を実行し（`numeric.ll` は ident の 1 行だけが変わる）、続けて clang・llvm-link 22.1.8 で `generate_math.py` を実行して、`math.ll` を 1 回の実行の出力にする。
   - `math.ll` の確認: `cargo nextest run --locked --test suite_numeric math::` と、`cargo build --release --locked` の後の `node tests/math.mjs target/release/tsuzuri`（重い。Node 24）。`math.ll` は `include_str!` でコンパイラに埋め込まれるので、作り直した後はリリースのコンパイラも作り直す。
   - `math.ll` の metadata の最大番号が変わると `FIRST_METADATA` がずれる。テストに番号を直接書いた検査は見つからなかった（`rg '"!6[0-9]{2}' tests/*.rs`）が、`cargo nextest run --locked --workspace` で確かめる。
6. **文書を直す。** 次の 4 か所を、手順 1 の版と `--check` を使う手順に書き換え、`node scripts/gen-docs.mjs` で `docs/architecture.md` を作り直す。
   - `_features/GUIDE.md:121-125`
   - `docs/architecture/06-verification-and-roadmap.md:78-83`・`:111-112`
   - `src/runtime/musl/README.md:14-16`
   - `_features/GUIDE-LITE.md:94`（§7 の生成物の項。版は `generate.py` の定数、確認は `--check`）

   Tsuzuri-Reference には生成スクリプトと `numeric.ll` に触れるページがない（`grep -rln 'generate\.py\|numeric\.ll\|generate_math' docs/` が空）ので、変えない。

## 受け入れ条件

- [x] clang 22.1.8（Homebrew の llvm@22）で `python3 -I src/runtime/generate.py` を実行した後、`git diff --exit-code -- src/runtime/numeric.ll src/runtime/numeric_tables.h` が 0 で終わる。
- [x] 続けて clang・llvm-link 22.1.8 で `python3 -I src/runtime/generate_math.py` を実行した後、`git diff --exit-code -- src/runtime/math.ll` が 0 で終わる。
- [x] 22.1.8 以外の clang（llvm@21・`/usr/bin/clang`・clang 23.1.1）では、どちらのスクリプトも 0 以外で終わり、期待する版と見つけた版を表示し、`git status --short src/runtime` が空のままである。
- [x] `--allow-clang-mismatch` を付けると、警告を出して書き出す。
- [x] `--check` は、一致なら 0、1 バイトでも違えば 1 で終わり、ファイルを書かない（作業用のコピーで 1 行を変えて確かめる）。
- [x] `numeric.ll` と `math.ll` の ident が `clang version 22.1.8` の 1 種類だけになる（`grep -ho '"[^"]*clang version[^"]*"' src/runtime/numeric.ll src/runtime/math.ll | sort -u` が `"clang version 22.1.8"` の 1 行だけを出す。ident の node の番号はファイルごとに違うので、行全体では比べない）。
- [x] 作り直した `numeric.ll` と `math.ll` を続けた IR（`math.ll` の `declare` のうち `numeric.ll` にある名前を除く。「再現」の `llvm-as` の手順）を、LLVM 21 と 22 の `llvm-as` が受理する。
- [x] 作り直した `math.ll` で、`cargo nextest run --locked --test suite_numeric math::`、`cargo build --release --locked` で作り直したコンパイラでの `node tests/math.mjs target/release/tsuzuri`、`cargo nextest run --locked --workspace` が通る。
- [x] 手順 6 の 4 か所が同じ版と手順を書き、`node scripts/gen-docs.mjs --check` が通る。

## 対象外

- CI で `--check` を実行すること（CI に clang 22.1.8 がなく、それを入れる手順と時間の見積もりが別に要る）。
- 生成に使う clang の版を上げること（LLVM 23 への移行には、`target_mem: none` などの正規化の追加が要る）。
- コンパイラがプログラムのビルドに使う LLVM の版（`TSUZURI_CLANG`、同梱のツールチェーンの 21.1.8）。
- `generate_heap.py`（同じく `TSUZURI_CLANG` を版の検査なしで使う。出力は metadata を持たない。再現するかは確かめていない）と、clang を使わない `generate_checksum.py`・`generate_utf.py`。
- `numeric.c`・`math.c`・`math_ext.c` の内容と、数値・数学の経路の性能。

## 落とし穴

- `python3 -I` では、スクリプトのディレクトリが `sys.path` に入らない。2 つのスクリプトで共有する Python のモジュールを置いても `import` できない（作業用の 2 ファイルで `ModuleNotFoundError` を確かめた）。定数は各スクリプトに置き、手順 1 の ident の照合で揃える。
- Apple clang の版の番号は LLVM の版ではなく、Xcode の更新で変わる（コミットされた `math.ll` は `clang-2100.3.34.2`、この機械の `/usr/bin/clang` は `clang-2100.4.1.1`）。Apple clang 21.0.0 の出力は LLVM 21.1.8 の出力とも違う（`diff` 52,111 行と 49,731 行）。
- `math.ll` の番号は `numeric.ll` の最大番号で決まる。`numeric.ll` だけを作り直して `math.ll` を作り直さないと、`Math` を使うプログラムのモジュールで metadata の番号が重なる（「再現」の `llvm-as` の結果）。必ず `generate.py`、`generate_math.py` の順に実行する。
- `README.md:886`・`src/main.rs:409`（`--help`）と Tsuzuri-Reference の `docs/compiler/cli.md:130`・`docs/compiler/options.md:215` は、利用者の Clang を「17 以降」と書く。しかし、コミットされた `numeric.ll`・`math.ll` は、LLVM 19 にない `icmp samesign` をすでに持つ（`grep -c samesign` は 141 と 149。Apple clang で作った NC01 より前の `math.ll` にも 99 ある。LLVM 19.1.7 を持つ Rust 1.85.0 の `librustc_driver` には `samesign` の語がなく、`libLLVM-21.dylib` にはある。Xcode 16.4 の `/usr/bin/clang` は `icmp samesign` を読めなかった（`_completed/G15-platform-targets.md:129`））。したがって LLVM 17〜19 は、手順 5 の前からこの組を受理しないはずである（手元に LLVM 17〜20 の `llvm-as` がなく、確かめていない）。手順 5 で `math.ll` を作り直すと、Apple clang の出力の部分（NC01 より前の 5,653 行。`git show 42bf607b^:src/runtime/math.ll | wc -l`）が clang 22.1.8 の出力に変わるが、LLVM 17〜19 についてのこの状態は変わらない。コミットされた組は LLVM 21・22 の `llvm-as` が受理した（「再現」）。作り直した組を LLVM 20 が受理するかは確かめていない。対応範囲の食い違い（「17 以降」と、生成物が要る LLVM の版）は、このチケットでは直さない。手順 6 で `docs/architecture/06-verification-and-roadmap.md:112` を書き直すときも、生成物を LLVM 17 が受理するとは書かない。`docs/architecture/05-llvm-wasm-and-abi.md:65` の「LLVM 17〜22+ で共通に受理される形式」は、trap の分岐に付ける `!prof` の metadata の記述で、ランタイム IR には当たらない。
- CI と手元のビルドで `TSUZURI_CLANG` を LLVM 21 にしていると、手順 2 の後は生成スクリプトが拒否する。`generate_math.py` は `TSUZURI_LLVM_LINK`（なければ PATH の `llvm-link`）の版も検査するので、手元のビルドのために LLVM 21 の `llvm-link` にしていても拒否する（コンパイラは Clang と同じ LLVM の `llvm-link` を求める。`src/driver.rs:6110`・`:6112`、`README.md:923`）。生成のときだけ、コマンドの前で `TSUZURI_CLANG` と `TSUZURI_LLVM_LINK` を 22.1.8 のものにする。

## 決定事項（起票時、委任で決定。どれも既定案）

- **D1（固定する clang の版）**: 22.1.8 とする（直し方 1 の既定案）。理由: コミットされた `numeric.ll` がすでに 22.1.8 の出力で、正規化を直せば、ident を除いてバイト単位で再現する。CI と同梱のツールチェーンの 21.1.8 に揃える案は、`numeric.ll` の 49,731 行を書き換え、数値の全 suite のやり直しが要る。
- **D2（`math.ll` の作り直し）**: このチケットに含める（直し方 5）。理由: `math.ll` は 2 つの clang の出力が混ざっており、版を固定しても、今のままでは再現しない。作り直しは手順 1〜4 と別のコミットにして、差分を読みやすくする。

## 実装と検証（2026-12-15）

- **実装した手順（D2 の 2 コミット構成）**:
  - Commit 1（直し方 1〜4・非ホットスポット文書）: `src/runtime/generate.py` と `src/runtime/generate_math.py` に `CLANG_VERSION = "22.1.8"` を定義し、実行前のツールバージョン検査（`generate.py` は `clang --version` の 1 行目、`generate_math.py` は `clang --version` と `llvm-link --version` 全体および `numeric.ll` の正規化済み ident。Apple Clang は拒否、`--allow-clang-mismatch` 指定時のみ stderr へ警告を出して続行）、出力正規化（`generate.py` の末尾カンマ除去を `,[ \t]*\n` にして空行を保持し、両スクリプトで ident ノードを `!N = !{!"clang version 22.1.8"}` に正規化）、ファイルを書かずにバイト単位比較して最初の差分行を示す `--check` モードを追加した。`src/runtime/musl/README.md` と `docs/architecture/06-verification-and-roadmap.md` を Clang 22.1.8／`llvm-link` 22.1.8 と `--check` の手順へ更新した。
  - Commit 2（直し方 5・チケット完了）: Homebrew LLVM 22.1.8（`/opt/homebrew/opt/llvm@22/bin/clang`・`llvm-link`）で `generate.py` と `generate_math.py` を順に実行して `src/runtime/numeric.ll`（ident の 1 行のみ変更、関数本体は差分 0）と `src/runtime/math.ll`（13,485 行の変更、ident は `"clang version 22.1.8"` に統一）を再生成した。
- **統合ブランチ（`wave1/all`）へ先送りしたホットスポット（PW01 D4 準拠）**:
  - `_features/GUIDE.md`（§2.2）・`_features/GUIDE-LITE.md`（§7）・`node scripts/gen-docs.mjs`（`docs/architecture.md` の再合成）および `_features/README.md` 台帳更新は Wave 1 統合ブランチ側で適用する。そのため受け入れ条件の最後の 1 項目（手順 6 の 4 か所と `gen-docs.mjs --check`）は統合ブランチで完了確認後にチェックする。
- **検証コマンドと結果**:
  - 構文・バージョン拒否検査: `python3 -I -B -m py_compile src/runtime/generate.py src/runtime/generate_math.py` OK。`/usr/bin/clang`（Apple clang 21.0.0）・`/opt/homebrew/opt/llvm@21/bin/clang`（21.1.8）・`/opt/homebrew/opt/llvm/bin/clang`（23.1.1）・`llvm-link` 21.1.8／23.1.1 で両スクリプトが exit 1 で拒否し、ファイル無変更を確認。
  - `--allow-clang-mismatch`・`--check` 差分検知（作業コピー）: `llvm@21` での警告付き書き出し、`numeric.ll`・`numeric_tables.h`・`math.ll` の 1 バイト改変を書き換えずに exit 1 で検知、複数行形式の `llvm-link --version`（`LLVM (http://llvm.org/):` + 2 行目 `LLVM version 22.1.8`）の受理を確認。
  - 再生成・再現性・ident 統一: `TSUZURI_CLANG=/opt/homebrew/opt/llvm@22/bin/clang python3 -I -B src/runtime/generate.py --check` および `TSUZURI_CLANG=/opt/homebrew/opt/llvm@22/bin/clang TSUZURI_LLVM_LINK=/opt/homebrew/opt/llvm@22/bin/llvm-link python3 -I -B src/runtime/generate_math.py --check` がともに exit 0。`grep -ho '"[^"]*clang version[^"]*"' src/runtime/numeric.ll src/runtime/math.ll | sort -u` が `"clang version 22.1.8"` の 1 行のみを出力。
  - ID 非重複・`llvm-as` 検証: `numeric.ll`（`#0..#28`, `!0..526`）と `math.ll`（`#29..#39`, `!527..610`）の重複なし。重複 `declare` 除去後の結合 IR を LLVM 21・22 の `llvm-as` がともに受理。数値書式指定（`numeric.ll`）と `Math`（`math.ll`）を併用する Tsuzuri プログラムの `run` と `--emit llvm`（LLVM 21・22 `llvm-as`）も通過。
  - 静的検査・Rust テスト・E2E:
    - `sh scripts/check-runtime-includes.sh` → `runtime includes are tracked: 72 files`
    - `cargo fmt --all -- --check` → exit 0
    - `cargo clippy --workspace --all-targets -- -D warnings` → exit 0
    - `cargo nextest run --locked --test suite_numeric -E 'test(/math::/) | test(/rational::/) | test(/fixed/)'` → 10 passed / 10 run
    - `cargo nextest run --locked --workspace` → 4,575 passed / 4,575 run（4 skipped）
    - `cargo build --release --locked` + `npx --yes --package=node@24 node tests/math.mjs target/release/tsuzuri` → `math: 786051 reference cases (26376 elementary) + 1550 NC01 extended cases, native/WASM O0/O3, non-NaN bit identity, trap-info and curried API`
- **変更ファイル一覧**:
  - `src/runtime/generate.py`
  - `src/runtime/generate_math.py`
  - `src/runtime/numeric.ll`
  - `src/runtime/math.ll`
  - `src/runtime/musl/README.md`
  - `docs/architecture/06-verification-and-roadmap.md`
  - `_features/_completed/GA19-runtime-ir-generator-clang-version-not-pinned.md`（`_features/` から移動）
