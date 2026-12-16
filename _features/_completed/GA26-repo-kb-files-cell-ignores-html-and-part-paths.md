# GA26: `repo-kb` が「主な影響ファイル」の `.html`・`.part` などのパスを読まず、`benchmarks/results.html` や `std/tensor/*.part` を変えるチケットがレーンの計算と `files` の照会から漏れる

| 項目 | 内容 |
| --- | --- |
| ID | GA26 |
| 分類 | 不具合（開発用ツール `repo-kb` の、チケットの表の解析の漏れ） |
| 優先度 | P3（製品・言語・生成物・CI の合否は変わらない。漏れるのは開発用の索引と `repo-kb train` の入力だけで、起票時の計画（Wave 0〜3）のレーンは変わらない（漏れたファイルを持つチケットが、ほかのファイルも共有しているため。「現状」）。ただし `.html`・`.part` などのファイルだけを共有する 2 つのチケットは別々の並列のレーンに入り、マージで衝突しうる。`node scripts/repo-kb.mjs files benchmarks/results.html` は、このファイルを変える 7 つのチケットを 1 つも返さない） |
| 規模 | S（`scripts/repo-kb/repo.mjs` の `expandCell` の正規表現 1 つと条件 1 つ、`tests/repo_kb.mjs` のテスト 2 つ） |
| 依存 | – |
| 後続 | – |
| 関連 | [G32](G32-repo-kb-and-ticket-brief.md)（`repo-kb` と影響ファイルのセルの規則。決定表 T3b が拡張子の一覧を決めた）, [G70](G70-batch-train-workflow-and-ci-sharding.md)（`repo-kb train` のレーンの計算）, [PX05](../../_perfs/_completed/PX05-benchmark-cache-conditions-and-build-rebaseline.md)・[PX06](../../_perfs/_completed/PX06-measurement-records-config-notes-and-ledger-summary.md)・[GA14](GA14-benchmark-docs-label-no-cache-builds-as-first-builds.md)・[GA16](GA16-macos-bundled-toolchain-executables-keep-extra-data-page.md)（`benchmarks/results.html` を挙げる）, [GA20](GA20-tensorio-docs-use-pre-ks05-open-mmap-names.md)（`std/tensor/01-types-and-views.part` と `tests/objc_blocks_host.m` を挙げる）, [PR52](../../_perfs/_completed/PR52-three-stage-array-pipeline-fusion.md)（`benchmarks/apps/reference.go`・`reference.zig` を挙げる）, [PW00](../../_perfs/_completed/PW00-wave0-measurement-correction-and-rebaseline.md)（このチケットを含めてよい Wave 0 のトレイン） |
| 親 | なし（Wave の外。Wave 0 のトレインに含めてよい） |
| 状態 | done |
| 起票 | 2026-12-15（性能改善計画（改訂 2）の起票中の検証で見つけた既存の問題。HEAD `c4c1db8e`） |
| 承認 | 不要（開発用のツールの解析の修正。製品・言語・生成物・CI の合否は変えない） |
| 影響 | `repo-kb` は、チケットの「主な影響ファイル」のバッククォートのトークンを `expandCell` で展開し、`train` のレーン（ファイルを共有するチケットを同じレーンに置く）、CI のラベルの推定、`files <path>` の照会、`ticket`・`brief` のファイルの一覧に使う。拡張子が一覧にないパスは、警告なしに捨てられる。起票時は、未完了のチケットでは `benchmarks/results.html`（GA14・GA16・PX05・PX06・PW01・PW02・PW03）、`std/tensor/01-types-and-views.part`・`tests/objc_blocks_host.m`（GA20）、`benchmarks/apps/reference.go`・`reference.zig`（PR52）が漏れ、完了したチケットを含めると 38 チケットの 43 個のパスが漏れる |
| 手本にする既存実装 | 同じ関数の glob の分岐（`scripts/repo-kb/repo.mjs:55-59`。拡張子を見ずに一覧のファイルへ展開するので、`std/tensor/*.part` は今も展開される）。テストの形は `tests/repo_kb.mjs:165-172`（`files_cell_forms`） |
| 主な影響ファイル | `scripts/repo-kb/repo.mjs`, `tests/repo_kb.mjs` |
| 再現 | 「現状」の「再現」を参照 |

