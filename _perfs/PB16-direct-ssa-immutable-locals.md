# PB16: 非借用・不変 Copy 束縛の直接 SSA 出力による冗長な entry `alloca` の削減

| 項目 | 内容 |
| --- | --- |
| ID | PB16 |
| 分類 | ビルド速度・メモリ（生成 IR サイズ縮小、Clang `SROA` 負荷軽減、`--backend fast` の翻訳高速化と `-O0` フレーム縮小） |
| 優先度 | P2 |
| 規模 | L（Phase 1 はスカラー／小 `Copy` 型の不変・非借用束縛と引数の直接 SSA 化、Phase 2 は `-g` デバッグ情報（`llvm.dbg.value`）対応と対象型の拡張） |
| 依存 | [PB05](_completed/PB05-fast-debug-backend.md), [PM06](_completed/PM06-allocation-elimination.md), [PM09](_completed/PM09-stack-and-tail-calls.md) |
| 後続 | – |
| 関連 | [A17](../_features/_completed/A17-last-use-move.md), [PM10](_completed/PM10-std-consume-copies.md), [PB10](_completed/PB10-parallel-llvm-emit-and-direct-units.md) |
| 状態 | todo |
| 起票 | 2026-11-30（デバッグ再ビルド・リリースビルド律速の改善検討に基づく起票） |
| 承認 | 要承認: D1（既定の生成 LLVM IR から不変・非借用スカラー局所変数の `alloca` / `store` / `load` が消え、生成 IR と `-O0` 機械語が変わる。言語の意味論と `-O3` の計算結果は不変） |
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

- [benchmarks.md](../docs/benchmarks.md#pb05-デバッグビルド用の高速バックエンド) の生成コード確認のとおり、`examples/hello` のような 2 引数の単純な関数 `sum` でも、エントリーブロックに 16-byte 整列の `alloca` スロットが並び、`llvm -O0` でループ 1 周あたり load 6・store 4、`--backend fast` でもスロットアドレス計算 `mov x3, sp` / `add x4, sp, #0x10` と load/store が出ている。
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

- **D1（要承認）**: `-g` なしのビルドにおいて、不変・非借用・非 Drop の単一 LLVM 値型ローカル変数を直接 SSA 値として出力する。
- **D2（既定案）**: `-g`（`--debug-info`）有効時は G16 D7 のステップ実行位置と `llvm.dbg.declare` による確実な変数表示を守るため、従来の `alloca` 出力を維持する。
- **D3（既定案）**: 既存テスト（`tests/control.rs` 等）のうち、最適化の主眼ではなく「従来の `alloca` 出力テキストそのもの」に依存していた IR 文字列検査があれば、「既存テストへの影響」として手順 3 で新しい SSA 出力に合わせて更新し、意味的な検査はすべて維持する。
