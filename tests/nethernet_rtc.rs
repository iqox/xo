use std::collections::VecDeque;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant};

use bytes::Bytes;
use str0m::channel::{ChannelConfig, Reliability};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, Input, Output, RtcConfig};
use xo_nethernet::{
    Channel, CloseReason, HANDSHAKE_TIMEOUT, MAX_PENDING_BYTES, PeerEvent, PeerSession,
    Reassembler, RtcError, encode_segments,
};

fn address(port: u16) -> SocketAddr {
    SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port)
}

#[test]
fn negotiates_and_exchanges_fragmented_messages() {
    let client_address = address(41001);
    let server_address = address(41002);
    let start = Instant::now();

    let mut client = RtcConfig::new().build(start);
    client.add_local_candidate(Candidate::host(client_address, Protocol::Udp).unwrap());
    let mut api = client.sdp_api();
    let reliable = api.add_channel_with_config(ChannelConfig {
        label: "ReliableDataChannel".into(),
        ordered: true,
        ..Default::default()
    });
    api.add_channel_with_config(ChannelConfig {
        label: "UnreliableDataChannel".into(),
        ordered: false,
        reliability: Reliability::MaxRetransmits { retransmits: 0 },
        ..Default::default()
    });
    let (offer, pending) = api.apply().unwrap();

    let (mut server, answer) =
        PeerSession::accept_offer(&offer.to_sdp_string(), &[server_address], start).unwrap();
    client
        .sdp_api()
        .accept_answer(
            pending,
            str0m::change::SdpAnswer::from_sdp_string(&answer).unwrap(),
        )
        .unwrap();

    let to_server = vec![0x42_u8; 24_000];
    let to_client = vec![0x99_u8; 18_000];
    let mut client_reassembler = Reassembler::new();
    let mut client_received = Vec::new();
    let mut server_received = Vec::new();
    let mut opened = false;
    let mut latency = None;
    let mut client_open = false;
    let mut sent = false;
    let mut now = start;

    let mut delivered = 0;
    for _ in 0..1_000 {
        client.handle_input(Input::Timeout(now)).unwrap();
        while client.is_alive() {
            match client.poll_output().unwrap() {
                Output::Timeout(_) => break,
                Output::Transmit(transmit) => server
                    .receive(
                        now,
                        transmit.source,
                        transmit.destination,
                        &transmit.contents,
                    )
                    .unwrap(),
                Output::Event(Event::ChannelOpen(id, _)) if id == reliable => client_open = true,
                Output::Event(Event::ChannelData(data)) if data.id == reliable => {
                    if let Some(message) = client_reassembler
                        .push(Channel::Reliable, &data.data)
                        .unwrap()
                    {
                        client_received.push(message);
                    }
                }
                Output::Event(_) => {}
            }
        }

        let mut events = Vec::new();
        server.advance(now, &mut events);
        for event in events {
            match event {
                PeerEvent::Transmit {
                    source,
                    destination,
                    data,
                } => {
                    let receive = Receive::new(Protocol::Udp, source, destination, &data).unwrap();
                    client.handle_input(Input::Receive(now, receive)).unwrap();
                }
                PeerEvent::Opened => opened = true,
                PeerEvent::Message(message) => server_received.push(message),
                PeerEvent::Latency(measured) => latency = Some(measured),
                PeerEvent::Closed(reason) => panic!("closed: {reason:?}"),
                PeerEvent::Delivered(messages) => delivered = messages,
                PeerEvent::Wake(_) => {}
            }
        }

        if opened && client_open && !sent {
            sent = true;
            let mut frames = Vec::new();
            encode_segments(&to_server, Channel::Reliable, &mut frames).unwrap();
            let mut channel = client.channel(reliable).unwrap();
            for frame in frames {
                assert!(channel.write(true, &frame).unwrap());
            }
            server.send(&to_client).unwrap();
        }
        if !server_received.is_empty()
            && !client_received.is_empty()
            && latency.is_some()
            && delivered > 0
        {
            break;
        }
        now += Duration::from_millis(5);
    }

    assert!(opened);
    assert_eq!(server_received, vec![Bytes::from(to_server)]);
    assert_eq!(client_received, vec![Bytes::from(to_client)]);
    assert_eq!(delivered, 1);
    assert!(latency.is_some_and(|measured| measured < Duration::from_millis(100)));
}

