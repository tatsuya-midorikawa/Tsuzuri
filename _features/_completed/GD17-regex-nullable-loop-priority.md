# GD17: `<(.*?)+>` のように、空に一致できる本体を `+`・`{n,}`・`*` で繰り返すと、`Regex.find` と `Regex.captures` が違う範囲を返すか、どちらも Rust の `regex` より長い範囲を返す

| 項目 | 内容 |
| --- | --- |
| ID | GD17 |
| 分類 | 不具合（誤った値。正規表現の繰り返しの優先順位の誤り） |
| 優先度 | P1（`<(.*?)+>` のような安全なコードで、`find`・`find_all`・`split`・`replace_all` が誤った範囲を黙って返し、同じモジュールの `captures` と食い違う。空の一致を優先する本体を繰り返すパターンに限られるので、P0 にはしない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 関連 | D09・D27 |
| 親 | [PW17](../../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜3 の修正とテストは、ソースの複製に当てて試し、`regex` の E2E テスト（native と wasm32 の `-O0`・`-O3`）と `tests/regex.rs` が通った。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様どおりの値に戻す修正で、言語の意味も文書の約束も変えない） |
| 影響 | `Regex` のすべての検索・捕捉・置換・分割の関数（`_utf8`・`_bytes`・`_text`・反復子を含む）。空の一致を優先する本体を、欲張り（greedy）の `+`・`{n,}`・`*` で繰り返すパターン。native の `-O0`・`-O3`・`--backend fast` と wasm32 の `-O0`・`-O3` で同じ値になる。x86-64、Windows、wasm64 では確かめていない |
| 主な影響ファイル | `std/Regex.tz`（`emit`、`emit_bnfa`、新しい関数 `nullable`）, `tests/regex-cases.mjs`, `tests/regex-v8.mjs`, `tests/fixtures/regex/Cases.tz`, `tests/regex.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def main :: unit -> i32 = \() ->
    for (pattern, text) in [("<(.*?)+>", "<><b>"), ("<(.*?)*>", "<><b>"), ("<(.*?){0,99}>", "<><b>")] do
        let re = Result.get (Regex.compile (ref pattern))
        let found = Regex.find (ref re) (ref text) |> Maybe.or (-1, -1)
        let groups = Regex.captures (ref re) (ref text) |> Maybe.or []
        let replaced = Regex.replace_all (ref re) "[${1}]" (ref text)
        do! IO.puts $"{pattern}: find {found} captures {groups} replace_all {replaced}"
    0
```

- 実際の結果（既定、`-O0`、`-O3`、`--backend fast` で同じ）:

```text
$ tsuzuri run Main.tz
<(.*?)+>: find (0, 5) captures [(0, 2), (1, 1)] replace_all []
<(.*?)*>: find (0, 5) captures [(0, 5), (1, 4)] replace_all [><b]
<(.*?){0,99}>: find (0, 2) captures [(0, 2), (1, 1)] replace_all [][b]
```

- 期待する結果と根拠: 3 行とも `find (0, 2) captures [(0, 2), (1, 1)] replace_all [][b]` になるはずです。Rust の `regex`（ripgrep）・Perl・Python・Ruby は、3 つのパターンのどれでも、最初の一致に `<>` の (0, 2)、グループ 1 に (1, 1) を返します。`docs/language/05-control-and-expressions.md` の「Regex」は次のように書いています。
  - 「一致は leftmost-first（RE2・Rust の `regex` と同じ）です。」
  - 「`captures` の要素 0 は全体、要素 k は k 番目の group で」。`std/Regex.tz` の `find` の説明も「The range `(start, end)` in UTF-16 code units of the leftmost-first match」なので、`find` と `captures` の要素 0 は同じ範囲です。

以下の行番号は、HEAD `53d32133` の `std/Regex.tz` のものです。`compile` は、1 つのパターンから 2 つのプログラムを作ります。`emit`（847 行）が作る Pike VM の命令列は `captures` と `${1}` 以降の置換に、`emit_bnfa`（1702 行）が作るバイト NFA は `find`・`find_all`・`split` などの DFA に使われます。どちらも、文字を読まずに進める先を優先順位の順に並べ、1 度入れた命令は 2 度入れません。空に一致できる本体では、この重複の除去のせいで、ループの並べ方によって「ループを終える」の優先順位が変わります。

### A. `x+` と `x{n,}`: `find` と `captures` が食い違う

- 原因: 2 つの関数が、ループを違う形に並べます。
  - `emit`（889〜896 行）: `x` を n 個並べ、最後の `x` の始まりへ戻る分岐を置きます（`L: x; SPLIT L, out`）。`x` が空の一致を優先すると、分岐に着いたとき `L` は登録済みなので、次の候補は `out` です。`x` が文字を読む経路は、その後ろに並びます。Rust の `regex` と同じ順です。
  - `emit_bnfa`（1775〜1785 行）: n 個の `x` の後ろに、別の `x` を持つループを置きます（`x; sp: SPLIT x', out`。`x'` の後は `sp`）。1 個目の `x` が空に一致して `sp` に着くと、まだ登録されていない `x'` に入るので、`x'` が文字を読む経路が `out` より前に並びます。
- `fast_captures_bytes`（3649 行）・`fast_captures_utf16`（4167 行）・`replace_all`（4321 行）・`replace_all_utf8`（4472 行）は、DFA が見つけた範囲の始まりだけを Pike VM に渡します。終わりを比べないので、食い違いは検出されません。
- 起きること:

| パターンと入力 | 正しい範囲 | 今の `find` | 今の `captures` |
| --- | --- | --- | --- |
| `<(.*?){2,}>`、`<><b>` | (0, 2) | (0, 5) | (0, 2), (1, 1) |
| `\((.*?)+\)`、`f() + g(x)` | (1, 3) | (1, 10) | (1, 3), (2, 2) |
| `(^\|,)+`、`,,a` | (0, 0) | (0, 2) | (0, 0), (0, 0) |
| `(a??)+`・`(\|a)+`、`aaa` | (0, 0) | (0, 3) | (0, 0), (0, 0) |
| `(\|a)+(ab\|)`、`ab` | (0, 2) | (0, 1) | (0, 2), (0, 0), (0, 2) |

  - 最後の行では、グループ 2 が `find` の範囲の外に出ます。`Regex.replace_all re "<${0},${2}>" "ab"` は、`<ab,ab><,>` ではなく `<a,ab><,>b<,>` を返し、`b` が 2 回現れます。
  - `find` の結果が、一致と関係のない部分で変わります。DFA を使えない場合だけ、`find` も Pike VM を使うからです。`<(.*?)+>(?:\b!)?` は、`<><b>` では (0, 5)、`<><b>é` では (0, 2) を返します。`<><b>` に使う `<(.*?)+>(?:z{200})?` は (0, 5)、命令が 512 個を超える `<(.*?)+>(?:z{600})?` は (0, 2) を返します。
  - グループのないパターンの `captures` は `find` の範囲をそのまま返すので、グループを足すと全体の範囲が変わります。

### B. `x*`: `find` と `captures` の両方が、Rust の `regex` と違う

- 原因: `emit`（884〜888 行）と `emit_bnfa`（1769〜1774 行）は、`x*` を `L: SPLIT x, out; x; JUMP L` に並べます。`x` が空の一致を優先すると、登録済みの `L` に戻って、その経路が消えます。残るのは、`x` が文字を読む経路と、最後の `out` です。空の一致の後にループを終える経路が、文字を読む経路より後ろになります。Rust の `regex` は、空に一致できる本体の `x*` を `(x+)?` として並べ、この順序を保ちます。
- 起きること: `(|a)*` と `(a??)*` は `aaa` で (0, 0) の代わりに (0, 3) を、`(a*?)*` は `aaa` で (0, 0) の代わりに (0, 1) を返します。`(^|,)*` は `,,a` で (0, 0) の代わりに (0, 2) を返します。範囲が正しくても、グループが違うことがあります。`(a*)*` を `b` に使ったグループ 1 は、(0, 0) ではなく (-1, -1) です。`tests/regex-cases.mjs` の `matchCases` は、この誤った値を期待値にしています。D09 が、ほかのエンジンではなく、この実装の重複の除去から求めた値だからです。

### 起きない形

空の一致より文字を読む経路を優先する本体（`(a?)+`、`(a|)*`、`(a*)+`）では、全体の範囲は正しくなります。ループが控えめ（lazy）な形（`(a??)+?`、`(a??)*?`）と、本体が空に一致しない形（`(.+?)+`）も正しい値を返します。

- 見つけ方: 2 つのプログラムの作り方と実行を Lean 4 で書き、節が 5 個以下のパターン 136,884 個（`a`・`b`・`.`・`^`・`$`・空・連接・`|`・グループ・各種の繰り返し）を、4 文字以下の `a`・`b` の列 31 個に使いました。モデルの結果は、実際の `Regex` とすべて一致しました。このうち 1,236 個で `find` と `captures` の要素 0 が食い違い、どれも空に一致できる本体の繰り返しを含みます。別の担当は、節が 4 個以下のパターン 4,176 個で実際の `Regex` を Rust の `regex` と比べ、264 個で `find` の違いを確かめました。原因だけを取り出したモデルは、[GD17-appendix-model.md](GD17-appendix-model.md) にあります。

## 進め方

1. A: `emit_bnfa` の `x{n,}`（1775〜1785 行）で、ループの前に置く本体を 1 つ減らし、ループの本体を最後の `x` として使います。`let mut cur = sp` を `let mut cur = loop_body` に、`let mut c = 0` を `let mut c = 1` に変えるだけです。`emit` と同じ形になり、状態は本体 1 つ分減ります。開始位置を探す逆向きのプログラム（`rev`）は、優先順位を使わないので、同じ変更で正しいままです。
2. B: 本体が空に一致できるときだけ、`x*` を `(x+)?` の形（`SPLIT x, out; L: x; SPLIT L, out`）にします。`emit` と `emit_bnfa` を同時に変えます。片方だけを変えると、`x*` でも `find` と `captures` が食い違います。
   - 本体が空に一致できるかを返す関数を足します。

   ```text
   private def rec nullable :: ref [i64] -> own i64 -> bool = \nodes id ->
       let kind = nodes[id]
       if kind == NODE_EMPTY || kind == NODE_ASSERT then true
       elif kind == NODE_GROUP then nullable nodes nodes[id + 2]
       elif kind == NODE_REPEAT then nodes[id + 2] == 0 || nullable nodes nodes[id + 1]
       elif kind == NODE_CONCAT || kind == NODE_ALTERNATE then
           // 連接はすべての子が、選択はどれか 1 つの子が、空に一致できるとき
           let any = kind == NODE_ALTERNATE
           let mut result = !any
           let mut index = 0
           while result != any && index < nodes[id + 1] do
               result = nullable nodes nodes[id + 6 + index]
               index = index + 1
           result
       else false
   ```

   - `emit`: `nullable tree a` のとき、最後の `put code after OP_JUMP pc 0` の代わりに、`put code after OP_SPLIT (if greedy then body else out) (if greedy then out else body)` を置きます。命令の数は同じなので、`repeat_size` は変えません。
   - `emit_bnfa`: `nullable nodes a` のとき、`sp` の代わりに、`sp` と同じ行き先（greedy なら `body`・`out_pc`）を持つ新しい `BOP_SPLIT` を返します。バイト NFA の状態は 1 つ増えます。
   - 空に一致できない本体には、今の形を残します。`emit` でいつも `(x+)?` にすると、`((?:a|b*?)+)` を `abb` に使った `captures` の要素 0 が、今の正しい (0, 2) から (0, 3) に変わります。内側のループへ外から入り直したときに、入口がすでに登録されていることが、結果に影響するからです（付録の `always_is_wrong`）。
3. 回帰テストを足します。
   - `tests/regex-cases.mjs` の `matchCases`: 期待値は V8 から計算されます。V8 はこれらのループを違う規則で扱う（空の繰り返しを失敗させる）ので、`js` に、繰り返しのない同じ意味のパターンを書きます。

   | パターン | 入力 | `js` |
   | --- | --- | --- |
   | `<(.*?)+>`、`<(.*?)*>`、`<(.*?){2,}>`（置換 `[${1}]`） | `<><b>` | `<([^\n]*?)>` |
   | `<(.*?)+>(?:z{600})?` | `<><b>` | `<([^\n]*?)>(?:z{600})?` |
   | `(\|a)+(ab\|)`（置換 `<${0},${2}>`） | `ab` | `()(ab\|)` |
   | `(\|a)+`、`(\|a)*`、`(a??)+`、`(a??)*`、`(a*?)*` | `aaa` | `()` |
   | `((?:a\|b*?)+)`、`((?:a\|b*?)*)` | `abb` | `(ab\|)` |

   - 同じ表の `(a*)*` の `captures` を `[[0, 0], [0, 0]]` に直し、`node tests/regex-cases.mjs --write` で `tests/regex-v8.mjs` と `tests/fixtures/regex/Cases.tz` を作り直します。`--write` は、Unicode 17.0 の Node（今のファイルを作った v20.19.6 など。`node -p process.versions.unicode` が `17.0`）でだけ動きます。
   - `tests/regex.rs` の `d27_hybrid_dfa_simd_bytes_api_and_fallbacks` のソースに、受け入れ条件の `differs` を使う `test` を 1 つ足し、結果の数の検査 `assert_eq!(report.results.len(), 5)` を 6 に変えます。native と wasm32 の `-O0`・`-O3` で実行されます。
4. 仕様は直した後の動作のとおりなので変えません。`tsuzuri-docs/docs/stdlib/text/regex.md` の「優先順位は Perl / RE2 / Rust `regex` と同じ」からは、「Perl」を消します。`(?:a|b??)+` を `aab` に使うと、Rust の `regex` と `Regex` は (0, 3)、Perl は (0, 2) を返します。

1 と 2 を当てた複製では、上の表のすべての値が正しくなりました。節が 5 個以下のパターン 46,356 個と、4 文字以下の `a`・`b` の列 31 個のすべての組で、`find` と `captures` の要素 0 が一致しました。Rust の `regex` とは、節が 4 個以下の 4,176 個すべてと、節が 5 個で欲張りの該当するループを持つパターンのうち 584 個で一致しました。該当するループのないパターンの結果は 1 つも変わりません。

このほかに、グループ・`^`・`$`・`\b`・`\B` を含む無作為なパターン 5,500 個を 28 個の文字列に使い、`find` と `captures` の要素 0 がすべて一致しました。このうち 2,834 個と、節が 5 個以下のパターンから選んだ 1,253 個を ripgrep と比べ、1 個を除いて、範囲も各グループの文字列も一致しました。残る 1 個は ripgrep の側の誤りです。ripgrep は、`(?:.a|)a` のように同じ文字で終わるパターンを `bbaa` に使うと、最も左の (1, 4) ではなく (2, 3) を返します（`Regex`・Perl・Python・Ruby は (1, 4)）。ripgrep を基準にして比べるときは、この形を除きます。

今の `tests/regex-cases.mjs` の 2,466 件で結果が変わるのは、`(a*)*` の `captures16` と `captures8` だけです。

## 受け入れ条件

- [x] 「現状」の `Main.tz` が、`tsuzuri run` の既定・`-O0`・`-O3`・`--backend fast` で、3 行とも `find (0, 2) captures [(0, 2), (1, 1)] replace_all [][b]` を出力する。
- [x] A の表のすべての行で、`find` と `captures` の要素 0 が「正しい範囲」になる。B の `(|a)*`・`(a??)*`・`(a*?)*`（入力 `aaa`）と `(^|,)*`（入力 `,,a`）が (0, 0) を返し、`(a*)*`（入力 `b`）の `captures` が `[(0, 0), (0, 0)]` を返す。
- [x] `<(.*?)+>(?:\b!)?` が `<><b>` と `<><b>é` で、`<(.*?)+>(?:z{200})?` と `<(.*?)+>(?:z{600})?` が `<><b>` で、どれも (0, 2) を返す。
- [x] 次のプログラムが `0 of 320` を出力する（今は `52 of 320`。A に加えて、B の修正を片方の関数だけに入れると `30 of 320` に、`emit` で空に一致できない本体にも入れると `20 of 320` になる。A だけを直しても `0 of 320` になるので、B は 2 つ目の条件で確かめる）。

```text
def differs :: ref string -> bool = \pattern ->
    let re = Result.get (Regex.compile pattern)
    let grouped = Result.get (Regex.compile (ref ("(" + strdup pattern + ")")))
    let mut result = false
    for text in ["", "a", "b", "aa", "ab", "ba", "bb", "aab", "abb"] do
        let whole = match Regex.captures (ref grouped) (ref text) with
                    | Maybe.Some groups -> groups[0]
                    | Maybe.None -> (-1, -1)
        if Maybe.or (-1, -1) (Regex.find (ref re) (ref text)) != whole then result = true
    result

def main :: unit -> i32 = \() ->
    let loops = ["*", "*?", "+", "+?", "?", "??", "{2,}", "{0,2}"]
    let mut count = 0
    let mut total = 0
    for body in ["a", "(?:)", "a|", "|a", "a|b*?"] do
        for inner in ref loops do
            for outer in ref loops do
                let pattern = "(?:(?:" + strdup (ref body) + ")" + strdup inner + ")" + strdup outer
                total += 1
                if differs (ref pattern) then count += 1
    do! IO.puts $"{count} of {total}"
    0
```

- [x] `((?:a|b*?)+)` を `abb` に使った `find` と `captures` の要素 0 が、今と同じ (0, 2) のままである。
- [x] `node tests/regex-cases.mjs`、`node tests/features.mjs target/debug/tsuzuri regex`、`cargo nextest run --locked --test suite_stdlib regex::` が通る。`tests/regex-cases.mjs` の既存の期待値で変わるのは、`(a*)*` の `captures` だけである。

## 実装と検証（2026-12-25）

- 実装した内容:
  - `std/Regex.tz`:
    - `nullable` ヘルパー関数を追加（`NODE_EMPTY` / `NODE_ASSERT` / `NODE_GROUP` / `NODE_REPEAT` / `NODE_CONCAT` / `NODE_ALTERNATE`）。
    - A: `emit_bnfa` の `x{n,}`（`maximum < 0 && bv != 0`）で、ループ本体を最後の 1 回として共用し（`let mut cur = loop_body`, `let mut c = 1`）、`emit` と同じ構造に揃えた。
    - B: `nullable` な本体に対する `x*`（`maximum < 0 && b == 0`）を、`emit` では末尾 `OP_JUMP` の代わりに `OP_SPLIT`、`emit_bnfa` では `sp` とは別の `exit_pc`（同じ分岐先を持つ `BOP_SPLIT`）をループ末尾の遷移先とする `(x+)?` 形に変更。非 nullable 本体は既存形を保持。
  - `tests/regex-cases.mjs`: `(a*)*` の期待値を `[[0, 0], [0, 0]]` に修正し、GD17 の 12 ケース（`js` 等価表現付き）を追加。
  - `tests/regex-v8.mjs`, `tests/fixtures/regex/Cases.tz`: `npx --yes --package=node@24 node tests/regex-cases.mjs --write`（Node v24.24.0, Unicode 17.0, ICU 78.3）で再生成（既存期待値の変更はなし、新規 12 ケース追加のみ）。
  - `tests/regex.rs`: `d27_hybrid_dfa_simd_bytes_api_and_fallbacks` に `differs_find_captures`（320 通り）と A/B 再現・表・境界・非回帰テストを追加し、`report.results.len()` を `5` から `6` に更新。
- 変更前再現（HEAD `77361eec`、macOS arm64）:
  - A: `<(.*?)+>` が `find (0, 5) captures [(0, 2), (1, 1)] replace_all []`、`<(.*?)*>` が `find (0, 5) captures [(0, 5), (1, 4)] replace_all [><b]`。
  - B: `52 of 320`。
- 変更後検証（macOS arm64、Node v26.15.1 / v24.24.0 Unicode 17.0）:
  - 再現 A・B（既定・`-O0`・`-O3`・`--backend fast`）: 全 4 条件で 3 行とも `find (0, 2) captures [(0, 2), (1, 1)] replace_all [][b]`、および `0 of 320`。
  - `cargo fmt --all -- --check`: 通過。
  - `cargo nextest run --locked --test suite_stdlib regex::`: 通過（`d27_hybrid_dfa_simd_bytes_api_and_fallbacks` 6 テスト × native/wasm32 `-O0`/`-O3`）。
  - `node tests/features.mjs target/debug/tsuzuri regex`: `regex: native/WASM at O0/O3 passed`、`features: 2658 cases passed`。
  - `npx --yes --package=node@24 node tests/regex-cases.mjs`: `the 2386 V8 expectations equal V8's with Unicode 17.0`、`regex cases: 2658 expectations`。
- `tsuzuri-docs` 同期: 要（`docs/stdlib/text/regex.md` の「優先順位は Perl / RE2 / Rust `regex` と同じ」から「Perl」を削除。`(?:a|b??)+` を `aab` に適用すると Rust `regex` と `Regex` は `(0, 3)`、Perl は `(0, 2)`）。
- 変更したファイル: `std/Regex.tz`, `tests/regex-cases.mjs`, `tests/regex-v8.mjs`, `tests/fixtures/regex/Cases.tz`, `tests/regex.rs`, `_features/_completed/GD17-regex-nullable-loop-priority.md`, `_features/_completed/GD17-appendix-model.md`。

## 対象外

- `captures` の Pike VM に、一致の終わりを渡すこと（PR89）。先に渡すと、今は正しい `captures` の値まで誤りになるので、このチケットの後に入れる。
- ECMAScript・Perl・Python と同じ規則にすること。仕様は Rust の `regex` と RE2 を基準にしている。
- 反復回数の上限のある繰り返し（`x{n,m}`・`x?`）。今の形で正しい。
