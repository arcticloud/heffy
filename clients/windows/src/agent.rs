//! Heffy for coding agents (skills/heffy/SKILL.md).
//!
//! - `heffy-cli mcp`: the MCP server on stdin/stdout (or `--http ADDR` with
//!   `HEFFY_MCP_TOKEN`), only through the running app: it never captures
//!   the screen on its own. It is the bundled brain's `mcp --require-app`, started
//!   the way the brain itself is: the installed Python only, isolated (`-I`),
//!   held open while it starts, in a job that ends with this program.
//! - `heffy-cli mcp --print-config [--client claude|codex|cursor|opencode]`:
//!   the one entry to add to the agent's MCP config, with this program's
//!   absolute path. Prints only; reads no settings and starts nothing.
//! - `heffy-cli doctor [--json]`: the brain's `doctor --json` (schema 1, in
//!   SKILL.md), or the same facts as plain lines.
//! - `heffy-cli diagnostics export [--out PATH]`: the brain's redacted
//!   diagnostics zip, saved via the same isolated bundled Python.
//!
//! What an agent can do through MCP is what the brain's control channel
//! allows: look, run a task, act through safety, stop. It cannot answer a
//! confirmation or change a safety setting (tests/test_agent_mcp_safety.py).

use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

use crate::brain;

/// The agents `--print-config` knows, by the name `--client` takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Client {
    Claude,
    Codex,
    Cursor,
    OpenCode,
}

impl Client {
    pub fn parse(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "claude" | "claude-code" => Some(Self::Claude),
            "codex" => Some(Self::Codex),
            "cursor" => Some(Self::Cursor),
            "opencode" => Some(Self::OpenCode),
            _ => None,
        }
    }
}

/// What `heffy-cli` was asked to do, when it is one of the agent commands.
#[derive(Debug, PartialEq, Eq)]
pub enum Agent {
    PrintConfig(Client),
    /// Run the bundled brain's command with these arguments (`mcp ...`).
    Mcp(Vec<String>),
    Doctor {
        json: bool,
        port: Option<u16>,
    },
    /// Run the bundled brain's command with these arguments (`diagnostics export ...`).
    Diagnostics(Vec<String>),
}

pub const USAGE: &str = "\
       heffy-cli mcp [--http 127.0.0.1:8766]      Heffy's MCP server for a coding agent
       heffy-cli mcp --print-config [--client claude|codex|cursor|opencode]
       heffy-cli doctor [--json] [--port N]       is Heffy ready (the running app's brain)
       heffy-cli diagnostics export [--out PATH]  save a redacted diagnostics zip";

/// `None`: not an agent command (the session client's own flags follow).
/// Relative `diagnostics export --out` paths are resolved against the
/// process's current folder before hardening moves it (call this from
/// `main` before `harden_process`).
pub fn parse(args: &[String]) -> Option<Result<Agent, String>> {
    let profile = profile_from_env();
    parse_with_resolver(args, profile.as_deref(), &absolute_path)
}

/// The profile folder `~` names: `USERPROFILE` on Windows, `HOME` elsewhere.
fn profile_from_env() -> Option<String> {
    #[cfg(windows)]
    {
        std::env::var("USERPROFILE").ok()
    }
    #[cfg(not(windows))]
    {
        std::env::var("HOME").ok()
    }
}

/// Make a relative path absolute with `std::path::absolute`, which uses the
/// process's current folder on every drive (`GetFullPathNameW` on Windows).
fn absolute_path(path: &Path) -> Result<PathBuf, String> {
    std::path::absolute(path).map_err(|e| format!("--out path cannot be resolved: {} ({e})", path.display()))
}

/// Parse agent commands, resolving a `diagnostics export --out` path only
/// after the command and its options are recognized.
fn parse_with_resolver(
    args: &[String],
    profile: Option<&str>,
    absolute: &dyn Fn(&Path) -> Result<PathBuf, String>,
) -> Option<Result<Agent, String>> {
    let (first, rest) = args.split_first()?;
    match first.as_str() {
        "mcp" => Some(parse_mcp(rest)),
        "doctor" => Some(parse_doctor(rest)),
        "diagnostics" => Some(parse_diagnostics(rest, profile, absolute)),
        _ => None,
    }
}

fn parse_mcp(rest: &[String]) -> Result<Agent, String> {
    if !rest.iter().any(|a| a == "--print-config") {
        if rest.iter().any(|a| a == "--client") {
            return Err("--client goes with --print-config".into());
        }
        // `--require-app`: the MCP server works only through the connected
        // app's session and never captures the screen on its own (mcp/__init__.py).
        let args = ["mcp", "--require-app"].into_iter().map(String::from);
        return Ok(Agent::Mcp(args.chain(rest.iter().cloned()).collect()));
    }
    let mut client = Client::Claude;
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--print-config" => {}
            "--client" => {
                let name = it
                    .next()
                    .ok_or("--client needs a name: claude, codex, cursor or opencode")?;
                client = Client::parse(name)
                    .ok_or_else(|| format!("unknown client {name}: use claude, codex, cursor or opencode"))?;
            }
            other => return Err(format!("unknown argument {other} for mcp --print-config")),
        }
    }
    Ok(Agent::PrintConfig(client))
}

fn resolve_out(
    value: &str,
    profile: Option<&str>,
    absolute: &dyn Fn(&Path) -> Result<PathBuf, String>,
) -> Result<String, String> {
    if value.is_empty() {
        return Err("--out needs a path".into());
    }
    let expanded = expand_user_path(value, profile)?;
    let path = Path::new(&expanded);
    if path.is_absolute() {
        return Ok(expanded);
    }
    let resolved = absolute(path)?;
    let done = resolved.to_string_lossy().into_owned();
    if Path::new(&done).is_absolute() {
        Ok(done)
    } else {
        Err(format!("--out path cannot be resolved: {value}"))
    }
}

