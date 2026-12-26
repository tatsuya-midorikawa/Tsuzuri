use super::*;

#[cfg(test)]
mod tests {
    use super::*;

    fn project(sources: &[(&str, &str)], input: &str) -> (TemporaryDirectory, Project) {
        let directory = TemporaryDirectory::new(&env::temp_dir()).unwrap();
        for (name, text) in sources {
            fs::write(directory.path.join(name), text).unwrap();
        }
        let project = Project::load(&directory.path.join(input)).unwrap();
        (directory, project)
    }

    fn std_sources(project: &Project) -> usize {
        project
            .sources
            .iter()
            .filter(|source| source.origin == ModuleOrigin::Std)
            .count()
    }

    #[test]
    fn for_doc_example_replaces_main_and_keeps_the_other_modules() {
        let (directory, _) = project(
            &[
                ("Main.tz", "def main :: unit -> i32 = \\_ -> 0\n"),
                ("Lib.tz", "def one :: i64 = 1\n"),
            ],
            "Main.tz",
        );
        let example =
            Project::for_doc_example(&directory.path, "Lib.one()\n", TargetProfile::host())
                .unwrap();
        let main = example
            .sources
            .iter()
            .find(|source| source.relative_path == Path::new("Main.tz"))
            .unwrap();
        assert_eq!(main.text, "Lib.one()\n");
        assert!(example.sources.iter().any(|source| source.name == "Lib"));
        assert_eq!(
            example.sources[example.root].relative_path,
            Path::new("Main.tz")
        );
    }

    #[test]
    fn for_doc_example_adds_main_to_a_library() {
        let directory = TemporaryDirectory::new(&env::temp_dir()).unwrap();
        fs::write(directory.path.join("Lib.tz"), "def one :: i64 = 1\n").unwrap();
        let example =
            Project::for_doc_example(&directory.path, "Lib.one()\n", TargetProfile::host())
                .unwrap();
        assert!(!directory.path.join("Main.tz").exists());
        assert!(
            example
                .sources
                .iter()
                .any(|source| source.relative_path == Path::new("Main.tz")
                    && source.text == "Lib.one()\n")
        );
    }

    #[test]
    fn for_doc_example_loads_only_the_std_modules_it_names() {
        let directory = TemporaryDirectory::new(&env::temp_dir()).unwrap();
        fs::write(directory.path.join("Lib.tz"), "def one :: i64 = 1\n").unwrap();
        let plain = Project::for_doc_example(&directory.path, "Lib.one()\n", TargetProfile::host())
            .unwrap();
        let json = Project::for_doc_example(
            &directory.path,
            "let _v = Json.Null\nLib.one()\n",
            TargetProfile::host(),
        )
        .unwrap();
        assert!(std_sources(&json) > std_sources(&plain));
    }

    #[test]
    fn validate_rejects_the_overflow_report_with_freestanding_and_header_output() {
        let report = BuildOptions {
            overflow_report: true,
            ..BuildOptions::default()
        };
        assert!(report.validate().is_ok());
        for (options, message) in [
            (
                BuildOptions {
                    emit: Emit::Object,
                    freestanding: true,
                    ..report
                },
                "--overflow-report cannot be combined with --freestanding: the report is written through the C library",
            ),
            (
                BuildOptions {
                    emit: Emit::Header,
                    ..report
                },
                "--overflow-report is not valid for header, kernel, or bindings output",
            ),
            (
                BuildOptions {
                    emit: Emit::Wgsl,
                    ..report
                },
                "--overflow-report is not valid for header, kernel, or bindings output",
            ),
        ] {
            let error = options.validate().unwrap_err();
            assert_eq!((error.code, error.message.as_str()), ("E2000", message));
        }
        for target in [Target::Wasm32, Target::Wasm64] {
            for emit in [Emit::Wasm, Emit::Object, Emit::Llvm] {
                let options = BuildOptions {
                    target,
                    emit,
                    ..report
                };
                assert!(options.validate().is_ok(), "{target:?} {emit:?}");
            }
        }
    }

    #[test]
    fn overflow_sidecar_path_follows_the_trap_sidecar() {
        let output = Path::new("out/Main.wasm");
        assert_eq!(
            overflow_sidecar_path(output),
            Path::new("out/Main.wasm.overflow.json")
        );
        assert_eq!(
            trap_sidecar_path(output),
            Path::new("out/Main.wasm.trap.json")
        );
    }

    #[test]
    fn overflow_sources_report_the_root_package_only() {
        let (_directory, project) = project(
            &[
                (
                    "Main.tz",
                    "def main :: unit -> i32 = \\_ -> Helper.one ()\n",
                ),
                ("Helper.tz", "def one :: unit -> i32 = \\_ -> 1\n"),
            ],
            "Main.tz",
        );
        let sources = project.overflow_sources();
        assert_eq!(sources.len(), project.sources.len());
        for (source, file) in sources.iter().zip(&project.sources) {
            assert_eq!(source.path, file.path.to_string_lossy());
            assert_eq!(source.text, file.text);
            assert_eq!(source.reported, file.origin == ModuleOrigin::User);
        }
        assert!(sources.iter().filter(|source| source.reported).count() >= 2);
    }

    #[test]
    fn script_projects_read_one_file_of_any_name() {
        let directory = TemporaryDirectory::new(&env::temp_dir()).unwrap();
        let script = directory.path.join("greet");
        fs::write(
            &script,
            "#!/usr/bin/env tsuzuri script\nlet value = Json.Null\n0\n",
        )
        .unwrap();
        fs::write(directory.path.join("Broken.tz"), "def broken :: i64 = (\n").unwrap();
        let project = Project::load_script(&script).unwrap();
        assert_eq!(project.input(), script);
        assert_eq!(
            project.sources[project.root].relative_path,
            Path::new("Main.tz")
        );
        let names: Vec<_> = project
            .sources
            .iter()
            .filter(|source| source.origin == ModuleOrigin::User)
            .map(|source| source.name.as_str())
            .collect();
        assert_eq!(names, ["Main"]);
        assert!(project.sources.iter().any(|source| source.name == "Json"));
        assert!(project.analyze_all().is_ok());
        #[cfg(unix)]
        {
            let link = directory.path.join("linked");
            std::os::unix::fs::symlink(&script, &link).unwrap();
            assert_eq!(Project::load_script(&link).unwrap().input(), link);
        }
        let module = Project::load_script(&directory.path.join("Traits.tt")).unwrap_err();
        assert_eq!(module.diagnostic.code, "E2000");
        for missing in [directory.path.join("missing.tz"), directory.path.clone()] {
            assert_eq!(
                Project::load_script(&missing).unwrap_err().diagnostic.code,
                "E2001"
            );
        }
    }

    /// An `IO<i32>` entry's non-zero code is its value, unless the program reported a trap site:
    /// on Windows a trap ends the process with an exit code (`0xC000001D`), not a signal.
    #[cfg(unix)]
    #[test]
    fn a_reported_trap_is_not_an_exit_code() {
        use std::os::unix::process::ExitStatusExt;
        use std::process::ExitStatus;
        let code = ExitStatus::from_raw(3 << 8);
        assert_eq!(returned_code(&code, false, true), Some(3));
        assert_eq!(returned_code(&code, true, true), None);
        assert_eq!(returned_code(&code, false, false), None);
        assert_eq!(returned_code(&ExitStatus::from_raw(0), false, true), None);
        // A signal has no code (SIGTRAP).
        assert_eq!(returned_code(&ExitStatus::from_raw(5), false, true), None);
    }

    #[cfg(unix)]
    #[test]
    fn probable_stack_exhaustion_matches_segv_and_bus() {
        use std::os::unix::process::ExitStatusExt;
        use std::process::ExitStatus;
        assert!(probable_stack_exhaustion(&ExitStatus::from_raw(11)));
        #[cfg(target_os = "linux")]
        assert!(probable_stack_exhaustion(&ExitStatus::from_raw(7)));
        // 7 is SIGEMT on macOS, and SIGBUS is 10 there.
        #[cfg(target_os = "macos")]
        {
            assert!(probable_stack_exhaustion(&ExitStatus::from_raw(10)));
            assert!(!probable_stack_exhaustion(&ExitStatus::from_raw(7)));
        }
        // SIGILL, SIGTRAP, SIGABRT, a normal exit and exit code 1.
        for raw in [4, 5, 6, 0, 1 << 8] {
            assert!(
                !probable_stack_exhaustion(&ExitStatus::from_raw(raw)),
                "{raw}"
            );
        }
    }

    #[test]
    fn docs_publish_protects_unowned_directories_and_sources() {
        let (directory, project) = project(
            &[(
                "Library.tz",
                "/// Answer.\ndef answer :: i64\nfn answer = 42",
            )],
            "Library.tz",
        );
        project.analyze().unwrap();
        let output = directory.path.join("docs");
        fs::create_dir(&output).unwrap();
        fs::write(output.join("keep.txt"), "user data").unwrap();
        assert_eq!(document(&project, &output).unwrap_err().code, "E2003");
        assert_eq!(
            fs::read_to_string(output.join("keep.txt")).unwrap(),
            "user data"
        );
        fs::write(output.join(".tsuzuri-docs"), "not a generator marker").unwrap();
        assert_eq!(document(&project, &output).unwrap_err().code, "E2003");
        let generated = directory.path.join("generated");
        document(&project, &generated).unwrap();
        let before = fs::read(generated.join("Library.md")).unwrap();
        fs::write(generated.join("stale.md"), "old generated page").unwrap();
        document(&project, &generated).unwrap();
        assert_eq!(fs::read(generated.join("Library.md")).unwrap(), before);
        assert!(!generated.join("stale.md").exists());
        fs::write(
            directory.path.join(".tsuzuri-docs"),
            "generated by tsuzuri doc",
        )
        .unwrap();
        assert_eq!(
            document(&project, &directory.path).unwrap_err().code,
            "E2003"
        );
        assert!(project.input().exists());
        assert!(fs::read_dir(&directory.path).unwrap().all(|entry| {
            let entry = entry.unwrap();
            !entry.file_type().unwrap().is_dir()
                || !entry.file_name().to_string_lossy().starts_with(".tsuzuri-")
        }));
    }

    #[test]
    fn docs_loads_libraries_without_main_and_rejects_page_collisions() {
        let (directory, _) = project(
            &[("Index.tz", "def answer :: i64\nfn answer = 42")],
            "Index.tz",
        );
        let project = Project::load_for_docs(&directory.path).unwrap();
        project.analyze().unwrap();
        let output = directory.path.join("generated");
        assert_eq!(document(&project, &output).unwrap_err().code, "E2003");
        assert!(!output.exists());
    }

    #[test]
    #[cfg(unix)]
    fn docs_refuses_output_and_marker_symlinks() {
        use std::os::unix::fs::symlink;
        let (directory, project) = project(
            &[("Library.tz", "def answer :: i64\nfn answer = 42")],
            "Library.tz",
        );
        let owned = directory.path.join("owned");
        document(&project, &owned).unwrap();
        let linked = directory.path.join("linked");
        symlink(&owned, &linked).unwrap();
        assert_eq!(document(&project, &linked).unwrap_err().code, "E2003");
        let other = directory.path.join("other");
        fs::create_dir(&other).unwrap();
        symlink(owned.join(".tsuzuri-docs"), other.join(".tsuzuri-docs")).unwrap();
        assert_eq!(document(&project, &other).unwrap_err().code, "E2003");
        assert!(owned.join("Library.md").exists());
    }

    #[test]
    fn publishes_text_atomically_and_protects_source() {
        let source = "export fn f() -> i64 { 42 }";
        let (directory, project) = project(&[("Example.tz", source)], "Example.tz");
        let input = project.input();
        let module = project.analyze().unwrap();
        let options = BuildOptions {
            emit: Emit::Llvm,
            ..BuildOptions::default()
        };
        let output = directory.path.join("example.ll");
        fs::write(&output, "old output").unwrap();
        build(&module, &project, &output, options).unwrap();
        assert!(fs::read_to_string(&output).unwrap().contains("@tz_f"));
        assert!(build(&module, &project, input, options).is_err());
        assert_eq!(fs::read_to_string(input).unwrap(), source);
        let error = build(&module, &project, &output, BuildOptions::default()).unwrap_err();
        assert_eq!(error.code, "E2004");
        assert!(fs::read_to_string(&output).unwrap().contains("@tz_f"));
        directory.close().unwrap();
    }

    #[test]
    fn refuses_invalid_options_and_empty_wasm_modules() {
        let (directory, project) = project(&[("F.tz", "fn f() -> i64 { 1 }")], "F.tz");
        let module = project.analyze().unwrap();
        let options = BuildOptions {
            target: Target::Wasm32,
            emit: Emit::Wasm,
            ..BuildOptions::default()
        };
        assert_eq!(
            build(&module, &project, &directory.path.join("f.wasm"), options)
                .unwrap_err()
                .code,
            "E2004"
        );
        // A level above 3 has no `OptLevel`; `parse` rejects it before a `BuildOptions` exists.
        assert_eq!(OptLevel::from_speed_level(4), None);
        let bindings = BuildOptions {
            target: Target::Wasm32,
            emit: Emit::BindingsJs,
            ..BuildOptions::default()
        };
        let error = build(&module, &project, &directory.path.join("f.mjs"), bindings).unwrap_err();
        assert_eq!(
            (error.code, error.message.as_str()),
            (
                "E2004",
                "bindings need at least one 'export def' entry point"
            )
        );
        let error = build(&module, &project, &directory.path.join("f.js"), bindings).unwrap_err();
        assert_eq!(
            (error.code, error.message.as_str()),
            (
                "E2000",
                "bindings output must end with '.mjs'; declarations are written next to it as '<name>.d.mts'"
            )
        );
        for (options, message) in [
            (
                BuildOptions {
                    target: Target::Native,
                    ..bindings
                },
                "'--emit bindings-js' requires '--target wasm32'",
            ),
            (
                BuildOptions {
                    target: Target::Wasm64,
                    ..bindings
                },
                "'--emit bindings-js' requires '--target wasm32'",
            ),
            (
                BuildOptions {
                    trap_info: true,
                    ..bindings
                },
                "--trap-info is not valid for bindings output; pass it when building the .wasm",
            ),
            (
                BuildOptions {
                    debug_info: true,
                    ..bindings
                },
                "--debug-info is not valid for bindings output; pass it when building the .wasm",
            ),
            (
                BuildOptions {
                    debug_output: true,
                    ..bindings
                },
                "--debug-output is not valid for bindings output; pass it when building the .wasm",
            ),
            (
                BuildOptions {
                    wasm_simd: true,
                    ..bindings
                },
                "--wasm-feature is not valid for bindings output; pass it when building the .wasm",
            ),
            (
                BuildOptions {
                    wasm_tail_call: true,
                    ..bindings
                },
                "--wasm-feature is not valid for bindings output; pass it when building the .wasm",
            ),
            (
                BuildOptions {
                    allocator: llvm::Allocator::Counting,
                    ..bindings
                },
                "--allocator is not valid for bindings output; pass it when building the .wasm",
            ),
        ] {
            let error = options.validate().unwrap_err();
            assert_eq!((error.code, error.message.as_str()), ("E2000", message));
        }
        assert!(bindings.validate().is_ok());
        // `--wasm-feature threads` selects the glue of a thread pool.
        assert!(
            BuildOptions {
                wasm_threads: true,
                ..bindings
            }
            .validate()
            .is_ok()
        );
        assert_eq!(
            bindings_sidecar_path(Path::new("out/api.v1.mjs")),
            Path::new("out/api.v1.d.mts")
        );
        assert!(bindings_output_error(Emit::BindingsJs, Path::new(".mjs")).is_some());
        assert!(bindings_output_error(Emit::Wasm, Path::new("f.js")).is_none());
        directory.close().unwrap();
    }

