//! Windows: the command runs with less trust than the user has.
//!
//! Windows gives every program a level of trust ("integrity") and every
//! file and folder the level it asks of a program that wants to change it.
//! A program can look at what asks for more trust than it has, but cannot
//! change it, delete it or change its permissions. Everything asks for the
//! user's own level, "medium", unless it is marked otherwise.
//!
//! So the command is started below "medium", and Octet marks the folders it
//! may change (with everything in them, now and later) as asking for no
//! more than the command has. Two levels are used:
//! - a command that may change the project runs between "low" and
//!   "medium", and the project is marked with that level;
//! - a command that may only look runs at "low", the least a program can
//!   have and still start. The project stays closed to it; only the
//!   scratch folder, marked "low", is open.
//!
//! The mark stays on the folder (it is one entry in its permissions, which
//! `icacls <folder>` shows as a "Mandatory Label"). It only matters to
//! programs that run with less trust than the user, which ordinary
//! programs do not.
//!
//! What this does not do: tell one marked folder from another. A command
//! held to one project could change another folder that was marked the
//! same way (another project Octet's own agent has worked in).

use std::ffi::{c_void, OsStr, OsString};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, LocalFree, HANDLE};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, ConvertStringSidToSidW, GetNamedSecurityInfoW,
    SetNamedSecurityInfoW, SDDL_REVISION_1, SE_FILE_OBJECT,
};
use windows_sys::Win32::Security::{
    AclSizeInformation, CreateRestrictedToken, EqualSid, GetAce, GetAclInformation, GetLengthSid,
    GetSecurityDescriptorSacl, SetTokenInformation, TokenIntegrityLevel, ACL, ACL_SIZE_INFORMATION,
    DISABLE_MAX_PRIVILEGE, LABEL_SECURITY_INFORMATION, LUA_TOKEN, PSID, SID_AND_ATTRIBUTES,
    SYSTEM_MANDATORY_LABEL_ACE, TOKEN_ADJUST_DEFAULT, TOKEN_ADJUST_SESSIONID, TOKEN_ASSIGN_PRIMARY,
    TOKEN_DUPLICATE, TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
};
use windows_sys::Win32::System::Console::{
    GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
};
use windows_sys::Win32::System::Threading::{
    CreateProcessAsUserW, GetCurrentProcess, GetExitCodeProcess, OpenProcessToken, WaitForSingleObject,
    INFINITE, PROCESS_INFORMATION, STARTF_USESTDHANDLES, STARTUPINFOW,
};

use crate::Walls;

/// Marks, in a program's rights, the entry that says how far it is trusted.
const INTEGRITY: u32 = 0x20;
/// The trust of a command that may change the project: above "low"
/// (0x1000), below the user's "medium" (0x2000).
const TRUST_WRITING: u32 = 0x1800;
/// The trust of a command that may only look: "low". (A program with less
/// does not start: it cannot reach the screen it belongs to.)
const TRUST_LOOKING: u32 = 0x1000;
const LABEL_ACE: u8 = 0x11;
const OBJECT_INHERIT: u8 = 0x1;
const CONTAINER_INHERIT: u8 = 0x2;

fn last_error(what: &str) -> String {
    // SAFETY: reads this thread's last error number.
    format!("{what} (Windows error {})", unsafe { GetLastError() })
}

fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

/// A path as Windows' older functions take it: without the `\\?\` that a
/// resolved path starts with.
fn plain(path: &Path) -> OsString {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{share}").into(),
        None => text.strip_prefix(r"\\?\").unwrap_or(&text).to_string().into(),
    }
}

/// A level of trust, as the bytes Windows knows it by.
struct Trust(Vec<u8>);

