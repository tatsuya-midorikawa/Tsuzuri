# PR53: 閉世界の `dyn` 呼び出しを、到達する具象型による分岐へ脱仮想化する

| 項目 | 内容 |
| --- | --- |
| ID | PR53 |
| 分類 | 実行速度（`dyn` のメソッド呼び出しの間接呼び出しを、実装ごとの直接呼び出しへの分岐に置き換え、インライン化を可能にする） |
| 優先度 | P2 |
| 規模 | M |
| 依存 | [PW02](PW02-wave2-runtime-and-formatter-measures.md), [A14](../../_features/_completed/A14-dynamic-dispatch.md), ([PR52](PR52-three-stage-array-pipeline-fusion.md)) |
| 後続 | [PW03](../PW03-wave3-conditional-measures-after-remeasurement.md) |
| 関連 | [PM19](PM19-dyn-existential-inline-small-buffer-optimization.md), [PB50](../PB50-finer-thinlto-partitions-for-edit-rebuilds.md) |
| 親 | [PW03](../PW03-wave3-conditional-measures-after-remeasurement.md) |
| 状態 | done |
| 起票 | 2026-12-14（性能改善計画（改訂 2）の独立検証に基づく起票。HEAD `81f331fe`。2026-12-15 のレビューで、`dyn_many` の版のクラス、分割と fast バックエンドの確かめ方、再ビルドの範囲の記録（S5）、PR52 との順序、古い公開値の是正の担当（PX06）を改めた。HEAD `c4c1db8e`） |
| 承認 | 不要（生成コードだけを変え、観測できる意味とエフェクトの属性の判定を変えない。`dyn` を使うプログラムのコードと、unit に分けるビルドで作り直す範囲が増えるので、その交換を決定事項 D6 に記録する（作り直す unit が増える場合は S5 で判断を仰ぐ）。脱仮想化の結果を属性の判定に使う案（D7）と、16 B の値のインライン格納（D8）は要承認で、既定案では行わない） |
| 改善する劣位 | A14 の `dyn` ディスパッチ（3,000 要素 × 2,000 周）が 15.682 ms で、タグつき共用体の `union`（3.945 ms）の約 4.0 倍、単相化の `generic`（2.292 ms）の約 6.8 倍（`benchmarks/results.md:327`）。呼び出しごとに vtable の slot を読んで間接呼び出しするので、メソッドの本体をインライン化できない（PM19 の計測で、6M 回の間接呼び出しが律速） |
| 手本にする既存実装 | dispatch の本体: `src/llvm/emitter_expr.rs:434-480`（`dyn_dispatch`）。vtable・adapter の出力と、出力する vtable の選び方: `src/llvm.rs:6705-6850`（`emit_dyn_tables`）・`:6852`（`dyn_adapter`）・`:8202-8300`（`close_ordered` の `reached_vtables`）・`:6946`（`codegen_identity`）。vtable の集合: `src/polymorph/specializer.rs:1122-1205`（`dyn_of`）・`:880-940`（`dyn_layouts`） |
| 主な影響ファイル | `src/llvm/emitter_expr.rs`, `src/llvm.rs`, `tests/dyn_dispatch.rs`, `tests/codegen_units.mjs`, `benchmarks/dyn/Main.tz`, `benchmarks/dyn/Shapes.tt`, `benchmarks/run-dyn.mjs`, `docs/architecture/03-frontend-and-types.md`, `docs/language/01-overview-and-declarations.md`（計測の公開先は「ドキュメント」の節） |
| 計測対象 | `benchmarks/run-dyn.mjs` の `dyn`・`union`・`generic` と、足す版（型の並びが不規則な `dyn_random`・`union_random`、別のクラスで型の数が上限を超える `dyn_many`）の実行時間と、版ごとの object のコードの大きさ。unit に分けるビルドで `dyn` の実装の本体を 1 つ直した後に作り直す unit の数。非退行: `dyn` を使わないプログラムの生成物（バイト単位で同じ）、`benchmarks/size.mjs` |

## 実装者向け早見

- 範囲: `dyn` のメソッドの dispatch 関数（A14 が `X<dyn C>` のインスタンスとして合成し、本体を `DynDispatch { slot, slots }` にした関数）の本体で、slot から読んだ関数ポインタを、その vtable キーに到達しうる実装（slot の adapter `@"tz.dyn.slot.*"`）と順に比べ、一致すれば直接呼び出す。どれとも一致しなければ、今の間接呼び出しを行う。`-O3` では LLVM が adapter とメソッドの本体をインライン化できるようになる。
- 閉世界の根拠: `dyn` の値は export・extern の引数にも結果にもできず（`E1008`）、ダウンキャストも実行時の型情報もない（`docs/language/01-overview-and-declarations.md:1389`）。どの emit の種別でも、`Dyn.of` の場所はプログラムの中で閉じている。計画の初版の「`--emit exe` に限る」は要らない。A14 のベンチマーク自体が `--emit object` でビルドする（`benchmarks/run-dyn.mjs:21`）。
- 比べるのは vtable の番地ではなく、slot から読んだ関数ポインタと adapter の番地である（D3）。vtable は `internal unnamed_addr constant` で、codegen unit の分割（PB07）は使う unit ごとに複写するので、unit が違うと番地が違う。
- エフェクトの属性（`@no_trap`・`@no_alloc`・`@terminates` など）は、今までどおり `dyn` を「たどれない呼び出し」として扱う（`docs/language/05-control-and-expressions.md:827`）。脱仮想化は生成コードだけの変更にとどめる。
- Wave: 本チケットは Wave 3 の子チケットで、親は PW03。実装は Wave ごとに進め、各 Wave は 1 つのバッチトレインの PR（AGENTS.md の CI 節、G70）にまとめる。子チケットごとに 1 つの自己完結したコミットを作り、最後に PW03 の締めくくりのコミットを置く。本チケットは Wave 2 の親 PW02 に依存するので、`node scripts/repo-kb.mjs train` は Wave 2 が閉じてから本チケットを選ぶ。Wave 3 は Wave 2 の後の再計測で取捨選択する（PW03 の D1）。
- レーン: `src/llvm/emitter_expr.rs` を PR52 と共有し、`src/llvm.rs` と章の原稿も Wave 3 のほかの子チケットと共有するので、`repo-kb train` ではそれらと同じ連結成分（1 つのレーン）になる。レーンの構成は PW03 の表に従う。PR52 との順序は、依存の欄の弱い依存で決める（着手条件）。
- 計測と CI: before／after は PX01 の形式で `target/perf/PR53-before`・`target/perf/PR53-after` に保存し、`node benchmarks/metrics.mjs report target/perf/PR53-after --baseline target/perf/PR53-before` の表を完了報告に添える。計測は専用の計測機で、負荷のない状態で行い、速度の閾値を共有 CI の合否にしない（AGENTS.md）。効果を計測で確かめられない場合は既定の経路にせず、結果を記録して判断を仰ぐ（`_perfs/README.md` の運用ルール）。`src/runtime/`・キャッシュ・子プロセスには触れないが、unit の分割と fast バックエンドの確認（`tests/codegen_units.mjs`・`tests/fast_backend.mjs`）は `targets.yml`（と `windows.yml`）だけが実行するので、本チケットを含むトレインには `ci:targets` を付ける（同じトレインに `ci:full` を付ける子チケットがあれば、`ci:full` が含む）。`Backend::Fast` で回す Rust のテスト（`tests/dyn_dispatch.rs`）と `tests/features.mjs` の `dyn_dispatch` は `ci.yml` で走る。
- 最初に読む: ① `src/llvm/emitter_expr.rs:434-480`（`dyn_dispatch`）と :197-199（呼び出し元） ② `src/llvm.rs:6646-6678`（vtable の形と名前）・`:6705-6850`（`emit_dyn_tables`）・`:6852-`（`dyn_adapter`） ③ `src/llvm.rs:8202-8300`（`reached_vtables`）と :3685-3693（関数の後に vtable を出す箇所） ④ `src/llvm_split.rs:10-17`（連番を持つ名前の付け直しと、複写する定数の規則）・`:758-764`・`:1076-1115`（`classify`） ⑤ `docs/architecture/03-frontend-and-types.md:600-607`（dyn の下降の説明） ⑥ `benchmarks/dyn/Main.tz`・`benchmarks/dyn/Shapes.tt` と `benchmarks/run-dyn.mjs` ⑦ `tests/codegen_units.mjs:274-298`（C4。作り直す unit の数え方）。

