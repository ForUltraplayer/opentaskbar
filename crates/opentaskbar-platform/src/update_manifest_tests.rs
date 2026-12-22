use super::*;
use crate::update::{ReleaseChannel, Version};

const TEST_SHA256_HEX: &str = "abababababababababababababababababababababababababababababababab";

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
    format!(
        concat!(
            "{{\"schema_version\":1,\"key_id\":\"ot-test-1\",\"repository\":\"alztrk/opentaskbar\",",
            "\"channel\":\"stable\",\"release_tag\":\"v0.3.6-stable\",\"version\":[0,3,6,0],",
            "\"artifact_type\":\"app-exe\",\"architecture\":\"x64\",\"asset_name\":\"OpenTaskbar-x64.exe\",",
            "\"size\":12345678,\"sha256\":\"{sha256}\",\"minimum_client\":[0,3,6,0],",
            "\"release_sequence\":42,\"signature\":\"{signature}\"}}"
        ),
        sha256 = sha256,
        signature = signature,
    )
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

fn encode_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(out, "{byte:02x}").unwrap();
    }
    out
}

/// Independent reader for the canonical encoding (design §6.2). The golden
/// hex is decoded here without touching the production encoder, so the JSON
/// fixture and the byte fixture must agree on their own.
struct CanonicalReader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> CanonicalReader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    fn take(&mut self, len: usize) -> &'a [u8] {
        let value = &self.bytes[self.pos..self.pos + len];
        self.pos += len;
        value
    }

    fn u16(&mut self) -> u16 {
        u16::from_le_bytes(self.take(2).try_into().unwrap())
    }

    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take(4).try_into().unwrap())
    }

    fn u64(&mut self) -> u64 {
        u64::from_le_bytes(self.take(8).try_into().unwrap())
    }

    fn lp16(&mut self, max: usize) -> String {
        let len = usize::from(self.u16());
        assert!((1..=max).contains(&len));
        std::str::from_utf8(self.take(len)).unwrap().to_owned()
    }
}

fn decoded_fields(bytes: &[u8]) -> ManifestFieldsDraft {
    let mut reader = CanonicalReader::new(bytes);
    assert_eq!(reader.take(MANIFEST_DOMAIN.len()), MANIFEST_DOMAIN);
    assert_eq!(reader.u32(), SCHEMA_VERSION);
    let key_id = reader.lp16(MAX_KEY_ID_BYTES);
    assert_eq!(reader.lp16(REPOSITORY.len()), REPOSITORY);
    let channel = ManifestChannel::parse(&reader.lp16(MAX_CHANNEL_BYTES)).unwrap();
    let release_tag = reader.lp16(MAX_TAG_BYTES);
    let version = [reader.u32(), reader.u32(), reader.u32(), reader.u32()];
    assert_eq!(reader.lp16(MAX_ARTIFACT_TYPE_BYTES), ARTIFACT_TYPE);
    let architecture = Architecture::parse(&reader.lp16(MAX_ARCHITECTURE_BYTES)).unwrap();
    let asset_name = reader.lp16(MAX_ASSET_NAME_BYTES);
    let size = reader.u64();
    let sha256: [u8; SHA256_BYTES] = reader.take(SHA256_BYTES).try_into().unwrap();
    let minimum_client = [reader.u32(), reader.u32(), reader.u32(), reader.u32()];
    let release_sequence = reader.u64();
    assert_eq!(reader.pos, bytes.len());
    ManifestFieldsDraft {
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
    }
}

fn draft_json(draft: &ManifestFieldsDraft, signature_hex: &str) -> String {
    let [major, minor, build, revision] = draft.version;
    let [min_major, min_minor, min_build, min_revision] = draft.minimum_client;
    let schema = SCHEMA_VERSION;
    let key_id = &draft.key_id;
    let repository = REPOSITORY;
    let channel = draft.channel.as_str();
    let tag = &draft.release_tag;
    let artifact = ARTIFACT_TYPE;
    let architecture = draft.architecture.as_str();
    let asset = &draft.asset_name;
    let size = draft.size;
    let sha256 = encode_hex(&draft.sha256);
    let sequence = draft.release_sequence;
    format!(
        concat!(
            "{{\"schema_version\":{schema},\"key_id\":\"{key_id}\",\"repository\":\"{repository}\",",
            "\"channel\":\"{channel}\",\"release_tag\":\"{tag}\",\"version\":[{major},{minor},{build},{revision}],",
            "\"artifact_type\":\"{artifact}\",\"architecture\":\"{architecture}\",\"asset_name\":\"{asset}\",",
            "\"size\":{size},\"sha256\":\"{sha256}\",\"minimum_client\":[{min_major},{min_minor},{min_build},{min_revision}],",
            "\"release_sequence\":{sequence},\"signature\":\"{signature_hex}\"}}"
        ),
        schema = schema,
        key_id = key_id,
        repository = repository,
        channel = channel,
        tag = tag,
        major = major,
        minor = minor,
        build = build,
        revision = revision,
        artifact = artifact,
        architecture = architecture,
        asset = asset,
        size = size,
        sha256 = sha256,
        min_major = min_major,
        min_minor = min_minor,
        min_build = min_build,
        min_revision = min_revision,
        sequence = sequence,
        signature_hex = signature_hex,
    )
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

        // Independent direction: decode the golden bytes, rebuild the wire
        // JSON from them and reparse. The values must survive the full loop.
        let decoded_draft = decoded_fields(&expected);
        let decoded = ManifestFields::new(decoded_draft.clone()).unwrap();
        assert_eq!(decoded, fields, "{name}");
        let rebuilt = draft_json(&decoded_draft, &encode_hex(&signature));
        let (reparsed, re_signature) = parse(rebuilt.as_bytes()).unwrap();
        assert_eq!(reparsed, fields, "{name}");
        assert_eq!(re_signature, signature, "{name}");
    }
}

#[test]
fn parse_rejects_oversized_input() {
    let bytes = vec![b'{'; MAX_MANIFEST_BYTES + 1];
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
    let json = valid_json().replace("\"key_id\":\"ot-test-1\"", "\"key_id\":\"ot\\u002dtest-1\"");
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
    let json = valid_json().replace("\"artifact_type\":\"app-exe\"", "\"artifact_type\":\"msi\"");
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
    assert_eq!(
        PRODUCTION_KEYRING.len(),
        0,
        "production keyring must stay empty until the key ceremony"
    );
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
