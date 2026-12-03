# PB23: macOS ローカル `-g` デバッグビルドにおける debug map（`LC_OSO`）活用と `dsymutil` の遅延・省略

| 項目 | 内容 |
| --- | --- |
| ID | PB23 |
| 分類 | ビルド速度（macOS 上の `-g` デバッグビルド・テストランナー生成の高速化） |
| 優先度 | P2 |
| 規模 | M（オブジェクト永続配置時の debug map 直接デバッグ経路と、配布／明示時のみの `dsymutil` 実行の分離） |
| 依存 | [G16](../../_features/_completed/G16-debugger-experience.md), [PB07](PB07-incremental-codegen.md) |
| 後続 | [PB26](../PB26-debug-map-for-vscode-test-runner-and-run.md)（VS Code のデバッグ起動、`test --index N -g -o`、`run -g`） |
| 関連 | [M15](../../_features/_completed/M15-macos-app-bundle.md), [PB09](PB09-fast-backend-unit-cache.md), [PB12](PB12-test-bench-runner-incremental-cache.md) |
| 状態 | done（2026-12-03。`build` の opt-in の `--debug-map` を実装。既定の `.dwarf` の出力は変えていない。計測と検証は「実装結果（2026-12-03）」） |
| 起票 | 2026-11-30（PB09〜PB16 に続く追加ビルド律速調査に基づく起票） |
| 承認 | D1 は委任による決定で承認済み（2026-12-03。利用者の「設計判断は最善の選択肢を自律的に採用してよい」という依頼による。案 A を、環境変数ではなく `build` の旗 `--debug-map` として採用した。理由は決定事項の D1）。起票時の記載: 要承認: D1（macOS の `-g` ビルドで `<output>.dwarf` サイドカーを常に毎回生成するか、ローカル開発向けオプション／`run -g`／`test -g` で debug map 方式を許すかの利用者向け仕様。D-55 への登録有無を含む） |
| 改善する劣位 | `src/driver.rs:6400-6476` において、macOS の `-g`（`--debug-info`）ビルドは毎回リンク後に外部ツール `dsymutil --flat` を起動し、全オブジェクトの全 DWARF セクションを解析・重複除去・再リンクして単一の `<output>.dwarf` を書き出している。PB07 / PB09 でコード生成とリンク（Apple `ld` で約 80 ms）を高速化しても、大規模プロジェクトの `-g` 周回では **`dsymutil` が毎回全 unit の DWARF を読み直す処理が数秒かかり、リンク段階の新たな支配要因** になる |
| 手本にする既存実装 | macOS の DWARF sidecar 生成と LLDB 検証: `src/driver.rs`（`dwarf_sidecar`・`staged_dwarf`）、`tests/debug_info.mjs`、`tests/debugger.mjs`（`scripts/lldb/tsuzuri_lldb.py`）。macOS `.app` バンドルの dSYM 扱い: `src/app_bundle.rs`（M15）。unit キャッシュ: `src/driver/units.rs`（PB07） |
| 主な影響ファイル | `src/driver.rs`, `src/driver/units.rs`, `src/cache.rs`, `src/main.rs`, `tests/debug_info.mjs`, `tests/debugger.mjs`, `docs/language.md`, `docs/architecture.md`, `docs/benchmarks.md`, `_perfs/README.md` |
| 計測対象 | macOS 上の合成 200・1,000 モジュールおよび `examples/` における `build -O0 -g`（初回および 1 モジュール編集後の再ビルド、`PB07` / `PB09` 併用時を含む）の `tool.clang`・`tool.dsymutil`・全体壁時計時間、ならびに LLDB のブレークポイント停止・変数表示応答時間 |

## 実装者向け早見

- 背景（macOS Mach-O のデバッグアーキテクチャ）:
  - Linux（ELF）ではリンカーが DWARF セクションを実行ファイルへ連結するが、macOS の Apple `ld` は **DWARF を一切コピーせず、各 `.o` ファイルの絶対パスとタイムスタンプだけを Mach-O シンボルテーブルの `N_OSO`（debug map）エントリとして一瞬で記録する**。
  - LLDB は実行ファイルに `.dwarf` / `.dSYM` が無くても、この `N_OSO` が指す `.o` ファイルがディスク上に残っていれば、**ブレークポイントやフレーム検査で必要になったモジュールの `.o` だけからオンデマンドで DWARF を直接読み取る**（macOS 上の Clang・Rust・Swift・Go のローカルデバッグビルドが速い最大の理由）。
  - 現行 Tsuzuri が毎回 `dsymutil --flat` を必須にしていた理由は、`module.o` や `u00000.o` を **ビルド完了と同時に消える一時ディレクトリ（`TemporaryDirectory`）** に書いていたため、そのままではビルド後に `.o` が消えて LLDB が DWARF を見つけられなかったからである！
