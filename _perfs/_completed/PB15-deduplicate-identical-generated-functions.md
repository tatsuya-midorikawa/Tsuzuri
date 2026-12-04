# PB15: 単一モジュール（`-O1`〜`-O3`）経路における同一本文の生成関数の統合

| 項目 | 内容 |
| --- | --- |
| ID | PB15 |
| 分類 | ビルド速度・成果物サイズ（`-O1`〜`-O3`・`-Os`・`-Oz` の Clang 最適化時間とコードサイズ削減） |
| 優先度 | P2 |
| 規模 | M（`llvm_split.rs` が既に持つ生成関数の SCC 正規化ハッシュ統合を、単一モジュール IR にも適用する） |
| 依存 | [PM02](PM02-closure-representation.md), [PB07](PB07-incremental-codegen.md), [PM08](PM08-binary-size.md) |
| 後続 | – |
| 関連 | [PB10](PB10-parallel-llvm-emit-and-direct-units.md), [PB13](PB13-parallel-thinlto-and-lto-cache.md) |
| 状態 | done（2026-12-03。全手順。下の「実装と検証」） |
| 起票 | 2026-11-30（デバッグ再ビルド・リリースビルド律速の改善検討に基づく起票） |
| 承認 | 承認済み（2026-12-03 の利用者の依頼「全フェーズを完了させ、設計判断は最善の選択肢を自律的に採用してよい」による）: D1（既定の `-O1`〜`-O3` / `-Os` / `-Oz` の生成 IR から重複する生成関数定義が統合され、生成 IR と成果物の関数数が減る。言語の意味論・公開シンボル・デバッグ体験は変わらない） |
| 改善する劣位 | 単相化（`$mono.<N>`）・ラムダリフト（`$lambda.<N>`）・既知呼び出し特殊化（`tz.specialized.<N>`）・組み込みラッパー（`$builtin...`）は、異なる名目型（異なるポインタ型、`newtype` 的な単一フィールド record、同じ表現幅のハンドルや関数値など）に対して **LLVM IR レベルでは 1 文字も違わない同一シグネチャ・同一本文の関数** を多数生成する。PB07 は `-O0` の unit 分割時だけこれらを 1 関数に統合しているが、最も最適化コストが高い `-O3` の単一モジュール経路では重複したまま Clang に渡され、同じ関数の最適化・インライン解析・機械語生成を何十回も繰り返している |
| 手本にする既存実装 | 生成関数の SCC 順（callee 先行）正規化ハッシュと重複関数統合、およびアダプタ `tz.apply.<symbol>.<index>` の対応付け: `src/llvm_split.rs`（PB07 D6）。成果物サイズ計測: `benchmarks/metrics.mjs size`（PM08）。LLDB フォーマッタのシンボル解決: `scripts/lldb/tsuzuri_lldb.py` |
| 主な影響ファイル | `src/llvm_split.rs`（または共通モジュール `src/llvm_dedup.rs`）, `src/llvm.rs`, `src/driver.rs`, `tests/polymorphism.rs`, `tests/size.mjs`, `tests/debugger_static.mjs`, `docs/architecture.md`, `docs/benchmarks.md`, `_perfs/README.md` |
| 計測対象 | ジェネリック関数・型クラス・クロージャを多用するプロジェクト（`benchmarks/`・`tests/fixtures/`・G17 Phase 3 の `m × n` 特殊化ベンチマーク・PX03 合成 200/1,000 モジュール）における、統合前後の関数数・IR バイト数・`-O3` ビルド時間（`tool.clang`）・`__text` / WASM `CODE` セクションサイズ・実行速度 |

## 実装者向け早見

