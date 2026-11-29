//! `tsuzuri notarize Name.app --keychain-profile NAME` (M16): sends a bundle that `build --emit app`
//! signed with a Developer ID to Apple's notary service and staples the ticket to it.
//!
//! The signature is checked first, so a bundle that Apple would refuse is reported before anything is
//! uploaded: `codesign --verify --deep --strict` must pass, and `codesign -dv --verbose=4` must show a
//! `Developer ID Application` authority, the hardened runtime and a secure timestamp. Then the bundle is
//! put in a zip with `ditto -c -k --keepParent` in a temporary directory beside it, submitted with
//! `notarytool submit --wait --output-format json`, and stapled with `stapler staple` and checked with
//! `stapler validate`. No secret passes through the compiler: `notarytool` reads the credentials of the
//! keychain profile that `xcrun notarytool store-credentials` made, and only its name is passed on.

use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::process::Command;

use crate::diagnostic::Diagnostic;
use crate::diagnostic_kinds::DiagnosticKind;
use crate::driver::{self, TemporaryDirectory, driver_error_of};

/// How many issues of a rejected submission the error lists.
pub const MAX_ISSUES: usize = 20;

/// A command and the arguments that come before the ones a step adds (`xcrun notarytool`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tool {
    pub program: OsString,
    pub prefix: Vec<OsString>,
}

impl Tool {
    fn command(&self) -> Command {
        let mut command = Command::new(&self.program);
        command.args(&self.prefix);
        command
    }

    /// The tool as messages name it: `xcrun notarytool`, or the path of `TSUZURI_NOTARYTOOL`.
    fn shown(&self) -> String {
        std::iter::once(self.program.as_os_str())
            .chain(self.prefix.iter().map(OsString::as_os_str))
            .map(OsStr::to_string_lossy)
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// The tools of the steps after the check of the signature.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotarizeTools {
    pub notarytool: Tool,
    pub stapler: Tool,
}

impl NotarizeTools {
    /// `TSUZURI_NOTARYTOOL` (even when empty), or `xcrun notarytool`: there is no `/usr/bin/notarytool`.
    /// `stapler` is always `xcrun stapler`.
    pub fn from_environment() -> Self {
        let xcrun = |name: &str| Tool {
            program: "xcrun".into(),
            prefix: vec![name.into()],
        };
        Self {
            notarytool: match std::env::var_os("TSUZURI_NOTARYTOOL") {
                Some(program) => Tool {
                    program,
                    prefix: Vec::new(),
                },
                None => xcrun("notarytool"),
            },
            stapler: xcrun("stapler"),
        }
    }
}

/// What a signature lacks for notarization.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missing {
    DeveloperId,
    HardenedRuntime,
    Timestamp,
}

impl Missing {
    fn needed(self) -> &'static str {
        match self {
            Missing::DeveloperId => "a Developer ID Application signature",
            Missing::HardenedRuntime => "the hardened runtime",
            Missing::Timestamp => "a secure timestamp",
        }
    }

    fn setting(self) -> &'static str {
        match self {
            Missing::DeveloperId => "sign_identity",
            Missing::HardenedRuntime => "hardened_runtime = true",
            Missing::Timestamp => "timestamp = true",
        }
    }
}

/// What the description of a signature (`codesign -dv --verbose=4`, which codesign writes to standard
/// error) lacks for notarization: an `Authority=Developer ID Application:` line, `runtime` among the
/// flags of the code directory, and a `Timestamp=` line (an ad-hoc or untimestamped signature has a
/// `Signed Time=` line or none).
pub fn readiness(display: &str) -> Vec<Missing> {
    let lines = || display.lines().map(str::trim);
    let developer_id = lines().any(|line| line.starts_with("Authority=Developer ID Application:"));
    let runtime = lines().any(|line| {
        line.split_whitespace().any(|word| {
            word.strip_prefix("flags=")
                .and_then(|flags| flags.split_once('('))
                .and_then(|(_, rest)| rest.strip_suffix(')'))
                .is_some_and(|names| names.split(',').any(|name| name == "runtime"))
        })
    });
    let timestamp = lines().any(|line| line.starts_with("Timestamp="));
    [
        (developer_id, Missing::DeveloperId),
        (runtime, Missing::HardenedRuntime),
        (timestamp, Missing::Timestamp),
    ]
    .into_iter()
    .filter_map(|(present, missing)| (!present).then_some(missing))
    .collect()
}

