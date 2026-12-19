//! The owner token: proves to the brain that a session is the app that
//! started it, and proves to the app that the brain answering on the port is
//! the one it started. Same scheme as the brain (`src/heffy/server/
//! __init__.py`, `owner_proof`) and macOS (`BrainLaunch.ownerProof`):
//!
//! - the app makes a fresh token per brain (32 random bytes as hex) and puts
//!   it in the brain's environment only (`HEFFY_OWNER_TOKEN`);
//! - in `session.create` the app sends `owner_nonce` (fresh, 64 hex chars)
//!   and `owner_proof` = hex HMAC-SHA256(token, "heffy owner app\n" + nonce);
//! - the brain answers `owner_proof` in `session.created` =
//!   hex HMAC-SHA256(token, "heffy owner brain\n" + nonce), which the app
//!   compares with [`OwnerAuth::expected_brain_proof`] ([`proofs_match`]).
//!
//! The token never crosses the socket and is never logged. Windows CNG
//! (BCrypt) does the random bytes and the HMAC: no extra crates.
#![allow(dead_code)]

/// Who signs a proof. The two labels keep one side's proof from being
/// replayed as the other's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    App,
    Brain,
}

impl Role {
    fn label(self) -> &'static [u8] {
        match self {
            Role::App => b"heffy owner app\n",
            Role::Brain => b"heffy owner brain\n",
        }
    }
}

/// What one `session.create` carries, as plain strings. Maps 1:1 onto the
/// core's `ClientConfig.owner` (nonce, app_proof, expected_brain_proof).
#[derive(Clone, PartialEq, Eq)]
pub struct OwnerAuth {
    /// `owner_nonce` in session.create.
    pub nonce: String,
    /// `owner_proof` in session.create.
    pub app_proof: String,
    /// What `session.created.owner_proof` must equal ([`proofs_match`]).
    pub expected_brain_proof: String,
}

impl std::fmt::Debug for OwnerAuth {
    // Proofs are single-use and reveal nothing about the token, but there is
    // no reason to print them either.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("OwnerAuth { .. }")
    }
}

impl OwnerAuth {
    /// A fresh nonce and both proofs for `token`. Each session needs its own:
    /// the brain accepts a nonce once.
    pub fn new(token: &str) -> Result<OwnerAuth, String> {
        let nonce = new_token()?;
        Ok(OwnerAuth {
            app_proof: proof(token, Role::App, &nonce)?,
            expected_brain_proof: proof(token, Role::Brain, &nonce)?,
            nonce,
        })
    }

    /// Whether the brain's `owner_proof` from `session.created` is the one
    /// only the brain we started can make.
    pub fn brain_proved(&self, brain_proof: Option<&str>) -> bool {
        brain_proof.is_some_and(|p| proofs_match(p, &self.expected_brain_proof))
    }
}

/// 32 random bytes from the system CSPRNG, as 64 lowercase hex chars. Used
/// for the token and for each nonce (the brain wants 32..128 alnum chars).
pub fn new_token() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    random(&mut bytes)?;
    Ok(hex(&bytes))
}

/// hex HMAC-SHA256(token, role label + nonce), as the brain computes it.
pub fn proof(token: &str, role: Role, nonce: &str) -> Result<String, String> {
    let mut msg = role.label().to_vec();
    msg.extend_from_slice(nonce.as_bytes());
    Ok(hex(&hmac_sha256(token.as_bytes(), &msg)?))
}

/// Constant-time comparison of two proofs.
pub fn proofs_match(a: &str, b: &str) -> bool {
    let (x, y) = (a.as_bytes(), b.as_bytes());
    x.len() == y.len() && x.iter().zip(y).fold(0u8, |acc, (p, q)| acc | (p ^ q)) == 0
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(DIGITS[(b >> 4) as usize] as char);
        out.push(DIGITS[(b & 15) as usize] as char);
    }
    out
}

#[cfg(windows)]
fn random(buf: &mut [u8]) -> Result<(), String> {
    use windows::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};
    let status = unsafe { BCryptGenRandom(None, buf, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    status.ok().map_err(|e| format!("no random bytes from Windows: {e}"))
}

#[cfg(windows)]
pub(crate) fn hmac_sha256(key: &[u8], msg: &[u8]) -> Result<[u8; 32], String> {
    use windows::Win32::Security::Cryptography::{BCRYPT_HMAC_SHA256_ALG_HANDLE, BCryptHash};
    let mut out = [0u8; 32];
    // The pseudo-handle (Windows 10+) needs no provider to open or close.
    let status = unsafe { BCryptHash(BCRYPT_HMAC_SHA256_ALG_HANDLE, Some(key), msg, &mut out) };
    status.ok().map_err(|e| format!("HMAC failed: {e}"))?;
    Ok(out)
}

#[cfg(not(windows))]
fn random(buf: &mut [u8]) -> Result<(), String> {
    use std::io::Read;
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(buf))
        .map_err(|e| format!("no random bytes from the OS: {e}"))
}

#[cfg(not(windows))]
pub(crate) fn hmac_sha256(_key: &[u8], _msg: &[u8]) -> Result<[u8; 32], String> {
    Err("the owner proof needs Windows CNG".into())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn hmac_matches_rfc_4231() {
        // Test case 2: key "Jefe".
        let mac = hmac_sha256(b"Jefe", b"what do ya want for nothing?").unwrap();
        assert_eq!(
            hex(&mac),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn proof_is_hmac_of_role_label_and_nonce() {
        // Same as Python: hmac.new(b"t"*32, b"heffy owner app\n" + b"n"*32, sha256).hexdigest()
        let token = "t".repeat(32);
        let nonce = "n".repeat(32);
        let mut msg = b"heffy owner app\n".to_vec();
        msg.extend_from_slice(nonce.as_bytes());
        assert_eq!(
            proof(&token, Role::App, &nonce).unwrap(),
            hex(&hmac_sha256(token.as_bytes(), &msg).unwrap())
        );
        assert_ne!(
            proof(&token, Role::App, &nonce).unwrap(),
            proof(&token, Role::Brain, &nonce).unwrap()
        );
    }

    #[test]
    fn tokens_are_fresh_64_hex() {
        let a = new_token().unwrap();
        let b = new_token().unwrap();
        assert_eq!(a.len(), 64);
        assert!(a.bytes().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
        assert_ne!(a, b);
    }

    #[test]
    fn auth_checks_the_brain_proof() {
        let token = new_token().unwrap();
        let auth = OwnerAuth::new(&token).unwrap();
        assert_eq!(auth.app_proof, proof(&token, Role::App, &auth.nonce).unwrap());
        let brain = proof(&token, Role::Brain, &auth.nonce).unwrap();
        assert!(auth.brain_proved(Some(&brain)));
        assert!(
            !auth.brain_proved(Some(&auth.app_proof)),
            "the app's proof is not the brain's"
        );
        assert!(!auth.brain_proved(None));
        assert!(!auth.brain_proved(Some("")));
        assert_ne!(OwnerAuth::new(&token).unwrap().nonce, auth.nonce);
        assert_eq!(format!("{auth:?}"), "OwnerAuth { .. }");
    }
}
