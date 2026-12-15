# GA14: ベンチマーク文書が `--no-cache` のビルド時間を「初回」「コールド」と示し、`docs/benchmarks.md` の手書きのビルド比較表が `benchmarks/results.md` と食い違う

| 項目 | 内容 |
| --- | --- |
| ID | GA14 |
| 優先度 | P2（公開している性能の数値に、測った条件と違う名前が付いている。「初回」「コールド」と書いた Tsuzuri の値は `--no-cache` の経路の値である。手元の 2 回の計測では、既定の経路を空の cache から始めるビルド（ソースから作った `tsuzuri` とシステムの Clang）は、この経路の約 1.7〜2.1 倍（`-O0`）、約 1.5 倍（`-O3`）の時間がかかった。`docs/benchmarks.md:343` の Go との比較（「Go（594.1 ms）をも上回り」）もこの値に基づく。さらに同じ比較の値が 2 つの文書で違う。AGENTS.md は、計測を条件どおりに報告することを求める） |
| 規模 | S（`docs/benchmarks.md` の「ビルド速度」の節、`benchmarks/results.md` の §1・§6、`benchmarks/results.html` のビルド比較について、名前と注記を直し、手書きの表を揃える） |
| 依存 | – |
| 後続 | [PX05](../../_perfs/_completed/PX05-benchmark-cache-conditions-and-build-rebaseline.md)（弱い依存。同じレーンで GA14 の後に入る）, [PW00](../../_perfs/_completed/PW00-wave0-measurement-correction-and-rebaseline.md) |
| 関連 | [PX03](../../_perfs/_completed/PX03-build-benchmarks.md)（`--no-cache` のビルドを「B1 初回ビルド」と名付けたビルド比較）, [PB01](../../_perfs/_completed/PB01-prebuilt-runtime.md)（variant `build-runtime-cold`・`build-runtime-warm`）, [PB03](../../_perfs/_completed/PB03-llvm-handoff.md)（`--no-cache` は既定でない経路という記録）, [PB43](../../_perfs/_completed/PB43-embedded-ir-runtime-reachability-pruning-and-auto-thinlto-release.md)（埋め込んだランタイムの剪定）, [PB37](../../_perfs/_completed/PB37-default-fast-backend-bundle-and-adaptive-thinlto-buckets.md)（`docs/benchmarks.md:329` の「初回 `-O3 --lto thin`」の出典）, [docs/benchmarks.md](../../docs/benchmarks.md), [benchmarks/results.md](../../benchmarks/results.md), [benchmarks/results.html](../../benchmarks/results.html) |
| 親 | [PW00](../../_perfs/_completed/PW00-wave0-measurement-correction-and-rebaseline.md) |
| 状態 | done |
| 起票 | 2026-12-14（リリースビルド時間とバイナリサイズの調査で発見。HEAD `81f331fe`。値の出どころは手元の `target/perf/` と `git log -L` で調べた） |
| 承認 | 不要（文書の名前・注記・値の修正。コンパイラの動作と計測の手順は変えない） |
| 主な影響ファイル | `docs/benchmarks.md`, `benchmarks/results.md`, `benchmarks/results.html` |

## 現状

このチケットは性能改善計画（改訂 2）の Wave 0（親 [PW00](../../_perfs/_completed/PW00-wave0-measurement-correction-and-rebaseline.md)）が子チケットとして引き受ける（2026-12-15）。同じ Wave 0 の [PX05](../../_perfs/_completed/PX05-benchmark-cache-conditions-and-build-rebaseline.md)（ビルド時間の再基準化）と [PX06](../../_perfs/_completed/PX06-measurement-records-config-notes-and-ledger-summary.md)（計測の記録の是正）が、同じ公開文書（`docs/benchmarks.md`・`benchmarks/results.md`・`benchmarks/results.html`）を直し、PX05 はこのチケットと同じビルド時間の表を直すからである。順序は GA14 → PX05 → PX06 で、GA14 が名前・注記・手書きの表を直し、PX05 はその形の上で値と条件を差し替える（PX05 の弱い依存 `(GA14)` と D7）。依存は `–` のままなので、`node scripts/repo-kb.mjs train` の最初の計画で選ばれる。

