# GD30: `Main.tz` の最上位のコードで、継承した COM のメソッドか Objective-C のメンバーを派生の名前で呼ぶと、`E1002`（未知の名前）になる

| 項目 | 内容 |
| --- | --- |
| ID | GD30 |
| 分類 | 不具合（正しいプログラムの拒否。名前の収集が最上位のコードを調べない） |
| 優先度 | P2（最上位のコードだけで起き、コンパイル時に必ず分かる。`main` か別の関数の中に書けば動く。診断は「未知の名前」なので、原因を推測できない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | W25・M02・M03 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（継承したメンバーの呼び出しを構文の 27 の位置に置いて実行して見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様が受理すると決めているプログラムを受理する修正） |
| 影響 | `Main.tz` の最上位のコード。`extern interface`、`extern class`、`extern class sync` の継承したメンバー。すべてのターゲットの `check`・`build`・`run` |
| 主な影響ファイル | `src/check/ffi_objc_com.rs`（`declare_objc_sends`・`declare_com_methods`）, `src/check.rs`（2 つの関数の呼び出し）, `tests/com_objects.rs`, `tests/objc_send.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`。ホストのコードは不要です）:

```text
extern interface IBase : Com.IUnknown "11111111-1111-1111-1111-111111111111" {
    base :: unit -> i32
}
extern interface IKid : IBase "22222222-2222-2222-2222-222222222222" {
    own :: unit -> i32
}

def base_impl :: ref IKid -> i64 -> i32 = \_self token -> token as i32
def own_impl :: ref IKid -> i64 -> i32 = \_self token -> token as i32 + 1

let kid: IKid = Com.object 7 (IKid.Methods { base: FnPtr.of base_impl, own: FnPtr.of own_impl })
IKid.base (ref kid)
```

- 実際の結果: `Main.tz:12:1: error[E1002]: unknown value 'IKid'`
- 期待する結果と根拠: 最上位の最後の式の値 `7` を表示し、終了コード 0 で終わります。
  - `docs/language/01-overview-and-declarations.md` の「COM インターフェースと vtable 呼び出し（W25）」: 「派生インターフェース `D` に対しては継承したメソッドも `D.m (ref d) ...` で呼び出せます」
  - 同じ章の「Objective-C のクラスとメッセージ送信」: 「基底のメンバーは派生の名前で呼べ（`NSWindow.alloc ()`）」
- ほかの形:

| 形 | 結果 |
| --- | --- |
| 最後の行を `IKid.own (ref kid)`（派生が自分で宣言したメソッド）にする | 正しい（`8` を表示し、終了コード 0） |
| 使わない関数 `def unused :: ref IKid -> i32 = \kid -> IKid.base kid` を足す | 正しい（`7` を表示し、終了コード 0） |
| 最後の 2 行を `def main` の本体に移す | 正しい（`main` の結果なので、終了コード 7） |
| `extern "NSObject" class Kid : NSObject` の `Kid.make ()` と `Kid.hash (ref kid)` を、最上位のコードに書く（`make` と `hash` は `NSObject` の宣言のメンバー） | `E1002`（`unknown value 'Kid'`） |
| 上の形で、2 つのクラスを `extern class sync` にする | `E1002`（同じ） |

- 原因（行番号は HEAD `53d32133` のもの）:
  - 継承したメンバーの関数は、プログラムのどこかにその名前（`IKid.base`）が書かれているときだけ宣言されます。`src/check/ffi_objc_com.rs` の `declare_objc_sends`（1839 行。1890 行のループ）と `declare_com_methods`（3748 行のループ）は、`function_declarations` の本体と契約だけを調べます。
  - 最上位のコードは `program.entry` にあり、関数の宣言ではありません。`src/check.rs` は、2 つの関数を 7498〜7510 行で呼んだ後、9082 行で初めて `program.entry` を読みます。
- 見つけ方: 27 の位置（本体、契約、ラムダ、`match` のガード、補間など）に呼び出しを置いて実行しました。失敗したのは最上位のコードだけです。モデルは使っていないので、付録はありません。

## 進め方

1. `declare_objc_sends` と `declare_com_methods` に、エントリーのモジュール（`ModuleOrigin::User` で `is_entry` が真のもの）の名前と `program.entry` を渡し、関数の本体と同じ `visit` で調べます。名前の解決に使うモジュールの名前も、本体と同じように渡します。
   - 関数の id は宣言の順で決まります。足す組は `BTreeSet` に入るので、`program.entry` を調べる位置で順序は変わりません。
   - エントリーでないモジュールの最上位のコードは、今と同じ `E1011` の診断にするため、調べません。
   - 試した結果: 再現プログラムと表の `E1002` の 2 つの形が `-O0` と `-O3` で動き、`IKid.missing` は `E1002` のままでした。`tests/fixtures/com_objects` の IR は修正の前後で同じでした。
2. 回帰テストを足します。`tests/com_objects.rs` に再現プログラムと `IKid.own` の形、`tests/objc_send.rs` に `extern class` と `extern class sync` の形を入れ、検査が通ることと、IR に継承したメンバーの呼び出しがあることを調べます。

## 受け入れ条件

- [ ] 再現プログラムが、`-O0` と `-O3` で `7` を表示し、終了コード 0 で終わる。
- [ ] 表の `extern "NSObject" class Kid : NSObject` の 2 つの形が、`check` を通り、実行できる。
- [ ] 最上位のコードで、宣言していないメンバー（`IKid.missing (ref kid)`）を呼ぶと、今と同じ `E1002` になる。
- [ ] 最上位のコードを持たないプログラムの IR は変わらない: `tests/fixtures/com_objects/Main.tz` の `--emit llvm` の出力が HEAD と同じである。
- [ ] `cargo nextest run --locked --test suite_ffi com_` と `cargo nextest run --locked --test suite_ffi objc_` が通る。

## 対象外

- 最上位の `do!` をまたいで、`extern interface` か既定の `extern class` の値を使うこと（今の `E1013` のまま）。
