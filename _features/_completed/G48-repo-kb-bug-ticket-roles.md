# G48: `repo-kb` における不具合調査チケット見出しの役割分類拡張と `brief` 抽出対象への追加

| 項目 | 内容 |
| --- | --- |
| ID | G48 |
| 分類 | ツール・開発体験（リポジトリ知識ベース） |
| 優先度 | P2 |
| 規模 | S |
| 依存 | [G32](G32-repo-kb-and-ticket-brief.md) |
| 後続 | – |
| 関連 | [G42](G42-windows-run-results-cleared-early.md), [G43](../G43-reroot-during-recursive-delete.md), [TZ16](TZ16-runtime-test-flakes.md) |
| 状態 | done |
| 起票 | 2026-12-02（`G42` 実証実装におけるボトルネック計測に基づく起票、HEAD `46b84be2`） |
| 承認 | 不要（開発リポジトリ内部の `scripts/repo-kb/` 抽出規則の拡張であり、コンパイラ・標準ライブラリ・CLI の外部仕様を変更しない） |
| 改善する劣位 | `node scripts/repo-kb.mjs brief <ID>` が機能設計チケット向けの見出し（`仕様`・`設計`・`実装手順`）のみを抽出し、不具合調査・フレーク修正チケット（`G42`・`G43`・`TZ16`・`F16`・`W37`〜`W44` 等）が用いる見出し（`観測`・`現状`・`原因`・`仮説`・`進め方` 等）を欠落させるため、着手時にチケット全文の手動読込が発生する |
| 手本にする既存実装 | `scripts/repo-kb/tickets.mjs`（`ROLES`・`roleHeading`）、`scripts/repo-kb/brief.mjs`（`STAGES`・`brief`）、`tests/repo_kb.mjs` |
| 主な影響ファイル | `scripts/repo-kb/tickets.mjs`, `scripts/repo-kb/brief.mjs`, `tests/repo_kb.mjs` |
| 計測対象 | `node scripts/repo-kb.mjs brief G43`・`node scripts/repo-kb.mjs brief TZ16`・`node scripts/repo-kb.mjs brief F16` の出力セクション数、および `node tests/repo_kb.mjs`・`node scripts/repo-kb.mjs verify` の通過 |

## 実装者向け早見

- 範囲: `scripts/repo-kb/tickets.mjs` の `ROLES` 定義拡張、`scripts/repo-kb/brief.mjs` の既定ロール列への `current` 追加と `current` 専用の文字数上限列 `CURRENT_CAPS`、および `tests/repo_kb.mjs` への回帰テスト追加（`STAGES` は変更しない。理由は「着手時の再検討」）。
- 最初に読む: `scripts/repo-kb/tickets.mjs`（7〜25 行）、`scripts/repo-kb/brief.mjs`（8〜50 行）、`_features/G43-reroot-during-recursive-delete.md`、`_features/_completed/TZ16-runtime-test-flakes.md`。

## 目的

不具合調査チケットおよび既存バグ修正チケットに対して `node scripts/repo-kb.mjs brief <ID>` を実行した際、手動でチケット全文を開き直すことなく、現象・観測データ・原因仮説・解決方針・作業手順が 1 回の `brief` 出力に含まれる状態を実現する。機能設計チケットに対する既存の抽出結果と警告ゼロ（`warnings=0`）の不変条件を維持する。

## 着手条件と停止条件

### 着手条件
- `node scripts/repo-kb.mjs build && node scripts/repo-kb.mjs verify` が `warnings=0` で通過していること。
- 着手前に既存の機能チケット（例: `W26`）および不具合チケット（`G43`・`TZ16`・`F16`）の `brief` 出力を `target/scratch/g48/` に保存すること。

### 停止条件
- 既存の機能設計チケットで `spec`・`design`・`steps` が既に一致していた見出しの優先順位が変化し、既存の `tests/repo_kb.mjs` の期待値を破壊する場合は、既存見出し名を配列先頭に維持して後方追加のみに限定する。

## 現状と計測

- `G42` の実証実装（Stage 0: 仕様把握・チケット選定、所要 20 分）において、`node scripts/repo-kb.mjs brief G42` を実行した際、抽出されたチケット本文セクションは `accept`（`受け入れ条件`）のみであり、`観測`・`結果を消す・出さない判定`・`仮説`・`進め方` の 4 セクションがすべて脱落していた。
- 未着手の不具合系チケット（`G43`・`TZ16`・`F16`・`E21`・`W37`・`W38`・`W40`・`W43`・`W44`）でも同様に、`現状`・`観測`・`原因`・`仮説`・`進め方`・`直し方` が `brief` の既定出力に含まれない（`brief.mjs` 38 行目の `roles` 配列が `current` を含まず、`tickets.mjs` 7〜15 行目の `ROLES` に不具合調査見出しが未登録であるため）。