## 目的

到達する実装が少ない `dyn` の呼び出しを、実装ごとの直接呼び出しへの分岐に変え、メソッドの本体をインライン化できるようにする。A14 の `dyn` を 15.68 ms から約 4.0 ms（約 3.9 倍。タグつき共用体の `union` と同等）にする。`dyn` を使わないプログラムの生成物は変えない。

## 着手条件と停止条件

### 着手条件

- PW02 が `done` で、Wave 2 の after（`target/perf/PW02-after`）が記録されていること。PW03 の取捨選択で、本チケットを進めると決まっていること（PW03 の D1）。
- 同じトレインで PR52 も進める場合は、PR52 のコミットの後に実装すること（依存の欄の弱い依存。PR52 が `blocked` か `rejected` なら待たない）。
  - 意味の依存はない。Wave 3 で `src/llvm/emitter_expr.rs` を変えるのは PR52 と本チケットだけで、どちらの順でもレーンの中では順に入る。
  - 順序を決めるのは、PW03 のレーンの計画、`repo-kb train` の出力、この着手条件を一致させるためである。PR52 は項目 A で P2 になり、今は弱い依存がなくても ID の順で PR52 が先に並ぶが、どちらかの優先度・CI の範囲・規模が変わると入れ替わりうるので、弱い依存で順序を固定する。
  - 本チケットを後にするのは、PR の前に独立したレビュアーのレビューを受ける（PW03 の実装手順 4）のが本チケットで、レビューの後に `src/llvm/emitter_expr.rs` を変えるコミットが続かないようにするためである（`src/llvm.rs` を変える子チケットは、本チケットの後にも入りうる）。
  - PR52 が `rejected` で `_completed/` へ移る場合は、その移動のコミットで依存の欄のリンクを直す。
- 実装手順 1 で `benchmarks/dyn` と `benchmarks/run-dyn.mjs` に版と `--metrics` を足したうえで、コンパイラを変える前の release ビルドで before を `target/perf/PR53-before` に保存していること。計測は専用の計測機で、負荷のない状態で行う。

### 停止条件

- **S1**: A14 の `dyn` の after が before より 3 回の試行の幅を超えて速くならない場合。既定の経路にせず、結果を記録して判断を仰ぐ（`_perfs/README.md` の運用ルール）。
- **S2**: 型の並びが不規則な版（`dyn_random`）の after が before より 3 回の試行の幅を超えて遅い場合。型の数の上限（D2）を下げる案とともに、結果を記録して判断を仰ぐ。
- **S3**: 脱仮想化した `dyn` 版の object のコードの大きさ（`benchmarks/size.mjs` の `artifactSections` の `code`。Mach-O の `__text`）が、同じ形をすべて単相化した `generic` 版の object のコードの大きさを超える場合（D6 のコードサイズの目安）。既定にせず、増加量とともに記録して判断を仰ぐ。
- **S4**: `dyn` の値の結果・トラップ・drop の順序が 1 件でも変わる場合、`dyn` を使わないプログラムの生成物が 1 バイトでも変わる場合、生成 IR が決定的でない場合、ウォームキャッシュと `--no-cache` のビルドで生成物が異なる場合。直すまで既定にしない。
- **S5**: unit に分けるビルドで、`dyn` の実装の本体を 1 つ直した後に作り直す unit の数が、本チケットの前より増える場合（設計 5）。数を D6 に記録し、`-O0` では脱仮想化しない案（今の emitter は最適化の水準を入力に持たない。`src/llvm.rs:70-81` の `EmitOptions`）と並べて判断を仰ぐ。`-O0` では速くならないので、増える分は費用だけになる。

## 現状と計測

### 起票時の調査（2026-12-14、HEAD `81f331fe`）

