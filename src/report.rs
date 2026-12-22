use std::io::Write;
use std::path::Path;

use anyhow::Context;
use serde::Serialize;

use crate::hash::DupGroup;

pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    format!("{v:.2} {}", UNITS[i])
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Totals {
    pub groups: usize,
    pub redundant_files: u64,
    pub reclaimable_bytes: u64,
}

pub fn totals(groups: &[DupGroup]) -> Totals {
    Totals {
        groups: groups.len(),
        redundant_files: groups.iter().map(|g| g.files.len() as u64 - 1).sum(),
        reclaimable_bytes: groups.iter().map(DupGroup::reclaimable).sum(),
    }
}

pub fn write_report<W: Write>(groups: &[DupGroup], out: &mut W) -> std::io::Result<()> {
    if groups.is_empty() {
        writeln!(out, "No se encontraron archivos duplicados.")?;
        return Ok(());
    }
    for (i, g) in groups.iter().enumerate() {
        writeln!(
            out,
            "Grupo {} — {} archivos de {} (recuperable: {})",
            i + 1,
            g.files.len(),
            human_size(g.size),
            human_size(g.reclaimable())
        )?;
        for f in &g.files {
            writeln!(out, "  {}", f.path.display())?;
        }
        writeln!(out)?;
    }
    let t = totals(groups);
    writeln!(
        out,
        "Resumen: {} grupos, {} archivos redundantes, espacio recuperable: {} ({} bytes)",
        t.groups,
        t.redundant_files,
        human_size(t.reclaimable_bytes),
        t.reclaimable_bytes
    )
}

#[derive(Serialize)]
struct JsonGroup {
    hash: String,
    size: u64,
    reclaimable_bytes: u64,
    files: Vec<String>,
}

#[derive(Serialize)]
struct JsonReport {
    totals: Totals,
    groups: Vec<JsonGroup>,
}

/// Las rutas que no sean UTF-8 válido salen con caracteres de reemplazo.
pub fn to_json(groups: &[DupGroup]) -> serde_json::Result<String> {
    let report = JsonReport {
        totals: totals(groups),
        groups: groups
            .iter()
            .map(|g| JsonGroup {
                hash: g.hash.clone(),
                size: g.size,
                reclaimable_bytes: g.reclaimable(),
                files: g
                    .files
                    .iter()
                    .map(|f| f.path.to_string_lossy().into_owned())
                    .collect(),
            })
            .collect(),
    };
    serde_json::to_string_pretty(&report)
}

pub fn write_json(groups: &[DupGroup], path: &Path) -> anyhow::Result<()> {
    let s = to_json(groups)?;
    std::fs::write(path, s).with_context(|| format!("no se pudo escribir {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::FileEntry;
    use std::path::PathBuf;

    fn group(size: u64, paths: &[&str]) -> DupGroup {
        DupGroup {
            size,
            hash: "ab".repeat(32),
            files: paths
                .iter()
                .map(|p| FileEntry {
                    path: PathBuf::from(p),
                    size,
                    modified: None,
                })
                .collect(),
        }
    }

    #[test]
    fn formatea_tamanos() {
        assert_eq!(human_size(0), "0 B");
        assert_eq!(human_size(1023), "1023 B");
        assert_eq!(human_size(1536), "1.50 KiB");
        assert_eq!(human_size(5 << 20), "5.00 MiB");
    }

    #[test]
    fn calcula_totales() {
        let gs = vec![group(100, &["a", "b", "c"]), group(10, &["d", "e"])];
        assert_eq!(
            totals(&gs),
            Totals {
                groups: 2,
                redundant_files: 3,
                reclaimable_bytes: 210
            }
        );
    }

    #[test]
    fn informe_contiene_rutas_y_resumen() {
        let gs = vec![group(2048, &["x/á ñ.txt", "y/copia.txt"])];
        let mut buf = Vec::new();
        write_report(&gs, &mut buf).unwrap();
        let s = String::from_utf8(buf).unwrap();
        assert!(s.contains("á ñ.txt"));
        assert!(s.contains("2.00 KiB"));
        assert!(s.contains("1 grupos"));
    }

    #[test]
    fn informe_vacio() {
        let mut buf = Vec::new();
        write_report(&[], &mut buf).unwrap();
        assert!(String::from_utf8(buf)
            .unwrap()
            .contains("No se encontraron"));
    }

    #[test]
    fn json_es_valido_y_completo() {
        let gs = vec![group(10, &["a", "b"])];
        let v: serde_json::Value = serde_json::from_str(&to_json(&gs).unwrap()).unwrap();
        assert_eq!(v["totals"]["reclaimable_bytes"], 10);
        assert_eq!(v["groups"][0]["files"][1], "b");
    }
}
