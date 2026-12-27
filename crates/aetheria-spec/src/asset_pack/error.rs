//! Error types for deterministic asset pack validation and decoding.

use aetheria_math::StateHash;
use thiserror::Error;

/// Errors produced while validating, encoding, or decoding asset packs.
#[derive(Clone, Debug, Eq, PartialEq, Error)]
pub enum AssetPackError {
    /// An asset path failed relative-path validation.
    #[error("invalid asset path `{path}`: {reason}")]
    InvalidPath {
        /// Rejected path string.
        path: String,
        /// Reason the path was rejected.
        reason: &'static str,
    },
    /// An asset kind string was empty, too long, or contained control characters.
    #[error("invalid asset kind `{kind}`: {reason}")]
    InvalidKind {
        /// Rejected kind string.
        kind: String,
        /// Reason the kind was rejected.
        reason: &'static str,
    },
    /// An asset payload exceeded the `u32` byte length limit.
    #[error("asset `{path}` is too large: {size} bytes exceeds limit {limit}")]
    AssetTooLarge {
        /// Path of the oversized asset.
        path: String,
        /// Payload size in bytes.
        size: usize,
        /// Maximum allowed payload size in bytes.
        limit: usize,
    },
    /// The pack exceeded [`MAX_PACK_ENTRIES`].
    #[error("asset pack contains more than {limit} entries")]
    TooManyEntries {
        /// Maximum number of entries.
        limit: usize,
    },
    /// A requested path does not exist in the pack.
    #[error("asset `{0}` not found in pack")]
    MissingEntry(String),
    /// The byte stream did not begin with [`ASSET_PACK_MAGIC`].
    #[error("invalid asset pack magic header")]
    InvalidMagic,
    /// The stream declared an unsupported format version.
    #[error("unsupported asset pack format version {0}")]
    UnsupportedVersion(u16),
    /// The stream declared unsupported non-zero header flags.
    #[error("unsupported asset pack flags {0:#06x}")]
    UnsupportedFlags(u16),
    /// The stream ended before the expected field was complete.
    #[error("truncated asset pack at byte offset {offset}")]
    Truncated {
        /// Byte offset at which more data was required.
        offset: usize,
    },
    /// Extra bytes followed the manifest section before the footer.
    #[error("asset pack has {0} trailing bytes")]
    TrailingBytes(usize),
    /// The `BLAKE3` footer did not match the pack body.
    #[error("asset pack checksum mismatch: expected {expected}, got {actual}")]
    ChecksumMismatch {
        /// Digest recorded in the footer.
        expected: StateHash,
        /// Digest computed over the pack body.
        actual: StateHash,
    },
    /// A stored blob's bytes did not hash to its declared content hash.
    #[error("asset pack blob hash mismatch: declared {declared}, actual {actual}")]
    BlobHashMismatch {
        /// Hash declared in the blob table.
        declared: StateHash,
        /// Hash computed from the blob bytes.
        actual: StateHash,
    },
    /// Manifest entries were not strictly sorted by path.
    #[error("asset pack entries are not strictly sorted at `{0}`")]
    UnsortedEntries(String),
    /// Blob records were not strictly sorted by content hash.
    #[error("asset pack blobs are not strictly sorted at {0}")]
    UnsortedBlobs(StateHash),
    /// An entry referenced a content hash absent from the blob section.
    #[error("asset pack entry `{path}` references missing blob {hash}")]
    MissingBlob {
        /// Manifest path referencing the blob.
        path: String,
        /// Missing content hash.
        hash: StateHash,
    },
    /// An entry's declared size disagreed with the referenced blob length.
    #[error("asset pack entry `{path}` declares {declared} bytes but blob has {actual}")]
    SizeMismatch {
        /// Manifest path whose size was inconsistent.
        path: String,
        /// Declared entry size in bytes.
        declared: u32,
        /// Actual blob length in bytes.
        actual: usize,
    },
    /// A path or kind field was not valid UTF-8.
    #[error("asset pack contains invalid UTF-8 at byte offset {offset}")]
    InvalidUtf8 {
        /// Byte offset of the invalid string field.
        offset: usize,
    },
    /// A blob existed in the blob section but no manifest entry referenced it.
    #[error("asset pack contains unreferenced blob {0}")]
    UnusedBlob(StateHash),
}
