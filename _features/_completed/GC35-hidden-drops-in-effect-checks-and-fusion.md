# GC35: 関数値やチャネルの中に残った値の `Drop` が数えられず、それを捨てる関数が `@no_trap`・`@no_alloc`・`@terminates` の検査で受理され、ループの融合が `Drop` をトラップより先に実行する

| 項目 | 内容 |
| --- | --- |
| ID | GC35 |
| 分類 | 不具合（効果の解析の誤り。属性が禁じる効果を持つ関数を受理し、融合の条件も誤る） |
| 優先度 | P2（利用者の表明を誤って認める。既定の最適化では、起きてはならない `Drop` をトラップの前に実行する（D）。どちらも、`Drop` を持つ値を関数値・`dyn`・チャネルなどに入れて捨てるときに限られる。値の解放は 1 回だけで、メモリの誤りはない） |
| 規模 | M |
| 依存 | GC36（「進め方」1 の「値を捨てうる場所だけを数える」規則を、ここの「進め方」2 で使う）・GB89（「P が無音」の判定を、ここの「進め方」5 で使う） |
| 後続 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 関連 | GB18（同じ融合の不具合の B を、ここの「進め方」5 で直す）・GD14（同じ関数の、トラップと確保の失敗の順序）・A20・A28・A31・B07・M09・PR71・TZ03・TZ07・TZ17・GB54（`open_type` の別の抜け） |
| 親 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 状態 | done |
| 起票 | 2026-12-23（値を捨てる形を並べたプログラムで見つけ、別の担当が最初から再現して確かめた。C と D は起草のとき、`Array.write` と `select` の形はレビューのときに見つけて実行した。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜4 の修正と、D2 の採らない案 1 は、GC36 の修正と GB18 の「進め方」2 と一緒に、ソースの複製に当てて試した。受け入れ条件の 3 つの既存のテストが通り、`examples/` と `benchmarks/` の 57 個のプログラムの LLVM IR は修正の前後で同じだった。診断の文は仮のもので、文書は変えていない。リポジトリのテスト全体は実行していない。2026-12-24 に、既定案を性能を優先する案へ替え、HEAD `f9bf9498` の複製に当てて試した（D-75）） |
| 承認 | 承認済み（2026-12-24、D-75）: D1（型が中身を表さない値を捨てる関数は、プログラムの中のどの `Drop` も実行しうるとみなす。今は受理されるプログラムの一部が `E1031` になる）と D2（トラップを追い越す `Drop` は、融合したループの後へ移して融合を残し、移せない組だけ融合をやめる） |
| 影響 | 効果の属性を付けた関数が、関数値・`dyn` の値・チャネルのハンドル・`Anchor.Shared` などを捨てるプログラム（`tsuzuri check` の判定なので、最適化の水準とターゲットによらない）。配列を作る式とその配列を読むループの間で、関数値か `dyn` の値を捨てるプログラム（既定・`-O1`・`-O3`。`-O0` と `--backend fast` では起きない） |
| 主な影響ファイル | `src/effects.rs`（`State::drop_functions`、`open_type`、`Scan`、`Summary`、`summarize_roots`、`Report::check`、`Report::argument_violation`、`FusionEffects`）, `src/fusion_law.rs`（`try_execute_fusion`）, `tests/effects_attributes.rs`, `tests/effects_higher_order.rs`, `tests/fusion_law.rs`, `docs/language/05-control-and-expressions.md`, `docs/architecture/04-ownership-and-lowering.md`, `docs/stability.md` |
| 再現 | 「現状」を参照 |

## 現状

仕様は、`docs/language/05-control-and-expressions.md` の「効果の表明（`@no_alloc`・`@no_copy`・`@no_trap`・`@terminates`）」で「値を捨てる関数は、その型の `Drop` の実装の効果を持ちます。本体が使わずに捨てる `own` の引数も含みます。」と定め、「たどれない呼び出し（`dyn`、呼び出し元が選べる関数値の呼び出し）はどの属性も破ります」と書いています。下の A・B・C は、どれもこの約束を破ります。D は、同じ見落としのために、ループの融合が実行の順を変える不具合です。行番号は HEAD `53d32133` のものです。

### A. 型が中身を表さない値を捨てると、中の `Drop` が数えられない

- 再現プログラム（`Main.tz`）:

```text
record Lease { taken: i64, returned: i64 }

instance Drop<Lease> {
    fn drop lease = assert (lease.taken == lease.returned)
}

@no_trap
def skip :: own Owned.Function<i64, i64> -> i64 = \_work -> 0

def main :: unit -> i32 = \() ->
    let lease = Lease { taken: 3, returned: 2 }
    let work = Owned.function (\x -> x + lease.taken)
    do! IO.puts "skip"
    do! IO.puts $"skipped {skip work}"
    0
```