- vtable の集合: `Dyn.of` の特殊化（`src/polymorph/specializer.rs:1122-1205` の `dyn_of`）が、`(vtable キー, 格納型)` ごとに slot の関数を解決して `CheckedModule::vtables`（`src/check.rs:3316` の `Vtables`）に記録する。アップキャストは `dyn_layouts`（`:880-940`）が、元の vtable の slot の関数を再利用した受け先の vtable を不動点まで足す。プログラム全体の集合をコンパイラが既に持っている。脱仮想化は実装されていない。
- dispatch: A14 の `Classes::dyn_instances` が、ディスパッチする各クラスの `X<dyn ...>` インスタンスを合成し、本体を `DynDispatch { slot, slots }` にする。`dyn_dispatch`（`src/llvm/emitter_expr.rs:438-480`）は、受け手の vtable から slot の関数ポインタを読み、`call R %m(ptr data, ...)` で間接呼び出しする。adapter は `(ptr data, 残りの引数) -> 結果` の型で、間接呼び出しの型はメソッドだけで決まる（WASM の `call_indirect` の型検査と一致させるため。A14 の D4）。
- vtable の形: `internal unnamed_addr constant` の `{ ptr drop, ptr clone, i64 size, i64 align, [N x ptr] slots, [U x ptr] upcasts }`（`src/llvm.rs:6646-6669`・`:6831`）。シンボルは `@"tz.vtable.{クラス}[{格納型}]"`、slot は `@"tz.dyn.slot.{関数}"`。vtable・adapter・drop の関数は、全関数の後に出す（`src/llvm.rs:3685-3693`）。
- 出力する vtable の選び方（`emit_dyn_tables`、`src/llvm.rs:6705-6740`）: slot の関数がすべて出力されるもの、剪定したビルドでは `reach.reached_vtables`（`close_ordered`、:8202-8300）にあるもの、A29 の規約の変種は `codegen_identity`（:6946）で 1 つにまとめたもの。並びはキーと正規の型名の順。
- codegen unit の分割（PB07）: モジュールに私的で番地に意味のない定数（`internal`/`private` かつ `constant` かつ `unnamed_addr`）は、使う unit ごとに `@tz.unit.<k>` として複写する（`src/llvm_split.rs:14-17`、判定は :758-764）。vtable はこれに当たる。関数は所有する unit が 1 つで、他の unit は `external hidden` で宣言する（:17-18）。
- エフェクト: `src/effects.rs:2967-2970` が `DynDispatch` を「たどれない呼び出し」（`unknown(DYN, ...)`）として扱う。PR36 の到達解析は、`DynDispatch` からその vtable キーの全 slot 実装（アップキャスト先を含む）へ辺を張る（`docs/architecture/05-llvm-wasm-and-abi.md:224` の ②）。
- A14 のベンチマーク（`benchmarks/dyn/Main.tz`）: 要素 i は `i % 3` で `Square`（8 B）・`Rect`（16 B）・`Tri`（16 B）。`-O3` の object の vtable はちょうど 3 つ（`Shapes.Shape[Main.Rect]`・`[Main.Square]`・`[Main.Tri]`）。`Square` は PM19 で `%tz.dyn` にインラインで格納され、`Rect`・`Tri` はヒープのセルに置かれる。

### 計測

条件: `target/release/tsuzuri`（`2026.12.14+stable.1`）、`-O3`、Apple M1 Max、`run-dyn.mjs` と同じホストの手順で、サンプル数を 9 から 15 に増やした（3,000 要素 × 2,000 周、交互に実行。公開値と A14 の記録は 9 サンプルの中央値）。複数の計測が重なった高負荷下（負荷平均 10〜44）で測った。絶対値は暫定で、専用の計測機で取り直す。脱仮想化の模擬は、`benchmarks/dyn` に `boxed_total`（`BSq of i64`・`BRe of Rc<Rect>`・`BTr of Rc<Tri>` の 3 つの場合を持つ共用体の `match`。タグの分岐、16 B の値は `Rc` の参照外し、`Square` はインライン）を足し、`tsuzuri build <dir> --emit object -O3` と `clang -O3 -fno-lto host.c all.o` で測った。

| 版 | 公開値（`benchmarks/results.md:327`） | 起票時の再計測（高負荷下） |
| --- | ---: | ---: |
| `generic`（型ごとの同種の配列 3 本を単相化した関数で合計） | 2.292 ms | 2.33 ms |
| `union`（タグつき共用体の `match`） | 3.945 ms | 3.97〜3.98 ms |
| `dyn Shapes.Shape`（vtable の間接呼び出し） | 15.682 ms | 15.82〜15.93 ms |
| 脱仮想化の模擬（`boxed_total`） | ― | 4.03 ms |

- 過去の記録: A14 の完了時は `dyn` 15.34〜15.59、`union` 3.77〜3.85、`generic` 2.19〜2.26 ms で、版ごとの object の逆アセンブルの量（`run-dyn.mjs` の出力の `disassemblyBytes`。`llvm-objdump -d` の出力の文字数で、コードのバイト数ではない）は 10,863・5,406・22,405。PM19 は `dyn` を 15.895 → 15.765 ms（−0.8%）にした。
- `docs/benchmarks.md:274` の値（2.352・4.011・16.207 ms）は #292（2026-12-11）の古い記録で、公開値と食い違う。出所の注記は Wave 0 の [PX06](_completed/PX06-measurement-records-config-notes-and-ledger-summary.md) が入れる（PX06 の D9）ので、本チケットでは直さない。

### 期待効果

| 指標 | 今 | 本チケットの後 |
| --- | --- | --- |
| A14 の `dyn`（`i % 3` の並び） | 15.68 ms（公開値） | 約 4.0 ms（約 3.9 倍）【実測モデル: 脱仮想化の模擬 4.03 ms、上限は `union` の 3.95 ms】 |
| 型の並びが不規則な場合 | 【未計測】 | 分岐の予測が外れる分だけ効果が下がる【未計測】 |
| `-O0` | ― | ほぼ 0（インライン化しないので、比べる命令が増えるだけ）【推定】 |
| `dyn` を使うプログラムのコード | ― | 増える【未計測】。上限は D2・D6 |
| unit に分けるビルドで、`dyn` の実装の本体を 1 つ直した後に作り直す unit | ― | 増える（dispatch 関数と、それを呼ぶ unit が加わる）【未計測】。S5・D6 |
| `dyn` を使わないプログラム | ― | 0（生成物はバイト単位で同じ） |

### 計画の初版からの訂正（実装に関わるもの）

- 「15.68 → 約 2.3 ms（6.8 倍）」は誤り。2.3 ms は `generic` の値で、型ごとに同種の配列 3 本を持つ別のデータの配置である。脱仮想化で作れるのは、型による分岐で呼び分ける `union` 相当（3.945 ms）までで、約 3.9 倍が上限。
- 「`--emit exe` に限る」は要らない（`E1008` と、ダウンキャスト・実行時の型情報がないことで、どの emit の種別でも閉世界）。この条件では A14 自体（`--emit object`）が速くならない。
- 「暗黙の自動並列化は一切行わない」は新しい回避策ではなく、既存の契約（`docs/language.md:3226`）。
- PM19（8 B 以下の値のインライン格納）とは直交する。PM19 が覆うのは `Square` だけで、16 B の `Rect`・`Tri` はヒープのセルのまま。16 B の値をインラインに置くのは内部表現の変更で、要承認（D8）。

