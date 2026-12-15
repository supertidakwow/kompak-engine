use std::fmt;
use std::io;

/// Semua kegagalan yang bisa terjadi di library ini.
#[derive(Debug)]
pub enum Error {
    /// Kesalahan I/O dari reader/writer yang mendasari.
    Io(io::Error),
    /// Stream tidak diawali magic number yang benar.
    BadMagic,
    /// Versi/flag format tidak dikenal.
    Unsupported(&'static str),
    /// Stream berakhir sebelum end marker.
    Truncated,
    /// Data tidak konsisten (korup atau berbahaya).
    Corrupt(&'static str),
    /// Checksum blok tidak cocok.
    ChecksumMismatch,
    /// Penggunaan memori yang dibutuhkan melebihi `Limits::max_memory`.
    MemoryLimit { needed: usize, limit: usize },
    /// Ukuran output melebihi `Limits::max_output`.
    OutputLimit { limit: u64 },
    /// Konfigurasi tidak valid.
    InvalidConfig(&'static str),
}

pub type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "kesalahan I/O: {e}"),
            Error::BadMagic => write!(f, "bukan stream kompak yang valid"),
            Error::Unsupported(m) => write!(f, "tidak didukung: {m}"),
            Error::Truncated => write!(f, "stream terpotong"),
            Error::Corrupt(m) => write!(f, "data korup: {m}"),
            Error::ChecksumMismatch => write!(f, "checksum tidak cocok"),
            Error::MemoryLimit { needed, limit } => {
                write!(f, "butuh ~{needed} byte memori, batas {limit} byte")
            }
            Error::OutputLimit { limit } => write!(f, "output melebihi batas {limit} byte"),
            Error::InvalidConfig(m) => write!(f, "konfigurasi tidak valid: {m}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}

impl From<Error> for io::Error {
    fn from(e: Error) -> Self {
        match e {
            Error::Io(e) => e,
            Error::Truncated => io::Error::new(io::ErrorKind::UnexpectedEof, e),
            other => io::Error::new(io::ErrorKind::InvalidData, other),
        }
    }
}

/// Ambil kembali `Error` asli yang dibungkus `io::Error` (dari impl `Read`/`Write`).
pub fn unwrap_io(e: io::Error) -> Error {
    if e.get_ref().map_or(false, |inner| inner.is::<Error>()) {
        if let Some(inner) = e.into_inner() {
            if let Ok(err) = inner.downcast::<Error>() {
                return *err;
            }
        }
        return Error::Corrupt("error internal");
    }
    Error::Io(e)
}