- 解決の核心:
  - オブジェクトを消えないキャッシュ領域（`<cache>/units/` または単一モジュール用の `<cache>/debug-objects/`）の固定パスからリンクすれば、`dsymutil` を 1 度も走らせなくても LLDB（および VS Code の CodeLLDB / lldb-dap + `tsuzuri_lldb.py`）がそのまま完全な型・変数・行情報でデバッグできる！
  - 一方、他マシンへバイナリを持ち出す配布ビルドや `--emit app`、あるいは `<output>.dwarf` を明示的に求める用途では従来どおり `dsymutil` が必要になるため、モード選択（D1）を明確に設計する。
- 最初に読む: ① `src/driver.rs:5312-5345`・`6400-6476`（`dwarf_sidecar` と `dsymutil` 呼び出し） ② `src/app_bundle.rs`（`.app` バンドルと dSYM） ③ `tests/debugger.mjs`・`scripts/lldb/tsuzuri_lldb.py`。

## 着手時の再検討（2026-12-03）

`main` の `8b1be958` のコードと実測で照合し、次の食い違いと事実を確認して、仕様を下の「決定事項」のとおりに改めた。

1. **行番号**: 早見と「現状と計測」の `src/driver.rs:5312-5345`・`6400-6476`・`6414-6475` は古い。現行の `dwarf_sidecar` は `build_complete`（`src/driver.rs` の 4533 行付近）と PB17 の `finish_pre_analysis_build`（3346 行付近）にあり、`dsymutil --flat` の実行は 5770〜5865 行付近（共有ライブラリと実行ファイルの 2 か所）にある。
2. **DWARF を持つ object は unit の object だけ**: C ランタイム（`runtime.o`）、スタックガード、backtrace、報告先（`oslog-darwin.c`）、数値ランタイムの object は、`-g` のビルドでもデバッグ情報なしでコンパイルされる（G16。`src/driver.rs` の「The runtime has no debug information」）。Apple のリンカーは DWARF のない object を debug map（`N_OSO`）に載せないので、消えない場所に置く必要があるのは、プログラムの IR から作る object だけである。
3. **unit の object の置き場と D2**: `<cache>/units/<鍵>/artifact` は項目を書くとき（`BuildCache::store_files`）の 1 回だけ書かれる。最終使用時刻の更新（`UNIT_TOUCH_MS`、`BuildCache::touch`）は `metadata.json` を rename で置き換えるだけで、`artifact` の `mtime` は変えない。掃除（`evict`）は項目のディレクトリを rename して消す。よって D2（`.o` の `mtime` を変えない）は現行のコードで成り立っていて、変更は要らない。ただし、掃除された unit は同じ鍵で書き直されると `mtime` が変わるので、whole-build cache の実行ファイルを復元する前の生存確認には、パスだけでなく `mtime` の一致が要る。
4. **現行は hit した unit の object を一時ディレクトリへ複写してからリンクしている**（`compile_split_units` の `restored`）。debug map にはその一時パスが入るので、`dsymutil` がビルドの中で必須になっている（早見の説明どおり）。
5. **`.dwarf` を読む側が 3 つある**: ① 公開済みの VS Code 拡張（`vsc/src/core.ts` の `lldbLaunch` が macOS で `target symbols add <program>.dwarf` を無条件に足し、`testRunnerFiles` が `<runner>.dwarf` を数える）。② `tsuzuri run`（トラップの呼び出し履歴を `llvm-symbolizer --obj=<実行ファイル>.dwarf` で解決する。`docs/language.md` の記載どおり）。③ `--emit app`（`src/app_bundle.rs` が `.dwarf` から `Name.app.dSYM` を作る）。既定を変える案 B は、①〜③ をすべて同時に直さないと壊れ、①は公開済みの版には届かない。
6. **計測（手順 1。S3 の判定）**: 下の「実装結果」の表のとおり、`dsymutil` が全体の 10% を超えるのは codegen unit に分割したビルドだけである（1 モジュール編集後の再ビルドで 200 モジュール 21.6%、1,000 モジュール 14.8%）。分割しないビルド（既定の `TSUZURI_CODEGEN_UNITS=single`）は、Clang が全モジュールをコンパイルし直す時間が支配し、`dsymutil` は 2.4〜7.1% で、S3 に当たる。したがって、分割しないビルドの object を消えない場所へ置く経路（早見の `<cache>/debug-objects/`）は作らず、対象を「unit の cache にある object からリンクするビルド」に絞った。
7. **`--no-cache` のテスト計画**: `--debug-map --no-cache` は、キャッシュを使えないほかの場合（キャッシュのディレクトリを開けない、警告のある unit など）と同じく、従来の `dsymutil` と `.dwarf` に戻る（S2）。誤りにはしない。

