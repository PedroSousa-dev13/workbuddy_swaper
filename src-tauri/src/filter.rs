use crate::error::{AppError, AppResult};
use crate::models::{FilterStats, PathKind, RootFilterStats, StatePath};
use globset::{GlobBuilder, GlobMatcher};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;
use walkdir::WalkDir;

#[derive(Debug, Clone)]
pub struct ManagedFile {
    pub rel: String,
    pub abs: PathBuf,
    pub size: u64,
    pub mtime_ns: i128,
}

#[derive(Debug, Clone)]
struct CompiledPattern {
    matcher: GlobMatcher,
    has_slash: bool,
}

#[derive(Debug, Clone)]
pub struct PathFilter {
    includes: Vec<CompiledPattern>,
    excludes: Vec<CompiledPattern>,
}

fn compile_patterns(patterns: &[String], kind: &str) -> AppResult<Vec<CompiledPattern>> {
    let mut out = Vec::new();
    for raw in patterns {
        let mut p = raw.trim().replace('\\', "/");
        if p.is_empty() {
            continue;
        }
        while let Some(rest) = p.strip_prefix("./") {
            p = rest.to_string();
        }
        let p = p.trim_start_matches('/').trim_end_matches('/').to_string();
        if p.is_empty() {
            continue;
        }
        let has_slash = p.contains('/');
        let glob = GlobBuilder::new(&p)
            .case_insensitive(cfg!(windows))
            .literal_separator(true)
            .backslash_escape(false)
            .build()
            .map_err(|e| {
                AppError::invalid(format!(
                    "Padrão {kind} inválido '{raw}': {e}"
                ))
            })?;
        out.push(CompiledPattern {
            matcher: glob.compile_matcher(),
            has_slash,
        });
    }
    Ok(out)
}

impl PathFilter {
    pub fn new(includes: &[String], excludes: &[String]) -> AppResult<Self> {
        Ok(Self {
            includes: compile_patterns(includes, "de inclusão")?,
            excludes: compile_patterns(excludes, "de exclusão")?,
        })
    }

    fn any_match(patterns: &[CompiledPattern], rel: &str) -> bool {
        let rel_norm = rel.replace('\\', "/");
        let comps: Vec<&str> = rel_norm.split('/').filter(|c| !c.is_empty()).collect();
        if comps.is_empty() {
            return false;
        }
        let mut prefixes: Vec<String> = Vec::with_capacity(comps.len());
        let mut prefix = String::new();
        for c in &comps {
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(c);
            prefixes.push(prefix.clone());
        }
        for cp in patterns {
            if cp.has_slash {
                for prefix in &prefixes {
                    if cp.matcher.is_match(prefix) {
                        return true;
                    }
                }
            } else {
                for c in &comps {
                    if cp.matcher.is_match(c) {
                        return true;
                    }
                }
            }
        }
        false
    }

    pub fn matches_excludes(&self, rel: &str) -> bool {
        Self::any_match(&self.excludes, rel)
    }

    pub fn matches_includes(&self, rel: &str) -> bool {
        self.includes.is_empty() || Self::any_match(&self.includes, rel)
    }

    pub fn is_included(&self, rel: &str) -> bool {
        self.matches_includes(rel) && !self.matches_excludes(rel)
    }

    pub fn has_includes(&self) -> bool {
        !self.includes.is_empty()
    }
}

pub fn rel_from_root(root: &Path, path: &Path) -> String {
    match path.strip_prefix(root) {
        Ok(rel) => rel
            .components()
            .filter_map(|c| match c {
                Component::Normal(v) => Some(v.to_string_lossy().to_string()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("/"),
        Err(_) => path
            .file_name()
            .map(|v| v.to_string_lossy().to_string())
            .unwrap_or_default(),
    }
}

fn mtime_ns(meta: &fs::Metadata) -> i128 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as i128)
        .unwrap_or(0)
}

fn managed_file_for(root: &Path, path: &Path, rel: String) -> Option<ManagedFile> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.file_type().is_file() {
        return None;
    }
    let _ = root;
    Some(ManagedFile {
        rel,
        abs: path.to_path_buf(),
        size: meta.len(),
        mtime_ns: mtime_ns(&meta),
    })
}