- 範囲: コンパイラが合成した内部関数（名前に通し番号を持つ `$mono.*`・`$lambda.*`・`tz.specialized.*`・`$builtin.*`、およびそれに付随する `tz.apply.*`・`tz.env.clone.*`・`tz.env.drop.*`）のうち、呼び出し先の統合後も含めて LLVM のシグネチャ・属性・本文が完全に一致するものを 1 つの内部関数定義に統合し、全参照を書き換える。
- なぜ意味論が 100% 保たれるか（PB07 D6 で証明済み）:
  1. Tsuzuri では関数値の等値比較（`f == g`）が型エラー（`E1005`）であり、関数ポインタのアドレス同一性をプログラムから観測する手段がない。
  2. 公開関数（`@tz_<name>`・`@main`・`extern class export`）やユーザー定義の非ジェネリック関数（`@tz.fn.<Module>.<name>`）自体は統合対象にしないため、C ABI の公開シンボル集合も変わらない。
  3. C コールバック関数ポインタ（`FnPtr`）としてホストに渡されるラッパー `@tz.callback.*` だけは、ホスト側 C コードが関数ポインタのアドレスを比較する可能性を考慮して統合対象から外す（D2）。
- 注意すべき 2 点:
  1. **`-g`（デバッグ情報）有効時**: 異なるソース位置の 2 つのラムダが同一本文だからといって `-g` ビルドで 1 つに統合すると、片方のラムダにブレークポイントを置いたときやスタックトレースの `!DISubprogram` 行番号がもう片方の位置を指してしまう。したがって **`-g`（`options.debug_info == true`）のときは統合を行わない**（`!dbg` メタデータがそもそも異なるため自然に別本文になるが、明示的にスキップするのが最も安全かつ高速である。D3）。
  2. **`--trap-info` 有効時**: トラップ位置を持つ関数はサイト番号がソース位置ごとに異なるため本文が異なり統合されない。トラップを一切持たない純粋な生成関数のみが安全に統合される。
- 最初に読む: ① `src/llvm_split.rs` の SCC ハッシュ・重複統合ロジック ② `docs/architecture.md` の「コード生成単位の object cache（PB07）」第 2 箇条書き（LLDB 整形とアダプタ名の規則） ③ `scripts/lldb/tsuzuri_lldb.py`。

## 目的

ジェネリック関数（`Array`・`List`・`Map`・`Seq`・`Result`・`Maybe` 等）やクロージャを多用するプログラムにおいて、LLVM IR の重複関数を Clang に渡す前に除去し、`-O1`〜`-O3` / `-Os` / `-Oz` の **Clang 最適化時間（コンパイル時間）** と **成果物の機械語サイズ（`__text` / WASM `CODE`）** を同時に削減する。

## 着手条件と停止条件

### 着手条件

- `PM02`・`PB07`・`PM08` が `done` であること。
- D1 の承認を得ていること（試作と手順 1 の削減率計測は承認前に `target/scratch/pb15/` で行ってよい）。

### 停止条件

- **S1**: 手順 1 の実測で、統合パスの実行時間（Rust 側のスキャン＋書き換え時間）が Clang `-O3` の短縮時間を上回り、全体のビルド時間が速くならない（ジェネリック多用ワークロードでも改善が見られない場合は既定に入れず報告する）。
- **S2**: `benchmarks/` のいずれかの種目で、関数統合により LLVM のインライン展開ヒューリスティック（呼び出し回数が増えることによる threshold 変化）が悪影響を受け、`-O3` 実行速度が有意に遅くなる。その場合は `alwaysinline` 対象や小関数の扱いを見直すか停止して報告する。
- **S3**: LLDB フォーマッタ（`tests/debugger.mjs` / `tests/debugger_static.mjs`）またはスタックトレースの表示が壊れる。

## 現状と計測

