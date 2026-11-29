# D15: 10進固定小数点プリミティブ型（`fix64<S>`・`fix128<S>`）

| 項目 | 内容 |
| --- | --- |
| ID | D15 |
| 優先度 | P1（金額・数量・時刻・計測値など小数桁数が定まる領域で、10進誤差ゼロと整数 1 命令・SIMD 級の実行速度を両立する） |
| 規模 | XL（Phase 1: 具象スケール `fix64<S>`／`fix128<S>` のプリミティブ型・リテラル・演算・型変換・基本型クラス、Phase 2: `const S: i64` ジェネリック対応・`std/Fixed.tz` 厳密／検査付き API・`Json`／`Monoid`／`TensorElement`／`const def`・性能実測） |
| 依存 | [A16](_completed/A16-fixed-arrays.md), [A23](_completed/A23-integer-overflow-intent.md), [D01](_completed/D01-display-parse-format.md), [NC19](_completed/NC19-operator-extension-instances.md), [NC20](_completed/NC20-compound-assignment-and-mutable-index-views.md), ([D16](D16-rational-primitives.md)) |
| 後続 | –（[D16](D16-rational-primitives.md) と相互に `as` キャストで接続。後に入るチケットが直接変換を足す） |
| 状態 | done |
| 起票 | 2026-11-29（[GUIDE D-69](GUIDE.md#d-69-高速厳密な小数数値基盤10進固定小数点プリミティブ有理数プリミティブd32d64-bid-高速化d15d17)。利用者の依頼「現実的に「高速＆誤差なし」を実現する3つのアプローチの実装を進めるためのチケットを _features に作成してください。なお、1. と 2. は新しいプリミティブ型として実装してください。」から起票。HEAD `fc5d77ac` で確認） |
| 承認 | 方向性（新しいプリミティブ型としての実装）は利用者指示により承認済み（D-69）。決定事項 D1〜D6 の細目（型名・スケール上限・乗除算丸め規約・D-55 登録）は着手前に確認または既定案で進める |
| 改善する劣位 | `f32`／`f64` は `0.1 + 0.2 != 0.3` の2進表現誤差と非結合性（SIMD／並列リダクションでビットが変わる）を持ち、`d32`／`d64` は指数合わせとソフトウェア演算のため整数命令より遅い。SQL の `DECIMAL(P, S)` や金融エンジンの scaled integer に相当する言語組み込みの 10進固定小数点プリミティブ型がない |
| 手本にする既存実装 | `Type::FixedArray(Box<Type>, Box<Type>)` と `Type::Length(u64)`（`src/check.rs`・`src/parser.rs` の A16 `const N: i64` 解決）、`Type::Decimal`／`Type::Integer`（`src/numeric.rs`・`src/llvm.rs`・`src/llvm_overflow.rs`・`src/llvm_display.rs`・`src/llvm_hash.rs`）、演算子の拡張インスタンス（[NC19](_completed/NC19-operator-extension-instances.md)）、複合代入（[NC20](_completed/NC20-compound-assignment-and-mutable-index-views.md)） |
| 主な影響ファイル | `src/check.rs`・`src/numeric.rs`・`src/polymorph.rs`・`src/type_arena.rs`・`src/ownership.rs`・`src/call_specialization.rs`・`src/constants.rs`・`src/const_rules.rs`・`src/const_static.rs`・`src/const_machine.rs`・`src/pure_rules.rs`・`src/exhaustiveness.rs`・`src/anonymous_union.rs`・`src/prove_smt.rs`・`src/llvm.rs`・`src/llvm_layout.rs`・`src/llvm_frame.rs`・`src/llvm_escape.rs`・`src/llvm_facts.rs`・`src/llvm_overflow.rs`・`src/llvm_display.rs`・`src/llvm_hash.rs`・`src/llvm_debug.rs`・`src/abi.rs`・`src/llvm_abi.rs`・`src/bindings.rs`・`src/bindings_native.rs`・`src/kg/ids.rs`・`src/kg/layout.rs`・`src/stdlib.rs`・`src/diagnostic_kinds.rs`・`std/Fixed.tz`（新規）・`std/Monoids.tz`・`std/TensorElement.tt`・`tests/fixed_point.rs`（新規）・`tests/fixtures/fixed_point/Main.tz`（新規）・`tests/features.mjs`・`benchmarks/`・`docs/language.md`・`docs/architecture.md`・`docs/benchmarks.md`（および Tsuzuri-Reference の関連ページ） |

## 実装者向け早見

- 範囲: コンパイル時定数スケール $S$（$10^{-S}$）を型の一部として持ち、実行時は単一の符号付き整数（`i64` または `i128`）として表現される新しいプリミティブ型 **`fix64<S>`**（$0 \le S \le 18$）と **`fix128<S>`**（$0 \le S \le 38$）を導入する。
  - **Phase 1**: 具象スケール `fix64<S>`／`fix128<S>`（リテラル・`const` 定数指定）、文脈型推論による厳密 10進リテラル（丸めが必要な桁数はコンパイルエラー）、四則・剰余・単項 `-`・比較・複合代入、`@checked` と `--overflow-report`、`as` 明示キャスト、`Eq`・`Ord`・`Hash`・`Display`・`Format`・`Parse`・`Default`。
  - **Phase 2**: スケール変数 `const S: i64` によるジェネリック関数／型、`std/Fixed.tz`（`Fixed.from_raw`／`to_raw`、整数スカラーとの OEI `*`／`/`、丸め誤差を一切許さない `Fixed.mul_exact`／`div_exact`／`rescale_exact`、`checked_*`／`saturating_*`／`wrapping_*`、丸め関数）、`const def` 評価、`Json.Encode`／`Decode`、`Monoids`・`TensorElement` 統合、SIMD 自動ベクトル化とベンチマーク実測。
- 最初に読む: ① [GUIDE D-69](GUIDE.md#d-69-高速厳密な小数数値基盤10進固定小数点プリミティブ有理数プリミティブd32d64-bid-高速化d15d17) と [GUIDE §6.3](GUIDE.md#63-新しい型type-のバリアントまたは-typerecord-の拡張)・[§6.9](GUIDE.md#69-p2-以降に増えた走査箇所) ② `src/check.rs` の `Type::FixedArray` と `resolve_length`（14298〜14570 行付近） ③ `src/numeric.rs` の `decimal_literal` ④ `src/llvm.rs` の `binary`・`cast` と `src/llvm_overflow.rs`。
- 最初に書くテスト: `tests/fixed_point.rs` で `let a: fix64<2> = 0.10; let b: fix64<2> = 0.20; a + b == 0.30` の受理、`let bad: fix64<2> = 0.123` のコンパイル時拒否（精度超過）、および `--emit llvm` で `fix64<2>` の `+`／`-`／`<` が単一の `add i64`／`sub i64`／`icmp slt i64` になり `@tz_soft_` を一切呼ばないことの検査。
- 触ってはいけない: `fix64`／`fix128` を使わない既存プログラムの生成 IR・バイナリ・WASM import（0 個のまま）。`std::mem::size_of::<Type>()` の上限（32 bytes 以下を厳守）。暗黙の型変換やリテラルの黙った丸め。
- 完了の見分け方: `0.1 + 0.2 == 0.3` が `fix64<2>` で `add i64` 1 命令に落ち、配列合計ループが `-O3` で SIMD 命令（AArch64 `add.2d`／x86-64 `vpaddq`／WASM `i64x2.add`）へ自動ベクトル化され、native／WASM × `-O0`／`-O3` の全参照テストが一致する。

## 目的

`f32`／`f64` はハードウェアで高速な反面、`0.1` のような日常的な 10進小数を正確に表現できず、さらに浮動小数点加算が結合法則を満たさないため SIMD や並列リダクションで結果が変わる。一方、`d32`／`d64` は 10進表現を持つものの、要素ごとに動的な指数を持つため加減算のたびに指数合わせが必要となり、CPU の整数加算 1 命令や SIMD 並列加算の速度には原理的に到達できない。

本チケットは、小数点位置 $10^{-S}$ を型レベルで固定したプリミティブ型 `fix64<S>` と `fix128<S>` を導入することで、以下を同時に達成する。

1. **10進表現誤差ゼロ**: $S$ 桁以内の 10進リテラル・加減算・整数倍で誤差が完全にゼロ（表現できない桁数のリテラルはコンパイル時に拒否）。
2. **`f64` と同等以上の最高速実行**: 加減算・比較・単項負符号が単一の整数命令（`add`／`sub`／`icmp`）に直結し、SIMD 自動ベクトル化および `Parallel`／`Monoid` の並列リダクションでも逐次実行と 1 bit も違わない決定的結果を得る。
3. **高速な定数スケール乗算**: 具象スケール $S$ に対する `fix64<S> * fix64<S>` の $10^S$ 除算がコンパイル時定数となり、LLVM の逆数乗算最適化によりハードウェア除算命令なしで実行できる。

## 着手条件と停止条件

### 着手条件

- [A16](_completed/A16-fixed-arrays.md)・[A23](_completed/A23-integer-overflow-intent.md)・[D01](_completed/D01-display-parse-format.md)・[NC19](_completed/NC19-operator-extension-instances.md)・[NC20](_completed/NC20-compound-assignment-and-mutable-index-views.md) が done（HEAD `fc5d77ac` でいずれも done）。
- 着手時点の HEAD で共有定数（`RESERVED_MODULES.len()`、`KIND_COUNT`、`BUILTIN_CLASSES` など）を確認する（GUIDE-LITE §11）。

### 停止条件

- **S1** `Type::FixedPoint` の追加によって `std::mem::size_of::<Type>()` が 32 bytes を超える場合。
- **S2** `fix64`／`fix128` を使わない既存の `tests/fixtures/*`・`examples/*` の生成 IR・object・`.wasm` が変わる場合（Phase 2 の `RESERVED_MODULES` 追加に伴う利用者モジュール名衝突検査を除く）。
- **S3** `fix64<S>` の配列加算ループが Clang `-O3` で `i64` と同じ SIMD ループへ下がらず、設計上の阻害要因が見つかった場合。
- **S4** GUIDE-LITE §9 の共通の条件。

## 現状（HEAD `fc5d77ac` で確認）

- `src/check.rs:140-195`: `Type` には `Integer(u16, bool)`・`Binary(u16)`・`Decimal(u16)` があり、`FixedArray(Box<Type>, Box<Type>)` と `Length(u64)` によって型レベルの非負整数定数および `const N: i64` 型パラメータ（`Type::Variable("#N")`）の解決基盤がすでに実装されている。
- `src/parser.rs:3540`: `Parser::type_arguments` は `<...>` 内に型だけでなく整数リテラル（`TypeExprKind::Length`）や定数識別子を受け付ける。そのため **`fix64<2>` や `fix128<SCALE>` はパーサや `syntax_codec.rs`（`FRONTEND_FORMAT`）を一切変更せずに既存の `TypeExprKind::Apply` として構文解析できる**。
- `src/check.rs:14298`: 現在 `TypeExprKind::Apply(head, args)` の冒頭で `numeric::primitive(&head.text).is_some()` を「型引数を取らない型」として一律に拒否している。
- `src/numeric.rs:108-160`: 小数リテラルは `Type::Binary` と `Type::Decimal` だけを処理し、文脈がない場合は `f64` へ推論される。

## 変えてはいけない意味

- 既存の整数型・2進浮動小数点型・10進浮動小数点型（`d32`／`d64`／`d128`）・`bigint` の構文・型推論・丸め・トラップ・ABI。
- 文脈のない小数リテラル（例: `let x = 1.5`）の既定型が `f64` である規則（`docs/language.md:4969`）。
- 異なる数値型または異なるスケール `fix64<2>` と `fix64<4>` の間の暗黙変換を行わない規則。
- 既定の WASM 出力がインポート 0 個である契約。

## 仕様

### Phase 1: プリミティブ型 `fix64<S>`・`fix128<S>` の核

#### 1. 型表現とスケール範囲

- 型構文: `fix64<S>`（$0 \le S \le 18$）および `fix128<S>`（$0 \le S \le 38$）。
  - Phase 1 では `S` に接尾辞なしの 10進非負整数リテラル、または整数リテラル値を持つ `const`（`i64`）を書ける（`resolve_length` と同じ規則）。
  - 型引数なしの裸の `fix64`／`fix128`、または 2 個以上の引数は `E1004`（kind `fixed_point_scale_arity`、例: `"type 'fix64' requires one scale argument 'fix64<S>' with S in 0..=18"`）。
  - 範囲外の `S`（`fix64<19>`、`fix128<39>`、負数）は `E1003`（kind `fixed_point_scale_out_of_range`）。上限を 18／38 とするのは、$10^{18} < 2^{63}-1 < 10^{19}$ および $10^{38} < 2^{127}-1 < 10^{39}$ により、`1.0`（$= 10^S$）が必ず表現可能であるためである。
- メモリ表現・性質:
  - `fix64<S>`: 符号付き 64-bit 整数 `m: i64` 1 個（実数値 $m \times 10^{-S}$、8 bytes、align 8）。LLVM 型は `i64`。
  - `fix128<S>`: 符号付き 128-bit 整数 `m: i128` 1 個（実数値 $m \times 10^{-S}$、16 bytes、align 16）。LLVM 型は `i128`。
  - いずれも `Copy`・`!needs_drop`・`Send`・`Sync`・`can_capture`・`!carries_loans` であり、`NaN`・`±Inf`・`-0` を持たない（`0` の表現は `m == 0` ただ 1 つ）。

#### 2. リテラルとコンパイル時検査

- 期待型が `fix64<S>` または `fix128<S>` に解決される文脈では、接尾辞なしの整数リテラル（`0`、`42`、`-10`）および小数・指数リテラル（`0.1`、`12.34`、`1.5e-2`）を、`f64` を一切経由せず 10進文字列から直接スケール済み整数 $m = \text{value} \times 10^S$ に変換する。
- **厳密リテラル規則（黙った丸めの禁止）**:
  - リテラルの小数点以下の有効桁が $10^{-S}$ より細かい非ゼロ桁を持つ場合（例: `let x: fix64<2> = 0.125`、`1e-3` を `fix64<2>` へ束縛）、丸めずにコンパイルエラー `E1003`（kind `fixed_point_literal_inexact`、help に必要スケール `fix64<3>` または明示丸めを案内）とする。末尾のゼロ（`let x: fix64<2> = 1.200` → $m = 120$）は正確なので受理する。
  - スケール後の整数 $m$ が符号付き 64-bit／128-bit の範囲 `[-2^(W-1), 2^(W-1)-1]` を超える場合はコンパイルエラー `E1003`（kind `fixed_point_literal_out_of_range`）。

#### 3. 演算子とオーバーフロー・丸め意味論

同一型 `fixW<S>` 同士の二項演算・単項演算を提供する（異なるスケール `fix64<2>` と `fix64<4>` の直接演算は `E1003` とし、暗黙のスケーリングはしない）。

| 演算 | 意味論 | 生成コード（既定） |
| --- | --- | --- |
| `a + b`、`a - b`、`-a` | 誤差ゼロ。既定は $2^W$ モジュロ折り返し、`@checked` 内は `OverflowException`、`--overflow-report`（`tsuzuri test` 既定）で報告（A23 と同一契約） | 単一の `add i64`／`sub i64`（`fix128` は `i128`）。ループの SIMD 自動ベクトル化を妨げない |
| `a == b`、`!=`、`<`、`<=`、`>`、`>=` | スケール済み整数 $m_a, m_b$ の順序・等価比較（誤差ゼロ・全順序） | 単一の `icmp eq/ne/slt/sle/sgt/sge` |
| `a % b` | $m_a \bmod m_b$（ゼロ方向切り捨て除算に対応する厳密な端数、誤差ゼロ）。`b == 0` または `MIN % -1.0` 相当（`S == 0` かつ `b == -1`）は整数と同じくトラップ | ゼロ検査＋`srem` |
| `a * b` | 正確な積 $p = m_a \times m_b$ を倍幅整数（`fix64` は `i128`、`fix128` は 256-bit 整数）で計算し、$10^S$ で**最近接偶数丸め（ties-to-even）**して $W$-bit へ収める。中間積では決してオーバーフローせず、丸め後の商が $W$-bit を超えたときだけ折り返し（`@checked` では `OverflowException`、`--overflow-report` で報告） | `S == 0` は `mul`。具象 $S \ge 1$ の `fix64<S>` は `sext`→`mul i128`→定数 $10^S$ 除算（LLVM が逆数乗算へ最適化）＋偶数丸め判定 |
| `a / b` | `b == 0` は `TrapKind::IntegerDivisionByZero` でトラップ。正確な商 $(m_a \times 10^S) / m_b$ を倍幅整数で計算し、**最近接偶数丸め（ties-to-even）**して $W$-bit へ収める（商のオーバーフローは `*` と同じ扱い） | ゼロ検査＋倍幅スケーリング除算＋偶数丸め判定 |
| `+=`、`-=`、`*=`、`/=`、`%=` | `p = p op e` と同一意味（NC20） | 組み込み数値型と同じインプレース更新 |

#### 4. 明示キャスト `as` と組み込み型クラス

- `value as Target`:
  - `fixW1<S1> as fixW2<S2>`: $S_2 \ge S_1$ は $m \times 10^{S_2 - S_1}$（縮小幅は下位ビットまたは飽和ではなく浮動小数点系と揃えるか整数系と揃えるかを D4 で固定: **既定案は実数値保存の飽和＋縮小スケール時は最近接偶数丸め**）。
  - 整数 `i8..i128u` → `fixW<S>`: 実数値 $n \times 10^S$（範囲外は飽和）。`fixW<S>` → 整数 `i8..i128u`: ゼロ方向切り捨て $\text{trunc}(m / 10^S)$、範囲外は飽和（`docs/language.md:5000` の浮動小数点→整数規則と一致）。
  - `f16..f128`／`d32..d128` ↔ `fixW<S>`: 最近接偶数丸め、`fixW<S>` 側への変換で範囲外は飽和、`NaN` は `0`。
  - [D16](D16-rational-primitives.md) が実装済みの場合は `r64`／`r128` ↔ `fixW<S>` も同じ規則で相互変換する。
- 型クラス:
  - `Eq`・`Ord`・`Hash`（型タグ＋スケール $S$＋`m` のバイト列。単一表現なので正規化不要で高速）・`Display`（例: `fix64<2>` の `120` は `"1.20"` のようにスケール桁数 $S$ を保持して出力）・`Format`（`f`／`e` 等の書式指定対応）・`Parse`（10進文字列の厳密または最近接偶数解析）・`Default`（`0`）・`Add`／`Sub`／`Mul`／`Div`／`Rem`／`Neg`・`AddAssign`〜`RemAssign`。

### Phase 2: `const S: i64` 多相・`std/Fixed.tz` 厳密 API・エコシステム統合

1. **スケール多相（`const S: i64`）**:
   - `def sum<const S: i64> :: [fix64<S>] -> fix64<S>` や `record Money<const S: i64> { amount: fix64<S> }` を、[A16](_completed/A16-fixed-arrays.md) Phase 2 の `Type::Variable("#S")` 単一化・単相化と同じ機構で解決する。
2. **`std/Fixed.tz` モジュール（opt-in、D-59 準拠で対象引数は最後）**:
   - 生表現とメタ情報: `Fixed.from_raw`・`Fixed.to_raw`・`Fixed.scale`。
   - **完全誤差ゼロ保証 API**:
     - `Fixed.div_exact :: fixW<S> -> fixW<S> -> Maybe<fixW<S>>`（割り切れず端数が出る場合や 0 除算・オーバーフロー時は `None` を返し、丸め誤差が 1 ulp も混入しないことを型で保証）。
     - `Fixed.mul_exact :: fixW<S> -> fixW<S> -> Maybe<fixW<S>>`（$10^{-S}$ 未満の非ゼロ端数が出る場合やオーバーフロー時は `None`）。
     - `Fixed.rescale_exact :: fixW1<S1> -> Maybe<fixW2<S2>>`（桁落ちやオーバーフローが起きるときは `None`）。
   - 明示丸め・検査付き算術:
     - `Fixed.rescale_round_even`・`Fixed.rescale_trunc`、`Fixed.mul_trunc`・`Fixed.div_trunc`。
     - `Fixed.checked_add`／`checked_sub`／`checked_mul`／`checked_div`／`checked_neg`、`Fixed.saturating_add`／`saturating_sub`／`saturating_mul`、`Fixed.wrapping_add`／`wrapping_sub`。
     - `Fixed.abs`・`Fixed.min`・`Fixed.max`・`Fixed.clamp`・`Fixed.floor`・`Fixed.ceil`・`Fixed.trunc`・`Fixed.round`・`Fixed.round_even`。
   - **整数スカラーとの演算子拡張インスタンス（OEI、NC19）**:
     - `fix64<S> * i64 -> fix64<S>`、`i64 * fix64<S> -> fix64<S>`、`fix64<S> / i64 -> fix64<S>`（および `fix128<S>` と `i128`）。`price * 3i64` が単一の `mul i64`（誤差ゼロ）になる。
3. **コンパイル時評価・直列化・並列／テンソル・契約証明**:
   - `const`／`const def`（`src/constants.rs`・`src/const_machine.rs`）で `fix64<S>`／`fix128<S>` を評価可能にする。
   - `Json.Encode`／`Json.Decode`：`f64` を経由せず正確な 10進数値トークンとして読み書きする。
   - `Monoids.Sum`／`Parallel.fold`（加算が厳密に結合的なので並列還元が安全に使える）、`TensorElement`、`prove_smt.rs`（`(_ BitVec 64)`／`(_ BitVec 128)` への直接対応付け）。
   - 公開 ABI（`export def`／`extern def`）：`fix64<S>` を C の `int64_t`（WASM `i64`）として受け渡しできるようにするかは D6 で確定する（Phase 1 は `exportable = false` から始め、安全に段階開放する）。

## 設計

- **`Type` のサイズ維持**:
  `Type::FixedPoint(u16, Box<Type>)` を追加する。第 1 要素はビット幅（`64` または `128`）、第 2 要素は `Type::FixedArray` の長さと同じく `Type::Length(s)`・`Type::Variable("#S")`・`Type::Infer(id)` のいずれかを格納する。ペイロードは `2 + 8` bytes であり、`std::mem::size_of::<Type>() <= 32` を壊さない。
- **定数 $10^S$ 乗除算のコード生成**:
  単相化後の LLVM 生成時点ではすべての `fix64<S>`／`fix128<S>` の `S` が具象 `Type::Length(s)` に確定している。
  - `fix64<S>` の乗算は `sext i64 -> i128` で `p = a * b` を求め、`d = 10^S`（定数 `i128`）で `q = sdiv i128 p, d`・`r = srem i128 p, d` を計算して `|2*r| > d || (|2*r| == d && (q & 1) != 0)` で丸め補正する。`d` がコンパイル時定数であるため Clang `-O3` が逆数乗算へ展開する。
  - `fix128<S>` の乗除算は `i128` から溢れないようランタイムの軽量 256-bit 整数補助関数 `@tz.fixed128.mul(i128, i128, i32) -> { i128, i1 }` / `@tz.fixed128.div`（`src/runtime/numeric.c` または `fixed.ll`、ヒープ確保ゼロ・`tzrt_big` 不使用の 4 語 `u64[4]` 演算）で処理する。

## 前提とする他チケットのインターフェース

- [A16](_completed/A16-fixed-arrays.md): `Type::Length(u64)`、`const S: i64` パラメータ（`#S`）、`resolve_length`。
- [A23](_completed/A23-integer-overflow-intent.md): `@checked` および `--overflow-report` のオーバーフロー計装経路（`src/llvm_overflow.rs`）。
- [NC19](_completed/NC19-operator-extension-instances.md)・[NC20](_completed/NC20-compound-assignment-and-mutable-index-views.md): 3 引数演算子インスタンスと複合代入。
- 弱い依存 [D16](D16-rational-primitives.md): `r64`／`r128` との直接 `as` キャスト（後からマージされる側が追加）。

## 他チケットへ提供するインターフェース

- `Type::FixedPoint(u16, Box<Type>)` および `std/Fixed.tz`。

## 実装手順

### Phase 1

1. **変更**: `src/check.rs`、`src/numeric.rs`、`src/polymorph.rs`、`src/type_arena.rs`、`src/diagnostic_kinds.rs`。**内容**: `Type::FixedPoint(u16, Box<Type>)` の追加、`size_of::<Type>() <= 32` アサーション確認、`fix64<S>`／`fix128<S>` の型解決と範囲検査、文脈リテラル解析（厳密桁数検査・範囲検査）を実装する。**確認**: `cargo test --locked --test fixed_point`（型解決・リテラル受理／拒否）、T1。
2. **変更**: GUIDE §6.3・§6.9 の全走査箇所（`ownership.rs`、`call_specialization.rs`、`exhaustiveness.rs`、`anonymous_union.rs`、`docgen.rs`、`semantic.rs`、`kg/`、`llvm_layout.rs`、`llvm_frame.rs`、`llvm_debug.rs` 等）。**内容**: `Type::FixedPoint` の性質・レイアウト・表示・型クラス組み込みインスタンス（`Eq`〜`RemAssign`・`Display`・`Format`・`Parse`・`Hash`・`Default`）を接続する。**確認**: `tsuzuri fmt --check`・`tsuzuri doc`・LSP hover を含む Rust テスト、T1。
3. **変更**: `src/llvm.rs`、`src/llvm_overflow.rs`、`src/llvm_display.rs`、`src/llvm_hash.rs`、`src/runtime/numeric.c`（`fix128` の 256-bit 乗除算・表示解析補助）、`src/runtime/generate.py`。**内容**: 四則・剰余・比較・`@checked`・`--overflow-report`・`as` キャスト・`Display`／`Format`／`Parse`／`Hash` のコード生成を実装する。**確認**: `sh scripts/check-runtime-includes.sh`、`tests/features.mjs` の `fixed_point` スイート（native／WASM × `-O0`／`-O3`、`live == 0`、WASM import 0 個）、T2。

### Phase 2

4. **変更**: `src/check.rs`、`src/polymorph.rs`、`std/Fixed.tz`、`src/stdlib.rs`、`tests/std_argument_order.rs`、`tests/std_examples.rs`。**内容**: `const S: i64` ジェネリック対応、`std/Fixed.tz`（`from_raw`／`to_raw`・`div_exact`／`mul_exact`／`rescale_exact`・`checked_*`／`saturating_*`・丸め API・整数スカラー OEI）を追加する。**確認**: `honors_the_exact_specialization_limit`、`std_argument_order`、`tsuzuri test --doc`、T1。
5. **変更**: `src/constants.rs`、`src/const_machine.rs`、`src/prove_smt.rs`、`std/Json.tz`、`std/Monoids.tz`、`std/TensorElement.tt`、`benchmarks/`、`docs/`。**内容**: `const def` 評価、`Json` 直列化、`Monoid`／`TensorElement` 対応、SIMD 生成機械語検査と 9 サンプルベンチマーク計測、言語仕様・リファレンス同期。**確認**: T2、`node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs`。

## テスト計画

- **単体・診断テスト（`tests/fixed_point.rs`）**:
  - `fix64<0>`〜`fix64<18>`、`fix128<0>`〜`fix128<38>` の受理と、`fix64`（引数なし）・`fix64<19>`・`fix128<39>`・異なるスケール間の `+`・非ゼロ端数リテラル `let x: fix64<2> = 0.001` の診断コード・kind 照合。
  - 生成 IR に `@tz_soft_` が現れず、`fix64<2>` の `+`／`-`／比較が単一の `add i64`／`sub i64`／`icmp` になることの確認。
- **E2E 参照テスト（`tests/features.mjs` / `tests/fixed_point.mjs`）**:
  - Python `decimal` / `fractions` または JavaScript `BigInt` による独立参照実装と、境界値（`MIN`、`MAX`、`±0`、`10^-S`、ties-to-even のちょうど中間値 `0.005`／`0.015`、中間積が `i64` を超えて最終商が `i64` に収まるケース）を native／WASM × `-O0`／`-O3` で全件照合。
  - `@checked` スコープでの `OverflowException` 捕捉と、`tsuzuri test` の `--overflow-report` 検出。
- **SIMD・性能確認**:
  - `-O3` 逆アセンブルで `[fix64<4>]` の加算・内積準備ループが SIMD 命令へベクトル化されることを確認し、`f64`・`d64` との同条件 9 サンプル計測を `docs/benchmarks.md` に記録する。

## ドキュメント

- `docs/language.md`（数値仕様・リテラル・型変換・演算子・`Fixed` モジュール・診断 kind 表）
- `docs/architecture.md`、`docs/benchmarks.md`
- `Tsuzuri-Reference`（基本型・演算子・`Fixed` 標準ライブラリのページと索引、`scripts/check-docs.mjs` で検証）

## 受け入れ条件

- `0.1 + 0.2 == 0.3` をはじめとする 10進固定小数点演算が誤差ゼロで動作し、精度を超えるリテラルがコンパイル時に拒否されること。
- `fix64<S>` の加減算・比較が `i64` と同一の単一命令・SIMD ループへ生成されること。
- native／WASM × `-O0`／`-O3` で独立参照と全件一致し、ヒープ確保 `live == 0`・WASM import 空・IR 決定性が保たれること。
- `fix64`／`fix128` 未使用プログラムの出力が変わらず、T2・生成ドキュメント検査がすべて通ること。

## 落とし穴

- **中間積のオーバーフロー**: `fix64<8>` で `10_000.00000000 * 10_000.00000000`（$= 10^8$）を計算するとき、内部整数 $m_a = 10^{12}, m_b = 10^{12}$ の積 $10^{24}$ は `i64` を超えるが、$10^8$ で割った商 $10^{16}$ は `i64` に余裕で収まる。必ず倍幅（`fix64` は `i128`、`fix128` は 256-bit）で積・被除数を作ってから $10^S$ で割り、最後の格納時だけオーバーフロー判定すること。
- **負数の最近接偶数丸め**: C／LLVM の `sdiv`／`srem` はゼロ方向切り捨てなので、負の余り `r < 0` の符号扱いを誤ると負数だけ丸め方向が非対称になる。絶対値＋符号 XOR、または符号付きの対称な余り比較 `|2*r| > d || (|2*r| == d && (|q| & 1) == 1)` を徹底し、正負対称性をテストで必ず検証すること。
- **Windows x64 の `i128` 除算ヘルパ（W39・W42）**: `fix128` の 256-bit 補助や `i128` 除算を C ランタイムに書く際、Win64 ABI の `__divti3`／`__udivti3` 呼び出し規約問題を踏まないよう `u64` リム演算で完結させること。
- **新しい `static` 補助関数名（`src/abi.rs`）**: `numeric.c` に非インラインの内部関数が増えると `RESERVED_HOST_SYMBOLS` のテスト（`reserved_symbols_cover_the_runtime_names`）が検出するため、`tzrt_` 接頭辞と `RESERVED_HOST_SYMBOLS` を同期すること。

## 対象外

- 2進固定小数点型（$2^{-B}$ スケール。本チケットは `0.1` の 10進表現誤差解消を目的とするため 10進スケール $10^{-S}$ に集中する）。
- 実行時にスケールが動的に変化する 10進型（それは既存の `d32`／`d64`／`d128` と [D17](_completed/D17-decimal-bid-fast-path.md) の担当）。
- 初等超越関数 `Math.sin`／`exp` 等の `fix64<S>` 直接実装（無理数であり「誤差ゼロ」の対象外。必要な場合は `as f64` または `as d64` を明示する）。

## 決定事項

- **D1（確定）型名と構文**: `fix64<S>`（$0 \le S \le 18$）と `fix128<S>`（$0 \le S \le 38$）とする。既存の `TypeExprKind::Apply` を再利用するため新しい予約語もパーサ拡張も不要。
- **D2（確定）同スケール `*`／`/` の丸め規則**: 組み込みの `*`／`/` は `d64`／`f64`（`NUM-025`）と揃えて**最近接偶数丸め（ties-to-even）**とし、1 ulp の丸めも許さない用途には `Fixed.mul_exact`／`Fixed.div_exact`（`Maybe` 返却）と `Fixed.mul_trunc`／`div_trunc` を提供する。
- **D3（確定）オーバーフロー契約**: 加減乗除の結果が $W$-bit に収まらない場合は `i64`／`i128`（A23）と完全に同じ契約（既定は $2^W$ 折り返し、`@checked` 内は `OverflowException`、`--overflow-report`／`tsuzuri test` 既定で検出、`Fixed.checked_*` で `Maybe`）とする。既定で毎命令トラップ分岐を入れないことで SIMD 自動ベクトル化を 100% 維持する。
- **D4（確定）`as` キャスト規則**: 実数値ベースの変換とし、縮小スケール時は最近接偶数丸め、整数への変換時はゼロ方向切り捨て、表現範囲外は最小値／最大値へ飽和（`NaN` は `0`）とする。生の内部整数ビットの変換は `Fixed.from_raw`／`Fixed.to_raw` で明示的に区別する。
- **D5（確定）D-55 登録**: 型名 `fix64`・`fix128`、opt-in モジュール `Fixed`（`RESERVED_MODULES` 92 → 93）、診断 kind `fixed_point_scale_arity`（`E1004`）・`fixed_point_scale_out_of_range`／`fixed_point_literal_inexact`／`fixed_point_literal_out_of_range`（`E1003`）。新しい診断コード番号は消費しない。
- **D6（確定）公開 C／WASM ABI**: C ヘッダや外部言語の素の `int64_t` にはスケール $S$ の情報がないため、異なるスケールの値や生整数を黙って混同する事故を防ぐべく `export def`／`extern def` では直接公開せず（`E1008`）、ホスト境界では `Fixed.to_raw`／`Fixed.from_raw` を用いて明示的に `i64`／`i128` へ変換して受け渡す契約とする。

## 実装と検証（2026-11-30）

- **実装（Phase 1・Phase 2）**: `Type::FixedPoint(u16, Box<Type>)`（`size_of::<Type>() <= 32` 維持）、厳密 10 進リテラル検査（`numeric::fixed_point_literal`）、スケール多相（`const S: i64`・`Type::Variable("#S")`）、単一整数命令への加減算・比較生成、モジュール内 `@tz.fix64.mul.s{S}` 定数逆数乗算高速経路および `src/runtime/numeric.c` の 128/256-bit `u64[4]` 補助群（`@tz_fix*`、`i128` 除算 libcall 不使用）、`@checked`・`--overflow-report`（`Divide` 対応含む）、`as` キャスト、`Display`・`Format`・`Parse`・`Hash`、29 個の公開 `Fixed.*` 組み込み関数と `std/Fixed.tz` の整数スカラー OEI（複合代入 `*=`・`/=` 対応含む）、`const`／`const def` 評価、`Json`・`Monoids`・`prove_smt.rs` 統合を実装した（なお `TensorCodec` の `.npy`／Safetensors はスケールメタデータを持たないため、D6 と同じ原則により暗黙 `TensorElement` インスタンスではなく `Tensor.map Fixed.to_raw`／`from_raw` による明示変換とする）。
- **検証と性能計測**: `tests/fixed_point.rs`、`tests/fixtures/fixed_point/Main.tz`（`features.mjs` native／WASM × `-O0`／`-O3`）、`tests/fixed_point.mjs`（3,528 件の `BigInt` 独立参照照合、WASM import 0 個、`--overflow-report`、`Alloc.measure` `live == 0`、x86-64 `-O3` での `vpaddq` SIMD ベクトル化確認）、適合性テスト `NUM-031`〜`NUM-033`、および `benchmarks/run-fixed.mjs` による 9 サンプル計測（確保済み配列総和 `0.070 ms` で `f64` 比 9.7x 高速、100 万要素確保＋総和 `1.470 ms` で `d64` 比 6.5x 高速）を実施し、`docs/language.md`・`docs/architecture.md`・`docs/benchmarks.md` に記録した。