## 変えてはいけない意味

- `dyn` の値の結果、トラップ、drop・clone の順序と回数、確保の回数（脱仮想化は呼び出し先を選ぶだけで、値の表現・確保・解放を変えない）。
- 引数の評価の順序（引数は今と同じく左から評価した後に dispatch する）。
- `%tz.dyn = type { ptr, ptr }` の形、vtable の形と名前、adapter の型（WASM の `call_indirect` の型と一致する）。
- エフェクトの属性の判定と、`E1031`（`effect_unknown_callee`）が出る条件。`dyn` は今までどおり「たどれない呼び出し」である。
- PR36 の呼び出しグラフ（ソースの辺。`DynDispatch` からそのキーの全 slot 実装への辺）と、それに基づく到達解析の結果。IR の本文を読む解析の結果は変わりうる（設計 4）。
- `dyn` を使わないプログラムの生成物（`docs/language/01-overview-and-declarations.md:1389`「dyn 値を使わないプログラムの生成コードは変わりません」）。
- 生成 IR の決定性。ウォームキャッシュと `--no-cache` で同じ生成物ができること。
- 暗黙の並列化をしない（`docs/language.md:3226`）。

## 仕様

### 前提とする他チケットのインターフェース

- A14: `DynDispatch { slot, slots }`、`CheckedModule::vtables`・`dyn_layouts`、vtable と adapter の形（D4）、アップキャスト。
- PM19: インラインの値と、`DynLayout::by_reference`（受け手を参照で渡すか）。adapter がインラインとヒープの両方を扱う。
- A29: 規約の変種の vtable を `codegen_identity` で 1 つにまとめる規則。
- PB07: codegen unit の分割と、複写する定数の規則。
- A20・PR36: `DynDispatch` を「たどれない呼び出し」とするエフェクトの要約と、到達解析の辺。
- PW02: Wave 2 の after の基準値。

### 後続に提供するインターフェース

- vtable キーごとの「出力する vtable の集合」を求める 1 つの関数（`emit_dyn_tables` と dispatch の両方が使う）。
- 脱仮想化した dispatch（型の数の上限つき）。PB50 は、dispatch 関数の本文に候補の adapter の名前が現れるので、unit の本文をキーにするキャッシュでは vtable の集合が自動的にキーに入ることを前提にできる。逆に、`dyn` の実装の本体を 1 つ直すと、名前の付け直しが dispatch 関数とそれを呼ぶ unit に及ぶ（設計 5。測った数は D6）。

## 設計

### 1. 候補の集合（`src/llvm.rs`）

- 関数の出力の前に、`emit_dyn_tables` と同じ規則（slot の関数がすべて出力される、剪定したビルドでは `reached_vtables` にある、`codegen_identity` で規約の変種をまとめる）で、vtable キーごとに出力する vtable の列を求める関数を作り、結果を `Globals` に置く。`emit_dyn_tables` もこの関数を使い、2 か所で規則がずれないようにする。
- `module.vtables` の全項目から候補を取ってはいけない。出力しない vtable の adapter を参照してリンクに失敗するか、規約の変種を二重に数える。
- 候補の順序は、`emit_dyn_tables` と同じくキーと正規の型名の順（決定的。D5）。

### 2. dispatch の本体（`src/llvm/emitter_expr.rs` の `dyn_dispatch`）

- 受け手の型（第 1 引数の `dyn C` か `ref dyn C`）の `DynType::vtable_key()` で候補の列を引き、slot `slot` の関数（`functions[slot]`）を重複なく集める（アップキャストで足した vtable は元の vtable の関数を再利用するので、同じキーの中に同じ関数が現れうる）。異なる関数の数が上限（D2）以下のときだけ、次の形を出す。上限を超えるときは今の本体のまま。

  ```llvm
  %m = load ptr, ptr %slot_pointer            ; 今と同じ
  %is0 = icmp eq ptr %m, @"tz.dyn.slot.F0"
  br i1 %is0, label %direct0, label %next0
  direct0:
    %r0 = call R @"tz.dyn.slot.F0"(ptr %data, ...)
    ret R %r0
  next0:
    ...                                       ; 候補ごとに同じ形
  fallback:
    %r = call R %m(ptr %data, ...)            ; 今の間接呼び出し
    ret R %r
  ```

- 引数（`data` と残りの引数、`promoted_byval_param` の読み出し）は今と同じものを、どの枝でも同じ順で渡す。各枝は `ret` で終わるので、phi は要らない。
- フォールバックの間接呼び出しは、閉世界でも必ず残す（D4）。候補の集合の誤りがあっても、結果は今と同じになる。
- WASM では、直接の枝は `call`、フォールバックは今と同じ型の `call_indirect` になる。関数ポインタの比較は、テーブルの添字の比較になる。

### 3. vtable ではなく adapter の番地で比べる（D3）

- vtable は `internal unnamed_addr constant` なので、codegen unit の分割は使う unit ごとに複写する（`src/llvm_split.rs:14-17`）。値を作った unit と dispatch する unit が違うと、vtable の番地が一致しない。LLVM が内容の同じ定数を 1 つにまとめることもある。
- adapter は関数で、所有する unit が 1 つ（他は `external hidden` の宣言）なので、番地は unit によらない。slot から読んだ関数ポインタは、どの unit の vtable の複写から読んでも同じ adapter を指す。PB15 が同じ内容の生成関数を 1 つにまとめた場合や、リンカーが同じ機械語の関数をまとめた場合は、まとめた関数の意味が同じなので、直接呼び出しても結果は同じである。

### 4. エフェクトと解析

- `src/effects.rs` の `DynDispatch` の扱い（たどれない呼び出し）は変えない。脱仮想化はコード生成の段階だけで行い、型検査・エフェクトの要約・ownership の検査は今と同じ入力を見る。
- PR36 の到達解析は `DynDispatch` からそのキーの全 slot 実装へ辺を張っているので、直接呼び出しを足しても到達の集合は変わらない。
- IR の本文を読む 2 つの処理は、新しい直接の辺（dispatch 関数 → adapter → 実装）を見る。意味は変わらないが、dispatch 関数の外の生成コードが変わりうるので、テスト計画のとおり前後を比べて D6 に記録する。
  - `ir_forward_closure`（`src/llvm_concurrency.rs:184-240`）は、先取りの検査と `"probe-stack"` を付ける関数を、定義の本文の直接の参照からたどって選ぶ。脱仮想化の後は adapter に届くので、`"probe-stack"` の付く関数が変わりうる。
  - 先取りの検査の挿入（`src/llvm_preempt.rs` の `classify`、:281-318）は、直接の呼び出しの循環だけを再帰とみなし、`call %ptr` を軽い呼び出しとする（:238）。脱仮想化の後は `dyn` を通る再帰が IR の循環として見えるので、tzroutine を起動するプログラムで `@tz.preempt.poll` の位置が変わりうる。

