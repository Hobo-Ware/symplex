//! What a home server and the relay say to each other before they share one connection.

use ring::digest::{SHA256, digest};
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::io;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_rustls::client::TlsStream;
use tokio_rustls::rustls::ConnectionCommon;

/// The ALPN name that tells the relay's own port that a home server is calling.
pub const ALPN: &[u8] = b"symplex-relay/1";
const EXPORTER: &[u8] = b"EXPORTER-symplex-relay";
const SIGNED: &[u8] = b"symplex-relay register v1";
const LARGEST_MESSAGE: usize = 2048;
/// 26 letters of base32 hold 130 bits of the key's hash and stay well inside one DNS label.
const NAME_LENGTH: usize = 26;
const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Challenge {
    pub nonce: String,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Hello {
    pub key: String,
    pub name: String,
    pub invite: String,
    pub signature: String,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Answer {
    pub refused: Option<String>,
}

/// The one name a key can have, so that nobody can ask for another server's.
pub fn name_of(public_key: &[u8]) -> String {
    let hash = digest(&SHA256, public_key);
    let (mut bits, mut held, mut name) = (0u32, 0, String::with_capacity(NAME_LENGTH));
    for &byte in hash.as_ref() {
        bits = (bits << 8) | u32::from(byte);
        held += 8;
        while held >= 5 && name.len() < NAME_LENGTH {
            held -= 5;
            name.push(ALPHABET[(bits >> held) as usize & 31] as char);
        }
    }
    name
}

/// A value only the two ends of one TLS connection can work out, so a signature is no use on another.
pub fn binding<Data>(connection: &ConnectionCommon<Data>) -> io::Result<[u8; 32]> {
    connection.export_keying_material([0u8; 32], EXPORTER, None).map_err(io::Error::other)
}

/// What a home server signs to show that the key behind its name is its own.
pub fn signed_message(binding: &[u8; 32], nonce: &[u8], domain: &str, name: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for part in [SIGNED, binding, nonce, domain.as_bytes(), name.as_bytes()] {
        out.extend_from_slice(&(part.len() as u32).to_be_bytes());
        out.extend_from_slice(part);
    }
    out
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..text.len()).step_by(2).map(|at| u8::from_str_radix(&text[at..at + 2], 16).ok()).collect()
}

/// The home server's side of signing up: answer the relay's challenge with its key. An error inside the
/// answer is the relay's own reason for saying no.
pub async fn sign_up(tls: &mut TlsStream<TcpStream>, key: &Ed25519KeyPair, invite: &str, domain: &str) -> io::Result<Result<(), String>> {
    let challenge: Challenge = receive(tls).await?;
    let nonce = unhex(&challenge.nonce).ok_or(io::ErrorKind::InvalidData)?;
    let name = name_of(key.public_key().as_ref());
    let signature = key.sign(&signed_message(&binding(tls.get_ref().1)?, &nonce, domain, &name));
    let hello = Hello { key: hex(key.public_key().as_ref()), name, invite: invite.to_owned(), signature: hex(signature.as_ref()) };
    send(tls, &hello).await?;
    Ok(receive::<_, Answer>(tls).await?.refused.map_or(Ok(()), Err))
}

pub async fn send<W: AsyncWrite + Unpin, T: Serialize>(to: &mut W, message: &T) -> io::Result<()> {
    let body = serde_json::to_vec(message)?;
    if body.len() > LARGEST_MESSAGE {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut framed = (body.len() as u16).to_be_bytes().to_vec();
    framed.extend_from_slice(&body);
    to.write_all(&framed).await?;
    to.flush().await
}

/// Reads one message and not a byte more, because what follows belongs to the shared connection.
pub async fn receive<R: AsyncRead + Unpin, T: DeserializeOwned>(from: &mut R) -> io::Result<T> {
    let length = usize::from(from.read_u16().await?);
    if length > LARGEST_MESSAGE {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut body = vec![0; length];
    from.read_exact(&mut body).await?;
    Ok(serde_json::from_slice(&body)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_comes_from_the_key_alone() {
        let name = name_of(b"one key");
        assert_eq!(name, name_of(b"one key"));
        assert_ne!(name, name_of(b"another key"));
        assert_eq!(name.len(), NAME_LENGTH);
        assert!(name.bytes().all(|b| ALPHABET.contains(&b)));
    }

    #[test]
    fn every_part_of_the_signed_message_counts() {
        let base = signed_message(&[1; 32], b"nonce", "relay.test", "abc");
        assert_ne!(base, signed_message(&[2; 32], b"nonce", "relay.test", "abc"));
        assert_ne!(base, signed_message(&[1; 32], b"nonc2", "relay.test", "abc"));
        assert_ne!(base, signed_message(&[1; 32], b"nonce", "relay.tesu", "abc"));
        assert_ne!(base, signed_message(&[1; 32], b"nonce", "relay.testa", "bc"));
    }

    #[test]
    fn hex_goes_both_ways() {
        assert_eq!(unhex(&hex(&[0, 127, 255])), Some(vec![0, 127, 255]));
        assert_eq!(unhex("0g"), None);
        assert_eq!(unhex("abc"), None);
        assert_eq!(unhex("é1"), None);
    }

    #[tokio::test]
    async fn an_oversized_message_is_refused() {
        let mut big: &[u8] = &[0xff, 0xff, 0];
        assert!(receive::<_, Answer>(&mut big).await.is_err());
    }
}
