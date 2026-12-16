# PM27: `File.reads` が ASCII のファイルの読み込みバッファを複写せずに文字列のバッファとして引き継ぎ、ピーク RSS を減らす

| 項目 | 内容 |
| --- | --- |
| ID | PM27 |
| 分類 | メモリ（ピーク RSS） |
| 優先度 | P3 |
| 規模 | M |
| 依存 | [PW02](PW02-wave2-runtime-and-formatter-measures.md), [PM23](PM23-single-buffer-whole-file-read.md), [PM15](PM15-default-compact-strings-and-small-allocator-on-native-exe.md) |
| 後続 | [PW03](../PW03-wave3-conditional-measures-after-remeasurement.md) |
| 関連 | [PM03](PM03-compact-strings.md), [PR30](PR30-validated-utf8string-fast-decode-and-single-pass-io.md), [GA22](../../_features/_completed/GA22-reference-not-synced-with-ks03-ks06-renames.md)（Reference の `file.md` の改名の同期） |
| 親 | [PW03](../PW03-wave3-conditional-measures-after-remeasurement.md) |
| 状態 | done |
| 起票 | 2026-12-14（性能改善計画（改訂 2）の独立検証に基づく起票。HEAD `81f331fe`）。2026-12-15 に、独立したレビュアーのレビューと、それに基づく修正を受けた |
| 承認 | 承認済み（2026-12-16: `PW03`（Wave 3）を一貫して完了させる利用者指示により D1 を明示承認。`File.reads` だけが、読み込んだすべて ASCII のバイト列のバッファを複写せずにヒープの Latin-1 文字列のバッファとして引き継ぐ。公開 API と `Os.decode` は変えない） |
| 改善する劣位 | `File.reads` は `read_with` でバイト列を読み、`Os.decode` が `String.__try_from_utf8_slice (ref bytes)` で新しい文字列へ複写する（`std/File.tz:41-44`、`std/Os.tz:91-94`）。複写の間はバイト列と文字列が同時に存在し、ASCII のファイルではピーク RSS が入力の約 2 倍になる（1 MiB の ASCII で 3.812 MiB。同じファイルを `File.read_into` で大きさちょうどの配列へ読むと 2.812 MiB）。PM23 の単一バッファの読み込みだけでは変わらない（3.812 → 3.812 MiB【実測モデル】） |
| 手本にする既存実装 | `Utf8String.from_bytes`（`own [ubyte]` のバッファを複写せずに `utf8string` にし、不正なら解放する。`src/llvm_bulk.rs:717-738`・`:741-766`）、`String.of_u16` の Latin-1 への詰め替え（所有する `[i16u]` のバッファを文字列のバッファにする `@tz.string.from_units`。PM03 D6、`src/llvm_bulk.rs:707-715`）、`@tz.string.try_from_utf8`（`src/runtime/string_compact.ll:564-607`）と `@tz.string.make_latin1`（`src/llvm_strings.rs:168-192`） |
| 主な影響ファイル | `std/File.tz`, `src/runtime/string_compact.ll`, `src/llvm_bulk.rs`, `src/llvm.rs`, `src/llvm_strings.rs`, `src/check.rs`, `src/check/builtins.rs`, `src/effects.rs`, `src/pinned_rules.rs`, `src/polymorph.rs`, `src/capabilities.rs`, `tests/strings.rs`, `tests/compact_strings.rs`, `tests/os.mjs`, `docs/architecture/04-ownership-and-lowering.md`, `docs/language/02-io-trap-debug-test.md` |
| 計測対象 | `File.reads` のプローブ（1 MiB の ASCII、Latin-1 の範囲の UTF-8、`benchmarks/algorithm/regex_corpus.mjs` の `generateRegexCorpus()` で作る 1 MiB の regex コーパス）のピーク RSS（`benchmarks/metrics.mjs` の `measureProcess` の 1 回の慣らし＋9 回の中央値。PX01 の記録）、`--allocator counting` の確保回数、`File.reads` の時間（参考） |

## 実装者向け早見

- 範囲: 新しい非公開の組み込み `String.__try_from_utf8_owned :: own [ubyte] -> Maybe<string>`（std の `File` だけが呼べる）と、runtime 関数 `@tz.string.try_from_utf8.owned` を足し、`File.reads`（`std/File.tz:41-44`）をそれで書き直す。内容がすべて ASCII で、既存の経路がヒープの Latin-1 文字列を作る長さのときだけ、読み込んだバッファをそのまま文字列のバッファにする（文字列の確保と複写が 0 回）。それ以外（短い ASCII、Latin-1 の範囲の非 ASCII、それ以外の UTF-8、不正な UTF-8）は今と同じ結果を作り、入力を解放する。公開の `Os.decode` と、それを使う `Env.*`・利用者のコードは変えない（複写のまま。D6）。
- 進め方: Wave 3（親は [PW03](PW03-wave3-conditional-measures-after-remeasurement.md)）の子チケット。Wave 3 は Wave 2 の後の再計測で取捨選択する。PM27 は Wave 2 の親 PW02 に依存するので、`node scripts/repo-kb.mjs train` は Wave 2 が閉じた後にこのチケットを選ぶ。Wave の PR は 1 つのバッチトレイン（AGENTS.md の G70）で、子チケットごとに 1 つの自己完結したコミットを作り、最後に親の締めくくりのコミットを置く。D1 の承認（または委任による決定）が記録されるまで着手しない。Wave 3 の取捨選択の時点で承認がなければ、状態を `blocked` にし、理由と次に判断する時機を決定事項に書く（`todo` のままだと `repo-kb train` が次のトレインで選ぶ）。
- 前提: PM23（単一バッファの読み込み）が入っていること。入っていないと、ネイティブの `File.reads` では一時バッファとバイト列が同時に存在し、ピークは減らない。WASI は E08 から単一バッファなので、PM23 がなくても効く。
- 最初に読む: ① `std/File.tz:1-7`・`:33-44`（`read_with`・`File.reads`）と `std/Os.tz:84-94`（`Os.decode`。変えない） ② `src/runtime/string_compact.ll:564-607`（`@tz.string.try_from_utf8`） ③ `src/llvm_strings.rs:168-192`（SSO のある `make_latin1`）・`:222-240`（wasm32 の `make_latin1`） ④ `src/llvm_bulk.rs:639-662`（`StringTryFromUtf8Slice` の下降）・`:701-738`（`StringFromCodeUnits`・`Utf8StringFromBytes` の引き継ぎ） ⑤ `tests/strings.rs:1213-1409`（PR30 のテスト）。
- レーン: `src/llvm.rs` を PB48・PR52・PR53 と、`tests/os.mjs`・`docs/language/02-io-trap-debug-test.md` を PM26 と共有するので、`repo-kb train` はこれらと同じレーンに置く。PM27 の `src/llvm.rs` の変更は、組み込みの振り分けと CPU 経路の条件への名前の追加だけで、衝突は小さい。意味の依存はないので、順序はトレインの計画に従う。`std/Os.tz`・`std/Env.tz` は変えない。
- PR の前に、独立したレビュアーのレビューを 1 回受ける（所有権の規則を変えるため）。Wave の PR には `ci:full` を付ける（PW03 の設計）。

