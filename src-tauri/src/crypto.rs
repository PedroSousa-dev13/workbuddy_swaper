use crate::error::{AppError, AppResult};
use crate::pathutil::long_path;
use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

pub type VaultKey = Zeroizing<[u8; 32]>;

const MAGIC: &[u8; 4] = b"WBH1";
const CHUNK_SIZE: usize = 1024 * 1024;
const VERIFY_MAGIC: &[u8] = b"WBH-VAULT-VERIFY-V1";
const KDF_M_KIB: u32 = 19_456;
const KDF_T: u32 = 2;
const KDF_P: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EncryptionMarker {
    pub version: u32,
    pub kdf: String,
    pub salt_b64: String,
    pub m_kib: u32,
    pub t: u32,
    pub p: u32,
    pub verifier_nonce_b64: String,
    pub verifier_b64: String,
}

pub fn marker_path(vault: &Path) -> PathBuf {
    vault.join(".wbh").join("vault-key.json")
}

pub fn is_encryption_initialized(vault: &Path) -> bool {
    long_path(&marker_path(vault)).is_file()
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> AppResult<()> {
    let path = long_path(path);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap_or_else(|| Path::new(".")))?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist(&path)
        .map_err(|e| AppError::io("Não foi possível gravar o ficheiro de forma atómica", e.error))?;
    Ok(())
}

pub fn read_marker(vault: &Path) -> AppResult<Option<EncryptionMarker>> {
    let path = long_path(&marker_path(vault));
    if !path.is_file() {
        return Ok(None);
    }
    let raw = fs::read_to_string(&path)
        .map_err(|e| AppError::io("Não foi possível ler o marcador de encriptação do cofre", e))?;
    let marker: EncryptionMarker = serde_json::from_str(&raw)
        .map_err(|e| AppError::new("corrupt_marker", format!("Marcador de encriptação inválido: {e}")))?;
    Ok(Some(marker))
}

pub fn derive_key(passphrase: &str, salt: &[u8], m_kib: u32, t: u32, p: u32) -> AppResult<VaultKey> {
    if passphrase.is_empty() {
        return Err(AppError::invalid("A frase-passe não pode estar vazia."));
    }
    let params = Params::new(m_kib, t, p, Some(32))
        .map_err(|e| AppError::new("kdf_error", format!("Parâmetros Argon2id inválidos: {e}")))?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut out = Zeroizing::new([0u8; 32]);
    argon
        .hash_password_into(passphrase.as_bytes(), salt, out.as_mut())
        .map_err(|e| AppError::new("kdf_error", format!("Falha ao derivar a chave: {e}")))?;
    Ok(out)
}

pub fn create_key_and_marker(passphrase: &str) -> AppResult<(VaultKey, EncryptionMarker)> {
    if passphrase.chars().count() < 8 {
        return Err(AppError::invalid(
            "A frase-passe do cofre deve ter pelo menos 8 caracteres.",
        ));
    }
    let mut salt = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut salt);
    let key = derive_key(passphrase, &salt, KDF_M_KIB, KDF_T, KDF_P)?;
    let cipher = Aes256Gcm::new_from_slice(key.as_ref())
        .map_err(|_| AppError::new("crypto_error", "Chave AES inválida."))?;
    let mut nonce = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut nonce);
    let ciphertext = cipher
        .encrypt(Nonce::from_slice(&nonce), VERIFY_MAGIC)
        .map_err(|_| AppError::new("crypto_error", "Falha ao criar o verificador do cofre."))?;
    let marker = EncryptionMarker {
        version: 1,
        kdf: "argon2id".to_string(),
        salt_b64: B64.encode(salt),
        m_kib: KDF_M_KIB,
        t: KDF_T,
        p: KDF_P,
        verifier_nonce_b64: B64.encode(nonce),
        verifier_b64: B64.encode(ciphertext),
    };
    Ok((key, marker))
}

pub fn write_marker(vault: &Path, marker: &EncryptionMarker) -> AppResult<()> {
    let raw = serde_json::to_vec_pretty(marker)?;
    write_atomic(&marker_path(vault), &raw)
}

pub fn remove_marker(vault: &Path) -> AppResult<()> {
    let path = long_path(&marker_path(vault));
    if path.exists() {
        fs::remove_file(&path)?;
    }
    Ok(())
}

