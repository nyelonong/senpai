use p256::ecdsa::signature::Verifier;
use p256::ecdsa::{Signature, VerifyingKey};
use sha2::{Digest, Sha256};

use crate::json::{self, Object, Value};
use crate::os;
use crate::phone::Host;
use crate::pystr::PyStr;

/// The start of each P-256 key in the form that a browser gives (RFC 5480).
const SPKI_P256: &str = "3059301306072a8648ce3d020106082a8648ce3d030107034200";
const MAX_ID_BYTES: usize = 1023;
const FLAGS_AT: usize = 32;
const SHORTEST_DATA: usize = 37;
const IS_PRESENT: u8 = 0x01;
const IS_VERIFIED: u8 = 0x04;

#[derive(Clone)]
pub(crate) struct Passkey {
    id: String,
    spki: String,
    key: VerifyingKey,
}

pub(crate) struct Challenge([u8; 32]);

impl Challenge {
    pub(crate) fn new(nonce: &str, path: &str, body: &[u8]) -> Self {
        let mut digest = Sha256::new();
        digest.update(format!("{nonce}\n{path}\n"));
        digest.update(body);
        Self(digest.finalize().into())
    }

    fn is_answered(&self, client: &[u8], kind: &str, host: &Host) -> bool {
        let Some(client) = std::str::from_utf8(client).ok().and_then(|text| json::loads_str(text).ok()) else { return false };
        let says = |name: &str, value: &str| client.get(name).is_some_and(|said| said.is_str(value));
        says("type", kind)
            && says("challenge", &os::base64url(&self.0))
            && says("origin", &host.origin())
            && matches!(client.get("crossOrigin"), None | Some(Value::Bool(false)))
    }
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    let digits = text.chars().map(|c| c.to_digit(16)).collect::<Option<Vec<_>>>()?;
    digits.chunks(2).map(|pair| Some((pair[0] << 4 | pair.get(1)?) as u8)).collect()
}

fn text(object: &Value, name: &str) -> Option<String> {
    object.get(name).and_then(Value::as_pystr).map(PyStr::display)
}

impl Passkey {
    pub(crate) fn parse(value: &Value) -> Option<Self> {
        let (id, spki) = (text(value, "id")?, text(value, "key")?);
        let is_id = unhex(&id).is_some_and(|id| (1..=MAX_ID_BYTES).contains(&id.len()));
        let key = VerifyingKey::from_sec1_bytes(&unhex(spki.strip_prefix(SPKI_P256)?)?).ok()?;
        is_id.then_some(Self { id, spki, key })
    }

    pub(crate) fn id(&self) -> &str {
        &self.id
    }

    pub(crate) fn has_same_key(&self, other: &Self) -> bool {
        self.spki == other.spki
    }

    pub(crate) fn to_value(&self) -> Value {
        Value::Object(Object::new().with("id", self.id.as_str()).with("key", self.spki.as_str()))
    }

    /// Passkeys that a phone shares through its cloud always count 0, so the
    /// counter says nothing.
    pub(crate) fn has_signed(&self, challenge: &Challenge, host: &Host, proof: &str) -> bool {
        let parts = proof.split('.').map(unhex).collect::<Option<Vec<_>>>();
        let Some([data, client, signature]) = parts.as_deref() else { return false };
        let is_person = data.len() >= SHORTEST_DATA
            && data.starts_with(&Sha256::digest(host.name()))
            && data[FLAGS_AT] & IS_PRESENT != 0
            && data[FLAGS_AT] & IS_VERIFIED != 0;
        let Ok(signature) = Signature::from_der(signature) else { return false };
        is_person
            && challenge.is_answered(client, "webauthn.get", host)
            && self.key.verify(&[data, &Sha256::digest(client)[..]].concat(), &signature).is_ok()
    }
}

pub(crate) fn is_new_for(sent: &Value, challenge: &Challenge, host: &Host) -> bool {
    let client = text(sent, "client").and_then(|client| unhex(&client));
    client.is_some_and(|client| challenge.is_answered(&client, "webauthn.create", host))
}
