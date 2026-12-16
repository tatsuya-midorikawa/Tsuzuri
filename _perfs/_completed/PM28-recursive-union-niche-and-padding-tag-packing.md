# PM28: 共用体（`union`）の汎用再帰ニッチ探索（`bool`・内側タグ・複数 nullary）とペイロード内パディングへのタグ充填（PM01 拡張）

| 項目 | 内容 |
| --- | --- |
| ID | PM28 |
| 分類 | メモリとサイズ（汎用コンパイラ最適化 / Wave 4 子チケット） |
| 優先度 | P1（関数型 ADT 表現の 2×〜8× メモリ肥大とキャッシュミス・分岐増を全プログラムで一括解消する） |
| 規模 | L |
| 依存 | [PW03](_completed/PW03-wave3-conditional-measures-after-remeasurement.md), [PM01](_completed/PM01-value-layout.md), [PM18](_completed/PM18-recursive-union-headerless-nodes-and-intrusive-drop.md), ([PR57](PR57-large-owned-value-internal-abi-and-sret-reuse.md)) |
| 後続 | [PW04](PW04-wave4-idiomatic-functional-performance-parity.md) |
| 関連 | [PM08](_completed/PM08-packed-array-layouts.md), [PR56](PR56-match-ref-readonly-copy-payload-views.md) |
| 親 | [PW04](PW04-wave4-idiomatic-functional-performance-parity.md) |
| 状態 | done |
| 起票 | 2026-12-16（`benchmarks/algorithm` `tsuzuri_fp` の全 ADT LLVM レイアウト実測に基づく起票。HEAD `8bd761ec`） |
| 承認 | 不要（`@repr(C)` を持たない Tsuzuri 内部 `union` のメモリレイアウトは言語仕様上非公開・処理系定義であり、`PM01` と同じく意味・外部 C ABI・診断・決定性を変えない。判断を D1〜D5 に記録する） |
| 改善する劣位 | `src/llvm_layout.rs:391-418` の `niche_layout` が「ちょうど 2 ケース（nullary 1 個＋非 null ポインタ型 1 個）」にしか対応しておらず、またレコード／タプル内部の再帰ニッチ探索・`bool`（有効値 0..1、空き 254 個）・内側 `union` タグの空き値・複数 nullary ケースのニッチ収容・ペイロード構造体パディングへの外側タグ充填を行わない。結果として関数型コードの自然な ADT が命令型のパック整数比で **2×〜8×** に肥大する：`Visit`（`Unvisited \| Seen of i32 * Maybe<i32>`）が 16 B（8 B 可能）、`DfaTarget`（`Dead \| Match \| Uncomputed \| State of i32`）が 8 B（2 ロード 10 命令ループ vs 4 B 1 ロード）、`OnePassTrans` が 24 B（8〜12 B 可能）、`Token` が 24 B（8 B 可能）、`DecodeEntry` が 32 B（8 B 可能）。`dijkstra` `bidir` では `Vec<Visit>` が 146 KB × 128 回確保（66.3 MB）されている。 |
| 手本にする既存実装 | `src/llvm_layout.rs`（`PM01` の `niche_layout`・`field_order` パディング削減）、`src/llvm_debug.rs`（DWARF 共用体表現）、`src/kg/layout.rs`（知識グラフのレイアウト報告）、`tests/value_layout.rs` |
| 主な影響ファイル | `src/llvm_layout.rs`, `src/llvm.rs`, `src/llvm_control.rs`, `src/llvm/emitter_expr.rs`, `src/llvm_debug.rs`, `src/kg/layout.rs`, `tests/value_layout.rs`, `tests/union_types.rs`, `tests/debug_info.rs`, `tests/debugger.mjs`, `docs/architecture/03-frontend-and-types.md`, `docs/architecture/05-llvm-wasm-and-abi.md` |
| 計測対象 | `benchmarks/algorithm/run.mjs`（`regex` `dfa`/`captures` 速度・RSS、`dijkstra` `sssp`/`bidir` 速度・RSS、`deflate` 速度・RSS）、`tests/value_layout.rs`（型サイズ一覧） |

## 実装者向け早見

