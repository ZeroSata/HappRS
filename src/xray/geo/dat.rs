//! Check Xray DAT envelopes and distinguish CIDRs from domain records.
//! Xray itself checks the categories referenced by the profiles.
use happrs::routing::Kind;

fn number(data: &mut &[u8]) -> Option<usize> {
    let mut n = 0;
    for shift in (0..35).step_by(7) {
        let (&b, rest) = data.split_first()?;
        *data = rest;
        n |= usize::from(b & 127) << shift;
        if b < 128 {
            return Some(n);
        }
    }
    None
}

fn field<'a>(data: &mut &'a [u8], tag: u8) -> Option<&'a [u8]> {
    *data = data.strip_prefix(&[tag])?;
    let n = number(data)?;
    let (body, rest) = data.split_at_checked(n)?;
    *data = rest;
    Some(body)
}

fn cidr(mut record: &[u8]) -> Option<()> {
    let ip = field(&mut record, 10)?;
    if !matches!(ip.len(), 4 | 16) {
        return None;
    }
    if !record.is_empty() {
        record = record.strip_prefix(&[16])?;
        if number(&mut record)? > ip.len() * 8 {
            return None;
        }
    }
    record.is_empty().then_some(())
}

fn domain(mut record: &[u8]) -> Option<()> {
    if let Some(rest) = record.strip_prefix(&[8]) {
        record = rest;
        if number(&mut record)? > 3 {
            return None;
        }
    }
    let value = std::str::from_utf8(field(&mut record, 18)?).ok()?;
    if value.is_empty() {
        return None;
    }
    while !record.is_empty() {
        field(&mut record, 26)?;
    }
    Some(())
}

pub(super) fn first_code(mut data: &[u8], kind: Kind) -> Option<&str> {
    let mut first = None;
    while !data.is_empty() {
        let mut entry = field(&mut data, 10)?;
        let code = std::str::from_utf8(field(&mut entry, 10)?).ok()?;
        if code.is_empty() || code.len() > 256 || !code.is_ascii() {
            return None;
        }
        while entry.starts_with(&[18]) {
            let item = field(&mut entry, 18)?;
            match kind {
                Kind::GeoIp => cidr(item)?,
                Kind::GeoSite => domain(item)?,
                _ => return None,
            }
            first.get_or_insert(code);
        }
        if !entry.is_empty() && !(kind == Kind::GeoIp && matches!(entry, [24, 0 | 1])) {
            return None;
        }
    }
    first
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_swapped_truncated_and_empty_files() {
        let ip = [10, 11, 10, 1, 65, 18, 6, 10, 4, 127, 0, 0, 1];
        let site = [10, 8, 10, 1, 66, 18, 3, 18, 1, 97];
        assert_eq!(first_code(&ip, Kind::GeoIp), Some("A"));
        assert_eq!(first_code(&site, Kind::GeoSite), Some("B"));
        assert_eq!(first_code(&ip, Kind::GeoSite), None);
        assert_eq!(first_code(&site, Kind::GeoIp), None);
        for end in 0..ip.len() {
            assert_eq!(first_code(&ip[..end], Kind::GeoIp), None);
        }
        assert_eq!(
            first_code(&[ip.as_slice(), &[10, 0x80]].concat(), Kind::GeoIp),
            None
        );
    }
}
