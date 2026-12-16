# PR56: 共有 `match` における読み取り専用 `Copy` ペイロードのインプレース参照化（`TypedMatchArm::views` 一般化）

| 項目 | 内容 |
| --- | --- |
| ID | PR56 |
| 分類 | 実行速度（汎用コンパイラ最適化 / Wave 4 子チケット） |
| 優先度 | P0（`regex/tsuzuri_fp` の全マッチで発生するヒープ確保＋コピーを根絶し、共用体＋配列を使うすべての関数型プログラムに効く） |
| 規模 | M |
| 依存 | [PW03](_completed/PW03-wave3-conditional-measures-after-remeasurement.md), [PM07](_completed/PM07-copy-elision.md), [A17](../_features/_completed/A17-last-use-move.md), ([PR55](PR55-generic-pipeline-callback-specialization-and-uncurried-apply.md)) |
| 後続 | [PW04](PW04-wave4-idiomatic-functional-performance-parity.md) |
| 関連 | [PM06](_completed/PM06-allocation-elimination.md), [PR25](_completed/PR25-immutable-array-and-frozen-ref-invariant-loads.md), [PR57](PR57-large-owned-value-internal-abi-and-sret-reuse.md) |
| 親 | [PW04](PW04-wave4-idiomatic-functional-performance-parity.md) |
| 状態 | done |
| 起票 | 2026-12-16（`benchmarks/algorithm/regex` `tsuzuri_fp` の `-O3` IR・ARM64 逆アセンブリ分析に基づく起票。HEAD `8bd761ec`） |
| 承認 | 不要（不変 `Copy` 値に対する読み取り専用束縛の値コピーを省略するだけで、観測できる意味・所有権・借用規則・トラップ・ABI は一切変わらない。判断を D1〜D4 に記録する） |
| 改善する劣位 | `match scrutinee with \| Case payload -> ...`（共有参照経由または非消費の `match`）において、`src/check.rs:3818-3822` の `TypedMatchArm::views` が `!binding.ty.is_copy(types)` を条件にしているため、`[T]`・`string`・`utf8string` やそれらをフィールドに含む `Copy` レコード（例: `TeddyTable` の 4 配列、`FixedInner` の `lit`、プリフィルタの `lits`）を束縛すると、arm 内で読み取りしかしないのに毎回ヒープ確保＋ディープコピー＋解放を発行する。`regex/tsuzuri_fp` では `find_at` / `captures_at` 1 呼び出しごと（2,151 / 2,616 回）に `@tz.alloc`＋`memcpy`＋`@tz_small_free` が走り、`prefilter` 1.71×・`captures` 3.99× 劣化の一因になっている。 |
| 手本にする既存実装 | `src/llvm_control.rs:1688-1715`（非 `Copy` 束縛に対する `arm.views(binding, &types)` のインプレースポインタ束縛）、`src/copies.rs`（コピーコスト・ヒープ所有型判定）、`src/llvm_facts.rs`（読み取り専用パラメータ判定） |
| 主な影響ファイル | `src/check.rs`, `src/llvm_control.rs`, `src/copies.rs`, `src/ownership.rs`, `tests/pattern_matching.rs`, `tests/copy_cost.rs`, `tests/copy_inventory.rs`, `tests/ownership.rs`, `docs/architecture/04-ownership-and-lowering.md` |
| 計測対象 | `benchmarks/algorithm/run.mjs`（`regex` `prefilter`/`dfa`/`captures` の `tsuzuri_fp` 実行時間・RSS・`@tz.alloc` 箇所数・バイナリサイズ、`deflate`/`dijkstra` の `@tz.alloc` 箇所数） |

## 実装者向け早見

