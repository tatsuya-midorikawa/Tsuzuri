# Win32 Metadata Test Fixture (W27)

`Fixture.winmd` is compiled from `Fixture.cs` with the C# compiler so `src/winmd.rs` and
`src/bindgen_winmd.rs` are tested against an independent compiler's ECMA-335 output.

To regenerate `Fixture.winmd` on Windows:

```powershell
& "C:\Windows\Microsoft.NET\Framework64\v4.0.30319\csc.exe" /nologo /target:library /unsafe /out:tests\fixtures\winmd\Fixture.winmd tests\fixtures\winmd\Fixture.cs
```

Then update `FIXTURE_SHA256` in `tests/bindgen_winmd.rs` if `Fixture.cs` changed.
