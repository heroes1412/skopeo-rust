//! Manifest format detection, ambiguity validation and digest computation,
//! ported from containers/image v5.42 (`internal/manifest/manifest.go`,
//! `internal/manifest/common.go`) and `containers/libtrust`.
//!
//! c/image v5.42 (vendored by skopeo v1.25.x) hardened two things that this
//! module mirrors:
//! - `ValidateUnambiguousManifestFormat` also rejects a `signatures` field in
//!   formats that do not allow it;
//! - the digest of a signed schema1 manifest is computed over the libtrust JWS
//!   payload only after verifying that the payload describes the same
//!   manifest as the served blob. Without that check a registry could serve a
//!   body that differs from the digested payload, breaking digest pinning.

use std::fmt;

use anyhow::{bail, Context, Result};
use base64::Engine as _;
use serde::de::{Deserializer, MapAccess, Visitor};
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::manifest::{
    MEDIA_TYPE_DOCKER_CONFIG, MEDIA_TYPE_DOCKER_INDEX, MEDIA_TYPE_DOCKER_MANIFEST,
    MEDIA_TYPE_DOCKER_V2S1, MEDIA_TYPE_DOCKER_V2S1_SIGNED, MEDIA_TYPE_OCI_CONFIG,
    MEDIA_TYPE_OCI_INDEX, MEDIA_TYPE_OCI_MANIFEST,
};

/// Bit mask of "essential" manifest fields a format may contain
/// (`AllowedManifestFields`).
pub type AllowedFields = u32;
pub const ALLOWED_CONFIG: AllowedFields = 1 << 0;
pub const ALLOWED_FS_LAYERS: AllowedFields = 1 << 1;
pub const ALLOWED_HISTORY: AllowedFields = 1 << 2;
pub const ALLOWED_LAYERS: AllowedFields = 1 << 3;
pub const ALLOWED_MANIFESTS: AllowedFields = 1 << 4;
pub const ALLOWED_SIGNATURES: AllowedFields = 1 << 5;
const ALLOWED_FIRST_UNUSED_BIT: AllowedFields = 1 << 6;

/// The essential fields, in the order c/image reports them.
const ESSENTIAL_FIELDS: [(&str, AllowedFields); 6] = [
    ("config", ALLOWED_CONFIG),
    ("fsLayers", ALLOWED_FS_LAYERS),
    ("history", ALLOWED_HISTORY),
    ("layers", ALLOWED_LAYERS),
    ("manifests", ALLOWED_MANIFESTS),
    ("signatures", ALLOWED_SIGNATURES),
];

/// Top-level object entries in document order, recording only whether each
/// value is JSON `null` (Go's `any` field stays nil for `null`).
struct TopLevelEntries(Vec<(String, bool)>);

impl<'de> Deserialize<'de> for TopLevelEntries {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct EntriesVisitor;
        impl<'de> Visitor<'de> for EntriesVisitor {
            type Value = TopLevelEntries;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON object")
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(TopLevelEntries(Vec::new()))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut entries = Vec::new();
                while let Some(key) = map.next_key::<String>()? {
                    let value: Value = map.next_value()?;
                    entries.push((key, value.is_null()));
                }
                Ok(TopLevelEntries(entries))
            }
        }
        deserializer.deserialize_any(EntriesVisitor)
    }
}

/// Go's `encoding/json` matches struct fields case-insensitively using
/// Unicode simple folding (`bytes.EqualFold`).
fn fold_eq(a: &str, b: &str) -> bool {
    fn fold(c: char) -> char {
        match c {
            '\u{017F}' => 's', // LATIN SMALL LETTER LONG S
            '\u{212A}' => 'k', // KELVIN SIGN
            _ => c.to_lowercase().next().unwrap_or(c),
        }
    }
    a.chars().count() == b.chars().count() && a.chars().zip(b.chars()).all(|(x, y)| fold(x) == fold(y))
}

