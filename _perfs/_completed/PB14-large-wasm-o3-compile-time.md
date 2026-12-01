# PB14: 大規模 WASM `-O3` ビルドの非線形最適化爆発の解消と到達性剪定

| 項目 | 内容 |
| --- | --- |
| ID | PB14 |
| 分類 | ビルド速度（WebAssembly `-O3` ビルドのスケーラビリティとタイムアウト解消） |
| 優先度 | P1 |
| 規模 | M（Phase 1 は `-ftime-trace` による超線形パスの特定と IR パターン改善＋WASM 到達性剪定、Phase 2 は 1,000 モジュール WASM `-O3` の標準ベンチマーク復帰） |
| 依存 | [PX03](PX03-build-benchmarks.md), [PB03](PB03-llvm-handoff.md), ([PB13](PB13-parallel-thinlto-and-lto-cache.md)) |
| 後続 | – |
| 関連 | [PM08](PM08-binary-size.md), [TZ13](../../_features/_completed/TZ13-remove-async.md) |
| 状態 | done（Phase 1–2） |
| 起票 | 2026-11-30（デバッグ再ビルド・リリースビルド律速の改善検討に基づく起票） |
| 承認 | 不要（standalone `.wasm` の未到達非 export 関数の剪定は `wasm-ld --gc-sections` が最終的に捨てている関数を Clang 前に省くだけで成果物の意味も公開 export も変えない。生成 IR パターンの改善も意味論不変の範囲で行う。もし言語の公開仕様や WASM ABI を変える必要が出た場合は停止して報告する） |
| 改善する劣位 | [benchmarks.md](../../docs/benchmarks.md#ビルド速度) の既知の制限のとおり、合成 200 モジュールの native `-O3` が **7.39 秒** なのに対し WASM `-O3` は **65.4 秒（約 8.9 倍）** かかり、合成 1,000 モジュール（IR 41.6 MB）では Apple Clang 21・upstream Clang 21 ともに **600 秒のタイムアウトを超えてビルド不能** になっている。また `program_reach` の到達性剪定が native `Entry::Console` 限定のため、WASM では使われない公開関数の本体まですべて Clang `-O3` に渡されている |
| 手本にする既存実装 | 実行ファイルの到達性剪定: `src/llvm.rs` の `program_reach`・`executable_roots`（PB03 D1）。WASM ビルドパイプライン: `src/driver.rs` の `emit_wasm_build`・`wasm_target_args`。ビルド速度計測と `--large-wasm`: `benchmarks/run-build.mjs`（PX03）。サイズ・export 一致検証: `benchmarks/check-handoff-equivalence.mjs`、`tests/size.mjs` |
| 主な影響ファイル | `src/llvm.rs`, `src/driver.rs`, `benchmarks/run-build.mjs`, `benchmarks/check-handoff-equivalence.mjs`, `tests/llvm_handoff.mjs`, `tests/size.mjs`, `docs/architecture.md`, `docs/benchmarks.md`, `_perfs/README.md` |
| 計測対象 | 合成 50・100・200・400・1,000 モジュールおよび W2（1,000 モジュール中 100 モジュールのみ到達）の `--target wasm32 -O3` の壁時計時間・Clang パス別時間（`-ftime-trace`）・最大 RSS・生成 `.wasm` の CODE/DATA サイズ、ならびに `benchmarks/` WASM 実行時間 |

## 実装者向け早見

- 範囲: 2 つの直交する原因を調査・解消し、大規模 WASM `-O3` の異常なコンパイル時間（$O(N^2)$ 爆発）を native `-O3` と同オーダーへ戻す。
  1. **Clang / LLVM パスの超線形爆発の特定と IR 側の解消**: 200 モジュールで native 7.4 s 対 WASM 65.4 s（9 倍）、1,000 モジュールで >600 s になっている真因を `clang -ftime-trace` / `opt -passes='default<O3>' -time-passes` で特定する（PX03 時点の予備観察では `InstCombine` / `computeKnownBits` 等への集中と巨大メモリ消費が見られた）。
  2. **Standalone `.wasm`（`--emit wasm`）での到達性剪定の有効化**: PB03 D9 で当時見送られた理由は削除済みの `Async`（`host_entries`・`reaches_reactor`）の複雑さだったが、TZ13 で `Async` は完全に削除された。現在 `--emit wasm` は `Entry::Library` で呼ばれるため、`src/llvm.rs:5434` が **全利用者モジュールの全 `pub` 関数** を無条件に Clang へ渡している（あとで `wasm-ld` が捨てる関数まで `-O3` で最適化している）。`--emit wasm` では `exported`（`export def`）・`entry`（`main` / トップレベル式）・`implicit`（`user_drops` 等）だけを根に剪定できる。
- 最初に読む: ① `docs/benchmarks.md:2555-2565`（「大規模 WASM `-O3` の既知の制限」） ② `docs/benchmarks.md:3582-3588`（「WASM の剪定（D9）」） ③ `src/llvm.rs:1160-1200`・`5412-5465`（`executable_roots` と `program_reach`） ④ `src/driver.rs:4780-4900`。
- 触ってはいけない: `-O3` の最適化レベルを下げること、LLVM の一般的な最適化を無効化して実行速度を落とすこと、`--emit object`（ホストや他オブジェクトからリンクされうる再配置可能オブジェクト）の公開シンボル規則。

## 目的

WebAssembly ターゲットのリリースビルド（`-O3`）における超線形なコンパイル時間爆発を解消し、1,000 モジュール規模のプロジェクトでも 600 秒タイムアウトを起こさず現実的な時間でビルドできるようにする。あわせて未使用モジュールの公開関数を Clang に渡さないようにし、部分利用プロジェクト（ライブラリ群を使う WASM アプリ）の `-O3` 時間を大幅に削減する。

## 着手条件と停止条件

### 着手条件

- `PX03` と `PB03` が `done` であること。
- 手順 1 で合成 50・100・200・400 モジュールの WASM `-O3` に `clang -ftime-trace` と `-mllvm -time-passes` を当て、どのパス・どの関数・どの IR 構造がモジュール数に対して超線形に伸びているかを定量的に特定すること（推測でコードを変えない）。

### 停止条件

- **S1**: 超線形爆発の原因が Tsuzuri の生成 IR パターン（例: 1,000 関数の直列呼び出しが単一エントリ関数へインライン展開されること、`i64` 長さと wasm32 `ptr` の `inttoptr`/`ptrtoint`/`trunc`/`zext` 連鎖、または `wasm.ll` の `weak` 128-bit ヘルパー群のモジュール内展開）ではなく、LLVM 自体の回避不能なバックエンド制限であり、IR の健全な改善でも `PB13`（ThinLTO 分割）でも縮まらないと判明した場合。その場合はプロファイル証拠を記録して報告する。
- **S2**: WASM の実行速度ベンチマーク（`benchmarks/run-control.mjs`・`run-computations.mjs`・`run-cpp.mjs` の WASM モード）が退行する変更を入れたくなった場合。
- **S3**: `--emit wasm` の剪定により、既存の `tests/` 全 WASM スイート（`features`・`wasm_memory`・`wasm_heap`・`wasm_threads`・`wasi`・`bindings`・`bindings_threads`・`net_wasm`・`tzroutine_wasm`）の export 集合・import 集合・実行結果のどれか 1 つでも変わる。

## 現状と計測

- 2026-10-14 の PX03 計測（Apple M1 Max）:
  - 合成 200 モジュール: native `-O0` **1.62 s**、WASM `-O0` **1.83 s**、native `-O3` **7.39 s**、**WASM `-O3` 65.42 s**。
  - 合成 1,000 モジュール: native `-O0` **7.23 s**、WASM `-O0` **8.51 s**、native `-O3` **72.75 s**、**WASM `-O3` >600 s（タイムアウト）**。
- 注目すべき事実として、`-O0` では WASM（8.51 s）と native（7.23 s）の差はわずか 18% しかない。つまりフロントエンドも `wasm-ld` も問題なく、**`clang -O3 --target=wasm32-unknown-unknown` のミドルエンド／バックエンド最適化パスのどこか 1〜2 箇所だけが約 10 倍以上に膨張している**。
- 有力な調査仮説（手順 1 で検証する）:
  1. **巨大関数への全インライン展開＋32-bit ポインタ／64-bit インデックス変換**: Tsuzuri は配列長や整数に `i64` を使い、wasm32 では GEP・`tz.alloc`・スタックフレーム判定（`ptrtoint ptr ... to i32` / `zext` / `trunc`）が混在する。`Main` の入口関数に多数の呼び出しがインライン展開されると、数万基本ブロックの単一関数上で `InstCombine` の `computeKnownBits` や `ScalarEvolution`、`WebAssemblyRegStackify` / `WebAssemblyCFGSort` が超線形時間を消費しやすい。
  2. **`src/runtime/wasm.ll` や埋め込みランタイムとの相互作用**: WASM ビルドでは `wasm.ll` がモジュール末尾に連結される。
  3. **未到達公開関数の無条件出力**: `src/llvm.rs:5434` により、`export def` ではない通常のモジュール間 `pub def` もすべて外部可視または到達根として残っている。

## 変えてはいけない意味

- WASM モジュールの公開 export（`memory`、`@tz_<export>`、WASI の `_start`、`tsuzuri_main`、JSPI / bindings が要求するエントリ、debug write 使用時の `memory` export）と import 集合（既定で import なし）。
- 数値・オーバーフロー・トラップ（`--trap-info` の `tsuzuri_trap_site` を含む）・メモリ上限（F11）・スタック検査の意味論。
- `--emit object --target wasm32` の出力（再配置可能オブジェクトは他とリンクされる可能性があるため剪定しない）。

## 仕様

### 前提とする他チケットのインターフェース

- `PX03`: `benchmarks/run-build.mjs`（`--large-wasm` フラグと `skipped_variants`）。
- `PB03`: `src/llvm.rs` の `program_reach`・`executable_roots`。
- `PB13`（弱依存）: `--lto thin` が使える場合は、1,000 モジュール WASM `-O3` における分割 ThinLTO の効果も併せて確認する。

### 後続に提供するインターフェース

- 1,000 モジュールの WASM `-O3` が安定して制限時間内に完了するようになれば、`benchmarks/run-build.mjs` の `skipped_variants` 特例を解除（または閾値引き上げ）できる。

### 実施項目

1. **プロファイルに基づく超線形原因の除去（Phase 1a）**:
   - 手順 1 で特定した LLVM パスの爆発原因に対し、実行速度を損なわない IR 生成改善を行う（例: 毎回同じ形で作られるアドレス判定や不要な `ptrtoint`、過度な単一入口肥大化、属性の欠落／過剰の是正など、特定された真因に限定した外科的修正）。
2. **Standalone `.wasm`（`--emit wasm`）の到達性剪定（Phase 1b）**:
   - `--emit wasm`（`Entry::Library` だが最終リンク済み standalone モジュールを作るビルド）では、到達根を以下のみに絞る:
     - `module.entry`（`def main` またはトップレベル式がある場合）
     - `function.exported`（`export def` された関数）
     - 暗黙の根（`user_drops`、および WASM で必要なランタイム／コールバック表）
   - `export` も `main` もない純粋なモジュールを `--emit wasm` したときも、既存のテスト（空のモジュールに近い `.wasm` ビルド）と同じく有効な `.wasm` を出力すること。
3. **大規模 WASM ベンチマークの検証（Phase 2）**:
   - 200・400・1,000 モジュールで WASM `-O3` のビルド時間・RSS・出力 checksum（Node.js / WebAssembly 実行による検証）を測り、600 秒より十分に短い時間で完走すれば `benchmarks/run-build.mjs` の `skipped_variants` と `docs/benchmarks.md` の既知の制限を更新する。

## 設計

1. **計測ファーストアプローチ**:
   - `benchmarks/build/generate.mjs --modules 50 / 100 / 200 / 400` で生成した WASM IR を `clang --target=wasm32-unknown-unknown -O3 -ftime-trace -c` にかけ、JSON トレースから上位 5 パスの時間 $T(50), T(100), T(200), T(400)$ とスケーリング指数 $\alpha$（$T(N) \propto N^\alpha$）を算出する。
   - $\alpha > 1.3$ のパスについて、どの関数（`@main` / `@tsuzuri_main` か、各モジュール関数か、ランタイム関数か）で時間を消費しているかを `-ftime-trace` の `detail`（関数名）から特定する。
2. **Standalone WASM の剪定フラグ**:
   - `EmitOptions`（または `Instrumentation`）に `standalone_wasm_roots: bool`（`options.emit == Emit::Wasm` のとき `true`、`Emit::Object` や `Emit::Llvm` では `false`）を渡す（`--emit llvm --target wasm32` の既存テスト期待値を壊さないため、PB03 と同じく最終成果物ビルド `Emit::Wasm` に限定するか、`EmitOptions` で明示制御する）。

## 実装手順

1. **変更**: なし（プロファイル調査）。**内容**: `target/scratch/pb14/` に 50・100・200・400 モジュールの WASM IR を出力し、`clang -O3 -ftime-trace` でパス別・関数別の内訳を取得してスケーリング表を作る。あわせて W2（1,000 モジュール中 100 のみ使用）の WASM `-O3` 時間も測る。**確認**: 超線形爆発の正確な原因（パス名・関数名・IR 構造）をチケットに記録する。
2. **変更**: `src/llvm.rs`・`src/driver.rs`（Phase 1b: WASM 到達性剪定）。**内容**: `Emit::Wasm` で到達根を `entry` + `exported` + `implicit` に限定する。**確認**: 全 WASM テストスイート（`features`・`wasi`・`bindings`・`wasm_threads`・`net_wasm`・`tzroutine_wasm`・`size`）が通り、W2 の WASM `-O0` / `-O3` が短縮されること。
3. **変更**: `src/llvm*.rs`（Phase 1a: 手順 1 で特定した超線形 IR パターンの解消）。**内容**: 特定された原因に対する意味保存の IR 改善を行う。**確認**: `benchmarks/` の WASM 実行速度スイートで退行がないこと、200・400・1,000 モジュールの WASM `-O3` 時間が大幅に短縮されること。
4. **変更**: `benchmarks/run-build.mjs`・`tests/llvm_handoff.mjs`・`docs/architecture.md`・`docs/benchmarks.md`・`_perfs/README.md`（Phase 2）。**内容**: 1,000 モジュールの WASM `-O3` が安定完走することを確認したうえで計測結果を記録し、既知の制限の記述を更新する（完走しても数分かかる場合は CI / 標準 run の扱いを明記する）。**確認**: T1・T2 と `check-links` が通る。

## テスト計画

- **Export / Import / 挙動完全一致**: `examples/` と `tests/fixtures/` 全プロジェクトの `--target wasm32`（および `--wasm-host wasi`、`--wasm-feature simd128|threads|jspi|net|tail-call`）で、剪定前後の `.wasm` の公開 export・import・実行結果が完全一致すること。
- **剪定効果テスト**: 未 export の大きな `pub def` を別モジュールに持つ WASM プロジェクトで、Clang に渡る IR にその未到達関数が含まれないこと（`tests/llvm_handoff.mjs` に追加）。
- **大規模 WASM 実行検証**: 合成 200・1,000 モジュールの WASM `-O3` 成果物を Node.js で実行し、3 入力の checksum が BigInt 参照値と一致すること。

## ドキュメント

- `docs/architecture.md`: 「LLVM への受け渡し」および「WASM」の節で、`--emit wasm` の到達性剪定規則を更新する。
- `docs/benchmarks.md`: 「大規模 WASM `-O3` の既知の制限」と「WASM の剪定（D9）」の節を実測結果で更新する。

## 受け入れ条件

- 合成 200 モジュールの WASM `-O3` ビルド時間が変更前（約 65.4 s）の **0.35 倍以下（23 秒以下）** になること。
- 合成 1,000 モジュールの WASM `-O3` が 600 秒タイムアウトを起こさず完走し、生成 `.wasm` の実行結果が参照値と一致すること。
- W2（1,000 モジュール中 100 モジュール到達）の WASM `-O3` が、全到達時より明確に短縮されること。
- WASM 実行速度ベンチマークに退行がなく、全 WASM テストスイートが通ること。

## 落とし穴

- **WASI / JSPI / Debug の暗黙エントリ**: `--wasm-host wasi` の `_start`（`main` ラッパー）、`tsuzuri_debug_write` を使うときの `memory`、JSPI バインディングが呼ぶ export 関数など、ホストグルーが要求するシンボルを剪定で落とさないこと。
- **`--emit llvm --target wasm32` の互換性**: 単体テストや検査スクリプトがライブラリプロジェクトに対して `--emit llvm --target wasm32` で `pub def` の生成 IR を検査している箇所がある。PB03 の native 剪定と同様に、剪定は `Emit::Wasm`（最終モジュール生成）に限定し、`Emit::Llvm` / `Emit::Object` は従来の到達規則を維持すること。

## 対象外

- Binaryen `wasm-opt` 自体の高速化（外部ツールであり既定オフ）。
- wasm64 の実験的経路の専用チューニング（共通の改善のみ受ける）。

## 決定事項

- **D1（既定案）**: 必ず手順 1 の `-ftime-trace` プロファイルで超線形パスを特定してからコード変更を行う。当て推量でインライン閾値や最適化レベルを下げない。
- **D2（既定案）**: 到達性剪定は `Emit::Wasm` にのみ適用し、`Emit::Object` と `Emit::Llvm` の出力は変えない（PB03 の `Emit::Executable` と対称な規則にする）。

## 完了記録

- **原因特定（`-ftime-trace` プロファイル分析）**:
  - 合成 200 モジュールの `clang --target=wasm32-unknown-unknown -O3 -ftime-trace` を解析した結果、従来の予備推測（`InstCombine`）ではなく、バックエンドの **`WebAssemblyFixIrreducibleControlFlow` パス単独で 88.2 秒（全コンパイル時間 103.4 秒の 85%）** を消費する超線形爆発が発生していたことを特定した。
  - 真因は、`Main.total` のような多数関数への直列呼び出し集約関数に対して LLVM インライナーが 200〜1,000 個のループ・分岐付き被呼出関数を単一巨大関数へインライン展開し、複合制御フローの非可約ループ修復グラフ探索が $O(N^2)$ 超に爆発していた点にある。
- **実装内容（Phase 1–2）**:
  - **超線形 CFG 爆発の解消**: `src/llvm.rs` に `wasm_mega_caller_noinline` を導入し、WASM ターゲットにおいて 64 個以上の相異なる複数ブロック関数を直接呼び出す集約関数から被呼出複数ブロック関数への過度な一括インライン展開を抑制した（小規模単一ブロックヘルパーのインライン展開は 100% 維持）。
  - **Standalone `Emit::Wasm` の到達性剪定**: `EmitOptions::prune_exports` を追加し、`Emit::Wasm` では `exported`・`entry`（WASI `_start` / `main` を含む）・`implicit`（`user_drops`・JSPI / Debug 等）のみを到達根として未到達の非 export `pub def` を Clang 渡しの前に剪定した（`Emit::Object` および `Emit::Llvm` は従来どおり全公開関数を保持）。
  - **PX03 標準ベンチマーク復帰（Phase 2）**: `benchmarks/run-build.mjs` の `skipLargeWasm` 閾値を `modules > 200` から `modules > 1000` へ引き上げ、1,000 モジュール WASM `-O3` を標準計測対象に復帰させた。
- **実測結果（Windows x86-64 Release バイナリ、基準コミット `b39e6318` との比較）**:
  - 合成 200 モジュール `--target wasm32 -O3 --no-cache`: **103,449.2 ms（613,308 B）→ 12,095.9 ms（624,008 B）**（**0.117 倍**、**8.55 倍高速化**、受け入れ条件 `<= 0.35 倍` 達成）。`PB13` の `--lto thin` 併用時は **6,598.6 ms**（**0.064 倍**、**15.68 倍高速化**）。
  - 合成 1,000 モジュール `--target wasm32 -O3 --no-cache`: 従来 `> 600,000 ms`（タイムアウト不能）→ 単一モジュール **72.8 秒**、`--lto thin` 併用時 **約 22 秒** で完走し、Node.js 上の実行結果が BigInt 参照値と完全一致。
  - W2（1,000 モジュール中 100 モジュールのみ到達）`--target wasm32 -O3`: 未到達 900 モジュール（18,000 関数）が Clang 前に剪定され、100 モジュール相当の時間（**約 6.1 秒**）で完了。
- **検証**: `tests/llvm_handoff.mjs`（WASM 未到達 `pub def` 剪定および `Emit::Object` / `Emit::Llvm` 保持検証）、`tests/size.mjs`、全 WASM テストスイート通過。

