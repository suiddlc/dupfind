use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;

use indicatif::ProgressBar;
use rayon::prelude::*;

use crate::scan::FileEntry;

pub const PARTIAL_BYTES: u64 = 64 * 1024;

type Digest = [u8; 32];

#[derive(Debug, Clone)]
pub struct DupGroup {
    pub size: u64,
    pub hash: String,
    pub files: Vec<FileEntry>,
}

impl DupGroup {
    pub fn reclaimable(&self) -> u64 {
        self.size * (self.files.len() as u64 - 1)
    }
}

#[derive(Debug, Default)]
pub struct FindResult {
    pub groups: Vec<DupGroup>,
    pub warnings: Vec<String>,
}

pub fn partial_hash(path: &Path) -> std::io::Result<Digest> {
    let file = File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    hasher.update_reader(file.take(PARTIAL_BYTES))?;
    Ok(*hasher.finalize().as_bytes())
}

pub fn full_hash(path: &Path) -> std::io::Result<Digest> {
    let file = File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    hasher.update_reader(file)?;
    Ok(*hasher.finalize().as_bytes())
}

fn to_hex(d: &Digest) -> String {
    blake3::Hash::from_bytes(*d).to_hex().to_string()
}

fn keep_multiples<K: std::hash::Hash + Eq>(items: Vec<(K, FileEntry)>) -> Vec<(K, Vec<FileEntry>)> {
    let mut map: HashMap<K, Vec<FileEntry>> = HashMap::new();
    for (k, f) in items {
        map.entry(k).or_default().push(f);
    }
    map.into_iter().filter(|(_, v)| v.len() > 1).collect()
}

/// Los archivos que no se pueden leer se descartan y quedan como aviso.
fn hash_parallel(
    files: Vec<FileEntry>,
    hash_fn: fn(&Path) -> std::io::Result<Digest>,
    progress: &ProgressBar,
    warnings: &mut Vec<String>,
) -> Vec<(Digest, FileEntry)> {
    let results: Vec<_> = files
        .into_par_iter()
        .map(|f| {
            let r = hash_fn(&f.path);
            progress.inc(1);
            (f, r)
        })
        .collect();
    let mut ok = Vec::with_capacity(results.len());
    for (f, r) in results {
        match r {
            Ok(d) => ok.push((d, f)),
            Err(e) => warnings.push(format!("se ignora {}: {e}", f.path.display())),
        }
    }
    ok
}

