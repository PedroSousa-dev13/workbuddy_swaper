use crate::error::{AppError, AppResult};
use crate::models::{JunctionCheck, JunctionPreflightReport, PathKind, TargetConfig};
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

pub fn platform_supported() -> bool {
    cfg!(any(windows, unix))
}

pub fn platform_kind() -> &'static str {
    if cfg!(windows) {
        "NTFS Junction"
    } else if cfg!(target_os = "macos") {
        "symlink"
    } else {
        "symlink"
    }
}

pub fn is_link(path: &Path) -> bool {
    #[cfg(windows)]
    {
        // `junction::exists` devolve false quando a pasta de destino já não existe;
        // `symlink_metadata` não segue a ligação e deteta a junction mesmo quebrada.
        let is_reparse_link = fs::symlink_metadata(path)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false);
        is_reparse_link || junction::exists(path).unwrap_or(false)
    }
    #[cfg(not(windows))]
    {
        fs::symlink_metadata(path)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
    }
}

pub fn create_link(target: &Path, link: &Path) -> AppResult<()> {
    if let Some(parent) = link.parent() {
        fs::create_dir_all(parent)?;
    }
    #[cfg(windows)]
    {
        junction::create(target, link).map_err(|e| {
            AppError::io(
                format!(
                    "Não foi possível criar a NTFS Junction '{}' -> '{}'",
                    link.display(),
                    target.display()
                ),
                e,
            )
        })
    }
    #[cfg(not(windows))]
    {
        std::os::unix::fs::symlink(target, link).map_err(|e| {
            AppError::io(
                format!(
                    "Não foi possível criar o symlink '{}' -> '{}'",
                    link.display(),
                    target.display()
                ),
                e,
            )
        })
    }
}

pub fn delete_link(link: &Path) -> AppResult<()> {
    if !is_link(link) {
        return Ok(());
    }
    #[cfg(windows)]
    {
        junction::delete(link).map_err(|e| {
            AppError::io(
                format!("Não foi possível remover a Junction '{}'", link.display()),
                e,
            )
        })?;
        // FSCTL_DELETE_REPARSE_POINT remove apenas o ponto de reanálise e deixa
        // para trás uma pasta vazia com o mesmo nome. Sem a remover, a criação
        // de uma nova Junction no mesmo caminho falharia com "já existe".
        match fs::remove_dir(link) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(AppError::io(
                format!(
                    "A Junction '{}' foi removida mas a pasta vazia resultante não pôde ser eliminada",
                    link.display()
                ),
                e,
            )),
        }
    }
    #[cfg(not(windows))]
    {
        fs::remove_file(link).map_err(|e| {
            AppError::io(
                format!("Não foi possível remover o symlink '{}'", link.display()),
                e,
            )
        })
    }
}

pub fn link_target(link: &Path) -> Option<PathBuf> {
    if !is_link(link) {
        return None;
    }
    #[cfg(windows)]
    {
        junction::get_target(link).ok()
    }
    #[cfg(not(windows))]
    {
        fs::read_link(link).ok()
    }
}

fn norm(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    let s = s.strip_prefix("//?/").unwrap_or(&s).to_string();
    if cfg!(windows) {
        s.trim_end_matches('/').to_lowercase()
    } else {
        s.trim_end_matches('/').to_string()
    }
}

pub fn link_points_to(link: &Path, expected: &Path) -> bool {
    let Some(actual) = link_target(link) else {
        return false;
    };
    if norm(&actual) == norm(expected) {
        return true;
    }
    match (fs::canonicalize(&actual), fs::canonicalize(expected)) {
        (Ok(a), Ok(b)) => norm(&a) == norm(&b),
        _ => false,
    }
}

/// Copia recursivamente uma pasta (sem seguir links simbólicos). Devolve bytes copiados.
pub fn copy_dir_recursive(src: &Path, dst: &Path) -> AppResult<u64> {
    if !src.is_dir() {
        return Err(AppError::invalid(format!(
            "Origem não é uma pasta: {}",
            src.display()
        )));
    }
    fs::create_dir_all(dst)?;
    let mut bytes = 0u64;
    for entry in WalkDir::new(src).follow_links(false) {
        let entry = entry?;
        let rel = entry.path().strip_prefix(src).unwrap_or(entry.path());
        let target = dst.join(rel);
        let ft = entry.file_type();
        if ft.is_dir() {
            fs::create_dir_all(&target)?;
        } else if ft.is_file() {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            let n = fs::copy(entry.path(), &target).map_err(|e| {
                AppError::io(
                    format!("Falha ao copiar '{}' para '{}'", entry.path().display(), target.display()),
                    e,
                )
            })?;
            bytes = bytes.saturating_add(n);
        } else {
            return Err(AppError::new(
                "unsupported_entry",
                format!(
                    "A pasta contém uma entrada especial/symlink que não é suportada na cópia de segurança: {}",
                    entry.path().display()
                ),
            ));
        }
    }
    Ok(bytes)
}

