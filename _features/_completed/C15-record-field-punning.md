# C15: レコード生成式・レコードパターンにおける同名フィールド省略記法（Field Punning）

| 項目 | 内容 |
| --- | --- |
| ID | C15 |
| 優先度 | P2（設定構造体・状態レコードの構築と分解での `field: field` 反復をなくし可読性と SLOC を改善する） |
| 規模 | S |
| 依存 | [A01](A01-generic-records.md), [C05](C05-record-update-syntax.md), ([NS04](NS04-irrefutable-binding-patterns.md)) |
| 後続 | – |
| 関連 | [A43](../A43-partial-move-record-update.md), [G05](G05-formatter.md), [G07](G07-lsp.md), [G72](G72-contextual-keywords-in-member-and-field-names.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roc-redis` を参考にした Redis 実装と SLOC 比較検証から起票） |
| 承認 | 要確認（生成式・更新式・パターンの全位置で省略記法を認めるかと、`tsuzuri fmt` の正規化方針の確定） |
| 改善する劣位 | レコード生成 `State { limits: limits, offset: offset, stack: stack, ... }` とパターン分解 `State { limits = limits, offset = offset }` の双方で同名識別子の反復が必須であり、Rust や Roc に比べて状態遷移・設定初期化コードが冗長になる |
| 主な影響ファイル | `src/parser.rs`, `src/parse_control.rs`, `src/syntax.rs`, `src/syntax_codec.rs`, `src/formatter.rs`, `src/lsp.rs`, `tests/generic_records.rs`, `tests/formatter.rs`, `tests/lsp.rs`, `docs/language.md`, `docs/architecture.md` |

## 目的

レコード生成式・レコード更新式・レコード分解パターンにおいて、フィールド名と束縛変数名が一致する場合に `Rec { a, b: expr }` のようにコロン／イコール以降を省略できるフィールド省略記法（Field Punning）を導入する。

## 現状

- `src/parser.rs` のレコードリテラル／更新式、および `src/parse_control.rs`（1735 行）の `record_pattern` は、すべてのフィールド項目で `:` または `=` を必須としている。
- `roc-redis` と Tsuzuri 製 Redis クライアントの SLOC を比較した際、`Decoder.tz` や `Main.tz`（`BenchConfig`・`State`・`LineState`・`ArrayFrame`）で `host: host, port: port, iterations: iterations, warmup: warmup, samples: samples, batch: batch, timeout_ms: timeout_ms, key_prefix: key_prefix` のような同名列挙が多発した。
- [NS04](NS04-irrefutable-binding-patterns.md) Phase 2 により通常の `let` でも `let Point { x = x, y = y } = p` と分解できるようになったため、パターン側の `let Point { x, y } = p` が書ければ分解の簡潔さも大きく向上する。

## 仕様（案）

- **1. レコード生成式・レコード更新式**:
  - `TypeName { x, y: expr }` および `{ base with x, y = expr }` において、フィールド識別子 `x` の直後が `,`・`;`・`}`（または改行区切り）である場合、`x: x`（更新式では `x = x`）の糖衣構文として解釈する。
  - 明示指定と省略指定は同一レコード内で自由に混在できる。
  - 型検査・所有権検査（`x` の移動またはコピー、A15 の暗黙コピー警告位置、未定義変数 `E1002`）・評価順序（書いた順で左から右）・生成 LLVM IR は、`x: x` と書いた場合と 100% 同一とする。
- **2. レコードパターン**:
  - `TypeName { x, y = subpat }` および無名レコードパターン `{ x, y: subpat }`（`match`・`if let`・通常の `let`・ラムダ引数・`for`）において、フィールド識別子 `x` の直後が `,`・`;`・`}` である場合、`x = x`（フィールド `x` を同名ローカル変数 `x` に束縛）として解釈する。
  - 重複フィールド検査・未知フィールド検査・網羅性検査・生成 IR は明示記法と同一とする。
- **3. フォーマッター・LSP 連携**:
  - `tsuzuri fmt` は利用者が書いた省略形 `Point { x, y }` を勝手に `Point { x: x, y: y }` へ展開せず省略形を保持する（`--warn canonical` 対象にするか否かは着手時に判断し、既定ではどちらも許容または省略形維持）。
  - LSP（ホバー・定義ジャンプ・リネーム `textDocument/rename`）で、`Point { x }` 1 トークンがフィールド参照とローカル変数参照／束縛の双方に正しく対応するよう調整する（特に変数 `x` を `x2` へリネームした際は `Point { x: x2 }` へ展開されると安全）。

## 設計

1. `src/parser.rs` と `src/parse_control.rs` でレコードフィールド項目の区切り先読みを追加し、AST 上で `shorthand: bool` フラグ（フォーマッター・LSP 用）を持たせる（`FRONTEND_FORMAT` を更新）。
2. `src/formatter.rs` で `shorthand` に応じた出力と往復べき等性を実装する。
3. `src/lsp.rs` のシンボル解決・リネーム編集生成で省略フィールド（変数リネーム時は `field: new_name`、フィールドリネーム時は `new_field: old_var`）が壊れないようにする。
4. `docs/language.md`・`Tsuzuri-Reference` を更新する。

## テスト計画

- レコード生成・レコード更新 `{ r with x }`・`match` パターン・`let Rec { a, b } = r`・ラムダ引数 `\(Rec { a, b }) -> a + b` の全位置で省略記法と明示記法の混在が動作し、明示記法と byte 単位で同一の LLVM IR になることを確認する。
- 所有権エラー（ムーブ済み変数 `x` を `Rec { x }` に渡した際の `E1012` スパン）・存在しないフィールド名・重複フィールド・パターン内重複束縛の診断位置が正確であることを確認する。
- `tsuzuri fmt` の往復テストおよび LSP の hover / definition / rename テストを `tests/formatter.rs`・`tests/lsp.rs` に追加する。

## 受け入れ条件

- [x] レコード生成式・更新式・分解パターンのすべてで同名フィールド省略記法が動作し、明示記法と同一の型・所有権・IR になる。
- [x] `tsuzuri fmt` と LSP（定義ジャンプ・ホバー・リネーム）が省略記法を正しく扱う。
- [x] `docs/language.md`（分割ソース `docs/language/01-overview-and-declarations.md`・`docs/language/05-control-and-expressions.md`）が更新されている（`Tsuzuri-Reference` はワークスペース外リポジトリのため同期対象として記録）。

## 決定事項（実装時、委任で決定）

- レコードリテラル（`Rec { x, y: e }`）、レコード更新（`{ base with x, y = e }`）、およびレコードパターン（`Rec { x, y = p }`・無名 `{ x, y: p }`：`match`・`if let`・`let`・ラムダ引数・`for` 全位置）のすべてで同名フィールド省略記法を実装した。
- G72 との整合として、文脈キーワード `to`・`downto` は裸のローカル変数名になれないため明示記法（`{ to: v }` 等）のみを受理し、通常識別子（`TokenKind::Ident`）に限定して省略記法を受理する。また単一識別子ブロック `Builder { x }` がコンピュテーション式ビルダーである場合は `src/computation.rs` 側で既存 `Choice {}` と同じ規則により計算式へ降格させ、ビルダー構文との互換性を維持した。
- `src/syntax.rs` に `RecordField`／`RecordPatternField`（`shorthand: bool` 付き）を導入し、`src/syntax_codec.rs` のシリアライズ対応および `src/frontend_cache.rs` の `FRONTEND_FORMAT` を `41` → `42` へ更新した。`tsuzuri fmt` は省略形を勝手に展開せず往復べき等性を保持する。
- `src/semantic.rs` の `SemanticIndex`（および `DependencySemantic`）に `shorthand_fields` を追加し、`dedup_by_key` が省略フィールドの 2 重参照（フィールド参照＋ローカル参照／宣言）を潰さないようにした。`src/lsp.rs` では、リテラル／更新の省略フィールド上の定義ジャンプはローカル定義へ、パターン上の省略フィールドはレコードフィールド定義へ移動し、`textDocument/rename` ではローカル改名時に `x: x2`、フィールド改名時に `x2: x` へ安全に展開し、`verify_edits` で両側の束縛保存を厳密検証する。
- 外部リポジトリ `Tsuzuri-Reference` ではレコードリテラル／更新・パターンマッチのページへフィールド省略記法（および `to`/`downto` の明示記法条件）を同期する必要がある。

## 検証結果

- `cargo fmt --all -- --check`: 成功
- `cargo clippy --workspace --lib --bins -- -D warnings`: 成功（警告 0 件）
- `cargo nextest run --locked --lib`: 814 件中 814 件通過（新規 `syntax_codec::tests::round_trips_record_field_punning`、更新済み `parser::tests::distinguishes_record_updates_from_blocks_and_matches`、`pins_encoding_format` を含む）
- `cargo nextest run --locked --test suite_frontend --test suite_tooling --test suite_types`: 計 1,649 件全通過（`suite_frontend` 545 件、`suite_tooling` 542 件、`suite_types` 562 件。新規 `generic_records::c15_record_field_punning_matches_explicit_ir_and_diagnostics`（native／WASM 双方で明示記法と byte 同一の LLVM IR を検証）・`formatter::c15_formats_record_field_punning_idempotently`・`lsp::c15_record_field_punning_lsp_hover_definition_and_rename` を含む）


## 対象外

- 共用体ケースやタプルに対する名前付き省略構文。