Wave の外のチケットで、親はない。Wave 0 のトレイン（親 [PW00](../../_perfs/_completed/PW00-wave0-measurement-correction-and-rebaseline.md)）に含めてよい。影響ファイルが Wave 0 の子チケットと重ならないので、`node scripts/repo-kb.mjs train` はほかのチケットとつながない（`--lanes 4` の計画では、ファイルを共有しない PR47 と同じレーンに、PR47 の前に並ぶ。PW00 の設計）。入れれば Wave 1 以降のレーンの計算と `files` の照会が正しくなる。入れなくても、起票時の計画のレーンは変わらない（「修正の確かめ」）。

## 現状

起票時の調査（2026-12-15、HEAD `c4c1db8e`。チケットは性能改善計画（改訂 2）の起票中の作業ツリーのもの。Node.js 20.19.6）。

### `expandCell` の規則

- `parseFilesCell`（`scripts/repo-kb/tickets.mjs:56-62`）は、表の「主な影響ファイル」の行のバッククォートのトークンを 1 つずつ `expandCell`（`scripts/repo-kb/repo.mjs:49-65`）に渡す。
- `expandCell` は、`/` を含むトークンを、`:50` の正規表現 `^[A-Za-z0-9_./-]+\.(?:rs|mjs|md|toml|json|jsonl|yml|yaml|tz|tt|tc|ll|c|h|sh|py|ts|mts|cs|cpp|txt|lock|spvasm|js)$` に合うときだけファイルとして返す（`:61-62`）。`/` のないトークンは `Cargo.toml`・`Cargo.lock`・`README.md`・`AGENTS.md`・`LICENSE` だけを受ける。どれにも当たらないトークンは空の配列になり、警告も出ない。
- glob（`*` と `/` を含む。`:55-59`）は拡張子を見ないので、`std/tensor/*.part` は今も 7 つのファイルに展開される。1 つの `.part` のパスを書くと拾われない。
- 拡張子の一覧は、G32 の決定表 T3b（G32 の起票時の 115 チケットのトークンの調査）で決めた。その後、チケットは `.html`・`.part`・`.m` などのファイルも挙げるようになった。
- リポジトリが追跡するファイル（最上位を除く）の拡張子は 46 種類で、そのうち 24 種類（`csproj`・`dot`・`expected`・`gitignore`・`go`・`hpp`・`html`・`ico`・`m`・`manifest`・`mmd`・`mod`・`natvis`・`part`・`plist`・`png`・`rc`・`res`・`svg`・`swift`・`tmpl`・`vscodeignore`・`winmd`・`zig`）が一覧にない（`git ls-files` で数えた）。
- 同じ `expandCell` は、本文の言及（`scripts/repo-kb/decisions.mjs:21-25` の `mentions`。実在するファイルだけを数える）と責務表（`scripts/repo-kb/modules.mjs:22`）にも使われる。

### 漏れているパス

リポジトリの全チケット（完了を含む）の「主な影響ファイル」を走査した。漏れるのは、拡張子が一覧にない次のパスである。

| 拡張子・名前 | 漏れるパス（チケット） |
| --- | --- |
| `.html` | `benchmarks/results.html`（GA14・GA16・PX05・PX06・PW01・PW02・PW03） |
| `.part` | `std/tensor/01-types-and-views.part`（GA20） |
| `.m` | `tests/objc_blocks_host.m`（GA20・M04）、ほかに M01〜M05・M12・M23 の Objective-C のホスト（`tests/objc_classes_host.m` など） |
| `.go`・`.zig` | `benchmarks/apps/reference.go`（PR52）、`benchmarks/apps/reference.zig`（PR52・PX02） |
| `.tmpl` | `guide/AGENTS.md.tmpl`・`guide/llms.txt.tmpl`（G21・G81・KS01・KS06・NC20・NL04） |
| `.natvis` | `src/runtime/tsuzuri.natvis`（C12・PM15・PM16・PM18・PM19） |
| `.swift` | `tests/host_bindings_test.swift`（M11） |
| `/` のない最上位のファイル | `.gitignore`（D07・F11・F13・G01・G04・PX01・TZ09・W08）、`.gitattributes`（W10） |