    #[test]
    fn validates_the_tail_call_feature_for_the_outputs_with_webassembly_instructions() {
        let tail = |target, emit| BuildOptions {
            target,
            emit,
            wasm_tail_call: true,
            ..BuildOptions::default()
        };
        assert!(!BuildOptions::default().wasm_tail_call);
        for (target, emit) in [
            (Target::Wasm32, Emit::Wasm),
            (Target::Wasm32, Emit::Object),
            (Target::Wasm32, Emit::Llvm),
            (Target::Wasm64, Emit::Wasm),
            (Target::Wasm64, Emit::Object),
            (Target::Wasm64, Emit::Llvm),
        ] {
            let result = tail(target, emit).validate();
            assert!(result.is_ok(), "{target:?} {emit:?}: {result:?}");
        }
        for (target, emit) in [
            (Target::Native, Emit::Executable),
            (Target::Native, Emit::Llvm),
            (Target::Wasm32, Emit::Header),
        ] {
            assert_eq!(
                tail(target, emit).validate().unwrap_err().message,
                "--wasm-feature tail-call requires wasm32 or wasm64 object, LLVM IR, or WASM output",
                "{target:?} {emit:?}"
            );
        }
        // The option is part of the text that the build cache hashes.
        let text = |options: BuildOptions| format!("{options:?}");
        let off = BuildOptions {
            target: Target::Wasm32,
            emit: Emit::Wasm,
            ..BuildOptions::default()
        };
        assert_ne!(text(off), text(tail(Target::Wasm32, Emit::Wasm)));
    }

    /// The compile of one module and the compile of a unit of it get the same WebAssembly flags from one function, with
    /// the tail-call flag spelled out either way (PM09), so that the units are what the module would have been.
    #[test]
    fn webassembly_compiles_get_the_target_and_feature_flags_of_one_function() {
        let flags = |options: BuildOptions| -> Vec<String> {
            wasm_target_args(&options)
                .iter()
                .map(|flag| flag.to_string_lossy().into_owned())
                .collect()
        };
        let wasm = BuildOptions {
            target: Target::Wasm32,
            emit: Emit::Wasm,
            ..BuildOptions::default()
        };
        assert_eq!(
            flags(wasm),
            [
                "--target=wasm32-unknown-unknown",
                "-mbulk-memory",
                "-mno-simd128",
                "-mno-tail-call"
            ]
        );
        assert_eq!(
            flags(BuildOptions {
                wasm_tail_call: true,
                ..wasm
            }),
            [
                "--target=wasm32-unknown-unknown",
                "-mbulk-memory",
                "-mno-simd128",
                "-mtail-call"
            ]
        );
        assert_eq!(
            flags(BuildOptions {
                wasm_simd: true,
                wasm_tail_call: true,
                ..wasm
            }),
            [
                "--target=wasm32-unknown-unknown",
                "-mbulk-memory",
                "-msimd128",
                "-mtail-call"
            ]
        );
        assert_eq!(
            flags(BuildOptions {
                target: Target::Wasm64,
                wasm_threads: true,
                ..wasm
            }),
            [
                "--target=wasm64-unknown-unknown",
                "-mbulk-memory",
                "-matomics",
                "-mno-simd128",
                "-mno-tail-call"
            ]
        );
    }

    #[test]
    fn validates_shared_libraries_and_native_bindings() {
        let shared = BuildOptions {
            emit: Emit::Shared,
            ..BuildOptions::default()
        };
        assert!(shared.validate().is_ok());
        for options in [
            BuildOptions {
                allocator: llvm::Allocator::Counting,
                ..shared
            },
            BuildOptions {
                allocator: llvm::Allocator::Small,
                ..shared
            },
            BuildOptions {
                cpu: Cpu::Native,
                ..shared
            },
        ] {
            if options.cpu == Cpu::Native && native_cpu_flag(env::consts::ARCH).is_err() {
                continue;
            }
            assert!(options.validate().is_ok(), "{options:?}");
        }
        assert!(
            BuildOptions {
                trap_return: true,
                trap_info: true,
                ..shared
            }
            .validate()
            .is_ok()
        );
        let win_shared = BuildOptions {
            triple: Some(Triple::X86_64WindowsGnu),
            ..shared
        };
        assert!(win_shared.validate().is_ok());
        assert!(
            BuildOptions {
                trap_return: true,
                ..win_shared
            }
            .validate()
            .is_ok()
        );
        assert!(
            BuildOptions {
                triple: Some(Triple::X86_64WindowsMsvc),
                trap_return: true,
                ..shared
            }
            .validate()
            .is_ok()
        );
        for valid in ["tag.dll", "TAG.DLL", "dir/my lib.dll"] {
            assert!(
                shared_output_error(win_shared, Path::new(valid)).is_none(),
                "{valid}"
            );
        }
        for invalid in ["tag.so", "tag.dylib", "tag", ".dll"] {
            let err = shared_output_error(win_shared, Path::new(invalid)).expect(invalid);
            assert_eq!(err.code, "E2000");
            assert_eq!(
                err.message,
                "a Windows shared library must end with '.dll'; its import library is written next to it as '<stem>.lib'"
            );
        }
        assert_eq!(
            BuildOptions {
                allocator: llvm::Allocator::Host,
                ..shared
            }
            .validate()
            .unwrap_err()
            .message,
            "--allocator host cannot be combined with --emit shared: a shared library resolves its symbols when it is linked; link the object into the host that defines tsuzuri_host_alloc, tsuzuri_host_free, and tsuzuri_host_realloc"
        );
        assert_eq!(
            BuildOptions {
                target: Target::Wasm32,
                ..shared
            }
            .validate()
            .unwrap_err()
            .message,
            "'--emit shared' requires '--target native'"
        );
        for (emit, kind, extension) in [
            (Emit::BindingsCs, "bindings-cs", "cs"),
            (Emit::BindingsPy, "bindings-py", "py"),
            (Emit::BindingsCpp, "bindings-cpp", "hpp"),
            (Emit::BindingsSwift, "bindings-swift", "swift"),
        ] {
            let bindings = BuildOptions {
                emit,
                ..BuildOptions::default()
            };
            assert!(bindings.validate().is_ok());
            assert!(
                BuildOptions {
                    trap_return: true,
                    ..bindings
                }
                .validate()
                .is_ok()
            );
            assert_eq!(
                BuildOptions {
                    target: Target::Wasm32,
                    ..bindings
                }
                .validate()
                .unwrap_err()
                .message,
                format!("'--emit {kind}' requires '--target native'")
            );
            for (options, option) in [
                (
                    BuildOptions {
                        trap_info: true,
                        ..bindings
                    },
                    "--trap-info",
                ),
                (
                    BuildOptions {
                        debug_info: true,
                        ..bindings
                    },
                    "--debug-info",
                ),
                (
                    BuildOptions {
                        allocator: llvm::Allocator::Counting,
                        ..bindings
                    },
                    "--allocator",
                ),
            ] {
                assert_eq!(
                    options.validate().unwrap_err().message,
                    format!(
                        "{option} is not valid for bindings output; pass it when building the shared library"
                    )
                );
            }
            assert_eq!(
                bindings.output_path(Path::new("dir/Main.tz")),
                Path::new(&format!("dir/Main.{extension}"))
            );
            assert!(bindings_output_error(emit, Path::new(&format!("lib.{extension}"))).is_none());
            assert_eq!(
                bindings_output_error(emit, Path::new("lib.txt"))
                    .unwrap()
                    .message,
                format!(
                    "bindings output must end with '.{extension}'; its file name, without the extension, names the shared library"
                )
            );
        }
    }

    #[test]
    fn validates_bitcode_output() {
        let bitcode = BuildOptions {
            emit: Emit::Bitcode,
            ..BuildOptions::default()
        };
        assert_eq!(
            bitcode.output_path(Path::new("dir/Main.tz")),
            Path::new("dir/Main.bc")
        );
        // WebAssembly: wasm32 on every host, with the options that an object of it has.
        let wasm = BuildOptions {
            target: Target::Wasm32,
            ..bitcode
        };
        for options in [
            wasm,
            BuildOptions {
                optimization: OptLevel::Oz,
                debug_info: true,
                wasm_simd: true,
                wasm_max_memory: Some(64 << 20),
                ..wasm
            },
        ] {
            assert!(options.validate().is_ok(), "{options:?}");
        }
        for (options, message) in [
            (
                BuildOptions {
                    target: Target::Wasm64,
                    ..bitcode
                },
                "'--emit bitcode' requires '--target native' or '--target wasm32'; wasm64 bitcode is not supported",
            ),
            (
                BuildOptions {
                    wasm_threads: true,
                    ..wasm
                },
                "--wasm-feature threads requires wasm32 object or WASM output",
            ),
            (
                BuildOptions {
                    wasm_jspi: true,
                    ..wasm
                },
                "--wasm-feature jspi requires wasm32 or wasm64 object, LLVM IR, WASM, or JavaScript bindings output",
            ),
            (
                BuildOptions {
                    wasm_host: Some(WasmHost::Wasi),
                    ..wasm
                },
                "--wasm-host wasi requires wasm32 object or WASM output",
            ),
            (
                BuildOptions {
                    wasm_stack_size: Some(1 << 20),
                    ..wasm
                },
                "--wasm-stack-size requires WASM output; link object and LLVM IR output with wasm-ld -z stack-size",
            ),
            (
                BuildOptions {
                    trap_return: true,
                    ..wasm
                },
                "--trap-mode return is only valid for native object, llvm or header output",
            ),
        ] {
            assert_eq!(
                options.validate().unwrap_err().message,
                message,
                "{options:?}"
            );
        }
        if cfg!(windows) {
            assert_eq!(
                bitcode.validate().unwrap_err().message,
                "'--emit bitcode' is not supported on Windows yet (G10); build an object with --emit object and link it normally"
            );
            return;
        }
        assert!(bitcode.validate().is_ok());
        // The options of an object keep their meaning for bitcode.
        for options in [
            BuildOptions {
                optimization: OptLevel::Oz,
                debug_info: true,
                ..bitcode
            },
            BuildOptions {
                trap_return: true,
                trap_info: true,
                ..bitcode
            },
            BuildOptions {
                allocator: llvm::Allocator::Small,
                ..bitcode
            },
            BuildOptions {
                allocator: llvm::Allocator::Host,
                ..bitcode
            },
            BuildOptions {
                allocator: llvm::Allocator::Counting,
                ..bitcode
            },
            BuildOptions {
                triple: Some(Triple::X86_64LinuxGnu),
                ..bitcode
            },
        ] {
            assert!(options.validate().is_ok(), "{options:?}");
        }
        if native_cpu_flag(env::consts::ARCH).is_ok() {
            assert!(
                BuildOptions {
                    cpu: Cpu::Native,
                    ..bitcode
                }
                .validate()
                .is_ok()
            );
        }
        for (options, message) in [
            (
                BuildOptions {
                    triple: Some(Triple::X86_64WindowsMsvc),
                    ..bitcode
                },
                "'--emit bitcode' is not supported on Windows yet (G10); build an object with --emit object and link it normally",
            ),
            (
                BuildOptions {
                    strip: true,
                    ..bitcode
                },
                "--strip requires native executable output (--emit exe)",
            ),
            (
                BuildOptions {
                    freestanding: true,
                    allocator: llvm::Allocator::Host,
                    ..bitcode
                },
                "--freestanding requires object, LLVM IR, or header output",
            ),
        ] {
            assert_eq!(
                options.validate().unwrap_err().message,
                message,
                "{options:?}"
            );
        }
    }

    #[test]
    fn shared_libraries_export_the_public_entry_points_the_ir_defines() {
        let (directory, project) = project(
            &[(
                "Main.tz",
                "export def add :: i64 -> i64 -> i64\nfn add a b = a + b\nexport def copy :: ref [i64] -> [i64]\nfn copy values = Array.map (\\value -> value) values\n",
            )],
            "Main.tz",
        );
        let module = project.analyze().unwrap();
        let ir = "define i64 @tz_add(i64 %arg0) {\ndefine weak ptr @tsuzuri_alloc(i64 %size) nounwind {\ndefine weak void @tsuzuri_free(ptr %value) nounwind {\ndefine weak hidden void @tsuzuri_soft_op(ptr %0) {\ndefine internal ptr @tz.alloc(i64 %size) {\n";
        assert_eq!(
            shared_exports(ir, &module, false),
            ["tsuzuri_alloc", "tsuzuri_free", "tz_add", "tz_copy"]
        );
        assert_eq!(
            shared_exports(ir, &module, true),
            [
                "tsuzuri_alloc",
                "tsuzuri_free",
                "tsuzuri_try_add",
                "tsuzuri_try_copy",
                "tz_add",
                "tz_copy"
            ]
        );
        let win_ir = "define dllexport i64 @tz_add(i64 %arg0) uwtable {\ndefine dllexport ptr @tsuzuri_alloc(i64 %size) nounwind uwtable comdat {\ndefine dllexport void @tsuzuri_free(ptr %value) nounwind uwtable comdat {\ndefine weak hidden void @tsuzuri_soft_op(ptr %0) uwtable comdat {\n";
        assert_eq!(
            shared_exports(win_ir, &module, false),
            ["tsuzuri_alloc", "tsuzuri_free", "tz_add", "tz_copy"]
        );
        directory.close().unwrap();
    }

    #[test]
    fn windows_module_definitions_name_the_library_and_the_exports() {
        let symbols: Vec<String> = ["tsuzuri_alloc", "tsuzuri_free", "tz_add", "tz_make_tag"]
            .into_iter()
            .map(String::from)
            .collect();
        assert_eq!(
            module_definition("tag.dll", &symbols),
            "LIBRARY \"tag.dll\"\nEXPORTS\n    tsuzuri_alloc\n    tsuzuri_free\n    tz_add\n    tz_make_tag\n"
        );
        assert_eq!(
            llvm::LINK_BITCODE,
            ["-Xclang", "-mlink-bitcode-file", "-Xclang"]
        );
        assert!(windows_trap_only_object(true, Emit::Object, true, false));
        assert!(!windows_trap_only_object(true, Emit::Object, true, true));
        assert!(!windows_trap_only_object(true, Emit::Object, false, false));
        assert!(!windows_trap_only_object(true, Emit::Object, false, true));
        assert!(!windows_trap_only_object(false, Emit::Object, true, false));
        assert!(!windows_trap_only_object(true, Emit::Shared, true, false));
        assert!(!windows_trap_only_object(
            true,
            Emit::Executable,
            true,
            false
        ));
        assert_eq!(
            module_definition("my lib.dll", &symbols[..2]),
            "LIBRARY \"my lib.dll\"\nEXPORTS\n    tsuzuri_alloc\n    tsuzuri_free\n"
        );
    }

