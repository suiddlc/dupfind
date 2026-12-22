# dupfind

CLI en Rust para encontrar archivos duplicados por contenido (no por nombre ni fecha). Genera un informe y, solo si se lo pides, borra las copias que sobran. Funciona en Linux y Windows.

Por defecto no toca nada. Con `--delete` pregunta grupo por grupo y siempre deja una copia.

## Cómo funciona

Hashear todo un disco es lento, así que se descarta cuanto antes:

1. **Tamaño.** Si un archivo tiene un tamaño único, no puede tener duplicado y ni se lee.
2. **Hash parcial** de los primeros 64 KiB (blake3). Si el archivo cabe en 64 KiB, ya es el hash completo.
3. **Hash completo** (blake3) solo de los que siguen coincidiendo.

Los hashes van en paralelo con rayon. No se compara byte a byte: se confía en el hash de 256 bits.

Sobre el borrado:

- Antes de borrar cada archivo se recalcula su hash y se compara con el de la copia que se queda. Si cambió desde el escaneo, se salta.
- Si dos rutas apuntan al mismo archivo, nunca se borra una creyendo que es una copia.
- Los enlaces simbólicos no se siguen salvo que pases `--follow-symlinks`.
- Los archivos sin permiso de lectura se ignoran con un aviso; no aborta.
- `--trash` usa la papelera y `--dry-run` solo muestra lo que haría.

## Instalación

Necesitas [Rust](https://rustup.rs) estable. En Windows, además, las Build Tools de Visual Studio con el componente de C++.

```
git clone https://github.com/suiddlc/dupfind.git
cd dupfind
cargo install --path .
```

## Uso

```
dupfind [OPCIONES] <RUTA>...
```

| Opción | Qué hace |
|---|---|
| `--min-size <TAMAÑO>` | Ignora archivos menores (`1`, `64K`, `10M`, `2G`). Por defecto `1`; con `0` entran los vacíos. |
| `--exclude <GLOB>` | Excluye rutas que coincidan; se puede repetir (`--exclude "*.log" --exclude node_modules`). |
| `--follow-symlinks` | Sigue enlaces simbólicos. |
| `--threads <N>` | Hilos para los hashes (por defecto, todos los núcleos). |
| `--json <ARCHIVO>` | Guarda también el informe como JSON. |
| `--delete` | Borra duplicados con confirmación por grupo. |
| `--keep <oldest\|newest\|shortest-path>` | Qué copia se queda (por defecto `oldest`). |
| `--trash` | Papelera en vez de borrado definitivo. |
| `--dry-run` | Con `--delete`, simula sin tocar archivos. |

### Informe

Salida real sobre una carpeta de prueba:

```
> dupfind demo
Grupo 1 — 3 archivos de 4.88 KiB (recuperable: 9.77 KiB)
  demo\copias\playa (copia).txt
  demo\copias\playa otra.txt
  demo\fotos 2024\playa.txt

Grupo 2 — 2 archivos de 302 B (recuperable: 302 B)
  demo\copias\informe.txt
  demo\informe.txt

Resumen: 2 grupos, 3 archivos redundantes, espacio recuperable: 10.06 KiB (10306 bytes)
```

### Simulación de borrado

```
> dupfind demo --delete --dry-run --keep shortest-path
...
Grupo 1/2 — 4.88 KiB cada uno
  [ELIMINAR ] demo\copias\playa (copia).txt
  [ELIMINAR ] demo\copias\playa otra.txt
  [CONSERVAR] demo\fotos 2024\playa.txt
  (simulación) se eliminarían 2 archivo(s), 9.77 KiB liberados

Grupo 2/2 — 302 B cada uno
  [ELIMINAR ] demo\copias\informe.txt
  [CONSERVAR] demo\informe.txt
  (simulación) se eliminarían 1 archivo(s), 302 B liberados

Resultado: 3 archivo(s) se eliminarían (simulación), 10.06 KiB liberados, 0 grupo(s) omitidos, 0 error(es).
```

Sin `--dry-run`, tras cada grupo pregunta `¿Eliminar N archivo(s) de este grupo? [s/N/q=salir]`.

## Benchmark

Conjunto de prueba con semilla fija: 10 000 archivos en 100 carpetas, 1,11 GiB. Más o menos 60 % únicos, 25 % copias exactas y 15 % «señuelos» (mismo tamaño y mismos primeros 64 KiB que otro archivo, distintos al final). Salen 1 635 grupos con las dos variantes.

```
cargo run --release --example bench -- <carpeta_nueva> 10000 5
```

La carpeta no debe existir: el benchmark la crea y la borra al terminar. La variante «ingenua» hace el hash completo de todo lo que comparte tamaño, sin etapa parcial.

**Máquina:** Intel Core i5-9400F (6 núcleos / 6 hilos, 2,9 GHz), 15,9 GiB de RAM, HDD SATA Seagate ST1000DM010, Windows 11 IoT Enterprise LTSC 2024, rustc 1.100.1. Mediana de 5 repeticiones, con la caché del sistema caliente (los datos se acababan de generar).

| Variante | Hilos | Escaneo | Duplicados | Total |
|---|---|---|---|---|
| dupfind (por etapas) | 1 | 446,40 ms | 757,20 ms | 1,20 s |
| ingenua (hash completo) | 1 | 440,13 ms | 911,36 ms | 1,35 s |
| dupfind (por etapas) | 6 | 454,79 ms | 300,08 ms | 754,87 ms |
| ingenua (hash completo) | 6 | 455,79 ms | 252,57 ms | 708,36 ms |

Lo que dicen estos números, sin adornar:

- Con 1 hilo, el hash por etapas ahorra un 17 % en la fase de duplicados (757 ms frente a 911 ms).
- Con 6 hilos y la caché caliente **no gana**: la ingenua salió algo más rápida (253 ms frente a 300 ms). Con los datos en RAM el disco no es el cuello de botella y las lecturas extra de la etapa parcial no compensan.
- El hash parcial está pensado para discos grandes con la caché fría, donde leer menos bytes sí importa. Ese caso **no lo he medido**, así que no afirmo ninguna mejora ahí.
- El paralelismo sí funciona: de 1 a 6 hilos, la fase de duplicados baja de 757 ms a 300 ms (≈ 2,5×).

## Desarrollo

```
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

El CI de GitHub Actions corre lo mismo más un build release, en Ubuntu y Windows. Las pruebas de enlaces simbólicos y permisos denegados solo se ejecutan en Unix.

Código: `src/scan.rs` (recorrido), `src/hash.rs` (etapas de hash), `src/report.rs` (informe y JSON), `src/delete.rs` (borrado), `src/main.rs` (CLI). Pruebas de integración en `tests/cli.rs`, benchmark en `examples/bench.rs`.

## Licencia

MIT, ver [LICENSE](LICENSE).
