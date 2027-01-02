use crate::app::App;
use crate::http::{Fail, User};
use crate::listen::Peer;
use crate::model::Id;
use crate::util;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString, rand_core::OsRng};
use rustc_hash::FxHashMap;
use std::net::{IpAddr, Ipv4Addr};

pub const OWNER: Id = 1;
pub const DELEGATION: &str = "delegation";

#[derive(Clone, Default)]
pub struct LocalUser {
    pub id: Id,
    pub password_hash: Option<String>,
    pub admin: bool,
    pub sections: Option<Vec<Id>>,
}

#[derive(Clone, Copy)]
struct Token {
    account: Id,
    needs_no_user: bool,
}

impl Token {
    fn new(account: Id, name: &str) -> Token {
        Token { account, needs_no_user: account == OWNER && name != DELEGATION }
    }
}

#[derive(Default)]
pub struct Tokens {
    pub users: FxHashMap<Id, LocalUser>,
    by_hash: FxHashMap<String, Token>,
}

impl Tokens {
    pub fn load(conn: &rusqlite::Connection) -> rusqlite::Result<Tokens> {
        let mut out = Tokens::default();
        let mut q = conn.prepare("SELECT account_id,password_hash,is_admin,restricted_sections FROM local_users")?;
        let users = q.query_map([], |r| {
            let sections: Option<String> = r.get(3)?;
            Ok(LocalUser {
                id: r.get(0)?,
                password_hash: r.get(1)?,
                admin: r.get::<_, i64>(2)? != 0,
                sections: sections.map(|s| s.split(',').filter_map(|x| x.parse().ok()).collect()),
            })
        })?;
        for u in users.flatten() {
            out.users.insert(u.id, u);
        }
        let mut q = conn.prepare("SELECT token_hash,account_id,name FROM local_tokens")?;
        for (h, token) in q.query_map([], |r| Ok((r.get::<_, String>(0)?, Token::new(r.get(1)?, &r.get::<_, String>(2)?))))?.flatten() {
            out.by_hash.insert(h, token);
        }
        Ok(out)
    }

    pub fn is_claimed(&self) -> bool {
        self.users.get(&OWNER).is_some_and(|u| u.password_hash.is_some())
    }
}

pub fn hash_password(password: &str) -> Option<String> {
    argon2::Argon2::default().hash_password(password.as_bytes(), &SaltString::generate(&mut OsRng)).ok().map(|h| h.to_string())
}

pub fn check_password(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|h| argon2::Argon2::default().verify_password(password.as_bytes(), &h).is_ok())
}

pub(crate) fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |acc, (x, y)| acc | (x ^ y)) == 0
}

pub fn is_private(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v) => v.is_loopback() || v.is_private() || v.is_link_local(),
        IpAddr::V6(v) => v.is_loopback() || (v.segments()[0] & 0xfe00) == 0xfc00 || (v.segments()[0] & 0xffc0) == 0xfe80,
    }
}

fn in_network(ip: IpAddr, spec: &str) -> bool {
    let IpAddr::V4(ip) = ip.to_canonical() else {
        return spec.parse::<IpAddr>().is_ok_and(|s| s == ip);
    };
    let (base, mask) = spec.split_once('/').unwrap_or((spec, "32"));
    let Ok(base) = base.trim().parse::<Ipv4Addr>() else { return false };
    let mask = match mask.trim().parse::<u32>() {
        Ok(0) => 0,
        Ok(bits) if bits <= 32 => u32::MAX << (32 - bits),
        _ => match mask.trim().parse::<Ipv4Addr>() {
            Ok(m) => m.to_bits(),
            Err(_) => return false,
        },
    };
    ip.to_bits() & mask == base.to_bits() & mask
}

pub fn owner() -> User {
    User { id: OWNER, admin: true, sections: None }
}

impl App {
    pub fn is_claimed(&self) -> bool {
        self.tokens.read().is_claimed() || self.prefs.raw("PlexOnlineToken").is_some_and(|t| !t.is_empty())
    }