- 合計は 38 チケットの 43 個のパスである。
- 置き換えの印を含むパス（G23 の `src/explain/<kind>.md`）と、記号（`Checker::name`）やコマンド（`node scripts/gen-tensor-operators.mjs`）は、文字の集合 `[A-Za-z0-9_./-]` の外なので、今も修正の後も読まない。

### 影響

- `node scripts/repo-kb.mjs files benchmarks/results.html` は `tickets: (none)` を返す。本文の言及も拾わないので、このファイルを変えるチケットが 1 つも見つからない。修正した写し（「修正の確かめ」）では、GA14・GA16・PW01・PW02・PW03・PX05・PX06 が `cell`、PW00・PB49 とこのチケットが `mention` になった。`files std/tensor/01-types-and-views.part` は、今は KS02・KS05（glob で挙げた完了したチケット）だけを返し、修正した写しでは GA20 も `cell`（このチケットは `mention`）で返した。
- `repo-kb train` のレーン: `ticketCodeFiles`（`scripts/repo-kb/train.mjs:147-155`）は展開の結果だけを使う。漏れたファイルだけを共有する 2 つのチケットは、別々のレーンに入って並列に実装され、マージで衝突する。起票時の計画では、GA14・PX05・PX06 は `benchmarks/results.md` も共有し、GA20 は `std/Tensor.tz`（生成物）と `README.md` も挙げ、PR52 は `benchmarks/apps/` のほかのファイルも挙げるので、レーンは変わらない。
- CI のラベル: `ciLabelsForFiles`（`scripts/repo-kb/train.mjs:117-136`）は `src/runtime/` に `ci:full`、`tests/*objc*.*` に `ci:targets` を付ける。`src/runtime/tsuzuri.natvis` や Objective-C のホストの `.m` だけを挙げるチケットには、そのラベルが付かない。起票時の未完了のチケットでは、同じチケットのほかのファイルで同じラベルが付くので、差は出ない。

### 修正の確かめ（起票時）

`scripts/repo-kb/` を `target/scratch/` に写し、`:50` の拡張子の部分を `[A-Za-z0-9]+` にし、`/` のない追跡しているファイルの名前を受けるようにした写しで、次を確かめた。写しは確かめた後に消した。

- 全チケットの「主な影響ファイル」の展開: 今の規則との差は、上の表の 43 個のパスが加わることだけだった。拡張子の一覧に 18 種類（`html`・`part`・`m`・`go`・`zig`・`swift`・`natvis`・`tmpl` など）と最上位の 3 つの名前を足した別の写しとも、差はなかった。`collect` の警告（責務表の存在しないパスなど）は、どれも 0 件だった。
- 性能改善計画（改訂 2）の Wave 0〜3 の `planTrain` の模擬（各 Wave の前の Wave を `done` とみなし、Wave の外の GA25・GA26 を `done` とみなす。展開の結果が同じなので、一覧を広げた写しで走らせた）: どの Wave でも、今の規則とレーンの構成と順序は同じで、レーンのファイルの一覧に漏れていたファイルが加わるだけだった。

### 再現

