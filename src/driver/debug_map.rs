//! `--debug-map` (PB23): a macOS `-O0 -g` executable whose DWARF stays in the objects of its codegen units.
//!
//! Apple's linker copies no DWARF: it writes the path and the modification time of every object that has some
//! into the symbol table of the executable (the debug map, `N_OSO`), and LLDB reads the DWARF of an object from
//! that path when it needs it. The objects of codegen units are entries of the unit cache (`<cache>/units/<key>/
//! artifact`), which outlive the build, so a build that links them from there needs no `dsymutil` and writes no
//! `<output>.dwarf`.
//!
//! LLDB ignores an object whose modification time is not the one in the debug map, so the entry of the whole-build
//! cache of such an executable carries a record of its objects ([`OBJECTS`]): the entry is used only while every
//! object is still the file that the executable was linked from ([`alive`]).

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use super::{TemporaryDirectory, driver_error_of, io_error};
use crate::cache::CachedArtifact;
use crate::diagnostic::{Diagnostic, DiagnosticKind};

/// The name of the record in an entry of the whole-build cache, in the place of `dwarf`.
pub(super) const OBJECTS: &str = "objects";

fn modified(path: &Path) -> io::Result<(u64, u32)> {
    let metadata = fs::metadata(path)?;
    if !metadata.is_file() {
        return Err(io::Error::other("the object is not a regular file"));
    }
    let time = metadata
        .modified()?
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?;
    Ok((time.as_secs(), time.subsec_nanos()))
}

/// The record of the objects that an executable is linked from: the modification time and the path of each, as
/// JSON. The caller reads the times before the link, so that an object replaced during the link leaves a record
/// that is dead rather than one that agrees with a file the debug map does not name.
pub(super) fn record(objects: &[PathBuf]) -> io::Result<Vec<u8>> {
    let entries = objects
        .iter()
        .map(|object| {
            let (seconds, nanoseconds) = modified(object)?;
            let path = object
                .to_str()
                .ok_or_else(|| io::Error::other("the path of the object is not UTF-8"))?;
            Ok((seconds, nanoseconds, path))
        })
        .collect::<io::Result<Vec<_>>>()?;
    Ok(serde_json::to_vec(&entries)?)
}

/// The objects of the unit cache (`<cache>/units/<key>/artifact`) under names that end in `.o`, for the link of a debug
/// map executable: a hard link `artifact.o` beside each, made by the first build that needs it (the same file, so the
/// same modification time, and gone with the entry). A linker that tells an object by its extension takes them, as
/// `zig cc` of the bundled toolchain does (PB26); `None` when a link cannot be made, and the build writes the `.dwarf`.
pub(super) fn linkable(objects: &[PathBuf]) -> Option<Vec<PathBuf>> {
    objects
        .iter()
        .map(|artifact| {
            let object = artifact.with_extension("o");
            match fs::hard_link(artifact, &object) {
                Ok(()) => Some(object),
                // The link of an earlier build, unless the name holds another file.
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    same_file(artifact, &object).then_some(object)
                }
                Err(_) => None,
            }
        })
        .collect()
}

#[cfg(unix)]
fn same_file(left: &Path, right: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (fs::metadata(left), fs::metadata(right)) {
        (Ok(left), Ok(right)) => left.dev() == right.dev() && left.ino() == right.ino(),
        _ => false,
    }
}

/// A debug map is built on a Mac only (`BuildOptions::validate`).
#[cfg(not(unix))]
fn same_file(_: &Path, _: &Path) -> bool {
    false
}

/// Whether every object of a [`record`] is still the file that it names, with the modification time that the debug
/// map holds. A unit that the cache evicted, or evicted and stored again, makes the record dead.
pub(super) fn alive(record: &[u8]) -> bool {
    let Ok(entries) = serde_json::from_slice::<Vec<(u64, u32, String)>>(record) else {
        return false;
    };
    !entries.is_empty()
        && entries.iter().all(|(seconds, nanoseconds, path)| {
            modified(Path::new(path)).is_ok_and(|time| time == (*seconds, *nanoseconds))
        })
}