    pub fn identify(&self, token: Option<&str>, trusted_peer: Option<Peer>) -> Result<User, Fail> {
        if let Some(token) = token.filter(|t| !t.is_empty()) {
            if self.prefs.raw("PlexOnlineToken").is_some_and(|t| !t.is_empty() && same(&t, token)) {
                return Ok(owner());
            }
            let tokens = self.tokens.read();
            if let Some(known) = tokens.by_hash.get(&util::sha1_hex(token)) {
                if let Some(u) = tokens.users.get(&known.account) {
                    return Ok(User { id: u.id, admin: u.admin, sections: u.sections.clone() });
                }
                if known.needs_no_user {
                    return Ok(owner());
                }
            }
        }
        let Some(peer) = trusted_peer.filter(|p| !p.outside).map(Peer::ip) else {
            return Err(Fail::DENIED);
        };
        let trusted = self.prefs.get("allowedNetworks");
        if trusted.split(',').any(|n| !n.trim().is_empty() && in_network(peer, n.trim())) {
            return Ok(owner());
        }
        if !self.is_claimed() && is_private(peer) {
            return Ok(owner());
        }
        Err(Fail::DENIED)
    }

    pub fn issue_token(&self, account: Id, client: &str, name: &str) -> String {
        let token = util::random_token(24);
        let hash = util::sha1_hex(&token);
        self.tokens.write().by_hash.insert(hash.clone(), Token::new(account, name));
        let (client, name) = (client.to_owned(), name.to_owned());
        self.store.db.run(move |t| {
            t.execute("INSERT OR REPLACE INTO local_tokens VALUES (?1,?2,?3,?4,?5,?5)", rusqlite::params![hash, account, client, name, util::now()])?;
            Ok(())
        });
        token
    }

    pub fn revoke_tokens(&self, account: Id) {
        self.edit.forget_pairs(account);
        self.tokens.write().by_hash.retain(|_, t| t.account != account);
        self.store.db.run(move |t| t.execute("DELETE FROM local_tokens WHERE account_id=?1", [account]).map(|_| ()));
    }

    pub fn revoke_token(&self, token: &str) {
        let hash = util::sha1_hex(token);
        self.tokens.write().by_hash.remove(&hash);
        self.store.db.run(move |t| t.execute("DELETE FROM local_tokens WHERE token_hash=?1", [hash]).map(|_| ()));
    }

    pub fn remove_user(&self, account: Id) {
        self.revoke_tokens(account);
        self.tokens.write().users.remove(&account);
        self.store.db.run(move |t| t.execute("DELETE FROM local_users WHERE account_id=?1", [account]).map(|_| ()));
    }

    pub fn save_user(&self, user: LocalUser) {
        self.tokens.write().users.insert(user.id, user.clone());
        self.store.db.run(move |t| {
            let sections = user.sections.map(|s| s.iter().map(Id::to_string).collect::<Vec<_>>().join(","));
            t.execute(
                "INSERT OR REPLACE INTO local_users (account_id,password_hash,is_admin,restricted_sections) VALUES (?1,?2,?3,?4)",
                rusqlite::params![user.id, user.password_hash, user.admin, sections],
            )?;
            Ok(())
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_rules() {
        let ip: IpAddr = "192.168.1.20".parse().unwrap();
        assert!(in_network(ip, "192.168.1.0/24"));
        assert!(in_network(ip, "192.168.1.0/255.255.255.0"));
        assert!(in_network(ip, "0.0.0.0/0"));
        assert!(!in_network(ip, "10.0.0.0/8"));
        assert!(is_private("::ffff:10.0.0.4".parse().unwrap()));
        assert!(!is_private("8.8.8.8".parse().unwrap()));
    }

    #[test]
    fn passwords_verify() {
        let h = hash_password("correct horse").unwrap();
        assert!(check_password("correct horse", &h));
        assert!(!check_password("wrong", &h));
    }
}
