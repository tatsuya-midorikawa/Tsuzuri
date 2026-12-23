# GC11: `--wasm-host wasi` では、NUL を含む名前の `Env.var` が `InvalidInput` ではなく `None` を返し、1970 年より前のファイルの `modified_ns` が 2262 年の値になる

| 項目 | 内容 |
| --- | --- |
| ID | GC11 |
| 分類 | 不具合（WASI のランタイム。native と同じ規則の一部が実装されていない） |
| 優先度 | P3（NUL を含む変数名はプログラムの誤りで、1970 年より前のファイルはまれである。どちらもエラーにならず、誤った値が返る） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | E08 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルを作るための調査で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 要承認: D1（WASI で 1970 年より前の時刻を正しく返す代わりに、2262 年より後の時刻を区別できないことを仕様に書く） |
| 影響 | `--target wasm32 --wasm-host wasi` の `Env.var`・`File.stat`・`File.lstat`。すべての最適化レベル |
| 主な影響ファイル | `src/runtime/os-wasi.c`（`tz_environment`、`tz_stat`）, `tests/os.mjs`, `docs/language/02-io-trap-debug-test.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def main :: unit -> i32 = \() ->
    for path in ref ["1969", "1970", "2264"] do
        let! info = File.stat $"{path}"
        do! IO.puts $"{path}: {(Result.get info).modified_ns}"
    let! value = Env.var "A\0B"
    do! IO.puts (match value with
        | Result.Ok (Maybe.Some text) -> text
        | Result.Ok Maybe.None -> "None"
        | Result.Error error -> Os.message (ref error))
    0
```

- 読むファイルを作るスクリプトと、WASI のモジュールを実行するスクリプト（`wasi.mjs`）:

```text
python3 -c "
import os
for name, year in (('1969', -1), ('1970', 0)):
    open(name, 'w').close(); os.utime(name, ns=(0, year * 365 * 86400 * 10**9))
open('2264', 'w').close(); os.utime('2264', ns=(0, 9300000000 * 10**9))"
```

```js
import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["main"], env: { A: "1" }, preopens: { ".": "." } });
const module = await WebAssembly.compile(readFileSync("app.wasm"));
wasi.start(await WebAssembly.instantiate(module, wasi.getImportObject()));
```

- 実際の結果: native の `-O0`・`-O3`・`--backend fast` は同じ結果で、WASI の `-O0`・`-O3` も同じ結果です（Node.js 26.15.1）。

| 出力の行 | native（`tsuzuri run Main.tz`） | WASI（`tsuzuri build Main.tz --target wasm32 --wasm-host wasi -o app.wasm && node wasi.mjs`） |
| --- | --- | --- |
| 1969 年のファイル | `1969: -31536000000000000` | `1969: 9223372036854775807` |
| 1970 年のファイル | `1970: 0` | `1970: 0` |
| 2264 年のファイル | `2264: 9223372036854775807` | `2264: 9223372036854775807` |
| `Env.var "A\0B"` | `invalid input` | `None` |

更新時刻で並べると、WASI では最も古いファイルが最も新しいファイルになります。

- 期待する結果と根拠: WASI の結果も native と同じになるはずです。`docs/language/02-io-trap-debug-test.md` は次のように書いています。
  - 「環境・時刻・乱数・プロセス」: 「変数名が空、等号記号 `=` を含む、あるいは NUL 文字を含む場合は `InvalidInput`」
  - 「ファイルとディレクトリ」: 「`modified_ns` は 1970-01-01 UTC からの経過ナノ秒を返します（`i64` の表現範囲を超える時刻は上限値へ丸められます」。1969 年は `i64` の範囲内です。
  - 「WASM と Windows」: 「システム固有のエラーコード番号の差異を除いてネイティブ環境の実行結果と完全に一致します」
- 原因（行番号は HEAD `53d32133` のもの。`src/runtime/os-wasi.c`）:
  - `tz_environment` の 477〜480 行は、空の名前と `=` だけを拒否します。native では `os.c` の `tz_os_name` が NUL を拒否します。
  - `tz_stat` の 347 行（`modified > (uint64_t)INT64_MAX ? INT64_MAX : (int64_t)modified`）は、WASI の時刻が符号なし 64 ビットなので、`INT64_MAX` より大きい値をすべて上限に丸めます。`node:wasi` は、1970 年より前の時刻を 2 の補数で渡します（1969 年のファイルでは `18415208073709551616`。符号付きで読むと native と同じ `-31536000000000000` です）。
- 見つけ方: 同じプログラムを native と WASI で実行し、結果を比べました。モデルは使っていません。

## 決定事項

- **D1**（既定案）: `modified` をそのまま `(int64_t)modified` と読む。1677〜1969 年の時刻が正しくなる。符号なし 64 ビットでは、2262 年より後の時刻と 1970 年より前の時刻が同じ値になるので、後者として読み、「WASI では 2262 年より後の時刻を区別できない」と仕様に書く。
- **D2**: 今の丸めを残し、「WASI では 1970 年より前の時刻は上限値になる」と仕様に書く。

D1 を選ぶ理由は、1970 年より前の更新時刻のほうが、2262 年より後の更新時刻より実際に現れやすいことです（【推定】）。macOS の APFS は、2264 年を指定した時刻を保存するときに `INT64_MAX` へ丸めるので、上の再現では D1 の副作用は現れません。

## 進め方

1. `tz_environment` のループの条件を、`name[index] == '=' || name[index] == 0` にします。
2. D1 の承認の後、347 行を `tz_put_i64(record + 16, (int64_t)modified);` にします。
3. `tests/os.mjs` の `environment`（1101 行から）に `Env.var "A\0B"` を足し、`metadata`（`prepareMetadata`、1874 行から）に 1969 年の時刻のファイルを足します。どちらのプログラムも、18 節（2075 行から）が WASI でも実行します。`metadata` の native との比較は正の時刻を取り除いてから行うので、`stamped.txt` の時刻を調べる 2158 行と同じく、WASI の 1969 年の行を期待値と直接比べます。
4. 仕様の「ファイルとディレクトリ」の `modified_ns` の説明に D1 の制限を書き、`node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs` の `file.md` も同じ内容に直します。

## 受け入れ条件

- [ ] 再現プログラムの WASI の出力が、`-O0` と `-O3` で、上の表の native の列と 4 行とも同じになる（macOS）。
- [ ] `Env.var ""` と `Env.var "A=B"` が WASI で `invalid input` を返し、設定した変数と未設定の変数の結果が変わらない。
- [ ] `node tests/os.mjs target/debug/tsuzuri` が通る。

## 対象外

- `node:wasi` がパスの `.` と `..` を文字列の上で解決することによる、native との違い。ホストの動作で、ランタイムでは変えられない。
