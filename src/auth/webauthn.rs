// SPDX-License-Identifier: Apache-2.0
//! Vérification WebAuthn (passkeys), en Rust pur, limitée à ce dont Vigie a
//! besoin : algorithmes ES256 (-7) et RS256 (-257), attestation « none »
//! (l'attestation n'est pas vérifiée : Vigie ne restreint pas les modèles
//! d'authentificateur), présence **et** vérification de l'utilisateur
//! exigées, compteur de signatures contre le clonage.
//!
//! Références : W3C Web Authentication Level 2, §7.1 (enregistrement) et
//! §7.2 (authentification) ; RFC 9053 (clés COSE).

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use ciborium::value::Value as Cbor;
use sha2::{Digest, Sha256};

pub const ALG_ES256: i64 = -7;
pub const ALG_RS256: i64 = -257;

const FLAG_UP: u8 = 0x01;
const FLAG_UV: u8 = 0x04;
const FLAG_AT: u8 = 0x40;

#[derive(Debug, PartialEq)]
pub enum Error {
    Invalid(&'static str),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Error::Invalid(m) = self;
        f.write_str(m)
    }
}

type Result<T> = std::result::Result<T, Error>;

fn bad(m: &'static str) -> Error {
    Error::Invalid(m)
}

pub fn b64(data: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(data)
}

pub fn unb64(s: &str) -> Result<Vec<u8>> {
    URL_SAFE_NO_PAD
        .decode(s.trim_end_matches('='))
        .map_err(|_| bad("encodage base64url invalide"))
}

/// Contrôle de `clientDataJSON` : type, défi (en temps constant) et origine.
pub fn check_client_data(raw: &[u8], kind: &str, challenge: &[u8], origin: &str) -> Result<()> {
    let v: serde_json::Value =
        serde_json::from_slice(raw).map_err(|_| bad("clientDataJSON illisible"))?;
    if v["type"].as_str() != Some(kind) {
        return Err(bad("type de cérémonie inattendu"));
    }
    let got = unb64(v["challenge"].as_str().unwrap_or_default())?;
    if !crate::security::constant_time_eq(&b64(&got), &b64(challenge)) {
        return Err(bad("défi inattendu"));
    }
    if v["origin"].as_str() != Some(origin) {
        return Err(bad("origine inattendue"));
    }
    if v["crossOrigin"].as_bool() == Some(true) {
        return Err(bad("cérémonie depuis une autre origine"));
    }
    Ok(())
}

pub struct AuthData {
    pub rp_id_hash: [u8; 32],
    pub flags: u8,
    pub sign_count: u32,
    /// Identifiant et clé COSE (enregistrement uniquement).
    pub credential: Option<(Vec<u8>, Vec<u8>)>,
}

pub fn parse_auth_data(d: &[u8]) -> Result<AuthData> {
    if d.len() < 37 {
        return Err(bad("authenticatorData trop court"));
    }
    let mut rp_id_hash = [0u8; 32];
    rp_id_hash.copy_from_slice(&d[..32]);
    let flags = d[32];
    let sign_count = u32::from_be_bytes([d[33], d[34], d[35], d[36]]);
    let credential = if flags & FLAG_AT != 0 {
        let rest = &d[37..];
        if rest.len() < 18 {
            return Err(bad("données d'identifiant tronquées"));
        }
        let len = u16::from_be_bytes([rest[16], rest[17]]) as usize;
        if len == 0 || len > 1023 || rest.len() < 18 + len {
            return Err(bad("identifiant de clé invalide"));
        }
        let id = rest[18..18 + len].to_vec();
        let mut cursor = std::io::Cursor::new(&rest[18 + len..]);
        let _: Cbor =
            ciborium::de::from_reader(&mut cursor).map_err(|_| bad("clé COSE illisible"))?;
        let end = 18 + len + cursor.position() as usize;
        Some((id, rest[18 + len..end].to_vec()))
    } else {
        None
    };
    Ok(AuthData {
        rp_id_hash,
        flags,
        sign_count,
        credential,
    })
}

