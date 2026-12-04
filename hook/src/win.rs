// Portions derived from Coucou (MIT, © 2026 Louis Raillé); see THIRD_PARTY.md.

//! The little bit of Win32 the relay needs: who we are, and who is on the other
//! end of the pipe.
//!
//! Named pipes live in a machine-wide namespace, so `\\.\pipe\nimbus-<name>` can
//! be created by *any* account that gets there first. Two defences, both cheap:
//! the pipe name carries our SID, and once connected we check the server process
//! really belongs to us before sending anything.

use std::os::windows::io::AsRawHandle;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, ERROR_PIPE_BUSY, HANDLE, LocalFree};
use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};

use crate::CONNECT_TIMEOUT;

/// `\\.\pipe\nimbus-<sid>`. The SID keeps two accounts on the same machine from
/// ever meeting on the same pipe; the name falls back to the user name only if
/// the SID cannot be read at all, which should not happen.
fn pipe_path() -> String {
    let key = current_user_sid().unwrap_or_else(|| std::env::var("USERNAME").unwrap_or_else(|_| "user".into()));
    format!(r"\\.\pipe\nimbus-{key}")
}

/// Opens the pipe. Retries only while the server is busy: any other error means
/// there is nothing to talk to, and waiting would only delay the agent.
pub fn connect() -> Option<std::fs::File> {
    let path = pipe_path();
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    loop {
        match std::fs::OpenOptions::new().read(true).write(true).open(&path) {
            // Somebody else's server on our pipe name gets nothing from us.
            Ok(file) => return pipe_server_is_same_user(file.as_raw_handle()).then_some(file),
            Err(err) => {
                // ERROR_PIPE_BUSY: every instance is serving someone else right
                // now. The one error worth retrying: a slot will free up.
                if err.raw_os_error() != Some(ERROR_PIPE_BUSY as i32) || Instant::now() >= deadline {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(15));
            }
        }
    }
}

/// The SID of the account this process runs as, as `S-1-5-21-…`.
fn current_user_sid() -> Option<String> {
    unsafe { token_sid(GetCurrentProcess()) }
}

/// True when the process serving `handle` runs as the same user we do.
///
/// A failure to answer is treated as "not ours": refusing to talk to a pipe we
/// cannot vouch for costs one hook event, while trusting it could hand another
/// account on this machine the contents of every tool call.
fn pipe_server_is_same_user(handle: HANDLE) -> bool {
    let Some(mine) = current_user_sid() else { return false };
    unsafe {
        let mut pid = 0u32;
        if GetNamedPipeServerProcessId(handle, &mut pid) == 0 || pid == 0 {
            return false;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return false;
        }
        let theirs = token_sid(process);
        CloseHandle(process);
        theirs.as_deref() == Some(mine.as_str())
    }
}

/// The user SID behind a process handle. `process` is borrowed, never closed.
unsafe fn token_sid(process: HANDLE) -> Option<String> {
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
            return None;
        }

        // First call sizes the buffer, second fills it. u64s keep the
        // TOKEN_USER at the buffer's start aligned.
        let mut needed = 0u32;
        GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut needed);
        if needed == 0 {
            CloseHandle(token);
            return None;
        }
        let mut buf = vec![0u64; (needed as usize).div_ceil(8)];
        let ok = GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), needed, &mut needed) != 0;
        CloseHandle(token);
        if !ok {
            return None;
        }

        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut text = std::ptr::null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut text) == 0 {
            return None;
        }
        let len = (0..).take_while(|&i| *text.add(i) != 0).count();
        let sid = String::from_utf16(std::slice::from_raw_parts(text, len)).ok();
        LocalFree(text.cast());
        sid
    }
}

/// Programs that only start the relay on the agent's behalf: the shell a hook
/// command runs in (Claude Code may use Git Bash, Codex `cmd /C`).
const SHELLS: &[&str] = &["cmd.exe", "bash.exe", "sh.exe", "powershell.exe", "pwsh.exe", "conhost.exe"];

/// The agent that ran this hook: the first process above the relay that is not
/// a shell. None when the process list cannot be read.
pub fn agent_pid() -> Option<u32> {
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return None;
    }
    let mut processes = Vec::new();
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    let mut more = unsafe { Process32FirstW(snapshot, &mut entry) } != 0;
    while more {
        let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
        processes.push((entry.th32ProcessID, entry.th32ParentProcessID, String::from_utf16_lossy(&entry.szExeFile[..len])));
        more = unsafe { Process32NextW(snapshot, &mut entry) } != 0;
    }
    unsafe { CloseHandle(snapshot) };
    agent_among(&processes, std::process::id())
}

/// `agent_pid` on a process list of (pid, parent, exe name), from `me` up.
pub fn agent_among(processes: &[(u32, u32, String)], me: u32) -> Option<u32> {
    let parent_of = |pid: u32| processes.iter().find(|p| p.0 == pid);
    let mut at = parent_of(me)?.1;
    // A parent's pid can be reused after it exited: a few steps at most.
    for _ in 0..8 {
        let (pid, parent, name) = parent_of(at)?;
        if !SHELLS.iter().any(|s| name.eq_ignore_ascii_case(s)) {
            return Some(*pid);
        }
        at = *parent;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_agent_is_the_first_process_above_the_shells() {
        let list = |rows: &[(u32, u32, &str)]| rows.iter().map(|(a, b, c)| (*a, *b, c.to_string())).collect::<Vec<_>>();
        let tree = list(&[(1, 0, "Claude.exe"), (2, 1, "claude.exe"), (3, 2, "bash.exe"), (4, 3, "nimbus-hook.exe")]);
        assert_eq!(agent_among(&tree, 4), Some(2));
        let direct = list(&[(2, 1, "codex.exe"), (4, 2, "nimbus-hook.exe")]);
        assert_eq!(agent_among(&direct, 4), Some(2));
        let orphan = list(&[(4, 9, "nimbus-hook.exe")]);
        assert_eq!(agent_among(&orphan, 4), None);
    }
}
