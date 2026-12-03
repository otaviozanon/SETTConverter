// Self-update: replaces the exe in place with the latest GitHub release.

use anyhow::{Context, Result, bail};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use windows_sys::Win32::System::Console::GetConsoleWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::{IDYES, MB_ICONINFORMATION, MB_OK};

use crate::download;
use crate::lang::t;
use crate::win::{self, CREATE_NO_WINDOW};

const EXE_ASSET: &str = "SETTConverter.exe";

type Version = (u32, u32, u32);

/// `update` installs the newer release; `update --check` only reports it.
pub fn run(check_only: bool) -> Result<String> {
    let current = env!("CARGO_PKG_VERSION");
    let repo = env!("CARGO_PKG_REPOSITORY");
    let api = repo.replace("https://github.com/", "https://api.github.com/repos/");
    let json = download::fetch_text(&format!("{api}/releases/latest"))?;
    let tag = tag_name(&json).context(t(
        "resposta do GitHub sem tag_name",
        "GitHub response without tag_name",
    ))?;
    let latest = parse_version(&tag).with_context(|| format!("tag: {tag}"))?;
    if latest <= parse_version(current).context("CARGO_PKG_VERSION")? {
        return tell(&format!(
            "{} {current}",
            t(
                "Você já está na última versão:",
                "You already have the latest version:"
            )
        ));
    }
    let version = tag.trim_start_matches(['v', 'V']);
    if check_only {
        return tell(&format!(
            "{} {version} ({} {current})",
            t("Nova versão disponível:", "New version available:"),
            t("atual", "current")
        ));
    }
    if !has_console() {
        let question = format!(
            "SETTConverter {version} {}\n\n{}",
            t("disponível.", "available."),
            t("Atualizar agora?", "Update now?")
        );
        if win::confirm(&question) != IDYES {
            return Ok(String::new());
        }
    }
    install(repo, &tag)?;
    tell(&format!(
        "{} {version}",
        t("SETTConverter atualizado para", "SETTConverter updated to")
    ))
}

/// Deletes the copy left by the last update; still locked while an old instance runs.
pub fn cleanup() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(sibling(&exe, "old"));
    }
}