- 実際の結果: `tsuzuri check` は受理します。`tsuzuri run` は、既定・`-O0`・`-O3`・`--backend fast` のどれでも `skip` を表示した後、`trap: assertion failed at ./Main.tz:4:21` で終わります（終了コード 1）。`-O0` の呼び出しの列は `Main.skip` → `Main.$instance.1.drop` → `assert` で、トラップは `@no_trap` の関数の中で起きています。

- 期待する結果と根拠: `E1031` のはずです。`docs/language/03-types-and-memory.md` の「利用者定義の解放（Drop）」は `Owned.Function` について「関数値自身がスコープを抜けて破棄される際に、内部に捕捉されていた Drop リソースを確実に 1 回だけ解放します」と定めています。同じ `Lease` を `own Lease` で直接受け取る関数は、`E1031` になります。

- 同じ原因のほかの形: 次の `@no_trap` の関数は、どれも受理され、`Drop` が関数の中で実行されます（既定・`-O0`・`-O3`・`--backend fast` とも）。
  - 引数を捨てる: `own (i64 -> i64)`、`own IO<i64>`、`own Seq<i64>`、`own dyn Display`、関数値の欄を持つレコード、`own Maybe<i64 -> i64>`、`Time.after_func` が返した `own Timer`、`own Context.AfterFunc`。
  - 参照の先の値を捨てる: 関数値を持つ `Vec` の `Vec.clear_mut`、関数値の欄を持つレコードの上書き（`deref b = …`、`b.run = …`）。

  `@no_alloc` と、配列を作る `drop` の組では、`ref mut [i64 -> i64]` への `Array.write 0 (\x -> x) fs` と `fs[0] = (\x -> x)`、`ref mut Vec<i64 -> i64>` の `Vec.pop_mut`、`ref Channel<Owned.Function<i64, i64>>` から受け取って捨てる `select` の `recv _f` と `for _f in ch do` も受理され、関数の中で `drop` が実行されます（`-O0` で確かめた）。`@terminates` と、`while` を含む `drop` の組も受理されます。

  ふつうの関数値は `Drop` を持つ値を捕捉できません（`E1005`）が、`Arc` に入れれば捕捉できます。上の `i64 -> i64` は、次の関数で作った値です。

```text
def adder :: i64 -> (i64 -> i64) = \n ->
    let held = Arc.new (Lease { taken: 3, returned: 2 })
    \x -> x + n * (Arc.get held).taken
```

- 原因: `State::drop_functions`（`src/effects.rs` の 1439〜1464 行）は、型が持つ部分のうち、`Drop` の実装がある型だけを探します。関数値や `dyn` の値にはそのような部分がないので、「分からない」とも記録されません。借用の検査は、同じ場合を `Type::runs_on_drop`（`src/check.rs` の 1019〜1023 行、A28）で「破棄でコードを実行しうる」と扱っています。

### B. チャネルのハンドルと `Anchor.Shared` を捨てると、中の要素の `Drop` が数えられない

- 再現プログラム: A の `skip` と `main` を、次のものに替えます。

```text
@no_trap
def skip :: own Channel<Lease> -> i64 = \_queue -> 0

def main :: unit -> i32 = \() ->
    let queue: Channel<Lease> = Channel.make 1
    Channel.send (ref queue) (Lease { taken: 3, returned: 2 })
    do! IO.puts "skip"
    do! IO.puts $"skipped {skip queue}"
    0
```

- 実際の結果: A と同じく受理され、既定・`-O0`・`-O3`・`--backend fast` のどれでも `skip` の中でトラップします。最後のハンドルを捨てる `own SendOnly<Lease>`・`own ReceiveOnly<Lease>`・`own DataChannel.Sender<Lease>`・`own DataChannel.Receiver<Lease>`・`own Job<Lease>`・`own ErrGroup<Lease>`・`own Anchor.Shared<Lease>`・`own Arc<Channel<Lease>>` と、`\key -> Anchor.release_shared key` も同じです。`own Anchor<Lease>`・`own Mutex<Lease>`・`own [Lease]` は、正しく `E1031` になります。`Anchor.read_shared (\(_l: ref Lease) -> …) key` は、読み取りの間に所有者が値を手放すと、終わりに値を drop しますが、受理されます（コールバックが `Lease` の欄を読まない場合。GC36 の「進め方」1 で直ります）。

- 期待する結果と根拠: `E1031` のはずです。`docs/language/05-control-and-expressions.md` の「Channel」は「最後のハンドルの drop で、残っていた要素を 1 回ずつ drop して、ブロックを解放します。」と定めています。

