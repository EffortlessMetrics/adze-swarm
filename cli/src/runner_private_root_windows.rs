//! Windows counterpart of the Unix owner and mode checks on the cache root.
//!
//! The root holds code that later runs execute, so no other account may be able
//! to change it or put something else in its place. An access list can say that
//! in more ways than nine mode bits, so anything not recognized is refused.

use std::io::{Error, Result};
use std::os::windows::ffi::OsStrExt as _;
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
use std::path::{Component, Path, Prefix};
use std::ptr;

use windows_sys::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, ERROR_SUCCESS, GENERIC_ALL, GetLastError, LocalFree,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
    GetNamedSecurityInfoW, SDDL_REVISION_1, SE_FILE_OBJECT,
};
use windows_sys::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, DACL_SECURITY_INFORMATION, GetAce, GetTokenInformation,
    INHERIT_ONLY_ACE, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES,
    TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateDirectoryW, DELETE, FILE_DELETE_CHILD, WRITE_DAC, WRITE_OWNER,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// Accounts that already control the machine, and the two placeholders for
/// whoever owns a file.
const TRUSTED_SIDS: [&str; 5] = [
    "S-1-5-18",                                                       // SYSTEM
    "S-1-5-32-544",                                                   // Administrators
    "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464", // TrustedInstaller
    "S-1-3-0",                                                        // CREATOR OWNER
    "S-1-3-4",                                                        // OWNER RIGHTS
];

/// Rights over a parent directory that allow replacing what is inside it.
/// Adding another entry is harmless: the default `C:\` lets every user do that.
const REPLACE_RIGHTS: u32 = DELETE | FILE_DELETE_CHILD | WRITE_DAC | WRITE_OWNER | GENERIC_ALL;

const ACCESS_ALLOWED: u8 = 0;
const ACCESS_DENIED: u8 = 1;
const ACCESS_ALLOWED_CALLBACK: u8 = 9;

/// Create `root` if it is missing, then require that only this user and the
/// machine's administrators can reach or replace it or anything inside.
pub(crate) fn prepare(root: &Path) -> Result<()> {
    let root = std::path::absolute(root)?;
    // The access list of a network share does not describe who controls it. A
    // drive letter can stand for a share or, after `subst`, for a directory.
    let drive = match root.ancestors().last() {
        Some(drive) if is_on_disk(drive) => drive.canonicalize()?,
        _ => return Err(refused(&root, "is not on a local drive")),
    };
    if !is_on_disk(&drive) {
        return Err(refused(&root, "is not on a local drive"));
    }
    let user = current_user_sid()?;
    if let Some(parent) = root.parent() {
        std::fs::create_dir_all(parent)?;
    }
    create_private(&root, &user)?;
    for (index, dir) in root.ancestors().chain(drive.ancestors()).enumerate() {
        // A junction counts as a link here.
        if !std::fs::symlink_metadata(dir)?.is_dir() {
            return Err(refused(dir, "is not a plain directory"));
        }
        check_access(dir, &user, index == 0)?;
    }
    check_contents(&root, &user)
}

fn is_on_disk(path: &Path) -> bool {
    matches!(
        path.components().next(),
        Some(Component::Prefix(prefix))
            if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
    )
}

/// A private root is not enough. Windows lets every account pass through a
/// directory it cannot open, and an entry can have an access list of its own.
fn check_contents(root: &Path, user: &str) -> Result<()> {
    for entry in walkdir::WalkDir::new(root).min_depth(1) {
        let checked = entry.map_err(Error::from).and_then(|entry| {
            // Following a link would lead to files this walk does not see.
            if entry.path_is_symlink() {
                return Err(refused(entry.path(), "is a link"));
            }
            check_access(entry.path(), user, true)
        });
        match checked {
            // Another run can remove its own files meanwhile.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            checked => checked?,
        }
    }
    Ok(())
}

fn refused(path: &Path, reason: &str) -> Error {
    Error::other(format!("{} {reason}", path.display()))
}

/// Memory that Windows allocated for us with `LocalAlloc`.
struct Local(*mut core::ffi::c_void);