    #[test]
    fn undefined_symbol_hints_name_the_symbols() {
        assert_eq!(
            undefined_symbols(
                "lld-link: error: undefined symbol: GdiFlush\r\n>>> referenced by module.o:(main)\r\n"
            ),
            ["GdiFlush"]
        );
        assert_eq!(
            undefined_symbols(
                "lld-link: error: undefined symbol: __declspec(dllimport) GdiFlush\r\n"
            ),
            ["GdiFlush"]
        );
        assert_eq!(
            undefined_symbols(
                "lld-link: error: undefined symbol: int __cdecl foo(void)\r\n\
                 lld-link: error: undefined symbol: int __cdecl bar(int)\r\n"
            ),
            ["int __cdecl foo(void)", "int __cdecl bar(int)"]
        );
        assert_eq!(
            undefined_symbols(
                "host.obj : error LNK2019: unresolved external symbol \"int __cdecl foo(void)\" (?foo@@YAHXZ) referenced in function main\r\n\
                 host.obj : error LNK2001: unresolved external symbol \"int __cdecl bar(int)\" (?bar@@YAHH@Z)\r\n"
            ),
            [
                "\"int __cdecl foo(void)\" (?foo@@YAHXZ)",
                "\"int __cdecl bar(int)\" (?bar@@YAHH@Z)"
            ]
        );
        assert_eq!(
            undefined_symbols(
                "tag.obj : error LNK2019: unresolved external symbol malloc referenced in function tz.string.to_well_formed\r\n\
                 tag.obj : error LNK2019: unresolved external symbol free referenced in function tz.free\r\n\
                 tag.obj : error LNK2019: unresolved external symbol realloc referenced in function tz.realloc\r\n\
                 tag.obj : error LNK2019: unresolved external symbol malloc referenced in function other\r\n\
                 ab.exe : fatal error LNK1120: 3 unresolved externals\r\n"
            ),
            ["malloc", "free", "realloc"]
        );
        assert_eq!(
            undefined_symbols("LINK : error LNK2001: unresolved external symbol tsuzuri_alloc\r\n"),
            ["tsuzuri_alloc"]
        );
        assert_eq!(
            undefined_symbols("ld.lld: error: undefined symbol: tsuzuri_host_Main_host_value\n"),
            ["tsuzuri_host_Main_host_value"]
        );
        assert_eq!(
            undefined_symbols("ld64.lld: error: undefined symbol: _tsuzuri_host_Main_host_value\n"),
            ["tsuzuri_host_Main_host_value"]
        );
        assert_eq!(
            undefined_symbols("host.c:(.text+0x5): undefined reference to `sqlite3_open'\n"),
            ["sqlite3_open"]
        );
        assert_eq!(
            undefined_symbols("host.c:(.text+0x5): undefined reference to ‘sqlite3_close’\n"),
            ["sqlite3_close"]
        );
        assert_eq!(
            undefined_symbols(
                "Undefined symbols for architecture arm64:\n  \"_tsuzuri_host_Main_host_value\", referenced from:\n      _main in module.o\n  \"_c_helper\", referenced from:\n      _main in module.o\nld: symbol(s) not found for architecture arm64\n"
            ),
            ["tsuzuri_host_Main_host_value", "c_helper"]
        );
        let nine: String = (1..=9)
            .map(|i| format!("ld.lld: error: undefined symbol: sym_{i}\n"))
            .collect();
        let nine_syms = undefined_symbols(&nine);
        assert_eq!(nine_syms.len(), 9);
        let hint9 = unresolved_symbols_hint(&nine_syms);
        assert!(hint9.starts_with(
            "unresolved symbols: sym_1, sym_2, sym_3, sym_4, sym_5, sym_6, sym_7, sym_8, and 1 more; link the objects or libraries"
        ));
        assert!(!hint9.contains("'Blas' and 'Lapack'"));
        // NC12: the symbols of the explicit backends get the sentence that names a library, also
        // when they are past the eight that the message lists.
        let blas = undefined_symbols(
            "Undefined symbols for architecture arm64:\n  \"_cblas_dgemm\", referenced from:\n      _main in module.o\nld: symbol(s) not found for architecture arm64\n",
        );
        assert_eq!(blas, ["cblas_dgemm"]);
        assert!(unresolved_symbols_hint(&blas).ends_with(
            "; 'Blas' and 'Lapack' call a BLAS and LAPACK library that the program links: add '--framework Accelerate' on macOS or '-l openblas' (or 'frameworks' or 'libraries' under [native]), or use the portable 'Linalg'"
        ));
        let mut many = nine_syms.clone();
        many.push("dsyevd_".to_owned());
        assert!(unresolved_symbols_hint(&many).contains("'Blas' and 'Lapack'"));

        for non_undefined in [
            "module.ll:12:15: error: use of undefined value '@tz.fn.Main.shim_run'\n",
            "LINK : fatal error LNK1181: cannot open input file 'm.lib'\r\n",
            "ld.lld: error: unable to find library -lfoo\n",
            "clang: error: no such file or directory: 'missing.o'\n",
            "wasm-ld: error: module.o: undefined symbol: tsuzuri_io_write\n",
            "wasm-ld-21: error: module.o: undefined symbol: tsuzuri_io_write\n",
            "/usr/bin/wasm-ld-21: error: module.o: undefined symbol: tsuzuri_io_write\n",
            "C:\\llvm\\bin\\wasm-ld-21.exe: error: module.o: undefined symbol: tsuzuri_io_write\r\n",
        ] {
            assert!(
                undefined_symbols(non_undefined).is_empty(),
                "unexpected match for: {non_undefined}"
            );
        }
        assert!(is_wasm_ld_name("wasm-ld"));
        assert!(is_wasm_ld_name("/usr/bin/wasm-ld-21"));
        assert!(is_wasm_ld_name(r"C:\llvm\bin\wasm-ld.exe"));
        assert!(!is_wasm_ld_name("clang"));
    }

    #[test]
    fn windows_hardening_defaults_and_link_flags_follow_target_and_toolchain() {
        let x64_msvc = Platform::new(Some(Triple::X86_64WindowsMsvc));
        let arm64_msvc = Platform::new(Some(Triple::Aarch64WindowsMsvc));
        let x64_gnu = Platform::new(Some(Triple::X86_64WindowsGnu));
        let linux = Platform::new(Some(Triple::X86_64LinuxGnu));
        let clang = OsStr::new("clang");
        let bundled = OsStr::new("tsuzuri-clang.exe");

        for emit in [Emit::Executable, Emit::Shared] {
            assert_eq!(
                windows_hardening_link_args_for(
                    x64_msvc,
                    Target::Native,
                    emit,
                    None,
                    None,
                    true,
                    clang
                ),
                vec![
                    OsString::from("-Xlinker"),
                    OsString::from("/CETCOMPAT"),
                    OsString::from("-Xlinker"),
                    OsString::from("/guard:cf"),
                ],
            );
            assert_eq!(
                windows_hardening_link_args_for(
                    x64_msvc,
                    Target::Native,
                    emit,
                    Some(false),
                    Some(CfGuard::Off),
                    true,
                    clang,
                ),
                Vec::<OsString>::new(),
            );
            assert_eq!(
                windows_hardening_link_args_for(
                    arm64_msvc,
                    Target::Native,
                    emit,
                    None,
                    None,
                    true,
                    clang
                ),
                vec![OsString::from("-Xlinker"), OsString::from("/guard:cf")],
            );
            assert!(
                windows_hardening_link_args_for(
                    x64_msvc,
                    Target::Native,
                    emit,
                    None,
                    None,
                    true,
                    bundled
                )
                .is_empty()
            );
            assert!(
                windows_hardening_link_args_for(
                    x64_gnu,
                    Target::Native,
                    emit,
                    None,
                    None,
                    true,
                    clang
                )
                .is_empty()
            );
        }

        for platform in [x64_msvc, arm64_msvc] {
            for emit in [Emit::Object, Emit::Llvm] {
                assert_eq!(
                    effective_cf_guard_for(platform, Target::Native, emit, None, false, clang),
                    CfGuard::Tables,
                );
                assert_eq!(
                    effective_cf_guard_for(platform, Target::Native, emit, None, true, bundled),
                    CfGuard::Off,
                );
            }
        }
        assert_eq!(
            effective_cf_guard_for(linux, Target::Native, Emit::Llvm, None, false, clang),
            CfGuard::Off,
        );

        for (platform, emit, cet, cf, host_win, tool_name) in [
            (arm64_msvc, Emit::Executable, Some(true), None, true, clang),
            (x64_msvc, Emit::Executable, Some(true), None, true, bundled),
            (x64_gnu, Emit::Executable, Some(true), None, true, clang),
            (linux, Emit::Executable, Some(true), None, false, clang),
            (x64_msvc, Emit::Object, Some(true), None, true, clang),
            (
                x64_msvc,
                Emit::Executable,
                None,
                Some(CfGuard::Tables),
                true,
                bundled,
            ),
            (
                x64_gnu,
                Emit::Object,
                None,
                Some(CfGuard::Checks),
                true,
                clang,
            ),
            (linux, Emit::Llvm, None, Some(CfGuard::Tables), false, clang),
            (
                x64_msvc,
                Emit::Header,
                None,
                Some(CfGuard::Tables),
                true,
                clang,
            ),
        ] {
            let err = validate_windows_hardening_for(
                platform,
                Target::Native,
                emit,
                cet,
                cf,
                host_win,
                tool_name,
            )
            .unwrap_err();
            assert_eq!(err.code, "E2000");
            assert_eq!(err.kind, Some("windows_hardening_unavailable"));
        }

        let plain = "define i32 @f() {\n  ret i32 1\n}\n".to_owned();
        let tables = llvm::with_cfguard(plain.clone(), false);
        assert!(
            tables.contains("!llvm.module.flags = !{!0}\n!0 = !{i32 2, !\"cfguard\", i32 1}\n")
        );
        assert_eq!(llvm::with_cfguard(tables.clone(), true), tables);

        let dbg_ir = "define i32 @f() {\n  ret i32 1\n}\n!0 = distinct !DICompileUnit()\n!1 = !{i32 7, !\"Dwarf Version\", i32 4}\n!llvm.dbg.cu = !{!0}\n!llvm.module.flags = !{!1}\n".to_owned();
        let merged = llvm::with_cfguard(llvm::with_codeview(dbg_ir), true);
        assert_eq!(
            merged
                .lines()
                .filter(|l| l.starts_with("!llvm.module.flags = "))
                .count(),
            1,
            "{merged}"
        );
        assert!(merged.contains("!2 = !{i32 2, !\"CodeView\", i32 1}\n!3 = !{i32 2, !\"cfguard\", i32 2}\n!llvm.module.flags = !{!1, !2, !3}"), "{merged}");
    }

    #[test]
    fn wasm_memory_limits_accept_boundaries_and_reject_invalid_values() {
        let wasm32 = |max, stack| wasm_memory_limits(Target::Wasm32, max, stack);
        let wasm64 = |max, stack| wasm_memory_limits(Target::Wasm64, max, stack);
        assert_eq!(wasm32(None, None).unwrap(), (16777216, 1048576));
        assert_eq!(wasm64(None, None).unwrap(), (16777216, 1048576));
        assert_eq!(
            wasm32(Some(4294901760), None).unwrap(),
            (4294901760, 1048576)
        );
        assert_eq!(
            wasm64(Some(17179869184), Some(4294967296)).unwrap(),
            (17179869184, 4294967296)
        );
        assert_eq!(wasm32(Some(131072), Some(65536)).unwrap(), (131072, 65536));
        let memory =
            "--wasm-max-memory must be a multiple of 64 KiB and at most 4 GiB - 64 KiB on wasm32";
        let memory64 =
            "--wasm-max-memory must be a multiple of 64 KiB and at most 16 GiB on wasm64";
        let stack = "--wasm-stack-size must be a multiple of 16 bytes and at least 64 KiB";
        let relation = "--wasm-max-memory must be at least the stack size plus 64 KiB; raise the memory limit or lower --wasm-stack-size";
        for (target, max, size, message) in [
            (Target::Wasm32, Some(4294967296), None, memory),
            (Target::Wasm32, Some(17179869184), None, memory),
            (Target::Wasm32, Some(100000), None, memory),
            (Target::Wasm64, Some(17179934720), None, memory64),
            (Target::Wasm64, Some(100000), None, memory64),
            (Target::Wasm32, Some(0), None, relation),
            (Target::Wasm32, Some(1048576), None, relation),
            (Target::Wasm32, Some(131072), Some(65552), relation),
            (Target::Wasm32, None, Some(16777216), relation),
            (Target::Wasm64, None, Some(u64::MAX - 15), relation),
            (Target::Wasm32, None, Some(1000), stack),
            (Target::Wasm32, None, Some(32768), stack),
            (Target::Wasm64, Some(100000), Some(1000), stack),
        ] {
            let error = wasm_memory_limits(target, max, size).unwrap_err();
            assert_eq!(
                (error.code, error.message.as_str()),
                ("E2000", message),
                "{target:?} {max:?} {size:?}"
            );
        }
    }

    #[test]
    fn stack_checks_cover_threads_and_wasm32_memory_above_2_gib() {
        for (target, threads, max, checked) in [
            (Target::Wasm32, false, DEFAULT_WASM_MAX_MEMORY, false),
            (Target::Wasm32, false, 1 << 31, false),
            (Target::Wasm32, false, (1 << 31) + 65536, true),
            (Target::Wasm32, true, DEFAULT_WASM_MAX_MEMORY, true),
            (Target::Wasm64, false, 1 << 34, false),
            (Target::Native, false, DEFAULT_WASM_MAX_MEMORY, false),
        ] {
            assert_eq!(
                wasm_stack_checks(target, threads, max),
                checked,
                "{target:?} {threads} {max}"
            );
        }
    }

    #[test]
    fn manifest_wasm_fills_only_unset_options_for_applicable_outputs() {
        let manifest = crate::package::WasmSettings {
            max_memory: Some(268435456),
            stack_size: Some(4194304),
        };
        let options = |target, emit, max| BuildOptions {
            target,
            emit,
            wasm_max_memory: max,
            ..BuildOptions::default()
        };
        for (target, emit, cli, max, stack) in [
            (
                Target::Wasm32,
                Emit::Wasm,
                None,
                Some(268435456),
                Some(4194304),
            ),
            (
                Target::Wasm64,
                Emit::Wasm,
                None,
                Some(268435456),
                Some(4194304),
            ),
            (
                Target::Wasm32,
                Emit::Wasm,
                Some(65536 * 1024),
                Some(65536 * 1024),
                Some(4194304),
            ),
            (Target::Wasm32, Emit::Object, None, Some(268435456), None),
            (Target::Wasm64, Emit::Llvm, None, Some(268435456), None),
            (Target::Wasm32, Emit::Header, None, None, None),
            (Target::Native, Emit::Executable, None, None, None),
            (Target::Native, Emit::Llvm, None, None, None),
        ] {
            let merged = options(target, emit, cli).with_manifest_wasm(manifest);
            assert_eq!(
                (merged.wasm_max_memory, merged.wasm_stack_size),
                (max, stack),
                "{target:?} {emit:?}"
            );
            merged.validate().unwrap();
        }
    }

    #[test]
    fn subsystem_link_args_follow_the_linker() {
        assert!(subsystem_link_args(None, true).is_empty());
        assert!(subsystem_link_args(None, false).is_empty());
        assert!(subsystem_link_args(Some(Subsystem::Console), true).is_empty());
        assert!(subsystem_link_args(Some(Subsystem::Console), false).is_empty());
        assert_eq!(
            subsystem_link_args(Some(Subsystem::Windows), true),
            vec![
                OsString::from("-Xlinker"),
                OsString::from("/subsystem:windows"),
                OsString::from("-Xlinker"),
                OsString::from("/entry:mainCRTStartup"),
            ]
        );
        assert_eq!(
            subsystem_link_args(Some(Subsystem::Windows), false),
            vec![OsString::from("-Wl,--subsystem,windows")]
        );
    }

