//! Utilitários de caminhos específicos da plataforma.

use std::path::{Path, PathBuf};

/// No Windows, devolve um caminho absoluto no formato estendido (`\\?\` ou
/// `\\?\UNC\...`), permitindo operações em caminhos acima de `MAX_PATH` (260).
/// Caminhos relativos, já estendidos ou de outras plataformas ficam inalterados.
pub fn long_path(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let s = path.to_string_lossy();
        if s.starts_with(r"\\?\") || s.starts_with(r"\\.\") {
            return path.to_path_buf();
        }
        let bytes = s.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            let mut out = String::with_capacity(s.len() + 4);
            out.push_str(r"\\?\");
            for ch in s.chars() {
                out.push(if ch == '/' { '\\' } else { ch });
            }
            return PathBuf::from(out);
        }
        if let Some(rest) = s.strip_prefix(r"\\") {
            let mut out = String::with_capacity(s.len() + 8);
            out.push_str(r"\\?\UNC\");
            for ch in rest.chars() {
                out.push(if ch == '/' { '\\' } else { ch });
            }
            return PathBuf::from(out);
        }
    }
    path.to_path_buf()
}