fn check_flags(a: &AuthData, rp_id: &str) -> Result<()> {
    if a.rp_id_hash[..] != Sha256::digest(rp_id.as_bytes())[..] {
        return Err(bad("domaine (rpId) inattendu"));
    }
    if a.flags & FLAG_UP == 0 || a.flags & FLAG_UV == 0 {
        return Err(bad("présence et vérification de l'utilisateur exigées"));
    }
    Ok(())
}

fn map_get(m: &[(Cbor, Cbor)], key: i64) -> Option<&Cbor> {
    m.iter()
        .find(|(k, _)| k.as_integer().and_then(|i| i64::try_from(i).ok()) == Some(key))
        .map(|(_, v)| v)
}

pub enum PublicKey {
    Es256(p256::ecdsa::VerifyingKey),
    Rs256(rsa::RsaPublicKey),
}

/// Clé publique COSE (EC2/P-256 ou RSA).
pub fn parse_cose(raw: &[u8]) -> Result<PublicKey> {
    let v: Cbor = ciborium::de::from_reader(raw).map_err(|_| bad("clé COSE illisible"))?;
    let m = v.as_map().ok_or(bad("clé COSE : table attendue"))?;
    let int = |k| {
        map_get(m, k)
            .and_then(|v| v.as_integer())
            .and_then(|i| i64::try_from(i).ok())
    };
    let bytes = |k| map_get(m, k).and_then(|v| v.as_bytes()).cloned();
    match (int(1), int(3)) {
        (Some(2), Some(ALG_ES256)) => {
            if int(-1) != Some(1) {
                return Err(bad("courbe non prise en charge"));
            }
            let (x, y) = (
                bytes(-2).ok_or(bad("x absent"))?,
                bytes(-3).ok_or(bad("y absent"))?,
            );
            if x.len() != 32 || y.len() != 32 {
                return Err(bad("coordonnées P-256 invalides"));
            }
            let mut sec1 = vec![0x04];
            sec1.extend_from_slice(&x);
            sec1.extend_from_slice(&y);
            p256::ecdsa::VerifyingKey::from_sec1_bytes(&sec1)
                .map(PublicKey::Es256)
                .map_err(|_| bad("point P-256 invalide"))
        }
        (Some(3), Some(ALG_RS256)) => {
            let n = rsa::BigUint::from_bytes_be(&bytes(-1).ok_or(bad("n absent"))?);
            let e = rsa::BigUint::from_bytes_be(&bytes(-2).ok_or(bad("e absent"))?);
            let key = rsa::RsaPublicKey::new(n, e).map_err(|_| bad("clé RSA invalide"))?;
            if rsa::traits::PublicKeyParts::size(&key) < 256 {
                return Err(bad("clé RSA trop courte (2048 bits au moins)"));
            }
            Ok(PublicKey::Rs256(key))
        }
        _ => Err(bad("algorithme non pris en charge (ES256 ou RS256)")),
    }
}

fn verify_signature(key: &PublicKey, message: &[u8], signature: &[u8]) -> Result<()> {
    match key {
        PublicKey::Es256(k) => {
            use p256::ecdsa::signature::Verifier;
            let sig = p256::ecdsa::Signature::from_der(signature)
                .map_err(|_| bad("signature illisible"))?;
            k.verify(message, &sig)
                .map_err(|_| bad("signature invalide"))
        }
        PublicKey::Rs256(k) => {
            let hashed = Sha256::digest(message);
            k.verify(rsa::Pkcs1v15Sign::new::<Sha256>(), &hashed, signature)
                .map_err(|_| bad("signature invalide"))
        }
    }
}

/// Nouvelle passkey vérifiée : identifiant, clé COSE et compteur initial.
pub struct Registered {
    pub credential_id: Vec<u8>,
    pub cose_key: Vec<u8>,
    pub sign_count: u32,
}

