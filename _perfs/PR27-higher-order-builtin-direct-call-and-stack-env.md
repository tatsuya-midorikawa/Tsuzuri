# PR27: 高階組み込み関数（`Array.update`・`Mutex.with_lock`・`RwMutex.with_*`・`Anchor.*`・`OnceValue.get`・`Routine.with_locked_thread`・`Domain.run` 等）における非エスケープラムダの直接展開と捕捉環境スタック化

| 項目 | 内容 |
| --- | --- |
| ID | PR27 |
| 分類 | 実行速度・メモリ確保削減（高階組み込み呼び出しでのクロージャ環境ヒープ確保と間接呼び出しの完全除去） |
| 優先度 | P1（ホットパスで `Array.update` や `Mutex.with_lock` に捕捉付きラムダを渡すとスループットが半減する性能の罠を解消する） |
| 規模 | M |
| 依存 | [PR03](_completed/PR03-zero-cost-abstractions.md), [PM06](_completed/PM06-allocation-elimination.md), [PM02](_completed/PM02-closure-representation.md) |
| 後続 | ([A52](../_features/A52-scoped-callback-exclusive-borrow-capture.md)) |
| 関連 | [PB33](PB33-on-demand-closure-adapters.md), [C01](../_features/_completed/C01-consuming-update.md), [TZ06](../_features/_completed/TZ06-sync.md) |
| 状態 | todo |
| 起票 | 2026-12-07（`roux-webserver` 検証の `tsuzuri-kqueue` v1 における `Array.update` ヒープクロージャ確保ボトルネックの実測から起票） |
| 承認 | 不要（言語仕様・評価順序・トラップ・ロック解放意味論を 1 bit も変えないコード生成最適化） |
| 改善する劣位 | `src/call_specialization.rs` の非エスケープ関数値特殊化がユーザー定義関数と `Seq.*` のみを対象としており、`Array.update`・`Mutex.with_lock` 等のコンパイラ高階組み込みへ捕捉付きラムダを渡すと毎回 `@tz.alloc` / `@tz.free` と間接呼び出しが発生する |
| 主な影響ファイル | `src/call_specialization.rs`, `src/llvm.rs`, `src/llvm_escape.rs`, `src/llvm_bulk.rs`, `tests/call_specialization.rs`, `tests/storage.rs`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | 局所変数を捕捉するラムダを渡した `Array.update`・`Mutex.with_lock`・`RwMutex.with_read` ループの `alloc_calls`（目標: `0`）・実行時間・生成 IR 命令数（native / WASM / `--backend fast`） |

## 目的

[PR03](_completed/PR03-zero-cost-abstractions.md) と [PM06](_completed/PM06-allocation-elimination.md) により、ユーザー定義の高階関数（`List.map`・`Maybe.bind` 等）に渡す非エスケープラムダはすでに直接呼び出し・スタック捕捉環境へ最適化されている。一方、コンパイラ組み込みとして直接 IR 生成される高階関数群はその対象から漏れていた。

本チケットでは、コールバックをその場の呼び出し中にのみ同期実行して外へ逃がさないすべての高階組み込み関数に対し、**捕捉環境のヒープ確保ゼロ（直接インライン展開またはスタック環境直接呼び出し）** を保証する。

## 現状と計測（Apple M1 Max, `roux-webserver` 検証）

`roux-webserver` 検証において、イベントループ内の接続テーブル更新を最初は `conns = Array.update fd (\c -> ... local_vars ...) conns` で記述したところ、リクエストごとにクロージャ環境の `@tz.alloc` / `@tz.free` と間接関数呼び出しが発生し、フラット配列直接更新版（v2）と比べて以下の劇的な性能劣化が観測された：

| ワークロード | `Array.update` 捕捉ラムダ版 (v1) | フラット配列直接更新版 (v2) | `Array.update` クロージャ確保による損失 |
| --- | ---: | ---: | ---: |
| `Plaintext` (HTTP/1.1) | 47,500 req/s | **76,289 req/s** | **-37.7%**（1.61x 低下） |
| `Plaintext (h2c)` | 219,000 req/s | **484,084 req/s** | **-54.8%**（2.21x 低下） |

コードベース上の原因は明確である：
- `src/call_specialization.rs` の `transparent` / `borrow_sites` および `src/llvm_escape.rs` の非エスケープ判定は、通常の関数定義（`TypedExprKind::Call` の既知関数）と一部の `Seq` ヘルパーのみを検査している。
- そのため以下のコンパイラ組み込み（`Builtin`）にラムダや部分適用を直接渡した場合でも、「未知の消費先へ関数値を渡した（エスケープした）」と保守判定され、16B 超または非即値の捕捉環境が毎回ヒープ確保され、組み込み補助関数（`@tz.builtin.Array.update.$mono.N` 等）の中で関数ポインタ間接呼び出しが行われる：
  - `Array.update`（`Builtin::ArrayUpdate`）
  - `Mutex.with_lock`（`Builtin::MutexWithLock`）
  - `RwMutex.with_read` / `RwMutex.with_write`（`Builtin::RwMutexWithRead` / `RwMutexWithWrite`）
  - `Anchor.read` / `Anchor.read_shared` / `Anchor.update`
  - `OnceValue.get`（初期化クロージャが未初期化時のみ同期実行され保持されない形態の場合。構造体内に初期化関数を保持する型の場合は対象外として区別する！）
  - `Routine.with_locked_thread`
  - `ObjC.with_autorelease_pool`
  - `Domain.run`（ただし `Domain` のトラップ境界ヘルパー経由で呼ぶ ABI 規約は維持し、環境構造体だけを呼び出し側スタック `alloca` に置いてポインタ渡しする！）