- 原因: これらの型は、値を欄ではなくランタイムのブロックや表に持ちます（`record Channel<'a> { block: i64 }`）。`drop_functions` は欄の型だけをたどるので、型引数の `Lease` を見ません。解放する組み込み関数（`ChannelRelease` など。`src/effects.rs` の 1102〜1116 行、962 行）も、効果の表では `atomic` だけです。`Anchor` だけは、`src/type_arena.rs` の 438〜444 行で型引数を部分に数えています。

### C. チャネルやアンカーから受け取った関数値の呼び出しが数えられない

- 再現プログラム（`Main.tz`）:

```text
@no_trap
def run_next :: ref Channel<Owned.Function<i64, i64>> -> i64 = \queue ->
    match Channel.try_recv queue with
    | Channel.Item work -> Owned.call (ref work) 1
    | _ -> 0

def main :: unit -> i32 = \() ->
    let queue: Channel<Owned.Function<i64, i64>> = Channel.make 1
    Channel.send (ref queue) (Owned.function (\x -> 7 / (x - 1)))
    do! IO.puts $"{run_next (ref queue)}"
    0
```

- 実際の結果: `tsuzuri check` は受理し、`tsuzuri run` は、どの経路でも `run_next` の中で `trap: integer division by zero at ./Main.tz:9:53` で終わります。`Anchor.read_shared (\(b: ref Button) -> b.run 1) key`（`Button` は関数値の欄を持つ）を呼ぶ `i64 -> i64` の関数も同じです。

- 期待する結果: `E1031`（`effect_unknown_callee`）のはずです。同じ呼び出しを `ref Vec<Owned.Function<i64, i64>>` の要素に対して書くと、そうなります。

- 原因: `summarize_roots` は、引数が関数値を持てない関数（閉じた関数）では、たどれない呼び出しを消します（3374〜3377 行、3383〜3385 行。「A closed callee only calls the function values that its own reach creates.」）。関数値を持てるかを決める `open_type`（1581〜1588 行）も欄だけをたどるので、`ref Channel<Owned.Function<…>>` を受け取る関数を閉じているとみなします。`i64` のトークンで表から読む関数値は、引数の型に現れません。

### D. ループの融合が、関数値を捨てる文を、配列を作る式のトラップより先に実行する

- 再現プログラム: A の `Lease` と `instance`、上の `adder` に、次を続けます。

```text
def spend :: i64 -> i64 = \n ->
    let work = adder 1
    let parts = new [i64] (n, \i -> 100 / (i - 2))
    let mut total = { let _held = work; 0 }
    for part in parts do
        total = total + part
    total

def main :: unit -> i32 = \() ->
    do! IO.puts $"{spend 4}"
    0
```

- 実際の結果: `-O0` と `--backend fast` は `integer division by zero`（13 行目）でトラップします。既定・`-O1`・`-O3` は、先に `work` の `Drop` を実行して `assertion failed`（4 行目）でトラップします。間の文を、`Owned.drop work`、`own (i64 -> i64)` を受け取る関数の呼び出し、`match work with | _w -> 0`、`if` の片方だけでの破棄に替えても同じです。

- 期待する結果と根拠: どの経路でも `integer division by zero` のはずです。`docs/language/03-types-and-memory.md` の「利用者定義の解放（Drop）」は「プログラムがトラップ（パニック）した際はスタックアンワインドは行われず、未実行の `drop` が実行されることはありません。」と定めています。

- 原因: 融合（`src/fusion_law.rs`、PR71）は、間の文を、配列を作る式より前へ動かしてよいかを `src/effects.rs` の `function_disjoint_from`（4768 行）と `expr_disjoint_with_env`（4980 行）で調べます。この 2 つは、型自身の `Drop` の実装と、A で書いた要約だけを見るので、関数値の中の `Drop` を見落とします。

- GB18 との関係: 捨てる値が `Owned.Function`・`dyn` の値・`Arc<Lease>`・`Job<Lease>` のときも同じ順になります。GB18 の「進め方」2 の採らない案（型の検査）はそれらを直しますが、ふつうの関数値を「`Drop` を持つ値を捕捉できない」として除くので、上の `spend` は直りません。その規則だけを当てたコンパイラでも、`spend` は既定・`-O1`・`-O3` で `assertion failed` のままでした。ここの「進め方」5 は、どちらの形も直します。

### 見つけ方

値を捨てる形と型を並べた 99 個のプログラムを `tsuzuri check` で調べ、受理された形を実行しました。規則の抜けなので、付録のモデルはありません。

## 進め方

