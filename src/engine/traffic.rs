use std::time::Instant;

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bytes {
    pub down: u64,
    pub up: u64,
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub struct Counters {
    pub proxy: Option<Bytes>,
    pub direct: Option<Bytes>,
}

#[derive(Default, Clone, Copy)]
pub struct Traffic {
    pub total: Counters,
    pub speed: Counters,
    at: Option<Instant>,
}

impl Traffic {
    pub(super) fn update(&mut self, now: Instant, total: Counters) {
        let rate = |old: Option<Bytes>, new: Option<Bytes>| {
            let elapsed = now.checked_duration_since(self.at?)?.as_nanos();
            let per_second = |a: u64, b: u64| {
                let delta = u128::from(b.checked_sub(a)?);
                u64::try_from((delta * 1_000_000_000).checked_div(elapsed)?).ok()
            };
            Some(Bytes {
                down: per_second(old?.down, new?.down)?,
                up: per_second(old?.up, new?.up)?,
            })
        };
        self.speed = Counters {
            proxy: rate(self.total.proxy, total.proxy),
            direct: rate(self.total.direct, total.direct),
        };
        self.total = total;
        self.at = Some(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    #[test]
    fn real_interval_missing_sample_and_reset() {
        let mut traffic = Traffic::default();
        let mut now = Instant::now();
        let sample = |down, up| Counters {
            proxy: Some(Bytes { down, up }),
            direct: None,
        };
        traffic.update(now, sample(10, 12));
        assert_eq!(traffic.speed.proxy, None);
        now += Duration::from_millis(1500);
        traffic.update(now, sample(310, 42));
        assert_eq!(traffic.speed, sample(200, 20));
        now += Duration::from_secs(1);
        traffic.update(now, sample(0, 0));
        assert_eq!(traffic.speed.proxy, None);
        traffic.update(now, Counters::default());
        assert_eq!(traffic.total, Counters::default());
        traffic.update(now + Duration::from_secs(1), sample(5, 4));
        assert_eq!(traffic.speed.proxy, None);
    }
}
