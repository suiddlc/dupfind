//! Genera un conjunto de prueba con semilla fija y compara dupfind con una variante
//! que salta el hash parcial (hash completo de todo lo que comparta tamaño).
//!
//! cargo run --release --example bench -- <carpeta_nueva> [n_archivos] [repeticiones]
//!
//! La carpeta no debe existir; se crea y se borra al terminar.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use dupfind::hash::{find_duplicates, full_hash};
use dupfind::scan::{scan, FileEntry, ScanOptions};
use indicatif::ProgressBar;
use rayon::prelude::*;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

fn content(seed: u64, size: usize) -> Vec<u8> {
    let mut r = Rng(seed | 1);
    let mut v = Vec::with_capacity(size + 8);
    while v.len() < size {
        v.extend_from_slice(&r.next().to_le_bytes());
    }
    v.truncate(size);
    v
}

fn generate(root: &Path, n: usize) -> (usize, u64) {
    const SIZES: [usize; 6] = [1 << 10, 4 << 10, 16 << 10, 64 << 10, 128 << 10, 512 << 10];
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut made: Vec<(u64, usize)> = Vec::new();
    let mut total = 0u64;
    for i in 0..n {
        let dir = root.join(format!("d{:03}", i % 100));
        fs::create_dir_all(&dir).unwrap();
        let kind = rng.next() % 100;
        let (seed, size, tweak) = if kind < 60 || made.is_empty() {
            (rng.next(), SIZES[(rng.next() % 6) as usize], false) // único
        } else {
            let (s, z) = made[(rng.next() as usize) % made.len()];
            (s, z, kind >= 85) // 25 % copia exacta, 15 % mismo tamaño y mismo inicio
        };
        let mut data = content(seed, size);
        if tweak {
            let last = data.len() - 1;
            data[last] ^= 0xFF;
        }
        if !tweak {
            made.push((seed, size));
        }
        total += size as u64;
        fs::write(dir.join(format!("f{i:06}.bin")), data).unwrap();
    }
    (n, total)
}

fn median(mut v: Vec<Duration>) -> Duration {
    v.sort();
    v[v.len() / 2]
}

fn naive(files: Vec<FileEntry>) -> usize {
    let mut by_size: HashMap<u64, Vec<FileEntry>> = HashMap::new();
    for f in files {
        by_size.entry(f.size).or_default().push(f);
    }
    let cands: Vec<FileEntry> = by_size
        .into_values()
        .filter(|v| v.len() > 1)
        .flatten()
        .collect();
    let hashed: Vec<_> = cands
        .into_par_iter()
        .filter_map(|f| full_hash(&f.path).ok().map(|h| (h, f.size)))
        .collect();
    let mut groups: HashMap<_, usize> = HashMap::new();
    for k in hashed {
        *groups.entry(k).or_default() += 1;
    }
    groups.values().filter(|&&c| c > 1).count()
}

fn main() {
    let mut args = std::env::args().skip(1);
    let root: PathBuf = args.next().expect("indica una carpeta nueva").into();
    let n: usize = args.next().map_or(10_000, |s| s.parse().unwrap());
    let reps: usize = args.next().map_or(5, |s| s.parse().unwrap());
    assert!(
        !root.exists(),
        "{} ya existe; usa una carpeta nueva",
        root.display()
    );

    println!("Generando {n} archivos en {} …", root.display());
    let t = Instant::now();
    let (files, bytes) = generate(&root, n);
    println!(
        "Generado: {files} archivos, {:.2} GiB, en {:.1?}\n",
        bytes as f64 / (1u64 << 30) as f64,
        t.elapsed()
    );

    let all = std::thread::available_parallelism().map_or(1, |n| n.get());
    let opts = ScanOptions::default();
    let mut groups_found = 0;
    println!("| Variante | Hilos | Escaneo (mediana) | Duplicados (mediana) | Total |");
    println!("|---|---|---|---|---|");
    for threads in [1, all] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        for variant in ["dupfind (por etapas)", "ingenua (hash completo)"] {
            let (mut scans, mut finds) = (Vec::new(), Vec::new());
            for _ in 0..reps {
                let t = Instant::now();
                let r = scan(std::slice::from_ref(&root), &opts).unwrap();
                scans.push(t.elapsed());
                let t = Instant::now();
                groups_found = pool.install(|| {
                    if variant.starts_with("dupfind") {
                        find_duplicates(r.files, &ProgressBar::hidden())
                            .groups
                            .len()
                    } else {
                        naive(r.files)
                    }
                });
                finds.push(t.elapsed());
            }
            let (s, f) = (median(scans), median(finds));
            println!(
                "| {variant} | {threads} | {s:.2?} | {f:.2?} | {:.2?} |",
                s + f
            );
            println!("<!-- grupos: {groups_found} -->");
        }
    }
    fs::remove_dir_all(&root).unwrap();
    println!("\nRepeticiones por celda: {reps} (caché del sistema caliente).");
}