- 現行 `src/llvm_layout.rs:391-418` の `niche_layout` は以下の極小パターンしか最適化しない：
  - `cases.len() == 2`、うち 1 つが nullary、もう 1 つが単一非 null ポインタ型（`String` / `Utf8String` / `Array` / `Reference` / `Handle` / `Function` / `Once`）。
- そのため Rust コンパイラ（rustc）が当たり前に行う以下の 4 種の汎用レイアウト最適化がすべて抜け落ちている：
  1. **再帰ニッチ探索**: レコード・タプル・ネストした `union` の内部フィールドにあるニッチ（`bool` の `2..=255`、非 null ポインタの `0`、内側 `union` タグの未使用値 `k..=255`、`char` のサロゲート／範囲外等）を外側 `union` が発見して再利用する。
  2. **複数 nullary ケースのニッチ収容**: `union U = | A | B | C | D of Payload` で、`Payload` 内に 3 つ以上の未使用ニッチ値（例: `bool` の `2, 3, 4`、内側タグの未使用値）があれば、外側タグバイトを **0 バイト** に消せる。
  3. **ペイロード内パディングへの外側タグ充填（Tag-in-Padding）**: ペイロードにアラインメント用の空きパディング（例: `{ i8, [3 x i8] pad, i32 }` のパディングや末尾パディング）がある場合、外側 `union` のタグを先頭に別置して構造体全体を 1 アライン単位大きくするのではなく、その空きバイトに収める。
  4. **小ペイロード `union` の最小タグ幅・スカラパッキング**: 例として `Visit`（`Unvisited | Seen of i32 * Maybe<i32>`）では `Maybe<i32>` のタグ（`i8`: 0/1）の空き値 `2` を外側 `Visit` の `Unvisited` として使い、外側タグを消して `16 B → 12 B`（さらに `i32` と並べて 12 B、配列時は 16 B→12 B で −25%）。`OnePassTrans`（`bool`＋`i32`＋`i32`）では `bool` の空き値 `2` を `NoTrans` に使って **`24 B → 12 B`（−50%）**！
- **最初に読む**: `src/llvm_layout.rs` 全体、 `src/llvm_control.rs` のタグ読み書き・ペイロード抽出箇所、 `src/llvm_debug.rs` の共用体 DWARF 生成、 `src/kg/layout.rs`。

## 目的

特定の型名に依存しない汎用的な `Niche` 記述子とレイアウト計算を `src/llvm_layout.rs` に導入し、任意の非 `@repr(C)` `union` について：

- ペイロード内部のニッチ（`bool`・非 null ポインタ・内側 `union` タグ・再帰フィールド）を複数 nullary ケースまで収容する。
- ニッチがない場合でも、ペイロード構造体のパディング領域に外側タグを収め、不要なサイズ膨張を防ぐ。
- `debug_info`（DWARF）・`kg/layout.rs`・`match` コード生成・ドロップコード生成をすべて共通の `UnionLayout` 記述子で駆動し、不整合のない保守しやすい設計にする。

## 着手条件と停止条件

### 着手条件

- `PW03` が `done` であること（充足済み）。
- `tests/value_layout.rs`・`tests/debugger.mjs` が現行ベースラインで全通過すること。

### 停止条件

- **S1**: 再帰ニッチを持つ `union` において、`ref` による内側ペイロード借用（例: `match ref v with | Seen (_, ref m) -> ...`）が、ニッチ値を書き込んだ無効なタグ状態のまま内側型として観測されうるケースが見つかった場合（`Seen` 腕に入った時点では必ず有効な内側値であることが保証されるため通常安全だが、`ref mut` で外側を書き換えるパスを含め健全性を完全検証すること）。
- **S2**: DWARF デバッグ情報（`tests/debugger.mjs`）や `kg/layout.rs` が新レイアウトと食い違い、デバッガで共用体値を読めなくなる場合。
- **S3**: ペイロード抽出・タグ判定の分岐命令が過剰に複雑化し、`-O3` の実行速度がかえって退行するレイアウトが選ばれた場合（バイト単位の単純 `icmp eq`/`icmp ult` で判定できるニッチのみを採用する：D2）。

## 現状と計測

