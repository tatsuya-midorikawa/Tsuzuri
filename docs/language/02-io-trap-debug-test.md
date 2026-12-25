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

