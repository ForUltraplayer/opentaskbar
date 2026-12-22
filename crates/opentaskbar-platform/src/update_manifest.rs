//! Signed update manifest v1: strict JSON wire parsing, canonical byte
//! encoding, trusted-key model and version-class ordering helpers.
//!
//! The wire format and the canonical encoding follow the frozen G1 contract in
//! `SIGNED-MANIFEST-DESIGN.md` (§5.3/§5.4/§6). This module is staged ahead of
//! the updater integration: Ed25519 verification and `InstallRequest`
//! construction are deliberately not part of this slice.
// The manifest core is not consumed by the updater yet; the unit tests below
// are its only users until the verification slice wires it in (and removes
// this allow). Const qualification is deferred for the same reason: it is
// decided against the final integration, not this isolated slice.
#![allow(dead_code, clippy::missing_const_for_fn)]

use crate::update::{REPOSITORY, ReleaseChannel, Version};

/// Domain separator prefixed to every signed manifest byte string.
pub const MANIFEST_DOMAIN: &[u8] = b"OpenTaskbar-Update-Manifest\0";
/// Maximum accepted manifest asset size (16 KiB).
pub const MAX_MANIFEST_BYTES: usize = 16 * 1024;
/// The only schema version understood by this parser.
pub const SCHEMA_VERSION: u32 = 1;
/// The only artifact type understood by v1 manifests.
pub const ARTIFACT_TYPE: &str = "app-exe";

const MAX_KEY_ID_BYTES: usize = 32;
const MAX_CHANNEL_BYTES: usize = 10;
const MAX_TAG_BYTES: usize = 128;
const MAX_ARTIFACT_TYPE_BYTES: usize = 7;
const MAX_ARCHITECTURE_BYTES: usize = 3;
const MAX_ASSET_NAME_BYTES: usize = 192;
const MAX_APP_EXE_BYTES: u64 = 128 * 1024 * 1024;
const MIN_APP_EXE_BYTES: u64 = 1_000_000;
const SHA256_BYTES: usize = 32;
const SIGNATURE_BYTES: usize = 64;
const PUBLIC_KEY_BYTES: usize = 32;

/// Fixed v1 field order of the JSON wire format.
const FIELD_ORDER: [&str; 14] = [
    "schema_version",
    "key_id",
    "repository",
    "channel",
    "release_tag",
    "version",
    "artifact_type",
    "architecture",
    "asset_name",
    "size",
    "sha256",
    "minimum_client",
    "release_sequence",
    "signature",
];

/// Rejection reason for a manifest that cannot be parsed or validated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ManifestError {
    /// The input exceeds [`MAX_MANIFEST_BYTES`].
    TooLarge,
    /// The JSON is not the exact compact v1 wire form.
    Malformed,
    /// A field outside the v1 schema is present.
    UnknownField,
    /// A field appears more than once.
    DuplicateField,
    /// Fields are present but not in the fixed v1 order, or trailing data follows.
    NonCanonicalJson,
    /// `schema_version` is not [`SCHEMA_VERSION`].
    UnsupportedSchema,
    /// `key_id` violates its character set or length bounds.
    InvalidKeyId,
    /// `repository` is not the expected repository.
    InvalidRepository,
    /// `channel` is unknown or disagrees with the release tag class.
    InvalidChannel,
    /// `release_tag` is not a valid OpenTaskbar tag.
    InvalidTag,
    /// `version` is not the tag's four-part projection.
    InvalidVersion,
    /// `artifact_type` is not [`ARTIFACT_TYPE`].
    InvalidArtifactType,
    /// `architecture` is unknown.
    InvalidArchitecture,
    /// `asset_name` does not match the architecture/tag templates.
    InvalidAssetName,
    /// `size` is outside the accepted payload bounds.
    InvalidSize,
    /// `sha256` is not a non-zero 32-byte digest.
    InvalidDigest,
    /// `minimum_client` is newer than the manifest version.
    InvalidMinimumClient,
    /// `release_sequence` is zero.
    InvalidSequence,
    /// `signature` is not a 64-byte lowercase hex string.
    InvalidSignature,
    /// Canonical encoding rejected a field.
    Canonical(CanonicalError),
}

/// Rejection reason for fields that cannot be canonically encoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanonicalError {
    /// A length-prefixed field is empty.
    EmptyField(&'static str),
    /// A field exceeds its schema limit.
    FieldTooLong(&'static str),
    /// A field contains non-ASCII bytes.
    NonAscii(&'static str),
    /// A field length does not fit the `u16` prefix.
    LengthOverflow(&'static str),
}

impl From<CanonicalError> for ManifestError {
    fn from(error: CanonicalError) -> Self {
        Self::Canonical(error)
    }
}

/// Release channel carried by a manifest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ManifestChannel {
    Stable,
    Dev,
    Prerelease,
    Commit,
}

impl ManifestChannel {
    /// Wire spelling used by the JSON manifest and the canonical encoding.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Dev => "dev",
            Self::Prerelease => "prerelease",
            Self::Commit => "commit",
        }
    }

    /// Parses the wire spelling.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "stable" => Some(Self::Stable),
            "dev" => Some(Self::Dev),
            "prerelease" => Some(Self::Prerelease),
            "commit" => Some(Self::Commit),
            _ => None,
        }
    }
}

/// CPU architecture an update payload targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Architecture {
    X64,
    X86,
}

impl Architecture {
    /// Wire spelling used by the JSON manifest and the canonical encoding.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::X64 => "x64",
            Self::X86 => "x86",
        }
    }

    /// Parses the wire spelling.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "x64" => Some(Self::X64),
            "x86" => Some(Self::X86),
            _ => None,
        }
    }
}

/// Channel class of a [`Version`] in the explicit `Dev < Prerelease < Commit < Stable` order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum VersionClass {
    Dev,
    Prerelease,
    Commit,
    Stable,
}

/// Maps a version channel to its ordering class; the embedded channel payload is discarded.
pub fn class(version: Version) -> VersionClass {
    match version.channel {
        ReleaseChannel::Dev(_) => VersionClass::Dev,
        ReleaseChannel::Prerelease(_) => VersionClass::Prerelease,
        ReleaseChannel::Commit(_) => VersionClass::Commit,
        ReleaseChannel::Stable => VersionClass::Stable,
    }
}

/// Ordering key of the final gate: numeric components first, then the channel class.
pub fn final_key(version: Version) -> (u32, u32, u32, u32, VersionClass) {
    let (major, minor, build, revision) = version.padded();
    (major, minor, build, revision, class(version))
}

/// Maps a parsed tag channel to the manifest channel spelling.
const fn channel_class(channel: ReleaseChannel) -> ManifestChannel {
    match channel {
        ReleaseChannel::Dev(_) => ManifestChannel::Dev,
        ReleaseChannel::Prerelease(_) => ManifestChannel::Prerelease,
        ReleaseChannel::Commit(_) => ManifestChannel::Commit,
        ReleaseChannel::Stable => ManifestChannel::Stable,
    }
}

