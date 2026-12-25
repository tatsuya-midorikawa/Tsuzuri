# GA87: LLVM IR 生成（`src/llvm/emitter_builtins.rs`）の `Int.checked_lcm` が `i128`・`i128u` で `@llvm.umul.with.overflow.i128` を直接出力し、`--backend fast` を明示したビルドが `E2002` で失敗する

| 項目 | 内容 |
| --- | --- |
| ID | GA87 |
| 分類 | 不具合（有効なプログラムを、明示した `--backend fast` が `E2002` で拒否する。128 ビットの検査付き乗算に intrinsic を使わない生成規則への違反） |
| 優先度 | P3（誤った値は出ず、`--backend llvm` と `--backend` を付けないビルドは正しい結果になり、診断が `--backend llvm` への切り替えを案内するため） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW25](../_perfs/PW25-wave25-p3-backend-runtime-os-net-and-platform-ffi.md) |
| 関連 | [NC01](_completed/NC01-complex-and-extended-math.md)（`Int.checked_lcm` を追加したチケット）, [D04](_completed/D04-integer-intrinsics.md)（`i128` の検査付き乗算を 64-bit limb の判定で生成すると決めたチケット）, [PB05](../_perfs/_completed/PB05-fast-debug-backend.md)（fast バックエンドを入れたチケット。翻訳器が 128 ビットの `smul.with.overflow`・`umul.with.overflow` を `E2002` で拒むと記録している）, [PB42](../_perfs/_completed/PB42-windows-arm64-coff-fast-backend-and-default-o0-fast-build.md)（`--backend` を付けない `-O0` のビルドの自動選択と、Clang へのフォールバックを入れたチケット）, [PR50](../_perfs/_completed/PR50-rational-exact-overflow-fast-path.md)（`r128` で同じ生成規則を守り、この欠陥と同じ結果を落とし穴として記録している） |
| 親 | [PW25](../_perfs/PW25-wave25-p3-backend-runtime-os-net-and-platform-ffi.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（D04 の決定と `docs/architecture.md` 1204 行目が定める生成規則に実装を合わせる修正。`docs/language.md` の「整数 API」の表に足す行は、NC01 で追加済みの 6 関数を利用者向けリファレンスと同じ内容で書くもので、動作は変えない） |
| 影響 | `i128` または `i128u` の引数で `Int.checked_lcm` を呼ぶプログラム。`--backend fast` を明示した `build`・`run`・`test`（native）と `build`（wasm32）が `E2002` で失敗する。`--backend` を付けない `-O0` のビルドは成功するが、fast バックエンドではなく Clang でコンパイルされる |
| 主な影響ファイル | `src/llvm/emitter_builtins.rs`（`FunctionEmitter::integer_builtin` の `IntCheckedLcm` の腕）, `tests/integers.rs`, `tests/fast_backend.rs`, `tests/integer_intrinsics.mjs`, `tests/fast_backend.mjs`, `docs/language/06-numerics-recursion-abi.md` |
| 再現 | 「現状」を参照 |

## 現状

`Int.checked_lcm :: Integer<'a> => 'a -> 'a -> Maybe<'a>` は、[NC01](_completed/NC01-complex-and-extended-math.md) が追加した組み込みです。最小公倍数が引数の型に収まれば `Some`、収まらなければ `None` を返します。`i128` と `i128u` では、この関数の IR が、fast バックエンドの翻訳器が拒否する intrinsic を含みます。誤った値は出ません。`--backend llvm` の結果は、実行した範囲で正しい値でした。

再現の共通事項は次のとおりです。

- コマンドの `tsuzuri` は HEAD `e01404da` の `target/debug/tsuzuri`（`tsuzuri 2026.12.22+stable.1`、macOS arm64）です。各プログラムを `Main.tz` だけを置いたディレクトリに保存し、そのディレクトリで実行しました。
- `--backend fast` が受け付ける最適化レベルは `-O0` だけです。`tsuzuri run Main.tz -O3 --backend fast` は `E2000`（`--backend fast supports only -O0; remove -O3 or use --backend llvm`）、終了コード 2 になり、これは `docs/language.md` 54 行目のとおりです。
- Windows、Linux、x86-64 のホストでは実行していません。

期待する動作の根拠は次の記述です。

- `docs/language.md` 54 行目（`--backend fast`）: 「IR・診断・終了コード、整数の折り返し・NaN・符号付きゼロ・トラップ・`E2005` の報告・`--trap-info` の位置表は `llvm` と同一で、フラグ未指定ビルドの IR・object・実行ファイルは不変です。」
- `docs/architecture.md` 1204 行目（整数 intrinsic）: 「`i128` の checked および saturating 乗算は、64-bit limb の部分積とキャリーフラグを解析して上位 128-bit のオーバーフローを厳密に検出し、符号付き演算では絶対値の許容限界も正確に判定します。これにより、未同梱の外部ランタイムライブラリ（`__muloti4` など）に依存することなく、自己完結したコード生成を実現しています。」
- [D04](_completed/D04-integer-intrinsics.md) 520〜521 行目: 「i128 の overflow multiply は compiler-generated 64-bit limb 判定を使い、新しい `__muloti4` ランタイムを増やさない。」
- [PR50](../_perfs/_completed/PR50-rational-exact-overflow-fast-path.md) 257 行目（`r128` が同じ規則を守る理由）: 「fast バックエンドは 128 ビットの検査付き乗算を扱えず、自動選択では LLVM へ黙って戻り、`--backend fast` の明示ではビルドが失敗する。」
- `tests/fast_backend.mjs:1006-1008` のコメント: 「the records by value of W36 are refused by design in the projects that hold them; every other rejection is a gap.」
- `tsuzuri-docs` の `docs/stdlib/numeric/int.md` 9 行目: 「対象となる型クラス制約は `Integer<'a>`（8 / 16 / 32 / 64 / 128 ビットの符号付き・符号なし全 10 型）」。48 行目の表は、`Int.checked_lcm` の型を `Integer<'a> => 'a -> 'a -> Maybe<'a>` と書いています。

拒否を `E2002` で報告する動作は仕様どおりです。`docs/language.md` 54 行目は「翻訳不能な構成要素は `E2002` です。」と書き、[PB42](../_perfs/_completed/PB42-windows-arm64-coff-fast-backend-and-default-o0-fast-build.md) 45 行目は「明示 `--backend fast` 指定時は未対応構文で黙って LLVM にフォールバックせず `E2002` を報告すること。」と書いています。翻訳器が 128 ビットの `smul.with.overflow`・`umul.with.overflow` を拒むことも、[PB05](../_perfs/_completed/PB05-fast-debug-backend.md) 871 行目と `tests/fast_backend_ops.rs:1738` の `KNOWN_REFUSALS` に記録されています。

仕様に合わないのは、D04 が出力しないと決めた intrinsic を、コンパイラが `Int.checked_lcm` で出力することです。設計上の拒否には、機能の節に `E2002` になると書いた文があります（`@c_layout` のレコードの値渡しは `docs/language.md` 822 行目、Objective-C の例外の境界は 1092 行目）。`Int.checked_lcm` を `E2002` にすると書いた文は、`docs/language.md`、`docs/architecture.md`、`tsuzuri-docs` の `docs/compiler/options.md` にありません。NC01 のチケットにも、`i128` の生成方法、limb の形、fast バックエンドについての記述はありません。

### 欠陥 1: `IntCheckedLcm` の腕が `checked_integer_arithmetic` を通らず、型の幅を引数にした `@llvm.umul.with.overflow` を出力する（`src/llvm/emitter_builtins.rs:609-637`）

- `FunctionEmitter::integer_builtin`（`src/llvm/emitter_builtins.rs:324`）の `IntGcd | IntCheckedGcd | IntLcm | IntCheckedLcm` の腕（`:548-640`）は、引数の絶対値 `ua`・`ub` を作り、ユークリッドの互除法のループで最大公約数 `ga` を求めます。`IntCheckedLcm` の腕（`:609-637`）は、`q = ua / ga`（`:621`）と `ub` の積を、次のコードで求めます（`:622-627`）。

  ```text
  self.intrinsics.insert(format!(
      "declare {{ {ty}, i1 }} @llvm.umul.with.overflow.{ty}({ty}, {ty})"
  ));
  let pair = self.value(format!(
      "call {{ {ty}, i1 }} @llvm.umul.with.overflow.{ty}({ty} {q}, {ty} {ub})"
  ));
  ```

- `ty` は引数の型の幅で決まります（`:333`）。`i128` と `i128u` では `@llvm.umul.with.overflow.i128` になります。絶対値の積なので、符号付きの型でも符号なしの intrinsic を使います。
- ほかの検査付き乗算は `FunctionEmitter::checked_integer_arithmetic`（`:735-808`）を通ります。この関数は、128 ビットの `mul` では 64-bit limb の部分積で判定する IR を出力して戻ります（`:744-794`）。intrinsic を出力するのは、それ以外の幅と演算です（`:795-807`）。呼び出し元は `Int.checked_mul`・`Int.saturating_mul`（`:450-462`）、`Int.checked_pow`（`integer_power` の `:848-851` と `:865-868`）、`@checked` の式（`src/llvm_exception.rs:276-278`、`:335-337`）、`--overflow-report`（`src/llvm_overflow.rs:317`）を含む 13 か所です（`grep -rn 'checked_integer_arithmetic' src` の 14 行から、定義の 1 行を除いた数）。`IntCheckedLcm` の腕は、この関数を使っていません。
- `grep -rn 'mul\.with\.overflow' src` に一致する 16 行のうち、型の幅を引数にするのは `:623` と `:626` だけです。ほかの行は `i64` に固定しています（`src/llvm_abi.rs:1401-1403`・`:2322`・`:2362`・`:2419`、`src/llvm_imports.rs:474-476`、`src/llvm_bytes_search.rs:1723-1725`、ランタイムの IR `src/runtime/numeric.ll` の 3 行）。`src/llvm_facts.rs:880-881` は名前の表です。`checked_integer_arithmetic` は intrinsic の名前を `{operation}` から組み立てるので、この検索に一致しません。この関数が型の幅を引数にした intrinsic を出力するのは、128 ビットの `mul` 以外です（`:795-807`）。
- fast バックエンドの 2 つの翻訳器は、この intrinsic を拒否します。診断の文は `crates/tsuzuri-fast-backend/src/error.rs:41` が組み立てます。
  - native（Cranelift）は、`crates/tsuzuri-fast-backend/src/intrinsics.rs:407-411` の `Lower::overflow` が `bail!("a checked multiplication of 128-bit integers")` を返します。
  - wasm32 は、`crates/tsuzuri-fast-backend/src/wasm/intrinsics.rs:1053`（`Lower::with_overflow128`）が `bail!("an overflow check of a 128-bit product")` を返します。
- 生成 IR に `mul.with.overflow.i128` がないことを確かめる検査は 2 つあります。どちらも、対象の関数の一覧に `checked_lcm` がありません。
  - `tests/integer_intrinsics.mjs:138` は `assert.doesNotMatch(text, /mul\.with\.overflow\.i128|__muloti4/)` です。一覧 `operations`（`:10-14`）に、NC01 が追加した `gcd`・`lcm`・`checked_gcd`・`checked_lcm`・`div_floor`・`rem_floor` がありません。
  - `tests/integers.rs:168` は `assert!(!ir.contains("mul.with.overflow.i128"))` です。一覧（`:135-146`）に `checked_lcm` がありません。
- `Int.checked_lcm` を呼ぶテストは `tests/complex.rs:139-140` と `tests/const_fuzz.rs:181` で、型は `i8` です。
- [D04](_completed/D04-integer-intrinsics.md) が `checked_mul`・`saturating_mul`・`checked_pow` を limb の形にした後で、NC01 が `checked_integer_arithmetic` を通らない呼び出しを足しました。以前動いていた機能が動かなくなったものではありません。

再現 1（`i128u`、native）:

```text
def show :: Maybe<i128u> -> string = \m ->
    match m with
    | Some v -> str v
    | None -> "none"

def main :: unit -> i32 = \() ->
    let xs: [i128u] = [4, 6, 340282366920938463463374607431768211455]
    do! IO.puts (show (Int.checked_lcm xs[0] xs[1]))
    do! IO.puts (show (Int.checked_lcm xs[2] xs[1]))
    0
```

| コマンド | 結果 |
| --- | --- |
| `tsuzuri run Main.tz -O0 --backend fast` | `./Main.tz:1:1: error[E2002]: the fast backend cannot translate a checked multiplication of 128-bit integers in @tz.builtin.Int.checked_lcm.i128u; build with --backend llvm and report this program`、終了コード 1 |
| `tsuzuri build Main.tz -O0 --backend fast -o lcm` | 同じ `E2002`、終了コード 1 |
| `tsuzuri run Main.tz -O0 --backend llvm`、`tsuzuri run Main.tz -O3 --backend llvm` | `12`、`none`、終了コード 0 |
| `tsuzuri run Main.tz -O0`、`tsuzuri run Main.tz` | `12`、`none`、終了コード 0 |

期待する結果は、`tsuzuri run Main.tz -O0 --backend fast` と `tsuzuri build Main.tz -O0 --backend fast -o lcm` が `--backend llvm` と同じ動作になることです。`run` は `12` と `none` を出力し、終了コード 0 で終わります。2 行目が `none` になるのは、`340282366920938463463374607431768211455`（`i128u` の最大値）と `6` の最大公約数が 3 で、最小公倍数が `i128u` に収まらないためです。

再現 2（`i128`、native）:

```text
def show :: Maybe<i128> -> string = \m ->
    match m with
    | Some v -> str v
    | None -> "none"

def main :: unit -> i32 = \() ->
    let xs: [i128] = [4, 6, 170141183460469231731687303715884105727]
    do! IO.puts (show (Int.checked_lcm xs[0] xs[1]))
    do! IO.puts (show (Int.checked_lcm xs[2] xs[1]))
    0
```

| コマンド | 結果 |
| --- | --- |
| `tsuzuri run Main.tz -O0 --backend fast` | `./Main.tz:1:1: error[E2002]: the fast backend cannot translate a checked multiplication of 128-bit integers in @tz.builtin.Int.checked_lcm.i128; build with --backend llvm and report this program`、終了コード 1 |
| `tsuzuri run Main.tz -O0 --backend llvm`、`tsuzuri run Main.tz -O3 --backend llvm`、`tsuzuri run Main.tz -O0` | `12`、`none`、終了コード 0 |

期待する結果は再現 1 と同じです。

再現 3（wasm32）:

```text
export def lcm128 :: i64 -> i64 -> i64 = \a b ->
    match Int.checked_lcm (a as i128) (b as i128) with
    | Some v -> v as i64
    | None -> -1
```

| コマンド | 結果 |
| --- | --- |
| `tsuzuri build Main.tz --target wasm32 -O0 --backend fast -o lcm.wasm` | `./Main.tz:1:1: error[E2002]: the fast backend cannot translate an overflow check of a 128-bit product in @tz.builtin.Int.checked_lcm.i128; build with --backend llvm and report this program`、終了コード 1 |
| `tsuzuri build Main.tz --target wasm32 -O0 --backend llvm -o lcm.wasm`（`-O3`、`--backend` なしの `-O0` も同じ） | 終了コード 0 |

`--backend llvm` で作った `lcm.wasm` を次のコマンドで呼ぶと、`[]`（import なし）と `12n 6917529027641081856n 0n 12n` を出力しました。期待する結果は、`--backend fast` のビルドが終了コード 0 で終わり、同じコマンドが同じ 2 行を出力することです。

```text
node -e '
const fs = require("node:fs");
const module = new WebAssembly.Module(fs.readFileSync("lcm.wasm"));
console.log(JSON.stringify(WebAssembly.Module.imports(module)));
const api = new WebAssembly.Instance(module, {}).exports;
console.log(api.tz_lcm128(4n, 6n), api.tz_lcm128(2n ** 61n, 3n), api.tz_lcm128(0n, 5n), api.tz_lcm128(-4n, 6n));
'
```

再現 3 の `i64` を 4 か所とも `i64u` に、`i128` を 2 か所とも `i128u` に、`-1` を `0` に替えたプログラムも、同じ `--backend fast` のコマンドで `E2002`（関数名は `@tz.builtin.Int.checked_lcm.i128u`）になり、`--backend llvm` では終了コード 0 でした。

テストランナーでも同じ結果になります。次のプログラムで、`tsuzuri test Main.tz --backend fast` は 1 行目を指す同じ `E2002`（終了コード 1）になりました。`tsuzuri test Main.tz` と `tsuzuri test Main.tz --backend llvm` は `2 passed; 0 failed; 0 ignored` を出力し、終了コード 0 で終わりました。

```text
def lcm :: i128 -> i128 -> Maybe<i128> = \a b -> Int.checked_lcm a b

test "lcm of 4 and 6 is 12" = assert (Maybe.get (lcm 4 6) == 12)
test "lcm of the maximum and 6 does not fit" = assert (Maybe.is_none (ref (lcm 170141183460469231731687303715884105727 6)))
```

生成 IR では、128 ビットの intrinsic は `Int.checked_lcm` の関数の中にだけあります。再現 1 のプログラムで `tsuzuri build Main.tz --emit llvm -o out.ll` を実行し、`grep -n 'mul\.with\.overflow' out.ll` で調べた結果は次の 2 行です。再現 2 のプログラムでも、同じ符号なしの intrinsic の呼び出しと宣言が 1 行ずつありました。

```text
888:  %v10 = call { i128, i1 } @llvm.umul.with.overflow.i128(i128 %v9, i128 %arg1)
903:declare { i128, i1 } @llvm.umul.with.overflow.i128(i128, i128)
```

次のプログラムの 1 行目の引数の型（`def run ::` に続く 2 つの `i64`）を 10 個の整数型のそれぞれに替え、`tsuzuri build Main.tz --emit llvm -o out.ll`（`--target wasm32` を付けた形も）と `grep -c 'call .*mul\.with\.overflow' out.ll` を実行しました。結果の型の `i64` と 2 行目の `value as i64` は替えません。どの型でも呼び出しは 1 個で、名前は `@llvm.umul.with.overflow.` に `i8`・`i16`・`i32`・`i64`・`i128` を付けたものでした。

```text
def run :: i64 -> i64 -> i64
fn run left right = match Int.checked_lcm left right with | Some value -> value as i64 | None -> 0
```

`--backend` を付けない `-O0` のビルドは、fast バックエンドを使わずに成功します。`docs/architecture.md` 435 行目は、未対応の IR を含むビルドを Clang へフォールバックすると定めています。`TSUZURI_TIME_PASSES=1 tsuzuri build Main.tz -O0 --no-cache -o lcm` が出力する JSON の段は、次のとおりでした。

| プログラム | `tool.*` の段 |
| --- | --- |
| 再現 1 | `tool.clang` だけ（`tool.backend.fast` がない） |
| 再現 1 の `Int.checked_lcm` を `Int.checked_mul` に替えたもの | `tool.clang` と `tool.backend.fast` |
| 再現 3（`--target wasm32 -o lcm.wasm`） | `tool.clang` と `tool.wasm-ld`（`tool.backend.fast` がない） |
| 再現 3 の `Int.checked_lcm` を `Int.checked_mul` に替えたもの（`--target wasm32`） | `tool.backend.fast` と `tool.wasm-ld` |

次の形では、`--backend fast` のビルドが成功しました。native は `tsuzuri run Main.tz -O0 --backend fast` の結果で、`--backend llvm` の `-O0` と同じ出力でした。

| 変更 | 結果 |
| --- | --- |
| 再現 1 の `Int.checked_lcm` を 2 か所とも `Int.checked_mul` に替える（`i128u`） | `24`、`none`、終了コード 0。`--emit llvm` の IR に `mul.with.overflow` がない |
| 再現 2 の `Int.checked_lcm` を 2 か所とも `Int.checked_mul` に替える（`i128`） | `24`、`none`、終了コード 0 |
| 再現 1 の `i128u` を 2 か所とも `i64u` に、配列の 3 番目の要素を `18446744073709551615` に替える | `12`、`none`、終了コード 0。IR は `@llvm.umul.with.overflow.i64` を 1 回呼ぶ |
| 再現 3 の `Int.checked_lcm` を `Int.checked_mul` に替える（wasm32、`i128`） | `tsuzuri build Main.tz --target wasm32 -O0 --backend fast -o mul.wasm` が終了コード 0。再現 3 の `node -e` のコマンド（ファイル名は `mul.wasm`）は `[]` と `24n 6917529027641081856n 0n -24n` を出力 |
| 上の行のプログラムの型を、`i64` は `i64u` に、`i128` は `i128u` に、`-1` は `0` に替える（wasm32、`i128u`） | 同じコマンドが終了コード 0 |

検査のない `Int.lcm` と、同じ 128 ビットのほかの組み込みも成功しました。次の 3 つのプログラムの出力は、順に `12`・`340282366920938463463374607431768211454`、`170141183460469231731687303715884105727`・`64`・`none`、`2`・`none`・`2` です。

```text
def main :: unit -> i32 = \() ->
    let xs: [i128u] = [4, 6, 340282366920938463463374607431768211455]
    do! IO.puts (str (Int.lcm xs[0] xs[1]))
    do! IO.puts (str (Int.lcm xs[2] xs[1]))
    0
```

```text
def show :: Maybe<i128> -> string = \m ->
    match m with
    | Some v -> str v
    | None -> "none"

def main :: unit -> i32 = \() ->
    let xs: [i128] = [4, 6, 170141183460469231731687303715884105727]
    do! IO.puts (str (Int.saturating_mul xs[2] xs[1]))
    do! IO.puts (show (Int.checked_pow xs[0] 3))
    do! IO.puts (show (Int.checked_pow xs[2] 2))
    0
```

```text
def show :: Maybe<i128> -> string = \m ->
    match m with
    | Some v -> str v
    | None -> "none"

def main :: unit -> i32 = \() ->
    let xs: [i128] = [4, 6, -170141183460469231731687303715884105727 - 1]
    do! IO.puts (show (Int.checked_gcd xs[0] xs[1]))
    do! IO.puts (show (Int.checked_gcd xs[2] xs[2]))
    do! IO.puts (str (Int.gcd xs[0] xs[1]))
    0
```

3 番目のプログラムは、`Int.checked_lcm` と同じ腕（`:548-640`）の互除法のループを通ります。このループと `Int.checked_gcd` の `None` の判定は、fast バックエンドで翻訳できています。

監査の差分テスト（10 個の整数型の演算子と `Int` の組み込みを呼ぶ 658 関数のプログラム）では、`--backend fast` が拒否したのは `Int.checked_lcm` の `i128` 版と `i128u` 版の 2 関数だけでした。この 2 関数を除いた 656 関数のチェックサムは、native と wasm32 の `--backend fast` で、監査の参照値（Python の整数演算で求めた値）と一致しました。

### 形式モデルでの反例

モデル（`IntArith.lean` と `IntArithSpec.fst`）は、検査付きの積を `checked_integer_arithmetic` で作る組み込みと intrinsic を直接呼ぶ組み込みの区別（`mulCheckOf`、F* は `mul_check_of`）と、翻訳器が拒否する幅（`fastBackendAccepts`、F* は `fast_accepts`）を、ソースから写しています。`fastBackendCovers b` は、組み込み `b` の 128 ビットの IR を fast バックエンドが受理することを表します。次の定理は、モデルが扱う 4 つの組み込み（`Int.checked_mul`・`Int.saturating_mul`・`Int.checked_pow`・`Int.checked_lcm`）のうち `Int.checked_lcm` が 128 ビットで拒否されることと、ほかの組み込みと 128 ビット以外の幅が受理されることを述べます。これらの定理は原因の記録で、コンパイラがそのとおりに動く証拠は欠陥 1 の再現です。

```text
theorem cex_checked_lcm_128_refused : fastBackendCovers "Int.checked_lcm" = false
theorem checked_mul_128_accepted : fastBackendCovers "Int.checked_mul" = true
theorem checked_lcm_64_accepted : fastBackendAccepts 64 (mulCheckOf "Int.checked_lcm") = true
theorem fix_is_value_preserving : all8x8 (fun a b =>
    mulOverflowSplit 4 false a b == ovf (w := 8) false ((a.toNat : Int) * b.toNat)) = true
```

```text
let lemma_cex_checked_lcm_128 ()
  : Lemma (fast_accepts 128 (mul_check_of CheckedLcm) = false)
let lemma_helper_accepted (bits:pos) (b:builtin{b <> CheckedLcm})
  : Lemma (fast_accepts bits (mul_check_of b) = true)
let lemma_checked_lcm_accepted_below_128 (bits:pos{bits <> 128})
  : Lemma (fast_accepts bits (mul_check_of CheckedLcm) = true)
```

Lean の `fix_is_value_preserving`（8 ビットの全組）と F* の `lemma_fix_value_preserving`（6 ビットの全組）は、limb の形の符号なしのフラグが `umul.with.overflow` のフラグと等しいことを証明し、Lean の `gcd_lcm_ok` は、8 ビットの全組と両方の符号で `Int.gcd`・`Int.checked_gcd`・`Int.lcm`・`Int.checked_lcm` の値が仕様のモデルと一致することを証明しています。どれも小さい幅での全数検査で、128 ビットの幅は対象にしていません。

## 進め方

1. **`IntCheckedLcm` の腕で、積とフラグを `checked_integer_arithmetic` から受け取ります（`src/llvm/emitter_builtins.rs:621-636`）**
   - 宣言の登録、intrinsic の呼び出し、2 つの `extractvalue`（`:622-630`）を、`checked_integer_arithmetic` の呼び出しに替えます。`:621` の `udiv` と、`:631-636` の符号付きの検査・`integer_none_on`・`integer_some` は今のままです。

   ```text
   let q = self.value(format!("udiv {ty} {ua}, {ga}"));
   let (prod, mut invalid) = self.checked_integer_arithmetic(bits, false, "mul", &q, &ub);
   if signed {
       let neg = self.value(format!("icmp slt {ty} {prod}, 0"));
       invalid = self.value(format!("or i1 {invalid}, {neg}"));
   }
   self.integer_none_on(&result, &invalid);
   self.integer_some(&result, &instance.types[0], &prod)
   ```

   - 2 番目の引数（`signed`）は、型の符号にかかわらず `false` にします。`q` と `ub` は絶対値なので、積は符号なしで判定します。符号付きの型では、後続の `icmp slt` が、型の最大値を超えた積を `None` にします。`true` を渡すと、絶対値 `2^127`（`i128` の最小値の絶対値）を負の数として扱い、8〜64 ビットでは `smul.with.overflow` を出力して IR が変わります。
   - 8〜64 ビットでは、`checked_integer_arithmetic` が今と同じ文字列の宣言、同じ呼び出し、2 つの `extractvalue` を同じ順に出力します（`:795-807`）。IR は変わりません。修正の前後のコンパイラで、「現状」の型ごとのプログラム（8 型）の `--emit llvm` の出力が同じバイト列になることを確かめます。
   - 128 ビットでは、`Int.checked_mul` の `i128u` 版と同じ limb の形になります（`:744-779` と `:792-793`。`signed` が `false` なので、`:780-791` の符号付きの判定は出力されません）。`--backend llvm` の 128 ビットの IR も、この形に変わります。値が変わらないことは、手順 3 の `tests/integer_intrinsics.mjs` が 128 ビットの参照値で確かめます。
2. **変えないものを確かめます**
   - 翻訳器の 2 つの拒否（`crates/tsuzuri-fast-backend/src/intrinsics.rs:409-411`、`crates/tsuzuri-fast-backend/src/wasm/intrinsics.rs:1053`）と、`tests/fast_backend_ops.rs:1738` の `KNOWN_REFUSALS` は変えません。
   - `grep -rn 'mul\.with\.overflow' src` の結果に、型の幅を引数にした出力が残っていないことを確かめます。
   - `IntGcd`・`IntCheckedGcd`・`IntLcm` の腕（`:583-608`）は intrinsic を使わないので変えません。
3. **回帰テストを足します**。128 ビットを対象にする検査が、手順 1 の修正の前に失敗することを確かめます。
   - `tests/integers.rs`（`suite_numeric` の `integers` モジュール）: `checked_saturating_and_power_lowering_preserves_maybe_layout`（`:131-173`）の一覧（`:135-146`）に `"checked_gcd"` と `"checked_lcm"` を足します。`:168` の検査が、128 ビットの `checked_lcm` を対象にします。同じループに、`checked_lcm` の 8〜64 ビットで `call { i<N>, i1 } @llvm.umul.with.overflow.i<N>(` がちょうど 1 回現れることの検査を足します（native と wasm の両方）。
   - `tests/fast_backend.rs`: 新しいテストを足します。次のプログラムの `i128` を `i128u` に替えた形と合わせて 2 つを、`assumptions_and_the_compares_only_they_read_add_no_code`（`:472-492`）と同じく `llvm::emit_target(&module, Entry::Console, wasm)` で native と wasm の IR にします。IR が `mul.with.overflow.i128` を含まないことと、`backend::compile(&ir, &options(1))`・`backend::compile_wasm(&ir, 1, false)` が成功することを確かめます。

   ```text
   def run :: i128 -> i128 -> i64
   fn run left right = match Int.checked_lcm left right with | Some value -> value as i64 | None -> 0
   def main :: unit -> i32 = \() ->
       do! IO.puts (run 4 6)
       0
   ```

   - `tests/integer_intrinsics.mjs`: `operations`（`:10-14`）に `gcd`・`lcm`・`checked_gcd`・`checked_lcm` を足し、`reference` の `switch`（`:36-84`）に次の `case` を足します。4 つとも 2 引数で、`checked_` で始まる 2 つは既存の `Some`／`None` の比較（`:117`）を使うので、ほかの箇所は変えません。

   ```text
   case "gcd": case "lcm": case "checked_gcd": case "checked_lcm": {
     const magnitude = (value) => value < 0n ? -value : value;
     let g = magnitude(left), rest = magnitude(right);
     while (rest !== 0n) [g, rest] = [rest, g % rest];
     const m = left === 0n || right === 0n ? 0n : magnitude(left) / g * magnitude(right);
     return operation === "gcd" ? wrap(g) : operation === "checked_gcd" ? checked(g) : operation === "lcm" ? wrap(m) : checked(m);
   }
   ```

   - この変更で、`:138` の検査が全幅の `checked_lcm` を対象にし、値は native と wasm32 の `-O0`・`-O3` で照合されます。既存の入力（`:91-100`）には、128 ビットで積の上位 limb が 0 でない `Some` の組（`maximum - 1n` と `2n`）があります。起票時に、スイートの写しで `operations` をこの 4 つと `checked_mul` だけにし、`:138` の検査を外して実行しました。55,210 ケースが native と wasm32 の `-O0`・`-O3` で参照値と一致し、IR には `mul.with.overflow.i128` の呼び出しが 2 個（`i128` と `i128u` の `checked_lcm`）ありました。修正の前は、`:138` の検査がこの 2 個で失敗します。
   - `tests/fast_backend.mjs`: 既定のモードの `checks` に step を 1 つ足します。再現 1 と再現 2 のプログラムを `-O0` の `--backend llvm` と `--backend fast` でビルドし、`observe(execute(...))` の結果が等しいことと、標準出力が `12`・`none` の 2 行であることを確かめます。再現 3 のプログラムを `--target wasm32 -O0 --backend fast` でビルドし、import がないことと、`tz_lcm128(4n, 6n)` が `12n`、`tz_lcm128(2n ** 61n, 3n)` が `6917529027641081856n`、`tz_lcm128(0n, 5n)` が `0n`、`tz_lcm128(-4n, 6n)` が `12n` であることを確かめます。
   - `.github/workflows/targets.yml:700` は `node tests/fast_backend.mjs parity ... integer_intrinsics ...` を実行します。`operations` に足した 4 つの関数は、この実行で fast バックエンドの native と wasm32 でも参照値と照合されます。
4. **`docs/language.md` の「整数 API」の表に、NC01 が追加した 6 関数の行を足します**
   - `docs/language.md` 6304〜6319 行目の表には `gcd`・`lcm`・`checked_gcd`・`checked_lcm`・`div_floor`・`rem_floor` の行がなく、`docs/language.md` でこの 6 関数に触れるのは 1224 行目（定数評価の trap の表の `Int.div_floor`・`Int.rem_floor`）だけです。利用者向けリファレンス（`tsuzuri-docs` の `docs/stdlib/numeric/int.md` 45〜50 行目）には 6 関数の行があります。
   - `docs/language/06-numerics-recursion-abi.md` の表の `widening_mul` の行（241 行目）の後に、次の 3 行を足し、`node scripts/gen-docs.mjs` で `docs/language.md` を作り直します。内容は `int.md` 45〜50 行目と NC01 の 80〜82 行目に合わせます。

   ```text
   | `gcd`／`lcm` | 引数の絶対値の最大公約数・最小公倍数（`gcd 0 0` は `0`、いずれかの引数が `0` の `lcm` は `0`）。数学上の結果が入力型に収まらない場合（符号付き最小値どうしの `gcd`、符号付き最小値と `0` の `gcd`、`lcm` の溢れ）は同幅で折り返す |
   | `checked_gcd`／`checked_lcm` | `gcd`・`lcm` の数学上の結果が入力型に収まれば `Some`、収まらなければ `None`（いずれかの引数が `0` の `checked_lcm` は `Some 0`） |
   | `div_floor`／`rem_floor` | 負の無限大方向へ丸める床除算と、その剰余（除数と同じ符号または `0`）。ゼロ除算と `MIN / -1`・`MIN % -1` は `/`・`%` と同じくトラップ |
   ```

   - `docs/architecture.md` 1204 行目は、修正後の `Int.checked_lcm` にも当てはまるので変えません。`tsuzuri-docs` は変えません。プルリクエストの説明に、`tsuzuri-docs` に更新するページがないことを書きます。
5. **T2 の検証を実行します**（`AGENTS.md` の Verification）。

## 受け入れ条件

- [ ] 再現 1 と再現 2 のプログラムで、`tsuzuri run Main.tz -O0 --backend fast` が `12` と `none` を出力し、終了コード 0 で終わります。
- [ ] 再現 1 と再現 2 のプログラムで、`tsuzuri run Main.tz -O0 --backend llvm`、`tsuzuri run Main.tz -O3 --backend llvm`、`tsuzuri run Main.tz -O0` が `12` と `none` を出力し、終了コード 0 で終わります。
- [ ] テストランナーのプログラムで、`tsuzuri test Main.tz --backend fast` が `2 passed; 0 failed; 0 ignored` を出力し、終了コード 0 で終わります。
- [ ] 再現 3 のプログラムで、`tsuzuri build Main.tz --target wasm32 -O0 --backend fast -o lcm.wasm` が終了コード 0 で終わり、再現 3 の `node -e` のコマンドが `[]` と `12n 6917529027641081856n 0n 12n` を出力します。
- [ ] 型ごとのプログラムで、`tsuzuri build Main.tz --emit llvm -o out.ll` の後の `grep -c 'call .*mul\.with\.overflow' out.ll` が、`i128` と `i128u` では 0、ほかの 8 型では 1 です。`--target wasm32` を付けても同じです。
- [ ] 再現 1 のプログラムで、`TSUZURI_TIME_PASSES=1 tsuzuri build Main.tz -O0 --no-cache -o lcm` が出力する JSON に `tool.backend.fast` の段があります（macOS arm64 で確認します）。
- [ ] `tests/integers.rs` の一覧に `checked_gcd` と `checked_lcm` があり、`cargo nextest run --locked --test suite_numeric integers` が通ります。
- [ ] `tests/fast_backend.rs` に「進め方」3 のテストがあり、`cargo nextest run --locked --test fast_backend` が通ります。
- [ ] `tests/integer_intrinsics.mjs` の `operations` に `gcd`・`lcm`・`checked_gcd`・`checked_lcm` があり、`node tests/integer_intrinsics.mjs target/debug/tsuzuri` が通ります。
- [ ] `node tests/fast_backend.mjs target/debug/tsuzuri` が通り、「進め方」3 の step の `ok` の行を出力します。
- [ ] `TSUZURI_BIN="$PWD/target/debug/tsuzuri" TSUZURI_FAST_CC="$PWD/target/debug/tz-fast-cc" node tests/fast_backend.mjs parity integer_intrinsics` が `integer_intrinsics: pass` を出力し、128 ビットの積を理由にした `fallback` の行を出力しません。
- [ ] `docs/language.md` の「整数 API」の表に「進め方」4 の 3 行があり、`node scripts/gen-docs.mjs --check` と `node scripts/check-cli-docs.mjs` が通ります。
- [ ] `cargo nextest run --locked --workspace` が通ります。

## 対象外

- fast バックエンドの翻訳器（Cranelift と wasm32）に、128 ビットの `smul.with.overflow`・`umul.with.overflow` の翻訳を足すことは扱いません。コンパイラがこの intrinsic を出力しない規則（D04）に合わせます。
- 128 ビットの `Int.checked_lcm` の実行速度は測定しません。積の判定は `Int.checked_mul` と同じ IR になります。
- `Int.div_floor` と `Int.rem_floor` を `tests/integer_intrinsics.mjs` の `operations` に足すことは扱いません。この 2 つは乗算のオーバーフロー判定を使わず、トラップする入力（除数 0、符号付きの最小値と `-1`）を除く処理が要ります。
- `i128`・`i128u` のリテラルの `match` が、native AArch64 の `-O0` で違う腕を選ぶ欠陥は、[GA75](_completed/GA75-match-i128-switch-wrong-arm-at-o0-aarch64.md) で扱います。
- `docs/language.md` の数値の章と `docs/architecture.md` が `TSUZURI_RANGE_FLAGS` の既定値を古いまま書いている不一致は、[GA88](GA88-docs-mismatches-range-flags-generics-example-const-callable.md) で扱います。GA88 もこのチケットの手順 4 と同じ `docs/language/06-numerics-recursion-abi.md` を編集します。
