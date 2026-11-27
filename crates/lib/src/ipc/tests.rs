// Disk Atlas - A cross-platform filesystem explorer.
//
// Copyright (C) 2026 Julian A. Loy.
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
//
// See the LICENSE file for the full license text.

use std::fmt::Debug;

use super::*;

fn device() -> Device {
    Device {
        path: r"\\.\PhysicalDrive3".into(),
        model: Some("Vendor Disk".into()),
        size: 1 << 40,
        sector_size: 4096,
        removable: true,
    }
}

/// Round trip, every proper prefix fails, one trailing byte fails.
fn check<T: Debug + PartialEq>(
    payload: Vec<u8>,
    expect: T,
    decode: impl Fn(&[u8]) -> Result<T, ProtocolError>,
) {
    assert_eq!(decode(&payload).unwrap(), expect);
    for cut in 0..payload.len() {
        assert!(decode(&payload[..cut]).is_err(), "prefix {cut} decoded");
    }
    let mut longer = payload;
    longer.push(0);
    assert!(decode(&longer).is_err(), "trailing byte accepted");
}

#[test]
fn every_message_round_trips_and_rejects_damage() {
    let hello = Hello::new(ROLE_HELPER, "Disk Atlas helper", "1.2.3");
    check(hello.encode().unwrap(), hello, Hello::decode);
    let err = ErrorPayload {
        code: ErrorCode::OutOfBounds,
        message: "past the end".into(),
    };
    check(err.encode(), err, ErrorPayload::decode);
    let dev = device();
    check(dev.encode().unwrap(), dev.clone(), Device::decode);
    let no_model = Device {
        model: None,
        ..device()
    };
    check(no_model.encode().unwrap(), no_model, Device::decode);
    let list = vec![
        device(),
        Device {
            model: None,
            ..device()
        },
    ];
    check(encode_device_list(&list).unwrap(), list, decode_device_list);
    let open = OpenDeviceRequest { path: "x".into() };
    check(open.encode().unwrap(), open, OpenDeviceRequest::decode);
    let reply = OpenDeviceReply {
        device: 7,
        size: 99,
        sector_size: 512,
    };
    check(reply.encode(), reply, OpenDeviceReply::decode);
    let read = ReadDeviceRequest {
        device: 1,
        offset: u64::MAX,
        len: MAX_READ,
    };
    check(read.encode().unwrap(), read, ReadDeviceRequest::decode);
    let close = CloseDeviceRequest { device: 4 };
    check(close.encode(), close, CloseDeviceRequest::decode);
    assert!(decode_empty(&[]).is_ok());
    assert!(decode_empty(&[0]).is_err());
}

#[test]
fn bad_tags_limits_and_utf8_are_malformed() {
    // bool and option tag
    let mut d = device().encode().unwrap();
    let last = d.len() - 1;
    d[last] = 2;
    assert!(Device::decode(&d).is_err());
    let mut d = Device {
        model: None,
        ..device()
    }
    .encode()
    .unwrap();
    let tag = 4 + device().path.len();
    d[tag] = 2;
    assert!(Device::decode(&d).is_err());
    // read length over the limit, string over its limit, invalid UTF-8
    let mut e = Encoder::new();
    e.u32(1).u64(0).u32(MAX_READ + 1);
    assert!(ReadDeviceRequest::decode(&e.finish()).is_err());
    let mut e = Encoder::new();
    e.u32(1025);
    assert!(OpenDeviceRequest::decode(&e.finish()).is_err());
    assert!(OpenDeviceRequest::decode(&[2, 0, 0, 0, 0xff, 0xfe]).is_err());
    // list count over the limit and over the payload
    assert!(decode_device_list(&[0, 1, 0, 0]).is_err());
    assert!(decode_device_list(&[3, 0, 0, 0]).is_err());
    // hello: magic, version, role
    let mut h = Hello::new(ROLE_HOST, "a", "b").encode().unwrap();
    h[0] = b'X';
    assert!(matches!(Hello::decode(&h), Err(ProtocolError::BadMagic)));
    let mut hello = Hello::new(ROLE_HOST, "a", "b");
    assert!(hello.check(ROLE_HELPER).is_err());
    hello.version = 2;
    assert!(hello.check(ROLE_HOST).is_err());
    assert_eq!(ErrorCode::from_u16(999), ErrorCode::Io);
    assert_eq!(ErrorCode::from_u16(12), ErrorCode::TooManyHandles);
}

fn raw(len: u32, flags: u16, payload: &[u8]) -> Vec<u8> {
    let mut v = len.to_le_bytes().to_vec();
    v.extend_from_slice(&5u32.to_le_bytes());
    v.extend_from_slice(&KIND_READ_DEVICE.to_le_bytes());
    v.extend_from_slice(&flags.to_le_bytes());
    v.extend_from_slice(payload);
    v
}

