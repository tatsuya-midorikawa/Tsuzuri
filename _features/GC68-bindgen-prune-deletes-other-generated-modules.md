# GC68: `tsuzuri bindgen --winmd … -o DIR` が、`DIR` の下にある C ヘッダーと Objective-C の生成モジュールと、空のディレクトリ（`.git/refs` を含む）を、何も表示せずに消す

| 項目 | 内容 |
| --- | --- |
| ID | GC68 |
| 分類 | 不具合（ファイルの消失。古い生成ファイルを見分ける条件の誤り） |
| 優先度 | P2（1 つのディレクトリに 2 種類の生成モジュールを置くと、片方が消える。消えるのは作り直せるファイルだけだが、確認の後に利用者が書き足した `@trusted` も失う） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | W27・M07・E11 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（生成器の出力の後処理を仕様の文と比べて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（許可リストから外れたファイルだけを消すという文書の約束に合わせる） |
| 影響 | `tsuzuri bindgen --winmd` と `tsuzuri bindgen --objc`（同じ関数を使う）。ホストの種類によらない処理だが、Linux と Windows では確かめていない |
| 主な影響ファイル | `src/bindgen_driver.rs`（`publish_winmd_directory`、`prune_stale_generated`）, `tests/bindgen_winmd.rs`, `docs/language/01-overview-and-declarations.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現手順（リポジトリのルートで実行します。`Fixture.winmd` はリポジトリにあるテスト用のメタデータです）:

```sh
mkdir -p t/app/assets/icons && cp tests/fixtures/winmd/Fixture.winmd t/ && cd t
printf 'int area(int width, int height);\n' > shapes.h
printf 'PtInRect\n' > api.txt
tsuzuri bindgen shapes.h -o app/Shapes.tz
tsuzuri bindgen --winmd Fixture.winmd --api api.txt -o app
find app | sort
```

- 実際の結果: 2 回目の `bindgen` は何も表示せず、終了コード 0 で終わります。`app/Shapes.tz` と `app/assets/icons` は消えています。

```text
app
app/Foundation.tz
app/UI
app/UI/WindowsAndMessaging.tz
```

- 期待する結果と根拠: `app/Shapes.tz` と `app/assets/icons` が残るはずです。`docs/language/01-overview-and-declarations.md` の「win32metadata（`.winmd`）からの生成」は「許可リストから外れた古い生成 `.tz` ファイル（`MARKER` 付き）は自動削除します。」と書いています。`Shapes.tz` は許可リストから作ったファイルではなく、ディレクトリを消すことはどこにも書いていません。

- 原因（行番号は HEAD `53d32133` のもの）: `src/bindgen_driver.rs` の `prune_stale_generated`（537〜580 行）に、誤りが 2 つあります。
  1. 今回の出力になく、1 行目が `MARKER` の `.tz` を、すべて古いファイルとして消します（569〜575 行）。`MARKER`（`src/bindgen.rs` の 21 行）は C ヘッダー・`--winmd`・`--objc` の 3 つの生成器で同じ文字列なので、どの生成器のファイルかを区別できません。
  2. 残すものがないディレクトリを `fs::remove_dir` で消します（556〜558 行）。この実行がファイルを消して空になったのか、もとから空だったのかを区別しません。

- 同じ原因のほかの形:
  - `--objc`: `--winmd` の出力がある `both` に `tsuzuri bindgen --objc --framework Foundation --api objc.txt -o both`（`objc.txt` は `NSProcessInfo` の 1 行）を実行すると、`both/UI/WindowsAndMessaging.tz` と `both/UI` が消えます。
  - Git のリポジトリ: `git init fresh` の直後に `fresh` の中で `-o .` を指定すると、空のディレクトリしか持たない `.git/refs` が消え、その後の `git status` は `fatal: not a git repository` で終わります。コミットのあるリポジトリでも、`git pack-refs --all` の後は `.git/refs` の下が空のディレクトリだけになるので、同じことが起きます。

- 見つけ方: 実装を読み、仕様の文と比べて見つけました。モデルは使っていないので、付録はありません。

## 進め方

1. `prune_stale_generated` が消す条件を、次の 2 つに変えます。
   - ファイル: 1 行目が `MARKER` で、2 行目がこの生成器の行で始まるものだけを消します。2 行目は、C ヘッダーが `// header:`、`--winmd` が `// winmd:`、`--objc` が `// sdk:` です。1 行目と同じく、行末が CRLF のファイルも受け付けます。`publish_winmd_directory` に接頭辞の引数を足し、`--winmd` と `--objc` の呼び出し元が自分の接頭辞を渡します。
   - ディレクトリ: この実行がその下のファイルを 1 つ以上消し、その結果として空になったものだけを消します。戻り値を「残りがあるか」と「消したものがあるか」の 2 つにします。もとから空のディレクトリは、残りとして数えます。これで「現状」のどの形でも消えなくなります。【推定】
2. 上書きを許す条件（`check_existing_generated_file`）は変えません。「1 行目が `MARKER` の `.tz` ファイルのみ上書きし」という文のとおりです。
3. `tests/bindgen_winmd.rs` の `cli_protects_hand_written_files_and_prunes_stale_generated_files` に、次の確認を足します。出力先に、2 行目が `// header:` のファイル、2 行目が `// sdk:` のファイル、空のディレクトリ、空の `.git/refs` を置き、一覧を狭めて再び実行しても残ること。同じ実行で、一覧から外れた `Graphics/Gdi.tz` とディレクトリ `Graphics` は消えること。
4. 「win32metadata（`.winmd`）からの生成」と「Objective-C のヘッダーからの生成」の自動削除の文に、消すのは同じ生成器が作ったファイルと、それで空になったディレクトリだけであることを書き、`node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs` のネイティブ相互運用のページ（`native-interop.md`）の `--objc` の節も合わせます。

## 受け入れ条件

- [ ] 「現状」の手順の後、`app/Shapes.tz` と `app/assets/icons` が残り、`app/Foundation.tz` と `app/UI/WindowsAndMessaging.tz` ができる。
- [ ] `git init` の直後のリポジトリで `-o .` を指定しても、`git status` が終了コード 0 で終わる。
- [ ] 2 行目が `// sdk:` の生成ファイルは `--winmd` の実行で、2 行目が `// winmd:` の生成ファイルは `--objc` の実行で消えない（同じパスに出力するときの上書きは除く）。
- [ ] `--winmd` の一覧を `PtInRect` だけに狭めると、前の一覧で作った `Graphics/Gdi.tz` と `System/Com_.tz` と、空になった `Graphics` と `System` は、今と同じように消える。
- [ ] `cargo nextest run --locked --test suite_ffi bindgen` が通る。

## 対象外

- 別の一覧で作った `--winmd` のモジュールが、同じ出力先への 2 回目の `--winmd` で消えること。文書に書いてある動作である。
- `-o app/Win32` で作った `--winmd` のモジュールが、後から `-o app` で実行した `--winmd` で消えること。手順 1 の後も、2 行目が同じなので消える。防ぐには、どの出力先への実行で作ったかをファイルに記録する必要があり、出力の形式が変わる。
- 別の生成器が作った同じパスのファイル（`Foundation.tz` など）を上書きすること。これも文書に書いてある動作である。