impl Trust {
    fn new(level: u32) -> Result<Trust, String> {
        let mut sid: PSID = null_mut();
        // SAFETY: the text ends with a zero; the result is copied and freed.
        unsafe {
            if ConvertStringSidToSidW(wide(OsStr::new(&format!("S-1-16-{level}"))).as_ptr(), &mut sid) == 0 {
                return Err(last_error("a level of trust could not be named"));
            }
            let len = GetLengthSid(sid) as usize;
            let copy = std::slice::from_raw_parts(sid as *const u8, len).to_vec();
            LocalFree(sid);
            Ok(Trust(copy))
        }
    }

    fn as_ptr(&self) -> PSID {
        self.0.as_ptr() as PSID
    }
}

/// One argument, written so that the program gets it back unchanged (the
/// way Windows programs take their command line apart).
pub(crate) fn quoted(arg: &str, line: &mut String) {
    if !arg.is_empty() && !arg.chars().any(|c| c == ' ' || c == '\t' || c == '"') {
        line.push_str(arg);
        return;
    }
    line.push('"');
    let mut backslashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                // The backslashes in front of a quote count double, and the quote itself needs one.
                line.extend(std::iter::repeat_n('\\', backslashes + 1));
                backslashes = 0;
            }
            _ => backslashes = 0,
        }
        line.push(c);
    }
    // So do the ones in front of the closing quote.
    line.extend(std::iter::repeat_n('\\', backslashes));
    line.push('"');
}

fn command_line(command: &[OsString]) -> Vec<u16> {
    let mut line = String::new();
    for (at, arg) in command.iter().enumerate() {
        if at > 0 {
            line.push(' ');
        }
        quoted(&arg.to_string_lossy(), &mut line);
    }
    wide(OsStr::new(&line))
}

/// Whether a folder is already marked as asking for no more than `trust`,
/// with everything below it.
///
/// SAFETY: `label` must be null or point to a valid ACL.
unsafe fn marked(label: *const ACL, trust: &Trust, mask: u32) -> bool {
    if label.is_null() {
        return false;
    }
    let mut size: ACL_SIZE_INFORMATION = std::mem::zeroed();
    let asked = std::mem::size_of::<ACL_SIZE_INFORMATION>() as u32;
    if GetAclInformation(label, &mut size as *mut _ as *mut c_void, asked, AclSizeInformation) == 0 {
        return false;
    }
    for index in 0..size.AceCount {
        let mut entry: *mut c_void = null_mut();
        if GetAce(label, index, &mut entry) == 0 {
            continue;
        }
        let ace = entry as *const SYSTEM_MANDATORY_LABEL_ACE;
        let (kind, flags) = ((*ace).Header.AceType, (*ace).Header.AceFlags);
        let passed_on = flags & (OBJECT_INHERIT | CONTAINER_INHERIT) == OBJECT_INHERIT | CONTAINER_INHERIT;
        if kind == LABEL_ACE
            && passed_on
            && (*ace).Mask & mask == mask
            && EqualSid(&(*ace).SidStart as *const u32 as PSID, trust.as_ptr()) != 0
        {
            return true;
        }
    }
    false
}

/// Mark `folder`, and everything in it now and later, as asking for no
/// more than `level` of a program that changes it. Done once per folder:
/// the mark stays.
fn mark(folder: &Path, level: u32) -> Result<(), String> {
    mark_as(folder, level, NO_WRITE_UP)
}

/// "A program trusted less than this may not change it" ([`NO_WRITE_UP`]),
/// and also "… may not read it" ([`NO_READ_UP`]).
const NO_WRITE_UP: u32 = 0x1;
const NO_READ_UP: u32 = 0x2;
/// The user's own level of trust.
const TRUST_USER: u32 = 0x2000;

/// Mark `folder`, and everything in it now and later, as asking the user's
/// own trust of a program that reads it or changes it: a held command runs
/// with less, and can neither (`icacls` shows `(NW)(NR)` beside the
/// "Mandatory Label\Medium Mandatory Level" entry). Done once: the mark stays.
pub fn close_folder(folder: &Path) -> Result<(), String> {
    mark_as(folder, TRUST_USER, NO_WRITE_UP | NO_READ_UP)
}

