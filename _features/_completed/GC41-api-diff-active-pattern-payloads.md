# GC41: `api-diff --effective` が、アクティブパターンのケースのペイロードの変更を報告せず、型検査の後にだけ現れる変更は前後が同じ文で報告する

| 項目 | 内容 |
| --- | --- |
| ID | GC41 |
| 分類 | 不具合（A: 互換性の検査の抜け。B: 報告の文） |
| 優先度 | P2（A: 利用者のプログラムがコンパイルできなくなる変更で、`api-diff --effective` が `0 breaking` と終了コード 0 を返す。起きるのは、ケースが 2 つ以上のアクティブパターンだけ。B は P3 相当で、変更の数と終了コードは正しい） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 関連 | G19・A19 |
| 親 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 状態 | done |
| 起票 | 2026-12-23（A は Lean 4 のモデルと実際のコンパイラの比較で見つけ、別の担当が最初から再現して確かめた。B は A を確かめる途中で見つけた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（仕様が `--effective` に約束する比較を実装し、報告の文を直す。行の形と `--json` のキーは変えない） |
| 影響 | `tsuzuri api-diff --effective`。生成コードには影響しない |
| 主な影響ファイル | `src/api_diff.rs`（`add_items`、`compare_items`、`compare_members`）, `tests/api_diff.rs`, `docs/language/01-overview-and-declarations.md`, `docs/architecture/02-build-cache-and-platform.md`, `docs/stability.md` |
| 再現 | 「現状」を参照 |

## 現状

### A. アクティブパターンのペイロードの変更が報告されない

- 再現プログラム: `old/` と `new/` は、同じライブラリの 2 つの版です。`app/` は、それを使うプログラムです。

```text
# old/Tsuzuri.toml（new/Tsuzuri.toml は version だけが "1.1.0"）
[package]
name = "lib"
version = "1.0.0"
namespace = "Lib"

// old/A.tz
namespace Lib

def (|Even|Odd|) :: i64 -> 'T = \n ->
    if n % 2 == 0 then Even (n / 2) else Odd

// new/A.tz: `Even` のペイロードが i64 から string に変わる
namespace Lib

def (|Even|Odd|) :: i64 -> 'T = \n ->
    if n % 2 == 0 then Even "half" else Odd

# app/Tsuzuri.toml
[package]
name = "app"
version = "0.1.0"
namespace = "App"

[dependencies]
lib = { path = "../old" }

// app/Main.tz
namespace App

using Lib

def half :: i64 -> i64 = \n ->
    match n with
    | Even h -> h + 1
    | _ -> 0

def main :: unit -> i32 = \() ->
    do! IO.puts $"{half 10}"
    0
```

- 実際の結果: `tsuzuri check app` は受理されます。依存を `../new` に変えると、`Main.tz:7:17: error[E1003]: expected i64, found string` になります。それでも `api-diff` は変更を報告しません。

```text
$ tsuzuri api-diff --effective old new
summary: 0 breaking, 0 non-breaking
$ echo $?
0
```

`Even` がペイロードを失う変更と、ペイロードが `Even` から `Odd` へ移る変更でも `0 breaking` になり、`app` は `E1006` になります。
同じ変更を `union Parity = Even of i64 | Odd` で書くと、``breaking: changed case Lib::A.Parity.Even: `Even of i64` => `Even of string` `` と終了コード 1 になります。

- 期待する結果と根拠: `--effective` は breaking な変更を 1 件報告し、終了コード 1 を返すはずです。
  - `docs/language/01-overview-and-declarations.md` の「公開 API の差分（api-diff）」: 「breaking は、公開宣言の削除、シグネチャ（型、制約、region、型パラメーター、`export`）の変更、（中略）union の case の追加・削除・変更・並べ替え（網羅的な `match` が壊れる）」と「`--effective` は `doc` と同じ依存の読み込みで両方を型検査し、alias 解決後の型、（中略）を比べます。」
  - `docs/language/05-control-and-expressions.md` の「アクティブパターン」は、`'T` を認識関数専用の暗黙の直和型を表す型変数と定めています。ペイロードの型は、そのケースの型です。

  既定のモードが報告しないのは、仕様どおりです。同じ節に「型検査はせず」「`test`、`bench`、本体、トップレベルの式は見ません」とあり、ペイロードの型は本体を型検査しないと決まりません。

- 原因（行番号は HEAD `53d32133` のもの）: `src/api_diff.rs` の `add_items` は、ケースが 2 つ以上のパターンの結果の型を、型変数 `'T`（`implicit`、1658〜1664 行）に置き換えます。`--effective` では、型検査で決まった結果の型が `signature.result` にありますが、`implicit.as_ref().unwrap_or(result)` がそれを捨てるので、比較用の `header` に入りません。