impl Drop for Local {
    fn drop(&mut self) {
        // SAFETY: the pointer came from an API that documents LocalFree.
        unsafe { LocalFree(self.0) };
    }
}

fn wide(text: &std::ffi::OsStr) -> Result<Vec<u16>> {
    let mut text: Vec<u16> = text.encode_wide().collect();
    if text.contains(&0) {
        return Err(Error::other("the path contains a NUL character"));
    }
    text.push(0);
    Ok(text)
}

/// Create the directory without inheriting access from its parent. An existing
/// directory is left alone and checked like any other.
fn create_private(root: &Path, user: &str) -> Result<()> {
    let sddl = format!("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FA;;;{user})");
    let sddl = wide(sddl.as_ref())?;
    let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
    // SAFETY: `sddl` is NUL-terminated and `descriptor` receives an allocation.
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            ptr::null_mut(),
        )
    } == 0
    {
        return Err(Error::last_os_error());
    }
    let descriptor = Local(descriptor);
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: 0,
    };
    let path = wide(root.as_os_str())?;
    // SAFETY: the path is NUL-terminated and the descriptor outlives the call.
    if unsafe { CreateDirectoryW(path.as_ptr(), &attributes) } == 0 {
        // SAFETY: reads this thread's last error.
        let error = unsafe { GetLastError() };
        if error != ERROR_ALREADY_EXISTS {
            return Err(Error::from_raw_os_error(error as i32));
        }
    }
    Ok(())
}

fn current_user_sid() -> Result<String> {
    let mut token = ptr::null_mut();
    // SAFETY: the pseudo handle is always valid and `token` receives a handle.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(Error::last_os_error());
    }
    // SAFETY: the call above succeeded, so this handle is open and ours.
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    // TOKEN_USER is followed by a SID of at most 68 bytes. `u64` aligns it.
    let mut buffer = [0u64; 32];
    let mut used = 0;
    // SAFETY: the length passed is the size of the buffer.
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            buffer.as_mut_ptr().cast(),
            size_of_val(&buffer) as u32,
            &mut used,
        )
    } == 0
    {
        return Err(Error::last_os_error());
    }
    // SAFETY: a successful call wrote a TOKEN_USER at the aligned start, and its
    // SID pointer refers to the same buffer.
    unsafe { sid_text((*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid) }
}

/// # Safety
/// `sid` must point to a valid SID.
unsafe fn sid_text(sid: PSID) -> Result<String> {
    let mut text = ptr::null_mut();
    // SAFETY: the caller promises a valid SID.
    if unsafe { ConvertSidToStringSidW(sid, &mut text) } == 0 {
        return Err(Error::last_os_error());
    }
    let owned = Local(text.cast());
    let text: *const u16 = owned.0.cast();
    // SAFETY: the API returned a NUL-terminated string that `owned` keeps alive.
    let text = unsafe {
        let len = (0..).take_while(|&index| *text.add(index) != 0).count();
        std::slice::from_raw_parts(text, len)
    };
    String::from_utf16(text).map_err(Error::other)
}

