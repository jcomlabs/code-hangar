//! General AI's keys: a list, one key per online service (origin), kept in one Credential
//! Manager account (owner decision of 15 Oct 2026: changing the address never loses a key).
//!
//! Stored as `v2` and then one `origin<TAB>key` line per service, the most recently saved
//! last. An earlier build's single `origin<LF>key`, or a bare key saved without a service,
//! still reads. Keys and origins never hold whitespace (keys are checked before saving, and an
//! origin is a normalised URL), so the separators can't be smuggled in.

use zeroize::Zeroizing;

const HEADER: &str = "v2";

/// The saved keys, never leaving the crates that send them.
#[derive(Default)]
pub struct GeneralKeys {
    /// (origin, key), the most recently saved last.
    pub bound: Vec<(String, Zeroizing<String>)>,
    /// A key an earlier build saved without the service it was for: sent nowhere.
    pub unbound: Option<Zeroizing<String>>,
}

/// The current General AI account, falling back to the legacy account when empty.
/// Both values come from the checked snapshot that will be used for the write.
pub fn from_accounts(accounts: &[Option<Zeroizing<String>>]) -> GeneralKeys {
    accounts
        .iter()
        .flatten()
        .find(|secret| !secret.is_empty())
        .map(|secret| parse(secret))
        .unwrap_or_default()
}

/// Read the account's stored text.
pub fn parse(stored: &str) -> GeneralKeys {
    let mut lines = stored.split('\n');
    if lines.next() == Some(HEADER) {
        return GeneralKeys {
            bound: lines
                .filter_map(|line| line.split_once('\t'))
                .filter(|(origin, key)| !origin.is_empty() && !key.is_empty())
                .map(|(origin, key)| (origin.to_string(), Zeroizing::new(key.to_string())))
                .collect(),
            unbound: None,
        };
    }
    match stored.split_once('\n') {
        Some((origin, key)) if !origin.is_empty() && !key.is_empty() => GeneralKeys {
            bound: vec![(origin.to_string(), Zeroizing::new(key.to_string()))],
            unbound: None,
        },
        Some(_) => GeneralKeys::default(),
        None if stored.is_empty() => GeneralKeys::default(),
        None => GeneralKeys {
            bound: Vec::new(),
            unbound: Some(Zeroizing::new(stored.to_string())),
        },
    }
}

/// The stored text of `bound` with `key` saved (or saved again) for `origin`, as the most
/// recent. A key saved without a service is dropped: keys with a service replace it.
pub fn with_key(
    bound: &[(String, Zeroizing<String>)],
    origin: &str,
    key: &str,
) -> Zeroizing<String> {
    let mut stored = Zeroizing::new(String::from(HEADER));
    for (saved, saved_key) in bound.iter().filter(|(saved, _)| saved != origin) {
        stored.push('\n');
        stored.push_str(saved);
        stored.push('\t');
        stored.push_str(saved_key);
    }
    stored.push('\n');
    stored.push_str(origin);
    stored.push('\t');
    stored.push_str(key);
    stored
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_keeps_every_service_and_reads_earlier_formats() {
        let one = with_key(&[], "https://a.example:443", "key-a-0000000001");
        let two = with_key(
            &parse(&one).bound,
            "https://b.example:443",
            "key-b-0000000002",
        );
        let again = with_key(
            &parse(&two).bound,
            "https://a.example:443",
            "key-a-0000000003",
        );
        let keys = parse(&again);
        let found: Vec<(&str, &str)> = keys
            .bound
            .iter()
            .map(|(origin, key)| (origin.as_str(), key.as_str()))
            .collect();
        assert_eq!(
            found,
            vec![
                ("https://b.example:443", "key-b-0000000002"),
                ("https://a.example:443", "key-a-0000000003")
            ]
        );
        let single = parse("https://a.example:443\nkey-a-0000000001");
        assert_eq!(single.bound.len(), 1);
        assert!(parse("bare-legacy-key-000001").unbound.is_some());
        assert!(parse("").bound.is_empty() && parse("").unbound.is_none());
    }
}
