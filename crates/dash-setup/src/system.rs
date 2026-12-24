//! What setup asks of Windows: shortcuts, the entry under "Installed apps", and programs that run.
use anyhow::Result;
use std::path::{Path, PathBuf};

pub struct Shortcut<'a> {
    pub file: PathBuf,
    pub program: &'a Path,
    pub args: &'a str,
    pub about: &'a str,
    pub icon: &'a Path,
    /// Its console starts as a button on the taskbar.
    pub minimized: bool,
}

pub struct Entry<'a> {
    pub dir: &'a Path,
    pub version: &'a str,
}

#[cfg(windows)]
pub use on_windows::*;

#[cfg(windows)]
mod on_windows {
    use super::*;
    use crate::{ICON, SETUP};
    use anyhow::{Context, ensure};
    use windows::{
        Win32::{
            Foundation::{CloseHandle, ERROR_FILE_NOT_FOUND, HANDLE},
            System::{
                Com::{
                    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance,
                    CoInitializeEx, CoTaskMemFree, IPersistFile,
                },
                Registry::{
                    HKEY_CURRENT_USER, REG_DWORD, REG_SZ, RRF_RT_REG_SZ, RegDeleteTreeW,
                    RegGetValueW, RegSetKeyValueW,
                },
                Threading::{
                    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
                    PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, QueryFullProcessImageNameW,
                    TerminateProcess, WaitForSingleObject,
                },
            },
            UI::{
                Shell::{
                    FOLDERID_Desktop, FOLDERID_Downloads, FOLDERID_Programs, IShellLinkW,
                    KF_FLAG_DEFAULT, SHGetKnownFolderPath, ShellExecuteW, ShellLink,
                },
                WindowsAndMessaging::{SW_SHOWMINNOACTIVE, SW_SHOWNORMAL},
            },
        },
        core::{GUID, HSTRING, Interface, PWSTR, w},
    };

    const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\LlamaDashboard";