fn install(repo: &str, tag: &str) -> Result<()> {
    let exe = std::path::absolute(std::env::current_exe()?)?;
    check_location(&exe)?;
    let _guard = crate::tools::lock(
        &crate::tools::dir().with_file_name("update.lock"),
        t(
            "outra atualização em andamento",
            "another update is running",
        ),
    )?;
    let base = format!("{repo}/releases/download/{tag}");
    let sums = download::fetch_text(&format!("{base}/SHA256SUMS"))?;
    let expected = sums_entry(&sums, EXE_ASSET).context(t(
        "SHA256SUMS sem SETTConverter.exe",
        "SHA256SUMS without SETTConverter.exe",
    ))?;
    // A parallel update already replaced the file.
    if download::sha256_file(&exe)? == expected {
        return Ok(());
    }
    let new = sibling(&exe, "new");
    let old = sibling(&exe, "old");
    let _ = std::fs::remove_file(&new);
    let result = download::download(&format!("{base}/{EXE_ASSET}"), &new)
        .and_then(|()| {
            if download::sha256_file(&new)? != expected {
                bail!(
                    "{} {EXE_ASSET}",
                    t("SHA-256 não confere para", "SHA-256 mismatch for")
                );
            }
            Ok(())
        })
        .and_then(|()| smoke(&new))
        .and_then(|()| swap(&exe, &new, &old));
    if result.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    result?;
    // Same path, new entries: let the new exe write its own menu.
    if crate::menu::is_installed() {
        let _ = std::process::Command::new(&exe)
            .args(["menu", "install"])
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
    Ok(())
}

fn check_location(exe: &Path) -> Result<()> {
    if is_winget(exe) {
        bail!(
            "{}",
            t(
                "instalado pelo winget: use `winget upgrade OtavioZanon.SETTConverter`",
                "installed by winget: use `winget upgrade OtavioZanon.SETTConverter`"
            )
        );
    }
    let probe = sibling(exe, &format!("write-{}", std::process::id()));
    if std::fs::File::create(&probe).is_err() {
        bail!(
            "{} {}",
            t("sem permissão de escrita em", "no write permission in"),
            exe.parent().unwrap_or(exe).display()
        );
    }
    let _ = std::fs::remove_file(&probe);
    Ok(())
}

fn is_winget(exe: &Path) -> bool {
    exe.to_string_lossy()
        .to_lowercase()
        .contains("\\microsoft\\winget\\packages\\")
}

/// The downloaded exe must start and exit cleanly before it replaces this one.
fn smoke(exe: &Path) -> Result<()> {
    let status = std::process::Command::new(exe)
        .arg("version")
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .context(t("executar a nova versão", "running the new version"))?;
    if !status.success() {
        bail!(
            "{}",
            t("a nova versão não executou", "the new version did not run")
        );
    }
    Ok(())
}

/// Windows renames a running exe but does not delete it: move it aside first.
fn swap(exe: &Path, new: &Path, old: &Path) -> Result<()> {
    if old.exists() {
        std::fs::remove_file(old).context(t(
            "remover a cópia antiga; feche outras janelas do SETTConverter",
            "removing the old copy; close other SETTConverter windows",
        ))?;
    }
    std::fs::rename(exe, old)?;
    if let Err(error) = std::fs::rename(new, exe) {
        let _ = std::fs::rename(old, exe);
        return Err(error.into());
    }
    Ok(())
}

fn sibling(exe: &Path, suffix: &str) -> PathBuf {
    let name = exe.file_name().unwrap_or_default().to_string_lossy();
    exe.with_file_name(format!("{name}.{suffix}"))
}

fn has_console() -> bool {
    unsafe { !GetConsoleWindow().is_null() }
}

/// Console: printed by main. Explorer: shown here, nothing left to print.
fn tell(text: &str) -> Result<String> {
    if has_console() {
        return Ok(text.to_string());
    }
    win::message_box("SETTConverter", text, MB_OK | MB_ICONINFORMATION);
    Ok(String::new())
}

/// `v1.4.0`, `1.4.0` or `1.4.0-beta` -> (1, 4, 0).
fn parse_version(text: &str) -> Option<Version> {
    let core = text.trim().trim_start_matches(['v', 'V']);
    let core = core.split(['-', '+']).next()?;
    let mut parts = core.split('.').map(|part| part.parse::<u32>().ok());
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

fn tag_name(json: &str) -> Option<String> {
    let after = &json[json.find("\"tag_name\"")? + "\"tag_name\"".len()..];
    let after = after.trim_start().strip_prefix(':')?.trim_start();
    let value = after.strip_prefix('"')?;
    Some(value[..value.find('"')?].to_string())
}

/// `<hash>  <file>` lines, as written by release.yml.
fn sums_entry(text: &str, name: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let mut fields = line.split_whitespace();
        let hash = fields.next()?;
        let file = fields.next()?.trim_start_matches('*');
        file.eq_ignore_ascii_case(name).then(|| hash.to_lowercase())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_numerically() {
        assert_eq!(parse_version("v1.3.0"), Some((1, 3, 0)));
        assert_eq!(parse_version("1.4.0-beta"), Some((1, 4, 0)));
        assert!(parse_version("1.3.0") < parse_version("1.10.0"));
        assert_eq!(parse_version("1.3"), None);
        assert_eq!(parse_version("1.3.0.1"), None);
        assert_eq!(parse_version("latest"), None);
    }

    #[test]
    fn reads_tag_and_checksums() {
        let json = r#"{"url":"x","tag_name": "v1.4.0","name":"1.4.0"}"#;
        assert_eq!(tag_name(json).as_deref(), Some("v1.4.0"));
        assert_eq!(tag_name("{}"), None);
        let sums = "AAA  SETTConverter.exe\nbbb  tools-win64.zip\n";
        assert_eq!(sums_entry(sums, EXE_ASSET).as_deref(), Some("aaa"));
        assert_eq!(sums_entry(sums, "missing.exe"), None);
    }

    #[test]
    fn winget_location_is_detected() {
        assert!(is_winget(Path::new(
            r"C:\Users\a\AppData\Local\Microsoft\WinGet\Packages\OtavioZanon.SETTConverter\SETTConverter.exe"
        )));
        assert!(!is_winget(Path::new(r"C:\Tools\SETTConverter.exe")));
    }

    #[test]
    fn swap_replaces_and_rolls_back() {
        let dir = std::env::temp_dir().join(format!("settconv-update-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("SETTConverter.exe");
        let new = sibling(&exe, "new");
        let old = sibling(&exe, "old");

        std::fs::write(&exe, b"v1").unwrap();
        std::fs::write(&new, b"v2").unwrap();
        swap(&exe, &new, &old).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"v2");
        assert_eq!(std::fs::read(&old).unwrap(), b"v1");
        assert!(!new.exists());

        // Missing download: the current exe must come back.
        assert!(swap(&exe, &new, &old).is_err());
        assert_eq!(std::fs::read(&exe).unwrap(), b"v2");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