### 計測の条件

- `benchmarks/run-build.mjs:86` は、variant `build`・`build-wasm`・`emit-llvm` の Tsuzuri のコマンドに `--no-cache` を付ける。`:439-441` は、Tsuzuri の cache を使わない variant を `TSUZURI_CACHE_DIR=""` で実行する。
- `--no-cache` は `options.build.cache` を偽にする（`src/main.rs:4180-4182`）。`src/driver.rs:4391-4401` の `runtime_objects` は `options.cache` が偽なら偽になる。このとき IR のランタイム（`numeric.ll` など）はモジュールに埋め込まれ、モジュールと一緒に剪定される（PB43）。native の C ランタイム（`runtime.c`）は、ビルドのたびに一時ディレクトリで object にコンパイルされ、cache には保存も再利用もされない（`src/driver.rs:6064-6087`）。`README.md:132` は、通常の native／wasm32 ビルドはランタイムの object を再利用し、`--no-cache` は同梱 object と cache のどちらも使わないと書く。PB03 の対応表（`_perfs/_completed/PB03-llvm-handoff.md:51`）は、`--no-cache` を「既定でない経路」、既定の経路を `build-runtime-{cold,warm}` と記録している。
- 利用者の最初のビルドは、既定の経路を空の cache で実行する。`run-build.mjs` はこれを variant `build-runtime-cold` として測れる（`:21-22`。`:448` が標本ごとに cache の root を消す）。しかし、`docs/benchmarks.md`・`benchmarks/results.md`・`benchmarks/results.html` には、`build-runtime`・`no-cache`・`TSUZURI_CACHE_DIR` の語が 1 つもない（`rg -c 'build-runtime|no-cache|TSUZURI_CACHE_DIR' docs/benchmarks.md benchmarks/results.md benchmarks/results.html` は 0 件）。つまり、この variant の値も、`build` の計測の条件も載っていない。
- 「初回」という名前は PX03 に由来する。`_perfs/_completed/PX03-build-benchmarks.md:147` は、「B1 初回ビルド」を `build`・`build-wasm`（すべて `--no-cache`）と定義した。`docs/benchmarks.md` も以前は「初回の組は両 cache を無効にし、warm と編集の組は専用の一時 cache を使います。」と説明していた（`git show 3fe7d852^:docs/benchmarks.md` の 2815 行）。この文は `3fe7d852`（#292、2026-12-11）の書き直しでなくなった。

### `--no-cache` の値を「初回」「コールド」と示す箇所

| 箇所 | 表示 | 値と出どころ |
| --- | --- | --- |
| `docs/benchmarks.md:333`・`:335` | 列名「初回デバッグ (`-O0`)」「初回リリース (`-O3`)」「初回 `-O0` ピーク RSS」 | 508.3 ms・1,305.8 ms・79.1 MiB（`run-build.mjs` の `build`） |
| `docs/benchmarks.md:343`・`:344` | 「Tsuzuri の初回 `-O0` ビルド（**508.3 ms**）は、…Go（594.1 ms）をも上回り」と、`-O3` の 1,305.8 ms | 同上 |
| `docs/benchmarks.md:322` | 「軽量 200 モジュール（`run-cache.mjs`）ではコールド 227.8 ms に対しウォーム **55.8 ms**」 | `benchmarks/run-cache.mjs:36` の `--no-cache` の実行（出力の名前は `uncached_median_ms`、`:43`） |
| `benchmarks/results.md:254`・`:256` | 列名「コールド `-O0`」「コールド `-O3`」「コールド `-O0` RSS」 | 325.9 ms・932.8 ms・56.0 MiB（`results.md:376` の再計測コマンドは `run-build.mjs`） |
| `benchmarks/results.md:264` | 「Tsuzuri はコールド `-O0`（**325.9 ms**、C 309.0 ms とほぼ同等）」 | 同上 |
| `benchmarks/results.html:943`・`:944`・`:948` | ビルド比較の選択肢「コールド -O0 (デバッグビルド ms)」「コールド -O3 (リリースビルド ms)」「初回 -O0 コンパイラ ピーク RSS (MiB)」（値は `:1276` の `cold_o0: 325.9, cold_o3: 932.8`） | 同上 |