/// `private` refuses any access by others. Without it they may read `dir` and
/// add to it, but not replace what it holds.
fn check_access(dir: &Path, user: &str, private: bool) -> Result<()> {
    let trusted = |sid: &str| sid == user || TRUSTED_SIDS.contains(&sid);
    let path = wide(dir.as_os_str())?;
    let mut owner: PSID = ptr::null_mut();
    let mut acl: *mut ACL = ptr::null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
    // SAFETY: the path is NUL-terminated, and `owner` and `acl` point into the
    // allocation returned through `descriptor`.
    let status = unsafe {
        GetNamedSecurityInfoW(
            path.as_ptr(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            ptr::null_mut(),
            &mut acl,
            ptr::null_mut(),
            &mut descriptor,
        )
    };
    if status != ERROR_SUCCESS {
        return Err(Error::from_raw_os_error(status as i32));
    }
    let _descriptor = Local(descriptor);
    // Without an access list, as on FAT, everyone has full access.
    if owner.is_null() || acl.is_null() {
        return Err(refused(dir, "has no owner or access list"));
    }
    // SAFETY: `owner` was checked and `_descriptor` is still alive.
    let owner = unsafe { sid_text(owner) }?;
    if !trusted(&owner) {
        return Err(refused(dir, &format!("belongs to {owner}")));
    }
    // SAFETY: `acl` was checked and `_descriptor` is still alive.
    let count = unsafe { (*acl).AceCount };
    for index in 0..u32::from(count) {
        let mut ace = ptr::null_mut();
        // SAFETY: `index` is below the entry count of this access list.
        if unsafe { GetAce(acl, index, &mut ace) } == 0 {
            return Err(Error::last_os_error());
        }
        // SAFETY: every entry starts with this header.
        let header = unsafe { *ace.cast::<ACE_HEADER>() };
        match header.AceType {
            ACCESS_DENIED => continue,
            // A callback entry only adds a condition after the same fields.
            ACCESS_ALLOWED | ACCESS_ALLOWED_CALLBACK => {}
            other => return Err(refused(dir, &format!("has access entry type {other}"))),
        }
        // An entry that only applies to children matters for the root, whose
        // children are the cached files.
        if !private && u32::from(header.AceFlags) & INHERIT_ONLY_ACE != 0 {
            continue;
        }
        let ace = ace.cast::<ACCESS_ALLOWED_ACE>();
        // SAFETY: both accepted types share this layout, and the SID starts at
        // `SidStart`.
        let (mask, sid) = unsafe {
            (
                (*ace).Mask,
                sid_text((&raw const (*ace).SidStart).cast_mut().cast())?,
            )
        };
        let harmful = if private { mask } else { mask & REPLACE_RIGHTS };
        if harmful != 0 && !trusted(&sid) {
            return Err(refused(dir, &format!("grants {sid} access {mask:#x}")));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::prepare;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::{Mutex, PoisonError};

    fn icacls(dir: &Path, args: &[&str]) {
        let output = Command::new("icacls").arg(dir).args(args).output().unwrap();
        assert!(output.status.success(), "{output:?}");
    }

    fn refusal(root: &Path) -> String {
        prepare(root).unwrap_err().to_string()
    }

    #[test]
    fn test_new_root_is_private_even_when_its_parent_shares_new_entries() {
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path().join("shared é");
        std::fs::create_dir(&parent).unwrap();
        // Everyone may read the parent and fully use what is created inside.
        icacls(&parent, &["/grant", "*S-1-1-0:(OI)(CI)(IO)F"]);
        let root = parent.join("cache");
        prepare(&root).unwrap();
        // The second run finds an existing directory.
        prepare(&root).unwrap();
        std::fs::write(root.join("file"), "usable").unwrap();

        let inherited = parent.join("inherited");
        std::fs::create_dir(&inherited).unwrap();
        assert!(refusal(&inherited).contains("grants S-1-1-0"));
    }

    #[test]
    fn test_root_that_others_can_read_or_replace_is_refused() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("parent").join("cache");
        prepare(&root).unwrap();
        icacls(&root, &["/grant", "*S-1-5-32-545:R"]);
        assert!(refusal(&root).contains("grants S-1-5-32-545"));
        icacls(&root, &["/remove:g", "*S-1-5-32-545"]);
        prepare(&root).unwrap();

        // Adding entries beside the root is harmless. Deleting them is not.
        let parent = root.parent().unwrap();
        icacls(parent, &["/grant", "*S-1-5-32-545:(RX,WD,AD)"]);
        prepare(&root).unwrap();
        icacls(parent, &["/grant", "*S-1-5-32-545:(DC)"]);
        assert!(refusal(&root).contains("grants S-1-5-32-545"));
    }

    #[test]
    fn test_links_files_and_network_paths_are_refused() {
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("target");
        std::fs::create_dir(&target).unwrap();
        let junction = temp.path().join("junction");
        let output = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .args([&junction, &target])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert!(refusal(&junction).contains("not a plain directory"));
        assert!(refusal(&junction.join("cache")).contains("not a plain directory"));

        let file = temp.path().join("file");
        std::fs::write(&file, "mine").unwrap();
        assert!(refusal(&file).contains("not a plain directory"));
        assert!(refusal(Path::new(r"\\localhost\share\cache")).contains("local drive"));
    }

    #[test]
    fn test_entry_with_its_own_access_list_or_a_link_is_refused() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("cache");
        prepare(&root).unwrap();
        let deps = root.join("target").join("deps");
        std::fs::create_dir_all(&deps).unwrap();
        let library = deps.join("library.rlib");
        std::fs::write(&library, "code").unwrap();
        prepare(&root).unwrap();
        for entry in [&deps, &library] {
            icacls(entry, &["/grant", "*S-1-5-32-545:M"]);
            assert!(refusal(&root).contains("grants S-1-5-32-545"));
            icacls(entry, &["/remove:g", "*S-1-5-32-545"]);
            prepare(&root).unwrap();
        }

        let output = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .args([&deps.join("junction"), temp.path()])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert!(refusal(&root).contains("is a link"));
    }

    /// Held while choosing and mapping a letter: tests run at the same time.
    static LETTERS: Mutex<()> = Mutex::new(());

    /// A drive letter that this test mapped. Dropping it removes the mapping,
    /// also when an assertion fails.
    struct Drive {
        letter: String,
        program: &'static str,
        remove: &'static [&'static str],
    }

    impl Drive {
        fn free_letter() -> String {
            let letter = ('G'..='Z')
                .rev()
                .map(|letter| format!("{letter}:"))
                .find(|letter| {
                    let query = Command::new("net").args(["use", letter]).output().unwrap();
                    // A disconnected network drive has a letter but no root.
                    !Path::new(&format!(r"{letter}\")).exists() && !query.status.success()
                });
            letter.expect("a free drive letter")
        }

        fn subst(dir: &Path) -> Self {
            let _choosing = LETTERS.lock().unwrap_or_else(PoisonError::into_inner);
            let letter = Self::free_letter();
            let output = Command::new("subst")
                .arg(&letter)
                .arg(dir)
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            Self {
                letter,
                program: "subst",
                remove: &["/D"],
            }
        }

        fn share(name: &str) -> Result<Self, String> {
            let _choosing = LETTERS.lock().unwrap_or_else(PoisonError::into_inner);
            let letter = Self::free_letter();
            let output = Command::new("net")
                .args(["use", &letter, name, "/persistent:no"])
                .output()
                .unwrap();
            if !output.status.success() {
                return Err(format!("{output:?}"));
            }
            Ok(Self {
                letter,
                program: "net",
                remove: &["/delete", "/y"],
            })
        }

        fn join(&self, name: &str) -> PathBuf {
            PathBuf::from(format!(r"{}\{name}", self.letter))
        }
    }

    impl Drop for Drive {
        fn drop(&mut self) {
            let mut command = Command::new(self.program);
            if self.program == "net" {
                command.arg("use");
            }
            let _ = command.arg(&self.letter).args(self.remove).output();
        }
    }

    #[test]
    fn test_substituted_drive_is_checked_by_its_directory() {
        let temp = tempfile::tempdir().unwrap();
        let shared = temp.path().join("shared");
        std::fs::create_dir(&shared).unwrap();
        let drive = Drive::subst(&shared);
        prepare(&drive.join("cache")).unwrap();
        icacls(&shared, &["/grant", "*S-1-5-32-545:(DC)"]);
        assert!(refusal(&drive.join("cache")).contains("grants S-1-5-32-545"));
    }

    #[test]
    fn test_network_drive_is_refused() {
        let drive = match Drive::share(r"\\localhost\C$") {
            Ok(drive) => drive,
            Err(error) => {
                // Only administrators can open this share. For them a failure
                // here is a broken test, not a reason to pass.
                let session = Command::new("net").arg("session").output().unwrap();
                assert!(!session.status.success(), "{error}");
                eprintln!("NOT TESTED: a network drive needs an administrator: {error}");
                return;
            }
        };
        let temp = tempfile::tempdir().unwrap();
        // The random name keeps this apart from anything already on the drive.
        let name = temp.path().file_name().unwrap().to_str().unwrap();
        let root = drive.join(&format!("adze-cache-{name}"));
        assert!(!root.exists());
        assert!(refusal(&root).contains("local drive"));
        assert!(!root.exists());
    }
}
