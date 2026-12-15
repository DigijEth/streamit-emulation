//! What to load.

/// One image, as the server catalogued it.
///
/// Every field comes from the server; nothing is derived locally.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RomRequest {
    /// The server's id for the library entry, passed back to the transport.
    pub rom_id: String,
    /// SHA-256 of the whole image, hex. The cache key, and what the finished
    /// download is verified against.
    pub content_hash: String,
    pub size_bytes: u64,
    /// The name the image is stored under. Its extension is what tells a core
    /// which format it is opening, so the server's name is used rather than
    /// the hash. Validated by [`crate::validate_file_name`] on load.
    pub file_name: String,
}

impl RomRequest {
    pub fn new(
        rom_id: impl Into<String>,
        content_hash: impl Into<String>,
        size_bytes: u64,
        file_name: impl Into<String>,
    ) -> RomRequest {
        RomRequest {
            rom_id: rom_id.into(),
            content_hash: content_hash.into(),
            size_bytes,
            file_name: file_name.into(),
        }
    }
}
