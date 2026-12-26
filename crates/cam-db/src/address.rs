//! Network addresses of machines, checked when they are typed or read.

use std::fmt;
use std::net::{IpAddr, SocketAddr};
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// The IP address of one device, with a port when one is given.
///
/// It is written as `192.168.1.20`, `192.168.1.20:8193`, `fd00::20` or
/// `[fd00::20]:8193`. Nothing is guessed: what is not exactly that is refused,
/// `192.168.001.020` too, which some programs read as octal numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Address {
    ip: IpAddr,
    port: Option<u16>,
}

impl FromStr for Address {
    type Err = AddressError;

    fn from_str(text: &str) -> Result<Self, AddressError> {
        let text = text.trim();
        let refused = |reason| AddressError {
            text: text.to_owned(),
            reason,
        };
        let (ip, port) = if let Ok(ip) = text.parse::<IpAddr>() {
            (ip, None)
        } else {
            match text.parse::<SocketAddr>() {
                // The zone in `[fe80::1%5]` is a network card of one computer.
                Ok(SocketAddr::V6(v6)) if v6.scope_id() != 0 => {
                    return Err(refused(Reason::Unreadable));
                }
                Ok(socket) if socket.port() != 0 => (socket.ip(), Some(socket.port())),
                _ => return Err(refused(Reason::Unreadable)),
            }
        };
        let broadcast = matches!(ip, IpAddr::V4(v4) if v4.is_broadcast());
        if ip.is_unspecified() || ip.is_multicast() || broadcast {
            return Err(refused(Reason::NotOneDevice));
        }
        Ok(Self { ip, port })
    }
}

impl fmt::Display for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.port {
            Some(port) => SocketAddr::new(self.ip, port).fmt(f),
            None => self.ip.fmt(f),
        }
    }
}

impl TryFrom<String> for Address {
    type Error = AddressError;

    fn try_from(text: String) -> Result<Self, AddressError> {
        text.parse()
    }
}

impl From<Address> for String {
    fn from(address: Address) -> Self {
        address.to_string()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reason {
    Unreadable,
    NotOneDevice,
}

/// Why a text is not the [`Address`] of a machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddressError {
    text: String,
    reason: Reason,
}

impl fmt::Display for AddressError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = &self.text;
        match self.reason {
            Reason::Unreadable => write!(
                f,
                "\"{text}\" is not an IP address like 192.168.1.20 or 192.168.1.20:8193"
            ),
            Reason::NotOneDevice => write!(f, "{text} is not the address of one device"),
        }
    }
}

impl std::error::Error for AddressError {}

#[cfg(test)]
mod tests {
    use super::Address;

    #[test]
    fn what_is_written_is_read_back() {
        for text in [
            "192.168.1.20",
            "192.168.1.20:8193",
            "127.0.0.1",
            "fd00::20",
            "[fd00::20]:8193",
        ] {
            let address: Address = text.parse().unwrap();
            assert_eq!(address.to_string(), text);
            assert_eq!(address.to_string().parse(), Ok(address));
        }
        let spaced: Address = "  10.0.0.7:21\t".parse().unwrap();
        assert_eq!(spaced.to_string(), "10.0.0.7:21");
    }

    #[test]
    fn nothing_is_guessed() {
        for text in [
            "",
            "192.168.1",
            "192.168.1.300",
            "192.168.001.020",
            "192,168,1,20",
            "192.168.1.20:",
            "192.168.1.20:0",
            "192.168.1.20:70000",
            "192.168.1.20/24",
            "ftp://192.168.1.20",
            "mill-1",
            "[fe80::1%5]:21",
            // Every device, or many of them.
            "0.0.0.0",
            "255.255.255.255:21",
            "224.0.0.1",
            "::",
            "ff02::1",
        ] {
            assert!(text.parse::<Address>().is_err(), "{text} was taken");
        }
    }
}
