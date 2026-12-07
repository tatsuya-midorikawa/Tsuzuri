# PR16: `ref mut` レコード内所有配列フィールドとバイト書き込みの Scoped `noalias` 拡張

| 項目 | 内容 |
| --- | --- |
| ID | PR16 |
| 分類 | 実行速度（所有権に基づく LLVM エイリアス解析強化・LICM／LoadCombine 促進） |
| 優先度 | P1（C の `uint8_t*` エイリアス制約を Tsuzuri の所有権証明で超え、状態構造体＋出力バッファのホットループを高速化する） |
| 規模 | M |
| 依存 | [PR01](PR01-ownership-facts.md), [A13](../../_features/_completed/A13-exclusive-borrow-fields.md), [A31](../../_features/_completed/A31-in-place-writes-keep-stored-borrows.md), [A39](../../_features/_completed/A39-field-exclusive-borrow.md) |
| 後続 | [PR25](../PR25-immutable-array-and-frozen-ref-invariant-loads.md) |
| 関連 | [PR10](PR10-bounds-check-assert-mask-and-field-length.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roc-deflate` を参考にした DEFLATE 実装の `CompressFast`・`Inflate` 逆アセンブルと `src/llvm_facts.rs` 精査から起票） |
| 承認 | 不要（型・所有権・借用から 100% 静的に証明済みの非エイリアス事実のみを LLVM メタデータとして付与する内部最適化） |
| 改善する劣位 | `src/llvm_facts.rs` が直接のスカラー参照／スライス引数にしか `noalias` スコープを付けず、`ubyte` ストアに TBAA も付かないため、`out: ref mut [ubyte..]` への書き込みのたびに `st: ref mut State` 内の配列記述子や所有配列要素・`input` が書き換わりうると LLVM に誤認される |
| 主な影響ファイル | `src/llvm_facts.rs`, `tests/ownership_facts.rs`（または既存 PR01 テスト）, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/control`、状態レコード（複数配列フィールド保持）を更新しながらバイトスライスへ書き出す圧縮・シリアライズカーネル（native `-O3`・WASM `-O3`） |

## 目的

[PR01](PR01-ownership-facts.md) が導入した `src/llvm_facts.rs` の Scoped `noalias`（`!alias.scope` / `!noalias`）を拡張し、以下を LLVM に伝達する。

1. `ref mut Record` / `ref Record` 引数自体のスロット記憶域と、`ubyte` スライス等を含む他引数のバッファ記憶域が互いに素であること。
2. 借用や共有所有を含まないレコードが一意所有する各 `[T]` / `Vec<T>` フィールドの要素バッファ同士、および他引数のスライス／参照先が互いに素であること。

これにより、C 言語では `char*`（`uint8_t*`）のエイリアス特例と構造体フィールド `restrict` 非対応のせいで阻害されやすい **ベースポインタのループ外ホイスト（LICM）** や **ストア越しのロード結合・レジスタ保持** を引き出す。

## 現状

- `src/llvm_facts.rs` を調査した結果、次の 2 つの制限が重なっている：
  1. `tbaa_scalar` は `"i16" | "i32" | "i64" | "i128" | "float" | "double"` のみに TBAA を付け、バイト（`i8` / `ubyte`）アクセスは無タグ（omnipotent byte）としている。
  2. `provenance` は関数引数のうち「直接のスカラー参照 `ref T`」または「直接のスカラースライス `ref [T]` / `ref mut [T..]`」だけを `roots` に登録し、**`Type::Record` への参照（例: `st: ref mut FastState`）や、そのフィールドから読み出した所有配列 `%tz.array` のデータポインタは一切追跡していない**。
- このため、たとえば `fn compress_chunk (input: ref [ubyte]) (out: ref mut [ubyte..]) (st: ref mut FastState)` において：
  - `out` と `input` の間には `noalias` スコープが付くものの、`out` と `*st`（`%tz.array` 記述子 `{ ptr, i64 }` が格納されたレコード本体）の間にも、`out` と `st.tab` / `st.freqs_litlen` / `st.freqs_offset` の間にもスコープが付かない。
  - 結果として、`out` へ `i8`（または `align 1` の `i64`）を 1 回ストアするたびに、LLVM は「`*st` 内の `st.tab` の `{ ptr, i64 }` 構造体が上書きされたかもしれない」「`st.tab` の要素が書き換わったかもしれない」と仮定せざるを得ず、ループ内で記述子ポインタの再ロードが発生する。
- 着手時の照合（2026-12-07、委任で訂正）: 上の 2 つの制限は HEAD でもそのとおりだが、記述子の再ロードの記述は直接の `ref mut` レコード引数には該当しない。PR01 の `parameter_facts` が `st` のポインターに `noalias nocapture` を付けており、LLVM は「読み込んだポインターは捕捉されない `noalias` 引数を指さない」として、`out` やフィールドの要素へのストアが `*st` を書き換えないと判明する。この kernel の `-O3` では、`st.tab`・`st.freqs1`・`st.freqs2` の記述子の読み込みは変更前からループの外にある（AArch64 と x86-64 の asm で確認、「実装と検証」）。LLVM が知らないのは、フィールドのバッファ同士、およびバッファとスライス（`out`・`input`）が重複しないことで、ループ内で不変なフィールドの要素の読み込みが毎回残り、ベクトル化に実行時の重複検査が加わる。PR16 の効果はこの部分になる。

## 仕様（案）

`AGENTS.md` および `_perfs/README.md` の原則（「**最適化は型・所有権・借用・不変性から証明できる事実だけに基づける。根拠のない `noalias` などを付けない**」）を厳守し、100% 健全な条件に限定する：

- **1. 対象となるレコード参照引数の健全性条件**:
  - 関数引数 `p_i` が `ref Record` または `ref mut Record` であり、`parameter_facts` と同じく **`!target.carries_loans(&types)` かつ `!types.reaches(target, |ty| hidden(ty, module))`**（すなわち `Rc` / `Arc` / `Arena` / 不透明ハンドル / 関数値 / `Once` / `dyn` / 格納借用を一切含まない純粋な木構造の値）を満たす場合に限る。
  - さらに、その関数内で `st.field = new_array` のように配列フィールド自体が別配列へ差し替えられる場合（または `&mut st.field` が関数外へ渡されて再確保されうる場合）は、差し替え前後でポインタが変わるため保守的に対象フィールドのバッファ追跡から除外する（要素書き込み `st.field[k] = v` のみでバッファポインタが不変のフィールドに限定）。
- **2. 付与する互いに素なメモリ領域（Scope Nodes）**:
  - 条件を満たす関数呼び出しの開始時点で、以下の領域は Tsuzuri の所有権・型安全性（生ポインタキャスト・`transmute` なし、排他借用の非重複）により **実行中を通じて完全に互いに素**である：
    1. 各スカラー参照／スライス引数のデータ領域（既存の `Argument(i)` / `Buffer(i)`）。
    2. 条件を満たす `ref [mut] Record` 引数 `p_r` のレコード構造体スロット自体（`RecordStorage(r)` — どの `[ubyte]` スライスも Tsuzuri ではレコード構造体のメモリを指し得ない！）。
    3. `p_r`（`exclusive`、または `frozen`）が直接所有する各配列 `[T]`（スカラー要素かつフィールド再代入なし）のヒープデータ領域 `FieldBuffer(r, field_slot)`（Tsuzuri の `[T]` は固有の所有ヒープバッファであり、`st.freqs_litlen` と `st.freqs_offset` が同一メモリを指すことは型・所有権上あり得ない！ただし長さ `0` の空配列同士でも `@tz.alloc` は別アドレスを返し、静的空リテラルは書き込み不能な読み取り専用である点を確認し、`mut` 書き込みが起きる所有バッファまたは排他アクセスとの組にのみスコープを張る）。
- **3. 予算と決定性**:
  - `llvm_facts.rs` の既存 `BUDGET`（200,000）および `DeferredOp`（並列 IR 生成 PB10 / PB22 との整合）を維持し、スコープ数が増えすぎる巨大構造体では上限（例: 関数あたり最大 16〜32 スコープ）で安全に打ち切る。

## 決定事項（実装時、委任で決定）

- D1: 追跡する値は `Origin` の 3 つの variant で表す。`Record(r)` は引数 `%pN` 自身（と private なスロットからの再読み込み）、`Field(r, K)` は `getelementptr inbounds <レコードの LLVM 型>, ptr <Record>, i32 0, i32 K` で得たフィールド K の位置そのもの（K は LLVM 型の中の位置。`llvm_layout::physical_fields` の順）、`Inside(r)` は 3 つのどれかからの最初の添字が 0 の GEP で得たレコード内のほかの位置。設計 1 の `RecordSlot(usize)` はレコードの根（キーは引数の番号のまま）、`FieldBuffer(usize, usize)` は既存の `Descriptor`／`Buffer` の根を追加して表す（キーは引数の数以降の番号で、`Root::field` が引数とフィールドの位置を持つ）。これで、スライスの根のための既存の規則（`extractvalue ..., 0`、GEP、`insertvalue` での伝播、`Array.write`／`Array.swap_in` の呼び出しへのスコープ（`scalar_slice_call`）、要素のスカラーの TBAA）が、そのままフィールドのバッファにも適用される。理由: 新しい伝播規則を追加せずに済み、差分が小さい。
- D2: 「フィールドの再代入」の判定は流れに依存せず関数全体で行う（`provenance` の 2 段目。1 段目の伝播でレコードを指す値をすべて求めてから、全命令を 1 回走査する）。フィールド K の位置への store は、その LLVM 型の store なら K を、別の型なら全フィールドを除外する。`Record`・`Inside` を通る store は全フィールドを除外する。load・store のアドレス、レコード内に留まる GEP の基底、private なスロットへの唯一の store の値（`stored` にあるスロット）以外の使用はエスケープとして、K の位置なら K だけ、`Record`・`Inside` なら全フィールドを除外する。最初の添字が 0 でない GEP や、型がレコードの型でない GEP は、結果を追跡できないので全フィールドを除外する。理由: K の位置だけを受け取った呼び出し先（`ref mut st.tab` を受け取る関数）が再代入できるのは、ポインター演算のない言語では K の配列だけ。入れ子のフィールドへの書き込み（`st.inner.level = 3`、`st.fixed[1] = 3`）は保守的に全フィールドを除外する（対象をフィールドごとに分ける精密化は効果に比べて規則が複雑になる）。
- D3: フィールドのバッファの根は、除外されず、スカラー要素の `[T]` で、実際に記述子を `load %tz.array` で読むフィールドにだけ作り、1 関数あたり最初の 16 個（引数とフィールドの位置の順、`FIELD_SCOPES`）で打ち切る。理由: 読まないフィールドのスコープは `!noalias` の一覧を伸ばすだけで、仕様の「16〜32」の下限で十分。レコードの根は従来の引数の根と同じく上限を設けない（引数は 64 個まで）。
- D4: `ubyte`（`i8`）のアクセスに TBAA の型を追加しない。バイトの型を追加すると、型の違う別の根の全アクセスとバイトのアクセスが重複しないことを LLVM に保証するが、バイト単位の解釈は言語の各所にある（`Bytes.load_*`・`store_*`・`push_*` がバイト配列を語の幅で読み書きする、文字列の Latin-1・UTF-8 のバッファをバイトのスライスで読む、compact な文字列が記述子の中に文字を持つ、PR12 の `memcpy`・`memcmp` の下降）。そのどれもが同じ番地を別の型のタグで読み書きしないことを示すのは別の全言語的な証明で、この kernel に必要な `out` とレコード・バッファの非重複は scoped noalias で十分である。
- D5: レコードの記憶域の根（`argument N`）は、PR01 の `noalias` 属性と重複するが維持する。理由: 仕様の 2-2 のとおりで、呼び出し元へ inline された後もアクセスに明示のスコープが維持される。レコードの記憶域へのアクセスには TBAA を付けない（根の `storage` は空文字列で、どのアクセスの型とも一致しない）。メモリ効果の要約（`memory(argmem: ...)`）は従来どおりレコードの経路では付けない（`Origin::Record` などは `memory_effects` で「不明」）。
- D6: `Vec<T>` のフィールド（`push` がバッファを再確保する）、入れ子のレコードの配列、スカラーでない要素の配列はバッファの根にしない。`ref mut [T]`（配列全体の排他参照）や union・タプルの引数も根にしない。テストは既存のファイル（`tests/param_facts.rs`・`src/llvm_facts.rs` の単体テスト・`tests/features.mjs` の `param_facts`）に足し、`tests/ownership_facts.rs` は作らない。`tests/param_facts.rs` の新しいテストは、レコードのフィールドを暗黙に貸す 2028 の規約で解析する（`emit_2028`。2026 の `analyze` では `Array.write k v st.tab` が `E1014`）。
- D7: 計測は PR10 の `benchmarks/table_lookup` と同じ方法にする（kernel を IR で `noinline` にし、状態をポインターの先から読む単独の関数として測る）。`benchmarks/record_fields`（`Main.tz`・`bench.c`）を追加した。理由: kernel が呼び出し元へ inline されると、LLVM は確保の別名関係を自分で知り、PR16 の事実が不要になる。

## 設計

（実装は「決定事項」の D1〜D3 のとおり。下は起票時の案）

1. `src/llvm_facts.rs` の `Origin` と `Root` に `RecordSlot(usize)` および単一フィールド経路から取り出された不変配列データポインタ `FieldBuffer(usize, usize)` を追加する。
2. フィールドスロットにストア（`getelementptr` → `store %tz.array`）が行われる場合は当該フィールドを除外し、読み取り専用の `%tz.array` 記述子から `extractvalue ..., 0` されたデータポインタのみを `FieldBuffer` へ伝播する。
3. 生成された `!alias.scope` / `!noalias` の下での LLVM `-O3` の LICM（ループ外へのベースポインタ・長さの完全ホイスト）を確認する。

## テスト計画

- `input: ref [ubyte]`・`out: ref mut [ubyte..]`・`st: ref mut State`（`tab: [i16u]`, `freqs1: [i32u]`, `freqs2: [i32u]`）を受け取るループ関数の `--emit llvm` で、`out` ストアと `*st` 記述子ロードと `st.tab` / `st.freqs*` アクセスに互いに素な `!alias.scope` / `!noalias` が付与され、ARM64 / x86-64 `-O3` アセンブリでループ内の記述子再ロードが 0 回になることを検証する。
- **健全性テスト（必須）**:
  - `Rc` / `Arc` で同じ配列を共有しうる型や、借用フィールドを持つレコード（`carries_loans == true`）には絶対に誤った `noalias` が付かないこと！
  - ループ途中で `st.tab = new_tab` と配列フィールド自体を差し替える関数で古いポインタと新しいポインタの扱いが壊れないこと（ASan + `-O3` 実行検証）。

## 受け入れ条件

- [x] 純粋所有レコード引数 `ref [mut] Record` の構造体スロットおよび再代入されない所有スカラー配列フィールド群に対して健全な Scoped `noalias` が付与される。
- [x] `out: ref mut [ubyte..]` への書き込みを含むループで、`st.tab` 等の記述子再ロードが `-O3` でループ外へホイストされる（「現状」の照合のとおり、直接の `ref mut` レコード引数では PR01 の `noalias` 属性で変更前から成り立っていた。PR16 の後も成り立ち、さらにループ内で不変なフィールドの要素の読み込みがループ外へ移動する）。
- [x] `Rc` / `Arc`・格納借用・フィールド差し替えを含む全安全性テスト（native / WASM、`-O0` / `-O3`、ASan）が通過し、IR 出力が決定的である（WASM は wasm32。wasm64 は Node.js 24 がなく未実行。ASan は native の `-O0`／`-O3`）。

## 対象外

- 共有所有（`Rc` / `Arc`）や `Arena` ハンドル内部の動的エイリアス解析。

## 実装と検証（2026-12-07）

仕様の 1〜3 と「決定事項」の D1〜D7 を実装した。

### 実装

- `src/llvm_facts.rs`: `Origin` に `Record`・`Field`・`Inside` を、`Root` に `field`（フィールドのバッファの根の引数とフィールドの位置）を追加した。`record_root` は `parameter_facts` の `noalias` と同じ条件（借用なし・`hidden` に到達しない・共有借用なら `is_frozen`）のレコードの引数を根にする。`record_step` はレコードを指すポインターからの GEP を分類する（最初の添字が 0 のものだけ。レコードの型の `i32 0, i32 K` はフィールド K の位置）。`provenance` は伝播を 2 段に分け、1 段目の後に全命令を走査してフィールドを除外し（D2）、除外されず記述子を読むスカラー要素の `[T]` のフィールドにだけ、引数の数以降の番号でバッファの根を作って（最初の 16 個、`FIELD_SCOPES`）、2 段目でフィールドの位置からの `load %tz.array` を `Descriptor` にする。`scopes` は根の名前を `argument N field K` にする。`apply` は `has_roots` にレコードの根を数え、`Record`・`Field`・`Inside` のアクセスにスコープを付ける（TBAA は付けない）。
- レコードの根を持たない関数の解析と IR は変わらない（`records` が空なら 1 段目で戻る）。

### テスト

- `cargo test --locked --lib llvm::facts`: 10 件成功（新規 1 件 `field_buffers_need_a_slot_that_nothing_but_loads_and_contained_steps_use`。基本形でバッファの要素の store にスコープが付与され、ほかのフィールドの位置への store と private なスロットからのレコードの再読み込みでは付与が維持され、フィールドの位置への store・別の型の store・最初の添字が 0 でない GEP・型の違う GEP・呼び出しの引数・phi・外への store・レコード内のほかの位置への store・private でないスロットへの store では付与されない。レコードの記憶域のスコープはどの場合も維持される）。
- `cargo nextest run --locked --test suite_ownership param_facts::`: 11 件成功（新規 2 件）。`record_slots_and_kept_array_fields_get_disjoint_scopes` はチケットの kernel（`input: ref [ubyte]`・`out: ref mut [ubyte..]`・`st: ref mut State`）で、宣言されるスコープが `argument 0`〜`argument 2` と `argument 2 field 0`〜`2` の 6 つであること、注釈のある全アクセスと呼び出しが自分以外の全スコープを `!noalias` に持つこと、フィールドの位置からの記述子の読み込みがすべて `argument 2` のスコープを持ち TBAA を持たないこと、要素のアクセスが TBAA を持つこと、共有の `ref State` とその配列が排他の `out` だけを除くことを、native と wasm32 で確かめる。`record_scopes_need_an_isolated_record_and_arrays_that_stay` は、`Rc`・`Arc`・関数値・`Atomic` を持つレコード（関数全体にスコープなし）、借用を持つレコード（スライスだけ）、`st.tab = ...`・`fill (ref mut st.tab)` の後（`tab` のスコープなし）、`bump (ref mut st)`・入れ子の書き込み（`st.inner.level = 3`・`st.fixed[1] = 3`）・`deref st = ...` の後（フィールドのスコープなし）、スカラーのフィールドへの代入と入れ子の読み込み（両方の配列のスコープあり）、共有の根だけの関数（スコープなし）、18 個の配列フィールドを読む関数（最初の 16 個だけ）を確かめる。どちらも IR の決定性を確かめる（`emit_2028` が 2 回出力して比べる）。
- `cargo nextest run --locked --test suite_ownership`: 399 件成功（1 件 skip）。`cargo nextest run --locked --test suite_codegen`: 230 件成功、1 件失敗（`gpu_spirv::integer_kernels_match_the_reference_on_a_vulkan_device`。この機械の `main` でも失敗する既知の G71。PR16 と無関係）。
- `node tests/features.mjs target/debug/tsuzuri param_facts`（native と wasm32 の `-O0`／`-O3`、確保の追跡 `live == 0`、WASM の import なし、IR の決定性）: 142 件成功（118 → 142）。新しい 4 つの export（チケットの kernel・ループの途中で `st.tab` を新しい配列に代入して古いバッファを解放する関数・ループの途中で `ref mut st` を受け取る関数が `st.freqs2` を代入する関数・共有の `ref CodecState` を読む関数）を、要素数 0・1・2・5・17・1000 で、JavaScript の BigInt で独立に計算した期待値と比べる。`inspect` で各関数のスコープの数（6・4・3・4）も確かめる。`TSUZURI_ASAN=1`（native の `-O0`／`-O3` を AddressSanitizer 付きでビルド）でも 142 件成功。手で ASan ビルドした `-O3` の実行ファイル（`__asan_report*` を 12 個含む）の 4 つの export の値も、JavaScript の参照と一致した。
- 関連する suite（PR16 のコンパイラ、native と wasm32 の `-O0`／`-O3`）: `borrowed_records` 59、`in_place_writes` 85、`mutable_slices` 49、`bounds_checks` 59、`record_layout` 225、`generic_records` 18、`consuming_update` 11、`array_bulk` 20、`vec_views` 69、`compound_assignment_2028` 5、`reference_operands` 8、`json` 165、`storage` 24 件成功。`node tests/control.mjs`: 711 件成功（native と wasm32 の `-O0`／`-O3`）。
- `tests/fixtures/` の全 183 単位の `--emit llvm` を前後で比べると、173 単位が byte 単位で同じで、IR が変わるのは 8 単位（`borrowed_records`・`bounds_checks`・`index_order`・`last_use`・`map_set_chunks`・`param_facts`・`tensor_codec`・`tensor_io`）、ビルドできない 2 単位（`domain`・`domain_host`。`--emit llvm` に `--trap-mode return` が要る）は前後とも同じ診断。IR が変わる単位の suite はすべて成功した（上の 3 つと、`index_order` 7・`last_use` 174・`map_set_chunks` 33・`tensor_codec` 52 件、`node tests/tensor_io.mjs` 347 件（native と WASI の `-O0`／`-O3`））。`tsuzuri test --doc std -O3`（std のレコードの関数を含む）: 1562 件成功。
- `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings`、`cargo clippy --workspace --all-targets -- -D warnings`: 成功。`cargo test --locked --lib`: 835 件成功（1 件 ignore）。
- 並列の IR 生成（`DeferredOp` の経路。64 関数以上で働く）: レコードの kernel を 80 個持つプログラムで、`TSUZURI_THREADS=1` と `8` の `--emit llvm -O3` が byte 単位で同じ（フィールドのスコープ 160 個）。`benchmarks/record_fields` と `tests/fixtures/param_facts` も同じ。
- wasm64 は Node.js 24 がなく実行していない。ワークスペース全体の `cargo nextest` はバッチトレインの統合ブランチで実行する。

### 生成コードの確認

前は D28 の木（PR16 の直前）、後はこの木のコンパイラ。Apple Clang 21、`-O3`。kernel は `benchmarks/record_fields` の 4 つで、`bench.c` の使い方のとおり IR で `noinline` にして単独の関数にした。

- `--emit llvm`: チケットの kernel（`tokens`）で、`out` への `Array.write` の呼び出し、`*st` からの 3 つの記述子の読み込み、3 つのバッファの要素のアクセスと `st.tab` への `Array.write` の呼び出しが、それぞれ `argument 1`・`argument 2`・`argument 2 field K` のスコープを持ち、ほかの全スコープを `!noalias` に持つ。
- 記述子の再ロード: `tokens` のループには前後とも `*st` からの読み込みがない（AArch64 のループは前後とも 17 命令・メモリの読み込み 4 回（入力のバイトと 3 つの表）。x86-64 は 16 命令・4 回）。「現状」の照合のとおり、PR01 の `noalias` 属性で変更前からループの外にある。
- ループ内で不変な要素: `quantize` の `st.scales[st.level]` の読み込みが、前は反復ごとにループ内で実行され（AArch64 `ldr w12, [x9, x8, lsl #2]`）、後はループの前の 1 回になった。ループのメモリの読み込みは AArch64・x86-64 とも 3 → 2 回、AArch64 のループは 13 → 12 命令（x86-64 は前が読み込みを `imul` のメモリ被演算子に統合していて 11 → 11 命令）。
- ベクトル化の重複検査: `filter_up`（`out`・`st.previous`・入力）と `columns`（6 つの列）は前後ともベクトル化され、ベクトルのループは同じだが、前はループの前に実行時の重複検査（Clang の後の IR で `filter_up` 11 行・`columns` 31 行）があり、後はない。関数全体の命令数は `filter_up` が AArch64 58 → 43・x86-64 72 → 46、`columns` が AArch64 138 → 85・x86-64 155 → 70。
- wasm32（`--target wasm32 --emit llvm -O3` を `noinline` にして `clang --target=wasm32 -O3`）: `quantize` の読み込みが 10 → 9。simd128 なしではベクトル化されないので、ほかの 3 つの読み込みの数は同じ。

### 計測（Apple M1 Max、macOS 27.2.1、Apple Clang 21、Node.js 20.19.6）

- コンパイラは前後とも dev ビルド（生成する IR はコンパイラのビルドの種類によらない）。計測した時間帯は他の lane のビルドが同じ機械で動いていた（load average 90〜155）。
- `benchmarks/record_fields` native `-O3`（4 MiB の乱数のバイト列、`columns` は 1 Mi 行。前後を交互に 10 標本、各標本は 7 回の最小値。チェックサムは 20 標本すべてで同じ）: `tokens` 最小 7.587 → 7.568 ms（−0.3%、中央値 7.664 → 7.595 ms）、`filter_up` 4.170 → 4.167 ms（−0.1%、中央値 4.244 → 4.202 ms）、`quantize` 6.430 → 6.427 ms（−0.0%、中央値 6.460 → 6.444 ms）、`columns` 0.647 → 0.638 ms（−1.4%、中央値 0.663 → 0.657 ms）。どれも雑音の範囲で、この機械では生成コードの違いが実行時間の差として観測されない（`quantize` はループが同じ表の要素の増分の依存で律速され、読み込みは並列に実行される。重複検査は呼び出しごとに 1 回）。
- 同じ kernel をドライバーが作る wasm32 `-O3` の `.wasm`（kernel は export へ inline される。`--wasm-max-memory 256MiB`）で V8 に測ると、交互に 5 標本で `tokens` 9.294 → 9.286 ms、`filter_up` 6.126 → 6.135 ms、`quantize` 7.204 → 7.070 ms（−1.9%、中央値 −2.2%）、`columns` 1.187 → 1.181 ms。`.wasm` は 10,823 → 10,842 バイト。
- `benchmarks/control`・`apps`・`bounds_shapes`・`length_facts`・`layout`: `--emit llvm -O3` の IR が前後で byte 単位で同じ（スコープの付くレコードの引数がない）なので、時間も変わらない。`benchmarks/table_lookup`: `compress`（`ref mut Hasher`）に 5 つのスコープが付くが、Clang の後のコードはメタデータの番号のほかは同じ。
- ビルドの CPU 時間（`benchmarks/apps` の `--emit llvm -O0`、user + sys、5 回）: 中央値 0.27 s → 0.26 s。有意な差はない。
- x86-64 の速度は実機がなく未計測（asm は `--target=x86_64-apple-macos13` で確認した）。

### 更新した文書

- `docs/architecture/05-llvm-wasm-and-abi.md`: 「借用したレコードの領域（PR16）」の節（対象のレコード、除外の規則、根の上限、TBAA、PR01 の `noalias` との分担）。
- `docs/architecture/01-overview-and-principles.md`: モジュール表の `src/llvm_facts.rs` の行。
- Tsuzuri-Reference: `docs/ownership/borrowing.md` の「検証済み借用契約と最適化」に、レコードの記憶域と配列フィールドの要素領域の scoped alias と、その条件を追記した。
- `docs/language.md` は変えていない（言語の意味・診断・API は変わらない）。`docs/benchmarks.md`・`_perfs/README.md` はバッチトレインの統合で更新する。

### 変更したファイル

- コンパイラ: `src/llvm_facts.rs`
- テスト: `tests/param_facts.rs`、`tests/features.mjs`、`tests/fixtures/param_facts/Main.tz`
- 計測: `benchmarks/record_fields/Main.tz`、`benchmarks/record_fields/bench.c`（新規）
- 文書: `docs/architecture/01-overview-and-principles.md`、`docs/architecture/05-llvm-wasm-and-abi.md`
- チケット: `_perfs/PR16-record-field-and-byte-slice-scoped-noalias.md`（`_perfs/_completed/` へ移動）
