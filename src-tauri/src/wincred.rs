use crate::error::{AppError, AppResult};
use crate::models::{CredentialBinding, CredentialSummary};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CredSnapshotEntry {
    pub target: String,
    pub present: bool,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub persist: u32,
    #[serde(default)]
    pub protected_blob_b64: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CredSnapshot {
    pub version: u32,
    pub entries: Vec<CredSnapshotEntry>,
}

#[derive(Debug, Clone)]
pub struct OsCredential {
    pub target: String,
    pub username: String,
    pub persist: u32,
    pub blob: Vec<u8>,
}

pub fn os_supported() -> bool {
    cfg!(windows)
}

// ---------------------------------------------------------------------------
// Implementação Windows (Win32 Credential Manager + DPAPI)
// ---------------------------------------------------------------------------
#[cfg(windows)]
mod imp {
    use super::*;
    use std::ptr;
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::{LocalFree, HLOCAL, ERROR_NOT_FOUND};
    use windows::Win32::Security::Credentials::{
        CredDeleteW, CredEnumerateW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_ENUMERATE_FLAGS,
        CRED_FLAGS, CRED_PERSIST, CRED_TYPE_GENERIC,
    };
    use windows::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB,
    };

    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;
    const CRED_ENUMERATE_ALL: u32 = 0x1;

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    unsafe fn wide_ptr_to_string(p: *const u16) -> String {
        if p.is_null() {
            return String::new();
        }
        let mut len = 0usize;
        while *p.add(len) != 0 && len < 32768 {
            len += 1;
        }
        let slice = std::slice::from_raw_parts(p, len);
        String::from_utf16_lossy(slice)
    }

    fn not_found(e: &windows::core::Error) -> bool {
        e.code() == ERROR_NOT_FOUND.to_hresult()
    }

    fn win_err(context: &str, e: windows::core::Error) -> AppError {
        AppError::new("credential_store_error", format!("{context}: {e}"))
    }

    fn persist_label(persist: u32) -> String {
        match persist {
            1 => "session".to_string(),
            2 => "localMachine".to_string(),
            3 => "enterprise".to_string(),
            other => format!("unknown:{other}"),
        }
    }

    pub fn list_credentials(filter: &str) -> AppResult<Vec<CredentialSummary>> {
        let mut count: u32 = 0;
        let mut creds: *mut *mut CREDENTIALW = ptr::null_mut();
        let enum_res = unsafe {
            CredEnumerateW(
                PCWSTR::null(),
                CRED_ENUMERATE_FLAGS(CRED_ENUMERATE_ALL),
                &mut count,
                &mut creds,
            )
        };
        if let Err(e) = enum_res {
            if not_found(&e) {
                return Ok(Vec::new());
            }
            return Err(win_err("Falha ao enumerar o Windows Credential Manager", e));
        }
        let mut out = Vec::new();
        if !creds.is_null() {
            let filter_l = filter.trim().to_lowercase();
            for i in 0..count as usize {
                let cred_ptr = unsafe { *creds.add(i) };
                if cred_ptr.is_null() {
                    continue;
                }
                let cred = unsafe { &*cred_ptr };
                if cred.Type != CRED_TYPE_GENERIC {
                    continue;
                }
                let target = unsafe { wide_ptr_to_string(cred.TargetName.0) };
                if target.is_empty() {
                    continue;
                }
                let username = unsafe { wide_ptr_to_string(cred.UserName.0) };
                if !filter_l.is_empty()
                    && !target.to_lowercase().contains(&filter_l)
                    && !username.to_lowercase().contains(&filter_l)
                {
                    continue;
                }
                let ft = cred.LastWritten;
                let raw = ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64);
                let last_written_ms = if raw >= 116_444_736_000_000_000 {
                    Some(((raw / 10_000) - 11_644_473_600_000) as i64)
                } else {
                    None
                };
                out.push(CredentialSummary {
                    target,
                    username,
                    persist: persist_label(cred.Persist.0),
                    last_written_ms,
                });
            }
            unsafe { CredFree(creds as *const core::ffi::c_void) };
        }
        out.sort_by(|a, b| a.target.to_lowercase().cmp(&b.target.to_lowercase()));
        Ok(out)
    }

    pub fn read_credential(target: &str) -> AppResult<Option<OsCredential>> {
        if target.is_empty() {
            return Ok(None);
        }
        let target_w = to_wide(target);
        let mut cred_ptr: *mut CREDENTIALW = ptr::null_mut();
        let res = unsafe { CredReadW(PCWSTR(target_w.as_ptr()), CRED_TYPE_GENERIC, 0, &mut cred_ptr) };
        if let Err(e) = res {
            if not_found(&e) {
                return Ok(None);
            }
            return Err(win_err(
                &format!("Falha ao ler a credencial '{target}' do sistema"),
                e,
            ));
        }
        if cred_ptr.is_null() {
            return Ok(None);
        }
        let result = unsafe {
            let cred = &*cred_ptr;
            let username = wide_ptr_to_string(cred.UserName.0);
            let blob = if cred.CredentialBlob.is_null() || cred.CredentialBlobSize == 0 {
                Vec::new()
            } else {
                std::slice::from_raw_parts(cred.CredentialBlob, cred.CredentialBlobSize as usize).to_vec()
            };
            let out = OsCredential {
                target: target.to_string(),
                username,
                persist: cred.Persist.0,
                blob,
            };
            CredFree(cred_ptr as *const core::ffi::c_void);
            out
        };
        Ok(Some(result))
    }

    pub fn write_credential(cred: &OsCredential) -> AppResult<()> {
        let target_w = to_wide(&cred.target);
        let user_w = to_wide(&cred.username);
        let mut blob = cred.blob.clone();
        let persist = match cred.persist {
            1 | 2 | 3 => cred.persist,
            _ => 2,
        };
        let cred_w = CREDENTIALW {
            Flags: CRED_FLAGS(0),
            Type: CRED_TYPE_GENERIC,
            TargetName: PWSTR(target_w.as_ptr() as *mut u16),
            Comment: PWSTR::null(),
            LastWritten: Default::default(),
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: if blob.is_empty() {
                ptr::null_mut()
            } else {
                blob.as_mut_ptr()
            },
            Persist: CRED_PERSIST(persist),
            AttributeCount: 0,
            Attributes: ptr::null_mut(),
            TargetAlias: PWSTR::null(),
            UserName: PWSTR(user_w.as_ptr() as *mut u16),
        };
        unsafe { CredWriteW(&cred_w, 0) }
            .map_err(|e| win_err(&format!("Falha ao escrever a credencial '{}' no sistema", cred.target), e))?;
        blob.zeroize_now();
        Ok(())
    }

    pub fn delete_credential(target: &str) -> AppResult<()> {
        if target.is_empty() {
            return Ok(());
        }
        let target_w = to_wide(target);
        let res = unsafe { CredDeleteW(PCWSTR(target_w.as_ptr()), CRED_TYPE_GENERIC, 0) };
        if let Err(e) = res {
            if not_found(&e) {
                return Ok(());
            }
            return Err(win_err(
                &format!("Falha ao remover a credencial '{target}' do sistema"),
                e,
            ));
        }
        Ok(())
    }

    pub fn dpapi_protect(data: &[u8]) -> AppResult<Vec<u8>> {
        let input = CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr() as *mut u8,
        };
        let mut output = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: ptr::null_mut(),
        };
        unsafe {
            CryptProtectData(
                &input,
                PCWSTR::null(),
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
        .map_err(|e| win_err("Falha na proteção DPAPI", e))?;
        if output.pbData.is_null() {
            return Err(AppError::new("dpapi_error", "DPAPI devolveu um blob vazio."));
        }
        let result = unsafe {
            let v = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
            let _ = LocalFree(HLOCAL(output.pbData as *mut core::ffi::c_void));
            v
        };
        Ok(result)
    }

    pub fn dpapi_unprotect(data: &[u8]) -> AppResult<Vec<u8>> {
        let input = CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr() as *mut u8,
        };
        let mut output = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: ptr::null_mut(),
        };
        unsafe {
            CryptUnprotectData(
                &input,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
        .map_err(|e| {
            win_err(
                "Falha ao desproteger DPAPI (o snapshot de credenciais pertence a outro utilizador/máquina?)",
                e,
            )
        })?;
        if output.pbData.is_null() {
            return Err(AppError::new("dpapi_error", "DPAPI devolveu um blob vazio."));
        }
        let result = unsafe {
            let v = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
            let _ = LocalFree(HLOCAL(output.pbData as *mut core::ffi::c_void));
            v
        };
        Ok(result)
    }

    trait ZeroizeNow {
        fn zeroize_now(&mut self);
    }
    impl ZeroizeNow for Vec<u8> {
        fn zeroize_now(&mut self) {
            for b in self.iter_mut() {
                unsafe { ptr::write_volatile(b, 0) };
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Implementação não-Windows: limitação honesta, sem simular Credential Manager
// ---------------------------------------------------------------------------
#[cfg(not(windows))]
mod imp {
    use super::*;

    pub fn list_credentials(_filter: &str) -> AppResult<Vec<CredentialSummary>> {
        Err(AppError::new(
            "credential_store_unsupported",
            "A integração com o Cofre de Credenciais do SO está implementada para o Windows Credential Manager. Neste sistema operativo essa integração não está disponível.",
        ))
    }

    pub fn read_credential(_target: &str) -> AppResult<Option<OsCredential>> {
        Err(AppError::new(
            "credential_store_unsupported",
            "Leitura do Cofre de Credenciais do SO não suportada neste sistema operativo.",
        ))
    }

    pub fn write_credential(_cred: &OsCredential) -> AppResult<()> {
        Err(AppError::new(
            "credential_store_unsupported",
            "Escrita no Cofre de Credenciais do SO não suportada neste sistema operativo.",
        ))
    }

    pub fn delete_credential(_target: &str) -> AppResult<()> {
        Err(AppError::new(
            "credential_store_unsupported",
            "Remoção de credenciais do SO não suportada neste sistema operativo.",
        ))
    }

    pub fn dpapi_protect(_data: &[u8]) -> AppResult<Vec<u8>> {
        Err(AppError::new(
            "credential_store_unsupported",
            "A proteção DPAPI só existe no Windows.",
        ))
    }

    pub fn dpapi_unprotect(_data: &[u8]) -> AppResult<Vec<u8>> {
        Err(AppError::new(
            "credential_store_unsupported",
            "A proteção DPAPI só existe no Windows.",
        ))
    }
}

pub fn list_os_credentials(filter: &str) -> AppResult<Vec<CredentialSummary>> {
    imp::list_credentials(filter)
}

pub fn read_os_credential(target: &str) -> AppResult<Option<OsCredential>> {
    imp::read_credential(target)
}

pub fn write_os_credential(cred: &OsCredential) -> AppResult<()> {
    imp::write_credential(cred)
}

pub fn delete_os_credential(target: &str) -> AppResult<()> {
    imp::delete_credential(target)
}

/// Cria um snapshot de credenciais protegido por DPAPI para as entradas associadas ao target.
/// Devolve (bytes JSON, número de entradas presentes). Nunca expõe segredos.
pub fn build_credential_snapshot(bindings: &[CredentialBinding]) -> AppResult<(Vec<u8>, u32)> {
    let mut entries = Vec::new();
    let mut present_count = 0u32;
    for b in bindings {
        if b.target.trim().is_empty() {
            continue;
        }
        let existing = read_os_credential(&b.target)?;
        match existing {
            Some(cred) => {
                let protected = imp::dpapi_protect(&cred.blob)?;
                let mut blob = cred.blob.clone();
                for x in blob.iter_mut() {
                    unsafe { std::ptr::write_volatile(x, 0) };
                }
                present_count += 1;
                entries.push(CredSnapshotEntry {
                    target: b.target.clone(),
                    present: true,
                    username: cred.username,
                    persist: cred.persist,
                    protected_blob_b64: Some(B64.encode(protected)),
                });
            }
            None => entries.push(CredSnapshotEntry {
                target: b.target.clone(),
                present: false,
                username: String::new(),
                persist: 0,
                protected_blob_b64: None,
            }),
        }
    }
    let snapshot = CredSnapshot {
        version: 1,
        entries,
    };
    let bytes = serde_json::to_vec_pretty(&snapshot)?;
    Ok((bytes, present_count))
}

/// Aplica um snapshot de credenciais ao Cofre do SO. Se `bytes` for `None`, todas as
/// entradas associadas são removidas (garante que não ficam credenciais da conta anterior).
pub fn apply_credential_snapshot(bindings: &[CredentialBinding], bytes: Option<&[u8]>) -> AppResult<u32> {
    if bindings.is_empty() {
        return Ok(0);
    }
    let snapshot: CredSnapshot = match bytes {
        Some(raw) => serde_json::from_slice(raw).map_err(|e| {
            AppError::new("corrupt_credentials", format!("Snapshot de credenciais inválido: {e}"))
        })?,
        None => CredSnapshot {
            version: 1,
            entries: Vec::new(),
        },
    };
    let mut applied = 0u32;
    for b in bindings {
        if b.target.trim().is_empty() {
            continue;
        }
        let entry = snapshot.entries.iter().find(|e| e.target == b.target);
        match entry {
            Some(e) if e.present => {
                let encoded = e.protected_blob_b64.as_deref().ok_or_else(|| {
                    AppError::new(
                        "corrupt_credentials",
                        format!("Credencial protegida em falta para '{}'.", e.target),
                    )
                })?;
                let protected = B64.decode(encoded).map_err(|_| {
                    AppError::new("corrupt_credentials", "Blob de credencial inválido em base64.")
                })?;
                let mut blob = imp::dpapi_unprotect(&protected)?;
                let cred = OsCredential {
                    target: e.target.clone(),
                    username: e.username.clone(),
                    persist: e.persist,
                    blob: blob.clone(),
                };
                let write_result = imp::write_credential(&cred);
                for x in blob.iter_mut() {
                    unsafe { std::ptr::write_volatile(x, 0) };
                }
                write_result?;
                applied += 1;
            }
            _ => {
                imp::delete_credential(&b.target)?;
            }
        }
    }
    Ok(applied)
}

pub fn credential_snapshot_present_count(bytes: Option<&[u8]>) -> u32 {
    let Some(raw) = bytes else { return 0 };
    match serde_json::from_slice::<CredSnapshot>(raw) {
        Ok(s) => s.entries.iter().filter(|e| e.present).count() as u32,
        Err(_) => 0,
    }
}