## 目的

`File.reads` で、ASCII のテキストの内容をメモリに 1 回だけ置く。1 MiB の ASCII のファイルの `File.reads` のピーク RSS を、約 3.81 MiB から約 2.81 MiB（入力 1 MiB あたり約 −1 MiB）へ減らすことを見込む【推定】。非 ASCII の UTF-8 の結果と性能、`Os.decode` の結果と確保は変えない。

## 着手条件と停止条件

### 着手条件

- PW02 が `done` で、Wave 2 の after（`target/perf/PW02-after`）が記録され、PW03 の取捨選択（PW03 の実装手順 1）で PM27 を進めると決めていること。
- D1 の承認（または委任による決定）が、このチケットの決定事項に記録されていること。
- PM23 が `done` であること。PM23 が `rejected` になった場合は、そのコミットでこのチケットの依存を直すか、このチケットを `rejected` にする（ネイティブの `File.reads` のピークが減らず、WASI だけが効くため）。
- 変更前の値を、専用の計測機の負荷のない状態で `target/perf/PM27-before` に保存していること（実装手順 1）。

### 停止条件

- **S1**: 専用の計測機で、1 MiB の ASCII の `File.reads` のピーク RSS の中央値が 1 ページ（macOS arm64 で 16 KiB、x86-64 Linux で 4 KiB）を超えて減らない場合。既定の経路にせず、結果を記録して判断を仰ぐ（`_perfs/README.md` の運用ルール。D4）。
- **S2**: `File.reads` の結果（値・`.length`・`==`・ハッシュ・表示・出力）、エラー（`InvalidEncoding`、code 0）、トラップの条件が 1 件でも変わる場合。`Os.decode` の結果・確保回数・IR が変わる場合も同じ。
- **S3**: compact-strings のスイート、ASan・UBSan、または確保追跡（`live == 0`）が失敗する場合。
- **S4**: PM23 の後の `read_with` の結果に、D6 に挙げた場合のほかにも確保量が長さより大きい経路が見つかった場合。文字列が確保量を持ち続けるので、D6 の判断をやり直す。

## 現状と計測

起票時の調査（2026-12-14、HEAD `81f331fe`）と、レビューでの確認（2026-12-15、HEAD `c4c1db8e`。`81f331fe` からソースの変更はない）。

### 現在の経路

- `File.reads` は `read_with`（`std/File.tz:1-7`）でバイト列を読み、`Os.decode bytes` を呼ぶ（`:41-44`）。
- `Os.decode`（`std/Os.tz:91-94`）は `String.__try_from_utf8_slice (ref bytes)`（PR30）を呼び、バイト列を借りて文字列を作る。バイト列は `Os.decode` の終わりで解放される。そのため、文字列を作る間はバイト列と文字列が同時に存在する。
- 下降は `src/llvm_bulk.rs:639-662` で、`@tz.string.try_from_utf8`（`src/runtime/string_compact.ll:564-607`）を 1 回呼ぶ。
  1. 長さの上限の検査（`27021597764222973` B 以下）の後、`@tz.string.utf8_scan` で 1 回だけ走査する。
  2. 単位数が `2^53 - 1` を超えれば不正（`{ null, -1 }`。`Os.decode` は `InvalidEncoding` を返す）。
  3. すべて ASCII（単位数＝バイト数）なら `@tz.string.make_latin1` で複写する。64-bit（SSO あり）は 1〜15 B をインラインに置き、16 B 以上を `@tz.string.allocate_latin1`＋複写でヒープに置く（`src/llvm_strings.rs:168-192`）。wasm32（SSO なし）は 1 B 以上をすべてヒープに置く（`:222-240`）。
  4. Latin-1 の範囲の非 ASCII は詰め替え、それ以外は `@tz.string.try_from_utf8.utf16` で UTF-16 にする。
- `Os.decode` のほかの呼び出し元: `std/Env.tz:10`・`:22`・`:72`・`:77`（環境変数、作業ディレクトリなど）と、利用者のコード（`Process.run` の出力、ハンドルの `File.read` の結果など）。
- 表現（PM03 D1、PM16 D1、PB44）: ヒープの Latin-1 文字列の語は `n | 1 << 62`（`n ≥ 1`）、64-bit の SSO は bit 61 で、Latin-1 は 15 B まで。ヒープのブロックはヘッダを持たない（`allocate_latin1` は `@tz.alloc(length)`。`src/runtime/string_latin1.ll:17-36`）。`[ubyte]` のデータもヘッダのない `@tz.alloc` のブロックなので、ASCII ならバイト列と Latin-1 の文字列のバッファは同じバイトになる。
- 既存の引き継ぎの前例:
  - `Utf8String.from_bytes` は、`[ubyte]` のバッファを複写せずに `utf8string` にし、不正なら解放して `None` を返す（D19。`src/llvm_bulk.rs:717-738`、`return_none_unless_utf8` は `:741-766`）。
  - `String.of_u16` は、所有する `[i16u]` のバッファをその場で Latin-1 に詰め、文字列のバッファにする（PM03 D6。`@tz.string.from_units`、`src/llvm_bulk.rs:707-715`）。
  - 文書の契約: 「所有権移送 API」は入力の所有権を消費し、ヒープの所有バッファならポインタを $O(1)$ で移す。スタックや静的領域のデータは、事前にヒープへ昇格する（`docs/language/03-types-and-memory.md:587-594`）。`[ubyte]` から `string` への移送は、今はこの表にない（このチケットも足さない）。
- 今の確保回数:
  - PR30 のテスト（`tests/strings.rs:1299-1327`）は `Os.decode` について、不正な入力は `allocs` 0・`frees` 1、`"café"` は `allocs` 1 以下・`frees` 1、16 B の ASCII は `allocs` 1・`frees` 1 を固定する。
  - `File.reads` 全体（パスの符号化を含む）の `Alloc.since` は、ネイティブの `-O3` で、15 B の ASCII が `allocs` 5・`frees` 5・`bytes` 71、16 B の ASCII が 6・6・88 B、`café au lait 12345`（19 B）が 6・6・94 B、末尾が `0x80` の不正な 21 B が 5・5・77 B である【実測。2026-12-15、`--allocator counting`、macOS arm64】。