- `src/llvm_control.rs:1688-1715` には既に「パターン束縛を scrutinee 内のペイロードスロットへのポインタとして束縛し、コピーを避ける」実装（`arm.views(binding, &types)`）がある。
- しかし `src/check.rs:3818-3822` の `TypedMatchArm::views` が `!binding.ty.is_copy(types)` で弾いているため、Tsuzuri 独自の「ヒープ実体を持つ `Copy` 値（`[T]`・`string`・`utf8string`・それらを含むレコードやタプル）」がすべてビュー化の対象外になり、単なる参照（`lits.length` や `lits[i]` や `ref lits` 渡し）でも毎 arm 突入時に `emit_copy`（`@tz.alloc`＋`@llvm.memcpy`＋出口で `@tz_small_free`）が発生している。
- 解決は「arm 本体とガード内で、その束縛が読み取り専用（`ref` 渡し・フィールド読み・添字読み・`.length` 等のみ、所有値としてエスケープ・移動・再代入されない）かつ scrutinee が arm 実行中に生存・不変である」なら、**`Copy` かつヒープコピー（または大サイズコピー）を伴う型にも `views` を許可する**こと。
- **最初に読む**: `src/check.rs:3805-3845`、 `src/llvm_control.rs:1665-1760`、 `src/copies.rs`。

## 目的

共用体やネストしたタプル／レコードに対する `match` において、読み取り専用で使われる `Copy` ペイロード束縛（配列 `[T]`・文字列・それらを含むレコード等）の不要なディープコピーとヒープ確保を言語全体で自動除去する。関数型コードが `match ref x with | Case data -> ...` と自然に書いただけで、命令型のインプレース参照と同等のゼロ確保コードを生成できるようにする。

## 着手条件と停止条件

### 着手条件

- `PW03` が `done` であること（充足済み）。
- `regex/tsuzuri_fp` の `find_at` / `captures_at` IR における `@tz.alloc`・`@tz_small_free` 箇所数（ベースライン：モジュール全体 476 箇所）が記録されていること。

### 停止条件

- **S1**: scrutinee が一時値（rvalue）またはミュータブルローカルで、arm 本体内で scrutinee 自体が再代入／破棄されるケースに対して、生存性・不変性の証明が不十分でダングリング参照（UAF）リスクが残る場合（必ず不変・生存証明できるケースに限定し、証明できないケースは安全側コピーへフォールバックする）。
- **S2**: `regex/tsuzuri_fp` の `Prefilter`（`FixedInner` / `Teddy` / `MultiLit`）の `match` で `lits` / `TeddyTable` の `@tz.alloc` コピーが消えない場合。

## 現状と計測

ベースライン（HEAD `8bd761ec`・Apple M1 Max・`-O3` IR および逆アセンブリ）：

- `regex/tsuzuri_fp` の `find_at` / `captures_at`（`Prefilter` の `match`）：
  - `Prefilter.Teddy table`・`Prefilter.Fixed inner`・`Prefilter.Multi lits` を共有参照経由で `match` した際、`table`（`[ubyte]` × 4 を含む `Copy` レコード）や `lits`（`[[ubyte]]`）が arm 突入時に毎回ディープコピーされ、arm 出口で `@tz_small_free` される。
  - `regex` `prefilter` 0.625 ms vs 命令型 0.366 ms（1.71×）、`captures` 2.060 ms vs 0.516 ms（3.99×）。
  - `find_at` のコードサイズ 16.7 KB vs 命令型 2.7 KB、スタックフレーム `0x1700`（5,888 B）vs `0xd0`（208 B）の一因にもなっている（コピー＋ドロップ分岐コードの膨張）。

## 変えてはいけない意味

1. **エイリアシングとミュータビリティの健全性**: scrutinee が arm 本体（またはガード）の実行中に書き換えられたり破棄されたりする可能性がある場合は、絶対にインプレース参照化してはならない（値セマンティクス＝スナップショットの意味を保つ）。
2. **所有値としての使用**: 束縛変数が arm 内で関数に `own` で渡される・戻り値として返される・クロージャに値捕捉される・配列／レコードリテラルに格納される場合、ビュー化でダングリング参照や所有権違反を起こさないこと（その使用点のみオンデマンドコピーするか、束縛自体をビュー対象外にする）。
3. **小スカラー `Copy` 値のレジスタ保持**: `i64`・`f64`・`bool` 等の軽量レジスタサイズ値（`!ty.needs_drop()` かつ小サイズ）は SSA 値として直接ロードした方が速いため、不要なポインタ間接化をして劣化させない。
4. **トラップ・評価順序・ドロップ順序**: パターン検査順序、ガード評価、arm 出口のドロップ順序を一切変えない。