#[cfg(windows)]
fn usable_profile<'a>(profile: Option<&'a str>, value: &str) -> Result<&'a str, String> {
    match profile {
        Some(profile) if !profile.is_empty() && Path::new(profile).is_absolute() => Ok(profile),
        _ => Err(format!(
            "--out path cannot be resolved: {value} (the user profile folder is not set)"
        )),
    }
}

/// Resolve a `diagnostics export --out` path before process hardening moves
/// the current folder to System32: `~`, `~\` and `~/` name the user's
/// profile folder; drive-relative (`C:foo`, any drive), root-relative
/// (`\foo`) and plain relative paths become absolute through the process's
/// current folders. A path that cannot be made absolute is refused.
#[cfg(windows)]
fn expand_user_path(value: &str, profile: Option<&str>) -> Result<String, String> {
    if value == "~" {
        return Ok(usable_profile(profile, value)?.to_string());
    }
    let Some(rest) = value.strip_prefix('~') else {
        return Ok(value.to_string());
    };
    if !(rest.starts_with('\\') || rest.starts_with('/')) {
        return Err(format!("--out path cannot be resolved: {value}"));
    }
    let profile = usable_profile(profile, value)?;
    // Strip exactly one separator: anything left that is rooted or carries a
    // drive/UNC prefix would replace the profile folder in `Path::join`.
    let tail = &rest[1..];
    if tail.is_empty() {
        return Ok(profile.to_string());
    }
    let tail_path = Path::new(tail);
    if tail_path
        .components()
        .any(|c| matches!(c, Component::Prefix(_) | Component::RootDir))
    {
        return Err(format!("--out path cannot be resolved: {value}"));
    }
    let tail = tail.replace('/', "\\");
    let joined = Path::new(profile).join(tail);
    if !joined.starts_with(Path::new(profile)) {
        return Err(format!("--out path cannot be resolved: {value}"));
    }
    Ok(joined.to_string_lossy().into_owned())
}

/// POSIX home expansion: `~` and `~/...` name `HOME`, other `~user` forms
/// are refused; `~\...` stays a literal relative name, as Python's
/// `expanduser` leaves it. A missing or empty `HOME` is an error, never the
/// current folder.
#[cfg(not(windows))]
fn expand_user_path(value: &str, profile: Option<&str>) -> Result<String, String> {
    if value == "~" || value.starts_with("~/") {
        let home = match profile {
            Some(home) if !home.is_empty() => home,
            _ => return Err("cannot resolve ~: HOME is not set".into()),
        };
        if !Path::new(home).is_absolute() {
            return Err(format!(
                "--out path cannot be resolved: {value} (HOME is not an absolute path)"
            ));
        }
        if value == "~" || value == "~/" {
            return Ok(home.to_string());
        }
        let tail = &value[2..];
        let tail_path = Path::new(tail);
        if tail_path
            .components()
            .any(|c| matches!(c, Component::Prefix(_) | Component::RootDir))
        {
            return Err(format!("--out path cannot be resolved: {value}"));
        }
        let joined = Path::new(home).join(tail_path);
        if !joined.starts_with(Path::new(home)) {
            return Err(format!("--out path cannot be resolved: {value}"));
        }
        return Ok(joined.to_string_lossy().into_owned());
    }
    if value.starts_with('~') && !value.starts_with("~\\") {
        return Err("~user paths are not supported, write the full path".into());
    }
    Ok(value.to_string())
}

fn parse_diagnostics(
    rest: &[String],
    profile: Option<&str>,
    absolute: &dyn Fn(&Path) -> Result<PathBuf, String>,
) -> Result<Agent, String> {
    let Some((command, arguments)) = rest.split_first() else {
        return Err("diagnostics needs a command: export".into());
    };
    if command != "export" {
        return Err(format!("unknown diagnostics command {command}: use export"));
    }
    let mut args = vec!["diagnostics".to_string(), "export".to_string()];
    let mut it = arguments.iter();
    while let Some(arg) = it.next() {
        if arg == "--out" {
            let value = it.next().ok_or("--out needs a path")?;
            if value.is_empty() || (value.starts_with('-') && value != "-") {
                return Err("--out needs a path".into());
            }
            args.push("--out".into());
            args.push(resolve_out(value, profile, absolute)?);
        } else if let Some(value) = arg.strip_prefix("--out=") {
            if value.is_empty() || (value.starts_with('-') && value != "-") {
                return Err("--out needs a path".into());
            }
            args.push(format!("--out={}", resolve_out(value, profile, absolute)?));
        } else {
            args.push(arg.clone());
        }
    }
    Ok(Agent::Diagnostics(args))
}

fn parse_doctor(rest: &[String]) -> Result<Agent, String> {
    let (mut json, mut port) = (false, None);
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--json" => json = true,
            "--port" => {
                let n = it.next().ok_or("--port needs a number")?;
                port = Some(
                    n.parse::<u16>()
                        .ok()
                        .filter(|p| *p > 0)
                        .ok_or("--port is a number from 1 to 65535")?,
                );
            }
            other => return Err(format!("unknown argument {other} for doctor")),
        }
    }
    Ok(Agent::Doctor { json, port })
}