/// Enregistrement (§7.1).
pub fn verify_registration(
    client_data: &[u8],
    attestation_object: &[u8],
    challenge: &[u8],
    origin: &str,
    rp_id: &str,
) -> Result<Registered> {
    check_client_data(client_data, "webauthn.create", challenge, origin)?;
    let att: Cbor = ciborium::de::from_reader(attestation_object)
        .map_err(|_| bad("attestationObject illisible"))?;
    let m = att
        .as_map()
        .ok_or(bad("attestationObject : table attendue"))?;
    let auth = m
        .iter()
        .find(|(k, _)| k.as_text() == Some("authData"))
        .and_then(|(_, v)| v.as_bytes())
        .ok_or(bad("authData absent"))?;
    let a = parse_auth_data(auth)?;
    check_flags(&a, rp_id)?;
    let (credential_id, cose_key) = a.credential.ok_or(bad("aucune clé dans la réponse"))?;
    parse_cose(&cose_key)?;
    Ok(Registered {
        credential_id,
        cose_key,
        sign_count: a.sign_count,
    })
}

/// Authentification (§7.2) ; renvoie le nouveau compteur.
#[allow(clippy::too_many_arguments)]
pub fn verify_assertion(
    cose_key: &[u8],
    stored_count: u32,
    client_data: &[u8],
    authenticator_data: &[u8],
    signature: &[u8],
    challenge: &[u8],
    origin: &str,
    rp_id: &str,
) -> Result<u32> {
    check_client_data(client_data, "webauthn.get", challenge, origin)?;
    let a = parse_auth_data(authenticator_data)?;
    check_flags(&a, rp_id)?;
    let key = parse_cose(cose_key)?;
    let mut message = authenticator_data.to_vec();
    message.extend_from_slice(&Sha256::digest(client_data));
    verify_signature(&key, &message, signature)?;
    // Compteur : s'il est utilisé, il doit croître (sinon clé clonée).
    if (a.sign_count != 0 || stored_count != 0) && a.sign_count <= stored_count {
        return Err(bad("compteur de signatures incohérent (clé clonée ?)"));
    }
    Ok(a.sign_count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::{signature::Signer, SigningKey};

    const RP: &str = "vigie.exemple.fr";
    const ORIGIN: &str = "https://vigie.exemple.fr";

    fn cose_es256(key: &SigningKey) -> Vec<u8> {
        let point = key.verifying_key().to_encoded_point(false);
        let m = Cbor::Map(vec![
            (Cbor::from(1), Cbor::from(2)),
            (Cbor::from(3), Cbor::from(ALG_ES256)),
            (Cbor::from(-1), Cbor::from(1)),
            (Cbor::from(-2), Cbor::Bytes(point.x().unwrap().to_vec())),
            (Cbor::from(-3), Cbor::Bytes(point.y().unwrap().to_vec())),
        ]);
        let mut out = Vec::new();
        ciborium::ser::into_writer(&m, &mut out).unwrap();
        out
    }

    fn auth_data(flags: u8, count: u32, cred: Option<(&[u8], &[u8])>) -> Vec<u8> {
        let mut d = Sha256::digest(RP.as_bytes()).to_vec();
        d.push(flags);
        d.extend_from_slice(&count.to_be_bytes());
        if let Some((id, key)) = cred {
            d.extend_from_slice(&[0u8; 16]);
            d.extend_from_slice(&(id.len() as u16).to_be_bytes());
            d.extend_from_slice(id);
            d.extend_from_slice(key);
        }
        d
    }

    fn client(kind: &str, challenge: &[u8], origin: &str) -> Vec<u8> {
        serde_json::json!({ "type": kind, "challenge": b64(challenge), "origin": origin })
            .to_string()
            .into_bytes()
    }

    #[test]
    fn registration_and_assertion() {
        let key = SigningKey::random(&mut rand::rngs::OsRng);
        let cose = cose_es256(&key);
        let challenge = [7u8; 32];
        let ad = auth_data(FLAG_UP | FLAG_UV | FLAG_AT, 0, Some((b"cle-1", &cose)));
        let att = Cbor::Map(vec![
            (Cbor::from("fmt"), Cbor::from("none")),
            (Cbor::from("attStmt"), Cbor::Map(vec![])),
            (Cbor::from("authData"), Cbor::Bytes(ad)),
        ]);
        let mut att_bytes = Vec::new();
        ciborium::ser::into_writer(&att, &mut att_bytes).unwrap();
        let reg = verify_registration(
            &client("webauthn.create", &challenge, ORIGIN),
            &att_bytes,
            &challenge,
            ORIGIN,
            RP,
        )
        .unwrap();
        assert_eq!(reg.credential_id, b"cle-1");
        // Mauvaise origine, mauvais défi, mauvais domaine.
        assert!(verify_registration(
            &client("webauthn.create", &challenge, "https://evil.fr"),
            &att_bytes,
            &challenge,
            ORIGIN,
            RP
        )
        .is_err());
        assert!(verify_registration(
            &client("webauthn.create", &[1u8; 32], ORIGIN),
            &att_bytes,
            &challenge,
            ORIGIN,
            RP
        )
        .is_err());
        assert!(verify_registration(
            &client("webauthn.create", &challenge, ORIGIN),
            &att_bytes,
            &challenge,
            ORIGIN,
            "autre.fr"
        )
        .is_err());

        let ch2 = [9u8; 32];
        let ad = auth_data(FLAG_UP | FLAG_UV, 5, None);
        let cd = client("webauthn.get", &ch2, ORIGIN);
        let mut msg = ad.clone();
        msg.extend_from_slice(&Sha256::digest(&cd));
        let sig: p256::ecdsa::Signature = key.sign(&msg);
        let der = sig.to_der();
        assert_eq!(
            verify_assertion(&reg.cose_key, 0, &cd, &ad, der.as_bytes(), &ch2, ORIGIN, RP),
            Ok(5)
        );
        // Compteur rejoué, signature altérée, type de cérémonie, sans vérification utilisateur.
        assert!(
            verify_assertion(&reg.cose_key, 5, &cd, &ad, der.as_bytes(), &ch2, ORIGIN, RP).is_err()
        );
        let mut bad_sig = der.as_bytes().to_vec();
        let last = bad_sig.len() - 1;
        bad_sig[last] ^= 1;
        assert!(verify_assertion(&reg.cose_key, 0, &cd, &ad, &bad_sig, &ch2, ORIGIN, RP).is_err());
        assert!(verify_assertion(
            &reg.cose_key,
            0,
            &client("webauthn.create", &ch2, ORIGIN),
            &ad,
            der.as_bytes(),
            &ch2,
            ORIGIN,
            RP
        )
        .is_err());
        let ad_no_uv = auth_data(FLAG_UP, 6, None);
        let mut msg = ad_no_uv.clone();
        msg.extend_from_slice(&Sha256::digest(&cd));
        let sig: p256::ecdsa::Signature = key.sign(&msg);
        assert!(verify_assertion(
            &reg.cose_key,
            0,
            &cd,
            &ad_no_uv,
            sig.to_der().as_bytes(),
            &ch2,
            ORIGIN,
            RP
        )
        .is_err());
    }

    #[test]
    fn rejects_unsupported_keys() {
        let m = Cbor::Map(vec![
            (Cbor::from(1), Cbor::from(1)),
            (Cbor::from(3), Cbor::from(-8)),
        ]);
        let mut out = Vec::new();
        ciborium::ser::into_writer(&m, &mut out).unwrap();
        assert!(parse_cose(&out).is_err());
        assert!(parse_auth_data(&[0u8; 10]).is_err());
    }
}