#[test]
fn rejects_bad_input_and_times_out_unopened_sessions() {
    let now = Instant::now();
    assert!(matches!(
        PeerSession::accept_offer("not sdp", &[address(41003)], now),
        Err(RtcError::InvalidOffer(_))
    ));

    let mut client = RtcConfig::new().build(now);
    client.add_local_candidate(Candidate::host(address(41004), Protocol::Udp).unwrap());
    let mut api = client.sdp_api();
    api.add_channel_with_config(ChannelConfig {
        label: "Other".into(),
        ..Default::default()
    });
    let (offer, _) = api.apply().unwrap();
    let (mut session, _) =
        PeerSession::accept_offer(&offer.to_sdp_string(), &[address(41005)], now).unwrap();

    assert_eq!(session.send(b"early"), Err(RtcError::NotOpen));
    let mut events = Vec::new();
    session.advance(now + HANDSHAKE_TIMEOUT, &mut events);
    assert_eq!(
        events.last(),
        Some(&PeerEvent::Closed(CloseReason::HandshakeTimeout))
    );

    let mut later = Vec::new();
    session.advance(now + HANDSHAKE_TIMEOUT * 2, &mut later);
    assert!(later.is_empty());
}

#[test]
fn a_peer_with_half_its_channels_cannot_hoard_messages() {
    let client_address = address(41006);
    let server_address = address(41007);
    let mut now = Instant::now();
    let mut client = RtcConfig::new().build(now);
    client.add_local_candidate(Candidate::host(client_address, Protocol::Udp).unwrap());
    let mut api = client.sdp_api();
    let reliable = api.add_channel_with_config(ChannelConfig {
        label: "ReliableDataChannel".into(),
        ordered: true,
        ..Default::default()
    });
    let (offer, pending) = api.apply().unwrap();
    let (mut server, answer) =
        PeerSession::accept_offer(&offer.to_sdp_string(), &[server_address], now).unwrap();
    let answer = str0m::change::SdpAnswer::from_sdp_string(&answer).unwrap();
    client.sdp_api().accept_answer(pending, answer).unwrap();

    let half = vec![0x42_u8; MAX_PENDING_BYTES / 2];
    let mut frames = Vec::new();
    for message in [&half[..], &half[..]] {
        encode_segments(message, Channel::Reliable, &mut frames).unwrap();
    }
    let mut frames = VecDeque::from(frames);
    let mut client_open = false;
    let mut settled = 0;
    let mut closed = None;
    let mut to_client = VecDeque::new();
    for _ in 0..14_000 {
        client.handle_input(Input::Timeout(now)).unwrap();
        let mut events = Vec::new();
        server.advance(now, &mut events);
        loop {
            loop {
                match client.poll_output().unwrap() {
                    Output::Timeout(_) => break,
                    Output::Transmit(sent) => {
                        server
                            .receive(now, sent.source, sent.destination, &sent.contents)
                            .unwrap();
                        server.advance(now, &mut events);
                    }
                    Output::Event(Event::ChannelOpen(id, _)) => client_open = id == reliable,
                    Output::Event(_) => {}
                }
            }
            for event in events.drain(..) {
                match event {
                    PeerEvent::Transmit {
                        source,
                        destination,
                        data,
                    } => to_client.push_back((source, destination, data)),
                    PeerEvent::Closed(reason) => closed = Some(reason),
                    PeerEvent::Wake(_) => {}
                    other => panic!("unexpected event: {other:?}"),
                }
            }
            let Some((source, destination, data)) = to_client.pop_front() else {
                break;
            };
            let receive = Receive::new(Protocol::Udp, source, destination, &data).unwrap();
            client.handle_input(Input::Receive(now, receive)).unwrap();
        }
        if closed.is_some() {
            break;
        }
        if client_open && let Some(mut channel) = client.channel(reliable) {
            while let Some(frame) = frames.front()
                && channel.write(true, frame).unwrap()
            {
                frames.pop_front();
            }
            if frames.is_empty() && channel.buffered_amount() == 0 {
                settled += 1;
            }
            if settled == 200 {
                assert!(channel.write(true, &[0, 1]).unwrap());
            }
        }
        now += Duration::from_millis(1);
    }
    assert!(settled >= 200, "closed too early: {closed:?}");
    assert_eq!(closed, Some(CloseReason::PendingOverflow));
}

