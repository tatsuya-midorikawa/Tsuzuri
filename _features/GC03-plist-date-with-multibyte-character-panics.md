# GC03: `Info.plist` に足すファイルの `<date>` が 20 バイトで、ASCII でない文字を含むと、コンパイラがパニックする

| 項目 | 内容 |
| --- | --- |
| ID | GC03 |
| 分類 | 不具合（コンパイラのパニック） |
| 優先度 | P2（`<date>le 28 décembre 2026</date>` のように日付を手で書き間違えただけで、診断の代わりにパニックで終わる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | M15・M16 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（性質リストのリーダーを列挙と変異で調べて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（仕様どおりの `E2001` を返す） |
| 影響 | `tsuzuri build --emit app` の `info_plist`・`entitlements` のファイルと、出力先にある既存のバンドルの `Info.plist` |
| 主な影響ファイル | `src/plist.rs`（`valid_date`、`Reader::text`）, `tests/macos_bundle.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現: `Main.tz` は `def main :: unit -> i32 = \() -> 0` です。`Tsuzuri.toml` の `[macos]` には `bundle_id = "dev.example.probe"` と `info_plist = "Extra.plist"` を書きます。`Extra.plist` は次のとおりです。

```xml
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict><key>Released</key><date>le 28 décembre 2026</date></dict></plist>
```

- 実際の結果: 終了コードは 101 です（スレッドの番号は省きました）。

```text
$ tsuzuri build . --emit app -o out/Date.app
thread 'main' panicked at src/plist.rs:598:25:
start byte index 8 is not a char boundary; it is inside 'é' (bytes 7..9 of string)
```

- 期待する結果: 1 バイト短い `le 2 décembre 2026` と同じ `E2001` です。`docs/language/06-numerics-recursion-abi.md` は、`info_plist` のファイルについて「`integer`・`real`・`date` は形を検査して」と書いています。

```text
Main.tz:1:1: error[E2001]: 'Extra.plist' is not a property list that info_plist can add: <date>le 2 décembre 2026</date> must have the form 2026-11-28T09:30:00Z
```

- 原因: `valid_date`（`src/plist.rs` の 592 行。行番号は HEAD `53d32133` のもの）は、バイト数が 20 であることだけを確かめてから、`&str` を決まった位置（0..4、5..7、8..10、11..13、14..16、17..19）で切ります（598 行）。位置が文字の途中に当たると、Rust のスライスがパニックします。
- 同じ原因のほかの形: 同じファイルを `entitlements` に指定した場合と、出力先の `Contents/Info.plist` にこの日付がある場合も、同じ場所でパニックします。後者は、プロジェクトの入力が全部正しくても起きます。
- 同じリーダーの別の誤り: 数値文字参照 `&#x+41;` を `A` と読みます。`plutil -lint` は `Encountered unexpected character +` で拒みます。`Reader::text`（380 行から）が 422 行で使う `u32::from_str_radix` が、先頭の `+` を受け付けるためです。10 進の `&#+65;` は、数字だけかどうかを先に調べるので拒まれます。
- 見つけ方: 20 バイトになる文字の並びを、文字の長さ（1〜4 バイト）の組で 283,953 個列挙し、283,697 個でパニックしました。モデルを使わずに実行で見つけた誤りなので、付録はありません。

## 進め方

1. `valid_date` の最初の条件を `bytes.len() != 20 || !text.is_ascii()` に変えます。ASCII だけなら、どの位置も文字の境界です。
2. `Reader::text` の 16 進の参照も、10 進と同じく、全部が 16 進の数字（`is_ascii_hexdigit`）であることを確かめてから変換します。
3. `src/plist.rs` の単体テスト `checks_the_forms_of_numbers_and_dates` の、拒む日付の一覧に `le 28 décembre 2026`・`令和8年11月28日`・`202é-11-28T09:30:0Z` を足します。`&#x+41;` を拒むテストも足します。

## 受け入れ条件

- [ ] 上の `Extra.plist` のビルドが、`<date>le 28 décembre 2026</date> must have the form 2026-11-28T09:30:00Z` を含む `E2001` と、終了コード 1 で終わる。
- [ ] 同じファイルを `entitlements` に指定すると `E2001` になる。
- [ ] 出力先に、このファイルを `Contents/Info.plist` に持つディレクトリがあると、`E2003`（`app_output_not_owned`）になる。
- [ ] `<string>&#x+41;</string>` が `E2001` になり、`<string>&#x41;</string>` は今と同じく `A` になる。
- [ ] `<date>2024-02-29T23:59:59Z</date>` が、今と同じく受理される（`cargo test --locked --lib plist::`）。

## 対象外

- `plutil` のような日付の正規化。仕様は、書かれたままコピーすると決めている。
