use std::net::{IpAddr, Ipv4Addr};

use xo_raknet::{Admission, MAX_RATE_TRACKED_IPS, RATE_WINDOW_MS, RateLimiter};

fn ip(n: u32) -> IpAddr {
    IpAddr::V4(Ipv4Addr::from(0x0a00_0000 + n))
}

#[test]
fn blocks_an_address_over_its_window_budget() {
    let mut limiter = RateLimiter::new(120, 100_000);
    for _ in 0..120 {
        assert_eq!(limiter.admit(ip(1), 5), Admission::Accept);
    }
    assert_eq!(limiter.admit(ip(1), 5), Admission::Exceeded);
    assert_eq!(limiter.admit(ip(2), 5), Admission::Accept);
    assert_eq!(limiter.admit(ip(1), 5 + RATE_WINDOW_MS), Admission::Accept);
}

#[test]
fn drops_over_the_global_budget_and_untracked_addresses() {
    let mut limiter = RateLimiter::new(120, 3);
    for n in 0..3 {
        assert_eq!(limiter.admit(ip(n), 0), Admission::Accept);
    }
    assert_eq!(limiter.admit(ip(9), 0), Admission::Drop);
    assert_eq!(limiter.admit(ip(9), RATE_WINDOW_MS), Admission::Accept);

    let tracked = u32::try_from(MAX_RATE_TRACKED_IPS).unwrap();
    let mut limiter = RateLimiter::new(120, u32::MAX);
    for n in 0..tracked {
        assert_eq!(limiter.admit(ip(n), 0), Admission::Accept);
    }
    assert_eq!(limiter.admit(ip(tracked), 0), Admission::Drop);
    assert_eq!(limiter.admit(ip(0), 0), Admission::Accept);
}

#[test]
fn bursts_share_the_limit_of_many_windows() {
    let mut limiter = RateLimiter::new(2, 100).with_bursts(5);
    for _ in 0..10 {
        assert_eq!(limiter.admit(ip(1), 0), Admission::Accept);
    }
    let last = RATE_WINDOW_MS * 5 - 1;
    assert_eq!(limiter.admit(ip(1), last), Admission::Exceeded);
    assert_eq!(limiter.admit(ip(1), last + 1), Admission::Accept);
}