## 目的

macOS 上でのデバッグ情報付きビルド（`-g`）から毎回の全量 `dsymutil` DWARF リンク待ちを取り除き、1,000 モジュール規模の `-g` 編集〜デバッグ再開ループを `-g` なしビルドと同等の速度（リンク数十 ms のみ）に引き上げる。

## 着手条件と停止条件

### 着手条件

- `G16` と `PB07` が `done` であること。
- D1（既定の挙動とフラグ／環境変数設計）の承認を得ていること（手順 1 の `dsymutil` 所要時間の定量計測と LLDB 動作確認は承認前に行ってよい）。

### 停止条件

- **S1**: `dsymutil` を省いた debug map バイナリに対して、`tests/debugger.mjs`（ブレークポイント・ステップ実行・record の並べ替えフィールド表示・union / niche / list / closure の `tsuzuri_lldb.py` フォーマッタ表示）のどれか 1 つでも失敗する。
- **S2**: キャッシュ GC（`BuildCache::evict`）が、直近ビルドされた実行ファイルが参照している `.o` を即座に消してしまう設計になっている（通常の 30 日・2 GiB LRU で十分保持されるが、`--no-cache` 指定時はキャッシュ先がないため必ず従来どおり `dsymutil` を走らせて自己完結した `.dwarf` を出すこと！）。
- **S3**: 手順 1 の計測で、1,000 モジュールでも `dsymutil --flat` が全体の 10% 未満（例: 50 ms 以下）しかかかっていないと判明した場合（その場合は複雑さを増やす価値がないため、計測結果だけを記録して見送る）。

## 現状と計測

- `src/driver.rs:6414-6475` では、macOS の `-g` 実行ファイルは ① `clang -c`（または `units::build`）で `.o` を生成、② `clang -g` で実行ファイルをリンク、③ `dsymutil --flat <artifact> -o <staged_dwarf>` を実行、の 3 段を毎回直列に通している。
- 合成 200・1,000 モジュールで `-g` を付けたとき、PB07 / PB09 により ① は変更 1 unit のみになるが、③ の `dsymutil` は全 1,019 個の `.o` をすべて開いて全 DWARF DIE をマージするため、モジュール数に比例して増大する。

## 変えてはいけない意味

- LLDB（`tsuzuri_lldb.py` を含む）から見える関数名・ファイル・行番号・ローカル変数・型の DWARF 表現。
- `--no-cache` 指定時および `--emit app`（バンドル配布物）における自己完結したデバッグ情報の生成。
- Linux / Windows / WASM の `-g` 挙動（Mach-O ターゲット以外は一切変わらない）。

## 仕様

### 前提とする他チケットのインターフェース

- `G16`: DWARF 4 出力と `scripts/lldb/tsuzuri_lldb.py`・VS Code デバッグ連携。
- `PB07` / `PB09`: `<cache>/units/` に保持される unit オブジェクト。

### 後続に提供するインターフェース

- macOS における高速デバッグリンク経路（`PB12` の `test --index N -g -o` とも共有可能）。

### モード設計案（D1）