/// `a`, `a and b`, `a, b and c`.
fn listed(items: &[&str]) -> String {
    match items {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// The error of a bundle whose signature lacks `missing` (not empty).
pub fn unsuitable(name: &str, missing: &[Missing]) -> Diagnostic {
    let needed: Vec<_> = missing.iter().map(|missing| missing.needed()).collect();
    let settings: Vec<_> = missing.iter().map(|missing| missing.setting()).collect();
    driver_error_of(
        DiagnosticKind::NotarizeSignatureUnsuitable,
        format!(
            "'{name}' is not ready for notarization: it needs {}; set [macos] {}, then build it again with --emit app",
            listed(&needed),
            listed(&settings)
        ),
    )
}

/// The `id` and `status` of the JSON that `notarytool submit --output-format json` writes to standard
/// output; an error when the text is not such an object.
pub fn submission(json: &str) -> Result<(String, String), String> {
    let value: serde_json::Value =
        serde_json::from_str(json.trim()).map_err(|error| error.to_string())?;
    let field = |name: &str| {
        value
            .get(name)
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| format!("no string '{name}'"))
    };
    Ok((field("id")?, field("status")?))
}

/// The issues of the log of a submission (`notarytool log <id>`, JSON on standard output), one line each
/// (`severity: message (path)`), at most [`MAX_ISSUES`] and then a count of the rest.
pub fn issues(json: &str) -> Vec<String> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(json.trim()) else {
        return Vec::new();
    };
    let Some(list) = value.get("issues").and_then(serde_json::Value::as_array) else {
        return Vec::new();
    };
    let text = |issue: &serde_json::Value, name: &str| {
        issue
            .get(name)
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
    };
    let mut lines: Vec<String> = list
        .iter()
        .take(MAX_ISSUES)
        .map(|issue| {
            let severity = text(issue, "severity").unwrap_or_else(|| "issue".to_owned());
            let message = text(issue, "message").unwrap_or_else(|| issue.to_string());
            match text(issue, "path") {
                Some(path) => format!("{severity}: {message} ({path})"),
                None => format!("{severity}: {message}"),
            }
        })
        .collect();
    if list.len() > MAX_ISSUES {
        lines.push(format!("and {} more", list.len() - MAX_ISSUES));
    }
    lines
}

fn not_runnable(tool: &str, error: std::io::Error, hint: &str) -> Diagnostic {
    driver_error_of(
        DiagnosticKind::ExternalToolNotRunnable,
        format!("cannot execute '{tool}': {error}; {hint}"),
    )
}

const CODESIGN_HINT: &str =
    "notarize checks the signature with codesign from /usr/bin (TSUZURI_CODESIGN names another)";
const NOTARYTOOL_HINT: &str = "notarize runs notarytool of the Xcode Command Line Tools through xcrun (TSUZURI_NOTARYTOOL names another); xcode-select --install installs them";
const STAPLER_HINT: &str =
    "notarize staples the ticket with xcrun stapler of the Xcode Command Line Tools";
const DITTO_HINT: &str = "notarize puts the bundle in a zip with ditto from /usr/bin";

/// The bundle as the tools get it: its absolute path, which no tool can read as an option (a relative
/// `-Probe.app` would be one to codesign, ditto, notarytool and stapler).
fn absolute(app: &Path) -> Result<std::path::PathBuf, Diagnostic> {
    crate::cache::real_path(app).map_err(|error| driver::io_error("resolve bundle", app, error))
}

