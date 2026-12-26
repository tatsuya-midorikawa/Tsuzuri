# GA78: コンパイル時評価（`src/const_machine.rs`）の `Utf8String.of_str` が孤立サロゲートを U+FFFD に置き換え、実行時にはトラップする呼び出しが `E1026` にならずに定数になる

| 項目 | 内容 |
| --- | --- |
| ID | GA78 |
| 分類 | 不具合（コンパイル時評価の結果が実行時と食い違う。報告されるはずの `E1026` が出ない） |
| 優先度 | P2（診断なしに、実行時には計算できない値が定数になる。ただし、孤立サロゲートを含む文字列を定数評価の `Utf8String.of_str` に渡す形に限られ、メモリ安全性には影響せず、不正な IR も生成されない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW19](../_perfs/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 関連 | [D26](_completed/D26-const-def-vec-string-and-static-automata.md)（`Utf8String.of_str` の定数評価を入れたチケット）, [D11](_completed/D11-const-evaluation.md)（`const def` を入れ、評価を実行時と同じ数値・トラップの意味にすると定めたチケット）, [GA57](_completed/GA57-const-evaluation-jump-in-while-condition-targets-the-while.md)（定数が実行時と違う値になる別の欠陥。修正済み）, [GA65](_completed/GA65-const-machine-fill-return-and-utf8-mask.md)（同じ `src/const_machine.rs` の別の欠陥） |
| 親 | [PW19](../_perfs/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（`docs/language.md` 1216・1220・3134 行目が定める動作に実装を合わせる修正。trap の表に `Utf8String.of_str` の行を足すが、規則は変えない） |
| 影響 | `const` の初期化式、またはそこから呼ばれる `const def` の中で、孤立サロゲートを含む `string`（`"\uDC00"` のエスケープを持つリテラル、`String.of_u16` の結果、それらを連結した文字列）を `Utf8String.of_str` に渡すプログラム |
| 主な影響ファイル | `src/const_machine.rs`（`Run::eval_vec_or_text_builtin` の `Utf8StringFromString` の腕）, `tests/const_eval.rs`, `docs/language/01-overview-and-declarations.md`, `tsuzuri-docs` の `docs/expressions/bindings-and-values.md` |
| 再現 | 「現状」を参照 |

## 現状

`Utf8String.of_str` は `const` の初期化式と `const def` の本体から呼べます（`docs/language.md` 1161・1212 行目、`src/const_rules.rs:218`）。定数評価器は `string` の値を UTF-16 コード単位の列（`StringLiteral::Utf16`）で持つので、孤立サロゲートを含む文字列も `Utf8String.of_str` の引数になります。

再現の共通事項は次のとおりです。

- コマンドの `tsuzuri` は HEAD `e01404da` の `target/debug/tsuzuri`（`tsuzuri 2026.12.22+stable.1`、macOS arm64）です。各プログラムを `Main.tz` だけを置いたディレクトリに保存し、そのディレクトリで実行しました。
- `tsuzuri run` は native だけを対象にする（`--target wasm32` は `E2000`）ので、wasm32 は `tsuzuri test Main.tz --target wasm32` で確認しました。

期待する動作の根拠は次の記述です。

- `docs/language.md` 1216 行目: 「同じ `const def` を実行時に呼んだ結果と、定数の値が一致することが契約です。」
- `docs/language.md` 1220 行目: 「実行時に trap する操作は、評価中はコンパイルエラー `E1026` になり、trap の種類がメッセージに入ります。」（1242 行目の表にも「評価中の trap、循環、資源上限の超過」が `E1026` の条件として書かれています）
- `docs/language.md` 3134 行目（`Utf8String.of_str` の行）: 「`ref string -> utf8string`。UTF-16 文字列を UTF-8 バイト列へエンコード。孤立サロゲートを含んでいた場合はトラップ」
- `docs/language.md` 3139 行目: 「UTF-8 へのエンコードやコンソール出力に伴う予期せぬデータ欠損やトラップを防ぐため、置換処理はプログラマが明示的に選択して適用します。」

1220 行目の直後にある trap の表（1222〜1233 行目）には `Utf8String.of_str` の行がありません。1220 行目の文は表の行に限定していないので、行がないのは表の記載漏れです。監査の仕様確認では、`docs/language.md`、`docs/architecture.md`、`spec/rules/*.md`、`_features/GUIDE.md`、D11 と D26 のチケットを検索し、定数評価で孤立サロゲートを U+FFFD に置き換えると定める記述がないことを確かめています。

### 欠陥 1: `Utf8StringFromString` の腕が UTF-16 のデコードエラーを U+FFFD に置き換える（`src/const_machine.rs:3820-3835`）

- `Run::eval_vec_or_text_builtin`（`src/const_machine.rs:3745`）の `Utf8StringFromString` の腕（`:3820-3835`。公開名は `src/check/builtins.rs:749` の `Utf8String.of_str`）は、引数のコード単位の列を次の式で UTF-8 の文字列にします（`:3827-3829`）。

  ```text
  let text: String = char::decode_utf16(units.iter().copied())
      .map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
      .collect();
  ```

- `char::decode_utf16` は、孤立サロゲート 1 個ごとに `Err` を返します。この式は `Err` を U+FFFD に替えるので、腕にエラーを返す経路がなく、評価が成功します。`src/const_machine.rs` で `char::REPLACEMENT_CHARACTER` を使うのは、この 1 行だけです。
- 実行時は `tz.utf8string.from_string` を呼びます（`src/llvm.rs:10306`）。`src/runtime/string_scalar.ll:1070` の定義は、デコードしたスカラー値が `0xD800`〜`0xDFFF` のとき `fail` へ分岐し（`:1083-1085`）、`fail` は `call void @llvm.trap()` です（`:1152-1153`）。同じ名前の定義は `src/runtime/string_v128.ll:1409`、`src/runtime/string_compact.ll:676`、`src/runtime/string_cpu_utf16.ll:5` にもあります。
- 同じ関数の `Utf8Char.of_u32_unchecked` の腕は、不正なスカラー値に `return Err(trapped(span, "invalid Unicode scalar value"));` を返します（`:3794-3796`）。`trapped`（`:364-370`）は `DiagnosticKind::ConstEvaluationTrapped`（`crates/tsuzuri-diagnostics/src/diagnostic_kinds.rs:759` で `E1026`）の診断を作り、メッセージは `const evaluation trapped: ` で始まります。`Utf8StringFromString` の腕は、この経路を使っていません。
- この腕は [D26](_completed/D26-const-def-vec-string-and-static-automata.md) のコミット `1b421fac` で入りました。D26 のチケットに孤立サロゲートの扱いは書かれていないので、以前動いていた機能が動かなくなったものではありません。`tests/const_eval.rs` で `Utf8String.of_str` を呼ぶのは 177 行目だけで、入力は整形式です。

再現 1（文字列リテラルを定数の初期化式へ直接渡す）:

```text
const ENCODED: utf8string = Utf8String.of_str (ref "A\uDC00B")
const LENGTH: i64 = Utf8String.len (ref ENCODED)

Debug.print LENGTH
Debug.print (Utf8String.len (ref (Utf8String.of_str (ref "A\uDC00B"))))
```

| コマンド | 結果 |
| --- | --- |
| `tsuzuri check Main.tz` | 診断なし、終了コード 0 |
| `tsuzuri run Main.tz -O0`（`-O3`、`-O0 --backend fast`、`-O` なしも同じ） | `5` の後に `trap: numeric runtime trap at ./Main.tz:5:34` と `E2005` を出力し、終了コード 1 |

定数 `ENCODED` の長さは `5`（`A` の 1 バイト、U+FFFD の 3 バイト、`B` の 1 バイト）になり、5 行目の同じ式は実行時にトラップします。期待する結果は、どのコマンドでも 1 行目の `Utf8String.of_str` の呼び出しを指す `E1026`（`const evaluation trapped: ...`）です。

再現 2（同じ `const def` を定数と実行時の両方から呼ぶ）:

```text
const def lone :: unit -> string
fn lone _ = String.of_u16 [0x41us, 0xDC00us, 0x42us]

const def encode :: unit -> [i8u]
fn encode _ =
    let s = lone ()
    Utf8String.to_bytes (Utf8String.of_str (ref s))

const BYTES: [i8u] = encode ()

Debug.print "constant:"
Debug.print BYTES
Debug.print "run time:"
Debug.print (encode ())
```

| コマンド | 結果 |
| --- | --- |
| `tsuzuri check Main.tz` | 診断なし、終了コード 0 |
| `tsuzuri run Main.tz -O0`（`-O3`、`-O0 --backend fast`、`-O` なしも同じ） | `constant:`、`[65, 239, 191, 189, 66]`、`run time:` の後に `trap: numeric runtime trap at ./Main.tz:7:25` と `E2005` を出力し、終了コード 1 |
| `tsuzuri build Main.tz -O0 -o exe`（`-O3` も同じ）の後に `./exe` | `constant:`、`[65, 239, 191, 189, 66]`、`run time:` を出力し、終了コード 133（SIGTRAP） |

期待する結果は、7 行目の `Utf8String.of_str` の呼び出しを指す `E1026` でコンパイルが止まることです。

再現 3（テストランナー。native と wasm32）:

```text
const def lone :: unit -> string
fn lone _ = String.of_u16 [0x41us, 0xDC00us, 0x42us]

const def encode :: unit -> [i8u]
fn encode _ =
    let s = lone ()
    Utf8String.to_bytes (Utf8String.of_str (ref s))

const BYTES: [i8u] = encode ()

test "the constant holds U+FFFD" = assert (BYTES == [0x41uy, 0xEFuy, 0xBFuy, 0xBDuy, 0x42uy])
test "the run-time call traps" = assert (encode () == BYTES)
```

| コマンド | 結果 |
| --- | --- |
| `tsuzuri test Main.tz`（`-O3` も同じ） | `ok 1 - Main the constant holds U+FFFD`、`not ok 2 - Main the run-time call traps`、`failure: trapped or terminated by signal`、`1 passed; 1 failed; 0 ignored` と `E2006` を出力し、終了コード 1 |
| `tsuzuri test Main.tz --target wasm32`（`-O3` も同じ） | 3 行目が `failure: trapped or exited with code 1` になるほかは native と同じ出力で、終了コード 1 |

1 番目のテストが通るので、定数は U+FFFD のバイト列を持っています。期待する結果は、どのコマンドでも `E1026` です。

孤立サロゲートの位置を替えた形でも、同じ結果になりました。次のプログラムの 3 行目の配列を替え、`tsuzuri run Main.tz -O0` と `tsuzuri run Main.tz -O3` を実行しました。どの配列でも、8 行目が表の値を出力した後に、9 行目の呼び出しが `trap: numeric runtime trap at ./Main.tz:4:25` と `E2005` で止まり、終了コード 1 で終わりました。

```text
const def encode :: unit -> [i8u]
fn encode _ =
    let s = String.of_u16 [0xD800us, 0x41us]
    Utf8String.to_bytes (Utf8String.of_str (ref s))

const BYTES: [i8u] = encode ()

Debug.print BYTES
Debug.print (encode ())
```

| 3 行目の配列 | 8 行目が出力する定数の値 |
| --- | --- |
| `[0xD800us, 0x41us]`（上位サロゲートの後に文字） | `[239, 191, 189, 65]` |
| `[0xD800us]`（上位サロゲートだけ） | `[239, 191, 189]` |
| `[0x41us, 0xDBFFus]`（末尾の上位サロゲート） | `[65, 239, 191, 189]` |
| `[0xDC00us, 0xD800us]`（順序が逆の対） | `[239, 191, 189, 239, 191, 189]` |
| `[0xD800us, 0xD83Dus, 0xDE00us]`（上位サロゲートの後に正しい対） | `[239, 191, 189, 240, 159, 152, 128]` |

`const def` を使わない形と、文字列の作り方を替えた形でも定数になりました。

- `const LONE: string = String.of_u16 [0xD800us]`、`const ENCODED: utf8string = Utf8String.of_str (ref LONE)`、`const LENGTH: i64 = Utf8String.len (ref ENCODED)` の 3 行の後に `Debug.print LENGTH` を置いたプログラムは、`check` が診断を出さず、`run` の `-O0` と `-O3` が `3` を出力しました。
- 再現 1 の 1〜4 行目のエスケープを `\u{DC00}` と書いたプログラムと、定数 `LONE`（`"A\uDC00B"`）をパイプライン `(ref LONE) |> Utf8String.of_str` で渡すプログラムは、`run -O0` で長さ `5` の定数になりました。
- 定数 `"\uD83D"` に `"A"` を `+` で連結した文字列を渡した形は、`run -O0` で長さ `4` の定数になりました。

次の形では、定数と実行時の結果が一致するか、`E1026` が報告されました。

- 再現 2 の `0xDC00us` を `0x43us` に替えると、定数も実行時も `[65, 67, 66]` でした（`run -O0`）。
- 再現 2 の孤立サロゲートを残し、`Utf8String.of_str` を `String.to_u16 s` と `String.is_well_formed (ref s)` に替えると、定数も実行時も `[65, 56320, 66]` と `false` でした（`run -O0`）。
- `const BAD: utf8char = Utf8Char.of_u32_unchecked (0xD800 as i32u)` は、`check` で `./Main.tz:1:23: error[E1026]: const evaluation trapped: invalid Unicode scalar value` になりました。
- 次の対照のプログラムは、`run` の `-O0` と `-O3` で `[65, 239, 191, 189, 66]` を 2 行、`[240, 159, 152, 128]` を 2 行出力し、終了コード 0 で終わりました。`String.to_well_formed` で置き換えてから渡す形と、正しいサロゲートの対です。

```text
const def fixed :: unit -> [i8u]
fn fixed _ =
    let s = String.to_well_formed (String.of_u16 [0x41us, 0xDC00us, 0x42us])
    Utf8String.to_bytes (Utf8String.of_str (ref s))

const def paired :: unit -> [i8u]
fn paired _ =
    let s = String.of_u16 [0xD83Dus, 0xDE00us]
    Utf8String.to_bytes (Utf8String.of_str (ref s))

const FIXED: [i8u] = fixed ()
const PAIRED: [i8u] = paired ()

Debug.print FIXED
Debug.print (fixed ())
Debug.print PAIRED
Debug.print (paired ())
```

この欠陥は、コード生成より前の定数評価で起きます。実行した範囲（再現ごとの表のコマンド）では、最適化レベル、バックエンド、ターゲットを替えても同じ値の定数になりました。

### 形式モデルでの反例

モデル（`ConstEval.lean` と `ConstEvalF.fst` の Part 3）は、実行時の動作 `specOfStr`（F* は `spec_of_str`。孤立サロゲートがあれば、トラップを表す `none` を返す）と、`src/const_machine.rs:3827-3829` を写した `implOfStr`（F* は `impl_of_str`）を比べます。次の定理は、実装がトラップを返さないことと、孤立サロゲートを含む入力では 2 つの結果が違うことを述べます。

```text
theorem cex_of_str_lone_low :
    implOfStr [0x41, 0xDC00, 0x42] = some [0x41, 0xEF, 0xBF, 0xBD, 0x42] ∧
    specOfStr [0x41, 0xDC00, 0x42] = none
theorem impl_never_traps (units : List Nat) : implOfStr units ≠ none
theorem spec_traps_iff_unpaired (items : List (Option Nat)) :
    specEncode items = none ↔ none ∈ items
```

```text
let every_ill_formed_input_is_a_counterexample (s:list u16)
  : Lemma (requires not (well_formed s)) (ensures spec_of_str s == None /\ Some (impl_of_str s) =!= spec_of_str s)
let cex_lone_low ()
  : Lemma (spec_of_str [0x41; 0xDC00; 0x42] == None /\
           impl_of_str [0x41; 0xDC00; 0x42] == [0x41; 0xEF; 0xBF; 0xBD; 0x42])
```

Lean の `of_str_refines_on_well_formed` と F* の `impl_refines_spec_on_well_formed` は、孤立サロゲートを含まない入力では定数が実行時の結果と一致することを、入力の長さによらず証明しています。Lean の `of_str_bounded_characterisation` は、境界のコード単位 12 個で作る長さ 4 以下の 22,621 語を全数検査し、2 つの結果が違う語と孤立サロゲートを含む語が一致することを確かめています。

## 進め方

1. **`Utf8StringFromString` の腕で、最初のデコードエラーに `E1026` を返します（`src/const_machine.rs:3827-3829`）**
   - `.map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER)).collect()` を、次のループに替えます。`span` は `eval_vec_or_text_builtin` の先頭で `template.span` から取っている、呼び出しの位置です（`:3752`）。

   ```text
   let mut text = String::with_capacity(units.len());
   for item in char::decode_utf16(units.iter().copied()) {
       match item {
           Ok(ch) => text.push(ch),
           Err(_) => return Err(trapped(span, "unpaired surrogate in Utf8String.of_str")),
       }
   }
   ```

   - 診断のメッセージは `const evaluation trapped: unpaired surrogate in Utf8String.of_str` になります。
   - `self.charge(1 + text.len(), span)?`（`:3830`）は、デコードが成功した後に今のまま呼びます。
   - 実行時の `tz.utf8string.from_string` は変えません。
2. **ほかの文字列の腕を点検します**
   - `eval_vec_or_text_builtin` の腕に、実行時にトラップする入力を別の値に置き換える腕がほかにないことを確かめます。
   - `String.to_well_formed` の腕（`:3846-3866`）、`Utf8String.from_slice_lossy`、`String.from_utf8_lossy` は、置き換えると文書に書かれた関数です。監査の差分テストでは実行時と一致したので、変えません。
3. **回帰テストを `tests/const_eval.rs`（`suite_frontend` の `const_eval` モジュール）に足します**
   - `E1026` のテスト: `const_eval_rejects_vec_escape_limits_traps_and_invalid_borrows`（`:695`）の 3 番目の組（`:721-745`。`analyze_with_edition` の結果が `E1026` で、メッセージが期待の文字列を含むことを確かめる）に、次の入力を足します。期待の文字列は `unpaired surrogate` です。
     - 再現 1 の 1 行目（リテラルを初期化式へ直接渡す形）
     - 再現 2 の 2 つの `const def` と `const BYTES`（`[0x41us, 0xDC00us, 0x42us]`）
     - コード単位の列が `[0xD800us]`、`[0xD800us, 0x41us]`、`[0x41us, 0xDBFFus]`、`[0xDC00us, 0xD800us]`、`[0xD800us, 0xD83Dus, 0xDE00us]` の形
     - パイプラインの形 `(ref LONE) |> Utf8String.of_str`
   - 値のテスト（新しいテスト関数）: 対照のプログラムの `FIXED` が `[0x41uy, 0xEFuy, 0xBFuy, 0xBDuy, 0x42uy]`、`PAIRED` が `[0xF0uy, 0x9Fuy, 0x98uy, 0x80uy]` になることを確かめます。既存の `string_and_utf8string_scanning_in_const_and_const_def`（`:145`）と同じく、要素を 1 つの整数にまとめて `entry_int`（`:21`）で読みます。
   - 定数から呼ばれない `const def` のテスト: 再現 2 から 9〜12 行目（`const BYTES` と定数の表示）を除いたプログラム（`const def` を実行時にだけ呼ぶ）が、`analyze_with_edition` でエラーにならないことを確かめます。コンパイラが `const def` を評価するのは、`const` の初期化式から呼ばれた場合だけです（`docs/language.md` 1218 行目）。
   - 実行時のトラップは、`tests/strings.mjs` の既存のケース（`:510`。`Utf8String.of_str` に `"\uDC00\uD800"` を渡すと `-O0` と `-O3` で 0 以外の終了コードになる）が確かめています。テストは足しません。
4. **文書を更新します**
   - `docs/language/01-overview-and-declarations.md` の trap の表（1222〜1233 行目）で、`Utf8Char.of_u32_unchecked` の行（1232 行目）の後に次の行を足し、`node scripts/gen-docs.mjs` で `docs/language.md` を作り直します。

   ```text
   | `Utf8String.of_str` の引数が孤立サロゲートを含む | `const evaluation trapped: unpaired surrogate in Utf8String.of_str` |
   ```

   - `tsuzuri-docs` の `docs/expressions/bindings-and-values.md` の表（326〜337 行目）にも同じ内容の行を足し、`TSUZURI_BIN=<tsuzuri のパス> TSUZURI_REPO=<tsuzuri-lang のパス> node scripts/check-docs.mjs docs/expressions/bindings-and-values.md` で確かめます。
   - `tsuzuri-docs` の `docs/stdlib/text/utf8string.md` 207 行目と `docs/syntax/strings.md` 170 行目は、孤立サロゲートでトラップすると書いているので変えません。
5. **T2 の検証を実行します**（`AGENTS.md` の Verification）。

## 受け入れ条件

- [ ] 再現 1 と再現 2 のプログラムで、`tsuzuri check Main.tz` が `E1026`（メッセージは `const evaluation trapped: unpaired surrogate in Utf8String.of_str`）を報告し、終了コード 1 で終わります。
- [ ] 再現 1 と再現 2 のプログラムで、`tsuzuri run Main.tz -O0` と `tsuzuri run Main.tz -O3` が同じ `E1026` でコンパイルを止め、`5` と `[65, 239, 191, 189, 66]` を出力しません。
- [ ] 再現 3 のプログラムで、`tsuzuri test Main.tz` と `tsuzuri test Main.tz --target wasm32` が `E1026` を報告します。
- [ ] 孤立サロゲートの位置を替えるプログラムで、3 行目を表の 5 つの配列のどれにしても、`tsuzuri check Main.tz` が `E1026` を報告します。
- [ ] 再現 2 から 9〜12 行目を除いたプログラムで、`tsuzuri check Main.tz` が診断を出さず、`tsuzuri run Main.tz -O0` と `tsuzuri run Main.tz -O3` が `run time:` の後に実行時のトラップ（`E2005`、終了コード 1）で終わります。
- [ ] 対照のプログラムで、`tsuzuri run Main.tz -O0` と `tsuzuri run Main.tz -O3` が `[65, 239, 191, 189, 66]` を 2 行、`[240, 159, 152, 128]` を 2 行出力し、終了コード 0 で終わります。
- [x] `tests/const_eval.rs` に「進め方」3 のテストがあり、`cargo nextest run --locked --test suite_frontend const_eval` が通ります。
- [ ] `docs/language.md` の trap の表に `Utf8String.of_str` の行があり、`node scripts/gen-docs.mjs --check` と `node scripts/check-cli-docs.mjs` が通ります。（分冊 `docs/language/01-overview-and-declarations.md` を更新済み。`docs/language.md` の再生成・`--check` は統合ブランチで実行）
- [ ] `node tests/strings.mjs target/debug/tsuzuri` と `cargo nextest run --locked --workspace` が通ります。（Lane 制約により T0/T1 対象テストのみ実行。全体検証は統合ブランチ・CI で実行）

## 対象外

- 実行時の `Utf8String.of_str`（`tz.utf8string.from_string`）は変えません。孤立サロゲートのトラップが `trap: numeric runtime trap` と表示されることも変えません。
- `Vec` を持つローカルを `match`・`if let`・`for` で調べた後の使用と、`Vec` を持つ値のフィールド・要素への代入を、定数評価が誤って `E1026` で拒否する欠陥は、[GA79](GA79-const-eval-vec-holding-locals-false-e1026.md) で扱います。
- 利用者向けリファレンスが定数から呼べると書いている `find_from`・`rfind`・`try_from_utf8_slice` をコンパイラが拒否する不一致は、[GA88](GA88-docs-mismatches-range-flags-generics-example-const-callable.md) で扱います。
- `Task::Fill` が `return` の境界を積まない欠陥と、`Utf8StringValidateDetail` の負値のマスクは、[GA65](_completed/GA65-const-machine-fill-return-and-utf8-mask.md) で扱います。
- `src/const_machine.rs` の `trapped` が作るメッセージのうち、trap の表にないもの（`string length exceeds limit`、`invalid UTF-8 bytes` など）を表に足すことは扱いません。

## 追加の調査結果（2026-12-23）

### 普通の文字列を `String.sub` で切っても起きる

孤立サロゲートを直接書かなくても、絵文字の 2 つのコード単位の間で文字列を切ると起きます。HEAD `53d32133`（`2026.12.22+stable.1`、macOS arm64）で確かめました。

```text
// 題名の先頭の count 単位（UTF-16）を UTF-8 にする
const def head :: own string -> i64 -> utf8string = \title count ->
    match String.sub 0 count title with
    | Some part -> Utf8String.of_str part
    | None -> u8""

const HEAD: utf8string = head "ab😀cd" 3

def main :: unit -> i32 = \() ->
    let constant = HEAD
    do! IO.puts $"constant: {constant} ({constant.length} bytes)"
    let live = head "ab😀cd" 3
    do! IO.puts $"call: {live} ({live.length} bytes)"
    0
```

`tsuzuri check` は受理します。`tsuzuri run` は、定数を `ab` と U+FFFD の 5 バイトとして表示した後、実行時の呼び出しで `trap: numeric runtime trap at ./Main.tz:4:20` になります。

### 修正の試行と、ほかの文字列関数

デコードエラーを `trapped` で返す修正をソースの複製に当てると、`suite_stdlib`（380 件）と `suite_frontend`（635 件）が通りました。
「進め方」2 の点検の材料として、文字列の関数を使う 5,269 個の定数を、同じ関数の実行時の呼び出しと比べました（native の `-O0`・`-O3`、`--backend fast`、wasm32 の `-O0`・`-O3`）。違いは、`Utf8String.of_str` に孤立サロゲートを渡したときだけでした。

### 追加する受け入れ条件

- [x] 上のプログラムの `tsuzuri check` が、`Utf8String.of_str` の位置（4:20）で `E1026` になる。（`tests/const_eval.rs` の `const_eval_rejects_vec_escape_limits_traps_and_invalid_borrows` で確認済み）

## 実装と検証（2026-12-26）

- 実装:
  - `src/const_machine.rs` の `Run::eval_vec_or_text_builtin` の `Utf8StringFromString` の腕で、`char::decode_utf16` が `Err(_)` を返した時点で `Err(trapped(span, "unpaired surrogate in Utf8String.of_str"))`（`E1026`）を返すように変更。
  - `eval_vec_or_text_builtin` のほかの文字列腕を点検し、`String.to_well_formed`・`Utf8String.from_slice_lossy`・`String.from_utf8_lossy` 以外に実行時トラップ入力を置換する腕がないことを確認。
  - `tests/const_eval.rs` に孤立サロゲート（直接リテラル、`const def`、`[0xD800us]` 等の 5 配列、パイプライン、`String.sub` によるサロゲート分割）の `E1026` テスト、整形式・置換後の値テスト（`utf8string_of_str_accepts_well_formed_and_repaired_surrogates`）、実行時専用 `const def` が拒否されないテスト（`utf8string_of_str_lone_surrogate_allowed_when_runtime_only`）を追加。
  - `docs/language/01-overview-and-declarations.md` の trap 表に `Utf8String.of_str` の行を追加。`docs/language.md` の再生成は batch-train 統合時に実施。
- 検証:
  - `cargo fmt --all -- --check`: 通過
  - `cargo clippy --locked --workspace --lib --bins -- -D warnings`: 通過
  - `cargo nextest run --locked --test suite_frontend -E 'test(const_eval::)'`: 12 passed, 634 skipped（0 failed）
  - 備考: `target/debug/tsuzuri` の再ビルドを伴う CLI 手動実行、`node tests/strings.mjs`、`node scripts/gen-docs.mjs`、`cargo nextest run --workspace` は Lane 方針により統合・CI へ委譲。
- `tsuzuri-docs` 同期対象: `docs/expressions/bindings-and-values.md` の trap 表に `Utf8String.of_str` の行を追加。
- 変更ファイル: `src/const_machine.rs`, `tests/const_eval.rs`, `docs/language/01-overview-and-declarations.md`, `_features/_completed/GA78-const-utf8string-of-str-lone-surrogate.md`