    #[test]
    fn validate_limits_subsystem_to_windows_executables() {
        for triple in [Triple::X86_64WindowsGnu, Triple::Aarch64WindowsMsvc] {
            let options = BuildOptions {
                triple: Some(triple),
                subsystem: Some(Subsystem::Windows),
                ..BuildOptions::default()
            };
            options.validate().unwrap();
        }
        let non_exe = BuildOptions {
            emit: Emit::Object,
            triple: Some(Triple::X86_64WindowsMsvc),
            subsystem: Some(Subsystem::Windows),
            ..BuildOptions::default()
        };
        assert_eq!(non_exe.validate().unwrap_err().code, "E2000");

        let non_windows = BuildOptions {
            triple: Some(Triple::X86_64LinuxGnu),
            subsystem: Some(Subsystem::Windows),
            ..BuildOptions::default()
        };
        assert_eq!(non_windows.validate().unwrap_err().code, "E2000");

        let manifest = crate::package::WindowsSettings {
            subsystem: Some(Subsystem::Windows),
            ..Default::default()
        };
        assert_eq!(
            BuildOptions {
                emit: Emit::Object,
                triple: Some(Triple::X86_64WindowsMsvc),
                ..BuildOptions::default()
            }
            .with_manifest_windows(&manifest)
            .subsystem,
            None
        );
        assert_eq!(
            BuildOptions {
                triple: Some(Triple::X86_64LinuxGnu),
                ..BuildOptions::default()
            }
            .with_manifest_windows(&manifest)
            .subsystem,
            None
        );
    }