同じ `--no-cache` の値を、条件を書かずに載せている箇所もある。

- `benchmarks/results.md:18` の `20モジュール -O0: 326 ms | -O3: 933 ms (-42% 短縮)` と、`:19` の `syn200 -O3: 1.86s (6.4x高速)`。
- `benchmarks/results.md:243-250`（§6.1 の「Native `-O0`」「Native `-O3`」「WASM」の列と、「従来の 11,883.8 ms から 1,862.6 ms」）。列の組は `run-build.mjs` の `VARIANTS`（`:13-15`）と同じである（値の run は確かめていない）。
- `benchmarks/results.html:940`・`:955`・`:1487`・`:1492`。
- `docs/benchmarks.md:314-318`。Native・WASM の値は、手元の `target/perf/v2026-12-build/build.jsonl`（2026-12-11T00:59Z、commit `05ef6205`、`dirty: false`）の `build`・`build-wasm` の中央値と一致し、その run が記録した引数には `--no-cache` がある。

次の箇所は、上の表に入れていない。`--no-cache` の値ではないか、`--no-cache` の値か確かめていないか、値がないからである。

- `benchmarks/algorithm/run.mjs:284-361` の Tsuzuri のビルドは既定の経路で、事前に温めた cache から `runtime`・`tools`・`frontend` を写した cache を使う（`makeColdProjectCache`）。`benchmarks/algorithm/README.md:8` と `benchmarks/results.html:1189`・`:2008`・`:2100` の「コールド」、`benchmarks/results.md:157` などのアルゴリズムのビルド時間の列は、この値である。
- `docs/benchmarks.md:329` の PB37 の「合成 20 モジュール初回 `-O3 --lto thin`」は、PB37 の記録（`_perfs/_completed/PB37-default-fast-backend-bundle-and-adaptive-thinlto-buckets.md:98`）に cache の条件が書かれていない（`--no-cache` かどうかは確かめていない）。
- `README.md` と Tsuzuri-Reference（`a9928cc`）の `docs/` には、合成 20 モジュールのビルド時間の値がない（`rg -n '508\.3|1,305\.8|325\.9|932\.8|512\.2|1,600\.7' README.md` と、Tsuzuri-Reference での同じ検索は、どちらも該当なし）。Tsuzuri-Reference で `rg -n 'コールドビルド|初回ビルド' docs/` が見つけるのは `docs/compiler/options.md:43` の 1 件だけで、`--lto thin` が初回ビルドを速くするという数値のない説明である。

### 手書きの表と `results.md` の食い違い

- `docs/benchmarks.md:331-344` は生成ブロック（`:35-89` の `benchmark-summary`、`:366-1505` の `perf-metrics`）の外にあり、手で書いている。`:312-318` の Tsuzuri 単体の表も同じである。
- 合成 20 モジュールの Tsuzuri の値（`-O0` / `-O3`、ms）の履歴:

  | コミット | `docs/benchmarks.md` | `benchmarks/results.md` | 値の出どころ |
  | --- | --- | --- | --- |
  | `3fe7d852`（#292、2026-12-11） | 534.6 / 1,218.9 | 534.6 / 1,218.9 | 手元の `target/perf/v2026-12-build-ref/build.jsonl`（2026-12-11T01:08Z、commit `05ef6205`）の中央値と一致する |
  | `c57d7f8a`（#293、2026-12-11） | 508.3 / 1,305.8 | 508.3 / 1,305.8 | 手元の `target/perf/v2026-12-go-build-ref/build.jsonl`（2026-12-11T13:03Z、commit `12276864`、`dirty: true`）の中央値と、ウォーム・編集の 3 列も含めて一致する。同じ run の `projects.json` が記録した引数は `build <project> -O0 --cpu generic --no-cache -o …` |
  | `979cfb27`（#311、2026-12-14） | 変更なし | 512.2 / 1,600.7 | 確かめていない（手元の `target/perf/` に該当する run がない） |
  | `c601456a`（バッチトレイン 23、2026-12-14） | 変更なし | 325.9 / 932.8 | 同上（`benchmarks/results.md:35` は、コンパイラを `59c13af5` の Release ビルドと書く） |

