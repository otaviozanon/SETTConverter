// FFmpeg and 7-Zip: locate an existing copy or download the bundle once.
mod locate;

pub use locate::{dir, ffmpeg, seven_zip};

use anyhow::{Context, Result, bail};
use std::fs::File;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};

use crate::lang::t;
use crate::win::{CREATE_NO_WINDOW, message_box, wide};

const FILES: &[&str] = &["ffmpeg.exe", "7z.exe", "7z.dll"];
const VERSION_FILE: &str = "version.txt";

/// Downloads the tool bundle once per app version. Safe to call from every conversion.
pub fn ensure() -> Result<PathBuf> {
    let dir = dir();
    if complete(&dir) {
        return Ok(dir);
    }
    // One instance downloads; the others wait and then reuse the result.
    let _guard = lock(
        &dir.join(".lock"),
        t(
            "outra conversão está baixando as ferramentas; tente de novo em instantes",
            "another conversion is downloading the tools; try again in a moment",
        ),
    )?;
    if complete(&dir) {
        return Ok(dir);
    }
    notice();
    let zip_path = std::env::temp_dir().join(format!("settconv-tools-{}.zip", std::process::id()));
    let result = crate::download::bundle(&zip_path).and_then(|()| install(&zip_path, &dir));
    let _ = std::fs::remove_file(&zip_path);
    let replaced = result?;
    if !FILES.iter().all(|name| dir.join(name).is_file()) {
        bail!(
            "{}",
            t(
                "download das ferramentas incompleto",
                "tools download incomplete"
            )
        );
    }
    verify(&dir)?;
    // A file in use keeps the old copy: stamp the version only when all were replaced.
    if replaced {
        std::fs::write(dir.join(VERSION_FILE), env!("CARGO_PKG_VERSION"))?;
    }
    Ok(dir)
}

/// The cached bundle exists and matches this exe version.
pub(crate) fn up_to_date() -> bool {
    complete(&dir())
}

/// Exclusive lock file: CreateFileW with no sharing, retried for up to 10 minutes.
pub(crate) fn lock(file: &Path, busy: &str) -> Result<File> {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::{GENERIC_WRITE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, OPEN_ALWAYS,
    };

    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let path = wide(&file.to_string_lossy());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(600);
    loop {
        let handle = unsafe {
            CreateFileW(
                path.as_ptr(),
                GENERIC_WRITE,
                0,
                std::ptr::null(),
                OPEN_ALWAYS,
                FILE_ATTRIBUTE_NORMAL,
                std::ptr::null_mut(),
            )
        };
        if handle != INVALID_HANDLE_VALUE {
            return Ok(unsafe { File::from_raw_handle(handle as _) });
        }
        if std::time::Instant::now() > deadline {
            bail!("{busy}");
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

fn complete(dir: &Path) -> bool {
    FILES.iter().all(|name| dir.join(name).is_file())
        && std::fs::read_to_string(dir.join(VERSION_FILE))
            .is_ok_and(|version| version.trim() == env!("CARGO_PKG_VERSION"))
}

/// Returns false when some file could not be replaced (in use) and the old copy stayed.
fn install(zip_path: &Path, dir: &Path) -> Result<bool> {
    let mut archive = zip::ZipArchive::new(File::open(zip_path)?)
        .context("abrir o pacote de ferramentas baixado")?;
    std::fs::create_dir_all(dir)?;
    let mut replaced = true;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        let Ok(entry_name) = entry.name() else {
            continue;
        };
        let Some(name) = FILES.iter().find(|name| entry_name == **name) else {
            continue;
        };
        let temp = dir.join(format!("{name}.part"));
        let mut file = File::create(&temp)?;
        std::io::copy(&mut entry, &mut file)?;
        drop(file);
        if let Err(error) = std::fs::rename(&temp, dir.join(name)) {
            // Another instance may be replacing the same file right now.
            if dir.join(name).is_file() {
                let _ = std::fs::remove_file(&temp);
                replaced = false;
            } else {
                return Err(error.into());
            }
        }
    }
    Ok(replaced)
}

fn verify(dir: &Path) -> Result<()> {
    let mut attempts = 0;
    loop {
        let output = std::process::Command::new(dir.join("ffmpeg.exe"))
            .arg("-version")
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        match output {
            Ok(output) if output.status.success() => return Ok(()),
            // A parallel instance may be swapping the file: retry once.
            Err(_) if attempts == 0 => {
                attempts += 1;
                std::thread::sleep(std::time::Duration::from_millis(400));
            }
            Ok(_) => bail!(
                "{}",
                t(
                    "o ffmpeg baixado não executou",
                    "the downloaded ffmpeg did not run"
                )
            ),
            Err(error) => {
                return Err(error).context(t(
                    "executar o ffmpeg baixado",
                    "running the downloaded ffmpeg",
                ));
            }
        }
    }
}

/// Explorer runs the exe without a console: warn before a silent 40 MB download.
fn notice() {
    use windows_sys::Win32::System::Console::GetConsoleWindow;
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONINFORMATION, MB_OK};
    if unsafe { !GetConsoleWindow().is_null() } {
        return;
    }
    message_box(
        "SETTConverter",
        t(
            "Baixando FFmpeg e 7-Zip (cerca de 40 MB) uma única vez.\n\n\
             Pode levar alguns minutos.",
            "Downloading FFmpeg and 7-Zip (about 40 MB) once.\n\n\
             This can take a few minutes.",
        ),
        MB_OK | MB_ICONINFORMATION,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn install_keeps_only_known_root_files() {
        let root = std::env::temp_dir().join(format!("settconv-tools-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let archive = root.join("tools.zip");
        let mut writer = zip::ZipWriter::new(File::create(&archive).unwrap());
        for name in [
            "ffmpeg.exe",
            "7z.exe",
            "7z.dll",
            "../evil.txt",
            "sub/7z.exe",
        ] {
            writer
                .start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(b"x").unwrap();
        }
        writer.finish().unwrap();

        let target = root.join("tools");
        install(&archive, &target).unwrap();
        let mut names: Vec<String> = std::fs::read_dir(&target)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        names.sort();
        assert_eq!(names, ["7z.dll", "7z.exe", "ffmpeg.exe"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn bundle_is_complete_only_for_this_version() {
        let dir = std::env::temp_dir().join(format!("settconv-version-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for name in FILES {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        assert!(!complete(&dir));
        std::fs::write(dir.join(VERSION_FILE), "0.0.1").unwrap();
        assert!(!complete(&dir));
        std::fs::write(dir.join(VERSION_FILE), env!("CARGO_PKG_VERSION")).unwrap();
        assert!(complete(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