- 見つけ方: ペイロードの違う 8 種類のパターンと 8 種類の利用側のプログラムを組み合わせました。順序付きの 56 組のうち 32 組で利用側が壊れ、`api-diff` は 1 組も報告しませんでした。部分パターン（`(|Pos|_|)`）とケースが 1 つのパターンは、結果の型を書くので、正しく報告されます。原因は上のコードだけで説明できるので、モデルは付けません。

### B. 前後が同じ文で報告される

- 再現プログラム: レコードに `string` のフィールドを足すと、`Ticket` が `Copy` でなくなり、`label` の引数は値渡しから共有借用に変わります。

```text
// old/Tickets.tz（Tsuzuri.toml は name = "desk"、namespace = "Desk"、version = "1.0.0"）
namespace Desk

record Ticket { number: i64 }

def label :: Ticket -> i64 = \ticket -> ticket.number

// new/Tickets.tz（version = "2.0.0"）
namespace Desk

record Ticket { number: i64, owner: string }

def label :: Ticket -> i64 = \ticket -> ticket.number
```

- 実際の結果: 2 行目は、何が変わったかを示しません。`--json` でも `old` と `new` が同じ文で、`note` は `null` です。

```text
$ tsuzuri api-diff --effective old new
breaking: added field Desk::Tickets.Ticket.owner: `owner: string` (constructions of the record without it stop compiling)
breaking: changed def Desk::Tickets.label: `def label :: Ticket -> i64` => `def label :: Ticket -> i64`
summary: 2 breaking, 0 non-breaking
```

- 同じ原因のほかの形: どれも、前後が同じ文の `breaking: changed …` になります。

| 変更 | 報告される文（前後とも） |
| --- | --- |
| 本体が `==` を使うようになり、`Eq<'a>` の要求が増える（`\x y -> true` から `\x y -> deref x == deref y`） | `def same :: ref 'a -> ref 'a -> bool` |
| 公開の `type Id = i64` が `i32` に変わる（`record User { id: Id }`） | `id: Id` |
| 本体が、型変数の値を `pure def` に渡すようになる（`\x -> x` から `\x -> same x`。`same` は `private pure def`） | `def twice :: own 'a -> 'a` |

- 期待する結果: 仕様に、この文についての規定はありません。変更の行は、何が変わったかを読み手に示すためのものなので、前後の違いが読める文にします。

- 原因: 比較には解決済みのシグネチャ（`Item::header`、`Member::text`）を使い、報告には書かれたままの形（`shown`）を使います（`api_with_resolution` の 2532〜2542 行と、`Item::text`）。`compare_items` と `compare_members` には、書かれた形が同じ場合の処理がありません。表の 3 つ目は `Item::contract`（特殊化の証明義務）だけの違いで、`header` も同じです【推定】。

## 進め方

1. A: `add_items` の比較用の形（`effective` が `Some` のとき）で、`implicit` の代わりに、ケースとペイロードの組を宣言の順に並べた型を `function_text` に渡します。
   - ケースごとに、ペイロードがあれば `(Even * i64)`（ケース名の `Named` とペイロードの型の `Tuple`）、なければ `Odd`（`Named`）を作り、全体を `TypeExprKind::Tuple` にします。`Even<i64>`（`Apply`）にはしません。`Renaming` は `Apply` の引数が名前だけの型のときに `length_argument`（874〜891 行）で処理し、`public_name` を通さないので、ペイロードが依存パッケージの型のとき、そのパッケージの版の違いが比較に入りません。
   - `signature.result` の型引数は、ペイロードのあるケースの分だけが並びます（`src/parse_control.rs` の 126〜150 行）。型引数の列だけを比べると、ペイロードが `Even` から `Odd` へ移る変更を見落とします。どのケースのものかは、`declaration.result` の型引数の名前 `$active_payload<ケースの番号>` から決めます。
   - 引数と同じ `function_text` の呼び出しに入れると、ペイロードの中の型変数にも、引数と共通の番号が付きます。
   - 既定のモード、表示用の形、`item.callbacks` の計算は、今の `'T` のままにします。