- 2 つの文書は、どちらも版を `tsuzuri 2026.12.10` と書く（`docs/benchmarks.md:9`・`:310`、`benchmarks/results.md:35`）。`docs/benchmarks.md:3` は `results.md` を最新スナップショットの一覧と呼ぶ。
- Tsuzuri 単体の表も食い違う。合成 200 モジュールの Native `-O3` は、`docs/benchmarks.md:317` が 6,958.1 ms、`benchmarks/results.md:246` が 1,862.6 ms である。`docs/benchmarks.md:312-318` は `3fe7d852` から変わっていない。
- 「-42%」（`benchmarks/results.md:18`・`:265`、`benchmarks/results.html:940`・`:1487`）には基準が書かれていない。932.8 / 1,600.7 = 0.583 なので、`979cfb27` の `results.md` の値からの減少と一致する。`docs/benchmarks.md` の 1,305.8 ms と比べれば -28.6% になる。
- `.github/instructions/benchmarks.instructions.md` は `docs/benchmarks.md` を対象（`applyTo`）に含める。しかし更新の規則は、`results.md`・`results.html` と `benchmarks/algorithm` の同期についてだけで、`docs/benchmarks.md` の手書きの表には触れていない。

### 再現

HEAD `81f331fe` で行った。`target/release/tsuzuri` は 17:41 に main から作ったもので、2026-12-14 17:00 以降のコミット（`2e197050`、`81f331fe`）は `src/` を変えていない。

```sh
S=target/scratch/GA14; mkdir -p $S
node -e 'import("./benchmarks/build/generate.mjs").then(m => m.writeProject(process.argv[1], 20))' $S/syn20
# run-build.mjs の build と同じ引数と環境
TSUZURI_TIME_PASSES=1 TSUZURI_CACHE_DIR= target/release/tsuzuri build $S/syn20 -O3 --cpu generic --no-cache -o $S/a
# build-runtime-cold と同じ（既定の経路、空の cache）
rm -rf $S/cache; TSUZURI_TIME_PASSES=1 TSUZURI_CACHE_DIR=$S/cache target/release/tsuzuri build $S/syn20 -O3 --cpu generic -o $S/b
```

結果を次の表に示す。環境は Apple M1 Max（10 コア）で、ほかのセッションと共有する機械である。`uptime` の 1 分平均は 16.7〜19.1 だった。各条件を 1 標本ずつ交互に、warm-up 1 回の後に 3 回実行した。値は壁時計の ms である。

| 最適化 | `--no-cache` | 既定の経路・空の cache | 中央値の比 |
| --- | --- | --- | --- |
| `-O0` | 354.1 / 434.6 / 425.2（中央値 425.2） | 767.7 / 1,028.0 / 871.7（中央値 871.7） | 2.05 |
| `-O3` | 1,015.1 / 972.4 / 1,138.7（中央値 1,015.1） | 1,533.4 / 1,397.7 / 1,740.3（中央値 1,533.4） | 1.51 |

レビューのときに、同じ手順（Node の `performance.now()` で `execFileSync` を計る。各条件を交互に、warm-up 1 回の後に 3 回）で測り直した。`uptime` の 1 分平均は 17.5〜19.3 だった。