/// This program's path as a person would type it: absolute, without the
/// `\\?\` prefix `canonicalize` adds on Windows.
pub fn display_path(exe: &Path) -> String {
    let s = exe.to_string_lossy();
    s.strip_prefix(r"\\?\").unwrap_or(&s).to_string()
}

/// A TOML basic string: quotes, backslashes and control characters escaped.
fn toml_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The entry to merge into the agent's MCP config, for the program at `exe`.
/// Only the `heffy` entry: the agent adds it next to what is there.
pub fn print_config(client: Client, exe: &Path) -> String {
    let command = display_path(exe);
    // The path as a JSON string (quotes and backslashes escaped). The rest is
    // written out so the fields read in the order the tools' docs show them.
    let path = serde_json::to_string(&command).expect("plain JSON");
    match client {
        // Claude Code (.mcp.json, or `claude mcp add-json`) and Cursor
        // (.cursor/mcp.json): the same mcpServers shape.
        Client::Claude | Client::Cursor => format!(
            "{{\n  \"mcpServers\": {{\n    \"heffy\": {{\n      \"type\": \"stdio\",\n      \"command\": {path},\n      \"args\": [\"mcp\"]\n    }}\n  }}\n}}\n"
        ),
        // ~/.codex/config.toml. The brain's first start can take longer than
        // Codex's default 10 s while Windows scans the bundled Python.
        Client::Codex => format!(
            "[mcp_servers.heffy]\ncommand = {}\nargs = [\"mcp\"]\nstartup_timeout_sec = 30\n",
            toml_string(&command)
        ),
        Client::OpenCode => format!(
            "{{\n  \"$schema\": \"https://opencode.ai/config.json\",\n  \"mcp\": {{\n    \"servers\": {{\n      \"heffy\": {{\n        \"type\": \"local\",\n        \"command\": [{path}, \"mcp\"]\n      }}\n    }}\n  }}\n}}\n"
        ),
    }
}

/// Why the agent commands cannot run from this copy of the program.
pub const NOT_INSTALLED: &str = "This heffy-cli has no Heffy brain next to it, so mcp, doctor and diagnostics cannot run. \
     Install Heffy (scripts/install.ps1 or the MSI from the releases page) and use the heffy-cli in \
     C:\\Program Files\\Heffy\\bin. In a source checkout, install the Python package with pip install -e . and run its command with mcp, doctor --json or diagnostics export instead.";

/// The bundled brain's command for `args` (`mcp ...`, `doctor --json`, `diagnostics export ...`),
/// started as `heffy-brain.cmd` starts the brain: isolated, no owner token.
pub fn brain_command(python: &Path, args: &[String]) -> Command {
    let mut cmd = Command::new(python);
    cmd.args(["-I", "-B", "-m", "heffy.cli"])
        .args(args)
        .env_remove("HEFFY_OWNER_TOKEN");
    cmd
}

/// The trusted bundled Python for the program at `exe`, or why there is none.
fn python_for(exe: &Path) -> Result<PathBuf, String> {
    match brain::trusted_bundled_python(exe, brain::dev_run(), &crate::trust::only_trusted_can_write)? {
        Some(p) => Ok(p),
        None => Err(NOT_INSTALLED.into()),
    }
}

/// Run the brain's command with this program's stdin and stdout (MCP speaks
/// over them) and return its exit code.
fn run_inherited(python: &Path, args: &[String]) -> Result<i32, String> {
    #[cfg(windows)]
    let _held = (!brain::dev_run())
        .then(|| crate::trust::pin_program(python, true))
        .transpose()?;
    let mut cmd = brain_command(python, args);
    cmd.stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());
    let (mut child, _job) =
        brain::spawn_contained(&mut cmd, 0).map_err(|e| format!("could not start the brain: {e}"))?;
    let status = child.wait().map_err(|e| format!("the brain did not finish: {e}"))?;
    Ok(status.code().unwrap_or(1))
}

/// `doctor --json` from the brain: its stdout as printed (one JSON object,
/// in the brain's own key order), parsed, and its exit code.
fn doctor_json(python: &Path, port: Option<u16>) -> Result<(String, Value, i32), String> {
    #[cfg(windows)]
    let _held = (!brain::dev_run())
        .then(|| crate::trust::pin_program(python, true))
        .transpose()?;
    let mut args = vec!["doctor".to_string(), "--json".to_string()];
    if let Some(p) = port {
        args.extend(["--port".to_string(), p.to_string()]);
    }
    let mut cmd = brain_command(python, &args);
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::inherit());
    let (child, _job) = brain::spawn_contained(&mut cmd, 0).map_err(|e| format!("could not start the brain: {e}"))?;
    let out = child
        .wait_with_output()
        .map_err(|e| format!("the brain's check did not finish: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let report = serde_json::from_str(&text).map_err(|_| {
        format!(
            "the brain's check did not print a report (exit code {}). Reinstall Heffy if this repeats.",
            out.status.code().unwrap_or(1)
        )
    })?;
    Ok((text, report, out.status.code().unwrap_or(1)))
}

/// The report when there is no brain to ask: schema 1, every check named.
pub fn not_installed_report(why: &str) -> Value {
    let unknown = |detail: &str, required: bool| json!({ "ok": false, "required": required, "status": "unknown", "detail": detail, "fix": null });
    json!({
        "schema": 1,
        "name": "heffy",
        "version": env!("CARGO_PKG_VERSION"),
        "ok": false,
        "checks": {
            "brain": { "ok": false, "required": true, "status": "not_installed", "detail": why, "fix": "Install Heffy, then run this check again." },
            "app": unknown("Unknown until Heffy is installed.", true),
            "screen": unknown("Unknown until Heffy is installed.", true),
            "model": unknown("Unknown until Heffy is installed.", true),
            "speech": unknown("Unknown until Heffy is installed.", false),
            "permissions": unknown("Unknown until Heffy is installed.", false),
            "safety": unknown("Unknown until Heffy is installed.", false),
        },
        "fixes": ["Install Heffy, then run this check again."],
    })
}

const NAMES: [(&str, &str); 8] = [
    ("brain", "Brain"),
    ("app", "App"),
    ("screen", "Screen"),
    ("model", "Model"),
    ("speech", "Voice"),
    ("permissions", "Permissions"),
    ("safety", "Safety"),
    ("compatibility", "Compatibility"),
];

