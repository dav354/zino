//! Foreground login for the invoking account through Linux-PAM.
//!
//! See ADR 0013 for the policy and ADR 0014 for the binding. All PAM and NSS
//! FFI lives in this module.
#![deny(clippy::undocumented_unsafe_blocks)]

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::mem::{MaybeUninit, size_of};
use std::sync::Mutex;
use std::sync::atomic::{Ordering, compiler_fence};
use std::{fmt, ptr};

/// ADR 0013: an existing service; foreground mode never installs PAM configuration.
const SERVICE: &CStr = c"login";

// Values from Linux-PAM's <security/_pam_types.h>.
const PAM_SUCCESS: c_int = 0;
const PAM_OPEN_ERR: c_int = 1;
const PAM_SYMBOL_ERR: c_int = 2;
const PAM_SERVICE_ERR: c_int = 3;
const PAM_SYSTEM_ERR: c_int = 4;
const PAM_BUF_ERR: c_int = 5;
const PAM_AUTHINFO_UNAVAIL: c_int = 9;
const PAM_CONV_ERR: c_int = 19;
const PAM_ABORT: c_int = 26;
const PAM_SILENT: c_int = 0x8000;
const PAM_DISALLOW_NULL_AUTHTOK: c_int = 0x0001;
const PAM_PROMPT_ECHO_OFF: c_int = 1;
const PAM_ERROR_MSG: c_int = 3;
const PAM_TEXT_INFO: c_int = 4;
const PAM_MAX_NUM_MSG: usize = 32;
const ERANGE: c_int = 34;

#[repr(C)]
struct PamMessage {
    msg_style: c_int,
    msg: *const c_char,
}

#[repr(C)]
struct PamResponse {
    resp: *mut c_char,
    resp_retcode: c_int,
}

type Converse = unsafe extern "C" fn(
    c_int,
    *mut *const PamMessage,
    *mut *mut PamResponse,
    *mut c_void,
) -> c_int;

#[repr(C)]
struct PamConv {
    conv: Option<Converse>,
    appdata_ptr: *mut c_void,
}

#[repr(C)]
struct PamHandle {
    _opaque: [u8; 0],
}

// glibc's struct passwd on Linux.
#[repr(C)]
struct Passwd {
    pw_name: *mut c_char,
    pw_passwd: *mut c_char,
    pw_uid: u32,
    pw_gid: u32,
    pw_gecos: *mut c_char,
    pw_dir: *mut c_char,
    pw_shell: *mut c_char,
}

#[link(name = "pam")]
unsafe extern "C" {
    fn pam_start(
        service: *const c_char,
        user: *const c_char,
        conv: *const PamConv,
        handle: *mut *mut PamHandle,
    ) -> c_int;
    fn pam_authenticate(handle: *mut PamHandle, flags: c_int) -> c_int;
    fn pam_acct_mgmt(handle: *mut PamHandle, flags: c_int) -> c_int;
    fn pam_end(handle: *mut PamHandle, status: c_int) -> c_int;
}

unsafe extern "C" {
    fn calloc(count: usize, size: usize) -> *mut c_void;
    fn free(ptr: *mut c_void);
    fn getuid() -> u32;
    fn geteuid() -> u32;
    fn getpwuid_r(
        uid: u32,
        pwd: *mut Passwd,
        buf: *mut c_char,
        len: usize,
        result: *mut *mut Passwd,
    ) -> c_int;
}

/// The only identity foreground mode accepts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub uid: u32,
    pub name: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum AccountError {
    /// ADR 0004 keeps the web process unprivileged.
    Root,
    Unresolved,
}

/// Distinguish wrong credentials from an unusable PAM stack for diagnostics only.
/// Show the same message to every denied caller.
#[derive(Debug, PartialEq, Eq)]
pub enum LoginError {
    /// Refused before calling PAM, e.g. an empty password.
    Rejected,
    Denied(i32),
    Unavailable(i32),
}

/// A password that is zeroed when dropped. It never appears in `Debug` output.
pub struct Password(Vec<u8>);

impl From<String> for Password {
    fn from(value: String) -> Self {
        Self(value.into_bytes())
    }
}

impl fmt::Debug for Password {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Password(..)")
    }
}