| 最適化 | `--no-cache` | 既定の経路・空の cache | 中央値の比 |
| --- | --- | --- | --- |
| `-O0` | 505.1 / 435.2 / 331.6（中央値 435.2） | 838.3 / 755.0 / 611.2（中央値 755.0） | 1.73 |
| `-O3` | 946.9 / 936.0 / 1,152.1（中央値 946.9） | 1,279.6 / 1,463.3 / 1,465.2（中央値 1,463.3） | 1.55 |

比は負荷で動く。2 回の計測の範囲は、`-O0` で 1.73〜2.05、`-O3` で 1.51〜1.55 である。

- `TSUZURI_TIME_PASSES` の `cache` の段は、`--no-cache` では 0.016 ms 以下だった。空の cache では、`-O0` で 260〜413 ms、`-O3` で 300〜323 ms だった。`std-summary-record` の段は、空の cache の実行にだけ出た（各条件 1 回の確認）。レビューの `-O0` の 1 回では、合計 691.0 ms と 349.4 ms の差 341.6 ms のうち、`cache` の段が 260.3 ms だった。この段の中の内訳は確かめていない。
- 空の cache のビルドの後、cache には `runtime/` の object 2 個（60,872 B と 2,888 B）と、`/usr/bin/clang`（Apple clang 21.0.0）の `tools/` の記録ができていた。このバイナリはシステムの Clang を使うので、配布物の同梱 object を読まない。同梱 object を読むのは、同梱の Clang と配布物の root がある場合だけである（`src/runtime_cache.rs:302-325`）。同梱 object のある配布物での最初のビルドの時間は確かめていない。
- 2 つの経路で作った実行ファイルは、`-O0`（232,600 B）と `-O3`（87,688 B）のどちらでもバイト単位で同じだった（レビューのときに `shasum` で比べた）。合成 20 モジュールでは、2 つの経路は同じ成果物を作り、違うのはビルドの時間だけだった。

## 原因

- PX03 は `--no-cache` のビルドを「B1 初回ビルド」と名付けた。`docs/benchmarks.md` はその定義（両方の cache を無効にする）を書いていたが、`3fe7d852` でその説明が消え、「初回」「コールド」の名前だけが残った。定義がなければ、「初回」「コールド」は利用者の最初のビルド（既定の経路、空の cache）と読める。
- `docs/benchmarks.md` の「ビルド速度」の節と `benchmarks/results.md` §6 は、同じ値を手で 2 か所に書いている。`979cfb27` と `c601456a` のスナップショットの更新は `results.md`・`results.html` だけを変えた。規則（`.github/instructions/benchmarks.instructions.md`）も、`docs/benchmarks.md` の手書きの表を同期の対象に挙げていない。

## 直し方

1. `--no-cache` の値の名前を、測ったものに直す。
   - 既定案: 多言語の表（`docs/benchmarks.md:333`、`benchmarks/results.md:254`）の列名から「初回」「コールド」を外し、「`-O0` ビルド」「`-O3` ビルド」「`-O0` ピーク RSS」とする。Tsuzuri の行名は「Tsuzuri（`--no-cache`）」にする。表の直後には、各行で前の生成物をどう消したかを書く（`benchmarks/run-build.mjs:109-121` の `resetReference`。C・C++ は `.o`・`.d`・`app`、Rust は `target/`、Go は `GOCACHE`（「`GOCACHE` 完全コールド」の行。「標準 `std` キャッシュ済」の行は `run-build.mjs` の `build` が作る値ではなく、手順も確かめていないので、消し方を書かない。対象外）、Tsuzuri は `--no-cache` と `TSUZURI_CACHE_DIR=`）。理由: この表は Go の条件を行名に書いている（「標準 `std` キャッシュ済」「`GOCACHE` 完全コールド」）。Tsuzuri の条件も行名に書けば同じ形になり、列を分けなくて済む。
   - 本文の表現も同じく直す。対象は、「初回 `-O0` ビルド」（`docs/benchmarks.md:343`）、「コールド `-O0`」（`benchmarks/results.md:264`）、`run-cache.mjs` の値の「コールド 227.8 ms」（`docs/benchmarks.md:322`）で、どれも `--no-cache` の値と書く。
   - `benchmarks/results.html` では、選択肢（`:943`・`:944`・`:948`）、Tsuzuri の名前（`:1276` の `label`）、注記（`:940`・`:1487`・`:1492`）を同じ名前にする。データのキー（`cold_o0`・`cold_o3`）は画面に出ないので、変えなくてよい。
   - `docs/benchmarks.md:329` の PB37 の「初回 `-O3 --lto thin`」については、PB37 の計測が `--no-cache` だったかを確かめ、そうなら同じく直す。確かめられなければ「初回」を外し、PB37 の記録の値だとだけ書く。