- **案 A（互換性最優先・明示切り替え）**: `build -g` は既存の `<output>.dwarf` 期待テスト・外部ツールとの互換性のため既定で従来どおり `.dwarf` を生成し、`run -g` / VS Code デバッグ起動 / `--split-dwarf`（または環境変数 `TSUZURI_MACOS_DSYM=lazy|always`）で debug map（`dsymutil` 省略）を使う。
- **案 B（開発速度最優先）**: `-O0 -g`（キャッシュ有効かつ `--emit exe`）では永続オブジェクトへの debug map を既定にし、`--emit app`・`--emit shared`・`-O1` 以上・`--no-cache` では `dsymutil` で `.dwarf` / `.dSYM` を生成する。
- 手順 1 の実測と既存テスト（`tests/debug_info.mjs` が `.dwarf` ファイルの存在を直接検査している箇所）の影響範囲を確認したうえで D1 を確定する。

## 設計

1. **永続オブジェクトパスでのリンク**:
   - Apple `ld` はリンカーに渡された `.o` のファイルパス文字列をそのまま実行ファイルの `LC_SYMTAB`（`N_OSO`）に埋め込む。一時ディレクトリの `u00042.o` を渡すと `TemporaryDirectory` 削除後にリンク切れになるため、`<cache>/units/<key>/artifact`（または `<cache>/debug-objs/<hash>.o`）のパスを直接 `objects.rsp` に書いてリンクする。
   - キャッシュの読み取り専用性を守るため、リンカーは `.o` を読むだけで書き換えないことを確認し、パーミッションも保持する。
2. **Whole-build cache との整合**:
   - debug map 方式の実行ファイルは内部に `<cache>/...` のパスを含み、参照先 `.o` の生存に依存する。もし参照先 `.o` のいずれかが GC で消えていた場合は `BuildCache` 復元時に存在確認を行い、欠けていればキャッシュミスとして再生成する。

## 実装手順

1. **変更**: なし（`dsymutil` 時間の計測）。**内容**: 合成 10・200・1,000 モジュールの `build -O0 -g`（単一モジュールおよび `TSUZURI_CODEGEN_UNITS=split`）で `TSUZURI_TIME_PASSES=1` を取り、`tool.clang`（compile / link）と `tool.dsymutil` の時間を `target/perf/PB23-before/` に記録する。**確認**: 停止条件 S3 に該当しない（`dsymutil` が有意な割合を占める）ことを確認し、D1 の案を確定する。
2. **変更**: `src/driver.rs`・`src/driver/units.rs`・`src/cache.rs`。**内容**: 永続キャッシュパス上の `.o` を直接リンクして `dsymutil` を省略する経路（および `--no-cache` 時の自動 `dsymutil` フォールバック、キャッシュ復元時の参照 `.o` 生存確認）を実装する。**確認**: T0・T1 通過。
3. **変更**: `tests/debugger.mjs`・`tests/debug_info.mjs`。**内容**: debug map 経路でビルドした実行ファイルに対し、LLDB バッチでブレークポイント・ステップ実行・`frame variable`（`tsuzuri_lldb.py` による record / union / list / string / closure 表示）が `.dwarf` サイドカー時と完全一致することを検証する。**確認**: `tests/debugger.mjs`・`tests/debug_info.mjs` 通過。
4. **変更**: `docs/language.md`・`Tsuzuri-Reference`（D1 で利用者向け仕様が変わる場合）・`docs/architecture.md`・`docs/benchmarks.md`・`_perfs/README.md`。**内容**: 仕様と計測結果を記録する。**確認**: T2 の全チェック通過。

## テスト計画

- **LLDB 実機デバッグテスト**: `tests/debugger.mjs` を `.dwarf` あり／debug map の双方で走らせ、全出力が一致すること。
- **GC 耐性テスト**: 参照先 `.o` の 1 つを手動削除した後に同じビルドを実行した際、壊れた debug map バイナリを返さず再生成すること。
- **`--no-cache` テスト**: `--no-cache -g` では必ず `<output>.dwarf` サイドカーが作られ、一時ディレクトリ削除後もデバッグ可能であること。

## ドキュメント

- `docs/architecture.md`: 「デバッグ情報」の節に macOS の debug map 経路と `.dwarf` 生成条件を記載する。
- `docs/benchmarks.md`: 200・1,000 モジュールの `-O0 -g` 再ビルド時間の前後比較を記録する。

## 受け入れ条件

- 合成 1,000 モジュールで 1 モジュール編集後の macOS `-O0 -g` 再ビルドにおいて、`dsymutil` 実行時間が消え、再ビルド時間が大幅に短縮されること。
- LLDB デバッグ機能（ブレークポイント・行移動・型／値フォーマッタ）に一切の劣化がないこと。
- T1・T2 がすべて通ること。