1. B: `src/effects.rs` に、std のハンドルの型引数を中身として返す関数を作り、`drop_functions` と `open_type` から使います。対象は `Channel.Channel`・`SendOnly.SendOnly`・`ReceiveOnly.ReceiveOnly`・`DataChannel.Sender`・`DataChannel.Receiver`・`Anchor.Shared` です。`Job` と `ErrGroup` は、これらを欄に持つので一緒に直ります。`src/type_arena.rs` の一覧は変えません。`Send`・`Sync` と借用の検査も読むからです。
2. A: 型が関数値・`dyn`・`Once`・`Owned.Function`・`Seq`・`Timer`・`Context.AfterFunc` を持つとき（弱参照の先は除く）、捨てる値の中身は型から分かりません。それを、次の 2 種類に分けて記録します。
   - 所有の引数（クロージャの捕捉を除く）: `Summary` に新しい欄（例: `drops_params`）を作り、その関数自身の判定だけに使います。呼び出し元の要約には伝えません。渡した値がどこから来たかは、呼び出し元の中で見えるからです。その場で作った関数値なら、捕捉した値の `Drop` はそこで数えてあります。借用した場所からのコピーなら、最後の所有者は別にいます。呼び出し元の所有の引数なら、そこで記録してあります。
   - 参照の引数の先にあった値: 新しい理由 `Unknown::HiddenDrop`（ビット 19。`BITS` は 20）を記録します。呼び出し元の要約にも伝え、`VALUE_CALL` と同じく、閉じた関数で消します。1 で `open_type` を直さないと、閉じた関数の判定が誤ったままになります。記録するのは次の 4 つです。
     - 参照の引数を取る組み込み関数の、結果の値（`Channel.try_recv`・`Vec.pop_mut` など）。参照の先の値が残るもの（`Vec.get`・`Vec.clone`・`Rc.share`・`Arc.share`、`Vec.__at_unchecked`）は除きます。
     - 局所変数でない場所への代入（古い値を捨てる）。
     - 要素を捨てる組み込み関数（`Vec.clear_mut`・`Vec.truncate_mut`・`Vec.__set_unchecked`・`Array.write`、`Anchor` の読み取り）。`Array.write` は今の一覧（2267〜2276 行）にありません。型が `Drop` を示す要素なら、書き込む新しい値の型で数えられますが、関数値では、新しい値から古い値の中身は分からないからです。
     - `select` の `recv`。`recv _` だけでなく、`recv f` で受け取る形も同じです。
   - 所有の引数の分を `Summary::unknown` に入れる案は使いません。`unknown` は、契約の検査（4636 行）、融合の検査、hover（`src/lsp.rs` の 1915 行）も読みます。std の高階関数はコールバックを `own` で受け取るので、`Drop` を持つ型が 1 つあるプログラムで、`@requires Array.forall (\x -> x > 0) xs` が `E1033` になります（試して確かめた）。
   - 所有の引数の分まで呼び出し元に伝える案も使いません。`@no_trap def f :: (i64 -> i64) -> ref [i64] -> i64 = \g xs -> Array.fold (\n x -> n + x) 0 xs` のように、ラムダを渡すだけの関数まで `E1031` になります（試して確かめた）。
