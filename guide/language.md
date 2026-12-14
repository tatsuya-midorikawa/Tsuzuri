# Tsuzuri guide: language

## Modules, namespaces, packages
- One file = one uppercase module (`point.tz` is E1011): `.tz` code, `.tt` classes, `.tc` one builder. All files under root load; root `Main.tz` is entry.
- Namespace: first-line `namespace A::B`, else package namespace + dirs. `::` joins namespaces/modules, `.` members (`Geometry::Shape.area`); `using Geometry` gives `Shape.area`. `union Shape` in `Shape.tz` gives `Shape.Rect`.
- Decls are public; `private` is module-local; `export` is for C/WASM hosts. Std names (`Array`, `IO`...) cannot name a root file.
- `Tsuzuri.toml`: `[package]` (`name`, `version`, `namespace`); `[dependencies]` (`path`, `git`+`rev`, or `version`); `tsuzuri fetch .` writes `Tsuzuri.lock`. Call deps by namespace.
```tsuzuri project=geo file=Geometry/Shape.tz
union Shape =
    | Circle of i64
    | Rect of i64 * i64

def area :: ref Shape -> i64 = \s ->
    match s with
    | Circle r -> 3 * r * r
    | Rect (w, h) -> SCALE * w * h

private const SCALE: i64 = 1
```
```tsuzuri project=geo file=Main.tz run=15
using Geometry

def main :: unit -> i32 = \() ->
    let r = Shape.Rect (3, 4)
    do! IO.puts (Shape.area r + Geometry::Shape.area (Shape.Circle 1))
    0
```

## Declarations
- `record Point { x: i64, y: i64 }`: build `Point { x: 1, y: 2 }`, read `p.x`, update `{ p with y = 5 }`. Generic: `record Pair<'a, 'b> { first: 'a, second: 'b }`.
- `union Color = | Red | Rgb of i64 * i64 * i64`: one payload per case (a tuple for several); unions may be recursive.
- `type Id = i64` is a transparent alias. `const LIMIT: i64 = 100` (`UPPER_SNAKE_CASE`) is compile-time.
- `deriving (Eq, Ord, Display, Hash, Default)` follows a record or union; `Ord` needs `Eq`.
- `Maybe<'a>` (`Some x`/`None`), `Result<'a, 'e>` (`Ok x`/`Error e`), subject last: `Maybe.map f m`, `Maybe.bind f m`, `Maybe.or d m`, `Result.map_err f r`. `Maybe.get` traps on `None`.
- There is no `let (a, b) = pair`: use `match` or a lambda pattern.

## Control flow and patterns
- `if c then a elif d then b else e` is an expression. Conditions are `bool` only.
- `match v with | p when c -> e | _ -> d` must be exhaustive (E1021). Patterns: literals, `_`, tuples, records `{ x = a }`, cases, lists `[|a|]` and `h :: t`, arrays `[a, b]`, `p | q`, `p as all`.
- Guard clauses right after `->` match the arguments; `where` holds shared values.
- `for x in xs do` walks arrays, lists, `Vec`, strings, ranges and `Seq`; `a .. b` / `a ..= b` include `b`, `a ..< b` excludes `b`, `a <.. b` / `a <..< b` exclude `a`. `for i = a to b do` is E0002 with `do!` / `let!`. `while c do`, `break`, `continue`.
- `def rec f` recurses (mutual: `and`). Direct self tail calls loop unless taking a borrow (`ref T`) or fn value; bare non-Copy params borrow, so use `own T` to loop.
```tsuzuri run=Point%20%7B%20x%3A%201%2C%20y%3A%205%20%7D%20true%20big
record Point { x: i64, y: i64 } deriving (Eq, Ord, Display)

def classify :: i64 -> string = \n ->
    | 0 -> "zero"
    | v when v > big -> "big"
    | otherwise -> "small"
    where
        big = 50

def main :: unit -> i32 = \() ->
    let p = Point { x: 1, y: 2 }
    let q = { p with y = 5 }
    do! IO.puts $"{q} {p < q} {classify 70}"
    0
```

## Generics and type classes
- `'a` is a type variable. A local `let` function is not generic: use a `def`.
- Constraints: `def add :: Add<'a> => own 'a -> own 'a -> 'a = \x y -> x + y`; several: `(Add<'a>, Copy<'a>) =>`. A call without the instance is E1005.
- A bare `'a` parameter borrows; write `own 'a` to consume or return it.
- Built-in classes: `Add Sub Mul Div Rem Neg Pow`, `Eq Ord`, `Display` (`str x`), `Hash`, `Default`, `Parse` (`let n: Maybe<i64> = Parse.parse (ref "42")`), `Drop`; markers `Copy Send Sync`.
- A class goes in a `.tt` file, instances in `.tz`; call a method via its module: `Shapes.Shape.area x`. `instance Add<P> { fn add a b = ... }` gives `+`; `instance Eq<'a> => Eq<Box<'a>>` is conditional. One instance per class and type.
- `dyn C` holds any value with a `C` instance (`Dyn.of v`).
```tsuzuri project=classes file=Shapes.tt
class Shape<'a> {
    def area :: ref 'a -> i64
}
```
```tsuzuri project=classes file=Main.tz run=10%2014
record Sq { side: i64 }
record Rect { w: i64, h: i64 }

instance Shapes.Shape<Sq> { fn area s = s.side * s.side }
instance Shapes.Shape<Rect> { fn area r = r.w * r.h }

def total :: Shapes.Shape<'a> => ref ['a] -> i64 = \xs ->
    let mut sum = 0
    for x in xs do
        sum = sum + Shapes.Shape.area x
    sum

def main :: unit -> i32 = \() ->
    let squares = [Sq { side: 1 }, Sq { side: 3 }]
    let mixed: [dyn Shapes.Shape] = [Dyn.of (Sq { side: 2 }), Dyn.of (Rect { w: 2, h: 5 })]
    do! IO.puts $"{total squares} {total mixed}"
    0
```