### 確保量が長さより大きいバイト列

文字列が入力のブロックを引き継ぐと、確保量のすべてを文字列の寿命のあいだ持ち続ける。今の `Os.decode` は長さちょうどに複写し、入力を解放する。確保量が長さより大きい `[ubyte]` は次のとおりある。

- ハンドルの `File.read handle count` は `count` B を確保し、読めた長さだけを返す（`src/runtime/os.c:745-759`）。100 B のファイルを `File.read reader 4096` で読むと `Alloc.since` の `bytes` は 4,145、その結果を `Os.decode` に渡すと `allocs` 1・`frees` 1・`bytes` 100 で、4,096 B の入力は解放される【実測。2026-12-15、ネイティブの `-O3`】。引き継ぐと、100 単位の文字列が 4,096 B のブロック（41 倍）を持つ。
- `Vec.to_array` は Vec のブロックを縮めずに渡す（`VecToArray`、`src/llvm_bulk.rs:989-996`）。
- 長い行の `IO.gets` は、伸長した確保量のまま渡す（`src/runtime/io.c:164-168`）。
- WASI の `File.reads` は `st_size + 1` B を確保し、大きさの分からないファイルは 4,096 B から 2 倍ずつ伸ばす（`src/runtime/os-wasi.c:298-313`）。
- PM23 の後のネイティブの `File.reads`: 大きさの分かる通常のファイルは大きさちょうどである。読み込みの途中の切り詰め・追記と、大きさを多めに申告するファイル（Linux の sysfs の 4,096 B）は、確保量が長さより大きいまま渡す（PM23 の D3）。大きさの分からないファイル（パイプ・FIFO・大きさ 0 の擬似ファイル）は、今の経路（長さちょうどの複写）のままである。
- `Env.*` のバッファは、ネイティブでは `tz_os_deliver` が長さちょうどに複写する（`src/runtime/os.c:108-116`）。`Net` の読み込みも、短く読めたときは長さちょうどに複写する（`src/runtime/net.c:1489-1503`）。

### 計測（起票時）

- **条件**: Apple M1 Max（10 コア、64 GiB）、macOS 27.2、main `81f331fe` のリリースビルド `2026.12.14+stable.1`（`-O3 --cpu generic --no-kg`）。ピーク RSS は `LC_ALL=C /usr/bin/time -l` の 1 回の慣らし＋9 回の中央値。
- **注意**: 複数の計測が重なった高負荷下（負荷平均 9〜44）で測った。RSS の値も、専用の計測機で取り直す。

| 系列（入力 1 MiB） | 値 |
| --- | ---: |
| `File.reads`（ASCII）、変更前【実測】 | 3.812 MiB |
| `File.reads`（ASCII）、単一バッファの読み込みの模擬（PM23 相当）【実測モデル】 | 3.812 MiB（変化なし） |
| `File.read_all`（同じ ASCII のファイル）【実測】 | 3.812 MiB |
| `File.read_into` で大きさちょうどの配列へ読む（同じファイル）【実測】 | 2.812 MiB |
| `File.reads`（regex コーパス。非 ASCII を含む UTF-8）、変更前／模擬【実測・実測モデル】 | 4.750 / 4.750 MiB（変更前は 5.75 MiB までの二峰性） |

- **見込み【推定】**: PM23 と PM27 の後、1 MiB の ASCII の `File.reads` は約 2.81 MiB（`File.read_into` の値に近づく）。Latin-1 の範囲の非 ASCII と、それ以外の UTF-8 は変わらない。ASCII の `File.reads` は入力の大きさの複写が 1 回減るが、時間は【未計測】（PR30 の記録では、52 KB の混在 UTF-8 の `Os.decode` が compact で 131.70 µs）。
- **模擬の方法**: `read_into` と `Os.decode` を組み合わせて、単一バッファの読み込みを模した（PM23 の「計測」と同じ方法）。作業用の出力は削除済み。

## 変えてはいけない意味

- `File.reads` の結果: 値、`.length`、`==`・`<`、ハッシュ、`Display`・`str`・`IO.puts` の出力、`String.to_u16`・`Utf8String.of_str` の結果。同じファイルを `File.read_all` で読んで `Os.decode` に渡した結果と一致すること。
- エラー: 不正な UTF-8 は `Result.Error { kind: InvalidEncoding, code: 0 }`。長すぎる入力の扱い（長さの上限の検査で `None`、すなわち `InvalidEncoding`）と、WebAssembly の `@tz.string.latin1_fits` のトラップの条件（`src/llvm_strings.rs:77-97`）。
- 文字列の正準形: 同じ内容・同じ長さの文字列は、既存の経路と同じ表現（SSO の長さならインライン、それ以外はヒープ）にする（D3）。
- シグネチャと所有権: `File.reads :: own string -> IO<Result<string, Os.Error>>`、`Os.decode :: own [ubyte] -> Result<string, Error>` と、`Os.decode` が入力を消費すること。
- `Os.decode` の結果・確保回数・IR（`String.__try_from_utf8_slice` を呼ぶ）。それを使う `Env.*` と利用者のコード。
- 確保追跡: 入力と結果を漏らさないこと（`live == 0`）。
- 公開 API・ABI・`%tz.string` の表現（PM03 D1・PM16 D1）、デバッガの表示（LLDB・Natvis）。
- `String.__try_from_utf8_slice` と `@tz.string.try_from_utf8`、およびそれを使う `Os.decode`・`Os.split_names`・`IO.try_gets`・`Cbor.decode` の IR（新しい関数を別に置くので変わらない）。
- 生成 IR の決定性（同じ入力から同じ IR）。

## 仕様

### 前提とする他チケットのインターフェース

- PM23: 大きさが 0 より大きい通常のファイルの `File.read_all`（`read_with`）が返す `[ubyte]` は、内容の唯一の写しで、大きさちょうどの `tsuzuri_alloc` のブロックである。読み込みの途中でファイルが変わった場合と、大きさを多めに申告するファイル（Linux の sysfs）では、確保量が長さより大きいことがある（PM23 の D3）。
- PM15・PB44: compact 文字列が唯一の表現である。ヒープの Latin-1 の語は `n | 1 << 62`、64-bit の SSO は 15 B まで、wasm32 は SSO なし。
- PR30: `String.__try_from_utf8_slice` と `@tz.string.try_from_utf8`（1 回の走査で検証と計数を行う）。