/// The report as lines a person reads in a terminal.
pub fn render(report: &Value) -> String {
    let version = report["version"].as_str().unwrap_or("?");
    let mut out = format!("Heffy {version}\n\n");
    for (key, name) in NAMES {
        let c = &report["checks"][key];
        if c.is_null() {
            continue;
        }
        let mark = match (c["ok"].as_bool(), c["required"].as_bool()) {
            (Some(true), _) => "ok  ",
            (_, Some(true)) => "FIX ",
            _ => "note",
        };
        out.push_str(&format!(
            "  {mark}  {name:<12} {}\n",
            c["detail"].as_str().unwrap_or("")
        ));
    }
    let fixes: Vec<&str> = report["fixes"]
        .as_array()
        .map(|f| f.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if report["ok"].as_bool() == Some(true) && fixes.is_empty() {
        out.push_str("\nHeffy is ready.\n");
    } else {
        if report["ok"].as_bool() == Some(true) {
            out.push_str("\nHeffy is ready. Optional:\n");
        } else {
            out.push_str("\nHeffy is not ready yet. To fix:\n");
        }
        for (i, f) in fixes.iter().enumerate() {
            out.push_str(&format!("  {}. {f}\n", i + 1));
        }
    }
    out
}

/// Run an agent command; the process exit code.
pub fn run(agent: Agent, exe: &Path) -> i32 {
    match agent {
        Agent::PrintConfig(client) => {
            println!("{}", print_config(client, exe).trim_end());
            if python_for(exe).is_err() {
                eprintln!("Note: {NOT_INSTALLED}");
            }
            0
        }
        Agent::Mcp(args) => match python_for(exe).and_then(|p| run_inherited(&p, &args)) {
            Ok(code) => code,
            Err(e) => {
                eprintln!("{e}");
                1
            }
        },
        Agent::Diagnostics(args) => match python_for(exe).and_then(|p| run_inherited(&p, &args)) {
            Ok(code) => code,
            Err(e) => {
                eprintln!("{e}");
                1
            }
        },
        Agent::Doctor { json, port } => {
            let (text, report, code) = match python_for(exe).and_then(|p| doctor_json(&p, port)) {
                Ok(r) => r,
                Err(e) => {
                    let report = not_installed_report(&e);
                    (serde_json::to_string_pretty(&report).expect("plain JSON"), report, 1)
                }
            };
            if json {
                println!("{text}");
            } else {
                print!("{}", render(&report));
            }
            code
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|a| a.to_string()).collect()
    }

    const EXE: &str = r"C:\Program Files\Heffy\bin\heffy-cli.exe";

    #[test]
    fn the_agent_commands_are_parsed_and_the_session_flags_left_alone() {
        assert_eq!(parse(&s(&["--fake"])), None);
        assert_eq!(parse(&s(&[])), None);
        // The installed MCP server works only through the connected app.
        assert_eq!(parse(&s(&["mcp"])), Some(Ok(Agent::Mcp(s(&["mcp", "--require-app"])))));
        assert_eq!(
            parse(&s(&["mcp", "--http", "127.0.0.1:8766"])),
            Some(Ok(Agent::Mcp(s(&["mcp", "--require-app", "--http", "127.0.0.1:8766"]))))
        );
        assert_eq!(
            parse(&s(&["mcp", "--print-config"])),
            Some(Ok(Agent::PrintConfig(Client::Claude)))
        );
        for (name, client) in [
            ("claude", Client::Claude),
            ("Codex", Client::Codex),
            ("cursor", Client::Cursor),
            ("opencode", Client::OpenCode),
        ] {
            assert_eq!(
                parse(&s(&["mcp", "--print-config", "--client", name])),
                Some(Ok(Agent::PrintConfig(client)))
            );
            assert_eq!(
                parse(&s(&["mcp", "--client", name, "--print-config"])),
                Some(Ok(Agent::PrintConfig(client)))
            );
        }
        assert!(
            parse(&s(&["mcp", "--print-config", "--client", "vim"]))
                .unwrap()
                .unwrap_err()
                .contains("unknown client vim")
        );
        assert!(parse(&s(&["mcp", "--print-config", "--client"])).unwrap().is_err());
        assert!(parse(&s(&["mcp", "--print-config", "--http", "x"])).unwrap().is_err());
        assert!(parse(&s(&["mcp", "--client", "codex"])).unwrap().is_err());
        let absolute_out = if cfg!(windows) {
            r"C:\out\bundle.zip"
        } else {
            "/out/bundle.zip"
        };
        assert_eq!(
            parse(&s(&["diagnostics", "export", "--out", absolute_out])),
            Some(Ok(Agent::Diagnostics(s(&[
                "diagnostics",
                "export",
                "--out",
                absolute_out
            ]))))
        );
        assert!(parse(&s(&["diagnostics"])).unwrap().is_err());
        assert!(parse(&s(&["diagnostics", "nope"])).unwrap().is_err());
        assert_eq!(
            parse(&s(&["doctor"])),
            Some(Ok(Agent::Doctor {
                json: false,
                port: None
            }))
        );
        assert_eq!(
            parse(&s(&["doctor", "--port", "8799", "--json"])),
            Some(Ok(Agent::Doctor {
                json: true,
                port: Some(8799)
            }))
        );
        for bad in [
            &["doctor", "--port", "0"][..],
            &["doctor", "--port", "70000"],
            &["doctor", "--ping"],
        ] {
            assert!(parse(&s(bad)).unwrap().is_err(), "{bad:?}");
        }
    }

    fn out_path_with(
        args: &[&str],
        profile: Option<&str>,
        absolute: &dyn Fn(&Path) -> Result<PathBuf, String>,
    ) -> Result<String, String> {
        match parse_with_resolver(&s(args), profile, absolute) {
            Some(Ok(Agent::Diagnostics(a))) => match a.last() {
                Some(last) => Ok(last.strip_prefix("--out=").unwrap_or(last).to_string()),
                None => Ok(String::new()),
            },
            Some(Err(e)) => Err(e),
            Some(other) => panic!("expected diagnostics, got {other:?}"),
            None => panic!("not an agent command"),
        }
    }

    #[test]
    fn relative_diagnostics_out_paths_are_resolved_after_parsing_diagnostics_only() {
        let cwd = std::env::temp_dir().join("heffy-diagnostics-start-folder");
        let resolve_from_cwd = |p: &Path| -> Result<PathBuf, String> { Ok(std::path::absolute(&cwd).unwrap().join(p)) };
        let profile = if cfg!(windows) { r"C:\Users\Ann" } else { "/home/ann" };
        let expected_file = cwd.join("bundle.zip").to_string_lossy().into_owned();
        assert_eq!(
            parse_with_resolver(
                &s(&["diagnostics", "export", "--out", "bundle.zip"]),
                Some(profile),
                &resolve_from_cwd
            ),
            Some(Ok(Agent::Diagnostics(s(&[
                "diagnostics",
                "export",
                "--out",
                expected_file.as_str()
            ]))))
        );
        let expected_equals = format!("--out={}", cwd.join("nested/bundle.zip").display());
        assert_eq!(
            parse_with_resolver(
                &s(&["diagnostics", "export", "--out=nested/bundle.zip"]),
                Some(profile),
                &resolve_from_cwd
            ),
            Some(Ok(Agent::Diagnostics(s(&[
                "diagnostics",
                "export",
                expected_equals.as_str()
            ]))))
        );
        let absolute = std::env::temp_dir().join("already.zip").to_string_lossy().into_owned();
        assert_eq!(
            parse_with_resolver(
                &s(&["diagnostics", "export", "--out", absolute.as_str()]),
                Some(profile),
                &resolve_from_cwd
            ),
            Some(Ok(Agent::Diagnostics(s(&[
                "diagnostics",
                "export",
                "--out",
                absolute.as_str()
            ]))))
        );
        let expected_home = Path::new(profile).join("bundle.zip").to_string_lossy().into_owned();
        assert_eq!(
            parse_with_resolver(
                &s(&["diagnostics", "export", "--out", "~/bundle.zip"]),
                Some(profile),
                &resolve_from_cwd
            ),
            Some(Ok(Agent::Diagnostics(s(&[
                "diagnostics",
                "export",
                "--out",
                expected_home.as_str()
            ]))))
        );
        assert_eq!(
            parse_with_resolver(
                &s(&["diagnostics", "export", "--out"]),
                Some(profile),
                &resolve_from_cwd
            ),
            Some(Err("--out needs a path".into()))
        );
        assert_eq!(
            parse_with_resolver(
                &s(&["diagnostics", "export", "--out="]),
                Some(profile),
                &resolve_from_cwd
            ),
            Some(Err("--out needs a path".into()))
        );
        // Session arguments are not rewritten even when their text contains `--out`.
        assert_eq!(
            parse_with_resolver(&s(&["--out", "bundle.zip"]), Some(profile), &resolve_from_cwd),
            None
        );
        assert_eq!(
            parse_with_resolver(&s(&["--text", "--out"]), Some(profile), &resolve_from_cwd),
            None
        );
    }

    #[cfg(windows)]
    #[test]
    fn drive_relative_and_root_relative_out_paths_resolve_before_hardening() {
        let cwd = std::env::current_dir().expect("current folder");
        let cwd_text = cwd.to_string_lossy().into_owned();
        let current_drive = cwd_text[..2].to_string();
        let profile = Some(r"C:\Users\Ann");
        // Same-drive drive-relative path resolves in the folder Heffy started
        // in, not in System32 after hardening.
        let same = format!("{current_drive}heffy-probe-same.zip");
        let expected_same = cwd.join("heffy-probe-same.zip").to_string_lossy().into_owned();
        assert_eq!(
            out_path_with(&["diagnostics", "export", "--out", &same], profile, &absolute_path),
            Ok(expected_same)
        );
        // Cross-drive drive-relative path goes through std::path::absolute
        // (that drive's process folder) instead of being refused.
        let other_drive = if current_drive.eq_ignore_ascii_case("D:") {
            "C:"
        } else {
            "D:"
        };
        let cross = format!("{other_drive}heffy-probe-cross.zip");
        let expected_cross = std::path::absolute(Path::new(&cross)).expect("cross-drive path resolves");
        assert!(expected_cross.is_absolute());
        let got = out_path_with(&["diagnostics", "export", "--out", &cross], profile, &absolute_path).unwrap();
        assert_eq!(got, expected_cross.to_string_lossy());
        assert!(
            got.to_ascii_lowercase().starts_with(&other_drive.to_ascii_lowercase()),
            "{got}"
        );
        // Root-relative path stays on the current drive.
        let root = r"\heffy-probe-root.zip";
        let expected_root = std::path::absolute(Path::new(root)).expect("root-relative path resolves");
        assert_eq!(
            out_path_with(&["diagnostics", "export", "--out", root], profile, &absolute_path),
            Ok(expected_root.to_string_lossy().into_owned())
        );
    }

    #[cfg(windows)]
    #[test]
    fn tilde_paths_expand_against_the_injected_profile_and_rooted_suffixes_are_refused() {
        let profile = Some(r"C:\Users\Ann");
        let untouched = |p: &Path| -> Result<PathBuf, String> { Ok(p.to_path_buf()) };
        assert_eq!(
            out_path_with(&["diagnostics", "export", "--out", "~"], profile, &untouched),
            Ok(r"C:\Users\Ann".into())
        );
        assert_eq!(
            out_path_with(&["diagnostics", "export", "--out", r"~\x"], profile, &untouched),
            Ok(r"C:\Users\Ann\x".into())
        );
        assert_eq!(
            out_path_with(&["diagnostics", "export", "--out", "~/x"], profile, &untouched),
            Ok(r"C:\Users\Ann\x".into())
        );
        assert_eq!(
            out_path_with(
                &["diagnostics", "export", "--out", r"~\notes\foo.zip"],
                profile,
                &untouched
            ),
            Ok(r"C:\Users\Ann\notes\foo.zip".into())
        );
        assert_eq!(
            out_path_with(
                &["diagnostics", "export", "--out", "~/notes/foo.zip"],
                profile,
                &untouched
            ),
            Ok(r"C:\Users\Ann\notes\foo.zip".into())
        );
        assert_eq!(
            out_path_with(
                &["diagnostics", "export", "--out", r"~\x"],
                Some(r"C:\Users\Ann\"),
                &untouched
            ),
            Ok(r"C:\Users\Ann\x".into())
        );
        assert_eq!(
            out_path_with(&["diagnostics", "export", "--out=~/x"], profile, &untouched),
            Ok(r"C:\Users\Ann\x".into())
        );
        // A tilde suffix that is rooted or carries a drive/UNC prefix must be
        // refused before Path::join can replace the profile folder.
        for bad in [
            r"~\C:\x",
            r"~/\\server\x",
            r"~/C:x",
            r"~/\x",
            r"~\D:relative",
            r"~\\server\share\x",
            r"~other\x",
            r"~other",
        ] {
            let got = out_path_with(&["diagnostics", "export", "--out", bad], profile, &untouched);
            assert!(got.is_err(), "{bad:?} became {got:?}");
        }
        for profile in [None, Some(""), Some(r"relative\home")] {
            let got = out_path_with(&["diagnostics", "export", "--out", r"~\x"], profile, &untouched);
            assert!(got.is_err(), "profile {profile:?} became {got:?}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn unresolved_out_paths_are_refused() {
        let profile = Some(r"C:\Users\Ann");
        let resolve = |p: &Path| -> Result<PathBuf, String> {
            let text = p.to_string_lossy();
            match text.as_ref() {
                "C:x.zip" => Ok(r"C:\Users\Ann\project\x.zip".into()),
                "D:x.zip" => Ok(r"D:\start-on-d\x.zip".into()),
                r"\x.zip" => Ok(r"C:\x.zip".into()),
                "-" => Ok(r"C:\Users\Ann\project\-".into()),
                "relative.zip" => Ok(r"C:\Users\Ann\project\relative.zip".into()),
                "stays-relative.zip" => Ok(PathBuf::from("stays-relative.zip")),
                "cannot.zip" => Err("--out path cannot be resolved: simulated failure".into()),
                _ => Ok(Path::new(r"C:\Users\Ann\project").join(p)),
            }
        };
        assert_eq!(
            out_path_with(&["diagnostics", "export", "--out", "C:x.zip"], profile, &resolve),
            Ok(r"C:\Users\Ann\project\x.zip".into())
        );
        assert_eq!(
            out_path_with(&["diagnostics", "export", "--out", "D:x.zip"], profile, &resolve),
            Ok(r"D:\start-on-d\x.zip".into())
        );
        assert_eq!(
            out_path_with(&["diagnostics", "export", "--out", r"\x.zip"], profile, &resolve),
            Ok(r"C:\x.zip".into())
        );
        assert_eq!(
            out_path_with(
                &["diagnostics", "export", "--out", r"\\server\share\x.zip"],
                profile,
                &resolve
            ),
            Ok(r"\\server\share\x.zip".into())
        );
        assert_eq!(
            out_path_with(&["diagnostics", "export", "--out", r"C:\out\x.zip"], profile, &resolve),
            Ok(r"C:\out\x.zip".into())
        );
        assert_eq!(
            out_path_with(&["diagnostics", "export", "--out", "-"], profile, &resolve),
            Ok(r"C:\Users\Ann\project\-".into())
        );
        assert_eq!(
            out_path_with(&["diagnostics", "export", "--out", "relative.zip"], profile, &resolve),
            Ok(r"C:\Users\Ann\project\relative.zip".into())
        );
        for (value, profile) in [
            ("", Some(r"C:\Users\Ann")),
            ("stays-relative.zip", Some(r"C:\Users\Ann")),
            ("cannot.zip", Some(r"C:\Users\Ann")),
            (r"~\x", None),
        ] {
            let got = out_path_with(&["diagnostics", "export", "--out", value], profile, &resolve);
            assert!(got.is_err(), "{value:?} with {profile:?} became {got:?}");
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn posix_tilde_and_relative_paths_resolve_before_hardening() {
        let cwd = Path::new("/work/project");
        let resolve = |p: &Path| -> Result<PathBuf, String> { Ok(cwd.join(p)) };
        let home = Some("/home/ann");
        assert_eq!(
            out_path_with(&["diagnostics", "export", "--out", "~"], home, &resolve),
            Ok("/home/ann".into())
        );
        assert_eq!(
            out_path_with(&["diagnostics", "export", "--out", "~/notes/foo.zip"], home, &resolve),
            Ok("/home/ann/notes/foo.zip".into())
        );
        assert_eq!(
            out_path_with(&["diagnostics", "export", "--out", "bundle.zip"], home, &resolve),
            Ok("/work/project/bundle.zip".into())
        );
        assert_eq!(
            out_path_with(&["diagnostics", "export", "--out", "/abs/out.zip"], home, &resolve),
            Ok("/abs/out.zip".into())
        );
        assert_eq!(
            out_path_with(&["diagnostics", "export", "--out", r"~\x"], home, &resolve),
            Ok(r"/work/project/~\x".into())
        );
        for (bad, profile) in [
            ("~//x", home),
            ("~/x", None),
            ("~/x", Some("")),
            ("~/x", Some("relative/home")),
            ("~other/x", home),
            ("~other", home),
        ] {
            let got = out_path_with(&["diagnostics", "export", "--out", bad], profile, &resolve);
            assert!(got.is_err(), "{bad:?} with {profile:?} became {got:?}");
        }
        let fail = |_: &Path| -> Result<PathBuf, String> { Err("simulated failure".into()) };
        assert!(out_path_with(&["diagnostics", "export", "--out", "x.zip"], home, &fail).is_err());
        let stays_relative = |p: &Path| -> Result<PathBuf, String> { Ok(p.to_path_buf()) };
        assert!(out_path_with(&["diagnostics", "export", "--out", "x.zip"], home, &stays_relative).is_err());
    }

    #[cfg(not(windows))]
    #[test]
    fn posix_tilde_errors_name_home_and_unsupported_user_paths() {
        let resolve = |p: &Path| -> Result<PathBuf, String> { Ok(Path::new("/work/project").join(p)) };
        let home = Some("/home/ann");
        // `~` and `~/x` use HOME.
        assert_eq!(
            out_path_with(&["diagnostics", "export", "--out", "~"], home, &resolve),
            Ok("/home/ann".into())
        );
        assert_eq!(
            out_path_with(&["diagnostics", "export", "--out", "~/x"], home, &resolve),
            Ok("/home/ann/x".into())
        );
        // HOME unset or empty is an error, not the current folder.
        for profile in [None, Some("")] {
            for path in ["~", "~/x"] {
                assert_eq!(
                    out_path_with(&["diagnostics", "export", "--out", path], profile, &resolve),
                    Err("cannot resolve ~: HOME is not set".into()),
                    "{path:?} with {profile:?}"
                );
            }
        }
        // `~user/x` is not expanded.
        for path in ["~ann", "~ann/x"] {
            assert_eq!(
                out_path_with(&["diagnostics", "export", "--out", path], home, &resolve),
                Err("~user paths are not supported, write the full path".into()),
                "{path:?}"
            );
        }
    }

    #[test]
    fn the_installed_layout_launches_diagnostics_through_the_bundled_python() {
        let dir = std::env::temp_dir().join(format!("heffy-agent-installed-{}", std::process::id()));
        let bin = dir.join("bin");
        let python = dir.join("brain").join("python").join("python.exe");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(python.parent().unwrap()).unwrap();
        std::fs::write(&python, b"stub").unwrap();
        let exe = bin.join("heffy-cli.exe");
        let found = brain::trusted_bundled_python(&exe, true, &|_| true).unwrap();
        assert_eq!(found, Some(python.clone()));
        let expected_out = dir.join("relative.zip").to_string_lossy().into_owned();
        let base = dir.clone();
        let resolve_from_base = move |p: &Path| -> Result<PathBuf, String> { Ok(base.join(p)) };
        let parsed = parse_with_resolver(
            &s(&["diagnostics", "export", "--out", "relative.zip"]),
            None,
            &resolve_from_base,
        )
        .unwrap()
        .unwrap();
        let Agent::Diagnostics(args) = parsed else {
            panic!("expected diagnostics dispatch");
        };
        let cmd = brain_command(&python, &args);
        let command_args: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(
            command_args,
            s(&[
                "-I",
                "-B",
                "-m",
                "heffy.cli",
                "diagnostics",
                "export",
                "--out",
                expected_out.as_str()
            ])
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn claude_and_cursor_get_one_mcp_servers_entry_with_the_absolute_path() {
        for client in [Client::Claude, Client::Cursor] {
            let text = print_config(client, Path::new(EXE));
            let v: Value = serde_json::from_str(&text).unwrap();
            assert_eq!(
                v,
                json!({"mcpServers": {"heffy": {"type": "stdio", "command": EXE, "args": ["mcp"]}}})
            );
            assert!(
                text.contains(r#""C:\\Program Files\\Heffy\\bin\\heffy-cli.exe""#),
                "{text}"
            );
            let at = |k: &str| text.find(k).unwrap();
            assert!(
                at("\"type\"") < at("\"command\"") && at("\"command\"") < at("\"args\""),
                "{text}"
            );
        }
    }

    #[test]
    fn codex_gets_a_toml_table_that_reads_back_to_the_same_path() {
        let text = print_config(Client::Codex, Path::new(EXE));
        assert_eq!(
            text,
            "[mcp_servers.heffy]\ncommand = \"C:\\\\Program Files\\\\Heffy\\\\bin\\\\heffy-cli.exe\"\nargs = [\"mcp\"]\nstartup_timeout_sec = 30\n"
        );
        assert_eq!(toml_string(r#"C:\a "b"\c"#), r#""C:\\a \"b\"\\c""#);
        assert_eq!(toml_string("a\u{7}b"), "\"a\\u0007b\"");
    }

    #[test]
    fn opencode_gets_a_local_server_with_the_command_as_a_list() {
        let v: Value = serde_json::from_str(&print_config(Client::OpenCode, Path::new(EXE))).unwrap();
        assert_eq!(
            v["mcp"]["servers"]["heffy"],
            json!({"type": "local", "command": [EXE, "mcp"]})
        );
        assert_eq!(v["$schema"], "https://opencode.ai/config.json");
        let quoted: Value =
            serde_json::from_str(&print_config(Client::OpenCode, Path::new(r#"C:\a "b"\heffy-cli.exe"#))).unwrap();
        assert_eq!(
            quoted["mcp"]["servers"]["heffy"]["command"][0],
            r#"C:\a "b"\heffy-cli.exe"#
        );
    }

    /// What OpenCode's own schema (a part of it is copied into the tests
    /// folder, with its source and date) says is wrong with `config`'s MCP
    /// servers: the current place is `mcp.servers.<name>`, and a server
    /// directly under `mcp` is the deprecated V1 form.
    fn opencode_schema_errors(config: &Value) -> Vec<String> {
        let schema: Value = serde_json::from_str(include_str!("../tests/opencode-config-mcp.schema.json")).unwrap();
        let mcp_schema = &schema["properties"]["mcp"];
        let local = &schema["$defs"]["Mcp.LocalConfigEncoded"];
        let mut errors = Vec::new();
        for (key, value) in config["mcp"].as_object().into_iter().flatten() {
            if mcp_schema["properties"].get(key).is_none() {
                assert_eq!(mcp_schema["additionalProperties"]["deprecated"], true);
                errors.push(format!("mcp.{key}: a server directly under mcp is deprecated"));
                continue;
            }
            if key != "servers" {
                continue;
            }
            let server_ref = &mcp_schema["properties"]["servers"]["additionalProperties"]["anyOf"][0]["$ref"];
            assert_eq!(server_ref, "#/$defs/Mcp.LocalConfigEncoded");
            for (name, entry) in value.as_object().into_iter().flatten() {
                let Some(entry) = entry.as_object() else {
                    errors.push(format!("mcp.servers.{name}: not an object"));
                    continue;
                };
                for required in local["required"].as_array().unwrap() {
                    if !entry.contains_key(required.as_str().unwrap()) {
                        errors.push(format!("mcp.servers.{name}: {required} is missing"));
                    }
                }
                assert_eq!(local["additionalProperties"], false);
                for (field, v) in entry {
                    let prop = &local["properties"][field];
                    let fits = match prop["type"].as_str() {
                        Some("string") => v.is_string() && prop["enum"].as_array().is_none_or(|e| e.contains(v)),
                        Some("array") => v
                            .as_array()
                            .is_some_and(|a| prop["items"]["type"] == "string" && a.iter().all(Value::is_string)),
                        Some("boolean") => v.is_boolean(),
                        Some("object") => v.is_object(),
                        _ => false,
                    };
                    if !fits {
                        errors.push(format!("mcp.servers.{name}.{field}: not allowed by the schema"));
                    }
                }
            }
        }
        errors
    }

    #[test]
    fn the_opencode_entry_fits_opencodes_own_schema() {
        let v: Value = serde_json::from_str(&print_config(Client::OpenCode, Path::new(EXE))).unwrap();
        assert_eq!(opencode_schema_errors(&v), Vec::<String>::new());
        assert!(!v["mcp"]["servers"]["heffy"].is_null());
        // The shape the review asked for is OpenCode's deprecated V1 form.
        let v1 = json!({"mcp": {"heffy": {"type": "local", "command": [EXE, "mcp"], "enabled": true}}});
        assert_eq!(
            opencode_schema_errors(&v1),
            ["mcp.heffy: a server directly under mcp is deprecated"]
        );
        let wrong = json!({"mcp": {"servers": {"heffy": {"type": "stdio", "command": EXE, "args": ["mcp"]}}}});
        assert_eq!(
            opencode_schema_errors(&wrong).len(),
            3,
            "{:?}",
            opencode_schema_errors(&wrong)
        );
    }

    #[test]
    fn the_printed_path_has_no_verbatim_prefix() {
        assert_eq!(
            display_path(Path::new(r"\\?\C:\Program Files\Heffy\bin\heffy-cli.exe")),
            EXE
        );
        assert_eq!(display_path(Path::new(EXE)), EXE);
    }

    /// The installed `heffy-cli doctor` renders the Python report through
    /// this table, so the compatibility reason (with its stable code in the
    /// detail) must be one of the rendered rows (Sol review round 2).
    #[test]
    fn the_doctor_render_shows_the_compatibility_reason_and_code() {
        let report = json!({
            "schema": 1,
            "name": "heffy",
            "version": "0.2.6",
            "ok": false,
            "checks": {
                "brain": { "ok": true, "required": true, "status": "running", "detail": "The brain is running.", "fix": null },
                "compatibility": {
                    "ok": false,
                    "required": true,
                    "status": "blocked",
                    "detail": "s_mode: This PC is in S mode, which only allows apps from the Microsoft Store, so Heffy cannot run here.",
                    "fix": "Open Settings > System > Activation, switch out of S mode, then install Heffy again."
                },
            },
            "fixes": ["Open Settings > System > Activation, switch out of S mode, then install Heffy again."],
        });
        let text = render(&report);
        assert!(text.contains("Compatibility"), "{text}");
        assert!(text.contains("s_mode: This PC is in S mode"), "{text}");
        assert!(text.contains("FIX"), "{text}");
        assert!(text.contains("Open Settings > System > Activation"), "{text}");
        // The report without the brain has no compatibility check to render.
        assert!(!render(&not_installed_report("no brain")).contains("Compatibility"));
    }

    #[test]
    fn the_brain_command_is_isolated_and_carries_no_owner_token() {
        let cmd = brain_command(
            Path::new(r"C:\Program Files\Heffy\brain\python\python.exe"),
            &s(&["mcp"]),
        );
        let args: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(args, s(&["-I", "-B", "-m", "heffy.cli", "mcp"]));
        assert!(
            cmd.get_envs().any(|(k, v)| k == "HEFFY_OWNER_TOKEN" && v.is_none()),
            "the owner token is removed"
        );
    }

    #[test]
    fn a_copy_without_the_brain_says_so_and_runs_nothing() {
        let dir = std::env::temp_dir().join(format!("heffy-agent-{}", std::process::id()));
        let bin = dir.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let exe = bin.join("heffy-cli.exe");
        assert_eq!(python_for(&exe).unwrap_err(), NOT_INSTALLED);
        assert_eq!(run(Agent::Mcp(s(&["mcp"])), &exe), 1);
        assert_eq!(run(Agent::Doctor { json: true, port: None }, &exe), 1);
        assert_eq!(run(Agent::Diagnostics(s(&["diagnostics", "export"])), &exe), 1);
        assert_eq!(
            run(Agent::PrintConfig(Client::Codex), &exe),
            0,
            "printing needs no brain"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_not_installed_report_keeps_the_schema() {
        let r = not_installed_report(NOT_INSTALLED);
        assert_eq!(r["schema"], 1);
        assert_eq!(r["ok"], false);
        let checks = r["checks"].as_object().unwrap();
        assert_eq!(
            checks
                .keys()
                .map(String::as_str)
                .collect::<std::collections::BTreeSet<_>>(),
            ["app", "brain", "model", "permissions", "safety", "screen", "speech"]
                .into_iter()
                .collect()
        );
        for c in checks.values() {
            let keys: std::collections::BTreeSet<_> = c.as_object().unwrap().keys().map(String::as_str).collect();
            assert_eq!(
                keys,
                ["detail", "fix", "ok", "required", "status"].into_iter().collect()
            );
        }
        assert_eq!(r["checks"]["brain"]["status"], "not_installed");
    }

    #[test]
    fn the_plain_report_says_what_to_fix() {
        let ready = json!({
            "version": "0.2.0", "ok": true, "fixes": [],
            "checks": {"brain": {"ok": true, "required": true, "detail": "The brain is running on 127.0.0.1:8765."}}
        });
        let text = render(&ready);
        assert!(text.starts_with("Heffy 0.2.0\n"), "{text}");
        assert!(text.contains("ok    Brain        The brain is running"), "{text}");
        assert!(text.ends_with("Heffy is ready.\n"), "{text}");
        let text = render(&not_installed_report("No brain here."));
        assert!(text.contains("FIX   Brain        No brain here."), "{text}");
        assert!(text.contains("note  Voice"), "{text}");
        assert!(text.contains("FIX   Screen       Unknown"), "{text}");
        assert!(
            text.contains("Heffy is not ready yet. To fix:\n  1. Install Heffy"),
            "{text}"
        );
    }
}
