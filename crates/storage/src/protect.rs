use std::path::Path;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{GetLastError, LocalFree};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1, SE_FILE_OBJECT, SetNamedSecurityInfoW,
};
use windows_sys::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use windows_sys::Win32::Security::{GetSecurityDescriptorSacl, LABEL_SECURITY_INFORMATION};

/// Windows encrypts for the signed-in user. No key is stored by us.
pub fn encrypt(data: &[u8]) -> Result<Vec<u8>, String> {
    crypt(data, true)
}

pub fn decrypt(data: &[u8]) -> Result<Vec<u8>, String> {
    crypt(data, false)
}

fn crypt(data: &[u8], lock: bool) -> Result<Vec<u8>, String> {
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
    // SAFETY: `input` lives through the call. Windows allocates `out`, and we free it once.
    unsafe {
        let ok = if lock {
            CryptProtectData(&input, null(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&input, null_mut(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        };
        if ok == 0 {
            return Err(format!("Windows encryption failed (code {})", GetLastError()));
        }
        let result = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData.cast());
        Ok(result)
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Label {
    /// Boxed-in code can neither read nor write here.
    Private,
    /// The Windows default: boxed-in code can read, not write.
    Normal,
    /// Boxed-in code can write here.
    Box,
}

/// Sets the Windows integrity label of a folder. New files inside inherit it.
pub fn set_label(folder: &Path, label: Label) -> Result<(), String> {
    let sddl = match label {
        Label::Private => "S:(ML;OICI;NRNWNX;;;ME)",
        Label::Normal => "S:(ML;OICI;NW;;;ME)",
        Label::Box => "S:(ML;OICI;NW;;;LW)",
    };
    let wide = |s: &std::ffi::OsStr| -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        s.encode_wide().chain([0]).collect()
    };
    let (sddl, path) = (wide(sddl.as_ref()), wide(folder.as_os_str()));
    let mut sd = null_mut();
    let mut sacl = null_mut();
    let (mut present, mut defaulted) = (0, 0);
    // SAFETY: both strings end with 0. `sacl` points into `sd`, which is freed last.
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut sd, null_mut()) == 0 {
            return Err(format!("Windows refused the folder label (code {})", GetLastError()));
        }
        let mut code = 0;
        if GetSecurityDescriptorSacl(sd, &mut present, &mut sacl, &mut defaulted) != 0 {
            code = SetNamedSecurityInfoW(path.as_ptr(), SE_FILE_OBJECT, LABEL_SECURITY_INFORMATION, null_mut(), null_mut(), null(), sacl);
        }
        LocalFree(sd);
        if code != 0 {
            return Err(format!("I can't protect the folder {} (Windows code {code})", folder.display()));
        }
    }
    Ok(())
}