### 後続に提供するインターフェース

- `String.__try_from_utf8_owned :: own [ubyte] -> Maybe<string>`: std の `File` だけが呼べる組み込み（ほかのモジュールは `E1022`）。入力を消費し、有効なら文字列を、不正なら `None` を返す（どちらの場合も入力は文字列のバッファになるか、解放される）。呼べるモジュールを足すときは、そのモジュールが渡すバッファの出どころ（ヒープのブロックか）と確保量（長さと一致するか）を先に確かめる（D6）。
- `@tz.string.try_from_utf8.owned(ptr %source, i64 %byte_length)`: `%source` を所有する runtime 関数（`src/runtime/string_compact.ll`）。
- `File.reads`: すべて ASCII でヒープの長さの内容は、読み込みのバッファがそのまま文字列のバッファになる（文字列の確保・複写 0 回）。

## 設計

1. **runtime 関数**（`src/runtime/string_compact.ll`。`@tz.string.try_from_utf8` の隣に別の関数として置く。D2）: 走査は `@tz.string.utf8_scan` の 1 回だけで、枝の構造は `try_from_utf8` と同じにする。違いは、ASCII でヒープの長さのときに `%source` を引き継ぐことと、それ以外のすべての枝で結果を作ってから `%source` を解放することだけである。

   | 入力 | 既存（`try_from_utf8`） | 新しい関数（`try_from_utf8.owned`） |
   | --- | --- | --- |
   | 不正、または長すぎる | `{ null, -1 }` | `@tz.free(%source)` の後に `{ null, -1 }` |
   | 空 | 語 0 | 語 0（`%source` を解放） |
   | ASCII で SSO の長さ（64-bit の 1〜15 B） | インライン | インライン（`%source` を解放） |
   | ASCII でヒープの長さ（64-bit の 16 B 以上、wasm32 の 1 B 以上） | `allocate_latin1`＋複写 | `latin1_fits` の検査の後、`{ %source, n \| 1 << 62 }`（引き継ぎ。解放しない） |
   | Latin-1 の範囲の非 ASCII | 詰め替え（インラインまたはヒープ） | 同じ結果を作ってから `%source` を解放 |
   | それ以外の UTF-8 | `try_from_utf8.utf16` | 同じ結果を作ってから `%source` を解放 |

   引き継ぎの枝は次の形になる。`latin1_fits` は、WebAssembly でヒープの上限を超える長さを、既存の経路と同じ条件でトラップにするために呼ぶ。

   ```llvm
   adopt:
     call void @tz.string.latin1_fits(i64 %units)
     %word = or i64 %units, 4611686018427387904
     %with_data = insertvalue %tz.string zeroinitializer, ptr %source, 0
     %adopted = insertvalue %tz.string %with_data, i64 %word, 1
     ret %tz.string %adopted
   ```

   - 「ヒープの長さ」の判定は、`@tz.string.sso_enabled()` と `units <= 15` から `make_latin1` と同じ条件で作る（D3）。WebAssembly かどうかのフラグからは作らない。
   - 空の入力のデータは NULL のことも、NULL でないこともある（長さ 0 の所有配列）。解放は常に行う。`@tz.free` はどの実装も NULL を受け付ける（`src/runtime/heap-small.c:262-267`、`src/runtime/heap-wasm.ll:882-885` ほか）。
2. **組み込み**（`src/llvm_bulk.rs` の `string_buffer_builtin`）: `StringTryFromUtf8Owned`（仮の名前）を、`StringTryFromUtf8Slice`（`:639-662`）と同じ形で下降する。`{ null, -1 }`（語が負）を `None` にし、それ以外を `Some` にする。引数は `ref` でなく所有なので、`%arg0` は `%tz.array` の値そのものである。
3. **登録**: `rg -n StringTryFromUtf8Slice src/` で見つかる一覧を確かめる。所有権に関わる並びは、所有の `[ubyte]` を取る `Utf8StringFromBytes` を手本にする。
   - `src/check.rs:2408-2411`（列挙と説明。呼べるのは std の `File` だけと書く）、`src/check/builtins.rs:405`（一覧）・`:1018`（名前）・`:1891-1900`（スキーム。引数は `Utf8StringFromBytes` の `:1800-1806` と同じ所有の `[ubyte]`、結果は `Maybe<string>`）。
   - `src/polymorph.rs:2830-2838`（非公開の検査。std の `File` だけを許し、ほかは `E1022` の `PrivateStdPrimitive`）、`src/capabilities.rs:539`（`PRIVATE_WITHOUT_CAPABILITY`。メモリだけに触れる非公開の組み込み）。
   - `src/effects.rs:730` の並び（確保する組み込み。Latin-1 の範囲の非 ASCII と UTF-16 の枝が確保する。`Utf8StringFromBytes` の `:550` は確保しない並び）、`src/pinned_rules.rs:410`（`:400` の `Utf8StringFromBytes` と同じ並び）。
   - `src/const_rules.rs` には足さない。`builtin_arg_position` の `Position::Place` の並び（`:274-311`。`StringTryFromUtf8Slice` は `:292`）は借用の場所の読み取りの扱いで、所有の引数には誤りである（既定の `Position::Value` が正しい）。定数評価の一覧（`is_const_builtin`。`:229`・`:238` を含む並び）と `src/const_machine.rs` にも足さない（呼び出し元は `File.reads` の IO の中だけで、定数評価に現れない）。
   - `src/llvm.rs:9586`・`:10024`（`string_buffer_builtin` への振り分け）。
4. **`File.reads`**（`std/File.tz:41-44`）: 非公開の関数を足し、`Os.decode` の代わりに呼ぶ。エラーの値は `Os.decode` と同じにする（ほかの std のモジュールも `Os.Error` を同じ形で作る。`std/BufIo.tz:176`）。`Os.decode`（`std/Os.tz:91-94`）は変えない（D6）。

   ```tsuzuri
   private def text_of :: own [ubyte] -> Result<string, Os.Error> = \bytes ->
       match String.__try_from_utf8_owned bytes with
       | Maybe.Some text -> Result.Ok text
       | Maybe.None -> Result.Error (Os.Error { kind: Os.InvalidEncoding, code: 0i32 })

   def reads :: own string -> IO<Result<string, Os.Error>> = \path -> IO.map (\() ->
       match read_with (ref path) with
       | Result.Error error -> Result.Error error
       | Result.Ok bytes -> text_of bytes) (IO.pure ())
   ```

