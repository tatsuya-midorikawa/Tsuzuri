# GE07: 最後のアームが入れ子の `match` で終わる `E1021` に対し、`tsuzuri fix --applicability maybe --dry-run` と MCP の `tz_fix_plan` が、エラーを消さない同じ修正案を 5 ラウンド続けて適用した差分を返す

| 項目 | 内容 |
| --- | --- |
| ID | GE07 |
| 分類 | 不具合（診断の修正案の適用。直らない修正案を差分に含め、再実行の案内も誤る） |
| 優先度 | P3（`maybe` の修正案は `--dry-run` でしか使われず、ファイルは書き換わらない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW27](../_perfs/PW27-wave27-p3-cli-cache-fmt-fix-lsp-mcp-kg-and-repl.md) |
| 関連 | [G24](_completed/G24-tsuzuri-fix.md)（`tsuzuri fix` とラウンドの規則を追加したチケット）, [G22](_completed/G22-diagnostic-v2.md)（`E1021` の修正案の置き場所 D11 と、言語サーバーだけの検証 D12 を決めたチケット）, [G29](_completed/G29-mcp-server.md)（`tz_fix_plan` を追加したチケット）, [GC39](_completed/GC39-fix-certain-edits-punned-field-and-renamed-builtin.md)（`W1001` と `E1040` の `certain` の修正案の中身を直す。`src/fix.rs` は変えない）, [GE09](GE09-e1042-fix-offered-for-temporary-base.md)（`E1042` の `certain` の修正案が別のエラーを作る不具合を、修正案を出す側で直す。`t[[…]][[…]]` を 2 ラウンドで直す動作を、どちらのチケットも保つ）, [GC44](_completed/GC44-mcp-root-removed-from-wrong-paths.md)（`src/mcp/check.rs` の `fix_plan` のパスの表示を直す）。どのチケットとも、先に直す順番の制約はない |
| 親 | [PW27](../_perfs/PW27-wave27-p3-cli-cache-fmt-fix-lsp-mcp-kg-and-repl.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 承認済み（2026-12-24、D-76）: D1。`tsuzuri fix --json` と `tz_fix_plan` の `reason` に、新しい値 `no_effect` を足し、`docs/stability.md` 20 行目に「値が増えることはあります」と書く。値を足さず既存の `invalid_edit` で報告する案は、範囲や文字境界の誤りと区別できなくなるので採らない |
| 影響 | 網羅していない `match` の最後のアームが、かっこのない `match` で終わるプログラムに、`tsuzuri fix --applicability maybe --dry-run` か、`applicability` が `maybe` の `tz_fix_plan` を使う人とエージェント。差分をそのまま適用すると、不要なアームが 5 個増え、エラーは残る |
| 主な影響ファイル | `src/fix.rs`（`collect`、`without_fixable`、`run_with_initial`、`render_text`、`Skip`）, `tests/fix.rs`, `tests/mcp_knowledge.rs`, `docs/language/07-diagnostics.md`, `docs/stability.md`, `docs/architecture/01-overview-and-principles.md` |
| 再現 | 「現状」を参照 |

## 現状

### 欠陥 1: 修正案が診断を消したかどうかを、ラウンドの後に調べない

原因は次の 4 つの処理の組み合わせです。

1. `src/control.rs:1148-1151` は、最後のアームの本体の終わりを挿入位置（`append_at`）にし、`src/exhaustiveness.rs:449-466` は、そこへ ` | <パターン> -> unreachable ()` を足す `maybe` の修正案を作ります。最後のアームの本体がかっこのない `match` で終わると、足したアームは内側の `match` に付きます。この置き場所は G22 の D11 で決めた既知の制限で、このチケットでは変えません。
2. `src/fix.rs:688`（`run_with_initial`）がラウンドの後に調べるのは、診断が増えたかどうか（`worsened`、`:558`）だけです。
3. `src/fix.rs:592`（`without_fixable`）は、適用できる修正案を持つ診断を「次のラウンドで直る」とみなして、比較から外します。直らなかった `E1021` も同じ修正案を持つので、比較されません。
4. `:661` の `collect` は、後ろへずれた位置で同じ修正案をもう一度選びます。これが `MAX_ROUNDS`（5）まで続きます。最後の検査（`:707`）は、エラーの数が開始時と同じ 1 件なので通ります。

言語サーバーは、修正案を適用して解析し直し、その診断のコードの件数が減ったときだけクイックフィックスを返します（`src/lsp.rs:1846` の `fix_removes`）。`src/fix.rs` には、これに当たる検査がありません。`tz_fix_plan`（`src/mcp/check.rs:209`）も同じ `fix::run` を呼びます。

再現プログラム `Main.tz`:

```text
union Color = Red | Green | Blue

def pick :: Color -> Color -> i64 = \x y ->
    match x with
    | Red -> 10
    | Green ->
        match y with
        | Red -> 20
        | Green -> 30
        | Blue -> 40

Debug.print (pick Red Green)
```

```sh
tsuzuri fix --applicability maybe --dry-run .
```

実際の結果（終了コード 0）:

```text
--- a/Main.tz
+++ b/Main.tz
@@ -7,6 +7,6 @@
         match y with
         | Red -> 20
         | Green -> 30
-        | Blue -> 40
+        | Blue -> 40 | Blue -> unreachable () | Blue -> unreachable () | Blue -> unreachable () | Blue -> unreachable () | Blue -> unreachable ()
 
 Debug.print (pick Red Green)
would apply 5 fixes in 1 file
skipped 1 fix (use --json for the list)
note: stopped after 5 rounds; run tsuzuri fix again to apply the remaining 1 fix
```

`--json` の最後の行は `"rounds":5,"stop":"round_limit","applied":5,"skipped":1,…,"remaining_errors":1` です。`tz_fix_plan` に `{"path": ".", "applicability": "maybe"}` を渡しても、同じ差分と 5 個の `fixes` が返ります。

期待する結果: 診断を消さない修正案を差分に含めず、`"rounds":0,"applied":0,"remaining_errors":1` になります。

期待する結果の根拠:

- `docs/language.md` 6883 行目（編集元は `docs/language/07-diagnostics.md`）: 「網羅していない `match ... with`（`E1021`）は、足りないアーム `| <パターン> -> unreachable ()` をすべて（8 個まで。どれもアームとして書ける形のとき）最後のアームの末尾に足す `maybe` の修正案を持ちます。」 足りないアームは 1 個ですが、差分は同じアームを 5 個足します。
- G24 の D4: 「連鎖は通常 2 ラウンド。収まらなければ `round_limit` で報告し、再実行を促す。」 5 ラウンドの上限は、修正が続けば収まる連鎖のための規則です。この再現プログラムは、再実行しても収まりません。
- G22 の D12: 「却下: 検証せずに出す（`arms5` の形で、適用しても直らない fix を出す）。」 言語サーバーでは、同じ修正案を出さないと決めています。

ラウンドごとに診断が減ることを求める文は、`docs/` にも `tsuzuri-docs` にもありません。`tsuzuri-docs` の `docs/compiler/cli.md` 316 行目は、最大 5 ラウンドの反復と、エラーが増えたときの停止だけを書いています。

形を変えたプログラムの結果です。どれも `--applicability maybe --dry-run` で実行しました。

| プログラム | 結果 |
| --- | --- |
| 内側の `match` を 1 行で書く（`\| Green -> match y with \| Red -> 20 \| …`） | 5 ラウンド。同じアームが 5 個 |
| 内側の最後のアームを `\| _ -> 40` にする | 5 ラウンド。同じアームが 5 個 |
| 内側の `match` が、`if b then 1 else …` の `else` の枝の末尾にある | 5 ラウンド。同じアームが 5 個 |
| 内側の `match` にも `Blue` のアームがない | 5 ラウンド。同じアームが 5 個。外側の `E1021` が残る |
| 上の差分の途中（同じアームを 2 個足したプログラム） | 5 ラウンド。さらに 5 個増える |
| 再現プログラムに、最後のアームが `\| Green -> 20` の関数 `flat` を足す | `flat` は 1 ラウンド目で直る。`pick` には 5 個付く |
| 内側の `match` をかっこで囲む | 1 ラウンドで直る（`"stop":"fixed_point"`、エラー 0 件） |
| 内側の `match` がない（最後のアームが `\| Green -> 20`） | 1 ラウンドで直る |
| 内側の `match` が `bool` を調べる | `E2008`（`the fixes would introduce E1003 …`）で止まる。設計どおりの動作 |

`--applicability` を付けないときと `likely` のときは、この修正案を適用しません（`skipped 1 fix`）。`--dry-run` を付けない `--applicability maybe` は `E2000` になります。macOS Arm64 で実行しました。`src/fix.rs` の処理はホストに依存しませんが、Linux と Windows では実行していません。

### 欠陥 2: `--dry-run` の案内が、再実行で残りの修正案が適用されると書く

`src/fix.rs:893-904`（`render_text`）は、`round_limit` で止まると `run tsuzuri fix again to apply the remaining 1 fix` を出力します。`dry_run` を区別しないので、`--dry-run` でも同じ文になります。`--dry-run` は何も書き込まないので、同じコマンドをもう一度実行しても同じ結果になります。`maybe` の修正案は、`--dry-run` を外しても適用できません（`E2000`）。

### 形式モデルでの反例

入れ子の `match` のアームの列を、修正案の適用とラウンドの繰り返しとともにモデルにしました。`nestedBlock`（F* では `nested_block`）は再現プログラムと同じ形、`countCase 2` は 3 番目の場合のアームの数です。

Lean 4:

```text
theorem run_cex_five_rounds :
    (runFix 5 nestedBlock 0).map (fun r => (r.2, errorCount r.1, countCase 2 r.1)) = some (5, 1, 6)
theorem run_cex_not_idempotent :
    ((runFix 5 nestedBlock 0).bind fun r => runFix 5 r.1 0).map (fun r => (r.2, countCase 2 r.1)) = some (5, 11)
```

F*:

```text
let rec run_never_stops (fuel:nat) (s:spine{L.length s >= 2 /\ error_count s = 1}) (rounds:nat)
  : Lemma (ensures (let (s', r) = run fuel s rounds in
                    r = rounds + fuel /\ error_count s' = 1 /\ L.length s' >= 2))
```

F* では、最後のアームの入れ子が何段あっても、ラウンドの上限がいくつでも、いまの規則が上限まで続くことを証明しました。あわせて、エラーの数が減らないラウンドを適用しない規則（言語サーバーの `fix_removes` に当たる規則）では、ラウンドの数が開始時のエラーの数以下になり、もう一度実行しても結果が変わらないことを証明しました。モデルの診断は `E1021` の 1 種類だけです。「進め方」1 の規則は、診断を位置で見分ける別の規則で、証明の対象ではありません。

## 進め方

1. **`src/fix.rs` に、修正案が診断を消したかどうかの判定を追加します。**
   - `Candidate`（`:191`）に、診断のソース番号・範囲（開始と終わり）・コード・修正案の題を持たせます。
   - ラウンドの後の解析に、次の 3 つがすべて同じ診断があれば、その修正案は「効果がない」と判定します。コード、`threshold` を満たす最初の修正案の題、ラウンドの編集で移した範囲（開始と終わりの両方）です。
   - 開始は、同じソースの編集ごとに次のように移します。編集の開始が診断の開始以後なら、そのままにします（名前の前に `_` を挿入しても、名前の開始位置は変わらないため）。編集の終わりが診断の開始以前なら、増減したバイト数を足します。
   - 終わりは、編集の開始が診断の終わりより前なら、増減したバイト数を足します。診断の終わりと同じ位置への挿入は、その診断自身の修正案の編集のときだけ足します（`E1021` のアームの挿入位置は、`match` の終わりです）。
   - 診断の開始か終わりが編集の範囲の内側にあれば、同じ診断とはみなしません。
   - 開始だけを比べてはいけません。次のプログラムは、いま `tsuzuri fix`（`certain`）の 2 ラウンドで `(ref (ref t[[…]])[[…]])` に直ります。1 ラウンド目は内側の添字の `E1042`、2 ラウンド目は外側の添字の `E1042` で、コード・題・開始位置が同じです。違うのは終わりだけなので、開始だけで判定すると、1 ラウンド目の修正案が「効果がない」になり、直らなくなります。

     ```text
     let t = Tensor.init [4, 4] (\i -> i)
     let w = t[[Slice.range 0 2]][[Slice.range 0 1]]
     Debug.print (Tensor.count w)
     ```

   - 「コードの件数が減ること」は条件にしません。`E1040` の名前の書き換えのように、1 つ直すと次の診断が見つかる修正があり、件数で判定すると、いま通る単体テスト `a_round_may_bring_to_light_what_the_next_one_fixes`（`:1552`）の連鎖 `a` → `bb` → `cc` が止まります。上の `E1042` のプログラムも、1 ラウンド目の後の件数が 1 のままなので止まります。
   - 内側の `match` にも `Blue` のアームがない形では、1 個目のアームが内側の `match` を網羅的にします。報告された診断は外側の `match` のものなので、この規則はこのアームも外します。`E1021` の件数が 1 件のまま変わらないので、言語サーバーの `fix_removes` も同じ結果になります。
2. **`run_with_initial`（`:648`）で、効果がない修正案を外してラウンドをやり直します。**
   - `apply` の前に、編集するソースの本文を、そのラウンドの開始時の本文として保存します。`saved` は実行の開始時の本文なので、代わりには使えません。
   - `worsened` の検査（`:688`）を先に実行し、増えた診断があれば、いまと同じく `E2008` にします。
   - 効果がない修正案があれば、本文をラウンドの開始時に戻し、外す修正案の一覧に加え、`rounds` を増やさずにループの先頭へ戻ります。一覧に 1 件以上加わるので、ループは必ず終わります。やり直しのたびに、解析が 1 回増えます。
   - 外した修正案は、`collect`（`:382`）で候補にせず、`Skip::NoEffect`（名前は `no_effect`）で記録します。`without_fixable` でも「次のラウンドで直る」とみなしません。ラウンドが成立したら、一覧の範囲も手順 1 の規則で移します。
   - `project.require_named_std()` が std のソースを足していても、`add_std` は末尾に足すだけなので、ラウンドの開始時の解析結果が持つソース番号は変わりません。
   - 言語サーバーの `source.fixAll`（`src/lsp.rs:1590`）も同じ関数を使います。`cancelled` の検査は `apply` の前（`:672`）にあるので、やり直しの前にも実行されます。
   - 失敗した修正案だけを捨てる方法を却下した G24 の D2 は、変えません。D2 の理由は「原因を特定できない」と「`certain` の契約違反を隠す」です。この規則では、直らなかった修正案をコードと題と位置で特定でき、外したことを出力に書きます。診断が増えるときは、いまと同じく全体を止めます。
3. **`render_text`（`:825`）の案内を直します。**
   - `Skip::NoEffect` の記録があれば、`note: left out 1 fix that does not remove its diagnostic` を出力します。
   - `round_limit` の案内（`:893-904`）は、`dry_run` が真なら `note: stopped after 5 rounds; 1 fix remains` にします。偽のときは、いまの文のままにします。
4. **`src/fix.rs` の単体テストを追加・変更します。**
   - テスト用の解析を足します。本文の `m` から次の `;`（なければ本文の終わり）までを範囲とし、その終わりに `x` を挿入する修正案を持つエラーを 1 件返します。本文 `m` を 1 回の `run` に渡すと、`rounds` が 0、`stop` が `FixedPoint`、記録が `Skipped(NoEffect)`、本文が `m` のままになることを確認します。
   - 同じ解析に、`a` を `bb` に直す `E1040` を加え、本文 `a;m;a` を渡します。`rounds` が 1、適用が 2 件、本文が `bb;m;bb`、`NoEffect` の記録が 1 件になることを確認します。直る修正案だけが 1 ラウンド目で適用されることと、前にある編集で一覧の範囲がずれることを、これで調べます。
   - いまの `a_round_may_bring_to_light_what_the_next_one_fixes` は、後半の `E2008` を含めて、変更せずに通ります。`a` を `aa` に変える修正の後は、移した範囲が 2 バイト、次の診断の範囲が 1 バイトなので、同じ診断とはみなされません。
   - `round_limit_stops_at_five_and_reports_the_rest`（`:1652`）も、変更せずに通ります。診断の開始位置が挿入位置と同じで、次の診断は 1 バイト後ろで始まるためです。同じレポートを `dry_run` が真の `render_text` に渡す確認を足します。
5. **`tests/fix.rs` と `tests/mcp_knowledge.rs` に、本物のコンパイラを使うテストを追加します。**
   - `tests/fix.rs`: 再現プログラム、`flat` を足したプログラム、かっこで囲んだプログラム、`bool` を調べるプログラムを、`fix --applicability maybe --dry-run --json .` で実行し、下の「受け入れ条件」の値を確認します。手順 1 の `E1042` のプログラムは、`fix --json .` で実行します。
   - `tests/mcp_knowledge.rs`: 再現プログラムの `tz_fix_plan`（`applicability` は `maybe`）で、`fixes` が空、`dropped` の `reason` が `no_effect`、`rounds` が 0 になることを確認します。`dropped[].reason` の schema（`src/mcp/tools.json:976`）は値を列挙していないので、変えません。
6. **文書を直し、`node scripts/gen-docs.mjs` を実行します。**
   - `docs/language/07-diagnostics.md` 46 行目に、適用しても同じ診断が残る修正案は適用せず、`reason` が `no_effect` の `skipped` として報告することを足します。
   - `docs/stability.md` 20 行目の「`reason` … の値を変えません（キーが増えることはあります）」に、値が増えることもあると足します。
   - `docs/architecture/01-overview-and-principles.md` 35 行目の `run` の説明に、手順 1 と 2 の規則を足します。
   - `tsuzuri-docs` の `docs/compiler/cli.md` 316 行目にも、同じ規則を足します。

手順 1・2 の規則は、`collect`・`worsened`・`without_fixable`・`run` を Python に書き写し、解析に本物の `tsuzuri check --json` を使って試作しました。上の表のプログラム、手順 1 の `E1042` のプログラム（添字が 3 つ続く形も含む）、手順 4 の単体テストの入力で、書いたとおりの結果になりました。Rust の実装は試していません。

## 受け入れ条件

- [ ] 再現プログラムの `tsuzuri fix --applicability maybe --dry-run --json .` が、終了コード 0 で `"rounds":0`・`"stop":"fixed_point"`・`"applied":0`・`"skipped":1`・`"remaining_errors":1` を返し、`file` のイベントを出さない。
- [ ] 内側の `match` を 1 行で書いた形、内側の最後のアームが `_` の形、`else` の枝の末尾の形、内側にも `Blue` のアームがない形でも、同じ値になる。
- [ ] `flat` を足したプログラムでは、`"rounds":1`・`"applied":1`・`"skipped":1` になり、差分が `flat` のアーム 1 個だけを足す。
- [ ] かっこで囲んだプログラムと、内側の `match` がないプログラムは、いまと同じ差分で `"rounds":1`・`"remaining_errors":0` になる。
- [ ] `def pick :: Color -> Color -> i64 = \x y ->` の本体が `x` だけを調べる（最後のアームが `| Green -> 20`）プログラムは、いまと同じく 2 ラウンドで、アームの追加と `y` から `_y` への変更の両方を適用する。
- [ ] 手順 1 の `E1042` のプログラムの `tsuzuri fix --json .` は、いまと同じく `"rounds":2`・`"stop":"fixed_point"`・`"applied":2`・`"skipped":0`・`"remaining_errors":0` を返し、直したプログラムを実行すると標準エラーに `4` が出力される。
- [ ] 内側の `match` が `bool` を調べるプログラムは、いまと同じ `E2008` で終了コード 1 になる。
- [ ] 再現プログラムの `tz_fix_plan`（`applicability` は `maybe`）の `fixes` が空になる。
- [ ] `--dry-run` の出力に `run tsuzuri fix again` が現れない。`--dry-run` なしで `round_limit` になったときの文は変わらない。
- [ ] `cargo nextest run --locked --lib fix::`、`cargo nextest run --locked --test suite_frontend fix::`、`cargo nextest run --locked --test suite_tooling mcp_knowledge::` が通り、`cargo nextest run --locked --workspace` で言語サーバーのテストも通る。
- [ ] `node scripts/gen-docs.mjs --check` が通る。

## 対象外

- 足したアームが内側の `match` に付くこと。G22 の D11 が決めた既知の制限で、`tests/diagnostic_v2.rs` の `nested_inline_match_fix_is_not_verified_here` が確認しています。このチケットの修正後は、直らない修正案として外れます。
- `certain` の修正案の中身の誤り（[GC39](_completed/GC39-fix-certain-edits-punned-field-and-renamed-builtin.md)、[GE09](GE09-e1042-fix-offered-for-temporary-base.md)）。どちらも、修正案を出す側を直します。
- 網羅性の判定の誤り（[GA67](_completed/GA67-exhaustiveness-long-bytestring-signature.md)、[GA85](GA85-false-w1003-rest-pattern-intersect-nesting-limit.md)、[GC47](GC47-missing-unreachable-warning-anonymous-union-bigint.md)）。
- `tz_fix_plan` の `remaining_errors` に `E1036` を数えること（[GC43](_completed/GC43-mcp-tz-check-ignores-capabilities.md) の「対象外」）。
