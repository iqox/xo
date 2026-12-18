use xo_nethernet::{
    Channel, FrameError, MAX_MESSAGE_BYTES, MAX_SEGMENT_PAYLOAD, Reassembler, encode_segments,
};

#[test]
fn fragments_and_reassembles_with_countdown() {
    let data = vec![0x5A; 25_000];
    let mut frames = Vec::new();
    encode_segments(&data, Channel::Reliable, &mut frames).unwrap();
    assert_eq!(frames.iter().map(|f| f[0]).collect::<Vec<_>>(), [2, 1, 0]);

    let mut reassembler = Reassembler::new();
    assert_eq!(reassembler.push(Channel::Reliable, &frames[0]), Ok(None));
    assert_eq!(reassembler.push(Channel::Reliable, &frames[1]), Ok(None));
    let done = reassembler
        .push(Channel::Reliable, &frames[2])
        .unwrap()
        .unwrap();
    assert_eq!(&done[..], &data[..]);

    let mut single = Vec::new();
    encode_segments(b"hi", Channel::Unreliable, &mut single).unwrap();
    assert_eq!(&single[0][..], &[0, b'h', b'i']);
    assert_eq!(
        reassembler
            .push(Channel::Unreliable, &single[0])
            .unwrap()
            .unwrap(),
        &b"hi"[..]
    );
}

#[test]
fn rejects_invalid_frames_and_resets_state() {
    let mut reassembler = Reassembler::new();
    assert_eq!(
        reassembler.push(Channel::Reliable, &[]),
        Err(FrameError::Truncated)
    );
    assert_eq!(
        reassembler.push(Channel::Reliable, &[0]),
        Err(FrameError::Truncated)
    );
    assert_eq!(
        reassembler.push(Channel::Unreliable, &[1, 9]),
        Err(FrameError::UnreliableFragment)
    );

    assert_eq!(reassembler.push(Channel::Reliable, &[2, 1]), Ok(None));
    assert_eq!(
        reassembler.push(Channel::Reliable, &[0, 1]),
        Err(FrameError::SequenceMismatch {
            expected: 1,
            got: 0
        })
    );
    assert_eq!(
        reassembler
            .push(Channel::Reliable, &[0, 7])
            .unwrap()
            .unwrap(),
        &[7][..]
    );
}

#[test]
fn bounds_message_size_and_leaves_output_untouched_on_error() {
    let mut reassembler = Reassembler::new();
    let chunk = vec![1_u8; 20_000];
    let mut frame = vec![255_u8];
    frame.extend_from_slice(&chunk);
    let mut error = None;
    for countdown in (0..=255_u8).rev() {
        frame[0] = countdown;
        if let Err(err) = reassembler.push(Channel::Reliable, &frame) {
            error = Some(err);
            break;
        }
    }
    assert_eq!(error, Some(FrameError::MessageTooLarge));

    let mut out = Vec::new();
    assert_eq!(
        encode_segments(&[], Channel::Reliable, &mut out),
        Err(FrameError::Truncated)
    );
    assert_eq!(
        encode_segments(&vec![0; MAX_MESSAGE_BYTES + 1], Channel::Reliable, &mut out),
        Err(FrameError::MessageTooLarge)
    );
    assert_eq!(
        encode_segments(
            &vec![0; MAX_SEGMENT_PAYLOAD + 1],
            Channel::Unreliable,
            &mut out
        ),
        Err(FrameError::UnreliableFragment)
    );
    assert!(out.is_empty());
}