/// Fully validated signed fields of a v1 update manifest.
///
/// Fields are private: a value can only be produced through
/// [`ManifestFields::new`], so the canonical encoder and the future verifier
/// never see unchecked data.
///
/// `schema_version`, `repository` and `artifact_type` are v1 constants, not
/// per-manifest state: the parser accepts only their v1 values and the
/// canonical encoder writes them. A future schema version extends this type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManifestFields {
    key_id: String,
    channel: ManifestChannel,
    release_tag: String,
    version: [u32; 4],
    architecture: Architecture,
    asset_name: String,
    size: u64,
    sha256: [u8; 32],
    minimum_client: [u32; 4],
    release_sequence: u64,
}

/// Typed candidates for [`ManifestFields`]; only [`ManifestFields::new`] can validate them.
#[derive(Clone, Debug)]
pub struct ManifestFieldsDraft {
    pub key_id: String,
    pub channel: ManifestChannel,
    pub release_tag: String,
    pub version: [u32; 4],
    pub architecture: Architecture,
    pub asset_name: String,
    pub size: u64,
    pub sha256: [u8; 32],
    pub minimum_client: [u32; 4],
    pub release_sequence: u64,
}

impl ManifestFields {
    /// Validates the manifest-internal invariants from design §6.3.
    pub fn new(draft: ManifestFieldsDraft) -> Result<Self, ManifestError> {
        if !key_id_is_valid(&draft.key_id) {
            return Err(ManifestError::InvalidKeyId);
        }
        let parsed = parse_tag(&draft.release_tag).ok_or(ManifestError::InvalidTag)?;
        if channel_class(parsed.channel) != draft.channel {
            return Err(ManifestError::InvalidChannel);
        }
        if draft.version != [parsed.major, parsed.minor, parsed.build, parsed.revision] {
            return Err(ManifestError::InvalidVersion);
        }
        if !valid_asset_name(&draft.asset_name, draft.architecture, &draft.release_tag) {
            return Err(ManifestError::InvalidAssetName);
        }
        // v1 has a single artifact type (`app-exe`), so the EXE bounds apply directly.
        if !(MIN_APP_EXE_BYTES..=MAX_APP_EXE_BYTES).contains(&draft.size) {
            return Err(ManifestError::InvalidSize);
        }
        if draft.sha256 == [0; SHA256_BYTES] {
            return Err(ManifestError::InvalidDigest);
        }
        if draft.minimum_client > draft.version {
            return Err(ManifestError::InvalidMinimumClient);
        }
        if draft.release_sequence == 0 {
            return Err(ManifestError::InvalidSequence);
        }
        Ok(Self {
            key_id: draft.key_id,
            channel: draft.channel,
            release_tag: draft.release_tag,
            version: draft.version,
            architecture: draft.architecture,
            asset_name: draft.asset_name,
            size: draft.size,
            sha256: draft.sha256,
            minimum_client: draft.minimum_client,
            release_sequence: draft.release_sequence,
        })
    }

    /// Key id that selected the trusted public key.
    pub fn key_id(&self) -> &str {
        &self.key_id
    }

    /// Release channel class of the signed tag.
    pub fn channel(&self) -> ManifestChannel {
        self.channel
    }

    /// Signed release tag (the single source of truth for the version).
    pub fn release_tag(&self) -> &str {
        &self.release_tag
    }

    /// Numeric four-part projection of [`Self::release_tag`].
    pub fn version(&self) -> [u32; 4] {
        self.version
    }

    /// Target architecture.
    pub fn architecture(&self) -> Architecture {
        self.architecture
    }

    /// Signed payload asset name.
    pub fn asset_name(&self) -> &str {
        &self.asset_name
    }

    /// Signed payload size in bytes.
    pub fn size(&self) -> u64 {
        self.size
    }

    /// Raw SHA-256 of the payload.
    pub fn sha256(&self) -> [u8; 32] {
        self.sha256
    }

    /// Lowest client version accepted for this release (compared padded).
    pub fn minimum_client(&self) -> [u32; 4] {
        self.minimum_client
    }

    /// Global release sequence of the signed tag.
    pub fn release_sequence(&self) -> u64 {
        self.release_sequence
    }
}

/// Parses a release tag with the same rules as the updater: `v` prefix,
/// ASCII alphanumerics plus `.`/`-`, at most 128 bytes, and a parseable version.
fn parse_tag(tag: &str) -> Option<Version> {
    if tag.is_empty()
        || tag.len() > MAX_TAG_BYTES
        || !tag.starts_with('v')
        || !tag
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'))
    {
        return None;
    }
    Version::parse(tag)
}

fn valid_asset_name(asset_name: &str, architecture: Architecture, release_tag: &str) -> bool {
    if asset_name.is_empty() || asset_name.len() > MAX_ASSET_NAME_BYTES || !asset_name.is_ascii() {
        return false;
    }
    let arch = architecture.as_str();
    let short = format!("OpenTaskbar-{arch}.exe");
    let versioned = format!("OpenTaskbar-{release_tag}-win-{arch}.exe");
    asset_name == short.as_str() || asset_name == versioned.as_str()
}

/// Strictly parses a v1 manifest and returns its validated signed fields and signature.
///
/// The input must be UTF-8 without a BOM, at most [`MAX_MANIFEST_BYTES`], compact
/// JSON with exactly the v1 fields in schema order, and no trailing data.
pub fn parse(bytes: &[u8]) -> Result<(ManifestFields, [u8; 64]), ManifestError> {
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Err(ManifestError::TooLarge);
    }
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return Err(ManifestError::Malformed);
    }
    // The wire contract is UTF-8, so invalid bytes are malformed up front;
    // the cursor separately restricts strings to printable ASCII.
    if std::str::from_utf8(bytes).is_err() {
        return Err(ManifestError::Malformed);
    }
    Cursor::new(bytes).manifest()
}

