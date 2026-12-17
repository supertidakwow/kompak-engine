//! File operations for local, private application directories.
use kompak::{compress_stream, decompress_stream, Config, Error, Limits, Stats};
use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};
use tempfile::NamedTempFile;

const WORK_MEMORY: usize = 16 << 20;

/// Stable failures without native paths or file contents.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum KompakError {
    /// Unsupported, animated or malformed image.
    #[error("Invalid photo")]
    InvalidPhoto,
    /// Input exceeds the file or pixel budget.
    #[error("Photo input limit exceeded")]
    PhotoLimit,
    /// The WebP encoder failed.
    #[error("WebP encoding failed")]
    Encode,
    /// The application must set a positive byte budget.
    #[error("Invalid output budget")]
    InvalidLimit,
    /// The stream is malformed, incomplete or has trailing data.
    #[error("Invalid KPK1 file")]
    InvalidStream,
    /// The decoded data failed CRC verification.
    #[error("Block checksum mismatch")]
    Checksum,
    /// The codec needs more working memory.
    #[error("Memory budget exceeded")]
    MemoryLimit,
    /// Writing more bytes would exceed the supplied budget.
    #[error("Output budget exceeded")]
    OutputLimit,
    /// The caller must select a fresh path.
    #[error("Destination already exists")]
    DestinationExists,
    /// A local file operation failed.
    #[error("File operation failed")]
    Io,
}

impl From<io::Error> for KompakError {
    fn from(e: io::Error) -> Self {
        if e.kind() == io::ErrorKind::AlreadyExists {
            Self::DestinationExists
        } else {
            Self::Io
        }
    }
}

impl From<Error> for KompakError {
    fn from(e: Error) -> Self {
        match e {
            Error::Io(e) => e.into(),
            Error::MemoryLimit { .. } => Self::MemoryLimit,
            Error::OutputLimit { .. } => Self::OutputLimit,
            Error::ChecksumMismatch => Self::Checksum,
            Error::BadMagic
            | Error::Unsupported(_)
            | Error::Truncated
            | Error::Corrupt(_)
            | Error::InvalidConfig(_) => Self::InvalidStream,
        }
    }
}

/// Counts include the complete KPK1 container, even for discarded candidates.
pub struct FileReport {
    /// Size of the uncompressed file.
    pub raw_bytes: u64,
    /// Size of the KPK1 stream.
    pub packed_bytes: u64,
    /// Number of independently encoded blocks.
    pub blocks: u64,
    /// False only when compression was skipped because it did not save space.
    pub output_written: bool,
}

fn process(
    input: &str,
    output: &str,
    budget: i64,
    compress: bool,
) -> Result<FileReport, KompakError> {
    if budget <= 0 {
        return Err(KompakError::InvalidLimit);
    }
    let max_output = budget as u64;
    let path = Path::new(output);
    if path.try_exists()? {
        return Err(KompakError::DestinationExists);
    }
    let mut source = File::open(input)?;
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut tmp = NamedTempFile::new_in(dir)?;
    let stats: Stats = if compress {
        let config = Config::auto()
            .max_memory(WORK_MEMORY)
            .max_output(max_output);
        compress_stream(source, tmp.as_file_mut(), &config)?
    } else {
        let limits = Limits {
            max_memory: WORK_MEMORY,
            max_output,
        };
        let stats = decompress_stream(&mut source, tmp.as_file_mut(), &limits)?;
        // The generic decoder stops at the end marker. A file must end there.
        if io::copy(&mut source.take(1), &mut io::sink())? != 0 {
            return Err(KompakError::InvalidStream);
        }
        stats
    };
    let output_written = !compress || stats.compressed_bytes < stats.raw_bytes;
    if output_written {
        tmp.as_file().sync_all()?;
        tmp.persist_noclobber(path).map_err(|e| e.error)?;
    }
    Ok(FileReport {
        raw_bytes: stats.raw_bytes,
        packed_bytes: stats.compressed_bytes,
        blocks: stats.blocks,
        output_written,
    })
}

/// Try KPK1 compression to a new path. Budget includes the entire candidate.
/// Use the original input if output_written is false.
pub fn compress_file(
    input_path: String,
    output_path: String,
    max_output_bytes: i64,
) -> Result<FileReport, KompakError> {
    process(&input_path, &output_path, max_output_bytes, true)
}

/// Restore one KPK1 file to a new path with a hard limit on decoded bytes.
pub fn decompress_file(
    input_path: String,
    output_path: String,
    max_output_bytes: i64,
) -> Result<FileReport, KompakError> {
    process(&input_path, &output_path, max_output_bytes, false)
}

/// Selected media and its separately stored thumbnail.
pub struct PhotoReport {
    /// Source size in bytes.
    pub original_bytes: u32,
    /// Size of selected_path in bytes.
    pub output_bytes: u32,
    /// Size of the WebP thumbnail in bytes.
    pub thumbnail_bytes: u32,
    /// Selected image width after orientation.
    pub width: u32,
    /// Selected image height after orientation.
    pub height: u32,
    /// jpeg, png or webp.
    pub format: String,
    /// Use this path for encryption.
    pub selected_path: String,
    /// True when the clean input is reused and no main output was created.
    pub used_original: bool,
    /// EXIF local capture time without an inferred time zone.
    pub captured_at: Option<String>,
}

/// Prepare one still photo and a WebP preview in a trusted private directory.
/// Keep the source unchanged until the selected file has been consumed.
pub fn compress_photo(
    input_path: String,
    output_path: String,
    thumbnail_path: String,
) -> Result<PhotoReport, KompakError> {
    crate::photo::prepare(input_path, output_path, thumbnail_path)
}