ベースライン（HEAD `8bd761ec`、`benchmarks/algorithm/*/tsuzuri_fp/` の実測 LLVM レイアウト）：

| ADT（`tsuzuri_fp`） | 現行 LLVM サイズ | 命令型相当表現 | 肥大倍率 | 本チケット適用後の見込み |
| --- | ---: | ---: | ---: | ---: |
| `Visit`（`Unvisited \| Seen of i32 * Maybe<i32>`） | 16 B（align 4） | 8 B（`dist`＋`epoch`） | 2.0× | **12 B**（内側 `Maybe<i32>` タグのニッチ値 2 で外側タグ消滅；`Seen` 25% 縮小） |
| `OnePassTrans`（`NoTrans \| Trans of bool * i32 * i32 * ...`） | 24 B | 8 B（ビットパック `i64u`） | 3.0× | **12〜16 B**（`bool` ニッチ値 2 で外側タグ消滅） |
| `Token`（`Literal of ubyte \| Match of i32 * i32`） | 24 B | 4 B | 6.0× | **12 B**（ペイロード内パディング／最小タグ配置） |
| `DecodeEntry`（`Symbol of i32 * i32 \| Invalid` 等） | 32 B | 4 B | 8.0× | **12〜16 B**（複数フィールド配置＋パディングタグ充填） |
| `Maybe<bool>` / `Result<bool, unit>` / `Maybe<Maybe<i32>>` | 2〜12 B | 1〜8 B | 1.5〜2× | **1 B / 1 B / 8 B**（`bool`・内側 `Maybe` タグのニッチ再利用） |

さらに `regex` の `DfaTarget`（`Dead | Match | Uncomputed | State of i32`、8 B）は、Phase 2 以降の値域ニッチや、既存レイアウトでも `i8` タグ＋`i32` の配置整理・配列パックの土台となる。

## 変えてはいけない意味

1. **`@repr(C)` / FFI 型の不変性**: `@repr(C)` や C ABI / ObjC / COM / WASM 公開境界に渡される型には本最適化を適用しない。
2. **すべての値域の完全保存**: 整数全値域（`i32` 全 `2^32` 値等）は勝手にニッチとして奪わない。言語仕様上「絶対に有効値として出現しないビットパターン」のみをニッチとする：
   - `bool`: `2..=255`（有効値は `0`, `1` のみ）
   - 非 null 内部ポインタ（`String`, `Utf8String`, `Array`, `Reference`, `Handle`, `Function`, `Once`, `Box`/非 null 再帰ノードポインタ）: `0`（NULL）
   - 内側 `union` の判別子バイト（有効タグ `0..N` のとき `N..=255` が空き）
   - `char`（UTF-16 ではなく Unicode スカラー値の場合のみ。Tsuzuri の `char` が UTF-16 `u16` 全域を使う場合はニッチなしとして扱う：必ず `docs/language.md` の `char` 定義を確認すること！）
3. **非同期・並行・所有権・Drop 安全性**: ニッチ値で表された nullary ケースをドロップするときは内側ペイロードのドロップを絶対に実行しない（タグ判定を先に通す）。
4. **決定性**: 候補ニッチが複数ある場合の選択順位（オフセット昇順・空き数降順等）を完全決定的に定義し、ホストやハッシュマップ反復順でレイアウトが変わらないようにする。

## 仕様

### Phase 1: 汎用 `Niche` 記述子と再帰ニッチ探索

- `src/llvm_layout.rs` に型ごとの利用可能ニッチを返す `type_niche(ty, layouts) -> Option<NicheInfo>` を導入する（D1）：
  - `NicheInfo { byte_offset: u32, kind: NicheKind, valid_start: u64, valid_end: u64 }`
    - `NicheKind::ByteRange { unused_start: u8, unused_count: u8 }`（`bool` は `unused_start=2, count=254`；`N` ケースの内側タグ `i8` は `unused_start=N, count=256-N`）
    - `NicheKind::NonNullPtr`（単一 nullary ケース用にポインタ値 `0` を使用）
  - レコードおよびタプル型は、全フィールドの `type_niche` を走査し、最も空き数が多く（同率なら最小オフセットの）ニッチを `field_offset + inner.byte_offset` として上位へ伝播する。
  - 再帰型（サイクル）は訪問中セットで無限再帰を防止する。