/// Lista os ficheiros geridos (incluídos e não excluídos) de uma raiz de estado.
pub fn collect_managed(root: &StatePath, filter: &PathFilter) -> AppResult<Vec<ManagedFile>> {
    let root_path = PathBuf::from(&root.path);
    let mut out = Vec::new();
    match root.kind {
        PathKind::File => {
            if root_path.is_file() {
                let rel = root_path
                    .file_name()
                    .map(|v| v.to_string_lossy().to_string())
                    .unwrap_or_else(|| "state".to_string());
                if filter.is_included(&rel) {
                    if let Some(mf) = managed_file_for(&root_path, &root_path, rel) {
                        out.push(mf);
                    }
                }
            }
        }
        PathKind::Dir => {
            if root_path.is_dir() {
                let walker = WalkDir::new(&root_path)
                    .follow_links(false)
                    .into_iter()
                    .filter_entry(|e| {
                        if e.depth() == 0 {
                            return true;
                        }
                        if e.file_type().is_dir() {
                            let rel = rel_from_root(&root_path, e.path());
                            !filter.matches_excludes(&rel)
                        } else {
                            true
                        }
                    });
                for entry in walker {
                    let entry = match entry {
                        Ok(e) => e,
                        Err(_) => continue,
                    };
                    if entry.depth() == 0 || !entry.file_type().is_file() {
                        continue;
                    }
                    let rel = rel_from_root(&root_path, entry.path());
                    if rel.is_empty() || !filter.is_included(&rel) {
                        continue;
                    }
                    if let Some(mf) = managed_file_for(&root_path, entry.path(), rel) {
                        out.push(mf);
                    }
                }
            }
        }
    }
    out.sort_by(|a, b| a.rel.cmp(&b.rel));
    Ok(out)
}

/// Assinatura canónica (SHA-256) baseada em caminho, tamanho e mtime de cada ficheiro gerido.
pub fn signature_from_roots(root_files: &[(String, Vec<ManagedFile>)]) -> String {
    let mut hasher = Sha256::new();
    let mut sorted: Vec<&(String, Vec<ManagedFile>)> = root_files.iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    for (root_id, files) in sorted {
        let mut files_sorted: Vec<&ManagedFile> = files.iter().collect();
        files_sorted.sort_by(|a, b| a.rel.cmp(&b.rel));
        for f in files_sorted {
            hasher.update(root_id.as_bytes());
            hasher.update([0u8]);
            hasher.update(f.rel.as_bytes());
            hasher.update([0u8]);
            hasher.update(f.size.to_le_bytes());
            hasher.update([0u8]);
            hasher.update(f.mtime_ns.to_le_bytes());
            hasher.update(b"\n");
        }
    }
    hex::encode(hasher.finalize())
}

pub fn signature_for_sources(
    sources: &[(String, StatePath)],
    filter: &PathFilter,
) -> AppResult<String> {
    let mut all: Vec<(String, Vec<ManagedFile>)> = Vec::new();
    for (root_id, state_path) in sources {
        let files = collect_managed(state_path, filter)?;
        all.push((root_id.clone(), files));
    }
    Ok(signature_from_roots(&all))
}

pub fn dir_size(path: &Path) -> u64 {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(_) => return 0,
    };
    if meta.file_type().is_symlink() {
        return 0;
    }
    if meta.is_file() {
        return meta.len();
    }
    if !meta.is_dir() {
        return 0;
    }
    let mut total: u64 = 0;
    for entry in WalkDir::new(path).follow_links(false).into_iter().filter_map(|e| e.ok()) {
        if entry.depth() == 0 {
            continue;
        }
        if entry.file_type().is_file() {
            if let Ok(m) = entry.metadata() {
                total = total.saturating_add(m.len());
            }
        }
    }
    total
}

fn count_files_and_bytes_in_dir(path: &Path) -> (u64, u64) {
    let mut files = 0u64;
    let mut bytes = 0u64;
    for entry in WalkDir::new(path).follow_links(false).into_iter().filter_map(|e| e.ok()) {
        if entry.file_type().is_file() {
            if let Ok(m) = entry.metadata() {
                files += 1;
                bytes = bytes.saturating_add(m.len());
            }
        }
    }
    (files, bytes)
}