## 仕様

1. **ビュー化対象の拡張（`needs_copy_elision_view`）**:
   - `TypedMatchArm::views`（または LLVM 下降側の専用判定 `should_view_binding`）を拡張し、以下すべてを満たす束縛をインプレース参照（`view`）として扱う（D1）：
     1. 型が「ヒープ所有フィールドを含む `Copy` 型（`ty.needs_drop()` が真の `Copy` 型：`[T]`, `string`, `utf8string`, それらを含むレコード／タプル／共用体）」または「大サイズ非ドロップ `Copy` 型（例: `size > 32 B`）」。小スカラー型は従来どおり即値ロードする（D2）。
     2. scrutinee が arm（およびガード）の完了まで不変かつ生存していることが保証されていること：
        - 共有参照 `ref T` 経由の `match`（`match ref x` / 引数 `ref T` への `match` / `frozen` ローカル）、または
        - 不変ローカル束縛（`let x = ...`）で scrutinee が arm 中に消費されないこと、または
        - 一時値であっても arm 完了後までドロップされない scrutinee スロットに置かれ、arm 内で変更されないこと。
     3. 束縛変数が arm ガードおよび本体内で、**読み取り専用コンテキスト**（`ref` 引数への受け渡し・フィールド読み・配列添字読み・`.length`・等値／順序比較・別の読み取り専用 `match` の scrutinee 等）でのみ使用されること。
     4. `binding.hides_narrowed()` が偽であること（既存不変条件の維持）。
2. **部分的使用点コピー（オプション・Phase 2）**:
   - arm 内の大部分の分岐が読み取り専用で、稀な 1 分岐だけが所有値として返す場合（例: コールド経路で `return payload`）、束縛自体は `view` のままにし、所有値が必要な使用点でのみ `emit_copy` を発行する（D3）。ただし Phase 1 で全読み取り専用束縛を対象として十分な効果が出れば、Phase 2 はシンプルさを優先して条件付きとする。
3. **`if let`・ネストパターンへの波及**:
   - `if let` やネストした共用体／タプル／レコードパターン（例: `| Case (A { xs, ys }, n) -> ...`）は同じ `TypedMatchArm` 下降を通るため、自動的に恩恵を受ける。

## 設計

### Phase 1: 読み取り専用 `Copy` 束縛解析と `llvm_control.rs` ビュー下降の一般化

- `src/check.rs`（または `src/llvm_control.rs` の前処理ヘルパ）に、arm ガード＋本体内の `binding` 使用箇所を走査する `binding_is_read_only_in_arm(arm, binding_id)` を追加する。
  - 読み取り専用と認める使用：
    - 共有借用 `Expr::Borrow { mutable: false, .. }`
    - 関数呼び出しの `ref` パラメータ位置（`own` は不可）
    - フィールド射影 `field_access`（その結果も再帰的に読み取り専用であること）
    - 添字アクセス `index`（コンテナ側。結果が非ドロップ小値ならそのまま OK、ヒープ `Copy` なら再帰的に読み取り専用）
    - `.length` / 組み込み比較・ハッシュ等の読み取り専用操作
    - ネストした `match` の scrutinee（その内側 arm も読み取り専用）
  - 1 箇所でも `own` 引数・戻り値・クロージャ捕捉・ミュータブル借用・未知の構文に現れたら即 `false`（安全側フォールバック）。
