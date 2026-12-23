# GC14: 9 段以上の深さにある `<data>` が、`plutil -convert xml1` と違う短い行で `Info.plist` に書かれる

| 項目 | 内容 |
| --- | --- |
| ID | GC14 |
| 分類 | 不具合（文書が約束したバイト列との違い） |
| 優先度 | P3（復号した値は同じで、違うのは改行とインデントだけ） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | M15 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（`plutil` の出力との網羅的な比較で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（仕様どおりのバイト列にする） |
| 影響 | `tsuzuri build --emit app` の `Info.plist`。`info_plist` のファイルが、最上位の辞書から数えて 9 段以上深い `<data>` を持つときだけ |
| 主な影響ファイル | `src/plist.rs`（`write_value`、`write_base64`）, `tests/macos_bundle.rs`, `tests/fixtures/macos_bundle/Extra.source.plist`, `tests/fixtures/macos_bundle/Extra.plist`, `tests/fixtures/macos_bundle/Info.source.plist`, `tests/fixtures/macos_bundle/Info.plist` |
| 再現 | 「現状」を参照 |

## 現状

- 再現: `info_plist = "Extra.plist"` のプロジェクトで、`Extra.plist` の最上位の辞書のキーに、配列を 8 重にした `<data>AAECAwQFBgcICQoLDA0ODxAREhM=</data>`（20 バイト）を書きます。`<data>` の深さは 9 です。

```xml
<plist version="1.0"><dict><key>Level9</key><array><array><array><array><array><array><array><array><data>AAECAwQFBgcICQoLDA0ODxAREhM=</data></array></array></array></array></array></array></array></array></dict></plist>
```

- 実際の結果: できた `Info.plist` と、それを `plutil -convert xml1` に通した結果の差です（左が Tsuzuri、右が `plutil`。タブは `→` で示します）。深さ 7 と 8 の `<data>` は一致します。

```text
< →→→→→→→→→AAEC          > →→→→→→→→AAECAwQFBgcI
< →→→→→→→→→AwQF          > →→→→→→→→CQoLDA0ODxAR
< →→→→→→→→→BgcI          > →→→→→→→→EhM=
< →→→→→→→→→CQoL
< →→→→→→→→→DA0O
< →→→→→→→→→DxAR
< →→→→→→→→→EhM=
```

- 期待する結果: 同じバイト列です。`docs/language/06-numerics-recursion-abi.md` は、`Info.plist` について「形は XML で、`plutil -convert xml1` の出力と同じバイト列です」と書いています。
- 原因: `write_base64`（`src/plist.rs` の 144〜188 行。行番号は HEAD `53d32133` のもの）は、1 行の文字数の上限を `76 - 8 * depth` で計算し、実際の深さだけタブを書きます。`plutil` の出力は、行の上限とインデントの深さが 8 で止まり、`</data>` のインデントだけが実際の深さです。深さ 10 以上では上限が 0 以下になり、入力の 1 バイトごとに改行されます。
- 見つけ方: 深さ 0〜20 と長さ 0〜120 バイトの全部の組（2,541 個）を、macOS の Core Foundation の出力と比べました。違うのは、深さ 9〜20 で長さが 1 以上の 1,440 個だけです。モデルを使わない比較なので、付録はありません。

## 進め方

1. `write_base64` と、`write_value` の `Value::Data`（110〜115 行）を変えます。
   - 行の上限と、base64 の各行のインデントには `depth.min(8)` を使う。
   - `</data>` の前のインデントには、実際の `depth` を使う。今の `write_base64` は、最後の改行の後のインデントも書くので、そこだけを分ける。
   - `<data>` が空のときは、`<data>` の次の行のインデントがそのまま `</data>` のインデントになる。この場合は今の出力が正しいので、実際の深さのままにする。
2. 141〜143 行のコメントの「a deep value gets very short lines」を直します。
3. `Extra.source.plist` と `Info.source.plist` に、深さ 9 と 12 の `<data>`（20 バイトと空）を足し、`Extra.plist` と `Info.plist` を `plutil -convert xml1` で作り直します。

## 受け入れ条件

- [ ] 上の `Extra.plist` のビルドが書いた `Info.plist` を `plutil -convert xml1` に通しても、1 バイトも変わらない。
- [ ] 深さ 9 と 12 の、20 バイトと空の `<data>` を足した `info_plist_matches_plutil_canonical_form` が通る（`cargo nextest run --locked --test suite_ffi macos_bundle::`）。
- [ ] 深さ 1〜8 の `<data>` の出力が、修正の前後で変わらない。

## 対象外

- 数値と日付の正規化。仕様は、`plutil` と違って書かれたままコピーすると決めている。