/// Encodes the signed fields into the **complete** Ed25519 message:
/// [`MANIFEST_DOMAIN`] followed by the positional, length-prefixed encoding.
///
/// Returns `DOMAIN || fields`; callers must not prepend the domain again.
/// Lengths and ASCII are re-validated here; there is no silent truncation.
pub fn canonical_bytes(fields: &ManifestFields) -> Result<Vec<u8>, ManifestError> {
    let mut out = Vec::with_capacity(256);
    out.extend_from_slice(MANIFEST_DOMAIN);
    out.extend_from_slice(&SCHEMA_VERSION.to_le_bytes());
    push_lp16(
        &mut out,
        "key_id",
        fields.key_id.as_bytes(),
        MAX_KEY_ID_BYTES,
    )?;
    push_lp16(
        &mut out,
        "repository",
        REPOSITORY.as_bytes(),
        REPOSITORY.len(),
    )?;
    push_lp16(
        &mut out,
        "channel",
        fields.channel.as_str().as_bytes(),
        MAX_CHANNEL_BYTES,
    )?;
    push_lp16(
        &mut out,
        "release_tag",
        fields.release_tag.as_bytes(),
        MAX_TAG_BYTES,
    )?;
    for part in fields.version {
        out.extend_from_slice(&part.to_le_bytes());
    }
    push_lp16(
        &mut out,
        "artifact_type",
        ARTIFACT_TYPE.as_bytes(),
        MAX_ARTIFACT_TYPE_BYTES,
    )?;
    push_lp16(
        &mut out,
        "architecture",
        fields.architecture.as_str().as_bytes(),
        MAX_ARCHITECTURE_BYTES,
    )?;
    push_lp16(
        &mut out,
        "asset_name",
        fields.asset_name.as_bytes(),
        MAX_ASSET_NAME_BYTES,
    )?;
    out.extend_from_slice(&fields.size.to_le_bytes());
    out.extend_from_slice(&fields.sha256);
    for part in fields.minimum_client {
        out.extend_from_slice(&part.to_le_bytes());
    }
    out.extend_from_slice(&fields.release_sequence.to_le_bytes());
    Ok(out)
}

fn push_lp16(
    out: &mut Vec<u8>,
    field: &'static str,
    value: &[u8],
    max: usize,
) -> Result<(), CanonicalError> {
    if value.is_empty() {
        return Err(CanonicalError::EmptyField(field));
    }
    if !value.is_ascii() {
        return Err(CanonicalError::NonAscii(field));
    }
    if value.len() > max {
        return Err(CanonicalError::FieldTooLong(field));
    }
    let len = u16::try_from(value.len()).map_err(|_| CanonicalError::LengthOverflow(field))?;
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(value);
    Ok(())
}

/// Cursor over the exact v1 wire form. Every accessor rejects anything that is
/// not the canonical spelling (no whitespace, escapes, leading zeros or floats).
struct Cursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    fn byte(&mut self) -> Option<u8> {
        let byte = self.bytes.get(self.pos).copied()?;
        self.pos += 1;
        Some(byte)
    }

    fn expect(&mut self, expected: u8) -> Option<()> {
        (self.byte()? == expected).then_some(())
    }

    /// Reads the next key and requires it to be the field at `index`.
    ///
    /// A known key in the wrong position is either a duplicate (already passed)
    /// or an ordering violation; anything else is an unknown field.
    fn key(&mut self, index: usize) -> Result<(), ManifestError> {
        let key = self.string().ok_or(ManifestError::Malformed)?;
        if key != FIELD_ORDER[index] {
            return Err(match FIELD_ORDER.iter().position(|&known| known == key) {
                Some(seen) if seen < index => ManifestError::DuplicateField,
                Some(_) => ManifestError::NonCanonicalJson,
                None => ManifestError::UnknownField,
            });
        }
        self.expect(b':').ok_or(ManifestError::Malformed)
    }

    fn comma(&mut self) -> Result<(), ManifestError> {
        self.expect(b',').ok_or(ManifestError::Malformed)
    }

    /// Reads a JSON string restricted to printable ASCII without escapes.
    fn string(&mut self) -> Option<&'a str> {
        self.expect(b'"')?;
        let bytes = self.bytes;
        let start = self.pos;
        loop {
            let byte = self.byte()?;
            match byte {
                b'"' => {
                    return std::str::from_utf8(&bytes[start..self.pos - 1]).ok();
                }
                0x20..=0x7E if byte != b'\\' => {}
                _ => return None,
            }
        }
    }

    /// Reads an unsigned decimal integer without leading zeros.
    fn number_u64(&mut self) -> Option<u64> {
        let start = self.pos;
        while let Some(byte) = self.bytes.get(self.pos) {
            if !byte.is_ascii_digit() {
                break;
            }
            self.pos += 1;
        }
        if start == self.pos {
            return None;
        }
        let digits = &self.bytes[start..self.pos];
        if digits.len() > 1 && digits[0] == b'0' {
            return None;
        }
        let mut value = 0u64;
        for digit in digits {
            value = value
                .checked_mul(10)?
                .checked_add(u64::from(*digit - b'0'))?;
        }
        Some(value)
    }

    fn number_u32(&mut self) -> Option<u32> {
        u32::try_from(self.number_u64()?).ok()
    }

    /// Reads exactly four `u32` elements.
    fn version_array(&mut self) -> Option<[u32; 4]> {
        self.expect(b'[')?;
        let mut parts = [0u32; 4];
        let mut index = 0;
        loop {
            let part = self.number_u32()?;
            if index == parts.len() {
                return None;
            }
            parts[index] = part;
            index += 1;
            match self.byte()? {
                b',' => {}
                b']' => break,
                _ => return None,
            }
        }
        (index == parts.len()).then_some(parts)
    }

    fn hex<const N: usize>(&mut self) -> Option<[u8; N]> {
        parse_hex(self.string()?)
    }

    fn manifest(&mut self) -> Result<(ManifestFields, [u8; 64]), ManifestError> {
        self.expect(b'{').ok_or(ManifestError::Malformed)?;

        self.key(0)?;
        if self.number_u32().ok_or(ManifestError::Malformed)? != SCHEMA_VERSION {
            return Err(ManifestError::UnsupportedSchema);
        }
        self.comma()?;

        self.key(1)?;
        let key_id = self.string().ok_or(ManifestError::Malformed)?.to_owned();
        self.comma()?;

        self.key(2)?;
        if self.string().ok_or(ManifestError::Malformed)? != REPOSITORY {
            return Err(ManifestError::InvalidRepository);
        }
        self.comma()?;

        self.key(3)?;
        let channel = ManifestChannel::parse(self.string().ok_or(ManifestError::Malformed)?)
            .ok_or(ManifestError::InvalidChannel)?;
        self.comma()?;

        self.key(4)?;
        let release_tag = self.string().ok_or(ManifestError::Malformed)?.to_owned();
        self.comma()?;

        self.key(5)?;
        let version = self.version_array().ok_or(ManifestError::InvalidVersion)?;
        self.comma()?;

        self.key(6)?;
        if self.string().ok_or(ManifestError::Malformed)? != ARTIFACT_TYPE {
            return Err(ManifestError::InvalidArtifactType);
        }
        self.comma()?;

        self.key(7)?;
        let architecture = Architecture::parse(self.string().ok_or(ManifestError::Malformed)?)
            .ok_or(ManifestError::InvalidArchitecture)?;
        self.comma()?;

        self.key(8)?;
        let asset_name = self.string().ok_or(ManifestError::Malformed)?.to_owned();
        self.comma()?;

        self.key(9)?;
        let size = self.number_u64().ok_or(ManifestError::InvalidSize)?;
        self.comma()?;

        self.key(10)?;
        let sha256 = self
            .hex::<SHA256_BYTES>()
            .ok_or(ManifestError::InvalidDigest)?;
        self.comma()?;

        self.key(11)?;
        let minimum_client = self
            .version_array()
            .ok_or(ManifestError::InvalidMinimumClient)?;
        self.comma()?;

        self.key(12)?;
        let release_sequence = self.number_u64().ok_or(ManifestError::InvalidSequence)?;
        self.comma()?;

        self.key(13)?;
        let signature = self
            .hex::<SIGNATURE_BYTES>()
            .ok_or(ManifestError::InvalidSignature)?;

        self.expect(b'}').ok_or(ManifestError::Malformed)?;
        if self.pos != self.bytes.len() {
            return Err(ManifestError::NonCanonicalJson);
        }

        let fields = ManifestFields::new(ManifestFieldsDraft {
            key_id,
            channel,
            release_tag,
            version,
            architecture,
            asset_name,
            size,
            sha256,
            minimum_client,
            release_sequence,
        })?;
        Ok((fields, signature))
    }
}

