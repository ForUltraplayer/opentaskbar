//! Signed update manifest v1: strict JSON wire parsing, canonical byte
//! encoding, trusted-key model and version-class ordering helpers.
//!
//! The wire format and the canonical encoding follow the frozen G1 contract in
//! `SIGNED-MANIFEST-DESIGN.md` (§5.3/§5.4/§6). This module is staged ahead of
//! the updater integration: Ed25519 verification and `InstallRequest`
//! construction are deliberately not part of this slice.
// Const-qualification cannot be validated in this environment (no build is
// run for this slice); the integration slice decides it against the final code.
#![allow(clippy::missing_const_for_fn)]

use crate::update::{
    MAX_PAYLOAD_BYTES, MAX_TAG_BYTES, REPOSITORY, ReleaseChannel, Version, valid_tag,
};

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
const MAX_ARTIFACT_TYPE_BYTES: usize = 7;
const MAX_ARCHITECTURE_BYTES: usize = 3;
const MAX_ASSET_NAME_BYTES: usize = 192;
const MAX_APP_EXE_BYTES: u64 = MAX_PAYLOAD_BYTES as u64;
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

/// Parses a release tag with the updater's exact rules (`update::valid_tag`),
/// returning the parsed version on success.
fn parse_tag(tag: &str) -> Option<Version> {
    if valid_tag(tag) {
        Version::parse(tag)
    } else {
        None
    }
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
#[path = "update_manifest_tests.rs"]
mod tests;