- scrutinee の不変・生存性チェック `scrutinee_is_stable_for_arm(scrutinee, arm)` を追加する。
  - `ref` 型の scrutinee、不変ローカル束縛（`!is_mut`）、または arm 終了までドロップが遅延されるローカル一時スロットであれば `true`。
  - `let mut` ローカルに対する `match` で arm 内にそのローカルへの代入または `ref mut` 借用がありうる場合は `false`（安全側コピー）。
- `src/llvm_control.rs:1688-1715` で `view` 束縛を張る際、既存の非 `Copy` パスと同一のポインタ束縛（ドロップ登録なし）を使い、読み取り箇所が既存の `view` 参照解決（`load` / `GEP` / `ref` 透過）で正しく処理されることを確認する。
- `src/copies.rs` のコピーコスト診断（`W1012` 等の暗黙コピー警告・インベントリ）と整合させ、ビュー化された束縛が偽陽性コピーとして数えられないようにする（D4）。

## 実装手順

1. `src/llvm_control.rs` と `src/check.rs` の現行 `arm.views` の全呼び出し箇所と不変条件（ポインタ型 vs 値型、ドロップリスト、デバッグ情報）を棚卸しする。
2. `binding_is_read_only_in_arm` と `scrutinee_is_stable_for_arm` を実装し、ヒープ所有 `Copy` 型および大サイズ `Copy` 型の読み取り専用束縛を `view` 対象へ追加する。
3. フィールド射影・添字・`ref` 渡し・`match` 入れ子で `view` 束縛の型／ポインタ整合性を確認し、必要な箇所の `llvm_control.rs` / `emitter_expr.rs` を整える。
4. `src/copies.rs` のインベントリ／警告との整合を取る。
5. `tests/pattern_matching.rs`・`tests/copy_cost.rs`・`tests/copy_inventory.rs`・`tests/ownership.rs` に回帰テスト・安全性テスト・IR テストを追加する。
6. Native `-O0`/`-O3`・WASM `-O0`/`-O3` と `benchmarks/algorithm/run.mjs`（特に `regex`）で検証する。

## テスト計画

- **ゼロコピー IR 検証**（`tests/copy_cost.rs`・`tests/pattern_matching.rs`）:
  - `union U = | A of [i64] | B of { a: [ubyte], b: [ubyte] }` に対する共有 `match` で、`a.length`・`a[i]`・`ref a` 渡しのみ行う arm に `@tz.alloc` と `@tz_small_free` が一切出ないことを IR 検証。
  - 入れ子パターン `| Outer (Inner xs) -> xs[0]` でもゼロ確保であることを検証。
- **安全性・値セマンティクス境界テスト**（`tests/ownership.rs`・`tests/pattern_matching.rs`）:
  - `let mut u = U.A [1, 2, 3]; match u with | U.A xs -> u = U.A [9]; xs[0]` で `xs[0]` が `1` のまま保たれること（`mut` scrutinee が arm 内で書き換えられるケースで安全にコピーへフォールバックすること）。
  - arm 内で束縛を戻り値や `own` 引数へ渡すケースで所有権・ドロップ・値独立性が壊れないこと。
  - 一時式 `match make_union () with | U.A xs -> xs[0]` で一時 scrutinee が arm 終了まで生存し、UAF やリークが起きないこと。
- **実アプリ検証**: `tests/benchmark_algorithm.mjs`（`regex` 全 28 境界ケース＋1 MiB コーパス一致）。

## ドキュメント

- [docs/architecture/04-ownership-and-lowering.md](../docs/architecture/04-ownership-and-lowering.md) の `match` ビュー束縛とコピー除去の節を更新する。
- ユーザー可視の言語仕様変更はないため `docs/language.md`・`Tsuzuri-Reference` の更新は不要。

## 受け入れ条件

