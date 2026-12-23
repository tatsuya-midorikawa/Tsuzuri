# GC02: `build --emit app` の配置が失敗すると、出力先に後から現れた他人のディレクトリや別のビルドのバンドルが消え、自分が作ったバンドルが次のビルドで `E2003` になることもある

| 項目 | 内容 |
| --- | --- |
| ID | GC02 |
| 分類 | 不具合（データの消失と誤った拒否。出力先にあるものの判定の誤り） |
| 優先度 | P2（A は同じ出力先への同時のビルドで、成功したビルドのバンドルが消える。起きるのは競合したときだけ。B は `Info.plist` が 1 MiB を超えるか、名前に XML で使えない文字があるときだけ） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | M15・M16 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（仕様が書いている動作に合わせる修正。XML に書けない文字を名前で拒むようになるが、仕様は `Info.plist` が XML だと約束している） |
| 影響 | macOS の `tsuzuri build --emit app`。ほかの `--emit` には影響しない |
| 主な影響ファイル | `src/app_bundle.rs`（`publish`、`Outputs::check`、`replaceable`、`existing_info`）, `src/plist.rs`（`read`、`xml_character`）, `src/package.rs`（`[macos] name` の検査）, `src/driver.rs`（`app_output_error`）, `tests/macos_bundle.mjs`, `docs/language/06-numerics-recursion-abi.md` |
| 再現 | 「現状」を参照 |

## 現状

どちらの期待も、`docs/language/06-numerics-recursion-abi.md` の「macOS のアプリケーションバンドル（`--emit app`）」にある次の文が根拠です。「失敗したビルドは前のバンドルをそのまま残し、中途半端なバンドルを残しません。既存の `Name.app` を置き換えるのは、それがシンボリックリンクでないディレクトリで、`Contents/Info.plist` の `CFBundleIdentifier` と `CFBundleExecutable` が今回の `bundle_id` と実行ファイルの名前に一致するときだけです」

実行では、署名を `TSUZURI_CODESIGN`（仕様にある環境変数）に指定したスクリプトで置き換えました。実際の `codesign` では確かめていません。行番号は HEAD `53d32133` のものです。

### A. 失敗したビルドが、出力先に後から現れたものを消す

- 再現（`race.sh`）: 同じプロジェクトを同じ出力先へ 2 つ同時にビルドします。署名の代わりのスクリプトは、2 つのビルドが署名の段階にそろうまで待つだけです。

```sh
mkdir -p proj/icons
printf 'def main :: unit -> i32 = \\() -> 0\n' > proj/Main.tz
for i in $(seq 400); do echo $i > proj/icons/i$i.txt; done
{ printf '[package]\nname = "probe"\nversion = "0.1.0"\n\n[macos]\nbundle_id = "dev.example.probe"\nresources = ['
  for i in $(seq 400); do printf '"icons/i%d.txt", ' $i; done | sed 's/, $//'; printf ']\n'; } > proj/Tsuzuri.toml
cat > sign.sh <<'S'
#!/bin/sh
: > "$BAR/$$"
while [ "$(ls "$BAR" | wc -l)" -lt 2 ]; do sleep 0.01; done
S
chmod +x sign.sh; export TSUZURI_CODESIGN=$PWD/sign.sh BAR=$PWD/bar
for round in $(seq 40); do
  rm -rf out bar; mkdir out bar
  tsuzuri build proj --emit app --trap-info -o out/Probe.app 2> a.txt & a=$!
  tsuzuri build proj --emit app --trap-info -o out/Probe.app 2> b.txt & b=$!
  wait $a; ra=$?; wait $b; rb=$?
  [ -d out/Probe.app ] || { echo "round $round: exit $ra $rb, out/: $(ls out)"; cat a.txt b.txt | grep error; break; }
done
```

- 実際の結果: 1 つは成功したのに、`Probe.app` がありません。`break` を除いて 40 回くり返すと、8 回がこの結果でした。何回目で起きるかと、どちらのビルドが失敗するかは、実行のたびに変わります。

```text
round 2: exit 1 0, out/: Probe.app.trap.json
proj/Main.tz:1:1: error[E2001]: cannot publish output 'out/Probe.app': Directory not empty (os error 66)
```

- 期待する結果: 成功したビルドのバンドルが残ります。検査の後に利用者が同じ名前のディレクトリを作ったときも、そのディレクトリが残ります。
- 原因: `publish`（`src/app_bundle.rs` の 1000〜1051 行）です。`fs::rename(staged, output)` が失敗すると、1013〜1014 行は「The slot of this item is empty now」として、その項目も `published` に入れます。しかし、この失敗は出力先が空でないから起きています。
  復元のループ（1024〜1034 行）は、そこにあるものを自分の出力とみなして一時ディレクトリの `discarded-<番号>` へ移し、一時ディレクトリと一緒に消します。`publish` の関数だけを取り出し、`my-notes.txt` のあるディレクトリを出力先に置いて `previous = false` で呼んでも、そのディレクトリは消えます。
  所有者の検査（`Outputs::check`、1231 行）と `rename` の間には、`--trap-info` の表のために入力のパスを全部解決する処理もあるので、入力が多いほど競合しやすくなります。
- 見つけ方: 検査・退避・配置・復元の手順を Lean 4 で書き、2 つのビルドと、空いている出力先にディレクトリを作る利用者 1 人の、630 通りの順序を列挙しました。最初に何もないときは 512 通り、自分のバンドルがあるときは 302 通りで、何かが消えます。直した規則では 0 通りです。モデルは [GC02-appendix-model.md](GC02-appendix-model.md) にあります。