## 実装結果（2026-12-03）

### 実装した内容

- `tsuzuri build <入力> -g -O0 --debug-map`（macOS の `--emit exe`）: `TSUZURI_CODEGEN_UNITS` の値によらず codegen unit に分割し（`build_complete` の `codegen_mode`）、全 unit が unit の cache にあるとき（`units::Built::cached`。検証して読んだ項目と、このビルドが書いた項目）、`<cache>/units/<鍵>/artifact` を `objects.rsp` に書いてリンクする。`dsymutil` を実行せず、`.dwarf` を公開しない。同じ出力先の以前の `.dwarf` は削除する。
- whole-build cache の項目は `dwarf` の代わりに `objects`（object ごとの `mtime` とパス。`src/driver/debug_map.rs`）を持ち、`build_complete` と `lookup_pre_analysis_cache`（PB17）は、全 object が記録どおりの間だけ使う。そうでない項目は `BuildCache::remove` で外してビルドし直す。
- 全 unit を cache に持てないビルド（`-O0` 以外、`--no-cache`、cache を開けない、リンク入力がある、codegen unit の対象外、警告や競合で cache に入らなかった unit）は、従来どおり `dsymutil` と `.dwarf`。
- `-g` なし・`--emit exe` 以外・Mach-O 以外は `E2000`（`option_requires_build`）、`build` 以外は `E2000`（`option_invalid_for_command`）。`BuildOptions::debug_map` は偽のとき `Debug` に現れないので、オプションなしのビルドの鍵は変わらない。
- Mach-O 以外の `-g`、オプションなしの macOS の `-g`、`--emit app`・`shared`、`run`・`test` の出力と経路は変えていない。

### 計測（参考値。負荷のある共有機）