```sh
cd /path/to/Tsuzuri
node --input-type=module -e "
import { expandCell, listFiles } from './scripts/repo-kb/repo.mjs';
const files = listFiles(process.cwd()); const ctx = { files, fileSet: new Set(files) };
for (const t of ['benchmarks/results.html', 'std/tensor/01-types-and-views.part', 'std/tensor/*.part', 'tests/objc_blocks_host.m', '.gitignore', 'benchmarks/results.md'])
    console.log(t, JSON.stringify(expandCell(t, ctx).slice(0, 2)));
"
# benchmarks/results.html []、std/tensor/01-types-and-views.part []、tests/objc_blocks_host.m []、.gitignore []
# std/tensor/*.part と benchmarks/results.md だけが展開される
node --input-type=module -e "
import { listFiles } from './scripts/repo-kb/repo.mjs';
import { parseTicket } from './scripts/repo-kb/tickets.mjs';
const root = process.cwd(); const files = listFiles(root);
const ids = new Set(files.map(p => /^(?:_features|_perfs)\/(?:_completed\/)?([A-Z]{1,2}[0-9]{2})-/.exec(p)?.[1]).filter(Boolean));
const ctx = { root, files, fileSet: new Set(files), ticketIds: ids, decisionIds: new Set(), warnings: [] };
for (const p of ['_perfs/PX05-benchmark-cache-conditions-and-build-rebaseline.md', '_features/GA20-tensorio-docs-use-pre-ks05-open-mmap-names.md']) {
    const t = parseTicket(ctx, p, false);
    console.log(t.id, t.files.map(f => f.path).filter(f => /\.(html|part|m)\$/.test(f)));
}
"
# PX05 []、GA20 []（PX05 は benchmarks/results.html を、GA20 は .part と .m のパスを挙げている）
```

## 原因

- 拡張子の一覧（G32 の決定表 T3b）は、G32 の起票時のチケットのトークンから作った閉じた一覧で、新しい種類のファイルを挙げるチケットが増えても更新されなかった。
- 一覧にないトークンは、記号（`Checker::name` など）と同じく黙って捨てられ、`repo-kb build` も `verify` も警告しない。チケットを書く側からは、パスが読まれたかが見えない。

## 進め方

1. **変更**: `scripts/repo-kb/repo.mjs`（`expandCell`）。**内容**:
   - `/` を含むトークンは、文字の集合 `[A-Za-z0-9_./-]` と末尾の `.<拡張子>`（`[A-Za-z0-9]+`）だけで判定する。`:50` の正規表現を `^[A-Za-z0-9_./-]+\.[A-Za-z0-9]+$` にする（D1）。文字の集合と `/` の条件は変えないので、`Checker::name`・`src/check.rs:12`・`Array.fold` は今と同じく記号のままである。
   - `/` のないトークンは、今の 5 つの名前に加えて、一覧（`listFiles`。追跡しているファイルと、無視されていない未追跡のファイル）にある最上位のファイルの名前（`ctx.fileSet.has(token)`。`.gitignore`・`.gitattributes`・`.ignore`）を受ける（D2）。
   - glob・brace・ディレクトリの分岐は変えない。
2. **変更**: `tests/repo_kb.mjs`。**内容**: テストを 2 つ足す（D4）。
   - `files_cell_accepts_any_extension`: mini の文脈（`fileSet` に `.gitignore` を足した写し）で、`parseFilesCell` が `benchmarks/results.html`・`std/tensor/01-types-and-views.part`・`tests/objc_blocks_host.m`・`guide/AGENTS.md.tmpl`・`src/runtime/tsuzuri.natvis`・`benchmarks/apps/reference.zig`・`.gitignore` をファイルとして返し（`.gitignore` だけが `exists` 真）、`check.rs`（`/` のない、最上位にない名前）・`Array.fold`・`Checker::name`・`src/check.rs:12` を返さないこと。
   - `every_tracked_path_can_be_named_in_a_files_cell`: リポジトリの `listFiles(root)` のうち、文字の集合 `[A-Za-z0-9_./-]` に収まり、basename が `/\.[A-Za-z0-9]+$/` に合うか最上位にあるパス（拡張子の定義は進め方 1 の正規表現と同じ）を `expandCell` に渡すと、そのパス 1 件が `exists` 真で返ること（起票時に除かれるのは、拡張子のない `src/runtime/musl/COPYRIGHT` と、`%` を含む `tests/golden/kg/polymorphism/brief/L2/` の 4 ファイル）。
