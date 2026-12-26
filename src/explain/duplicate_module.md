# Module declared by more than one file

## Why
Two files give the same module name: the same full name, or distinct full names sharing an internal name after stripping the default namespace (`E1011`). Examples are `text` because two files are needed.

## Bad
```text
a/Util.tz: namespace App
           def one :: i64 = 1
b/Util.tz: namespace App
           def two :: i64 = 2
$ tsuzuri check .
./b/Util.tz:1:11: error[E1011]: module 'App::Util' is declared by more than one file; rename a file or change its namespace

# With default namespace App:
Geometry/Point.tz: def one :: i64 = 1
Other/Point.tz:    namespace Geometry
                   def two :: i64 = 2
$ tsuzuri check .
./Other/Point.tz:1:11: error[E1011]: module 'Geometry::Point' and module 'App::Geometry::Point' have the same internal name 'Geometry.Point'; change the namespace of one of them, or rename a file
```

## Good
```text
a/Util.tz:  namespace App
            def one :: i64 = 1
b/Util.tz:  namespace Lib
            def two :: i64 = 2
```
Change one file's namespace, or rename one of the files.

## See also
- `invalid_module_name`
- `reserved_std_namespace`