- [x] 読み取り専用の `Copy` ペイロード（`[T]`・`string`・`utf8string`・それらを含むレコード／タプル／共用体）に対する `match` が、インプレース参照化され `@tz.alloc`／`@llvm.memcpy` を発行しない。
- [x] `mut` scrutinee 書き換え・所有値流出・一時値寿命などの全安全性境界テストが Native `-O0`/`-O3`・WASM `-O0`/`-O3` で通過する。
- [x] `regex/tsuzuri_fp` の `find_at` / `captures_at` の `Prefilter` 照合で `lits` / `TeddyTable` / `FixedInner` の毎マッチ確保・解放が 0 回になり、`prefilter`・`captures` 速度とバイナリサイズが改善する。
- [x] `tests/copy_cost.rs`・`tests/copy_inventory.rs` を含む T2 検証がすべて通過する。

## 落とし穴

- **ミュータブル scrutinee のエイリアシング**: `let mut s = ...; match s with | Case xs -> mutate (ref mut s); use xs` のように、関数呼び出し経由で `s` が書き換えられるケースを見逃すと、言語の値コピー意味論が壊れる。`let mut` ローカルを scrutinee にした `match` は、arm 内でそのローカルへの書き込み・`ref mut` 借用が一切ないことを証明できる場合のみ許可し、それ以外は保守的にコピーする。
- **小スカラー型の過度なビュー化**: `i32`/`i64`/`bool` 等の単純な値までポインタ束縛にすると GEP＋ロードが増えてかえって `-O0` やレジスタ割当が悪化する。必ず「`ty.needs_drop()` または `size > 32 B`」に限定する。
- **or パターン（`| A x | B x -> ...`）**: 異なるケース間でペイロードオフセットが違うため、既存の `views` と同じく or パターンのポインタマージ（`phi ptr`）または対象外判定を正確に揃えること。

## 対象外

- 明示的な `ref` パターン構文の追加（ユーザーに構文を書かせず、既存の自然な `match` のまま最適化する）。
- `Copy` 値以外の所有値ムーブの設計変更（既存の `A17` と非 `Copy` `views` を維持する）。

## 決定事項

- **D1**: `Copy` ペイロードの `views` 化は型検査のエラー／借用規則を一切変えず、読み取り専用かつ scrutinee 安定性が証明できる束縛のコード生成最適化として実装する。
- **D2**: 対象は `ty.needs_drop()` を持つ `Copy` 型または `size > 32 B` の大サイズ `Copy` 型に限定し、小スカラー値は従来どおり値ロードを維持する。
- **D3**: Phase 1 は「arm 全体で読み取り専用の束縛」のみを対象とし、オンデマンド使用点コピーは Phase 1 後に明確な残課題が計測された場合のみ検討する。
- **D4**: `src/copies.rs` のコピー報告がビュー化により省略されたコピーを過剰報告しないよう整合させる。

## 完了の記録（2026-12-16）

- `src/last_use.rs` に `collect_readonly_copy_views`（`scrutinee_is_stable_for_arm`・`binding_is_read_only_in_arm`）を追加し、ヒープ所有フィールドを持つ `Copy` 型（`needs_drop`）または 32 B 超の非ドロップ `Copy` 型のパターン束縛について、アームのガードと本体で読み取り専用かつ scrutinee が安定である束縛を `LastUses::views_readonly_copy` に記録した。
- `src/llvm_control.rs` の `match_expression` が `views_readonly_copy` を既存のインプレース `views` 経路へ統合し（`-g` 時は `DW_OP_deref` でデバッグ変数宣言を維持）、`src/llvm_recursive.rs` の FBIP ノード再利用判定でビュー束縛を含むアームを除外、`src/copies.rs`（`CopyRead::binding`）でビュー化済み束縛をコピー警告・インベントリから除外した。
- `regex/tsuzuri_fp` の `find_at` / `captures_at` で `Prefilter` 照合の `@tz.alloc`・`@tz_small_free`・`clone` が 0 箇所になり、`tests/pattern_matching.rs`・`tests/copy_cost.rs`・`tests/last_use.rs`・`tests/ownership.rs`・`tests/benchmark_algorithm.mjs` が Native/WASM `-O0`/`-O3` で通過した。

