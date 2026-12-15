//! Signed package index and trust store.
//!
//! The index lives in Git as `index/stable.json` and is published on GitHub.
//! Every index is signed with an Ed25519 key; the public key is embedded in
//! Autark.  Packages are authenticated transitively through the SHA-256 digest
//! stored in the signed index.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};

use crate::version::DepReq;

pub const INDEX_SCHEMA: u32 = 1;
pub const DEFAULT_REPOSITORY: &str = "autark";
pub const DEFAULT_CHANNEL: &str = "stable";
pub const BUILTIN_KEY_ID: &str = "autark-2026";
/// Public half of the Autark release signing key (`index/INDEX_KEY.pub`).
pub const BUILTIN_PUBLIC_KEY: &str = "FE6/kvi5/P0uYPuRV4QwdEcB90vZBSqp30Xo3S153X4=";

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PackageMeta {
    pub name: String,
    pub version: String,
    #[serde(default = "default_revision")]
    pub revision: u32,
    pub description: String,
    pub license: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
    /// Recipe path inside the Autark repository.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipe: Option<String>,
    /// `aarch64`, `x86_64`, or `any`.
    pub arch: String,
    #[serde(default)]
    pub deps: Vec<DepReq>,
    #[serde(default)]
    pub conflicts: Vec<DepReq>,
    #[serde(default)]
    pub provides: Vec<String>,
    /// Installed size in bytes.
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub download_size: u64,
    pub sha256: String,
    /// Direct GitHub Releases URL (or a file:// URL for local mirrors).
    pub url: String,
}

fn default_revision() -> u32 {
    1
}

impl PackageMeta {
    pub fn display_version(&self) -> String {
        format!("{}-{}", self.version, self.revision)
    }

    pub fn full_name(&self) -> String {
        format!("{}-{}", self.name, self.display_version())
    }