fn stats_for_root(
    root: &StatePath,
    filter: &PathFilter,
) -> (RootFilterStats, u64, u64) {
    let path = Path::new(&root.path);
    let mut files_total = 0u64;
    let mut files_included = 0u64;
    let mut total_bytes = 0u64;
    let mut included_bytes = 0u64;
    let mut excluded_by_rules = 0u64;

    let mut consider = |_abs: &Path, rel: &str, size: u64| {
        files_total += 1;
        total_bytes = total_bytes.saturating_add(size);
        if filter.matches_excludes(rel) {
            excluded_by_rules = excluded_by_rules.saturating_add(size);
        } else if filter.matches_includes(rel) {
            files_included += 1;
            included_bytes = included_bytes.saturating_add(size);
        }
    };

    match root.kind {
        PathKind::File => {
            if let Ok(meta) = fs::symlink_metadata(path) {
                if meta.file_type().is_file() {
                    let rel = path
                        .file_name()
                        .map(|v| v.to_string_lossy().to_string())
                        .unwrap_or_else(|| "state".to_string());
                    consider(path, &rel, meta.len());
                }
            }
        }
        PathKind::Dir => {
            if path.is_dir() {
                for entry in WalkDir::new(path).follow_links(false).into_iter().filter_map(|e| e.ok()) {
                    if entry.depth() == 0 || !entry.file_type().is_file() {
                        continue;
                    }
                    let rel = rel_from_root(path, entry.path());
                    if let Ok(meta) = entry.metadata() {
                        consider(entry.path(), &rel, meta.len());
                    }
                }
            }
        }
    }

    (
        RootFilterStats {
            root_id: root.id.clone(),
            label: root.label.clone(),
            path: root.path.clone(),
            total_bytes,
            included_bytes,
            files_total,
            files_included,
        },
        excluded_by_rules,
        included_bytes,
    )
}

pub fn filter_stats(target_roots: &[StatePath], includes: &[String], excludes: &[String]) -> AppResult<FilterStats> {
    let filter = PathFilter::new(includes, excludes)?;
    let mut stats = FilterStats {
        total_bytes: 0,
        included_bytes: 0,
        excluded_bytes: 0,
        excluded_by_rules_bytes: 0,
        files_total: 0,
        files_included: 0,
        roots: Vec::new(),
    };
    for root in target_roots {
        let (rs, rules_bytes, _inc) = stats_for_root(root, &filter);
        stats.total_bytes = stats.total_bytes.saturating_add(rs.total_bytes);
        stats.included_bytes = stats.included_bytes.saturating_add(rs.included_bytes);
        stats.excluded_by_rules_bytes = stats.excluded_by_rules_bytes.saturating_add(rules_bytes);
        stats.files_total = stats.files_total.saturating_add(rs.files_total);
        stats.files_included = stats.files_included.saturating_add(rs.files_included);
        stats.roots.push(rs);
    }
    stats.excluded_bytes = stats.total_bytes.saturating_sub(stats.included_bytes);
    Ok(stats)
}

/// Valida e converte um caminho relativo de manifesto (sempre com `/`) num PathBuf seguro.
pub fn safe_rel_path(rel: &str) -> Option<PathBuf> {
    if rel.is_empty() || rel.starts_with('/') || rel.starts_with('\\') || rel.contains('\\') {
        return None;
    }
    let mut out = PathBuf::new();
    for part in rel.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return None;
        }
        if part.contains(':') {
            return None;
        }
        out.push(part);
    }
    if out.as_os_str().is_empty() {
        None
    } else {
        Some(out)
    }
}

pub fn file_count_and_bytes_for_candidate(path: &Path) -> (u64, u64) {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() => (1, m.len()),
        Ok(m) if m.is_dir() => count_files_and_bytes_in_dir(path),
        _ => (0, 0),
    }
}

pub fn modified_ms(path: &Path) -> Option<i64> {
    let meta = fs::symlink_metadata(path).ok()?;
    let modified = meta.modified().ok()?;
    match modified.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_millis()).ok(),
        Err(e) => Some(-(i64::try_from(e.duration().as_millis()).unwrap_or(0))),
    }
}
