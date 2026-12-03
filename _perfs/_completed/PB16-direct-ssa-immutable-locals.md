# PB16: 非借用・不変 Copy 束縛の直接 SSA 出力による冗長な entry `alloca` の削減

| 項目 | 内容 |
| --- | --- |
| ID | PB16 |
| 分類 | ビルド速度・メモリ（生成 IR サイズ縮小、Clang `SROA` 負荷軽減、`--backend fast` の翻訳高速化と `-O0` フレーム縮小） |
| 優先度 | P2 |
| 規模 | L（Phase 1 はスカラー／小 `Copy` 型の不変・非借用束縛と引数の直接 SSA 化、Phase 2 は `-g` デバッグ情報（`llvm.dbg.value`）対応と対象型の拡張） |
| 依存 | [PB05](PB05-fast-debug-backend.md), [PM06](PM06-allocation-elimination.md), [PM09](PM09-stack-and-tail-calls.md) |
| 後続 | – |
| 関連 | [A17](../../_features/_completed/A17-last-use-move.md), [PM10](PM10-std-consume-copies.md), [PB10](PB10-parallel-llvm-emit-and-direct-units.md) |
| 状態 | done（2026-12-03。Phase 1・2） |
| 起票 | 2026-11-30（デバッグ再ビルド・リリースビルド律速の改善検討に基づく起票） |
| 承認 | D1 は 2026-12-03 の依頼による委任で承認済み（既定の生成 LLVM IR から不変・非借用スカラー局所変数の `alloca` / `store` / `load` が消え、生成 IR と `-O0` 機械語が変わる。言語の意味論と `-O3` の計算結果は不変） |
| 改善する劣位 | `src/llvm.rs:6668-6725` の `FunctionEmitter::bind_local` は、再代入も借用も一切されない単純な `let x = a + b` や関数引数であっても、無条件にエントリーブロックへ `%t = alloca <ty>, align 16` を追加して `store` し、参照のたびに `load` 命令を出している。これにより ① 生成 IR の行数・テキストサイズ・コンパイラ RSS が膨らみ、② リリースビルド（`-O3`）では Clang の `SROA`（`mem2reg`）と初期 `InstCombine` が数万関数の `alloca` 昇格を毎回やり直し、③ `--backend fast`（`opt_level=none` の Cranelift / 内蔵 wasm 生成器）では `mem2reg` が走らないため `-O0` のスタックフレームと `load`/`store` 命令数がそのまま肥大化している |
| 手本にする既存実装 | 束縛と局所スロット管理: `src/llvm.rs` の `FunctionEmitter::bind`・`bind_local`・`locals`・`borrowed_locals`。自己末尾呼び出しのループ引数 phi 化: `src/llvm.rs` の末尾再帰 lowering（引数更新とエントリーブロック分離）。高速バックエンドの SSA 値処理: `src/backend/lower.rs`・`src/backend/wasm/lower.rs`（SSA 値ならスタックスロットを使わずレジスタ／WASM local 再利用に乗る） |
| 主な影響ファイル | `src/llvm.rs`, `src/llvm_control.rs`, `src/llvm_debug.rs`, `tests/control.rs`, `tests/debug_info.rs`, `tests/fast_backend.rs`, `tests/tail_recursion.rs`, `docs/architecture.md`, `docs/benchmarks.md`, `_perfs/README.md` |
| 計測対象 | ① ビルド速度・IR 量: PX03 合成 200・1,000 モジュールにおける生成 IR バイト数・行数、`emit` 段時間、Clang `-O0` / `-O3` 時間、`--backend fast` 翻訳時間、最大 RSS。② `-O0` 実行品質: `benchmarks/run-backend-kernels.mjs`（`llvm -O0` と `fast -O0` の 16 種目実行時間とスタックフレームサイズ）、`-O3` ベンチマークの非退行確認 |

## 実装者向け早見

- 範囲: `FunctionEmitter` において、次の条件を **すべて** 満たす局所変数（`let` 束縛、パターン束縛、および自己末尾再帰を持たない関数の値引数）を `alloca` スロットではなく **SSA 値文字列（`ssa_locals: BTreeMap<usize, String>`）** として保持し、参照箇所で `load` なしに直接その SSA 名を返す。
  1. `!local.mutable`（`let mut` でない — 再代入が存在しない）。
  2. `!self.borrowed_locals.contains(&local.id)` かつ、関数内でアドレス取得・場所借用（フィールドの排他／共有借用、スライス基底、`try`/`finally` を跨ぐ可変スロット等）の対象にならない。
  3. `!local.ty.needs_drop(&self.module.types())`（スコープ終了時や早期リターン・`raise` 時のゼロクリア・`drop` スロット走査が不要な純粋ビットコピー型: 整数・浮動小数点・固定小数点・`bool`・`char`・`utf8char`・`unit`・`ref` 参照・生ポインタ・非所有の `Copy` 小型値）。
  4. スタックフレーム寿命管理（`frames` を伴う配列／リストリテラル束縛 `bind_frames`）を持たない。
  5. Phase 1 では `!self.debug_info`（`-g` なしの通常ビルド。`-g` 時は従来の `alloca` + `llvm.dbg.declare` を維持することで DWARF 変数表示と LLDB ステップ実行を 1 ミリも壊さない。Phase 2 で `-g` の `#dbg_value` / `llvm.dbg.value` の要否を判断する）。