/// The name of the bundle in messages.
fn name_of(app: &Path) -> String {
    app.file_name()
        .unwrap_or(app.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// `tsuzuri notarize`: checks the signature of `app`, then [`submit_and_staple`] with the tools of the
/// environment. Returns the line that the command prints.
pub fn notarize(app: &Path, profile: &str) -> Result<String, Diagnostic> {
    let name = name_of(app);
    let app = &absolute(app)?;
    let codesign = driver::resolve_tool("TSUZURI_CODESIGN", "codesign").1;
    let shown = codesign.to_string_lossy().into_owned();
    let verified = Command::new(&codesign)
        .args(["--verify", "--deep", "--strict"])
        .arg(app)
        .output()
        .map_err(|error| not_runnable(&shown, error, CODESIGN_HINT))?;
    if !verified.status.success() {
        return Err(driver_error_of(
            DiagnosticKind::NotarizeSignatureUnsuitable,
            format!(
                "'{name}' is not ready for notarization: its signature does not verify (codesign --verify --deep --strict, {}):\n{}{}",
                verified.status,
                String::from_utf8_lossy(&verified.stdout),
                String::from_utf8_lossy(&verified.stderr).trim_end()
            ),
        ));
    }
    let mut describe = Command::new(&codesign);
    describe.args(["-dv", "--verbose=4"]).arg(app);
    let display = driver::run_tool(&mut describe, CODESIGN_HINT)?;
    let missing = readiness(&display);
    if !missing.is_empty() {
        return Err(unsuitable(&name, &missing));
    }
    submit_and_staple(app, profile, &NotarizeTools::from_environment())
}

/// The steps after the check of the signature: the zip, the submission, and the stapling. The tests pass
/// tools that record their arguments; `tsuzuri notarize` passes [`NotarizeTools::from_environment`].
/// The temporary directory beside `app` that holds the zip is removed whether the steps succeed or not.
#[doc(hidden)]
pub fn submit_and_staple(
    app: &Path,
    profile: &str,
    tools: &NotarizeTools,
) -> Result<String, Diagnostic> {
    let name = name_of(app);
    let app = &absolute(app)?;
    let parent = app
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let temporary = TemporaryDirectory::new(parent)?;
    let stem = Path::new(&name)
        .file_stem()
        .map_or_else(|| name.clone(), |stem| stem.to_string_lossy().into_owned());
    let zip = temporary.path.join(format!("{stem}.zip"));
    let mut ditto = Command::new("ditto");
    ditto.args(["-c", "-k", "--keepParent"]).arg(app).arg(&zip);
    driver::run_tool(&mut ditto, DITTO_HINT)?;

    let notarytool = tools.notarytool.shown();
    let mut submit = tools.notarytool.command();
    submit.arg("submit").arg(&zip).args([
        "--keychain-profile",
        profile,
        "--wait",
        "--output-format",
        "json",
    ]);
    let submitted = submit
        .output()
        .map_err(|error| not_runnable(&notarytool, error, NOTARYTOOL_HINT))?;
    let stdout = String::from_utf8_lossy(&submitted.stdout);
    let stderr = String::from_utf8_lossy(&submitted.stderr);
    // The status decides, not the exit code: an error of the credentials comes as text on standard error,
    // and the exit code of an `Invalid` submission is not documented.
    let (id, status) = submission(&stdout).map_err(|_| {
        let output = [stderr.trim(), stdout.trim()]
            .into_iter()
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        driver_error_of(
            DiagnosticKind::ExternalToolFailed,
            format!(
                "'{notarytool} submit' reported no submission ({}):\n{output}\n{NOTARYTOOL_HINT}",
                submitted.status
            ),
        )
    })?;
    if status != "Accepted" {
        let mut message =
            format!("notarization of '{name}' ended with status {status} (submission {id})");
        let mut log = tools.notarytool.command();
        log.arg("log")
            .arg(&id)
            .args(["--keychain-profile", profile]);
        match log.output() {
            Ok(output) if output.status.success() => {
                for issue in issues(&String::from_utf8_lossy(&output.stdout)) {
                    message.push('\n');
                    message.push_str(&issue);
                }
            }
            Ok(output) => message.push_str(&format!(
                "\nthe log of the submission could not be read ({}): {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            )),
            Err(error) => message.push_str(&format!(
                "\nthe log of the submission could not be read: {error}"
            )),
        }
        message.push_str(&format!(
            "\n'{notarytool} log {id} --keychain-profile {profile}' prints the whole log"
        ));
        return Err(driver_error_of(
            DiagnosticKind::NotarizationRejected,
            message,
        ));
    }

    for step in ["staple", "validate"] {
        let mut stapler = tools.stapler.command();
        stapler.arg(step).arg(app);
        driver::run_tool(&mut stapler, STAPLER_HINT)?;
    }
    drop(temporary);
    Ok(format!(
        "notarized '{name}' (submission {id}); the ticket is stapled"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_read_as_english() {
        assert_eq!(listed(&["a"]), "a");
        assert_eq!(listed(&["a", "b"]), "a and b");
        assert_eq!(listed(&["a", "b", "c"]), "a, b and c");
    }
}
