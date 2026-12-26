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