- なぜ安全か: Tsuzuri の評価順序は `let` 束縛時点で右辺が完全に評価されて SSA 値 `value`（例: `%t12` やリテラル `42`）が確定しており、上記の条件を満たす変数は定義からスコープ終了まで値が絶対に変化せず、解放処理もアドレス参照も発生しない。さらに SSA 定義は必ずその `let` のスコープ内のすべての使用箇所を支配（dominate）するため、分岐やループの内側で参照されてもそのまま有効な SSA オペランドになる！
- 最初に読む: ① `src/llvm.rs:6668-6750`（`slot`・`bind_local`・`bind`） ② `src/llvm.rs` 内の `self.locals.get` の全出現箇所（参照読み出し・フィールド射影・クロージャ捕捉など） ③ `docs/architecture.md` の「末尾再帰」と「デバッグ情報」。
- 触ってはいけない: `needs_drop` が真の所有値（文字列・配列・リスト・関数値・再帰 union・`Drop` 実装型。これらは move 時のゼロクリアと例外／分岐脱出時のスコープ解放が `slot` アドレスを前提としている）、`let mut`、`borrowed_locals`、自己末尾再帰ループでバックエッジ更新される関数パラメータ。

## 目的

コンパイラが出力する LLVM IR から冗長な `alloca`・`store`・`load` 命令群を根本からなくし、以下を同時に達成する。
1. 生成 IR のテキスト量とコンパイラのメモリ使用量・`emit` 文字列生成コストを削減する。
2. リリースビルド（`-O1`〜`-O3`）で Clang の `SROA` / `EarlyCSE` / `InstCombine` が処理する命令数を減らし、バックエンド最適化時間を短縮する。
3. デバッグビルド（`llvm -O0` および `--backend fast`）の翻訳時間・スタックフレームサイズ・実行速度を改善する（特に Cranelift `opt_level=none` と内蔵 wasm32 生成器では、不要なスタックスロット計算 `add x4, sp, #offset` + メモリ往復がそのまま消える）。

## 着手時の再検討（2026-12-03）

現行 `main`（`8b1be958`）のコードと照合し、起票時（2026-11-30）の記述との食い違いを次のとおり改めた。以下の節と食い違う記述は、この節を優先する。

