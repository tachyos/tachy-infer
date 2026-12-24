//! Static check for a backend's declared, ordered ring layout.
//! This uses an empty partition per rank and one collective. It establishes
//! neither backend support nor runtime readiness. Existing verified plan and
//! output checks still apply. No fields are added to the inference wire format.

use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug)]
pub struct Rank {
    pub id: u16,
    pub node: u16,
    /// Index within this node's 64-bit device mask.
    pub device: u8,
    pub capacity_bytes: u64,
    pub weights_bytes: u64,
    pub state_bytes_per_slot: u64,
    /// Whole-rank peaks, including concurrent uses at the proposed slot count.
    pub workspace_bytes: u64,
    pub communication_bytes: u64,
    pub staging_bytes: u64,
    pub margin_bytes: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum LayoutError {
    Shape,
    Device(u16),
    Link(u16, u16),
    Overflow(u16),
    Capacity(u16),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Layout {
    /// Indexed by rank. Spare memory on another rank cannot be used here.
    pub peak_bytes: Vec<u64>,
    /// One entry per required node. Each bit represents one exclusive device.
    pub devices: BTreeMap<u16, u64>,
}

/// `width` is the plan's required world size, independent of observed ranks.
/// Links are directed, available rank-to-rank paths in this layout.
pub fn validate_ring(
    ranks: &[Rank],
    width: u16,
    slots: u32,
    links: &[(u16, u16)],
) -> Result<Layout, LayoutError> {
    if width == 0 || slots == 0 || ranks.len() != usize::from(width) {
        return Err(LayoutError::Shape);
    }
    let mut connected = vec![false; ranks.len()];
    for &(src, dst) in links {
        if src >= width || dst >= width {
            return Err(LayoutError::Shape);
        }
        if dst == (src + 1) % width {
            connected[usize::from(src)] = true;
        }
    }
    let mut devices = BTreeMap::new();
    let mut peak_bytes = Vec::with_capacity(ranks.len());
    for (id, rank) in (0..width).zip(ranks) {
        if rank.id != id || rank.node == 0 || rank.capacity_bytes == 0 {
            return Err(LayoutError::Shape);
        }
        let bit = 1_u64
            .checked_shl(rank.device.into())
            .ok_or(LayoutError::Device(id))?;
        let mask = devices.entry(rank.node).or_insert(0);
        if *mask & bit != 0 {
            return Err(LayoutError::Device(id));
        }
        *mask |= bit;
        if width > 1 && !connected[usize::from(id)] {
            return Err(LayoutError::Link(id, (id + 1) % width));
        }
        let state = rank
            .state_bytes_per_slot
            .checked_mul(slots.into())
            .ok_or(LayoutError::Overflow(id))?;
        let peak = [
            rank.weights_bytes,
            rank.workspace_bytes,
            rank.communication_bytes,
            rank.staging_bytes,
            rank.margin_bytes,
        ]
        .into_iter()
        .try_fold(state, u64::checked_add)
        .ok_or(LayoutError::Overflow(id))?;
        if peak > rank.capacity_bytes {
            return Err(LayoutError::Capacity(id));
        }
        peak_bytes.push(peak);
    }
    Ok(Layout {
        peak_bytes,
        devices,
    })
}