- `union` のケース集合が「ペイロード付きケースがちょうど 1 個、かつ nullary ケースが `K >= 1` 個」であり、そのペイロード型の `type_niche` が `K` 個以上の空き値を持つ場合、外側タグを省略して `UnionLayout::Niche { payload_case, niche, nullary_encodings }` を選択する（D2）。
  - 例：`Maybe<bool>` = 1 B、`Maybe<Maybe<T>>` = `sizeof(Maybe<T>)`、`Visit`（`Unvisited | Seen of i32 * Maybe<i32>`）= 12 B、`OnePassTrans` = 12 B。

### Phase 2: ペイロード内パディングへの外側タグ充填（Tag-in-Padding）

- ニッチ最適化が適用できない多ペイロード `union`（例: `Token = Literal of ubyte | Match of i32 * i32`、`DecodeEntry`、`Result<A, B>` 等）について：
  - 各ケースのフィールド整列配置（`PM01` の降順ソート）の後に、**全ペイロードケースで共通に空いているパディングバイト（または最大ペイロード末尾のパディング領域）**があるかを検査する（D3）。
  - 共通の空き位置（先頭または末尾パディング）へ `i8`/`i16` タグを配置した方が全体の `size`（アライン切り上げ後）が小さくなる場合、そのオフセットにタグを置く `UnionLayout::Tagged { tag_offset, ... }` を選ぶ。
  - さらにペイロード先頭に小フィールドがあるケースでは、外側タグ 1 バイトを先頭に置いた状態で各ケースのフィールドをオフセット 1 以降に詰めて配置（`offset 1` から `ubyte` フィールドを置く等）する「共有プレフィックスタグ配置」を評価し、最小サイズを選ぶ（例: `Literal of ubyte | Match of i32 * i32` が `{ i8 tag, [3 pad], i32, i32 }` = **12 B** に収まる。現行は内側構造体や 8 B アラインの影響で 24 B）。

### Phase 3: コード生成・DWARF・知識グラフの共通記述子統一

- `src/llvm.rs`・`src/llvm_control.rs`・`src/llvm/emitter_expr.rs` の union 構築・タグ読み・ペイロード GEP・コピー・ドロップが、`UnionLayout` の汎用メソッド（`emit_union_tag`, `emit_union_construct`, `emit_union_payload_ptr`）だけを通るように統一する。
- `src/llvm_debug.rs`（DWARF `DW_TAG_variant_part`）と `src/kg/layout.rs` を `UnionLayout` に同期し、デバッガ・知識グラフの表示も正確にする（D4）。

## 設計

- **ニッチ判定命令の単純性**:
  - `ByteRange` ニッチ（`unused_start..unused_start+K`）のタグ読みは、対象バイトを `load i8` して `icmp ult i8 %b, unused_start` ならペイロードケース、そうでなければ nullary ケース（`switch` または `sub i8 %b, unused_start`）の 1〜2 命令で完了する。
  - `NonNullPtr` ニッチは既存の `icmp eq ptr %p, null` と完全互換。
- **不変性チェック**: `payload` が valid なとき、`niche` 位置のバイトは常に `valid_start..=valid_end` に収まることを、型生成（`bool` は `0/1`、内側 union タグは `0..N`、非 null ポインタは非 0）が不変条件として保証する。したがってペイロードケース構築時には外側タグ書き込み命令自体が不要になる！
- **パディングバイトの初期化**: `UnionLayout::Tagged` でタグをペイロード内パディングへ置いた場合、ペイロードを書き込む際にタグバイトを上書きしないよう、フィールド単位ストアまたはタグ位置を除いたコピーを行う（最重要の安全性ポイント）。

## 実装手順