1. **コードの位置**: `slot`・`bind_local`・`bind` は `src/llvm/emitter_expr.rs` にある（`src/llvm.rs:6668-6750` ではない）。`FunctionEmitter` の構造体の定義だけが `src/llvm.rs` にある。高速バックエンドは `crates/tsuzuri-fast-backend/src/`（`lower.rs`・`wasm/lower.rs`）で、`src/backend/mod.rs` はその再公開である。
2. **引数はすでに phi である**: `FunctionEmitter::emit` は、どの関数も `entry:`（`alloca` だけ）→ `loop:` の形で出力し、`loop:` の先頭で引数を `%pN = phi [ %argN, %entry ], [ 次の値, 自己末尾呼び出しのブロック ]...` として受ける。変更前は、その `%pN` を `bind_local` がスロットへ `store` していた。したがって、引数の SSA 化は `%pN` をそのまま局所変数の値として登録するだけで足り、**自己末尾再帰を持つ関数の引数も対象にできる**（「早見」と「仕様」の「自己末尾再帰を持たない関数の値引数」という限定は不要）。バックエッジの同時更新は phi の意味（同じブロックの phi は入る辺の値を同時に読む）が担う。変更前は実引数がスロットから `load` した新しい値だったが、変更後は `f b a` のような入れ替えで `%p0 = phi [ .., [ %p1, %b ] ]`・`%p1 = phi [ .., [ %p0, %b ] ]` と、phi が同じブロックの別の phi を読む形が出る。LLVM と、高速バックエンドの 2 つの翻訳（Cranelift はブロック引数、wasm32 は「全部の値をスタックに積んでから代入」）は並行代入として扱う。この形をテストで固定する。
3. **`locals` の値はスロットとは限らない**: `for x in xs` の要素と `match` の束縛は、対象の格納場所を指すポインター（別名）を `locals` に入れる。`alloca` と `store` を作るのは `bind_local` だけで、その呼び出し元は ① `let`（`bind`）、② 引数、③ 範囲の `for` のカウンター、④ place でない `match` の対象、⑤ `match` の束縛を値として写す箇所（view でない束縛）、⑥ `PatternStep::Bind` の束縛、の 6 つである。⑥ は alternative ごとに `store` するのでスロットのまま残し（新しい `bind_slot`）、① 〜 ⑤ を SSA 化の対象にする。③ は、反復ごとにスロットへ `store` していたループの phi（`current`。64 bit 未満のカウンターは `narrowed`）を、そのままカウンターの値にする。
4. **`borrowed_locals` はアドレスの取得を表さない**: この集合は「その局所変数の値を解放する責任が呼び出し元にある」ことの記録で（借用するワーカーの引数、所有関数の捕捉、`for`・`match` の別名）、`drop` と複製の判定にだけ使う。SSA 化の対象の型は解放を持たないので、条件 2 の `!self.borrowed_locals.contains(&local.id)` は条件にしない。アドレスの取得は、新しい事前走査 `escape::addressed_locals`（`Borrow`・`BorrowOperand`・`Assign` の place の根の局所変数）で判定する。「設計」の `address_taken_locals` はこの関数である。
5. **OR パターンは phi を作らない**: 複数の alternative を持つアーム（`switch` にならない `match`）の束縛は、変更前から「束縛ごとのポインターのスロット」へ alternative ごとに `store` し、合流のブロックで `load` する（メモリを通る合流）。SSA の値が複数のブロックから合流する箇所はなく、停止条件 S2 に当たる形は生じない。
6. **事前走査が見ない経路の place**: SSA で持つ局所変数の place が要るとき（`switch` にならない `match` がその局所変数を束縛へ別名にする、など）は、`emit_place` がその場で値を新しいスロットへ写して、そのアドレスを返す。対象は不変の束縛で、内部可変性を持つ型は対象外（下の型の一覧）なので、写しを書き換える経路はなく、意味は変わらない。`match` の対象と束縛がそのまま別名になる経路（`switch` になる `match`）は、ポインターではなく値を別名にする（`bind_alias`）。
7. **対象の型（Phase 1）**: `Integer`・`Binary`・`Decimal`・`FixedPoint`・`Simd`・`Bool`・`Unit`・`Char`・`Utf8Char`・`FnPtr`、スライスでない `Reference`、解放を持たない `Handle`（Objective-C の物体と COM のインターフェースは解放を持つので対象外）。どれも LLVM の 1 つのレジスター型（整数・浮動小数点・`ptr`・ベクトル）である。`Rational`（`{ iN, iN }`）・タプル・レコード・共用体・固定長配列は Phase 2 の評価に回す。
8. **`-g`**: `Globals::debug` が `Some`（`-g`。最適化の有無によらない）のとき、事前走査の結果を持たず、全部の束縛がスロットのままになる（D2）。`emit` を通らない補助の関数（`auxiliary`・`io::entry` など）も同じ。
9. **alternative が 1 つのアームの束縛**: `switch` にならない `match`（ガードや入れ子のパターンを持つもの）は、変更前、alternative が 1 つだけのアームでも束縛ごとに「ポインターのスロット」（`alloca ptr`）を作り、`store ptr` と `load ptr` を通していた。alternative が 1 つなら、そのブロックが本体への唯一の道で合流がないので、束縛をそのまま対象の別名にする（`bind_alias`）。これをしないと、値で持つ対象を `| n when n > 4 -> ...` のようなアームが束縛するたびに、6 の「その場の写し」のスロットと `store` が増える。束縛の型によらない（所有値の束縛のポインターのスロットも消える）。OR パターンのアームは 5 のまま。`-g` では、alternative が 1 つのアームも従来どおりスロットを通す。`match` の行の位置を持つ命令がその `store ptr`・`load ptr` だけになる分解（`| (count, sum) -> ...`、`| HashMap { ... } -> ...`）があり、消すと `tests/fast_backend.mjs debug`（`--backend fast -g` の行表を LLVM のものと関数ごとに比べる検査）で 13 関数の行が欠けたためである。
10. **関数値に捕捉される局所変数はスロットのまま（停止条件 S3 への対処）**: 実装の途中の計測で、`benchmarks/control` の `closure_churn` の `-O3` が 17% 遅くなった（`kernels-llvm-O3` を前後交互に 8 回ずつ実行した中央値の最良値で 6.74 → 7.86 ms。機械語は 34 → 62 命令）。原因は LLVM の変換の順序である。`if` の両方の枝が同じ値を捕捉する関数値（捕捉を環境ポインターに直接入れる形）を作るとき、変更前は各枝にスロットからの `load` があり、変更後は枝が `inttoptr` と `insertvalue` だけになる。後者は、最初の `SimplifyCFG` が 2 つの枝を集成体の `select` 1 つにまとめ、その `select` に使用が複数あるため `extractvalue` を枝へ分けられず、インライン後の記述子の読み取り（複製・解放・呼び出しの関数ポインター）が実行時に残る。捕捉される局所変数（`Closure` の捕捉に書かれた `Local`）を `escape::addressed_locals` に含めてスロットを残すと、最適化後の IR は変更前と同じ 31 行に戻る（手で書き換えた IR を Clang で確かめてから実装した）。失うのは、捕捉 1 つにつきスロット 1 つである。
11. **テストの置き場所**: スロットの有無を調べる Rust のテストは、新しい `tests/direct_locals.rs`（`suite_codegen`）にまとめる（「主な影響ファイル」の `tests/control.rs` には IR のスロットを数える補助がない）。自己末尾再帰の phi は `tests/tail_recursion.rs`、高速バックエンドの実行は `tests/fast_backend.rs`、native・WASM の `-O0`・`-O3` の実行結果は `tests/features.mjs` の `direct_locals`（fixture は `tests/fixtures/direct_locals/`、期待値は BigInt のモデル）に置く。

## 着手条件と停止条件

### 着手条件