fn mark_as(folder: &Path, level: u32, mask: u32) -> Result<(), String> {
    let path = wide(&plain(folder));
    let trust = Trust::new(level)?;
    let failed = |what: &str, code: u32| format!("{what} {} (Windows error {code})", folder.display());
    // SAFETY: every pointer is to something that lives through its call;
    // what Windows allocates is freed before returning.
    unsafe {
        let mut label: *mut ACL = null_mut();
        let mut descriptor: *mut c_void = null_mut();
        let code = GetNamedSecurityInfoW(
            path.as_ptr(),
            SE_FILE_OBJECT,
            LABEL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            null_mut(),
            &mut label,
            &mut descriptor,
        );
        if code != 0 {
            return Err(failed("the permissions could not be read of", code));
        }
        let done = marked(label, &trust, mask);
        LocalFree(descriptor);
        if done {
            return Ok(());
        }
        // "A program trusted less than this may not change it" (and, with
        // NR, "… nor read it"), passed on to the files and folders inside.
        let rights = if mask & NO_READ_UP != 0 { "NRNW" } else { "NW" };
        let text = wide(OsStr::new(&format!("S:(ML;OICI;{rights};;;S-1-16-{level})")));
        let mut descriptor: *mut c_void = null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            text.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        ) == 0
        {
            return Err(last_error("the mark for the folder could not be made"));
        }
        let (mut present, mut defaulted) = (0, 0);
        let mut label: *mut ACL = null_mut();
        if GetSecurityDescriptorSacl(descriptor, &mut present, &mut label, &mut defaulted) == 0
            || present == 0
        {
            LocalFree(descriptor);
            return Err(last_error("the mark for the folder could not be made"));
        }
        let code = SetNamedSecurityInfoW(
            path.as_ptr(),
            SE_FILE_OBJECT,
            LABEL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            null_mut(),
            label,
        );
        LocalFree(descriptor);
        if code != 0 {
            return Err(failed("commands could not be let into", code));
        }
    }
    Ok(())
}

struct Owned(HANDLE);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the handle is ours and is closed once.
        unsafe { CloseHandle(self.0) };
    }
}

/// Open the folders to the commands that may change them. The scratch
/// folder is open to both kinds of command.
pub fn open_folders(walls: &Walls) -> Result<(), String> {
    for folder in &walls.writable {
        mark(folder, TRUST_WRITING)?;
    }
    mark(&walls.scratch, TRUST_LOOKING)
}

