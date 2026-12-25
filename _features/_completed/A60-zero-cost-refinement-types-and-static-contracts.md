# A60: ゼロコスト・リファインメント型（篩型 `{ v: T | P }`・`@newtype`）と静的篩契約（`@refines`／`@returns`）

| 項目 | 内容 |
| --- | --- |
| ID | A60 |
| 分類 | 機能（型システム・ゼロコスト抽象・静的検証・境界検査および除算トラップ除去） |
| 優先度 | P1（配列インデックスの関数間境界安全性、タグ 0 byte のドメイン型スマートコンストラクタ代替、および数値計算のゼロ除算・`NaN`・オーバーフロー証明を、素のプリミティブ型と同一またはそれ以上の機械語性能で実現する） |
| 規模 | XL（全体）。Phase 1: M ／ Phase 2: L ／ Phase 3: L ／ Phase 4: M |
| 依存 | [A20](A20-effect-summary-and-checked-attributes.md), [A21](A21-contracts-requires-ensures.md), [A45](A45-fixed-array-const-expr-length-and-byte-limit.md), [A49](A49-const-generic-function-specialization.md) |
| 後続 | – |
| 関連 | [A50](A50-bit-packed-integer-records.md)・[D11](D11-const-evaluation.md)・[D15](D15-fixed-point-decimal-primitives.md)・[F12](F12-bounds-check-elimination.md)・[PM01](../../_perfs/_completed/PM01-value-layout.md)・[PM28](../../_perfs/_completed/PM28-recursive-union-niche-and-padding-tag-packing.md)・[PR02](../../_perfs/_completed/PR02-integer-ranges.md)・[PR72](../../_perfs/_completed/PR72-facts-across-lambda-and-internal-function-boundaries.md)・[PR98](../../_perfs/PR98-range-proof-length-aliases-heap-sift-and-32bit-div-parse.md) |
| 状態 | done（2026-12-26、Phase 1〜4 完了） |
| 起票 | 2026-12-26（HEAD `ae80bbbe` / `2026.12.22+stable.1` で確認） |
| 承認 | 承認済み（2026-12-26、[GUIDE D-79](../GUIDE.md#d-79-ゼロコスト篩型と静的篩契約の導入a60)）: D1〜D6（透過篩型 `{ v: T | P }`、名目的篩型 `@newtype`、自動導出関数 `make`／`try_make`／`get`／`get_ref`、静的篩契約 `@refines`／`@returns` と既存 `@requires`／`@ensures` の非破壊共存、単相化前述語消去と外部 SMT 非依存の内蔵決定手続き） |
| 主な影響ファイル | `src/syntax.rs`, `src/parser.rs`, `src/syntax_codec.rs`, `src/frontend_cache.rs`, `src/formatter.rs`, `src/check.rs`, `src/check/checker_expr.rs`, `src/contracts.rs`, `src/effects.rs`, `src/derive.rs`, `src/polymorph.rs`, `src/interval.rs`, `src/ranges.rs`, `src/const_machine.rs`, `src/abi.rs`, `src/package_summary.rs`, `src/api_diff.rs`, `src/docgen.rs`, `src/semantic.rs`, `src/llvm.rs`, `src/llvm_ranges.rs`, `src/llvm_layout.rs`, `crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs`, `crates/tsuzuri-fast-backend/src/lib.rs`, `docs/language/01-overview-and-declarations.md`, `docs/language/03-types-and-memory.md`, `docs/language/05-control-and-expressions.md`, `docs/language/07-diagnostics.md`, `docs/architecture/03-frontend-and-types.md` |

## 実装者向け早見

- **範囲**:
  1. **名目的篩型 `@newtype`**（Phase 1）: `@newtype [private] type Name<...> = { v: T | P }`（篩なし `= T` も可）。物理表現は基底型 `T` と 1 bit 単位で同一（タグ 0 byte）。随伴関数 `Name.make`・`Name.try_make`・`Name.get`・`Name.get_ref` を自動導出する。
  2. **透過篩型 `{ v: T | P }`**（Phase 2）: あらゆる型位置に記述でき、`{ v: T | P } <: T` の暗黙忘却と、内蔵決定手続きで `P => Q` が証明できるときの `{ v: T | P } <: { v: T | Q }` を持つ。トップレベル型別名 `type Alias = { v: T | P }` には `Alias.try_make` を自動導出する。
  3. **関数の静的篩契約 `@refines`／`@returns`**（Phase 3）: 関数本体の先頭行で複数引数・配列長・戻り値の関係（`@refines i >= 0 && i < xs.length`、`@returns \r -> r >= 0 && r < xs.length`）を宣言し、コンパイル時に証明する。既存の動的契約 `@requires`／`@ensures` とは非破壊で共存し、実行時チェック命令を一切生成せず `@no_trap` 免除および `ranges.rs` の根拠になる。
  4. **バックエンド最適化連携**（Phase 4）: 非ゼロ篩による整数・`fixW<S>`・`rW` の除算トラップ分岐除去（ループ SIMD 化解禁）、有界算術の `@checked` 分岐除去、および整数区間 Niche による `Maybe<@newtype>` タグ省略。
- **最初に読む**: `src/contracts.rs`（A21 の契約織り込みと `strip`）、`src/effects.rs`（A20 の `@no_trap` 免除判定）、`src/ranges.rs`・`src/interval.rs`（F12・PR02 の範囲証明）、`src/llvm_layout.rs`（PM01・PM28 の `UnionLayout` と `NicheKind`）、`src/derive.rs`（A50 `@packed`・`@soa` の自動導出）。
- **絶対条件**: 単相化（`polymorph::specialize`）の直前にすべての篩述語と `@newtype` ラッパーを基底物理型 `T` へ消去し、`[PosI32]`・`[Port]`・`[i32]` が同一の単相化コードとメモリレイアウトを共有すること。型検査時に外部プロセス（`z3`／`cvc5`）を一切起動しないこと。

## 目的

「配列インデックスの安全性」「ドメインモデルのスマートコンストラクタ代替」「数値計算の安全性と高速化」の 3 領域において、論理条件を型と関数署名で静的に保証しながら、**素の `i32` や `f64` を使う場合と実行時パフォーマンスの差を完全にゼロ（検査除去が効く箇所では素の型以上に高速）** にする。

## 着手条件と停止条件

### 着手条件

- A20・A21・A45・A49 が `main` にマージ済みであること（済み）。
- 着手する Phase が指示されていること（指示がなければ Phase 1 のみ実装する）。

### 停止条件

- 篩型・`@newtype`・`@refines`／`@returns` を 1 つも使わない既存プログラムの生成 LLVM IR または診断が 1 byte でも変わった場合。
- 単相化後に同じ基底型に対する重複特殊化（例: `Array.map` が `i32` と `{ v: i32 | v > 0 }` で二重生成される）が発生した場合。
- `tsuzuri check`／`build` が外部 SMT ソルバー（`z3` 等）の有無やタイムアウトに依存するようになった場合。
- `TSUZURI_RANGE_FLAGS=audit` で、内蔵篩ソルバーが下ろした最適化事実の監査トラップが 1 件でも発火した場合。

## 現状（HEAD `ae80bbbe` で確認）

1. **単一 case `union` のタグコスト**: `docs/language/01-overview-and-declarations.md`（1818 行）は newtype 用途に単一 case `union` を案内しているが、`src/llvm_layout.rs`（440〜448 行・541〜543 行）では単一 case でも `UnionLayout::Common` となり 1 バイトのタグが付く（例: `i32` ペイロードが `{ i8, i32 }` = 8 B に倍増し、`[Port]` が連続 `i32` 配列にならず SIMD ベクトル化も阻害される）。また `union Port = Port of i32` は型名と case 名の衝突で `E1001` になり、検証関数の手書きボイラープレートも毎回発生する。
2. **動的契約 `@requires`／`@ensures` の構造的制約**: A21 の契約は実行時検査を目的とするため、(a) 呼び出し側での静的証明を強制しない、(b) `@no_trap` 関数に書くと契約自身が `trap` 源となり `E1031` で拒否される、(c) `@ensures` を持つ関数は自己末尾呼び出しが解除される、(d) `@ensures` が配列引数を読むと `--contracts check` で本体の最終使用が暗黙コピー（`W1006`）になる。
3. **関数間の範囲事実と D-59 引数順**: PR72（`src/ranges_entry.rs`）は閉じた内部呼び出しの実引数交差だけを LLVM 出力に使い、公開関数境界や `@no_trap` 免除には使えない。一方 D-59 規約は `index` を先・配列 `xs` を最後の引数に置くため、左から右への望遠鏡型依存引数では `xs.length` を前の引数の型に書けない。
4. **ループ内除算のベクトル化阻害**: 整数・`fixW<S>`・`rW` の除算はゼロ除算および `MIN / -1` のトラップ分岐を生成するため、分母が正のループ不変値であってもトラップ分岐が残り自動ベクトル化を妨げる場合がある。

## 変えてはいけない意味

- 既存の `@requires`／`@ensures` および `--contracts off|check|test|prove`・`tsuzuri prove` の構文・意味・診断コード（`E1033`・`E1034`・`E2005`）。
- 素の整数の折り返し（wrapping）意味論、IEEE 754 浮動小数点の `NaN`・符号付きゼロ `-0.0`・丸め規則（暗黙の fast-math 禁止）、および左から右への評価順序。
- `let mut x = 0` のような無注釈束縛の型推論（従来どおり基底型 `i64` と推論し、再代入を妨げない）。

## Phase 分割

- **Phase 1（規模 M）**: `@newtype` 宣言、透過物理レイアウト（タグ 0 byte）、自動導出関数 `make`／`try_make`／`get`／`get_ref`、不変条件の境界保護（`E1008` FFI 保護・`Default` 検査）、基本区間述語の検査と単相化前消去。
- **Phase 2（規模 L）**: 一般の型位置における透過篩型 `{ v: T | P }`、双方向型検査、`if`／`match`（`when`）／`assert` のフロー精密化（Occurrence Typing）、透過篩型別名の `Alias.try_make` 導出、内蔵ソルバーの非ゼロ・剰余・IEEE 754 `NaN`／有限判定への拡張。
- **Phase 3（規模 L）**: 関数の静的篩契約 `@refines`／`@returns`、差束縛（Zone）ソルバーによる動的配列と添字の関数間証明、カリー化部分適用の健全性検査、`@no_trap` 免除と `ranges.rs` への署名事実注入、パッケージ要約・`api-diff`・`docgen`・LSP 対応。
- **Phase 4（規模 M）**: バックエンド最適化連携（非ゼロ篩による除算トラップ分岐除去、有界算術の `@checked` オーバーフロー検査除去、整数範囲 Niche による `Maybe<@newtype>` タグ省略、`TSUZURI_RANGE_FLAGS=audit` 監査拡張）。

## 仕様

### 1. 透過篩型 `{ v: T | P }`

- **構文**: 型式の primary 位置に `{ ident : Type | Expr }` を追加する。関数型先頭の Region リスト `{r s} A -> B` とは `:` の有無（2 トークン先読み）で区別する。予約語は追加しない。
- **基底型 `T`**: 整数（`i8`..`i128`, `ubyte`..`i128u`）、浮動小数点（`f16`..`f128`, `d32`..`d128`）、`fix64<S>`／`fix128<S>`、`r64`／`r128`、`bool`、`char`／`utf8char`、配列 `[E]`／固定長配列 `[E; N]`、`string`／`utf8string`、および篩なしスカラー基底型。入れ子の `{ w: { v: T | P } | Q }` は `{ w: T | P[v := w] && Q }` に正規化する。
- **サブタイピングと推論**:
  - 忘却 `{ v: T | P } <: T` は常に暗黙かつ 0 命令で成立する。
  - 精密化 `T_src <: { v: T | Q }` は、現在のフロー事実と `T_src` の述語から内蔵ソルバーが `Q` を証明できるときのみ成立し、証明不能な場合は `E1003`（kind `refinement_unproven`）とする。
  - 無注釈の `let mut x = e` およびジェネリック型変数 `'a` の単一化では篩述語を基底型 `T` へ落として推論する。`let mut x: { v: T | P } = e` のように明示注釈された可変変数では、初期化とすべての再代入 `x = e2` で `P` の証明を要求する。
- **型別名の動的変換導出**: トップレベルの `[private] type Alias<...> = { v: T | P }` に対し、同一モジュール内に同名のモジュールや型が衝突しない限り `Alias.try_make :: own T -> Maybe<Alias>` を自動導出する。

### 2. 名目的篩型 `@newtype` と自動導出 API

- **構文**:
  ```tsuzuri
  @newtype
  [private] type Name<'a, const N: i64, ...> = { v: T | P }
      [deriving (Eq, Ord, Hash, Display, Default, Arbitrary, Json, ...)]
  ```
  右辺は篩なしの基底型 `T`（`P = true` と同義）も許容する。Region パラメータ `{r}` や借用参照を含む型への `@newtype`、および利用者定義 `Drop` の直接実装は拒否する（`@packed`・`@soa` と同じ `E0002`／`E1016`）。
- **物理レイアウトと型区別**: 実行時表現・サイズ・アライメント・ABI・`Copy`／`Send`・要素配列 `[Name]` のメモリ配置は基底型 `T` と完全同一とする。型検査上は `T` および他の `@newtype` と区別される不透明型とする。
- **自動導出される随伴関数（D-59・D-70 準拠）**:
  1. `Name.make :: own { v: T | P } -> Name`（`@no_alloc @no_copy @no_trap @terminates`、`pure`、`const def` 可、0 命令）
  2. `Name.try_make :: own T -> Maybe<Name>`（`P` が標準純粋断片なら `@no_alloc @no_copy @no_trap @terminates`、`pure`、`const def` 可。真なら無複製 move で `Some`、偽なら解放して `None`）
  3. `Name.get :: own Name -> { v: T | P }`（`@no_alloc @no_copy @no_trap @terminates`、`pure`、`const def` 可、0 命令。篩証明を保持して返す）
  4. `Name.get_ref { r } :: ref { r } Name -> ref { r } { v: T | P }`（`@no_alloc @no_copy @no_trap @terminates`、`pure`、0 命令）
- **境界保護**:
  - `ref mut Name` から `ref mut T` への射影は導出しない。
  - `deriving (Default)` は `T` の既定値に対して `P` がコンパイル時に真と評価できる場合のみ受理し、偽または未決定なら `E1025`（kind `newtype_default_violates_refinement`）で拒否する。
  - `deriving (Json)` の `Decode` は `Name.try_make` を通して範囲外入力をデコードエラーにし、`deriving (Arbitrary)` は区間制約がある場合に有効区間から生成する。
  - 公開 C／WASM ABI（`export def` の入力引数および `extern def` の戻り値）における篩型および篩付き `@newtype` の直接使用は `E1008`（kind `refined_type_in_ffi`）で拒否する。

### 3. 静的篩契約 `@refines`／`@returns`

- **構文**: トップレベル `def`／`fn` の本体の先頭行に `@refines <bool式>` および `@returns \<結果名> -> <bool式>` を記述できる（既存の `@requires`／`@ensures` と並記可能）。`const def` にも記述でき、コンパイル時呼び出しと実行時呼び出しの双方で同じ静的証明義務を持つ。
- **意味とゼロコスト性**:
  - `@refines` は呼び出し側で静的に証明されなければ `E1003`（kind `refinement_precondition_unproven`）とする。本体内では入口事実として利用でき、どの `--contracts` モードでも実行時検査命令を生成しない。
  - `@returns` は本体の全終了経路（末尾結果および早期 `return`）で静的に証明されなければ `E1003`（kind `refinement_postcondition_unproven`）とする。呼び出し側では呼び出し式の結果に対する事後事実となり、実行時検査を生成しないため自己末尾呼び出しと `own` 配列引数の無複製移動を妨げない。
  - `@no_trap` 関数に `@refines`／`@returns` を付与することを許可し、`@refines` で証明される添字範囲・非ゼロ除数・非負容量等を `@no_trap` の論理トラップ免除対象に含める。
- **カリー化・部分適用の健全性規則**:
  - 1 つの仮引数のみを参照する `@refines` は、その引数が渡された適用段で即座に検査し、残りの部分適用と関数値化を許可する。
  - 2 つ以上の仮引数を参照する `@refines`、または引数と戻り値を同時に参照する `@returns` を持つ関数は、関係する全引数が揃う直接飽和呼び出し（`f a b` およびパイプライン `b |> f a`）でのみ受理し、引数を分断する部分適用や関数値としての参照は `E1005`（kind `dependent_refinement_partial_application`）で拒否する。

### 4. 内蔵篩ソルバーの決定可能純粋断片

述語 `P` および `@refines`／`@returns` に記述できる式は、書き込み・確保・トラップ・非停止を含まない以下の決定可能純粋断片に限定する（範囲外の式は `E1033` kind `refinement_predicate_unsupported` で拒否し、高階条件には `@requires`／`@ensures` の使用を案内する）。

- リテラル、`const` 定数、`const` 型パラメータ、スコープ内の不変束縛および対象引数
- 比較演算（`==`, `!=`, `<`, `<=`, `>`, `>=`）、論理演算（`&&`, `||`, `!`）
- 整数・`fixW<S>` の加減算（`+`, `-`, 単項 `-`）、定数乗除算・定数剰余（`c * x`, `x / c`, `x % c`、`c != 0`）、定数ビット論理積・シフト（`x &&& mask`, `x >>> k`）、`Int.min`・`Int.max`・`Int.abs`
- 浮動小数点の定数比較、`Math.is_finite`・`Math.is_nan`（IEEE 754 規則に忠実に評価: 有限定数 `lo`, `hi` に対する `x >= lo && x <= hi` は `!Math.is_nan x && Math.is_finite x` を含意し、`-0.0` は `0.0` と等値比較される）
- 配列・スライス・固定長配列・文字列・`Vec` の `.length`（可変 `Vec` は `ref mut` 借用または再代入が起きた時点で長さに依存するフロー事実を無効化する）

### 5. 診断（新しいコード番号なし、既存コードに `DiagnosticKind` を追加）

| コード | 新しい `DiagnosticKind` | 発生条件 |
| --- | --- | --- |
| `E0002` | `invalid_newtype_declaration` | `@newtype` を `type` 以外に付与、Region／借用を含む型への付与、重複属性 |
| `E1003` | `refinement_unproven` | 篩型 `{ v: T | P }` への束縛・引数渡し・再代入で `P` が証明できない |
| `E1003` | `refinement_precondition_unproven` | 呼び出し地点で呼び出し先の `@refines` が証明できない |
| `E1003` | `refinement_postcondition_unproven` | 関数本体の終了経路で `@returns` が証明できない |
| `E1005` | `dependent_refinement_partial_application` | 複数引数にまたがる `@refines`／`@returns` を持つ関数の分断部分適用・関数値化 |
| `E1008` | `refined_type_in_ffi` | `export def` 引数または `extern def` 戻り値での篩型・篩付き `@newtype` の直接使用 |
| `E1017` | `refinement_solver_limit` | 1 関数の篩述語ノード数または差束縛グラフの変数数が上限を超過 |
| `E1025` | `newtype_default_violates_refinement` | `@newtype` の `deriving (Default)` で基底既定値が篩条件を満たさない |
| `E1033` | `refinement_predicate_unsupported` | 篩述語または `@refines`／`@returns` に決定可能純粋断片外の式を記述 |

### 6. 上限と決定性

- 1 つの篩述語・静的契約の式深さ上限は 64、1 関数あたりの差束縛ソルバー追跡変数上限は 256 とし、超過時は暗黙の読み飛ばしをせず `E1017`（`refinement_solver_limit`）とする。
- ソルバーの内部表現はすべて `BTreeMap`／`BTreeSet` と固定順序走査で構成し、生成 IR と診断順序を決定的に保つ。

## 設計

1. **構文とフロントエンド符号化**: `TypeExprKind::Refined { binder: Ident, base: Box<TypeExpr>, predicate: Box<Expr> }`、`TypeAliasDecl.newtype: Option<Span>`、および `ContractKind::Refines`・`ContractKind::Returns` を `src/syntax.rs` に追加し、`src/syntax_codec.rs` の `FRONTEND_FORMAT` を更新する。`src/formatter.rs` で `{ v: T | P }`・`@newtype`・`@refines`・`@returns` の整形べき等性を実装する。
2. **型表現と内蔵篩ソルバー**: `src/check.rs` に `Type::Refined`（および `@newtype` 用の `Type::Newtype(usize, Box<[Type]>)`）を設け、型検査中は区別して保持する。`src/interval.rs` と共通の区間演算＋軽量差束縛（Zone: `x - y <= c`）＋剰余／非ゼロ＋IEEE 754 分類フラグからなる決定手続きモジュール `src/refinement.rs` を新設し、型検査と `@no_trap`（`src/effects.rs`）の双方から呼び出す。
3. **単相化直前の完全消去**: `src/polymorph.rs` の `specialize` 入口直前に `erase_refinements` パスを置き、すべての `Type::Refined` と `Type::Newtype` を基底物理型 `T` へ置換すると同時に、証明済みの引数区間・配列長関係・除数非ゼロ事実を関数ごとの静的入口事実テーブルへ移す。これにより `closures.rs`・`ownership.rs`・`llvm.rs`・`tsuzuri-fast-backend` は既存の物理型 `T` の経路をそのまま通る。
4. **バックエンド最適化と監査**: `src/ranges.rs` が静的入口事実と局所篩束縛を読み込んで境界検査と `nsw`／`nuw`（`src/llvm_ranges.rs`）へ反映する。Phase 4 で `src/llvm.rs` の除算トラップ生成が非ゼロ（および `!= -1` または被除数 `!= MIN`）証明を参照して分岐を省略し、`src/llvm_layout.rs` の `NicheKind` に整数除外値ニッチを追加する。すべての省略箇所は `TSUZURI_RANGE_FLAGS=audit` 実行時に監査ガードを出力して検証する。

## 前提とする他チケットのインターフェース

- [A20](A20-effect-summary-and-checked-attributes.md): `src/effects.rs` の論理 `trap` 免除フック。
- [A21](A21-contracts-requires-ensures.md): `src/contracts.rs` の契約行パース位置（`contract_site`）と `FunctionDecl.contracts`。
- [A45](A45-fixed-array-const-expr-length-and-byte-limit.md)・[A49](A49-const-generic-function-specialization.md): `src/const_type_expr.rs` の `const` 型パラメータ評価環境。
- [PM01](../../_perfs/_completed/PM01-value-layout.md)・[PM28](../../_perfs/_completed/PM28-recursive-union-niche-and-padding-tag-packing.md): `src/llvm_layout.rs` の `NicheKind`／`NicheInfo`。

## 実装手順

### Phase 1: `@newtype` と自動導出 API・基本区間篩

1. **構文・codec・整形**: `@newtype type` と `{ v: T | P }` のパース、`FRONTEND_FORMAT` 更新、`tsuzuri fmt` 往復テストを追加する。
2. **`@newtype` 型検査と区間ソルバー**: `src/refinement.rs`（整数・`fixW<S>`・浮動小数点の定数区間と非ゼロ判定）を実装し、`Name.make`・`Name.try_make`・`Name.get`・`Name.get_ref` の合成、FFI `E1008` 拒否、`deriving (Eq, Ord, Hash, Display, Default, Arbitrary, Json)` 連携を実装する。
3. **単相化前消去とコード生成検証**: `erase_refinements` を配線し、native／wasm32（`-O0`・`-O3`）・`--backend fast`・`const def` で `Port` と素の `i32` の生成 IR（関数本体・配列 `[Port]` のレイアウト）が一致することをテストする。

### Phase 2: 一般位置の透過篩型 `{ v: T | P }` とフロー精密化

4. **双方向型検査とフロー事実**: 引数・戻り値・レコード欄・配列要素・局所注釈の `{ v: T | P }`、`if`／`match`／`assert` 分岐での精密化、可変束縛の再代入検査と `Vec` 変更時の長さ事実無効化、`Alias.try_make` 導出を実装する。
5. **ソルバー拡張**: 定数剰余 `x % K == R`、2 冪マスク、IEEE 754 `Math.is_finite`／`!Math.is_nan` 含意規則を追加し、境界値テストを整備する。

### Phase 3: `@refines`／`@returns` と関数間配列インデックス証明

6. **静的篩契約と差束縛ソルバー**: `@refines`／`@returns` の検査、差束縛グラフ（`x - y <= c`、`a * x + b <= xs.length`、`xs.length == ys.length`）、カリー化部分適用の `E1005` 検査を実装する。
7. **`@no_trap`・`ranges.rs`・ツール統合**: `@no_trap` 免除と `ranges.rs` への入口事実注入、`package_summary.rs`（`.tzlib` 越しの静的契約保持）、`api_diff.rs`、`docgen.rs`、LSP hover、`tsuzuri prove` 公理連携を実装する。

### Phase 4: バックエンド最適化連携（除算トラップ除去・Niche 圧縮）

8. **除算トラップ・`@checked` 分岐除去**: 非ゼロ篩による整数・`fixW<S>`・`rW` 除算のトラップ分岐省略と有界算術の `@checked` 省略を実装し、ループの自動ベクトル化と `TSUZURI_RANGE_FLAGS=audit` 整合を検証する。
9. **整数区間 Niche レイアウト**: `src/llvm_layout.rs` に除外整数値ニッチを追加し、`Maybe<Port>` が 4 B の `i32` になることを native／WASM の `-O0`・`-O3` で検証する。
10. **仕様書・リファレンス同期**: `docs/language/*.md`・`docs/architecture/*.md` を更新して `node scripts/gen-docs.mjs` を実行し、`tsuzuri-docs` を同期更新する。

## テスト計画

- **単体・診断テスト**（`tests/refinement_types.rs` 新設）: 透過篩型、`@newtype` の 4 導出関数、全 9 種の `DiagnosticKind`、カリー化部分適用拒否、可変変数再代入、`Vec` 変更による長さ事実失効、FFI `E1008`、パッケージ要約越しの `@refines`／`@returns`、`api-diff` の互換／非互換判定。
- **ゼロコスト IR 一致・境界検査テスト**: `Port.make 8080` が即値 `i32 8080` に落ちること、`[PosI32]` と `[Port]` と `[i32]` を渡したジェネリック関数が単一の単相化関数に統合されること、`@refines i >= 0 && i < xs.length` を持つ関数内の `xs[i]` から `BoundsCheck` トラップが消え `@no_trap` が通ること、`@returns` を持つ自己末尾再帰関数が `-O0` で 100 万段動作すること。
- **E2E・監査テスト**（`tests/features.mjs` の `refinement_types` スイート）: native・wasm32・wasm64 の `-O0`／`-O3` および `TSUZURI_RANGE_FLAGS=audit` で、整数折り返し境界（`MIN`, `-1`, `0`, `MAX`）、IEEE 754（`NaN`, `-0.0`, `+0.0`, `±inf`）、`fix64<S>`、`r64`、非 Copy 配列 `@newtype`（メモリ追跡 `live == 0`）、`Maybe<Port>` Niche 往復を独立参照と照合する。

## ドキュメント

- `docs/language/01-overview-and-declarations.md`（`@newtype` と型別名の `try_make`）、`docs/language/03-types-and-memory.md`（透過篩型 `{ v: T | P }` と Niche レイアウト）、`docs/language/05-control-and-expressions.md`（`@refines`／`@returns` と `@no_trap` 免除）、`docs/language/07-diagnostics.md`、`docs/architecture/03-frontend-and-types.md` を更新し、`node scripts/gen-docs.mjs` で合成する。
- `tsuzuri-docs` の型・契約・診断・標準規約ページを同期更新し、`check-docs.mjs` で検証する。

## 受け入れ条件

- [x] 篩型・`@newtype`・`@refines`／`@returns` を使わない既存プログラムの生成 IR が 1 byte も変わらない。
- [x] `i32` を使うコードと `{ v: i32 | P }`／`@newtype` を使うコードで、検証境界を除き同一のレジスタ・連続配列レイアウトになり、単相化の重複生成が起きない。
- [x] D-59 引数順（`index` が先、配列 `xs` が最後）のまま `@refines i >= 0 && i < xs.length` により関数境界を越えて `@no_trap` が成立し、本体内の配列境界検査が除去される。
- [x] 既存の `@requires`／`@ensures` テストスイートおよび `tsuzuri prove` が無変更で全件通過する。
- [x] 外部 SMT ソルバー未導入の環境で全型検査・ビルド・テストが決定的に完了し、`TSUZURI_RANGE_FLAGS=audit` で全 E2E ケースが通過する。

## 落とし穴

| 間違えやすい点 | 対策・検出 |
| --- | --- |
| 単相化の後に述語を消去すると `[PosI32]` と `[i32]` で別々の `$mono.N` が生成され I-cache が膨張する | A21 の `contracts::strip` と同じく `polymorph::specialize` の**直前**で基底物理型へ正規化する |
| カリー化関数 `def at :: i64 -> ref ['a] -> 'a`（`@refines 0 <= i && i < xs.length`）の部分適用 `let f = at (-1)` を通すと `f []` で未検査アクセスになる | 複数仮引数を参照する `@refines`／`@returns` は飽和呼び出し・パイプラインのみ許可し、分断部分適用を `E1005` で拒否する |
| 整数の `{ v: i32 | v > 0 }` 同士の `a + b` を無条件に `> 0` と推論すると 32-bit 折り返しで負になり不健全になる | 必ずビット幅上下限（`a_hi + b_hi <= i32::MAX`）が成り立つときのみ非折り返し区間を導出する |
| IEEE 754 で `{ x: f64 | x != 0.0 }` が `NaN` を除外すると誤認する（`NaN != 0.0` は真） | `!=` は `NaN` を除外しない。有限定数との順序比較（`>=`, `<=`, `>`, `<`）または `!Math.is_nan`／`Math.is_finite` のみ `non_nan` を立てる |
| `Vec` の長さを参照するフロー事実を `Vec.push_mut`／`clear_mut` の後も保持してしまう | `ref mut` 借用または変数への再代入が発生した時点で、その変数の可変長・値事実を即座に kill する |

## 対象外

- 型検査時における外部 SMT ソルバー（`z3`／`cvc5`）の自動起動。
- 任意のユーザー定義再帰関数や高階関数（`Array.forall` 等）を篩型の述語 `{ v: T | P }` や `@refines`／`@returns` の中に書くこと（それらは既存の `@requires`／`@ensures` の担当とする）。
- 値に依存する一般の依存関数型（$\Pi$ 型）の第一級関数値表現。
- ループ不変式のユーザー注釈構文（`for` ループの範囲と局所フロー推論で扱う）。

## 決定事項

すべて承認済み（2026-12-26、[GUIDE D-79](../GUIDE.md#d-79-ゼロコスト篩型と静的篩契約の導入a60)）。

- **D1（2 層の篩型と単相化前消去）**: 算術や配列添字に透過的に使える構造的篩型 `{ v: T | P }` と、ドメイン型を名目的に区別する `@newtype type Name = { v: T | P }`（篩なし `= T` 含む）の 2 層を導入し、いずれも `polymorph::specialize` の直前で基底物理型 `T` へ完全消去することで実行時表現差と単相化コード膨張をゼロにする。
- **D2（`@newtype` の宣言形式）**: 単一 case `union` の既存レイアウトや `E1001` 名前衝突規則を変更せず、明示属性 `@newtype` を付与した `type` 宣言のみをタグ 0 byte の透過レイアウトおよび随伴関数自動導出の対象とする。
- **D3（自動導出関数の命名と境界保護）**: D-59・D-70 に準拠し、`@newtype` には `Name.make`（静的証明済み 0 命令構築）・`Name.try_make`（動的検査 `Maybe<Name>` 返却）・`Name.get`（篩型保持 0 命令取り出し）・`Name.get_ref`（共有参照 0 命令射影）の 4 関数を、透過篩型の型別名には `Alias.try_make` のみを自動導出する。`ref mut` 射影は導出せず、FFI 流入境界は `E1008` で保護する。
- **D4（静的篩契約 `@refines`／`@returns` と既存契約の共存）**: 動的配列と添字（D-59 で `index` が先・配列が最後）など複数引数・戻り値間の静的関係には新属性 `@refines`（入口）と `@returns \r -> ...`（出口）を導入する。既存の `@requires`／`@ensures` は実行時・外部 SMT 契約として無変更で維持する。
- **D5（カリー化部分適用の健全性）**: 複数引数を参照する `@refines`／`@returns` を持つ関数は直接飽和呼び出しとパイプラインのみ許可し、引数を分断する部分適用・関数値エスケープを `E1005` で拒否する。
- **D6（外部依存ゼロの内蔵決定手続きと監査可能な最適化）**: 型検査の篩証明はすべてコンパイラ内蔵の決定論的ソルバー（ビット幅区間＋差束縛＋剰余／非ゼロ＋IEEE 754 分類）で完結させ、その証明事実のみを `@no_trap` 免除・境界検査除去・除算トラップ除去・`nsw`／`nuw`・Niche 圧縮へ渡す。すべての最適化事実は `TSUZURI_RANGE_FLAGS=audit` で実行時監査可能にする。

## 実装と検証（2026-12-26）

- **Phase 1〜4 一括完了**:
  - **フロントエンド・ツール**: `crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs`（全 9 種 `DiagnosticKind`）、`src/syntax.rs`・`src/parser.rs`・`src/parse_control.rs`・`src/syntax_codec.rs`（`FRONTEND_FORMAT = 63`、`Mode::Interface` 保持）・`src/formatter.rs`・`src/docgen.rs`・`src/api_diff.rs`・`src/warnings.rs`。
  - **内蔵決定論的ソルバー・`@newtype` 合成・静的検証・物理消去**: `src/refinement.rs`・`src/newtype.rs`・`src/refinement_check.rs`・`src/check.rs`・`src/check/checker_expr.rs`・`src/constants.rs`・`src/derive.rs`・`src/contracts.rs`・`src/polymorph/specializer.rs`。`[i32]`・`[PosI32]`・`[Port]` の単一単相化と `make`／`get`／`get_ref` の 0 命令直接消去を実装。
  - **バックエンド最適化・ニッチ圧縮・監査**: `src/ranges.rs`・`src/ranges_flow.rs`・`src/ranges_intervals.rs`・`src/ranges_entry.rs`・`src/effects.rs`・`src/llvm/emitter_expr.rs`・`src/llvm_exception.rs`・`src/llvm_layout.rs`（`NicheKind::IntRange`、`Maybe<Port>` 4B `i32` 圧縮＋`uses_zero` 兄弟 `Drop` 保護）・`src/llvm_debug.rs`・`src/kg/layout.rs`。
  - **テスト・ドキュメント**: `tests/refinement_types.rs`（11 テスト、native Proven / Audit / `--backend fast` / WASM IR / `api-diff` / 全 9 種診断）、`tests/fixtures/refinement_types/Main.tz`（`tests/features.mjs` 登録）、`docs/language/{01,03,05,07}`・`docs/architecture/03` 更新および `node scripts/gen-docs.mjs` 再生成。