## Computation expressions and effects
- Failures are values; traps (`assert`, bounds, `/ 0`) abort. `@checked` raises `OverflowException`, caught in the same fn by `try @checked x + 1 with | e -> e` (no cross-fn unwinding).
- `IO<T>` is an action that runs only when bound. In `main`, `do! a` runs `a` and `let! x = a` binds its result. `IO { ... }` builds an action to return.
- In a body returning `Maybe` or `Result` (or in `Maybe { }`, `Result { }`), `let! x = m` unwraps, the first `None` or `Error` skips the rest, and `return v` wraps.
- `return` only ends a builder block; it is not an early exit. `and!` runs left to right. `match! m with` unwraps, then matches.
- A `.tc` file is one builder (`Bind`, `Return`...): `Name.tc` gives `Name { ... }`.

## Concurrency and parallelism
- `tzroutine { ... }` spawns a goroutine and returns `()`; `main`, exports, tests and benches wait for theirs.
- It captures owned or Copy `Send` values (a reference or `Rc` is E1013); share with `Arc.share`, mutate through `Atomic` or `Mutex`.
- Use `WaitGroup`, `Channel` and `select`, `Job` (`spawn`, `wait`), `ErrGroup` (first error); `Routine.scope (ref s) n f` returns `n` results.
- `Parallel.init n f`, `Parallel.map f xs`, `Parallel.reduce z f xs`, `Parallel.sum xs` split arrays into fixed chunks; call them with every argument.
- `task { }`, `Task`, `Async` and `Net.*_async` were removed (E1040).
```tsuzuri run=7%20is%20odd
def half :: i64 -> Result<i64, string> = \n ->
    if n % 2 == 0 then Ok (n / 2) else Error $"{n} is odd"

def quarter :: i64 -> Result<i64, string> = \n ->
    let! h = half n
    let! q = half h
    return q

def main :: unit -> i32 = \() ->
    let squares = Parallel.init 4 (\i -> i * i)
    match quarter (Array.sum squares) with
    | Ok q -> do! IO.puts q
    | Error e -> do! IO.puts e
    0
```

## Strings, characters, numbers
- `string` is UTF-16: `s.length` and `s[i]` (`i16u`) count units. `u8"..."` is `utf8string` (bytes). `char` (`'a'`) is a UTF-16 unit, `utf8char` a scalar. Copy with `strdup s`.
- `$"x = {x}, {f:.2}, {n:>4}"` interpolates (`{{` is a brace). `str v` uses `Display`.
- Omit suffixes when context fixes type (`const XS: [i16u] = [3, 4]`, else `i32`/`f64`); else short suffixes: `10y` (`i8`/`sbyte`), `10uy` (`i8u`/`byte`/`ubyte`), `3us`, `5il`, `1.5f`, `1200m`, `5n` (`bigint`), `0.1r`/`0.1qr`, `12.50fx`/`qfx` (`0..=18`/`38`); `tsuzuri fmt` normalizes.
- `as` converts numbers: narrowing wraps, float to int truncates/saturates (NaN -> 0). For `char` use `Char.to_u16`.

## Style
- 4 spaces, <=3 indent levels (flatten with `let!`/helpers), align `match`/`|`, 1 stmt/line, 80 cols (100 for types), never split display/error strings.
- Prefer `def f :: T = \x ->` + indented blocks, `UPPER_SNAKE_CASE` `const`, short `snake_case` names (C-style, never repeat module name in `Module.fn`), ~48-line fns, top `///` what/why comments, no wrapper `type` aliases or unjustified `@inline`.

## Std map
Call std functions qualified, subject last: `Map.insert k v m`. Signatures: `tsuzuri guide std Array`.
- `Array` (`[T]`), `List` (`[|T|]`): `init`, `map`, `filter`, `fold`, `sum`, `sort`, `rev`. `Vec`: `push_owned`, `add`, `pop`, `to_array`.
- `String`, `Utf8String`: `split`, `join`, `find`, `replace`, `sub`, `trim`. `Char`, `Unicode`.
- `Maybe`, `Result`, `Seq` (lazy). `Map`, `Set` (ordered), `HashMap`, `HashSet`: `insert`, `get`, `has` or `contains`, `remove`, `iter`.
- `Int` (`abs`, `min`, `checked_add`), `Math` (`sqrt`, `pi`), `BigInt`, `Random`.
- `IO`, `File` (`reads`, `writes`), `Dir`, `Path`, `Env` (`args`), `Process`, `Time`, `Json`, `Regex`, `Format`, `Debug`.
- `Routine`, `Parallel`, `Channel`, `Job`, `Atomic`, `Mutex`, `DataChannel`, `Rc`, `Arc`, `Arena`, `Owned`; `Test`, `Gen`, `Bench`.
