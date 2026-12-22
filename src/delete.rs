use std::io::{self, BufRead, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use clap::ValueEnum;

use crate::hash::{full_hash, DupGroup};
use crate::report::human_size;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Keep {
    /// La modificada hace más tiempo.
    Oldest,
    /// La modificada más recientemente.
    Newest,
    /// La de ruta más corta (empata por orden alfabético).
    ShortestPath,
}

#[derive(Debug, Clone, Copy)]
pub struct DeleteOptions {
    pub keep: Keep,
    pub trash: bool,
    pub dry_run: bool,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Summary {
    /// En `--dry-run` cuenta los que se eliminarían.
    pub deleted: u64,
    pub freed_bytes: u64,
    pub skipped_groups: u64,
    pub errors: Vec<String>,
}

pub fn choose_keep(group: &DupGroup, keep: Keep) -> usize {
    let files = &group.files;
    let by_path = |a: usize, b: usize| files[a].path.cmp(&files[b].path);
    // Sin fecha conocida, un archivo cuenta como el más reciente para `Oldest`.
    let now = SystemTime::now();
    let oldest_key = |i: usize| files[i].modified.unwrap_or(now);
    let newest_key = |i: usize| files[i].modified.unwrap_or(UNIX_EPOCH);
    let best = (0..files.len()).min_by(|&a, &b| match keep {
        Keep::Oldest => oldest_key(a)
            .cmp(&oldest_key(b))
            .then_with(|| by_path(a, b)),
        Keep::Newest => newest_key(b)
            .cmp(&newest_key(a))
            .then_with(|| by_path(a, b)),
        Keep::ShortestPath => files[a]
            .path
            .as_os_str()
            .len()
            .cmp(&files[b].path.as_os_str().len())
            .then_with(|| by_path(a, b)),
    });
    best.unwrap_or(0)
}

enum Answer {
    Yes,
    No,
    Quit,
}

fn ask<R: BufRead, W: Write>(input: &mut R, out: &mut W, n: usize) -> io::Result<Answer> {
    write!(
        out,
        "¿Eliminar {n} archivo(s) de este grupo? [s/N/q=salir] "
    )?;
    out.flush()?;
    let mut line = String::new();
    if input.read_line(&mut line)? == 0 {
        writeln!(out)?;
        return Ok(Answer::Quit);
    }
    Ok(match line.trim().to_lowercase().as_str() {
        "s" | "si" | "sí" | "y" | "yes" => Answer::Yes,
        "q" | "salir" => Answer::Quit,
        _ => Answer::No,
    })
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

fn remove(path: &Path, trash: bool) -> Result<(), String> {
    if trash {
        trash::delete(path).map_err(|e| e.to_string())
    } else {
        std::fs::remove_file(path).map_err(|e| e.to_string())
    }
}

/// Antes de borrar cada archivo se recalcula su hash y se compara con el de la
/// copia que se conserva: si algo cambió desde el escaneo, se omite.
pub fn run_delete<R: BufRead, W: Write>(
    groups: &[DupGroup],
    opts: &DeleteOptions,
    input: &mut R,
    out: &mut W,
) -> io::Result<Summary> {
    let mut summary = Summary::default();

    for (gi, g) in groups.iter().enumerate() {
        let keep_idx = choose_keep(g, opts.keep);
        let keeper = &g.files[keep_idx];
        writeln!(
            out,
            "Grupo {}/{} — {} cada uno",
            gi + 1,
            groups.len(),
            human_size(g.size)
        )?;
        for (i, f) in g.files.iter().enumerate() {
            let tag = if i == keep_idx {
                "CONSERVAR"
            } else {
                "ELIMINAR "
            };
            writeln!(out, "  [{tag}] {}", f.path.display())?;
        }
        let victims: Vec<_> = g
            .files
            .iter()
            .enumerate()
            .filter(|(i, f)| *i != keep_idx && !same_file(&f.path, &keeper.path))
            .map(|(_, f)| f)
            .collect();

        if opts.dry_run {
            writeln!(
                out,
                "  (simulación) se eliminarían {} archivo(s), {} liberados\n",
                victims.len(),
                human_size(g.size * victims.len() as u64)
            )?;
            summary.deleted += victims.len() as u64;
            summary.freed_bytes += g.size * victims.len() as u64;
            continue;
        }

        match ask(input, out, victims.len())? {
            Answer::Quit => {
                summary.skipped_groups += (groups.len() - gi) as u64;
                break;
            }
            Answer::No => {
                summary.skipped_groups += 1;
                writeln!(out)?;
                continue;
            }
            Answer::Yes => {}
        }

        let keeper_hash = match full_hash(&keeper.path) {
            Ok(h) => h,
            Err(e) => {
                let msg = format!(
                    "no se puede leer la copia conservada {}: {e}",
                    keeper.path.display()
                );
                writeln!(out, "  AVISO: {msg}")?;
                summary.errors.push(msg);
                summary.skipped_groups += 1;
                continue;
            }
        };
        for v in victims {
            let verdict = match full_hash(&v.path) {
                Ok(h) if h == keeper_hash => remove(&v.path, opts.trash),
                Ok(_) => Err("el contenido cambió desde el escaneo; se omite".to_string()),
                Err(e) => Err(e.to_string()),
            };
            match verdict {
                Ok(()) => {
                    summary.deleted += 1;
                    summary.freed_bytes += v.size;
                    writeln!(out, "  eliminado: {}", v.path.display())?;
                }
                Err(e) => {
                    let msg = format!("{}: {e}", v.path.display());
                    writeln!(out, "  AVISO: {msg}")?;
                    summary.errors.push(msg);
                }
            }
        }
        writeln!(out)?;
    }
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::FileEntry;
    use std::fs;
    use std::path::PathBuf;
    use std::time::Duration;

    fn entry(path: PathBuf, size: u64, secs: u64) -> FileEntry {
        FileEntry {
            path,
            size,
            modified: Some(UNIX_EPOCH + Duration::from_secs(secs)),
        }
    }

    fn group_of(files: Vec<FileEntry>) -> DupGroup {
        DupGroup {
            size: files[0].size,
            hash: String::new(),
            files,
        }
    }

    #[test]
    fn elige_copia_segun_criterio() {
        let g = group_of(vec![
            entry("b/largo/ruta.txt".into(), 1, 200),
            entry("a.txt".into(), 1, 300),
            entry("c/otro.txt".into(), 1, 100),
        ]);
        assert_eq!(choose_keep(&g, Keep::Oldest), 2);
        assert_eq!(choose_keep(&g, Keep::Newest), 1);
        assert_eq!(choose_keep(&g, Keep::ShortestPath), 1);
    }

    #[test]
    fn empate_se_resuelve_por_ruta() {
        let g = group_of(vec![entry("b".into(), 1, 5), entry("a".into(), 1, 5)]);
        assert_eq!(choose_keep(&g, Keep::Oldest), 1);
        assert_eq!(choose_keep(&g, Keep::Newest), 1);
        assert_eq!(choose_keep(&g, Keep::ShortestPath), 1);
    }

    fn setup() -> (tempfile::TempDir, DupGroup) {
        let d = tempfile::tempdir().unwrap();
        let mut files = Vec::new();
        for (name, secs) in [("viejo.txt", 10), ("medio.txt", 20), ("nuevo.txt", 30)] {
            let p = d.path().join(name);
            fs::write(&p, "contenido igual").unwrap();
            files.push(entry(p, 15, secs));
        }
        (d, group_of(files))
    }

    fn opts(dry_run: bool) -> DeleteOptions {
        DeleteOptions {
            keep: Keep::Oldest,
            trash: false,
            dry_run,
        }
    }

    #[test]
    fn borra_todo_menos_una_copia_tras_confirmar() {
        let (d, g) = setup();
        let mut out = Vec::new();
        let s = run_delete(&[g], &opts(false), &mut "s\n".as_bytes(), &mut out).unwrap();
        assert_eq!(s.deleted, 2);
        assert_eq!(s.freed_bytes, 30);
        assert!(d.path().join("viejo.txt").exists());
        assert!(!d.path().join("medio.txt").exists());
        assert!(!d.path().join("nuevo.txt").exists());
    }

    #[test]
    fn sin_confirmacion_no_borra() {
        let (d, g) = setup();
        let s = run_delete(&[g], &opts(false), &mut "n\n".as_bytes(), &mut Vec::new()).unwrap();
        assert_eq!(s.deleted, 0);
        assert_eq!(s.skipped_groups, 1);
        assert_eq!(fs::read_dir(d.path()).unwrap().count(), 3);
    }

    #[test]
    fn fin_de_entrada_equivale_a_salir() {
        let (d, g) = setup();
        let s = run_delete(&[g], &opts(false), &mut "".as_bytes(), &mut Vec::new()).unwrap();
        assert_eq!(s.deleted, 0);
        assert_eq!(fs::read_dir(d.path()).unwrap().count(), 3);
    }

    #[test]
    fn dry_run_no_toca_nada_ni_pregunta() {
        let (d, g) = setup();
        let mut out = Vec::new();
        let s = run_delete(&[g], &opts(true), &mut "".as_bytes(), &mut out).unwrap();
        assert_eq!(s.deleted, 2);
        assert_eq!(fs::read_dir(d.path()).unwrap().count(), 3);
        assert!(String::from_utf8(out).unwrap().contains("simulación"));
    }

    #[test]
    fn no_borra_si_el_contenido_cambio() {
        let (d, g) = setup();
        fs::write(d.path().join("medio.txt"), "contenido DISTINTO").unwrap();
        let s = run_delete(&[g], &opts(false), &mut "s\n".as_bytes(), &mut Vec::new()).unwrap();
        assert_eq!(s.deleted, 1);
        assert_eq!(s.errors.len(), 1);
        assert!(d.path().join("medio.txt").exists());
        assert!(!d.path().join("nuevo.txt").exists());
    }

    #[test]
    fn nunca_borra_la_ultima_copia_aunque_el_grupo_repita_la_ruta() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("unico.txt");
        fs::write(&p, "abc").unwrap();
        let g = group_of(vec![entry(p.clone(), 3, 1), entry(p.clone(), 3, 2)]);
        let s = run_delete(&[g], &opts(false), &mut "s\n".as_bytes(), &mut Vec::new()).unwrap();
        assert_eq!(s.deleted, 0);
        assert!(p.exists());
    }
}