### B. 自分が作ったバンドルを、次のビルドが拒む

- 再現: 何も変えずに、同じコマンドを 2 回実行します。

```sh
mkdir big; printf 'def main :: unit -> i32 = \\() -> 0\n' > big/Main.tz
printf '[package]\nname = "probe"\nversion = "0.1.0"\n\n[macos]\nbundle_id = "dev.example.probe"\ninfo_plist = "Extra.plist"\n' > big/Tsuzuri.toml
python3 -c "print('<plist version=\"1.0\"><dict><key>Note</key><string>' + '>' * 300000 + '</string></dict></plist>')" > big/Extra.plist
tsuzuri build big --emit app -o out/Big.app; echo "exit $?"
tsuzuri build big --emit app -o out/Big.app; echo "exit $?"
```

- 実際の結果: 1 回目は `exit 0`、2 回目は次の誤りと `exit 1` です。`Extra.plist` は 300,075 バイトですが、`>` が `&gt;` になるので、書かれた `Info.plist` は 1,200,566 バイトです。

```text
big/Main.tz:1:1: error[E2003]: 'Big.app' exists and is not a bundle that tsuzuri built for 'dev.example.probe'; remove it or choose another output
```

- 同じ原因のほかの形: `[macos] name` に U+FFFE を含むプロジェクトと、`-o` の名前に U+0001 を含むビルドも、1 回目は成功し、2 回目は同じ `E2003` になります。
- 期待する結果: 識別子も実行ファイルの名前も一致するので、2 回目のビルドがバンドルを置き換えます。XML に書けない文字を含む名前は、1 回目から誤りになります。仕様は「形は XML で、`plutil -convert xml1` の出力と同じバイト列です」と書いています。
- 原因: `existing_info`（`src/app_bundle.rs` の 802〜817 行）は、利用者のファイル用の `plist::read_dictionary` で既存の `Info.plist` を読み、失敗をすべて `None`（自分のものではない）にします。このリーダーは 1 MiB を超えるファイル（`src/plist.rs` の 201 行）と、XML の文字でない文字（`xml_character`、556 行）を拒みますが、`plist::write`（67 行）はどちらも検査しません。
  `[macos] name` の検査（`src/package.rs` の 2147〜2156 行）は制御文字だけを拒み、U+FFFE と U+FFFF を通します。`app_executable_name`（`src/driver.rs` の 2093 行）は文字を検査しません。

## 進め方

1. `publish` を次の規則に変えます。
   - 配置の `rename` が失敗した項目は `published` に入れない。復元で出力先から取り除くのは、このビルドが配置したものだけにする。
   - 失敗した項目に退避（`previous-<番号>`）があれば、出力先へ戻す。出力先がふさがっていて戻せないときは、今と同じく `temporary.keep()` で一時ディレクトリを残し、場所を報告する。
   - 退避の直後に、移したディレクトリ（バンドルと dSYM）が自分の出力かどうかを `Outputs::check` と同じ条件で確かめる。違えば元の場所へ戻し、`E2003` にする。`publish` には、項目ごとの所有者の条件（`replaceable` に渡す `owned` と同じもの）を引数で渡す。検査と退避の間に中身が入れ替わった場合を防ぐためで、最初の規則だけでは残る（【推定】付録のモデルの範囲では、3 つの規則で消えるものがなくなる）。
2. `existing_info` は、上限のないリーダーで読みます。`plist::read` から大きさの検査を分け、利用者のファイル（`info_plist`・`entitlements`）を読む側だけで検査します。1 MiB の入力でも、エスケープとインデントで大きさが何倍にもなるので、別の上限を決める方法は使いません。
3. `[macos] name` の検査と `app_output_error` で、`xml_character` が偽になる文字を拒みます。前者は今の制御文字と同じ `E0002`、後者は `.app` で終わらない名前と同じ `E2000` です。仕様の `name` の行と `-o` の説明、`tsuzuri-docs` の `compiler/macos-app-bundle.md` にも書きます。
4. 回帰テストを足します。`src/app_bundle.rs` の単体テストで、`publish` を直接呼びます（出力先に `my-notes.txt` のあるディレクトリを置き、`previous = false` と `true` の両方）。`tests/macos_bundle.mjs` の `bundle` の段に、B の 3 つの形を足します。

## 受け入れ条件

- [ ] `publish` に、ファイルのあるディレクトリが出力先にある項目を `previous = false` で渡すと、`cannot publish output` の誤りを返し、そのディレクトリとファイルが残る。
- [ ] `publish` に、今回の `bundle_id` の条件と `previous = true` で、別の `bundle_id` のバンドルがある出力先を渡すと、誤りを返し、そのバンドルが残る。
- [ ] `race.sh` が何も出力せずに 40 回を終える。
- [ ] B の `Big.app` のコマンドが、2 回とも `exit 0` で終わる。
- [ ] `[macos] name` に U+FFFE を書くと `E0002`、`-o` の名前に U+0001 を書くと `E2000` になり、どちらも出力先に何も作らない。
- [ ] 識別子の違うバンドル、`Info.plist` のないディレクトリ、ファイル、シンボリックリンクは、今と同じく `E2003` で残る（`node tests/macos_bundle.mjs target/debug/tsuzuri --stage bundle`）。

## 対象外

- 同じ出力先への同時のビルドを、待たせて順に実行すること。負けたビルドが誤りで終わる動作は変えない。
- 2 つ目以降の出力（`Name.app.dSYM`・`Name.app.trap.json`）の配置が失敗し、その間に別のビルドが、配置済みの `Name.app` を置き換えた場合。モデルは出力が 1 つの場合だけを調べた。