3. **確認**:
   - `node tests/repo_kb.mjs`、`node scripts/repo-kb.mjs build`（警告なし）、`node scripts/repo-kb.mjs verify`、`node scripts/check-guide-lite.mjs`。
   - `node scripts/repo-kb.mjs files benchmarks/results.html`（`benchmarks/results.html` を挙げる未完了のチケットが `cell` で出る）と `node scripts/repo-kb.mjs files std/tensor/01-types-and-views.part`（GA20 が `cell` で出る）。
   - `node scripts/repo-kb.mjs train --limit 30 --lanes 8` を修正の前後で比べ、レーンの構成が同じであること。違う場合は、加わったファイルでつながったチケットを PR の説明に書く。
   - PR の前に `node scripts/check-pr-ready.mjs`（`tests/repo_kb.mjs` と `repo-kb` の検査を選ぶ）。CI では `.github/workflows/repo-kb.yml`（PR ごと、Node 20・24）が `node tests/repo_kb.mjs` と `build`・`verify` を走らせる。
4. **文書**: 言語仕様・設計文書・Tsuzuri-Reference は変えない。`docs/architecture/06-verification-and-roadmap.md` の G32 の節は、影響ファイルのセルの規則を書いていない。完了した G32 の決定表 T3b は履歴として変えず、このチケットの D1・D2 を新しい規則の記録にする。

## 受け入れ条件

- [x] `expandCell` が、`/` を含み文字の集合に収まる、拡張子のあるトークンを拡張子によらずファイルとして返し、`/` のないトークンは今の 5 つの名前と、一覧（`listFiles`）にある最上位のファイルの名前だけを受ける。
- [x] 「進め方」の 2 のテスト 2 つが通り、既存の `files_cell_forms` も変えずに通る。
- [x] `node scripts/repo-kb.mjs build` が警告なしで終わり、`verify` が通る。
- [x] `files benchmarks/results.html` が、このファイルを挙げる未完了のチケットを `cell` で返し、`files std/tensor/01-types-and-views.part` が GA20 を `cell` で返す（GA20 が完了していれば `_completed/` のもの）。
- [x] `train --limit 30 --lanes 8` のレーンの構成が修正の前後で同じか、違いが PR の説明に書いてある。

## 対象外

- `/` のない、最上位にない名前（`check.rs`）を、一覧の basename から探すこと。どのディレクトリのファイルかが決まらない。
- 文字の集合の外のパス（`%` を含む golden のファイル、置き換えの印を含む `src/explain/<kind>.md`）。
- 拡張子のない、最上位にないファイル（`src/runtime/musl/COPYRIGHT`）。
- 「主な影響ファイル」に読めないトークンがあることを警告する検査。記号やコマンドも同じセルに書かれるので、パスの書き誤りと区別できない。
- 既存のチケットの「主な影響ファイル」の書き直し。規則を直せば、今の書き方のまま読まれる。

## 落とし穴

- **文字の集合を広げない。** `:`・空白・`<`・`#` を含むトークンを受けると、`src/check.rs:12` の行番号の参照、コマンド、置き換えの印が、存在しないパスとしてセルに入り、`train` のレーンを誤ってつなぐ。
- **存在しないパスの扱いは今と同じ。** 拡張子を問わず受けるので、`.html` などの新規ファイルの予定も、今の `.mjs` の新規ファイル（PX05 の `benchmarks/tsuzuri-cache.mjs` など）と同じく `exists` 偽で残る。綴りの誤りも同じく残る。
- **本文の言及も増える。** `mentions` は実在するファイルだけを数えるので、`.html`・`.png` などへの言及が `files` の照会の `mention` に加わる。意図どおりである。
- **責務表の警告。** `parseModuleTables` は存在しないパスを `table_path_missing` で警告する。起票時の責務表には新しく受けるパスで存在しないものはなかった（「修正の確かめ」）が、後で `.part` などの存在しないパスを表に書くと警告になる。
- **索引の作り直し。** `scripts/repo-kb/*.mjs` は索引の入力ハッシュに入る（`scripts/repo-kb/repo.mjs:33-38` の `inputFiles`）ので、変更の後の最初の照会で索引を作り直す。ほかのセッションが `target/repo-kb/` を使っている間は、確かめの `build`・`train` に `--out target/scratch/<名前>/kb` を付けて別の出力先にする。

