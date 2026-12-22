use std::io::{self, IsTerminal};
use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::Parser;
use indicatif::{ProgressBar, ProgressStyle};

use dupfind::delete::{run_delete, DeleteOptions, Keep};
use dupfind::hash::find_duplicates;
use dupfind::parse_size;
use dupfind::report::{human_size, write_json, write_report};
use dupfind::scan::{scan, ScanOptions};

/// Busca archivos duplicados por contenido. Sin --delete no borra nada.
#[derive(Parser, Debug)]
#[command(name = "dupfind", version)]
struct Cli {
    /// Carpetas a escanear.
    #[arg(required = true, value_name = "RUTA")]
    paths: Vec<PathBuf>,

    /// Tamaño mínimo (1, 64K, 10M…). Con 0 entran los archivos vacíos.
    #[arg(long, default_value = "1", value_parser = parse_size, value_name = "TAMAÑO")]
    min_size: u64,

    /// Excluye rutas que coincidan con el glob; se puede repetir.
    #[arg(long, value_name = "GLOB")]
    exclude: Vec<String>,

    /// Sigue enlaces simbólicos.
    #[arg(long)]
    follow_symlinks: bool,

    /// Hilos para los hashes (por defecto, todos los núcleos).
    #[arg(long, value_name = "N")]
    threads: Option<usize>,

    /// Guarda el informe también como JSON.
    #[arg(long, value_name = "ARCHIVO")]
    json: Option<PathBuf>,

    /// Borra duplicados, pidiendo confirmación en cada grupo.
    #[arg(long)]
    delete: bool,

    /// Copia que se queda en cada grupo.
    #[arg(long, value_enum, default_value_t = Keep::Oldest, requires = "delete")]
    keep: Keep,

    /// Manda a la papelera en vez de borrar.
    #[arg(long, requires = "delete")]
    trash: bool,

    /// Muestra qué se borraría, sin tocar nada.
    #[arg(long, requires = "delete")]
    dry_run: bool,
}

fn main() {
    if let Err(e) = run() {
        eprintln!("error: {e:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let cli = Cli::parse();

    if let Some(n) = cli.threads {
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build_global()
            .context("no se pudo configurar el número de hilos")?;
    }

    let interactive = io::stderr().is_terminal();
    if interactive {
        eprintln!("Escaneando...");
    }
    let scanned = scan(
        &cli.paths,
        &ScanOptions {
            min_size: cli.min_size,
            excludes: cli.exclude.clone(),
            follow_symlinks: cli.follow_symlinks,
        },
    )?;
    for w in &scanned.warnings {
        eprintln!("aviso: {w}");
    }

    let progress = if interactive {
        let pb = ProgressBar::new(0);
        pb.set_style(
            ProgressStyle::with_template("{msg:>14} [{bar:40}] {pos}/{len}")
                .unwrap_or_else(|_| ProgressStyle::default_bar())
                .progress_chars("=> "),
        );
        pb
    } else {
        ProgressBar::hidden()
    };
    let found = find_duplicates(scanned.files, &progress);
    for w in &found.warnings {
        eprintln!("aviso: {w}");
    }

    let stdout = io::stdout();
    write_report(&found.groups, &mut stdout.lock())?;

    if let Some(path) = &cli.json {
        write_json(&found.groups, path)?;
        eprintln!("Informe JSON guardado en {}", path.display());
    }

    if cli.delete && !found.groups.is_empty() {
        println!();
        let opts = DeleteOptions {
            keep: cli.keep,
            trash: cli.trash,
            dry_run: cli.dry_run,
        };
        let summary = run_delete(
            &found.groups,
            &opts,
            &mut io::stdin().lock(),
            &mut io::stdout().lock(),
        )?;
        let verbo = match (cli.dry_run, cli.trash) {
            (true, _) => "se eliminarían (simulación)",
            (false, true) => "enviados a la papelera",
            (false, false) => "eliminados",
        };
        println!(
            "Resultado: {} archivo(s) {verbo}, {} liberados, {} grupo(s) omitidos, {} error(es).",
            summary.deleted,
            human_size(summary.freed_bytes),
            summary.skipped_groups,
            summary.errors.len()
        );
    }
    Ok(())
}
