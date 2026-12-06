//! Which addresses the browser opens, what "a site" is, and which pages are
//! this machine's own.
//!
//! Only web pages (`http:` and `https:`) and the empty page (`about:blank`).
//! Everything else (`file:`, `chrome:`, `edge:`, `devtools:`,
//! `view-source:`, `javascript:`, `data:`, `blob:`, other `about:` pages,
//! extension pages, …) is refused when it is asked for, and a main-frame
//! navigation there that a page starts itself is stopped before it happens
//! ([`crate::browser`] holds every top-level document request of a tab and
//! lets only these through).
//!
//! Every decision is made on the address as a browser reads it (the `url`
//! crate follows the same standard, WHATWG URL): `http://127.0.0.1@other.test/`
//! goes to `other.test`, `http://other.test\@127.0.0.1/` too (a backslash is
//! a slash in a web address), `http://0x7f.1/` is `127.0.0.1`, and upper
//! case or a trailing dot change nothing that matters. What is sent to the
//! browser is that parsed address written out again ([`normalize`]), so
//! Octet and the browser never read one string two ways.

use url::{Host, Url};

/// Why an address is not opened: one sentence for a person.
pub fn check(address: &str) -> Result<(), String> {
    normalize(address).map(|_| ())
}

/// The address as the browser will read it, written out again (lower-case
/// scheme and host, `0x7f.1` as `127.0.0.1`, international names in their
/// `xn--` form, …), or why it is not opened.
pub fn normalize(address: &str) -> Result<String, String> {
    let address = address.trim();
    if address.is_empty() {
        return Err("No address was given.".into());
    }
    if address.chars().any(char::is_control) {
        return Err("That address holds characters an address cannot have.".into());
    }
    let Some(scheme) = scheme(address) else {
        return Err(format!(
            "\"{address}\" is not a whole address; it needs to start with http:// or https://."
        ));
    };
    match scheme.as_str() {
        "http" | "https" => {
            // `http:example.com` and `http:/x` are read by browsers as
            // `http://example.com/`; Octet asks for the two slashes, so that
            // a half address is never guessed at.
            let rest = &address[scheme.len() + 1..];
            let slashes = rest.chars().take_while(|c| *c == '/' || *c == '\\').count();
            if slashes < 2 {
                return Err(format!("\"{address}\" is not a complete web address."));
            }
            match Url::parse(address) {
                Ok(url) if url.host_str().is_some_and(|host| !host.is_empty()) => Ok(url.to_string()),
                _ => Err(format!("\"{address}\" is not a complete web address.")),
            }
        }
        "about" => {
            if address.eq_ignore_ascii_case("about:blank") {
                Ok("about:blank".into())
            } else {
                Err(format!("{OPENS_ONLY} \"{address}\" is a page of the browser's own."))
            }
        }
        scheme => Err(format!("{OPENS_ONLY} \"{scheme}:\" addresses are not opened.")),
    }
}

/// Whether a page may go to this address (the same rule, without the reason).
pub fn allowed(address: &str) -> bool {
    check(address).is_ok()
}

/// The site of a web address, for "asked once per site": its host name in
/// lower case, without a leading `www.`, a trailing dot or the port. An IP
/// address is its own site (`127.0.0.1`, `[::1]`); an international name is
/// given in its `xn--` form, as the browser uses it. `None` for anything
/// that is not an `http:` or `https:` address with a host.
pub fn site(address: &str) -> Option<String> {
    let url = web(address)?;
    Some(match url.host()? {
        Host::Domain(name) => site_name(name),
        Host::Ipv4(ip) => ip.to_string(),
        Host::Ipv6(ip) => format!("[{ip}]"),
    })
}

/// A site's name as [`site`] gives it, from a name a person or a caller
/// wrote (`WWW.Other.Test.` → `other.test`).
pub fn site_name(name: &str) -> String {
    let name = name.trim().trim_end_matches('.').to_ascii_lowercase();
    match name.strip_prefix("www.") {
        Some(rest) if !rest.is_empty() => rest.to_string(),
        _ => name,
    }
}

/// Whether an address is one of this machine's own pages, and nothing else:
/// the host `localhost`, any `*.localhost` (both also with a trailing dot,
/// which the browser treats the same), any IPv4 address in `127.0.0.0/8`,
/// and the IPv6 address `::1`. Not `0.0.0.0`, not the machine's name or its
/// address on the network, not a name that merely resolves to 127.0.0.1.
pub fn is_local(address: &str) -> bool {
    let Some(url) = web(address) else { return false };
    match url.host() {
        Some(Host::Domain(name)) => {
            let name = name.trim_end_matches('.').to_ascii_lowercase();
            name == "localhost" || name.ends_with(".localhost")
        }
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip == std::net::Ipv6Addr::LOCALHOST,
        None => false,
    }
}

/// The parsed address, when it is a web page (`http:` or `https:`).
fn web(address: &str) -> Option<Url> {
    let url = Url::parse(address.trim()).ok()?;
    matches!(url.scheme(), "http" | "https").then_some(url)
}

const OPENS_ONLY: &str = "The browser in Octet opens only web pages (http: and https:) and about:blank;";

