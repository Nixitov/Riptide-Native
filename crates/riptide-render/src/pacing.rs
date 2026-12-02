use std::time::Instant;

const DXGI_PRESENT_TEST: u32 = 1;

/// The host submission point of one accepted present, not a scanout timestamp.
#[derive(Debug, PartialEq, Eq)]
pub struct PresentFrame {
    /// The requested DXGI sync interval, in vertical blanks.
    pub sync_interval: u32,
    /// Starts at one and increases for each accepted non-test present.
    pub origin_token: u64,
    /// The host time immediately after `Present` returned.
    pub submitted_at: Instant,
}

#[derive(Default)]
pub(crate) struct FramePacing {
    origin_token: u64,
}

impl FramePacing {
    pub(crate) fn record(
        &mut self,
        status: i32,
        sync_interval: u32,
        flags: u32,
        submitted_at: Instant,
    ) -> Option<PresentFrame> {
        // S_OK means DXGI accepted the request. Test calls and status codes
        // such as DXGI_STATUS_OCCLUDED do not represent a submitted frame.
        if status != 0 || flags & DXGI_PRESENT_TEST != 0 {
            return None;
        }
        self.origin_token += 1;
        Some(PresentFrame {
            sync_interval,
            origin_token: self.origin_token,
            submitted_at,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn origin_tokens_count_only_accepted_presents() {
        let mut pacing = FramePacing::default();
        let start = Instant::now();
        let next = start + Duration::from_millis(33);
        assert_eq!(pacing.record(0, 1, DXGI_PRESENT_TEST, start), None);
        assert_eq!(pacing.record(0x087a_0001, 1, 0, start), None); // Occluded
        assert_eq!(pacing.record(0x887a_0001_u32 as i32, 1, 0, start), None); // Invalid call
        assert_eq!(
            pacing.record(0, 2, 0, start),
            Some(PresentFrame {
                sync_interval: 2,
                origin_token: 1,
                submitted_at: start,
            })
        );
        assert_eq!(pacing.record(0, 0, DXGI_PRESENT_TEST, start), None);
        assert_eq!(
            pacing.record(0, 0, 0, next),
            Some(PresentFrame {
                sync_interval: 0,
                origin_token: 2,
                submitted_at: next,
            })
        );
    }
}