impl Password {
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    fn wipe(&mut self) {
        let start = self.0.as_mut_ptr();
        for i in 0..self.0.capacity() {
            // SAFETY: `i` is within the Vec's allocation; volatile keeps the store.
            unsafe { ptr::write_volatile(start.add(i), 0) };
        }
        compiler_fence(Ordering::SeqCst);
    }
}

impl Drop for Password {
    fn drop(&mut self) {
        self.wipe();
    }
}

/// Check process privileges without consulting NSS or PAM in demo mode.
pub fn unprivileged_uid() -> Result<u32, AccountError> {
    // SAFETY: both UID queries have no preconditions and cannot fail.
    let (uid, effective) = unsafe { (getuid(), geteuid()) };
    if uid == 0 || effective == 0 {
        return Err(AccountError::Root);
    }
    Ok(uid)
}

/// Resolve the real UID through NSS, ignoring `$USER` and `$LOGNAME`.
pub fn invoking_account() -> Result<Account, AccountError> {
    account(unprivileged_uid()?)
}

/// Whether the process runs with root's real and effective UID, as under `sudo`.
pub fn running_as_root() -> bool {
    // SAFETY: both UID queries have no preconditions and cannot fail.
    unsafe { getuid() == 0 && geteuid() == 0 }
}

/// Look up a non-root account by UID through NSS.
pub fn account(uid: u32) -> Result<Account, AccountError> {
    if uid == 0 {
        return Err(AccountError::Root);
    }
    let mut len = 1024;
    loop {
        let mut buf = vec![0 as c_char; len];
        let mut pwd = MaybeUninit::<Passwd>::uninit();
        let mut found = ptr::null_mut();
        // SAFETY: every pointer refers to live, writable storage of the stated size.
        let rc = unsafe { getpwuid_r(uid, pwd.as_mut_ptr(), buf.as_mut_ptr(), len, &mut found) };
        if rc == ERANGE && len < 1 << 20 {
            len *= 2;
            continue;
        }
        if rc != 0 || found.is_null() {
            return Err(AccountError::Unresolved);
        }
        // SAFETY: on success `found` points to `pwd`, whose strings live in `buf`.
        let entry = unsafe { &*found };
        // SAFETY: pw_name is a NUL-terminated string in `buf`, still alive here.
        let name = unsafe { CStr::from_ptr(entry.pw_name) };
        return match name.to_str() {
            Ok(name) if !name.is_empty() && entry.pw_uid == uid => Ok(Account {
                uid,
                name: name.to_owned(),
            }),
            _ => Err(AccountError::Unresolved),
        };
    }
}

static PAM: Mutex<()> = Mutex::new(());

/// Grant access only if `pam_authenticate` and `pam_acct_mgmt` both succeed.
/// Blocking; call it off the async runtime.
pub fn verify(account: &Account, password: Password) -> Result<(), LoginError> {
    if password.0.is_empty() || password.0.contains(&0) {
        return Err(LoginError::Rejected);
    }
    let user = CString::new(account.name.as_str()).map_err(|_| LoginError::Rejected)?;
    let _serial = PAM.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut answer = Answer {
        password: &password.0,
        used: false,
    };
    let conv = PamConv {
        conv: Some(converse),
        appdata_ptr: (&raw mut answer).cast(),
    };
    let mut handle = ptr::null_mut();
    // SAFETY: the strings are NUL-terminated; `conv` and `answer` outlive `pam_end` below.
    let mut rc = unsafe { pam_start(SERVICE.as_ptr(), user.as_ptr(), &conv, &mut handle) };
    if rc == PAM_SUCCESS {
        let flags = PAM_SILENT | PAM_DISALLOW_NULL_AUTHTOK;
        // SAFETY: `handle` came from a successful pam_start and is ended exactly once.
        unsafe {
            rc = pam_authenticate(handle, flags);
            if rc == PAM_SUCCESS {
                rc = pam_acct_mgmt(handle, flags);
            }
            pam_end(handle, rc);
        }
    }
    match rc {
        PAM_SUCCESS => Ok(()),
        code => Err(classify(code)),
    }
}

fn classify(code: c_int) -> LoginError {
    match code {
        PAM_OPEN_ERR | PAM_SYMBOL_ERR | PAM_SERVICE_ERR | PAM_SYSTEM_ERR | PAM_BUF_ERR
        | PAM_AUTHINFO_UNAVAIL | PAM_CONV_ERR | PAM_ABORT => LoginError::Unavailable(code),
        _ => LoginError::Denied(code),
    }
}

