//! What the launcher and its Windows bridge share: the Battle.net login ticket,
//! the play region, and the small protocol that carries both over a pipe.

use std::fmt;

/// A Battle.net web login ticket: `EU-<32 hex>-<account id>`.
///
/// It grants access to the game, so it never appears in `Debug` output and its
/// memory is overwritten on drop.
#[derive(Clone, PartialEq, Eq)]
pub struct Ticket(String);

impl Ticket {
    pub fn parse(value: &str) -> Option<Self> {
        let mut parts = value.split('-');
        let (prefix, id, account) = (parts.next()?, parts.next()?, parts.next()?);
        let valid = parts.next().is_none()
            && prefix.len() == 2
            && prefix.bytes().all(|b| b.is_ascii_uppercase())
            && id.len() == 32
            && id.bytes().all(|b| b.is_ascii_hexdigit())
            && (1..=20).contains(&account.len())
            && account.bytes().all(|b| b.is_ascii_digit())
            && account.bytes().any(|b| b != b'0');
        valid.then(|| Self(value.to_owned()))
    }

    /// Reads the ticket from the address the official sign-in page ends at,
    /// `http://localhost:0/?ST=<ticket>`. Any other address is refused.
    pub fn from_callback(address: &str) -> Option<Self> {
        let rest = address.trim().strip_prefix("http://localhost:0")?;
        let query = rest.strip_prefix('/').unwrap_or(rest).strip_prefix('?')?;
        if query.contains('#') {
            return None;
        }
        let mut tickets = query.split('&').filter_map(|pair| pair.strip_prefix("ST="));
        let ticket = tickets.next()?;
        if tickets.next().is_some() {
            return None;
        }
        Self::parse(ticket)
    }

    /// The secret itself. Only for the secret store and the bridge's pipe.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Ticket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Ticket(redacted)")
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        wipe(unsafe { self.0.as_bytes_mut() });
    }
}

/// Overwrites a secret in a way the compiler may not remove.
pub fn wipe(bytes: &mut [u8]) {
    for byte in bytes {
        unsafe { std::ptr::write_volatile(byte, 0) };
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Region {
    Eu,
    Us,
    Kr,
}

impl Region {
    pub fn parse(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "eu" => Some(Self::Eu),
            "us" => Some(Self::Us),
            "kr" => Some(Self::Kr),
            _ => None,
        }
    }

    /// The value the game expects under `REGION`.
    pub fn code(self) -> &'static str {
        match self {
            Self::Eu => "EU",
            Self::Us => "US",
            Self::Kr => "KR",
        }
    }

    /// Blizzard's own sign-in page for World of Warcraft.
    pub fn login_url(self) -> String {
        let host = self.code().to_ascii_lowercase();
        format!("https://{host}.battle.net/login/en/?externalChallenge=login&app=WoW")
    }
}

/// One request to the bridge, sent on its stdin and never on its command line.
#[derive(Debug, PartialEq, Eq)]
pub enum Request {
    /// Protect the ticket and leave it where the game reads it.
    Store(Ticket, Region),
    /// Say whether a readable ticket is there, without revealing it.
    Probe,
    /// Remove the ticket.
    Clear,
}

const MAGIC: &str = "FARO-1";
pub const REQUEST_LIMIT: usize = 512;
/// The bridge's answer. Wine can exit with 0 when its server dies, so the exit
/// code alone proves nothing.
pub const OK: &str = "faro-bridge: ok";

impl Request {
    pub fn encode(&self) -> Vec<u8> {
        match self {
            Self::Store(ticket, region) => {
                format!("{MAGIC}\nstore\n{}\n{}\n", ticket.expose(), region.code()).into_bytes()
            }
            Self::Probe => format!("{MAGIC}\nprobe\n").into_bytes(),
            Self::Clear => format!("{MAGIC}\nclear\n").into_bytes(),
        }
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() > REQUEST_LIMIT {
            return None;
        }
        let text = std::str::from_utf8(bytes).ok()?.strip_suffix('\n')?;
        let lines: Vec<&str> = text.split('\n').collect();
        match lines.as_slice() {
            [MAGIC, "store", ticket, region] => {
                let known = Region::parse(region).filter(|r| r.code() == *region)?;
                Some(Self::Store(Ticket::parse(ticket)?, known))
            }
            [MAGIC, "probe"] => Some(Self::Probe),
            [MAGIC, "clear"] => Some(Self::Clear),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "EU-0123456789abcdef0123456789abcdef-123456";

    #[test]
    fn accepts_only_well_formed_tickets() {
        assert!(Ticket::parse(SAMPLE).is_some());
        for bad in [
            "",
            "EU-0123-1",
            "eu-0123456789abcdef0123456789abcdef-123456",
            "EU-0123456789abcdef0123456789abcdeg-123456",
            "EU-0123456789abcdef0123456789abcdef-0",
            "EU-0123456789abcdef0123456789abcdef-",
            "EU-0123456789abcdef0123456789abcdef-1-2",
            "EU-0123456789abcdef0123456789abcdef-1\n",
        ] {
            assert!(Ticket::parse(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn reads_only_the_real_callback() {
        for good in ["http://localhost:0/?ST=", "http://localhost:0?ST=", "http://localhost:0/?a=b&ST="] {
            assert!(Ticket::from_callback(&format!(" {good}{SAMPLE}\n")).is_some(), "{good}");
        }
        for bad in [
            format!("https://localhost:0/?ST={SAMPLE}"),
            format!("http://localhost:01/?ST={SAMPLE}"),
            format!("http://localhost:0.evil.com/?ST={SAMPLE}"),
            format!("http://localhost:0@evil.com/?ST={SAMPLE}"),
            format!("http://localhost:0/x?ST={SAMPLE}"),
            format!("http://localhost:0/?ST={SAMPLE}&ST={SAMPLE}"),
            format!("http://localhost:0/?ST={SAMPLE}#x"),
            format!("http://localhost:0/?XST={SAMPLE}"),
        ] {
            assert!(Ticket::from_callback(&bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn debug_never_shows_the_ticket() {
        let request = Request::Store(Ticket::parse(SAMPLE).unwrap(), Region::Eu);
        assert!(!format!("{request:?}").contains("0123456789"));
    }

    #[test]
    fn requests_survive_the_pipe() {
        let ticket = Ticket::parse(SAMPLE).unwrap();
        for request in [Request::Store(ticket, Region::Eu), Request::Probe, Request::Clear] {
            assert_eq!(Request::decode(&request.encode()), Some(request));
        }
    }

    #[test]
    fn malformed_requests_are_refused() {
        let store = format!("FARO-1\nstore\n{SAMPLE}\nEU\n");
        for bad in [
            String::new(),
            "FARO-1\nprobe".into(),
            "FARO-2\nprobe\n".into(),
            "FARO-1\nprobe\nextra\n".into(),
            format!("FARO-1\nstore\n{SAMPLE}\neu\n"),
            format!("FARO-1\nstore\n{SAMPLE}\nXX\n"),
            format!("{store}extra\n"),
            "x".repeat(REQUEST_LIMIT + 1),
        ] {
            assert!(Request::decode(bad.as_bytes()).is_none(), "{bad:?}");
        }
    }
}