pub fn unlock(vault: &Path, passphrase: &str) -> AppResult<VaultKey> {
    let marker = read_marker(vault)?
        .ok_or_else(|| AppError::new("not_encrypted", "O cofre não tem encriptação ativa."))?;
    let salt = B64
        .decode(&marker.salt_b64)
        .map_err(|_| AppError::new("corrupt_marker", "Salt inválido no marcador do cofre."))?;
    let key = derive_key(passphrase, &salt, marker.m_kib, marker.t, marker.p)?;
    let cipher = Aes256Gcm::new_from_slice(key.as_ref())
        .map_err(|_| AppError::new("crypto_error", "Chave AES inválida."))?;
    let nonce = B64
        .decode(&marker.verifier_nonce_b64)
        .map_err(|_| AppError::new("corrupt_marker", "Nonce inválido no marcador do cofre."))?;
    if nonce.len() != 12 {
        return Err(AppError::new("corrupt_marker", "Nonce inválido no marcador do cofre."));
    }
    let verifier = B64
        .decode(&marker.verifier_b64)
        .map_err(|_| AppError::new("corrupt_marker", "Verificador inválido no marcador do cofre."))?;
    let plain = cipher
        .decrypt(Nonce::from_slice(&nonce), verifier.as_ref())
        .map_err(|_| AppError::new("invalid_passphrase", "Frase-passe incorreta."))?;
    if plain.as_slice() != VERIFY_MAGIC {
        return Err(AppError::new("invalid_passphrase", "Frase-passe incorreta."));
    }
    Ok(key)
}

fn chunk_nonce(base: &[u8; 8], counter: u32) -> [u8; 12] {
    let mut nonce = [0u8; 12];
    nonce[..8].copy_from_slice(base);
    nonce[8..].copy_from_slice(&counter.to_be_bytes());
    nonce
}

fn chunk_aad(counter: u32) -> [u8; 8] {
    let mut aad = [0u8; 8];
    aad[..4].copy_from_slice(b"WBH1");
    aad[4..].copy_from_slice(&counter.to_be_bytes());
    aad
}

fn decrypt_error(path: &Path) -> AppError {
    AppError::new(
        "decryption_failed",
        format!(
            "Não foi possível desencriptar o ficheiro do cofre '{}'. A chave está errada ou o ficheiro está corrompido.",
            path.display()
        ),
    )
}

/// Cifra em fluxo com AES-256-GCM por blocos de 1 MiB. Devolve o SHA-256 do texto simples.
pub fn encrypt_reader_to_writer<R: Read, W: Write>(
    mut reader: R,
    mut writer: W,
    key: &VaultKey,
) -> AppResult<(u64, String)> {
    let cipher = Aes256Gcm::new_from_slice(key.as_ref())
        .map_err(|_| AppError::new("crypto_error", "Chave AES inválida."))?;
    let mut base = [0u8; 8];
    rand::thread_rng().fill_bytes(&mut base);
    writer.write_all(MAGIC)?;
    writer.write_all(&base)?;
    let mut hasher = Sha256::new();
    let mut plain_total: u64 = 0;
    let mut counter: u32 = 0;
    let mut buf = vec![0u8; CHUNK_SIZE];
    loop {
        let mut filled = 0usize;
        while filled < CHUNK_SIZE {
            let n = reader.read(&mut buf[filled..])?;
            if n == 0 {
                break;
            }
            filled += n;
        }
        if filled == 0 {
            break;
        }
        let chunk = &buf[..filled];
        hasher.update(chunk);
        plain_total += filled as u64;
        let nonce = chunk_nonce(&base, counter);
        let aad = chunk_aad(counter);
        let ciphertext = cipher
            .encrypt(
                Nonce::from_slice(&nonce),
                aes_gcm::aead::Payload {
                    msg: chunk,
                    aad: &aad,
                },
            )
            .map_err(|_| AppError::new("crypto_error", "Falha ao cifrar um bloco do snapshot."))?;
        let len = u32::try_from(ciphertext.len())
            .map_err(|_| AppError::new("crypto_error", "Bloco cifrado demasiado grande."))?;
        writer.write_all(&len.to_be_bytes())?;
        writer.write_all(&ciphertext)?;
        counter = counter
            .checked_add(1)
            .ok_or_else(|| AppError::new("crypto_error", "Ficheiro demasiado grande para cifrar."))?;
    }
    writer.write_all(&u32::MAX.to_be_bytes())?;
    writer.flush()?;
    Ok((plain_total, hex::encode(hasher.finalize())))
}