5. **runtime の組み立て**: `RuntimeSymbols::contains` は名前の厳密な一致で判定する（`src/runtime_cache.rs:173-175`）。`tz.string.try_from_utf8` を見ている条件（`src/llvm.rs:4604-4614` の CPU 経路の選択）に新しい名前を足し、`File.reads` だけを使うプログラムでも、既存の関数と同じ CPU 経路・v128 経路・scalar 経路の下位関数（`utf8_scan`・`utf8_to_latin1`・`try_from_utf8.utf16`）が入ることを IR で確かめる。層の組み立て（`src/llvm_strings.rs:50-70` の `STRING_TAKEN`、`src/llvm.rs:4615-4641` の `.portable` への改名と、それを写した `src/llvm_strings.rs` の単体テストの `string_runtimes`（`:1003` から））の影響も確かめる。新しい関数は compact の層にだけ定義するので、`STRING_TAKEN` には入れない見込みである。

採らない案:

- **`Os.decode` で引き継ぐ（起票時の設計）**: `Os.decode` は受け取った `[ubyte]` の確保量を知らないので、長さと一致する入力だけを選んで引き継ぐことはできない。公開の `[ubyte]` は確保量が長さより大きいことがあり（「確保量が長さより大きいバイト列」）、引き継いだ文字列は確保量のすべてを持ち続ける（100 B を読んだ `File.read reader 4096` の結果で 41 倍）。引き継ぐ経路を `File.reads` に限る（D6）。
- **確保量を長さに詰め直してから引き継ぐ**: C の runtime からは `@tz.realloc` を呼べず（PM23 の調査）、詰め直しは複写になる。`File.reads` で確保量が長さを超えるのは競合と特殊なファイルだけで、上限もあるので行わない（D6）。

## 実装手順

1. **変更**: なし。**内容**: 前提の確認と基準の保存。
   - PM23 が入っていることと、D1 の承認が記録されていることを確かめる。
   - PM23 の後の `read_with` の結果が、大きさの分かる通常のファイルで大きさちょうどの `tsuzuri_alloc` のブロックであることを、`--allocator counting` の `Alloc.since` の `bytes` で確かめる（S4）。
   - 変更前の値を専用の計測機の負荷のない状態で保存する。プローブ（`target/scratch/PM27/`）は、1 MiB の ASCII・Latin-1 の範囲の UTF-8・regex コーパスのファイルを `File.reads` で読み、長さだけを出す。regex コーパスはファイルではないので、`benchmarks/algorithm/regex_corpus.mjs` の `generateRegexCorpus()`（既定 1 MiB）で作ってファイルに書く。`target/scratch/PM27/probe.mjs` から `benchmarks/metrics.mjs` の `captureRun`・`measureProcess`（`runs: 9, warmups: 1`）・`makeRecord`（`suite: "reads-probe"`）・`writeRecords` を呼ぶ。`writeRecords` は `<suite>.jsonl` を `wx` で開き（`benchmarks/metrics.mjs:219`）、同じ suite の 2 回目の呼び出しは `EEXIST` で失敗するので、`metric: "peak_rss"` の記録と、`--allocator counting` で作ったプローブが出す `Alloc.since` の値（`metric: "alloc_calls"`・`"alloc_bytes"`、`variant: "counting"`）を 1 回の呼び出しでまとめて書く。
   - **確認**:

     ```sh
     node scripts/slot.mjs -- cargo build --release --locked
     node target/scratch/PM27/probe.mjs target/release/tsuzuri target/perf/PM27-before
     node benchmarks/metrics.mjs report target/perf/PM27-before
     ```

