# PR22: 整数ベクトル `Simd.sum_lanes` の `@llvm.vector.reduce.add` 直接下降

| 項目 | 内容 |
| --- | --- |
| ID | PR22 |
| 分類 | 実行速度（SIMD 水平加算コード生成） |
| 優先度 | P1（最小のコンパイラ変更で全整数ベクトルの水平和を単一ハードウェア命令に縮退し、実測 2.2 倍高速化する。起票時の見込みで、実装時の測定は「実装と検証」） |
| 規模 | S |
| 依存 | [F04](../../_features/_completed/F04-portable-simd-types.md), [F03](../../_features/_completed/F03-wasm-simd128.md), ([F08](../../_features/_completed/F08-wide-simd-multiversioning.md)), ([D05](../../_features/_completed/D05-fma-ordered-reductions.md)) |
| 後続 | – |
| 関連 | [F19](../../_features/_completed/F19-simd-bitmask-reduction-and-bounds.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roc-regex` を参考にした正規表現エンジンの ARM64 逆アセンブル検証と `src/llvm_simd.rs` 調査から起票） |
| 承認 | 不要（整数モジュロ加算の結合律により観測される値・オーバーフロー挙動・評価順序の意味論を 1 bit も変えない内部下降最適化） |
| 改善する劣位 | `src/llvm_simd.rs` の `SimdSum`（`Simd.sum_lanes`）が整数ベクトルに対しても 16〜32 連の `extractelement`＋スカラー `add` 連鎖を生成し、ARM64 `-O3` で `addv.16b` 単一命令にならず `umov.b`×8＋スカラー加算列（2.2× 低速）に退化する |
| 主な影響ファイル | `src/llvm_simd.rs`, `tests/simd.rs`, `tests/simd.mjs`, `tests/wasm_simd.mjs`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/simd`、および `i8ux16` / `i8ux32` / `i32x4` / `i32x8` の `Simd.sum_lanes` マイクロベンチマーク（native `-O3`・`-O0` および WASM `-O3`） |

## 目的

[F19](../../_features/_completed/F19-simd-bitmask-reduction-and-bounds.md)（`Simd.any`・`Simd.all` の `@llvm.vector.reduce.or`/`and` 化）では対象外となっている **`Simd.sum_lanes`（`SimdSum`）の整数ベクトル経路**を `@llvm.vector.reduce.add.<ty>` へ置き換え、浮動小数点ベクトルの厳密な左結合丸め順序を 100% 維持したまま、整数ベクトルの水平和をハードウェアの水平加算命令（ARM64 `addv`、x86 `psadbw`/`phaddd` 等）へ最短命令数で下降させる。

## 現状

- `src/llvm_simd.rs`（553〜575 行。F19 の後は 626〜645 行）の `SimdSum` は、浮動小数点・整数の区別なくレーン `0` から `lanes - 1` まで `extractelement` と 2 項 `add` / `fadd` を直列に並べるコードを生成している。
- Apple M1 Max（Apple Clang 21、`-O3`）で `i8ux16` に対する `Simd.sum_lanes` の逆アセンブルと速度を計測したところ、`extractelement` 16 連の `i8` ラップ加算が LLVM バックエンドで `addv.16b` に再合成されず、`umov.b` × 4 ＋ `zip1.8b` ＋ `fmov` ＋ 多段 `orr`/`add` に展開され、256 KB 走査あたり **57.6 µs**（手動分割抽出の **26.3 µs 比 2.19× 低速**）を要していた。
- 実装時の再測定（2026-12-07、Apple M1 Max）: Apple clang 21・Homebrew の LLVM 21.1.8・23.1.1 の `-O3` では、単独の関数、計算したベクトル（`chunk * chunk`・`Simd.select` の結果・`^^^` で累積したベクトル）の和、条件分岐の中の和のいずれでも、連鎖から `addv.16b`・`addv.8h`・`addv.4s` が生成され、機械語は intrinsic と同じだった。`umov`・`zip1`・`cnt` の列になるのは `Simd.select mask ones zeros` の和で、InstCombine がこれをマスクのビット列の popcount に正規化した結果であり、`@llvm.vector.reduce.add` にしても同じ列になる。起票時の 2.2 倍は再現しなかった（D6）。

## 仕様（案）

- **1. 整数ベクトル（`SimdKind::Signed | SimdKind::Unsigned`、全幅 `i8x16`〜`i64ux4`）**（実装は、レーン数 8 以上の 10 型を native だけで intrinsic にした。委任で決定。下の「決定事項」の D1・D3）:
  - `call {scalar} @llvm.vector.reduce.add.v{lanes}i{bits}({ty} %arg0)` を発行し、`self.globals.declarations` に宣言を登録する（`unique_declarations` で重複排除）。
  - Tsuzuri の整数 SIMD 演算はレーンビット幅での 2 の補数モジュロ折り返しであり、トラップを持たず厳密に結合的・可換であるため、どの加算木で縮約しても全 5 ホストおよび WebAssembly（スカラー／`simd128`）で **1 bit の差もなく完全に同一の整数値**になる。
- **2. 浮動小数点ベクトル（`SimdKind::Float`: `f16x8`, `f16x16`, `f32x4`, `f32x8`, `f64x2`, `f64x4`）**:
  - **従来どおり一切変更しない**（[D05](../../_features/_completed/D05-fma-ordered-reductions.md) および `docs/language.md` の「レーン 0 を初期値とし、1, 2, ... の昇順で各レーンの値を厳密に加算します（浮動小数点における恣意的な再結合は一切使用されません）」という契約を厳守するため、`reassoc` なしの `@llvm.vector.reduce.fadd` か既存の `extractelement` 直列 `fadd` を維持する）。

## 決定事項（実装時、委任で決定）

- D1: `@llvm.vector.reduce.add` にするのは、レーン数 8 以上の整数 10 型（`i8x16`・`i8ux16`・`i8x32`・`i8ux32`・`i16x8`・`i16ux8`・`i16x16`・`i16ux16`・`i32x8`・`i32ux8`）の native のビルドだけとした（`SimdSum if vector.kind != SimdKind::Float && lanes >= 8 && !self.globals.wasm`）。2・4 レーンの整数 6 型（`i32x4`・`i32ux4`・`i64x2`・`i64ux2`・`i64x4`・`i64ux4`）は従来の連鎖のまま。理由: 起票どおり全 16 型を intrinsic にした版では、ロードしたベクトルをそのまま加算するループ（`benchmarks/simd_sum`）の native `-O3` で `i32x4` が 2.8 倍、`i64x2` が 2.5 倍遅くなった。連鎖だけが読むベクトルのロードを InstCombine がスカラーのロードに分け、loop vectorizer が `ld4`・`ld2` で反復をまたいで縦方向に加算していた構造が、intrinsic では反復ごとの `addv` になるため（x86-64 でも、全 16 型を intrinsic にすると SSE2 で `i64x2`、AVX2 で `i32x4`・`i64x2`・`i64x4` の機械語が変わる）。8 レーン以上ではこのベクトル化が働かず、`-O3` の機械語は Apple clang 21・LLVM 21.1.8・23.1.1 と x86-64（SSE2・AVX2）で前後同じか（`i8ux16`・`i8ux32`・`i16x8`・`i16x16`）、intrinsic の方が速い（Apple clang 21 の `i32x8` は連鎖が要素ごとの挿入によるベクトル化になり 1.25 倍遅かった。LLVM 21・23 では前後同じ）。`-O0` では連鎖がレーンごとの `umov` と `add` のまま残るので、10 型は 1.06〜4.03 倍速くなり、2・4 レーンは差がない（連鎖が 1〜3 回の加算）。
- D2: 浮動小数点は変えない（`reassoc` なしの `@llvm.vector.reduce.fadd` も使わない）。D05 の昇順の契約どおりの連鎖で、6 型の関数本体の IR が前後で 1 byte も同じことを確かめた。連鎖を生成する分岐は元のコードのまま残し、新しい分岐をその前に追加するだけにした。
- D3: WebAssembly は全ベクトルで連鎖のまま（`!self.globals.wasm`。wasm32・wasm64 とも）。全 16 型を intrinsic にした版を V8（Node.js 20.19、AArch64、最適化コンパイラだけ）で測ると、simd128 で `i8ux32` が 3.6 倍、`i64x2` が 3.3 倍、`i64x4` が 2.4 倍速い一方、`i32x4` が 8.6 倍、`i16x8` が 1.43 倍遅く、simd128 なしでも `i8ux32` が 1.43 倍、`i32x4` が 1.18 倍遅かった（LLVM が縮約をシャッフルの木か、順序の異なるスカラーの加算の木に展開する。AArch64 の V8 は `i32x4` のシャッフルを 1 命令にできない）。エンジンと形で向きが変わり、一律の規則では退行を避けられないため。`.wasm` の出力は前後で byte 単位で同じ。
- D4: `crates/tsuzuri-fast-backend` は変えない。native（Cranelift）と wasm32 の翻訳器はすでに `@llvm.vector.reduce.*` をレーンの畳み込みに翻訳する（`tests/fast_backend_ops.rs` が 128-bit の 4 形を Clang と照合している）。`--backend fast` は `-O0` だけを受け付けるので、テスト計画の「`-O0`・`-O3`」は `-O0` に読み替えた。
- D5: 計測用に `benchmarks/simd_sum`（`Main.tz`・`bench.c`・`bench.mjs`）を追加した。計測対象の 4 形に、区分の境界を決めるため `i16x8`・`i16x16`・`i64x2`・`i64x4` を追加した 8 形で、チャンクごとに `Simd.load` したベクトルの `Simd.sum_lanes` を `i64` へ加算する。`run` は各回の前に `Bench.consume`（メモリを書きうる障壁）を呼び、LLVM が純粋なカーネルを繰り返しのループの外へ出すのを防ぐ（障壁がないと simd128 の `i16x8` の 1 回が 0.9 µs になった）。`benchmarks/simd` は `i64x2` だけを使い（D1 で連鎖のまま）、IR が前後で同じなので測っていない。
- D6: 起票時の 2.2 倍は再現しなかった（「現状」の再測定）。`-O3` で連鎖から `addv` が生成されないのは `Simd.select mask ones zeros` の和の popcount への正規化で、intrinsic でも同じ列になる。この変更の効果は、`-O0`（10 型で 1.06〜4.03 倍）と、Apple clang 21 の `i32x8` の `-O3`（1.25 倍）、IR の小ささ（`i8ux32` の 1 本体が 63 命令から 1 命令）に限られる。
- D7: 作業中に見つけた既存の不具合（WebAssembly simd128 の `mask8x32` の `Simd.any`・`Simd.all` が、Apple clang 21・LLVM 21.1.8・22.1.8 の `-O1` 以上で誤った値を返す。LLVM 23.1.1 では正しい。F19）は、F19 のテストの期待値を変える修正になり PR22 の範囲を超えるので、この変更では直さず別のチケットにする。`tests/simd.mjs` の simd128 の実行は、既定の Clang では `bitmask_8x32(0)` で失敗する（変更前のコンパイラでも同じ）ので、この変更の検証では LLVM 23 の Clang（`TSUZURI_CLANG`）でも実行した。

## 設計

（実装は「決定事項」の D1〜D4 のとおり。下は起票時の案）

1. `src/llvm_simd.rs` の `SimdSum` 分岐で `vector.kind != SimdKind::Float` を判定し、`@llvm.vector.reduce.add.v{lanes}i{bits}` を発行する。
2. `crates/tsuzuri-fast-backend`（`--backend fast`）が `@llvm.vector.reduce.add.*` に対応しているか確認し、未対応であれば `fast` バックエンド側に同 intrinsic のハンドラを追加する。

## テスト計画

- 全整数 SIMD 型（`i8x16`, `i8ux16`, `i16x8`, `i16ux8`, `i32x4`, `i32ux4`, `i64x2`, `i64ux2` および 256-bit 8 型）で、レーン合計が要素型幅でオーバーフロー折り返しする入力（例: 全レーン `255ubyte`、符号付き `MIN`/`MAX` 混在）を含むテストを native（ARM64 / x86-64）・WASM（スカラー / `simd128`）・`--backend fast` の `-O0`・`-O3` で検証する。
- 浮動小数点ベクトル（`f16x8`, `f32x4`, `f64x2` 等）の非結合的入力（`[1e20, -1e20, 1.0, 0.0]`・NaN・`-0.0`）で既存の厳密左結合結果が 1 bit も変わらないことを確認する。
- ARM64 `-O3` 逆アセンブルで `i8ux16` / `i16ux8` / `i32x4` の `Simd.sum_lanes` が `addv` 命令へ下降することを確認する。
- `--backend fast` は `-O0` だけを受け付ける（ほかの水準は `E2000`）ので、`-O0` で検証する（D4）。

## 受け入れ条件

- [x] レーン数 8 以上の整数 10 型（`i8x16`・`i8ux16`・`i8x32`・`i8ux32`・`i16x8`・`i16ux8`・`i16x16`・`i16ux16`・`i32x8`・`i32ux8`）の `Simd.sum_lanes` が native で `@llvm.vector.reduce.add` に下降し、2・4 レーンの 6 型と WebAssembly は順序どおりの連鎖のまま（起票時の「全 16 種」を D1・D3 で変更）、全 16 型のラップアラウンド結果が native（AArch64）の `-O0`／`-O3`、WASM（scalar／simd128）の `-O0`／`-O3`、`--backend fast`（native と wasm32 の `-O0`）で BigInt の参照と完全一致する。x86-64 は実機がなく実行していない（`-O3` の生成コードが前後で同じことを SSE2・AVX2 で確かめた）。
- [x] 浮動小数点 SIMD 型の `Simd.sum_lanes` の丸め順序・NaN・符号付きゼロの挙動と IR が一切変わらない（6 型の関数本体が前後で 1 byte も同じ）。
- [x] intrinsic 宣言重複がなく（`unique_declarations`）、IR 出力が決定的である。

## 対象外

- 浮動小数点ベクトルの並列木リダクション（数値再結合禁止原則に反するため行わない）。

## 実装と検証（2026-12-07）

「決定事項」の D1〜D7 のとおりに実装した。

### 実装

- `src/llvm_simd.rs`: `simd_builtin` の `SimdSum` の前に、`SimdSum if vector.kind != SimdKind::Float && lanes >= 8 && !self.globals.wasm` の分岐を追加した。`declare {scalar} @llvm.vector.reduce.add.v{L}i{B}({ty})` を `intrinsics`（`BTreeSet`）へ入れ、`call {scalar} @llvm.vector.reduce.add.v{L}i{B}({ty} %arg0)` を返す。符号付きと符号なしの同じ形は同じ宣言を共有し、10 型で宣言は 5 本。連鎖を生成する元の分岐（浮動小数点、2・4 レーンの整数、WebAssembly）は変えていない。
- `crates/tsuzuri-fast-backend` は変えていない（D4）。
- `src/llvm_cpu.rs`（バッチトレインの統合検証で見つけた退行の修正）: `@cpu` の版の生成は、128 bit を超えるベクトルをモジュールの外の関数へ渡す呼び出しを ABI の境界として `E1005`（`cpu_function_wide_vector_boundary`）にするが、LLVM の intrinsic も外の関数として数えていたため、`@cpu ["avx2"]` の関数の `i32x8` の `Simd.sum_lanes` が上の `@llvm.vector.reduce.add.v8i32` で拒否されていた（`tests/multiversion.rs` の `cpu_versions_drop_debug_information_and_keep_trap_sites` が失敗）。`@llvm.` の呼び出しは各版の命令セットで版の中に下降されるので、境界にも版を作る対象にもしない。同じテストに intrinsic の呼び出しの検査を足した。関数値・`extern` を通す 256-bit のベクトルは従来どおり `E1005` である。

### テスト

- `tests/simd.rs` の `integer_lane_sums_of_8_lanes_or_more_reduce_once_on_native_targets`（新規）: 整数 16 型と浮動小数点 4 型（`f32x4`・`f32x8`・`f64x2`・`f64x4`）の `Simd.sum_lanes` の関数本体を、native・WASM・WASM simd128 の 3 通りで検査する。native の 8 レーン以上の整数 10 型は intrinsic の呼び出しだけ（`extractelement` なし）で宣言が IR に 1 回、それ以外は左結合の連鎖（`adds_lanes_in_order`: レーン 0 から昇順の `extractelement` と、直前の和を第 1 被演算子にする `add`／`fadd`。木の形は拒否することも確かめる）で、intrinsic の宣言がない。IR の決定性も確かめる。変更前の生成では失敗することを確かめた。
- `tests/fixtures/simd/Main.tz` の `lanes_*`（新規、16 型）と `tests/features.mjs` の suite `simd` の 320 件（新規）: レーン i を、パターンの第 i ビットが 1 なら `high`、0 なら `low` にしたベクトルの和。全レーン `255ubyte`、符号付きの `MIN`／`MAX` の混在、符号なしの最上位ビットをまたぐ和を、パターン 5 種 × 値の組 4 種で、期待値を JavaScript の BigInt で独立に計算した。
- `cargo nextest run --locked --test suite_numeric`: 190 件成功（`simd::` は 6 → 7 件）。
- `cargo test --locked --lib`: 834 件成功、1 件 ignored（`llvm_split` のリポジトリの全プロジェクトの分割の検査は、新しい `benchmarks/simd_sum` を含む）。
- `cargo nextest run --locked --test suite_frontend --test suite_tooling --test suite_codegen`（`formatter::`・`kg::`・`llvm_handoff::`。`benchmarks/` を走査する検査）: 77 件成功。
- `node tests/simd.mjs target/debug/tsuzuri`（features の suite `simd` を、generic の CPU と scalar の WASM、`-mcpu=native` と simd128 の WASM の 2 通りで、native と WASM の `-O0`／`-O3`）: 既定の Clang（Apple clang 21）では 1 回目が 1073 件成功（753 → 1073）、2 回目が既存の D7 の不具合で `bitmask_8x32(0)` で失敗（変更前のコンパイラでも同じ。`lanes_*` はその前に実行され成功）。`TSUZURI_CLANG` を Homebrew の LLVM 23.1.1 にすると 2 回とも 1073 件成功。
- `node tests/wasm_simd.mjs target/debug/tsuzuri`: Apple clang 21・LLVM 23.1.1 とも成功。
- `--backend fast`: `FAST_FORCE=1 node tests/fast_backend.mjs parity features=<wrapper>,simd`（`--features fast-backend` の dev ビルド）で、wasm32 の 2 ビルドを高速バックエンドに回した suite `simd` が成功（native の IR は `half_simd` の `half` のため Clang へ戻る。既存の制約）。そこで `lanes_*` の 16 関数だけのプロジェクトを `--backend fast -O0`・`--backend llvm -O0`・`-O3` の native object にして C のホストから 320 件を呼び、3 通りとも全件一致した（intrinsic を含む 10 型を Cranelift が翻訳する）。
- `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets --locked -- -D warnings`: 成功。`tsuzuri fmt --check benchmarks/simd_sum`: 整形済み（追加した `lanes_*` も整形済み）。
- `node scripts/repo-kb.mjs build`（警告 0）・`verify`、`node scripts/check-guide-lite.mjs`（87 件）: 成功。`node scripts/check-links.mjs` は、このチケットの旧パスを指す 3 か所（`_features/D27-regex-hybrid-dfa-and-simd-prefilters.md`・`_features/F23-simd-alignr-and-256bit-lane-swizzle.md`・`_perfs/README.md`）だけが切れている（バッチトレインの統合で直す）。`node scripts/gen-docs.mjs --check` は統合まで実行しない。
- x86-64 は実機がなく実行していない（Rosetta もない）。

### 生成コード

- IR: `@tz.builtin.Simd.sum_lanes.i8ux16` の本体は `%v0 = call i8 @llvm.vector.reduce.add.v16i8(<16 x i8> %arg0)` と `ret` だけになった（変更前は `extractelement` 16 個と `add` 15 個）。浮動小数点 6 型の本体は前後で 1 byte も同じ。`benchmarks/simd`（`i64x2`）の IR、`tests/fixtures/simd` と `benchmarks/simd_sum` の `.wasm`（scalar／simd128、`-O0`／`-O3`）は前後で byte 単位で同じ。release と dev のコンパイラは `benchmarks/simd_sum` に同じ IR を出す。
- AArch64 `-O0`（Apple clang 21、関数を `noinline` にした本体の命令数）: `i8ux16` 47 → 3（`addv.16b`・`fmov`・`ret`）、`i16ux8` 23 → 3（`addv.8h`）、`i8x32` 95 → 4、`i16x16` 47 → 4、`i32x8` 24 → 4（`add.4s` の後に `addv.4s`）。連鎖のままの `i32x4`（12）・`i64x2`（6）は同じ。
- AArch64 `-O3`: `i8ux16`・`i16ux8`・`i32x4` の本体は前後とも `addv.16b`・`addv.8h`・`addv.4s`（`i32x4` は連鎖から LLVM が生成する）。`benchmarks/simd_sum` の 8 カーネルを `noinline` にして比べると、Apple clang 21 は `i32x8` だけが変わり（378 → 17 命令。要素ごとの挿入によるベクトル化から `ldp`・`add.4s`・`addv.4s` の単純なループへ）、LLVM 21.1.8・23.1.1 は 8 カーネルとも前後で同じ機械語。
- x86-64 `-O3`（`--target x86_64-unknown-linux-gnu` の IR を Apple clang 21 でアセンブリにした。SSE2 と `-mavx2`）: 8 カーネルとも前後で同じ機械語。intrinsic の下降は 8 ビットが `pshufd`・`paddb`・`psadbw`、16 ビットが `pshufd`・`paddw`・`psrld` の段、32 ビットが `pshufd`・`paddd` の段。

### 計測（Apple M1 Max、Apple clang 21、Node.js 20.19.6）

`benchmarks/simd_sum`（256 KiB の乱数のバイト列、チャンクごとの `Simd.sum_lanes` を `i64` へ加算。値は 1 回の走査の µs）。前は f45be594 の dev ビルド、後はこの木の `--release` のビルド（両者の IR は同じ生成器の出力で、後の release と dev の IR が同一なことを確かめた）。前と後を交互に 5〜7 回実行し、各回は 5 標本の最小で、表は回ごとの値の最小（括弧は中央値）。同じ機械で他の作業が動いていた（load average 34〜214）。

| 形 | native `-O3` 前 | 後 | native `-O0` 前 | 後 |
| --- | --- | --- | --- | --- |
| `i8ux16` | 12.28 (12.48) | 12.12 (12.32) | 86.63 (88.57) | 42.93 (44.27) |
| `i8ux32` | 6.16 (6.27) | 6.04 (6.27) | 88.03 (89.40) | 21.87 (22.17) |
| `i16x8` | 12.22 (12.31) | 12.10 (12.25) | 49.90 (50.23) | 44.50 (44.97) |
| `i16x16` | 6.18 (6.31) | 6.12 (6.24) | 42.37 (43.57) | 21.30 (22.40) |
| `i32x4` | 4.29 (4.34) | 4.27 (4.40) | 44.83 (45.57) | 45.40 (45.47) |
| `i32x8` | 7.61 (7.81) | 6.09 (6.28) | 23.40 (24.60) | 22.10 (22.63) |
| `i64x2` | 3.33 (3.42) | 3.35 (3.42) | 41.17 (41.63) | 41.10 (41.63) |
| `i64x4` | 3.96 (4.04) | 3.92 (4.07) | 22.20 (22.47) | 21.87 (22.37) |

- native `-O3`: `i32x8` が 1.25 倍速く、ほかは機械語が同じで差は雑音の範囲。`-O0`: `i8ux16` 2.02 倍、`i8ux32` 4.03 倍、`i16x8` 1.12 倍、`i16x16` 1.99 倍、`i32x8` 1.06 倍。2・4 レーンは同じ。
- WebAssembly: `.wasm` が前後で同じなので速度も同じ。
- `--backend fast`（native `-O0`、`Bench.consume` の障壁を除いた写し）: 8 形とも差なし（`i8ux16` 127.20 → 125.80 µs など）。
- 区分を決めた、全 16 型を intrinsic にした版（D1・D3。最終の実装ではない）の値: native `-O3` で `i32x4` 4.27 → 11.85、`i64x2` 3.32 → 8.30、`i32x8` 7.59 → 6.22（ほかは同じ）。WASM simd128（`node --no-liftoff`）で `i8ux16` 35.37 → 30.07、`i8ux32` 57.19 → 15.97、`i16x8` 19.60 → 28.08、`i16x16` 17.95 → 15.18、`i32x4` 11.10 → 95.66、`i32x8` 10.02 → 8.29、`i64x2` 21.35 → 6.44、`i64x4` 10.42 → 4.37。simd128 なしの WASM で `i8ux32` 37.47 → 53.59、`i16x8` 19.58 → 20.64、`i32x4` 11.05 → 13.01、`i64x2` 10.46 → 6.25、`i64x4` 10.37 → 5.80（`i8ux16`・`i16x16`・`i32x8` は同じ）。
- x86-64 の速度は実機がなく未計測。

### 更新した文書

- `docs/language/05-control-and-expressions.md`: SIMD 値型の節の `Simd.sum_lanes` に、整数の和は加算の順序によらず昇順の和と同一であること、native の 8 レーン以上の 10 型の下降、連鎖のままの型とその理由。
- `docs/architecture/01-overview-and-principles.md`: モジュール表の `src/simd.rs`／`src/llvm_simd.rs` の行と、F19 の段落の後の PR22 の段落（区分、理由、検証）。
- Tsuzuri-Reference: `docs/stdlib/numeric/simd.md`（要点、関数表の行、新しい節「整数ベクトルの水平和」と実行例）。
- `docs/benchmarks.md`・`_perfs/README.md`・`docs/language.md`・`docs/architecture.md` はバッチトレインの統合で更新する。

### 変更したファイル

- コンパイラ: `src/llvm_simd.rs`、`src/llvm_cpu.rs`
- テスト: `tests/simd.rs`、`tests/multiversion.rs`、`tests/features.mjs`、`tests/fixtures/simd/Main.tz`
- 計測: `benchmarks/simd_sum/Main.tz`・`bench.c`・`bench.mjs`（新規）
- 文書: `docs/language/05-control-and-expressions.md`、`docs/architecture/01-overview-and-principles.md`
- チケット: `_perfs/PR22-integer-simd-sum-lanes-vector-reduce.md`（`_perfs/_completed/` へ移動）
