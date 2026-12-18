use xo_protocol::{
    BATCH_BUDGET_CAPACITY, BATCH_BUDGET_PER_SECOND, PACKET_BUDGET_CAPACITY,
    PACKET_BUDGET_PER_SECOND, PacketBudget,
};

#[test]
fn starts_full_and_rejects_once_exhausted() {
    let mut budget = PacketBudget::new(10, 5, 1_000);
    assert_eq!(budget.available(), 10);
    assert!(budget.admit(1_000, 10));
    assert!(!budget.admit(1_000, 1));
    assert_eq!(budget.available(), 0);
}

#[test]
fn refills_over_time_up_to_capacity() {
    let mut budget = PacketBudget::new(10, 5, 0);
    assert!(budget.admit(0, 10));
    assert!(!budget.admit(199, 1));
    assert!(budget.admit(200, 1));
    assert!(!budget.admit(200, 1));
    assert!(budget.admit(1_200, 5));
    assert!(budget.admit(60_000, 10));
    assert!(!budget.admit(60_000, 1));
}

#[test]
fn a_clock_going_backwards_grants_nothing() {
    let mut budget = PacketBudget::new(4, 4, 5_000);
    assert!(budget.admit(5_000, 4));
    assert!(!budget.admit(1_000, 1));
    assert!(!budget.admit(5_000, 1));
    assert!(budget.admit(5_250, 1));
}

#[test]
fn rejects_a_single_burst_larger_than_capacity_without_spending() {
    let mut budget = PacketBudget::new(PACKET_BUDGET_CAPACITY, PACKET_BUDGET_PER_SECOND, 0);
    assert!(!budget.admit(0, PACKET_BUDGET_CAPACITY + 1));
    assert_eq!(budget.available(), PACKET_BUDGET_CAPACITY);
    let mut batches = PacketBudget::new(BATCH_BUDGET_CAPACITY, BATCH_BUDGET_PER_SECOND, 0);
    for _ in 0..BATCH_BUDGET_CAPACITY {
        assert!(batches.admit(0, 1));
    }
    assert!(!batches.admit(0, 1));
    assert!(batches.admit(25, 1));
}