## 着手時の再検討（2026-12-03、`main` の `8e7debc0`）

起票時の設計 2（`STAGES` の stage 2〜5 に `current` の上限 `4000` → `2500` → `1500` → `600` を設定）を実装して全 325 チケットの `brief` を `main` と比較したところ、「目的」の不変条件（機能設計チケットの既存の抽出結果を維持）に反したため、設計 2 を改めた。

- 計測（`CONTENTS` の `current`・`lite` 以外の行を `main` と比較）: 既定の `--max-chars 24000` で 22 件（`G20`・`M13`・`M14`・`W25`・`W27`・`TZ04` など）の既存の節が短くなった。`current` が予算を使い、1 段先の段階へ進むためである（例: `W26` の `spec` が 2,327 → 621 字）。`current` が引用する決定事項が、既存の決定事項の枠（`decisionCount`）を押し出す差分もあった。
- 改めた設計: `current` 以外の部分だけで段階を決める（`main` と同じ判定）。`current` は、その段階で残った予算に `CURRENT_CAPS`（`Infinity` → `4000` → `2500` → `1500` → `600` → `0`）の最初に収まる上限で入る。`0` は回復コマンドの行だけを出し、それも収まらないときは `current` を出さない。決定事項の引用は `current` の本文から集めない。
- 改めた後の計測: `--max-chars 24000`・`16000` のどちらでも、既存の節が短くなるチケットは 0 件（差分は、新しい別名で `spec`・`design`・`steps` が増えた不具合チケット 9 件 `A36`・`E18`・`E20`・`E21`・`G42`・`G43`・`G44`・`G45`・`TZ16` だけ。`TZ16` の `16000` は増えた 2 節の分 `INTERFACES` が省略になる）。24,000 字では `current` が全文 163 件、短縮 101 件、回復コマンドだけ 28 件、出力なし 21 件、見出しなし 12 件。
- 最終段階（stage 6）だけは、`current` を選んだ後の残りを GUIDE-LITE の伸長に使う。`--max-chars 16000` では GUIDE-LITE の末尾がその分短くなる（下限 3,000 字と回復コマンド `cat _features/GUIDE-LITE.md` は変わらない）。チケット固有の現状を、共通規則の末尾より優先した。
- 落とし穴の 2 件は該当なし: 半角括弧 `(` を含む `##` 見出しは全チケットで 4 件（`Effects (functions)` など）で、どれも役割の見出しではないため `normalized()` は変えない。`現状` と `観測`・`原因` を両方持つチケットは無く、あっても別名の順（`現状` が先）で決まる。
- `--with current` は既定と重複するので、役割の列を重複排除する（引き続き受け付け、出力は既定と同じ）。

## 変えてはいけない意味

- `tsuzuri` コンパイラ・ランタイム・標準ライブラリ・VS Code 拡張機能の挙動および生成物は一切変更しない。
- `scripts/repo-kb/tickets.mjs` の既存見出し（`実装仕様`・`設計`・`実装手順` 等）が両方存在するチケットでは、既存見出しが優先的に選択される順序を保持する。
- `node scripts/repo-kb.mjs build` の `warnings=0` および決定論的出力を維持する。

## 仕様

### 前提とする他チケットのインターフェース
- `G32` が導入した `scripts/repo-kb.mjs` のサブコマンド体系（`brief`・`section`・`ticket`・`build`・`verify`）。

### 後続に提供するインターフェース
- `ROLES.current`: 既存の `['現状', '現状と計測']` の末尾に `'観測'`・`'原因'`・`'背景'`・`'現象'` を追加する。
- `ROLES.spec`: 既存の別名配列の末尾に `'結果を消す・出さない判定'`・`'現行の判定'` を追加する（`観測` を `current`、`仮説` を `design` で取得しつつ、現行コードの判定規則も独立ロール `spec` として同時に抽出できるようにする）。
- `ROLES.design`: 既存の `['設計']` の末尾に `'解決方針'`・`'直し方'`・`'修正方針'`・`'仮説'`・`'推定される原因'` を追加する。
- `ROLES.steps`: 既存の `['実装手順']` の末尾に `'進め方'`・`'調査と修正の手順'` を追加する。
- `brief.mjs` の既定 `roles` 配列: `'quick'`・`'start'` の直後に `'current'` を含める。上限は `STAGES` ではなく `CURRENT_CAPS`（`brief.mjs` が export する）で決める（「着手時の再検討」）。