/// The scheme of an address in lower case: letters, digits, `+`, `-` and
/// `.` before the first `:`, starting with a letter.
fn scheme(address: &str) -> Option<String> {
    let (scheme, _) = address.split_once(':')?;
    let mut chars = scheme.chars();
    let first = chars.next()?;
    if !first.is_ascii_alphabetic() || !chars.all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)) {
        return None;
    }
    Some(scheme.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_pages_and_the_empty_page_are_opened() {
        for address in [
            "http://127.0.0.1:3000/",
            "https://example.com",
            "HTTPS://Example.com/a?b#c",
            "http://localhost:8080/path",
            "  http://other.test/  ",
            "about:blank",
            "ABOUT:BLANK",
        ] {
            assert_eq!(check(address), Ok(()), "{address}");
            assert!(allowed(address));
        }
    }

    #[test]
    fn everything_else_is_refused_with_a_sentence() {
        for address in [
            "file:///C:/Windows/win.ini",
            "file:///etc/passwd",
            "chrome://settings",
            "edge://settings",
            "devtools://devtools/bundled/inspector.html",
            "view-source:https://example.com",
            "javascript:alert(1)",
            "data:text/html,<b>hi</b>",
            "blob:https://example.com/1234",
            "about:settings",
            "about:srcdoc",
            "chrome-extension://abc/page.html",
            "ftp://example.com",
            "ws://127.0.0.1:1/",
            "filesystem:http://example.com/temporary/x",
        ] {
            let why = check(address).expect_err(address);
            assert!(why.ends_with('.'), "{why}");
            assert!(!allowed(address));
        }
        assert!(check("file:///x").unwrap_err().contains("\"file:\" addresses are not opened"));
        assert!(check("about:settings").unwrap_err().contains("the browser's own"));
    }

    #[test]
    fn half_addresses_and_odd_characters_are_refused() {
        for address in [
            "",
            "   ",
            "example.com",
            "localhost:3000",
            "http:",
            "http://",
            "https:///",
            "http:example.com",
            "http:/example.com",
            "http://:80/",
            "http://exa mple.com/",
            "http://[::1/",
        ] {
            assert!(check(address).is_err(), "{address}");
        }
        assert!(check("http://exa\nmple.com").is_err());
        assert!(check("http://example.com/\u{0}").is_err());
        // "localhost:3000" reads as the scheme "localhost": not a web page.
        assert!(check("localhost:3000").unwrap_err().contains("\"localhost:\""));
        assert!(check("example.com").unwrap_err().contains("http://"));
    }

    #[test]
    fn what_is_sent_is_the_address_as_the_browser_reads_it() {
        for (asked, sent) in [
            ("HTTP://Example.COM", "http://example.com/"),
            ("http://127.0.0.1@other.test/", "http://127.0.0.1@other.test/"),
            ("http://other.test\\@127.0.0.1/", "http://other.test/@127.0.0.1/"),
            ("http://0x7f.1/", "http://127.0.0.1/"),
            ("http://127.1:8080/a", "http://127.0.0.1:8080/a"),
            ("http://LOCALHOST./x", "http://localhost./x"),
            ("http://[0:0::1]:3000/", "http://[::1]:3000/"),
            ("https://bücher.example/", "https://xn--bcher-kva.example/"),
            ("http://example.com:80/", "http://example.com/"),
            ("  http://a.test/b c  ", "http://a.test/b%20c"),
            ("about:BLANK", "about:blank"),
        ] {
            assert_eq!(normalize(asked).as_deref(), Ok(sent), "{asked}");
        }
    }

    #[test]
    fn a_site_is_the_host_without_www_port_or_trailing_dot() {
        for (address, wanted) in [
            ("http://other.test:8080/x", Some("other.test")),
            ("http://WWW.Other.Test/", Some("other.test")),
            ("http://www.other.test./", Some("other.test")),
            ("http://sub.other.test/", Some("sub.other.test")),
            ("http://www2.other.test/", Some("www2.other.test")),
            ("http://user:pass@other.test/", Some("other.test")),
            ("http://127.0.0.1@other.test/", Some("other.test")),
            ("http://other.test\\@127.0.0.1/", Some("other.test")),
            ("http://0x7f.1:3000/", Some("127.0.0.1")),
            ("http://[::1]:3000/", Some("[::1]")),
            ("https://bücher.example/", Some("xn--bcher-kva.example")),
            ("http://www./", Some("www")),
            ("about:blank", None),
            ("file:///C:/x", None),
            ("not an address", None),
        ] {
            assert_eq!(site(address).as_deref(), wanted, "{address}");
        }
        assert_eq!(site_name(" WWW.Other.Test. "), "other.test");
        assert_eq!(site_name("www."), "www");
    }

    #[test]
    fn local_is_this_machines_own_pages_and_nothing_else() {
        for address in [
            "http://localhost/",
            "http://LOCALHOST:3000/",
            "http://localhost./",
            "http://app.localhost/",
            "http://a.b.localhost.:8080/",
            "http://127.0.0.1:5173/",
            "http://127.255.255.254/",
            "http://0x7f.1/",
            "http://127.1/",
            "http://[::1]:3000/",
            "http://[0:0:0:0:0:0:0:1]/",
            "https://user:pass@localhost/",
            // A backslash is a slash: this goes to localhost, path "/@other.test/".
            "http://localhost\\@other.test/",
        ] {
            assert!(is_local(address), "{address} should be local");
        }
        for address in [
            "http://0.0.0.0:3000/",
            "http://[::]/",
            "http://[::ffff:127.0.0.1]/",
            "http://192.168.1.10/",
            "http://10.0.0.1/",
            "http://my-pc/",
            "http://localhost.example.com/",
            "http://notlocalhost/",
            "http://127.0.0.1.nip.io/",
            "http://127.0.0.1@other.test/",
            "http://other.test\\@127.0.0.1/",
            "http://other.test/?localhost",
            "file:///localhost",
            "about:blank",
            "ws://localhost/",
        ] {
            assert!(!is_local(address), "{address} should not be local");
        }
    }
}
