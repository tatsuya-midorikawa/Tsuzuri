# Invalid numeric literal or suffix

## Why
A number is followed by letters that are not a type suffix (`E0001`). A suffix is a lowercase short suffix (`y`, `uy`, `s`, `us`, `i`, `u`, `il`, `ul`, `q`, `iq`, `uq`, `n`, `hf`, `f`, `lf`, `qf`, `hm`, `m`, `qm`, `r`, `qr`, `fx`, `qfx`), a numeric type name (`i8` to `i128u`, `f16` to `f128`, `d32` to `d128`, `r64`, `r128`, `byte`, `sbyte`, `ubyte`), or `I` for a bigint. Legacy `l`, `L`, `UL`, `F`, `M` and Rust's `u8` are not suffixes.

## Bad
```tsuzuri
def limit :: unit -> i8u = \_ -> 255u8
```

## Good
```tsuzuri
def limit :: unit -> i8u = \_ -> 255uy
```
`255i8u` is the type-name form of the same literal; `tsuzuri fmt` normalizes it to `255uy`.

## See also
- `numeric_separator_misplaced`
- `integer_literal_out_of_range`