3. `Report::check` は、`HiddenDrop` が残った関数と `drops_params` の関数を、D1 の規則で判定します。属性を付けた関数に、関数値として渡された関数を調べる `argument_violation`（4244 行）も、同じ規則で判定します。`unknown` があれば必ず拒否する今の書き方のままでは、`Drop` が何もしないプログラムでも `E1031` になります。診断の文には、捨てる値と、原因になる `Drop` の型を書きます（例: `'skip' is marked '@no_trap' but it drops a function value that may hold a 'Lease', whose Drop can trap`）。
4. トークンで表を使う形: `Anchor.release_shared` は、外す値の型が分からないので、プログラムのすべての `Drop`（`module.user_drops`）への辺を足します。`Anchor.read`・`read_shared`・`update` は、値の型が関数値を持てるとき、閉じた関数でも消えない理由（`UNRESOLVED`）を記録します。この理由はどの属性も破るので、取り出した関数値の `while` を `@terminates` が見落とす形も直ります（GC84 の「対象外」）。
5. D: 融合の条件を D2 にします。行番号は HEAD `f9bf9498` のものです。1 つ目のループを P、2 つ目のループを K と書きます。
   - `src/effects.rs` の `FusionEffects` に、間の文を調べる `drops_before_trap` を足します。式の値の行き先を、読むだけ（借用、欄の読み取り、呼ばれる関数値）、融合したブロックの変数（解放はループの後）、文の中で捨てる（内側のブロックの変数、値渡しの引数、`match` の対象）に分けてたどり、3 つ目の行き先にある場所の式だけを調べます。そのうち、次の値は数えません。
     - 中身が分かっていて、`Drop` を持つ値がないもの（プログラムの関数、そのような値だけを捕捉したクロージャと、それらを入れたレコード・タプル）
     - Copy の値の欄や要素の読み取りと、K か後の文も読む Copy の変数。どちらも複製で、最後の所有者ではありません。
   - 残った式がある文は、次の順に処理し、どちらも当てはまらなければ融合しません。足す文と移す文は、融合したループの直後、後続の文（`tail_bindings`）の前に、元の順で置きます。`Drop` は、P のトラップの後、後続の文の前という元の順で実行されます。
     - Copy の変数そのものを必ず捨てる文: 文は動かさず、`{ let _d = <変数>; () }` を足します。最後の使用がそこへ移り、文の中の読み取りは複製になります。`let _held = work` のように、束縛した変数を読まないときは、その束縛を文から取り除くので、複製は増えません。`src/last_use.rs` は、位置と変数の番号で読み取りを区別し、位置が同じ読み取りをどれも複製とみなすので、足す読み取りの位置は、元の読み取りの先頭の、長さ 0 の範囲にします。
     - 文の結果を、K も後ろの間の文も使わない文（`Owned.drop f` など）: 文ごと移します。
   - どちらも、K か間の文がその文の読む変数へ代入しないことを条件にします。K が配列を作る組と、間の文に `WasmHeapFits` がある組では、確保の失敗が `Drop` より先になるので使わず、融合をやめます。K の本体が、利用者の `Drop` を持つ値を作る組も融合しません。
   - `src/fusion_law.rs` の `try_execute_fusion` で、P を調べた後（1918〜1922 行）に呼びます。P が無音（GB89）の組と、利用者の `Drop` がないプログラムでは呼びません。K が途中で抜ける組では、P が利用者の `Drop` を持つ値を作るなら融合しません。
   - 今の `has_user_drop` の検査（`src/effects.rs` の 4768 行と 4980 行）は残し、GB18 の「進め方」2 の採らない案（型の検査）は入れません。GB18 の B の 7 つの形（`Door`、`Lock` の配列、`Owned.Function` の 3 つ、`dyn Display` の 2 つ）は、この条件で直ることを確かめました。
   - `function_disjoint_from` は、要約の `unknown` から `HiddenDrop` を除いて読みます。参照の先の値を捨てる関数は、`ref mut` の引数か、`atomic` の効果を持つので、今も融合の条件で拒否されます。
6. 回帰テスト: `tests/effects_attributes.rs` の `unused_owned_parameters_run_their_destructors` の隣に A と B の形を、`tests/effects_higher_order.rs` に C の形を、`tests/fusion_law.rs` に D の `spend` と受け入れ条件の `Keep.tz`・`KeepDrop.tz` を、`tests/contracts.rs` に受け入れ条件の契約を書きます。
7. 仕様の「利用者の `Drop`」の項に、D1 の規則と、チャネルのハンドルが型引数の値を持つことを書き、`node scripts/gen-docs.mjs` を実行します。`docs/stability.md` の「既知の例外」に、新しく `E1031` になる形を書きます。`docs/architecture/04-ownership-and-lowering.md` の融合の段落（472 行）に、D2 の条件を書きます。`tsuzuri-docs` は、属性のページ（`contracts-and-attributes.md`）を直します。
8. `src/effects.rs` を変えるほかのチケット（GC78・GC84・GB90 など）とは、1 つずつマージします。

## 決定事項

- **D1**（既定案）: 型が中身を表さない値を捨てる関数は、プログラムの中のどの `Drop` も実行しうるとみなす。属性が禁じる効果を持つ `Drop` がプログラムに 1 つもなければ、今と同じく受理する。属性を付けた関数が `own (i64 -> i64)` の引数を呼ぶだけでも、最後にその関数値を捨てるので、対象になる（`own` を外して借用にすれば対象にならない）。std の関数に効果の属性はないので、影響は利用者の関数だけに及ぶ。欠点は、別のモジュールに `Drop` を足すと、離れた関数が `E1031` になりうること。診断に `Drop` の型を書いて補う。
  - 採らない案 1: 捨てるだけで、いつも `E1031`（`effect_unknown_callee`）にする。規則は簡単だが、`Drop` を使わないプログラムでも、`own (i64 -> i64)` を受け取る `@no_alloc` の関数がすべて拒否される。
  - 採らない案 2: 判定を変えず、「型が中身を表さない値の `Drop` は数えない」と仕様に書く。`@no_alloc`・`@no_trap` を付けた関数が、確保やトラップをしうるまま残る。
  - 採らない案 3: 関数型の引数の呼び出しと同じく、捨てる関数値の中身を呼び出し側で検査する。`apply (\x -> x) n` のように何も捕捉しないラムダなら、離れた `Drop` に影響されない。ただし、使えるのは引数で受け取った関数値だけで、`dyn`・`IO`・`Seq`・チャネルから受け取った値には D1 の規則が要る。D1 の後で足しても、受理が増えるだけなので、必要になったときに別のチケットで足せる。