/// Move uma pasta para outra localização, com fallback de cópia+remoção entre volumes.
pub fn move_dir(src: &Path, dst: &Path) -> AppResult<()> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    if dst.exists() {
        return Err(AppError::new(
            "destination_exists",
            format!("O destino já existe: {}", dst.display()),
        ));
    }
    match fs::rename(src, dst) {
        Ok(()) => Ok(()),
        Err(_) => {
            copy_dir_recursive(src, dst)?;
            fs::remove_dir_all(src).map_err(|e| {
                AppError::io(
                    format!("Cópia concluída mas não foi possível remover '{}'", src.display()),
                    e,
                )
            })?;
            Ok(())
        }
    }
}

fn write_probe(dir: &Path, prefix: &str) -> bool {
    if !dir.is_dir() {
        return false;
    }
    let probe = dir.join(format!(".wbh-{prefix}-{}", uuid::Uuid::new_v4().simple()));
    match fs::OpenOptions::new().write(true).create_new(true).open(&probe) {
        Ok(_) => {
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

pub fn preflight(target: &TargetConfig, vault: &Path) -> JunctionPreflightReport {
    let mut checks = Vec::new();
    checks.push(JunctionCheck {
        label: format!("Suporte da plataforma ({})", platform_kind()),
        ok: platform_supported(),
        detail: if cfg!(windows) {
            "Windows: serão criadas NTFS Junctions (não requerem privilégios de administrador em NTFS).".to_string()
        } else {
            "macOS/Linux: serão criados symlinks de diretório; podem ser necessárias permissões adicionais.".to_string()
        },
    });
    checks.push(JunctionCheck {
        label: "Pasta do cofre escrevível".to_string(),
        ok: write_probe(vault, "vault-probe"),
        detail: format!("Cofre: {}", vault.display()),
    });
    let has_dir_paths = !target.state_paths.is_empty();
    checks.push(JunctionCheck {
        label: "Raios de estado configurados".to_string(),
        ok: has_dir_paths,
        detail: if has_dir_paths {
            format!("{} raiz(es) de estado configurada(s).", target.state_paths.len())
        } else {
            "Configure pelo menos uma pasta de estado nas Definições.".to_string()
        },
    });
    let active_ok = target
        .active_profile_id
        .as_deref()
        .and_then(|id| target.profile(id))
        .is_some();
    checks.push(JunctionCheck {
        label: "Conta ativa identificada".to_string(),
        ok: active_ok,
        detail: if active_ok {
            "A conta ativa será movida para o cofre e ligada por Junction.".to_string()
        } else {
            "Capture ou selecione uma conta ativa antes de ativar o modo Junction.".to_string()
        },
    });

    for root in &target.state_paths {
        let path = Path::new(&root.path);
        let label = if root.label.trim().is_empty() {
            root.path.clone()
        } else {
            root.label.clone()
        };
        if root.kind != PathKind::Dir {
            checks.push(JunctionCheck {
                label: format!("{label}: tipo de raiz"),
                ok: false,
                detail: "O modo Junction só suporta pastas de estado (não ficheiros individuais).".to_string(),
            });
            continue;
        }
        let exists = path.exists();
        let is_dir = path.is_dir();
        let is_link_now = is_link(path);
        checks.push(JunctionCheck {
            label: format!("{label}: pasta original"),
            ok: (!exists || is_dir) && !is_link_now,
            detail: if is_link_now {
                format!("'{}' já é uma junction/symlink.", path.display())
            } else if exists && !is_dir {
                format!("'{}' existe mas não é uma pasta.", path.display())
            } else if exists {
                format!("Pasta existente: {}", path.display())
            } else {
                format!("A pasta ainda não existe; será criada vazia e ligada ao cofre: {}", path.display())
            },
        });
        if let Some(parent) = path.parent() {
            checks.push(JunctionCheck {
                label: format!("{label}: permissão na pasta-mãe"),
                ok: write_probe(parent, "parent-probe"),
                detail: format!("Escrita necessária em {}", parent.display()),
            });
        }
        if exists && is_dir {
            checks.push(JunctionCheck {
                label: format!("{label}: permissão na pasta de estado"),
                ok: write_probe(path, "root-probe"),
                detail: "Leitura/escrita e movimentação da pasta original para o cofre.".to_string(),
            });
        }
    }

    JunctionPreflightReport {
        ok: checks.iter().all(|c| c.ok),
        platform_supported: platform_supported(),
        checks,
    }
}