2. 計測の条件を、節ごとに 1 回書く。場所は、`docs/benchmarks.md` の「ビルド速度」（`:302-308` のコマンドの後）と、`benchmarks/results.md` §6 の冒頭である。書く内容は次の 3 点。
   - `run-build.mjs` の `build`・`build-wasm` は、`--no-cache` と `TSUZURI_CACHE_DIR=` で測る。
   - この経路は既定でない。IR のランタイム（`numeric.ll` など）をモジュールに埋め込み、モジュールと一緒に剪定する。native の C ランタイム（`runtime.c`）は、ビルドのたびに一時的な object にコンパイルする。どちらも cache には保存せず、再利用もしない。
   - 既定の経路を空の cache から始めるビルドより速い。起票時の計測（合成 20 モジュール、ソースから作った `tsuzuri` とシステムの Clang）では、既定の経路は約 1.7〜2.1 倍（`-O0`）、約 1.5 倍（`-O3`）かかり、差の大半は `TSUZURI_TIME_PASSES` の `cache` の段だった。文書には、この倍率ではなく、どちらの経路の値かと、どの条件（ソースから作った `tsuzuri` とシステムの Clang。同梱 object は読まない）での計測かを書けばよい。

   この注記があれば、§6.1 の Native・WASM の列、`results.md:19`・`:250`、`results.html:955` の値も条件が分かる。
3. 手書きの表を `results.md` と揃える。
   - 既定案: `docs/benchmarks.md` の「ビルド速度」の節から、2 つの表（`:312-318`、`:331-341`）と、その値を述べる段落・箇条書き（`:310`、`:320-323`、`:343-344`）を除き、`benchmarks/results.md` §6.1・§6.2 へのリンクに置き換える。計測のコマンド（`:302-308`）と手順 2 の説明は残す。PB35〜PB39 の改善の記録（`:324-329`）は、手順 1 の直しをしたうえで残す。理由: `docs/benchmarks.md:3` が `results.md` を最新スナップショットの一覧と呼んでいる。また、手で書いた 2 つの写しは 3 日で 2 回ずれた（`c57d7f8a` → `979cfb27` → `c601456a`）。どちらの値も、検査（テスト・`gen-docs`）は読まない。
   - 代わりの案: `results.md` の値を写し、`.github/instructions/benchmarks.instructions.md` の同期の対象に、`docs/benchmarks.md` の「ビルド速度」の表を足す。
4. 「-42%」と、合成 200 モジュール `-O3` の「6.4x高速」（`results.md:19`）・「6.38 倍高速・-84.3%」（`results.md:250`。`results.html:955` は「6.38× 高速・-84.3%」）は削る（既定案）。理由: 基準の 1,600.7 ms と 11,883.8 ms は、PB43 の記録が起票時の現状として挙げる `-O3` の値である（`_perfs/_completed/PB43-embedded-ir-runtime-reachability-pruning-and-auto-thinlto-release.md:13`・`:15`。2 つの値を載せた `979cfb27` の `results.md` §2 は、コンパイラを `658dafb6` と書く）。932.8 ms・1,862.6 ms（`59c13af5`）とは別の run の値で、どちらの run も手元の `target/perf/` に残っていない。11,883.8 ms は、`docs/benchmarks.md:317` の同じ欄の 6,958.1 ms とも違う。比較を残すなら、基準の値と、それが PB43 の起票時（コンパイラ `658dafb6`）の値であることを同じ文に書く。