- `PB05`・`PM06`・`PM09` が `done` であること。
- D1 の承認を得ていること（試作による IR 削減率とビルド／カーネル時間の計測は承認前に行ってよい）。
- 手順 1 のベースライン計測を `target/perf/PB16-before/` に保存していること。

### 停止条件

- **S1**: ある式形（例: 構造体／タプルのフィールド射影が GEP ポインタを前提にしている箇所）で SSA 値とメモリポインタの前提が衝突する場合、無理にポインタへ書き戻さず、**まずは GEP を必要としない純粋な単一 LLVM 値型（整数・浮動小数点・固定小数点・`bool`・`char`・参照 `ptr`・ハンドル `ptr`・SIMD ベクトル）だけに限定する**（構造体 `extractvalue` への拡張は別段にする）。
- **S2**: SSA 値が定義ブロックに支配されない参照箇所（LLVM の dominance エラー `Instruction does not dominate all uses!`）が 1 件でも発生した。`match` の OR パターン等で複数ブロックから合流する束縛がある場合は phi を組むか、その束縛を `alloca` のまま残すこと。
- **S3**: `-O3` の実行速度ベンチマークが退行する、または native / WASM × `-O0` / `-O3` の差分テストで 1 件でも不一致が出る。

## 現状と計測

- [benchmarks.md](../../docs/benchmarks.md#pb05-デバッグビルド用の高速バックエンド) の生成コード確認のとおり、`examples/hello` のような 2 引数の単純な関数 `sum` でも、エントリーブロックに 16-byte 整列の `alloca` スロットが並び、`llvm -O0` でループ 1 周あたり load 6・store 4、`--backend fast` でもスロットアドレス計算 `mov x3, sp` / `add x4, sp, #0x10` と load/store が出ている。
- 合成 1,000 モジュール（約 36.9 MB の IR）では、算術・ループ境界・一時束縛の `alloca` + `store` + `load` の 3 行組が全関数に大量に出力されている。

## 変えてはいけない意味

- 左から右への評価順序、短絡評価、トラップの発火順序と位置（`current_span`）。
- 自己末尾再帰（self tail call）における「全実引数を現在の引数で評価し終えてからバックエッジで同時更新する」意味論（自己末尾再帰関数のパラメータは既存のループ頭部 `phi` または専用スロットの仕組みを壊さないこと）。
- 所有値の move ゼロクリアとスコープ終了／`try` `raise`／`break`／`musttail` 前の `drop` 順序。
- `-g`（`--debug-info`）ビルドでの LLDB 変数検査とステップ実行位置（G16 D7: `let` 宣言行で止まる挙動）。

## 仕様

### 前提とする他チケットのインターフェース

- `PB05`: `src/backend/` の SSA 命令パーサーと wasm32 local 割り当て器。
- `PM06` / `PM09`: エントリーブロック `alloca` と `MAX_FRAME_BYTES`、寿命マーカー、`musttail` の規則。

### 後続に提供するインターフェース

- なし（`llvm::emit` の出力 IR がそのままスリムになる）。

### Phase 分割

| Phase | 内容 |
| --- | --- |
| Phase 1 | `-g` なしのビルドにおいて、スカラー／ポインタ／ベクトルの単一 LLVM レジスタ型を持つ不変・非借用 `let` 束縛・単純パターン束縛・（非自己再帰関数の）値引数を直接 SSA 値として保持する |
| Phase 2 | ① 小さな不変 `Copy` 集成体（タプル・数値ペア・`r64` 等）での `extractvalue` 直接読み出しの評価、および ② `-g` ビルドでも `-O1` 以上（または `llvm.dbg.value` 対応範囲）で SSA 化するか、`-g -O0` はデバッガでのスタック変数安定表示のために `alloca` を維持するかの検証・確定 |

## 設計

1. **`FunctionEmitter` の 2 層マップ**:
   - 既存の `locals: BTreeMap<usize, String>`（`ptr` スロット名を持つ）に加え、`ssa_locals: BTreeMap<usize, String>`（SSA オペランド文字列、例 `"%t5"` や `"0"` を持つ）を導入する。
   - **事前走査 `address_taken_locals(&function.body)`**: `borrowed_locals` に加え、`Assign` の左辺・GEP を伴う場所アクセス・OR パターン等の複数定義合流束縛を集め、それらに含まれず `!local.mutable && is_direct_ssa_type(&local.ty) && !self.debug_info` を満たす `Local` だけを `ssa_locals` に入れる。
2. **パラメータの扱い**:
   - 自己末尾再帰を行う関数のパラメータは、すでにループ先頭の `phi` として SSA 化されている箇所と `bind_local` を通る箇所がある。自己末尾再帰しない関数の対象パラメータは `%argN` をそのまま `ssa_locals` に登録するだけで、プロローグの `alloca` と `store` が完全に消える。
3. **参照箇所の解決**:
   - `TypedExprKind::Local(id)` を評価するとき、まず `ssa_locals.get(&id)` を見て、あれば `load` 命令を 1 行も出さずにその文字列を返す。なければ従来の `locals` スロットからの `load`（または所有権移動処理）を行う。

## 実装手順

1. **変更**: なし（ベースライン計測）。**内容**: PX03 合成 200・1,000 モジュールの `--emit llvm` サイズ・時間、`build -O0` / `-O3` 時間、`benchmarks/run-backend-kernels.mjs`（native / wasm32 の `llvm -O0`・`fast -O0`・`llvm -O3`）を `target/perf/PB16-before/` に記録する。**確認**: ベースライン値が保存される。
2. **変更**: `src/llvm.rs`・`src/llvm_control.rs`（Phase 1）。**内容**: `is_direct_ssa_type` と `address_taken_locals` を実装し、条件を満たす束縛・パラメータを `ssa_locals` で直接解決する（`-g` 時は既存の `bind_local` を維持）。**確認**: 全生成 IR が `clang -O0` / `-O3` の LLVM ベリファイアと `backend::read_module` を通り、T0・T1 が緑になること。
3. **変更**: `tests/control.rs`・`tests/fast_backend.rs`・`tests/tail_recursion.rs`。**内容**: 不変スカラー束縛で `alloca` が出ないこと、`let mut`・`ref` 借用・所有値・`-g` ビルド・自己末尾再帰の遅延加減算では既存の不変条件が守られることの単体テストを追加し、既存 IR パターン検査テストの該当箇所を更新する。**確認**: 全 Rust テストと `features`・`control`・`fast_backend`（`programs`・`wasm`・`parity`）・`debugger` スイートが通ること。
4. **変更**: Phase 2 の評価と実装（効果がある範囲のみ）。**内容**: `extractvalue` で読める小 `Copy` 集成体への拡張と `-g` `-O3` の扱いを計測して判断する。**確認**: `tests/debug_info.rs`・`tests/debug_info.mjs`（`llvm-dwarfdump --verify`）が通ること。
5. **変更**: `docs/architecture.md`・`docs/benchmarks.md`・`_perfs/README.md`。**内容**: IR 削減率・ビルド時間・`fast -O0` カーネル実行速度・フレームサイズの比較表を記録し、`docs/architecture.md` の局所変数配置の説明を更新する。**確認**: T2 の全チェック通過。

## テスト計画

- **LLVM dominance / IR 検証**: `if`/`else`、`match`（複数アーム・ガード付き・ネスト）、`while`、`for`、`try`/`with`/`finally`、クロージャ捕捉、自己末尾再帰、相互再帰（`musttail`）の全組み合わせで Clang と `--backend fast` の検証器が 1 件もエラーを出さないこと。
- **評価順序・副作用テスト**: `let a = side_effect 1; let b = side_effect 2; b - a` のように、SSA 化によって定義時点で評価した値が、参照順序が逆でも元の評価順序のまま使われること（SSA 値は束縛時点で既に確定しているため保たれるが、リテラルや式の遅延展開を混ぜないことをテストで固定する）。
- **デバッガ互換性テスト**: `-g -O0` でローカル変数の `frame variable` と行単位ステップ実行（G16 D7）が従来どおり動作すること。

## ドキュメント

- `docs/architecture.md`: 「デバッグ情報」および「LLVM」「末尾再帰」の節にある「ローカル変数のエントリーブロックにおける `alloca`」の記述を、「可変・借用対象・Drop 対象・`-g -O0` のローカル変数はエントリーブロックの `alloca` に配置し、それ以外の不変 `Copy` スカラー束縛は直接 SSA 値とする」に更新する。
- `docs/benchmarks.md`: IR サイズ・ビルド時間・`-O0` / `fast` カーネル速度・スタックフレームサイズの前後比較を記録する。

## 受け入れ条件

- 合成 200・1,000 モジュールの生成 IR バイト数と `alloca` 命令数が **20% 以上削減** されること。
- `benchmarks/run-backend-kernels.mjs`（`fast -O0` および `llvm -O0`）の合計時間とオブジェクト／フレームサイズが改善または同等であり、`-O3` 実行速度に退行がないこと。
- native / WASM × `-O0` / `-O3` の全 E2E テストと `--backend fast` parity テストが 100% 一致すること。
- T1・T2 がすべて通ること。

## 落とし穴

- **G16 D7（`-g` のステップ実行位置）**: `bind_local` のコメントにあるとおり、`-g` では `let` 束縛の `store` 命令に宣言位置の `!dbg` を付けることで、右辺が定数でもデバッガがその `let` 行で止まるようにしている。`-g` で `store` を消すと定数束縛行をデバッガが飛び越すため、Phase 1 で `!self.debug_info` を条件にしておくことが非常に重要である。
- **一時所有値の延命（`forget_temporary`）**: `bind_local` の先頭にある `self.forget_temporary(value)` は、右辺が作った一時値をスコープの一時解放リストから外す処理である。`needs_drop` が偽の型では一時解放リストに入らないはずだが、`bind_ssa_local` でも念のため不変条件（`debug_assert!(!local.ty.needs_drop(...))`）を明示すること。
- **OR パターン（`| P1 | P2 ->`）の束縛**: 複数のパターン枝から合流して同じ `LocalId` に束縛される変数は、単一の支配ブロックで定義されないため `alloca` の対象に残すこと。

## 対象外

- `let mut` 変数の完全な SSA 構築（Cytron の dominance frontier / phi 挿入アルゴリズムのコンパイラ側再実装）。可変変数は数が限られており、分岐合流での phi 生成は複雑さとバグリスクが高いため対象外とする。
- 所有値（`needs_drop` 型）のレジスタ保持（move ゼロクリアと例外／早期脱出時のスコープ解放機構を維持するため対象外）。

## 決定事項

- **D1（承認済み。2026-12-03）**: `-g` なしのビルドにおいて、不変・非借用・非 Drop の単一 LLVM 値型ローカル変数を直接 SSA 値として出力する。利用者の 2026-12-03 の依頼（未着手チケットの実装で、設計判断は最善の選択肢を自律的に採用してよい）による委任で承認済みとして扱った。既定の生成 IR と `-O0` の機械語が変わり、言語の意味と `-O3` の計算結果は変わらない。
- **D2（既定案。Phase 2 ② で確定）**: `-g`（`--debug-info`）有効時は G16 D7 のステップ実行位置と `llvm.dbg.declare` による確実な変数表示を守るため、最適化の水準によらず、従来の `alloca` 出力を維持する。
- **D3（既定案）**: 既存テスト（`tests/control.rs` 等）のうち、最適化の主眼ではなく「従来の `alloca` 出力テキストそのもの」に依存していた IR 文字列検査があれば、「既存テストへの影響」として手順 3 で新しい SSA 出力に合わせて更新し、意味的な検査はすべて維持する。

## Phase 2 の評価と判断（2026-12-03）

Phase 2 は「計測して、効果のある範囲だけを実装する」段である。2 つとも計測し、どちらも**不採用**にした（Phase 1 の範囲と、決定事項 D2 がそのまま確定する）。

### ① 小さい不変の集成体を値で持ち、フィールドを `extractvalue` で読む: 不採用

- **試作**: タプル・レコード・`r64`／`r128` のうち、解放を持たず、内部可変性がなく、配置の上限が 64 bytes 以下の不変の束縛を値で持ち、その局所変数を根にする `Field` の連鎖の読み取りを `extractvalue` にした（環境変数で切り替える試作。コミットしていない）。それ以外の place の利用（添字、共用体のタグと payload、OR パターンの別名）は、Phase 1 と同じ「その場の写し」に落とした。
- **計測**（`examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` を持つ 202 project の `--emit llvm`。Phase 1 と試作の両方で出力できた 195 project の合計。再検討 10 の「捕捉される局所変数はスロットのまま」を入れる前のコンパイラで測った）:

  | 指標 | Phase 1 | Phase 1 + 試作 | 差 |
  | --- | ---: | ---: | ---: |
  | `alloca` | 57,405 | 55,529 | −3.3% |
  | `load` | 233,932 | 230,397 | −1.5% |
  | `store` | 225,429 | 223,553 | −0.8% |
  | IR の bytes | 151,709,091 | 151,326,732 | −0.25% |

  `alloca` が減った project は 86、**増えた project が 3**（`benchmarks/tzroutine` 185 → 209 など。同じ集成体の place を複数回取る関数で、その場の写しが回数分できる）、**出力できなくなった project が 7**（値で持つレコードのフィールドの共用体を `match` すると、タグの読み取りが格納場所を要求する。試作の未対応の経路）。
- **判断**: Phase 1 が同じ 202 project で `alloca` を 122,706 → 63,297（−48.4%。最終のコンパイラ）にしたのに対し、追加の効果は残りの 3.3%（IR の bytes は 0.25%）である。製品にするには、(a) 値として読む文脈だけを数える事前走査（増える 3 project の形を除く）、(b) 共用体のタグと payload を値から読む経路（tag と payload の型が case ごとに違う `General` の配置は、payload を読むたびに結局メモリへ写す）、(c) 高速バックエンドがメモリにない大きな集成体の値を phi に渡せない制約（`E2002`）の確認が要り、Phase 1 の全体より大きい変更になる。停止条件 S1（GEP を前提にする式形と衝突するなら単一 LLVM 値型に限定する）のとおり、対象は単一のレジスター型のままにする。
- 残っているスロットの内訳（最終のコンパイラ。202 project、63,297）: 所有値（文字列・配列・リスト・関数値など）20,856、共用体 16,156、レコード 11,070、スカラー 9,262（可変・貸し出し・捕捉・`PatternStep::Bind`）、タプル 2,388、ポインター 1,363、固定長配列 1,076、表示用などの byte の buffer 1,066、その他 60。共用体とレコードのスロットの多くは、構築の途中の一時領域と、解放を持つ値である。

### ② `-g` のビルドでの SSA 化: 不採用（D2 を確定）

- **計測**（合成 200 モジュール、`--emit llvm -O0`）:

  | 出力 | 変更前の IR の bytes／`alloca` | 変更後の IR の bytes／`alloca` | `llvm.dbg.declare` |
  | --- | ---: | ---: | ---: |
  | `-g` なし | 8,400,267／21,697 | 7,154,468／6,664 | – |
  | `-g` | 18,393,278／21,697 | 18,393,278／21,697（byte 単位で同一） | 13,848（前後で同じ） |

  `-g` の IR は `-g` なしの 2.2 倍で、大半はメタデータである。`-g` で同じ束縛を値にしても、消せる text は高々 1.25 MB（`-g` なしで消えた量。`-g` の IR の 6.8%）で、名前のある 13,848 個の変数には `llvm.dbg.declare` の代わりに、束縛ごとの `llvm.dbg.value`（位置つき）が要る。差し引きの IR の量はほぼ変わらない。
- **`-g -O0`**: スロットの `store` が宣言の行の位置を持つので、デバッガは定数の束縛の行でも止まり（G16 D7）、変数はスコープの間いつでもメモリから読める。値にすると、どちらも LLVM のレジスター割り付けに依存する。維持する。
- **`-g -O1` 以上**: LLVM の `mem2reg` が、スロットと `llvm.dbg.declare` を値と `llvm.dbg.value` へ自動で直す。コンパイラが自分で値にしても、最適化後のコードは同じで、得られるのは Clang の入力の量だけである。その上限は `-g` なしの `-O3` のビルド時間の差（下の「計測結果」。合成 200 モジュールの Clang の時間は 6,948.8 → 6,980.5 ms で、差が読めない）で、変数の場所と行表を変える危険に見合わない。
- **判断**: `-g` では、最適化の水準によらず全部の束縛がスロットを持つ（D2）。`tests/direct_locals.rs` の `debug_information_keeps_every_slot` が、`optimized` の真偽の両方で固定する。

## 実装と検証（2026-12-03）

### 実装した内容

- **Phase 1**（`src/llvm.rs`・`src/llvm/emitter_expr.rs`・`src/llvm_control.rs`・`src/llvm_escape.rs`・`src/llvm_frame.rs`）:
  - `FunctionEmitter` に `ssa_locals`（スロットを持たない局所変数の値）と `addressed_locals`（型によらずスロットを残す局所変数。`-g` と、`emit` を通らない補助の関数では `None`）を足した。`bind_local` は `holds_value`（不変、`addressed_locals` にない、対象の型）の束縛を値で持ち、それ以外を `bind_slot`（変更前の `bind_local` の本体）へ渡す。
  - `escape::addressed_locals`: `Borrow`・`BorrowOperand`・`Assign` の place の根の局所変数と、`Closure` の捕捉に書かれた局所変数（再検討 10）。
  - 読み取り: `read_place` が値を直接返す。`emit_place` は、値で持つ局所変数の place を求められたときだけ、その場で新しいスロットへ写す。
  - `match`: 対象と束縛を別名にする `bind_alias`（値で持つ局所変数なら値の別名）、`switch` の選択子を値から取る経路、alternative が 1 つのアームの束縛の直接の別名（再検討 9）、`PatternStep::Bind` の `bind_slot`。
  - 範囲の `for`: カウンターの値をループの phi にする `set_counter`。
- **Phase 2**: ①・② とも計測のうえ不採用（上の「Phase 2 の評価と判断」）。コードの追加はない。

### 計測結果（Apple M1 Max、macOS 27.2、Apple Clang 21.0.0、release ビルド。計測中の load average は 150〜260 で、時間は参考値）

詳細は [docs/benchmarks.md](../../docs/benchmarks.md#局所変数の直接-ssa-出力pb162026-12-03)。生データは `target/perf/PB16-before/`（`8b1be958`。PB15（#181、`42adf7c3`）が入る前の `main`）と `target/perf/PB16-after/`（その上の `c5566b0c`）。PB15 との併合後には測り直していない（PB15 は `-O1` 以上の単一モジュールのビルドに渡す IR だけを変える）。`c5566b0c` の後の変更（`-g` で alternative が 1 つのアームのスロットを残す）は `-g` なしの出力を変えない（202 project と合成 200 モジュールの `--emit llvm` が byte 単位で同一）。

| 指標 | 変更前 | 変更後 | 変更後 / 変更前 |
| --- | ---: | ---: | ---: |
| 合成 200 モジュール: IR の bytes／`alloca` | 8,400,267／21,697 | 7,154,468／6,664 | 0.852／0.307 |
| 合成 1,000 モジュール: IR の bytes／`alloca` | 40,775,024／102,125 | 35,026,101／33,050 | 0.859／0.324 |
| 合成 1,000 モジュール: `-O0`／`-O3` の実行ファイルの bytes | 6,739,368／1,273,992 | 6,223,464／1,273,992 | 0.923／1.000 |
| 実 project 202 個: `alloca`／`load`／`store` | 122,706／383,705／328,075 | 63,297／291,100／265,995 | 0.516／0.759／0.811 |
| `control` の 16 種目、native `llvm -O0`／`--backend fast -O0`／`llvm -O3` の時間の合計（ms） | 532.4／466.8／123.3 | 440.6／298.0／122.2 | 0.828／0.638／0.991 |
| 同、wasm32 | 529.9／529.1／175.8 | 397.6／391.4／175.1 | 0.750／0.740／0.996 |
| `control` のオブジェクト（`llvm -O0`／`fast -O0`）のフレームの合計 bytes | 10,352／3,072 | 8,848／1,760 | 0.855／0.573 |
| `-O3` の機械語（`benchmarks/`・`examples/` の 30 project、1,764 関数）の命令数の合計 | 188,442 | 188,429 | 1.000 |

### 受け入れ条件との照合

- 「合成 200・1,000 モジュールの生成 IR バイト数と `alloca` 命令数が 20% 以上削減」: **`alloca` は達成**（−69.3%・−67.6%）、**IR の bytes は未達**（−14.8%・−14.1%）。変更前の IR に占める `alloca`・`store`・`load` の行は 28% で、その半分ほどは対象外の可変の局所変数（合成 project の `let mut` のループと、20 回代入する `let mut state`）と所有値のものである。対象を広げる Phase 2 ① は IR を 0.25% しか減らさない。条件の数値は下げず、未達として記録する。
- 「`fast -O0`・`llvm -O0` の合計時間とオブジェクト／フレームサイズが改善または同等、`-O3` に退行がない」: 達成（上の表。`-O3` は 16 種目の合計が 0.991 倍、30 project の命令数が −13。実装の途中で見つけた `closure_churn` の 17% の退行は再検討 10 で解消し、6.74 → 6.79 ms）。
- 「native／WASM × `-O0`／`-O3` の全 E2E と `--backend fast` の parity が一致」と「T1・T2」: 下の検証の結果のとおり。

### 既定の出力の変化

`-g` なしの `--emit llvm`（と、それを Clang か `--backend fast` に渡した `-O0` の機械語）が、局所変数を持つほぼ全部の関数で変わる。プログラムの結果、診断、トラップの種類と位置、`-g` の IR は変更前と byte 単位で同じである（`examples/`・`benchmarks/`・`tests/fixtures/` の 202 project と合成 200 モジュールの `--emit llvm -g` を前後で比べた）。`-O3` の機械語は、上の 30 project の 1,764 関数のうち 8 関数で命令数が変わる。

IR の量で決まる規則も、同じプログラムで動く。`TSUZURI_CODEGEN_UNITS=auto` は IR が 16 MB 以上のビルドを分けるので、合成 project で分割が始まる大きさは約 388 → 約 454 モジュールになる（1 モジュールあたりの IR が 40.5 → 34.8 KB）。閾値は変えていない。`tests/codegen_units.mjs` の「auto は大きいプログラムを分ける」の検査は、420 モジュール（変更後は 14.8 MB）を 480 モジュール（16.9 MB）にした。

### 実行した検証と結果（`main` の PB15・TZ16 を併合した状態 `fa1ccd24`）

- `cargo fmt --all -- --check`、`cargo clippy --locked --workspace --all-targets -- -D warnings`（併合前は `--features fast-backend` でも）: 差分・警告なし。
- `cargo nextest run --locked --workspace`: 4,009 件すべて通過（4 件 skip）。併合前の状態では 3,998 件中 3,997 件で、残る 1 件（`alloc_contracts` の wasm32 `-O0` の 3 ケース）は load average 200 超の下での 30 秒の制限時間超過であり、単独の再実行で通った。
- PB15 との両立: `tests/polymorphism.rs`・`tests/direct_locals.rs`・`tests/tail_recursion.rs`・`tests/stack_frames.rs`・`tests/call_specialization.rs`（88 件）、`src/llvm_dedup.rs` の単体テスト（7 件）、`node tests/size.mjs` が通過。PB15 のテストの期待値は変えていない。
- 決定性: 合成 200 モジュール・`benchmarks/control`・`benchmarks/computations`・`tests/fixtures/direct_locals` の `--emit llvm` と `--emit object` を `-O0`・`-O3` で 2 回ずつ出し、16 組とも byte 単位で一致。
- `cargo test -p tsuzuri -p tsuzuri-fast-backend --features tsuzuri/fast-backend --lib --bins --test fast_backend --test fast_backend_ops`（併合前）: 全件通過。
- Node suite（併合後。dev binary、`--backend fast` は `--features fast-backend` の release）: `features`（全 suite、28,058 件。新設の `direct_locals` を含む native／WASM × `-O0`／`-O3`）、`control`（711 件）、`size`、`codegen_units`（28 件）、`debug_info`、`fast_backend`（既定）、`fast_backend programs`（`examples/`・`tests/fixtures/` の 38 project の出力と 138 個の export が `llvm -O0` と一致、相違 0）、`fast_backend debug`（4,223 関数の行表が LLVM のものを全部含む。欠け 0）。
- Node suite（併合前）: `primitives`・`e2e`・`examples`・`computations`・`stack`・`debugger`・`progfuzz` が通過。
- `node scripts/check-pr-ready.mjs`: 10 検査すべて通過（`repo-kb`、GUIDE-LITE、リンク、fmt、clippy、dev binary、`gen-docs --check`、`check-cli-docs`）。
- 既存のテストの更新（D3。意味の検査は保った）: `tests/stack_frames.rs`（`-g` の出力と値の番号がずれるので、寿命の印を番号を除いて比べる）、`tests/call_specialization.rs`（スロットのない本体を許す）、`tests/decimal_fast_path.rs`（引数のスロット 2 → 0）、`tests/param_facts.rs` と `tests/features.mjs` の `param_facts`（参照の再読み込みの検査を、`let mut` に置いた参照へ移した）、`tests/codegen_units.mjs`（`auto` の閾値を超える大きさを 420 → 480 モジュールへ）。
- 未実施: Windows・Linux・x86-64 での実行（CI）、`TSUZURI_STRINGS=compact`・sanitizer の構成での suite、静かな専用機での時間の計測。
