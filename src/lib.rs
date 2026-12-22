use std::path::PathBuf;

use thiserror::Error;

pub mod delete;
pub mod hash;
pub mod report;
pub mod scan;

#[derive(Debug, Error)]
pub enum Error {
    #[error("tamaño no válido: «{0}» (ej.: 1024, 64K, 10M)")]
    InvalidSize(String),
    #[error("glob no válido «{pattern}»: {source}")]
    InvalidGlob {
        pattern: String,
        source: globset::Error,
    },
    #[error("no se puede acceder a {0}")]
    BadRoot(PathBuf),
}

/// `64K`, `10MB`, `2GiB`… siempre en base 1024.
pub fn parse_size(s: &str) -> Result<u64, Error> {
    let bad = || Error::InvalidSize(s.to_string());
    let t = s.trim();
    let split = t.find(|c: char| !c.is_ascii_digit()).unwrap_or(t.len());
    let (num, suffix) = t.split_at(split);
    let n: u64 = num.parse().map_err(|_| bad())?;
    let mult: u64 = match suffix.trim().to_ascii_lowercase().as_str() {
        "" | "b" => 1,
        "k" | "kb" | "kib" => 1 << 10,
        "m" | "mb" | "mib" => 1 << 20,
        "g" | "gb" | "gib" => 1 << 30,
        "t" | "tb" | "tib" => 1 << 40,
        _ => return Err(bad()),
    };
    n.checked_mul(mult).ok_or_else(bad)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parsea_tamanos() {
        assert_eq!(parse_size("0").unwrap(), 0);
        assert_eq!(parse_size("1024").unwrap(), 1024);
        assert_eq!(parse_size("64K").unwrap(), 65536);
        assert_eq!(parse_size("10mb").unwrap(), 10 << 20);
        assert_eq!(parse_size("2GiB").unwrap(), 2 << 30);
    }

    #[test]
    fn rechaza_tamanos_invalidos() {
        assert!(parse_size("").is_err());
        assert!(parse_size("abc").is_err());
        assert!(parse_size("10X").is_err());
        assert!(parse_size("99999999999T").is_err());
    }
}
