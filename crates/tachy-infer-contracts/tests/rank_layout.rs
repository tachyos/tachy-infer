use tachy_infer_contracts::rank_layout::{LayoutError, Rank, validate_ring};

fn rank(id: u16) -> Rank {
    Rank {
        id,
        node: id + 1,
        device: 0,
        capacity_bytes: 80,
        weights_bytes: 48,
        state_bytes_per_slot: 4,
        workspace_bytes: 6,
        communication_bytes: 2,
        staging_bytes: 0,
        margin_bytes: 2,
    }
}

const RING: &[(u16, u16)] = &[(0, 1), (1, 2), (2, 3), (3, 0)];

#[test]
fn enough_total_memory_does_not_rescue_a_hot_rank_or_hidden_overlap() {
    let mut ranks = [rank(0), rank(1), rank(2), rank(3)];
    let layout = validate_ring(&ranks, 4, 2, RING).unwrap();
    assert_eq!(layout.peak_bytes, [66; 4]);
    ranks[0].weights_bytes += 18;
    assert_eq!(
        validate_ring(&ranks, 4, 2, RING),
        Err(LayoutError::Capacity(0))
    );
    ranks[0] = rank(0);
    ranks[1].staging_bytes = 14;
    assert!(validate_ring(&ranks, 4, 2, RING).is_ok());
    ranks[1].staging_bytes += 1;
    assert_eq!(
        validate_ring(&ranks, 4, 2, RING),
        Err(LayoutError::Capacity(1))
    );
}

#[test]
fn width_devices_and_every_directed_ring_edge_must_match() {
    for width in [1, 4, 8] {
        let ranks = (0..width).map(rank).collect::<Vec<_>>();
        let links = (0..width).map(|i| (i, (i + 1) % width)).collect::<Vec<_>>();
        let plan = validate_ring(&ranks, width, 1, &links).unwrap();
        assert_eq!(plan.devices.len(), usize::from(width));
    }
    let mut ranks = [rank(0), rank(1), rank(2), rank(3)];
    assert_eq!(
        validate_ring(&ranks, 4, 2, &RING[..3]),
        Err(LayoutError::Link(3, 0))
    );
    assert!(validate_ring(&ranks[..3], 4, 2, RING).is_err());
    ranks[3].node = 3;
    assert!(validate_ring(&ranks, 4, 2, RING).is_err());
    ranks[3].device = 1;
    assert_eq!(validate_ring(&ranks, 4, 2, RING).unwrap().devices[&3], 3);
    ranks[3].id = 2;
    assert!(validate_ring(&ranks, 4, 2, RING).is_err());
}

#[test]
fn malformed_dimensions_and_overflow_fail_closed() {
    let mut item = rank(0);
    assert!(validate_ring(&[], 0, 1, &[]).is_err());
    assert!(validate_ring(&[item], 1, 0, &[]).is_err());
    item.device = 64;
    assert!(validate_ring(&[item], 1, 1, &[]).is_err());
    item.device = 0;
    item.state_bytes_per_slot = u64::MAX;
    assert_eq!(
        validate_ring(&[item], 1, 2, &[]),
        Err(LayoutError::Overflow(0))
    );
    assert_eq!(
        validate_ring(&[item], 1, 1, &[]),
        Err(LayoutError::Overflow(0))
    );
}
