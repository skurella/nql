//! The server's side of SCRAM-SHA-256 (RFC 5802, 7677), without channel
//! binding.

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};

pub const MECHANISM: &str = "SCRAM-SHA-256";
const ITERATIONS: u32 = 4096;

fn mac(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("any key length");
    mac.update(data);
    mac.finalize().into_bytes().into()
}

/// PBKDF2 with HMAC-SHA-256, one block.
fn salted(password: &str, salt: &[u8]) -> [u8; 32] {
    // libpq prepares the password so, where it can be.
    let prepared = stringprep::saslprep(password);
    let password = prepared.as_deref().unwrap_or(password).as_bytes();
    let mut first = salt.to_vec();
    first.extend(1u32.to_be_bytes());
    let mut block = mac(password, &first);
    let mut result = block;
    for _ in 1..ITERATIONS {
        block = mac(password, &block);
        for (r, b) in result.iter_mut().zip(block) {
            *r ^= b;
        }
    }
    result
}

/// What the server holds between its two messages.
pub struct Exchange {
    salt: [u8; 16],
    nonce: String,
    client_first_bare: String,
    gs2_header: String,
    server_first: String,
}

impl Exchange {
    /// Answers the client's first message.
    pub fn start(client_first: &str) -> Option<Exchange> {
        // `n,,n=user,r=nonce`: the client binds no channel.
        let mut parts = client_first.splitn(3, ',');
        let flag = parts.next()?;
        if flag != "n" && flag != "y" {
            return None;
        }
        let authzid = parts.next()?;
        let bare = parts.next()?;
        let client_nonce = bare.split(',').find_map(|p| p.strip_prefix("r="))?;
        let mut random = [0; 34];
        getrandom::fill(&mut random).ok()?;
        let (salt_bytes, nonce_bytes) = random.split_at(16);
        let salt: [u8; 16] = salt_bytes.try_into().ok()?;
        let nonce = format!("{client_nonce}{}", BASE64.encode(nonce_bytes));
        let server_first = format!("r={nonce},s={},i={ITERATIONS}", BASE64.encode(salt));
        Some(Exchange {
            salt,
            nonce,
            client_first_bare: bare.to_string(),
            gs2_header: format!("{flag},{authzid},"),
            server_first,
        })
    }

    pub fn server_first(&self) -> &str {
        &self.server_first
    }

    /// The server's last message where the client's proves it knows
    /// `password`.
    pub fn finish(&self, client_final: &str, password: &str) -> Option<String> {
        let (without_proof, proof) = client_final.rsplit_once(",p=")?;
        let mut parts = without_proof.split(',');
        let binding = parts.next()?.strip_prefix("c=")?;
        let nonce = parts.next()?.strip_prefix("r=")?;
        if BASE64.decode(binding).ok()? != self.gs2_header.as_bytes() || nonce != self.nonce {
            return None;
        }
        let proof = BASE64.decode(proof).ok()?;
        let salted = salted(password, &self.salt);
        let client_key = mac(&salted, b"Client Key");
        let stored_key = Sha256::digest(client_key);
        let message = format!(
            "{},{},{without_proof}",
            self.client_first_bare, self.server_first
        );
        let signature = mac(&stored_key, message.as_bytes());
        let expected: Vec<u8> = client_key
            .iter()
            .zip(signature)
            .map(|(k, s)| k ^ s)
            .collect();
        if !same(&expected, &proof) {
            return None;
        }
        let server_key = mac(&salted, b"Server Key");
        let signature = mac(&server_key, message.as_bytes());
        Some(format!("v={}", BASE64.encode(signature)))
    }
}

/// Equality that takes as long whatever differs.
pub fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}