Apple M1 Max、`cargo build --release` のコンパイラ、合成プロジェクトの `build -O0 -g --no-kg`、project ごとに空の cache、`TSUZURI_TIME_PASSES=1`（ms）。load は 1 分の load average。記録は `target/perf/PB23-before/release.json`・`target/perf/PB23-after/interleaved.json`（追跡外）、表と条件は [docs/benchmarks.md](../../docs/benchmarks.md#macos-の--g-ビルドの-debug-mappb232026-12-03)。

手順 1（変更前のコンパイラ。初回と、1 モジュールの本体の編集後の 5 回の中央値）:

| モジュール | `TSUZURI_CODEGEN_UNITS` | 初回 total | うち `tool.dsymutil` | 編集後 total | うち `tool.dsymutil` | 編集後の割合 | load |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 10 | 分割しない（既定） | 883 | 34 | 497 | 35 | 7.1% | 38 |
| 10 | `split` | 1,292 | 91 | 512 | 87 | 17.1% | 38 |
| 200 | 分割しない（既定） | 3,393 | 103 | 2,950 | 100 | 3.4% | 34 |
| 200 | `split` | 4,467 | 416 | 2,336 | 505 | 21.6% | 34 |
| 1,000 | 分割しない（既定） | 18,094 | 377 | 16,454 | 389 | 2.4% | 54 |
| 1,000 | `split` | 17,633 | 1,617 | 10,203 | 1,507 | 14.8% | 47 |

前後比較（1 モジュールの本体の編集後。3 つのビルドを 1 サンプルの中で順に実行した 7 回の中央値）:

| モジュール | ビルド | total | `tool.dsymutil` | `tool.clang` | `units` | `cache` | 実行ファイル | `.dwarf` | load |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 10 | 変更前・`split` | 525 | 103 | 112 | 42 | 93 | 257,304 | 138,552 | 202 |
| 10 | 変更後・`split`（オプションなし） | 735 | 136 | 136 | 47 | 94 | 257,272 | 138,552 | 202 |
| 10 | 変更後・`--debug-map` | 502 | 0 | 118 | 40 | 79 | 258,648 | なし | 202 |
| 200 | 変更前・`split` | 3,022 | 645 | 161 | 344 | 233 | 2,623,016 | 2,119,064 | 151 |
| 200 | 変更後・`split`（オプションなし） | 2,987 | 644 | 142 | 338 | 244 | 2,622,808 | 2,119,064 | 154 |
| 200 | 変更後・`--debug-map` | 2,360 | 0 | 170 | 444 | 266 | 2,634,072 | なし | 154 |
| 1,000 | 変更前・`split` | 15,079 | 3,525 | 214 | 1,203 | 760 | 12,316,824 | 9,948,135 | 106 |
| 1,000 | 変更後・`split`（オプションなし） | 15,655 | 4,229 | 257 | 1,003 | 817 | 12,315,816 | 9,948,135 | 101 |
| 1,000 | 変更後・`--debug-map` | 10,971 | 0 | 216 | 931 | 685 | 12,368,200 | なし | 89 |

| モジュール | 変更後・`split` ／ 変更前・`split` | `--debug-map` ／ 変更後・`split` | 初回: 変更後・`split` | 初回: `--debug-map` |
| ---: | ---: | ---: | ---: | ---: |
| 10 | 1.399 | 0.683 | 1,390 | 1,292 |
| 200 | 0.988 | 0.790 | 5,104 | 4,009 |
| 1,000 | 1.038 | 0.701 | 22,258 | 19,413 |

- 受け入れ条件「1,000 モジュールの 1 モジュール編集後の再ビルドで `dsymutil` の時間が消え、再ビルドが短くなる」: `tool.dsymutil` は 4,229 → 0 ms、total はオプションなしの分割ビルドの 0.70 倍（200 モジュールは 0.79 倍）。10 モジュールは差を読めない（同じコードの比が 1.40）。
- 早見の「リンク数十 ms のみ」「`-g` なしと同等」には届かない。残りはフロントエンド（`emit`・`check`）と unit の cache の読み書きである。hit した unit を一時ディレクトリへ複写する処理は残した（`--debug-map` では使わない。除くには `compile_split_units` の引数を増やす必要があり、今回の差分に入れていない）。
- 測っていないもの: 静かな機械での値、x86-64 の Mac、`--backend fast` との組み合わせ、LLDB がブレークポイントで止まるまでの時間。

### 検証

- S1: `node tests/debugger.mjs`（macOS では全検査を `.dwarf` と `--debug-map` の 2 回実行する。ブレークポイント、ステップ実行、`tsuzuri_lldb.py` の record・union・niche・list・`Vec`・`Map`・`Set`・関数値・匿名共用体の表示）が通った。`--debug-map` の回は `target symbols add` を使わない。
- S2・テスト計画: `node tests/codegen_units.mjs` の C19（debug map の object が unit の cache の項目であること、DWARF の関数の一覧が `.dwarf` のビルドと一致すること（`llvm-dwarfdump`）、無変更の再ビルドが cache から復元されること、unit の項目を消した後・`mtime` を変えた後・編集の後の再リンクとその後の復元、以前の `.dwarf` の削除、`--trap-info`、`--no-cache` と `-O1` で `.dwarf` に戻ること、Mach-O 以外での `E2000`）を含む 29 件が通った。
- Rust: `src/driver/debug_map.rs`（記録と生存確認）、`src/cache.rs`（`objects` の項目、`artifact_path` の `mtime` の不変、`remove`）、`src/main.rs`（旗の解析と誤り、鍵の不変）の単体テスト。
- T2 の結果は PR の説明に記録する。

### 変更したファイル

- 実装: `src/driver.rs`, `src/driver/debug_map.rs`（新規）, `src/driver/units.rs`, `src/cache.rs`, `src/main.rs`
- テスト: `tests/codegen_units.mjs`, `tests/debugger.mjs`
- 文書: `docs/language.md`, `docs/language/01-overview-and-declarations.md`, `docs/architecture.md`, `docs/architecture/02-build-cache-and-platform.md`, `docs/benchmarks.md`, `README.md`, `_features/GUIDE.md`（D-55）, `_perfs/README.md`, `_perfs/PB26-debug-map-for-vscode-test-runner-and-run.md`（起票）。`Tsuzuri-Reference` は `docs/compiler/debugging.md`・`options.md`・`cli.md`。

## 落とし穴

- **Apple `ld` のオブジェクト mtime 検証**: Apple `ld` は `N_OSO` に `.o` のパスだけでなく **リンク時点の `.o` の `mtime`** も記録し、LLDB は `.o` の現在の `mtime` が記録値と一致しないと「object file time mismatch」警告を出して DWARF を無視する！したがって **unit キャッシュの使用時刻更新（`UNIT_TOUCH_MS`）で `.o` ファイル自体の `mtime` を書き換えてはならない**（使用時刻はメタデータ JSON 側だけで管理し、`.o` 本体ファイルの `mtime` は生成時から不変に保つこと！現在の `BuildCache` が `meta.json` を更新しているか `.o` を touch しているか必ず確認する）。

## 対象外

- Linux の Split DWARF（`-gsplit-dwarf` / `.dwo`）。必要になった場合のみ別途計測して検討する。

## 決定事項

- **D1（委任による決定で承認済み。2026-12-03）**: 案 A（既定は `.dwarf` のまま、明示したときだけ debug map）を、`build` の旗 **`--debug-map`** として採用した（[GUIDE D-55](../../_features/GUIDE.md) に登録）。
  - 既定を変えない理由: 「着手時の再検討」の 5 のとおり、公開済みの VS Code 拡張・`run` のトラップの解決・`--emit app` が `.dwarf` を読む。既定で省くと、コンパイラだけを更新した利用者のデバッグ起動が壊れる。`_perfs/README.md` の原則「既定の出力は、チケットが承認を得て変える場合を除いて変えない」にも合う。
  - 環境変数（`TSUZURI_MACOS_DSYM` など）ではなく旗にした理由: このオプションは成果物の集合（`.dwarf` の有無）を変える。環境変数は、`.dwarf` を前提にするコマンド（`run`・`test --index`）や、引数を自分で決める道具（VS Code 拡張）のビルドにも届いてしまう。旗なら、呼び出す側が `.dwarf` を読まないと決めたビルドにだけ付く。`TSUZURI_CODEGEN_UNITS` のような「同じ成果物の作り方」を選ぶ変数とは性質が違う。
  - 旗は codegen unit への分割を含意する（`TSUZURI_CODEGEN_UNITS` の値によらない）。消えない場所にある object は unit の cache の項目だけで、再検討の 6 のとおり分割しないビルドには利得がないためである。
  - 満たせないときは誤りにせず `.dwarf` に戻る（S2）。対象は、`-O0` 以外（`--lto thin` の bitcode の unit を含む）、`--no-cache`、キャッシュを開けない環境、リンク入力のあるビルド（入力の object の DWARF は記録の対象外。レビューで追加）、codegen unit の対象外の構成、cache に入らなかった unit（Clang の警告、ほかのプロセスとの競合、書き込みの失敗、このビルドの掃除が消した項目）を含むビルド。どちらになったかは `.dwarf` の有無で分かる。意味を成さない指定（`-g` なし、`--emit exe` 以外、Mach-O 以外のターゲット、`build` 以外のコマンド）だけを `E2000` にする（AGENTS.md の「明示的に要求された使えない経路は誤りにする」）。
  - 同じ出力先に残った以前の `.dwarf` は、debug map のビルドが出力の公開の前に一時ディレクトリへ退避し、公開が失敗したら戻す（別の実行ファイルの DWARF で、`target symbols add` が UUID の不一致で拒否するため。公開の後で削除する形は、削除の失敗が公開の巻き戻しの外になるので、レビューで改めた）。
- **D2（既定案。変更なしで成立）**: キャッシュ内の `artifact` の `mtime` は初回の書き込みの後に変わらない（再検討の 3）。`BuildCache::artifact_path` の文書コメントと `cache::tests::sidecars_round_trip_and_unknown_names_are_refused` に、この性質への依存を記録した。
- **D3（実装で決めた）**: whole-build cache の項目は、`dwarf` の代わりに `objects`（リンクした object ごとの `mtime`（秒とナノ秒）とパスの JSON）を持つ。`build_complete` と PB17 の `lookup_pre_analysis_cache` は、全 object が記録どおりである間だけその項目を使う。そうでなくなった項目は `build_complete` が `BuildCache::remove` で外してからビルドし直す（外さないと `store_files` が「既にある」として新しい項目を書かず、無変更のビルドが毎回リンクし直しになる）。実行ファイルの `N_OSO` を読む案は、Mach-O のシンボル表の解析が要るので採らなかった。
- **D4（対象外にした）**: `run -g`・`test --index N -g -o`・VS Code 拡張のデバッグ起動は変えていない（[PB26](../PB26-debug-map-for-vscode-test-runner-and-run.md) に起票）。`--backend fast` との組み合わせは、同じ経路（unit の cache）を通るが、この機械の開発用ビルドに fast backend がなく、実機の検査は行っていない。