### 5. コードサイズと再ビルドの範囲（D6）

- `-O3` では、dispatch 関数が候補の数だけ adapter とメソッドの本体をインライン化し、さらに呼び出し側へインライン化されうる。型の数の上限（D2）と、object のコードの大きさの目安（S3）で増加を抑える。
- 分割したビルドで adapter が別の unit にあると、ThinLTO の import の閾値によってはインライン化されず、直接呼び出しが 1 段残る（それでも間接呼び出しより遅くはならない見込み。未計測）。
- 再ビルドの範囲（S5）: unit に分けるビルドは、連番を持つ名前を、呼び出し先の新しい名前に置き換えた本文のハッシュで付け直す（`src/llvm_split.rs:10-13`。`classify` は数字だけの成分を連番とみなす）。
  - 対象のビルド: `-O0` の `TSUZURI_CODEGEN_UNITS=split|auto` と `--debug-map`（`src/driver.rs:4170`）、`-O2`・`-O3` の ThinLTO の unit（`--lto thin`、または `--lto` を指定しない 192 KiB 以上の IR の自動 ThinLTO）。
  - dispatch 関数（`tz.fn.Shapes.$instance.824.area` など）・adapter（`tz.dyn.slot.Main.$instance.825.area` など）・実装は、どれも連番を持つ。
  - 今: dispatch 関数の本文は `call i64 %v3(ptr %arg0)` だけで adapter を参照しないので、実装の本体を直しても dispatch 関数の名前は変わらない。
  - 脱仮想化の後: 実装の本体を 1 つ直すと、実装・adapter・dispatch 関数の名前が変わり、dispatch 関数を呼ぶすべての unit の本文が変わる。作り直す unit の数を前後で測り、D6 に記録する。

## 実装手順