- `CheckedModule` の単相化は言語レベルの型 `Type` ごとに別の `$mono.<N>` を生成する。例えば `Maybe<ref A>` と `Maybe<ref B>`（どちらも niche 表現 `{ ptr }`）、`[ref A]` と `[ref B]`（どちらも要素幅 8 byte の `%tz.array`）、捕獲なしラムダ `\x -> x + 1` の複数箇所での出現、ハンドル型 `H1`・`H2`（どちらも `ptr`）に対するコレクション操作などは、生成される LLVM IR 本文が完全に一致する。
- PB07（`src/llvm_split.rs`）は `-O0` 分割時のみこれらを統合しているが、既定の `build`（`-O3`、単一モジュール）では統合されない。
- G17 Phase 3 の計測（[benchmarks.md](../../docs/benchmarks.md#規模の上限phase-3)）では、256 モジュール × 256 ジェネリック関数（65,536 特殊化）で `--emit llvm` だけでも 4.56 s・RSS 1.38 GiB に達しており、これを `-O3` にかけると重複特殊化の数だけ LLVM の最適化コストが比例増大する。

## 変えてはいけない意味

- すべての演算結果・評価順序・トラップ種別と報告位置（`--trap-info`）・所有権解放順序。
- 公開 ABI シンボル（`@tz_*`・`@main`・`@tsuzuri_*`・Objective-C export 実装）およびホストに渡す `@tz.callback.*` の独立性。
- `-g` 指定時のデバッグ情報（関数名・ファイル・行番号・ローカル変数表示・LLDB の関数値フォーマット）。

## 仕様

### 前提とする他チケットのインターフェース

- `PB07`: `src/llvm_split.rs` の関数定義パースと SCC 正規化ハッシュアルゴリズム。
- `PM02`: クロージャ記述子 `@tz.desc.*` とアダプタ `@tz.apply.<symbol>.<arity>` の命名規則。

### 後続に提供するインターフェース

- 単一モジュール IR に対する決定的関数重複除去関数 `llvm::deduplicate_generated_functions(ir: &str) -> String`（または `emit_program` 内での直接統合）。

### 適用規則

1. **対象ビルド**: `-O1`・`-O2`・`-O3`・`-Os`・`-Oz` の `build` / `run`（native および WASM）。`--emit llvm` にも適用するか、`build_complete` の Clang 渡し直前（または `emit_program` 内）で適用するかは D1 で統一する（`--emit llvm -O3` でも最適化前の重複除去済み IR が見える方が検査しやすいが、既存 IR テストへの影響範囲を手順 1 で確認して決める）。
2. **対象外の関数（絶対に統合しない）**:
   - 生成関数マーカーを持たない通常の関数（`@tz.fn.<Module>.<name>` で `$mono.`・`$lambda.` 等を含まないもの）と公開ラッパー（`@tz_*`・`@main`・`@tsuzuri_*`）。
   - `@tz.callback.*` および `@tz.objc.*`（ホスト側が関数アドレスを識別子として扱う可能性があるもの）。
   - `-g`（`debug_info == true`）のビルド全体（D3）。
3. **決定性**:
   - 統合後に残す代表関数名（または内容ハッシュ名）と定義の並び順は、入力にのみ依存して byte 単位で決定的にする（最初に出現した定義の位置に残し、2 個目以降の同一定義を除去して参照を最初の定義名へ書き換える方式なら、既存の通し番号体系や可読性も大きく崩れない）。

## 設計

1. **`llvm_split.rs` からの共通化、または代表名への書き換え**:
   - 単一モジュールでは別 unit とのキャッシュ安定性のために全関数をハッシュ名へ改名する必要はない。**「SCC の葉（callee）から順に呼び出し先を正準化した本文でキーを引き、既出と完全一致したら既出の最初のシンボル名へ統合（2 個目以降の `define` を削除）する」** だけでよい。
   - これにより、重複が 1 つもないプログラムでは **IR が 1 byte も変わらない** という極めて強い性質が得られる！
2. **クロージャ記述子 `@tz.desc.*` と `tz.apply.*` の連動**:
   - 関数 `@F2` が `@F1` に統合されたら、`@F2` 用の飽和適用アダプタ `@tz.apply.F2.<k>` も `@tz.apply.F1.<k>` に統合でき、同一内容になった `@tz.desc.*` 定数も 1 つにまとまる。
3. **インライン展開への影響確認**:
   - LLVM のインライナーは `internal` 関数の「残りの呼び出し箇所が 1 つだけ（last call site）」のときに非常に積極的なボーナスを与える。元は別々だった 1 回呼び出しの大きめの関数が 10 個統合されて 10 回呼び出しの 1 関数になると、「単一呼び出しボーナス」が消えてインライン展開されなくなるケースが稀にある。手順 3 で `benchmarks/` 全種目の実行速度を測り、もし該当ケースがあれば関数サイズ（行数／命令数）で統合対象を絞るか確認する。

## 実装手順

1. **変更**: なし（削減量の事前計測）。**内容**: `examples/`・`benchmarks/`・`tests/fixtures/`・合成 200/1,000 モジュール・G17 特殊化ベンチマークの `-O3` IR に対し、対象となる生成関数の総数と重複除去可能数（関数数・IR バイト数）を集計する。**確認**: 集計表をチケットに記録する。
2. **変更**: `src/llvm_dedup.rs`（新規、または `src/llvm_split.rs` 内の共有関数）と `src/llvm.rs` / `src/driver.rs`。**内容**: 重複がないときは入力をそのまま返し、重複がある生成関数だけを最初の出現シンボルへ SCC ボトムアップで統合するパスを実装する（`-g` 時は無効）。**確認**: T0・T1、重複のないプログラムで IR 差分が 0 byte であること、重複のあるプログラムで IR が `clang -O3` を警告なしで通ること。
3. **変更**: なし（ビルド速度・実行速度・サイズ計測）。**内容**: ジェネリック多用プロジェクト・PX03 200/1,000 モジュール・`benchmarks/` 全種目で `-O3` ビルド時間・`metrics.mjs size`・実行時間を 9 標本交互計測する。**確認**: 実行速度の退行が 0 件であり、重複を含むプロジェクトでビルド時間と `__text` / WASM `CODE` サイズが減少すること。
4. **変更**: `tests/polymorphism.rs`・`tests/size.mjs`。**内容**: 同一レイアウトの異なる型に対するジェネリック関数実体や同一ラムダが統合されること、`FnPtr` コールバックや `-g` ビルドや異なる `--trap-info` 位置を持つ関数は統合されないことを検証するテストを追加する。**確認**: 全テストスイート通過。
5. **変更**: `docs/architecture.md`・`docs/benchmarks.md`・`_perfs/README.md`。**内容**: 仕様と計測結果を記録する。**確認**: T2 の全チェック通過。

## テスト計画

- 単体テスト:
  - 異なるレコード名だが同一 LLVM 型になる参照／ポインタ操作の `$mono` 関数が 1 つに統合されること。
  - 相互再帰する生成関数ペアの同型コピーが SCC 単位で統合されること。
  - `@tz.callback.*`、公開 `@tz_*`、`--trap-info` で異なる位置番号を持つ関数、`-g` ビルドの関数が統合されないこと。
- E2E テスト: `features`・`control`・`computations`・`strings`・`json`・`host_imports`・`debug_info` が native / WASM × `-O0` / `-O3` で全件通ること。

## ドキュメント

- `docs/architecture.md`: 「多相性」または「LLVM」の節に、生成関数の同一 IR 本文統合の条件と除外対象（`-g`・コールバック）を記載する。
- `docs/benchmarks.md`: 関数数・バイナリサイズ・`-O3` コンパイル時間の前後比較を記録する。

## 受け入れ条件

- ジェネリック多用プロジェクト（G17 特殊化ワークロードや `json` / コレクション系ベンチマーク）で、Clang `-O3` に渡る関数数と `-O3` コンパイル時間およびコードサイズ（`__text` / WASM `CODE`）が明確に減少すること。
- 重複する生成関数を持たないプログラムで、統合パスのオーバーヘッドが `emit` 段の 3% 以下であり、出力 IR が 1 byte も変わらないこと。
- `benchmarks/` の全実行速度ベンチマークで退行がないこと。
- T1・T2 がすべて通ること。

## 落とし穴

- **LLVM の単一呼び出しインラインボーナス**: 「設計」3 のとおり、巨大な生成関数がちょうど 1 回ずつ呼ばれていた場合に統合でインライン展開が止まらないか、必ず `benchmarks/computations` と `benchmarks/apps` で実行時間を照合すること。
- **属性グループ `#N` やメタデータ `!N` の違い**: `range_flags` やループメタデータ番号 `!N` が関数ごとに異なる番号を持っていても意味が同じ場合と、本当に属性が違う場合がある。最初は安全側（正規化したローカルメタデータまたはメタデータなし一致）で判定し、異なる属性を持つ関数を決して混ぜないこと。

## 対象外

- ユーザーが別名で書いた 2 つのトップレベル関数（`fn foo x = x + 1` と `fn bar x = x + 1`）の統合（スタックトレースやシンボル名の直感を保つため統合しない）。
- 異なるポインタオフセットや異なる要素サイズを持つ型の汎用ボクシング化（実行速度を落とす型消去は開発方針に反するため絶対に行わない）。

## 決定事項

- **D1（要承認）**: `-O1`〜`-O3`・`-Os`・`-Oz` のビルドにおいて、同一本文の生成関数を初出シンボルへ統合する（重複がない入力は無変更）。
- **D2（既定案）**: ホストへ渡す C 関数ポインタラッパー（`@tz.callback.*`・`@tz.objc.*`）およびユーザー定義の非生成関数は統合対象から除外する。
- **D3（既定案）**: `-g`（`--debug-info`）有効時はブレークポイントと行番号の 1 対 1 対応を保つため統合を行わない。

## 実装と検証（2026-12-03）

### 実装した範囲

実装手順 1〜5 のすべて（チケットに Phase の区分はない）。

- `src/llvm_dedup.rs`（新規。`src/llvm_split.rs` の子モジュール）: `llvm::deduplicate_generated_functions(ir: &str) -> Option<String>`。PB07 の解析器（`parse`）・強連結成分・正規化（`Builder::hash_text`）を再利用する。同一の生成関数がなければ `None`（入力をそのまま使う）。
- `src/driver.rs`: `build_complete` の emit の直後に適用する。条件は `-O0` 以外、`-g` なし、`--lto full`、`--emit header` と kernel 以外。
- `src/llvm_split.rs`: `parse_function` が関数本体の終端を `}` の探索で見つける。`first_symbol` は最初の symbol で走査を止める（どちらも結果は同じ。PB07 の分割も速くなる）。

### チケットから外れた判断

1. **統合の基準に「通し番号を除いた名前が同じ」を足した**（PB07 が実際に統合する範囲と同じ）。本文だけで判定する最初の実装は、`Map.locate.$mono.N` と `Set.locate.$mono.M` のように名前の違う具体化も統合した。`--trap-info` のバックトレースは `.$mono.<数>` を外した名前を表示するので、別の関数の名前が出る（停止条件 S3 に当たる）。基準を足した後の削減量が「実装と検証」の値である（`tests/fixtures/` の関数の削減は、本文だけの基準の −15.2% に対して −10.6%）。
2. **結果の型は `Option<String>`**（チケットは `String`）。重複のないプログラムで数十 MB の IR を複製しないため。
3. **D1 の適用位置**: driver の emit の直後に統一した。`--emit llvm` が書く IR も統合後のもので、Clang が読む IR と一致する。影響を受けた既存のテストは 2 つである。`tests/size.mjs` の PM02 の節（`-O0` の IR が `-O3` と inline 属性以外同一という検査）は、`-O0` の比較を「生成関数の定義を除き、通し番号を持つ名前を同一視したテキストが一致」に改めた。`-Os`・`-Oz` と `-O3` の完全一致の検査はそのまま通る。`tests/computations.mjs` の PR03 の検査（300 本の Maybe の連鎖が特殊化の予算 1,024 を使い切る）は、既定の水準の IR の `tz.specialized.*` の定義を数えていたので、`-O0` の IR で数えるようにした（予算の消費は水準に依らず、基準のコンパイラでも `-O0` と既定で同じ 1,024。変更後の既定の水準は、同一の worker を統合して 268）。
4. **残す定義は強連結成分の順（callee が先）で最初に現れたもの**。ほとんどの場合テキストで最初の定義だが、保証はしない。結果は入力のテキストだけで決まる。
5. **アダプタの名前**: 呼び出す関数が統合されたアダプタは、残った関数の名前に `.<index>` を付けた名前にする（残った関数がその index のアダプタを持たないとき、定義の名前も付け替える）。PB07 と同じ規則で、LLDB の整形（`scripts/lldb/tsuzuri_lldb.py`）が名前から関数を引けるようにする。`tests/debugger_static.mjs` は変更していない（`-g` では統合せず、この検査は記述子の形だけを見る）。
6. **計時の段を足していない**（`TSUZURI_TIME_PASSES` の段の名前はテストと文書が固定している）。パスの時間は `emit` 段に含まれる。計測は一時的な計装で行い、コミットしていない。
7. **事前の絞り込みを 3 段にした**（名前、名前を除いたテキストの hash、名指す関数の列の hash）。重複のないプログラムで、アダプタ（本文は呼び出し先の名前だけが違う）を正規化と SHA-256 の前に外す。鍵の混合は、表の hash（`Fx`）では語の境界をまたぐ 2 byte の違いが打ち消し合って定数の違うラムダが同じ鍵になったので、語ごとに全ビットへ広げる混合にした。

### 受け入れ条件の結果

| 条件 | 結果 |
| --- | --- |
| ジェネリック多用プロジェクトで、Clang に渡る関数数・`-O3` コンパイル時間・コードサイズが明確に減る | 関数数と時間は達成（特殊化 64 × 64: 関数 20,875 → 589、`tool.clang` 5,545 → 1,893 ms、全体 7,519 → 3,702 ms。最小〜最大が前後で重ならない）。コードサイズは、inline されない具体化を持つプロジェクトの wasm32 で達成（`CODE` 123,854 → 27,085 byte）。Windows の native の `.text` は不変（`lld-link` の ICF が以前から畳んでいた）。macOS・Linux の `__text`・`.text` は未計測 |
| 重複のないプログラムで、パスが `emit` 段の 3% 以下で、IR が 1 byte も変わらない | IR は byte 単位で同一（達成）。**時間は未達**: 7.6 MB の IR で 15.2 ms（`emit` 段 330〜364 ms の 4.2〜4.6%、`-O3` のビルド全体の 0.3%）。大半は IR のテキストの解析で、[PB22](../PB22-single-pass-ir-emission-without-post-scans.md) に追記した |
| `benchmarks/` の全実行速度ベンチマークで退行がない | 達成。21 プロジェクトのうち 10 は IR が不変、11 は `-O3` の機械語が関数単位で同一（`control` は重複していたアダプタ 2 個がなくなるだけ）。実行時間の計測は、runner が Windows のホストで動かないので行っていない |
| T1・T2 がすべて通る | 下の「実行した検証」 |

停止条件: S1（全体が速くならない）は当たらない（重複のないプログラムの増分は 15 ms、ビルド全体の 0.3%）。S2（inline の判断の悪化）は当たらない（上の表）。S3（LLDB の整形・スタックトレース）は、判断 1 と 5 で避けた。

### 計測

機械は Windows 11 x64（AMD Ryzen AI 7 PRO 350、16 論理コア）、LLVM/Clang 22.1.8、release ビルド、基準は `main` の `8e7debc0`。表と条件は [docs/benchmarks.md](../../docs/benchmarks.md#pb15-同一生成関数の統合)。

- 手順 1（削減量）: `examples/` 9 プロジェクトで関数 1,046 → 1,044、`benchmarks/` 21 で 6,520 → 6,105（−6.4%）、`tests/fixtures/` 171 で 101,329 → 90,623（−10.6%、IR −3.1%）、PX03 合成 200 で 11,980 → 10,781（−10.0%）、合成 1,000 で 56,201 → 51,690（−8.0%）、特殊化 64 × 64 で 20,875 → 589（IR 13.8 → 2.8 MB）。
- 手順 3（時間）: 特殊化 64 × 64 は Clang 0.34 倍・全体 0.49 倍、大きい具体化 8 × 16 は Clang 0.50 倍・全体 0.60 倍。PX03 合成 200・1,000 は中央値で Clang 0.98 倍・0.82 倍だが、最小〜最大の幅が前後で重なり、速くなったとは読めない。
- G17 Phase 3 の `m × n` の生成器はリポジトリにないので、同じ規則（`Shared.tz` の `n` 個のジェネリック関数を `m` 個のモジュールの record で呼ぶ）で作った。配列の長さだけを読む本体なので、統合の効果が最も大きく出る形である。

### 実行した検証

Windows 11 x64（LLVM/Clang 22.1.8）で実行した。基準は `main` の最新の `ci.yml`（成功）。

- `cargo fmt --all -- --check`、`cargo clippy --locked --workspace --all-targets -- -D warnings`: 差分・警告 0 件。
- `cargo nextest run --locked --workspace`: 3,932 件が通過（4 件は skip）。`llvm::split` の単体テスト 38 件（統合パスの 6 件と、解析器を変えた分割の既存のテスト）と `suite_types` の `polymorphism::` 41 件（PB15 の 5 件）を含む。
- `node tests/features.mjs target/debug/tsuzuri <スイート>` を 98 スイートについて 1 つずつ: 96 が通過（native／WASM、`-O0`／`-O3`）。`debug_output` と `stdlib` は Windows のホストでのテストの問題で、基準のコンパイラでも同じ箇所で失敗する（[G52](../../_features/_completed/G52-features-suite-on-windows-host.md)）。`sync_types` は 1 回、検査の後の一時ディレクトリの削除で `EPERM` になり、再実行の 2 回は通過した（G52 に記録）。
- `node tests/size.mjs target/debug/tsuzuri.exe`: 20 節が通過（PB15 の節: `-O0`・`-g` は全定義、`-O1`〜`-O3`・`-Os`・`-Oz` は 1 定義、native の 6 水準と wasm32 の実行結果が参照値と一致）。
- `node tests/codegen_units.mjs`・`examples.mjs`・`llvm_handoff.mjs`・`trap_return.mjs`・`domain.mjs`・`prebuilt_runtime.mjs`・`cache.mjs`・`parallel_frontend.mjs`（dev binary）: 通過。
- `--features fast-backend` の dev binary で `node tests/fast_backend.mjs`（既定・`inventory`・`programs`）: 通過（解析器を共有する `--backend fast` の unit 分割）。
- `node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs`、`node scripts/check-links.mjs`、`node scripts/check-guide-lite.mjs`、`node scripts/repo-kb.mjs verify`、`node scripts/check-pr-ready.mjs`: 通過。
- CI（PR #181、`ci:targets`）: 1 回目の実行で `ci.yml` の `suites` の `Computation expressions` だけが失敗した（上の `tests/computations.mjs` の検査。Windows のホストではその手前のホストの C のリンクで止まるので、手元で見つけられなかった）。`lint`・`build-tests`・`rust` 1/4〜4/4、`docs`、`repo-kb`、`check-spec`、`targets` の 3 ホスト（darwin-arm64・linux-x64・linux-arm64 の `suites`・`fast`・`strings-tools`・`tests-*`）は成功。検査を直した後の結果は PR に記録する。
- この機械で実行できなかったもの: `tests/control.mjs`・`computations.mjs`・`strings.mjs`・`json.mjs`・`host_imports.mjs`（ホストの C を `-lm`・`-pthread` でリンクする）、`debug_info.mjs`（`llvm-dwarfdump` がない）、`debugger_static.mjs`（`lldb` がない）。基準のコンパイラでも同じ箇所で止まる。CI の Linux の `suites` が確かめる。
- 計測のコンパイラは release ビルド（基準 `8e7debc0` と変更後）。計測用の環境変数の計装は、計測したバイナリだけにあり、コミットしていない。

### 更新した文書と変更ファイル

- コンパイラ: `src/llvm_dedup.rs`（新規）、`src/llvm_split.rs`、`src/llvm.rs`、`src/driver.rs`
- テスト: `src/llvm_dedup.rs` の単体テスト 6 件、`tests/polymorphism.rs`（5 件）、`tests/size.mjs`（PM02 の節の `-O0` の比較、PB15 の節）、`tests/computations.mjs`（PR03 の予算の検査を `-O0` の IR で数える）
- 文書: `docs/architecture.md`・`docs/architecture/02-build-cache-and-platform.md`（「単一モジュールでの同一生成関数の統合（PB15）」）、`docs/language.md`・`docs/language/01-overview-and-declarations.md`（同一生成関数の統合の段落）、`docs/benchmarks.md`（「PB15 同一生成関数の統合」）、`README.md`（`tests/size.mjs` の説明）、`_perfs/README.md`
- `Tsuzuri-Reference`: 更新なし。フラグ・環境変数・診断・言語の意味は変わらず、同リポジトリのページは生成 IR の関数の集合を記述していない（`docs/compiler/options.md`・`cli.md` を `TSUZURI_CODEGEN_UNITS`・`--lto`・`--emit llvm` で検索して確認）
- 起票: [G52](../../_features/_completed/G52-features-suite-on-windows-host.md)（`tests/features.mjs` の `debug_output`・`stdlib` が Windows のホストで失敗する。基準のコンパイラでも同じで、PB15 とは無関係）。[PB22](../PB22-single-pass-ir-emission-without-post-scans.md) に、このパスの解析の時間を追記