2. B: `compare_items` で `old.text()` と `new.text()` が同じなら、`shown` の代わりに `header` を使った文を `old` と `new` に入れます。`compare_members` の `was.shown` と `now.shown` も、同じなら `text` を使います。`label` は ``… Ticket -> i64` => `… ref … Ticket -> i64`` のように、A は `((Even * i64) * Odd)` と `((Even * string) * Odd)` のように読めるようになります【推定】。
   その文も同じとき（`contract` だけの違い）は、`note` がほかの理由で決まっていなければ、「region の対応か、純粋性の証明義務が変わった」ことを英語で `note` に書きます。
3. `tests/api_diff.rs` に、受け入れ条件の A と B のテストを `compare_mode(…, true)` と `report_mode(…, true)` で足します。
4. 仕様の「公開 API の差分（api-diff）」に、アクティブパターンのペイロードは `--effective` だけが比べることと、書かれた形が同じ変更は解決後の形で示すことを書きます。`docs/stability.md` の「公開 API の差分」と、報告の形を説明する `docs/architecture/02-build-cache-and-platform.md` の `tsuzuri api-diff` の段落も合わせ、`node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs` の `api-diff` の説明も直します。

## 受け入れ条件

- [x] A の `tsuzuri api-diff --effective old new` が、`(|Even|Odd|)` の breaking な変更を 1 件だけ報告し、終了コード 1 を返す。`old` と `new` の文は異なり、`i64` と `string` を含む。
- [x] `Even` がペイロードを失う変更、得る変更、`i64` のペイロードが `Even` から `Odd` へ移る変更が、それぞれ breaking な変更 1 件になる。
- [x] 本体だけが変わり、どのケースのペイロードの型も同じ 2 つの版は `0 breaking` のままである。`(|L|R|) :: bool -> own 'a -> own 'b -> 'T` の型変数の改名も変更にならず、`L` と `R` のペイロードの型 `'a` と `'b` の入れ替えは breaking になる。
- [x] A の変更を既定のモードで比べた結果は、今と同じ `0 breaking` である。
- [x] B の `label` と、表の上の 2 つの変更で、`old` と `new` の文が異なる。表の 3 つ目では `note` が `null` でない。変更の件数と終了コードは、どれも今と同じである。
- [x] `tests/api_diff.rs` の既存のテストがすべて通る。

## 対象外

- `tsuzuri kg impact` も A の変更を報告しない。知識グラフを比べる別の実装（`src/kg/impact.rs`）なので、ここでは直さない。
- 既定のモードでペイロードを推測すること。本体の型検査が要る。

## 実装と検証（2026-12-26）

- 実装した内容:
  1. `src/api_diff.rs`: `active_pattern_result` を追加し、`--effective` でケースが 2 つ以上のアクティブパターンの結果型を `$active_payload<番号>` と解決後の引数から `(Case * Payload)` / `Case` の `Tuple` として比較用 `header` に渡すようにしました（合成ノードには `Span::default()` を付け、`Renaming::ty` が `resolved.annotations` で `'T` に戻さないようにしました）。
  2. `src/api_diff.rs`: `Item::text_with` を追加し、`compare_items`（`old.text() == new.text()` のとき `header` を表示）と `compare_members`（`was.shown == now.shown` のとき `text` を表示）で解決後の形を報告するようにしました。それでも前後が同じで `contract` だけが異なる場合は `note` に `"region correspondence or purity proof obligation changed"` を設定します。
  3. `docs/language/01-overview-and-declarations.md`、`docs/stability.md`、`docs/architecture/02-build-cache-and-platform.md` を更新しました。
  4. `tests/api_diff.rs`: `effective_diff_reports_active_pattern_payload_changes`（CLI 終了コード 1 を含む）と `effective_diff_shows_resolved_text_when_written_forms_match` を追加しました。
- 実行したコマンドと結果:
  - `cargo fmt --all -- --check`: 成功
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: 成功
  - `node scripts/slot.mjs -- cargo nextest run --locked --test suite_tooling api_diff::`: 成功（60 tests）
- チケットから外れた判断: バッチトレインの制約により `node scripts/gen-docs.mjs`（`docs/language.md`・`docs/architecture.md` の再生成）および `../tsuzuri-docs` の更新は統合段階に繰り延べました。
- 更新した文書のページ: `docs/language/01-overview-and-declarations.md`, `docs/stability.md`, `docs/architecture/02-build-cache-and-platform.md`（`tsuzuri-docs` の `api-diff` ページは同期対象）。
- 変更したファイルの一覧: `src/api_diff.rs`, `tests/api_diff.rs`, `docs/language/01-overview-and-declarations.md`, `docs/stability.md`, `docs/architecture/02-build-cache-and-platform.md`, `_features/_completed/GC41-api-diff-active-pattern-payloads.md`