## 決定事項（起票時、委任で決定。どれも既定案）

- **D1（拡張子の規則）**: `/` を含むトークンは、拡張子の一覧を持たず、文字の集合と末尾の `.<拡張子>` だけで判定する。理由: 漏れは一覧の更新漏れから起きた。追跡しているファイルの拡張子の半分以上（46 種類のうち 24 種類）が一覧になく、新しい種類のファイルのたびに一覧を直す必要がある。起票時の全チケットと責務表で、一覧を広げた場合と結果が同じだった（「修正の確かめ」）。別案: 一覧に 24 種類を足し、追跡しているすべてのパスを名指せることをテスト（D4 の 2 つ目）で確かめる。結果は同じだが、一覧の保守が残るので採らない。
- **D2（`/` のない名前）**: 今の 5 つの名前に加えて、一覧（`listFiles`。追跡しているファイルと、無視されていない未追跡のファイル）にある最上位のファイルの名前を受ける。最上位にない裸の名前（`check.rs`）は記号のままにする。理由: `.gitignore` などは最上位にしかなく、パスが一意に決まる。裸の名前は、どのディレクトリのファイルかが決まらない。
- **D3（優先度と Wave）**: P3 とし、Wave の外に置く。Wave 0 のトレインに含めてよい。理由: 製品と CI の合否に影響せず、起票時の計画のレーンも変わらない（「修正の確かめ」）。影響ファイルが Wave 0 の子チケットと重ならないので、トレインに入れても子チケットのコミットと衝突せず、Wave 1 以降のレーンの計算を正しくできる。
- **D4（テストの形）**: mini の文脈での形の網羅に加えて、リポジトリの追跡しているパスを名指せることを確かめるテストを置く。理由: 規則を一覧の形に戻す変更や、文字の集合を狭める変更を、実際のパスで捉えるため。リポジトリの内容に依存するが、`git ls-files` の結果だけを読み、文字の集合の外のパスと拡張子のないパスは除くので、ファイルを足すだけでは失敗しない。

## 実装と検証（2026-12-15）

- `scripts/repo-kb/repo.mjs` の `expandCell` を更新し、`/` を含むパストークンの拡張子判定を固定リストから `^[A-Za-z0-9_./-]+\.[A-Za-z0-9]+$` に変更した（D1）。`/` を含まないトークンについては、既存の 5 ファイル名に加えて `ctx.fileSet.has(token)` でリポジトリ直下の追跡対象・非無視ファイルを受理するようにした（D2）。
- `tests/repo_kb.mjs` に `files_cell_accepts_any_extension` と `every_tracked_path_can_be_named_in_a_files_cell` を追加した（D4）。
- 検証結果:
  - `node tests/repo_kb.mjs`: 94 tests passed。
  - `node scripts/repo-kb.mjs build` / `verify`: `tickets=576 decisions=72 modules=183 diagnostics=89 tests=505 docs=6 warnings=0`、`fresh`。
  - `node scripts/check-guide-lite.mjs`: 87 references checked, 0 failed。
  - `node scripts/repo-kb.mjs files benchmarks/results.html`: `GA14`, `GA16`, `PW01`, `PW02`, `PW03`, `PX05`, `PX06` が `cell`、`GA26`, `PB49`, `PW00` が `mention` として返却された。
  - `node scripts/repo-kb.mjs files std/tensor/01-types-and-views.part`: `GA20`, `KS02`, `KS05` が `cell`、`GA26` が `mention` として返却された。
  - `node scripts/repo-kb.mjs files tests/objc_blocks_host.m`: `GA20`, `M04` が `cell`、`GA26` が `mention` として返却された。
  - `node scripts/repo-kb.mjs train --limit 30 --lanes 8` の修正前後比較: レーン構成・順序に変化はなく、lane 1 に `std/tensor/01-types-and-views.part` と `tests/objc_blocks_host.m`、lane 3 に `benchmarks/results.html` が `code_files` として追加されたのみ。