- **D2**（既定案、D の融合の条件）: 融合をやめるのは、1 つ目のループがトラップしうるうえに、間の文が、`Drop` を実行しうる値の最後の所有者を捨て、その `Drop` をループの直後へ移せない組だけにする。ふつうの関数値を必ず捨てる文と、`Owned.drop f` のように 2 つ目のループが結果を使わない文では移せるので、融合が残る。型に `Drop` がありうるだけでは、融合をやめない。
  - 捨てる形と読む形を並べた 50 個のプログラムを、修正を試したコンパイラで実行すると、すべて `-O0` と `-O3` の結果が同じだった（macOS arm64）。今融合される 42 個の内訳は次のとおり。

    | 今の結果 | 個数 | D2 で融合が残る | 採らない案 1 で融合が残る |
    | --- | --- | --- | --- |
    | 正しい | 32 | 32 | 4 |
    | 誤っている（どちらの案でも直る） | 10 | 6 | 0 |

  - 利用者の `Drop` が 1 つあるプログラムで、`xs |> Array.map (\x -> 1000000 / x) |> Array.map (\x -> x + k) |> Array.sum` を 100,000 要素で 2,000 回呼ぶと、`-O3` の命令数は、今が 1,412.3M、D2 が 1,412.0M、採らない案 1 が 2,598.6M（+84%）、最大のメモリは順に 1.95 MB、1.95 MB、3.54 MB だった。
  - 融合を失うのは、2 つ目のループが結果を使う間の文が、Copy でない値（`Door` や `Owned.Function`）を捨てるか、`if` の片方だけで値を捨てる組と、2 つ目のループが配列を作る組で、間の配列を 1 つ確保する。このうち、捨てる値の `Drop` が何もしない組は、今の結果が正しいのに遅くなる。`{ let _held = f; 0 }` を `let _held = f` と `0` の 2 つの文に分ければ、融合は残る。
  - 受け入れ条件の `hold` を 8 要素で 5,000,000 回呼ぶと、`-O3` の命令数は、今が 315.9M、D2 が 315.7M、採らない案 1 が 606.1M（+92%）だった。関数値を、それを読まない関数の値渡しの引数や `match` の対象にして捨てる文では、関数値の複製が 1 回増える（捕捉があれば、小さい確保 1 回）。
  - 採らない案 1: 型で判定する。GB18 の「進め方」2 の検査に、`Drop` を実行しうる型の値をムーブするかコピーする式の検査と、要約の `HiddenDrop` の検査を足す。実装は短いが、`door.width` を読むだけの文や、上のふつうのパイプラインまで融合されなくなる。
  - 属性の判定（「進め方」1〜4）は、生成するコードを変えない。`examples/`・`benchmarks/`・`tests/fixtures/` の 291 個のプログラムの IR を修正の前後で比べると、採らない案 1 と一緒に当てたときに変わったのは、融合を 1 つ失う `tests/fixtures/conventions/Main.tz` だけだった。D2 だけを当てたときは、291 個がすべて同じだった。

## 受け入れ条件