/// `ValidateUnambiguousManifestFormat`: reject manifests (incl. multi-arch)
/// that contain any known essential format field other than the `allowed`
/// ones. `expected_mime_type` is used only for diagnostics.
pub fn validate_unambiguous_manifest_format(
    manifest: &[u8],
    expected_mime_type: &str,
    allowed: AllowedFields,
) -> Result<()> {
    if allowed >= ALLOWED_FIRST_UNUSED_BIT {
        bail!("internal error: invalid allowedManifestFields value {allowed:#x}");
    }
    let entries: TopLevelEntries = serde_json::from_slice(manifest)?;
    // Each struct field takes the value of the last matching key.
    let mut present = [false; ESSENTIAL_FIELDS.len()];
    for (key, is_null) in &entries.0 {
        for (i, (name, _)) in ESSENTIAL_FIELDS.iter().enumerate() {
            if fold_eq(key, name) {
                present[i] = !is_null;
            }
        }
    }
    let unexpected: Vec<&str> = ESSENTIAL_FIELDS
        .iter()
        .zip(present)
        .filter(|((_, bit), present)| *present && allowed & bit == 0)
        .map(|((name, _), _)| *name)
        .collect();
    if !unexpected.is_empty() {
        let quoted: Vec<String> = unexpected.iter().map(|n| format!("{n:?}")).collect();
        bail!(
            "rejecting ambiguous manifest, unexpected fields []string{{{}}} in supposedly {expected_mime_type}",
            quoted.join(", ")
        );
    }
    Ok(())
}

/// `GuessMIMEType`: the manifest's MIME type from its contents alone, or ""
/// if it cannot be determined.
pub fn guess_mime_type(manifest: &[u8]) -> String {
    let Ok(Value::Object(meta)) = serde_json::from_slice::<Value>(manifest) else {
        return String::new();
    };
    let field = |name: &str| -> Option<&Value> {
        // Go: last case-insensitive match wins.
        meta.iter().filter(|(k, _)| fold_eq(k, name)).map(|(_, v)| v).last()
    };
    let media_type = match field("mediaType") {
        None | Some(Value::Null) => "",
        Some(Value::String(s)) => s.as_str(),
        Some(_) => return String::new(),
    };
    if matches!(
        media_type,
        MEDIA_TYPE_DOCKER_MANIFEST | MEDIA_TYPE_DOCKER_INDEX | MEDIA_TYPE_OCI_MANIFEST | MEDIA_TYPE_OCI_INDEX
    ) {
        return media_type.to_string();
    }
    let schema_version = match field("schemaVersion") {
        None | Some(Value::Null) => 0,
        Some(Value::Number(n)) => match n.as_i64() {
            Some(v) => v,
            None => return String::new(),
        },
        Some(_) => return String::new(),
    };
    match schema_version {
        1 => {
            if matches!(field("signatures"), Some(v) if !v.is_null()) {
                MEDIA_TYPE_DOCKER_V2S1_SIGNED.to_string()
            } else {
                MEDIA_TYPE_DOCKER_V2S1.to_string()
            }
        }
        2 => {
            // Go decodes into typed structs: a wrongly-typed field is an
            // unmarshal error, which makes the guess "".
            let config_media_type = match field("config") {
                None | Some(Value::Null) => "",
                Some(Value::Object(c)) => {
                    match c.iter().filter(|(k, _)| fold_eq(k, "mediaType")).map(|(_, v)| v).last() {
                        None | Some(Value::Null) => "",
                        Some(Value::String(s)) => s.as_str(),
                        Some(_) => return String::new(),
                    }
                }
                Some(_) => return String::new(),
            };
            match config_media_type {
                MEDIA_TYPE_OCI_CONFIG => return MEDIA_TYPE_OCI_MANIFEST.to_string(),
                MEDIA_TYPE_DOCKER_CONFIG => return MEDIA_TYPE_DOCKER_MANIFEST.to_string(),
                _ => {}
            }
            let has_manifests = match field("manifests") {
                None | Some(Value::Null) => false,
                Some(Value::Array(m)) => !m.is_empty(),
                Some(_) => return String::new(),
            };
            if has_manifests {
                if config_media_type.is_empty() {
                    return MEDIA_TYPE_OCI_INDEX.to_string();
                }
                return config_media_type.to_string();
            }
            MEDIA_TYPE_OCI_MANIFEST.to_string()
        }
        _ => String::new(),
    }
}

/// libtrust `joseBase64UrlDecode`.
fn jose_base64url_decode(s: &str) -> Result<Vec<u8>> {
    let mut s: String = s.chars().filter(|c| *c != '\n' && *c != ' ').collect();
    match s.len() % 4 {
        0 => {}
        2 => s.push_str("=="),
        3 => s.push('='),
        _ => bail!("illegal base64url string"),
    }
    Ok(base64::engine::general_purpose::URL_SAFE.decode(s.as_bytes())?)
}