/// Tamaño → hash de los primeros 64 KiB → hash completo. Si el archivo cabe
/// entero en 64 KiB, el hash parcial ya es el completo y no se repite.
pub fn find_duplicates(files: Vec<FileEntry>, progress: &ProgressBar) -> FindResult {
    let mut out = FindResult::default();

    let by_size = keep_multiples(files.into_iter().map(|f| (f.size, f)).collect());

    let candidates: Vec<FileEntry> = by_size.into_iter().flat_map(|(_, v)| v).collect();
    progress.set_message("hash parcial");
    progress.set_length(candidates.len() as u64);
    progress.set_position(0);
    let hashed = hash_parallel(candidates, partial_hash, progress, &mut out.warnings);
    let by_partial = keep_multiples(hashed.into_iter().map(|(d, f)| ((f.size, d), f)).collect());

    let mut finished: Vec<(Digest, Vec<FileEntry>)> = Vec::new();
    let mut to_full: Vec<FileEntry> = Vec::new();
    for ((size, digest), group) in by_partial {
        if size <= PARTIAL_BYTES {
            finished.push((digest, group));
        } else {
            to_full.extend(group);
        }
    }
    progress.set_message("hash completo");
    progress.set_length(to_full.len() as u64);
    progress.set_position(0);
    let hashed = hash_parallel(to_full, full_hash, progress, &mut out.warnings);
    for ((_, d), group) in
        keep_multiples(hashed.into_iter().map(|(d, f)| ((f.size, d), f)).collect())
    {
        finished.push((d, group));
    }
    progress.finish_and_clear();

    out.groups = finished
        .into_iter()
        .map(|(digest, mut files)| {
            files.sort_by(|a, b| a.path.cmp(&b.path));
            DupGroup {
                size: files[0].size,
                hash: to_hex(&digest),
                files,
            }
        })
        .collect();
    out.groups.sort_by(|a, b| {
        b.size
            .cmp(&a.size)
            .then_with(|| a.files[0].path.cmp(&b.files[0].path))
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::{scan, ScanOptions};
    use std::fs;

    fn find(dir: &Path, min_size: u64) -> FindResult {
        let opts = ScanOptions {
            min_size,
            ..Default::default()
        };
        let r = scan(&[dir.to_path_buf()], &opts).unwrap();
        find_duplicates(r.files, &ProgressBar::hidden())
    }

    #[test]
    fn agrupa_duplicados_exactos() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("a"), "mismo contenido").unwrap();
        fs::write(d.path().join("b"), "mismo contenido").unwrap();
        fs::write(d.path().join("c"), "otro contenido!").unwrap();
        let r = find(d.path(), 1);
        assert_eq!(r.groups.len(), 1);
        assert_eq!(r.groups[0].files.len(), 2);
        assert_eq!(r.groups[0].reclaimable(), 15);
    }

    #[test]
    fn mismo_tamano_distinto_contenido_no_es_duplicado() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("a"), "aaaa").unwrap();
        fs::write(d.path().join("b"), "bbbb").unwrap();
        assert!(find(d.path(), 1).groups.is_empty());
    }

    #[test]
    fn detecta_diferencia_despues_de_los_primeros_64_kib() {
        let d = tempfile::tempdir().unwrap();
        let mut a = vec![7u8; 200_000];
        let mut b = a.clone();
        let mut c = a.clone();
        a[150_000] = 1;
        b[150_000] = 2;
        c[150_000] = 1;
        fs::write(d.path().join("a"), &a).unwrap();
        fs::write(d.path().join("b"), &b).unwrap();
        fs::write(d.path().join("c"), &c).unwrap();
        assert_eq!(
            partial_hash(&d.path().join("a")).unwrap(),
            partial_hash(&d.path().join("b")).unwrap()
        );
        let r = find(d.path(), 1);
        assert_eq!(r.groups.len(), 1);
        let names: Vec<_> = r.groups[0]
            .files
            .iter()
            .map(|f| f.path.file_name().unwrap().to_str().unwrap())
            .collect();
        assert_eq!(names, ["a", "c"]);
    }

    #[test]
    fn archivos_vacios_solo_con_min_size_cero() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("a"), "").unwrap();
        fs::write(d.path().join("b"), "").unwrap();
        assert!(find(d.path(), 1).groups.is_empty());
        let r = find(d.path(), 0);
        assert_eq!(r.groups.len(), 1);
        assert_eq!(r.groups[0].size, 0);
    }

    #[test]
    fn rutas_con_espacios_y_tildes() {
        let d = tempfile::tempdir().unwrap();
        let sub = d.path().join("carpeta ñandú á");
        fs::create_dir(&sub).unwrap();
        fs::write(sub.join("canción 1.txt"), "contenido").unwrap();
        fs::write(d.path().join("copia de canción.txt"), "contenido").unwrap();
        let r = find(d.path(), 1);
        assert_eq!(r.groups.len(), 1);
        assert_eq!(r.groups[0].files.len(), 2);
    }

    #[test]
    fn archivo_ilegible_se_descarta_con_aviso() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("a"), "xx").unwrap();
        fs::write(d.path().join("b"), "xx").unwrap();
        let r = scan(&[d.path().to_path_buf()], &ScanOptions::default()).unwrap();
        let mut files = r.files;
        fs::remove_file(d.path().join("b")).unwrap(); // borrado después del escaneo
        files.sort_by(|x, y| x.path.cmp(&y.path));
        let r = find_duplicates(files, &ProgressBar::hidden());
        assert!(r.groups.is_empty());
        assert_eq!(r.warnings.len(), 1);
    }
}
