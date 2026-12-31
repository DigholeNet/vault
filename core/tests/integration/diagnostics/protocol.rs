// SPDX-License-Identifier: MIT
use super::*;

#[test]
fn dns_validation() {
    let query = dns_query("example.com", 123, false).unwrap();
    let mut response = query.clone();
    response[2] = 0x81;
    response[3] = 0x80;
    response[7] = 1;
    response.extend_from_slice(&[0xc0, 0x0c, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 192, 0, 2, 1]);
    assert_eq!(
        dns_answers(&response, "example.com", 123, false).unwrap(),
        vec!["192.0.2.1".parse::<IpAddr>().unwrap()]
    );
    assert_eq!(
        dns_answers(&response, "example.com", 124, false),
        Err(WireError::WrongTransaction)
    );
    assert_eq!(
        dns_answers(&response, "other.example", 123, false),
        Err(WireError::Malformed)
    );
    response[2] |= 2;
    assert_eq!(
        dns_answers(&response, "example.com", 123, false),
        Err(WireError::Truncated)
    );
    response[2] &= !2;
    let answer_offset = query.len();
    response[answer_offset + 1] = answer_offset as u8;
    assert_eq!(
        dns_answers(&response, "example.com", 123, false),
        Err(WireError::Malformed)
    );
    for size in 0..query.len() {
        assert!(dns_answers(&query[..size], "example.com", 123, false).is_err());
    }
    assert!(dns_query("bad\r\nname", 0, false).is_err());
}

#[test]
fn dns_empty_aaaa() {
    let mut response = dns_query("example.com", 7, true).unwrap();
    response[2] = 0x81;
    response[3] = 0x80;
    assert_eq!(dns_answers(&response, "example.com", 7, true), Ok(vec![]));
    response[3] = 0x83;
    assert_eq!(
        dns_answers(&response, "example.com", 7, true),
        Err(WireError::DnsResponse(3))
    );
}

#[test]
fn http_framing() {
    assert_eq!(
        http_status(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nOK", true),
        Ok("HTTP/1.1 200 OK".into())
    );
    assert_eq!(
        http_status(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nOK", true),
        Err(WireError::Truncated)
    );
    assert!(
        http_status(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nOK\r\n0\r\n\r\n",
            true
        )
        .is_ok()
    );
    assert!(
        http_status(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nO",
            true
        )
        .is_err()
    );
    assert!(http_status(b"HTTP/1.1 100 Continue\r\n\r\n", true).is_err());
    assert!(http_status(b"HTTP/1.1 204 No Content\r\n\r\n", true).is_ok());
    let mut sample = b"HTTP/1.1 200 OK\r\nContent-Length: 999999\r\n\r\n".to_vec();
    sample.resize(65536, b'x');
    assert!(http_status(&sample, false).is_ok());
    assert!(http_status(&sample, true).is_err());
    assert!(
        String::from_utf8(https_request("example.com").unwrap())
            .unwrap()
            .starts_with("GET / HTTP/1.1\r\nHost: example.com\r\nRange:")
    );
}

#[test]
fn checksum_roundtrip() {
    let mut packet = vec![8, 0, 0, 0, 0x12, 0x34, 0, 1, 9];
    let sum = icmp_checksum(&packet);
    packet[2..4].copy_from_slice(&sum.to_be_bytes());
    assert_eq!(icmp_checksum(&packet), 0);
}

#[test]
fn dns_aliases() {
    let mut response = dns_query("example.com", 1, false).unwrap();
    response[2] = 0x81;
    response[3] = 0x80;
    response[7] = 3;
    // example.com CNAME alias.example.com (compressed suffix)
    response.extend_from_slice(&[0xc0, 12, 0, 5, 0, 1, 0, 0, 0, 60, 0, 8]);
    let alias_offset = response.len() as u8;
    response.extend_from_slice(&[5, b'a', b'l', b'i', b'a', b's', 0xc0, 12]);
    response.extend_from_slice(&[
        0xc0,
        alias_offset,
        0,
        1,
        0,
        1,
        0,
        0,
        0,
        60,
        0,
        4,
        192,
        0,
        2,
        1,
    ]);
    response.extend_from_slice(&[
        4, b'e', b'v', b'i', b'l', 0, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 192, 0, 2, 9,
    ]);
    assert_eq!(
        dns_answers(&response, "example.com", 1, false).unwrap(),
        vec!["192.0.2.1".parse::<IpAddr>().unwrap()]
    );
    let mut response = dns_query("example.com", 2, true).unwrap();
    response[2] = 0x81;
    response[3] = 0x80;
    response[7] = 1;
    response.extend_from_slice(&[0xc0, 12, 0, 28, 0, 1, 0, 0, 0, 60, 0, 16]);
    response.extend_from_slice(
        &"2001:db8::1"
            .parse::<std::net::Ipv6Addr>()
            .unwrap()
            .octets(),
    );
    assert_eq!(
        dns_answers(&response, "example.com", 2, true).unwrap(),
        vec!["2001:db8::1".parse::<IpAddr>().unwrap()]
    );
}