## 受け入れ条件

- [x] `rg -n '初回|コールド|cold' docs/benchmarks.md benchmarks/results.md benchmarks/results.html` の結果について、表示する文字列（本文、表の列名と行名、`results.html` の選択肢・注記・軸）のどれも、`--no-cache` で測った Tsuzuri の値を指していない。ここで `--no-cache` の値とは、`run-build.mjs` の `build`・`build-wasm` と `run-cache.mjs` の `uncached` を指す。`benchmarks/algorithm` の値と他言語の行は除く。
- [x] `docs/benchmarks.md` の「ビルド速度」と `benchmarks/results.md` §6 に、次の 2 点が書いてある。
  - `build`・`build-wasm` の値は、`--no-cache`（`TSUZURI_CACHE_DIR=`）の経路で測ったものである。
  - この経路は、既定の経路を空の cache から始めるビルドより速い。あわせて、それがどの条件（ソースから作った `tsuzuri` とシステムの Clang。同梱 object は読まない）での計測かが書いてある。
- [x] 合成 20 モジュールの表と Tsuzuri 単体の表の Tsuzuri の値が、`docs/benchmarks.md` と `benchmarks/results.md` で一致する。または、`docs/benchmarks.md` がこれらの値を持たず、`results.md` §6 へリンクしている。
- [x] 「-42%」と、合成 200 モジュール `-O3` の「6.4x」「6.38 倍」「6.38×」を残す場合は、基準の値（1,600.7 ms・11,883.8 ms）と、それが PB43 の起票時（コンパイラ `658dafb6`）の値であることが同じ文にある。
- [x] `benchmarks/results.html` をブラウザーで開くと、ビルド比較の 6 つの選択肢と、`-O0`・`-O3` の散布図が表示される（コンソールに JavaScript のエラーが出ない）。
- [x] `node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs`、`node scripts/check-pr-ready.mjs` が通る。

## 対象外

- 計測の手順の変更（既定の経路を空の cache から始める `build-runtime-cold` の値を計測して載せること、ツールチェーンを温めた行の追加、事前の温め、`build-runtime-warm` の定義の見直し）。これは [PX05](../../_perfs/_completed/PX05-benchmark-cache-conditions-and-build-rebaseline.md)（Wave 0。このチケットの後に入る）が扱う（完全コールドの `build-runtime-cold` の値の公開と、std・ランタイムを温めた系列 `build-std-warm` の新設。`build-runtime-warm` の定義は変えない。PX05 の D3）。
- `benchmarks/algorithm` の「コールド」の名前と手順（既定の経路で、温めた cache から `runtime`・`tools`・`frontend` を写す）。
- Go の「標準 `std` キャッシュ済」の行の出典。`run-build.mjs` の Go の `build` は標本ごとに `GOCACHE` を消す（`:114-116`）ので、この行の値（`docs/benchmarks.md:337` の 594.1 ms、`benchmarks/results.md:258` の 616.9 ms）を作らない。`v2026-12-go-build-ref` の Go の `build` は 4,253.2 / 4,889.5 ms で、「`GOCACHE` 完全コールド」の行と一致する。「標準 `std` キャッシュ済」の値がどの手順で測られたかは確かめていない。
- `--no-cache` の動作と、既定の経路の最初のビルドの速さ（コンパイラの変更）。
- 完了済みのチケット（`_perfs/_completed/`）と台帳（`_perfs/README.md`）にある過去の記録。

## 落とし穴

