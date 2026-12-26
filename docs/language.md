# Tsuzuri 2026.12.22+stable.1 言語仕様

Tsuzuri は、**ファイル単位のモジュール構成、ランク 1 の多相性、先行評価（正格評価）、ならびに所有権と借用モデルを備えた静的型付けの式指向言語** です。
VS Code 拡張の公開では、同梱コンパイラの `--version` が拡張と同じビルド日・連番を報告します。Marketplace の拡張版は `YYYY.MMDD.N`、コンパイラ版は `YYYY.MM.DD+stable.N` です（例: `2026.1214.2` と `2026.12.14+stable.2`）。
値の純粋な計算および所有権に基づくローカル可変状態の管理を核とし、IO モナドによる安全な標準入出力、および標準の OS API（ファイル、ディレクトリ、パス、環境変数、時刻、乱数、プロセス制御。[OS API](#os-api) 参照）を直接サポートします。GUI、DOM、ネットワーク通信、および標準 OS API の管轄外となる高度なホスト機能は、ホスト環境との境界（外部インターフェイス）側に隔離して配置するアーキテクチャをとります。
可変状態へのアクセスには排他借用（`ref mut`）が要求されます。tzroutine やスレッドの間で共有して書き換える状態は、共有借用から更新できる `Atomic` と `Mutex`（と同期の型）の中に限られ、それ以外の安全性を損なうデータ共有可変状態は言語レベルで導入されません。
非停止ループ、スタックオーバーフローによる枯渇、および契約違反時のトラップは発生し得るため、全関数の停止性を数学的に保証するものではありません。
スタック枯渇が起きる再帰の深さは規定せず、コンパイラの版や最適化によって変わります。
コンパイル時に解釈・検証できない構文や型を、別の緩い意味論へと暗黙に置き換えることはありません。

WebAssembly における SIMD128 機能は、`build --target wasm32 --wasm-feature simd128` オプションによって明示的に有効化します（デフォルトでは SIMD 命令は要求されません）。
ネイティブ実行、`check`、`run`、`header` の各コマンドでの指定、重複指定、未知の機能フラグ、あるいは `relaxed-simd` の指定は `E2000` エラーとなります。浮動小数点の演算順序、NaN、符号付きゼロ、およびトラップ挙動は変更されず、SIMD に対応していない実行エンジンではオプトイン成果物のバリデーションが失敗します。

ネイティブ実行ファイルおよびオブジェクトファイルに同梱される整数 8 型（`i8`〜`i64`、`i8u`〜`i64u`）の `Array.sum`、`Array.min`、`Array.max` は、実行時 CPU ディスパッチの対象となります。x86 環境における SSE4.2／AVX2 では OS のコンテキスト保存能力も検査したうえで最適な命令セットを選択し、それ以外の環境では移植性の高いベースライン実装を使用します。
これは整数の折り返し加算と最初に現れる最小・最大の位置をどの版も同じに保つ内部実装の最適化選択であり、浮動小数点演算の順序や WASM の出力には影響を与えません。利用者関数は [`@cpu`](#cpu-ごとの関数の版cpu) を付けたときだけ命令セットごとの版を持ちます。テスト用の環境変数 `TSUZURI_CPU_FORCE` で未対応の variant を指定した場合は安全に処理を停止します。

UTF 変換・検証・比較は、完全な scalar 参照と SIMD 経路を持ちます。
native の CPU 経路は能力と OS 状態を検査して fallback し、Windows の CPU runtime は portable baseline を使います。
UTF-8 復号は 16 bytes 未満をインライン化可能な元の scalar 処理へ直接渡し、native の 16–31 bytes は portable LLVM、32 bytes 以上は CPU 経路を使います。
UTF-16 の符号化は AArch64 を含む non-x86 では portable LLVM、native x86 の 32 単位以上では CPU による検証・計数後に確保して LLVM writer で書き込みます。
portable 符号化は 16 単位未満、または最初のウィンドウにサロゲートがある場合に元の scalar 計数・Unicode 書き込みを選び、ASCII copy も元の 8 単位幅を保ちます。それ以外の一括経路は別の内部関数へ分離し、短い経路へのインライン展開を避けます。
一括計数は UTF-8 で 1／2／3 bytes になる BMP が混在するウィンドウも扱います。一方、writer は均一幅の prefix を一括処理するため、計数と書き込みが同じ位置まで SIMD で進むとは限りません。writer の scalar 部分は検証済み入力を書き込み、計数時のサロゲート検証は繰り返しません。
順序比較は UTF-16 の 16 単位未満／UTF-8 の 32 bytes 未満なら従来の 64-bit/scalar 経路を使います。これらは入力の長さと内容に基づく内部選択であり、種目名による切り替えではありません。
WASM は既定 scalar で、`--wasm-feature simd128` を付けた場合だけ vector IR を選びます。
UTF-16 の検証と修復の SIMD 経路では、サロゲートを含まない prefix を一括処理した後、最初のサロゲートを含むウィンドウから残りを一度だけ scalar 処理へ渡します。変換・計数の経路とは分けます。変換・計数と UTF-8 検証も、それぞれの一括経路が使えなくなったウィンドウから残りを scalar 処理へ一度だけ渡し、混在入力の各位置で SIMD を試し直しません。その後に長い ASCII 区間があっても、その呼び出しでは scalar のままです。すべての Unicode 入力を SIMD で処理するという保証ではありません。
変換は全入力の検証・計数後に一度だけ確保し、文字列表現（コンパクト文字列およびインライン SSO の内部表現は別）、符号なしコード単位の比較、置換とトラップ、ABI、WASM import は変わりません。
詳細は [String の UTF 処理の実装](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/stdlib/text/string.md) を参照してください。

内部 LLVM lowering は、所有権と借用から証明できる正サイズの参照に属性と別名情報を付けます。
scalar 参照・借用 slice の由来が確定したアクセスには scoped alias、対応する scalar access には限定した TBAA を使います。
byte・aggregate／union payload・未知の pointer 由来に型名だけで metadata を付けず、空または move 済み buffer の nonnull、
aggregate の noundef、trap・分岐・反復・未知呼出しの memory effects も推測しません。
捕捉付き worker はこの推論の対象外であり、公開 wrapper と slice ABI、トラップと評価順序は変わりません。

通常の native 実行ファイルと wasm32 モジュールでは numeric／math を別 object として再利用し、
一致する配布 object、内容とツールを検証した runtime cache、埋め込みソースからのコンパイルの順に選びます。
未収録・破損・ツール上書きは source fallback です。`--no-cache` は同梱 object と cache の両方を使いません。
自己完結した LLVM／header／object／shared 出力、debug／trap 計装、WASM threads・memory64・stack-check の numeric／math は埋め込みを維持します。
未使用 section の除去でも公開 export、丸め・NaN・符号付きゼロ・トラップ・ABI・WASM import は変わりません。

通常の native 実行ファイル（`build`・`run`）は、入口・`export def`・`Drop` の実装から到達する関数だけを Clang へ渡します。
どこからも呼ばれない公開関数は実行ファイルの内部関数で外から呼べないため出力せず、型検査・所有権検査は今までどおり受けます。
名前付きレコードと union の型定義は、剪定しない場合のプログラムと同じ集合を出力します。
その関数だけが使う OS API・定義のない `extern` のシンボル・C ランタイムはプラットフォームの検査にもリンクにも現れないので、
以前は `E2002` やリンクの失敗だったビルドが通ります。入口か `export def` から到達するなら今までどおり失敗します。
`--emit object`・`llvm`・`header`・`wasm`・`shared`・`bitcode` は公開関数をすべて出力します。
`--emit tzlib` はコードを生成せず、パッケージのマニフェストとソースを 1 つのファイルに書き出します（[単一ファイルのパッケージ（`.tzlib`）](#単一ファイルのパッケージtzlib)）。
詳細は [出力とターゲット](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/compiler/options.md) にあります。

プロファイル誘導最適化（PR07・PR19）の `--profile-generate DIR` と `--profile-use PATH` は、native の `exe`・`object`（macOS・Linux・Windows MSVC）と wasm32 の module、および `--lto thin` ビルドで、Clang が IR を機械語・bitcode に変換する際のオプション（`-fprofile-generate`・`-fprofile-use`）を追加します。
Tsuzuri が出力する LLVM IR（プロファイル指定ビルドではループ展開ヒント `llvm.loop.unroll.enable` を付与しない点のみ相違）・診断・終了コード、fast-math 不使用方針、整数のラップアラウンド・NaN・符号付きゼロ・トラップはプロファイルの有無で変化せず、フラグ未指定ビルドの成果物とキャッシュキーも不変です。
プロファイルは IR の関数単位の制御フローに紐付くため、計装ビルドと適用ビルドは同一のコンパイラ・ソース・Clang・オプション（`--lto full`／`--lto thin` を含む）で実行します。不一致関数はプロファイルなしで最適化され、1 行の `W2001` 警告で通知されます。

高速バックエンド（PB05・PB24・PB37）の `--backend fast` は、`-O0` の native `build`・`run`・`test` と wasm32 の `build` で、Tsuzuri が出力する `-O0` の LLVM IR を Clang に渡さずにトランスレータで object へ変換します（native は Cranelift で native object を生成して Clang にリンクを委譲し、wasm32 は WebAssembly 命令を直接出力する再配置可能 object を生成して `wasm-ld` にリンクを委譲します）。既定は `--backend llvm` です。IR・診断・終了コード、整数の折り返し・NaN・符号付きゼロ・トラップ・`E2005` の報告・`--trap-info` の位置表は `llvm` と同一で、フラグ未指定ビルドの IR・object・実行ファイルは不変です。macOS／Linux（AArch64・x86-64）および Windows x86-64（COFF `.xdata`/`.pdata` SEH アンワインド情報・`IMAGE_COMDAT_SELECT_ANY` 弱シンボル対応）の標準ビルド（`default = ["fast-backend"]`）で利用でき、`-O0` 以外、`--lto thin`、native と wasm32 以外の target（`wasm64`・`--target TRIPLE`）、native の `exe`・`object` と wasm32 の `wasm`・`object` 以外の `--emit`、`--cpu native`・`--profile-generate`・`--profile-use`・`--emit-relocs`・`--bolt-use`、wasm32 の SIMD・threads・jspi・webgpu・net・tail-call・`--wasm-host wasi`・`--wasm-opt`・`-g`、Windows の `-g` と `--emit object --trap-mode return`、および Windows AArch64 は `E2000` となります。Unix native の `-g` は関数名と行番号対応の DWARF を出力します。翻訳不能な構成要素は `E2002` です。詳細は [コード生成器](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/compiler/options.md) にあります。
`.profraw` ディレクトリは `llvm-profdata`（`TSUZURI_LLVM_PROFDATA`、Clang と同一ディレクトリ、Clang ツールチェーンの順で探索）でマージし、マージ済み内容の SHA-256 をビルドキャッシュキーおよび `--lto thin` の `<cache>/units/`・`<cache>/thinlto/` キャッシュキーに含めます。システム LLVM Clang（Windows MSVC では `clang_rt.profile-<arch>.lib` と `llvm-profdata.exe` が必須、Arm64 MSVC の計装リンクでは Microsoft `link.exe` のプロファイルセクションパディング不具合を回避するため `lld-link` があれば優先使用）が必要で、同梱 `tsuzuri-clang` ランチャーや不足ツールは `E2002`、Windows MinGW やクロスビルド `--target` は `E2000` となります。
速くなる種目も遅くなる種目もあります（`benchmarks/control` は 2 種目が 12〜17% 速く、4 種目が 20〜63% 遅い）。
また Linux ELF ネイティブ実行ファイル（`*-unknown-linux-gnu`・`*-unknown-linux-musl`、`build`・`run`）では、Post-Link 最適化（PR19 Phase 2）として `--emit-relocs`（リンカーへ `-Wl,--emit-relocs` を付与し外部の `perf2bolt`／`llvm-bolt` ワークフローへ接続）および `--bolt-use PATH`（`-Wl,--emit-relocs` リンク後に `TSUZURI_LLVM_BOLT` または `llvm-bolt` へ `-data=<staged.fdata> -reorder-blocks=ext-tsp -reorder-functions=cdsort -split-functions -split-all-cold -icf=1`、`-g` 併用時は `-update-debug-sections` を追加して出力バイナリをアトミックに最適化）を利用できます。`--profile-use` や `--lto thin` と併用でき、プロファイル内容の SHA-256 とツール識別子がビルドキャッシュキーに含まれます。非 Linux ターゲット・WASM・非実行ファイル出力・`--backend fast`・`build`/`run` 以外のコマンドは `E2000`、`llvm-bolt` 不在・失敗は `E2002`、実行意味論とトラップ動作は不変です。
詳細は [プロファイル誘導最適化](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/compiler/options.md) にあります。

codegen unit（PB07・PB09・PB12・PB24）は、環境変数 `TSUZURI_CODEGEN_UNITS` で選択する `-O0` 向け opt-in 機構です。選択すると、`-O0` の native 実行ファイル（macOS・Linux・Windows）と Unix の `--emit object`、wasm32 の `--emit wasm`（`--trap-info`・`-g`・`--wasm-feature tail-call`・`--backend fast`・`test` ランナーを含む）が、生成した LLVM IR を決定論的な unit（モジュールごとに 1 つと、ランタイムなどのための 16 個）に分割し、unit ごとの object を `<cache>/units/` に内容ハッシュで保存して、変更された unit のみを並列コンパイル（`--backend llvm` は Clang、`--backend fast` は内蔵の Cranelift／WASM トランスレータ）し、全 object を 1 回でリンクします。
値は `single`（既定。未設定と空も同一で非分割）・`auto`（IR が 16 MB 以上の対象ビルドのみ分割）・`split`（対象ビルドを常時分割）で、それ以外の値は `E2000` です。Windows COFF の `--emit object`、`--emit llvm`・`shared`・`bitcode`・`header`、PGO、`--trap-mode return`、`--freestanding`、ビルド機と異なる `--target`、`--coverage` 付きの `test`、既定 `-O3` の `bench` ランナーは、どの値でも単一モジュールのままです。また `-O1`〜`-O3`・`-Os`・`-Oz` の `build`・`run` では、`--lto full|thin`（PB13・PB37・PB43）によりリリースビルドの最適化単位を制御できます。`--lto` を指定しないビルドは `full` です。ただし、native の実行ファイル（`--emit exe`）と wasm32 の `--emit wasm` を `-O2`・`-O3` で作るビルドのうち、`-g` がなく、未到達のランタイムを剪定した後の IR が 192 KiB 以上で、システムの LLVM Clang（`TSUZURI_CLANG` の拡張子を除く名前が `clang`・`clang-<数字>` のもの、または配布物の外で使う `PATH` の `clang`）と ThinLTO に対応するリンカーを使うものは、自動で `thin` を選びます（`Domain.run` を使うプログラム、`--trap-mode return`、`--freestanding`、wasm の `threads` とスタック検査は `full` のままです）。同梱ツールチェーン（VSIX）の Clang を使うビルドは自動では選ばず、`full` のままです（`--lto thin` を明示すれば使えます）。`--lto thin` は native 実行ファイルと wasm32 `--emit wasm` において、`target-cpu` 属性を付与したうえで合計 IR バイト数から決定論的に選ぶモジュールハッシュバケット（8〜64 個。ただしモジュール自身の IR が 64 KiB 以上の大きいモジュールは他モジュールとの衝突を避けるため専用の `m.<module>` unit へ決定論的に昇格します。PB49）に分割して `-flto=thin` summary 付き bitcode unit を並列生成・キャッシュし、並列 ThinLTO および `<cache>/thinlto/` キャッシュ（同梱ツールチェーンでは Distributed ThinLTO）でリンクします。
プログラムの意味、診断、整数の折り返し・NaN・符号付きゼロ・トラップ、`--trap-info` の報告と位置表の内容（`kind`・`path`・位置）、公開 symbol は変わらず、unit の object は決定的で、同じ入力から同じ object になります。変わるのは、関数の並び、hidden な symbol の名前（1 つのモジュールでは local だった定義のうち名前が `tz.` で始まらないもの、たとえばランタイムを埋め込むビルドの数値ランタイムの `power` や `decode` は、`tz.rt.power` のように `tz.rt.` を付けた名前になり、`--link` するホストの object が同じ名前を定義していてもリンクできます）、分けたビルドの `--trap-info` の site の番号（ソースファイルのパスと範囲から決まります。分けないビルドは出現順の通し番号のままです）、`-g` の DWARF の compile unit の数です。
1 つのモジュールの本体の編集で Clang がコンパイルし直すのは、そのモジュールの unit だけです。unit 1 つにつき約 8 ms の CPU 時間の Clang のジョブがかかるので、小さいプログラムの初回のビルドは分けないほうが速く、`auto` は大きいプログラムだけを分けます。
詳細は [コード生成の単位](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/compiler/options.md)、[unit の object のキャッシュ](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/compiler/cli.md) と [性能測定](benchmarks.md#pb07-codegen-unit-による増分ビルド) にあります。

`--debug-map`（PB23）は、macOS の `-g` の実行ファイル（`build` の `--emit exe`）と、デバッガー用のテストランナー（`test --index N -g -o PATH`。PB31）で DWARF を codegen unit の object に残す opt-in のオプションです。指定すると、`TSUZURI_CODEGEN_UNITS` の値によらずビルドを codegen unit に分割し、unit の object を `<cache>/units/<鍵>/artifact.o`（`artifact` のハードリンク。拡張子で object を見分けるリンカー（同梱ツールチェーンの `zig cc`）のため。PB26）から直接リンクします。Apple のリンカーは DWARF をコピーせず、DWARF を持つ object のパスと更新時刻を実行ファイルの debug map（シンボル表の `N_OSO`）に記録し、LLDB は必要になった object の DWARF をそのパスから読みます。そのため `dsymutil` を実行せず、`<出力>.dwarf` を書きません（同じ出力先に以前のビルドの `.dwarf` があれば削除します）。LLDB は `target symbols add` なしでデバッグ情報を読みます。
全 unit の object をビルドキャッシュに保持できないビルドは、オプションなしの `-g` と同じく `dsymutil` を実行して `<出力>.dwarf` を書きます。該当するのは、`-O0` 以外（`--lto thin` の bitcode の unit を含む）、`--no-cache`、キャッシュのディレクトリを使えない環境、リンク入力（`--link`・`-l`・`-L`・`--framework` など。入力の object が持つ DWARF はキャッシュが保持も監視もしないため）のあるビルド、codegen unit の対象外の構成（上の一覧）、Clang が警告を出した unit を含むビルドです。どちらの形式になったかは `<出力>.dwarf` の有無で判別できます。
`--debug-map` の実行ファイルは自己完結しません。デバッグ情報を読めるのは、ビルドした機械のビルドキャッシュに unit の object がビルド時のまま残っている間だけです（unit のキャッシュは 30 日・2 GiB を超えた項目を古い順に削除します。object が消えるか書き直されると、LLDB はその object のデバッグ情報を読みません）。別の機械へ渡す実行ファイルや保存する実行ファイルには、オプションなしの `-g` を使います。無変更の再ビルドは、キャッシュ済みの実行ファイルが名指す object がすべてリンク時のファイルのまま（パスと更新時刻が一致）である場合に限りキャッシュから復元し、そうでなければ欠けた unit だけをコンパイルしてリンクし直します。
`-g` のない指定、`--emit exe` 以外の出力（`app`・`shared`・`object` など）、Mach-O 以外のターゲットは `E2000`（`--debug-map requires ...`）、`build`・`test` 以外のコマンドは `E2000`（`--debug-map is only valid with build or test`）です。`test` で受け付けるのは `--index N -g -o PATH` のランナーだけで（`-g` のない指定は上の `E2000`、`-o` のない指定はオプションなしと同じ `E2000`（`debugging a test needs both -g and -o ...`））、`-O0` で `--backend llvm` のランナー（リンク入力と `Domain.run` を持たないもの）を codegen unit に分割し、全 unit の object がキャッシュにあれば `PATH.dwarf` を書きません。キャッシュに保持できないランナーと `-O1` 以上のランナーは、オプションなしと同じく `PATH.dwarf` を書きます（PB31）。プログラムのコード・意味・診断と、DWARF の内容（関数名・ファイル・行・変数・型）は、codegen unit に分割した `-g` のビルドと同じです。
`run -g` は `--debug-map` を受け付けませんが、macOS の `-O0` で `--backend llvm` の実行（PB26）は、`--debug-map` と同じ形で codegen unit からビルドし、`dsymutil` を実行しません。プログラムがトラップして呼び出し履歴を解決するときにだけ、一時ディレクトリの実行ファイルに `dsymutil --flat` を実行して `<実行ファイル>.dwarf` を作り、`llvm-symbolizer` に渡します（`llvm-symbolizer` は debug map を読みません）。`E2005` の診断と呼び出し履歴の出力は、`.dwarf` を書くビルドと同じです。ただし、`--json` の `trap.site` の番号は、codegen unit に分けたビルドの番号（上の「分けたビルドの `--trap-info` の site の番号」）になります。全 unit の object をキャッシュに保持できない実行（`--no-cache` など）と `-O1` 以上の実行は、従来どおりビルドの中で `dsymutil` を実行します。トラップの後の `dsymutil` が失敗したときは、呼び出し履歴の関数名を実行ファイルのシンボル表から解決し、ファイルと行は出しません（ビルドの中の `dsymutil` の失敗はビルドの誤りです）。
codegen unit に分けた `-g` のビルド（`--debug-map`、`run -g -O0`、`TSUZURI_CODEGEN_UNITS` の分割）でも、入口の C の `main` は `main` 関数と同じ unit に、テストのランナーの入口はテストが 1 つのモジュールにあればその unit に入ります。そのため、本体を `def main` と同じ行に書いた `main` や 1 行で書いたテストの行に列を指定した breakpoint（VS Code のインラインの breakpoint、LLDB の `breakpoint set -l N -u M`）は、分けないビルドと同じく本体に置かれます（G62）。
詳細は [macOS の debug map ビルド](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/compiler/debugging.md) にあります。

同一生成関数の統合（PB15）: `-O1`〜`-O3`・`-Os`・`-Oz` で `-g` がなく `--lto thin` を明示しないビルド（`--lto` 未指定および `--lto full`。未指定のビルドが後段で自動で `thin` になる場合も、統合は分割の前に行います）は、コンパイラが生成した関数（ラムダ、ジェネリック関数の具体化、特殊化、組み込み関数のラッパーと、それらのアダプタ・環境の複製と解放）のうち、通し番号を除いた名前と LLVM IR の本文が同一のものを 1 つの定義に統合してから最適化します。`--emit llvm` が書く IR も統合後のものです。
プログラムの意味、診断、トラップ、`--trap-info` の報告、公開 symbol は変わりません（関数値は比較できないので、統合した関数を言語から区別できません）。トラップのバックトレースが表示する関数の名前も変わりません（統合するのは同じ名前の具体化どうしだけです。本文が同一の 2 つのラムダは、残した側の番号 `$lambda.<数>` で表示されます）。利用者が名前を付けた関数、公開の symbol、ホストへ渡すコールバック（`FnPtr`・`extern class export` の実装）は、本文が同一でも統合しません。`-g` のビルドは、ラムダごとの行番号とブレークポイントを保つために統合しません。`--trap-info` では、トラップを持つ関数は報告する位置ごとに別の関数のままです。
同一の生成関数がないプログラムの IR は変わりません。削減量と時間は [性能測定](benchmarks.md#pb15-同一生成関数の統合) にあります。

## ソースと宣言

<!-- rule: CTL-029 --> <!-- rule: EDN-013 --> <!-- rule: LEX-001 --> <!-- rule: LEX-005 --> <!-- rule: LEX-006 --> <!-- rule: LEX-007 --> <!-- rule: MOD-005 --> <!-- rule: MOD-006 --> <!-- rule: MOD-007 --> <!-- rule: MOD-008 --> <!-- rule: OWN-011 --> <!-- rule: SYN-003 --> <!-- rule: SYN-007 --> <!-- rule: TYP-013 --> <!-- rule: TYP-019 -->

フロントエンドは不要な本体・局所値の複製と子列の確保を省き、型述語に private TypeId arena を使います。
公開 AST と型の契約、宣言・子・診断・捕捉の順序、所有権規則、構文・CLI・資源上限は変わりません。
型付き IR 全体の arena 移行は行っていません。
フロントエンドは、構文解析・関数ごとの型検査・単相化・所有権の検査を複数のスレッドで実行できます（環境変数 `TSUZURI_THREADS`。
[コンパイラのスレッド数](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/compiler/options.md)）。
診断の順序・件数・上限、IR、キャッシュの内容はスレッド数で変わりません。

依存パッケージ（`Tsuzuri.toml` の `[dependencies]`）を持つプロジェクトの `tsuzuri check`・`build`・`run`・`test` は、解析が成功すると依存パッケージの要約をビルドキャッシュの `frontend/` に記録し（`test` は `check`・`build`・`run` と別に記録します）、以後の実行では root パッケージのソースから名前で参照できない依存パッケージの関数の検査を省きます（PB20・PB28）。
診断・警告・その順序・終了コード・知識グラフのファイル・生成 IR・実行結果は要約の有無で変わりません。省いた解析が完全な解析と同じ結果にならない可能性が 1 つでもある場合（root パッケージの宣言が変わった、依存パッケージのソースが変わった、省略された依存関数がプログラム全体のコード生成特性（`tzroutine`・`Parallel`・`Channel`・`Anchor`・`Domain.run`・`@cpu`・ホスト ABI など）を変化させる、など）は、従来どおり全体を解析します。
エラーは、すべてが root パッケージのソースにあり、未解決の名前（`E1002` の値・関数・モジュールのメンバー）と型付きホール（`E1030`）を含まないときに、省いた解析のものをそのまま報告します（PB27）。未解決の名前と型付きホールは、候補をプログラム全体の関数から探すので、全体を解析して報告します。
パッケージ範囲の規則（E30）のもとでは、依存パッケージのソースは root パッケージの宣言を名前で解決できないため、依存パッケージの本文が root パッケージの宣言名（モジュール名、型名、ケース名など）と同じ単語を書いていても縮小解析のまま残す関数の追加や全体解析への切り替えは行いません（PB52）。root の instance が root 自身のクラスか型（同じモジュールの非別名型・クラス、または依存パッケージが綴らない別モジュールの公開非別名型・クラス）に属すると保証できない場合だけ、全体を解析します。
省略が働くのは、`check`、`build`（ネイティブ実行ファイルおよびスタンドアロン WASM 出力で `--trap-mode return` を含まないもの）、`run`（`--trap-mode return` を含まないもの）、および `test`（`--doc`・`--coverage` を除く）です（PB20・PB28）。ライブラリ系の出力（`--emit llvm`・`object`・`shared`・`bitcode`・`header`・バインディング・GPU カーネル）と `--emit app`、`--trap-mode return`、`test --doc`、`test --coverage`、`bench`、`doc`、`audit`、`--contracts prove|test`、`--warn` の各種、`--report parallel`、権限検査が有効なプロジェクト（root のマニフェストの `[capabilities]`、または依存の項目の `capabilities = [...]` があるもの）は、常に全体を解析します。`--no-cache` または `TSUZURI_CACHE_DIR=`（空）は要約も使いません。ここまでは CLI の実行の条件で、言語サーバーは下の段落の条件で省略を使います（PB29）。
知識グラフを書く `check`・`build`・`run`・`test`（マニフェストのあるプロジェクトの既定）でも省略が働きます（PB27・PB28・PB29・PB34）。知識グラフのうち依存パッケージのソースの行（test と bench の行を除く。その番号はプログラム全体の順序で決まるので、毎回の解析から作ります）は、直前の完全な解析が同じ `frontend/` に記録したものを使います。依存パッケージが総称関数・総称型・総称 instance・既定メソッドを持つ class や、名前を書かずに呼べる総称関数（計算式の builder の演算、演算子、active pattern）を宣言している場合も、依存パッケージの側だけから届く具体化の集計を記録し、省いた解析の具体化と併合するので、省略が働きます（PB29）。root パッケージの宣言名を書くために残した依存パッケージの関数（上の段落）の行は、省いた解析が作ります。依存パッケージの記録は契約モード（`--contracts`）ごとに独立したファイルへ保持されます（PB34）。現在の契約モードに対応する記録がない場合は完全解析を実行してそのモードの記録を作成するため、既定の契約モードが異なる `build`（`off`）と `check`・`run`（`check`）を交互に実行しても、各モードの初回以降は縮小解析が継続します。グラフ全体で予算を共有する走査（宣言の呼び出し、効果、箇所）は、記録と省いた解析の訪問数の和が予算に届く場合も全体を解析し直します。
`watch check` と `serve`（`check`・`build`）は、プロセスが保持している解析（省いた解析を含みます）で答えられる編集（関数本体だけの編集）にはそれを使い、答えられない編集のときに省略を使います（PB27・PB28・PB29）。
言語サーバー（`tsuzuri lsp`）は、完全な解析が成功したときに、要約と、依存パッケージのソースの定義・参照・semantic token の索引をプロセス内に保持し（`frontend/` には記録しません）、依存パッケージのファイルをエディターで開いていないときは同じ省略を使います（PB29）。補完・ワークスペースのシンボル・定義・参照の検索・名前の変更・semantic token・診断は、完全な解析のときと同じです。依存パッケージのファイルを開いているときと、要約が使えないときは全体を解析します。

`tsuzuri watch check|build|test` は、そのコマンドを同じプロセスで実行し、読むファイル（ユーザーのソースとマニフェスト）が変わるたびにもう一度実行します（PB06）。
各回の診断・警告・IR・終了コードは、同じ引数の単独のコマンドと同じです。変更は `stat`（Unix では状態変更時刻を含みます）で見つけ、
本文が同じ保存では実行しません。ファイルを切り詰めてから書く 2 段の保存では、その間のポーリングが空のファイルを読んで 1 回実行することがあり、続けて書き終えた本文で実行します。Unix では、実行の間に書き換えられたソース（`stat` が実行の前のコピーと違うもの）を、その実行が読んだ本文と比べ、違えばコピーと同じ本文に戻っていてももう一度実行し、同じなら（テストが同じ本文を書き直すなど）実行しません。だから最後の実行はソースの今の本文を読みます。Unix 以外のソースとマニフェストでは実行が読んだ本文が分からないので、実行の間に `stat` が変わったファイルがコピーと同じ本文に戻っていれば、念のためにもう 1 回だけ実行します（その実行の後に同じファイルに同じ書き直しがあっても、もう実行しません）。Unix 以外の `stat` は長さと変更時刻だけなので、それらまで元に戻す書き換えは見つけられません。プロセスは、読んだソースの本文と内容ハッシュを `stat` つきで覚え、書き換えられていないファイルは開き直さず、
起動したコンパイラのファイルが差し替えられると、次の回を始める前に（待っているあいだも）止まります（[コンパイラの使い方](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/compiler/cli.md)）。

`tsuzuri serve DIR`（macOS・Linux・Windows。PB06・PB24）は、1 つのプロジェクトの常駐ビルドサーバーです。同一のコンパイラバイナリ・作業ディレクトリ・
コンパイラとそのツールが参照する環境変数（`PATH`、`TSUZURI_*` など）で起動した `check` と `build` は、サーバーが実行して出力を返却し、
サーバーが不在または拒否した場合は無言でクライアント自身が実行します。標準出力・標準エラー出力・終了コード・成果物は、サーバーの有無と `--no-server` の有無で同一です。
エンドポイントは、`TSUZURI_SERVER_DIR`（空ならサーバー無効）配下に作成され、Unix では `0700` ディレクトリの Unix ドメインソケット、Windows ではループバック TCP（`127.0.0.1:0`）と 256-bit 認証トークン記録ファイルで同一ユーザーのみを許可します
（[serve](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/compiler/cli.md)）。サーバーのログ（標準エラー出力）は専用スレッドが書き込むため、標準エラー出力が詰まっても要求・`status`・`--stop` は待機せず、破棄行数は `status` の `log_dropped` に計上されます。

コンパイラの計測用環境変数 `TSUZURI_TIME_PASSES` は、値が `1` のときだけ、CLI の終了時に段階別の経過時間を
stderr の最後へ `{"time_passes":1,"phases":[{"name":"load","ms":0.412}],"total_ms":7.702}` の形式で 1 行出します。
成功・失敗の終了コード、診断、生成コードには作用せず、`--json` の診断とは別の JSON です。
`1` 以外では無効です。`watch` では 1 回ごとに、その回の分だけを 1 行出します。段の定義は [コンパイラ構成](architecture.md#コンパイルの段階別時間) にあります。
`emit` は target ごとの ABI・WASM host／runtime の IR 処理も含み、外部ツールの時間とは分けます。

コンパイラの環境変数 `TSUZURI_RANGE_FLAGS`（PR02・PB44）は、整数の `+ - *` に LLVM の `nsw`／`nuw` を書くかを選びます。
`proven`（既定）は、範囲から「その向きでオーバーフローしない」と証明できた命令にだけ書き、`off` は何も書かず、
`audit` はフラグの代わりに、証明が誤っていれば trap で止まる検査を書く試験用です。
空は既定（`proven`）で、ほかの値は IR を出すコマンドで `E2000` です（`check` と `lsp` は読みません）。
整数は常に型の幅で折り返し、計算の結果、診断、終了コードはどのモードでも同じです。値はビルドキャッシュのキーに入ります。
証明の規則、限界、検証は [コンパイラ構成](architecture.md) の「整数の範囲証明（PR02）」にあります。

コンパイラの環境変数 `TSUZURI_DROP_PLAN`（PR62）は、ムーブ済みの値に解放を書くかを選びます。
`static`（既定）は、どの経路でもムーブ済みだと決まる値の解放とゼロ書き込みを省き、`off` はすべての値に両方を書き、
`audit` は両方を書いたうえで、`static` が省く解放が必要だったとき、または残す解放が 2 回目だったときに
trap で止まる検査を加える試験用です。
空は既定（`static`）で、ほかの値は IR を出すコマンドで `E2000` です（`check` と `lsp` は読みません）。
値を解放する回数、順序、時点と、計算の結果、診断、終了コードはどのモードでも同じです。値はビルドキャッシュのキーに入ります。
規則と検証は [コンパイラ構成](architecture.md) の「解放計画（PR62）」にあります。

コンパイラの環境変数 `TSUZURI_TAG_FACTS`（PR67）は、共用体のタグの範囲に関する事実を LLVM へ伝えるかを選びます。
`proven`（既定）は宣言された全ケースを並べる共用体 `switch` の既定先を `unreachable` だけにし、パターン照合で整数格納のタグを読むたびに `llvm.assume(icmp ult i32 %tag, N)` を出力します。
`off` は網羅的な共用体 `switch` の既定先に trap を残し、タグの範囲の事実を出力しません。
`audit` は既定先の trap を残したまま、`llvm.assume` の代わりに範囲外で `TrapKind::PatternMismatch` の trap を起こす検査を出力する試験モードです。
空または未設定は既定で、ほかの値は IR を生成するコマンドで `E2000`（`invalid_tag_fact_setting`）になります（`check` と `lsp` は読みません）。値はビルドキャッシュのキーに入ります。
成果物の検査は、既存の Mach-O UUID／署名と native Windows Clang の COFF object の時刻 4 bytes だけを
比較対象から除きます。生成物や compiler flags を変える処理ではありません。

コンパイラの環境変数 `TSUZURI_SIMPLIFY`（PR70）は、コード生成前の型付き AST 簡約パス（既知関数値の伝播、ラムダ式／高階呼び出しのインライン展開、捕捉埋め込み、不要束縛の除去、既知コンストラクタ `match` の除去、`match` の押し込み）を有効にするかを選びます。
`on`（既定）は `-O1`〜`-O3` ビルド（ヘッダー・カーネル出力、`-g`、`--coverage`、`--overflow-report` を除く）で簡約を実行し、`off` は省略します。`-O0`・`-Os`・`-Oz` では設定によらず実行しません。
空または未設定は既定（`on`）で、ほかの値は IR を生成するコマンド（および `check --report specialization`）で `E2000` になります。値はビルドキャッシュのキーに入ります。
評価順序、トラップの種類と順序、解放の回数と順序、診断、終了コードは変わりません。`--trap-info` 指定時は呼び出し元のトラップ位置を継承する std 関数等をインライン展開しません。

`string` の内部表現（PM03・PM15・PM16・PB44）は単一の正規コンパクト表現であり、全コード単位が 0xFF 以下（ASCII と Latin-1）の文字列を 1 単位 1 byte で持ち、そうでない文字列は UTF-16 のまま持ちます（移行期の環境変数 `TSUZURI_STRINGS` は PB44 で廃止されました）。64-bit ターゲットでは、さらに長さ 1〜15 の Latin-1 文字列と長さ 1〜7 の UTF-16 文字列を 16-byte ディスクリプタ内にインライン格納（SSO、bit 61）します。
`{ ptr, i64 }` の長さの語の bit 62 が Latin-1、bit 61 がインライン SSO のフラグで、bit 63 は常に 0 なので `Maybe<string>` の niche（長さ −1）は変わりません。
値・長さ・添字・順序・等しさ・hash・表示・孤立サロゲート・所有権・host との ABI（常にヒープ UTF-16。`export` の結果は UTF-16 へ実体化・拡張し、import へ渡す引数は UTF-16 の複製。複製は残りの引数をすべて評価し終えてから作り、呼び出しのあとに解放します）は UTF-16 コード単位列の意味論と完全に一致します。
トラップも、長さの上限・孤立サロゲート・不正な入力の条件は同じ呼び出しで起きます。WebAssembly の heap（`--wasm-max-memory`。既定では 1 つの block が 16,777,184 bytes まで）の上限は、Latin-1 の文字列も UTF-16 の大きさ（1 単位 2 bytes）で数えるので、
上限を超える長さは同じ呼び出しで確保の失敗（`AllocationFailure`）の trap になります。heap の空きや native の malloc が実際に出せるかは表現で違い、ASCII・Latin-1 の文字列は半分の bytes で済むぶん大きな文字列を作れる状況があります
（`--allocator host` の WebAssembly は host の allocator が決めます）。
`for unit in text` の `unit` は、文字列の中の場所ではなく反復ごとの値です。Latin-1 やインライン SSO の文字列には 16 ビットのコード単位が独立したヒープ領域にないので、`ref unit` を反復のあとまで持ち越すことは `E1013` です（配列の要素は配列の中の場所なので、持ち越せます）。
`String.to_u16`／`of_u16` は、非インラインのヒープ UTF-16 文字列に対する `to_u16` のみ $O(1)$ のゼロコピー移送であり、インライン SSO 文字列（Latin-1・UTF-16 双方）では新規ヒープ UTF-16 バッファへ実体化し、ヒープ Latin-1 文字列では全単位を広げる（バッファを `realloc` で 2 倍にしてその場で広げる。伸ばせなければ新しいバッファへ移る）・`of_u16` で狭める（その場で詰めて `realloc` で縮める）$O(n)$ の変換になり、結果の値は変わりません。
native と `--wasm-feature simd128` の WebAssembly は Latin-1 の走査・比較・変換に 128-bit vector の kernel を使い、simd128 なしの WebAssembly は scalar の kernel を使います
（測定と判断は [ベンチマーク](benchmarks.md)、実装は [コンパイラ構成](architecture.md) の「コンパクト文字列（PM03）」および「インライン SSO（PM16）」にあります）。

- ソースファイル拡張子は `.tz`（通常のプログラムコード）、`.tt`（型クラス宣言）、`.tc`（コンピュテーション式ビルダー）です。
  ファイルエンコーディングは UTF-8（先頭 BOM の有無を許容）、改行コードは LF または CRLF に対応します。識別子は ASCII 英字またはアンダースコア `_` で始まり、英数字または `_` が後続します。
- 予約語は以下のとおりです:
  `fn` `def` `rec` `and` `export` `extern` `private` `record` `union` `type` `const` `test` `bench` `class` `instance` `deriving` `let` `do` `return` `yield`
  `for` `in` `to` `downto` `while` `break` `continue` `mut` `ref` `deref` `new` `as` `if` `then` `elif` `else` `match` `with` `when`
  `true` `false` `dyn`
  これらは関数、変数、フィールド、モジュールの識別子名として使用することはできません（ただし `refs` や `ref_count` などの部分一致名は使用可能です）。
  `bench` は G18 で追加された予約語です。以前に識別子 `bench` を使っていたコードは `E0002` となるため、`benchmark` などへの改名が必要です（互換性を破る変更点です）。
  予約語の集合はすべての入力（マニフェスト付きパッケージ、単一ファイル、スクリプト、REPL、標準ライブラリ）で同一の上記一覧です（[安定性と互換性の方針](stability.md#バージョンと互換性)）。
  `of` は `union` の case 宣言の内部でのみ予約される文脈キーワードであり、それ以外の場所では通常の識別子として扱われます。
  `where` も関数ガードの後置束縛を開始する位置でのみ認識される文脈キーワードです。`namespace` および `using` はファイル先頭の宣言位置でのみ認識される文脈キーワードです。`tzroutine` は直後が同じ行の `{` のときだけ式を始める文脈キーワードです（[tzroutine](#tzroutine)）。`select` は直後が `|` で、その次が `recv`・`send`・`default` のときだけ式を始める文脈キーワードで、`recv`・`send`・`default`・`from` はそのアームの先頭の中だけの語です（[select](#select)）。
  `pure` は `def` の直前、`own` は引数型全体の前でだけ修飾マーカーとして読み、それ以外では識別子に使えます。
  コロン記号の連続 `::` は、`def` の宣言名と型シグネチャの区切り、リストのコンス演算子 `head :: tail`、および名前空間・モジュールのパス（例: `Sample::Features::Shape.area`）として使用されます。
  識別子同士を空白を挟まずに連結し、末尾の要素が大文字で始まる（モジュールを指す）場合、または行頭の `namespace`／`using` 宣言内に現れる `::` がパス区切り文字として認識されます。パターンマッチにおける `x::xs` はリストのコンスとして解釈されます。
  なお、`Set.union` と `Routine.yield` のため、`union` と `yield` はモジュール関数の宣言名およびドットに後続するメンバー名としても使用可能です（変数名、型名、モジュール名としては使用できません）。単独の `yield` はコンピュテーション式の文のままです。
  同様に `new` は、ドットに後続するメンバー名としてだけ使用可能です（`Rc.new`、`Arc.new`。C10）。
  さらに `to` および `downto` は、レコードフィールド宣言・レコードリテラル／更新／パターンのフィールドラベル、ドットに後続するフィールド／メンバー／メソッド名（例: `edge.to`、`Slice.to`）、ならびにモジュール関数・型クラスメソッドの宣言名として使用可能です（G72）。無修飾のローカル変数名・裸の式位置では予約語のまま維持されるため、`select` の `| send edge.to to ch ->` や `for i = a to b` と競合しません。
- コメント構文には、行末までをコメントアウトする `//`（行コメント）と、ネスト記述が可能な `/* ... */`（ブロックコメント）が利用できます。 <!-- rule: LEX-004 -->
- ファイルの先頭（バイト 0）が `#!` で始まる場合、その 1 行（shebang 行。例: `#!/usr/bin/env -S tsuzuri script`）は行コメントとして読み飛ばされ、改行はそのまま残ります（G13）。`.tz`・`.tt`・`.tc` のどのソースにも同じ規則が適用され、位置（行・列）は shebang 行を含むファイルのまま数えます。BOM の後や 2 行目以降の `#!` はこれまでどおり構文エラーです。`#` で始まる正しいプログラムはないため、この規則で意味が変わる既存のプログラムはありません。
- `=`, `then`, `do`, `->` などのトークンに続く複数行の式ブロック（インデント本体）は、最初の式のインデントレベルを基準として解釈され、それより浅いインデントが出現した時点でブロックが終了します。明示的な波括弧 `{ ... }` によるブロック構文も使用可能です。ただし、次の行から始まりキーワード行の先頭より深く字下げされた `{ ... }` は、対応する `}`（直後の `;` を除く）の次が改行後のより浅い行かブロック終端トークンである場合のみ本体の全体となり、同じ列以上の行や同じ行の演算子・`;` の後の文が続く場合はそれらもインデント本体に含まれます（GD49）。また、キーワードと同じ行で本体が始まって終了した直後の行が、キーワード行の先頭より深く字下げされている場合は `E0002` です（D1、`let rec` を続ける `and` と行頭の継続演算子を除く）。空白区切りの関数適用は丸括弧 `( ... )` の内部でのみ改行を跨ぐことができます（GD51 D1。行頭の `*b`・`&b` と本体直後の行を除く）。
  インデントブロック内の `let` 文や式列は改行によって区切られ、ブロック途中の結果式には `unit` 型が要求されます。
  明示的な波括弧ブロック内の `let` 文は、従来どおりセミコロン `;` で区切ります。
- 関数定義は `def name :: 型 = ラムダ式` で記述し、C 言語や WASM ホストへ公開するエクスポート関数は `export def`、モジュール内非公開関数は `private def` とします。従来の `def` によるシグネチャ宣言と `fn`／`let` による実装を分離する記法も受理されます。そのほか、`record`／`private record`、`union`／`private union`、`type`／`private type`、`class`、`instance` の各宣言が用意されています。
- `Main.tz` に限り、トップレベル宣言に後続してトップレベルの `let` 束縛や式を直接記述してエントリーポイントを構成できます。
- ソースコードの制限として、**1 ファイルあたり最大 4 MiB**（`E0003`）、構文および式のネスト深度は最大 128 レベルまでとなります。長大で複雑な式は `let` 束縛を用いて適切に分割してください。

### ドキュメントコメント

```text
/// Returns the answer.
def answer :: i64 = 42
```

`///` は、直後に続く公開 API 宣言に対するドキュメントコメント（doc comment）を記述するための構文です。スラッシュ直後の先頭空白 1 文字が自動的にトリミングされ、複数行のコメントは改行で連結されます。なお `////` のようにスラッシュを 4 つ以上重ねた場合の本文は `/` で始まります。
付与可能な対象は、`def`（export、private、extern を含む）、`record`、`union`、`type`、`const`、`class`、および型クラス内のメソッド `def` です。
`fn` や `let` による実装ブロック、`instance`、フィールド定義、ローカル束縛、コンピュテーション式内の文、`test`、エントリーコード、またはファイル末尾に配置した場合は `E0002` エラーとなります。通常の `//` や `/* */` はドキュメント情報としては保持されません。
ドキュメントコメントは型検査や通常の IR 生成には一切影響を与えません。フォーマッタはコメント本文をそのまま保持し、LSP のホバー表示は定義位置を参照してこの説明文を提示します。
説明の行を `@deprecated` で始めると、その宣言は非推奨になります（新しい構文ではありません）。説明の各行の先頭の空白を除いて `@deprecated` で始まり、直後が行末か空白（スペースかタブ）である最初の 1 行が非推奨アノテーションで、その行の残りから前後の空白を除いたものが案内（空でもよい）です。`@deprecatedX` はアノテーションではなく、2 つ目以降の `@deprecated` の行は通常の説明です。`tsuzuri doc` と LSP のホバーは、この行も説明として表示します。
警告の対象は `def`（`extern def` を除く）、`record`、`union` で、`const`、`type`、`class`、メソッド、`extern def` の非推奨アノテーションは表示されるだけです。別のパッケージ（標準ライブラリを含む）が非推奨の宣言の名前を書くと、警告 `W1005`（`'LegacyLib::Old.old' is deprecated: use LegacyLib::Old.next instead`。案内が空なら `'...' is deprecated; see its documentation for a replacement`）が出ます。
参照の種類は、関数、record の構築と型の注釈（パターンの中の型注釈を除く）、union の case の構築とパターンで、case は union の非推奨アノテーションを使います（`Light.Red` は case の位置に 1 件です）。案内は 200 文字までで、超えると `...` で切ります。同じパッケージの中の使用（`Tsuzuri.toml` のないプロジェクトは全体で 1 つのパッケージ）には出ません。W1005 は既定で有効で、`--deny-warnings` で終了コード 1 になり、警告の有無は互換性の保証の対象外です（[安定性と互換性の方針](stability.md#非推奨の手順)）。`@deprecated` の有無で、生成される IR は変わりません。

説明の行を `@complexity`・`@since`・`@see` で始めると、宣言に計算量・版・関連する宣言を付けられます（新しい構文ではありません。`@deprecated` と同じ「行頭のタグ」の規則です）。各行の先頭の空白を除いた最初の語がタグそのもので、直後は行末か空白（スペースかタブ）です。`@complexityX` はタグではありません。値は、タグの後ろから行末までの前後の空白を除いたもの（空でもよい）です。`@complexity` と `@since` は最初の 1 行だけが有効で、`@see` は何行でも書けます。`tsuzuri doc` と LSP のホバーは、これらの行も説明として表示します。コンパイラは値を検査せず、診断も出さず、生成される IR も変わりません。標準ライブラリの値は `node scripts/gen-docs.mjs` と `cargo test --test std_tags` が検査し、標準コレクションの計算量の表（[標準コレクションの計算量](#標準コレクションの計算量)）は `@complexity` から作られます。書き方と規則は [構造化タグ](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/modules/doc-comments.md) です。

`tsuzuri doc <file|directory> -o <outdir> [--target native|wasm32|wasm64|TRIPLE] [--json]` コマンドは、プロジェクト全体の型検査を完了した後に、公開宣言のみを抽出して Markdown 形式のドキュメントを生成します。入力には `.tzlib`（[単一ファイルのパッケージ（`.tzlib`）](#単一ファイルのパッケージtzlib)）も渡せます。`--target` を省くとコンパイラを動かしているマシンのターゲットになります。
ライブラリのドキュメント生成に対応するため、ディレクトリ入力であっても `Main.tz` の存在は必須としません。階層化されたモジュールのページは `Geometry.Point.md`（見出しおよび一覧での表示表記は `Geometry::Point`）、モジュール一覧ページは `index.md` として出力されます。
ページ名は決定論的にソートされ、ページ内のシグネチャはソースコードでの出現順序に従います。型変数、制約、region、およびアクティブパターンの宣言名が忠実に保持されます。
型クラスは常に public としてメソッドを含めて出力され、個々の `instance` 実装はドキュメント化されません。定数 `const` は型のみが表示され、初期化式の内容は省略されます。
ドキュメント生成の対象は入力されたソースコード上の宣言であり、コンパイラ内部の組み込み関数一覧についてはこのドキュメントを参照する形式となります。完全な std ソース構成を持つ `std` ディレクトリを入力することも可能であり、同一モジュールに属する `.tz` と `.tc` は 1 ページに統合して出力されます。
`--json` オプションは診断メッセージの出力形式のみに作用します。`target`、`emit`、`optimization`、`cpu`、`debug` などのコンパイル専用オプションを指定した場合は `E2000` エラーとなります。`tsuzuri doc` は例を実行しません。例の実行は `tsuzuri test --doc` が行います。
`tsuzuri doc` と LSP のホバーは、例のうち属性（下記）か隠し行のあるものだけを表示用に整えます。開きの行を `` ```tsuzuri `` にし、隠し行を除き、`run=OUT`（復号して末尾の空白を除いた OUT が空でないもの）の後ろに `Output:` と OUT の `text` フェンス（OUT が `` ``` `` を含むなら、含まない最短の 4 個以上の `` ` ``）を、`fails=CODE` の後ろに ``Compile error: `CODE`.`` を足します。属性も隠し行もない例、`tsuzuri` 以外のフェンス、記法の誤った例は 1 byte も変えません。`api-diff`・知識グラフ・`tsuzuri guide` は生の本文を使います。

#### doc の例（doc-test）

doc コメントの本文の 0 桁目から始まる `` ``` ``（3 個以上）のフェンスで、情報文字列の最初の語が `tsuzuri` のものが例です（`~~~` と、ほかの言語のフェンスの中の行は例になりません）。閉じは、開きより後ろで `` ` `` だけが同じ個数以上並ぶ最初の行です。本文の行をそのまま `\n` でつないだものが、1 つの独立したプログラムの `Main.tz` になります。本文の行が `#` だけか `# ` で始まるなら隠し行で、行頭の `#` と直後の空白 1 文字を取って使い、表示では除きます。
情報文字列の `tsuzuri` の後ろには属性を高々 1 つ書けます。属性なしは型検査だけ、`run=OUT` は native で実行して標準出力が OUT と一致すること（両方の `\r\n` を `\n` にし、末尾の空白を除いて完全一致）、`test` は本文の `test` が 1 件以上あってすべて通ること、`fails=CODE`（`E` と数字 4 桁）は型検査が拒否して最初の error のコードが CODE であること、`ignore` は検査しないことを表します。OUT はパーセント符号化で（`decodeURIComponent` と同じ。`%`・空白・タブ・LF・CR・`` ` `` は必ず `%25`・`%20`・`%09`・`%0A`・`%0D`・`%60`）、復号した byte 列は UTF-8 でなければなりません。
`tsuzuri test --doc PATH [--list] [--filter TEXT] [--index N]... [--json] [-O0|-O1|-O2|-O3] [--deny-warnings] [--warn implicit-copy]` が例を集めて走らせます。集めるのは `tsuzuri doc` が出す宣言（`private` でない `def`・`extern def`・`extern type`・`record`・`union`・`type`・`const`、`class`、説明のあるメソッド）の例で、`PATH` がパッケージならルートパッケージのソース（依存パッケージは除く）、`std` なら標準ライブラリのソースです。順序は `Project.sources` の順・ソース内の位置の順で、通しの 0 始まりの番号が `--index` と `--list` の番号、`{module}.{owner}#{number}` がラベル（`--filter` の部分一致の対象）です。例は 10,000 個までで、超えると `E1017`（`doc_example_limit`）です。
各例は独立して走ります。パッケージの例は、パッケージの全ソース・マニフェスト・依存を読み、`Main.tz` を例で置き換えたプロジェクトで、`std` の例は標準ライブラリだけのプロジェクトで型検査します。`Main.tz` の宣言の例は実行できない（置き換えると自分の宣言が見えない）ので `ignored` に数え、標準エラーに通知 1 行（`--json` では `W2001`）を出します。`run=` は 30 秒で打ち切ります。結果は `ok N - Module owner#number`／`not ok …`（失敗の下に `failure:` と `at: path:line`）、要約は `P passed; F failed; I ignored` で、`--json` は `{"type":"doctest",...}` と `{"type":"summary",...}` の行です。失敗があれば最初に失敗した例の開きの行に `E2006`（`doc_test_failed`）を出して終了コード 1、引数の誤りは `E2000` で終了コード 2 です。`--doc` は `test` だけで受け付け、`--coverage`・`--seed`・`--affected`・`--contracts`・`-g`・`-o`・`--target`・`--link`/`-l`/`-L` とは組み合わせられません。`test` の例は `tsuzuri test` と同じく、折り返した整数の演算を報告して失敗にします（`--allow-overflow` で警告にとどめます。`run=` の例は `run` と同じく報告しません）。例の契約は `run` と同じく検査し、例の警告は無視しますが、`--deny-warnings` のときは例の `Main` に出た最初の警告（`--warn` で有効にしたものを含む）で失敗します。
記法の誤り（未知・重複・併用の属性、`fails=` の値、`run=` の符号化、インデントしたフェンス、閉じのないフェンス、空の本文）は `E2011`（`doc_example_invalid`）です。`tsuzuri test --doc` は `E2011` を最大 50 件集めて出し、例を 1 つも実行せずに終了コード 1 になります。`check`・`doc`・LSP は `E2011` を出さず、そのフェンスを通常の本文として扱います。
標準ライブラリの公開関数（大文字で始まるビルダー操作と、`Json` の derive の 10 関数を除く）には例があり、`tests/std_examples.rs` が数を検査します。新しい公開関数を std に足すときは、同じ形式の例を付けます。
ドキュメントコメント内の Markdown、コードフェンス、HTML はそのままエスケープせずに出力されるため、外部からの信頼できないコメントを表示するビューア側で適切なサニタイズを実施してください。

出力先ディレクトリが存在しない場合は親ディレクトリも含めて自動生成されます。既存のディレクトリを出力先として指定する場合、4096 バイト以内の通常ファイル `.tsuzuri-docs` が存在し、その中に `generated by tsuzuri doc` の識別文字列が含まれている必要があります。
出力先やマーカーファイルに対するシンボリックリンク、ソースファイルを含むディレクトリの指定、ならびに `index.md` や大文字小文字の違いのみで衝突するページ名が存在する場合は `E2003` エラーとなります。
同一ファイルシステム上の一時ディレクトリですべてのページを完全に生成した後、既存の出力を退避したうえでアトミックにディレクトリを置換します。公開処理が失敗した場合は旧出力を安全に復元し、復元に失敗した場合でも退避先のパスを診断メッセージで明示してデータを保護します。
正規のマーカーファイルが配置された出力ディレクトリはツールの完全な管理下とみなされ、全体がアトミックに上書き置換されるため、手動で作成したファイルを混在させないでください。

### 知識グラフ（kg）

`tsuzuri check`、および `-O0` 指定時の `build`・`run`・`test`（`test` は既定 `-O0`）は、プロジェクト（`Tsuzuri.toml` か `Main.tz` のあるルート）を解析するたびに、ナレッジグラフ（知識グラフ）を `target/tz/kg/` に書きます（G26・G27・PB41、D-60）。リリース最適化ビルド（`-O1`〜`-O3`・`-Os`・`-Oz`。`build`・`run` の既定 `-O3` を含む）では既定で生成を省略します。宣言がノード（`nodes.jsonl`）、`contains`・`calls`・`uses_type`・`implements`・`instance_of`・`imports`・`tested_by` の関係が辺（`edges.jsonl`）で、テストの番号・関数の事実・型のレイアウト・診断・英語の要約カードが付きます。入力（ソースとマニフェスト）・schema・コンパイラが前回と同じなら何も書かず、書くときは一時ディレクトリから入れ替えるので、リーダが混ざった内容を見ることはありません。`--kg`（`TSUZURI_KG=1`）は最適化ビルドや単独のファイルでも書き、`--no-kg`（`TSUZURI_KG=0`）は書かず、`--kg-dir DIR`（`TSUZURI_KG_DIR`）は格納先を変えます。`--kg`・`--no-kg`・`--kg-dir` はほかのコマンドでは `E2000` です。書けないときは `W2001` の警告 1 行（`kg not updated: …`）だけで、診断・終了コード・成果物は変わりません。`tsuzuri kg build|verify|clean|export` は明示的に作る・確かめる・消す・出力するコマンドで、`--std` は標準ライブラリの知識グラフ（コンパイラのキャッシュの `kg-std/`）を扱います。`tsuzuri kg brief|show|callers|callees|uses|tests-for|search|path` はソースを読まずにグラフから答え（ID は短く書け、曖昧・未知は `E2000` の `kg_ambiguous_id`・`kg_unknown_id` で終了コード 1）、`tsuzuri kg find TYPE` はシグネチャの型で関数を探します（`exact`・`borrow`・`partial` の段。基本の型に決まった制約は組み込みの class の規則で確かめ、ほかは確かめない）。`tsuzuri find [--project DIR] [--module NAME] [--limit N] [--json] QUERY`（または `--result TYPE`・`--takes TYPE`）は同じ照合を std の知識グラフと、`--project` のときそのプロジェクトの知識グラフに対して行うコマンドで（G25、D-60）、カレントディレクトリを読まず、0 件でも終了コード 0、引数と読めない問い合わせは `E2000`（`find_bad_arguments`。終了コード 2）、どのモジュールにも当たらない `--module` は `find_unknown_module`（終了コード 2）、`--project` の誤りは `E2009` などで終了コード 1 です。`tsuzuri kg impact (--git REV | --from PATH [--to PATH])` は 2 つの版の差（`api-diff` と同じ文言の公開 API の変更、非公開の変更、効果・箇所・再帰の変化、警告の増減）と、変わったモジュールから呼び出しを逆に深さ 8 までたどって届くテスト（base と head の両方のグラフを別々に探索）を出し、終了コードは常に 0 です（G28、D-60）。マニフェスト（`Tsuzuri.toml` 等）や依存が変わった場合（`the manifest or a dependency changed`）、定数（`const`・`const def`）・型（`type`・`record`・`union`・`extern` 型系・`@c_layout`）・`using` が変わった場合（`a constant or a type changed`）、どちらかのグラフに辺がない場合、コンパイラや schema が違う場合、または深さ 8 を超える呼び出し元がある場合は、安全側に倒して全テストを選びます。`tsuzuri test --affected BASE` はそのテストだけを実行し、0 件なら終了コード 0 です。`--git` と `--affected` の未知のリビジョンは `E2000` の `unknown_git_revision`（終了コード 1）です。`tsuzuri mcp [--root DIR] [--kg-dir DIR]`（G29、D-60）は、標準入出力の MCP サーバーで、`check`・`guide`・`explain`・知識グラフの照会・`kg find`・`kg impact`・`fix --dry-run`・`kg diagram` と同じ答えを 12 の読み取り専用のツールで返します（ファイルを書かず、子プロセスとネットワークを使わず、知識グラフが古ければメモリの上に作る）。`tsuzuri kg diagram KIND [ID]`（G30、D-60）は、知識グラフの行だけから 7 種類の図（`module`・`types`・`calls`・`concurrency` は Mermaid か DOT、`ownership`・`layout` は Markdown、`transitions` は共用体の `match` のアームをソースから読む状態図）を決定的に作り、ID の要らない `modules`・`types`・`concurrency` を知識グラフの `views/*.mmd` に入れます。ノードの ID は番号、ラベルは引用してエスケープし、誤りは `E2000` の `diagram_*`（終了コード 2）、`transitions` のソースが知識グラフと違えば `E2009` です。形式は `_tsuzuri/language-reference/compiler/kg-format.md`、使い方は `_tsuzuri/language-reference/compiler/kg.md` にあります。

### 公開 API の差分（api-diff）

`tsuzuri api-diff <old> <new> [--target native|wasm32|wasm64|TRIPLE] [--json] [--effective]` は、パッケージやプロジェクトの 2 つの版の公開 API を比べ、変更を 1 行ずつ標準出力へ出します（G19 Phase 2）。`<old>` と `<new>` はそれぞれディレクトリか、そのルートの中のファイルか、`.tzlib`（[単一ファイルのパッケージ（`.tzlib`）](#単一ファイルのパッケージtzlib)）で、`Main.tz` は要りません。引数が 2 つでない場合、`--json`／`--effective`／`--target` を重複して指定した場合、ほかのオプションを渡した場合は `E2000`（未知のターゲットは `unknown_target`）で、終了コード 2 です。フラグは入力の前後に置け、`--` 以降はパスです。
比べるのは、ルートのパッケージ（マニフェストのない入力ではすべてのソース）の、`private` でない `def`、`extern def`、`extern type`、`record`、`union`、`type`、`const`、すべての `class`、`instance`、ビルダーの別名（`@alias`）です。`tsuzuri doc` と同じ宣言の走査でシグネチャの文字列を作ります。型検査はせず、git と registry の依存は取得せず（`Tsuzuri.lock` も読まず）、依存パッケージの宣言は API に入れません。`test`、`bench`、本体、トップレベルの式は見ません。構文エラーは診断として出し、終了コード 1 です。`--target` を省いたとき、どちらかの版が `[sources]` のターゲットのキーか語の `cfg` を持つなら（[ターゲット別のソース（`[sources]`）](#ターゲット別のソースsources)、[宣言ごとのターゲットの条件（`@cfg`）](#宣言ごとのターゲットの条件cfg)）、サポートするすべてのターゲットのプロファイル（`macos-aarch64`・`linux-aarch64`・`linux-x86_64`・`windows-aarch64`・`windows-x86_64`・`wasm32`・`wasm64`）で比較します。選ばれるソースと残る宣言が同じプロファイルは 1 つにまとめて計算（`--effective` の型検査を含む）し、すべてのプロファイルで共通の変更はそのまま、一部のプロファイルだけの変更は `[windows]` のようなラベル（JSON では `"targets"` に `cache_key` の配列）を付けて報告し、どれかのプロファイルに破壊的な変更があれば終了コード 1 になります。どちらの版もターゲットに依存しないなら 1 回だけ比較します。`--target` を指定すると、そのターゲットだけを比較します（E38）。
宣言は `名前空間::モジュール.宣言` で見分けます。record の field、union の case、class のメソッドは `.名前` を足し、`instance` は宣言したモジュールで修飾した `Module.Class<Type>`、アクティブパターンは `(|Even|Odd|)` が名前です。シグネチャの型変数・region・宣言した長さパラメーター（`const N: i64`）の名前は最初に出てきた順の連番に置き換えて比べるので、名前の違い（`'a` と `'t`、`N` と `M`）は変更になりません。制約の順序と、定義のラムダが受け取る引数の個数も違いにしません。[匿名共用体](#匿名共用体)は書いた入れ子をフラット化し要素を並べ替えて比べるので、要素の順序の違いも変更になりません（既定の構文比較は型別名を展開しないので、`(Meters | string)` と `(f64 | string)` は別の型です。`--effective` では同じ型です）。ただし、既定の構文比較が読む、チェッカーの拒否する名前だけが違う要素（`(Maybe<'a> | Maybe<'b>)`、`E1041`）の順を決める描画は 1 つの宣言につき 4,096 回までなので、そのような要素の組でシグネチャのほかの部分にも名前が現れるものを多く持つシグネチャや、そのような要素が多く対称なシグネチャでは、要素の順序の違いを変更と報告することがあります。名前空間（パッケージの `namespace` を含む）やモジュール名を変えると、すべての宣言が削除と追加になり、`changed namespace` の行が 1 行足されます。
breaking は、公開宣言の削除、シグネチャ（型、制約、region、型パラメーター、`export`）の変更、record の field の追加・削除・変更・並べ替え（構築式が壊れる）、union の case の追加・削除・変更・並べ替え（網羅的な `match` が壊れる）、既定の実装のない class メソッドの追加、メソッドの削除・シグネチャの変更・既定の実装の削除、superclass の変更、`deriving` と `instance` の削除です。non-breaking は、宣言、`export`、`instance`、`deriving` の追加、既定の実装のある class メソッドの追加、説明の変更、`@deprecated` の追加と削除です。
出力は、テキストなら `breaking: removed def Main.g` のように `<severity>: <action> <kind> <name>` で始まる行（後ろに宣言のシグネチャが続き、breaking が先で、それぞれ名前順）、`summary: N breaking, M non-breaking`、省略や版の `note:` 行です。`--json` なら JSON Lines で、変更の行のキーは `type`（`change`）、`severity`、`action`、`kind`、`name`、`old`、`new`、`note`、最後の行のキーは `type`（`summary`）、`breaking`、`non_breaking`、`omitted`、`old_version`、`new_version`、`compatible_versions` です。キーは増えることはあっても、消えたり名前が変わったりしません。出す変更は 1000 件までで（breaking を先に）、超えた分は `omitted` と `note: N more changes not shown` に入ります。同じ入力からは同じ出力が出ます。
終了コードは、互換性のない変更がなければ 0、あれば 1 です。入力が読めない場合、構文エラー、シンボリックリンクの入力（`E1011`）、4 MiB を超えるソース（`E0003`）、ソースの数や依存グラフの上限（`E1017`）は、診断を標準エラー出力へ出して 1 です。両方のマニフェストの `version` が `MAJOR.MINOR.PATCH` で、新しい版が古い版の互換の範囲（1.0.0 以降は同じ `MAJOR`、それより前は同じ `0.MINOR`）に入っているのに breaking な変更があれば、その注記を出します。
既定は上記の構文比較です。`--effective` は `doc` と同じ依存の読み込みで両方を型検査し、alias 解決後の型、ケースが 2 つ以上のアクティブパターンのペイロードの型（既定の構文比較は `'T` のまま比べません）、実際の値渡し／共有借用／可変借用、型・高階型・長さパラメーター、制約、入れ子の純粋関数型、型検査済みの region の対応を比べます。書かれた形が前後で同じ変更は、比較に使った解決後の形で示します。関数の class 制約は明示節だけでなく inline／alias 経由の型検査済みの要求を含め、既存の instance／superclass 解決で呼び出し側に残る要求を集合として比較します。表記・順序・重複と、すでに満たされた具体型の要求では差分を出しません。モジュール関数は推論・呼び出し先から伝播した必要なシグネチャも比較し、具体型のモジュールで解決済みの要求を除きます。公開 alias 自体の inline 制約も、ローカルな使用箇所に依存せず比較します。所有権による `Copy` 推論と class 要求の固定点伝播が完了した後、generic 特殊化の直前の要求を使います。依存は取得せず、依存の宣言は API に入れません。依存や型検査のエラーは終了コード 1 で、構文比較へ戻したり部分的な結果を出したりしません。`pure` の削除や保証する呼び出し段階の変更は breaking、引数規約も特殊化の証明義務も変わらない関数への `pure` の追加は non-breaking です。`--effective` では generic template への追加を、特殊化ごとの純粋性・所有条件の義務が増すため保守的に breaking とします。たとえば `own 'a` のシグネチャが同じでも、`Rc` を受け取れていた呼び出しは plain-data の条件で拒否されます。非公開 helper の保留義務も、型引数の対応に沿って公開 wrapper へ伝播します。通常の generic 関数内の明示的な純粋 callback の型・capture・実行する本体の型に由来する保留義務も含みます。その場で実行する tzroutine の本体・並列 callback・閉じたローカル callable も既存の効果解析と同じ段階で扱い、返す通常 callback の後の実行は純粋な factory の保証に含めません。複数段や相互再帰でも同様で、具体化して充足した義務を無関係な型変数へ転嫁せず、型変数の改名だけでは変更にしません。class の既定実装と instance のメソッドの残余義務も、型引数を代入しメソッド名で整列して比較します。既定実装の追加自体は non-breaking のままです。`--effective` は未使用 template 内の完全に具体化した generic 参照、静的に選ばれる class／演算子の呼び出し、具体 instance のメソッドと既定実装も実際に特殊化して検査します。途中の通常 helper も含め、所有条件や選択した class メソッドの効果が不正なら解析エラーを返します。class メソッドへの追加は既存 instance の義務を増すため breaking です。どちらのモードも本体の挙動、性能、`const` の値の互換性を証明しません。alias の置き換えをそのまま変更とするのは既定の構文比較だけです。`tsuzuri publish` は `api-diff` を呼ばないので、公開の前に、前の版のチェックアウトと比べます（[安定性と互換性の方針](stability.md#公開-api-の差分)）。

### 1 ファイル = 1 モジュール

<!-- rule: MOD-001 --> <!-- rule: MOD-002 --> <!-- rule: MOD-003 --> <!-- rule: MOD-004 --> <!-- rule: MOD-009 --> <!-- rule: MOD-010 -->

`tsuzuri fmt [--check] <file|directory> [--json]` コマンドは、コードの意味論を一切変更することなく、空白文字とインデントを保守的かつ美しく整えます。
ディレクトリを指定した場合は、その直下に存在する `.tz`、`.tt`、`.tc` ファイルのみが対象となり、型検査、LLVM、エントリーポイントの解決は不要です。
`Tsuzuri.toml` に `[sources]` があるディレクトリを指定した場合は、そのパッケージのすべてのターゲットのソースが対象になります（[ターゲット別のソース（`[sources]`）](#ターゲット別のソースsources)）。
4 スペースのインデント、演算子や区切り記号の周囲の空白、コメント外の行末空白の除去、およびファイル末尾の単一改行を適用します。
行幅に応じた自動改行、宣言の並べ替え、式の構造変更は行いません。明示的な関数呼び出しや添字アクセスと、空白区切りの引数適用の構文的差異は確実に保持されます。推奨されるネスト深さ・行幅・記法・命名規約については [コーディングスタイル](#コーディングスタイル) を参照してください。
コメント本文および文字列リテラルの内容はバイト単位で完全に保持され、先頭 BOM と shebang 行も維持されます。出力される改行コードは、ファイル内の CRLF の出現数が孤立 LF より多ければ CRLF、それ以外は LF に統一されます。
フォーマット処理の前後で AST の構造を位置情報を除いて厳密に比較検証し、構文の意味論が変化する場合は書き込みを行いません。
`--check` オプション指定時はファイル書き込みを行わず、差分が検出された場合に終了コード 1 で終了します。通常実行時は変更が必要なファイルのみをアトミックに置換します。
ファイル権限は維持され、シンボリックリンクや特殊ファイルは拒否されます。ハードリンクは置換処理（rename）によって安全に切り離され、他のリンク先ファイルが意図せず書き換えられるのを防ぎます。

各 `.tz`、`.tt`、`.tc` ファイルは、プロジェクトルートからの相対パスに基づいて 1 つのモジュールを定義します。例えば `Geometry/Point.tz` は、名前空間 `Geometry` に属する `Point` モジュールを定義し、ソースコード上では `Geometry::Point` と参照します。
モジュール名は、大文字と小文字を厳密に区別する ASCII 識別子であり、アンダースコア `_` 単独や字句上の予約語を使用することはできません。
モジュール名（拡張子を除いたファイル名本体）は必ず英大文字で始める必要があります。例えば `point.tz` は `E1011` エラーとなり、`Point.tz` への改名が案内されます（なお、ディレクトリ名は小文字であっても問題ありません）。
ファイル内にインラインで記述する `module` 宣言、モジュールの入れ子定義、および同一モジュールの複数ファイルへの分割はできません。モジュールが属する名前空間の階層関係は、ディレクトリ構造またはファイル先頭の `namespace` 宣言によって表現されます（詳細は [名前空間](#名前空間namespaceusing) 参照）。
拡張子ごとに記述可能な宣言内容は明確に規定されています。

| 拡張子 | 許可される内容 |
|---|---|
| `.tz` | `record`、`union`、`type`、`const`、`def`／`fn`、`instance`。`Main.tz` ではトップレベル式の実行も可能 |
| `.tt` | 複数の `class` 宣言およびその内部のデフォルトメソッド。レコード、union、型別名、トップレベル関数、インスタンス、トップレベル実行は不可 |
| `.tc` | ファイル名と同一の名前を持つ 1 つのコンピュテーション式ビルダーの操作関数、補助関数、定数、レコード、union、型別名、インスタンス、ビルダーの別名（`@alias`）。トップレベル実行は不可 |

`.tz` や `.tc` 内に記述できる関数、レコード、union の個数や、`.tt` 内に記述できる型クラスの個数に上限（「1 つだけ」という制約）はありません。
ただし、`.tc` には少なくとも 1 つのビルダー操作関数を実装する必要があります。ビルダーを宣言する構文はなく（ファイル名がビルダー名です）、ビルダーのネスト定義もありません。宣言できるのは、ビルダーの別名だけです（[ビルダーの別名](#ビルダーの別名alias)）。
同一の相対パスにおいて、拡張子のみが異なる重複ファイル名を配置することは禁止されています。例えば `Name.tz` と `Name.tt`、あるいは `Name.tc` を同一ディレクトリに共存させることはエラーとなります（異なるディレクトリに同一の名前を持つファイルが存在する場合は別モジュールとして扱われます）。
旧拡張子 `.tzr` は入力として拒否されます。`.tz` へ改名し、`class` 宣言は `.tt` へ分離してください。
旧拡張子や無関係な拡張子を持つ隣接ファイルは、コンパイラによる自動探索の対象から除外されます。

コンパイラは、ルートディレクトリ配下に存在する **すべての `.tz`・`.tt`・`.tc` ファイル** を再帰的に探索し、正規化された相対パスのバイト順序に従って決定論的に型検査・コンパイルします。
他から参照されていない未使用のモジュールやビルダーであっても、すべて等しく検査の対象となります。
ディレクトリを入力として指定した場合はそのディレクトリ自身がプロジェクトルートとなり、直下の `Main.tz` がエントリーポイントとして選定されます（例えば `App/Main.tz` はこのルート下では `App::Main` モジュールとなり、エントリーポイントにはなりません）。
単一ファイルを直接入力として指定した場合はその親ディレクトリがルートとなり、上位のプロジェクトルートを推測することはありません。例えば `Geometry/Point.tz` を直接指定してビルドした場合、その単一実行においては `Point` モジュールとして処理されます。
事前のインポート宣言や、CLI 上で全ソースファイルを個別に列挙する手間は不要です。
パスを構成する各ディレクトリ名は有効な ASCII 識別子である必要があり、`_` 単独および予約語は拒否されます。また、標準ライブラリの予約モジュール名を先頭のディレクトリ名として使用することはできません。
ドットから始まる隠しファイルや隠しディレクトリは探索時に無視され、ソースファイルやディレクトリに対するシンボリックリンクは `E1011` エラーとして拒否されます。
パスの階層深度は最大 16 階層、名前長は最大 255 バイト、プロジェクト全体のソースファイル数は最大 4096 件、ディレクトリ数は最大 1024 件を上限とし、これを超過した場合は `E1017` リソース上限エラーとなります。
関数、型、レコード、case、型クラス、ビルダーは、`Geometry::Point.distance` のように完全修飾して参照することが可能です（同名のローカル変数がスコープ内に存在する場合は、フィールドアクセスが優先されます）。
名前空間同士、および名前空間とモジュール名の結合には `::` を用い、モジュール名とその内部メンバーの結合には `.` を用います。
標準ライブラリの各モジュールは名前空間 `std` に属しており、`Maybe.map` のように名前空間を省略して簡潔に記述することも、`std::Maybe.map` のように完全修飾して記述することも可能です（詳細は後述の「標準ライブラリ」節を参照）。任意の検索パス（インクルードパス）の追加はサポートされていません。

#### 名前空間（namespace／using）

名前空間は、関連する複数のモジュールを論理的なグループとしてまとめるための機構です。名前空間に直接所属するのはモジュールのみであり、関数、レコード、union などの具象宣言は常にいずれかのファイル（モジュール）の内部に属します。
モジュールの完全名は、所属する名前空間とモジュール名を `::` で結合した形式となります。ファイルの先頭に `namespace [親::]名前` を記述することで、そのファイルが属する名前空間を明示的に指定できます。入れ子になった階層的な名前空間も `::` で区切って表現します。

```text
namespace Sample::Features

union Shape =
    | Circle of f64
    | Rect of f64 * f64

def area :: Shape -> f64 = \shape ->
    match shape with
    | Circle r -> r * r * 3.141592653589793
    | Rect (w, h) -> w * h
```

- `namespace` 宣言はファイル内の最初の宣言として単独の行に記述する必要があります。キーワードの後やパスの途中で改行を入れた場合は `E0002` 構文エラーとなります（`using` 宣言も同様です）。ドキュメントコメントを記述する場合は、`namespace` 宣言よりも後ろの宣言に対して付与します。同一ファイル内に 2 つ以上の `namespace` 宣言が存在する場合や、宣言がファイル途中に配置されている場合は `E0002` エラーとなります。
  パスの各要素は空白を挟まずに `::` で結合します。`namespace Sample.Features` のようにドット `.` を用いた場合は `E0002` エラーとなり、診断メッセージで `::` を用いた正規の記法が案内されます。
  `namespace` および `using` は文脈キーワードであり、宣言位置以外の場所では通常の識別子名として使用可能です。
- 明示的な `namespace` 宣言を持たないファイルの名前空間は、パッケージのデフォルト名前空間の末尾に、プロジェクトルートからの相対ディレクトリパスを連結した形式となります（例えば `Geometry/Point.tz` は `既定::Geometry` に属します）。
- パッケージのデフォルト名前空間は、マニフェスト `Tsuzuri.toml` の `[package]` セクション内 `namespace` キーで指定します。未指定の場合はパッケージ名を PascalCase に変換した名前（例: `geometry-core` は `GeometryCore`）となり、`Tsuzuri.toml` が存在しない場合はルートディレクトリ名から導出されます。
  ディレクトリ名が kebab-case の場合は同様に PascalCase に変換され、有効な識別子として使用できない名前である場合はグローバル名前空間に配置されます。
- 同一の完全修飾名を持つモジュールが複数のファイルで重複して宣言された場合、および完全修飾名からデフォルト名前空間を除いた内部名が別のファイルと重複する場合も `E1011` エラーとなります。標準ライブラリの各モジュールはすべて名前空間 `std` に属します。
- 名前空間のネスト階層は最大 16 要素までとなります。デフォルト名前空間の直下の第 1 要素、およびディレクトリパスの先頭要素として、標準ライブラリの予約モジュール名を使用することはできません（`E1011`）。
  また、`std` で始まる名前空間（`namespace std`、`namespace std::Tools`、あるいはデフォルト名前空間としての `std`）は標準ライブラリ専用として保護されており、ユーザー定義モジュールで使用することはできません（`E1011`）。

モジュールパスの解決は、参照元のファイルが属する名前空間から外側の名前空間へと順次プレフィックスを補完しながら行われます（C# の名前空間解決規則と同様の順序です）。
例えば `namespace Sample` に属するファイル内では、`Sample::Shape.area` も `Shape.area` も同一の `Sample::Shape` モジュールの `area` 関数へと解決されます。
また `namespace Sample::Codebase` に属するファイル内で単に `Shape` と記述した場合、まず `Sample::Codebase::Shape`、次いで `Sample::Shape`、最後にグローバルな `Shape` の順序で検索が行われます。
`Sample.Shape.area` や `Geometry.Point.distance` のように名前空間とモジュールをドット `.` で連結した場合は、`.` の左辺が値またはモジュール識別子として解釈されてしまうため `E1002` または `E1004` エラーとなります。診断メッセージにおいて `::` を用いた正しい修飾記法が提示されます。

モジュール名と同一の名前を持つ型（`record`、`union`、`type`、`extern type`）の完全名は、そのモジュールの完全名そのものと一致します。例えば `namespace Sample` の `Point.tz` 内に定義された `record Point` の完全名は `Sample::Point` であり、インスタンス生成時は `Sample::Point { x: 1.0, y: 2.0 }` と記述します。また `Shape.tz` 内の `union Shape` の case コンストラクタも、通常の関数と同様にモジュールのメンバーとして `Sample::Shape.Rect` のように参照します。
`Sample::Point.Point` や `Sample::Shape.Shape.Rect` のようにモジュール名を無意味に重ねて記述した場合は `E1004` エラーとなり、診断メッセージで `Sample::Point` などの簡潔な記法が案内されます。診断メッセージ内の型表示も `Sample::Point` となります（パッケージのデフォルト名前空間内のモジュールについては、冗長さを避けるためデフォルト名前空間を省略して `Point` のように短縮表示されます）。標準ライブラリの `Maybe<'a>`、`Result<'a, 'e>`、`Seq<'a>` なども同様の規則に従い、完全名は `std::Maybe` などとなります（`Maybe.Maybe` とは記述しません）。
無修飾の型名 `Point` もモジュールパスと同様の順序で探索されるため、別の名前空間に `Other::Point` が存在していても曖昧性なく安全に解決されます。標準ライブラリについても同様であり、他のモジュール内に同名の `record Result` が存在していても、無修飾の `Result<i64, string>` は常に標準ライブラリの union 型として解決されます（ユーザー定義のレコード側を参照したい場合は `Checks.Result` のようにモジュール修飾します）。ただし、そのファイル自身の中で定義されたローカル宣言は外部モジュールよりも常に最優先されるため、同一ファイル内に `record Result` が宣言されている場合、そのファイル内での `Result` はそのレコード型を指し、標準の Result を使いたい場合は `std::Result<i64, string>` と明示的に修飾します。
この優先順位探索で見つからない型名については、従来どおりユーザー定義モジュール群、次いで標準ライブラリの順序で一意な宣言が検索されます。

`using 名前空間` 宣言は、`namespace` 宣言の直後、他の宣言よりも前の位置に記述します。指定した名前空間の直下に存在するモジュール群を、名前空間修飾を省略したモジュール名単体で参照できるようにインポートします。

```text
namespace Sample

using Sample::Features

def main :: unit -> i32 = \() ->
    Shape.area (Shape.Rect (3.0, 4.0)) |> ignore
    0
```

- `using` で指定する名前空間の解決も、現在のファイルの名前空間から外側の名前空間へと向かって探索されます（例えば `namespace Sample` のファイル内の `using Features` は `Sample::Features` として解決されます）。
- 名前解決において、`using` で取り込まれたモジュールは、ファイル自身の名前空間の直後に検索されます。ファイルと同一の名前空間に属するモジュールが常に最優先され、`using` で合致するものが見つからない場合にのみ、さらに外側の名前空間の検索へとフォールバックします。
  なお、入れ子になった下位の名前空間そのものが暗黙に取り込まれることはありません（例えば `using Sample` と記述しても、`Features::Shape` のような短縮表記はできません）。
- 複数の `using` 宣言によって同一名のモジュールが同時に取り込まれ、かつファイル自身の名前空間にその名前のモジュールが存在しない場合、そのモジュール名を使用すると競合エラー `E1004` となります。名前空間を用いて明示的に修飾してください。
  無修飾の型名として参照する場合も同様です（ファイル自身が同名の型や型クラスを宣言している場合を除きます）。
- 存在しない名前空間の指定、モジュール単体を指す `using` の記述、および同一名前空間の重複指定は `E1011` エラーとなります。また `using` 宣言の配置位置の誤りは `E0002` となります。

アプリケーションのエントリーポイントは、名前空間の宣言内容にかかわらず、ルートパッケージ直下の `Main.tz` として一意に定まります。
コンパイラ内部および LLVM IR 上のシンボル名には、デフォルト名前空間を除去したドット区切りの名前（例: `Main.main`、`Geometry.Point.distance`）が用いられるため、デフォルト名前空間を明示的に宣言した場合であっても既存のシンボル名やリンク互換性に影響を与えることはありません。

`tsuzuri new <directory> [--namespace NAME] [--no-agent-files]` コマンドは、空のディレクトリに対して `Tsuzuri.toml`、`Main.tz`、`.gitignore` と、AI エージェント向けの `AGENTS.md`・`llms.txt`（`--no-agent-files` 指定時は生成しない）を自動生成してプロジェクトを初期化します。`tsuzuri guide` は、コンパイラに埋め込んだ AI エージェント向けの英語ガイド（level 0 のカード、`--level 1` の 4 章、`std [MODULE]` の標準ライブラリ索引）を出力します。
生成される `Tsuzuri.toml` には `name`・`version`・`namespace` が定義され、`Main.tz` にも同一の名前空間宣言が自動付与されます。`--namespace` オプションを省略した場合は、ディレクトリ名からパッケージ名および名前空間が自動決定されます。VS Code 拡張機能の新規プロジェクト作成機能もこのコマンドを基盤としています。

#### ローカルパッケージ

プロジェクトルートに `Tsuzuri.toml` を配置することで、ローカルファイルシステム上の別ディレクトリに存在するパッケージ（ローカルパス依存）を追加で読み込むことができます（マニフェストが存在しない単一プロジェクトにおけるファイル探索規則は従来と変わりません）。

```toml
[package]
name = "app"
version = "0.1.0"
namespace = "Acme::App"

[dependencies]
geometry-core = { path = "../geometry-core" }
```

**権限（E15）**: ルートのマニフェストの `[capabilities]` の `allow = [...]` と、依存の項目の `capabilities = [...]`（path・git・registry・`.tzlib` の URL のすべて。`native` のあと）で、パッケージが外の世界に触れる権限を宣言できます。権限は `env`・`ffi`・`fs`・`gpu`・`net`・`process`・`random`・`stdio`・`time` の 9 個です。ルートに `[capabilities]` があるか、ルートの依存の項目のどれかに `capabilities` があるときだけ検査します（なければ解析も走らず、出力は変わらない）。ルートは `allow`（`[capabilities]` がなければ全権限）、依存はすべての入辺の「親の実効の権限 ∩ 項目の `capabilities`（なければ空）」の積です。検査は型検査・特殊化の後の型付き IR で、各パッケージの関数の本体（呼ばれない関数とインスタンス化したジェネリック関数を含む。テストとベンチマークを除く）が直接参照する std の関数と `extern` の関数（`ffi`）を数えます。コンパイラが足す入口の使う権限も数えます: 結果を表示するトップレベルのコード（`unit` でない値で終わるもの）は `stdio`、コマンドライン引数を受け取る `def main :: Array<string> -> i32` は `env`、`extern` で宣言した `main`（入口がホストの関数を呼ぶ）は `ffi` で、その宣言が使用の地点です。std の関数の権限は、本体が参照する私的な組み込み関数（`Os.__read`・`Os.__write` は参照する std のファイルで `fs` か `env`）と std の関数の依存クロージャ、`Gpu.request` などの明示の 5 つから決まります。std が宣言する `extern` の関数（`Blas`・`Lapack` の BLAS・LAPACK のルーチン。NC12）を本体が参照する std の関数は `ffi` を使います（`Blas.matmul`・`Lapack.solve` など 9 個）。std の `extern` の宣言はパッケージの宣言ではないので、`tsuzuri audit` の `extern` の行には出ず、それを呼ぶ std の関数への参照が `ffi` の使用の地点になります。許可の外は `E1036`（`capability_denied`。`check`・`build`・`run`・`test`・`bench` と MCP の `tz_check` がコード生成の前に出す。`doc` と LSP は検査しない）です。実行時のサンドボックスではありません。

`path` には、パッケージのディレクトリのほかに、パッケージを 1 つにまとめたファイル `.tzlib` も書けます（[単一ファイルのパッケージ（`.tzlib`）](#単一ファイルのパッケージtzlib)）。
依存先パッケージにも、`name` と `version` を記述した有効な `Tsuzuri.toml` マニフェストが必須であり、依存関係テーブルのキー名は依存先マニフェストの実際の `name` と完全に一致させる必要があります。項目の先頭に `package = "<name>"` を書いたときは、キーではなく `package` の値が依存先の `name` と一致する必要があり、キーには別の名前を付けられます（[直接依存だけを名指しできる名前解決と版の共存](#直接依存だけを名指しできる名前解決と版の共存)）。`version` には空でない任意のバージョン文字列を指定しますが、ローカルパス依存においてはバージョン解決（セマンティックバージョニングによる自動選択など）には使用されません。
パッケージ名 `name` は小文字の ASCII kebab-case（各構成要素は英字で始まり、全体で最大 255 バイト）で記述します。例えば `geometry-core` のデフォルト名前空間は `GeometryCore` となります。
`[package]` セクションが受理するキーは `name`、`version`、`namespace` の 3 つのみであり、それ以外の未知のキーは `E0002`（`unknown package key; expected name, version, or namespace`）で拒否されます。すべてのパッケージ（ルートおよび path・git・registry 依存）、マニフェストを持たない入力、`script`、`repl`、`fmt`、および標準ライブラリは単一の現行言語仕様で解析されます。バージョン管理と互換性の原則は [安定性と互換性の方針](stability.md) に記載しています。
マニフェスト内の `namespace` キーは任意指定であり、パッケージのデフォルト名前空間を明示したい場合に `Acme::Tools` のように識別子を `::` で結合して指定します（最大 16 階層・255 バイト、先頭要素として `std` および標準ライブラリの予約名を使用することは禁止）。`Acme.Tools` のようにドット `.` で区切った不正な形式は `E1011` エラーとなります。
依存パッケージ内の `Point.tz` は `GeometryCore::Point`（`namespace = "Acme::Tools"` の場合は `Acme::Tools::Point`）となり、依存パッケージの内部コードからであっても完全修飾して安全に参照されます。ルートパッケージには不要なプレフィックスは付与されず、依存パッケージ側に `Main.tz` が存在していてもルートプロジェクトのエントリーポイントとして誤認されることはありません。
正規化されたルートパスが同一であるパッケージは共有され、循環依存、ルートパッケージのモジュールと依存パッケージの名前空間の衝突、予約名前空間の使用、およびシンボリックリンクは `E1011` エラーとして厳格に拒否されます。ルートパッケージのモジュールの衝突（`module_namespace_collision`）は、依存パッケージの名前空間と、ルートのマニフェストが依存に付けた `namespace` の両方について検査されます。名前空間が同じ 2 つのパッケージ、およびマニフェストの名前空間が異なっていてもソースの `namespace` 宣言やディレクトリ配置から作られるモジュールのフルパス（セグメントなし、入れ子の名前空間パスを含む）が衝突する 2 つのパッケージは、パッケージ名か版の互換の範囲が違えば別々のパッケージとして読み込まれ、依存パッケージ側にインスタンスのセグメントが付きます（E33。ルートパッケージにはセグメントを付けません。`[sources]` によるターゲット別の除外に関わらず全ターゲットのソースのヘッダーで判定するため、ターゲットによってセグメントは変わりません）。パッケージ名と互換の範囲がどちらも同じとき、またはどちらかの `version` が `MAJOR.MINOR.PATCH` の形でないときは、区別できないので `E1011`（`ambiguous_package_root`）です。1 つのパッケージの直接依存どうし、または直接依存とそのパッケージ自身の名前空間が同じになる場合は `E1011`（`duplicate_dependency_namespace`）です。
パッケージ依存グラフは最大 1024 パッケージ、依存深度最大 128、プロジェクト全体のソースファイル数最大 4096 件までに制限され、超過時は `E1017` リソース上限エラーとなります。ネストした依存パッケージのルートを親パッケージとして二重に重複走査することはありません。
マニフェストの文法は、上記に示したセクションおよびキーのみを許容する安全な限定的 TOML です。コメント記号 `#`、空行、CRLF 改行、ダブルクォーテーションで囲まれた UTF-8 文字列、ならびにエスケープシーケンス `\"`、`\\`、`\n`、`\r`、`\t` のみをサポートし、未知のキー、不正なエスケープ、あるいは未対応の TOML 構文は `E0002` エラーとなります。マニフェストの診断は原因の行と列を指します。未知のキーと 2 回目のキーはそのキー、形や規則に合わない値はその値、順序の違う節や未知の節はその見出し、足りない記号はそれがあるべき場所、`name` か `version` の欠落は `[package]` の見出し、依存の項目についての診断（パスが見つからない、名前が合わない、取得の誤りなど）はその項目の先頭のキー、名前空間の予約と衝突は `namespace`（なければ `name`）の値、`publish` の版の形と `Tsuzuri.lock` と食い違う版は `version` の値です。`Tsuzuri.lock` の `E2007` も、原因のキーか値（ないキーはそれを持つべきオブジェクト、JSON の構文の誤りはその場所）を指します。
マニフェストファイル、`Tsuzuri.lock`、および依存パッケージのソースコードも、すべてファイル出力保護機構の管理対象となります。外部モジュールを取り込む宣言は `using` のみであり、専用の `import` 宣言は存在しません。ビルドスクリプトの実行機能はありません。

#### git 依存と Tsuzuri.lock

別リポジトリのパッケージは、commit を固定した git 依存 `name = { git = "https://...", rev = "<40 桁の小文字 16 進>" }` として宣言できます（キーはこの順序で 1 行に書きます）。URL は `https://` または `file:///` で始まる 2,048 バイト以下の印字可能 ASCII で、空白・`@`（資格情報）・`?`・`#`・`\` を含められず、`rev` は完全な commit ID に限られます。ブランチ・タグ・短縮形・`http://`・`ssh://` は `E0002` エラーです。
git 依存を取得するのは `tsuzuri fetch <directory>` だけです。PATH の `git`（2.32 以降）を起動し、利用者とシステムの git 設定・hooks・資格情報の問い合わせを無効にした一時的な bare リポジトリへ commit を取得し、`ls-tree` と `cat-file --batch` でルートの `Tsuzuri.toml` と `.tz`／`.tt`／`.tc`（`.` で始まる要素を含まないパス）だけを読み出します。作業木は作らず、ファイルは Tsuzuri 自身がビルドキャッシュの保存先の `packages/git/<sha256>/` へ書き込みます。シンボリックリンク、submodule、危険なパス、大文字小文字だけが異なるパス、UTF-8 でないファイル、ルートのマニフェストの欠如は `E2007`、ソースの上限は `E0003`／`E1017` で拒否されます。
`sha256` はパッケージのルートからの `/` 区切りの相対パスと内容を、パスのバイト順に長さ付きで SHA-256 へ入れた値で、`fetch` はグラフ全体が解決したときだけ、ルートマニフェストの隣に正規形の JSON `Tsuzuri.lock`（`format` 1、パッケージ名順の `name`・`git`・`rev`・`sha256`）を書きます。内容が同じなら書き換えず、既存の項目と同じ名前・URL・rev で内容のハッシュが異なれば `E2007` で停止して lockfile を保持します。
`check`／`build`／`run`／`test`／`doc`／`lsp` は `git` もネットワークも使わず、`Tsuzuri.lock` とストアだけから git 依存を読み、読み込んだ内容のハッシュを毎回照合します。lockfile の欠落・古い項目・形式違反、ストアにない依存、ハッシュの不一致は `E2007` です。git のパッケージは path 依存（`E1011`）と `[native]`（`E2000`）を持てず、`https://` から取得したパッケージは `file:///` の依存を持てません（`E2007`）。一つのパッケージ名はグラフ全体で一つの取得元（パス、git の一つの URL と rev、`.tzlib` の一つの URL と `sha256`、または registry）を指し、異なる取得元の要求は `E1011` です。ルートのパッケージが `.tzlib` で名指ししたパッケージへの版の要求だけは、その `.tzlib` に解決されます（[複数の `.tzlib` が要求する版の統合](#複数の-tzlib-が要求する版の統合)）。

#### registry 依存と版の解決

`name = { version = "MAJOR.MINOR.PATCH" }` は registry の版の要求です（10 進・先頭の 0 なし。範囲演算子と pre-release は `E0002`）。要求はその版以上で互換の範囲（1.0.0 以降は同じ `MAJOR`、それより前は同じ `0.MINOR`）の版を受け入れます。
registry はルートマニフェストの `[registry]`（`index = "<git URL>"`、省略可能な `rev = "<40 桁>"`）が指す git リポジトリで、`index/<name>.json` に各版の `version`・`git`・`rev`・`sha256`・`dependencies`（版の要求）を持ちます。`.tzlib` として公開した版は、`git`・`rev` の代わりに `tzlib`（ファイルの URL）を持ちます（[URL と registry で配布する `.tzlib`](#url-と-registry-で配布する-tzlib)）。Tsuzuri は公開の registry を運営せず、index は利用者や組織が置きます。依存パッケージの `[registry]` は読みません。
`tsuzuri fetch` は index を git で取得し、グラフのマニフェストの要求から index の依存をたどる最小版選択（選ばれなかった版の要求も含めてたどり、各パッケージの互換の範囲ごとに要求の最小版のうち最新のものを選ぶ。Go の MVS と同じ）で版を決めます。選ぶ版は要求された版のいずれかで、index にない版は `E2007` です。同じパッケージ名への要求でも、互換の範囲が違うもの（`1.x` と `2.x`、`0.1.x` と `0.2.x`）は別々のパッケージとして扱われ、範囲ごとに 1 つの版が選ばれます（[直接依存だけを名指しできる名前解決と版の共存](#直接依存だけを名指しできる名前解決と版の共存)）。選んだ版からたどれるパッケージだけを git 依存と同じ方法で取得し、内容の SHA-256 と取得したマニフェストの名前・版・依存が index の項目と一致することを検査し（不一致は `E2007`）、`Tsuzuri.lock` を `format` 2（registry のパッケージに `version` を追加）で書きます。git 依存だけの lockfile は `format` 1 のままで、両方を読めます。1 つのパッケージ名に複数の版があるときは `format` 3 で、同じ `name` の項目を版の順に並べます（`format` 1・2 で同じ `name` が 2 回現れる lockfile と、`format` 3 で互換の範囲が同じ版が 2 つある lockfile は `E2007`）。`Tsuzuri.lock` の同じ版の `sha256` と index が食い違えば `E2007` で停止します。
ビルドは index を読まず、`Tsuzuri.lock` の版が要求を満たすことと内容のハッシュを照合します。registry のパッケージは版の要求だけを依存に持て（`E1011`）、`[native]` を持てません（`E2000`）。
`tsuzuri publish <directory> --git <URL> --rev <commit>` は、パッケージを検査し、公開の条件（`MAJOR.MINOR.PATCH` の版、版の要求だけの依存、`[native]` なし）を確かめ、その commit の内容とディレクトリの内容のハッシュが一致することを確かめてから、`index/<name>.json` の `versions` に足す項目を出力します。index への反映は index リポジトリへの commit で、公開 API の互換性の検査は `publish` に含まれません。公開の前に、前の版のチェックアウトと現在のパッケージを `tsuzuri api-diff` で比べます（`[sources]` や `@cfg` を使うパッケージは既定ですべてのターゲットを比べます。[公開 API の差分（api-diff）](#公開-api-の差分api-diff)）。`.tzlib` として公開する版の項目は、`tsuzuri publish <directory|pkg.tzlib> --tzlib-url <URL>` が出力します（[URL と registry で配布する `.tzlib`](#url-と-registry-で配布する-tzlib)）。

#### 単一ファイルのパッケージ（`.tzlib`）

`tsuzuri build <directory> --emit tzlib [-o <name>.tzlib]` は、パッケージを 1 つのファイル `.tzlib` に書き出します（E28）。`.tzlib` に入るのは、そのパッケージ自身の `Tsuzuri.toml` と `.tz`／`.tt`／`.tc` のソースだけです。依存パッケージの中身は入らず、依存は `Tsuzuri.toml` の `[dependencies]` の項目として残ります。ソースをそのまま持つので、ジェネリクス、型クラス（`.tt`）、ビルダー（`.tc`）、`const def`、所有権の検査、`[capabilities]` は、パッケージのディレクトリを依存にした場合と同じに働き、生成される LLVM IR も同じです。

書き出す前に、`test` と同じ読み込み（`Main.tz` は要らず、全モジュールと依存を読む）でパッケージ全体が検査されます。型・所有権・権限の誤りが 1 つでもあれば `.tzlib` は書かれません。警告は表示され、`--deny-warnings` を付けると警告でも書かれません。入力がファイルのときは、そのファイルのあるディレクトリのパッケージが対象です。

- **出力先**: `-o` を省くと、パッケージのディレクトリの `<[package] の name>.tzlib` に書かれます。`-o` のパスは `.tzlib` で終わる必要があり（大文字・小文字は区別されません）、ほかの名前は `E2000`（`output_extension_invalid`）です。出力は一時ファイルに書いてから rename で置かれます。ディレクトリ、シンボリックリンク、プロジェクトのソースとマニフェストは置き換えられません（`E2003`）。
- **入るファイル**: `Tsuzuri.toml` と、モジュールの探索が見つけるソースです。`.` で始まる要素のあるパス、知識グラフのディレクトリ、依存パッケージのディレクトリ、`Tsuzuri.lock`、ほかの拡張子のファイルは入りません。
- **改行**: `\r\n` は `\n` に直してから格納されます。同じパッケージからは、どのホストでも 1 バイトも違わない `.tzlib` ができます。`\n` が続かない `\r` を含むファイルは `E2007`（`tzlib_invalid`）です。
- **書き出せないパッケージ**: `Tsuzuri.toml` のないディレクトリやファイルは `E2000`（`project_manifest_missing`）です。`[native]` を持つパッケージは `E2000`（`native_link_setting_not_allowed`）です（`[native]` のパスは書き出したマシンのものだからです。`extern` の `@link("...")` はソースの一部なので入ります）。ディレクトリを指す path 依存は `E1011`（`dependency_kind_not_allowed`、メッセージは `a .tzlib package cannot declare directory path dependencies`）、git 依存も `E1011`（`dependency_kind_not_allowed`）です。ASCII の大文字・小文字だけが違うパスを持つパッケージと、path 依存のパスに `\` か `:` を含むパッケージは `E2007`（`tzlib_invalid`）です（`\` を区切りに、`:` をドライブ名に読むのは Windows だけで、ホストによって指すファイルが変わるためです）。
- **使えないオプション**: `.tzlib` はどのターゲットのビルドも読むソースなので、コード生成のオプションは `E2000` です。`--target`、`-O0`〜`-O3`、`-Os`、`-Oz`、`--cpu`、`--backend`、`--lto`、`-g`、`--debug-output`、`--debug-map`、`--strip`、`--trap-info`、`--trap-mode`、`--overflow-report`、`--allocator`、`--freestanding`、`--subsystem`、`--cet-compat`、`--cf-guard`、`--wasm-feature`、`--wasm-host`、`--wasm-max-memory`、`--wasm-stack-size`、`--wasm-opt`、`--emit-relocs`、`--profile-generate`、`--profile-use`、`--bolt-use`、リンク入力（`--link`、`-l`、`-L`、`--framework`、`-F`、`--rpath`）が当たります。`--deny-warnings`、`--warn`、`--json`、`--no-cache`、`--no-server`、`--kg`、`--no-kg`、`--kg-dir` は使えます。

**ファイル形式（format 1）**: 整数はすべてリトルエンディアンで、パディングはありません。

| オフセット | バイト数 | 内容 |
| --- | --- | --- |
| 0 | 8 | マジック `TZLIB\0\0\x01` |
| 8 | 4 | `format_version`（`u32`。値は 1） |
| 12 | 32 | `content_sha256`。格納したファイルの内容のハッシュ（`Tsuzuri.lock` の `sha256` と同じ計算）の 32 バイト |
| 44 | 4 | `entry_count`（`u32`。2〜4097。`Tsuzuri.toml` 1 件とソース 1〜4096 件） |
| 48 | 可変 | 目次。ファイルごとに `path_len`（`u32`。1〜1024）、パス（UTF-8 の `/` 区切りの相対パス）、`offset`（`u64`。本文の先頭からのバイト位置）、`length`（`u64`）。パスのバイト順で厳密に昇順 |
| 目次の直後 | 可変 | 本文。目次の順に、間を空けずに並べた UTF-8 のテキスト |
| 末尾の 32 バイト | 32 | `archive_sha256`。それより前の全バイトの SHA-256 |

上限は、ファイル全体が 64 MiB、`Tsuzuri.toml` が 1 MiB、各ソースが 4 MiB（ソースファイルの上限と同じ）、ソースが 4,096 件、パスが 1,024 バイトかつ 16 要素、ディレクトリが 1,023 個です。超えると `E1017`（`tzlib_too_large`）です。

**読み込み時の検証**: `.tzlib` を読むコマンドは、次の順に確かめてからファイルを使います。

1. 長さ（80 バイト以上、64 MiB 以下）。
2. マジックと `format_version`。
3. `archive_sha256`。
4. 目次。項目数、パスの長さと UTF-8、昇順、`offset` が前のファイルの終わりと同じであること、本文の長さと合うことを確かめます。`offset + length` はオーバーフローを検査して足します。
5. ファイルの規則。`Tsuzuri.toml` がちょうど 1 件あり、マニフェストとして読めて、path 依存のパスが `\` と `:` を含まないこと。ほかのファイルが `.tz`／`.tt`／`.tc` のモジュールのパスであること（各ディレクトリ名と、拡張子を除いたファイル名が識別子で、ファイル名は ASCII の大文字で始まる。`..`、`.` で始まる要素、`\`、`:`、空白、記号を含むパスと、小文字や数字で始まるファイル名は当たりません）。ASCII の大文字・小文字だけが違うパスやディレクトリ名がないこと。本文が UTF-8 で `\r` を含まないこと。上の上限を超えないこと。
6. ファイルから計算し直した `content_sha256`。

形式の誤りは `E2007`（`tzlib_invalid`）、ハッシュの不一致は `E2007`（`tzlib_checksum_mismatch`）、上限の超過は `E1017`（`tzlib_too_large`）です。診断は、そのファイルを指す依存の項目（入力として渡したときはそのファイル）を指します。

**依存としての `.tzlib`**: path 依存のパスが、拡張子 `.tzlib`（大文字・小文字は区別されません）の通常ファイルを指すとき、そのファイルがパッケージとして読み込まれます。新しいキーはありません。

```toml
[dependencies]
geometry-core = { path = "vendor/geometry-core-0.2.0.tzlib", capabilities = [] }
```

- 依存のキーと `.tzlib` の中の `[package]` の `name` の一致、循環、名前空間の重複、`capabilities` の積、`trusted = true`、一つの名前に一つの取得元の規則は、ディレクトリの path 依存と同じです。パスの途中の要素は実在のディレクトリでなければならず、`.tzlib` へのシンボリックリンクは `E1011`（`symlink_not_followed`）です。`.tzlib` で終わる名前のディレクトリは、パッケージのディレクトリとして読まれます。
- `.tzlib` のマニフェストに書ける依存は、registry の版の要求、ほかの `.tzlib` を指す path 依存、`.tzlib` の URL 依存（`tzlib = "<URL>"`）です。`.tzlib` を指す path は、その `.tzlib` のあるディレクトリからの相対パスです（`vendor/a.tzlib` の `b = { path = "b.tzlib" }` は `vendor/b.tzlib` です）。ディレクトリを指す path 依存と git 依存は `E1011`（`dependency_kind_not_allowed`）、`[native]` は `E2000`（`native_link_setting_not_allowed`）で、診断はその `.tzlib` を指す依存の項目に出ます。`.tzlib` で終わらない path は、指す先があるかどうかを調べずに `E1011` になります。版の要求は、利用側のプロジェクトの `tsuzuri fetch` と `Tsuzuri.lock` で解決されます。
- 検証を通ったファイルは、ビルドキャッシュの保存先の `packages/tzlib/<content_sha256 の 16 進>/` に展開されます。マニフェストとソースの内容は検証した `.tzlib` から読まれ、展開先はそのソースのパスになります。エディターの定義ジャンプと `-g` のデバッグ情報は、この実ファイルを指します。すでにある展開先は、内容のハッシュが一致すれば再利用され、一致しなければ `.tzlib` の内容で置き換えられます。内容を展開先から読まないので、ほかのプロセスが展開先を置き換えている間も読み込みは失敗しません。
- キャッシュの保存先がないとき（`TSUZURI_CACHE_DIR=`）、保存先に書けないとき、`build`・`run`（`watch build` を含む）に `--no-cache` を付けたときは、展開されません。ビルドは成功し、生成される IR は同じです。このときソースのパスは `vendor/geometry-core-0.2.0.tzlib/Shapes/Area.tz` のように `.tzlib` のパスの下の名前になり、実ファイルはありません。
- 内容が同じ `.tzlib` は、置き場所やファイル名が違っても 1 つのパッケージです。展開されるかどうかで、プロジェクトが読み込めるかどうかは変わりません。ただし、その `.tzlib` の path 依存が、ファイルごとのディレクトリから違うパッケージ（同じファイルでも、内容が同じファイルでもないもの）を指すときは、1 つのパッケージにできないので `E1011`（`conflicting_dependency_source`）です。メッセージは 2 つのファイルと、その依存のキーを示します。path 依存は、どちらのファイルについても依存の走査と同じ規則で解決されるので、シンボリックリンクを通る path は、2 つ目のファイルでも `E1011`（`symlink_not_followed`）です。
- `.tzlib` を依存にしたプロジェクトの出力は、その `.tzlib` を置き換えられません（`E2003`）。内容が同じ `.tzlib` を複数の場所で名指ししたときは、そのどのファイルも、それぞれのファイルの path 依存の `.tzlib` も置き換えられません。`tsuzuri doc` の出力先のディレクトリが、入力または依存の `.tzlib` を含むときも `E2003`（`doc_output_contains_sources`）です。`tsuzuri kg build`・`tsuzuri kg clean` の知識グラフのディレクトリが依存の `.tzlib` を含むときは `E2009`（`kg_not_ours`）、`--emit app` が置き換える `.app` が含むときは `E2003`（`output_overwrites_input`）です。
- path 依存の `.tzlib` は `Tsuzuri.lock` に記録されません。コマンドのたびにファイルが読まれ、検証されます。`tsuzuri watch` は `.tzlib` の差し替えを監視しません。

**入力としての `.tzlib`**: `tsuzuri check <pkg.tzlib>`、`tsuzuri doc <pkg.tzlib> -o <outdir>`、`tsuzuri audit <pkg.tzlib>`、`tsuzuri api-diff <old> <new>`（ディレクトリと混ぜられます）は、`.tzlib` をルートのパッケージとして読みます。入力の `.tzlib` は展開されず、`.tzlib` の隣にも何も書かれません（`check` は知識グラフを書きません）。`.tzlib` が持つ `.tzlib` の path 依存は、上の規則で読み込まれ、展開されます。版の要求か URL 依存を持つ `.tzlib` を入力にしたとき、依存を読むコマンド（`check`、`doc`、`audit`、`api-diff --effective`、`publish`）は、その `.tzlib` と同じディレクトリの `Tsuzuri.lock` を使います。`--emit tzlib` の既定の出力先はパッケージのディレクトリなので、そこにはパッケージの `tsuzuri fetch` が書いた lockfile があります。単体の `.tzlib` には `tsuzuri fetch <pkg.tzlib>` で同じディレクトリに `Tsuzuri.lock` を書けます（GA40。同じディレクトリに `Tsuzuri.toml` があるとき、またはほかの `.tzlib` がありそのどれかが lockfile を要するときは `E2000` で拒否し、何も書きません）。同じディレクトリに `Tsuzuri.lock` がなければ `E2007`（`lockfile_missing`）です。`build`・`run`・`test`・`bench` に `.tzlib` を渡すと `E2000`（`input_extension_invalid`。`check`・`doc`・`api-diff`・`audit`・`publish` を案内します）、`.tzlib` へのシンボリックリンクを渡すと `E1011`（`symlink_not_followed`）です。

#### URL と registry で配布する `.tzlib`

`.tzlib` は、git リポジトリなしで、ファイルの URL から取得できます（E29）。URL で直接名指しする方法と、registry の版として公開する方法があります。どちらも、取得するのは `tsuzuri fetch` だけです。

**URL 依存**: 依存の項目に、`.tzlib` の URL と、その内容のハッシュを書きます（キーはこの順序で 1 行に書きます。後ろに `trusted`・`capabilities` を付けられます）。

```toml
[dependencies]
geometry-core = { tzlib = "https://example.org/releases/geometry-core-1.2.0.tzlib", sha256 = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef", capabilities = [] }
```

- `tzlib` の URL の規則は git 依存の URL と同じで（`https://` か `file:///` で始まる 2,048 バイト以下の印字可能 ASCII。空白・`@`・`?`・`#`・`\` は不可）、パスの最後の要素が `.tzlib` で終わる名前でなければなりません（大文字・小文字は区別されません。`https://example.tzlib` のようにホストだけの URL は、パスがないので不可）。
- `sha256` は 64 桁の小文字 16 進で、`.tzlib` の `content_sha256`（`Tsuzuri.lock` の `sha256` と同じ計算。`tsuzuri publish --tzlib-url` が出力する値）です。
- 形の誤り、URL の規則の違反、`sha256` の形の誤りは `E0002`（`invalid_tzlib_dependency`）です。
- 依存のキーと `.tzlib` の中の `name` の一致、循環、名前空間の重複、`capabilities` の積、`trusted = true` の規則は、ほかの依存と同じです。
- URL で名指しした `.tzlib` のマニフェストに書ける依存は、registry の版の要求と `.tzlib` の URL 依存です。path 依存と git 依存は `E1011`（`dependency_kind_not_allowed`）、`[native]` は `E2000` で、診断はその `.tzlib` を名指しした項目に出ます。`https://` から取得した `.tzlib` は `file:///` の依存を持てません（`E2007` `file_url_after_https`）。

**取得（`tsuzuri fetch`）**: パッケージストアに同じ `sha256` の内容がすでにあれば、何も取得されません。なければ、次の順に進みます。

1. `file:///` の URL は、そのパスの通常ファイルが読まれます（`%XX` はデコードされます。シンボリックリンクとディレクトリは不可）。Windows では、`file:///C:/dist/name.tzlib` のように、デコードした後のパスがドライブ（`C:/` か `C:\`）で始まる URL だけを受け付けます。ドライブのないパスは作業ディレクトリからの相対パスになり、`//host/share` で始まるパスはネットワークの共有を開くので、どちらも `E2007`（`tzlib_download_failed`）です。`https://` の URL は、curl が一時ディレクトリへダウンロードします。
2. 読んだファイルが、[読み込み時の検証](#単一ファイルのパッケージtzlib)と同じ手順で `.tzlib` として検証されます（64 MiB の上限、形式、`archive_sha256`、`content_sha256`）。
3. `content_sha256` が、項目の `sha256`（registry の版では index の `sha256`）と比べられます。
4. 一致したときだけ、内容がビルドキャッシュの保存先の `packages/tzlib/<sha256>/` に展開されます。検証を通らなかったファイルは、ストアに残りません。

curl は、環境変数 `TSUZURI_CURL` のプログラムです。未設定のときは、Windows では `%SystemRoot%\System32\curl.exe`（なければ PATH の `curl`）、ほかのホストでは PATH の `curl` です。引数は `--globoff --proto =https --fail --silent --show-error --location --max-redirs 5 --connect-timeout 30 --speed-limit 1 --speed-time 60 --max-filesize 67108864 -o - <URL>` です。`--globoff` を付けるので、URL の `[`・`]`・`{`・`}` は curl のパターンとして展開されず、書いたとおりの 1 つの URL だけが取得されます。`https` 以外へのリダイレクトには従いません。接続が 30 秒を超えたとき、または 60 秒間 1 B/s 未満で停滞したときは curl が中断し、`E2007`（`tzlib_download_failed`）になります（遅くても進んでいる取得を止めないため、全体の `--max-time` は付けません）。git の `https://` の取得にも `-c http.lowSpeedLimit=1 -c http.lowSpeedTime=60` を渡します。

取得のバイト列は curl の標準出力から 64 MiB と 1 バイトまで一時ファイルへ書き込み、超えた時点で curl を終了して一時ファイルを削除し、`E1017`（`tzlib_too_large`）を返します。このため、curl の版やサーバーの `Content-Length` の有無に依存せず、一時ファイルが 64 MiB と 1 バイトを超えることはありません（`--max-filesize` は `Content-Length` のある応答を curl 側で先に止めるために残しています）。

取得できない（ファイルがない、通常ファイルでない、読む権限がない、curl が起動しない、curl が失敗した）ときは `E2007`（`tzlib_download_failed`）、`.tzlib` として読めないときは `E2007`（`tzlib_invalid`・`tzlib_checksum_mismatch`）か `E1017`（`tzlib_too_large`）、内容のハッシュが項目の `sha256` と違うときは `E2007`（`tzlib_checksum_mismatch`。registry の版では `registry_checksum_mismatch`）です。

**`Tsuzuri.lock` の `format` 3**: `.tzlib` の項目が 1 件でもある lockfile は `format` 3 で書かれます。`.tzlib` の項目は、`git`・`rev` の代わりに `tzlib`（URL）を持ちます。

```json
{
  "format": 3,
  "packages": [
    {
      "name": "geometry-core",
      "tzlib": "https://example.org/releases/geometry-core-1.2.0.tzlib",
      "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
    }
  ]
}
```

registry の版として取得した `.tzlib` の項目には、`name` の次に `version` が入ります。git の項目の形は変わりません。`.tzlib` の項目がない lockfile は、これまでどおり `format` 1（git 依存だけ）か `format` 2（registry のパッケージあり）で、1 バイトも変わりません。コンパイラは 3 つの形式をすべて読みます。`format` 1・2 の lockfile に `tzlib` のキーがあると `E2007`（`invalid_lockfile`）です。

`check`／`build`／`run`／`test`／`doc`／`lsp` は curl もネットワークも使いません。`Tsuzuri.lock` の項目（URL 依存は URL と `sha256` が一致する項目、registry の版は要求を満たす版の項目）からストアの `packages/tzlib/<sha256>/` を読み、読み込んだ内容のハッシュを毎回照合します。項目がない、ストアにない、内容が違うときは、git 依存と同じ `E2007` です。パッケージストアがないとき（`TSUZURI_CACHE_DIR=`）は、git 依存と同じく読み込めません。

**registry の版としての `.tzlib`**: `index/<name>.json` の `versions` の項目は、`git`・`rev` の代わりに `tzlib` を持てます。

```json
{
  "version": "1.2.0",
  "tzlib": "https://example.org/releases/geometry-core-1.2.0.tzlib",
  "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
  "dependencies": {
    "common": "1.1.0"
  }
}
```

1 つの項目に `tzlib` と `git`・`rev` の両方がある、またはどちらもないと、`E2007`（`registry_index_invalid`）です。`dependencies` の値は、1 つの版なら文字列（`"1.1.0"`）、同じパッケージの異なる互換の範囲の版を 2 つ以上要求する場合は昇順の配列（`["1.0.0", "2.0.0"]`）です（E34）。配列の要素数が 2 未満、昇順でない、同じ互換の範囲の版を含む、または版文字列でない場合は `E2007`（`registry_index_invalid`）です。なお、配列形式の項目を含む `index/<name>.json` は、E34 より前のコンパイラではファイル全体を読み込めません（同じパッケージのほかの版も古いコンパイラからは取得できません）。版の選び方（最小版選択）、マニフェストの名前・版・依存が index の項目と一致することの検査、registry のパッケージが版の要求だけを依存に持てることは、git の項目と同じです。`https://` から取得した index は、`file:///` の `.tzlib` を指せません（`E2007`）。

**公開（`tsuzuri publish --tzlib-url`）**: `tsuzuri publish <directory|pkg.tzlib> --tzlib-url <URL> [--tzlib <built.tzlib>] [--json]` は、上の形の項目を標準出力に出します。index への反映は、git の項目と同じく index リポジトリへの commit です。

- 入力はパッケージのディレクトリか、その `.tzlib` です。どちらも `test` と同じ読み込みで型検査され、公開の条件（`MAJOR.MINOR.PATCH` の版、版の要求だけの依存、`[native]` なし）が確かめられます。
- `sha256` は、そのパッケージから `tsuzuri build --emit tzlib` が書く `.tzlib` の `content_sha256` です。
- 入力がディレクトリのとき、`--tzlib <built.tzlib>` を付けると、そのファイルの `content_sha256` がディレクトリの内容と一致することが確かめられます。一致しなければ `E2007`（`published_package_mismatch`）です。
- `--tzlib-url` の URL の規則は URL 依存と同じで、違反は `E2000`（`invalid_publish_tzlib_url`）です。`--git`・`--rev` との併用は `E2000`（`option_conflict`）です。
- `publish` は URL のファイルを取得しません。出力した `sha256` と同じ内容の `.tzlib` を、その URL に置きます。

#### 複数の `.tzlib` が要求する版の統合

複数の `.tzlib` が同じパッケージの違う版を要求しても、互換の範囲（1.0.0 以降は同じ `MAJOR`、それより前は同じ `0.MINOR`）の中なら、グラフ全体で 1 つの版にまとまります（E29）。

**registry がある場合**: `.tzlib` のマニフェストの版の要求は、path 依存・URL 依存・registry の版のどれで読み込まれた `.tzlib` のものでも、プロジェクトのほかの要求と一緒に最小版選択にかけられます。`lib-a` が `common = { version = "1.1.0" }` を、`lib-b` が `common = { version = "1.3.0" }` を要求すると、`common` は 1.3.0 の 1 つだけが取得され、両方がそれを使います。index に 1.4.0 があっても選ばれません。

**registry がない場合（ベンダリング）**: ルートのパッケージが、あるパッケージを `.tzlib`（path 依存か URL 依存）で名指ししているとき、そのパッケージ名への版の要求は、グラフのどのパッケージが書いたものでも、その `.tzlib` に解決されます。`[registry]` も `Tsuzuri.lock` も要りません。

```toml
[dependencies]
common = { path = "vendor/common-1.3.0.tzlib" }
lib-a = { path = "vendor/lib-a.tzlib" }
lib-b = { path = "vendor/lib-b.tzlib" }
```

- 名指しした `.tzlib` の `[package]` の `version` が、すべての要求を満たす（要求の版以上で、互換の範囲が同じ）必要があります。満たさない要求が 1 つでもあると `E1011`（`incompatible_dependency_versions`）で、メッセージは要求の版・要求したパッケージ・名指しした `.tzlib` の版を示し、診断はルートのマニフェストのその項目を指します。ルートのパッケージ自身が書いた版の要求も、キーの順序によらず、名指しした `.tzlib` に解決されます。
- 互換の範囲が違う版の要求には、範囲ごとに 1 つの `.tzlib` を名指しします。2 つ目からは `package` でパッケージ名を書き、キーを変えます（例: `common-v2 = { package = "common", path = "vendor/common-2.0.0.tzlib", namespace = "Acme::CommonV2" }`）。名指しした `.tzlib` のどれとも互換の範囲が合わない要求は、上と同じ `E1011` です。
- この規則が働くのは、ルートのパッケージの `[dependencies]` の項目だけです。依存パッケージが `.tzlib` で名指ししたパッケージに、別のパッケージが版を要求すると、これまでどおりエラーです。`tsuzuri fetch` は「一つの名前に一つの取得元」の規則の `E1011`（`conflicting_dependency_source`）を報告します。ほかのコマンドは、パッケージを名前の順に読み、版の要求を先に読むとそれを registry の要求として解決しようとするので、`Tsuzuri.lock` に項目がなければ `E2007`（`lockfile_missing` など）を報告し、`.tzlib` の項目を先に読むと同じ `E1011` を報告します。
- ディレクトリを指す path 依存と git 依存は、版の要求の代わりになりません（`E1011`）。
- registry と併用すると、`tsuzuri fetch` は、名指しされたパッケージ名を index に問い合わせません。

互換の範囲が違う版（`1.x` と `2.x`）の要求は、1 つにまとまりません。範囲ごとに別のパッケージとして読み込まれ、同じビルドの中で共存します（次の節）。

#### 直接依存だけを名指しできる名前解決と版の共存

**名指しできる範囲（E30）**: パッケージのコードが名前で参照できるのは、そのパッケージ自身のモジュール、そのパッケージの `Tsuzuri.toml` の `[dependencies]` に書いたパッケージ（直接依存）のモジュール、標準ライブラリの 3 つだけです。名前空間のパス、`using`、モジュール名を付けない型名・union のケース名・型クラス名・アクティブパターン名・ビルダーの別名のすべてに、この範囲が適用されます。

- **以前との違い**: 依存パッケージがさらに依存しているパッケージ（間接依存）と、自分に依存しているパッケージ（ルートパッケージなど）のモジュールは、名前で参照できなくなりました。参照すると、`E1002`・`E1004`（`using` は `E1011`）になり、範囲の外の名前は候補と修正案から除かれます。書いた名前が範囲の外のパッケージで解決できるときは、`help` にそのパッケージ名と `[dependencies]` に足す案内を出します（E36）。間接依存の名前を書くパッケージは、そのパッケージを自分の `[dependencies]` に足します。
- 自分に依存しているパッケージは、`[dependencies]` に足すと依存が循環する（`E1011`）ので、名指しする方法がありません。依存パッケージからそのパッケージのコードを呼ぶには、依存パッケージが型クラスを宣言し、依存しているパッケージがそのインスタンスを書きます。
- 値は、名指しできないパッケージの型でも受け渡せます。`lib-a` の関数が `common` の型の値を返すとき、`common` を `[dependencies]` に書いていないアプリケーションは、その値を変数に束縛し、`lib-a` の別の関数に渡せます。型注釈に `common` の型名を書くときだけ、`common` を `[dependencies]` に足します。
- マニフェストのないプログラム（単一のフォルダー）は、これまでどおりすべてのモジュールを参照できます。

**版の共存**: 名前空間が同じでも、パッケージ名か版の互換の範囲が違うパッケージは、別々のパッケージとして同じビルドに読み込まれます。`lib-a` が `common 1.2.0` を、`lib-b` が `common 2.0.0` を要求すると、`lib-a` のコードの `Acme::Common::Token` は 1.2.0 の型、`lib-b` のコードの `Acme::Common::Token` は 2.0.0 の型になります。

- 2 つの型は別の型で、相互に変換されません。片方の値をもう片方の型の位置に渡すと `E1003` で、型名のあとにパッケージ名と版が付きます（`expected Acme::Common::Token (package common 2.0.0), found Acme::Common::Token (package common 1.2.0)`）。パッケージ名と版が付くのは、名前空間を別のパッケージと共有しているパッケージの型だけです。
- 互換の範囲が同じ要求（`1.1.0` と `1.3.0`）は、これまでどおり 1 つの版にまとまり、同じ型になります。
- 型・関数・型クラスのインスタンスはパッケージごとに別のシンボルになり、リンクで衝突しません。名前空間を共有するパッケージがないプロジェクトでは、シンボル名も生成される LLVM IR も以前と同じです。

**`package` と `namespace`**: 依存の項目には、取得元（`path`・`git`・`version`・`tzlib`）の前に `package = "<パッケージ名>"` を、取得元のあと（`capabilities` より前）に `namespace = "<名前空間>"` を書けます。

```toml
[dependencies]
common-v1 = { package = "common", version = "1.2.0", namespace = "Acme::CommonV1" }
common-v2 = { package = "common", version = "2.0.0", namespace = "Acme::CommonV2" }
```

- `package` は依存先のパッケージ名です。省略するとキーがパッケージ名になります。1 つのマニフェストで同じパッケージの 2 つの版を使うときに、キーを分けるために書きます。
- `namespace` は、このパッケージのコードがその依存を書くときの名前空間です。依存先の既定の名前空間（`Acme::Common`）とその下の名前空間が、指定した名前空間（`Acme::CommonV1`）に置き換わります。依存先のファイルが `namespace` 宣言で既定の名前空間の外に置いたモジュールは、置き換わりません。形式は `[package]` の `namespace` と同じで、合わない値は `E1011`（`invalid_package_namespace`）です。
- 1 つのパッケージの直接依存の名前空間は、互いに違い、そのパッケージ自身の名前空間とも違う必要があります。同じになると `E1011`（`duplicate_dependency_namespace`。`direct dependencies 'common-v1' and 'common-v2' both use namespace 'Acme::Common'; add namespace = "..." to one entry`）で、片方に `namespace` を書いて解消します。別々のパッケージが、それぞれ同じ名前空間の依存を持つことは衝突になりません。
- 診断やドキュメントに出るモジュール名は、`namespace` で置き換えた名前ではなく、依存先が宣言した名前です。名前空間を別のパッケージと共有しているパッケージの型と型クラスには、パッケージ名と版が付きます（`no instance for Acme.Common.Shape.Shape<i32> (package common 1.2.0)`）。ただし、無修飾の名前が 2 つの版の宣言に当たって曖昧になったときの案内は、そのパッケージが書ける名前、つまり `namespace` で置き換えた名前を示します（`qualify it as Acme::CommonV1::Value.Token or Acme::CommonV2::Value.Token`）。`tsuzuri api-diff --effective` は、依存パッケージの型を、そのパッケージと版の互換の範囲で区別して比べます。公開関数の引数を `ref C1::Value.Token` から `ref C2::Value.Token` に変えると breaking で、使わない 2 つ目の版を `[dependencies]` に足すことや、同じ互換の範囲の新しい版（1.2.0 から 1.3.0）への更新は変更になりません。公開した型の依存パッケージを互換の範囲が違う版に変えると、型の名前が同じでもルートの利用者には別の型になるので、変更（breaking）として報告されます。報告には宣言がソースの形のまま出ます。
- `package` の値が依存先のパッケージ名と違うと `E1011`（`dependency_name_mismatch`。`package = "comon" must match the dependency package name 'common'`）です。
- `tsuzuri publish` が出力する index の項目の `dependencies` には、キーではなく `package` のパッケージ名が入ります（`common-v1 = { package = "common", version = "1.2.0", namespace = "CommonV1" }` は `"common": "1.2.0"`）。同じパッケージの異なる互換の範囲を要求する 2 つ以上の項目は、昇順の配列にまとまります（`"common": ["1.2.0", "2.0.0"]`。E34。配列形式の項目を含む `index/<name>.json` は、E34 より前のコンパイラでは読めません）。同じ互換の範囲の版を 2 回要求するパッケージは公開できず、`publish` は `E1011`（`incompatible_dependency_versions`）で拒否して項目を出力しません。

**依存パッケージの `export def`（以前との違い）**: ホストへ公開される C／WASM のシンボル `tz_<name>` になるのは、ルートパッケージの `export def` だけです。依存パッケージの `export def` は、そのパッケージの公開関数として呼べますが、シンボルは出力されず、ヘッダーとバインディングにも現れません。同じ名前の `export def` を持つ 2 つの依存パッケージ（同じパッケージの 2 つの版を含む）を、同じビルドに入れられます。ホストへ公開する関数は、ルートパッケージに `export def` として書きます。

**依存パッケージのインスタンス（以前との違い）**: 依存パッケージが宣言する `instance` は、型クラスの種類によらず、そのパッケージが型クラスを宣言しているか、ディスパッチ位置（型引数が 1 つの型クラスではその型）の頭の型を宣言している必要があります。どちらでもないインスタンスは `E1016`（`orphan_instance`）です。標準ライブラリの型クラスを、標準ライブラリの型やほかのパッケージの型に対して実装する依存パッケージが、これに当たります。2 つのパッケージ（同じパッケージの 2 つの版を含む）が同じインスタンスを宣言することがなくなります。`build --emit tzlib`・`publish`（`--git` と `--tzlib-url` の両方）、および `.tzlib` を入力とする `check`・`audit` でも、ルートパッケージに対して同じ規則を適用します（違反時は `--emit tzlib` もファイルを書き出しません。E35）。一方、ディレクトリを入力とする `check`・`test`・`doc`・`build`・`run` とマニフェストのないプログラムは、ルートパッケージの規則が以前と同じです。`dyn` 型を書いたモジュールにコンパイラが生成するインスタンス（`Display<dyn Display>` など）は、パッケージの宣言ではないので、この規則の対象になりません。

#### ターゲット別のソース（`[sources]`）

`Tsuzuri.toml` の `[sources]` に、パッケージのソースを置くディレクトリと、そのディレクトリを使うターゲットを書けます（E31）。macOS・Windows・Linux の実装をディレクトリで分けたパッケージを、1 つのパッケージ（1 つの `.tzlib`）のまま配布できます。`[sources]` は `[package]` のあとに 1 回だけ書けます。

```toml
[sources]
common = ["*"]
excludes = ["docs", "examples"]
macos = ["MacOS", "Unix"]
linux = ["Linux", "Unix"]
windows = ["Windows"]
```

| キー | 意味 |
| --- | --- |
| `common` | どのターゲットでも読むディレクトリです。省略と `["*"]` は同じ意味で、ほかのキーに書いていないすべてのディレクトリを指します。`["Core", "Layout"]` のように並べると、並べたディレクトリだけになります（`[]` も書けます） |
| `excludes` | パッケージに含めないディレクトリです（文書、サンプル、ベンチマーク、ツールなど） |
| `macos`・`windows`・`linux` | その OS をターゲットにするときだけ読むディレクトリです |
| `unix` | macOS と Linux をターゲットにするときだけ読むディレクトリです |
| `wasm` | `wasm32` と `wasm64` をターゲットにするときだけ読むディレクトリです |

- パッケージのルート直下の `.tz`・`.tt`・`.tc` は、どのターゲットでも読まれます。
- ターゲットは `--target` で決まります。`--target` のない実行と `--target native` のターゲットは、コンパイラを動かしているマシンです。`build`・`run`・`test`・`bench`・`check`・`audit`・`doc` は、ルートのパッケージとすべての依存パッケージ（path・git・registry・`.tzlib`）の `[sources]` を、同じターゲットで評価します。同じパッケージの 2 つの版が共存するときは、版ごとに、その版の `Tsuzuri.toml` の `[sources]` が使われます。`api-diff` は `--target` の省略時にすべてのターゲットのプロファイルを比べ（`--target` で 1 つに絞れます）、言語サーバーなど `--target` を持たないコマンドのターゲットはコンパイラを動かしているマシンです。
- ターゲットに合わないディレクトリのソースは、プログラムに入りません。そのモジュールの名前は参照できず、型検査もされません。OS ごとのディレクトリのファイルが同じ `namespace` を宣言すると、同じ名前のモジュールを OS ごとに用意できます。
- `excludes` のディレクトリは読まれません。中にシンボリックリンクや深いディレクトリがあっても診断は出ず、ディレクトリがなくてもエラーになりません。`common` にディレクトリを並べたときは、どのキーにも書いていないディレクトリも読まれません。
- `[sources]` のないパッケージの動作は変わりません。

**書き方の規則**: ディレクトリは、パッケージのルートからの相対パスを `/` で区切って書きます（`backends/windows`）。

- 受け付けるキーは上の 7 つです。ほかのキーは `E0002`（`unknown_manifest_key`。`unknown sources key; expected common, excludes, macos, windows, linux, unix, or wasm`）、同じキーの 2 回目は `E0002`（`duplicate_manifest_key`）です。
- `"*"` を書けるのは `common = ["*"]` だけです。ほかのパスと並べた `"*"`、`common` 以外のキーの `"*"`、`*`・`?`・`[` を含むパス、空文字列、先頭か末尾の `/`、空の部分、`.`・`..`、`.` で始まる部分、`\`・`:`・制御文字を含むパスは `E0002`（`invalid_sources_entry`）です。
- 同じディレクトリを 2 回書けるのは、ターゲットのキー（`macos`・`windows`・`linux`・`unix`・`wasm`）どうしで共有するときだけです（上の例の `Unix`）。同じキーの中の重複、`common` とターゲットのキーの重複、`excludes` とほかのキーの重複、ASCII の大文字・小文字だけが違う 2 つの書き方は `E0002`（`duplicate_sources_entry`）です。
- 書いたディレクトリの一方がもう一方の中にある指定は `E0002`（`nested_sources_directory`）です。`Windows` と `Windows/Arm64`、`macos = ["MacOS"]` と `excludes = ["MacOS/Scratch"]` がこれに当たります。ASCII の大文字・小文字を区別せずに比べます。

**ディレクトリの検査**: パッケージを読み込むたびに、ターゲットに関係なく、書いたすべてのディレクトリが検査されます。診断は `E1011` で、そのパッケージの `Tsuzuri.toml` を指します。

- `common` とターゲットのキーのディレクトリは、実在するディレクトリである必要があります。ないとき、ディレクトリでないときは `invalid_source_path`、シンボリックリンク（パスの途中を含む）のときは `symlink_not_followed` です。ソースが 1 つもない空のディレクトリは書けます。
- ディレクトリの名前は、ディスク上の名前と大文字・小文字まで一致させます。`MacOS` に対して `"macOS"` と書くと、大文字・小文字を区別しないファイルシステムでも `source_filename_case_mismatch`（`[sources] macos lists 'macOS', but the directory entry is 'MacOS'; write it exactly as it is, including case`）です。
- `excludes` のディレクトリは、なくてもエラーになりません。あるときは、名前の大文字・小文字の一致（`source_filename_case_mismatch`）と、ディレクトリであること（通常ファイルは `invalid_source_path`）が検査されます。ディレクトリへのシンボリックリンクは、辿らずに読み飛ばされます。
- git・registry で取得した依存と、URL で取得した `.tzlib` の依存は、パッケージストアにソースだけが置かれます。ソースのないディレクトリはストアにないので、これらのパッケージでは、ディレクトリがないことをエラーにしません。

**すべてのターゲットのソースを対象にする処理**: 次の処理は、ターゲットで絞らず、すべてのターゲットのソースを対象にします。除かれるのは、`excludes` のディレクトリと、`common` にディレクトリを並べたときのどのキーにもないディレクトリです。結果は、実行するマシンにも `--target` にも依存しません。

- パッケージの内容のハッシュ（`Tsuzuri.lock` と registry の `sha256`）、`tsuzuri fetch` がパッケージストアへ置くファイル、`tsuzuri publish` の照合。`excludes` のファイルは、commit にあってもストアへ置かれず、ハッシュにも入りません。ソースの改行が LF なら、ローカルのディレクトリ、git の commit、`.tzlib` の 3 つで、同じパッケージのハッシュは一致します。`.tzlib` は CRLF を LF にしてソースを収めるので、CRLF のソースを持つパッケージは、`.tzlib` にすると別のハッシュになります。照合はそれぞれの形の中で行われるので、この違いで照合が失敗することはありません。git の commit が `[sources]` のディレクトリを大文字・小文字だけ違う名前で持つとき（`source_filename_case_mismatch`）と、そのディレクトリの場所にファイルかシンボリックリンクを持つとき（`invalid_source_path`・`symlink_not_followed`。`excludes` のシンボリックリンクは除きます）は、パッケージのディレクトリと同じに、`tsuzuri fetch` が `E1011` で止まります。
- `tsuzuri build --emit tzlib` と `tsuzuri publish`（`--git` と `--tzlib-url` のどちらも）。ほかのターゲットのディレクトリのソースも `.tzlib` とパッケージに入ります。それらは型検査されませんが、構文エラーがあると、そのファイルの位置の `E0002` で止まります。`[sources]` が除くディレクトリのファイルを含む `.tzlib` と、`[sources]` の書き方と大文字・小文字だけが違うディレクトリを含む `.tzlib`（項目のどの部分でも同じです）、項目の部分がファイルである `.tzlib` は、読み込みで `E2007`（`tzlib_invalid`）です。ソースがすべてほかのターゲットのディレクトリにあるパッケージも、`.tzlib` にでき、公開でき、その `.tzlib` を `check`・`audit`・`doc`・`api-diff` に渡せます（このマシンのターゲットのモジュールはありません。`test --doc` の例もなく、std の例を扱うこともありません）。
- `tsuzuri fmt <directory>`。`Tsuzuri.toml` に `[sources]` があるディレクトリを渡すと、直下のファイルだけでなく、そのパッケージのすべてのターゲットのソースが整形されます（`--check` も同じです）。`[dependencies]` から path でたどれる依存パッケージのディレクトリ（直接・間接を問わず、`.tzlib` を除く）は、そのパッケージの中にあっても、別パッケージのものなので整形されません（path の `.` と `..` は、宣言したパッケージのディレクトリからの相対パスとして解決し、循環は止めます。GA38）。依存でない下位のディレクトリは、`Tsuzuri.toml` を持っていてもこのパッケージの一部として整形されます。`[sources]` のないディレクトリは、これまでどおり直下のファイルだけです。
- `tsuzuri audit` の `extern` の報告（次の項）。

**`check` と `audit` の `--target`**: `tsuzuri check <入力> --target <native|wasm32|wasm64|TRIPLE>` は、指定したターゲットのソースを型検査します。macOS の上で `tsuzuri check app --target x86_64-pc-windows-msvc` を実行すると、Windows のディレクトリのコードを検査できます。リンカーも SDK も要りません。`check` が行うのは型検査までです。コード生成の段階で出る診断（そのターゲットにない API の `E2002` など）は、そのターゲットの `build` が出します。パッケージのどれかが `[sources]` にターゲットのキーを持つか、ソースのどれかが語の `cfg` を持つプロジェクトでは、ホストと違うターゲットの `check`・`build`・`run`・`test` は既定で知識グラフ（`target/tz/kg`）を書きません（`--kg` を付けたときは書きます）。知識グラフは、ホストのターゲットのソースを表したまま残ります。また、そのようなプロジェクトの `manifest.json` には `"target"`（ホストを含む `TargetProfile::cache_key`）が記録され、`--no-refresh` でターゲットの違うグラフを読むと `E2009` の理由にターゲットの違い（`written for target …, not …`）が示され、`test --affected`・`kg impact --from`・`--to` はターゲットの違うグラフどうしの比較を `E2000` で拒否します（GA43）。

`tsuzuri audit [PATH] --target <target>` は、指定したターゲットのソースを `check` と同じに検査します。ほかのターゲットのディレクトリのソースからは、`extern` の宣言（関数、`extern view`、データシンボル、`extern class`・`extern category`・`extern protocol`・`extern interface`）を構文から読み取り、報告に加えます。

- ほかのターゲットの宣言は、どのコードから使われるかを調べられないので、使われるものとして扱われます。宣言の 1 つ 1 つが権限 `ffi` の使用の地点になり（許可がなければ `E1036`）、`@trusted` のない宣言は `W1010`（`extern function 'f' is in a source for another target and not marked '@trusted'; review its contract and add '@trusted' above its declaration`）です。
- 報告の `extern` の行には、テキストでは末尾に `other target` が、JSON（`tz-audit/1`）では `"inactive":true` が付きます。`used` は 0 です。
- ほかのターゲットのソースに構文エラーがあると、`audit` はその診断を出して終了コード 1 で終わります。`excludes` のディレクトリは読まれません。

パッケージのどれかが `[sources]` にターゲットのキーを持つプロジェクトでは、解析のキャッシュがターゲットごとに分かれ、`--target` を変えた実行が互いの結果を使うことはありません（[コンパイラ構成](architecture.md) の「フロントエンドキャッシュ」）。

#### 宣言ごとのターゲットの条件（`@cfg`）

トップレベルの宣言に `@cfg(<条件>)` を付けると、その宣言は条件が成り立つターゲットのプログラムにだけ入ります（E32）。OS ごとのディレクトリを作るほどではない数行の違い（既定のキー、`extern` の宣言、テスト）を、1 つのファイルに並べて書けます。ディレクトリとファイルの単位の切り替えは `[sources]` が担い、`@cfg` はファイルの中の宣言だけを切り替えます。C/C++ のようなテキストのプリプロセッサはありません。

```tsuzuri
@cfg(os = "macos")
@link(framework = "AppKit")
@trusted
extern "NSBeep" def beep :: unit -> unit

@cfg(not(os = "macos"))
def beep :: unit -> unit = \() -> ()

@cfg(os = "windows")
def default_shortcut_ctrl :: unit -> bool = \() -> true

@cfg(not(os = "windows"))
def default_shortcut_ctrl :: unit -> bool = \() -> false

@cfg(all(family = "unix", arch = "aarch64"))
def platform_tag :: unit -> string = \() -> "unix-arm64"
```

**条件**: 条件は次の 6 つの形で書きます。値は文字列リテラルで書きます。`{...}` を含む補間文字列とバイト列は書けません（`{...}` のない `$"..."` は、普通の文字列リテラルと同じです）。

| 条件 | 成り立つとき |
| --- | --- |
| `os = "macos"`・`"windows"`・`"linux"` | ターゲットの OS がその値のとき。WebAssembly には OS がないので、`os = ...` はどれも成り立ちません |
| `arch = "aarch64"`・`"x86_64"`・`"wasm32"`・`"wasm64"` | ターゲットのアーキテクチャがその値のとき |
| `family = "unix"`・`"windows"`・`"wasm"` | `unix` は macOS と Linux、`windows` は Windows、`wasm` は `wasm32` と `wasm64` のとき |
| `all(<条件>, ...)` | すべての条件が成り立つとき。空の `all()` は成り立ちます |
| `any(<条件>, ...)` | どれかの条件が成り立つとき。空の `any()` は成り立ちません |
| `not(<条件>)` | 条件が成り立たないとき。`not` の中の条件はちょうど 1 つです |

- `all`・`any`・`not` の中の最後の条件の後には `,` を書けます。
- 1 つの宣言に `@cfg` を 2 つ以上付けると、すべての条件が成り立つときだけ宣言が入ります（`all` と同じです）。
- ターゲットは `[sources]` と同じに決まります。`--target` のない実行と `--target native` はコンパイラを動かしているマシン（`doc` も同じ）、`api-diff` は `--target` の省略時にすべてのターゲットのプロファイル、言語サーバーはこのマシンです。
- 条件の入れ子の深さ（`os = "..."` が 1、`all`・`any`・`not` はその中の条件の深さに 1 を足した値）の上限は 16、1 つの `all`・`any` の条件の数の上限は 64 です。超えると `E1017`（`cfg_predicate_limit`）です。
- 未知のキー（`target_os = "windows"` など）と書き方の誤り（`not()`、`os = macos` など）は `E0002`（`cfg_attribute_syntax`）、未知の値（`os = "win32"`・`os = "darwin"`、`{...}` を含む補間文字列など）は `E0002`（`unknown_cfg_target_value`）です。条件が成り立たない宣言でも、構文解析のときに報告されます。書き間違いで宣言が気づかれないまま消えることはありません。
- `cfg`・`os`・`arch`・`family`・`all`・`any`・`not` は予約語ではなく、`@cfg(...)` の外では普通の識別子です（`let cfg = 1`）。

**付けられる宣言**: `using`、`const`、`const def`、`def`（`pure def`・`export def`・`@cpu` の関数、`@literal def` を含む）、`type`、`record`、`union`、`class`、`instance`、`.tc` のビルダーの演算、すべての `extern` の宣言（`extern def`・`extern view def`・`extern "..." address def`・`extern type`・`extern class`・`extern category`・`extern protocol`・`extern interface`）、`test`、`bench` です。

- `@cfg` は、ほかの属性（`@trusted`、`@link`、`@c_layout`、`@cpu`、`@no_alloc` など）と好きな順序で並べられます。ドキュメントコメントは、ほかの属性と同じく、`@cfg` を含む属性より前に書きます。`using` の前に書ける属性は `@cfg` だけです。
- `@cfg` を付けた `def` は、本体を `=` に続けて書きます（`def f :: T = \x -> ...`）。本体を `fn f x = ...` や `let f = ...` で別に書くシグネチャには付けられません。
- `def rec` の組では、最初の宣言の `@cfg` が組全体に効きます。`and` の宣言には `@cfg` を書かず、本体を `and g :: T = \x -> ...` と書きます。
- 次の位置の `@cfg` は `E0002`（`misplaced_cfg_attribute`）です: `namespace` の宣言、後に宣言がないファイルの末尾、式と文（`let` を含む）、`record` のフィールド、`union` のケース、`class`・`instance`・`extern class`・`extern category`・`extern protocol`・`extern interface` のメンバー、ビルダーの別名（`@alias`）、`fn`・`let`・`and` で別に書いた実装、本体のない `def` のシグネチャ。

**ターゲットごとの処理**: すべての宣言は、どのターゲットの実行でも構文解析されます。構文の誤りと非正準表記（`E0004`）は、`@cfg` の条件にかかわらずどのターゲットでも報告されます（E37）。条件が成り立たない宣言は、名前の解決と型検査の前に、その宣言に付いた属性（`@link`・`@weak`・`@trusted`・`@count`・`@last_error`・`@returns_retained`・`@c_layout`・`@cpu`・`@inline`・`@cold`・効果の属性）と一緒にプログラムから除かれます。除いた宣言の名前を参照して `E1002`・`E1004` になるときは、どの条件のもとで宣言されているかを help と関連位置で示し、修正案は出しません（E37）。

- `check`・`build`・`run`・`test`（`--doc` の例を含む）・`bench`・`doc`・`api-diff`（各ターゲットのプロファイル）・`prove`・`kg`・言語サーバーは、ターゲットの宣言だけを見ます。除いた宣言の名前は参照できず、型検査もコード生成もされません。除いた `extern` の `@link` のライブラリやフレームワークはリンクされません。`@cfg` を付けた `def` は、生成 IR でもソースの宣言順に並びます（E37）。
- 同じ名前の宣言を、条件を変えて並べられます（OS ごとの `def`・`record`・`type`・`extern`・`using`）。名前の重複は、ターゲットに残った宣言の間でだけ調べます。2 つが同じターゲットに残ると `E1001`（`duplicate_name`）になり、最初の宣言の位置（関数・union・型の別名・クラス・ハンドル・ケース。組み込み関数を除く）と、両方に `@cfg` があるときはどちらの条件もこのターゲットで真である注記が付きます（E37）。
- ターゲットに残った宣言は、`@cfg` のない宣言と同じに検査されます（純粋性、所有権、効果の属性、`@trusted` と権限）。
- `tsuzuri fmt` は、条件にかかわらずすべての宣言を整形します（`os = "macos"`、`all(a, b)` の形）。
- `tsuzuri audit` は、ターゲットで除いた `extern` の宣言も、`[sources]` のほかのターゲットのディレクトリの宣言と同じに報告します。宣言は権限 `ffi` の使用の地点になり（許可がなければ `E1036`）、`@trusted` のない宣言は `W1010`（`extern function 'f' is left out by '@cfg' on this target and not marked '@trusted'; review its contract and add '@trusted' above its declaration`）です。報告の `extern` の行には `other target`（JSON は `"inactive":true`）が付きます。除いた `extern category` のクラスは、`TargetProfile::ALL` の正規順で `[sources]` がそのソースを選び、かつカテゴリーの `@cfg` が成り立つターゲットの `using` で解決します（E37）。
- `tsuzuri build --emit tzlib` は、`@cfg` を含むソースを書いたとおりに収録します。

ソースのどれかの本文に語の `cfg`（直前と直後が英字・数字・`_` でない `cfg`）があるプロジェクトでは、`[sources]` のターゲットのキーと同じく、解析のキャッシュがターゲットごとに分かれます（構文のキャッシュは共有します）。`load_cfg` のような識別子だけでは分かれません。

#### 標準ライブラリ

コンパイラは標準ライブラリ（std）の全モジュールを内部に静的に埋め込んでおり、すべてのプロジェクトにおいてユーザー定義モジュール群の後に自動的に読み込みます。
特別な外部インポート文や追加ファイルの配置は不要であり、std の提供する関数も一般モジュールと同様に `Math.zero()` や `Array.map` のようにモジュール修飾して自然に呼び出すことができます。

標準ライブラリの各モジュールは名前空間 `std` に属しており、完全修飾名は `std::Maybe`、`std::Result`、`std::Array` などとなります。
名前空間 `std` はすべてのファイルにおいて暗黙的にスコープに取り込まれているため、通常は `Maybe.map`、`Result<i64, string>`、`Some 1` のように名前空間プレフィックスを省略して記述できます。
名前空間を省略した参照では、ファイル自身のローカル宣言が最優先で検索されるため、同名の型や関数を明示的に宣言したファイル内において標準ライブラリ側を参照したい場合は、`std::Result<i64, string>`、`std::Maybe.Some 1`、`std::Maybe.map` のように明示的に `std::` を付与して指定します。
名前空間を省略した std モジュール名は、現在のファイルの名前空間、適用されている `using`、および外側の名前空間に同一名のモジュールが存在しない場合に限り、std モジュールとして解決されます。
コンパイラ組み込みのモジュール関数や型も同一の名前空間に属しており、`std::Parallel.init`、`std::Int.checked_add`、`std::Vec<i64>`、`std::Array<i64>` と記述することも可能です。
なお、名前空間に属するのはモジュール単位であるため、`ignore` や `sqrt` のような修飾を伴わないグローバル組み込み関数に対して `std::` を前置することはできません。
明示的に `using std` と記述する必要はありませんが、記述した場合は他の `using` と同様に std モジュール群をモジュール名単体でスコープへ導入します。
ユーザー定義のソースファイルにおいて、名前空間 `std` またはその配下の階層を明示的に宣言することは禁止されています（`E1011`）。
標準ライブラリのソースコードは、プロジェクト内で使用されていない場合であっても型検査の対象となりますが、実際のコードから到達しない std の関数、レコード、union、および組み込み関数のラッパーは、最終的な LLVM IR から安全に除去されます（DCE）。
ただし、後発の std モジュール `Arena`、`BumpArena`、`Regex`、`Unicode`、`Json`、`Cbor`、`Bench`、`Gen`、`Matrix`、`MatrixView`、`Tensor`、`Net`、`Atomic`、`Mutex`、`DataChannel`、`RegexText`、`Domain`、`Monoids`（opt-in std モジュール）は、ユーザーのコードから修飾した名前（`Json.Value`、`Json.Null`、`Arena.Handle`、`Regex.ErrorKind`、`Unicode.Lu`）でだけ参照でき、無修飾の型・case・型クラスの解決の候補になりません。ただし、モジュールと同じ名前の型（`Arena<T>`、`BumpArena`、`Matrix<T>`、`MatrixView<T>`、`Tensor<T>`、`Atomic<T>`、`Mutex<T>`）は無修飾で書けます。そのため、無修飾の `ErrorKind` や `Handle` は従来どおり `Os.ErrorKind` や `File.Handle` を指します。
`build`・`check`・`run`・`test`・`doc` は、ユーザーのソースがモジュール名（`Json` については、そのインスタンスを使う組み込みクラス `Encode`・`Decode` も）を識別子として含むときだけ、そのモジュールを読み込みます（コメントや文字列の中に現れても読み込みます）。`Regex` は `Unicode` と `RegexText` を、`RegexText` は `Regex` を、`Cbor` は `Json` を伴います。名前を書かないプログラムはこれらを型検査せず、生成コードも変わりません。言語サーバーも、ソース（未保存のバッファを含む）が名前を書いたモジュールだけを読み込みます（再解析、クイックフィックス・リネームの検証、`source.fixAll.tsuzuri`）。名前を書く前のモジュールの名前とメンバーの補完、最初の編集が構文解析できない間のシグネチャヘルプ、未解決の名前の候補と修正案（`Matrx.init` に `Matrix`、型の `Tensr` に `Tensor`）は、すべての std モジュールを読み込んだときと同じ答えです。読み込んだ std の instance の全体を見る検査（instance の重なりとその検査の予算、特殊化の予算）は `check` と同じで、名前を書いていないモジュールの instance を含めません。
標準ライブラリは外部への `export` 関数を持ちません。IO のエントリーポイントおよびランタイム境界には専用の内部シンボルが追加されます。WASM 出力における外部インポートは、実際に到達した IO／extern 呼び出し、明示的な Debug 出力、ならびに `--wasm-host wasi` 指定時の WASI preview1 関数にのみ限定して追加されます。
標準ライブラリ内の `private` 関数は std の内部からのみ呼び出し可能であり、ユーザーコードから参照した場合は `E1022` エラーとなります。

以下のモジュール名は標準ライブラリ用として予約されており、ユーザー定義ファイルのファイル名（拡張子を除いたモジュール名）として使用することはできません（`E1011`）。
現時点でまだ std に正式導入されていない予約モジュール名も含まれています（なお、関数名、レコード名、union の型名としてこれらを使用することは可能です）。

`Maybe`、`Result`、`Array`、`List`、`Vec`、`String`、`Utf8String`、`Char`、`Utf8Char`、`Math`、`Int`、`Debug`、`Parallel`、`Simd`、`Bytes`、`Bool`、`ByteWriter`、`Checksum`、`Map`、`Set`、`HashMap`、`HashSet`、`PriorityQueue`、`SmallBytes`、`SmallVec`、`Seq`、`Test`、`Gpu`、`IO`、`Owned`、`File`、`Dir`、`Path`、`Env`、`Time`、`Random`、`Os`、`Process`、`Net`、`Format`、`Exception`、`BigInt`、`FixedArray`、`Dyn`、`Arena`、`BumpArena`、`Rc`、`Arc`、`Regex`、`Unicode`、`Json`、`Cbor`、`Bench`、`Gen`、`Matrix`、`MatrixView`、`Tensor`、`Atomic`、`Mutex`、`Channel`、`DataChannel`、`Alloc`、`Text`、`RegexText`、`Domain`、`Monoid`、`Monoids`、`Routine`、`SendOnly`、`ReceiveOnly`、`Timer`、`Ticker`、`WaitGroup`、`Once`、`OnceValue`、`RwMutex`、`Cond`、`Semaphore`、`SyncMap`、`Context`、`ErrGroup`、`Job`、`Slice`、`FnPtr`、`Anchor`、`ZString`、`Complex`、`ZUtf8String`、`Linalg`、`RandomTensor`、`ObjC`、`MainThread`、`TensorCodec`、`TensorElement`、`TensorIO`、`Fft`、`Polynomial`、`Blas`、`Lapack`、`Com`

`Arena`、`Rc`、`Arc` は C10 で追加した予約モジュール名です。`Rc` と `Arc` は組み込みの型名でもあるため、`Vec` と同じく、この 2 つの名前のレコード、union、型エイリアス、extern type、型クラス、union の case は `E1001` です。`Atomic` と `Mutex` は F10 で、`Channel` は F10 Phase 2 で（TZ03 で `DataChannel` に改名し、`Channel` は Go の双方向のチャンネルの名前になりました）、`DataChannel` は TZ03 で、`Alloc` は F14 で、`Text` と `RegexText` は D14 で、`Domain` は B10 で、`Monoid`（常時ロードの型クラス）と `Monoids`（opt-in）は F15 で追加した予約モジュール名です。`Routine`（std のファイルを持たない組み込みのモジュール）は TZ02 で、`SendOnly` と `ReceiveOnly`（`Channel` の向きのあるハンドル）は TZ03 で、`Timer` と `Ticker` は TZ05 で、`WaitGroup`・`Once`・`OnceValue`・`RwMutex`・`Cond`・`Semaphore`・`SyncMap` は TZ06 で、`Context`・`ErrGroup` は TZ07 で、`ZString` は W20 で、`FnPtr`（std のファイルを持たない組み込みのモジュール。組み込みの型名でもあるので、`Rc` と同じく同名の宣言は `E1001`）は W22 で、`Anchor` は W23 で、`Complex` は NC01 で、`Slice` は NC04 で、`ZUtf8String` は M06 で、`Linalg` は NC08 で、`RandomTensor` は NC10 で、`ObjC`（std のファイルを持たない組み込みのモジュール。型 `ObjC.Object`・`ObjC.Class`・`ObjC.Sel` と関数を持ちます。[Objective-C のクラスとメッセージ送信](#objective-c-のクラスとメッセージ送信)）は M01 で追加した予約モジュール名です。`Arena` や `Map` と同じく、同名のレコードや型エイリアスは宣言でき、std の型は `std::Atomic<T>`・`DataChannel.Sender<T>` のように書いて区別します。`TensorCodec`・`TensorElement`（opt-in の型クラス）・`TensorIO` は NC11 で追加した予約モジュール名です（[TensorCodec / TensorIO](#tensorcodec--tensorio)）。`Bytes`（D18・C16・D25 の組み込みと D20・D30 の opt-in `std/Bytes.tz` を併せ持つ予約モジュール。[Bytes（バイト列のワード読み書き・検索・ゼロ確保 ASCII 整数変換・ゼロコピー操作）](#bytesバイト列のワード読み書き検索ゼロ確保-ascii-整数変換ゼロコピー操作)）は D18 で、`ByteWriter`（opt-in の std モジュール。[ByteWriter（ゼロ確保インメモリバイト書式ライタと SIMD 高速エスケープ）](#bytewriterゼロ確保インメモリバイト書式ライタと-simd-高速エスケープ)）は D31 で、`Checksum`（opt-in の std モジュール。[Checksum（ハードウェア加速チェックサム：CRC-32・CRC-32C・Adler-32）](#checksumハードウェア加速チェックサムcrc-32crc-32cadler-32)）は D21 で追加した予約モジュール名です。ほかの予約モジュール名と同じく、`Bytes` という名前の定数を `Bytes.length` のように読むことはできません（モジュールの関数の名前と解釈されます）。`Async` は TZ13 で std から削除し、予約も外しました。利用者のモジュール `Async.tz` は普通のモジュールです（[非同期計算（Async）](#非同期計算async)）。

`Fft` と `Polynomial` は NC09 で追加した予約モジュール名です（どちらも opt-in の std モジュール。[Fft](#fft)、[Polynomial](#polynomial)）。
`Blas` と `Lapack` は NC12 で追加した予約モジュール名です（どちらも opt-in の std モジュール。プログラムがリンクする外部の BLAS・LAPACK ライブラリを呼ぶ明示バックエンドです。[Blas / Lapack](#blas--lapack)）。
`Job` は TZ17 で追加した予約モジュール名です（opt-in の std モジュール。単一結果を返却する 1 回消費の並行ジョブハンドルです。[単一結果の並行ジョブハンドル Job（TZ17）](#単一結果の並行ジョブハンドル-jobtz17)）。

`GpuSurface` は M12 で追加した予約モジュール名です（opt-in の std モジュール。`Gpu.Surface` の破棄だけを持ち、ソースに `Gpu.surface`・`Gpu.resize`・`Gpu.present` か型の名前 `Surface`（修飾の有無を問わない）が現れたプログラムが読み込みます。`Gpu` は常に読み込むモジュールなので、`Drop` のインスタンスを `std/Gpu.tz` に置くと、すべてのプログラムが利用者の破棄を持つことになるためです。[ウィンドウへの表示](#ウィンドウへの表示macosm12-phase-2)）。
`Com` は W25 で追加した予約モジュール名です（opt-in の `std/Com.tz` と組み込み型 `Com.IUnknown`・組み込み関数 `Com.clone`・`Com.cast`・`Com.create`・`Com.iid` を提供します。[COM インターフェースと vtable 呼び出し（W25）](#com-インターフェースと-vtable-呼び出しw25)）。
`BumpArena` は C17 で追加した予約モジュール名です（opt-in の `std/BumpArena.tz`。一括リセット可能なスコープ付き線形バンプアロケータを提供します。[BumpArena](#bumparena)）。

`HashMap`、`HashSet`、`File`、`Dir`、`Path`、`Env`、`Time`、`Random`、`Os`、`Process`、`Net`、`Format`、`Exception`、`BigInt`、`FixedArray`、`Dyn`、`Arena`、`Rc`、`Arc`、`Regex`、`Unicode`、`Json`、`Cbor`、`Bench`、`Gen`、`Matrix`、`MatrixView`、`Tensor`、`Atomic`、`Mutex`、`Channel`、`DataChannel`、`Alloc`、`Text`、`RegexText`、`Domain`、`Monoid`、`Monoids`、`Routine`、`SendOnly`、`ReceiveOnly`、`Timer`、`Ticker`、`WaitGroup`、`Once`、`OnceValue`、`RwMutex`、`Cond`、`Semaphore`、`SyncMap`、`Context`、`ErrGroup`、`Slice`、`FnPtr`、`Anchor`、`ZString`、`Complex` は後から予約語として追加されたモジュール名です。
これらの名前を持つファイル（例: `Path.tz`）を含む既存のプロジェクトは `E1011` エラーとなるため、ファイル名の変更が必要です（互換性を破る変更点です）。
また、`Maybe` は従来の `Option` を刷新したものです。`Option` は廃止されて予約から外れており、`Option.map` や `Option<i64>` は `Maybe.map` や `Maybe<i64>` へ、`Result.to_option` や `Result.of_option` は `Result.to_maybe` や `Result.of_maybe` へと移行されました。
case 名の `None` および `Some` はそのまま維持されています。旧名称である `Maybe.tz` などのファイルを自前で作成していたプロジェクトもファイル名の改名が必要です。

現在の標準ライブラリは、`Maybe` および `Result` の型・基本操作・コンピュテーション式ビルダー、配列・リスト・Vec コレクション、文字列・文字型・整数演算 API、型クラスに対応した汎用数学関数、順序付きおよびハッシュコンテナ（`Map`、`Set`、`HashMap`、`HashSet`）、`IO` モナドおよび標準 OS API（`File`、`Dir`、`Path`、`Env`、`Time`、`Random`、`Os`、`Process`）、書式指定クラス `Format`、ならびに JSON の解析・出力と `Encode`／`Decode` による値の変換（`Json`、同じ値の CBOR は `Cbor`）を提供します（互換用の `Math.zero : f64` も維持されています）。後続の各節において、これら公開 API の契約および所有権セマンティクスを詳述します。

`Point.tz`:

```text
record Point { x: f64, y: f64 }

def distance :: Point -> f64 = \point -> sqrt (point.x * point.x + point.y * point.y)

export def hypotenuse :: f64 -> f64 -> f64 = \x y -> distance (Point { x: x, y: y })
```

同一ディレクトリ内の `Main.tz`:

```text
let p = Point { x: 10.0, y: 20.5 }
let d = Point.distance p
```

`Point.tz` の内部からは単に `distance p` と記述でき、別ファイルの `Main.tz` からは `Point.distance p` とモジュール修飾して呼び出します。
`Point.distance` はファーストクラスの関数値としても使用可能であり、高階関数の引数として引き渡したり、パイプライン演算子を用いて `p |> Point.distance` と記述したりできます。
関数の名前空間はモジュールごとに完全に分離されており、異なるモジュールに定義された同名関数同士が衝突することはありません。
他モジュールに定義された関数を無修飾で呼び出すことはできません。
スコープ内のローカル変数名がモジュール名と重複している場合、`name.field` の記法はローカル変数のフィールドアクセスとして優先的に解釈されます。

モジュール名と同一の名前を持つレコード型およびそのリテラル構文は、モジュールパスを用いて単に `Point` と記述し、`Point.Point` のようにモジュール名を重複して記述した場合は `E1004` エラーとなります。その他の異なる名前を持つレコードは、`Shapes.Point` のようにモジュール名で修飾可能です。
無修飾の型名 `Point` は、まず自モジュール内の宣言から検索され、次いでモジュールパスと同一名の型（`Point.tz` 内の `record Point`、標準ライブラリの `Maybe` など）として解決されます。それでも見つからない場合は、ユーザー定義モジュール群の中で一意に定まるレコード名、さらに標準ライブラリ内で一意に定まるレコード名の順序で解決されます。
複数の他モジュールに同名のレコード型が存在する場合はモジュール修飾が必須であり、曖昧な名前のまま使用するとエラーとなります。
一意名の検索においては、ユーザー定義モジュールの宣言が同名の標準ライブラリ宣言よりも常に優先され、標準ライブラリの内部コードがユーザー側の宣言を誤って参照することはありません。
まったく同一のフィールド構成を持つ同名レコードであっても、所属するモジュールが異なれば厳密に異なる型として区別されます（union 型の解決についても `Shapes.Shape` などと同様の規則が適用されます）。

**`export` は C 言語や WASM ホスト環境に対する公開指定であり、Tsuzuri モジュール間の可視性制御とは無関係です。**
上記サンプルの `distance` のような通常の関数であっても、他モジュールから自由にインポートして呼び出すことができます。
レコード、配列、関数値をモジュール間で受け渡すことも完全に自由です。
`export def` に課される C 互換 ABI の制約は、ホスト環境とのシステム境界にのみ適用されます。

#### 可視性（`private`）

すべての宣言はデフォルトで公開（public）扱いとなります。非公開にしたい場合は `private def`（`private pure def`・`private const def`・`private @literal def` を含む）、`private record`、`private union`、`private type`、`private const`、`private extern def`、`private extern view def`、`private extern type`（`copy`・`local` も）と記述し、宣言したモジュールの内部からのみ参照可能とします。
`private union` を宣言した場合、その配下のすべての case コンストラクタも自動的に private となります。
なお、`fn`、`and`、`let` による関数の実装側は、対応する `def` シグネチャの可視性を自動的に継承するため、実装側に `private` を重ねて記述する必要はありません。

```text
private record Token { value: i64 }

private def token :: i64 -> Token = \value -> Token { value: value }

def reveal :: i64 -> i64 = \n -> (token n).value
```

- 他のモジュールから private な関数、レコード、union、case、またはアクティブパターンを参照しようとした場合は `E1022` エラーとなります。
  これは `Secret.token` や `Secret.Token` のような修飾参照のみならず、無修飾の型名や case 名を用いた参照に対しても等しく適用されます。
- 無修飾のレコード名は、「自モジュール内の宣言（private を含む）」→「他モジュールで一意に定まる public 宣言」の順序で解決されます。
  他モジュールの private 宣言は解決候補に含まれず、名前の曖昧性判定の母数にもカウントされません（他モジュールに private な候補しか存在しない場合は `E1022` となります）。
- public 関数の引数型、戻り値型、制約条件、public レコードのフィールド型、ならびに public union のペイロード型に、同一モジュール内の private 型を含めることは禁止されており、違反した場合は `E1022` エラーとなります。
  診断メッセージは漏洩した型参照の記述位置を正確に指し示します（もちろん、private な関数・レコード・union の内部であれば private 型を自由に使用できます）。
- アクティブパターンの可視性は、その認識関数となる `def` 関数の可視性にそのまま従います。
- `.tc` 内の補助関数を private に指定することは可能ですが、`Bind` や `Return` などのビルダーの基本操作関数を private にすることはできません。
- `private` 修飾子は `def`、`record`、`union`、`type` の直前にのみ配置できます。`private fn`、`private let`、`private class`、`private instance`、あるいは `private export`／`export private` といった組み合わせは `E1022` エラーとなります。型クラスとそのインスタンス実装は言語仕様上常に public です。
- ローカル変数名がモジュール名と重複している場合は、従来どおりローカル変数のフィールドアクセスが優先されます。
- `private` はコンパイル時の静的な名前解決ルールのみを制御するものであり、式の評価順序、所有権モデル、生成される LLVM IR、および公開 ABI に影響を与えることはありません。

関数の引数型と戻り値型、およびレコードのフィールド型は、必ず明示的に型注釈を記述する必要があります（ローカルな `let` 変数のみが型推論の対象となります）。
同一名関数に対する引数型違いのオーバーロード機能は提供しておらず、型に応じた多相ディスパッチは型クラスに一元化されています。
暗黙の数値型変換、可変長引数、モジュール共有の可変状態は言語レベルで徹底して排除されています。外部ホスト関数の利用には、明示的な `extern def` 宣言を用います。
また、コンパイラ組み込みの関数名をトップレベル関数として再定義・シャドーイングすることはできません。

### ホスト関数のインポート

`extern def now :: unit -> i64` のように記述することで、関数本体を持たない同期的な外部ホスト関数を宣言できます。`.tz` および `.tc` 内に配置可能であり、モジュール内限定の `private extern def` とすることも可能です。
同名の通常 `def`／`fn` との重複は `E1001`、`export` との併用や不正な C ABI 型の使用は `E1008`、多相型（型引数を含む型）の指定は `E1015` エラーとなります。型クラス制約、名前付き region、List などを引数や戻り値に指定することはできず、関数型の引数は後述するコールバック関数に限定されます。可変参照（`ref mut`）は、ネイティブ環境の引数にだけ指定できます（[数値バッファと可変借用の引数](#数値バッファと可変借用の引数)）。
引数として許容される型は、スカラー型、`unit`、extern ハンドル型（値または共有借用）、ネイティブ環境での `Maybe<H>`・`Maybe<ref H>`・`Maybe<ref R>`（`H` は extern ハンドル、`R` はスカラーレコード。`None` は C の `NULL`）、ネイティブ環境での NUL 終端文字列参照 `ref ZString`・`Maybe<ref ZString>`・`ref ZUtf8String`・`Maybe<ref ZUtf8String>`、共有借用のバッファ／文字列（`ref [T]`、`ref string`、`ref utf8string`。`T` は `i64`・`f64`・`ubyte`、ネイティブ環境では 8〜64 bit の整数型・`f32`・`f64` と `Complex<f32>`・`Complex<f64>`。`i128`・`f16`・`f128`・10 進浮動小数点は要素にできません。`ref` のない `[T]`・`string`・`utf8string` の引数は `E1008` です）、ネイティブ環境での可変借用（`ref mut R`・`ref mut T`・`ref mut [T]`・`ref mut [T..]`）、スカラーレコード型および `@c_layout` レコード型（値または共有借用。`ref` なしの `@c_layout` レコードは C の値渡しで、ネイティブ環境だけ）、ならびにコールバック関数と `FnPtr<F>` です。戻り値として許容される型は、スカラー型、`unit`、ハンドル型、ネイティブ環境での `Maybe<H>`（`NULL` は `None`）および `Maybe<ZUtf8String>`（`const char *` をコピーして UTF-8 検査を行い、不正な UTF-8 は `Encoding` トラップ）、所有権付きバッファ／文字列、および双方向スカラー／`@c_layout` レコード型です（それ以外の `std::Maybe` の形は `E1008` の `abi_nullable_payload`、WebAssembly で到達した場合は `E1008` の `abi_native_only` となります）。
`unit` 引数は C 言語の ABI からは省略され、`unit` 戻り値は C の `void` となります。`bool` および狭幅整数は 32-bit 幅へと正規化されて受け渡されます。

`@c_layout` レコード `R` を `ref` なしで `extern def` の引数に書くと C の構造体の値渡し（C の `T`）、結果に書くと C の値返しになります（W36）。`ref R` は `const T *`、`ref mut R` は `T *` のままです。`@c_layout` の付かないレコードは、`ref` の有無によらず、正規化した一時構造体へのポインター（結果は先頭の out 引数）のままです。`export def` は、`@c_layout` のレコードもポインターで受け渡します。静的コールバックと `FnPtr<F>` では、ネイティブターゲットに限り、`@c_layout` レコードを引数に `R`・`ref R`・`ref mut R`、戻り値に `R` と書けます（`@c_layout` のないレコードと WebAssembly は `E1008`）。

```tsuzuri
@c_layout
record Rect { left: i32, top: i32, right: i32, bottom: i32 }
@c_layout
record Point { x: i32, y: i32 }

// BOOL PtInRect(const RECT *lprc, POINT pt);
@trusted
extern "PtInRect" def pt_in_rect :: ref Rect -> Point -> i32
```

LLVM IR は構造体の値渡しを C の ABI に下げないので、コンパイラがターゲットごとに C コンパイラと同じ分類をします。分類は Clang の出力と一致します（各ターゲットのすべての `declare` を Clang と突き合わせるテストがあります）。

| ターゲット | 引数 | 結果 |
|---|---|---|
| Windows x64（MSVC・MinGW） | 大きさが 1・2・4・8 バイトなら整数レジスター 1 つ（`{ f32, f32 }` も整数レジスター）。ほかはコピーへのポインター | 同じ大きさなら整数レジスター。ほかは先頭の隠れた引数（`sret`） |
| AArch64（Windows・Linux・macOS） | 同じ浮動小数点型のフィールド 1〜4 個からなる構造体（HFA）は浮動小数点レジスター。ほかは 8 バイト以下なら整数レジスター 1 つ、16 バイト以下なら 2 つ、それより大きければコピーへのポインター | HFA は浮動小数点レジスター。ほかは 16 バイト以下なら整数レジスター、大きければ `x8` で渡す領域（`sret`） |
| System V x86-64（Linux） | 16 バイト以下で、すべてのフィールドが自然な整列の位置にある構造体は、8 バイトごとに整数レジスターか SSE レジスター。ほか（`pack` でフィールドが整列から外れたものを含む）はスタック上のコピー。レジスターが足りない構造体は全体がスタックに回り、後ろのスカラーは残りのレジスターを使う | 同じ分類で `rax`・`rdx`・`xmm0`・`xmm1`。ほかは先頭の隠れた引数（`sret`） |

- 引数は左から右へ評価し、値渡しのレコードは評価の直後に呼び出しごとの一時領域へコピーします。メモリーで渡す引数は呼び出しごと・引数ごとの新しいコピーなので、呼び出し先が書き換えても Tsuzuri の値は変わりません。
- `FnPtr` や `ref ZString` のフィールドを持つ `@c_layout` レコードは入力専用です。値渡しの引数にはできますが、結果にすると `E1008`（`fnptr_from_host`・`c_layout_input_only`）です。
- WebAssembly で到達した値渡しは `E1008`（`abi_native_only`）です（`ref R` は WebAssembly でも使えます）。`check` と LSP はターゲットを知らないので受け付け、誤りは `build` で出ます。x86-64 と AArch64 以外のホスト向けのビルドは `E1008`（`abi_record_by_value_target`）です。
- リンク名のない `extern def` の C ヘッダーのプロトタイプは、値渡しを `tz_record_… f(tz_record_… arg0)` の形で出します（ターゲットに依りません）。
- 同じシンボルを複数の宣言で書くとき、値渡しの位置には同じ C の形（フィールドの型の並びと `pack`）のレコードを書きます。ポインターや別の形のレコードとの組み合わせは `E1008`（`conflicting_extern_declaration`）です。
- 宣言が C の側の構造体と一致することは、ほかの `extern` と同じく宣言を書く人の責任です（`@trusted`）。可変長引数の関数、`__vectorcall`、16 バイト以上の整列を持つ構造体は扱いません。`--backend fast` は、1・2・4・8 バイトの整数か `f32`・`f64` のスカラーに下がる形だけをコンパイルし、アグリゲート・ベクトル・`sret`・`byval` などに下がる形は `E2002`（`--backend llvm` を使う）です。
- 互換性: 以前の版は、`ref` のない `@c_layout` レコードも `const T *`（結果は先頭の out 引数）で受け渡していました。ポインターを取る C の関数の宣言は、引数を `ref R` に、out 引数を `ref mut R` に書き直します（[安定性と互換性の方針](stability.md)の「既知の例外」）。

#### 数値バッファと可変借用の引数

ネイティブ環境の `extern def` は、数値の配列をコピーせずに C の関数へ渡します（W13・NC12）。C の関数は、配列の要素の領域の先頭のポインターと要素の数を受け取ります。

| 引数の型 | 要素型 `T` | C の引数 | 渡し方 |
|---|---|---|---|
| <!-- rule: ABI-015 -->`ref [T]`（共有） | `i8`・`i16`・`i32`・`i64`・`ubyte`（`i8u`）・`i16u`・`i32u`・`i64u`・`f32`・`f64`・`Complex<f32>`・`Complex<f64>` | `const C *argN_ptr, <長さ> argN_len` | コピーしない。要素の領域をそのまま渡す |
| `ref mut [T]`・`ref mut [T..]`（排他） | 同じ 12 種類 | `C *argN_ptr, <長さ> argN_len` | コピーしない。C の関数が書いた値は、戻った後の配列にそのまま現れる |
| `ref mut R` | `R` はスカラーレコードまたは `@c_layout` レコード | `tz_record_* *argN` | 呼び出しごとの一時領域へコピーし（copy-in）、戻った直後に借用先へ書き戻す（copy-out） |
| `ref mut T` | `T` は `i8`〜`i64`・`i8u`〜`i64u`・`f32`・`f64`・`bool`、または `extern type copy` のハンドル | 正確な幅の `int8_t *`・`uint16_t *`・`float *` など（`bool` は `int32_t *`） | 同上 |

- 要素の C の型 `C` は、`i8` が `int8_t`、`i16` が `int16_t`、`i32` が `int32_t`、`i64` が `int64_t`、`ubyte` が `uint8_t`、`i16u` が `uint16_t`、`i32u` が `uint32_t`、`i64u` が `uint64_t`、`f32` が `float`、`f64` が `double` です。
- `Complex<f32>`・`Complex<f64>`（標準の `Complex` モジュールのレコードに限ります）の要素は、実部・虚部の順に並んだ 2 つの `float`・`double` です。大きさは 8・16 バイト、整列は 4・8 バイトで、C99 の `float _Complex`・`double _Complex` および CBLAS・LAPACK・FFTW の複素数の配列と同じ配置です。ヘッダーは `const float *`・`const double *`（要素の最初の数へのポインター）と書き、長さは複素数の個数です。複素数 1 個を渡す引数（CBLAS の `const void *alpha`）は `ref Complex<f64>` と書きます（スカラーレコードへのポインター）。 <!-- rule: ABI-016 -->
- `bool`・`char`・`f16`・`f128`・`i128`・`i128u`・10 進浮動小数点、標準でないレコード、入れ子の配列の要素は `E1008`（`unsupported_extern_signature`）です。バッファの結果は、`[i64]`・`[f64]`・`[ubyte]`・`string`・`utf8string` のままです。
- 排他スライス `ref mut values[start..<end]` は、配列の一部のビューを渡します。`ref mut [T..]` の引数には `let mut` の配列そのもの（`ref mut values`）も渡せます。C の関数は、呼び出しの間だけ、渡された範囲の要素を読み書きできます。長さ 0 の配列は、`NULL` と 0 で渡ることがあります。
- 宣言の直前の `@count(<位置>, <長さの型>)` は、その位置（1 始まり）のバッファの長さの C の型を選びます。長さの型は `i32`・`i32u`・`i64`・`i64u`・`none` で、属性がなければ `int64_t` です。`none` は長さの引数を渡しません（ポインターだけ）。`i32`・`i32u` は、長さがその型に収まらないとき、呼び出しの前に境界検査のトラップになります。位置が引数の数の外は `E1008`（`count_position_out_of_range`）、バッファでない引数への指定は `E1008`（`count_not_buffer`）、同じ位置への 2 つ目は `E1008`（`count_repeated`）、`extern` の関数でない宣言の前は `E0002`（`misplaced_count_attribute`）です。
- `none` の引数で C の関数が読み書きする範囲は、別の引数か API の約束で決まり、コンパイラは確かめません。その正しさは宣言を書く人の責任です（`@trusted`）。

```tsuzuri
// void cblas_dgemm(CBLAS_ORDER, CBLAS_TRANSPOSE, CBLAS_TRANSPOSE, int M, int N, int K, double alpha,
//                  const double *A, int lda, const double *B, int ldb, double beta, double *C, int ldc);
@trusted
@count(8, none)
@count(10, none)
@count(13, none)
extern "cblas_dgemm" def dgemm :: i32 -> i32 -> i32 -> i32 -> i32 -> i32 -> f64 -> ref [f64] -> i32 -> ref [f64] -> i32 -> f64 -> ref mut [f64..] -> i32 -> unit
```

<!-- rule: ABI-018 -->
これらの形（可変借用、`[i64]`・`[f64]`・`[ubyte]` 以外の要素のバッファ、`@count`）は、ネイティブ環境だけのものです。WebAssembly では、到達した `extern` が 1 つでも使っていれば `E1008`（`abi_native_only`）です（到達しない宣言は拒否されません）。コールバックの引数には、ネイティブターゲットに限り `ref [T]`・`ref mut [T]`・`ref [R]`・`ref mut [R]`（`R` は `@c_layout` レコード）を書けます（WebAssembly では `E1008`）。

ネイティブ環境におけるシンボル名は `tsuzuri_host_<module>_<name>` となり、モジュール名に含まれるドットはアンダースコアへ変換されます（変換後のシンボル名が衝突した場合は `E1001`）。
WASM 環境では、モジュール名が `tsuzuri`、関数名が `<Module>.<name>` としてインポートされます。到達可能性解析によって実際に呼び出される外部関数のみがインポートセクションに生成され、未使用の extern 宣言や extern を一切含まないプログラムに対して不要なインポートが追加されることはありません。
生成される C ヘッダーには、ホスト側で実装すべき関数のプロトタイプ宣言が出力されます（明示的なリンクシンボル名を指定した extern を除く）。ネイティブビルドにおいては、`--emit object` で出力してホストの C コードと直接リンクするか、あるいはホスト側のオブジェクトファイルや静的ライブラリを `--link`、`-l`、`-L`（またはマニフェスト内 `[native]`）を通じて直接リンクします（Windows の COFF の `--emit object` は、tzroutine・CPU・IO・Net・OS のランタイムを含むプログラムではツールチェーンを問わず `E2002` となるため、`--emit llvm` で出してランタイムを 1 度だけリンクするか、実行ファイル・共有ライブラリを作ってください。ランタイムを要しない object は作れます）。未解決の外部シンボルが残存したまま実行ファイルや共有ライブラリを作成しようとした場合は、未解決のシンボル名（先頭 8 個までと残りの個数）および `--link`・`-l`・`-L`・`[native]` の案内を伴うリンクエラー `E2002` となります。

外部関数の呼び出しは副作用を持つ操作として扱われ、引数式は左から右へと順次評価されます。外部関数をファーストクラスの関数値として扱ったり部分適用したりすることは可能ですが、コンパイラが呼び出しを純粋計算と誤認してデッドコード削除することはありません。なお、コンパイル時定数（`const`）の初期化式の中から外部関数を呼び出すことはできません。
ホスト環境は、共有借用として渡された入力データを変更したり、呼び出し完了後もポインタを不正に保持し続けたりしてはならず、同期呼び出しの実行中のみ安全に読み取ることができます。レコード型の受け渡しには、正規化された一時構造体が使用されます（`@c_layout` レコードは C の配置そのままの一時領域で、`ref` なしの `extern def` の引数と結果は上記の値渡しです）。
`extern` の宣言（関数と `extern type`）の直前に `@trusted [性質...]` を書くと、人がその外部関数の ABI・所有権・寿命の契約を確かめたアノテーションになります（E15）。コンパイラは契約を確かめず、生成コードも変えません。同じ行の性質は `pure`・`no_alloc`・`no_copy`・`no_trap`・`terminates` で、`pure` は `pure def` と契約の条件の純粋性の検査で、`no_alloc`・`no_trap`・`terminates` は対応する効果の表明の検査で、その関数を `extern` の効果の源にしません（性質ごとに独立。性質のないアノテーションはどの検査も緩めない）。`FunctionOrigin.trusted` に性質のビットを持ちます。`extern` でない宣言への付与・未知の性質・重複した性質・`extern type` の性質・アノテーションの重複は `E1037`（`trusted_wrong_target`・`trusted_unknown_property`・`trusted_duplicate_property`・`trusted_type_property`・`trusted_repeated`）です。`@trusted` のない `extern` の関数を `extern` でない関数が参照すると、`--warn untrusted-extern` でルートのパッケージの宣言に、`tsuzuri audit` で全パッケージの宣言に警告 `W1010`（`untrusted_extern`）を出します。`tsuzuri bindgen` は `@trusted` を付けず、生成物の 5 行目に確認を促す注意書きを置きます。ルートパッケージのマニフェストの直接依存に `trusted = true`（`path`・`git`・`version` のいずれでも可。非ルートパッケージの記述は `E2000` `dependency_trusted_not_root`）を指定すると、その直接依存が宣言する `@trusted` なしの `extern`（関数・`extern view`・`extern interface`）は `tsuzuri audit` で `W1010` を抑止され、テキスト報告では `trusted (dependency)`、JSON（`tz-audit/1`）では `"trusted":"dependency"` として記録されます（`--warn untrusted-extern` および `@trusted` の効果性質には影響せず、依存の依存へは伝播しません）。
ネイティブ環境の外部関数宣言（`extern ... def`、リンク名の有無を問わない）の直前には `@last_error` 属性を記述できます（`@trusted @last_error` のように他の属性と任意の順・同一行または別行で併用可能。`@trusted pure` との併用は `E1037` `trusted_pure_last_error`、通常の `def`・`extern type`・`extern view`・データシンボルへの付与は `E0002` `misplaced_last_error_attribute`、引数付きの `@last_error(...)` は `E0002` `last_error_arguments`、重複は `E1008` `last_error_repeated`）。`@last_error` を付けた extern の戻り値型は 2 要素のタプル `R * i32u`（`R` は通常の extern の戻り値として有効な型。C 側が `void` の場合は `unit * i32u`）でなければならず（それ以外は `E1008` `last_error_result_shape`）、C 側の ABI 上の戻り値型や同一シンボルの複数宣言照合には `R` がそのまま使われます（同じシンボルを `@last_error` の有無の両方で宣言可能です）。呼び出し時には引数の評価およびコンパクト文字列の UTF-16 コピーの後、tzroutine のブロッキング境界（`tsuzuri_tz_blocking_enter`〜`_exit`）の内側で直前にスレッド固有のエラー番号を 0 に消去し（Windows は `SetLastError(0)`、Linux は `*__errno_location() = 0`、macOS は `*__error() = 0`）、C 関数の呼び出し直後に同じスレッドから値を読み出して（Windows は `GetLastError()`、POSIX は同じ `errno` アドレスからの読み出し）一時コピーの解放前に `(R の値, エラー番号: i32u)` の組を構築します（`@last_error` を使うプログラムで `GetLastError`・`SetLastError` を明示の extern として併用する場合はそれぞれ `i32 ()`・`void (i32)` に下がるシグネチャでなければ `E1008` `last_error_helper_conflict` となります。WebAssembly ターゲットで到達した場合は `E1008` `abi_native_only` となります）。
所有buffer結果はout descriptorへ書き、`tsuzuri_alloc`で確保した独立領域の所有権をTsuzuriへ移します。借用入力・static領域を所有結果として返してはいけません。
長さ・サイズ積・alignment・WASM範囲・UTF-8を受領時に検査しますが、nativeポインターの実確保元はホストの責任です。ホストはoutの全fieldを初期化します。
ホストはABIを守る信頼境界です。例外unwind・非同期保持・回復不能な失敗からの復帰をTsuzuriのフレーム越しに行いません。例外は 1 つだけで、結果を `Result<R, ObjC.Exception>` と宣言した Objective-C の呼び出しは、ホストが投げた Objective-C のオブジェクトをその呼び出しの地点で受け取って `Error` にします（M05。[Objective-C の例外の境界](#objective-c-の例外の境界)）。この場合もアンワインドするのはホストのフレームだけで、Tsuzuri のフレームはアンワインドしません。
`Parallel.*` のコールバックと tzroutine は、複数のネイティブスレッドから同時に外部関数を呼び出す可能性があるため、ホスト関数側をスレッドセーフ（thread-safe）に実装するか、あるいはそれらの中から呼び出さないように配慮してください（なお、既定の WASM の `Parallel.*` は逐次実行です）。

#### リンク名

`extern "sqrt" def c_sqrt :: f64 -> f64` のようにリンクシンボル名を明示指定することで、`tsuzuri_host_` プレフィックスを付与せずに標準の C 言語シンボル `sqrt` を直接呼び出すことができます。また `extern "env" "host_now" def host_now :: unit -> i64` のように記述すれば、WebAssembly におけるインポートモジュール名とシンボル名を個別に指定できます（ネイティブビルドではシンボル名のみが使用されます）。文字列リテラルが 1 つだけ指定された場合、WASM のモジュール名はデフォルトの `tsuzuri`、インポート名は指定されたシンボル名となります（文字列を 3 つ以上指定することは構文エラー `E0002` となります）。リンク名を指定しない通常の extern 宣言は前述の自動命名規則に従い、IR、ヘッダー、および WASM インポートの形式に影響を与えません。

シンボル名には 255 バイト以下の有効な C 識別子（正規表現 `[A-Za-z_][A-Za-z0-9_]*`）を指定する必要があり、`tz_`、`tsuzuri`、`__` で始まる名前、および生成 IR や同梱ランタイムが内部で使用する予約 C シンボル名（`malloc`、`free`、`write` など）は `E1008` エラーとして拒否されます。WASM モジュール名には `[A-Za-z0-9_.-]` の文字で構成される 1〜255 バイトの文字列を指定し、`tsuzuri_` で始まるプレフィックスは使用できません（`tsuzuri` そのものは許可されます）。
<!-- rule: ABI-012 --><!-- rule: ABI-013 -->
同一のシンボル名を複数の extern 宣言（異なるモジュール間を含む）で別の Tsuzuri 名として宣言できます。ネイティブ環境では、WASM インポートモジュール名、下げた C の引数の個数、およびすべての引数位置と戻り値の C ABI 分類（`I32`: 8〜32-bit 整数と `bool`、`Word64`: `i64`・`i64u`・ポインタ（ハンドル・`ref` レコード・バッファ先頭・コールバック・out 結果）、`F32`: `f32`、`F64`: `f64`、`Void`: `unit` および out 結果）が一致すれば受理され、どれかが異なる場合は最初の宣言位置を伴う `E1008`（`conflicting_extern_declaration`）となります。LLVM IR の外部 `declare` 命令はシンボルごとに 1 行へ正規化され（`ptr` と `i64` が混在する位置は `i64` に統一され、呼び出し側で `ptrtoint`／`inttoptr` が挿入されます。単一宣言や同一 LLVM 型の宣言群では変換は生じません）、WebAssembly ターゲット（および `--emit bindings-js`）では到達する宣言間で Tsuzuri の関数型自体が異なる場合に `E1008` となります。
また、Apple ターゲット（macOS Arm64）では、明示のリンク名を持つ `extern "sym" def` および C データシンボル（`Maybe<T>` / `Maybe<H>` を返すもの）の直前に `@weak` 属性を記述できます（M17）。シンボルは Mach-O の weak import（`declare extern_weak` / `extern_weak global`）として出力され、関数の呼び出し地点では非 Null 検査を行い、実行環境でシンボルが不在（`NULL`）だった場合は `Tsuzuri runtime: the weak symbol '<sym>' is not available on this system` を出力して `TrapKind::Assert` でトラップします（効果 `trap` を持ち、`@trusted no_trap` との併用は `E1037` `trusted_no_trap_weak`）。データシンボルでは不在のときトラップせず `Maybe.None` を返します。Apple 以外のネイティブターゲットで到達した場合は `E1008`（`abi_apple_only`）、WASM では `E1008`（`abi_native_only`）となります。
また、macOS および Linux ターゲットでは、単一のリンク名文字列に続けて `extern "sym" view def f :: unit -> T`（大域データシンボルのその時点の値を読む。`T` は C スカラー、`extern type copy H`、`Maybe<H>`、またはビューレコード）および `extern "sym" address def f :: unit -> H`（シンボルのアドレス自体を `extern type copy H` または `ExternAddr` として得る。`@weak` 併用時は `Maybe<H>` / `Maybe<ExternAddr>`。`address` はリンク名直後のみの文脈キーワード）を宣言できます（M06 / NS07）。これらは `()` を与えた直接呼び出しでのみ使用でき、シンボルごとに 1 行の `@sym = external global [0 x i8]` へ下がります（同じシンボルの値読み取り宣言は `T` が一致すれば共存でき、値読み取りとアドレス取得も共存できますが、関数の `extern` や生成 `declare` とは `conflicting_extern_declaration` で衝突します。Windows で到達した場合は `E1008` `data_symbol_target`、WASM では `abi_native_only` となります）。アドレスを受け取る通常の `extern view def`（`ExternAddr -> R` / `ExternAddr -> ref R -> unit`）では、opt-in モジュール `ExternAddr`（`ExternAddr.of_i64`・`of_i64u` で `0` を `None` に弾いて構築し、`to_i64`・`to_i64u`・`offset` を提供する非ゼロ 64-bit アドレス値型。`Default` は持たない）を第 1 引数に渡し、呼び出し地点でアライメント検査後に C 構造体のフィールド単位コピーを行います（生の `i64` を第 1 引数に書いた場合は `E1008` `extern_view_signature`、リンク名を書いた場合は `E0002` `extern_view_link_name` となります）。

#### オペークハンドル

`extern type Counter` のように宣言することで、ホスト環境が管理・所有するオペークなリソースポインタを指すハンドル型を定義できます（モジュール内限定の `private extern type` も定義可能です）。型引数、型本体、およびリンク名を持つことはできず（`E0002`）、名前解決や修飾規則は通常のレコード型と同様のルールに従います（同名重複は `E1001`）。
Tsuzuri コード内でハンドル型の値を直接構築するリテラル構文は存在せず、extern 関数の戻り値として受け取るか、または export 関数の実引数としてホスト側から渡されることによってのみ取得できます。修飾のないハンドル型は Copy でも Clone でもありません。値渡しは常に所有権の移動（move）となり、移動後に元の変数を使用しようとすると `E1012` エラーとなります。また `ref` を前置することで共有借用として安全に参照できます。修飾のないハンドル値を通常の関数値に捕捉（キャプチャ）することは禁止されており（`E1005`）、`Eq` や `Display` 型クラスのインスタンスも持ちません。
<!-- rule: ABI-011 -->
ホストが所有権を渡さない識別子（Win32 の `HWND`・`HINSTANCE`・`HICON`・ストックオブジェクトのハンドルなど）には、`extern type copy Hwnd`（または `private extern type copy Hwnd`）と書けます。また、受け取った OS スレッドに結び付くハンドル（Win32 GDI の `HDC`、OpenGL コンテキストなど）には、`extern type local Hdc`（または `private extern type local Hdc`）と書けます。`type` の直後の識別子が `copy` または `local` で、同じ行にさらに識別子が続くときだけ修飾として読まれます（予約語ではなく、`extern type copy` や `extern type local` だけの行は型 `copy`／`local` の宣言のままです。修飾を 2 つ並べると `E0002` の `extern_type_modifier_conflict`）。`copy` ハンドルは `Copy`・`Capture`・`Send`・`Sync` を満たし、値渡しで複製され、再利用できる関数値や `tzroutine { }` に捕捉でき、`Routine.scope` や `Arc<H>` で共有できます。一方、`local` ハンドルは `Copy`・`Capture`・`Send`・`Sync` のいずれも満たさず、さらに `local` ハンドル（共有借用 `ref H` や `Maybe<H>` を含む）を触る関数は効果 `pinned` を持ちます。`pinned` な関数は直接呼び出し、スレッドを固定する境界（`Routine.with_locked_thread`、`ObjC.pool`、`FnPtr.of`、コールバック `extern`）、および同期のロック・セルヘルパー（`Mutex.with_lock`・`RwMutex.with_read`・`RwMutex.with_write`・`OnceValue.get`・`Cond.wait_with`・`Anchor.read`・`Anchor.update`）の関数引数にだけ置け、別の tzroutine／ワーカーでの開始（`E1013` `pinned_code_spawned`）や一般の関数値・`Dyn.of` へのラップ（`E1013` `pinned_function_value`）はコンパイル時に拒否されます。いずれも drop glue や `Eq`・`Display`・`Hash` のインスタンスは持たず、`pure def` の `own` 引数や `Domain.run`、`const`（`E1026`）では通常のハンドルと同じくプレーンデータとは扱われません。解放関数を持つハンドルに `copy` を付けると二重解放になるため、所有しない識別子には `copy`、スレッド固定の所有ハンドルには `local` を使い分けてください。

プロセスのメインスレッドでしか使えないハンドル（AppKit のウィンドウやビューなど）には、`extern type main Window`（または `private extern type main Window`）と書けます（M09）。`main` も `copy`・`local` と同じ規則の文脈キーワードで、`copy`・`local`・`main` のうち 2 つを並べると `E0002` の `extern_type_modifier_conflict` です。`main` ハンドルは `local` ハンドルと同じく `Copy`・`Capture`・`Send`・`Sync` のいずれも満たさず、触る関数は効果 `pinned` に加えて効果 `main_thread` を持ちます。`main_thread` は `pinned` と違い、`Routine.with_locked_thread`（と `ObjC.pool`）で止まりません（固定する先は呼んだ OS スレッドで、tzroutine の中ではワーカーのスレッドだからです）。`main_thread` な関数は次の場所でだけ使えます。

- 関数値を通らない直接の呼び出しでたどれる、実行ファイルの `main`（とトップレベルのコード）の本体。`main` の中の `Routine.with_locked_thread`・`ObjC.pool` と、同期のロック・セルヘルパー（`Mutex.with_lock` など）の関数引数も含みます。
- `MainThread.post`・`MainThread.after` に `Owned.function` でじかに渡した関数の本体。メインスレッドで呼ばれることが決まっているので、検査はありません。
- コールバック `extern` の関数引数、`FnPtr.of`、`export def`、`test`、`bench`、ライブラリ出力の `tsuzuri_main` の本体。どのスレッドから呼ばれるかをコンパイル時に決められないので、これらの入口のラッパーだけが、本体を呼ぶ前に呼んだスレッドを調べます。メインスレッドでなければ `Tsuzuri runtime: a callback that uses main-thread handles was called on another thread` を標準エラーに書いてトラップします。本体が `main_thread` を持たないラッパーには検査を入れません。

tzroutine の本体、`Routine.go`・`WaitGroup.go`・`ErrGroup.go`・`Job.spawn`・`Routine.scope`・`Time.after_func`・`Context.after_func`・`Parallel.*` の関数引数で始めると `E1013` `main_thread_code_spawned`（tzroutine の中の `Routine.with_locked_thread` を通しても同じ）、それ以外の位置で関数値にすると `E1013` `main_thread_function_value` です。同じ関数値に `pinned_code_spawned`・`pinned_function_value` は重ねて出しません。入口の検査は Apple の target でだけ下げられます。検査が要るプログラムは、ほかの native の target では `E2002` `platform_unsupported_api`、WebAssembly では `E2000` `wasm_main_thread_unsupported` です（`--emit llvm` は native のどの target でも出せます）。`main` ハンドルを `main` の本体でだけ使い、検査の要る入口を持たないプログラムは、どの target でも作れます。
ハンドル値はスコープを抜けて破棄される際、コンパイラによって自動でデストラクタが実行されることはありません（drop glue なし）。リソースの解放は、利用者がハンドル値をクローズ用の extern 関数へ値渡しで引き渡すことによって明示的に行います。明示的なクローズを怠った場合はホストリソースのメモリリークとなります。
スコープ終了時にリソースを確実に自動クローズさせたい場合は、修飾のないハンドル値を record 型でラップしたうえで `instance Drop` を実装し、その `drop` メソッド内部から借用参照を受け取るクローズ用 extern 関数を呼び出す設計パターンを採用してください（詳細は [利用者定義の解放](#利用者定義の解放drop) 参照）。

C 言語 ABI においてハンドル型を配置できる場所は、extern 関数（値 `H`、共有借用 `ref H`、ネイティブの `Maybe<H>`・`Maybe<ref H>`、およびネイティブの `extern type copy` ハンドルに対する `ref mut CopyH`）、`export def` 関数（値 `H`、共有借用 `ref H`、およびネイティブの `Maybe<H>`・`Maybe<ref H>`）、およびコールバック関数の引数位置（値 `H` または共有借用 `ref H`。さらにネイティブのコールバック関数の引数では `Maybe<H>`・`Maybe<ref H>`）、ならびに extern 関数および `export def` 関数の戻り値位置（値 `H`、およびネイティブの `Maybe<H>`）に限定されます。ABI 境界のレコードのフィールド型、バッファの要素型、あるいは `copy` でないハンドルの可変借用 `ref mut H` として配置した場合は `E1008` エラーとなります。なお、ABI 境界以外の通常の Tsuzuri コード内であれば、レコード、union、配列、`Maybe` の内部へ自由に格納可能です。
ネイティブ環境におけるハンドル値（`H` および `ref H`）は**常に非 Null ポインタ**（LLVM `ptr != null`）であるという不変条件を持ちます。非 `Maybe` の `H` を返す `extern def` に C 側が `NULL` を返した場合、ならびに `export def` や静的コールバックの非 `Maybe` 引数 `H`・`ref H` にホスト側が `NULL` を渡した場合は、境界で即座に `null extern handle`（`TrapKind::NullHandle`）でトラップします（`--trap-mode return` ではステータス `1` として返り、C#・Python・C++ の生成バインディングでも呼び出し前後に `0`／`None`／`nullptr` を例外で拒否します）。この非 Null 不変条件により、ネイティブ環境での `Maybe<H>`（および同じ形の 2 ケース共用体）はタグを持たない単一の `ptr`（`Niche::NullPointer`、`None` = `null`、`Some h` = `h`、8 バイト）として表現され、`Some(NULL)` が生じることはありません。一方、wasm32／wasm64 環境ではハンドルはホスト側のテーブル番号（JavaScript 上では `0` も有効値となり得る整数）であるため、非 Null 検査も NULL niche も行われず従来どおりタグ付き共用体として扱われます。`ref H` の場合であっても、ポインタへのポインタではなくハンドル値そのものがホストへ受け渡されます。生成される C ヘッダーには、プロトタイプ宣言に先立って `typedef struct tz_handle_<長さ付き修飾名>_s *tz_handle_<…>;` という型定義が、ガード `TSUZURI_HANDLE_tz_handle_<…>` の中に 1 回だけ出力されます（同じハンドルを使う複数のライブラリのヘッダーを一緒に読んでも、定義は翻訳単位に 1 つです）。

#### コールバック

`extern def` の引数には、高階関数と同様に関数型を指定することが可能です（例: `extern "apply_twice" def apply_twice :: (i64 -> i64) -> i64 -> i64`）。コールバック関数の引数として許容される型はスカラー型、ハンドル型、ハンドルの共有借用 `ref H`、およびネイティブ環境での `Maybe<H>`・`Maybe<ref H>`・インターフェースの借用（`ref J`・`Maybe<ref J>`）・スカラーまたは `copy` ハンドルの可変借用 `ref mut T`・`@c_layout` レコードの参照（`ref R`・`ref mut R`）および値渡し `R`・配列スライス（`ref [T]`・`ref mut [T]`・`ref [R]`・`ref mut [R]`、`R` は `@c_layout` レコード）です（`unit` は唯一の引数としてのみ指定可能であり、C 側では引数なしとして扱われます）。戻り値型はスカラー型・`unit`・ネイティブ環境での `Result<J, i32>`・`Result<Maybe<J>, i32>`（末尾出力ポインター `void **` と `HRESULT` 返却）・`@c_layout` レコードの値返し `R` です。W26 で拡張されたネイティブ専用の型（`ref J`・`Maybe<ref J>`・`ref mut`・`Result`・`@c_layout` レコード・配列バッファ）を含むコールバックに WebAssembly ターゲットで到達した場合は `E1008`（`abi_native_only`）となります。未対応のバッファ型、`@c_layout` でないレコード型、入れ子の関数型、および所有インターフェース値 `J` の引数や非対応の可変借用をコールバックのシグネチャに含めることは `E1008` エラーとなります。
コールバックを受け取る extern 関数は、すべての引数を指定した直接呼び出しでのみ使用可能であり、extern 関数自体を関数値として扱ったり部分適用したりすることはできません（`E1008`）。コールバック以外の共有借用引数には、通常の `extern` と同様に一時値（文字列リテラル、`$"..."`、関数呼び出しの結果、定数、レコード・配列リテラルなど）を直接渡すことができ、呼び出しの間だけ一時領域に置いて借用し、呼び出し完了後に解放されます。また、コールバック引数の位置に渡せる実引数は、型パラメーターを持たないトップレベルのユーザー定義関数の名前に厳格に限定されます。ラムダ式、部分適用された関数、ローカル束縛変数、変数を捕捉した関数、標準ライブラリ関数、組み込み関数、および別の extern 関数をコールバックとして渡すことは `E1008` エラーとなります。
実引数として渡されるのは実行時に評価される値オブジェクトではなく静的な関数シンボル名であるため、関数呼び出し時に副作用や動的メモリ確保が発生することはありません。ホスト側は、関数ごとに生成される内部用 C ABI ラッパー関数への関数ポインタを受け取ります。クロージャ変数の捕捉を持たないため、寿命やコンテキストの複雑な契約オーバーヘッドは生じません。
wasm32 環境では、ラッパー関数が関数テーブル（`__indirect_function_table`）のインデックス（数値）としてホストへ渡され、コールバックを使用するプログラムにおいてのみこのテーブルがエクスポートされます。
ラッパー関数は名前のない `export def` と同様の規約で呼び出すことができ、再入呼び出し（reentrant call）にも対応しています。コールバックの実行中にトラップが発生した場合の挙動は言語通常のトラップと同一です（ネイティブではプロセス異常終了、WASM では `WebAssembly.RuntimeError` がホスト側のスタックフレームを貫通して export 呼び出し元へ伝播します）。なお、トラップ発生後の WASM インスタンスをそのまま使い続けることは禁止されています。
ネイティブ環境においては、同一スレッドからの同期的呼び出しおよび再入呼び出しに加え、ホスト側が独自に生成した別スレッドからコールバックを呼び出す構成や、複数のホストスレッドから同時に export 関数を呼び出す構成についても安全性が検証されています。ネイティブ実行ファイルでは `main` が実行されている間であれば、呼び出し元の `extern` 関数がリターンした後にホスト側が保持した関数ポインタ（または `FnPtr.of` で作成した `FnPtr<F>`）を呼び出すことができ、ランタイム未参加のホストスレッドから呼ばれた場合はその呼び出しの間だけ一時コンテキストで実行されます。`main` がリターンした後にコールバックが呼ばれた場合は `Tsuzuri runtime: a callback was called after main returned; stop the timers, threads and windows that call it before main returns` を報告して即座にトラップします（ライブラリ出力ではプロセスの寿命の間有効です）。コールバック内部からアプリケーション状態を参照・更新する際は世代つきトークンの `Anchor<T>` を使用します。WASM インスタンスはシングルスレッド環境での使用を前提とし、import の呼び出しが返った後はコールバックが無効化されます。

#### リンク入力

`build`（`--emit exe` および `--emit shared`）、`run`、ネイティブの `test`（`--doc` を除く）・`bench`、および `script`（スクリプトファイルより前に置いたオプション）の各コマンドにおいて、外部ライブラリをリンクするための CLI オプションとして `--link PATH`（オブジェクトファイルまたは静的ライブラリ）、`-l NAME`（システムライブラリ名。`lib` プレフィックスおよび拡張子を除く）、`-L DIR`（`-l` の探索ディレクトリ）、および macOS ターゲット専用の `--framework NAME`（framework 名。`.framework` 接尾辞やパスを除く）、`-F DIR`（framework の探索ディレクトリ）、`--rpath PATH`（`LC_RPATH`）が用意されています。これらは独立したオプションとして複数回指定可能です（合計最大 256 個まで）。
また、ルートパッケージの `Tsuzuri.toml` 内の `[native]` セクション（`link`、`libraries`、`search`、`frameworks`、`framework_search`、`rpath` の各キー。それぞれ文字列の配列で指定し、`rpath` 以外のパスはパッケージルートからの相対パス。`link` はリンクするオブジェクトまたは静的ライブラリの相対パス）でも同一のリンク入力を宣言でき、CLI での指定よりも先行して適用されます（マニフェスト内の `frameworks`・`framework_search`・`rpath` は macOS 以外のターゲットでは無視され、CLI の 3 オプションは macOS 以外のターゲットで `E2000` `option_unsupported_platform` となります）。なお、オブジェクトや静的ライブラリ以外のファイルもそのまま Clang に渡されるため、Clang が拡張子で扱いを決めますが（C のソースはその場でコンパイルされますが、オプションは決まっておらず検証していません）、オブジェクトまたは静的ライブラリにしてから渡してください。同梱ツールチェーンで framework をリンクする際は `xcrun --show-sdk-path` から macOS SDK の `-F`・`-L` を補います（見つからない場合は `E2002` `macos_sdk_not_found`）。
依存パッケージ側の `[native]` セクションについては、ルートパッケージの `[dependencies]` において `lib1 = { path = "lib1", native = true }` のように `native = true` フラグを付与して明示的に許可した直接依存パッケージの記述のみが有効となります。許可のない依存パッケージの指定や、間接依存パッケージによる指定は `E2000` エラーとなります。許可された依存パッケージのライブラリパスは、その依存パッケージのルートからの相対パスとして解釈され、ルートパッケージの指定の後に続いて安全に連結されます。
これらのリンク指定はネイティブの `build`（`--emit exe`・`--emit shared`）、`run`、`test`（`--doc` を除く）、`bench`、`script` コマンドでのみ有効であり、wasm32、wasm64、実行ファイルと共有ライブラリ以外の `--emit` 指定、`test --doc`、`check`、`fmt` の各実行時においては `E2000` エラーとなります（なお、マニフェスト内の `[native]` はこれらの非対象ターゲットでは安全に無視されます）。指定されたパスが読み取れない場合は `E2001`、出力ファイルパスが入力パスと同一である場合は `E2003`、同一入力の重複指定や不正な `-l` 名は `E2000` エラーを報告します。
リンク入力は、Clang の既存引数（ランタイムおよび `-pthread` を含む）の直後に、`-L`、ライブラリパス、`-l` の順序で追加されます。静的ライブラリを指定する場合は、そのライブラリ内のシンボルを参照しているオブジェクトファイルよりも後ろの順序になるよう `--link` を指定してください。なお、ビルドキャッシュは外部ライブラリファイルの内容ハッシュを追跡できないため、リンク入力が指定されている間はビルドキャッシュの使用を安全に迂回します。
また、明示のリンク名を持つ `extern "symbol" def`（および `extern "module" "symbol" def`）や C データシンボルの直前には `@link("名前")` または `@link(framework = "名前")` 属性を 1 つ記述できます（W17 / M20）。そのシンボルが最終の IR に到達したときだけ、Tsuzuri がリンクするネイティブ出力（`build --emit exe`・`shared`、`run`、`test`、`bench`）でリンク入力の後ろに `-l<名前>` または macOS の `-framework <名前>` が追加されます（`-l` / `--framework` や `[native]` と重複する場合は 1 つに統合し、合計 256 の上限には含め、ビルドキャッシュは維持します）。Windows ターゲットでは `@link("名前")` を持つシンボルの宣言は `declare dllimport` になります。`extern class`（`export` でないもの。本体の有無を問いません）の直前にも書け、そのときのシンボルはクラスオブジェクトの `OBJC_CLASS_$_<実行時名>` で、クラスメソッドの送信や `ObjC.downcast` がクラスオブジェクトを読むと到達します（M24。クラスを型として使うだけでは到達しません）。`extern class export`（プログラムがクラスを定義します）・`extern category`・`extern protocol` はリンクするシンボルを持たないので、その前の `@link` は `E0002` `misplaced_link_attribute` です。`@link` は git・registry パッケージを含む任意のパッケージに記述でき、`tsuzuri audit` の `extern` 行（クラスの行を含みます）に `link <名前>` または `link framework <名前>`（JSON では `"link"` / `"framework"`）として出力されます。`@link(framework = ...)` に macOS 以外のネイティブターゲットで到達した場合は `E2000`（`link_framework_target`）、WebAssembly ターゲットのビルドで到達した場合は `E2000`（`link_attribute_wasm`）となります。到達した `extern class` は Objective-C の使用なので、macOS 以外のターゲットでは先に `E1008` `abi_apple_only`・`abi_native_only` になります。

#### C ヘッダーからの生成

`tsuzuri bindgen header.h -o Module.tz [--include-dir DIR]... [--buffer F:P:L]... [--consume F:P]... [--nonnull F:T]... [--json]` は、C のヘッダーを Clang（`TSUZURI_CLANG`、`-x c -std=gnu17`）の JSON AST と前処理結果（`-E -dD` と `-E -dM`）として読み、ヘッダー自身の宣言から、リンク名付きの `extern "symbol" def`、`const`、スカラーレコード、`extern type`、型別名を持つモジュール `Module` を書き出します。`#include` 先の宣言とマクロは出力しません（`--include-dir` は include の解決にだけ使われます）。C の ABI が上記のホスト ABI と一致すると確かめられる宣言だけを生成し、それ以外は推測で変換せず、その位置に `// skipped <C の名前>: <理由>` の行を残して警告 `W2002` を報告します。生成は決定的で、出力の先頭にはマーカー `// Generated by tsuzuri bindgen. Do not edit.`、ヘッダーのファイル名と SHA-256、Clang の版、ターゲット、指定した注釈（`// options:`）を記録します。
macOS の対応は Apple Silicon（Arm64）だけです。`clang -dumpmachine` が Intel macOS を示した場合も、Windows・32-bit の場合と同じく `E2002` で拒否します。以下の LP64 の説明は Linux x64/Arm64 と macOS Arm64 を対象とします。
型は Clang が表記した型名（`qualType`）を typedef 展開（最大 32 段）してから固定の表と完全一致で照合します。desugar した表記は typedef の属性を落とすので使わず、読めない表記（`typeof` など）は変換しません。対応するターゲットは 64-bit の LP64（Linux x64/Arm64 と macOS Arm64）だけで、それ以外の `clang -dumpmachine` は `E2002` です。引数では `_Bool` が `bool`、`signed char`／`unsigned char` が `i8`／`i8u`、`short`／`unsigned short` が `i16`／`i16u`、`int`／`unsigned int` が `i32`／`i32u`、`long`／`long long` が `i64`、`unsigned long`／`unsigned long long` が `i64u`、`float`／`double` が `f32`／`f64` になり、全定数が `i32` に収まり固定の基底型を持たない enum は `i32` になります。enum・typedef・struct・フィールドが、配置を変えないと分かっている属性（availability、`deprecated`、`unused`、`visibility`、`flag_enum`、`enum_extensibility`、Swift と Objective-C の注釈など）以外の属性（`packed`、`aligned`、`mode`、`#pragma pack`、`randomize_layout` など）を持つと、その型は変換しません。C から Tsuzuri へ渡る `_Bool`（結果とコールバックの引数）は `i8u` にし（C が保証するのは下位 8 bit だけなので）、`void` の結果は `unit` にします。符号が環境依存の無修飾の `char`、`long double`、`__int128`、`_Float16`、複素数、ベクトル、配列、値渡し・値返しの struct と union、下記以外のポインターは変換しません。
本ヘッダーで名前付きで完全に定義され、すべてのフィールドが 32-bit／64-bit の整数、`f32`、`f64`、`i32` の enum で、bit-field と上記の属性を持たない struct は `record` になり、`const struct TAG *` の引数だけが `Maybe<ref Record>`（非 Null 指定があれば `ref Record`）になります（`const` のない struct ポインターは、ホストが一時的なコピーへ書き込みうるので変換しません）。enum の定数は `const NAME: i32 = 値` になり、値は Clang の定数式（暗黙の整数変換を含む）か、直前の値 + 1 から求めます。スカラーへ解決される typedef は `type Name = T` になります。Clang は無名の struct・union・enum に名前を付ける typedef（`typedef struct { ... } S;`）の型を `struct S` と表記しますが、tag の `struct S` とは C の別の名前空間にある別の型です。そのため無名の struct・union の typedef は展開せず（tag を付ければ変換できます）、無名の enum の typedef は、同じ名前の enum の tag（struct の中で宣言されたものを含む）があればその tag とともに変換しません。この判定と出力は、typedef の AST の形が違う Clang 21 と Clang 23 で同じです。
ヘッダー自身の object-like マクロのうち、置換列が 1 つの整数リテラル（10・16・8・2 進、接尾辞 `u`・`l`・`ll` とその組み合わせ、外側の括弧と単項マイナスを許す）のものは、C の整数定数の型の規則を LP64 に当てはめて `const` になります（`int` → `i32`、`unsigned int` → `i32u`、`long`・`long long` → `i64`、`unsigned long`・`unsigned long long` → `i64u`。単項マイナスはその型で計算し、`(-1u)` は `4294967295` の `i32u`）。値が 64 bit に収まらないもの、接尾辞 `u` なしで符号付き 64 bit に収まらない 10 進数、C として不正なリテラル（`09` など）は `W2002` です。浮動小数点、式、文字列、関数形式のマクロは何も出しません。マクロの位置は `-E -dD` の行マーカーから求め、`#undef` や後の再定義を反映します。`-E -dD` は `#pragma push_macro`／`pop_macro` を示さないので、ヘッダーの終わりの定義（`-E -dM`）と置換列が一致するものだけを生成し、一致しない整数リテラルのマクロは `W2002` です。
ヘッダーが最初に宣言し、翻訳単位のどこでも定義されない struct（`struct ctx;` だけのオペークな struct）は `extern type` になります。ポインターの Nullability は、(1) `_Nullable`／`_Nullable_result` があれば Nullable（同じ位置に `--nonnull` があれば `E2000`）、(2) `--nonnull FUNCTION:TARGET`（`TARGET` は引数名・1 始まりの引数位置・`return`）があれば Nonnull、(3) `_Nonnull` または関数の `__attribute__((nonnull))`／`returns_nonnull` があれば Nonnull、(4) 注釈なしまたは `_Null_unspecified` は既定で Nullable と判定されます。オペーク struct へのポインターの引数（`const` の有無を問わない）とコールバックの引数は共有借用（Nonnull なら `ref H`、Nullable なら `Maybe<ref H>`）、`const` のないポインターの結果は呼び出し側が所有するハンドル（Nonnull なら `H`、Nullable なら `Maybe<H>`）です。`const` へのポインターの結果、ポインターへのポインター、フィールドの中のハンドルは変換しません。`--consume FUNCTION:PARAMETER` を指定した引数は所有権のムーブ（Nonnull なら `H`、Nullable なら `Maybe<H>`）になり、その後の使用は `E1012` で拒否されます（解放する関数に指定します）。存在しない関数・引数、ポインター変換対象でない位置、`--buffer` との重複指定は `E2000` です。
関数ポインターの引数は、引数が上記の表のスカラーかオペーク struct へのポインター、結果がスカラーか `void` のとき、上記のコールバックの型 `(P1 -> ... -> R)` になります（引数なしは `(unit -> R)`）。`void *` を含む関数ポインター、可変長引数、プロトタイプなし、ポインターを返すもの、入れ子の関数ポインター、block、呼び出し規約の属性を持つものは変換しません。
`--buffer FUNCTION:POINTER:LENGTH`（引数は C の名前か 1 始まりの位置）は、ポインターとその直後の長さの 2 引数を 1 つの `ref [T]` にします。上記の buffer の ABI は要素へのポインターと `int64_t` の要素数をこの順に渡すので、ポインターは `const` な要素（`long`・`long long` は `[i64]`、`double` は `[f64]`、`unsigned char`・`char`・`void` は `[ubyte]`）へのポインター、長さは直後の 64-bit 整数（`size_t` を含む）でなければならず、それ以外は `W2002` です。長さは要素の数（`void` ならバイト数）として渡ります。空の配列は NULL と長さ 0 で渡ることがあります。注釈がヘッダーにない関数・引数を指す、同じ引数を 2 回指す場合は `E2000` です。
名前は、関数とフィールドを snake_case（`glClearColor` → `gl_clear_color`）、レコード・オペークな struct・型別名を PascalCase（`point_t` → `PointT`）にし、enum の定数とマクロは C の名前のままにします。予約語、`_`、修飾なしの組み込み関数名（`sqrt`、`abs` など）、予約された型名（`Vec`、組み込みクラス名など）には末尾に `_` を付けます。名前の衝突、ASCII の C 識別子でない名前、リンク名の規則（`tz_`・`tsuzuri`・`__` の接頭辞とランタイムの予約名）に反するシンボル、static・inline・可変長引数・プロトタイプなしの関数、asm ラベルや overloadable でシンボルが C の名前と異なる関数、呼び出し規約を変える属性を持つ関数、`returns_twice` の関数、macOS Arm64 でスタックに 2 つ連続して並ぶ `_Bool` または 8・16 ビット整数引数を持つ関数やコールバック（C は詰めて配置する一方、ホスト ABI は 32 ビットへ拡張するため位置がずれる。手書きの `extern def` でも同じずれが生じるため、C の関数で包んで渡すことだけを勧めます）、大域変数は `W2002` で省きます。
既存の出力は、1 行目がマーカーのファイルだけを上書きします。手書きのファイル、シンボリックリンク、ディレクトリ、ヘッダー自身への出力は `E2003` です。

#### win32metadata（`.winmd`）からの生成

`tsuzuri bindgen --winmd FILE --api LIST -o DIR [--json]` は、`Windows.Win32.winmd`（ECMA-335 メタデータ、最大 256 MiB）を Clang を介さず直接読み取り、`--api LIST` で列挙した API とそのシグネチャ・フィールド・基底インターフェースが推移的に参照する型の依存クロージャ（最大 65,536 件、超過は `E1017` `bindgen_api_limit`）を、Windows x86-64 / AArch64 向けの型付き FFI モジュール群として出力ディレクトリ `DIR` 配下に生成します（W27）。C ヘッダー引数や `--include-dir`・`--buffer`・`--consume`・`--nonnull` とは併用できません（`E2000` `bindgen_argument_error`）。

- **許可リスト（`--api`）**: 1 行 1 項目（`#` 以降コメント、空行無視）。完全名（`CreateWindowExW`、`WNDCLASSEXW`、`Windows.Win32.UI.Shell.IShellItem`）、接頭辞ワイルドカード（`WM_*`。定数と関数のみ対象）、名前空間ワイルドカード（`Windows.Win32.UI.Shell.*`）を受け付けます。形式誤りまたは 1 件も一致しない項目は `E2000`（`bindgen_unknown_api`）です。定数は依存クロージャで自動追加されず、明示した項目のみ出力します。
- **出力配置と名前**: `Windows.Win32.` 以降の最後の要素をモジュール名、その前をサブディレクトリとして 1 名前空間 = 1 ファイル（例: `Windows.Win32.UI.WindowsAndMessaging` → `UI/WindowsAndMessaging.tz`）を出力します。モジュール名が `std` の予約モジュール名（`Com`・`IO`・`Time` など）と一致する場合は末尾に `_` を付与します（`System/Com_.tz`）。出力全体で名前空間参照が内側の生成モジュールに衝突する場合は `E2002`（`bindgen_ambiguous_module`）で停止します。命名規則は C ヘッダー生成と同一（関数・フィールド・メソッドは snake_case、型は PascalCase、定数は元の名前、COM 継承連鎖の同名メソッドは派生側に `_2`・`_3` を付与）です。
- **マッピングとスキップ**: `Apis` 関数は `@link`（`api-ms-win-*` 含む）および `SupportsLastError` 時の `@last_error`（`R * i32u`）付き `extern "<EntryPoint>" def` に出力し、`BOOL`/`HRESULT`/`NTSTATUS` → `i32`、`BOOLEAN` → `i8u`、`WCHAR` → `i16u`、`LPARAM`/`LONG_PTR`/`INT_PTR`/`void*` → `i64`、`WPARAM`/`UINT_PTR`/`ULONG_PTR` → `i64u`、`[Const] PWSTR` → `ref ZString`（`[Optional]` 時は `Maybe<ref ZString>`）、`[Out]` + `NativeArrayInfo` バッファ → `ref mut [i16u]` / `ref [T]` / `ref mut [T]` + `@count`、`[NativeTypedef]` ハンドル → `extern type copy`（スレッド束縛ハンドル `HDC`・`HGLRC`・`HDESK`・`HWINSTA` は `extern type local` とし非消費引数は `ref H` / `Maybe<ref H>`・解放関数は所有消費 `H` / `Maybe<H>`、`[RAIIFree("F")]` で 1 引数解放関数が利用可能な `copy` ハンドルには `Owned<H>` + `Drop` ラッパーを生成、`[InvalidHandleValue(0)]` のみまたは `[Optional]` は `Maybe<H>`）、順次構造体 → `@c_layout` / `@c_layout(pack = N)`（固定長配列 `[T; N]`、`FnPtr<F>`、`Maybe<ref ZString>`、値渡し・値返し対応、メッセージ `lParam` 構造体 `NMHDR`・`MINMAXINFO` 等には `ExternAddr` を取る `extern view def read_*`/`write_*` を生成）、COM インターフェース → `extern interface`（IID `00000000-0000-0000-c000-000000000046` の `IUnknown` は生成せず `Com.IUnknown` へマッピング、`[Out]` インターフェース・`PWSTR*`・`REFIID`+`[ComOutPtr] void**` は `Result<J, i32>` / `Result<ZString, i32>` / `Com.Iid<Com.IUnknown>` へマッピング、1 メソッドでもマッピング不能ならスロットずれ防止のためインターフェース全体をスキップ）、コクラスおよび GUID 定数 → `const ...: string = "<guid>"` とします。ANSI 変種（`PSTR`・`[Ansi]`）、union（`ExplicitLayout`・`FieldLayout`）、x64/Arm64 非両立（`SupportedArchitecture`）、`INVALID_HANDLE_VALUE`（`-1`）戻り値、長さ不明ポインター、文字列定数などは推測せず `// skipped <名前>: <理由>` と警告 `W2002` を出力します。
- **信頼と出力保護**: 生成宣言には `@trusted` を付与しません（先頭コメントに注意書きを記載）。出力は決定的で、1 行目が `MARKER` の `.tz` ファイルのみ上書きし、手書きファイル等への上書きは `E2003`（`bindgen_output_not_generated`）で停止します。許可リストから外れた古い生成 `.tz` ファイル（`MARKER` 付き）は自動削除します。破損・切り詰められた `.winmd` は `E2002`（`winmd_unreadable`）でパニックせず報告します。

#### Objective-C のヘッダーからの生成

`tsuzuri bindgen --objc --framework NAME [--framework NAME]... --api LIST -o DIR [-F DIR]... [--min-version X.Y] [--json]`（M07。macOS のホストだけ）は、開発者の手元の macOS SDK の framework のヘッダーを Clang で読み、`--api LIST` に列挙した API とその依存クロージャを、下の [Objective-C のクラスとメッセージ送信](#objective-c-のクラスとメッセージ送信) の型付きの宣言として、framework ごとのモジュール（`DIR/AppKit.tz`・`DIR/Foundation.tz` など）に書き出します。SDK もその宣言も Tsuzuri には同梱せず、生成物は `-o` に指定した場所にだけ書きます。生成物を配るときの SDK の利用条件の確認は、配る側の責務です。

- **引数**: `--framework`（M20 と同じ framework の名前。繰り返し可）・`--api`・`-o` は必須です。C のヘッダーの位置引数、`--include-dir`・`--buffer`・`--consume`・`--nonnull`・`--winmd` とは同時に書けません（`E2000` `bindgen_argument_error`）。`-F DIR` は framework を探すディレクトリを足します。`--min-version` は弱い import の判定と Clang の `-target arm64-apple-macosx<版>` に使い、無ければ `MACOSX_DEPLOYMENT_TARGET`、それも無ければ `12.0` です（12.0 より前や形の誤りは `E2000`）。`-o` がファイルなら `E2000`、framework が SDK の `System/Library/Frameworks` と `-F` のどちらにも無ければ `E2000` `bindgen_unknown_framework`、macOS でないホストや `xcrun` が SDK を返さないときは `E2002` `bindgen_apple_sdk_missing` です。SDK は `xcrun --show-sdk-path` で探し（`SDKROOT` は `xcrun` が読みます）、Clang は `TSUZURI_CLANG`、無ければ `xcrun --find clang`（SDK と組の Command Line Tools か Xcode の Clang）です。配布物の `tsuzuri-clang` は sysroot を使えないので使いません。生成物の対象は `arm64-apple-macosx` だけです。
- **読み方**: 一時の `.m` に `#import <NAME/NAME.h>` を並べ、`clang -x objective-c -fobjc-arc -fsyntax-only -Xclang -ast-dump=json` の出力を流しのまま要素ごとに読みます（1 つの要素は 256 MiB、全体は 2 GiB まで。超えると `E2002` `external_tool_output_too_large`）。読むのは framework のヘッダー（パスに `/<名前>.framework/Headers/` を含むもの）と SDK の `usr/include/objc/`（モジュール `Foundation`）・`usr/include/dispatch/`（モジュール `Dispatch`）のヘッダーの宣言で、`--framework` で選んでいない framework のものも含みます。ほかのヘッダー（`MacTypes.h` など）の typedef・enum は型を解くためだけに使います。availability は依存クロージャの宣言がある header ディレクトリごとに `clang -extract-api` の symbol graph から読み、クラスの単位の Swift の注釈（`swift_attr("@MainActor")`・`swift_attr("@Sendable")`。macOS 15 以前の SDK の `NS_SWIFT_UI_ACTOR` が書く `swift_attr("@UIActor")` は、Swift と同じく `@MainActor` として読みます。`-D__SWIFT_ATTR_SUPPORTS_SENDABLE_DECLS=1` を渡します）は属性の spelling の範囲の文字から読みます。プロトコルのメンバーの `@optional` は、プロトコルの名前からメンバーまでのヘッダーの文字を字句で走査して、最後の `@optional`・`@required` で決めます（注釈と文字列と `#pragma` を飛ばし、それ以外の前処理の行があるときやメンバーがマクロの展開のときは決められないとします）。
- **一覧（`--api`）**: 1 行に 1 項目（`#` から行末は注釈、空行は無視）。`NSWindow`（クラスの本体: `@interface` のメンバー、同じ framework の名前付きのカテゴリーのメンバー、採用したプロトコルの required のメンバー、一覧に `@protocol` で書いたその基底プロトコルの required のメンバー）、`-[NSWindow setTitle:]`・`+[NSWindow alloc]`（メンバー 1 つ。基底で宣言されたメンバーはその基底の宣言を出します。カテゴリーのメンバーは `-[NSString(Cat) sel]`）、`NSString(NSStringDrawing)`・`NSString(*)`（カテゴリー）、`@protocol NSWindowDelegate`（プロトコル）、`CGContextFillRect`（C の関数・データシンボル・enum・typedef・struct・enum の定数）、`NSWindowStyleMask*`（定数・関数・データシンボルの接頭辞）、`catch -[NSFileHandle readDataOfLength:]`・`catch 関数名`（結果を `Result<R, ObjC.Exception>` にします）を受け付けます。見つからない名前・形の誤り・重複は `E2000` `bindgen_unknown_api`（プロトコルの名前だけを書いた行には `@protocol` を促します）です。
- **依存クロージャ**: 一覧に書いたものは本体ごと出します。シグネチャと field が参照するクラスとプロトコルは本体のない宣言（`extern class X : Base`）で出し、基底の連鎖をルートまで足します。参照する enum・typedef・struct・CF の型は定義ごと足します。定数は一覧に書いたものと依存クロージャの enum の要素だけです。依存クロージャが 65,536 個を超えると `E1017` `bindgen_api_limit` です。
- **配置と名前**: framework 1 つにつき 1 つのモジュールで、ほかのモジュールの宣言は `Foundation.NSString` のように出力のルートからのモジュール名で書きます（`-o Apple` なら利用者は `Apple::AppKit.NSWindow` と書きます）。モジュール名が予約されたモジュール名と同じなら末尾に `_` を付けます。クラス・プロトコル・カテゴリーは Objective-C の名前のまま（同じモジュールのクラスと同じ名前のプロトコルは `extern "NSObject" protocol NSObjectProtocol`）、先頭が `_` のものは出しません。メンバーの名前はセレクターの各片を snake_case にして `_` でつなぎます（`initWithContentRect:styleMask:backing:defer:` → `init_with_content_rect_style_mask_backing_defer`。大文字の連なりの最後の大文字が小文字の前にあればその前で切るので `URLForDirectory` → `url_for_directory`）。名前がセレクターと同じとき（`close`）だけセレクターの文字列を省きます。基底の連鎖とそのカテゴリーの中で、インスタンスメソッドと同じ名前になるクラスメソッドは先頭に `class_` を付け（`+description` → `class_description`）、残る衝突はインスタンス、クラス、セレクターのバイト順の 2 つ目以降に `_2`・`_3` を付けます。衝突は一覧に依らず読んだ framework のすべてのメンバーで決めるので、一覧を変えても名前は変わりません。派生が基底と同じセレクターを同じ型で宣言し直したものは基底の名前を使い、基底を本体ごと出すときだけ省きます。予約語と組み込みの名前には末尾に `_` を付けます。同じモジュールで 2 つの宣言が同じ型名になるとき（`struct TzItem` と `struct tz_item`、クラスと同名の struct）は、読んだ framework の全体でクラス、プロトコル、struct、CF の型、enum、型別名の順（同じ種類は名前のバイト順）に最初のものだけが型名を持ち、ほかの宣言とそれを参照する宣言は省きます（一覧に依りません）。C の関数とデータシンボルも同じ snake_case（`NSDefaultRunLoopMode` → `ns_default_run_loop_mode`）、enum の定数は C の名前のまま、typedef と struct は C ヘッダーからの生成と同じ PascalCase です。
- **型**: `_Nonnull` は `Maybe` なし、`_Nullable`・注釈なし・`_Null_unspecified` は `Maybe` です（引数の `ref X` は `Maybe<ref X>`、結果の `X` は `Maybe<X>`）。メンバーの `BOOL`・`bool` は `bool`、C の関数の `BOOL` は引数が `bool`・結果が `i8u` です。`NSInteger`・`NSUInteger`・`CGFloat`・固定幅の整数・`float`・`double` は `i64`・`i64u`・`f64`・その型、そのほかのスカラーへの typedef は `type Name = T`、`SEL`・`Class` は `ObjC.Sel`・`ObjC.Class`、`id`・型引数は `ObjC.Object`（引数は `ref ObjC.Object`）、`id<P>` は `P`、`C *`・`__kindof C *`・`C<T> *` は `ref C`・`C`、`instancetype` は `Self`、`BOOL *` は `ref mut bool`、`NSError * __autoreleasing *` は `ref mut Maybe<NSError>`（M23）、`NS_ENUM`・`NS_OPTIONS` は `type Name = T` と要素の `const`、値渡しの struct（`NSRect` は `CGRect`）は `@c_layout` の record、`const S *` の引数は `ref S`、Block は `ref ObjC.Block<(P -> R)>`（結果は `ObjC.Block<F>`）、`const char *` の引数は `ref ZUtf8String`、`ObjCBridgeAttr` を持つ struct へのポインター（`CFStringRef` など）は `extern type copy CFString`、`void *` は `i64` です。CF の型ごとに `record OwnedCFString { handle: CFString }` と `CFRelease` を呼ぶ `instance Drop<OwnedCFString>` も出します。型に現れる availability と Swift の注釈のマクロ（`API_AVAILABLE` など）は型を変えないので読み飛ばします。
- **クラスの宣言**: クラスの単位の `@MainActor` がクラスか基底の連鎖にあれば `extern class main`、クラス自身に `@Sendable` があり、それから派生する読んだクラスもすべて自身に `@Sendable` を持ち `main` でなければ `extern class sync` です（`sync` の基底を持つクラスは `sync` でなければならないためです。`@_nonSendable(_assumed)` は判定に使いません）。本体を出すクラスには、依存クロージャにあり `@optional` を決められた採用したプロトコルを `with P` で書きます。結果がオブジェクトか Block のメンバーと `extern def` には、明示の `ns_returns_retained`・`ns_returns_not_retained`（CF の同名の属性も）だけを `@returns_retained`・`@returns_not_retained` でコピーし、暗黙のメソッドファミリーの属性は書きません（メソッドファミリーの規則はコンパイラが当てます）。結果が CF の型の関数で、名前に `Create`・`Copy` を含むか `cf_returns_retained` を持つものの前には `// Name: returns a +1 reference (Create rule); wrap it in OwnedCFString` の行を出します。`introduced` が最低の版より新しいクラス・C の関数・データシンボルには `@weak` を付け（データシンボルは結果が `Maybe` になります）、メンバーにはクラスより新しいときだけ `// macOS X.Y` の行を、非推奨には `// deprecated in macOS X.Y` の行を付けます。
- **生成しないもの**: 推測で別の型にマップせず、その位置に `// skipped <名前>: <理由>` を書き、そのヘッダーの位置に `W2002`（`bindgen_skipped_declaration`）を出します。可変長のメソッドと関数、`objc_direct`、`objc_method_family` でメソッドファミリーを変えたメソッド、`ns_consumed`・`cf_consumed` の引数（メソッドと C の関数）、配置を変えうる属性（`packed`・`aligned`・`mode` など）を持つ enum・typedef・struct とそれを使う宣言、`objc_returns_inner_pointer`、`-dealloc`、macOS で使えない宣言（`retain` など `-fobjc-arc` で不可のものを含みます。Swift だけで不可のもの（`+alloc`）は出します）、名前のないカテゴリー、`__strong`・`__unsafe_unretained` のオブジェクトの出力引数、長さのないポインター、Block の中の値渡しの struct と `Maybe` になる `SEL`・`Class`・CF の型と、Block の結果の `SEL`・`Class`・CF の型、名前を変えると重なる field を持つ struct、結果の `const char *`、const でない大域変数、static・inline の関数、macOS Arm64 でスタックに 2 つ連続して並ぶ `_Bool` または 8・16 ビット整数引数を持つ C の関数（C の関数で包むことだけを勧めます。Objective-C のメッセージ送信とブロックは幅を保つため対象外）、定義のないクラス（`@class` だけのもの）などです。
- **リンク**: `extern class`・C の関数・データシンボルには `@link(framework = "X")`（`usr/include/objc/` のものは `@link("objc")`）を付けます。クラスオブジェクト（クラスメソッドの送信・`ObjC.downcast`）か C の関数・データシンボルに到達すれば、その framework は `--framework` も `[native] frameworks` もなしでリンクされます（M24）。インスタンスメソッドの送信と `ObjC.literal` はクラスオブジェクトを読まないので、クラスをそれだけで使い、同じ framework のほかのクラスオブジェクトにも C の symbol にも到達しないプログラムは、framework を `--framework` か `[native] frameworks` で指定します。`extern category` は `@link` を取らないので、`extern category` を出すファイルの先頭には `// link: extern category takes no @link; when the program reaches no extern class of X, build with --framework X or [native] frameworks = ["X"]` の行を出します。
- **決定性と保護**: 各ファイルの先頭はマーカー、`// sdk: macosx27.2 (26B118)`（`SDKSettings.json` の `CanonicalName` と `xcrun --show-sdk-build-version`）、`// clang:`、`// target:`、`// api: <一覧のファイル名> sha256=<16 進>`、`@trusted` を付けない旨の注記です。並びは定数、型別名、`@c_layout` の record、CF の型、プロトコル、クラス（基底を派生より先に、同じ深さは名前のバイト順）、カテゴリー、C の関数、データシンボルの順で、メンバーはクラスメソッド、インスタンスメソッドの順にセレクターのバイト順です。同じ SDK・Clang・一覧からは同じバイト列になり、一覧の行の順に依りません。1 行目がマーカーの `.tz` だけを上書きし、手書きのファイルへの上書きは `E2003` `bindgen_output_not_generated` です。生成しなくなったモジュールの古いファイル（マーカーで始まるもの）は消します。生成した宣言には `@trusted` を付けません。

#### Objective-C のクラスとメッセージ送信

Apple のターゲット（macOS Arm64）では、Objective-C のクラスを型として宣言し、メソッドを宣言どおりの C の型で呼び出せます（M01・M02）。オブジェクトの出力引数（`NSError **`）と弱参照も型で書けます（M23）。生ポインター型・ポインター演算・`unsafe` は導入しません。安全性の根拠は `extern def` と同じく「宣言が正しいこと」であり、`@trusted` と権限 `ffi` の監査の対象です。

```text
class_decl  = [doc] ["@trusted"] ["@weak"] ["private"] "extern" [RuntimeName] "class" ["sync"] Name ":" Base [ "{" { member } "}" ]
category    = [doc] ["@trusted"] ["private"] "extern" "category" Name ":" Class "{" { member } "}"
member      = [doc] { "@returns_retained" | "@returns_not_retained" } ["class"] [Selector] name "::" Type
```

- `extern class NSWindow : NSResponder` はクラスを型として宣言します。基底は必須で、ルートは組み込みの `ObjC.Object` です（`extern class NSObject : ObjC.Object`）。宣言の連鎖はホストの階層の部分列でよく、Tsuzuri の型に継承は入りません（基底への暗黙の変換はなく、`ObjC.upcast` を使います）。文字列を 1 つ書くと実行時のクラス名になります（`extern "NSWindow" class Window : NSResponder`。C の識別子で 255 バイトまで）。`class` は既存の予約語の新しい位置、`sync`（`class` の直後で同じ行に識別子が続くとき）と `category`（`extern` の直後）は文脈キーワードです。
- クラスの値は Objective-C のオブジェクトへの強い参照を 1 つ所有します。Copy でも Clone でもなく、代入・引数・戻り値はムーブで、drop のときに `objc_release` を 1 回呼びます。record・union・タプル・`Maybe`・`Vec`・配列に格納できます。`Maybe<C>` はポインター 1 つで、`None` が nil です。`Maybe` でない `C` の位置に nil が来ると、境界で `null extern handle` のトラップになります。
- 既定のクラスと `ObjC.Object` の値は、`extern type local` と同じく作成したスレッドに束縛されます（Send でも Sync でもなく、関数値に捕捉できず（`E1005`）、tzroutine などで開始する関数が触ると `E1013` `pinned_code_spawned`）。`extern class sync C` の値は Send かつ Sync で、tzroutine の本体へムーブしたり `Arc<C>` で共有したりできます。`sync` の基底を持つクラスは `sync` でなければなりません（`E1008` `objc_class_sync_base`）。
- `extern class main C : Base`（M09）は、プロセスのメインスレッドでしか使えないクラスです（AppKit の `NSWindow`・`NSView` など）。値は `extern type main` と同じ規則（効果 `main_thread`、`E1013` `main_thread_code_spawned`・`main_thread_function_value`、入口の検査）に従います。`main` は `sync` と同じ位置に書き、両方は書けません（`E0002` `extern_type_modifier_conflict`）。`main` の基底を持つクラスは `main` でなければなりません（`E1008` `objc_class_main_base`）。`main` のクラスへのメッセージ送信は、型にオブジェクトが現れないクラスメソッドも含めて `main_thread` の源です。tzroutine を使うプログラムでも、この送信には OS を待つ呼び出しのラッパー（`tsuzuri_tz_blocking_enter`・`_exit`）を付けません（メインスレッドは P を持たないためです）。
- `ObjC.Class`（`Class`）と `ObjC.Sel`（`SEL`）は `extern type copy` と同じ性質（Copy・所有なし）の組み込みの型です。

組み込みのモジュール `ObjC`（予約モジュール。利用者の `ObjC.tz` は `E1011`。型引数を持つ型 `ObjC.Weak` だけを opt-in の std のファイル `std/ObjC.tz` に置き、`ObjC` を書くプログラムが読み込みます）の関数は、`ObjC.pool`・`ObjC.exc_name`・`ObjC.exc_reason` を除き、直接の呼び出しでだけ使えます（関数値は `E1008` `objc_builtin_not_called`）。

| 名前 | 型 | 意味 |
| --- | --- | --- |
| `ObjC.retain` | `ref C -> C` | `objc_retain` を呼び、同じオブジェクトの所有値を返します |
| `ObjC.upcast` | `ref C -> ref B` | 基底の型の借用として見ます（命令なし） |
| `ObjC.upcast_owned` | `C -> B` | 所有値の型を基底に変えます（命令なし） |
| `ObjC.downcast` | `ref C -> Maybe<D>` | `objc_opt_isKindOfClass` が真なら retain して `Some`、偽なら `None`（`D` が `ObjC.Object` なら検査なしで `Some`） |
| `ObjC.sel` | `string -> ObjC.Sel` | 文字列リテラルか `const` の文字列のセレクター |
| `ObjC.literal` | `string -> NSString` | 補間のない文字列リテラルの定数 NSString（期待型は実行時名 `NSString` のクラス、その基底、`ObjC.Object`） |
| `ObjC.pool` | `(unit -> 'a) -> 'a` | 関数を autorelease pool の中で 1 回呼び、その結果を返します（M10。下の「autorelease pool」）。関数値としても渡せます |
| `ObjC.exc_name` | `ref ObjC.Exception -> string` | 受け取った例外が NSException（とその派生）なら `-name`、そうでなければ空の文字列（M05。下の「Objective-C の例外の境界」）。関数値としても渡せます |
| `ObjC.exc_reason` | `ref ObjC.Exception -> string` | NSException なら `-reason`（nil は空）、そうでなく `-description` に応答するオブジェクトなら `-description`、どちらでもなければ空の文字列（M05）。関数値としても渡せます |
| `ObjC.weak` | `ref C -> ObjC.Weak<C>` | オブジェクトへの弱参照を作ります（M23。下の「弱参照」） |
| `ObjC.load` | `ref ObjC.Weak<C> -> Maybe<C>` | オブジェクトが生きていれば retain して `Some`、解放済みか解放中なら `None` |
| `ObjC.dup_weak` | `ref ObjC.Weak<C> -> ObjC.Weak<C>` | 同じオブジェクトへの弱参照をもう 1 つ作ります |

`B`・`D` と `ObjC.literal` の結果、`ObjC.weak` の `C` は引数か期待型から決まります（決まらなければ `E1015`）。`B` は `C` 自身か宣言の連鎖の祖先でなければならず（`E1003` `objc_not_superclass`）、型引数がクラスでなければ `E1005` `objc_target_not_class` です。セレクターは識別子 1 つ（`length`）か、`識別子:` のくり返し（`setTitle:`、`initWithBytes:length:encoding:`）で、1,024 バイトまでです（形の誤りは `E1008` `objc_invalid_selector`、長さは `E1017` `objc_class_limit`）。

`extern def` では、オブジェクトは引数に `ref C`・`Maybe<ref C>`（+0 の借用）、結果に `C`・`Maybe<C>` と書けます。結果は +0 として受け取り、直後に retain します（呼び出しに `clang.arc.attachedcall` の bundle を付けます）。`@returns_retained` を `extern def` の前に書くと +1 として受け取り、retain しません（`@returns_not_retained` は既定と同じ意味）。`ObjC.Class`・`ObjC.Sel` は `extern def` の引数・結果と静的コールバックの引数に書けます。オブジェクトの出力引数は `ref mut Maybe<C>` です（M23。下の「オブジェクトの出力引数」）。所有する `C` の引数は `E1008` `objc_owned_object_argument`、`ref mut C` は `E1008` `objc_inout_object`、それ以外の位置（`export def`、`@c_layout` の field、`FnPtr<F>`、コールバックのオブジェクト、アドレスを受け取る `extern view`（`ExternAddr -> T` のメモリービュー）、ほかの `ref mut`、バッファの要素、`ObjC.Weak<C>`）は `E1008` `objc_object_position` です。名前付きのデータシンボルを読む `extern view` は別で、オブジェクトを保持する C の大域変数を `extern "sym" view def f :: unit -> C`（または `Maybe<C>`）で読めます。読んだ値は retain されます。

クラスとカテゴリーの本体にはメンバー（メソッド）を宣言します。先頭の `class` はクラスメソッド、文字列はセレクターです（引数のないメンバーは省略でき、名前がセレクターになります）。インスタンスメソッド `m :: P1 -> ... -> R` は `C.m :: ref C -> P1 -> ... -> R`、クラスメソッドはレシーバを取らずに `C.m :: P1 -> ... -> R` として呼びます。カテゴリー `extern category Cat : C { ... }` は型ではなく名前空間で、`Cat.m` と呼びます。基底のメンバーは派生の名前で呼べ（`NSWindow.alloc ()`）、レシーバの型と、結果の `Self`・`Maybe<Self>`（instancetype）は呼び出しに使ったクラスになります。呼び出しはすべての引数を与えた直接の呼び出しに限ります（`E1008` `objc_method_not_called`）。連鎖の中（基底を含む）で同じ名前を 2 度宣言すると `E1001` `duplicate_objc_member` です。

```tsuzuri
@trusted
extern class NSObject : ObjC.Object {
    class alloc :: unit -> Self
    init :: unit -> Maybe<Self>
}

@trusted
extern class NSString : NSObject {
    "initWithBytes:length:encoding:" init_with_bytes :: ref [ubyte] -> i64u -> Maybe<Self>
    length :: unit -> i64u
    "isEqualToString:" is_equal_to_string :: ref NSString -> bool
}
```

- 送信は `objc_msgSend` の直接の呼び出しに下がり、呼び出しの関数型はメンバーの型から作ります。`bool` は `BOOL`（`i1 zeroext`）、8・16 bit の整数はその幅のまま（`signext`／`zeroext`）、`f32`・`f64` は浮動小数点のレジスターで渡ります（`extern def` の `bool` と狭幅整数が 32-bit に正規化されるのとは異なります）。`ref mut bool` は 1 バイトの一時領域へのポインターです。そのほかの引数（ハンドル、`ref`／`ref mut` の record とスカラー、バッファ、コールバック、`FnPtr`）は `extern def` と同じです。バッファはポインターと要素数（`i64`）の 2 つの C の引数になります。
- `@c_layout` の record を `ref` なしで書くと C の構造体の値渡し・値返しになります（AAPCS64。`NSPoint`・`NSRect` は浮動小数点のレジスター、`NSRange` は整数のレジスター、16 バイトを超える record はコピーへのポインターと `sret`）。`@c_layout` のない record の値（引数と結果）とバッファの結果は `E1008` `objc_member_type` です。
- セレクターの `:` の数は、下げた C の引数の数と一致しなければなりません。引数が `:` より多いと `E1008` `objc_variadic_method`（可変長のメソッドは宣言できません）、それ以外の不一致と、引数のあるメンバーでのセレクターの省略は `E1008` `objc_selector_arity` です。
- 所有は Cocoa の命名規則（メソッドファミリー）で決まります（結果の型は別名と `std::Maybe` を解決して見ます）。最初のセレクターの部分から先頭の `_` を除いたものが `alloc`・`new`・`copy`・`mutableCopy`・`init` で始まり、次の文字が小文字でないメンバーは、結果がオブジェクトのとき +1 の結果を返します（`init` はインスタンスメソッドに限ります。Clang ARC の `getMethodFamily` と同じく `ObjC.Block` 戻り値は対象外であり +0 となります）。`init` ファミリーはレシーバを消費します（`C.init :: C -> Maybe<C>`）。それ以外の結果は +0 として受け取り、直後に retain します。`@returns_retained`・`@returns_not_retained` はメンバーの前にも書け、結果の所有だけを上書きします（結果がオブジェクトまたは `ObjC.Block` でなければ `E1008` `objc_returns_retained_not_object`）。オブジェクトの引数は `ref C`・`Maybe<ref C>` です。
- tzroutine を起動するネイティブのプログラムでは、送信は外部関数の呼び出しと同じくブロッキング呼び出しとしてラップされます。

到達した Objective-C の使用（`ObjC.*` の呼び出しと関数値、送信、オブジェクトを引数か結果に持つ `extern def` の呼び出し）は、WebAssembly では `E1008` `abi_native_only`、Apple でないネイティブのターゲットでは `E1008` `abi_apple_only` です。宣言だけならどのターゲットでも出力は変わりません。Objective-C を使う IR をリンクするとき、driver は `-lobjc` を足します（framework のクラスには、クラスの前の `@link(framework = "AppKit")`（M24）か `--framework AppKit` などが要ります）。`@weak` を `extern class` の前に書くと、クラスの参照を読むたびに不在を検査し、不在なら `@weak` の関数と同じ報告とトラップになります。`ObjC.retain`・`ObjC.downcast`・送信・オブジェクトの drop は効果 `extern` です。`ObjC.retain` と `ObjC.downcast` は、型が `ObjC.Object` だけの呼び出しでも権限 `ffi` の使用です。言語サーバー（`tsuzuri lsp`）は、クラスとカテゴリーのメンバーを定義として持ちます。`Owner.member` の呼び出しは、継承したメンバーを派生クラスの名前で呼ぶものも、メンバーの宣言への参照になり（定義ジャンプ・参照検索・ドキュメントの hover）、シグネチャヘルプはレシーバ（`receiver`）と宣言の引数を宣言の表記で示します。`@trusted` のない `extern class`・`extern category` を使うと `W1010` の対象になり、`tsuzuri audit` はクラスとカテゴリーごとに `extern` の行を出します（`symbol` は `OBJC_CLASS_$_<実行時名>`、`used` は使用の数）。継承したメンバーを派生クラスの名前で呼ぶ送信（`Derived.m`）は、呼び出しが名指すクラスと、メンバーを宣言した基底クラスの両方の使用です。送信の `@trusted` は宣言したクラスのものなので、`@trusted` のない基底クラスは、`@trusted` の付いた派生クラスを通して使っても `W1010` の対象になります。

autorelease pool（M10）: Cocoa の多くの API は、オブジェクトを今の OS スレッドの autorelease pool に入れて返すか、内部で入れます。pool のないスレッドで autorelease されたオブジェクトは解放されません。Tsuzuri は次の 3 つの pool を置きます。

- **`ObjC.pool f`** は、`objc_autoreleasePoolPush` の後に `f ()` を呼び、`f` の関数値を drop してから `objc_autoreleasePoolPop` を呼んで、`f` の結果を返します。pool は OS スレッドごとの LIFO です。tzroutine は待ちから別のワーカースレッドで再開することがあるので、tzroutine を起動するか `Parallel.*` を呼ぶプログラムでは、push の前から pop の後まで、呼んだ tzroutine を `Routine.with_locked_thread` と同じ仕組みで OS スレッドに固定します（それ以外のプログラムでは push と pop だけです）。入れ子にでき、`f` の中で待ってもかまいません。`f` の結果が持つクラスの値は所有値（+1）なので、pop の後も使えます。`f` の中のトラップは pop を飛ばします（プロセスが終わります）。スレッドを固定する境界なので、`f` の中では `pinned` な関数（既定のクラスに触れる関数）を呼べ、その `pinned` は呼び出し元に広がりません。`main_thread` は `Routine.with_locked_thread` と同じく止まりません。効果は `extern`（`pure def` の中では `E1029`、検査付き属性の中では `E1031` `effect_extern_in_attribute`）、権限は `ffi` です。利用者の宣言を持たないので `W1010` は出ません。`--trap-mode return` とは組み合わせられません（`E2000` `option_conflict`。トラップがホストへ戻ると pop と固定の解除が飛び、pool がホストのスレッドに残るためです。ホストが呼び出しを自分の pool でラップします）。
- **実行ファイルの `main` の pool**: Objective-C を使うプログラム（コンパイラが Objective-C の参照か pool を出力したプログラム）の実行ファイルは、`main`（とトップレベルのコード）の全体を 1 つの pool の中で実行します。pop は `main` が起動した tzroutine を待った後です。`[NSApp run]` に入った後は AppKit がイベントごとに内側の pool を回します。ライブラリ出力の `tsuzuri_main`・`export def`・`test`・`bench`・コールバックの本体はラップしません（ホストの責務です。必要なら本体を `ObjC.pool` でラップします）。
- **tzroutine の実行区間の pool**: Objective-C を使うプログラムでは、ランタイムが、ワーカースレッドで tzroutine を走らせる前に pool を push し、その tzroutine がスレッドを手放した時（待ち・`Routine.yield`・プリエンプション・終了）に pop します。yield と終了では、tzroutine が次に進む前（終了では、待っている境界へ終了が伝わる前）に pop が済みます。待ちでは、起こす側が速ければ pop より先に再開することがあります。OS スレッドに固定された tzroutine（`ObjC.pool`・`Routine.with_locked_thread`・コールバックの中）はスレッドを手放さないので、その間は区間の pool も pop されません。長いループでは、反復ごとか一定回数ごとに `ObjC.pool` でラップします。メインスレッドとホストのスレッドに区間の pool はありません。`tsuzuri test`・`tsuzuri bench` のランナーも同じランタイムで作るので、テストやベンチが起動した tzroutine にも区間の pool があります（ランナーのスレッドで走るテストの本体そのものはラップされません）。

区間の pool が解放するのは、プログラムが所有しないオブジェクトだけです。型付きの宣言（クラスの値、送信、オブジェクトを返す `extern def`）で受け取ったオブジェクトはすべて所有値で、+0 の結果の retain は、tzroutine がスレッドを手放せない区間（OS を待つ呼び出しのラッパー内）で済みます。一方、手書きの `extern "objc_msgSend"` などで +0 の結果を `i64` の id として持つ古い書き方では、Objective-C を使うプログラムの tzroutine がスレッドを手放した時点（プリエンプションを含むので、位置は予測できません）で id が解放されることがあります。この書き方は `ObjC.pool`（または `Routine.with_locked_thread`）の中に置くか、型付きの宣言に書き換えます。pool が pop で呼ぶ `dealloc` は、区間の pool ではスケジューラーのスタック（この場合は 1 MiB）の上で、tzroutine の外のホストのスレッドと同じ扱いで走ります。そこから呼ばれる Tsuzuri のコールバックは待たないようにします。

到達した `ObjC.pool` も、WebAssembly では `E1008` `abi_native_only`、Apple でないネイティブのターゲットでは `E1008` `abi_apple_only` です。利用者が `objc_autoreleasePoolPush`・`objc_autoreleasePoolPop` を `extern` で宣言しただけのプログラムは Objective-C を使うプログラムではなく、`main` の pool も区間の pool も持ちません。

オブジェクトの出力引数（M23）: Cocoa の失敗の報告の多くは `NSError **` の引数で返ります。`extern def` とメンバーの引数に `ref mut Maybe<C>`（`C` はオブジェクトの型）を書くと、C の `C * __autoreleasing *` の引数 1 つになり、セレクターの `:` 1 つに数えます。実引数は排他借用の場所（`ref mut error`）で、同じ呼び出しで同じ場所を 2 度借りると `E1014` です。

```tsuzuri
@trusted
extern class NSFileManager : NSObject {
    class "defaultManager" default_manager :: unit -> Self
    "contentsOfDirectoryAtPath:error:" contents_of_directory :: ref NSString -> ref mut Maybe<NSError> -> Maybe<NSArray>
}
```

- 呼び出しは clang の ARC の pass-by-writeback と同じです。呼ぶ前に場所の値（`Some p` なら `p`、`None` なら nil）を一時の領域へコピーし（retain しません。場所は排他借用のあいだ参照を持ち続けます）、呼び出しには一時の領域のアドレスを渡し、戻った直後に `objc_storeStrong(場所, 一時の領域の値)` で書き戻します。書き戻しは新しいオブジェクトを retain して場所に置き、前のオブジェクトを release します（同じオブジェクトなら何もしません。nil は `None` です）。呼ばれた側が書かなければ場所は前の値のままです。
- 書かれたオブジェクトは Cocoa の規約で autorelease 済みですが、場所は自分の参照を持つので、pool の pop の後も使えます。tzroutine を起動するプログラムでは、呼び出し、結果の retain、書き戻しを OS を待つ呼び出しのラッパー 1 つ（`tsuzuri_tz_blocking_enter`・`_exit`）の中で行うので、その間に区間の pool が書かれたオブジェクトを解放することはありません。
- 結果の型が `i64` に下がる同じ記号の宣言（W14）と組み合わせた呼び出しでは、結果の retain を書き戻しの前に行います（前のオブジェクトだけが生かしていた +0 の結果を書き戻しの release が解放しないためです）。
- 引数の `out` アノテーション（ARC は nil で始めます）は宣言に書けません。呼ぶ前が `Some` で呼ばれた側が書かなかったときだけ ARC と結果が違い、Tsuzuri では前の値のままです。ARC と同じにしたければ呼ぶ前に `None` を入れます。エラーが要らなければ捨てる場所を渡します（`NULL` を渡す形はありません）。
- `ref mut C`（`Maybe` でないオブジェクト）は `E1008` `objc_inout_object` です（呼ばれた側は書かないことも nil を書くこともあり、`__strong` の in-out の引数は扱いません）。`ref mut Maybe<ref C>` とオブジェクトでない `ref mut Maybe<T>` は `E1008` `abi_nullable_payload`（メンバーでは `objc_member_type`）、`export def`・コールバック・`FnPtr`（`fnptr_signature`）・`extern view` の位置は `E1008` `objc_object_position` です。`__strong` の出力引数（`T * __strong *`）と、要素数を別に渡すオブジェクトの配列（`id *`）を `ref mut Maybe<C>` と宣言するのは宣言の誤りで、コンパイラは見分けられません（監査の対象です）。
- 効果と権限は呼び出しのまま（`extern`・`ffi`）です。到達した呼び出しは、WebAssembly では `E1008` `abi_native_only`、Apple でないネイティブのターゲットでは `E1008` `abi_apple_only` です。`--emit header` の C の型は `C *` へのポインター（`tz_handle_... *`）です。

弱参照（M23）: `ObjC.Weak<C>` はオブジェクトへの弱参照を 1 つ所有する値です（clang の `__weak` に当たります。M17 の `@weak` は記号の弱い import で、別のものです）。オブジェクトを生かさず、オブジェクトが解放されると `ObjC.load` は `None` を返します。

```tsuzuri
@trusted
extern class NSTimer : NSObject {
    invalidate :: unit -> unit
}

/// The run loop owns the scheduled timer; the controller only watches it.
record Controller { timer: ObjC.Weak<NSTimer> }

def stop :: ref Controller -> unit = \controller ->
    match ObjC.load (ref controller.timer) with
    | Maybe.Some timer -> NSTimer.invalidate (ref timer)
    | Maybe.None -> ()
```

- 値は、libobjc に登録した弱参照の場所を入れたヒープのボックス（8 バイト、`@tz.alloc`）を所有します。値の move はボックスのアドレスのコピーで、ボックスは動かないので、record・union・タプル・`Maybe`・`Vec`・配列・`Anchor<T>` に入れても動かしてもかまいません。drop で `objc_destroyWeak` を呼んでボックスを解放します。表現は外から見えません（`E1022`）。
- Copy でも Clone でもありません（複製は `ObjC.dup_weak`）。drop で外部の関数を呼ぶので、再利用できる関数値には捕捉できません（`E1005`）。`Eq`・`Display`・`Hash` はありません。スレッドの性質は `C` と同じで、既定のクラスへの弱参照は Send でも Sync でもなく、触る関数は `pinned` です。`sync` のクラスへの弱参照は tzroutine へムーブできます。
- `ObjC.weak` はボックスを確保して `objc_initWeak`、`ObjC.dup_weak` は新しいボックスに `objc_copyWeak`、`ObjC.load` は `objc_loadWeakRetained`（+1 で、pool に入りません）を呼びます。費用は、作成と複製が確保 1 回と libobjc の呼び出し 1 回（弱参照テーブルのロック）、読み出しが呼び出し 1 回、drop が呼び出し 1 回と解放 1 回です。`objc_moveWeak`・`objc_storeWeak`・`objc_loadWeak` は使いません（代入は新しい値を作って前の値を drop します）。
- 弱参照を許さないクラス（`-allowsWeakReference` が `NO`）のオブジェクトに `ObjC.weak` を呼ぶと、`__weak` と同じく libobjc が `Cannot form weak reference to instance ...` を出して異常終了します。タグ付きポインターのオブジェクト（小さい `NSNumber` など）と定数の文字列（`ObjC.literal`）は解放されないので、`None` になりません。
- `ObjC.Weak<T>` の `T` と `ObjC.weak` などの型引数がオブジェクトの型でなければ `E1005` `objc_target_not_class`、ABI の位置（`extern def`・メンバー・`export def`・コールバック・`FnPtr`・`@c_layout`・`extern view`）の `ObjC.Weak<C>` は `E1008` `objc_object_position` です。3 つの関数とその drop の効果は `extern`（`ObjC.weak`・`ObjC.dup_weak` は加えて `alloc`）、権限は `ffi` で、組み込みなので `W1010` は出ません。到達した 3 つの関数と drop は、WebAssembly では `E1008` `abi_native_only`、Apple でないネイティブのターゲットでは `E1008` `abi_apple_only` です。型を書くだけなら出力は変わりません。`ObjC.weak`・`ObjC.dup_weak` に到達するプログラムは `--trap-mode return` と組み合わせられません（`E2000` `option_conflict`。ホストへ戻るトラップは追跡したヒープのボックスを `objc_destroyWeak` なしに解放し、libobjc が解放済みの場所へ書くことになるためです）。メモリーをコピーする `extern view`（アドレスを受け取る形とデータシンボルの読み出し）の record に `ObjC.Weak` を含めることもできません（`E1008` `objc_object_position`。コピーした値が、`ObjC.weak` の作っていないボックスを所有することになるためです）。

<a id="objective-c-の例外の境界"></a>
Objective-C の例外の境界（M05）: AppKit と Foundation は、プログラムの誤り（範囲外の添字、知らないセレクター、nil を許さない引数への nil など）を NSException で知らせます。メンバー（`extern class`・`extern category`）と `extern def` の結果を `Result<R, ObjC.Exception>`（void は `Result<unit, ObjC.Exception>`）と書くと、その呼び出しは**例外の境界**になり、呼び出しの間にホストが投げた Objective-C のオブジェクトを、その呼び出しの地点で `Error` として返します。

```tsuzuri
@trusted
extern class TzThrower : ObjC.Object {
    class "new" make :: unit -> Self
    boom :: unit -> Result<unit, ObjC.Exception>
}

def main :: unit -> i32 = \() ->
    let thrower = TzThrower.make ()
    match TzThrower.boom (ref thrower) with
    | Ok () -> 1
    | Error e ->
        do! IO.puts $"{ObjC.exc_name (ref e)}: {ObjC.exc_reason (ref e)}"
        0
```

- `R` は、その位置に `Result` なしで書ける結果の型です（スカラー、`unit`、`bool`、オブジェクト `C`・`Maybe<C>`（`ObjC.Exception` を除く）、`Self`・`Maybe<Self>`、ハンドル、`@c_layout` の record、`extern def` では所有バッファ）。C の関数の型は `R` のものです（境界は C の型を変えず、同じ symbol の複数の宣言の照合も `R` で行います）。所有の規則（メソッドファミリー、`@returns_retained`）も `R` に当てはめます。`Result` と誤りの型は型の別名や `std::Result` で書いてもかまいません（メソッドファミリーは別名を解決した `R` で決まります）。ただし `Self`・`Maybe<Self>` を `R` に書けるのは、`Result<_, ObjC.Exception>` か `std::Result<_, ObjC.Exception>` と綴ったときだけです（ほかは `E0002` `objc_self_position`）。`R` が規則に合わなければ、`Result` なしと同じ診断です（`extern def` は `E1008` `unsupported_extern_signature`、メンバーは `E1008` `objc_member_type`、`ObjC.Exception` を含む `R` は `E1008` `objc_object_position`）。誤りの型が `ObjC.Exception` でない `Result` は境界ではなく、今までどおり `E1008` です。`@last_error` との組み合わせは `E1008` `last_error_result_shape` です。
- 結果: 呼び出しが戻れば `Ok r`（`r` の作り方は `Result` なしの宣言と同じで、`Maybe` でないオブジェクトの結果の nil は `null extern handle` のトラップです）。ホストが Objective-C のオブジェクトを投げれば（`@throw`、`-[NSException raise]`。NSException でないオブジェクトも含みます）`Error e` で、`e` は投げられたオブジェクトの強い参照を 1 つ所有します。C++ の例外とそのほかの外来の例外は受けず、今までどおり探索の段階で異常終了します（ホストのフレームのデストラクターは走りません）。
- アンワインドするのは、投げたホストのフレームから境界の呼び出しまでのホストのフレームだけで、Tsuzuri のフレームはアンワインドしません。ホストのフレームのクリーンアップはホストのコードの性質に従います（clang の ARC は既定で例外の経路の release を省くので、Objective-C の `@catch` と同じくホストの側でオブジェクトがリークすることがあります）。例外の経路でも、呼び出しが借りた一時の値（コンパクト文字列の UTF-16 コピー、借用のために退避した値）は解放します。`ref mut` の record・スカラーの書き戻しと、オブジェクトの出力引数（`ref mut Maybe<C>`。M23）の `objc_storeStrong` は行わず、Tsuzuri の場所は呼び出しの前の値のままです（ホストが投げる前に一時の領域へ書いたオブジェクトは場所に置かず、retain も release もしません。ARC の `@catch` と同じです）（コピーせずに渡すバッファには、ホストが投げる前に書いた分が残りえます）。`init` ファミリーのメンバーが投げたときは、レシーバは消費済みとして扱い、release しません。
- 境界でない呼び出し、コールバック・export のフレームを越える例外は、今までどおり最初の Tsuzuri のフレームで探索が止まり、異常終了します（exit 134。外側にホストの `@catch` があっても届きません）。最適化で末尾呼び出しになり Tsuzuri のフレームがスタックに残らない場合は、外側のホストの `@catch` に届くことがありますが、言語はこれを保証しません。境界は、呼び出しの地点に `noinline` の補助関数（`tz.objc.boundary.<n>`。呼び出しの形ごとに 1 つ）を置き、その中だけで `invoke` し、personality `__objc_personality_v0` と `catch ptr @OBJC_EHTYPE_id` の landing pad で受けます。アンワインドテーブルを持つのはこの補助関数だけで、Tsuzuri の関数の `nounwind` と属性は変わりません。このため、境界と同じ関数の中の境界でない呼び出しが投げた例外も、インライン化の後でも、Tsuzuri のフレームをアンワインドしてホストの `@catch` に届くことはありません。
- `ObjC.Exception` はルートが `ObjC.Object` の組み込みのオブジェクト型で、`sync`（Send かつ Sync）です。drop で `objc_release` を 1 回呼びます。Copy ではなく、所有のオブジェクトなので再利用できる関数値には捕捉できません。`ObjC.upcast (ref e)`・`ObjC.upcast_owned e` で `ObjC.Object` に、`ObjC.downcast` で宣言したクラス（`NSException` など）に変換でき、`ref ObjC.Exception` を `extern def` に借用で渡せます。境界のほかに値を作る方法はなく（`ObjC.retain` は受け取ったオブジェクトの参照を増やすだけです）、`extern def`・メンバーの結果（`Maybe` と `Result` の `Ok` の中も）と、データシンボルを読む `extern view` の結果にすると `E1008` `objc_object_position`、`ObjC.downcast` の型引数にすると `E1005` `objc_target_not_class`、`extern class` の基底にすると `E1003` `objc_class_base_not_class` です。`export def`・コールバック・`FnPtr`・`@c_layout` の field には置けません（`E1008` `objc_object_position`）。std の `Exception`（`Err`）とは別の型で、`try ... with` の節には現れず、`Display`・`Eq` のインスタンスもありません。
- `ObjC.exc_name`・`ObjC.exc_reason` は、NSException かどうかを実行時に `objc_lookUpClass("NSException")` と `objc_opt_isKindOfClass` で決めます（CoreFoundation のリンクを要しません）。文字列は `-length` と `-getCharacters:range:` で UTF-16 のコード単位をそのままコピーします（対になっていないサロゲートもそのまま）。取り出しの送信は境界ではなく、投げられたオブジェクトは送信の間 retain して保持します。効果は `extern` と `alloc`、権限は `ffi` です（利用者の宣言を持たないので `W1010` は出ません）。
- 境界の呼び出しの効果と権限は、`Result` なしの同じ宣言と同じです（効果 `extern`、権限 `ffi`、`@trusted` がなければ `W1010`）。`tsuzuri audit` の行は変わりません。tzroutine を起動するネイティブのプログラムでは、境界の呼び出しも OS を待つ呼び出しとしてラップします（enter は `invoke` の直前、exit は戻った経路の先頭と、受けたオブジェクトを retain した直後。オブジェクトの出力引数を持つ境界では、補助関数の呼び出しの前から、戻った経路では書き戻しの後まで、例外の経路では受けたオブジェクトの retain の後までを 1 つのラッパーにします。`main` のクラスへの送信はラップしません）。tzroutine の中でも受けられ、スタックアンワインドはその tzroutine のスタックの中で終わります。境界を繰り返し呼ぶ tzroutine の処理は `ObjC.pool` でラップします（ホストが autorelease してから投げたオブジェクトが溜まらないようにするためです）。
- 宣言はどのターゲットでも受理します（`check` は通ります）。到達した境界は、WebAssembly では `E1008` `abi_native_only`、Apple でないネイティブのターゲットでは `E1008` `abi_apple_only` です。`--backend fast` は personality を訳さないので、境界を含むプログラムは `E2002` `fast_backend_unsupported_construct` になります（`--backend llvm` に黙って切り替えません）。境界を使わないプログラムの IR・object・header・診断・既定の `.wasm` は変わりません。

Objective-C のクラス定義とプロトコル（M03 Phase 1・Phase 2）:

- `extern ["RuntimeName"] class export [main | sync] Name : Base [with P, Q] { ... }` は、Tsuzuri の関数をインスタンスメソッド（IMP）として持つ Objective-C クラスを宣言します（`Base` には `NSObject` などの宣言済み `extern class` を指定し、`id` である `ObjC.Object` を基底にすると `E1003` `objc_class_base_not_class` となります）。ロード時のコンストラクタ（`@tz.objc.register_classes`、`@llvm.global_ctors` 優先度 65535）がトポロジカル順序（基底先行・同一深度は実行時名の辞書順）で `objc_allocateClassPair`・`class_addIvar`・`class_addMethod`・`class_addProtocol`・`objc_registerClassPair` を実行します。既存の同名クラスが存在する場合は診断メッセージを出力してトラップします。
- 各メンバーは `[override] ["selector:"] name :: P1 -> ... -> Pn -> R = impl`（引数なしは `unit -> R`）と記述し、`impl` は単相のトップレベル利用者関数 `ref Name -> i64 -> P1 -> ... -> Pn -> R`（引数なしは `ref Name -> i64 -> R`）を指します（不一致は `E1003` `objc_impl_type`、非トップレベル関数は `E1008` `fnptr_argument`）。第 2 引数は最上位の `export` 基底クラスに確保される 8 バイトのインスタンス変数 `tz_state` の値で、初期値は `0`（`Anchor` では `Stale`）、`ObjC.set_state key (ref obj)`（`i64 -> ref C -> unit`、非 `export` 対象は `E1005` `objc_state_target_not_export_class`）で `Anchor` のトークンを `monotonic` アトミック書き込みします。
- 基底クラスの連鎖に同一セレクターが存在するメンバーには文脈キーワード `override` が必須（欠落は `E1008` `objc_missing_override`、基底不在の `override` は `E1008` `objc_override_without_base`、型不一致は `E1003` `objc_override_mismatch`）です。クラスメソッド（`E1008` `objc_export_class_method_unsupported`）および `init`・`copy`・`mutableCopy`・`new` ファミリーと `dealloc`（`E1008` `objc_export_family_unsupported`）は定義対象外です。`impl` の本体内では `Name.Super.m self a1 ... an` により `objc_msgSendSuper2` 経由で基底実装を呼び出せます（外部での使用は `E1008` `objc_super_outside_export_class`、基底未宣言メンバーは `E1002` `objc_super_unknown_member`）。
- IMP の引数にはスカラー・`bool`・`ObjC.Sel`・`ObjC.Class`・借用オブジェクト／プロトコル（`ref C`・`Maybe<ref C>`）・借用 Block（`ref ObjC.Block<F>`・`Maybe<ref ObjC.Block<F>>`）・1 バイト `BOOL *` を含む可変スカラー借用（`ref mut bool`・`ref mut T`）・値渡しの `@c_layout` レコード（Phase 2: `CGSize`・`NSRange`・`CGRect`・32 バイト超の `sret` を含む）を使用でき、戻り値には `unit`・スカラー・`bool`・`ObjC.Sel`・`ObjC.Class`・所有オブジェクト／プロトコル（`C`・`Maybe<C>`、ラッパーが `objc_autoreleaseReturnValue` で +0 化して返却）・値渡しの `@c_layout` レコードを使用できます。
- `extern ["RuntimeName"] protocol P [: Q, ...] { ... }` は Objective-C プロトコルを型（`local` 性質のハンドル）として宣言します。文脈キーワード `optional` を付与したメンバーは実装省略可能ですが直接送信できません（`E1008` `objc_optional_member_called`）。`with P` を宣言したクラス（通常の `extern class` を含む）は必須メンバーのシグネチャ整合検査を受けます。`P` とその基底プロトコルの `optional` でない各メンバーについて、そのクラスかスーパークラスが同じセレクター・同じ種類（インスタンスメソッドかクラスメソッドか）のメンバーを同じ型で宣言している必要があります（`extern category` のメンバーは数えません。欠落 `E1008` `objc_protocol_member_missing`、不一致 `E1003` `objc_protocol_member_mismatch`）。型の比較では、例外の境界の `Result<R, ObjC.Exception>` を `R` と同じに扱い、Clang のオーバーライドと同じく、プロトコルの結果 `Maybe<T>` に対する `T` と、プロトコルの引数 `T` に対する `Maybe<T>` も受理します。適合を宣言したクラスは `ObjC.upcast` / `ObjC.upcast_owned` でゼロコスト変換できます（非適合は `E1003` `objc_not_conforming`）。`ObjC.downcast` はプロトコル型の値からクラスへの検査付き変換を受理し、プロトコル自身への変換は拒否します（`E1005` `objc_target_not_class`）。

Objective-C / Apple C の Block（M04 Phase 1・Phase 2）:

- `ObjC.Block<F>`（`std/ObjC.tz` のオペークレコード）は関数型 `F`（`(P1 -> ... -> Pn -> R)` または `(unit -> R)`、非関数型は `E1005` `objc_block_not_function`）のヒープ Block 参照を 1 つ所有し、drop で `libSystem` の `_Block_release` を呼び出します。`Send` かつ `Sync` であり、`Copy` ではなく再利用可能な関数値には捕捉できません（`E1005`）。複製には `ObjC.dup_block :: ref ObjC.Block<F> -> ObjC.Block<F>`（`_Block_copy`）を使用します。
- `ObjC.block f token` は単相トップレベル関数 `f :: i64 -> P1 -> ... -> Pn -> R`（`f :: i64 -> R` は `ObjC.Block<(unit -> R)>` を構築、先頭引数が `i64` 以外は `E1003` `objc_block_function_type`）と `i64` トークンから 40 バイトのスタック Block リテラル（`BLOCK_HAS_SIGNATURE | BLOCK_HAS_EXTENDED_LAYOUT` = `-1073741824`、`@encode` シグネチャ付きディスクリプタ）を構築し、`_Block_copy` でヒープへ昇格させます。Block の構築・複製・呼び出し・解放および +0 借用引数や `@returns_retained` 戻り値の受領のみを使用するプログラムは Objective-C モジュールフラグや `-lobjc` を必要としません（+0 の Block 戻り値を `objc_retainBlock` で保持する場合のみ `libobjc` が自動リンクされます）。
- `F` の引数にはスカラー・`bool`（`i1 zeroext`）・`ObjC.Sel`・`ObjC.Class`・非 ObjC ハンドル・借用オブジェクト／プロトコル・入れ子の借用 Block（`ref ObjC.Block<G>`・`Maybe<ref ObjC.Block<G>>`）・1 バイト `BOOL *` を含む可変スカラー借用を指定でき、戻り値には `unit`・スカラー・`bool` を指定できます（範囲外は `E1008` `objc_block_type`）。
- `extern def` とクラス／プロトコル／`export` クラスのメンバーは `ref ObjC.Block<F>`・`Maybe<ref ObjC.Block<F>>` を +0 借用引数として受け渡せ（所有 Block 引数は `E1008` `objc_owned_object_argument`）、`extern def` とメンバーの結果は `ObjC.Block<F>`・`Maybe<ObjC.Block<F>>` を受け取れます（既定は +0 として直後に `objc_retainBlock` を呼び出し、`@returns_retained` 指定時は省略）。受け取った Block や作成した Block は `ObjC.call (ref b) a1 ... an` で直接呼び出せます（部分適用・関数値化は `E1008` `objc_block_not_called`）。

制限: `extern class export` におけるクラスメソッド、および `init`・`copy`・`mutableCopy`・`new` ファミリーと `dealloc` のオーバーライド、プロトコル型を目的型とする `ObjC.downcast`、`optional` メンバーへの送信、オブジェクトや構造体を返す Block は対象外です。境界でない呼び出しで Objective-C の例外が Tsuzuri のフレームを越えると異常終了します。`main` 終了後にホストが IMP や Block を呼び出すと W12 のランタイム検査によりトラップするため、`main` が戻る前に delegate 解除やタイマー・ディスパッチソースの無効化を行ってください。コードで作った `NSWindow` は、`close` の前に `setReleasedWhenClosed:` へ `false` を送ります（既定では `close` が自分を release し、所有と二重になります）。

#### COM インターフェースと vtable 呼び出し（W25）

`extern interface Name : Base "xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx" { ... }` は、Microsoft COM の単一継承 vtable を持つインターフェースを型として宣言します。基底インターフェースの指定は必須で、継承のルートは組み込み型 `Com.IUnknown`（IID `"00000000-0000-0000-c000-000000000046"`、vtable スロット 0..2 の `QueryInterface`・`AddRef`・`Release` を保有）です。`interface` は `extern` の直後でだけ機能する文脈キーワードです。不正な UUID 文字列は `E1008` `com_invalid_iid`、未解決または非インターフェースの基底は `E1003` `com_base_not_interface`、循環継承は `E1008` `com_inheritance_cycle`、継承深度 32 超過は `E1008` `com_inheritance_depth` となります。

- **所有権とスレッド境界**: 各インターフェース型 `I`（および `Com.IUnknown`）は非 null のインターフェースポインター 1 個で表現され、参照カウント 1 個を所有します。スコープ終了時の解放処理では vtable スロット 2（`Release`）を呼び出します（ムーブ済みスロットの null は検査してスキップします）。`Maybe<I>` は null ポインター最適化された 1 ポインター表現です。STA（Single-Threaded Apartment）アパートメント規則を静的に強制するため、インターフェース値は `extern type local` と同一の `pinned` 効果の対象となり、`Send` でも `Sync` でも `Copy` でもありません（再利用可能なクロージャへの捕捉も `E1005` で拒否されます）。
- **メソッドとスロット採番**: 基底インターフェースの最終スロットの直後から宣言順にスロット番号を割り当てます（`Com.IUnknown` 直下はスロット 3 から開始）。継承連鎖内でのメソッド名重複は `E1001` `com_duplicate_method`、多相メソッドや不正な型指定は `E1008` `com_method_signature` となります。各メソッド `m :: P1 -> ... -> Pn -> R` は先頭引数 `ref I`（C の `I *This`）を受け取る関数 `I.m :: ref I -> P1 -> ... -> Pn -> R` を生成します（直接呼び出し専用で、部分適用や関数値化は `E1008`）。派生インターフェース `D` に対しては継承したメソッドも `D.m (ref d) ...` で呼び出せます。
- **引数・戻り値・出力引数展開（Phase 1〜3）**:
  - 引数には `extern def` と共通のスカラー・`bool`・ハンドル・`ref J`・`Maybe<ref J>`・`ref ZString`・`Maybe<ref ZString>`・`ref R`・`ref mut R`（スカラーまたは `@c_layout` レコード）・値渡しの `@c_layout` レコード（Phase 3）・`@count(k, T)` 付きのスライス／文字列（Phase 3: `IDWriteFactory::CreateTextLayout` など）を指定できます（所有インターフェース値 `J` を引数に渡す指定は `E1008` `com_owned_interface_argument`）。
  - 戻り値が `i32`（`HRESULT`）・`i32u`・`unit` などのスカラーの場合は C の戻り値をそのまま返却します。戻り値が値返しの `@c_layout` レコード `R`（Phase 3: `ID2D1RenderTarget::GetSize` など）の場合は、MSVC C++ メンバー関数規約に従い `this` の直後の第 2 引数として一時領域ポインターを渡し、構造体値を読み出します。
  - 戻り値が `Result<J, i32>`・`Result<Maybe<J>, i32>`・`Result<ZString, i32>`（Phase 2: `IShellItem::GetDisplayName` などの `[out] LPWSTR *`）の場合は、C シグネチャ末尾の `void **` / `LPWSTR *` 出力引数と `HRESULT` 戻り値へ自動変換します。`hr < 0` のときは出力スロットを参照せず `Error hr` を返し、`hr >= 0` のときは `Result<J, i32>` で null ポインター検査（null なら `Error E_POINTER` = `-2147467261i32`）、`Result<Maybe<J>, i32>` で `None` / `Some` 変換、`Result<ZString, i32>` で UTF-16 読み取りと `CoTaskMemFree` による解放を実行して `Ok` を返します。この `[out]` 変換は `extern def`（`SHCreateItemFromParsingName`、`D2D1CreateFactory`、`DWriteCreateFactory` など）でも同一規則で利用可能です。
- **`Com` モジュールの組み込み機能**:
  - `Com.clone :: ref I -> I`: vtable スロット 1（`AddRef`）を呼び出して新規所有参照を生成します。
  - `Com.cast :: ref I -> Result<J, i32>`: 目的型 `J` の IID 定数を用いて vtable スロット 0（`QueryInterface`）を呼び出します。
  - `Com.create :: string -> i32u -> Result<I, i32>`: コンパイル時 UUID 文字列リテラルの CLSID と `dwClsContext` から `ole32` の `CoCreateInstance` を呼び出します（非リテラル CLSID は `E1008` `com_clsid_not_literal`、不正 UUID は `E1008` `com_invalid_clsid`）。
  - `Com.Iid<I>` と定数値 `Com.iid`: `std/Com.tz` のオペークレコード `Com.Iid<'i>` は `extern def` 引数位置で `REFIID`（`const GUID *`）として渡され、`Com.iid` が型推論されたインターフェース `I` の 16 バイト `GUID` 定数アドレスを供給します（非インターフェース型引数は `E1005` `com_target_not_interface`）。
- **ターゲット・リンク・監査**: vtable 呼び出し・`Release`・`Com.clone`・`Com.cast`・`Com.iid` は OS 固有 API に依存せず全ネイティブターゲットで動作し、WebAssembly では `E1008` `abi_native_only` となります。`Com.create` または `Result<ZString, i32>` に到達したプログラムは Windows ターゲットで `-lole32` を自動付与し、非 Windows ターゲットでは `E2002` `platform_unsupported_api` を報告します。`extern interface` は `ffi` 権限および `--warn untrusted-extern` / `tsuzuri audit` の `W1010` の検査対象です（公開 C ABI 用の `--emit header` には出力されません）。

#### COM オブジェクトの実装（W26）

Tsuzuri 側で COM インターフェースを実装したネイティブオブジェクトを生成し、OS や C ホストへ渡すための機能です（標準コントロール・IMM32・`DragAcceptFiles` で要件を満たせる場合は COM オブジェクト実装は不要です）。UI Automation（`IRawElementProviderSimple` 等）、TSF（`ITfContextOwnerCompositionSink`・`ITextStoreACP`）、ドラッグ＆ドロップ（`IDropTarget`）、ファイルダイアログイベント（`IFileDialogEvents`）の実装に利用します。

- **メソッドテーブル型 `I.Methods`（Phase 1）**: 各 `extern interface I` に対し、コンパイラが同名の修飾レコード型 `I.Methods`（別モジュールからは `Module.I.Methods`）を合成します。インターフェースのメソッド名に `Methods` は使用できません（`E1001` `interface_member_reserved`）。`I.Methods` の各フィールドは `Com.IUnknown` の 3 メソッドを除く継承連鎖の全メソッド名に対応し、型は `FnPtr<ref I -> i64 -> P1 -> ... -> Pn -> R>`（引数なしの `m :: unit -> R` は `FnPtr<ref I -> i64 -> R>`）となります。第 1 引数は呼び出されたオブジェクト自身の借用 `ref I`、第 2 引数は `Com.object` に渡したトークン `i64` です。`I.Methods` は `Copy` ですが ABI 境界には配置できません（`E1008`）。
- **生成組み込み関数 `Com.object`（Phase 1〜2）**:
  - 単一インターフェース: `Com.object :: i64 -> I.Methods -> I`（参照カウント 1 のオブジェクトを生成し、所有参照 `I` を返却します）。
  - 複数インターフェース（Phase 2）: `Com.object :: i64 -> (I0.Methods, I1.Methods, ..., I_{k-1}.Methods) -> I0`（`2 <= k <= 8`）。返却型は先頭インターフェース `I0` であり、他のインターフェースは `QueryInterface`（または `Com.cast`）で取得します。同一インターフェースの重複は `E1008` `com_duplicate_interface`、一方の継承祖先が他方に含まれる冗長指定は `E1008` `com_redundant_interface`、9 個以上のタプル指定や `I.Methods` 以外の型は `E1005` / `E1008` となります。
  - `Com.object` の期待型がインターフェース型でない場合、または先頭 `I0.Methods` と一致しない場合は `E1005` `com_target_not_interface` となります。WebAssembly ターゲットから到達した場合は `E1008` `abi_native_only` です。
- **`IUnknown` 生成と参照カウント**:
  - `AddRef`・`Release` は 32-bit 符号なし参照カウントをアトミック操作で増減します（`AddRef` は `monotonic` かつオーバーフロー時トラップ、`Release` は `acq_rel` で 0 到達時にオブジェクト領域を解放）。
  - `QueryInterface` は `ppv == NULL` または `riid == NULL` のとき `E_POINTER`（`-2147467261i32`、`ppv` 非 NULL なら先に `*ppv = NULL` を設定）を返し、実装インターフェースおよびその全継承祖先に対して `AddRef` のうえ該当 vtable ポインターを格納して `S_OK`（`0`）を返します。`IID_IUnknown` に対してはどのインターフェースポインター経由でも常に先頭インターフェース 0 のアドレスを返し、COM 同一性規約を満たします。未対応の IID は `E_NOINTERFACE`（`-2147467262i32`）を返します。
- **呼び出し時の NULL 検査と型変換（Phase 1〜3）**:
  - `HRESULT` を返すメソッドでは、非 `Maybe` のポインター引数（`ref J`・`ref mut T`・`ref R`・`ref mut R`・出力ポインター `Result<J, i32>` / `Result<Maybe<J>, i32>`）が `NULL` の場合、および `@count` 付き配列バッファで要素数 `> 0` かつポインター `NULL`（または負長）の場合、ユーザー実装関数を呼び出さずに即座に `E_POINTER` を返却します。`Maybe<ref J>` の `NULL` は `None`、要素数 `0` かつ `NULL` の `@count` 配列バッファは空スライスとして許可されます。
  - Phase 3 では `@c_layout` レコードの値渡し引数（`IDropTarget` の `PointL` 等）および値返し（W25 の MSVC メンバー関数返却規約と対称な `(this, ret, ...)` 形式）、ならびに `@count` 付き `ref [T]`・`ref mut [T]`・`ref [R]`・`ref mut [R]`（`ITextStoreACP::GetText` 等）のコピーイン／コピーアウトをサポートします。
- **状態アクセスとスレッド安全性（`Com.anchor_error`）**:
  - COM オブジェクトは Tsuzuri の可変状態を所有せず、`Anchor.token` の `i64` トークンを保持します。メソッド実装内から `Anchor.read` / `Anchor.update` を呼び、失敗時は `Com.anchor_error :: Anchor.Error -> i32` で標準 `HRESULT` へ変換します（`Stale` → `RPC_E_DISCONNECTED` `-2147417848`、`WrongType` → `E_UNEXPECTED` `-2147418113`、`WrongThread` → `RPC_E_WRONG_THREAD` `-2147417842`、`Busy` → `E_ILLEGAL_METHOD_CALL` `-2147483634`）。
  - COM オブジェクトは agile（フリースレッド）ではありません。`Anchor` は生成元スレッド以外からのアクセスを `WrongThread` で拒否するため、STA スレッドで利用し、登録したイベントシンクやドロップターゲットは必ず `main` 終了前に解除（`Unadvise`・`RevokeDragDrop`・ウィンドウ破棄等）してください。`main` 終了後に OS がメソッドを呼び出した場合は W12 のコールバック境界規則により即座にトラップします（ただし `Release` のみはランタイム状態を参照しないため `main` 終了後も安全に解放されます）。

### コンパイル時定数

`const NAME: Type = expression` は、明示的な具象型注釈を持つ不変のコンパイル時定数を宣言するための構文です。定数名には `UPPER_SNAKE_CASE`（例: `const MAX_SIZE: i64 = 100`）を推奨します（これはコーディング規約上の推奨であり、構文上の大文字強制はありません。`const def` は関数のため `snake_case` を推奨します。詳細は [コーディングスタイル](#コーディングスタイル) 参照）。`.tz` および `.tc` のファイル内で宣言可能であり、型クラス定義用の `.tt` 内に記述した場合は `E1018` エラーとなります。
モジュール内限定の `private const` も宣言可能であり、通常の定数を外部モジュールから参照する場合は `Module.NAME` のようにモジュール修飾します。
定数は関数と同一の値名前空間に属するため、同名の関数やローカル変数との衝突は `E1001` エラーとなります。コード内での前方参照（定義より前の位置からの参照）も許可されており、プロジェクト内で未使用の定数であっても厳密に型検査および評価が行われます。
なお、互換構文として `@literal def NAME :: Type = expression`（例: `@literal def PI :: f64 = 3.14`）も同一のコンパイル時定数宣言として機能します。

```text
const ANSWER: i64 = LATER + 2
const LATER: i64 = 40
const GREETING: string = "hello"
const TABLE: [i64] = [20, 22]
```

定数の初期化式には、リテラル値（UTF-16／UTF-8 文字列および文字を含む）、配列、タプル、レコード、他の定数への参照とそのフィールド・添字参照、共有スライス読み取り（`ref xs[a..<b]`・`deref (ref xs[a..<b])`・`String.slice`／`String.sub`・`Utf8String.slice`／`Utf8String.sub`）、単項・二項の基本演算子（文字列連結 `+` およびパイプライン演算子 `|>` を含む）、`if` 条件式、数値型キャスト、`FixedArray.init`、`Int` モジュールの純粋関数群（`not` を含む）、`String`／`Utf8String`／`Char`／`Utf8Char` の純粋読み取り・変換関数、`Unicode` モジュールの純粋分類・テーブル参照関数、および `const def` 関数の呼び出し（後述。引数に union の case を書けます）が使用可能です。
条件分岐はコンパイル時に両分岐が静的型検査を受け、`if`、`&&`、`||` の実際の評価処理においては選択された側の式のみが評価されます。整数演算はビット幅に応じて厳密に折り返し処理され、ビットシフト量はビット幅に合わせてマスクされます。
整数のゼロ除算、`MIN / -1` によるオーバーフロー、定数同士の循環参照、および未対応の式が出現した場合は `E1026` エラーとなります。binary 浮動小数点は各ビット幅の最近接偶数丸め規則に従ってコンパイル時に正確に計算され、NaN、符号付きゼロ、非正規化数（subnormal）の意味論が忠実に保持されます。`f16` と `f128` の `+ - * /` が NaN を返すときは、同梱の整数ベース実装（`tsuzuri_soft_op`）と同じ規則の NaN（`+`・`-` は左辺の符号、`*`・`/` は両辺の符号の排他的論理和、ペイロードなし）で、実行時と符号まで一致します。`f32` と `f64` の NaN の符号は実行時には機械の命令が決めるので、定数は NaN であることだけを決めています。
浮動小数点数から整数へのキャストは、実行時と完全に同一のゼロ方向切り捨て、飽和演算、および NaN から 0 への変換が行われます。
decimal 型については、リテラル、符号反転、および同一型間の恒等キャストのみが許可され、四則演算、比較演算、および他形式との相互キャストはコンパイル時評価では拒否されます。
許容された純粋関数・`const def` 以外の関数や型クラスメソッドの呼び出し、連結リスト、`new` 式、ループ構文、`match` 式、`FixedArray.init` の実引数以外のラムダ式、`tzroutine { }`、排他借用・任意の共有借用束縛、および代入処理は、初期化式に直接は記述できません（`E1026`）。これらを使う計算は `const def` の本体に書き、初期化式から呼び出します。また、トップレベル `const` の最終型に `Vec<T>` を含めることはできません（`const def` 内で `Vec.to_array` により不変配列 `[T]` へ凍結して返却します）。

定数を値として使う箇所（`let t = TABLE`、値の引数、`GREETING + GREETING` など）には、コンパイル時評価が完了した値のリテラルノードが個別に展開され、所有権を持つメモリ実体が不用意に共有されることはありません。例えば `GREETING + GREETING` は 2 つの独立した文字列リテラルとして展開されます（変数への束縛後の move 規則は通常どおり機能します）。
`String.len (&GREETING)` のような `string` の定数の一時的な借用は、単一段階の完全適用呼び出しであり、かつ戻り値に借用を含まない関数呼び出しの最中にのみ許可されます。`string` など、プレーンデータでない値の定数を関数の戻り値として返したり、データ構造へ格納したり、段階的な部分適用へ引き渡したりしたい場合は、事前に `let value = GREETING` のようにローカル変数へ束縛してから借用してください（`E1013` になります）。

#### 読み取り専用の静的データ

値が「Copy な静的対象データ」だけでできた定数は、バイナリに読み取り専用の 1 つの実体（`.rodata` 静的データ）として置かれます。読むだけの使い方と `ref` での借用は、定数を作り直さずにその実体を直接指します。

- **静的対象データの型:** 整数、`f16`〜`f128` と decimal を含む浮動小数点、`bool`、`char`、`utf8char`、`unit`、不変配列 `[T]`（ネスト配列 `[[T]]` を含む）、およびそれらだけからなるタプル・レコード（利用者の `Drop` や非 Copy 制約を持たないもの）・固定長配列 `[T; N]`・単一ペイロード型または列挙型／負長ニッチ表現の union（`Maybe<[T]>` 等）です。オートマトン構造体のように `[T]` フィールドを複数含むレコードも静的データとして昇格します。非 Copy である `string`・`utf8string`・リスト・`Vec` を含む定数は対象外で、従来どおり値として展開します。
- **静的データを指す使い方:** `ref C`・`&C`、`ref C.field`・`ref C[i]`、`ref` 引数へ渡す `C` や `C.field`（`Array.len C`、`Array.sum C.table` など）、文字列補間のプレースホルダ、添字 `C[i]`・`C.field[i]`、`C.length`、フィールド `C.field`、スライス `ref C[a..b]`、固定長配列の定数を `ref [T]` 引数へ渡す `Array.sum Grid`、配列の定数を回す `for x in C` です。
- **値のままの使い方:** `let t = C`、`C` を値の引数や戻り値にする、`match C`、`C == D` は、これまでどおり評価済みの値の複製です。また、`let copy = deref (ref C)` や `let t = C.table` のように静的データから所有値を複製する場合は、`clone_value` が新しいヒープ領域へ複製するため、スコープ終了時の解放（`@tz.free`）が `.rodata` 領域へ到達することはありません。
- **借用の寿命:** 静的データへの借用は実行全体で有効です。関数の戻り値にする、`ref` フィールドを持つレコードへ格納する、ほかの関数へ渡す、クロージャーの本体で名前から読む、といった使い方が `E1013` にならず、借用どうしや書き込みと衝突しません。静的データは `ref mut` で借用できず（`E1013`）、move も書き込みもできません。`Routine.scope`・`Parallel.*` の結果が借用を持つこと、tzroutine が借用を持つ変数を捕捉すること（`E1013`）は変わりません。静的データの借用は region の検査を受けませんが、`'static` のような名前付きの region や lifetime の記法は追加していません。
- **上限:** 静的データは入れ子配列の要素バッファも含めプログラム全体で合計 4 MiB（4,194,304 バイト）までです。超えると、超えた定数の宣言を指して `E1026` になり、複製へ黙って戻ることはありません。評価前の定数の値は従来の予算（1,048,576 ノード）に数えます。
- **生成物:** 値は `@tz.static.<N>` の `private unnamed_addr constant` で、トップレベル配列は要素を `@tz.static.<N>.data`（`align 16`）に置き、レコード・タプル・ネスト配列・`Maybe<[T]>` の内部にある非空 `[T]` は `@tz.static.<N>.sub.<K>.data`（`align 16`）へ出力し、`%tz.array { ptr, i64 }` ヘッダで参照します（空配列は `zeroinitializer`、`Maybe.None` は `{ ptr null, i64 -1 }`）。`N` は到達順の連番で、定数ごとに 1 つ、使われたときだけ定義します。静的データは実行時の確保（`@tz.alloc`）を必要とせず、ネイティブと WASM のどちらでも読み取り専用データ（`.rodata`）として配置されます。WASM では線形メモリのデータ領域に入るので、ヒープに使える範囲（`__heap_base` から 16 MiB のアドレスまで）をその分だけ狭めます（`--wasm-max-memory` が小さすぎると、wasm-ld がリンクで失敗します）。import は増えず、threads や複数 `tzroutine` からロックなしで同時に読み取り・安全に複製できます。静的データを使わないプログラムの IR は変わりません。
定数間の依存参照のネスト深度は最大 128、1 つの定数の探索範囲は最大 1024 件、定数の評価は全体で最大 1,048,576 ノード（評価する式と値の複製ごとに数える）に制限されており、値として使う箇所への展開も 1 つの関数につき最大 1,048,576 ノードです。これらを超過した場合はコンパイラ上限を示す `E1026` エラーとなります。展開の上限は関数ごとに数えるので、大きな値を多くの関数が値として使うと、全体のメモリは関数の数に比例して増えます（静的データの読み出しと借用は複製しないので、この上限に数えません）。

#### コンパイル時に評価する関数（`const def`）

`const def` は、`const` の初期化式から呼び出せる関数を宣言します。表やテーブルの生成、チェックサム、数列など、ループや再帰が要る計算を、実行時の初期化なしで定数にできます。

```text
const def crc_entry :: i32u -> i32u = \index ->
    let mut value = index
    for _ in 1 .. 8 do
        value = if (value & 1) == 1 then (value >>> 1) ^ 0xEDB88320 else value >>> 1
    value

const def crc_table :: [i32u] =
    new [i32u](256, \i -> crc_entry (i as i32u))

const CRC_TABLE: [i32u] = crc_table()
```

`const` は `def` のシグネチャだけに付けます。実装側の `fn`・`and`・`let` はシグネチャから引き継ぐので、`const fn`・`const let`・`const and` は `E0002` です。`private const def`、`export const def`（`const export def` は `E0002`）、`const def rec` と `and` による相互再帰（`and` のシグネチャは `const` を引き継ぎます）も書けます。ソース種別の規則は `def` と同じです。`@cpu` と併用はできません。

**シグネチャの規則（`E1026`）:** 型変数と制約を持たない具体的なシグネチャで、引数と結果が「値型」だけです。値型は、整数、2 進浮動小数点、decimal、`bool`、`unit`、`char`、`utf8char`、`string`、`utf8string`、配列 `[T]`、固定長配列 `[T; N]`、タプル、レコード、union（型引数と構成する型も値型）です。関数型、参照（`ref`・`&`）、リスト `[|T|]`、`Vec` などの std のコレクション、`dyn`、`Rc`・`Arc`、SIMD 型、`extern type` のハンドル、利用者の `Drop` を持つ型は使えません。実装がシグネチャより少ない引数しか名前を付けず、残りが関数型の結果になるものも同じ理由で拒否されます。decimal は引数・結果として受け渡せますが、演算は拒否されます。

**本体に書けるもの:**

| 分類 | 使えるもの | 使えないもの（`E1026`） |
| --- | --- | --- |
| 値 | 数値、`bool`、`unit`、文字、文字列、配列（`new [a, b]` を含む）、固定長配列、タプル、レコード（更新 `{ r with f = v }` を含む）、union の構築、局所 `Vec<T>`（`const def` 実行フレーム内でのみ保持でき、`Vec.to_array` で凍結してから返却する）、共有スライス読み取り `ref xs[a..<b]`（`deref` による複製・添字・長さ・`for` 反復を含む）、他の定数への参照 | リスト `[\|..\|]`、共有スライスおよび許可された読み取り／局所 `Vec` 更新引数以外の `ref`・`&`・`ref mut`・`&mut` 束縛、排他スライス、文字列補間 |
| 演算 | 算術（文字列連結 `+` を含む）、比較、論理（`&&`・`\|\|` は短絡）、ビット演算、べき乗、単項演算、パイプライン演算子 `\|>`、数値型の `as`、文字列の `.length`・添字（UTF-16 コード単位、`utf8string` はバイト） | decimal の演算、レコード・タプル・配列・union 全体への演算子（`==` など。フィールドや要素を比べます）、`@checked`、`try` |
| 束縛と制御 | `let`、`let mut` への再代入および局所 `let mut` をルートとする配列・固定長配列・`Vec` 要素／レコードフィールドへの代入・複合代入（`arr[i] = v`、`v[i] = x`、`grid[y][x] += 1`、`rec.f = v` 等）、`if`、`match`（パターンとガード。active pattern は関数の呼び出しなので使えません）、`while`、範囲の `for`、配列・`Vec`・共有スライス・文字列の `for`、`break`、`continue` | 局所 `let mut` 以外への代入 |
| 配列・`Vec` | `xs[i]`、`xs.length`、`new [T](n, f)`、`FixedArray.init f`（`f` はラムダか、引数 1 個の `const def` または許容された純粋組み込み関数）、局所 `Vec` 操作（`Vec.empty`、`Vec.with_cap`、`Vec.of_array`、`Vec.to_array`、`Vec.len`、`Vec.cap`、`Vec.is_empty`、`Vec.push`／`Vec.push_mut`／`Vec.push_owned`、`Vec.pop`、`Vec.clear`、`Vec.truncate`、`Vec.reserve`、`Vec.set`、`Vec.swap`、`Vec.get`、`Vec.clone` 等） | 上記以外のラムダ、関数値、部分適用、`Vec` を `const`／`const def` の引数や最終結果として使用すること |
| 呼び出し | `const def` の完全適用（再帰を含む）、`Int.*` の全純粋整数組み込み、`not`、`FixedArray.init`、`String`／`Utf8String` の読み取り・変換関数（`len`・`slice`・`sub`・`decode_at`・`count_chars`・`chars`・`to_u16`・`of_u16`・`to_bytes`・`as_bytes`・`from_bytes`・`from_slice`・`from_slice_lossy`・`is_valid`・`valid_up_to`・`compare`・`from_utf8`・`from_utf8_lossy`・`of_str`・`is_well_formed`・`to_well_formed`・`clone`）、`Char`／`Utf8Char` 変換・ASCII 判定、`Unicode` の純粋分類・テーブル参照（`version`・`category`・`is_alphabetic`・`is_whitespace`・`is_cased`・`is_case_ignorable`・`is_join_control`・`simple_case_fold`・`simple_case_folding`・`property_ranges`）（`|>` による最終引数供給を含む） | 上記以外の `const def` でない関数・std／組み込み関数（`Array.sum`、`str` など）、型クラスメソッド、`extern` |

ループの変数、`match` の束縛、再代入および局所 `let mut` 要素・フィールド更新の意味は実行時と同じです（別のローカル束縛が保持する配列やレコードは値意味論を保ち、更新の影響を受けません）。評価順序も実行時と同じで、引数は左から右、`e |> f a` は `e` の後に `a`、要素代入 `p[i] = v` は右辺 `v` の後に場所・添字、複合代入 `p[i] += v` は場所・添字を 1 回評価してから右辺 `v` を評価、`&&`・`||` は短絡、`if` は選んだブランチだけ、範囲は start・step・finish を一度ずつ、配列の `for` は添字の昇順、`match` は arm の順（ガードが偽なら次の arm）です。

整数・浮動小数点・`as` は、定数の初期化式と同じ規則で計算するので、実行時と同じ結果になります（整数は型の幅で折り返し、シフト量はビット幅でマスク、2 進浮動小数点は最近接偶数丸め、浮動小数点から整数への変換は飽和します）。同じ `const def` を実行時に呼んだ結果と、定数の値が一致することが契約です。

`const def` は通常の関数でもあります。型検査・所有権検査・コード生成は `const` のない関数と同じで、実行時に呼べば実行時に計算します。コンパイラが評価するのは、`const` の初期化式から（`const def` を経由して）呼ばれた場合だけです。評価した値は、他の定数と同じく、利用ごとに型付きリテラルとして展開されます。`const def` の本体は、どの定数からも呼ばれなくても、シグネチャと本体が検査されます。宣言の順序は自由で、`const def` が定数を参照してもよく、循環は `E1026` です。

実行時に trap する操作は、評価中はコンパイルエラー `E1026` になり、trap の種類がメッセージに入ります。

| 条件 | メッセージ（先頭） |
| --- | --- |
| 整数の `/`・`%`・`Int.div_floor`・`Int.rem_floor` のゼロ除算、`MIN / -1` | `const division trapped on zero or signed overflow` |
| 符号付き整数の負の指数、`Int.wrapping_pow` の負の指数 | `const power trapped on a negative exponent` |
| `Int.clamp` で `low > high` | `const evaluation trapped: Int.clamp lower bound exceeds upper bound` |
| 範囲外・負の添字またはスライス境界 | `const evaluation trapped: index out of bounds` |
| 範囲の step が 0 | `const evaluation trapped: range step is zero` |
| `new [T](n, f)` の `n` が負 | `const evaluation trapped: negative array length` |
| `Vec.with_cap n` の `n` が負 | `const evaluation trapped: negative Vec capacity` |
| `Utf8String.decode_at` のオフセットが文字境界外 | `const evaluation trapped: invalid UTF-8 character boundary` |
| `Utf8Char.of_u32_unchecked` の不正なスカラー値 | `const evaluation trapped: invalid Unicode scalar value` |
| `Utf8String.of_str` の引数が孤立サロゲートを含む | `const evaluation trapped: unpaired surrogate in Utf8String.of_str` |
| どの arm にも一致しない（`for` の分解パターンなど） | `const evaluation trapped: no pattern matched` |

資源上限は、評価全体で 1 つの予算（1,048,576。評価する式 1 個と、値 1 個の複製ごとにその値のノード数を引きます）、`const def` の呼び出しの深さ 128、値の入れ子 128、配列の長さは残りの予算以下、さらに 1 回の定数評価における局所 `Vec` の仮想確保総バイト数は 16 MiB（16,777,216 バイト）・単一 `Vec` の要素数／容量上限は 262,144 要素です。評価器は Rust の再帰を使わないので、再帰の深さでコンパイラの stack を使い切ることはありません。超過は `E1026`（`compiler limit` または `128 nested const def calls`）です。予算はプログラム全体の全定数で共有するので、大きな表の後に宣言した定数で超過することがあります。

| コード | 条件 |
| --- | --- |
| `E0002` | `const fn`・`const let`・`const and`・`const export def` |
| `E1026` | シグネチャに型変数・制約がある、引数・結果が値型でない |
| `E1026` | 本体に使えない式、`const def` でない関数の呼び出し、部分適用・関数値としての使用 |
| `E1026` | 評価中の trap、循環、資源上限の超過 |

### 関数の宣言と適用

関数名の命名規則には簡潔なスネークケース（`snake_case`）を推奨します。`sum` や `dist` のように短く非説明的な名称を選び、`Module.fn` でモジュール名の意味を繰り返さないことを原則とします（これはコーディング規約上の推奨事項であり、構文上の強制ではありません。詳細は [コーディングスタイル](#コーディングスタイル) 参照）。

```text
def add :: i32 -> i32 -> i32 = \x y ->
    x + y

export def answer :: i32 = add 20 22
```

関数は `def name :: 引数型 -> ... -> 返却型 = \引数 -> 本体` の形式でシグネチャ宣言と実装を一体として記述します。
`= \left -> \right -> body` と `= \left right -> body` は同一のカリー化関数を表現します。型の記述に続く `=` の直後で改行を入れることも可能です。
関数名と型シグネチャの区切り記号は必ず `::` でなければなりません。`def twice : i32 -> i32 = \x -> x * 2` のように単一のコロン `:` を用いた記述は、`@literal def`、`extern def`、`and`、および型クラス内のメソッドを含むすべての `def` 構文において構文エラー `E0002` となります（単一のコロン `:` は、`let`、`const`、およびレコードフィールドの型注釈専用です）。
従来のスタイルとして、`def name :: 型` によるシグネチャ宣言と `fn name 引数名 ... = 式`（または `let name = ラムダ式`）による実装を同一ファイル内で分離して記述する形式も受理されます（両者が隣接している必要はありません）。この場合の実装側の `let` は、エントリーポイントの通常束縛ではなくモジュール関数の定義として扱われます。なお、`export` 指定は必ず `def` 側に付与します。
同一名の重複宣言や、宣言のみが存在して実装が欠落している場合はエラーとなります。
引数列は半角スペースで区切って記述します。実装側で引数の一部のみを名前で受け取った場合、関数本体は残りの引数を受け取るカリー化された関数値を返します。
引数を一切取らない関数（値）は `def answer :: i32 = ...` と直接本体を記述し、呼び出し側は `answer()` で呼び出します。
なお、`unit` 型の引数を取る関数は通常の一引数関数であり、引数なしの関数とは明確に区別されます。
引数を変更可能なローカル変数として受け取りたい場合は、`def update :: i64 -> i64 = \mut value -> ...` のように `mut` を指定できます。

**Tsuzuri のすべての関数は完全にカリー化されています。** `add x y` という呼び出しは、数学的に `(add x) y` と同一の左結合の関数適用であり、`add x` は残りの引数を受け取る独立したファーストクラスの関数値として扱えます。名前付き関数、匿名関数、型クラスのメソッド、組み込み関数、高階関数の引数のいずれにおいても、[`dyn` 型の値のメソッド](#動的ディスパッチdyn)の部分適用を除き、この規則に例外はありません。関数適用はあらゆる二項演算子よりも強く結合するため、式を引数として渡す場合は `add (x + 1) (y * 2)` のように丸括弧で囲む必要があります（負数のリテラルを渡す際も `f (-1)` のように括弧で囲みます）。
借用参照を引数へ渡す際は、括弧なしで `f ref x`、`f ref mut x`、`f deref r` と自然に記述できます。`ref`、`ref mut`、`deref` の被演算子は単一の項を形成するため、後続にさらに別の引数が続く場合は `f (ref mut x) 1` のように括弧でグループ化します（詳細は [Ownership / Borrowing](#ownership--borrowing) 参照）。
Rust 互換の記号記法においても、空白の後に被演算子を隣接させて記述することで、`f &x y`、`f &mut x 1`、`f *r` のように単一の引数として正しく解釈されます。
引数の型シグネチャが静的に確定している呼び出しにおいては、借用、再借用、および参照外しの明示的な指定を省略することが可能です。
例えば `ref string` を受け取る `String.len` 関数に対しては単に `String.len text` と記述でき、これは `String.len ref text` や `String.len &text` と完全に同等の共有借用として処理されます。
`ref mut T` 引数に対する可変変数や排他参照の受け渡し、ならびに値引数に対する参照の受け渡しにおいても、必要な操作が自動的に補完されます。
この自動補完は、通常の関数、関数値、型クラスメソッド、組み込み関数、部分適用、パイプライン演算子 `|>`、およびアクティブパターン認識関数の追加引数のすべてで共通して適用されます（所有権、可変性、および生存期間の安全性制約が損なわれることはありません）。
なお、`a * b` や `a*b`、`a & b` は従来どおり二項演算子として扱われ、`&&` は常に論理積を表します（`a *b` は `a` に対して `*b` を引数として適用する関数呼び出しとなります）。
`f x.field` は `f (x.field)`、`(f x).field` は関数呼び出しの結果に対するフィールドアクセスとなります。
識別子に隣接した `xs[index]` は配列の添字アクセスを表し、空白を空けた `f [x, y]` は配列リテラルを引数として渡す関数適用となります。
空白による関数適用が改行を跨ぐのは、最も内側の括弧が丸括弧 `( ... )` のときだけです（GD51 D1。行頭の `*b`・`&b` と、`->`・`then`・`else`・`do` の本体が終わった直後の行を除く）。演算子の直後で改行した場合や、丸括弧・配列・レコード・波括弧ブロックの内部では式を改行して継続でき（関数適用の引数を改行で並べる場合は `( ... )` で囲みます）、行頭に置かれた `|>`、`>>`、`<<`、`||`、`&&` も前の行の式から継続する演算として解釈されます。複数のローカル束縛を含む長い関数本体には、`= { ... }` またはインデントブロック構文を使用します。

関数型の表記もカリー化規則に対応しており、`i32 -> i32` や `i32 -> i32 -> i32` のように記述します。
`('a -> 'b) -> 'a -> 'b` は、「関数を一引数として受け取る」高階関数の型を表します。
矢印記号 `->` は右結合であるため、`i32 -> i32 -> i32` と `i32 -> (i32 -> i32)` は完全に同一の型です。
関数を引数として受け取る場合は、`(i32 -> i32) -> i32` のように左辺を明示的に丸括弧で囲む必要があります。
部分適用された中間関数も通常の関数型を持ち、レコードのフィールド、配列の要素、関数の引数や戻り値として自由に取り扱うことができます。
関数型でない値に対してさらに引数を適用しようとした場合はコンパイルエラーとなります。
`fn f x y = body` は `\x -> \y -> body` の構文糖衣であり、`body` 式は両方の引数が揃った時点で初めて評価されます。
一方、`fn f x = { ...; \y -> body }` のように途中にブロックを挟んだ形式では、最初の `f x` が呼び出された時点でブロック内の処理が評価されます（後続引数の評価順序をこの段階より前へ勝手に移動することはありません）。
互換用構文として `fn f(x: i32) -> i32 { x }` や `f(x)`、`fn(i32) -> i32` といった記法も受理されます。旧形式の複数引数呼び出しも内部的にカリー化され、`f(x, y)` は `f x y` と同一の関数適用として処理されます。
なお旧構文の `fn name :: ...` はエラーとなり、正規の `def name :: ...` への移行が求められます。
引数を取らない関数値（明示的に呼び出す thunk）の型は `fn() -> i32` として表現されます。

#### インライン・コールド経路制御属性（`@inline`・`@cold`）

トップレベル関数の `def` シグネチャの直前（`private`・`export`・`const`・`pure` より前、`@no_alloc` や `@cpu` 等の他属性とは任意順序）に、以下の最適化ヒント属性を指定できます（F18）。

| 属性 | 対応する LLVM 関数属性 | 動作 |
|---|---|---|
| `@inline` | `inlinehint` | コスト閾値を緩和して呼び出し元へのインライン展開を促す |
| `@inline(always)` | `alwaysinline` | 非再帰関数の内部本体を強制的にインライン展開する（直接・相互再帰サイクル上の関数は無限展開防止のため自動的に `inlinehint` へ降格） |
| `@inline(never)` | `noinline` | インライン展開を抑止して関数呼び出し境界を維持する |
| `@cold` | `cold` | 実行頻度が低いコールド経路として分岐予測およびコード配置でホット経路から分離する（`@inline(never)` 等と併用可） |

- **意味論・公開 ABI の完全保持**: これらの属性を付与・変更・削除しても、関数の型、所有権・借用規則、左から右への評価順序、整数オーバーフロー・丸め・NaN、トラップ位置、および `export def` の公開 ABI ラッパーは一切変化しません（`tsuzuri api-diff` でも互換な変更として扱われます）。ジェネリック関数では単相化されたすべての具体化関数へ属性が引き継がれます。
- **ビルドモードとの協調**: `-O0` や未最適化のデバッグ情報出力（`-g`）、および `--backend fast` では強制インライン展開を抑止または無視し、デバッグ時のステップ実行やビルド速度を損ないません。`@inline(never)` が付与された関数は、型付き AST 簡約パス（`TSUZURI_SIMPLIFY=on`、PR70）でもインライン展開されません。`@cpu` マルチバージョニング関数に `@inline(always)` を併用した場合は、ディスパッチスタブおよびベースライン版で `alwaysinline` を維持しつつ、拡張命令版（`avx2` 等）を `inlinehint` に留めることで未検証 CPU 上への拡張命令漏出を防止します。
- **構文・配置検査（`E0002`）**: `@inline` 系属性の重複・矛盾指定（`@inline(always)` と `@inline(never)` の併用など）、`@cold` の重複、不正な引数（`@inline(foo)`・`@cold(1)` など）、ならびにトップレベル `def` 以外（`extern`、`@literal def`、`fn` 実装側、型クラス・インスタンス内メソッド、レコード、式位置など）への指定はすべてコンパイルエラー `E0002` として拒否されます。

### コーディングスタイル

Tsuzuri の公式コーディング規約は、Linux kernel coding style の設計思想（単純明快・浅いネスト・短い関数と短い局所変数・WHAT／WHY を簡潔に述べる先頭コメント・所有権と排他制御の明確な分離）を、Tsuzuri のオフサイド構文と所有権モデルへ適合させたものです。
**以下の項目は特記のない限りコーディング規約上の推奨事項であり、パーサーや型検査器が構文・型エラーとして強制する規則ではありません。** コンパイラまたは `tsuzuri fmt` が実際に強制する挙動は各項に明示して区別します。

1. **インデントとブロック構造（Ch.1）**:
   - インデントは **4 スペース** とします（`tsuzuri fmt` は 4 スペースを自動適用します。パーサー自体はハードタブを無条件には拒否しませんが、オフサイド構文解析がバイト単位の列位置を参照するため、ハードタブとスペースを混在させないことが必須です）。
   - 関数内の制御ネストは **原則 3 段以内** を推奨します。3 段を超える場合は `let!`（`Result`／`Maybe` の早期短絡）、ガード節、または補助関数への分割によって平坦化します（Ch.1・Ch.7）。
   - `match` と各 `|` アームは同一の列に揃えることを推奨します。
   - **1 行に複数の文や複数の束縛を書かない** ことを推奨します。
2. **行の長さと文字列リテラル（Ch.2）**:
   - 1 行は **80 カラム** を基準とし、カリー化型シグネチャ（`def ... :: ...`）は最大 **100 カラム** を目安とします（推奨。`tsuzuri fmt` は行幅による自動改行を行いません）。長い型制約は次行インデントの `@'a: Trait` 記法で、長い式は行頭 `|>` パイプラインで折り返します。
   - **エラーメッセージや表示用の文字列リテラルは `grep` 検索性を保つため途中で分割しない** ことを推奨します。
3. **関数定義と条件分岐の標準形（Ch.3）**:
   - 関数定義は **`def name :: Type = \args ->` ＋インデントブロック** を標準スタイルに一本化します（推奨。`def` と `fn`／`let` の 2 行分離や `{ ...; }` ブロックは互換構文としてパーサーが引き続き受理しますが、新規コードでは標準形を使用します）。
   - 複数行の条件分岐は `if ... then` / `elif ... then` / `else` を使用します（なお、改行を挟んだ `else if` はパーサーが `E0002` で拒否するため、`elif` の使用は構文上の強制事項です）。
   - トップレベルの関数宣言どうしの間は空行 1 行で区切ることを推奨します。
4. **命名規則とシンプル命名 2 大原則（Ch.4・Ch.12）**:
   - 型・共用体ケース・モジュール・型クラスは `PascalCase`（モジュール名・型名・型クラス名の先頭英大文字はコンパイラが強制します）、関数・フィールド・局所変数は `snake_case`（推奨）、**コンパイル時定数（`const`）は `UPPER_SNAKE_CASE`（例: `const MAX_SIZE: i64 = 100`）** を推奨します（構文上の大文字強制はありません。また `const def` は関数のため `snake_case` を推奨します）。
   - **局所変数名**は `i`, `n`, `x`, `xs`, `tmp`, `acc` のように短く簡潔にし、型名を埋め込むハンガリアン記法は使用しないことを推奨します。
   - **公開関数・標準ライブラリ関数の命名 2 大原則**（推奨および標準ライブラリ設計基準）:
     - **(A) C 標準ライブラリ流の簡潔・非説明的命名**: `printf`・`stat`・`bsearch` のように短く明快な名称とし、`calculate_total`・`distance_of` のような冗長な説明語を避けます（例: `sum`, `dist`）。
     - **(B) `Module.fn` の意味重複禁止**: モジュール名がすでに表現している概念や対象型名を関数名で繰り返しません（例: `Dir.mkdir` ではなく `Dir.make`、`ByteWriter.write_byte` ではなく `ByteWriter.u8`）。
5. **型別名・数値リテラル表記・関数規模・コメント・データ構造・属性・戻り値・エディタ設定（Ch.5, 6, 8, 11, 15, 16, 18）**:
   - 構造を隠蔽するだけの不透明なラッパー的 `type` エイリアスは作成しないことを推奨します（Ch.5。型システム上で区別が必要な場合は単一ケース `union` を使用します）。整数型名は既存の `i8`〜`i128`・`i8u`〜`i128u`（および `byte`／`ubyte`／`sbyte`）を維持します（`u8` 等は引き続きコンパイラが `E1004` で拒否します）。
   - **数値リテラルのサフィックス 2 段階優先ルール**: ① 宣言の型注釈・関数の仮引数／戻り値型・配列要素型・演算相手などから期待型が確定している箇所では**サフィックス省略を第 1 優先**とします（例: `const LEN_BASE: [i16u] = [3, 4, 5]`、`const LEN_EXTRA: [ubyte] = [0, 1, 2]`、`let price: d64 = 1200`）。② リテラル自身で型を確定させる必要がある箇所では、`10sbyte`・`10byte`・`10ubyte`・`3i16u`・`1200d64` のような型名・別名サフィックスではなく、**全小文字の正準短縮サフィックス**（`10y`（`i8`／`sbyte`）、`10uy`（`i8u`／`byte`／`ubyte`）、`3us`（`i16u`）、`0il`（`i64`）、`1200m`（`d64`）等）を第 2 優先として使用します（`tsuzuri fmt` は型名・別名サフィックスを短縮形へ正規化します）。
   - 関数は単一責務で **1〜2 画面（48 行前後）以内・局所変数 5〜10 個以内** を目安とすることを推奨します（Ch.6）。
   - コメントは関数先頭の `///` に **WHAT / WHY** を簡潔に記述し、関数本体内に **HOW** を説明するコメントを過剰に書かないことを推奨します（Ch.8）。
   - スレッドやスコープを跨ぐ共有所有権は明示的な参照カウント（`Rc`／`Arc`）で行い、排他制御（`Mutex`／`RwMutex`）と役割を分離します（Ch.11。なお、非 `Send`／非 `Sync` の `Rc` を `tzroutine` へ捕捉させる操作はコンパイラが `E1013` で強制拒否します）。
   - 3 行を超える関数に対して計測根拠なく `@inline`（または `@inline(always)`）を付与しないことを推奨します（Ch.15）。
   - 述語関数（`is_*`, `has_*` 等）は `bool` を返し、失敗し得る操作は `Result` または `Maybe` を返すことを推奨します（Ch.16）。
   - ソースファイル内にエディタ固有の modeline（`vim:`・`emacs` 等の設定コメント）を記述しないことを推奨します（Ch.18）。

### 純粋関数（`pure def`）

`pure def` は純粋性の表明です。通常の `def`、クロージャ、特殊化したコールバックも含め、
到達する処理に外部入出力、時計、共有可変状態、tzroutine の起動と待ち、GPU、dyn、利用者の Drop がないことを検査します。
`ref mut` 引数と可変引数束縛は `E1029` です。無修飾の引数は共有借用（解放不要な Copy 値は値渡し）、
明示の `own T` は所有値です。`own` は再帰的にプレーンデータだけを受け取り、参照・Rc／Arc・ハンドル・関数・dyn・利用者の Drop を含みません。
排他参照を持つ record も共有 view では読み取り専用です。その view を通した書き換え・排他的な再借用は `E1014` です。
型変数・制約を使え、未使用の generic な本体と、各特殊化の純粋性・所有値の条件を検査します。
`pure (T -> U)` は関数値の呼び出し契約で、物理的な引数規約は通常の矢印型と同じです。
純粋な値を通常の関数型へ弱めることはできますが、未知の通常 callback を純粋と仮定しません。
未使用の generic 関数が明示的に純粋な callback を返す場合も、その本体・閉じた捕捉先の既知の効果を検査します。
作る側が通常の `def` でもこの義務は変わらず、通常の戻り callback には保証を広げません。
`pure def f :: A -> (B -> C)` は factory の段階だけを保証し、戻る関数の実行は保証しません。
入れ子の純粋な結果の境界と、class メソッドの括弧で区切った戻り段階も保持します。
純粋な実装は宣言した段階の全引数を束縛し、block から残りの関数を返して段階を短縮する形は `E1029` です。
途中の計算やトラップを後ろへ動かす eta 展開はしません。途中で計算する factory は戻り段階を括弧で宣言し、
返る関数も純粋なら `A -> pure (B -> C)` とします。通常の `def` の途中評価は変えません。
型を推論する `#関数` と明示する `(#関数: 型)` のどちらでも純粋な対象は通常の要求へ弱められますが、逆向きは許しません。
class の純粋なメソッドは既定実装と全 instance を検査し、instance の `pure fn`、`@cpu` の各版も検査します。
標準 `IO` の遅延アクションの構築は許しますが、捕捉値の即時効果と解放は検査し、`IO.Run` やオペークな thunk の実行は禁止です。
本体の局所的変更・確保・明示的複製は許されます。明示した Parallel は callback 全体を検査して許可します。
オペークな通常の関数・dyn、利用者の共有状態は許可しません。ランタイム（スケジューラ）の内部状態だけが例外です。
自動並列化、逐次との失敗順序・停止の同一性は保証しません。
`pure` 自体は LLVM のメモリ属性・停止性・無トラップ・投機実行の保証ではありません。
整数の値引数と整数結果を持つ関数に、独立した既存の `memory(none)` の証明もある場合だけ、
同じ基本ブロック内の同一引数の後続呼び出しを再利用します。最初の呼び出し、トラップ、評価順序は保ち、
参照・浮動小数点・所有結果の共有、永続的 memo cache、分岐をまたぐ移動は行いません。
標準 Char の ASCII 6 関数と Random の明示 seed の PCG 3 関数、`Random.Pcg64` の 22 関数（シード列 `seed_sequence`・`seed_sequence_spawn`、生成器、分布。OS からシードを取る `pcg64_from_os` を除く）、`RandomTensor` の生成関数（ビューへ書き込む `shuffle_axis` を除く）にも明示の純粋契約があります。
GPU の効果検査は同じ問い合わせを共有しますが、backend 固有の制限と利用可能性の検査は省略しません。
具体例と制限は[純粋関数](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/expressions/functions.md)にあります。

### 匿名関数と捕捉

```text
def add :: Add<'a> -> 'a -> 'a = \x -> \y -> x + y

def answer :: i32 =
    let offset: i32 = 20
    let shift = \x -> x + offset
    let increment = add 1i32
    increment (shift 21)
```

匿名関数（ラムダ式）は、Haskell と同様のバックスラッシュを用いた `\引数 -> 本体` の構文で記述します。`\x y -> 式` のように複数の引数を並べることも、`\x -> \y -> 式` のようにネストして記述することも可能です。バックスラッシュを伴わない旧ラムダ `x -> e` は `E0004`（`legacy_lambda_rejected`）で拒否されます。
例えば `let f = \x -> \y -> \z -> x + y + z` に対して `f 2 3 4` を評価すると、計算結果は `9` となります。
引数の型は、明示的な型注釈、呼び出し元の文脈、および関数本体の処理から自動的に双方向推論されます。関数呼び出しの実引数として渡されたラムダ式は他の引数よりも後回しで型検査され、パイプライン演算子 `xs |> f` では左辺の `xs` が先行して検査されるため、`texts |> Array.mapr (\t -> t.length)` のようなコードでもラムダ式の引数 `t` の型がスムーズに推論されます（式の評価順序自体は変わりません）。
型を書かずに `let` で束縛したラムダの引数の型は、後の使用で決まります。`let scale = \v -> v * 3 + 1` を `xs |> Array.map scale` のように仮引数が `ref T` の callback へ渡すと、直接書いた `Array.map (\v -> v * 3 + 1)` と同じく要素の値を読みます（規則は [Ownership / Borrowing](#ownership--borrowing) の callback の段落にあります）。
`let f: i32 -> i32 = \x -> x + 1;` のように束縛側に型注釈を付与することも可能です。
また、`\(x: i32) y -> x + y`、`\(f: i64 -> i64) x -> f x`、`\(x, y) -> x + y`、`\() -> 42` のように、引数位置での型注釈、パターンの構造分解、および unit パターンの指定にも柔軟に対応しています。
旧構文の `fx x -> 式` は廃止され、`fx` は通常の識別子名として解放されています。
引数パターンの網羅性は静的には検査されず、適用時にパターンが不一致となった場合は実行時トラップが発生します。`\x when x > 0 -> x * 2` のように引数の直後に `when` ガード条件を記述した場合、条件が false となった適用もパターン不一致として安全にトラップします。
なお、`f ()` は `unit` 型の値を 1 つ渡す呼び出しであり、引数なしの呼び出し `f()` とは厳密に区別されます。
`f (x, y)` はタプル値を 1 つ渡す呼び出しです。互換用のカリー化関数が複数の非タプル引数を要求している文脈に限り、従来のカンマ区切り適用としても解釈されますが、構文の曖昧さを避けるため、タプルを事前に変数束縛するか、空白適用の `f x y` を使用することを推奨します。
匿名関数の本体コードは、クロージャ作成時ではなく、実際に関数が呼び出された適用時に評価されます。
再帰関数を定義したい場合は、ラムダ式ではなく `def rec name :: 型 = ラムダ式` の名前付き関数構文か、関数の中の `let rec name = \x -> ...`（[ローカルな `let rec`](#ローカルな-let-rec)）を使用してください（通常のローカルな `let` 束縛は非再帰かつ単相として処理されます）。

外側のスコープに存在する変数は、クロージャの生成時に環境へと捕捉（キャプチャ）されます。Copy 型の値はコピーされ、文字列などの非 Copy 型の値はクロージャ環境へと move されます。関数値の型は捕捉した値を表さず、名前付き region も書けないので、関数値を返す呼び出しの結果がどの引数の借用を持つかは、呼び出す関数の本体から決まります（[関数の結果が持つ借用](#関数の結果が持つ借用)）。また、どの関数値も tzroutine へ渡せるため、計数が atomic でない `Rc`／`Rc.Weak` とそれを持つ値は捕捉できません（`E1005`）。`Arc` は値が `Rc` を持たなければ捕捉でき、関数値の複製は `Arc.share` と同じく所有者を増やします（[Rc / Arc](#rc--arc)）。
捕捉された変数は環境内部で常に不変（immutable）として扱われます。外側スコープで宣言された可変変数 `let mut` を捕捉した場合であっても、匿名関数の内部からその外側の変数を再代入して書き換えることはできません。
関数値自体は Copy 特性を持ちますが、環境を保持している場合は、文字列、集約値、および内包する関数値を含めて、完全に独立した環境スナップショットをディープコピーして複製します（関数を呼び出すために値を取り出す際も同一の規則が適用されます）。
これにより、内部で所有値を消費するような匿名関数であっても安全に繰り返し呼び出すことが可能です（通常の文字列束縛自体は非 Copy のまま安全に維持されます）。
関数値がスコープを脱出した時点で、環境メモリと残存する所有値は即座に解放され、ガベージコレクタ（GC）のオーバーヘッドは一切発生しません。
変数を捕捉しない純粋な関数値であれば環境の動的確保は発生せず、既知の関数の完全適用呼び出しも直接の機械語関数呼び出しへと最適化されます。
ターゲットのポインタ幅に収まる単一の整数、真偽値、または f32／f64 の捕捉に対しては、関数ディスクリプタの環境欄に値をインプレース格納（`immediate_capture`）してヒープ確保を完全に消去します（値の独立したスナップショットという言語意味論は一切変わりません）。所有権を持つ値、複数変数の捕捉、またはポインタ幅に収まらない広幅値に対しては、安全に通常のヒープ環境が選択されます。
なお、巨大なデータ構造の捕捉や、多重にネストしたクロージャ環境の複製が必ずしも軽量であるとは限らない点には留意が必要です。
変数や Copy のレコードのフィールドにある関数値の呼び出しが、その変数の最後の使用だと判定されると、環境は複製されず、呼び出しへムーブされます。`IO` の値を 1 回だけ実行するときも同じです。ただし、`Rc`・`Arc`（弱参照を含む）、`Drop` を実装した値、Objective-C・COM のオブジェクトのどれかを扱うプログラムでは、最後の呼び出しも上の規則に従います（標準ライブラリの `Maybe` と `Result` のブロックを除く。ただし `try` の中で `@checked` を含む継続は除く）。複製を省くと、解放の時点や `Arc.strong_count` の値が変わるからです。このムーブで変わるのは、`Alloc` で数えられる確保と解放の回数と時点だけです。環境と捕捉した値は、呼び出しの中で解放されます。計算の結果は変わりません。
変数を 1 か所でだけ使い、その使用がループの中にないときは、その呼び出しが最後の使用です。それ以外のときは、次のどれかの呼び出しを最後の使用と判定しません。本体が捕捉をムーブする関数値は、後で変数を使わなくても、呼び出しのたびに環境を複製します。

- 変数をパターンで束縛している（`let (f, n) = pair`、`match` の `Some f`）。
- 変数を `ref` で借りて別の変数に入れている（`let r = ref f`）。または、変数が持つ配列のフィールドを `for` で反復している（`for x in w.data do ...` の後の `w.f 1`）。
- 呼び出しが、値をムーブしない式の中にある。`ref` で借りる一時値（`Vec.len (ref (f 2))`）、文字列補間、`try`、レコード更新（`{ r with x = f 2 }`）、フィールドや要素の読み出しの対象（`(f 2).tag`、`xs[len (f 2)]`）、`match` のガードがこれに当たります。
- 呼び出しが `while`・`for` の中にあり、変数がループの外にある。次の周回で同じ変数を読むためです。

次の場合は、変数の使い方によらず、複製が残ります。

- コンパイラが呼び出し先を特定できるクロージャ（同じ関数の中で作ったクロージャ）を呼び出し、その本体が、捕捉した配列を値として使う（`let f = \x -> total items + x` の `f 1`）。この呼び出しは、捕捉をムーブせずに本体を直接呼びます。複製されるのは、本体が使う配列です。
- 関数値の持ち主を、その関数値へ渡す最初の引数の中でも値として使う（`f (g f)`、`s.step (finish s)`）。関数値は最初の引数へ適用するまで使われるので、`g` や `finish` へは `f` や `s` の複製が渡ります。この複製があると、`@no_alloc` の関数は `E1031` になります。`s` が配列を持つなら、`@no_copy` の関数も `E1031` になり、`W1006` の対象です。引数が、代入、`ref mut` の借用、文字列補間、構造的な比較のどれかを含むときは、代わりに、呼び出す関数値が先に複製されます（`f ({ k = k + 1; g f } + k)`。`g` へは元の `f` が渡ります）。ただし、引数が同じレコードの別のフィールドへの `ref mut` 借用そのものだけのとき（`self.step (ref mut self.state)` など）は関数値を書き換え得ないため複製されません。この複製は `W1006` の箇所ではなく、`@no_alloc`・`@no_copy` の関数も `E1031` になりません。`Alloc` で数える確保には、この複製が入ります。`f x (g f)` のように 2 つ目以降の引数の中で使う `f` は、`x` へ適用された後に読まれるので、どの対象にもなりません。

共有借用参照（`ref`）を捕捉した関数値は、参照先のリソース所有者よりも長く生存することはできません。
コピー、レコード格納、配列格納、関数呼び出しを経由した場合であっても、この生存期間の依存関係は借用チェッカーによって漏れなく追跡されます。
排他借用参照（`ref mut T`）や、それを含む配列を再利用可能な関数値の内部に保持することは固く禁止されており、`Capture` 制約によってコンパイル時に拒否されます。
また、`Drop` を実装した型も勝手な複製ができないため `Capture` 制約を満たしません（そのような値を取り扱う関数値は `Owned.function` を用いて構築します。[利用者定義の解放](#利用者定義の解放drop) 参照）。
排他借用を受け取る関数は、その場で直ちに完全適用して呼び出す必要があります。例えば `(replace ref mut text) "new"` や `"new" |> replace ref mut text` といった記述は可能ですが、`let later = replace ref mut text;` のように部分適用した関数値を保存することはできません。
関数の途中段階が借用を保持しないと証明された場合は、その段階の借用は後続引数の評価前に早期終了します。

### 多相関数と型クラス

<!-- rule: TYP-009 --> <!-- rule: TYP-014 --> <!-- rule: TYP-015 --> <!-- rule: TYP-021 --> <!-- rule: TYP-022 --> <!-- rule: TYP-023 --> <!-- rule: TYP-025 --> <!-- rule: TYP-026 -->

名前付きの型や型クラスにおける型パラメーターおよび型引数は、すべて山括弧 `<...>` 内にカンマ区切りで記述します。
宣言側では `record Pair<'a, 'b>`、`union Maybe<'a>`、`class Score<'a>` のように記述し、
使用側では `Pair<i64, string>`、`Vec<i64>`、`Score<'a>`、`instance Score<i64>` のように記述します。
型名と `<` は空白を空けずに隣接させます。括弧内部の空白、改行、コメント、および末尾のカンマは許容されますが、空の `<>` を記述することはできません。
型パラメーターを持たない通常の型宣言では、`<...>` 自体を省略します。
なお、旧来の `Pair 'a 'b`、`Add 'a`、`Vec i64` のような空白区切りの型引数構文は受理されません。
値の引数については従来どおり空白区切りで適用し、配列 `[T]`、リスト `[|T|]`、借用 `ref T` の固有の型構文もそのまま維持されます。

```text
def identity :: 'a -> 'a = \x -> x

def add :: Add<'a> -> 'a -> 'a = \x y ->
    x + y

def apply :: ('a -> 'b) -> 'a -> 'b = \f x -> f x

let n: i32 = add 20 22
let text = identity "owned"
apply identity n
```

`'a` や `'value` のようにシングルクォーテーションで始まる識別子は型変数を表し、関数のシグネチャにおいて暗黙的に全称量化（すべての型に対して成立）されます。
同一の識別子を持つ型変数は同一の型を表し、異なる識別子は互いに独立した任意の型を表します。
型変数は、配列、連結リスト、参照、関数型、および `Vec` などの型の内部にも自由に使用可能です。関数呼び出しごとに新しい推論変数が具体化され、実引数や戻り値の型から自動的に推論されます。型シグネチャを持つ関数の本体コードは、呼び出し側で未使用であっても、抽象型のまま厳密に静的型検査を受けます。
例えば `'a -> 'b` というシグネチャを持つ関数の本体が、入力をそのまま素通しして返したり、任意の型 `'a` のフィールドへ勝手にアクセスしたりすることは型システムによって拒否されます。
シグネチャ内の `Add<'a>` は独立した型コンストラクタではなく、型変数 `'a` に対して型クラス `Add` の制約を課すための型注釈です。
`def add :: Add<'a> -> 'a -> 'a` と `def add :: Add<'a> => 'a -> 'a -> 'a` は完全に同一の制約を宣言します。

関数本体内で `+` 演算子を使用すると `Add<'a>` 制約が自動推論され、他の関数や型クラスメソッドの呼び出しからも必要な制約が順次推論されます。
利用者が宣言する `Index`・`IndexMut` および算術演算子クラス（`Add`〜`Pow`・`Neg`。1 引数の同じ型どうしの形に加え、異なる被演算子型・出力型を結ぶ拡張インスタンス `Add<L, R, O>`〜`Pow<L, R, O>` と `Neg<S, O>` を含む）のインスタンスでは、ディスパッチ位置（`Self` と `Key`、被演算子型 `T`、3 引数算術の `L` と `R`、2 引数 `Neg` の `S`）のうち少なくとも 1 つの頭が、このプログラムで宣言したレコード・名前付き共用体・`extern type` でなければなりません（`E1016`、`orphan_instance`）。依存パッケージのインスタンスには、型クラスの種類によらず、パッケージ単位の同じ規則が加わります（[直接依存だけを名指しできる名前解決と版の共存](#直接依存だけを名指しできる名前解決と版の共存)）。拡張算術インスタンスでは少なくとも一方の被演算子に名前付き型が要り、無修飾の型変数はもう一方の被演算子型にも現れなければなりません（`E1016`、`operator_instance_form`）。
値の複製や配列要素の取り出しなどに必要となる `Copy<'a>` 制約も、所有権検査の過程で自動的に推論されます。
相互再帰を含む呼び出し先の制約情報がコールグラフを通じて自動伝播するため、モジュール内の関数定義順序に依存することはありません。
明示的にシグネチャへ記述した制約は、自動推論された制約集合へと安全に追加されます。

```text
def twice :: (Add<'a>, Copy<'a>) => 'a -> 'a = \x -> x + x
```

`def` の次の行に、インデントした `@型変数 : 制約, ...` と書くこともできます。
複数行の `@` は同じ深さに揃え、宣言より深くインデントします。型変数・コロン・制約リストは同じ行に書きます。

```text
def increment :: 'a -> 'a
    @'a : Add, Integer = \value -> value + 1

def keep :: 'a -> 'b -> 'a
    @'a : Add, Integer
    @'b : Copy = \value other -> value
```

制約の対象はシグネチャ中の型変数に限定されますが、型引数の内部に出現する型変数も対象に指定できます。
シグネチャに存在しない型変数に対する制約指定は `E1015`、未知の型クラスの指定は `E1016` エラーとなります。
型クラス名は `Traits.Score` のようにモジュール修飾して指定可能です。
なお、`Add<'a>` のようなインライン型注釈や、`(Add<'a>, Copy<'a>) => ...` のような前置制約の記法も引き続き使用可能であり、インデントされた `@` 行とも自由に併用できます。

`def` に対応するトップレベルの `let` 実装は、シグネチャ宣言どおりに多相関数となります。
一方、関数内部の通常のローカル `let` で束縛された関数値は単相（monomorphic）として扱われます。例えば `let f: i32 -> i32 = identity;` は i32 専用の関数値として固定され、同一の `f` を後から f64 向けに再利用することはできません。具体的な型を確定できない値は `E1015` エラーとして拒否されます。
関数を引数に取る高階関数においても、各呼び出し位置で単一の具体的な関数型が要求されます（ランク 1 多相）。

#### 関数のコンパイル時定数パラメーターと明示特殊化

トップレベル関数の `def` シグネチャでは、関数名の直後の山括弧 `<...>` 内に型変数 `'a` と並んで `const NAME: i64` および `const NAME: bool` のコンパイル時定数パラメーターを宣言できます（`const` パラメーターの型が `i64`・`bool` 以外の場合は `E0002`）。
宣言された定数パラメーターは、同じ関数のシグネチャ・局所型注釈内の固定長配列長 `[T; NAME]` や定数式 `[T; (NAME * 2)]` として使用できるほか、関数本体の式中でも `i64` または `bool` の定数値として参照できます。

呼び出し側（および関数値としての参照位置）では、比較演算子 `<`・`>` との構文的曖昧性を生じないターボフィッシュ記法 `関数名::<実引数, ...>`（空白を入れずに関数名へ直結）によって型実引数およびコンパイル時定数実引数（整数・真偽値リテラル、トップレベル `const` 定数、括弧付き定数式、外側の関数の `const` パラメーター）を渡します。シグネチャの引数型に現れないスタンドアロンの `const` パラメーターを持つ関数を `::<...>` なしで参照した場合は `E1004`、実行時変数を `const` 実引数に渡した場合は `E1005`、再帰呼び出し等で特殊化総数が上限（`MAX_SPECIALIZATIONS`）を超過した場合は `E1017` で拒否されます。

```text
private def scan_kernel<const KIND: i64, const STOPS: bool> :: ref [ubyte] -> own i64 -> i64
fn scan_kernel hay start =
    let mut found = -1
    let mut i = start
    while i < hay.length && found < 0 do
        let b = hay[i]
        let hit =
            if KIND == 1 then b == 0x20
            elif KIND == 2 then b >= 0x30 && b <= 0x39
            else b != 0
        let matched = if STOPS then hit || b >= 0x80 else hit
        if matched then found = i
        i = i + 1
    found

let pos_space = scan_kernel::<1, false> data 0
let pos_digit_or_nonascii = scan_kernel::<2, true> data 0
```

単相化の際、`(型実引数, 定数実引数)` の組ごとに専用関数が生成され、`if KIND == 1` や `if STOPS`、`&&`・`||`、`while false` などのコンパイル時定数条件はフロントエンド段階で畳み込まれて到達不能枝が除去されます。その結果、不要枝の局所変数・クロージャ・レジスタ圧迫・条件分岐命令は生成 IR に一切残りません。`@no_alloc`・`@no_trap` などの効果属性検査も、枝刈り後の到達可能コードに対して実行されます。

`.tt` ファイルには、複数の型クラスをまとめて宣言することができます。

```text
class Score<'a> {
    def score :: ref 'a -> i32
}

class Size<'a> {
    def size :: ref 'a -> i64
}
```

`Main.tz` などの通常コードファイルにおいて、レコード定義や型クラスのインスタンス実装を記述します。

```text
record Point { x: i32, y: i32 }

instance Traits.Score<Point> {
    fn score point = point.x + point.y
}

instance Add<Point> {
    fn add left right = Point { x: left.x + right.x, y: left.y + right.y }
}

def score :: Traits.Score<'a> => ref 'a -> i32 = \value -> Traits.Score.score value
```

型クラスは通常 1 つの型変数を持ち、標準の値型カインド（kind `*`）においては各メソッドのシグネチャにその型変数のみを含めます（高階型 HKT においては後述のカインド注釈およびメソッド固有の値型変数を使用できます）。
`instance クラス名<型>` の内部に記述するメソッドの型シグネチャはクラス宣言から自動取得されるため、インスタンス側で型を再記述する必要はありません。
メソッドの実装は `fn` または `let method = \x -> ...` で記述し、型クラス側でデフォルト実装が提供されているメソッドのみ省略可能です。
メソッドの呼び出しは `Traits.Score.score`、制約やインスタンスにおけるクラス名は `Traits.Score` のように、定義ファイルのモジュール名とクラス名で修飾します（組み込みメソッドは `Add.add` のように記述します）。
無修飾のクラス名（例: `instance Score<Point>`）は、自モジュール、他モジュールで一意に定まるクラス、標準ライブラリで一意に定まるクラスの順序で解決されます（同一優先度で複数の候補が存在する場合は明示的なモジュール修飾が必須です）。
クラス名も通常の型と同様にモジュールに属します。組み込み型クラスの名前は言語予約語として保護されています。
なお、`Name.method` という記法がモジュール関数名としても解釈可能な場合はモジュール関数が優先され、同名のローカル変数が存在する場合はその変数のフィールドアクセスが最優先されます。独自の型クラスメソッドは `Module.Class.method` のように完全修飾することで曖昧性なく安全に呼び出せます。
同一の型クラスと型の組み合わせに対するインスタンス実装は、プロジェクト全体を通じて 1 つのみ定義が許可されます（ファイル探索順序によって適用インスタンスが変動することはありません）。
具体型に対する型別名（例えば `byte` と `i8u` など）も同一のインスタンスとして扱われます。

条件付きインスタンス、スーパークラス（継承関係）、およびデフォルトメソッドも完全にサポートされています。

```text
class Eq<'a> => Total<'a> {
    def same :: ref 'a -> ref 'a -> bool
    fn same left right = Eq.eq left right
}

record Box<'a> { value: 'a }

instance Eq<'a> => Eq<Box<'a>> {
    fn eq left right = left.value == right.value
    fn ne left right = !(Eq.eq left right)
}

instance Eq<'a> => Total<Box<'a>> {}
```

型クラスの宣言は `.tt` ファイルに、レコード定義およびインスタンス実装は `.tz` または `.tc` ファイルに記述します。
ある型 `T` に対して `C<T>` が成立する場合、宣言されたすべてのスーパークラスも同様に成立している必要があります（例えば組み込みの `Ord<T>` は `Eq<T>` の成立を要求します）。組み込みのマーカークラス `Copy`・`Send`・`Sync` は、文脈にある型変数の制約から、その変数を含む型（レコード・タプル・配列・リスト・共用体など）についても構造的に判定されます（たとえば `Arc<'p>` の `Send` には `Send<'p>` と `Sync<'p>` の両方が要ります）。
スーパークラス間の循環参照、インスタンスヘッドに出現しない型変数を含むコンテキスト制約、あるいはメソッド本体で要求されている未宣言の制約が存在する場合は `E1027` エラーとなります。
デフォルトメソッドは、インスタンスが存在しない場合でも抽象型のまま事前に静的型検査を受け、再帰呼び出しを含む本体には `fn rec` の明示が必要です。
デフォルト実装を採用するインスタンスは、元の宣言モジュールおよびソース位置情報を保持した単一の汎用テンプレートから決定論的に特殊化されます。

同一の型クラスにおいてインスタンスヘッドが単一化可能である場合、コンテキスト制約の強弱にかかわらず重複定義（overlap）として `E1016` エラーとなります。
例えば `Eq<Box<'a>>` と `Eq<Box<i64>>` を同一プロジェクト内に共存させることはできません（組み込みの条件付き比較インスタンスをユーザーコードで上書きすることも禁止されています）。
`Eq<Box<'a>>` の比較処理からは、内部要素に対する `Eq<'a>` などの残余制約が呼び出し元へと自然に伝播します。
インスタンス解決のネスト深度は最大 64、1 つの制約から導出される個別要件は最大 128 個、重複判定の単一化は最大 1024 組を上限とし、これを超過した場合は `E1017` リソース上限エラーとなります。個別要件は（クラス、型）の異なる組ごとに 1 個と数えます。ただし、[匿名共用体](#匿名共用体)の制約が要素ごとに出す要件と、その要素についての上位クラスの要件は数えません（要素は 32 個までで、要素が匿名共用体になることはないので、数えない要件は数える要件 1 個につき高々その個数です）。要素の中の型（タプルや配列の要素、導出したレコードのフィールドの型）の要件は数えます。数えた要件の半分より多くが匿名共用体の要素の中から来たとき（深さの上限ではないとき）は、`E1017` の help がこの数え方と、型の種類を減らすか、手書きのインスタンスを持つレコードでラップする対処を示します。型変数を持つ匿名共用体の制約は、要素の制約に分けられるときも、それを含む解決では 1 個と数えます（要素の要件は、残りの予算で別に解決します）。最外の型構築子が異なるインスタンスヘッドの組（例: `Encode<i64>` と `Encode<['a]>`、別々のレコード）は単一化せずに重複なしと判定できるため、この 1024 組には数えません。

| 組み込みクラス | メソッド／演算子 | 提供される組み込みインスタンス |
|---|---|---|
| `Add` | `add` / `+` | 全数値型、string、utf8string |
| `Sub` / `Mul` / `Div` | `sub` / `mul` / `div`、`- * /` | 全数値型 |
| `Rem` | `rem` / `%` | 全整数型 |
| `Neg` | `neg` / 単項 `-` | 符号付き整数型、全浮動小数点型 |
| `Pow` | `pow` / `**` | 全整数型、f32、f64 |
| `Eq` | `eq` / `ne :: ref 'a -> ref 'a -> bool`、`== !=` | 全数値型、bool、unit、string、utf8string、char、utf8char。全要素が Eq を満たす配列・リスト・タプル・[匿名共用体](#匿名共用体) |
| `Ord`（`Eq` を要求） | `lt` / `le` / `gt` / `ge :: ref 'a -> ref 'a -> bool`、`< <= > >=` | 全数値型、string、utf8string、char、utf8char。全要素が Ord を満たす配列・リスト・タプル・匿名共用体（要素の正準順序、次にペイロード） |
| `Bits` | `bit_and` / `bit_or` / `bit_xor` / `shl` / `shr` / `ushr` / `bit_not` | 全整数型 |
| `Integer` / `SignedInteger` / `Float` / `Numeric` | リテラル解釈および型変換のための制約（メソッドなし） | 全整数型／符号付き整数型／全浮動小数点型／全数値型 |
| `UnsignedInteger` | 符号なし整数制約（メソッドなし） | i8u／i16u／i32u／i64u／i128u |
| `Copy` | 所有権モデルにおける値の複製可能性制約（メソッドなし） | 構造的に Copy 可能な型 |
| `Capture` | 再利用可能なクロージャ環境への捕捉制約（メソッドなし） | 排他参照、`copy` でない extern ハンドル、`Drop` 型、`Owned.Function`、`Atomic`、`Mutex` を含まない型（string、関数値、共有参照、`extern type copy` を含む） |
| `Send` | tzroutine や別のスレッドへ所有権を移転可能な制約（メソッドなし） | 格納された参照型を含まない型（関数の捕捉環境は別途所有権検査される）。`Arc<'a>` は `'a` が `Send` かつ `Sync` のとき |
| `Sync` | 複数の tzroutine やスレッドが共有借用で同時に使える制約（メソッドなし） | 整数、浮動小数点、bool、文字、文字列、関数値、`extern type copy`、`Atomic`、`Mutex`、`Copy` な `dyn`、それらだけを格納した配列・リスト・タプル・レコード・共用体、`'a` が `Sync` な `Arc<'a>`。`Rc`、`copy` でない extern ハンドル、排他参照、`Seq`、GPU のハンドル、`Copy` でない `dyn`、`Owned.Function` は含まない |
| `AtomicValue` | `Atomic` に入れられる型の制約（メソッドなし） | i8／i16／i32／i64／i8u／i16u／i32u／i64u／bool |
| `Display` | `display :: ref 'a -> string` | 全数値型、bool、unit、string、utf8string。全要素が Display を満たす配列・リスト・タプル・匿名共用体（匿名共用体はペイロードだけを表示） |
| `Parse` | `parse :: ref string -> Maybe<'a>` | 全数値型、bool |
| `Hash` | `hash :: ref 'a -> i64u` | 全数値型、bool、unit、文字列型、文字型。全要素が Hash を満たす配列・リスト・タプル・匿名共用体 |
| `Default` | `default :: 'a`（`Default.default()` で呼び出し） | 数値の 0、false、unit、空文字列、文字の 0、空配列、空リスト、全要素が Default を満たすタプル |
| `Elementary` | 初等超越関数用制約（メソッドなし） | f32／f64 のみ（ユーザーによるインスタンス追加は不可） |
| `Err` | `msg :: ref 'a -> string`（`try` ハンドラの戻り値型に要求） | なし（標準ライブラリの `Exception` がインスタンスを保持。[検査付き算術と例外](#検査付き算術と例外) 参照） |
| `Encode`／`Decode` | `encode :: ref 'a -> Result<Json.Value, Json.Error>`・`encode_into :: ref 'a -> ref mut Vec<ubyte> -> Result<unit, Json.Error>`（既定実装あり）／`decode :: ref Json.Value -> Result<'a, Json.Error>`・`decode_from :: ref [ubyte] -> ref mut Json.SliceReader -> Result<'a, Json.Error>`（既定実装あり） | [匿名共用体](#匿名共用体)だけ（`Encode` は全要素が実装するとき、`Decode` はさらに各要素の JSON 値種別が重複しないとき）。ほかは標準ライブラリの `Json` が bool、全整数型、全浮動小数点型、decimal 型、固定小数点型、有理数型、文字列型、`Maybe`、配列、リスト、`Vec`、`Map`、`Set`、`HashMap`、`HashSet`、2〜4 要素のタプル、`Json.Value` のインスタンスを保持（[Json](#json) 参照） |
| `Drop` | `drop :: ref mut 'a -> unit`（スコープ終了時に drop glue が自動呼び出し。式からは直接参照不可） | なし（ユーザー定義の record や union に対して明示実装。[利用者定義の解放](#利用者定義の解放drop) 参照） |

`Capture` 制約は、排他参照、`Drop` を実装した型、`Owned.Function`、extern ハンドル、`Copy` でない `dyn`、`Rc`、`Atomic`・`Mutex` およびそれらを含む集約値を、再利用可能な関数値へ捕捉することを静的に拒否します。
`Send` 制約は tzroutine の捕捉値、`Routine.scope`・`Parallel.*` の結果などの型から自動推論され、特殊化の際にも再検査されます。
`Sync` 制約は `Routine.scope` が共有する値の型から要求され、`Arc` の中の値にも課されます。`Sync<'a>` や `Capture<'a>` を書いたジェネリック関数は、呼び出す型ごとに再検査されます。`instance` の文脈や `class` のスーパークラスに書いた `Capture` も、特殊化の際にメソッドや演算子の呼び出し位置で再検査されます。`Copy`、`Capture`、`Send`、`Sync`、`AtomicValue` は利用者の `instance` を持てず（`E1016`）、`dyn (C, Sync)` のように `dyn` のマーカーには並べられません（`E1028`）。
関数型の引数や戻り値に参照型が出現することと、関数値自体が環境として参照を捕捉していることは厳密に区別されます。

比較用型クラス `Eq` および `Ord` のメソッドは、引数として共有借用（`ref`）を受け取り、bool を返します（ビット演算のクラスは従来どおり値そのものを受け取ります。算術演算のクラスのメソッドは共有借用を受け取り、結果の借用規則は「関数の結果が持つ借用」に従います）。
比較演算子 `==`、`!=`、`<`、`<=`、`>`、`>=` は、すべての型において非消費（non-consuming）の操作です。左辺から右辺の順序でメモリ上の場所を共有借用し、被演算子が一時値である場合は比較処理中のみ内部スロットに保持したうえで、比較完了後に左・右の順序で安全に解放します。比較処理の実行中に同一のデータ所有者を move したり、置換したり、排他借用したりする操作は `E1014` エラーとなります。
ユーザー定義の比較インスタンスの仮引数も `ref T` となり、フィールドアクセス時には自動的な参照外しが行われます。
なお、演算子自身は参照型を自動で二重に参照外しすることはないため、借用引数を別の比較関数へ引き渡す際は `Eq.eq left right` などのメソッドを明示的に呼び出します。
ソースコード上で一時値に対して直接借用記号を付与する記述は従来どおり拒否されます。組み込み型の比較演算子は、直接の LLVM 命令または文字列ランタイム呼び出しとして出力されます。
配列どうしの比較（`Array.equal` を含む）は、ネイティブのターゲットでは、`==`・`!=` は要素型が整数・`char`・`utf8char` のとき、`<`・`<=`・`>`・`>=` は要素型が `i8u` のとき、共通の長さの部分を C ライブラリの `memcmp` で比較します（PR12）。結果は要素ごとの比較と同じです。浮動小数点数（`NaN != NaN`、`0.0 == -0.0`）・`bool`・タプル・レコード・共用体の要素、符号付きや 2 バイト以上の整数の大小比較（バイトの順が値の順と一致しません）、および WebAssembly（C ライブラリを使いません）は、要素ごとに比較します。std の `Array.equal left right` は `Eq.eq left right` と同じ構造的な比較なので、`while` を含まず `@terminates` の関数からも呼べます。
既存の組み込みインスタンスの上書きや、メソッドを持たない組み込み制約クラスに対するユーザーインスタンスの追加は禁止されています。

配列およびリストの等値比較では、長さが異なる場合は要素を走査することなく $O(1)$ で早期終了します。長さが一致する場合にのみ、先頭要素から順に借用して要素ごとの比較を行います。
タプルは定義されたフィールド順序で比較され、順序比較は最初の不一致要素によって結果が決まる辞書式順序（lexicographical order）に従います（共通の接頭辞を持つ場合は、要素数の少ない方が小さいと判定されます）。
NaN 同士の比較は常に等値とならず（false）、順序比較において最初の要素が不一致で false となった場合は後続要素の比較は行われません。`-0.0 == +0.0` は IEEE 754 の仕様どおり true となります。
リストの比較では左右の chunk を同時に 1 回走査します。比較処理のために要素を move したり、要素型に Copy 制約を課したり、コレクション全体を複製したりすることはありません。chunk の並びが違うリスト（`List.cons` で伸ばしたものと一度に作ったもの）も、要素の順で比べます。

単相化（monomorphization）により、実際に使用された具象型の組み合わせごとに 1 つの最適化された関数が生成されます。
仮想関数テーブルや実行時型辞書は使用されず（明示した [`dyn` 型](#動的ディスパッチdyn) を除く）、ネイティブおよび WASM の双方で完全に具体的な LLVM IR が出力されます。
所有権、借用、メモリレイアウト、および数値リテラルの許容範囲は、具象化が完了した後のコードに対しても再検証されます。
ジェネリック関数を直接 `export` することはできず、具象型に特殊化したラッパー関数を公開する必要があります。
整数リテラルには `Integer`、負の整数には `SignedInteger`、小数には `Float` の制約が課されます。
整数値を浮動小数点数へと暗黙的に型変換することはありません。浮動小数点数や decimal の型が期待される文脈に書かれた接尾辞なしの整数リテラルのみが、最初からその型のリテラルとして解釈されます（詳細は [数値仕様](#数値仕様) 参照）。

なお、高ランク多相（ランク 2 以上の多相）、同一型クラスに対する複数の型パラメーター、通常カインドにおけるメソッド固有の型変数、およびメソッド固有の型クラス制約は現時点で未対応です。

#### 高階型（HKT）

```text
class Functor<'f: * -> *> {
    def map :: ('a -> 'b) -> 'f<'a> -> 'f<'b>
}

instance Functor<Maybe> {
    fn map transform value = match value with
        | Maybe.None -> Maybe.None
        | Maybe.Some inner -> Maybe.Some (transform inner)
}

def fmap :: Functor<'f> => ('a -> 'b) -> 'f<'a> -> 'f<'b> = \transform value -> Functor.map transform value
```

カインド（kind）において、`*` は通常の具象値型を表し、`* -> *` は型引数を 1 つ受け取る型コンストラクタを表します。カインドの矢印 `->` は右結合であり、高階型を扱う型クラス宣言には明示的なカインド注釈が必要です（注釈を省略した型変数はデフォルトで `*` と解釈されます）。
現在の実装段階では、引数がすべて `*` であるランク 1 の型コンストラクタを取り扱い、`(* -> *) -> *` のような高階カインド引数は `E1015` エラーとして拒否します。
レコードや union の型パラメーター数に応じたカインド、ならびに `Array`、`List`、`Vec` の各型コンストラクタに対応しています（値型としての配列 `[T]` やリスト `[|T|]` の表記は従来どおり維持されます）。
`'f<'a>` はカインドを持つ型変数に対する型適用を表します。型クラスのカインド注釈、または通常関数シグネチャの `Functor<'f>` 制約からカインドが自動決定され、ローカルな型注釈へも引き継がれます（未宣言のコンストラクタ変数は `E1015` となります）。
カインドが値型でない型クラス内部では、メソッド固有の型変数として `'a` や `'b` などの値型変数を自由に使用可能です。デフォルトメソッド、既存の条件付きインスタンス、およびインスタンス重複検査も一般コードと同一の特殊化パイプラインを使用します。

型コンストラクタの部分適用（カリー化）は、型クラスヘッドや制約のコンストラクタ位置において**末尾の引数を固定する**形式で行われます。例えば `Result<string>` は、第 1 引数 `'a` を受け取って `Result<'a, string>` を構築するカインド `* -> *` の型コンストラクタとして機能します。
完全な `Result<'a, 'e>` における型引数の順序そのものが変更されるわけではありません。`instance Functor<Result<'e>>` はエラー型 `'e` を末尾固定したインスタンスであり、`instance BinaryKeep<Result>` は 2 引数のカインド `* -> * -> *` を要求します。
カインドの不一致、未適用の型コンストラクタを値型として使用する誤り、および過剰な型引数の適用は `E1015` エラーとなります。また同一カインドにおけるジェネリックインスタンスと特定インスタンスの競合は `E1016` エラーとなります。
型のネスト深度および関数の特殊化上限は既存の制限と共通です。型コンストラクタの適用は単相化の段階で通常の具象型へと消去されるため、実行時辞書、オブジェクトの boxing、および実行時型情報のオーバーヘッドは一切発生しません。
なお、高階型に対する型別名、カインドの省略推論、標準ライブラリへの `Functor`／`Applicative`／`Monad` 型クラスの自動導入は現時点で対象外です（通常の `Maybe.map` や `Result.map`、コンピュテーション式は引き続き直接利用可能です）。
1 つのプログラムの特殊化は最大 65,536 件で、超過すると `E1017`（`more than 65536 specializations of generic functions`）となります。型が増大し続ける多相再帰は全体の上限より先に止まります。型引数をラップした型で自分自身を直接呼ぶ関数はその最初の特殊化で、ほかの関数やインスタンスを経て型が増大する場合は特殊化に至るインスタンス化の連鎖が同じ関数をより小さい型で 32 回を超えて含んだ場合に、`E1017`（`polymorphic recursion grows the types of '...' without bound`）となります。インスタンスの選択で有限回に終わる成長は、いくつの型で起きても全体の上限にだけ数えます。型のネスト深度は最大 128、型の構成要素数は最大 4096 です。関数へ伝播する型クラス制約およびモジュール関数制約は、それぞれ最大 128 件までに制限されます。

#### モジュール関数の制約

シグネチャの `@` 制約行には、型クラス制約に加えて `#関数名` によるメンバー関数制約を指定できます。
これは型の定義元モジュールに存在する通常の関数を静的に要求する機構であり、型変数をモジュール名に見立てて呼び出すことができます。
以下は、前述の `Point.tz` 内に定義された `distance :: Point -> f64` を要求する例です。

```text
def func :: 'T -> 'U
    @'T : #distance = \value -> 'T.distance value

let distance = func (Point { x: 3.0, y: 4.0 })
distance
```

この呼び出しでは、実引数から `'T` が `Point`、`'U` が `f64` として解決され、コンパイル時に `Point.distance` が静的に直接呼び出されます。
関数制約は通常の関数参照を通じてもコールグラフに沿って自動伝播するため、上記の `func` を呼び出す別のジェネリック関数の内部でも戻り値型を矛盾なく推論できます。

- `@'T : Copy, #distance, #scale` のように、型クラス制約と複数のメンバー関数制約を混在して指定可能です。
  `#` の直後には無修飾の関数名を記述します。`'T.distance` という構文で参照するためには、対応する明示的な `#distance` 制約が事前に宣言されている必要があり、未宣言の場合は `E1016` エラーとなります。
- 制約の対象となる具象型は、レコード型または union 型に限定されます。ジェネリックなレコードや union についても、型引数ではなく型の定義元モジュールから解決されます。
  型名とモジュール名が一致している必要はありませんが、他モジュールに存在する同名関数へ勝手にフォールバックすることはありません。
  プリミティブ型、配列、参照型など、定義元モジュールを持たない型を制約対象として具体化しようとした場合は `E1005` エラーとなります。
  借用を受け取る関数に対しては、`ref 'T` の基底型である `'T` に対して制約を付与します。
- 関数の引数型、戻り値型、および借用属性は、実際の使用箇所での呼び出し形式と完全に一致している必要があり、不一致は `E1003` エラーとなります。
  関数型は本体コード内の引数、戻り値、および型注釈から自動推論されますが、抽象的な本体コード内で必要な型が確定しない場合は明示的な型注釈が必要です（`E1015`）。
  `@'T : (#distance: 'T -> 'U)` のように丸括弧内で関数の型シグネチャを明示宣言することも可能であり、その場合、本体内の `'T.distance value` はその指定型に基づいて検査されます。
  なお、対象関数がその型を第 1 引数に受け取る必要はなく、引数を取らない関数であっても `'T.name()` のように呼び出し可能です。
- `'T.distance` はファーストクラスの関数値として引き渡したり、部分適用したりすることができます。式の評価順序、クロージャ捕捉、move、および借用のセマンティクスは通常の関数と同一です。
- `#distance` を制約行に宣言しただけで関数本体から一度も参照しなかった場合であっても、型の具体化時にはその関数の存在が静的に検証されます（関数が存在しない場合は `E1005`）。
  可視性の判定はジェネリック関数を定義しているモジュールを基準として行われ、他モジュールの `private` 関数は `E1022` エラーとなります。
  C 言語やホストへの `export` は不要です。また型クラスとしてのインスタンス宣言も不要ですが、呼び出される対象関数自身が持つ制約条件は通常どおり検証されます。
- すべての解決はコンパイル時に静的に行われます。実行時辞書、動的メソッド探索、あるいは新しいランタイム内部表現が追加されることはありません。

#### 動的ディスパッチ（`dyn`）

型 `dyn C` は、型クラス `C` のインスタンスを持つ何らかの型 `T` の値を所有します。異なる型の値を同じコレクションへ格納し、メソッドを実行時に vtable から選びます。

```text
let shapes: [dyn Shapes.Shape] = [Dyn.of (Square { side: 3 }), Dyn.of (Rect { width: 4, height: 5 })]
Shapes.Shape.area (ref shapes[1])
```

- 構文: `dyn` は予約語で、型の位置に `dyn Shapes.Shape`（クラス名一つ）または `dyn (Shapes.Shape, Shapes.Named, Copy, Send)`（括弧内に一つ以上のクラスとマーカー）を書きます。クラス名は制約と同じ規則で解決し、型引数は取りません（`E0002`）。型クラスでない名前は `E1004` です。
  region を書く位置では `dyn Shapes.Shape {r}` のように region を付けられます。`ref dyn C` は `ref (dyn C)` です。
- 構築: `Dyn.of value` は、期待される型が `dyn` 型に決まっている位置（束縛・引数・フィールド・結果の注釈、配列リテラルの要素など）での一引数の適用だけを書けます。期待型がない場合、値としての参照や pipe の右辺は `E1015` です。暗黙の変換はありません。
  `value: T` について、各クラス `C` の制約 `C<T>` と、マーカー `Copy` / `Send` に対応する `Copy<T>` / `Send<T>` を要求します。`T` の値はヒープの領域へ move され、`(C, T)` ごとに一つの定数 vtable と組になります。組み込みの実装（`Display<i64>` など）と導出インスタンスも格納できます。
- アップキャスト: `T` が `dyn D` で、`D` がディスパッチするクラス（`D` の各クラスとその推移的なスーパークラス）が期待型の全クラスを含む場合、`Dyn.of` は領域を確保し直さず vtable だけを替えます。含まない場合は、dyn 値を通常の値として利用者のインスタンス（例: `instance Tagged<dyn Shapes.Shape>`）で格納します。
- メソッド: `dyn C` は `C` と推移的なスーパークラスのインスタンスを持ち、それ以外（`Eq`、`Ord` など）は持ちません。vtable の slot は、スーパークラスを宣言順に深さ優先で辿り（各クラスの前にそのスーパークラス、重複は最初の位置）、各クラスのメソッドを宣言順に並べたものです。既定メソッドも slot を持ちます。
  レシーバは第 1 引数で、`ref` と `ref mut` のメソッドは格納された値をその場で読み書きし、値で受けるメソッドは dyn 値を消費します。`C<'a>` を要求するジェネリック関数は `'a = dyn C` で一度だけ具体化されます。
  `dyn` の値のメソッドは、クラスの宣言にある引数がすべてそろったときに、実装のすべての段階を続けて実行します。部分適用はレシーバと渡した引数を捕捉するだけで、実装の本体を実行しません。その結果を複数回呼ぶと、最初の段階も毎回実行されます。`C<'a>` を要求するジェネリック関数を `'a = dyn C` で使うときも同じです（GD06 / D-75）。
- dyn 互換規則: 各クラスは型変数一つの通常 kind で、メソッドを一つ以上持ち、各メソッドの第 1 引数が `'a`・`ref 'a`・`ref mut 'a` で、他の引数と結果に `'a` が現れない必要があります。スーパークラスにも同じ規則を適用します。
  メソッドのないスーパークラスは、`Copy` と `Send` をマーカーとして並べた場合だけ満たせます。`Drop` は使えません。違反は `E1028`（`dyn Shapes.Same is not allowed: method Shapes.Same.same uses the class type outside its first parameter; use a generic function with a Shapes.Same constraint instead` のように理由を示す）で、`dyn` 型の各出現位置に報告します。
- 所有権: dyn 値はスコープの終わりに格納した値の drop（利用者の `Drop` を含む）を実行し、領域を解放します。region のない `dyn` 型の値は借用を保持できず、借用を含む値の `Dyn.of` は `E1013` です（ジェネリック関数の具体化で判明した場合も同じ）。
  `dyn C {r}` は region `r` の借用を含む値を格納でき、その借用は dyn 値が生きている間有効です。排他借用を含む値は格納できません（`E1013`）。

| 性質 | `dyn C` | `dyn (C, Copy)` | `dyn (C, Send)` | `dyn C {r}` |
|---|---|---|---|---|
| Copy | なし | あり（領域を確保して値を複製する。`--warn implicit-copy` の対象） | なし | なし |
| Capture | なし | あり | なし | なし |
| Send | なし | なし | あり | なし（`Send` マーカーは `E1028`） |
| 借用の保持 | なし | なし | なし | region `r` |

`Send` の dyn 値は、ほかの `Send` の値と同じく tzroutine の捕捉・`Parallel.*` の結果・`Channel<dyn (C, Send)>` の要素としてほかの tzroutine やスレッドへ移せます。

値は `{ data, vtable }` の 2 ポインターです。export・extern の引数と結果には使えず（`E1008`）、dyn 値の比較、downcast、実行時の型情報はありません。到達する実装が少ない `dyn` のメソッド呼び出しは、コンパイラが実装ごとの直接呼び出しへ分岐することがあります。観測できる意味と、効果の属性の判定（たどれない呼び出し）は変わりません。dyn 値を使わないプログラムの生成コードは変わりません。

### ジェネリックなレコード

<!-- rule: SYN-010 --> <!-- rule: TYP-007 --> <!-- rule: TYP-010 --> <!-- rule: TYP-020 -->

```text
record Pair<'a, 'b> { first: 'a, second: 'b }
record Box<'a> { value: 'a }

def swap :: Pair<'a, 'b> -> Pair<'b, 'a> = \pair -> Pair { first: pair.second, second: pair.first }

def total :: Box<Pair<i64, i64>> -> i64 = \box -> box.value.first + box.value.second

let p = Pair { first: 20, second: "text" }
let q: Pair<string, i64> = swap p
total (Box { value: Pair { first: 20, second: 22 } })
```

レコード名の直後に山括弧 `<...>` を配置し、型パラメーター（`'a` などの型変数）をカンマ区切りで列挙することで、ジェネリックレコードを宣言します。各型パラメーターはフィールドの型定義として使用されます。
宣言されたすべての型パラメーターは、少なくとも 1 つ以上のフィールドで使用されている必要があり、パラメーター名の重複やフィールド内での未宣言型変数の使用は `E1024` エラーとなります。
なお、`'_` のような無名型変数は字句解析で `E0001` エラーとなります。
型の適用は `Pair<i64, string>` のように記述し、型引数の個数は宣言時の型パラメーター数と厳密に一致させる必要があります。
型引数には、他の具象型適用、関数型、タプル型、参照型を自由にネストして含めることができ、`Pair<Box<i64>, i64 -> i64>` のように追加の丸括弧なしで明快に記述できます。
借用参照も `ref Pair<i64, i64>`／`&Pair<i64, i64>`、要素も `Vec<Pair<i64, i64>>` のように自然に表現可能です。
連続する閉じ括弧 `>>` や `>>>` は型引数の終端記号として正確に認識され、式内の関数合成演算子やビットシフト演算子と誤認されることはありません。
非ジェネリックなレコードや組み込み型に対して型引数を指定する誤り、引数個数の不一致、および未知の型名の指定は `E1004` エラーとなります。

`Add<'a>` と `Pair<i64, string>` は構文上同一の型適用記法ですが、識別子が型クラスであれば型変数への制約として、レコードであれば型の具体化として解決されます。クラス名とレコード名は同一の名前空間を共有するため、組み込み型クラス名（`Add` など）や同一モジュール修飾名を持つクラスと衝突するレコード宣言は、宣言順序によらず `E1001` エラーとなります。

リテラル式における型引数は、期待される型コンテキストが存在すればそれを採用し、存在しない場合は各フィールドに渡された値の型から自動的に推論されます。
レコードリテラル（`Pair { first, second: expr }`）、レコード更新式（`{ base with first, second = expr }`）、およびレコードパターン（`Pair { first, second = p }`・無名 `{ first, second }`）では、フィールド名と同名の通常識別子を用いる場合に `:`／`=` 以降を省略するフィールド省略記法（Field Punning、C15）を使用でき、明示記法と混在可能です（`to`・`downto` は裸の変数名になれないため `{ to: v }` の明示記法を用います）。型・所有権・評価順序・生成 IR は明示記法と同一です。
フィールドアクセス式や `Pair { first = x }` などのレコードパターンマッチは、宣言時のフィールド型を実際の具象型引数で置換した型情報に基づいて型付けされます。
Copy、move、drop、借用、および tzroutine への送信（Send）の可否は、置換後の具象フィールド型から構造的に自動判定されます。
例えば `Pair<i64, bool>` はすべてのフィールドが Copy 可能であるため全体も Copy 可能となりますが、`Pair<string, i64>` は文字列フィールドを含むため、フィールド単位で move が行われる非 Copy なレコードとなります。
型引数に共有参照を含む具体化（`Box<ref i64>` など）は元所有者の寿命を保持します。
排他参照を格納する具体化は、リテラル・型注釈・シグネチャ・多相関数の具体化のいずれでも `E1013` です。
64 KiB のレイアウト上限と再帰的なレイアウトの検出（`E1010`）は具体化ごとに行い、
使われない巨大な具体化はエラーになりません。
`instance Add<Pair<i64, i64>>` のように具体化された型に対する個別のインスタンス定義は可能ですが、`instance Add<Pair<'a, 'b>>` のような完全ジェネリックな包括インスタンスは現時点で未対応です。
スカラー型のみで構成されたレコード型（スカラー型の固定長配列フィールドを含む）は `export def` の引数型や戻り値型として使用可能であり、ホスト環境との間では正規化された C 構造体ポインタ（入力）または出力先ポインタ（out pointer）を経由して安全にやり取りされます。

#### 整数基底ビットパックレコード（`@packed`）

```tsuzuri
@packed(i16u)
record TransEntry {
    state: 12,
    null_kind: i8u @bits(2),
    mut skip_mode: 2,
} deriving (Eq, Ord, Hash, Display, Default)
```

レコード宣言の直前に `@packed(U)`（`U` は `i8u`・`i16u`・`i32u`・`i64u`・`i128u` のいずれかの符号なし整数型）を指定すると、実行時表現・サイズ・アライメント・レジスタ ABI が基底整数型 `U` のスカラー値と完全に一致するビットパック値型レコードを宣言できます。配列 `[TransEntry]` および固定長配列 `[TransEntry; N]` もパディングゼロの密な `U` 配列として配置されます。

- **フィールド宣言**: 各フィールドは符号なし整数（`i8u`..`i128u`）、2 の補数符号付き整数（`i8`..`i128`）、または `bool` に限定されます（参照・浮動小数点数・文字列・ヒープ所有型は `E1003`）。ビット幅は ① `field: IntType @bits(W)`（`1 <= W <= IntType.bits`、または `bool @bits(1)`）、② 短縮記法 `field: W`（型 `U`・ビット幅 `W`）、③ 無注釈 `field: IntType`／`field: bool`（型の全ビット幅／1 bit）のいずれかで記述します。幅 `0`・フィールド型のビット幅超過・合計ビット幅の `U` 超過は `E1010` で拒否されます。型パラメーター・Region パラメーター・`@c_layout` との併用は `E0002`、`Drop` インスタンスの実装は `E1016` で拒否されます。
- **決定的 LSB 起点ビット配置**: 先頭フィールドを最下位ビット（bit 0）から昇順に詰める算術的定義であり、メモリのエンディアンに依存せず全ホストおよび WebAssembly・`const def` で 1 bit 単位まで一致します。合計ビット幅が `U` 未満の場合、上位の未使用ビットは常に `0` に保たれます。
- **構築・射影・更新・変換**: 構築リテラルは記述順の評価順序を保ったまま各フィールド値を下位 `W` ビットでマスクしてシフト結合します。フィールド読み出し `e.field` は符号なし整数ではゼロ拡張シフト＆マスク、符号付き整数では `W` ビット 2 の補数の算術符号拡張、`bool` では 1 ビット抽出を行います。レコード更新 `{ e with field = v }` および可変束縛上のフィールド代入 `e.field = v`・複合代入 `e.field += 1` は対象ビット範囲のみを更新し、隣接フィールドを一切変更しません。個別フィールドは独立したメモリアドレスを持たないため、排他借用 `ref mut e.field` は `E1005` で拒否されます。基底整数との変換 `e as U`（ゼロ命令）および `raw as PackedRecord`（未使用上位ビットを `0` にマスク）は `const def` でもそのまま利用でき、ホスト FFI（`extern def`／`export def`）では `as U` を介して基底整数として受け渡します。`deriving (Eq, Hash, Default)` は基底整数 `U` 1 回の比較・ハッシュ・ゼロ初期化へ下降します。

#### 列指向（Structure-of-Arrays）コンテナ自動導出（`@soa`）

```tsuzuri
@soa
record Node<'a> {
    tag: i8u,
    flags: i8u,
    span_lo: i32,
    payload: 'a,
}
```

1 個以上のフィールドを持つレコード宣言の直前に `@soa`（`[private] record Name<'a, ...> { ... }`）を指定すると、通常のレコード型 `Name` をそのまま維持した上で、同一モジュール・同一可視性・同一型パラメーターの不透明な列指向（Structure-of-Arrays）随伴コンテナ型 `<Name>Soa<...>` とその操作群および `Default<<Name>Soa<...>>` インスタンスが自動導出されます。

- **検証規則**: 非レコード宣言への `@soa` 付与・重複指定・引数指定・`@packed`／`@c_layout` との併用・0 フィールドの空レコード・Region パラメーター `{r}` または借用参照を保持するフィールドはコンパイル時診断（`E0002`）で拒否されます。`<Name>` 自体または `<Name>Soa` に対する利用者定義 `Drop` インスタンスの直接実装は `E1016` で拒否されますが、`string`・配列・入れ子 `Vec`・利用者定義 `Drop` 型をフィールドとして保持することは完全にサポートされ、初期化済みの `0 ..< length` 要素のみがスコープ脱出・早期 `return`・`clear_mut`・`set_mut` 時に確定的に自動解放されます。内部表現は不透明（直接リテラル構築・フィールド参照・レコード更新・パターン分解は同一モジュール内でも `E1022`）であり、列間の長さと容量の不変条件が保証されます。
- **随伴操作（主語末尾規約 D-59 準拠）**: `<Name>Soa.empty`（`unit -> <Name>Soa<...>`、`empty ()`／`empty()` の双方を受理しヒープ確保 0 バイト）、`with_capacity`（`own i64 -> <Name>Soa<...>`、負数はトラップ、`0` は確保 0 バイト）、`length`（`ref <Name>Soa<...> -> i64`、`@no_alloc @no_copy @no_trap @terminates`）、`capacity`（`ref <Name>Soa<...> -> i64`）、`is_empty`（`ref <Name>Soa<...> -> bool`）、`reserve_mut`（`own i64 -> ref mut <Name>Soa<...> -> unit`、単一容量検査で全列を同期拡張）、`push_mut`（`own <Name><...> -> ref mut <Name>Soa<...> -> i64`、ホットパスで `length < capacity` を 1 回のみ検査し、満杯時のみ `cold noinline` 補助関数で全列を倍増させて追加要素の 0 起点インデックスを返却）、`get`（`Copy` フィールドまたは型パラメーターの `Copy` 制約下で `own i64 -> ref <Name>Soa<...> -> <Name><...>`、単一境界検査）、`set_mut`（`own i64 -> own <Name><...> -> ref mut <Name>Soa<...> -> unit`、単一境界検査で旧要素を解放し置換）、`pop_mut`（`ref mut <Name>Soa<...> -> Maybe<<Name><...>>`）、`clear_mut`（`ref mut <Name>Soa<...> -> unit`）を提供します。
- **ゼロコピー列スライス射影と境界検査統合**: 各フィールド `<f>: Tf` に対し、連続メモリ列を直接借用する共有スライス `<Name>Soa.<f> :: ref {r} <Name>Soa<...> -> ref {r} [Tf]` および排他スライス `<Name>Soa.<f>_mut :: ref mut {r} <Name>Soa<...> -> ref mut {r} [Tf..]`（予約操作名と衝突するフィールド名でも常に利用可能な `col_<f>`／`col_<f>_mut` を併設）を導出します。全列スライスが `<Name>Soa.length` と同一の長さフィールドを共有するため、`Simd.load`／`Simd.store` への直接引き渡しと、1 回の `idx >= 0 && idx < <Name>Soa.length (ref soa)` ガードによる複数列アクセス全体の境界検査除去が成立します。スライス生存中のコンテナ変更や移動は借用検査器が `E1014`／`E1013` で静的に拒否します。

### 型別名

<!-- rule: TYP-012 -->

```text
type Meters = f64
type Pair2<'a> = Pair<'a, 'a>
type BorrowedText = ref string
```

`type Name<'a, ...> = T` は、既存の型に対して透過的な別名を定義するための構文です。型別名は定義元の型と完全に同一のものとして扱われ、所有権、借用、型クラス解決、公開 ABI、および実行時表現に何ら差異を生じさせることはありません（診断メッセージにおいては原則として展開後の正規型が表示されます）。
型名は ASCII 英大文字で始め、型パラメーター名は重複せず、右辺の型式においてすべて使用されている必要があります。
未宣言の型変数、未使用の型パラメーター、重複したパラメーター、型引数の個数不一致、および循環別名の定義は `E1024` エラーとなり、展開のネスト深度 128 または走査ノード数 4096 を超過した場合は `E1017` リソース上限エラーとなります。
右辺に出現する型名、`dyn` のクラス名、および配列長・スケール・長さ引数に書いた定数名は宣言元のモジュール環境で解決され、適用される型引数は使用箇所のコンテキストで解決されるため、モジュール内の定義順序に依存しません。
型別名は主に型注釈の簡潔化のために用いられ、レコードの構築リテラルやパターンマッチにおいては元となる正規のレコード名を使用します。
モジュール内限定の `private type` も通常の可視性規則に従い、公開（public）別名の定義から private な型を漏洩させることは禁止されています。
型別名を用いて宣言された型クラスインスタンスも、展開後の具象型に基づいて重複判定（overlap）が行われます。トップレベルの型別名が透過リファインメント型 `type Alias<...> = { v: T | P }` を指す場合、同一モジュール内に同名のモジュールや型が衝突しない限り動的変換関数 `Alias.try_make :: own T -> Maybe<Alias>` が自動導出されます。型システム上で明確に区別され、かつ基底型と同一のゼロコスト物理レイアウトを持つ新しい名目型が必要な場合は `@newtype` を使用してください。

### 名目的リファインメント型（`@newtype`）

```text
@newtype
[private] type Name<'a, const N: i64, ...> = { v: T | P }
    [deriving (Eq, Ord, Hash, Display, Default, Arbitrary, Json)]
```

`@newtype` を付与した `type` 宣言は、実行時のサイズ・アライメント・ABI・配列 `[Name]` の連続メモリ配置を基底型 `T` と 1 bit 単位で同一（タグ 0 バイト）に保ったまま、型システム上で `T` や他の `@newtype` と厳密に区別される名目的不透明型を定義します。右辺にはリファインメント述語を省いた `= T` も記述できます。

- **自動導出される随伴関数（D-59・D-70 準拠）**:
  - `Name.make :: own { v: T | P } -> Name`（`pure`、`@no_alloc @no_copy @no_trap @terminates`、`const def` 可。述語 `P` の静的証明を要求し、実行時コストは 0 命令）
  - `Name.try_make :: own T -> Maybe<Name>`（`pure`、`const def` 可。実行時に `P` を検査し、真なら無複製ムーブで `Some`、偽なら解放して `None`）
  - `Name.get :: own Name -> { v: T | P }`（`pure`、`const def` 可、0 命令。リファインメント証明を保持したまま基底値を取り出す）
  - `Name.get_ref { r } :: ref { r } Name -> ref { r } { v: T | P }`（`pure`、0 命令。共有借用を射影。不変条件保護のため `ref mut` 射影は導出しない）
- **境界保護と制約**:
  - `type` 以外への付与、重複属性、および Region パラメーターや借用参照を含む基底型への `@newtype` は `E0002`（`invalid_newtype_declaration`）で拒否されます。利用者定義 `Drop` の直接実装は `E1016` で拒否されます。
  - `deriving (Default)` は基底型 `T` の既定値（`0`・`0.0`・`false`・空配列等）が述語 `P` をコンパイル時に満たす場合のみ受理され、満たさない場合は `E1025`（`newtype_default_violates_refinement`）となります。`deriving (Json)` の `Decode` は `Name.try_make` を経由して範囲外入力をデコードエラーにします。
  - 公開 C / WASM FFI 境界（`export def` の引数および `extern def` の戻り値）へのリファインメント型またはリファインメント付き `@newtype` の直接配置は `E1008`（`refined_type_in_ffi`）で拒否されます。

### 共用体（union）

<!-- rule: TYP-018 -->

```text
union Shape =
    | Circle of f64
    | Rect of f64 * f64
    | Empty

union Reply<'a> = Pending | Ready of 'a
union Color = Red | Green | Blue

def area :: Shape -> f64 = \shape ->
    match shape with
    | Circle r -> r * r * 3.141592653589793
    | Rect (w, h) -> w * h
    | Empty -> 0.0

def ready_or :: 'a -> Reply<'a> -> 'a = \fallback value ->
    match value with
    | Ready x -> x
    | Pending -> fallback

area (Rect (3.0, 4.0)) + flt (ready_or 10 (Ready 42))
```

`union Name<'a, ...> = Case | Case of Type | ...` は、定義された複数の case のうちいずれか 1 つの値を保持する直和型（tagged union / 代数的データ型）を宣言します。
先頭のパイプ記号 `|` は省略可能であり、各 case は同一行に並べることも、複数行にインデントして記述することも可能です。
各 case が保持できるペイロード（付属データ）の個数は 0 個または 1 個であり、複数の値をまとめて保持したい場合は `Rect of f64 * f64` のように単一のタプル型を指定します。
ペイロードの型には、レコード、タプル、配列、リスト、関数値、他の union など、任意の所有値を使用できます。
型パラメーター、型適用、および `E1024` エラーに関する規則はジェネリックレコードと共通であり、宣言された各型パラメーターはいずれかの case のペイロード型において必ず使用されている必要があります。
union の型名および各 case の識別子名は、必ず ASCII 英大文字で始める必要があります（小文字で始まる名前はパターンマッチにおいてローカル束縛変数として解釈されるためです）。

ペイロードを持たない case（例: `Empty`、`Pending`）は、それ自体が完成したリテラル値として機能します。
ペイロードを持つ case は、ペイロードを引数に受け取る一引数のコンストラクタ関数値として扱われ、`Circle 2.0` や `2.0 |> Circle` のように直接適用するだけでなく、`let wrap = Some` や `apply Some 42` のように高階関数の引数へ関数値として引き渡すことも可能です。
直接の関数適用は中間呼び出しを介さずに値をインラインで組み立て、関数値として独立して扱われた case のみが、具体的な型ごとに 1 つの内部関数へと具象化されます。
パターンマッチにおいては、`Circle r`、`Rect (w, h)`、`Some (Some x)` のように case 名に続けてペイロードのパターンを 1 つ配置し、ペイロードのない case は case 名単体を記述します。ペイロードの有無や個数の不一致は `E1020` エラーとなります。
パターン内の名前解決では、まず union の case コンストラクタとしての解決を試み、次いでアクティブパターン、最後に新しいローカル変数の束縛として解釈されます。

無修飾の case 名は、自モジュール内の宣言、次いでプロジェクト全体で一意に定まる public な case の順序で解決され、同一優先度で複数の候補が存在する場合は曖昧性エラー `E1004` となります。修飾して参照する場合は、`Module.Case`、自モジュール内の `Union.Case`、または `Module.Union.Case` の形式を使用します（モジュール名と同一の名前を持つ union の case は、`Shape.Rect` のように `Module.Case` で参照し、`Shape.Shape.Rect` のような冗長な記述は `E1004` となります）。
`Choice.Some` のようにモジュールパスで始まる記述は、その外部モジュールに定義された case を指します。自モジュール内にも同一名の `union Choice` が定義されている環境で自モジュール側を明示したい場合は、単に `Some` と書くか、自モジュールの完全修飾パスを付与して `Main.Choice.Some` と記述します。外部モジュール `Choice` にその名前の関数・定数・case のいずれもない場合、名前空間を付けない `Choice.Some` は自モジュールの `union Choice` の case に解決されます（その union にも該当する case がなく、モジュール `Choice` に同名のアクティブパターンがある場合、パターンではそのアクティブパターンを指します）。この規則はモジュール `Choice` の配置（ルート直下、サブディレクトリ、別の名前空間）に依存しません（E21）。名前空間を付けた `Lib::Choice.Some` はモジュールだけを指し、自モジュールの union には解決されません（`E1002`）。
標準ライブラリのモジュールはユーザー定義モジュールよりも後に検索されるため、自モジュール内に `union Maybe` を宣言している場合、無修飾の `Maybe.Some` は自モジュール側の case として解決されます。標準ライブラリ側の case を参照したい場合は `std::Maybe.Some` と明示的に修飾してください（対象の union に存在しない case 名を指定した場合は `E1002` エラーとなります）。標準ライブラリのモジュールの関数（`std::Path.join`）と組み込み関数（`std::Mutex.create`・`std::DataChannel.bounded`）も、`std::` を付ければ同名の自前の union があっても標準の関数に解決します（E20）。無修飾の組み込み関数（`Mutex.create`）は自前の `union Mutex` のケースとして探し、`E1002` の文に `write 'std::Mutex.create' for the standard library's function` を足します（標準ライブラリのソースで定義した関数は、無修飾でも標準の関数です）。
同一モジュール内に存在する他の型名（レコード、union、型クラス、組み込みクラス）、case 名、関数名、アクティブパターン名と衝突する union 名および case 名の宣言は `E1001` エラーとなります（case 名とその所属 union 名が同一である `union Pair = Pair of ...` のような宣言も、同一名前空間での衝突として `E1001` となります）。

Copy、move、drop、借用、および tzroutine への送信（Send）の可否は、具体化されたペイロード型から構造的に自動決定されます。
非再帰の union は、すべての case のペイロードが Copy 可能であれば全体も Copy 可能となり、例えば `Maybe<[i64]>` の複製時には内部の配列バッファも独立してディープコピーされます。
所有権を持つ union からパターンマッチによって非 Copy なペイロードを取り出して束縛した場合、ペイロードの所有権は move され、その後に元の union 変数全体を再利用しようとすると使用後エラー `E1012` となります。
なお、ガード条件の評価中における束縛変数は読み取り専用の別名として扱われるため、ガード条件が成立しなかった場合でも、後続の match 節で同一の union 変数を安全に再照合できます。
配列やリストの要素、あるいは参照先のデータ構造内に格納された非 Copy なペイロードは、内部に借用を含まない具象型であれば、所有権を奪うことなく読み取り専用のビュー（借用参照）として安全にパターン束縛できます。
ビュー束縛は match 節の内部でさらに借用することは可能ですが、外側へ move することは禁止されています。ビューが生存している間は、元となるメモリ領域の置換、move、および排他借用はすべて拒否されます。
ジェネリック union は `Maybe<ref T>` のように共有借用参照をペイロードとして保持することが可能です。この場合、元リソースの借用関係（loan）が保持され、コピー、パターンマッチ、および関数の戻り値返却を経由した場合であっても、参照先の生存期間を超えて生存することはできません。
なお、排他借用の格納や、`Hold of &i64` のような型宣言自体に借用記号を直接記述する構文は禁止されており、`E1013` エラーとなります。

メモリレイアウトは、識別用のタグ（tag）と、最大のペイロードを格納可能なメモリ領域の組み合わせで構成されます。タグは case の数に応じた最小の幅（256 個まで 1 バイト、65,536 個まで 2 バイト、それを超えると 4 バイト）で、ペイロードの領域は最大のペイロードのアライメント（16 バイトまで）に揃えます。case がちょうど 2 つで、1 つがペイロードなし、もう 1 つのペイロードが `string`・`utf8string`・配列の union は、タグを持たずペイロードそのものです（負の長さがペイロードなしの case）。ネイティブのターゲットでは、スライスでない `ref` のペイロードも同じです（null ポインタがペイロードなしの case）。WebAssembly は `--stack-first` でアドレス 0 も有効なオブジェクトの位置になり得るので、`ref` のペイロードにはタグが付いたままです。関数値のペイロードも同じで、null のディスクリプタ（関数値の先頭のポインター）がペイロードなしの case です。ディスクリプタは静的データでアドレス 0 には置かれないので、WebAssembly でもタグは付きません。case が 3 つ以上、両方の case にペイロードがある、`Drop` を実装している、再帰している union は対象外です。実際の大きさは [`union` のリファレンス](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/types/unions.md)と `docs/architecture.md` に書きます。
`E1010` のための保守的なサイズ見積もりは、実際のレイアウトとは独立で、ペイロードを持たない union で 8 バイト、ペイロードを持つ union で 16 バイトと最大ペイロードサイズを 16 バイトアライメントに切り上げた値の合計となり、64 KiB のサイズ上限（`E1010`）が具象型ごとに厳密に検証されます。
再帰呼び出しを含む具象 union は、後述のヒープ所有ノードへのポインタとして表現され、値のサイズは保守的に 8 バイト（ポインタ 1 つ分）となります。
union 型に対する等値比較や文字列表現のサポートは、手動でのインスタンス実装か、後述の `deriving` 構文によって付与します（未実装の場合は `E1005`）。
なお、union 型を C 言語ホスト向けの `export def` 関数の引数や戻り値として直接公開することはできません（`E1008`）。
パターンマッチの網羅性はコンパイル時に静的に検証され、未処理の case が存在する場合は `E1021` エラーとなります（詳細は [match と分解](#match-と分解) 参照）。

#### 再帰的なデータ型

```text
union Tree<'a> = Leaf | Node of Tree<'a> * 'a * Tree<'a>
record BranchData { left: Tree<i64>, right: Tree<i64> }
union Rose = Branch of [Rose]
record Link { next: Maybe<Link> }
```

<!-- rule: TYP-017 -->
union のペイロードを経由するデータ構造の循環定義が正式に許可されています。配列、リスト、Vec の空コレクションも、有限データの安全な基底ケースとして機能します。
ただし、union を介さないレコード同士の直接のサイズ循環や、有限の停止基底を持たない `union Bad = Loop of Bad` のような定義は `E1010` エラーとなり、型引数が再帰ごとに無限に増大・置換される多相再帰は `E1017` リソース上限エラーとなります。型展開の最大深度 128、名前付き具象型の上限 4096 件の制限も厳格に維持されます。
多相再帰の判定は宣言ごとです。ジェネリックな宣言を自身の型パラメーターのまま展開し、同じ宣言の別の型引数（`Bad<['a]>`、引数を入れ替えた `Swap<'b, 'a>` など）に到達すれば `E1017` です。ほかの型の中で同じ宣言が別の型引数で現れること、たとえば `parent: Maybe<Rc.Weak<Node>>` を持つ `Node` について `Rc.upgrade` が返す `Maybe<Rc<Node>>` の中で `Maybe<Rc.Weak<Node>>` に出会うことは多相再帰ではありません。
`Maybe<Link>` と `Maybe<i64>` の内部メモリ表現は型引数に応じて個別に決定され、非再帰的な具象型が不要なポインタ間接参照へと劣化することはありません。

再帰データ型は構造的に非 Copy（所有型）となります。部分 move、共有借用によるパターンマッチ、およびガード条件の規則は非再帰型と完全に共通です。
コンストラクタは、ペイロード全体の式を左から右へ 1 回だけ評価し終えた後にヒープノードを確保します。
ペイロードを持たない最初の case は NULL ポインタとして表現されるため、メモリ確保は発生しません。その他のペイロードを持つ case はヒープ上に所有ノードとして確保・保持されます。
コード上で明示的に `new` や `box` などのキーワードを記述する必要はありません。メモリ確保に失敗した場合は安全にトラップし、WASM 環境では線形メモリの上限（デフォルト 16 MiB）を超過することはありません。

再帰データ構造のメモリ解放は、追加のメモリ確保を一切伴わない反復ループ（スタックレス走査）によって実行されます。関数値のクロージャ環境を複製する際にも、再帰ノードおよびそれに内包される配列・リスト・Vec が同一の反復アルゴリズムによってディープコピーされるため、データ構造のネスト深度に比例してコールスタックを浪費する心配がありません。
ただし、このスタックレス保証はデータ構造の内部クローンおよび解放処理に適用されるものであり、関数環境を多重に捕捉する極端な再帰や、ユーザーが明示的に記述した非末尾再帰関数呼び出しまでをスタックレス化するものではない点に留意してください。
実行時におけるノードの循環参照グラフの形成とガベージコレクション（GC）は言語レベルで排除されています。
複数の所有者で共有する値は std の [Rc / Arc](#rc--arc) で明示的に共有し、循環するグラフは std の [Arena](#arena) に値を入れ、世代付きのハンドル `Arena.Handle<T>` で指して表します。
型の循環は union の代わりに `Rc`／`Arc`（弱参照を含む）も経由できます（`record Node { value: i64, children: Vec<Rc<Node>> }`）。ただし空のコレクションや union の case で有限の値を作れなければ `E1010` です（`record Loop { next: Rc<Loop> }`）。共有ポインタを経由する循環の中の union も再帰型のヒープノードで表し、自分自身を含みうる値を持つ共有ブロックの解放は、同じ反復走査のワークリストで行います。

#### 自動導出（`deriving`）

```text
record Point { x: i64, y: i64 } deriving (Eq, Ord, Display, Hash, Default)
union Shape = Circle of f64 | Rect of f64 * f64 | Empty deriving (Eq, Display, Encode, Decode)
```

型宣言の末尾に `deriving (...)` を付与することで、同一モジュール内に標準的な条件付き型クラスインスタンスをコンパイラが自動合成します。
導出指定の重複は `E1001`、同一型に対する手書きインスタンスとの競合は `E1016`、導出に対応していない型クラスや未対応フィールドを含む場合は `E1025` エラーとなります。
自動生成されるインスタンス数はプロジェクト全体で最大 1024 個、各導出式は最大 4096 ノード／ネスト深度 128 までに制限され、超過時は `E1017` となります。
標準ライブラリの `Maybe` と `Result` も同じ導出でインスタンスを持つので、それらをフィールドやペイロードに持つ型もそのまま導出できます（[Maybe と Result](#maybe-と-result)）。

- `Eq` の導出: レコードは定義されたフィールド順序で各フィールドを比較し、union はタグの一致を確認した後に対応するペイロードを比較します。最初の不一致（false）を検出した時点で短絡評価して高速に終了します。
- `Ord` の導出: 事前に `Eq` の導出または実装が必要です。レコードはフィールドの辞書式順序に従い、union は case の宣言順序に従って大小関係を判定します。NaN との比較などで順序判定が成立しない場合は後続の比較を行いません。
- `Default` の導出: レコードは全フィールドのデフォルト値を結合し、union は宣言の先頭に位置する第 1 の case のデフォルト値を生成します（空コレクションの要素型に対して Default 制約は要求されません）。先頭の case が再帰構造を持っており有限値で終了しない既定値の生成は拒否されます。
- `Display` の導出: レコードは `Point { x: 1, y: 2 }`、union は `Empty` や `Rect (1, 2)` のような標準的な文字列表現を出力します（配列は `[a, b]`、リストは `[|a, b|]`、タプルは `(a, b)` 形式）。
- `Encode`／`Decode` の導出: レコードは宣言順の JSON object（キーはフィールド名、`@json "名前"` を付けたフィールドはその名前）、union はペイロードなしの case を `"Case"`、ペイロードありの case を `{"Case": payload}`（複数のペイロードはタプルなので配列。case 名も `@json` で変えられる）にします。`@json` は `deriving (Encode, Decode)` のある型にだけ書け（無ければ `E1025`）、変えた名前が重なると `E1025` です。decode は余分なキーを無視し、無いキーを `null` として decode して失敗すれば `MissingField` です。encode は最初の Error で止まり、decode は全フィールドを decode して宣言順で最初の Error を返します。生成コードは `$object{i}`／`$field{i}` などの束縛の連鎖と 1 段の `match` で、深さはフィールド数・case 数に比例しません。詳細は [Json](#json) を参照してください。
- 構造内部に含まれる文字列や文字の表示: リテラル風にエスケープ・引用符付きで出力されます。`string`／`char` は `"..."`／`'...'`、UTF-8 文字列型は `u8` プレフィックスを伴います。ダブルクォーテーション、バックスラッシュ、ならびに LF、CR、TAB、NUL などの制御文字は適切にエスケープされ、その他の非表示制御文字や孤立サロゲートは 4 桁の大文字 Unicode エスケープ `\uXXXX`（UTF-8 型では `\u{XXXX}`）として出力されます（正常なサロゲートペアは文字としてそのまま保持されます）。なお、単独の文字列を直接 `Display.display` で出力した場合は従来どおりエスケープなしの生文字列となります。

再帰データ型に対してもこれらの型クラスを導出可能ですが、比較、表示、および Hash 処理においてユーザー定義メソッドを呼び出す処理は通常の再帰呼び出しとなります。
前述のスタックレス保証は再帰構造の内部 clone および drop にのみ適用されるものであり、導出された走査メソッドの実行はデータ構造のネスト深度に応じてコールスタックを消費します。

`Hash` の導出では、64-bit FNV-1a アルゴリズム（オフセット: `14695981039346656037`、素数: `1099511628211`）が使用されます。
各ハッシュ計算はオフセット値から開始され、すべてのタグ値、データ長、インデックス、および子要素のハッシュ値を 8 バイト little-endian のバイト列として順次攪拌します。
整数や浮動小数点のペイロードはビット幅どおりに、文字列は内部の格納単位（UTF-16 コード単位または UTF-8 バイト）を順次攪拌し、生ポインタ値やパディング領域の不定データがハッシュ値に混入することはありません。

| 型カテゴリ | Canonical Stream 形式 |
|---|---|
| `bool`／`unit` | タグ `0x01` ＋ 0/1、タグ `0x02` のみ |
| 整数／binary／decimal | タグ `0x10`／`0x20`／`0x30` ＋ `log2(ビット幅/8)`、ペイロードビット列 |
| `string`／`utf8string` | タグ `0x53`／`0x73`、コード単位数／バイト長、UTF-16 は 2 バイト単位／UTF-8 はバイト列 |
| `char`／`utf8char` | タグ `0x43`／`0x63`、UTF-16 コード単位（2 バイト）／Unicode スカラー値（4 バイト） |
| タプル／配列／リスト／レコード | タグ `0x54`／`0x41`／`0x4C`／`0x52`、要素数、各インデックスと子要素のハッシュ値 |
| `union`／匿名共用体 | タグ `0x55`、case インデックス、ペイロードのハッシュ値（ペイロードなしは全ビット 1）。[匿名共用体](#匿名共用体)の case インデックスは、正準順序での要素の位置（0 始まり） |

浮動小数点のハッシュ計算では $\pm 0.0$ を同一の値として扱い、NaN は各型固有の正の quiet NaN へと正規化されます。
decimal 型は非ゼロ係数の末尾の冗長なゼロを除去し、指数を表現上限まで引き上げた BID 形式へと正規化することで、同一のコホートに属する数値が同一のハッシュ値となることを保証します。
なお、この `Hash` は暗号学的な安全性を目的としたものではなく、ランダムシードも保持しないため、悪意ある HashDoS 攻撃への直接の耐性はありません（乱数シードを用いてハッシュ衝突攻撃を緩和するコンテナについては [HashMap / HashSet](#hashmap--hashset) を参照してください）。

### 匿名共用体

```text
def describe :: own (i64 | string | bool) -> string = \value ->
    match value with
    | :? i64 as n -> $"int {n}"
    | :? string as s -> s
    | :? bool as b -> if b then "yes" else "no"

let first: (string | bool | i64) = 42
describe first                      // "int 42"
```

匿名共用体 `(T1 | ... | Tn)` は、宣言を持たず、要素の型そのものがケースを表す直和型です（A24、D-62。F# の提案 FS-1092 に当たります）。型の構文は `type-primary = ... | "(" type { "|" type }+ ")"` で、括弧は省略できず、要素は 2 個以上です。各要素は型全体（`type_expr`）なので、`->` と `*` は `|` より強く結び付きます（`(i64 -> i64 | string)` は `((i64 -> i64) | string)`）。要素の間の `||` は `E0002`（`anonymous_union_double_bar`）、構文の入れ子の上限を超える要素の数は `E0002`（`too_many_anonymous_union_members`）です。
型の解決では、各要素を解決し（型別名は展開済み）、要素が匿名共用体ならその要素で置き換えてフラット化します。平坦化の後の要素が 32 個を超えれば `E1017`（`anonymous_union_member_limit`）、`Type::Error` を含めば結果も `Type::Error`、要素の型に書いた借用（`ref T`・`dyn C {r}`。タプル・配列・リストと共用体の型引数の中、型別名の引数を含む。関数型の引数と結果は含まない）は `E1013`（`anonymous_union_borrowed_member`。名前付きの union のペイロードと同じ `contains_reference` で、レコードは中を見ないので借用を持つレコード（`View`、`Box<ref string>`）は要素にでき、型引数の具体化で入る共有借用も要素に入り、借用検査がその借用を追う。排他借用は具体化した型の検査で `union_payload_exclusive_borrow`）、型変数そのものか頭が型変数の要素は `E1041`（`anonymous_union_type_variable`）です。続けて要素を正準順序に並べ、順序を決められない組（型引数によっては同じ型になる `Maybe<'a>` と `Maybe<i64>`、`(i64 -> 'r)` と `(i64 -> i64 -> i64)`。関数型が純粋かどうかだけが違う `(i64 -> i64)` と `pure (i64 -> i64)`）は `E1041`（`anonymous_union_indistinct_members`）、等しい組（型別名を経た `(Meters | f64)` を含む）は `E1041`（`anonymous_union_duplicate_member`）です。
正準順序は、まず型の種類の順位（整数 < 2 進浮動小数点 < 10 進浮動小数点 < SIMD < `bool` < `unit` < `char` < `utf8char` < `string` < `utf8string` < レコード < 共用体 < 配列 < スライス < 固定長配列 < 長さ < リスト < `Vec` < タプル < `Once` < ハンドル < 関数 < 参照 < `dyn` < `Rc`／`Arc`）で比べ、同じ種類どうしは中身で比べます。整数は `(ビット幅, 符号の有無)` の順（`i8u` < `i8` < `i16u` < ...）、レコードと共用体は宣言の修飾名の文字列順、次に型引数、配列・リスト・`Vec` は要素、タプルは要素数と要素、関数型は、純粋かどうかを除き、カリー化をフラット化した引数（純粋な関数型も、純粋でない関数型を返すなら、その引数を続けて読む。結果が純粋な関数型なら列はそこで終わる）を先頭から順に、次に引数の少ないほうを先に、最後に結果で比べ、引数の規約は比べません。純粋かどうかは順序のキーにしません: 純粋かどうかが違い、ほかの位置でも違う 2 つの型は、どちらの違いが先にあっても、ほかの位置の違いで並べます（`((pure (i64 -> i64) * i64) | ((i64 -> i64) * string))` は 2 番目の要素で決まる。純粋かどうかを先頭のキーにすると、3 つの要素の順序が循環しうる）。引数の数を先に比べないのは、関数型の結果が型変数のとき、型引数が関数型になると引数が増えるためです: `((i64 -> 'r) | (string -> i64))` は先頭の引数で決まり、`'r` が何でも順序は変わりません。そこまでの引数が同じで、結果が型変数（または推論変数・型構築子の適用）の短いほうは、長いほうと「決められない組」です。純粋な関数の値は純粋でない関数型の値としても使えるので、純粋かどうかだけが違う組（要素の中の関数型だけが違う組を含む）も「決められない組」です。純粋な関数型どうしで、カリー化の形だけが違う組（`pure (i64 -> (i64 -> i64))` と `pure (i64 -> i64 -> i64)`。別の型だが表示が同じ）も同じです。決まった順序と要素の区別は、型引数をどう置き換えても変わりません。型の内部の番号ではなく修飾名で比べるので、モジュールを足しても順序は変わりません。そのため `(A | B)` と `(B | A)`、`(A | (B | C))` と `((A | B) | C)` はどこで書いても同じ型で、表示（`Type::display`）もタグの番号もこの順です。

期待される型が匿名共用体 `U` の位置で、式の型が `U` の要素のどれか 1 つ `M` に決まるとき、式の値を `M` のケースとしてラップします（注入。型付き IR は `Some x` と同じ構築）。暗黙の変換をしない規則の、D-62 で定めた唯一の例外で、値は変えずにタグだけを付けます。期待される型を下へ渡す式（`if`・`match`・ブロック・`select`・`@checked`）は、アームごとに注入します。型付きホール `?` はラップせずに `U` を期待される型として報告します。接尾辞のない整数のリテラルは整数の要素、なければ `bigint` の要素、なければ浮動小数点の要素の組から、接尾辞のない浮動小数点のリテラルは浮動小数点の要素から選び、組に 2 つ以上あれば既定の型を選ばず `E1041`（`anonymous_union_ambiguous_literal`）です。ラムダは関数型の要素、`Dyn.of x` は `dyn` 型の要素、配列・リストのリテラルは配列・リストの要素、タプルのリテラルは同じ長さのタプルの要素がちょうど 1 つならそれを期待される型にして検査します。配列のリテラルは、配列か固定長配列の要素が 2 つ以上あれば、動的配列の要素と、長さがリテラルの要素数と同じ固定長配列の要素のうち、要素の型が合いうるものを数えます: 形（長さ）で 1 つに決まればそれを期待される型にし、そうでなければ期待される型なしで検査してから数え、固定長配列の要素 1 つだけならその固定長配列の値にし、固定長配列の要素とほかの要素の両方が合えば既定の型を選ばず `E1041`（`anonymous_union_ambiguous_member`、`this array literal could be [i64] or [i64; 3] in ([i64] | [i64; 3])`）です。値の中の配列のリテラルも既定の型を選びません: 期待される型なしで検査した値が配列のリテラルを含み、リテラルを固定長配列として読めば別の要素にも合うとき（リテラルの中のリテラルとタプルの要素は長さと要素を比べ、それ以外の形の値は、値の型の動的配列を要素の固定長配列と合いうるものとして数える）は同じ `E1041` です（`this value, which holds an array literal, could be Maybe<[i64]> or Maybe<[i64; 2]> in ...`）。それ以外の式は期待される型なしで検査し、得た型が匿名共用体ならラップせず、要素の数が `U` より少なければ拡大し（下の「拡大」）、多ければ `E1003`（`anonymous_union_not_subset`）、同じなら `U` と単一化し、数のリテラルでない未定の推論変数なら `U` と単一化し、参照 `ref T` なら `T` で、それ以外はその型で、合いうる要素を数えます（推論変数はどの型とも合いうるが、値の型に 2 回以上現れる推論変数は、1 つの要素と比べる間どこでも同じ型で、`(Maybe<?a> * Maybe<?a>)` は `(Maybe<i64> * Maybe<i64>)` に合い `(Maybe<i64> * Maybe<string>)` に合わない。ただし比較の中で推論変数の表す型が `E1017` の上限を超えて大きく・深くなるか、それを辿る手数が上限を超えれば、その先の推論変数は再びどの型とも合いうる。数のリテラルの推論変数は、そのリテラルが求めるクラス `Integer`・`SignedInteger`・`Float` のインスタンスを持つ型とだけ合うので、整数のリテラルは浮動小数点や `BigInt` の要素に、浮動小数点のリテラルは整数の要素に合わない。関数型は、単一化と同じく純粋かどうかと共通の引数を比べてから残りを比べるので、結果が推論変数の `string -> ?r` は `string -> i64 -> i64` とも合いうる。値そのものの関数型だけは、関数型を注釈した位置と同じく純粋かどうかを調整して比べる。数え方は、その要素を注釈した位置が受け入れる要素を落とさない）。1 つならラップし、2 個以上なら `E1041`（`anonymous_union_ambiguous_member`。数のリテラルの型が決まっていなければ `this value could be (i32 * i32) or (i64 * i64) in ...` と、型を示さない）です。0 個のとき、関数の値は、借用する引数（`ref T`）と値で受け取る引数（`T`）の違いを埋めるアダプター（関数型を注釈した位置と同じもの）を通して数え直し、1 つならその要素にします（`def len :: string -> i64` を `((string -> i64) | i64)` へ渡せる）。それでも 0 個なら `E1003`（`anonymous_union_not_member`、`expected (i64 | string), found bool; bool is not a member of the anonymous union`。値が型の決まっていない数のリテラルを含めば、help が接尾辞か注釈を案内する）です。引数の位置では、期待される型が `U` でも `ref U`（読み取りの引数）でも同じ判定で `U` の値を作り、一時値として借用します。パイプの左辺も同じです。並んだ式（配列・リストの要素、`if` のブランチ、`match` のアーム）は前の式の型を次の式の期待される型にするので、期待される型のない位置では `[a, 2]`（`a` が匿名共用体）の `2` はラップされ、`[3, a]` は `E1003` です。共用体の構築子は匿名共用体を期待される型として受け取らず（「それ以外の式」）、その引数は期待される型なしで検査します（`let v: (Maybe<[|i64|]> | string) = Some [||]` は `E1004`）。
コンテナと関数の中（`[i64]` から `[(i64 | string)]`、`i64 -> unit` から `(i64 | string) -> unit`）、参照の型（`ref i64` から `ref (i64 | string)`）、期待される型のない位置（`let xs = [1, "a"]`）では注入せず、型変数の推論が要素の型を共用体へ広げることもありません。注入は値の使用で、Copy の値は複製し、非 Copy の値は共用体へ move します。注入する式は 1 回だけ評価し、評価順は変わりません。

拡大（A25。D-62 の決定 1 の範囲）: 期待される型が匿名共用体 `U` の位置（注入と同じ位置）で、式の型が別の匿名共用体 `V` で、`V` の要素の数が `U` より少ないとき、`V` の各要素を `U` の等しい要素（なければ、注入と同じく、ただし型を調整せずに数えて合いうるただ 1 つの要素。1 つの要素の比較の中では、2 回以上現れる推論変数をどこでも同じ型として数えるので、`(i64 | (Maybe<?a> * Maybe<?a>))` は `(i64 | (Maybe<i64> * Maybe<i64>) | (Maybe<i64> * Maybe<string>))` へ拡大して `?a` を `i64` に解き、`(i64 | (Maybe<i64> * Maybe<i64>) | (Maybe<string> * Maybe<string>))` へは `E1041`）へ対応させ、`V` の値を `U` の値にします。値は変えず、対応する要素のタグを付けてペイロードを移します。`let a: (i64 | string) = 1` の後の `let b: (f64 | i64 | string) = a` と、`(i64 | string)` を返す関数の結果を `(f64 | i64 | string)` の引数やパイプへ渡す式が通ります。`U` に対応する要素のない要素があるとき、または `V` の要素のほうが多いとき（縮小）は `E1003`（`anonymous_union_not_subset`、`expected (i64 | f64 | string), found (i64 | bool); bool is not a member of (i64 | f64 | string)`。`expected`・`found` を持ち、help が `U` の要素を並べて `:?` での取り出しを案内します）、要素の数が同じなら従来どおり単一化（違えば `E1003` の `type_mismatch`）、2 つ以上の要素と合いうる要素は `E1041`（`anonymous_union_ambiguous_member`、`the member ... of ... could be ... or ... in ...`）です。要素は型テストと同じく型を調整せずに対応させるので、関数型の要素は純粋かどうかまで同じ要素にだけ対応します（`(i64 | pure (i64 -> i64))` から `(i64 | bool | (i64 -> i64))` へは `anonymous_union_not_subset`。純粋な関数の値そのものは注入で調整されます）。拡大は値の使用で、式は 1 回だけ評価し、Copy でない要素を持つ共用体は move、Copy の要素だけの共用体は複製です。拡大で move した値をもう一度使う `E1012` は、注記が `value moved here into a wider anonymous union`、help が `a widening moves 'w'; bind the wider value once with 'let wide: (i64 | f64 | string) = w' and borrow 'wide', or move it last` です（`ref w` は拡大しないので案内しません）。レコードのフィールドの拡大（`take r.u`）では、注記が `part of the value moved here into a wider anonymous union`、help が `a widening moves 'r.u' out of 'r'; bind the wider value once with 'let wide: (i64 | f64 | string) = r.u' and borrow 'wide', or move it last` で、ループの前の反復の move なら注記の終わりに `, in the previous iteration of the loop` が付きます。部分適用の読み取りの引数のように呼び出しより長く借用する位置へ、拡大または注入する変数を渡すと、変換した値は一時値なので `E1013`（`borrow_of_temporary`、`borrow requires a local place; 'w' converted into (i64 | f64 | [i64]) is a temporary value`。help は型注釈のある `let` で束縛するか、引数を `own` にするよう案内します）です。借用の先やコレクションの要素にある値は、Copy の要素は複製し、Copy でない要素は注入と同じ所有権の誤り（`E1012`）です。参照 `ref V` の値は拡大せず `E1003`（`type_mismatch`）で、既定で読み取りの引数ならメッセージが `own` と書くよう案内し、そうでなければ help が `an anonymous union is widened from an owned value` です（Copy で drop の要らない共用体の引数は値なので拡大します）。総称の読み取りの引数（`def keep :: 'a -> (Maybe<'a> | i64) -> (Maybe<'a> | i64 | bool) = \_x v -> v` の `v`）は、共用体なしの `\_x v -> v` と同じく本体が値をビューから取り出すので、具体化した型が Copy であることを求め、Copy でない型の呼び出しは `E1005`（`no instance for Copy<string>; ...`。位置は呼び出す関数）です。`own` と書けばどの型でも渡せます。コンテナと関数の中（`[V]` から `[U]`）、二項演算子のうちもう片方の被演算子の型を期待される型として受け取る被演算子（左を先に検査するので右。左が接尾辞のない数のリテラルなら左。`v == w`。括弧だけで囲んだ式を含む。片方だけを move することになるため）と、その被演算子の値になる位置（`if` のブランチ、`match`・`select` のアーム、ブロックの結果、`@checked` と計算式の中身。`v == (if c then w else u)` はブランチの `w` に、`v == (if c then v else w)` は `else` の `w` に `E1003`。左の被演算子の型がまだ推論変数でも同じ）では拡大しません（被演算子の中の呼び出しの引数と型注釈のある `let` では拡大します）。並んだ式は注入と同じく前の式の型を期待される型にするので、期待される型のない `[v, w]` は `w` を拡大し、`[w, v]` は `E1003` です。先に検査する被演算子はひとりで検査するので、その中の `if`・`match`・`select` もこの規則に従い、`(if c then v else w) == x` と `1 == (if c then v else w)` は `w` を拡大します（`if` はブランチの値から新しい値を作るので、ブランチの変数は拡大しなくても move されます）。再帰しない匿名共用体の拡大は確保をしません。総称の関数の中で型変数を含む要素と並ぶ配列・リストの要素（`(Maybe<'a> | [i64])` から `(bool | Maybe<'a> | [i64])` へ）も、どの型引数で具体化しても同じです。読み取りの引数へ渡すときも（引数に書いた `if`・`match`・ブロックのブランチで拡大するときも）、呼び出しは拡大した一時値を借用し、所有する値の配列・リストの要素はその一時値へ move されます。配列・リストの要素は、拡大した値を後でもう一度使うとき、拡大がループの本体の中にあるか同じ関数のその後ろにループがあるとき、パイプの左辺を拡大するときに 1 回複製されます（名前付きの union を `match` でラップし直すときと同じです。`W1006`・`E1031` は、後でもう一度使う値とパイプの左辺では拡大した値の位置、ループによる複製では拡大した値の直後の幅 0 の位置に出ます）。型の循環に入った匿名共用体への拡大は、ヒープのノードを確保します。

型テストのパターン `:? T`・`:? T as x`（[match と分解](#match-と分解)）は、照合する値が匿名共用体で、`T` がその要素のとき、その要素のケースかどうかをタグで比べます。照合する値の型は、パターンを検査する時点で匿名共用体に決まっていなければなりません（参照は自動で外します）。決まっていなければ `E1041`（`type_test_unknown_scrutinee`）、匿名共用体でなければ `E1041`（`type_test_not_anonymous_union`）です。`T` は本体の型注釈と同じ規則で解決し、どの要素とも等しくなければ `E1041`（`type_test_not_member`）です。型テストは注入の調整をしないので、純粋かどうかだけが要素と違う関数型も要素ではありません。`as x` の束縛の型は要素の型で、所有権の規則は共用体の case のペイロードの束縛と同じです。`as` の後の名前は、ほかのパターンの `as` と同じくいつも新しい束縛で、同じ名前の case やアクティブパターンがあってもそれで照合しません（`:? Maybe<i64> as None` は要素の値を `None` という名前に束縛します）。網羅性は要素ごとのケースとして数え、足りなければ `E1021 match is not exhaustive; missing: :? string` で、`| :? string -> unreachable ()` を足す修正案を持ちます。`:?` の型の名前はほかの診断と同じ表記で、それが `match` の位置で別の宣言を指すときは（型引数と中の匿名共用体の要素でも）完全な名前で書きます（`union Maybe = Nothing` を宣言したモジュールでは `:? std::Maybe<i64>`）。その位置でどの名前でも指せない宣言を含む要素には、修正案を出しません。

絞り込み（A25）: `:?` の型が匿名共用体 `W` のとき（`:? (i64 | f64)`・`:? (i64 | f64) as x`）、照合する値（型 `U`）が `W` の要素のどれかのケースかをテストします。`W` の各要素は `U` の要素でなければならず（`:? T` と同じく型を調整しないので、関数型は純粋かどうかまで同じもの。`U` の要素の推論変数は拡大と同じく数えるので、`(i64 | bool | (Maybe<?a> * Maybe<?a>))` に `:? ((Maybe<i64> * Maybe<string>) | i64)` は要素でない）、そうでなければ `E1041`（`type_test_not_member`。正準順序で最初の、要素でない型を名指しします）。照合は要素ごとのタグの比較を OR でつないだもので、網羅性も `:? W0 | :? W1 | ...` と同じです（`(f64 | i64 | string)` に対する `:? (i64 | f64)` だけの `match` は `missing: :? string`。足りない要素の型は `:? T` と同じく `match` の位置で指せる表記で書きます）。`as` のない形は束縛を作らず、どの位置にも書けます。`as` の後の名前は `:? T as x` と同じくいつも新しい束縛で、同じ名前の case やアクティブパターンがあっても絞った値全体を受け取ります。`W` が `U` のすべての要素を持つとき、`as x` は値そのものを束縛し（`x` だけのパターンと同じ規則で、テストはありません）、要素が少ないとき、`x` は `W` の値として作り直した新しい値です（絞り込みで作った値は、同じパターンのほかの束縛より先に解放されます）:

- 所有する値を照合するガードのないアームでは、`W` に Copy でない要素があればペイロードを move して作り（照合した値は使えなくなります）、すべて Copy ならペイロードを複製して作ります（照合した値はアームの中でも後でも使え、アームの中で move や代入もできます）。
- 借用の先・コレクションの要素・既定の読み取り引数など、case のペイロードの束縛がビューになる位置と、ガード（`when`）のあるアーム（ガードはアームを選ぶ前に束縛を読む）では、`W` の要素がすべて Copy ならペイロードを複製して作り、Copy でない要素があれば `E1041`（`type_test_narrow_borrowed`。位置は `:?` で、括弧で囲んだ型テストでも同じです）です。メッセージは `cannot narrow a borrowed value into (i64 | string) because string is not Copy`（help `match each member with its own ':?' arm, or match an owned value`）と、所有する値のガードのあるアームの `cannot narrow a value into (i64 | string) in an arm with a guard because string is not Copy`（help `match each member with its own ':?' arm, or test the condition in the arm's body`）です。型変数を含む要素は Copy でない要素として扱います。
- ガードのないアームでも、同じ代替のほかの束縛が照合する値から Copy でない値を move するとき（`(:? (i64 | f64) as n) as whole`。照合する共用体が Copy なら、絞る部分と重なる値を move するときだけで、`(s, :? (i64 | [i64]) as x)` の `s` のように別の部分を move するときは含みません）、照合する共用体が Copy でなくアームの本体が照合した変数（またはそれを借用した参照）を使うとき、照合する共用体が Copy でなく関数型の要素のように借用を持ちうる要素を持つとき（`(i64 | f64 | string | (i64 -> i64))` を `:? (i64 | f64) as n` で絞る）、照合する共用体が型変数を含むとき（`(i64 | f64 | Maybe<'a>)`。`'a` が文字列と関数の組のように借用を持つ Copy でない型でありうるので、どの型引数でも）は、`W` の要素がすべて Copy なら、ガードのあるアームと同じくパターンの手順でペイロードを複製して作ります。Copy でない要素があれば、同じ値を 2 回 move するので `E1012` です。照合した値が一時値なら、メッセージは生成した局所の名前を出さず `use of moved or partially moved matched value: two bindings of the pattern take the same part of it` で、注記が先に move した束縛を指します（名前付きの union の `(A owner) as whole` も同じです）。
- OR パターンの両側が同じ名前を絞り込みで束縛できるのは、同じ型の値を同じ `W` で絞るときだけで、片側だけが絞り込みのとき・絞る前の型が違うときは `E1020`、`W` が違えば `E1003` です。
- 絞り込みは `W` の要素の数だけ代替を作るので、パターンの代替の上限（1,024。`E1017`）に数えます。
- 再帰しない匿名共用体の絞り込みは確保をしません。配列・リストの要素は 1 回（パターンの手順で作る場合は 2 回）複製され、`W1006`・`E1031` はパターンと束縛の名前の位置に出ます。照合する共用体の要素がすべて Copy のとき（`(i64 | f64 | [i64])` を `:? (i64 | [i64]) as x` で絞る）も、借用の先や後でもう一度使う値から絞るときも、複製は絞った値への 1 回です（照合した値全体は複製しません）。その共用体の絞り込みがほかの束縛の move する別の部分と並ぶとき（`(s, :? (i64 | [i64]) as x)`）は、照合した値をその後使わず、case のペイロードの中でもなければ 1 回、そうでなければ照合した部分全体の複製と合わせて 2 回です。

匿名共用体は、要素数 n ごとにコンパイラが合成した総称の union 宣言（擬似モジュール `$anonymous` の `Union$n`）の具体化です。合成は、どれかのモジュールが匿名共用体の型か型テストのパターンを書いたときだけ行い、書かないプログラムの出力は変わりません。合成した名前は識別子に書けず、診断・hover・`doc`・`kg`・`api-diff`・型付きホールの候補には現れません。Copy・Send・drop・レイアウト（1 バイトのタグと最大の要素の領域。すべての要素の表現が同じならペイロードを共有）・再帰（名前付きの型の循環に入れば、名前付きの union と同じくヒープのノード）・64 KiB の上限（`E1010`）・`export` の制約（`E1008`）は、名前付きの union の規則がそのまま決めます。匿名共用体を head とする `instance` は `E1041`（`anonymous_union_instance`）です。

匿名共用体は、タプルと同じく、要素のインスタンスから決まる組み込みの `Eq`・`Ord`・`Hash`・`Display` を持ちます（A26）。どれも要素ごとの同じクラスの制約を要り、足りなければ要素を示す `E1005` です（`(i64 | bool)` の `<` は `no instance for Ord<bool>`）。

- `Eq`: 2 つの値のタグが同じで、ペイロードが要素の `==` で等しいとき真です。タグが違えば、ペイロードを比べずに偽です。`!=` は、タグが違えば真、同じなら要素の `==` の否定です。
- `Ord`: `<`・`<=`・`>`・`>=` は、タグが違えばタグの大小（正準順序での要素の位置。書いた順ではありません）で、同じなら要素の同じ演算子で決まります。`i64` の値はどの `string` の値よりも小さくなります。NaN と符号付きゼロは要素の演算子のままで、`(f64 | string)` の NaN は自分自身と等しくなく、`0.0 == -0.0` は真です。
- `Hash`: 名前付きの union の導出と同じ列（Canonical Stream の `union` の行）です。同じ要素を正準順序に case として並べた名前付きの union（`union R = A of i64 | B of string deriving (Hash)`）と同じ値になり、`(i64 | string)` の `1` は `15967365493956732001`、`"one"` は `17017872639125386659` です。
- `Display`: ペイロードの表示だけで、要素の型名は書きません。単独の値と文字列補間は要素の `Display`（文字列は引用符なし）、配列・リスト・タプルと、導出したレコードや union の中では、要素の引用付きの表示（文字列は `"one"`）です。`Display.display (a, b)` は `(1, "one")` です。

比較演算子のもう一方の被演算子は注入されるので、`v == 1`（`v: (i64 | string)`）は `1` を `i64` の要素としてラップしてから比べます。左辺が接尾辞のない数のリテラルの `1 == v` も同じです。匿名共用体は `HashMap`・`HashSet`（`Eq` と `Hash`）と `Map`・`Set`（`Ord`）のキーにでき、匿名共用体をフィールドやペイロードに持つ型に `deriving (Eq, Ord, Hash, Display)` を付けられ、`Dyn.of` で `dyn Display` などに格納できます（表示はペイロードだけ）。`const def` の中の比較は、タプルや名前付きの union と同じ `E1026` です。リテラルのパターン（`| 1 ->`、`| "x" ->`）は `==` での比較なので、`Eq` を持つ匿名共用体にも書けます。リテラルは比較演算子の被演算子と同じ規則で注入してから比べるので、`(i64 | f64 | string)` への `| 1 ->` は `i64` の `1` にだけ一致し、2 つ以上の要素になりうるリテラルは `E1041`、どの要素でもないリテラルは `E1003`、`Eq` を持たない要素があれば `E1005` です。リテラルのパターンは値を 1 つしか覆わないので、型テストと並べても網羅にはならず、`_` のアームが要ります（`E1021` の `missing: _`）。`const def` の中では比較演算子と同じ `E1026` がパターンの位置に出ます。インスタンスの本体は要素のインスタンスを呼ぶ通常の関数なので、`pure def` の中で使うと要素のインスタンスの効果まで調べます（要素の `Eq` が純粋でなければ `E1029`）。
匿名共用体は、[Json](#json) の `Encode`・`Decode` の組み込みのインスタンスも持ちます（A26）。

- `Encode`: 要素ごとの `Encode` の制約を要ります。`Encode.encode` は、ペイロードを要素の `Encode.encode` に渡した結果そのものです。要素を示すタグもラッパーも書きません（`(i64 | string)` の `1` は `1`、`"one"` は `"one"`）。誤りも要素のものです。
- `Decode`: 要素ごとの `Decode` の制約に加えて、要素が読む JSON の種類が互いに重ならないことを要ります。種類は要素の型の頭の型構築子だけで決まり、型引数の代入で変わりません: `bool` は boolean、整数・浮動小数点・decimal は number、`string`・`utf8string` は string、配列・リスト・`Vec`・2〜4 要素のタプル・`Set`・`HashSet` は array、`Map`・`HashMap` は object と array の両方、`Decode` を導出したレコードは object です。それ以外で `Decode` のインスタンスを持つ型（`Maybe`、名前付きの union、`Json.Value`、手書きの `Decode` を持つ型）は種類が決まらず、どの要素とも重なります。2 つの要素が同じ種類を読むか、種類が決まらない要素があれば、制約 `Decode<U>` は `E1025`（`anonymous_union_decode_overlap`）で、メッセージが理由を言います（`no Decode instance for (i64 | f64): the members i64 and f64 both read a JSON number, so the JSON value does not select one member; decode Json.Value and match on it, or use a union with named cases`）。既定の要素は選びません。`Decode` のインスタンスがない要素は、重なりより先に、要素を示す `E1005` です。重なりが別の要素の中（`(char | [(i64 | f64)])`）や、匿名共用体と並ぶ要件（`(char * (i64 | f64))`）にあっても同じで、要素の正準順序には依りません（重なりは、同じ解決のほかの要件がすべて満たせたときだけ報告します）。
  - 型変数を持つ要素も、種類が頭の型構築子で決まれば、匿名共用体を書いた位置（総称の関数の本体、導出したインスタンスの文脈）で決まります。要素の型に合うインスタンスが型変数のままの型（`Pair<'a>`）にないとき、要素の制約が満たせないとき、書いた位置で種類が重なるか決まらないとき（`(['a] | Vec<'a>)`、`(Maybe<'a> | i64)`）は、制約を匿名共用体のまま残します（下の「型変数を持つ匿名共用体の制約」）。呼び出しで型変数が決まると、その呼び出しの位置で調べ直し、一部の型引数だけの手書きのインスタンス（`Decode<Pair<i64>>`）は種類が決まらないので `E1025`、インスタンスがなければ `E1005` です。診断は総称の関数の本体や std の中ではなく、型を決めた呼び出しを指します。本体を作る前にも同じ検査を繰り返し、要素を黙って選ぶ本体は作りません。
  - 種類を決めるのは要素の `Decode` のインスタンスだけで、`Encode` が書く種類は調べません。std のインスタンスと、`Encode`・`Decode` の両方を導出した型は、書く種類と読む種類が同じなので、書いた JSON は書いた要素として読み戻されます。`Decode` を導出して `Encode` を手書きしたレコードが object 以外を書くと、その JSON は、その種類を読む別の要素の値になるか、どの要素にも読まれません。
- `Decode.decode` は、`Json.Value` のタグで要素を選び、その要素の `Decode.decode` の結果を匿名共用体の値にします（誤りは要素のものをそのまま返します）。要素が読んだ値は複製せずに移すので、配列の要素も要素の `Decode` 以上には割り当てず、`@no_copy` の関数から呼べます。どの要素の種類でもなければ `Error (Json.Error { kind: ExpectedType "number or string", offset: -1 })` で、名前は要素の種類（`boolean`・`number`・`string`・`array`・`object`。`Map` は `object or array`）を正準順序で ` or ` でつなぎます。`null` を読む要素はないので、`null` は常にこの誤りです。
- 匿名共用体をフィールドやペイロードに持つ型に `deriving (Encode, Decode)` を付けられ、`Dyn.of` で `dyn Encode` に格納できます。種類が重なる匿名共用体のフィールドは、`deriving (Decode)` の位置で同じ `anonymous_union_decode_overlap` です。

型変数を持つ匿名共用体の制約（総称の関数の本体、導出したインスタンスや手書きのインスタンスの文脈）は、要素の制約がすべて満たせ、`Decode` なら要素の JSON の種類が決まって重ならないときだけ、書いた位置で要素ごとの制約に分けます（`Eq<(['a] | string)>` は `Eq<'a>` になり、シグネチャやインスタンスの文脈の `Eq<'a>` が満たします）。そうでなければ（`(['a] | (i64 -> i64))` の `Eq`、`(['a] | bool)` の `Ord`、`(['a] | char)` の `Encode`、上の `Decode` の場合）、制約を匿名共用体のまま残し、ほかの型の、満たすインスタンスがまだない型変数を持つ制約と同じく、型変数が決まる呼び出しの位置（呼び出し元へ伝わる制約の位置）で調べます。呼び出さない総称の関数は、この制約のために拒否されません。タプルは、型変数のない部分が満たせなければ定義の位置で `E1005` なので、ここはタプルと違います。要素の中の匿名共用体が残るときは、外側の匿名共用体も残します（解き直しても同じ結果になるように）。要素どうしは 1 つの解決を共有するので、いくつかの要素が要る同じ要件（`(P1 * [['a]])` と `(P2 * [['a]])` の `Eq<[['a]]>`）は、型変数のない匿名共用体と同じく 1 回だけ解き、インスタンス解決の上限に 1 個と数えます。異なる要件が上限を超えるときも制約は匿名共用体のまま残るので、インスタンスの文脈の `Eq<'a>` はそれを満たしません（`E1027`）。

比較演算子の被演算子への注入は、ほかの注入と同じく値の使用です。非 Copy の変数（`v == s` の `s: string`）は匿名共用体の中へ move され、後で使うと `E1012` です（ほかの型どうしの比較は被演算子を借用するだけです）。この `E1012` の help は、注入できない `ref s` ではなく、`an anonymous union holds its value, so injecting 's' moved it; use 's' before that, or inject a copy (strdup ref s)` です（`utf8string` は `Utf8String.clone ref s`、フィールドは `injecting the field moved it out of 'r'`）。

拡大・絞り込み（A25）と組み込みのインスタンス（A26）: 比較演算子の被演算子は拡大しないので、要素の少ない匿名共用体の値を被演算子にした `v == w` は `E1003` です。隣の型を受け取る被演算子の値になる位置（`v == (if c then w else 0)` のブランチの `w`）も拡大しません。先に検査する被演算子の中の後のブランチは、前のブランチの型へ拡大し（`(if c then v else w) == x` の `w`）、拡大した値へ move されます（上の拡大の段落）。拡大した値と絞った値は、その型の正準順序での要素の位置をタグに持つので、`Eq`・`Ord`・`Hash` はその型で直接作った値と同じ結果です。同じペイロードでも、要素の位置が違う型の値とは `Hash` が違います（`(i64 | string)` の `"s1"` は要素 1、`(f64 | i64 | string)` の `"s1"` は要素 2）。`Display`・`Encode` はペイロードだけを書くので、もとの値と同じ表示・JSON です。総称の関数の引数（`HashSet.insert`・`Map.get` のキー）では拡大しないので、要素の多い匿名共用体のコレクションへは、型注釈のある束縛で拡大してから渡します。

匿名共用体は `Display` を持つので、トップレベルの結果式が匿名共用体なら、その表示を出力します（`Display` を持つ型の値を出力する結果式の規則のとおりです）。

`Default`・`Format`・`Arbitrary` のインスタンスはありません。`E1005`（匿名共用体を持つ型の `deriving` では `E1025`）で、メッセージは `no instance for Default<(i64 | string)>; instances cannot be declared for an anonymous union; match on its members, wrap it in a record, or declare a union with named cases` です。

### アプリケーションのエントリーポイント

`tsuzuri run` サブコマンドおよびネイティブ実行ファイルのビルドでは、**`Main.tz` またはそれを含むディレクトリ** を入力として指定します。
他のファイル内に定義された `main` という名前の関数は単なるモジュールローカルの通常関数とみなされ、エントリーポイントとして自動選択されることはありません（`Main.tz` が先頭で `namespace` を宣言している場合でもエントリーポイントの選定規則は不変です）。
`Main.tz` においては、以下の 2 つのエントリーポイント形式のいずれか一方のみを採用します。

- `main` 関数を `def main :: unit -> i32` または `def main :: Array<string> -> i32` として定義する形式。`main` が返却した `i32` の整数値がプロセスの終了コードとなり、コンソールへの値の表示は行われません。
- トップレベル宣言群の後にトップレベルの `let` 束縛や式を順次記述し、必要に応じて末尾に結果式を配置するスクリプト形式。末尾の結果式の値はコンソールへ自動表示されます（詳細は後述）。 <!-- rule: CLI-002 -->

```text
def main :: Array<string> -> i32 = \args ->
    do! IO.puts ("arguments: " + str args.length)
    0
```

<!-- rule: SYN-008 --> <!-- rule: SYN-009 -->
`Main.tz` 内の `main` 関数をこれら 2 つ以外のシグネチャ（例えば `def main :: i32`、`def main :: IO<unit>`、`def main :: unit -> i64`、引数型が不適合な関数など）で定義した場合は `E2004` エラーとなります。
また、`def` シグネチャを伴わない `fn main` 単独の定義は `E0002` 構文エラーとなります。なお `Array<string>` は `[string]` の別名表記であるため、`def main :: [string] -> i32` と記述しても完全に同等に扱われます。
関数の本体は `\() ->` または `\args ->` のラムダ式で記述します。戻り値型である `i32` にはコンピュテーション式ビルダーが紐付けられていないため、関数本体内の IO 操作である `let!` や `do!` はその場で即座に順次実行されます（[IO と標準入出力](#io-と標準入出力) の直接形式）。

`def main :: Array<string> -> i32` の形式を採用した場合、プロセスの起動時にコマンドラインから渡された引数リストを文字列配列として受け取ることができます。

- 実行プログラム名自身（`argv[0]`）は配列に含まれません。引数が渡されなかった場合は要素数 0 の空配列となります。
- 引数の区切りには半角スペースおよびタブ文字が使用されます。`"arg1 arg2 ... argN"` のようにダブルクォーテーションで囲まれた範囲に含まれる空白文字は区切りとみなされず、空白を含んだ単一の引数としてまとめられます（囲んでいたダブルクォーテーション自身は除去されます）。例えば `app a "b c d" e` として起動された場合、`main` に渡される引数配列は `["a", "b c d", "e"]` となります。引用符の内部が空であれば、空文字列の引数として渡されます（`app a "" b` は `["a", "", "b"]`）。
- POSIX 環境（Linux、macOS）では、シェルなどの起動元プロセスによって事前に分割された引数リストを実行ファイルがそのまま忠実に受け取ります。Windows 環境ではプロセス全体で単一のコマンドライン文字列を受け取るため、実行ファイル自身が C／C++ プログラムの UCRT（Visual Studio 2008 以降の `wmain` の `argv[1..]`）と同一の規則で分割します（W33）。具体的には、先頭のプログラム名は引用符の開閉だけを見て空白・タブまで読み飛ばし（先頭が空白・タブならプログラム名は空で最初の語が第 1 引数になります）、以降の引数では `"` の直前の偶数個（`2n` 個）の `\` は `n` 個の `\` となって引用を開閉し、奇数個（`2n + 1` 個）の `\` は `n` 個の `\` とリテラルの `"` になり（例: `a\"b` は `a"b`）、引用中の連続する `""` はリテラルの `"` 1 文字となって引用を継続し、`"` の直前以外の `\` はそのまま保持されます（例: `"C:\dir\\"` は `C:\dir\` になりますが、`"C:\dir\"` は末尾の `\"` がリテラルの `"` と解釈されて `C:\dir"` になり後続の引数を巻き込むため、バッチファイルの `"%~dp0"` 等を渡す際は `"C:\dir\\"` または末尾の `\` を除いた `"C:\dir"` と記述してください）。`tsuzuri script` や `Process.run` が CRT 規則で引用した引数もそのまま欠損なく往復します。
- 各引数の文字列は UTF-8 から Tsuzuri の内部 `string`（UTF-16）へとデコードされ、不正な UTF-8 バイトシーケンスが含まれていた場合は Unicode 置換文字 `U+FFFD` に自動置換されます。Windows 環境では OS から渡された UTF-16 コマンドラインがそのまま安全に使用されます（なお、不正なバイトシーケンスを置換せずに厳密にエラー検出したい場合は `Env.args ()` を使用してください。エンコーディング違反時に `InvalidEncoding` エラーを返します）。
- `tsuzuri run` サブコマンドから直接実行した場合、子プロセスへの追加引数は渡されないため、`main` には空配列が渡されます。任意の引数を渡してテストしたい場合は、`tsuzuri build` で生成したネイティブバイナリをシェルから直接実行してください。
- `--wasm-host wasi` オプション付きでビルドされた WebAssembly モジュールは、WASI ホストランタイムから提供された引数配列を受け取ります。それ以外の標準 WASM 出力やライブラリ出力モードでは常に空配列が渡されます。

<!-- rule: SYN-004 --> <!-- rule: SYN-001 --> <!-- rule: SYN-002 --> <!-- rule: SYN-005 -->
トップレベルの `let` 束縛や式の区切り記号には、セミコロン `;`、改行文字、またはファイル末尾（EOF）を使用できます。
右辺の式を改行して次行へ継続させたい場合は、`=` の行の先頭より深く字下げして複数文のインデントブロックとして書く（GD51）、二項演算子の直後で改行する、または丸括弧・配列・レコード・波括弧ブロックの内部で記述してください（行頭に `|>`、`>>`、`<<`、`||`、`&&` が配置された行も自動的に前行からの継続として解釈されます。空白区切りの関数適用が改行を跨ぐのは `( ... )` の内部だけです）。
例えば `let x = 40` の次行の行頭に `(x + 2)` や `-x` を記述した場合、前の行の継続ではなく独立した結果式として解釈されてしまうため注意が必要です。
なお、通常の関数内や波括弧ブロック内の `let` 文においては、従来どおりセミコロン `;` による区切りが必須となります（`tzroutine { }` の本体では改行でも区切れます。[tzroutine](#tzroutine) を参照してください）。
トップレベルの変数束縛はエントリーポイント内部のローカルスコープに閉じた値であり、トップレベル関数宣言から直接参照したり、他モジュールへエクスポートしたりすることはできません。各大域式はソースコード上の出現順序に従って順次評価され、末尾に結果式が明示されていない場合は `unit` を返して終了します。
前述の `Point.tz` の例において、`let d = Point.distance p` で終了している `Main.tz` はコンソールに何も出力しませんが、末尾に単独の `d` を書き足せば計算された距離がコンソールに表示されます。
末尾の結果式が `IO<T>` 型である場合は、その IO アクションが 1 回だけ自動実行され、返却された所有値は安全に破棄されます（結果の自動表示は行われません）。
トップレベルの IO 処理（`let!` や `do!`）の後に通常の結果式を配置した場合は、先行する IO 束縛や最初の `let!`・`do!` より前に置かれた `while`・`for`・`if` 文がその場で順次直接実行され（直接形式）、最終的な式の評価値がコンソール出力結果となります。
結果式の型が数値型、`bool`、`unit`、`string`、`utf8string`、`char`、`utf8char` のいずれかである場合は、ネイティブのホストラッパーがその値をコンソールへ自動出力します。`string` は UTF-8 に変換され、`utf8string` はそのままバイト列として、途中に埋め込まれた NUL 文字も含めて安全に出力されます（`string` 内に孤立サロゲートが含まれている場合はトラップを発生させ、文字を暗黙のうちに勝手に置換することはありません。安全に置換して出力したい場合は明示的に `String.to_well_formed ref text` を使用してください）。両文字型も UTF-8 文字および改行コードとして出力され、`char` の孤立サロゲートは同様にトラップします。
上記以外の型については、`Display` インスタンスが実装されていればその文字列表現を出力し、インスタンスが存在しない場合は表示を行わずに静かに値を破棄して終了します（`E2004` エラーとはなりません）。トップレベルの結果式の自動表示は C の stdio バッファを介さず標準出力（fd 1）へ直接書き込み、値と末尾の改行を書き終える前に書き込みが `0` 以下を返した場合（Windows の GUI サブシステム等で標準出力ハンドルが無い場合、閉じたファイルディスクリプタへの `EBADF`、読み取り専用やディスク満杯、POSIX で `SIGPIPE` が無視されているときの `EPIPE` など）は、トラップせずに書き込みを打ち切って終了コード `1` を返します（W32。POSIX の既定の `SIGPIPE` 設定下でリーダ側が閉じたパイプへ書き込んだ場合は従来どおり `SIGPIPE` シグナルで終了します。GUI アプリケーションでは `def main` を使用してください）。`extern` の C 関数が `printf` 等の stdio バッファへ書き込んで `fflush` していない出力がある場合、自動表示の後に出力されるため C 側で明示的に `fflush` してください。

トップレベルの結果式が `IO<i32>` 型である場合は、アクションが返却した `i32` の整数値を破棄することなく、プロセスの終了コードとして直接返します（なお、POSIX 環境で親プロセスから観測可能な終了ステータスは下位 8-bit となります）。
`IO<unit>` や `i32` 以外の型を返す `IO<T>` は常に正常終了コード 0 を返します。`tsuzuri run` は非ゼロの終了コードを検知した場合に `E2005` 診断を報告します（詳細は [終了コード](#終了コード) 参照）。

トップレベルのスクリプト実行コードと `def main` 関数を同一ファイル内で併用することや、`Main.tz` 以外のモジュールでトップレベル実行コードを記述することは禁止されています（`E2004`）。
なお、静的検証を行う `check` サブコマンドやライブラリ出力モードにおいては、`.tz`、`.tt`、`.tc` のいずれのファイルも自由に入力に指定でき、`Main.tz` の存在は必須ではありません。`Tsuzuri.toml` があり `Main.tz` がないライブラリのディレクトリも、`check`・`audit`・`fix`・`watch check`（`--target` を含む）が入口なし（`AnalysisKind::Tests`）で読み込み、全モジュールと依存を検査します（`build`・`run` と、マニフェストも `Main.tz` もないディレクトリは従来どおり `E2001` です。GA37）。
ライブラリ出力や WASM モジュール出力においては、ホスト環境から `export def` された関数が明示的に呼び出されることで実行が開始され、トップレベルのエントリーコードが自動実行されることはありません。
`def main` または `IO<T>` のトップレベルエントリーポイントが存在する場合、バイナリ内に `tsuzuri_main() -> i32` というエクスポート関数が自動追加され、ホスト側からの明示的な呼び出しによってエントリーコードを実行可能です（戻り値は `def main` や `IO<i32>` の終了コード、その他の場合は 0 となります。WASM 出力もこのエントリーポイントのみでビルド可能です）。

## IO と標準入出力

`IO<T>` は、外部世界に対する副作用を伴う入出力処理を表現するためのオペークな遅延アクション型です。`IO.pure`、`IO.bind`、`IO.map` をはじめとする標準的な操作を提供し、通常の `.tc` コンピュテーション式ビルダーを通じて直感的に合成できます。アクションを合成、生成、または破棄するだけの段階では、実際の I/O 処理は一切実行されません。
内部的には所有権を持つ通常の `unit -> T` クロージャ関数値として表現されています。内部表現や低水準の組み込み関数は標準ライブラリの IO モジュールからのみ参照可能であり、ユーザーコードに対して生のアクションを実行する `IO.run` のような関数が公開されることはありません。
既存の `Debug` 出力や `extern` 関数の副作用は言語互換性のために維持されています。`IO` 型は標準入出力および標準 OS API（[OS API](#os-api) 参照）を安全に取り扱うための言語境界であり、プログラム全体の数学的純粋性を保証する完全なエフェクトシステム（effect system）ではありません。
個別の関数に副作用がないことを表明・検査する場合は[純粋関数](#純粋関数pure-def)を使います。

```text
IO {
    do! IO.print "Name: "
    let! line = IO.gets ()
    do! IO.puts (Maybe.or "world" line)
}
```

`IO.gets : unit -> IO<Maybe<string>>` は標準入力（stdin）からの 1 行読み込みを担当し、`IO.print` および `IO.puts` は標準出力（stdout、改行なし／末尾 LF 付き）、`IO.eprint` および `IO.eputs` は標準エラー出力（stderr、改行なし／末尾 LF 付き）への出力を担当します。これら 5 つの操作にはそれぞれ失敗を値で返す `try_` 版（`IO.try_gets`、`IO.try_print`、`IO.try_puts`、`IO.try_eprint`、`IO.try_eputs`）があります。
以前の名前（E17 の `readln`・`write`・`writeln`・`write_err`・`write_errln` と `try_` 版、および E17 以前の `read_line`・`write_line`・`write_error`・`write_error_line` と `try_` 版の計 18 個）は `E1040`（kind `renamed_io_function`）となり、`tsuzuri fix` が関数名だけを今の名前へ 1 ラウンドで確実に書き換えます（E17・KS06。[診断](#診断)の `E1040`）。
出力関数のシグネチャは `(Display<'a>, Capture<'a>) => 'a -> IO<unit>` であり、実際の文字列表現の生成処理もアクションの実行時に初めて評価されます。`try_` プレフィックスを持つ各 API は、実行結果を `Result<..., IO.Error>` 型で安全に返却します。
エラー型 `IO.Error` のバリアントには `ReadFailed`、`WriteFailed`、`InvalidEncoding`、`Unavailable` が用意されています（通常版の API はこれらのエラー発生時に安全にトラップします）。標準ハンドルを持たずに起動されたプロセス（Windows の GUI サブシステムの実行ファイルを Explorer や `Start-Process` から起動したとき、または POSIX で標準ファイルディスクリプタ 0〜2 が閉じているとき）では、`try_` 版の API は `IO.Unavailable` を返し、`try_` の付かない API はトラップします（Windows では終了コード `0xC000001D`。Windows で標準エラーのハンドルが無いときは、`--trap-info` の報告と `Debug.print`・`Debug.trace` は `OutputDebugStringW` へ送られます）。標準入力の終端（EOF）に達した場合は `None` を返し、空行を読み込んだ場合は `Some ""` を返し、末尾に改行のない最終行を読み込んだ場合も `Some` として安全に返します。
入力データからは LF および CRLF 改行が自動的に除去され、UTF-8 から内部の `string`（UTF-16）へと厳密にデコードされます。出力は常に UTF-8 バイト列として書き出され、行出力版の API（`puts`、`eputs` とそれらの `try_` 版）のみ末尾に LF 改行を付加します。孤立サロゲートを含む文字列の出力はエラーとなり、途中に NUL 文字を含む文字列データも欠落することなく完全に保持されます。
ネイティブ環境では標準 C ライブラリ（stdio）のバッファリングと逐次処理を活用し、出力操作ごとに出力バッファを確実にフラッシュ（flush）します。書き込みの途中で I/O エラーが発生した場合であっても、すでに出力されたデータが取り消されることはありません。なお、システムメモリ枯渇、ABI 違反、OS レベルの致命的シグナルは回復可能な `Result` の対象外であり、直ちにトラップまたはプロセス停止となります。したがって、`IO.*` の書き込み（`IO.try_puts` などの `try_` 系を含む）は、POSIX で `SIGPIPE` が既定の設定のままのとき、読み手が閉じたパイプへ書き込むと `IO.WriteFailed` を返さずに `SIGPIPE` でプロセスを終了します。壊れたパイプから `Result.Error`（`EPIPE`）として回復したい場合は、`File.write_slice (File.stdout ())` など `File` の書き込み API を使用してください。

コンピュテーション式構文において、`let!`、`do!`、`return`、`return!`、`match!`、条件分岐、配列に対する `for`、`while`、ならびに `and!` は既存のビルダー展開規則に従って安全に展開されます（`and!` による複数アクションの結合は左から右へと順次逐次実行されます）。
`IO` 型の値も通常の `Capture`、`Copy`、および借用追跡の規則に完全に従い、継続の境界を越えて外側の可変状態や排他借用を持ち出したりすることはできません。
ドライバーの `run` サブコマンドは標準入力・標準出力を透過的に継承し、通常モードにおける標準エラー出力もリアルタイムで転送します（JSON 診断モードの場合にのみ標準エラー出力をプロセス終了まで内部保持します）。

戻り値の型が判明しており、かつその型にコンピュテーション式ビルダーが関連付けられていない関数本体（例えば `def main :: unit -> i32` の本体の `i32` など）では、IO の `let!` や `do!` 構文をその場で直ちに順次実行する直接形式（direct style）が適用されます。また、`Maybe` や `Result` など `IO` 以外のビルダーの型を返す関数でも、値位置ではない制御文（ループ本体など）の中に書いた `do! IO...` はその場で直接実行されます（GD38 D2 / D-75）。
`try` ブロックの本体、例外ハンドラ、`finally` 節の内部、および IO 束縛の直後に通常の結果式を配置したトップレベルコードにおいても同様の直接実行が行われます（直接実行が許可されているのは IO 関連の束縛のみです）。
なお、`do! a |> f` という記述は、まず `a` を束縛・実行した後にその結果値を関数 `f` へとパイプ渡しする構文として解釈されます（例: `do! IO.puts "x" |> ignore`）。

```text
def main :: unit -> i32 = \() ->
    do! IO.puts "hello"
    0
```

このプログラムは `hello` を出力し、終了コード 0 で終わります。

WASM は到達する操作だけを `tsuzuri_io.read_line(ptr) -> i32`／`tsuzuri_io.write(i32, ptr, i64) -> i32` として import し、未提供時に無視しません。
read_line は改行を除いた所有 UTF-8 bytes の descriptor（offset0 pointer、offset8 i64 length、size16）を全経路で設定し、0=行／1=EOF／2=失敗を返します。
所有バッファは `tsuzuri_alloc` で確保し、空行・EOF・失敗は NULL／0 にできます。状態・長さ・NULL・範囲を受領時に検査し、UTF-8 検査は通常の from_bytes で行います。
write は fd1／fd2 と借用 UTF-8 bytes を受け、0=全量書き込み・flush 成功、非0=失敗です。ホストは変更・解放・非同期保持をせず、行出力版（`puts`・`eputs` とそれらの `try_` 版）が付けた LF を重複追加しません。
`--wasm-host` を指定しないモジュールは、`tsuzuri_io.read_line` を import するとき（またはホスト ABI・OS API・`--wasm-feature net`・`--allocator counting` など他に公開アロケータを必要とするとき）に限り `tsuzuri_alloc`・`tsuzuri_free` を export します（PM26）。`tsuzuri_io.write` だけを import する書き出し専用モジュール（引数を受け取るもの、JSPI で spawn するものを含む）は `memory` のみを export し、`tsuzuri_alloc`・`tsuzuri_free` を export しません（ホストは `memory` から借用 UTF-8 バイト列を読むだけです）。`--wasm-host wasi` の export と IR／`--emit object` の weak 定義は変わりません。
IO を使わないプログラムの import 要件は変えません。既定の WASM 出力に WASI は要りません。`--wasm-host wasi` を指定したときだけ、標準入出力と OS API を WASI preview1 の import に下げます（[WASM と Windows](#wasm-と-windows)）。非同期イベントループは追加しません。
API と詳しい利用例は [IO リファレンス](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/stdlib/sys/io.md)にあります。

### OS API

<!-- rule: TSK-023 --> <!-- rule: TSK-025 -->

標準の OS API は std の `File`・`Dir`・`Path`・`Env`・`Time`・`Random`・`Os`・`Process` です。インポートや設定は不要で、他の std と同じく `File.reads` のように修飾して呼びます。
OS のリソースにアクセスする操作は、すべて遅延評価される `IO<Result<T, Os.Error>>` アクションとして表現されます。アクションを生成・合成・破棄するだけの段階では OS のシステムコールは発行されず、実際にアクションが実行された回数だけ OS API が呼び出されます。
`Path` モジュールのパス文字列操作関数および `Random.Pcg`・`Random.Pcg64`（シードを明示する生成器と分布）は純粋計算であり、`IO` を返しません。またシステム時刻や OS 提供の暗号論的乱数も `IO` アクションの内部でのみ読み取ることが可能なため、グローバルな乱数シードや暗黙の隠蔽された乱数源は存在しません。
OS の呼び出しは、`IO` アクションを実行したとき（エントリーポイントの IO と、tzroutine の本体の `let!`・`do!`）にだけ行われます（任意の場所でアクションを実行する `IO.run` は提供されません）。OS API を使用しないプログラムにおいては、生成される LLVM IR、ランタイムコード、およびリンク構成に何ら不要なオーバーヘッドは生じません。

| モジュール | 主な提供機能 |
|---|---|
| `File` | `read_all`／`reads`／`write_all`／`writes`／`append`／`rm`、`stat`／`lstat`、ハンドル操作の `open`／`read`／`write`／`read_into`／`write_slice`／`flush`／`close`／`with_open`、標準ストリームの `stdin`／`stdout`／`stderr` |
| `Dir` | `ls`／`make`／`rm`／`walk` |
| `Path` | `join`／`up`／`base`／`ext`（スラッシュ `/` 区切りの純粋なパス文字列操作） |
| `Env` | `args ()`／`var name`／`cwd ()`／`os ()`／`exe ()` |
| `Time` | `mono ()`／`unix ()`／`msleep count` |
| `Random` | OS 提供乱数の `bytes count`／`next_u64 ()`／`pcg64_from_os ()`、決定論的かつ純粋な `pcg`／`pcg_next_u32`／`pcg_next_u64`、64 bit の生成器 `pcg64`／`pcg64_from_seed`／`seed_sequence`／`seed_sequence_spawn`／`pcg64_next_u64`／`pcg64_next_f64`／`pcg64_next_i64_range` と 15 の分布 `pcg64_*` |
| `Process` | `run program args input`（シェルを介さない子プロセスの安全な起動と同期実行） |
| `Os` | `Error`／`ErrorKind`、エラーメッセージ変換 `message`、UTF-8 相互変換 `encode`／`decode` |

```text
def main :: unit -> i32 = \() ->
    let! written = File.writes "note.txt" "hello\n"
    let! text = File.reads "note.txt"
    let! missing = File.reads "missing.txt"
    do! IO.print (Result.get text)
    do! IO.puts (match missing with
        | Result.Ok _ -> "found"
        | Result.Error error -> Os.message (ref error))
    match written with
    | Result.Ok _ -> 0
    | Result.Error _ -> 1
```

上記のプログラムを実行すると、標準出力に `hello` と `not found (os error 2)` が出力され、正常終了ステータス 0 でプロセスが終了します。

リソース制限として、パス文字列およびファイル名自体の長さ上限は下位の OS に依存します（OS が `ENAMETOOLONG` を返した場合は `InvalidInput` エラーとなります）。ファイル全体の読み込みや `Dir.ls` においてファイル件数やデータサイズに対する人為的な上限は設けられておらず、メモリ不足時は安全にトラップします。`Random.bytes` および `File.read` による 1 回の読み取りサイズは最大 $2^{30}$ バイト（1 GiB）、`Process.run` が収集する標準出力・標準エラー出力の合計サイズも最大 $2^{30}$ バイトまでに制限されています。ネイティブのランタイムは、ファイル全体の読み書きとハンドルへの書き込みを、1 回の `read`・`write`（Windows は `ReadFile`・`WriteFile`）あたり最大 1 GiB（$2^{30}$ バイト）に分けて繰り返します（macOS の `read(2)`・`write(2)` は `INT_MAX` を超えるリクエストを拒むため）。そのため 1 GiB を超える書き込みは複数回のシステムコールになり、同じファイルへ同時に追記するほかの書き込みや、同じハンドルへほかの tzroutine が同時に行う書き込みが、間に入ることがあります。

#### Os.Error と文字コード

OS 操作の失敗は、言語のトラップや例外ではなく、`Result.Error` でラップされた `Os.Error { kind: Os.ErrorKind, code: i32 }` 構造体として安全に返却されます。エラー種別 `kind` には `NotFound`、`PermissionDenied`、`AlreadyExists`、`InvalidInput`、`InvalidEncoding`、`Interrupted`、`Other` が用意されています。
`code` には OS ネイティブの `errno` 番号（`--wasm-host wasi` 環境では WASI の errno）が格納され、Tsuzuri 内部のバリデーションによって検出されたエラーの場合は `0` となります。`Os.message (ref error)` は `not found (os error 2)` のような可読形式の文字列を返し、`code` が 0 の場合はエラー種別名のみを出力します。
OS の `errno` と Tsuzuri の `ErrorKind` の対応関係は以下のとおりです。

| OS の `errno` | 対応する `Os.ErrorKind` |
|---|---|
| `ENOENT`、`ENOTDIR` | `NotFound` |
| `EACCES`、`EPERM`、`EROFS` | `PermissionDenied` |
| `EEXIST` | `AlreadyExists` |
| `EINVAL`、`ENAMETOOLONG`、`EISDIR` | `InvalidInput` |
| `EILSEQ` | `InvalidEncoding` |
| 上記以外（`ENOTEMPTY`、`ELOOP`、`ENOSPC`、`EIO` など） | `Other` |

シグナル割り込み `EINTR` はランタイム内部で自動的に再試行されるため、現在の API が `Interrupted` を呼び出し元へ直接返すことはありません。なお、`ErrorKind` に新しい case を追加するとユーザーコードの網羅的 `match` 式を破損させる可能性があるため、バリアントの追加は互換性を破壊する重大な変更として扱われます。

パス名、ファイル名、環境変数名、およびファイル本文のテキストは、すべて Tsuzuri の `string`（UTF-16）として取り扱われます。OS との境界において UTF-8 バイト列へと相互変換され、OS から返却されたバイト列は UTF-8 として厳密にデコードされます。`Os.encode (ref text)` および `Os.decode bytes` は、この境界で行われる文字変換処理を純粋関数として公開したものです。

- 孤立サロゲートを含む `string` を渡した場合、OS システムコールを発行する前に `InvalidEncoding`（code 0）エラーとして即座に失敗し、ファイル生成等は行われません。また、パス名、ファイル名、環境変数名、および `Process.run` の引数文字列の内部に NUL 文字（`\0`）が含まれていた場合は `InvalidInput`（code 0）エラーとなります。
- OS から返却された名前、値、または本文データが正当な UTF-8 でなかった場合、API 呼び出し全体が `InvalidEncoding` エラーとして失敗します。置換文字への暗黙の置き換えや、読み取れた部分のみを中途半端に返却することはありません（なお、バイナリをそのまま読み出す `File.read_all` は UTF-8 デコードを行いません）。
- 自動的な Unicode 正規化処理は行われません。ファイルシステムが名前を特定の正規形へ変換する場合は、その結果文字列をそのまま受け取って返却します。生のバイト列をそのまま保持するパス型は提供していません。
- `File.reads` はファイル先頭の BOM（バイト順マーク）を除去せずそのまま保持します。

#### ファイルとディレクトリ

`File.read_all` および `reads` はファイル全体を一括して読み取ります。通常のファイルは大きさちょうどのバッファ 1 つへ直接読み込み、一時バッファへの複写を行いません。さらに `File.reads` は内容がすべて ASCII でヒープ文字列となる長さの場合、読み込んだバッファを複写せずに文字列の所有バッファとして直接引き継ぐため、ピークメモリはファイル内容 1 つ分になります（読み込み中のサイズ変動・sysfs などの特殊ファイル・WASI の伸長読み込みで確保量が実長を上回る場合は、その 1 回分の確保バッファのまま引き継ぎます）。`write_all` および `writes` はファイルを新規作成または切り詰めて全体を書き込み、`append` は新規作成または末尾への追記書き込みを行います（なお `write_all`／`writes` はファイルを切り詰めてから書き込むため原子的ではなく、書き込み途中でクラッシュした場合はファイル内容が不完全となる点に留意してください）。
`File.rm` はファイルまたはシンボリックリンク自身を削除します。`File.stat path` は `File.Metadata { kind, size, modified_ns }` を返します。`kind` は `Regular`（通常ファイル）、`Directory`（ディレクトリ）、`Symlink`（シンボリックリンク）、`Other` のいずれかであり、`modified_ns` は 1970-01-01 UTC からの経過ナノ秒を返します（`i64` の表現範囲を超える時刻は上限値へ丸められます。なお `Symlink` は後述の `lstat` からのみ返却されます）。
`Dir.ls` は、ディレクトリ内のファイルおよびディレクトリ名を UTF-8 バイト順にソートして返却します（カレントディレクトリ `.` および親ディレクトリ `..` は除外されます）。UTF-8 バイト順は Unicode スカラー値の昇順に一致し、`string` の比較（UTF-16 コード単位順）とはサロゲートペア等の補助平面文字において順序が異なります。ロケール設定や大文字小文字の差異に依存しないため、例えば `Z.txt` は小文字の `a` よりも常に前方に配置されます。OS から返却された生の順序をそのまま返さないため、ファイルシステムや OS の差異によらず完全に決定論的な結果が得られます。
`Dir.make` は単一のディレクトリを作成し（親ディレクトリの自動作成は行いません）、`Dir.rm` は空のディレクトリのみを削除します。
`Dir.walk` は指定ディレクトリ配下のすべてのファイルおよびディレクトリを、そのディレクトリからの相対パス（`/` 区切り）として再帰的に走査して返します。各ディレクトリエントリの直後にその内部に含まれるファイル群が続き、同一ディレクトリ内は `Dir.ls` と同一の順序で整列されます（例: `["Z.txt", "a", "a/x.txt", "b.txt"]`）。走査の途中で I/O エラーが発生した場合は、そのエラーが即座に返却されます。

`Path` モジュールは純粋な文字列操作のみを担当し、OS のシステムコールを発行することはありません。

| 関数 | 実行結果の例 |
|---|---|
| `Path.join (ref a) (ref b)` | `"a"` と `"b"` は `"a/b"`、`"a/"` と `"b"` は `"a/b"`、`""` と `"b"` は `"b"`、`"a"` と `"/etc"` は `"a//etc"`（絶対パスであっても第 1 引数を置換せず、常に安全に連結） |
| `Path.up (ref path)` | `"a/b/c"` は `Some "a/b"`、`"/a"` は `Some "/"`、`"a/b/"` は `Some "a"`、`"a"`・`"/"`・`""` は `None` |
| `Path.base (ref path)` | `"a/b.txt"` は `Some "b.txt"`、`""`・`"/"`・`"."`・`".."`・`"a/.."` は `None` |
| `Path.ext (ref path)` | `"a.tar.gz"` は `Some "gz"`、`".bashrc"` は `None`、`"a."` は `Some ""` |

Tsuzuri はパス文字列の正規化やシンボリックリンクの完全解決を自律的には行いません。相対パスの基点や `..` の解釈は下位の OS に完全に委ねられ、`Path.join` も単なる文字列連結であるため、ディレクトリトラバーサル攻撃に対するセキュリティサンドボックスとしては機能しません（アクセス制御やバリデーションの代替手段として使用しないでください）。
通常の読み書き処理や `File.stat` はシンボリックリンクを追跡して実体を参照します。`File.rm` はリンク先の実体を残してリンク自身のみを削除し、`File.lstat` はリンクを追跡せずにリンクファイル自身のメタデータを返し、`Dir.ls` はリンク名を一覧の 1 要素として返します。`Dir.walk` はシンボリックリンクを列挙対象に含めますがリンク先のディレクトリ内部へ再帰走査することはしないため、シンボリックリンクの循環参照によって無限ループに陥る心配はありません。
なお、ファイルの存在確認を行う単独の API（`exists` など）は意図的に提供していません。存在確認と実際のアクセスまでのわずかな時間差でファイル状態が変化し得る競合状態（TOCTOU）を防ぐため、目的の操作そのものを直接実行し、返却された `Result` に基づいて分岐処理を行ってください。

#### File.Handle

大容量ファイルの部分的な読み書きやストリーミング処理を行う場合は、`File.open path mode` によって `File.Handle` を取得します。オープンモード `mode` には以下の 4 種類が用意されています:
- `File.Read`: 既存ファイルを読み取り専用で開く
- `File.Write`: ファイルを新規作成または既存内容を切り詰めて書き込み用に開く
- `File.Append`: ファイルを新規作成または末尾追記用に開く
- `File.CreateNew`: 対象ファイルが存在しない場合に限り新規作成して開く

`File.read handle count` は最大 `count` バイト（0 以上 $2^{30}$ 以下）を読み取り、空配列が返却された場合はファイルの終端（EOF）を意味します（指定した `count` より短い配列が返された場合であっても、直ちに EOF を意味するわけではありません）。`File.write handle bytes` は指定されたバイト列の全量を書き込み、`File.flush handle` はハンドルの妥当性を検証します（Tsuzuri ランタイムは独自バッファリングを行わないため、`write` 完了時点でデータはすでに OS カーネルへ引き渡されています）。なお、`Read` モードで開いたハンドルに対する書き込みや、書き込み専用ハンドルからの読み取り操作は `InvalidInput` エラーとなります。

呼び出し元のバッファを再利用してヒープ確保および中間コピーなしで読み書きする場合は、`File.read_into :: own Handle -> ref mut [ubyte..] -> Result<i64, Os.Error>` および `File.write_slice :: own Handle -> ref [ubyte] -> Result<unit, Os.Error>` を使用します（E27）。
- `File.read_into handle buffer` は `buffer` の領域へ OS の `read`／`ReadFile`／WASI `fd_read` で直接書き込み、読み取ったバイト数（`0` は EOF、`1 ..= buffer.length`）を `Ok n` で返します。`buffer.length == 0` または $2^{30}$ 超過は `InvalidInput`（code 0）です。排他借用 `ref mut [ubyte..]` は再利用可能な `IO` クロージャへ捕捉できない（`E1005`）ため、同期呼び出しとして借用寿命を呼び出し区間内に完結させ、`@no_alloc` 関数内でも安全に利用できます（`pure def` からは拒否されます）。
- `File.write_slice handle slice` は借用スライス `slice` の全バイトをコピーなしで書き切ります（`EINTR` は自動再試行、`slice.length == 0` は有効な書き込み可能ハンドルで `Ok ()`）。

プロセスの標準入力・標準出力・標準エラー出力をクロスプラットフォームなバイナリストリームハンドルとして取得するには、`File.stdin ()`・`File.stdout ()`・`File.stderr ()`（`unit -> File.Handle`）を使用します。
- 5 ホスト（macOS・Linux・Windows x64/Arm64）および `--wasm-host wasi` のすべてでバイナリ無変換で動作します（Windows では Win32 の `GetStdHandle` と `ReadFile`／`WriteFile` を直接呼び出すため、CRT のテキストモード変換による `\r\n` 変換や `0x1A` Ctrl-Z での EOF 打ち切りは発生しません）。
- 標準ストリームハンドルはプロセス共有資源であるため、`File.close` に渡された場合は OS のディスクリプタ・ハンドルを閉じずに `InvalidInput`（code 0）を返します。標準ハンドルが不在（Windows GUI サブシステムや POSIX で fd 0〜2 が閉じている場合）のときは読み書き時に `Os.Error` を返します。
- 権限監査（`tsuzuri audit`／`[capabilities]`）では、`File.stdin`／`stdout`／`stderr` は `stdio` 権限に分類され、`File.read_into`／`write_slice` はオペークハンドル `File.Handle` の取得元（`File.open` なら `fs`、標準ストリームなら `stdio`）の権限に従うため、`fs` 権限を持たない CLI フィルタでも `stdio` 権限のみでバイナリ標準入出力を行えます。

```text
def main :: unit -> i32 = \() ->
    let! outcome = File.with_open "data.txt" File.Write (\handle -> File.write handle [104, 105])
    let! text = File.reads "data.txt"
    do! IO.puts (match (outcome, text) with
        | (Result.Ok (Result.Ok _), Result.Ok content) -> content
        | _ -> "failed")
    0
```

`File.with_open path mode body` は、ファイルを安全に開いて `body handle` コールバックを実行し、`body` 内部でエラーが発生した場合や早期リターンした場合であっても、確実にファイルをクローズしてから `Result<'a, Os.Error>` を返却します。戻り値は `body` の実行結果であり、クローズ処理自体の失敗のみが外側の `Error` となります（上記サンプルの `outcome` は `Result<Result<unit, Os.Error>, Os.Error>` 型となります）。
`File.close` は、操作の成否にかかわらず指定されたハンドルを確実に無効化します。クローズ済みのハンドルに対する再アクセスや二重クローズは `InvalidInput` エラーとして安全に検知され、未定義動作や別のファイルディスクリプタへの誤アクセスを引き起こすことはありません。クローズし忘れたハンドルは、プロセス終了時に OS によって安全に解放されます。
別の tzroutine が読み書きを実行中のハンドルに対して `File.close` を呼び出した場合（使用途中のクローズ、G79・G82・G97）、`File.close` はハンドルを即座に無効化し、実行中の読み書きは開始時点のファイルに対して完了します。無効化の後に開始した操作は `InvalidInput` を返します。OS のファイルディスクリプタ（Windows ではファイルハンドル）は実行中の最後の操作が終了するまで閉じられず、それまで番号が再利用されないため、並行してオープンされた別のファイルへ読み書きが到達することはありません。通常ファイル（POSIX はオープン時の `fstat` が `S_ISREG`、Windows は `GetFileType` が `FILE_TYPE_DISK` と判定したもの）の `File.close` は、実行中の読み書きの終了を待ってからディスクリプタを閉じ、OS のクローズの結果を返します。`File.close` が戻った時点でディスクリプタは閉じているので、直後に同じファイルを排他的に開く操作などが、閉じ残りのディスクリプタで失敗することはありません。ただし、OS が通常ファイルに分類する特殊ファイル（Linux の `/proc/kmsg` や tracefs の `trace_pipe` など）や応答しないネットワーク共有・FUSE 上のファイルで実行中の読み書きが終了しない場合、別スレッドまたは別 tzroutine からの `File.close` もその読み書きが終了するまで待機し続け、戻りません（G97）。また、そのファイルを送信中の `Net.send_file` は、呼び出しの間、ファイルへの独自の参照（Windows は `ReOpenFile` で開いた別のハンドル、POSIX は複製したディスクリプタ）を保持し、`File.close` はその送信の終了を待ちません。送信が終わるまで、Windows の排他オープンは共有違反で失敗します。待機中の tzroutine は P を手放すので、P が 1 個でも実行中の読み書きは進行します。通常ファイル以外（パイプ、FIFO、端末、デバイス）は、読み取りが終了しない場合があるため、`File.close` は待たずに `Result.Ok` を返し、ディスクリプタは実行中の最後の操作が終了した時点で閉じられます。この場合に限り、OS のクローズのエラーは報告先が存在しないため破棄されます。`File.close` は実行中の読み取り（パイプなどのブロックする読み取りを含む）を中断しません。
`File.Handle` は内部に `i64` の整数値を保持するオペークな Copy 値であり（ユーザーコードによる手動構築や内部フィールドへの直接アクセスは `E1022`）、ランタイム内部の世代管理テーブルのエントリを安全に参照します。同一ファイルを複数回オープンすることも可能であり、各ハンドルは完全に独立して管理されます。
なお、`File.Handle` は `Drop` 型ではありません。標準ライブラリの型は言語規則上勝手に `Drop` を実装できず（`E1016`）、また `Drop` を実装した値は `let!` より後ろの継続クロージャへ捕捉できないという仕様制約（`E1005`）が存在するため、IO アクションの連鎖の内部では自動クローズを保証できないためです。ハンドルの解放には、明示的な `close` または前述の `with_open` を使用してください。

#### 環境・時刻・乱数・プロセス

- `Env.args ()` は、実行プログラム名（`argv[0]`）を除いたコマンドライン引数の配列を返します。ライブラリ出力、`tsuzuri test` ランナー、および `tsuzuri run`（追加引数を渡さない）の実行環境では空配列となります。`tsuzuri build` でコンパイルした実行バイナリで使用します。
  `def main :: Array<string> -> i32` の引数受け渡し（[エントリーポイント](#アプリケーションのエントリーポイント) 参照）とは異なり、引数文字列が正当な UTF-8 でない場合でも置換を行わず、`InvalidEncoding` エラーを返します。
- `Env.var name` は指定された環境変数の値を取得し、未設定の場合は `Ok None` を返します。変数名が空、等号記号 `=` を含む、あるいは NUL 文字を含む場合は `InvalidInput`、変数値が UTF-8 でない場合は `InvalidEncoding` エラーとなります。`Env.cwd ()` は OS から報告された現在のカレントワーキングディレクトリを返します。`Env.os ()` はホスト OS のバージョン文字列（macOS は `sysctlbyname("kern.osproductversion")`、Linux は `uname` のカーネル release、Windows は `RtlGetVersion` の `major.minor.build`）を返します。`Env.exe ()` は、実行中のプロセスの実行ファイルの絶対パスを、アクションを実行した時点で OS に問い合わせて返します（M15。権限は `env`）。macOS は `_NSGetExecutablePath` の結果を `realpath` で正規化したパス、Linux は `/proc/self/exe` の指す正規化済みのパス（実行中にファイルを削除すると末尾に ` (deleted)` が付きます）、Windows は `GetModuleFileNameW` が報告するパス（正規化しません）です。OS が返したパスが UTF-8（Windows は UTF-16）として不正な場合は `InvalidEncoding` で、置換はしません。Finder・Dock・`open` から起動したアプリケーションの作業ディレクトリは `/` なので、バンドル内の資源はこのパスからの相対で探します（隔離属性の付いたバンドルを Finder から開くと、OS が読み取り専用の別の場所へ移して起動し、その場所のパスが返ります）。`tsuzuri run`・`tsuzuri test` では、コンパイラが作った一時的な実行ファイルのパスが返ります。
- `Time.mono ()` は単調増加するシステム時計のナノ秒を返します。起点は未規定であるため、2 点間の時間差分を計算する用途にのみ使用します。`Time.unix ()` は 1970-01-01 UTC からの経過ナノ秒を返し、`i64` に収まらない場合は `Other` エラーとなります。`Time.msleep count` は指定されたミリ秒数だけ現在のスレッドをスリープさせます（負数は `InvalidInput`、0 は OS コールを行わずに `Ok ()` を即座に返します）。tzroutine の中では、スレッドを止めずにその tzroutine だけを待たせます（TZ05）。タイマーは[タイマー](#タイマー)を見てください。
- `Random.bytes count`（0 以上 $2^{30}$ 以下、範囲外は `InvalidInput`）および `Random.next_u64 ()`（8 バイトを little-endian で読み出した `i64u`）は、OS カーネルが提供する暗号論的乱数を取得します。
- `Random.pcg seed sequence` は、PCG-XSH-RR 64/32 アルゴリズムに基づく純粋な乱数生成器 `Random.Pcg` を構築します。生成器は不変な値であり、`Random.pcg_next_u32` は `(i32u * Random.Pcg)` のタプルを、`Random.pcg_next_u64` は 2 回の出力を結合して `(i64u * Random.Pcg)` を返します。
  同一のシード値およびストリームシーケンスからは、ネイティブ環境でも WASM 環境でも完全に同一の乱数列が決定論的に得られ、外部インポートも不要です。`Random.Pcg` はオペーク型として保護されており、コンストラクタ内でストリームから奇数のインクリメント値を自動合成するため、利用者が誤って偶数の不適切なインクリメントを指定してしまう事故を防ぎます。
- `Random.pcg64 seed` は、PCG-XSL-RR 128/64（状態 128 bit、1 回の出力 64 bit、周期 $2^{128}$）の純粋な乱数生成器 `Random.Pcg64` を作ります（NC10）。生成器はオペークな値で、進める関数はどれも `own Pcg64` を最後の引数に取り、結果と次に使う生成器の組を返します。暗黙の乱数源やグローバルなシードはありません。
  `Random.pcg64_next_u64` は `(i64u * Pcg64)`、`Random.pcg64_next_f64` は 1 回の出力の上位 53 bit に $2^{-53}$ を掛けた `[0.0, 1.0)` の `f64`、`Random.pcg64_next_i64_range low high` は半開区間 `[low, high)` の整数を返します（積と棄却による Lemire の方法で、剰余の偏りがありません。`low >= high` はトラップ。幅は $2^{64} - 1$ まで取れます）。
  `Random.seed_sequence [a, b, ...]` は任意個の `i64u` からシードの材料 `Random.SeedSequence` を作り、`Random.pcg64_from_seed (ref sequence)` がそこから生成器を作ります。`pcg64 seed` は `pcg64_from_seed (seed_sequence [seed])` と同じです。`Random.seed_sequence_spawn count sequence` は `count` 個の子と、次に分岐するための親の組 `([SeedSequence] * SeedSequence)` を返します。子どうし、子と親、孫は互いに別のストリームになるので、並列に走るタスクへ 1 つずつ渡せます（負の `count` はトラップ）。
  シードの混合方式は NumPy の `SeedSequence`、生成器の初期化は NumPy の `PCG64` と同じ算法です。そのため `pcg64_next_u64` と `pcg64_next_f64` の列は、同じシードの `numpy.random.PCG64(seed).random_raw()` と `Generator.random()` に一致します。分布の標本は NumPy の `Generator` と一致しません（算法が違います）。
  `Random.pcg64_from_os ()` は OS の乱数 32 バイト（`Random.bytes`）をシードにする `IO<Result<Pcg64, Os.Error>>` で、`Pcg64` の関数のうち `random` の権限と OS API を要るのはこれだけです。
- `Random.Pcg64` の分布は次の 15 個です。連続分布は `(f64 * Pcg64)`、`pcg64_bernoulli` は `(bool * Pcg64)`、ほかの離散分布は `(i64 * Pcg64)` を返します。

  | 関数 | 分布と算法 |
  |---|---|
  | `pcg64_uniform low high` | `[low, high)` の一様分布。`low + (high - low) * u`（幅が `low` に比べて非常に大きいと、丸めで `high` が出ることがあります） |
  | `pcg64_standard_normal`、`pcg64_normal loc scale` | 正規分布。Leva の一様乱数の比（表なし。対数は標本 80 個に 1 回ほど） |
  | `pcg64_exponential scale` | 平均 `scale` の指数分布。逆関数法 `-scale * log (1 - u)` |
  | `pcg64_gamma shape scale`、`pcg64_chisquare df` | ガンマ分布（平均 `shape * scale`）とカイ二乗分布。Marsaglia-Tsang の方法（`shape < 1` は `shape + 1` の標本に `u ** (1 / shape)` を掛けます） |
  | `pcg64_beta a b` | `[0, 1]` のベータ分布。`a`・`b` がともに 1 以下なら Jöhnk の方法、それ以外は 2 つのガンマの比 |
  | `pcg64_laplace loc scale` | ラプラス分布（分散 `2 * scale * scale`）。逆関数法 |
  | `pcg64_lognormal mean sigma` | 対数正規分布。`exp (normal mean sigma)` |
  | `pcg64_standard_t df`、`pcg64_f_dist dfnum dfden` | スチューデントの t 分布と F 分布。正規とガンマ、2 つのカイ二乗の比 |
  | `pcg64_bernoulli p` | 確率 `p` で `true` |
  | `pcg64_binomial n p` | 二項分布。`n * min p (1 - p) <= 30` なら逆関数法、それ以外は BTPE |
  | `pcg64_poisson lam` | ポアソン分布。`lam < 10` なら一様乱数の積、それ以外は PTRS（変換棄却法） |
  | `pcg64_geometric p` | 最初に成功する試行の番号（1 以上、平均 `1 / p`）。逆関数法。`i64` に収まらない結果は `i64` の最大値 |

  シードを明示するこれらの関数はすべて `pure def` で、権限も WASM の import も要りません。四則演算と比較、ビット一致の契約を持つ `Math` の関数（`log`・`log1p`・`exp`・`pow`・`sqrt`）、正確に求まる `floor`・`ceil`・`abs`・`min`・`max` だけで計算するので、同じシードからは native と WASM、`-O0` と `-O3` でビット単位に同じ標本が出ます。
  不正なパラメータは、乱数を引く前に `assert` でトラップします（`assertion failed`）: NaN、無限大、負の `scale`・`sigma`、0 以下の `shape`・`a`・`b`・`df`・`dfnum`・`dfden`、`[0, 1]` の外の `p`（`pcg64_geometric` は `p == 0` も）、負の `n`、負または `9.223372006484771e18` を超える `lam`、`low >= high`。`scale == 0` のような退化した値は使えます（`pcg64_normal loc 0.0` は `loc` を返します）。`pcg64_poisson` は、`lam` が非常に大きいとき（目安として `1e13` 以上）、棄却の判定式 `k * log lam - lam - log (k!)` の丸め誤差が判定の幅に近づくので、裾の確率の精度が下がります。乱数のテンソルと多変量分布は opt-in の [RandomTensor](#randomtensor) にあります。
- `Process.run program args input` は、シェルを介さずに指定された外部プログラムを直接起動し、その完了を同期待機します。`args` はプログラム名自身の後に続く引数列であり、各要素は空白文字や特殊記号を含んでいてもそのまま単一の argv 引数として安全に渡されます（`;`、`$HOME`、空白文字などがシェル展開される危険はありません）。`input` のバイト列は子プロセスの標準入力へパイプ経由で書き込まれた後に速やかに閉じられます。
  スラッシュ `/` を含まないプログラム名はシステムの `PATH` 環境変数から検索され、子プロセスは親プロセスの環境変数と作業ディレクトリを正しく継承します。標準出力および標準エラー出力は合計 $2^{30}$ バイト（1 GiB）を上限として並行回収され、超過時はリソース保護のため子プロセスへ `SIGKILL` を送信して強制終了させ、`Other` エラーを返します。戻り値は `Process.Output { code: i32, signal: i32, stdout: [ubyte], stderr: [ubyte] }` であり、`code` はプロセスの終了コード、シグナルにより強制終了された場合は `code` が `-1` となり `signal` にシグナル番号が格納されます（プログラムが見つからない場合は `NotFound`、WASM 環境では `Other` エラーとなります）。

```text
let generator = Random.pcg 42i64u 54i64u
match Random.pcg_next_u32 generator with
| (first, next) ->
    match Random.pcg_next_u32 next with
    | (second, _) -> str first + " " + str second    // 2707161783 2068313097
```

#### 終了コード

`def main` 関数が返却した `i32` の整数値が、実行プロセスの終了コードとなります。トップレベルの結果式が `IO<i32>` 型である場合も、アクションが返した `i32` の値がそのままプロセスの終了コードとなります。
なお、POSIX 環境において親プロセスから観測可能な終了ステータスは下位 8-bit であり、例えば `256` は終了ステータス `0` として観測されます。トップレベル式が `IO<unit>` や `i32` 以外の型を返す `IO<T>` である場合は、値のメモリを解放した後に正常終了コード 0 でプロセスを終了します（ライブラリ出力や WASM 出力における `tsuzuri_main() -> i32` の戻り値も同一のルールに従います）。
プログラムの途中でプロセスを強制終了させるような大域的 `Os.exit` 関数は意図的に提供していません（スコープ内に残されたデストラクタ呼び出しをスキップして終了する危険な操作を排除するためです）。
`tsuzuri run` サブコマンドは、子プロセスが非ゼロの終了コードで終了した場合、それを `E2005`（`program exited with code N`）として報告し、サブコマンド自身は終了コード 1 で終了します。

#### WASM と Windows

デフォルトの wasm32 出力バイナリは、`tsuzuri_io`（標準入出力）以外のホストインポートを持たない自己完結バイナリの生成を原則としています。そのため、`File`、`Dir`、`Env`、`Time`、`Random`（`Random.bytes`／`next_u64`、ならびにこれらを利用する `HashMap.randomized` など）、および `Process` の操作に到達するコードをビルドしようとした場合、ビルド処理は `E2000` エラーで安全に失敗します（WASM バイナリ、LLVM IR、オブジェクトファイルのいずれの出力モードであっても拒否され、不完全な成果物は出力されません。なお、静的検証のみを行う `check` コマンドは IR を生成しないため本エラーは報告されません）。
一方、`Path` モジュールや `Os` モジュール内の純粋関数、および `Random.Pcg`・`Random.Pcg64`（`pcg64_from_os` を除く）は外部インポートを必要としないため、wasm32 環境であってもネイティブとまったく同一にコンパイル・実行可能です。`Net` のソケット（`connect`・`bind`・`bind_udp`・`resolve`・`error_kind` など）に到達するコードも `E2000` で、`--wasm-host wasi` を付けても同じです（WASI preview1 には `connect`・`bind`・`listen` がありません）。Node.js 向けには、`--wasm-feature jspi --wasm-feature net` を付けたビルドだけが、生成したグルーでソケットを実装します（「ネットワーク（Net）」）。`Net` のアドレスの解析と表示は純粋な計算なので、import は増えません。

`build --target wasm32 --wasm-host wasi` オプションを指定した場合、標準入出力および OS API は WASI preview1（`wasi_snapshot_preview1`）の公式インポート関数へと lowering されます。

- 対象となるのは wasm32 のオブジェクトファイルおよびスタンドアロン WASM 出力モードです。指定可能なホスト種別は `wasi` のみであり、`--wasm-feature threads`、wasm64 ターゲット、`--emit llvm`、`--emit header`、ならびに `run` サブコマンドとの併用は `E2000` エラーとなります（`--emit llvm` は、WASI ランタイム `src/runtime/os-wasi.c` を静的結合できず未解決インポートが残存してしまうため拒否されます）。
- 到達可能性解析によって実際に使用された操作のインポートのみが出力され、`def main` または `IO` のエントリーポイントが存在する場合にのみ WASI の `_start` 関数が定義されます。`def main` および `IO<i32>` の非ゼロの戻り値は、WASI の `proc_exit` を通じてホストへ安全に通知されます。`def main :: Array<string> -> i32` は、WASI ホストから渡されたコマンドライン引数を正しく受け取ります。
- `Os.Error.code` には WASI 仕様の errno 番号が格納されます。ファイルパスは、preopen されたディレクトリのうちスラッシュ `/` 境界で最長一致するプレフィックスを起点として解決され、いずれにも一致しないパスは最初の preopen ディレクトリからの相対パスとして扱われます。`Env.cwd ()` は最初の preopen ディレクトリ名（例: `/work`）を返し、`Process.run`、`Env.os` および `Env.exe` は `Other` エラー（`ENOSYS` = 52）となります。
- 動作は Node.js の `node:wasi` 実装を用いて検証されており、システム固有のエラーコード番号の差異を除いてネイティブ環境の実行結果と完全に一致します（なお、WASI preview2 および WebAssembly コンポーネントモデルは現時点で未対応です）。

Windows のネイティブビルド（x64・Arm64、MSVC と MinGW、`--target native` と名指しした Windows の target）では、OS API を Win32 の API で実装します（W11。`src/runtime/os.c` の Windows の半分が `src/runtime/os-windows.h` で、driver が `os.c` に取り込みます。リンクには `bcrypt` を足します）。パスと名前は UTF-8 と UTF-16 の間で厳密に変換し（`MultiByteToWideChar`・`WideCharToMultiByte` の不正な文字の検出つき。孤立サロゲートは `InvalidEncoding`）、248 単位以上のパスは絶対パスにして `\\?\` を付けてから渡します。`Os.Error.code` は Win32 のエラー番号（`GetLastError`。`BCryptGenRandom` の失敗は NTSTATUS をビットのまま）で、`ERROR_FILE_NOT_FOUND`・`ERROR_PATH_NOT_FOUND` は `NotFound`、`ERROR_ACCESS_DENIED`・`ERROR_SHARING_VIOLATION` は `PermissionDenied`、`ERROR_FILE_EXISTS`・`ERROR_ALREADY_EXISTS` は `AlreadyExists`、`ERROR_INVALID_PARAMETER`・`ERROR_INVALID_NAME`・`ERROR_FILENAME_EXCED_RANGE`・`ERROR_DIRECTORY` は `InvalidInput`、`ERROR_NO_UNICODE_TRANSLATION` は `InvalidEncoding`、それ以外は `Other` です。`Env.args` は `GetCommandLineW` を `def main :: Array<string> -> i32` と同じ規則（`src/runtime/arguments-split.h`）で分けます。`Time.mono` は `QueryPerformanceCounter`、`unix` は `GetSystemTimePreciseAsFileTime`、`msleep` は期限まで `Sleep` を繰り返します（tzroutine の中ではその tzroutine だけが待ちます）。`Process.run` は `CreateProcessW` で、プログラム名が `/`・`\`・`:` を含まなければ `PATH` のディレクトリだけを探し（作業ディレクトリは探しません）、`.bat`・`.cmd` は子を作らずに `InvalidInput`、引数は MSVC の C ランタイムと `CommandLineToArgvW` が戻せる形に引用し、`signal` は常に 0、`code` は終了コードのビットです。実行は CI の `windows.yml`（MSVC、x64 の `windows-2022` と Arm64 の `windows-11-arm`）と `vscode.yml`（同梱の MinGW）が `tests/os.mjs` を `-O0`・`-O3` で走らせて検証します。ランタイムを埋め込む Windows の COFF の `--emit object` は、OS API に限らず `E2002` です（実行ファイルを作るか、`--emit llvm` の IR とランタイムを 1 回だけリンクします）。`Net` のソケットは Winsock で対応します。対応するネイティブ環境は Windows x64/Arm64、Linux x64/Arm64、macOS Arm64 だけで、それ以外の `--target` は引数解析で `E2000` です。

### ネットワーク（Net）

標準モジュール `Net` は、TCP と UDP のソケット、IP アドレスの解析と表示、名前解決を提供します。opt-in の標準モジュールで、ソースが `Net` という名前を書いたときだけ読み込まれます（書かないプログラムの型検査・生成 IR・import は変わりません）。利用者の `Net.tz` は `E1011` です。ソケット操作は原則として遅延評価される `IO<Result<T, Os.Error>>` ですが、呼び出し元のスライスを借用するバッファ再利用送受信（`read_into`・`write_slice`）は、排他借用が未実行の `IO` サンクへ脱出することを防ぎヒープ確保をゼロにするため、直接 `Result<T, Os.Error>` を返します（ファイルを送信する `send_file` も、ヒープ確保をゼロにするため同じ形です）。TLS と HTTP は std に含めません（言語から独立した外部パッケージの対象です）。通信は暗号化されず、受信したデータも送信元のアドレスも認証されません。

| 区分 | API |
|---|---|
| アドレス（純粋） | `parse_address :: ref string -> Maybe<Address>`、`parse_ip :: i64 -> ref string -> Maybe<Address>`、`address_text`／`ip_text :: Address -> string`、`port :: Address -> i64`、`is_ipv6 :: Address -> bool` |
| 名前解決 | `resolve :: string -> i64 -> IO<Result<[Address], Os.Error>>` |
| TCP クライアント | `connect :: Address -> Maybe<i64> -> IO<Result<TcpStream, Os.Error>>`、`connect_ctx :: Address -> ref Context -> Result<TcpStream, Os.Error>`、`read :: TcpStream -> i64 -> Maybe<i64> -> IO<Result<[ubyte], Os.Error>>`、`read_ctx :: TcpStream -> i64 -> ref Context -> Result<[ubyte], Os.Error>`、`read_into :: TcpStream -> ref mut [ubyte..] -> Maybe<i64> -> Result<i64, Os.Error>`、`read_into_ctx :: TcpStream -> ref mut [ubyte..] -> ref Context -> Result<i64, Os.Error>`、`write :: TcpStream -> [ubyte] -> Maybe<i64> -> IO<Result<unit, Os.Error>>`、`write_ctx :: TcpStream -> [ubyte] -> ref Context -> Result<unit, Os.Error>`、`write_slice :: TcpStream -> ref [ubyte] -> Maybe<i64> -> Result<unit, Os.Error>`、`write_slice_ctx :: TcpStream -> ref [ubyte] -> ref Context -> Result<unit, Os.Error>`、`write_vectored :: TcpStream -> ref [ref [ubyte]] -> Maybe<i64> -> Result<unit, Os.Error>`、`write_vectored_ctx :: TcpStream -> ref [ref [ubyte]] -> ref Context -> Result<unit, Os.Error>`、`send_file :: TcpStream -> File.Handle -> i64 -> i64 -> Maybe<i64> -> Result<i64, Os.Error>`、`set_nodelay :: TcpStream -> bool -> IO<Result<unit, Os.Error>>`、`nodelay :: TcpStream -> IO<Result<bool, Os.Error>>`、`set_keepalive :: TcpStream -> Maybe<i64> -> IO<Result<unit, Os.Error>>`、`shutdown`、`close`、`stream_local_addr`、`peer_addr` |
| TCP サーバー | `ListenOptions { backlog: i64, reuse_port: bool }`、`default_listen_options :: ListenOptions`、`bind :: Address -> IO<Result<TcpListener, Os.Error>>`、`bind_with :: ListenOptions -> Address -> IO<Result<TcpListener, Os.Error>>`、`accept :: TcpListener -> Maybe<i64> -> IO<Result<TcpStream, Os.Error>>`、`accept_ctx :: TcpListener -> ref Context -> Result<TcpStream, Os.Error>`、`local_addr`、`close_listener` |
| Unix ドメイン | `UnixStream`、`UnixListener`、`connect_unix :: string -> Maybe<i64> -> IO<Result<UnixStream, Os.Error>>`、`connect_unix_ctx :: ref string -> ref Context -> Result<UnixStream, Os.Error>`、`bind_unix :: string -> IO<Result<UnixListener, Os.Error>>`、`bind_unix_with :: i64 -> string -> IO<Result<UnixListener, Os.Error>>`、`accept_unix`／`accept_unix_ctx`、`read_unix`／`read_unix_ctx`、`read_into_unix`／`read_into_unix_ctx`、`write_unix`／`write_unix_ctx`、`write_slice_unix`／`write_slice_unix_ctx`、`write_vectored_unix`／`write_vectored_unix_ctx`、`send_file_unix :: UnixStream -> File.Handle -> i64 -> i64 -> Maybe<i64> -> Result<i64, Os.Error>`、`shutdown_unix`、`close_unix`、`close_unix_listener` |
| UDP | `bind_udp`、`send_to :: UdpSocket -> [ubyte] -> Address -> IO<Result<unit, Os.Error>>`、`recv_from :: UdpSocket -> i64 -> Maybe<i64> -> IO<Result<([ubyte] * Address), Os.Error>>`、`recv_from_ctx :: UdpSocket -> i64 -> ref Context -> Result<([ubyte] * Address), Os.Error>`、`udp_local_addr`、`close_udp` |
| 括弧 | `with_connection`・`with_accepted`・`with_listener`・`with_listener_with`・`with_udp`・`with_unix_connection`・`with_unix_accepted`・`with_unix_listener`（`Capture<'a> => ... (handle -> IO<'a>) -> IO<Result<'a, Os.Error>>`。本体の成否にかかわらず戻る前に閉じる） |
| エラー | `error_kind :: Os.Error -> ErrorKind`（`TimedOut`・`ConnectionRefused`・`ConnectionReset`・`AddressInUse`・`AddressNotAvailable`・`Unreachable`・`Unclassified`） |

`Address { v6, high, low, port }` は `Copy` のオペークな record で、`==`・`Hash`・`Display`（`address_text` と同じ文字列）を持ちます。`parse_address` は `a.b.c.d:port` か `[ipv6]:port` だけを受け、IPv4 は 1〜3 桁の 10 進 4 部分（先頭の 0 は `0` だけ、255 以下）、IPv6 は 1〜4 桁の 16 進（大文字可）で `::` は高々 1 回、最後の部分だけが IPv4 形式（2 group）でもよく、ゾーン（`%`）は受けません。port は 1〜5 桁で先頭の 0 は `0` だけ、65535 以下で、空白は受けません。`127.1`・`0x7f.0.0.1`・`010.0.0.1` のように `inet_aton` が受ける形を拒否するので、許可リストの検査と実際の接続先が食い違いません。`resolve` も、アドレスに読める host を同じパーサだけで決めるので（上）、`parse_ip` が `None` の host を「名前」として `resolve` に渡しても、システムはそれをアドレスとして読みません。`address_text` は RFC 5952 の形（小文字、先頭の 0 を省略、長さ 2 以上の最長の 0 の並びを `::` に、同長は先頭、IPv4 埋め込みは 16 進）です。

`TcpStream { id, local, peer }`・`TcpListener { id, local }`・`UdpSocket { id, local }`・`UnixStream { id }`・`UnixListener { id }` は、runtime の世代検査付きのソケット表の添字（および TCP／UDP はアドレス）を持つオペークな `Copy` の値です（構築・フィールド参照は `E1022`）。`File.Handle` と同じ規則で、`Drop` にはしません（std の型は `Drop` の instance を持てず `E1016`、`Drop` の値は `let!` の継続をまたげず `E1005`）。開くたびに新しい世代が付くので、`close` 済みのハンドルは別のソケットに当たらず、使うと `InvalidInput`（`code` は `EBADF`）です。別のスレッドや tzroutine が呼び出しの途中で `close` した場合も同じです。進行中の送受信と `accept` は、呼び出したハンドルの元のソケットに対して終わるか、`InvalidInput`（`EBADF`）で終わり、その後に開かれた別のソケットへ送ることも、そこから受け取ることもありません（OS の記述子は、進行中のシステムコールが終わってから閉じます。`close` はそれを待ちます）。待機中の呼び出しは、別のスレッドや tzroutine の `close` で起床して `InvalidInput`（`EBADF`）を返します。期限の無い待機（`None`）も `close` で終わります。tzroutine の中で netpoller が待たせている呼び出しも、netpoller が引き受けない待機（tzroutine でないスレッドの `Context` を取らない呼び出し、同じソケットの同じ向きで 2 つ目以降に待つ呼び出し、OS を待つ区間の中からの呼び出しなど。OS の `poll`、Windows は `WSAPoll` で待ちます）も同じです。`close` は、別の呼び出しがそのソケットへのシステムコールの中にいる間はそのシステムコールの終了を、OS の `poll`（Windows は `WSAPoll`）で待っていた呼び出しを起床させた場合はその呼び出しが `poll` から抜けるのを待ってから、OS の記述子を閉じ、その結果を返します（G82）。`close` が戻った時点で、記述子は閉じており、進行中のシステムコールも `poll` の待機も、そのソケットを OS の中で保持していません（Linux は、`poll` の最中のソケットを、記述子を閉じた後も `poll` が終わるまで保持し、アドレスも解放しません）。そのため、この 2 つが原因で、直後の同じアドレスへの `bind`・`listen` が `AddressInUse` になることはありません。netpoller が待たせていた呼び出しには、この保証はありません。Linux の io_uring の netpoller は、待機の取り消しが成立しない場合に、kernel がソケットを保持し続ける可能性があります（未確認の事項で、G87 で調査中です）。`close` が待つのは、待機を含まないシステムコール 1 回の間か、起床した呼び出しが `poll` から抜けるまでの間です。tzroutine は待つ間 P を手放し、相手は P なしで抜けるので、P が 1 個でもデッドロックしません。閉じ忘れたソケットはプロセスが終わるまで開いたままで、終了時に OS が閉じます。`close` は失敗しても、また `EINTR` でも再試行せずに、ハンドルを無効にします。

時間制限は `Maybe<i64>` のミリ秒で、呼び出し全体の期限（`CLOCK_MONOTONIC`）です。`None` は無期限、`Some n` は 1〜2,147,483,647 で、範囲外は OS を呼ばずに `InvalidInput`（`code` 0）です。期限が来ると `ETIMEDOUT` を `code` に持つ `Os.ErrorKind.Other` を返し、`Net.error_kind` は `TimedOut` です。ソケットは壊れません。`read`・`recv_from` の最大長は 1〜16,777,216 byte で、範囲外は `InvalidInput`（`code` 0）です。`read` は 1 回の受信で得た分だけを返し、空の配列は相手の送信終了です。`read_into` は呼び出し元の排他スライス `ref mut [ubyte..]` へヒープ確保・中間コピーなしで直接受信し、読み取ったバイト数（`0` はストリーム終端 EOF）を `Result.Ok n` で返します。オープン状態のストリームに対して空スライス（長さ 0）を渡した場合は `recv` を呼ばず即座に `Result.Ok 0` を返し（クローズ済みハンドルは `InvalidInput`／`EBADF`、範囲外のタイムアウトは `InvalidInput`／code 0）、`INT_MAX` を超えるスライス長も 1 回の受信上限（1 GiB）へ安全にクランプします。`write_slice` は共有スライス `ref [ubyte]` を消費せずに全バイト送信し、`write_vectored`（および `write_vectored_ctx`・`write_vectored_unix`・`write_vectored_unix_ctx`）は `ref [ref [ubyte]]` の複数スライスを事前連結コピーなしにスキャッタ・ギャザー送信（POSIX は `sendmsg` + `MSG_NOSIGNAL`、Windows は `WSASend`、空チャンク自動スキップ、`IOV_MAX` 超過時の自動バッチ分割、部分送信時のオフセット再開）し、Tsuzuri ヒープ確保をゼロにします（`--wasm-feature net` の Node.js JSPI グルーでは非同期 `socket.write` 中の線形メモリ拡張・タイムアウト安全性のため非空スライスをホストバッファへ複製して送信します）。Unix ドメインストリームソケット（`AF_UNIX`）は macOS・Linux・Windows（Winsock `AF_UNIX`）の全 5 ネイティブホストで動作し、空パス・NUL バイト（Linux 抽象名前空間の先頭 NUL を含む）・OS の `sun_path` 有効上限（macOS 103 byte、Linux／Windows 107 byte）超過はシステムコール前に `InvalidInput`（code 0）、不在パスは `NotFound`、既存パスへの `bind_unix` は `AlreadyExists`（`AddressInUse`）、クローズ後も残存するソケットファイルの削除は利用者の `File.rm` に委ねます（Node.js の `--wasm-feature net` は POSIX ホストの `node:net` IPC ソケットに対応し、Windows の Node.js は Named Pipe 専用のため `InvalidInput`／`EAFNOSUPPORT` を返却します）。`set_nodelay` と `nodelay` は `TcpStream` の `TCP_NODELAY` オプション（`IPPROTO_TCP`）を設定・取得し、クローズ済みハンドルは `InvalidInput`（`EBADF`）です。`set_keepalive` は TCP Keep-Alive を制御します（`None` は `SO_KEEPALIVE` を無効化、`Some idle_ms` は `1..=2147483647` ミリ秒を有効値とし、Linux `TCP_KEEPIDLE`・macOS `TCP_KEEPALIVE` では秒単位へ切り上げ、Windows は `WSAIoctl(SIO_KEEPALIVE_VALS)` でミリ秒設定、範囲外は `InvalidInput`／code 0）。`bind_with` は `ListenOptions { backlog, reuse_port }`（既定値 `default_listen_options` は `{ backlog: 1024, reuse_port: false }`）を指定してリスナーを構成し、`backlog <= 0` は `InvalidInput`（code 0）です。`reuse_port: true` は Linux・macOS で `SO_REUSEPORT` を有効化し、Windows（`SO_REUSEADDR` がポート乗っ取りを許容するため既定は `SO_EXCLUSIVEADDRUSE`）および `--wasm-feature net` では `SO_REUSEADDR` へフォールバックせず確定的に `InvalidInput` を返却します。`connect_ctx`・`accept_ctx`・`read_ctx`・`read_into_ctx`・`write_ctx`・`write_slice_ctx`・`recv_from_ctx` は `ref Context` を直接監視して実行する即時関数（`Drop` を実装する `Context` を未実行 `IO` サンクへ捕捉させない設計）であり、`Context.cancel` 時にはソケットを破壊せず `Os.Interrupted`（code 0）で待機から即時起床し、デッドライン超過時には `TimedOut`（`ETIMEDOUT`）を返却します（事前キャンセル済みの `Context` はシステムコールを発行せず即座にエラー返却します）。`recv_from` は最大長より長いデータグラムを切り詰めずに `InvalidInput`（`code` は `EMSGSIZE`）にし、そのデータグラムを捨てます。`write` は全 byte を送るまで繰り返し、途中で失敗しても送れた量は分かりません。`send_to` は 1 データグラムを送り、時間制限は取りません。`resolve` は host を UTF-8 にし（孤立サロゲートは `InvalidEncoding`）、空・NUL を含む・253 byte 超・port が 0〜65535 の外は `InvalidInput`（`code` 0）にします。アドレスに読める host は OS に渡さず、`parse_ip port host` だけで決めます。そのような host は、`:` か `%` を含む、空白か制御文字（0x20 以下と 0x7f）を含む、ASCII 以外のバイトを含む（Node.js の `dns.lookup` などが IDNA で ASCII に直し、全角の `１２７．０．０．１` を 127.0.0.1 に引くため。国際化ドメイン名は `xn--` の形で書く）、または最後のラベル（末尾の `.` が 1 つあれば除く）が数字だけか `0x`・`0X` で始まるものです。厳密に読めればシステムを呼ばずにそのアドレス 1 つの配列を返し、読めなければ `InvalidInput`（`code` 0）なので、`127.1`・`0x7f000001`・`2130706433`・`010.0.0.1`・`1.2.3`・`0`・`fe80::1%lo0`・`１２７．０．０．１` は拒否されます（`getaddrinfo` はこれらを数値のアドレスとして読み、読み方は OS で違います。`0177.0.0.1` は macOS が 177.0.0.1、先頭の 0 を 8 進数と読む実装は 127.0.0.1、ゾーンは捨てられます）。残りの名前だけが `getaddrinfo`（`AF_UNSPEC`、`SOCK_STREAM`、`AI_ADDRCONFIG` なし）に渡り、結果を OS の順で、重複を除き先頭 64 件まで返します。名前が無ければ `NotFound`（`code` 0）です。native のランタイムはさらに、`getaddrinfo` を `AI_NUMERICHOST` で呼び、システムが数値のアドレスと読む host を名前の問い合わせの前に `InvalidInput`（`code` 0）で断ります。分類が取りこぼした書き方があっても、システムのアドレス解析がアドレスを決めることはありません。

失敗は `Os.Error` で、`Os.ErrorKind` に case を足せないため、`errno` を `code` に持つ `Other` が多くなります。`errno` から `Os.ErrorKind` への対応は、`EACCES`・`EPERM` が `PermissionDenied`、`EADDRINUSE` が `AlreadyExists`、`EINVAL`・`EAFNOSUPPORT`・`EADDRNOTAVAIL`・`EMSGSIZE` が `InvalidInput`、`getaddrinfo` の `EAI_NONAME`（と `EAI_NODATA`）が `NotFound`（`code` 0）、それ以外の `EAI_*` は `Other`（`code` 0）、残りは `Other` です。`Net.error_kind` は、`ETIMEDOUT` を `TimedOut`、`ECONNREFUSED` を `ConnectionRefused`、`ECONNRESET`・`ECONNABORTED`・`EPIPE` を `ConnectionReset`、`EADDRINUSE` を `AddressInUse`、`EADDRNOTAVAIL` を `AddressNotAvailable`、`ENETUNREACH`・`EHOSTUNREACH`・`ENETDOWN`・`EHOSTDOWN` を `Unreachable` に分類し、`code` 0 とそれ以外は `Unclassified` です。`errno` の値は OS ごとに違いますが、分類は同じ結果になります。`EINTR` はランタイムが再試行します。

すべてのソケットは `FD_CLOEXEC` 付きで（Linux は作成と同時、macOS は直後）、内部では非ブロッキングです。送信は SIGPIPE を起こさず（`MSG_NOSIGNAL`、macOS は `SO_NOSIGPIPE`）、相手が切れたソケットへの書き込みは `ConnectionReset` の `Error` です。IPv6 のソケットは `IPV6_V6ONLY` を有効にし、既定の `bind` は `SO_REUSEADDR`（Windows は排他保護 `SO_EXCLUSIVEADDRUSE`）と 1024 以上（Windows は `SOMAXCONN`）の backlog を設定し、`bind_with` は明示 `backlog`（Windows の 200 超は `SOMAXCONN_HINT`）および対応 OS での `SO_REUSEPORT` を設定します（`TCP_NODELAY` と `SO_KEEPALIVE` は既定では無効で、`set_nodelay`／`nodelay` および `set_keepalive` で設定・取得できます）。`backlog` は OS が自分の上限に切り詰めます（macOS は `kern.ipc.somaxconn` で既定は 128、Linux は `net.core.somaxconn`）。上限を超える数の接続が同時に届いたときの扱いは OS に従います。macOS は、`connect` と最初の `write` が成功した接続を切ることがあり（クライアントの次の読み取りが `ConnectionReset` です）、切られた接続の一部はサーバーの `accept` にも届きます。そのため、接続の成立は、`connect` の成功ではなく相手の応答で確かめます。ソケットの数の上限は OS に従います。Windows は、送ったデータグラムの宛先のポートが閉じていると、同じソケットの次の受信を `WSAECONNRESET` で失敗させるので、`bind_udp` が `SIO_UDP_CONNRESET` でそれを切り、受信はそれでも報告された `WSAECONNRESET` を飛ばして次を待ちます。`accept` は、相手が `accept` の前に切った接続（`ECONNABORTED`。Windows は `WSAECONNRESET`）をエラーにせず、次の接続を返します。Windows の実行は CI だけで確かめます。`0.0.0.0` や `::` で待つとネットワークへ公開されるので、例と文書は `127.0.0.1` を使います。tzroutine でないスレッド（`main` のトップレベル、`export` を呼んだホストのスレッド）の待ちは、そのスレッドを止めます。tzroutine の中の待ちは、その tzroutine だけがスケジューラーの netpoller で待ち、ほかの tzroutine は走り続けます（TZ08。[tzroutine](#tzroutine) の「OS を待つ呼び出し」）。

**ファイルの送信（`send_file`、E26）。**`Net.send_file stream file offset count timeout` は、開いている `File.Handle` の `offset` byte 目から最大 `count` byte を `TcpStream` へ送り、送った byte 数を `Result.Ok` で返します（`send_file_unix` は `UnixStream` へ同じことをします）。データはカーネルの中でページキャッシュからソケットへ移り（Linux と macOS は `sendfile`、Windows は `TransmitFile`）、プログラムのメモリーを通らず、Tsuzuri のヒープも確保しません（`@no_alloc` の関数から呼べます）。戻り値が `count` より小さいのは、ファイルが先に終わったときだけです（`offset` がファイルの長さ以上なら、ファイルシステムが持てる最大の長さを超えていても `Ok 0`）。送信中にファイルが切り詰められたときも、その時点の終わりまでに送った byte 数を返します（Windows は、要求を出すたびにファイルの長さを確かめます。確かめた直後に切り詰められた要求は `Error` になることがあります）。`count` が 0 のときは、引数とハンドルだけを検査して `Ok 0` を返します。`offset < 0`・`count < 0`・範囲外の時間制限は OS を呼ばずに `InvalidInput`（`code` 0）、閉じたストリームは `InvalidInput`（`code` は `EBADF`）、閉じたファイルと `File.Read` で開いていないファイルも `InvalidInput` です。読み取りは常に `offset` からで、`File.Handle` の現在位置（`File.read`・`read_into` が進める位置）を読みも動かしもしません。そのため、複数の tzroutine が 1 つの `File.Handle` の別々の範囲を同時に送れます。`send_file` は、ハンドルの検査と同時に（ファイルの表のロックの中で）そのファイルへの呼び出し専用の参照を取り、呼び出しの終わりに閉じます（POSIX は記述子を 1 つ複製します。Windows は、位置を動かさないために、同じファイルを `ReOpenFile` で開き直します）。そのため、送信の途中でほかの tzroutine がその `File.Handle` を `File.close` し、別のファイルを開いても、その呼び出しは開始時のファイルを最後まで送り、別のファイルの内容が混ざることはありません。閉じた後に始めた `send_file` は `InvalidInput` です。呼び出しごとに、POSIX は記述子の複製と解放の 2 回、Windows はファイルを開く・閉じるシステムコールが増え、開ける記述子の上限に達していると `Error` になります（POSIX は `EMFILE`）。Windows の開き直しは、`File.open` の後に削除または置き換えられたファイルと、ほかのプログラムが読み取りの共有なしで開いているファイルでは失敗し、`send_file` は `count` が 0 でも `Error` になります（種類は `File.open` と同じ対応で、共有の違反は `PermissionDenied`。POSIX は送れます）。カーネルが直接送れないファイル（`sendfile` が `EINVAL`・`ENOSYS`・`EOPNOTSUPP`・`ENOTSUP` を返す特殊なファイルシステムやデバイス、Windows で `TransmitFile` が使えないソケット。Windows の `UnixStream` は常にこちら）は、ランタイムがスタックの 16 KiB のバッファで `pread`（Windows は位置指定の `ReadFile`）と送信を繰り返す経路へ自動で切り替え、結果は同じです。位置を指定して読めないハンドル（パイプや端末である `File.stdin ()` など）は `Error` で、種類は `Other` です（`code` は OS によります。POSIX のパイプは `ESPIPE`、macOS の端末は `ENXIO`）。時間制限は呼び出し全体の期限で、ソケットの送信バッファが満杯のときの待ち・並行する `Net.close`（待っている呼び出しは `InvalidInput`／`EBADF` で終わる）・`SIGPIPE` を起こさないこと・相手が切れたときの `ConnectionReset` は `write` と同じです（Linux の `sendfile` には `MSG_NOSIGNAL` がないので、呼び出しの間だけそのスレッドで `SIGPIPE` を保留にして取り除きます。一部を送ってから相手の切断に気付いた `sendfile` は byte 数を返しつつ `SIGPIPE` を起こすので、その場合も取り除きます。macOS の `sendfile` が途中で返す `ENOTCONN` は `EPIPE` として報告します）。`write` と同じく、途中で失敗したときに送れた量は分かりません。期限が打ち切るのはソケットの待ちで、ファイルの参照の取得と読み取りは打ち切りません（`File` の操作に時間制限がないのと同じです）。期限は `write` と同じく最初の送信の試みの後から数え、1 回の試みで送り終えた呼び出しは時計を読みません。tzroutine の中では、POSIX の待ちは netpoller で行い、その tzroutine だけが待ちます。Windows の `TransmitFile` は完了まで戻らない要求なので、ファイル I/O と同じく「OS を待つ呼び出し」として待ち（その間 P はほかの tzroutine に渡ります）、期限が来ると要求を取り消します。取り消された `TransmitFile` は接続を中断させるので、Windows では、時間切れ（`TimedOut`）になった `send_file` の後のストリームは閉じることしかできません（以後の送信は `ConnectionReset` の種類の `Error` です。`code` は `WSAECONNABORTED`）。POSIX のストリームは開いたままですが、どこまで送れたかが分からないので、どのホストでも、時間切れの後は接続を閉じてください。Windows のクライアント版は、同時に進める `TransmitFile` を OS が 2 個に制限し、残りを順番に処理します（結果は同じです）。権限監査では `send_file`・`send_file_unix` は `net` で、ファイルの `fs`（標準入力なら `stdio`）はハンドルを作った `File.open` の側に付きます。WebAssembly には、ソケットとファイルの両方を持つビルドがありません（`--wasm-feature net` と `--wasm-host wasi` は併用できません）。`send_file` に到達する wasm32 のビルドは、どの組み合わせでも `E2000` です。検証は、macOS の実行（`tests/net.mjs` の `portable`、`tests/net_runtime.c`、`tests/net_api.rs`）と、Linux（arm64、overlayfs と ext4）での `tests/net_runtime.c` の実行です。Windows の `TransmitFile` の経路は CI（`vscode.yml` の `tests/net.mjs` の `portable`。MinGW の x64・Arm64 と MSVC の x64）だけで確かめます。

実装は `std/Net.tz` と、std 専用の組み込み関数 `Net.__resolve`・`__open`・`__accept`・`__read`・`__read_into`・`__write`・`__open_ctx`・`__accept_ctx`・`__read_ctx`・`__read_into_ctx`・`__write_ctx`・`__write_vectored`・`__write_vectored_ctx`・`__open_unix`・`__open_unix_ctx`・`__accept_unix`・`__accept_unix_ctx`・`__send_file`・`__close`・`__option`・`__classify`（std の `Net` 以外から参照すると `E1022`）、そして `src/runtime/net.c` です。IR が `@tsuzuri_net_` を宣言したときだけ native の runtime に連結され、アドレスの関数だけのプログラムは runtime も import も持ちません。既定の wasm32（と `--wasm-host wasi`）でソケットに到達するビルドは `E2000`（`--wasm-feature net` の例外は下記）、macOS・Linux・Windows 以外の native（ホストと、`--target` で名指しした FreeBSD・Android・iOS）は `E2002`、`--freestanding` は `E2000` です。macOS・Linux は POSIX のソケット、Windows は Winsock（`WSAStartup` は最初の呼び出しで一度だけ、`closesocket`・`WSAPoll`・`ioctlsocket`、`ws2_32` をリンク）で動かします。

**削除した `_async` の操作（TZ13）。**`connect_async`・`accept_async`・`read_async`・`write_async`・`recv_from_async`・`send_to_async`・`bind_async`・`bind_udp_async`・`close_async`・`close_listener_async`・`close_udp_async`・`shutdown_async` の 12 関数は、`Async` とともに削除しました。書くと `E1040`（`removed_net_async`、`'Net.connect_async' was removed`、help は `call Net.connect (and the others without '_async') in a tzroutine; it waits without stopping other tzroutines`）です。tzroutine の中で同期版を呼べば、待つのはその tzroutine だけです。監視のスレッド、`Net.__watch`・`__unwatch`・`__connect`・`__names`・`__send`、`net.c` の `tsuzuri_net_watch`・`connect`・`unwatch` もなくなりました。書き換えの例は [非同期計算（Async）](#非同期計算async) にあります。

**wasm32（Node.js）。**`--wasm-feature net` は、wasm32 の object・LLVM IR・WASM と `--emit bindings-js` だけで使え、`--wasm-feature jspi` が要ります（threads・`--wasm-host`・wasm64・native との併用は `E2000`）。IR の `tsuzuri_net_*` の宣言のうち到達したものだけに、`"wasm-import-module"="tsuzuri_net"` と `"wasm-import-name"` を付けて import にします。`net.c` は連結しません。`--emit bindings-js` のグルーは、`node:net`・`node:dgram`・`node:dns` で 11 個の import（`resolve`・`open`・`accept`・`read`・`read_into`・`write`・`try_accept`・`try_read`・`close`・`option`・`classify`）を実装します（TZ13 で `_async` の操作のための `names`・`send`・`watch`・`unwatch`・`connect` を削除し、E22 で `read_into`・`option` を追加しました）。世代検査付きのハンドルの表、`(kind << 32) | code` の状態、呼び出し全体の期限、時間制限 0 の「1 回だけ試す」は `net.c` と同じ約束です。待つ呼び出し（`resolve`・`open`・`accept`・`read`・`read_into`・`write`）は `WebAssembly.Suspending` でラップし、WebAssembly のスタックを中断します。`option` は `socket.setNoDelay` を同期的に呼び出して現在の `TCP_NODELAY` 状態を保持・返却します。時間制限 0 の `accept`・`read` は、`.wasm` の中で実行時にその値を見て、中断しない普通の import の `try_accept`・`try_read` へ分けます。この分岐を使ったのは TZ13 で削除した `_async` の操作の最初の試行で、`std/Net.tz` の同期版は時間制限 0 で呼びませんが、同期版の IR と import を変えないために残しています。グルーの import は、Node.js が投げた例外をその呼び出しの状態にして返し、例外がモジュールへ届くことはありません。ソケットに到達しないモジュール（`llvm::reaches_net`。IR に `@tsuzuri_net_` の宣言が出るかどうかと同じ基準）は、`--wasm-feature net` を付けても `--wasm-feature jspi` だけのグルーになります。ブラウザーには生の TCP も UDP もないので、Node.js の組み込みモジュールがない環境では `load` が失敗します。ネイティブとの違いは、listener の `SO_REUSEADDR` が Node.js の既定に従うこと、`shutdown` の `Read` が OS の `SHUT_RD` を呼ばず以後の `read` を EOF にすること、`write` の期限が積んだデータの送信を取り消さないこと、`close` が受け取ったデータを送り終えてから閉じ、それまでプロセスが終わらないこと、UDP のデータグラムのポート 0 宛てが `EINVAL` になること、UDP の送信が 1 回につき 1 つのデータグラムで、`send_to` はその送信自身の結果（OS が断る大きさなら `EMSGSIZE` など。64 KiB を超えるものはグルーが先に `EMSGSIZE` にします）を待って返し、受信には送信の失敗が現れないこと、UDP のソケットの `close` が Node.js の終えていない送信を終えてから閉じること、`accept` した接続の相手のアドレスが接続の届いた時点のもので、相手が `accept` の前に RST で切っても残ること、エラー番号が Node.js の `os.constants.errno` に libuv だけが名前を付けるもの（`EHOSTDOWN` など）を足した表であること、待っていないソケットはプロセスを生かさずインスタンスが捨てられるとすべて閉じること、読まれないまま届く UDP を 1 MiB と 4096 個、`accept` されない接続を 128 個までしか保たず、あふれた接続は RST で切ることです。`resolve` は、ASCII 以外のバイトを含む host を全ターゲットで `InvalidInput` にします（Node.js の `dns.lookup` が IDNA で変換するため）。検証は macOS の Node.js 24 の loopback（`127.0.0.1` と `::1`）です。Linux と Windows の Node.js、ブラウザーは未検証です。

### バッファ付きストリーム I/O（BufIo・ByteStream）

オプトイン標準モジュール `BufIo`（および型クラス宣言モジュール `ByteStream`）は、固定長の再利用 `[ubyte]` バッファ上で先読み・デリミタ走査・定長読み取りを行う `BufIo.BufReader<'r>` と、小サイズ書き込みの集約（コアレッシング）および大チャンクの直接送信を行う `BufIo.BufWriter<'w>` を提供します（E24）。単相化される型クラス `ByteStream.ByteRead<'r>`（`read_into :: ref mut [ubyte..] -> ref mut 'r -> Result<i64, Os.Error>`）および `ByteStream.ByteWrite<'w>`（`write_some :: ref [ubyte] -> ref mut 'w -> Result<i64, Os.Error>`、`flush_stream :: ref mut 'w -> Result<unit, Os.Error>`）によって抽象化されており、仮想呼び出しオーバーヘッドはゼロです。

標準インスタンスは `File.Handle`、`Net.TcpStream`、呼び出しごとのミリ秒タイムアウトを保持する `BufIo.TcpTimeout`（`tcp_with_timeout :: Maybe<i64> -> Net.TcpStream -> TcpTimeout`）、インメモリ読み取り用の `BufIo.Cursor`（`cursor :: [ubyte] -> Cursor`、および分割受信を再現する単体テスト用の `chunked_cursor :: i64 -> [ubyte] -> Cursor`）、ならびにインメモリ書き込み用の `Vec<ubyte>` に対して提供されます。利用者定義の型にも `ByteStream.ByteRead`／`ByteStream.ByteWrite` インスタンスを実装できます。インメモリ型または `File.Handle` のみを使用するプログラムでは `@tsuzuri_net_*` に到達しないため、既定の `wasm32` や `--wasm-host wasi` でも余分なインポートやネットワーク権限は発生しません。

すべての公開関数は D-59 の対象末尾規約に従い、`BufReader`・`BufWriter`・`Cursor`・`TcpTimeout`・`Error` を最後の引数に取ります。エラー型 `BufIo.Error` は `IoError of Os.Error`・`UnexpectedEof`・`LimitExceeded`・`WriteZero` の 4 バリアントを持ち、`Display` と `Err` を実装します（`BufIo.os_error` で `IoError` から `Maybe<Os.Error>` を抽出可能）。

| 区分 | 主な API |
|---|---|
| 構築・容量 | `reader :: 'r -> BufReader<'r>`、`reader_cap :: i64 -> 'r -> BufReader<'r>`、`writer :: 'w -> BufWriter<'w>`、`writer_cap :: i64 -> 'w -> BufWriter<'w>`（既定容量はいずれも 8,192 バイト、`capacity < 1` はトラップ）、`rcap`、`wcap`、`pos`、`rem` |
| ゼロコピー先読み | `buffered :: ref BufReader<'r> -> ref [ubyte]`、`consume :: i64 -> ref mut BufReader<'r> -> unit`、`fill :: ByteRead<'r> => ref mut BufReader<'r> -> Result<i64, Error>`、`fill_more :: ByteRead<'r> => ref mut BufReader<'r> -> Result<i64, Error>` |
| 読み取り | `read_into :: ByteRead<'r> => ref mut [ubyte..] -> ref mut BufReader<'r> -> Result<i64, Error>`、`read_byte :: ByteRead<'r> => ref mut BufReader<'r> -> Result<Maybe<ubyte>, Error>`、`read_exact :: ByteRead<'r> => ref mut [ubyte..] -> ref mut BufReader<'r> -> Result<unit, Error>`、`read_until :: ByteRead<'r> => ubyte -> i64 -> ref mut Vec<ubyte> -> ref mut BufReader<'r> -> Result<i64, Error>`、`read_line :: ByteRead<'r> => i64 -> ref mut Vec<ubyte> -> ref mut BufReader<'r> -> Result<bool, Error>` |
| 書き込み・フラッシュ | `wlen :: ref BufWriter<'w> -> ref [ubyte]`、`write_byte :: ByteWrite<'w> => ubyte -> ref mut BufWriter<'w> -> Result<unit, Error>`、`write_some :: ByteWrite<'w> => ref [ubyte] -> ref mut BufWriter<'w> -> Result<i64, Error>`、`write_bytes :: ByteWrite<'w> => ref [ubyte] -> ref mut BufWriter<'w> -> Result<unit, Error>`、`flush :: ByteWrite<'w> => ref mut BufWriter<'w> -> Result<unit, Error>` |
| 内部ストリーム操作 | `rinner`、`rinner_mut`、`into_rinner`、`winner`、`winner_mut`、`into_winner :: ByteWrite<'w> => BufWriter<'w> -> Result<'w, (Error * BufWriter<'w>)>`、`into_wparts :: BufWriter<'w> -> ('w * [ubyte])` |

- **先読みとバッファ圧縮**: `fill` は未消費バイトが残っていれば下位ストリームを読まずにそのバイト数を返し、空のときのみ 1 回読み込みます（EOF は `Ok 0`）。`fill_more` は未消費スライスを `Array.copy_within` で先頭へ詰めた上で空き領域へ 1 回追記読み込みし、追加されたバイト数を返します（未消費データでバッファが満杯のときは `Error LimitExceeded`、EOF は `Ok 0`）。下位ストリームがタイムアウト等の `IoError` を返した場合も、既存の未消費データは先頭に無傷で保持されます。
- **上限付きデリミタ走査と改行処理**: `read_until delimiter max_bytes output reader` は SIMD の `Bytes.find` でバッファを走査し、区切りバイトを含む最大 `max_bytes` バイトを `output` へ追記します。`max_bytes` 以内に区切りバイトが現れない場合は `max_bytes` バイトのみを消費・追記して `Error LimitExceeded` を返し、後続バイトは欠落や重複なく `reader` 内に保持されるため、無制限入力によるメモリ枯渇を防止します。`read_line max_bytes output reader` は `\n` およびチャンク境界を跨ぐ `\r\n` を末尾から除去し、空行・改行なしの最終行を含む行読み取り成功時は `Ok true`、直ちの EOF では `Ok false` を返します。
- **部分書き込みと明示的フラッシュ契約**: `write_bytes` は空き容量に収まる書き込みをシステムコール 0 回のメモリコピーのみで集約し、バッファ容量以上のチャンクは既存バッファをフラッシュした後に中間コピーなしで下位シンクへ直接送信します。フラッシュ中に下位の `ByteWrite.write_some` が `Ok n`（`0 < n < 残長`）を返したのち後続呼び出しでエラーまたは `Ok 0`（`WriteZero`）を返した場合、`BufWriter` は確認済み `n` バイトを除いた未送信末尾バイト列を先頭へ詰めて保持します（ただし `File.Handle`・`Net.TcpStream`・`BufIo.TcpTimeout` の標準インスタンスは全量送信プリミティブ `File.write_slice`／`Net.write_slice` に委譲するため、1 回の呼び出し途中で OS エラーや `TimedOut` が発生した場合は送信済みプレフィックス長が報告されず、再フラッシュすると送信済みバイトが重複しうるためストリーム異常として扱ってください）。`BufReader`・`BufWriter` は `Drop` を実装しないため、`IO` コンピュテーション式の `let!` 継続を跨いで保持でき、スコープ終了時の暗黙フラッシュで書き込み失敗やタイムアウトが握り潰されることもありません。終了時は必ず `BufIo.flush` または失敗時に未送信データ付き `BufWriter` を回収できる `BufIo.into_winner` を明示的に呼び出してください。

## トラップ位置

`tsuzuri run` サブコマンドはトラップ位置の追跡をデフォルトで有効化しており、トラップ発生時に失敗理由、ファイルパス、行番号、および列番号を `E2005` 診断として正確に報告します。
`tsuzuri build` はデフォルトではバイナリサイズを最小化するため位置情報を含めませんが、`--trap-info` オプションを指定することで、ネイティブ環境における標準エラー出力レポーター、または WASM 環境におけるゲッター関数をバイナリに追加できます。
成果物バイナリの同一ディレクトリに `<output>.trap.json` という単一の JSON ファイルが出力され、`--emit llvm` やオブジェクトファイル出力モードにおいても同一の対応テーブルが生成されます（なお、`check` や `header` コマンドとの併用は拒否されます）。
WASM 環境では外部インポートを追加することなく、トラップ発生後に `instance.exports.tsuzuri_trap_site()` から取得したサイト ID をサイドテーブルと照合することで、正確なソース位置を特定できます（取得される ID は直近に発生したトラップ情報であり、通常の正常呼び出しの開始時にリセットされることはありません）。

macOS のネイティブの実行ファイル（`build --emit exe`・`run`、および `--emit app` のバンドルの中の実行ファイル）は、標準エラーに書いても誰も読めないときに限り、報告を unified logging（`os_log`）へ送ります（M19）。報告を書く直前に、そのプロセスで初めてなら標準エラー（fd 2）を 1 回だけ調べて結果を覚え、`fstat(2)` が `EBADF` で失敗する（閉じている）か、fd 2 が `/dev/null` と同じ文字デバイスのとき（Finder・Dock・`open`・launchd から起動したプロセス）は、標準エラーへ書く代わりに 1 件の記録を送ります。subsystem は `dev.tsuzuri.runtime`、型は `Error`、文は報告の文から末尾の改行を 1 つ除いたもので、伏せません。category は、`--trap-info` のトラップの行、`main` の後に呼ばれたコールバックの報告、無い `@weak` の関数の報告、スタックのあふれ（`trap: stack overflow`）が `trap`、tzroutine のランタイムの報告（デッドロック、閉じた `Channel` への送信、負の `WaitGroup` の数など）と CPU の版の選択の失敗が `runtime` です。記録は `/usr/bin/log show --predicate 'subsystem == "dev.tsuzuri.runtime"' --last 5m` か Console.app で読めます（`OS_ACTIVITY_MODE=disable` などで OS が記録しないプロセスでは何も残りません。およそ 1 KB を超える文は OS が切りますが、Tsuzuri の報告はそれより短いです）。それ以外の標準エラー（端末・パイプ・ファイル・ソケット、`fstat` のほかの失敗）へ書くバイト列と順序、終了コード、トラップの終わり方（`SIGTRAP`・`abort()` の `SIGABRT`）は変わりません。`tsuzuri run`・`test`・`bench` は子の標準エラーをパイプで受けるので、`E2005` と報告は今までどおりです。トラップの位置の行は、今までどおり `--trap-info`（と `run`）のときだけ出ます。`--emit object`・`shared`・`llvm`・`bitcode` の出力、`tsuzuri test`・`bench` の実行ファイル、Linux・Windows・WebAssembly は変わりません（object や共有ライブラリを埋め込むホストが、自分の標準エラーを扱います）。`--overflow-report` の警告、`Debug.print`、`IO.*`、`TSUZURI_TRAP_REPORT` のファイルの行はこの送り先の対象外です。環境変数・CLI のオプション・manifest のキーは増えず、切り替えは自動です。

トラップ種別として、`assert` の失敗、整数のゼロ除算、符号付き除算のオーバーフロー、配列（固定長配列とスライスを含む）・リストの添字範囲外アクセス、メモリ確保サイズの不正・確保失敗、`range` におけるステップ幅 0、およびパターンマッチの不一致を明確に区別して報告します。確保失敗（WASM では 16 MiB など、上限に達したヒープ）は、`--wasm-feature threads` のモジュールでも `allocation failed` です。
整数除算においてはゼロ除算判定が先行して実行されます。文字列の長さ上限超過、Unicode デコードエラー、Debug 出力処理、およびソフトウェア数値演算ルーチン内部での障害もすべて追跡報告の対象となります。
正常実行パスにおいてレポーター関数の呼び出しや現在位置のグローバル変数への書き込み（カレントサイトの更新）を行うことは一切なく、内部ヘルパー関数に対して ID を引数経由で受け渡すのみであるため、実行時オーバーヘッドは極めて軽微です。

## 整数の折り返しの報告

整数の `+`・`-`・`*`・`**`・単項 `-` が溢れて折り返すことは言語の意味で、変わりません（A23）。`build`・`run` の `--overflow-report`（`test` は既定）は、範囲の証明（PR02 の `RangeFacts`）でその型の意味（符号付きは `nsw`、符号なしは `nuw`）で溢れないと示せない演算の前に、同じ演算のオーバーフローフラグを求める検査を足し、溢れたら地点を記録して、元の演算をそのまま実行します。値・トラップ・終了コードは計装の有無で同じです。対象はルートパッケージのソースの関数・ラムダ・テストとファイルのトップレベルのコードの演算と `Add.add` などの直接の呼び出しで、`@checked` の中、`Int.*` の組み込み関数、シフト・ビット演算・`as`・浮動小数点・decimal・SIMD、`for` の範囲ループの内部の増分、コンパイル時の評価、標準ライブラリ・依存パッケージ・コンパイラが作る補助関数・ベンチは対象外です。`**` は式 1 つが 1 地点で、末尾呼び出しの引数の演算はその引数の式が地点です。
地点は（ソース、範囲、演算、型）で決まり、特殊化した複本は同じ地点を共有します。native は、地点が初めて溢れたときに `warning: integer overflow wrapped at <パス>:<行>:<列> (<型> <演算>)`（行と列は演算子の位置）を標準エラーへ書き、100 地点のあとは `warning: integer overflow reports stop after 100 sites` を 1 回だけ書きます（Windows の native では標準エラーの OS ハンドルへ `WriteFile` で直接書き、ハンドルが無いまたは書き込みに失敗したときはデバッガー出力 `OutputDebugStringW` へ送り、POSIX の native では標準エラーへ書けない場合は破棄します。いずれも計算結果の値・標準出力・トラップ・終了コードは変わりません。W32）。WebAssembly は import を足さず、地点ごとの 1 byte を立てて `tsuzuri_overflow_count()`・`tsuzuri_overflow_hit(i)` を export し、`<output>.overflow.json`（`version`・`sites` の `id`・`operation`・`type`・`path`・`span`・`message`）を書きます。`run --json` は、成功したプログラムの報告を `W2001`（kind `integer_overflow_wrapped`、`path`・`span` 付き）に変えます。報告は改行で終わっていない出力の続きにもなりうるので、`run --json` と `tsuzuri test` は行の中の最後の報告の始まりを探し、`run --json` はその前の byte をそのまま 1 行にします。WebAssembly のテストがエンジンのスタックの上限（Node の `RangeError`）で止まっても、テストは失敗し、それまでの報告は出ます。地点は 65,536 までで、超えると `E1017`（`too_many_overflow_sites`）です。`--freestanding`、`--emit header`・カーネル・バインディングとの組み合わせは `E2000` です。
位置情報を付与しない場合の生成 IR は従来と完全に同一であり、ネイティブおよび WASM の公開 ABI シグネチャを変更することもありません。
`-Os`・`-Oz`（サイズ重視の最適化。IR は `-O3` と同じで、native の関数値の inline 属性だけが外れる）、`--strip`、`--wasm-opt` を付けても、トラップの種別・報告・`<output>.trap.json`・`tsuzuri_trap_site` は変わりません。
`run --json` 実行時の失敗においては、子プロセスの標準エラー出力を JSON 診断メッセージ内部に適切に格納し、生のトラップログがコンソールを汚染するのを防ぎます（正常終了時の標準出力・標準エラー出力は従来どおりリアルタイム転送されます。なお、本機能は例外スタックアンワインド機構を提供するものではありません。呼び出しの連鎖は次の「トラップのバックトレース」です）。

WASM ホスト環境においては、同梱の JavaScript 実装 `src/runtime/trap-boundary.mjs` に用意された `createBoundary(module, { imports, sites })` を利用することで、エクスポート関数の呼び出しを 1 回ごとに安全な境界で保護できます。
`call(name, ...args)` の呼び出しは、成功時には `{ ok: true, value }` を返し、`WebAssembly.RuntimeError` が発生した場合は `{ ok: false, trap: { reason: "trap", site, kind, path, line, column } }` を返します。
詳細情報（`kind`、`path`、`line`、`column`）は、サイドテーブル `sites`（`<output>.trap.json` 内のデータ）に対応する ID が存在する場合にのみ付与されます。
スタック枯渇（V8 の `RangeError`、SpiderMonkey の `InternalError`）は `reason: "stack"`、`site: 0` として報告されます。なお、ホストインポート関数自身がスローした例外は、同一オブジェクトのままホスト側へ再送出されます。
Tsuzuri はトラップ時にスタックアンワインドを行わないため、例外が発生したインスタンス内部のヒープやシャドウスタックは不完全な状態のまま残存します。境界ラッパーはそのインスタンスを二度と再利用せず、次回の `call` 実行時には同一モジュールから新しくインスタンスを再生成します。
古いインスタンスの生ポインタ、`memory.buffer` の TypedArray ビュー、および未解放の所有結果バッファは無効化されるため、所有結果は次回の `call` を呼び出す前にホスト側で複製したうえで `tsuzuri_free` で解放してください。
なお、マルチスレッド（threads）モジュールはこの境界ラッパーでは拒否されます（スレッドプール全体の単位で管理され、ワーカーが障害を起こした場合はプール全体が再利用されずに破棄されます）。

### トラップのバックトレース

`--trap-info` で作る macOS・Linux のネイティブの実行ファイル（`build --emit exe --trap-info`・`run`・`script`・REPL）では、生成するすべての関数が frame pointer を保ち（各 `define` の `"frame-pointer"="all"`）、`@tz.trap.report` は位置の行を書いたあと `src/runtime/backtrace.c` の `tsuzuri_trap_backtrace(site)` を呼びます。環境変数 `TSUZURI_TRAP_REPORT` が空でなければ、フレームレコードのチェーン（各 record は pipe への `write` を通して読むので、読めないアドレス（未割り当て・`PROT_NONE`）では fault せずに止まる）をたどり、`tz-trap/1 <site> <slide> <truncated> <address>…` の 1 行（`\n` で終わる ASCII、1,024 byte 以内）を `open(O_WRONLY|O_CREAT|O_APPEND, 0600)` と 1 回の `write` で追記します。`<slide>` は読み込み位置とリンク時の位置の差（macOS は `_dyld_get_image_vmaddr_slide(0)`、Linux は `dl_iterate_phdr` の最初の `dlpi_addr`）、`<address>` は戻りアドレス（最も内側が先、`tz.trap.report` 自身への戻りは含めない）で最大 32 個、それを超えたら `<truncated>` が `1` です。チェーンは、戻りアドレスが 0、record が読めない・8 byte 境界でない、次の frame pointer が現在の record 以下、32 個に達した、のどれかで止まります。変数がなければ何もせず、標準エラーの出力は変わりません。ヒープは使いません。`--trap-info` なしのビルドと、実行ファイル以外の出力（`--emit object`・`shared`・`llvm`・`bitcode`、WebAssembly）は 1 byte も変わりません。

`tsuzuri run` は子にこの変数を設定し、子が失敗したら報告の最初の行を読んで、`llvm-symbolizer`（`TSUZURI_LLVM_SYMBOLIZER`。`--obj=<実行ファイル>`、macOS の `-g` は `<実行ファイル>.dwarf`、`--output-style=JSON --inlining --functions=linkage`、各アドレスは `address − slide − 1`）を 1 回だけ起動して名前と行を引き、`E2005` に `trap` を付けます。人間向けには主の位置の引用のあと frame ごとに `  at <関数>` か `  at <関数> (<パス>:<行>:<列>)` を出し、打ち切ったら `  ... (more frames omitted)` を足します。symbolizer が起動できない・失敗した・JSON が読めないときはエラーにせず、frame の行の代わりに `  note: frames are not resolved; install llvm-symbolizer or set TSUZURI_LLVM_SYMBOLIZER` の 1 行を出し、JSON の `frames` はアドレスだけです。`--json` の `trap` は既存のキー（`kind`・`related`・`help`・`fixes` などを含む）の後ろの最後のキーで、`kind`（`TrapKind::description()`、`.trap.json` の `kind` と同じ文字列。スタック枯渇は `stack overflow`）・`site`（スタック枯渇は 0）・`frames`（`function`・`path`・`line`・`column`・`address`。`address` は常にあり、戻りアドレス − slide の `"0x…"`）・打ち切ったときだけの `truncated` です。`trap` は、子が失敗し、トラップの位置（標準エラーの位置の行か報告の `site`）か `trap: stack overflow` が分かったときだけ付き、`E2005` の既存のメッセージ・位置・終了コードは変わりません。

関数名の扱い: `tz.fn.<名前>` と `tz_<名前>`（`export def` の入口。プログラムの export の名前だけ）は接頭辞を外し、末尾の `.$mono.<数>`・`.cold.<数>`・`.cpu.<名前>` を外します（ラムダは `$lambda.3` のまま）。`tz.specialized.<数>` はそのままです。`tz.apply.`・`tz.env.`・`tz.closure.`、`tsuzuri_main`・`main`・C のランタイムは出しません。inline された関数は 1 つの戻りアドレスに複数の名前があり、内側から順にすべてを frame にします。連続する同名の 2 frame のうち `.cold.` の部分は捨てます。`-O3` では関数が入口へ inline されるので、名前のある frame は 0 個です。トラップした子が起動した孫プロセスが変数を引き継いで先に書くことがあり、`run` は最初の行を使います（既知の制限）。`tsuzuri test`・`bench` の実行ファイル、Windows、スタック枯渇の frame は対象外です。WebAssembly では `createBoundary` の `frames: true` が `error.stack` の wasm の frame を `{ function?, index, offset }` にします（名前は `-g` の name section のときだけ）。

### トラップ隔離（`Domain`）

opt-in の std モジュール `Domain`（`std/Domain.tz`）の `Domain.run :: (unit -> 'a) -> Result<'a, Domain.Failure>` は、`body ()` をトラップ隔離ドメインの中で呼び、値が返れば `Ok`、中（呼ぶ関数を含む）でトラップしたら実行を捨てて `Error (Failure { site, kind, message })` を返します。`site` は `.trap.json` の `id`、`kind` は `TrapKind` の番号（`tsuzuri_trap_info.kind` と同じ。下の表）、`message` は `<理由> at <パス>:<行>:<列>`（位置の表を持たない実行ファイル、つまり `bench` と契約の行のないプログラムの `tsuzuri test` では `<理由>` だけ）です。領域は `src/runtime/trap.c` の `tsuzuri_domain_run(thunk, context, info)` で、呼び出したスレッドのフレームのチェーンに自分の frame を積んで入ります（境界・item・領域の jump はすべて信号マスクを保存しない形で、macOS は `sigsetjmp(env, 0)`／`siglongjmp`、glibc・musl・Windows は `setjmp`／`longjmp`）。トラップは `@tz.trap.report` の先頭の `tsuzuri_trap_raise` で最も内側の frame へ jump し、領域の中で追跡した block（`@tz.alloc` は `tsuzuri_tracked_malloc`）をすべて解放します。成功すると残った block（結果が持つもの）は外側の境界か領域の owner へ移り（`tz_domain_hand_over`）、外側がなければ普通の block になります。`free`・`realloc` はフレームのチェーンを内側からたどって block を追跡する owner を探します（`tz_untrack_chain`）。領域は境界（`tsuzuri_boundary_run`）・ほかの領域の中に入れ子になり、境界の中の領域のトラップは境界の block に触れません。`tsuzuri_boundary_hooks.abandon` は呼びません。スタックアンワインドはなく、`Drop`・`finally` は走りません。

安全性は呼び出し地点の検査（`E1038`、`src/domain_rules.rs`）に依ります。呼び出しごとに順に、`Domain.run` を引数 1 つで直接呼んでいる（`domain_not_called_directly`）、引数がラムダか `pure def` の名前（`domain_argument_not_closure`）、捕捉した変数の型（`ref` は 1 段外す）がプレーンデータ（A19 の `own` 引数と同じ規則。`domain_capture_not_plain`）、本体が A19 の効果の源に到達しない（`domain_body_not_pure`。`Domain.run` 自体も不純で、入れ子は拒否）、結果型がプレーンデータ（`domain_result_not_plain`）を調べ、最初の違反だけを報告します。ターゲットの検査（`domain_target_unsupported`）は `build`・`run`・`test`・`bench` が行い、`--target wasm32`・`wasm64`、`--freestanding`、`--allocator host`・`counting`・`small`（`Alloc` で確保数を読むテストが自分で選ぶ計数の allocator を含む）、`--trap-mode return` のない `--emit llvm` を拒否します（`check` と LSP はターゲットを見ません。Windows ネイティブでは実行ファイル・共有ライブラリ・`run`・`test`・`--trap-mode return` 付き `--emit llvm` で利用でき、`Domain.Failure.message` が `cpu.c` の UTF-8 カーネルを参照するため Windows COFF の `--emit object` は `E2002` となります。W35 Phase 2）。extern の関数へ関数値を渡す（コールバックのある）プログラムは、`--trap-mode return` と同じく `E2000`（`option_conflict`）です。`argument |> Domain.run` は呼び出しと同じに扱います。名前で渡す関数は `pure def` だけで、ジェネリックな `def` の実体も純粋でなければ規則 1 です。`Domain.run` を呼ぶプログラムは `--trap-mode return` と同じ追跡付きのヒープとトラップの経路で作り（`emit_trap_mode`。`tsuzuri_try_` は足さない）、実行ファイル・object・shared・bitcode に `trap.c` を埋め込み、codegen unit に分けません。`Domain` を書かないプログラムの IR は変わりません。隔離対象外: スタック枯渇、停止しない計算、確保量の上限、領域の外のトラップ。

`TrapKind` の番号（`Failure.kind`、`tsuzuri_trap_info.kind`。site は `1 + n × 18 + kind`）: 0 `assertion failed`、1 `integer division by zero`、2 `integer division overflow`、3 `index out of bounds`、4 `allocation size overflow`、5 `allocation failed`、6 `range step is zero`、7 `non-exhaustive match`、8 `pattern mismatch`、9 `string length overflow`、10 `numeric runtime trap`、11 `wasm runtime trap`、12 `invalid Unicode encoding`、13 `debug output failed`、14 `stack overflow`（隔離対象外のため `Failure` には現れない）、15 `unhandled OverflowException: arithmetic operation resulted in an overflow`、16 `contract requires failed`、17 `contract ensures failed`。

### トラップ時のクリーンアップ

| 事象 | 境界なし | `Domain.run` の中 | `tsuzuri_try_*` の中 |
| --- | --- | --- | --- |
| 利用者の `Drop` | 走らない | 本体が `Drop` 型の値を持てない（A19） | 走らない |
| `try … finally` | 走らない（`try` は `OverflowException` だけを扱う） | 走らない | 走らない |
| 標準出力 `IO.puts` | トラップの前の行は残る（毎回 `fflush`） | 本体が書けない | 残る |
| `File` の書き込み | 書いた分は残る（1 回ごとに `write`） | 本体が書けない | 残る |
| ロック（`Mutex.with_lock`） | プロセスごと終わる | 本体が取れない | 境界が `tsuzuri_boundary_hooks.abandon` でその呼び出しが取ったロックだけを解放する |
| ヒープ | OS が回収する | 領域の中の block をすべて解放する。成功なら結果の block が残る | 境界の中の block をすべて解放する。成功なら結果はホストの物 |
| `Parallel.*` | プロセスごと終わる | すべてのチャンクを呼び出したスレッドで添字の順に走らせる。チャンクのトラップは `Error` | すべてのチャンクを呼び出したスレッドで添字の順に走らせる。チャンクのトラップは status 1 |
| stack | プロセスごと終わる | 捨てる | 捨てる |

`E2005` の `trap.kind` と `.trap.json` の `kind` は同じ文字列（`TrapKind::description()`）です。知識グラフの facts の `trap_sites[].kind` は別の snake_case の語彙で、対応は `assert`↔`assertion failed`、`unreachable`↔`non-exhaustive match`、`integer_division_by_zero`↔`integer division by zero`、`integer_division_overflow`↔`integer division overflow`、`bounds_check`↔`index out of bounds`、`range_step_zero`↔`range step is zero`、`overflow`↔`unhandled OverflowException: arithmetic operation resulted in an overflow` です。

ネイティブ環境の `tsuzuri run` および `tsuzuri test` は、子プロセスがトラップ報告を出力することなく SIGSEGV や SIGBUS シグナルによって突然終了した場合、深い再帰によるスタック枯渇の可能性が高いと推定し、`E2005` またはテスト失敗の理由として報告します（これは親プロセスによる外部シグナル推定です）。

一方、関数が直接の呼び出しによって自分自身へ再帰するプログラムのネイティブ実行バイナリ（`build --emit exe`、`run`）は、スタック枯渇を自律的に検知して報告する機構を備えています。POSIX ではプロセス起動時にメインスレッドへ（tzroutine のスケジューラーのスレッドへは、その起動時に）`sigaltstack`（代替シグナルスタック）と SIGSEGV／SIGBUS ハンドラを登録し、フォールトアドレスがスタック下端の監視領域（ガードウィンドウ、または tzroutine のスタックのガード）に含まれている場合は、標準エラー出力に `trap: stack overflow` を出力して安全に `abort()` します（監視領域外のフォールトは OS のデフォルト動作へ委ねられます）。Windows のネイティブ実行バイナリ（W07・W28）では、起動時に first-chance のベクター化例外ハンドラー（VEH）と `main` スレッドの `SetThreadStackGuarantee(64 KiB)`（さらに `Routine.with_locked_thread` で初回固定する予約 256 KiB 以上のファイバーにも 64 KiB 保証。例外の `CONTEXT` が 1 ページを超える x64 の機械、つまり拡張状態に AMX を含む機械では、すべての tzroutine のファイバーに `CONTEXT` + 1 ページの保証）を設定し、`STATUS_STACK_OVERFLOW` を捕捉して `trap: stack overflow` を出力したのち `RaiseFailFastException`（終了コード `0xC00000FD`）で終了します。ドライバーの `run` はこのメッセージを検知して `E2005`（`stack overflow: the stack was exhausted by deep recursion`）として明快に報告します。なお、末尾再帰（LLVM によってループ化されたもの）やオブジェクトファイル、`--emit llvm`、`tsuzuri test` のテスト実行ファイルはハンドラを持ちません。

ネイティブオブジェクトや共有ライブラリを外部から呼び出すホスト環境は、`--trap-mode return` オプション（ネイティブ向けの `--emit object`、`shared`、`llvm`、`header`、`bindings-*` で有効。`--trap-info` を内包）を指定することで、各エクスポート関数 `tz_<name>` に加えて、エラー復帰用の `int32_t tsuzuri_try_<name>(tsuzuri_trap_info *trap, <結果格納先ポインタ>, <引数列>)` を生成させることができます。戻り値は `0`（正常成功）、`1`（トラップ発生。`trap->site` にトラップ ID、`trap->kind` に `TrapKind` の値が格納される）、`2`（同一スレッドで既に別の境界呼び出しが実行中であり再入不可）となります。トラップが発生した際、その呼び出しの最中に確保されたヒープメモリは境界によって一括解放され（デストラクタは実行されず、ランタイムはコールバック呼び出し前にロックを手放します）、ホスト側が所有する正常終了時の結果バッファのみが安全に残存します。境界の中の `Parallel.*` は、ワーカー tzroutine を使わず、すべてのチャンクを呼び出したスレッドで添字の順に走らせるので、チャンクのトラップはその呼び出しのステータス 1 になります（結果は境界の外と同じですが、並列には走りません）。その呼び出しが `Mutex.with_lock` で取ったロックは、トラップのあとで解放されます。Windows COFF の `--emit object` は埋め込む C ランタイムが `trap.c` 単独の場合のみ生成可能であり、tzroutine・CPU・IO・Net・OS ランタイムを伴う場合は `E2002` となります（`--emit shared` の DLL や `--emit llvm` では利用可能です。`--emit llvm` の経路でホストがリンクする `src/runtime/trap.c` は Clang でコンパイルします。W35 Phase 1）。なお、extern のコールバックを使用するプログラム、および `ObjC.pool` に到達するプログラム（M10。トラップが pop を飛ばします）との併用は `E2000` エラーとなります（公開 ABI である `tz_<name>` のシグネチャ自体は変更されません）。

ネイティブ環境においては、通常オブジェクトと境界付きオブジェクト 1 個を同一のホストプログラムへ混在リンクすることが可能であり（Windows COFF でも W39 の COMDAT 弱別名と W35 により混在リンク可能。ただし Windows COFF で `trap.c` を埋め込んだオブジェクト同士を 2 個以上同一ホストへリンクすると強定義シンボルの重複エラーとなります）、リンク順序にかかわらず公開アロケータとトラップ境界の実装が完全に一致します。確保されたメモリ領域は標準の `malloc` と互換性があり、成功時の結果データはどのスレッドからでも `tsuzuri_free` によって安全に解放可能です（別スレッドでの `tsuzuri_free` も実行中の境界の追跡から外してから解放します。GC80）。ホストの extern 関数が境界の内部で `tsuzuri_alloc` を用いて確保した所有バッファも、トラップ時の一括解放対象に含まれます。一方、通常オブジェクトや別スレッドの Tsuzuri 関数へ渡った所有バッファは境界の追跡から外れるため、トラップ後であっても境界に回収されません（トラップした呼び出しの間に確保されたまま残っていた結果バッファは境界が解放するため、ホストは使用できません）。拡張 ABI を使用する `--trap-mode` なしのネイティブ IR にも共通フックテーブルが組み込まれており、公開シグネチャ、ならびに WASM および Windows のデフォルトアロケータの挙動は変更されていません。

ビルド失敗時には既存の成果物バイナリおよび対応テーブルが安全に保護され、公開時のファイル rename が失敗した場合でもテーブル情報は確実に復元されます。ただし、2 つのファイルを跨ぐ OS レベルの完全な原子的トランザクションではないため、公開処理の真っ只中でシステム電源断などのプロセスクラッシュが発生した場合の完全な一括ロールバックは保証されません。
なお、リンク後に呼び出される compiler-rt や WASM の 128-bit 補助関数の内部トラップは位置追跡の対象外ですが、ソースコード上の整数除算ガードはそれらの関数呼び出しに先立って厳密に検査されます。

## デバッグ出力

`Debug.print :: Display<'a> => ref 'a -> unit` は、共有借用した対象値の文字列表現を出力し、所有権は呼び出し元に残します。
`Debug.trace :: Display<'a> => 'a -> 'a` は、値の所有権を受け取って文字列表現を出力した後に、受け取った同一の所有値をそのまま返却します（非 Copy な値であっても余分なクローン処理は発生しません）。
値の文字列化には通常の `Display.display` が使用され、デバッグ出力に伴う副作用は型システム上では区別されません。これはローカル開発時の手軽なデバッグを主目的とした最小限の API であり、本番環境向けの本格的なロギングフレームワークを代替するものではありません。
ネイティブ環境では標準エラー出力（stderr）へ UTF-8 テキストおよび改行を出力し、標準出力（stdout）へのエントリーポイント結果出力とは明確に分離されます。部分的な書き込みが発生した場合はループで継続し、書き込みの進行が停止した場合や I/O エラーが発生した場合は安全にトラップします。
UTF-16 文字列内に孤立サロゲートが含まれていた場合は、出力時の厳密な UTF-8 変換によってトラップを発生させます。なお、複数の tzroutine や `Parallel.*` のコールバックから同時に出力した場合の出力順序や、行単位での完全な不可分性（アトミック性）は保証されません。

WASM 環境におけるデバッグ出力は、デフォルトでは安全のために no-op（無処理）となりますが、引数式や `Display` の評価、および生成された一時文字列バッファの解放処理は確実に実行されます（式や Display の内部で発生したトラップが消去されることはありません）。
`build --debug-output` オプションを指定してコンパイルした場合に限り、コード内で Debug 関数に到達するパスが存在すれば、外部インポートとして `tsuzuri_debug.write(ptr, i64)` が追加されます。
従来のメモリのエクスポート構成は維持され、有効な Debug 呼び出しを含むバイナリでは明示的にもメモリがエクスポートされます。
ホスト環境側は、`instance.exports.memory` のバッファから呼び出し中に指定範囲の UTF-8 バイト列をコピーし、1 行のログとして改行を付加して出力します（呼び出し完了後にポインタ参照を不正に保持し続けてはなりません）。
Debug 関数が使用されていないプログラムであれば、本オプションの指定有無によって出力バイナリに差異が生じることはありません。なお、ネイティブビルドにおいて本オプションを指定しても既存の動作は変わらず、`check`、`fmt`、`test`、および C ヘッダー出力モードでの指定は拒否されます。
内部組み込み関数の `Debug.__print_string` は標準ライブラリの Debug モジュール専用であり、ユーザーコードからの直接呼び出しは `E1022` エラーとなります。

```javascript
let instance;
const imports = { tsuzuri_debug: { write(pointer, length) {
    const bytes = new Uint8Array(instance.exports.memory.buffer, pointer, Number(length)).slice();
    console.error(new TextDecoder("utf-8", { fatal: true }).decode(bytes));
} } };
instance = (await WebAssembly.instantiate(wasmBytes, imports)).instance;
```

## 言語内テスト

<!-- rule: CLI-006 --> <!-- rule: CLI-007 -->

`.tz` および `.tc` の宣言セクションにおいて、`test "テスト名" = 本体式` の構文でテストケースを直接記述できます（型クラス定義用の `.tt` および埋め込み標準ライブラリ内での記述は `E1018` エラーとなります）。
テスト名には正当な Unicode 文字列を指定でき、空文字列や同一モジュール内での重複したテスト名も許容されます（各テストは所属モジュールとソースコード上の宣言順インデックスによって一意に識別されます）。
テスト宣言に対して `private`、`export`、`rec` などの修飾子を付与することはできず、通常の関数名前空間に登録されることもありません。
テスト本体の式は `unit` 型を返す必要があり、通常の静的型検査および所有権検査を受けます（同一モジュール内の private ヘルパー関数を自由に呼び出すことが可能です）。

```text
test "adds numbers" = assert (1 + 2 == 3)
test "compares strings" =
    let expected = "ok"
    let actual = "ok"
    Test.equal expected actual
```

`tsuzuri check` や通常の `tsuzuri build` の実行時においてもすべてのテスト宣言が静的型検査を受けますが、テスト本体のコード、テスト専用のラムダ式、およびテスト専用に生成された特殊化関数が、本番用の通常ビルド成果物に混入・出力されることはありません。
アサーション関数として、`Test.equal` および `Test.not_equal`（シグネチャ: `Eq<'a> => ref 'a -> ref 'a -> unit`）、ならびに `Test.is_true`（シグネチャ: `bool -> unit`）が提供されています。
これらは被比較対象の値を消費せず借用で比較を行い、アサーション不一致時は通常の `assert` と同様に安全にトラップします（詳細な差分表示やカスタムアサーションメッセージの機能は現時点で未実装です）。

テストの実行には、`tsuzuri test <file|directory> [--filter TEXT] [--json] [-O0..-O3] [--target native|wasm32|wasm64|TRIPLE]` コマンドを使用します。
ディレクトリを入力として指定した場合はその直下のソースファイル群が読み込まれ、`Main.tz` の存在は必須としません。`--filter` オプションには `Module.テスト名`（階層モジュールでは `Geometry::Point.テスト名`）に対する部分一致文字列を指定します（一覧表示や実行結果のモジュール名表記もこの形式に統一されています）。
デフォルト設定はネイティブターゲット、`-O0` 最適化です（なお `--cpu`、`--emit`、`--output` オプションはテスト実行では使用できません）。ビルド機で動かせない native の `TRIPLE` のテストは、`TSUZURI_RUNNER`（空白で区切った前置コマンド。qemu-user や Rosetta の `arch -x86_64` など）を指定したときだけ、各テストの実行ファイルをそのランナーの下で起動します（指定がなければビルドの前に `E2000`、起動できなければランナーの名前を添えた `E2001`）。WASM ターゲットでのテスト実行には Node.js 環境が必要であり（wasm64 では memory64 に対応した Node.js 24 以降が必須、未対応環境では `E2002` エラー）、生成されるテスト用 WASM モジュールの外部インポートは空となります。
各テストケースはそれぞれ独立したサブプロセスとして隔離実行され、マシンの CPU コア数、上限 32、および実行対象テスト件数のうちの最小値の並列度で高速に並行実行されます（結果の報告はソースコード上の宣言順序に整列されて出力されます）。
実行中のトラップ発生、非ゼロの終了ステータス、および 30 秒のタイムアウト超過はテスト失敗と判定され、他のテストケースの実行はそのまま継続されます（タイムアウト時間を手動変更するオプションは現在用意されていません）。
テストランナーは子プロセスの標準出力を破棄し、標準エラーを読み取ります。失敗したテストが標準エラーに書いた内容（末尾の 64 KiB）は失敗理由の下にインデントして表示され、`--json` では失敗行の `output` フィールドに入ります（成功したテストの出力は表示しません）。
`--json` 指定時の実行結果は、標準出力にテストケースごとの 1 行 JSON と最終サマリーの 1 行 JSON が出力され、コンパイラ診断メッセージは標準エラー出力へと出力されます。1 件でもテストが失敗した場合、最初に失敗したテスト名の記述位置において `E2006` エラーが報告され、コマンド全体の終了コードは 1 となります。
すべてのテストが成功した場合、またはフィルタによって対象テストが 0 件となった場合は終了コード 0 となり、フィルタによって除外されたテスト件数は `ignored` カウントに計上されます。
`tsuzuri test` は既定で整数の折り返しの報告（`--overflow-report`。「トラップ位置」の後の「整数の折り返しの報告」）を有効にし、終了が成功でも報告の行（`warning: integer overflow wrapped at ...`）を書いたテストを失敗にします（A23）。失敗理由は最初の報告の文で、トラップ・`assert`・タイムアウトで失敗したテストの理由は変わりません。テストランナーは標準エラーを末尾 64 KiB とは別に走査して報告の行を最大 101 行（100 地点と打ち切りの行。1 行 4,096 バイトまで）集めるので、長い出力で報告が押し出されても合否は変わりません。`--allow-overflow` は失敗にせず、`ok` の行のあとに `  warning: ` で報告を出します。`--json` のテストの行は、報告があれば `failure`・`output` のあと `duration_ms` の前に `overflow`（文の配列）を持ちます。WASM のテストは、Node のランナーが `tsuzuri_overflow_hit` と地点の表から同じ行を書きます。ライブラリ API の `driver::run_tests` の `TestOptions::default()`、`test --index N -g -o PATH` のデバッグ用ランナー、`tsuzuri bench` は計装しません。意図した折り返しは `Int.wrapping_add`・`wrapping_sub`・`wrapping_mul`・`wrapping_neg` で書きます。

`--list` オプションを指定すると、型検査のみを実行してテストケースの一覧を高速に列挙出力し、LLVM のコード生成や Node.js の起動、ならびにテスト本体の実行は行いません。
`--list --json` は、各テストの `type: "test"`、`index`、`module`、`name`、`path`、およびテスト名文字列の 0 始まり UTF-16 `range` 情報を標準出力へ JSON 形式で出力します。
`--index N` オプションは宣言順の 0 始まりインデックスによって特定のテストを指定し、複数指定した場合はその和集合、`--filter` と併用した場合は積集合（AND 条件）として対象を絞り込みます（同名のテストが存在する場合でもインデックスによって個別に一意選択可能です）。
存在しないインデックスを指定した場合は `E2000` エラーとなります。ソースコードを編集した後は、インデックス番号が再採番されるため、再度テスト一覧を取得してください。

`--coverage PATH`（ネイティブのみ）は、成功したテストが実行した利用者コードの行と関数のカバレッジを lcov 形式で `PATH` へ書き出し、テストの要約行の後に `coverage: 3/4 lines (75.0%), 1/2 functions` 形式の 1 行（`--json` では最終行の `{"type":"coverage",...}`）を出力します。
計数の単位（region）は関数本体（ラムダを含む）、`if` の両ブランチ、`match` の各節の本体、`while`／`for` の本体、`try ... with` のハンドラー、`&&`／`||` の右辺（左辺で結果が決まらずに評価したときだけ数える）で、行の回数はその行で始まる式が属する region の回数の最大値です。標準ライブラリ、テスト本体、およびトラップ・時間切れで失敗したテストの実行は数えません（除外件数は要約に表示されます）。
`--target wasm32`／`wasm64`、ビルド機で動かせない `--target TRIPLE`、`--list` との併用は `E2000`、出力先がプロジェクトのソースである場合は `E2003` です。

### プロパティテスト

標準モジュール `Gen`（名前を書いたプログラムだけが読み込む opt-in モジュール）は、生成器 `Gen<'a>`（オペーク。構築とフィールド参照は `E1022`）とプロパティテストを提供します。
`Gen.for_all :: Display<'a> => Gen<'a> -> ('a -> bool) -> unit` は 100 個（`Gen.for_all_cases n` は `n` 個）の値で性質を確かめ、`false` になる値が見つかると、最も単純な反例まで縮小し、`property failed at case N of M (seed S)`、`counterexample: ...`、`shrunk K times from ...` の 3 行を標準エラーへ書いてトラップします（`Display` のない型には表示関数を受け取る `Gen.check :: (ref 'a -> string) -> i64 -> Gen<'a> -> ('a -> bool) -> unit` を使います）。
生成器は選択（上限付きの符号なし整数）の列から値を作り、選択が小さいほど単純な値になります。探索中の選択は seed と値の番号から作る `Random.pcg` が選び、縮小中は記録を再生します（尽きたら 0）。縮小は、失敗したままのより短い／辞書順で小さい選択の列を、連続した 8〜1 個の選択の削除、0 への置き換え、二分探索で探します（1 つの反例につき性質の実行は最大 10,000 回）。`map`・`bind` を通した値もそのまま縮みます。
生成器は `Gen.i64()`、`Gen.i32()`（ともに型の全範囲で、距離の桁数を一様に選び、16 回に 1 回は最小値か最大値にする）、`Gen.range low high`、`Gen.bool()`、`Gen.f64()`（有限値のみ）、`Gen.char()`、`Gen.unicode_char()`、`Gen.string()`、`Gen.string_of`、`Gen.array`、`Gen.array_up_to`、`Gen.maybe`、`Gen.result`、組み合わせは `Gen.constant`、`Gen.map`、`Gen.bind`、`Gen.pair`、`Gen.one_of`、`Gen.element` です。
seed は時刻に依存しない固定値 `11400714819323198485` で、`tsuzuri test --seed N`（0〜18446744073709551615、`test` のみ）で変えられます。seed はコンパイル時の定数として std 専用の組み込み `Gen.__seed()` に埋め込まれ（`Gen` 以外からの呼び出しは `E1022`）、同じ seed ならネイティブと WASM、`-O0` と `-O3` で同じ値と同じ反例になります。`Gen` を使うプログラムの WASM のテストモジュールだけが、報告のために `tsuzuri_debug.write` をインポートします（Node のテストランナーが標準エラーへ書きます）。

### ベンチマーク

`bench "ベンチ名" = 本体式` は `test` 宣言と同じ位置・同じ規則（`.tt` と埋め込み標準ライブラリでは `E1018`、修飾子不可、名前の重複可、宣言順の index による識別）のベンチマーク宣言です。
本体の型は `i64 -> i64`（反復回数を受け取り、準備を除いたその回数分の経過ナノ秒を返す関数）で、違えば本体の位置で `E1003` です。`tsuzuri check`／`build` はベンチ本体も型検査しますが、ベンチ本体とベンチ専用の特殊化は通常の成果物にもテストランナーにも出力されません。
標準モジュール `Bench`（名前を書いたプログラムだけが読み込む opt-in モジュール）は `Bench.with_input :: (unit -> 'a) -> (ref 'a -> 'b) -> i64 -> i64`（標本ごとに準備を 1 回呼び、その値を借用で `n` 回 `run` に渡す。準備と値の解放は計測しない）と `Bench.of :: (unit -> 'b) -> i64 -> i64` を提供し、`run` の結果は毎回 `Bench.consume` に渡されます。
組み込みの `Bench.now()`（`fn() -> i64`、単調時計のナノ秒）は `tsuzuri bench` のランナーだけが定義します。ほかの出力では、`Bench.now` に（直接または他の関数を通して）到達する `export` していない関数は、公開でもほかの部分が使わない限り出力に入りません。トップレベルのコード、`export def`、実行するテスト、`Drop` の実装から到達すると、到達の起点と途中の最後の利用者の関数を示し、その関数の中で時計へ向かう式の位置で `E1018` です。`Bench.consume :: 'a -> unit` は値を move で受け取り、スタックに置いた値のアドレスをメモリを読み書きしうる空のインライン asm（`asm sideeffect "", "r,~{memory}"`）に渡してから通常どおり解放します（Rust の `black_box` と同じ最適化バリアで、返り値・副作用・評価順序は変えません。どの出力でも使えます）。
`tsuzuri bench <file|directory> [--list] [--filter TEXT] [--index N] [--json] [--samples N] [--allocs] [-O0..-O3] [--target native]` は、ベンチごとに別プロセスで 1 件ずつ（並列にせず、上限 300 秒）、既定 `-O3` で、反復回数を 1 から 1 標本 10 ms（上限 2<sup>30</sup> 回）まで倍にし、予熱の 1 標本を捨てた後、`--samples`（1〜1000、既定 11）個の標本から 1 回あたりの時間の中央値・最小・最大を報告します。`--json` の行は `workload`・`target`・`opt`・`cpu_mode`・`metric`（`wall_time`）・`unit`（`ms`）・`iterations`・`samples`・`median`・`min`・`max` を持ちます。
速さの合否の閾値はなく、トラップ・時間切れ・負の時間を返したベンチだけが失敗（`E2005`、終了コード 1）です。ネイティブのみで、`--target wasm32`／`wasm64`、ビルド機で動かせない `--target TRIPLE`、不正な `--samples` は `E2000` です。

`--allocs` は計測用ランナーを変えず、別の counting ランナーを動かします。予熱の後、1 反復のカウンター増分 A と 2 反復の増分 B を測り、B − A を報告するので `Bench.with_input` の準備と解放が相殺されます。成功した JSON 行だけ `max` の後に `alloc_calls`（確保と再確保の合計）・`alloc_bytes`（要求サイズの累計、再確保は新サイズ全体、ヘッダーを除く）を整数で加えます。text は行末に `, alloc_calls N, alloc_bytes N per iteration` を加えます。指定しない出力と失敗・summary の行は変わりません。計数中の失敗は `allocation run: ...` の `E2005` で、負の差分も拒否します。計数の原子的な更新により、計測用ランナーで LLVM が除去した確保も数えます。`--allocs` は `bench` 以外では `E2000`、計測用ランナーでの `Alloc` は従来どおり `E1018` です。

## 型とメモリ

<!-- rule: ABI-003 --> <!-- rule: NUM-001 --> <!-- rule: TYP-001 --> <!-- rule: TYP-002 --> <!-- rule: TYP-003 --> <!-- rule: TYP-004 --> <!-- rule: TYP-005 --> <!-- rule: TYP-006 --> <!-- rule: TYP-008 --> <!-- rule: TYP-011 -->

| 型名 | 表現する値および言語挙動 |
|---|---|
| `bool` | 真偽値リテラル `true` / `false` |
| `unit` | 単一の値 `()` または空ブロック `{}` |
| `i8` / `i16` / `i32` / `i64` / `i128` | 各ビット幅の符号付き整数型 |
| `i8u` / `i16u` / `i32u` / `i64u` / `i128u` | 各ビット幅の符号なし整数型 |
| `f16` / `f32` / `f64` / `f128` | IEEE 754 準拠の binary16 / binary32 / binary64 / binary128 浮動小数点型 |
| `d32` / `d64` / `d128` | IEEE 754 準拠の decimal32 / decimal64 / decimal128 浮動小数点型（BID エンコーディング） |
| `fix64<S>` / `fix128<S>` | コンパイル時スケール $10^{-S}$ を持つ厳密 10 進固定小数点プリミティブ型（`fix64<S>` は $0 \le S \le 18$ で符号付き 64-bit 整数、`fix128<S>` は $0 \le S \le 38$ で符号付き 128-bit 整数として表現） |
| `r64` / `r128` | 固定幅分子・分母ペア $\{ n, d \}$（$d \ge 1$）として表現するヒープ確保ゼロの厳密有理数プリミティブ型（`r64` は `{ i64, i64 }`、`r128` は `{ i128, i128 }`、最小値は非対称表現を排除した `-(2^(W-1)-1)`） |
| `byte` / `ubyte` / `sbyte` | `byte` および `ubyte` は `i8u`、`sbyte` は `i8` の便利な型別名 |
| `bigint` | 任意精度の多倍長整数型。標準ライブラリのオペークレコード `BigInt`（[bigint](#bigint) 参照） |
| `string` | ECMA-262 の String 値モデルに準拠する、所有権を持つ不変の UTF-16 コード単位列（孤立サロゲートも完全保持） |
| `utf8string` | 従来の妥当な UTF-8 バイト列を保持する、所有権を持つ不変の文字列型 |
| `char` | すべての UTF-16 コード単位を表現可能な 16-bit 文字型（`'A'`、`'\uD800'` などの Copy 値） |
| `utf8char` | 検証済みの Unicode スカラー値を表現する 32-bit 文字型（`u8'A'`、`u8'\u{1F600}'` などの Copy 値） |
| `Point` など | ユーザー定義の名前付き不変レコード型。フィールド構成および型は宣言に準拠（`@packed(U)` 指定時は基底符号なし整数 `U` と同一のスカラー表現・配列ストライドを持つビットパック値型、`@soa` 指定時は不透明な列指向随伴コンテナ型 `<Name>Soa` と単一容量検査・ゼロコピー列スライス射影操作群を自動導出） |
| `Pair<i64, string>` など | `record Pair<'a, 'b> { ... }` から具象化されたジェネリックレコード型（型引数の組み合わせごとに独立した具象型） |
| `Shape`、`Maybe<i64>` など | `union` によって宣言された不変の直和型（共用体）。いずれか 1 つの case とそのペイロードを保持 |
| `Maybe<'a>`／`Result<'a, 'e>` | 標準ライブラリの直和型。`None`／`Some value`、`Ok value`／`Error error` を表現 |
| `i64 * string` など | `(42, "text")` のような不変タプル型。各要素ごとに型、Copy、move、drop の規則が適用される |
| `[i32]` など | 要素型のみが静的に決定され、実行時に動的な長さを決定可能な固定長配列。共有されている間は要素も不変 |
| `[f64; 3]` など | 長さを型に含む固定長配列。要素をタプルと同じく値の中に直接持ち、ヒープを確保しない |
| `Vec<i32>` など | 常に非 Copy の伸縮可能な所有権付き可変長バッファ型。長さと容量を独立して保持 |
| `[\|i32\|]` など | 要素型のみが静的に決定される単方向連結リスト。共有中は不変 |
| `i32 -> i32` など | 名前付き関数、型クラスメソッド、または組み込み関数への静的参照・関数ポインタ |
| `Rc<T>` / `Arc<T>` | 参照カウントで値を共有する非 Copy の所有ポインタ。`Rc.Weak<T>` / `Arc.Weak<T>` は値の寿命を延ばさない弱参照（[Rc / Arc](#rc--arc)） |
| `ref T` / `ref mut T` | 共有借用および排他借用参照。所有者の生存期間を超えて保持することは不可能（Rust 互換の `&T` / `&mut T` も同一型） |
| `ref mut [i32..]` など | 配列 `[T]` や固定長配列 `[T; N]` の一部（または全体）を排他的に借用する排他スライス。長さは固定で、`Array.write` などで要素をその場で置き換えられる（`[T..]` は `ref mut` の直後にだけ書ける） |

なお、旧仕様に存在した大文字始まりの型名 `Int`、`Float`、`Bool`、`Unit` は組み込み型ではありません。
Tsuzuri はガベージコレクション（GC）とプログラマによる手動の解放操作を使用せず、アフィン所有権システムと借用検証によってメモリを安全に自動管理します。
参照カウントは、std の [Rc / Arc](#rc--arc) を明示的に使った値だけが行います（所有者は `share` で明示的に増やし、暗黙の複製はありません。サイクルコレクターはありません）。
循環する構造は、std の [Arena](#arena) が値をまとめて所有し、Copy のハンドルで指すことで表します（ハンドルは値の寿命を延ばしません）。
レコードはスタックやヒープに直接インライン配置される値型として保持され、配列は所有する要素データ領域へのポインタと長さを格納したディスクリプタ（ファットポインタ）として表現されます。ユーザーのレコードのフィールドは、宣言の順に並べるよりも小さくなるときだけ、アライメントの大きい順に格納します（同じアライメントは宣言の順。標準ライブラリのレコードとタプルは宣言の順のまま）。評価と drop の順、`deriving` の比較・Hash・Display、デバッグ情報のメンバー、公開 ABI の C の構造体は、宣言の順のまま変わりません。実際の大きさは [`record` のリファレンス](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/types/records.md)と `docs/architecture.md` に書きます。
連結リストは所有する先頭の chunk へのポインタと要素数を保持し、chunk は 24 バイトの header（次の chunk へのポインタ、その後ろにある要素の数、容量）と、連続して並ぶ要素の領域を 1 回の確保で持ちます。一度に作ったリスト（`new`、リテラル、複製、`Array.to_list`、`List.map`、`List.rev`）は要素数ちょうどの 1 つの chunk で、`List.cons` で伸ばしたリストは chunk の連なりです。
配列の要素領域やリストの chunk をスタックとヒープのどちらに確保するかは、次節で解説するように生成時の構文（`new` の有無）によって決定論的に定まります。
LLVM 最適化パスによって積極的なスカラー化（SROA）やコピーの除去が行われますが、巨大な構造体の値コピーが常にゼロコストになるわけではありません。
型システムの保守的なインラインレイアウト上限は 64 KiB に設定されています
（スカラー値は 8 バイト以上、128-bit 値・dyn 値・文字列・配列・リストのディスクリプタは 16 バイト、256-bit の SIMD 値・関数値は 32 バイト（実際の大きさはポインター 2 つ、ネイティブは 16 バイトですが、見積もりは保守的な値のままです）、
レコードやタプルの各フィールドは 16 バイト境界へ切り上げアライメント、union はペイロードなしで 8 バイト、
ペイロードありの場合は 16 バイトと最大ペイロードサイズの切り上げ和として計算されます）。
この見積もりは実際の LLVM 上のレイアウト（union のタグ幅とペイロード領域など）を下回らない上限で、判定だけに使います。
なお、文字列や配列の可変長バッファ実体、リストの chunk、およびクロージャが捕捉した環境オブジェクトは、このインライン値レイアウトサイズには含まれません。
配列やリストの要素数に 1024 件といった人為的な静的上限はなく、システムの物理メモリが許す限り確保可能です。
union を経由して有限長のデータを構成可能な再帰データ型は、後述の所有ヒープノードによって安全に表現されます（union を経由しないレコード同士の直接の自己参照型は未定義動作防止のためコンパイルエラーとなります）。
関数値は固定サイズのディスクリプタとして扱われ、捕捉環境は独立して管理されるため、値レイアウト自体が再帰ループに陥ることはありません。

### スタックとヒープ（`new`）

C や C++ と同様に、メモリのストレージクラス（配置領域）は生成時の記述構文によって明確に決定されます。
**`new` キーワードを付与して生成した値はヒープ領域に、`new` を使わずに生成してローカル束縛した値はスタック領域（現在の関数スタックフレーム）に直接確保されます。**
ただし、再帰的な union の子ノードのみは例外であり、コンストラクタによって暗黙的にヒープ領域へ動的確保されます。

```text
let local = [1, 2, 3]              // 要素データ領域はスタック上にインライン確保
let nodes = [|1, 2, 3|]            // リストの chunk（header と要素）もスタック上に確保
let text = "hello"                 // 文字列データは静的バイナリ領域の読み取り専用メモリを直接参照
let point = Point { x: 1, y: 2 }   // レコード・タプルは値としてスタック上にインライン配置
let grid = [[1, 2], [3]]           // ネストしたリテラルの内部要素もすべてスタック上

let heap = new [1, 2, 3]           // ヒープ上に要素領域を一括確保
let list = new [|1, 2, 3|]         // ノードごとにヒープ上に動的確保
let sized = new [i64](4, i -> i)   // 実行時に動的なサイズを決定する配列生成もヒープ確保
```

| 生成構文 | 確保されるメモリ領域 |
|---|---|
| `new [T](length, initializer)`／`new [\|T\|](length, initializer)` | ヒープ領域（ただし非再帰・非エスケープ・コンパイル時非負定数長でヘッダ込み 1 KiB 以下の配列生成および `Array.zero_create N`／`Array.create N v`／`Array.init N f` は関数フレームのスタック領域へ自動昇格。下の確保の省略を参照） |
| `new [a, b]`／`new [\|a, b\|]`、`new []` | ヒープ領域（内側のリテラルも含めヒープ確保。`new []` も 1 バイト以上のアドレスを確保） |
| `let` の右辺に直接記述された配列・リストのリテラル（入れ子のリテラル、レコード／タプル内のフィールドを含む） | スタック領域 |
| `let` の右辺の文字列リテラル | 静的バイナリ領域の読み取り専用メモリを直接参照（追加確保やメモリコピーなし） |
| 空のリテラル `[]`／`[\|\|]`／`""`、`new [\|\|]` | メモリ領域なし（ポインタは null、長さ 0 の不変値） |
| 関数・演算子・組み込み関数の実行結果（`f x`、`a + b`、`strdup` など） | 呼び出し先の関数や演算ルーチンが独自に確保したヒープ領域（下の確保の省略を除く） |

**確保の省略.** 文字列リテラル同士の連結は一つのリテラルになり、長さだけを使う連結は結果の文字列を作りません。
`string` をそのまま返す組み込み `str` を挟んでも、リテラルの連結・長さだけの連結・ローカルのメモリ領域に同じ最適化を適用します。
エスケープしない連結の結果は、関数の入口に置く 256 bytes の領域（UTF-16 は 128 code unit、UTF-8 は 256 bytes）に収まればそこに置き、
超えれば通常のヒープへ確保します。エスケープしないローカルの関数値の捕捉環境も、保守的な大きさが 1 KiB 以下ならスタックに置きます。
同様に、非再帰かつエスケープしない（排他スライス `ref mut arr[a..b]` による要素の書き換えのみを含む）コンパイル時非負定数長の配列生成（`new [T](N, ...)`・`Array.zero_create N`・`Array.create N v`・`Array.replicate N v`・`Array.init N f`）も、ヘッダ（16 bytes）と要素領域の保守的な合計が 1 KiB 以下なら全ターゲット共通で関数入口のスタック領域へ自動昇格します（ループ内では反復ごとにゼロ再初期化および要素の `Drop` を行います。負数定数長の `AllocationSize` トラップは維持します）。
これらの追加領域は一つの関数で合計 4 KiB までです。参照グラフの循環に入る関数や `tzroutine` 本体には追加しません。
文字列連結では、消費する左辺がヒープの所有バッファなら `realloc` によって再利用します。静的・スタックの文字列は渡しません。
容量をディスクリプタに持たせる方式ではないため、追記の償却定数時間は保証しません。局所変数全体以外の場所（レコードのフィールド、要素、参照の先）への `string`・`utf8string` の `+=` は、古い値を場所から借用して読むため `realloc` を用いず、1 回ごとに新しいバッファを 1 回確保して古いバッファを解放します（フィールドへ繰り返し追記する時間は合計長に対して二乗になります）。
いずれも評価順序・所有権・借用・解放の時点と、長さや確保サイズの決定的なトラップを保ちます。native Windows では、ローカル束縛の初期化で使うこれらの追加領域のスタック配置を無効にし、通常のヒープ経路を使います。これは実装上の保守的な fallback であり、型・値・評価順序は変わりません。
メモリ不足による確保失敗は環境に依存する資源の失敗であり、コンパイラが確保を省いた箇所では起きません。

`let` の右辺に直接記述された `if` 式、`match` 式、またはブロック式の結果として生成されるリテラルも、その束縛先変数の値としてスタック領域に配置されます。
また、変数に束縛されない一時的なリテラルであっても、`for` ループの走査元、`match` 式の検査対象、`.length` の取得、インデックス参照、文字列の比較や連結のオペランドなど、その式の中だけで評価が完結して破棄される場合は、ヒープ確保を行わずスタック上で効率的に処理されます。
なお、`new` は可変長コレクションを明示的にヒープ生成するための構文です。レコードやタプルは値型として定義されているため、単体で `new Point { ... }` のように直接 `new` を適用することはできません。
固定長配列 `[T; N]` も値型であり、`new` と組み合わせると `E1005` です。固定長配列の値は結合先のスタックフレームにそのまま置かれるので、大きな作業領域を多数の局所変数に置くと（特に WASM で）スタックを使い切ることがあります。大きな作業領域には `[T]` を使用してください。
これらをヒープ上に明示配置したい場合は、`new [point]` のようにコレクション要素として格納してください。
構文上、`new [T](...)` と `new [...]` は、角括弧の直後に丸括弧開き `(` が後続しているかどうかによって厳密に判別されます。

生成された値の静的型は、スタックとヒープのどちらに配置されていても完全に同一です。例えば `[1, 2, 3]` と `new [1, 2, 3]` はどちらも同じ `[i64]` 型であり、同一の関数へ引数として渡すことができます。
メモリ領域の物理的な相違によって、式の評価順序、所有権の移動規則、借用検査、不変性の保証、トラップの発生条件、および演算結果が変わることは一切ありません。

**束縛からの移動（ヒープ退避）.** スタック上に確保された値は、その変数が宣言されたスコープの終了時（ループ本体内であれば各イテレーションの末尾）に自動的に破棄されます。C/C++ で問題となるような無効なスタックポインタ（ダングリングポインタ）の発生は言語仕様によって完全に防止されています。所有権を現在のスタック束縛から外へ移動させる場合、具体的には関数の戻り値として返却する、値渡し引数として関数へ渡す、別の変数束縛やミュータブル変数へ move する、クロージャや tzroutine の本体へキャプチャする、あるいは別のコレクションの要素として格納する場合は、その移動のタイミングでスタック上の要素領域が自動的にヒープ領域へと安全に昇格（ディープコピーまたはヒープ確保）されてから引き渡されます。この際、要素自身の所有権はそのまま一貫して移動するため、要素の意図しない複製や二重解放が発生することはありません。
また、`ref mut` によって排他借用として貸し出す場合も、借用先が値全体を新しい値で置換したり解放したりできるように、事前にヒープ領域へと自動的に昇格されます。
一方、共有借用（`ref x`）、インデックス読み取り、`.length` の参照、`for` ループによる要素列挙、およびパターンマッチによるフィールドの読み取りなどは、スタック領域のメモリに直接アクセスして行われるため、ヒープ確保のオーバーヘッドは発生しません。
さらに、呼び出し先がコンパイル時に静的に確定しており外部スコープへ脱出しない一時的な関数値（`let!` の継続クロージャ、`new [T](n, f)` の初期化関数、高階関数へ引数としてインラインで直接渡されたラムダ式など）による環境のキャプチャについても、[コンピュテーション式の性能](#コンピュテーション式の性能) に記載されたインライン特殊化によって呼び出し期間中のみ借用として扱われるため、ヒープ退避は発生しません。
なお、ローカル変数へ一度も束縛することなく即座に関数の戻り値としたり引数へ渡したりするリテラル（例: `fn f = [1, 2]` や `g [1, 2]`）は、コンパイラによって最適化され、スタックを経由せず最初からヒープ領域上に直接構築されます。
関数の外へ返却することがあらかじめ分かっているデータや、複数のスコープ間を頻繁に移動する大きなコレクションは、最初から `new` を明示して構築することで移動時の余分なコピーコストを完全に回避できます。
Copy 型の要素で構成されたコレクションを値として明示的に複製する場合（例: `let b = a` の実行後も元の `a` を参照し続ける場合）は、従来どおり独立した新しいヒープ領域へとディープコピーが行われます。

**リソース上限.** スタック上に配置可能なリテラルのデータサイズは、内部の入れ子リテラルを含めて 1 つのリテラルあたり保守的な見積もりで最大 64 KiB までに制限されています
（各要素は前述の値レイアウト規則に基づき、リストの要素は 16 バイトに要素サイズ（16 の倍数に切り上げ）を加算したサイズで見積もられます。実際の chunk は 24 バイトの header と要素で、16 バイトの要素が 1 つだけのリテラルでは、実際の領域が見積もりを最大 16 バイト上回ります）。
この制限サイズを超える巨大なリテラルは、コンパイラによって自動的にヒープ領域へと退避配置されます。
さらに、1 つの関数がスタックフレームに置く領域の合計にも 64 KiB の上限（`MAX_FRAME_BYTES`）があります。数えるのは、スタックに置くと決めた配列・リストのリテラルの見積もり（上と同じ数え方）、文字列連結のバッファ、局所の関数値の捕捉環境で、関数の本体を上から順に処理して加えていきます。次の領域を加えると合計が 64 KiB を超えるときは、そのリテラルは 1 つが 64 KiB 以下でもヒープ領域に置き、ちょうど 64 KiB になるまではスタックに置きます。たとえば、`i64` の 600 要素のリスト（見積もりは 1 つ 19,200 バイト）を 5 つ書いた関数では、先の 3 つがスタックに、残りの 2 つがヒープに置かれます。バッファと捕捉環境には、前に述べた合計 4 KiB の上限が別にあり、この合計に含めて数えます。
スタックに置いた配列とリストのリテラルの領域は、解放の分岐（値がまだその領域を使っているときのブランチ）で `llvm.lifetime.end` を出して LLVM に生存範囲を知らせます。`-O1` 以上では、同時に生きていない領域を LLVM が同じ場所に重ねられるので、再帰する関数のフレームが小さくなります。`-O0` では領域を重ねないので、フレームの大きさは変わりません（測り方と結果は [スタックとフレームの大きさ](benchmarks.md#スタックとフレームの大きさ)）。文字列連結のバッファと捕捉環境にはライフタイムマーカーを付けません（`-O3` でインライン展開した呼び出し元のフレームがかえって大きくなったためで、同じ節に数字があります）。同じ値が持ちうる複数の領域（`if` の両方のブランチと、複数のアームを持つ `match` が作る領域）と、`let mut` の束縛の領域にも付けません。値がどの領域を使っているかは値のアドレスと領域のアドレスの比較で調べるので、LLVM が寿命の重ならない 2 つの領域に同じ場所を与えると、先に調べる領域の比較が、後の領域を使う値でも真になり、誤った領域を読むためです（ライフタイムマーカーを付けていた版が、wasm32 の `-O3` で `match` のアームのバイト列を取り違えました）。要素の型が 128 bit の数（`i128`・`d128`・`f128`）や SIMD ベクトルに届くリテラルにも付けません。マーカーの大きさは領域の実際の大きさと一致しなければならないのに、128 bit の数の整列は LLVM の版（x86-64 の 18 より前は 8）に、SIMD ベクトルの整列は対象に依り、コンパイラが 1 つの値に確定できないためです。
巨大なデータセットや、深い非末尾再帰の内部で使用する作業データについては、予期せぬスタックオーバーフローを防ぐため明示的に `new` を使用してヒープ上に確保することが推奨されます。
プロセスのスタックサイズに関する仕様制限は [再帰とスタック](#再帰とスタック) の記述に準拠します。
関数値がキャプチャした環境オブジェクトは明示的な `new` の対象ではなく、[コンピュテーション式の性能](#コンピュテーション式の性能) の最適化ルール（呼び出し先が既知で外へ脱出しない一時環境はスタック、それ以外はヒープ確保）に従って自動的に決定されます。

### Ownership / Borrowing

<!-- rule: OWN-001 --> <!-- rule: OWN-005 --> <!-- rule: OWN-006 --> <!-- rule: OWN-008 --> <!-- rule: OWN-014 --> <!-- rule: OWN-016 --> <!-- rule: OWN-017 --> <!-- rule: OWN-020 --> <!-- rule: OWN-021 --> <!-- rule: OWN-037 -->

通常の `def` は、無修飾のヒープを所有する具体的な引数（`string`、
配列・リスト・`Vec`、解放が必要な record・union・tuple など）、無修飾の型変数、関数型を `ref T` として受け取ります。
複製も移動もせず、呼び出し後も実引数を使用できます。`own T` を
シグネチャの引数型の前に記述すると、所有権を移動する値渡しになります。
`own T` の所有権マーカーは返却型・フィールド・型引数・入れ子の関数型・局所の注釈では `E1005` です。
`own` 自体は予約語ではなく、レコードの型名にも使えます。`def` の返却型が型名 `own` の場合も、
次の行の `fn` による実装と混同しません。型エイリアスと union payload では型名として読み、
同じ行または次の行に続く entry 式を取り込みません。
extern の結果型が `own` の場合も後続の entry 呼び出しを取り込みません。
数値などの drop が不要な小さな具体型、`dyn`、SIMD は補完しません。
`mut` の束縛引数、明示の `ref`／`ref mut`／region、`const def`、入口の `main`、
`extern`、instance のメソッドも補完しません。結果の型とコールバックの型は変化しません。
標準ライブラリは `own` と `_owned` 入口で消費契約も提供する単一実装です。
型変数・関数引数の本体は参照先の値 view を使用するため、読み取りのたびに参照外しを要求しません。
型変数の値を所有値として返すときは Copy が必要で、消費する場合は `own 'a` とします。
ラムダの引数のパターンが最上位に参照の型の注釈（`\(text: ref string) -> …`、`\(counter: ref mut Counter) -> …`、
参照の型の別名）を持つときは、`Read`・`Mut` の関数型が期待される位置でも `def` の右辺でも、その引数を値 view にせず、
注釈のとおり参照の局所として束縛します（`let` で束縛したラムダと同じ型と生成コード）。値 view が注釈と決して合わない場合、
つまり参照先の型が推論中の型・参照・型適用でない場合に限るので、今まで通ったプログラムの型は変わりません。
推論中の型のうち数値リテラルの型（`[1, 2, 3] |> Array.map (\(x: ref i64) -> …)` の要素）は参照になりえないので、注釈の参照先がリテラルの取れる数値型で、
その型に掛かる class 制約をすべて満たすときは束縛し、要素の型は参照先の型に決まります。満たさない注釈（`ref string`、整数のリテラルへの `ref f64`、
負のリテラルへの `ref i8u`）は値 view のままで、`E1003 expected an integer, found ref string` になります。主位置は要素の型を決定した注釈付きのパターンで、最初のリテラルは関連位置（`required_by`）です。
要素の内側の推論中の型（`[[1, 2], [3]]` の要素 `[?]`）も、注釈との `unify` の試しで解いた型で、その変数に掛かる class 制約がすべて成り立つときだけ束縛します。成り立たない注釈（`ref [string]`）は値 view のままで、注釈したパターンの位置の `E1003 expected ref [string], found [an undetermined type]` は変わりません。試しの解でもほかの未決の変数を含む制約は成り立つと数えず、その変数を含むモジュール関数制約があるときも束縛しないので、`\p q -> …` で `(p, q) == (p, q)` と比べた後の `[[p]]` への `ref [i64]` は値 view のままの `E1003` です（`let` で束縛したラムダなら受理されます）。
パターンが `as`・`&` で Copy でない値（排他借用を含む）を 2 つの名前に束縛すると `E1012` で、文言は隠れた引数 `$lambda…` の名前を出さず、
引数のパターンが値を 2 つ以上の名前に束縛すると報告します（コンパイラが作った名前は、ほかの所有権の診断と同じく表示しません）。
パターンの引数の後の関数ガードの節（`\(s: string) -> | t -> …`）は隠れた引数そのものをもう一度照合するので、Copy でない値ではムーブの後の照合として `E1012` で、文言は `these clauses match the parameter again after its pattern moved the value`、位置は節です（`value moved here` はパターン）。
注釈が引数の参照の型そのものと合うこと（推論変数を解かない試しの `unify`）も条件で、合わない注釈（`[Read]` の `string` への `ref [string]` や `ref mut string`）の引数は値 view のままなので、
診断は `E1003 expected ref [string], found string` のまま変わりません。`ref (A -> B)` と注釈した関数の引数は `(deref f) x` で呼び、`f x` の `E1005` の help は `deref` で参照外ししてから呼ぶよう案内します（呼び出す名前と引数は書きません。パイプライン `3 |> r` にも同じ help です）。`tsuzuri explain call_non_function` も、関数の参照の呼び出しと `(deref g) x` の直し方を示します。
2027 の `Array`／`List` の読み取り callback（引数規約 `[Read]`）へ直接書くラムダも同じ規則です。
注釈した引数は `let` で束縛したラムダや明示の `ref` のシグネチャと同じく所有権検査を受けます。`Array.write` などその場の書き込み（A31）で、
注釈した参照の借用を書き込み先へ残す呼び出しは、注釈のない綴りと同じ書き込みの事実で検査され、借用元より長く書き込み先を使うと `E1013` です。
A31 のほかの規則も同じです。`ref mut` と注釈した引数の先の借用を書き込み先へ残した後の、借用した場所に届く書き込みは `E1014`（別のフィールドへの書き込みは受理）、
`ref` と注釈した引数の先を照合した変数の借用は呼び出し元のデータの借用で、`((use, z): ref (A * B))` などのパターンやフィールドで取り出した関数の呼び出しは、
明示の `ref` のシグネチャの名前付き関数と同じく、呼び出し元が渡した値のその部分の関数で検査します。
A31 の第8回〜第12回の規則（ロックがコールバックへ貸す中身の借用、関数値の仮引数へ渡す共有の借用、仮引数・一時値・値の自分自身の部分の破棄の順序、
`ref mut` と注釈した引数の先の部分の借用を同じ値へ書き込む形（`ref mut` の変数を渡す呼び出しや、引数を別の関数へ中継する形も）、値全体の置き換え、
参照が複数の値のどれかを指す実引数（`target (if c then ref mut a else ref mut b)`）がそれぞれの値に残す自分の部分の借用）と、
マージ前の追加の修正（注釈した引数の一方の先の部分の借用をもう一方の先へ書き込む `\(a: ref PairOk) (b: ref PairOk) -> …` の呼び出しで、
書き込み先の値に残るのは実引数が指す値のその部分の借用だけ。`p1` を先に宣言した `cross (ref p2) (ref p1)` は直接の呼び出し・パイプライン・
部分適用・参照の変数・中継のどれでも受理し、逆の順序は `E1013`）、Copilot のレビューの後のループの規則（ループの本体がセルの中身を別の引数の先へコピーするか、
セルが持つ借用を別の引数の先へ格納した後の `deref p = v` はループの後でも `E1014`。参照の仮引数の先の借用をセルを所有する関数値へ渡すループは、ループの本体の位置の `E1017`）も、同じ規約の名前付き関数と同じ結果です。`deref p = v` で注釈した引数の先を置き換える本体（規約の綴りは値 view なので書けません）は、
置き換えが終わらせる借用（セルの中身を別の引数の先へコピーした後や、値の中の `Arc` のブロックのセルでは終わらず `E1014`）も、`ref mut` の型の名前付き関数と同じです。
例外は、注釈した引数をそのまま関数値の引数へ渡す本体（`\f (a: ref PairOk) (b: ref PairOk) -> { f a b; 0 }`）に一時値を貸す呼び出しで、
呼び出し元が貸した一時値の解放の順序を区別しないので、名前付き関数と注釈の無いラムダが受理する安全な順序も `E1013` です。
`ref` の型のシグネチャに注釈したラムダを書いた形（A32 の前から書ける形）も同じ結果で、安全側の扱いです（A33）。
`def` の右辺では、そうした引数は `normalize_definition` が移した隠れた引数 `$lambda…` で、本体はそれをパターンで束縛した別名
（`slot`）を使います。書き込みの事実は、引数そのものだけでなくこの別名を通る書き込みもたどります（明示の `ref mut` のシグネチャに注釈付きのラムダを書いた形
`def put :: ref mut [T] -> … = \(slot: ref mut [T]) -> …` も同じです）。
期待型の引数が `ref ?t` や `ref (ref T)` のときと、参照先の型が型適用（`'container<i64>`）のときは従来どおり値 view と比べ、規約の無い関数型の値の引数への参照の注釈は `E1003` のままです。
`\mut (pattern)` は隠れた引数を可変にするので、`def` の読み取り引数では値渡しになり（`!parameter.mutable`）、そのパターンへの参照の注釈は `E1003` のままです。
関数型の metadata は `Own`・`Read`・`Mut` を引数リストに保持し、部分適用・特殊化でも保存します。
矢印で書いた callback 内部の引数は既存の値・明示参照の契約です。2027 の Array／List の
`map`・`mapi`・`iter`・`iteri`・`fold`・`fold_back` は読み取り callback を使い、非 Copy 要素も読めます。
従来の値 callback は全版で `_owned` 入口、明示参照 callback は `mapr`／`foldr` などを使えます。
callback の安全な adapter は構築を 1 回だけ評価し、既存の Copy と loan の検査を通します。トップレベルの `def`、標準ライブラリ関数、および組み込み関数などの名前付き関数参照を渡す場合、adapter は関数値を捕捉せず本体から直接呼び出すためクロージャ環境を確保しません。
`get`／`get_ref` のように返す所有権が違う API は別契約のままです。

仮引数の型がまだ決まっていない関数値（型を書かない `let` のラムダ、その部分適用と合成、`def twice :: Add<'a> => own 'a -> 'a` のような総称の名前付き関数、`Int.max` のような総称の組み込み関数）を、仮引数が `ref T` の callback（読み取り callback、明示参照 callback、利用者の `own (ref T -> U)`）へ渡すと、その仮引数の型は次のように決まります（2027 以降）。

- `ref T` にすると、本体の数値リテラルや演算子の class 制約（`Integer`・`Add`・`Eq` など）か、宣言の制約のどれかに候補がなくなるときは `T`。候補は、その制約を満たせるインスタンスと、検査している関数が宣言する同じクラスの制約（既定メソッドではクラスの上位クラス。`class Eq<ref 'a> => C<'a>` の既定メソッドでは `Eq<ref 'a>`）です。配列リテラルの要素のように `T` がまだ決まっていないときも同じ
- ただし、`T` がヒープを所有する Copy の型（`def` の引数なら参照で読まれる型。`[i64]`、配列のフィールドを持つ record、`[[1, 2], [3]]` の要素など）のときは `ref T`。adapter が呼び出しのたびに要素を複製するためで、満たせない制約は `E1005` などになる
- それ以外（制約がないとき、`instance Eq<ref Key>` のように `ref T` でも制約を満たすとき）は `ref T`

`T` に決まった関数値は adapter を通して渡され、adapter が要素の参照から値を読みます。
`T` が Copy でなければ `E1012` です。
`T` が型変数（`def f :: Eq<'a> => ref ['a] -> …` の `'a`）のときは、明示の `deref` で値を読むときと同じく `f` に `Copy<'a>` の要求が加わり、Copy でない型の要素で `f` を呼び出した位置が `E1005`（`no instance for Copy<…>`）になります。
1 つ目の場合、呼び出しの結果は、引数の位置に直接書いたラムダと同じ型になります。
例えば `xs: ref [i64]` に対して、`let scale = \v -> v * 3 + 1` の後の `xs |> Array.map scale` は `[i64]` です。
制約のない関数値は、直接書いたラムダと型が違うことがあります。`let same = \v -> v` の後の `Array.map same xs` は `[ref i64]` で、直接書いた `Array.map (\v -> v) xs` は `[i64]` です（`Array.mapr same xs` は、直接書いた形と同じ `[ref i64]` です）。
ヒープを所有する Copy の要素では、`record Bag { items: [i64], tag: i64 } deriving (Eq)` の配列 `bags` に対して、`let same = \b -> b == b` の後の `Array.map same bags` が `E1005`（`no instance for Eq<ref Main.Bag>`）になります。ラムダを引数の位置に直接書くか、`\(b: ref Bag) -> b == b` のように仮引数に参照の型を書くと通ります。
callback を検査する時点で `T` がまだ決まっていないとき（部分適用 `let m = Array.map same` の後の `m bags`、配列より先に検査される `Array.mapr same bags`）も、同じ関数内で `T` が後から `Bag` に決まるとこの判定が働き、同様に `E1005` などになります。
局所の `let` は単相なので、同じ関数値の 2 回目以降の使用は、最初の使用で決まった型に従います。
adapter は名前付き関数でない関数値を捕捉するクロージャなので、`pure def` では `E1029`、`@no_alloc` の関数では `E1031` になります。

引数型全体の `mut T` は、有効な値型 `T` の排他参照と本体の値 view を表します。
呼び出しでは可変な所有者か既存の排他参照を渡し、対象は D-59 に従い末尾引数です。
可変な所有者・排他参照からの record field と配列・リスト・Vec・固定長配列の要素への代入を許可します。
右辺、代入先（添字を含む）、旧値の drop、store の順で評価され、添字は範囲検査を通過します。
移動済みの field の再初期化、文字列の要素代入、およびリスト・`Vec` 添字要素に対する要素単位の排他借用は許可しません（配列・排他スライス・固定長配列の要素は `ref mut values[index]` が記述できます）。
固定プロトコルの `Drop.drop` 内では、自己の field・要素への代入および排他借用は `E1012` です。
格納によって兄弟の field の loan を消去せず、新旧の loan を保守的に統合します。
`Vec.push value values` は排他借用して `unit` を返却し、消費する操作は `Vec.push_owned` です。
借用を含む要素の push は格納の region 契約を維持する直接の完全適用に限定されます。
以下の値渡し・移動の説明は、`own T` 引数および固定シグネチャの値渡しに適用されます。

<!-- rule: OWN-003 --> <!-- rule: OWN-009 -->
Tsuzuri において、すべての所有値（owned value）に対する所有者は常に単一です。`string`、`utf8string`、およびヒープリソースを所有する複合型（コレクションやレコード）は、変数への再束縛、関数引数への受け渡し、および関数の戻り値として返却される際に、その所有権が呼び出し先へと **move（移動）** します。すでに所有権を他者へ移動させた後の変数を再度読み取ろうとするコードは、コンパイル時に `E1012` エラーとして厳密に拒否されます。
所有権が保持された文字列や配列の内部バッファ、およびリストの chunk は、変数がスコープを抜ける際に自動的にデストラクタが起動して解放されます。
スタック上に直接確保された要素領域やノード自体はスタックフレームの破棄に伴って自動回収されるため解放呼び出しは発生せず、各要素が個別に所有している子リソースのみが安全に解放されます。
配列やリストの各要素が所有権を持つ場合も、コレクション自体の破棄に伴って要素の所有値が漏れなく解放されます（リストの chunk の解放はスタックオーバーフローを防ぐため反復ループによって行われ、要素数に比例した関数スタックを消費することはありません）。
関数の引数として値渡しされたデータは呼び出された側の関数が所有権を獲得し、関数の戻り値は呼び出し元へと所有権が完全に移動します。
レコードから特定のフィールドのみを個別に取り出して move することも可能であり、その場合、残された他のフィールドは引き続き使用可能であり、スコープ終了時に個別に解放されます。
また、利用者定義の `Drop` を実装していないレコードのプレース `base` から一部の非 Copy フィールドを move した後であっても、move 済みの全フィールドを `with` 節で新しい値に上書きするレコード更新式 `{ base with f = next; ... }` は受理されます（更新値式を左から右へ先行評価した後に `base` の引き継ぎフィールドを移動し、未 move の上書き対象フィールドのみ旧値を 1 回解放します。引き継ぎ対象に move 済みフィールドが残る場合は `E1012` エラーとなります）。
ただし、非 Copy な要素を配列やリストの途中から要素単位で部分的に取り出して move することや、参照ポインタを経由して非 Copy な所有値を勝手に奪い取る（move する）操作は安全のため禁止されています。

<!-- rule: OWN-002 --> <!-- rule: OWN-012 --> <!-- rule: OWN-013 --> <!-- rule: OWN-019 --> <!-- rule: OWN-030 -->
数値プリミティブ型、`bool`、`unit`、`char`、`utf8char`、関数ポインタ値、および共有参照 `ref T` は **Copy** 型です（関数値は前述のとおり環境の複製を伴う場合があります）。
レコード、タプル、配列、およびリストは、それらを構成するすべてのフィールドまたは要素が Copy 型である場合に限り、コンパイラによって自動的に Copy 型として推論されます。
配列やリストの Copy は、要素全体のディープコピーと新しいメモリ領域の確保を伴うため、データサイズに比例した計算コストが発生します。そのため、データの読み取りのみを目的とする関数においては、引数に `ref [T]` や `ref [|T|]` を指定することで、コレクション全体の不要なコピーを回避することが推奨されます。
コンパイラが後続の読み取りがないと証明できる Copy の全体局所値は、複製せず move します。ループの再束縛と分岐の各ブランチも対象です。
借用・スライスのルート、走査元、別名、所有捕捉、後の引数の読み、未対応の式や解析上限ではコピーを残します。
所有する一時値、または最後の局所 scrutinee の match 束縛も、重ならない Field／UnionPayload の射影ならガード成功後に move します。
union payload 内の field へさらに射影する束縛は、部分 union move の生成が未対応のためコピーを残します。参照・要素・tail・利用者 Drop を経由する射影と、重なる束縛でもコピーを残します。
コード内で意図しない暗黙のコレクションコピーが発生している箇所は、コンパイラ警告フラグ `--warn implicit-copy`（`W1006`）やエディタのインレイヒント（`copy (field)` 等）によって視覚的に確認できます。
コピー処理をコード上で明示的に行いたい場合は、`Array.copy (ref values)` や `List.copy (ref values)` を呼び出します（これらは警告の対象外となります）。
なお、Rust のように手動で `derive(Copy)` を宣言する必要はなく、型定義に基づいて完全に自動判定されます。
排他借用参照 `ref mut T` は Copy ではありません。

```text
def length :: ref string -> i64 = \text -> text.length
def identity :: ref string -> ref string = \text -> text
def replace :: ref mut string -> unit = \text -> { deref text = "next"; }

def example :: string = {
    let mut text = "前の値";
    let shared = identity text;
    let size = length shared;
    replace text;            // shared の最終使用位置を通過しているため安全に排他借用可能
    let owned = text;         // 所有権の move
    owned
}
```

借用操作の記述には、以下の明示的なキーワード形式（正準形）を使用します。記号形式の式（`&x`・`&mut x`・`*r`）および型（`&T`・`&&T`）は `E0004`（`symbolic_borrow_rejected`・`symbolic_deref_rejected`・`symbolic_reference_type_rejected`）で拒否されます。

| 借用操作 | キーワード形式（正準形） | 拒否される記号形式（`E0004`） |
|---|---|---|
| 共有借用（イミュータブル参照） | `ref place` | `&place` |
| 排他借用（ミュータブル参照） | `ref mut place` | `&mut place` |
| 参照先の逆参照・代入先指定 | `deref reference` | `*reference` |
| 共有参照からの再借用（reborrow） | `ref reference` | `&*reference` |
| 排他参照からの排他再借用 | `ref mut reference` | `&mut *reference` |
| 参照型シグネチャ | `ref T` / `ref mut T` | `&T` / `&mut T` |

キーワード形式の `ref` および `ref mut` は、対象となる式の型情報に基づいて「新たな借用」と「既存参照からの貸し直し（reborrow）」を自動的かつ安全に選択するため、所有値に対しても既存の参照に対しても同一の自然な記述構文を適用できます。
オペランドの静的型がすでに参照型である場合は 1 段階だけ自動的に再借用（reborrow）を行い、非参照型であれば新規の借用参照を生成します。
型変数 `'a` に対する操作は、将来の単相化で参照型に具象化される可能性を含め、常に新規の借用として扱われます。
型検査の時点でオペランドの型が完全に確定していない場合は新規借用として仮処理され、後続の型推論によって参照型であることが判明した場合は多重借用の曖昧性を排除するため `E1015` エラーとなります。このような場合は、型注釈を明示するか、記号形式の `&x`（参照自身の参照を取得）または `&*x`（明示的な貸し直し）を用いて意図を明確化してください。
記号形式は Rust と同様にオペランドの型にかかわらず厳密に 1 段階の借用ポインタを生成するため、参照 `r` に対して `&r` を適用した場合は `ref ref T`（参照の参照）型となります。
両形式は構文上の表現が異なるのみであり、コンパイラ内部では完全に同一の型付き構文木へと変換されます。型検査、借用チェッカー、生成されるマシンコード、および実行時パフォーマンスは完全に同一であり、同一ファイル内や式の中で自由に混在させて記述することが可能です（なおコンパイラの診断メッセージでは、参照型は常に正規化された `ref T` / `ref mut T` として表示されます）。
型表記における `&&T` や `&&mut T` は `& &T` や `& &mut T` と等価であり、式の中で使用される `&&` は常に論理積演算子として解釈されます。

<!-- rule: OWN-034 -->
明示的共有借用 `ref expr` において、`expr` が局所プレースでない値式（文字列・配列・レコードリテラル、関数呼び出し結果、算術・構築式など）である場合、評価結果は包含する最小の文（`let` 初期化式、式文、ブロック末尾式、分岐アームや条件式の評価単位）の終端まで生存する匿名一時スロットへ自動的に束縛され、共有参照 `ref T` として安全に借用できます。同一文内に複数の `ref expr` 一時スロットが存在する場合は左から右へ評価され、文の終端で逆順に破棄（`Drop` 実行およびヒープ解放）されます。一時スロットの借用を `let` 変数束縛・関数の戻り値・外部コレクションへの格納によって文の終端より外側へ延長するコードは `E1013` で拒否されます。一方、排他借用 `ref mut expr` は引き続き変更可能なプレースのみを対象とし、プレースでない値式に対する `ref mut expr` はコンパイルエラーとして拒否されます。

#### 呼び出し引数の暗黙の借用

既定の読み取り引数も、シグネチャを解決した後は明示の `ref T` と同じ
呼び出し経路を使います。呼び出し側に `own` などの所有権マーカーは付けません。

関数の呼び出し時において、実引数が呼び出し先の仮引数型シグネチャに自然に適合するように、コンパイラは実引数の変数や式に対して以下の操作を自動補完します。
もちろん、`ref`、`ref mut`、`&`、`&mut` を用いた明示的な借用記述も引き続き完全にサポートされており、手動記述された借用の型と動作が変更されることはありません。

| 呼び出し先の仮引数型 | 呼び出し元が渡した実引数 | コンパイラが自動補完する操作 |
| --- | --- | --- |
| <!-- rule: OWN-004 -->`ref T` | 所有値 `value: T` | `ref value`（または `&value`）による自動共有借用 |
| `ref mut T` | 可変な所有値 `value: T` | `ref mut value`（または `&mut value`）による自動排他借用 |
| `ref T` | 参照 `reference: ref T` または `ref mut T` | `ref reference`（または `&*reference`）による安全な共有再借用 |
| `ref mut T` | 排他参照 `reference: ref mut T` | `ref mut reference`（または `&mut *reference`）による排他再借用 |
| 非参照の値型 `T` | 参照 `reference: ref T` または `ref mut T` | `deref reference`（または `*reference`）による自動逆参照（Copy 型のみ） |
| `ref mut [T..]` | 可変な配列 `values: [T]`、可変な固定長配列 `values: [T; N]`（`let mut` 束縛、可変レコードフィールド、`ref mut` 参照外し）、`ref mut values`、または参照 `reference: ref mut [T]`／`ref mut [T; N]` | 配列全体の排他スライス（`ref mut values[0..]` と同じ）へのヒープ確保なしの変換（明示的排他スライス `ref mut values[a..b]` や `let s: ref mut [T..] = ref mut values` も同様。不変値・共有参照・`const` 定数・一時値は `E1014`／`E1013`、固定長配列から全体置換を許す `ref mut [T]` への変換は `E1003`） |
| `ref [T]` | 固定長配列の名前付きの値 `values: [T; N]`（束縛・フィールド・参照外し）、または参照 `reference: ref [T; N]` | 配列全体の共有スライス `ref values[0..]` への変換（一時値は `E1005`） |

逆方向に、共有スライス `ref ['a]` および排他スライス `ref mut ['a..]` から固定長配列参照 `ref ['a; N]`／`ref mut ['a; N]` を要素コピー・ヒープ確保ゼロかつ境界検査 1 回で切り出す組み込み関数 `Array.try_as_fixed :: ref ['a] -> Maybe<ref ['a; N]>`・`Array.try_as_fixed_mut :: ref mut ['a..] -> Maybe<ref mut ['a; N]>`（`slice.length == N` のときのみ `Some`）および `Array.sub_fixed :: own i64 -> ref ['a] -> Maybe<ref ['a; N]>`・`Array.sub_fixed_mut :: own i64 -> ref mut ['a..] -> Maybe<ref mut ['a; N]>`（`0 <= start` かつ `start + N <= slice.length` のとき `[start ..< start + N]` を指す `Some`、範囲外はトラップせず `None`）を提供します（`pure`・`@no_alloc`・`@no_copy`・`@no_trap`。長さ `N` は戻り値の型注釈や `Some (hdr: ref [ubyte; 9])` 等の束縛注釈から推論され、未確定時は `E1015`／`E1005`）。標準ライブラリの `Maybe` は直接の排他参照 `Maybe<ref mut T>`（参照先 `T` がさらに排他参照を含まないもの）を非 `Copy` の値として保持でき、元のスライス所有者の排他借用と A31 の格納借用追跡をそのまま引き継ぎます（他の共用体ペイロードやコレクション要素・レコードフィールド・`Rc`／`Arc` 内への `Maybe<ref mut T>` 格納は従来どおり拒否されます）。

```text
let text = "😀"
let len1 = String.len ref text
let len2 = String.len &text
let len3 = String.len text
let len4 = text |> String.len
```

<!-- rule: OWN-010 --> <!-- rule: OWN-029 --> <!-- rule: EVL-002 --> <!-- rule: EVL-003 -->
上記の 4 つの呼び出しパターンはすべて同一の文字列長を返し、いずれの場合も `text` の所有権が消費されたり文字列のディープコピーが発生したりすることはありません。
レコードの各フィールドや、配列・リストの要素も同様に共有借用が可能であり、関数から返却された参照をさらに再借用したり逆参照したりすることも可能です。
引数式の評価は二重に行われることはなく、言語仕様で定められた左から右への評価順序、ならびに[`dyn` 型の値のメソッド](#動的ディスパッチdyn)を除くカリー化関数の各段階における正確な実行タイミングが一貫して保証されます（GD06 / D-75）。
なお、仮引数が参照型ではなく所有値を直接要求している場合、実引数は通常の値渡しとなり、非 Copy な値は所有権が呼び出し先へ move します。
参照型の実引数を非 Copy な値型を要求する引数へ渡そうとした場合は、明示的に `deref` を記述した場合と同様に `E1012`（参照経由での所有権強奪の禁止）エラーとして安全に拒否されます。

<!-- rule: OWN-035 -->
直接の完全適用呼び出し `f arg_0 ... arg_{n-1}` において、最終引数より前の実引数 `arg_i` がプレース `p` の直接の排他借用（明示 `ref mut p`・暗黙排他借用・排他再借用 `ref mut r`）である場合、その排他借用は後続引数 `arg_{i+1} .. arg_{n-1}` の評価が完了するまで **予約（Reserved）** 状態に置かれ、全実引数の評価完了直後に **活性化（Active）** されます。予約期間中は後続引数が `p`（およびその部分経路）を共有読み取り（Copy フィールド読み出しや、共有借用がその場で終了する補助関数呼び出し `step (ref mut s) s.count (peek (ref s))`、`push_len (ref mut v) (Vec.len (ref v))`）することが許可されます。一方、予約期間中の `p` への代入・move・2 つ目の排他借用、ならびに活性化時点を超えて共有借用が生存する呼び出し（`alias (ref mut x) (ref x)`、`alias (ref mut v) (Vec.at 0 (ref v))`、外部コンテナへの格納、呼び出し前から生存する共有参照との競合）や部分適用・タプル／レコード構築内の `ref mut` は `E1014` で拒否されます。

名前の付いていない一時値も `ref T` の仮引数（既定の読み取り引数を含む）へ渡せます。呼び出しの結果、二項・単項の演算、`as` によるキャスト、`@checked`、`if`・`match`・`try`・ブロックの値は一時値として共有借用され、呼び出しの後に解放されます。型がまだ決まっていない演算の結果を `ref 'a` の仮引数へ渡すと、結果は `'a` の値として貸されます（型を書かない `let show = \a b -> Debug.print (a + b)` の `a + b`）。`if`・`match`・`try`・ブロックの値が参照であれば、その参照を共有再借用します。ブランチが Copy でないローカルを値として返すと、そのローカルは一時値へ move します（呼び出しの後の使用は `E1012`）。これらの値は仮引数の型を期待型とせずに型付けするので、ブランチのラムダの仮引数は仮引数の型から推論されません（型注釈か、型注釈付きの `let` が必要）。

<!-- rule: OWN-028 -->
補完の判定時点で仮引数型が未確定の型変数のみである場合は、コンパイラが独断で借用を推測して型を歪めることはせず、従来の厳格な型推論を行います。
ジェネリック関数であっても仮引数が `ref 'a` や `ref mut 'a` として明示宣言されている場合は、正しく自動補完の対象となります。
明示的な型注釈や先行する引数からシグネチャが確定している高階関数や無名ラムダ式に対しても、この自動借用規則が自然に適用されます。
なお、この自動補完機構は「関数呼び出しの実引数」に対してのみ作用するものであり、ローカル変数の代入文（例: `let r: ref T = value`）や関数の戻り値に対して暗黙の借用を勝手に捏造することはありません。
共有参照 `ref T` を要求する仮引数に対しては、一時的な計算結果の所有値を直接渡すことも可能です（例: `Array.sum (Array.map f (ref xs))`、`xs |> Array.map double |> Array.sum`、`String.len "text"`、`List.len [|1, 2, 3|]` など）。
このような一時値は、呼び出した関数から制御が戻るまでの期間だけ一時的にスタック上で安全に借用され、関数呼び出しの完了直後に安全に解放されます（ただし、関数の戻り値がその借用参照を保持して外部へ返却するシグネチャになっている場合、または呼び出し先がその参照を呼び出し後も残る場所（値渡しされた `Rc`・`Arc` の共有セル、キーを借用する `Index` の結果、`Anchor.create` など）に保存する場合は、寿命切れ参照の脱出を防ぐため一時値を直接渡すことはできません（`E1013`）。その場合は事前に `let` で明示的にローカル変数へ束縛してください）。
型クラスのメソッド（`Text.find "a" text` の形）にも同じ規則が働きます。対象は、引数をすべてそろえた呼び出しのうち、型から決まる instance の実装（定義しなければクラスの既定の実装）が、関数と同じくすべての引数を一度に受け取るものだけです。部分適用、`fn pick text = { ...; \n -> ... }` のように最初の段階を先に実行する実装（後の引数を最初の段階より前に評価しないため）、instance がまだ決まらないジェネリックな本体の中の呼び出しは `E1013` のままです。パイプの段 `x |> f a` も、`f` が既知の関数・組み込み・メソッド（型から決まる instance の実装の仮引数で数える）で引数がちょうど 1 個だけ足りないとき、実引数の検査と一時値の貸し出しでは `f a x` と同じに扱います（評価順は `x` が先。部分適用 `let g = String.join ", "` や合成 `String.join ", " >> String.len` は一時値より長く生存するため `E1013` のまま。GD43）。
関数値（`let` で束縛したラムダや部分適用、関数型の引数、レコードのフィールド）の呼び出しで一時値を貸せるのは、引数が 1 個の呼び出しだけです。関数値は引数を段階に分けて受け取ることがあり、一時値を貸すと後の引数が最初の段階より前に評価されるためです。`let show = \a b -> Debug.print a` では `a` の型が `Debug.print` の仮引数から `ref 'a` に決まるので、`show 1 2` は `E1013` です。`let one = 1` で束縛して `show one 2` と渡すか、`\(a: i64) b -> Debug.print a` のように仮引数の型を書きます。
結果の型がまだ決まっていない呼び出し（結果の型が型変数そのもの）を `ref T` の仮引数（無修飾の型変数の仮引数も）へそのまま渡しても、引数が結果を値の型に決める呼び出しは、`let` で束縛してから渡したときと同じく、結果が一時値として貸されます（`id (Owned.call (ref next) input)`、`id ((\value -> value + 1) input)`、`id (Array.get 0 xs)`、`String.len (Maybe.get m)`、`Debug.print (Maybe.or 0 m)`、`Text.length (Text.trim text)`、`Array.fold f 0 xs`、`id (id input)`・`id (id 41)`。A27・G99）。型検査は、結果を引数から受け取りうる引数のうち、仮引数が結果を含む関数の型である引数（`apply f x`）、結果の型変数を型引数に含む仮引数へ渡す呼び出しやリテラル、および結果の型変数を型に含む局所の値を使う引数を検査する直前まで、結果の型を `ref T` と推測するのを待ちます。仮引数の型が結果の型変数そのものまたはその参照（`'a`・`ref 'a`）である引数では、渡された実引数がその参照段数以上の参照を持つ場所（`let r = ref s` に対する `size (id r)`、または他の仮引数が型変数を包まない値仮引数の場所 `String.len (id s)`）または必要な段数を超える明示の `ref` であり、かつ呼び出しの型クラス制約が参照型を許容する場合にのみ結果の型変数が `ref T` に決まり（その参照がそのまま通ります）、それ以外の値の実引数では値の型に決まって結果が一時値として借用されます（数値リテラルの型も参照に決まりません）。関数を受け取る呼び出し（`apply f x`）では関数の引数の前で推測が入るため、結果が値に決まらない場合は `let` で束縛するか `ref (...)` を明示します。また、結果の型変数を型引数に含む仮引数へ呼び出しやリテラルを直接渡すと、その引数を検査する直前に推測が入るので `ref T` に決まります。内側の引数が借りられる場所なら、その参照が渡るので通ります（`String.len (Maybe.get (Maybe.Some s))` は `s` を借ります）。一時値なら `E1013`（`String.len (Maybe.get (Maybe.Some "hi"))`）、値の配列リテラルなら `E1003` です（`id (Array.get 0 [a, b])`）。`let` で束縛するか `ref (...)` と書けば通ります。結果の型変数を型に含む局所の値から呼ぶ呼び出し（`let get = Array.get` の後の `get 0 xs`）も推測を待たないので、`id (get 0 xs)` は `E1003` です（`let r = get 0 xs` と `id r` は通ります）。結果の型を引数ではなく文脈だけが決める呼び出し（`ref Monoids.All` の仮引数へ渡す `Monoid.empty ()`、結果だけが型変数のクラスのメソッド）は、最後の引数の後の推測で `ref T` に決まり、参照の型のインスタンスが無いので `E1005` です（`no instance for Monoid.Monoid<ref Monoids.All>`）。型を書かない `let` で束縛しても同じなので、`let r: Monoids.All = Monoid.empty ()` と型を書くか、`ref (Monoid.empty ())` と書いてください。

なお、`Index` クラスで結果が基底データを借用するビュー（`Tensor.View<'a>` や `MatrixView<'a>` など）を返す添字は、配列のスライス `ref values[a..b]` と同じく常に `ref t[[...]]` のように `ref` を付けて記述します（関数の実引数として渡す位置でも `ref` は省略できず、省略すると `E1042` になります。`ref` は添字式に吸収され、式の型は `Tensor.View<'a>` そのものです）。

<!-- rule: SYN-006 -->
`ref`、`ref mut`、および `deref` のオペランドは単一の「構文項（term）」として解釈されます。項とは、識別子名、リテラル、丸括弧で囲まれた式、ならびにそれに後続する `.field` アクセス、`[index]` 添字アクセス、隣接した `(...)` 関数適用、またはネストした前置単項演算（例: `ref deref r`）などを指します。
オペランドの後ろにさらに空白区切りで引数が後続するような曖昧な記述（例: `deref f x` や `mark ref mut value 1`）は構文エラー `E0002` として拒否され、`deref (f x)` と `(deref f) x` のどちらかに勝手に解釈されることはありません。意図に応じて `deref (f x)` や `mark (ref mut value) 1` のように明示的に丸括弧でグループ化してください。
ただし、関数の最後の引数である場合（例: `replace ref mut text`）や、直後に二項演算子、`as`、または代入記号 `=` が続く場合（例: `deref r + 1` や `deref r = value`）は、結合が一意であるため丸括弧によるグループ化は不要です。

記号形式については、式の先頭に現れた場合は従来どおり優先度 15 の単項前置演算子として機能し、例えば `*get r` は `*(get r)` として解釈されます。
関数呼び出しの引数位置においては、直前に空白があり、かつ直後に空白を置かずにオペランドが密着している `&`、`&mut`、`*` が前置引数演算として認識され、その対象オペランドはキーワード形式と同一の単一の構文項となります（例: `f &x y`、`f &mut x 1`、`f *r 1`、`f &mut *r` など）。
一方、演算子の両側に空白が置かれた `a * b` や `a & b`、ならびに空白が一切ない `a*b` や `a&b` は通常の二項演算子として解釈されます。
仮に `a *b` のように記述した場合は、関数 `a` に対して引数 `*b` を渡す関数適用として解釈され、型エラーが発生した際には二項演算子の書き間違いを指摘する親切なエラーメッセージが表示されます。

<!-- rule: EVL-012 -->
共有借用（`ref T`）は同一の所有対象に対して同時に複数発行して並行参照することが可能ですが、排他借用（`ref mut T`）が有効である期間中は、同一の所有者に対する他のすべてのアクセス（読み取り・書き込み・再借用）が完全に遮断されます。
ローカル変数を可変に宣言したい場合は、`let mut name = value;` または `fn f mut name = ...` の構文を使用します。
変数への再代入 `name = value;` や、参照先メモリの置換 `deref reference = value;`（記号形式では `*reference = value;`）は、値全体を新しい値で完全に上書きし、古い所有値のデストラクタを安全に実行してメモリを解放します。
代入式の評価結果型は `unit` であり、評価順序は常に「右辺の評価 → 代入先プレースの特定」（添字への代入 `b[k] = v` では、右辺の後にベース `b`、次にキー `k` の順）で確定します（なお、通常の `let` 束縛はデフォルトで厳格な不変です）。
複合代入 `p += e`・`-=`・`*=`・`/=`・`%=`・`&=`（`&&&=`）・`|=`（`|||=`）・`^=`（`^^^=`）・`<<<=`・`>>>=`（型は `unit`）は、組み込みの算術・ビット演算を持つ型（算術 5 種は整数・浮動小数点・SIMD 数値ベクトル・`string`・`utf8string`、ビット・シフト 5 種は `Bits` 組み込みインスタンスを持つ整数型および非浮動小数点 SIMD ベクトル型。`bool` は二項ビット演算と同様に `E1005`）では `p = p op e` と同じ意味に下がり（ただし `string`・`utf8string` の `+=` は、対象がフィールド・要素・参照の先のとき古い値を場所から借用して読み、所有者からムーブしません。単純代入 `p = p + e` は左オペランドをムーブするため、これらの場所では `E1012` です）、組み込みでない型では算術 5 種について組み込みクラス `AddAssign<Target, Rhs>`〜`RemAssign<Target, Rhs>`（メソッド `add_assign :: ref Rhs -> ref mut Target -> unit`）のインスタンスがあるときだけ in-place で更新し（確保する `p = p + e` へ黙って落ちない。ビット・シフト複合代入は組み込み `Bits` 型専用で、非組み込み型では `E1005`）、`IndexBorrowMut<Self, Key, Output>`（std 限定、`ref mut t[1..3, ..]`・`ref mut t[[…]]` で `Tensor.Mut<'a>` の書き込みビューを返す）と組んでビューや要素への `t[1..3, ..] += u`・`t[i, j] += 1.0`・`t[i, j] |= 1` も書けます。
可変参照自身を保持する変数について、単に参照先のメモリを置換するだけであれば、参照変数自身を `mut` として再代入可能に宣言する必要はありません。
リストの特定要素や文字列の特定コード単位・バイトをその場で書き換えることは禁止されています。一方、可変なオーナー（`let mut`）または排他参照（`ref mut`）をルートとし、途中の段がレコードのフィールドまたは配列・排他スライス・固定長配列の要素である場所への代入（`b.n = 5`、`values[index] = value`）、複合代入（`b.n += 1`、`model.w += g`、`ts[i] += y`）、排他借用（`ref mut b.n`、`ref mut b.xs[0..]`、`ref mut values[index]`、`ref mut values[index].field`、`ref mut model.w[[…]]`、`Array.write 0 9 b.xs`）が許されます（添字の評価順序はベースを共有ガードした状態で添字を評価するため、`ref mut values[mutate (ref mut values)]` のような自己変更は `E1014` で拒否されます。リスト・`Vec` 添字要素・タプル成分への直接の排他借用はありません。一方、名前付き共用体の `ref mut U` に対する `match`／`if let` では、ペイロードおよび入れ子のタプル・レコード成分を `ref mut` として束縛できます）。
コレクションは共有されている間は不変であり、配列・排他スライス・固定長配列の要素は、添字代入 `values[index] = value` および場所の排他借用 `ref mut values[index]` に加え、排他スライス `ref mut [T..]` を対象とする `Array.at_mut index slice :: ref mut T`（範囲外は `BoundsCheck` トラップ、`@no_alloc`・`@no_copy`）、`Array.try_at_mut index slice :: Maybe<ref mut T>`（範囲外はトラップせず `None`、`@no_alloc`・`@no_copy`・`@no_trap`）、`Array.write`、`Array.swap_in`、`Array.sort_mut` によってヒープ確保ゼロでその場で参照・更新できます（同一配列の異なる 2 要素を同時に排他借用する場合は `Array.split_at_mut` を用います）。
また配列やリストは、多次元や共有参照を経由する場合も含めて、要素型として排他借用参照 `ref mut T` を格納することはできません。
共有参照を要素に持つコレクションを構築することは可能ですが、借用チェッカーにより、そのコレクションを経由した最終アクセスが完了するまで、参照先の実体を書き換える操作は安全に拒否されます。

<!-- rule: OWN-007 -->
排他参照 `r` から一時的に別の排他参照を貸し出す（再借用する）場合は `ref mut r`、読み取り専用として貸し出す場合は `ref r` と記述します（記号形式では `&mut *r` または `&*r`）。
共有参照に対して不当に排他参照を取得しようとする記述は、コンパイルエラー `E1014` となります。
貸し出された再借用参照が生存している期間中は、元の排他参照自身を直接使用したり他の場所へ move したりすることはできません。
借用は、後続のコード（同一の文・式の中の後続の部分、分岐枝、および全体代入の右辺の後の代入先を含む）でその参照が二度と使われないことが静的に確定した時点で安全に終了しますが、ループ本体内の全体が参照する変数、条件分岐の合流地点、および配列要素間のエイリアス関係などは保守的に安全側に倒して検証されます。
いずれかの実行パスで move された値は、分岐合流後に使用することはできません。排他参照をそのまま別の関数へ引数として渡した場合、関数の仮引数型に応じて自動的に共有または排他の再借用が行われるため、呼び出し先関数の実行が終了すれば、呼び出し元のスコープで元の排他参照を再び安全に使用できます。
関数の戻り値や部分適用されたクロージャが借用参照を内部に保持して脱出する場合は、その戻り値やクロージャが最終使用される位置まで借用期間が自動的に延長されます。
なお、排他参照を後から何度でも呼び出し可能な部分適用関数（クロージャ）の内部へキャプチャして永続化する操作は、データ競合を防ぐため `Capture` 制約によって安全に拒否されます。
記号形式における `&mut r` は再借用（reborrow）ではなく、参照変数 `r` 自体のメモリアドレスに対する排他借用（多重ポインタの生成）を意味する点に留意してください。

借用参照を戻り値として返却する関数では、関数本体が返す借用（loan）が確かに入力引数に由来する正当な借用であるかどうかが厳密に検査され、呼び出し側においては返却された参照の生存期間が、借用元の入力引数の生存期間と自動的に関連付けられます。
借用参照を一切含まない `None` や、必ずパニック・トラップを引き起こす関数の戻り値シグネチャに参照型が含まれていた場合であっても、入力引数の参照個数のみを理由として機械的にコンパイルを拒否することはありません。
標準の推論ルールにおいては、複数の参照入力のうち具体的にどれを返却したかに応じたライフタイムの極限的な短縮は行わず、パターンマッチ内で生成された一時的なローカル変数への参照を関数の外部へ返却することは厳密に禁止されています。
無名ラムダ式においては、キャプチャされた参照も引数と同様に入力借用として安全にカウントされます。また、借用参照を保持している可能性のある関数値引数も、保守的に借用元として扱われます。
ローカルスコープ内で生成された所有値への参照、ブロック式を抜けると無効化される参照、および参照の寿命を超えて生存する変数への不正な代入はすべてコンパイルエラーとなります。
共有借用フィールドを保持するレコード型は、コピー、move、部分フィールドの move、構造体の入れ子、およびクロージャへのキャプチャを通じて借用元（loan）の生存期間情報を正確に引き継ぎます。元の所有者の寿命を超えた関数の外への返却と、tzroutine への捕捉などのスレッド間送信は禁止されています。
リージョンを明記した排他借用フィールド（`ref mut {r} T`）は後述の「排他借用フィールド」で説明します。
なお、多重にネストした参照に対する高度な大域的推論や、関数引数以外の一般的な式における一時値の自動的な寿命延長（lifetime extension）は現在サポートされていません。そのような複雑な借用関係を構築する場合は、対象の一時値を事前に `let` によって明示的なローカル所有変数へ束縛してください。

#### 利用者定義の解放（Drop）

<!-- rule: OWN-023 --> <!-- rule: OWN-024 --> <!-- rule: OWN-025 --> <!-- rule: OWN-027 -->

ファイルディスクリプタ、ネットワークソケット、OS の各種リソースハンドルなど、メモリ以外の外部リソースをカプセル化する場合、ユーザー定義の `record` や `union` に対して言語組み込みの型クラス `Drop` のインスタンスを定義することで、値の生存期間が終了したタイミングで確実に 1 回だけ自動クリーンアップ処理を実行させることができます。これに伴う特別な予約語や新構文の追加はありません（なお前述のとおり、標準ライブラリの `File.Handle` は `Drop` ではなく、明示的な `File.close` または `File.with_open` を用いてクローズします。[File.Handle](#filehandle) を参照してください）。

```text
extern def drop_log :: i64 -> unit
record Resource { id: i64, name: string }
instance Drop<Resource> {
    fn drop value = drop_log value.id
}
```

- インスタンス宣言のヘッドには、ユーザーがソースコード上で明示宣言した `record` または `union` を指定し、すべての型引数には互いに重複しない独立した型変数を指定する必要があります（例: `Drop<Handle<'a>>`）。
  組み込み型、標準ライブラリ提供の型、一部の型引数のみを具体化した宣言（例: `Drop<Handle<i64>>`）、およびトレイト境界などの制約を付与したインスタンス宣言は `E1016` エラーとなります。また `deriving (Drop)` による自動導出は `E1025` エラーとなります。
- メソッドシグネチャは `drop :: ref mut 'a -> unit` であり、コンパイラが自動生成する drop glue コードから呼び出されます。ユーザーコードの通常式から `Drop.drop` を直接呼び出そうとする記述は `E1016` エラーとなります。
- `Drop` を実装した型（以下、Drop 型）は、内部フィールドの型構成にかかわらず自動的に Copy 型ではなくなり、通常の関数値（クロージャ）や部分適用に関数環境としてキャプチャすることは禁止されます（`E1005`）。ただし、`tzroutine { }` の本体へ所有権を移譲して送信することは可能です。 <!-- rule: OWN-026 -->
  また C 言語 ABI との互換性を持つスカラーレコードとして最適化されることもなく、`export` や `extern` の境界を跨ぐ値として使用した場合は `E1008` エラーとなります。
- drop glue は、ユーザーが定義した `drop` メソッドを 1 回実行した後に、内部の各フィールドや共用体ペイロードのリソースを宣言順に従って安全に解放します。再帰 union のノードでは、ノード自身の `drop` を実行した後に、再帰しない子でない部分を宣言順に解放し、再帰する子ノード（配列などのコレクション内の子を含む）を末尾から先頭へ（それぞれ部分木ごとに）解放します。スコープ内部における複数の束縛変数は、宣言された順序とは逆の順序（LIFO）で解放されます。
  変数のスコープ終了時、`break`、`continue`、`return` による制御の脱出時、代入によって上書き破棄される古い値、評価後に破棄された一時値、コレクションの要素群、本体で使われなかった tzroutine の捕捉値、ならびに再帰 union の各ノードに対して同一の解放ルールが厳格に適用されます（なお、すでに他所へ move 済みの領域に対して `drop` が呼ばれることはありません）。
- Drop 型の内部から非 Copy なフィールドや共用体ペイロードのみを個別に move すること（値によるパターン束縛や一時値からの個別フィールド抽出を含む）、ならびに Drop 型に対して `{ value with ... }` のレコード更新構文を適用することは `E1012` エラーとなります。ただし、Copy 型フィールドの読み出し、`ref` による借用、および構造体全体の一括 move は許可されます。
  `drop` メソッドの本体において、引数全体を `deref value = ...` によって上書き置換しようとする行為は、古い値の解放処理が同一の `drop` を再帰的に呼び出して無限ループに陥るため `E1012` エラーとなります。
  同様に、呼び出し先の関数によって中身が置換される危険を防ぐため、引数を別の関数へ `ref mut` で渡すこと（参照そのものの move を含む）も `E1012` エラーとなります（値の読み出しや `ref` による共有借用は安全に行えます）。
- 再帰 union の解放処理はスタックを消費しない安全な反復ループによって行われ、ノードごとに `drop` を呼び出して子でない部分を宣言順に解放した後に、子ノードを先頭から順に待機スタックへ積んで末尾から先頭へ取り出しながら部分木ごとに解放します。これにより、100 万段を超える極めて深い木構造であってもスタックオーバーフローを起こさずに完全に回収されます。
- プログラムがトラップ（パニック）した際はスタックアンワインドは行われず、未実行の `drop` が実行されることはありません。`drop` メソッドの内部でトラップが発生した場合は通常の言語トラップとして処理され、`--trap-info` オプションによって `drop` 本体のソース位置が正確に報告されます。
- 非再帰の Drop 型の値は、構造体の末尾に 1 バイトの生存管理フラグ（およびアライメント調整用のパディング）を保持します。すでに所有権が move された後のメモリ領域ではこのフラグが 0 に更新されるため、二重解放は確実に防止されます。
  Drop 型を持つ再帰 union では、引数を持たない nullary な case であってもヒープノード上に確保されます。なお、`Drop` を実装しない通常の型については、メモリ表現や生成される LLVM IR に一切のオーバーヘッドは発生しません。
- `use name = value` 構文は、通常の `let` と同様の不変変数束縛を行いますが、束縛対象の値型が `Drop` を実装していることを静的に要求します（`Drop` が実装されていない型を束縛しようとすると `E1005` エラー）。リソースの解放タイミングは通常の `let` と同様にスコープの終端です。ブロック式、関数本体、コンピュテーション式、および `tzroutine { }` の本体で使用可能であり、`use mut` のような可変束縛は文法違反（`E0002`）となります。なお `use` はコンテキスト依存キーワードであり、`use`（または後述の `use!`）の直後に変数名と `=` または `:`、あるいは `mut` が続く場合にのみ束縛構文として解釈されます（単なる `use x` は既存の同名関数 `use` の呼び出しとして解釈されます）。
- コンピュテーション式における `use! name = source` は、`let!` と同様に対象モナドから値を安全に抽出し、その結果を `use` 規則によって束縛します。なお、並列結合を行う `and!` と組み合わせることは構文上禁止されています（`E0002`）。コンピュテーション式の `let!` や `use!` の後続式は継続クロージャとして展開されるため、それより前に束縛された Drop 型の値を継続クロージャの内部で参照しようとするとクロージャへの捕捉違反として `E1005` エラーとなります。
- スコープの終了を待たずに早期にリソースを解放したい場合は、明示的に `Owned.drop value` を呼び出します。これにより対象値の所有権が即座に消費され、Drop 型であればその場で `drop` デストラクタが安全に実行されます。
- 関数値（クロージャ）の内部に Drop 型の値をどうしても捕捉させたい場合は、`Owned.function` の引数としてラムダ式をインラインで直接渡します。生成される `Owned.Function<'a, 'b>` 型は Copy ではなく、通常の関数値に再キャプチャすることもできず（`E1005`）、そのメモリ表現は完全にオペーク（内部表現非公開）です（`E1022`）。`Owned.call (ref f) x` は環境を借用した状態で何度でも呼び出すことが可能であり、関数値自身がスコープを抜けて破棄される際に、内部に捕捉されていた Drop リソースを確実に 1 回だけ解放します（なお、この所有関数値を `tzroutine { }` の本体へ移したり、`Routine.go` に渡して新しい tzroutine で呼んだりすることは可能です）。ラムダ式ではない関数値（変数に入れた関数値・部分適用・名前付きの関数・関数の引数）も渡せますが、その関数値が借用を持つときは `E1013`（`an owned function captures only owned values; this function value holds a borrow`）です。関数の引数の関数値は呼び出し側の借用を持ちうるので拒否されます。インラインのラムダ式が借用を持つ関数値を捕捉するときも `E1013`（`an owned function captures only owned values; a captured value holds a borrow`）です。後で実行する仕事を受け取る関数は、引数の型を `own Owned.Function<…>` にします。`Owned.call` を 2 つの引数に直接適用した結果（`Owned.call (ref f) x`・`x |> Owned.call (ref f)`）は `x` が貸す借用だけを持ち、`f` を借用しません（所有関数値は借用を持たず、本体は捕捉した値への参照を返せないため）。`Owned.call` から作った関数値（`Owned.call (ref f)` だけの部分適用・`let c = Owned.call`・`ref f |> Owned.call`）を通して呼んだ結果は `f` を借用したままで、その結果を使い終わるまで `f` は解放できません（`E1014`）。`Owned.function` 自体は直接適用するかパイプラインで適用し（`Owned.function g`・`g |> Owned.function`）、関数値にすると `E1013`（`must_apply_directly`）です。
  - インラインで記述するラムダ式の引数は厳密に 1 個である必要があります（それ以外は `E1006` エラー）。キャプチャ可能な値は `tzroutine { }` と同様に完全な所有値のみに限定されます（参照を含む型のキャプチャは `E1013` エラー）。
  - ラムダ本体からは捕捉した値を読み取るか `ref` で借用することのみが許可されます。Copy でない捕捉値（drop glue を持たないハンドルを含む）を勝手に move することは `E1012` エラーとなります（パターンマッチを行う場合も `match ref x with` のように借用マッチを使用してください）。
  - 変数に一度代入されたラムダやパイプラインを経由したラムダは通常の関数値として扱われ、前述の厳格な `Capture` 制約が適用されます。

```text
let log = File { handle: open_log () }
let write = Owned.function (\line -> write_line (ref log) line)
Owned.call (ref write) "start"
Owned.call (ref write) "stop"   // write のスコープ終了時に log が確実に 1 回だけ自動クローズされる
```

本仕様は Rust の所有権・デストラクタモデルをベースにした安全なサブセットであり、Rust のすべての言語構文、トレイトシステム、および複雑なライフタイム機能を完全に網羅するものではありません。

#### 名前付き Region

```text
record View<'a> {r} { value: ref {r} 'a }
record Counter {r} { value: ref mut {r} i64, step: i64 }
union RespView {r} = Bulk of ref {r} [ubyte] | Integer of i64 | Null
def first {r s} :: ref {r} string -> ref {s} string -> ref {r} string = \left right -> { assert (right.length > 0); left }
def view {r} :: ref {r} i64 -> View<i64> {r} = \value -> View { value: value }
def parse_one {r} :: ref {r} [ubyte] -> Maybe<(RespView {r} * i64)> = \input -> Maybe.Some (RespView.Bulk input, input.length)
```

リージョン名（region name）には小文字の ASCII 識別子を使用し、`def`・`record`・`union` の宣言名（型パラメータがある場合は `<...>` の直後）に波括弧 `{r s}`（カンマ区切りも指定可能）を記述して明示宣言します。これは型変数の名前空間とは完全に独立した専用の名前空間を持ちます。
`ref {r} T`／`&{r} T`、および `ref mut {r} T`／`&mut {r} T` の記法で特定の参照のリージョンを指定し、`View<T> {r}` や `RespView {r}` のように借用参照を内包する集約型（borrowed aggregate）全体の生存リージョンを指定します。
関数の戻り値に指定されたリージョンと同名のリージョンを持つ入力引数がその借用元（loan）として対応付けられ、関数本体から返される実際の借用参照が宣言された入力引数以外のデータを指していた場合はコンパイルエラー `E1013` となります。戻り値の型は `View {r}` や `ref {r} T` のように全体へリージョンを付与する形式に加え、`Maybe<(RespView {r} * i64)>` や `Result<RespView {r}, DecodeError>` のようにリージョン指定の外部に未注釈の借用や自由な型変数を含まない複合型も記述可能です。戻り値のリージョンに対応する入力引数が複数存在する場合、戻り値の生存期間はそれらの入力引数の共通生存期間（積集合）として安全に制限されます。
名前付き関数に対する直接の完全適用呼び出しにおいては、戻り値のリージョンに関与しない無関係な入力引数の借用制約は呼び出し元で安全に除外されます。ただし、関数をファーストクラスの関数値として扱ったり部分適用したりした場合は、この高度な契約は型シグネチャへと持ち上げられず、従来どおりすべての入力引数の生存期間が保守的に統合して保持されます。
リージョンの明示記述を省略した場合は従来の自動ライフタイム推論が適用されます。名前付きの静的ライフタイム（static lifetime）の記法は言語仕様として存在しません。ただし、プレーンデータ定数への借用（`ref Table`。「読み取り専用の静的データ」を参照）は読み取り専用の静的データを指すので実行全体で有効で、region の検査を受けません。
未宣言または未使用のリージョン名の指定、スカラー値に対する不適切なリージョン指定、同一のパラメータ／戻り値／フィールド／共用体 case 内での独立した複数リージョンの混在（後述する多リージョンレコード・共用体の直接適用と、参照先のリージョンを書いた排他参照を除く）、高階関数型の内部へのリージョン指定（後述のリージョン量化を除く）、型エイリアス・リージョン未宣言の共用体（union）・定数（const）・ローカル型注釈へのリージョン指定は、すべて `E1013` エラーとして拒否されます。
なお、リージョン情報は型の同一性判定、型単一化（unification）、単相化、および生成される LLVM IR には一切影響を与えません。

```text
record Pair {r s} { left: ref {r} string, right: ref {s} string }
record Swapped {a b} { pair: Pair {b a} }
union EitherBorrow {r s} = Left of ref {r} string | Right of ref {s} string | Number of i64
def left_of {r s} :: Pair {r s} -> ref {r} string = \pair -> pair.left
```

1 つのレコード型または共用体（`union`）型に対して最大 16 個までのリージョンを宣言できます（17 個目の宣言は `E1017` エラー）。`def` 関数定義におけるリージョン数は、型のネスト上限と同様に最大 128 個まで宣言可能です（超過時は `E1017` エラー）。2 つ以上のリージョンを保持するレコード型や共用体型を使用する際は、宣言順序と厳密に一致する個数のリージョン名を並べて指定します（例: `Pair {r s}`、`EitherBorrow {r s}`。個数の不一致は `E1013` エラー）。
そのレコードや共用体の内部で借用参照を直接保持するフィールドまたは case ペイロードは、型注釈においてリージョン名を 1 つ明記する必要があります（省略時は `E1013` エラー）。なお、関数型や型変数のフィールド／ペイロードは、宣言されたすべてのリージョンに自動的に属するものとして扱われます。
単一のフィールド、case ペイロード、パラメータ、または戻り値が異なるリージョンを内包できるのは、型全体が多リージョンレコードまたは多リージョン共用体の直接適用である場合（例: `pair: Pair {b a}` や `EitherBorrow {r s}`）に限られます。
借用チェッカーはリージョンごとに借用元（loan）の生存期間を独立して追跡します。レコードリテラルの構築・更新、共用体 case の構築、フィールド読み出し、`match`／`if let` による case ペイロード分解（`Integer n` のように借用を含まない case の分解結果には借用制約が引き継がれません）、不変なローカル変数および引数、`if` や `match` の合流パス、ならびに名前付き関数の直接の完全適用呼び出しにおいてはリージョンが厳密に区別されます。一方で、`let mut` やループによって合流するローカル変数、関数ポインタ値、部分適用、クロージャによる環境キャプチャ、配列・リスト・タプル・リージョンを持たない共用体ペイロードへの格納、および生ポインタ参照の外側からの読み出しにおいては、すべてのリージョンの和集合として保守的に統合して扱われます。
上記のサンプルにおいて、`{ let short = "xy"; left_of (Pair { left: ref long, right: ref short }) }` という式は `long` の生存期間のみを引き継ぐため、内側のスコープを抜けてブロックの外へ安全に返却することができます（一方で `.right` の借用を外へ返却しようとした場合は `E1013` エラーとなります）。同様に、`EitherBorrow {r s}` から `Left s` を分解した結果は `r` の生存期間のみを引き継ぎ、`Number n` を分解した結果は元の借用元の変更や破棄の影響を受けません。

```text
def apply {r} :: ({s} ref {s} string -> ref {s} string) -> ref {r} string -> ref {r} string = \f text -> f text
def trim {s} :: ref {s} string -> ref {s} string = \text -> text
```

名前付き関数の引数型全体に限り、関数型の直前にリージョン宣言リストを配置することで、リージョン量化された高階関数型（例: `({s} ref {s} T -> ref {s} T)`）としてシグネチャを宣言できます。
関数本体においてその引数をすべての実引数を渡して呼び出した結果は、シグネチャが明示する入力引数由来の借用情報のみを正確に保持します。量化リージョン名は外側の関数自身のリージョン名とは異なる識別子である必要があり、内側から外側の関数リージョンを直接参照することはできません。
借用参照を内包する戻り値は単一のリージョンで修飾されている必要があり、その引数自身を `mut` として可変宣言することはできません。また、関数の戻り値、ネストした型、レコードのフィールド、ラムダ式の引数、およびローカル変数の型注釈にリージョン量化を記述することはできません（`E1013` エラー）。
このようなリージョン量化引数を持つ関数は、すべての引数を一度に渡す直接呼び出しのみが許可され、関数値としてのファーストクラスの受け渡しやカリー化部分適用は `E1013` エラーとなります。
実引数として渡すことが可能な関数は、名前付きリージョン契約が量化型を完全に満たす名前付き関数（先頭の引数を部分適用したものを含む）、本体コードが契約を満たすラムダ式（キャプチャ変数は入力引数としてはカウントされません）、および同一の量化型を持つ引数変数に限られます。それ以外の関数値や、環境キャプチャやシグネチャに現れない暗黙の入力から借用を返却する危険性のある関数を渡すことは `E1013` エラーとなります。
例えば `{ let short = "xy"; apply trim (ref long) }` は `long` の生存期間のみを安全に引き継ぎますが、`apply (\t -> r) (ref long)`（ここで `r` がローカルな `short` の借用である場合）のような危険な呼び出しはコンパイル時に安全に拒否されます。

#### 関数の結果が持つ借用

名前付きリージョンのない関数の呼び出しの結果は、型が参照を含むとき（`ref T`、`Maybe<ref T>`、参照を持つレコードなど）、すべての入力引数の借用を持ちます。本体が実際にどの引数を返すかは見ません。例外は、本体が借用をまったく返さないと示せる関数（`closed_returns`。`fn nothing _x = Maybe.None` の `Maybe<ref i64>` など）で、その結果は借用を持ちません。そのため、本体を借用を返しうる形に変えると呼び出し側が `E1014` などになることがあります。

型が参照を含まず、借用を関数値の環境にだけ持ちうる結果（関数値、`Maybe<unit -> i64>`、関数を持つレコード、関数を値に持つ `HashMap`、`Owned.Function` など）は、関数の型が環境の借用を表せないので、名前付き関数の直接の完全適用（それを完成させるパイプライン `x |> f a`、1 引数の関数への `x |> f` を含む）に限り、呼び出す関数の本体から決めます（A28）。結果が持つのは、本体の中で結果へ届きうる引数の借用だけです。引数が結果へ届くのは、本体の所有権検査で、その引数が呼び出し元から借りたものを表す loan が結果の値（または、その loan を親に持つ loan）に残るときで、捕捉・返却・結果へ入れうる関数（未知の関数値、クラスのメソッド、高階の組み込み関数、結果へ入れる既知の関数）への受け渡しが当たります。`def pass :: ref i64 -> own (unit -> i64) -> (unit -> i64)` の `fn pass _key f = f` の結果は `f` の借用だけを持ち、同じ型で `let g = \() -> String.len text` と `g` を返す本体の結果は `text` の借用を持ちます。`fn keep text = \() -> String.len text` と本体をラムダで書くと、ラムダの引数 `()` も `keep` の引数になるので、`keep (ref text)` は部分適用で、本体が `text` を使わなくても結果は `text` の借用を持ちます。

算術演算の型クラス（`Add`・`Sub`・`Mul`・`Div`・`Rem`・`Pow`・`Neg`）のメソッドはオペランドを共有借用で受け取りますが、その結果は、本体が「オペランドの中身だけを結果に入れる」（`returns_contents`）と示せる場合を除き、オペランドそのものの借用を保持します（GC34）。本体が何も呼ばず、セルを貸さず、クロージャ本体でもない場合は、中で作ったラムダが結果を返す前に実行されないため、フィールド（関数値など）を先にコピーする本体（例: `let first = a.run; let second = b.run; Parser { run: \text -> first text + second text }`）は中身だけと示せ、一時値のまま使えます。一方、オペランドへの参照を結果に捕捉する本体（例: `Step { run: \x -> { let first = a.run; ... } }`）や他関数を呼ぶ本体に一時値のオペランドを渡す演算（例: `step 1 + step 10`）は `E1013` になるため、オペランドを `let` で束縛するか、次のようにフィールドを `own` パラメータで受け取る補助 `def` に分けて書きます（ループ・戻り値・`Array.fold Add.add` でも一時値のまま使えます）。

```text
def sum_of :: own (ref string -> i64) -> own (ref string -> i64) -> (ref string -> i64) = \f g -> \text -> f text + g text

instance Add<Parser> {
    fn add a b = Parser { run: sum_of a.run b.run }
}
```

- 事実は特殊化した本文ごとに、呼び出しグラフの最小不動点として計算します（すべての引数を「結果に届かない」から始め、本文の検査が届くと示した引数を上げます。再帰呼び出しは、その本文が届くと示すまで届かないと仮定し、呼び出しの深さの帰納法で正しくなります）。ジェネリック関数の事実は具体化ごとに違いえます（クラスのメソッドを通して参照を捕捉する値を作る具体化だけが引数を保持します）。
- 書き込みの事実（A31、`ownership::StoreFacts`。A28 の健全さの主な理由）: 所有権検査は言語のすべての格納を追跡します。代入・`deref r = v`・region の契約を持つ関数は格納した値の借用を場所のオーナーへ足し、関数が受け取った参照（`ref mut` の引数、ロックがコールバックへ貸す `ref mut`）を通した `deref r = v` は借用を持つ値に名前付き region を要し、チャネルの要素・`OnceValue` の初期化関数・`Owned.Function` は借用を持たないと検査されます。それ以外に、受け取った排他参照やセルの先へ値を格納する組み込み関数（シード: `Array.write` は値（引数 1）を可変スライス（引数 2）の先へ、`SyncMap.__replace`・`Vec.push_mut` は値（引数 0）を `ref mut` の先へ格納します。`Vec.__extend_slice`・`Vec.__insert_slice`（C14。`Vec.extend_slice`・`Vec.add_range`・`Vec.insert_range` が呼びます）はスライス（引数 0、1）の要素が持つ借用、つまり参照先の中身を `ref mut` の `Vec` の先へ格納し、スライス自体の借用は格納しません。`Array.set`・`Array.fill`・`Array.blit`・`MatrixView.write` など、その場で書き込む std の関数はこれらを呼びます）は、格納する値の型が借用を持ちうるとき、書き込みの事実を持ちます。ほかの書き込む組み込み関数（`Simd.store`・`Bytes.store_*`・`Bytes.push_*`・`Atomic.store`・`Atomic.swap`・`Atomic.compare_exchange`）は数しか格納せず、`Vec.__extend_from_within`（C16。`Vec.extend_from_within` が呼びます）は同じ `Vec` の要素を複製するだけで、`Vec` のオーナーの借用の集合を変えません（調べた結果は `store_seed` のコメントにあります）。関数の書き込みの事実は、引数 `i` の値（またはその参照先の中身）の借用が引数 `j` の書き込み先へ入りうるという組、関数値の引数をどの引数で呼ぶかという高階の事実、分からないことを表す「すべて」からなり、特殊化した本文ごとに、A28 の事実・closed の結果と同じ呼び出しグラフの合同の最小不動点で求めます（どれも単調で、検査の回数の上限を超えたら、未確定の関数は「すべて」になります）。呼び出しの位置（直接の完全適用、パイプラインの完成、コールバックや関数値の引数として渡した名前付き関数・ラムダ・部分適用の置き換え）では、書き込み先のオーナーへ借用を足します。書き込み先は、排他の借用と、場所の型が借用を持ちうる可変セルに届く借用で、オーナーが持つ排他借用（`MatrixView.Mut` のビューが借りる配列）と `Rc`／`Arc` が共有するセルの先へも推移的に届けます。`Mutex.with_lock`・`RwMutex.with_write`・`Cond.wait_with` は、コールバックをロックの引数で呼ぶ高階の呼び出しとして扱うので、コールバックの書き込みはロックのオーナーへ届きます。`Seq.next` は列が持つ step 関数を `()` で呼ぶので、列を本体の見えない関数値とする呼び出しとして扱います（`Seq.to_array`・`Seq.map` など std の関数と `for x in seq` もこれを呼びます）。不変な `let` がラムダ・名前付き関数・部分適用（それらを `if`・`match`（すべてのアーム）・ブロック（その結果）で選んだもの、部分適用どうしの選択、`Owned.function` の引数）に束縛されていれば、その局所値の呼び出しにも束縛した本体の事実を当てはめ（その局所値の部分適用 `let g = w a` の後の `g x` とパイプライン `x |> w a` は束縛した引数を先に並べて当てはめ、部分適用そのものは何も格納しません。そうした値だけを要素に持つ配列リテラル・フィールドに持つレコードリテラルの要素・フィールドの呼び出しも同じ）、dyn のメソッドの呼び出しには、vtable のスロット関数（そのメソッドの instance）の事実を合わせて当てはめます。引数の一部だけを名前で受け取る instance があるメソッドの事実は「すべて」です。`==`・`<` などの演算子が利用者の instance へ貸す被演算子は、instance が参照そのものを格納するとき、被演算子の場所の借用を格納します（一時値なら `E1013`）。配列などの構造的な比較・ハッシュ・表示は、要素の型のメソッドを要素への参照で呼ぶものとして扱います。本体が見えない関数値（フィールド・要素・呼び出しの結果・`let mut` の関数値、`Owned.Function`、仮引数より多い引数を渡した名前付き関数の結果）の呼び出しは、関数値と借用を持ちうる引数の借用を、引数の書き込み先（排他の借用で、場所が借用を持てるもの。可変セルに届く借用。メソッドが書き込みうるか書き込める場所を返す dyn 型の値に届く借用）のすべてへ足します。さらに、自分の局所値・書き換える参照先・一時値の借用を渡しうる関数値の型（`lend_types`）やロックの中身の借用を渡しうる関数値の型（`lock_types`）では、渡した関数がその借用を残すと `E1013` です（GD22）。関数値の本体が、捕捉した関数や部分適用で渡した関数に自分の局所値やロックの中身の借用を渡し、その関数が借用を残すときは、関数値を作る位置で `E1013` です（GD22）。モジュールのどこかに、受け取った値か自分の環境の値を自分の環境が届く場所へ格納する関数値（そうした事実を持つラムダや部分適用、束縛した値の型を通して書き込みが届きうる関数値の呼び出しへ束縛した値を渡すもの（捕捉した関数値を渡すだけのものは数えない: 関数値の環境へ書き込むのはその関数値自身のコードで、それを捕捉した値はその型を受け継ぐ。捕捉したセルか排他参照から作った関数を渡すものは数える）、束縛した引数を通して書き込みが届きうるコールバックの組み込み関数の部分適用、受け取った関数値をそれが取るより少ない引数に当てはめる組み込み関数の呼び出し（`Owned.call (ref w) cell`、`List.mapr wr (ref cells)`。結果は組み込み関数がほかの引数から作る値を束縛するので、その型を通して書き込みが届きうるとき。取る引数の数が足りると分かる名前付き関数・ラムダのコールバックは除く。`builtin_partial_applications`）。`sink_flags`）があるときは、そうした関数値でありうる型（とそれを環境に持ちうる関数値の型。純粋性・規約・引数の型を囲む参照を除いて比べる。コードを実行する前に 2 つ以上の引数を取る関数値を作る所は、その一部の引数に当てはめた値が同じ環境を持つので、残りの仮引数の型（`partial_types`）も、モジュールがその型の部分適用を作りうるとき（`partial_results`: 関数値の呼び出し・パイプラインで結果が関数のもの、名前付き関数か組み込み関数が返す関数値への当てはめ、受け取った関数値を少ない引数に当てはめる組み込み関数、`new [T](n, f)`、コールバックを取る host 関数。式の種類ごとの網羅的な `match` で数える）は、作る所を問わず同じく数える）の呼び出しでは関数値の環境が借用する場所へも関数値と引数の借用を足し、そうした型の関数値を持つ型の場所も書き込み先に数えます。その関数値が格納先のセルを所有する（`Arc<Mutex<...>>` を値で捕捉する）ときは、コピーが借用なしにセルを共有するので、その型でありうる関数値の呼び出しや、そうした関数値を持ちうる型かセルに届く型の値を渡す見えない呼び出しが、引数の借用を、同じ条件の型のすべての局所値（と、その文の中で先に評価して後から束縛した値、呼び出し元のそうした値）へ足します（`Checker::store_hidden`）。ただし、値の出どころ（名前付き関数、そうした値だけを捕捉・束縛した関数値、そうした値だけのリテラル、それに束縛した不変な局所値とその部品、そうした値から `match` のパターンで取り出した値、本体がそうした値しか返さない名前付き関数の結果、そうした値をラップした `Rc`・`Arc` とそこから取り出した値。`mut` の仮引数は本体が代入しうるので追えない値。`OwnerScan`・`owner_facts`）からそうした関数値もセルも持ちえないと分かる値は、型が同じでも、呼ぶ関数値・渡す引数・格納を受ける局所値に数えません。値の破棄が実行する `drop` の本体が、値の中のそうした関数値に値の中身か値そのものの借用を渡しうるとき（`drop` の本文の `StoreFacts::hidden`）は、破棄のフックが同じ格納を行います（値の借用、または束縛した局所値の借用。一時値で値そのものの借用なら `E1013`）。モジュールが、そうした関数値を持ちうる型の値を、後で実行するコードへ渡す所（tzroutine の捕捉、チャネルの要素、owned function を受け取る組み込み関数（`Routine.go` など。`Owned.function` がそうした関数値をラップするとき）、`OnceValue` の初期化関数の結果、コールバックを取る host 関数の引数、region のない `Dyn.of` の値。A30 が渡す時点で借用を持たないことを検査する所）を持つとき（`CallFacts::escapes`）は、後からの格納を追えないので、借用のそうした格納は `E1013`（`task_capture_retains_borrow`）です（どれも安全側の制限）。本文が自分の局所値の借用を外部の書き込み先（`ref mut` の引数の先、呼び出し元から来たセル）へ格納すると、その位置で `E1013`（`store_local_borrow_through_reference`）です。暗黙に実行するコード（破棄、演算子、クラスのメソッド、dyn のメソッド）と関数値のコードもモジュールの関数の本文なので、本文の検査が値に与える借用は、見えないコードと値の破棄（下の 2 つの除外）を除けば完全で、事実（結果に届かない引数を除く）と読み通し（所有者の借用が示す中身を渡す）はそこから従います。closed の結果（`closed_returns`）は局所値の借用が束縛の後に増えないことを前提にするので、書き込みうる本文を持ち、結果が借用を持ちうる closed の関数は、本文の検査の結果が借用を持てば closed を取り消します（コールバックが `let m = Mutex.create ...` へ書き込み、`Mutex.into_inner m` から返す形）。取り消した関数は、コールバックとしても closed と数えません（`Mutex.with_lock` の結果の検査）。シード（格納プリミティブ）を借用を持ちうる型で使う関数が特殊化したモジュールに 1 つもなければ、書き込みの事実は何も求めません（追跡されない格納は必ずシードを通るため）。A28 の 8 回目のレビューで入れたプログラム全体の条件（借用を持ちうる値を `Array.write` などで格納する関数が 1 つでもあれば、プログラム全体で事実も読み通しも使わない）は、A31 でなくなりました。関数値の仮引数の呼び出しの高階の事実は、仮引数そのもの・共有参照越しの仮引数のほかに、型注釈やパターンを書いたラムダの仮引数（`\(use: T) -> ...` は仮引数の `match`）、仮引数を `match` で取り出した値（タプル・レコードのフィールド、共用体の中身。OR パターンはどの選択肢も同じ所のとき）、仮引数のフィールド（`p.handler x`）の呼び出しにも記録し、呼び出し元は実引数のその部分（リテラルの成分、不変な局所値に束縛したリテラル）の関数値の事実を当てはめます。分からなければ実引数全体を本文の見えない関数値として扱います。パターンが照合した場所をその場で見る変数（参照の先などを照合した、借用を持たない非 Copy の値）の借用は、呼び出し元の書き込み先・セルを所有する関数値の環境・高階の事実の出どころでは、照合した場所の借用として扱います（共有参照の仮引数の先なら呼び出し元のデータの借用で、`ref r.name` と同じく呼び出しの位置で検査します。書き込める仮引数の先は、本文が後で照合した値を置き換えうるので局所値の借用のままです）。書き込める仮引数の先の借用を呼び出し元のデータか、呼び出し元の値と共有しうる関数値の環境へ格納すると、その借用は本文の残りの間生きている（どの局所値も持たない `State::kept`）ので、本文のその後の仮引数を通した書き込みは、借用した場所に届くなら `E1014`、届かない（別のフィールド）なら受理です。関数の事実の組のうち、`ref mut` の仮引数の先の共有の借用だけを格納する組（`StoreFacts::shared_only`）は、呼び出し元が新しく作った `ref mut` の借用を渡すと、書き込み先に同じ場所の共有の借用を残します（`ref mut` の借用は呼び出しで終わるため。呼び出し元はその後も値を読めます）。書き込める仮引数の先の借用を関数値の仮引数の呼び出しへ渡した本文が、その後で仮引数を通して借用した場所に届く書き込みをする（仮引数のムーブを含む）と、その高階の事実のその引数は呼び出しの後まで残せないもの（`Source::overwritten`）になり、呼び出し元は、受け取った値を残しうる関数値を渡すと `E1013`（`store_local_borrow_through_reference`）です。仮引数の共有の借用（読み取りの仮引数へ関数値の仮引数を貸す `put v use`）の呼び出しも、仮引数の呼び出しとして記録します。局所の所有者をムーブして渡した呼び出し先の事実や見えないコードがその値へ格納するときも、値の型がブロックを持ちうるなら、ブロックの共有が行った先へ格納します（`store_exported_into`）。高階の事実の出どころと隠れた環境の事実も、`ref mut` の仮引数の先の共有の借用だけを渡す・格納するもの（`Source::shared`、`StoreFacts::hidden_shared`）を記録し、呼び出し元が新しく作った `ref mut` の借用を渡すと、同じく共有の借用を残します。関数値の仮引数の呼び出しへ渡す局所の所有者の共有（`Loan::share`）は、所有者の借用ではなく所有者が持つ借用を出どころとし、ブロックをその仮引数と、関数値が所有しうる隠れた環境へ書き出したものとします（`export_block`。その後のブロックのセルへの格納はそこへ届き、局所値の借用なら `E1013`）。ロック（`Mutex.with_lock`・`RwMutex.with_read`・`RwMutex.with_write`・`Cond.wait_with`）がコールバックへ貸す中身の借用（`Arg::locked`、高階の事実では `Source::locked`）は、コールバックの事実がその値（`Part::Value`）をどこかへ格納する、隠れた環境へ格納する、残しうる見えないコードへ渡すと、呼び出しの位置で `E1013`（`mutex_result_retains_borrow`）です。ロックの外では、ロックへの共有の参照だけで中身を置き換えられるためで、結果の規則（F10）と同じ理由です。中身が持つもの（`Part::Contents`: コピーした関数値、`Arc.share` の結果）は格納できます。エラーが名前を挙げる呼び出し先は、ラムダならそれを束縛した局所値、instance のメソッドならメソッドの名前です。
- 本文が借用を持ちうる値を入れた共有セル（`Mutex`・`RwMutex`・`OnceValue`・`SyncMap`・`Channel` などのチャネル・`ErrGroup`。`Atomic<i64>` や `Mutex<i64>` は数えない）を、呼び出しの引数・パイプラインの左辺・演算子の被演算子・ラムダの捕捉で渡す関数（型が、格納された値・参照先・`Rc`／`Arc` の中身・関数型の引数と結果の型をたどってそうしたセルに届く。`Mutex.with_lock (ref m) (put text)` は `ref m` でも `put text` でも渡します）は、その本文と、その中で作るラムダの本文（ラムダが渡すなら、ラムダを作る関数の本文も）で `Rc.share` などを読み通しません。セルは `Rc`／`Arc` が共有するブロックの中にありえ、ある所有者を通したセルへの書き込みは、書き込んだ所有者の借用には入っても、別の所有者から読み通したコピーには入らないためです（`Arc.share (ref a)` の後の `Mutex.with_lock (Arc.get (ref a)) ...`）。事実はそのまま使います（書き込みの事実が書き込みをオーナーへ届けます）。排他借用（`ref mut values`、`ref mut` の引数、それを持つタプルやレコード、`MatrixView.Mut`）は `Rc`／`Arc` のブロックの中へ届かない（`Rc`／`Arc` の中身はセルを除いて読み取り専用）ので、渡しても事実も読み通しも使います。ただし、Copy 制約の推論の段（抽象本文）は書き込みの事実を使わないので、排他借用か上のセルを渡し、かつ書き込みうる本文（借用を持ちうる具体的な型の値をシードで格納する、コールバックを実行する組み込み関数・関数値・初期化関数・dyn のメソッドなどを呼ぶ、またはそうした関数を挙げる本文。`store_candidates`）は、その段で A28 より前の規則（事実なし、読み通しなし）を保ちます。抽象本文の検査も診断を出すので、そうした本文を持つプログラムの受理は A28 より前と同じです。型変数の値の格納は数えないので、generic な std の関数（`Array.set`）を呼ぶ本文は数えず、`Array.write` を具体的な型で呼ぶ本文は数えます。
- 本文が借用を持ちうる値を、本文の見えないコードへ渡す関数も、事実を持たず読み通しもしません。見えないコードへの呼び出しは、callee が名前付き関数・組み込み関数の直接の参照でない呼び出し（引数・捕捉・局所値・フィールド・要素・呼び出しの結果・部分適用を入れた値、仮引数より多い引数を渡した名前付き関数の結果）、dyn のメソッドの dispatch、`Owned.call`、コールバックを実行しうる組み込み関数（型の引数が関数型か、関数を持つ std の型（`Owned.Function`・`Seq`）を含むもの、または制約を持つもの。`Array.map`・`Mutex.with_lock`・`Parallel.*`、コールバックを取る host 関数）へ関数を実行しうる値を渡す呼び出し、`new` の初期化関数です。そうした呼び出しをする関数（ラムダを持ち上げた元の関数とラムダの間でも伝わります）を、借用を持ちうる値と関数を実行しうる値（関数・dyn・`Owned.Function` に届く型）を含む全引数で呼ぶ本文も同じです。関数の型・dyn 型・`Owned.Function` は環境を表さないので、そのコードは受け取った値を、自分が捕捉し本文の別の入力も届くセルへ入れられます（`Arc<Mutex<…>>` を共有する書き込みと読み出しの関数値 `w`・`r` を受け取り、`w (\() -> String.len text)` を呼んで `\() -> r () + 1` を返す `pass`）。呼ぶ関数値の環境だけが借用を持ちうる呼び出し（借用を持ちうる引数を渡さない `t ()`）は、事実だけを捨て、読み通しはします（環境が持つものは検査が追った値から来るので、本文の値の loan は欠けません）。抽象本文では型変数を、関数を実行しうる値とも借用を持つ値とも数えず、型変数をレシーバとするクラスのメソッドを名前付き関数と同じに扱います（具体化は自分の事実で検査されます）。本文の値が結果の見えない場所に入るのは、書き込める場所への格納（書き込みの事実が呼び出しの位置でオーナーへ届けます）、見えないコードへの受け渡し、本文が作るラムダ、次の項目の値の破棄の 4 つだけです（tzroutine の捕捉・チャネルの要素・`OnceValue` の初期化関数・`Owned.function` の引数は借用を持たないと検査済みです。利用者の型の演算子は名前付きのインスタンスの呼び出しになり、クラスのメソッドは特殊化で名前付きのインスタンスか dyn のメソッドになり、`for x in seq` は `Seq` の関数の呼び出しになるので、どれも上の規則で数えます）。
- 値の破棄は、本文に呼び出しを書かずに、その値が持つ利用者の `Drop` 型の値の `Drop.drop` を実行します（スコープの終わり、再代入、使わない・ムーブしない引数、一時値、コンテナの要素、`Owned.drop`、末尾呼び出しの前、値を受け取った関数の中）。`Drop.drop` は破棄する値だけを受け取るので、ロックや捕捉した関数値の呼び出しを通して、その値の中身を値の中の `Mutex` などへ入れられ、そのセルを共有する別の入力や結果が後でそれを読めます。プログラムにそうした `Drop.drop`（本体が書き込める場所を渡すか、見えないコードへ渡す）があるとき、本文が受け取る・作る値で、型が破棄でコードを実行しうるもの（利用者の `Drop` 型、またはそれを持ちうる関数値・dyn 値・`Owned.Function`・tzroutine の本体を、格納された値として持つ型）の借用は、結果へ届くとみなします。そうした値に排他借用で届く引数（`deref target = v` は古い値を破棄します）も同じです。そうした値が借用を持つなら、その本文の `Rc.share` なども読み通しません。`HashMap.remove` の事実は変わりません（破棄する要素の借用は `map` のもので、結果はそれを持つため）。一方、そうした `Drop.drop` があるプログラムでは、借用を捕捉した関数の `Rc`（`Rc.new (\() -> String.len borrowed)`）を `Rc.share` した後で元をムーブすると、A28 より前と同じく `E1014` です。書き込みの事実（A31）の下では、さらに、どれかの `Drop.drop` が書き込みうる（`store_candidates`）とき、破棄でコードを実行しうる型の値を束縛する・局所値全体への代入で古い値を捨てる・フィールドへ代入する所と、束縛しない値（一時値: `match` の対象、呼び出しへ貸す・値で渡す値、フィールドを読むレコード、配列リテラルの要素。パイプラインの左辺を含む）を評価する所で、その値の借用を、その値自身の書き込み先（値が届く可変セルとそのオーナー）へ格納したものとして扱います（`Checker::drop_stores`）。そうした値を持つ本文は書き込みうる本文に数えるので、関数の中の破棄の格納は、その関数の書き込みの事実として呼び出し元でも当てはめます。局所値の借用を、呼び出し元から来たセルと一緒に持つ値は、そこで `E1013`（`store_local_borrow_through_reference`）です。位置は、束縛とその値の中の一時値では局所値の宣言、ほかは代入・呼び出しの式で、どれも解放より前なので保守的です。破棄でコードを実行するかは、値を作った式で決めます（ラムダは捕捉、部分適用は束縛した引数、リテラルは要素とその型自身の `Drop`、不変な局所値は束縛した値。共有セルに届く型は型で決める）。場所から読んだ関数値を呼ぶだけの呼び出しは何も破棄しません。関数が仮引数の値の一部を破棄するときの格納は、呼び出し元の実引数がそうした値を持つときだけ当てはめます（`StoreFacts::drop_only`）。`Drop.drop` の事実が、破棄する値そのものの借用（仮引数の loan そのもの）を格納するなら、束縛した局所値の借用を値の書き込み先へ格納し（`drop_keeps_self`）、一時値と値で渡す値が書き込み先に届くなら `E1013` です。場所の型が破棄でコードを実行しうるオーナーへ格納した借用も、`dropped` に加えます（作った後のフィールドへの代入 `held.t = t` を含みます）。破棄の順序: ブロックの局所値は宣言の逆順で破棄されるので、利用者の `Drop.drop` を実行しうる値（利用者の `Drop` 型の値と、それを環境に持ちうる関数値・dyn 値・`Owned.Function` を格納された値として持つ値。弱参照の先は数えません）が、同じブロックで後に宣言した局所値の借用を持つと、ブロックの終わりで `E1013`（`assignment_extends_borrow`、`'holder' keeps a borrow of a value that is dropped before it, ...`）です。利用者の `Drop` 型の値は、型が借用を持ちうる（参照・関数値・dyn 値・`Owned.Function` などを、弱参照の先を含めてどこかに格納する）ときだけ数えます（`drop_part_holds_loans`。`Drop.drop` は自分の値しか受け取らないため）。すべての経路でムーブした値（`State::moved_always`。合流では積をとります）だけを除き、一部の経路でだけムーブした値は数えます。`break`・`continue` と、`try` が受け止める例外は、抜けるスコープの局所値をその場で束縛の逆順に破棄するので、その位置でも同じ検査をします（`check_exit_drop_order`）。ガードが無く、何も検査しない選択肢を持つアームより後のアームは実行されないものとするので、ハンドラーにどの例外にも合うアームがあれば、生成された再送出のアームは外側の `try` へ何も送りません（型や条件で選ぶアームだけのハンドラーは、選ばれない例外が外側へ進みうるものとして検査します）。関数とラムダの仮引数も、本体の終わりで本体の局所値の後に宣言の逆順で破棄されるので、同じ検査をします（`check_parameter_drop_order`）。`match` のアームのパターンの変数も、アームの終わりで束縛の逆順に破棄されるので、同じ検査をします（参照の先をその場で見る変数は照合した値の一部なので除きます）。値が自分自身の部分の借用を持つとき（ロックのコールバックで `p.s` の借用を `p.h` の `Mutex` へ書き込むなど）は、レコードのフィールドは宣言順、タプルの要素は順に破棄されるので、借用した部分より後に破棄される部分か借用した部分自身の破棄が借用を読みうるなら `E1013`（`self_referential_store`）です。配列などの要素は添字を区別しないので、要素の型の破棄が借用を読みうるなら拒否します（ビュー `[T..]` の要素はその後ろの配列の要素として同じく扱います）。`Rc`・`Arc` のブロックの中の値の部分は、ブロックを破棄するときに同じ順序で破棄されるので、ブロックへの段は順序を保ちます。局所値全体への代入は、新しい値を作った後で古い値を破棄するので、古い値が持つ自分の部分の借用はその破棄の順序で検査し（逆の順序は代入の位置で `self_referential_store`）、代入とは競合させません（`Checker::replaced_value`。同じ借用をほかの値が持つなら `E1014`）。古い値の破棄は古い値自身の部分へ格納しないので、代入の後の局所値はムーブ・`ref mut`・フィールドの書き換えができます。`deref p = v` も、本体がその先へ書き込んだ自分の部分の借用を同じく検査して終わらせ（`replaced_target`。ほかの先へも書き込んだ借用、本体の局所値が先から読み返して持つ借用、`Rc`・`Arc` のブロックや参照の先など先の外でありうる場所へ書き込んだ借用、本体が先のセルの中身をほかの先へコピーした後、先の型が格納する型の `Drop.drop` が書き込みうるときは競合。書き込みやコピーがループの本体にあっても、ループの不動点がそれをループの後へ持ち越すので同じ。コピーした先を後で上書きしてもコピーは残りうるものとします。反復の始まりの状態は入口の状態と前の反復の終わりの状態の合流なので、ループの前に先へ自分の部分の借用を書き込んだ本体では、ループの中で置き換えてから新しい値のセルの中身をコピーするだけでも、合流した状態がループの前の借用と前の反復のコピーを同時に持ち、ループの中の置き換えが競合します。`if` の片方のブランチで置き換えてコピーした後の置き換えも同じ。安全側）、途中のほかの部分が借用を持ちえないフィールドへの代入（`bx.p = mkpo ()`）は値全体の代入と同じく扱います（`replaced_field`。それ以外のフィールドへの代入は古い値の借用を局所値に残します）。破棄の順序の判定は、保持する値が借用する局所値が持つ借用も保持する値のものとして数え（`Caller { f: read_cell (ref m) }` の後で `m` のセルへ書き込んだ借用）、`Rc.share (ref rc)` を束縛した局所値を通した借用は `rc` のブロックの部分の借用とし（その局所値を `ref mut` で貸した後は別の値。`rc` への値全体の代入は、その借用も古い値の借用として終わらせます）、参照が複数の値のどれかを指しうる呼び出し（`target (if c then ref a else ref b)`）では、自分の部分の借用をそれぞれの値に自分の分だけ残します。呼び出し先が残した借用の複製は親を持たないので、`ref mut`・`ref` の変数やパイプラインを通した呼び出しも、借用した部分の共有の借用だけを残します。関数値へ渡した仮引数の先の部分の借用（`f (ref p.h) (ref p.s)`）は、呼び出し元でもその部分の借用です。呼び出し先が `ref` の仮引数の先の部分の借用（`let t = ref p.s`）を同じ値へ格納するときは、呼び出し先で部分の順序を検査し、呼び出し元は実引数の場所より上だけを検査します。実引数が配列の要素を指すとき（`selfok (ref arr[0])`、`Array.iterr selfok (ref arr)`）は、借用とそれを持つ部分がその要素の中にあるので、要素の段も順序を守ります。`ref mut` の仮引数でも同じで、格納したのは共有の借用なので、呼び出し元の値はその後も自分の部分の共有の借用を持ちます（`ref mut p0` を新しく書いた呼び出し、`ref mut` の変数や仮引数を渡す呼び出し、関数値の仮引数・ラムダ・部分適用を通した呼び出しのどれでも。借用された部分の書き換えともう一度の `ref mut p0` は `E1014`）。呼び出し元が持つのは呼び出し先が借用した部分（`StoreFacts::self_paths`。4 段まで、仮引数ごとに 4 つまで。実引数の借用の場所の型が仮引数の先の型と同じときだけ、その場所に足します）の借用なので、借用されていない部分の書き換え（`p0.n = 9`）は受理します。`ref` の仮引数の先の部分の借用を別の仮引数の先へ格納する関数（`fn cross a b` が `ref b.s` を `a.h` の `Mutex` へ）の呼び出しでも、書き込み先の値は実引数が指す値のその部分の借用だけを持ち（`StoreFacts::kept_paths`。`shared_only` の組へ新しく書いた `ref mut` も同じ）、何も格納できない部分の借用を通して、その後の格納がほかの値へ届くことはありません。そのため `p1` を先に宣言した `cross (ref p2) (ref p1)` は受理し、同じ値を 2 回渡す `cross (ref p) (ref p)` は部分の順序で判断します。部分適用で束縛した引数（束縛した式が場所の借用なら、関数値の loan のうちその借用が作ったものだけ）、呼び出し先が関数値へ渡す仮引数の先の部分（`f (ref o.inner)`、要素の `f (ref arr[0])`、`Array.iterr`）も同じです。部分が分かるのは、実引数がその場所そのものを指す参照（場所の借用、参照の仮引数、それを束縛した不変の変数、`if`・`match` の選択、`Rc.get`・`Arc.get` と参照の引数をそのまま返す関数の結果）のときだけです（`Checker::points_at`）。ただし、フィールドや要素の場所の `Rc`・`Arc` の借用（`ref rs[0]`）は、`place_type` がブロックの中の値を読むので借用の型（`Rc<T>`）と合わず exact な loan にならないので、それを `Rc.get` した値を束縛した局所値は、書き込む値の側の実引数ならオーナー全体の借用、ラムダの捕捉やほかの引数と一緒に束縛した部分適用の引数なら関数値の値全体です（安全側）。書き込む部分の側の実引数が不変の参照の変数・`if`・`ref (deref q1)` のときは（参照の仮引数として受け取る関数へ渡す `outer (ref p2) q1` も）、呼び出しの再借用が `q1` の loan を親に持ち、`kept_copy` のコピーは元の親を持つので、書き込み先は借用元の値全体を生かします（その後のほかの部分の書き換え・ムーブは `E1014`。安全側）。ほかの呼び出しの結果は実引数の loan を持ちながら、その場所から届く別の値（`Rc.get (ref n.kids[0])` を返す関数の結果は子）を指しうるので、それを通した借用（呼び出し先の `let q = child b; ref q.s` も）、実引数の値が持つ参照の先の部分（`ref w.p.s`）、`let mut` の参照の変数、1 組で 5 つ以上の部分の借用は、実引数の値全体の借用です（安全側）。部分適用で束縛した式とラムダの捕捉は、関数値を作った所での評価で決めます（`bound_value`）: 束縛した借用の式（参照の変数 `q1` や参照の仮引数を渡す `ref (deref q1)` を含む）は、その評価で場所が exact だったときの loan（`borrow_loans`）を、捕捉した不変の局所値は、ラムダを作った所でその場所を指していたときの loan（`captured_loans`）を、その引数の値とします（再借用を束縛した局所値 `let q1 = ref (deref q0)` の loan は元の借用の loan を親に持つので、捕捉しても書き込み先が借用元の値全体を生かします。安全側）。束縛した参照の仮引数や参照の変数は、関数値を呼ぶ所ではもう生きていない（値を持たない）ことがあるためです（`fn via3 a b c = { let g = cross3 a b; g c }`、`fn outerl a b = (\(_u: unit) -> cross a b) ()`）。exact でない評価が 1 つでもあった式（`inexact_borrows`、`inexact_captures`）と、ほかの式は、関数値の値全体（束縛したすべての引数の loan）を持ちます（安全側）。`own` で関数値の仮引数を値で捕捉したラムダは、その解放が関数値の環境のコードを実行しうるものとして、ラムダが持つ loan を関数値の環境へ格納します（`drop_stores`。仮引数から受け取った値そのものの破棄ではないので `drop_only` にならず、`applypl (ref x) (crossd (ref p2))` は安全側に拒否します）。`drop_only` は不変で参照でない仮引数とその部分（`parameter_part`）の破棄だけなので、仮引数を `match` のパターンの変数や型注釈を書いたラムダの仮引数（`\$lambdaN -> match $lambdaN with h -> ...` に下ろされます）で受け取り直して破棄する値、仮引数を入れたレコード・配列・タプル・共用体のリテラル（`FR { f: f, k: 1 }`、`[f]`、`(f, 1)`、`Maybe.Some f`）の破棄、既定の読み取りの仮引数（参照の型）やそのフィールドを束縛した局所値（`let h = f`、`let h = r.f`）の破棄と、読み取りの仮引数を、それを破棄する関数へ渡す関数（`apply_facts_once` の `dropping_part`）の格納も、普通の格納になり、同じく安全側に拒否します（`own` の仮引数のフィールドを束縛した局所値の破棄は `drop_only` です）。自分の部分の借用を同じ値へ格納する事実でも、そうした借用は値全体の借用です。本体の見えない関数値へ `ref T` か `ref mut T` を渡す呼び出しは、プログラムのどれかの関数が `ref T`・`ref mut T` の先へ自分の部分の借用を格納するときだけ、その部分の借用を値に残すものとし（そうした関数がどれも部分の順序を守るなら、順序を守るものとします）、そうした関数が無ければ、引数自身の借用を引数の先へは格納しません（`CallFacts::self_borrow_types`・`self_borrow_paths`）。仮引数全体を捕捉した関数値を格納したときは値全体の借用として扱います。文の一時値は文の終わりで作った順（引数は左から、パイプラインは左辺が先）に破棄されるので、呼び出しが一時値の引数の借用を、それより後に作った一時値か自分自身に保持させ、その破棄が借用を読みうるなら、呼び出しの位置で `E1013`（`assignment_extends_borrow`）です。呼び出し先が仮引数をそのまま関数値へ渡すなら、その値は呼び出し元の実引数なので、実引数の式の位置と型で判断します（`Source::passed`・`Arg::origin`）。ほかに呼び出し先が関数値へ渡す値（`Array.map` が渡す一時値の要素など）は順序が分からないので、その値が指す一時値の型（参照・ビューなら参照の先、借用を持たない値ならその値自身の型。借用を持つほかの値は分からないものとして数えます）の破棄が借用を読みうるときだけ数えます。これらの検査は、ブロック・仮引数・アーム・脱出・一時値・値の部分のどれにも、同じ 1 つの規則（借用を読みうる破棄を実行する値は、それより後に破棄される値か、読みうる部分より後に破棄される自分の部分の借用しか持てない）を当てはめます。値で受け取った仮引数（`own` の仮引数）の中のセルは関数が所有するので、そこへ局所値の借用を書き込んでも呼び出し元のデータには届かず、仮引数の破棄の順序で検査します（参照や `Rc`・`Arc` の先のセルへは `store_local_borrow_through_reference`）。持ち上げたラムダの捕捉はこれに入りません: 関数値の環境が所有し、呼び出しはそのフレームへコピーして使うので、捕捉したセルは呼び出し元のデータとして扱い（`Owned.function` のラムダが捕捉したセルへ書き込む値は環境に残ります）、捕捉した値の借用は呼び出しのフレームの借用です（`Checker::capture_roots`）。どう借用を得たか（代入、その場の書き込み、ロックのコールバック、`Vec.push_mut`、セルを所有するレジストリ）は問いません。そうした値の借用は、本文が後で使わなくてもスコープの終わりまで生きます（破棄が使うため）。そうした値が持つ `Rc`・`Arc` の共有は、本文が後で使わなければ、所有者の借用ではなくブロックが持つ借用（とその後の中身）を表します。共有の loan はその値から共有の元の所有者への道だったので、その後でその値へ格納した借用（生きている `Rc.get (ref r)` を通したもの）は、元の所有者へも格納したものとして扱います（`keep_for_drop`・`share_sources`。元の所有者がブロックを最後に破棄しうるため。型の判定（`export_shared_block`: 局所値の型と元の所有者の型の両方が届く、セルを持つブロックの型。共有したブロックの型、それが中に持ちうるブロックの型、元の所有者のほかの部分が持ちうるブロックの型。元の所有者の型が dyn の値か型引数に届くなら、局所値の型が届くすべてのブロックの型。dyn の値のメソッドは中身の場所の参照を返せ、型の走査はその中を見ないため。局所値の型がそうした値に届くなら `HIDDEN_BLOCK` で、dyn の値か型引数かセルを持つブロックに届く型の値への格納をすべて）なので、そうした型を持ちうるほかの局所値（同じ型の別のブロック、`Maybe<Rc<T>>` のフィールドを持つレコード、それを中に持つ別の型のブロック、元の所有者のほかのフィールドが持ちうる型の無関係なブロック。ブロックを持たない値でも）への格納も元の所有者へ届きます。dyn の値か型引数に届く型の値への格納は、ブロックの共有が届いたどの先へも届きます（`store_exported_into`）。共有を呼び出し元の書き込み先・隠れた環境・持ち続ける局所値へ入れた所有者の型がそうした値に届くときも、`export_block` が `HIDDEN_BLOCK` を記録します（dyn の値の中のブロックは、所有者の型が示さなくてもセルを持ちうるため）。安全側。局所値の型だけが届くブロック（`record RH2 { rc: Rc<PairOk>, other: Rc<Other> }` の `Rc<Other>`）は元の所有者が解放しえないので、そこへの格納は届けません）。`Rc.get (ref r)` の loan は `r` の loan なので、ほかのオーナーがブロックを生かしていても、それを持つ値は `r` より後に破棄されるなら `E1013` です（安全側）。参照の仮引数の `Rc`・`Arc` から関数の中で作った共有（`Rc.share r`）は、`share_loans` が外部の loan に共有マーカーを付けないので仮引数の借用のままで、その破棄（`drop_stores`）が借用をブロックのセルへ格納するものとして記録され、呼び出し元のオーナーは自分自身の借用を持つものになります（安全側）。弱参照（`Rc.Weak`・`Arc.Weak`）の破棄はブロックの値の `Drop.drop` を実行しません。
- 抽象本文での Copy 制約の推論では、型変数を含み loan を運ばない型の値（`f x : 'v`）は loan を持たないので、そうした値（束縛・代入・書き込みでエスケープするものを含み、具体的な型で loan を運ばない式に丸ごと消費される値を除く）が使う引数、またはその引数から束縛した局所値を使う引数も保持にします。
- 本文の検査が失敗する関数、引数の型が型変数で借用が見えない引数（抽象本文での Copy 制約の推論のときだけ）、借用を `Owned.Function` の中にだけ持ちうる引数（`Owned.Function` と、それだけに借用を持ちうるレコード・タプル・コンテナ・union）、名前付きリージョンの契約を持つ関数、組み込み関数をラップする生成関数、`Drop.drop` と tzroutine の本体は、すべての引数の借用を保持します。部分適用の結果も、渡した引数をすべて捕捉します。
- 計算した関数の数の 8 倍と 1024 を足した回数の本文の検査で止まらなければ、まだ検査を待つ関数と、その呼び出し元（推移的に）の事実を捨て、すべての引数を保持します。ほかの関数の事実は、呼び出す関数の今の事実の下で求めたものなので残ります（借用検査の結果は保守的になるだけです）。
- `Rc.share`・`Rc.downgrade`・`Rc.upgrade`（`Arc` も同じ）の第 1 引数は、`ref rc` の借用ではなく、その借用が指す値の持つ借用（局所値なら借用した時点の loan、呼び出し元からの借用ならその借用自身）のコピーを結果に渡します。ただし、借用が指す値が呼び出し元の loan を持つとき（借用を持ちうる型の引数、ラムダの捕捉、それらの値を受け取った局所値と、その要素やフィールド）は、読み通さず `ref rc` の借用そのものを結果に渡します（A28 より前と同じ）。外部 loan は呼び出し元の値が持つものを表し、この本文からは中身が見えないためです（A31 より前は、`fn wrap arr = Arc.share (ref arr[0])` を、`arr` へ `Array.write` で借用する値を書き込んだ呼び出し元が呼ぶと、書き込む前の `arr` の loan しか渡らず、結果が借用元より長く生きました。書き込みの事実で呼び出し元の loan は完全になりましたが、この制限は念のため残しています）。コピーは同じ場所を借用するので所有者の解放やムーブは原本と同じく検査され、`Rc.get (ref rc)` のような所有者の借用が生きている間も結果をムーブできます。パイプライン `ref rc |> Rc.share` も同じです（[Rc / Arc](#rc--arc)）。`Rc.get` の結果は `rc` の借用です。関数の中の `Rc`・`Arc` の局所の所有者の共有を、呼び出し元の書き込み先（`ref mut` の引数の先、捕捉したセル）やセルを所有する関数値の環境へ格納すると、共有はその時点で所有者が持つ借用を格納し、ブロックがセルを持つなら、関数がその後でブロックのセルへ格納する借用もそこへ格納したものとして検査します（所有者、別の共有、中身の借用、弱参照から戻した値、所有者をムーブした先（局所値、所有者を値で受け取る呼び出し先、見えないコード）のどれを通しても届くよう、ブロックの型で判定します）。

#### 排他借用フィールド

```text
record Counter {r} { value: ref mut {r} i64, step: i64 }
record Meter {r} { counter: Counter {r}, scale: i64 }
record Note {r} { text: ref {r} string }
def swap_text {r s} :: ref mut {r} Note {s} -> ref {s} string -> ref {s} string
```

レコードのフィールドおよび非再帰の共用体（`union`）の case ペイロードには、リージョンを明記した排他借用参照 `ref mut {r} T`（Rust の `struct Counter<'a> { value: &'a mut i64 }` や `enum Edit<'a> { Write(&'a mut i64), Skip }` に相当）と、それを保持するレコードまたは非再帰共用体をリージョンを適用して置くことができます（例: `counter: Counter {r}`、`Advance of Counter {r}`）。
リージョンを省略した排他借用フィールド／ペイロードは `E1013` エラーです。排他のリージョンはレコード内の 1 つのフィールドの 1 つの位置だけが使用でき、共有借用フィールドには別のリージョンを付けます（例: `record Mixed {r s} { value: ref mut {r} i64, name: ref {s} string }`）。共用体では異なる case どうしは排他的な選択肢であるため同一の排他リージョンを共有できますが、単一の case ペイロード内で同一の排他リージョンを複数箇所に使用することや、再帰的な共用体に排他借用を持たせることは `E1013` エラーです。
配列・リスト・`Vec`・タプル・リージョン未宣言の共用体ペイロード・共有参照の内側に排他借用参照を置くこと、借用を保持する型を指す（参照先のリージョンを書かない）排他借用フィールド／ペイロード、および排他借用を保持する型で型変数を具体化すること（`Holder<Counter>`、`Maybe<Counter>` など）は `E1013` エラーです。
排他借用を保持するレコードや共用体は Copy ではなく、再利用可能な関数値へのキャプチャ（`E1005`）、tzroutine へのキャプチャと送信（`E1013`）、配列・リスト・`Vec` の要素（`E1005`）、リージョン未宣言の共用体ペイロード（`E1013`）、`export` の引数と戻り値（`E1008`）には使用できません。ローカル変数、引数、戻り値、およびタプルの成分にはできます。

`counter.value` を `ref mut i64` の引数に渡す操作や `ref mut counter.value` は一段の再借用（Rust の `&mut *counter.value`）であり、レコードを束縛する変数に `mut` は要りません。
排他的な再借用が生存している間は、同じ参照先への別経路のアクセス、レコード（またはそれを含む外側のレコード等）全体の借用（`ref mut counter`・`ref counter`・暗黙の共有借用）、およびレコードの move が拒否され（`E1014`。排他フィールドからの共有再借用 `ref (deref counter.value)` が生存している間も、レコード全体の排他借用 `ref mut counter` は `E1014`、共有借用 `ref counter` は許可）、借用を持たない他のフィールドの読み書き（`counter.step`）は許可されます（G88）。`let taken = counter.value` は部分 move であり、以後はレコード全体を使用できません。
共有参照（`ref Counter`）を経由して排他借用フィールドの参照先を変更・排他再借用する操作は `E1014` エラーです（読み出しは許可されます）。所有値に対するパターンの値束縛は部分 move です（ガードの評価中は束縛元の場所をそのまま参照します）。
複数リージョンのレコードを `let mut` で束縛した場合はすべてのリージョンが統合されるため、共有フィールドの読み出しと排他フィールドの再借用を同じ式で行うと `E1014` になることがあります（先に `let` で読み出します）。

`ref mut {r} Note {s}` のように排他参照の後ろへ参照先のリージョンを書くと、`{r}` は参照自身、`{s}` は参照先の `Note` が保持する借用のリージョンになります（`ref mut {r} Note {r}` は従来どおり単一のリージョンです）。参照先から読み出した借用は `s` を保持します。結果のリージョンが `s` の関数（共有借用フィールドを持つ単一リージョンの反復子の `next` に付く契約 `ref mut {a} Self {r} -> Maybe<Item {r}>` を含む。C19）の直接の完全適用の結果は、参照先が保持する借用だけを持ち、参照の排他借用を持ちません。実引数の参照が局所値を指すときはその局所値が保持する借用、参照先のリージョンを書いた引数を経由するときはその引数の参照先の借用、それ以外の参照の引数を経由するとき（アダプタの `next` の `ref mut self.inner` や、`ref mut` 仮引数を直接再借用する `Iterator.next it`・`Vec.pop_mut v` など）はその引数の参照先（仮引数の根の借用までたどったもの）の中身の借用を持ちます（GA27・GA48）。型クラスのメソッドの呼び出し（`Iterator.next (ref mut it)`・`ref mut it |> Iterator.next` や利用者のクラスのメソッド）も、受け手の型が型変数を含まずインスタンスが決まるとき、または型変数を含んでも非重複の一意なインスタンスが受け手の型を剛体的に包摂するとき（`Iterator` 以外の組み込みクラスと型変数そのものの受け手を除く。GA52）は、そのインスタンスの関数の直接の呼び出しとして、その関数の契約のとおりの借用を持ちます（GA35・GA49・GA52）。
参照先に借用を保持する値を `deref target = ...` で書き込めるのは、書き込む値の借用がすべて同じリージョン `s` を持つ入力引数に由来する場合に限られ、ローカル値の借用を書き込むと `E1013` エラーです。呼び出し側では、`s` を持つ入力引数の借用を参照先の所有者が保持するものとして扱います。そのため、参照自身に `s` を持つ `ref` の仮引数（`ref {s} T`・`ref {s} View {s}`・`ref View {s}`）へ一時値（`string` の定数・リテラルや明示的な `ref (...)` を含む）を渡す呼び出しは、本体が参照そのものを格納しなくても `E1013`（`store_local_borrow_through_reference`）になるため、`let` で束縛してから渡します。
レコードのフィールド（`record Editor {r s} { note: ref mut {r} Note {s} }`）にも同じ形を書けます。参照先のリージョンは参照自身のリージョンと別の名前にし、参照先は排他借用を保持できません。リージョン量化した関数型の内部には書けません。
ローカルの所有者を指す参照を経由した置換では、リージョンを書かなくても、新しい値の借用を所有者が古い借用と合わせて保持します。参照先へ入力を格納しうる関数（`s` を持つ入力が参照のほかにある関数）は、すべての引数を渡す直接呼び出しだけが許可されます（関数値・部分適用は `E1013` エラー）。
可変スライスへ書き込む組み込み関数 `Array.write` と、それで書き込む std の関数（`Array.set`・`Array.fill`・`Array.blit`・`Array.copy_within` など。借用も所有も持たない要素型をまとめて書き込む C13 の経路は、借用を書き込まないので事実を変えません）、`SyncMap.__replace` は、この契約を持ちませんが、呼び出し側は本文から求めた書き込みの事実（A31、[関数の結果が持つ借用](#関数の結果が持つ借用)）で、書き込む値の借用（借用を捕捉した関数、参照の要素）を書き込み先の所有者に残します（`target[i] = v` の代入、`Vec.push_mut` と同じ）。そのため、そうした値を書き込んだ配列が生きている間の借用元のムーブは `E1014`、借用元より長い配列の使用は `E1013` です。契約と違って、関数値・部分適用・パイプライン・コールバックとしても使え、`Mutex.with_lock`・`RwMutex.with_write`・`Cond.wait_with` のコールバックが受け取ったロックの中身へ書き込んだ借用はロックの所有者が持ちます（逆に、中身の借用をコールバックの外へ書き込むことは `E1013`、`mutex_result_retains_borrow`）。関数が自分の局所値の借用を `ref mut` の引数の先へ書き込むと、書き込みの位置で `E1013`（`store_local_borrow_through_reference`）です。

<!-- rule: OWN-036 -->
また、呼び出し区間内で呼び出し元と同一の実行コンテキスト上で同期的・直列にのみ実行され、呼び出し完了後に決して保持されない非エスケープコールバック引数に**直接記述された無名ラムダ式**（パイプライン `xs |> f (\x -> ...)`・`(\() -> ...) |> g` および配列／リスト初期化子 `new [T](n, \i -> ...)` を含む。ラムダの引数の数が、呼び出し先が渡す引数の数より多いときは、部分適用が残るので対象外（GA95）。計算式ビルダー操作 `.tc` および `IO { ... }` 脱糖は対象外）に限り、外側の排他参照 `ref mut T`（排他スライス `ref mut [T..]` を含む）の再借用捕捉、および外側の `let mut` 変数の暗黙排他借用捕捉・直接代入が許可されます（A52）。対象は、同期直列組み込み（`Mutex.with_lock`・`RwMutex.with_read`・`RwMutex.with_write`・`OnceValue.get`・`Anchor.read`・`Anchor.read_shared`・`Anchor.update`・`Routine.with_locked_thread`・`ObjC.pool`・`Array.update`・`FixedArray.init`・`Cond.wait_with`・`List.map`・`List.mapr`・`List.map_owned`・`List.fold`・`List.foldr`。トラップ捕捉時に巻き戻る `Domain.run` および `pure` 関数型パラメータは対象外）と、呼び出しグラフ上の最大不動点解析によってコールバック仮引数が返却・格納・部分適用・並列実行（`Parallel.*`・`tzroutine`）・ホスト関数渡し・同一呼び出し内での重複渡し・自己再入呼び出し（`f (... f ...)`）のいずれも行われないと証明された非 `pure` 関数パラメータ（`Array.iter`・`Array.map`・`Array.fold`・`Maybe.map`・`Result.map`・`Once.call` や利用者定義の直列高階関数）の完全適用位置です。捕捉された排他 loan はその呼び出し式全体の評価期間にわたって保持されるため、同一呼び出しの他の実引数との借用競合は `E1014`、ロック内部参照・局所変数借用の外部格納や捕捉した排他借用先から派生する借用の返却／外部格納（後続呼び出しによる上書き解放を防ぐ `FnMut` 契約）は `E1013`、変数束縛・返却・遅延列（`Seq.map` 等）・再入・並行文脈での排他借用捕捉は `E1005`／`E1013`／`E1014` として静的に拒否されます。

### char と utf8char

`char` 型は 0 〜 65,535 の範囲の UTF-16 コード単位を表現し、`utf8char` 型は U+0000 〜 U+10FFFF の Unicode コードポイントからサロゲート領域を除外した妥当な Unicode スカラー値を表現します。
リテラルの表記には単一引用符を使用し（例: `'A'` や `u8'A'`）、一般的なエスケープシーケンス（`\'`、`\\`、`\n`、`\r`、`\t`、`\0`）を使用できます。
`char` リテラルは `\uXXXX` または `\u{...}` の形式でサロゲートコード単位を直接指定することも可能ですが、サロゲートペアを必要とする補助平面の文字を 1 つの `char` に格納することはできません。
一方、`utf8char` リテラルは波括弧形式の Unicode エスケープ（`\u{...}`）のみを許可し、補助平面の絵文字等も 1 文字として正しく受理しますが、不当なサロゲートコードポイントの指定はコンパイル時に拒否します。
なお、末尾に引用符を伴わない `'a` のような表記は従来どおり型変数の宣言として解釈されます。空文字や複数文字を含む単一引用符リテラルは構文エラー `E0001` となります。
また、末尾に `B` を付与した `'a'B` は、単一の ASCII 文字をバイト値 `byte`（`i8u`）として表現する専用リテラルであり、非 ASCII 文字に対して使用することはできません。

両文字型はともに Copy、Eq、および Ord 型クラスを実装していますが、Numeric 型クラスは実装していません。ソート順序は、`char` が符号なし 16-bit コード単位の数値順、`utf8char` が Unicode スカラー値の数値順に準拠します。
文字型に対する算術演算、`as` による整数型との直接キャスト、2 つの文字型同士の暗黙変換、および C 言語互換の公開 ABI への直接のエクスポートはサポートされていません。

| 提供 API | 型シグネチャおよび仕様契約 |
|---|---|
| `Char.to_u16`／`of_u16` | `char -> i16u`／`i16u -> char`。全 65,536 通りの値で完全な可逆変換を保証 |
| `Utf8Char.to_u32` | `utf8char -> i32u` |
| `Utf8Char.of_u32` | `i32u -> Maybe<utf8char>`。不正なスカラー値の場合は `None` を返却 |
| `Utf8Char.of_u32_unchecked` | `i32u -> utf8char`。不正なスカラー値が渡された場合は安全にトラップ |
| 両モジュールの `is_digit`／`is_alpha`／`is_lower`／`is_upper` | 対応する文字型を受け取り、ASCII 判定結果の `bool` を返却 |
| 両モジュールの `lower`／`upper` | 大小文字変換を行った同一の文字型を返却（非 ASCII 文字は無変換で維持） |

`Display` 型クラスによる文字列化の結果は、両型ともに UTF-16 の `string` となります。`char` は常に 1 コード単位、`utf8char` のうち補助平面の文字は 2 コード単位のサロゲートペアへと変換されます。
`Parse` による復元処理は、`char` であれば厳密に 1 コード単位、`utf8char` であれば厳密に 1 スカラー値で構成された `string` に対してのみ成功します。
`char` が保持するサロゲートコード単位は `Display` や `Parse` の処理中もそのまま保持されますが、UTF-8 を前提とするコンソール標準出力へ書き出す際には厳密なデコードエラーによってトラップが発生します。
なお、既存の `string` に対するインデックス参照や文字走査は `i16u`、`utf8string` に対する走査は `ubyte` 単位で行われます。

### string と utf8string

<!-- rule: EVL-017 --> <!-- rule: LEX-010 --> <!-- rule: OWN-018 --> <!-- rule: STR-001 --> <!-- rule: STR-002 --> <!-- rule: STR-003 --> <!-- rule: STR-007 --> <!-- rule: STR-008 -->

`string` 型は、[ECMA-262 §6.1.4 の String 型仕様](https://tc39.es/ecma262/multipage/ecmascript-data-types-and-values.html#sec-ecmascript-language-types-string-type) に準拠する、0 〜 65,535 の **UTF-16 コード単位** の不変シーケンスです。論理的な最大長は $2^{53} - 1$ コード単位ですが、
実際の生成サイズはターゲット環境の仮想アドレス空間サイズ、利用可能なヒープ容量、および物理的なメモリアロケーション上限によって制約されます。
上限サイズ超過やメモリ確保の失敗は安全にトラップを引き起こします。なお、文字列に対する暗黙の Unicode 正規化処理は一切行われません。

<!-- rule: STR-010 -->
`"こんにちは"` というリテラルは `string` 型を生成し、`u8"こんにちは"` は従来のバイト指向の実装を保持する `utf8string` 型を生成します。
両者は型システム上完全に独立した別個の型であり、型注釈によるリテラルの暗黙切り替えや暗黙の型変換は行われません。
両リテラルにおいて、標準的なエスケープシーケンス（`\"`、`\\`、`\n`、`\r`、`\t`、`\0`、`\u{1f600}`）を自由に使用できます。
さらに `string` リテラルは 4 桁の `\uXXXX` 形式のエスケープにも対応しており、`\uD800` や `\u{d800}` のような孤立サロゲートコード単位もそのまま忠実に保持します。
補助平面の絵文字などは自動的にサロゲートペアへとエンコードされ、例えば `"😀"` と `"\uD83D\uDE00"` は完全に等価な値として比較されます。
一方、`utf8string` の Unicode エスケープは 1 〜 6 桁の正当な Unicode スカラー値のみを受理し、不正なサロゲートコードポイントの記述はコンパイル時に拒否されます。
変数をインライン展開する補間リテラル `$"..."` および `u8$"..."` の詳細については、後述の [文字列補間](#文字列補間) を参照してください。
なお、リテラルの末尾に接尾辞 `B` を付与した `'a'B`・`"text"B` は ASCII 文字および 2 桁 16 進バイトエスケープ `\x00`〜`\xff` で構成されたバイト値 `byte`（`ubyte`）およびバイト配列 `[byte]`（静的バイト定数から初期化され、共有スライス `ref [byte]` 文脈ではヒープ確保ゼロ）を生成し、`u8"😊text"B` は Unicode スカラー値の配列 `[utf8char]` を生成します（補間リテラルに対して `B` 接尾辞を付与することはできません）。

| 提供操作 | `string`（UTF-16） | `utf8string`（UTF-8） |
|---|---|---|
| プロパティ `.length : i64` | UTF-16 コード単位数（例: `"😀".length == 2`） | UTF-8 バイト数（例: `u8"😀".length == 4`） |
| モジュール関数による長さ取得 | `String.len : ref string -> i64` | `Utf8String.len : ref utf8string -> i64` |
| インデックス参照 `text[index]` | `i16u` の UTF-16 コード単位 | `ubyte` のバイト値 |
| 反復走査 `for value in text` | コード単位を `i16u` として順次列挙 | バイトを `ubyte` として順次列挙 |
| <!-- rule: STR-004 -->連結演算子 `+` | UTF-16 コード単位列同士の連結 | UTF-8 バイト列同士の連結 |
| <!-- rule: STR-005 -->等価比較 `==`／`!=` | コード単位列の完全一致比較 | バイト列の完全一致比較 |
| <!-- rule: STR-006 -->大小比較 `<`／`<=`／`>`／`>=` | 符号なし 16-bit コード単位に基づく辞書順比較 | 符号なし UTF-8 バイト値に基づく辞書順比較 |
| クローン複製 | `strdup ref text` | `Utf8String.clone ref text` |

`String.len text` および `Utf8String.len bytes` は、プロパティ参照 `.length` と完全に同一の値を $O(1)$ で返却する純粋関数です。
`String.len ref text` や `Utf8String.len ref bytes` のように明示的に借用参照を渡した場合も同様です。
これらは共有借用として機能するため所有権を消費せず、文字列の再確保、ディープコピー、およびエンコーディング変換のオーバーヘッドは発生しません。
通常のファーストクラス関数として高階関数へ渡したり、`text |> String.len` のようにパイプライン演算子と組み合わせて自然に記述できます。

```text
let text = "😀"
let bytes = u8"😀"
assert (String.len ref text == 2)
assert (Utf8String.len ref bytes == 4)
assert (text.length == 2 && bytes.length == 4)
```

<!-- rule: STR-009 -->
Tsuzuri が準拠しているのは ECMA-262 の String **値モデル**（コード単位列としてのセマンティクス、比較、連結など）です。
[ECMA-262 §22.1](https://tc39.es/ecma262/multipage/text-processing.html#sec-string-objects) に規定されているような JavaScript 独自の String オブジェクトの振る舞い、暗黙の型強制ルール、あるいはプロトタイプメソッド群を言語に導入するものではありません。
Tsuzuri におけるインデックスアクセスは境界検査を伴う厳格な数値読み出しであり、負数や範囲外インデックスの指定は一貫して安全にトラップします。
反復走査の単位もインデックス参照と同一であり、JavaScript のようなコードポイント単位の String イテレータとは動作が異なります。
また、書記素クラスタ（ユーザーが認識する 1 文字）単位のインデックス参照ではありません。`string` の比較は実行環境のロケール設定に依存せず、
補助平面と基本多言語面（BMP）の文字のソート順序も Unicode スカラー値順ではなく、UTF-16 コード単位の数値順に従います。

連結演算子 `+` は両辺の所有権を消費して新しい文字列を構築しますが、比較、インデックス参照、長さ取得、および反復走査はすべて共有借用によって安全に行われます。
左から右への厳格な式評価順序が維持され、読み取り処理の最中に所有権を無効化するような競合操作は借用チェッカーによって静的に排除されます。
両型ともに非 Copy 型であり、C 言語のような終端 NUL 文字を内部データに含まず、変数がスコープを抜ける際に割り当てられたメモリバッファが自動的に解放されます。

`String` モジュールおよび `Utf8String` モジュールは、共通の操作体系として以下の同名 API 群を提供しています。引数 `text`、`needle`、`replacement`、`separator`、`parts` はすべて共有借用として安全に渡されます。
戻り値として返却される文字列や配列は独立した所有権を持つ新しい値であり、入力元のデータが消費されることはありません。なお、オフセット位置や長さの単位は `String` では UTF-16 コード単位、`Utf8String` ではバイト単位となります。

| API 関数シグネチャ | 返却値および動作契約 |
|---|---|
| `concat parts`／`join separator parts` | 同一エンコーディングの結合文字列。空配列が渡された場合は空文字列を返却 |
| `split separator text` | 同一エンコーディングの文字列配列。非空の区切り文字が先頭・末尾・連続して一致した場合は空文字列要素も保持 |
| `find needle text`／`rfind needle text` | `Maybe<i64>`。最初または最後に出現した一致位置。空の `needle` は先頭 `0` または末尾 `text.length` を返却 |
| `contains needle text`／`has_pfx prefix text`／`has_sfx suffix text` | 一致有無の真偽値 `bool`。空の検索パターンの場合は常に `true` |
| `slice first last text`／`sub first count text` | 部分文字列 `Maybe<string>` または `Maybe<utf8string>`。終了インデックスは結果に含まない |
| `decode_at offset text` | `(char * i64)` または `(utf8char * i64)`。文字とその直後のオフセット位置のタプル。範囲外や境界不正はトラップ |
| `chars text`／`Utf8String.count_chars text` | `[char]`（コード単位数は `String.len` と同一）または `[utf8char]` と Unicode スカラー文字数 |
| `trim text`／`trim_start text`／`trim_end text` | ASCII 空白文字（文字コード 9〜13、32）のみをトリムした新しい所有文字列 |
| `lower text`／`upper text` | ASCII 英文字の大小文字のみを変換した新しい所有文字列 |
| `replace needle replacement text` | 左から右へ走査して重複しない一致部分を置換。置換後テキストの再解釈は行わない |
| `repeat count text` | 文字列を `count` 回繰り返した連結文字列。負数は空文字列に対してもトラップ |
| `compare left right` | 比較演算子と同様に辞書順比較を行い、`-1`／`0`／`1`（`i64`）を返却 |

`Text<'s>`（`string` と `utf8string`）は、この表の操作のうち `decode_at`・`chars`・`count_chars` を除いたものと `length`・`clone`・`is_empty` を 21 個のメソッド（`starts_with`／`ends_with`／`to_ascii_lower`／`to_ascii_upper` は `has_pfx`／`has_sfx`／`lower`／`upper` に対応）にした標準の型クラスです（`std/Text.tt`。`class Ord<'s> => Text<'s>`）。メソッドの意味は対応する `String.*`・`Utf8String.*` と同じで、呼び出しは instance のメソッドへの直接の呼び出し（その本体は対応する `String.*`・`Utf8String.*`・`strdup`・`Utf8String.clone` の 1 回の呼び出し）です。単位・境界・空のパターン・順序の違いは型ごとにそのまま残ります。`is_empty` は既定の実装（`Text.length text == 0`）で、利用者の型の instance は `Ord`・`Eq` の instance と残りの 20 メソッドを書きます。`Text` は常に読み込まれ、使わないプログラムの IR には出ません。利用者が `class Text` か `union Text` を宣言すると、無修飾の `Text.length` はそちらを指すので、標準のクラスは `Text.Text` と書きます。詳細は [言語リファレンスの Text](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/stdlib/text/text.md) にあります。

`slice` および `sub` は、負数の指定、開始・終了位置の逆転、範囲外アクセス、および加算オーバーフローが発生した場合に安全に `None` を返します。`String` においてはサロゲートペアの途中インデックスであっても有効な位置として受け入れられ、サロゲートコード単位がそのまま抽出されます。
一方 `Utf8String` では、開始・終了位置が妥当な UTF-8 スカラー境界に合致していることが厳格に要求され、後続バイト（continuation byte）の途中に位置する場合は、空区間のスライスであっても `None` が返却されます。
空の区切り文字による `split` や空パターンに対する `replace` においては、`String` はコード単位同士の間を区切り、`Utf8String` は Unicode スカラー値同士の間を正しく区切ります。
`split` は両端に不要な空要素を付加せず、空文字列を分割した結果は空配列となります。`replace` は両端の位置にも正しく挿入を行い、空文字列に対しても 1 回の挿入が行われます。
例えば `String.chars "😀"` は 2 要素の配列を返しますが、`Utf8String.chars u8"😀"` は 1 要素の配列を返します。
UTF-8 バイト順序は Unicode スカラー値の昇順と完全に一致しますが、UTF-16 コード単位の昇順とはサロゲートペア等の補助平面文字において順序が異なる場合がある点に留意してください。
部分文字列の検索処理は、追加のアロケーションを伴いません。`String` の `find`・`rfind`・`contains`・`split`・`replace` は、UTF-16 コード単位列に対する 128-bit SIMD（`<8 x i16>`、コンパクト Latin-1 経路では `<16 x i8>`、非 SIMD WASM では `i64` SWAR）の packed-pair 前段走査と Two-Way 法で照合し、最悪計算量は $O(\text{text.length} + \text{needle.length})$ です（D27）。`Utf8String` の同じ 5 つの関数は、文字列のバイト列を `Bytes.find_sub`・`Bytes.rfind_sub`（[Bytes](#bytesバイト列のワード読み書き検索ゼロ確保-ascii-整数変換ゼロコピー操作)、D25）で検索し、最悪でも $O(\text{text.length} + \text{needle.length})$ 時間です（`needle` の先頭と末尾のバイトをベクトルで走査し、Two-Way 法で照合します）。`split` と `replace` は、前の一致の終わりから次の一致を検索します。整形式の UTF-8 では整形式の `needle` の一致は必ず文字の境界で始まって境界で終わるので、結果は 1 バイトずつ比較する従来の探索と同じです。`String` および `Utf8String` の `find`・`rfind`・`contains` は確保・複製・トラップをしないので、`@no_alloc`・`@no_copy`・`@no_trap` の関数と `pure def` から呼べます。
パターンによる検索・置換・分割は [Regex](#regex)、Unicode の文字データ（一般カテゴリーと大文字小文字の畳み込み）は [Unicode](#unicode) です。
連結、`join`、`replace`、および `repeat` は、結果全体の長さを事前に厳密に検証したうえで、非空の結果バッファを 1 回だけまとめてヒープ確保します（メモリ制限超過時は安全にトラップします）。
`Utf8String` の `slice`・`sub`・`split`・`trim`・`trim_start`・`trim_end`・`join`・`concat`・`replace`・`repeat`・`lower`・`upper` は、入力が整形式であることと文字境界の確認から結果も整形式と分かるので、文字単位の範囲を一括複製（`llvm.memcpy`）して結果を作り、UTF-8 を再検証しません（D19）。

| 所有権移送 API | 型シグネチャおよび仕様契約 |
|---|---|
| `String.to_u16`／`of_u16` | `string -> [i16u]`／`[i16u] -> string`。孤立サロゲートコード単位も忠実に保持 |
| `Utf8String.to_bytes` | `utf8string -> [ubyte]` |
| `Utf8String.from_bytes` | `[ubyte] -> Maybe<utf8string>`。$O(\text{bytes})$ で UTF-8 の正当性を検証し（`Utf8String.is_valid` と同じバリデータ）、不正データであれば入力を安全に解放して `None` を返却 |

これらの所有権移送 API は入力引数の所有権を消費します。すでにヒープ領域上に確保されている所有バッファを渡した場合は、余分なメモリコピーや新規確保を発生させることなく、バッファポインタをそのまま $O(1)$ で安全に移送します。
スタック上や静的バイナリ領域に配置されたデータに対して適用する場合は、事前に通常のヒープ昇格処理が行われます。なお、これらはデータ構造の表現を変換するのみであり、内部の文字エンコーディング変換を行うものではありません。
正規のコンパクト文字列表現（PM03/PM15/PM16/PB44）では、全コード単位が 0xFF 以下の `string` は内部的に 1 バイト／単位（Latin-1）で保持され、さらに 64-bit ターゲットでは長さ 1〜15 の Latin-1 文字列と長さ 1〜7 の UTF-16 文字列が 16-byte ディスクリプタ内にインライン格納（SSO、bit 61）されます。そのため、`String.to_u16` が $O(1)$ のゼロコピー移送となるのは非インラインのヒープ UTF-16 文字列に限られます。インライン SSO 文字列（Latin-1・UTF-16 双方）を `String.to_u16` へ渡す場合は新規ヒープ UTF-16 配列へ実体化され、ヒープ Latin-1 文字列を渡す場合は 16-bit 配列への拡張（バッファを `realloc` で 2 倍にしてその場で拡張、伸長不可時は新バッファへ移動）を行う $O(n)$ 変換になります。同様に、全要素が 0xFF 以下の配列を `String.of_u16` へ渡す場合も $O(n)$ で Latin-1（またはインライン SSO）へ変換されます（観測されるコード単位列・辞書順比較・ハッシュ・C ABI は一切変わりません）。

また、ネイティブ 64-bit ターゲットの単体実行ファイル（`--emit exe`、かつ `Domain`・`--trap-mode return`・`--freestanding` 未使用）では、`--allocator` 未指定時にスレッドローカルサイズクラス別アロケータ（`--allocator small`、PM05/PM11/PM15）が既定で選択されます。オブジェクト・共有ライブラリ・LLVM IR・ヘッダー・バインディング出力、WebAssembly ターゲット、`Domain` 使用プログラムでは引き続き `--allocator system` が既定であり、単体実行ファイルでも `--allocator system` により明示的にシステムアロケータへ切り替えられます。

`[ubyte]` を消費せずに検証・借用・複製・置換する API と、`utf8string` のバイト列を複製せずに借りる API、およびチャンク跨ぎストリーミングデコーダがあります（D19・D32）。

| 借用・非消費検証・Lossy 置換・ストリーミング API | 型シグネチャおよび仕様契約 |
|---|---|
| `Utf8String.as_bytes` | `ref utf8string -> ref [ubyte]`。文字列と同じバッファ・同じ長さを指す共有スライスを返却。確保・複製・トラップなし |
| `Utf8String.is_valid` | `ref [ubyte] -> bool`。整形式 UTF-8 なら `true`。確保・複製・トラップなし |
| `Utf8String.valid_up_to` | `ref [ubyte] -> i64`。先頭からの最長整形式 UTF-8 境界オフセット（全体が整形式なら `bytes.length`）を返却。確保・複製・トラップなし・`pure` |
| `Utf8String.try_borrow` | `ref [ubyte] -> Maybe<ref utf8string>`。整形式なら同一メモリ領域を指す共有借用 `Some (ref utf8string)` を返却し、不正なら `None` を返却。確保・複製・トラップなし・`pure` |
| `Utf8String.validate` | `ref [ubyte] -> Result<ref utf8string, Utf8String.Error>`。整形式なら共有借用 `Ok (ref utf8string)`、不正または末尾切断なら `Error { valid_up_to: i64, error_len: Maybe<i64> }`（`error_len` が `None` は入力末尾での 1〜3 バイト有効プレフィックス途中切断、`Some (1..=3)` は Unicode 標準 §3.9 D93b の不正 maximal subpart 長）を返却。確保・複製・トラップなし・`pure` |
| `Utf8String.from_slice` | `ref [ubyte] -> Maybe<utf8string>`。整形式なら 1 回の確保と一括複製で新しい独立所有値を `Some` で返却し、不正なら確保せずに `None` を返却 |
| `Utf8String.from_slice_lossy` | `ref [ubyte] -> utf8string`。整形式なら一括複製し、不正シーケンスを含む場合は Unicode 標準 §3.9 D93b（WHATWG Encoding Standard）の maximal subpart 規則に従い各不正部分を `U+FFFD`（`EF BF BD`）へ決定的に置換した独立所有値を生成 |
| `String.from_utf8_lossy` | `ref [ubyte] -> string`。`from_slice_lossy` と同一の Unicode D93b 規則で不正部分を `U+FFFD`（`0xFFFD`）へ置換し、`string` を生成 |
| `Utf8String.decoder` / `has_pending` | `unit -> StreamDecoder` / `own StreamDecoder -> bool`。最大 3 バイトの未完了先頭バイトのみを保持する 4 バイト `Copy` 値型デコーダ。確保・複製・トラップなし・`pure` |
| `Utf8String.decode_step` | `own bool -> ref { r } [ubyte] -> own StreamDecoder -> StreamStep { r }`。チャンク境界で分断された先頭 1 文字を `prefix: Maybe<utf8char>` に解決し、続く整形式区間を `valid: ref { r } utf8string` としてゼロコピー借用返却する。確保・複製・トラップなし・`pure` |
| `Utf8String.push_lossy` / `finish_lossy` | `ref mut StreamDecoder -> ref [ubyte] -> ref mut Vec<ubyte> -> unit` / `own StreamDecoder -> ref mut Vec<ubyte> -> unit`。任意バイト境界チャンク列を `U+FFFD` 置換付きで `Vec<ubyte>` へ追記し、終端保留分を確定する |

`as_bytes` の結果は元の `utf8string` の共有借用を保持し、逆に `try_borrow`・`validate`・`decode_step` の結果は元の `[ubyte]` スライスの共有借用を保持します（配列のスライスと同じ規則）。結果を一時値や局所配列の借用のまま関数やブロックの外へ返すと `E1013`、結果が生きている間に元の配列や文字列を置き換える・移動する・排他的に借用すると `E1014` です。共有スライスなので、`Array.write` などで書き込むことはできません（`E1014`）。
`from_slice`・`from_slice_lossy`・`String.from_utf8_lossy` は結果へ複製・変換するため、引数のスライスの借用を保持しません（結果を返した後は元の配列を置き換えられます）。
`is_valid`・`valid_up_to`・`try_borrow`・`validate`・`from_slice`・`from_bytes` の判定は、どの入力・ターゲット・最適化レベルでも完全に一致します。整形式は Unicode 標準の表 3-7 のとおりで、先頭バイトのない継続バイト、過長符号（`0xC0 0x80`・`0xE0 0x80 0x80` など）、サロゲート符号位置 U+D800〜U+DFFF の符号（`0xED 0xA0 0x80` など）、U+10FFFF を超える符号（`0xF4 0x90 0x80 0x80`・`0xF5` 以上の先頭バイトなど）、末尾で途切れた列、継続バイトが続かない先頭バイトはすべて不正です。
これらは共通の SIMD UTF-8 バリデータ＋32-bit Shift-DFA（native は 32 バイト以上で CPU の SIMD 経路、それ未満と `--wasm-feature simd128` の WebAssembly は 128-bit ベクトル IR、既定の WebAssembly はスカラー SWAR＋Shift-DFA 経路）を呼びます。
`as_bytes`・`is_valid`・`valid_up_to`・`try_borrow`・`validate`・`decoder`・`has_pending`・`decode_step` は `@no_alloc`・`@no_copy`・`@no_trap`・`@terminates` を表明した関数から呼べ、`from_slice`・`from_slice_lossy`・`String.from_utf8_lossy` は確保するので `@no_alloc` の関数からは呼べません（`E1031`）。

| エンコーディング相互変換・検証 API | 型シグネチャおよび仕様契約 |
|---|---|
| `String.from_utf8` | `ref utf8string -> string`。UTF-8 文字列を UTF-16 文字列へデコードした新しい独立所有値を生成 |
| `Utf8String.of_str` | `ref string -> utf8string`。UTF-16 文字列を UTF-8 バイト列へエンコード。孤立サロゲートを含んでいた場合はトラップ |
| `String.is_well_formed` | `ref string -> bool`。文字列内に孤立サロゲートが含まれていなければ `true` を返却 |
| `String.to_well_formed` | `ref string -> string`。孤立サロゲートを 1 つずつ Unicode 置換文字（U+FFFD）へと安全に置き換えた新しい独立所有値を生成 |

`is_well_formed` および `to_well_formed` による検証・置換処理は、ECMA-262 の `isWellFormed` / `toWellFormed` 仕様と同一のコード単位規則に準拠しています。
UTF-8 へのエンコードやコンソール出力に伴う予期せぬデータ欠損やトラップを防ぐため、置換処理はプログラマが明示的に選択して適用します。
既存のコードベースにおいて従来のバイト単位の低レベルな文字列処理が必要とされる場合は、型シグネチャを `utf8string`、リテラルを `u8"..."`、
複製処理を `Utf8String.clone` へと明示的に更新してください。

```text
def square :: i64 -> i64 = \x -> x * x
def apply :: (i64 -> i64) -> i64 -> i64 = \f x -> f x
def choose :: bool -> (i64 -> i64) = \flag -> if flag { square } else { identity }
def identity :: 'a -> 'a = \x -> x
```

Tsuzuri において関数値は完全なファーストクラスオブジェクトであり、関数の引数、戻り値、レコードのフィールド、配列の要素などに自由に格納できます。無名ラムダ式、部分適用された関数、およびトップレベルの名前付き関数は、すべて統一された同一の関数型シグネチャを共有します。

#### 文字列補間

`$"..."` は `string` 型、`u8$"..."` は `utf8string` 型を動的に構築する文字列補間リテラルです。記号 `$` と二重引用符 `"` の間、ならびにプレフィックス `u8` と `$` の間に空白文字を挟むことはできません。
文字列の本文には、通常の文字列リテラル（`u8$` の場合は `u8"..."`）とまったく同一の文字表現およびエスケープシーケンスを使用可能であり、波括弧記号 `{` および `}` のみが特別な構文要素として扱われます。補間文字列の内部でリテラルとしての波括弧そのものを記述したい場合は `{{` および `}}` と二重にエスケープ記述し、補間式の外側に単独で置かれた閉じ波括弧 `}` は構文エラー `E0001` となります。
補間プレースホルダの構文 `{expr}` および書式指定付きの `{expr:spec}` は、指定された式の評価結果を文字列へと変換してその位置へ直接埋め込みます。なお、補間プレースホルダを 1 つも含まない `$"..."` リテラルは、同一の文字列内容を持つ通常の静的文字列リテラルと完全に等価です（例: `$"a{{b}}"` は `"a{b}"` と同一に扱われます）。

```text
let name = "Tsuzuri"
let count = 3
let text = $"hello {name}, {count + 1} times {{ok}}"
assert (text == "hello Tsuzuri, 4 times {ok}")
name.length + text.length    // 34
```

- プレースホルダは 1 行に収め、改行とコメントは書けません（`E0001`）。長い式は `let` で束縛してから埋め込みます。プレースホルダの式には文字列リテラルや別の補間リテラルも書けます（`$"{$"{1}{2}":>5}"` は `   12`）。
- プレースホルダの式の最上位の `:` が書式指定を始めます。括弧・角括弧・波括弧の内側の `:` と `::` は始めません。
- 空のプレースホルダ（`$"{}"`）、1025 個目のプレースホルダ、深さ 128 を超える入れ子は `E0002`、閉じていないプレースホルダは `E0001` です。1 リテラルのプレースホルダは 1024 個まで、width と precision は 4096 までです。
- 表示は各プレースホルダの値を消費せず借用して行います。プレースホルダの式は、書き方ではなく型付けした式で分類します。場所（ローカル変数・場所のフィールド・索引・参照外し・プレーンデータ定数の `C[i]`・`C.field`）は共有借用、場所でない `ref T` の値はそのまま、`ref mut T` の値は共有の再借用、それ以外（`.length`、文字列の索引、呼び出し結果のフィールドと索引、算術、`if`、`match`、呼び出し）は一時値として評価して隠れた領域へ置き、結合後に drop します。`ref` を付けた一時値は `E1013`、一時値から取り出す非 Copy のコレクション要素や `Drop` を持つ値の非 Copy のフィールドは `E1012` です。`str` と違い、非 Copy のローカルも場所のプレースホルダで表示した後は使えます。ただし `{if b then s else t}` のように一時値の評価が非 Copy のローカルを選ぶと、そのローカルは移ります。
- プレースホルダは左から右へ、ちょうど一回ずつ評価します。表示は `Display.display` で行い、型に `Display` がなければ `E1005` です。型変数の値を埋め込む関数は、宣言に `Display<'a> =>` を書きます。場所のプレースホルダの借用は補間式の全体の間続くので、`$"{x}{bump (&mut x)}"` は `E1014` です。一時値のプレースホルダは評価した時点の値だけを持ち、`$"{a.length}{poke (ref mut a)}"` は通ります。
- 全プレースホルダの表示文字列を作ってから、結果を一度だけ確保して書き込みます。プレースホルダの表示文字列と一時値は、結果へコピーした後に解放します。結果の長さが string の上限（2^53 − 1 コード単位）を超えるとトラップします。
- `u8$"..."` のプレースホルダも `Display` で表示し、結果を UTF-8 に変換して連結します。プレースホルダの表示文字列が孤立サロゲートを含むとトラップします。
- `tsuzuri fmt` はプレースホルダの式も通常の式と同じ規則で整形し、書式指定と `{{`／`}}` は保ちます（`{ x   +  1 :>5}` は `{x + 1:>5}`。`{` で始まる式はエスケープの `{{` と混ざらないよう前に空白を 1 つ残します）。

`spec` の文法は `[[fill]align][+][width][.precision][type]` です。

| 要素 | 書式 | 意味 |
|---|---|---|
| `fill` | `{`、`}`、`"`、`\`、および改行以外の Unicode スカラー 1 文字（`align` の直前にのみ配置可能） | 余白を埋めるパディング文字（デフォルトは空白文字） |
| `align` | `<`（左寄せ）、`>`（右寄せ）、`^`（中央揃え） | デフォルトは数値が右寄せ、それ以外は左寄せ。`^` は不足分の半分（端数切り捨て）を左側に、残りを右側に配置 |
| `+` | 数値型のみ指定可能 | 0 以上の非負の値に対しても明示的に記号 `+` を付与（`+0` や `+inf` を含む） |
| `width` | 1 以上 4096 以下の 10 進整数（先頭に `0` を置くことは不可） | 最小表示幅。フォーマット結果がこの幅以上の長さを持つ場合はそのまま出力 |
| `.precision` | 0 以上 4096 以下の 10 進整数 | 小数点以下の表示桁数（浮動小数点型および decimal 型で有効） |
| `type` | `x`、`X`、`o`、`b`、`e`、`f` | 整数の出力基数（16進小文字、16進大文字、8進、2進）、浮動小数点型・decimal 型の指数表記および固定小数点表記 |

指定を受け入れ可能な型は、埋め込まれる値の型（`ref U` の場合は参照先の `U`）に基づいて静的に決定されます。サポートされていない型に対して不正な指定を記述した場合は `E1003` エラーとなります。

| 書式指定要素 | 受理可能な型 |
|---|---|
| fill・align・width | すべての型 |
| `+` | 整数型、IEEE 754 二進浮動小数点型、decimal 型 |
| precision・`e`・`f` | IEEE 754 二進浮動小数点型、decimal 型 |
| `x`・`X`・`o`・`b` | 整数型 |

- 指数表記 `e` および固定小数点表記 `f` は精度の明示（precision）が必須であり（例: `{x:e}` は構文エラー `E0001`）、`.2` のように精度のみを指定した場合は `.2f` と同等に扱われます。一方、整数の基数指定 `x`、`X`、`o`、`b` に精度を指定することはできません（`E0001`）。
- 符号記号 `+`、精度指定、および出力種別 `type` を使用する場合、補間プレースホルダの式は具象的な数値型である必要があります。型変数のままで曖昧な状態ではコンパイルエラー `E1003` となります。
- 基数変換における負数の出力は、負符号 `-` と絶対値の形式で記述され（`i128` の最小値であってもオーバーフローを起こさず正確に出力されます）、`0x` などのプレフィックスは自動付加されません。`X` を指定した場合は大文字の `A`〜`F` が使用されます。
- `.Pf` は、正確な数値を小数点以下 P 桁へと 1 回だけ最近接偶数丸め（half-to-even）します。P = 0 の場合は小数点は出力されません（例: `2.5` は `2`、`3.5` は `4`）。`.Pe` は数値を有効数字 P + 1 桁へと丸め、`d.ddd`・`e`・指数部（負数の場合は `-`、正数では先頭の `0` なし）の順序で出力します。丸めによって桁上がりが発生した場合は指数部がインクリメントされます（例: `9.96` に対する `.1e` は `1.0e1`）。なお数値 0 に対する出力は `0.00e0` となります。
- 負のゼロ `-0.0` は `-0`（精度指定時は `-0.00`）として出力されます。無限大 `inf`、`-inf`、および非数 `nan` は精度指定にかかわらずそのまま出力され、`+` を指定した場合は `+inf`、NaN は符号指定にかかわらず常に `nan` となります。decimal 型は BID エンコーディングの係数と指数が表現する正確な 10 進数値を同一の規則に従って厳密に丸めます。
- 数値の書式化ルーチンはランタイム内部で正確な値から計算され、丸め処理は厳密に 1 回のみ実行されます。ホスト環境の C 言語 `printf`、ロケール設定、またはホスト依存の浮動小数点フォーマッタは一切使用しないため、ネイティブ環境と WASM 環境で完全にビット同一の結果が得られます（書式指定を省略したプレースホルダは `Display.display` の出力と同一になります）。
- 表示幅（width）は、出力文字列に含まれる Unicode スカラー値の個数として厳密にカウントされます（サロゲートペアは 1 文字、孤立サロゲートも 1 文字として計上）。書記素クラスタやフォントの表示全角・半角幅は考慮されません。

| 補間式の例 | 出力結果 | 補間式の例 | 出力結果 |
|---|---|---|---|
| `$"{42:x}"` | `2a` | `$"{0.125:.2}"` | `0.12` |
| `$"{-255:X}"` | `-FF` | `$"{0.375:.2}"` | `0.38` |
| `$"{5:b}"`・`$"{8:o}"` | `101`・`10` | `$"{2.5:.0}"` | `2` |
| `$"{7:>4}"`・`$"{7:0>4}"` | `   7`・`0007` | `$"{1234.5:.2e}"` | `1.23e3` |
| `$"{"ab":*^5}"` | `*ab**` | `$"{0.1:.20}"` | `0.10000000000000000555` |
| `$"{1:+}"` | `+1` | `$"{-0.0:.2}"` | `-0.00` |

現時点で未対応の機能として、ロケールに応じた地域別書式、桁区切りカンマ、通貨記号、C 言語 `printf` 互換の `%d` 記法、代替形式記号 `#`（`0x` 等のプレフィックス自動付与）、符号を考慮した数値ゼロ埋めフラグ（ゼロ埋めを行いたい場合は `{x:0>8}` のように明示記述します）、大文字の指数記号 `E`、空白や負符号のみの符号指定、書記素クラスタ単位の幅計算、ならびに動的な書式指定文字列（例: `{x:>{width}}` は構文エラー `E0001`）が挙げられます。

#### Format 型クラス

レコード型や共用体（union）型の補間プレースホルダに対してカスタムの書式指定を適用したい場合は、その型に対して言語組み込みの `Format` 型クラスのインスタンスを定義します。`Format<'a>` は単一のメソッドを持つ型クラスであり、`Format.format :: ref 'a -> ref string -> string` は対象値と書式指定文字列を共有借用で受け取り、整形済みの `string` を返却します。

```text
record Point { x: i64, y: i64 }

instance Format<Point> {
    fn format point spec =
        match Format.parse spec with
        | Maybe.Some parsed ->
            let sign = if parsed.plus then "+" else ""
            let precision = if parsed.precision >= 0 then $"/{parsed.precision}" else ""
            Format.pad (ref parsed) $"{sign}{point.x},{point.y}{precision}"
        | Maybe.None -> ""
}

let p = Point { x: 1, y: 2 }
$"[{p:>10}][{p:+}][{p:.2}][{p:*^6}]"    // [       1,2][+1,2][1,2/2][*1,2**]
```

補間プレースホルダ `{value:spec}` において、対象値の型がレコードまたは union であり、かつ以下のいずれかの条件を満たす場合に `Format.format` が自動的に呼び出されます。

1. その型に対して `Format` インスタンスが定義されている。
2. 書式指定 `spec` の内部に `+`、precision、type のいずれかが指定されている（この場合に `Format` インスタンスが存在しない場合は `E1005`（`no instance for Format<T>`）エラーとなります）。

詳細な動作仕様は以下のとおりです。

- インスタンスメソッドには、コンパイラによって構文解析済みの正規化された書式テキストが渡されます。デフォルトのパディング文字（空白）や省略された要素は除外されて渡されます（例: `{p:*>+8.2f}` は `*>+8.2f`、`{p: >10}` は `>10`、`{p:+}` は `+`）。
- パディング埋めを含む最終的な文字列の整形処理は、インスタンス側が完全に責任を持ちます。コンパイラ側で結果文字列に対して追加の余白埋めや加工を施すことはありません。
- `Format` インスタンスが存在せず、かつ書式指定が幅（width）と揃え（align）のみで構成されている場合は、従来どおりコンパイラが自動的に `Display` 型クラスの出力結果に対して余白埋めを適用します（なお、`Format` インスタンスのみを実装し `Display` を実装していない型を書式指定のないプレースホルダ `{value}` に記述した場合は、`Display` が見つからないため `E1005` エラーとなります）。
- 組み込みの数値型、`string`、`bool`、および文字型に対する補間プレースホルダは、常に言語組み込みのネイティブフォーマッタによって高速処理されます。`Format` のインスタンスを定義できるのはユーザーが独自に宣言したレコード型および union 型のみであり、`instance Format<i64>` のように組み込み型や標準ライブラリ型に対してインスタンスを重複定義しようとする行為は `E1016` エラーとなります。
- `instance Format<'a> => Format<Box<'a>>` のような制約付きの条件付きインスタンスも完全にサポートされます。これは `u8$"..."` の補間プレースホルダにおいても同様に機能します。
- 補間プレースホルダの型が型変数のままであるにもかかわらず数値固有の書式指定を付与した場合は `E1003`（`annotate the value's type`）エラーとなります。ジェネリック関数内で柔軟に書式化を行いたい場合は、型シグネチャに `Format<'a> =>` 制約を明示し、`Format.format value (ref spec)` を直接呼び出してください（直接呼び出しであれば動的に構築した書式文字列を渡すことも可能です。その場合の書式妥当性の検証はインスタンス内の `Format.parse` が担います）。
- `Format` は言語の予約型クラス名であり、ユーザーが `record Format` や `union Format` を独自に定義しようとすると `E1001` エラーとなります。またモジュール名としても予約されています（`E1011`）。なお `deriving (Format)` による自動導出はサポートされていません。

標準ライブラリの `Format` モジュールは、インスタンス内部で書式文字列を容易にパース・操作するための以下のヘルパー型および関数を提供しています。

| ヘルパー名 | 型および提供機能 |
|---|---|
| `Format.Align` | 直和型 `AlignAuto \| AlignLeft \| AlignCenter \| AlignRight`。`AlignAuto` は書式で揃えが未指定であったことを示し、パディング時は左寄せとして機能 |
| `Format.Kind` | 直和型 `KindPlain \| KindLowerHex \| KindUpperHex \| KindOctal \| KindBinary \| KindExponent \| KindFixed`。出力種別が未指定の場合は `KindPlain` |
| `Format.Spec` | レコード型 `{ fill: string, align: Align, plus: bool, width: i64, precision: i64, kind: Kind }`。デフォルト値は fill が空白文字、width が 0、precision が -1 |
| `Format.parse` | `ref string -> Maybe<Format.Spec>`。書式指定文字列を解析し、文法違反、不正な数値（先頭の `0` や `.05` のような不正精度）、4096 超過、不正な文字（波括弧、引用符、制御文字、不正サロゲート）を含む場合は `None` を返却（空文字列はデフォルトの `Spec` を返却） |
| `Format.pad` | `ref Format.Spec -> string -> string`。指定文字列を指定された `width` の Unicode スカラー数になるまで `fill` 文字でパディング整形（すでに幅を満たしている場合は変更なし） |

### Maybe と Result

`Maybe<'a> = None | Some of 'a` は値が存在しない可能性を型安全に表現し、`Result<'a, 'e> = Ok of 'a | Error of 'e` は回復可能な計算の失敗を表現する直和型です。
これらは標準ライブラリの `.tc` ソースにおいて通常の `union` として定義されており、すべての Tsuzuri プロジェクトから特別なインポートなしで透過的に利用可能です。
バリアント構築子は無修飾の `None` や `Ok` のままで記述可能ですが、ユーザーコード側で同名のバリアントが定義されている場合はユーザー側が優先されます（明示的に `Maybe.Some` や `Result.Error` と名前空間修飾することも可能です）。

| 提供関数 | 仕様契約および動作 |
|---|---|
| `Maybe.is_some`／`is_none`、`Result.is_ok`／`is_err` | union を共有借用し、現在のバリアントを判定する真偽値関数 |
| `Maybe.get`、`Result.get`／`err` | union の所有権を消費してペイロードを直接取得。期待と異なるバリアントの場合は安全にトラップ |
| 両モジュールの `or fallback value` | 成功時のペイロード、または先行評価された既定値 `fallback` を返却 |
| 両モジュールの `or_fn fallback value` | 値が不在または失敗の場合にのみ、遅延関数 `fallback ()` を呼び出してその結果を返却 |
| 両モジュールの `map transform value`／`bind next value` | 成功ペイロードを消費して変換関数を実行し、新しい union を返却（失敗・不在時は継続クロージャを呼び出さない） |
| 両モジュールの `map_ref transform value`／`bind_ref next value` | union および成功ペイロードを共有借用した状態で変換を実行し、独立した所有結果を返却 |
| `Maybe.filter predicate value` | ペイロードを借用して述語関数で検証し、条件を満たせば所有する `Some`、満たさなければ `None` を返却 |
| `Result.map_err transform value` | `Error` のペイロードのみを消費して変換関数を適用 |
| 両モジュールの `or_else fallback value` | 失敗・不在の場合にのみ、代替計算を行う関数 `fallback ()` を呼び出す |
| `Maybe.to_result error value`／`Result.of_maybe error value` | `Some` を `Ok` へ、`None` を引数で指定されたエラー値 `Error` へと相互変換 |
| `Maybe.of_result value`／`Result.to_maybe value` | `Ok` を `Some` へ変換し、`Error` のエラー情報は安全に破棄して `None` へ変換 |

`Maybe<'a>` は `Eq`・`Ord`・`Display`・`Hash`・`Default`、`Result<'a, 'e>` は `Eq`・`Ord`・`Display`・`Hash` の標準インスタンスを持ちます。どちらも標準ライブラリの union 宣言に付けた `deriving` で合成され、利用者の union に対する[自動導出](#自動導出deriving)と同じ規則に従います。

| クラス | `Maybe<'a>` | `Result<'a, 'e>` |
|---|---|---|
| `Eq` | `Eq<'a> => Eq<Maybe<'a>>`。`None == None`、`Some a == Some b` は `a == b`、ほかは `false` | `(Eq<'a>, Eq<'e>) => Eq<Result<'a, 'e>>`。同じ case どうしはペイロードの比較、違う case は `false` |
| `Ord` | `Ord<'a> => Ord<Maybe<'a>>`。case の宣言順で `None < Some _`、`Some` どうしはペイロードの比較 | `(Ord<'a>, Ord<'e>) => Ord<Result<'a, 'e>>`。case の宣言順で `Ok _ < Error _`、同じ case どうしはペイロードの比較 |
| `Display` | `None`、`Some 42`、`Some "text"`（ペイロードは導出の表示と同じく引用付き） | `Ok 7`、`Error "bad"` |
| `Hash` | タグ `0x55`、case の位置、ペイロードのハッシュ（`None` は全ビット 1）を攪拌する FNV-1a | 同じ（`Ok` が位置 0、`Error` が位置 1） |
| `Default` | `None`（`'a` に `Default` を要求しません） | なし（`Default.default()` は `E1005`） |

- 浮動小数点のペイロードは要素の `Eq`・`Ord` の規則のままです。`nan = 0.0 / 0.0` として `Some nan == Some nan` は `false`（`!=` は `true`）、`Some (-0.0) == Some 0.0` は `true` で、NaN を含む同じ case どうしの `<`・`<=`・`>`・`>=` はすべて `false` です。case が違えば宣言順だけで決まり、`None < Some nan` は `true` です。`Hash` は ±0.0 を同じ値に、NaN を正の quiet NaN に正規化します。
- union のペイロードは括弧を付けずに表示します（導出した union と同じで、`Some (Some 1)` は `Some Some 1`）。`$"{value}"` と `str` も同じ表示です。
- `Maybe` や `Result` をフィールドやペイロードに持つ型の `deriving` は、これらのインスタンスを使います。`Map`・`Set` のキー（`Ord`）、`HashMap`・`HashSet` のキー（`Hash` と `Eq`）にもなります。
- **整数区間ニッチ最適化（A60 Phase 4）**: `Maybe<Port>` のようにリファインメント付き整数 `@newtype`（例: `Port = { v: i32 | v >= 1 && v <= 65535 }`）を単一ペイロードとする `union` は、除外された整数値（非ゼロのセンチネル値を優先。例: `65536`）を `None` のタグとして再利用し、`Maybe<Port>` 全体をタグ 0 バイトの 4 バイト `i32` へ圧縮します。ゼロをセンチネルに用いる場合のみ、`Drop` を持つ兄弟フィールドとの部分ムーブ保護により複合型の内側ニッチ伝播を抑止します。

### 透過リファインメント型（`{ v: T | P }`）

任意の型位置に `{ v: T | P }` を記述して、基底型 `T` の値 `v` が論理述語 `P` を満たすことをコンパイル時に保証できます。述語は単相化前に完全に消去されるため、実行時のメモリレイアウト・レジスタ表現・ジェネリック関数の単相化コードは素の基底型 `T` と完全に一致します。

- **基底型と正規化**: 整数（`i8`..`i128`・`ubyte`..`i128u`）、浮動小数点（`f16`..`f128`・`d32`..`d128`）、固定小数点（`fix64<S>`・`fix128<S>`）、有理数（`r64`・`r128`）、`bool`、`char`／`utf8char`、配列 `[E]`／固定長配列 `[E; N]`、`string`／`utf8string`、およびこれらを包む参照・タプル・コレクション要素に適用できます。入れ子の `{ w: { v: T | P } | Q }` は `{ w: T | P[v := w] && Q }` に平坦化されます。
- **サブタイピングとフロー精密化**:
  - `{ v: T | P } <: T` の忘却は常に暗黙かつ 0 命令で成立します。精密化 `T_src <: { v: T | Q }` は内蔵ソルバーが現在のフロー事実と `T_src` から `Q` を証明できる場合のみ受理され、証明できない場合は `E1003`（`refinement_unproven`）となります。
  - `if` 条件、`match` の `when` ガード、`assert`、`for` 範囲ループ、および `Alias.try_make`／`Name.try_make` の `Some` アームでフロー事実が精密化されます。
  - 無注釈の `let mut x = e` は従来どおり基底型へ推論されます。明示注釈した `let mut x: { v: T | P } = e` は初期化と全再代入で `P` の証明を要求し、不変条件を壊しうる無リファインメント `ref mut` への借用を拒否します。可変 `Vec` 等への `ref mut` 借用または再代入が発生した時点で、その変数の値および `.length` に関するフロー事実は直ちに無効化されます。
- **内蔵ソルバーの決定可能純粋断片と上限**:
  - 述語に記述できる式は、リテラル、`const` 定数、`const` 型パラメーター、スコープ内の不変変数・引数、比較・論理演算、整数・`fixW<S>` の加減算・定数乗除剰余・定数ビット論理積・右シフト、`Int.min`／`Int.max`／`Int.abs`、浮動小数点の定数比較と `Math.is_finite`／`Math.is_nan`、およびコレクションの `.length` です。断片外の式は `E1033`（`refinement_predicate_unsupported`）となります。
  - 整数算術はビット幅上下限内で折り返しが起きないことが証明できた場合のみ数学的範囲を導出し、浮動小数点比較は IEEE 754 に従います（`x != 0.0` は `!Math.is_nan x` を含意しません）。式深さ上限 64・1 関数あたりの追跡変数上限 256 を超えると `E1017`（`refinement_solver_limit`）となります。外部 SMT ソルバープロセスは一切起動しません。
- 比較演算子はほかの型と同じく被演算子を共有借用するだけで、比較の後もその値を move できます。
- 利用者が `instance Eq<Maybe<T>>` のように同じクラスのインスタンスを書くと、標準インスタンスと重なるので `E1016` です。
- トップレベルの結果式が `Maybe` や `Result` の値で、ペイロードが `Display` を持つなら、その表示を出力します。
- 使わないプログラムには、これらのメソッドを生成しません。

`Result.map_ref` および `bind_ref` は、借用元のエラー値を複製して返却する可能性があるため、エラー型に対して `Copy<'e>` を要求します（成功ペイロード側には Copy 制約は不要です）。
ジェネリック union は `Maybe<&T>` や `Result<&T, E>` のように共有借用の参照や借用集約型（`Maybe<RespView {r}>`、`Result<RespView {r}, DecodeError>` など）をペイロードとして保持できます。
この際、返却される実際の借用元（loan）が厳密に検証され、名前付きリージョンを省略した呼び出し側においては借用参照を内包するすべての入力引数の共通生存期間に安全にバインドされます（なお、型パラメータ経由で排他借用参照を `Maybe`／`Result` のペイロードに保持することはできません）。
パターンマッチによってローカルに生成された一時ビューへの参照をマッチ節の外部へ返却することは禁止されています。Copy 型のペイロードは変数束縛時に通常どおりディープコピーされるため、配列やリストなどの巨大な Copy 値を扱う際はコピーコストに配慮してください。
なお、`get` の失敗は `unreachable ()` による言語トラップ（パニック）であり、例外のように呼び出し元でキャッチして回復できるものではありません。
共用体（union）は C 言語互換の公開 ABI の引数や戻り値として直接公開することはできません（`E1008`）。

## コンピュテーション式

F# の [computation expressions](https://learn.microsoft.com/ja-jp/dotnet/fsharp/language-reference/computation-expressions) と同様に、
Tsuzuri はユーザー定義の操作群を通じて、変数束縛、短絡評価、要素列挙、遅延計算などのモナド的・制御的計算の合成ルールを柔軟にカスタマイズできる機構を備えています。
`Builder { ... }` の構文における `Builder` は、**`Builder.tc` のファイル名（ビルダーモジュール名）** を指します。
これは実行時の動的オブジェクトやローカル変数の識別子ではなく、コンパイル時に静的に解決されるモジュール名です。
同名のローカル変数が同一スコープに存在していたとしても、ビルダーの静的解決が狂うことはありません。
なお、`.tz` ソース内に同名の関数群を並べるだけではビルダーモジュールとして認識されず、`.tc` ファイルとして定義する必要があります。
ビルダーの `.tc` に `@alias name` を宣言すると、小文字の別名 `name { ... }` でも同じビルダーを呼べます（[ビルダーの別名](#ビルダーの別名alias)）。

例えば、恒等モナドを表す `Identity.tc` は、以下のように通常の多相関数を並べるだけで極めて自然に定義できます。

```text
def Return :: 'a -> 'a = \value -> value

def ReturnFrom :: 'a -> 'a = \value -> value

def Bind :: 'a -> ('a -> 'b) -> 'b = \value next -> next value

def Zero :: unit = ()
```

これを利用する `Main.tz` は以下のように記述できます。

```text
Identity {
    let! first = 20
    let! second = 22
    do! Identity {}
    return first + second
}
```

`Bind` の第 1 引数や戻り値は必ずしも同一の型である必要はありません。配列、リスト、独自のレコード型、あるいは関数型などを活用し、`Bind` が継続クロージャを呼び出すか否か、何回反復呼び出しを行うか、どのような引数を引き渡すかを実装コードによって完全に制御できます。
標準ライブラリの `Maybe` ビルダーおよび `Result` ビルダーは、計算が失敗した時点で後続の継続呼び出しを即座に短絡（スキップ）します。`examples/computations/Main.tz` には標準の `Result` ビルダーを活用した実践的なサンプルコードが用意されています。
ビルダーを構成する各操作は通常の関数としても直接呼び出すことが可能であり、`def` における型変数、トレイト制約、およびカリー化の利点をそのまま享受できます。
使用されていない操作や補助関数であっても、ビルダー宣言のコンパイル時に厳密な静的型検査を受けます。

```text
let answer: Result<i64, string> = Result {
    let! first = Ok 20
    let! second = Ok 22
    return first + second
}
match answer with
| Ok value -> value
| Error _ -> -1
```

標準の `Maybe` および `Result` ビルダーは、`Bind`、`Return`、`ReturnFrom`、`Zero`、`Combine`、`Delay`、`Run`、`For`、`While` の各操作を完全実装しています。
途中で `None` や `Error` が発生した場合は、後続の `let!`、`do!`、ループ反復、および `Combine` の実行が安全に短絡されます（`Result` におけるエラー型はブロック全体で同一である必要があります）。
空のビルダー本体や `else` 節を省略した `if` 式は、`unit` の成功値（`Maybe.Zero() = Some ()`、`Result.Zero() = Ok ()`）として安全に処理されます。
結果値を生成する `return` は本体ブロックの末尾に配置します。`For` は `Copy<'a> => ['a]` の固定長配列のみを受け取り、
通常の言語構文である `for…in` による非 Copy 要素の借用反復とは動作契約が異なる点に留意してください。なお、Rust のような `?` 演算子や暗黙のエラー型変換は言語仕様として存在しません。
コンピュテーション式（`Builder { ... }` および `let!`・`do!` 等を伴う暗黙コンピュテーション式）の文の位置における `return` は通常関数の早期リターン（[早期リターン（`return`）](#早期リターンreturn)）ではなく、成功を表すモナド値の構築構文（`B.Return`）です（コンピュテーション式内の無名関数ラムダ `\x -> ...` の本体内に記述された `return` はそのラムダからの早期リターンとなります）。早期中断のセマンティクスは、`Bind` や `Combine` が失敗値を受け取った際に継続クロージャの呼び出しを意図的に放棄することによって実現され、`Result` は最初に発生した `Error` をそのまま結果として返却します。
失敗発生位置より前方に記述された通常の `let` 束縛や副作用を持つ `unit` 式が勝手にスキップされることはなく、それらの式で発生した言語トラップが自動的に失敗値へと丸め込まれることもありません。
`do!` 式が要求する成功ペイロード型は `unit` に限定されます。なお、`Maybe` と `Result` の相互変換を行いたい場合は、
`Maybe.to_result error value` または `Result.to_maybe value` を明示的に呼び出してください。

### ビルダーの別名（`@alias`）

`.tc` のトップレベルに `@alias name` と書くと、そのビルダーを `name { ... }` と小文字でも呼べます。
別名はビルダー名のもう 1 つの綴りであり、展開、型検査、生成される IR はビルダー名を書いたときとまったく同一です。
TZ13 で `Async` を削除したので、標準ライブラリのビルダーで別名を宣言するものはありません。別名は利用者のビルダーのための機能です。

```text
@alias identity

def Return :: 'a -> 'a = \value -> value

def Bind :: 'a -> ('a -> 'b) -> 'b = \value next -> next value
```

```text
let upper = Identity { let! value = 42; return value }
let lower = identity { let! value = 42; return value }
```

宣言の規則です。

- `@alias` は `.tc` のトップレベルに 1 行で書き、名前は同じ行に置きます。`def` などの宣言と順序を問わず並べられ、1 ファイルに複数の別名を宣言できます。ドキュメントコメントは前置できません。
- `.tz` と `.tt` に書くと `E1018` です。
- 名前は小文字の ASCII で始まる識別子です。ビルダー名は `.tc` のファイル名で、モジュール名は常に大文字で始まるため、別名がビルダー名と衝突しません。大文字で始まる名前はモジュール名や型名と区別できないので使えません。予約語と、`finally`、`is`、`namespace`、`of`、`try`、`using`、`where` も使えません。同じファイルで同じ名前を 2 回宣言することもできません。これらの違反は `E0002` です。
- 別名は、宣言したビルダーの名前が見える場所で使えます。同じ名前空間、`using` した名前空間、標準ライブラリのビルダーはどこからでも見えます。`::` の後ろに小文字の識別子は続けられないため、名前空間を前置した別名の綴り（`Ns::alias`）はありません。

解決の規則です。

- `name { ... }`（空本体の `name {}` を含む）の `name` は、まずビルダーのモジュール名（名前空間付きでも）として解決し、当たらなければ別名として解決します。別名は利用者のビルダー、標準ライブラリのビルダーの順に探し、同じ層で見えるビルダーが 1 つならそれを使います。複数あれば `E1004` で、ビルダー自身の名前（`Acme::Tools::Parser { ... }`）で選びます。`using` した 2 つの名前空間に同じ名前のビルダーがあっても、別名は宣言したビルダーを選び、両方が宣言していれば `E1004` です。
- 別名の意味を持つのは `{` の前の位置だけです。値、型、モジュール修飾の位置では通常の識別子のままで、同名のローカル変数があってもビルダーの解決は変わりません。`identity.Return` は `E1002` です。`Identity.Return` と書きます。`name { field: value }` はこれまでどおりレコードリテラルです。本体が空の `name {}` は、別名があれば別名が先に選ばれ、同名の（小文字の）空レコードがあっても変わりません（`Name.tc` と空レコード `Name` の関係と同じ）。
- どのビルダーにも別名にも当たらない小文字の `name { ... }` は `E1018` で、`@alias name` の宣言を案内します。本体が空の `name {}` も、その名前のレコードがなければ同じです（あれば空のレコードです）。例外は TZ12 と TZ13 で削除した `task { ... }`（`removed_task_expression`）と `async { ... }`（`removed_async`）で、利用者のビルダーに当たらなければ `E1040` です。`Async { ... }` も、利用者のモジュール `Async` がなければ `E1040` です（[非同期計算（Async）](#非同期計算async)）。
- opt-in の std モジュール（D-40）がビルダーの別名を宣言すれば、その別名の語がソースにあるときにもモジュールを読み込みます（`stdlib::OPT_IN` の `aliases`）。今は別名を宣言する std モジュールはありません。opt-in のモジュールの宣言を利用者の無修飾の名前から隠す規則は、別名には適用しません。

### ビルダー名を省略した本体

関数の本体ブロック、通常の式ブロック、および `Main.tz` のトップレベルにおいては、明示的なビルダー名を前置することなく、直接 `let!`、`do!`、`match!`、`return`、`yield` を記述できます。
これは `main` 関数専用の特殊ルールではなく、引数を持つ通常の関数、private 関数、別モジュールの関数、ジェネリック関数、再帰関数、`\value ->` 無名ラムダ式、`let` で宣言されたローカル関数、型クラスのデフォルトメソッドおよびインスタンス実装、ならびに `.tc` の補助関数に至るまで、完全に統一された同一の推論ルールが適用されます。
なお、トップレベルの名前付き関数を宣言する際は従来どおり明示的な `def` シグネチャが必須です（エントリーポイントの `main` も同様であり、型シグネチャを勝手に省略できる例外ルールは存在しません）。
明示的に `Builder { ... }` と記述した場合は、従来どおり単一の指定ビルダー操作へと静的に展開され、その挙動が変更されることはありません。
また、感嘆符を伴わない無修飾の `do expression` は単なる `unit` 型の通常式であり、モナド計算を実行する `do! expression` とは明確に区別されます。

```text
let! line = IO.gets ()
let! value = line
do! IO.puts value
```

上記のトップレベルコードのエントリーポイント型は、推論によって `IO<Maybe<unit>>` となります。まず `IO` アクションが実行されて 1 行を読み取り、その結果が `Some` であった場合にのみ後続の標準出力書き込みを実行します。
読み取り結果が `None`（EOF 等）であった場合は残りの文の実行を短絡し、全体の `IO` アクションの結果として安全に `None` を保持します。計算結果を明示的に取得したい場合は、
`def read_and_echo :: IO<Maybe<unit>>` のように名前付き関数として定義し、呼び出し側で `IO` の実行結果に対してパターンマッチを行ってください。
なお、実行ドライバーはトップレベルの `IO` 結果の値をコンソールにダンプすることなく安全に解放し、内部の戻り値が `None` や `Error` であった場合であっても、プログラムの正常な計算結果としてプロセス終了コード 0 を返します。
エラーメッセージを標準エラー出力へ表示したり特定の終了コードでプロセスを終了させたりしたい場合は、エントリーポイント側で明示的なエラーハンドリングを記述してください。

<!-- rule: CTL-033 -->
使用するビルダーの選定は、ソースコード上の構文名ではなく、コンパイル時に解決された式の静的型と公開操作シグネチャに基づいて決定論的に行われます。
本体式が要求する期待結果型（戻り値型）から一意に確定する場合はそのビルダーが採用され、未確定の場合はブロック内の最初の `bind` 式の右辺型から推論されます（式で終わるトップレベルのコードでは、最初の `let!`・`do!` より前に `while`・`for`・`if` 文があっても、その束縛が `IO` であればそれらも記述順にその場で直接実行されます。一方、`do!` や `return` で終わるトップレベルや戻り値型の無いラムダなどビルダーで組み立てる計算では、最初の束縛より前に制御文を置くと `E1018` となります）。
各 `bind` の位置においても右辺式の型が検査され、現在のビルダーの型シグネチャに自然に適合するものが優先されます。先頭の通常 `let` にはパターン分解 `let`（`let (a, b) = ...` 等）も含まれます（GD91）。サフィックスのない整数リテラルの右辺は `Bind` の第 1 引数が整数型または型変数のビルダーと、小数点のあるリテラルの右辺は浮動小数点型または型変数のビルダーとだけ適合します（適合するものがなく数値型を受け取るビルダーだけがある場合はそのビルダーを選び型検査で診断します）。構造が明確に定まった入力型は型変数のみの汎用入力よりも優先度が高く評価され、同一優先度で複数の候補ビルダーが競合した場合や、適合する候補が 1 つも存在しない場合は静的解決エラー `E1018` となります（宣言順序などの不安定な基準で勝手に選定されることはなく、型注釈の付与または明示的なビルダー名の指定が要求されます）。`Bind` を定義しないビルダーは、結果型の照合では `Zero` の後ろに `BindReturn`・`Bind2` も候補とし、束縛右辺の照合では `Bind` の候補が 1 つもないときだけ `BindReturn`・`Bind2`・`MergeSources` の最初の引数を照合します。`return!` は、期待する結果型が閉じていて現在のビルダーの `ReturnFrom`（最初の引数が型変数のみでないもの）が値型・結果型と同時に単一化できるなら `B.ReturnFrom` を使い、そうでなければ上記の束縛右辺照合を行い、候補がなければ `B.ReturnFrom` として診断します（GD38）。
ブロックの先頭に記述された通常の `let` 束縛や副作用を持つ `unit` 式も、選定されたビルダーの `Delay` の内側へと正しく配置されるため、`IO` などの遅延アクションが実際に実行されるまで不要に先行評価される心配はありません。
なお、ビルダーによるモナド合成を必要とせず、単に `do` 文と末尾の `return` 式のみで構成されたブロックは、通常の `unit` 式列と最終結果式として自然に最適化されます。

<!-- rule: CTL-034 -->
無修飾の `do expr`（`!` なし）は、`unit` 型の通常式を文として実行するだけで、束縛ではありません。
式で終わるトップレベルのコードに無修飾の `do` があっても、`let!`・`do!`・`match!`・`return!`・`and!` の束縛が無ければ、最後の式は `do` の無い同じコードと同じく入口の値になり、
[トップレベルの結果式の表示と終了コードの規則](#アプリケーションのエントリーポイント)がそのまま適用されます（`let n = 41` / `do Debug.print "x"` / `n + 1` は `42` を表示します。最後の式が `IO` の値であれば 1 回実行されます）。
最後の式の型が `unit` の場合と、`unreachable ()` のように型が決まらない場合は、その式を `unit` の文として扱い、入口の値は `()` です。
最後の文が `do expr` の場合、その文は値になりません。`do` のオペランドは `unit` でなければならず、`do 42` で終わるコードは `E1003` です。最後の式の値の位置（ブロックの結果、`if` のブランチ、`match` のアーム）にある本体が `do expr` で終わる場合、最後の式は全体が `unit` の文として検査されます（その `do` のオペランドも、ほかのアーム・ブランチも `unit` でなければなりません）。
最後の式が `match` で、そのアームが `do`・`do!` を含む本体である場合、アームの本体は記述した位置でそのまま実行されます。
束縛を含まず無修飾の `do` のみがある本体は、期待される型がビルダーの型に一意に決まるときでも先に通常のブロックとして検査し、末尾の式が `unit` で結果型と合わないときだけビルダーの計算（`Zero`）として扱います（`unit` を返すビルダーがあるプロジェクトで `unit` が期待される場合は、関数・ラムダの本体だけを通常のブロックとし、`match` アームや `if` 分岐はビルダーの文脈を保ちます。GD38 / D-75）。

<!-- rule: CTL-035 -->
結果の型が決まらない本体（結果の型の注釈がないラムダの本体、`let` の値のブロック、期待する型の無い `if` のブランチや `match` のアーム）にも、同じ規則が適用されます。
束縛が無ければ、無修飾の `do` の後の最後の式が本体の値になります（`let f = \() ->` / `let n = 41` / `do Debug.print "x"` / `n + 1` の `f ()` は `42` です）。
最後の式の型が、その式を検査する時点で決まっていない場合（型の未定の引数をそのまま返す `\x -> …` の `x` など）は、`unit` の文として扱います。値を返すには、引数か結果の型を注釈してください。
値を使わない途中の文（波括弧ブロック内の文および `;` で終わる文）のブランチ・アーム・入れ子のブロックでは、最初の束縛の右辺の型が std の `IO` である場合（および束縛が制御文の中にだけある場合）は、`unit` を期待してその場で実行します。`IO` 以外のビルダー（`Maybe`・`Result`・カスタムビルダー）である場合は、従来どおり計算を組み立てて値を破棄します（GD81 / D-76）。
束縛を持つ本体（ビルダーで組み立てる計算）の末尾の通常式は、従来どおり `unit` に限られ、暗黙の `return` はありません。

<!-- rule: CTL-036 -->
ビルダー名を省略した本体に無修飾の `do expr` が含まれ、かつ制御文の内部を含めて束縛やビルダー操作（`let!`・`and!`・`do!`・`match!`・`return`・`return!`・`yield`・`yield!`）が一切無い場合、期待する型に一意のビルダーがあっても先に通常のブロックとして直接実行されます（`do` を外した本体と同一の型・値・制御フローとなり、分岐や末尾の `do expr` には `unit` オペランド制約が維持されます。`unit` を返す非関数位置のアーム・分岐を除く）。また、期待する型のビルダーが 1 つに決まる本体で束縛が制御文（`if`・`if let`・`for`・`while`・`while let`・通常の `match`）の内部にのみあり、後ろに文のある `return` を含まない場合、標準 `IO` は `IO { ... }`（次いで暗黙計算、値位置外の制御文に束縛があればその診断を報告）、標準 `Maybe`／`Result` および `Delay` のない利用者ビルダーは通常ブロック（次いで本体全体の計算）、`Delay` のある利用者ビルダーは本体全体の計算（次いで通常ブロック）の順に解釈されます（GD38 / D-75）。

<!-- rule: CTL-037 -->
結果型が確定している直接実行本体（関数本体、型注釈付きブロック、条件分岐のブランチ、`do!` を含む直接実行トップレベル等）が無修飾の `do expr`（`!` なし）で終了する場合も、`expr` は `unit` 型の文として検査され、本体の型は `unit` となります。非 `unit` のオペランド（例: `do 42`）はオペランド位置で `E1003` となり、本体の値として受理しません。

性質の異なる複数のビルダーによる計算結果を暗黙に平坦化したり、`None` と `Error` をプログラマに無断で相互変換したりすることはありません。
特別な合成操作を持たない通常のビルダー同士の組み合わせにおいては、外側のビルダーの `Return` に対して内側の計算結果がそのまま渡されるため、例えば `Maybe<Result<T, E>>` のようにソースコードの記述順序に従った自然な入れ子構造が維持されます（内側が遅延計算である場合は遅延セマンティクスもそのまま保持されます）。
同一ビルダー内における連続した `bind` 処理は従来どおり機能し、短絡評価の有無や継続の呼び出し回数は各ビルダーの `Bind` 実装の仕様に従います。

`IO` や独自の遅延ビルダーは、任意の公開操作 `Using` を定義することで、異なる種類の計算を透過的に合成・統合できます。
外側のビルダーを `B`、右辺式のビルダーを `M` とした場合、コンパイラは `M` の `Bind`、`Return`（該当時は `BindReturn` や `Bind2`）、`Delay`、および `Run` を利用して `source : (A -> R) -> S` という型のアクションを自動合成し、それを `B.Using source (value -> rest)` へと引き渡します。
標準ライブラリの `IO` ビルダーにおける `Using` のシグネチャは以下のとおりです。

```text
def Using :: (('a -> 'b) -> 'c) -> ('a -> IO<'b>) -> IO<'c>
```

`IO.Using` は、`IO` アクションが実際に実行されたタイミングでのみ `source` を呼び出し、`source` 内部で継続クロージャが呼び出された場合に限り後続の `IO` を実行します。
これにより、自然な `IO<Maybe<T>>` や `IO<Result<T, E>>` の合成計算が実現され、独自の失敗値、要素列挙、および継続の呼び出し回数が完全に尊重されます。
コンパイラは特定の union バリアント名やビルダー名をハードコードしておらず、ユーザー定義ビルダーにおける `Using` も通常の静的型検査および所有権検査を受けます。
`Using` が宣言されているにもかかわらず型シグネチャが合致しない場合は型エラーとして厳密に報告され、別の合成ロジックへ勝手にフォールバックすることはありません。
本機能は、あらゆるモナド同士を無原則に同一の型へ自動平坦化するような危険な暗黙変換を提供するものではありません。

並列バインド構文 `and!` は、グループの先頭の右辺式からビルダーを選定し、後続の右辺式もそのビルダーの `MergeSources` または `Bind2` 操作に対して型適合する必要があります。
すべての右辺式が左から右の順序で厳密に評価されるルール、グループ内における束縛変数名のスコープ可視性、ならびに型注釈や `mut` 修飾子の規則は、明示的なビルダー構文と完全に同一です。
`match!` 構文は、選定された `Bind` の継続クロージャの内部で通常の `match` 式を実行します。戻り値をそのまま伝播させる `return!` においても、暗黙のエラー変換が行われることはありません。
再利用可能な継続クロージャの内部へ排他借用参照をキャプチャすること、および借用参照の生存期間を不当に延長しようとする操作は、一貫して安全にコンパイルエラーとなります。

### 操作と展開規則

ビルダー操作の関数名は大文字と小文字が厳格に区別されます。以下の説明において `B` は解決されたビルダーモジュール、
`C` は同一ビルダーの構文木として再帰的に脱糖（展開）される後続部分を表します。
また `delay(C)` は、ビルダー内に `Delay` 操作が定義されている場合は `B.Delay (\u -> C)` へとラップし、定義されていない場合は `C` そのものとして扱われます（ここで `u` はコンパイラが自動生成する未使用の `unit` 引数です）。

| 記述構文 | 脱糖（展開）先の関数呼び出し |
|---|---|
| `let x [: T] = value; C` | 通常のローカル変数束縛の後に後続式 `C` を評価 |
| `let! x [: T] = value; C` | `B.Bind value (\x -> C)`（型注釈 `T` は抽出された値に対して適用） |
| `do! value; C` | `B.Bind value (\u -> C)`（継続クロージャの入力型は `unit`） |
| `return value` / `return! value` | `B.Return value` / `B.ReturnFrom value` |
| `yield value` / `yield! value` | `B.Yield value` / `B.YieldFrom value` |
| 空の本体、末尾の通常束縛や通常式 | `B.Zero()`（通常式は `unit` 型に限定） |
| `if condition { C1 } else { C2 }` | 通常の言語構文の `if` 式によって選択された分岐のみを評価 |
| `if condition { C }` | 省略された `else` 節として `else { B.Zero() }` を自動補完 |
| `match! value with arms; C` | `B.Combine (B.Bind value (\x -> match x with arms)) (delay(C))`（暗黙本体の標準 `Maybe`・`Result`・`IO` および異種ビルダー右辺を除く。GD38） |
| `C1; C2` | `B.Combine C1 (delay(C2))`（通常の束縛や通常式、bind は上記ルールに準拠） |
| `for pattern in values do C` | `B.For values (\element -> pattern をマッチ分解して C)` |
| `while condition do C` | `B.While (\u -> condition) (B.Delay (\u -> C))` |
| `while let pattern = expr [when guard] do C` | 継続フラグ（`std::Arc<std::Atomic<bool>>`）と 1 回分の `let rec round = \() -> match expr with \| pattern [when guard] -> (true, C) \| _ -> (false, B.Zero())` を作り、`B.While` と `B.Delay` で回します。不一致時はフラグを `false` に落として `B.Zero()` を返します（各回の値は次の回の前に解放されます。`Combine` は後続文があるときのみ必要です。`round` はローカルの `let rec` のため、型変数を含む値や遅延ビルダーでの所有値の直接捕捉は `E1005`・`E1013`・`E1012` となり、先に `let view = ref c` と借用に束縛して使います。GD25） |

ビルダーの `For` 操作に展開される `for`（`Maybe`・`Result`・利用者のビルダー）では、整数範囲（`a ..= b`、`= a to b`、`= a downto b`）を `values` に渡せません（`E1005` になります。GC40）。直接実行される本体（`IO { ... }` や `do!`・`let!` を伴う通常制御フローの本体）では `for i = a to b do`・`for i = a downto b do` をそのまま使用できます。

`return!`・`yield!`・`do!`・`match!` の `!` は、キーワードの直後に空白を空けずに書きます。空白、改行、コメントを挟んだ `!` は、後続の式の単項論理否定です（`return !ready` は `return (!ready)` と同じです）。ただし、文の先頭の `match ! value with` のように `!` の前後両方に空白がある場合は、`match! value with` と同じです。`tsuzuri fmt` はこの形を `match!` に直します。`let`・`use`・`and` の後の `!` は、空白があっても束縛の `!` です（GD94）。

コンピュテーション式全体は外側から `delay(C)` でラップされ、ビルダーに `Run` 操作が定義されている場合はさらに `B.Run (delay(C))` として実行されます。
`Delay` と `Run` はそれぞれ個別に定義を省略することが可能です。ただし、`while` ループ構文を使用する場合は、ビルダー内に `While` と `Delay` の双方が定義されていることが必須となります。
例外として、ビルダー名が標準ライブラリの `std::IO`（`IO { ... }` または `std::IO { ... }`）に一意解決される明示ブロックは、個別の `IO.Bind`／`IO.While`／`IO.For` クロージャ連鎖ではなく、単一の遅延サンク（`\() -> ...`）内の直接制御フロー（`let!`・`do!`・`match!`・`and!`・`return!` は順次アクション実行、`return expr` はブロック結果値）へと展開されます。
これにより、標準 `IO { ... }` の内部で宣言した `let mut` ローカル変数（`Copy` 型および `Vec`・文字列・レコード・共用体などの非 `Copy` 型）は、`while`／`for` ループ内で直接代入・ムーブ再代入・`ref mut` 排他借用でき、同一 `IO { ... }` 内のループに対する `break`／`continue`、ならびに `use`／`use!` によるレキシカル解放も通常関数本体と同様に機能します。
内部の `let mut` はアクション実行ごとのフレームローカルとして毎回新規生成されるため、同一の `IO<'a>` 値を複数回実行しても呼び出し間で状態が共有・漏洩することはありません。一方、`IO { ... }` の外側から捕捉する変数には従来どおり再利用可能関数の `Capture` 制約・所有権移動規則・A31 借用寿命規則が厳格に適用され、名前空間により `IO` が利用者定義の `.tc` ビルダー等を指す場合や `Maybe`・`Result`・カスタムビルダーでは従来のビルダー操作展開が維持されます。
`Delay` が返却する値の型は本体式と同一の型であっても構いませんし、遅延クロージャ（`unit -> 'a`）や専用のレコード型であっても構いません。
例えば `Delay : (unit -> 'a) -> (unit -> 'a)` として引数のクロージャをそのまま返却し、`Run` を定義しない構成にしておけば、
呼び出し側が明示的に引数 `()` を渡して実行するまで内部の評価が一切行われない遅延計算を極めて簡潔に構築できます。
`Combine` の第 2 引数、`Run` の入力引数、および `While` の本体引数には、この `Delay` の評価結果が渡されます。

`Zero` は引数を取らない値または関数です。`def Zero :: unit` や `fn Zero = ()` として定義可能ですが、
仮引数を持つ `unit -> unit` は 1 引数の関数型シグネチャとなるため、空の本体に対して適用しようとすると引数不一致エラーとなります。
それ以外の代表的な操作シグネチャとしては、`Bind : M -> (T -> N) -> N`、`Return : T -> M`、
`Combine : M -> D -> M`、`For : S -> (T -> M) -> M`、
`While : (unit -> bool) -> D -> M` が挙げられます（ここで `M`、`N`、`D`、`S` は説明用の型名であり、言語仕様として特別な型コンストラクタやランタイムプロトコルが予約されているわけではありません）。
実際のシグネチャと使用箇所の文脈は、通常の Hindley-Milner 型推論によって厳密に整合性が検証され、暗黙の型変換は行われません。
要求される操作がビルダー内に定義されていない場合は `E1018` エラー、引数や戻り値の型不整合は通常の型エラーとして報告されます。
なお、`ReturnFrom` などに対してコンパイラが勝手に恒等関数実装を補うような暗黙のフォールバックは行われません。

### 構文・評価順序・所有権

コンピュテーション式内の各文はセミコロン `;` または改行によって区切られます（末尾のセミコロンは省略可能です）。
`return` および `return!` は各本体ブロックや条件分岐の末尾にのみ記述可能であり、外側の関数から抜け出す早期リターン構文ではありません。
`yield` および `yield!` は 1 つのブロック内に複数回記述可能ですが、それらを結合するためにビルダー内に `Combine` 操作が定義されている必要があります。
暗黙の `return` や `yield` は存在せず、最終結果として `42` を返したい場合は `return 42` のように明示記述します。
`for` および `while` はカスタムビルダー内部の文法としてのみ提供されており、言語の通常式ブロックにループ構文を追加するものではありません。
`For` 操作が受け取るコレクション `values` は配列型に限定されず、そのビルダーが定義する `For` の第 1 引数型によって柔軟に決定されます。
`if` の条件式や `for` の列挙式にレコードリテラルや別のコンピュテーション式を記述する場合は、曖昧性を避けるため丸括弧で囲む必要があります。
同一ブロック内の `let` の右辺式、`return` の引数式、および通常の無名ラムダ式の本体は通常の言語式として扱われ、
そこへ外側のビルダー文脈が自動的に持ち越されることはありません（内側でモナド計算を行いたい場合は、明示的な `Builder { ... }` または暗黙の推論本体をネストして記述します）。

`Name { field: value }` の構文はレコードリテラルを構築します。空の波括弧を持つ `Name {}` は、同一プロジェクト内に `Name.tc` が存在する場合は空のコンピュテーション式、存在しない場合はフィールドを持たない空レコードとして解釈されます（別モジュールに定義された同名の空レコードを明示したい場合は `Module.Name {}` と修飾します）。ビルダーの別名の `name {}` も、同名の空レコードより先に空のコンピュテーション式として解釈されます。
なお、ビルダー名 `Builder` と開始波括弧 `{` は同一行に配置する必要があります。

脱糖されたコードは、通常の静的な関数呼び出しと無名ラムダ式へと純粋に変換されます。呼び出し対象関数の解決、各実引数の左から右への評価順序、
条件分岐の短絡評価、数値演算のトラップ、所有権の移動、および借用検査の規則は通常コードとまったく同一に維持されます。
ビルダー内に `Delay` が定義されていない場合、`Combine` の第 2 引数は通常の正格評価によって即座に実行されます。
短絡評価や遅延評価を行いたいビルダーは必ず `Delay` を定義し、`Combine` 内部で渡された遅延クロージャを必要に応じて呼び出すように実装してください（なお、`Delay` が定義されていても、その実装自身が即座に内部クロージャを呼び出す実装になっている場合は遅延評価にはなりません）。

生成される継続クロージャや遅延本体は、通常の再利用可能なファーストクラス関数値です。標準ライブラリの `Maybe` と `Result` のブロックは例外で、継続を関数値にせず、`match` で書いた場合と同じく、呼び出し側の制御フローとして 1 回だけ実行します。ブロックが捕捉した値の所有者は増えません。本体が値を消費すると、その時点で解放されます。消費しなかった値は、ブロックが終わる時点で解放されます。同じ名前でも、利用者が定義したビルダーには適用されません。ただし、`try` の中（`finally` 付き `try` のハンドラー内を含む）で `@checked` を含む継続は、例外の捕捉境界を保つため関数値のまま残ります（この場合は所有者が増えることがあります）。外部の所有変数をキャプチャした場合は Copy または move となり、クロージャ自身の複製は独立したキャプチャ環境のスナップショットとなります。共有借用参照の生存期間も通常の借用ルールに従って厳密に検査されます。
`let! mut x` の記述は生成された継続クロージャの内部でローカル変数を可変宣言するのみであり、後続の `let!` や `do!`、あるいは `Delay` の境界を越えて外部の可変変数を複数のクロージャ間で共有する機能ではありません。
可変参照 `ref mut` を継続クロージャ内へキャプチャする行為は、データ競合を防ぐため `Capture` 制約によって安全に拒否されます。
そのため、外部の可変カウンタをキャプチャしてインクリメントするような F# 風のミュータブルな `while` ループを記述することはできません。
借用参照を戻り値として返す `Bind` についても、対象値と継続クロージャの双方が借用入力を要求する場合は、言語の借用寿命規則によって安全に拒否されます。
なお、生成される関数呼び出しや無名ラムダ式の構文木に対してもコンパイラの再帰深度上限が適用され、過度に巨大な式ブロックは構文エラー `E0002` となります。

### コンピュテーション式の性能

型検査および所有権検査が完了した後、呼び出し先がコンパイル時に静的に確定しており外部スコープへ脱出しない継続クロージャは、コンパイラによってインラインの直接呼び出しワーカー関数へと高度に特殊化されます。
一時的なキャプチャ環境は呼び出し元のスタックフレーム上に直接配置され、キャプチャされた所有変数を単に読み取るだけであれば、所有権を親スコープで生存させたまま内部的に借用ポインタを渡すことで、環境オブジェクト、配列、および文字列の不要なディープコピーを完全に排除します。
また、外部から観測不可能な 1 回限りの Copy 値の受け渡しについても、メモリコピーではなくスタック上の所有領域のポインタ移動へと最適化されます。
これらはコンパイラ内部の安全な表現最適化であり、関数値が独立したスナップショットを持つという言語セマンティクスや、プログラマが記述したコードに対する借用チェッカーの検証結果を歪めることはありません。
関数の戻り値として返却される配列など、独立した所有権が真に必要なケースにおけるディープコピーは確実に維持されます。

この最適化パスは、特定のビルダー名や数学的なモナド則をあらかじめ仮定することなく、実際に定義された関数の本体コードと呼び出し箇所の文脈を解析して自律的に適用されます。
継続クロージャを複数回呼び出す `Bind`、独自の遅延・実行ロジックを持つ `Delay`／`Run`、短絡評価、評価順序、数値演算のトラップ、および配列の境界検査は完全に維持されます。
また、通常の高階関数、パイプライン演算子 `|>`、ならびに配列やリストの初期化関数に対しても、同一の最適化インライン化パスが適用されます（なお、生成される関数オブジェクトの内部 ABI、ならびに外部公開される C 言語／WASM の ABI が変更されることはありません）。

一方、クロージャが関数の外部スコープへ脱出する場合、呼び出し先が動的にしか定まらない場合、キャプチャした所有変数を内部で消費・上書き置換する場合、あるいは借用参照を外部へ返却する場合などは、安全のために従来のヒープ確保を伴う所有環境へと自動的にフォールバックします。後続の引数がクロージャの所有者を変更する可能性がある場合も、呼び出し対象を先行評価して取得した安全な環境スナップショットが保持されます。
コードサイズの爆発的な肥大化を抑止するため、自動生成される特殊化ワーカー関数の最大数は 1,024 個までに制限されており、これを超える箇所はコンパイルエラーではなく通常の安定したフォールバック経路によってコード生成されます。
これはコンパイラ内部の最適化予算であり、ビルダーの宣言数の制限ではありません。
予算内に収まるプログラムは、ワーカーを要求された順に出力します。予算を使い切るプログラムは、2 回目の出力で、関数とその関数が参照する関数（束縛ごとのラムダなど）を深さ優先の順に出力し、各関数のワーカーをその直後に出力します。
予算で完成できる分の連鎖（`let!` の連なりなど）は全体が直接呼び出しになり、残りの連鎖は最初から通常の経路になります。要求順に出力すると、すべての連鎖が途中で打ち切られて間接呼び出しが残りました（[測定](benchmarks.md#抽象化コストの除去pr032026-10-16)）。

本体が標準ライブラリの `IO { ... }` ブロックだけの関数 `f` を `let!`・`do!`・`return!`・`match!` で直接呼ぶ箇所（`let! x = f a b` など）は、`IO` の値を作らずに、ブロックの本体を直接呼び出します。呼び出しごとの環境の確保と複製、関数値を介した呼び出しは起きません。ブロックの最後の文（`if` や `match!` の各分岐の最後の文を含みます）が自分自身を呼ぶ `return! f ...` のときは、参照や関数値の引数に受け取った値をそのまま渡していれば、反復ごとにスタックを使わないループになります（条件は[再帰とスタック](#再帰とスタック)）。
次のどれかに当てはまる箇所は、`IO` の値を作ってから実行します。

- `IO` の値を変数やフィールドに入れてから実行する、値を関数に渡す、2 回以上実行する。
- `f` の本体が `IO { ... }` の前に束縛を持つ、`if` で 2 つのブロックから選ぶ、`IO.map` などのほかの関数で値を作る。
- ブロックが使わない引数に、リテラルと、解放の要らない変数の読み出し以外の式を渡す。
- ブロックが捕捉する値に、参照カウントを持つ値（`Arc` など）、`Drop` を実装した値、Objective-C や COM のオブジェクトが含まれる。ブロックの最後の `return!` では、ブロックの中のローカル変数にこれらが含まれるときも同じです。プログラムのどこかでこれらの値を使うときは、関数値と、関数値を持つ値（`IO` の値など）も、これらを含むものとして扱います。

最後の条件は、値の解放の時点を守るためです。`IO` の値を実行する間、捕捉した値は実行が終わるまで残り、捕捉した値を消費する本体には複製が渡ります。直接の呼び出しでは捕捉した値が本体へ移るので、解放の時点が変わります。参照カウントや `Drop` がなければ、この違いはプログラムから観測できません。

任意のユーザー実装が常に最速になるという保証ではありません。ビルダー自身のアルゴリズム・
必要な結果領域の確保・エスケープする関数値のコピーも費用に含まれます。
大きな反復には LLVM `-O3` を使い、同じ意味の手書き版と比較してください。
再現手順・測定範囲・限界は [性能測定](benchmarks.md#コンピュテーション式の比較) に記載します。

`match! value with | pattern -> computation` 構文は、ビルダーの `Bind` 操作に渡される継続クロージャの内部で通常の `match` 式を実行するコードへと展開されます。対象式は厳密に 1 回だけ評価され、`None` や `Error` などによって継続クロージャが呼び出されなかった場合は、いずれのマッチ節も実行されることなく短絡終了します。
パターン記述、ガード条件式、網羅性の静的検証、および所有権の移動規則は通常の `match` 式と完全に同一です。各マッチ節の内部において `return` や `let!` を自由に使用できます。

```text
let result = Maybe {
    let! left = Some 20
    and! right = Some 22
    return left + right
}
Maybe.get result
```

並列バインド構文 `and!` は、単純な識別子を束縛する `let!` に後続して記述します。`mut` 修飾子や型注釈を付与することが可能ですが、同一のバインドグループ内における重複した変数名の束縛は `E1001` エラーとなり、他の束縛式の右辺から同一グループ内の他の束縛変数名を参照することはできません。
すべての右辺式は左から右の順序で 1 回ずつ評価された後、ビルダーの `MergeSources` 操作によって左結合で結合され、最終的に `Bind` へと引き渡されます。右辺式の評価自体は失敗値の発生によって途中で短絡されることはなく、評価中に発生した言語トラップでスタックアンワインドされることもありません。
使用するビルダー内に `Bind2` 操作が定義されており、かつグループがちょうど 2 つの束縛と末尾の `return` 式のみで構成されている場合は、効率的な `Bind2 left right (\first second -> result)` へと直接展開されます。それ以外の構成では `MergeSources` 操作が必須であり、未定義の場合はコンパイルエラー `E1018` となります。
単純な単一の `let!` と末尾の `return` 式のみで構成されたブロックについては、ビルダー内に `BindReturn` 操作が定義されている場合に限りそれが優先して使用されます（未定義の場合は通常の `Bind` と `Return` の組み合わせに展開されます）。型シグネチャが不一致の場合は通常の型エラーとなり、別の展開経路へ暗黙にフォールバックすることはありません。
これらの操作はビルダーモジュール側で自由に定義されるものであり、コンパイラは数学的なモナド則や演算の代数的同値性を恣意的に仮定しません。標準ライブラリの `Maybe` および `Result` ビルダーはこれら 3 つの操作を完全実装しており、`Result` においては左側の `Error` が優先して返却されます。
`Delay` が定義されている場合におけるブロック全体の遅延評価、環境キャプチャの制約、および外部の可変変数の捕捉禁止ルールは従来どおり適用されます（なお、`and!` 構文は構文レベルの並列バインドを提供するものであり、tzroutine を自動的に起動したり並列化したりするものではありません）。
キーワードの `use` および `try` は大域的な予約語ではありません。計算式内における `use` および `use!` は、[利用者定義の解放](#利用者定義の解放drop) で解説したとおりレキシカルスコープに基づくデストラクタ呼び出し（Drop 型に対する `drop` メソッドの実行）を行います。一方 `try`、`with`、`finally` はビルダーの操作へ展開される構文ではなく、`Result` 型の値を安全に構築する独立した言語式です（詳細は後述の [検査付き算術と例外](#検査付き算術と例外) を参照してください。言語レベルのスタックアンワインド機構は存在しません）。
なお、カスタム演算子の定義、暗黙の `yield`、高階型（HKT）、および動的なビルダーオブジェクトの生成は現時点で導入されていません。

## 並列実行

CPU のコアを使う処理は、データ並列の `Parallel.*`（[データ並列 API](#データ並列-api)）、借用を子に貸す `Routine.scope`（[共有状態と Routine.scope](#共有状態と-routinescope)）、軽量な実行単位の `tzroutine { ... }`（[tzroutine](#tzroutine)）と、待ち合わせと受け渡しの型（[同期の型（TZ06）](#同期の型tz06)、[取り消しと ErrGroup（TZ07）](#取り消しと-errgrouptz07)、[Channel](#channel)、[DataChannel](#datachannel)、[Atomic / Mutex](#atomic--mutex)）で書きます。自動並列化はありません。

TZ12 で、コールドな一回実行のタスク `task { ... }`、型 `Task<T>`、`Task.run`・`Task.parallel`・`Task.parallel_results`・`Task.scope` を言語から削除しました（仕様のルール TSK-001〜TSK-010 は廃止）。これらを書いたプログラムは `E1040` です。

| 書いたもの | kind | メッセージ | help | 書き換え |
|---|---|---|---|---|
| `task { … }` | `removed_task_expression` | `'task { }' was removed` | `run the work directly, or spawn it with 'tzroutine { ... }' and wait with WaitGroup or a Channel` | 本体をその場で実行する。並行に走らせるなら `tzroutine { … }` で起動し、`WaitGroup` か `Channel` で待つ |
| 型 `Task<T>` | `removed_task_type` | `the type 'Task' was removed` | `return the value directly; to run work concurrently, use 'tzroutine { ... }'` | `T` の値をそのまま返す |
| `Task.run` | `removed_task_api` | `'Task.run' was removed` | `call the work directly` | 仕事を直接呼ぶ |
| `Task.parallel` | `removed_task_api` | `'Task.parallel' was removed` | `use Parallel.init or Parallel.map for data parallelism, or tzroutines with a WaitGroup` | `Parallel.init n (\i -> …)` などのデータ並列、または tzroutine と `WaitGroup`（結果は `Mutex<Vec<T>>` か `Channel` で集める） |
| `Task.parallel_results` | `removed_task_api` | `'Task.parallel_results' was removed` | `use ErrGroup: ErrGroup.go for each job and ErrGroup.wait for the first error` | `ErrGroup`。`ErrGroup.wait` が返すのは完了の時刻で最初の誤りで、入力の添字が最小の誤りとは限らない |
| `Task.scope shared count f` | `removed_task_api` | `'Task.scope' was removed` | `use Routine.scope, which takes the same arguments` | `Routine.scope shared count f`（同じ型と引数） |

- 確かな修正案を持つのは `Task.scope` だけで、`tsuzuri fix` が `Routine.scope` に書き換えます。ほかの書き換えは、実行の時機（コールドなタスクとホットな tzroutine）や結果の受け取り方が変わるので、修正案を持ちません。
- `task` は予約語ではなく、普通の識別子です（`let task = 1`、`def task :: …`）。`task { … }` の形は、`@alias task` を宣言した利用者のビルダーが見えるときはそのビルダーの計算式で（[ビルダーの別名](#ビルダーの別名alias)）、見えないときは `E1018` ではなく `E1040` です。
- `Task` も予約された名前ではありません。利用者のモジュール `Task`（`Task.tz`）、型 `Task`、名前空間やディレクトリの `Task` は普通の名前として解決し、その `Task.run` などは利用者の定義を呼びます。`E1040` になるのは、`Task.run`・`Task.parallel`・`Task.parallel_results`・`Task.scope` と型の `Task` が、どの定義にも解決しないときだけです。見えるモジュール `Task` があれば、そこにない `Task.run` は、ほかのモジュールと同じ `E1002` です（E18）。`std::Task.run` も `E1040` です。

### 並列区間と寿命

`Parallel.*` と `Routine.scope` は同期のフォーク・ジョインです。呼び出しは、すべてのチャンク（`Routine.scope` では、すべての子と、子が起動した tzroutine）が終わってから戻り、結果は添字の順に並びます。入力配列と `shared` への借用は呼び出しの間に閉じ、呼び出しが戻ったあとにチャンクや子が走り続けることはありません。チャンクと子の開始と完了の順は未規定です。`Parallel.*` のコールバックの中で起動した tzroutine は、呼び出し元の境界に属し、`Parallel.*` の呼び出しはそれを待ちません（境界が待ちます）。

`tzroutine { … }` は評価した時点で起動し（ホット）、終わりを待つのは `main`・`export` の 1 回の呼び出し・`test` の 1 件・`bench` の 1 回の計測の境界です（[tzroutine](#tzroutine)）。境界の途中で終わりを待つには `WaitGroup`（`wait`・`go`）を、子の結果を受け取るには `Channel` を、`Result` を返す仕事の最初の誤りを受け取るには `ErrGroup`（`go` と `wait`。`with_context` の `Context` は最初の誤りで取り消されます）を使います。引数の式と捕捉は、言語仕様どおり左から右の順に正格に評価されます。`and!`、デタッチ（待たれない実行単位）、スレッド ID の取得、回復可能な並行の例外はありません。

tzroutine の捕捉と、`Routine.scope`・`Parallel.*` の結果には、参照型（`ref T`・`ref mut T`）を含められません。配列やリストの中の参照と、関数値の環境の中の借用も拒否されます（`E1013`、`values that move to another tzroutine or thread must be owned; ... contains a reference`）。所有値を捕捉し、本体の中だけで借用を作ることは自由です。`Rc`／`Rc.Weak` とそれを持つ値は所有値でも `Send` でないため、tzroutine へ持ち込めません（`E1013`、`values that move to another tzroutine or thread must be Send; ... holds an Rc or Rc.Weak, ...`）。複数の tzroutine で共有するときは、tzroutine ごとに `Arc.share` した `Arc` を持ち込みます。`Arc<T>` は `T` が `Send` かつ `Sync` のとき `Send` です（[Rc / Arc](#rc--arc)）。
型変数は `Send` かどうか分からないので、`Send` を求める操作（`Parallel.*`、`Routine.scope` の結果、`Mutex.create`、`DataChannel.bounded`、`Channel.make`、`dyn (C, Send)` への `Dyn.of`）を本体に持つジェネリック関数は、その要求を制約として持ち続け、使う型ごとに検査します。`Sync` と同じ扱いです。関数が `Send<'a>` を書いていなくても、`'a` を `Rc<i64>` で使えば `E1013` です。`DataChannel.bounded` や `Mutex.create` をラップした関数を通しても、`Rc` を運ぶチャンネルや `Mutex` は作れません。利用者が `def need :: Send<'a> => 'a -> i64` のように書いた制約も、同じく使う型ごとに検査されます。型変数に型引数を適用した型（高カインドの型変数 `'f` の `'f<i64>`、型構築子の一部の適用）も、まだ分かっていない型として同じに扱い、`'f` に `Holder` が決まった使用箇所で `Holder<i64>` を検査します（`Rc` を持つ `Holder<'a>` は `E1013`、`Send`・`Sync` を求めない関数は影響を受けません）。
関数値は、その環境に借用が含まれていないことが静的に証明できる場合に限り、tzroutine へ捕捉したり、`Routine.scope`・`Parallel.*` の結果として返したりできます。高階関数の引数として渡された未知の関数値は借用を保持している可能性があるため、そのまま tzroutine へ捕捉することは保守的に禁止されています（`E1013`。静的な名前付き関数を直接呼ぶか、必要な所有データを明示的に渡してください）。
Copy 型の配列や関数値を捕捉するときは、既存の所有権規則に従って独立した複製が作られるため、大きなデータの捕捉には相応のコピーの費用がかかります。

### 共有状態と Routine.scope

`Routine.scope shared count callback` は、`Routine.scope : (Sync<'s>, Send<'a>) => ref 's -> i64 -> (ref 's -> i64 -> 'a) -> ['a]` の型を持ちます（TZ11。TZ12 で削除した `Task.scope` と同じ型・引数・借用の規則・診断です）。共有借用 `shared` を子 tzroutine 群に貸し、`callback shared index` を `index = 0 .. count - 1` の各値で 1 回ずつ、要素ごとに 1 つの子 tzroutine（`tsuzuri_tz_scope_run`）で呼びます。
呼び出しは、すべての子 tzroutine と、それらが起動した tzroutine が終わってから戻り、結果は `index` の順に並びます。`count` が 0 のときは空配列で、負のときは結果配列の確保でトラップします（`allocation size overflow`）。
`shared` は呼び出しの間だけ貸す借用なので、tzroutine の捕捉と違い、外の値を持ち込まずに共有できます。スコープは境界ではなく、子 tzroutine が作るタイマーは呼び出し元の境界のものです。

- `shared` の型は `Sync` でなければならず、満たさない型は `E1013`（`tzroutines and threads can share only Sync values; ... is not Sync`）です。共有する関数値の環境が借用を保持するか、環境を所有値と証明できないとき（引数で受け取った未知の関数値など）は、`E1013`（`Routine.scope can share only values with proven owned environments`）です。名前を付けた値でも、`ref (\x -> ...)` のように一時値として直接渡した値でも同じで、一時値が保持する借用は、その環境が保持する借用として数えます。`Parallel.map_ref` などの入力配列の要素も同じ規則です（`parallel input elements must have proven owned environments`）。
- `callback` は借用を持った環境を捕捉できません（`E1013`、`parallel callbacks and values cannot retain borrowed environments`）。共有したい値は引数の `shared` で受け取ります。
- 結果は `Send` の所有値で、`shared` を返せません（`E1013`）。
- `Routine.scope` は、ほかの並列 API と同じく、引数をすべて渡して直接呼びます（部分適用や関数値化は `E1013`、`parallel operations must be fully applied directly`）。
- 子 tzroutine は通常の tzroutine なので、`Channel`・`DataChannel`・同期の型で互いを待てます。待機する子 tzroutine の数に上限はなく、`TSUZURI_MAXPROCS=1` でも終わります。全員が待ちに入って誰も起こせないときは、TZ01 の判定が報告し、`Routine.scope` の呼び出しの位置でトラップします。
- 子 tzroutine の中で `Parallel.*`・`Routine.scope`・`tzroutine { }` を使えます。
- tzroutine を起動するので、`pure def` の中（`E1029`）と `--wasm-feature jspi` のない WebAssembly（`E2000`）では使えません。
- 子 tzroutine のトラップは、ほかの tzroutine のトラップと同じくプロセス全体の失敗です。

`Sync` は、複数の tzroutine やスレッドが同じ値の共有借用を同時に使ってよいことを表す組み込みのマーカー（メソッドなし）です。共有借用から値を書き換えられる型は、`Atomic<T>` と `Mutex<T>`（と [同期の型（TZ06）](#同期の型tz06)）です（[Atomic / Mutex](#atomic--mutex)）。
`Arc<T>` は `T` が `Sync` のとき `Sync` で、`T` が `Send` かつ `Sync` のとき `Send` です。`Rc`、`copy` でない extern ハンドル、排他参照、`Seq`、GPU のハンドル、`Copy` でない `dyn`、`Owned.Function`、`BumpArena` は `Sync` ではありません。
`Atomic` と `Mutex` は、関数値に捕捉できません（`E1005`）。関数値は複製されることがあり、複製した `Atomic` や `Mutex` は別のセルになるためです。共有借用 `ref cell` を捕捉するか、`Arc` に入れるか、引数で渡します。

### 実行バックエンドと失敗

ネイティブでは、すべてのプログラムの `Parallel.*` が tzroutine のスケジューラー（`src/runtime/tzroutine.c`）の `tsuzuri_tz_parallel`（`Parallel.init_with_worker` は `tsuzuri_tz_parallel_worker`）で走ります（TZ11 で tzroutine を使うプログラム、TZ12 ですべてのネイティブのプログラム）。呼び出し元と、`min(チャンク数, P) - 1` 個（`tsuzuri_tz_parallel` で呼び出し元が tzroutine でないスレッドなら `min(チャンク数, P)` 個、`tsuzuri_tz_parallel_worker` では呼び出し元を含め常に合計 `min(count, P)` 個）のワーカー tzroutine が、チャンクまたは要素の添字を atomic な加算で 1 つずつ取ります。
P は `TSUZURI_MAXPROCS`（1〜256。既定はオンラインの CPU 数で、256 まで）です。呼び出し元も自分でチャンクを処理し、そのあとワーカー tzroutine の終わりを待ちます。tzroutine の呼び出し元は待つ間 P を手放し、tzroutine でないスレッド（`main` のトップレベル、`export` を呼んだホストのスレッド）はそのスレッドで眠ります。
チャンクの分け方、結果、還元の順序、トラップの扱いは、ワーカー数によらず同じです。0 件の呼び出しはワーカー tzroutine を起動しません。TZ12 より前の常駐スレッドプール（`min(オンラインの CPU 数, 32) - 1` 個のワーカー）はなくなりました。
トラップ隔離ドメイン（`Domain.run`）の中と、`--trap-mode return` で作った export の呼び出しの中では、トラップの frame がそのスレッドのものなので、`Parallel.*` はワーカー tzroutine を起動せず、すべてのチャンクを呼び出したスレッドで添字の順に走らせます。結果は同じですが、並列には走りません。
極めて短い仕事では、確保・コピー・同期の費用が支配的になり、並列化が速さに寄与するとは限りません。
ネイティブの `Parallel.*`・`Routine.scope`・`DataChannel`・`Mutex` は tzroutine のランタイムを使うので、ツールチェーンは aarch64 か x86-64 の POSIX か Windows でなければなりません（`E2002`、`tzroutine requires a POSIX or Windows toolchain on aarch64 or x86-64`）。Windows でランタイムを含む COFF オブジェクトを直接結合する使い方は未対応で（`E2002`）、実行ファイルを出すか、LLVM IR を出してランタイムを 1 回だけリンクします。
スケジューラーのスレッドや tzroutine のスタックを作れないときは、標準エラーに診断を出してプロセスを終了させ、暗黙の成功扱いにはしません。

WASM ターゲットにおいては、デフォルトでは同一の静的型、所有権セマンティクス、および結果順序を維持したまま、外部ホストインポートを一切必要としない軽量な逐次実行バックエンドが使用されます（`Parallel.*` のチャンクを添字の順に 1 つずつ実行します）。
`build --target wasm32 --wasm-feature threads` オプションを指定してコンパイルした場合に限り、共有メモリ型 WebAssembly Workers による真のマルチスレッド並列処理が明示的に有効化され、`Parallel.*` API に共通のコールバック ABI が使用されます。
この threads 機能は WASM バイナリおよびオブジェクトファイル出力モード専用であり、simd128 機能と自由に併用できます（なおネイティブターゲット、`run`、`check`、ヘッダー出力、および LLVM テキスト出力モードでの指定は `E2000` エラーとなります）。
実行には Node.js 20 以降の `worker_threads` モジュール、ならびに `SharedArrayBuffer` / shared `WebAssembly.Memory` に対応した実行環境が必須となります。必要なホストインポートは `env.memory` および `tsuzuri_threads.spawn_workers` / `worker_ready` です。
実行制御は同梱の Node.js 向けランタイム `src/runtime/wasm-threads.mjs` に定義された `createThreadPool` を通じて行い、`call` による同期実行、および完了時の `close` の await 処理を記述します。最初の並列の呼び出しのときに $\min(\text{CPU コア数}, 32) - 1$ 個のワーカーが生成され、以降の呼び出しで再利用されます。
ワーカー数は 0 〜 31 の範囲で明示指定可能であり、ワーカーの初期化に失敗した場合に勝手に逐次実行の成功扱いにすり替えることはありません（ホスト環境の不備はインスタンス化エラー、ワーカー内でのトラップは呼び出し全体の実行失敗となります）。
各ワーカースレッドには 256 KiB、メインスレッドにはデフォルト 1 MiB のスタック領域が割り当てられ、メモリ上限（デフォルト 16 MiB、`--wasm-max-memory` でカスタマイズ可能）の内部にスタック、静的データ、およびヒープ領域のすべてが収容されます。Node.js ホストはモジュールが要求した `env.memory` の最大ページ数（デフォルト 256 ページ）を起動時に一括確保するため、実行中の動的な `memory.grow` は発生しません。
各関数はスタックフレーム確保直後にスタックポインタの境界を検査し、スタックオーバーフロー時はフレームメモリを使用する前に安全にトラップします（ワーカースレッドのスタックはヒープ領域上に確保されるため、隣接する他のメモリーブロックを不正に上書き破壊することを防ぐためです）。
ホスト側は各ワーカーインスタンスにおいて、エントリポイント `tsuzuri_thread_entry` の呼び出し前にグローバル変数 `__stack_pointer` をスタック上端アドレスに、`tsuzuri_stack_base` および `tsuzuri_stack_top` をスタックの有効範囲へと正しく初期化します（両方が 0 の場合はメインスレッドのスタックを意味するため、範囲が未設定のワーカーは最初の関数呼び出しで安全にトラップします）。
`--emit object` で出力されたオブジェクトファイルを独自にリンクする場合は、これらのグローバル変数、`__stack_pointer`、およびスレッドランタイム関数を忘れずに `--export` してください。
並列の呼び出しが戻るまで、すべてのコールバック関数の完了と結果データの同期公開が確実に待機されます。正常終了時は所有ヒープ領域が完全に回収されます（ワーカースレッドのスタックはプールの寿命に従い、トラップが発生したプールは再利用されずに安全に破棄・クローズされます）。
既定の WASM（tzroutine のランタイムを使わないプログラム）では、`Atomic` は通常の命令、`Mutex` はロックを示す 1 つのフラグになり、`DataChannel` の操作はモジュールの中の IR（満たされない待ちはその場でトラップ）で、import は増えません。`--wasm-feature jspi` で tzroutine を起動するプログラムでは、`Mutex` と `DataChannel` は tzroutine のランタイム（`tzroutine.c` の JSPI 版）のもので、待つのは待つ tzroutine だけです（TZ09）。`--wasm-feature threads` では、`Atomic` は WASM の atomic 命令になります。`Mutex` と `DataChannel` も使えます（ロックの語と待ちは共有メモリの atomic 命令と `memory.atomic.wait32` で、スレッドごとの状態はインスタンスごとの WebAssembly のグローバルです。ホストのグルーは変わりません）。`Routine.scope` は tzroutine を起動するので、`--wasm-feature jspi` のない WebAssembly では `E2000` です。`--freestanding` では、`Mutex`・`DataChannel`・`Parallel.*`・`Routine.scope` は `E2000` です（`--freestanding cannot use tzroutine: ...`）。`Atomic` はランタイムを使わないので通ります。
extern 関数を使用するワーカーには同一のホスト環境定義が必要であり、`createThreadPool` の `importsModule` が各インスタンス用の `createImports({memory, workerId, data})` を返却します。
なお Web ブラウザ環境で動作させる場合は、HTTP レスポンスヘッダーに `Cross-Origin-Opener-Policy: same-origin`（COOP）および `Cross-Origin-Embedder-Policy: require-corp`（COEP）を設定して cross-origin isolation を有効化し、専用の Web Worker ホストスクリプトを別途用意する必要があります（Node.js 用のホストコードをそのままブラウザ環境へインポートすることはできません）。
`Parallel.*` と `Routine.scope` は、ネイティブでも WASM でも同期の呼び出しであり、GUI の UI スレッドやブラウザのイベントループを空ける非同期 API ではありません。ネイティブで待ち時間のあいだにほかの計算を進めるには、tzroutine を使います（[tzroutine](#tzroutine)）。ホストのイベントループに計算を預ける仕組みはありません（[非同期計算（Async）](#非同期計算async)）。
チャンク・子・tzroutine の内部で発生した言語トラップ、メモリ不足、および無限ループに関する規則は通常式とまったく同一であり、
失敗時におけるスタックアンワインド、捕捉された所有変数のクリーンアップ、およびほかのチャンクや tzroutine の強制キャンセルは保証されません。
すべてが正常に終了した場合、使用されたすべての所有メモリは漏れなく回収され、ガベージコレクションに依存することのないメモリ管理が達成されます（`Arc` で共有した値は、最後の所有者を解放した tzroutine がその場で解放します）。

## tzroutine

<!-- rule: TSK-011 --> <!-- rule: TSK-012 --> <!-- rule: TSK-013 --> <!-- rule: TSK-014 --> <!-- rule: TSK-015 --> <!-- rule: TSK-031 -->

`tzroutine { body }` は、ブロックを新しい tzroutine（専用のスタックを持つ軽量な実行単位。Go の goroutine に相当）として起動し、`()` を返す式です（TZ02、D-61）。`tzroutine` は直後が同じ行の `{` のときだけの文脈キーワードで、ほかの位置では識別子です。

- **型**: 本体は型 `unit` の通常のブロックで、ほかの型は `E1003` です。`let!`・`do!` は関数の本体と同じく IO をその場で実行し、`let` は改行でも終わります。`return` は関数の本体と同じ扱いです。式の型は `unit` です。
- **捕捉**: 所有値はムーブ、Copy の値は複製で、捕捉は `Send` でなければなりません（`Rc` などは `E1013`。規則の詳細は [並列区間と寿命](#並列区間と寿命)）。借用（`ref`、借用した関数の環境）の捕捉は `E1013`、ムーブした値の外での使用は `E1012`、外の `let mut` への代入は `E1014`、本体から外のループへの `break`・`continue` は `E1023` です。`pure def` の中では `E1029`、`const` の初期化では `E1026` です。
- **評価**: `tzroutine { … }` を評価すると捕捉を環境へ移し、tzroutine を作ってから次の式へ進みます。親の続きと子の本体の間に順序はありません。本体はちょうど 1 回走り、使わなかった捕捉は本体の終わりに 1 回だけ drop されます。本体のトラップはプロセス全体の失敗です。`Parallel.*` のコールバックの中で起動した tzroutine は呼び出し元の境界に属し、`Parallel.*` の呼び出しはそれを待ちません。ネイティブの `Mutex.with_lock` は tzroutine のロックなので（TZ06。TZ12 からすべてのネイティブのプログラム）、その中で `Routine.yield` や待つ操作を呼べます（TZ05 まではトラップ）。
- **終了の待ち**: 実行ファイルの `main`（トップレベルのコード、`def main`、IO の入口）、`export def` の 1 回の呼び出し、`tsuzuri test` の 1 件、`tsuzuri bench` の 1 回の計測は、その中で起動した tzroutine（孫を含む）がすべて終わるまで戻りません。待つのは本体が戻った直後で、トップレベルの最後の式の値はその前に計算され、待った後に表示されます。全員が待ちに入り、起こせるタイマー・netpoller の待ち・生きている共有の `Anchor`・（メインスレッド自身が待っていないときの）`MainThread.post`／`MainThread.after` の未実行の関数がなければ、ランタイムが `Tsuzuri runtime: all tzroutines are asleep - deadlock! (<n> waiting: <理由>, ...)` を書いてトラップします（GB37）。
- **`Routine`**: 組み込みのモジュール。`Routine.go :: own Owned.Function<unit, unit> -> unit`（所有する関数を新しい tzroutine で 1 回呼び、drop する）、`Routine.yield :: unit -> unit`、`Routine.count :: unit -> i64`（生きている tzroutine の数 + 1）、`Routine.max_procs :: unit -> i64`、`Routine.cpu_count :: unit -> i64`、`Routine.with_locked_thread :: (unit -> 'a) -> 'a`（TZ08。関数の間、呼んだ tzroutine をその OS スレッドに固定する。固定する先は呼んだ OS スレッドで、tzroutine の中ではワーカーのスレッド。プロセスのメインスレッドへは移さない。固定された tzroutine が待つと OS スレッドも眠り、P はほかのスレッドへ渡る。tzroutine でないスレッドと WebAssembly では関数を呼ぶだけ。Cocoa のオブジェクトを扱う本体には、固定と autorelease pool を兼ねる `ObjC.pool` を使う。[Objective-C のクラスとメッセージ送信](#objective-c-のクラスとメッセージ送信)。Windows の Win32 UI スレッドは、ファイバーではない通常の OS スレッドでありコールバックが P の再取得を行わず `main` 終了まで同一スレッドを維持するため、`main` のトップレベルで実行することを既定として推奨する。なお `main` スレッドの既定スタック予約は MSVC リンカーで 1 MiB、同梱 MinGW で 16 MiB である。`Routine.with_locked_thread` 内で Win32 UI を実行する場合は tzroutine のファイバーのスタック（既定 1 MiB 予約、`TSUZURI_TZROUTINE_STACK_KIB` で全 tzroutine の予約サイズを変更可能）上で動作するため、`CoInitializeEx` と `CoUninitialize` は `with_locked_thread` の関数内で対にして完結させる。W28）、`Routine.scope :: (Sync<'s>, Send<'a>) => ref 's -> i64 -> (ref 's -> i64 -> 'a) -> ['a]`（TZ11。TZ12 で削除した `Task.scope` と同じ型・借用の規則・診断で、子ごとに 1 つの tzroutine。子は待ってよく、呼び出しは子と子が起動した tzroutine の終わりを待って結果を添字の順に返す。スコープは境界でなく、子のタイマーは呼び出し元の境界のもの。tzroutine を起動するので `pure` の中と WebAssembly では使えない）。
- **`MainThread`**（M09）: 組み込みのモジュール（std のファイルを持たない予約モジュール。利用者の `MainThread.tz` は `E1011`）。`MainThread.post :: own Owned.Function<unit, unit> -> unit`（所有する関数をプロセスのメインスレッドで 1 回呼ぶよう予約してすぐ戻り、呼んだ後に drop する）、`MainThread.after :: i64 -> own Owned.Function<unit, unit> -> unit`（少なくとも `d` ナノ秒後に同じことをする。`d` が 0 以下なら `post` と同じ）、`MainThread.is_current :: unit -> bool`（呼んだスレッドがプロセスのメインスレッドか）。どのスレッド（`main`、tzroutine、コールバック、export を呼んだホストのスレッド）からも呼べ、メインスレッドから呼んでもその場では呼びません。同じスレッドからの `post` は投入の順に、`after` は期限の順に呼ばれます（同じ期限どうしの順は決めません）。投入した関数が呼ばれるのは、メインスレッドがメインのディスパッチキューを処理するとき（`[NSApp run]`、`CFRunLoopRun`、`dispatch_main`）だけです。Tsuzuri の待ち（`Channel.recv`・`Time.sleep`・境界の終わりの待ち）はキューを処理しません。捕捉は `Owned.function` の規則（Send）に従い、効果は `task`（`post`・`after` は `alloc` も）で、`pure def` の中では `E1029` です。
  - 境界: 投入した関数は静的コールバック（W12）と同じ規則で呼ばれます。`main` の間は `main` の境界に属し、中で起動した tzroutine は `main` の終わりで待たれます。`main`・`test`・`bench` の境界の本体が返った時点で残っている投入は、呼ばずに投入の順に drop します（捕捉した値の `Drop` は 1 回だけ走り、境界の待ちはその後です）。それより後の `post`・`after` は、呼んだスレッドでその場で drop します。飽和して来ない期限（`dispatch_time` が `DISPATCH_TIME_FOREVER` に丸める遅延）はキューに積まず、境界の終わりの drop を待ちます。ライブラリ出力（`--emit object`・`shared`・`llvm`・`bitcode`）では、投入はプロセスの寿命の間残り、ホストの run loop が呼びます。
  - target: `check` はどの target でも受け入れます。`build`・`run`・`test`・`bench` は macOS（`aarch64-apple-darwin`）だけで、ほかの native の target は `E2002` `platform_unsupported_api`（`--emit llvm` を除く）、WebAssembly は `E2000` `wasm_main_thread_unsupported` です。`--trap-mode return` と `--freestanding` とは組み合わせられません（`E2000` `option_conflict`）。ランタイムは `src/runtime/mainthread-darwin.c` です。投入した関数は自前のキューに置き、メインキューにはそのキューを処理する呼び出しだけを積みます（投入には多くて 1 つの `dispatch_async_f`、期限にはいちばん早い期限のための `dispatch_after_f`）。投入はまとめて順に呼び、呼ばれている関数が新しく投入したものは次の回に回します。境界の終わりには残った記録をすべて解放するので、メインスレッドがキューを処理しないプログラム（投入する `bench`）でも、投入ごとのメモリは残りません。`MainThread` を使わないプログラムの IR・C の単位・出力は変わりません。
  - W19 との関係: `post`・`after` に `Owned.function (\() -> …)` でじかに渡した関数は、効果 `pinned`・`main_thread` を持っていてもかまいません（メインスレッドは 1 つの固定したスレッドです）。その辺は効果を呼んだ側へ運ばないので、tzroutine から UI のハンドルに触れる処理を投入できます。別の場所で作った `Owned.Function` の値を渡す形は、関数値として検査されます。
  - 規律: メインスレッド（`main` やメインスレッドのコールバック）で `Channel.recv`・`Time.sleep`・`WaitGroup.wait` を待つと run loop が止まります。処理は tzroutine で行い、結果を `post` で戻します。`[NSApp terminate:]` は `exit()` を呼び、境界の待ちも `Drop` も走らないので、`applicationShouldTerminate:` で取り消して run loop を戻し、`main` を返します。周期の処理は `after` を投入し直します（`Time.after_func`・`Timer`・`Ticker` はワーカーで発火します）。`MainThread.post`・`MainThread.after`（飽和して来ない期限 `UINT64_MAX` を除く）で投入した未実行または実行中の関数が残っている間は、メインスレッド自身が待っていない限りデッドロックと判定しません（その間は、メインスレッドが run loop を処理しないホストでの本当のデッドロックも報告されません。GB37）。
- **共有の `Anchor`**（M09）: `Anchor.create_shared :: (Send<'a>, Sync<'a>) => own 'a -> Anchor.Shared<'a>`、`Anchor.shared_token :: ref Anchor.Shared<'a> -> i64`、`Anchor.read_shared :: (ref 'a -> 'b) -> i64 -> Result<'b, Anchor.Error>` は、どのスレッドからでも参照できる共有アンカーです。`Anchor.read` は作ったスレッド以外では `WrongThread` を返しますが、`read_shared` はランタイムに参加していないホストのスレッド（GCD のワーカー、完了ハンドラー）からも読めます。値は置き換えられません（状態を変えるなら `Mutex`・`Atomic`、tzroutine へ渡すなら `Channel` を値に入れます）。エラーは `Stale`（解放済み・無効なトークン）と `WrongType`（値の型が違う、またはスレッドの `Anchor` のトークン）だけで、共有トークンを `Anchor.read`・`Anchor.update` に渡しても `WrongType` です。所有者 `Anchor.Shared` を drop すると以後の読み取りは `Stale` になり、値は読み取りが残っていなければその場で、残っていれば最後の読み取りの終わりに（その読み取りのスレッドで）drop されます。`Anchor.detach_shared :: own Anchor.Shared<'a> -> i64` は所有者を手放してトークンを返し、値は `Anchor.release_shared :: i64 -> bool` がトークンで解放するまで残ります（所有者が残っているアンカーや解放済みのトークンには `false` を返して何もしません）。共有の `Anchor` が生きている（または値の `Drop` を終えていない）間は、ホストのスレッドが待ちを起こしうるためデッドロックと判定しません（解放し忘れた場合を含むその間は、本当のデッドロックも報告されません）。`read_shared` が待ちを起こしうる値（`Channel`、ロック、関数値、ハンドル、`Drop` を持つ型など）を返すか、捕捉がその種別を含みうるときは、読み取りを終える前に呼んだスレッドをランタイムの参加者として登録します（GB37）。結果の型の規則（`E1013` `anchor_result_retains_borrow`・`anchor_value_retains_borrow`）、`--trap-mode return`・`--freestanding` との組み合わせの拒否は `Anchor` と同じです。
- **`Parallel` の実行（TZ11、TZ12）**: ネイティブのすべてのプログラムで、`Parallel.*` のチャンクは `tsuzuri_tz_parallel` が呼び出し元と `min(チャンク数, P) - 1` 個（呼び出し元が tzroutine でないスレッドなら `min(チャンク数, P)` 個）のワーカー tzroutine に配ります（結果・チャンクの分け方・トラップは変わらない）。`Domain.run` の中と `--trap-mode return` の export の呼び出しの中では、トラップフレームがスレッド単位のものなので、すべてのチャンクを呼び出したスレッドで添字の順に走らせます（[実行バックエンドと失敗](#実行バックエンドと失敗)）。
- **実行**: ランタイムは `src/runtime/tzroutine.c` の M:N のスケジューラーです。P の数は `TSUZURI_MAXPROCS`（1〜256、既定はオンラインの CPU 数）、各 tzroutine のスタックの予約は `TSUZURI_TZROUTINE_STACK_KIB`（64〜1048576、既定 1024）で、下端の 128 KiB がガードです。Windows では OS が予約の中にガードを持ち、スタックの溢れはプロセスを `STATUS_STACK_OVERFLOW`（`0xC00000FD`）で終わらせます。例外の `CONTEXT` が 1 ページを超える x64 の機械（拡張状態に AMX を含む機械）では、この終了コードを保つための保証（`CONTEXT` + 1 ページ。確認した機械では 16 KiB）の分だけ、予約のうち使える部分が減ります。tzroutine を起動するプログラムでは、保守的コールグラフ上で tzroutine またはスコープ境界から到達しうる関数が大きな frame に stack probe を使います（PR36）。
- **プリエンプション（TZ10）**: sysmon は、同じ tzroutine を 10 ms 以上走らせている P にプリエンプションを要求し（`tsuzuri_tz_preempt_pending`）、求められた tzroutine は全体の実行待ちの列の末尾へ回ります（`Routine.yield` と同じ。値・評価順序・所有権は変わらない）。検査（Phase 1、ネイティブのすべてのターゲット）: tzroutine を起動するネイティブのプログラムの生成コードは、保守的コールグラフ上で tzroutine 実行コンテキストから到達しうる関数について、次の位置で求めを読みます（`load atomic monotonic` と分岐。tzroutine から到達しない純粋計算関数には挿入しません。PR36）。(1) 再帰する関数の再帰呼び出しの前、(2) 重い呼び出し（ランタイムの C 関数・C ライブラリ・`extern` 関数・再帰する関数、またはそれらを呼ぶ関数）を含むループの後ろへの分岐の前、(3) 長さが定数でない `@llvm.memcpy.*`・`@llvm.memmove.*`・`@llvm.memset.*` や、それらを推移的に含むか `getelementptr` で求めた位置へ書き込むループを含むランタイム IR 関数（`@tz.*`、ただしソース由来関数と確保関数 `@tz.alloc`・`@tz.calloc`・`@tz.realloc`・`@tz.free*` を除く）の呼び出しの前（同じ基本ブロックに複数ある場合は最初の 1 つの前のみ。GC21）、(4) 重い呼び出しも (3) の呼び出しも含まず `getelementptr` で求めた位置へ書き込むか、それを行うソース関数を呼ぶ最内の自然なループ（反復回数が 64 以下の定数と証明できるものを除く）へ入る分岐の前（GC21）。呼び出しのない読み取り専用ループ、インライン展開で消える関数・クロージャだけを呼ぶループ、確保だけを呼ぶループ（`@tz.realloc` を含む）、および読むだけのランタイム IR 関数（`String.compare`・`String.find` など）には検査を入れません（ベクトル化と S3 の 3 % の取り決めのため。`docs/benchmarks.md`）。信号（Phase 2、macOS と Linux の実行ファイル）: 求めから 10 ms 応じない tzroutine を `SIGURG` で止めます。止めるのは生成コードの専用のセクション（Mach-O の `__TEXT,__tz_text`、ELF の `tz_text`）の中だけで、すべてのレジスタを保存して戻します。このセクションには生成コードに加え、アトミック操作・`fence`・`volatile`・インラインアセンブリ・スレッドローカル記憶域を持たず外部の非確保関数や間接呼び出しを呼ばないループ付きランタイム IR 関数（`String.compare`・`String.find` などの読み取り専用ループ）も含みます（GC21）。Windows、`--emit object`・`shared`・`bitcode`、`--backend fast`、`tsuzuri test`・`bench` のランナーは検査だけです。検査だけのターゲットでは、計算だけのループに加えて、`String.compare`・`String.find` のように読むだけのランタイム IR 関数をくり返すループもプリエンプトされません。tzroutine でないスレッドと `Domain.run` の中はプリエンプトしません。WebAssembly（JSPI）はプリエンプトしません。tzroutine を起動しないプログラムの IR は変わりません。
- **OS を待つ呼び出し（TZ08）**: tzroutine の `extern` 関数の呼び出し（すべて）、`os.c` の OS の呼び出し（`File`・`Dir`・`Process`・`Random`）、標準入出力、`Net.resolve` とソケットを閉じる呼び出し、GPU の装置の呼び出しの間、P は手放せる状態になり、監視スレッド（sysmon。最初の spawn で始まる 1 本）が、同じ呼び出しに 20 µs ほど留まった P を取り上げて別の OS スレッドに渡します（Windows では OS のタイマー分解能が巡回間隔の下限となり、Windows 10 1803 以降では高分解能待機タイマー（2026-11-29、Windows 11 10.0.26300 x64 で約 0.5 ms）、それ以前の環境では既定のタイマー周期が下限となるため、下限未満の短時間呼び出しでは P の回収は発生しません。W34）。戻った tzroutine は P を取り戻すか、空いた P を待ちます（`errno` は保つ）。ソケットの準備の待ちは netpoller（macOS は `kqueue`、Linux は `io_uring`（`io_uring` 非対応環境または `TSUZURI_NETPOLL=epoll` 指定時は `epoll`）、Windows は `IOCP`（`\Device\Afd\Tsuzuri` の `IOCTL_AFD_POLL`。ランタイム各部品を個別翻訳単位でコンパイルする Windows の `tsuzuri test`・`bench` ランナーでは `WSAPoll` にフォールバックし、その間 P は解放されます））で、その tzroutine だけが待ちます。時間切れの意味と、待っているソケットを閉じると待ちが終わることは変わりません。呼び出しの中のコールバックと、ホストが呼び出しの中から呼ぶ `export` 関数は、P を取り戻し、ホストの frame を持つ OS スレッドに固定されて走ります（`main` のトップレベルで呼ばれるコールバックは擬似 G 上で動作するため P の回収・再取得を行いません。`sysmon` に P を回収された後のコールバック入口で空き P が存在しない場合は、待機列 `pwait` の先頭に並び `sysmon` を即時起床させて、10 ms を待たずに実行中の P 1 個へ譲渡を要求します。ただし Windows では協調検査を通らないループの tzroutine は譲渡要求に応答しません。W29）。呼び出しの中の M と netpoller で待つ tzroutine がある間は、デッドロックと判定しません。マーカーは tzroutine を起動するネイティブのプログラムの `extern` の呼び出しと、コールバックと export の入口だけで、ほかのプログラムの IR は変わりません。
- **ターゲット**: native の macOS・Linux・Windows（aarch64・x86-64）と、`--wasm-feature jspi` の wasm32（`wasm`・`object`・`llvm`・`bindings-js`）で動きます。`jspi` のない WebAssembly で tzroutine を起動するプログラムは `E2000`（`option_requires_option`）、wasm64 と `--wasm-feature webgpu` との組み合わせ、WebAssembly のテストランナー（`tsuzuri test --target wasm32`）は `E2000`（`option_conflict`）です。起動しないプログラムの `Channel` と `Routine` の問い合わせ（`count`・`max_procs`・`cpu_count` は 1、`yield` は何もしない）は、既定の WebAssembly で 1 本の実行として動きます。`--wasm-feature threads`・`--freestanding` と、tzroutine を起動するプログラムの `--trap-mode return` も `E2000` です。`--emit llvm`・`header` は拒否しません。tzroutine を使わないプログラムの IR・オブジェクト・実行ファイルは変わりません。
- **WebAssembly（TZ09）**: `--wasm-feature jspi` の wasm32 では、tzroutine は JavaScript の 1 本のスレッドの上で 1 つずつ交代に走ります（M:1。並行で、並列ではなく、待つ点と `Routine.yield` でだけ替わる）。tzroutine が待つと、生成したグルー（`--emit bindings-js --wasm-feature jspi`）が JSPI でその tzroutine の WebAssembly のスタックだけを中断し、次に走れる tzroutine を再開するか、`tsuzuri_tz_entry` で新しく始めます。export の呼び出しは境界の tzroutine で、呼び出しは直列化されます。各 tzroutine の線形メモリのスタックは 64 KiB（モジュールのヒープから、最初に走るときに取り、終わったものを再利用する）で、関数の入口で検査し、溢れはトラップです。モジュールは `tsuzuri_tz` の import（`suspend`・`spawn`・`ready`・`clock`・`timer`）と export（`tsuzuri_tz_entry`・`tsuzuri_tz_fire`）を持ち、tzroutine を起動しないモジュールは持ちません。タイマーはグルーの `setTimeout` で期限に発火し、`Time.sleep` もスケジューラーで待ちます。すべての tzroutine が待ち、タイマーもホストの待ちもないと、export の `Promise` は `RuntimeError("all tzroutines are asleep - deadlock!")` で拒否されます（ほかの失敗は報告の文なしのトラップ）。`--wasm-feature net` のソケットの待ちも、その tzroutine だけを中断します。`Parallel.*` は呼んだ tzroutine の上で逐次、`Routine.max_procs`・`cpu_count` は 1 です。`-O0` の `f128`・`d128` のソフトウェア演算は frame が 60 KiB 近くあり、tzroutine の中ではスタックが足りずにトラップします。

## select

<!-- rule: TSK-020 --> <!-- rule: TSK-021 --> <!-- rule: TSK-022 -->

`select | head [when guard] -> body ...` は、複数の `Channel` の送受信を同時に待ち、先にできる 1 つのアームを実行する式です（TZ04、D-61）。アームの先頭は `recv NAME from CHANNEL`（`NAME` は `_` でもよい）、`send VALUE to CHANNEL`、`default` で、アームは `match` と同じ桁にそろえます。

- **構文**: アームは 1 つ以上、`default` は 0 か 1 つ（2 つ以上は `E0002` の `select_default_repeated`）で位置は自由、`default` に `when` は付けられません。ほかの先頭構文は `E0002`（`select_arm_expected`）、アームは 65,535 個まで、名前で受け取るアームの要素の型は 256 種類まで（どちらも `E1017`、`select_arm_limit`）。
- **型**: `recv` のチャンネルは `Channel<'a>` か `ReceiveOnly<'a>`、`send` のチャンネルは `Channel<'a>` か `SendOnly<'a>` の場所か参照（暗黙の共有の借用。排他参照も共有として借りる。その場で作った値は `E1013` の `borrow_of_temporary`）、送る値は `'a`。`recv x` の `x` は `Maybe<'a>`。`when` は `bool`。すべてのアームの本体の型が同じで、それが式の型です。
- **意味**: アームを上から順に、`when` → チャンネル → 送る値の順に評価し、偽の `when` のアームはチャンネルと値を評価しません。有効なアームのうちすぐにできるものから一様乱数で 1 つを選び、なければ `default`、それもなければ待ちます（有効なアームがなければ永久に待ち、判定の理由は `select (no cases)`）。選ばれなかった送るアームの値は drop され、`recv _` が受け取った値は本体の前に drop されます。閉じたチャンネルへの送るアームが選ばれると `send on closed Channel` でトラップします。
- **所有権**: 送る値は `select` に移り（以後の使用は `E1012`）、`Channel.send` の要素と同じく借用を持てません（`E1013`、`channel_item_holds_borrow`）。`when` のあるアームのチャンネルと値の式は `&&` の右辺と同じく評価されないかもしれない分岐で、アームのチャンネルは待ちが終わるまで借りられたままです（後のアームの式が移すと `E1014`）。本体は `match` のアームと同じく合流します。
- **ローワリング**: 型検査が、アームのチャンネルの操作を 1 つの `TypedExprKind::SelectWait`（アームの番号と、名前のある受け取るアームごとの `Maybe<'a>` の組を返す）にし、本体をその組への `match` にします。生成は `tsuzuri_tz_select`（TZ01）。アームの情報は関数の入口の `alloca` に置きます（65 個以上はヒープで、効果は `alloc`）。アームの式から `break`・`continue`・例外で抜けると、それまでの送る値とヒープの領域を解放します。既定の WebAssembly では、spawn しないプログラムの `select` が `TZR_SINGLE` の 1 本の実行で動き、待つべき `select` はトラップします。

## 非同期計算（Async）

この節は、TZ13 で削除した機能と、その書き換え先の記録です。TZ13 で、標準の `Async` モジュール（型 `Async<'a>`・`Async.Operation`、`Async { ... }`・`async { ... }` のビルダー、`Async.yield`・`sleep`・`now`・`all`・`all_results`・`run`・`block_on`・`start`・`host`）と、`Net` の 12 個の `_async` 関数を言語から削除しました（D-61 の決定 4）。ネイティブの reactor（`src/runtime/async.c`）、ホスト駆動のエグゼキュータの入口（`tsuzuri_async_poll`・`tsuzuri_async_complete`・`tsuzuri_async_post`・`tsuzuri_async_set_epoch`）と `--emit header` のその宣言、JSPI の import のモジュール `tsuzuri_async`（`clock`・`wait`）、生成グルーの `bindings.async`（`complete`・`settled`）もなくなりました。これらを書いたプログラムは `E1040` です。

| 書いたもの | kind | メッセージ | help | 書き換え |
|---|---|---|---|---|
| `Async { … }`・`async { … }` | `removed_async` | `'Async { }' was removed`（`async` は `'async { }' was removed`） | `run the work directly; to wait for I/O while other work runs, spawn tzroutines` | 本体をその場で実行する。I/O を待つ間にほかの仕事を進めるなら、仕事ごとに `tzroutine { … }` を起動する |
| 型 `Async<T>`・`Async.Operation` | `removed_async` | `the type 'Async' was removed`（`the type 'Async.Operation' was removed`） | `return the value directly, or use a Channel to deliver it later` | `T` の値をそのまま返す。後で届く値は `Channel` で受け取る |
| `Async.run`・`Async.block_on` | `removed_async` | `'Async.run' was removed` など | `call the work directly (in a tzroutine, I/O waits without stopping other tzroutines)` | 仕事を直接呼ぶ |
| `Async.all`・`Async.all_results` | `removed_async` | `'Async.all' was removed` など | `spawn a tzroutine per job and wait with WaitGroup, or with ErrGroup for the first error` | 仕事ごとの tzroutine と `WaitGroup`（結果は `Mutex` か `Channel` で集める）。`all_results` は `ErrGroup`（`wait` が返すのは完了の時刻で最初の誤り） |
| `Async.sleep`・`Async.now`・`Async.yield` | `removed_async` | `'Async.sleep' was removed` など | `use Time.sleep, Time.mono, or Routine.yield` | `Time.sleep d`（`d` はナノ秒。`Async.sleep` のミリ秒は `n * Time.millisecond()`）・`Time.mono ()`・`Routine.yield ()`。タイムアウトは `select` と `Time.after` |
| `Async.start`・`Async.host` | `removed_async` | `'Async.start' was removed` など | `the host-driven executor was removed; call exports from host threads (native) or await the export's Promise (WebAssembly with --wasm-feature jspi)` | 後継はない（下記） |
| `Net.connect_async` など 12 関数 | `removed_net_async` | `'Net.connect_async' was removed` など | `call Net.connect (and the others without '_async') in a tzroutine; it waits without stopping other tzroutines` | tzroutine の中で `_async` のない同期版を呼ぶ（[ネットワーク（Net）](#ネットワークnet)） |

- 型の `Async.Step`・`Async.Next` と、ビルダーの操作（`Async.Return`・`ReturnFrom`・`Bind`・`Delay`・`Zero`・`Combine`・`For`）を名前で書いても `E1040`（`removed_async`）です。どれも確かな修正案を持たないので、`tsuzuri fix` は書き換えません。書き換えの例は [言語リファレンスの Async からの移行](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/concurrency/tzroutine.md) にあります。
- `async` と `Async` は予約された名前ではありません。`async { … }` は、`@alias async` を宣言した利用者のビルダーが見えるときはそのビルダーの計算式です（[ビルダーの別名](#ビルダーの別名alias)）。利用者のモジュール `Async`（`Async.tz`、または `Async.tc` のビルダー）と型 `Async` は普通の名前として解決します。`E1040` になるのは、その名前がどの定義にも解決しないときだけです。見えるモジュール `Async` があれば、そこにない `Async.run` や型 `Async.Operation` は、ほかのモジュールと同じ `E1002`・`E1004` です（E18。以前は `E1040` でした）。`std::Async.run` も `E1040` です。
- **ホスト駆動のエグゼキュータには後継がありません**（TZ13 の D2）。tzroutine は境界の中で終わる（D-61 の決定 1）ので、ホストのイベントループに計算を預けて、後から完了を渡す形とは合わないためです。ネイティブのホストは `export` 関数を呼び、その呼び出しは中で起動した tzroutine がすべて終わるまで戻りません（[tzroutine](#tzroutine)）。ホストのイベントループを止めたくないときは、ホストが別のスレッドから `export` を呼びます。WebAssembly では、`--wasm-feature jspi` の export は Promise を返し、ホストはそれを await します。JSPI で待つのは `--wasm-feature net` のソケットの呼び出しで、WebAssembly の tzroutine は今は `E2000` です（[WebAssembly への出力の JSPI](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/compiler/webassembly.md)）。
- **`Async.run` の仮想時刻にも後継がありません**（TZ13 の D3）。時刻に依存する処理を決定的に試すときは、時刻を関数の引数か `Channel` で渡します。
- 出なくなった kind はレジストリに残します: `E1013` の `borrow_across_async_boundary`（`Async` の中断をまたぐ借用）、`E2000` の `net_async_needs_block_on`・`wasm_test_runner_async`。

## 制御構文

Tsuzuri は、F# 風の直感的な条件分岐、ループ反復、およびパターンマッチング構文を備えており、これらがアフィン所有権システム、借用チェッカー、および厳格なトラップ規則とシームレスに統合されています。
各種構文の本体ブロックは、単一の式、明示的な波括弧ブロック `{ ... }`、またはインデントによって区切られた式シーケンスとして記述できます。
なお、通常のループ構文は完全に逐次実行されるものであり、コンパイラがプログラマに無断で暗黙のマルチスレッド並列化や GPU へのオフロードを行うことはありません。

### if / then / else

<!-- rule: CTL-001 --> <!-- rule: CTL-002 --> <!-- rule: CTL-003 --> <!-- rule: EVL-007 -->

```text
if condition then value else other
if first then a elif second then b else c
if enabled then { counter = counter + 1; }
```

条件式は `bool` 型である必要があり、すべての分岐ブロックの評価結果型は完全に一致している必要があります。実行時には選択された分岐の式のみが評価されますが、コンパイル時にはすべての分岐が静的型検査を受けます。
`else` 節を省略した場合、未選択側の結果型は自動的に `()`（`unit`）となるため、選択側の分岐ブロックの評価結果型も必ず `unit` 型である必要があります。
キーワード `elif` と `else if` は完全に等価です。従来の C スタイルの波括弧構文 `if condition { a } else { b }` もそのまま受理されます。
なお、条件式の位置にレコードリテラルを記述する場合は、構文の曖昧性を防ぐため丸括弧で囲んでください。

また、既存の予約語を用いた条件付きパターン束縛 `if let <pattern> = <expr> [when <guard>] then <then_expr> [elif ... | else <else_expr>]`（および波括弧形式 `if let <pattern> = <expr> { ... } else { ... }`）が使用できます。`elif let` や `else if let` は通常の `if <cond>`・`elif <cond>` と自由に連鎖でき、`else` 省略時は `unit`（コンピュテーション式の文の位置ではビルダーの `Zero ()`）となります。評価順序・型検査・所有権移動・借用ビュー束縛・`when` ガード・`const def` での評価・生成 IR は 2 アームの `match <expr> with | <pattern> [when <guard>] -> <then_expr> | _ -> <else_expr>` と完全に同一であり、反駁不可能なパターンを指定した場合は到達不能アーム警告 `W1003` が報告されます。

### for / while

<!-- rule: CTL-004 --> <!-- rule: CTL-005 --> <!-- rule: CTL-006 --> <!-- rule: CTL-007 --> <!-- rule: CTL-008 --> <!-- rule: CTL-009 --> <!-- rule: CTL-011 --> <!-- rule: CTL-012 --> <!-- rule: CTL-032 --> <!-- rule: CTL-038 --> <!-- rule: CTL-039 --> <!-- rule: CTL-041 --> <!-- rule: EVL-013 --> <!-- rule: EVL-014 --> <!-- rule: OWN-015 --> <!-- rule: OWN-022 --> <!-- rule: STD-010 -->

```text
let mut total = 0
for i = 1 to 10 do
    total = total + i as i64
for i = 10 downto 1 do
    total = total - i as i64
for (x, y) in [(1, 2), (3, 4)] do
    total = total + x * y
for n in 10 .. -2 ..= 0 do
    total = total + n
while total < 42 do
    total = total + 1
total
```

`for identifier = start to finish do body` および逆順ループの `downto` 構文は、`start` と `finish` の型の数値範囲を 1 ずつ走査します。
`start` と `finish` は同じ整数型（`i8`〜`i128`、`i8u`〜`i128u` のいずれか）でなければならず、ループ変数もその型です。型は両端とループ本体での使い方から推論され、接尾辞のない整数リテラルだけで決まらない場合は `i32` です（例えば `for i = 0 to xs.length - 1` のループ変数は `i64`）。
両端の型が異なれば `E1003`、整数でない数値型は `E1003`、数値でない型は `E1005` です。
`start` 式および `finish` 式は左から右の順序で 1 回ずつ評価され、範囲の両端（開始値および終了値）が含まれます。走査方向に対してすでに空となっている範囲（例: `5 to 1`）であれば、ループ本体は 1 回も実行されません。
`downto` は 1 ずつ減らすので、符号なし整数型のループ変数でも使えます。
ループ変数 `identifier` は、ループ本体ブロックの内部でのみ有効な不変のローカル変数として束縛されます。終点にその型の最小値（符号なし型の `0` を含む）や最大値が指定されていた場合であっても、
最終要素を正しく処理した後にループは安全に終了し、整数カウンタのオーバーフロー折り返しによって無限ループに陥る事故は発生しません。

`for pattern in source do body` 構文は、配列、連結リスト、`Vec`、文字列、整数範囲、および遅延列 `Seq<'a>`・スタック値反復子 `Iterator<Self, Item>`・チャネル `Channel<'a>`／`ReceiveOnly<'a>` の要素を走査します。
コレクション式 `source` は最初に 1 回だけ評価され、配列やリストはメモリ格納順、`string` は **UTF-16 コード単位（i16u）** 順、
`utf8string` は **UTF-8 バイト（ubyte）** 順に順次走査されます。
これは文字型や Unicode スカラー値の列挙とは異なり、それぞれの型におけるプロパティ `.length` やインデックスアクセスの単位と完全に一致しています。
ユーザー定義の反復は、遅延シーケンス `Seq<'a>` または組み込み型クラス `Iterator<Self, Item>`（ヒープ確保ゼロ・単相化直接呼び出し）によって明示的に定義します（[Seq と明示的な反復](#seq-と明示的な反復)・[値型 Iterator と Iter モジュール（C19）](#値型-iterator-と-iter-モジュールc19)を参照）。

整数範囲の構文は `start ..= finish`（終端を含む）・`start ..< finish`（終端を含まない）、ステップ幅を指定する `start .. step ..= finish`・`start .. step ..< finish`、始端を含まない `start <.. finish`（終端を含む）・`start <..< finish`（両端を含まない。`start` が型の最大値なら 0 回で、`start + 1` を計算しません。`<..`・`<..<` はステップを取りません）、および終端を含む閉区間を表すベアの `..`（`start .. finish`、`start .. step .. finish`）です。最初の `..` はステップの区切り記号で、2 つ目の演算子が終端の扱いを決めます。範囲の後に続く 2 つ目の範囲演算子が `..=`・`..<` なら `E0002`（`a range takes at most one step`）です。半開の範囲は、正のステップなら `v < finish`、負のステップなら `v > finish` の間だけ列挙し、空でなければ「`finish` の 1 つ手前」を終端とする閉区間のループとして生成します（`ForRange.exclusive`。`0 ..< xs.length` は `xs[i]` の境界検査を省けます）。
8-bit から 128-bit までのすべての符号付き・符号なし整数型に対応しており、3 つの構成式はすべて同一の型である必要があります（評価順序は start → step → finish の順で 1 回ずつ行われます）。
ステップ幅 `step` を省略した場合はデフォルトで `1` となります。正のステップ幅では昇順、負のステップ幅では降順で終点を超えない範囲の数値が順次列挙されます。
ステップ幅に `0` を指定した場合は安全に言語トラップが発生します。次の値が整数型の表現範囲を超える場合はそこで正常に列挙を終了し、数値のオーバーフロー折り返しによって再列挙されることはありません。
例えば `125i8 .. 2i8 ..= 127i8` は、`125` と `127` の 2 要素のみを列挙して安全に停止します（`..< 127i8` なら `125` だけ）。配列のスライスは `ref xs[a..<b]`（半開）、`ref xs[a..=b]`・`ref xs[a..b]`・`ref xs[..b]`（閉）、および `<..`・`<..<`・`^k`（`..=`・`..`・`<..`・`<..<` の派生した境界は飽和した `bound_operand` に巻き戻る `+ 1` を足して既存の符号なしの境界検査に渡る）で、`..=`・`..<`・`<..<` は終端を省けません（`E0002`）。
この範囲記法は通常の `for…in` ループ専用の列挙構文であり、変数に格納可能な第一級のシーケンスオブジェクトや浮動小数点数の範囲を生成するものではありません。
なお、カスタムコンピュテーション式の `For` 操作に渡される値は、従来どおりそのビルダー操作が要求する引数型に従います。

<!-- rule: CTL-010 -->
ループ式全体、ならびにループ本体ブロックの評価結果型は一貫して `unit` 型です。`while condition do body` は各反復の開始前に `bool` 型の条件式を評価し、
初回評価が `false` であれば本体は 1 回も実行されません。
また、`if let` と対称な条件付きパターン束縛ループ `while let <pattern> = <expr> [when <guard>] do <body>`（および波括弧形式 `while let <pattern> = <expr> [when <guard>] { <body> }`）が使用できます。
評価順序、型検査、所有権移動、借用ビュー束縛（`ref mut` 共用体の可変ペイロード束縛を含む）、反復終了時および不一致時の `Drop` 解放順序、`break`・`continue`、`const def`・コンピュテーション式（`IO { ... }` の直接ループ下降およびカスタムビルダー展開）・効果解析（`diverge` 効果）、ならびに生成 IR は次のループと完全に同一です。

```text
while true do
    match <expr> with
    | <pattern> [when <guard>] -> <body>
    | _ -> break
```

`<expr>` が所有値を返す場合、パターンまたは `when` ガードが不成立となって脱出する経路でもその一時所有値は確実に解放されてからループを終了します。
ガードを持たない `<pattern>` が反駁不可能である場合（終了枝が到達不能となる場合）、および `<expr>` がループ本体・ガード内で更新も排他借用もされず `break` 脱出もない単純なローカル変数（またはその共有借用）である場合には、意図しない無限ループを防ぐため到達不能警告 `W1003` が報告されます。`Array.write 0 9 v` のように `v` やそのフィールドを `ref mut [T..]` の引数として渡す式と、`ref mut v[a..b]` は、排他借用に数えます。`<guard>` が読むローカル変数をループ本体・ガード内で更新または排他借用する場合も、報告されません。
`break` 式は最も内側の通常ループから即座に脱出し、`continue` 式は直ちに次の反復ステップへと進みます。
整数範囲ループにおける `continue` は、終端判定およびオーバーフロー検査を正しく実行します。ジャンプによってスキップされた後続コードは実行されませんが、
静的型検査および所有権検査は通常どおり厳格に行われます。評価済みの所有ローカル変数、パターンマッチで生成された一時値、およびコレクション構築の途中で生成された中間データは、ジャンプが実行される直前に漏れなく安全に解放されます。順序は、まだ解放していない式の一時値（評価を終えた引数など）を作った逆の順に解放し、次に抜けるスコープの変数を内側から束縛の逆順に解放します（呼び出しが借用した一時値は、正常に終わると呼び出しが戻った直後に作った順に解放されますが、ジャンプは引数の評価中、呼び出しの前に起きるので、その一時値はまだ借用を保持していません。`try` が受け止める例外も同じ順序です）。`for` の走査元の一時的なコレクションはこの一時値に含めません。本体の変数が要素を借用できるため、`return` や例外で抜けるときも本体の変数の後に解放します。
`break` および `continue` はともに `unit` 型として型付けされるため、例えば `if condition then break else 1` のような型の不一致はコンパイルエラー `E1003` となります（値を持った脱出やラベル付きループ脱出構文はサポートされていません）。
ループの外側で記述された場合、無名関数ラムダ・tzroutine の本体・ビルダーで組み立てるコンピュテーション式の境界を跨いで脱出しようとした場合、ビルダー自身の `For`／`While` を越えて脱出しようとした場合、および `finally` 節を持つ `try` 式の外部へ直接抜け出そうとした場合は、不正な脱出として `E1023` エラーとなります。
一方、戻り値型にビルダーがなく `let!`・`do!` をその場で順次実行する直接形式の本体（`def main :: unit -> i32`、`unit` を返す関数、`tzroutine { }` の本体、式で終わる直接実行のトップレベルコードなど）は境界ではなく、その内部の `while`・`for` ループに対しては同じ本体内の `break`・`continue` をそのまま記述できます。
なお、コンピュテーション式の通常式ブロックの内部で完結する通常のループ（例: `Maybe { let value = { while true do break; 42 }; return value }`）は安全に使用可能です。

### 早期リターン（`return`）

通常の関数本体および無名関数ラムダ本体（ならびに `tzroutine { }` 本体・`test`・`bench`・`const def`）では、例外送出やスタック巻き戻し（D-10 で非採用）を用いずに、最も内側の包含関数から確定的にスコープを破棄して即座に値を返却する語彙的早期リターン `return <expr>`（`unit` 返却時はオペランド省略の単独 `return` も可）を記述できます。

- **型規則**: `return <expr>` のオペランド `<expr>`（単独 `return` では `()`）は包含関数の戻り値型と単一化されます（無名関数ラムダの戻り値型が未注釈の場合は推論制約として統合されます）。`return` の直後で改行した場合、通常の本体では常にオペランド省略の単独 `return` になります。`do!`・`let!` などを含む本体および `Builder { ... }` 内では、次の行の先頭トークンが `return` の行の先頭より深い列にあるときだけオペランドとして読み、同じか浅い列なら単独 `return` になります。一方、`return` 式自身の型は発散型（ボトム）として任意の期待型と単一化されるため（未制約時は `unit` に既定化）、`if cond then return -1 else "ok"` や `match opt with | Some v -> v | None -> return -1`、ならびに `else` を省略した `if cond then return -1` をそのまま記述できます。
- **評価順序と確定的解放（`Drop`）**: `<expr>` を先行評価したのち、評価途中の未解放一時値を生成の逆順に解放し、続いて現在の関数フレーム内の全活性スコープ（内側のブロック・`match` 節・ループ本体・`for` の走査元の一時的なコレクションから外側のローカル変数、最後に関数仮引数）の未移動所有値およびユーザー定義 `Drop` を宣言の逆順（LIFO）に 1 回だけ解放してから関数を終了します。戻り値として移動返却される所有値自身は解放されません。
- **コンピュテーション式・スコープ境界・契約・末尾呼び出しとの統合**:
  - 明示的コンピュテーション式 `Builder { ... }`（`IO { ... }`・`Maybe { ... }`・`Result { ... }`・カスタム `.tc`）および `let!`・`do!`・`return!`・`yield` 等を含むビルダー合成の暗黙コンピュテーション式の文の位置では、`return`・`return!` は従来どおりビルダー操作（`B.Return`・`B.ReturnFrom`）として解釈されます。コンピュテーション式の内部で定義した無名関数ラムダ `\x -> ...` の本体内にある `return` はそのラムダ自身からの早期リターンとなります。一方、ラムダを介さずにコンピュテーション式境界や `finally` 節を持つ `try` 式を跨ぐ `return`、ならびに関数外（トップレベル式・`const` 初期化子・`@requires`／`@ensures`／`@old` 条件式内）の `return` は `E1023` で拒否されます（コンピュテーション式外の `return!` は `E0002`）。
  - `@ensures` 契約を持つ関数では、早期リターンも出口の合流ブロックを経由してすべての `@ensures` 事後条件検査を実行します。
  - 明示的な `return f x` は `f x` の評価後に呼び出し元の活性スコープを解放するため通常の関数呼び出しとなり、構文上の末尾位置にある `return` なしの呼び出しのみが自己末尾再帰ループ化および保証された末尾呼び出し（`musttail`）の対象となります（別分岐に早期 `return` が存在しても末尾分岐の最適化は維持されます）。
  - 効果解析では、`return` 構文自体は `alloc`・`copy`・`trap`・`diverge` のいずれの効果も追加しません。また、同一ブロック内で確実に早期リターンする式の直後に到達不能な後続文がある場合は警告 `W1003` が報告されます。
`for` 構文のパターン分解において網羅性の静的検査は行われず、コレクション内にパターンと一致しない要素が存在した場合は実行時に安全にトラップします（要素を暗黙にスキップすることはありません）。

反復走査の実行のためだけにコレクション全体がコピーされることはありません。ループの実行中は列挙元のコレクションが共有借用され、
ループの途中でコレクション自身を上書き置換したり、move したり、排他借用したりする操作は借用チェッカーによって厳格に禁止されます。一時的なコレクション式を走査元に指定した場合は、ループ終了までメモリが保持された後に安全に解放されます。
各反復で取り出される要素変数は読み取り専用であり、非 Copy な要素をコレクションから勝手に move することはできません（例えば `for text in strings do ... text.length ...` や `ref text` による参照取得は安全に行えます）。
タプルや union などをパターン分解して得られた非 Copy 要素も、借用参照を含まない限り、ループ節の内部でのみ有効な読み取り専用ビューとして安全に束縛されます。
Copy 型の要素を値として渡す場合は、通常のコピー規則に従って値が複製されます。
文字列のコード単位（`i16u`）は文字列の中の場所ではなく反復ごとの値なので、`ref unit` はその反復の中でだけ使えます。外側の `ref` 変数へ代入する、関数の戻り値にするなど、反復のあとまで持ち越すと `E1013` です（`utf16` と `compact` で同じです。配列の要素は配列の中の場所なので、配列が生きているあいだは持ち越せます）。
ループ本体の内部で新しく生成された所有値はイテレーションごとに安全に解放され、その値への借用参照をループの外側へ持ち出すことは禁止されます。
条件式、ループ本体、および次回の反復処理を総合して move と借用が検証されるため、外側のスコープで宣言された所有変数を
ループ内で一度 move したまま次回の反復で再利用しようとするコードもコンパイルエラーとなります（次回の反復までに新しい値を再代入していれば問題ありません）。

### match と分解

<!-- rule: CTL-013 --> <!-- rule: CTL-014 --> <!-- rule: CTL-015 --> <!-- rule: CTL-016 --> <!-- rule: CTL-017 --> <!-- rule: CTL-018 --> <!-- rule: CTL-019 --> <!-- rule: CTL-020 --> <!-- rule: CTL-021 --> <!-- rule: EVL-008 -->

```text
match value with
| 0 | 1 -> 10
| number when number > 100 -> number - 100
| otherwise -> 42
```

マッチ対象の式、インデックス参照、または参照先ポインタの計算は厳密に 1 回だけ先行評価され、上から下へと記述順に走査されて最初に合致した節が実行されます。
ガード節 `when` は、パターンの照合が成立した後にのみ 1 回だけ評価される `bool` 型の条件式です。すべてのマッチ節の戻り値式は完全に同一の型に揃える必要があります。
明示的な `match` 式および後述の関数ガードにおいては、入力され得るすべての値がいずれかの節によって確実に捕捉されるかどうかがコンパイル時に厳密に検証（網羅性検査）されます。
網羅されていない値のパターンが存在する場合はコンパイルエラー `E1021` となり、`missing: Rect _` や `missing: (false, false)` のように不足している具体的なケース例が診断メッセージとして親切に提示されます。
提示されるケース名は、無修飾で一意に解決できない場合は `Module.Case` のように名前空間修飾されて表示されます。
なお、`when` ガードが付与された節は条件次第で不成立（`false`）となり得るため網羅性のカウントには含まれず、ガードを持たない無条件の節を別途用意して残りのケースを回収する必要があります。

網羅性チェッカーは、`bool`、`unit`、共用体（union）の各バリアント、匿名共用体の各要素の型テスト（足りなければ `missing: :? bool`）、ならびにリストの空リスト `[||]` と先頭・末尾パターン `head :: tail` のすべての組み合わせを厳密に列挙し、
タプルやレコードについては各構成要素・フィールドの直積の組み合わせとして網羅性を検証します。また、配列および共有スライスのパターンに残りパターン（`..` または `..rest`）が含まれる場合は、固定長パターン（長さ `== k`）と最小長パターン（長さ `>= prefix + suffix`）の分割空間を厳密に検証するため、`[]`（または `""B`）と `[head, ..tail]` の組み合わせは完全網羅と判定されます（一方、単一束縛の `let [x, ..xs] = arr` は長さ 0 の `[]` が不足するため `E1021` となります）。
一方、整数、浮動小数点数、decimal、文字列・バイト列の定数リテラル、および残りパターンを含まない固定長配列パターンのみの列挙については、たとえ有限個の値をすべて書き並べたとしても型全体を網羅したとはみなされず、
ワイルドカード `_` や変数（または `[..]`）によるフォールバック節が必須となります（例えば `i8` 型に対して 256 通りの数値をすべて列挙した場合であっても `E1021` エラーとなります）。
前方に記述されたガードなしの節によって後続の節が完全に覆い隠されてしまう（絶対に到達しない）場合は、到達不能コードとしてコンパイラ警告 `W1003` が発行されますが、コンパイル自体は成功します。
なお、OR パターン（`|`）の一部の側のみが到達不能である場合には警告は出されません。
定数パターンの重複判定は実行時の等価比較と同一のルールで行われ、例えば `0.0` と `-0.0`、あるいは `1.0d64` と `1.00d64` は同一の値として扱われます。

網羅性を検査しない束縛の不一致、ガードの失敗、長さやリテラルの照合の失敗は、実行時に安全にトラップします。共用体の全ケースを並べた `match` には、既定（`TSUZURI_TAG_FACTS=proven`）ではトラップのコードを出力しません。共用体のタグはコンパイラが出力したコードだけが書くので、ホストが ABI の約束に反してメモリを書き換えた場合の動作は未定義です。`audit` は、タグを読むたびに範囲を検査します。
不変の `let <pattern> [: Type] = <expr>` でもタプル・レコード・単一ケース union などの反駁不可能なパターン分解を書くことができ、反駁可能なパターン（`let Some x = ...` など）は `E1021`（`refutable_binding_pattern`）として拒否されます（`let mut` は単一識別子のみ）。
一方、ブロック内部（関数本体・無名関数ラムダ本体・ループ本体・分岐本体・波括弧ブロック・コンピュテーション式の通常 `let` 文）では、反駁可能なパターン不一致時に現在のスコープから確定的に脱出し、一致した束縛変数をネストなしで外側のフラットな後続スコープへ導入する発散ガード束縛 `let <pattern> [: Type] = <expr> else <diverging_expr>`（B15、予約語追加・暗黙型変換なし）を記述できます。
`<diverging_expr>` の全実行経路は必ず発散（包含関数からの語彙的早期 `return`、包含ループの `break`／`continue`、または `unreachable ()` や制約なし多相ボトム戻り値関数呼び出し）しなければならず、通常の値へフォールスルー可能な場合は `E1003` で拒否されます（`let mut`・`let rec`・`use`・`let!`・`where` およびモジュールトップレベルでの `let ... else` は `E0002`）。
評価順序・所有権移動・共有借用ビュー・`ref mut` 共用体ペイロード束縛（A42）・`const def` 定数評価・未束縛部分および先行ローカル変数の逆順 `Drop` 解放順序・生成 IR は、後続文全体を `<rest>` とした 2 アームの `match <expr> with | <pattern> -> <rest> | _ -> <diverging_expr>` と完全に同一であり、`<pattern>` が反駁不可能（例: `let (a, b) = pair else return 0`）である場合は到達不能アーム警告 `W1003` が報告されます。
また、`for...in` ループの分解パターン、ラムダ式（および `fn`）の引数パターン、コンピュテーション式の `let!`・`and!`・`for` の分解パターンも同様に網羅性が静的に検査され、反駁可能なパターン（ラムダ引数の `when` ガードを含む）は `E1021`（`refutable_binding_pattern`）で拒否されます。
このマッチ不一致によるトラップは言語トラップ（パニック）であり、`try` 式によってキャッチできる例外ではありません（`try` がキャッチ可能なのは、後述の [検査付き算術と例外](#検査付き算術と例外) で発生する `OverflowException` に限定されます）。

| パターン構文 | 記法例およびマッチセマンティクス |
|---|---|
| 定数リテラル | `42`、`-1i8`、`0.5f128`、`"text"`、`"OK"B`、`true`、`()`。対象の型で比較され、NaN や符号付きゼロも通常の等価比較規則に従う。バイト列リテラル `"..."B`（`[ubyte]`）は `[ubyte]` およびスライスに対して長さ一致＋全バイト一致で照合され、式位置でも静的バイト定数から一括初期化（共有借用文脈ではヒープ確保ゼロ）される |
| 変数／ワイルドカード | 変数名 `x` は対象の値を束縛。`_` または `otherwise` は値を束縛せず任意の値に無条件一致 |
| タプルパターン | `(x, 0)`。値は `(a, b)`、型は `T * U`。ネスト構造、多相型、所有値パターンを自由に使用可能 |
| レコードパターン | `Point { x: a }`、`Point { x, y }`、または `{ x, y = 0 }`。一部の注目フィールドのみを指定して部分マッチ可能。フィールド名と同名変数へ束縛する省略記法（Field Punning、C15）も使用可能 |
| 共用体（union）case | `None`、`Some x`、`Rect (w, h)`、`Shapes.Circle r`。内部タグを比較し、ペイロードを内部パターンへ渡す |
| 型テスト | `:? i64`、`:? string as s`、`Some (:? string as s)`。[匿名共用体](#匿名共用体)の値が要素 `T` のケースかをタグで比較し、`as` の名前に要素の値を束縛する。`:?` は空白なしで、型は `type_product`（関数型と匿名共用体は括弧で囲む）。`T` が匿名共用体 `(A \| B)` なら、その要素のどれかのケースかを比較し、`as` の名前を `(A \| B)` の値に束縛する（絞り込み） |
| 配列・スライスパターン | `[x; y]` または `[x, y]`（要素数が厳密に一致する配列／スライス）、および高々 1 個の残りパターンを含む `[head, ..rest]`・`[..init, last]`・`[head, ..mid, last]`・`[..]`（長さ `>= prefix + suffix` に一致し、`..ident` はヒープ確保ゼロの共有スライス `ref ['a]` として検査対象から共有借用される。複数個の `..` は `E0002`） |
| リストパターン | `[|x; y|]`、空リスト `[||]`、先頭分割 `head :: tail`。配列とリストの括弧記号規則を厳密に維持 |
| OR／AND パターン | `p1 | p2` は左辺のマッチを優先、`p1 & p2` は左から右へと両方のパターンを連続検査 |
| 全体別名束縛 | `pattern as name`（パターンに合致した値全体を同時に変数 `name` に束縛） |
| 型注釈付きパターン | `(pattern: Type)`。匿名共用体の型は `(x: (i64 \| string))` と括弧で囲む |

OR パターン（`|`）を記述する場合、各分岐側は完全に同一の変数名および型を束縛する必要があります。同一パターン内で同一の束縛変数名が重複することは文法エラーとなります。
OR パターンの左側が一致した後に付与された `when` ガードが `false` となった場合、制御は直ちに次の**マッチ節**へと移行し、同一 OR パターン内の右側のパターンでガードを再試行することはありません。単なる変数パターンは参照型の値であってもそのまま参照型として束縛し、レコード、コレクション、定数などの構造パターンは共有参照ポインタを透過的に辿って内部を照合できます。
パターン分解によって得られた値の所有権規則は、通常の構造体フィールドアクセスやインデックスアクセスとまったく同一です。
レコードやタプルから特定のフィールドのみを部分的に move することは可能ですが、借用参照の先にある値や、配列・リストの要素から非 Copy な値を勝手に move することは禁止されています。
また、`as` パターンを用いて値全体と内部の構成要素を同時に非 Copy な所有値として二重消費することもできません。
借用参照の先、コレクションの要素内、あるいはリストの `tail` の位置に存在する非 Copy な値（借用参照を含まないもの。`Owned.Function` は借用を持たない値として扱います）は、マッチ節内でのみ有効な読み取り専用ビューとして安全に束縛できます。
ただし、所有するリストのローカル変数全体または一時値（参照の先・フィールド・要素・利用者定義 `Drop` 型の内側ではないもの）に対する単一選択肢の腕 `p1 :: … :: pk :: t` または `[|p1, …, pk|]`（要素内に `Borrow`・`Slice`・`ListTail`・`Index`・利用者定義 `Drop` 型の分解を含まないもの）において、腕の本体が非 Copy な要素または `tail` の束縛を 1 つでも move する場合は、その腕は「消費する腕」になります。
消費する腕では、要素と `tail` の束縛はすべて（`when` ガード成功後に）所有値となり、先頭の要素から順に move したうえで最後に `t` が残りのリストを複製せずに引き継ぎます（束縛しなかった先頭の要素は引き継ぎ時に先頭から順に解放されます）。`match` の後、および消費する腕の本体内で元のリストを読むと `E1012` になります。`when` ガードの中と、束縛を読むだけの非消費の腕では、従来どおり読み取り専用ビューのままです。
要素の型が非 Copy で、借用を持ちうる（関数値を含む。`Owned.Function` を除く）ときは、ビューにも消費する腕にもならず、要素と `tail` の名前への束縛は `E1012` になります（`List.tail` と添字アクセスを使って処理します）。
この節の内部において、フィールドの読み出しや `ref` による共有借用は自由に行えますが、move、可変借用、および節の外部へ借用参照を返却する操作は拒否されます。
マッチ節から派生した借用参照が存在する限り、元のメモリ領域全体が共有借用状態として維持されます。なお、OR パターンのいずれかの側がビュー束縛となる場合は、両側ともにビュー束縛へと揃えられます。
Copy 型の変数をパターン束縛する場合は、後から元の領域が変更された場合でも独立した値を保てるよう、パターン成立時に安全に値が複製されます。
リストの `tail` を所有値として取得する場合、対象のリストがその `match` の後に使われない（腕の本体でも `match` の後でも再代入前に読まれない）単一選択肢の腕で、`tail` が読み取り専用ビューにならないときは、残りのリストを複製せずに先頭の要素だけを外して引き継ぎます（$O(k)$、ヒープ確保なし。`List.tail` と同じ操作）。対象のリストが後から読まれる場合、借用されている場合、OR パターンの場合、または `as` で全体を束縛している場合は、従来どおり残りの要素が独立した新しいリスト（1 つの chunk）にディープコピーされます（読み取り専用の `tail` は複製しないビューのままです）。

ガード条件式 `when` の評価中において、束縛された変数は検査対象に対する一時的な読み取り専用ビューとして機能します。
ガードが不成立となった際に元の値が破壊されて失われないようにするため、ガード式の中での非 Copy 値の消費や対象データの変更は禁止されており、ガード条件が真（`true`）となってマッチが確定した後に初めて、所有権を持つ正規のパターン変数へと安全に移動されます（前述の読み取り専用ビュー束縛は、ガード成立後も読み取り専用のまま維持されます）。
Copy 型の値の複製コストや借用参照の生存期間は、通常コードと同様に厳密に検査されます。

#### `ref mut` 共用体の可変ペイロード束縛（A42）

`match`（および `if let`／`elif let`、`while let`、`let ... else`、関数ガード）の検査対象が名前付き共用体への排他参照 `ref mut U`（`match ref mut u with ...` を含む）である場合、case パターン内の変数束縛（入れ子のタプル・レコード・名前付き共用体の分解および OR パターンを含む）はコピーを伴わず、一致した case のペイロード領域（再帰的共用体ではヒープボックス内のペイロード領域）を直接指す排他参照 `ref mut Payload` として束縛されます。

- **互いに素な複数束縛**: `| Lazy (st, params) -> ...` や `| Node (l, v, r) -> ...` のように 1 つの case 内でタプルやレコードの異なる成分・フィールドを分解した場合、各変数は互いに素な排他借用として同時に生存できます。
- **元共用体の保護（`E1014`）**: ペイロードへの `ref mut` 束縛が生存している間、元の共用体に対する読み取り・書き込み・タグの上書き（`deref u = OtherCase`）・再借用・move、および同一領域と重なる `as` 束縛はすべて `E1014` で拒否されます。一方、ペイロード束縛を持たない腕（例: `| None -> u = Some 1`）や、ペイロード束縛の最終使用後には元の共用体を安全に更新できます。
- **ガード式（`when`）の制限**: `when` ガードの中ではペイロード束縛は共有参照 `ref Payload` としてのみ参照でき、ガード内でのペイロード書き換えや元共用体のタグ変更は `E1014` で拒否されます。
- **A31 の借用格納追跡（`E1013`）**: ペイロードの `ref mut` 経由で行った書き込み（`Array.write` や `deref p = ...` など）は元の共用体の所有者に結び付けられ、局所借用を外部や長寿命な共用体へ格納する操作および自己参照の格納は `E1013` で拒否されます。
- **対象外・`Drop` 境界**: 配列・リストの要素パターン（`[a, b]`、`h :: t`）および匿名共用体の型テスト（`:? T as x`）は `ref mut` 束縛を行いません。`Drop` を実装する共用体であっても `Drop.drop` の外では `ref mut` 経由のペイロード更新が許可されます（所有値からの部分 move は従来どおり `E1012`）。`Drop.drop` の内部では、レシーバ `self` に対する `match self with ...` は読み取り専用のまま維持され、明示的な `ref mut (deref self)` 等の排他借用は `E1012` で拒否されます。

なお、同一行に現れる縦線 `|` はマッチ節または OR パターンの区切り文字として認識されます。ガード式や戻り値式の中でビットごとの論理和演算子を使用したい場合は、曖昧性を避けるため `(a | b)` や `{ a | b }` のように明示的に括弧で囲んでください。

### 関数ガード

```text
def choose :: i64 -> i64 -> i64 = \left right ->
    | left > right -> left
    | otherwise -> right

def describe :: i64 -> string = \number ->
    | 0 -> "zero"
    | value when value < 0 -> "negative"
    | otherwise -> "positive"
```

無名ラムダ式の矢印記号 `->` の直後にマッチ節を直接並べることで、簡潔な関数ガードを記述できます。従来の `fn name 引数` の形式において等号 `=` を置かずに直接マッチ節を並べる記法も等価に受理されます。
Haskell スタイルの純粋な `bool` 条件式によるガードと、
`pattern [when condition] -> result` によるパターンマッチングの双方をシームレスに記述可能です。
各節はまずパターンとして解析され、`->` または `when` で終わる有効なパターン（ただし `s.ready` のように小文字始まりの識別子で終わる修飾名だけのアームや、大文字始まりの名前の引数でない `(is_big n)` のように式としてしか読めない丸括弧のアームを除く）はパターン節になります（GC27）。それ以外のアームは `bool` 条件式として解析されます。なお、大文字始まりの名前に引数を付けた節（`Flag (k > 3)` など）は常にパターン節として扱われます。名前だけのアーム（`| ready ->`）は変数束縛のパターンとして常に成立するため、`bool` 型の変数を条件にしたい場合は `| _ when ready ->` と記述してください。
パターン節は、直前のラムダ式の引数が 1 つであればその引数値、複数の引数を取るカリー化関数であればそれらの引数のタプルに対する通常の `match` 式と同一に機能します。
例えば `\left -> \right ->` の直後に記述されたパターン節は第 2 引数 `right` に対してパターンマッチを行い、`bool` 条件式の内部からは `left` と `right` の双方の引数を自由に参照できます。
複数引数の非 Copy 値をタプルとして分解して受け取る際は、消費された元の引数変数ではなく、パターンによって束縛された新しい変数名を使用してください。
なお、`bool` 条件式のみで構成された節では余分な引数タプルの生成は行われず、元の引数変数がそのまま維持されます。
`otherwise` は無条件で成立するデフォルト節を表現します。各節、ガード、所有権、および網羅性の検証規則は通常の `match` 式と完全に同一です。
`bool` 条件のみの節はガード付き節と同様に網羅性のカウントには含まれないため、パターンの網羅性を満たすためには末尾に `otherwise` などの無条件節を配置することが必須となります（網羅性不足のコンパイルエラー `E1021` は、最初の節の縦線 `|` の位置に正確に報告されます）。

関数ガードの各節で共通して使用するローカル計算値は、省略可能な後置 `where` 節によって宣言できます。

```text
def judgeScore :: i32 -> i32 -> string = \left -> \right ->
    | diff > 10 -> "圧勝"
    | diff > 5 -> "接戦"
    | otherwise -> "互角"
    where
        diff = Int.abs (left - right)
```

`where` キーワードは縦線 `|` と同一のインデントレベルの独立した行に配置し、その下行に 1 つ以上の `名前 [: 型] = 初期化式` を、より深い同一のインデントで整列して並べます。
宣言に `let` キーワードを付与する必要はありません。初期化式は、そのラムダ関数の本体ブロックに入ったタイミングで、最初のガード条件の判定よりも前に、ソースコードの記述順序に従って 1 回ずつ正格評価されます。
遅延評価や相互再帰ではなく、使用されなかった束縛値であっても必ず評価されます。引数変数、外側のスコープの値、および自身より前方に記述された `where` 束縛変数を自由に参照できますが、後方に宣言された束縛やマッチ節内部のパターン変数を参照することはできません。
宣言されたすべての束縛変数は、そのガードブロック内のすべての条件式および結果式から参照可能であり、その有効スコープはこの関数ガード本体ブロックの内部に厳格に限定されます。型推論、所有権の移動、借用検査、および生存期間の規則は、通常のローカル `let` 束縛と完全に同一です。
なお、整数の絶対値を計算する際は `Int.abs` を明示的に呼び出してください（無修飾の `abs` は従来どおり `f64` 浮動小数点型専用です）。

### パターンマッチ短縮ラムダ（`\match`）

既存の `\` と予約語 `match` を結合した **`\match | p1 -> e1 | p2 -> e2`** により、仮引数名と `match ... with` を省略した 1 引数の無名ケース関数を記述できます（新たな予約語は追加されません）。単一行パイプライン形式およびインデントされた複数行形式の双方に対応します。

```text
// 単一行パイプライン形式
items |> Array.map (\match | Maybe.Some x -> x | Maybe.None -> 0)

// 複数行形式
Request.new cmd (\match
    | Resp.SimpleString "OK"B -> Result.Ok ()
    | Resp.ErrorReply err -> Result.Error (ServerError err)
    | actual -> Result.Error (Unexpected actual))
```

意味論・型推論・呼び出し規約推論（期待される関数型が `[Read]`／`ref T -> U` か `own T -> U` かに応じた借用・所有権規則）・網羅性検査（`E1021`）・到達不能アーム警告（`W1003`）・`when` ガード・生成 LLVM IR は、ユーザーコードから参照できない一意の合成仮引数を用いた `\<fresh> -> match <fresh> with | ...` と完全に同一です。アームが 0 個の場合は通常の `match` 式と同様に構文エラー `E0002` となります。`tsuzuri fmt` は `\match` 表記を保持し、単一行および複数行アームを通常の `match` 式と同じ整列規則で整形します。

### アクティブパターン

```text
def (|Even|_|) :: i64 -> bool = \n -> n % 2 == 0

def (|Length|) :: ref string -> i64 = \text -> text.length

match "hello" with
| Length 5 -> 42
| _ -> 0
```

単一ケースの全域アクティブパターン（Total Active Pattern）`(|Name|)` は、変換結果を後続のパターンへとそのまま引き渡し、
部分アクティブパターン（Partial Active Pattern）`(|Name|_|)` は `bool` または `Maybe<T>` 型を返却します。`bool` 形式はペイロードを持たず、`Maybe` 形式は `Some` の内部ペイロードを後続のパターンへと引き渡します。
返却値が `None` であった場合は、マッチ不成立として直ちに次のマッチ節へと進みます（なお `Maybe<unit>` 型を返す認識関数に限り、後続のペイロードパターンを省略できます）。
アクティブパターンのケース名は大文字始まりの識別子である必要があります。名前の探索優先順位は、自モジュール内、可視なインポート元ユーザーモジュールで一意に確定する名前、標準ライブラリの順序で解決されます。
複数の候補が存在して曖昧な場合はコンパイルエラー `E1004` となり、`Module.Name` による明示的な名前空間修飾が要求されます（なお標準ライブラリ内のアクティブパターンがユーザーモジュールを勝手に逆探索することはありません）。
アクティブパターンには追加の引数を渡すことも可能であり、対象値よりも前に評価されて引き渡されます。例えば `(|Divisible|_|) :: i64 -> i64 -> bool` は、マッチ節の中で `Divisible (divisor + 1)` のように使用できます。全域パターンの場合は、追加引数リストの直後に結果に対するパターンを配置します（結果が `unit` 型の場合に限り結果パターンを省略可能です）。
大文字で始まる名前の直後に書いた `( … )`・`[ … ]`・`[| … |]`・`Name { … }` は、その名前が共用体（union）のケースまたは認識関数の結果（ペイロード）の位置であればパターンとして、引数を取る認識関数の追加引数の位置であれば式として解釈されます（GA80）。例えば `Some (Full -1)` や `Some [1, b]` はパターン、`Divisible (MAX - 1)` や `InSet [12, 13]` や `By Cfg { divisor: 4 }` は式です。式として読む範囲は対応する閉じ括弧までで、後ろの `|`・`&`・`as`・`when` は引き続きパターンの一部として解釈されます。

アクティブパターンは通常の静的型付けされた関数呼び出しとしてコンパイルされ、特別な動的ディスパッチのオーバーヘッドは発生しません。
他のパターンマッチと同様に左から右への評価順序および短絡評価のセマンティクスに従い、途中で失敗した認識関数やガード式の中で生成された一時的な所有値も漏れなく安全に解放されます。
非 Copy な入力引数を勝手に消費（move）してから次のマッチ節を試行することはできないため、上記サンプルの `ref string` のように共有借用参照を入力として受け取るように設計します。
網羅性検査において、部分アクティブパターン（`|_|`）は常に不成立となり得る節として扱われるため、単独で網羅性を満たすことはできません。
全域アクティブパターンは、結果に対して指定されたパターン自身が単独で網羅的である場合（例: `Length _` や `Length n` など）に限り、対象型の任意の値に合致するものとして扱われます。
`Parity true` と `Parity false` のように結果パターンを複数の節に分散して記述した場合は、それらを合わせても網羅的とはみなされません。
不足ケースの診断例は、アクティブパターンの名前ではなく、マッチ対象の具象型の値として表示されます。
アクティブパターンは再利用可能な通常の関数であり、ラムダ式の引数パターンや `for` ループの走査パターンの中でも自由に使用できます。
複数ケースを持つ全域アクティブパターンは、`def (|First|Second|) :: 入力型 -> 'T = ラムダ式` の構文で宣言します。
ここで型注釈の `'T` は認識関数専用の暗黙の直和型（内部 union）を表す特殊なマーカー型変数であり、入力型やトレイト制約に使用する一般的な型変数とは区別されます（明示的な union を手動定義して返す旧構文や、宣言と実装を分離する冗長な記法は廃止されました）。
各ケースは宣言順に従ってタグ値が割り振られ、認識関数の実装本体ブロックの内部でのみ `First` や `Second` といった結果生成用の構築子名が束縛されます（外部へは認識パターンのみが公開され、内部の union 型名自体をソースコード上で直接参照することはできません）。
本体コード内で `Case value` またはパイプライン `value |> Case` として直接適用されたケースはペイロードを持つものとして扱われ、その型は通常の Hindley-Milner 型推論によって決定論的に確定します（高階関数への引数渡しなどの間接適用からはペイロードの有無を推論しません）。
ケースごとに異なる型のペイロードを持たせることが可能であり、入力型に含まれるジェネリックな型変数をペイロード型に含めることも可能です。型が確定しない場合は明示的な型注釈が要求され、型の整合性、所有権の移動、および借用検査が厳格に行われます。
本体の型検査はエラーから回復して続け、式の検査で見つかる本体の型のエラー（`E1040` の以前の名前を含む）を 1 回の解析ですべて報告します（G44）。式の検査の後で確かめるもの（書式指定の型など）と所有権・借用の検査は、ほかのエラーがなくなってから行います。
シグネチャが使えない（宣言にエラーがある）認識関数を使う節では、どの種類の認識関数でも、ペイロードのパターンが束縛する名前をエラー型の値として束縛するので、その名前の未定義の値（`E1002`）の連鎖は出ません（G45）。節のほかの誤り（束縛していない名前など）はそのまま報告します。どの引数がペイロードかは、宣言の引数の数（入力と追加の引数）と、部分パターンの宣言した結果が `bool`（別名を含む）かで決め、ペイロードの前の値の引数は束縛しません。
各ケースは、対応するペイロードをマッチ節の後続パターンへと安全に引き渡します（ペイロードを持たないケースに対して後続パターンを指定することはできません。また、アクティブパターンのケース名が既存の型名やバリアント名と衝突した場合は `E1001` エラーとなります）。
なお、複数ケースと部分パターンを組み合わせた `(|First|Second|_|)` のような宣言は現在未対応です。
アクティブパターン関数は節の評価ごとに毎回正格に再評価されるため、複数ケースをすべて網羅して列挙している場合であっても、現状はフォールバック用の `_` 節を末尾に用意する必要があります。
追加引数の評価に伴う副作用が存在する場合であっても、マッチ不成立時は安全に次の節へと進み、認識結果がプログラマに無断でキャッシュされることはありません。

```text
def (|Parsed|_|) :: ref string -> Maybe<i64> = \text -> Parse.parse text
match "42" with | Parsed value -> value | _ -> 0
```

なお、C# や Java のような `null` 参照、および .NET に見られるような実行時型テスト（`is` / `as` 型キャスト）は言語仕様として存在しません。匿名共用体の `:?` は静的に決まったタグの照合で、実行時の型情報は使いません。

### 検査付き算術と例外

<!-- rule: CTL-023 --> <!-- rule: CTL-024 --> <!-- rule: CTL-025 --> <!-- rule: CTL-026 --> <!-- rule: EVL-019 --> <!-- rule: NUM-029 --> <!-- rule: STD-006 -->

```text
def safe_add :: i32 -> i32 -> Result<i32, 'E> = \x y ->
    try
        @checked x + y
    with
    | e is OverflowException -> e

def show :: i32 -> i32 -> string = \x y ->
    match safe_add x y with
    | Ok value -> str value
    | Error e -> e.msg

show 40 2 + " / " + show 2147483647 1
```

上記のコードを実行すると、`42 / Arithmetic operation resulted in an overflow.` が出力されます。

- 式や文の直前に `@checked` アノテーションを付与すると、そのスコープ内に含まれる整数の `+`、`-`、`*`、`**`、および単項の負符号 `-` に対してオーバーフロー検査が適用されます。演算結果が表現範囲を超過した場合はビット折り返しを行わず、`OverflowException`（エラーメッセージ: `Arithmetic operation resulted in an overflow.`）が安全に送出されます（なお、`@checked` の外側に記述された通常の整数演算は従来どおりビット折り返しとなります）。
- `try 本体式 with | パターン -> ハンドラー ... [finally 後処理]` は、`Result<'T, 'E>` 型の値を生成する独立した式です。本体式が正常に評価された場合は `Ok` バリアントでラップされ、内部で例外が捕捉された場合はマッチしたハンドラーの結果が `Error` バリアントとして返却されます。ハンドラー節が返す型は、組み込み型クラス `Err`（メソッド: `msg :: ref 'a -> string`）を実装している必要があります。
- 標準ライブラリの `Exception` モジュールは、`record Exception { kind: ExceptionKind, msg: string }`、`union ExceptionKind = OverflowException`、および `instance Err<Exception>` を定義しています。ハンドラー節の `| e is OverflowException -> ...` は例外の `kind` バリアントを照合し、変数 `e` に例外レコード全体を束縛します。
- ハンドラーのマッチ節は必ずしも例外のすべての種類を網羅している必要はありません。どの節にも合致しなかった例外は、`finally` 節の後処理を実行した後に、外側のスコープの `try` 式へと順次伝播します。`finally` の本体は `unit` 型を返す必要があり、正常終了、例外捕捉、未処理例外の伝播のすべての実行パスにおいて確実に実行されます。
- Tsuzuri の例外機構は**字句的（レキシカル）**に限定されています。送出された例外は同一関数本体内の最も内側にある字句的な `try` 式へと直接ジャンプし、関数呼び出し境界や無名ラムダ式の境界を跨いで脱出することはありません（言語ランタイムによるスタックアンワインドは行われません）。どの `try` によっても捕捉されなかった例外は安全に言語トラップとなり、`trap: unhandled OverflowException: arithmetic operation resulted in an overflow at ファイル:行:列` として報告されます。
- `try` はホストの例外を受けません。Objective-C の例外は `try` と別の仕組みで、結果を `Result<R, ObjC.Exception>` と宣言した呼び出しの地点だけで値になります（[Objective-C の例外の境界](#objective-c-の例外の境界)）。
- `finally` 節を保持する `try` 式の外部へと抜け出す `break` や `continue` の記述はコンパイルエラー `E1023` となります。
- 関数の戻り値型が `Result<'T, 'E>` であり、エラー型変数 `'E` が戻り値型以外に現れない場合、シグネチャに `@'E : Err` 制約が付与されているか、または関数本体が `try` 式であれば、`'E` は捕捉された `Exception` 型へと推論されます（本体が直接 `try` 式である場合はシグネチャの制約を省略可能です。上記サンプルの `safe_add` を参照してください）。
- `try` 式の本体、ハンドラー節、および `finally` 節の内部に記述された `IO` の `let!` や `do!` は、その場で即座に実行されます（[IO と標準入出力](#io-と標準入出力) を参照してください）。

## 式と評価順序

<!-- rule: EVL-001 --> <!-- rule: EVL-004 --> <!-- rule: EVL-005 --> <!-- rule: EVL-006 --> <!-- rule: EVL-015 --> <!-- rule: EVL-018 --> <!-- rule: EVL-020 --> <!-- rule: EVL-021 --> <!-- rule: EVL-022 --> <!-- rule: NUM-013 --> <!-- rule: NUM-014 --> <!-- rule: NUM-016 --> <!-- rule: OWN-031 --> <!-- rule: OWN-033 --> <!-- rule: TYP-024 -->

```text
def calculate :: i64 -> i64 = \value -> {
    let offset: i64 = 2;
    let adjusted = value + offset;
    let adjusted = adjusted * 2;
    if adjusted > 0 { adjusted } else { 0 }
}
```

`let name [: Type] = expression;` は不変のローカル変数束縛を行います。
同一スコープ内で同名の新しい束縛を宣言して既存の変数をシャドーイング（隠蔽）することは合法ですが、古い変数が保持していたメモリ上の値が破壊的に変更されるわけではありません。
右辺式は新しい変数束縛が導入されるよりも前に正格評価されます。ワイルドカード `_` への束縛（`let _ = 式`）と末尾セミコロン付きの文（`式;`）は、後から変数として参照することはできませんが、値の所有権は通常の束縛と同じくブロックの終端まで保持され、そこで解放されます。値をその場で直ちに解放したい場合は、`式 |> ignore` または `Owned.drop` を使用します。
波括弧による式ブロック `{ ... }` は末尾の式の評価値を返却し、末尾に式が存在しない空ブロックは `unit`（`()`）を返します。
ブロックの最終結果式には末尾セミコロン `;` を付与しません（セミコロンを付与した式は値を評価したうえでブロックの終端に解放されます）。
変数への再代入は、`mut` 修飾された可変束縛または排他借用参照ポインタを通じてのみ許可されます。
また、2 要素以上のタプル左辺 `(p1, p2, ...) = expr`（入れ子のタプル `(a, (b, c)) = expr` および不要要素を破棄するワイルドカード `_` を含む）により、既存の可変プレース群（`let mut` 局所変数、可変レコードフィールド `r.f`・配列／固定長配列／`Vec`／リスト添字 `a[idx]`、`IndexMut` 添字 `m[i, j]`、`deref p`）へタプル値を一括代入できます（式の型は `unit`）。タプル一括代入ではまず右辺 `expr` を完全に先行評価して一時タプル値を得た後、左辺の各プレースを左から右へ順次評価・格納するため、`(a, b) = (b, a)` のような値の交換が一時変数なしで動作します。上書きされる古い所有値および `_` で破棄される要素のデストラクタは漏れなく 1 回だけ実行され、同一の一括代入内で重複・重なり合う場所（`(x, x) = ...`、`(r, r.f) = ...`、同一添字 `(a[i], a[i]) = ...`、エイリアス参照 `(deref p, x) = ...` など）への複数回書き込みは `E1014` で拒否されます（A31 の格納借用規則も各プレースへそのまま適用されます）。
通常の `for` や `while` ループは `unit` 型を返す制御式です。
カスタムコンピュテーション式内のループ構文は従来どおり専用のビルダー操作へと脱糖展開され、プログラマに無断で通常の逐次ループへと勝手に置き換えられることはありません。
ビルダーブロック内においても `then`、`elif`、`do`、およびインデント構文を自然に使用可能であり、従来の波括弧形式 `{ C }` も等価に受理されます。

<!-- rule: EVL-016 --> <!-- rule: EVL-009 --> <!-- rule: EVL-010 --> <!-- rule: EVL-011 -->
通常の二項演算、関数呼び出しにおける呼び出し先式（callee）から各実引数への評価、配列やリストの要素式、
ならびにレコードリテラルの初期化フィールド式は、すべて **ソースコードに記述された順序に従って左から右へ** と厳密に正格評価されます。
添字式 `b[k]`・`b[c1, …]` は組み込みの型でも `Index`・`IndexMut` の型でも常にベース `b`、次にキーの成分を左から右（範囲の成分の中は始点、刻み、終点）の順に評価し、キーの評価中はベースに共有のガードが置かれます。
複合代入 `p op= e`（`+=`・`-=`・`*=`・`/=`・`%=`・`&=`・`&&&=`・`|=`・`|||=`・`^=`・`^^^=`・`<<<=`・`>>>=`）は通常の代入 `=`（右辺が先）とは逆に、(1) 対象の場所 `p` の部分式を 1 回だけ評価し（添字の中はベース、次にキーの成分を左から右。組み込みの添字を含むすべての添字でキーの評価中はベースに共有のガードが置かれ、キーの評価中のベースへの代入・move・排他借用は単純代入と同じく `E1014` です。G89）、(2) 古い値を読み、(3) 対象に共有のガードを置いたまま右辺 `e` を評価し（`e` は対象を読めますが、対象への代入・move・排他借用は `E1014`）、(4) 更新した値を格納します。
添字のキーまたは複合代入の右辺が、先行する添字が読む局所変数（`xs[i] += { i = 2; 50 }`、`grid[j][{ j = 1; 0 }] += 70`）を変更する場合、または先行するベースの式が `deref` で読む `let mut` の参照もしくはその参照を保持する場所（レコードのフィールド、レコード全体）へ、その場所の名前の経路で代入または排他借用する場合（`(deref r)[{ r = ref mut ys; 0 }] += 1`、`(deref r)[0] += { r = ref mut qs; 50 }`。フィールド経由の `r.items[…]`、要素のフィールド `(deref r)[…].a`、排他スライス `s[…]`、入れ子の添字、組み込みコンテナの要素である `Index`・`IndexMut`・`AddAssign` の型・`Arena`・Tensor への書き込み、参照が直接指す `Arena` の要素への書き込み `(deref ra)[h].value = 1`・`rg.nodes[h].value += 1` も同様）も、先行する添字値およびベースをソースコード順に先に確定するので、読み取りと書き込みの対象は変更前の要素・変更前の参照先のコンテナで一致します（G86・G90）。複合代入、および組み込みでない要素（`Index`・`IndexMut`・`AddAssign` の型、`Arena`、Tensor）への書き込みは、参照先の確定を変更前の参照先の排他的な再借用で行い、再借用は書き込みまで有効です。そのため、参照を変更するキーまたは右辺を持つこれらの式では、次がすべて `E1014` です。(1) キーが参照を変更する前に、その参照を経由してコンテナを読む（`{ let n = r.length; r = ref mut ys; n - 1 }`。組み込みの要素への単純代入だけは、ベースのガードが共有なので受理します）。(2) 参照を変更した後のキーの残りまたは右辺が、変更前のコンテナをその所有者の名前で読む・書く・置換する・move する（`{ r = ref mut ys; xs.length - 3 }`、`(deref r)[{ r = ref mut ys; 0 }] += xs[1]`、`(deref r)[0] += { r = ref mut qs; ps[1] }`、`{ r = ref mut ys; xs = [9]; 0 }`）。(3) キーが参照、またはそれを保持するレコードを move する（`{ let t = r; r = ref mut ys; 0 }`、参照を新しい値へ移すレコード更新 `cell = { cell with tag = 1 }`）、または排他借用する（`(deref cell.items)[poke (ref mut cell)] += 50` や、要素が `IndexMut` の型で `tick` が別フィールド `cell.tag` のみを更新する `(deref cell.items)[0][tick (ref mut cell)] += 50`。キーを先に `let k = tick (ref mut cell)` で束縛してから `(deref cell.items)[0][k] += 50` と記述します。G88）。(4) キーが変更前の参照先の排他的な再借用を代入する（`s = ref mut s[1..]`）。(5) 参照が同じ所有者の複数の場所を指しうる（`if c then ref mut grid[0] else ref mut grid[1]` を代入した参照）。(2)〜(5) は単純代入でも `E1014` です。再借用そのものと衝突する (1)・(3)・(4) の診断は、help でキーを先に `let` へ束縛することを案内します（`the index target is fixed before its key, …; compute the key into a 'let' first`）。参照を変更した後のその参照経由の読み取りと、参照を変更しないキーからの読み取りは受理します。`Index`・`IndexMut` の型のコンテナを `let mut` の参照から直接添字する書き込み（`(deref r)[{ r = ref mut other; 0 }] = 1`・`+= 1`、`(deref r)[0] += { r = ref mut other; 1 }`）および直接の参照外しへの複合代入（`deref r += { r = ref mut other; 1 }`）は、参照の変更そのものが `E1014` です。また、参照を保持するレコードへの生存中の排他借用別名（`let c = ref mut cell`）を通してキーや右辺がフィールドを変更する形（`(deref cell.items)[0][{ c.items = ref mut ds; 0 }] += 1`）も、添字ベースの共有ガードと排他借用 `c` の競合により単純代入と同じく `E1014` です（G90）。
パイプライン演算子 `a |> f` は、まず左辺 `a` を評価した後に右辺 `f` を評価し、関数 `f` に対して単一の引数として `a` を適用します（結果がカリー化の残りの関数値となる場合もあります）。右辺が既知の関数・組み込み・クラスメソッド（型から決まる instance の実装で数える）への呼び出しで引数がちょうど 1 個だけ足りない段（`x |> f a`）は、実引数の検査（参照を返すパイプの `ref T` への受け渡しを含む）と一時値の貸し出しにおいて `f a x` と同じに扱われます（GD43。評価順は左辺 `a`、右辺の引数、呼び出しの順）。右辺がパイプトピック `$` を含む段（`a |> f $ b`）と、`Maybe` を短絡する `a |?> f` は、「オプショナルパイプライン（`|?>`）とパイプトピック（`$`、A57・A58）」の節で定めます。
論理演算子 `&&` および `||` は厳格な短絡評価（short-circuit evaluation）を行います。
分岐予測のヒントを与える組み込み関数として、`Bool.likely :: bool -> bool`（`true` が高頻度）と `Bool.unlikely :: bool -> bool`（`false` が高頻度）が提供されます（F24）。どちらも入力の真偽値をそのまま返す純粋な恒等関数であり、値・評価順序・短絡評価を変えません（`@no_alloc`・`@no_copy`・`@no_trap`・`@terminates` および `const def` 内で利用可能、高階関数値やパイプライン `cond |> Bool.unlikely` にも対応）。LLVM IR では `@llvm.expect.i1(i1 %x, i1 true/false)` に下降し、未使用のモジュールには宣言を出力しません。`Bool` は組み込みモジュール名として予約されています（`E1011`）。
式の位置の `?` と `?名前`（`?` の直後に空白のない識別子）は型付きホールです。ホールは常に `E1030` の誤りで、その位置で期待される型・見える局所・候補を報告し、型の誤りとして回復するので連鎖する誤りを出さず、ホールを含むプログラムはコードを生成しません。`?` は誤りの伝播の演算子ではなく、パターン・型・宣言の位置では構文の誤り（`E0002`）です。
変数束縛で結果を破棄する `let _ = ...` やプロパティ `.length` の参照であっても、副作用を伴う必要な引数式の評価や潜在的な言語トラップが勝手に除去・省略されることはありません。

### 配列・連結リストとレコード

```text
def first :: ref [i64] -> i64 = \values -> values[0]
def empty :: [i64] = []
def squares :: i64 -> [i64] = \count -> new [i64](count, i -> i * i)
def length :: i64 -> i64 = \count -> {
    let values: [i64] = squares count;
    values.length
}

def choose :: bool -> [i32] = \flag -> if flag { [1] } else { [2, 3, 4] }
```

配列の型は `[T]` で表記され、配列の長さ（要素数）は静的型の一部には含まれません。標準ライブラリの型名表記として `Array<T>`（`std::Array<T>`）と記述することも可能であり、`[T]` と完全に同一の型です。長さの異なる配列同士を同一の引数型、戻り値型、または構造体フィールドとして柔軟に取り扱うことができ、ジャグ配列 `[[i32]]` の内側の各配列もそれぞれ独立した動的な長さを持つことができます。
なお、C スタイルの `T[]` は受理されません（長さを型に含む `[T; N]` は後述の固定長配列です）。`Array` は `Vec` と同様に言語組み込みの予約型名であり、ユーザーが独自の record、union、型エイリアス等にこの名前を重複定義することは禁止されています（`E1001`）。

`new [T](length, initializer)` は、長さ `length`（後述の添字と同じく任意の整数型）と初期化関数 `initializer: i64 -> T` を
左から右の順序でそれぞれ 1 回評価し、ヒープ領域に要素メモリを一括確保したうえで、インデックス `0` から `length - 1` まで昇順に初期化関数を呼び出して配列を構築します。
負の長さの指定、`i64` に収まらない長さ、確保バイト数の整数オーバーフロー、および物理メモリの確保失敗は安全にトラップします。
長さ 0 を指定した場合、初期化関数の式自体は正格評価されますが、初期化関数自身が呼び出されることはありません。
すべての要素の初期化が完全に完了してから配列オブジェクトが返却されるため、未初期化メモリの参照や暗黙のデフォルト値は言語仕様上存在しません。
初期化関数のクロージャに対しても通常のキャプチャ・複製・借用規則が厳格に適用され、文字列、レコード、ネスト配列、関数ポインタ値などを要素として安全に生成できます。
なお WASM 環境におけるヒープメモリは、文字列やクロージャ環境オブジェクト等と共有され、線形メモリの上限容量（デフォルト 16 MiB）の範囲内で安全に割り当てられます。

リテラル `[a, b, c]` は、各要素式を左から右の順序で 1 回ずつ正格評価します。ローカル変数に束縛されたリテラル要素は、
[スタックとヒープ](#スタックとヒープnew) で解説したとおりスタックフレーム上に配置され、明示的な `new [a, b, c]` は同一の評価順序でヒープ領域へと動的確保されます。

プロパティ `.length` は所有権を消費せず、実際の要素数を `i64` の整数値として返します。
その値は常に 0 以上で、コンパイラはこの事実を LLVM に伝えます（PR09）。このため `if pos >= 0 && pos <= xs.length - 4 then` の内側の `xs[pos]`〜`xs[pos + 3]` は、長さについての `assert` を書かなくても、`Vec` や文字列でも `-O2` 以上（既定の `-O3` を含む）で LLVM が境界検査を除き、隣り合う読み出しを 1 回にまとめることができます（配列では、次の段落のとおりコンパイラが LLVM の前に検査を省きます）。計算の結果とトラップの有無・位置は変わりません。
配列の添字が範囲内と証明できるとき、コンパイラは LLVM の最適化の前にその境界検査を生成しません（F12・PR10・PR72。`-O0`／`-O3`、ネイティブと WASM で同じ判定です）。証明できるのは、`0 ..< xs.length` などの長さのループのカウンター、定数の範囲のループ、リテラルや `new [T](N, f)` の定数長の配列の定数の添字、`if i >= 0 && i < xs.length` の then ブランチおよび `match` の `when` ガード（`when k when k >= 0 && k < xs.length -> xs[k]`。後続のアームには引き継ぎません。PR72 Phase 3）の `xs[i]`、ラムダ式の生成箇所 `Closure` および限定された呼び出し（局所束縛経由の飽和呼び出し `(α)`、または直接呼び出し先の仮引数が呼び出し先としてのみ使用される場合の区間のみの `(β)`）から得られる入口の事実（PR72 Phase 1。`is_once`・`owned_captures`・標準ライブラリの関数は除外）、閉じた内部関数（エントリー、`export`、テスト／ベンチマーク、`is_once`、`owned_captures`、`user_drops`、Objective-C 公開実装、vtable 関数、標準ライブラリ関数、`HostCall`、`DynDispatch` のいずれでもなく、モジュール内の全参照が飽和直接呼び出しのみである関数）のすべての呼び出しサイトでの実引数の事実の共通部分（区間・範囲内・長さ以下・長さの下限。PR72 Phase 2）、および同じ閉じた自己末尾再帰関数において非自己サイトの全実引数が 0 以上であり、かつすべての自己末尾ジャンプで 0 以上を保持する不変の 64 bit 以下の符号付き整数仮引数（PR69 Phase 2 を PR72 の入口の事実表へ統合。`TSUZURI_RANGE_FLAGS=audit` では入口またはループ先頭で適用済みの入口の事実を `TrapKind::Overflow` で検査）に加えて、次の添字です。これらの入口の事実は LLVM IR 出力のみが使用し、`@no_trap` の効果要約および知識グラフの検査結果には波及させません（PR72 D2）。同じブロックで前にある `assert`（と `@requires`）の条件は、`if` の then ブランチと同じ事実になります（`assert (i >= 0 && i < xs.length)` の後の `xs[i]`）。取りうる値が `0` 以上で配列の長さの下限未満に収まる添字は、マスク `h & 0xFFFF`、`ubyte` の添字（`0`〜`255`）、`(h & 0x7FFF) <<< 1`、それらを束縛した不変の `let` を含めて証明できます。長さの下限は、リテラルの長さか、`assert (xs.length >= 65536)` や `if xs.length > 255 then` のような条件から得ます。`assert (m >= 0 && m < xs.length)` の後では、`m` でマスクした添字（`xs[bits & m]`、`xs[(bits & (m as i64u)) as i64]`）も証明できます。可変ステップのループでは、`pos >= 0 && pos <= xs.length - k`（`pos < xs.length - k` は `k + 1`、`xs.length - pos >= k` は `k` と数えます）が成り立つ `if` の then ブランチ・`while` の本体・`assert` の後の文で、`pos` が次に変わるまで、`xs[pos + d]`（`0 <= d < k`）と `ref xs[pos + d1 ..< pos + d2]`（`0 <= d1 <= d2 <= k`。`..=` の終端は 1 足して数えます）を証明できます（PR15）。`pos` は可変で貸さない `i64` のローカルで、`let mut pos` でも構いません。`pos = pos + c`（`pos += c`。`c` は `0` 以上のリテラル）は残りの余裕を `c` 減らし、ほかの代入とループの始まりで事実は終わります（内側のループの中では、外側の条件の事実を使いません）。`if` の各ブランチと `match` の各アームは条件の時点の余裕から始まるので、タグで分岐してブランチごとに違う量だけ `pos` を進めるループでも、各ブランチの読み出しを証明できます。`pos >= 0` は同じ条件に書くか、外側の条件が示します（`while pos >= 0 && pos < xs.length do` の中の `if pos <= xs.length - 4 then`）。条件の中で `pos` を代入する条件（`... && { pos = pos + 1; true }` など）は、`pos` について何も証明しません（各項は評価した時点の `pos` を比べるためです）。可変のローカル変数の事実は、その変数を読んだ時点のものを使います。`let mut i = 0` から `i = i + c` だけで進むカウンターは、すべての `i = i + c` が `c` 以上の余裕を示す条件の中にあれば `i >= 0` を書かなくてよく、`while i < xs.length do ... xs[i] ...; i = i + 1` の添字も証明されます。整数の `+` は折り返すので、`pos + k <= xs.length` の形からは証明しません（`pos <= xs.length - k` と書きます）。いずれも、配列がその関数の中で全体として再代入も可変借用もされないことが条件です。要素への書き込み（`xs[i] = v`、`Array.write`）は長さを変えないので妨げにならず、`ref mut` のレコードの配列フィールド `st.table` も、`st` 全体や `st.table` を代入・可変借用しない関数では同じ扱いです（ほかのフィールドの更新や、`st` を可変で貸さない関数の呼び出しは構いません）。証明できない添字は従来どおり検査され、残る検査のトラップの種別と位置は変わりません。
`Simd.load slice offset`・`Simd.store slice offset vector` の全レーンの検査（`0 <= offset` かつ `offset + lanes <= slice.length`）も、同じ解析で範囲内と証明できれば生成しません（F19）。対象のスライスは、全体として再代入も可変借用もされない配列（`ref xs`・`ref mut xs` が作る全体のスライス）か、`ref [T]`・`ref mut [T..]` のローカルです。証明できるのは、(1) `offset` の取りうる値が `0` 以上で、長さの下限から `lanes` を引いた値以下に収まるとき（`assert (xs.length >= 64)` の後の定数のオフセット `0`・`16`・`32`・`48`、リテラルの長さの配列）と、(2) `offset` が `b` か `b + c`（`c` は `0` 以上のリテラル）で、条件が `0 <= b` と `b + k <= xs.length`（`c + lanes <= k`）を示すときです。(2) の条件は `b <= xs.length - k`、`b < xs.length - k`（`k + 1`）、`xs.length - b >= k`、`b < xs.length`（`1`）とその鏡像で、`if` の then ブランチ、`while` の本体、前にある `assert` から得ます。`b` は可変で貸されない `i64` のローカルで、`0 <= b` は同じ条件の `b >= 0`、区間、外側の条件、または `let mut b = 0` のように `0` 以上のリテラルで始まり `b = b + c` だけで変わるカウンターであることから得ます（PR15 から、データで決まる量だけ進む `let mut` の `b` も、`b >= 0` を書けば使えます）。条件の中で `b` を代入する条件からは事実を作りません。事実は `b` の次の代入（`b = b + c` は余裕を `c` 減らします）とループの始まりで終わり、`b = b + c` のどれかが `c` 以上の余裕を示す条件の中にないカウンターは、カウンターであることに頼る証明をしません（`b` が負にならないことの帰納法です）。`while count <= data.length - 64 do` の中の `Simd.load data count`・`count + 16`・`count + 32`・`count + 48` の 4 回の検査はこうして消え、その後のスカラーの残りのループ（`while count < data.length do ... count = count + 1`）も妨げになりません。整数の `+` は折り返すので、`b + k <= xs.length` の形は `b` の区間が `b + k` の折り返さないことを示すとき（定数の範囲の `for` のカウンターなど）だけ使い、引数やカウンターでは `b <= xs.length - k` と書きます（`b` が最大値の近くなら `b + k` は負になり条件を満たすので、その `Simd.load` は検査を残してトラップします）。証明した呼び出しは検査のない読み書きをその場に書き、`@no_trap` の関数からも呼べます。
配列・固定長配列・リスト・`Vec`・`string`・`utf8string` のインデックス添字 `xs[i]`（2027 の添字代入と `ref xs[i]` を含む）には、`i8`〜`i128` と `i8u`〜`i128u` のどの整数型の値も書けます。接尾辞のない整数リテラルと型の決まらない式は `i64` です。整数でない型の添字は `E1003`（`an index must have an integer type (i8 to i128 or i8u to i128u), found ...`）です。
添字は検査の前に `i64` へ変換されます。64 ビット以下の型は `as i64` と同じ変換（`i64u` はビットをそのまま `i64` として読む）で、`xs[i]` と `xs[i as i64]` は同じコードになります。`i128`・`i128u` と型変数の添字は `i64` の範囲へ飽和させます。
したがって、負のインデックス、`length` 以上の範囲外アクセス、そして `i64` に収まらない値（`i64u` の $2^{63}$ 以上、`i128` の $2^{64} + 1$ など）は、下位ビットへ折り返して別の要素を読むことなく、安全にトラップします（負の整数リテラルを直接書いた添字 `xs[-1]` には既定で警告 `W1014` の `negative_literal_index` が出ます。また、これら 6 つの組み込み型には末尾からの位置 `xs[^k]`（`^0` が末尾の `length - 1`）も書けます）。
`Array.get` や `Vec.insert` などの標準ライブラリ関数の添字・個数の引数は `i64` のままです。
空配列リテラル `[]` は、戻り値型、引数型、または `let` の型注釈等から要素型が一意に推論可能な文脈において記述できます。
配列を構成する各要素はすべて同一の型である必要があり、生成後の長さは不変、要素内容は共有されている間は不変です。配列自身の動的な伸縮はサポートしません。可変な所有者・排他参照を通じた `values[index] = value`、または後述の排他スライスによってその場での更新を行えます。
所有権を受け取って更新された新しい配列を返却する関数として、`Array.update_at index value values`（F# の `Array.updateAt`）、`Array.update index (old -> replacement) values`、および
`Array.swap first second values` が提供されています。これらはすべての引数式を左から右へ評価した後に厳密な境界検査を行い、
検査に成功した場合にのみ要素へのアクセスを実行します。`update_at` は上書きされた古い要素を解放し、`update` は古い要素の所有権を更新関数へ引き渡します。
`swap` は同一インデックスが指定された場合は配列を変更せず、異なるインデックスであっても不要な要素の複製や解放を伴わずに安全に要素を入れ替えます。
非 Copy な要素を持つ配列は所有権が消費され、Copy 型の要素を持つ配列の元の値を後から観測する場合は、独立した新しいコピーが生成されて更新されます。
単一の所有者しか持たないヒープ配列であれば内部バッファが効率的にインプレース再利用され、スタック上に配置された配列が渡された場合は事前にヒープ領域へと安全に昇格されます。
`let mut` や可変参照 `ref mut [T]` からは配列全体の置換および既存要素への代入ができ、排他スライス `ref mut [T..]` の `Array.write` なども利用できます。

スライス式では、`ref values[start..<end]` が半開区間、`ref values[start..=end]`・`ref values[start..end]`・`ref values[..end]` が終端を含む閉区間、`ref values[start<..end]`・`ref values[start<..<end]` が始端を含まない区間、末尾からの位置は `^k`（`^0` が末尾）の共有スライス参照を返却します。組み込みの 6 型の角括弧は常に 1 成分であり、カンマ区切りの多成分キー `b[c1, …]` は `Index`・`IndexMut` を実装する型に対する構文です（組み込みの 6 型に 2 成分以上を書くと `E1005` `builtin_index_one_component`）。
開始位置や終了位置を省略した `ref values[start..]`、`ref values[start<..]`、`ref values[..end]`、`ref values[..<end]` も使用可能であり、その静的型は配列全体の共有参照と同一の `ref [T]` 型となります。
元の配列、開始インデックス式、終了インデックス式は左から右の順序で正格評価され、半開境界 $(lo, hi)$ に直した境界条件 $0 \le lo \le hi \le length$ に違反した場合は安全にトラップします（スライスの境界または `^` の被演算子に 0 でない負の整数リテラルを直接書いた場合は警告 `W1014` の `negative_literal_range_bound` が出ます）。開始・終了インデックスには添字と同じくどの整数型の値も書け、派生する境界（`..=`・`..`・`<..`・`<..<`・`^k`）では `i64u` も `i64` の範囲に飽和させてから計算します。
開始位置と終了位置が一致する長さ 0 の空スライスも正当な値として受け入れられます。スライスに対するインデックス読み取り、`.length` の参照、および `for` ループによる走査は、要素のディープコピーを一切伴わず高速に行われます。
元の配列や既存のスライスからさらに部分スライスを再取得することも可能であり、スライス参照は元の共有借用（loan）の生存期間情報を正確に引き継ぎます。スライスが生存している期間中、元の配列インスタンスを move したり、置換したり、排他借用したりする操作は借用チェッカーによって厳格に拒否されます。
なお、`deref slice` を評価して所有配列として取得したい場合は要素型に対して `Copy` 制約が要求され、独立した新しい所有配列へとディープコピーされます。
生のスライス表記 `values[start..end]` と両端を省略した `ref values[..]` の記述は文法上禁止されています（`E0002`）。
配列全体の共有参照を取得したい場合は単に `ref values` と記述してください（なお、リストや文字列に対する部分参照はこの配列スライス構文の対象外です）。

```text
def rec negate_all :: ref mut [i64..] -> unit
fn rec negate_all values =
    let length = values.length
    if length == 1 then
        let value = values[0]
        Array.write 0 (0 - value) values
    elif length > 1 then
        match Array.split_at_mut (length / 2) values with
        | (left, right) ->
            negate_all left
            negate_all right

let mut values: [i64] = [3, -1, 4, 1, 5]
negate_all (ref mut values)       // 配列全体の排他スライスへ変換される
Array.sort_mut (ref mut values[1..])
```

排他スライス式 `ref mut values[start..<end]`（閉区間なら `ref mut values[start..end]` または `ref mut values[start..=end]`）は、`let mut` で束縛された名前付き配列、または排他参照・排他スライスの参照先の区間を排他的に借用し、型 `ref mut [T..]` の値を返却します。
型 `[T..]` は `ref mut` の直後にだけ記述でき、`[T..]` 単独や `ref [T..]` は `E1005` です。範囲の評価順序と境界検査は共有スライスと同じで、少なくとも一方の境界が必要です（全体は `ref mut values[0..]`。`ref mut values[..]` は `E0002`）。
リテラルや関数の戻り値などの一時値、`let` で束縛された配列、共有参照を元にした排他スライスは `E1014` です。
排他スライスの長さは固定で、添字による読み取り、`.length`、`for`、再スライス（`ref mut slice[a..b]` と `ref slice[a..b]`）、`ref [T]` を受け取る関数への受け渡しは共有スライスと同じように行えます。
要素の置換は `Array.write index value slice`（F# 互換の名前 `Array.set` も同じ関数です）、交換は `Array.swap_in first second slice`、互いに素な二つの排他スライスへの分割は `Array.split_at_mut middle slice`、安定整列は `Array.sort_mut slice` で行います。排他スライスはどの関数でも最後の引数なので、`ref mut values |> Array.write 0 1` のようにパイプでつなげられます。
`write` と `swap_in` は全引数の評価後に境界を検査し、`write` は検査の成功後に旧要素を解放してから新しい値を格納します。`split_at_mut` は `0 <= middle <= length` に違反するとトラップします。

`ref mut [T..]` を要求する場所へ `ref mut values` を書くと、配列全体の排他スライスになります。関数呼び出しの実引数では、`let mut` の配列そのものや `ref mut [T]` の参照も同じように変換されます。
逆に、排他スライスを `ref mut [T]` の仮引数へ渡すと配列全体の置換を許すことになるため `E1005` で拒否され、`deref slice = other` による全体の置換も長さが変わり得るため `E1014` です。
排他スライスの作成は二相で検査されます。範囲式の評価中は元の配列を共有借用として扱い（`ref mut values[1..values.length - 1]` のような読み取りは許可され、書き込みは拒否されます）、評価後に排他借用が確立します。
排他スライスの生存中は、元の配列の読み取り・移動・置換と、重なる別のスライスの作成が `E1014` で拒否されます。`slice |> Array.write 0 (slice[1] * 10)` のように、スライスを先に渡してから同じ呼び出しの後ろの引数でそのスライスを読むことも同じ理由で拒否されるので、先に `let` で読み出します（スライスを最後に書く `Array.write 0 (slice[1] * 10) slice` は、読み取りが先に終わるので通ります）。
借用を持つ値（借用を捕捉した関数、参照）を書き込むと、`values[index] = value` の代入と同じく、元の配列の所有者がその借用を持ちます（書き込みの事実、[関数の結果が持つ借用](#関数の結果が持つ借用)）。配列が生きている間の借用元のムーブは `E1014`、借用元より長い配列の使用は `E1013` です。
`split_at_mut` の二つの結果は元の排他スライスからの 1 つの貸し直しとして扱われ、一方をさらに貸し直している間はもう一方も使用できません（安全側の制限です）。
排他スライスは Copy でも Send でもなく、クロージャへの捕捉（`E1005`）、tzroutine への受け渡し（`E1013`）、配列・リストの要素（`E1005`）、export の境界（`E1008`）には使用できません。互いに素な区間への並列の書き込みには `Parallel.for_each_chunk` を使います。
排他スライスは共有スライスと同じディスクリプタ（ポインタと要素数）として表現され、スタック上に配置された配列から作るときは、旧要素の解放に備えて作成前に要素領域がヒープへ移されます。

不変単方向連結リストの型は `[|T|]` であり、リテラルは `[|a, b, c|]`、空リストは `[||]` と表記します。
開始および終了の括弧記号はそれぞれ `[|` および `|]` と空白を挟まずに記述します（末尾のカンマも許容されます）。

```text
def first_list :: ref [|i32|] -> i32 = \values -> values[0]
def squares_list :: i64 -> [|i32|] = \count -> new [|i32|](count, i -> (i * i) as i32)
def empty_list :: [|i32|] = [||]

let values: [|i32|] = [|10, 20, 30|]
first_list ref values
```

`new [|T|](length, initializer)` は、配列のコンストラクタとまったく同一の引数型、評価順序、およびトラップ規則に従い、
長さを検査してから、要素数ちょうどの 1 つの chunk をヒープ領域上に確保し、インデックス順に初期化します（空リストに対しては確保は発生しません）。
ローカル束縛されたリテラル `[|a, b, c|]` の chunk はスタック上、`new [|a, b, c|]` の chunk はヒープ上に配置されます。
プロパティ `.length` による長さ取得は $O(1)$、読み取り専用のインデックスアクセス `values[index]` は、その要素より前の chunk の数だけ chunk をたどります。一度に作ったリスト（`new`・リテラル・複製・`Array.to_list`・`List.map`）は 1 つの chunk なので $O(1)$ で、`List.cons` で伸ばしたリストは 100 万要素でも約 260 個の chunk です。
負のインデックスや範囲外アクセスは安全にトラップします。配列と連結リストは型システム上完全に別個の型であり、暗黙の相互変換は行われません。
入れ子構造の `[|[i32]|]`、`[[|i32|]]`、`[|[|i32|]|]` も自由に構築可能です。
リストは共有中は不変で、内部の次の chunk へのポインタを外部へ公開しません。2027 は可変な所有者・排他参照を通じた既存要素への代入を許しますが、長さや chunk の構造をこの代入で変えることはできません。
`List.cons value values` は既存の所有リストの先頭に新しい要素を追加した新しいリストを返し、`List.tail values` は先頭要素を除外した残りの所有リストを返します。
`List.cons` は、先頭の chunk に空きがあればそこへ書き、満杯なら新しい chunk を足します。新しい chunk の容量は直前の先頭の chunk の 1.5 倍で、header を含めて 32 KiB が上限です（最初の chunk は、要素が 8 バイト以下なら header 込みで 32 バイト以内に収まります。要素が 9 バイト以上なら slot が 1 つの chunk になり、32 バイトを超えます。16 バイトの `string` は 40 バイト、16 バイトにそろえる `i128` と 24 バイトの record は 48 バイトです。たとえば `i64` では 1、2、4、7、11、… 個、上限は 4,093 個です。要素 1 つが 32,744 バイトを超えるときは、1 slot の chunk がその 32 KiB を超えます）。要素が数個の小さいリストは、1 要素ごとにノードを確保していた以前より、確保の大きさの合計が大きくなることがあります（`i64` の要素 1 個のリストは 16 バイトから 32 バイトです）。要素が増えると小さくなり、`List.cons` で伸ばした 100 万要素の `i64` のリストは 16 MB から 8 MB です（測定は [PM04 の測定](benchmarks.md#pm04-連結リストの連続表現)）。
要素数が定数の小さなリストを 1 つの関数の中で作って使って捨てる処理は、1 要素ごとにノードを確保していた以前より遅くなることがあります。以前は LLVM が確保を全部消して 1 回あたり約 1 ns で済みましたが、chunk の表現では、`new` のリテラルを走査するだけの場合（約 1 ns）を除き、`List.map`・`List.rev`・`List.copy`・`List.cons` を重ねたリストや要素が `string` のリストで 1〜3 個の chunk の確保と解放が残り、3 要素で 1 回あたり約 25〜80 ns かかります。要素数が実行時に決まるリストはこの逆で速くなります（100 万要素の構築が約 36 倍、`for` での走査が約 14 倍）。原因と数値は [PM04 の測定](benchmarks.md#pm04-連結リストの連続表現)にあります。
`tail` は空リストに対して呼び出された場合は安全にトラップし、先頭要素を drop します。先頭の chunk はその最後の要素と一緒に解放されます（Copy 型のリストの旧値を後から参照する場合は、通常のコピー規則に従って独立したリストが複製されます）。所有リストの最後の使用での `p1 :: … :: pk :: t` パターンも同じ `list_pop_front` に下降するため、$O(k)$・確保なしで同じ費用になります。
`let mut` や可変参照 `ref mut [|T|]` からはリスト全体を置換でき、2027 は要素や入れ子の field への代入もできます。
配列・リストの特定要素の排他借用 `ref mut values[0]` は全版で禁止されています。
また、`[ref mut T]` や `[|ref mut T|]`、ならびに共有参照の奥深くに潜む可変参照の保持も安全のため拒否され、多相関数の単相化の段階においても同一の制約が適用されます。
なお、関数型の引数や戻り値シグネチャに `ref mut T` を指定すること自体は完全に合法ですが、クロージャのキャプチャ環境の内部へ排他参照を取り込むことは固く禁止されています。

レコードリテラルを構築する際は、宣言されたすべてのフィールドを過不足なくちょうど 1 回ずつ指定する必要があり、フィールドの記述順序は任意です。
レコード更新構文 `{ point with x = 42; y = 0 }` は、既存のレコードインスタンスを消費し、指定されたフィールドのみを新しい値で置換した新しいレコードインスタンスを生成します。
`base` がプレース（局所変数・引数・フィールド射影など）である場合は、更新値の各式が記述順（左から右）に先行評価された後に `base` が消費されるため、更新値式の内部でまだ move されていない `base` のフィールドを読み取り・借用でき、事前に一部の非 Copy フィールドを move 済みのレコードであっても move 済みフィールドをすべて `with` で上書きする場合は受理されます（引き継ぎ対象フィールドが move 済みの場合は `E1012` エラーとなります。`base` がプレースでない一時式の場合は `base` を先に 1 回評価してから更新値式を記述順に評価します）。新しいレコードが構築される際、置換対象のうち未 move の古いフィールド値のデストラクタのみが 1 回実行されます。
更新対象として指定されなかったフィールドは元のレコードから新しいレコードへと所有権がそのまま移動し、元の静的型および型引数は一切変更されません。Copy 型のレコードであれば更新後も元の束縛変数を再利用可能ですが、
非 Copy 型のレコードでは更新の実行後に元の束縛変数を再利用することはできません（借用参照との競合も通常どおり借用チェッカーによって排除されます）。
フィールド名の重複指定は `E1001`、未定義フィールドの指定は `E1007`、型の不整合は `E1003`、レコード以外の型に対する更新構文の適用は `E1005` エラーとなります。
代入記号には等号 `=` のほかにコロン `:` も使用可能であり、フィールドの区切りにはカンマ `,` も使用できます（なお、空の更新 `{ point with }` やフィールド名のみを記述する省略記法はサポートされていません）。
レコード、配列、リスト、および関数ポインタに対する等価比較演算子 `==` は組み込みでは提供されていません。これらを比較したい場合は、対象の具象型に対して明示的に `Eq` 型クラスのインスタンスを定義してください。

#### オプショナルチェイニング（`?.`・`?[`、A55）

後置構文 `expr?.field` および `expr?[key]` は、`Maybe` を返す間接参照・弱参照昇格・境界検査付き添字・連想検索を短絡評価で連鎖させます。`?` は直前の式の終端および直後の `.` または `[` と空白なしで隣接している場合のみオプショナルチェイニングとして構文解析され、単独の `?`・`?name`・関数実引数の `f ?`・配列要素の `[?]`・括弧付きの `(?)` などの型付きホール（`E1030`）とは競合しません。

- **`expr?.field`（オプショナルフィールド射影）**: `expr`（読み取り専用の自動参照外し適用後）は `Maybe<T>` 型を要求します（非 `Maybe` 型は `E1003`）。`expr` は最大 1 回評価され、`None` なら即座に `None` を返します。`Some v` の場合、`v` に対して共有参照および `Rc` / `Arc` の自動参照外し（A54）を行ったうえでレコードフィールドまたは `.length` を射影します。射影結果の型が既に `Maybe<U>` であれば二重包みを避けて平坦化し（非 `Copy` な借用経由では `Maybe<ref U>`）、それ以外はフィールド型 `F` が `Copy`（または非参照の一時所有値からの移動）なら `Maybe<F>`、借用または `Rc` / `Arc` 経由の非 `Copy` 型なら受け手の借用を保持する `Maybe<ref F>` を返します（一時 `Rc` / `Arc` からの非 `Copy` 借用エスケープは `E1013` で拒否されます）。
- **`expr?[key]`（オプショナル添字参照）**: 左から右の短絡評価に従い、まず `expr` を 1 回評価します。`expr` が `Maybe<B>` 型で `None` の場合は `key` を評価せずに `None` を返し、`Some b` の場合は `b` を取り出します（`expr` が非 `Maybe` 型ならそのまま対象コレクションとします）。続いて `key` を評価し、`key` が `Maybe<K>` 型で `None` の場合も `None` に短絡します。具象型 `(b, k)` ごとに次の安全な検索へ脱糖されます（非対応型は `E1005`）:
  - `Arena<'a>` と `Arena.Handle<'a>`（または `Maybe<Arena.Handle<'a>>`）: `Arena.get k (ref b)` により `Maybe<ref 'a>` を返します（`g?[g?[h1]?.next]?.value` のような多段走査が記述可能です）。
  - `[T]`・`[T; N]`・`Vec<T>` と整数型 `k`: `0 <= k < length` の範囲検査を行い、範囲外ではトラップせず `None`、範囲内では `T: Copy` なら `Maybe<T>`、非 `Copy` なら `Maybe<ref T>` を返します。
  - `[|T|]`（`T: Copy`）と整数型 `k`: `List.try_item k (ref b)` により `Maybe<T>` を返します。
  - `Map<K, V>`（`Ord<K>`）および `HashMap<K, V>`（`Hash<K>, Eq<K>`）と `K`: キーを移動させずに共有借用検索し、`Maybe<ref V>` を返します。

#### 後置ルックアップ演算子（`key@[container]`・`key?@[container]`、A56）

後置構文 `key@[container]` は添字 `container[key]` を、`key?@[container]` はオプショナル添字 `container?[key]` を、キーを左・コンテナを右に置いて記述します（英語の *key at container* に対応します）。多段の間接参照を、入れ子にせず左から右へ連鎖できます。

```text
ring[ring[ring[h1].next].next].value          // 入れ子（内側から読む）
h1@[ring].next@[ring].next@[ring].value       // 同じ走査を左から右へ
list?[list?[list?[h1]?.next]?.next]?.value    // Maybe を伴う入れ子
h1?@[list]?.next?@[list]?.next?@[list]?.value // 同じ走査を左から右へ
```

- **構文**: `@` は直前の式の終端および直後の `[` と空白なしで隣接している場合のみ後置演算子として構文解析されます（`?@[` は `?`・`@`・`[` の 3 字句がすべて隣接する場合のみ）。空白や改行を挟んだ `@`（次行の `@checked (...)`・`@inline` などの属性）および型付きホール `?`（`E1030`）の構文解析は変わりません。優先順位は `.field`・`[index]` と同じ順位 16 で左結合のため、`ref h@[g]` は `ref (h@[g])`、`ref mut (h1, h2)@[g]` は `ref mut ((h1, h2)@[g])` です。関数の実引数の位置でも直前の項に結合し、`f (h1, h2)@[g]` は `f ((h1, h2)@[g])` です。角括弧の中はコンテナ式 1 個で、空の `x@[]`・複数個の `x@[a, b]` は `E0002` です。範囲（`0..3@[xs]`）はキーではないため対象外で、スライスは従来どおり `ref xs[0..3]` と書きます。`tsuzuri fmt` は `@` の両側の隣接を保ちます。
- **`key@[container]` の意味**: 型検査・境界検査・借用規則・`Rc` / `Arc` の読み取り自動参照外しは `container[key]` と同一で、`container[key]` が受理するキー（組み込みの添字、`Arena` の単一ハンドルおよび 2〜4 個のハンドル組 `(h1, h2)@[g]`、`Map`・`HashMap`・`Matrix`・`Tensor`、利用者定義の `Index`・`IndexMut`・`IndexBorrowMut`）をそのまま受理します。末尾からの位置 `^k` だけは角括弧の先頭でしか書けないため対象外で、`(^1)@[xs]` は `E0002` です（`xs[^1]` と書きます）。プレースとしても同一で、`h@[g] = v`・`h@[g].field = v`・`h@[g].count += 1`・タプル代入左辺 `(h1@[g], h2@[g]) = pair`・`ref h@[g]`・`ref mut h@[g]`・`let (a, b) = ref mut (h1, h2)@[g]` を受理し、同一プレースの重複 `(h@[g], h@[g]) = ...` は `E1014` です。
- **評価順序**: `key` を先に 1 回評価し、次に `container` を評価します（`container[key]` は `container` が先です）。代入 `key@[container] = rhs` は `rhs`、`key`、`container` の順、複合代入 `key@[container] += rhs` は `key`、`container`、`rhs` の順です。キーが先に評価を終えるため、値を読む検索では、キーの式がコンテナを変更・差し替えてもかまいません（`(Arena.insert node (ref mut g))@[g].value`、`(grow (ref mut xs))@[xs]`、`ref (Arena.insert node (ref mut g))@[g]`、利用者定義の `Index`・`Map`・`HashMap` の検索は成立し、ブラケット形 `g[Arena.insert node (ref mut g)].value` は `g` の借用が先行するため `E1014` です）。`h1@[g].value = h2@[g].value + 1` も借用競合なしで成立します。組み込みの配列・`Vec`・リスト・文字列の要素を場所のまま使う位置（代入の左辺・複合代入・`ref`・`ref mut`、および非 `Copy` の要素の読み取り）では、要素をプレースに保つためにコンテナをキーより先に貸します。そこで、評価順が観測されうる組み合わせを次のように扱い、順序を入れ替えて評価することはありません。(a) コンテナが変数・そのフィールド・不変の束縛が持つ参照の参照外しのときは受理し、キーの式がそのコンテナを変更する場合は `E1014` です。(b) それ以外のコンテナ（`let mut` の参照の参照外しのようにキーが付け替えうるもの、関数呼び出しやブロックを含む式、それらを含む入れ子の添字）は `E1005`（`postfix_at_place_order`）で拒否します。評価順が観測されない組み合わせ、すなわちキーが定数または不変の `let` の局所だけを読む式（フィールド・長さ・組み込みの整数と真偽値の演算を含む）であるとき、およびキーとコンテナの両方が作用のない読み取り（コンテナは変数・フィールド・参照外しと、作用のないキーによる添字の連鎖）であるときは、(b) のコンテナでも受理します（`j@[i@[rows]] = v`、`k@[rows[i + 1]] = v`）。拒否されたときは、キーを不変の `let` に束縛してから `k@[...]` と書きます（`Copy` の要素を値として読む検索、`Arena`・`Map`・`HashMap`・利用者定義の `Index` 系インスタンスにはこの制限はありません）。
- **`key?@[container]` の意味**: `key` を先に 1 回評価します（`Copy` のキーは値として、非 `Copy` の場所式のキーは共有借用として保持します）。`key` が `Maybe<K>` 型で `None` の場合は、**`container` を評価せずに** `None` を返します。`Some k`（または非 `Maybe` 型の `k`）の場合にのみ `container` を評価し、`container` が `Maybe<C>` 型で `None` なら `None`、それ以外は `container?[key]` と同一の安全な検索（`Arena`・配列・固定長配列・`Vec`・リスト・`Map`・`HashMap`。結果の型と平坦化も同一）を行います。

#### オプショナルパイプライン（`|?>`）とパイプトピック（`$`、A57・A58）

`lhs |?> rhs` は、`Maybe` を短絡伝播するパイプラインです。`$` は、パイプラインの段（`|>` または `|?>`）の右辺の中で、その段へ流れてきた値を指します。どちらもクロージャを生成せず、インライン展開されます。

```text
list?[h1]?.next                               // Maybe<Arena.Handle<Node>>
    |?> list?[$]?.next                        // $ は前の段のハンドル
    |?> list?[$]?.value                       // Maybe<i64>
Maybe.Some "4" |?> parse_digit |?> (\n -> n + 8)  // 関数のみの段は最終引数に適用
10 |> Int.max $ 3                             // 通常パイプラインでも任意の位置へ渡す
7 |> ($ * $)                                  // 左辺は 1 回のみ評価される
name |> pad $ name.length                     // 不変プレースの左辺はムーブせず借用可能（A58・A59）
```

- **字句と優先順位**: `|?>` は 3 文字が連続する単一トークンで、`|>` と同じ順位 1・左結合です（`a |> b |?> c |> d` は `((a |> b) |?> c) |> d`）。行頭の `|?>` は `|>` と同じく直前行の式を継続します。`$` は 1 文字のトークンで、一次式として `$.field`・`$?.field`・`$[i]`・`$?[k]`・`$@[list]`・`f $ y` のように後置演算子や関数適用と組み合わさります。文字列補間 `$"..."`・`u8$"..."` は従来どおり単一トークンです。`$0` のような番号付きプレースホルダーは存在せず、`E0002`（`'$0' is not a numbered placeholder; write '$' for the current pipeline value`）となります。
- **`$` のスコープ**: `$` は、それを右辺に含む最も内側の段に属します。入れ子の段 `inner_lhs |> inner_rhs`（`|?>` も同様）では、`inner_rhs` 内の `$` は内側の段、`inner_lhs` 内の `$` は外側の段を指します（`5 |> ($ + 1 |> sub $ 2)` の最初の `$` は `5`、2 番目は `6`）。右辺内で左辺の根と同名の局所束縛（`\s -> ...`、`let s = ...` 等）が導入されても `$` は遮蔽されず、外側の左辺を指し続けます。ラムダ式やローカル `let rec` の本体から捕捉することも可能です。どの段の右辺にも属さない `$` は `E1005`（kind `pipe_topic_outside_pipeline`、`'$' can only be used on the right-hand side of '|>' or '|?>'`）です。
- **`lhs |> rhs` と `$`**: 右辺がこの段の `$` を含まない場合は、従来の `|>` と構文木・評価順序・生成コードのすべてが同一です（最終引数への適用）。含む場合は、`lhs` の種類に応じて次の 2 つの段のいずれかになります（A58・A59）。どちらの段でも、`lhs` の式が持つ作用は 1 回のみ発生します。
  - **場所の段**: `lhs` が不変の場所であり、その型が非 `Copy` のとき、段は合成局所を束縛せず、`$` は `lhs` の場所そのものを指します。不変の場所とは、不変の局所（`let`、仮引数、パターン束縛、`for` の要素束縛。不変束縛 `let r: ref mut T` 自身を含む）を根とし、フィールド参照（`.field`）、共有参照 `ref T` の参照外し、`Rc<T>`・`Arc<T>` の読み取り参照外し、および共用体ペイロード射影のみを 0 回以上経由した場所式です（`s`、`bag.label`、`r: ref Bag` の `r.label`、`rc: Rc<Bag>` の `rc.label`）。型変数など `Copy` と確定していない型は非 `Copy` として扱います。`$` の型は `lhs` と同一で、`ref` は付与されません。所有権と借用は、`$` を書いた各位置に `lhs` を記述した場合と同一に決まります（読み取り仮引数へ渡せば共有借用、不変束縛 `let r: ref mut T` を `ref mut` 仮引数へ渡せば再借用、`own` 仮引数や値位置ではムーブ、二重ムーブは根の変数名を示した `E1012`）。段そのものはブロック値の式（非プレース）であるため、`len (s |> $)` は `s` をムーブし、`ref (s |> $)` のスコープ外脱出は `E1013` です。
  - **束縛の段**: 上記以外の `lhs`（関数呼び出し結果・リテラル・添字・単一式ブロック `{ s }` 等の値、`Copy` の場所、`let mut` 変数を根に持つ場所、排他参照 `ref mut` の参照外しを経由する場所 `m.label`）は `{ let $ = lhs; rhs }` として `lhs` を不変の局所 `$` へ束縛してから `rhs` を評価します（非 `Copy` の `let mut` 変数はムーブされ、一時値の二重ムーブ診断は `'$'` を示します）。
  - **場所の段の破棄と捕捉**: (1) **破棄（Drop）の時点**: 場所の段（`|>`・`|?>`）で右辺が消費しなかった値（`Drop` 実装、`Rc`・`Arc` の参照カウント、借用を保持するガード値等）は、通常の呼び出し `f s` や `m?.count` と同じく左辺変数の**スコープ末尾**（または `return`）まで生存します。段の終端で破棄・解放したい場合は、`own` 仮引数へ渡すか、単一式ブロックで値化して `{ s } |> rhs`・`{ m } |?> rhs` と記述します（ラムダ式本体の先頭 `\s -> { s } |> rhs` でも同様に後続の演算子・パイプラインと単一式を形成します。GA01）。(2) **捕捉**: 右辺の再利用可能なラムダ式・`tzroutine { }`・コンピュテーション式の本体が `$` を使用すると、場所の根の変数を捕捉します（`Copy` の根 `r: ref Bag` は複製捕捉、非 `Copy` の所有変数は環境へムーブ。`bag.label |> (\extra -> len $ + extra)` でフィールドのみをムーブしたい場合は `{ bag.label } |> (\extra -> len $ + extra)` と記述します。ローカル `let rec` は外側変数を借用します）。
- **`lhs |?> rhs`**: `lhs` を 1 回評価します。`lhs`（参照・`Rc`・`Arc` の読み取り自動参照外しの後）は `Maybe<T>` 型でなければなりません（それ以外は `E1003`、`expected Maybe<'a> before '|?>', found ...`）。`Maybe.None` なら `rhs` を評価せず `Maybe.None` に短絡します。`Maybe.Some v` なら `$` をペイロードに対応させて `rhs` を評価します。右辺がこの段の `$` を含まない場合は `$ |> rhs`（`rhs` の最終引数への適用）です。
  - **借用と所有（A57・A58）**:
    1. **所有の不変 `Maybe<T>` プレース（非 `Copy` の `T`）**: 自動参照外し前の `lhs` が `Maybe<T>` 型の不変かつ非ビューの局所（`let m`・`own` 仮引数、および入れ子の `|?>` によるそのペイロード場所）で `T` が非 `Copy` のとき、段の入口で `lhs` をムーブせず、`Some` 側で `$` をペイロードの場所（型 `T`、`ref` なし）として解決します。右辺が読み取り・共有借用・`ref mut` 再借用・ローカル `let rec` 借用のみを行う場合（`m |?> count_of`、`m |?> pad_bag $ 10`、`m |?> $.count`、`first |?> $.next |?> $.value` 等）は `lhs` はムーブされず後続でも使用できます。`m |?> (ref $.label)`（または `Maybe` フィールドに対する `m |?> (ref $.opt)`）は `lhs` を共有借用した `Maybe<ref R>`（平坦化時は `Maybe<ref U>`）を返します（スコープ外脱出は `E1013`、借用生存中の競合は `E1014`）。一方、`own` 仮引数や値取り出し（`m |?> take_bag`、`m |?> $`、`m |?> $.label`）では従来どおり所有型（`Maybe<T>`・`Maybe<FieldTy>` 等）を返し、該当ペイロードまたはフィールドをムーブ済みにします（後続使用や二重ムーブは根の変数名を示した `E1012`）。
    2. **参照・共有ポインタ・部分場所・要素ビューの借用**: `lhs` を参照・`Rc`・`Arc` 越しに読む場合（`ref Maybe<T>` 引数、`(ref m) |?> ...`）、フィールドや配列 / `Arena` 要素である場合（`bag.label |?> ...`、`xs[0] |?> ...`、`g[h].name |?> ...`）、および `for m in maybes` 等の読み取り専用ビュー局所である場合は、`?.` のレシーバと同様に借用対象となり、`T` が非 `Copy` なら `$` は `ref T` です（`own` 引数へ渡すと `E1012`）。
    3. **値・`let mut`・`Copy` ペイロード**: 関数結果や `{ m }`、`let mut` 変数、および `T` が `Copy` と確定している `Maybe<T>` は段の入口で値として受け取り、`$` は `T` です。
  - **結果の型**: `rhs` の型が `Maybe<U>`（またはその共有参照 `ref Maybe<U>`）なら二重包装せず自動平坦化し、それ以外の型 `R` なら `Maybe.Some` に包んで `Maybe<R>` とします。`rhs` が、参照・`Rc`・`Arc` を経由して到達する非 `Copy` の場所式（借用した `$` の `$.label`、`Rc` ペイロードの `$.next` 等）の場合は、`?.field` と同じく借用を保持した `Maybe<ref R>`（場所式の型が `Maybe<U>` なら `Maybe<ref U>`）となります。`$` 自体と、所有している `$` のフィールドは値として扱われるため、`m |?> $` はペイロード型を維持します（`Maybe<Rc<T>>` は `Maybe<Rc<T>>` のまま。借用した `Maybe<Maybe<U>>` は平坦化により `Maybe<ref U>`、`U` が `Copy` なら `Maybe<U>`）。
- 段の式は、`container?[key]` 等と同じく `ref`（読み取り）仮引数の実引数に直接記述できます（`Maybe.is_some (m |?> f)`）。`Result` には適用されません（`Result { let! ... }` を使用します）。`tsuzuri fmt` は `|?>` を `|>` と同一規則で整形し、`$` と後置演算子の隣接を維持します。

#### 固定長配列 `[T; N]`

固定長配列の型は `[T; N]` で表記し、長さ `N` は型の一部です（`[f64; 3]` と `[f64; 4]` は別の型です）。
`N` には接尾辞のない 10 進整数リテラル、コンパイル時に非負整数へ評価される `i64` 型の `const` 定数（`const SIZE: i64 = (1 <<< 11) + 294` のような算術・ビット演算・他の `const` 参照・`const def` 呼び出しを含みます）、括弧付きの定数整数算術式（`[ubyte; (HEADER_LEN + 16)]`、`[ubyte; (N + 4)]`）、または後述の長さパラメーターを書きます。括弧なしの符号・接尾辞付きリテラルは `E0002`、負の値へ評価される定数・定数式や `i64` 以外の定数は `E1005`、定数式評価中のゼロ除算等のトラップや循環参照は `E1026`、65,536（`MAX_FIXED_ARRAY_LENGTH`）を超える要素数または値レイアウト上限（`MAX_VALUE_BYTES` = 64 KiB）を超える型は `E1010` です。
固定長配列はタプルと同じく要素を値の中に直接持つ値型で、ヒープを確保しません。要素型が Copy なら固定長配列も Copy で、そうでなければ move され、破棄時には添字の昇順で要素を解放します。値の大きさは要素の実寸ストライド（`ubyte` は 1 バイト、`i32u` は 4 バイト、`i64` は 8 バイトなど）の `N` 倍で、型のレイアウト上限（64 KiB、`E1010`）およびフレーム上限（`MAX_FRAME_BYTES` = 64 KiB）の対象です。

```text
const HEADER_LEN: i64 = 16
const TABLE_LEN: i64 = (1 <<< 11) + 294

def sum3 :: [f64; 3] -> f64 = \v -> v[0] + v[1] + v[2]

let point: [f64; 3] = [1.0, 2.0, 3.0]
let table: [i32u; TABLE_LEN] = FixedArray.init (\i -> i as i32u)
let padded: [ubyte; (HEADER_LEN + 8)] = FixedArray.init (\_ -> 0)
let total = sum3 point            // point は Copy なのでこの後も使える
```

配列リテラル `[a, b, c]` は、期待型が `[T; N]` の文脈（型注釈、引数、戻り値、フィールド）では固定長配列になり、要素数が `N` と異なると `E1003` です。期待型のないリテラルは従来どおり `[T]` で、`new` を付けたリテラルを `[T; N]` として使うと `E1005` です。
`FixedArray.init f` は `f 0` から `f (N - 1)` までを昇順に 1 回ずつ呼んで固定長配列を作ります。長さは期待型から決まり、決まらないと `E1015` です。
添字による読み取り `values[i]`、`.length`（常に `N`）、非 Copy 要素の借用 `ref values[i]` は可変長の配列と同じ規則で、範囲外の添字はトラップします。範囲内と分かる定数の添字では境界検査を省きます。
名前付きの固定長配列（束縛、フィールド、参照外し）からは `ref values[a..b]` で `ref [T]` の共有スライスを作れ、`ref [T]` を受け取る関数へ渡すと配列全体の共有スライスに変換されます。可変の固定長配列（`let mut` の束縛、可変フィールド、`ref mut [T; N]` の参照外し）からは同様に `ref mut values[a..b]` で `ref mut [T..]` の排他スライスを作れ、`ref mut [T..]` を受け取る関数（`Array.write`・`Array.at_mut`・`Array.try_at_mut` など）へ渡すと配列全体の排他スライスに変換されます（A41・A51）。`let mut` の束縛へ全体を代入でき、2027 以降は可変な所有者・排他参照からの添字代入および要素単位の排他借用 `ref mut values[i]` も使えます。一時値のスライスは `E1005` です。
固定長配列は列挙できないので `for x in values` は `E1005` で、`for i in 0 .. values.length - 1` と添字で走査します。パターンによる分解は `E1020` です。

レコード、union、型エイリアスは、山括弧の中で `const N: i64` を宣言して長さをパラメーターにできます（`record Grid<'a, const N: i64> { cells: [['a; N]; N] }`）。使用側では型引数の位置に長さ（整数リテラル、`i64` 定数、括弧付き定数整数式、外側の長さパラメーター）を書きます（`Grid<f64, 4>`、`Grid<f64, (N * 2)>`）。
関数の型注釈に現れる未宣言の名前の長さ（`def sum :: [i64; N] -> i64`）は暗黙の長さパラメーターで、型変数 `'a` と同じく呼び出しごとに引数の型から推論され、具体的な長さごとに特殊化されます。本体では `values.length` が定数になります。
型宣言の中で宣言されていない長さの名前と、重複または未使用の長さパラメーターは `E1024`、長さを書く位置の型名や型を書く位置の長さは `E1004`、`const N` の型が `i64` でない宣言は `E0002` です。

### Vec

`Vec<T>` は、動的な要素追加が可能な所有権付きの可変長バッファ型であり、常に非 Copy 型として扱われます。インスタンスの生成には `Vec.empty()`、事前確保を行う `Vec.with_cap count`、配列・列・リストからの `Vec.of_array`・`Vec.of_seq`・`Vec.of_list` を使用します。
`Vec` モジュールは、.NET の `List<T>` のメンバー（コンストラクター、`Capacity`、`Count`、インデクサーを含む）に、同じ名前（snake_case）の関数で対応します。`AsReadOnly` だけは、共有借用 `ref values` が代わりです。引数は .NET の順に並べ、**`Vec` は最後の引数**です（`Vec.insert index item values`、`Vec.index_of_range item index count values`）。F# の `List` や `Array` と同じ形なので、`|>` と `>>` でつなげられ、前の引数が同じ `Vec` を借りて計算することもできます（`Vec.insert (Vec.len (ref values)) item values`）。
`Vec.len`、`Vec.cap`、`Vec.is_empty`、`Vec.get`、`Vec.at`、`Vec.clone`、`Vec.iter`、`Vec.as_slice`、および検索・走査・複製の関数（`index_of`、`contains`、`find_index`、`exists`、`bsearch`、`each`、`convert_all`、`get_range`、`copy_to` など）は共有借用参照を受け取り、
`push`・`add`・`insert`・`remove_at`・`reverse`・`sort` などの更新操作は所有する Vec インスタンスを消費して更新後の新しい Vec インスタンスを返却します。`remove` と `remove_all` は結果との組 `(Vec, bool)`・`(Vec, i64)`、`pop` はタプル `(残りのVec, Maybe<末尾要素>)` を返します。
`Vec.get`、`clone`、および要素を値で受け取るコールバックの関数（`find_index`、`exists`、`sort_with`、`remove_all`、`get_range` など）は要素型に対して `Copy` 制約を要求します。関数名の末尾に `r` を付けた形（`find_indexr`、`existsr`、`sort_withr`、`remove_allr`、`containsr` など）は要素や探す値を借用するので、`Copy` でない要素にも使えます。`_from` と `_range` を付けた範囲指定の関数は、値で受ける形だけです。
`push` は末尾への要素追加（`add` と同じ）、`reserve` は追加要素数分の容量事前確保、`truncate` および `clear` は削除された余剰要素を先頭から順次解放しつつ既存バッファ容量を保持します。
`Vec.fill value values`（`Copy<T>`）は長さと容量を維持したまま全初期化済み要素を `value` で上書きし（`Array.fill` 経由のバルク／`memset` 経路へ下降）、`Vec.resize length value values`（`Copy<T>`）は既存容量を再利用しつつ長さを `length` へ合わせます（縮小時は切り詰め、伸長時は `value` を末尾追記、負の長さはトラップ）。所有値 `Vec` や `PriorityQueue` をレコードにまとめて線形スレッディング（`own Scratch -> (Result * Scratch)`）し、`Vec.clear`・`Vec.fill`・`Vec.resize`・`PriorityQueue.clear` で再利用することで、`ref mut` や破壊的ループを用いずに再確保ゼロの純粋関数型スクラッチ／エポック状態管理を記述できます。
`set` および `swap` は既存インデックス要素の安全な更新および交換を行います。
`at` は要素への共有借用参照を返し、範囲外アクセスの場合は安全にトラップします（`get` は範囲外に対して `None` を返します）。
インデックス添字アクセスおよび `for` ループによる走査にも対応しており、非 Copy な要素は借用参照として安全に取り扱われます（要素への排他参照は関数 `Vec.at_mut` で得ます。添字の形の排他借用 `ref mut values[i]` はありません）。
`Vec.extend_slice items (ref mut values)` は、スライス `items: ref [T]` の要素を `Vec` の末尾へその場で複製します（`Copy<T>` が必要です。容量は `add_range` と同じ規則で増え、複製に clone の要らない要素（数値と、それだけからなるレコード・タプルなど）は容量の確保の後の `llvm.memcpy` 1 回です）。`add_range` と `insert_range` もスライスから直接複製し、一時配列を確保しません。容量が足りていれば、これらはヒープを 1 回も確保しません。
`Vec.extend_from_within start count (ref mut values)`（C16）は、同じ `Vec` の初期化済みの要素 `[start, start + count)` を末尾へその場で複製します（`Copy<T>` が必要です）。範囲は要素の内側に限られ（`0 <= start`・`0 <= count`・`start + count <= length`）、範囲外なら、どの要素も容量も変えずにトラップします（`index out of bounds`）。検査は和を作らず符号なしの比較で行うので、負の値や `i64` の折り返しが範囲内に見えることはありません。`count` が 0 なら（`start == length` も含め）何もしません。容量は `add_range` と同じ規則で拡張され、複製は拡張後のバッファから読みます（再確保で解放された旧バッファは読みません）。複製元と複製先は重複しないので、clone の要らない要素は `llvm.memcpy` 1 回、容量が十分なら確保は 0 回です。LZ77 の後方参照（距離 `d`・長さ `n`）は `Vec.extend_from_within (Vec.len (ref out) - d) n (ref mut out)` と書けます（前の引数は同じ `Vec` を読めます）。`n > d` の重複する一致は、最大 `d` 個ずつ繰り返して呼びます。
所有値版の `Vec.extend_within start count values`（`Copy<T>`）は非重複範囲（`start + count <= length`）を `Vec.__extend_from_within` へ直結し、重複範囲（`start < length` かつ `start + count > length`）では 1 回の容量確保後に倍増 `Vec.__extend_from_within` コピーで順次 1 要素複製と厳密に同一の周期パターンを生成します。また `Vec.push_n count value values`（`Copy<T>`）は 1 回の容量確保の後に `value` を `count` 回追記します（負数はトラップ）。
`Vec.as_slice (ref values)` は初期化済みの要素 `[0, length)` を共有スライス `ref [T]` として、`Vec.as_mut_slice (ref mut values)` は排他スライス `ref mut [T..]` として、複製なしで貸します（`Array`・`Simd`・`Net` のスライスを受け取る関数へそのまま渡せます。`as_mut_slice` は長さも容量も変えません）。`Vec.at_mut index (ref mut values)` は 1 要素への排他参照 `ref mut T` を返し、範囲外の添字は `at` と同じくトラップします（`deref` で書き換えるほか、入れ子の `Vec` を `Vec.push_mut x (Vec.at_mut i (ref mut rows))` のようにその場で伸ばせます）。
C23 では `ref mut Vec<T>` をムーブせずインプレースに縮小・容量調整する操作も提供されます。`Vec.pop_mut (ref mut values)` は末尾要素の所有権を `Maybe<T>` として取り出し（空なら `None`、容量維持）、`Vec.clear_mut (ref mut values)` は全要素を解放して長さを `0` にし（平たい要素型では要素ループなしの長さに `0` を格納する 1 命令へ下降、容量維持）、`Vec.truncate_mut length (ref mut values)` は長さを `length` 以下へ縮めて余剰要素を解放します（負数はトラップ、平たい要素型はループなし）。`Vec.reserve_mut additional (ref mut values)` および `Vec.grow_mut capacity (ref mut values)` はそれぞれ `reserve`・`grow` と同一の容量拡張規則・`AllocationSize` トラップ条件でバッファ容量をインプレースに確保します。`Vec.pop_mut` が返す `Maybe<T>` は取り出した要素が保持していた借用（contents loan）のみを引き継ぎ、`Vec` 自体への排他借用は呼び出し終了時に解除されます。
これらが返す参照は `Vec` 全体を借用するので、参照が生きている間の `push`・`extend_slice`・`reserve`・`clear`・move などの再配置や競合するアクセスは `E1014`、`Vec` より長く生きる参照は `E1013` です。同じ `Vec` のスライスを `extend_slice`・`add_range`・`insert_range` に渡すことも `E1014` で、自身の要素を追記するときは `Vec.extend_from_within` を使います（`Vec.clone` で作った複製のスライスも渡せます）。要素が借用を持つとき（`Vec<ref T>`）、`extend_slice`・`add_range`・`insert_range` はスライスの要素が持つ借用を `Vec` のオーナーに残し、スライス自体の借用は呼び出しで終わります。`at_mut` を通した書き込みは `Vec` への格納として追跡されます（A31）。`extend_from_within` は同じ `Vec` の要素を複製するだけなので、`Vec` のオーナーが持つ借用の集合は変わりません。

.NET が例外を投げる場面（範囲外の添字、負の個数、`Vec` の外に出る範囲、長さより小さい `set_cap`、足りない書き込み先の配列など）は安全にトラップします。.NET が `-1` を返す検索（`index_of`、`find_index` など）と、二分探索の補数（`-1 - 位置`）は同じ値を返します。`find` と `find_last` は、見つからないと `None` を返します。
内部バッファの容量は .NET の `List<T>` と同じ規則（空なら 4、以降は 2 倍、足りなければ必要な個数）で増え、`set_cap`・`grow`・`shrink` の値も一致します。要素数、容量、および合計バイト数の整数オーバーフロー、ならびに負の容量指定は安全にトラップします。
`sort`・`sort_range`・`sort_with` などの並べ替えは安定です（.NET の `Sort` は不安定です）。`Ord` の順に並べる `sort` と `sort_range` は、NaN を他のどの数より前に置きます（.NET の `double.CompareTo` と同じです）。比較関数を渡す形のうち、`sort_with`・`sort_range_with` は `Array.sort_with_mut` で並べるので、要素が `f32`・`f64` のときは NaN を通常の数値の後ろに置き、`sort_withr`・`sort_range_withr` は NaN を特別に扱わず、渡された関数のとおりに並べます。`sort`・`sort_range`・`sort_withr`・`sort_range_withr` はその場で行い、追加の領域を使いません。`contains`・`index_of`・`remove` は `Eq`（`==`）で比べるので、浮動小数点数の NaN は見つかりません（.NET の `Equals` は NaN を NaN と等しいとみなします）。
デストラクタによる破棄や `clone` による複製は実際に初期化済みの要素数（length）のみを対象として実行され、未初期化の余剰容量メモリを読み取ることはありません。`clone` は容量を長さにそろえます（`new List<T>(list)` と同じです）。
`Vec.of_array` および `Vec.to_array` は所有権を持つ内部バッファをそのまま引き渡すため、要素データの無駄なディープコピーは発生しません（ただし、Copy 配列の引数渡しやスタック配置配列のヒープ昇格処理は、言語の通常の所有権規則に従って安全に行われます）。.NET の `ToArray` は複製しますが、`Vec.to_array` は `Vec` を消費します。空の配列が渡された場合は不要なヒープバッファが即座に解放され、空の Vec インスタンスとして正規化されます。
なお、クロージャの内部へキャプチャされた Vec は、クロージャが複製される際に独立した内部スナップショットが安全に作成されます（容量もそのまま複製され、複製した関数は元と同じに振る舞います。容量を長さにそろえるのは明示的な `Vec.clone` だけです）。利用者向けの詳細と例は言語リファレンスの [Vec](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/stdlib/collections/vec.md) にあります。

### Json

std モジュール `Json` は JSON（RFC 8259）の解析と出力、および組み込み型クラス `Encode`／`Decode` による値との変換を提供します。利用者向けの詳細と例は言語リファレンスの [Json](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/stdlib/encoding/json.md) にあります。

```text
record Numeral { text: utf8string }
union Value = Null | Bool of bool | Number of Numeral | Text of string | Items of [Value] | Object of [(string * Value)]
record Error { kind: ErrorKind, offset: i64 }

Json.parse :: ref utf8string -> Result<Value, Error>
Json.to_utf8 :: ref Value -> utf8string
Json.numeral :: ref utf8string -> Maybe<Numeral>
Json.to_i64 :: ref Numeral -> Result<i64, Error>
Json.to_f64 :: ref Numeral -> Result<f64, Error>
Json.encode :: Encode<'a> => ref 'a -> Result<Value, Error>
Json.decode :: Decode<'a> => ref Value -> Result<'a, Error>
Json.serialize :: Encode<'a> => ref 'a -> Result<utf8string, Error>
Json.deserialize :: Decode<'a> => ref utf8string -> Result<'a, Error>
Json.encode_utf8 :: Encode<'a> => ref 'a -> Result<utf8string, Error>
Json.encode_into :: Encode<'a> => ref 'a -> ref mut Vec<ubyte> -> Result<unit, Error>
Json.decode_utf8 :: Decode<'a> => ref utf8string -> Result<'a, Error>
Json.decode_bytes :: Decode<'a> => ref [ubyte] -> Result<'a, Error>
```

- 数値は字句をそのまま保つ `Numeral` です。`parse` は入力の字句を保持し（`1.0E+2` は `1.0E+2`）、`numeral` は字句を検証して複製します。直接書いた不正な `Numeral` は `to_utf8` でトラップします。配列の case は、組み込みの型名 `Array` を case 名に使えないため `Items` です。
- 解析は RFC 8259 に厳密です。BOM、コメント、末尾カンマ、`NaN`、先頭ゼロ、`+1`、`.5`、`1.` は `Syntax`、文字列中の生の制御文字は `ControlCharacter`、未定義のエスケープは `InvalidEscape`、同じ object の重複キー（エスケープを解いた後のコード単位で比較）は `DuplicateKey` です。孤立サロゲートのエスケープは `Text` にそのまま入ります。
- `Error.offset` は入力を不正にした最初のバイトの位置です（`ErrorKind` の `Unsupported of string` は CBOR の復号の種類、`InvalidUtf8` は CBOR の復号とバイト列のプル型パーサの種類です）。一つの入力に複数の誤りがあれば、いちばん前のものを返します。encode・decode・数値変換の `offset` は -1 です。`Display<Json.Error>` は `json: <種類>` と ` at byte <offset>` を出します。
- 出力は空白なしで、キーは格納順、数値は字句のまま、文字列は ECMAScript 2019 以降の `JSON.stringify` と同じエスケープです（孤立サロゲートは `\udxxx`）。`Object` の重複キーは検査しません。
- 入力は 64 MiB（`TooLarge`）、入れ子は 128 段（`TooDeep`、129 段目の `[`／`{` の位置）まで。解析は再帰の前に深さを検査する再帰下降なので、深い入力でもスタックは 128 段で止まります。重複キーの検査は、メンバーが 1 個以下なら行わず、16 個以下ならキーを前のキーと線形に比較し、それを超えるとメンバーの番号をキーで安定整列して（キーは複製しない）$O(n \log n)$ の比較で行います。報告する重複キーとその位置は検査の方式によらず同じで、位置はその object を読み直して求めます（重複のない object は読み直しません）。`Map`／`Set` の decode も要素を文書での位置とともにキーで安定整列してから昇順に挿入するので $O(n \log n)$ で、重複は文書順で前の要素とキーが等しい最初の要素を、その字句で報告します。
- 数値の変換（`to_i64`、`to_f64`、数値の `Decode`）は字句を検査してから `Parse.parse` を一度だけ呼びます。整数型は小数・指数のある字句を `ExpectedType "integer"`、範囲外と 4096 バイト超の字句を `NumberRange` にします。浮動小数点は目的の型へ一度だけ最近接・偶数丸めし、無限大への overflow は `NumberRange` です。
- `Encode`／`Decode` のインスタンスは std の `Json` と利用者のソースにあり（コンパイラの組み込みは[匿名共用体](#匿名共用体)だけで、ペイロードの JSON をタグなしで書き、JSON の値の種類で要素を選んで読みます）、bool、全整数型、`f16`／`f32`／`f64`／`f128`、`d32`／`d64`／`d128`、string、utf8string、`Maybe<'a>`（`None` は `null`）、配列・リスト・`Vec`（JSON の配列）、2〜4 要素のタプル（同じ長さの配列）、`Map`／`HashMap`（すべてのキーが JSON の文字列になれば object、そうでなければ `[キー, 値]` の配列の配列。空のマップは `{}`。decode はどちらも受理し、重複キーは `DuplicateKey`）、`Set`／`HashSet`（配列）、`Json.Value` を扱います。`Map`／`Set` はキーの昇順、`HashMap`／`HashSet` は挿入順に書きます。文字列のキーとそれ以外のキーに別々のインスタンスを置くことは重複規則でできないため、マップの形は encode したキーで決まります。NaN・無限大の encode は `NonFinite`、孤立サロゲートを含む文字列の `utf8string` への decode は `LoneSurrogate` です。数値は `str` の最短表現（`-0`、`1e+7`）で、`JSON.stringify` とは書き方が異なることがあります。
- `to_utf8_pretty indent value`／`encode_pretty indent value` は `JSON.stringify(value, null, indent)` と同じインデント（1 段 `indent` 個の空白、10 で頭打ち、1 未満は空白なし）で書きます。
- `Json.reader`／`Json.next` は AST（DOM ツリー）を構築しないプル型パーサで、`Event`（`ObjectStart`、`KeyToken of Lexeme` など）と、入力のバイト範囲 `Lexeme { start, finish, escaped }` を返します（`token_text`・`token_matches`・`token_numeral` で中身を取り出す）。検査・上限・エラーの種類と位置は `parse` と同じで、重複キーはその object が閉じるか入力が失敗したときに報告します。`Json.writer` と `open_object`／`write_key`／`write_text`／`finish` などは、`,`・`:` を補いながら入れ子と順序を検査する逐次シリアライザ（ライタ）で、誤りは出力のバイト数を位置とする `Syntax`／`UnexpectedEnd`／`TooDeep` です。`Reader`・`Writer` はオペークです。
- `Json.slice_reader :: ref [ubyte] -> Result<SliceReader, Error>`・`Json.next_token :: ref [ubyte] -> ref mut SliceReader -> Result<Event, Error>`・`Json.skip_value :: ref [ubyte] -> ref mut SliceReader -> Result<Event, Error>` は、`utf8string` でなくてよいバイト列を直接読むプル型パーサです（D28）。状態 `SliceReader`（オペーク、Copy）は位置・入れ子の段数・128 段分の object／配列の別を 2 個の `i64u` のビットで持つ値で、`ref mut` でインプレースに更新され、ヒープを確保しません。トークンは `Json.next` と同じ `Event`・`Lexeme` で、エスケープのない文字列と数値は入力の範囲 `ref input[token.start ..< token.finish]` をそのまま借用できます。検査は `parse` と同じ種類・位置で、加えて文字列の中の UTF-8 を RFC 3629 で検査し、整形式の列が許さない最初のバイトの位置で `InvalidUtf8`、列の途中で入力が終われば入力の長さの位置で `UnexpectedEnd` です（文字列の外の 0x80 以上のバイトは `parse` と同じく `Syntax`）。重複キーは検査しません（必要な利用者がキーを照合して判断します）。誤りの後は状態を更新しないので、再度呼ぶと同じ誤りを返します。`skip_value` は次の値（配列・object なら閉じるまで）を同じ検査でスキップしてその最初のトークンを返し、値以外が続く位置（キー、配列・object の終わり、入力の終わり）ではそのトークンを 1 つ読みます。`Json.token_equals :: ref utf8string -> ref [ubyte] -> ref Lexeme -> bool` はエスケープを解いた文字列トークンを UTF-8 の期待値と複製せずに比較して確保せず（真になるのは入力の `start - 1` から `finish` までが正しい文字列リテラルのときだけで、数値トークンや閉じ引用符の手前で切れた範囲は偽。エスケープの有無はトークンの `escaped` ではなく入力から判定します）、`Json.unescape_into :: ref [ubyte] -> ref Lexeme -> ref mut Vec<ubyte> -> Result<unit, Error>` はエスケープを解いた UTF-8 を `Vec<ubyte>` の末尾に追加し、容量が足りれば確保しません（UTF-8 にできない孤立サロゲートのエスケープはその `\` の位置で `LoneSurrogate`、入力の文字列でないトークンはその先頭の位置で `Syntax` で、どちらも `Vec` を変えません）。`Json.reader`／`Json.next` はこのパーサの上で、重複キーの検査のためにキーの範囲を `Vec` に保ちます。
- `Json.encode_utf8`・`Json.encode_into`・`Json.decode_utf8`・`Json.decode_bytes` は、中間の `Json.Value` ツリーを構築せず UTF-8 バイトバッファへ直接シリアライズ／`SliceReader` で直接プルデシリアライズするエントリポイントです（D29）。`Encode` の第 2 メソッド `encode_into :: ref 'a -> ref mut Vec<ubyte> -> Result<unit, Error>` と `Decode` の第 2 メソッド `decode_from :: ref [ubyte] -> ref mut SliceReader -> Result<'a, Error>` を使用し、標準インスタンスおよび `deriving (Encode, Decode)` が両メソッドを直接生成します。
  - `Json.encode_into` は既存バッファ `ref mut Vec<ubyte>` の末尾へ直接追記し、`NonFinite` 等のエラー発生時は呼び出し前の長さへトランザクション的にロールバックします（既存の接頭バイト列と容量を保持）。整数・`bool`・`Maybe`・レコード・共用体・タプル・匿名共用体の `Copy` 構成では、容量確保済みバッファへの `encode_into` および `ref [ubyte]` からの `decode_bytes` の双方でヒープ確保 0 回で動作します。
  - 出力バイト列・エラー種別・オフセット・重複キー検出（既知フィールドはビットマスク、未知フィールドおよびスキップした入れ子オブジェクトも検査）・宣言順フィールドエラー優先度・深さ上限 128・末尾トークン拒否・`InvalidUtf8` 検出は `Json.serialize`／`Json.deserialize`（および `SliceReader` の UTF-8 検証）と完全互換です。
  - 従来の `encode`／`decode` のみを手書き実装した `instance Encode<T>`／`instance Decode<T>` は、型クラスの既定メソッドが自動的に `Value` 経由のアダプタを提供するため、既存コードを変更せず 100% 後方互換で動作します。`dyn Encode` も `encode` と `encode_into` の 2 スロットを保持します。
- std の `Cbor` は同じ `Json.Value` を RFC 8949 の決定的な符号化（最短の引数、長さを前置、値を保つ最短の浮動小数点、符号化したキーの辞書順）で `[ubyte]` に書き（`Cbor.encode`／`serialize`）、JSON のデータモデルに入る CBOR だけを厳密に読みます（`Cbor.decode`／`deserialize`。64 MiB、入れ子 128 段、バイト文字列やタグ 2・3 以外は `Unsupported`、不正な UTF-8 は `InvalidUtf8`）。整数の字句は整数（64 ビットを超えれば bignum）、それ以外の数値は `f64` に一度だけ丸めた値です。
- `deriving (Encode, Decode)` の形は[自動導出](#自動導出deriving)にあります。`Json` を使わないプログラムの生成コードは、std の追加による生成関数の番号の付け替えを除いて変わりません。

### データ並列 API

`Parallel.init length initializer` は並列に初期化された新しい配列を生成し、`Parallel.init_with count shared body` は共有参照 `ref 's`（`Sync<'s>`）を複製せずに各タスクへ貸し出して新しい配列を並列構築し、`Parallel.init_with_worker count shared make_worker step` は実行ワーカーごとに最大 1 回だけ作業状態 `'w` を遅延初期化して `ref mut 'w` を再利用しながら新しい配列を並列構築します。`Parallel.map mapper input` および `Parallel.map_ref mapper input` は共有配列またはスライス参照を受け取って並列要素変換を実行します。
`Parallel.reduce identity reducer input`、`Parallel.sum input`、および `Parallel.fold input`（`Monoid` の instance による還元。下の「逐次との同一と `Monoid`」）は、固定のチャンク分割順序に従って決定論的な並列集約を行います。`Parallel.for_each_chunk size body values` は排他スライスを `size` 要素ずつの互いに素な排他スライスへ分け、各チャンクの開始添字とスライスを `body` へ並列に渡します。これらはすべて同期的な API であり、呼び出し元へ制御が戻った時点で、すべてのチャンクの処理が完全に完了していることが保証されます。

| 提供 API | 型シグネチャおよびトレイト制約 |
|---|---|
| `init` | `Send<'a> => i64 -> (i64 -> 'a) -> ['a]` |
| `init_with` | `(Sync<'s>, Send<'a>) => i64 -> ref 's -> (ref 's -> i64 -> 'a) -> ['a]` |
| `init_with_worker` | `(Sync<'s>, Send<'w>, Send<'a>) => i64 -> ref 's -> (unit -> 'w) -> (ref 's -> ref mut 'w -> i64 -> 'a) -> ['a]` |
| `map` | `(Copy<'a>, Send<'a>, Send<'b>) => ('a -> 'b) -> ref ['a] -> ['b]` |
| `map_ref` | `(Send<'a>, Send<'b>) => (ref 'a -> 'b) -> ref ['a] -> ['b]` |
| `reduce` | `(Copy<'a>, Send<'a>) => 'a -> ('a -> 'a -> 'a) -> ref ['a] -> 'a` |
| `sum` | `(Numeric<'a>, Add<'a>, Copy<'a>, Send<'a>) => ref ['a] -> 'a` |
| `fold` | `(Monoid<'m>, Copy<'m>, Send<'m>) => ref ['m] -> 'm` |
| `for_each_chunk` | `Send<'a> => i64 -> (i64 -> ref mut ['a..] -> unit) -> ref mut ['a..] -> unit` |
| `for_each_chunk_with` | `(Sync<'s>, Send<'a>) => i64 -> ref 's -> (ref 's -> i64 -> ref mut ['a..] -> unit) -> ref mut ['a..] -> unit` |

`init_with` および `init_with_worker` は、`count < 0` でトラップし（`allocation size overflow`）、`count == 0` で空配列 `[]` を返します（コールバックは一度も呼ばれません）。両者とも構築関数（D-59 の対象なしコンストラクタ）であり、`shared: ref 's`（`ref [ubyte]`、`Tensor.View<f64>`、それらのタプルなど。関数値を含む型は所有環境が証明されたものに限る）を同期区間のあいだ複製なしで各タスクへ貸し出します。戻り値 `'a` および `init_with_worker` の作業状態 `'w` はいずれも `Send` かつ借用を含まない所有値でなければならず、`shared` や `ref mut 'w` に由来する借用を戻り値・クロージャ環境・共有ミューテックス等の外部記憶へ脱出させるコードは借用検査で拒否されます（`E1013` / `E1005`）。
`init_with` のジョブ数は $\min(\text{count}, 1024)$ であり、`count \le 1024` の粗粒度チャンク処理では 1 インデックス単位で動的に負荷分散されます。
`init_with_worker` では、実際にインデックスを取得したワーカー（最大 $\min(\text{count}, W)$ 個。ネイティブでは $W = \text{TSUZURI\_MAXPROCS}$、トラップ境界内および既定のシングルスレッド WebAssembly では $W = 1$、`--wasm-feature threads` では $W = \text{ワーカー数} + 1$）が最初のインデックス取得時にだけ `make_worker ()` を 1 回呼び出して非 `Copy` を含む任意の `Send` 型 `'w` を生成し、そのワーカーが担当するすべてのインデックスに対して `step shared (ref mut worker) i` を逐次実行し、全インデックス完了後・呼び出し復帰前に生成済みのすべての `'w` を決定的に `Drop` 解放します。出力配列は常にインデックス順 `0 ..< count` で格納されます。`step` が `'w` を各タスクで初期化し直すスクラッチバッファとして使用する場合は出力が決定的になりますが、前のタスクの残留状態に依存する処理を書いた場合はワーカー割当に依存しうるため、`init_with_worker` は `pure def` では使用できず（`E1029`）、F15 の純粋性報告（`check --report parallel`）の対象外として区別されます。

`for_each_chunk`・`for_each_chunk_with` のチャンク境界は利用者が指定した `size` だけで決まり（最後のチャンクだけが短くなります）、`size` が 0 以下の場合はトラップし、空の入力に対しては `body` を呼びません。`for_each_chunk_with` は同期区間のあいだ読み取り専用の共有借用 `ref 's`（`ref [f64]`、`Tensor.View<f64>`、それらのタプルなど。関数値を含む型は所有環境が証明されたものに限る）を各チャンクへ複製なしで渡します。各 `body` が触れられるのは自分のチャンクだけであり、入力への排他借用はフォーク・ジョインの実行区間内に限定されます。
並列の仕事（ジョブ）は他の並列操作と同じく最大 1024 個で、チャンクが 1024 個を超える場合は各ジョブが連続するチャンクを順に処理します（チャンク番号の範囲は下の分割式の $n$ をチャンク数に置き換えたもの）。そのため `size` が小さくても、コールバックの複製はジョブの数までです。

`map` は各要素を値として複製してコールバックへ引き渡します。Copy 型であっても配列や関数ポインタ値にはディープコピーのコストが伴うため、非 Copy な要素や巨大なデータを扱う際は共有借用で処理する `map_ref` を使用することが推奨されます。
コールバック関数が外部スコープから借用参照を不正にキャプチャしている場合、戻り値に借用参照が含まれている場合、あるいは所有環境を静的に証明できない未知のコールバック関数や関数要素が渡された場合は、コンパイルエラー `E1013` として安全に拒否されます。
現バージョンにおける `init`、`init_with`、`init_with_worker`、`map`、`map_ref`、`reduce`、`for_each_chunk`、および `for_each_chunk_with` は直接の完全適用呼び出しが必須であり、これらの並列プリミティブ自身を高階関数として関数値化したり部分適用したりすることは未対応です。
コールバック引数には、所有環境が静的に証明された通常の関数ポインタ値、部分適用関数、および無名ラムダ式を自由に引き渡すことができます。入力引数 `input` に対する共有借用はフォーク・ジョインの実行区間の内部に完全に限定されます。
引数式はソースコードの記述順序に従って 1 回だけ正格評価され、後続引数の評価に伴う副作用によって先行生成されたコールバックのスナップショットが汚染される心配はありません。

入力データの要素数を $n$ としたとき、空データであればチャンク数 $k$ は 0 となり、それ以外の場合は $k = \min(1024, \lfloor n / 4096 \rfloor + (n \bmod 4096 \neq 0 \ ? \ 1 : 0))$ として決定されます。
チャンク番号 $c$（$0 \le c < k$）の開始インデックスは $\lfloor n / k \rfloor \times c + \lfloor ((n \bmod k) \times c) / k \rfloor$、終了インデックスは同一の計算式で $c$ を $c + 1$ に置き換えた位置となります。
除算は整数の切り捨て除算であり、終了インデックスは範囲に含まれません。このチャンク分割境界は、マシンの CPU コア数やバックエンドの差異によらず完全に決定論的です。
各チャンク内部においては単位元 `identity` の複製から開始してインデックス昇順にローカルな畳み込み（fold）が行われ、すべてのチャンクの処理完了後に呼び出し元スレッドにおいて `identity` を起点としてチャンク順に各部分集約結果（partial）が決定論的に結合されます。
空データが渡された場合は単位元 `identity` がそのまま返却され、`sum` における単位元は対象数値型の正のゼロとなります。非結合的な演算や浮動小数点演算においては、演算順序の相違によって逐次実行の `Array.reduce` や `Array.sum` とわずかに異なるビット結果となる場合があります。
なお、コンパイラが `fast-math`、恣意的な式の再結合、または暗黙の FMA を勝手に有効化することはありません。ネイティブ環境では tzroutine のスケジューラー（[実行バックエンドと失敗](#実行バックエンドと失敗)）、WASM 環境では同一チャンク順序による外部インポート不要の逐次フォールバックが使用されます。
チャンク間における並列処理の開始順序および完了順序は未規定であり、途中で言語トラップが発生した場合の部分結果の即時解放や処理の強制キャンセルは保証されません。

#### 逐次との同一と `Monoid`

標準ライブラリの型クラス `Monoid<'m>`（`std/Monoid.tt`。`empty :: unit -> 'm` と `combine :: 'm -> 'm -> 'm`）の instance が、結合律と単位元の法則（ビットまで同じ）を満たすとき、`Parallel.fold values`（`Parallel.reduce (Monoid.empty ()) (\left right -> Monoid.combine left right) values` と同じ）は、チャンクの分け方によらず `Array.fold_monoid values`（`Monoid.empty ()` から添字の昇順に `combine` を重ねる）とビット単位で同じ値を返します。左単位元で各チャンクと全体の先頭の `empty ()` が消え、結合律で括弧を付け替えられるので、どの境界で分けても同じ式になります（境界の値を使わないので、チャンクの規則が変わっても成り立ちます）。
コンパイラは法則を検査しません。条件は、法則が成り立つこと、途中で `combine` がトラップしないこと（トラップする入力では、トラップすること自体は同じですが、どの要素のトラップが報告されるかは未規定）、浮動小数点を含まないこと、`empty`・`combine` が外から見える作用（出力・共有状態への書き込み・時刻・乱数）を持たないことです。作用を持つと `combine` を呼ぶ回数・順序・組み合わせが `Array.fold_monoid` と違い、結果の値も違いえます。作用は型検査では拒否しません（`check --report parallel` の `parallel_safe` が示します）。
浮動小数点の数（`f16`・`f32`・`f64`・`f128`・`d32`・`d64`・`d128`、浮動小数点のレーンの SIMD。record のフィールド・union の payload・タプル・配列・リスト・`Vec`・`Maybe`・排他スライス `ref mut [T..]` の中身を辿って届くもの）を含む型への `Monoid` の制約は、その制約を作った呼び出し（`Array.fold_monoid`・`Parallel.fold`・`Monoid.combine`）の位置で `E1039`（kind `monoid_float_instance`）です。型変数を含む型でも、浮動小数点がすでに届くもの（`Wrapped<'a> { value: f64, .. }`）は同じです。浮動小数点が型変数からしか来ないもの（`Boxed<'a> { value: 'a }`）は、ジェネリック関数を特殊化して `Monoid` のメソッドのレシーバが決まるところ（その関数の中の `Monoid.combine` などの位置）で `E1039` です。どの呼び出しにも使われない instance の宣言は検査しません。
整数向けの型 `Sum`・`Product`・`MaxOf`・`MinOf`・`BitAnd`・`BitOr`・`BitXor`・`All`・`Any`（中身は `value`）は opt-in の `Monoids` モジュールにあり、`Monoids.Sum` のように修飾して書きます。`Sum`・`Product` は演算子と同じく折り返し、折り返しも結合的なので逐次と同一です。`MaxOf`・`MinOf` の中身は `Maybe` で、空は `Maybe.None`、同じ値なら左を残します。

他の API の保証は表のとおりです。コールバックが純粋（`pure def` と同じ効果の規則で、外界・時計と乱数・並行・共有可変状態・GPU・動的ディスパッチ・利用者の `Drop` に届かない）でなければ、副作用の回数・順序・実行するスレッドは未規定で、複数の要素がトラップするとき、どれが報告されるかも未規定です。

| API | 結果 | 条件 |
|---|---|---|
| `fold` | `Array.fold_monoid` と同一 | `Monoid` の法則と、`empty`・`combine` に作用がないこと |
| `map`・`map_ref`・`init`・`init_with` | `Array.map`・`Array.mapr`・`new [T](n, f)` と同一 | コールバックが純粋 |
| `init_with_worker` | スクラッチ用途では決定的（F15 純粋性報告とは区別） | `step` が前タスクの残留状態に依存しないこと（依存する場合はワーカー割当に依存しうる） |
| `for_each_chunk` | チャンクを先頭から順に処理する逐次のループと同一 | `body` が純粋 |
| `sum`（整数） | `Array.sum` と同一 | 整数の加算は折り返しても結合的 |
| `sum`（浮動小数点） | 決定的だが `Array.sum` と異なりうる | `Array.sum_pairwise`・`Array.sum_kahan` が順序を固定する |
| `reduce` | 決定的 | 結合律と単位元が成り立てば `fold` と同じ |

### GPU Kernel（実験的）

`Gpu` モジュールは、カーネル抽出、CPU 参照実装、WGSL と SPIR-V のシェーダーコード生成、WebGPU と Vulkan 上の実行、実行する場所の自動選択（`Gpu.Auto`）を検証するための実験的実装です。`Gpu.WebGpu`・`Gpu.Vulkan`・`Gpu.Auto` を使わないプログラムに GPU ランタイムがリンクされること、WebAssembly の import が増えることはありません。
デバイス要求 API `Gpu.request Gpu.CpuReference` は常に `Result.Ok Device` を返します。`Gpu.request Gpu.WebGpu` は、言語ランタイムが WebGPU のデバイスを開けたときだけ `Result.Ok Device` を返し、ライブラリ・アダプタ・必要な機能（`shader-f16`）がなければ `Result.Error Gpu.Unavailable` です。`Gpu.request Gpu.Vulkan` は、native のランタイムが Vulkan のデバイスを開けて、プログラムの SPIR-V カーネルが要る機能（`shaderInt64`、厳密な `f32` の float controls と適合プローブ）をそのデバイスが持つときだけ `Result.Ok Device` を返し、そうでなければ（WebAssembly では常に）`Result.Error Gpu.Unavailable` です。`Gpu.request Gpu.Auto` は常に `Result.Ok Device` を返し、バックエンドは `Gpu.init`・`Gpu.map` の呼び出しごとに選ばれます。`Cuda` と `Metal` を要求した場合は一律で `Result.Error Gpu.Unavailable` となります。
明示的に GPU バックエンドを要求したコードに対して勝手に CPU 実装を割り当てて成功扱いに偽装することはありません。`Gpu.Auto` は、その呼び出しの結果が同じ意味を保つ範囲で、どちらで動かすかを測ったコストで選ぶバックエンドで、CPU フォールバックとは別のものです。

`Gpu.Device` および `Gpu.Buffer<'a>` は、外部から内部を覗けないオペーク（内部表現非公開）な非 Copy 所有型です。`Device` インスタンスは各操作に対して共有借用参照経由で引き渡します。
`Gpu.init (&device) count (\index -> index * index)` における `index` は `i32`、`count` は 0 〜 2,147,483,647 の範囲の `i64` 整数です。
`Gpu.map (&device) transform buffer` は入力バッファを消費し、`Gpu.from_array (&device) (&values)` は配列をディープコピーしてバッファを生成し、`Gpu.to_array buffer` はバッファを消費して配列を返却します。
さらに 2 入力要素単位演算 `Gpu.map2 (&device) combine (&left) (&right)`（等長または長さ 1 のスカラーブロードキャスト）、256 レーン完全二分木による決定論的縮約 `Gpu.reduce (&device) identity combine (&buffer)`（空バッファでは `combine` を呼ばず `identity` を返却、1 要素以上では縮約値 `r` に対し `combine identity r` を返却）、および 64×64 レジスタブロック化共有メモリタイル行優先 2 次元行列積 `Gpu.matmul (&device) m k n (&left) (&right)`（16×16 スレッドが 1 スレッドあたり 4×4 出力をレジスタに保持、形状 `[m, k] × [k, n] -> [m, n]`、出力要素ごとに `p = 0 ..< k` を昇順加算、`k == 0` はゼロ行列）と、それぞれの緩和精度版 `Gpu.map2_relaxed`・`Gpu.reduce_relaxed`・`Gpu.matmul_relaxed` を提供します（いずれも D-59 に従い `Buffer` 引数が末尾に位置します）。
CPU 参照バッファの要素型として `i32`、`i32u`、`i64`、`i64u`、`f16`、`f32`、`f64` がサポートされています（`matmul`／`matmul_relaxed` は `Numeric<'a>`）。これらは標準の配列アロケータとデストラクタによって安全に管理されます。バッファは、WebGPU・Vulkan デバイスでもホストの配列のままで、GPU メモリ上に常駐しません。
`init`、`map`、`map2`、`reduce`、`matmul`、`from_array`、および各 `_relaxed` 関数は直接の完全適用呼び出しのみが許可されます。コールバック関数は、既知の静的関数または環境キャプチャを持たない純粋な無名ラムダ式に限定され、スカラー局所変数、ワイルドカード引数（`_`）や型注釈付きスカラー引数を含む無条件単一アームのパターン束縛（ガード・照合テストなし）、算術演算、比較演算、型キャスト、`if` 分岐、および既知の関数の呼び出しのみが許可されます。
ヒープメモリの動的確保、借用参照の生成、ホスト関数の呼び出し、tzroutine、ループ構文、再帰呼び出し、`assert`、複数アームやガード・値照合を伴う `match`、および動的な未知の関数ポインタ値の呼び出しはコンパイルエラー `E1018` となり、カーネル抽出のネスト深度 128、関数呼び出し数 1024、式数 65536 を超過した場合は `E1017` エラーとなります。

`tsuzuri build Kernel.tz --emit wgsl -o kernel.wgsl` コマンドは、エクスポートされた単一引数のスカラー関数から WebGPU 向けの WGSL シェーダーコードを生成します（専用のスタンドアロンプロジェクトとしてビルドし、ターゲットや最適化オプションは指定しません）。
WGSL の厳格な生成パスにおいてサポートされる型は `i32` および `i32u` に限定され、整数間の型変換はビット列を厳密に保持し、ビットシフト量は下位 5-bit でマスクされ、整数の加減乗算はモジュロ折り返し（wrap）としてコード生成されます。除算および剰余演算は、WGSL と Tsuzuri のトラップ仕様の差異を安全に吸収できないため生成が拒否されます。
WGSL にはネイティブな 64-bit 整数型が存在せず、浮動小数点演算においてもハードウェアごとの融合積和（FMA）や非正規化数（subnormal）の扱いに差異が生じるため、64-bit 整数や浮動小数点型に対する厳格な WGSL シェーダー生成は `E1018` エラーとなります（なお、前述の CPU 参照実装における厳密な数値契約は変更されません）。`f32` や `f16` の局所値を持つ `i32` カーネルも、厳格な出力では同じ `E1018` です。
出力される WGSL コードは、ワークグループサイズ `@workgroup_size(256)`、エントリーポイント `map_main` または `init_main`、ならびに `binding(0)` の入力ストレージバッファ、`binding(1)` の出力ストレージバッファ、およびデータ長を格納した `binding(2)` の uniform バッファで構成されます（`init` カーネルでは入力バッファは生成されません）。
`mut` の引数を持つ関数は、WGSL の引数へ代入できないため、本体の先頭で `var local_N: T = param_N;` として引数を同じ番号の変数へ複製します（`mut` の引数を持たない関数の出力は変わりません）。WebGPU の実装（Tint）は文の入れ子が 127 段を超える WGSL を拒否するので、`--emit wgsl`、`--emit wgsl-relaxed`、および `Gpu.init_relaxed`・`Gpu.map_relaxed` の呼び出しでは、関数ごとに入れ子の段数を数え、超えると `E1017` エラーになります。入れ子の `if`、`else if` の各ブランチ、`&&`・`||` の右辺がそれぞれ 2 段を使うので、`else if` の連鎖は 62 本まで、63 本目が `E1017` です。厳密な呼び出しは、CPU 参照ではこの制限を受けず、WebGPU デバイスでは GPU のカーネルを持ちません。

#### 緩い f32・f16 カーネル（relaxed）

GPU 上の浮動小数点は、上記の厳密な `f32` 規則（再結合・暗黙の FMA の禁止、非正規化数・NaN・符号付きゼロの保持）を満たせません。そこで、緩い意味を持つ別名の API と出力種別を用意し、利用者が名前で選んだときだけ使います。厳密な `Gpu.init`・`Gpu.map` と `--emit wgsl` が、緩い意味へ黙って切り替わることはありません。

- `Gpu.init_relaxed :: ref Device -> i64 -> (i32 -> 'a) -> Buffer<'a>` と `Gpu.map_relaxed :: Copy<'a> => ref Device -> ('a -> 'b) -> Buffer<'a> -> Buffer<'b>` は、`Gpu.init`・`Gpu.map` と同じ所有権・借用・`count` の検査を持ち、CPU 参照では `Gpu.init`・`Gpu.map` へ委譲します。違いは、コールバックに緩いカーネルの規則をかけることです。
- `tsuzuri build Kernel.tz --emit wgsl-relaxed -o kernel.wgsl` は、`--emit wgsl` と同じく `export` が一つの専用プロジェクトを受け、`--target`・`-O`・`--cpu`・デバッグ・WASM 機能と併用できません。1 行目に `// tsuzuri-gpu float=relaxed input=<t> output=<t>`（`<t>` は `f16`・`f32`・`i32`・`u32`）を出し、厳格な出力にはこの行がありません。`f16` を使う WGSL は、続く行に `enable f16;` を持ちます。`f32` のリテラルは `bitcast<f32>(<bit 列>u)`、`f16` のリテラルは `f16(bitcast<f32>(<bit 列>u))` で出し、丸めを WGSL の字句解析に任せません。
- 緩いカーネルの型と演算は次のとおりです。バッファの要素（引数と結果）は `f16`・`f32`・`i32`・`i32u`、局所値と呼ぶ関数の引数・結果は `f16`・`f32`・`i32`・`i32u` に加えて `bool`、`f16` と `f32` の演算は単項 `-`・`+`・`-`・`*`・`/`・比較、キャストは `i32`／`i32u` から `f32`・`f16`、`f16` から `f32`、`f32` から `f16`、同じ型、`i32` と `i32u` の間、整数の演算は厳格な場合と同じです。`f64`・`i64`・`i64u`、`bool` のバッファ要素、`f32`・`f16` から整数と `f32` と `f64` の間のキャスト、整数の除算と剰余は `E1018` です（浮動小数点の剰余演算子は言語にありません）。`f16` は `export` できない（`E1008`）ので、`--emit wgsl-relaxed` のルート型にはならず、`f32` のルート内の局所値として現れます。

緩い `f32`・`f16` の数値契約は、この API と出力種別の中にだけ適用します。

1. CPU 参照（`Gpu.CpuReference` のデバイス）は、緩いカーネルも厳密な規則で評価します。結果は `Gpu.map` とビット単位で同じで、native と WASM の `-O0`／`-O3` で一致します。厳密な結果は、緩い規則が許す結果の一つです。
2. `--emit wgsl-relaxed` の shader を GPU で実行した結果は、`a * b + c` を一回丸めの積和へ縮約する、`+`・`*` の結合と順序を変える、非正規化数の入力・中間値・結果をどちらかの符号のゼロへ置き換える、`/` を WGSL の精度（2.5 ulp）で計算する、`i32`／`i32u` から `f32`・`f16` への変換と `f32` から `f16` への変換を隣り合う二つの値のどちらかにする、ことが許されます。
3. 入力・中間値・結果のどれかが NaN・無限大、またはオーバーフローしたとき、その要素の結果は未規定の `f32`・`f16`（比較なら未規定の `bool`）です。トラップはせず、ほかの要素には影響しません。浮動小数点に依存する分岐の選択と、その先の整数結果も変わることがあります。
4. 整数の値と演算は、厳格な場合と同じ意味を保ちます。
5. 同じデバイス・ドライバでも、実行ごとの一致は保証しません。数値の誤差の上限は言語として約束しません。テストの許容誤差は検証用の規約です。
6. 緩いカーネルはトラップしません。
7. WGSL の生成は target に依存せず、WASM の既定出力に import は増えません。

#### WebGPU デバイスでの実行

`Gpu.request Gpu.WebGpu` が `Result.Ok` を返したデバイスでは、`Gpu.init`・`Gpu.map`・`Gpu.init_relaxed`・`Gpu.map_relaxed` を、呼び出し箇所のコールバックから作った WGSL カーネルで実行します。コンパイラは、`Gpu.WebGpu` を使うプログラムに限り、呼び出し箇所（コールバックと、厳密か緩いか）ごとに WGSL を 1 つ作り、実行ファイルに埋め込みます。`Gpu.WebGpu` を使わないプログラムの出力（IR、import、ABI）は変わりません。

1. 厳密な呼び出しは、lane が `i32`・`i32u` で、コールバックが厳格な WGSL に出せるときだけ GPU で動き、CPU 参照とビット単位で一致します。そうでない厳密な呼び出し（`f32`・`f16`・64-bit・`bool` の lane、`f32` などの局所値、除算、127 段を超える文の入れ子を持つコールバック）には GPU のカーネルがなく、WebGPU デバイスで動かすと理由を標準エラーに出してトラップします。CPU 参照や緩い意味へ黙って切り替えることはありません。浮動小数点の GPU 実行は、緩い名前の API だけです。
2. 緩い呼び出しの `f16` は、デバイスが `shader-f16` 機能を持つ場合だけ使えます。`f16` のカーネルを持つプログラムは、`Gpu.request Gpu.WebGpu` の時点で `shader-f16` を要求し、アダプタが持たなければ `Result.Error Gpu.Unavailable` です。
3. 1 回の呼び出しは、ホスト配列の複製、アップロード、実行、完了待ち、読み戻しを行い、デバイスにバッファを残しません。`Gpu.to_array` と `Gpu.from_array` は転送をしません。
4. `Gpu.request` が成功したあとの失敗（シェーダーやパイプラインやバインドグループの作成失敗、メモリ不足、デバイスの喪失、デバイス上限の超過、60 秒以内に終わらない読み戻し）は、理由を標準エラーに出してトラップします。`Result` では返りません。上限は、開いたデバイスの既定の上限（`wgpuDeviceGetLimits`）で、アダプタの上限ではありません。ランタイムはオブジェクトを作るたびにエラーの有無を確かめ、失敗したオブジェクトを使わず、キャッシュにも残しません（wgpu-native は無効なオブジェクトの送信で panic し、プロセスごと異常終了します）。デバイスを失った、または答えなかったあとは、そのデバイスを使いません。
5. native のランタイムは、リンク時の依存なしに、wgpu-native 29 を `dlopen`／`LoadLibrary` で読み込みます。ライブラリがない、`wgpuGetVersion` の主バージョンが 29 でない、必要な関数が足りない、アダプタがない、256 invocation のワークグループが使えない、のどれでも `Unavailable` です。バージョン 0 を返すソースビルドは、`TSUZURI_WEBGPU_LIBRARY` で名指ししたときだけ受け入れます。`TSUZURI_WEBGPU_LIBRARY` は、設定すればそのパスだけを、書いたとおりに試し、空なら WebGPU を無効にします。設定がなければ、macOS では、実行ファイルの実のパス（シンボリックリンクを解決したもの）が `<名前>.app/Contents/MacOS/<ファイル>` のときに限り、まずその `.app` の `Contents/Frameworks/libwgpu_native.dylib` を試します（M12。読み込めればそこで探索を終え、バージョン 0 なら受け入れません）。次に、システムの場所の絶対パス（macOS は `/opt/homebrew/lib` と `/usr/local/lib`、Linux は `/usr/local/lib`・`/usr/lib`・`/usr/lib64` と multiarch の `/usr/lib/<arch>-linux-gnu`、Windows はシステムディレクトリ）だけを試し、ディレクトリのない名前では探しません（作業ディレクトリに置かれたライブラリを読み込まないため）。`TSUZURI_GPU_DEBUG` が空でなければ、`Unavailable` の理由とデバイスでの実行を標準エラーに出します。`.app` の候補のファイルがあるのに読み込めないとき（hardened runtime のライブラリの検証が、別の Team ID で署名したライブラリを拒むときなど）は、その理由（`dlerror()`）も出します。
6. WebAssembly の既定の出力は import を持たず、`Gpu.request Gpu.WebGpu` は `Unavailable` です。`--wasm-feature webgpu`（`wasm32` の object・LLVM IR・WASM だけ。threads、`--wasm-host`、`bindings-js` とは `E2000`）は、`tsuzuri_gpu.open` と、プログラムが使用する操作に応じた `tsuzuri_gpu.run`・`tsuzuri_gpu.run_map2`・`tsuzuri_gpu.run_reduce`・`tsuzuri_gpu.run_matmul` を import します。ホストは JSPI で中断する関数としてこれらを実装し（`src/runtime/webgpu.mjs` の `createGpuImports`）、モジュールの export は `WebAssembly.promising` で呼びます。ホストは `i32` のアドレスを符号なしとして読むので、メモリが 2 GiB を超えるモジュールでも動き、モジュールのメモリの外のバッファは失敗（状態 4）、デバイスの上限超過だけが状態 3 です。
7. ランタイムのプロセスあたりのデバイスは 1 つで、複数スレッドからの呼び出しは直列に実行されます。

プロトタイプ実装として同梱されている Node.js 向けランタイム `src/runtime/webgpu.mjs` の `createWebGpu(gpu, { features })` は、WebGPU アダプタを明示的に要求し（`features` で `shader-f16` などを要求できます）、`fromArray`、`init`、`map` の実行結果バッファを GPU デバイス上に保持し、`toArray` が呼び出されたタイミングで初めて GPU から CPU ホストメモリへの同期読み出しを実行します。
`map` や `toArray` はホストバッファを 1 回だけ消費し、GPU コマンドキューの完了後に古いバッファを破棄します。デバイス制限の超過や実行時エラーは JavaScript 例外として返され、CPU 実装への暗黙のフォールバックは行われません（使用後は `close()` を await して GPU リソースを確実に解放します）。
`fromArray` は `Int32Array`・`Uint32Array`・`Float32Array`・`Uint16Array`（`f16` の bit 列）を受け、バッファは要素の種類（`f32`・`f16` か 32-bit 整数）を持ちます。`toArray` は `f32` のバッファを `Float32Array`、`f16` のバッファを `Uint16Array`、整数のバッファを `Uint32Array` で返します。`prepare(source, { float: "relaxed" })` がなければ、緩い WGSL（1 行目の宣言で判定）は拒否されます。カーネルの入力と種類が違うバッファを `map` に渡すと `TypeError` で、そのバッファは消費されません。
具体的な実行例は `examples/gpu/run.mjs` に用意されています。標準の WebGPU バインディングまたはブラウザの `navigator.gpu` を透過的に利用可能であり、Tsuzuri コンパイラ自身に特定の GPU ベンダーの独自ドライバ依存が混入することはありません。

#### Vulkan デバイスでの実行

`Gpu.request Gpu.Vulkan` が `Result.Ok` を返したデバイスでは、`Gpu.init`・`Gpu.map`・`Gpu.init_relaxed`・`Gpu.map_relaxed` を、呼び出し箇所のコールバックから作った SPIR-V カーネルで実行します。コンパイラは、`Gpu.Vulkan` か `Gpu.Auto` を使うプログラムに限り、呼び出し箇所（コールバックと、厳密か緩いか）ごとに SPIR-V 1.3 のモジュールを 1 つ作り、実行ファイルに埋め込みます（`--emit spirv`・`--emit spirv-relaxed` が同じ生成を出します。コンパイラ自身の実装で、LLVM の SPIR-V ターゲットは使いません）。`Gpu.WebGpu` だけのプログラムの出力、どれも使わないプログラムの出力（IR、import、ABI）は、変わりません。

1. 厳密な呼び出しが Vulkan で動くのは、lane が `i32`・`i32u`・`i64`・`i64u`・`f32` で、コールバックが厳格な SPIR-V に出せるときです。結果は CPU 参照とビット単位で一致します。整数の `/`・`%`・`**` と、`f32` の `/`（`OpFDiv` が 2.5 ULP の誤差を許すため）は出せず、`f64`・`f16`・`bool` の lane にはカーネルがありません。カーネルがない呼び出しを Vulkan デバイスで動かすと、理由を標準エラーに出してトラップします。CPU 参照や緩い意味へ黙って切り替えることはありません。
2. `i64` と `i64u` の lane は `shaderInt64` を要し、厳密な `f32` は float controls を要します。要る機能は、プログラムの SPIR-V カーネル全部の和として、`Gpu.request Gpu.Vulkan` の時点でまとめて確かめます。1 つでも欠ければ `Result.Error Gpu.Unavailable` です。
3. 厳密な `f32` のモジュールは、すべての浮動小数点演算の結果に `NoContraction` を付け、`SignedZeroInfNanPreserve`・`DenormPreserve`・`RoundingModeRTE`（幅 32）の execution mode を持ち、`f32` から整数へのキャストは、範囲の比較と `OpIsNan` の選択で CPU 参照の飽和と NaN の規則を再現します。ランタイムは、デバイスが対応する 3 つの float controls と、幅ごとに別の mode を許す独立性を報告し、さらに組み込みの適合プローブを通るときだけ、厳密な `f32` を許します。デバイスの報告は申告で、厳密さの証明ではありません（MoltenVK と SwiftShader で、報告と違う結果を観測しています）。プローブは 27 lane の標本で、通ったあとに残る不一致は、そのドライバの不具合です。プローブの詳細は [Gpu](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/stdlib/numeric/gpu.md) にあります。
4. 呼び出しの流れ（複製、アップロード、実行、完了待ち、読み戻し）と、`request` のあとの失敗がトラップになることは、WebGPU と同じです。デバイスはプロセスに 1 つで、最初に来た要求（明示的な要求か `Gpu.Auto`）が開きます。複数スレッドの実行は、1 回ずつ順に動きます。状態のロックと実行のロックを分けてあり、完了待ちのあいだ取られたままなのは実行のロックだけです（例外は、厳密な `f32` の適合プローブで、最初に必要とした明示的な要求が、状態のロックを持ったまま、プローブの dispatch と、動いている別のスレッドのカーネルの完了を待ちます）。同じ SPIR-V のパイプラインは 256 個まで作り直さず、それを超えるカーネルは、呼び出しごとに作って捨てます。完了待ちに時間切れはなく、デバイスを失ったあとは、そのデバイスを二度と触りません。
5. native のランタイムは、リンク時の依存なしに、Vulkan のローダーを `dlopen`／`LoadLibrary` で読み込み、必要な Vulkan の C API を自前の宣言で呼びます。`TSUZURI_VULKAN_LIBRARY` は、設定すればそのパスを書いたとおりに試し、空なら Vulkan を無効にします。設定がなければ、決まった候補だけを試し、**作業ディレクトリは探しません**（macOS は、実行ファイルの実のパスが `<名前>.app/Contents/MacOS/<ファイル>` のときに限り、まずその `.app` の `Contents/Frameworks` の `libvulkan.1.dylib`・`libMoltenVK.dylib` をこの順に試し（M12）、次に `/opt/homebrew/lib`・`/usr/local/lib` の絶対パス、Windows はシステムディレクトリだけ、Linux は動的リンカーが作業ディレクトリを探さない soname）。`vkGetInstanceProcAddr` を持たないライブラリは読み飛ばして次へ進みます。MoltenVK のような portability 実装のために、インスタンスの `VK_KHR_portability_enumeration` とデバイスの `VK_KHR_portability_subset` を有効にします。`TSUZURI_GPU_DEBUG` が空でなければ、`Unavailable` の理由、デバイスの能力、適合プローブの結果を標準エラーに出します。`.app` の候補のファイルがあるのに読み込めないときは、その理由（`dlerror()`）も出します。
6. WebAssembly には Vulkan のホストがなく、`Gpu.request Gpu.Vulkan` は常に `Unavailable` で、import も増えません。

#### Gpu.Auto

`Gpu.Auto` のデバイスは、`Gpu.init`・`Gpu.map`・`Gpu.map2`・`Gpu.reduce`・`Gpu.matmul`（と各 `_relaxed`）の呼び出しごとに、CPU 参照と Vulkan のどちらで動かすかを選びます。WebGPU は候補ではありません。`matmul`／`matmul_relaxed` では演算量 $O(M K N)$ と転送バイト量 $O(M K + K N + M N)$ を分離して見積もるため、小規模行列は CPU 参照に留まり、十分な規模の行列積は統合 GPU（共有メモリ）上の Vulkan カーネルへ自動オフロードされます。

1. Vulkan が候補になるのは、そのカーネルに SPIR-V モジュールがあり、デバイスがそのカーネルの要る機能（適合プローブを含む）を持ち、デバイスが測った種類（メモリを共有する統合 GPU）で、バッファがデバイスの上限に収まり、パイプラインが作れるときだけです。離散 GPU とソフトウェアの実装は選びません。条件を 1 つでも満たさなければ、CPU 参照が動かします。種類・メモリ・機能・上限の判断は、デバイスが報告する内容だけで、論理デバイスを作る前に行い、合うデバイスがなければ `Gpu.Auto` はデバイスを作りません。デバイスはプロセスに 1 つなので、明示的な要求が先に開いたデバイスが測った種類でなければ、`Gpu.Auto` は使いません（離散 GPU と統合 GPU がある機械で、`Gpu.Auto` が先なら統合 GPU を開き、明示的な要求が先なら離散 GPU を開きます）。
2. 候補の呼び出しを Vulkan に出すのは、転送・同期・呼び出しの固定費を含めたデバイスの見積りが CPU 参照の見積りより小さく、デバイスを開く費用とパイプラインを作る費用（初回の費用）を、CPU 参照で動いた呼び出しが積んだ節約で払えたときです。CPU 参照の見積りに使うカーネルの重みは、1 lane が実行する命令の数の下限です（分岐のないコードは全部、`if` は条件と安いほうのブランチ、`&&`・`||` は左の項だけ数えるので、重いブランチがあっても、安い道で済む lane の多いカーネルをデバイスへ出しすぎません。最大は 2,147,483,647 で、ディスクリプタの欄に収まらないほど重いカーネルも、この値です）。見積りの定数は、1 台のマシンで測った経験則で、他のマシンの保証ではありません（[Gpu](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/stdlib/numeric/gpu.md) と [性能測定](benchmarks.md#vulkan-と-gpuautof09-phase-3)）。`TSUZURI_GPU_AUTO_MIN_WORK` は、この規則を「lane 数 × カーネルの重みが指定の数以上」に置き換えますが、能力・上限・デバイスの種類の確認は省きません。
3. 厳密な呼び出しの結果は、どちらが動かしても CPU 参照と同じです。緩い呼び出しは、Vulkan が動かすと緩い結果になりえます。
4. 準備の失敗（能力の不足、上限、パイプラインの作成）は、その呼び出しを CPU 参照で動かします。呼び出しの途中の失敗（デバイスの喪失、メモリ不足）は、明示的なデバイスと同じようにトラップします。
5. `Gpu.Auto` の判断は、実行中のカーネルを待ちません。CPU 参照に回す見積りはロックを取らず、それ以外の判断も、状態のロックを待たずに試すだけで、取れなければ CPU 参照で動かします。厳密な `f32` のカーネルの判断が最初に適合プローブを要するときも、プローブが要る実行のロックを待たずに試すだけで、別のスレッドのカーネルが動いていれば、プローブを動かさず（結果も記録せず）、その呼び出しを CPU 参照で動かします。プローブは、カーネルが終わったあとの判断が動かします。
6. `Gpu.last_backend ()` は、直前の `Gpu.init`・`Gpu.map`・`Gpu.map2`・`Gpu.reduce`・`Gpu.matmul`（と各 `_relaxed`）を動かしたバックエンドを返します。プロセスで 1 つの値で、最初の呼び出しの前は `CpuReference` です。WebAssembly では、`Auto` は常に CPU 参照です。

#### ウィンドウへの表示（macOS、M12 Phase 2）

`Gpu.surface`・`Gpu.resize`・`Gpu.present` は、`Gpu.Buffer<i32u>` の画素を CAMetalLayer に提示します。描画の一般の API（パイプライン、シェーダー、テクスチャー）ではなく、計算した画素の buffer をコピーするだけです。

```tsuzuri
record Surface   // 不透明。Copy でなく、tzroutine へ移せるが共有できない。破棄でランタイムの surface を解放し、layer の参照を返す
def surface :: ref Device -> own i64 -> own i64 -> ref ObjC.Object -> Result<Surface, Error>
def resize :: own i64 -> own i64 -> ref mut Surface -> Result<unit, Error>
def present :: ref Buffer<i32u> -> ref mut Surface -> Result<unit, Error>
```

1. `Gpu.surface device width height layer` は、`Vulkan`（MoltenVK の `VK_EXT_metal_surface` とスワップチェーン）か `WebGpu`（wgpu-native の `WGPUSurfaceSourceMetalLayer`）のデバイスで、CAMetalLayer の `layer` に `width`×`height` 画素の surface を作ります。`layer` には `extern class` の値を `ObjC.upcast (ref layer)` で渡します。`CpuReference`・`Auto`・`Cuda`・`Metal` のデバイス、surface を作れない実装（拡張がない、形式・用途・提示の方式が合わない）、デバイスの上限を超える大きさ（どちらの辺も 65,536 まで）は `Result.Error Gpu.Unavailable` で、CPU には切り替えません。`layer` が CAMetalLayer でない（実行時に `isKindOfClass:` で確かめます。どのデバイスでも）か、大きさが 1 未満ならトラップします。`Gpu.surface`・`Gpu.resize`・`Gpu.present` は C の heap を確保するので、`@no_alloc` の関数からは呼べません。surface は、生きている間 `layer` の参照を 1 つ持ちます。
2. `Gpu.present pixels surface` の要素は 1 画素で、値は `0xAARRGGBB`（メモリの並びは B・G・R・A。`BGRA8Unorm`）、並びは左上から行ごとです。要素の数が `width * height` でなければトラップします。drawable を 1 つ得て（提示の方式は FIFO で、最大でおよそ 1 フレーム待ちます）画素をコピーし、コピーの完了を待ってから提示します。両方のバックエンドで sRGB の非線形の色空間で提示し、値を変換しません。Vulkan は host から見える staging buffer からスワップチェーンの画像へ `vkCmdCopyBufferToImage` でコピーします。WebGPU は surface のテクスチャーに `CopyDst` の用途がないので、中間のテクスチャー（`wgpuQueueWriteTexture`）から、ランタイムの中の固定の描画のパス（画面全体の三角形 1 つが `textureLoad` で読む）でコピーします。
3. surface が今は提示できないとき（古くなった、失われた、時間切れ、layer の大きさと合わない suboptimal）は `Result.Error Gpu.Unavailable` で、プログラムは `Gpu.resize` してからやり直します。MoltenVK は、layer の bounds と contentsScale から求めた大きさが surface と違うと suboptimal を返します（その画素は提示されます）。wgpu-native 29 は、確かめた範囲では返しませんでした。デバイスの喪失はトラップします。
4. `Gpu.resize width height surface` は、スワップチェーン（WebGPU は surface の構成と中間のテクスチャー）を作り直します。`Unavailable` で終わった後は、resize が成功するまで何も提示しません。大きさが 1 未満ならトラップします。
5. 費用: 1 回の提示で `width * height * 4` byte をホストから GPU へコピーします。`Gpu.Buffer` はホストのメモリにあるので、Gpu で計算した画素は、計算の読み戻しと提示の書き込みで 2 回境界を越えます。性能は測っていません。
6. target: `check` はどの target でも受け入れます。`build`・`run` は macOS だけで、ほかの native の target は `E2002` `platform_unsupported_api`（`--emit llvm` を除く）、WebAssembly は `E2000` `wasm_gpu_surface_unsupported` です。layer を作る Objective-C のコード（`extern class` と `ObjC`）は、それより先に `E1008` になります。権限は `gpu` です。
7. `Gpu.surface` に到達するプログラムだけが、ランタイムを `TZ_GPU_SURFACE` 付きで作り（IR のマーカー `; tsuzuri-gpu: surface`）、Vulkan のインスタンスに `VK_KHR_surface`・`VK_EXT_metal_surface`、デバイスに `VK_KHR_swapchain` を、実装が列挙するときだけ足します。到達しないプログラムのランタイムは変わりません。
   `Gpu.Surface` の破棄は opt-in の std モジュール `GpuSurface`（`std/GpuSurface.tz`）にあり、ソースに `Gpu.surface`・`Gpu.resize`・`Gpu.present` か型の名前 `Surface`（修飾の有無を問わない）が現れたプログラムだけが読み込みます（surface を持つコードは、どれかを書きます。そのため、surface が Copy にならないことは、どれを書いたかによりません）。`Gpu.Surface` は Send で、Sync ではありません（共有の借用もほかのスレッドへ渡せません）。`Gpu.surface` の型にある `ObjC.Object` は、`pinned` の解析を動かしません（プログラムがオブジェクトを持つのは自分の Objective-C の宣言を通してだけで、そちらが数えられます）。
8. 確かめた範囲: Apple M1 Max の MoltenVK 1.4.2 と Homebrew の wgpu-native 29.0.1.1（版 0 を返すので `TSUZURI_WEBGPU_LIBRARY` で名指し）で、ウィンドウに入れない CAMetalLayer に提示し、drawable を読み戻して画素の並びと向きが一致することを確かめました（`tests/gpu_present.mjs`）。ウィンドウに付けた layer、ほかの GPU と OS では確かめていません。

### SIMD 値型

Tsuzuri は、ハードウェア SIMD レジスタに直接マッピングされる以下の明示的な数値ベクトル型を提供しています:
128-bit の `f16x8`、`f32x4`、`f64x2`、`i8x16`、`i16x8`、`i32x4`、`i64x2`、`i8ux16`、`i16ux8`、`i32ux4`、`i64ux2`、256-bit の `f16x16`、`f32x8`、`f64x4`、`i8x32`、`i16x16`、`i32x8`、`i64x4`、`i8ux32`、`i16ux16`、`i32ux8`、`i64ux4`。
また、各レーンごとの真偽値判定を保持するマスク型として、`mask8x16`、`mask16x8`、`mask32x4`、`mask64x2` と 256-bit 用の `mask8x32`、`mask16x16`、`mask32x8`、`mask64x4` が用意されています（`f16x8` の比較マスクは `mask16x8`、`f16x16` は `mask16x16` です）。`f16x8`・`f16x16` はターゲットの capability に応じてハードウェア `<N x half>` 命令、`fpext`/`fptrunc` 変換、または分岐なし IEEE 754 binary16 整数 SIMD 単一丸め経路へと下降し、二重丸めを行わずスカラー `f16` とビット単位で一致します。256-bit の型は同じ型族の lane 数違いであり、以下の API・演算・意味はすべて 128-bit の型と共通です。これらの型はすべて Copy、Send、Capture 型クラスを実装しており、デストラクタによる解放処理は不要です（なお、C 言語互換の公開 ABI に直接エクスポートすることはできません）。
レコード、union、タプル、配列、リスト、およびクロージャのキャプチャ環境内に自由に格納可能であり、値サイズの保守的な見積もりは 128-bit 型が 16 バイト、256-bit 型が 32 バイトです（マスク型の LLVM IR における実際の保持幅はレーン数相当のビット列となります）。256-bit 型の値を格納する領域は 16 バイト境界までしか揃えないため、生成コードはその読み書きに 16 バイト境界だけを仮定します。

```text
let values: i32x4 = Simd.of_lanes4 1i32 2i32 3i32 4i32
let shifted = values + Simd.splat 1i32
let mask = Simd.gt shifted values
assert (Simd.all mask)
Simd.sum_lanes shifted
```

ベクトルの構築には、全レーンに同一のスカラー値をブロードキャストする `Simd.splat scalar`、または個別レーンを指定する `Simd.of_lanes2/4/8/16/32` を使用します。結果となるベクトル型を明示注釈し、レーンの型および要素数を厳密に対応させます。
特定レーンのスカラー値を読み取る `Simd.extract vector index`、および特定レーンを置換する `Simd.replace vector index scalar` は、負のインデックスやレーン数以上の範囲外アクセスに対して安全にトラップします。
`Simd.load (&array) index` は数値ベクトル専用のロード関数であり、すべてのレーンが配列の有効範囲内に完全に収まっているかをロード実行前に厳密に検査したうえで、アライメント非依存の連続読み出しを行います。
`Simd.store slice index vector` は排他スライス `ref mut [T..]` への書き込みであり、同じく全レーンの範囲を書き込み前に検査します。範囲外ならどの要素も書き換えずにトラップし、共有スライスやマスク型は受け付けません。
すべての数値ベクトル型は加減乗算（`+`、`-`、`*`）に対応し、浮動小数点ベクトル型は除算（`/`）、符号付き整数および浮動小数点ベクトル型は単項負符号（`-`）、整数ベクトルおよびマスク型はビット演算（`&&&`、`|||`、`^^^`、`~~~`、および複合代入 `&=`・`|=`・`^=`・`<<<=`・`>>>=`）をサポートしています。
整数レーンでの演算はオーバーフロー時にレーンごとにモジュロ折り返しされ、ビットシフト量は各レーンのビット幅マイナス 1 のマスクによって保護されます（整数ベクトルへの `<<<`・`>>>`・`<<<=`・`>>>=` は同型ベクトルに加え任意のスカラー整数型シフト量も受理します。WASM `simd128` では LLVM WebAssembly バックエンドが 8・16 ビットレーンの可変長論理右シフトや回転で上位ビットを混入させる不具合を避けるため、同型ベクトルの `>>>`・`Bits.ushr` を `@llvm.wasm.swizzle` による 2 の冪表引き・倍幅乗算・右シフト・`@llvm.wasm.narrow.unsigned` の列へ下降させます。整数除算・剰余演算、およびスカラーとベクトルの暗黙の型変換は提供されません）。
比較演算 `Simd.eq/ne/lt/le/gt/ge` は対応するマスク型を返却し、標準の `Eq` や `Ord` インスタンスは定義されていません。NaN に対する等価比較や順序比較は常に `false`、不等比較 `ne` は `true` となり、符号付きゼロ（`+0` と `-0`）は等価として扱われます。
`Simd.select mask yes no` による条件レーン選択、ならびに `Simd.all mask` や `Simd.any mask` による全レーン真偽値判定リダクションが提供されています。
`Simd.all`・`Simd.any` は LLVM の `@llvm.vector.reduce.and`・`@llvm.vector.reduce.or` 1 回へ下降し、AArch64 は水平縮約（`umaxv`・`uminv` など）、x86-64 は `pmovmskb` と比較、WASM simd128 は `v128.any_true`・`all_true` などになります（WASM simd128 の `mask8x32` だけは、LLVM 21〜22 の WebAssembly バックエンドが 256-bit 比較の bitcast を誤って結合する不具合を回避するため、`<32 x i8>` へ符号拡張して 16 レーンずつ `@llvm.wasm.alltrue.v16i8`・`@llvm.wasm.anytrue.v16i8` で縮約し、`and`／`or` で結合します）。`Simd.any (Simd.eq v cr) || Simd.any (Simd.eq v lf)` は短絡評価のため分岐を残すので、1 回の判定にしたいときはマスクのビット演算で `Simd.any (Simd.eq v cr ||| Simd.eq v lf)` と合成します（2 つの形の値は同じです）。
`Simd.to_bitmask mask` は、マスク（`SimdMask<'a> => 'a -> i32u`）のレーン `i` が真なら第 `i` ビットが 1 の `i32u` を返します。レーン数 L（2・4・8・16・32）以上の上位ビットは常に 0 です。レーン番号とビット番号の対応は、全ホスト・WASM（simd128 の有無を問わず）・最適化水準で同一です。`Int.trailing_zeros (Simd.to_bitmask m)` は最初に真となるレーンの番号（全レーン偽なら 32）、`Int.count_ones` は真のレーン数です。トラップ・確保・コピーはなく、`@no_alloc`・`@no_copy`・`@no_trap`・`@terminates`・`pure` の関数から呼べます。生成コードは `bitcast <L x i1> to iL`（L < 32 なら `i32` への `zext`）で、x86-64 は `pmovmskb`・`movmskps` など、WASM simd128 は `i8x16.bitmask` など、AArch64 は定数の重みとの `and` と `addp`／`addv` の数命令、simd128 のない WASM はレーンごとのスカラー比較とシフトです。WASM simd128 の `mask8x32` だけは、LLVM の WebAssembly バックエンドが 256-bit 比較の bitcast を 2 つの `i8x16.bitmask` へ下げる際に上下の 16 ビットを逆に結合する（LLVM 23.1 で確認）ため、半分ずつ `@llvm.wasm.bitmask.v16i8` で求めて結合します。
`Simd.sum_lanes` はレーン 0 を初期値とし、1, 2, ... の昇順で各レーンの値を厳密に加算します（浮動小数点における恣意的な再結合、暗黙の FMA、および fast-math は一切使用されません）。
整数ベクトルの加算はレーンのビット幅で折り返し、トラップしないので、どの順序で加算しても結果はこの昇順の和とビット単位で同一です。この性質により、レーン数 8 以上の整数ベクトル（`i8x16`・`i8ux16`・`i8x32`・`i8ux32`・`i16x8`・`i16ux8`・`i16x16`・`i16ux16`・`i32x8`・`i32ux8`）の和は、native では LLVM の `@llvm.vector.reduce.add` 1 回へ下降します（PR22。AArch64 は `addv`、256-bit は 2 つの半分の `add` の後に `addv`、x86-64 は `pshufd` と加算の数段で、8 ビットのレーンは最後に `psadbw`）。2・4 レーンの整数ベクトル（`i32x4`・`i32ux4`・`i64x2`・`i64ux2`・`i64x4`・`i64ux4`）、浮動小数点ベクトル、および WebAssembly の全ベクトルは、レーン 0 から順に加算する `extractelement` と加算の連鎖のままです。2・4 レーンの連鎖は、ロードしたベクトルをそのまま加算するループを LLVM がループの反復をまたいでベクトル化できる構造を保つためで、WebAssembly は、縮約を展開したシャッフルや加算の木が V8 で連鎖より遅くなる型があるためです。`-O3` では連鎖からも LLVM が多くの場合に同じ水平加算命令を生成するので、生成コードの差は主に `-O0` に現れます。
型システムには組み込みマーカー型クラスとして、すべてのベクトル型を表す `SimdVector`、数値ベクトルを表す `SimdNumeric`、マスク型を表す `SimdMask` が定義されています。レーン型やマスク型を導出するジェネリック API は、呼び出し箇所において具象的なベクトル型が確定している必要があります。
256-bit の演算は `--cpu` の命令セットで LLVM が下げ、AVX2 を使わない x86 や AArch64 では 2 つの 128-bit 演算に分けます。WASM は simd128 指定時に 2 つの v128、それ以外は scalar です。実行時に AVX2 などを選ぶには、関数に [`@cpu`](#cpu-ごとの関数の版cpu) を付けます。
512-bit SIMD ベクトル、gather/scatter 命令、および整数除算は提供しません。

### CPU ごとの関数の版（`@cpu`）

トップレベル関数の `def` シグネチャの直前（`private` や `export` より前）に `@cpu ["avx2", "sve"]` のように CPU の命令セット名の文字列を並べると、native の exe と object（Windows では exe と `--emit shared`）はその関数を命令セットごとにもう一度コンパイルし、実行時に CPU が対応する最新の版を選択します。名前は `"sse4.2"`、`"avx2"`、`"avx512"`（Linux x64・Windows x64）、`"sve"`、`"sve2"`（Linux Arm64）で、ビルド先（`--target`。既定はビルド機）で選択できない名前は無視します。未知の名前、重複、空の並び、`def` 以外への指定は `E0002` です。`cpu` は予約語ではありません。
どの版も同じ型付き IR から生成するため、整数の折り返し、浮動小数点の演算順序、NaN、符号付きゼロ、トラップは変わりません。版ごとに 256-bit ベクトルを渡すレジスタが異なるため、引数と結果は 256-bit ベクトルを（レコード、union、タプル、固定長配列の中を含め）持てず、本体は 256-bit ベクトルを渡す関数値を呼べません（いずれも `E1005`。ジェネリック関数は具体化した型で検査します）。256-bit ベクトルを渡して直接呼ぶ関数は同じ命令セットでコンパイルし、それ以外の呼び出し先は portable 版のままです。
選択は関数ごとに最初の呼び出しで一度だけ行い、テスト用の `TSUZURI_CPU_FORCE` があればその水準以下の同じ系統の版に限定します。x86-64（Linux x64・Windows x64、F21）の各水準で有効化する LLVM ターゲット機能は、実行時 CPUID および OS `XCR0` の全ビットを厳密に検査したうえで選択します（1 ビットでも欠ける CPU では下位水準へフォールバックします）：`"sse4.2"` は `+sse4.2,+popcnt`（`CPUID.01H:ECX[20,23]`）、`"avx2"`（`x86-64-v3` 相当）は `+sse4.2,+popcnt,+avx,+avx2,+fma,+bmi,+bmi2,+lzcnt`（`CPUID.01H:ECX[12,20,23,27,28]`・`XCR0[2:1]=0x6`・`CPUID.07H:EBX[3,5,8]`・`CPUID.80000001H:ECX[5]`）、`"avx512"`（`x86-64-v4` 相当）は `"avx2"` の全条件に加えて `+avx512f,+avx512bw,+avx512cd,+avx512dq,+avx512vl`（`CPUID.07H:EBX[16,17,28,30,31]`・`XCR0=0xE6`）です。これにより `"avx2"` 版と `"avx512"` 版ではビットマスク・可変シフト・ビット計数が `bzhi`・`shrx`・`shlx`・`tzcnt`・`lzcnt`・`popcnt` へ、またそのクローン（およびそこから直接呼ばれる補助クローン）内の `f32`・`f64` の `Math.fma` がハードウェア `@llvm.fma`（`vfmadd*`）へ下降します（`--cpu native` でもビルド機が FMA3 を持つ場合はモジュール全体で `@llvm.fma` へ下降します）。WASM、`--emit llvm`、`--freestanding`、および対応する命令セットのないビルド先（macOS Arm64・Windows Arm64 など）では portable 版だけを生成します。

### 効果の表明（`@no_alloc`・`@no_copy`・`@no_trap`・`@terminates`）

トップレベル関数の `def` シグネチャの直前（`private`・`export`・`const`・`pure` より前、`@cpu` と任意の順序）に `@no_alloc`、`@no_copy`、`@no_trap`、`@terminates` を付けると、コンパイラは関数の**効果の要約**を推論し、属性が禁じる効果がないことを検査します。属性は表明で、型検査・所有権・特殊化・生成 IR を変えません（属性を外した版と IR は 1 byte も同じです）。属性のないプログラムは要約を計算しません。
効果の語彙は `alloc`・`atomic`・`copy`・`debug`・`diverge`・`extern`・`gpu`・`io`・`main_thread`・`net`・`os`・`pinned`・`rc`・`task`・`trap`・`user_drop` の 16 個です（`pinned` は W19、`main_thread` は M09 が足しました。この 2 つはコードが走れるスレッドを表し、`pure` は禁じません。スレッドを固定する境界の関数引数では呼んだ側へ伝わりません。[オペークハンドル](#オペークハンドル)）。要約は、関数の本体の直接の源と、関数の参照（呼び出しでなくても、関数値として渡すだけでも）でたどれる全関数の源の和で、呼び出しグラフの強連結成分は同じ要約を持ちます。
`@no_alloc` は `alloc` と `extern` を、`@no_copy` は `copy` を、`@no_trap` は `trap` と `extern` を、`@terminates` は `diverge` と `extern` を禁じ、たどれない呼び出し（`dyn`、呼び出し元が選べる関数値の呼び出し）はどの属性も破ります。違反は `E1031`（kind は `effect_alloc_in_no_alloc`・`effect_copy_in_no_copy`・`effect_trap_in_no_trap`・`effect_diverge_in_terminates`・`effect_extern_in_attribute`・`effect_unknown_callee`）で、位置は効果の生じる式か、関数（とその中のラムダ）から外へ出る最初の呼び出しです。`related` に呼び出しの連鎖（`via_call`）と属性の位置（`required_by`）が入ります。

- **`alloc`**（最適化の水準に依らない言語の規則）: `new`・確保する組み込み関数・捕捉のあるクロージャの生成・tzroutine の起動・部分適用・文字列の連結と補間・再帰的な union のノード・暗黙の複製（関数値の環境の複製を含む。`f (g f)` の引数の `f` は、`f` を呼ぶまで元の値が要るので、後で使わなくても複製する。`f x (g f)` の `f` は、後で使わなければ複製しない。呼び出すだけの関数値と、捕捉のないクロージャに束縛した局所の複製は除く。引数が代入などを含む呼び出しが先に作る、呼び出し先の関数値の複製（`f ({ k = k + 1; g f } + k)`）も除く）。読み取りコールバックの adapter は名前付き関数参照を渡すときに捕捉を生成しないため `alloc` に含めません。空でない配列・リスト・文字列のリテラルは、読み取りの位置か、その場に留まる不変の束縛の初期化子で、木の大きさが 64 KiB 以下（関数ごとの合計も 64 KiB 以下）なら確保しません。
- **`copy`**: 利用者のモジュールの、長さに比例する暗黙の複製（`W1006` の箇所）。呼び出す関数値の持ち主を、その最初の引数の中で値として使う位置（`s.step (finish s)` の `s`）は、後で使わなくても複製です。`Array.copy`・`List.copy` の明示の複製は含めません。
- **`trap`**: 論理によるトラップ（`assert`、範囲外の添字・スライス、ゼロ除算と符号付きの `MIN / -1`、負の指数、刻み 0 の範囲、負の長さ・負の容量、`@checked`、再送出、トラップしうる組み込み関数）。整数リテラルの除数（`0` と全ビット 1 の符号付きを除く）・小さいリテラルの指数・符号なしの指数・リテラルの刻み・非負の長さ・0 以上と証明できる `Vec.with_cap`／`Vec.reserve`／`Vec.reserve_mut` の容量および `Parallel.init`／`Parallel.init_with`／`Parallel.init_with_worker` の個数（範囲の解析が 0 以上と証明できる式、または要素が 1 バイト以上の長さ式と `2^31` 未満の非負リテラルを合わせて 8 個まで足した式。GB90・GC85）・固定長配列のリテラル添字・`for i in 0 .. xs.length - 1` や `if` の条件（`else` 側の `i < 0 || i >= xs.length` の否定を含む）、`match` の `when` ガード（PR72 Phase 3。後続のアームは除外）で証明できる配列の添字、範囲内と証明できるスライス・`Simd.load`／`Simd.store`・`Bytes` のワードの読み書き（F19・PR15。[配列](#配列連結リストとレコード)の境界検査の省略と同じ解析。ただし関数境界を越える PR72 の入口の事実は `@no_trap` の検査では使用しません）・静的リファインメント（`{ v: T | P }`・`@newtype`・`@refines`・`@returns`）から内蔵ソルバーが証明した範囲内添字・非ゼロかつ非 `MIN / -1` 除数・非負長さ・非オーバーフロー `@checked` 算術（A60）・配列全体の排他スライスへの変換（`ref mut [T..]` を要求する場所の `ref mut values`）は免除します。資源の枯渇と、網羅された `match` は含めません。
- **`diverge`**: `while`、再帰（自己末尾再帰を含む）、外部の事象を上界なしで待つ組み込み関数（入出力の読み、ファイルを開くことと書くこと、`accept`、チャネル、ロック）、および型の上で引数の位置を奇数回通って自分自身の関数型へ戻れる関数値の呼び出しと、関数値を含みうる型の `Arc.new_cyclic`（GC84）。`for` と、配列・リスト・`Vec`・文字列の `for x in` は有界です（構造的な十分条件で、停止性の証明ではありません）。標準出力・標準エラーへの書き込み（`IO.print`・`Debug.print`）は、リーダが止まったパイプで待つことはあっても相手を待つ操作ではないので含めません。
- **関数型の引数**: 属性つきの関数が自分の引数を呼ぶとき、その効果は呼び出し側で検査します。渡した関数の効果が禁じる効果を含めば、その呼び出しが `E1031` です。呼び出し元が自分の引数を渡すなら、呼び出し元にも同じ属性が要ります。不変の別名・部分適用・`if` と `match` の分岐を通した呼び出しは、分岐のすべての関数について直接の呼び出しと同じに検査します。`new [T](n, f)`・`new [|T|](n, f)` の初期化の関数も、`Array.init` と同じく呼び出しです。そのような関数を、呼ぶ引数を渡さないまま値として外へ出す（レコードに入れる・返す・ほかの関数へ渡す・ラムダに捕捉させる）と、後の呼び出しを検査できないので `E1031`（`effect_unknown_callee`）です。
- **利用者の `Drop`**: 値を捨てる関数は、その型の `Drop` の実装の効果を持ちます。本体が使わずに捨てる `own` の引数も含みます。`Channel`・`SendOnly`・`ReceiveOnly`・`DataChannel.Sender`・`DataChannel.Receiver`・`Anchor.Shared`（およびこれらを欄に持つ `Job`・`ErrGroup`）は型引数の値をランタイムのブロックや表に持つため、効果の検査はその型引数もたどります。型が中身を表さない値（関数値・`dyn`・`Once`・`Owned.Function`・`Seq`・`Timer`・`Context.AfterFunc`）を捨てる関数は、プログラムの中に属性が禁じる効果を持つ `Drop` が 1 つでもあれば `E1031` になります（所有の引数はその関数自身の検査にだけ使い、参照の先から得た・上書きした・要素を破棄する値は呼び出し元へも伝わります。GC35 / D-75）。`Anchor.release_shared` はプログラム内のすべての `Drop` へ到達し、関数値を含みうる型の `Anchor.read`・`read_shared`・`update` はどの属性も破ります。
- **配置位置**: `def` 以外・重複・`extern`・式の位置は `E1032`（`effect_attribute_misplaced`・`effect_attribute_duplicate`・`effect_attribute_on_extern`）。ジェネリック関数はインスタンスごとに検査し、インスタンスがなければ警告 `W1008`（`effect_attribute_unchecked_generic`）、`const def` は実行時の本体を検査して `W1008`（`effect_attribute_on_const_def`）です。
- 上限: 1 回の解析（スレッドに固定されるハンドルの検査では全関数、属性の検査では属性の付いた関数から到達する関数）が 65,536 関数または 16,777,216 式を超えると `E1017`（`effect_summary_limit`）です（GD31 / D-75）。
- `tsuzuri doc`・hover は属性を表示し、hover は推論した効果も表示します。`api-diff` は属性を足すのを互換、外すのを互換のない変更とします（関数を受け取りうる引数を持つ関数と、型変数や長さパラメーター（結果の型にだけあるものも）を含む関数に足すのは、呼び出し側の渡す関数や選ぶ型と長さに義務を課すので互換のない変更）。hover の効果は、属性が禁じる効果に限らず、すべての効果を推論した結果です。受け取った関数を呼ぶ関数では、その関数の効果を含めず `(and the effects of the functions it is given)` を添えます。`no_alloc` などは予約語ではありません。
- `@trusted no_alloc` などの性質を持つ `extern` の関数は、その性質の属性の検査で `extern` の源になりません（E15。属性ごとに要約を作り直す）。

### 契約（`@requires`・`@ensures`）

トップレベル関数の本体の最初の行から、`@requires 条件` と `@ensures \r -> 条件` を本体の文と同じインデントで連続して書くと、関数の契約になります（`def f :: T = \x ->`（入れ子のラムダは最も内側。引数は `_`・`()`・分解パターン・型注釈でも書けます。ただし関数の引数にならず関数が返すラムダ、つまり `pure def` の括弧で区切った後の呼び出しの段階の中は `E1033` の `contract_misplaced`）・`fn f x =`・引数のない `def f :: T =` の形。`{ }` の本体（式ブロックで書いた本体。レコード更新 `{ p with x = 7 }` で始まる本体は書けます。GD92）・ガード・ラムダ・ローカル関数・`test`・メソッドには書けず、`const def` の契約も `E1033`）。本体が移動する引数を `@ensures` で読むときは、`@old (式)` で入口の値を取ります（直接読むと `E1012`）。条件と `@old` の式は純粋な `bool`・値の式で（A19 の `pure` と同じ効果を禁じ、確保とトラップは許す）、引数と結果を変えられません（代入・`ref mut`・可変の引数への受け渡し（パイプライン `x |> f` を含む）は、引数の参照を持つ条件の変数（束縛か、`q = p`・`deref q = p` の代入で持ったもの）や、条件分岐・`match`・ブロックが結果にした参照を通しても `E1033` の `contract_writes`。`ref mut` の欄を持つレコードとして `pure` でない関数へ渡すことも同じ）。呼び出し元が選ぶ関数値や、解析が追えない関数値（引数の欄の関数など）を呼ぶ関数の呼び出しは `contract_impure` で、`pure (T -> U)` 型の値の呼び出しは許します。ジェネリックな関数の契約は特殊化の前にも検査するので、呼ばれない関数の不純な行や書き込みも `E1033` です（class のメソッドなどインスタンスが決めるものは、インスタンスごとに検査する）。`@ensures` はラムダで結果に名前を付けます（`\_` も可、複数の行が別の名前でもよい）。`requires`・`ensures` は予約語ではありません。
型チェッカーは本体を `Block`（`$requires` の呼び出し → `@old` の束縛 → 結果の束縛 → `$ensures` の呼び出し → 結果）へ展開します。`@requires` は入口で、`@ensures` は出口で評価し、偽ならトラップします（`TrapKind` の 16 `contract requires failed`・17 `contract ensures failed`。位置は契約の行。`run` の `E2005` の kind は `contract_requires`・`contract_ensures`）。評価は通常の式と同じで、契約を最適化の前提にしません。`@ensures` を持つ関数の自己末尾呼び出しは末尾でなくなります。
モードは `--contracts off|check|test|prove` です（既定は `build`・`bench` が `off`、`run`・`script`・`test` が `check`、`check`・`doc`・LSP は常に型検査する）。`off` は特殊化の直前に契約展開を除去し、生成 IR は契約の行がないのと 1 byte も同じです（契約のあるプロジェクトは先に `check` の形で 1 回検査し、`off` と `check` で受理と診断が変わらない）。`test` は `tsuzuri test` が関数ごとに `Gen.for_all_where` の試験 `contract <名前>` を作り（関数と同じ引数を持つ非公開の関数 `$contract_<名前>` を生成した引数で呼び、その中で `@requires`・本体・`@ensures` を評価する。引数は関数の呼び出しと同じ規約で渡るので、`pure def` や既定で借用する引数は参照に見える。結果の名前はそれを付けた行の中だけで結果を指す。生成できない関数は `W1009`）、`prove` は SMT ソルバーで証明してから `check` として続けます。`@ensures` の中の `@old (式)` は入口の値です（フラット `Copy` 型のみ）。
言語サーバーでは、`@ensures` の結果の名前が行ごとの定義になります（hover・定義へ移動・参照・名前の変更。契約展開が束縛する生成の局所の名前は出さない）。ライブラリの `Project::analyze_cached_with_contracts` は `test` モードで `Gen` を自分の源へ加えます（`Project::prepare_contracts`）。
`tsuzuri prove [PATH] [--function NAME]... [--prove-timeout SECONDS] [--json]` は、関数ごとに `trap_free`（`@requires` のもとで本体がトラップしない）と各 `@ensures` を、`QF_BV` のスクリプトに変換して外部ソルバー（`TSUZURI_SMT`、`z3`、`cvc5`。同梱しない）に問います（1 問 1 プロセス、決定的なスクリプト）。対応するのは整数・`bool`・組・レコード・ペイロードのない union、`if`・`match`・`Block`、深さ 8 までのインライン展開と `Int.min`・`Int.max`・`Int.abs`・`assert` で（どの節にも合わない `match` の値は `pattern mismatch` のトラップとして問う。網羅性を検査しないラムダの引数の `when` ガードのため）、ループ・文字列・配列・クロージャ・浮動小数点・再帰・契約の条件の中の除算は `unsupported` です。値の破棄で実行される利用者の `Drop.drop`（結果として返す値の破棄を除く）も本体の一部として変換し、破棄する値の `Drop.drop` が対応外の式を含む関数は `unsupported` になります（GB05）。ジェネリック関数の特殊化は型・定数引数ごとに `Module.name::<T, ...>`（例: `Main.larger::<i32>`・`Main.constant::<2>`）として表示し、アクティブパターンは `Module.(|Next|)`・`Module.(|Positive|_|)`・`Module.(|Even|Odd|)` として表示します（GB06）。`--function` では、ジェネリック関数は `Module.name` を指定すると特殊化した関数をすべて選び、アクティブパターンは同じ表示名を指定します。一度も特殊化されないジェネリック関数は、ルートパッケージの宣言と `--function` で指定した依存パッケージの宣言を対象として `unsupported Module.name (a generic function that nothing instantiates)` と `E1034` を出します（`test` ブロックからの呼び出しでも特殊化されます）。結果は `proved`・`counterexample`・`unsupported`・`unknown`・`error` の 1 行で、`proved` 以外は `E1034` です。証明しても実行時の検査は取り除きません。
`tsuzuri doc` と hover は契約の行をシグネチャの下に出し、`api-diff` は `@requires` の追加と `@ensures` の削除を互換のない変更とします。

### 静的リファインメント契約（`@refines`・`@returns`）

トップレベル関数（`const def` を含む）の本体の先頭行に、`@refines <bool式>`（静的入口条件）および `@returns \<結果名> -> <bool式>`（静的出口条件）を記述できます。既存の動的契約 `@requires`／`@ensures` とも並記可能です。

- **コンパイル時証明とゼロコスト性**:
  - `@refines` は呼び出し側で内蔵ソルバーにより静的に証明されなければ `E1003`（`refinement_precondition_unproven`）となります。関数本体内では入口事実として利用でき、どの `--contracts` モードでも実行時検査命令を一切生成しません。
  - `@returns` は本体の全終了経路（末尾値および早期 `return`）で静的に証明されなければ `E1003`（`refinement_postcondition_unproven`）となります。実行時検査を織り込まないため、自己末尾呼び出し最適化および `own` 引数の無複製ムーブ（`W1006` 回避）を維持します。
  - `@no_trap` 関数に付与でき、D-59 引数順（添字が先・配列が最後）のまま `@refines i >= 0 && i < xs.length` や `@refines xs.length == ys.length` による関数間の境界検査除去、および非ゼロ除数・有界 `@checked` 算術のトラップ分岐除去を解放します（`TSUZURI_RANGE_FLAGS=audit` 時は全前提と分岐省略を実行時監査します）。
- **カリー化・部分適用の健全性規則**:
  - 単一の仮引数のみを参照する `@refines` は、その引数が供給された適用段で即座に検査し、残りの部分適用を許可します。
  - 2 つ以上の仮引数を参照する `@refines`、または引数と戻り値を参照する `@returns` を持つ関数は、直接の飽和呼び出し（`f a b`）およびパイプライン（`b |> f a`）でのみ受理し、引数を分断する部分適用や未適用関数値としての参照は `E1005`（`dependent_refinement_partial_application`）で拒否します。
- **ツール連携**: `tsuzuri doc`・LSP hover・`.tzlib` パッケージ要約に保持され、`api-diff` では `@refines` の追加および `@returns` の削除を互換性のない変更として検出します。

### Seq と明示的な反復

`Seq<'a>` は、同期的かつ 1 回消費限りの遅延シーケンス（ジェネレータ）型です。常に非 Copy 型であり、`Seq.next sequence` は現在のシーケンスの所有権を消費して、タプル `(Seq<'a> * Maybe<'a>)` を返却します。
要素が尽きている場合は `None`、次の要素が存在する場合は `Some value` と遷移後の新しいシーケンス状態のペアが返されます。ループ構文 `for pattern in sequence do body` もシーケンスの所有権を 1 回だけ消費し、各ステップで次状態を回収しながらループ本体を実行します。
`break` や `continue` による脱出規則は通常のループと同一であり、途中で脱出した場合は残された未走査シーケンスおよび未消費要素のメモリが安全に解放されます。なお、シーケンスから取り出した要素が借用参照を含んでいる場合、その参照が元の所有者の生存期間を超えて生存することはできず、イテレーション内のローカル変数への借用をループの外へ持ち出すことは禁止されます。
配列、連結リスト、文字列、および整数範囲に対する直接の `for` ループは、従来の高効率な専用走査パスが維持されます。ユーザー定義型に対するイテレータ関数をコンパイラが暗黙に探索することはなく、明示的に `for item in Module.iter (&source) do ...` のように記述します。

```text
let sequence = Seq.unfold (\value ->
    if value < 10 then Maybe.Some (value, value + 1) else Maybe.None) 0
let doubled = Seq.map (\value -> value * 2) sequence
let selected = Seq.filter (\value -> deref value % 3 == 0) doubled
let result = Seq.to_array selected
```

- `Seq.empty()` は空のシーケンスを生成し、`Seq.once value` は単一要素のシーケンスを生成します。`once` は所有文字列などの所有値を保持可能であり、消費されないまま破棄された場合でも内部リソースが漏れなく安全に drop されます。
- `Seq.defer step` は、遅延ステップ生成関数 `unit -> (Seq<'a> * Maybe<'a>)` を受け取り、`next` が実際に呼び出されるまでステップ計算を遅延します。
- `Seq.unfold generator state` は、状態遷移関数 `state -> Maybe<('a * state)>` を繰り返し呼び出して無限または有限の列を生成します（状態変数 `state` にはクロージャの通常の `Capture` 制約が適用されます）。
- `Seq.map transform sequence` は要素変換 `'a -> 'b` を、`Seq.filter predicate sequence` は述語関数 `ref 'a -> bool` を遅延適用します（シーケンス内に保存される入力要素型には `Capture` 制約が要求されます）。
- `Seq.to_array` はシーケンス全体を消費し、内部で可変長 Vec に集約した後に固定長所有配列へと移送して返却します（無限シーケンスに対して呼び出した場合の停止性は保証されません）。
- `Seq.of_iter iterator` は、任意の値型 `Iterator<'it, 'a>` を遅延 `Seq<'a>` へ変換します（PR71 Phase 4）。反復子型 `'it` には `Capture` 制約が要求され、`Rc`・`Drop` 実装型・同期プリミティブなどを含む反復子は `E1005` で拒否されます（反復子を `for ... in iterator` で直接走査する場合は制約不要です）。
- `Array.to_seqr` と `List.to_seqr` は各要素への共有借用参照を順次列挙する `Seq` を返し、要素が `Copy` なら値を列挙する `Array.to_seq` と `List.to_seq` も使えます。`Vec.iter`・`Map.iter`・`Set.iter`・`HashMap.iter`・`HashSet.iter`・`SmallVec.iter`・`Arena.iter`・`PriorityQueue.iter` は、それぞれ各モジュールの具体 `Iterator` レコード（`Vec.Iter<'a> { r }` 等）を返し、ヒープ確保なしで `for ... in` 走査できます（`Seq` が必要な場合は `Seq.of_iter` を使用します）。配列の `Array.iter` とリストの `List.iter` は F# と同じく各要素に関数を適用して `unit` を返す関数です。元のコンテナの生存期間および借用競合チェックは厳格に維持されます。
- `List.to_seqr` と `List.to_seq` は、リストのリンクを 1 回走査して各要素への参照ポインタを格納した一時 Vec を内部で準備します。この前準備には計算量 $O(n)$ の時間と一時メモリを消費しますが、要素データ自身のディープコピーは発生しません（なお、前述のリストに対する直接の `for…in` ループであれば、このような一時メモリを一切消費せず直接走査可能です）。

Seq の内部データ構造は完全にオペークであり、ユーザーコードからのレコード構築、内部フィールドの参照、パターン分解、およびレコード更新構文の適用は禁止されています。シーケンスの `next` 呼び出しは、保持しているクロージャ環境をディープコピーすることなく効率的に呼び出します。
なお、コンピュテーション式内の `For` 操作は従来どおりビルダーモジュールの API へと展開され、言語組み込みの Seq 反復へと勝手に書き換えられることはありません（展開後の構文木の入れ子に対しても、コンパイラの資源上限である深度 128 が適用されます）。

### 値型 Iterator と Iter モジュール（C19）

`Seq<'a>` が遅延クロージャによる型消去ストリームであるのに対し、組み込み型クラス `Iterator<Self, Item>`（メソッド `Iterator.next :: ref mut Self -> Maybe<Item>`）は、スタック上の状態レコードや共用体をヒープ確保ゼロでインプレース更新する値型反復プロトコルです。反復子型 `Self` が要素型 `Item` を一意に決定し（重複する `Self` ヘッダや組み込み反復対象型の上書きは `E1016`）、関数や条件付きインスタンスでは `Iterator<'it, 'a> => ...`（または `@'it : Iterator<'a>`）で制約できます。`dyn Iterator` による動的ディスパッチは行わず（`E1028`）、すべてコンパイル時に具体型の `next` 関数への直接呼び出しに単相化されます。

```text
record Counter { current: i64, finish: i64 }

instance Iterator<Counter, i64> {
    fn next self =
        if self.current >= self.finish then Maybe.None
        else
            let v = self.current
            self.current = v + 1
            Maybe.Some v
}

def range_counter :: own i64 -> own i64 -> Counter
fn range_counter current finish = Counter { current, finish }

let mut total = 0
for x in range_counter 0 10 do
    total += x
```

- `for pattern in iter do body` は、配列・リスト・`Vec`・文字列・整数範囲・`Seq`・`Channel`／`ReceiveOnly` の既存下降パスを一切変えず、それ以外の型で `iter` が `Iterator<Self, Item>` を実装するとき（または `ref mut Self` が渡されたとき）、スタック局所変数 `$owner` に対する `Iterator.next (ref mut $owner)` の単相化ループへ展開します。値渡し `for x in iter` は非 `Copy` 反復子の所有権を消費してループ終了時（`break` を含む）に 1 回だけ `Drop` を実行し、`for x in ref mut iter` は呼び出し元の反復子状態をインプレースで進めるため `break` 後に残りの要素を引き続き読み進められます（共有参照 `ref Self` は `E1005` で拒否されます）。ユーザー定義 `Iterator` は無限列も表現できるため、`while` と同様に `diverge` 効果を持ちます（一方で確保を行わない反復子と本体は `@no_alloc` を満たします）。
- 共有借用フィールドを持つ反復子（例: `record ByteLines { r } { bytes: ref { r } [ubyte], pos: i64, done: bool }` や、名前付き region 共用体 `union Token { r }` を返すゼロコピー字句解析器）では、各ステップの排他借用と内部に保持された元バッファの借用寿命が分離されるため、取り出したスライスやトークンを `Vec` 等に集約しても次ステップの `next` と競合せず、かつ元バッファのスコープ外への脱出（`E1013`）や生存中の書き換え（`E1014`）は静的に防止されます。この分離は、アダプタ（`take`・`skip`・`step_by`・`enumerate`・`map`・`filter`・`filter_map`・`chain`・`zip`）を重ねた反復子でも（GA27）、受け手の型が型変数を含まない `Iterator.next` の直接の呼び出しと `for` でも（GA35）成り立ちます。要素は反復子の排他借用ではなく元バッファの借用を持つので、次の形が受理されます。
  - アダプタの後ろで `last`・`find`・`nth`・`to_vec`・`to_array`・`collect_into`・参照を累積値に持つ `fold` を使う形（`Iter.last (Iter.take 3 (Iter.slice (ref xs)))`）
  - 局所変数の反復子 `it` から `Iterator.next (ref mut it)`、`Iter.next (ref mut it)`、またはパイプライン `ref mut it |> Iterator.next` で取り出した 2 つの要素を同時に使う形（GA49）
  - `for` の要素を外の `let mut` の変数へ持ち越す形（`for line in Iter.lines_bytes (ref hay) do kept = line`。`for v in ref mut it` も同じ）
  - `Iterator.next (ref mut w.inner)` のように、仮引数が指すレコードのフィールドの反復子を渡して `next` を 2 回呼び、2 つの要素を同時に使う形（総称関数の本文と、単一 region の反復子の `next` が `Iterator.next (ref mut self.inner)` で内側の反復子へ委ねる形を含む）
  - 関数が仮引数として受け取った `ref mut` の反復子そのものを `Iterator.next it`・`Iter.next it`・`Iterator.next (ref mut (deref it))` で同じ本文から 2 回渡し、または `Vec.pop_mut v` を `v: ref mut Vec<ref T>` に対して 2 回呼び、2 つの要素を同時に使う形（総称関数を含む。仮引数の暗黙・明示の再借用をたどって仮引数の根の借用に到達するため、GA48。lending 反復子および生存中の局所再借用との別名競合は引き続き `E1014`）
- 受け手の型が型変数を含むメソッド呼び出し（`Iterator.next` や利用者定義の型クラスメソッド）は、重なり得る他の宣言インスタンスが存在せず、`Iterator` 以外の組み込みクラスでもなく、単一の宣言インスタンスが受け手の型を剛体的に包摂する場合（制約付きの総称インスタンス `Eq1<'t> => Iterator<BoxIter<'t>, ref 't>` や `Iter.SliceIter<'t>`・`HashMap.Iter<'key, unit>` 等を含む）はそのインスタンスの契約を使います（GA52）。それ以外（型変数そのものを受け手とする呼び出し等）の要素は、反復子の排他借用を持つものとして扱われ、2 つの要素を同時に使う形や外の変数へ持ち越す形は `E1014` です。`Iter.next (ref mut it)` で書くと通ります。
- 反復子自身のインライン配列を貸し出す lending 反復子では、要素参照の寿命がその反復ステップ内に制限されます。`Iter.filter`・`Iter.filter_map` は要素を次のステップへ持ち越さないので、lending 反復子にも `Iter.count` や `for` で使えます。要素を次のステップへ持ち越す消費（`Iter.last`・`Iter.to_vec`・`Iter.find` など）は、アダプタを挟んでも `E1014`・`E1013` で拒否され、エラーはその消費関数を呼ぶ利用者の式の位置に出ます。
- opt-in 標準モジュール `Iter`（`std/Iter.tz`、D-59 準拠で主語が最終引数）は、スタック値生成子（`empty`・`once`・`repeat_n`・`range`・`slice`・`drain_back`・`unfold`）、ゼロコピーのバイト列・文字列走査反復子（`lines_bytes`・`split_byte`・`split_bytes`・`lines_utf8`・`split_utf8`・`chars_utf8`・`chars`・`lines_ranges`・`split_ranges`）、ゼロ確保アダプタ（`take`・`skip`・`step_by`・`enumerate`・`map`・`filter`・`filter_map`・`chain`・`zip`）、および終端消費関数（`next`・`count`・`fold`・`each`・`any`・`all`・`find`・`nth`・`last`・`collect_into`・`to_vec`・`to_array`）を提供します。

### Map / Set

`Map<'key, 'value>` および `Set<'key>` は、常に非 Copy 型として扱われる、所有権付きの順序付き連想配列および集合コンテナです。
内部表現は完全にカプセル化（オペーク）されており、レコード構築、フィールドアクセス、パターンマッチによる直接分解、およびレコード更新構文によるアクセスはコンパイルエラー `E1022` となり、公開 C 言語 ABI に直接エクスポートすることはできません。
キーの比較は `Ord` 型クラスの共有借用メソッドを通じて行われ、検索や更新操作においてキー型に対する `Copy` 制約は一切要求されません。ユーザー定義の `Ord` インスタンスは数学的に一貫した全順序関係を定義している必要があります。
比較処理の内部においてキーの反射的等価性（$k == k$）が検証され、NaN などがキーとして渡された場合は安全に言語トラップが発生します。制約を持たない単一要素のシングルトンコンテナは任意の 1 要素を格納可能ですが、その後の比較操作の実行時に同様の検証が行われます。

```text
let map = Map.insert 1 "one" (Map.singleton 2 "two")
let word = Map.at 1 (&map)
assert (word.length == 3)
let map = Map.remove 2 map
```

`Map` モジュールが提供する主な API は以下のとおりです:
`empty()`、`singleton key value`、`len (&map)`、`is_empty (&map)`、`insert key value map`、`change key f map`、`remove key map`、
`has key (&map)`、`get key (&map)`、`at key (&map)`、`to_array (&map)`、`keys (&map)`、`values (&map)`、`fold folder initial (&map)`、診断用の `chunk_count (&map)`（エントリを持つチャンクの個数。空なら 0）と `invariants_hold (&map)`（チャンクの規則を満たすか）。
`get` は Copy 型の値に対して `Maybe<V>` を返し、`at` はキーが存在しない場合に安全にトラップする共有借用参照 `ref V` を返します。`change` は Copy 型の値に対して 1 回の二分探索で既存値（存在すれば `Some v`、なければ `None`）を `f` に渡し、`Some new_val` が返れば挿入またはインプレース置換し、`None` が返れば削除します（PR45）。検索キーは通常の値渡しで渡され、関数呼び出し完了時に安全に解放されます。
既存のキーと同一のキーに対して `insert` を行った場合は、最初に格納されていたキーの代表値がそのまま維持され、新しく渡されたキーと古い値が解放されて値のみが新しい値へと置換されます（キーが存在しない `remove` はマップを変更せずにそのまま返却します）。
`to_array` はキーと値の双方に Copy 制約を要求し、`keys` はキーのみ、`values` は値のみに Copy 制約を要求します。`fold` のコールバックシグネチャは `state -> ref K -> ref V -> state` です。

`Set` モジュールが提供する主な API は以下のとおりです:
`empty()`、`singleton key`、`len`、`is_empty`、`insert key set`、`remove key set`、`contains key (&set)`、
`to_array (&set)`、`fold folder initial (&set)`、`union left right`、`intersect (&left) (&right)`、`difference (&left) (&right)`、診断用の `chunk_count (&set)` と `invariants_hold (&set)`。
`union` は両方の Set の所有権を消費して統合し、重複キーが存在した場合は左辺側のキー代表値が維持されます。`intersect`、`difference`、および `to_array` は返却配列を構築するためキー型に `Copy` 制約を要求します。
`fold` のコールバックシグネチャは `state -> ref K -> state` であり、非 Copy なキーに対しても安全に適用可能です。

内部は、キーの昇順に並べたソート済み配列構造です（先頭のチャンクが `head`、残りのチャンク列が `rest`）。`rest` が空の単層状態では `head` に 1〜1,024 エントリを保持し、1 段の二分探索で検索します。1,024 エントリを超える挿入時に `head` を 512 エントリずつのチャンクへ分割（`head` の容量も 512 へ縮小）し、以降は 1〜512 エントリのチャンク列として管理します。複数チャンク状態では隣り合う 2 つのチャンクのエントリ数の合計は常に 256 を超え、チャンク数 $c$ は $2n/257 + 1$ 以下です（併合で `rest` が空に戻った場合は再び単層として 1,024 エントリまで伸長します）。診断用のチャンク数は実装の詳細であり、将来の版で変更されえます。
各操作の計算量は、検索（`has`・`get`・`at`・`contains`）が $O(\log n)$ 回の比較で確保なし、挿入および削除が $O(\log n)$ 回の比較と 1 チャンク内の要素移動（単層時は最大 1,023 エントリ、複数チャンク時は最大 511 エントリ）、チャンクの分割・併合を伴う更新がさらに $O(c)$ のチャンク移動、スナップショット生成および `fold` が $O(n)$、集合演算が $O(n + m)$ です。最大キーより大きいキーの挿入（昇順挿入）は末尾への追加となり、単層時は 1,024 エントリを超えた時点で 512 エントリずつのチャンクへ分割して新規チャンクを開始し、複数チャンク時は末尾チャンクが 512 エントリに達した時点で次のチャンクを開始します。`invariants_hold` はこれらの不変条件を $O(n)$ で検査します。
検索の「確保なし」は探索処理自体についての性質です。`Map.get` が返す値のコピーコストとメモリ確保（値が配列ならその複製など）は別に加わります。
`union` は結果サイズの上界（両辺の要素数の和）が 1,024 以下であれば単層チャンクとして構築し、それを超える場合は両辺のチャンクから要素を移動して 384 エントリずつのチャンクを構築します。`intersect` および `difference` も同様に、借用比較で結果に選ばれた左辺キーのみをコピーし（比較用には配列キーも複製しません）、結果サイズの上界（`intersect` は小さい方の要素数、`difference` は左辺の要素数）が 1,024 以下なら単層チャンク、超過時は 384 エントリずつのチャンクを構築します。すべての走査および `fold` 処理は、キーの昇順に従って決定論的に実行されます。
コンテナ内に共有借用参照を格納した場合は元の所有者の生存期間情報が厳密に引き継がれ、排他借用参照を格納することは禁止されています。また、`Map.at` によって取得された値の借用参照が生存している期間中は、マップ自身を移動したり置換したりすることはできません。
なお、クロージャ環境にキャプチャされたコンテナの複製は独立した内部ストレージを安全に複製します（二分探索木の実装、ミュータブルなイテレータ、および C 言語 ABI エクスポートは本型の対象外です。ハッシュテーブルに基づく連想配列が必要な場合は、次節の [HashMap / HashSet](#hashmap--hashset) を使用してください）。

### Matrix

`Matrix<'a>` は、行優先の連続した 1 本のバッファに行列を持つ std の型です（`Matrix` モジュール。opt-in std モジュールなので、プログラムのソースに `Matrix` という名前があるときだけ読み込まれます。D-40）。
要素 `(row, col)` は `data[row * cols + col]` にあり、不変条件は `rows >= 0`、`cols >= 0`、`rows * cols <= 9223372036854775807`、`data.length == rows * cols` です。
内部表現はオペークで、構築・フィールド参照・パターン分解・レコード更新は `E1022`、公開 C ABI への export は `E1008`、ファイル名 `Matrix.tz`・`Matrix.tt`・`Matrix.tc` は予約名で `E1011` です。
`'a` が Copy でも常に非 Copy 型として扱われます（`Type::is_noncopy_record`）。大きなバッファの暗黙の複製を `let` に隠さないためで、複製は `Matrix.of_array rows cols (deref (Matrix.as_array (ref m)))` のように明示します。

```text
let a = Matrix.of_array 2 3 [1, 2, 3, 4, 5, 6]
let t = Matrix.transpose (ref a)
let p = Matrix.mul (ref a) (ref t)
let row = Matrix.row 1 (ref p)
```

主な API は次のとおりです。
`of_array rows cols values`（フラットな配列を複製せずに所有）、`init rows cols initializer`（`initializer row col` を行優先に 1 回ずつ呼ぶ）、`rows (ref m)`、`cols (ref m)`、
`at row col (ref m)`（共有借用 `ref 'a`）、`get row col (ref m)`（`Maybe<'a>`。`Copy<'a>` が必要）、`row index (ref m)`（1 行の部分参照 `ref ['a]`）、`as_array (ref m)`、`to_array m`（消費して行優先のバッファを返す）、
`set row col value m`（消費して 1 要素を置き換えた行列を返す）、`map transform (ref m)`、`fold folder initial (ref m)`、`transpose (ref m)`、`add (ref a) (ref b)`、
`mul (ref a) (ref b)`、`mul_fma (ref a) (ref b)`、`mul_parallel (ref a) (ref b)`、`mul_fma_parallel (ref a) (ref b)`。
`transform` と `folder` は行優先に 1 回ずつ呼ばれます。値で読む API は `Copy<'a>`、算術は `Numeric<'a>` を要求し、満たさない要素型は `E1005` です。

`mul` の出力 `(i, j)` は、`+0`（`0i64 as 'a`）から `k = 0, 1, …, left.cols - 1` の順に `total = total + (left(i, k) * right(k, j))` を行った値です。積と和を別々に丸め、FMA にまとめず、順序も入れ替えません（D-14。`Array.dot` と同じ契約）。
`left.cols` が 0 のとき、出力の全要素は `+0` です。NaN・無限大・符号付きゼロ・非正規化数は IEEE 754 のとおり伝播し、整数は幅ごとに折り返します。native と WASM、`-O0` と `-O3` で結果のビットは同じです（NaN の payload を除く）。
次元が負、`rows * cols` の溢れ、`values.length != rows * cols`、添字の範囲外（`at`・`row`・`set`。行と列は別々に検査します）、`add` と各種の積の形の不一致は、確保や callback の前に `assert`（`TrapKind::Assert`）でトラップします。要素の byte 数の溢れは `AllocationSize` です。

`mul` の実装は、L1/L2 キャッシュタイル化（$K_c = 64, N_c = 128$）と $B$ パネルパッキング、4 行／2 行レジスタブロッキングを組み合わせつつ、`out(i, j)` を `k` の昇順だけで更新します。出力要素ごとの演算列は素朴な i-j-k 和と 100% 同一であり、和の順序を変えずに LLVM が内側列ループを SIMD ベクトル化できます（`@cpu ["avx2", "avx512"]` 版も自動生成されます）。
`mul_fma` は 1 ステップごとに `Math.fma` を使う別名の積で、出力 `(i, j)` は `total = fma(left(i, k), right(k, j), total)` を `+0` から `k` の昇順に行った値です（`Array.dot_fma` と同じ順序）。要素型は `Float<'a>` で、ビットは `mul` と違うことがあります。暗黙の FMA 化はなく、`mul` の IR に `llvm.fma`・`fmuladd`・`contract` は現れません。`Math.fma` がハードウェア命令 `@llvm.fma` になるのは、AArch64 の native 出力、および x86-64 の `@cpu ["avx2" | "avx512"]` クローンまたは FMA3 対応機での `--cpu native` 出力（`f32`・`f64`）です（`src/llvm_math.rs`、`src/llvm_cpu.rs`）。x86-64 の baseline／SSE4.2 クローンと wasm32 では `tsuzuri_soft_fma` を呼びますが、結果のビットは完全に一致します。
`mul_parallel`・`mul_fma_parallel` は、出力の行を `Parallel.for_each_chunk_with` で分けます。1 チャンクは約 $2^{20}$ 回の積和になる行数（`max(1, 1048576 / (inner * cols))` 行）で、境界は形だけで決まり、CPU 数・SIMD 幅・ターゲットで変わりません（D-14）。各出力要素の演算は `mul`・`mul_fma` と同じなので、結果はスレッド数によらずビットが一致します。要素型には `Send<'a>` も要ります。1 チャンクで済む積は呼び出したスレッドで直接計算し、2 チャンク以上でも `Parallel.for_each_chunk_with` で両入力の共有借用をそのまま渡すため複製しません。

`at`・`row`・`as_array` の戻り値は元の行列を共有借用し、借用が生きている間の move・置換は `E1014`、`to_array` と `set` の後の使用は `E1012` です。
計算量は、`at`・`row`・`as_array`・`rows`・`cols` が確保なしの $O(1)$、`of_array`・`to_array`・`set` が複製なしの $O(1)$、`map`・`transpose`・`add` が $O(\text{rows} \times \text{cols})$、積が $O(\text{rows} \times \text{inner} \times \text{cols})$ です。`mul` は再帰しません。`Tensor` の所有権を移す操作（`of_matrix`・`to_matrix`・`to_array`・`reshape`・`reshape_infer`・`try_reshape`・`update`）も要素型にかかわらず要素を複製せず、形の検査とビューのメタデータの $O(\text{rank})$ だけを行います（PM10）。
速度は API の約束ではなく、[docs/benchmarks.md](benchmarks.md) の計測だけを根拠にします。GPU 上の行列積は `Gpu.matmul`／`Gpu.matmul_relaxed` が提供し、`Gpu.Buffer` とは `Matrix.as_array`・`Matrix.of_array` で相互変換できます。

### MatrixView

`MatrixView<'a>` は、行列やフラットな配列を借りて、行と列の並びを変えて見るビューです（`MatrixView` モジュール。opt-in で、`Matrix` を使います）。レコード `MatrixView<'a> { r } { data: ref { r } ['a], offset, rows, cols, row_stride, col_stride }` は A09・A12 の region 規則の借用レコードで、Copy です。
要素 `(row, col)` は `data[offset + row * row_stride + col * col_stride]` で、ストライドは負にならず、ビューの全要素は `data` の中にあります。`strided`・`of_array`・`of` が検査し、`transpose`・`sub`・`row`・`col` が保ちます（空のビューは `data` の外を指してよい）。内部はオペーク（`E1022`）です。
API は `of`・`of_array`・`strided`・`rows`・`cols`・`offset`・`row_stride`・`col_stride`・`data`・`at`・`get`・`transpose`（O(1)）・`sub`・`row`・`col`・`is_contiguous`・`own`・`fold`・`map`・`mul` です。`mul` は、形（`left.cols == right.rows`）を `assert` で確かめてから、連続でないビューを行優先に複製して `Matrix.mul` を呼び、ビットは複製した行列の `Matrix.mul` と同じです。空のビュー（`rows` か `cols` が 0）では、`fold`・`fill`・`copy_from`・`map_mut` が、他の軸がどれだけ長くても何も走査せずに戻ります。
ビューはオーナーを共有借用します。オーナーの move・置換は `E1014`、局所の行列のビューを返すと `E1013`、ビューを捕捉する tzroutine は `E1013` です。
書き込み可能なビュー `MatrixView.Mut<'a> { r }` は排他スライス `ref mut { r } ['a..]`（C08）を持つ非 Copy のレコードで、`of_array_mut`・`write`・`row_mut`・`sub_mut`・`transpose_mut`・`fill`・`copy_from`・`map_mut`・`freeze` を持ちます。配置は、行優先（`col_stride` が 1 で `row_stride` が列数以上）かその転置に限り、異なる要素が同じ場所を指すことはありません。生きている間は元の配列を排他借用するので、読むことも 2 つ目のビューを作ることも `E1014` です。

### Tensor

`Tensor<'a>` は形（`[i64]`）と行優先のバッファを所有する非 Copy のオペークレコード、`Tensor.View<'a> { r }` は読み取り専用の借用ビュー、`Tensor.Mut<'a> { r }` は単射な排他借用の書き込み可能ビューです（`Tensor` モジュール。opt-in で、`Complex`・`Matrix`・`MatrixView`・`Slice` を使います）。軸は 64 本までで、長さは 0 以上、長さが 0 の軸を除いた積は `i64` に収まる必要があります。長さが 0 の軸があれば要素は 0 個、軸が 0 本なら 1 個です。
ビューの要素 `(i0, i1, …)` は `data[offset + i0 * strides[0] + i1 * strides[1] + …]` で、`View` は負のストライドと 0 ストライドを扱え、全要素は `data` の中にあります。ビューは非 Copy で、API は `ref` / `ref mut` で受け取ります。
`Index`・`IndexMut` により、要素の読み書き `t[i, j]`・`t[^0, 0]`・`m[i, j] = v`・`m[^0, 0] = v`（1〜4 軸はタプル、5 軸以上はスタック配列でヒープ確保 0 回）、厳格なビュー `ref t[i, a..b, ..]`・`ref t[.. -1 .., ..]`・`ref t[Slice.rest(), 0]`・`ref t[Slice.Sel.AddAxis, ..]`（`[Slice.Sel]` へ脱糖、要素をコピーせず shape と strides の 2 配列を確保）、丸めありの長い形 `ref t[[Slice.range …]]`、およびブールマスク `t[mask]`・`m[mask] = v` を提供します。さらに `Add`〜`Pow`・`Neg` の同じ型どうしの 7 インスタンスと拡張インスタンス 43 個により、`Tensor`・`View`・要素スカラー間の算術演算（ブロードキャストあり、形不一致はトラップ）を提供します。
また、単一軸・複数軸・`keepdims`・`ddof` 付きの縮約と `NaN` 無視版（`sum*`・`sum_kahan*`・`prod*`・`mean*`・`average*`・`var*`・`std*`・`min*`・`max*`・`argmin*`・`argmax*`・`ptp*`・`all*`・`any*`・`count_nonzero*`・`nan*`）、累積・有限差分・数値微分・台形積分・1D 畳み込み／相互相関・線形補間（`cumsum*`・`cumprod*`・`nancumsum`・`nancumprod`・`diff*`・`ediff1d`・`gradient*`・`trapezoid*`・`convolve`・`correlate`・`interp*`）、分位点・ヒストグラム・共分散・相関（`median*`・`quantile*`・`percentile*`・`nanmedian*`・`nanquantile*`・`nanpercentile*`・`histogram*`・`bincount*`・`digitize`・`cov*`・`corrcoef*`）、および `NaN` を末尾とする安定ソート・期待 $O(n)$ introselect・二分探索・1D 集合演算（`sort*`・`argsort*`・`lexsort`・`partition`・`argpartition`・`searchsorted`・`unique*`・`isin`・`intersect1d`・`union1d`・`setdiff1d`・`setxor1d`）を提供します。
さらに、C 連続・スカラーブロードキャスト・最終軸連続のビューに対する `@cpu ["avx2", "avx512"]` ベクトル化高速経路と、チャンク境界が形状のみで決まる決定論的データ並列 API（`add_parallel`・`sub_parallel`・`mul_parallel`・`div_parallel`・`fma_parallel`・`add_into_parallel`・`exp_parallel`・`log_parallel`・`sin_parallel`・`cos_parallel`・`sqrt_parallel`・`sum_axis_parallel`。いずれも逐次版とスレッド数に依存せずビット一致）を提供します。

### Linalg

`Linalg` は `Tensor` と `Complex` の上に構築された線形代数・テンソル縮約の opt-in 標準モジュール（予約モジュール `Linalg`）です。外部 C ライブラリや BLAS/LAPACK に依存せず、ネイティブと WebAssembly の全ターゲットで決定論的に動作します（外部の BLAS・LAPACK を明示して呼ぶ経路は、別のモジュール [Blas / Lapack](#blas--lapack) です）。行列積演算子 `@` は導入しません。
数学的・形状的な失敗はトラップではなく `Result<_, Linalg.Error>`（`ShapeMismatch`・`NotSquare`・`SingularMatrix`・`NotPositiveDefinite`・`DidNotConverge`・`InvalidEinsum`・`InvalidRank`）で返します。
Phase 1 としてバッチ行列積 `matmul`（$B$ パネルパッキングと L1/L2 キャッシュタイル化による `A`・`B`／`B^T` ストライド高速経路つき）・形状決定論的データ並列版 `matmul_parallel`・`matmul_into`・`matmul_complex`、`dot`、`vdot`・`vdot_complex`、`inner`、`outer`・`outer_complex`、`kron`、`cross`、`diagonal_view`・`diagonal`・`trace`、`tensordot`・`tensordot_complex`、および明示／暗黙／`...`／最適 2 項縮約木 `einsum_path` 対応の `einsum`・`einsum_complex` を提供します。`einsum`・`einsum_complex`・`einsum_path` では、`...` に当たる軸の数はオペランドごとに違ってよく、右端をそろえてブロードキャストされます。
Phase 2 として `Elementary<'a>`（`f32` / `f64`、先頭バッチ軸対応）上の部分ピボット `lu`、$B=32$ 左参照 2×2 レジスタブロック化による正定値下三角 `cholesky`（昇順内積のビット完全一致を維持）、Householder `qr`（`Reduced` / `Complete`）、`solve`（1D 単一右辺・2D+ 複数右辺）、再利用求解 `solve_triangular`・`lu_solve`・`cholesky_solve`、SVD ベースのランク落ち対応最小二乗 `lstsq`、`inv`、`det`、`slogdet`、`matrix_power`、`norm`・`vector_norm`・`matrix_norm`・`cond` を提供します。
`solve`・`inv`・`lu_solve`（およびこれらを呼ぶ負べき `matrix_power`・`Spectral` 以外の `cond`）は、どれかのピボット `U[k, k]` について `Math.abs U[k, k] > 4 * n * eps * (|L| * |U|)[k, k]` が成り立たないとき（NaN と無限大を含む）`SingularMatrix` を返します。`solve_triangular` と `cholesky_solve` は、読む対角の要素がちょうど 0 のときと、読む要素（`tri` 側の三角。`unit_diagonal` が真なら対角を除く）に NaN があるときに `SingularMatrix` を返します。`det` と `slogdet` はしきい値を使わず、LU 分解のピボットをそのまま使います（`slogdet` が `(0, -inf)` を返すのはピボットがちょうど 0 のときだけです）。
Phase 3 として確定反復上限付きの片側 Hestenes-Jacobi `svd`・`svdvals`、`pinv`、`matrix_rank`、実対称・複素エルミート固有値分解 `eigh`・`eigvalsh`・`eigh_complex`・`eigvalsh_complex`（固有値昇順）、および実一般非対称固有値分解 `eig`・`eigvals`（2 のべきによる平衡化＋上 Hessenberg 化＋Francis ダブルシフト実 Schur 分解、`Tensor<Complex<'a>>` 返却）を提供します。

### RandomTensor

`RandomTensor` は、乱数のテンソル、多変量分布、ランダムな並べ替えを提供する opt-in 標準モジュール（予約モジュール `RandomTensor`。NC10）です。ソースが `RandomTensor` という名前を書いたときだけ読み込まれ、そのとき `Tensor` と `Linalg` も読み込まれます。常時読み込まれる `Random` は `Tensor` も `Linalg` も参照しないので、`RandomTensor` を書かないプログラムの型検査と生成 IR は変わりません。利用者の `RandomTensor.tz` は `E1011` です。

```text
let rng = Random.pcg64 42i64u
let (samples, rng) = RandomTensor.normal 0.0 1.0 [100, 10] rng     // Tensor<f64>、形状 [100, 10]
let (order, rng) = RandomTensor.permutation 100 rng                // Tensor<i64>、0 ..< 100 の並べ替え
```

生成関数は、分布のパラメータ、形状 `own [i64]`、最後に `own Random.Pcg64` を取り、テンソルと次に使う生成器の組を返します（生成器が対象で、最後の引数です）。テンソルは、`Random` の同じ名前のスカラー関数（`normal` なら `Random.pcg64_normal`）を行優先の順に 1 要素につき 1 回呼んだ結果とビット単位で同じです。`[100, 10]` の生成は 1000 回のスカラー生成と同じで、`[50, 10]` を 2 回続けても同じ列になります。要素のない形状は乱数を引かず、空の形状 `[]` は 1 要素のランク 0 のテンソルです。

| 区分 | API |
|---|---|
| 連続分布（`Tensor<f64>`） | `uniform low high`、`standard_normal`、`normal loc scale`、`exponential scale`、`gamma k scale`、`beta a b`、`chisquare df`、`laplace loc scale`、`lognormal mean sigma`、`standard_t df`、`f_dist dfnum dfden` |
| 離散分布 | `integers low high`（`[low, high)`、`Tensor<i64>`）、`bernoulli p`（`Tensor<bool>`）、`binomial n p`、`poisson lam`、`geometric p`（`Tensor<i64>`） |
| 多変量分布 | `dirichlet alpha shape rng`、`multivariate_normal mean cov shape rng` |
| 並べ替えと抽出 | `permutation count rng`、`shuffle_axis axis rng target`、`choice_weighted count replace weights rng source` |

- `dirichlet :: ref Tensor.View<f64> -> own [i64] -> own Random.Pcg64 -> (Tensor<f64> * Random.Pcg64)` の結果の形状は `shape` に `alpha` の長さを続けたもので、最後の軸に沿った各ベクトルは非負で和が 1、平均は `alpha / sum alpha` です。ガンマ分布の標本を和で割って作り、パラメータがすべて 0.1 未満のときはベータ分布の連鎖で作ります（ガンマの標本がすべて 0 に丸まるのを避けます）。`alpha` はランク 1・1 要素以上・正の有限値でなければトラップします。
- `multivariate_normal :: ref Tensor.View<f64> -> ref Tensor.View<f64> -> own [i64] -> own Random.Pcg64 -> Result<(Tensor<f64> * Random.Pcg64), Linalg.Error>` は、平均 `mean`（ランク 1、長さ `n`）と共分散 `cov`（`[n, n]`、対称正定値）の多変量正規分布です。結果の形状は `shape` に `n` を続けたもので、各ベクトルは `cov` の Cholesky 因子 `L`（`Linalg.cholesky`）と `n` 個の標準正規乱数 `z` から `mean + L z` で作ります。`mean` がランク 1 でない、または `cov` が `[n, n]` でないときは `Linalg.Error.ShapeMismatch`（2 つの形状）、`cov` が対称正定値でないときは `Linalg.Error.NotPositiveDefinite` を返し、そのとき乱数は引きません。
- `permutation count rng` は `0 ..< count` の並べ替えを、どの順序も同じ確率で返します（Fisher-Yates。負の `count` はトラップ）。
- `shuffle_axis :: Copy<'a> => own i64 -> own Random.Pcg64 -> ref mut Tensor.Mut<'a> -> Random.Pcg64` は、書き込みビュー `target` の `axis` に沿ったスライスをその場で並べ替え、次に使う生成器を返します。スライスは丸ごと動きます（行列の軸 0 なら行が入れ替わり、各行の中身は変わりません）。順序は同じ生成器の `permutation` と同じで、`i` 番目のスライスは元の `order[i]` 番目になります。負の `axis` は末尾から数え、ランクの外の軸はトラップします。ビューへ書き込むので `pure def` ではなく、要素数に比例する作業領域を 1 つ使います。
- `choice_weighted :: Copy<'a> => own i64 -> own bool -> ref Tensor.View<f64> -> own Random.Pcg64 -> ref Tensor.View<'a> -> (Tensor<'a> * Random.Pcg64)` は、`source` の軸 0 のスライスを `weights / sum weights` の確率で `count` 個取り出します（結果の形状は `source` の最初の軸を `count` にしたもの）。`replace` が `true` なら同じスライスが何度も出ることがあり、1 回の抽出に一様乱数を 1 つ使います。`false` なら各スライスは高々 1 回で、残ったスライスからその重みで順に取ります（重みが正のスライスごとに一様乱数を 1 つ使い、`count` には依りません）。重み 0 のスライスは選ばれません。`weights` はランク 1 で長さが `source` の最初の軸と同じ、要素は非負の有限値、合計は正でなければならず、`count` は負であってはならず、`replace` が `false` のとき正の重みの個数以下でなければなりません（違反はトラップ）。

不正なパラメータは `Random` のスカラー関数と同じ条件でトラップし（`assertion failed`）、要素のない形状でも検査します。負の軸長を含む形状もトラップします。`shuffle_axis` を除く関数はすべて `pure def` で、権限も WASM の import も要らず、同じシードからは native と WASM、`-O0` と `-O3` でビット単位に同じテンソルが出ます。

### TensorCodec / TensorIO

`TensorCodec`・`TensorIO`・`TensorElement` は、テンソルをファイルの形式と相互に変換する opt-in の標準モジュール（どれも予約モジュール名）です。`TensorCodec` はバイト列（`[ubyte]`）とテキスト（`utf8string`）だけを扱う純粋な変換で、権限を要さず、WebAssembly でも import を足しません。`TensorIO` はそれをファイルの読み書き（`fs` の権限）と読み取り専用のメモリーマップにつなぎます。`TensorCodec` を名指すと `Complex`・`Json`・`Tensor`・`TensorElement` も、`TensorIO` を名指すと `Tensor`・`TensorCodec`・`TensorElement` も読み込みます。NumPy に固有の名前（`Npy` など）のモジュールはありません。

**要素型。** 扱う要素型は `bool`、`i8`〜`i64`、`i8u`〜`i64u`、`f16`、`f32`、`f64`、`Complex<f32>`、`Complex<f64>` の 14 個で、`union TensorCodec.Dtype = Bool | I8 | I16 | I32 | I64 | U8 | U16 | U32 | U64 | F16 | F32 | F64 | Complex64 | Complex128`（`Eq`・`Display`。`dtype_name` は NumPy の名前 `float64` など、`dtype_size` は 1 要素のバイト数）が対応します。要素型ごとの入口（`encode_f64` など）はなく、型クラス `TensorElement`（`std/TensorElement.tt`。利用者のコードでは `TensorElement.TensorElement<'a>` と書く）の instance が要素型を決めます。読む側の関数は結果の型から要素型を決めるので、`let t: Result<Tensor<f64>, TensorCodec.Error> = TensorCodec.decode bytes` のように型を書きます（`Parse.parse` と同じ）。ファイルの dtype が違えば `DtypeMismatch` です。
`TensorElement` の instance は `TensorCodec` が持つ 14 個だけで、利用者は足せません。メソッド `element_type :: unit -> TensorCodec.ElementType<'a>` の結果はオペークレコードで、`TensorCodec` の外では作れないからです（作ろうとすると `E1022`）。`TensorIO.view` はマップしたメモリーをその要素型として読むので、ポインターを持つ型の instance があると健全でなくなります。
`record TensorCodec.Raw { dtype: Dtype, shape: [i64], data: [ubyte] }` は要素型を消したテンソル（行優先・little-endian のバイト列）で、dtype が実行時に決まる読み込み（`decode_raw`）と、要素型の違うテンソルを 1 つのアーカイブにまとめる書き出し（`encode_archive`）に使います。`to_raw :: (TensorElement<'a>, Copy<'a>) => ref Tensor.View<'a> -> Raw`、`of_raw :: TensorElement<'a> => ref Raw -> Result<Tensor<'a>, Error>`、`element_dtype`、`dtype_of` があります。`data.length` が形の積と要素の大きさの積に合わない `Raw` は、使う関数が `InvalidHeader`（積が 2^62 以上なら `ShapeOverflow`）で拒否します。

**`.npy`（単一テンソルバイナリ）。** `encode`（ビューから）と `encode_raw` が書くファイルは、同じ配列に NumPy の `np.save` が書くものとバイト単位で同じです（形式 1.0、little-endian、行優先、辞書の後ろに先頭の軸の大きさが伸びるための予備（先頭の軸の表記と合わせて 21 文字）、64 バイトの倍数までの空白、改行）。連続でないビュー（転置・反転・ストライド間引き）は行優先に詰め直して書きます。
`inspect :: ref [ubyte] -> Result<Header, Error>` はヘッダーだけを読んで検査し（`Header { dtype, shape, fortran_order, big_endian, data_offset }`）、`decode`・`decode_raw` は形式 1.0・2.0・3.0、little-endian・big-endian・1 バイトの `|`、行優先・列優先（Fortran 順）を読みます。結果は常に行優先・little-endian で、big-endian は要素ごと（複素数は実部と虚部ごと）にバイトを入れ替え、列優先は並べ替えます。浮動小数点はビットをそのままコピーするので、NaN の符号と payload、符号付きゼロ、非正規化数が変わりません。
ヘッダーは Python の辞書リテラルの部分集合（キー `descr`・`fortran_order`・`shape` がちょうど 1 回ずつ、順不同）だけを受け付ける専用のパーサで読み、何も評価しません。`object`（pickle）、構造化 dtype、文字列、日時、`f16`〜`f64` と 8〜64 bit の整数・`bool`・2 つの複素数以外の数値（`<f16`、`<c32` など）は `UnsupportedDtype` です。データの後ろに余ったバイトは無視します（NumPy と同じ）。

**アーカイブ（`.npz` と Safetensors）。** `union TensorCodec.ArchiveFormat = Safetensors | SafetensorsWith of [(string * string)] | Npz | NpzCompressed | NpzWith of NpzOptions`（`NpzOptions { compress, zip64 }`）でコンテナ形式を指定し、`encode_archive :: own ArchiveFormat -> ref [(string * Raw)] -> Result<[ubyte], Error>` で書き出し、`decode_archive :: own [ubyte] -> Result<Archive, Error>` で読み込みます。`decode_archive` はバイト列を受け取って所有し（`File.read_all` の結果をコピーせずに渡せます）、ヘッダーから `.npz`（ZIP）か Safetensors かを自動判別して、中央ディレクトリー（ZIP64 の記録を含む）または JSON ヘッダーをすべて検査した共通の `Archive` を返します。テンソルは `archive_get :: TensorElement<'a> => ref string -> ref Archive -> Result<Tensor<'a>, Error>`・`archive_raw`・`archive_inspect` で名前から取り出し、`archive_names` がファイルの順の名前（`.npz` は `.npy` を除く）、`archive_metadata` が Safetensors の `__metadata__`（`.npz` では空）を返します。

- **`.npz`**: 1 テンソルを 1 つの `名前.npy` として持つ ZIP アーカイブです。取り出し時に展開（無圧縮か Deflate）して大きさと CRC-32 を確かめます。暗号化・分割されたアーカイブ、範囲外や重なった位置、名前の重複、Deflate が広げられる倍率（1032 倍）を超える大きさの申告は `InvalidArchive`、展開の失敗と CRC-32 の不一致は `CorruptData`、Deflate 以外の圧縮は `UnsupportedCompression`、無い名前は `EntryNotFound` です。`ArchiveFormat.Npz`（`np.savez` 相当の無圧縮）・`NpzCompressed`（`np.savez_compressed` 相当）・`NpzWith options` で書き出します。同じ入力からは常に同じバイト列で、時刻は 1980-01-01 00:00:00 の固定です（`np.savez` は現在時刻を書くので、アーカイブ全体のバイト一致は対象外で、中の `.npy` が一致します）。大きさや個数が従来の欄に収まらないときと `zip64: true` のときは ZIP64 の記録を書きます。空・重複・整形式でない名前は `InvalidArchive` です。
- **Safetensors**: 8 バイトのヘッダー長、JSON のヘッダー（`{"名前": {"dtype": "F32", "shape": [2, 3], "data_offsets": [0, 24]}, "__metadata__": {...}}`。100 MB まで）、バッファーの順のファイルです。ヘッダーは完全に検査します: `{` で始まる JSON のオブジェクトであること、キーの重複がないこと、各テンソルの dtype・形・位置がそろい大きさが合うこと、テンソルがバッファーを隙間も重なりもなく覆うこと。dtype は `BOOL`・`U8`・`I8`・`I16`・`U16`・`F16`・`I32`・`U32`・`F32`・`F64`・`I64`・`U64` を読み書きします。それ以外の名前（`BF16` など）は索引には残り、取り出すと `UnsupportedDtype` です。複素数のテンソルは書けません（`UnsupportedDtype`）。`inspect_entry :: ref string -> ref [ubyte] -> Result<Header, Error>` は、バイト列を受け取らずに同じ検査をして、名前のテンソルの dtype・形・位置を返します。`ArchiveFormat.Safetensors`・`SafetensorsWith metadata` で書き出す際は、要素の大きい型から（同じ型の中では名前の UTF-8 のバイト順に）並べて各テンソルを整列させ、ヘッダーを空白で 8 バイトの倍数にします。重複した名前・`__metadata__` という名前・整形式でない文字列は `InvalidHeader` です。

**Deflate・Inflate・CRC-32。** `.npz` の圧縮のために、生の DEFLATE（RFC 1951。zlib・gzip のラッパーなし）を Tsuzuri だけで実装しています。`deflate :: ref [ubyte] -> [ubyte]` は 32,768 バイトのスライディングウィンドウの貪欲な一致と、ブロックごとに「無圧縮・固定符号・動的符号」のうち最小の形を選びます。出力は入力だけで決まり、target や最適化水準で変わりません。`inflate :: own i64 -> ref [ubyte] -> Result<[ubyte], Error>` の第 1 引数は受け入れる出力の上限で、それを超えるストリームは `CorruptData` です（出力の確保は上限と、入力の 1032 倍を超えません）。不正なストリームは `CorruptData`、途中で終わるストリームは `TruncatedData` で、どんなバイト列を渡してもトラップしません。`crc32 :: ref [ubyte] -> i32u` は ZIP・PNG・zlib の CRC-32 です。

**CSV・TSV（区切りテキスト表）。** `record CsvOptions { delimiter: utf8string, skip_rows: i64, comment: utf8string }` が区切りを決めます（`csv ()` は `,` と `#`、`tsv ()` はタブと `#`。`delimiter` が空なら、読むときは空白とタブの並び、書くときは空白 1 つ）。`encode_text :: Display<'a> => own CsvOptions -> ref Tensor.View<'a> -> Result<utf8string, Error>` は、2 階のビューを 1 行 1 行に、1 階のビューを 1 行 1 要素に（NumPy の `savetxt` と同じ）、0 階のビューを 1 行に書き、各行を LF で終えます（3 階以上は `UnsupportedRank`）。要素は `Display` の表記で、整数と `f32`・`f64` は `decode_text` と NumPy の `loadtxt` が同じビットへ読み戻します（`nan`・`inf`・`-inf` を含む）。
`decode_text :: Parse<'a> => own CsvOptions -> ref utf8string -> Result<Tensor<'a>, Error>` は、`Parse` が読める型（整数・浮動小数点・`bool`）の 2 階のテンソル（行, 列）を返します。行は LF で終わり（前の CR は無視）、先頭の `skip_rows` 行・コメント・空行を飛ばします。フィールドの前後の空白は無視し、英字の大文字小文字を区別せず、`Infinity` も `inf` として読みます。列の数が違う行、空のフィールド、値でないフィールドは `CsvParseError (行番号, 理由)`（行番号は 1 始まり）で、1 行もなければ形は `[0, 0]` です。

**エラーと不正な入力。** `union TensorCodec.Error = InvalidMagic | UnsupportedVersion of (i64 * i64) | InvalidHeader of string | DtypeMismatch of (string * string) | UnsupportedDtype of string | TruncatedData | ShapeOverflow | EntryNotFound of string | UnsupportedCompression of i64 | CsvParseError of (i64 * string) | InvalidArchive of string | CorruptData of string | UnsupportedRank of i64`（`Eq`・`Display`）。復号する関数は、壊れた・切り詰められた・悪意のある入力（形の積の溢れ、入力より長いヘッダー長、範囲外や重なった位置、過大な展開後の大きさ）に対して必ず `Result.Error` を返し、入力によってトラップせず、入力が正当化する以上の領域を確保しません（軸は 64 本まで、要素数とバイト数は 2^62 未満）。

**`TensorIO` のファイル。** `save :: (TensorElement<'a>, Copy<'a>) => own string -> ref Tensor.View<'a> -> IO<Result<unit, Error>>`、`load :: TensorElement<'a> => own string -> IO<Result<Tensor<'a>, Error>>`、`save_raw`・`load_raw`、`save_archive :: own TensorCodec.ArchiveFormat -> own string -> ref [(string * TensorCodec.Raw)] -> IO<Result<unit, Error>>`・`load_archive`、`save_text`・`load_text` は、`File.read_all`・`File.write_all` と `TensorCodec` を合わせたものです。`union TensorIO.Error = Io of Os.Error | Codec of TensorCodec.Error | Unmappable of string`（`Display`）。書く関数は、アクションを作る時点でビューをバイト列に変換します（その後に元の配列を書き換えてもファイルには届きません）。IO の連鎖（`let!`）の中では一時値を借用できないので、ビューや配列は先に `let` で束縛して `(ref window)` と渡します。`load_text` は UTF-8 でないファイルを `Codec (CsvParseError (0, ...))` にします。

**読み取り専用のメモリーマップ。** `mmap :: own string -> IO<Result<MappedTensor, Error>>` は `.npy` のファイル全体を読み取り専用でマップし（POSIX は `mmap`、Windows は `CreateFileMappingW`・`MapViewOfFile`）、要素を読まずにヘッダーを `inspect` と同じに検査します。`mmap_as :: own TensorCodec.Dtype -> own string -> ...` は dtype も確かめ（違えば `Codec (DtypeMismatch ...)`）、`mmap_entry :: own string -> own string -> ...`（テンソルの名前、パス）は Safetensors のファイルの 1 つのテンソルを選びます。マップできるのは、要素が little-endian で、ファイルの中で要素の境界に整列しているものです（`np.save` が書くファイルは 64 バイトに整列します）。big-endian・整列していない要素は `Unmappable` で、`bool` のファイルは 0・1 以外のバイトがないことを開くときに全体を 1 回読んで確かめます（あれば `Unmappable`）。列優先のファイルは並べ替えずにそのまま使います。マップできるのは通常のファイルだけで、ディレクトリー・FIFO・デバイスのパスは `Io` のエラーです（ライタがいない FIFO でも、開く段階で待ちません）。
`MappedTensor` はオペークな非 Copy 値で、破棄されるときに 1 回だけマップを解除します（利用者定義の解放）。`mapped_dtype`・`mapped_shape` がメタデータを、`view { r } :: TensorElement<'a> => ref { r } MappedTensor -> Tensor.View<'a> { r }` が要素をコピーしないビューを返します。ビューは `MappedTensor` の借用なので、オーナーより長く生存する・オーナーを移動した後に使う使い方は `E1013`・`E1014` で拒否されます。`view` に求めた要素型がファイルの dtype と違うとトラップします（要素を読む前。`mapped_dtype` で確かめるか `mmap_as` で開きます）。`Drop` の値は `let!` の後ろの継続へ捕捉できないので、IO の連鎖の途中では `with_mmap :: Capture<'a> => own string -> own (ref MappedTensor -> 'a) -> IO<Result<'a, Error>>`（マップし、関数を呼び、戻る前に解除する）を使います。
マップは読み取り専用で、書き込めるマップはありません。マップしている間にほかのプログラムがファイルを切り詰めると、欠けたページを読んだ時点でシステムがプログラムを止めます（POSIX の `mmap` の性質。Windows はマップ中の切り詰めを拒否します）。WebAssembly はファイルをマップできず、`--wasm-host wasi` では `mmap`・`mmap_as`・`mmap_entry`・`with_mmap` が `Io`（`Other`、ENOSYS）を返します。import のない既定の WebAssembly では、`TensorIO` は `File` と同じく `E2000` です（`TensorCodec` は使えます）。

**内部の組み込み。** `TensorCodec.__to_bytes`・`TensorCodec.__of_bytes`（数値配列のメモリ領域とバイト列の間の 1 回のコピー。対応する target はすべて little-endian）、`TensorIO.__mmap_slice`（マップの中の借用スライス。所有する配列は作らないので、解放で `tz.free` が呼ばれることはない）、`Os.__map`・`Os.__unmap` は、それぞれの std モジュールだけが呼べます（利用者のコードでは `E1022`）。`TensorIO` の 12 個の関数（`save`・`load`・`save_raw`・`load_raw`・`save_archive`・`load_archive`・`save_text`・`load_text`・`mmap`・`mmap_as`・`mmap_entry`・`with_mmap`）の権限は `fs` で、`view`・`mapped_dtype`・`mapped_shape` と `TensorCodec` の全関数は権限を要しません。

### Fft

`Fft` は `Tensor` と `Complex` の上に構築された高速フーリエ変換の opt-in 標準モジュール（予約モジュール `Fft`）です。外部の C ライブラリに依存せず、ネイティブと WebAssembly で同じビットの結果を返します（回転因子は `f64` の `Math.cos`・`Math.sin` を 1 回ずつ呼んで要素型へ丸めたもので、反復乗算・`fast-math`・暗黙の FMA は使いません）。
変換長は任意で、計算量は $O(n \log n)$ です。素因数が 2・3・5 だけの長さは基数 4・2・3・5 の反復の混合基数（桁反転の置換と段ごとのバタフライ）で直接変換し、それ以外の長さは Bluestein のチャープ Z 変換で、$2n - 1$ 以上の最小の $2^a 3^b 5^c$ の長さの畳み込みに置き換えます（チャープの位相 $k^2 \bmod 2n$ は整数で厳密に計算します）。要素型は `Elementary<'a>`（`f32`・`f64`）です。
失敗はトラップではなく `Result<_, Fft.Error>`（`EmptyAxis axis`・`InvalidAxis (axis, rank)`・`RepeatedAxis axis`・`InvalidLength n`・`LengthMismatch (expected, found)`）で返します。長さ 0 の変換軸は NumPy と同じく誤り（`EmptyAxis`）で、変換しない軸の長さが 0 のときは空のテンソルを返します。
スケーリングは `Fft.Norm`（`Backward`: 順変換は 1、逆変換は $1/n$。既定。`Ortho`: どちらも $1/\sqrt{n}$。`Forward`: 順変換が $1/n$）で、$1/n$ は乗算で掛けます。

| 分類 | 関数 |
|---|---|
| 複素 1D（最後の軸、`*_axis` は軸指定、`*_with` は `Fft.Options { axis, n, norm }`） | `fwd`・`fwd_axis`・`fwd_with`・`inv`・`inv_axis`・`inv_with` |
| 実数 1D（出力は先頭の `n / 2 + 1` 項。偶数長は長さ `n / 2` の複素変換 1 回） | `r2c`・`r2c_axis`・`r2c_with`・`c2r`・`c2r_len`・`c2r_with` |
| エルミート対称 | `h2r`・`h2r_len`・`h2r_with`・`r2h`・`r2h_with` |
| 2D・ND（`fwd2` は最後の 2 軸、`fwdn` は全軸、`*_with` は `Fft.NdOptions { axes, shape, norm }`。列挙した最後の軸から変換） | `fwd2`・`inv2`・`r2c2`・`c2r2`・`fwdn`・`invn`・`r2cn`・`c2rn`・`fwdn_with`・`invn_with`・`r2cn_with`・`c2rn_with` |
| 周波数とシフト | `freq`・`rfreq`（`spacing`・`n` の順。`n <= 0` はトラップ）・`shift`・`ishift`・`shift_axes`・`ishift_axes` |
| 既定値 | `options`・`nd_options` |
| 計画 | `plan`・`plan_with`・`plan_len`・`plan_work_len`・`exec`・`exec_into`・`exec_mut` |
| 並列 | `fwd_parallel`・`inv_parallel`・`fwd2_parallel`・`inv2_parallel` |

- `Options.n`・`NdOptions.shape` を与えると、入力は変換の前にその長さへ切り詰めるか、後ろを 0 で埋めます。`c2r`・`h2r` の既定の出力長は `2 (m - 1)` で、奇数長は `c2r_len`・`h2r_len`・`*_with` で指定します。`c2r` は NumPy と同じく、第 0 項と（偶数長の）第 `n / 2` 項の虚部を読みません。
- `NdOptions.axes` に同じ軸を 2 回書くと `RepeatedAxis` です（NumPy は 2 回変換します）。`axes` が `Maybe.None` で `shape` が k 個なら、最後の k 軸を変換します。
- `Fft.Plan<'a>` は 1 つの長さと向き（`Fft.Direction.Direct`・`Inverse`）の回転因子・置換・Bluestein のフィルターを持つ不変のオペークレコードです。隠れたキャッシュはなく、1 つの計画を複数のスレッドが共有借用で同時に使えます。`exec` は最後の軸を変換した新しいテンソルを返し、`exec_into plan input work output`（長さ `n` の入力と出力）・`exec_mut plan work data`（`n` 個ずつが 1 本の線）は排他スライスへ書き込み、ヒープを確保しません。`work` は `plan_work_len plan` 個以上が要り、呼び出しの後の中身は未規定です。
- `ref mut` を取る `exec_into`・`exec_mut` と `*_parallel` 以外は `pure def` です。
- `fwd_parallel`・`inv_parallel`（最後の軸のバッチ）と `fwd2_parallel`・`inv2_parallel`（最後の 2 軸）は、16384 要素以上を 1 チャンクとして `Parallel.for_each_chunk_with` で線を分け合います。各線の計算は直列版と同じなので結果はビットまで同じで、スレッドのない WebAssembly では逐次に実行します。
- カーネルの方針（基数 4、混合基数、畳み込み長）と並列版の実測は [benchmarks.md](benchmarks.md#fft-の変換の核と並列バッチnc092026-11-28) にあります。SIMD・GPU カーネル、外部の FFTW／vDSP への接続、窓関数・STFT はありません。

### Polynomial

`Polynomial` は多項式の演算・最小二乗フィッティング・求根の opt-in 標準モジュール（予約モジュール `Polynomial`。`Complex`・`Tensor`・`Linalg` を使います）です。係数は昇べきの配列 `['a]`（`c[0] + c[1] x + c[2] x^2 + …`。`numpy.polynomial` と同じ向きで、旧 `np.polyval` の逆順とは違います）、標本点とデータは `Tensor.View<'a>`、根は `[Complex<'a>]` で、要素型は `Elementary<'a>`（`f32`・`f64`）です。どの公開関数も `pure def` です。
失敗は `Result<_, Polynomial.Error>`（`ZeroDivisor`・`InvalidDegree degree`・`InvalidRank rank`・`ShapeMismatch`・`EmptyData`・`Solver of Linalg.Error`）で返し、負のべき（`pow`）・負の階数（`deriv_n`）・負の許容差（`trim`）は事前条件の違反としてトラップします。

| 分類 | 関数 |
|---|---|
| 評価（Horner 法） | `eval x c`・`eval_complex z c`・`eval_tensor c points` |
| 四則 | `add`・`sub`（長いほうの長さ。0 の係数は残す）・`mul`（畳み込み）・`divmod dividend divisor`（商と余り）・`pow power c`・`trim tolerance c` |
| 微積分 | `deriv`・`deriv_n order c`・`integ`（0 で 0）・`integ_const constant c` |
| 根 | `from_roots`・`from_roots_complex`・`roots`（半回転したコンパニオン行列の `Linalg.eigvals`。実部、次に虚部の昇順） |
| フィッティング | `vander degree points`・`fit degree points values`・`fit_weighted degree weights points values`（列を単位長に正規化してから `Linalg.lstsq`） |
| Chebyshev・Legendre（Clenshaw の漸化式） | `cheb_eval`・`cheb_fit`・`leg_eval`・`leg_fit` |

- `divmod` と `roots` は、最高次の側のちょうど 0 の係数を先に取り除きます。定数（と零多項式）の根は空です。
- `fit` は点の数が係数の数より少ないとき、ノルムが最小の解を返します（NumPy の `RankWarning` に当たる警告はありません）。
- 一般の複素係数の演算、Hermite・Laguerre 基底、基底の間の変換はありません。

### Blas / Lapack

`Blas` と `Lapack` は、プログラムがリンクする外部の BLAS・LAPACK ライブラリ（Apple Accelerate、OpenBLAS、Intel MKL、BLIS など）を呼ぶ、明示バックエンドの opt-in 標準モジュールです（どちらも予約モジュール名。NC12）。ソースが `Blas`・`Lapack` という名前を書いたときだけ読み込まれます。`Blas` は `Complex` と `Tensor` を、`Lapack` は `Tensor` を使います。

- **明示的な選択**: 移植可能でビットが再現する `Linalg`（純 Tsuzuri）とは名前で分かれています。`Linalg` の関数が外部ライブラリを呼ぶことはなく、`Blas`・`Lapack` の関数が `Linalg` へ切り替わることもありません（自動選択はありません）。
- **リンク**: ライブラリは利用者が選びます。macOS は `--framework Accelerate`（または `[native] frameworks = ["Accelerate"]`）、ほかは `-l openblas`（または `[native] libraries`）などです。Tsuzuri のツールチェーンはライブラリを同梱しません。リンクしないまま `Blas`・`Lapack` の関数に到達するプログラムは、未解決のシンボルの名前とリンクの方法を示す `E2002` で失敗します。WebAssembly では、到達した呼び出しが `E1008`（`abi_native_only`）です。これらの関数に到達しないプログラムは、名前を書いていても、生成コードとリンクに外部ライブラリの依存を持ちません。
- **インターフェース**: 整数が 32-bit の LP64 のインターフェースを呼びます。`Blas` は CBLAS（`cblas_sgemm`・`cblas_dgemm`・`cblas_cgemm`・`cblas_zgemm`）、`Lapack` は Fortran の記号（`dgesv_`・`dpotrf_`・`dgesdd_`・`dsyevd_`。文字の引数の隠れた長さを末尾に渡します）です。整数が 64-bit の ILP64 だけを持つライブラリは使えません。
- **数値**: 結果の丸めはライブラリのものです。FMA、和の順序、スレッド数がライブラリと機械で変わるので、`Linalg` の結果とも、実行ごとにも、ビットが一致するとは限りません。入力の `NaN`・無限大は検査しません。
- **効果と権限**: 関数は `extern` の効果を持ち、`pure def` からは呼べません（`E1029`）。権限は `ffi` で、`ffi` を許可しないパッケージが `Blas`・`Lapack` の関数を参照すると `E1036` です。

失敗は `Result<_, Blas.Error>`（`ShapeMismatch (left, right)`・`InvalidRank rank`・`DimensionTooLarge dimension`）と `Result<_, Lapack.Error>`（`ShapeMismatch`・`NotSquare shape`・`InvalidRank rank`・`DimensionTooLarge value`・`SingularMatrix`・`NotPositiveDefinite`・`DidNotConverge`・`IllegalArgument position`）で返します。`DimensionTooLarge` は、軸の長さ（`Lapack` では作業領域の大きさも）が 2147483647 を超えるときです。`Lapack.svd`・`svd_full`・`eigh` は、ルーチンの文書が定める作業領域の下限を被演算子のコピーより前に検査するので、0 ストライドのビューのように要素数だけが大きい被演算子は、確保をせずに拒否されます（値が `i64` に収まらないときは `i64` の最大値を報告します）。`IllegalArgument` は、ライブラリ自身が引数を拒否したとき（ルーチンの `info` が負）です。どちらの `Error` も `Eq` と `Display` を持ちます。

| 関数 | 型 | 呼ぶルーチン |
|---|---|---|
| `Blas.matmul` | `ref Tensor.View<f64> -> ref Tensor.View<f64> -> Result<Tensor<f64>, Blas.Error>` | `cblas_dgemm` |
| `Blas.matmul_f32` | 同じ形の `f32` | `cblas_sgemm` |
| `Blas.matmul_complex` | 同じ形の `Complex<f64>`（共役を取らない。`Linalg.matmul_complex` と同じ） | `cblas_zgemm` |
| `Blas.matmul_complex_f32` | 同じ形の `Complex<f32>` | `cblas_cgemm` |
| `Lapack.solve coefficients rhs` | `ref Tensor.View<f64> -> ref Tensor.View<f64> -> Result<Tensor<f64>, Lapack.Error>` | `dgesv`（部分ピボットの LU 分解） |
| `Lapack.cholesky` | `ref Tensor.View<f64> -> Result<Tensor<f64>, Lapack.Error>` | `dpotrf` |
| `Lapack.svd`・`Lapack.svd_full` | `ref Tensor.View<f64> -> Result<(Tensor<f64> * Tensor<f64> * Tensor<f64>), Lapack.Error>` | `dgesdd`（分割統治法） |
| `Lapack.eigh` | `ref Tensor.View<f64> -> Result<(Tensor<f64> * Tensor<f64>), Lapack.Error>` | `dsyevd`（分割統治法） |

- **`Blas.matmul` の形**: 被演算子はベクトル（1 軸）か行列（2 軸）です。左のベクトルは行、右のベクトルは列として扱い、結果からその軸を落とします（`Linalg.matmul` のベクトルと行列の場合と同じ形）。3 軸以上のバッチと 0 軸は `InvalidRank` です。要素のない積は、ライブラリを呼ばずに 0 のテンソルを返します。
- **コピーなしで渡るビュー**: バッファの先頭の要素から始まり、行優先の行列（列が隣り合い、行の間隔が列数以上）か、その転置であるビューは、要素をコピーせずにライブラリへ渡ります。所有する `Tensor` の `Tensor.view`、その `Tensor.transpose`、それらの先頭からの列の範囲、等間隔のベクトルがこれに当たります。それ以外のビュー（先頭がバッファの途中、負・0 のストライド、列方向に飛ぶビュー）は、先に行優先の行列へコピーします。結果は同じです。
- **`Lapack` の被演算子**: 行列は 2 軸です（バッチはありません）。LAPACK は列優先の配列を上書きするので、被演算子は必ずコピーされます。`solve` の右辺は `[n]`（結果も `[n]`）か `[n, k]`（結果も `[n, k]`）です。`cholesky` は下三角の `L`（`A = L * transpose L`。対角より上は 0）を返し、`eigh` は昇順の固有値 `W [n]` と、列が固有ベクトルの `V [n, n]`（`A * V = V * diag W`）を返します。どちらも被演算子の下三角だけを読みます。`svd` は `U [m, k]`・降順の `S [k]`・`Vt [k, n]`（`k` は `m` と `n` の小さいほう）、`svd_full` は `U [m, m]`・`S [k]`・`Vt [n, n]` を返します。特異ベクトルと固有ベクトルの符号はライブラリのもので、`Linalg.svd`・`Linalg.eigh` と違うことがあります。
- 提供しないもの: `f32`・複素数の LAPACK のルーチン、`gemm` 以外の BLAS のルーチン（`gemv`・`dot`・`syrk` など）、出力を既存のバッファへ書く形、バッチ、ライブラリのスレッド数の設定。必要なルーチンは、[数値バッファと可変借用の引数](#数値バッファと可変借用の引数) の書き方で `extern` として宣言できます。

```text
// tsuzuri run . --framework Accelerate        （macOS）
// tsuzuri run . -l openblas                   （OpenBLAS を持つ環境）
let a = Tensor.of_array [2, 3] [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]
let b = Tensor.of_array [3, 2] [7.0, 8.0, 9.0, 10.0, 11.0, 12.0]
let va = Tensor.view (ref a)
let vb = Tensor.view (ref b)
match Blas.matmul (ref va) (ref vb) with
| Result.Ok c -> Tensor.to_array c               // [58, 64, 139, 154]
| Result.Error _ -> []
```

### HashMap / HashSet

`HashMap<'key, 'value>` および `HashSet<'key>` は、`Map` や `Set` と同様に常に非 Copy 型として扱われる、所有権付きのハッシュテーブルコンテナです。キー型には `Hash` および `Eq` 型クラスの実装が要求されますが（`deriving (Eq, Hash)` による自動導出が利用可能）、`Ord` 型クラスの実装は不要です。
内部データ構造は完全にオペーク（内部表現非公開）であり、レコード構築、フィールドアクセス、パターン分解、およびレコード更新構文によるアクセスはコンパイルエラー `E1022` となり、公開 C 言語 ABI にエクスポートすることはできません（`E1008`）。なお、ユーザーモジュールのファイル名として `HashMap.tz` や `HashSet.tz` を定義することは予約名衝突として禁止されています（`E1011`）。

```text
let mut ages: HashMap<i64, i64> = HashMap.empty()
ages = HashMap.insert 10 1 ages
ages = HashMap.insert 20 2 ages
ages = HashMap.insert 30 3 ages
ages = HashMap.insert 40 4 ages
ages = HashMap.insert 10 5 ages          // 既存キーに対する insert は値のみを置換し、順序位置は不変
ages = HashMap.remove 20 ages            // 末尾要素 40 が削除位置 20 のスロットへ移動（swap-remove）
str (HashMap.keys (ref ages))      // [10, 40, 30]
```

| 提供 API | 型シグネチャおよび仕様契約 |
|---|---|
| `empty()`／`with_cap count` | 空のマップ、または `count` 件まで再確保なしで挿入可能な容量を事前確保したマップを生成（`count` は 0 以上 $2^{60}$ 以下の整数、範囲外はトラップ。0 は `empty()` と同一） |
| `len (&map)`／`is_empty (&map)` | マップ内の要素数、および空かどうかの真偽値を返却 |
| `insert key value map` | マップを消費して更新結果を返却。新しいキーは末尾に追加。`Eq` で等しい既存キーが存在する場合は最初のキー代表値を維持し、新しいキーと古い値を解放して値のみをインプレース置換（順序位置は変更なし） |
| `insert_mut key value (ref mut map)` | `ref mut HashMap` をインプレース更新し、既存キーを置換した場合は旧値を `Maybe.Some old`、新規挿入なら `Maybe.None` を返却（単一ハッシュ・単一プローブ。A31 により `key`・`value` が保持する借用は `map` の所有者へ記録される） |
| `remove key map` | マップを消費して結果を返却。キーが存在しなければそのまま返し、存在すればエントリを安全に解放（要素順序への影響は後述） |
| `remove_mut (ref key) (ref mut map)` | `ref 'key` で検索して `ref mut HashMap` からインプレース削除し、削除した値を `Maybe<V>` として返却（キーの複製・消費なし） |
| `clear_mut (ref mut map)`／`reserve_mut additional (ref mut map)` | `clear_mut` は確保済み `entries`／`slots` 容量を維持したまま全エントリを削除して空にする。`reserve_mut` は追加 `additional` 件分の容量をインプレースで事前確保する |
| `get_or_insert_mut key default (ref mut map)`／`get_or_insert_with_mut key make (ref mut map)`／`get_or_insert_with_ref_mut key make (ref mut map)` | 単一ハッシュ・単一プローブで検索し、キーが存在すれば `make` を評価せず既存値（`_ref_mut` は非 `Copy` 値にも使える `ref 'value`）を返却、不在時のみ 1 回挿入して返却（テーブル拡張時もハッシュ再計算なし）。所有渡し版 `get_or_insert`／`get_or_insert_with` は `(HashMap * 'value)` を返却 |
| `try_insert key value map` | 単一ハッシュ・単一プローブで所有渡し挿入を行う。キーが存在すればマップを変更せず `(map, existing, false)` を返却、不在時のみ `(key, value)` を挿入して `(map, value, true)` を返却（ノード ID インターン等で 2 回プローブを排除可能） |
| `has key (&map)`／`get key (&map)`／`at key (&map)` | 検索キーは値渡しで渡され、比較完了時に安全に解放。`get` は `Maybe<V>`（`Copy<V>` 制約が必要）、`at` はキーが存在しない場合にトラップする共有借用参照 `ref V` を返却 |
| `has_ref`／`get_ref`／`at_ref`／`remove_ref` | 上記と同一の操作を、キーを `ref 'key` の共有借用参照で受け取る形式。キーの所有権を手放さずに検索可能であり、`at_ref` の戻り値はマップ自身のみを借用 |
| `to_array (&map)`／`keys (&map)`／`values (&map)` | 内部走査順序に従った `[(K * V)]`、`[K]`、`[V]` の配列を生成（複製される型に `Copy` 制約を要求） |
| `fold folder initial (&map)`／`iter (&map)` | `folder` の型は `'state -> ref K -> ref V -> 'state`、`iter` は `Seq<(ref K * ref V)>` を返却（テーブル破損を防ぐためキーの排他借用は提供されない） |
| `with_seed seed`／`with_cap_seed count seed` | 指定された `seed: i64u` でハッシュ計算を鍵付けしたマップを生成（後述の [seed と HashDoS](#seed-と-hashdos) 参照） |
| `randomized ()`／`try_randomized ()` | OS の暗号論的乱数によって安全にシード鍵付けされたマップを生成する `IO` アクション（[seed と HashDoS](#seed-と-hashdos) 参照） |
| `longest_probe (&map)` | 理想のハッシュ位置から最も遠いエントリまでの最大探査距離（空マップでは 0、内部診断用） |
| `sip13 key0 key1 word` | `i64u` の 1 ワードに対する SipHash-1-3 を計算して返す純粋関数（シード付きマップが内部で使用するアルゴリズムと同一） |

`HashSet` モジュールも同様に、`empty()`、`with_cap`、`len`、`is_empty`、`insert key set`、`insert_mut key (ref mut set)`（新規追加時 `true`・既存時 `false`）、`remove`、`remove_mut (ref key) (ref mut set)`（削除時 `true`）、`clear_mut (ref mut set)`、`reserve_mut additional (ref mut set)`、`contains key (&set)`、`remove_ref`、`contains_ref`、`to_array`、`fold`、`iter`、`with_seed`、`with_cap_seed`、`randomized`、`try_randomized`、`longest_probe` を備えており、動作契約は `HashMap` と完全に同一です（`fold` のコールバックシグネチャは `'state -> ref K -> 'state`、`iter` は `Seq<ref K>`、`to_array` は `[K]` を返します）。
所有権の管理規則は `Map` と同一です。`insert` や `remove` によって消費されたマップ変数を再利用しようとするとコンパイルエラー `E1012`、`at` による借用参照の生存中にマップ自身を更新・移動しようとすると `E1014`、`at` で得た参照を関数の外側へ返却しようとすると `E1013` エラーとなります。また、キー型に `Hash` または `Eq` インスタンスが定義されていない場合、ならびに `get`、`keys`、`values`、`to_array` において対象型に `Copy` 制約が満たされていない場合は `E1005` エラーとなります。

#### 反復順序

`fold`、`iter`、`keys`、`values`、および `to_array` による要素走査は、内部のエントリ配列の物理インデックス順に忠実に実行されます。この反復順序は過去に行われた「挿入」と「削除」の操作履歴シーケンスのみによって一意に決定され、計算されたハッシュ値、テーブルのバケットサイズ、乱数シード、実行ターゲット（ネイティブ／WASM）、およびコンパイラの最適化レベルには一切依存しません。
新しく追加されたキーは常に入力配列の末尾に付加され、既存キーに対する再 `insert` は順序位置を変更しません。一方、`remove` による削除は計算量 $O(1)$ を達成するため **swap-remove（削除されたスロット位置へ配列末尾のエントリを移送する方式）** を採用しています。そのため、削除操作が実行されると以後の反復順序は元の単純な挿入順序とは異なります。例えば `a`、`b`、`c`、`d` の順に挿入した後に `b` を削除した場合、末尾の `d` が `b` の位置へ移動するため、走査順序は `a`、`d`、`c` となります（前述のコード例において `[10, 20, 30, 40]` から `20` を削除した結果が `[10, 40, 30]` となるのもこのためです）。

```text
let mut set: HashSet<char> = HashSet.empty()
set = HashSet.insert 'a' set
set = HashSet.insert 'b' set
set = HashSet.insert 'c' set
set = HashSet.insert 'd' set
set = HashSet.remove 'b' set
str (HashSet.to_array (ref set))    // ['a', 'd', 'c']
```

なお、`HashSet` の反復順序は内部的に保持される `HashMap<'key, unit>` のエントリ順序と完全に同一です。

#### キー・容量・計算量

キーを引数に取る各種操作は、ユーザーが定義した型クラスインスタンスを以下の厳格な順序で呼び出します:
1. `Eq.eq key key`（反射性の検証。`false` が返された場合は言語トラップが発生）。
2. `Hash.hash key`。
3. 探査ループの実行中、格納済みハッシュ値の混合結果が一致したエントリに対してのみ `Eq.eq 格納キー 問い合わせキー` を呼び出し。
テーブルのリハッシュ再構築時には格納済みのハッシュ値がそのまま再利用され、`Hash.hash` が再計算されることはありません。`Eq` によって等価と判定される 2 つのキーは、必ず同一の `Hash.hash` 値を返却する契約を満たしている必要があります（`deriving (Eq, Hash)` によって自動導出されたインスタンスはこの契約を常に満たします）。
浮動小数点数をキーとして使用した場合、`-0.0` と `0.0` は等価な同一キーとして扱われ（最初に挿入された側の符号が代表値として保持されます）、非数 NaN は `Eq.eq key key` の反射性検査が `false` となるため、キーを渡すあらゆる操作（空マップに対する検索を含む）が安全にトラップします。
その他のトラップ発生条件として、`at` による存在しないキーへのアクセス、`with_cap` における負数や $2^{60}$ を超える巨大容量の指定、およびシステムのメモリ確保失敗が挙げられます。これらの実行結果（計算値、走査順序、トラップの有無）はネイティブ環境と WASM 環境でビット単位で完全に一致します。

内部アーキテクチャは、エントリデータが密に詰まった連続配列と、オープンアドレス法（線形探査法・後方シフト削除・トゥームストーンなし）に基づくインデックステーブルの組み合わせで構成されています。デフォルトでは各キーの `Hash.hash` 結果に対して fmix64（MurmurHash3 の最終ビット混合関数）が適用され、混合後のハッシュ値の下位ビットによってテーブルの初期スロットが決定されます。
インデックステーブルのバケットサイズは常に 8 以上の 2 の冪乗に保たれ、最大負荷率は 1/2（要素件数 $\times 2 \le \text{テーブルサイズ}$）に厳密に抑制されます。空のマップはテーブル領域を確保せずメモリを一切消費しません。新しいキーの追加によって負荷率が 1/2 を超過する場合にのみテーブルサイズが 2 倍に拡張され、既存キーの値置換においてテーブルが拡張されることはありません（自動縮小処理は行われません）。`with_cap n` は、`n` 件のエントリ領域と負荷率を超えない最小のテーブルサイズをあらかじめ一括確保するため、`n` 件までの追加であれば途中のメモリアロケーションを完全に回避できます。

計算量は [標準コレクションの計算量](#標準コレクションの計算量) の表のとおりです。

※ 平均・償却の値は、ハッシュ値が一様に分散している場合のものです。`Hash.hash` や `Eq.eq` の実行コスト（例えば長い文字列キーの比較に要する計算量）は除外しています。

#### seed と HashDoS

デフォルトの `HashMap` および `HashSet` は、外部からの悪意あるデータ入力に対する HashDoS（ハッシュ衝突攻撃）耐性を備えていません。混合関数およびデフォルトの `Hash.hash`（FNV-1a）の実装アルゴリズムは固定かつ公開されているため、攻撃者が意図的に衝突するキーを事前生成して同じハッシュスロットへ集中させることが可能です。例えば、混合後のスロット位置が同一になるように細工された 600 個のキーを挿入した場合、デフォルトマップの `longest_probe` は 599 に達し、以後の探査処理はほぼ線形探索（$O(n)$）へと退化します。
一方、`with_seed seed` を指定して構築されたマップは、`Hash.hash` の結果に対して、指定されたシード値から生成された 128-bit の秘密鍵（SplitMix64 による 2 つの出力）を用いた SipHash-1-3 アルゴリズムによって暗号論的にビット混合を行います。同一の 600 個の攻撃キーを投入した場合であっても、200 種類のシード値（0 〜 199）における `longest_probe` の最大値は 2 〜 13 の極めて低い範囲に収まりました（これは実測ベンチマーク値であり、理論上限を保証するものではありません）。
ただし、これは部分的な防護策にすぎない点に注意が必要です。`Hash.hash` の 64-bit ハッシュ値全体が完全に衝突するキーペアに対してはシード値による救済は不可能であり（FNV-1a 自体は秘密鍵付きハッシュではないため）、シード値が攻撃者から推測されないことが大前提となります。信頼できない外部からの入力をキーとして受け付けるシステムを構築する場合は、順序付きの `Map`／`Set` の採用を検討するか、後述の `randomized` による安全なランダムシードを活用したうえで、これらの限界を正しく考慮して設計してください。
なお、シード値の指定によって要素の反復走査順序が変化することはなく、シード付きマップの反復順序は、同一の操作履歴を持つシードなしマップと完全に一致します。

`randomized ()` および `try_randomized ()` は、OS カーネルの暗号論的乱数源（`Random.next_u64`）から動的なシード値を安全に取得してマップを構築する `IO` アクション（OS API）です。ネイティブ環境および `--wasm-host wasi` 環境で利用可能であり、デフォルトのスタンドアロン wasm32 環境では `E2000` エラーとなります。`randomized` は OS 乱数の取得に失敗した場合は安全にトラップし、`try_randomized` は `Result<..., Os.Error>` を返却します。いずれの関数も、乱数取得に失敗した際に固定のフォールバックシードへと勝手に切り替えるような危険な動作は行いません。デフォルトの wasm32 環境においてシード付きマップを使用したい場合は、ホスト環境側から安全なシード値を明示的に受け取って `with_seed` へ引き渡してください。

```text
def main :: unit -> i32 = \() ->
    let! made = HashMap.randomized ()
    let filled: HashMap<string, i64> = HashMap.insert "a" 1 made
    do! IO.puts (str (HashMap.len (ref filled)))
    0
```

なお、メモリ領域の縮小（`shrink_to_fit`）、集合演算（`union`、`intersect`、`difference`）、`singleton`、`pop`、`retain`、スレッドセーフな並行 HashMap、値の排他借用参照を返すイテレータ、および SIMD 命令を活用したグループ探査機能は現時点で未実装です（`Hash.hash` の出力形式自体は変更されません）。
`with_seed seed` のmapは、`Hash.hash` の結果を、seed から作った 128 bit の鍵（SplitMix64 の出力二つ）の SipHash-1-3 で混合します。同じ 600 個のキーでの `longest_probe` は、200 個の seed（0〜199）で 2 から 13 でした（実測値で、上限の保証ではありません）。
これは部分的な防御にすぎません。`Hash.hash` の 64 bit 全体が衝突するキーは seed があっても衝突し（FNV-1a は鍵付きではありません）、seed を攻撃者が予測できないことも前提です。信頼できない入力をキーにするなら、順序付きの `Map`／`Set` を使うか、`randomized` の seed を使ったうえでこの限界を考慮してください。
seed は反復順序に影響せず、seed 付きのmapの順序は同じ操作列の seed なしと同じです。

`randomized ()`／`try_randomized ()` は OS の乱数（`Random.next_u64`）から seed を作る `IO` アクションで、OS API です。native と `--wasm-host wasi` で使え、既定の wasm32 では `E2000` です。`randomized` は seed を得られないとトラップし、`try_randomized` は `Result<..., Os.Error>` で返します。どちらも、seed を得られなかったときに固定の seed へ黙って切り替えることはしません。既定の wasm32 では、ホストが選んだ seed を `with_seed` に渡してください。

```text
def main :: unit -> i32 = \() ->
    let! made = HashMap.randomized ()
    let filled: HashMap<string, i64> = HashMap.insert "a" 1 made
    do! IO.puts (str (HashMap.len (ref filled)))
    0
```

なお、メモリ領域の縮小（`shrink_to_fit`）、集合演算（`union`、`intersect`、`difference`）、`singleton`、`pop`、`retain`、スレッドセーフな並行 HashMap、値の排他借用参照を返すイテレータ、および SIMD 命令を活用したグループ探査機能は現時点で未実装です（`Hash.hash` の出力形式自体は変更されません）。

### PriorityQueue

`PriorityQueue<'element, 'priority>` は、連続配列上の 4 分最小ヒープ（4-ary min-heap）に基づく標準優先度付きキューです（C22。`.NET` の `PriorityQueue<TElement, TPriority>` に準拠し、標準ライブラリ規約 D-59 に従って対象キューを最後の引数に取ります）。opt-in モジュールとして提供され、利用しないプログラムのコンパイル時間と出力 IR に影響しません。
`PriorityQueue<'element, 'priority>` は常に非 Copy のオペークな標準レコードであり、外部からの構築・フィールド参照・パターン分解・更新構文は `E1022`、公開 ABI への export は `E1008` です。モジュール名 `PriorityQueue` は予約済み（`E1011`）です。

- **順序規則**: `Ord<'priority>` に基づく最小値優先（min-heap）です。`NaN` など自己等価性を満たさない優先度は `Vec.sort` および `.NET` と同じくすべての有限・無限値より先に整列し、無限ループや範囲外アクセスを起こしません。
- **構築と検査**: `empty`（$O(1)$・確保なし）、`with_cap`（負数はトラップ）、`of_array`・`of_seq`（Floyd のボトムアップ法による $O(n)$ 構築）、`len`・`cap`・`is_empty`・`peek`（先頭要素と優先度の共有借用 `Maybe<(ref 'element * ref 'priority)>`）・`iter`（内部配列順の未整列反復 `Seq<(ref 'element * ref 'priority)>`）。
- **所有渡し版とインプレース版**:
  - 所有渡し版（`push`・`pop`・`pop_push`・`push_pop`・`clear`・`grow`・`shrink`）は非 `Copy` 型やユーザー `Drop` 型を含む任意の `'element`・`'priority` で動作します。`push`・`pop`・`pop_push` は冗長な `Vec.truncate` を省き、フル 4 子内部ノードに対する 2 段トーナメント比較で最小子を選択します。`pop_push` および `push_pop` は単一の `sift_down` のみで先頭置換を完了し、非空時は再確保を行いません（`push_pop` は空または新要素が最小以下のとき即座に返却します）。`clear` は要素を解放しつつ内部バッファ容量を保持します。
  - 排他参照版（`push_mut`・`clear_mut` は任意型、`pop_mut`・`pop_push_mut`・`push_pop_mut`・`grow_mut` は現行の `Vec` 組み込み制約により `Copy` 型を対象）は、フル 4 子 2 段トーナメント比較と単一代入の hole sifting によりバッファ容量を保持したまま再確保ゼロで反復利用できます（`clear_mut` も容量を保持します）。

### SmallBytes / SmallVec

`SmallBytes` および `SmallVec<'a, const N: i64>` は、短いバイト列や少数の要素列を値自身の固定長配列領域にヒープ確保ゼロでインライン保持し、容量を超過した時点で自動的にヒープの `Vec` へ移行（spill）する opt-in 標準コンテナです（C18。標準ライブラリ規約 D-59 に従って対象コンテナを最後の引数に取ります）。どちらも常に非 Copy のオペークな標準レコードであり、外部からの構築・フィールド参照・パターン分解・更新構文は `E1022`、公開 ABI への export は `E1008`、モジュール名 `SmallBytes`・`SmallVec` は予約済み（`E1011`）です。

- **`SmallBytes`**: 0〜30 バイト（`SmallBytes.inline_cap()`）までを内部固定長配列 `[ubyte; 30]` にヒープ確保 0 回で保持し、31 バイト以上で `Vec<ubyte>` へ移行します。構築（`empty`・`of_slice`・`of`・`of_utf8`）、検査（`len`・`cap`・`is_empty`・`is_inline`・`as_slice`・`get`・`at`・`clone`・`to_array`・`to_utf8`）、更新（`push`・`push_mut`・`extend_slice`・`pop`・`pop_mut`・`set`・`set_mut`・`clear`・`clear_mut`）および `Eq`・`Ord`・`Hash`・`Display`・`Default` インスタンスを提供します。`as_slice` はコピー・確保なしで連続する `ref [ubyte]` を返し、インライン状態とヒープ移行後で同一のバイト列であれば `Eq`・`Ord`・`Hash`・`Display` が完全に一致します。
- **`SmallVec<'a, const N: i64>`**: 長さパラメーター `N`（$0 \le N \le 1024$）個までの `Copy` 要素を `[ 'a; N ]` にヒープ確保 0 回でインライン保持し、超過時は `Vec<'a>` へ移行します。構築（`empty`・`with_fill`・`of_slice`・`of_array`）、検査（`len`・`cap`・`inline_cap`・`is_empty`・`is_inline`・`as_slice`・`get`・`at`・`iter`・`clone`・`to_array`）、更新（`push`・`push_mut`・`extend_slice`・`pop`・`pop_mut`・`set`・`set_mut`・`clear`・`clear_mut`）および `Eq`・`Ord`・`Hash`・`Display`・`Default` インスタンスを提供します。`Default` を持たない `Copy` 型には `with_fill` を使用できます。

### Arena

`Arena<'a>` は、値を世代付きのハンドル `Arena.Handle<'a>` で指す所有コンテナです（C10。Rust の `slotmap::DenseSlotMap` に相当）。グラフ・DAG・循環する構造を、言語の意味を変えずに所有権モデルのまま表します。
`Arena<'a>` は常に非 Copy のオペークな標準レコードで、構築・フィールド参照・パターン分解・更新構文は `E1022`、公開 ABI への export は `E1008`、const の初期化は `E1026` です。`Send`・捕捉・借用の保持は要素型 `'a` に従います（`Map` と同じ）。
`Arena.Handle<'a>` は arena ID・slot の添字・世代の 3 つの `i64` からなるオペークな Copy 値です。フィールドが整数だけなので、`'a` が参照型や非 Copy 型でも借用を保持せず、常に `Send` で捕捉できます。要素型は型引数で静的に照合し（異なる要素型の arena に渡すと `E1003`）、arena の同一性は実行時の arena ID で照合します。

```text
record Node { value: i64, next: Arena.Handle<Node> }
let mut graph: Arena<Node> = Arena.empty()
let a = Arena.reserve (ref mut graph)                                   // スロットと世代のみ先行予約
let b = Arena.reserve (ref mut graph)
Arena.put a (Node { value: 1, next: b }) (ref mut graph)                // 相互参照・循環辺を直接格納
Arena.put b (Node { value: 2, next: a }) (ref mut graph)
graph[a].value = graph[b].value + 10                                    // プレース添字でインプレース更新
let (na, nb) = ref mut graph[a, b]                                      // 互いに素な複数要素の同時排他借用
na.value + nb.value
```

| API | 型 | 計算量 | 無効・予約中ハンドル |
|---|---|---|---|
| `Arena.empty()` | `Arena<'a>` | $O(1)$、確保なし | – |
| `Arena.with_cap count` | `own i64 -> Arena<'a>` | $O(1)$ | –（負の容量はトラップ） |
| `Arena.len arena` | `ref Arena<'a> -> i64` | $O(1)$ | – |
| `Arena.contains handle arena` | `own Arena.Handle<'a> -> ref Arena<'a> -> bool` | $O(1)$ | `false` |
| `Arena.get handle arena` | `own Arena.Handle<'a> -> ref Arena<'a> -> Maybe<ref 'a>` | $O(1)$ | `None` |
| `Arena.get_mut handle arena` | `own Arena.Handle<'a> -> ref mut Arena<'a> -> Maybe<ref mut 'a>` | $O(1)$ | `None` |
| `Arena.at handle arena` | `own Arena.Handle<'a> -> ref Arena<'a> -> ref 'a` | $O(1)$ | トラップ |
| `Arena.at_mut handle arena` | `own Arena.Handle<'a> -> ref mut Arena<'a> -> ref mut 'a` | $O(1)$ | トラップ |
| `Arena.reserve arena` | `ref mut Arena<'a> -> Arena.Handle<'a>` | 償却 $O(1)$ | – |
| `Arena.put handle value arena` | `own Arena.Handle<'a> -> own 'a -> ref mut Arena<'a> -> unit` | 償却 $O(1)$ | 予約中でない・別アリーナ・世代不一致はトラップ |
| `Arena.insert value arena` | `own 'a -> ref mut Arena<'a> -> Arena.Handle<'a>` | 償却 $O(1)$ | – |
| `Arena.insert_owned value arena` | `own 'a -> own Arena<'a> -> (Arena<'a> * Arena.Handle<'a>)` | 償却 $O(1)$ | – |
| `Arena.remove handle arena` | `own Arena.Handle<'a> -> ref mut Arena<'a> -> Maybe<'a>` | $O(1)$ | 無変更で `None` |
| `Arena.remove_owned handle arena` | `own Arena.Handle<'a> -> own Arena<'a> -> (Arena<'a> * Maybe<'a>)` | $O(1)$ | 無変更の arena と `None` |
| `Arena.update handle change arena` | `own Arena.Handle<'a> -> own ('a -> 'a) -> ref mut Arena<'a> -> unit` | $O(1)$ ＋ `change` | トラップ（`change` 未呼出） |
| `Arena.update_owned handle change arena` | `own Arena.Handle<'a> -> own ('a -> 'a) -> own Arena<'a> -> Arena<'a>` | $O(1)$ ＋ `change` | トラップ（`change` 未呼出） |
| `Arena.iter arena` | `ref Arena<'a> -> Seq<(Arena.Handle<'a> * ref 'a)>` | 全体で $O(n)$ | – |

ハンドルが有効なのは、同じ arena の中で、`insert`（または `reserve` したハンドルへの `put`）完了後から `remove` されるまでの間だけです。`update`・`update_owned` は同じハンドルを有効なまま保ちます。
無効とは、ハンドルの arena ID が arena と異なる、添字が slot の範囲外、または slot の世代がハンドルの世代と異なる（削除済み・退役済み・別の値に再利用済み）ことです。`reserve` 直後で `put` 未完了の予約中 slot（内部表現 `position == -2`）は `values`・`owners` に要素を持たず、`contains` は `false`、`get`・`get_mut`・`remove`・`remove_owned` は無変更で `None`、`at`・`at_mut`・`update`・`update_owned` は未初期化メモリを参照せず即座にトラップします。予約したまま `put` せずに `Arena` が解放された場合も、`values` には初期化済み要素のみが密に格納されているため安全に解放されます。
世代は slot ごとの `i64` で 0 から始まり、`remove` のたびに 1 増えます。削除時の世代が `i64` の最大値なら slot を退役させ（以後は再利用しない）、トラップにはしません。
内部は値を詰めて並べた `Vec<'a>`、各位置の slot を記録する `Vec<i64>`、slot の表、空き slot の列の先頭からなります。`remove`・`remove_owned` は末尾の値を削除位置へ移し（swap-remove）、空き slot は後入れ先出しで再利用します。`iter` は初期化済み要素の密インデックス順です。
正準の `insert`・`remove`・`update` は `ref mut Arena<'a>` をインプレース更新し、所有値パイプライン用の `insert_owned`・`remove_owned`・`update_owned` は `Arena<'a>` を消費して返します（D-59 に従い対象 `Arena` は常に最終引数）。`get`・`at`・`iter` の結果は arena の共有借用を、`get_mut`・`at_mut` の結果は排他借用を保持し、生存中の競合アクセスは `E1014` です。
単一ハンドルによる添字 `g[h]`（C24）はプレースとして動作します。読み取りでは `'a: Copy` のとき値を返し、`g[h].field` のようなフィールド射影や実引数暗黙借用では非 `Copy` の `'a` でもコピー・ヒープ確保 0 回で要素を参照します（非 `Copy` 要素自体のムーブは `E1012`）。`ref g[h]` は `ref 'a`、`ref mut g[h]` は `ref mut 'a` を返し、左辺プレース代入（`g[h] = val`・`g[h].field = val`・`g[h].count += 1`・タプル代入左辺）も右辺先行評価（`g[h1].value = g[h2].value + 1` が競合なしで成立）として受理します。ブラケット形の書き込みでも、キーの評価中はベースのアリーナに共有のガードが置かれるため、キーの中で同じアリーナを排他借用・代入・move すると `E1014` になります（キーを先に評価したい場合は `let` で束縛するか後置の `key@[g]` を使います）。さらに 2〜4 個のハンドル組に対する `Index`・`IndexBorrowMut` インスタンスにより、`let (a, b) = ref g[h1, h2]` および `let (a, b) = ref mut g[h1, h2]` として複数要素を同時共有・排他借用でき（`ref` / `ref mut` なしの `g[h1, h2]` は `E1042`）、無効・予約中・重複ハンドルはトラップします。
これらの添字は、ハンドルを左に置く後置ルックアップ `h@[g]`・`h?@[g]`・`ref mut (h1, h2)@[g]`（A56、「後置ルックアップ演算子」の節）でも同じ意味で書け、`h1@[g].next@[g].value` のように左から右へ連鎖できます。
相互参照・自己参照ノード群を一括構築する構文糖衣 `Arena.cyclic <arena> { let h1 [: T] = e1; let h2 = e2; ... [result] }`（A55、改行オフサイドまたは `;` 区切り、少なくとも 1 個の `let` 束縛が必須）は、`<arena>`（可変プレースまたは `ref mut Arena<'a>`、不変プレースは `E1014`）を排他借用したうえで、(1) すべての束縛名に宣言順で `Arena.reserve` による `Arena.Handle<'a>` を束縛して全初期化式 `e1, e2, ...` のスコープに同時公開し、(2) `<arena>` の排他借用を保持したまま各ノード式 `e1, e2, ...` を宣言順に評価し（ノード式の内部から `<arena>` を直接参照・変更すると排他借用競合 `E1014` でコンパイル時に拒否され、予約中未初期化ハンドルの誤参照を静的に遮断します）、(3) 宣言順で `Arena.put` を実行して全スロットを確定させた直後に `<arena>` の排他借用を終了し、(4) 末尾の結果式 `result`（省略時は `()`）を評価します（`result` 内では `g[h1]` 等が直ちに利用可能です）。
arena の drop は値を詰めた位置の昇順に既存の drop glue で解放し、続いて整数のバッファを解放します。循環するグラフも再帰なしで解放されます。arena を捕捉した関数値の複製は独立した複製を作りますが、arena ID も複製されるため、同じハンドルが両方で有効です。
空き slot は次の世代 `g`（1 以上）を `-1 - g` として、退役した slot は `-1` として持ち、ハンドルの世代は負になりません。そのため、複製の後に一方で作ったハンドルは、もう一方では使用中で世代の等しい slot の値だけを指し、空き slot・退役 slot には一致せず、どちらの複製の空き slot の列や詰めた位置も壊しません。
ハンドルの `Eq`・`Ord`・`Hash` は添字と世代だけを使い、arena ID を含みません（`Ord` は添字、次に世代の辞書順）。arena ID は並列の実行（tzroutine や `Parallel.*`）では実行順に依存するため、観測できる結果を API の呼び出し列だけで決めるためです（`Eq` だけに含めると `Ord` と食い違います）。別の arena で同じ slot・同じ世代のハンドルは等しく比較されるので（Rust の `slotmap` のキーと同じ）、ハンドルをキーにする `Map`・`HashMap`・`Set` には 1 つの arena のハンドルだけを入れ、複数の arena を扱うときは利用者が決めた arena の区別をキーに含めます。`Display`／`Debug` の instance はありません。
arena ID は std 専用の組み込み関数 `Arena.__next_id`（std の `Arena` モジュール以外からの呼び出しは `E1022`）が、プロセス全体のカウンターを原子的に増やして 1 から採番します。native と `--wasm-feature threads` では atomic 命令、既定の wasm32 では通常の加算で、WASM の import は増えません。$2^{63} - 1$ 個を超えて作るとトラップします。
std の型でも、`Arena.Handle<'a>` のように型引数をフィールドで使わない（phantom な）宣言を許すのは、コンパイラが登録したオペークな標準レコードだけです。利用者のレコードの未使用の型引数は従来どおり `E1024` です。
複数の tzroutine による同時書き込み、`clear`・`retain` などは提供しません。

### BumpArena

`BumpArena` は、連続メモリチャンクからアラインメント付きで $O(1)$ ポインタ加算確保し、`reset` で確保済みチャンクを保持したまま $O(1)$ 時間で一括再利用できるスコープ付き線形バンプアロケータです（C17）。opt-in の std モジュール `std/BumpArena.tz` が提供し、`BumpArena` は非 Copy・非 Capture・`Drop` 実装付きのオペークな標準レコードです（構築・フィールド参照・分解・更新構文は `E1022`、公開 ABI の export は `E1008`、const 初期化は `E1026`）。

- **所有権・借用規則**: 確保関数（`alloc_bytes`・`copy_slice`・`init_slice`・`fill_slice`・`alloc`）は `ref {r} BumpArena` を受け取り、結果のスライス／参照に領域 `{r}` のみを紐づけます。成長時に既存チャンクを `realloc` 移動せず新規チャンクを連結するため、確保済みポインタは `reset` または破棄まで不動です。`BumpArena.reset` は `ref mut BumpArena` を要求するため、切り出したスライスや参照（それらを保持する借用ビューレコードを含む）が 1 つでも生存している間の `reset` や move は `E1014` で拒否されます。また、スコープ外へのスライス返却は `E1013` で拒否されます。
- **対象要素型**: 個別のデストラクタ走査を行わずに真の $O(1)$ `reset` と `{r}` 領域健全性を保証するため、`copy_slice`・`init_slice`・`fill_slice`・`alloc` の要素型は `Drop` 不要かつ借用を保持しないフラット `Copy` 型（数値・`bool`・`char`・`utf8char`・`unit`・SIMD ベクタ・固定長配列・タプル・フラットレコード／非再帰共用体等）に限定されます。ヒープ所有を持つ `Copy` 型（`[T]`・`[|T|]`・関数値等）や参照を含む型を指定すると `E1005` で拒否されます。
- **スレッド安全性**: 共有借用 `ref BumpArena` から内部カーソルを進めるため、`BumpArena` は **`Send` 可・非 `Sync`** です。所有する `BumpArena` を 1 つの tzroutine へ move して利用することは可能ですが、`Routine.scope`・`Parallel.for_each_chunk_with`・`Arc<BumpArena>` 等による複数スレッド間の共有借用は `E1013` で拒否されます。
- **引数の順序（D-59）**: 対象である `BumpArena` を常に最後の引数に取ります（パイプライン `ref pool |> BumpArena.copy_slice (ref xs)`・`ref mut pool |> BumpArena.reset` に対応）。

| API | 型 | 計算量 | 備考 |
|---|---|---|---|
| `BumpArena.empty()` | `BumpArena` | $O(1)$ | 初回確保までデータチャンク未確保 |
| `BumpArena.with_cap cap` | `own i64 -> BumpArena` | $O(1)$ | 初期チャンクを事前確保（負値はトラップ） |
| `BumpArena.alloc_bytes count arena` | `{r} :: own i64 -> ref {r} BumpArena -> ref {r} [ubyte]` | 償却 $O(1)$ | 0 初期化バイトスライス（負値はトラップ、0 は空スライス） |
| `BumpArena.copy_slice source arena` | `{r} :: Copy<'a> => ref ['a] -> ref {r} BumpArena -> ref {r} ['a]` | $O(n)$ | フラット要素型限定。結果寿命は `arena` のみに依存 |
| `BumpArena.init_slice count init arena` | `{r} :: Copy<'a> => own i64 -> own (i64 -> 'a) -> ref {r} BumpArena -> ref {r} ['a]` | $O(n)$ | フラット要素型限定（負値はトラップ、0 は `init` 未呼出） |
| `BumpArena.fill_slice count value arena` | `{r} :: Copy<'a> => own i64 -> own 'a -> ref {r} BumpArena -> ref {r} ['a]` | $O(n)$ | フラット要素型限定（負値はトラップ） |
| `BumpArena.alloc value arena` | `{r} :: Copy<'a> => own 'a -> ref {r} BumpArena -> ref {r} 'a` | 償却 $O(1)$ | フラット単一要素を配置 |
| `BumpArena.reset arena` | `ref mut BumpArena -> unit` | $O(1)$ | 確保済みチャンクを保持しカーソルを先頭へリセット |
| `BumpArena.used arena` | `ref BumpArena -> i64` | $O(1)$ | 生成または直前 `reset` 以降の確保バイト総計 |
| `BumpArena.cap arena` | `ref BumpArena -> i64` | $O(1)$ | 保持中チャンクの使用可能容量総計（バイト） |

内部プリミティブ `BumpArena.__*` は std の `BumpArena` モジュール専用であり、ユーザーコードからの直接参照は `E1022` です。`Drop` は連結された全チャンクと状態ヘッダを解放します。

### Rc / Arc

`Rc<'a>` と `Arc<'a>` は、1 つの値を複数の所有者で共有する参照カウントのポインタです（C10 Phase 2）。`Rc.Weak<'a>` と `Arc.Weak<'a>` は値の寿命を延ばさない弱参照です。型は組み込みで、std のソースはなく、関数は組み込み関数です（予約モジュール `Rc`・`Arc`）。
4 つの型はいずれも非 Copy の所有値です。所有者を増やすのは `Rc.share (ref rc)` だけで、代入・引数渡し・戻り値はムーブです。中の値は共有借用 `Rc.get (ref rc)` で読むほか、読み取り専用の後置射影（`.field`・`.length`・読み取り `[index]`・共有スライス `ref rc_arr[a..b]`）では `Rc<'a>`・`Arc<'a>` およびそれらへの参照が参照カウントの増減・ヒープ確保・トラップなしに自動参照外しされます（A54。`Rc.Weak`・`Arc.Weak` は対象外であり、`Rc`／`Arc` 経由のフィールド代入・要素代入・`ref mut` スライスは不変性により拒否されます）。共有した値を書き換えられるのは、中に `Atomic` か `Mutex` を入れたときだけです（[Atomic / Mutex](#atomic--mutex)）。
`Rc` と `Arc` の関数は同じ名前と型を持ち、`Arc` 版はモジュール名を `Arc` に置き換えたものです。

| API | 型 | 意味 |
|---|---|---|
| `Rc.new value` | `'a -> Rc<'a>` | 値をヒープのブロックへ移す |
| `Rc.new_cyclic init` | `(Rc.Weak<'a> -> 'a) -> Rc<'a>` | 自身の未初期化ブロックへの弱参照を `init` に渡して値を構築し、強い数 `1` で公開する |
| `Rc.share rc` | `ref Rc<'a> -> Rc<'a>` | 強い所有者を 1 増やす |
| `Rc.get rc` | `ref Rc<'a> -> ref 'a` | 値の共有借用。結果は `rc` の借用を持つ |
| `Rc.strong_count rc` / `Rc.weak_count rc` | `ref Rc<'a> -> i64` | 強い所有者の数 / `Rc.Weak` の数 |
| `Rc.ptr_eq left right` | `ref Rc<'a> -> ref Rc<'a> -> bool` | 同じブロックを指すか |
| `Rc.try_unwrap rc` | `Rc<'a> -> Result<'a, Rc<'a>>` | 唯一の強い所有者なら値を `Ok` で取り出し、そうでなければ `Error rc` |
| `Rc.downgrade rc` | `ref Rc<'a> -> Rc.Weak<'a>` | 弱参照を作る |
| `Rc.upgrade weak` | `ref Rc.Weak<'a> -> Maybe<Rc<'a>>` | 値が生きていれば新しい強い所有者を `Some` で返し、解放済みまたは `new_cyclic` 初期化中なら `None` |

- 表現: 値は 1 つのポインタで、ヒープのブロック `{ 強い数, 弱い数, 値 }` を指します。強い所有者全体で弱い数を 1 つ持ちます。最後の強い所有者がスコープを抜けると値を drop し、続いてこの 1 つを減らし、弱い数が 0 になったブロックを解放します。ムーブ済みの領域（ヌル）の drop は何もしません。
- `Arc` の計数: 増加は `atomicrmw add ... monotonic`、減少は `atomicrmw sub ... release` で、0 にした所有者は `fence acquire` の後で値とブロックを解放します。`Arc.try_unwrap` は強い数を `cmpxchg` で 1 から 0 にしたときだけ値を取り出し、`Arc.upgrade` は 0 でない強い数を `cmpxchg`（成功は `acquire`）で増やすまで繰り返します。`Rc` は通常のロード・ストアだけを使います。既定の wasm32 では atomic 命令が通常の命令に下がり、`--wasm-feature threads` では WASM の atomic 命令になります。WASM の import は増えません。
- 計数が `i64` の最大値を超える増加はトラップします。
- `Send`: `Rc`／`Rc.Weak` は `Send` ではなく、`Arc<'a>`／`Arc.Weak<'a>` は `'a` が `Send` かつ `Sync` のとき `Send` です（Rust の `Arc<T>: Send` と同じ規則です）。`Arc` を持つ各 tzroutine は `Arc.get` で同時に値を借用できるので、`'a` は複数の tzroutine やスレッドが共有借用で同時に使える `Sync` な型に限ります。`Sync` でないのは、`Rc`／`Rc.Weak`、`copy` でない extern ハンドル（`extern type`。ホストの所有ハンドルはスレッド安全とは限らない）、Copy でない `dyn` 値、`Owned.Function`、排他参照、`Seq`、GPU のハンドルを、格納グラフのどこかに持つ値です。`Sync` でない値の `Arc` を持つ値を tzroutine へ渡すと `E1013` です（同じ tzroutine の中での `Arc.share` は自由です）。`Atomic<'a>` と `Mutex<'a>` は `Sync` なので、`Arc<Atomic<i64>>` と `Arc<Mutex<'a>>` が、tzroutine の間で状態を共有する書き方です（[共有状態と Routine.scope](#共有状態と-routinescope)）。
- 捕捉: 関数値の型は捕捉した値を表さず、どの関数値も tzroutine へ渡せるので、`Rc`／`Rc.Weak` とそれを持つ値は関数値（ラムダ、部分適用、`Owned.function`）に捕捉できません（`E1005`）。`Arc` は値が `Sync` のときだけ捕捉でき（そうでなければ `E1005`）、関数値の複製は所有者を 1 増やします。
- 中身の制約: 排他参照を含む値は入れられません（`E1005`）。共有参照を含む値（`Rc<ref string>`）は参照先より長く生きられず、`share` や `upgrade` の結果も同じ借用を持ちます。
- 結果の借用（A28）: `share`・`downgrade`・`upgrade` の結果はブロックの新しい所有者（弱参照）で、引数の `ref rc` の借用は持ちません（`rc` の値が呼び出し元の loan を持つとき（借用を持ちうる型の引数、ラムダの捕捉、それを受け取った局所値）と、本文が借用を持ちうる値の `Mutex` などのセル（それを引数に取る関数値を含む）をほかのコードへ渡す関数の中と、Copy 制約の推論の段で、排他借用かそうしたセルを渡し、借用を持ちうる値を書き込みうる関数の中と、借用を持ちうる値を本文の見えないコード（名前付き関数でない関数値の呼び出し、dyn のメソッド、`Owned.call`、コールバックを実行する組み込み関数）へ渡す関数の中と、書き込みをしうる `Drop.drop` があるプログラムで、破棄でコードを実行しうる型の、借用を持つ値を破棄する関数の中を除きます。[関数の結果が持つ借用](#関数の結果が持つ借用)）。持つのは、引数の借用が指す値が持っていた借用（借用を捕捉した関数の環境など）だけです。そのため結果を持ったまま `rc` をムーブ・解放でき、結果を関数から返せ、`Arc` の結果は tzroutine へ捕捉できます（`Rc` は `Send` でないので捕捉できません。中身が借用を持てば、それは `E1013`・`E1014` のままです）。`get` の結果は `rc` の借用です。
- 循環と `new_cyclic`（A54）: `Rc.new_cyclic`・`Arc.new_cyclic` は強い数 `0`・弱い数 `2`（強い所有者グループの基準カウント `1` ＋ `init` へ渡す `Weak` の `1`）でブロックを 1 回確保して `init` を呼び、返却値を格納した後に強い数を `1` に設定します（`Arc` は `store atomic ... release`）。`init` 実行中は強い数が `0` であるため `upgrade` は常に `None` を返し、未初期化の値領域は参照されません。一方、強い参照どうしの循環（`Arc<Node>` の内部の `Mutex` が別の `Arc<Node>` を保持する構造）にはサイクルコレクターがないため解放されず、逆辺には `Rc.Weak`／`Arc.Weak` または [Arena](#arena) を用います。
- 再帰型: 型の循環は `Rc`／`Arc` を経由できます（[再帰的なデータ型](#再帰的なデータ型) の節）。自分自身を含みうる値（再帰型を格納する値）を持つブロックは先頭に `%tz.rec.header` の 2 語を持ち、最後の強い所有者はその解放を再帰型の解放と同じワークリストに積むので、100 万要素のチェーンも native のスタックを溢れさせずに解放します。共有ポインタを経由する循環の中の union も再帰型のノードになるので、`union List = Nil | Cons of (i64 * Rc<List>)` は要素ごとに 2 回確保します。
- 型の比較・表示・ハッシュ（`Eq`・`Ord`・`Hash`・`Display`）の instance はありません。`Rc.get` で取り出した値を比べます。公開 ABI（`export def`・`extern def`）には使えず（`E1008`）、const にもできません（`E1026`）。高カインドの型構築子としては使えません。
### Atomic / Mutex

<!-- rule: TSK-028 -->

`Atomic<'a>` と `Mutex<'a>` は、共有借用 `ref` から値を書き換えられる std の型です（F10）。予約モジュール `Atomic`・`Mutex` として、ソースに名前が現れたプログラムだけに読み込まれます。どちらも非 Copy のオペークな record で、`Atomic<'a>` は `{ cell: ['a] }`、`Mutex<'a>` は `{ cell: [(i32u * 'a)] }` です。セルは配列のバッファに置くので、record をムーブしてもセルの位置は変わらず、借用は有効なままです。構築・フィールド参照・パターン分解・更新構文は `E1022`、公開 ABI は `E1008`、const の初期化は `E1026` で、`Eq`・`Ord`・`Hash`・`Display` の instance はありません。
関数値は複製されることがあるので、`Atomic` と `Mutex`（とそれを持つ値）は関数値に捕捉できません（`E1005`）。`tzroutine { ... }` の本体へは、所有値のムーブで持ち込めます。

| API | 型 | 意味 |
|---|---|---|
| `Atomic.create v` | `AtomicValue<'a> => 'a -> Atomic<'a>` | 初期値 `v` のセルを作る |
| `Atomic.load cell` | `ref Atomic<'a> -> 'a` | 値を読む |
| `Atomic.store cell v` | `ref Atomic<'a> -> 'a -> unit` | 値を書く |
| `Atomic.swap cell v` | `ref Atomic<'a> -> 'a -> 'a` | 値を書き、更新前の値を返す |
| `Atomic.compare_exchange cell expected desired` | `ref Atomic<'a> -> 'a -> 'a -> Result<'a, 'a>` | いまの値が `expected` なら `desired` を書いて `Ok 更新前の値`、違えば何も書かずに `Error いまの値`（見かけ上の失敗はない） |
| `Atomic.fetch_add` / `fetch_sub` / `fetch_and` / `fetch_or` / `fetch_xor` | `(AtomicValue<'a>, Integer<'a>) => ref Atomic<'a> -> 'a -> 'a` | 更新して、更新前の値を返す。オーバーフローは 2 の補数でラップする |
| `Atomic.into_inner cell` | `Atomic<'a> -> 'a` | セルを消費して値を返す |
| `Mutex.create v` | `Send<'a> => 'a -> Mutex<'a>` | 値を入れたロックを作る |
| `Mutex.with_lock mutex callback` | `Send<'b> => ref Mutex<'a> -> (ref mut 'a -> 'b) -> 'b` | ロックを取り、`callback` に排他借用を渡して、その結果を返し、ロックを解放する |
| `Mutex.into_inner mutex` | `Mutex<'a> -> 'a` | ロックを消費して値を返す |

- `AtomicValue`: `i8`・`i16`・`i32`・`i64`・`i8u`・`i16u`・`i32u`・`i64u`・`bool` だけが満たす組み込みのマーカーです。ほかの型は `E1005`（`atomic values must be i8, i16, i32, i64, i8u, i16u, i32u, i64u or bool; use Mutex for ...`）です。`fetch_*` は、さらに `Integer` を要求します（`bool` は `E1005`）。
- 順序: すべての `Atomic` 操作は sequentially consistent です。ネイティブでは `atomicrmw`・`cmpxchg`・`load atomic`・`store atomic`（`seq_cst`）に下がり、ランタイムの関数は呼びません（`fetch_add` は AArch64 の LSE では `ldaddal` 1 命令、x86-64 では `lock` 付きの 1 命令です）。`bool` は 1 バイトです。既定の wasm32 では通常の命令に下がり、`--wasm-feature threads` では WASM の atomic 命令になります。セルは `@tz.alloc` が返す 16 バイト境界のブロックに置かれるので、`--allocator host`・`counting`・`small` でも整列を満たします。
- `Sync`: `Atomic<'a>` と、`Send` な値を入れた `Mutex<'a>` は `Sync`（と `Send`）です。`Mutex<'a>` は `'a` の中身を見ずに `Sync` と判定します。ロックの外から `'a` に触れる道はなく、`Mutex.create` が `'a` に `Send` を求めるためです。
- `Mutex.with_lock`: `callback` の結果は `Send` で、ロック中の値への借用を持てません。`ref` を返すことは `E1013`（`values that move to another tzroutine or thread must be owned; ... contains a reference`）です。借用を捕捉した関数値と、それを含む `Maybe`・タプル・配列・レコード・`Seq` は、借用を持たない結果だと証明できなければ `E1013`（`Mutex.with_lock results must be proven free of borrowed environments`）です。ロックが外れた後で、置き換えられて解放された値や、ほかの tzroutine が書く値を読むことになるからです。値のコピーを捕捉した関数のように証明できる結果は通ります。結果が借用を持ちうるときは、ロックと `callback` を一度に渡して直接呼びます（引数の一部だけを渡すことと、関数値にすることは `E1013`、`Mutex.with_lock must be fully applied directly when its result may hold borrowed values`）。ネイティブでは、ロックは tzroutine のランタイムのもの（TZ06。TZ12 からすべてのネイティブのプログラム）で、ロックを持っている tzroutine（またはスレッド）が同じ `Mutex` をもう一度取ると、標準エラーに `Tsuzuri runtime: Mutex.with_lock cannot be nested` を書いてトラップします。違う `Mutex` を持ったまま取ることと、ロックを持ったまま待つこと（`Channel`・`DataChannel`・`select`・`Time.sleep`・ほかのロック・`Parallel.*`・`Routine.scope`）は許します。ロックの順序の誤りによるデッドロックは、TZ01 の判定が `Mutex lock` の待ちとして見つけます（タイマー・netpoller の待ち・生きている共有の `Anchor`・メインスレッド自身が待っていないときの `MainThread` の未実行の関数が残っていない間。GB37）。待つ tzroutine は OS スレッドを止めずに眠り、順序（公平性）は保証しません。WebAssembly ではこれまでどおり、ロックを持ったまま別の `with_lock` を呼ぶこと（入れ子。違う `Mutex` でも）と、ロック中に `Parallel.*` を始めることと `DataChannel` を操作することはトラップします（診断の文はありません。`Channel`・タイマー・同期の型を使うプログラムは除きます。[同期の型（TZ06）](#同期の型tz06)）。`with` は予約語でドットの後ろにも書けないので、名前は `with_lock` です。作る関数も `new` が予約語なので `create` です。
- ロックの実装: ネイティブでは、セルの先頭の 32 ビットの語（0 解放、1 保持、2 保持して待ちがいる）を compare-exchange（acquire）で取り、exchange（release）で解放します（`tsuzuri_tz_mutex32_lock`・`tsuzuri_tz_mutex32_unlock`）。取れないときは少し回ってから、語のアドレスをキーにスケジューラーの待ち（parking lot）で眠ります（tzroutine でないスレッドはそのスレッドで眠ります）。取ったロックは、取った tzroutine の持つロックの一覧に記録します。既定の wasm32 は 1 スレッドで、tzroutine のランタイムを使わないプログラムでは、ロックは開いている `with_lock` の有無を示す 1 つのフラグです（使うプログラムは下の「`Mutex` の移設」）。そのプログラムで `Mutex` を使うと、`Parallel.*` の呼び出しが、開始前にロックの有無を検査するラッパー経由になります。`Mutex` を使わないプログラムの IR は変わりません。
- トラップ: `Mutex.with_lock` の中のトラップはポイズンを残しません。既定ではプロセスが終わります。`--trap-mode return` では、境界がその呼び出しの中で取ったロックだけを解放し、呼び出し元のスレッド状態（スコープ・固定・`extern` のネスト・実行中カウント）を境界入口の状態へ戻してから（`tsuzuri_boundary_hooks.enter` / `abandon`、GB36）、トラップを呼び出し元へ返します。ロックの中の値は、その呼び出しが確保したほかのものと同じく境界が解放します。
- 循環: `Arc` は `Mutex` の中に入れられるので、`Arc<Node>` の中の `Mutex` が別の `Arc<Node>` を指す循環を作れます。サイクルコレクターはなく、循環のブロックは解放されません。循環の一方は `Arc.Weak` で持ちます（[Rc / Arc](#rc--arc)）。
- ターゲット: `Mutex` は、ネイティブ（tzroutine のランタイムを使うので、aarch64 か x86-64 の POSIX か Windows）、既定の wasm32、`--wasm-feature threads`（Worker 間で待ちます）で使え、`--freestanding` では `E2000` です。`Atomic` は、既定の wasm32、`--wasm-feature threads`、`--freestanding`、`--target wasm64`、`--allocator host`・`counting`・`small` で使えます。

### Channel

<!-- rule: TSK-016 --> <!-- rule: TSK-017 --> <!-- rule: TSK-018 --> <!-- rule: TSK-019 -->

`Channel<'a>` は Go の `chan T` に当たる双方向のチャンネルです（TZ03、D-61）。予約モジュール `Channel` として、ソースに名前が現れたプログラムだけに読み込まれます（`DataChannel` も一緒に読み込まれます。旧の名前の `E1040` が置き換えの名前で検査を続けるため）。`Channel<'a>` は非 Copy のオペークな record（`{ block: i64 }`）で、`std/Channel.tz` が宣言し、最後のハンドルの drop でブロックを解放する `Drop` の instance（`Channel.__release`。std 専用で、利用者が呼ぶと `E1022`）も書きます。

| API | 型 | 意味 |
|---|---|---|
| `Channel.make n` | `Send<'a> => i64 -> Channel<'a>` | 容量 `n` のチャンネル。0 はバッファなし。負はトラップ（assert）。`128 + n × 要素の大きさ` が `i64` に入らなければトラップ（allocation size） |
| `Channel.send ch item` | `ref Channel<'a> -> 'a -> unit` | 受信側が待っていれば直接渡し、空きがあれば入れ、なければ待つ。閉じていれば（待つ間に閉じられても）`Tsuzuri runtime: send on closed Channel` を書いてトラップ |
| `Channel.recv ch` | `ref Channel<'a> -> Maybe<'a>` | 要素があれば `Some`。空なら送信側か `close` を待つ。閉じて空なら `None` |
| `Channel.try_send ch item` | `ref Channel<'a> -> 'a -> Result<unit, Channel.SendError<'a>>` | 待たない。入れられなければ `Error (Full item)`、閉じていれば `Error (Closed item)` |
| `Channel.try_recv ch` | `ref Channel<'a> -> Channel.Received<'a>` | 待たない。`Item v`・`Empty`（開いていて空）・`Disconnected`（閉じて空） |
| `Channel.close ch` | `ref Channel<'a> -> unit` | 閉じる。待っている受信側は `None`、送信側はトラップで起きる。2 回目は `Tsuzuri runtime: close of closed Channel` を書いてトラップ |
| `Channel.len ch`・`Channel.cap ch` | `ref Channel<'a> -> i64` | 入っている要素の数・容量 |
| `Channel.share ch` | `ref Channel<'a> -> Channel<'a>` | 同じチャンネルのハンドルをもう 1 つ作る |

- `union SendError<'a> = Full of 'a | Closed of 'a`、`union Received<'a> = Item of 'a | Empty | Disconnected`（1 つのモジュールの中で case の名前は一意なので、`try_recv` の「閉じて空」は `Disconnected`）。
- 閉じるのは `close` だけです（drop では閉じない）。最後のハンドルの drop で、残っていた要素を 1 回ずつ drop して、ブロックを解放します。
- 型: `make` は `Send<'a>` を求めます。要素の型が決まらない `Channel.make 0` は `E1015` です。`Channel<'a>` は `Send` かつ `Sync` で、`Capture` ではありません（関数値への捕捉は `E1005`）。構築・フィールド参照・パターン分解・更新構文は `E1022`、`export def`・`extern def` の境界は `E1008`、`const` は `E1026` です。
- `for x in ch do body`: `ch` が `Channel<'a>` か `ref Channel<'a>` なら、型検査で `while true do match Channel.recv <ch> with | Maybe.Some $item -> (match $item with | x -> body) | Maybe.None -> break` に脱糖します。場所にある `ch` はループの間 1 つの共有借用として、一時の値はループの局所として持ち、`for` のあとも `ch` は使えます。`break`・`continue` は `for` のものです。
- 要素と借用: `Channel.send`・`Channel.try_send` の要素は `DataChannel.send` と同じ規則で検査します（`E1013`、`channel_item_holds_borrow`。部分適用・関数値・pipe は `must_apply_directly` で、文は `Channel.send must be fully applied directly ...`・`Channel.try_send ...`）。受け取った要素と `try_send` が返した要素は借用を持ちません。
- 待ち: 待つのは tzroutine（擬似 G を含む）だけです。タイマー・netpoller の待ち・生きている共有の `Anchor`・（メインスレッド自身が待っていないときの）`MainThread` の未実行の関数が残っておらず誰も起こせない待ちは、TZ01 の判定が `Tsuzuri runtime: all tzroutines are asleep - deadlock! (<n> waiting: Channel.recv, ...)` を書き、待ちの関数が状態 2 を返して、生成コードがその呼び出しの位置でトラップします（GB37）。`Parallel.*` のワーカー tzroutine と `Routine.scope` の子 tzroutine は tzroutine なので、ほかの tzroutine と同じく判定に入ります。ネイティブでは、`Mutex.with_lock` の中でも待てます（ロックは tzroutine のもの。[Atomic / Mutex](#atomic--mutex)）。
- ターゲット: native の macOS・Linux・Windows。既定の wasm32・wasm64 では、tzroutine を起動しないプログラムが 1 本の実行として使います（待つべき操作はトラップ、import なし）。`--wasm-feature threads` は `E2000`（`Channel cannot be used with --wasm-feature threads; use DataChannel, which runs on the threads backend`）、`--freestanding` も `E2000` です。
- 向きのあるハンドル（TZ03 Phase 2）: `Channel.send_only :: ref Channel<'a> -> SendOnly<'a>`・`Channel.receive_only :: ref Channel<'a> -> ReceiveOnly<'a>` は同じブロックのハンドルを 1 つ増やします（`Channel` へは戻せない）。`SendOnly<'a>`（`std/SendOnly.tz`）の操作は `SendOnly.send`・`try_send`・`close`・`len`・`cap`・`share`、`ReceiveOnly<'a>`（`std/ReceiveOnly.tz`）の操作は `ReceiveOnly.recv`・`try_recv`・`len`・`cap`・`share` と `for x in handle` で、型と意味は `Channel` の同じ名前の関数と同じです。向きの違う操作は名前がない（`E1002`）か、型が違います（`E1003`）。3 つのモジュールは一緒に読み込まれます。
- 旧の名前: `Channel.bounded`・`Channel.clone_sender`・型 `Channel.Sender`・`Channel.Receiver` は `E1040`（kind `renamed_to_data_channel`、`'Channel.bounded' is now 'DataChannel.bounded'`）で、確かな修正案（`tsuzuri fix`）を持ちます。名前の解決の後で、新しい `Channel` にも利用者の定義にも解決しないときだけです。書いた `Channel` が std の `Channel` に解決するときだけなので、プロジェクトのモジュール `Channel` が見えるファイルでは、そこにない `Channel.bounded` は修正案のない `E1002` です（E18）。`std::Channel.bounded` は `E1040` で、修正案も `std::DataChannel.bounded` と `std::` を保ちます。`DataChannel.Sender`・`Receiver` を `Channel.send`・`Channel.recv` に渡した `E1003` も、`E1040`（`'Channel.send' of a DataChannel.Sender is now 'DataChannel.send'`）に置き換えます。どれも置き換えの名前で検査を続けるので、1 回の解析がすべての旧の名前を見つけます。

### タイマー

<!-- rule: TSK-024 -->

TZ05 は Go の `time` パッケージのタイマーを入れます。長さはナノ秒の `i64`（Go の `time.Duration`）で、引数のない組み込みの関数 `Time.nanosecond()`（1）・`microsecond()`（10³）・`millisecond()`（10⁶）・`second()`（10⁹）・`minute()`（6×10¹⁰）・`hour()`（3.6×10¹²）と掛けて書きます（`Math.pi()` と同じ呼び方。`()` の前に空白を入れると `E1006`）。時刻は `Time.mono` と同じ単調時計のナノ秒です（Windows は `QueryPerformanceCounter`）。

| API | 型 | 意味 |
|---|---|---|
| `Time.sleep d` | `i64 -> unit` | 少なくとも `d` 待つ。tzroutine の中ではその tzroutine だけが待つ。0 以下は `Routine.yield` と同じ |
| `Time.after d` | `i64 -> Channel<i64>` | `d` 後に時刻を 1 つ受け取る容量 1 のチャンネル |
| `Time.tick d` | `i64 -> Channel<i64>` | `d` ごとに時刻を送る容量 1 のチャンネル。受信側が前の時刻を受け取っていない回は捨てる。返したハンドルがすべて drop されたら次の回に止まる。0 以下はトラップ |
| `Time.after_func d f` | `i64 -> Owned.Function<unit, unit> -> Timer` | `d` 後に `f` を新しい tzroutine で 1 回呼ぶ |
| `Timer.create d` | `i64 -> Timer` | `d` 後に時刻を 1 回送るタイマー |
| `Timer.channel t`・`Ticker.channel t` | `ref Timer -> Channel<i64>`・`ref Ticker -> Channel<i64>` | チャンネルのハンドル（`share`）。`after_func` の `Timer` は閉じた空のチャンネル |
| `Timer.stop t` | `ref Timer -> bool` | 止める。まだ待っていたなら真 |
| `Timer.reset t d` | `ref Timer -> i64 -> bool` | 今から `d` 後に送り直す。まだ待っていたなら真 |
| `Ticker.create d` | `i64 -> Ticker` | `d` ごとに時刻を送るティッカー。0 以下はトラップ |
| `Ticker.stop t`・`Ticker.reset t d` | `ref Ticker -> unit`・`ref Ticker -> i64 -> unit` | 止める・周期を変えて今から数え直す（0 以下はトラップ） |

- 期限は「今 + d」（`INT64_MAX` で飽和）で、早く送る・起こすことはありません。周期は `when += d` で、遅れて期限を過ぎていれば「今 + d」です。実際の待機分解能は OS に依存し、Windows では Windows 10 1803 以降で OS の高分解能待機タイマーの分解能（2026-11-29、Windows 11 10.0.26300 x64 で最小約 0.5 ms、1 ms 要求の中央値約 1.06〜1.53 ms）、それ以前の環境では既定のタイマー周期が下限となります（「少なくとも `d` 待機する」契約は不変です。W41）。
- `stop` と `reset` の後のチャンネルには、その前に送った時刻は残りません（Go 1.23 以降と同じ）。`after_func` の関数は、`stop` しても持ち続け、`reset` で予定し直せます。呼ばれるか、境界で止められるか、`Timer` が drop されたときに drop されます。一度呼んだ後の `reset` は偽を返して何も予定しません（所有する関数は 1 回しか呼べない。Go はもう一度呼ぶ）。
- `IO` でない理由: タイマーは `Routine.go`・`Channel.send`・`select` と同じく、呼んだ時点で働く組み込みの関数です。`IO` は何度も実行できる値なので、1 回しか呼べない `after_func` の関数を持てず、`IO` のチャンネルはトップレベルの `let!` の継続（何度も呼べる関数）へ捕捉できません（`E1005`）。また `Time` の std のソースは変えないので（下の「読み込み」）、組み込みの関数にしています。時計を読む OS の効果（`os`）と権限 `time` は `IO` の関数と同じで、`pure` の関数からは呼べません。
- 境界: `main`・`export`・`test`・`bench`（とプールの項目）の終わりは、その中の tzroutine の終わりを待ってから、そこで作ったまだ発火していないタイマーを待たずに止め、ランタイムの参照を離します（`Time.after`・`Time.tick` のチャンネルはここで解放され、`after_func` の関数は呼ばれずに drop されます）。`Timer`・`Ticker` のハンドルは境界の外へ出られ、止められたまま drop を待ちます。
- `Timer`・`Ticker` は非 Copy のオペークな record（`{ handle: i64 }`。構築・フィールド参照・分解は `E1022`）で、`Drop` で止めてランタイムレコードを解放します。`Send`・`Sync` で、関数値への捕捉は `E1005` です。ハンドルを先に取ります（D-59 の資源のハンドルの例外）。私的な組み込み `Timer.__create`・`__channel`・`__stop`・`__reset`・`__free` と `Ticker` の同じ名前のものは、それぞれの std のモジュールの外では `E1022`（`private_std_primitive`）です。
- 権限は `time`（時計を読む `Time.sleep`・`after`・`tick`・`after_func` と `create`・`reset`。長さの関数は権限も効果もない）。効果は `os`（`after_func` は `task`）、作るものは `alloc`、`tick`・`Ticker` の 0 以下は `trap` です（`Mutex.with_lock` の中の `Time.sleep` と `Time.msleep` は、TZ06 からトラップしません）。
- 読み込み: `Time` は今までどおり常に読み込むモジュールで、`std/Time.tz` は変えていません（関数を足すと、ほかのすべてのプログラムの生成コードの内部の名前の番号がずれるため）。`Time.after`・`Time.tick` の型は `Channel` を、`Time.after_func` は `Timer` を名指すので、ソースに `Time.after`・`Time.tick`・`Time.after_func`（ドットの前後の空白は問わない）が現れたプログラムは、`Channel`・`Timer` も読み込みます（`stdlib::MEMBER_TRIGGERS`）。`Timer`・`Ticker` は opt-in のモジュールで、`create`・`channel`・`stop`・`reset` は私的な組み込み（`Timer.__create` など）を呼ぶ std の関数です。
- 実装: タイマーは TZ01 のタイマーのヒープとスレッドに `SEND`・`TICK`・`FUNC` の種類を足したものです。チャンネルのブロック（128 + 8 バイト）は生成コードが確保し（確保の追跡で数える）、ランタイムが最後の参照で `@tz.free` で解放します。`Time.msleep` は `os.c` のフックで、tzroutine の中なら `Time.sleep` と同じ待ちになります。
- ターゲット: ネイティブの macOS・Linux・Windows と、`--wasm-feature jspi` の wasm32（期限はグルーの `setTimeout`）。タイマーを作る操作はスケジューラーの境界を要るので（tzroutine の起動と同じ扱い）、`jspi` のない WebAssembly と `--trap-mode return` は `E2000` です。`Time.sleep` だけは起動しない操作で、tzroutine を起動しない WebAssembly のプログラムでは `Time.msleep` と同じ OS の待ち（ミリ秒に切り上げ、`--wasm-host` が必要）に下がります。tzroutine を起動する `--wasm-feature jspi` のプログラムでは、スケジューラーのタイマーで待ちます。

### 同期の型（TZ06）

<!-- rule: TSK-026 --> <!-- rule: TSK-027 -->

Go の `sync` と `x/sync/semaphore` に当たる型です。待つのは tzroutine（擬似 G を含む）だけで、OS スレッドを止めません。どれも予約モジュールで、名前が現れたプログラムだけに読み込まれます。

| 型 | API | Go |
|---|---|---|
| `WaitGroup` | `create`・`add g n`（負になれば `Tsuzuri runtime: negative WaitGroup counter` でトラップ）・`done g`・`wait g`・`go g f`（1 を足して `Owned.Function<unit, unit>` を新しい tzroutine で呼び、終わりで 1 を引く）・`share g` | `sync.WaitGroup`（`Go` は 1.25） |
| `Once` | `create`・`call o f`（`f :: unit -> unit` を最大 1 回。同時の呼び出しは終わりを待つ）・`done o`・`share o` | `sync.Once` |
| `OnceValue<T>` | `create`・`get c make :: (Send<'a>, Sync<'a>) => ref OnceValue<'a> -> (unit -> 'a) -> ref 'a`（結果はセルの借用と同じ寿命。`Arc.get` と同じ規則）・`into_inner c :: Maybe<'a>` | `sync.OnceValue` |
| `RwMutex<T>` | `create :: Send<'a> => 'a -> RwMutex<'a>`・`with_read :: Send<'b> => ref RwMutex<'a> -> (ref 'a -> 'b) -> 'b`・`with_write`（`ref mut 'a`）・`into_inner` | `sync.RWMutex` |
| `Cond` | `create`・`wait_with c m ready body :: Send<'b> => ref Cond -> ref Mutex<'a> -> (ref 'a -> bool) -> (ref mut 'a -> 'b) -> 'b`・`signal`・`broadcast`・`share` | `sync.Cond` |
| `Semaphore` | `create n`・`acquire s w`・`try_acquire s w :: bool`・`release s w`・`share s` | `semaphore.Weighted` |
| `SyncMap<K, V>` | `create`・`load`（`Copy<'v>`）・`with_value`・`store`・`load_or_store :: ('v * bool)`・`delete :: bool`・`len`・`each` | `sync.Map` |

- **`Mutex` の移設**: ネイティブのすべてのプログラム（TZ12。TZ06 から TZ11 までは tzroutine のランタイムを使うプログラムだけ）と、tzroutine のランタイムを使う WebAssembly のプログラム（`llvm::uses_tzroutine`: tzroutine の起動・`Channel`・`select`・タイマー・このページの型のどれかに届く）では、`Mutex.with_lock` はランタイムのロック（`tsuzuri_tz_mutex32_lock`。セルの 32 ビットの語の 3 状態）です。ロックは G のもので、ロックを持ったまま待てます。同じ `Mutex` を持っている G がもう一度取ると `Tsuzuri runtime: Mutex.with_lock cannot be nested` でトラップし、違う `Mutex` の入れ子は許します（順序の誤りは判定が `Mutex lock` として見つける）。TZ02・TZ03 の「スレッドのマーカーと、ロックの中の yield・待ちのトラップ」はなくなりました。tzroutine のランタイムを使わない WebAssembly のプログラムの `Mutex` の生成と規則は変わりません。
- **入れ子のトラップ**: `RwMutex` を持っている G がもう一度取る（読みの中の読みも）と `Tsuzuri runtime: RwMutex cannot be locked again by the tzroutine that holds it`。G が持つロックは、ランタイムが G ごとの一覧に持ちます。トラップ隔離ドメイン（`Domain.run`）のガードは、入ったときの深さ（`tsuzuri_tz_held_depth`）を覚え、トラップが残したロックを解放します（`tsuzuri_tz_held_restore`）。`--trap-mode return` の境界は、トラップのあとでその呼び出しの中で取ったロックだけを解放し、呼び出し元のスレッド状態を入口の状態へ戻します（GB36）。
- **`Semaphore`**: 容量が負、重みが負か容量より大きいと `Tsuzuri runtime: Semaphore weight is negative or larger than its capacity`、容量を超えて返すと `Tsuzuri runtime: Semaphore released more than it acquired` でトラップします。先着順は保証しません。
- **`Once`・`OnceValue`**: 状態の語は 0（未実行）・1（実行中）・2（完了）。関数の中から同じ `Once` を呼ぶと自分を待ち、判定がトラップにします。`OnceValue` の値は、書いてから状態を release で公開し、読む側は acquire で読みます。
- **型**: `WaitGroup`・`Once`・`Cond`・`Semaphore` は `{ block: i64 }` のオペークハンドル（構築・分解は `E1022`）で、ブロック `{ refs, word }`（`Semaphore` は容量も）は生成コードが確保し、`share` は参照数を 1 足し、最後の drop が解放します。`OnceValue<T>`（セル `(i64u * Maybe<'a>)`）・`RwMutex<T>`（セル `(i64u * 'a)`）は `Mutex<T>` と同じく 1 要素の配列のセルです。どれも非 Copy で、関数値への捕捉は `E1005` です。`RwMutex.with_read`・`with_write`・`Cond.wait_with` の結果は、`Mutex.with_lock` と同じくロック中の値への借用を持てません（`E1013`、`mutex_result_retains_borrow`。直接の呼び出しだけ、`must_apply_directly`）。`OnceValue.get` の初期化の関数が返す値はセルに残るので、借用を持てる型では、外の借用も持てません（同じ診断）。私的な組み込み（`Once.__begin`・`__end`、ハンドルの `__drop`、`SyncMap.__replace`）は std のモジュールの外では `E1022` です。
- **ターゲット**: ネイティブの macOS・Linux・Windows。既定の WebAssembly では、tzroutine を起動しないプログラムが `TZR_SINGLE`（1 本の実行）で使い、待つべき操作はその場でトラップします（`Mutex` も、このページの型を使うプログラムでは同じロックの 1 本の版）。`WaitGroup.go` は tzroutine を起動するので、`--wasm-feature jspi` のない WebAssembly では `E2000` です（`jspi` ではネイティブと同じく、待ちがその tzroutine だけを止めます）。`--trap-mode return` は `Channel` と同じく `E2000` です。

### 取り消しと ErrGroup（TZ07）

<!-- rule: TSK-029 --> <!-- rule: TSK-030 -->

Go の `context`（取り消しと期限）と `golang.org/x/sync/errgroup` に相当する opt-in のモジュールです。境界は起動した tzroutine を待つので、終わらない tzroutine は `Context` で外から止めます。取り消しは協調的です（tzroutine が `done` を見て自分で戻り、ランタイムは強制的に止めない）。

| モジュール | 関数 | Go |
| --- | --- | --- |
| `Context` | `background`・`with_cancel parent`・`with_timeout parent d`・`with_deadline parent t`（`Time.mono` の時計）・`cancel c`・`done c :: Channel<unit>`・`err c :: Maybe<Context.Error>`・`is_done c`・`deadline c :: Maybe<i64>`・`share c`・`after_func c f :: Context.AfterFunc`・`stop_after a :: bool` | `context.Background`・`WithCancel`・`WithTimeout`・`WithDeadline`・`cancel()`・`Done`・`Err`・`Deadline`・`AfterFunc` |
| `ErrGroup<'e>` | `create`・`with_context parent`・`context g`・`go g f`（`Owned.Function<unit, Result<unit, 'e>>`）・`try_go g f :: Result<unit, Owned.Function<…>>`・`set_limit g n`・`wait g :: Result<unit, 'e>`・`share g` | `errgroup.Group`・`WithContext`・`Go`・`TryGo`・`SetLimit`・`Wait` |

- **意味**: `cancel` は自分と子孫の `done`（容量 0、何も送られない `Channel<unit>`）を閉じ、`err` を `Context.Canceled` にします。一度終わった `Context` の理由（`Canceled`・`DeadlineExceeded`）は変わりません。子は親の早い期限を受け継ぎ、過ぎた期限の子はすぐに取り消されています。`background` は取り消されません。`after_func` は取り消しの後に関数を新しい tzroutine で 1 回呼びます（終わっていればすぐ）。`ErrGroup.wait` は `go` に渡した関数がすべて戻ってから戻り、最初に完了した誤り（完了の時刻の順。2 つ目以降は drop）か `Ok` を返し、グループの `Context` を取り消します。最初の誤りも取り消します。`set_limit` は同時に走る数の上限で、走っている間の変更はトラップです。
- **型**: `Context` と `Context.AfterFunc` は `{ handle: i64 }` のオペークハンドル（ランタイムレコードのアドレス。構築・分解は `E1022`）で、`share` でオーナーを増やし、最後の drop が離します。`done` のチャンネルのブロックは生成コードが確保し、ランタイムが最後の参照で `@tz.free` します。`ErrGroup` は std の Tsuzuri のレコード（`WaitGroup`・容量 1 の `Channel<'e>`・`Arc<Mutex<(i64 * i64)>>`・`Cond`・`Context`）です。どれも非 Copy で、関数値への捕捉は `E1005` です。私的な組み込み `Context.__*` は std のモジュールの外では `E1022` です。権限は `with_timeout`・`with_deadline` だけが `time` です。
- **ランタイム**: `Context` の木は 1 つのロックで守り、タイマーのロックと入れ子にしません。取り消しは明示のスタックで子孫をたどります（再帰しない）。期限は TZ05 のタイマー（種類 `CTX`、`Context` のレコードに埋め込み）で、まだ発火していない間は `Context` の参照を 1 つ持ちます。境界の終わりは、まだ発火していない期限と、呼ばれていない `after_func` の関数を止めます（TZ05 の規則）。
- **ターゲット**: ネイティブの macOS・Linux・Windows と、`--wasm-feature jspi` の wasm32。スケジューラーのタイマーを使うので、`jspi` のない WebAssembly と `--trap-mode return` は `E2000` です。

### 単一結果の並行ジョブハンドル Job（TZ17）

<!-- rule: TSK-032 --> <!-- rule: TSK-033 -->

`Job` は、新規の tzroutine で 1 個の計算を実行し、その単一結果を 1 回消費で受領する opt-in の標準モジュールです（D-68、TZ17）。異種型の複数の並行処理を起動して各結果を待機する場面で、容量 1 の `Channel` 生成・複製・送信・受信の定型記述を不要にし、送信漏れおよび二重待機を型検査で静的に防止します。

| API | 型シグネチャ | 意味 |
| --- | --- | --- |
| `Job.spawn work` | `Send<'a> => own Owned.Function<unit, 'a> -> Job<'a>` | `work` を新規 tzroutine で即座に起動し、完了を待機せず `Job<'a>` を返却する |
| `Job.wait job` | `own Job<'a> -> 'a` | `job` の完了まで待機してハンドルを消費し、結果 `'a` をムーブで返却する（同一 `Job` の再待機は `E1012`） |
| `Job.try_wait job` | `own Job<'a> -> Result<'a, Job<'a>>` | 非ブロッキングで完了を確認し、完了時は消費して `Result.Ok value`、未完了時は `Result.Error job` で所有権を返却する |
| `Job.into_channel job` | `own Job<'a> -> ReceiveOnly<'a>` | `job` を消費し、単一結果の送信直後に閉鎖される容量 1 の受信端 `ReceiveOnly<'a>` へ変換する（`select` 式での同時待機用） |

- **型とオペーク性**: `Job<'a>` は `{ rx: ReceiveOnly<'a> }` を保持する非 `Copy` のオペークレコードです（利用者コードからの構築・フィールド参照・パターン分解・レコード更新は `E1022`、`export def`／`extern def` は `E1008`、`const` 初期化は `E1026`）。`Send` かつ `Sync` であり、再利用可能な関数値への捕捉は `E1005`（`tzroutine { ... }` や `Owned.function` へのムーブは可）です。全公開関数が 1 引数のためパイプライン（`job |> Job.wait`）に対応します。
- **未待機での破棄と境界待機**: `Job<'a>` を `wait` せずスコープ終了で破棄しても呼び出し元はブロッキングしません。内部チャネルの容量が `1` のため子 tzroutine の送信も停止せず完走し、最終端の破棄時点で未受信値 `'a` が 1 回だけ破棄されます。外側の境界（`main`・`export`・`test`・`bench`）は起動済み tzroutine の完了を待機します（`TSK-012`）。
- **所有権・効果・ターゲット**: `Job.spawn` は `Owned.Function` を要求するため借用捕捉を `E1013` で拒否し、`pinned`／`main_thread` 効果を持つ処理も `E1013`（`pinned_code_spawned`／`main_thread_code_spawned`）で拒否します。効果は `Job.spawn` が `task`・`alloc`（`pure def` 内は `E1029`、`@no_alloc` 内は `E1031`）、`Job.wait` が不純呼び出し（`pure def` 内は `E1029`）であり、OS 権限は不要です。対応ターゲットはネイティブ 5 環境と `--target wasm32 --wasm-feature jspi`（`jspi` なし WASM・`--wasm-feature threads`・`--freestanding`・`--trap-mode return` は `E2000`）です。

### DataChannel

`DataChannel` は、容量の決まった MPMC のキューです（F10 Phase 2。TZ03 より前の名前は `Channel`）。予約モジュール `DataChannel` として、ソースに名前が現れたプログラムだけに読み込まれます。`DataChannel.Sender<'a>` と `DataChannel.Receiver<'a>` は、どちらも非 Copy のオペークな record（`{ block: i64 }`）で、`std/DataChannel.tz` が宣言し、drop でチャンネルを閉じる `Drop` の instance も書きます（std のモジュールが自分で宣言した型にだけ、std が `Drop` の instance を書けます。利用者が std の型に書くことは `E1016` のままです）。

| API | 型 | 意味 |
|---|---|---|
| `DataChannel.bounded n` | `Send<'a> => i64 -> (Sender<'a> * Receiver<'a>)` | 容量 `n`（1 以上）のチャンネルを作る。`n` が 0 以下ならトラップ |
| `DataChannel.send sender item` | `ref Sender<'a> -> 'a -> Result<unit, 'a>` | 要素を入れる。満杯なら待つ。受信側が 1 つも残っていないときは、待たずに `Error item` |
| `DataChannel.recv receiver` | `ref Receiver<'a> -> Maybe<'a>` | 要素を取る。空なら待つ。すべての `Sender` が drop されて空なら `None` |
| `DataChannel.clone_sender sender` | `ref Sender<'a> -> Sender<'a>` | 独立した所有者の `Sender` を作る |

- 閉じる: 最後の `Sender` の drop で、受信側は残りの要素を読み、そのあと `None` を受け取ります。最後の `Receiver` の drop で、以後の `send` は `Error` を返します。最後の端が drop されるとき、残っている要素を 1 回ずつ drop して、ブロックを解放します。`DataChannel.__close_sender`・`__close_receiver` は std 専用で、利用者が呼ぶと `E1022` です。
- 型: `DataChannel.bounded` が `Send<'a>` を求めるので、`Rc` などを運ぶチャンネルは作れません（`E1013`）。`DataChannel.bounded` をラップしたジェネリック関数を通しても同じです（型変数の `Send` は、関数を使う型ごとに検査されます）。両端は `Sync` で、`Routine.scope` の `shared` か `Arc` に入れて共有できます。両端は関数値に捕捉できません（`E1005`）。借用 `ref` なら捕捉できます。構築、フィールド参照、パターン分解は `E1022`、`export def` と `extern def` は `E1008`、`const` は `E1026` です。
- 要素と借用: 要素は `send` が戻ったあともチャンネルに残り、別のスレッドで、借用元のデータがなくなったあとに受け取られうるので、借用を持てません。`Sender<'a>` は整数 1 つのオペークな record で、`carries_loans` は型の引数を辿らず、型から要素の型が見えないので、所有権の検査が `DataChannel.send` の呼び出しで要素の借用（`Value` の loan）を調べます。要素の型が借用を持ちうる（関数値を含む）のに要素が借用を持つと `E1013`（`a channel item cannot hold a borrow`）で、引数で借りたデータを捕捉した関数も、`ref` した局所値を捕捉した関数も同じです。直接呼びで、送信側と要素を一度に渡す形だけが検査できるので、部分適用、関数値化、`|>` は、要素の型が借用を持ちうるときに `E1013`（`DataChannel.send must be fully applied directly`）です。生成した関数の引数（`$builtin` の薄い関数）は呼び出し側が検査され、利用者の関数が引数で受け取った関数値は借用を持たないと分からないので `E1013` です（引数の関数値を tzroutine に持ち込むのと同じ扱いです）。`recv` が返す要素は、入れるときに検査済みで、チャンネルから移されたものなので、借用を持ちません（受信側も借りません）。`Mutex.create` は、型（`Mutex<'a>` は `'a` を持つ配列）に関数型が見えるので、借用がロックの loan として残り、戻り値や `Routine.scope` の共有には出せません。
- 待ちの規則: ネイティブでは、`send` が満杯、`recv` が空のときは、tzroutine のスケジューラーの上で待ちます（TZ12）。待つのは、その tzroutine だけか、tzroutine でないスレッド（`main` のトップレベル、`export` を呼んだホストのスレッド）ならそのスレッドだけで、ほかの tzroutine は走り続けます。待機中の tzroutine はチャンネルの受信側・送信側のキューに並び、要素を入れた操作が受信側を 1 つ、要素を取った操作が送信側を 1 つ起こし、最後の `Sender`（`Receiver`）の drop は待っている受信側（送信側）をすべて起こします。待つ数はスレッドの数に縛られないので、互いを待つ生産者と消費者のパイプラインも `TSUZURI_MAXPROCS=1` で終わります。全員が待ちに入って起こせる要因（タイマー・netpoller の待ち・生きている共有の `Anchor`・メインスレッド自身が待っていないときの `MainThread` の未実行の関数。GB37）が残っていなければ、TZ01 の判定が `Tsuzuri runtime: all tzroutines are asleep - deadlock! (<n> waiting: DataChannel.recv, ...)`（待ちの理由は `DataChannel.send`・`DataChannel.recv`）を標準エラーに書き、待ちの関数が状態 2 を返して、生成コードがその呼び出しの位置でトラップ（assert）します。TZ12 より前の、待つスレッドがプールの未着手のジョブをワークスティールする規則、互いを待つ子タスクがスレッドの数を超えると終わらない制限、`deadlock: every task is waiting on a channel` の報告はなくなりました。
- WebAssembly: 既定の wasm32 は、tzroutine を起動しないプログラムでは 1 本の実行なので、満たされない待ちはその場でトラップします。`--wasm-feature jspi` で tzroutine を起動するプログラムでは、待つのは待つ tzroutine だけで、どれも起こせなければグルーが export の `Promise` を `RuntimeError` で拒否します（TZ09）。`--wasm-feature threads` では、待つスレッドは、仕事を取っていないワーカーがいないとき、ほかのスレッドが走っている間は、自分が進まなくても終わると分かる未着手のチャンク（チャネル待ちを行わないチャンク、または自分が受信を待っているチャネルへの回数の分かる送信だけで空きを確保できるチャンク）だけを自分のスタックの上で走らせ、そうでないチャンクは空いたワーカーへ残して脇に置きます（深さは 16 まで。GB38）。メインと Worker のすべてが待ちに入ったときに未着手のチャンクが残っていれば、チャネル待ちの 1 つを起こして任意のチャンクを手伝わせます（入れ子の `Parallel.*` の終わりを待つスレッドはほかの呼び出しのチャンクを実行しないため、その分だけ使えるスレッドが減ります）。それでも誰も動かせないとき、判定のトラップ（`RuntimeError`）になります。Worker の数は固定なので、互いを待つチャンクの数が Worker の数を超えると、ハングせずに判定のトラップになります。
- `Mutex.with_lock` の中: ネイティブと、tzroutine のランタイムを使う WebAssembly のプログラム（`llvm::uses_tzroutine`。`--wasm-feature jspi` で spawn するものを含む）では、`DataChannel.send` と `DataChannel.recv` をロックの中でも使え、ロックを持ったまま待てます（TZ12、TZ09）。それ以外の WebAssembly のプログラムでは、待つかどうかにかかわらずトラップします。待つ操作をロックの中に置かないためです。
- `--trap-mode return`: 判定は、ほかのトラップと同じく呼び出しのトラップとして境界へ返ります。境界はその呼び出しが確保したチャンネルのブロックを解放し、次の呼び出しは通常どおり動きます。
- 実装: チャンネルは、先頭の 80 バイト（容量、要素の大きさ、先頭の位置、要素数、送信側・受信側・所有者の数、ロック、2 つのキュー）と、リングバッファの 1 つのブロックです。IR がブロックを確保して初期化し、要素の drop を生成します。要素のコピー、待ち、起こし、判定は、ターゲットのランタイム（native の `src/runtime/tzroutine.c`、threads の `task-wasm-threads.c`、既定の wasm32 の `channel-wasm.ll`）です。native は、チャンネルごとのロック（ブロックの中の 1 語）で操作を守り、待機中 tzroutine のレコード（その tzroutine のスタックの上）を受信側と送信側のキューにつなぎます。threads は、共有の `epoch` で眠り、新しい仕事、グループの終わり、チャンネルの変化、競合したロックの解放のときだけ、全員が起きて条件を見直します。
- ターゲット: `DataChannel` は、ネイティブ、既定の wasm32（`--wasm-feature jspi` で tzroutine を起動するプログラムでは tzroutine のランタイムのもの）、`--wasm-feature threads` で使えます。`--freestanding` では `E2000` です。`DataChannel` を書かないプログラムの IR は変わりません。

### Regex

`Regex` は線形時間の正規表現です。`Regex.compile :: ref string -> Result<Regex, Regex.Error>` がパターン（常に `string`）を Pike VM 命令列（捕捉付きの Thompson NFA）と、AST から抽出した SIMD プレフィルタおよび UTF-8 バイトレベル NFA／DFA（状態上限付き、超過時は Pike VM へ自動フォールバック）にコンパイルします。
後戻りをしないため、信頼できないパターンや入力でも指数時間の照合は発生しません。1 回の探索（`is_match`・`find`・`find_at`・`captures`）の最悪時間計算量は $O(\text{命令数} \times \text{入力のスカラー数})$ であり、通常のパターンでは SIMD プレフィルタとバイト DFA により高速に走査します。
`captures`・`captures_utf8`・`captures_bytes` およびグループ参照（`${1}` 等）を含む `replace_all`・`replace_all_utf8` も、まず高速経路で全体一致区間 `[start, end)` を特定してから、その区間に対してのみアンカー付き Pike VM を実行します。

```text
match Regex.compile (ref "(\\w+)@(\\w+)") with
| Result.Ok re -> Regex.replace_all (ref re) (ref "${2} at ${1}") (ref "x@y")   // "y at x"
| Result.Error error -> error.message
```

- 構文は JavaScript の `u` フラグ付き正規表現の部分集合です。字義どおりの文字、`.`、class `[...]`（`-` は先頭か末尾だけ字義どおり、class 内の `[` と `&&` は未対応）、`\d`・`\w`・`\s` と否定、`\p{Name}`・`\P{Name}`（一般カテゴリーの短い名前 30 個、群 `L`・`LC`・`M`・`N`・`P`・`S`・`Z`・`C`、`Alphabetic`・`White_Space`・`Join_Control`）、`^`・`$`・`\A`・`\z`・`\b`・`\B`、`(...)`・`(?:...)`・`(?flags:...)`、パターン先頭の `(?flags)`、`*`・`+`・`?`・`{n}`・`{n,}`・`{n,m}`（`n`・`m` は 1000 以下）と lazy な `?`、制御文字と `\x41`・`\u0041`・`\u{1F600}` のエスケープを持ちます。字義どおりの `{`・`}`・`]` と未知のエスケープは誤りです。
- フラグは `i`・`m`・`s`・`u`（既定で有効）です。`\d` は `Nd`、`\s` は `White_Space`、`\w` は `Alphabetic`・`M`・`Nd`・`Pc`・`Join_Control` の和（UTS #18 附属書 C）、`\b` は前後のスカラーの `\w` 判定が異なる位置です。`(?-u)` ではこれらと畳み込みが ASCII だけになります。`i` は `CaseFolding.txt` の状態 C と S の単純な畳み込みで比べ、否定の class は畳み込んでから補集合を取ります。表は Unicode 17.0.0 です。
- `.` と class はスカラー 1 個に一致し、`string` の孤立サロゲートも 1 スカラーです。`.` は `s` なしで `\n` 以外、`^`・`$` は `m` なしで入力の先頭・末尾だけ（`$` は末尾の `\n` の前に一致しない）、`m` では `\n` の後・前にも一致します。
- 一致は leftmost-first（RE2・Rust の `regex` と同じ）です。範囲 `(start, end)` は半開区間で、`string` は UTF-16 コード単位、`utf8string`（`_utf8`）および `[ubyte]`（`_bytes`）は byte です。`find_at` は `start` より前の文字も `^`・`\b` の判定に使い、範囲外やスカラーの内部の `start` は `None` です。
- ゼロコピーのバイト列 API（`is_match_bytes`・`find_bytes`・`find_at_bytes`・`find_all_bytes`・`captures_bytes`）は、`ref [ubyte]` を UTF-8 検証コピーなしで直接検索します。不正な UTF-8 バイト列を含む入力でも範囲外アクセスや無限ループを起こさず、不正バイトはいずれの文字・クラス・`.` にも一致しない決定的な 1 バイト単位として処理されます（空一致後は 1 バイト前進します）。
- 出力バッファ再利用 API（`find_all_into`・`find_all_utf8_into`・`find_all_bytes_into`）は、すべての一致範囲 `(start, end)` を最後の引数 `output: ref mut Vec<(i64 * i64)>` に追記します（D-59 準拠：書き込み先バッファが最終引数）。呼び出し側が `Vec.clear` で再利用することで、事前構築済み DFA またはプレフィルタ高速パスにおいて検索中のヒープ確保をゼロにできます。
- スタック値反復子 API（`find_iter`・`find_utf8_iter`・`find_bytes_iter`、戻り値はオペークな `Regex.Matches { r }` および `Regex.ByteMatches { r }`）は `Iterator<Self, (i64 * i64)>` を実装し、`for (start, end) in Regex.find_bytes_iter (ref re) (ref bytes) do ...` のように出力 `Vec` や毎要素クロージャを確保せずに一致区間を順次走査できます（C19）。
- `captures` の要素 0 は全体、要素 k は k 番目の group で、参加しなかった group は `(-1, -1)`、繰り返しの中の group は最後に参加した繰り返しの値です。`find_all` の次の探索は、空でない一致の後はその終わり、空の一致の後は次のスカラーから始めます。`split` は一致の間の部分文字列です。`replace_all` の置換文字列は `${n}` と `$$` だけを展開します。
- 後方参照、先読み・後読み、名前付き group、atomic group、所有的量指定子、`\G`・`\Z`・`\X`・`\R`・`\K` は `Unsupported` です。資源上限（パターン 65,536 コード単位、繰り返し回数 1,000、group の入れ子 64、命令 10,000、class の区間の合計 65,536（`[...]` は併合・畳み込み・否定の後の区間で数える）、命令数 × 2 ×（group 数 + 1）が 262,144）を超えると `TooLarge` で、どちらもトラップしません。
- `is_match_text`・`find_text`・`find_at_text`・`find_all_text`・`captures_text`・`replace_all_text`・`split_text` は、テキストの型（`string` か `utf8string`）に応じて `is_match`・… か `is_match_utf8`・… を呼ぶ薄い関数です（型クラス `RegexText`。`std/RegexText.tt` の opt-in のモジュールなので、ユーザーのコードでは `RegexText.RegexText<'s>` と修飾します）。`replace_all_text` の置換文字列は本文と同じ型です。
- `Regex` はオペークな非 Copy の record で、構築・フィールド・パターン分解・更新は `E1022` です。照合では変化しないので、共有借用で何度でも使え、tzroutine へ move できます。誤りの一覧と message は [言語リファレンスの Regex](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/stdlib/text/regex.md) にあります。

### Unicode

`Unicode` は Unicode 17.0.0 の UCD から生成した表を引きます。`Unicode.version ()` は `"17.0.0"`、`Unicode.property_ranges (ref name)` は `\p{name}` と同じ名前のスカラーの閉区間（昇順・連結済み。未知の名前は `None`）、`Unicode.simple_case_folding ()` は `CaseFolding.txt` の状態 C と S の組 `(c, scf c)`（`c != scf c`、`c` の昇順）を返します。この 2 つは呼び出しごとに表を読んで新しい配列を確保します。

- `Unicode.category :: utf8char -> Unicode.Category` は一般カテゴリーを返します。`Category` は短い名前（`Lu` … `Cn`）の 30 ケースの union で、`Eq` と `Display` を持ちます。
- `Unicode.normalize :: Unicode.NormalizationForm -> ref string -> string` と `is_normalized` は UAX #15 の正規化です（`Nfc`・`Nfd`・`Nfkc`・`Nfkd`）。分解は再帰的で、ハングル音節は算術で扱い、結合文字は正準結合クラスで安定に並べ替え、合成は `Full_Composition_Exclusion` を除いた一次合成だけを作ります。
- `Unicode.graphemes`・`grapheme_boundaries` は UAX #29 の拡張書記素クラスター（GB9c の InCB と GB11 の絵文字 ZWJ 列を含む）、`Unicode.words`・`word_boundaries` は UAX #29 の既定の単語境界です。境界の配列は 0 と長さを含み（空の文字列は `[0]`）、ロケールによる調整や辞書は使いません。
- `Unicode.to_lower`・`to_upper`・`to_title`・`case_fold` は `SpecialCasing.txt` の条件なしの対応を含む完全な変換で、`to_lower` は Final_Sigma を扱います。`to_title` は単語ごとに最初の cased な文字をタイトルケースにし、残りを小文字にします。`case_fold` は `CaseFolding.txt` の状態 C と F です。ロケールに依存する対応はしません。
- `utf8string` の関数は名前に `_utf8` が付き、境界の位置は byte です。`string` の孤立サロゲートは 1 スカラーとして扱い、変換されずに残ります（カテゴリーは `Cs`、書記素では Control）。
- 計算量は入力のスカラー数 $n$ と表の大きさ $t$ について $O(n \log t)$ で、正規化は連続する結合文字の並べ替え（$O(k \log k)$）を足します。結果と作業用のスカラーの配列は呼び出しごとに確保します。
表は `scripts/generate-unicode.mjs` が生成したランタイム `src/runtime/unicode.ll` の定数で、`Unicode` か `Regex` の関数を使うプログラムにだけ連結されます。版の更新は結果を変えるので、生成器の入力の SHA-256 と `Unicode.version` を同時に変えます。

### 標準ライブラリの引数の順序

標準ライブラリの関数は、その関数が読む・変換する・更新する値（対象）を、最後の引数に取ります。対象は、コレクション（`Array`・`List`・`Vec`・`Map`・`Set`・`HashMap`・`HashSet`・`Arena`・`Seq`・`Iter`・`Gen`）、`Bytes` のバイト列、文字列（`String`・`Utf8String`・`Unicode`、`Regex` の検索対象）、`Maybe`・`Result`・`IO` の値、`Matrix`・`MatrixView`・`Tensor` の view、`Json` の値・ライタ・リーダです。キー、添字、個数、位置、コールバック、区切りのようなほかの引数は、F# または .NET の順のまま、対象の前に並べます（`Map.insert key value map`、`String.sub first count text`、`Maybe.bind f maybe`、`Regex.find_at re start text`）。これで、パイプ `xs |> M.f a` と合成 `M.f a >> M.g b`（`\v -> g (f v)` に展開されます）が、どのモジュールでも同じ形で書けます。`Map`・`Set`・`Option`・`Result` の関数と `String.replicate` に当たる `String.repeat` は、F# と同じ順序です。

- 対象を複数取る関数（`append`・`zip`・`union`・`mul`）は F# の順に並べ、最後の対象が最後の引数です。一方だけを書き換える関数は、書き換えられる方が最後です（`MatrixView.copy_from source target`）。
- 対象を持たない関数（`empty`・`init`・`of_array`・`parse` など）は、この規則の外です。借用版の関数（`get_ref`・`foldr` など）は、値渡し版と同じ順序です。
- 対象は最後に移動または借用されるので、それより前の引数の式は対象を読めます（`Array.write 0 (v[1] * 10) v`）。パイプは対象を先に借りるので、`v |> Array.write 0 (v[1] * 10)` は `E1014` です。
- `Regex.replace_all` は `re replacement text` の順です。置換文字列とテキストはどちらも `ref string` なので、取り違えても型検査を通ります。`String.replace needle replacement text` も、3 つとも `ref string` です。
- 例外は次の 4 種類だけです。(1) 資源のハンドルを先に取る関数（`File`・`Net`・`Process`・`Atomic`・`Mutex`・`DataChannel`・`Rc`・`Arc`・`Owned`）。.NET のメソッドのレシーバと同じです。(2) 数式の被演算子の順で書く数値の関数（`Int`・`Math`・`Simd`・`Char`）。(3) コンパイラが呼ぶ関数（計算式ビルダーの大文字の操作と、`derive` が生成するコードが呼ぶ `Json.decode_field`・`Json.case_index`）。(4) テストとベンチマークの入口（`Gen.for_all`・`Test.*`・`Bench.*`）。

規則は `tests/std_argument_order.rs` が検査します。`std/` の `def` 行と、`Array`・`Bytes`・`List`・`Vec`・`String`・`Utf8String` の組み込み関数の型を調べ、分類していない新しい `std/` のファイルがあると失敗します。モジュールごとの表と例は [標準ライブラリの引数の順序](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/stdlib/conventions.md) にあります。

### 配列・リスト API

<!-- rule: CTL-040 --> <!-- rule: STD-001 --> <!-- rule: STD-002 --> <!-- rule: STD-003 --> <!-- rule: STD-004 --> <!-- rule: STD-007 --> <!-- rule: STD-008 -->

`Array` モジュールが提供する逐次集計関数群と、前述の [データ並列 API](#データ並列-api) は、演算順序や並列化の有無が異なる独立した API です。コンパイラが逐次集計をデータ並列処理へ自動的に切り替えることはありません。

コレクションの読み取り操作は `ref [T]` または `ref [|T|]` の共有借用参照を受け取り、コレクション全体の不要なディープコピーを発生させません。
`Array` モジュールは、[F# の `Array` モジュール](https://fsharp.github.io/fsharp-core-docs/reference/fsharp-collections-arraymodule.html)のうち `Array.Parallel` を除く 131 関数を、配列を最後の引数に取る形で提供します。引数の順は F# と同じですが、F# で配列が最後にない `get`、`set`、`sub`、`fill`、`blit`、`fold_back`、`fold_back2`、`scan_back`、`map_fold_back` だけは、配列を最後へ移しています（`Array.get index values`、`Array.fold_back f state values`）。名前は camelCase を snake_case にしたもの（`tryFind` は `try_find`、`foldBack` は `fold_back`）です。
関数の添字、個数、比較関数の戻り値は `i64` で（添字式 `xs[i]` はどの整数型でも書けます）、F# が例外を投げる場面（空配列、範囲外、長さの不一致、見つからない `find`）は安全なトラップになります。`try_item`、`try_find`、`try_head` のように `try_` が付く関数は `Maybe` を返します。
`seq` の引数は配列で受け取り（`to_seq` と `of_seq` は `Seq<'a>`）、`Choice` は `Result` に対応します。全関数の一覧と型は [Array](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/stdlib/collections/array.md) にあります。
F# にはない `at`、`count`、`index_of`、`equal`、`bsearch`、`product`、`sum_pairwise`、`sum_kahan`、`dot`、`dot_fma` と、更新の `update`、`swap`、`write`、`copy_within`、`swap_in`、`split_at_mut`、キャッシュのプリフェッチのヒントの `prefetch_read`、`prefetch_write` も提供します。
`List` モジュールは、[F# の `List` モジュール](https://fsharp.github.io/fsharp-core-docs/reference/fsharp-collections-listmodule.html)のうち、廃止予定の `nth` を除く 117 関数を、`Array` と同じ規則（snake_case の名前、リストを最後に取る引数順、`i64`、トラップと `try_`、`Choice` は `Result`、`seq` の引数はリスト）で提供します。F# でリストが最後にない `fold_back`、`fold_back2`、`scan_back`、`map_fold_back` は、リストを最後へ移しています。全関数の一覧と型は [List](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/stdlib/collections/list.md) にあります。
F# にはない `cons`（式の `x :: xs` に当たります）と `copy` も提供します。`cons`、`tail`、`map`、`mapr`、`rev`、`foldr`、`to_array` はコンパイラ組み込みで、残りは `std/List.tz` の関数です。
2 つのリストを取る関数は、F# と同じく共有する組を先に処理してから長さの違いをトラップします（`exists2` と `forall2` は、答えが決まれば長さを問いません。`fold_back2` と、コールバックのない `zip` などは先に検査します）。
リストの添字は先行する chunk の数に比例するので、`List` の関数はリストを添字で回さず、`for` で走査するか、いったん配列へコピーして処理します。F# のリストと違ってリストどうしは末尾を共有しないため、`append` や `skip` は要素を複製します。
なお、`Array.copy` および `List.copy` は、借用したコレクションの全要素を明示的に複製して新しい独立所有コレクションを構築する関数です（要素型に対して `Copy` 制約を要求します）。
要素型が何も所有せず借用も持たない `Copy` 型（整数・浮動小数点数・`bool`・文字、それらだけからなるレコード・タプル・固定長配列など）のとき、共有スライスの値の `deref`（`Array.copy`・`Array.sub`・`Array.take`・`Array.skip`・`Array.tail`・`Array.split_at` などの本体）・`Array.append`・`Array.concat`・`Vec.clone` は、要素ごとの loop ではなく `llvm.memcpy` でコピーします（PR12）。最適化の水準（`-O0` を含む）に依らずこの経路を通り、WebAssembly では `memory.copy` になります。配列・関数などを含む要素型は、従来どおり要素を 1 つずつ複製します。結果、トラップ、計算量 $O(n)$ はどちらの経路でも同じです。
排他スライス `ref mut [T..]` を受け取るその場の更新として、`Array.write`（F# 互換の名前は `Array.set`）、`Array.fill`、`Array.blit`、`Array.copy_within`、`Array.swap_in`、`Array.split_at_mut`、および `Array.sort_mut`（`Ord` による安定整列。作業領域を確保せず、NaN を含まない配列では結果が `Array.sort` と一致します）が提供されます。
`Array.copy_within source_index target_index count slice`（`Copy<'a> => i64 -> i64 -> i64 -> ref mut ['a..] -> unit`、C13）は、同じ排他スライスの中で `source_index` からの `count` 要素を `target_index` からの位置へコピーします。2 つの範囲は重なってもよく、結果は元の範囲を先にすべて読んでから書き込んだもの（C の `memmove`、Rust の `copy_within`、.NET の 1 つの配列での `Array.Copy`）と同じです。添字の順は `Array.blit` と同じで、`count >= 0`、両方の添字が 0 以上、`source_index <= length - count`、`target_index <= length - count` のどれかが偽なら、要素を書き換える前に範囲外（`index out of bounds`）でトラップします。`Array.blit` と `Array.fill` の範囲の違反は、従来どおり `assert` のトラップ（`assertion failed`）です。書き込みながらコピー元を繰り返す LZ77 の一致の展開（重なりを前から 1 要素ずつコピーした結果）は `memmove` と意味が異なるので、`copy_within` には含めません。
要素型が何も所有せず借用も持たない `Copy` 型（整数・浮動小数点数・`bool`・文字、それらだけからなるレコード・タプル・固定長配列など）のとき、`Array.blit`・`Array.copy_within`・`Array.fill` は範囲を 1 回検査したあと、要素ごとの呼び出しや境界検査なしに、それぞれ `llvm.memcpy`・`llvm.memmove`・`llvm.memset`（1 バイトの要素と、ビットがすべて 0 の数値。浮動小数点数はビットで判定するので `-0.0` は含みません）で書き込み、ほかの値の `fill` は格納のループで書き込みます。最適化の水準（`-O0` を含む）に依らずこの経路を通り、WebAssembly では bulk-memory の命令（`memory.copy`・`memory.fill`）になります。配列・関数・借用などを含む要素型は、従来どおり要素を 1 つずつ複製して書き込み、置き換えた要素を drop します（`copy_within` は、コピー元を書き換える前に読む向きで進みます）。結果と計算量 $O(n)$ はどちらの経路でも同じです。
キャッシュのプリフェッチのヒントとして、コンパイラ組み込みの `Array.prefetch_read index values`（`i64 -> ref [T] -> unit`）と `Array.prefetch_write index slice`（`i64 -> ref mut [T..] -> unit`）が提供されます（F17）。添字の要素を含むキャッシュラインを読み取り用・書き込み用にプリフェッチするよう CPU に伝えるだけで、観測できる効果を持たず、計算量は $O(1)$ です。範囲外の添字（負の値、長さ以上、空の配列）はトラップせず何もしません（範囲内のときだけ要素のアドレスを作ります）。
ネイティブの全ターゲットでは最適化の水準に依らず `@llvm.prefetch`（読み取り 0・書き込み 1、局所性 3、データキャッシュ。C の `__builtin_prefetch` の既定と同じ）に下降し、AArch64 では `prfm pldl1keep`・`prfm pstl1keep`、x86-64 では `prefetcht0` になります。WebAssembly と `--backend fast` にはプリフェッチ命令がないので、引数を評価するだけです。効果を持たないので、`@no_alloc`・`@no_copy`・`@no_trap`・`@terminates` の関数と `pure def`（`prefetch_read` だけ。`pure def` は排他参照を受け取れません）から呼べます。局所性を選ぶ形と、任意のアドレスのプリフェッチはありません。
固定長配列 `[T; N]` は `FixedArray.init f` で作れ、`ref [T]` を受け取る `Array` の関数（`sum`、`foldr`、`find` など）には名前付きの値をそのまま渡せます（配列全体の共有スライスに変換されます）。

要素の値を値として読み出すコールバック関数や、新しい所有コレクションへの要素コピーを伴う操作は、要素型に対して `Copy` 制約を要求します。
要素を共有借用参照で取り扱う関数は、非 Copy な所有要素（文字列や配列の配列）に対しても安全に適用できます。`Array` モジュールでは、その借用版の名前は F# の関数名の最初の語の直後に `r` を付けたものです（`map` に対する `mapr`、`fold` に対する `foldr`、`fold_back` に対する `foldr_back`、`try_find` に対する `try_findr`）。
借用版は `mapr`、`mapir`、`foldr`、`foldr_back`、`iterr`、`iterir`、`existsr`、`forallr`、`countr`、`findr`、`try_findr`、`minr`、`maxr`、`containsr`、`to_seqr` で、コールバックは `ref 'a` を受け取ります。`findr`、`minr`、`maxr` は要素への参照を返し、`try_findr` は `Maybe<ref T>` を返します。`List` の借用版も同じ規則で、`mapr`、`mapir`、`foldr`、`foldr_back`、`iterr`、`iterir`、`existsr`、`forallr`、`findr`、`try_findr`、`minr`、`maxr`、`containsr`、`to_seqr` です（以前の `map_ref` と `fold_ref` は `mapr` と `foldr` になりました）。`Maybe`、`Result`、`HashMap`、`HashSet`、`Parallel` の `_ref` の名前は変わりません。
`find`、`min`、`max`、`get`、`reduce` は値を返し、失敗する場面（空配列、範囲外、見つからない検索）ではトラップします。`index_of` および `bsearch` は `Maybe<i64>` を返します。
`at` は要素への参照を、`get` と `item` は要素の値を返し、いずれも範囲外の添字に対して安全にトラップします（`Maybe` を返す形は `try_item`）。`sub start count values` は不正な範囲指定に対してトラップします。
`zip` は 2 つのコレクションの長さが一致しない場合に安全にトラップします。

コレクションの走査は基本的に先頭から順に行われ、末尾からの走査を行うのは `fold_back`、`reduce_back`、`scan_back`、`find_back` など `_back` が付く関数（およびその借用版 `foldr_back`）のみです。`exists`、`forall`、`find`、`index_of`、`contains`、および `equal` は結果が確定した時点で短絡評価（早期終了）されます。
`filter` は指定された述語関数を各要素に対して 1 回ずつ呼び出し、条件を満たした Copy 要素を入力順序を維持して出力配列に格納します。
`distinct`、`distinct_by`、`except`、`count_by`、`group_by` はハッシュ表を使い、F# と同じく NaN を 1 つの値として扱います（`HashMap` のキーが自分自身と等しくないときのトラップは、これらの関数では起きません）。自分自身と等しくないキー（NaN、または NaN を含むタプルやレコード）は `Hash.hash` が同じものを同じキーとし、NaN はすべて 1 つのキー、`(0, nan)` と `(1, nan)` は別のキーです。キーは最初に現れた順に並びます。
`sum` および `product` は数値型専用の集約関数であり、空コレクションに対してはそれぞれ 0 または 1 を返し、浮動小数点数に対しても左から右への厳格な逐次加算・乗算を実行します。整数の `sum`、`sum_by`、`product` は言語の整数演算と同じく桁あふれで折り返し、トラップしません（F# の `sum` と `sum_by` は桁あふれを検査して例外にします）。
`min` および `max` は、比較によって値の改善が認められた場合にのみ最良値を更新するため、同値の要素、符号付きゼロ（`+0` と `-0`）、および先頭に現れた NaN の順序関係が忠実に維持されます。空のコレクションでは `min`、`max`、`reduce`、`average` などがトラップします。
`sort`、`rsort`、`sort_by`、`rsort_by`、`sort_with` は新しい配列を返し、`sort_mut`、`sort_by_mut`、`sort_with_mut` は排他スライスをその場で整列します。いずれも安定ソート（同値キーの入力順を保持）であり、`Array`／`List`／`Vec` の整列と `sort_by_mut`／`sort_with_mut` は長さ 16 の小ランに対する安定挿入ソート前処理ののち幅 16, 32, 64, ... のボトムアップ安定マージソートを実行します（`sort_mut` は作業領域なしの幅 1, 2, 4, ... 回転マージ、`sort_by_mut` と `sort_with_mut` は一時配列を使います）。
`sort_with` の比較関数（comparator）は左右の要素を値で受け取り、負・ゼロ・正の `i64` 値を返します（各比較で左右の要素を 1 回ずつ受け取り、同値の場合は入力順を維持します）。`sort_by` と `rsort_by` はキー `f x` を各要素につき 1 回だけ計算して、キーの `Ord` で整列します。キーが NaN の要素は、昇順でも降順でも最後に、入力の順のまま置かれます。キーの `Ord` で順序が決まる 2 つの要素（`(0, nan)` と `(1, 0.0)` など）はその順序のままで、等しくも、どちらが小さいとも言えない 2 つのうちでは、自分自身と等しくないキーを持つほうが後ろになります。
`f32` および `f64` においては、`sort`、`rsort`、`sort_with`（と `sort_with_mut`）で、比較関数呼び出し後に非数 NaN が通常の数値の後方に整列配置され、NaN 同士の元の入力順序や、デフォルト比較における符号付きゼロの入力順序が安定ソートとして保持されます。`f16`、`f128`、`decimal` の NaN と、`sort_mut` には、この特別扱いはありません。
`bsearch` は同一の順序関係であらかじめ整列済みのコレクションを入力として要求し、重複要素が存在する場合は先頭の一致インデックスを返します。

高階関数の引数順序は F# の設計規約に準拠し、関数引数を第 1 引数として受け取ります。`Array` モジュールでは `map f xs`、`mapi f xs`、`mapr f xs`、`mapir f xs`、`fold f state xs`、`foldr f state xs`、`fold_back f state xs`、`foldr_back f state xs`、`reduce f xs`、
`exists p xs`、`forall p xs`、`count p xs`、`find p xs`、`filter p xs`、`sort_with compare xs`、`sort_by project xs` となり、`List` モジュールでは `map f xs`、`mapr f xs`、`mapi f xs`、`fold f state xs`、`foldr f state xs`、`fold_back f state xs`、`reduce f xs`、`exists p xs`、`filter p xs` などとなります。
`Seq.unfold generator state`、`Seq.map f sequence`、`Seq.filter p sequence`、ならびに連想コレクション（`Map`、`Set`、`HashMap`、`HashSet`）の `fold f state collection`、および `Parallel` の各関数も同一の引数順序規約に従います（なお、サイズを第 1 引数に取る `init count f` や、コレクションのみを取る `sum` 等の引数構成は変わりません）。

```text
let xs = [1, 2, 3, 4]
let total = Array.fold (\acc x -> acc + x) 0 xs              // 10
let digits = Array.fold_back (\x acc -> acc * 10 + x) 0 xs   // 4321
let texts = ["a", "bcd"]
let lengths = texts |> Array.mapr (\t -> t.length)           // [1, 3]
```

### Bytes（バイト列のワード読み書き・検索・ゼロ確保 ASCII 整数変換・ゼロコピー操作）

予約モジュール `Bytes` は、D18 の非整列ワード読み書き組み込み（12 関数）、C16 の `Vec<ubyte>` 末尾ワード追記組み込み（6 関数）、D25 の SIMD バイト／部分列検索組み込み（7 関数。C の `memchr`・`memrchr`・`memmem` に相当）、D20 のオプトイン標準ライブラリ `std/Bytes.tz` が提供するバイトスライス直結のゼロ確保 ASCII 整数パース・桁数取得・フォーマット API（13 関数）、および D30 のゼロコピー分割・接頭辞／接尾辞判定・空白除去・SIMD 大文字小文字無視 ASCII 比較 API（12 関数）を併せ持ちます。圧縮・暗号・ハッシュ・バイナリ形式・RESP・HTTP・JSON・CSV 等のワイヤプロトコル処理で、UTF-16 `string` 経由のヒープ確保やバイト単位のシフト合成・探索・桁走査ループを手書きせずに済ませられます。

#### 非整列ワード読み書き・追記・検索（D18・C16・D25）

```text
let mut header = new [ubyte](8, \_ -> 0)
Bytes.store_u32_be 0 0x89504E47i32u (ref mut header)   // 89 50 4E 47
Bytes.store_u16_le 4 513i16u (ref mut header)          // 01 02
let magic = Bytes.load_u32_be 0 (ref header)           // 0x89504E47
let width = Bytes.load_u16_le 4 header                 // 513
let signed = (Bytes.load_u16_be 0 header) as i16       // 0x8950 は -30384
let mut out: Vec<ubyte> = Vec.with_cap 6
Bytes.push_u32_be 0x89504E47i32u (ref mut out)         // 89 50 4E 47（長さ 4）
Bytes.push_u16_le 513i16u (ref mut out)                // 01 02（長さ 6）
let line: [ubyte] = [71, 69, 84, 32, 47, 13, 10, 72, 111, 115, 116, 13, 10]   // "GET /\r\nHost\r\n"
let crlf: [ubyte] = [13, 10]
let space = Bytes.find 32 (ref line)                   // Some 3
let ending = Bytes.find_byte2 13 10 line               // Some 5（\r と \n の早い方）
let next = Bytes.find_from 6 13 line                   // Some 11（位置 6 以降の \r）
let last = Bytes.rfind 10 line                         // Some 12
let first_crlf = Bytes.find_sub (ref crlf) (ref line)      // Some 5
let last_crlf = Bytes.rfind_sub (ref crlf) (ref line)      // Some 11
```

| 関数 | 型 |
| --- | --- |
| `Bytes.load_u16_le`・`Bytes.load_u16_be` | `i64 -> ref [ubyte] -> i16u` |
| `Bytes.load_u32_le`・`Bytes.load_u32_be` | `i64 -> ref [ubyte] -> i32u` |
| `Bytes.load_u64_le`・`Bytes.load_u64_be` | `i64 -> ref [ubyte] -> i64u` |
| `Bytes.store_u16_le`・`Bytes.store_u16_be` | `i64 -> i16u -> ref mut [ubyte..] -> unit` |
| `Bytes.store_u32_le`・`Bytes.store_u32_be` | `i64 -> i32u -> ref mut [ubyte..] -> unit` |
| `Bytes.store_u64_le`・`Bytes.store_u64_be` | `i64 -> i64u -> ref mut [ubyte..] -> unit` |
| `Bytes.push_u16_le`・`Bytes.push_u16_be` | `i16u -> ref mut Vec<ubyte> -> unit` |
| `Bytes.push_u32_le`・`Bytes.push_u32_be` | `i32u -> ref mut Vec<ubyte> -> unit` |
| `Bytes.push_u64_le`・`Bytes.push_u64_be` | `i64u -> ref mut Vec<ubyte> -> unit` |
| `Bytes.append_u16_le`・`Bytes.append_u32_le`・`Bytes.append_u64_le` | `i16u/i32u/i64u -> own Vec<ubyte> -> Vec<ubyte>`（所有渡し版。D18 非整列 LE ストア `push_u*_le` へ直結） |
| `Bytes.repeat_within` | `own i64 -> own i64 -> own Vec<ubyte> -> Vec<ubyte>`（所有渡し版。D24 LZ77 周期重複コピー `Bytes.extend_repeat_within` へ直結） |
| `Bytes.find`・`Bytes.rfind` | `ubyte -> ref [ubyte] -> Maybe<i64>` |
| `Bytes.find_from` | `i64 -> ubyte -> ref [ubyte] -> Maybe<i64>` |
| `Bytes.find_byte2` | `ubyte -> ubyte -> ref [ubyte] -> Maybe<i64>` |
| `Bytes.find_byte3` | `ubyte -> ubyte -> ubyte -> ref [ubyte] -> Maybe<i64>` |
| `Bytes.find_sub`・`Bytes.rfind_sub` | `ref [ubyte] -> ref [ubyte] -> Maybe<i64>` |

- 引数は位置（`i64`）、書き込みでは値、最後にバイト列の順です（[標準ライブラリの引数の順序](#標準ライブラリの引数の順序)）。読み取りは共有の参照 `ref [ubyte]`（配列全体・スライス・固定長配列 `[ubyte; N]`）を、書き込みは排他スライス `ref mut [ubyte..]` を取ります（`let mut` の配列と `ref mut [ubyte]` の参照は配列全体の排他スライスになります）。バイト列は最後に借用されるので、その前の引数は同じバイト列を読めます（`Bytes.store_u32_le 0 (Bytes.load_u32_be 4 (ref bytes)) (ref mut bytes)`）。パイプはバイト列を先に借りるので、後ろの引数で同じバイト列を読むと `E1014` です。
- 幅を `W` バイトとすると、すべての引数を左から右へ評価した後に 1 回だけ `W <= length` かつ `0 <= position <= length - W` を検査し、偽なら範囲外（`index out of bounds`）でトラップします。検査は位置を符号なしの値として `length - W` と比べるので、負の位置や `i64` の最大値付近の位置が加算の折り返しで範囲内に見えることはありません。書き込みは検査の後に行うので、範囲外の書き込みは 1 バイトも書き換えません。
- 位置に整列の要求はありません（奇数の位置も読み書きできます）。値は符号なしで、符号付きの値が要るときは同じ幅の型へ `as` で変換します（ビットをそのまま読みます）。
- 読み取りと書き込みの効果は `trap` だけで、確保も複製もしません。`@no_alloc`・`@no_copy`・`@terminates` の関数と、読み取りは `pure def` からも呼べます（`pure def` は排他参照を受け取れません）。範囲内と証明できない呼び出しは、`@no_trap` の関数では `E1031` です。
- 範囲内と証明できる読み取り・書き込みの呼び出しは、検査を生成せず、その場で 1 回の読み書きをします（PR15。[配列の添字](#配列連結リストとレコード)と同じ解析）。証明できるのは、位置の取りうる値が `0` 以上で、長さの下限（`assert (bytes.length >= 8)` などの条件やリテラルの長さ）から `W` を引いた値以下に収まるときと、位置が `pos` か `pos + c` で、`pos >= 0 && pos <= bytes.length - k`（`c + W <= k`）が成り立つ `if` の then ブランチ・`while` の本体・`assert` の後の文で `pos` がまだ変わっていないとき（`pos = pos + c` の後は余裕が `c` 減ります。条件の中で `pos` を代入する条件は何も証明しません）です。証明した呼び出しは `@no_trap` の関数からも呼べます。
- 生成コードは、検査の後の 1 回の非整列のロード・ストア（LLVM の `load`・`store` の `i16`・`i32`・`i64`、`align 1`）です。対応するすべてのターゲット（x86-64・AArch64・wasm32・wasm64）はリトルエンディアンなので、`_le` はそのまま、`_be` は `@llvm.bswap` を 1 回挟みます。`-O3` では呼び出し元へインライン展開され、AArch64 では `ldr`・`str`（`_be` は `rev` が加わります）、x86-64 では `mov`（`_be` は `bswap` が加わります）、WebAssembly では `align=1` の `i32.load`・`i64.load` などになります（WebAssembly にはバイト順を入れ替える命令がないので、`_be` は数個のシフトと論理演算に展開されます）。結果は最適化の水準と native・WebAssembly のどれでも同じです。
- 追記（`push_*`）は値、最後に `ref mut Vec<ubyte>` の順で、`W` バイトをそのバイト順で `Vec` の末尾へ追加し、長さを `W` だけ増加させます（`let mut` の `Vec` はそのまま渡しても排他借用になります）。値の式は同じ `Vec` を読めますが、パイプは `Vec` を先に借りるので `E1014` です。容量が十分な（`length + W <= capacity`）ときは比較 1 回・非整列のストア 1 回・長さのストア 1 回だけで、不足するときだけ `Vec.extend_slice` と同じ規則（2 倍、空なら 4、それでも不足なら必要な長さ）で容量を拡張してから書きます。長さの合計が `i64` を超える場合はどの容量にも収まらず、容量の拡張が確保の大きさの検査でトラップします。効果は `alloc` だけで（論理のトラップを持たないので `@no_trap`・`@no_copy`・`@terminates` の関数から呼べます）、`@no_alloc` の関数からの呼び出しは `E1031` です。`Vec.with_cap` で最終の大きさを確保しておけば、事前のゼロ埋めなしに確保 0 回で書き込めます。`-O3` では呼び出し元へインライン展開され、AArch64・x86-64 のループでは、`ref mut` の引数の `Vec` への追記が容量との比較と分岐・語のストア・長さのストアになり（データのアドレスと容量はレジスターに残ります。`_be` は `rev`・`bswap` が加わります）、局所の `Vec` では長さもレジスターに残り、長さのストアも除去されます。wasm32 では `Vec` の欄を反復ごとに再読み込みします。
- 検索（`find*`・`rfind*`）は、探すバイト（`find_from` では先頭に開始位置）または探す部分列 `needle`、最後に検索されるバイト列 `ref [ubyte]`（配列全体・スライス・固定長配列）の順です（`Bytes.find_sub needle bytes`）。結果は最初（`rfind*` は最後）に一致した位置（バイト列の先頭からのバイト数）の `Some`、一致がなければ `None` で、`Array.index_of`・`Utf8String.find` と同じ形です。`find_byte2`・`find_byte3` は 2・3 種類のどれかのバイトが最初に現れる位置です。空の `needle` は `find_sub` では `Some 0`、`rfind_sub` では `Some length` で、バイト列より長い `needle` は `None` です。`find_from start` は位置 `start` 以降だけを検索し、負の `start` は 0 と同じ、`start >= length` は `None` です（Java の `indexOf(ch, fromIndex)` と同じ規則で、トラップしません）。`Vec<ubyte>` は `Vec.as_slice` で渡します。
- 検索はバイト列の外を読まず、境界の検査・トラップ・確保・複製のどれも持たない純粋な関数です。`pure def` と `@no_alloc`・`@no_copy`・`@no_trap`・`@terminates` の関数から呼べます。結果はターゲット（x86-64・AArch64・wasm32・wasm64、simd128 の有無）と最適化の水準によらず同じです。
- 検索の生成コードは、native と `--wasm-feature simd128` の WebAssembly では 16 バイトのベクトル（`load <16 x i8>`、`align 1`）の走査で、64 バイト以上が残る間は 4 ブロックの比較の論理和を 1 回の `@llvm.vector.reduce.or` で調べ、一致を含むブロックだけビットマスク（`bitcast <16 x i1> to i16`）と `@llvm.cttz`（後方は `@llvm.ctlz`）で位置を求めます。残りは 16 バイトずつ、最後のブロックは直前のブロックと重ねて読み、走査済みの位置をマスクで除きます。16 バイトに満たないバイト列は 1 バイトずつ読みます。simd128 を持たない WebAssembly では、LLVM がベクトルを 1 バイトずつに分解する代わりに、8 バイトの語ごとに一致したバイトを SWAR の厳密なマスク（バイトの間の桁上がりのない形）で求めます。`find` の AArch64 の `-O3` の主ループは 64 バイトあたり `ldp` 2 回・`cmeq` 4 回・`orr` 3 回・`umaxv` 1 回と分岐で、境界の検査を含みません。
- `find_sub`・`rfind_sub` は Crochemore–Perrin の Two-Way 法（glibc の `memmem` と同じ形）で、`needle` の長さを `m`、バイト列の長さを `n` として最悪でも $O(n + m)$ 時間です（`"aaaa…ab"` のような周期的な入力でも二次時間になりません）。比較する位置について何も分かっていない（Two-Way の記憶が 0 の）とき、`needle` の先頭と末尾のバイトが両方一致する次の位置まで同じベクトルの走査で進みます。50 回の走査の前進が平均 8 バイト未満になった検索では、走査をやめて Two-Way だけで進みます（Rust の `memchr` クレートと同じ規則）。長さ 1 の `needle` は `find`・`rfind` と同じ走査です。`rfind_sub` は、逆順に読んだ `needle` とバイト列に同じ探索を行います。
- 利用者が検査を外す形（unchecked の関数やフラグ）と、任意のレコードをバイト列として再解釈する形はありません。

#### ゼロ確保 ASCII 整数パース・フォーマット（D20）

| 関数 | 型 | 用途 |
| --- | --- | --- |
| `Bytes.parse_i64` | `ref [ubyte] -> Maybe<i64>` | スライス全体の符号付き 10 進 ASCII 整数パース（`[+-]?[0-9]+`） |
| `Bytes.parse_u64` | `ref [ubyte] -> Maybe<i64u>` | スライス全体の符号なし 10 進 ASCII 整数パース（`\+?[0-9]+`） |
| `Bytes.parse_hex` | `ref [ubyte] -> Maybe<i64u>` | スライス全体の符号なし 16 進 ASCII 整数パース（`[0-9a-fA-F]+`、`0x` 接頭辞・符号不可） |
| `Bytes.read_i64` | `own i64 -> ref [ubyte] -> Maybe<(i64 * i64)>` | オフセット `start` から連続する符号付き 10 進 ASCII 整数を読み `(value, next_offset)` を返す |
| `Bytes.read_u64` | `own i64 -> ref [ubyte] -> Maybe<(i64u * i64)>` | オフセット `start` から連続する符号なし 10 進 ASCII 整数を読み `(value, next_offset)` を返す |
| `Bytes.read_hex` | `own i64 -> ref [ubyte] -> Maybe<(i64u * i64)>` | オフセット `start` から連続する符号なし 16 進 ASCII 整数を読み `(value, next_offset)` を返す |
| `Bytes.digits_i64` | `own i64 -> i64` | 符号付き 10 進 ASCII 表現の必要バイト数（負符号 `-` を含み `1..=20`） |
| `Bytes.digits_u64` | `own i64u -> i64` | 符号なし 10 進 ASCII 表現の必要バイト数（`1..=20`） |
| `Bytes.hex_digits` | `own i64u -> i64` | 符号なし 16 進 ASCII 表現の必要バイト数（`0x` なし、`1..=16`） |
| `Bytes.put_i64` | `own i64 -> own i64 -> ref mut [ubyte..] -> i64` | 位置 `position` から符号付き 10 進 ASCII を直接書き出し `position + written` を返す |
| `Bytes.put_u64` | `own i64 -> own i64u -> ref mut [ubyte..] -> i64` | 位置 `position` から符号なし 10 進 ASCII を直接書き出し `position + written` を返す |
| `Bytes.put_hex` | `own i64 -> own i64u -> ref mut [ubyte..] -> i64` | 位置 `position` から小文字 16 進 ASCII（`0x` なし）を直接書き出し `position + written` を返す |
| `Bytes.put_hex_up` | `own i64 -> own i64u -> ref mut [ubyte..] -> i64` | 位置 `position` から大文字 16 進 ASCII（`0x` なし）を直接書き出し `position + written` を返す |

- **構文規則**: 空白（前後ともスキップしない）・アンダースコア `_`・基数接頭辞（`0x`・`0X`・`0b`・`0B`）はすべて受理しません。先頭ゼロは値が表現範囲内である限り受理し（20 桁超の先頭ゼロ列も可）、符号付き 10 進では `-0`・`+0` は `0`、`i64::MIN`（`-9223372036854775808`）もオーバーフローせず正確に読み取れます。符号のみ（`"-"`・`"+"`）、空スライス、範囲外オフセット（`start < 0` または `start >= bytes.length`）、桁列途中のオーバーフロー（後続に非数字がある場合を含む）はすべて `None` を返します。
- **範囲検査と書出し**: `put_*` は必要バイト数 `written` を先に算出し、`written <= bytes.length` かつ `0 <= position <= bytes.length - written` を 1 回だけ符号なし比較で検査します。容量不足や `position < 0`・加算折り返し境界は `BoundsCheck`（`index out of bounds`）でトラップし、トラップ時は 1 バイトも書き換えません。10 進出力は `integer.ll` の 200 バイト 2 桁ルックアップテーブル（`@tz.integer.pairs`）で 2 桁単位に高速書き出しされ、`str`／書式指定 `{v:x}`・`{v:X}` と全 5 ホストおよび WebAssembly の `-O0`・`-O3` で完全に一致します。
- **効果保証**: 全 13 関数がヒープ確保 0 回・`@no_alloc`・`@no_copy`・`@terminates` を満たし、パース系 6 関数と桁数系 3 関数は `pure def` かつ `@no_trap` も満たします。書出し系 4 関数は `BoundsCheck` でトラップし得るため `@no_trap` の関数からは呼べません（`E1031`）。

#### ゼロコピー分割・接頭辞／接尾辞・空白除去・SIMD 大文字小文字無視 ASCII 比較（D30）

| 関数 | 型 | 用途 |
| --- | --- | --- |
| `Bytes.split_byte` | `own ubyte -> ref [ubyte] -> Maybe<(ref [ubyte] * ref [ubyte])>` | 最初に一致した区切りバイトの前後スライス対を返却（区切りバイト自身は除外、不在時は `None`） |
| `Bytes.rsplit_byte` | `own ubyte -> ref [ubyte] -> Maybe<(ref [ubyte] * ref [ubyte])>` | 最後に一致した区切りバイトの前後スライス対を返却（不在時は `None`） |
| `Bytes.split_once` | `{ r } :: ref [ubyte] -> ref { r } [ubyte] -> Maybe<(ref [ubyte] * ref [ubyte])> { r }` | 最初に一致した部分列 `delimiter` の前後スライス対を返却（空 `delimiter` は位置 0 で一致し `Some (ref bytes[0 ..< 0], ref bytes[0 ..])`） |
| `Bytes.has_pfx` | `ref [ubyte] -> ref [ubyte] -> bool` | `bytes` が `prefix` で開始するか判定（長さ比較＋スライス等値比較。ネイティブは `@memcmp`） |
| `Bytes.has_sfx` | `ref [ubyte] -> ref [ubyte] -> bool` | `bytes` が `suffix` で終了するか判定（長さ比較＋スライス等値比較。ネイティブは `@memcmp`） |
| `Bytes.strip_prefix` | `{ r } :: ref [ubyte] -> ref { r } [ubyte] -> Maybe<ref [ubyte]> { r }` | 先頭 `prefix` が一致した場合に残余スライスを `Some` で返却、不一致時は `None` |
| `Bytes.strip_suffix` | `{ r } :: ref [ubyte] -> ref { r } [ubyte] -> Maybe<ref [ubyte]> { r }` | 末尾 `suffix` が一致した場合に残余スライスを `Some` で返却、不一致時は `None` |
| `Bytes.trim_start` | `ref [ubyte] -> ref [ubyte]` | 先頭の ASCII 空白（`0x09..=0x0D`・`0x20`）を除去したゼロコピー部分スライスを返却 |
| `Bytes.trim_end` | `ref [ubyte] -> ref [ubyte]` | 末尾の ASCII 空白（`0x09..=0x0D`・`0x20`）を除去したゼロコピー部分スライスを返却 |
| `Bytes.trim` | `ref [ubyte] -> ref [ubyte]` | 両端の ASCII 空白（`0x09..=0x0D`・`0x20`）を除去したゼロコピー部分スライスを返却 |
| `Bytes.eq_fold` | `ref [ubyte] -> ref [ubyte] -> bool` | 16 バイト SIMD（`i8ux16`）＋末尾スカラー走査による大文字小文字無視 ASCII 等値比較 |
| `Bytes.has_pfx_fold` | `ref [ubyte] -> ref [ubyte] -> bool` | 大文字小文字無視 ASCII 比較で `bytes` が `prefix` で開始するか判定 |

- **引数の順序と借用透過性**: すべての関数が標準ライブラリ規約（D-59）に従い、対象のバイトスライス `bytes` を最終引数に取ります。`split_once`・`strip_prefix`・`strip_suffix` は名前付き領域 `{ r }` により返却スライスが最終引数 `bytes` のみから借用することを契約し、第 1 引数に一時リテラル（`"GET "B`・`": "B` 等）や短寿命ローカルを渡しても `E1013` になりません（第 2 引数 `bytes` に一時値や短寿命ローカルを渡した場合は従来どおり `E1013` で拒否します）。
- **境界仕様**: `has_pfx`・`has_sfx`・`has_pfx_fold` は空の `prefix`／`suffix` に対し常に `true` を返却し、`strip_prefix`・`strip_suffix` は空の `prefix`／`suffix` に対し `bytes` 全体を `Some` で返却します。`split_once` の空 `delimiter` は `Bytes.find_sub` と同じく位置 0 で一致し `Some (ref bytes[0 ..< 0], ref bytes[0 ..])` を返却します。`trim*` は `0x09..=0x0D` と `0x20` のみを除去し、隣接する非空白バイト（`0x08`・`0x0E`・`0x1F`・`0x21`・`0xA0` 等）は保持します。
- **厳密な ASCII ケースフォールディング**: `eq_fold` および `has_pfx_fold` は `'A'..'Z'`（`0x41..=0x5A`）と `'a'..'z'`（`0x61..=0x7A`）のみを同一視し、`'@'`（`0x40`）と ``'`'``（`0x60`）、`'['`（`0x5B`）と `'{'`（`0x7B`）、および `0x80..=0xFF` の非 ASCII バイトを厳密に区別します。16 バイト単位のポータブル SIMD（`i8ux16`・`Simd.eq`・`Simd.le`・`Simd.all`）と 16 バイト未満末尾スカラー比較で構成され、全 5 ネイティブホストおよび WebAssembly の `-O0`・`-O3` で完全に同一の結果を返却します。
- **効果保証**: 全 12 関数がヒープ確保 0 回・複製 0 回・トラップ 0 回・停止性保証を満たし、`pure def`・`@no_alloc`・`@no_copy`・`@no_trap`・`@terminates` の関数から呼び出せます。

### ByteWriter（ゼロ確保インメモリバイト書式ライタと SIMD 高速エスケープ）

オプトインの予約モジュール `ByteWriter`（`std/ByteWriter.tz`、D31）は、伸長可能な `ref mut Vec<ubyte>` および固定容量カーソル `ByteWriter.SliceWriter { r }`（`ref mut { r } [ubyte..]` と現在位置 `pos: i64` を保持）に対し、中間 UTF-16 `string` や一時 `utf8string` を一切確保せずにリテラル・整数・浮動小数点・UTF-16 文字列・HTML/JSON/URL エスケープ済みテキストを直接追記する標準ライブラリです。すべての関数が D-59 に従い書き込み先（`ref mut Vec<ubyte>` または `ref mut SliceWriter { r }`）を最後の引数に取ります。

- **型**: `ByteWriter.Error`（`BufferFull`｜`InvalidPercentEscape`、`Eq` 導出）、`ByteWriter.SliceWriter { r } { buf: ref mut { r } [ubyte..], pos: i64 }`。
- **`Vec<ubyte>` 書出し（容量事前確保時はヒープ確保 0 回）**:
  - バイト・文字列: `u8`・`u16_le`・`u32_le`・`u64_le`（D18 非整列 LE ワード追記 `Bytes.push_u*_le` へ直結）・`put`・`utf8`（ゼロコピー `Vec.extend_slice`）・`str`（UTF-16 直接 UTF-8 変換、サロゲートペアは 4 バイト UTF-8、孤立サロゲートは U+FFFD）。
  - 数値: `i64`・`u64`・`hex`・`hex_up`（`integer.ll` で `Vec` 空き領域へ直接書出し）・`f64`・`f64_fixed`（`precision: 0..=4096`、`numeric.ll` の標準 `Format` と同一の最近接偶数丸めおよび `nan`・`inf`・`-inf`・`-0` 処理、範囲外精度はトラップ）。
  - 16 バイト SIMD 高速エスケープ・エンコード:
    - HTML5/OWASP: `html_esc`・`html_esc_utf8`・`html_esc_str`（`&`→`&amp;`・`<`→`&lt;`・`>`→`&gt;`・`"`→`&quot;`・`'`→`&#39;`）。
    - JSON 文字列内容（RFC 8259、外側の `"` は含まない）: `json_esc`・`json_esc_utf8`・`json_esc_str`（`"`・`\`・制御文字 `0x00..=0x1F` を `\b`/`\f`/`\n`/`\r`/`\t`/`\u00XX` へ変換、`json_esc_str` は孤立サロゲートを `\uXXXX` へ変換）。
    - URL パーセント符号化（RFC 3986）: `url_enc`（非予約文字 `A-Z a-z 0-9 - _ . ~` は 16 バイト SIMD レンジ通過、その他は大文字 `%XX`）・`url_dec_into`（`plus_as_space: bool` でクエリ用 `+`→`' '` を切替、不正な `%` 列は出力を一切変更せず `Error InvalidPercentEscape`）。
- **固定容量 `SliceWriter { r }` カーソル**:
  - `buf`・`buf_len`・`buf_rem`・`buf_bytes`・`buf_{u8,put,utf8,str,i64,u64,hex,hex_up,f64,f64_fixed,html_esc,json_esc,url_enc}`。
  - 容量不足時はトラップせず `Result.Error BufferFull` を返し、`pos` を呼び出し前の位置へ復元します（ヒープ確保 0 回）。
- **移植性**: SIMD スキャンは現行のポータブル 128-bit `Simd` 組み込み（`i8ux16`・`mask8x16`・`Simd.to_bitmask`・`Int.trailing_zeros`）と 16 バイト未満末尾スカラー処理で構成され、全 5 ネイティブホストおよび WebAssembly（`-O0`/`-O3`）で完全に同一の出力を生成します。

### Checksum（ハードウェア加速チェックサム：CRC-32・CRC-32C・Adler-32）

オプトインの予約モジュール `Checksum`（`std/Checksum.tz`、D21）は、アーカイブ・画像・通信・ストレージ形式で使用される IEEE 802.3 CRC-32（gzip・PNG・ZIP・Ethernet）、Castagnoli CRC-32C（iSCSI・RocksDB・Parquet・ext4）、および RFC 1950 Adler-32（zlib）を、ハードウェア命令による高速経路と全ターゲット共通の決定的なポータブル経路で提供します。バイト列を読むすべての関数は D-59 に従い `data: ref [ubyte]` を最後の引数に取ります。

- **IEEE 802.3 CRC-32（反射多項式 `0xEDB88320`、初期値 `0i32u`、前後ビット反転込み）**:
  - `Checksum.crc32 :: ref [ubyte] -> i32u`（空入力 `""B` は `0i32u`、`"123456789"B` は `0xCBF43926i32u`）。
  - `Checksum.crc32_update :: own i32u -> ref [ubyte] -> i32u`（任意チャンク境界での逐次更新）。
  - `Checksum.crc32_combine :: own i32u -> own i32u -> own i64 -> i32u`（`crc1 = crc32 a`・`crc2 = crc32 b`・`len2 = b.length` から元データ再走査なしに $O(\log \text{len2})$ で `crc32 (a ++ b)` を算出、`len2 <= 0` では `crc1`）。
- **Castagnoli CRC-32C（反射多項式 `0x82F63B78`、初期値 `0i32u`、前後ビット反転込み）**:
  - `Checksum.crc32c :: ref [ubyte] -> i32u`（空入力 `""B` は `0i32u`、`"123456789"B` は `0xE3069283i32u`）。
  - `Checksum.crc32c_update :: own i32u -> ref [ubyte] -> i32u`。
- **RFC 1950 Adler-32（法 `65521`、初期値 `1i32u`）**:
  - `Checksum.adler32 :: ref [ubyte] -> i32u`（空入力 `""B` は `1i32u`、`"123456789"B` は `0x091E01DEi32u`）。
  - `Checksum.adler32_update :: own i32u -> ref [ubyte] -> i32u`。
- **効果と決定性**: 7 関数すべてが `pure` かつ `@no_alloc`・`@no_copy`・`@no_trap`・`@terminates` を満たします。`x86_64`（`pclmulqdq` / `vpclmulqdq` 64 バイト折りたたみ＋SSE4.2 `crc32q`＋AVX2/SSE4.2 ベクトル Adler-32）、`aarch64`（ARMv8 `pmull` 64 バイト折りたたみ＋`crc32x`/`crc32cx`＋NEON ベクトル Adler-32）、および非対応環境・WebAssembly（Slice-by-8 テーブルおよび `simd128`/スカラー Adler-32）のいずれの経路・最適化段階（`-O0`/`-O3`）・チャンク分割でもビット単位で 100% 同一の `i32u` を返します。

### 標準コレクションの計算量

計算量は 1 回の呼び出しの最悪の時間で、コールバックの呼び出し・`Eq.eq`・`Ord.lt`・`Hash.hash`・要素 1 つの `Copy` の複製をそれぞれ $O(1)$ と数えます（入れ子のコレクションを持つ要素の複製は、その大きさの分かかります）。`n` は主な入力の要素数、`m` はもう 1 つの入力の要素数、`k` は結果の要素数です（結果が入れ子のコレクションなら入れ子の要素もすべて数え、`with_cap` などの容量を指定する関数では確保する容量、`longest_probe` では表の大きさです）。`Seq` を返す関数は `Seq` を返すまでの時間で、取り出しは 1 要素ごとに $O(1)$ です。規則は [構造化タグ](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/modules/doc-comments.md) にあります。表は `std/` の `@complexity` から `node scripts/gen-docs.mjs` が作ります。平均・償却の値は、キーのハッシュが一様に分散するときのものです。`Hash.hash` や `Eq.eq` のコスト（例えば長い文字列キーの比較）は含みません。組み込みの操作（`Vec.push`・`Array.write`・`List.cons` など）は、各モジュールのページの手書きの表にあります。`String` の `n` は `text` のコード単位数、`m` は `needle`・`separator`・`prefix`・`suffix` のコード単位数です。

**Array**

<!-- generated:complexity:Array -->
| 関数 | 計算量 | 版 | 関連 |
| --- | --- | --- | --- |
| `Array.len` | $O(1)$ | - | - |
| `Array.is_empty` | $O(1)$ | - | - |
| `Array.empty` | $O(1)$ | - | - |
| `Array.singleton` | $O(1)$ | - | - |
| `Array.create` | $O(k)$ | - | - |
| `Array.replicate` | $O(k)$ | - | - |
| `Array.zero_create` | $O(k)$ | - | - |
| `Array.init` | $O(k)$ | - | - |
| `Array.get` | $O(1)$ | - | - |
| `Array.item` | $O(1)$ | - | - |
| `Array.try_item` | $O(1)$ | - | - |
| `Array.at` | $O(1)$ | - | - |
| `Array.head` | $O(1)$ | - | - |
| `Array.try_head` | $O(1)$ | - | - |
| `Array.last` | $O(1)$ | - | - |
| `Array.try_last` | $O(1)$ | - | - |
| `Array.exactly_one` | $O(1)$ | - | - |
| `Array.try_exactly_one` | $O(1)$ | - | - |
| `Array.sub` | $O(k)$ | - | - |
| `Array.tail` | $O(n)$ | - | - |
| `Array.take` | $O(k)$ | - | - |
| `Array.skip` | $O(n)$ | - | - |
| `Array.truncate` | $O(k)$ | - | - |
| `Array.split_at` | $O(n)$ | - | - |
| `Array.take_while` | $O(k)$ | - | - |
| `Array.skip_while` | $O(n)$ | - | - |
| `Array.where` | $O(n)$ | - | - |
| `Array.filter` | $O(n)$ | - | - |
| `Array.transpose` | $O(n + k)$ | - | - |
| `Array.iter` | $O(n)$ | - | `Array.iterr` |
| `Array.iterr` | $O(n)$ | - | `Array.iter` |
| `Array.iteri` | $O(n)$ | - | `Array.iterir` |
| `Array.iterir` | $O(n)$ | - | `Array.iteri` |
| `Array.iter2` | $O(n)$ | - | - |
| `Array.iteri2` | $O(n)$ | - | - |
| `Array.map` | $O(n)$ | - | `Array.mapr` |
| `Array.mapi` | $O(n)$ | - | `Array.mapir` |
| `Array.mapr` | $O(n)$ | - | `Array.map` |
| `Array.mapir` | $O(n)$ | - | `Array.mapi` |
| `Array.map2` | $O(n)$ | - | - |
| `Array.mapi2` | $O(n)$ | - | - |
| `Array.map3` | $O(n)$ | - | - |
| `Array.map_fold` | $O(n)$ | - | - |
| `Array.map_fold_back` | $O(n)$ | - | - |
| `Array.collect` | $O(n + k)$ | - | - |
| `Array.choose` | $O(n)$ | - | - |
| `Array.fold` | $O(n)$ | - | `Array.foldr` |
| `Array.fold_monoid` | $O(n)$ | 0.1.0 | `Array.fold`, `Parallel.fold` |
| `Array.foldr` | $O(n)$ | - | `Array.fold` |
| `Array.fold2` | $O(n)$ | - | - |
| `Array.fold_back` | $O(n)$ | - | `Array.foldr_back` |
| `Array.foldr_back` | $O(n)$ | - | `Array.fold_back` |
| `Array.fold_back2` | $O(n)$ | - | - |
| `Array.reduce` | $O(n)$ | - | - |
| `Array.reduce_back` | $O(n)$ | - | - |
| `Array.scan` | $O(n)$ | - | - |
| `Array.scan_back` | $O(n)$ | - | - |
| `Array.exists` | $O(n)$ | - | `Array.existsr` |
| `Array.existsr` | $O(n)$ | - | `Array.exists` |
| `Array.exists2` | $O(n)$ | - | - |
| `Array.forall` | $O(n)$ | - | `Array.forallr` |
| `Array.forallr` | $O(n)$ | - | `Array.forall` |
| `Array.forall2` | $O(n)$ | - | - |
| `Array.count` | $O(n)$ | - | `Array.countr` |
| `Array.countr` | $O(n)$ | - | `Array.count` |
| `Array.try_find_index` | $O(n)$ | - | - |
| `Array.find_index` | $O(n)$ | - | - |
| `Array.try_find_index_back` | $O(n)$ | - | - |
| `Array.find_index_back` | $O(n)$ | - | - |
| `Array.try_find` | $O(n)$ | - | `Array.try_findr` |
| `Array.find` | $O(n)$ | - | `Array.findr` |
| `Array.try_find_back` | $O(n)$ | - | - |
| `Array.find_back` | $O(n)$ | - | - |
| `Array.try_findr` | $O(n)$ | - | `Array.try_find` |
| `Array.findr` | $O(n)$ | - | `Array.find` |
| `Array.try_pick` | $O(n)$ | - | - |
| `Array.pick` | $O(n)$ | - | - |
| `Array.partition` | $O(n)$ | - | - |
| `Array.partition_with` | $O(n)$ | - | - |
| `Array.sum` | $O(n)$ | - | `Array.sum_pairwise`, `Array.sum_kahan` |
| `Array.sum_by` | $O(n)$ | - | - |
| `Array.average` | $O(n)$ | - | - |
| `Array.average_by` | $O(n)$ | - | - |
| `Array.product` | $O(n)$ | - | - |
| `Array.min` | $O(n)$ | - | `Array.minr` |
| `Array.max` | $O(n)$ | - | `Array.maxr` |
| `Array.minr` | $O(n)$ | - | `Array.min` |
| `Array.maxr` | $O(n)$ | - | `Array.max` |
| `Array.min_by` | $O(n)$ | - | - |
| `Array.max_by` | $O(n)$ | - | - |
| `Array.compare_with` | $O(n)$ | - | - |
| `Array.containsr` | $O(n)$ | - | `Array.contains` |
| `Array.contains` | $O(n)$ | - | `Array.containsr` |
| `Array.index_of` | $O(n)$ | - | - |
| `Array.equal` | $O(n)$ | - | - |
| `Array.bsearch` | $O(\log n)$ | - | - |
| `Array.copy` | $O(n)$ | - | - |
| `Array.rev` | $O(n)$ | - | - |
| `Array.append` | $O(n + m)$ | - | - |
| `Array.zip` | $O(n)$ | - | - |
| `Array.zip3` | $O(n)$ | - | - |
| `Array.unzip` | $O(n)$ | - | - |
| `Array.unzip3` | $O(n)$ | - | - |
| `Array.all_pairs` | $O(n \cdot m)$ | - | - |
| `Array.indexed` | $O(n)$ | - | - |
| `Array.pairwise` | $O(n)$ | - | - |
| `Array.windowed` | $O(k)$ | - | - |
| `Array.chunk_by_size` | $O(k)$ | - | - |
| `Array.split_into` | $O(k)$ | - | - |
| `Array.unfold` | $O(k)$ | - | - |
| `Array.permute` | $O(n)$ | - | - |
| `Array.insert_at` | $O(n)$ | - | - |
| `Array.insert_many_at` | $O(n + m)$ | - | - |
| `Array.remove_at` | $O(n)$ | - | - |
| `Array.remove_many_at` | $O(n)$ | - | - |
| `Array.update_at` | $O(1)$ | - | - |
| `Array.set` | $O(1)$ | - | - |
| `Array.fill` | $O(n)$ | - | - |
| `Array.blit` | $O(n)$ | - | `Array.copy_within` |
| `Array.copy_within` | $O(n)$ | 0.1.0 | `Array.blit` |
| `Array.of_list` | $O(n)$ | - | - |
| `Array.of_seq` | $O(n)$ | - | - |
| `Array.to_seq` | $O(1)$ | - | `Array.to_seqr` |
| `Array.to_seqr` | $O(1)$ | - | `Array.to_seq` |
| `Array.distinct` | 平均 $O(n)$、最悪 $O(n \cdot n)$ | - | - |
| `Array.distinct_by` | 平均 $O(n)$、最悪 $O(n \cdot n)$ | - | - |
| `Array.except` | 平均 $O(n + m)$、最悪 $O(n \cdot n + m \cdot m)$ | - | - |
| `Array.count_by` | 平均 $O(n)$、最悪 $O(n \cdot n)$ | - | - |
| `Array.group_by` | 平均 $O(n)$、最悪 $O(n \cdot n)$ | - | - |
| `Array.sort` | $O(n \log n)$ | - | - |
| `Array.rsort` | $O(n \log n)$ | - | - |
| `Array.sort_with` | $O(n \log n)$ | - | - |
| `Array.sort_by` | $O(n \log n)$ | - | - |
| `Array.rsort_by` | $O(n \log n)$ | - | - |
| `Array.sort_with_mut` | $O(n \log n)$ | - | - |
| `Array.sort_by_mut` | $O(n \log n)$ | - | - |
| `Array.sort_mut` | $O(n \log^2 n)$ | - | - |
| `Array.sum_pairwise` | $O(n)$ | - | `Array.sum`, `Array.sum_kahan` |
| `Array.sum_kahan` | $O(n)$ | - | `Array.sum`, `Array.sum_pairwise` |
| `Array.dot` | $O(n)$ | - | `Array.dot_fma` |
| `Array.dot_fma` | $O(n)$ | - | `Array.dot` |
| `Array.random_shuffle_by_mut` | $O(n)$ | - | - |
| `Array.random_shuffle_by` | $O(n)$ | - | - |
| `Array.random_choice_by` | $O(1)$ | - | - |
| `Array.random_choices_by` | $O(k)$ | - | - |
| `Array.random_sample_by` | $O(n)$ | - | - |
| `Array.random_shuffle_with_mut` | $O(n)$ | - | - |
| `Array.random_shuffle_with` | $O(n)$ | - | - |
| `Array.random_choice_with` | $O(1)$ | - | - |
| `Array.random_choices_with` | $O(k)$ | - | - |
| `Array.random_sample_with` | $O(n)$ | - | - |
| `Array.random_shuffle_mut` | $O(n)$ | - | - |
| `Array.random_shuffle` | $O(n)$ | - | - |
| `Array.random_choice` | $O(1)$ | - | - |
| `Array.random_choices` | $O(k)$ | - | - |
| `Array.random_sample` | $O(n)$ | - | - |
<!-- /generated:complexity:Array -->

**Vec**

<!-- generated:complexity:Vec -->
| 関数 | 計算量 | 版 | 関連 |
| --- | --- | --- | --- |
| `Vec.iter` | $O(1)$ | - | - |
| `Vec.of_seq` | $O(n)$ | - | - |
| `Vec.of_list` | $O(n)$ | - | - |
| `Vec.set_cap` | $O(k)$ | - | - |
| `Vec.grow` | $O(k)$ | - | - |
| `Vec.reserve_mut` | $O(k)$ | 0.1.0 | - |
| `Vec.grow_mut` | $O(k)$ | 0.1.0 | `Vec.grow` |
| `Vec.pop_mut` | $O(1)$ | 0.1.0 | - |
| `Vec.clear_mut` | $O(n)$ | 0.1.0 | - |
| `Vec.truncate_mut` | $O(n)$ | 0.1.0 | - |
| `Vec.shrink` | $O(n)$ | - | - |
| `Vec.fill` | $O(n)$ | 0.1.0 | `Array.fill` |
| `Vec.resize` | $O(n + k)$ | 0.1.0 | `Vec.fill` |
| `Vec.add` | 償却 $O(1)$、最悪 $O(n)$ | - | - |
| `Vec.add_range` | 償却 $O(m)$、最悪 $O(n + m)$ | - | `Vec.extend_slice` |
| `Vec.extend_slice` | 償却 $O(m)$、最悪 $O(n + m)$ | 0.1.0 | `Vec.add_range` |
| `Vec.extend_from_within` | 償却 $O(m)$、最悪 $O(n + m)$ | 0.1.0 | `Vec.extend_slice`, `Vec.extend_within` |
| `Vec.extend_within` | 償却 $O(m)$、最悪 $O(n + m)$ | 0.1.0 | `Vec.extend_from_within` |
| `Vec.push_n` | 償却 $O(k)$、最悪 $O(n + k)$ | 0.1.0 | `Vec.resize` |
| `Vec.add_range_seq` | 償却 $O(m)$、最悪 $O(n + m)$ | - | - |
| `Vec.append` | 償却 $O(m)$、最悪 $O(n + m)$ | - | - |
| `Vec.insert` | $O(n)$ | - | - |
| `Vec.insert_range` | $O(n + m)$ | - | - |
| `Vec.insert_range_seq` | $O(n + m)$ | - | - |
| `Vec.remove_at` | $O(n)$ | - | - |
| `Vec.remove_range` | $O(n)$ | - | - |
| `Vec.remover` | $O(n)$ | - | `Vec.remove` |
| `Vec.remove` | $O(n)$ | - | `Vec.remover` |
| `Vec.remove_allr` | $O(n)$ | - | `Vec.remove_all` |
| `Vec.remove_all` | $O(n)$ | - | `Vec.remove_allr` |
| `Vec.reverse` | $O(n)$ | - | - |
| `Vec.reverse_range` | $O(n)$ | - | - |
| `Vec.sort_range` | $O(n \log^2 n)$ | - | - |
| `Vec.sort` | $O(n \log^2 n)$ | - | - |
| `Vec.sort_range_with` | $O(n \log n)$ | - | `Vec.sort_range_withr` |
| `Vec.sort_with` | $O(n \log n)$ | - | `Vec.sort_withr` |
| `Vec.sort_range_withr` | $O(n \log^2 n)$ | - | `Vec.sort_range_with` |
| `Vec.sort_withr` | $O(n \log^2 n)$ | - | `Vec.sort_with` |
| `Vec.index_ofr` | $O(n)$ | - | `Vec.index_of` |
| `Vec.index_of` | $O(n)$ | - | `Vec.index_ofr` |
| `Vec.index_of_from` | $O(n)$ | - | - |
| `Vec.index_of_range` | $O(n)$ | - | - |
| `Vec.last_index_ofr` | $O(n)$ | - | `Vec.last_index_of` |
| `Vec.last_index_of` | $O(n)$ | - | `Vec.last_index_ofr` |
| `Vec.last_index_of_from` | $O(n)$ | - | - |
| `Vec.last_index_of_range` | $O(n)$ | - | - |
| `Vec.containsr` | $O(n)$ | - | `Vec.contains` |
| `Vec.contains` | $O(n)$ | - | `Vec.containsr` |
| `Vec.find_indexr` | $O(n)$ | - | `Vec.find_index` |
| `Vec.find_index` | $O(n)$ | - | `Vec.find_indexr` |
| `Vec.find_index_from` | $O(n)$ | - | - |
| `Vec.find_index_range` | $O(n)$ | - | - |
| `Vec.find_last_indexr` | $O(n)$ | - | `Vec.find_last_index` |
| `Vec.find_last_index` | $O(n)$ | - | `Vec.find_last_indexr` |
| `Vec.find_last_index_from` | $O(n)$ | - | - |
| `Vec.find_last_index_range` | $O(n)$ | - | - |
| `Vec.existsr` | $O(n)$ | - | `Vec.exists` |
| `Vec.exists` | $O(n)$ | - | `Vec.existsr` |
| `Vec.allr` | $O(n)$ | - | `Vec.all` |
| `Vec.all` | $O(n)$ | - | `Vec.allr` |
| `Vec.findr` | $O(n)$ | - | `Vec.find` |
| `Vec.find` | $O(n)$ | - | `Vec.findr` |
| `Vec.find_lastr` | $O(n)$ | - | `Vec.find_last` |
| `Vec.find_last` | $O(n)$ | - | `Vec.find_lastr` |
| `Vec.find_all` | $O(n)$ | - | - |
| `Vec.bsearchr` | $O(\log n)$ | - | `Vec.bsearch` |
| `Vec.bsearch` | $O(\log n)$ | - | `Vec.bsearchr` |
| `Vec.bsearch_withr` | $O(\log n)$ | - | `Vec.bsearch_with` |
| `Vec.bsearch_with` | $O(\log n)$ | - | `Vec.bsearch_withr` |
| `Vec.bsearch_range` | $O(\log n)$ | - | - |
| `Vec.eachr` | $O(n)$ | - | `Vec.each` |
| `Vec.each` | $O(n)$ | - | `Vec.eachr` |
| `Vec.convert_allr` | $O(n)$ | - | `Vec.convert_all` |
| `Vec.convert_all` | $O(n)$ | - | `Vec.convert_allr` |
| `Vec.as_slice` | $O(1)$ | 0.1.0 | - |
| `Vec.as_mut_slice` | $O(1)$ | 0.1.0 | - |
| `Vec.at_mut` | $O(1)$ | 0.1.0 | - |
| `Vec.get_range` | $O(k)$ | - | - |
| `Vec.slice` | $O(k)$ | - | - |
| `Vec.copy_to_range` | $O(n)$ | - | - |
| `Vec.copy_to_at` | $O(n)$ | - | - |
| `Vec.copy_to` | $O(n)$ | - | - |
<!-- /generated:complexity:Vec -->

**Map**

<!-- generated:complexity:Map -->
| 関数 | 計算量 |
| --- | --- |
| `Map.empty` | $O(1)$ |
| `Map.singleton` | $O(1)$ |
| `Map.len` | $O(1)$ |
| `Map.is_empty` | $O(1)$ |
| `Map.chunk_count` | $O(1)$ |
| `Map.has` | $O(\log n)$ |
| `Map.get` | $O(\log n)$ |
| `Map.at` | $O(\log n)$ |
| `Map.insert` | $O(n)$ |
| `Map.remove` | $O(n)$ |
| `Map.change` | $O(n)$ |
| `Map.to_array` | $O(n)$ |
| `Map.keys` | $O(n)$ |
| `Map.values` | $O(n)$ |
| `Map.fold` | $O(n)$ |
| `Map.iter` | $O(1)$ |
| `Map.invariants_hold` | $O(n)$ |
<!-- /generated:complexity:Map -->

**Set**

<!-- generated:complexity:Set -->
| 関数 | 計算量 |
| --- | --- |
| `Set.empty` | $O(1)$ |
| `Set.singleton` | $O(1)$ |
| `Set.len` | $O(1)$ |
| `Set.is_empty` | $O(1)$ |
| `Set.chunk_count` | $O(1)$ |
| `Set.contains` | $O(\log n)$ |
| `Set.insert` | $O(n)$ |
| `Set.remove` | $O(n)$ |
| `Set.to_array` | $O(n)$ |
| `Set.fold` | $O(n)$ |
| `Set.union` | $O(n + m)$ |
| `Set.intersect` | $O(n + m)$ |
| `Set.difference` | $O(n + m)$ |
| `Set.iter` | $O(1)$ |
| `Set.invariants_hold` | $O(n)$ |
<!-- /generated:complexity:Set -->

**HashMap**

<!-- generated:complexity:HashMap -->
| 関数 | 計算量 | 版 | 関連 |
| --- | --- | --- | --- |
| `HashMap.empty` | $O(1)$ | - | - |
| `HashMap.len` | $O(1)$ | - | - |
| `HashMap.is_empty` | $O(1)$ | - | - |
| `HashMap.sip13` | $O(1)$ | - | - |
| `HashMap.with_cap` | $O(k)$ | - | - |
| `HashMap.with_seed` | $O(1)$ | - | - |
| `HashMap.with_cap_seed` | $O(k)$ | - | - |
| `HashMap.try_randomized` | $O(1)$ | - | - |
| `HashMap.randomized` | $O(1)$ | - | - |
| `HashMap.has_ref` | 平均 $O(1)$、最悪 $O(n)$ | - | `HashMap.has` |
| `HashMap.has` | 平均 $O(1)$、最悪 $O(n)$ | - | `HashMap.has_ref` |
| `HashMap.get_ref` | 平均 $O(1)$、最悪 $O(n)$ | - | `HashMap.get` |
| `HashMap.get` | 平均 $O(1)$、最悪 $O(n)$ | - | `HashMap.get_ref` |
| `HashMap.at_ref` | 平均 $O(1)$、最悪 $O(n)$ | - | `HashMap.at` |
| `HashMap.try_at_ref` | 平均 $O(1)$、最悪 $O(n)$ | - | `HashMap.at_ref` |
| `HashMap.at` | 平均 $O(1)$、最悪 $O(n)$ | - | `HashMap.at_ref` |
| `HashMap.insert_mut` | 償却 $O(1)$、最悪 $O(n \cdot n)$ | 0.1.0 | `HashMap.insert` |
| `HashMap.insert` | 償却 $O(1)$、最悪 $O(n \cdot n)$ | - | - |
| `HashMap.remove_mut` | 平均 $O(1)$、最悪 $O(n)$ | 0.1.0 | `HashMap.remove_ref` |
| `HashMap.clear_mut` | $O(k)$ | 0.1.0 | - |
| `HashMap.reserve_mut` | $O(k)$ | 0.1.0 | `HashMap.with_cap` |
| `HashMap.get_or_insert_mut` | 償却 $O(1)$、最悪 $O(n \cdot n)$ | 0.1.0 | `HashMap.get_or_insert_with_mut` |
| `HashMap.get_or_insert_with_mut` | 償却 $O(1)$、最悪 $O(n \cdot n)$ | 0.1.0 | `HashMap.get_or_insert_mut` |
| `HashMap.get_or_insert_with_ref_mut` | 償却 $O(1)$、最悪 $O(n \cdot n)$ | 0.1.0 | `HashMap.get_or_insert_with_mut` |
| `HashMap.get_or_insert` | 償却 $O(1)$、最悪 $O(n \cdot n)$ | 0.1.0 | `HashMap.get_or_insert_mut`, `HashMap.try_insert` |
| `HashMap.try_insert` | 償却 $O(1)$、最悪 $O(n \cdot n)$ | 0.1.0 | `HashMap.get_or_insert` |
| `HashMap.get_or_insert_with` | 償却 $O(1)$、最悪 $O(n \cdot n)$ | 0.1.0 | `HashMap.get_or_insert_with_mut` |
| `HashMap.remove_ref` | 平均 $O(1)$、最悪 $O(n)$ | - | `HashMap.remove` |
| `HashMap.remove` | 平均 $O(1)$、最悪 $O(n)$ | - | `HashMap.remove_ref` |
| `HashMap.longest_probe` | $O(k)$ | - | - |
| `HashMap.to_array` | $O(n)$ | - | - |
| `HashMap.keys` | $O(n)$ | - | - |
| `HashMap.values` | $O(n)$ | - | - |
| `HashMap.fold` | $O(n)$ | - | - |
| `HashMap.iter` | $O(1)$ | - | - |
<!-- /generated:complexity:HashMap -->

**HashSet**

<!-- generated:complexity:HashSet -->
| 関数 | 計算量 | 版 | 関連 |
| --- | --- | --- | --- |
| `HashSet.empty` | $O(1)$ | - | - |
| `HashSet.with_cap` | $O(k)$ | - | - |
| `HashSet.len` | $O(1)$ | - | - |
| `HashSet.is_empty` | $O(1)$ | - | - |
| `HashSet.with_seed` | $O(1)$ | - | - |
| `HashSet.with_cap_seed` | $O(k)$ | - | - |
| `HashSet.try_randomized` | $O(1)$ | - | - |
| `HashSet.randomized` | $O(1)$ | - | - |
| `HashSet.insert_mut` | 償却 $O(1)$、最悪 $O(n \cdot n)$ | 0.1.0 | `HashSet.insert` |
| `HashSet.insert` | 償却 $O(1)$、最悪 $O(n \cdot n)$ | - | - |
| `HashSet.remove_mut` | 平均 $O(1)$、最悪 $O(n)$ | 0.1.0 | `HashSet.remove_ref` |
| `HashSet.clear_mut` | $O(k)$ | 0.1.0 | - |
| `HashSet.reserve_mut` | $O(k)$ | 0.1.0 | `HashSet.with_cap` |
| `HashSet.remove_ref` | 平均 $O(1)$、最悪 $O(n)$ | - | `HashSet.remove` |
| `HashSet.remove` | 平均 $O(1)$、最悪 $O(n)$ | - | `HashSet.remove_ref` |
| `HashSet.contains_ref` | 平均 $O(1)$、最悪 $O(n)$ | - | `HashSet.contains` |
| `HashSet.contains` | 平均 $O(1)$、最悪 $O(n)$ | - | `HashSet.contains_ref` |
| `HashSet.longest_probe` | $O(k)$ | - | - |
| `HashSet.to_array` | $O(n)$ | - | - |
| `HashSet.fold` | $O(n)$ | - | - |
| `HashSet.iter` | $O(1)$ | - | - |
<!-- /generated:complexity:HashSet -->

**List**

<!-- generated:complexity:List -->
| 関数 | 計算量 | 関連 |
| --- | --- | --- |
| `List.len` | $O(1)$ | - |
| `List.is_empty` | $O(1)$ | - |
| `List.copy` | $O(n)$ | - |
| `List.empty` | $O(1)$ | - |
| `List.singleton` | $O(1)$ | - |
| `List.replicate` | $O(k)$ | - |
| `List.init` | $O(k)$ | - |
| `List.head` | $O(1)$ | - |
| `List.try_head` | $O(1)$ | - |
| `List.item` | $O(n)$ | - |
| `List.try_item` | $O(n)$ | - |
| `List.last` | $O(n)$ | - |
| `List.try_last` | $O(n)$ | - |
| `List.exactly_one` | $O(1)$ | - |
| `List.try_exactly_one` | $O(1)$ | - |
| `List.take` | $O(k)$ | - |
| `List.skip` | $O(n)$ | - |
| `List.truncate` | $O(k)$ | - |
| `List.split_at` | $O(n)$ | - |
| `List.take_while` | $O(n)$ | - |
| `List.skip_while` | $O(n)$ | - |
| `List.where` | $O(n)$ | - |
| `List.filter` | $O(n)$ | - |
| `List.transpose` | $O(n + k)$ | - |
| `List.iter` | $O(n)$ | `List.iterr` |
| `List.iterr` | $O(n)$ | `List.iter` |
| `List.iteri` | $O(n)$ | `List.iterir` |
| `List.iterir` | $O(n)$ | `List.iteri` |
| `List.iter2` | $O(n)$ | - |
| `List.iteri2` | $O(n)$ | - |
| `List.mapi` | $O(n)$ | `List.mapir` |
| `List.mapir` | $O(n)$ | `List.mapi` |
| `List.map2` | $O(n)$ | - |
| `List.mapi2` | $O(n)$ | - |
| `List.map3` | $O(n)$ | - |
| `List.map_fold` | $O(n)$ | - |
| `List.map_fold_back` | $O(n)$ | - |
| `List.collect` | $O(n + k)$ | - |
| `List.choose` | $O(n)$ | - |
| `List.fold` | $O(n)$ | - |
| `List.fold2` | $O(n)$ | - |
| `List.fold_back` | $O(n)$ | `List.foldr_back` |
| `List.foldr_back` | $O(n)$ | `List.fold_back` |
| `List.fold_back2` | $O(n)$ | - |
| `List.reduce` | $O(n)$ | - |
| `List.reduce_back` | $O(n)$ | - |
| `List.scan` | $O(n)$ | - |
| `List.scan_back` | $O(n)$ | - |
| `List.exists` | $O(n)$ | `List.existsr` |
| `List.existsr` | $O(n)$ | `List.exists` |
| `List.exists2` | $O(n + m)$ | - |
| `List.forall` | $O(n)$ | `List.forallr` |
| `List.forallr` | $O(n)$ | `List.forall` |
| `List.forall2` | $O(n + m)$ | - |
| `List.try_find_index` | $O(n)$ | - |
| `List.find_index` | $O(n)$ | - |
| `List.try_find_index_back` | $O(n)$ | - |
| `List.find_index_back` | $O(n)$ | - |
| `List.try_find` | $O(n)$ | `List.try_findr` |
| `List.find` | $O(n)$ | `List.findr` |
| `List.try_find_back` | $O(n)$ | - |
| `List.find_back` | $O(n)$ | - |
| `List.try_findr` | $O(n)$ | `List.try_find` |
| `List.findr` | $O(n)$ | `List.find` |
| `List.try_pick` | $O(n)$ | - |
| `List.pick` | $O(n)$ | - |
| `List.partition` | $O(n)$ | - |
| `List.partition_with` | $O(n)$ | - |
| `List.sum` | $O(n)$ | - |
| `List.sum_by` | $O(n)$ | - |
| `List.average` | $O(n)$ | - |
| `List.average_by` | $O(n)$ | - |
| `List.min` | $O(n)$ | `List.minr` |
| `List.max` | $O(n)$ | `List.maxr` |
| `List.minr` | $O(n)$ | `List.min` |
| `List.maxr` | $O(n)$ | `List.max` |
| `List.min_by` | $O(n)$ | - |
| `List.max_by` | $O(n)$ | - |
| `List.compare_with` | $O(n + m)$ | - |
| `List.containsr` | $O(n)$ | `List.contains` |
| `List.contains` | $O(n)$ | `List.containsr` |
| `List.append` | $O(n + m)$ | - |
| `List.concat` | $O(n + k)$ | - |
| `List.zip` | $O(n)$ | - |
| `List.zip3` | $O(n)$ | - |
| `List.unzip` | $O(n)$ | - |
| `List.unzip3` | $O(n)$ | - |
| `List.all_pairs` | $O(n \cdot m)$ | - |
| `List.indexed` | $O(n)$ | - |
| `List.pairwise` | $O(n)$ | - |
| `List.windowed` | $O(n + k)$ | - |
| `List.chunk_by_size` | $O(n)$ | - |
| `List.split_into` | $O(n)$ | - |
| `List.unfold` | $O(k)$ | - |
| `List.permute` | $O(n)$ | - |
| `List.insert_at` | $O(n)$ | - |
| `List.insert_many_at` | $O(n + m)$ | - |
| `List.remove_at` | $O(n)$ | - |
| `List.remove_many_at` | $O(n)$ | - |
| `List.update_at` | $O(n)$ | - |
| `List.of_array` | $O(n)$ | - |
| `List.of_seq` | $O(n)$ | - |
| `List.to_seqr` | $O(n)$ | `List.to_seq` |
| `List.to_seq` | $O(n)$ | `List.to_seqr` |
| `List.distinct` | 平均 $O(n)$、最悪 $O(n \cdot n)$ | - |
| `List.distinct_by` | 平均 $O(n)$、最悪 $O(n \cdot n)$ | - |
| `List.except` | 平均 $O(n + m)$、最悪 $O(n \cdot n + n \cdot m + m \cdot m)$ | - |
| `List.count_by` | 平均 $O(n)$、最悪 $O(n \cdot n)$ | - |
| `List.group_by` | 平均 $O(n)$、最悪 $O(n \cdot n)$ | - |
| `List.sort` | $O(n \log n)$ | - |
| `List.rsort` | $O(n \log n)$ | - |
| `List.sort_with` | $O(n \log n)$ | - |
| `List.sort_by` | $O(n \log n)$ | - |
| `List.rsort_by` | $O(n \log n)$ | - |
| `List.random_shuffle_by` | $O(n)$ | - |
| `List.random_shuffle_with` | $O(n)$ | - |
| `List.random_choice_by` | $O(n)$ | - |
| `List.random_choice_with` | $O(n)$ | - |
| `List.random_choices_by` | $O(n + k)$ | - |
| `List.random_choices_with` | $O(n + k)$ | - |
| `List.random_sample_by` | $O(n)$ | - |
| `List.random_sample_with` | $O(n)$ | - |
| `List.random_shuffle` | $O(n)$ | - |
| `List.random_choice` | $O(n)$ | - |
| `List.random_choices` | $O(n + k)$ | - |
| `List.random_sample` | $O(n)$ | - |
<!-- /generated:complexity:List -->

**String**

<!-- generated:complexity:String -->
| 関数 | 計算量 |
| --- | --- |
| `String.len` | $O(1)$ |
| `String.find` | $O(n + m)$ |
| `String.rfind` | $O(n + m)$ |
| `String.contains` | $O(n + m)$ |
| `String.has_pfx` | $O(m)$ |
| `String.has_sfx` | $O(m)$ |
| `String.slice` | $O(k)$ |
| `String.sub` | $O(k)$ |
| `String.decode_at` | $O(1)$ |
| `String.chars` | $O(n)$ |
| `String.join` | $O(n + k)$ |
| `String.concat` | $O(n + k)$ |
| `String.split` | $O(n + m)$ |
| `String.trim_start` | $O(n)$ |
| `String.trim_end` | $O(n)$ |
| `String.trim` | $O(n)$ |
| `String.lower` | $O(n)$ |
| `String.upper` | $O(n)$ |
| `String.repeat` | $O(k)$ |
| `String.replace` | $O(n + m + k)$ |
<!-- /generated:complexity:String -->

### 演算子

演算子の優先順位は、結合強度が低い順（順位 1 が最も弱く、順位 16 が最も強い）に以下の表のとおり定義されています。べき乗演算子 `**` は右結合であり、その他の二項演算子はすべて左結合です。

| 順位 | 演算子 |
| --- | --- |
| 1 | `\|>`（パイプライン演算子）、`\|?>`（オプショナルパイプライン演算子） |
| 2 | `>>`、`<<`（関数合成演算子） |
| 3 | `\|\|`（論理和・短絡評価） |
| 4 | `&&`（論理積・短絡評価） |
| 5 | `\|`、`\|\|\|`（ビット単位の論理和） |
| 6 | `^`、`^^^`（ビット単位の排他的論理和） |
| 7 | `&`、`&&&`（ビット単位の論理積） |
| 8 | `==`、`!=`（等価比較・非等価比較） |
| 9 | `<`、`<=`、`>`、`>=`（大小順序比較） |
| 10 | `<<<`、`>>>`（ビットシフト演算子） |
| 11 | `+`、`-`（加算・減算） |
| 12 | `*`、`/`、`%`（乗算・除算・剰余） |
| 13 | `**`（べき乗・右結合） |
| 14 | 数値型キャスト `as Type` |
| 15 | 単項演算子 `-`、`+`、`!`、`~`、`~~~`、`ref`、`ref mut`、`deref`、`&`、`&mut`、`*` |
| 16 | 関数呼び出し、`.field` プロパティアクセス、`[index]` 添字インデックスアクセス、`?.field`・`?[key]` オプショナルチェイニング、`@[container]`・`?@[container]` 後置ルックアップ |

`ref`、`ref mut`、`deref`、ならびに関数引数位置に置かれた `&`、`&mut`、`*` のオペランドは、単一の構文項（順位 16 の後置演算子を含む）として扱われます。
引数位置における `&` や `*` を二項演算子として意図して記述する場合は、必ず両側に空白を置くか、空白を挟まずに密着させて記述してください（例: `a * b` または `a*b`）。

- 単項プラス `+x` は数値オペランドをそのまま返却します。単項演算子はべき乗 `**` よりも強く結合するため、例えば `-2 ** 2` は `(-2) ** 2` として解釈され、結果は `4` となります。
- `**` はべき乗演算子であり、右結合であるため `2 ** 3 ** 2` は `2 ** (3 ** 2) = 2 ** 9 = 512` と計算されます。整数型（指数も同一型）、`f32`、`f64`、および `bigint` に対して使用可能であり、組み込み型クラス `Pow` に対応します。
- ビット演算子には F# 互換の `&&&`、`|||`、`^^^`、`~~~` が用意されています。従来の `&`、`|`、`^`、`~` も完全に同一の演算に対する別名として等価に受理されます。対応する複合代入演算子 `&=`（`&&&=`）、`|=`（`|||=`）、`^=`（`^^^=`）、`<<<=`、`>>>=` も同様に両記法を等価に受理します。
- `<<<` は論理左シフト、`>>>` は右シフト演算子です。`>>>` は符号付き整数に対しては算術右シフト、符号なし整数に対しては論理右シフトとして動作します（符号付き整数に対する論理右シフトを行いたい場合は `Bits.ushr x n` を使用します）。スカラー整数型（`i8`〜`i128`、`i8u`〜`i128u`）および整数 SIMD ベクトル型を左辺とする `<<<`・`>>>`・`<<<=`・`>>>=` では、左辺と同一型に加え任意のスカラー整数型の右辺を受理し、左辺の要素ビット幅 $W$ に対して下位 $\log_2 W$ ビット（`count & (W - 1)`）でマスクしてシフトします（結果の型は常に左辺の型です）。
- `f >> g` は合成関数 `\x -> g (f x)` を表し、`f << g` は `\x -> f (g x)` を表す関数合成演算子です（ビットシフト演算子ではありません）。
- `not` は言語組み込みのファーストクラス関数 `bool -> bool` であり、パイプライン（例: `x |> not`）等で自然に使用可能です（従来の感嘆符 `!` による単項論理否定も引き続き使用できます）。`ignore` は引数を安全に評価して破棄する組み込み関数 `'a -> unit` です。
- 行頭に置かれたパイプライン演算子 `|>`・`|?>`、関数合成 `>>`／`<<`、論理演算子 `||`／`&&`、およびビット・シフト演算子 `|||`／`&&&`／`^^^`／`<<<`／`>>>` は、前行の式から継続する連続した式として括弧なしでパースされます（単体 `|` は `match` 腕や `union` 宣言の区切りと競合するため行頭継続には含めません。空白区切りの複数行関数適用は改行を跨がないため、全体を `(...)` で囲みます）。

```text
let n = [1, 2, 3]
    |> Array.sum                          // 6
let f = (\x -> x + 1) >> (\x -> x * 10)   // f 1 == 20
let g = (\x -> x + 1) << (\x -> x * 10)   // g 1 == 11
let bits = 6 &&& 3 ||| 8                  // 10
let shifted = -8 >>> 1                    // -4
let logical = Bits.ushr (-8) 28           // 15
```

組み込みの等価演算子 `==` および `!=` は、同一のスカラー型、`unit`、`string` に対して使用可能です。大小順序比較演算子は同一の数値型同士、
論理演算子は `bool` 型同士、ビット論理演算子（`&`・`|`・`^`）および剰余演算子 `%` は同一の整数型同士（シフト演算子 `<<<`・`>>>` は同一型に加え任意のスカラー整数型の右辺を受理）に対して適用可能です。算術演算子（`+`・`-`・`*`・`/`・`%`・`**`・単項 `-`）は、同一型のインスタンスが合わない場合に統一演算子表（`Add<L, R, O>`〜`Pow<L, R, O>`・`Neg<S, O>`）を検索し、接尾辞のない数値リテラルは相手の名前付き型から一意に決まる型を受け取ります（候補が複数なら `E1043`）。標準ライブラリの `Complex<'a>` は実数スカラー `'a` との `+`・`-`・`*`・`/` を両方の順で持ち、`+`・`-`・`*` および `c / s` では実数を虚部を持たない数として直接計算します（`s / c` は `Complex.div (Complex.from_real s) c` と同一です）。
算術・比較・ビット・論理演算子の被演算子が `ref T` または `ref mut T` であり、`T` の先頭の型が定まっていて参照型のままでは型検査を通らない（`E1003`・`E1005`）場合は、参照を 1 段外した `T` として型付けされます。借用で受け取る演算子にはその参照が渡され、値を取る演算子では `deref` と同じ読み出しが行われます（`string`／`utf8string` の `+` は参照の被演算子を消費せず読み取ります。`ref 'a` のような総称参照には適用されず `deref` を明記します）。
なお、代入演算子 `=` の優先順位は、すべての二項演算子よりも低く設定されています。

## 数値仕様

<!-- rule: LEX-002 --> <!-- rule: LEX-003 --> <!-- rule: LEX-009 --> <!-- rule: NUM-017 --> <!-- rule: NUM-018 --> <!-- rule: NUM-019 --> <!-- rule: NUM-020 --> <!-- rule: NUM-021 --> <!-- rule: NUM-022 --> <!-- rule: NUM-023 --> <!-- rule: NUM-027 --> <!-- rule: STD-009 --> <!-- rule: TYP-016 --> <!-- rule: TYP-027 --> <!-- rule: TYP-028 -->

<!-- rule: NUM-037 -->
整数リテラルは、通常の 10 進表記（先頭ゼロ `0123` も 8 進数ではなく 10 進数の `123` として扱われます）のほか、`0x` プレフィックスによる 16 進表記、`0b` プレフィックスによる 2 進表記に対応しており、数字と数字の間に区切り文字としてアンダースコア `_` を挿入できます（数字以外の位置の `_` は `E0001`）。
浮動小数点リテラルは `1.5`、`1e3`、`1.2e-3` などの一般的な表記に対応しています。
数値リテラルの記述では、① 型注釈・関数シグネチャ・配列要素型・演算相手などから期待型が確定している場合は**サフィックス省略を第 1 優先**とし（例: `const LEN_BASE: [i16u] = [3, 4, 5]`、`let price: d64 = 1200`、`add 12 24`）、② リテラル自身で型を一意に固定する必要がある場合は**全小文字の短縮サフィックス**（`y`、`uy`、`s`、`us`、`i`、`u`、`il`、`ul`、`q`／別名 `iq`、`uq`、`bigint` の `n`、`hf`、`f`、`lf`、`qf`、`hm`、`m`、`qm`、`r`、`qr`、`fx`／`fx<S>`、`qfx`／`qfx<S>`）を正準形として第 2 優先で使用します。型別名 `sbyte`（`= i8`）や `byte`・`ubyte`（`= i8u`）をサフィックス付きで表現する場合も、`10sbyte` ではなく `10y`、`10byte`・`10ubyte` ではなく `10uy` を優先して使用します。フォーマッタ `tsuzuri fmt` は完全型名サフィックスおよび型別名サフィックス（`10sbyte` → `10y`、`10byte`／`10ubyte`／`0xFFbyte` → `10uy`／`0xFFuy`、`3i16u` → `3us` を含む）を正準短縮サフィックスへ決定的に正規化します。互換性のため完全型名・別名サフィックス（`i8`〜`r128`、`sbyte`・`ubyte`・`byte`、および `bigint` の旧 `I`）も `E0004` なしで共存受理されます（同一トークン・同一生成コードとなり、`0xFFf`・`0xFFb` のようなサフィックスなし 16 進リテラルや `fx`／`qfx` リテラルの綴りは不変です）。なお、視認性や意味の曖昧さがある旧サフィックス `l`、`L`、`UL`、`F`、`M` は `E0001`（`invalid_numeric_literal`）で拒否されます。

| 分類 | 正準短縮サフィックス | 共存する型名・別名サフィックス | 対応する具象型 |
| --- | --- | --- | --- |
| 符号付き整数 | `y`／`s`／`i`／`il`／`q` | `i8`・`sbyte`／`i16`／`i32`／`i64`／`i128`・`iq` | `i8`／`i16`／`i32`／`i64`／`i128` |
| 符号なし整数 | `uy`／`us`／`u`／`ul`／`uq` | `i8u`・`ubyte`・`byte`／`i16u`／`i32u`／`i64u`／`i128u` | `i8u`／`i16u`／`i32u`／`i64u`／`i128u` |
| 多倍長整数 | `n` | `I` | `bigint`（例: `9999999999999999999999999999n`、`0xFFn`） |
| 2 進浮動小数点 | `hf`／`f`／`lf`／`qf` | `f16`／`f32`／`f64`／`f128` | `f16`／`f32`／`f64`／`f128` |
| 10 進浮動小数点 | `hm`／`m`／`qm` | `d32`／`d64`／`d128` | `d32`／`d64`／`d128` |
| 固定幅有理数 | `r`／`qr` | `r64`／`r128` | `r64`／`r128`（例: `0.1r`、`0.1qr`） |
| 10 進固定小数点 | `fx`・`fx<S>`／`qfx`・`qfx<S>` | —（型注釈では `fix64<S>`／`fix128<S>`） | `fix64<S>`（$0 \le S \le 18$）／`fix128<S>`（$0 \le S \le 38$。`<S>` 省略時は実効小数桁数から導出、例: `12.50fx` → `fix64<2>`、`1200fx2` → `fix64<2>`） |

16 進表記や 2 進表記のリテラルに対して浮動小数点・有理数・固定小数点サフィックスを付与することはできません（例: `0x10hf`、`0x10fx` はコンパイルエラー `E0001`）。

サフィックスを省略した数値リテラルの型推論は、トップダウンの期待型と後続の利用文脈の双方から対称的に単一化されます。
型注釈（`let price: d64 = 1200`）や型付き関数引数（`add 12 24`）に加え、サフィックスなしリテラルおよびその純リテラル算術式（単項 `+`／`-` と四則・剰余・べき乗 `+`、`-`、`*`、`/`、`%`、`**` のみで構成される式）に対しては、パイプライン左辺（`12 |> add 24`、`(10 + 2) |> add 24`）、入れ子演算・比較の対称辺（`(12 + 24) + 36m`、`(12 * 2) < price`）、ならびに配列・リスト・`if`／`elif`／`else`・`match` の先頭要素や先行分岐（`[0, price]`、`if cond then 0 else price`、`match opt with | None -> 0 | Some p -> p`）へも確定した期待型が対称的に伝播します。
二項演算・比較の両辺、配列・リストの要素、`if`／`elif`／`else` の分岐、`match` の腕の本体がすべてサフィックスなしリテラルまたはその純リテラル算術式で、その中に小数リテラルが含まれる場合は、記述順によらず全体が 1 つの浮動小数点型（型を決定する文脈が存在しない場合は `f64`）になり、整数リテラルはその型の値として解釈されます（`1 + 2.5`、`[1, 2.5]`、`if cond then 0 else 0.5`）。
また、`let values = [3, 5, 8]` のように束縛時点で未確定のサフィックスなし整数リテラルも、後続のコードで `[i64]` を要求する関数へ渡された場合は自動的に `[i64]` として単一化されます（ただし `let x = 10 / 3` のように未注釈の整数演算束縛が暗黙に非整数型へ変化することはありません）。
文脈から型を一意に特定できない場合、サフィックスなし整数リテラルの既定型は `i32` となります。`i32` の表現範囲に収まらず文脈からも型が決まらない巨大な整数リテラルはコンパイルエラー（`E1009`）となるため、`3000000000il` のように明示的なサフィックスまたは型注釈を付与してください。
浮動小数点型・decimal 型・固定小数点型・有理数型・`bigint` が期待される文脈にサフィックスなし整数リテラルを記述した場合、自動的にその型の値として解釈されます（例: `let r: f64 = 2`、`let b: bigint = 2`）。
ただし、サフィックスなし整数リテラルが 2 進または 10 進浮動小数点型（`f16`〜`f128`、`d32`〜`d128`）へ解決される際、対象型の仮数幅・有効桁数で丸めなしに厳密表現できない値（1 ulp 以上の丸めが発生する値、例: `let x: f32 = 16_777_217`、`let y: d32 = 12_345_678`、`let z: d64 = 10_000_000_000_000_001`）はコンパイル時に `E1009`（`float_literal_inexact`）で拒否されます。IEEE 754 最近接偶数丸めを意図する場合は、明示サフィックス（`16_777_217f`、`12_345_678hm`、`10_000_000_000_000_001m`）を記述します。
後続の式がサフィックスなし整数リテラルの型を整数でない型に決定した場合（例: `let n = 0` の後の `let u: unit = n`）は、`E1003`（`expected an integer, found unit`）となります。
診断の主位置は型を決定した式（この例では `let u: unit = n` の `n`）で、リテラルは関連位置（role `required_by`、`required by this integer literal`）として示されます。型を決定した式の位置を特定できない場合は、従来どおりリテラルが主位置で、関連位置はありません。
サフィックスなしの小数点または指数表記を含むリテラル（`let x = 0.1`、`let xs = [1.5, 2.5]` 等）は `Float` 制約と 10 進ソース文字列を保持して遅延型推論され、後続の利用文脈（`d64`、`f32`、`f16`、`d128` 等）から型が決定された時点で 10 進文字列から直接変換されます（中間の `f64` 2 進丸め汚染は発生しません）。型を決定する文脈が存在しない場合の既定型は `f64` です。
無名関数や部分適用の内部に残存した未確定の型変数は同一スコープ内の使用箇所から解決可能ですが、束縛自身が無原則に多相化されることはありません。
整数型と浮動小数点型の間、ならびに異なるビット幅を持つ数値型同士の暗黙の型変換は一切行われません。
型の表現範囲を超過した整数リテラルや、オーバーフローによって無限大へ丸められてしまう浮動小数点リテラルはコンパイルエラーとなります。
なお、各符号付き整数型の最小値（例: `i32` における `-2147483648`）も単一の負数リテラルとして安全に記述可能です。
2 進浮動小数点リテラルは目的のビット幅へと直接丸められ、中間表現として `f64` を経由して `f128` の精度が劣化するような事故は発生しません。

- 整数に対する `+`、`-`、`*`、`**`、単項負符号、およびビット演算は、指定されたビット幅のモジュロ算術に従って安全に折り返します。コンパイラは、オーバーフローしないと範囲から証明できた演算にだけ LLVM の `nsw`／`nuw` を書けますが（`TSUZURI_RANGE_FLAGS=proven`、既定は書かない）、値は変わりません。一方、`@checked` アノテーションが付与されたスコープ内における加減乗算および単項負符号は、オーバーフロー時にビット折り返しを行わず `OverflowException` を安全に送出します（[検査付き算術と例外](#検査付き算術と例外) 参照）。 <!-- rule: NUM-002 --> <!-- rule: NUM-003 --> <!-- rule: NUM-004 --> <!-- rule: NUM-005 -->
- 単項負符号 `-` は符号付き整数型および浮動小数点型に対して使用可能です（符号なし整数型に対する単項負符号の適用はコンパイルエラーとなります）。
- 整数の除算演算子 `/` はゼロ方向への切り捨て除算（truncate）を行い、剰余演算子 `%` は被除数と同符号の剰余を計算します。 <!-- rule: NUM-006 --> <!-- rule: NUM-007 -->
- 整数におけるゼロ除算、ならびに符号付き整数型の最小値を `-1` で除算または剰余計算する操作は、整数のオーバーフローを防ぐため安全に言語トラップが発生します。 <!-- rule: NUM-008 --> <!-- rule: NUM-009 --> <!-- rule: NUM-010 -->
- ビットシフト量は `count & (bit_width - 1)` のマスクによって安全に制限されます。`<<<` は論理左シフト、`>>>` は符号付き整数では算術右シフト、 <!-- rule: NUM-011 --> <!-- rule: NUM-012 -->
  符号なし整数では論理右シフトとして機能します（符号付き整数に対する論理右シフトは `Bits.ushr value count` を使用します）。`<<<`・`>>>` および複合代入 `<<<=`・`>>>=` では、左辺がスカラー整数型（`i8`〜`i128`、`i8u`〜`i128u`）または整数 SIMD ベクトル型のとき、左辺と同一型に加えて任意のスカラー整数型（`i64`・`i32u` 等）を右辺シフト量として指定でき、2 の補数表現の下位ビットを `count & (bit_width - 1)` でマスクして適用します（結果の型は左辺と同一です）。
- 整数におけるべき乗演算子 `**` の指数は底と同一の型である必要があり、負の指数を指定した場合は安全にトラップします。`f32` および `f64` に対する `**` は、同梱の高精度な数学ランタイムの `pow` 関数（[数学 API](#数学-api) 参照）によって厳密に計算されます。 <!-- rule: NUM-015 -->
- すべての浮動小数点型は、IEEE 754 準拠の非数（NaN）、正負の無限大（`+inf`／`-inf`）、符号付きゼロ（`+0`／`-0`）、および非正規化数を忠実に保持し、最近接偶数丸め（round to nearest, ties to even）を採用しています。 <!-- rule: NUM-025 --> <!-- rule: NUM-028 -->
  なお、NaN の内部ペイロードビット、浮動小数点例外ステータスフラグ、および実行時丸めモードの動的変更機能は安全のため外部へ公開されていません。
- NaN に対する等価比較 `==` および大小順序比較は常に `false`、非等価比較 `!=` は `true` を返します。浮動小数点におけるゼロ除算は IEEE 754 規格どおり無限大または NaN を返します。 <!-- rule: NUM-024 -->
- decimal32／64／128 の有効桁数はそれぞれ 7／16／34 桁であり、バイアス調整後の指数範囲はそれぞれ -95〜96／-383〜384／-6143〜6144 です。最小の正の非ゼロ表現可能値はそれぞれ $10^{-101}$／$10^{-398}$／$10^{-6176}$ となります。
  `f128` および decimal 型の各演算は同梱の完全なソフトウェア整数演算ルーチンによって厳密に処理され、安易に binary64 で代用されることはありません。`f16` の演算は、ビルドによって LLVM の `half` 命令か同じソフトウェア整数演算ルーチンのどちらかで処理され、結果のビットは同一です（「f16 の計算経路」節）。
- コンパイラが `fast-math` フラグ、仕様外の式の再結合、または暗黙の FMA を勝手に有効化することはありません。ホスト環境における標準的な IEEE 754 丸め環境の動作が一貫して保証されます。例外は、名前に `relaxed` を持つ GPU の API（`Gpu.init_relaxed`・`Gpu.map_relaxed`・`--emit wgsl-relaxed`）だけで、その GPU 上の結果にだけ緩い規則を適用します（「GPU Kernel」節）。CPU 上の評価は、その API でも厳密です。 <!-- rule: NUM-026 -->

数値型の明示的な型変換には `value as Type` 構文を使用します。整数のビット幅縮小変換は下位ビットをそのまま保持し、拡大変換は
元の整数の符号性に従って正しく符号拡張またはゼロ拡張を行います。浮動小数点数への型変換は目的の基数および精度へと最近接偶数丸めで変換され、
浮動小数点数から整数への変換は小数点以下をゼロ方向へ切り捨て、表現範囲外の数値は飽和（最小値または最大値へクランプ）、非数 NaN は `0` へと安全に変換されます。
また、binary 浮動小数点型と decimal 浮動小数点型の間でも直接の相互変換が完全にサポートされています。

8〜64-bit 整数と `f32`／`f64` の間、ならびに `f32` と `f64` の間の型変換には、LLVM の高効率な直接変換命令および飽和イントリンシック命令が使用されます。
組み込みの `flt`／`int` 関数と明示的な `as` キャストの間で変換セマンティクスおよびハードウェア実行パスが完全に一致するように統一されています。
`i128`、`f128`、decimal 型、および整数と `f16` の間を含む複雑な型変換についても、正確無比なソフトウェア処理パスが維持されます。`f16` と `f32`／`f64` の間の変換は、次節の経路が `half` 命令のビルドでは LLVM の `fpext`／`fptrunc` で、いずれも 1 回だけ丸めます。
CPU の専用拡張命令や SIMD 命令の活用は純粋にコンパイラ内部のコード生成最適化であり、上記の厳格な言語数値仕様が緩和されることはありません。

### 10進固定小数点プリミティブ型（`fix64<S>`・`fix128<S>`）と `Fixed` モジュール

<!-- rule: NUM-031 --> <!-- rule: NUM-032 --> <!-- rule: NUM-033 -->

`fix64<S>`（$0 \le S \le 18$、内部表現 `i64`）および `fix128<S>`（$0 \le S \le 38$、内部表現 `i128`）は、実数値 $m \times 10^{-S}$ を単一の符号付き 2 の補数整数 $m$ として保持する 10 進固定小数点プリミティブ型です。`NaN`・`±inf`・負のゼロ `-0` を持たず、`0` の内部表現は `m == 0` に一意化されています。

- **スケール引数と多相性**: `S` には非負整数リテラル、`i64` リテラル定数、またはスケール型パラメータ（`record Money<const S: i64> { amount: fix64<S> }`、`def sum :: ref [fix64<S>] -> fix64<S>`）を指定できます。型引数欠落や複数指定は `E1004`（`fixed_point_scale_arity`）、上限超過は `E1003`（`fixed_point_scale_out_of_range`）としてコンパイル時に拒否されます。
- **短縮サフィックスと厳密リテラル検査**: 短縮サフィックス `fx`／`fx<S>`（`fix64<S>`、$0 \le S \le 18$）および `qfx`／`qfx<S>`（`fix128<S>`、$0 \le S \le 38$）を使用でき、`<S>` 省略時は記述された実効小数桁数からスケール $S$ を導出します（例: `12.50fx` → `fix64<2>`、`1200fx` → `fix64<0>`、`1.2e-3fx` → `fix64<4>`。明示指定時は `1200fx2` → `fix64<2>`、`12.50qfx` → `fix128<2>`）。また、期待型が `fix64<S>` または `fix128<S>` に解決される文脈では、サフィックスなしの整数・小数・指数リテラルも 2 進浮動小数点数を経由せず直接 10 進文字列から $m = \text{value} \times 10^S$ へ変換します。$10^{-S}$ 未満の非ゼロ有効桁を含むリテラル（例: `let x: fix64<2> = 0.125`、`0.125fx2`）は暗黙の丸めを行わず `E1003`（`fixed_point_literal_inexact`）で拒否し、スケール上限超過は `E1003`（`fixed_point_scale_out_of_range`）、表現範囲超過は `E1003`（`fixed_point_literal_out_of_range`）で拒否します。
- **算術演算・丸め・オーバーフロー規則**:
  - `+`・`-`・単項 `-`・比較（`==`〜`>=`）は同一型 `fixW<S>` 同士で単一の `i64`／`i128` 命令へ降ろされ、表現誤差・丸め誤差は一切発生しません（`[fix64<S>]` の総和ループは SIMD ベクトル加算命令へ自動ベクトル化されます）。
  - `*`・`/` は倍幅中間整数（`fix64<S>` は 128-bit、`fix128<S>` は 256-bit `u64[4]`）上で正確な積 $m_a \times m_b$ またはスケーリング被除数 $m_a \times 10^S$ を計算したのち、$10^S$ または $m_b$ で対称な**最近接偶数丸め（ties-to-even）**を行います。中間値での早発オーバーフローは発生せず、丸め後の商が $W$-bit を超過したときのみ $2^W$ モジュロ折り返し（`@checked` スコープ内では `OverflowException` 送出、`--overflow-report`／`tsuzuri test` では検出報告）となります。ゼロ除算は `IntegerDivisionByZero` でトラップします。`%` はゼロ方向切り捨て除算に対応する厳密な剰余 $m_a \bmod m_b$ を返します。
  - 整数スカラーとの乗除算 OEI（`fix64<S> * i64`、`i64 * fix64<S>`、`fix64<S> / i64` および `fix128<S>` と `i128`、複合代入 `*=`・`/=` を含む）を提供し、乗算は単一の整数乗算命令、除算は最近接偶数丸めで評価されます。
- **型変換・文字列・エコシステム統合**:
  - `as` キャストは実数値ベースの変換を行い、縮小スケール時は最近接偶数丸め、整数への変換時はゼロ方向切り捨て、表現範囲外は最小値／最大値へ飽和、`NaN` は `0` となります。
  - `Display`（`str`）はスケール桁数 $S$ を保持した 10 進文字列（例: `fix64<2>` の `1.2` は `"1.20"`）を出力し、補間書式指定（`f`・`e`・精度・`+`）、`Parse`、`Hash`、`const`／`const def` コンパイル時評価、`Json`（`f64` 非経由の厳密 10 進数値トークン往復）、`Monoids.Sum`／`MaxOf`／`MinOf`、`Tensor`（インメモリ多次元配列）、および `tsuzuri prove`（加減算・比較のビットベクタ検証）に対応します。
  - 公開 C／WASM ABI（`export def`／`extern def`）やスケールメタデータを持たない外部バイナリ形式（`TensorCodec` の `.npy`／Safetensors）では、異なるスケール間の暗黙混同を防止するため直接公開・暗黙変換せず（ABI は `E1008`）、`Fixed.to_raw`／`Fixed.from_raw` で明示的に `i64`／`i128` へ変換して受け渡します。
- **`std::Fixed` モジュール（opt-in）**: `from_raw`・`to_raw`・`scale`、1 ulp の丸めも許容しない `div_exact`・`mul_exact`・`rescale_exact`（非ゼロ端数・ゼロ除算・オーバーフロー時は `Maybe.None`）、明示丸め `rescale_round_even`・`rescale_trunc`・`mul_trunc`・`div_trunc`、検査／飽和／折り返し算術 `checked_add`・`checked_sub`・`checked_mul`・`checked_div`・`checked_neg`・`saturating_add`・`saturating_sub`・`saturating_mul`・`wrapping_add`・`wrapping_sub`、および `abs`・`min`・`max`・`clamp`・`floor`・`ceil`・`trunc`・`round`・`round_even` を提供します。

### 固定幅有理数プリミティブ型（`r64`・`r128`）と `Rational` モジュール

<!-- rule: NUM-034 --> <!-- rule: NUM-035 --> <!-- rule: NUM-036 -->

`r64`（内部表現 `{ i64, i64 }`、16 バイト）および `r128`（内部表現 `{ i128, i128 }`、32 バイト）は、ヒープ確保を一切伴わない `Copy` 値型の厳密有理数プリミティブ型です。10 進固定小数点型や浮動小数点型では循環小数となる $1/3$ や $1/7$ も丸め誤差ゼロで表現します。

- **内部表現と対称有効範囲（遅延約分モデル）**:
  - 内部表現は常に $d \ge 1$ かつ $|n| \le M_W, 1 \le d \le M_W$（$M_W = 2^{W-1} - 1$）を満たします。2 の補数の最小値 $-2^{W-1}$ を分子・分母双方から除外することで、単項負号 `-x`・絶対値 `abs`・逆数 `1 / x` がオーバーフローしない数学的対称性を保証します。`Default` 値は正準ゼロ `{ 0, 1 }` です。
  - 連続する加減算・乗除算における毎回の GCD 計算コストを回避するため、未約分状態（$\gcd(|n|, d) > 1$）を内部表現として許容する**遅延約分（Lazy Reduction）**を採用しています。未約分状態は外部から観測不能であり、`==`／`<`（倍幅交差乗算 $n_a d_b \lesseqgtr n_b d_a$）・`Hash.hash`・`Display`（整数値は `"k"`、非整数値は既約分数 `"p/q"`）・`Rational.num`／`den`／`to_pair`・`Json` 出力のすべてが既約正準形（$n = 0 \implies d = 1$、$n \ne 0 \implies \gcd(|n|, d) = 1$）と完全に一致します。
- **リテラルとサフィックス**:
  - 正準短縮サフィックス `r`／`qr`（例: `1r`・`0.125r`・`1.5e-3qr`）、共存受理される型名サフィックス `r64`／`r128`（例: `1r64`・`0.25r128`、`tsuzuri fmt` が `r`／`qr` へ正規化）、および型推論によるサフィックスなしリテラル（例: `let q: r64 = 0.1`）を、2 進浮動小数点数を経由せず直接既約分数へ厳密変換します。既約化後に分子または分母が $M_W$ を超過する場合は暗黙丸めを行わず `E1003`（`rational_literal_out_of_range`）で拒否します。
- **算術演算・オーバーフロー・スカラー OEI**:
  - `+`・`-`・`*`・`/` は、同分母の加減算と、成分のビット長から未約分の結果の分子・分母が $M_W$ 以下に収まると判定できる演算を、インラインのレジスタ命令で直接実行します。収まると判定できない場合だけ、ランタイムで Binary GCD（Stein 法）と事前約分付き倍幅整数演算（`r64` は 128-bit、`r128` は固定 4 語 256-bit）を実行します。
  - 既約化後も $|n| > M_W$ または $d > M_W$ となる場合は、折り返し（モジュロ演算）が有理数としての意味を持たないため、既定で `RationalOverflow` トラップを送出します。`@checked` スコープ内では `Exception.OverflowException` へ変換され `try` で捕捉可能です。ゼロ除算は `IntegerDivisionByZero` でトラップします。`%` は商の整数切り捨て $\text{trunc}(a / b)$ に対する厳密剰余 $a - \text{trunc}(a / b) \cdot b$ を返します。
  - `std/Rational.tz` により、`r64` と `i64`、および `r128` と `i128` の四則演算 OEI（`+`・`-`・`*`・`/`、左右双方向、複合代入 `+=`・`-=`・`*=`・`/=`、`@checked` 対応を含む）を提供します。
- **型変換・文字列・エコシステム統合**:
  - `as` キャスト: `r64 -> r128` および `i8..i32u -> r64`・`i8..i64u -> r128` は完全無損失、`i64`/`i64u`/`i128`/`i128u -> rW` は上限超過時に最寄りの表現可能整数 $\pm M_W / 1$ へ飽和、`r128 -> r64` は連分数展開（Stern–Brocot 木）による分母上限 $M_{64}$ 以下の最良有理近似、`f16..d128 -> rW` は実数値を連分数展開で最良有理近似（`NaN` は `0`、`±inf` は `±M_W / 1`）、`rW -> f16..d128` は単一ステップの最近接偶数丸め、`rW -> 整数型` はゼロ方向切り捨て＋飽和、`fixW<S> <-> rW` は相互変換（縮小・非 10 進分母は最近接偶数丸め＋飽和）として動作します。
  - `Display`・補間書式指定（既定分数表記、および `.Nf`／`.Ne` による最近接偶数丸め 10 進小数／指数表記）・`Parse`（`"p/q"`・整数・小数・指数表記を受理し既約化）・`Hash`・`const`／`const def` コンパイル時評価・`Json`（整数は JSON 数値、非整数は文字列 `"p/q"` で無損失往復し、入力時は JSON 数値トークンも厳密受理）・`Monoids.Sum`／`Monoids.Product`／`MaxOf`／`MinOf` に対応します。公開 C／WASM ABI では内部の不変条件（$d \ge 1$・対称範囲）を保護するため直接公開せず（`E1008`）、境界ではタプルまたは整数へ明示変換します。
- **`Rational` 組み込みモジュール**: `make`・`checked_make`・`num`・`den`・`to_pair`・`reciprocal`・`checked_reciprocal`・`checked_add`・`checked_sub`・`checked_mul`・`checked_div`・`powi`・`abs`・`floor`・`ceil`・`trunc`・`round`・`round_even`・`approximate`（Stern–Brocot 木による指定最大分母以下の最良有理近似）を提供します。

### f16 の計算経路

`f16` の `+`、`-`、`*`、`/`、比較、`Math.sqrt`、および `f32`／`f64` との `as` は、ビルドごとにコンパイル時に一度だけ決まる次のいずれかの経路で処理されます。経路が違っても結果のビットは同一です。丸め、非正規化数、符号付きゼロ、オーバーフロー（無限大）に加え、NaN の符号と quiet 化、ペイロードの破棄も同じです。

| ビルド | 演算・比較・`Math.sqrt` | `f16` と `f32`／`f64` の間の `as` |
|---|---|---|
| WASM（`wasm32`／`wasm64`）と、下に挙げないビルド | ソフトウェア | ソフトウェア |
| AArch64（既定の `--cpu generic` を含む） | `half` 命令 | `half` 命令 |
| x86-64 の `--cpu native`、F16C を持つホスト | ソフトウェア | `f16`→`f32`／`f64` と `f32`→`f16` は F16C（`vcvtph2ps`／`vcvtps2ph`）、`f64`→`f16` はソフトウェア |
| x86-64 の `--cpu native`、AVX512-FP16 を持つホスト | `half` 命令 | `half` 命令 |

- 経路は、ターゲットの OS とアーキテクチャ、`--cpu`、コンパイラが動くホストの機能（`--cpu native` の x86-64 だけ。`is_x86_feature_detected!` で `f16c` と `avx512fp16` を調べます）から決まる純関数です。利用者が選ぶオプションも環境変数もありません。能力が確認できなければソフトウェア経路に戻ります。`--cpu native` の x86-64 は、選んだ命令（`-mf16c`、`-mavx512fp16`）を clang にも明示して渡し、LLVM がライブラリ関数の呼び出しへ下げることがないようにします。`@cpu` の版は、本体に `half` の命令があるとき、その命令の特徴を同じ経路から引き継ぎます。`tsuzuri test` と `tsuzuri bench` は `--cpu generic` として選びます。
- `half` 命令の経路は、演算ごとに 1 回丸めます。fast-math フラグは付けず、積と和を融合せず（`a * b + c` は 2 回丸めです）、演算を並べ替えません。FEAT_FP16 のない AArch64 の CPU では、LLVM が演算ごとに `f32` へ広げて計算し、`half` へ丸め直します。`+`、`-`、`*`、`/`、平方根は、`f32` の仮数 24 bit が `f16` の仮数 11 bit の 2 倍に 2 を足した値以上なので、二重丸めにならず結果が一致します。`f64` から `f16` への変換は、`f32` を経由すると二重丸めになるため、直接の命令（AArch64 の `fcvt`、AVX512-FP16 の `vcvtsd2sh`）を持つ経路だけが `half` を使い、F16C だけのホストはソフトウェアのままです。
- 結果が NaN のときは、ハードウェアが返す符号とペイロードを使いません。ソフトウェア経路と同じく、quiet NaN `0x7E00` に、`+`・`-` では左辺、`*`・`/` では両辺の符号の排他的論理和を付けた値にそろえます。`Math.sqrt` は NaN の入力をそのまま返し、負の入力には正の `0x7E00` を返します。`as` は、入力の符号を保った目的の型の quiet NaN を返します。
- `Math.fma`、`Math.min`／`max`／`clamp`、`Math.floor`／`ceil`／`trunc`／`round`／`round_even`、整数・`f128`・decimal との `as`、表示と解析は、どのビルドでも同梱のソフトウェア経路です。定数評価はコンパイラの中で行います。単項 `-`、`Math.abs`／`copysign`／`is_nan`／`is_infinite`／`is_finite`、`Hash` は、もとから整数のビット演算で、どのビルドでも同じです。
- `f16` を使わないプログラムの生成物は、この経路の導入前と同一です。WASM の生成物は、`f16` の有無にかかわらず変わらず、`half` 命令も追加の import も持ちません。
- 速度の測定は macOS arm64（Apple M1 Max）だけです。CI では macOS arm64 と Linux arm64 の `hardware`、Linux x86-64 の F16C 変換を各 runner 上で実行し、参照とビット一致を照合します。Linux x86-64 は runner の機能により `native=conversions|hardware` を許容しますが、AVX512-FP16 の `hardware` 実行は未確認です。Windows の実行も未確認です。条件と数値は [benchmarks.md](benchmarks.md#f16-のハードウェア経路d10) にあります。

### 組み込み関数

| 組み込み関数名 | 型シグネチャおよび仕様 |
|---|---|
| `sqrt` | `fn(f64) -> f64`。負数に対しては NaN を返却 |
| `floor`、`ceil` | `fn(f64) -> f64`（床関数および天井関数） |
| `abs` | `fn(f64) -> f64`（f64 専用の絶対値関数） |
| `flt` | `fn(i64) -> f64`。巨大な整数では丸め誤差が発生する場合がある |
| `int` | `fn(f64) -> i64`。ゼロ方向への切り捨て、範囲外は飽和、NaN は 0 |
| `assert` | `fn(bool) -> unit`。引数が `false` であれば安全に言語トラップを引き起こす |
| `strdup` | `fn(ref string) -> string`。独立した新しい UTF-16 バッファをヒープ確保して所有値を生成 |
| `Utf8String.clone` | `fn(ref utf8string) -> utf8string`。従来の UTF-8 文字列バッファを複製 |
| `unreachable` | `unit -> 'a`。到達不能コードを表し必ず言語トラップを発生させる（任意の型へ単一化可能） |
| `str` | `Display<'a> => 'a -> string`。値を消費して文字列表現を生成した後に元の値を安全に解放 |
| `Owned.drop` | `'a -> unit`。値を消費し、その場でデストラクタを実行して即座にメモリを解放（[利用者定義の解放](#利用者定義の解放drop) 参照） |
| `Owned.function` | `('a -> 'b) -> Owned.Function<'a, 'b>`。引数に直接記述したラムダ式が Drop 型のリソースを捕捉可能にするラッパー |
| `Owned.call` | `ref Owned.Function<'a, 'b> -> 'a -> 'b`。捕捉環境を借用した状態で所有関数を実行。2 つの引数に直接適用した結果（`x \|> Owned.call (ref f)` を含む）は第 2 引数の借用だけを持つ。`Owned.call` から作った関数値を通した結果は第 1 引数も借用する |
| `not` | `bool -> bool`。感嘆符 `!` と同一の論理否定関数 |
| `ignore` | `'a -> unit`。渡された引数の評価値を安全に破棄する |

`sqrt`、`floor`、`ceil`、`abs`、`flt`、`int` は後方互換性のために上記の固定シグネチャを維持しており、オーバーロード関数ではありません。
組み込み関数も通常のユーザー定義関数とまったく同一のファーストクラスのカリー化関数ポインタ値であり、部分適用、パイプライン演算子、高階関数の引数渡しとして自由に使用可能です。
`str` は基本的な文字列化ユーティリティとして、`not` および `ignore` は基盤関数として無修飾で提供されています。それ以外の新規の組み込み関数は、
`Parallel.init` のように標準ライブラリのモジュール名で適切に修飾された識別子として追加されます。
修飾名 `Module.name` の解決順序は、そのモジュールのソースコードで定義された通常関数、同一修飾名を持つ組み込み関数の順に解決され、
型クラスのメソッドよりも優先して判定されます（なお、標準ライブラリのソースコードが組み込み関数と同一修飾名の関数を重複定義することは禁止されています。`E1001`）。
その他の数値型間の柔軟な変換には、前述の `as` キャスト構文を使用してください。

言語トラップは、WASM ターゲットでは `WebAssembly.RuntimeError` として送出され、
ネイティブターゲットでは LLVM の `llvm.trap` 命令によるプロセスの即時異常終了として処理されます。
`tsuzuri run` サブコマンドは、この異常終了を検知して詳細なエラー診断を出力します。なお言語仕様上、コード内部で安全に回復可能なエラーは、`@checked` アノテーションが付与された算術演算の `OverflowException` を `try` 式で捕捉する場合に厳格に限定されています（[検査付き算術と例外](#検査付き算術と例外) 参照）。
そのため、GUI アプリケーションや公開 C 言語 API の境界における不正入力の検証は、ホスト環境側でも事前に厳密に行ってください。
なお、物理メモリの確保失敗も言語トラップとなります（コンパイラが確保を省いた箇所を除きます）。トラップ発生時においてスタックアンワインド処理は実行されず、未実行の `Drop.drop` デストラクタが走ることはありません。

### 数学 API

`Math` モジュールの基本 API 群は `Float<'a>` 型クラス制約に基づいて設計されており、`f16`、`f32`、`f64`、`f128`、`d32`、`d64`、`d128` の各浮動小数点型に対して完全に型を保持したまま動作します。
整数型からの暗黙の型変換は行われません（なお前述の無修飾の `sqrt`、`floor`、`ceil`、`abs` は `f64` 専用の後方互換名であり、同一の LLVM lowering パスが使用されます）。

| 提供 API | 型シグネチャ |
|---|---|
| `sqrt`、`floor`、`ceil`、`trunc`、`round`、`round_even`、`abs` | `'a -> 'a` |
| `min`、`max`、`copysign` | `'a -> 'a -> 'a` |
| `clamp` | `'a -> 'a -> 'a -> 'a`（値・下限値・上限値） |
| `fma` | `'a -> 'a -> 'a -> 'a`（乗数・被乗数・加数、単一丸め融合積和） |
| `is_nan`、`is_infinite`、`is_finite` | `'a -> bool` |
| `pi`、`e` | 引数を取らずに対象型の定数を返す関数値（`Math.pi()` のように呼び出す） |

平方根 `sqrt` は対象の型へと正確に最近接偶数丸めを行い、負の有限値および負の無限大に対しては NaN、`sqrt(-0)` に対しては `-0` を返します。
`floor` は負の無限大方向（切り捨て）、`ceil` は正の無限大方向（切り上げ）、`trunc` はゼロ方向、`round` はちょうど中間の値をゼロから離れる方向（四捨五入）、
`round_even` は中間の値を最も近い偶数方向へと丸めます（丸め結果が 0 となる場合は元の符号ビットを忠実に保持します）。
`abs` は符号ビットをクリアし、`copysign` は第 1 引数の絶対値に対して第 2 引数の符号ビットを付与した値を返します。
`min` および `max` は NaN を伝播し、異符号のゼロ同士に対してはそれぞれ `-0` および `+0` を返します。
`clamp x low high` は `low <= high` が `false` である場合は NaN を返し、それ以外は $\min(\max(x, low), high)$ を計算します。
数学定数 `pi` および `e` は、十分な精度の 10 進定数データから目的の浮動小数点形式へと 1 回だけ正確に丸められます（引数を伴わない `Math.pi` は定数値ではなく関数ポインタ値となります）。

以下の高度な超越関数群は、`Elementary<'a>` 型クラス制約を通じて `f32` および `f64` に対して提供されています。

| 提供 API | 型シグネチャ |
|---|---|
| `sin`、`cos`、`tan`、`asin`、`acos`、`atan`、`exp`、`exp2`、`log`、`log2`、`log10`、`cbrt` | `'a -> 'a` |
| `atan2`、`pow`、`hypot` | `'a -> 'a -> 'a`（`atan2` は $y$、$x$ の順序） |

精度契約として、最終計算結果の誤差は厳格に 1 ulp（Unit in the Last Place）以内に抑制されます（正確丸めとは区別されます）。非 NaN の計算結果は、ネイティブと WASM、`-O0` と `-O3` の最適化レベルの相違によらず、完全に同一のビット列となることが保証されます。
ホスト OS の C 言語 `libm` には一切依存せず、同梱の musl libc 1.2.5 実装および高精度化された独自の `f64 atan2` ルーチンが使用されます（コンパイラによる `fast-math`、式の再結合、および暗黙の FMA は厳格に無効化されています）。
なお、`f16`、`f128`、および decimal 型に対する超越関数呼び出しはコンパイルエラー `E1005` として安全に拒否され、精度の低い `f64` 近似計算へ勝手に置き換えられることはありません。

- 三角関数に対する無限大の入力、`asin` および `acos` に対する定義域外の入力、および対数関数に対する負数の入力は NaN となります（対数関数に対する $\pm 0$ の入力は負の無限大 $-\infty$ を返します）。
- `sin`、`tan`、`asin`、`atan`、`cbrt` に対する $\pm 0$ は符号を忠実に保持し、`exp` および `exp2` に対する負の無限大は `+0`、正の無限大は正の無限大を返します。
- `atan2` は符号付きゼロおよび幾何学的な象限を厳密に保持します（$\text{atan2}(\pm 0, \text{負数})$ は $\pm \pi$、$\text{atan2}(\pm 0, \text{正数})$ は $\pm 0$ を返します）。
- $\text{pow}(x, \pm 0)$、$\text{pow}(1, \text{NaN})$、および $\text{pow}(-1, \pm\infty)$ は規格どおり厳密に `1` を返します。負の底に対する非整数指数の計算は NaN となります。負のゼロや負の無限大に対する奇数整数の指数は符号を正しく保持します。
- `hypot` は内部でスケーリングを行い、二乗計算に伴う中間オーバーフローやアンダーフローを完全に回避します（無限大の入力は NaN よりも優先され、正の無限大を返します）。

`Math` モジュールの各種演算自身がヒープメモリを確保することはありません（部分適用された関数ポインタ値が一般的なクロージャ環境を確保する場合を除きます）。
整数の絶対値を計算したい場合は `Int.abs` を明示的に使用してください。なお、SIMD ベクトルに対する超越関数演算、および実行時の丸めモードの動的変更は現時点でサポートされていません。

### 明示 FMA と順序付き集計

融合積和演算 `Math.fma :: Float<'a> => 'a -> 'a -> 'a -> 'a` は、引数を左から右の順序で評価し、数学的な積和演算 $x \times y + z$ を対象の浮動小数点型へと最近接偶数丸めで厳密に 1 回だけ丸めて計算します。
`f16`、`f32`、`f64`、`f128`、`d32`、`d64`、`d128` の全浮動小数点型に対応しており、decimal 型が binary 表現を経由して精度を損なうようなことはありません（なお、通常の二項演算式 `a * b + c` は乗算と加算がそれぞれ独立して丸められます）。
NaN は規格どおり伝播し、$0 \times \infty$、$\infty \times 0$、ならびに無限大の積と異符号の無限大の和は NaN となります。正確な桁落ちによってゼロとなる場合は `+0`、同符号のゼロ同士の和はその符号が保持されます。
非正規化数（subnormal）も正しく保持されます。非 NaN の計算結果は、ネイティブ環境と WASM 環境、`-O0` と `-O3` の最適化レベルによらず、完全に同一のビット値および符号となることが保証されます。

| 集計 API | 型シグネチャおよび決定論的集計順序 |
| --- | --- |
| `Array.sum_pairwise` | `Float<'a> => ref ['a] -> 'a`。隣接するペア (0,1), (2,3), ... を順次加算し、奇数個の末尾要素をそのまま次段へと繰り越す固定木構造加算 |
| `Array.sum_kahan` | `Float<'a> => ref ['a] -> 'a`。インデックス昇順による Kahan-Babuška-Neumaier 補償加算アルゴリズム |
| `Array.dot` | `Float<'a> => ref ['a] -> ref ['a] -> 'a`。`+0` を初期値とし、インデックス昇順に `acc + (left[index] * right[index])` を別々に丸めて計算 |
| `Array.dot_fma` | 上記と同一の型および走査順序で、各ステップにおいて `Math.fma left[index] right[index] acc` を用いて単一丸めで積和集計 |

空配列が渡された場合は `+0` を返し、内積計算において配列長が一致しない場合は要素を読み出す前に安全にトラップします。`sum_pairwise` において要素数が 1 個の場合はその要素値がそのまま返却されるため、`-0` も忠実に保持されます。
`sum_pairwise` における `[a, b, c, d, e]` の加算木構造は $((a + b) + (c + d)) + e$ として固定されています。現在の実装は配列を 1 回複製する計算量 $O(n)$ の作業メモリを用いた決定論的な逐次実行であり、加算木の結合順序は CPU コア数、SIMD ベクトル幅、およびスレッド数の差異に一切左右されません。
`sum_kahan` は初期状態 `sum = +0`、`correction = +0` から開始し、各入力要素 `x` に対して以下の演算を通常の浮動小数点算術で順次実行し、最後に `sum + correction` を 1 回加算します。

```text
next = sum + x
if abs(sum) >= abs(x) then correction = correction + ((sum - next) + x)
else correction = correction + ((x - next) + sum)
sum = next
```

入力データに無限大や NaN が含まれていた場合であってもこの評価順序が変更されることはなく、補償式が NaN となった場合は最終結果も正しく NaN となります。なお、整数版の補償加算、木構造内積、コンパイラによる自動並列化、暗黙の FMA 適用、および `fast-math` は提供されません。

### 整数 API

<!-- rule: STD-005 -->

`Int` モジュールが提供する関数群は、すべての整数ビット幅の型情報を完全に保持したまま機能し、暗黙の型変換は行われません。

| 提供 API | 返却結果および仕様規則 |
|---|---|
| `min`／`max`／`clamp` | 入力型の符号性に従った最小値・最大値の選択（`clamp value low high` は `low > high` の場合に安全にトラップ） |
| `select` | `Integer<'a> => bool -> 'a -> 'a -> 'a`。`Int.select cond when_true when_false` は 3 引数をすべて左から右へ先行正格評価したのち、基本ブロック分割を伴わず単一の LLVM `select` 命令（AArch64 `csel`・x86-64 `cmov`・WebAssembly `select`）へ下降し、`cond == true` なら `when_true`、`false` なら `when_false` を返却（`@no_alloc`・`@no_copy`・`@no_trap`・`@terminates`・`pure`・`const def`・`tsuzuri prove` 対応） |
| `abs`／`unsigned_abs` | 符号付き整数専用。最小値（MIN）に対する `abs` は MIN（折り返し）、`unsigned_abs` は同ビット幅の符号なし絶対値を安全に返却 |
| `abs_diff` | 同ビット幅の符号なし整数型による絶対差分を返却 |
| `count_ones`／`leading_zeros`／`trailing_zeros` | ビットカウント結果を `i64` で返却。値 0 に対する leading/trailing ゼロ数はその型の全ビット幅と等しくなる |
| `rotate_left`／`rotate_right` | ビット循環シフト。回転量引数は `i64` 型であり、負数も含めて `amount & (bits - 1)` で安全にマスクされる |
| `swap_bytes`／`reverse_bits` | バイト順またはビット順の反転処理（8-bit 整数に対する `swap_bytes` は恒等変換） |
| `is_power_of_two` | 符号なし整数専用の 2 の冪乗判定 `bool`（数値 0 は `false`） |
| `checked_add`／`checked_sub`／`checked_mul`／`checked_div`／`checked_rem`／`checked_neg` | 演算成功時は `Some`、オーバーフロー・ゼロ除算・MIN / -1 の発生時は `None` を返却（`neg` は符号付き整数専用） |
| `saturating_add`／`saturating_sub`／`saturating_mul` | 数学的な演算結果を入力型の表現可能な最小値または最大値へと飽和（クランプ） |
| `wrapping_add`／`wrapping_sub`／`wrapping_mul` | `+`・`-`・`*` と同じく入力型の幅で折り返した結果を返却（失敗しない）。折り返すことを意図として書くための関数で、演算子と同じ 1 命令に lowering される |
| `wrapping_neg` | 符号付き整数専用。単項 `-` と同じく折り返す（MIN の符号反転は MIN）。符号なしの否定は `wrapping_sub 0 x`。`wrapping_*` の演算は `--overflow-report` の報告の対象外 |
| `wrapping_pow`／`checked_pow` | 指数を `i64` とする二乗法によるべき乗。指数 0 は 1、負の指数に対しては `wrapping` はトラップ、`checked` は `None` を返却 |
| `widening_mul` | 同一符号の倍幅整数型へと拡張して積を計算（128-bit 整数に対する呼び出しは `E1005` エラー） |

`unsigned_abs`、`abs_diff`、および `widening_mul` などの型族関数は、呼び出し箇所において具象的な整数ビット幅が静的に確定している必要があります。
型変数を未確定のまま残した汎用ラッパー関数の定義はコンパイルエラー `E1015` として拒否されます。なお、通常の演算子による `+`、`-`、`*` のモジュロ折り返し、
`/`、`%` のトラップ発生規則、および整数同士の `as` キャストにおける下位ビット保持セマンティクスは変更されません。

### SIMD 整数飽和・最小最大・連結シフト・テーブル参照 API

整数 SIMD ベクトル型（128-bit および 256-bit の符号付き `i8x16`〜`i64x4`、符号なし `i8ux16`〜`i64ux4` の全 16 型）を表す組み込みマーカー型クラス `SimdInt<'a>`、128-bit 数値ベクトル型（`i8x16`〜`i64ux2`・`f16x8`・`f32x4`・`f64x2` の全 11 型）を表す `SimdNumeric128<'a>`、ならびに 128-bit／256-bit 並列バイトテーブル参照・レーン連結シフトプリミティブが `Simd` モジュールに定義されています。これらはいずれもヒープ確保・複製・トラップ・非停止を伴わず、`@no_alloc`・`@no_copy`・`@no_trap`・`@terminates`・`pure` 関数から呼び出せます。

| 提供 API | 型シグネチャおよび仕様規則 |
|---|---|
| `Simd.saturating_add`／`Simd.saturating_sub` | `SimdInt<'a> => 'a -> 'a -> 'a`。各レーンの符号性に従い、`Int.saturating_add`／`Int.saturating_sub` と同一の最小値・最大値クランプをレーン単位で実行（LLVM `@llvm.{s,u}{add,sub}.sat` へ単一下降） |
| `Simd.min`／`Simd.max` | `SimdInt<'a> => 'a -> 'a -> 'a`。各レーンの符号性に従い、`Int.min`／`Int.max` と同一のレーン単位最小値・最大値を選択（LLVM `@llvm.{s,u}{min,max}` へ単一下降。ターゲット間で NaN・`-0.0` 挙動が異なる浮動小数点ベクトルは `SimdInt` 対象外として `E1005` で拒否） |
| `Simd.reduce_min`／`Simd.reduce_max` | `SimdInt<'a> => 'a -> Lane<'a>`。全レーンの最小値・最大値を水平縮約してスカラーレーン型で返却（LLVM `@llvm.vector.reduce.{s,u}{min,max}` へ単一下降） |
| `Simd.swizzle` | `i8ux16 -> i8ux16 -> i8ux16`。`Simd.swizzle table indices` は各レーン $k \in [0, 16)$ について `idx = indices[k]` が $0 \le \text{idx} < 16$ なら `table[idx]`、$\text{idx} \ge 16$（`16..=255` の全範囲外値）なら決定論的に `0i8u` を返却 |
| `Simd.swizzle_lanes16` | `i8ux32 -> i8ux32 -> i8ux32`。256-bit バイトベクトルを上下 16 バイトの独立ブロック（$\text{base} = \lfloor i / 16 \rfloor \times 16$）として並列テーブル参照し、各レーン $i \in [0, 32)$ について `idx = indices[i]` が $0 \le \text{idx} < 16$ なら `table[base + idx]`、$\text{idx} \ge 16$ なら決定論的に `0i8u` を返却 |
| `Simd.alignr` | `SimdNumeric128<'a> => 'a -> 'a -> i64 -> 'a`。`Simd.alignr prev curr offset` は 2 つの 128-bit 数値ベクトルを連結した $2L$ レーン列 `[prev[0..L], curr[0..L]]` からコンパイル時定数オフセット $k \in [0, L]$（`i8ux16`・`i8x16` では $0 \le k \le 16$）を起点とする連続 $L$ レーン `[concat[k .. k + L]]` を返却。非定数オフセット・範囲外オフセット・部分適用・関数値化はコンパイル時に `E1005` で拒否 |

`Simd.swizzle` および `Simd.swizzle_lanes16` の範囲外ゼロ化規則（`16..=255` をすべて `0i8u` とする）は全 5 ネイティブホストおよび WebAssembly（スカラー／`--wasm-feature simd128`、`-O0`／`-O3`）でビット単位で一致します。`Simd.swizzle` は AArch64 で `@llvm.aarch64.neon.tbl1.v16i8`（NEON `tbl.16b` 1 命令）、WebAssembly `simd128` で `@llvm.wasm.swizzle`（`i8x16.swizzle` 1 命令）、x86-64 の `@cpu ["sse4.2" | "avx2" | "avx512"]` 版および `--cpu native`（SSSE3 対応機）で `@llvm.uadd.sat.v16i8(indices, splat(112))` + `@llvm.x86.ssse3.pshuf.b.128`（`pshufb`／`vpshufb xmm`、計 2 命令）へ下降します。`Simd.swizzle_lanes16` は x86-64 の `@cpu ["avx2" | "avx512"]` 版および `--cpu native`（AVX2 対応機）で `@llvm.uadd.sat.v32i8(indices, splat(112))` + `@llvm.x86.avx2.pshuf.b`（`vpaddusb ymm` + `vpshufb ymm`、計 2 命令）、AArch64 で上下 16 バイトごとの `tbl.16b` × 2 命令、WebAssembly `simd128` で `i8x16.swizzle` × 2 命令、x86-64 `@cpu ["sse4.2"]` 版で 128-bit `pshufb` × 2、汎用ベースライン（SSE2／スカラー WebAssembly）で範囲マスク選択 IR へ下降します。`Simd.alignr` は純粋な連続マスク `shufflevector` 1 命令へ下降し、AArch64 NEON `ext`・x86 SSSE3/AVX2 `palignr`/`vpalignr`・WebAssembly `simd128` `i8x16.shuffle` 単一命令が選択されます。

### LZ77 短距離周期重複コピー API（`Bytes.copy_within_repeat`・`Bytes.extend_repeat_within`）

DEFLATE・LZ4・Zstd・Brotli 等の LZ77 伸長で高頻度に出現する「直前 `distance` バイト前の履歴を `count` バイト分、書き込み済みの出力自身を後続参照しながら周期反復複写する操作」（`Array.copy_within` のスナップショット `memmove` とは意味論が異なる前方逐次複写）として、`Bytes` モジュールに以下の組み込み関数が定義されています（D-59 に従い書き込み対象が最終引数）。

| 提供 API | 型シグネチャおよび仕様規則 |
|---|---|
| `Bytes.copy_within_repeat` | `i64 -> i64 -> i64 -> ref mut [ubyte..] -> unit`。引数 `(target_index, distance, count, bytes)` に対し、`distance >= 1 && count >= 0 && target_index >= distance && target_index + count <= bytes.length` を単一の符号なし境界比較で検査し、違反時は 1 バイトも書き換えずに `BoundsCheck`（`index out of bounds`）でトラップ。正常時は `for i in 0 ..< count do bytes[target_index + i] = bytes[target_index - distance + i]` と 1 バイトの差異もなく同一の結果を書き込み（`count == 0` は境界検査通過後に無操作）。効果は `trap` のみ（`@no_alloc`・`@no_copy`・`@terminates` 適合） |
| `Bytes.extend_repeat_within` | `i64 -> i64 -> ref mut Vec<ubyte> -> unit`。引数 `(distance, count, bytes)` に対し、`distance >= 1 && count >= 0 && distance <= Vec.len (ref bytes)` を検査し（違反時は再確保も書き込みも一切行わずに `BoundsCheck` トラップ）、必要時のみ `Vec.extend_slice` と同一規則で容量を拡張したのち、未初期化スペア容量 `[length ..< length + count]` へ直前 `distance` バイトの周期反復列を直接追記して長さを更新（`count == 0` は容量不変の無操作）。効果は `alloc` と `trap`（`@no_copy`・`@terminates` 適合） |

内部実装は `distance >= count`（非重複）で `@llvm.memcpy`、`distance == 1`（RLE）で単一バイト `@llvm.memset`、`distance >= 16` で 16 バイト非整列一括複写ループ＋重複末尾ストア、`2 <= distance < 16` で初期 `distance` バイトのみを読み取った 16 バイト周期シャッフル表（AArch64 NEON `tbl.16b`・WebAssembly `simd128` `i8x16.swizzle`・x86-64 `--cpu native` SSSE3 `pshufb`、および汎用 SSE2／スカラー WebAssembly での倍増展開）へ下降します。いずれの経路も `[target_index - distance ..< target_index + count]` の外を 1 バイトたりとも読み書きせず（末尾超過の wild copy なし）、全 5 ネイティブホストおよび WebAssembly（`-O0`／`-O3`、`--backend fast` を含む）で同一の観測結果を保証します。

### bigint

`bigint` 型は、メモリが許す限り無限の桁数を表現可能な任意精度多倍長整数型であり、標準ライブラリのオペークレコード `BigInt` として定義されています。リテラル表記には正準短縮サフィックス `n` を付与した `123n` や `0xFFn`（互換サフィックス `I` も受理され、`tsuzuri fmt` により `n` へ正規化されます）を使用するほか、`bigint` が期待される文脈であればサフィックスなしの整数リテラルも直接使用可能です（例: `let b: bigint = 2`）。

```text
let a = 9999999999999999999999999999n
let doubled = a * 2n + 1n       // 19999999999999999999999999999
let quotient = -7n / 2n         // -3
let remainder = -7n % 2n        // -1
let power = 2n ** 100           // 1267650600228229401496703205376
```

- 基本的な算術演算子（`+`、`-`、`*`、`/`、`%`、`**`）、単項負符号 `-`、大小比較演算子に対応しており、型クラスとして `Display`、`Parse`、`Hash`、および `Default` を実装しています。
- 除算演算子 `/` はゼロ方向への切り捨て除算、剰余演算子 `%` は被除数と同符号の剰余を計算します。ゼロ除算は安全に言語トラップ（アサーション失敗）を引き起こします。
- `BigInt.of_i64 : i64 -> bigint`、`BigInt.to_i64 : ref bigint -> Maybe<i64>`（`i64` の表現範囲に収まらない場合は `None`）、`BigInt.of_string : ref string -> Maybe<bigint>`、および `BigInt.compare : ref bigint -> ref bigint -> i64` などの相互変換・比較ユーティリティを提供します。
- 内部データ構造は完全にオペーク（内部表現非公開）であり、`BigInt` モジュールの外部から直接レコード構築、フィールドアクセス、パターン分解、またはレコード更新構文を適用しようとする記述はコンパイルエラー `E1022` となります。

### 表示と解析

`Display.display ref value` は対象値を共有借用し、独立した所有権を持つ整形文字列を返却します。
`str value` は対象値の所有権を消費し、同一の Display インスタンスを用いて文字列を生成した後に元の値を安全に解放します。
`string` 型に対する `str` は元の内部バッファの所有権をそのまま返却するため、余分なディープコピーは発生しません。
`string` に対する `Display.display` は、孤立サロゲートを含めた UTF-16 コード単位列を忠実に複製します。
`utf8string` に対する表示および文字列化は UTF-16 へのエンコーディング変換を行い、所有権を消費する `str` は変換後に元の UTF-8 バッファを解放します。
NUL 文字や改行文字もそのまま忠実に保持され、引用符やエスケープシーケンスが勝手に追加されることはありません（`bool` は `true`／`false`、`unit` は `()` として文字列化されます）。
なお、コンソール標準出力へ書き出す際は同一のテキストが UTF-8 で出力されて末尾に改行が付加されますが、`unit` のコンソール出力は空文字列となります。

```text
let text = str 0.1
let number: Maybe<f64> = Parse.parse ref text
Maybe.get number
```

整数の表示形式は、符号と 10 進数字列のみで構成されます。浮動小数点型（`f16`、`f32`、`f64`、`f128`）は、同一の型へと解析し直した際に元のビット列が完全に復元される **最短の有効桁数（shortest round-trip format）** でフォーマットされます。同一桁数の候補が存在する場合は数値的により近い表現が選ばれ、等距離であれば 10 進仮数が偶数となる側が選択されます。
例えば `0.1` および `0.1f32` はどちらも最短表記として `0.1`、`1.0` は `1` と出力されます。
decimal 型は 10 進数値を正確に出力し、クォンタム（quantum）の末尾の不要なゼロは省略されます（例: `0.10d128` も `0.1` と出力されます）。
すべての浮動小数点型において、正のゼロは `0`、負のゼロは `-0`、正負の無限大は `inf`／`-inf`、非数 NaN は常に `nan` として出力されます。
なお、NaN の内部符号やペイロード、ならびに decimal のクォンタム情報は、表示と解析の往復（round-trip）において保持されません。

正規化された指数表記 $d.ddd \times 10^e$ において、指数 $e$ が -6 未満、または有効桁数 + 6 以上となる極端に大きな／小さな数値に対しては自動的に指数表記が適用されます。
指数部は小文字の `e`、符号記号（`+` または `-`）、および先頭ゼロのない指数値で構成されます。それ以外の範囲の数値は通常の 10 進表記となり、不要な `.0` は付加されません。
例えば `1000000.0` は `1000000`、`10000000.0` は `1e+7` と出力されます。
表示および解析ルーチンはホスト環境のロケール設定、C 言語 `printf`、または浮動小数点の中間レジスタを使用せず、ネイティブ環境と WASM 環境で完全にビット同一の結果が得られます。
f32／f64 の最短十進表示は整数演算だけの Schubfach を使います。通常の十進解析には、区切りなし・先頭の符号を除き最大 25 ASCII 文字・19 有効桁の Eisel–Lemire 高速経路があり、
丸めを確定できない入力、長い係数、区切り、overflow、不正な文法は従来の正確な解析へ戻します。
先頭のゼロは有効桁に数えず、最初の非ゼロ以降の末尾ゼロは数えます。f32 は f64 を経由せず直接丸めます。
f16／f128／decimal と明示の小数桁・指数書式は従来の正確な経路を保ち、最短往復・ties-to-even・NaN・inf・符号付きゼロ・受理する文法・公開 ABI は変わりません。

`Parse.parse ref text` は入力文字列の所有権を消費せず、解析に成功した場合は `Some value`、失敗した場合は安全に `None` を返却します。
前後の不要な空白文字、空文字列、および文字列の途中までの部分一致は一切許可されません。数値リテラルの数字および区切り記号には ASCII 文字のみが受理されます。

| 対象型 | 受理される文字列フォーマット |
|---|---|
| 整数型 | 省略可能な符号記号 `+`／`-`、10 進数字列、または小文字プレフィックス `0x`（16進）／`0b`（2進）に後続する数字列 |
| 浮動小数点型 | 省略可能な符号記号、10 進数字列、および省略可能な小数点・指数部（`1.`、`.5`、`1e3`、`1E-3` を正当な入力として受理） |
| 特殊な浮動小数点 | 小文字の `inf`／`nan` と省略可能な符号記号（生成される NaN は正規化された quiet NaN） |
| `bool` | 厳密に `true` または `false` の文字列 |

数値文字列の内部において、アンダースコア `_` は同一数字列の桁と桁の間にのみ配置可能です（例: `1_000`、`0xF_F`、`1.2_5e1_0`）。
`_1`、`1_`、`1__0`、`0x_1`、`1e_2`、大文字のプレフィックス `0X`／`0B`、大文字の `INF`／`NaN`、および 16 進浮動小数点表記はすべて不正な入力として拒否されます。
符号なし整数型に対する負符号（`-0` を含む）や表現範囲外の数値のパースも安全に `None` となります。
有限の浮動小数点数値は目的の形式へと 1 回だけ最近接偶数丸めでパースされ、無限大となるオーバーフローは `None`、
非正規化数や符号付きゼロへのアンダーフローはパース成功となります（文字列 `inf` のみが正当な無限大を生成します）。
入力文字列の長さが 4096 UTF-16 コード単位を超過している場合、ならびに非 ASCII 文字（孤立サロゲートを含む）が含まれている場合は即座に `None` が返されます。
なお、解析処理の失敗によって言語トラップやコンパイラ診断が発生することはありません。

ユーザー定義の具象型に対しては、通常のメソッド宣言と同様に `instance Display<Type>` および `instance Parse<Type>` を自由に定義可能です。
`str` もユーザー定義の `Display` 実装を自然にディスパッチし、実行時の型分岐やリフレクションのオーバーヘッドは発生しません。
組み込みインスタンスの上書きは `E1016`、インスタンスが未定義の型への適用は `E1005` エラーとなります。
なお、`Parse<unit>`、`Parse<string>`、`deriving (Parse)`、および文字型に対する自動解析は現時点で未対応です（文字列補間および書式指定の詳細については [文字列補間](#文字列補間) を参照してください）。

## 再帰とスタック

Tsuzuri において関数の再帰呼び出しは明示的に宣言する必要があります。関数自身の直接の自己呼び出しのみならず、ファーストクラスの関数値、型クラスのメソッド、カスタム演算子、およびアクティブパターンを経由する参照グラフの循環関係もコンパイラによって厳密に静的検査されます。再帰を行う通常の関数およびインスタンスメソッドには、必ず `rec` 修飾子を付与する必要があります。
型クラスの実装から同じクラスの制約を持つ関数を呼ぶとき、抽象型経由の参照グラフで循環が生じるため実装に `rec` が必要になりますが、循環に利用者の関数が含まれる場合、標準ライブラリの関数自体への `rec` は要求しません（利用者自身のヘルパー関数が循環に入る場合は従来どおり `rec` が必要です）。
関数定義を直接記述する場合は `def rec name :: 型 = ラムダ式`、それに後続する相互再帰関数は `and name :: 型 = ラムダ式` と記述します（型シグネチャと実装を分離する形式では、`def` 宣言と実装コードの間で再帰修飾およびグループ構成を完全に一致させます。なお、非再帰の前方参照は `rec` なしで自由に行えます）。

```text
def rec sum :: i64 -> i64 -> i64 = \n total ->
    if n == 0 then total else sum (n - 1) (total + n)

def rec even :: i64 -> bool = \n -> if n == 0 then true else odd (n - 1)
and odd :: i64 -> bool = \n -> if n == 0 then false else even (n - 1)
```

キーワード `and` は直前の再帰グループを継承する構文であり、単独で記述することはできません（型注釈付きの `and` には `= 本体式` が必須です）。関数自身は自身の識別子名を通じて直接再帰参照可能であり、自己名をラムダ式の余分な引数として受け取る必要はありません。
独立した複数の `def rec` による相互参照や、各関数に `rec` を付与したモジュール間の循環参照も合法です。
型シグネチャを分離した形式のトップレベル `let rec name = \value -> ...` や互換構文の `fn rec name(x: T) -> T { ... }` に対しても同一の規則が適用されます。関数やブロックの中で定義するローカルな `let rec` は、捕捉を持てるため、[別の節](#ローカルな-let-rec)で説明します。
なお `rec` はコンパイラに対する名前解決の静的契約であり、再帰呼び出しを含まない通常の関数に誤って `rec` を付与したとしても、不要な再帰コードが生成されることはありません。

関数自身の直接の呼び出しが関数の最終結果となる「末尾呼び出し（tail call）」である場合、コンパイラはそれを自動的に検知し、LLVM IR レベルの $\phi$（phi）ノードとループジャンプへと高度に最適化（末尾再帰のループ化）します。
末尾の式ブロック、`if` 分岐、`match` 節、関数ガード、ならびにパイプライン `value |> self` による末尾呼び出しも最適化の対象となります。
関数の実引数はすべて古い環境の値から先行計算された後に、一括して新しいループ変数へとアトミックに更新されます。
ネイティブ環境における整数の加減算では、オペランドが先行して読み出され、トラップを起こさない折り返し演算のみがレジスタ更新の直前へと安全に遅延されます。
後続の引数評価が更新後のレジスタ値を誤って再読み込みすることはなく、関数呼び出し、副作用、および言語トラップの実行順序は厳格に維持されます。
このループ化最適化によって終了判定条件が歪むことはなく、負のカウンタ値や整数の境界値であっても言語仕様どおりのモジュロ折り返し規則が維持されます。
WASM ターゲットにおいても共通の評価順序、数値仕様、および所有権セマンティクスが保証されます。
この最適化パスは LLVM の最適化レベル（`-O0` 〜 `-O3`）に依存せず常に安全に適用されます。次回の反復ループへ引き継がれなかった所有値は、ループの先頭へジャンプする直前にデストラクタで安全に解放されます。
ただし、借用参照を保持しうる値のうち次の規則に適合しない仮引数、可変仮引数（`mut p`）として再束縛されうる参照仮引数、および内部可変性を介して借用を保持しうる型（`Mutex<[unit -> i64]>` など）への共有参照については、参照先のスタックフレームを安全に再利用できないため、このループ化変換は適用されません。
例外は次の 5 つであり、いずれも参照先が呼び出し元フレームに固定されているか、関数本体の呼び出しを通じて現行フレームへの借用を格納できないため、安全にループへ変換されます（反復ごとに未移動のローカル所有値はバックエッジの直前でデストラクタにより解放されます）。
- ローカルな `let rec` が外側のスコープから共有借用として捕捉した値を、自己末尾呼び出しでそのまま転送する場合（[ローカルな `let rec`](#ローカルな-let-rec)）。
- 不変の共有参照仮引数 `ref T`（`T` が借用を含まない型、または内部可変性・排他借用・関数値を含まない凍結型）を、自己末尾呼び出しで別の値や部分スライスへ置換せずそのまま転送する場合（`f r ...` または `f (ref r) ...`）。
- 関数値の入れ物の不変仮引数を、自己末尾呼び出しでそのまま転送する場合（PR69 D1）。関数値の入れ物とは、借用を持たない仮引数だけを取る関数型 `A1 -> … -> R`、再帰しないレコード・タプル・固定長配列で借用を持つ全フィールドが関数値の入れ物である型、および関数値の入れ物への共有参照です。元の関数とコールバックを特殊化したワーカーの両方でループになります。実引数は評価せず、他引数の評価中は借用状態として保持して複製または借用を継続します（所有値を解放せずに次反復へ転送します）。
- 不変の排他参照仮引数 `ref mut T`（`T` が借用を含まない型）を、自己末尾呼び出しでそのまま転送する場合（PR69 D8）。実引数は評価せずに同一のポインタを次反復へ転送します。
- 上記の共有参照の条件（規則 3）を満たす仮引数に、同じ関数の規則 3 の不変仮引数を切り直したビュー `ref q[a..b]`（`..<`・`<..` などを含む）を渡す場合（PR69 D8）。境界検査は引数評価の中で実行します。

また、`a || b` および `a && b` の右辺 `b` も末尾位置として扱い、`b` の内部の自己末尾呼び出しをループへ変換します（PR69 D8）。左辺 `a` の評価と一時値の解放順序は `if a then true else b`・`if a then b else false` と同一です。

なお、上記によりループへ変換される自己末尾呼び出しでは、`Drop` を実装したローカル値の解放時点が「呼び出しからの復帰後」ではなく「次反復へのジャンプ直前」になります。明示的な `return f x` は従来どおり通常の呼び出しです。

**保証された末尾呼び出し.** 自分自身への末尾呼び出しはループになります。これに加えて、同じ再帰グループ（互いを名前で直接呼び合う関数の循環。`and` でつないだ関数と、`and` を使わずに直接呼び合う循環）のほかの関数への末尾呼び出しは、次の条件をすべて満たすとき**保証された末尾呼び出し**になります。コンパイラは `musttail` を付けた呼び出しと、その直後の `ret` を出力し、呼び出し元のフレームは呼ばれた関数が動く前になくなります。そのため、ネイティブでは `-O0` を含むどの最適化レベルでも、相互再帰のスタック消費は深さによらず一定です。

- 呼び出しが末尾位置にあります。自己呼び出しと同じ位置（末尾の式ブロック、`if` 分岐、`match` 節、関数ガード、1 引数の `value |> f`）です。
- 呼び出し先は呼び出し元と同じ再帰グループの関数で、名前で直接呼び、引数をすべて渡します。関数値（クロージャ）を介した呼び出しと部分適用は対象外です。
- 2 つの関数のどちらも、環境を捕捉せず、`@cpu` で版を分けていません。捕捉のないローカルな `let rec` のグループは、トップレベルの関数と同じに扱います。
- 2 つの関数の引数の機械表現（LLVM の型）が同じで、どちらの引数にも、呼び出し元のフレームを指し得る借用（`ref T`、`ref mut T`、借用を保持し得る関数値）がなく、呼び出し先の結果にもありません。
- 結果の型が `bool`、`unit`、`char`、`utf8char`、または幅が 64 bit 以下の数（整数、`f16`・`f32`・`f64`、`d32`・`d64`）のいずれかです。関数の型だけで決まり、値の機械表現には依りません。上のどれでもない型の結果は対象外です。たとえば `i128`・`f128`・`d128`、SIMD のベクトル、`string`、`utf8string`、配列、リスト、レコード、タプル、関数値、`Rc`・`Arc`・`extern type` の値と、共用体（再帰する共用体や、中身が 1 つのポインタで表される共用体を含む、すべての共用体）です。

条件を満たさない呼び出しは、今までどおりの通常の関数呼び出しで、診断は出ません。借用を引数に持つ相互再帰や、`string` や共用体を返す相互再帰は、深さに比例してスタックを使います。関数値を介した間接再帰と、呼び出しから戻った後に演算が続く非末尾再帰にも、定数スタックの保証はありません。

`IO { ... }` ブロックの最後の `return! f ...` で自分自身を呼ぶ関数 `f` も、次の 2 つを満たす呼び出しは、自己末尾再帰と同じループになります。反復の回数によらず、スタックの使用量は一定です。

標準ライブラリの `Maybe { ... }` と `Result { ... }` の最後の `return!` で自分自身を呼ぶ形も末尾呼び出しで、ローカルの値は次の呼び出しの前に解放されます。`Arc` や `Drop` を実装した値を扱う場合も同じです（`try` の中で `@checked` を含む継続を除く）。

- [コンピュテーション式の性能](#コンピュテーション式の性能)に挙げた、`IO` の値を作ってから実行する場合のどれにも当てはまりません。
- 借用を含みうる値の引数には、受け取った仮引数をそのまま渡します。共有参照 `ref T` の条件は、上の 2 つ目の例外と同じです。`own` の仮引数の関数値と、参照や関数値を持つレコードや配列は、`f step ...` のように仮引数の名前だけを渡します。通常の関数の自己末尾呼び出しと違い、`own` の関数値もループになります。

`return! f (ref xs[1..]) ...` のような部分スライス、新しい関数値、または内部可変性や関数値を介して借用を保持しうる型（`Mutex<Maybe<unit -> i64>>` など）への共有参照を渡す呼び出しは、ブロックの本体を直接呼び出しますが、深さに比例してスタックを使います。`own` を付けない関数型の仮引数も、関数値への共有参照です。`Atomic<i64>` や `Mutex<string>` は、内部可変性があっても借用を保持しないので、共有参照をそのまま渡す呼び出しはループになります。`IO` の値を作ってから実行する呼び出しも、深さに比例してスタックを使います。これらは現在の実装の性能の特性で、上の保証された末尾呼び出しには含みません。

```text
def rec ping :: i64 -> i64 -> i64 = \n acc ->
    if n == 0 then acc else pong (n - 1) (acc + 1)
and pong :: i64 -> i64 -> i64 = \n acc ->
    if n == 0 then acc else ping (n - 1) (acc + 1)
// ping 10000000 0 は、native の -O0 でも 10000000 を返す（スタックは増えない）
```

保証された末尾呼び出しの手順は、引数を左から右へ 1 回ずつ評価し、呼び出し元がまだ所有している値をスコープの終わりと同じ順序で解放し、その後で `musttail` 呼び出しと `ret` を出力します。呼び出しの前に、デバッグ情報や解放の行を挟みません。通常の呼び出しは、呼び出しが戻ってから所有値を解放するので、**`Drop` を実装した値のデストラクタは、保証された末尾呼び出しでは呼ばれた関数が動く前に、そうでない呼び出しでは動いた後に実行されます**（明示的な早期リターン `return f x` は戻り値 `f x` を先行評価した後に現在のスコープを逆順解放する契約であるため通常の呼び出しとなり、構文上の末尾位置にある `return` なしの呼び出しのみが自己末尾再帰ループ化および `musttail` の対象となります）。次の例では、`Resource` は `id` を持ち、`Drop` を実装したレコードです。`bounce 2` は `102`、`201`、`100` の順に解放し、保証のない呼び出しでは `100`、`201`、`102` の順です。

```text
def rec bounce :: i64 -> i64
    def and rebound :: i64 -> i64
fn rec bounce n =
    let held = Resource { id: 100 + n }      // Drop を実装した値
    if n == 0 then held.id else rebound (n - 1)
and rebound n =
    let held = Resource { id: 200 + n }
    if n == 0 then held.id else bounce (n - 1)
```

呼び出し元のフレームがなくなるので、デバッガのバックトレースには、末尾呼び出しで置き換わった呼び出し元が現れません。`--trap-info` が報告するトラップの位置は、トラップを起こした命令の位置なので変わりません。`--trap-info` と `-g` のビルドも保証を保ちます。

**WebAssembly.** 既定の WASM ビルドは `musttail` を出さず、相互再帰は通常の呼び出しです。`-O3` では LLVM が相互再帰をループにすることがありますが、保証ではありません。WebAssembly の `return_call` 命令には、実行するエンジンが tail call 提案に対応している必要があるため（Node.js 20.19.6 で確かめました。ほかのエンジンは確かめていません）、既定にはできません。`--wasm-feature tail-call`（`build` だけ。wasm32 または wasm64 の object、LLVM IR、WASM 出力）を付けると、保証された末尾呼び出しが `musttail` になり、Clang に `-mtail-call` を渡して `return_call` 命令にします。`--emit llvm` の先頭には `; wasm-feature: tail-call; compile this IR with -mtail-call` と書きます。それ以外の WASM ビルドは Clang に `-mno-tail-call` を明示して渡し、オブジェクトは今までと同じです（Clang の既定が変わっても、既定の WASM の出力に tail call は入りません）。ランタイムのオブジェクト（`numeric`、`math`、`wasi`）は今までと同じ引数でビルドし、`wasm-ld` は tail call を使うオブジェクトとそれらを混ぜてリンクできます（Homebrew の LLVM 21 の `wasm-ld` で確かめました）。`--wasm-opt` には `--enable-tail-call` を渡します（Binaryen は確かめていません）。保証された末尾呼び出しで先に解放する順序は、この機能を付けた WASM でもネイティブと同じです。

**`--backend fast`.** ネイティブの `--backend fast`（`-O0`）は、`musttail` 呼び出しを Cranelift の `return_call` に翻訳します。呼び出し元と呼び出し先の両方が、このオブジェクトが定義する内部の関数で、可変長引数でなく、`byval`・`sret` を持たず、16 個を超えるリーフを持つ大きなアグリゲート引数がなく、アドレスを取られていないとき、その組は末尾呼び出し用の規約（Cranelift の `tail`）になります。条件を満たさない関数の間の `musttail` 呼び出しは、意味は同じ通常の呼び出しで、スタックは増えます（診断は出ません）。wasm32 の `--backend fast` は `--wasm-feature tail-call` を `E2000` で拒否します。この backend の WebAssembly 書き込みは、`musttail` を通常の呼び出しにするためです。

**スタックの大きさと枯渇.** 次の値は 2026-10-20 に macOS arm64（Apple clang 21、Node.js 20.19.6）で測ったものです。ほかの OS と CPU、ネイティブの Windows では測っていません。tzroutine のスタック（[tzroutine](#tzroutine)）と WASM の threads のワーカーは、前に述べたとおりで、今回は測っていません。

| 実行環境 | スタックの大きさ | 枯渇したときの動き |
|---|---|---|
| ネイティブのメインスレッド | OS の設定（`ulimit -s`。この環境では 8176 KiB） | 再帰を含むプログラムの実行ファイルは、標準エラーに `trap: stack overflow` を出して `abort()` します（`tsuzuri run` は `E2005`） |
| WASM（既定） | 1 MiB（`--wasm-stack-size`）。呼び出しの深さはエンジンの上限にも従います | V8 は `RangeError: Maximum call stack size exceeded` を投げます（`-O0` の相互再帰、深さ 10,000,000） |

関数のフレームの大きさは、`--emit llvm` の IR を `clang -x ir -Rpass-analysis=prologepilog` に渡して測ります（手順と結果は [スタックとフレームの大きさ](benchmarks.md#スタックとフレームの大きさ)）。

ネイティブ環境におけるスタックサイズの上限は、実行環境の OS 設定（`ulimit -s` など）に依存します。
WASM ターゲットにおいては、stack-first 配置モデルに基づき、デフォルトで 1 MiB のメインスタックと、16 MiB の線形メモリ最大容量が設定されます。
`tsuzuri build` および `tsuzuri test` コマンドにおいて `--target wasm32` または `--target wasm64` を指定する場合、`--wasm-max-memory SIZE` オプションによってメモリ最大容量を、`--wasm-stack-size SIZE` によってメインスレッドのスタックサイズを柔軟にカスタマイズ可能です。
`SIZE` には生のバイト数、または単位接尾辞 `KiB`、`MiB`、`GiB` を付与した整数値を指定します（例: `64MiB`。大文字小文字は厳格に区別され、等号 `=` による連結記法は受け入れられません）。
最大メモリ容量は 64 KiB（1 WebAssembly ページ）の整数倍である必要があり、wasm32 では 4 GiB − 64 KiB 以下、wasm64 では 16 GiB 以下、かつ双方ともにスタックサイズ + 64 KiB 以上の容量である必要があります（スタックサイズ自身は 16 バイトの倍数かつ 64 KiB 以上である必要があります）。WASM ターゲット以外での本オプションの指定、範囲外の値、オプションの重複指定、C ヘッダー出力モードでの最大メモリ指定、およびオブジェクトファイル／LLVM IR 出力モードでのスタックサイズ指定はコンパイルエラー `E2000` となります。
プロジェクトルートの `Tsuzuri.toml` 内の `[wasm]` セクション（例: `max-memory = "256MiB"`、`stack-size = "4MiB"`）に記述された設定値は、該当するビルド成果物およびテスト実行におけるデフォルト値として適用されます。
コマンドラインで指定された引数が常に最優先され、依存パッケージ側の `[wasm]` 設定が読み込まれることはありません（フォーマット違反は `E0002`、範囲外の値は `E2000` エラーとなります）。
設定されたメモリ上限はスタック、静的データ、およびヒープ領域の合計容量に対して適用され、ヒープ領域は必要に応じて動的に `memory.grow` されます（上限超過や `memory.grow` の失敗は安全にトラップします）。
`--emit object` や `--emit llvm` 出力においてはヒープ検査ロジックにのみ上限値が埋め込まれるため、最終リンク時にリンカー `wasm-ld` へ同一の `--max-memory` 引数を明示的に引き渡してください（wasm64 では `-mwasm64` も必須となります。静的データが上限内に収まらないリンク構成は `E2002` エラーとなります）。
デフォルト値を明示指定した場合と省略した場合で生成されるバイナリに差異は生じません（なお、マルチスレッド環境における各ワーカースレッドのスタックサイズ 256 KiB は固定です）。
スタック領域が枯渇した場合、スタックポインタはアドレス 0 を下回ってアンダーフロー折り返しを起こします。wasm32 のシングルスレッド構成で上限が 2 GiB 以下の場合、ならびに wasm64 環境においては、折り返し先のアドレスは常に有効な線形メモリの外側に位置するため、即座に安全なトラップが発生します。
一方、wasm32 でメモリ上限が 2 GiB を超過する場合やマルチスレッド有効化時においては、各関数のプロローグで静的フレーム確保直後にスタックポインタが自身のスタック有効範囲（下端に 4 KiB の安全マージンを確保）に収まっているかを明示検証し、オーバーフロー時はスタックフレームメモリを使用する前に安全にトラップします。
この 4 KiB の安全余白は、スタック検査を持たないスレッドランタイムや 128-bit 整数補助関数のフレーム（合計 1 KiB 未満）を保護するために設けられています。検査は関数のエントリーポイントでのみ行われ、インライン展開後は LLVM 最適化によってループの外側へと効率的にホイストされます。
文字列バッファは、スタックおよび静的データ領域の後方に続くヒープ領域へと動的確保され、解放されたブロックは再利用されます（WASM では、容量 528 バイト以下のブロックは同じ容量の次の要求に返され、ヒープを伸ばす前にまとめて隣と結合されます。詳細は[スタックとヒープ](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/ownership/memory-layout.md)）。
ネイティブ環境においては標準の `malloc` / `free` アロケータが使用されます（`--allocator host` の出力はホストの関数を呼びます。`--allocator small` は 512 バイト以下の確保をサイズ区分から返します。[ホスト提供の allocator](#ホスト提供の-allocator) を参照。なお、WASM のコールスタックの最大呼び出し深度は実行環境の WebAssembly 仮想マシンエンジンに依存します）。
スタック上に配置されるリテラルデータ領域や配列の一時作業領域は関数のプロローグで一括確保されるため、末尾再帰ループの各反復でスタックが際限なく肥大化することはありません。
ただし、非末尾の再帰関数では呼び出しごとのスタックフレームが独立して領域を確保するため、巨大なデータ構造を取り扱う際は明示的に `new` を用いてヒープ領域上に確保してください。

### ローカルな `let rec`

関数の本体やブロックの中でも、`let rec name = \x -> ...` で自分自身を呼ぶ関数を定義できます。補助関数の名前がモジュールに現れず、外側のローカル値を引数で渡し直す必要もありません。

```text
def total :: i64 -> i64 = \limit ->
    let rec go = \n acc -> if n > limit then acc else go (n + 1) (acc + n)
    go 1 0

def parity :: i64 -> bool = \n ->
    let rec even = \m -> if m == 0 then true else odd (m - 1)
    and odd = \m -> if m == 0 then false else even (m - 1)
    even n
```

- 構文は `let rec name [: 型] = ラムダ式` です。通常の `let` を書けるすべての文の位置（波括弧のブロック、インデントのブロック、`Main.tz` のトップレベルの文、コンピュテーション式の通常の `let` の位置）に書けます。ただし、`Main.tz` のトップレベルで同じ名前のシグネチャがあるときは、従来どおり分離形式の実装として読みます。値はラムダ式そのものでなければならず、`mut` は付けられません。`use rec`、`let! rec`、`and! rec`、関数ガードの `where` の束縛、`@checked` を付けた `let rec` は `E0002` です。`const def` の中は、関数値を持てないので `E1026` です。
- 名前は、自分の本体と、その文より後ろのブロックで有効です。型は単相で、注釈が無ければ本体と使い方から決まります。本体の中で別の型として使うと `E1003`、`rec` の無い自己参照は従来どおり `E1002` です。自分を呼ばない `let rec` も受理します。
- `and` は、直前の `let rec` と相互再帰するグループを作ります。グループの関数は、どのメンバーの本体からも、その後ろのブロックからも見えます。同じ名前を 2 度書くと `E1001` です。`let rec` と書くたびに、別のグループが始まります。
- 自分とグループのほかのメンバーへの呼び出し（関数適用、`x |> f`、部分適用）は、リフトした関数への直接呼び出しで、クロージャは作りません。名前を値として使うとき（ほかの関数へ渡す、返す、組に入れる）だけ、クロージャを作ります。
  - 前に定義した `let rec` 関数や外側の `let rec` 関数への呼び出しも、その捕捉を引き継げるときは直接呼び出しです。引き継げるのは、グループが、その関数と同じ関数本体（ループの本体を含む）で定義されているときと、その関数を直接呼ぶグループの本体の中で定義されているときです。
  - 引き継げないときは、その関数をほかのローカル値と同じ関数値として捕捉し、クロージャを通して呼びます。ラムダ式やコンピュテーション式の継続の中のグループが、これに当たります。前の関数が値で捕捉した変数に、代入または可変借用がある場合も同じです。クロージャは作った時点の値を持つので、直接呼ぶと今の値を渡してしまうからです。どちらの呼び方でも、結果は変わりません。ただし、関数値として捕捉したグループのクロージャは、その関数値を借用するので、関数から返すと `E1013` です（前の関数が数値だけを捕捉していても同じです）。
  - グループを定義した本体からの呼び出しは、通常のクロージャの呼び出しです。
- 外側のローカル値を捕捉できます。複製が値のコピーで済み、解放処理が要らない型（数値、`bool`、`char`、共有参照 `ref T`、それらだけからなる組・レコード・固定長配列など）は、値で渡します。値で捕捉した変数は、関数を作った時点の値で、あとで代入しても関数が読む値は変わりません（通常のラムダ式と同じ）。それ以外の型（`string`、配列、`Vec`、解放処理を持つ値を含むレコード、関数値など）は借用で捕捉します。クロージャは共有参照を持ち、リフトした関数は `ref T` で受け取ります。`let r = ref x` と書いたのと同じで、再帰呼び出しは参照をそのまま渡し、複製もムーブもしません。非 Copy の値を環境へ move する通常のラムダ式とは、ここが異なります。
  - 借用した捕捉は、本体の中でムーブできません。入れ子のクロージャが捕捉してムーブする場合も同じで、エラーはそのクロージャを書いた位置を指します。`ref` で借りて読みます（`E1012`）。`match` は一致させる値を読むだけで、`string` などの非 Copy の値を取り出して束縛するパターンを書いたときだけムーブになります（`match ref found with ...` と書きます）。
  - 借用を持つクロージャは、捕捉した値のオーナーより長く生きられないので、関数から返すと `E1013`（`cannot return a reference to a local value`）です。数値だけを捕捉する `let rec` 関数は返せます。
  - 型変数（`'a`）を含む型の値は捕捉できません（`E1005`）。多相な関数の中の `let rec` には、その値を引数で渡します。
  - 通常のラムダ式が捕捉できない値（`Drop` を実装した型、`Rc` など）は、`let rec` でも `E1005` です。
- 自分自身への直接の末尾呼び出し（`x |> f`、および `&&`・`||` の右辺を含む）は、`def rec` と同じくループになります。グループを定義した本体からクロージャとして呼んだときも最初の反復からループになり、各反復のローカルは次の反復へ進む前に解放されます。`-O0` でも変わらず、深さ 1,000,000 の再帰もスタックを使いません。借用した捕捉、不変の共有参照仮引数 `ref T`（`T` が借用を含まない型または凍結型）、関数値の入れ物の不変仮引数、および `T` が借用を含まない不変の `ref mut T` 仮引数をそのまま転送する呼び出しと、規則 3 の不変仮引数を切り直した共有ビュー `ref q[a..b]` を渡す呼び出しはループになります（一方、ローカル変数の借用へ置換する呼び出しや、借用を引数に取る関数値、内部可変性経由の関数値参照、`mut` の参照・関数値仮引数は `def rec` と同じく通常の呼び出しになります）。グループのほかのメンバーへの末尾呼び出しは、グループが何も捕捉しないとき（上の `parity`）に限り、トップレベルの関数と同じく[保証された末尾呼び出し](#再帰とスタック)です。捕捉のあるグループと、関数値を介した再帰は、ループでも保証された末尾呼び出しでもない通常の呼び出しで、スタック消費の保証はありません。
- 自分の本体の中でしか使わない関数は `W1001` です（グループでは、グループの外から使われないメンバー）。`_` で始まる名前は警告しません。
- `tsuzuri fmt` は `rec` と `and` を保ち、`and` を `let rec` と同じインデントに置きます。`let` と `let rec`、1 つのグループと 2 つのグループは、別のプログラムとして区別されます。LSP は、自己呼び出しとグループの呼び出しを束縛へ解決するので、定義へ移動・参照の一覧・名前の変更が使えます。REPL では、トップレベルの `let rec ... and ...` が 1 つの項目で、グループの名前の 1 つを再定義するとグループ全体が置き換わります。

## 公開 ABI

<!-- rule: ABI-009 --> <!-- rule: ABI-014 -->

<!-- rule: ABI-002 --> <!-- rule: ABI-001 -->
`export def name` によって外部公開された関数のシンボル名は、ネイティブ環境および WASM 環境の双方において一貫して `tz_name` と命名されます。
`tz_` で始まるシンボルは公開関数だけであり、埋め込まれるランタイムのシンボルはすべて `tsuzuri` で始まります（`--trap-mode return` の公開ラッパーは `tsuzuri_try_<name>`）。この分離によって、C 言語の予約語、エントリーポイント `main`、C 標準ランタイム関数、および Tsuzuri ランタイムの内部関数との名前衝突が確実に防止されます。
外部公開 ABI の一貫性と安定性を維持するため、エクスポート関数名はプロジェクト全体を通じて完全に一意である必要があります。
`export`（ホスト ABI への外部公開）と `private`（モジュール間のアクセス制御）は直交した別個の概念であり、`private export` のような矛盾した宣言はコンパイルエラーとなります。
private な関数が生成される C ヘッダーや公開シンボルテーブルへ出力（エクスポート）されることは決してありません。
内部の通常関数名であればモジュールごとに同名の関数を定義可能ですが、同一の公開シンボル `tz_name` を重複生成してしまう複数の宣言はコンパイルエラーとなります。
内部関数やレコード型の内部的な LLVM IR 表現は安定した ABI ではなく、将来のバージョンで変更される可能性があります。
Tsuzuri 言語の内部において公開関数も通常のカリー化関数として扱われますが、ホスト C 言語環境側からはすべての引数を一度に渡す通常の関数呼び出しとして呼び出すことができます。
必要に応じてコンパイラが各カリー化段階を順次適用するアダプターラッパーを自動生成するため、外部ホスト側がクロージャのキャプチャ環境を手動管理する必要はありません。

| Tsuzuri の型 | 生成される C 言語ヘッダー | WASM / JavaScript 側の型表現 |
|---|---|---|
| <!-- rule: ABI-008 -->`i8` / `i16` / `i32` | `int32_t` | i32 / `Number` |
| <!-- rule: ABI-010 -->`i8u` / `i16u` / `i32u` | `uint32_t` | i32 / `Number` |
| `i64` / `i64u` | `int64_t` / `uint64_t` | i64 / `BigInt` |
| <!-- rule: ABI-007 -->`f32` / `f64` | `float` / `double` | f32 / f64 / `Number` |
| <!-- rule: ABI-006 -->`bool` | `int32_t` | i32 / `Number` |
| `unit`（戻り値型のみ） | `void` | 戻り値なし / `undefined` |
| `ref [i64]`／`ref [f64]`／`ref [ubyte]`（入力のみ） | `const T *arg_ptr, int64_t arg_len` | ポインタは Number（wasm64 では BigInt）、長さは BigInt |
| <!-- rule: ABI-017 -->`ref [i8]`／`ref [i16]`／`ref [i32]`／`ref [i16u]`／`ref [i32u]`／`ref [i64u]`／`ref [f32]`（ネイティブの入力のみ。NC12） | `const T *arg_ptr, int64_t arg_len`（`T` は `int8_t`・`int16_t`・`int32_t`・`uint16_t`・`uint32_t`・`uint64_t`・`float`） | 非対応（`E1008` `abi_native_only`） |
| `ref string`（入力のみ） | `const uint16_t *arg_ptr, int64_t arg_len` | UTF-16 コード単位ポインタ、長さは BigInt |
| `ref utf8string`（入力のみ） | `const uint8_t *arg_ptr, int64_t arg_len` | 検証済み UTF-8 バイトポインタ、長さは BigInt |
| `[i64]`／`[f64]`／`[ubyte]`／`string`／`utf8string`（戻り値のみ） | 先頭引数の `tsuzuri_*_buffer *out` へ `{ ptr, len }` を書き込み、戻り値型は `void` | 先頭引数の out ポインタへディスクリプタ構造体を書き込み |
| スカラーフィールド（スカラーの固定長配列を含む）のみのレコード／その共有参照 | 入力は `const tz_record_* *`、結果は先頭の `tz_record_* *out`（固定長配列フィールドは `T name[N]`） | 正規化された C struct へのポインタ |
| `Maybe<H>`／`Maybe<ref H>`（ネイティブの引数）および `Maybe<H>`（ネイティブの戻り値） | `tz_handle_*`（`None` ⇔ `NULL`、`tsuzuri_try_*` では `tz_handle_* *result`） | 非対応（`E1008` `abi_native_only`） |
| `Maybe<ref R>`（ネイティブの引数のみ、`R` は双方向スカラー／`@c_layout` レコード） | `const tz_record_* *`（`None` ⇔ `NULL`、非 `NULL` はアライメント検査後に読み出し） | 非対応（`E1008` `abi_native_only`） |
| `ref Tensor.View<T>`（ネイティブの入力のみ。NC14。`T` は 8〜64 bit 整数・`f32`・`f64`・`bool`・`Complex<f32>`・`Complex<f64>`） | `const tsuzuri_tensor_view_<t> *`（`data`・`data_len`・`offset`・`rank`（0〜64）・`shape`・要素単位 `strides`） | 非対応（`E1008` `abi_native_only`） |
| `Tensor<T>`（ネイティブの戻り値のみ。NC14。同上の要素型） | 先頭引数の `tsuzuri_tensor_buffer_<t> *out`（C 連続 `data`・`data_len`・`rank`・`shape` ポインタ）へ書き込み、解放は `tsuzuri_free_tensor_<t>(out)` | 非対応（`E1008` `abi_native_only`） |

<!-- rule: ABI-004 --> <!-- rule: ABI-005 -->
`bool` 型の引数において数値 0 は `false`、非ゼロ値は `true` として扱われ、Tsuzuri からホスト側へ返却される真偽値は常に 0 または 1 に正規化されます。
8-bit および 16-bit 整数は ABI 境界において下位ビットへと適切に切り詰められ、ホストへの返却時に符号拡張またはゼロ拡張が行われて `i32` へと正規化されます。
WASM の i32 および i64 型の戻り値は JavaScript 側からは符号付き数値として観測されるため、符号なし整数として扱いたい場合は必要に応じて
`value >>> 0` または `BigInt.asUintN(64, value)` を用いて JavaScript 側で明示的に符号なし値へと解釈してください。
wasm32 においてメモリ上限が 2 GiB を超過する場合、2 GiB 以上のアドレスを指すポインタ値は JavaScript 側で負の Number として観測される場合があるため、ポインタ値の取得時にも `>>> 0` を適用して符号なし整数へ変換してください。
wasm64 においては、すべてのポインタ値（`tsuzuri_alloc` の戻り値、バッファおよびレコードのポインタ引数、out ポインタ）が 64-bit 整数（i64 / BigInt）として扱われます。
なお、`i128`、`i128u`、`f16`、`f128`、decimal、文字型（`char`／`utf8char`）、引数としての `unit`、共用体（union）、タプル、リスト、および関数ポインタ値は、C 言語互換の公開 ABI に直接エクスポートすることはできません。
ネイティブ環境の `export def` は、8〜64 bit の整数型（`i8`〜`i64`、`ubyte`〜`i64u`）と `f32`・`f64` の配列を共有借用の引数として受け取ります（NC12。`i128`・`f16`・`f128`・10 進浮動小数点の配列は受け取りません）。ホストの配列をコピーせずに借用し、入口で長さ・`NULL`・要素の整列を検査します（ホストは、要素の C の型に整列したポインターを渡します。整列していないポインターと、長さが 0 でない `NULL` は境界検査のトラップです）。`--emit bindings-cs` は `ReadOnlySpan<T>`（`sbyte`・`short`・`int`・`ushort`・`uint`・`ulong`・`float`）、`--emit bindings-cpp` は `std::span<const T>`、`--emit bindings-py` は数値の列か同じ要素型のバッファ（`array.array`・`memoryview`。要素型の違うバッファは `TypeError`、範囲外の整数は `OverflowError`）を受け取ります。`Complex` の配列、可変借用の配列、新しい要素型の配列の結果は `export def` に書けません（`E1008` `unsupported_export_signature`）。WebAssembly では、`[i64]`・`[f64]`・`[ubyte]` 以外の配列を取る `export def` は `E1008`（`abi_native_only`）です。
また、ホスト側から所有権付きの配列や文字列を値渡しすること、排他借用参照ポインタの受け渡し、関数の戻り値として借用参照ポインタを返却すること、および `i64`／`f64`／`ubyte` 以外の要素型を持つ配列の受け渡しも安全のため拒否されます。
レコード型については、すべてのフィールドが ABI スカラー型、ABI スカラー型の固定長配列（C では `T name[N]`）、または同一条件を満たす入れ子レコードである場合に限りエクスポートが許可されます（型引数が具体化されたジェネリックレコードも使用可能です）。ISO C には長さ 0 の配列がないので、固定長配列フィールドの長さは 1 以上に限ります。固定長配列そのものを引数や戻り値にすることはできないので、レコードでラップします。
レコード内の `bool` や狭小な整数フィールドも C 言語側では 32-bit 幅へと正規化されるため、コンパイラ内部の LLVM レイアウトや C コンパイラごとの構造体値渡し規約の差異に左右されることはありません。
生成される C 言語の typedef 名はモジュール名の長さプレフィックスと型引数のエンコーディングによって一意に識別され、C/C++ の予約語と衝突するフィールド名には自動的に接頭辞 `tz_` が付与されます（名前変換後にシンボルが衝突した場合は `E1008` エラーとなります）。

別々にビルドした複数のライブラリの C ヘッダーは、1 つの C・C++ の翻訳単位で一緒に include できます。ホスト ABI か `--trap-mode return` を使うヘッダーは、どれも同じ内容の共通の宣言（`tsuzuri_i64`・`f64`・`ubyte`・`string`・`utf8string` の `_slice`／`_buffer` と `tsuzuri_trap_info`）を、版の付いた 1 つのガード `TSUZURI_COMMON_DECLARATIONS_<版>` の中に持ちます（現在の版は 1。モジュールが使わない種類も含めてすべて出し、スカラーだけのヘッダーには出しません）。生成するすべての struct には typedef と同じ名前の tag が付きます（tag のない `typedef struct { ... }` は同じ形でも別の型になり、2 回目の定義は C でも C++ でもエラーになるため）。版は宣言の形が変わったときだけ上がり、版の違うヘッダーを一緒に読むと、ガードの中の `#error`（`Tsuzuri headers with different versions of the common declarations cannot be included together; ...`）で止まります。同じ名前の型が違う形を持つことになり、黙って片方を残すと他方のライブラリの関数へ違う配置を渡すことになるからです。レコードの struct は `TSUZURI_LAYOUT_<typedef 名>` のガードの中にあり、その値は定義の文字列の SHA-256 の先頭 64 bit です。2 つのライブラリが同じモジュール（共通の依存パッケージなど）のレコードを export すれば 2 つめの定義は読み飛ばされ、同じ typedef 名でフィールドが違えば `#error "<typedef 名> has other fields in another Tsuzuri header: ..."` で止まります。ハンドルの typedef は `TSUZURI_HANDLE_<typedef 名>` のガードの中にあります。関数のプロトタイプ（`tsuzuri_alloc`・`tsuzuri_free` を含む）はガードの外で、同じ宣言の繰り返しは C・C++ とも有効です。`tz_<name>` はライブラリをまたいで区別されないので、同じ名前を export する 2 つのライブラリは一緒に使えません。

ホスト側から渡された借用バッファは、Tsuzuri 関数の実行期間中のみ読み取りアクセスされ、Tsuzuri 側で勝手に複製されたり解放されたりすることはありません。ホスト側は自然なアライメントと、指定された要素数分の有効なメモリ領域を保証する責任を持ち、Tsuzuri 関数の呼び出し中にそのバッファを変更したり解放したりしてはなりません。
負の長さ、バッファサイズのオーバーフロー、不正な null ポインタ、およびアライメント違反は、Tsuzuri 内部の処理を開始する前に安全にトラップします（なお、null ポインタと長さ 0 の組み合わせは正当な空バッファとして受理されます）。
WASM 環境では、渡されたポインタが現在の線形メモリの有効範囲内に完全に収まっているかも厳密に検証されます（なおネイティブ環境においては、任意の生ポインタの物理的妥当性を完全に自動検証することは不可能なため、正当なポインタを引き渡すことはホスト側の責任となります）。
`string` は孤立サロゲートを含んでいてもそのまま安全に受け入れられますが、`utf8string` に対して不正な UTF-8 バイト列が渡された場合は即座に言語トラップが発生します（文字エンコーディングの暗黙変換は行われません）。

戻り値として返却されたバッファは所有権が外部ホスト側へと移譲されるため、ホスト側は使用後に必ず `tsuzuri_free(out.ptr)` を呼び出して 1 回だけメモリを解放する責任を持ちます（ホスト側が所有する借用入力バッファを誤って `tsuzuri_free` で解放してはなりません）。
拡張 ABI を使用するモジュールは、メモリ管理用のエクスポート関数として `void *tsuzuri_alloc(int64_t size)` および `void tsuzuri_free(void *ptr)` を公開します。
`tsuzuri_alloc(0)` は最低 1 バイトの安全なユニークアドレスを確保し、負のサイズ指定やメモリ確保失敗は安全にトラップします。`tsuzuri_free(NULL)` は何も行わずに安全に復帰します（返却された結果ポインタ、またはアロケータ自身が返したポインタ以外の不正なアドレスを `tsuzuri_free` に渡してはなりません）。
WASM 環境ではアロケータ関数および線形メモリ `memory` が外部エクスポートされ、ディスクリプタ構造体 `{ ptr, len }` のレイアウトは、オフセット 0 にポインタ（wasm32 では i32、wasm64 では i64）、オフセット 8 に 64-bit 長さ情報、全体サイズ 16 バイト、アライメント 8 バイトとして厳密に配置されます。
なお、アロケータの実行やエクスポート関数の呼び出しに伴って WebAssembly の線形メモリが拡張（grow）する可能性があるため、JavaScript 側の `DataView` や `TypedArray` のバッファビューは、関数呼び出し完了後に毎回新しく取得し直してください。
スカラー値のみを扱うモジュールにおいて不要なアロケータ関数が勝手にエクスポートされることはありません（上記に規定された公開 ABI 以外の内部メモリレイアウトは安定した仕様ではありません）。

```javascript
const out = api.tsuzuri_alloc(16n) >>> 0;
api.tz_make_bytes(out, 4n);
const view = new DataView(api.memory.buffer);
const pointer = view.getUint32(Number(out), true);
const length = Number(view.getBigInt64(Number(out) + 8, true));
const bytes = new Uint8Array(api.memory.buffer, pointer, length).slice();
api.tsuzuri_free(pointer);
api.tsuzuri_free(out);
```

```sh
tsuzuri build Kernel.tz --emit object -o kernel.o
tsuzuri build Kernel.tz --emit header -o kernel.h
tsuzuri build Kernel.tz --target wasm32 -o kernel.wasm
```

デフォルトの WASM 出力バイナリは、WASI、.NET、またはブラウザ JavaScript 固有の関数インポートを一切必要としない完全にスタンドアロンなバイナリです（`--wasm-host wasi` オプションを指定して OS API を WASI preview1 仕様へ明示的に下げた出力モードに限り、WASI のインポート定義が含まれます。[WASM と Windows](#wasm-と-windows) を参照してください）。
LLD リンカーによって到達不能な不要コードは完全にストリップ（除去）されます。
128-bit 整数の乗算・除算・剰余、および可変ビットシフト演算には同梱の最適化された補助関数がリンクされるため、ホスト環境依存の `compiler-rt` ランタイムを別途用意する必要はありません。

### ネイティブのターゲットとクロスコンパイル

コンパイラのホストとネイティブ出力は、Windows x64/Arm64、Linux x64/Arm64、macOS Arm64 の 5 環境だけに対応します。ほかの環境でコンパイラをビルドすると Rust のコンパイルエラーです。WebAssembly への出力は維持します。
macOS は Apple Silicon のネイティブ arm64 だけで、Rosetta の x64 環境は対象外です。同梱の `tsuzuri-clang` は明示 target を指定しても Intel macOS ホストを拒否し、Intel macOS 向けの生成も拒否します。CLI・VSIX のツールチェーンの作成と再検証は、Clang の既定 target も Apple Silicon であることを確認します。
VS Code 拡張も同じ 5 環境だけです。起動時とツールチェーン解決時に拡張ホストを検査し、対象外では対応ホストを示すエラーで停止します。開発用コンパイラの設定でも回避できず、VSIX の作成と再検証も同じ制限です。Windows Arm64 のソースデバッグ未対応は維持します。
`--target` は、`native`（ビルド機。Windows 以外では Clang へ `--target` を渡さない）、`wasm32`、`wasm64`、および 64-bit・リトルエンディアンの native の名前を受けます。`wasm32-unknown-unknown` と `wasm64-unknown-unknown` は `wasm32` と `wasm64` の別名です。native の名前は `aarch64-apple-darwin`、`aarch64-unknown-linux-gnu`、`x86_64-unknown-linux-gnu`、`aarch64-pc-windows-msvc`、`x86_64-pc-windows-msvc`、`aarch64-unknown-linux-musl`、`x86_64-unknown-linux-musl`、`aarch64-pc-windows-gnu`、`x86_64-pc-windows-gnu` の 9 個です。Linux の glibc/musl と Windows の MSVC/MinGW を区別し、大文字小文字を区別し、別名は受け付けません。macOS x64、RISC-V、FreeBSD、Android、iOS、bare-metal など、それ以外は `E2000`（`unknown target`）です。32-bit は、native の IR が 64-bit のポインターを前提にする理由も添えます。
`--target` を受けるコマンドは `build`・`run`・`test`・`bench`・`check`・`audit` です。`check` と `audit` はコードを生成せず、`Tsuzuri.toml` の `[sources]` がそのターゲットに割り当てたディレクトリのソースを検査します（[ターゲット別のソース（`[sources]`）](#ターゲット別のソースsources)）。
言語の意味（整数の折り返し、丸め、NaN、符号付きゼロ、評価順序、トラップ、所有権）は target で変わりません。target で変わるのは、Clang の target、OS ごとのランタイム（`os.c`・`net.c`・`tzroutine.c` の Win32 版）、Windows の ABI の書き換えと COFF の allocator、`@cpu` の版、`Math.fma` の実装（AArch64 だけが命令）、出力の拡張子です。`--target native` の出力は従来と同じです。
名前を付けた target の実行ファイルは、同梱ツールチェーンか、システムの Clang と `TSUZURI_SYSROOT`（C のコンパイルとリンクへ渡す sysroot。macOS は SDK）でリンクします。MSVC の SDK と CRT は `INCLUDE` と `LIB` を使います。`--cpu native` は、ビルド機で動かせない target では `E2000` です。`run` と `test` は、ビルド機で動かせない target では `TSUZURI_RUNNER` を指定したときだけ動き、`bench` は `E2000` です。tier、リンクの手段、診断の一覧は [言語リファレンスの対応プラットフォーム](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/compiler/platforms.md) にあります。

### macOS のアプリケーションバンドル（`--emit app`）

`tsuzuri build <入力> --emit app [-o Name.app]`（M15）は、macOS のアプリケーションバンドルを出力します。中の実行ファイルは同じオプションの `--emit exe` と同じもので、`-O`・`--cpu`・`-g`・`--strip`・`--link`・`-l`・`-L`・`--framework`・`--rpath`・`--trap-info`・`--backend` などは `--emit exe` で使える組み合わせだけを受け付け、同じエラーを出します。`build` だけが受け付けます（`run`・`test`・`bench`・`check` の `--emit` の扱いは変わりません）。

- 出力は `.app` で終わるディレクトリ名で、拡張子を除いた名前（`Name`）が実行ファイルの名前（`Contents/MacOS/Name` と `CFBundleExecutable`）になります。違えば `E2000`（`output_extension_invalid`）です。`-o` を省略すると、入力の拡張子を `app` に替えた名前（`Main.tz` は `Main.app`）です。
- macOS 以外のホスト、および Apple 以外のターゲット（WebAssembly、Linux、Windows）では `E2000`（`option_unsupported_platform`）です。バンドルは `codesign` で署名するためです。`--target aarch64-apple-darwin` は受け付けます。
- ルートパッケージの `Tsuzuri.toml` の `[macos]` に `bundle_id` が必要です。ない場合（マニフェストのない単一ファイルのビルドを含む）は `E2000`（`macos_bundle_id_missing`）です。

`[macos]` のバンドル用のキーは次のとおりです。どれもルートパッケージの節だけを読み（依存パッケージの `[macos]` は読みません）、省略したキーは `Info.plist` に書きません（`[package]` の `name`・`version` から補うことはありません）。値の形はマニフェストを読むたびに検査し、誤りは出力の種類によらず `E0002`（`invalid_macos_setting`。知らないキーは `unknown_manifest_key`、同じキーの重複は `duplicate_manifest_key`）です。値を使うのは `--emit app` だけで、`--emit exe`・`run`・`test`・`bench` とほかのターゲットのビルドは、これらのキーがあっても何も変わりません。

| キー | 値 | `Info.plist`・バンドルでの扱い |
| --- | --- | --- |
| `bundle_id` | 英数字・`-`・`.` だけの逆 DNS 名（空の成分は不可。例: `"dev.example.app"`） | `CFBundleIdentifier`。署名の Identifier にもなります |
| `name` | 空でなく、`/` と制御文字を含まない文字列 | `CFBundleName` |
| `version` | `.` で区切った 1〜3 個の整数（各 0〜2147483647） | `CFBundleShortVersionString` |
| `build` | `version` と同じ形 | `CFBundleVersion` |
| `icon` | `.icns` ファイルへの相対パス | `Contents/Resources/<ファイル名>` へコピーし、`CFBundleIconFile` にファイル名を書きます |
| `resources` | ファイルかディレクトリへの相対パスの 1 行の配列 | `Contents/Resources/<最後の成分>` へコピーします（ディレクトリは中身ごと） |
| `embed` | Mach-O のファイルか `.framework` ディレクトリへの相対パスの 1 行の配列 | `Contents/Frameworks/<最後の成分>` へコピーし、内側から先に署名します |
| `info_plist` | XML の property list への相対パス | 最上位の辞書のキーを、生成した `Info.plist` に足します |
| `category` | `public.app-category.` に英小文字と `-` が続く文字列 | `LSApplicationCategoryType` |
| `ui_element` | `true` か `false` | `LSUIElement` |
| `sign_identity` | 空でなく、制御文字を含まない文字列。`"-"` は ad-hoc（M16） | `codesign --sign` の identity（名前か SHA-1 の 16 進）。省略すると ad-hoc です |
| `entitlements` | XML の property list への相対パス（最上位は辞書。M16） | `codesign --entitlements` でバンドル（本体の実行ファイル）だけに付けます |
| `hardened_runtime` | `true` か `false`（M16） | `true` なら `codesign --options runtime` を、内側のコードを含むすべての署名に付けます |
| `timestamp` | `true` か `false`（M16） | `true` なら `codesign --timestamp`（Apple のタイムスタンプのサーバーから安全なタイムスタンプを得ます。ネットワークが要ります）を、`false` か省略なら `codesign --timestamp=none` を、すべての署名に付けます（`sign_identity` が `"-"` でないとき。`codesign` がどちらもないときにどうするかはシステムと identity で違うので、必ず明示します）。ad-hoc の署名にはどちらも付けません |

パスはルートパッケージのディレクトリからの相対パスです（空・絶対パス・NUL を含むパス・最後の成分のないパスは `E0002`）。`timestamp = true` は `sign_identity` が `"-"` でないときだけ書けます。`sign_identity` を省略したときと `"-"` のときは、`E0002`（`invalid_macos_setting`、`timestamp needs a sign_identity other than "-"; ad-hoc signatures carry no timestamp`）です（ad-hoc の署名に `codesign --timestamp` を付けても、`codesign` は誤りを出さずにタイムスタンプのない署名を作るためです）。この検査は節を読み終えた後に行うので、キーの順序によりません。`icon` と `resources` のコピー先の名前、および `embed` のコピー先の名前が（ASCII の大文字小文字を無視して）重なると `E0002` です。

バンドルの形は次のとおりです。

```text
Name.app/
  Contents/
    Info.plist
    PkgInfo                       "APPL????"（8 バイト）
    MacOS/Name                    実行ファイル
    Resources/…                   icon と resources があるとき
    Frameworks/…                  embed があるとき
    _CodeSignature/CodeResources  codesign が作る
Name.app.dSYM/                    -g のとき
  Contents/Info.plist
  Contents/Resources/DWARF/Name
Name.app.trap.json                --trap-info のとき
```

- `Info.plist` はコンパイラが書きます。常に書くキーは `CFBundleExecutable`（実行ファイルの名前）、`CFBundleIdentifier`、`CFBundleInfoDictionaryVersion`（`6.0`）、`CFBundlePackageType`（`APPL`）、`LSMinimumSystemVersion`（リンクした実行ファイルの `LC_BUILD_VERSION` の `minos`。`[macos] min_version` と `MACOSX_DEPLOYMENT_TARGET` はここを通って届きます。既定は `12.0`）、`NSHighResolutionCapable`（`true`）で、ほかは上の表のキーを書いたときだけです。形は XML で、`plutil -convert xml1` の出力と同じバイト列です（キーは UTF-16 の符号単位の順、インデントはタブ、置き換えるのは `&`・`<`・`>` だけ）。
- `info_plist` のファイルは XML の property list の部分集合として読みます。要素は `dict`・`array`・`string`・`integer`・`real`・`true`・`false`・`date`・`data`、実体参照は定義済みの 5 つと数値文字参照だけで、コメント・XML 宣言・Apple の DOCTYPE は読み飛ばします。バイナリ形式（`plutil -convert xml1` で変換できます）、CDATA、ほかの処理命令や DOCTYPE、重複したキー、128 段を超える入れ子、1 MiB を超えるファイル、最上位が辞書でないものは `E2001`（`macos_bundle_input_invalid`）です。`integer`・`real`・`date` は形を検査して書かれたままコピーします（`plutil` のような数の正規化はしません）。コンパイラが書くキー（上の 12 個。`[macos]` で設定していなくても）と重なるキーがあると `E2000`（`macos_bundle_conflict`）です。
- `resources`・`embed`・`icon` のコピーは、中身のバイトと実行権限の有無（`0o755` か `0o644`）だけをコピーします。拡張属性（`com.apple.FinderInfo`・`com.apple.quarantine` など）・ACL・時刻はコピーしません。ディレクトリの中のシンボリックリンクは、相対で、コピー対象ディレクトリの外へ出ないものだけを同じリンクとしてコピーし、それ以外は `E2001`（`macos_bundle_input_invalid`）です（マニフェストに書いたパスそのものがリンクのときは、その先をコピーします）。`icon` は `icns` の magic と長さを検査します。`embed` に Mach-O でもなく `.framework` でもないものを書くと `E2001` です（Mach-O かどうかは先頭の 8 バイトで決めます。64 bit の Mach-O と、アーキテクチャーの数が 1〜30 の fat のファイルで、同じ `0xCAFEBABE` で始まる Java のクラスファイル（その位置に版の 45 以上を持つ）は Mach-O ではありません。`embed` の framework の中のコードの判定も同じです。`Contents/Frameworks` のコードでないファイルは署名を壊すので、`resources` に置きます）。読めない入力は `E2001`（`io_failure`）です。入力の誤りは、実行ファイルをビルドする前に報告します。
- 署名は `embed` の各要素、最後にバンドルの順に内側から行い、`--deep` は使いません。署名の Identifier は `bundle_id` になり、`codesign --verify --deep --strict` を通ります。署名のキー（`sign_identity`・`entitlements`・`hardened_runtime`・`timestamp`）を 1 つも書かなければ、M15 と同じ ad-hoc の署名（`codesign --force --sign - <パス>`）です。キーを書くと、各要素とバンドルを `codesign --force --sign <identity> [--options runtime] [--timestamp | --timestamp=none] <パス>` で署名し（timestamp の引数は ad-hoc でないときだけ）、`--entitlements <ファイル>` はバンドルの署名にだけ付けます（entitlements はプロセスの性質で、dylib と framework には効きません）。identity の文字列はシェルを経ずに 1 つの引数として渡すので、空白・括弧・引用符を含めても誤りません。`codesign` に渡すパスはどれも、オプションとして読まれない形（一時ディレクトリの絶対パス、`-` で始まる相対パスには `./` を前置）です。
- `embed` の `.framework` の中のコードは、その framework より先に、深いものから同じ引数で署名します。対象は入れ子の `.framework`（その中のコードの後に）と、framework 自身の実行ファイル（根か `Versions/<版>` の直下の `<名前>`）以外の Mach-O のファイルで、シンボリックリンクはたどらず、名前の順に並べます（中にコードのない framework の署名は M15 と同じです。M15 は外側の framework だけを署名したので、中に署名のないコードを持つ framework では `codesign` が `code object is not signed at all` で失敗していました）。framework の中の、コードを持つアプリケーション・XPC サービス・app extension・`.bundle`・`.plugin`（拡張子 `app`・`xpc`・`appex`・`bundle`・`plugin`）は、それぞれの種類のバンドルとして署名する必要があり `--emit app` は扱わないので、実行ファイルをビルドする前に `E2001`（`macos_bundle_input_invalid`）です（コードを持たない資源の `.bundle` は資源として受け付けます）。`Versions/Current` が指す版のほかに版（`Versions/A` など）を持つ framework（`embed` したものとその中の入れ子のもの）も `E2001`（`macos_bundle_input_invalid`）です。`codesign` は framework の現在の版だけを署名し、2 つ以上の版を持つ framework を埋め込んだアプリは、ほかの版をどう署名しても検証に通らない（`embedded framework contains modified or invalid version`）ためで、現在の版だけを残します（M15 の段で作ったそうしたバンドルも検証に通りませんでした）。`hardened_runtime` と `timestamp` は書いたときだけ有効で、Developer ID の identity から自動では有効になりません。`codesign` は環境変数 `TSUZURI_CODESIGN`（空でも設定済み）、配布物の `bin/`、`PATH` の順に探し、起動できなければ `E2002`（`external_tool_not_runnable`）、失敗すれば `E2002`（`external_tool_failed`。identity が keychain にない、タイムスタンプのサーバーに届かない、など。ツールの出力と、identity・タイムスタンプの確かめ方を付けます）です。署名はキャッシュせず、`TSUZURI_CODESIGN` はキャッシュのキーに入りません。
- `entitlements` のファイルは `info_plist` と同じリーダ（パーサ）で読み、読めなければ `E2001`（`io_failure`）、property list でないか最上位が辞書でなければ `E2001`（`macos_bundle_input_invalid`）です。出力のバンドルが `entitlements` のファイルを含む場合、および `--trap-info` の `Name.app.trap.json` が `[macos]` の入力（`entitlements`・`info_plist`・`icon`、`resources`・`embed` の要素とその中）に当たる場合は `E2003`（`output_overwrites_input`）です。
- ad-hoc の署名（`sign_identity` が `"-"` か省略）に `hardened_runtime = true` を付け、`embed` が空でなく、entitlements に `com.apple.security.cs.disable-library-validation` の `<true/>` がなければ、実行ファイルをビルドする前に `E2000`（`macos_signing_conflict`、`an ad-hoc signature with hardened_runtime cannot load the embedded 'libfoo.dylib': dyld requires the same Team ID; sign with a Developer ID or add com.apple.security.cs.disable-library-validation to the entitlements`）です。ad-hoc の署名には Team ID がないので、hardened runtime のプロセスは、どう ad-hoc で署名した dylib・framework も読み込めません（dyld が `different Team IDs` で拒み、起動時に `SIGABRT` で終わります。macOS 27.2 で確認しました。CI の macOS 15 では、ad-hoc の hardened runtime の実行ファイルが ad-hoc の dylib を拒まずに読み込みました。版によって違うので、検査は拒む版に合わせています）。同じ規則は、`embed` でなく `--link`・`[native]` でバンドルの外の dylib をリンクしたアプリと、GPU のランタイム（Homebrew の `libvulkan` など）の `dlopen` にも当たりますが、ビルドの時点では区別しにくいので検査しません。Developer ID で署名すると、内側のコードも同じ identity（同じ Team ID）になるので読み込めます（本物の Developer ID では未確認）。
- `-g` は、`dsymutil` の出力を `Name.app.dSYM/Contents/Resources/DWARF/Name` に置き、`dsymutil` と同じ 7 つのキーの `Info.plist`（識別子は `com.apple.xcode.dsym.<bundle_id>`）を書きます。UUID が実行ファイルと一致するので、lldb は `target symbols add` なしで読みます。`--emit exe` のフラットな `<出力>.dwarf` は作りません。`-g` のないビルドは `Name.app.dSYM` を作らず、既存のものにも触れません。
- バンドルは出力先の横の一時ディレクトリで組み立てて署名し、最後に入れ替えます。失敗したビルドは前のバンドルをそのまま残し、中途半端なバンドルを残しません。既存の `Name.app` を置き換えるのは、それがシンボリックリンクでないディレクトリで、`Contents/Info.plist` の `CFBundleIdentifier` と `CFBundleExecutable` が今回の `bundle_id` と実行ファイルの名前に一致するときだけです（dSYM は `CFBundlePackageType` が `dSYM` で識別子が一致するときだけ）。違えば `E2003`（`app_output_not_owned`）です。出力のバンドルがプロジェクトのソース・マニフェスト・`[macos]` の入力を含む場合は `E2003`（`output_overwrites_input`）、リンク入力を含む場合は `E2003`（`output_overwrites_link_input`）です。
- ビルドキャッシュに入るのは中の実行ファイルだけで、キーは同じオプションの `--emit exe` と同じです（`-g` のキーに入る出力パスは `Name.app/Contents/MacOS/Name`）。資源・`Info.plist`・署名はキーに入らず、バンドルの組み立てと署名はキャッシュに当たっても毎回行います。
- `--emit app` はリンク行を変えません。`embed` した `@rpath` の dylib を実行時に読ませるには、`--rpath @executable_path/../Frameworks`（または `[native] rpath`）を指定します。リンカーフラグも足さないので、署名のキーは実行ファイルのバイト列を変えません（変わるのは署名だけです）。
- モジュール探索はプロジェクトのディレクトリをすべてたどり、ディレクトリへのシンボリックリンクを `E1011` で拒みます。`Versions/Current` のようなリンクを持つ `.framework` は、プロジェクトのディレクトリの外に置いて `embed = ["../vendor/Foo.framework"]` のように指定し、それを埋め込んだバンドルの出力先（`-o`）もプロジェクトのディレクトリの外にします。

### 公証（`tsuzuri notarize`）

`tsuzuri notarize Name.app --keychain-profile <名前>`（M16）は、`--emit app` で作り、Developer ID で署名したバンドルを Apple の公証サービスへ送り、ticket をステープルします。バンドルは作り直さないので、`build --emit app` の後に走らせます。

1. ホストが macOS でなければ `E2000`（`option_unsupported_platform`、`notarize needs a macOS host with the Xcode Command Line Tools`）です。
2. 引数は `.app` で終わるディレクトリ 1 つと、必須の `--keychain-profile <名前>`（1 回だけ）です。ほかのオプション・2 つ目のパス・パスがない・`.app` のディレクトリでないときは `E2000`（`usage_error`）、`--keychain-profile` の値がない（次の引数が `-` で始まる場合を含む）ときは `E2000`（`option_missing_value`）、2 回書くと `E2000`（`duplicate_option`）で、どれも終了コード 2 です。`--keychain-profile` がないときの文は `notarize needs --keychain-profile NAME; create the profile once with xcrun notarytool store-credentials` です。
3. 署名を事前に検査します。`codesign --verify --deep --strict` が通り、`codesign -dv --verbose=4` の表示に `Authority=Developer ID Application:` で始まる行、code directory の `flags=` の括弧の中の `runtime`、`Timestamp=` の行（安全なタイムスタンプ）の 3 つがそろわなければ、zip も送信もせずに `E2000`（`notarize_signature_unsuitable`）で終わります（終了コード 1）。文は欠けたものだけを挙げ、`'Probe.app' is not ready for notarization: it needs a Developer ID Application signature, the hardened runtime and a secure timestamp; set [macos] sign_identity, hardened_runtime = true and timestamp = true, then build it again with --emit app` の形です。検証が通らない署名（署名の後にファイルを足したバンドルなど）も同じ kind で、`codesign` の出力を付けます。
4. バンドルの横の一時ディレクトリに `ditto -c -k --keepParent` で `Name.zip` を作り、`<notarytool> submit <zip> --keychain-profile <名前> --wait --output-format json` を走らせます。`<notarytool>` は環境変数 `TSUZURI_NOTARYTOOL`（空でも設定済み）、なければ `xcrun notarytool` です（`/usr/bin/notarytool` はありません）。標準出力と標準エラーを分けて受け、標準出力が `id` と `status` を持つ JSON なら、終了コードによらず `status` で決めます。`Accepted` なら次へ進みます。ほかの状態（`Invalid` など）は、`<notarytool> log <id> --keychain-profile <名前>` の JSON の `issues` の先頭 20 件（`severity: message (path)` の形。21 件目からは `and N more`）を付けて `E2002`（`notarization_rejected`、`notarization of 'Probe.app' ended with status Invalid (submission <id>)`）です。標準出力をそう読めなければ（資格情報の誤りは JSON でなく標準エラーの文で出ます）、終了コードと標準エラーの文を付けて `E2002`（`external_tool_failed`）です。
5. `xcrun stapler staple <app>`、次に `xcrun stapler validate <app>` を走らせ、失敗は `E2002`（`external_tool_failed`）です。`stapler` を差し替える環境変数はありません。
6. 成功すると標準出力に `notarized 'Probe.app' (submission <id>); the ticket is stapled` を書き、終了コード 0 です。

一時ディレクトリは成功しても失敗しても消し、zip をバンドルの横に残しません。秘密（Apple ID・アプリ用パスワード・API キー）は引数・マニフェスト・環境変数のどれでも受け取りません。資格情報は `xcrun notarytool store-credentials <名前> --apple-id … --team-id …` で 1 回だけ keychain に入れ、その profile の名前だけを渡します。`timestamp = true` の署名と公証はネットワークを使うので、オフラインの開発では `timestamp = false` で署名し（`--timestamp=none` を渡すので、タイムスタンプのサーバーに問い合わせません）、配る前に `timestamp = true` で作り直します。`notarize` は、バンドルのパスを絶対パスにしてからツールに渡すので、`-` で始まる名前のバンドルもオプションとして読まれません。`notarize` は `--json` を受け付けません。ad-hoc のバンドルを `spctl -a` で検査すると常に拒まれるので、公証の結果の確認（`spctl -a -vv -t exec Probe.app` が `source=Notarized Developer ID` を出すこと）は Developer ID で署名したバンドルだけで意味があります。本物の Developer ID での署名・公証・ステープルは、まだ確かめていません（テストはモックの `notarytool`・`stapler` で両方の道を確かめます）。

macOS（arm64）のネイティブの実行ファイル（`build --emit exe`・`run`・`--emit app` の中の実行ファイル）のセキュリティ機能は、`tests/macos_hardening.mjs`（Apple ld の構成）および `scripts/toolchain/smoke.mjs`（同梱ツールチェーンの `zig cc` 構成）が `-O0`・`-O3` で固定します（各検査が失敗しうることも、性質を壊した実行ファイルで確かめます）。PIE であること、`MH_ALLOW_STACK_EXECUTION`（実行できるスタック。`otool -hv` は `ALLOW_STACK_EXECUTION` と出す）がないこと、書き込みと実行を同時に許すセグメントがないこと（`__TEXT` は `r-x`、`__DATA_CONST`・`__DATA` は `rw-`）は、Apple ld・同梱ツールチェーンのどちらでも成り立ちます。また、再配置を伴う定数（クロージャの記述子 `@tz.desc.*`、ポインタを含む静的定数 `@tz.static.*`、`dyn` vtable `@"tz.vtable.*"`、Objective-C ブロック記述子 `@tz.objc.block.descriptor.*`、および C ランタイムのポインタ表）は Mach-O ターゲットで明示的に `__DATA_CONST,__const` へ配置されるため、Apple ld と同梱ツールチェーンのどちらの構成でも `SG_READ_ONLY`（`flags 0x10`）を持つ `__DATA_CONST` セグメントに置かれ、dyld による fixup 後は読み取り専用になります（GA15。実行中の書き込みは SIGBUS 等のシグナルで終了します）。JIT（`MAP_JIT`・`pthread_jit_write_protect_np`）を使わず、C のランタイムが `PROT_EXEC` のメモリマッピングを作らない（tzroutine のスタックは `PROT_READ | PROT_WRITE` と `PROT_NONE` のガードページ（センチネル））のはランタイムのコードの性質です。hardened runtime は既定では有効にならず、`[macos] hardened_runtime = true`（または手で `codesign --options runtime`）で署名したときだけ有効で、そう署名しても同じ出力と終了コードで動き、`allow-jit` などの entitlements は要りません。C のランタイムは、Apple ld 構成では Apple clang の既定の stack protector（`ssp`）を `-O0`〜`-O3` で持ちますが、同梱ツールチェーン構成では `-O0` のみで成り立ちます（`-O1`〜`-O3` の同梱ランタイムオブジェクトは `___stack_chk_guard` を参照しません）。また同梱ツールチェーン構成の既知の制約として、zig リンカーが従来の `LC_DYLD_INFO_ONLY` を用いるため、遅延束縛の import ポインタ（`__DATA,__la_symbol_ptr`）は書き込み可能なまま残ります。生成コードの関数は stack protector を持ちません（M16 の D3。生成コードのスタックの配列への書き込みは境界検査で守られ、`ssp` を付けても保護される関数は 1 プログラムにつき 1〜3 個（IO の書き込みの 256 バイトの UTF-8 の作業領域など）で、`--freestanding` の object が C ライブラリの `__stack_chk_guard` を要るようになるためです。測定は `docs/benchmarks.md`）。

### Windows のリソース埋め込み（`[windows]` セクション）

ルートパッケージの `Tsuzuri.toml` の `[windows]` セクション（W09・W10）は、Windows ターゲットのネイティブ実行ファイル（`build --emit exe` と `run`）に PE サブシステムおよびアプリケーションマニフェスト・アイコン・バージョン情報・任意の `.rc`／`.res` リソースを埋め込みます。依存パッケージの `[windows]` は読まず、既定のマニフェスト・アイコン・バージョン情報も暗黙に付与しません（キーを省略したビルドは `.rsrc` セクションを作りません）。`tsuzuri test`・`bench` のランナー、共有ライブラリ・オブジェクト出力、および Windows 以外のターゲットではリソースのキーを読みません。

```toml
[windows]
subsystem = "windows"
manifest = "app.manifest"
icon = "app.ico"
version = "1.2.3.4"
resources = ["dialogs.rc", "prebuilt.res"]
```

| キー | 値 | 埋め込まれるリソース（言語 `0x0409`） |
| --- | --- | --- |
| `subsystem` | `"console"` または `"windows"` | PE サブシステム（CLI の `--subsystem` が優先） |
| `manifest` | ルートパッケージからの相対パス（UTF-8 XML、BOM 可、1 MiB 以下） | `RT_MANIFEST`（24）ID 1 |
| `icon` | ルートパッケージからの相対パスの `.ico` ファイル | 画像ごとの `RT_ICON`（3）ID `1..n` と `RT_GROUP_ICON`（14）ID 1 |
| `version` | `"A.B.C"` または `"A.B.C.D"`（各 0〜65535 の先頭 0 なし 10 進数。`D` 省略時は `0`） | `RT_VERSION`（16）ID 1（`VS_VERSIONINFO`：`FILEVERSION`／`PRODUCTVERSION` と `"040904b0"` の `"FileVersion"`／`"ProductVersion"`） |
| `resources` | `.rc` または `.res` の相対パスの 1 行配列 | `.rc` はリソースコンパイラで `.res` に変換し、32-bit `.res` の全エントリを取り込みます |

- `manifest`・`icon`・`version` はコンパイラ内部（`src/winres.rs`）で外部ツールを使わずに決定的な 32-bit `.res` として生成し、`resources` を含む全入力を記述順に 1 つの `.res` へ統合してリンクに渡します。数値 ID の `RT_ICON` と `RT_CURSOR` は入力ごとに連番へ振り直し、対応する `RT_GROUP_ICON`・`RT_GROUP_CURSOR` の参照 ID も更新します（`icon` キーはグループ名 `1` を使うため、`.rc` 側の `ICON` は `2` などの別名にします）。それ以外の `(種類, 名前, 言語)` が重複した場合は `E2000`（`windows_resource_conflict`）です。
- `.rc` ファイルのリソースコンパイラは、①環境変数 `TSUZURI_RC`（空文字列でも設定済みとみなし後続へ進まず `E2002`）、②同梱ツールチェーンの `zig rc`（Windows x64）、③Clang と同じディレクトリまたは `PATH` の `llvm-rc`、④`PATH` の `rc.exe` の順にその `.rc` の親ディレクトリを作業ディレクトリとして実行します。見つからない場合は `E2002`（`resource_compiler_missing`。Windows Arm64 の同梱ツールチェーンにはリソースコンパイラを含まないため `.rc` には `TSUZURI_RC` が必要ですが、`manifest`・`icon`・`version` と `.res` は外部ツールなしで動作します）、失敗時は `E2002`（`external_tool_failed`）です。
- マニフェストのキー・値の形式違反は `E0002`（`invalid_windows_setting`）、ファイル読み込み失敗は `E2001`（`io_failure`）、不正な `.ico`・UTF-8 でないマニフェスト・不正な 32-bit `.res` は `E2001`（`windows_resource_invalid`）、出力先がリソース入力を上書きする場合は `E2003`（`output_overwrites_link_input`）です。
- `[native] link` とは異なり、`[windows]` のリソースは統合後の `.res` バイト列をビルドキャッシュのキー（`windows-resources`）に含めるため、ビルドキャッシュがそのまま有効です（`.rc` から `#include` されたヘッダーやアイコンの変更も出力 `.res` の変化として確実に検知されます）。
- Common Controls 6、PerMonitorV2 DPI、UTF-8 コードページ（`GetACP() == 65001`）、長いパスを有効にする推奨マニフェスト例は次のとおりです（`<assemblyIdentity>` と `xmlns:asmv3="urn:schemas-microsoft-com:asm.v3"` を含めます）。

```xml
<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0" xmlns:asmv3="urn:schemas-microsoft-com:asm.v3">
  <assemblyIdentity type="win32" name="app" version="1.0.0.0"/>
  <dependency><dependentAssembly>
    <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0"
      processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
  </dependentAssembly></dependency>
  <asmv3:application><asmv3:windowsSettings>
    <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    <activeCodePage xmlns="http://schemas.microsoft.com/SMI/2019/WindowsSettings">UTF-8</activeCodePage>
    <longPathAware xmlns="http://schemas.microsoft-com/SMI/2016/WindowsSettings">true</longPathAware>
  </asmv3:windowsSettings></asmv3:application>
</assembly>
```

### 生成バインディング

`tsuzuri build <path> --target wasm32 --emit bindings-js [-o <name>.mjs]` は、上の ABI を型付きで呼ぶ JavaScript の ES module `<name>.mjs` と、TypeScript 宣言 `<name>.d.mts` を出します（E13）。グルーは `CheckedModule` の公開 ABI だけから作り、LLVM を通さず、`-O` を無視します。`.wasm` は同じソースから別にビルドします。`--target wasm32` 以外、`-o` が `.mjs` で終わらない場合、`.wasm` のためのオプション（`--trap-info`、`--debug-info`、`--debug-output`、`--wasm-feature simd128`、`--allocator`）を付けた場合は `E2000`、`export def` がなければ `E2004` です。生成物は、export と import の名前のバイト順と `record_name` の順に並べたディスクリプタテーブルと、同梱の固定ランタイム（`src/runtime/bindings-core.mjs` と、1 スレッドの `bindings.mjs` かスレッドプールの `bindings-threads.mjs`）からなり、同じ入力からバイト単位で同じものができます。生成 IR、WASM、`--emit header` の出力は変わりません。

- 型の対応: 8〜32-bit の整数は範囲を検査した `number`（符号なしの結果は `>>> 0`）、`i64`／`i64u` は範囲を検査した `bigint`（`i64u` の結果は `BigInt.asUintN(64, …)`）、`f32`／`f64` は `number`、`bool` は `boolean`、`ref [i64]`／`ref [f64]`／`ref [ubyte]` は `BigInt64Array`／`Float64Array`／`Uint8Array`（通常の配列は `TypeError`）、`ref string` は UTF-16 のままの `string`、`ref utf8string` は `isWellFormed()` を満たす `string`、所有結果は複製した型付き配列か `string`、スカラーレコードは `record_name` の interface（固定長配列のフィールドは長さの一致する配列）、ハンドルは 0 以上 2^32 未満の整数（TypeScript では `tz_handle_…` でタグ付けした `number`）、コールバックは import の呼び出し中だけ有効な関数です。
- 評価順序と所有権: 引数の個数・型・範囲を先に検査し（失敗は `TypeError`／`RangeError` で、インスタンスに触れない）、インスタンスを用意し、入力を左から順に `tsuzuri_alloc` へ複製し、out 領域を確保して `tz_<name>` を呼び、結果を複製して `tsuzuri_free` し、out と入力を逆順に解放します。JavaScript は wasm のポインタを保持しません。`withBorrowed(kind, length, callback)` は callback の間だけ wasm 側の領域を `Borrowed` として貸し、複製を 1 回減らします。
- import: `load` の `imports` に WASM の import 名をキーとした関数を渡します。グルーはモジュールが宣言した import だけを渡し、import を足しません。借用入力は複製して渡し、所有結果はグルーが確保してディスクリプタを書きます。`--wasm-feature threads`、IO の入口、`--debug-output`、`--wasm-host wasi`、`--allocator host` のモジュールと、wasm64 のモジュールは `load` が拒否します。
- トラップ: export の呼び出し中に出た例外はインスタンスを捨て、次の呼び出しで同じモジュールと import から同期的に作り直します（[トラップ位置](#トラップ位置) の境界と同じ規則）。ホストの例外は同じ値のまま、`WebAssembly.RuntimeError` は `TsuzuriTrap`（`trap.reason` が `"trap"`、`site` は `tsuzuri_trap_site`、`sites` を渡せば位置と種類）、スタック枯渇は `reason: "stack"` の `TsuzuriTrap` になります。同期の作り直しが失敗したとき（Chrome のメインスレッドは 8 MB を超えるモジュールで拒みます）は、その呼び出しが `Error` で失敗し、`ready()` が非同期に作り直します。
- JSPI: `--wasm-feature jspi` を付けると、表に `"jspi": true` を持つグルーを出します。すべての export は `WebAssembly.promising` でラップして呼ぶ `Promise` を返す関数になり（宣言の戻り値も `Promise<T>`）、同じインスタンスへの呼び出しを呼び出しの順に直列化します。入力は呼び出しの時点で複製し、`withBorrowed` は `TypeError` です。`load` は `WebAssembly.Suspending` と `WebAssembly.promising` を持たないエンジンを拒否します。JSPI で中断するのは `--wasm-feature net` のソケットの呼び出しと tzroutine の待ちです（TZ13 より前は `Async.block_on` の待ちも）。tzroutine を起動するモジュールのグルーは、表に `"tzroutine": true` を持ち、`tsuzuri_tz` の import とエグゼキュータを持ちます（[tzroutine](#tzroutine)）。
- スレッド: `--wasm-feature threads` を付けると、同じ表から、ブラウザの Web Worker でスレッドプールを作るグルーを出します。`load` は `crossOriginIsolated` と `SharedArrayBuffer` を確かめ、満たさなければワーカーを起動せずに `Error` を投げます（逐次実行へは切り替えません）。共有メモリと、補助ワーカーの起動、スタックの割り当て、失敗時の poison は `src/runtime/wasm-threads.mjs` と同じ手順です。export は調整役のワーカーで動いて `Promise` を返し、ホスト関数は各ワーカーで `importsModule` の `createImports({ workerId, data })` から作ります。トラップやホストの例外はプール全体を止め、作り直しは `load` からです。

`tsuzuri build <path> --emit shared` は、`tz_<name>` と、定義されていれば `tsuzuri_alloc`、`tsuzuri_free`、`tsuzuri_main`、`tsuzuri_alloc_stats`、`tsuzuri_try_<name>` だけを export する共有ライブラリ（macOS の `.dylib`、Linux の `.so`、Windows の `.dll` と同じディレクトリのインポートライブラリ `<stem>.lib`）を出します。Windows では出力ファイル名は `.dll`（大文字・小文字を問わない）で終わる必要があり、それ以外は `E2000`（`output_extension_invalid`）です。MSVC リンカーでの `-g` は隣に `<stem>.pdb` を書き、ビルドキャッシュは `.dll`・`<stem>.lib`・`.pdb` の組を返します。Windows の DLL は自身の CRT（MSVC は静的な `libcmt`、同梱の MinGW は UCRT）を持つため、ホストへ返した所有結果は必ずその DLL の `tsuzuri_free` で 1 回だけ解放してください（ホストの `free` は別のヒープです）。また、tzroutine などのランタイムスレッドは停止しないため、`FreeLibrary`（および POSIX の `dlclose`）によるアンロードは対象外であり、プロセス終了まで読み込んだままにします。実行ファイルと同じくリンク入力を受け、未解決のシンボルは `E2002` です。`--allocator host` と native 以外のターゲットは `E2000` です（`--trap-mode return` は Windows の DLL でも使えます。W35）。C・C++ のホストは Windows では `<stem>.lib` でリンクします（C ヘッダーに `dllimport` は付きません。1 つの C ホストに複数の Windows DLL をインポートライブラリでリンクする場合は、`tsuzuri_free` が最初のインポートライブラリに解決されるため、C ホストでは `GetProcAddress` で各 DLL の `tsuzuri_free` を呼び分けてください。生成される C++20・C#・Python のバインディングは DLL ごとに自身の `tsuzuri_free` を解決します）。`--emit bindings-cs`、`bindings-py`、`bindings-cpp`、`bindings-swift` は、同じ表から C#（`[LibraryImport]`、`SafeHandle` で所有する結果、`ReadOnlySpan<T>` の借用入力、blittable な struct のレコード、`Maybe<H>`／`Maybe<ref H>`／`Maybe<ref R>` に対する `Handle?`・`in R?`。Windows では `<stem>.dll` を探索）、Python（`ctypes`、通常バッファは複製して `tsuzuri_free`、`Maybe` は `Handle | None`・`R | None`、`ref Tensor.View<T>` は NumPy `ndarray`・`memoryview`・DLPack 0.8／1.0 CPU テンソルの任意ストライド／転置／負ストライドをゼロコピー借用し、`Tensor<T>` 結果は PEP 3118 `memoryview()`・`__array_interface__`・`__dlpack__()`（`"dltensor"` カプセル）を備えた所有ラッパー `TensorBuffer` として返却。Windows では `<stem>.dll` を探索）、C++20（C ヘッダーの上の RAII。`std::span`、`std::u16string_view`、`tsuzuri_free` を呼ぶ所有型、`Maybe` は `std::optional<Handle>`・`const std::optional<R> &`）、Swift（M11。型宣言の `nonisolated`（SE-0449）を使用するため Swift 6.1 以降のコンパイラが必要。Swift 言語モード 5・6 および `-default-isolation MainActor` に対応し、Swift 6.4.2 で検証済みの単一 `.swift` ファイル。`--emit header` の C ヘッダーを `-import-objc-header <name>.h` または Clang モジュール `<Name>C` の module map で読み込み、配列 `[Scalar]` 借用入力・所有戻り値の `tsuzuri_free` 解放・`OpaquePointer` ハンドルラッパー・`Optional` による `Maybe`・`<Namespace>.TrapError`／`NestedCallError` を提供）のバインディングを出します。どれも引数を C ABI の前に検査し（不正な UTF-8 や `Some` でラップされた Null ハンドルは呼ぶ前に例外）、`--trap-mode return` を付けると `tsuzuri_try_<name>` を呼んでトラップを各言語の例外にします（Windows でも同じです。W35）。付けないと、トラップはプロセスを終わらせます。

`tsuzuri build <path> --emit bitcode` は、C・C++ のホストが `-flto=thin` で小さな公開関数を inline できるように、プログラムと、それが使う C ランタイムを 1 つにまとめた ThinLTO の LLVM bitcode（`.bc`）を出します。外から見える強い定義は `tz_<name>`（`--trap-mode return` では `tsuzuri_try_<name>`、`--allocator counting` では `tsuzuri_alloc_stats`、標準入出力の入口では `tsuzuri_main`）で、`tsuzuri_alloc`、`tsuzuri_free`、`tsuzuri_trap_hooks`、`tsuzuri_soft_*`、`tsuzuri_small_*` は弱い定義です（TZ13 より前は、`Async` のエグゼキュータの `tsuzuri_async_poll`・`tsuzuri_async_complete`・`tsuzuri_async_post` もありました）。C ランタイムのそれ以外の関数は内部になります。IR の全関数に、同じ Clang が C の関数に付ける `target-cpu` と `tune-cpu`（`--cpu native` と wasm32 の `simd128` は `target-features` も）を付け、`"target-features"` を持つ F08 の `@cpu` 版はそれを保ちます。ホストは、bitcode を書いた Clang と同じ Clang で、`-flto=thin`（Linux は `-fuse-ld=lld`）でリンクします。C ランタイムを使うプログラムには、Clang と同じ LLVM の `llvm-link` が要ります。`--target wasm32` は C ランタイムも `llvm-link` も使わず、`wasm-ld` の LTO でホストへ inline できます（ただし `--wasm-feature simd128` の `.bc` をリンクする場合は、自動ベクトル化が 8・16 ビットレーンの可変長論理右シフトや回転を生成して LLVM WebAssembly バックエンドの不具合に当たるのを避けるため、`-mllvm -vectorize-loops=false -mllvm -vectorize-slp=false` を渡してください）。Windows と `wasm64`、`--freestanding`、`--strip`、`--profile-generate`・`--profile-use`、リンク入力、WASM の threads・jspi・webgpu・net・tail-call・WASI は `E2000` です。ビルドキャッシュは使いません。測定と確かめた組み合わせは [ネイティブ連携](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/compiler/native-interop.md) と [benchmarks.md](benchmarks.md#pr08-言語間-lto-と-bitcode-出力) にあります。

### ホスト提供の allocator

`tsuzuri build` の `--allocator system|host|counting|small` は、Tsuzuri が管理するすべてのヒープ確保（`@tz.alloc`／`@tz.free`／`@tz.realloc`。文字列・配列・Vec・関数値の環境・dyn 値・`tsuzuri_alloc` で確保する所有バッファを含む）の行き先を選びます。
`--allocator` 省略時の既定は、ネイティブ 64-bit の単体実行ファイル（`--emit exe`、かつ `Domain`・`--trap-mode return`・`--freestanding` 未使用）で `small`（PM15）、それ以外の出力（`object`・`shared`・`static`・`llvm`・`header`・`bindings-*`・WebAssembly・`Domain` 使用プログラム・`--trap-mode return`）では `system` です。
`system` はネイティブで C ライブラリの `malloc`／`realloc`／`free`、WASM でモジュール内のヒープ（容量別のリストと小さなブロックのキャッシュ、終端のブロックのその場の拡張）を使い、単体実行ファイルでも明示指定で `small` から切り替えられます。
`host` はホストがリンクまたはインスタンス化する出力（`--emit object`、`llvm`、`header`、WASM）で使い、実行ファイルとは併用できません。`counting` は実行ファイルと共有ライブラリにも使えます。どちらもカーネル出力（`wgsl`・`wgsl-relaxed`・`spirv`・`spirv-relaxed`）と `--trap-mode return` との併用は `E2000` です。`run`・`test` も `--allocator counting` だけを受け、ほかの値・コマンドでは `--allocator is only valid with build` の `E2000` です。

`--allocator host` の出力は、ホストがリンク時に定義する次の 3 関数を呼びます（`--emit header --allocator host` のヘッダーの `extern "C"` 区間に入ります）。

```c
void *tsuzuri_host_alloc(uint64_t size, uint64_t align);
void tsuzuri_host_free(void *ptr, uint64_t size, uint64_t align);
void *tsuzuri_host_realloc(void *ptr, uint64_t old_size, uint64_t new_size, uint64_t align);
```

- `align` は常に 16 で、戻り値は 16 の倍数でなければなりません。null と 16 の倍数でない戻り値は、その場で `AllocationFailure` のトラップになります（再試行はありません）。
- 各ブロックの先頭 16 バイトに要求サイズを置くので、`size`・`new_size` は要求サイズ + 16 で、常に 17 以上です（`tsuzuri_alloc(0)` は 17）。`tsuzuri_host_free` と `tsuzuri_host_realloc` の `old_size` は、そのブロックを確保（または最後に resize）したときのサイズと一致します。Tsuzuri が受け取るポインターは戻り値 + 16 です。要求サイズが 2^63 - 17 を超えるとホストを呼ばずにトラップします。
- `tsuzuri_host_free` の `ptr` は null でない未解放のブロックで、各ブロックで一度だけ呼ばれます。`tsuzuri_host_realloc` は null でない `ptr` と 0 でない `new_size` でだけ呼ばれ、先頭 `min(old_size, new_size)` バイトを保ちます。0 への resize は解放に、null からの resize は確保になります。
- 呼び出しの回数・順序は `system` と同じで、Tsuzuri の確保・解放 1 回がホストの呼び出し 1 回です。3 関数は tzroutine のスケジューラーのスレッドやホストの複数スレッドから同時に呼ばれうるので、スレッド安全に実装します（Tsuzuri 側は lock を置きません）。3 関数の中から Tsuzuri の関数を呼ぶこと、longjmp や C++ 例外で抜けることはできません。
- ホストへ返した所有バッファは従来どおり `tsuzuri_free` で解放し、`tsuzuri_host_free` を直接呼びません（ヘッダーの 16 バイトの分だけずれます）。
- WASM（wasm32・wasm64）ではモジュールが 3 関数をモジュール `tsuzuri_heap` の `alloc`・`free`・`realloc` から import し、`memory` と `__heap_base` を export します。ホストは `__heap_base` より上の線形メモリを管理し、必要なら `memory.grow` します。`--wasm-feature threads` との併用は `E2000` です。

`--allocator counting` は `system` の allocator を同じ 16 バイトのヘッダーでラップし、確保回数・解放回数・現在の要求バイト数・その最大値を数えます（原子的に更新します）。ホストは次の関数で値を読みます。WASM では `tsuzuri_alloc_stats`・`tsuzuri_alloc`・`tsuzuri_free`・`memory` を export するので、`tsuzuri_alloc(32)` で確保した 8 バイト境界の領域を渡します（この確保も数に入ります）。

```c
typedef struct tsuzuri_allocation_stats {
    uint64_t allocations;
    uint64_t frees;
    uint64_t live_bytes;
    uint64_t peak_bytes;
} tsuzuri_allocation_stats;
void tsuzuri_alloc_stats(tsuzuri_allocation_stats *stats);
```

ヘッダーでは、この struct は `TSUZURI_ALLOCATION_STATS_DEFINED` のガードの中にあり、`--allocator counting` の 2 つのライブラリのヘッダーを一緒に読んでも 1 回だけ定義されます。

`Alloc` は opt-in の標準モジュールで、`Stats { allocs: i64, reallocs: i64, frees: i64, bytes: i64 }`、`snapshot :: unit -> Stats`、`since :: Stats -> Stats`、`measure :: (unit -> 'a) -> Stats * 'a` を提供します。
`snapshot` は累計、`since` は以前の snapshot との差、`measure` は callback 1 回分の `(差分, 結果)` です。読み取り自体は確保せず、計測区間（スコープ）は入れ子にできます。`since` の対象 `Stats` は最後の引数です。
確保は `allocs`、生きたブロックの正のサイズへの再確保は `reallocs`、解放は `frees` を増やします。null からの再確保は確保、サイズ 0 への再確保は解放、null の解放は無視します。`bytes` は確保サイズと再確保の新サイズ全体の累計で、16-byte ヘッダーを含みません。上記のホスト ABI の 32 バイト・4 フィールドは変わりません。
カウンターはプロセス全体の原子的な 64-bit 符号なし累計を `i64` として読みます。単一スレッドで同じ処理なら決定的ですが、tzroutine や `Parallel.*` の他スレッドも含み、複数フィールドの同時 snapshot ではありません。
この観測は確保効果ではなくデバッグ効果であり、`pure def` から `snapshot`・`since`・`measure` を呼ぶと `E1029`（`reads allocation counters`）です。読み取り自体は確保しません。
選んだテストが `Alloc` に到達するときだけ counting heap を自動連結します。普通のコード生成と `run` は明示の `--allocator counting` が必要で、なし・`system` なら `E1018`、`host`・`small` なら `E2000` です。公開の補助関数は、export や入口などから到達しなければルートから除きます。`check`・`doc`・`lsp` は型検査だけです。std の外から `Alloc.__counter` を呼ぶと `E1022` です。
`measure` の捕捉した所有値は一意でないので、消費して更新する操作は snapshot/since で測ります。詳細と native/wasm32 × `-O0`/`-O3` の 42 契約は [Alloc](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/stdlib/testing/alloc.md) にあります。

`--allocator small` は native の 64-bit の target で使うサイズ区分の allocator です（PM05・PM11・PM15。ネイティブ 64-bit の単体実行ファイルでは `Domain`・`--trap-mode return`・`--freestanding` 未使用時の既定）。実行ファイル（`--emit exe`）・`object`・`llvm`・`header`・`shared` に付けられ、WASM（`E2000`: `--allocator small requires a native target; WebAssembly modules keep their own heap`）・`wgsl`・`spirv`・`--trap-mode return`・`--freestanding` とは併用できません。
0〜512 バイトの確保を、16 バイト刻みの 32 区分（16、32、……、512 バイトのブロック）から返します。それより大きい確保と、区分に属さないポインターは `system` と同じ C ライブラリの `malloc`・`realloc`・`free` です。ブロックにヘッダーはなく、戻り値は 16 バイト境界で、`tsuzuri_alloc`・`tsuzuri_free` の契約は変わりません。ホストへ返した所有バッファは、これまでどおり `tsuzuri_free` で解放します（`small` のブロックを C ライブラリの `free` へ渡すと壊れます）。
区分ごとの region（1 MiB、1 MiB 境界）から切り出し、スレッドごとのキャッシュで確保・解放します。別のスレッドが解放したブロックは、解放したスレッドのキャッシュに入ります。スレッド間で共有する中央のスタックは try-lock で守り、取れなければ待たずに確保は `malloc` へ、解放はキャッシュに残して次の解放でやり直すので、スレッドが他のスレッドを待つことはありません。メモリは OS へ返しません。終わったスレッドのキャッシュ（1 スレッドで約 264 KiB まで）は再利用されません。
1 つのプログラムにリンクした複数のオブジェクト（ランタイムを要しない `--emit object`）は、Windows（COFF の弱い定義は selectany の `comdat any` で出され、`lld-link`・`link.exe`・MinGW のいずれも同じ名前の定義を 1 つ残します）を含むすべてのターゲットでいくつでも 1 つのホストにリンクでき、1 つの状態を共有します（共有ライブラリは自分の状態を持ちます）。`--allocator` は同じ値で揃えてください。`small` のオブジェクトと `system` のオブジェクトをリンクすると、`system` 側のコードが `small` のブロックを `free` へ渡して壊れます。共有ライブラリのブロックは、確保したその共有ライブラリの `tsuzuri_free` で解放してください。macOS や ELF で C のホストが複数の共有ライブラリをリンクすると、ホストが呼ぶ `tsuzuri_free` はリンク行で先に並ぶライブラリへ解決され、その状態は別のライブラリのブロックを知らないため壊れます（各ライブラリの `tsuzuri_free` を `dlsym` で取得して呼び分けてください）。各ライブラリ自身の内部の `tsuzuri_alloc`／`tsuzuri_free` は強い定義（ELF では `-Wl,-Bsymbolic`）で自身に解決されます（GC81）。`small` のブロックは、ASan の use-after-free の検出や leak checker からは、1 MiB の region の `malloc` 1 つとして見えます。テストのために、生成コードは弱い hidden の `tsuzuri_small_stats(uint64_t out[5])`（region から切り出したバイト数、中央とキャッシュにあるバイト数、region の数、キャッシュの数、区分の allocator 自身の `malloc` のバイト数）を持ちます。全部のブロックを解放した後は、最初の 2 つが等しくなります。

`--freestanding`（ネイティブの `--emit object`・`llvm`・`header`、`--allocator host` が必須）は C ライブラリに依存しない出力を作ります。生成コードが参照する外部の関数は、`tsuzuri_host_*`、プログラムが宣言した extern のホスト関数、freestanding な C 環境が提供する `memcpy`・`memmove`・`memset`・`memcmp`（Linux では、LLVM が結果を 0 との等否だけに使う `memcmp` を同じ意味の `bcmp` に置き換えることがあります）、コンパイラの組み込みランタイム（compiler-rt／libgcc。128-bit 整数の除算の `__divti3` など）だけです。CPU ディスパッチは使わず、トラップは `llvm.trap` だけです。
標準 IO、OS API、`Net` のソケット、tzroutine のランタイム（tzroutine、`Parallel.*`、`Mutex`、`DataChannel` など）、プログラム引数、Debug 出力を使うプログラムは `E2000`（`--freestanding cannot use ...`）で、`--emit header` でも同じです。`--trap-info`・`--debug-output` との併用も `E2000` です。

## 診断

<!-- rule: DIA-001 --> <!-- rule: DIA-002 --> <!-- rule: DIA-003 --> <!-- rule: DIA-004 --> <!-- rule: DIA-005 --> <!-- rule: DIA-006 --> <!-- rule: DIA-007 --> <!-- rule: DIA-010 --> <!-- rule: DIA-012 --> <!-- rule: DIA-013 --> <!-- rule: LEX-008 -->

<!-- rule: DIA-009 -->
Tsuzuri コンパイラは、コンパイル成功時には終了コード 0 を返却し、ソースコードの記述エラー、外部ツールの実行失敗、I/O エラー、および実行時エラーが発生した場合は終了コード 1、CLI コマンドライン引数の指定不備が発生した場合は終了コード 2 を返却します。
ファイル拡張子の誤りや通常ファイル以外を入力に指定した場合の拒否も、ソースエラーとして終了コード 1 となります。
コンパイラは可能な限り 1 回の実行で独立した複数のエラーを検知して網羅的に報告します。すべての診断メッセージは一意で安定したエラーコードと正確なソース位置情報を備えており、
ソースファイル ID、開始位置、終了位置、エラーコード、メッセージ本文の順序で整列出力され、同一のエラー診断が重複して報告されることはありません。
関数の型シグネチャに構文・型エラーが存在する場合は、その関数を使用している呼び出し元での二次的な連鎖エラーを自動的に抑制し、他の関数の検証を円滑に継続します。
関数本体ブロックやトップレベルの実行式においては、部分式、引数、ブロック内の型注釈エラーから安全に構文回復を行い、同一本体内の独立した型エラーを一度に収集します。
壊れた値に依存する後続式の二次エラーは適切に抑制されます。所有権の移動後の不正な再利用、不正な可変アクセス、および借用競合については、対象の所有変数ごとに最初の 1 件を報告したうえで後続の検査を継続します。
プロジェクト内に型エラーが存在している場合であっても、型が確定できた関数本体における移動後の再利用、可変アクセス、および借用競合のエラーは漏れなく報告されます（なお、借用参照の生存期間などの高度な所有権エラーは、型エラーが完全に解消された後のフェーズで報告されます。エラー修正後に新しい診断が検出される場合があり、初回の実行ですべてのエラーの網羅的検出が保証されるわけではありません）。
関数本体より前方のリージョン宣言、トレイト制約、およびコンピュテーション式展開に失敗した場合、資源上限違反の `E1017` が発生した場合、ならびに診断収集上限に達した場合は、その関数本体の解析を安全に打ち切ります。
エラーから回復した関数本体に対する型確定、制約検証、および網羅性の二次診断は抑止されます（前述のアクセスエラー以外の所有権エラーは、関数本体ごとに最初の 1 件の報告で打ち切られます）。
字句エラー（レキサーエラー）を含むファイルが存在する場合、構文解析フェーズへの進行は中止され、構文エラー（パーサーエラー）を含むプロジェクトは型検査フェーズへと進むことはありません。
構文エラーの回復は丸括弧の外側や行頭の宣言境界で行われ、破損した不正な抽象構文木（AST）が後続フェーズへ引き渡されることはありません。
名前空間やインポート関係など後続の検査を安全に継続できない致命的な段階に達した場合は、それまでに収集された診断を報告して直ちに処理を停止します。
コンパイラ警告は、デフォルトではコンパイルを中断させず、プロセスの終了コードにも影響を与えません。検査が正常にパスした場合に限り、`check`、`build`、`run` の各処理の実行前に、
ファイルごとにソース位置順で標準エラー出力へと出力されます（例: `Main.tz:5:7: warning[W1003]: ...`）。
`--deny-warnings` オプションを指定した場合、警告の発生のみであっても終了コード 1 となり、コード生成やプログラムの実行を未然に防止します（既存のビルド成果物は破壊されません）。
`--warn implicit-copy` オプション（`check`、`build`、`run`、`test` で有効）を指定すると、デフォルトでは非表示となっている `W1006` 警告が有効化され、ユーザーモジュール内で配列やリストの暗黙のディープコピーが発生している箇所が 1 件ずつ報告されます。
このオプションによって生成されるマシンコードに差異が生じることはなく、同一のソース位置が複数のジェネリック特殊化によってコピーされた場合であっても警告は 1 件のみに集約されます。
単一使用・最後の使用・非重複の match 束縛によって move する位置には、`W1006` も複製のインレイヒントも出ません。呼び出す関数値の持ち主を最初の引数の中で値として使う位置（`s.step (finish s)` の引数の `s`）は、後で使わなくても move しません。関数値を最初の引数へ適用するまで、持ち主が要るからです。2 つ目以降の引数の中では move します。
なお `--json` 指定時における警告の重要度は `warning` のまま維持され、ソースコードにエラーが存在する場合は警告は出力されません。
`tsuzuri check PATH --report parallel [--json]`（`--report` は `check` だけ。値は `parallel` と `specialization` で、ほかのサブコマンド・値なし・未知の値・2 回目と、同じ標準出力に証明の結果を書く `--contracts prove` との組み合わせは終了コード 2 の `E2000`）は、検査が通ったあと、警告を従来どおり標準エラーに出してから、並列化の報告を標準出力に出して終了コード 0 で終わります（検査の失敗と `--deny-warnings` で終了コード 1 になるときは報告を出しません。`--report` のない `check` の出力は変わりません）。報告の提案（`suggestion`）は、利用者のモジュールの関数の中の `Array.map`・`Array.mapr`・`Array.fold_monoid`・整数の `Array.sum` の完全な呼び出しで、名前がソースにそのまま書かれ、コールバックが純粋（`pure def` と同じ効果の規則。引数・結果・捕捉に関数値を持つもの、局所の関数値は純粋としない）、要素・結果の型が `Send`（`map` は要素が Copy）、ラムダが借用・`Atomic`・`Mutex` を捕捉せず、入力の長さが静的に 4,096 未満（配列リテラル・整数リテラルの長さの `new`）でないものを、`Parallel.map`・`Parallel.map_ref`・`Parallel.fold`・`Parallel.sum` に置き換える `maybe` の修正案です（`Array.map` は要素を参照で読むので、要素がヒープを持つときは `Parallel.map` の複製を避けて `Parallel.map_ref`。コールバックの引数が `ref` になるので、引数がもともと共有参照の名前のある関数のときだけで、ラムダは提案しない。プロジェクトに利用者のモジュール `Parallel` があれば、修正案は `std::Parallel.sum` のように修飾する）。浮動小数点の `Array.sum` は提案しません。呼び出し地点（`site`）は既存の `Parallel.init`・`map`・`map_ref`・`reduce`・`for_each_chunk`・`sum`・`fold` の呼び出しで、`parallel_safe` はそのコールバック（`for_each_chunk` の本体は自分のチャンクへの書き込みを除く。`sum`・`fold` は std の本体全体で、reducer と `Monoid.empty`・`Monoid.combine` を含む。関数値を返して段階的に適用されるコールバックは、後の段の本体を辿れないので純粋としない）が純粋と示せるかです。`false` の理由は閉じた文（`the callback reaches 'NAME' (effect: EFFECT)` など。効果の名前は D-53 か `dyn`・`unresolved`・`unknown_call`・`analysis_limit`）です。テキストは要約の行 `parallel report: N suggestions, M sites` と 1 件 1 行（提案は次の行に `  fix (maybe): replace 'A' with 'B'`）、`--json` は `tz-report-parallel/1` の JSON Lines（要約の行 `schema`・`suggestions`・`sites`・`truncated` と、`kind`・`call`・`replacement`・`parallel_safe`・`reason`・`path`・`span`・`fixes`）です。エントリは（パス・位置・種類）の順で決定的で、特殊化の複製は 1 件にまとめ、1,000 件を超えた分は `truncated` に数えます。
`tsuzuri check PATH --report specialization [--json]` は、検査が通ったあと既定のネイティブ構成（入口があれば実行ファイル、なければライブラリ）でコード生成を 1 回行い（IR は破棄）、コールバック特殊化の予算（関数本体ごと 256 件、プログラム全体 16,384 件）で打ち切られてクロージャ呼び出しへ戻った箇所を標準出力に報告します。テキストは要約行 `specialization report: W workers, R refused calls (limits: 256 per function, 16384 per program)` と、`(caller, callee, limit)` ごとに集約した行 `PATH:LINE:COLUMN: refused: C calls in CALLER to CALLEE keep closure calls (function|program limit)` です。`--json` は `tz-report-specialization/1` の JSON Lines（要約行 `schema`・`workers`・`refused`・`function_limit`・`program_limit` と、各エントリ `kind`・`function`・`callee`・`count`・`limit`・`path`・`span`）です。持ち上げたラムダ式やワーカー内の打ち切りは、`origin.parent` をたどってモジュール名が `$` で始まらない関数に帰属させます。行は（関数 ID・呼び先 ID・上限種別）の昇順で決定的です。
未使用のローカル変数は、識別子名を `_` または `_name` のようにアンダースコアで開始することで警告を抑制できます（所有権の move、借用、ガード条件、およびクロージャへのキャプチャも正当な使用としてカウントされます）。
標準ライブラリの内部変数およびコンパイラが自動生成した内部束縛に対する未使用警告は自動的に抑制されます。非公開宣言の到達性は、公開 API、エントリーポイント、型クラスインスタンス、およびアクティブパターンからの静的コールグラフに基づいて判定されます。
静的検証コマンド `tsuzuri check` は、エントリーポイントの有無、戻り値型、および LLVM のバックエンドコード生成を伴わずに、
プロジェクト全体の構文妥当性、静的型付け、公開 ABI の整合性、ならびにファイル単位のモジュール規則を高速に検証します。
エラーメッセージは単一の入力ファイル名に集約されることなく、実際に問題が発生しているモジュールの正確なファイルパスと行・列番号が報告されます。

```json
{"severity":"error","code":"E1003","message":"expected i64, found bool","path":"Main.tz","span":{"start":17,"end":25,"line":1,"column":18,"end_line":1,"end_column":26},"kind":"type_mismatch","expected":"i64","found":"bool"}
```

すべての診断は、5 つのキーの次に `kind`（原因を表す安定した識別子。`use_after_move`、`type_mismatch` など）を持ちます。直す手がかりのある診断は、その後ろに、値があるときだけ `related`（関連する位置の配列。要素は `role`・`message`・`path`・`span`）、`help`（1 行の直し方）、`expected`・`found`（型の不一致の期待と実際の型）、`scope`（見えるローカル変数の `name`・`type`）、`fixes`（修正案の配列。要素は `title`・`applicability`・`edits`）をこの順で足します（`candidates` のキーも同じ規則で予約されています）。
kind は 1 つのコードに属し、診断のコードと重要度は kind から決まります。kind は足すことはあっても、消したり、改名したり、別のコードへ移したりしません。
`tsuzuri explain <kind>` は原因と誤りの例・直した例を、`tsuzuri explain <コード>` はそのコードの kind の一覧と直し方を、`tsuzuri explain --catalog` は全 kind の一覧を出します（説明は英語。`--json` で 1 行の JSON。不明な対象は `E2000` で終了コード 2）。
よくある誤りの形（`pair.0`、`(5: i64)`、`=>` のアーム、`println!`、`Option`、`True` など 40 件）には、検査に失敗した利用者のソースに限り、コンパイラのヒントの表から `help` が付きます。位置の前後の字句で選んだヒントは発行箇所の一般的な `help` を置き換え、うち 7 件は字句を置き換える `likely` か `maybe` の修正案も持ちます（`certain` にはしません）。
テキスト出力は kind を表示しません。テキスト形式では、主の位置の引用に続けて、関連する位置ごとに `  note: <説明>`、`    --> パス:行:列` とその行の引用、次に `  help: <直し方>`、修正案ごとに `  fix (maybe): <題>` を出します（`applicability` は `certain`・`likely`・`maybe`）。
関連する位置を持つのは、ムーブ後の使用（ムーブした位置）、借用の競合（借用した位置と、その借用を生かしている後の使用）、`let` で宣言した変数への可変アクセス（宣言）、所有者より長く生存する（アウトライブする）借用（所有者の宣言と借用した位置）、型注釈・関数の結果の型・名前付き関数の引数の型が期待を決めた型の不一致（その宣言）、重複した定義（最初の定義）です。
std の総称関数の具体化の中で所有権検査が見つけたエラー（lending の反復子に `Iter.last` を使うなど）は、その関数を使う利用者の呼び出しの式の位置に出ます。パイプライン（`lend |> Iter.last`）で使うときは、パイプラインの式全体の位置です（std の関数どうしの呼び出しは 16 段までさかのぼって探されます）。std の中の位置は、元の関連する位置とともに `related` の `note`（`reported inside '<関数>', which this call uses as '<具体的なシグネチャ>'`）として残り、`help` は `the standard library function cannot be used with these types here; call it with other types or write the loop at this call` に置き換えられます。利用者の総称関数の具体化の中のエラーは位置が変わらず、その具体化を使う呼び出しが `related` の `via_call`（`used with these types by this call`）として 1 つ足されます。呼び出しが見つからないときは、どちらも変わりません。コード・kind・主のメッセージは変わりません（GA27）。
未知の値（`E1002`）は見えるローカル変数を、未知のフィールド（`E1007`）はレコードのフィールドを `help` に並べ、網羅していない `match ... with`（`E1021`）は、足りないアーム `| <パターン> -> unreachable ()` をすべて（8 個まで。どれもアームとして書ける形のとき）最後のアームの末尾に足す `maybe` の修正案を持ちます。
`tsuzuri fix PATH` は、診断の修正案（既定は `certain` だけ。`--applicability likely` で `likely` も）をラウンドごとに適用して再検査し、エラーが増える・エラーのないプロジェクトで警告が増える・エラーが収集の上限に達するなら何も書かずに `E2008` で止まります。書くのはプロジェクト自身のソースだけです。なお、`--json` 指定時に適用可能な修正案が 0 件（`summary.rounds == 0`）だった場合、終了コード `0` のまま標準出力の JSON サマリー（残存エラー数は `summary.remaining_errors`）のみを出力し、標準エラーへの重複診断出力を省略します（PX04）。修正案を持つのは、`W1001`（名前に `_` を付ける `certain`。レコードの省略記法 `{ x, y }` の `y` は `y: _y` に書き換える）、`W1005`（案内が同じシグネチャと `pure`／`const` の、型引数と名前付き region のない関数を名指しするときの置き換え。`likely`）、`E1021`（`maybe`）とヒントの 7 件（`likely`／`maybe`）です。
`tsuzuri lsp` は利用者のファイルにある関連する位置を `relatedInformation` に、kind を `data.kind` に、修正案を `data.fixes` に入れ、診断の範囲の hover に kind と `tsuzuri explain` の案内を足し、適用後の再解析でその診断のコードの件数が減り、どのコードのエラーも増えない修正案だけをクイックフィックスとして返します（ほかのエラーが残っていてもよく、検査が通ることまでは保証しません）。

診断スパンにおける `start` および `end` は、ソースファイルの先頭からの UTF-8 バイトオフセット値（`end` は排他的終端）を表します。
行番号および列番号は 1 始まりであり、列番号は Unicode スカラー文字数としてカウントされます（タブ文字も 1 文字として計上されます）。
`--json` オプション指定時の診断出力先は標準エラー出力（stderr）であり、**1 行あたり 1 つの独立した JSON オブジェクト（JSON Lines 形式）** で出力されます（巨大な単一 JSON 配列ではありません）。
人間可読な通常テキスト出力では、各診断メッセージの間が空行で区切られて視認性高く整形されます。画面への詳細表示は最初の 50 件までに制限されますが、内部的なエラー収集は重複しない 1000 件まで継続されます。
エラー総数が 1000 件未満であれば、残りの件数が `error: 12 more errors not shown` のように正確な件数として通知され、
内部収集上限に達した場合は `error: at least 950 more errors not shown` のように下限件数が示されます。
警告メッセージに対しても同一の上限ルールが適用され、省略通知は `warning: 12 more warnings not shown` の形式となります。
JSON 出力における省略通知は、エラーコードを持たない `{"severity":"note","message":"12 more errors not shown"}` として出力されます。
コンパイルエラーが検出された場合、`build` や `run` は LLVM のコード生成、リンク、およびバイナリ実行のステップへは進行せず、既存の出力バイナリを汚染することもありません。
CLI 引数の不備、入力ファイルの読み込み失敗、外部リンカー等のツールエラー、および実行時エラーは、従来どおり単一の診断メッセージとして報告されます。
ソースコードの警告は `"severity":"warning"` の同一フォーマットの JSON オブジェクト、
コンパイラツールの警告は `W2001` コードを持つ JSON オブジェクト、`tsuzuri bindgen` が省いた C／Win32／Objective-C 宣言は `W2002` の警告として出力されます。
なお、ビルド中に作成された一時ディレクトリを OS が削除できなかった場合などの最終クリーンアップ警告は、通常のプレーンテキストとして出力されます。

| エラー・警告コード | 分類および対象領域 |
|---|---|
| `E0001` / `E0002` / `E0003` | 字句解析エラー／構文エラー・AST 深度制限超過・不正なビルダーの別名宣言（`@alias`）・`Tsuzuri.toml` の未知キーや構文違反、`[sources]` のディレクトリの書き方の誤り（`invalid_sources_entry`）・重複（`duplicate_sources_entry`）・入れ子（`nested_sources_directory`）、`@cfg` の未知のキーと書き方の誤り（`cfg_attribute_syntax`）・未知の値（`unknown_cfg_target_value`）・付けられない位置の `@cfg`（`misplaced_cfg_attribute`）／ソースファイルサイズ制限超過 |
| `E0004` | 非正準表記の拒否（記号による借用・参照外し `&x`・`&mut x`・`*r`、参照型 `&T`、バックスラッシュなしの旧ラムダ `x -> e`）。kind は `*_rejected` で、修正案はない |
| `E1001`–`E1010` | 識別子名（複数のビルダーが宣言する別名の曖昧さを含む。パッケージ範囲外の `E1002`・`E1004` は範囲外の名前を候補・修正案から除き、`[dependencies]` への追加を案内する help を付ける、E36）、型シグネチャ、演算子、引数構成、レコードフィールド、公開 ABI、リテラル、インラインレイアウト |
| `E1011` | 無効または重複したモジュール名、予約モジュール名・予約名前空間 `std` の不正使用、不正な標準ライブラリパス、区別できない 2 つのパッケージ（`ambiguous_package_root`）、1 つのパッケージの直接依存の名前空間の重複（`duplicate_dependency_namespace`）、`[sources]` に書いたディレクトリがない・ディレクトリでない（`invalid_source_path`）・シンボリックリンクである（`symlink_not_followed`）・ディスク上の名前と大文字小文字が違う（`source_filename_case_mismatch`） |
| `E1012` | 所有権 move 後の不正な再利用、不正な代入先（Drop 型からのフィールド・共用体ペイロードの部分 move および更新、`Owned.function` 本体でのキャプチャ値の不正 move を含む） |
| `E1013` | 所有者の生存期間を超越した借用、サポートされていないライフタイム表現、tzroutine の境界を跨ぐ不正な借用（`Owned.function` によるラムダ内での参照キャプチャを含む。`values that move to another tzroutine or thread must be owned; ... contains a reference`）、`Owned.function` に渡した、借用を持つ関数値（`an owned function captures only owned values; this function value holds a borrow`。関数の引数の関数値を含む）、インラインのラムダ式が捕捉した、借用を持つ関数値（`... a captured value holds a borrow`）と、関数値として使った `Owned.function`（`must_apply_directly`）、tzroutine へ持ち込む `Rc`／`Rc.Weak`（`values that move to another tzroutine or thread must be Send; ... holds an Rc or Rc.Weak, ...`）、`Sync` でない値の `Arc`、`Routine.scope` で共有する `Sync` でない値（`tzroutines and threads can share only Sync values; ... is not Sync ...`）、`Mutex.with_lock` の結果に含まれる借用、`DataChannel.send` の要素が持つ借用（`a channel item cannot hold a borrow`）、`Send` でない型で使われた、`DataChannel.bounded`・`Mutex.create` などをラップするジェネリック関数、匿名共用体の借用を含む要素（`anonymous_union_borrowed_member`） |
| `E1014` | 借用の競合（共有借用中の排他アクセス）、不変な値に対する不正な可変アクセス |
| `E1015` | 曖昧な型変数、無限型の検出、不適切な多相性、型検査時点で参照型か未確定な `ref` オペランド |
| `E1016` | 型クラスまたはインスタンスの不正宣言や重複定義（`Drop` インスタンスおよび `Drop.drop` への直接参照、依存パッケージや `--emit tzlib`・`publish`・`.tzlib` の `check`・`audit` の対象パッケージが型クラスも型も宣言していないインスタンス `orphan_instance` を含む） |
| `E1017` | 多相型、型エイリアス、トレイト制約、特殊化、パターン展開、網羅性検査、反復解析（ループの所有権検査の反復が 129 回を超えたとき、または収束していない反復の借用の数が増え続けたとき: 5 回続けて増え方が速くなったとき、24 回続けて（1 回の反復が 200 個を超える借用を作るループでは 12 回続けて）前の反復が増えた数以上に増えたとき、8 回続けて反復の後の状態が持つ借用の増え方が速くなった後で、前の反復が増えた数以上に増えたとき。`loop_ownership_limit`）、GPU カーネルの抽出と WGSL 文の入れ子のコンパイラ資源上限超過、平坦化した後に 32 個を超える匿名共用体の要素（`anonymous_union_member_limit`）、`.tzlib` の上限の超過（`tzlib_too_large`。ファイル全体 64 MiB、ソース 4,096 件・各 4 MiB、`Tsuzuri.toml` 1 MiB、パス 1,024 バイト・16 要素）、`@cfg` の条件の入れ子の深さ 16 と、1 つの `all`・`any` の要素数 64 の超過（`cfg_predicate_limit`） |
| `E1018` | ソースファイル種別の規則違反（`.tc` 以外の `@alias` を含む）、未知のビルダー、必要なビルダー操作の未定義、標準ライブラリからの不正な `export` |
| `E1019` | 再帰関数に必要な `rec` 修飾子の欠落、宣言と実装の再帰契約の不一致、先行関数を持たない単独の `and` |
| `E1020` | 不正なパターン構文、OR パターン間での束縛変数の不一致、未対応のアクティブパターン形式、共用体バリアントのペイロード不整合 |
| `E1021` | 明示的な `match` 式、関数ガード、不変 `let` のパターン分解、ラムダ引数、`for...in`、および計算式束縛におけるパターンの網羅性不足（不足している具体的なケース例を提示） |
| `E1022` | 他モジュールの private 識別子の不正参照、public 宣言のシグネチャでの private 型の使用（リーク）、不正な `private` 修飾、オペークな標準ライブラリレコード（`HashMap`、`Random.Pcg`、`Random.Pcg64`、`Random.SeedSequence`、`File.Handle`、`BigInt`、`Arena`、`Arena.Handle`、`BumpArena`、`Net.Address`、`Atomic`、`Mutex` 等）の不正な直接構築・フィールドアクセス、内部 `Os.__*`・`Net.__*`・`Arena.__next_id`・`BumpArena.__*`・`Array.__blit`・`Array.__fill`・`Array.__copy_within` プリミティブの不正参照 |
| `E1023` | ループ外での脱出、関数・tzroutine の本体・ビルダー境界を越える不正な `break`／`continue`、`finally` 節を持つ `try` 式から抜け出す不正なジャンプ |
| `E1024` | 型宣言における型パラメータ・長さパラメーター（`const N: i64`）の重複・未使用・未宣言、union／case／型エイリアスの大文字始まり規則違反、同一 union 内でのバリアント名重複、型エイリアスの循環参照・型引数の個数不一致 |
| `E1027` | 条件付きインスタンス、スーパークラス、デフォルトメソッドにおけるトレイト制約の不整合 |
| `E1028` | `dyn` 型にできない型クラス（メソッドがない、第 1 引数以外にクラスの型が現れる、高階型クラス、マーカー指定のない `Copy`／`Send` スーパークラスなど。理由をメッセージに示す） |
| `E1029` | `pure def` のシグネチャ・到達する処理・`own` のプレーンデータ規則に対する違反 |
| `E1030` | 型付きホール `?`・`?名前`（kind `typed_hole`）。ホールごとに 1 件で、期待される型（`expected`。決まらなければ `_`）・見える局所（`scope`）・候補（`candidates`。1 関数の先頭 16 個のホールだけ）を持ち、期待される型の局所が 1 つなら `maybe` の修正案を持つ。ホールは誤りとして回復し、連鎖する誤りを出さず、コードを生成しない |
| `E1031` | 効果の属性（`@no_alloc`・`@no_copy`・`@no_trap`・`@terminates`）の表明を推論した効果が破る |
| `E1032` | 効果属性の配置位置の誤り（`def` 以外・重複・`extern`・式の位置） |
| `E1033` | 契約の行（`@requires`・`@ensures`・`@old`）の配置位置・型・純粋性・結果のラムダ・参照の結果の誤り、`const def` の契約 |
| `E1034` | `tsuzuri prove`・`--contracts prove` の反例・非対応・時間切れ・ソルバーの失敗・ソルバーがない |
| `E1036` | マニフェストの権限の宣言が許さない権限の使用 |
| `E1037` | `@trusted` の配置位置と性質の誤り |
| `E1038` | `Domain.run` の使い方の誤り（直接呼んでいない・引数がラムダでも `pure def` の名前でもない・プレーンデータでない捕捉・純粋でない本体・プレーンデータでない結果・領域を持てないビルド） |
| `E1039` | 浮動小数点の数を含む型への `Monoid` の制約（`Parallel.fold` が `Array.fold_monoid` と違いうる） |
| `E1040` | 消えた・改名された名前。書いたモジュールが std のモジュールに解決するとき（モジュールのなくなった `Task`・`Async` は、どのモジュールにも解決しないとき）だけで、`std::` を付けても同じ（メッセージと修正案も `std::` を保つ）。同じ名前のモジュールが見えるファイルでは、そのモジュールにない名前は、ほかのモジュールと同じ `E1002`・`E1004`（E18）。置き換えの名前（`DataChannel`・`Routine`）がプロジェクトのモジュール、同じ名前のローカルの束縛や自モジュールの共用体を指すか `using` で曖昧になるところでは、修正案が `std::` を付ける（どの書き方も std のモジュールを指さないときは修正案を出さない。`DataChannel` の端に使った `Channel.send`・`Channel.recv` の書き換えも同じ。E19）。確かな改名は今の名前で検査を続けるので、型の検査とムーブの検査のエラー（たとえば `E1015`、ムーブ後の使用の `E1012`）は一緒に出る（E18 D1）。借用と寿命の検査のエラー（`E1013` など）は型の検査のエラーがなくなってから出るので、改名がそれを見えるようにするときは `tsuzuri fix` が `E2008` で止まる。`renamed_to_data_channel`: 旧 `Channel.bounded` などは `DataChannel` の名前（確かな修正案を持つ）。`renamed_io_function`: `IO` の以前の関数名 18 個（E17 の `IO.readln`・`IO.write`・`IO.writeln`・`IO.write_err`・`IO.write_errln` と `try_` 版、および E17 以前の `IO.read_line`・`IO.write_line`・`IO.write_error`・`IO.write_error_line` と `try_` 版）は、それぞれ `IO.gets`・`IO.print`・`IO.puts`・`IO.eprint`・`IO.eputs` と `try_` 版の名前（E17・KS06。確かな修正案は関数名だけを書き換え、`std::IO.` の修飾と空白を保つ。プログラムの名前空間のモジュール `IO` は対象外で、そこにない関数は `E1002`）。`renamed_std_function`: 標準ライブラリの簡潔な関数名への改名（KS03〜KS05 / D-70: OS・パス・環境・時刻・文字・`Maybe`/`Result`・文字列・バイト列・I/O バッファ・`Json`・コレクション・同期プリミティブ・`Fft`・`MatrixView`・`Tensor`・`TensorCodec`・`TensorIO`・`ObjC`）。確かな修正案は関数名だけを書き換え、`std::` 修飾と空白を保つ（利用者定義の同名モジュールでは `E1002` のまま）。`renamed_builtin`: 無修飾組み込み関数 4 つ（`clone_string`・`to_string`・`to_int`・`to_float`）の簡潔な C 風の名前（`strdup`・`str`・`int`・`flt`）への改名（KS06 / D-70。局所束縛やモジュール内 `def` が解決しなかったときだけ `E1040` を出す。新しい名前が同じ位置の局所束縛または定数の型引数で隠されているときは修正案を出さず、先にそちらの改名を案内する）。`removed_task_expression`: `task { … }`（`@alias task` の利用者のビルダーがないとき）。`removed_task_type`: 型 `Task<T>`。`removed_task_api`: `Task.run`・`Task.parallel`・`Task.parallel_results`・`Task.scope`（`Task.scope` だけが `Routine.scope` への確かな修正案を持つ）。`removed_async`: `Async { … }`・`async { … }`（`@alias async` の利用者のビルダーがないとき）・型 `Async<T>`・`Async.Operation`・`Async.run` などの関数（TZ13）。`removed_net_async`: `Net.connect_async` などの 12 関数（TZ13）。どれも利用者の定義に解決しないときだけ（[並列実行](#並列実行)、[非同期計算（Async）](#非同期計算async)） |
| `E1041` | [匿名共用体](#匿名共用体)の誤り。型変数の要素（`anonymous_union_type_variable`）、型引数によっては同じ型になる要素と、関数型が純粋かどうかだけが違う要素（`anonymous_union_indistinct_members`）、重なる要素（`anonymous_union_duplicate_member`）、2 つ以上の要素になりうるリテラル（`anonymous_union_ambiguous_literal`）と値（配列のリテラルを含む値を含む。`anonymous_union_ambiguous_member`）、匿名共用体を head とする `instance`（`anonymous_union_instance`）、型テスト `:?` の対象の型が決まらない（`type_test_unknown_scrutinee`）・匿名共用体でない（`type_test_not_anonymous_union`）、`:?` の型（匿名共用体ならその各要素）が要素でない（`type_test_not_member`）、借用した値またはガードのあるアームで、Copy でない要素を持つ匿名共用体へ `as` で絞る（`type_test_narrow_borrowed`）。kind `type_test_union` は出さなくなりました（`:?` の型に匿名共用体を書けます） |
| `E1042` | 結果が基底データを借用する `Index` の添字に `ref` が付いていない（`index_view_requires_ref`）、または読み取り専用のビューを返す `Index` に `ref mut` を付けた（`index_view_not_writable`） |
| `E1043` | `Index`・`IndexMut` などのインスタンス解決で、型引数とリテラルの制約を満たす候補が 2 つ以上残り一意に決まらない（`ambiguous_instance_candidates`） |
| `E1025` | 自動導出（deriving）がサポートされていない型クラスまたは要素型、停止しない再帰的 `Default` 定義。要素が読む JSON の種類が重なる[匿名共用体](#匿名共用体)の `Decode`（`anonymous_union_decode_overlap`） |
| `E1026` | コンパイル時定数評価（`const` の初期化式と `const def` の本体）におけるトラップ発生、循環参照、計算ステップ上限超過、未対応の定数式、`const def` のシグネチャ・本体の規則違反、静的データの合計が 4 MiB を超える定数 |
| `W1001` | 未使用のローカル変数、引数、またはパターン束縛変数（警告） |
| `W1002` | 公開 API から到達しないデッドコード（private な関数、レコード、union、型エイリアス）（警告） |
| `W1003` | 前方のマッチ節によって完全に覆い隠された到達不能なマッチ節（警告） |
| `W1004` | 同一字句スコープ内での変数シャドーイング（コンパイラ内部オプション時のみ有効、デフォルト無効） |
| `W1005` | 別のパッケージまたは標準ライブラリが `@deprecated` にした `def`・`record`・`union` の使用（警告。デフォルトで有効。同じパッケージの中の使用には出ない） |
| `W1006` | コレクションサイズに比例した暗黙のディープコピーの発生（`--warn implicit-copy` 指定時のみ報告される警告） |
| `W1007` | 予約済み診断コード（正準形への書き換え警告の互換維持用。現行仕様では発行されない） |
| `W1008` | 効果の属性が検査されない（インスタンスのないジェネリック関数）か、`const def` の実行時の本体だけを検査する |
| `W1009` | 契約の行が何も確かめない（常に真・使わない結果の名前）か、`--contracts test` で性質テストを作れない |
| `W1010` | `@trusted` のない `extern` の関数・`extern class`・`extern category`・`extern protocol` の使用（`--warn untrusted-extern` 指定時と `tsuzuri audit` だけ）。`tsuzuri audit` では、`[sources]` がほかのターゲットに割り当てたディレクトリの `@trusted` のない `extern` の宣言と、`@cfg` がほかのターゲットだけに残す `@trusted` のない `extern` の宣言も対象 |
| `W1011` | ルートのパッケージの利用者コード（`test`・`bench` の本体を除く）における標準ライブラリの `Maybe.get`・`Result.get`・`Result.err` の使用（`--warn unwrap` 指定時のみ） |
| `W1012` | 予約済み診断コード（反駁可能パターンの互換維持用。現行仕様では `E1021` エラー） |
| `W1013` | 予約済み診断コード（ベア `..` スライスの互換維持用。現行仕様では終端を含む閉区間として正準形であり発行されない） |
| `W1014` | スライスの境界・`^` のオフセット（`negative_literal_range_bound`）、または組み込みの 6 型の添字（`negative_literal_index`）に書かれた値が 0 でない負の整数リテラル（既定で有効） |
| `W2001` | キャッシュや知識グラフを使えなかったとき、または `build`・`run`・`test` でコールバック特殊化の予算が要求を打ち切ったときのツール警告（ソースの警告ではない。終了コードと `--deny-warnings` は不変。`--json` のときは、このコードの `tool_notice` JSON オブジェクトになる） |
| `W2002` | `tsuzuri bindgen` が変換できずに省いた C／Win32／Objective-C 宣言（警告。理由をメッセージに示し、出力にも `// skipped` 行を残す） |
| `E2000` | CLI コマンドライン引数・オプション・拡張子の不備（`tsuzuri find` の引数・読めない問い合わせの型 `find_bad_arguments` と、どのモジュールにも当たらない `--module` の `find_unknown_module` を含む）、デフォルト wasm32 出力モードにおいて OS API（`File`、`Dir`、`Env`、`Time`、`Random`、`Process`）や `Net` のソケットに到達するコードのビルド拒否、`--freestanding` での `Mutex` と `DataChannel` |
| `E2001` / `E2002` | I/O エラー／LLVM ツールチェーン実行失敗、Windows の target でランタイムを埋め込む COFF の `--emit object` の `E2002` エラー（`E2001` は `TSUZURI_RUNNER` を起動できない場合も） |
| `E2003` / `E2004` / `E2005` | 出力ファイル保護エラー／エントリーポイント要件不一致（`Main.tz` の `main` シグネチャ違反等）／プログラム実行時の異常終了（`def main` または `IO<i32>` のエントリーポイントが非ゼロのステータスで終了した場合の `E2005` を含む） |
| `E2006` | 言語内テストケースの実行失敗（アサーション不一致等） |
| `E2007` | 依存の取得・検証の失敗（`Tsuzuri.lock` の欠落・古い項目・形式違反、ストアにない依存、内容のハッシュの不一致、`git` の欠落・失敗、取得したリポジトリの危険なエントリ、registry の index にない版や index と食い違うパッケージ、`publish` の commit とディレクトリの不一致、`.tzlib` の形式の誤り `tzlib_invalid` とハッシュの不一致 `tzlib_checksum_mismatch`、URL の `.tzlib` を取得できない `tzlib_download_failed`、`publish --tzlib` のファイルとディレクトリの不一致） |
| `E2008` | `tsuzuri fix` の中止（修正案を適用すると診断が増える、実行中にファイルが変わった、置き換えの失敗） |
| `E2010` | `tsuzuri mcp` の致命的な誤り（ルートがディレクトリでない `mcp_root_unusable`、入出力の失敗 `mcp_io_failed`、作業のスレッドを作れない `mcp_worker_failed`）。終了コード 1 |
| `E2009` | 知識グラフ（`tsuzuri kg`）の欠落・古い・壊れた・格納先が知識グラフでない・型検査の通らないプロジェクトのもの（kind は `kg_missing`・`kg_stale`・`kg_broken`・`kg_not_ours`・`kg_incomplete`）。`check`・`build`・`run`・`test` が自動で書くときの失敗は `W2001` の警告 1 行で、終了コードは変わらない |
| `E2011` | `tsuzuri test --doc` の doc の例の記法の誤り（`doc_example_invalid`。未知・重複・併用した属性、`fails=` の値、`run=` の符号化、インデント・閉じのない・空のフェンス） |

### コードごとの kind 一覧

<!-- generated:diagnostic-kinds -->
| コード | kind |
| --- | --- |
| `E0001` | `bigint_suffix_with_fraction`, `byte_literal_not_ascii`, `byte_suffix_on_interpolated_string`, `byte_suffix_on_unsupported_literal`, `char_literal_not_one_unit`, `comment_in_interpolation_hole`, `expected_digit`, `float_suffix_on_hex_or_binary_literal`, `format_field_out_of_range`, `format_precision_on_integer`, `format_type_needs_precision`, `interpolation_hole_spans_lines`, `invalid_format_spec`, `invalid_numeric_literal`, `invalid_string_escape`, `invalid_type_variable_start`, `invalid_unicode_scalar_escape`, `numeric_separator_misplaced`, `raw_newline_in_string`, `single_closing_brace_in_interpolation`, `unexpected_character`, `unterminated_block_comment`, `unterminated_interpolation_hole`, `unterminated_string_literal`, `utf8char_not_one_scalar` |
| `E0002` | `alias_name_on_same_line`, `angle_bracket_spacing`, `anonymous_union_double_bar`, `builder_alias_is_contextual_keyword`, `builder_alias_name_case`, `c_layout_argument`, `c_layout_repeated`, `cfg_attribute_syntax`, `checked_let_rec`, `class_needs_one_type_parameter`, `computation_match_without_arms`, `computation_nesting_too_deep`, `const_export_order`, `constraint_line_indentation`, `count_attribute_syntax`, `cpu_attribute_on_const_def`, `data_symbol_module_name`, `data_symbol_needs_link_name`, `definition_without_signature`, `do_bang_outside_task`, `duplicate_builder_alias`, `duplicate_capability`, `duplicate_cpu_target`, `duplicate_json_attribute`, `duplicate_manifest_key`, `duplicate_sources_entry`, `dyn_with_type_arguments`, `empty_interpolation_hole`, `empty_region_list`, `expected_binding_end`, `expected_body_expression`, `expected_builder_alias`, `expected_computation_body`, `expected_cpu_target`, `expected_dyn_class`, `expected_expression`, `expected_expression_after_attribute`, `expected_identifier`, `expected_interpolation_close`, `expected_kind`, `expected_line_break`, `expected_link_name_string`, `expected_pattern`, `expected_single_type_argument`, `expected_token`, `expected_type_close`, `expected_union_case_name`, `expected_where_bindings`, `export_on_implementation`, `expression_nesting_too_deep`, `extern_category_syntax`, `extern_class_member_syntax`, `extern_class_syntax`, `extern_interface_syntax`, `extern_interface_with_link_name`, `extern_protocol_syntax`, `extern_type_modifier_conflict`, `extern_type_with_body`, `extern_type_with_link_name`, `extern_view_link_name`, `for_loop_needs_identifier`, `from_end_in_expression`, `from_end_outside_index`, `from_end_step`, `header_path_on_same_line`, `header_path_spacing`, `integer_literal_too_large`, `invalid_capabilities`, `invalid_dependency_form`, `invalid_dependency_native_flag`, `invalid_dependency_path`, `invalid_dependency_trusted_flag`, `invalid_fixed_array_length`, `invalid_git_dependency`, `invalid_interface_iid`, `invalid_json_attribute`, `invalid_link_name_text`, `invalid_macos_setting`, `invalid_native_framework_name`, `invalid_native_library_name`, `invalid_native_path`, `invalid_native_rpath`, `invalid_native_section`, `invalid_newtype_declaration`, `invalid_package_field`, `invalid_registry_dependency`, `invalid_registry_setting`, `invalid_sources_entry`, `invalid_tzlib_dependency`, `invalid_wasm_size`, `invalid_windows_setting`, `lambda_without_parameters`, `last_error_arguments`, `length_parameter_type`, `let_function_needs_lambda`, `let_rec_needs_lambda`, `link_attribute_syntax`, `list_type_with_length`, `malformed_constraint_line`, `malformed_multi_case_active_pattern`, `malformed_new_collection`, `manifest_section_order`, `manifest_syntax_error`, `match_without_arms`, `misplaced_c_layout_attribute`, `misplaced_cfg_attribute`, `misplaced_checked_attribute`, `misplaced_const_modifier`, `misplaced_count_attribute`, `misplaced_cpu_attribute`, `misplaced_doc_comment`, `misplaced_json_attribute`, `misplaced_last_error_attribute`, `misplaced_link_attribute`, `misplaced_namespace_declaration`, `misplaced_optional`, `misplaced_override`, `misplaced_region_list`, `misplaced_returns_retained_attribute`, `misplaced_using_declaration`, `misplaced_weak_attribute`, `missing_capabilities_allow`, `missing_package_field`, `missing_registry_index`, `module_declaration_unsupported`, `mut_as_expression`, `mutable_let_rec`, `mutable_use_binding`, `negative_pattern_needs_number`, `nested_sources_directory`, `objc_export_member_without_impl`, `objc_self_position`, `pattern_nesting_too_deep`, `prefix_keyword_operand`, `range_form_needs_edition_2028`, `range_takes_one_step`, `recursive_let_bang`, `recursive_where_binding`, `return_not_last_in_computation`, `return_outside_task_end`, `returns_retained_conflict`, `select_arm_expected`, `select_default_repeated`, `signature_uses_def`, `signature_uses_double_colon`, `signature_without_definition`, `slice_must_be_borrowed`, `slice_range_needs_end`, `slice_step_down_excludes_end`, `slice_without_bounds`, `start_open_range_needs_start`, `start_open_range_with_step`, `stray_and_member`, `syntax_nesting_too_deep`, `too_many_active_pattern_cases`, `too_many_anonymous_union_members`, `too_many_dyn_classes`, `too_many_extern_link_names`, `too_many_function_parameters`, `too_many_interpolation_holes`, `too_many_lambda_parameters`, `too_many_tuple_elements`, `too_many_type_arguments`, `type_parameters_need_angle_brackets`, `typed_and_needs_body`, `unknown_capability`, `unknown_cfg_target_value`, `unknown_cpu_target`, `unknown_manifest_key`, `unsupported_edition`, `use_bang_in_and_group`, `use_bang_outside_computation`, `weak_attribute_syntax`, `where_binding_indentation` |
| `E0003` | `source_too_large` |
| `E0004` | `bare_range_in_for_rejected`, `legacy_lambda_rejected`, `short_literal_suffix_rejected`, `symbolic_borrow_rejected`, `symbolic_deref_rejected`, `symbolic_reference_type_rejected` |
| `E1001` | `duplicate_and_binding`, `duplicate_derived_class`, `duplicate_export_name`, `duplicate_extern_declaration`, `duplicate_function_definition`, `duplicate_function_signature`, `duplicate_interface_method`, `duplicate_name`, `duplicate_objc_member`, `duplicate_objc_runtime_name`, `duplicate_objc_selector`, `interface_member_reserved`, `objc_member_reserved` |
| `E1002` | `class_has_no_method`, `objc_super_unknown_member`, `unknown_function`, `unknown_length_constant`, `unknown_module_member`, `unknown_union_case`, `unknown_value` |
| `E1003` | `active_recognizer_result`, `anonymous_union_not_member`, `anonymous_union_not_subset`, `fixed_array_literal_length`, `fixed_point_literal_inexact`, `fixed_point_literal_out_of_range`, `fixed_point_scale_out_of_range`, `format_spec_type_mismatch`, `format_spec_type_unknown`, `index_component_type`, `index_not_integer`, `index_ref_on_value`, `interface_base_not_interface`, `objc_block_function_type`, `objc_class_base_not_class`, `objc_impl_type`, `objc_literal_type`, `objc_not_conforming`, `objc_not_superclass`, `objc_override_mismatch`, `objc_protocol_member_mismatch`, `objc_protocol_not_protocol`, `rational_literal_out_of_range`, `refinement_postcondition_unproven`, `refinement_precondition_unproven`, `refinement_unproven`, `type_mismatch` |
| `E1004` | `ambiguous_builder_alias`, `ambiguous_name`, `ambiguous_pattern_name`, `dyn_needs_type_class`, `empty_list_needs_annotation`, `expected_length`, `fixed_point_scale_arity`, `length_used_as_type`, `not_a_record_type`, `repeated_module_name`, `std_item_missing`, `type_argument_count`, `type_used_as_length`, `unknown_type_name` |
| `E1005` | `array_slice_with_step`, `atomic_element_type`, `builtin_index_one_component`, `call_non_function`, `capture_exclusive_in_reusable_function`, `capture_rc_in_function_value`, `capture_sync_primitive_in_function_value`, `capture_unsendable_in_function_value`, `collection_element_exclusive_borrow`, `com_target_not_interface`, `compound_assign_unsupported_target`, `cpu_function_wide_vector_boundary`, `dependent_refinement_partial_application`, `deref_non_reference`, `exclusive_slice_whole_array_parameter`, `fixed_array_init_annotation`, `fixed_slice_source`, `for_over_fixed_array`, `for_source_not_iterable`, `from_end_needs_length`, `function_constraint_unresolvable`, `function_constraint_unsatisfied`, `index_non_indexable`, `invalid_length_constant`, `misplaced_mut_convention`, `misplaced_own_convention`, `mut_parameter_needs_edition_2027`, `new_on_fixed_array`, `no_instance`, `no_instance_for_operator`, `no_wider_integer`, `objc_block_not_function`, `objc_literal_argument`, `objc_state_target_not_export_class`, `objc_target_not_class`, `pipe_topic_outside_pipeline`, `postfix_at_place_order`, `range_as_value`, `rec_function_captures_generic`, `record_update_non_record`, `shared_container_exclusive_borrow`, `simd_lane_count_mismatch`, `simd_operation_vector_type`, `slice_non_array`, `slice_of_fixed_array`, `std_representation_mismatch`, `unsized_slice_type_position`, `use_requires_drop`, `zstring_literal_argument`, `zstring_literal_interior_nul`, `zutf8string_literal_argument`, `zutf8string_literal_interior_nul` |
| `E1006` | `active_pattern_argument_count`, `active_recognizer_parameters`, `definition_parameter_count_mismatch`, `instance_method_parameter_count`, `owned_function_parameter_count`, `too_many_arguments_applied` |
| `E1007` | `field_access_non_record`, `missing_record_fields`, `record_has_no_field`, `unknown_field` |
| `E1008` | `abi_apple_only`, `abi_native_only`, `abi_nullable_payload`, `abi_record_by_value_target`, `c_layout_bool_field`, `c_layout_drop`, `c_layout_empty`, `c_layout_field_type`, `c_layout_generic`, `c_layout_in_plain_record`, `c_layout_input_only`, `c_layout_nested_record`, `c_layout_owned_handle_field`, `com_builtin_not_called`, `com_clsid_not_constant`, `com_duplicate_interface`, `com_iid_mismatch`, `com_interface_base_cycle`, `com_interface_field`, `com_interface_in_export`, `com_interface_position`, `com_interface_result`, `com_invalid_clsid`, `com_method_not_called`, `com_owned_interface_argument`, `com_record_result`, `com_redundant_interface`, `conflicting_extern_declaration`, `count_not_buffer`, `count_position_out_of_range`, `count_repeated`, `data_symbol_signature`, `data_symbol_target`, `export_active_recognizer`, `export_on_extern_declaration`, `extern_callback_argument`, `extern_callback_call_form`, `extern_declaration_constraints`, `extern_view_call_form`, `extern_view_record`, `extern_view_signature`, `fnptr_argument`, `fnptr_call_form`, `fnptr_from_host`, `fnptr_signature`, `invalid_extern_symbol`, `invalid_objc_class_name`, `invalid_wasm_import_module`, `last_error_helper_conflict`, `last_error_repeated`, `last_error_result_shape`, `link_invalid_name`, `link_needs_symbol`, `link_repeated`, `objc_block_not_called`, `objc_block_type`, `objc_builtin_not_called`, `objc_class_base_cycle`, `objc_class_main_base`, `objc_class_sync_base`, `objc_export_class_method_unsupported`, `objc_export_family_unsupported`, `objc_inout_object`, `objc_invalid_selector`, `objc_member_type`, `objc_method_not_called`, `objc_missing_override`, `objc_object_position`, `objc_optional_member_called`, `objc_override_without_base`, `objc_owned_object_argument`, `objc_protocol_base_cycle`, `objc_protocol_member_missing`, `objc_returns_retained_not_object`, `objc_selector_arity`, `objc_selector_not_constant`, `objc_super_outside_export_class`, `objc_variadic_method`, `refined_type_in_ffi`, `reserved_extern_symbol`, `unsupported_export_signature`, `unsupported_extern_signature`, `weak_data_symbol_result`, `weak_needs_symbol` |
| `E1009` | `decimal_literal_out_of_range`, `float_literal_inexact`, `float_literal_out_of_range`, `float_literal_type`, `integer_literal_out_of_range`, `integer_literal_type`, `invalid_bigint_digit`, `invalid_float_literal` |
| `E1010` | `fixed_array_too_long`, `infinite_recursive_layout`, `layout_nesting_limit`, `recursive_union_without_base_case`, `value_layout_too_large` |
| `E1011` | `ambiguous_package_root`, `conflicting_dependency_source`, `cyclic_package_dependency`, `dependency_kind_not_allowed`, `dependency_name_mismatch`, `dependency_path_not_relative`, `duplicate_dependency`, `duplicate_dependency_namespace`, `duplicate_module`, `incompatible_dependency_versions`, `invalid_module_filename`, `invalid_module_name`, `invalid_package_name`, `invalid_package_namespace`, `invalid_publish_version`, `invalid_source_path`, `invalid_std_path`, `invalid_using_declaration`, `manifest_not_regular_file`, `module_namespace_collision`, `module_source_not_regular_file`, `publish_non_registry_dependency`, `reserved_package_namespace`, `reserved_std_namespace`, `source_filename_case_mismatch`, `source_outside_package_root`, `source_without_filename`, `symlink_not_followed` |
| `E1012` | `assign_to_immutable_place`, `drop_pass_exclusive_value`, `drop_replace_whole_value`, `move_out_of_collection_element`, `move_out_of_drop_type`, `move_out_of_owned_function`, `move_out_of_rec_function`, `move_out_of_reference_binding`, `update_drop_type_value`, `use_after_move` |
| `E1013` | `anchor_result_retains_borrow`, `anchor_value_retains_borrow`, `anonymous_union_borrowed_member`, `assignment_extends_borrow`, `borrow_across_async_boundary`, `borrow_field_without_region`, `borrow_of_temporary`, `borrow_outlives_binding`, `borrow_outlives_block`, `borrowed_union_payload`, `callback_contract_unsatisfied`, `channel_item_holds_borrow`, `const_temporary_borrow_escapes`, `dyn_holds_borrow_without_region`, `dyn_holds_exclusive_borrow`, `exclusive_borrow_behind_region`, `exclusive_borrow_field_shape`, `exclusive_field_regions_missing`, `exclusive_field_without_region`, `exclusive_region_reused`, `field_mixes_regions`, `invalid_region_names`, `main_thread_code_spawned`, `main_thread_function_value`, `misplaced_region_quantifier`, `multiple_regions_on_value`, `must_apply_directly`, `mutable_record_field`, `mutable_region_quantified_parameter`, `mutex_result_retains_borrow`, `named_region_in_function_type`, `named_region_in_local`, `nested_borrow_unsupported`, `owned_function_captures_reference`, `parallel_callback_borrows_environment`, `parallel_input_borrows_environment`, `parallel_result_retains_borrow`, `pinned_code_spawned`, `pinned_function_value`, `reference_region_count`, `reference_without_owner`, `region_already_declared`, `region_belongs_to_function`, `region_callback_stores_exclusive_input`, `region_count_mismatch`, `region_on_non_borrow`, `region_quantifier_target`, `result_region_mismatch`, `result_region_missing`, `result_region_without_input`, `self_referential_store`, `store_local_borrow_through_reference`, `store_region_mismatch`, `store_region_unnamed`, `task_capture_retains_borrow`, `task_requires_owned_value`, `task_requires_send`, `task_requires_sync`, `task_result_is_reference`, `task_result_retains_borrow`, `task_scope_shares_borrowed_environment`, `undeclared_region`, `union_payload_exclusive_borrow`, `unused_region` |
| `E1014` | `active_pattern_mutates_input`, `borrow_conflict`, `exclusive_slice_source`, `move_reborrowed_exclusive_reference`, `mutate_immutable_value`, `mutate_through_shared_reference`, `replace_exclusive_slice` |
| `E1015` | `ambiguous_polymorphic_use`, `concrete_integer_required`, `concrete_type_required`, `constructor_kind_mismatch`, `constructor_variable_kind_annotation`, `dyn_dispatch_result_type`, `dyn_of_arity`, `dyn_of_needs_expected_type`, `expected_type_constructor`, `extern_signature_not_concrete`, `extern_type_as_constructor`, `fixed_array_length_unknown`, `higher_kinded_alias`, `higher_order_kind_argument`, `infinite_inferred_type`, `instance_head_not_constructor`, `internal_compact_string_runtime`, `internal_rec_binding_not_lambda`, `internal_rec_group_unbound`, `internal_rec_not_bound_by_block`, `internal_unlowerable_ir`, `missing_type_arguments`, `polymorphic_entry_point`, `ref_operand_inferred_late`, `scalar_as_type_constructor`, `simd_vector_type_unknown`, `superclass_kind_mismatch`, `type_constructor_not_applied`, `type_variable_absent_from_signature`, `type_variable_kind_conflict` |
| `E1016` | `builtin_instance_override`, `class_constraint_arity`, `class_method_constraint`, `class_method_type_variable`, `class_without_methods`, `default_body_unknown_method`, `drop_instance_constraint`, `drop_instance_generic`, `drop_instance_target`, `explicit_drop_call`, `field_type_constraint`, `format_instance_target`, `instance_missing_method`, `instance_unknown_method`, `internal_effective_api_unavailable`, `missing_explicit_constraint`, `operator_instance_form`, `orphan_instance`, `overlapping_instance`, `unknown_type_class` |
| `E1017` | `and_group_too_large`, `anonymous_union_member_limit`, `bindgen_api_limit`, `capability_analysis_limit`, `cfg_predicate_limit`, `class_constraint_limit`, `contract_line_limit`, `deriving_expression_limit`, `deriving_instance_limit`, `doc_example_limit`, `effect_summary_limit`, `exhaustiveness_search_limit`, `fix_candidate_limit`, `function_constraint_limit`, `git_dependency_too_large`, `gpu_effect_analysis_limit`, `gpu_kernel_limit`, `header_path_too_long`, `instance_overlap_limit`, `instance_resolution_cycle`, `instance_resolution_limit`, `interface_limit`, `lockfile_too_large`, `loop_ownership_limit`, `manifest_too_large`, `module_discovery_limit`, `module_path_limit`, `namespace_path_too_long`, `objc_class_limit`, `or_pattern_alternatives_limit`, `package_graph_limit`, `pattern_alternatives_limit`, `polymorphic_constraint_limit`, `polymorphic_recursion_growth`, `polymorphic_type_expansion_limit`, `prove_limit`, `pure_callback_proof_limit`, `pure_definition_reach_limit`, `pure_value_validation_limit`, `qualified_name_too_long`, `recursive_type_changes_arguments`, `recursive_type_expansion_limit`, `refinement_solver_limit`, `registry_index_too_large`, `registry_resolution_limit`, `select_arm_limit`, `sequence_loop_depth_limit`, `specialization_limit`, `superclass_resolution_limit`, `too_many_dependencies`, `too_many_loop_exits`, `too_many_overflow_sites`, `too_many_raise_points`, `too_many_record_regions`, `too_many_region_parameters`, `too_many_trap_locations`, `type_alias_expansion_limit`, `tzlib_too_large` |
| `E1018` | `alias_outside_builder_file`, `bench_clock_outside_bench`, `builder_missing_operation`, `builder_without_operations`, `cannot_infer_builder`, `class_outside_class_file`, `computation_without_builder`, `declaration_in_class_file`, `gpu_buffer_element_type`, `gpu_callback_not_known`, `gpu_kernel_effect`, `gpu_kernel_missing`, `gpu_kernel_recursion`, `gpu_kernel_signature`, `gpu_operation_not_direct`, `gpu_unsupported_construct`, `gpu_unsupported_operator`, `gpu_unsupported_type`, `implicit_task_needs_builder`, `no_builder_for_value`, `std_declares_test`, `std_exports_function`, `unknown_computation_builder` |
| `E1019` | `and_without_recursive_group`, `mismatched_recursive_group`, `missing_rec_marker` |
| `E1020` | `active_argument_not_value`, `active_pattern_case_count`, `active_pattern_case_name`, `array_pattern_on_fixed_array`, `case_pattern_missing_payload`, `case_pattern_payload_shape`, `case_pattern_unexpected_payload`, `duplicate_active_pattern_case`, `expression_in_pattern`, `multi_case_active_pattern_result_type`, `null_pattern`, `or_pattern_binding_mismatch`, `partial_active_pattern_case_count`, `qualified_pattern_binding`, `record_pattern_unknown_type`, `reserved_active_result_variable`, `unknown_case_or_active_pattern` |
| `E1021` | `non_exhaustive_match`, `refutable_binding_pattern` |
| `E1022` | `opaque_type_representation`, `private_builder_operation`, `private_export`, `private_name_access`, `private_on_unsupported_declaration`, `private_std_primitive`, `private_type_in_public_api` |
| `E1023` | `jump_outside_loop` |
| `E1024` | `alias_argument_count`, `cyclic_type_alias`, `duplicate_type_parameter`, `duplicate_union_case`, `invalid_type_parameter_name`, `type_name_case`, `undeclared_length_parameter`, `undeclared_type_variable`, `union_case_name_case`, `unused_type_parameter` |
| `E1025` | `anonymous_union_decode_overlap`, `default_derive_recursive`, `derived_instance_invalid`, `deriving_unavailable`, `duplicate_json_name`, `json_name_without_deriving`, `newtype_default_violates_refinement`, `underivable_class` |
| `E1026` | `const_aggregate_operator`, `const_assignment_target`, `const_borrow_not_allowed`, `const_call_depth_limit`, `const_callee_not_const`, `const_checked_operation`, `const_condition_not_bool`, `const_cycle`, `const_evaluation_trapped`, `const_expression_not_allowed`, `const_fnptr`, `const_for_loop_form`, `const_function_value`, `const_limit_exceeded`, `const_new_collection_form`, `const_operation_not_allowed`, `const_partial_application`, `const_pipe_not_allowed`, `const_signature_invalid`, `const_static_data_too_large`, `const_unbuildable_type`, `const_unsupported_operation`, `constant_type_not_concrete` |
| `E1027` | `class_context_not_a_class`, `instance_check_failed`, `instance_context_variable`, `instance_missing_superclass`, `superclass_cycle`, `superclass_type_variable`, `undeclared_default_constraint`, `undeclared_instance_constraint`, `unknown_class_in_context` |
| `E1028` | `dyn_incompatible_class` |
| `E1029` | `impure_builtin_for_pure_contract`, `impure_callback_for_pure_contract`, `impure_operation_in_pure_def`, `impure_pure_function_value`, `pure_function_type_parameter_not_allowed`, `pure_implementation_partial_parameters`, `pure_method_mutable_reference`, `pure_on_non_function_type`, `pure_parameter_not_allowed`, `pure_returned_function_contract`, `pure_specialization_own_parameter`, `pure_value_captures_unknown_callback`, `pure_value_unprovable` |
| `E1030` | `typed_hole` |
| `E1031` | `effect_alloc_in_no_alloc`, `effect_copy_in_no_copy`, `effect_diverge_in_terminates`, `effect_extern_in_attribute`, `effect_trap_in_no_trap`, `effect_unknown_callee` |
| `E1032` | `effect_attribute_duplicate`, `effect_attribute_misplaced`, `effect_attribute_on_extern`, `effect_attribute_unavailable` |
| `E1033` | `contract_ensures_reference_result`, `contract_impure`, `contract_misplaced`, `contract_not_bool`, `contract_old_misplaced`, `contract_old_nested`, `contract_old_not_copy`, `contract_old_operand`, `contract_on_const`, `contract_result_lambda`, `contract_writes`, `refinement_predicate_unsupported` |
| `E1034` | `prove_counterexample`, `prove_solver_error`, `prove_solver_missing`, `prove_unknown`, `prove_unsupported` |
| `E1036` | `capability_denied` |
| `E1037` | `trusted_duplicate_property`, `trusted_interface_property`, `trusted_no_trap_weak`, `trusted_pure_last_error`, `trusted_repeated`, `trusted_type_property`, `trusted_unknown_property`, `trusted_view_property`, `trusted_wrong_target` |
| `E1038` | `domain_argument_not_closure`, `domain_body_not_pure`, `domain_capture_not_plain`, `domain_not_called_directly`, `domain_result_not_plain`, `domain_target_unsupported` |
| `E1039` | `monoid_float_instance` |
| `E1040` | `removed_async`, `removed_net_async`, `removed_task_api`, `removed_task_expression`, `removed_task_type`, `renamed_builtin`, `renamed_io_function`, `renamed_std_function`, `renamed_to_data_channel` |
| `E1041` | `anonymous_union_ambiguous_literal`, `anonymous_union_ambiguous_member`, `anonymous_union_duplicate_member`, `anonymous_union_indistinct_members`, `anonymous_union_instance`, `anonymous_union_type_variable`, `type_test_narrow_borrowed`, `type_test_not_anonymous_union`, `type_test_not_member`, `type_test_union`, `type_test_unknown_scrutinee` |
| `E1042` | `index_view_not_writable`, `index_view_requires_ref` |
| `E1043` | `ambiguous_instance_candidates` |
| `E2000` | `alloc_needs_counting_allocator`, `audit_usage`, `bindgen_annotation_error`, `bindgen_argument_error`, `bindgen_unknown_api`, `bindgen_unknown_framework`, `cannot_derive_namespace`, `debug_info_without_source_map`, `dependency_trusted_not_root`, `diagram_bad_option`, `diagram_format_unsupported`, `diagram_needs_id`, `diagram_too_large`, `diagram_unavailable`, `diagram_unknown_id`, `diagram_unknown_kind`, `diagram_usage`, `diagram_wrong_id_kind`, `duplicate_link_input`, `duplicate_option`, `edition_option_with_manifest`, `environment_setting_invalid`, `fast_backend_unavailable`, `fast_backend_unsupported_option`, `file_not_formatted`, `find_bad_arguments`, `find_unknown_module`, `fix_bad_arguments`, `fix_edition_unsupported`, `fix_edition_with_applicability`, `fix_maybe_needs_dry_run`, `foreign_target_not_runnable`, `formatter_changed_semantics`, `formatter_invalid_output`, `guide_bad_arguments`, `guide_edition_unsupported`, `guide_manifest_missing`, `guide_unknown_std_module`, `guide_unknown_topic`, `index_out_of_range`, `input_count_invalid`, `input_extension_invalid`, `invalid_framework_name`, `invalid_library_name`, `invalid_macos_deployment_target`, `invalid_namespace_argument`, `invalid_publish_git_rev`, `invalid_publish_git_url`, `invalid_publish_tzlib_url`, `invalid_range_flag_setting`, `invalid_rpath`, `invalid_tag_fact_setting`, `invalid_thread_setting`, `invalid_trap_source_map`, `kg_ambiguous_id`, `kg_unknown_id`, `link_attribute_wasm`, `link_framework_target`, `link_input_limit`, `macos_bundle_conflict`, `macos_bundle_id_missing`, `macos_signing_conflict`, `mcp_bad_arguments`, `missing_input`, `native_link_setting_not_allowed`, `net_async_needs_block_on`, `new_project_folder_not_empty`, `new_project_io_failure`, `no_sources_found`, `notarize_signature_unsuitable`, `option_conflict`, `option_invalid_for_command`, `option_invalid_value`, `option_missing_value`, `option_requires_build`, `option_requires_option`, `option_unsupported_platform`, `output_extension_invalid`, `project_manifest_missing`, `prove_unknown_function`, `repl_command_usage`, `repl_declaration_not_allowed`, `repl_unknown_command`, `script_wrong_file_kind`, `trap_info_without_source_map`, `unknown_explain_target`, `unknown_git_revision`, `unknown_option`, `unknown_target`, `usage_error`, `wasm_gpu_surface_unsupported`, `wasm_main_thread_unsupported`, `wasm_net_needs_opt_in`, `wasm_os_api_needs_opt_in`, `wasm_test_runner_async`, `windows_hardening_unavailable`, `windows_resource_conflict` |
| `E2001` | `build_server_control_failed`, `build_server_start_failed`, `foreign_runner_not_startable`, `input_not_regular_file`, `input_not_utf8`, `input_path_not_utf8`, `input_too_large`, `io_failure`, `link_input_unreadable`, `macos_bundle_input_invalid`, `repl_stream_failure`, `temp_directory_failed`, `windows_resource_invalid` |
| `E2002` | `bindgen_ambiguous_module`, `bindgen_apple_sdk_missing`, `bindgen_unreadable_ast`, `bindgen_unsupported_target`, `bitcode_symbol_not_kept`, `external_tool_failed`, `external_tool_not_runnable`, `external_tool_output_too_large`, `external_tool_read_failed`, `external_tool_wait_failed`, `fast_backend_unsupported_construct`, `invalid_coverage_counters`, `macos_sdk_not_found`, `notarization_rejected`, `platform_unsupported_api`, `resource_compiler_missing`, `target_attributes_not_applicable`, `target_attributes_unreadable`, `toolchain_missing_feature`, `winmd_unreadable` |
| `E2003` | `app_output_not_owned`, `bindgen_output_not_generated`, `doc_filename_collision`, `doc_output_changed`, `doc_output_contains_sources`, `doc_output_invalid`, `doc_output_not_owned`, `doc_publication_failed`, `format_target_not_regular_file`, `output_has_source_extension`, `output_not_regular_file`, `output_overwrites_input`, `output_overwrites_link_input`, `output_publication_failed`, `source_changed_during_formatting` |
| `E2004` | `ambiguous_entry_point`, `builder_file_toplevel_code`, `entry_point_missing`, `entry_point_result_type`, `invalid_main_signature`, `spirv_kernel_count`, `toplevel_code_outside_main` |
| `E2005` | `benchmark_failed`, `contract_ensures`, `contract_requires`, `program_exited_nonzero`, `program_terminated`, `program_time_limit_exceeded` |
| `E2006` | `doc_test_failed`, `tests_failed` |
| `E2007` | `file_url_after_https`, `git_case_collision`, `git_command_failed`, `git_missing_manifest`, `git_non_regular_entry`, `git_source_not_utf8`, `git_tree_unreadable`, `git_unsafe_path`, `git_version_unsupported`, `invalid_lockfile`, `lockfile_checksum_mismatch`, `lockfile_entry_missing`, `lockfile_missing`, `lockfile_not_regular_file`, `lockfile_version_mismatch`, `package_files_unreadable`, `package_not_downloaded`, `package_store_unavailable`, `package_store_unusable`, `published_package_mismatch`, `registry_checksum_mismatch`, `registry_dependency_not_selected`, `registry_entry_mismatch`, `registry_index_invalid`, `registry_index_missing`, `registry_package_missing`, `registry_version_missing`, `tzlib_checksum_mismatch`, `tzlib_download_failed`, `tzlib_invalid` |
| `E2008` | `fix_source_changed`, `fix_verification_failed`, `fix_write_failed`, `migration_edition_backwards`, `migration_edition_mismatch`, `migration_invalid_edit`, `migration_manifest_update_failed`, `migration_source_too_large`, `migration_write_failed` |
| `E2009` | `kg_broken`, `kg_incomplete`, `kg_missing`, `kg_not_ours`, `kg_stale` |
| `E2010` | `mcp_io_failed`, `mcp_root_unusable`, `mcp_worker_failed` |
| `E2011` | `doc_example_invalid` |
| `W1001` | `unused_local` |
| `W1002` | `unused_private_function`, `unused_private_type` |
| `W1003` | `unreachable_match_arm` |
| `W1004` | `shadowed_local` |
| `W1005` | `deprecated_use` |
| `W1006` | `implicit_copy_of_large_value` |
| `W1007` | `bare_range_in_for`, `legacy_lambda`, `short_literal_suffix`, `symbolic_borrow`, `symbolic_deref`, `symbolic_reference_type` |
| `W1008` | `effect_attribute_on_const_def`, `effect_attribute_unchecked_generic` |
| `W1009` | `contract_always_true`, `contract_result_unused`, `contract_test_skipped` |
| `W1010` | `untrusted_extern` |
| `W1011` | `unchecked_unwrap` |
| `W1012` | `refutable_binding_pattern_warning` |
| `W1013` | `bare_slice_range_meaning_changed`, `legacy_bare_slice_range` |
| `W1014` | `negative_literal_index`, `negative_literal_range_bound` |
| `W2001` | `integer_overflow_wrapped`, `tool_notice` |
| `W2002` | `bindgen_skipped_declaration` |
<!-- /generated:diagnostic-kinds -->