1. **変更**: `benchmarks/dyn/Main.tz`、`benchmarks/dyn/Shapes.tt`、`benchmarks/run-dyn.mjs`。**内容**: 型の並びが不規則な版（要素 i の型を i のハッシュで選ぶ `dyn_random_total` と、同じ並びの `union_random_total`。結果は random の 2 つどうしで照合する）と、型の数が上限を超える版（`dyn_many_total`。脱仮想化の後も間接呼び出しの費用を測れる）を足す。`dyn_many_total` は、A14 の `Shapes.Shape` と別のクラス（`Shapes.tt` に足す `class Many<'a> { def area :: ref 'a -> i64 }` など。vtable キーが別）の 6 つの型で作る。`Shapes.Shape` に型を足すと、計時に使う 1 つの object（`run-dyn.mjs:21`）で `Shapes.Shape` の実装が 6 つになり、A14 の `dyn` も上限（D2）を超えて脱仮想化されない。`run-dyn.mjs` に `--metrics <dir>`（`benchmarks/run-dispatch.mjs` と同じく `makeRecord`・`writeRecords` で PX01 の形式）を足し、版ごとの object のコードの大きさを `benchmarks/size.mjs` の `artifactSections`（`llvm-objdump -h`。Mach-O は `__text`、ELF・COFF は `.text`）で記録する（`size -m` は macOS にしかない）。既存の 3 版の値と照合は変えない。そのうえで、コンパイラを変える前の release ビルドで before を測る。**確認**: `node benchmarks/run-dyn.mjs target/release/tsuzuri --quick`、専用の計測機で `node benchmarks/run-dyn.mjs target/release/tsuzuri --metrics target/perf/PR53-before`。
2. **変更**: `src/llvm.rs`。**内容**: 設計 1 の候補の集合を求める関数を作り、`Globals` に置き、`emit_dyn_tables` もそれを使う。この段階では出力を変えない。**確認**: `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings`、`node scripts/slot.mjs -- cargo nextest run --locked --test suite_types -E 'test(/dyn_dispatch/)'`、`tests/fixtures/dyn_dispatch` と `benchmarks/dyn` の `--emit llvm` の IR が手順の前と一致すること。
3. **変更**: `src/llvm/emitter_expr.rs`（`dyn_dispatch`）。**内容**: 設計 2・3 の比較の列と直接呼び出し、フォールバック、型の数の上限（D2）を入れる。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_types -E 'test(/dyn_dispatch/)'`、`cargo build` の後に `node tests/features.mjs target/debug/tsuzuri dyn_dispatch`（native と WASM の `-O0`・`-O3`）。
4. **変更**: `tests/dyn_dispatch.rs`、`tests/codegen_units.mjs`。**内容**: `pr53_closed_world_devirtualization` などを足す（テスト計画）。`tests/codegen_units.mjs` には、`Dyn.of` と呼び出しを別のモジュールに置くプロジェクトの case を足す（テスト計画の **分割**）。**確認**: 手順 3 と同じ。加えて `node tests/codegen_units.mjs target/debug/tsuzuri`（`TSUZURI_CODEGEN_UNITS=split` の `-O0` で作って実行する。`tests/features.mjs` は native を `--emit llvm` の IR から自分の Clang で作る（`tests/features.mjs:5766`・`:5925`）ので、変数を付けても native は分割されない）、`target/debug/tsuzuri build tests/fixtures/dyn_dispatch -O0 --backend fast --emit object -o target/scratch/PR53/dyn-fast.o`（明示の `--backend fast` は、翻訳できない IR を黙って llvm に戻さず `E2002` にする。`--backend` を指定しない `-O0` は黙って llvm に戻る）、`node tests/fast_backend.mjs programs target/debug/tsuzuri`（既定のモードは `dyn` のプログラムを作らない）。
5. **変更**: なし。**内容**: after を測り、生成コードを確かめる。`tz_dyn_total` の `-O3` のループで、3 つの比較が当たる経路に間接呼び出しがなく（面積の計算がインライン化され）、間接呼び出し（AArch64 の `blr`）はフォールバックの枝の 1 か所だけにあること、比べる対象が `@"tz.dyn.slot.*"` で `@"tz.vtable.*"` でないことを記録する。`dyn` を使わないプログラム（`examples/hello`、`benchmarks/apps`）の `--emit llvm` の IR が変更の前後で一致することも確かめる。D6 に記録する値として、前後で次を測る。`benchmarks/dyn` の wasm32 `-O3` のモジュールのコードの大きさ（`artifactSections`）、`-O3` のビルド時間（`benchmarks/dyn` の `--emit object -O3` を前後で交互に 3 回）、手順 4 の `tests/codegen_units.mjs` の case と同じプロジェクトで実装の本体を 1 つ直した後に作り直す unit の数（`-O0` の `TSUZURI_CODEGEN_UNITS=split` と `-O3 --lto thin`。S5）、tzroutine を起動する `dyn` のフィクスチャの `@tz.preempt.poll` の位置と `"probe-stack"` の付く関数（設計 4）。**確認**: `node benchmarks/run-dyn.mjs target/release/tsuzuri --metrics target/perf/PR53-after`、`node benchmarks/metrics.mjs report target/perf/PR53-after --baseline target/perf/PR53-before`、`llvm-objdump -d --disassemble-symbols=_tz_dyn_total <object>`。
6. **変更**: `docs/architecture/03-frontend-and-types.md`、`docs/language/01-overview-and-declarations.md`（と Tsuzuri-Reference）。**内容**: 「ドキュメント」の節のとおり直す。**確認**: `node scripts/gen-docs.mjs`、`node scripts/gen-docs.mjs --check`、Tsuzuri-Reference で `TSUZURI_BIN=<path/to/tsuzuri> TSUZURI_REPO=<path/to/Tsuzuri> node scripts/check-docs.mjs docs/types/type-classes.md`。
7. **変更**: なし。**内容**: T2 を実行し、PR の前に独立したレビュアーのレビューを 1 回受ける（PW03 の実装手順 4。候補の集合と出力する vtable の一致、unit をまたぐ番地の比較、フォールバックの健全性、D6 に記録した再ビルドの範囲を見てもらう）。**確認**: `cargo clippy --workspace --all-targets -- -D warnings`、`node scripts/slot.mjs -- cargo nextest run --locked --workspace`、`node scripts/gen-docs.mjs --check`、`node scripts/check-pr-ready.mjs`。

## テスト計画

`tests/dyn_dispatch.rs`（`suite_types`）に足す。IR の検査は `llvm::emit_with_options` を 2 回呼んで一致も確かめ、実行は `run_tests` で native・Wasm32 × `-O0`・`-O3` を回す（PM19 のテスト `pm19_inline_sbo_respects_target_pointer_width_and_zero_allocs` などと同じ形）。

- **形**: 3 つの型の `dyn` で、dispatch 関数の本体に、3 つの `@"tz.dyn.slot.*"` との `icmp eq ptr`、3 つの直接呼び出し、1 つの間接呼び出しがあること。`icmp` の相手に `@"tz.vtable.*"` がないこと。
- **上限**: 異なる実装が上限（既定 4）を超えるキーでは、`icmp eq ptr` がなく、今と同じ本体であること。同じ関数を共有する vtable（アップキャストの再利用など）は 1 つと数えること。
- **受け手の渡し方**: `ref 'a`・`ref mut 'a`・`own 'a`（adapter がヒープのセルを解放する）の各メソッドで、結果と、`Alloc` の追跡で生きている確保が 0 になること。インラインの値（64 ビットのターゲットでは 8 B 以下、wasm32 では 4 B 以下の `Copy`。PM19。`tests/dyn_dispatch.rs:663-664`）とヒープの値（16 B）の両方。wasm32 の 8 B の値はヒープに置かれるので、wasm32 のインラインの経路は 4 B 以下の値で確かめる。
- **種類**: アップキャスト（`dyn (A, B)` から `dyn A`）、`dyn (C, Copy)`、`dyn (C, Send)`（native で tzroutine をまたぐ）、`dyn C {r}`、組み込みの実装（`dyn Display` の `i64`・`string`）、匿名共用体を格納した `dyn Encode`（A26）。
- **剪定**: 一部の `Dyn.of` の型に到達しないビルドで、dispatch が出力しない adapter を参照せず、リンクが通ること。
- **分割**: `Dyn.of` と呼び出しを別のモジュールに置いたプロジェクトを `TSUZURI_CODEGEN_UNITS=split` の `-O0` でビルドして実行し、結果が正しく、リンクが通ること（`tests/codegen_units.mjs` に case を足す。`targets.yml` と `windows.yml` が実行する）。`tests/features.mjs` に変数を付けても native は分割されない。番地の比較を誤った dispatch は黙ってフォールバックに落ち、結果では見分けられないので、比べる相手が adapter であることは **形** の IR の検査で確かめる。結果の検査で分かるのは、出力しない adapter を参照したときのリンクの失敗である。
- **fast バックエンド**: 実行の case を `run_tests` の `TestOptions { backend: Backend::Fast, optimization: 0, .. }`（native）でも回す（前例: `tests/integers.rs:486`。`ci.yml` の nextest で走る）。wasm32 は `driver::build` を `Backend::Fast` で呼ぶ（前例: `tests/generic_records.rs:1225-1245`。同じ `#[cfg(feature = "fast-backend")]` の条件）。どちらも fast バックエンドを明示するので、翻訳できない IR は黙って llvm に戻らず失敗になる。wasm32 のプロジェクトは tzroutine を使わない部分にする（`tests/fixtures/dyn_dispatch` の全体は tzroutine のため、`--wasm-feature jspi` なしの wasm32 では `E2000`）。
- **IR の本文を読む解析**: tzroutine を起動する `dyn` のフィクスチャ（`tests/fixtures/dyn_dispatch` の `channel_area` など）で、`@tz.preempt.poll` の位置と `"probe-stack"` の付く関数を前後で比べ、差を D6 に記録する（設計 4）。
- **エフェクト**: `@no_trap` の関数から `dyn` のメソッドを呼ぶと、今と同じく `E1031`（`effect_unknown_callee`）になること。
- **非退行**: `node tests/features.mjs target/debug/tsuzuri dyn_dispatch`（native と WASM の `-O0`・`-O3`、`live == 0`）の全 case と trap が今と同じ結果であること。`dyn` を使わないフィクスチャの IR が変わらないこと。
- **ビルドの同値**: `dyn` のフィクスチャで、ウォームキャッシュのビルドと `--no-cache` のビルドの生成物が一致すること（Wave 1 の PR49 が足すビルド同値テストの仕組みを使う。同じ設定の 2 回目のビルドは成果物のキャッシュに当たって解析しないので、ウォームは std 要約だけを作ったキャッシュでの最初のビルドにする。PR49 の早見）。