/// Decifra um ficheiro WBH1 em fluxo. Devolve o SHA-256 do texto simples.
pub fn decrypt_reader_to_writer<R: Read, W: Write>(
    mut reader: R,
    mut writer: W,
    key: &VaultKey,
    path_for_errors: &Path,
) -> AppResult<(u64, String)> {
    let cipher = Aes256Gcm::new_from_slice(key.as_ref())
        .map_err(|_| AppError::new("crypto_error", "Chave AES inválida."))?;
    let mut magic = [0u8; 4];
    reader
        .read_exact(&mut magic)
        .map_err(|_| decrypt_error(path_for_errors))?;
    if &magic != MAGIC {
        return Err(decrypt_error(path_for_errors));
    }
    let mut base = [0u8; 8];
    reader
        .read_exact(&mut base)
        .map_err(|_| decrypt_error(path_for_errors))?;
    let mut hasher = Sha256::new();
    let mut plain_total: u64 = 0;
    let mut counter: u32 = 0;
    loop {
        let mut len_bytes = [0u8; 4];
        reader
            .read_exact(&mut len_bytes)
            .map_err(|_| decrypt_error(path_for_errors))?;
        let len = u32::from_be_bytes(len_bytes);
        if len == u32::MAX {
            break;
        }
        let len_usize = len as usize;
        if len_usize > CHUNK_SIZE + 64 || len_usize < 16 {
            return Err(decrypt_error(path_for_errors));
        }
        let mut ciphertext = vec![0u8; len_usize];
        reader
            .read_exact(&mut ciphertext)
            .map_err(|_| decrypt_error(path_for_errors))?;
        let nonce = chunk_nonce(&base, counter);
        let aad = chunk_aad(counter);
        let plain = cipher
            .decrypt(
                Nonce::from_slice(&nonce),
                aes_gcm::aead::Payload {
                    msg: &ciphertext,
                    aad: &aad,
                },
            )
            .map_err(|_| decrypt_error(path_for_errors))?;
        hasher.update(&plain);
        writer.write_all(&plain)?;
        plain_total += plain.len() as u64;
        counter = counter
            .checked_add(1)
            .ok_or_else(|| decrypt_error(path_for_errors))?;
    }
    writer.flush()?;
    Ok((plain_total, hex::encode(hasher.finalize())))
}

pub fn is_encrypted_file(path: &Path) -> AppResult<bool> {
    let mut f = File::open(long_path(path))?;
    let mut magic = [0u8; 4];
    match f.read_exact(&mut magic) {
        Ok(()) => Ok(&magic == MAGIC),
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// Lê um ficheiro de snapshot (texto simples ou cifrado WBH1) e escreve o texto simples em `writer`.
/// Devolve (bytes de texto simples, sha256 do texto simples).
pub fn read_snapshot_file_to_writer<W: Write>(
    src: &Path,
    writer: &mut W,
    key: Option<&VaultKey>,
) -> AppResult<(u64, String)> {
    let file = File::open(long_path(src))?;
    let mut reader = BufReader::new(file);
    let encrypted = is_encrypted_file(src)?;
    if encrypted {
        let k = key.ok_or_else(AppError::vault_locked)?;
        decrypt_reader_to_writer(&mut reader, writer, k, src)
    } else {
        let mut hasher = Sha256::new();
        let mut total: u64 = 0;
        let mut buf = [0u8; 128 * 1024];
        loop {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            writer.write_all(&buf[..n])?;
            total += n as u64;
        }
        writer.flush()?;
        Ok((total, hex::encode(hasher.finalize())))
    }
}

/// Copia um ficheiro de snapshot para `dest` (texto simples, possivelmente cifrado em repouso),
/// devolvendo (bytes de texto simples, sha256 do texto simples).
pub fn write_snapshot_from_reader<R: Read>(
    mut reader: R,
    dest: &Path,
    key: Option<&VaultKey>,
) -> AppResult<(u64, String)> {
    let dest = long_path(dest);
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp_dir = dest.parent().unwrap_or_else(|| Path::new("."));
    let tmp = tempfile::NamedTempFile::new_in(tmp_dir)?;
    let writer = BufWriter::new(tmp.as_file());
    let result = if let Some(k) = key {
        encrypt_reader_to_writer(&mut reader, writer, k)?
    } else {
        let mut writer = writer;
        let mut hasher = Sha256::new();
        let mut total: u64 = 0;
        let mut buf = [0u8; 128 * 1024];
        loop {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            writer.write_all(&buf[..n])?;
            total += n as u64;
        }
        writer.flush()?;
        (total, hex::encode(hasher.finalize()))
    };
    tmp.as_file().sync_all()?;
    tmp.persist(&dest)
        .map_err(|e| AppError::io("Não foi possível consolidar o ficheiro do snapshot", e.error))?;
    Ok(result)
}

/// Copia um ficheiro de snapshot para `dest` em texto simples (usado para staging/rollback).
pub fn materialize_snapshot_file(
    src: &Path,
    dest: &Path,
    key: Option<&VaultKey>,
) -> AppResult<(u64, String)> {
    let dest = long_path(dest);
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = tempfile::NamedTempFile::new_in(dest.parent().unwrap_or_else(|| Path::new(".")))?;
    let (size, hash) = {
        let mut writer = BufWriter::new(tmp.as_file());
        read_snapshot_file_to_writer(src, &mut writer, key)?
    };
    tmp.as_file().sync_all()?;
    tmp.persist(&dest)
        .map_err(|e| AppError::io("Não foi possível materializar o ficheiro", e.error))?;
    Ok((size, hash))
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}