pub fn start(walls: &Walls, command: &[OsString]) -> Result<i32, String> {
    open_folders(walls)?;
    let trust = Trust::new(if walls.writable.is_empty() { TRUST_LOOKING } else { TRUST_WRITING })?;

    // SAFETY: plain calls into Windows; every buffer outlives its call and
    // every handle is closed (by `Owned`, or by the process ending).
    unsafe {
        let mut token: HANDLE = null_mut();
        let rights = TOKEN_DUPLICATE
            | TOKEN_QUERY
            | TOKEN_ASSIGN_PRIMARY
            | TOKEN_ADJUST_DEFAULT
            | TOKEN_ADJUST_SESSIONID;
        if OpenProcessToken(GetCurrentProcess(), rights, &mut token) == 0 {
            return Err(last_error("the user's rights could not be opened"));
        }
        let token = Owned(token);
        // A copy of the user's rights without the special ones (and without
        // an administrator's, should Octet have been started as one).
        let mut lowered: HANDLE = null_mut();
        if CreateRestrictedToken(
            token.0,
            DISABLE_MAX_PRIVILEGE | LUA_TOKEN,
            0,
            null(),
            0,
            null(),
            0,
            null(),
            &mut lowered,
        ) == 0
        {
            return Err(last_error("the lesser rights could not be made"));
        }
        let lowered = Owned(lowered);
        let level = TOKEN_MANDATORY_LABEL {
            Label: SID_AND_ATTRIBUTES { Sid: trust.as_ptr(), Attributes: INTEGRITY },
        };
        if SetTokenInformation(
            lowered.0,
            TokenIntegrityLevel,
            &level as *const _ as *const c_void,
            std::mem::size_of::<TOKEN_MANDATORY_LABEL>() as u32 + GetLengthSid(trust.as_ptr()),
        ) == 0
        {
            return Err(last_error("the trust in the command could not be lowered"));
        }

        // Temporary files go to the scratch folder: the usual place for
        // them is not the command's to write in.
        let scratch = plain(&walls.scratch);
        std::env::set_var("TEMP", &scratch);
        std::env::set_var("TMP", &scratch);

        let mut startup: STARTUPINFOW = std::mem::zeroed();
        startup.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
        startup.dwFlags = STARTF_USESTDHANDLES;
        startup.hStdInput = GetStdHandle(STD_INPUT_HANDLE);
        startup.hStdOutput = GetStdHandle(STD_OUTPUT_HANDLE);
        startup.hStdError = GetStdHandle(STD_ERROR_HANDLE);
        let mut process: PROCESS_INFORMATION = std::mem::zeroed();
        let mut line = command_line(command);
        // The command gets this helper's input and output, its folder, its
        // environment and its (hidden) console. The creation flags must stay
        // 0: Octet starts `octet __confined` itself with `CREATE_NO_WINDOW`,
        // so the console inherited here is already hidden and nothing
        // flashes. Passing `CREATE_NO_WINDOW` here would make Windows set up
        // a new console for a lowered-rights process, which can fail with
        // 0xC0000142 (STATUS_DLL_INIT_FAILED) before the command runs.
        if CreateProcessAsUserW(
            lowered.0,
            null(),
            line.as_mut_ptr(),
            null(),
            null(),
            1,
            0,
            null(),
            null(),
            &startup,
            &mut process,
        ) == 0
        {
            return Err(format!(
                "{} {}",
                command[0].to_string_lossy(),
                last_error("could not be started with lesser rights")
            ));
        }
        CloseHandle(process.hThread);
        let child = Owned(process.hProcess);
        WaitForSingleObject(child.0, INFINITE);
        let mut code = 1u32;
        if GetExitCodeProcess(child.0, &mut code) == 0 {
            return Err(last_error("the command's exit code could not be read"));
        }
        Ok(code as i32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(args: &[&str]) -> String {
        let mut line = String::new();
        for (at, arg) in args.iter().enumerate() {
            if at > 0 {
                line.push(' ');
            }
            quoted(arg, &mut line);
        }
        line
    }

    #[test]
    fn arguments_are_written_so_that_they_come_back_unchanged() {
        assert_eq!(line(&["powershell.exe", "-Command", "echo hi"]), r#"powershell.exe -Command "echo hi""#);
        assert_eq!(line(&["a", ""]), r#"a """#);
        assert_eq!(line(&[r#"say "hi""#]), r#""say \"hi\"""#);
        // Backslashes only count in front of a quote.
        assert_eq!(line(&[r"C:\dir\", r"C:\my dir\"]), r#"C:\dir\ "C:\my dir\\""#);
        assert_eq!(line(&[r#"a\"b"#]), r#""a\\\"b""#);
    }

    #[test]
    fn a_resolved_path_is_written_the_plain_way() {
        assert_eq!(plain(Path::new(r"\\?\C:\Users\me\Project")), OsString::from(r"C:\Users\me\Project"));
        assert_eq!(plain(Path::new(r"\\?\UNC\server\share\x")), OsString::from(r"\\server\share\x"));
        assert_eq!(plain(Path::new(r"D:\work")), OsString::from(r"D:\work"));
    }
}