## 仕様（案）

### 変えてはいけない意味

1. **引数評価順序（左から右）**: `Array.update index updater values` では `index` → `updater`（捕捉式）→ `values` の評価順と、`index` 境界検査が `updater` 実行より先に行われる順序を厳密に保つ。
2. **一意所有／共有時の `Array.update` 意味論（C01）**: 配列が一意所有なら in-place 更新、共有なら複製してから対象要素のみ更新し、旧要素の `Drop` と新要素の書き込み順序を一切変えない。
3. **ロック・スレッド固定・autorelease pool・`Domain` 境界の契約**:
   - `Mutex.with_lock` / `RwMutex.with_*`: ロック獲得失敗（再入・デッドロック）のトラップ報告、クリティカルセクション前後のメモリバリア（acquire/release）、`tzr_held` 記録を 100% 維持する。
   - `Routine.with_locked_thread` / `ObjC.with_autorelease_pool`: M 固定・pool push/pop のネスト順序とブロッキング境界を 100% 維持する。
   - `Domain.run`: トラップ捕捉（`setjmp` / VEH 境界）を跨ぐため、本体のインライン展開によって `setjmp` 呼び出し関数フレームのローカル変数が破壊されないよう、`Domain.run` 本体ラッパーは関数呼び出し境界を保ったまま**捕捉環境のみを呼び出し元スタック `alloca` に配置**する。

### 設計

1. **直接インライン出力（`Array.update`・`Mutex.with_lock`・`RwMutex.with_*`・`Routine.with_locked_thread`・`ObjC.with_autorelease_pool`・`Anchor.*`）**:
   - 実引数の関数式がリテラルラムダ（`TypedExprKind::Lambda`、または既知の非エスケープ束縛ラムダ）である場合、`%tz.closure` 値自体を構築せず、組み込みの前処理（境界検査やロック獲得）→ ラムダ本体の直接 emit → 後処理（要素書き戻しやロック解放）を `FunctionEmitter` 内で直接出力する（または `PM06` の `frame_closure` スタック環境＋既知関数直接呼び出しワーカーを生成する）。
   - これにより `-O0` でもクロージャのヒープ確保が **0 回**になり、`-O3` ではループ内の `Array.update` が手書きの配列添字読み書きと **命令単位で同一**の機械語に畳み込まれる。
2. **`PM06` スタック環境の対象拡大**:
   - 関数変数を経由するケースや `Domain.run` のように関数ポインタ渡しが必要な組み込みについても、組み込み側がクロージャ値を呼び出し完了後に保持せず `Drop` しない（または借用呼び出し規約で受ける）ことを `llvm_escape.rs` に登録し、1 KiB 以下（関数合計 4 KiB 以下）の捕捉環境を入口 `alloca` に置く。
3. **`--backend fast` との整合**:
   - 型付き IR または共通特殊化層で行える部分は `--backend fast` にも効かせ、LLVM 専用パスの場合も `--backend fast` の動作・意味論が 100% 一致することを保証する。

## テスト計画

- `tests/storage.rs` および `tests/call_specialization.rs` に、複数ローカル変数（32B〜256B：16B 即値枠を超える捕捉！）を捕捉するラムダを `Array.update`・`Mutex.with_lock`・`RwMutex.with_read`・`RwMutex.with_write`・`Routine.with_locked_thread`・`Domain.run` に渡した際、`Alloc.since` / tracked allocator でのクロージャ環境確保回数が **`0` 回**であることを検証するテストを追加する。
- `Array.update` に非 `Copy` 要素（`string`・ユーザー定義 `Drop` 型）や共有配列（複数参照時コピー経路）、範囲外 `index`（ラムダ本体が実行されず捕捉値がリークなく解放されること！）を渡す境界テストを native / WASM × `-O0` / `-O3`（ASan 含む）で検証する。
- `Domain.run` 内で捕捉変数を読み取ってから `assert false` でトラップさせた際、捕捉変数の解放とエラー捕捉が従来どおり安全に動作することを検証する。

## 受け入れ条件

- [ ] 16B を超えるローカル環境を捕捉するラムダを `Array.update`・`Mutex.with_lock`・`RwMutex.with_*`・`Routine.with_locked_thread`・`Domain.run`（および macOS の `ObjC.with_autorelease_pool`）に直接渡したとき、クロージャ環境のヒープ確保が 0 回になる。
- [ ] `-O3` において一意所有配列に対する `Array.update idx (\x -> x + k) arr` ループに間接呼び出し・`@tz.alloc` が一切残らない。
- [ ] 評価順序・範囲外トラップ時のクリーンアップ・ロック解放・ASan / TSan・全ターゲット一致が保たれている。

## 対象外

- ラムダ内での `ref mut` 排他借用変数の捕捉解禁（型・所有権検査の拡張であり、[A52](../_features/A52-scoped-callback-exclusive-borrow-capture.md) で扱う）。