/// Parses exactly `2 * N` lowercase hex characters.
const fn parse_hex<const N: usize>(value: &str) -> Option<[u8; N]> {
    let bytes = value.as_bytes();
    if bytes.len() != N * 2 {
        return None;
    }
    let mut out = [0u8; N];
    let mut index = 0;
    while index < N {
        let high = hex_nibble(bytes[index * 2]);
        let low = hex_nibble(bytes[index * 2 + 1]);
        if high == INVALID_HEX || low == INVALID_HEX {
            return None;
        }
        out[index] = (high << 4) | low;
        index += 1;
    }
    Some(out)
}

const INVALID_HEX: u8 = 0xFF;

const fn hex_nibble(byte: u8) -> u8 {
    match byte {
        b'0'..=b'9' => byte - b'0',
        b'a'..=b'f' => byte - b'a' + 10,
        _ => INVALID_HEX,
    }
}

/// Validity of a manifest `key_id`: `[a-z0-9-]`, 3..=32 bytes.
const fn key_id_is_valid(key_id: &str) -> bool {
    let bytes = key_id.as_bytes();
    if bytes.len() < 3 {
        return false;
    }
    if bytes.len() > MAX_KEY_ID_BYTES {
        return false;
    }
    let mut index = 0;
    while index < bytes.len() {
        if !matches!(bytes[index], b'a'..=b'z' | b'0'..=b'9' | b'-') {
            return false;
        }
        index += 1;
    }
    true
}

/// Status of a trusted manifest key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyStatus {
    Active,
    Retired,
    Revoked,
}

/// A public key trusted to sign update manifests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrustedKey {
    pub key_id: &'static str,
    pub public_key: [u8; 32],
    pub status: KeyStatus,
    pub max_sequence: Option<u64>,
}

/// Rejection reason for a runtime public key hex string.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidKeyHex;

impl TrustedKey {
    /// Compile-time constructor for the embedded keyring: the public key hex
    /// is parsed during const evaluation, so invalid input fails the build.
    ///
    /// Runtime callers must use [`TrustedKey::try_new`].
    pub const fn new(
        key_id: &'static str,
        public_key_hex: &'static str,
        status: KeyStatus,
        max_sequence: Option<u64>,
    ) -> Self {
        Self {
            key_id,
            public_key: parse_public_key_hex(public_key_hex),
            status,
            max_sequence,
        }
    }

    /// Runtime constructor for injected keyrings; invalid hex is an error,
    /// never a panic.
    pub fn try_new(
        key_id: &'static str,
        public_key_hex: &'static str,
        status: KeyStatus,
        max_sequence: Option<u64>,
    ) -> Result<Self, InvalidKeyHex> {
        let public_key = parse_hex::<PUBLIC_KEY_BYTES>(public_key_hex).ok_or(InvalidKeyHex)?;
        Ok(Self {
            key_id,
            public_key,
            status,
            max_sequence,
        })
    }
}

/// Production keyring. Intentionally empty until the G3/G4 key ceremony is approved.
pub const PRODUCTION_KEYRING: &[TrustedKey] = &[];

const _: () = assert!(
    keyring_is_valid(PRODUCTION_KEYRING),
    "production keyring violates the trusted-key invariants"
);

/// Whether `key` may authenticate a manifest with `sequence`, per design §11.1.
pub fn usable(key: &TrustedKey, sequence: u64) -> bool {
    match (key.status, key.max_sequence) {
        (KeyStatus::Active, None) => true,
        (KeyStatus::Retired, Some(max)) => sequence <= max,
        _ => false,
    }
}

/// Why a manifest key id could not be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyRejection {
    /// No trusted key carries the manifest key id.
    Unknown,
    /// The key is retired and the manifest sequence is past its maximum.
    Retired,
    /// The key is revoked.
    Revoked,
    /// The keyring violates the trusted-key invariants (e.g. duplicate ids).
    InvalidKeyring,
}

/// Finds `key_id` in `keyring` and applies the [`usable`] sequence predicate.
///
/// The keyring is validated first: duplicate or inconsistent entries fail
/// closed instead of silently selecting the first record.
pub fn find_key<'a>(
    keyring: &'a [TrustedKey],
    key_id: &str,
    sequence: u64,
) -> Result<&'a TrustedKey, KeyRejection> {
    if !keyring_is_valid(keyring) {
        return Err(KeyRejection::InvalidKeyring);
    }
    let Some(key) = keyring.iter().find(|key| key.key_id == key_id) else {
        return Err(KeyRejection::Unknown);
    };
    if usable(key, sequence) {
        return Ok(key);
    }
    Err(match key.status {
        KeyStatus::Revoked => KeyRejection::Revoked,
        KeyStatus::Active | KeyStatus::Retired => KeyRejection::Retired,
    })
}

/// Compile-time keyring invariants: unique, well-formed key ids and a
/// `max_sequence` exactly on retired keys.
const fn keyring_is_valid(keys: &[TrustedKey]) -> bool {
    let mut index = 0;
    while index < keys.len() {
        if !key_id_is_valid(keys[index].key_id) {
            return false;
        }
        let retired = matches!(keys[index].status, KeyStatus::Retired);
        if retired != keys[index].max_sequence.is_some() {
            return false;
        }
        let mut earlier = 0;
        while earlier < index {
            if str_eq(keys[earlier].key_id, keys[index].key_id) {
                return false;
            }
            earlier += 1;
        }
        index += 1;
    }
    true
}

const fn str_eq(left: &str, right: &str) -> bool {
    let left = left.as_bytes();
    let right = right.as_bytes();
    if left.len() != right.len() {
        return false;
    }
    let mut index = 0;
    while index < left.len() {
        if left[index] != right[index] {
            return false;
        }
        index += 1;
    }
    true
}