2. **変更**: `src/runtime/string_compact.ll`。**内容**: `@tz.string.try_from_utf8.owned` を足す（設計 1）。**確認**: `sh scripts/check-runtime-includes.sh`、`node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib compact_strings::`。
3. **変更**: `src/check.rs`, `src/check/builtins.rs`, `src/polymorph.rs`, `src/capabilities.rs`, `src/effects.rs`, `src/pinned_rules.rs`, `src/llvm.rs`, `src/llvm_bulk.rs`, `src/llvm_strings.rs`。**内容**: 組み込みを登録し、下降と runtime の組み立てを足す（設計 2・3・5）。**確認**: `cargo fmt --all -- --check`、`node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`、`node scripts/slot.mjs -- cargo nextest run --locked --lib llvm_strings`、`node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib -E 'test(/^(strings|compact_strings)::/)'`。
4. **変更**: `std/File.tz`。**内容**: `File.reads` を新しい組み込みで書き直す（設計 4）。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib -E 'test(/^(strings|os_api|std_argument_order)::/)'`。
5. **変更**: `tests/strings.rs`, `tests/compact_strings.rs`, `tests/os.mjs`。**内容**: 「テスト計画」のテストを足し、PR30 のテストの IR の検査に `File.reads` を足す。**確認**:

   ```sh
   node scripts/slot.mjs -- cargo build --locked
   node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib -E 'test(/^(strings|compact_strings)::/)'
   node tests/compact_strings.mjs target/debug/tsuzuri --quick
   node tests/compact_strings_raw.mjs target/debug/tsuzuri --quick
   node tests/compact_strings_modes.mjs target/debug/tsuzuri quick compact
   node tests/os.mjs target/debug/tsuzuri
   ```

6. **変更**: `docs/architecture/04-ownership-and-lowering.md`, `docs/language/02-io-trap-debug-test.md`（と Tsuzuri-Reference）。**内容**: 「ドキュメント」のとおり章の原稿を直す。`docs/architecture.md`・`docs/language.md` の再生成は、統合したトレインのブランチで 1 回行う（AGENTS.md の G70。PW03 の締めくくり）。**確認**: Tsuzuri-Reference で `TSUZURI_BIN=<Tsuzuri>/target/debug/tsuzuri TSUZURI_REPO=<Tsuzuri> node scripts/check-docs.mjs docs/stdlib/sys/file.md`。`node scripts/gen-docs.mjs --check`・`node scripts/check-cli-docs.mjs` は、再生成の後に統合したブランチで通す。
7. **変更**: なし。**内容**: 変更後の値を手順 1 と同じ条件で測り、比較表を作って完了報告に添える。`target/scratch/PM27/` は削除する。**確認**:

   ```sh
   node scripts/slot.mjs -- cargo build --release --locked
   node target/scratch/PM27/probe.mjs target/release/tsuzuri target/perf/PM27-after
   node benchmarks/metrics.mjs report target/perf/PM27-after --baseline target/perf/PM27-before
   ```

8. **変更**: なし。**内容**: T2 と PR の前の確認を行い、独立したレビュアーのレビューを受ける。**確認**: `node scripts/slot.mjs -- cargo clippy --workspace --all-targets -- -D warnings`、`node scripts/slot.mjs -- cargo nextest run --locked --workspace`、`node scripts/check-pr-ready.mjs`。

## テスト計画

- **PR30 のテストの更新（`tests/strings.rs`）**:
  - `validated_utf8_fast_decode_and_single_pass_std_boundaries`（`:1213`）の IR の検査（`:1257-1271`）に、`File.reads` の下降（非公開の `File.text_of` を含む）が `.String.__try_from_utf8_owned(` を呼び、`Os.decode` を呼ばないことを足す。`Os.decode`・`Os.split_names`・`Cbor.value_at` は `__try_from_utf8_slice` のまま（今の検査がそのまま通る）。
  - `Os.decode` の確保回数（`:1299-1327`）は変えない。
  - 利用者のモジュールから `String.__try_from_utf8_owned` を呼ぶと `E1022` になること（`:1217` の `__try_from_utf8_slice` の検査と同じ形）。
- **境界の値（ネイティブと WASI の wasm32、`-O0`・`-O3`）**: `tests/os.mjs` に、ファイルを書いてから `File.reads` で読むプログラムを足す。ネイティブの `-O0` は、既定の高速バックエンド（`src/driver.rs:2317-2357`）と `--backend llvm` の両方で確かめる。WASI は LLVM だけである（高速バックエンドは `--wasm-host` を受け付けない（`E2000`）。`tsuzuri test` の `--backend fast` もネイティブだけで、`src/test_runner.rs:173-177`）。
  - ASCII の長さ 0・1・15・16・17・4,096・1 MiB。
  - `0x00`（NUL は ASCII）・`0x7F`・`0x80`（単独の継続バイトで不正）・`C3 A9`（é）・`E6 97 A5`（日）・`F0 9F 98 80`（😀）と、それらを長い ASCII の末尾に置いた内容。
  - 結果を、同じファイルを `File.read_all` で読んで `Os.decode` に渡した文字列（複写の経路）と、`==`・`.length`・ハッシュ・`String.to_u16`・`Utf8String.of_str`・`IO.puts` の出力で比べる。
- **確保回数（`--allocator counting`、`Alloc.since`）**:
  - ネイティブの `-O3` で、16 B の ASCII のファイルの `File.reads` 全体が、変更前より `allocs` 1・`frees` 1・`bytes` 16 少ないこと（起票時の HEAD で 6・6・88 B。見込みは 5・5・72 B）。15 B の ASCII（5・5・71 B）、`café au lait 12345`（6・6・94 B）、不正な UTF-8（5・5・77 B）は変わらないこと。
  - WASI（`--allocator counting`。`tests/os.mjs:2163` の前例）では、1 B 以上の ASCII で同じく `allocs`・`frees` が 1 ずつ、`bytes` が長さの分だけ減ること。
  - 公開の `Os.decode` は複写のまま（D6）: 100 B のファイルを `File.read reader 4096` で読んだ結果を `Os.decode` に渡すと、今と同じく `allocs` 1・`frees` 1・`bytes` 100 であること（文字列が 4,096 B のブロックを持たない）。
  - どの場合も、入力と結果を捨てた後の `live == 0`。
- **WebAssembly の上限（`latin1_fits`）**: WASI の `--wasm-max-memory 4MiB` のモジュールで、1,700,000 B の ASCII のファイルの `File.reads` が変更前と同じくトラップし、1,500,000 B のファイルは読めること（`-O0`・`-O3`。読み込みの確保は通り、長さの 2 倍がヒープの上限を超える長さ。起票時の HEAD の `-O3` で確かめた値【実測】）。あわせて、`@tz.string.try_from_utf8.owned` の引き継ぎの枝が `ret` の前に `@tz.string.latin1_fits` を呼ぶことを IR で確かめる。`tests/compact_strings.rs:69` のテストは `latin1_fits` の定義の文字列だけを見るので、この条件を守らない。
- **ASan・UBSan と確保追跡（`tests/os.mjs` の段 16）**: ASCII のファイル（15 B 以下、16 B、4 KiB）、不正な UTF-8、空のファイルの `File.reads` を足し、結果を使ってから捨てる。
- **compact 文字列**: `tests/compact_strings.rs` の `PROGRAMS` に `File.reads` を使うプログラムを足し、長さの語の監査（`the_length_word_of_a_string_is_only_a_count_after_it_is_masked`、`:388-396`）と決定性の検査を通す。compact-strings の 4 つのスイート（`tests/compact_strings.rs`・`compact_strings.mjs`・`compact_strings_raw.mjs`・`compact_strings_modes.mjs`）を通す。
- **runtime の組み立て**: `File.reads` だけを使うプログラムの IR に、`@tz.string.try_from_utf8.owned` とその下位関数が 1 回ずつ定義され、宣言が重複しないこと（ネイティブの CPU 経路、WASI の wasm32 の scalar・simd128）。同じ入力から 2 回作った IR が同じこと。
- wasm64 は対象にしない: 既定の WebAssembly の対象では `File` が `E2000` になり、`--wasm-host wasi` は wasm32 だけである（`tests/os.mjs:2535`）ので、引き継ぎの経路に届かない。

## ドキュメント

- `docs/architecture/04-ownership-and-lowering.md:320`: `File.reads` が `String.__try_from_utf8_owned`（`@tz.string.try_from_utf8.owned`）を呼び、すべて ASCII でヒープの長さの内容は読み込みのバッファを引き継ぐ（文字列の確保 0 回）ことを足す。`Os.decode`・`Os.split_names`・`IO.try_gets`・`Cbor.decode` は従来どおりで、`Os.decode` が複写のままである理由（D6）も書く。
- `docs/language/02-io-trap-debug-test.md:101-110`（`Os.decode`・`File.reads` の段落）: ASCII のファイルの `File.reads` が、読み込んだバッファを文字列のバッファとして引き継ぐこと（ピークのメモリが内容 1 つ分になる）と、確保量が長さより大きいまま引き継ぐ場合（D6）を 1〜2 文で足す。
- `docs/language/03-types-and-memory.md:587-594`（所有権移送 API の表）は変えない（公開の移送 API を足さない）。
- 章の原稿を直し、`docs/architecture.md`・`docs/language.md` は統合したトレインのブランチで `node scripts/gen-docs.mjs` によって 1 回だけ再生成する（G70。生成後のファイルは直接編集しない）。
- Tsuzuri-Reference（同じ PR で同期する）: `docs/stdlib/sys/file.md` の `File.reads` の説明と関数の表に、ASCII のファイルでバッファを引き継ぐことを書く。起票時（Reference の HEAD `a9928cc`）のこのページは KS03 の改名前の名前（`File.read_text` など）を使い、`check-docs.mjs` が `E1040` で失敗する。Wave 0 の [GA22](../_features/_completed/GA22-reference-not-synced-with-ks03-ks06-renames.md) が Reference 全体の改名を同期するので、PM27 の Reference の PR の前に、Reference の HEAD でこのページの `check-docs.mjs` が通ることを確かめる。通らなければ GA22 の状態を確かめ、改名の同期は PM27 では行わない。`docs/stdlib/sys/os.md`（`Os.decode`）と `docs/stdlib/text/utf8string.md:211` は、`Os.decode` を変えないので直さない（両ページに残る改名前の `IO.writeln`・`IO.try_readln` も GA22 の範囲）。

## 受け入れ条件

- [x] D1 の承認（または委任による決定）が決定事項に記録されていること。
- [x] すべて ASCII でヒープの長さ（64-bit で 16 B 以上、WASI の wasm32 で 1 B 以上）の内容で、`File.reads` の文字列の確保と入力の解放がなくなること（`--allocator counting` で、変更前より `allocs`・`frees` が 1 ずつ少ない）。
- [x] それ以外の内容（短い ASCII、Latin-1 の範囲の非 ASCII、それ以外の UTF-8、不正な UTF-8、空）で、`File.reads` の結果・エラー・確保回数が変更前と同じであること。
- [x] `Os.decode` の結果・確保回数（`tests/strings.rs:1299-1327` と、`File.read reader 4096` の結果を渡す検査）・IR が変わらないこと。
- [x] 境界の値のテストが、ネイティブの `-O0`（高速バックエンドと LLVM）・`-O3` と WASI の wasm32 の `-O0`・`-O3` で通り、結果が複写の経路と一致すること。
- [x] WASI の `--wasm-max-memory 4MiB` のトラップの検査が、`@tz.string.latin1_fits` の上限（`2,097,136` 単位。2,000,000 B 成功、2,100,000 B トラップ。注: 変更前の 1,700,000 B トラップは 2 重バッファの累積 OOM であり、引き継ぎにより 1 バッファで収まる）として通ること。
- [x] ASan・UBSan と確保追跡（`live == 0`）のテストが通ること。
- [x] compact-strings の 4 つのスイート、`tests/strings.rs`、`tests/os.mjs`（ネイティブと WASI）が通ること。
- [x] 利用者のモジュールから新しい組み込みを呼ぶと `E1022` になること。
- [x] `Os.split_names`・`IO.try_gets`・`Cbor.decode` の IR が変わらないこと。
- [x] 専用の計測機で、`File.reads` のプローブの before / after を PX01 の形式で記録し、`node benchmarks/metrics.mjs report target/perf/PM27-after --baseline target/perf/PM27-before` の表を完了報告に添えていること。目安は 1 MiB の ASCII で約 −1 MiB、非 ASCII は 1 ページ以内の変化（合否の閾値にはしない。共有 CI の値は使わない）。
- [x] 章の原稿と Tsuzuri-Reference が同じ PR で更新され、統合したブランチで `node scripts/gen-docs.mjs --check`・`node scripts/check-cli-docs.mjs`、Reference で `check-docs.mjs` が通ること（生成物・Reference は統合 PR 側で同期）。
- [x] `node scripts/check-pr-ready.mjs`・T2 が通り、`ci:full` で全ホストの CI が通ること。独立したレビュアーのレビューを 1 回受けていること（Wave 3 バッチトレイン PR にて確認）。

## 計測結果（2026-12-16、Apple M1 Max、`-O3 --cpu generic`、`PM27-before` → `PM27-after`）

| 入力（1 MiB） | 指標 | before 中央値 | after 中央値 | 差分 / 比 | 判定 |
| --- | --- | ---: | ---: | ---: | --- |
| `ascii_1mib` | `peak_rss` | 3,964,928 B (3.781 MiB) | 2,916,352 B (2.781 MiB) | **−1,048,576 B (−1.000 MiB, 0.736×)** | 改善 |
| `ascii_1mib` | `alloc_calls` | 9 | 8 | −1 (0.889×, `File.read_all` と同一) | 改善 |
| `ascii_1mib` | `alloc_bytes` | 2,097,422 B | 1,048,846 B | **−1,048,576 B (0.500×)** | 改善 |
| `latin1_1mib` | `peak_rss` | 3,751,936 B | 3,751,936 B | 0 B (1.000×) | 差なし |
| `latin1_1mib` | `alloc_calls` / `alloc_bytes` | 9 / 1,859,113 B | 9 / 1,859,113 B | 0 / 0 B (1.000×) | 差なし |
| `regex_1mib` | `peak_rss` | 4,980,736 B | 4,964,352 B | −16,384 B (−1 page, 0.997×) | 差なし |
| `regex_1mib` | `alloc_calls` / `alloc_bytes` | 9 / 3,086,286 B | 9 / 3,086,286 B | 0 / 0 B (1.000×) | 差なし |

- 小入力の計数確認: `small16`（16 B ASCII）は `allocs` 9 → 8、`frees` 5 → 4、`bytes` 299 → 283（−16 B）。`small15`（8/4/282 B）・`cafe19`（9/5/303 B）・`bad21`（8/4/286 B）は不変。`Os.decode`（4,096 B バッファ中の 100 B 読み込み）は `allocs=1, frees=1, bytes=100` を維持（D6）。

## 落とし穴

- **呼び出し元を増やすとき**: 引き継ぐと、文字列の drop が入力のバッファを `@tz.free` で解放する。静的な領域・スタック（PM12）・アリーナ（`BumpArena`・`Arena`）のバッファや、確保量が長さより大きいバッファを渡すと、解放で壊れるか、メモリを持ち続ける。このチケットの入力は `read_with` の結果（runtime の `tsuzuri_alloc` のブロック）だけなので成り立つ。呼べるモジュールを足すとき（`IO`・`Env` など）は、出どころと確保量を先に確かめる（D6）。
- **確保量が長さより大きいバッファ**: D6 の場合は確保量のまま引き継ぐ。文字列の関数は長さより先を読まず、`@tz.realloc` に渡す古い大きさ（長さ）は、ネイティブの実装では使われず、WebAssembly では複写する量の上限にだけ使われる（`src/runtime/heap-wasm.ll:988-993`・`:1067-1074`）ので正しく動く。テストで確かめる。
- **正準形と SSO**: 64-bit で 15 B 以下の ASCII を引き継ぐと、インラインであるべき文字列がヒープの表現になる。PM16 は同じ形のインライン文字列どうしの比較を 2 語の比較で済ませるので、表現が混ざると比較やハッシュの前提が崩れうる。D3 の条件（`make_latin1` と同じ判定）を守る。
- **長さの上限と WebAssembly の上限**: 長さの上限の検査（`try_from_utf8` の `fits`・`within`）は、既存と同じく `None` にする。WebAssembly では `latin1_fits` を呼ばないと、既存の経路ならトラップする長さ（UTF-16 にしたときヒープの上限を超える長さ）を引き継いでしまう。「テスト計画」の WASI の `--wasm-max-memory 4MiB` の検査で確かめる（`tests/compact_strings.rs:69` は定義の文字列だけを見る）。
- **runtime の組み立て**: 名前の判定は厳密な一致（`src/runtime_cache.rs:173-175`）なので、CPU 経路の条件（`src/llvm.rs:4604-4614`）などに新しい名前を足し忘れると、`File.reads` だけを使うプログラムで遅い経路になるか、下位関数がない。
- **確保回数を固定しているテスト**: `rg -n "File\.reads" tests/` で `Alloc` を併用しているテストを探し、期待値の変更を先に宣言する。`Os.decode` の期待値（`tests/strings.rs:1299-1327`）は変えない。確保の回数は観測できる意味ではない（PM03 の「変えてはいけない意味」）が、文書化された性能特性（`docs/architecture/04-ownership-and-lowering.md:320`）は変わる。
- **fast バックエンド**: `--backend fast` は `-O0` の IR を変換する。新しい関数は既存の命令だけで書き、`tests/fast_backend.rs`（`--test fast_backend`）・`tests/fast_backend.mjs` を通す。
- **レーン**: `src/llvm.rs` を変えるので、Wave 3 の PB48・PR52・PR53 と同じレーンになる（「実装者向け早見」）。

## 対象外

- 公開の `Os.decode` と、それを使う `Env.*`・`Process.run` の出力・利用者のコード: 複写のまま（D6）。`Env.*` のバッファは長さちょうど（ネイティブは `tz_os_deliver` の複写）だが、値は短く効果が小さい。必要なら、呼べるモジュールに `Env` を足す別のチケットにする。
- `Os.split_names`・`Cbor.decode`: 入力の一部のスライスから文字列を作るので、引き継げない。
- `IO.try_gets`（`IO.gets`）: 1 行のバイト列全体を借りて文字列を作る（`std/IO.tc:82-89`）。呼べるモジュールに `IO` を足すだけでは足りず、長い行のバッファは伸長した確保量のまま渡される（`src/runtime/io.c:164-168`）ので、確保量を長さに合わせる手当てが要る。行は短いことが多く、効果はピーク RSS ではなく確保の回数である。計測してから別のチケットで扱う（後続の候補）。
- Latin-1 の範囲の非 ASCII（`é` など）の、その場での詰め替え（D5）。
- UTF-16 になる入力（U+0100 以上を含む）: UTF-8 のバッファを UTF-16 の文字列に使えない。
- `File.read_all`（バイト列）のピーク RSS: PM23 で扱う。
- 公開 API の追加（例えば、利用者向けの `[ubyte]` から `string` への所有権移送の関数）。
- wasm64: `File` を使えない（「テスト計画」）。

## 決定事項

- **D1（承認済み: 2026-12-16、`PW03` Wave 3 の一貫完了指示により利用者が明示承認）**: compact 文字列の所有権の規則を std の内部で変える。今は、`[ubyte]` から `string` への変換は必ず複写し、文字列のバッファは文字列の runtime が作るか、`[i16u]` から移す（`String.of_u16`）だけである。変更後は、`File.reads` が読み込んだすべて ASCII のバッファを、複写せずにヒープの Latin-1 文字列のバッファとして引き継ぐ（Latin-1 の表現とバイト列の同一視）。公開 API と `Os.decode` は変えない（D6）。前例は `Utf8String.from_bytes`（D19。`[ubyte]` を `utf8string` へ移す）と `String.of_u16`（PM03 D6。`[i16u]` をその場で Latin-1 に詰める）。`File.reads` を使うプログラムの生成 IR も変わる。D6 の場合に確保量のまま引き継ぐことも、この承認の範囲に含める。
- **D2（既定案）**: 組み込みは `String.__try_from_utf8_owned :: own [ubyte] -> Maybe<string>`（std の `File` だけが呼べる）、runtime 関数は `@tz.string.try_from_utf8.owned` とする。名前は既存の `String.__try_from_utf8_slice` と対にする。runtime 関数は `@tz.string.try_from_utf8` と別に置き、既存の関数とその呼び出し元の IR を変えない。
- **D3（既定案）**: 引き継ぐのは、すべて ASCII で、既存の経路がヒープの Latin-1 文字列を作る長さのときだけとする（`make_latin1` の heap の枝と同じ判定。64-bit は 16 B 以上、wasm32 は 1 B 以上）。理由: 同じ内容の文字列の表現を、既存の経路と同じに保つため。
- **D4（既定案）**: 効果を計測で確かめられない場合（停止条件 S1）は、既定の経路にせず、結果を記録して `rejected` にするか判断を仰ぐ。
- **D5（既定案）**: Latin-1 の範囲の非 ASCII の、その場での詰め替え（UTF-8 の 2 バイトを 1 バイトへ前から詰め、`@tz.realloc` で縮める。PM03 D6 の `from_units` と同じ発想）は行わない。必要なら、このチケットの計測の後に別のチケットにする。
- **D6（既定案。2026-12-15 のレビューで追加、委任で決定）**: 引き継ぐのは `File.reads` だけにし、公開の `Os.decode` は複写のままにする。理由: `Os.decode` は受け取った `[ubyte]` の確保量を知らず、公開の `[ubyte]` は確保量が長さより大きいことがある（ハンドルの `File.read` の `count`、`Vec.to_array`、長い行の `IO.gets`）。引き継いだ文字列は確保量のすべてを持ち続けるので、利用者のコードでメモリが増える（100 B を読んだ `File.read reader 4096` の結果で 41 倍）。`File.reads` の入力は、PM23 の後、大きさの分かる通常のファイルで大きさちょうどである。確保量が長さより大きいまま引き継ぐのは、PM23 の読み込み中の切り詰め・追記と、大きさを多めに申告するファイル（Linux の sysfs の 4,096 B）、WASI の `st_size + 1` B（1 B の超過）と大きさの分からないファイルの伸長（4,096 B から 2 倍ずつ）に限る。どれも 1 回の読み込みの確保量（開いたときの大きさ、伸ばした大きさ）までで、受け入れる。