/// libtrust `ParsePrettySignature(content, "signatures")` + `Payload()`:
/// the bytes the JWS signatures cover, reconstructed from the protected
/// headers' `formatLength` / `formatTail`.
fn parse_pretty_signature_payload(content: &[u8]) -> Result<Vec<u8>> {
    let content_map: Map<String, Value> = serde_json::from_slice(content)
        .map_err(|e| anyhow::anyhow!("error unmarshalling content: {e}"))?;
    let Some(sig_message) = content_map.get("signatures") else {
        bail!("missing signature key");
    };
    let blocks: Vec<Value> = match sig_message {
        Value::Null => Vec::new(),
        Value::Array(blocks) => blocks.clone(),
        _ => bail!("error unmarshalling signatures: expected an array"),
    };

    let mut format_length: i64 = 0;
    let mut format_tail: Vec<u8> = Vec::new();
    for block in &blocks {
        let protected = match block {
            Value::Object(fields) => fields
                .iter()
                .filter(|(k, _)| fold_eq(k, "protected"))
                .map(|(_, v)| v)
                .last()
                .map(|v| match v {
                    Value::String(s) => Ok(s.clone()),
                    Value::Null => Ok(String::new()),
                    _ => Err(anyhow::anyhow!("error unmarshalling signatures: protected is not a string")),
                })
                .transpose()?
                .unwrap_or_default(),
            Value::Null => String::new(),
            _ => bail!("error unmarshalling signatures: signature is not an object"),
        };
        let protected_bytes = jose_base64url_decode(&protected)
            .map_err(|e| anyhow::anyhow!("base64 decode error: {e}"))?;
        let header: Map<String, Value> = serde_json::from_slice(&protected_bytes)
            .map_err(|e| anyhow::anyhow!("error unmarshalling protected header: {e}"))?;
        // `readIntFromMap`: JSON numbers decode as float64, then truncate.
        let length = match header.get("formatLength") {
            Some(Value::Number(n)) => n.as_f64().map(|f| f as i64),
            _ => None,
        }
        .context("missing formatted length")?;
        let encoded_tail = match header.get("formatTail") {
            Some(Value::String(s)) => s.clone(),
            _ => bail!("missing formatted tail"),
        };
        let tail = jose_base64url_decode(&encoded_tail)
            .map_err(|e| anyhow::anyhow!("base64 decode error on tail: {e}"))?;
        if format_length == 0 {
            format_length = length;
        } else if format_length != length {
            bail!("conflicting format length");
        }
        if format_tail.is_empty() {
            format_tail = tail;
        } else if format_tail != tail {
            bail!("conflicting format tail");
        }
    }
    if format_length < 0 || format_length as usize > content.len() {
        bail!("invalid format length");
    }
    let mut formatted = content[..format_length as usize].to_vec();
    formatted.extend_from_slice(&format_tail);
    Ok(formatted)
}

/// A JSON object decoded the way Go decodes into `map[string]any`:
/// `None` for top-level `null` (a nil map).
fn go_object(bytes: &[u8]) -> Result<Option<Map<String, Value>>> {
    match serde_json::from_slice::<Value>(bytes)? {
        Value::Null => Ok(None),
        Value::Object(map) => Ok(Some(map)),
        other => bail!(
            "json: cannot unmarshal {} into Go value of type map[string]interface {{}}",
            match other {
                Value::Array(_) => "array",
                Value::String(_) => "string",
                Value::Number(_) => "number",
                _ => "bool",
            }
        ),
    }
}

/// `reflect.DeepEqual` over values decoded by Go's `encoding/json`
/// (all numbers are float64).
fn go_json_deep_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| go_json_deep_equal(x, y))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter().all(|(k, v)| y.get(k).map(|w| go_json_deep_equal(v, w)).unwrap_or(false))
        }
        _ => a == b,
    }
}

/// `ensureSchema1BlobMatchesPayload`.
fn ensure_schema1_blob_matches_payload(manifest_blob: &[u8], payload: &[u8]) -> Result<()> {
    let mut manifest = go_object(manifest_blob)?;
    if let Some(map) = manifest.as_mut() {
        map.shift_remove("signatures");
    }
    let payload = go_object(payload)?;
    let equal = match (&manifest, &payload) {
        (None, None) => true,
        (Some(a), Some(b)) => go_json_deep_equal(&Value::Object(a.clone()), &Value::Object(b.clone())),
        _ => false,
    };
    if !equal {
        bail!("schema1 manifest signature payload does not match the manifest contents");
    }
    Ok(())
}