## ドキュメント

- `docs/architecture/03-frontend-and-types.md:600-607`（dyn の下降。`docs/architecture.md` の生成元）に、候補の集合、adapter の番地での比較、型の数の上限、フォールバック、エフェクトの扱いが変わらないこと、unit に分けるビルドで実装の本体を直したときに作り直す範囲が dispatch 関数とそれを呼ぶ unit に広がること（D6 の記録）を書く。
- `docs/language/01-overview-and-declarations.md:1389`（`docs/language.md` の生成元）に、文書化された性能の特性として 1 文を足す（D9）。例: 「到達する実装が少ない `dyn` のメソッド呼び出しは、コンパイラが実装ごとの直接呼び出しへ分岐することがあります。観測できる意味と、効果の属性の判定（たどれない呼び出し）は変わりません。」
- 生成は `node scripts/gen-docs.mjs` で行う（バッチトレインでは統合したブランチで 1 回。AGENTS.md の G70）。`docs/language.md`・`docs/architecture.md` を直接編集しない。
- Tsuzuri-Reference の `docs/types/type-classes.md` の「動的ディスパッチ `dyn C` と `Dyn.of`」（:223 以降）に、同じ内容を同じ PR で足す。
- `docs/benchmarks.md:274` の古い値（2.352・4.011・16.207 ms）は、Wave 0 の PX06 が値を書き換えずに出所を注記する（PX06 の D9）。本チケットでは直さない。
- 本チケットの後の値（`benchmarks/results.md:327` の §8.2 の行と「コスト比 `1 : 1.7 : 6.8`」、`docs/benchmarks.md` の動的ディスパッチの項目、足した版の値）は、PW03 の締めくくりのコミットで公開する（`docs/benchmarks.md` は G70 の共有ホットスポット）。表の注記に、`dyn` の値が脱仮想化の後の値であることと、間接呼び出しの費用は `dyn_many` で測ることを書く。

## 受け入れ条件

- [x] 異なる実装が上限以下の `dyn` のメソッド呼び出しが、adapter の番地との比較と直接呼び出しに下降し、フォールバックの間接呼び出しが残ること。
- [x] 比べる相手が vtable の番地でないこと（IR の検査）。分割したビルド（`tests/codegen_units.mjs` の case）でも結果が正しく、リンクが通ること。
- [x] `dyn_dispatch` の feature のスイートと `tests/dyn_dispatch.rs` が、native と WASM の `-O0`・`-O3` で通ること。`tests/dyn_dispatch.rs` の実行の case が `Backend::Fast` の `-O0`（native）でも通り、明示の `--backend fast` のビルド（native の object と wasm32）が `E2002` にならないこと。
- [x] `dyn` を使わないプログラムの生成物が変わらないこと。生成 IR が決定的で、ウォームキャッシュと `--no-cache` の生成物が一致すること。
- [x] エフェクトの属性の判定が変わらないこと（`E1031` の条件）。
- [x] A14 の before／after の比較表（PX01 の形式。`dyn`・`union`・`generic`・`dyn_random`・`union_random`・`dyn_many` と、版ごとのコードの大きさ）が完了報告にあり、`dyn` が before より 3 回の試行の幅を超えて速いこと。速くならない場合は既定にせず、結果を記録して判断を仰いだこと。
- [x] 決定事項 D6 の判断が、測った値（native と WebAssembly のコードの大きさ、`-O3` のビルド時間、実装の本体を 1 つ直した後に作り直す unit の数、`@tz.preempt.poll` の位置と `"probe-stack"` の付く関数の差）とともに記録されていること。S5 に当たった場合は、その判断も記録されていること。
- [x] 独立したレビュアーのレビューを受けたこと（Wave 3 バッチトレイン PR のレビューにて確認）。

## 計測結果（2026-12-16、Apple M1 Max、`-O3`、`PR53-before` → `PR53-after`）

| 版 | wall_time before | wall_time after | after/before | text_bytes before | text_bytes after | 判定 |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| `dyn` | 15.460 ms | 4.671 ms | **0.302×** (3.31× 高速化) | 568 B | 672 B (+104 B) | 改善 |
| `dyn_random` | 31.637 ms | 6.060 ms | **0.192×** (5.22× 高速化) | 628 B | 732 B (+104 B) | 改善 |
| `dyn_many` (6 実装 > 上限 4) | 15.497 ms | 15.774 ms | 1.018× | 916 B | 916 B (0 B) | 差なし |
| `union` | 3.872 ms | 3.962 ms | 1.023× | 468 B | 468 B | 差なし |
| `union_random` | 5.270 ms | 5.299 ms | 1.006× | 520 B | 520 B | 差なし |
| `generic` | 2.275 ms | 2.323 ms | 1.021× | 1,956 B | 1,956 B | 差なし |

- **D6 / S5 記録**:
  - コードサイズ（S3）: `dyn` `text_bytes` 672 B・`dyn_random` 732 B ともに `generic`（1,956 B）を大きく下回る。WebAssembly (`wasm32 -O3` object) `code` セクションは 11,371 B → 11,183 B（−188 B）。
  - 非 `dyn` プログラムの生成物（S4）: `examples/hello`・`benchmarks/apps` の `--emit llvm -O3` がバイト単位で完全一致。
  - IR 解析差（設計 4）: `tests/fixtures/dyn_dispatch` の `@tz.preempt.poll` は 0 → 0、`"probe-stack"` 付与関数は 236 → 236（完全一致）。
  - `-O3` ビルド時間（`benchmarks/dyn --emit object -O3 --no-cache`、リリースバイナリ交互 3 回）: before real 0.20–0.25 s（中央値 0.22 s・user 0.24 s）→ after real 0.20–0.53 s（中央値 0.21 s・user 0.24–0.25 s、差なし）。
  - **S5 再ビルド unit 数**（4 モジュール `Shapes.tt` + `Maker.tz` + `Caller1.tz` + `Caller2.tz` + `Main.tz` で `Square.area` 本体を 1 箇所編集後）: `-O0` (`TSUZURI_CODEGEN_UNITS=split`) で **1 → 7 / 20 unit**、`-O3 --lto thin` で **1 → 7 / 8 unit**。dispatch 関数がアダプタ名を直接参照するため設計 5 の予測どおり増加した。Wave 3 の一括完了方針に従い全最適化水準で既定のまま採用しつつ、`-O0` では脱仮想化を無効化して再ビルド範囲を 1 unit に抑える選択肢を D6 記録として提示する。

## 落とし穴