    fn folder(id: &GUID) -> Result<PathBuf> {
        // SAFETY: the text is copied before it is given back, and freed once.
        unsafe {
            let text = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None)?;
            let path = text.to_string();
            CoTaskMemFree(Some(text.0 as *const _));
            Ok(path?.into())
        }
    }

    pub fn start_menu() -> Result<PathBuf> {
        Ok(folder(&FOLDERID_Programs)?.join("Llama Dashboard"))
    }

    pub fn desktop() -> Result<PathBuf> {
        folder(&FOLDERID_Desktop)
    }

    pub fn downloads() -> Result<PathBuf> {
        folder(&FOLDERID_Downloads)
    }

    pub fn shortcut(s: &Shortcut) -> Result<()> {
        if let Some(dir) = s.file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let show = if s.minimized {
            SW_SHOWMINNOACTIVE
        } else {
            SW_SHOWNORMAL
        };
        // SAFETY: plain COM calls; every string lives through its call.
        unsafe {
            // Already done is fine.
            _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(&HSTRING::from(s.program))?;
            link.SetArguments(&HSTRING::from(s.args))?;
            link.SetDescription(&HSTRING::from(s.about))?;
            link.SetIconLocation(&HSTRING::from(s.icon), 0)?;
            if let Some(dir) = s.program.parent() {
                link.SetWorkingDirectory(&HSTRING::from(dir))?;
            }
            link.SetShowCmd(show)?;
            let file: IPersistFile = link.cast()?;
            file.Save(&HSTRING::from(s.file.as_path()), true)
                .with_context(|| s.file.display().to_string())
        }
    }

    pub fn register(e: &Entry) -> Result<()> {
        let setup = e.dir.join(SETUP);
        let text = [
            ("DisplayName", "Llama Dashboard".to_string()),
            ("DisplayVersion", e.version.to_string()),
            ("Publisher", "Llama Dashboard".to_string()),
            ("DisplayIcon", e.dir.join(ICON).display().to_string()),
            ("InstallLocation", e.dir.display().to_string()),
            (
                "UninstallString",
                format!("\"{}\" uninstall --pause", setup.display()),
            ),
        ];
        for (name, value) in text {
            let value = HSTRING::from(value);
            // With the 0 at its end.
            let bytes = (value.len() as u32 + 1) * 2;
            set(name, REG_SZ.0, value.as_ptr().cast(), bytes)?;
        }
        for name in ["NoModify", "NoRepair"] {
            set(name, REG_DWORD.0, (&raw const ONE).cast(), 4)?;
        }
        Ok(())
    }

    static ONE: u32 = 1;

    fn set(name: &str, kind: u32, data: *const std::ffi::c_void, bytes: u32) -> Result<()> {
        let (key, name) = (HSTRING::from(KEY), HSTRING::from(name));
        // SAFETY: `data` points to `bytes` bytes that live through the call.
        let done =
            unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &key, &name, kind, Some(data), bytes) };
        done.ok().context("the list of installed apps")
    }

    pub fn registered() -> Option<PathBuf> {
        let mut text = [0u16; 2048];
        let mut bytes = size_of_val(&text) as u32;
        // SAFETY: the buffer is `bytes` long.
        let done = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                &HSTRING::from(KEY),
                w!("InstallLocation"),
                RRF_RT_REG_SZ,
                None,
                Some(text.as_mut_ptr().cast()),
                Some(&mut bytes),
            )
        };
        done.ok().ok()?;
        let end = text.iter().position(|c| *c == 0)?;
        Some(String::from_utf16(&text[..end]).ok()?.into())
    }

    pub fn unregister() -> Result<()> {
        // SAFETY: a plain system call.
        let done = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(KEY)) };
        if done != ERROR_FILE_NOT_FOUND {
            done.ok().context("the list of installed apps")?;
        }
        Ok(())
    }

    struct Process(HANDLE);

    impl Drop for Process {
        fn drop(&mut self) {
            // SAFETY: ours, and closed once.
            _ = unsafe { CloseHandle(self.0) };
        }
    }

    impl Process {
        fn path(&self) -> Option<PathBuf> {
            let mut text = [0u16; 2048];
            let mut size = text.len() as u32;
            // SAFETY: the buffer is `size` long.
            unsafe {
                let to = PWSTR(text.as_mut_ptr());
                QueryFullProcessImageNameW(self.0, PROCESS_NAME_WIN32, to, &mut size).ok()?;
            }
            Some(String::from_utf16_lossy(&text[..size as usize]).into())
        }
    }

    /// Ends the dashboards that run from this very file. The models are programs of their own and go on.
    pub fn end(program: &Path) -> Result<bool> {
        let mut any = false;
        for process in running(program)? {
            any = true;
            // SAFETY: the handle has both rights.
            let ended = unsafe {
                TerminateProcess(process.0, 0)?;
                WaitForSingleObject(process.0, 10_000)
            };
            ensure!(ended.0 == 0, "the dashboard did not close within 10 s");
        }
        Ok(any)
    }

    pub fn is_running(program: &Path) -> Result<bool> {
        Ok(!running(program)?.is_empty())
    }

    fn running(program: &Path) -> Result<Vec<Process>> {
        let name = program.file_name().unwrap_or_default().to_string_lossy();
        let all = dash_platform::native().processes();
        let all = all.context("Windows does not say which programs run")?;
        let access = PROCESS_TERMINATE | PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION;
        Ok(all
            .values()
            .filter(|p| p.name.eq_ignore_ascii_case(&name))
            // SAFETY: a plain system call.
            .filter_map(|p| unsafe { OpenProcess(access, false, p.pid) }.ok())
            .map(Process)
            .filter(|p| p.path().is_some_and(|x| crate::same_folder(&x, program)))
            .collect())
    }

    /// Opens a file as a double-click does.
    pub fn open(what: &str) -> bool {
        let what = HSTRING::from(what);
        // SAFETY: the string lives through the call.
        let done = unsafe { ShellExecuteW(None, w!("open"), &what, None, None, SW_SHOWNORMAL) };
        done.0 as usize > 32
    }

    /// Deletes a file soon after this program has ended.
    pub fn delete_later(file: &Path) -> Result<()> {
        use std::os::windows::process::CommandExt;
        const NO_WINDOW: u32 = 0x0800_0000;
        // The path comes in a variable, so that no character in it means anything to cmd.
        let line = r#"/d /c "ping -n 3 127.0.0.1 >nul & del "%DASH_SETUP%"""#;
        let mut cmd = std::process::Command::new("cmd.exe");
        cmd.env("DASH_SETUP", file);
        cmd.raw_arg(line).creation_flags(NO_WINDOW);
        // Not from inside the folder that may have to go.
        cmd.current_dir(std::env::temp_dir()).spawn()?;
        Ok(())
    }
}

/// So that the rest can be built and tested elsewhere.
#[cfg(not(windows))]
mod elsewhere {
    use super::*;
    use anyhow::bail;

    pub fn start_menu() -> Result<PathBuf> {
        bail!("setup is for Windows")
    }
    pub fn desktop() -> Result<PathBuf> {
        start_menu()
    }
    pub fn downloads() -> Result<PathBuf> {
        start_menu()
    }
    pub fn shortcut(_: &Shortcut) -> Result<()> {
        start_menu().map(drop)
    }
    pub fn register(_: &Entry) -> Result<()> {
        start_menu().map(drop)
    }
    pub fn registered() -> Option<PathBuf> {
        None
    }
    pub fn unregister() -> Result<()> {
        start_menu().map(drop)
    }
    pub fn end(_: &Path) -> Result<bool> {
        Ok(false)
    }
    pub fn is_running(_: &Path) -> Result<bool> {
        Ok(false)
    }
    pub fn open(_: &str) -> bool {
        false
    }
    pub fn delete_later(_: &Path) -> Result<()> {
        Ok(())
    }
}
#[cfg(not(windows))]
pub use elsewhere::*;