/// `Schema1SignedManifestPayload`: the libtrust JWS payload of a signed
/// schema1 manifest (the bytes its digest is computed over), after verifying
/// that the payload describes the same manifest as `manifest_blob`.
pub fn schema1_signed_manifest_payload(manifest_blob: &[u8]) -> Result<Vec<u8>> {
    let payload = parse_pretty_signature_payload(manifest_blob)?;
    ensure_schema1_blob_matches_payload(manifest_blob, &payload)?;
    Ok(payload)
}

/// `manifest.DigestWithAlgorithm`: the manifest digest as `algorithm:hex`,
/// with signed schema1 manifests digested over their verified JWS payload.
pub fn digest_with_algorithm(manifest: &[u8], algorithm: &str) -> Result<String> {
    let mut bytes = manifest.to_vec();
    if guess_mime_type(manifest) == MEDIA_TYPE_DOCKER_V2S1_SIGNED {
        validate_unambiguous_manifest_format(
            manifest,
            MEDIA_TYPE_DOCKER_V2S1_SIGNED,
            ALLOWED_FS_LAYERS | ALLOWED_HISTORY | ALLOWED_SIGNATURES,
        )?;
        bytes = schema1_signed_manifest_payload(manifest)?;
    }
    Ok(format!(
        "{algorithm}:{}",
        crate::digest::digest_bytes_with(algorithm, &bytes)?
    ))
}

