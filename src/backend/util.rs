//! Small helper for the shell-out backends.

use std::process::Command;

use anyhow::{Result, bail};

/// Hand a URL (or a `x-apple.systempreferences:` deep link) to the desktop.
/// Spawned, never waited on: the UI must not block on a GUI app launching.
pub fn open_url(url: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    let program = "open";
    #[cfg(not(target_os = "macos"))]
    let program = "xdg-open";

    Command::new(program)
        .arg(url)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| anyhow::anyhow!("could not run `{program}`: {e}"))?;
    Ok(())
}

/// Run a command and return its stdout, turning a non-zero exit into an error
/// that carries stderr (which is what the user actually needs to see in a
/// toast).
pub fn run(program: &str, args: &[&str]) -> Result<String> {
    let output = Command::new(program)
        .args(args)
        .output()
        .map_err(|e| anyhow::anyhow!("failed to run `{program}`: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let detail = if stderr.is_empty() { stdout } else { stderr };
        bail!(
            "{program} {}: {}",
            args.first().copied().unwrap_or_default(),
            if detail.is_empty() {
                "command failed".into()
            } else {
                detail
            }
        );
    }

    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}
