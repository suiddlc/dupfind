use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

fn run(args: &[&str], stdin: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_dupfind"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn s(o: &[u8]) -> String {
    String::from_utf8_lossy(o).into_owned()
}

fn p(path: &Path) -> &str {
    path.to_str().unwrap()
}

fn write(dir: &Path, name: &str, content: &str) {
    let path = dir.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

#[test]
fn informa_duplicados_y_no_borra_nada() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a.txt", "contenido repetido");
    write(d.path(), "sub/b.txt", "contenido repetido");
    write(d.path(), "c.txt", "contenido unico!!!!");

    let o = run(&[p(d.path())], "");
    assert!(o.status.success());
    let out = s(&o.stdout);
    assert!(out.contains("a.txt") && out.contains("b.txt"));
    assert!(!out.contains("c.txt"));
    assert!(out.contains("1 grupos"));
    assert!(d.path().join("a.txt").exists() && d.path().join("sub/b.txt").exists());
}

#[test]
fn sin_duplicados() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a", "uno");
    write(d.path(), "b", "dos");
    let o = run(&[p(d.path())], "");
    assert!(s(&o.stdout).contains("No se encontraron"));
}

#[test]
fn rutas_con_espacios_y_tildes() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "música española/canción nº 1.txt", "la, la, la");
    write(d.path(), "copia de canción.txt", "la, la, la");
    let o = run(&[p(d.path())], "");
    let out = s(&o.stdout);
    assert!(out.contains("canción nº 1.txt"), "{out}");
    assert!(out.contains("copia de canción.txt"));
}

#[test]
fn archivos_vacios_requieren_min_size_cero() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a", "");
    write(d.path(), "b", "");
    assert!(s(&run(&[p(d.path())], "").stdout).contains("No se encontraron"));
    let o = run(&[p(d.path()), "--min-size", "0"], "");
    assert!(s(&o.stdout).contains("1 grupos"));
}

#[test]
fn mismo_tamano_distinto_contenido() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a", "abcd");
    write(d.path(), "b", "abce");
    assert!(s(&run(&[p(d.path())], "").stdout).contains("No se encontraron"));
}

#[test]
fn exclude_filtra_archivos() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a.log", "mismo");
    write(d.path(), "b.log", "mismo");
    let o = run(&[p(d.path()), "--exclude", "*.log"], "");
    assert!(s(&o.stdout).contains("No se encontraron"));
}

#[test]
fn escribe_json() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a", "dato");
    write(d.path(), "b", "dato");
    let out = tempfile::tempdir().unwrap();
    let json = out.path().join("informe.json");
    let o = run(&[p(d.path()), "--json", p(&json)], "");
    assert!(o.status.success());
    let v: serde_json::Value = serde_json::from_str(&fs::read_to_string(json).unwrap()).unwrap();
    assert_eq!(v["totals"]["groups"], 1);
    assert_eq!(v["totals"]["reclaimable_bytes"], 4);
    assert_eq!(v["groups"][0]["files"].as_array().unwrap().len(), 2);
}

#[test]
fn delete_confirmado_conserva_una_copia() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a.txt", "x".repeat(100).as_str());
    write(d.path(), "b.txt", "x".repeat(100).as_str());
    write(d.path(), "c.txt", "x".repeat(100).as_str());
    let o = run(&[p(d.path()), "--delete"], "s\n");
    assert!(o.status.success(), "{}", s(&o.stderr));
    let left = fs::read_dir(d.path()).unwrap().count();
    assert_eq!(left, 1);
    assert!(s(&o.stdout).contains("2 archivo(s) eliminados"));
}

#[test]
fn delete_sin_confirmar_no_borra() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a.txt", "igual");
    write(d.path(), "b.txt", "igual");
    run(&[p(d.path()), "--delete"], "n\n");
    assert_eq!(fs::read_dir(d.path()).unwrap().count(), 2);
    run(&[p(d.path()), "--delete"], "");
    assert_eq!(fs::read_dir(d.path()).unwrap().count(), 2);
}

#[test]
fn dry_run_no_borra() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a.txt", "igual");
    write(d.path(), "b.txt", "igual");
    let o = run(&[p(d.path()), "--delete", "--dry-run"], "");
    assert!(s(&o.stdout).contains("simulación"));
    assert_eq!(fs::read_dir(d.path()).unwrap().count(), 2);
}

#[test]
fn keep_shortest_path_conserva_la_ruta_mas_corta() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a.txt", "igual");
    write(d.path(), "carpeta/larga/b.txt", "igual");
    run(&[p(d.path()), "--delete", "--keep", "shortest-path"], "s\n");
    assert!(d.path().join("a.txt").exists());
    assert!(!d.path().join("carpeta/larga/b.txt").exists());
}

#[test]
fn opciones_de_borrado_requieren_delete() {
    let d = tempfile::tempdir().unwrap();
    let o = run(&[p(d.path()), "--trash"], "");
    assert!(!o.status.success());
}

#[test]
fn ruta_inexistente_falla_con_mensaje() {
    let o = run(&["esta/ruta/no/existe"], "");
    assert!(!o.status.success());
    assert!(s(&o.stderr).contains("error"));
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};

    #[test]
    fn no_sigue_enlaces_simbolicos_por_defecto() {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), "real.txt", "contenido");
        symlink(d.path().join("real.txt"), d.path().join("enlace.txt")).unwrap();
        // una carpeta enlazada con otra copia dentro
        let otro = tempfile::tempdir().unwrap();
        write(otro.path(), "copia.txt", "contenido");
        symlink(otro.path(), d.path().join("carpeta_enlazada")).unwrap();

        let o = run(&[p(d.path())], "");
        assert!(
            s(&o.stdout).contains("No se encontraron"),
            "{}",
            s(&o.stdout)
        );

        let o = run(&[p(d.path()), "--follow-symlinks"], "");
        assert!(s(&o.stdout).contains("copia.txt"), "{}", s(&o.stdout));
    }

    #[test]
    fn archivo_sin_permiso_se_ignora_con_aviso() {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), "a.txt", "contenido");
        write(d.path(), "b.txt", "contenido");
        write(d.path(), "secreto.txt", "contenido");
        let secreto = d.path().join("secreto.txt");
        fs::set_permissions(&secreto, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::File::open(&secreto).is_ok() {
            return; // root puede leerlo igualmente
        }
        let o = run(&[p(d.path())], "");
        assert!(o.status.success());
        let (out, err) = (s(&o.stdout), s(&o.stderr));
        assert!(out.contains("a.txt") && out.contains("b.txt"));
        assert!(!out.contains("secreto.txt"));
        assert!(
            err.contains("aviso") && err.contains("secreto.txt"),
            "{err}"
        );
        fs::set_permissions(&secreto, fs::Permissions::from_mode(0o600)).unwrap();
    }
}