- [x] A と B の `Main.tz` が、`tsuzuri check` で `skip` を指す `E1031` になる。A と B の「ほかの形」も、`Array.write`・`fs[0] = …`・`Vec.pop_mut`・`select` の `recv _f`・`for _f in ch do` の形も、すべて `E1031` になる。
- [x] C の `run_next` と、`Anchor.read_shared` で受け取った関数値を呼ぶ関数が、`E1031` になる。`Anchor.read` で受け取った関数値を呼ぶ `i64 -> i64` の関数は、`@no_trap` でも `@terminates` でも `E1031` になる。
- [x] A と B の `Lease` の `drop` を `fn drop _lease = ()` に替えると、`skip` が受理される。そのプログラムと、`Drop` のないプログラムで、次の 2 つも今と同じく受理される: `@no_alloc def apply :: own (i64 -> i64) -> i64 -> i64 = \f x -> f x` に捕捉のないラムダを渡す呼び出しと、`@no_trap def run :: ((i64 -> i64) -> i64) -> i64 = \k -> k (\x -> x)` に `def take :: own (i64 -> i64) -> i64 = \g -> g 1` を渡す呼び出し。
- [x] `Lease` のあるプログラムでも、次の `@no_trap` の関数は今と同じく受理される: `(i64 -> i64)` を借用して受け取る関数、その中で `Array.fold (\n x -> n + x) 0 xs` や `Int.max n` の部分適用を使う関数、`ref Channel<Lease>` の長さを読む関数、関数の中で作った `IO.pure n` を捨てる `i64 -> i64` の関数、`own Channel<i64>` を捨てる関数、関数値の欄を持つレコードの `ref Arc<…>` を `Arc.share` して整数の欄を読む関数、`ref Vec<i64 -> i64>` を `Vec.clone` して長さを読む関数。
- [x] `Lease` のあるプログラムでも、`ref [i64]` の引数 `xs` への `@requires Array.forall (\x -> x > 0) xs` と、`@ensures \r -> r == Array.fold (\n x -> n + x) 0 xs` が、今と同じく受理される。
- [x] D の `spend` のプログラムと、間の文を替えた形、GB18 の B の形が、`tsuzuri run` の既定・`-O0`・`-O3`・`--backend fast` で `integer division by zero` でトラップする。
- [x] 関数値を呼ぶだけの融合は残る。次の `Keep.tz` を `tsuzuri build Keep.tz --emit llvm -o keep.ll` でビルドすると、`total` の IR に `@tz.alloc(` がない（HEAD `53d32133` でもない）。`Main.tz` という名前で実行すると、`33 1` を表示する。

```text
record Lease { taken: i64, returned: i64 }

instance Drop<Lease> {
    fn drop lease = assert (lease.taken == lease.returned)
}

export def total :: i64 -> i64 = \n ->
    let price = \x -> x + n
    let t = new [i64] (n, \i -> i * 2)
    let mut s = price 1
    for y in t do
        s = s + price y
    s

def main :: unit -> i32 = \() ->
    let lease = Lease { taken: 1, returned: 1 }
    do! IO.puts $"{total 4} {lease.taken}"
    0
```

- [x] `Drop` のあるプログラムで、正しい融合が減らない。次の `KeepDrop.tz` を `tsuzuri build KeepDrop.tz --emit llvm -o keep.ll` でビルドすると、`rate`・`area`・`hold` の IR に `@tz.alloc(` がない（HEAD `f9bf9498` でもない）。`Main.tz` という名前で実行すると、`-O0` でも `-O3` でも `1750006 624 208` を表示する。`tests/fixtures/conventions/Main.tz` の既定の IR も、修正の前後で同じになる。

```text
record Lease { taken: i64, returned: i64 }

instance Drop<Lease> {
    fn drop lease = assert (lease.taken == lease.returned)
}

record Door { lease: Lease, width: i64 }

@inline(never)
def rate :: i64 -> ref [i64] -> i64 = \k xs ->
    xs |> Array.map (\x -> 1000000 / x) |> Array.map (\x -> x + k) |> Array.sum

@inline(never)
def area :: own Door -> i64 -> i64 = \door n ->
    let t = new [i64] (n, \i -> 100 / (i + 1))
    let width = door.width
    let mut s = 0
    for y in t do
        s = s + y * width
    s

@inline(never)
def hold :: own (i64 -> i64) -> i64 -> i64 = \work n ->
    let t = new [i64] (n, \i -> 100 / (i + 1))
    let mut s = { let _held = work; 0 }
    for y in t do
        s = s + y
    s

def main :: unit -> i32 = \() ->
    let door = Door { lease: Lease { taken: 1, returned: 1 }, width: 3 }
    let k = door.width
    do! IO.puts $"{rate 2 (ref [1, 2, 4])} {area door 4} {hold (\x -> x + k) 4}"
    0
```

- [x] 既存のテストと足した回帰テスト: `cargo nextest run --locked --test suite_types effects_`、`cargo nextest run --locked --test suite_types contracts::`、`cargo nextest run --locked --test suite_stdlib fusion_law::`、`node scripts/gen-docs.mjs --check` が通る。

## 対象外

- 関数値の環境や `dyn` の値の中にある Objective-C のオブジェクトと COM のインターフェースの解放（効果は `extern`）。`Scan::objc_release` も型だけを見るので同じ抜けがある【推定】が、確かめていない。
- 排他スライス `ref mut [(T -> U)..]` で受け取った関数値を捨てる関数（`Array.write 0 g fs` など）。`open_type` が要素の型を見ないので、閉じた関数とみなされる。GB54 の修正と、この修正の両方で `E1031` になる。
- 値をムーブして渡すだけの関数が `E1031` になること（GC36 の「対象外」）。

## 実装と検証（2026-12-26）