1. `src/llvm_layout.rs` の全 `UnionLayout` 参照箇所（`llvm.rs`, `llvm_control.rs`, `emitter_expr.rs`, `llvm_debug.rs`, `kg/layout.rs`）を棚卸しする。
2. `char` や各組み込み型の有効値域を `docs/language.md`・`src/llvm_layout.rs` で確認し、安全に証明できるニッチ種別（`bool`・非 null ポインタ・内側 union タグ）だけを `type_niche` に実装する。
3. Phase 1（再帰ニッチ＋複数 nullary ケース収容）を実装し、`tests/value_layout.rs`・`tests/union_types.rs` を通す。
4. Phase 2（パディング内タグ充填・オフセット 1 からのフィールド詰め配置）を実装し、ペイロード書き換え時のタグ保護を徹底する。
5. `src/llvm_debug.rs` と `src/kg/layout.rs` を更新し、`tests/debug_info.rs`・`tests/debugger.mjs`・`tests/kg.rs` を通す。
6. Native `-O0`/`-O3`・WASM `-O0`/`-O3` で全テストと `benchmarks/algorithm/run.mjs` を検証する。

## テスト計画

- **レイアウトサイズ固定テスト**（`tests/value_layout.rs`）:
  - `Maybe<bool>` == 1 B、`Result<bool, unit>` == 1 B、`Maybe<Maybe<i32>>` == 8 B（外側タグ 0 B）。
  - `union MultiNullary = | A | B | C | D of { flag: bool, x: i32 }` == 8 B（`bool` ニッチ 2, 3, 4 で外側タグ消滅）。
  - `Visit` 相当（`Unvisited | Seen of i32 * Maybe<i32>`）== 12 B。
  - `Token` 相当（`Literal of ubyte | Match of i32 * i32`）== 12 B。
  - `@repr(C)` 型が影響を受けないこと。
- **全値域・破壊耐性・ドロップテスト**（`tests/union_types.rs`・`tests/user_drop.rs`）:
  - `i32::MIN`, `0`, `-1`, `i32::MAX`、空配列・非空配列、全 `bool` 値、ネストした `Maybe<Maybe<DropVal>>` の構築・`match`・コピー・ドロップを網羅検証。
  - `ref` 借用したペイロード経由の読み取りと、`ref mut` で外側 union を別ケースへ書き換える操作のテスト。
  - タグがパディング内に置かれた union で、`match` → ペイロード更新・コピーを行ってもタグが絶対に壊れないこと。
- **デバッグ情報・知識グラフ**: `tests/debug_info.rs`・`tests/debugger.mjs`・`tests/kg.rs`。

## ドキュメント

- [docs/architecture/03-frontend-and-types.md](../docs/architecture/03-frontend-and-types.md) および [docs/architecture/05-llvm-wasm-and-abi.md](../docs/architecture/05-llvm-wasm-and-abi.md) の値レイアウト・ニッチ最適化節を更新する。
- ユーザー可視の言語契約変更はないため `docs/language.md`・`Tsuzuri-Reference` は不要（必要ならメモリレイアウト注記のみ確認）。

## 受け入れ条件

- [x] `bool`・非 null ポインタ・内側 `union` タグに対する再帰ニッチ探索と複数 nullary ケースのニッチ収容が動作する。
- [x] 多ペイロード `union` でパディング内タグ充填／共有プレフィックスタグ配置により不要なサイズ膨張が解消される。
- [x] `dijkstra/tsuzuri_fp` の `Visit`、`regex/tsuzuri_fp` の `OnePassTrans`、`deflate/tsuzuri_fp` の `Token`/`DecodeEntry` の LLVM 型サイズがベースラインより有意に縮小し、RSS または実行速度が改善する。
- [x] `tests/value_layout.rs`・`tests/union_types.rs`・`tests/debug_info.rs`・`tests/debugger.mjs` を含む Native/WASM `-O0`/`-O3` 全テストが通過する。

## 落とし穴

- **ペイロード全体ストアによるパディング内タグ破壊**: Phase 2 でタグをペイロードのパディング位置へ置いた場合、ペイロード型全体を `store %Payload` で書き込むと LLVM がパディング領域に `undef`/ゴミを上書きしてタグを破壊する！タグ充填を使う場合は「ペイロードのフィールド単位でストアする」か「タグを書き込む順序を必ずペイロードストアの後にする」不変条件を徹底すること。
- **内側 `ref` 借用の有効性**: `match` でペイロードケースの腕に入ったときだけ内側フィールドへのポインタを取るため、その時点ではニッチバイトは必ず内側型の有効値（例: `bool` の `0` or `1`）になっている。この不変条件を破る未初期化参照を作らないこと。
- **16-bit `char` の値域**: Tsuzuri の `char` が UTF-16 コード単位（`0..=65535` 全域）であればニッチはない。思い込みで `char` ニッチを入れないこと（D5）。

