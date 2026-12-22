use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use globset::{Glob, GlobSet, GlobSetBuilder};
use walkdir::WalkDir;

use crate::Error;

#[derive(Debug, Clone)]
pub struct FileEntry {
    pub path: PathBuf,
    pub size: u64,
    pub modified: Option<SystemTime>,
}

#[derive(Debug, Clone)]
pub struct ScanOptions {
    pub min_size: u64,
    /// Cada glob se prueba contra la ruta completa y contra el nombre.
    pub excludes: Vec<String>,
    pub follow_symlinks: bool,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            min_size: 1,
            excludes: Vec::new(),
            follow_symlinks: false,
        }
    }
}

#[derive(Debug, Default)]
pub struct ScanResult {
    pub files: Vec<FileEntry>,
    pub warnings: Vec<String>,
}

fn build_globs(patterns: &[String]) -> Result<GlobSet, Error> {
    let mut b = GlobSetBuilder::new();
    for p in patterns {
        let g = Glob::new(p).map_err(|source| Error::InvalidGlob {
            pattern: p.clone(),
            source,
        })?;
        b.add(g);
    }
    b.build().map_err(|source| Error::InvalidGlob {
        pattern: patterns.join(", "),
        source,
    })
}

/// Los errores de lectura (permiso denegado, etc.) pasan a `warnings`. Si varias
/// raíces se solapan, cada archivo sale una sola vez (si no, un archivo contaría
/// como duplicado de sí mismo).
pub fn scan(roots: &[PathBuf], opts: &ScanOptions) -> Result<ScanResult, Error> {
    let globs = build_globs(&opts.excludes)?;
    let mut result = ScanResult::default();
    let mut seen: HashSet<PathBuf> = HashSet::new();

    for root in roots {
        if !root.exists() {
            return Err(Error::BadRoot(root.clone()));
        }
        let walker = WalkDir::new(root)
            .follow_links(opts.follow_symlinks)
            .into_iter()
            .filter_entry(|e| {
                e.depth() == 0 || !(globs.is_match(e.path()) || globs.is_match(e.file_name()))
            });
        for entry in walker {
            let entry = match entry {
                Ok(e) => e,
                Err(err) => {
                    result.warnings.push(format!("no se pudo leer: {err}"));
                    continue;
                }
            };
            // sin follow_links, un enlace simbólico no cuenta como `is_file()`
            if !entry.file_type().is_file() {
                continue;
            }
            let meta = match entry.metadata() {
                Ok(m) => m,
                Err(err) => {
                    result.warnings.push(format!(
                        "sin metadatos de {}: {err}",
                        entry.path().display()
                    ));
                    continue;
                }
            };
            if meta.len() < opts.min_size {
                continue;
            }
            let key = canonical_key(entry.path());
            if !seen.insert(key) {
                continue;
            }
            result.files.push(FileEntry {
                path: entry.into_path(),
                size: meta.len(),
                modified: meta.modified().ok(),
            });
        }
    }
    Ok(result)
}

fn canonical_key(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn names(r: &ScanResult) -> Vec<String> {
        let mut v: Vec<String> = r
            .files
            .iter()
            .map(|f| f.path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn escanea_recursivamente_y_respeta_min_size() {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir(d.path().join("sub")).unwrap();
        fs::write(d.path().join("a.txt"), "hola").unwrap();
        fs::write(d.path().join("sub/b.txt"), "mundo!").unwrap();
        fs::write(d.path().join("vacio"), "").unwrap();

        let r = scan(&[d.path().to_path_buf()], &ScanOptions::default()).unwrap();
        assert_eq!(names(&r), ["a.txt", "b.txt"]);

        let opts = ScanOptions {
            min_size: 5,
            ..Default::default()
        };
        let r = scan(&[d.path().to_path_buf()], &opts).unwrap();
        assert_eq!(names(&r), ["b.txt"]);

        let opts = ScanOptions {
            min_size: 0,
            ..Default::default()
        };
        let r = scan(&[d.path().to_path_buf()], &opts).unwrap();
        assert_eq!(names(&r), ["a.txt", "b.txt", "vacio"]);
    }

    #[test]
    fn excluye_por_glob() {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir(d.path().join("node_modules")).unwrap();
        fs::write(d.path().join("node_modules/x.js"), "x").unwrap();
        fs::write(d.path().join("a.log"), "a").unwrap();
        fs::write(d.path().join("a.txt"), "a").unwrap();
        let opts = ScanOptions {
            excludes: vec!["*.log".into(), "node_modules".into()],
            ..Default::default()
        };
        let r = scan(&[d.path().to_path_buf()], &opts).unwrap();
        assert_eq!(names(&r), ["a.txt"]);
    }

    #[test]
    fn raices_solapadas_no_duplican_archivos() {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir(d.path().join("sub")).unwrap();
        fs::write(d.path().join("sub/a.txt"), "a").unwrap();
        let roots = [d.path().to_path_buf(), d.path().join("sub")];
        let r = scan(&roots, &ScanOptions::default()).unwrap();
        assert_eq!(r.files.len(), 1);
    }

    #[test]
    fn ruta_inexistente_es_error() {
        let r = scan(&[PathBuf::from("no/existe/jamas")], &ScanOptions::default());
        assert!(matches!(r, Err(Error::BadRoot(_))));
    }

    #[test]
    fn glob_invalido_es_error() {
        let opts = ScanOptions {
            excludes: vec!["[".into()],
            ..Default::default()
        };
        assert!(matches!(
            scan(&[PathBuf::from(".")], &opts),
            Err(Error::InvalidGlob { .. })
        ));
    }
}