    pub fn matches_arch(&self, arch: &str) -> bool {
        self.arch == "any" || self.arch == arch
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct IndexPayload {
    pub repository: String,
    pub channel: String,
    pub generated_at: String,
    #[serde(default)]
    pub architectures: Vec<String>,
    pub packages: Vec<PackageMeta>,
}

impl IndexPayload {
    pub fn new(repository: &str, channel: &str, generated_at: &str, packages: Vec<PackageMeta>) -> Self {
        let mut architectures: Vec<String> = packages
            .iter()
            .filter(|p| p.arch != "any")
            .map(|p| p.arch.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        architectures.sort();
        Self {
            repository: repository.into(),
            channel: channel.into(),
            generated_at: generated_at.into(),
            architectures,
            packages,
        }
    }

    pub fn for_arch(&self, arch: &str) -> Vec<&PackageMeta> {
        self.packages.iter().filter(|p| p.matches_arch(arch)).collect()
    }

    /// Latest version of `name` for `arch` (revision breaks version ties).
    pub fn find(&self, name: &str, arch: &str) -> Option<&PackageMeta> {
        self.for_arch(arch)
            .into_iter()
            .filter(|p| p.name == name)
            .max_by(|a, b| {
                crate::version::VersionKey::parse(&a.version)
                    .cmp(&crate::version::VersionKey::parse(&b.version))
                    .then_with(|| a.revision.cmp(&b.revision))
            })
    }

    pub fn validate(&self) -> Result<(), IndexError> {
        if self.repository.trim().is_empty() {
            return Err(IndexError::Invalid("пустое имя репозитория".into()));
        }
        let mut seen = BTreeSet::new();
        for pkg in &self.packages {
            if pkg.name.is_empty()
                || !pkg
                    .name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '+'))
            {
                return Err(IndexError::Invalid(format!("неверное имя пакета {:?}", pkg.name)));
            }
            if pkg.version.trim().is_empty() {
                return Err(IndexError::Invalid(format!("{}: пустая версия", pkg.name)));
            }
            if pkg.arch != "any" && pkg.arch != "aarch64" && pkg.arch != "x86_64" {
                return Err(IndexError::Invalid(format!("{}: неизвестная архитектура {:?}", pkg.name, pkg.arch)));
            }
            if pkg.sha256.len() != 64 || !pkg.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(IndexError::Invalid(format!("{}: неверный sha256", pkg.name)));
            }
            if pkg.url.is_empty() {
                return Err(IndexError::Invalid(format!("{}: отсутствует url", pkg.name)));
            }
            if !(pkg.url.starts_with("https://") || pkg.url.starts_with("file://")) {
                return Err(IndexError::Invalid(format!(
                    "{}: url пакета должен начинаться с https:// или file://",
                    pkg.name
                )));
            }
            if !seen.insert((pkg.name.clone(), pkg.version.clone(), pkg.revision, pkg.arch.clone())) {
                return Err(IndexError::Invalid(format!(
                    "дубликат пакета {} {}-{} для {}",
                    pkg.name, pkg.version, pkg.revision, pkg.arch
                )));
            }
            for dep in pkg.deps.iter().chain(pkg.conflicts.iter()) {
                if dep.name.is_empty() {
                    return Err(IndexError::Invalid(format!("{}: пустая зависимость", pkg.name)));
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct IndexFile {
    pub schema: u32,
    pub key_id: String,
    pub payload: IndexPayload,
    pub signature: String,
}

#[derive(Debug, thiserror::Error)]
pub enum IndexError {
    #[error("некорректный JSON индекса: {0}")]
    Json(#[from] serde_json::Error),
    #[error("неподдерживаемая схема индекса {0}")]
    Schema(u32),
    #[error("недоверенный или неизвестный ключ подписи {0:?}")]
    UnknownKey(String),
    #[error("неверное кодирование подписи")]
    BadSignatureEncoding,
    #[error("проверка подписи индекса не пройдена")]
    BadSignature,
    #[error("некорректный индекс: {0}")]
    Invalid(String),
    #[error("ошибка ввода-вывода: {0}")]
    Io(#[from] std::io::Error),
}

impl IndexFile {
    pub fn sign(payload: IndexPayload, key_id: &str, key: &SigningKey) -> Result<Self, IndexError> {
        payload.validate()?;
        let bytes = serde_json::to_vec(&payload)?;
        let sig = key.sign(&bytes);
        Ok(Self {
            schema: INDEX_SCHEMA,
            key_id: key_id.to_string(),
            payload,
            signature: B64.encode(sig.to_bytes()),
        })
    }

    pub fn unsigned_json_payload(payload: &IndexPayload) -> Result<Vec<u8>, IndexError> {
        Ok(serde_json::to_vec(payload)?)
    }

    pub fn to_json_pretty(&self) -> Result<String, IndexError> {
        Ok(serde_json::to_string_pretty(self)?)
    }

    pub fn parse_and_verify(bytes: &[u8], trust: &TrustStore) -> Result<Self, IndexError> {
        let raw: serde_json::Value = serde_json::from_slice(bytes)?;
        let schema = raw.get("schema").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
        if schema != INDEX_SCHEMA {
            return Err(IndexError::Schema(schema));
        }
        let key_id = raw
            .get("key_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| IndexError::Invalid("отсутствует key_id".into()))?
            .to_string();
        let signature = raw
            .get("signature")
            .and_then(|v| v.as_str())
            .ok_or_else(|| IndexError::Invalid("отсутствует signature".into()))?
            .to_string();
        let payload: IndexPayload = serde_json::from_value(
            raw.get("payload")
                .cloned()
                .ok_or_else(|| IndexError::Invalid("отсутствует payload".into()))?,
        )?;
        let file = Self { schema, key_id, payload, signature };
        file.verify(trust)?;
        file.payload.validate()?;
        Ok(file)
    }

    /// Verify the signature over the deterministic serialisation of the payload.
    pub fn verify(&self, trust: &TrustStore) -> Result<(), IndexError> {
        let key = trust
            .key(&self.key_id)
            .ok_or_else(|| IndexError::UnknownKey(self.key_id.clone()))?;
        let sig_bytes = B64
            .decode(self.signature.trim())
            .map_err(|_| IndexError::BadSignatureEncoding)?;
        let sig_array: [u8; 64] = sig_bytes
            .try_into()
            .map_err(|_| IndexError::BadSignatureEncoding)?;
        let sig = Signature::from_bytes(&sig_array);
        let msg = serde_json::to_vec(&self.payload)?;
        key.verify(&msg, &sig).map_err(|_| IndexError::BadSignature)
    }
}

#[derive(Clone)]
pub struct TrustStore {
    keys: BTreeMap<String, VerifyingKey>,
}

impl fmt::Debug for TrustStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TrustStore").field("keys", &self.keys.keys().collect::<Vec<_>>()).finish()
    }
}

impl Default for TrustStore {
    fn default() -> Self {
        let mut store = Self { keys: BTreeMap::new() };
        store
            .add_public_key(BUILTIN_KEY_ID, BUILTIN_PUBLIC_KEY)
            .expect("built-in public key is valid");
        store
    }
}

impl TrustStore {
    pub fn empty() -> Self {
        Self { keys: BTreeMap::new() }
    }

    pub fn add_public_key(&mut self, key_id: &str, base64_key: &str) -> Result<(), IndexError> {
        let bytes = B64
            .decode(base64_key.trim())
            .map_err(|_| IndexError::Invalid(format!("неверный открытый ключ для {key_id}")))?;
        let arr: [u8; 32] = bytes
            .try_into()
            .map_err(|_| IndexError::Invalid(format!("открытый ключ для {key_id} должен быть 32 байта")))?;
        let vk = VerifyingKey::from_bytes(&arr)
            .map_err(|_| IndexError::Invalid(format!("неверный открытый ключ ed25519 для {key_id}")))?;
        self.keys.insert(key_id.to_string(), vk);
        Ok(())
    }

    pub fn key(&self, key_id: &str) -> Option<&VerifyingKey> {
        self.keys.get(key_id)
    }

    pub fn key_ids(&self) -> Vec<&str> {
        self.keys.keys().map(String::as_str).collect()
    }
}

pub fn parse_signing_key(text: &str) -> Result<SigningKey, IndexError> {
    let text = text.trim();
    let bytes = if text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit()) {
        hex::decode(text).map_err(|_| IndexError::BadSignatureEncoding)?
    } else {
        // Also accept standard base64 (with optional whitespace/newlines).
        let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        B64.decode(compact).map_err(|_| IndexError::BadSignatureEncoding)?
    };
    let arr: [u8; 32] = bytes.try_into().map_err(|_| IndexError::BadSignatureEncoding)?;
    Ok(SigningKey::from_bytes(&arr))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand_core::OsRng;

    fn pkg(name: &str, arch: &str) -> PackageMeta {
        PackageMeta {
            name: name.into(),
            version: "1.0.0".into(),
            revision: 1,
            description: "test".into(),
            license: "MIT".into(),
            homepage: None,
            recipe: None,
            arch: arch.into(),
            deps: vec![DepReq::parse("bash>=5").unwrap()],
            conflicts: vec![],
            provides: vec![],
            size: 10,
            download_size: 5,
            sha256: "a".repeat(64),
            url: "https://github.com/Cheviiot/autark/releases/download/packages-v1/x.tar.zst".into(),
        }
    }

    #[test]
    fn signs_and_verifies_index() {
        let key = SigningKey::generate(&mut OsRng);
        let key_id = "test-key";
        let mut trust = TrustStore::empty();
        let vk = key.verifying_key().to_bytes();
        trust.add_public_key(key_id, &B64.encode(vk)).unwrap();
        let payload = IndexPayload::new("autark", "stable", "2026-12-15T00:00:00Z", vec![pkg("bash", "aarch64")]);
        let file = IndexFile::sign(payload, key_id, &key).unwrap();
        let json = file.to_json_pretty().unwrap();
        let parsed = IndexFile::parse_and_verify(json.as_bytes(), &trust).unwrap();
        assert_eq!(parsed.payload.packages.len(), 1);
        assert_eq!(parsed.payload.architectures, vec!["aarch64"]);
        // Tampering with the payload must fail verification.
        let tampered = json.replace("\"version\": \"1.0.0\"", "\"version\": \"9.9.9\"");
        let err = IndexFile::parse_and_verify(tampered.as_bytes(), &trust).unwrap_err();
        assert!(matches!(err, IndexError::BadSignature));
        // Unknown key is rejected, including the built-in key store.
        let err = IndexFile::parse_and_verify(json.as_bytes(), &TrustStore::default()).unwrap_err();
        assert!(matches!(err, IndexError::UnknownKey(_)));
    }

    #[test]
    fn rejects_invalid_entries() {
        let key = SigningKey::generate(&mut OsRng);
        let mut payload = IndexPayload::new("autark", "stable", "now", vec![pkg("bash", "aarch64")]);
        payload.packages[0].sha256 = "xyz".into();
        assert!(IndexFile::sign(payload, "k", &key).is_err());
        let mut p2 = pkg("x", "aarch64");
        p2.url = "http://insecure".into();
        let payload = IndexPayload::new("autark", "stable", "now", vec![p2]);
        assert!(IndexFile::sign(payload, "k", &key).is_err());
    }

    #[test]
    fn parses_signing_keys_in_hex_and_base64() {
        let key = SigningKey::generate(&mut OsRng);
        let bytes = key.to_bytes();
        let from_hex = parse_signing_key(&hex::encode(bytes)).unwrap();
        let from_b64 = parse_signing_key(&B64.encode(bytes)).unwrap();
        assert_eq!(from_hex.to_bytes(), bytes);
        assert_eq!(from_b64.verifying_key().to_bytes(), key.verifying_key().to_bytes());
    }
}