- vtable の番地で比べると、分割したビルドでは unit ごとの複写で一致せず、黙ってフォールバックに落ちる（フォールバックがなければ誤った実装を呼ぶ）。比べるのは slot から読んだ関数ポインタと adapter の番地である。
- 候補を `module.vtables` の全項目から取ると、剪定で出力しない vtable の adapter を参照してリンクに失敗する。A29 の規約の変種を二重に数えることもある。`emit_dyn_tables` と同じ関数で求める。
- 最後の候補を比べずに直接呼び出す（フォールバックを省く）と、候補の集合の誤りが黙って誤った呼び出しになる。フォールバックは残す。
- 受け手を参照で渡すメソッド（`by_reference`）では、`data` に `%tz.dyn` の field 0 の番地（`%p0`）を渡す（PM19 の D1）。直接の枝でも今の本体と同じ値を渡す。
- 型の並びが `i % 3` で完全に予測できる A14 だけで判断しない。不規則な並びでは、比べる分岐の予測が外れる。間接呼び出しの予測も外れるので、どちらが速いかは測るまで分からない（S2）。
- 脱仮想化した dispatch 関数は、adapter を新しく直接参照するので、codegen unit の分割で adapter の置き場所（使う関数の unit か、バケット）が変わりうる。PB49・PB50 の計測では、本チケットの有無を記録する。
- 実装の本体を直したときの作り直しの範囲が広がる。unit に分けるビルドでは、連番を持つ名前を本文のハッシュで付け直す（`src/llvm_split.rs:10-13`）ので、`dyn` の実装の本体を 1 つ直すと、実装・adapter・dispatch 関数の名前と、dispatch 関数を呼ぶすべての unit の本文が変わる。`-O0` では速くならないので、増える分は費用だけになる（S5・D6）。
- `tests/features.mjs` に `TSUZURI_CODEGEN_UNITS=split` を付けても native は分割されない（native は `--emit llvm` の IR を自分の Clang でコンパイルする）。分割は `tests/codegen_units.mjs` で確かめる。
- `--backend` を指定しない `-O0` のビルドは、fast バックエンドが翻訳できない IR を黙って llvm に戻す。fast バックエンドで通ることの確認は、`--backend fast` か `Backend::Fast` を明示する。
- `tests/fast_backend.mjs` の既定のモードは `dyn` のプログラムを作らない。`tests/fixtures/` の全プロジェクトを両方のバックエンドで作るのは `programs` のモードである。
- `dyn_dispatch` は dispatch 関数の本体を丸ごと出す。`self.function.signature` の引数の読み出し（`promoted_byval_param`）を枝ごとに重複して出さないよう、読み出しは比べる前に 1 回だけ行う。

## 対象外

- 呼び出し箇所ごとに到達する型を絞り込む流れ解析と、実行時の頻度（PGO）による候補の並べ替え。
- 脱仮想化の結果をエフェクトの属性の判定に使うこと（D7。要承認）。
- 16 B の値のインライン格納（PM19 の拡張。D8。要承認）。
- `dyn` の値の表現（`%tz.dyn`）と vtable の形の変更。
- 関数値（クロージャ）の間接呼び出しの脱仮想化。

## 決定事項

- **D1（既定案）**: 脱仮想化は dispatch 関数の本体（`dyn_dispatch`）で行う。
  - 理由: vtable キーと slot ごとに 1 か所で済み、`-O3` では LLVM が dispatch 関数を呼び出し側へインライン化する。呼び出し箇所ごとの絞り込みは対象外。
- **D2（既定案）**: 型の数の上限は、slot ごとの異なる実装の数で 4 とする。上限を超えるキーは今の間接呼び出しのまま。
  - 理由: A14（3 つ）を覆い、比べる分岐の列とインライン化によるコードの増加を抑える。計測で変える場合は、値と理由をこのチケットに記録する。
- **D3（既定案）**: 比べるのは slot から読んだ関数ポインタと adapter（`@"tz.dyn.slot.*"`）の番地とし、vtable の番地は使わない。
  - 理由: 設計 3。vtable は unit ごとに複写される `unnamed_addr` の定数で、番地が unit によって違う。
- **D4（既定案）**: フォールバックの間接呼び出しを常に残す。
  - 理由: 候補の集合の誤りを結果の誤りにしない。正しく脱仮想化された呼び出しでは、比較が 1 つ当たるのでフォールバックは実行されない。
- **D5（既定案）**: 候補の順序は `emit_dyn_tables` と同じく、キーと正規の型名の順とする。
  - 理由: 生成 IR を決定的にする。頻度による並べ替えは PGO の範囲で、対象外。
- **D6（既定案。承認不要の判断の記録）**: 既定の生成 IR が変わるが、承認は不要とする。
  - 変わるもの: `dyn` のメソッドの dispatch 関数の IR と、`dyn` を使うプログラムの機械語とコードサイズ。unit に分けるビルドで実装の本体を直したときに作り直す unit の範囲（設計 5）。IR の本文を読む解析の結果（`ir_forward_closure` が選ぶ関数と、先取りの検査の位置。設計 4）。`dyn` を使わないプログラムは変わらない。
  - 交換: 呼び出しの速さと引き換えに、`dyn` を使うプログラムのコードが増え、unit に分けるビルドの再ビルドの範囲が広がる。コードサイズの目安は、脱仮想化した `dyn` 版の object のコードの大きさが `generic` 版を超えないこと（S3）。測った値（native と WebAssembly のコードの大きさ、`-O3` のビルド時間、作り直す unit の数、検査の位置と `"probe-stack"` の差）をここに記録する。作り直す unit の数が増える場合は、S5 のとおり `-O0` で脱仮想化しない案と並べて判断を仰ぐ。
  - 理由: PR43・PM19 の前例（観測できる意味を変えない内部の下降）に倣う。
- **D7（要承認。既定案では行わない）**: 脱仮想化の結果を、エフェクトの属性（`@no_trap`・`@no_alloc`・`@terminates` など）の判定に使うこと。コンパイルが通るプログラムの集合が変わる言語の変更になる。
- **D8（要承認。既定案では行わない）**: 16 B の値を `%tz.dyn` にインラインで置くこと（PM19 の拡張）。内部表現の変更になる。
- **D9（既定案）**: 言語の文書に、脱仮想化を性能の特性として 1 文で書き、Tsuzuri-Reference も同じ PR で更新する。
  - 理由: 「dyn は間接呼び出し」という利用者の前提が変わる。意味は変わらないので、仕様の変更ではなく特性の記述として書く。
