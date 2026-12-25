# GC64: `match` の 1 つの腕の候補が、同じ変数を再帰共用体の違う深さに束縛すると、セルに残った値が解放されず、利用者定義の `Drop` が実行されないか、メモリが漏れる

| 項目 | 内容 |
| --- | --- |
| ID | GC64 |
| 分類 | 不具合（所有権。空になったセルだけを解放する条件の誤り） |
| 優先度 | P1（`Drop` が閉じるはずのロックやファイルが、警告もトラップもなく開いたままになり、ループではメモリが増え続ける。ただし、候補が 2 つ以上あり、同じ変数を違う深さに束縛する腕だけで起きる。メモリの破壊は、候補の 1 つが値の全体を束縛する形だけで見つかり、GC60 の `mixed` で扱う） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW16](../../_perfs/_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) |
| 関連 | PM21・PM18・B07 |
| 親 | [PW16](../../_perfs/_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。`suite_types` の `recursive_types::` と `suite_codegen` の `slot_forwarding::` は、この修正だけでも、GC60 の修正と合わせても通った。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様どおりに解放する修正で、言語の意味も文書の約束も変えない） |
| 影響 | 利用者定義の `Drop` を持たない再帰共用体（要素の型は `Drop` を持ってもよい）を `match` で分解し、候補が 2 つ以上ある腕。native の `-O0`〜`-O3`、`--backend fast`、`-g`、wasm32 |
| 主な影響ファイル | `src/llvm_recursive.rs`（`analyze_scrutinee_cfg`、`simulate_inst`）, `tests/recursive_types.rs`, `tests/fixtures/recursive_types/Main.tz`, `tests/features.mjs`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
record Job { id: i64 }
instance Drop<Job> {
    fn drop = \job ->
        do! IO.puts $"close {job.id}"
}
union Jobs =
    | Done
    | Next of Job * Jobs

def pick :: bool -> own Jobs -> i64 = \second jobs -> match (second, jobs) with
    | (false, Next (job, _rest)) | (true, Next (_, Next (job, _rest))) -> job.id
    | _ -> 0

def main :: unit -> i32 = \_ ->
    let id = pick true (Next (Job { id: 1 }, Next (Job { id: 2 }, Done)))
    do! IO.puts $"picked {id}"
    0
```

- 実際の結果: `tsuzuri run` の既定・`-O0`〜`-O3`・`-O0 -g`・`-O3 -g` と、`tsuzuri build -O0 --backend fast` の実行ファイルのどれでも、1 つ目の `Job` の `drop` が実行されません。`tsuzuri check` は警告を出しません。

```text
$ tsuzuri run Main.tz
close 2
picked 2
```

- 期待する結果と根拠: 腕を `| (false, Next (job, _rest)) -> job.id` と `| (true, Next (_, Next (job, _rest))) -> job.id` の 2 つに分けると、今も次のとおり正しく出力されます。

```text
close 2
close 1
picked 2
```

  - `docs/language/03-types-and-memory.md` の「利用者定義の解放（Drop）」: 「値の生存期間が終了したタイミングで確実に 1 回だけ自動クリーンアップ処理を実行させることができます」。同じ節は、「再帰 union の各ノードに対して同一の解放ルールが厳格に適用されます」とも定めています。
  - `docs/architecture/04-ownership-and-lowering.md` の「再帰構造の解析」: 「部分 move が行われた場合は子要素の所有スロットがゼロクリアされ、親ノードは残存するペイロードとともに 1 回だけ安全に解放されます。」

- 原因（行番号は HEAD `53d32133` のもの）:

`src/llvm_recursive.rs` の `analyze_scrutinee_cfg`（2229 行、PM21）は、出力済みの LLVM IR をワークリストで走査し、`match` の対象のセルから、所有する部分（葉）のどれが取り出されたかを求めます。すべて取り出されていれば、セルは空です。
空のセルは、`try_fast_drop_empty_shell`（2183 行）が中身を見ずに `@tz.free` だけで解放し、`try_reuse_recursive_cell`（2094 行）が新しいノードに使います。

候補が 2 つ以上ある腕では、候補ごとのブロックが、変数の場所のアドレスを変数ごとのスロットに書き（`src/llvm_control.rs` の 1664 行）、合流したブロック `ready` が、そのアドレスを読み戻して値を取り出します（1684 行と 1821 行）。
`simulate_inst` は、スロットが指す葉を `ptr_forwards` に、読み戻したアドレスが指す葉を `val_origins` に記録します。この 2 つの表は、ブロックごとではなく解析全体で 1 つで、ワークリストが進む順に埋まるので、次の 3 つの誤りがあります。

1. `ready` は、最初に着いた候補の書き込みだけを見て走査されます。後の候補が別の場所を書いても、`ready` の入口の状態（取り出した葉の集合）は変わらないので、`ready` はもう一度走査されません。
2. もう一度走査されても、`ptr_forwards` が「場所が違う」（`None`）になったスロットの読み出しは、何もせずに戻り（2793〜2797 行）、`val_origins` の前の記録が残ります。
3. 解析が知らない場所（内側のセルの中など）の書き込みが、スロットへの最初の書き込みのときは、何も記録されません（3044 行の `else if`）。その後に別の候補が葉を書くと、すべての候補がその葉を取り出すことになります。

再現プログラムでは、1 つ目の候補から `ready` に着き、`job` と `_rest` が外側のセルの葉として取り出されたことになります。2 つ目の候補が一致した実行では、外側のセルに 1 つ目の `Job` が残っているのに、セルだけが解放されます。
同じことが起きる短い関数 `skip` と、その `-O0` の LLVM IR は、次のとおりです。

```text
union Chars =
    | End
    | Char of i64 * Chars

def skip :: own Chars -> Chars = \text -> match text with
    | Char (10, rest) | Char (13, Char (10, rest)) -> rest
    | other -> other
```

```text
b8:                                      ; 候補 `Char (10, rest)`
  store ptr %v13, ptr %v1                ; 外側のセルの `rest` のアドレス
  br label %b4
b16:                                     ; 候補 `Char (13, Char (10, rest))`
  store ptr %v43, ptr %v1                ; 内側のセルの `rest` のアドレス
  br label %b4
b4:                                      ; `ready`
  %v44 = load ptr, ptr %v1
  %v45 = load ptr, ptr %v44
  store ptr zeroinitializer, ptr %v44    ; 解析は、外側のセルの `rest` を取り出したとみなす
  ...
  %v48 = load ptr, ptr %v0
  call void @tz.free(ptr %v48)           ; b16 から来たときは、内側のセルが残っている
```

- 同じ原因のほかの形:

```text
union Chars =
    | End
    | Char of i64 * Chars
union Expr =
    | Num of i64
    | Neg of Expr
union Names =
    | Nobody
    | Name of string * Names

def rec len :: ref Chars -> i64 = \c -> match c with
    | End -> 0
    | Char (_, rest) -> 1 + len rest
def rec code :: ref Expr -> i64 = \e -> match e with
    | Num n -> n * 10 + 1
    | Neg a -> code a * 100 + 3
@inline(never)
def text :: i64 -> Chars = \first -> if first == 10 then Char (10, Char (7, End)) else Char (first, Char (10, Char (7, End)))
@inline(never)
def negs :: i64 -> Expr = \n -> if n == 1 then Neg (Num 7) elif n == 2 then Neg (Neg (Num 7)) else Neg (Neg (Neg (Num 7)))
@inline(never)
def names :: i64 -> Names = \n -> Name ($"the first name {n}", Name ($"the second name {n}", Nobody))

export def line :: i64 -> i64 = \first -> match text first with
    | Char (10, rest) | Char (13, Char (10, rest)) -> len (ref rest)
    | _ -> 0
export def line_reversed :: i64 -> i64 = \first -> match text first with
    | Char (13, Char (10, rest)) | Char (10, rest) -> len (ref rest)
    | _ -> 0
// 本体が同じ共用体のノードを作る。残った値のあるセルが、そのノードに使われる
export def line_new :: i64 -> i64 = \first -> match text first with
    | Char (10, rest) | Char (13, Char (10, rest)) -> len (ref (Char (32, rest)))
    | _ -> 0
export def odd :: i64 -> i64 = \n -> match negs n with
    | Neg (Neg (Neg x)) | Neg x -> code (ref x)
    | _ -> 0
export def name :: i64 -> i64 = \n -> match (n, names n) with
    | (1, Name (s, _rest)) | (2, Name (_, Name (s, _rest))) -> s.length
    | _ -> 0
// 今も正しい。ワークリストの順序のため
export def even :: i64 -> i64 = \n -> match negs n with
    | Neg (Neg x) | Neg x -> code (ref x)
    | _ -> 0
```

返す値はどの経路でも正しく、次のメモリが解放されません（native の `-O0`・`-O3`・`-O0 -g` で、解放を数えるヒープで測った結果）。wasm32 と `--backend fast` でも値は正しく、漏れの量は測っていません。

| 呼び出し | 値 | 解放されないもの |
| --- | --- | --- |
| `line 13`、`line_reversed 13`、`line_new 13` | 1、1、2 | 内側のセル（16 バイト） |
| `odd 3` | 71 | 内側の 2 つのセル（32 バイト） |
| `name 2` | 17 | 1 つ目の文字列と内側のセル（40 バイト） |
| `line 10`、`odd 1`、`name 1`、`even 1`〜`even 3` | 1、71、16、71・71・7103 | なし |

上の `skip` に `Char (13, Char (10, End))` を 5,000,000 回渡すプログラムは、`tsuzuri build` の既定の設定で、常駐メモリの最大が 82 MB になります。腕を 2 つに分けると 1.5 MB です。

次の形は正しく動きます。

- 候補が 1 つの腕
- どの候補も同じ葉を束縛する腕（`| Char (10, rest) | Char (13, rest)`）
- どの候補もセルに値を残す腕（`| Add (Num 5, x) | Add (x, Num 5)`）

- 見つけ方: 腕のブロック、ワークリスト、2 つの表を Lean 4 で書き、2 つの候補が 1 つの変数を束縛するパターンの組を、深さ 3 まで、再帰共用体 3 種類ですべて列挙しました。113,520 組のうち 391 組で、解析が、残っている葉を取り出したとみなします。
  この 391 組を実際のコンパイラで実行すると、271 組で値が漏れ、どの結果もモデルの予測と一致しました（残りの 120 組では、1 つ目の候補が先に一致するため、2 つ目の候補が実行されないなど、漏れる実行がありません）。「進め方」1 を当てたコンパイラでは、391 組のどれも漏れません。

反例の核だけを取り出したモデルと、直した規則がどの候補の数・形・順序でも正しいことの証明は、[GC64-appendix-model.md](GC64-appendix-model.md) にあります。

## 進め方

1. スロットが指す葉を、「そのスロットへの**すべての**書き込みが同じ葉のときだけ、その葉」に変えます。すべての書き込みを、ワークリストを始める前に見ます。
   - `analyze_scrutinee_cfg` で、ワークリスト（2372 行）の前に、すべてのブロックの命令をテキストの順に 1 回ずつ `simulate_inst` に渡し、`ptr_forwards` を埋めます。状態・`loaded_values`・`tuple_snapshots` には使い捨ての値を渡し、終わったら `val_origins` と `cond_origins` を空にします。
     `ready` の読み出しは、テキストの上で必ずすべての候補の書き込みの後にあるので、テキストの順の 1 回で足ります。
   - `simulate_inst` の 3044 行の `else if ptr_forwards.contains_key(dst_ptr)` を `else` にし、知らない場所の書き込みは、最初の書き込みでも `None` を記録します。
   - この後のワークリストは、完成した表を読むだけになります。`None` のスロットから取り出した葉は、取り出していないものとして数えるので、セルは中身ごと解放されます。すでに取り出した葉には null が書かれているので、2 回解放することはありません。

   `ptr_forwards` をブロックの状態に含めて合流させる案は採りません。同じ結果になり、状態の比較と複写が増えるためです。

2. 回帰テストを足します。
   - `tests/fixtures/recursive_types/Main.tz` と、`tests/features.mjs` の `recursive_types` の `cases`: `line`・`line_reversed`・`line_new`・`odd`・`name`・`even` と、上の表の値。native の実行は、呼び出しの後に解放されていないメモリがあると失敗する。wasm32 の実行は値だけを確かめる。ケースの名前は 1 つのモジュールの中で重複できない（`E1001`）。GC60 の回帰テストが先に入っているときは、`Expr` と `code` の定義を共有し、`Chars` の `End` の名前を変える。
   - `tests/recursive_types.rs`: `pick` と同じ形で、`Drop` が値ごとに 1 回だけ実行されることと、確保と解放の数が等しいことを、`pm21_headerless_fbip_cell_reuse_eliminates_allocs_with_zero_leak` と同じ方法（native と wasm32 の `-O0`・`-O3`、`Alloc.snapshot`）で確かめる。

3. `docs/architecture/04-ownership-and-lowering.md` の「再帰構造の解析」に、空のセルだけを解放する条件（今は説明がない）と、手順 1 の規則を書き、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

4. 性能への影響を、修正の前後の `-O0` の LLVM IR で確かめます。手順 1 を当てたコンパイラでは、次のとおりでした。
   - `benchmarks/apps/Main.tz` と `tests/fixtures/recursive_types/Main.tz` を含むリポジトリの 134 個のプログラムで、`-O0` と `-O0 -g` の LLVM IR は 1 バイトも変わらない。
   - `skip` を 5,000,000 回呼ぶプログラムの常駐メモリの最大は、82 MB から 1.5 MB に減る。
   - 候補ごとに違う葉を束縛し、どの候補でもセルが空になる腕（`| (Add (x, y), 1) | (Add (y, x), 2) -> Add (y, x)`）は、値は同じで、セルの再利用がなくなる（`@tz.alloc` の呼び出しが 0 から 1 になる）。腕を 2 つに分ければ再利用される。
   - コンパイルの CPU 時間は、`benchmarks/apps/Main.tz` でも、`match` の関数を 150 個持つモジュールでも、測定のばらつきの範囲（最大 0.1 秒）でしか変わらない。
   - 4 種類の再帰共用体の、ランダムに作った 2,400 個の `match` の関数を、2 件のチケットの修正を両方当てて native の `-O0`・`-O3`・`-O0 -g`・`-O3 -g` で実行すると、解放の漏れも値の誤りもない。

## 受け入れ条件

- [x] `Main.tz` が、`tsuzuri run` の `-O0`・`-O3`・`-O0 -g`・`-O3 -g` と、`tsuzuri build -O0 --backend fast` の実行ファイルで、`close 2`、`close 1`、`picked 2` の 3 行を出力する。
- [x] `node tests/features.mjs target/debug/tsuzuri recursive_types` が、手順 2 の `cases` を含めて通る（`gc64_line 13`・`gc64_line_reversed 13`・`gc64_line_new 13`・`gc64_odd 3`・`gc64_name 2` の後に、解放されていないメモリがない）。
- [x] `retag` の `-O0` の LLVM IR に、`@tz.alloc` の呼び出しがない（`gc64_or_pattern_different_depths_drops_remaining_payload_and_keeps_same_leaf_reuse` で検証）。
- [x] `benchmarks/apps/Main.tz` のような単一候補 / 同一葉のコードでは `ptr_forwards` の結果が変わらない（Phase 2 T2 で最終確認）。
- [x] `cargo test --locked --test suite_types recursive_types` が通る。

## 対象外

- 腕が対象の値の全体を束縛したときに、新しいノードがその値のセルを上書きする誤り（GC60）。同じ `simulate_inst` の別の記録の抜けで、直し方も違う。どちらを先に直してもよいが、同じ箇所を変えるので 1 つずつマージする。

## 実装と検証（2026-12-25）

- 実装:
  - `src/llvm_recursive.rs`: `analyze_scrutinee_cfg` でワークリスト開始前に全ブロックをテキスト順に 1 回 `simulate_inst` へ通して `ptr_forwards` を構築し、その後 `val_origins`・`cond_origins` をクリア。`simulate_inst` の未知格納元・`cleared` の `store` 分岐では `ptr_forwards.contains_key` を確認せず無条件に `None` を記録。
  - `tests/fixtures/recursive_types/Main.tz`・`tests/features.mjs`: `gc64_line`・`gc64_line_reversed`・`gc64_line_new`・`gc64_odd`・`gc64_name`・`gc64_even`（既存の `Gc60Expr`/`gc60_code` を再利用）と 11 ケースを追加。
  - `tests/recursive_types.rs`: `gc64_or_pattern_different_depths_drops_remaining_payload_and_keeps_same_leaf_reuse`（`Drop<Job>` による 2 件解放と `Alloc.snapshot` の残存 0 を native/wasm32 × `-O0`/`-O3` で検証、`retag` の `@tz.alloc` 0 件を検証）を追加。
- チケットから外れた判断:
  - 統合ブランチでまとめて実行するため、`node scripts/gen-docs.mjs` は本コミットでは未実行（章ソースのみ更新）。
- 更新した文書（章ソース）:
  - `docs/architecture/04-ownership-and-lowering.md`（`### 再帰構造の解析`）
- 検証コマンドと結果:
  - `cargo fmt --all -- --check`: 通過
  - `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 通過
  - `node scripts/slot.mjs -- cargo test --locked --test suite_types recursive_types`: 通過（14 passed; 0 failed）
  - `node scripts/slot.mjs -- cargo build --locked`: 通過
  - `node scripts/slot.mjs -- node tests/features.mjs target/debug/tsuzuri recursive_types`: 通過（45 cases passed、native/WASM -O0/-O3）
  - 再現プログラム: `-O0`・`-O3`・`-O0 -g`・`-O3 -g`・`-O0 --backend fast` で `close 2` / `close 1` / `picked 2`。
- 変更したファイル:
  - `src/llvm_recursive.rs`
  - `tests/recursive_types.rs`
  - `tests/fixtures/recursive_types/Main.tz`
  - `tests/features.mjs`
  - `docs/architecture/04-ownership-and-lowering.md`
  - `_features/_completed/GC64-recursive-cell-leaf-lost-across-alternatives.md`
  - `_features/_completed/GC64-appendix-model.md`
