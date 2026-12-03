# E21: 自分の共用体と同じ名前のモジュールがサブディレクトリにあると、無修飾の `Union.Case` が自分の共用体のケースに戻らない

| 項目 | 内容 |
| --- | --- |
| ID | E21 |
| 優先度 | P3（自分のモジュールに宣言した共用体と同じ名前のモジュールが、`using` などで見えるサブディレクトリにあるときだけ。同じ名前のモジュールがルートにあれば通るので、置き場所で受け付けが変わる） |
| 規模 | S（`src/check/names_lookup.rs` の `Names::case_path` の末尾の分岐、回帰テスト） |
| 依存 | E20（done） |
| 後続 | – |
| 状態 | done（2026-12-03） |
| 起票 | 2026-11-22（E20 の PR のレビューで見つかった、E20 より前からある振る舞い。`main` の `fe5c68bf` と E20 のブランチの両方で再現） |
| 承認 | 不要（モジュールの置き場所で名前の解決が変わらないようにする直し） |
| 改善する劣位 | 不具合: 自分の `union Tools` のケース `Tools.Hammer` が、同じ名前のモジュール `Tools` がルートにあれば自分の共用体のケースになり、サブディレクトリ（`Lib/Tools.tz`、`using Lib`）にあると `E1002: module 'Tools' has no function or union case 'Hammer'` になる |
| 手本にする既存実装 | `Names::case_path` の最後の分岐（ルートのモジュールにケースがないとき、無修飾なら自分の同名の共用体へ戻る。E20 で無修飾だけにした） |
| 主な影響ファイル | `src/check/names_lookup.rs`, `tests/modules.rs`, `docs/language.md`, `docs/architecture.md` |

## 観測

`Tsuzuri.toml` の `namespace = "App"` のプロジェクトで、`Lib/Tools.tz`（`namespace Lib`、関数 `helper` だけ）と、次の `Main.tz`:

```text
namespace App
using Lib

union Tools = Hammer | Saw

def main :: unit -> i32 = \() ->
    let a = Tools.Hammer
    let x = match a with
        | Tools.Hammer -> 1
        | Tools.Saw -> 2
    do! IO.writeln $"{x + Tools.helper ()}"
    0
```

`tsuzuri check` は `7:19: error[E1002]: module 'Tools' has no function or union case 'Hammer'` を出す。`Tools.tz` をルートに置いて `using Lib` を消すと通り、`2` を出す。

原因: ルートのモジュールのキー（`Tools`）には `.` がないので `case_path` の最後の分岐が自分の共用体へ戻るが、サブディレクトリのモジュールのキー（`Lib.Tools`）は `Module.Union.Case` の分岐に入り、`union_case(requester, "Lib", "Tools", …)` が `None` を返して終わる。

### 着手時の再現と補足（2026-12-03、`main` の `28a40cb6`）

- 上のプログラムは `28a40cb6` でも同じ `E1002` で再現した。`case_path` は `src/check/names_lookup.rs` に移っている（起票時は `src/check.rs`）。
- 条件は「サブディレクトリ」より広い。モジュールのキーが `.` を含むとき（`lib::module_identity`）に起きるので、ルート直下のファイルが既定の名前空間の外を `namespace` で宣言した場合も同じ（`tests/modules.rs` の `analyze_modules` で、`Tools.tz` と `Main.tz` がどちらも `namespace App` を宣言した構成）。
- `.` を含むキーの分岐には、もう 1 つ食い違いがあった。裸の `Tools.Hammer` のキー `Lib.Tools` を「モジュール `Lib` の共用体 `Tools`」としても読むので、ルートに `Lib.tz`（`union Tools = Hammer | Nail`）と `Lib/Tools.tz` の両方があると、`Tools.Hammer` が、書いていないモジュール `Lib` の共用体のケースに解決していた（`expected i64, found Lib.Tools`）。言語仕様（`Module.Case` はそのモジュールのケースを指す）と合わない（D1）。
- ルートでも、自分の `union Tools` の隣のモジュール `Tools` のアクティブパターンは、裸の `Tools.Even` では届かなかった（`union 'Main.Tools' has no case 'Even'`。名前空間を付けた `App::Tools.Even` は通る）。サブディレクトリでは `case_path` が `None` を返していたので通っていた。ルートに合わせるだけでは、通っていたプログラムが `E1002` になる（D2）。

## 進め方

1. `case_path` で、モジュールのケースが見つからなかった後、書いた名前が無修飾（`.` が 1 つで `:` がなく、書いた頭がモジュールのキーの最後の部分と同じ）かどうかを、キーの形（`.` の有無）より先に判定する。無修飾で、自分のモジュールに同名の共用体があれば自分の共用体のケースへ戻り、なければ `None` を返す（D1。起票時の案は「`Module.Union.Case` の分岐で `union_case` が `None` を返したときに戻る」だった）。
2. 回帰テスト: 観測のプログラムが通り、ルートに置いたときと同じ結果になること。`Lib::Tools.Hammer` のように名前空間を付けた書き方は戻らないこと（E20 の規則）。

## 受け入れ条件

- [x] 観測のプログラムが通り、`tsuzuri run` が `2` を出す。
- [x] ルートに置いたときの振る舞いと、名前空間を付けた書き方の振る舞い（E20）が変わらない。