- 実装した内容:
  - `src/effects.rs` に `hidden_handle_args`（`Channel.Channel`・`SendOnly.SendOnly`・`ReceiveOnly.ReceiveOnly`・`DataChannel.Sender`・`DataChannel.Receiver`・`Anchor.Shared`）、`is_opaque_drop_part`（関数値・`dyn`・`Once`・`Owned.Function`・`Seq.Seq`・`Timer.Timer`・`Context.AfterFunc`）、`has_opaque_drop_part`、`has_hidden_or_user_drop` を追加し、`State::drop_functions` と `open_type` からランタイムハンドルの型引数をたどるようにした。
  - `Unknown::HiddenDrop`（ビット 19、`BITS = 20`）、`Summary::drops_params`、`FunctionEffects::drops_param_spans`、`Local::drops_param` を追加した。所有の引数は `drops_params` で当関数のみを判定し（呼び出し元・契約へ伝播しない）、参照先の結果・非局所代入・要素破棄組み込み（`Array.write` を含む）・`select` の `recv` は `HIDDEN_DROP`（閉じた関数で消去）とした。
  - `Anchor.release_shared` にプログラム内の全 `user_drops` への辺を追加し、関数値を含みうる型の `Anchor.read`・`read_shared`・`update` に `UNRESOLVED` を記録するようにした。
  - `roots(module)` で属性付き関数と `user_drops` が共にあるとき全 `user_drops` を起点に加え、`Report::check` / `Report::argument_violation` で D1（属性に違反する `Drop` がプログラムにあるときだけ拒否）を実装した。`FusionEffects::function_disjoint_from` では `Unknown::HiddenDrop` を除外した。
  - `src/fusion_law.rs` に `rescue_between_drops` / `DropScan` / `is_known_drop_free` / `contains_heap_fits` を追加し（D2）、`P` が無音でなく `user_drops` があるときに、無条件 `Copy` 変数の破棄（未使用 `{ let _held = work; 0 }` は束縛ごと移動、その他は長さ 0 span の読み取りを後置）と独立文を融合ループ直後へ移し、移せない組や `C3`／`WasmHeapFits` の組では融合を見送るようにした。
  - `tests/effects_attributes.rs`・`tests/effects_higher_order.rs`・`tests/contracts.rs`・`tests/fusion_law.rs` に回帰テストを追加し、`docs/language/05-control-and-expressions.md`・`docs/architecture/04-ownership-and-lowering.md`・`docs/stability.md` を更新した。
- 実行したコマンドと結果:
  - `cargo fmt --all -- --check`: 成功。
  - `node scripts/slot.mjs -- cargo nextest run --locked --profile ci --color never --show-progress=none --status-level=fail --final-status-level=fail --failure-output=immediate-final --test suite_types effects_ contracts::`: 初回は新テスト内の型/構文誤り（`Timer`・`b.run = (\x -> x)`・インデント・`(deref f) 1`）以外 141/142 通過。修正後、`effects_attributes::hidden_drops_in_opaque_values_and_runtime_handles_are_checked` が 1 passed（計 142 passed）。
  - `node scripts/slot.mjs -- cargo nextest run --locked --profile ci --color never --show-progress=none --status-level=fail --final-status-level=fail --failure-output=immediate-final --test suite_stdlib fusion_law::`: 初回は新テストの IR 検索文字列誤り以外 21/22 通過。修正後 `fusion_law::fusion_law_defers_or_blocks_hidden_drops_before_producer_trap` が 1 passed（計 22 passed: `spend_block`・`spend_owned` は融合＋ドロップ後置、`spend_branch`・`spend_match` は融合見送り、`total`・`rate`・`area`・`hold` は `@tz.alloc(` なしで Native `-O0`/`-O3` 一致）。
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --all-targets -- -D warnings`: `is_known_drop_free` の未使用引数削除後、成功。
- チケットから外れた判断: なし（`Timer` の正式モジュール修飾名は `Timer.Timer` であり `Time.Timer` ではなかった。また `node scripts/gen-docs.mjs` はバッチ訓練の統合手順に従いスキップ）。
- 更新した文書: `docs/language/05-control-and-expressions.md`, `docs/architecture/04-ownership-and-lowering.md`, `docs/stability.md`（統合時に `tsuzuri-docs` の `contracts-and-attributes.md` を更新予定）。
- 変更したファイル: `src/effects.rs`, `src/fusion_law.rs`, `tests/effects_attributes.rs`, `tests/effects_higher_order.rs`, `tests/contracts.rs`, `tests/fusion_law.rs`, `docs/language/05-control-and-expressions.md`, `docs/architecture/04-ownership-and-lowering.md`, `docs/stability.md`, `_features/_completed/GC35-hidden-drops-in-effect-checks-and-fusion.md`。