const fn parse_public_key_hex(hex: &str) -> [u8; PUBLIC_KEY_BYTES] {
    let bytes = hex.as_bytes();
    assert!(
        bytes.len() == PUBLIC_KEY_BYTES * 2,
        "trusted public key must be 64 lowercase hex characters"
    );
    let mut key = [0u8; PUBLIC_KEY_BYTES];
    let mut index = 0;
    while index < PUBLIC_KEY_BYTES {
        let high = hex_nibble(bytes[index * 2]);
        let low = hex_nibble(bytes[index * 2 + 1]);
        assert!(
            high != INVALID_HEX && low != INVALID_HEX,
            "trusted public key must be lowercase hex"
        );
        key[index] = (high << 4) | low;
        index += 1;
    }
    key
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::{ReleaseChannel, Version};

    const TEST_SHA256_HEX: &str =
        "abababababababababababababababababababababababababababababababab";

    fn fixture_draft() -> ManifestFieldsDraft {
        ManifestFieldsDraft {
            key_id: "ot-test-1".to_owned(),
            channel: ManifestChannel::Stable,
            release_tag: "v0.3.6-stable".to_owned(),
            version: [0, 3, 6, 0],
            architecture: Architecture::X64,
            asset_name: "OpenTaskbar-x64.exe".to_owned(),
            size: 12_345_678,
            sha256: [0xAB; SHA256_BYTES],
            minimum_client: [0, 3, 6, 0],
            release_sequence: 42,
        }
    }

    fn valid_json() -> String {
        let sha256 = TEST_SHA256_HEX;
        let signature = "cd".repeat(SIGNATURE_BYTES);
        format!(concat!(
            "{{\"schema_version\":1,\"key_id\":\"ot-test-1\",\"repository\":\"alztrk/opentaskbar\",",
            "\"channel\":\"stable\",\"release_tag\":\"v0.3.6-stable\",\"version\":[0,3,6,0],",
            "\"artifact_type\":\"app-exe\",\"architecture\":\"x64\",\"asset_name\":\"OpenTaskbar-x64.exe\",",
            "\"size\":12345678,\"sha256\":\"{sha256}\",\"minimum_client\":[0,3,6,0],",
            "\"release_sequence\":42,\"signature\":\"{signature}\"}}"
        ))
    }

    fn assert_rejected(json: &str, expected: ManifestError) {
        assert_eq!(parse(json.as_bytes()).unwrap_err(), expected);
    }

    fn decode_hex(value: &str) -> Vec<u8> {
        assert!(value.len().is_multiple_of(2), "odd hex length");
        (0..value.len() / 2)
            .map(|index| u8::from_str_radix(&value[index * 2..index * 2 + 2], 16).unwrap())
            .collect()
    }

    fn expected_canonical() -> Vec<u8> {
        let mut expected = Vec::new();
        expected.extend_from_slice(b"OpenTaskbar-Update-Manifest\0");
        expected.extend_from_slice(&1u32.to_le_bytes());
        expected.extend_from_slice(&9u16.to_le_bytes());
        expected.extend_from_slice(b"ot-test-1");
        expected.extend_from_slice(&18u16.to_le_bytes());
        expected.extend_from_slice(b"alztrk/opentaskbar");
        expected.extend_from_slice(&6u16.to_le_bytes());
        expected.extend_from_slice(b"stable");
        expected.extend_from_slice(&13u16.to_le_bytes());
        expected.extend_from_slice(b"v0.3.6-stable");
        expected.extend_from_slice(&0u32.to_le_bytes());
        expected.extend_from_slice(&3u32.to_le_bytes());
        expected.extend_from_slice(&6u32.to_le_bytes());
        expected.extend_from_slice(&0u32.to_le_bytes());
        expected.extend_from_slice(&7u16.to_le_bytes());
        expected.extend_from_slice(b"app-exe");
        expected.extend_from_slice(&3u16.to_le_bytes());
        expected.extend_from_slice(b"x64");
        expected.extend_from_slice(&19u16.to_le_bytes());
        expected.extend_from_slice(b"OpenTaskbar-x64.exe");
        expected.extend_from_slice(&12_345_678u64.to_le_bytes());
        expected.extend_from_slice(&[0xAB; SHA256_BYTES]);
        expected.extend_from_slice(&0u32.to_le_bytes());
        expected.extend_from_slice(&3u32.to_le_bytes());
        expected.extend_from_slice(&6u32.to_le_bytes());
        expected.extend_from_slice(&0u32.to_le_bytes());
        expected.extend_from_slice(&42u64.to_le_bytes());
        expected
    }

    #[test]
    fn canonical_bytes_golden_vector() {
        let fields = ManifestFields::new(fixture_draft()).unwrap();
        let encoded = canonical_bytes(&fields).unwrap();
        assert!(encoded.starts_with(MANIFEST_DOMAIN));
        assert_eq!(encoded, expected_canonical());
    }

    #[test]
    fn canonical_bytes_includes_domain_exactly_once() {
        let fields = ManifestFields::new(fixture_draft()).unwrap();
        let encoded = canonical_bytes(&fields).unwrap();
        assert!(encoded.starts_with(MANIFEST_DOMAIN));
        let occurrences = encoded
            .windows(MANIFEST_DOMAIN.len())
            .filter(|window| *window == MANIFEST_DOMAIN)
            .count();
        assert_eq!(occurrences, 1);
    }

    #[test]
    fn accessors_expose_validated_fields() {
        let fields = ManifestFields::new(fixture_draft()).unwrap();
        assert_eq!(fields.key_id(), "ot-test-1");
        assert_eq!(fields.channel(), ManifestChannel::Stable);
        assert_eq!(fields.release_tag(), "v0.3.6-stable");
        assert_eq!(fields.version(), [0, 3, 6, 0]);
        assert_eq!(fields.architecture(), Architecture::X64);
        assert_eq!(fields.asset_name(), "OpenTaskbar-x64.exe");
        assert_eq!(fields.size(), 12_345_678);
        assert_eq!(fields.sha256(), [0xAB; SHA256_BYTES]);
        assert_eq!(fields.minimum_client(), [0, 3, 6, 0]);
        assert_eq!(fields.release_sequence(), 42);
    }

    #[test]
    fn parse_accepts_valid_manifest() {
        let (fields, signature) = parse(valid_json().as_bytes()).unwrap();
        assert_eq!(fields, ManifestFields::new(fixture_draft()).unwrap());
        assert_eq!(signature, [0xCD; SIGNATURE_BYTES]);
    }

    #[test]
    fn golden_vectors_roundtrip_and_match_canonical_bytes() {
        let vectors = [
            (
                "stable-x64",
                include_str!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/testdata/update-manifest-v1/stable-x64.json"
                )),
                include_str!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/testdata/update-manifest-v1/stable-x64.hex"
                )),
            ),
            (
                "dev-x86",
                include_str!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/testdata/update-manifest-v1/dev-x86.json"
                )),
                include_str!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/testdata/update-manifest-v1/dev-x86.hex"
                )),
            ),
            (
                "maximal-prerelease-x64",
                include_str!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/testdata/update-manifest-v1/maximal-prerelease-x64.json"
                )),
                include_str!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/testdata/update-manifest-v1/maximal-prerelease-x64.hex"
                )),
            ),
        ];
        for (name, json, expected_hex) in vectors {
            let expected = decode_hex(expected_hex.trim());
            let (fields, signature) =
                parse(json.as_bytes()).unwrap_or_else(|error| panic!("{name}: {error:?}"));
            let canonical = canonical_bytes(&fields).unwrap();
            assert_eq!(canonical, expected, "{name}");
            // parse -> canonicalize -> reparse must be stable.
            let (reparsed, re_signature) = parse(json.as_bytes()).unwrap();
            assert_eq!(reparsed, fields, "{name}");
            assert_eq!(re_signature, signature, "{name}");
            assert_eq!(canonical_bytes(&reparsed).unwrap(), canonical, "{name}");
        }
    }

    #[test]
    fn parse_rejects_oversized_input() {
        let bytes = [b'{'; MAX_MANIFEST_BYTES + 1];
        assert_eq!(parse(&bytes).unwrap_err(), ManifestError::TooLarge);
    }

    #[test]
    fn parse_rejects_bom() {
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice(valid_json().as_bytes());
        assert_eq!(parse(&bytes).unwrap_err(), ManifestError::Malformed);
    }

    #[test]
    fn parse_rejects_non_utf8() {
        let mut bytes = valid_json().into_bytes();
        bytes.push(0xFF);
        assert_eq!(parse(&bytes).unwrap_err(), ManifestError::Malformed);
    }

    #[test]
    fn parse_rejects_duplicate_field() {
        let json = valid_json().replace(
            "\"release_sequence\":42,",
            "\"release_sequence\":42,\"release_sequence\":43,",
        );
        assert_rejected(&json, ManifestError::DuplicateField);
    }

    #[test]
    fn parse_rejects_unknown_field() {
        let json = valid_json().replace("\"size\":12345678,", "\"size\":12345678,\"bogus\":1,");
        assert_rejected(&json, ManifestError::UnknownField);
    }

    #[test]
    fn parse_rejects_out_of_order_fields() {
        let json = valid_json().replace(
            "\"channel\":\"stable\",\"release_tag\":\"v0.3.6-stable\"",
            "\"release_tag\":\"v0.3.6-stable\",\"channel\":\"stable\"",
        );
        assert_rejected(&json, ManifestError::NonCanonicalJson);
    }

    #[test]
    fn parse_rejects_missing_field() {
        let json = valid_json().replace("\"artifact_type\":\"app-exe\",", "");
        assert_rejected(&json, ManifestError::NonCanonicalJson);
    }

    #[test]
    fn parse_rejects_whitespace() {
        let json = valid_json().replace("\"channel\":\"stable\"", "\"channel\": \"stable\"");
        assert_rejected(&json, ManifestError::Malformed);
    }

    #[test]
    fn parse_rejects_escapes() {
        let json =
            valid_json().replace("\"key_id\":\"ot-test-1\"", "\"key_id\":\"ot\\u002dtest-1\"");
        assert_rejected(&json, ManifestError::Malformed);
    }

    #[test]
    fn parse_rejects_uppercase_hex() {
        let json = valid_json().replacen("\"sha256\":\"ab", "\"sha256\":\"AB", 1);
        assert_rejected(&json, ManifestError::InvalidDigest);
    }

    #[test]
    fn parse_rejects_short_version_array() {
        let json = valid_json().replace("\"version\":[0,3,6,0]", "\"version\":[0,3,6]");
        assert_rejected(&json, ManifestError::InvalidVersion);
    }

    #[test]
    fn parse_rejects_long_version_array() {
        let json = valid_json().replace("\"version\":[0,3,6,0]", "\"version\":[0,3,6,0,1]");
        assert_rejected(&json, ManifestError::InvalidVersion);
    }

    #[test]
    fn parse_rejects_trailing_data() {
        assert_rejected(
            &format!("{} ", valid_json()),
            ManifestError::NonCanonicalJson,
        );
    }

    #[test]
    fn parse_rejects_wrong_repository() {
        let json = valid_json().replace("alztrk/opentaskbar", "alztrk/evil");
        assert_rejected(&json, ManifestError::InvalidRepository);
    }

    #[test]
    fn parse_rejects_non_object_and_empty_input() {
        for input in ["", "[]", "null", "{}"] {
            assert!(parse(input.as_bytes()).is_err(), "{input:?}");
        }
    }

    #[test]
    fn parse_rejects_unsupported_schema() {
        let json = valid_json().replace("\"schema_version\":1", "\"schema_version\":2");
        assert_rejected(&json, ManifestError::UnsupportedSchema);
    }

    #[test]
    fn parse_rejects_invalid_architecture_artifact_and_channel() {
        let json = valid_json().replace("\"architecture\":\"x64\"", "\"architecture\":\"arm64\"");
        assert_rejected(&json, ManifestError::InvalidArchitecture);
        let json =
            valid_json().replace("\"artifact_type\":\"app-exe\"", "\"artifact_type\":\"msi\"");
        assert_rejected(&json, ManifestError::InvalidArtifactType);
        let json = valid_json().replace("\"channel\":\"stable\"", "\"channel\":\"beta\"");
        assert_rejected(&json, ManifestError::InvalidChannel);
    }

    #[test]
    fn parse_rejects_invalid_signature_hex() {
        let json = valid_json().replacen("\"signature\":\"cd", "\"signature\":\"CD", 1);
        assert_rejected(&json, ManifestError::InvalidSignature);

        let signature = "cd".repeat(SIGNATURE_BYTES);
        let short = "cd".repeat(SIGNATURE_BYTES - 1);
        let json = valid_json().replace(signature.as_str(), short.as_str());
        assert_rejected(&json, ManifestError::InvalidSignature);
    }

    #[test]
    fn parse_rejects_non_canonical_numbers() {
        for value in ["01", "-1", "1.5", "1e3"] {
            let json = valid_json().replace("\"size\":12345678", &format!("\"size\":{value}"));
            assert!(parse(json.as_bytes()).is_err(), "{value}");
        }
    }

    #[test]
    fn parse_rejects_numeric_overflow() {
        let json = valid_json().replace("\"size\":12345678", "\"size\":18446744073709551616");
        assert_rejected(&json, ManifestError::InvalidSize);
        let json = valid_json().replace(
            "\"release_sequence\":42",
            "\"release_sequence\":18446744073709551616",
        );
        assert_rejected(&json, ManifestError::InvalidSequence);
        let json = valid_json().replace("\"version\":[0,3,6,0]", "\"version\":[0,3,6,4294967296]");
        assert_rejected(&json, ManifestError::InvalidVersion);
    }

    #[test]
    fn parse_rejects_zero_digest_zero_sequence_and_newer_minimum_client() {
        let zero_digest = "00".repeat(SHA256_BYTES);
        let json = valid_json().replace(TEST_SHA256_HEX, zero_digest.as_str());
        assert_rejected(&json, ManifestError::InvalidDigest);
        let json = valid_json().replace("\"release_sequence\":42", "\"release_sequence\":0");
        assert_rejected(&json, ManifestError::InvalidSequence);
        let json = valid_json().replace(
            "\"minimum_client\":[0,3,6,0]",
            "\"minimum_client\":[0,3,7,0]",
        );
        assert_rejected(&json, ManifestError::InvalidMinimumClient);
    }

    #[test]
    fn parse_rejects_duplicate_key_id() {
        let json = valid_json().replace(
            "\"key_id\":\"ot-test-1\",",
            "\"key_id\":\"ot-test-1\",\"key_id\":\"ot-test-2\",",
        );
        assert_rejected(&json, ManifestError::DuplicateField);
    }

    #[test]
    fn parse_rejects_garbage_after_signature() {
        let mut json = valid_json();
        assert_eq!(json.pop(), Some('}'));
        json.push_str(",\"extra\":1}");
        assert_rejected(&json, ManifestError::Malformed);
    }

    #[test]
    fn parse_accepts_x86_and_non_stable_channels() {
        let x86 = valid_json()
            .replace("\"architecture\":\"x64\"", "\"architecture\":\"x86\"")
            .replace("OpenTaskbar-x64.exe", "OpenTaskbar-x86.exe");
        assert!(parse(x86.as_bytes()).is_ok());

        for (channel, tag) in [
            ("dev", "v0.3.6-dev"),
            ("prerelease", "v0.3.6-beta.1"),
            ("commit", "v0.3.6-deadbeef"),
        ] {
            let json = valid_json()
                .replace(
                    "\"channel\":\"stable\"",
                    &format!("\"channel\":\"{channel}\""),
                )
                .replace(
                    "\"release_tag\":\"v0.3.6-stable\"",
                    &format!("\"release_tag\":\"{tag}\""),
                );
            assert!(parse(json.as_bytes()).is_ok(), "{channel}");
        }
    }

    #[test]
    fn size_boundaries() {
        for (size, accepted) in [
            (MIN_APP_EXE_BYTES, true),
            (MIN_APP_EXE_BYTES - 1, false),
            (MAX_APP_EXE_BYTES, true),
            (MAX_APP_EXE_BYTES + 1, false),
        ] {
            let draft = ManifestFieldsDraft {
                size,
                ..fixture_draft()
            };
            assert_eq!(ManifestFields::new(draft).is_ok(), accepted, "{size}");
        }
    }

    #[test]
    fn new_rejects_invariant_violations() {
        let mut draft = fixture_draft();
        draft.key_id = "OT".to_owned();
        assert_eq!(
            ManifestFields::new(draft).unwrap_err(),
            ManifestError::InvalidKeyId
        );

        let mut draft = fixture_draft();
        draft.release_tag = "0.3.6-stable".to_owned();
        assert_eq!(
            ManifestFields::new(draft).unwrap_err(),
            ManifestError::InvalidTag
        );

        let mut draft = fixture_draft();
        draft.channel = ManifestChannel::Dev;
        assert_eq!(
            ManifestFields::new(draft).unwrap_err(),
            ManifestError::InvalidChannel
        );

        let mut draft = fixture_draft();
        draft.version = [0, 3, 6, 1];
        assert_eq!(
            ManifestFields::new(draft).unwrap_err(),
            ManifestError::InvalidVersion
        );

        let mut draft = fixture_draft();
        draft.asset_name = "OpenTaskbar-x86.exe".to_owned();
        assert_eq!(
            ManifestFields::new(draft).unwrap_err(),
            ManifestError::InvalidAssetName
        );

        let mut draft = fixture_draft();
        draft.size = MIN_APP_EXE_BYTES - 1;
        assert_eq!(
            ManifestFields::new(draft).unwrap_err(),
            ManifestError::InvalidSize
        );

        let mut draft = fixture_draft();
        draft.sha256 = [0; SHA256_BYTES];
        assert_eq!(
            ManifestFields::new(draft).unwrap_err(),
            ManifestError::InvalidDigest
        );

        let mut draft = fixture_draft();
        draft.minimum_client = [0, 3, 7, 0];
        assert_eq!(
            ManifestFields::new(draft).unwrap_err(),
            ManifestError::InvalidMinimumClient
        );

        let mut draft = fixture_draft();
        draft.release_sequence = 0;
        assert_eq!(
            ManifestFields::new(draft).unwrap_err(),
            ManifestError::InvalidSequence
        );
    }

    #[test]
    fn lp16_length_prefix_boundaries() {
        let mut out = Vec::new();
        assert_eq!(
            push_lp16(&mut out, "field", &[], MAX_ASSET_NAME_BYTES),
            Err(CanonicalError::EmptyField("field"))
        );

        let max = [b'a'; MAX_ASSET_NAME_BYTES];
        out.clear();
        assert_eq!(
            push_lp16(&mut out, "field", &max, MAX_ASSET_NAME_BYTES),
            Ok(())
        );
        assert_eq!(&out[..2], &(MAX_ASSET_NAME_BYTES as u16).to_le_bytes()[..]);
        assert_eq!(&out[2..], max.as_slice());

        let above_max = [b'a'; MAX_ASSET_NAME_BYTES + 1];
        assert_eq!(
            push_lp16(&mut out, "field", &above_max, MAX_ASSET_NAME_BYTES),
            Err(CanonicalError::FieldTooLong("field"))
        );
        assert_eq!(
            push_lp16(&mut out, "field", b"caf\xC3\xA9", MAX_ASSET_NAME_BYTES),
            Err(CanonicalError::NonAscii("field"))
        );

        let overflow = "a".repeat(usize::from(u16::MAX) + 1).into_bytes();
        assert_eq!(
            push_lp16(&mut out, "field", &overflow, usize::MAX),
            Err(CanonicalError::LengthOverflow("field"))
        );
    }

    #[test]
    fn asset_name_accepts_maximal_template() {
        let tag = format!("v0.0.0-{}", "a".repeat(MAX_TAG_BYTES - "v0.0.0-".len()));
        assert_eq!(tag.len(), MAX_TAG_BYTES);
        let asset_name = format!("OpenTaskbar-{tag}-win-x64.exe");
        assert_eq!(asset_name.len(), 152);
        let draft = ManifestFieldsDraft {
            channel: ManifestChannel::Prerelease,
            release_tag: tag,
            version: [0, 0, 0, 0],
            asset_name,
            minimum_client: [0, 0, 0, 0],
            ..fixture_draft()
        };
        assert!(ManifestFields::new(draft).is_ok());
    }

    #[test]
    fn asset_name_rejects_over_limit() {
        let mut draft = fixture_draft();
        draft.asset_name = "x".repeat(MAX_ASSET_NAME_BYTES + 1);
        assert_eq!(
            ManifestFields::new(draft).unwrap_err(),
            ManifestError::InvalidAssetName
        );
    }

    fn trusted(key_id: &'static str, status: KeyStatus, max_sequence: Option<u64>) -> TrustedKey {
        TrustedKey {
            key_id,
            public_key: [0x42; 32],
            status,
            max_sequence,
        }
    }

    #[test]
    fn production_keyring_is_empty() {
        assert!(PRODUCTION_KEYRING.is_empty());
    }

    #[test]
    fn trusted_key_parses_public_key_hex() {
        let key = TrustedKey::try_new(
            "ot-test",
            "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff",
            KeyStatus::Active,
            None,
        )
        .unwrap();
        assert_eq!(key.public_key[0], 0x00);
        assert_eq!(key.public_key[1], 0x11);
        assert_eq!(key.public_key[16], 0x00);
        assert_eq!(key.public_key[31], 0xFF);
    }

    #[test]
    fn trusted_key_try_new_rejects_invalid_hex() {
        assert_eq!(
            TrustedKey::try_new("ot-test", "zz", KeyStatus::Active, None).unwrap_err(),
            InvalidKeyHex
        );
        assert_eq!(
            TrustedKey::try_new(
                "ot-test",
                "ABABABABABABABABABABABABABABABABABABABABABABABABABABABABABABABAB",
                KeyStatus::Active,
                None,
            )
            .unwrap_err(),
            InvalidKeyHex
        );
    }

    const CONST_TRUSTED_KEY: TrustedKey = TrustedKey::new(
        "ot-const",
        "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff",
        KeyStatus::Active,
        None,
    );

    #[test]
    fn trusted_key_new_parses_in_const_context() {
        assert_eq!(CONST_TRUSTED_KEY.public_key[0], 0x00);
        assert_eq!(CONST_TRUSTED_KEY.public_key[31], 0xFF);
    }

    #[test]
    fn canonical_errors_convert_to_manifest_errors() {
        let canonical = CanonicalError::FieldTooLong("asset_name");
        assert_eq!(
            ManifestError::from(canonical),
            ManifestError::Canonical(canonical)
        );
    }

    #[test]
    fn keyring_status_predicate_boundaries() {
        let active = trusted("ot-active", KeyStatus::Active, None);
        let retired = trusted("ot-retired", KeyStatus::Retired, Some(7));
        let revoked = trusted("ot-revoked", KeyStatus::Revoked, None);

        assert!(usable(&active, 0));
        assert!(usable(&active, u64::MAX));
        assert!(usable(&retired, 0));
        assert!(usable(&retired, 7));
        assert!(!usable(&retired, 8));
        assert!(!usable(&revoked, 0));
        assert!(!usable(&revoked, u64::MAX));
    }

    #[test]
    fn key_lookup_rejects_unknown_retired_and_revoked() {
        let keys = [
            trusted("ot-active", KeyStatus::Active, None),
            trusted("ot-retired", KeyStatus::Retired, Some(7)),
            trusted("ot-revoked", KeyStatus::Revoked, None),
        ];
        assert!(find_key(&keys, "ot-active", 0).is_ok());
        assert!(find_key(&keys, "ot-retired", 7).is_ok());
        assert_eq!(
            find_key(&keys, "ot-retired", 8).unwrap_err(),
            KeyRejection::Retired
        );
        assert_eq!(
            find_key(&keys, "ot-revoked", 0).unwrap_err(),
            KeyRejection::Revoked
        );
        assert_eq!(
            find_key(&keys, "ot-missing", 0).unwrap_err(),
            KeyRejection::Unknown
        );
    }

    #[test]
    fn find_key_rejects_invalid_keyring() {
        let duplicate = [
            trusted("ot-key", KeyStatus::Active, None),
            trusted("ot-key", KeyStatus::Active, None),
        ];
        assert_eq!(
            find_key(&duplicate, "ot-key", 0).unwrap_err(),
            KeyRejection::InvalidKeyring
        );
    }

    #[test]
    fn keyring_validation_rejects_duplicates_and_bad_status() {
        let duplicate = [
            trusted("ot-key", KeyStatus::Active, None),
            trusted("ot-key", KeyStatus::Active, None),
        ];
        assert!(!keyring_is_valid(&duplicate));

        let active_with_max = [trusted("ot-key", KeyStatus::Active, Some(5))];
        assert!(!keyring_is_valid(&active_with_max));

        let retired_without_max = [trusted("ot-key", KeyStatus::Retired, None)];
        assert!(!keyring_is_valid(&retired_without_max));

        let valid = [trusted("ot-key", KeyStatus::Retired, Some(5))];
        assert!(keyring_is_valid(&valid));
    }

    #[test]
    fn class_orders_dev_before_prerelease_before_commit_before_stable() {
        let dev = Version {
            channel: ReleaseChannel::Dev(3),
            ..Version::default()
        };
        let prerelease = Version {
            channel: ReleaseChannel::Prerelease(1),
            ..Version::default()
        };
        let commit = Version {
            channel: ReleaseChannel::Commit(0xDEAD_BEEF),
            ..Version::default()
        };
        let stable = Version {
            channel: ReleaseChannel::Stable,
            ..Version::default()
        };
        assert!(class(dev) < class(prerelease));
        assert!(class(prerelease) < class(commit));
        assert!(class(commit) < class(stable));
        // The channel payload never affects the class.
        assert_eq!(
            class(dev),
            class(Version {
                channel: ReleaseChannel::Dev(9),
                ..dev
            })
        );
    }

    #[test]
    fn final_key_orders_numeric_first_then_class() {
        let older_stable = Version {
            major: 0,
            minor: 6,
            build: 0,
            revision: 0,
            channel: ReleaseChannel::Stable,
        };
        let newer_dev = Version {
            major: 0,
            minor: 7,
            build: 0,
            revision: 0,
            channel: ReleaseChannel::Dev(0),
        };
        assert!(final_key(newer_dev) > final_key(older_stable));

        let prerelease = Version {
            channel: ReleaseChannel::Prerelease(9),
            ..older_stable
        };
        let commit = Version {
            channel: ReleaseChannel::Commit(1),
            ..older_stable
        };
        assert!(final_key(commit) > final_key(prerelease));

        // Commit payloads collapse to one class: SHA-derived values never order builds.
        let low_sha = Version {
            channel: ReleaseChannel::Commit(7),
            ..older_stable
        };
        let high_sha = Version {
            channel: ReleaseChannel::Commit(8),
            ..older_stable
        };
        assert_eq!(final_key(low_sha), final_key(high_sha));
    }
}