## 決定事項

- **D1（委任による決定、2026-12-03）無修飾の名前はキーの先頭部分をモジュールとして読まない**: 決定: 無修飾の `Tools.Hammer` は、モジュール `Tools` のケース、自分の `union Tools` のケースの順序で解決し、どちらでもなければ `None`（呼び出し側の `E1002`）。キーが `Lib.Tools` でも、`Lib` をモジュール、`Tools` をその共用体として読まない。採らない案: 起票時の案（`union_case(requester, "Lib", "Tools", …)` が `None` のときだけ戻る）。理由: 起票時の案では、ルートに `Lib.tz`（`union Tools`）がある構成で、自分の共用体より先に、書いていないモジュール `Lib` の共用体のケースに解決し、置き場所で解決が変わる状態が残る。無修飾の判定を先に置くと、ルートのモジュールと同じ 1 つの規則になり、分岐も 1 つ減る。`Lib.Tools.Hammer`・`Lib::Tools.Hammer` の解決は変わらない。
- **D2（委任による決定、2026-12-03）自分の共用体にケースがなく、モジュールに同名のアクティブパターンがあれば `None` を返す**: 決定: 無修飾の `Tools.Even` で、自分の `union Tools` にケース `Even` がなく、モジュール `Tools` にアクティブパターン `Even` があるとき、`case_path` は `E1002` を返さずに `None` を返し、パターンの呼び出し側がアクティブパターンを見つける。自分の共用体にケース `Even` があれば、ルートの今までの振る舞いどおり自分のケースが先。採らない案: (a) ルートに合わせて `E1002` にする（サブディレクトリで通っていたプログラムが通らなくなる）。(b) モジュールのアクティブパターンを自分のケースより先にする（ルートで通っているプログラムの意味が変わる）。理由: エラーだったプログラムが通るようになるだけで、通っていたプログラムの意味を変えない。

## 実装と検証（2026-12-03）

`main` の `28a40cb6` で着手した。Phase はない。

- 直し（`src/check/names_lookup.rs` の `Names::case_path`）: モジュールのケースが見つからなかった後に、無修飾の判定（`source.split_once('.') == Some((module_stem(prefix), name))`）を置き、自分の同名の共用体があれば `union_case(requester, requester, …)`、なければ `None` を返す。キーに `.` がないときだけ戻っていた最後の `else if` の分岐は、この判定に統合して消した。自分の共用体にケースがなく、モジュールに同名のアクティブパターンがあれば `None`（D2）。
- テスト: `tests/modules.rs` の `a_bare_union_case_beside_a_module_of_the_unions_name_is_the_own_case_in_any_directory`。5 つの配置（名前空間なしのルート、既定の外の名前空間を宣言したルート、`Lib/Tools.tz`、`Lib/Deep/Tools.tz`、参照元もサブディレクトリ）のそれぞれで、観測の形（式とパターン）が通ること、モジュール自身のケースが先であること（`E1003` と、`Tools.Kind` の値として通ること）、アクティブパターン、自分の共用体にないケースの `E1002`、名前空間を付けた書き方の `E1002`（E20）を確かめる。D1 の構成（`Lib.tz` と `Lib/Tools.tz`）は、裸の `Tools.Hammer` の `E1002`、`Lib.Tools.Hammer` の受理、自分の共用体への解決を確かめる。直す前の `case_path` では、このテストは `E1002`（`module 'Tools' has no function or union case 'Hammer'`）で落ちる（確認済み。名前空間なしのルートは直す前も通るので、最初に落ちるのは 2 番目の配置）。
- 手元の確認（`Tsuzuri.toml` の `namespace = "App"`）: 観測のプログラムは `tsuzuri check` が通り、`tsuzuri run` が `2` を出す。`Tools.tz` をルートに置いた構成も `2`。定数（`Tools.Limit`）・レコード（`Tools.Point { x: 3 }`）・関数値（`Tools.helper`）・自分の完全修飾（`Main.Tools.Saw`）は、どちらの配置でも直す前と同じ結果。
- 文書: `docs/language/01-overview-and-declarations.md`（union の修飾の段落）、`docs/architecture/02-build-cache-and-platform.md`（`case_path` の段落）と、そこから `node scripts/gen-docs.mjs` で生成した `docs/language.md`・`docs/architecture.md`、Tsuzuri-Reference の `docs/types/unions.md`（解決の順序と例）。README・診断の表は変えていない（新しい診断・kind はない）。
- 検証: `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo nextest run --locked --workspace`（4,019 件が通過、4 件は skip）、`cargo nextest run --locked --test suite_frontend modules::`（22 件。追加の 1 件を含む）、`node tests/examples.mjs target/debug/tsuzuri`、`node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs`、`node scripts/check-pr-ready.mjs`、Tsuzuri-Reference の `node scripts/check-docs.mjs docs/types/unions.md`（8 例、16 回の native 実行）。機械は macOS arm64（Apple M1 Max）。
- 変更したファイル: `src/check/names_lookup.rs`、`tests/modules.rs`、`docs/language/01-overview-and-declarations.md`、`docs/architecture/02-build-cache-and-platform.md`、`docs/language.md`、`docs/architecture.md`、`_features/README.md`、`_features/_completed/E20-std-qualified-builtin-beside-user-union.md`（リンク）、このチケット。