    #[test]
    fn resource_compiler_follows_the_five_step_search_order() {
        let root = env::temp_dir().join(format!(
            "tsuzuri-w10-rc-order-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let dist = root.join("dist");
        let dist_bin = dist.join("bin");
        let dist_zig = dist.join("zig");
        let llvm_bin = root.join("llvm/bin");
        let path_llvm = root.join("path-llvm");
        let path_msvc = root.join("path-msvc");
        for dir in [&dist_bin, &dist_zig, &llvm_bin, &path_llvm, &path_msvc] {
            fs::create_dir_all(dir).unwrap();
        }
        let root = crate::cache::real_path(&root).unwrap_or(root);
        let dist = root.join("dist");
        let dist_bin = dist.join("bin");
        let dist_zig = dist.join("zig");
        let llvm_bin = root.join("llvm").join("bin");
        let path_llvm = root.join("path-llvm");
        let path_msvc = root.join("path-msvc");
        let touch = |path: &Path| {
            fs::write(path, b"stub").unwrap();
            path.to_path_buf()
        };
        let launcher = touch(&dist_bin.join("tsuzuri-clang.exe"));
        let bundled_zig = touch(&dist_zig.join("zig.exe"));
        let clang = touch(&llvm_bin.join("clang.exe"));
        let beside_rc = touch(&llvm_bin.join("llvm-rc.exe"));
        let path_llvm_rc = touch(&path_llvm.join("llvm-rc.exe"));
        let path_rc_exe = touch(&path_msvc.join("rc.exe"));
        let search_both = env::join_paths([&path_llvm, &path_msvc]).unwrap();
        let search_msvc = env::join_paths([&path_msvc]).unwrap();

        // 1. TSUZURI_RC wins over everything, and an empty value stops without falling back.
        assert_eq!(
            resource_compiler_from(
                "dialogs.rc",
                Some(OsString::from("C:/custom/rc.exe")),
                launcher.as_os_str(),
                None,
                Some(&dist),
                Some(&search_both),
            )
            .unwrap(),
            (OsString::from("C:/custom/rc.exe"), Vec::new())
        );
        let empty_err = resource_compiler_from(
            "dialogs.rc",
            Some(OsString::new()),
            launcher.as_os_str(),
            None,
            Some(&dist),
            Some(&search_both),
        )
        .unwrap_err();
        assert_eq!(empty_err.code, "E2002");
        assert_eq!(
            empty_err.kind,
            Some(DiagnosticKind::ResourceCompilerMissing.id())
        );

        // 2. Bundled launcher with zig/zig.exe runs `zig rc`.
        assert_eq!(
            resource_compiler_from(
                "dialogs.rc",
                None,
                launcher.as_os_str(),
                None,
                None,
                Some(&search_both),
            )
            .unwrap(),
            (
                bundled_zig.clone().into_os_string(),
                vec![OsString::from("rc")]
            )
        );

        // ARM64 bundled layout (no zig/zig.exe and no llvm-rc in bin/ or PATH) fails with resource_compiler_missing.
        fs::remove_file(&bundled_zig).unwrap();
        let arm_err = resource_compiler_from(
            "dialogs.rc",
            None,
            launcher.as_os_str(),
            None,
            Some(&dist),
            None,
        )
        .unwrap_err();
        assert_eq!(arm_err.code, "E2002");
        assert_eq!(
            arm_err.kind,
            Some(DiagnosticKind::ResourceCompilerMissing.id())
        );
        assert!(
            arm_err.message.contains("'dialogs.rc'"),
            "{}",
            arm_err.message
        );

        // 3. llvm-rc beside Clang wins over PATH; then llvm-rc on PATH wins over rc.exe.
        assert_eq!(
            resource_compiler_from(
                "dialogs.rc",
                None,
                clang.as_os_str(),
                None,
                None,
                Some(&search_both),
            )
            .unwrap(),
            (beside_rc.clone().into_os_string(), Vec::new())
        );
        fs::remove_file(&beside_rc).unwrap();
        assert_eq!(
            resource_compiler_from(
                "dialogs.rc",
                None,
                clang.as_os_str(),
                None,
                None,
                Some(&search_both),
            )
            .unwrap(),
            (path_llvm_rc.into_os_string(), Vec::new())
        );

        // 4. rc.exe on PATH when llvm-rc is absent.
        assert_eq!(
            resource_compiler_from(
                "dialogs.rc",
                None,
                clang.as_os_str(),
                None,
                None,
                Some(&search_msvc),
            )
            .unwrap(),
            (path_rc_exe.into_os_string(), Vec::new())
        );

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn read_bounded_resource_rejects_oversized_files_before_reading() {
        let root = env::temp_dir().join(format!(
            "tsuzuri-w10-bounded-read-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        let big = root.join("huge.manifest");
        let file = fs::File::create(&big).unwrap();
        file.set_len((crate::winres::MAX_MANIFEST_BYTES + 1) as u64)
            .unwrap();
        drop(file);

        let err = read_bounded_resource(
            &big,
            Path::new("huge.manifest"),
            crate::winres::MAX_MANIFEST_BYTES,
            "not a valid manifest: exceeds the 1 MiB limit",
            false,
        )
        .unwrap_err();
        assert_eq!(err.code, "E2001");
        assert_eq!(err.kind, Some(DiagnosticKind::WindowsResourceInvalid.id()));
        assert!(err.message.contains("'huge.manifest'"), "{}", err.message);

        let small = root.join("ok.manifest");
        fs::write(&small, b"<assembly/>").unwrap();
        assert_eq!(
            read_bounded_resource(
                &small,
                Path::new("ok.manifest"),
                crate::winres::MAX_MANIFEST_BYTES,
                "not a valid manifest: exceeds the 1 MiB limit",
                false,
            )
            .unwrap(),
            b"<assembly/>"
        );

        // Cumulative resource budget stops before reading or retaining beyond 64 MiB across repeated .res files.
        let chunk_res = crate::winres::write(&[crate::winres::Resource {
            kind: crate::winres::Name::Id(10),
            name: crate::winres::Name::Id(1),
            language: 0x0409,
            memory_flags: 0x0030,
            data_version: 0,
            version: 0,
            characteristics: 0,
            data: vec![0xAA; 20 * 1024 * 1024],
        }]);
        fs::write(root.join("chunk.res"), &chunk_res).unwrap();
        drop(chunk_res);
        let staging = root.join("staging");
        fs::create_dir_all(&staging).unwrap();
        let project = Project {
            sources: vec![SourceFile {
                path: root.join("Main.tz"),
                relative_path: PathBuf::from("Main.tz"),
                name: "Main".into(),
                text: "42\n".into(),
                origin: ModuleOrigin::User,
                package: None,
                namespace: String::new(),
                edition: Edition::LATEST,
            }],
            manifests: Vec::new(),
            root: 0,
            root_package: Some(crate::package::PackageId {
                name: "app".into(),
                root: root.clone(),
            }),
            wasm: Default::default(),
            native: Default::default(),
            capabilities: None,
            windows: crate::package::WindowsSettings {
                resources: (0..100).map(|_| PathBuf::from("chunk.res")).collect(),
                ..Default::default()
            },
            macos: Default::default(),
            archive_files: Default::default(),
            archives: Default::default(),
            packages: Default::default(),
            target: crate::target::TargetProfile::host(),
            cache_target: None,
            inactive: Vec::new(),
            orphan_as_dependency: false,
        };
        let cumulative_err = windows_resources(&project, &staging).unwrap_err();
        assert_eq!(cumulative_err.code, "E2001");
        assert_eq!(
            cumulative_err.kind,
            Some(DiagnosticKind::WindowsResourceInvalid.id())
        );

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn validate_rejects_wasm_memory_options_outside_wasm_outputs() {
        let memory = Some(67108864);
        let stack = Some(2097152);
        let options = |target, emit, wasm_max_memory, wasm_stack_size, wasm_threads| BuildOptions {
            target,
            emit,
            wasm_max_memory,
            wasm_stack_size,
            wasm_threads,
            ..BuildOptions::default()
        };
        let limit =
            "--wasm-max-memory requires wasm32 or wasm64 object, LLVM IR, bitcode, or WASM output";
        let size = "--wasm-stack-size requires WASM output; link object and LLVM IR output with wasm-ld -z stack-size";
        for (target, emit, max, stack, message) in [
            (Target::Native, Emit::Executable, memory, None, limit),
            (Target::Native, Emit::Object, memory, None, limit),
            (Target::Native, Emit::Llvm, memory, None, limit),
            (Target::Native, Emit::Wgsl, memory, None, limit),
            (Target::Native, Emit::WgslRelaxed, memory, None, limit),
            (Target::Native, Emit::Spirv, memory, None, limit),
            (Target::Native, Emit::SpirvRelaxed, memory, None, limit),
            (Target::Wasm32, Emit::Header, memory, None, limit),
            (Target::Wasm64, Emit::Header, memory, None, limit),
            (Target::Native, Emit::Executable, None, stack, size),
            (Target::Wasm32, Emit::Object, None, stack, size),
            (Target::Wasm32, Emit::Llvm, None, stack, size),
            (Target::Wasm64, Emit::Llvm, None, stack, size),
            (Target::Wasm32, Emit::Header, None, stack, size),
            (Target::Wasm32, Emit::Object, memory, stack, size),
        ] {
            let error = options(target, emit, max, stack, false)
                .validate()
                .unwrap_err();
            assert_eq!(
                (error.code, error.message.as_str()),
                ("E2000", message),
                "{target:?} {emit:?}"
            );
        }
        for (emit, max, stack, threads) in [
            (Emit::Object, memory, None, false),
            (Emit::Llvm, memory, None, false),
            (Emit::Wasm, memory, stack, false),
            (Emit::Wasm, None, stack, false),
            (Emit::Wasm, memory, stack, true),
            (Emit::Object, memory, None, true),
        ] {
            options(Target::Wasm32, emit, max, stack, threads)
                .validate()
                .unwrap();
            if !threads {
                options(Target::Wasm64, emit, max, stack, threads)
                    .validate()
                    .unwrap();
            }
        }
        assert_eq!(
            options(Target::Wasm64, Emit::Wasm, None, None, true)
                .validate()
                .unwrap_err()
                .message,
            "--wasm-feature threads requires wasm32 object or WASM output"
        );
        assert_eq!(
            options(Target::Wasm32, Emit::Wasm, Some(1048576), None, false)
                .validate()
                .unwrap_err()
                .code,
            "E2000"
        );
    }

    #[test]
    fn validate_limits_trap_mode_return_to_native_object_llvm_and_header_output() {
        let options = |target, emit| BuildOptions {
            target,
            emit,
            trap_return: true,
            trap_info: emit != Emit::Header,
            ..BuildOptions::default()
        };
        for emit in [Emit::Object, Emit::Llvm, Emit::Header] {
            options(Target::Native, emit).validate().unwrap();
        }
        let message = "--trap-mode return is only valid for native object, llvm or header output";
        for (target, emit) in [
            (Target::Native, Emit::Executable),
            (Target::Native, Emit::Wgsl),
            (Target::Native, Emit::WgslRelaxed),
            (Target::Native, Emit::Spirv),
            (Target::Native, Emit::SpirvRelaxed),
            (Target::Wasm32, Emit::Object),
            (Target::Wasm32, Emit::Llvm),
            (Target::Wasm32, Emit::Wasm),
            (Target::Wasm64, Emit::Object),
        ] {
            let error = options(target, emit).validate().unwrap_err();
            assert_eq!(error.code, "E2000", "{target:?} {emit:?}");
            assert!(
                error.message == message || emit.is_kernel(),
                "{target:?} {emit:?}: {}",
                error.message
            );
        }
    }

    #[test]
    fn validate_fast_allows_only_native_o0_executables_and_objects() {
        let fast = BuildOptions {
            backend: Backend::Fast,
            optimization: OptLevel::O0,
            ..BuildOptions::default()
        };
        // The host and the build of `tsuzuri` decide last, after every option has passed.
        let available = cfg!(all(
            feature = "fast-backend",
            any(
                target_os = "macos",
                target_os = "linux",
                target_os = "windows"
            ),
            any(target_arch = "aarch64", target_arch = "x86_64")
        ));
        let debug_available = available && !cfg!(target_os = "windows");
        for emit in [Emit::Executable, Emit::Object] {
            let result = BuildOptions { emit, ..fast }.validate();
            assert_eq!(result.is_ok(), available, "{emit:?}: {result:?}");
            if let Err(error) = result {
                assert_eq!(error.code, "E2000");
            }
            // `-g` adds the line table and the functions of the program (WP12; Unix DWARF only).
            let result = BuildOptions {
                emit,
                debug_info: true,
                ..fast
            }
            .validate();
            assert_eq!(result.is_ok(), debug_available, "{emit:?} -g: {result:?}");
        }
        // The programmatic default is -O3, which the fast backend does not translate.
        let error = BuildOptions {
            backend: Backend::Fast,
            ..BuildOptions::default()
        }
        .validate()
        .unwrap_err();
        assert_eq!(
            error.message,
            "--backend fast supports only -O0; remove -O3 or use --backend llvm"
        );
        for emit in [
            Emit::Llvm,
            Emit::Header,
            Emit::Wgsl,
            Emit::WgslRelaxed,
            Emit::Spirv,
            Emit::SpirvRelaxed,
            Emit::Shared,
            Emit::BindingsCs,
            Emit::BindingsPy,
            Emit::BindingsCpp,
            Emit::BindingsSwift,
        ] {
            let error = BuildOptions { emit, ..fast }.validate().unwrap_err();
            assert_eq!(error.code, "E2000", "{emit:?}");
            assert!(
                error.message.starts_with(
                    "--backend fast produces only exe and object outputs; use --backend llvm for --emit "
                ),
                "{emit:?}: {}",
                error.message
            );
        }
        // An `--emit` that its `--target` cannot give is an error for every backend, on every host: the
        // error is the one of the LLVM backend, because `--backend llvm` is no way out.
        let emit_target = "'--emit exe' requires '--target native'; '--emit wasm' requires '--target wasm32' or '--target wasm64'";
        for (emit, target, message) in [
            (Emit::Wasm, Target::Native, emit_target),
            (Emit::Executable, Target::Wasm32, emit_target),
            (
                Emit::BindingsJs,
                Target::Native,
                "'--emit bindings-js' requires '--target wasm32'",
            ),
            (
                Emit::Shared,
                Target::Wasm32,
                "'--emit shared' requires '--target native'",
            ),
        ] {
            let error = BuildOptions {
                emit,
                target,
                ..fast
            }
            .validate()
            .unwrap_err();
            assert_eq!(error.message, message, "{emit:?} for {target:?}");
        }
        // The cache key hashes the `Debug` text of the options, so the backend changes the key.
        let llvm = BuildOptions {
            backend: Backend::Llvm,
            ..fast
        };
        let auto_o0 = BuildOptions {
            backend: Backend::Llvm,
            backend_explicit: false,
            optimization: OptLevel::O0,
            ..BuildOptions::default()
        };
        assert_ne!(format!("{fast:?}"), format!("{llvm:?}"));
        assert_ne!(format!("{auto_o0:?}"), format!("{llvm:?}"));
        assert_ne!(format!("{auto_o0:?}"), format!("{fast:?}"));
    }

    #[test]
    fn validate_fast_allows_wasm32_modules_and_objects_at_o0() {
        let wasm = BuildOptions {
            backend: Backend::Fast,
            optimization: OptLevel::O0,
            target: Target::Wasm32,
            emit: Emit::Wasm,
            ..BuildOptions::default()
        };
        let available = cfg!(all(
            feature = "fast-backend",
            any(
                target_os = "macos",
                target_os = "linux",
                target_os = "windows"
            ),
            any(target_arch = "aarch64", target_arch = "x86_64")
        ));
        for emit in [Emit::Wasm, Emit::Object] {
            let result = BuildOptions { emit, ..wasm }.validate();
            assert_eq!(result.is_ok(), available, "{emit:?}: {result:?}");
        }
        // What only changes the link, the IR or the checks stays allowed.
        for options in [
            BuildOptions {
                wasm_max_memory: Some(64 << 20),
                wasm_stack_size: Some(128 << 10),
                ..wasm
            },
            BuildOptions {
                trap_info: true,
                allocator: llvm::Allocator::Counting,
                ..wasm
            },
            BuildOptions {
                allocator: llvm::Allocator::Host,
                ..wasm
            },
        ] {
            let result = options.validate();
            assert_eq!(result.is_ok(), available, "{options:?}: {result:?}");
        }
        for (options, option) in [
            (
                BuildOptions {
                    wasm_simd: true,
                    ..wasm
                },
                "--wasm-feature simd128",
            ),
            (
                BuildOptions {
                    wasm_threads: true,
                    ..wasm
                },
                "--wasm-feature threads",
            ),
            (
                BuildOptions {
                    wasm_jspi: true,
                    ..wasm
                },
                "--wasm-feature jspi",
            ),
            (
                BuildOptions {
                    wasm_webgpu: true,
                    ..wasm
                },
                "--wasm-feature webgpu",
            ),
            (
                BuildOptions {
                    wasm_net: true,
                    ..wasm
                },
                "--wasm-feature net",
            ),
            (
                BuildOptions {
                    wasm_tail_call: true,
                    ..wasm
                },
                "--wasm-feature tail-call",
            ),
            (
                BuildOptions {
                    wasm_host: Some(WasmHost::Wasi),
                    ..wasm
                },
                "--wasm-host",
            ),
            (
                BuildOptions {
                    wasm_opt: true,
                    ..wasm
                },
                "--wasm-opt",
            ),
            (
                BuildOptions {
                    debug_info: true,
                    ..wasm
                },
                "-g",
            ),
        ] {
            let error = options.validate().unwrap_err();
            assert_eq!(error.code, "E2000", "{option}");
            assert_eq!(
                error.message,
                format!(
                    "--backend fast does not support {option} for wasm32; remove it or use --backend llvm"
                )
            );
        }
        let error = BuildOptions {
            target: Target::Wasm64,
            ..wasm
        }
        .validate()
        .unwrap_err();
        assert_eq!(
            error.message,
            "--backend fast supports only the native target and wasm32; use --backend llvm for wasm64"
        );
        let error = BuildOptions {
            emit: Emit::Llvm,
            ..wasm
        }
        .validate()
        .unwrap_err();
        assert_eq!(
            error.message,
            "--backend fast produces only wasm and object outputs for wasm32; use --backend llvm for --emit llvm"
        );
    }

    #[test]
    fn link_inputs_reach_the_msvc_linker_as_libpath_and_lib_names() {
        let links = LinkInputs {
            paths: vec![PathBuf::from("host.obj")],
            libraries: vec!["sqlite3".into()],
            search: vec![PathBuf::from("libs")],
            ..Default::default()
        };
        for target in ["x86_64-pc-windows-msvc", "aarch64-pc-windows-msvc"] {
            let mut clang = Command::new(tool("TSUZURI_CLANG", "clang"));
            clang.args(["-###", &format!("--target={target}"), "-o", "a.exe"]);
            links.add_to(&mut clang, LinkExtras::default()).unwrap();
            // A dry run shows the linker line without needing the Windows SDK; without Clang there is nothing to check.
            let Ok(output) = clang.output() else { return };
            let log = String::from_utf8_lossy(&output.stderr);
            if !log.contains("link.exe") && !log.contains("lld-link") {
                return;
            }
            assert!(log.contains("-libpath:libs"), "{target}: {log}");
            assert!(log.contains("\"sqlite3.lib\""), "{target}: {log}");
            assert!(log.contains("host.obj"), "{target}: {log}");
        }
    }

    #[test]
    fn link_attribute_libraries_reach_the_msvc_linker() {
        let links = LinkInputs::default();
        let sys = vec!["user32".to_owned()];
        for target in ["x86_64-pc-windows-msvc", "aarch64-pc-windows-msvc"] {
            let mut clang = Command::new(tool("TSUZURI_CLANG", "clang"));
            clang.args(["-###", &format!("--target={target}"), "-o", "a.exe"]);
            links
                .add_to(
                    &mut clang,
                    LinkExtras {
                        system_libraries: &sys,
                        ..Default::default()
                    },
                )
                .unwrap();
            let Ok(output) = clang.output() else { return };
            let log = String::from_utf8_lossy(&output.stderr);
            if !log.contains("link.exe") && !log.contains("lld-link") {
                return;
            }
            assert!(log.contains("\"user32.lib\""), "{target}: {log}");
        }
    }

    #[test]
    fn framework_names_follow_the_library_rule() {
        for ok in ["AppKit", "_AppIntents_AppKit", "libxml2", "CoreServices"] {
            assert_eq!(framework_name_error(ok), None, "{ok}");
        }
        for bad in [
            "",
            "AppKit.framework",
            "../AppKit",
            "/System/Library/Frameworks/AppKit.framework",
            "-framework",
            "App Kit",
        ] {
            assert!(framework_name_error(bad).is_some(), "{bad}");
        }
    }

    #[test]
    fn rpaths_are_anchored_and_comma_free() {
        for ok in [
            "@executable_path",
            "@executable_path/../Frameworks",
            "@loader_path",
            "@loader_path/lib",
            "/opt/lib",
        ] {
            assert_eq!(rpath_error(ok), None, "{ok}");
        }
        for bad in [
            "",
            "lib",
            "./lib",
            "@rpath/x",
            "@executable_pathx",
            "@loader_pathx",
            "/a,b",
            "/a\nb",
        ] {
            assert!(rpath_error(bad).is_some(), "{bad}");
        }
    }

    #[test]
    fn link_inputs_count_frameworks_toward_the_limit() {
        let mut links = LinkInputs::default();
        for i in 0..100 {
            links.libraries.push(format!("m{i}"));
            links.frameworks.push(format!("F{i}"));
        }
        for i in 0..57 {
            links.rpaths.push(format!("/opt/r{i}"));
        }
        let err = links.check_shape().unwrap_err();
        assert_eq!(err.kind, Some(DiagnosticKind::LinkInputLimit.id()));

        let dup = LinkInputs {
            frameworks: vec!["AppKit".into(), "AppKit".into()],
            ..Default::default()
        };
        let dup_err = dup.check_shape().unwrap_err();
        assert_eq!(dup_err.kind, Some(DiagnosticKind::DuplicateLinkInput.id()));
    }

    #[test]
    fn frameworks_follow_libraries_on_the_link_line() {
        // When new fields are empty, the argument sequence is identical to pre-M20.
        let legacy = LinkInputs {
            paths: vec![PathBuf::from("a.o")],
            libraries: vec!["m".into()],
            search: vec![PathBuf::from("dir")],
            ..Default::default()
        };
        let mut cmd_legacy = Command::new("clang");
        legacy
            .add_to(&mut cmd_legacy, LinkExtras::default())
            .unwrap();
        let args_legacy: Vec<String> = cmd_legacy
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(args_legacy, vec!["-Ldir", "-x", "none", "a.o", "-lm"]);

        // Full Spec 5 order: -L, -F, sdk, -x none paths, -l, @link -l, -framework, @link -framework, -Wl,-rpath.
        let full = LinkInputs {
            paths: vec![PathBuf::from("host.o")],
            libraries: vec!["z".into()],
            search: vec![PathBuf::from("ulib")],
            frameworks: vec!["AppKit".into()],
            framework_search: vec![PathBuf::from("ufw")],
            rpaths: vec!["@executable_path/../Frameworks".into()],
        };
        let sys_libs = vec!["objc".to_owned()];
        let sys_fws = vec!["Foundation".to_owned()];
        let sdk = vec![
            OsString::from("-F/sdk/System/Library/Frameworks"),
            OsString::from("-L/sdk/usr/lib"),
        ];
        let mut cmd = Command::new("clang");
        full.add_to(
            &mut cmd,
            LinkExtras {
                system_libraries: &sys_libs,
                system_frameworks: &sys_fws,
                sdk: &sdk,
            },
        )
        .unwrap();
        let args: Vec<String> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            args,
            vec![
                "-Lulib",
                "-Fufw",
                "-F/sdk/System/Library/Frameworks",
                "-L/sdk/usr/lib",
                "-x",
                "none",
                "host.o",
                "-lz",
                "-lobjc",
                "-framework",
                "AppKit",
                "-framework",
                "Foundation",
                "-Wl,-rpath,@executable_path/../Frameworks",
            ]
        );
    }

    #[test]
    fn libobjc_needs_the_sdk_wherever_the_link_names_it() {
        let none = LinkInputs::default();
        let objc = vec!["objc".to_owned()];
        let z = vec!["z".to_owned()];
        let app_kit = vec!["AppKit".to_owned()];
        // The driver or an `@link("objc")` adds it to the system libraries.
        assert_eq!(
            sdk_dependent_input(&none, &[], &objc),
            Some(OBJC_SDK_LIBRARY)
        );
        // `-l objc` on the command line: the system libraries no longer list it, the link still does.
        let explicit = LinkInputs {
            libraries: objc.clone(),
            ..LinkInputs::default()
        };
        assert_eq!(
            sdk_dependent_input(&explicit, &[], &[]),
            Some(OBJC_SDK_LIBRARY)
        );
        // A framework names the SDK error; another library needs no SDK.
        assert_eq!(
            sdk_dependent_input(&explicit, &app_kit, &[]),
            Some("AppKit")
        );
        assert_eq!(sdk_dependent_input(&none, &[], &z), None);
        let other = LinkInputs {
            libraries: z.clone(),
            ..LinkInputs::default()
        };
        assert_eq!(sdk_dependent_input(&other, &[], &[]), None);
    }

    #[test]
    fn bundled_launcher_adds_the_sdk_for_frameworks() {
        let macos = crate::target::Platform::new(Some(crate::target::Triple::Aarch64AppleDarwin));
        let linux = crate::target::Platform::new(Some(crate::target::Triple::X86_64LinuxGnu));
        let root = env::temp_dir().join(format!("tsuzuri-m20-sdk-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let sdk_dir = root.join("MacOSX.sdk");
        fs::create_dir_all(sdk_dir.join("System/Library/Frameworks")).unwrap();
        fs::create_dir_all(sdk_dir.join("usr/lib")).unwrap();

        let rustc = env::var("RUSTC").unwrap_or_else(|_| "rustc".into());
        let ok_src = root.join("ok_xcrun.rs");
        let ok_bin = root.join(if cfg!(windows) {
            "ok_xcrun.exe"
        } else {
            "ok_xcrun"
        });
        fs::write(
            &ok_src,
            format!(
                "fn main() {{ println!({:?}); }}\n",
                sdk_dir.to_string_lossy()
            ),
        )
        .unwrap();
        assert!(
            Command::new(&rustc)
                .arg(&ok_src)
                .arg("-o")
                .arg(&ok_bin)
                .status()
                .unwrap()
                .success()
        );

        let fail_src = root.join("fail_xcrun.rs");
        let fail_bin = root.join(if cfg!(windows) {
            "fail_xcrun.exe"
        } else {
            "fail_xcrun"
        });
        fs::write(&fail_src, "fn main() { std::process::exit(1); }\n").unwrap();
        assert!(
            Command::new(&rustc)
                .arg(&fail_src)
                .arg("-o")
                .arg(&fail_bin)
                .status()
                .unwrap()
                .success()
        );

        // Bundled `tsuzuri-clang` on Mach-O with a framework adds `-F` and `-L` from `xcrun`.
        let flags = macos_sdk_link_args_with(
            macos,
            OsStr::new("/opt/toolchain/bin/tsuzuri-clang"),
            ok_bin.as_os_str(),
            Some("AppKit"),
        )
        .unwrap();
        assert_eq!(flags.len(), 2);
        // Apple/system `clang` adds nothing (it finds its own SDK).
        assert!(
            macos_sdk_link_args_with(
                macos,
                OsStr::new("clang"),
                fail_bin.as_os_str(),
                Some("AppKit"),
            )
            .unwrap()
            .is_empty()
        );
        // Non-Mach-O target or build without frameworks adds nothing.
        assert!(
            macos_sdk_link_args_with(
                linux,
                OsStr::new("tsuzuri-clang"),
                fail_bin.as_os_str(),
                Some("AppKit"),
            )
            .unwrap()
            .is_empty()
        );
        assert!(
            macos_sdk_link_args_with(
                macos,
                OsStr::new("tsuzuri-clang"),
                fail_bin.as_os_str(),
                None,
            )
            .unwrap()
            .is_empty()
        );
        // Failing `xcrun` reports `macos_sdk_not_found`.
        let err = macos_sdk_link_args_with(
            macos,
            OsStr::new("tsuzuri-clang"),
            fail_bin.as_os_str(),
            Some("AppKit"),
        )
        .unwrap_err();
        assert_eq!(err.code, "E2002");
        assert_eq!(err.kind, Some(DiagnosticKind::MacosSdkNotFound.id()));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn stack_runtime_writes_the_report_the_driver_looks_for() {
        let source = include_str!("../runtime/stack.c");
        assert!(source.contains(&format!("\"{STACK_OVERFLOW_REPORT}\\n\"")));
        assert!(source.contains("tsuzuri_stack_scheduler_thread"));
        assert!(
            include_str!("../runtime/tzroutine.c").contains("tsuzuri_stack_scheduler_thread();")
        );
    }

    #[test]
    fn pdb_links_write_a_named_pdb_and_embed_the_natvis_views() {
        assert_eq!(pdb_path(Path::new("out/app.exe")), Path::new("out/app.pdb"));
        assert_eq!(
            pdb_path(Path::new("out/runner")),
            Path::new("out/runner.pdb")
        );
        let temporary = TemporaryDirectory::new(&env::temp_dir()).unwrap();
        let staged = temporary.path.join("artifact.pdb");
        let arguments =
            pdb_link_args(&staged, Path::new("a, b/my app.pdb"), &temporary.path).unwrap();
        let natvis = temporary.path.join("tsuzuri.natvis");
        let expected: Vec<OsString> = [
            "-Xlinker".into(),
            format!("/PDB:{}", staged.display()),
            "-Xlinker".into(),
            "/PDBALTPATH:my app.pdb".into(),
            "-Xlinker".into(),
            format!("/NATVIS:{}", natvis.display()),
        ]
        .into_iter()
        .map(OsString::from)
        .collect();
        assert_eq!(arguments, expected);
        assert_eq!(
            fs::read_to_string(&natvis).unwrap(),
            include_str!("../runtime/tsuzuri.natvis")
        );
        // Only Windows links with the MSVC linker.
        assert!(cfg!(windows) || !msvc_linker());
        temporary.close().unwrap();
    }

    #[test]
    fn tzroutine_runtime_source_inlines_the_win32_adapter() {
        let include = "#include \"tzroutine-windows.h\"";
        assert!(include_str!("../runtime/tzroutine.c").contains(include));
        // A Windows target inlines it on every host, and no other target does.
        for triple in Triple::ALL {
            let platform = Platform::new(Some(triple));
            let source = tzroutine_runtime_source_for(platform);
            assert_eq!(source.contains(include), !platform.windows());
            assert_eq!(source.contains("TZR_WINDOWS_H"), platform.windows());
        }
    }
    #[test]
    fn tzroutine_jspi_source_inlines_the_webassembly_half() {
        // TZ09: the runtime of JSPI has its header inlined, and the native sources skip it.
        let include = "#include \"tzroutine-jspi.h\"";
        assert_eq!(
            include_str!("../runtime/tzroutine.c")
                .matches(include)
                .count(),
            1
        );
        let source = tzroutine_jspi_source();
        assert!(!source.contains(include));
        assert!(source.contains("#ifndef TZR_JSPI_H"));
        assert!(source.contains("TZR_JSPI_IMPORT(\"spawn\")"));
        for triple in Triple::ALL {
            let native = tzroutine_runtime_source_for(Platform::new(Some(triple)));
            assert!(native.contains(include) && !native.contains("#ifndef TZR_JSPI_H"));
        }
    }
    #[test]
    fn validates_native_cpu_tuning_and_selects_architecture_flags() {
        assert_eq!(
            native_compile_args(true, "x86_64"),
            ["--target=x86_64-pc-windows-msvc"]
        );
        assert_eq!(
            native_compile_args(true, "aarch64"),
            ["--target=aarch64-pc-windows-msvc"]
        );
        assert_eq!(native_compile_args(false, "x86_64"), ["-fPIC"]);
        assert_eq!(native_compile_args(false, "aarch64"), ["-fPIC"]);
        assert_eq!(BuildOptions::default().cpu, Cpu::Generic);
        for architecture in ["x86", "x86_64"] {
            assert_eq!(native_cpu_flag(architecture).unwrap(), "-march=native");
        }
        for architecture in ["arm", "aarch64"] {
            assert_eq!(native_cpu_flag(architecture).unwrap(), "-mcpu=native");
        }
        assert!(native_cpu_flag("unknown").is_err());
        for (target, emit) in [
            (Target::Wasm32, Emit::Wasm),
            (Target::Wasm32, Emit::Object),
            (Target::Wasm64, Emit::Wasm),
            (Target::Native, Emit::Llvm),
            (Target::Native, Emit::Header),
        ] {
            assert!(
                BuildOptions {
                    target,
                    emit,
                    cpu: Cpu::Native,
                    ..BuildOptions::default()
                }
                .validate()
                .is_err()
            );
        }
    }

    /// A target that is not the machine the compiler runs on, which never depends on the host.
    fn foreign_triple() -> Triple {
        Triple::ALL
            .into_iter()
            .find(|triple| Some(*triple) != Triple::host())
            .unwrap()
    }

    #[test]
    fn named_targets_choose_clang_arguments_and_output_names() {
        use Triple::*;
        let args = |triple| {
            compile_args(Platform::new(Some(triple)), MacosChoice::Default)
                .iter()
                .map(|argument| argument.to_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            args(Aarch64AppleDarwin),
            ["--target=arm64-apple-macosx12.0.0", "-fPIC"]
        );
        assert_eq!(
            args(X86_64LinuxMusl),
            ["--target=x86_64-unknown-linux-musl", "-fPIC"]
        );
        assert_eq!(
            args(Aarch64LinuxGnu),
            ["--target=aarch64-unknown-linux-gnu", "-fPIC"]
        );
        assert_eq!(
            args(X86_64WindowsMsvc),
            [
                "--target=x86_64-pc-windows-msvc",
                "-mno-incremental-linker-compatible"
            ]
        );
        assert_eq!(
            args(Aarch64WindowsGnu),
            ["--target=aarch64-w64-windows-gnu"]
        );
        // Without a target the arguments are the machine's own, with default 12.0 on macOS (M17 D1).
        let host_macos = if Platform::HOST.mach_o() {
            MacosChoice::Default
        } else {
            MacosChoice::None
        };
        let mut expected_host: Vec<OsString> =
            native_compile_args(cfg!(windows), env::consts::ARCH)
                .iter()
                .map(OsString::from)
                .collect();
        if Platform::HOST.mach_o() {
            expected_host.push("-mmacosx-version-min=12.0".into());
        }
        assert_eq!(compile_args(Platform::HOST, host_macos), expected_host);
        if Platform::HOST.mach_o() {
            assert_eq!(
                target_args(Platform::HOST, host_macos),
                [OsString::from("-mmacosx-version-min=12.0")]
            );
        } else {
            assert!(target_args(Platform::HOST, host_macos).is_empty());
        }
        assert!(link_args(Platform::HOST).is_empty());
        for triple in Triple::ALL {
            let platform = Platform::new(Some(triple));
            // Every named run starts with its Clang target, and only a Windows target has no -fPIC.
            assert_eq!(
                target_args(platform, MacosChoice::Default),
                [OsString::from(format!(
                    "--target={}",
                    triple.clang_target()
                ))]
            );
            assert_eq!(
                args(triple)[0],
                target_args(platform, MacosChoice::Default)[0]
                    .to_str()
                    .unwrap()
            );
            assert_eq!(
                args(triple).contains(&"-fPIC".to_owned()),
                !platform.windows()
            );
            // LLD links what the machine's own linker cannot: everything but Apple targets from macOS.
            let expected = platform.cross() && !(platform.mach_o() && cfg!(target_os = "macos"));
            assert_eq!(
                link_args(platform).is_empty(),
                !expected,
                "{}",
                triple.name()
            );
        }
        for (triple, executable, object, shared) in [
            (Aarch64AppleDarwin, "app", "app.o", "app.dylib"),
            (X86_64LinuxGnu, "app", "app.o", "app.so"),
            (Aarch64LinuxMusl, "app", "app.o", "app.so"),
            (X86_64WindowsMsvc, "app.exe", "app.obj", "app.dll"),
            (Aarch64WindowsGnu, "app.exe", "app.obj", "app.dll"),
        ] {
            let path = |emit| {
                BuildOptions {
                    emit,
                    triple: Some(triple),
                    ..BuildOptions::default()
                }
                .output_path(Path::new("app.tz"))
                .to_str()
                .unwrap()
                .to_owned()
            };
            assert_eq!(path(Emit::Executable), executable, "{}", triple.name());
            assert_eq!(path(Emit::Object), object, "{}", triple.name());
            assert_eq!(path(Emit::Shared), shared, "{}", triple.name());
            assert_eq!(path(Emit::Llvm), "app.ll");
        }
    }

    #[test]
    fn the_sysroot_reaches_the_runs_that_read_the_targets_libraries() {
        use Triple::*;
        let sysroot = || Some(OsString::from("/sdk"));
        let args = |triple: Triple, sysroot: Option<OsString>| {
            sdk_args_for(Platform::new(Some(triple)), sysroot)
                .map(|arguments| {
                    arguments
                        .iter()
                        .map(|argument| argument.to_str().unwrap().to_owned())
                        .collect::<Vec<_>>()
                })
                .map_err(|error| error.into_data().message)
        };
        assert_eq!(args(X86_64LinuxGnu, None), Ok(vec![]));
        assert_eq!(
            args(X86_64LinuxGnu, sysroot()),
            Ok(vec!["--sysroot=/sdk".to_owned()])
        );
        assert_eq!(
            args(Aarch64WindowsGnu, sysroot()),
            Ok(vec!["--sysroot=/sdk".to_owned()])
        );
        // Apple's Clang takes the SDK as -isysroot, and goes on with the macOS one if it is missing.
        assert_eq!(
            args(Aarch64AppleDarwin, None),
            Ok(vec!["-Werror=incompatible-sysroot".to_owned()])
        );
        assert_eq!(
            args(Aarch64AppleDarwin, sysroot()),
            Ok(vec![
                "-Werror=incompatible-sysroot".to_owned(),
                "-isysroot".to_owned(),
                "/sdk".to_owned()
            ])
        );
        // The targets that read no sysroot say so instead of ignoring it.
        for triple in [X86_64WindowsMsvc, Aarch64WindowsMsvc] {
            let error = args(triple, sysroot()).unwrap_err();
            assert!(
                error.starts_with(&format!(
                    "TSUZURI_SYSROOT does not apply to {}",
                    triple.name()
                )),
                "{error}"
            );
            assert_eq!(args(triple, None), Ok(vec![]));
        }
        // The machine's own target, and WebAssembly, never read it.
        assert_eq!(
            sdk_args_for(Platform::HOST, sysroot()).map_err(|error| error.into_data().message),
            Ok(vec![])
        );
    }

    #[test]
    fn lld_is_refused_with_size_levels_for_mach_o_targets_only() {
        let lld = Some(OsStr::new("lld"));
        for platform in Triple::ALL
            .into_iter()
            .map(|triple| Platform::new(Some(triple)))
            .chain([Platform::HOST])
        {
            for level in [OptLevel::Os, OptLevel::Oz] {
                let result = check_linker_with_optimization(platform, lld, level);
                if platform.mach_o() {
                    let error = result.unwrap_err();
                    assert_eq!(error.code, "E2000");
                    assert!(error.message.contains(level.flag()));
                } else {
                    assert!(result.is_ok());
                }
                // Unset, `default` and the other levels are never refused.
                assert!(check_linker_with_optimization(platform, None, level).is_ok());
                assert!(
                    check_linker_with_optimization(platform, Some(OsStr::new("default")), level)
                        .is_ok()
                );
            }
            for level in [OptLevel::O0, OptLevel::O1, OptLevel::O2, OptLevel::O3] {
                assert!(check_linker_with_optimization(platform, lld, level).is_ok());
            }
        }
    }

    #[test]
    fn the_linker_choice_adds_lld_to_the_final_link_and_rejects_other_values() {
        let lld = OsString::from("-fuse-ld=lld");
        let choose = |platform, value: &str| final_link_args_for(platform, Some(OsStr::new(value)));
        for platform in Triple::ALL
            .into_iter()
            .map(|triple| Platform::new(Some(triple)))
            .chain([Platform::HOST])
        {
            // Unset, empty and `default` are the arguments that a link had before the variable existed.
            let default = final_link_args_for(platform, None).unwrap();
            assert_eq!(default, link_args(platform));
            assert_eq!(choose(platform, "").unwrap(), default);
            assert_eq!(choose(platform, "default").unwrap(), default);
            if platform.windows() {
                let error = choose(platform, "lld").unwrap_err();
                assert_eq!(error.code, "E2000");
                assert!(error.message.contains("not supported for Windows"));
            } else {
                // One flag, even where the machine's own linker could not write the target anyway.
                let chosen = choose(platform, "lld").unwrap();
                assert_eq!(
                    chosen.iter().filter(|argument| **argument == lld).count(),
                    1
                );
                assert!(default.iter().all(|argument| chosen.contains(argument)));
            }
            for bad in ["gold", "LLD", "lld ", "mold"] {
                let error = choose(platform, bad).unwrap_err();
                assert_eq!(error.code, "E2000");
                assert!(
                    error.message.contains("must be 'default' or 'lld'"),
                    "{bad}"
                );
            }
        }
    }

    #[test]
    fn a_runtime_object_that_is_staged_already_is_not_renamed_onto_itself() {
        let directory = TemporaryDirectory::new(&env::temp_dir()).unwrap();
        // The unit `wasi` compiles to `wasi.o`, where the WASI runtime is staged. A rename of that path onto
        // itself would fail here (the file is not there), so passing means it is skipped.
        let wasi = directory.path.join("wasi.o");
        stage_runtime_object(&wasi, &wasi, "stage WASI runtime").unwrap();
        assert!(!wasi.exists());
        // A unit with a name of its own is moved to the staging name.
        let cached = directory.path.join("native-c.o");
        let staged = directory.path.join("runtime.o");
        fs::write(&cached, b"object").unwrap();
        stage_runtime_object(&cached, &staged, "stage native runtime").unwrap();
        assert!(!cached.exists());
        assert_eq!(fs::read(&staged).unwrap(), b"object");
        // What it could not move is reported against the staged file.
        let error = stage_runtime_object(&cached, &staged, "stage native runtime").unwrap_err();
        assert!(
            error.message.contains("stage native runtime"),
            "{}",
            error.message
        );
    }

    #[test]
    fn cross_hints_name_what_the_target_needs() {
        let host = cross_hint(Platform::HOST, "install Clang");
        assert_eq!(host, "install Clang");
        let foreign = Platform::new(Some(foreign_triple()));
        let hint = cross_hint(foreign, "install Clang");
        let linker = if link_args(foreign).is_empty() {
            " and"
        } else {
            ", LLD, and"
        };
        assert!(
            hint.starts_with(&format!(
                "cross-compiling to {} needs a Clang with the {} backend{linker} ",
                foreign.triple().unwrap().name(),
                foreign.triple().unwrap().arch_name()
            )),
            "{hint}"
        );
        assert!(hint.ends_with("; install Clang"));
        // A macOS target asks for its SDK, and an MSVC one for INCLUDE and LIB, unless it is the host's own.
        assert!(
            cross_hint(Platform::new(Some(Triple::Aarch64AppleDarwin)), "x")
                .contains("set TSUZURI_SYSROOT to it")
                || Triple::host() == Some(Triple::Aarch64AppleDarwin)
        );
        assert!(
            cross_hint(Platform::new(Some(Triple::Aarch64WindowsMsvc)), "x").contains("INCLUDE")
                || Triple::host() == Some(Triple::Aarch64WindowsMsvc)
        );
        // The bundled toolchain is advised only for the targets it has a C library for, and LLD only
        // where Clang is told to link with it (Apple's linker writes Mach-O on a Mac).
        for triple in Triple::ALL {
            let platform = Platform::new(Some(triple));
            if !platform.cross() || triple.is_msvc() || platform.mach_o() {
                continue;
            }
            let hint = cross_hint(platform, "x");
            assert!(hint.contains("use the bundled toolchain"), "{hint}");
            assert!(hint.contains(", LLD, and"), "{hint}");
        }
        let apple = Platform::new(Some(Triple::Aarch64AppleDarwin));
        assert_eq!(
            cross_hint(apple, "x").contains("LLD"),
            apple.cross() && !cfg!(target_os = "macos")
        );
    }

    #[test]
    fn codeview_follows_the_target_not_the_machine() {
        let msvc = Platform::new(Some(Triple::X86_64WindowsMsvc));
        for clang in ["clang", "/usr/bin/clang-21", "C:\\llvm\\bin\\clang.exe"] {
            assert!(codeview_for(msvc, OsStr::new(clang)), "{clang}");
        }
        for launcher in ["/opt/tsuzuri/bin/tsuzuri-clang", "tsuzuri-clang.exe"] {
            assert!(!codeview_for(msvc, OsStr::new(launcher)), "{launcher}");
        }
        for triple in [Triple::X86_64WindowsGnu, Triple::X86_64LinuxGnu] {
            assert!(!codeview_for(
                Platform::new(Some(triple)),
                OsStr::new("clang")
            ));
        }
        // Without a named target the machine decides, as the MSVC linker check did.
        assert_eq!(
            codeview_for(Platform::HOST, OsStr::new("clang")),
            cfg!(windows)
        );
    }

    #[test]
    fn cross_rejects_cpu_native_wgsl_and_unreachable_combinations() {
        let foreign = foreign_triple();
        let options = |emit, triple| BuildOptions {
            emit,
            triple: Some(triple),
            ..BuildOptions::default()
        };
        let error = BuildOptions {
            cpu: Cpu::Native,
            ..options(Emit::Executable, foreign)
        }
        .validate()
        .unwrap_err()
        .into_data();
        assert_eq!(
            (error.code, error.message),
            (
                "E2000",
                format!(
                    "'--cpu native' requires the host target; use '--cpu generic' when cross-compiling to {}",
                    foreign.name()
                )
            )
        );
        // The named machine itself may tune for its own CPU.
        if let Some(host) = Triple::host() {
            BuildOptions {
                cpu: Cpu::Native,
                ..options(Emit::Object, host)
            }
            .validate()
            .unwrap_or_else(|error| {
                // Only an architecture without a tuning flag may refuse, and then for that reason.
                assert!(
                    error.message.contains("is not supported on"),
                    "{}",
                    error.message
                );
            });
        }
        for emit in [Emit::Wgsl, Emit::Spirv] {
            assert_eq!(options(emit, foreign).validate().unwrap_err().code, "E2000");
        }
        // WebAssembly output has no named native target.
        let error = BuildOptions {
            target: Target::Wasm32,
            emit: Emit::Wasm,
            triple: Some(foreign),
            ..BuildOptions::default()
        }
        .validate()
        .unwrap_err();
        assert!(
            error.message.contains("names a native target"),
            "{}",
            error.message
        );
        assert!(options(Emit::Wasm, foreign).validate().is_err());
        // Debug information needs the tool of its own kind of host: dsymutil, or the MSVC linker.
        let debug = |triple| BuildOptions {
            debug_info: true,
            ..options(Emit::Executable, triple)
        };
        assert_eq!(
            debug(Triple::Aarch64AppleDarwin).validate().is_err(),
            !cfg!(target_os = "macos")
        );
        assert_eq!(
            debug(Triple::Aarch64WindowsMsvc).validate().is_err(),
            !cfg!(windows)
        );
        for triple in [Triple::X86_64LinuxMusl, Triple::X86_64WindowsGnu] {
            debug(triple).validate().unwrap();
        }
    }

    #[test]
    fn f16_path_follows_target_cpu_and_host_features() {
        use llvm::F16Path::{Conversions, Hardware, Soft};
        let none = CpuFeatures::default();
        let f16c = CpuFeatures { f16c: true, ..none };
        let sapphire = CpuFeatures {
            f16c: true,
            avx512fp16: true,
            ..none
        };
        let fp16 = CpuFeatures { fp16: true, ..none };
        let every_host = [none, f16c, sapphire, fp16];
        let path = |wasm, os, arch, cpu, host| f16_path_with(true, wasm, os, arch, cpu, host);
        // WASM computes f16 in the runtime whatever the CPU features say: there are no `half`
        // instructions, and LLVM would call `__extendhfsf2` and `__truncsfhf2`.
        for host in every_host {
            for cpu in [Cpu::Generic, Cpu::Native] {
                for arch in ["aarch64", "x86_64", "riscv64"] {
                    assert_eq!(path(true, "linux", arch, cpu, host), Soft, "{arch}");
                }
            }
        }
        // AArch64 lowers `half` with base instructions where it has no FEAT_FP16 arithmetic.
        for os in ["macos", "linux", "windows", "freebsd"] {
            for host in every_host {
                for cpu in [Cpu::Generic, Cpu::Native] {
                    assert_eq!(path(false, os, "aarch64", cpu, host), Hardware, "{os}");
                }
            }
        }
        // Narrowed, an AArch64 build needs a guarantee: macOS, or a native build that reports it.
        let narrowed = |os, cpu, host| f16_path_with(false, false, os, "aarch64", cpu, host);
        assert_eq!(narrowed("macos", Cpu::Generic, none), Hardware);
        assert_eq!(narrowed("macos", Cpu::Native, none), Hardware);
        assert_eq!(narrowed("linux", Cpu::Generic, fp16), Soft);
        assert_eq!(narrowed("windows", Cpu::Generic, none), Soft);
        assert_eq!(narrowed("linux", Cpu::Native, none), Soft);
        assert_eq!(narrowed("linux", Cpu::Native, fp16), Hardware);
        assert_eq!(narrowed("windows", Cpu::Native, fp16), Hardware);
        // x86-64: F16C is not in the baseline, so only a native build, whose CPU the host
        // detected, can use it; and a CPU with AVX512-FP16 has the arithmetic too.
        for os in ["macos", "linux", "windows"] {
            for host in every_host {
                assert_eq!(path(false, os, "x86_64", Cpu::Generic, host), Soft, "{os}");
            }
            assert_eq!(path(false, os, "x86_64", Cpu::Native, none), Soft, "{os}");
            assert_eq!(path(false, os, "x86_64", Cpu::Native, fp16), Soft, "{os}");
            assert_eq!(
                path(false, os, "x86_64", Cpu::Native, f16c),
                Conversions,
                "{os}"
            );
            assert_eq!(
                path(false, os, "x86_64", Cpu::Native, sapphire),
                Hardware,
                "{os}"
            );
        }
        // Other targets have no lowering that was inspected: the runtime, always.
        for arch in ["x86", "arm", "riscv64", "powerpc64", "s390x", "loongarch64"] {
            for host in every_host {
                for cpu in [Cpu::Generic, Cpu::Native] {
                    assert_eq!(path(false, "linux", arch, cpu, host), Soft, "{arch}");
                }
            }
        }
        // The entry point applies the setting of `AARCH64_HALF_WITHOUT_FP16`, and the entry
        // point for the host reads the host.
        assert_eq!(
            f16_path(false, "linux", "aarch64", Cpu::Generic, none),
            f16_path_with(
                AARCH64_HALF_WITHOUT_FP16,
                false,
                "linux",
                "aarch64",
                Cpu::Generic,
                none
            )
        );
        for target in [Target::Wasm32, Target::Wasm64] {
            for cpu in [Cpu::Generic, Cpu::Native] {
                assert_eq!(platform_f16_path(Platform::HOST, target, cpu), Soft);
            }
        }
        if cfg!(target_arch = "x86_64") {
            assert_eq!(
                platform_f16_path(Platform::HOST, Target::Native, Cpu::Generic),
                Soft
            );
        }
        if cfg!(all(target_arch = "aarch64", target_os = "macos")) {
            for cpu in [Cpu::Generic, Cpu::Native] {
                assert_eq!(
                    platform_f16_path(Platform::HOST, Target::Native, cpu),
                    Hardware
                );
            }
        }
    }

    #[test]
    fn the_fast_backend_computes_f16_in_the_runtime_whatever_the_machine_can_do() {
        use llvm::F16Path::Soft;
        // The IR that the fast backend translates has no `half`, on a machine with hardware half too.
        for target in [Target::Native, Target::Wasm32, Target::Wasm64] {
            for cpu in [Cpu::Generic, Cpu::Native] {
                assert_eq!(
                    f16_path_for(Backend::Fast, Platform::HOST, target, cpu),
                    Soft,
                    "{target:?} {cpu:?}"
                );
                assert_eq!(
                    f16_path_for(Backend::Llvm, Platform::HOST, target, cpu),
                    platform_f16_path(Platform::HOST, target, cpu),
                    "{target:?} {cpu:?}"
                );
            }
        }
    }

    #[test]
    fn detected_cpu_features_are_consistent() {
        let features = CpuFeatures::detect();
        // AVX512-FP16 CPUs have F16C, and only the host's own architecture reports anything.
        assert!(!features.avx512fp16 || features.f16c);
        if cfg!(not(target_arch = "x86_64")) {
            assert!(!features.f16c && !features.avx512fp16);
        }
        if cfg!(not(target_arch = "aarch64")) {
            assert!(!features.fp16);
        }
        // Every Apple Silicon CPU has FEAT_FP16, and every AArch64 Windows and Linux CPU that
        // has it says so.
        if cfg!(all(target_arch = "aarch64", target_os = "macos")) {
            assert!(features.fp16);
        }
    }

    #[test]
    fn f16_cpu_flags_name_the_instructions_of_the_path() {
        use llvm::F16Path::{Conversions, Hardware, Soft};
        assert_eq!(f16_cpu_flags("x86_64", Soft), &[] as &[&str]);
        assert_eq!(f16_cpu_flags("x86_64", Conversions), ["-mf16c"]);
        assert_eq!(
            f16_cpu_flags("x86_64", Hardware),
            ["-mavx512fp16", "-mf16c"]
        );
        // AArch64 needs no flag: `half` lowers to base instructions without FEAT_FP16.
        for path in [Soft, Conversions, Hardware] {
            assert_eq!(f16_cpu_flags("aarch64", path), &[] as &[&str]);
        }
        // The Clang options of the IR of a native build: the CPU first, then the instructions.
        assert_eq!(
            native_ir_cpu_args("x86_64", Conversions, false).unwrap(),
            ["-march=native", "-mf16c"]
        );
        assert_eq!(
            native_ir_cpu_args("x86_64", Conversions, true).unwrap(),
            ["-march=native", "-mf16c", "-mfma"]
        );
        assert_eq!(
            native_ir_cpu_args("x86_64", Hardware, true).unwrap(),
            ["-march=native", "-mavx512fp16", "-mf16c", "-mfma"]
        );
        assert_eq!(
            native_ir_cpu_args("x86_64", Soft, false).unwrap(),
            ["-march=native"]
        );
        assert_eq!(
            native_ir_cpu_args("aarch64", Hardware, true).unwrap(),
            ["-mcpu=native"]
        );
        assert!(native_ir_cpu_args("riscv64", Soft, false).is_err());
        assert!(!fma_with(
            false,
            "x86_64",
            Cpu::Generic,
            CpuFeatures {
                fma: true,
                ..CpuFeatures::default()
            }
        ));
        assert!(fma_with(
            false,
            "x86_64",
            Cpu::Native,
            CpuFeatures {
                fma: true,
                ..CpuFeatures::default()
            }
        ));
        assert!(!fma_with(
            false,
            "x86_64",
            Cpu::Native,
            CpuFeatures::default()
        ));
        assert!(!fma_with(
            true,
            "x86_64",
            Cpu::Native,
            CpuFeatures {
                fma: true,
                ..CpuFeatures::default()
            }
        ));
        assert!(fma_with(
            false,
            "aarch64",
            Cpu::Generic,
            CpuFeatures::default()
        ));
        // Every path that a `--cpu native` build can pick on x86-64 has the flags it needs.
        for host in [
            CpuFeatures::default(),
            CpuFeatures {
                f16c: true,
                ..CpuFeatures::default()
            },
            CpuFeatures {
                f16c: true,
                avx512fp16: true,
                ..CpuFeatures::default()
            },
        ] {
            let path = f16_path(false, "linux", "x86_64", Cpu::Native, host);
            let flags = f16_cpu_flags("x86_64", path);
            assert_eq!(flags.contains(&"-mf16c"), path != Soft);
            assert_eq!(flags.contains(&"-mavx512fp16"), path == Hardware);
        }
    }

    #[test]
    fn loads_sorted_sibling_modules_and_selects_main_for_directories() {
        let (directory, project) = project(
            &[
                ("Zebra.tz", "fn value() -> i64 { 2 }"),
                ("Main.tz", "Alpha.value() + Zebra.value()"),
                ("Alpha.tz", "fn value() -> i64 { 40 }"),
                ("ignored.txt", "not a Tsuzuri module"),
                ("ignored.tsz", "not a Tsuzuri module"),
            ],
            "",
        );
        fs::create_dir(directory.path.join(".hidden")).unwrap();
        fs::write(directory.path.join(".hidden/Hidden.tz"), "invalid").unwrap();
        assert_eq!(project.input(), directory.path.join("Main.tz"));
        assert_eq!(
            project
                .sources
                .iter()
                .filter(|source| source.origin == ModuleOrigin::User)
                .map(|source| source.name.as_str())
                .collect::<Vec<_>>(),
            ["Alpha", "Main", "Zebra"]
        );
        // The embedded standard library follows the user sources, so user
        // source indices and the root are unchanged.
        assert_eq!(project.root, 1);
        let std: Vec<_> = project
            .sources
            .iter()
            .skip_while(|source| source.origin == ModuleOrigin::User)
            .collect();
        // The sources name no opt-in std module, so only the others are loaded (D-40).
        assert_eq!(
            std.len(),
            crate::stdlib::SOURCES.len() - crate::stdlib::OPT_IN.len()
        );
        assert_eq!(std.len(), crate::stdlib::sources_for(["42"]).len());
        assert!(
            std.iter()
                .all(|source| source.origin == ModuleOrigin::Std && source.path.starts_with("std"))
        );
        // The public loader with open buffers loads every std module.
        let edited = Project::load_with_overlays(&directory.path, &Default::default()).unwrap();
        assert_eq!(
            edited
                .sources
                .iter()
                .filter(|source| source.origin == ModuleOrigin::Std)
                .count(),
            crate::stdlib::SOURCES.len()
        );
        let first = llvm::emit(&project.analyze().unwrap(), Entry::Console).unwrap();
        let reloaded = Project::load(&directory.path.join("Main.tz")).unwrap();
        assert_eq!(
            first,
            llvm::emit(&reloaded.analyze().unwrap(), Entry::Console).unwrap()
        );
        let wrong_case = Project::load(&directory.path.join("MAIN.tz")).unwrap_err();
        assert!(matches!(wrong_case.diagnostic.code, "E2001" | "E1011"));
        let library = Project::load(&directory.path.join("Alpha.tz")).unwrap();
        assert_eq!(
            build(
                &library.analyze().unwrap(),
                &library,
                &directory.path.join("not-main"),
                BuildOptions::default(),
            )
            .unwrap_err()
            .code,
            "E2004"
        );
        directory.close().unwrap();
    }

    #[test]
    fn loads_all_source_kinds_and_rejects_old_extensions_and_colliding_stems() {
        let (directory, project) = project(
            &[
                ("Main.tz", "Identity { return 42 }"),
                (
                    "Identity.tc",
                    "def Return :: own 'a -> 'a\nfn Return value = value",
                ),
                (
                    "Classes.tt",
                    "class Score<'a> { def score :: 'a -> i64 }\nclass Size<'a> { def size :: 'a -> i64 }",
                ),
                ("Ignored.tzr", "not a supported source"),
            ],
            "",
        );
        assert_eq!(
            project
                .sources
                .iter()
                .filter(|source| source.origin == ModuleOrigin::User)
                .map(|source| source.name.as_str())
                .collect::<Vec<_>>(),
            ["Classes", "Identity", "Main"]
        );
        let ir = llvm::emit(&project.analyze().unwrap(), Entry::Console).unwrap();
        assert!(ir.contains("@tz.fn.Identity.Return"));
        for name in ["Classes.tt", "Identity.tc"] {
            let library = Project::load(&directory.path.join(name)).unwrap();
            let module = library.analyze().unwrap();
            assert_eq!(ir, llvm::emit(&module, Entry::Console).unwrap());
            for extension in ["tz", "tt", "tc"] {
                let output = directory.path.join(format!("Output.{extension}"));
                let options = BuildOptions {
                    emit: Emit::Llvm,
                    ..BuildOptions::default()
                };
                assert_eq!(
                    build(&module, &library, &output, options).unwrap_err().code,
                    "E2003"
                );
                assert!(!output.exists());
            }
            assert_eq!(
                build(
                    &module,
                    &library,
                    &directory.path.join("not-main"),
                    BuildOptions::default(),
                )
                .unwrap_err()
                .code,
                "E2004"
            );
        }
        let old = Project::load(&directory.path.join("Ignored.tzr")).unwrap_err();
        assert_eq!(old.diagnostic.code, "E2000");
        assert!(old.diagnostic.message.contains("rename"));
        fs::write(directory.path.join("Identity.tz"), "").unwrap();
        let collision = Project::load(&directory.path)
            .unwrap()
            .analyze()
            .unwrap_err();
        assert_eq!(collision.code, "E1011");
        directory.close().unwrap();
    }

    #[test]
    fn reports_errors_in_type_class_and_computation_files() {
        let (directory, project) = project(
            &[
                ("Main.tz", "Identity { return 42 }"),
                (
                    "Identity.tc",
                    "def Return :: i64 -> i64\nfn Return value = false",
                ),
            ],
            "",
        );
        let error = project.analyze().unwrap_err();
        assert_eq!(error.code, "E1003");
        assert_eq!(
            project.source_for(&error).path,
            directory.path.join("Identity.tc")
        );
        fs::write(
            directory.path.join("Identity.tc"),
            "def Return :: i64 -> i64\nfn Return value = value",
        )
        .unwrap();
        fs::write(
            directory.path.join("Classes.tt"),
            "class Wrong<'a> { def value :: 'b -> 'b }",
        )
        .unwrap();
        let project = Project::load(&directory.path).unwrap();
        let error = project.analyze().unwrap_err();
        assert_eq!(error.code, "E1016");
        assert_eq!(
            project.source_for(&error).path,
            directory.path.join("Classes.tt")
        );
        directory.close().unwrap();
    }

    #[test]
    fn reports_the_source_file_for_module_errors() {
        let (directory, project) = project(
            &[
                ("Main.tz", "Other.value()"),
                ("Other.tz", "// other module\nfn value() -> i64 { false }"),
            ],
            "Main.tz",
        );
        let error = project.analyze().unwrap_err();
        assert_eq!(error.code, "E1003");
        assert_eq!(
            project.source_for(&error).path,
            directory.path.join("Other.tz")
        );
        fs::write(directory.path.join("Other.tz"), [0xff]).unwrap();
        let error = Project::load(&directory.path).unwrap_err();
        assert_eq!(error.diagnostic.code, "E2001");
        assert_eq!(error.path, directory.path.join("Other.tz"));
        fs::remove_file(directory.path.join("Main.tz")).unwrap();
        let error = Project::load(&directory.path).unwrap_err();
        assert_eq!(error.path, directory.path.join("Main.tz"));
        directory.close().unwrap();
        assert!(
            BuildOptions {
                target: Target::Wasm32,
                ..BuildOptions::default()
            }
            .validate()
            .is_err()
        );
    }

    #[test]
    fn reports_std_errors_at_their_virtual_path() {
        let (directory, mut project) = project(&[("Main.tz", "0")], "Main.tz");
        project.sources.push(SourceFile {
            path: PathBuf::from("std/Broken.tz"),
            relative_path: PathBuf::from("std/Broken.tz"),
            name: "Broken".to_owned(),
            text: "def broken :: i64\nfn broken = false".to_owned(),
            origin: ModuleOrigin::Std,
            package: None,
            namespace: String::new(),
            edition: Edition::LATEST,
        });
        let error = project.analyze().unwrap_err();
        assert_eq!(error.code, "E1003");
        assert_eq!(project.source_for(&error).path, Path::new("std/Broken.tz"));
        assert_eq!(project.input(), directory.path.join("Main.tz"));
        directory.close().unwrap();
    }

    #[test]
    fn thinlto_native_link_args_distinguishes_msvc_and_mingw_windows_targets() {
        let opts = BuildOptions {
            optimization: OptLevel::O3,
            lto: LtoMode::Thin,
            cache: false,
            ..BuildOptions::default()
        };
        let msvc = crate::target::Platform::new(
            crate::target::parse_target("x86_64-pc-windows-msvc")
                .unwrap()
                .1,
        );
        let mingw = crate::target::Platform::new(
            crate::target::parse_target("x86_64-pc-windows-gnu")
                .unwrap()
                .1,
        );
        let msvc_args: Vec<String> =
            super::super::thinlto_native_link_args(opts, msvc, OsStr::new("clang"), true, None)
                .into_iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
        let mingw_args: Vec<String> =
            super::super::thinlto_native_link_args(opts, mingw, OsStr::new("clang"), true, None)
                .into_iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
        assert!(
            msvc_args
                .iter()
                .any(|a| a.starts_with("-Wl,/opt:lldltojobs=")),
            "{msvc_args:?}"
        );
        assert!(
            mingw_args
                .iter()
                .any(|a| a.starts_with("-Wl,--thinlto-jobs=")),
            "{mingw_args:?}"
        );
        assert!(
            !mingw_args.iter().any(|a| a.contains("/opt:lldltojobs")),
            "{mingw_args:?}"
        );
    }

    #[test]
    fn validate_checks_emit_relocs_target_and_emit() {
        for triple in [
            "x86_64-unknown-linux-gnu",
            "aarch64-unknown-linux-gnu",
            "x86_64-unknown-linux-musl",
            "aarch64-unknown-linux-musl",
        ] {
            let options = BuildOptions {
                triple: Triple::parse(triple),
                emit_relocs: true,
                ..BuildOptions::default()
            };
            options.validate().unwrap();
            assert!(format!("{options:?}").contains("emit_relocs: true"));
        }
        assert!(!format!("{:?}", BuildOptions::default()).contains("emit_relocs"));
        for triple in [
            "aarch64-apple-darwin",
            "x86_64-pc-windows-msvc",
            "aarch64-pc-windows-msvc",
            "x86_64-pc-windows-gnu",
        ] {
            let err = BuildOptions {
                triple: Triple::parse(triple),
                emit_relocs: true,
                ..BuildOptions::default()
            }
            .validate()
            .unwrap_err();
            assert_eq!(err.code, "E2000");
            assert!(err.message.contains("Linux ELF targets"), "{}", err.message);
        }
        for options in [
            BuildOptions {
                target: Target::Wasm32,
                emit: Emit::Wasm,
                emit_relocs: true,
                ..BuildOptions::default()
            },
            BuildOptions {
                triple: Triple::parse("x86_64-unknown-linux-gnu"),
                emit: Emit::Object,
                emit_relocs: true,
                ..BuildOptions::default()
            },
            BuildOptions {
                triple: Triple::parse("x86_64-unknown-linux-gnu"),
                emit: Emit::Shared,
                emit_relocs: true,
                ..BuildOptions::default()
            },
            BuildOptions {
                triple: Triple::parse("x86_64-unknown-linux-gnu"),
                emit: Emit::Llvm,
                emit_relocs: true,
                ..BuildOptions::default()
            },
        ] {
            let err = options.validate().unwrap_err();
            assert_eq!(err.code, "E2000");
            assert!(
                err.message
                    .contains("--emit-relocs requires Linux ELF native executable output"),
                "{}",
                err.message
            );
        }
        let fast = BuildOptions {
            backend: Backend::Fast,
            optimization: OptLevel::O0,
            triple: Triple::parse("x86_64-unknown-linux-gnu"),
            emit_relocs: true,
            ..BuildOptions::default()
        };
        assert_eq!(
            fast.validate().unwrap_err().message,
            "--backend fast does not support --emit-relocs; remove --emit-relocs or use --backend llvm"
        );
    }

    #[cfg(unix)]
    #[test]
    fn refuses_hardlinks_and_symlinks() {
        use std::os::unix::fs::symlink;
        let directory = TemporaryDirectory::new(&env::temp_dir()).unwrap();
        let input = directory.path.join("Source.tz");
        let output = directory.path.join("alias.ll");
        let link = directory.path.join("symlink.ll");
        fs::write(&input, "source").unwrap();
        fs::hard_link(&input, &output).unwrap();
        symlink(&input, &link).unwrap();
        assert!(protect_source(&input, &output).is_err());
        assert!(protect_source(&input, &link).is_err());
        directory.close().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn protects_every_module_from_output_aliases() {
        let (directory, project) = project(
            &[
                ("Main.tz", "Other.value()"),
                ("Other.tz", "fn value() -> i64 { 42 }"),
                ("Traits.tt", "class Score<'a> { def score :: 'a -> i64 }"),
                (
                    "Builder.tc",
                    "def Return :: 'a -> 'a\nfn Return value = value",
                ),
            ],
            "Main.tz",
        );
        let module = project.analyze().unwrap();
        let other = directory.path.join("Other.tz");
        let options = BuildOptions {
            emit: Emit::Llvm,
            ..BuildOptions::default()
        };
        for name in ["Other.tz", "Traits.tt", "Builder.tc"] {
            let input = directory.path.join(name);
            let alias = directory.path.join(format!("{name}.ll"));
            fs::hard_link(&input, &alias).unwrap();
            for output in [&input, &alias] {
                assert_eq!(
                    build(&module, &project, output, options).unwrap_err().code,
                    "E2003"
                );
            }
        }
        assert_eq!(
            fs::read_to_string(other).unwrap(),
            "fn value() -> i64 { 42 }"
        );
        directory.close().unwrap();
    }

    #[test]
    fn selector_args_pins_unoptimized_aarch64_to_selection_dag() {
        for triple in [
            Triple::Aarch64AppleDarwin,
            Triple::Aarch64LinuxGnu,
            Triple::Aarch64WindowsMsvc,
        ] {
            let platform = Platform::new(Some(triple));
            assert_eq!(selector_args(platform, false), &["-fno-global-isel"]);
            assert!(selector_args(platform, true).is_empty());
        }
        for triple in [Triple::X86_64LinuxGnu, Triple::X86_64WindowsMsvc] {
            let platform = Platform::new(Some(triple));
            assert!(selector_args(platform, false).is_empty());
            assert!(selector_args(platform, true).is_empty());
        }
    }

    #[test]
    fn simd_thinlto_cache_disables_and_retains_marker_on_cleanup_failure() {
        let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
        let marker = dir.path.join(".narrow-shift.checking");
        fs::write(&marker, b"").unwrap();
        // A non-empty directory named `llvmcache-*` makes `fs::remove_file` fail even as root.
        let stuck = dir.path.join("llvmcache-stuck");
        fs::create_dir(&stuck).unwrap();
        fs::write(stuck.join("keep"), b"x").unwrap();

        assert!(prepare_simd_thinlto_cache(&dir.path).is_none());
        assert!(marker.exists());

        let mut marker_opt = Some(marker.clone());
        cleanup_simd_thinlto_cache(&dir.path, &BTreeSet::new(), &mut marker_opt);
        assert!(marker_opt.is_some());
        assert!(marker.exists());

        // Missing directory fails enumeration cleanly without claiming an empty cache.
        assert!(llvmcache_entries(&dir.path.join("missing")).is_err());

        // Once the stuck entry is removed, stale cleanup succeeds and clears the marker.
        fs::remove_dir_all(&stuck).unwrap();
        let prepared = prepare_simd_thinlto_cache(&dir.path);
        assert!(prepared.is_some());
        let (lock, before, active_marker) = prepared.unwrap();
        assert!(before.is_empty());
        let mut active = Some(active_marker);
        cleanup_simd_thinlto_cache(&dir.path, &before, &mut active);
        drop(lock);
        assert!(active.is_none());
        assert!(!marker.exists());
    }

    #[test]
    fn gc90_select_trap_site_matches_line_ends_and_prefers_raw_site() {
        use crate::trap::{RawTrapReport, TrapKind, TrapSite, TrapSource};

        let text = "let n = 2\n10 / n + 100 / (n - 2)\n";
        let sources = [TrapSource {
            path: "./Main.tz",
            text,
        }];
        let site = |id: u32, start: usize| TrapSite {
            id,
            kind: TrapKind::IntegerDivisionByZero,
            span: Span {
                start,
                end: start + 1,
                source: Some(0),
            },
        };
        let raw = |id: u32| RawTrapReport {
            site: id,
            slide: 0,
            truncated: false,
            addresses: Vec::new(),
        };
        let col1 = site(2, 10); // line 2, column 1
        let col10 = site(22, 19); // line 2, column 10
        let col10_dup = site(23, 19); // same span as col10

        // Column 1 must not prefix-match column 10, even when raw.site points to column 1 (child report).
        let stderr = "trap: integer division by zero at ./Main.tz:2:10\n";
        let sites = [col1.clone(), col10.clone()];
        assert_eq!(
            select_trap_site(&sites, &sources, stderr, None).map(|s| s.id),
            Some(22)
        );
        let child_raw = raw(2);
        assert_eq!(
            select_trap_site(&sites, &sources, stderr, Some(&child_raw)).map(|s| s.id),
            Some(22)
        );

        // Output without a trailing newline right before the trap line still matches.
        let concatenated = "partial outputtrap: integer division by zero at ./Main.tz:2:10\r\n";
        assert_eq!(
            select_trap_site(&sites, &sources, concatenated, None).map(|s| s.id),
            Some(22)
        );

        // Same-span sites are disambiguated by raw.site, falling back to the first reported site.
        let dup_sites = [col10.clone(), col10_dup];
        let dup_raw = raw(23);
        assert_eq!(
            select_trap_site(&dup_sites, &sources, stderr, Some(&dup_raw)).map(|s| s.id),
            Some(23)
        );
        assert_eq!(
            select_trap_site(&dup_sites, &sources, stderr, None).map(|s| s.id),
            Some(22)
        );

        // A message not at the end of a line does not match, even when raw.site matches a site id.
        let mid_line = "trap: integer division by zero at ./Main.tz:2:10 trailing\n";
        assert_eq!(
            select_trap_site(&sites, &sources, mid_line, Some(&child_raw)),
            None
        );
        assert_eq!(
            select_trap_site(&sites, &sources, "", Some(&child_raw)),
            None
        );
    }
}