## 設計

1. `scripts/repo-kb/tickets.mjs` の `ROLES` マップにおいて、既存要素の順序を変更せず末尾へ不具合調査チケットの標準見出しを追加する。`normalized(title)` は既に全角括弧 `（...）` 以降を除去するため、`仮説（どれも確かめていない）` や `現状（2026-...）` も自動的に一致する。
2. `scripts/repo-kb/brief.mjs` の `roles` 配列に `'current'` を追加する。段階は `current` 以外の部分で決め、`current` は残りの予算に `CURRENT_CAPS`（`Infinity` → `4000` → `2500` → `1500` → `600` → `0`）の最初に収まる上限で入れることで、`--max-chars` 超過時も他のセクションと同じ短縮の行（`[shortened: ... rest: node scripts/repo-kb.mjs section <ID> current --phase N]`）が出るようにする（起票時の案は `STAGES` への上限の追加。「着手時の再検討」で改めた）。

## 実装手順

1. **変更**: `scripts/repo-kb/tickets.mjs`。**内容**: `ROLES.current`・`ROLES.spec`・`ROLES.design`・`ROLES.steps` の末尾に不具合調査チケット見出しを追加する。**確認**: `node scripts/repo-kb.mjs section G43 current` および `section G42 spec` 等が該当セクションを返すこと。
2. **変更**: `scripts/repo-kb/brief.mjs`。**内容**: `roles` 配列に `current` を追加し、`CURRENT_CAPS` と段階の選び方を実装する。**確認**: `node scripts/repo-kb.mjs brief G43`・`brief TZ16`・`brief F16` が現象・原因・方針セクションを出力すること。
3. **変更**: `tests/repo_kb.mjs`。**内容**: 不具合調査形式の見出しを持つチケットに対して `brief` および `section` が各ロールを抽出する単体・統合テストを追加する。**確認**: `node tests/repo_kb.mjs && node scripts/repo-kb.mjs build && node scripts/repo-kb.mjs verify`。

## テスト計画

- `node tests/repo_kb.mjs` に不具合調査チケット見出し（`観測`・`仮説（...）`・`進め方`・`直し方`）のロール解決テストと `--max-chars` 短縮ポインター出力テストを追加する。
- 実リポジトリ上の未着手不具合チケット（`G43`・`TZ16`・`F16`・`E21`）および完了済みチケット（`G42`）で `brief` が主要調査セクションを欠落なく返すことを確認する。

## ドキュメント

- 利用者向け言語仕様（`docs/language.md`・`Tsuzuri-Reference`）への影響はないため更新不要。必要に応じて `_features/GUIDE-LITE.md` の `repo-kb` 利用案内に補足する。

## 受け入れ条件

- [x] `node scripts/repo-kb.mjs brief G43`・`brief TZ16`・`brief F16` が、各チケットの現状／観測・原因／仮説・修正方針／進め方・受け入れ条件を 1 回の呼び出しで出力する。
- [x] `node tests/repo_kb.mjs`、`node scripts/repo-kb.mjs build && node scripts/repo-kb.mjs verify`（`warnings=0`）、`node scripts/check-guide-lite.mjs`、`node scripts/check-links.mjs` がすべて通過する。

## 落とし穴

- `normalized()` は `（` で分割するため、半角括弧 `(` を含む見出しがある場合は `title.split(/[（(]/)[0].trim()` への拡張要否を実チケット全件に対して事前確認すること。
- 1 つのチケット内に `現状` と `原因` の両方が独立した `##` 見出しとして存在する場合、`roleHeading` は先頭一致の 1 件のみを返すため、必要に応じて見出しの優先順（`現状` → `観測` → `原因`）を明示すること。

## 対象外

- 過去完了チケット（`_features/_completed/`）の見出し書き換え。
- `tsuzuri kb`（コンパイラ組み込みのプロジェクト知識ベース `src/kg/`）の変更。

## 決定事項

- **D1（既定案）**: 既存チケット群の Markdown 見出しを書き換えるのではなく、`scripts/repo-kb/tickets.mjs` の `ROLES` 同義語リストと `brief.mjs` の対象ロールを拡張して後方互換に吸収する。
