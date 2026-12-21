# GA38: `[sources]` のあるパッケージの `tsuzuri fmt <dir>` が、中に置いた「path 依存の path 依存」のパッケージのファイルを整形する（`fetch::package_sha256` も、グラフのほかのパッケージのルートを見ずに走査する）

| 項目 | 内容 |
| --- | --- |
| ID | GA38 |
| 分類 | 不具合（`fmt` がグラフのほかのパッケージのファイルを書き換える。E31 の残り。内容のハッシュの走査は、今の規則では利用者に見える違いがない） |
| 優先度 | P3（`[sources]` を持つパッケージの中に、直接の path 依存が path で名指すパッケージを置いたときだけ起きる。`fmt --check` が、ほかのパッケージのファイルを未整形として報告して失敗する） |
| 規模 | S（`driver::format_sources` が除くルートの集め方、`package_sha256` の文書とテスト、`tests/packages.mjs` の検査 1 つ） |
| 依存 | [PW05](../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md), ([GA40](GA40-standalone-tzlib-cannot-get-a-lockfile-and-input-messages.md)) |
| 後続 | [GA43](GA43-build-and-test-for-another-target-rewrite-the-knowledge-graph.md), [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md) |
| 関連 | [E31](_completed/E31-manifest-target-sources-and-check-target.md)（D7 と、レビュー指摘への対応の 1。「残した課題」の 1 つ目）, [E04](_completed/E04-packages.md)・[E10](_completed/E10-package-registry.md)（パッケージのファイルと内容のハッシュ）, [GA39](GA39-watch-ignores-tzlib-inputs-and-reads-every-manifest-at-each-scan.md)（`watch` の `discover` も同じ走査を使う） |
| 親 | [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md)（Wave 9。トレイン 1 の 7 番目のコミット） |
| 状態 | done |
| 起票 | 2026-12-17（Wave 5（PW05）の実装・レビューで見つけた問題。HEAD `f934cba6` と Wave 5 のトレイン） |
| 承認 | 不要（`fmt` の対象を、読み込みと同じパッケージのファイルにそろえる） |
| 影響 | `Tsuzuri.toml` に `[sources]` がある、中に path 依存のパッケージを置いたディレクトリの `fmt` と `fmt --check` |
| 主な影響ファイル | `src/driver.rs`, `src/driver/project.rs`, `src/fetch.rs`, `tests/packages.mjs`, `docs/language/01-overview-and-declarations.md`, `docs/architecture/02-build-cache-and-platform.md` |
| 再現 | 「現状」を参照 |

## 実装者向け早見

- **Wave 9 の子チケット**: Wave 9（親 [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md)）が子チケットとして引き受ける（2026-12-17）。トレイン 1 の 7 番目のコミットにする（`GA41` → `GA37` → `E38` → `GA36` → `GA39` → `GA40` → `GA38` → `GA43` → `GA42`）。`_features/README.md`・`_perfs/README.md` の行の更新と、`docs/language.md`・`docs/architecture.md` の再合成は、トレインの最後のコミットにまとめる。
- 規則は 1 つです: パッケージのファイルを集める走査は、同じグラフのほかのパッケージのルートに入らない（読み込みの規則）。`fmt` はこの規則から外れていて、内容のハッシュは今の規則のもとでは外れても違いが出ません。

## 現状

- 再現（2026-12-17、macOS Arm64、Wave 5 のトレインの E31 の dev ビルド）:

```text
multi/Tsuzuri.toml            [sources] common = ["*"]、[dependencies] dep = { path = "vendor/dep" }
multi/vendor/dep/Tsuzuri.toml [dependencies] dep2 = { path = "../dep2" }
multi/vendor/dep2/Raw.tz      def raw :: unit -> i64 = \() ->    1      （未整形）

$ tsuzuri check multi --no-kg      # 通る。vendor/dep2 は dep の依存の別のパッケージとして読まれる
$ tsuzuri fmt --check multi
multi/vendor/dep2/Raw.tz: not formatted        # 終了コード 1
$ tsuzuri fmt multi                # vendor/dep2/Raw.tz を書き換える
```

