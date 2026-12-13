# NL03: 数値リテラル短縮サフィックス・省略推論の言語仕様・AI ガイド・適合性規則・VS Code 文法同期

| 項目 | 内容 |
| --- | --- |
| ID | NL03 |
| 優先度 | P1 |
| 規模 | S |
| 依存 | – |
| 後続 | – |
| 状態 | done |
| 起票 | 2026-12-14（[GUIDE D-71](../GUIDE.md#d-71-数値リテラルの全小文字短縮サフィックス優先化と期待型省略推論精度損失検査nl01nl03)。HEAD `83be87df` で確認） |
| 承認 | 承認済み（2026-12-14、D-71） |
| 改善する劣位 | `docs/language/06-numerics-recursion-abi.md`・`docs/stability.md`・`guide/`・`spec/rules/NUM.md` が旧来の「短縮サフィックスは `E0004` で拒否、完全型名サフィックスのみ正準」を記述しており、VS Code の TextMate 文法も新短縮サフィックス（`i`, `il`, `q`, `iq`, `uq`, `n`, `lf`, `qf`, `qm`, `r`, `qr`, `fx`, `qfx`）を網羅していない |
| 手本にする既存実装 | `vsc/syntaxes/tsuzuri.tmLanguage.json`、`vsc/src/test/grammar.test.ts`、`docs/language/06-numerics-recursion-abi.md`、`guide/card.md`・`guide/language.md`、`spec/rules/NUM.md` |
| 主な影響ファイル | `vsc/syntaxes/tsuzuri.tmLanguage.json`, `vsc/src/test/grammar.test.ts`, `docs/language/06-numerics-recursion-abi.md`, `docs/stability.md`, `guide/card.md`, `guide/language.md`, `spec/rules/NUM.md` |

## 実装者向け早見

1. **範囲**: VS Code 拡張の TextMate 数値リテラル正規表現と単体テスト、言語仕様章ファイル（`docs/language/06-numerics-recursion-abi.md`）、安定性方針（`docs/stability.md`）、AI 向けガイド（`guide/card.md`・`guide/language.md`）、および適合性規則表（`spec/rules/NUM.md`）を D-71 の仕様へ更新する。
2. **触ってはいけない**: `src/`、`crates/`、`tests/*.rs`（並列レーンの NL01・NL02 と完全非競合を保つ）。また `docs/language.md`・`docs/language/07-diagnostics.md`・`_features/README.md` は Phase 2 の親ブランチ一括合成（`gen-docs.mjs` 等）で更新するため、本レーンでは編集しない。`guide/*.md` は ASCII 文字のみかつ `scripts/check-guide.mjs` の文字数上限（`card <= 6000`, `language <= 8500`）を厳守すること。
3. **完了の見分け方**: `(cd vsc && npm run check-types && npm run lint && npm run test:unit)` が通過し、`guide/*.md` が ASCII のみかつ上限文字数以内である。

## 目的

開発者・AI エージェント・VS Code シンタックスハイライト・言語仕様書のすべてが、新しい全小文字短縮サフィックス優先ルールとサフィックス省略推論・精度損失検査を一貫して参照・ハイライトできるようにする。

## 着手条件と停止条件

### 着手条件

- `src/` と非競合の独立レーンで直ちに着手可能。

### 停止条件

- `guide/*.md` に非 ASCII 文字が混入した、または文字数上限を超過した場合。
- `vsc` の lint / typecheck / unit test が失敗した場合。

## 仕様

1. **VS Code TextMate 文法（`vsc/syntaxes/tsuzuri.tmLanguage.json`・`vsc/src/test/grammar.test.ts`）**:
   - `constant.numeric.tsuzuri` のサフィックス正規表現を更新し、全短縮サフィックス（`qfx[0-9]*`, `fx[0-9]*`, `uy`, `us`, `ul`, `uq`, `il`, `iq`, `hf`, `lf`, `qf`, `hm`, `qm`, `qr`, `[ysiuqnfmr]`, `I`）と既存の完全型名サフィックス（`i(?:8|16|32|64|128)u?`, `f(?:16|32|64|128)`, `d(?:32|64|128)`, `r(?:64|128)`, `u?byte`, `sbyte`）をハイライト対象にし、廃止された `l`・`L`・`UL`・`F`・`M` を外す。`grammar.test.ts` に新サフィックスの検証ケースを追加する。
2. **言語仕様・安定性文書（`docs/language/06-numerics-recursion-abi.md`・`docs/stability.md`）**:
   - `06-numerics-recursion-abi.md` の「数値仕様」節および固定小数点・有理数節を D-71 に合わせて更新する（短縮サフィックス一覧表、`tsuzuri fmt` による短縮形正規化、完全型名サフィックスとの共存、`fx`／`qfx` 固定小数点サフィックス、パイプライン・入れ子演算・分岐・配列での対称省略推論、小数リテラルの遅延推論、サフィックスなし整数リテラルの精度損失拒否 `E1009`）。残存していた旧 edition 2026/2027 の記述も現行単一仕様に合わせて整理する。
   - `docs/stability.md` の `E0004` 非正準表記の列挙から「短縮数値接尾辞 `86uy` 等」を除去する。
3. **AI ガイドと適合性規則（`guide/card.md`・`guide/language.md`・`spec/rules/NUM.md`）**:
   - `guide/card.md` と `guide/language.md` のリテラル例を短縮サフィックス優先（`5il`, `5uy`, `1.5f`, `1200m`, `5n`, `0.1r`, `12.50fx`、および型確定位置でのサフィックス省略）へ更新する（ASCII のみ・文字数上限厳守。ガイド内の実行コード例が短縮サフィックス・完全型名サフィックス双方で有効であることを保つ）。
   - `spec/rules/NUM.md` の `NUM-037` の説明文を短縮サフィックスと完全型名サフィックス双方の型固定規則（`NUM-037-suffix-must-fix-literal` と整合）に更新する。

## 設計

- `docs/` や `.md` の日本語記述では、意味が一意に定まる漢語・カタカナ外来語（リテラル、サフィックス、正準形、フォーマッタ、型推論、単一化等）を優先する。

## 実装手順

1. `vsc/syntaxes/tsuzuri.tmLanguage.json` と `vsc/src/test/grammar.test.ts` を更新し、`vsc` の単体テストを実行する。
2. `docs/language/06-numerics-recursion-abi.md` と `docs/stability.md` を更新する。
3. `guide/card.md`・`guide/language.md`（ASCII・バイト長検査）と `spec/rules/NUM.md` を更新する。

## テスト計画

- `(cd vsc && npm run check-types && npm run lint && npm run test:unit)`

## 受け入れ条件

- [x] `vsc` の `check-types`・`lint`・`test:unit` がすべて通過し、新短縮サフィックス群が `constant.numeric.tsuzuri` として認識される
- [x] `docs/language/06-numerics-recursion-abi.md` と `docs/stability.md` が D-71 の仕様を正確に記述している
- [x] `guide/card.md` と `guide/language.md` が ASCII のみかつ文字数上限以内で更新されている

## 実装と検証（2026-12-14）

- `vsc/syntaxes/tsuzuri.tmLanguage.json` の `constant.numeric.tsuzuri` 正規表現を更新し、全小文字短縮サフィックス（`qfx[0-9]*`, `fx[0-9]*`, `uy`, `us`, `ul`, `uq`, `il`, `iq`, `hf`, `lf`, `qf`, `hm`, `qm`, `qr`, `[ysiuqnfmr]`）と共存する完全型名サフィックス（`i8`〜`r128`, `ubyte`/`sbyte`/`byte`, `I`）を網羅し、廃止サフィックス `l`・`L`・`UL`・`F`・`M` を除外した。`vsc/src/test/grammar.test.ts` に全短縮サフィックス・16進リテラル（`0xFFf` 等）・廃止サフィックス非認識のアサーションを追加し、`npm run check-types`・`npm run lint`・`npm run test:unit`（48/48 テスト通過）を確認した。
- `docs/language/06-numerics-recursion-abi.md` の「数値仕様」節、固定小数点節、有理数節、`bigint` 節、および `docs/stability.md` の「バージョンと互換性」節を D-71（正準短縮サフィックス優先・フォーマッタ `tsuzuri fmt` 正規化・対称的サフィックス省略型推論・小数リテラル遅延単一化・精度損失診断 `E1009`）へ更新し、全 `<!-- rule: ... -->` マーカーの保持を検証した。
- `guide/card.md`（5,936 / 6,000 文字、非 ASCII 0 バイト）・`guide/language.md`（8,459 / 8,500 文字、非 ASCII 0 バイト）・`spec/rules/NUM.md`（`NUM-037`）を更新し、`node scripts/check-spec.mjs --root . --require-markers` の通過を確認した。