/// `manifest.Digest`: [`digest_with_algorithm`] with sha256.
pub fn digest(manifest: &[u8]) -> Result<String> {
    digest_with_algorithm(manifest, "sha256")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b64(data: &[u8]) -> String {
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(data)
    }

    /// Build a libtrust-style "pretty" signed schema1 manifest whose JWS
    /// payload is `payload` (pretty-printed, closing brace as the tail).
    fn signed_schema1(payload: &str, served_body: &str) -> Vec<u8> {
        // libtrust: formatLength = offset of the final "\n}" in the payload,
        // formatTail = the rest.
        let cut = payload.rfind("\n}").unwrap();
        let tail = &payload[cut..];
        let protected = format!(
            r#"{{"formatLength":{cut},"formatTail":"{}","time":"2024-01-01T00:00:00Z"}}"#,
            b64(tail.as_bytes())
        );
        let body_cut = served_body.rfind("\n}").unwrap();
        format!(
            "{},\n   \"signatures\": [{{\"header\": {{\"alg\": \"ES256\"}}, \"signature\": \"x\", \"protected\": \"{}\"}}]\n}}",
            &served_body[..body_cut],
            b64(protected.as_bytes())
        )
        .into_bytes()
    }

    const PAYLOAD: &str = "{\n   \"schemaVersion\": 1,\n   \"name\": \"library/busybox\",\n   \"tag\": \"latest\",\n   \"architecture\": \"amd64\",\n   \"fsLayers\": [],\n   \"history\": []\n}";

    #[test]
    fn guess_mime_type_matches_c_image() {
        assert_eq!(guess_mime_type(br#"{"schemaVersion":1}"#), MEDIA_TYPE_DOCKER_V2S1);
        assert_eq!(
            guess_mime_type(br#"{"schemaVersion":1,"signatures":[]}"#),
            MEDIA_TYPE_DOCKER_V2S1_SIGNED
        );
        assert_eq!(
            guess_mime_type(br#"{"schemaVersion":1,"signatures":null}"#),
            MEDIA_TYPE_DOCKER_V2S1
        );
        assert_eq!(
            guess_mime_type(format!(r#"{{"schemaVersion":2,"mediaType":"{MEDIA_TYPE_DOCKER_MANIFEST}"}}"#).as_bytes()),
            MEDIA_TYPE_DOCKER_MANIFEST
        );
        assert_eq!(
            guess_mime_type(format!(r#"{{"schemaVersion":2,"config":{{"mediaType":"{MEDIA_TYPE_OCI_CONFIG}"}}}}"#).as_bytes()),
            MEDIA_TYPE_OCI_MANIFEST
        );
        assert_eq!(guess_mime_type(br#"{"schemaVersion":2,"manifests":[{}]}"#), MEDIA_TYPE_OCI_INDEX);
        assert_eq!(guess_mime_type(br#"{"schemaVersion":2}"#), MEDIA_TYPE_OCI_MANIFEST);
        assert_eq!(guess_mime_type(br#"{"schemaVersion":3}"#), "");
        assert_eq!(guess_mime_type(b"[]"), "");
    }

    #[test]
    fn ambiguity_rejects_unexpected_fields() {
        let ok = br#"{"schemaVersion":2,"config":{},"layers":[]}"#;
        validate_unambiguous_manifest_format(ok, MEDIA_TYPE_OCI_MANIFEST, ALLOWED_CONFIG | ALLOWED_LAYERS).unwrap();

        // New in c/image 5.42: "signatures" is an essential field.
        let with_sigs = br#"{"schemaVersion":2,"config":{},"layers":[],"signatures":[]}"#;
        let err = validate_unambiguous_manifest_format(with_sigs, MEDIA_TYPE_OCI_MANIFEST, ALLOWED_CONFIG | ALLOWED_LAYERS)
            .unwrap_err()
            .to_string();
        assert_eq!(
            err,
            format!(r#"rejecting ambiguous manifest, unexpected fields []string{{"signatures"}} in supposedly {MEDIA_TYPE_OCI_MANIFEST}"#)
        );

        // Case-insensitive like Go's encoding/json, null counts as absent.
        let mixed = br#"{"Manifests":[],"LAYERS":null,"Config":{}}"#;
        let err = validate_unambiguous_manifest_format(mixed, MEDIA_TYPE_OCI_INDEX, ALLOWED_MANIFESTS)
            .unwrap_err()
            .to_string();
        assert!(err.contains(r#"[]string{"config"}"#), "{err}");
    }

    #[test]
    fn signed_schema1_digest_uses_verified_payload() {
        let blob = signed_schema1(PAYLOAD, PAYLOAD);
        assert_eq!(guess_mime_type(&blob), MEDIA_TYPE_DOCKER_V2S1_SIGNED);
        let expected = format!("sha256:{}", crate::digest::digest_bytes_with("sha256", PAYLOAD.as_bytes()).unwrap());
        assert_eq!(digest(&blob).unwrap(), expected);
        assert_eq!(schema1_signed_manifest_payload(&blob).unwrap(), PAYLOAD.as_bytes());
    }

    #[test]
    fn signed_schema1_with_mismatched_body_is_rejected() {
        // The protected header's formatTail reconstructs a payload with
        // content that is not in the served body: before c/image 5.42 the
        // digest would pin that hidden payload instead of the served manifest.
        let cut = PAYLOAD.rfind("\n}").unwrap();
        let hidden_tail = ",\n   \"tag\": \"evil\"\n}";
        let protected = format!(
            r#"{{"formatLength":{cut},"formatTail":"{}"}}"#,
            b64(hidden_tail.as_bytes())
        );
        let blob = format!(
            "{},\n   \"signatures\": [{{\"protected\": \"{}\"}}]\n}}",
            &PAYLOAD[..cut],
            b64(protected.as_bytes())
        );
        let err = digest(blob.as_bytes()).unwrap_err().to_string();
        assert_eq!(err, "schema1 manifest signature payload does not match the manifest contents");
    }

    #[test]
    fn signed_schema1_rejects_ambiguous_fields() {
        let payload = PAYLOAD.replace("\"history\": []", "\"history\": [],\n   \"layers\": []");
        let blob = signed_schema1(&payload, &payload);
        let err = digest(&blob).unwrap_err().to_string();
        assert!(err.starts_with(r#"rejecting ambiguous manifest, unexpected fields []string{"layers"}"#), "{err}");
    }

    #[test]
    fn unsigned_manifests_digest_raw_bytes() {
        let unsigned = PAYLOAD.as_bytes();
        let expected = format!("sha256:{}", crate::digest::digest_bytes_with("sha256", unsigned).unwrap());
        assert_eq!(digest(unsigned).unwrap(), expected);
        let oci = br#"{"schemaVersion":2,"mediaType":"application/vnd.oci.image.manifest.v1+json"}"#;
        assert!(digest_with_algorithm(oci, "sha512").unwrap().starts_with("sha512:"));
    }

    #[test]
    fn numbers_compare_like_go_float64() {
        assert!(go_json_deep_equal(&serde_json::json!({"a": 1}), &serde_json::json!({"a": 1.0})));
        assert!(!go_json_deep_equal(&serde_json::json!({"a": 1}), &serde_json::json!({"a": 2})));
    }
}