#[test]
fn announces_public_address_and_receives_on_local_address() {
    let client_address = address(41008);
    let local_address = address(41009);
    let public_ip: IpAddr = "203.0.113.5".parse().unwrap();
    let public_address = SocketAddr::new(public_ip, local_address.port());
    let start = Instant::now();

    let mut client = RtcConfig::new().build(start);
    client.add_local_candidate(Candidate::host(client_address, Protocol::Udp).unwrap());
    let mut api = client.sdp_api();
    let reliable = api.add_channel_with_config(ChannelConfig {
        label: "ReliableDataChannel".into(),
        ordered: true,
        ..Default::default()
    });
    api.add_channel_with_config(ChannelConfig {
        label: "UnreliableDataChannel".into(),
        ordered: false,
        reliability: Reliability::MaxRetransmits { retransmits: 0 },
        ..Default::default()
    });
    let (offer, pending) = api.apply().unwrap();

    let (mut server, answer) = PeerSession::accept_offer_with_public(
        &offer.to_sdp_string(),
        &[local_address],
        Some(public_ip),
        start,
    )
    .unwrap();
    assert!(answer.contains("127.0.0.1 41009 typ host"), "{answer}");
    assert!(answer.contains("203.0.113.5 41009 typ srflx"), "{answer}");

    let answer_without_host: String = answer
        .split_inclusive('\n')
        .filter(|line| !line.contains(" typ host"))
        .collect();
    client
        .sdp_api()
        .accept_answer(
            pending,
            str0m::change::SdpAnswer::from_sdp_string(&answer_without_host).unwrap(),
        )
        .unwrap();

    let mut client_reassembler = Reassembler::new();
    let mut client_received = Vec::new();
    let mut server_received = Vec::new();
    let mut opened = false;
    let mut client_open = false;
    let mut sent = false;
    let mut now = start;

    for _ in 0..1_000 {
        client.handle_input(Input::Timeout(now)).unwrap();
        while client.is_alive() {
            match client.poll_output().unwrap() {
                Output::Timeout(_) => break,
                Output::Transmit(transmit) => {
                    assert_eq!(transmit.destination, public_address);
                    server
                        .receive(now, transmit.source, local_address, &transmit.contents)
                        .unwrap();
                }
                Output::Event(Event::ChannelOpen(id, _)) if id == reliable => client_open = true,
                Output::Event(Event::ChannelData(data)) if data.id == reliable => {
                    if let Some(message) = client_reassembler
                        .push(Channel::Reliable, &data.data)
                        .unwrap()
                    {
                        client_received.push(message);
                    }
                }
                Output::Event(_) => {}
            }
        }

        let mut events = Vec::new();
        server.advance(now, &mut events);
        for event in events {
            match event {
                PeerEvent::Transmit {
                    source,
                    destination,
                    data,
                } => {
                    assert_eq!(source, local_address);
                    let receive =
                        Receive::new(Protocol::Udp, public_address, destination, &data).unwrap();
                    client.handle_input(Input::Receive(now, receive)).unwrap();
                }
                PeerEvent::Opened => opened = true,
                PeerEvent::Message(message) => server_received.push(message),
                PeerEvent::Closed(reason) => panic!("closed: {reason:?}"),
                PeerEvent::Latency(_) | PeerEvent::Delivered(_) | PeerEvent::Wake(_) => {}
            }
        }

        if opened && client_open && !sent {
            sent = true;
            let mut frames = Vec::new();
            encode_segments(b"through-nat", Channel::Reliable, &mut frames).unwrap();
            let mut channel = client.channel(reliable).unwrap();
            for frame in frames {
                assert!(channel.write(true, &frame).unwrap());
            }
            server.send(b"from-local").unwrap();
        }
        if !server_received.is_empty() && !client_received.is_empty() {
            break;
        }
        now += Duration::from_millis(5);
    }

    assert!(opened);
    assert_eq!(server_received, vec![Bytes::from_static(b"through-nat")]);
    assert_eq!(client_received, vec![Bytes::from_static(b"from-local")]);
}