struct Answer<'a> {
    password: &'a [u8],
    used: bool,
}

/// Answer one hidden prompt. Any other prompt means the stack needs more than a password.
unsafe extern "C" fn converse(
    count: c_int,
    messages: *mut *const PamMessage,
    replies: *mut *mut PamResponse,
    data: *mut c_void,
) -> c_int {
    if replies.is_null() || messages.is_null() || data.is_null() {
        return PAM_CONV_ERR;
    }
    // SAFETY: PAM passes a valid location for the reply array.
    unsafe { *replies = ptr::null_mut() };
    let count = match usize::try_from(count) {
        Ok(n @ 1..=PAM_MAX_NUM_MSG) => n,
        _ => return PAM_CONV_ERR,
    };
    // SAFETY: `data` is the `Answer` that `verify` keeps alive during the PAM transaction.
    let answer = unsafe { &mut *data.cast::<Answer<'_>>() };
    // SAFETY: PAM frees the array with free(); calloc zeroes every `resp` pointer.
    let out = unsafe { calloc(count, size_of::<PamResponse>()) }.cast::<PamResponse>();
    if out.is_null() {
        return PAM_BUF_ERR;
    }
    for i in 0..count {
        // SAFETY: Linux-PAM passes an array of `count` message pointers.
        let message = unsafe { *messages.add(i) };
        // SAFETY: a non-null message pointer refers to a valid pam_message.
        let style = (!message.is_null()).then(|| unsafe { (*message).msg_style });
        match style {
            Some(PAM_TEXT_INFO | PAM_ERROR_MSG) => {}
            Some(PAM_PROMPT_ECHO_OFF) if !answer.used => {
                let len = answer.password.len();
                // SAFETY: room for the password and a NUL; PAM wipes and frees it.
                let copy = unsafe { calloc(len + 1, 1) }.cast::<u8>();
                if copy.is_null() {
                    // SAFETY: `out` holds `count` responses allocated above.
                    unsafe { release(out, count) };
                    return PAM_BUF_ERR;
                }
                // SAFETY: `copy` has len + 1 bytes and does not overlap the password.
                unsafe {
                    ptr::copy_nonoverlapping(answer.password.as_ptr(), copy, len);
                    (*out.add(i)).resp = copy.cast();
                }
                answer.used = true;
            }
            _ => {
                // SAFETY: `out` holds `count` responses allocated above.
                unsafe { release(out, count) };
                return PAM_CONV_ERR;
            }
        }
    }
    // SAFETY: ownership of `out` passes to PAM.
    unsafe { *replies = out };
    PAM_SUCCESS
}

/// Wipe and free a reply array this module allocated.
///
/// # Safety
/// `out` must come from `calloc` in `converse` with `count` entries.
unsafe fn release(out: *mut PamResponse, count: usize) {
    for i in 0..count {
        // SAFETY: `i < count`, per the caller's contract.
        let resp = unsafe { (*out.add(i)).resp };
        if !resp.is_null() {
            // SAFETY: `resp` is a NUL-terminated copy made by `converse`.
            let len = unsafe { CStr::from_ptr(resp) }.to_bytes().len();
            for j in 0..len {
                // SAFETY: `j` is within the copy.
                unsafe { ptr::write_volatile(resp.add(j), 0) };
            }
            // SAFETY: allocated with calloc and not yet freed.
            unsafe { free(resp.cast()) };
        }
    }
    // SAFETY: allocated with calloc and not yet freed.
    unsafe { free(out.cast()) };
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROMPT_ECHO_ON: c_int = 2;

    /// Run the conversation and copy out the replies before freeing them.
    fn converse_with(answer: &mut Answer<'_>, styles: &[c_int]) -> (c_int, Vec<Option<Vec<u8>>>) {
        let messages: Vec<PamMessage> = styles
            .iter()
            .map(|&msg_style| PamMessage {
                msg_style,
                msg: c"Password: ".as_ptr(),
            })
            .collect();
        let mut pointers: Vec<*const PamMessage> = messages.iter().map(ptr::from_ref).collect();
        let mut out = ptr::null_mut();
        let count = c_int::try_from(styles.len()).unwrap();
        // SAFETY: test buffers outlive the call; `answer` is a live Answer.
        let rc = unsafe {
            converse(
                count,
                pointers.as_mut_ptr(),
                &mut out,
                (&raw mut *answer).cast(),
            )
        };
        if out.is_null() {
            return (rc, Vec::new());
        }
        let replies = (0..styles.len())
            .map(|i| {
                // SAFETY: on success `out` holds one response per message.
                let resp = unsafe { (*out.add(i)).resp };
                // SAFETY: non-null replies are NUL-terminated copies.
                (!resp.is_null()).then(|| unsafe { CStr::from_ptr(resp) }.to_bytes().to_vec())
            })
            .collect();
        // SAFETY: `out` came from `converse` with `styles.len()` entries.
        unsafe { release(out, styles.len()) };
        (rc, replies)
    }

    fn answer(password: &[u8]) -> Answer<'_> {
        Answer {
            password,
            used: false,
        }
    }

    #[test]
    fn answers_one_hidden_prompt_and_ignores_messages() {
        let mut a = answer(b"secret");
        let (rc, replies) =
            converse_with(&mut a, &[PAM_TEXT_INFO, PAM_PROMPT_ECHO_OFF, PAM_ERROR_MSG]);
        assert_eq!(rc, PAM_SUCCESS);
        assert_eq!(replies, [None, Some(b"secret".to_vec()), None]);
    }

    #[test]
    fn refuses_visible_prompts_and_second_passwords() {
        for styles in [
            &[PROMPT_ECHO_ON][..],
            &[PAM_PROMPT_ECHO_OFF, PAM_PROMPT_ECHO_OFF],
            &[5],
        ] {
            let mut a = answer(b"secret");
            assert_eq!(converse_with(&mut a, styles), (PAM_CONV_ERR, Vec::new()));
        }
        let mut a = answer(b"secret");
        assert_eq!(converse_with(&mut a, &[PAM_PROMPT_ECHO_OFF]).0, PAM_SUCCESS);
        assert_eq!(
            converse_with(&mut a, &[PAM_PROMPT_ECHO_OFF]),
            (PAM_CONV_ERR, Vec::new())
        );
    }

    #[test]
    fn rejects_malformed_conversations() {
        let mut a = answer(b"secret");
        assert_eq!(converse_with(&mut a, &[]).0, PAM_CONV_ERR);
        assert_eq!(
            converse_with(&mut a, &[PAM_TEXT_INFO; PAM_MAX_NUM_MSG + 1]).0,
            PAM_CONV_ERR
        );
        let mut pointers = [ptr::null::<PamMessage>()];
        let mut out = ptr::null_mut();
        // SAFETY: a null message pointer must be refused, not dereferenced.
        let rc = unsafe { converse(1, pointers.as_mut_ptr(), &mut out, (&raw mut a).cast()) };
        assert_eq!((rc, out.is_null()), (PAM_CONV_ERR, true));
    }

    #[test]
    fn invalid_passwords_never_reach_pam() {
        let account = Account {
            uid: 1000,
            name: "alice".into(),
        };
        for password in ["", "a\0b"] {
            assert_eq!(
                verify(&account, String::from(password).into()),
                Err(LoginError::Rejected)
            );
        }
    }

    #[test]
    fn wiping_clears_the_whole_allocation() {
        let mut password = Password::from(String::with_capacity(64) + "secret");
        password.wipe();
        assert!(password.0.iter().all(|&b| b == 0));
        assert_eq!(format!("{password:?}"), "Password(..)");
    }

    #[test]
    fn unusable_stacks_are_not_reported_as_wrong_passwords() {
        assert_eq!(
            classify(PAM_CONV_ERR),
            LoginError::Unavailable(PAM_CONV_ERR)
        );
        assert_eq!(classify(7), LoginError::Denied(7));
        assert_eq!(classify(12), LoginError::Denied(12));
    }

    #[test]
    fn the_invoking_account_matches_the_real_uid() {
        // SAFETY: getuid has no preconditions.
        match (unsafe { getuid() }, invoking_account()) {
            (0, result) => assert_eq!(result, Err(AccountError::Root)),
            (uid, result) => assert_eq!(result.unwrap().uid, uid),
        }
    }
}