#[test]
fn frame_header_bounds_and_flag_rules() {
    let mut buf = Vec::new();
    write_frame(&mut buf, 9, KIND_CLOSE_DEVICE, FLAG_REPLY, &[1, 2, 3]).unwrap();
    let mut r = &buf[..];
    let f = read_frame(&mut r).unwrap().unwrap();
    assert_eq!(
        (f.id, f.kind, f.flags, f.payload.as_slice()),
        (9, KIND_CLOSE_DEVICE, 1, &[1, 2, 3][..])
    );
    assert!(read_frame(&mut r).unwrap().is_none());
    // EOF mid-frame at every cut
    for cut in 1..buf.len() {
        assert!(read_frame(&mut &buf[..cut]).is_err(), "cut {cut}");
    }
    // length bounds
    assert!(matches!(
        read_frame(&mut &raw(7, 0, &[])[..]),
        Err(ProtocolError::BadLength(7))
    ));
    assert!(read_frame(&mut &raw(MAX_FRAME + 1, 0, &[])[..]).is_err());
    assert!(read_frame(&mut &raw(8, 0, &[])[..]).unwrap().is_some());
    // flags
    for flags in [8u16, FLAG_ERROR, FLAG_NO_REPLY | FLAG_REPLY, 0x8000] {
        assert!(
            matches!(
                read_frame(&mut &raw(8, flags, &[])[..]),
                Err(ProtocolError::BadFlags(_))
            ),
            "{flags}"
        );
    }
    assert!(
        read_frame(&mut &raw(8, FLAG_REPLY | FLAG_ERROR, &[])[..])
            .unwrap()
            .is_some()
    );
    assert!(write_frame(&mut Vec::new(), 1, 1, FLAG_ERROR, &[]).is_err());
    // a claimed 16 MiB frame with no bytes behind it fails without panic
    assert!(read_frame(&mut &raw(MAX_FRAME, 0, &[1])[..]).is_err());
}

#[test]
fn write_messages_round_trip_and_bound_every_length() {
    let open = OpenDeviceWritableRequest {
        path: r"\.\PhysicalDrive3".into(),
        start: 1 << 20,
        len: 1 << 30,
    };
    check(
        open.encode().unwrap(),
        open,
        OpenDeviceWritableRequest::decode,
    );
    let write = WriteDeviceRequest {
        device: 7,
        offset: 4096,
        bytes: vec![0xAB; 1024],
    };
    check(write.encode().unwrap(), write, WriteDeviceRequest::decode);
    let flush = FlushDeviceRequest { device: 9 };
    check(flush.encode(), flush, FlushDeviceRequest::decode);

    // A path over 1024 bytes does not encode and does not decode.
    let long = OpenDeviceWritableRequest {
        path: "x".repeat(1025),
        start: 0,
        len: 512,
    };
    assert!(long.encode().is_err());
    let mut raw = Vec::new();
    raw.extend_from_slice(&1025u32.to_le_bytes());
    raw.extend_from_slice(&[b'x'; 1025]);
    raw.extend_from_slice(&[0; 16]);
    assert!(OpenDeviceWritableRequest::decode(&raw).is_err());

    // The write payload: exactly MAX_WRITE is fine, one more is not (encode
    // and decode), and a length that claims more than the frame holds fails.
    let max = WriteDeviceRequest {
        device: 1,
        offset: 0,
        bytes: vec![0; MAX_WRITE],
    };
    let wire = max.encode().unwrap();
    assert_eq!(WriteDeviceRequest::decode(&wire).unwrap(), max);
    let over = WriteDeviceRequest {
        bytes: vec![0; MAX_WRITE + 1],
        ..max
    };
    assert!(over.encode().is_err());
    let mut raw = Vec::new();
    raw.extend_from_slice(&1u32.to_le_bytes());
    raw.extend_from_slice(&0u64.to_le_bytes());
    raw.extend_from_slice(&u32::try_from(MAX_WRITE + 1).unwrap().to_le_bytes());
    raw.extend_from_slice(&vec![0; MAX_WRITE + 1]);
    assert!(WriteDeviceRequest::decode(&raw).is_err());
    let mut raw = Vec::new();
    raw.extend_from_slice(&1u32.to_le_bytes());
    raw.extend_from_slice(&0u64.to_le_bytes());
    raw.extend_from_slice(&u32::MAX.to_le_bytes());
    raw.extend_from_slice(&[0; 8]);
    assert!(WriteDeviceRequest::decode(&raw).is_err());
}