## 対象外

- ユーザー定義の整数部分範囲型（`0..=100` 等）からの自動ニッチ推論（将来拡張）。
- `@repr(C)` / FFI 共用体のレイアウト変更。
- ビットフィールド単位（1 バイト未満）のサブバイトパック（例: `DfaTarget` の 30-bit 整数＋2-bit タグを 4 B に詰める変換。値域が変わるためコンパイラ自動最適化では行わず、必要なら明示型で行う）。

## 決定事項

- **D1**: ニッチ探索は「型が意味論上取りえないビットパターン」のみをソースとし、レコード・タプル・ネスト `union` を再帰走査する。
- **D2**: Phase 1 のニッチ収容はバイト単位の非 null ポインタ判定または連続バイト範囲判定（`icmp ult` 1 命令でペイロードケースと判定できる形）に限定し、実行時分岐コストの増加を防ぐ。
- **D3**: Phase 2 のパディング充填／プレフィックス配置は、ペイロードをフィールド単位構築または「ペイロード書き込み後にタグ書き込み」でタグ破壊が構造的に起きない形でのみ有効化する。
- **D4**: `src/llvm_debug.rs` と `src/kg/layout.rs` を同一 PR 内で `UnionLayout` に同期し、デバッグ情報・知識グラフの乖離を許さない。
- **D5**: `char` にニッチを設けるか否かは `docs/language.md` の `char` 表現契約で有効値外が存在する場合のみとし、全域を使う表現ならニッチ対象から外す。

## 完了の記録（2026-12-16）

- Phase 1: `src/llvm_layout.rs` に `NicheKind`（`NegativeLength { base }`・`NullPointer`・`NullDescriptor`・`ByteRange { unused_start, unused_count, is_bool }`）と `type_niche` によるタプル・レコード・非 `Drop` 内側共用体の再帰ニッチ探索および複数 nullary／`unit` ペイロード収容を実装した。`bool` 葉を使う場合は当該葉を `i8` へ拡張して LLVM／`--backend fast` の `i1` ビット切り詰めを防止し、UTF-16 全域（`0..=65535`）を取る `char` はニッチ対象から除外した。
- Phase 2: `UnionLayout::TagInPadding` を追加し、単一型ペイロードの内部／末尾パディングへのフラットタグ挿入（`OnePassTrans`: 24 B → 16 B、`Maybe<OpFrame>`: 32 B → 24 B）および多ペイロード共用体の共通パディング充填（`Prefilter`: 104 B → 96 B、`RecPad`: 24 B → 16 B、`SmallPad`: 12 B → 8 B、`Holder`: 48 B → 32 B）を実装した。`store_preserving_padding` により `Assign`・ムーブ元ゼロクリア・`clone_value` でパディング内タグが絶対に破壊されないことを保証した。
- Phase 3: `src/llvm.rs`・`src/llvm/emitter_expr.rs`・`src/llvm/constants.rs`・`src/llvm_return_slot.rs`・`src/llvm_abi.rs`・`src/llvm_debug.rs`・`src/runtime/tsuzuri.natvis`・`src/kg/layout.rs` を統一 `UnionLayout` に同期した。主要縮小実績: `Maybe<bool>` 2→1 B、`Result<bool, unit>` 2→1 B、`Maybe<Maybe<i32>>` 12→8 B、`MultiNullary` 12→8 B、`Visit` 16→12 B、`OnePassTrans` 24→16 B、`Prefilter` 104→96 B、`Holder` 48→32 B。
- `tests/value_layout.rs`・`tests/union_types.rs`（Native/Wasm32 `-O0`/`-O3` および `--backend fast`）・`tests/debug_info.rs`・`tests/kg.rs`・`tests/debugger.mjs`・`tests/benchmark_algorithm.mjs`・`fast_backend` がすべて通過した。