- 直接の依存（`vendor/dep`）のファイルは、E31 のレビュー指摘への対応で整形の対象から外れています。
- 原因: `driver::format_sources` は、マニフェストが path で直接名指すディレクトリだけを `collect_sources` の `package_roots` に渡します。読み込み（`load_from_root_with`）は、グラフのすべてのパッケージのルートを渡します。
- `fetch::package_sha256`（`publish --git` のローカル側と、`store_sha256` によるストアの検査）も `package_roots` を渡しません（`collect_sources(root, &[], &sources)`）。ハッシュを求めるパッケージの中にグラフのほかのパッケージのルートがあれば、そのソースもハッシュに入ります。ただし、起票時の規則では、ハッシュを求めるパッケージの中にほかのパッケージのルートは置けないので、違いは利用者に見えません。
  - `publish` は registry の依存だけを受け付けます（`fetch::publication` の `PublishNonRegistryDependency`）。registry のパッケージはストアにあるので、公開するパッケージの中にグラフのほかのパッケージのルートはありません。マニフェストを持つだけの下位のディレクトリは、読み込みでも、そのパッケージの一部です。
  - ストアのパッケージ（git・registry・URL と registry の `.tzlib`）は path 依存を持てません（git は `E1011`。`.tzlib` はディレクトリの path 依存が `E1011` で、`.tzlib` の path 依存は展開先の外のファイルを指す）。
  - git の commit の側（`fetch::download` の `parse_tree` の述語）も同じ規則でハッシュを求めるので、照合は一致します。
  - 違いが見えるようになるのは、ストアのパッケージや公開するパッケージが、中に path 依存のパッケージを持てるようになったとき（git のワークスペースなど）です。そのとき、ハッシュは読み込まないファイルを含みます。

## 修正方針

1. `format_sources`（`[sources]` のあるディレクトリ）は、マニフェストの直接の path 依存の代わりに、path 依存をたどって集めたすべてのパッケージのルートを `package_roots` に渡す。path 依存のマニフェストを順に読み、その path 依存を、読み込みと同じ規則（宣言したパッケージのディレクトリからの相対パス。`.tzlib` のファイルはルートでない）で解決する。ネットワークと lockfile は使わない（git・registry・URL のパッケージはストアにあり、ディレクトリの中にない）。循環は、一度訪ねたルートを訪ねないことで止める。
2. `package_sha256` は、ルートを渡さずに走査する今の形を保つ。前提（ハッシュを求めるパッケージは path 依存を持たないので、中にグラフのほかのパッケージのルートがない）と、その前提が崩れたときに直す場所を、関数の文書と `docs/architecture/02-build-cache-and-platform.md` に書く。
3. `docs/language/01-overview-and-declarations.md` の `fmt <directory>` の段落を、グラフのほかのパッケージのディレクトリを整形しないことに合わせる。

## 変えてはいけない意味

- `[sources]` のないディレクトリの `fmt`（直下のファイルだけを整形する）。
- マニフェストを持つだけの、依存でない下位のディレクトリは、今のとおりパッケージの一部として整形する（読み込みと同じ）。
- パッケージの内容のハッシュ、`Tsuzuri.lock`、`.tzlib` のバイト列。

## テスト計画

- `tests/packages.mjs` の `fmt` の項目（E31 が足した `multi` と `vendor/dep`）に、`vendor/dep` が path で名指す `vendor/dep2`（未整形のファイルを持つ）を足し、`fmt --check multi` が通り、`fmt multi` が `vendor/dep2` のファイルを変えないことを確かめる。依存でない下位のディレクトリのファイルは、今のとおり整形されること。
- 修正を戻すと、足した検査が失敗することを確かめる。

## 受け入れ条件

- [x] 「現状」の再現で、`fmt --check multi` が通り、`fmt multi` が `vendor/dep2/Raw.tz` を変えない。
- [x] `package_sha256` の前提が、関数の文書と設計文書に書いてある。
- [x] `node tests/packages.mjs target/debug/tsuzuri` が通る。

## 対象外

- path 依存を持つパッケージの公開と、ストアのパッケージの path 依存（今の規則では拒否される）。
- `watch` の `discover` の走査（[GA39](GA39-watch-ignores-tzlib-inputs-and-reads-every-manifest-at-each-scan.md)。読み込みの結果のルートを使う）。

## 実装と検証

- `src/driver.rs`: `format_sources` で、直接および間接の path 依存（`.tzlib` を除く）を宣言元ディレクトリからの相対パスで再帰的に解決（正準パス集合で循環停止、lockfile・ネットワーク不使用）して `package_roots` に渡す。依存でない下位ディレクトリは引き続き整形対象。
- `src/fetch.rs`: `package_sha256` の不変条件と将来の変更箇所を doc コメントに明記。
- 文書: `docs/language/01-overview-and-declarations.md`、`docs/architecture/02-build-cache-and-platform.md` を更新。
- テスト: `tests/packages.mjs` に推移的 path 依存 `vendor/dep2/Raw.tz` と非依存下位ディレクトリ `helper/Helper.tz` の検証を追加。
- 検証: `cargo fmt --all -- --check`、`cargo clippy --locked --workspace --lib --bins -- -D warnings`、`cargo build --locked --bin tsuzuri && node tests/packages.mjs target/debug/tsuzuri` 通過。