- `docs/benchmarks.md` は共有の合成ホットスポットである（AGENTS.md の G70）。バッチトレインの並列のレーンでは編集せず、統合したブランチか単独の PR で直す。
- 直すのは生成ブロックの外の手書きの部分である。生成ブロック（`:35-89`、`:366-1505`）の中は `node scripts/gen-docs.mjs` が作るので、手で直さない。
- `benchmarks/results.html` の値と名前は JavaScript の中にあり、テストも `scripts/` も読まない（`rg -l 'results\.html|results\.md|cold_o0' tests scripts` は 0 件）。表示はブラウザーで確かめる。
- 既定の経路の最初のビルドの時間は、Clang の出所で変わりうる。ソースから作った `tsuzuri` とシステムの Clang では、ランタイムの object をコンパイルする。同梱の Clang と配布物の `share/runtime/manifest.json` があれば、同梱 object を読む（`src/runtime_cache.rs:302-325`）。手順 2 の注記で 2 つの経路の違いに触れるときは、どちらの条件の計測かも書く。
- 共有の機械で測るときは `uptime` を記録する。この起票の計測は 1 分平均の負荷 16.7〜19.1 と 17.5〜19.3 で行った。比（`-O0` で 1.73〜2.05、`-O3` で 1.51〜1.55）は、同じ時間帯に交互に測った値どうしでだけ求めた。負荷で比が動くので、文書に倍率を書くなら、負荷と標本の数も書く。

## 決定事項（起票時、委任で決定。どれも既定案）

- **D1（手書きの表の扱い）**: 既定案は、`docs/benchmarks.md` の手書きの 2 つの表を `benchmarks/results.md` §6 へのリンクに置き換える案とする（直し方 3）。理由: 同じ値の手書きの写しが 3 日で 2 回ずれ、どの検査も値を読まない。値を写して同期の規則を足す案は、代わりの案として残す。
- **D2（既定の経路の最初のビルドの値）**: 下書きにあった任意の手順「`build-runtime-cold` を計測して載せる」は、このチケットから外した。理由: このチケットは名前・注記・値の食い違いを直すもので、新しい計測の行を足すことは、計測の手順の見直し（[PX05](../../_perfs/_completed/PX05-benchmark-cache-conditions-and-build-rebaseline.md)。Wave 0 で、このチケットの後に入る）で扱う。

## 実装と検証（2026-12-15）

- `docs/benchmarks.md`（生成ブロック外の手書き部分）: 「ビルド速度」節に `--no-cache`（`TSUZURI_CACHE_DIR=`）経路の定義と、ソースビルドの `tsuzuri`＋システム Clang（同梱オブジェクト不使用）では既定経路の空キャッシュ開始（`build-runtime-cold`）より高速である旨の注記を追加した。D1 の既定案に従い、2 つの手書きの表および対応する段落・箇条書きを `benchmarks/results.md` §6.1・§6.2 へのリンクへ置き換え、PB37 の記録から未確認の「初回」を外した。
- `benchmarks/results.md`: §1 スコアカードおよび §6.1・§6.2 で `--no-cache` 経路を明示し、基準不明の「-42%」「6.4x」「6.38 倍・-84.3%」を削除した。§6 冒頭に計測条件の注記を追加し、§6.2 の列名を「`-O0` ビルド」「`-O3` ビルド」「`-O0` ピーク RSS」、Tsuzuri 行名を「Tsuzuri（`--no-cache`）」に改め、表直後に各行の前回生成物削除条件（`run-build.mjs` の `resetReference`）を記載した。
- `benchmarks/results.html`: ビルド比較の選択肢・`BUILD_DATA` の Tsuzuri ラベル・トレードオフ散布図（`-O0` / `-O3`）のラベルと注記・大規模ビルド注記ボックスから「初回」「コールド」「-42%」「6.38×・-84.3%」を外し、`--no-cache` 条件を明記した。
- 検証: `node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs`、`node scripts/check-links.mjs --into docs/benchmarks.md --into benchmarks/results.md`、移動後チケットの相対リンク検査、`benchmarks/results.html` `<script>` の構文・描画検証（6 選択肢および `-O0`/`-O3` 散布図）、受け入れ条件の `rg` 検査を通過した。