/// Whether `cached` is the entry of a `--debug-map` build that left no `.dwarf`: the files that the same build
/// with a `.dwarf` has (`expected`), with the record in the place of `dwarf`. The caller asks [`alive`] next.
pub(super) fn holds_record<'a>(
    cached: &CachedArtifact,
    expected: impl Iterator<Item = &'a str>,
) -> bool {
    let expected: BTreeSet<&str> = expected
        .map(|name| if name == "dwarf" { OBJECTS } else { name })
        .collect();
    expected.contains(OBJECTS) && cached.files.keys().map(String::as_str).eq(expected)
}

/// The record of `cached`, when [`holds_record`] and the objects are [`alive`].
pub(super) fn usable<'a>(cached: &CachedArtifact, expected: impl Iterator<Item = &'a str>) -> bool {
    holds_record(cached, expected)
        && cached
            .files
            .get(OBJECTS)
            .is_some_and(|record| alive(&record.bytes))
}

/// Runs `publish` without the `.dwarf` that an earlier build without `--debug-map` left beside the output: it
/// describes another executable, and a debugger that is told to read it (`target symbols add`) refuses it. The file
/// waits in the temporary directory of the build (beside the output, and gone with the build) and returns when the
/// publication fails, so that the outputs of the earlier build stay as they were. When it cannot return either, the
/// temporary directory stays and the error names it, as `publish_outputs` does for the sidecars that it restores.
pub(super) fn publish_without_sidecar(
    sidecar: &Path,
    temporary: &mut TemporaryDirectory,
    publish: impl FnOnce(&mut TemporaryDirectory) -> Result<(), Diagnostic>,
) -> Result<(), Diagnostic> {
    let aside = temporary.path.join("stale-sidecar");
    let moved = match fs::symlink_metadata(sidecar) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(error) => return Err(io_error("inspect stale debug sidecar", sidecar, error)),
        // A directory is not a sidecar of an earlier build, and the cleanup of the build would delete its contents.
        Ok(metadata) if metadata.is_dir() => {
            return Err(io_error(
                "remove stale debug sidecar",
                sidecar,
                io::Error::other("it is a directory"),
            ));
        }
        Ok(_) => {
            fs::rename(sidecar, &aside)
                .map_err(|error| io_error("remove stale debug sidecar", sidecar, error))?;
            true
        }
    };
    let Err(error) = publish(temporary) else {
        return Ok(());
    };
    if moved && let Err(restore_error) = fs::rename(&aside, sidecar) {
        temporary.keep();
        return Err(driver_error_of(
            DiagnosticKind::OutputPublicationFailed,
            format!(
                "output publication failed ({}) and the debug sidecar of the earlier build could not be restored ({restore_error}); recovery files remain in '{}'",
                error.message,
                temporary.path.display()
            ),
        ));
    }
    Err(error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::CachedFile;
    use std::collections::BTreeMap;

    fn entry(names: &[&str], record: &[u8]) -> CachedArtifact {
        CachedArtifact {
            files: names
                .iter()
                .map(|name| {
                    let bytes = if *name == OBJECTS {
                        record.to_vec()
                    } else {
                        Vec::new()
                    };
                    ((*name).to_owned(), CachedFile { bytes, mode: 0o644 })
                })
                .collect::<BTreeMap<_, _>>(),
            messages: Vec::new(),
        }
    }

    #[test]
    fn a_record_dies_when_an_object_is_removed_or_written_again() {
        let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
        let objects = [directory.path.join("a"), directory.path.join("b")];
        for object in &objects {
            fs::write(object, b"object").unwrap();
        }
        let text = record(&objects).unwrap();
        assert!(alive(&text));
        assert!(usable(
            &entry(&["artifact", OBJECTS, "traps"], &text),
            ["artifact", "dwarf", "traps"].into_iter()
        ));
        // The entry of a build that fell back to dsymutil has a `dwarf` and no record; another set of files is
        // another build.
        for names in [&["artifact", "dwarf"][..], &["artifact", OBJECTS]] {
            assert!(!holds_record(
                &entry(names, &text),
                ["artifact", "dwarf", "traps"].into_iter()
            ));
        }
        assert!(!holds_record(
            &entry(&["artifact", OBJECTS], &text),
            ["artifact"].into_iter()
        ));

        // The same bytes at another time are another file to LLDB.
        let earlier = fs::File::options().write(true).open(&objects[1]).unwrap();
        earlier
            .set_modified(UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000))
            .unwrap();
        drop(earlier);
        assert!(!alive(&text));
        let text = record(&objects).unwrap();
        assert!(alive(&text));
        fs::remove_file(&objects[0]).unwrap();
        assert!(!alive(&text));
        assert!(record(&objects).is_err());

        assert!(!alive(b"[]"));
        assert!(!alive(b"not json"));
        directory.close().unwrap();
    }

    // A debug map is built on a Mac only; elsewhere `same_file` refuses every existing link.
    #[cfg(unix)]
    #[test]
    fn linkable_objects_are_hard_links_with_the_time_of_the_artifact() {
        let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
        let artifacts = [
            directory.path.join("a").join("artifact"),
            directory.path.join("b").join("artifact"),
        ];
        for artifact in &artifacts {
            fs::create_dir(artifact.parent().unwrap()).unwrap();
            fs::write(artifact, b"object").unwrap();
        }
        let linked = linkable(&artifacts).unwrap();
        assert_eq!(
            linked,
            artifacts
                .iter()
                .map(|artifact| artifact.with_extension("o"))
                .collect::<Vec<_>>()
        );
        // A later build finds the links that an earlier one made, and the record of the links follows the artifacts.
        assert_eq!(linkable(&artifacts).unwrap(), linked);
        for (link, artifact) in linked.iter().zip(&artifacts) {
            assert_eq!(modified(link).unwrap(), modified(artifact).unwrap());
        }
        let text = record(&linked).unwrap();
        assert!(alive(&text));
        assert_eq!(fs::read(&linked[0]).unwrap(), b"object");
        // Another file under the name of the link is not the artifact that the cache checked.
        fs::remove_file(&linked[0]).unwrap();
        fs::write(&linked[0], b"other").unwrap();
        assert!(linkable(&artifacts).is_none());
        fs::remove_file(&linked[0]).unwrap();
        assert_eq!(linkable(&artifacts).unwrap(), linked);
        // An entry that the cache removed has no artifact to link.
        fs::remove_dir_all(artifacts[1].parent().unwrap()).unwrap();
        assert!(!alive(&text));
        assert!(linkable(&artifacts).is_none());
        directory.close().unwrap();
    }

    #[test]
    fn a_stale_sidecar_goes_with_the_publication_and_returns_when_it_fails() {
        let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
        let mut staging = TemporaryDirectory::new(&directory.path).unwrap();
        let sidecar = directory.path.join("app.dwarf");
        let failure = |_: &mut TemporaryDirectory| {
            Err(driver_error_of(
                DiagnosticKind::ExternalToolFailed,
                "the publication failed",
            ))
        };
        // Nothing to take away.
        publish_without_sidecar(&sidecar, &mut staging, |_| Ok(())).unwrap();
        assert!(publish_without_sidecar(&sidecar, &mut staging, failure).is_err());
        assert!(!sidecar.exists());

        fs::write(&sidecar, b"earlier").unwrap();
        assert!(publish_without_sidecar(&sidecar, &mut staging, failure).is_err());
        assert_eq!(fs::read(&sidecar).unwrap(), b"earlier");
        publish_without_sidecar(&sidecar, &mut staging, |_| {
            assert!(!sidecar.exists());
            Ok(())
        })
        .unwrap();
        assert!(!sidecar.exists());

        // A directory is refused before anything is published.
        fs::create_dir(&sidecar).unwrap();
        let mut published = false;
        assert!(
            publish_without_sidecar(&sidecar, &mut staging, |_| {
                published = true;
                Ok(())
            })
            .is_err()
        );
        assert!(!published && sidecar.is_dir());
        fs::remove_dir(&sidecar).unwrap();

        // The publication fails and the sidecar cannot return (something that is not empty took its place): the
        // file stays in the temporary directory, which stays, and the error says where.
        fs::write(&sidecar, b"earlier").unwrap();
        let error = publish_without_sidecar(&sidecar, &mut staging, |staging| {
            fs::create_dir(&sidecar).unwrap();
            fs::write(sidecar.join("occupied"), b"").unwrap();
            failure(staging)
        })
        .unwrap_err();
        assert!(
            error.message.contains("the publication failed")
                && error.message.contains("could not be restored")
                && error.message.contains(&staging.path.display().to_string()),
            "{}",
            error.message
        );
        let kept = staging.path.join("stale-sidecar");
        drop(staging);
        assert_eq!(fs::read(&kept).unwrap(), b"earlier");
        directory.close().unwrap();
    }
}
