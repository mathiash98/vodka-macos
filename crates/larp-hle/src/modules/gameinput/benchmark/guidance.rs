//! Closed-loop steering for an opt-in driving replay. Inspired by PengVIn's
//! rush-hour route. Keep the recorded pedals, camera and timing. Never move
//! entities, remove traffic, or change the saved route to fit the result.
use super::PadState;

type Point = [f32; 2];

#[derive(Default)]
pub(super) struct Driver {
    points: Vec<(u64, Point)>,
    previous: Option<(u64, Point)>,
    next: u64,
    steer: Option<f32>,
    pub(super) updates: u32,
}

impl Driver {
    pub(super) fn read(text: &str, duration: u64) -> Option<Self> {
        let mut driver = Self::default();
        for line in text.lines() {
            let mut fields = line.split_ascii_whitespace();
            let us: u64 = fields.next()?.parse().ok()?;
            let x: f32 = fields.next()?.parse().ok()?;
            let y: f32 = fields.next()?.parse().ok()?;
            if !x.is_finite()
                || !y.is_finite()
                || fields.next().is_some()
                || us >= duration
                || driver.points.len() >= 1500
                || driver
                    .points
                    .last()
                    .is_some_and(|&(t, _)| us <= t || us - t > 1_500_000)
            {
                return None;
            }
            driver.points.push((us, [x, y]));
        }
        (driver.points.len() >= 3).then_some(driver)
    }

    fn point(&self, us: u64) -> Option<Point> {
        let i = self.points.partition_point(|&(t, _)| t <= us);
        let &(a, p) = self.points.get(i.checked_sub(1)?)?;
        let &(b, q) = self.points.get(i)?;
        let alpha = (us - a) as f32 / (b - a) as f32;
        Some(std::array::from_fn(|axis| {
            p[axis] + alpha * (q[axis] - p[axis])
        }))
    }

    pub(super) fn adjust(
        &mut self,
        us: u64,
        pad: &mut PadState,
        sample: impl FnOnce() -> Option<Point>,
    ) {
        if us >= self.next {
            // Keep reads independent of the host controller polling rate.
            self.next = us + 120_000;
            let current = sample().map(|p| (us, p));
            self.steer = self
                .previous
                .zip(current)
                .and_then(|(a, b)| self.correction(a, b));
            self.previous = current;
            self.updates += u32::from(self.steer.is_some());
        }
        if pad.left_trigger == 0.0
            && let Some(x) = self.steer
        {
            pad.left_x = x;
        }
    }

    fn correction(&self, (prev, p): (u64, Point), (now, q): (u64, Point)) -> Option<f32> {
        let elapsed = now.checked_sub(prev)?;
        if !(100_000..=350_000).contains(&elapsed) {
            return None;
        }
        let here = self.point(now)?;
        let goal = self.point(now + 1_000_000)?;
        let [vx, vy] = [q[0] - p[0], q[1] - p[1]];
        let [dx, dy] = [goal[0] - q[0], goal[1] - q[1]];
        let speed = vx.hypot(vy) * 1_000_000.0 / elapsed as f32;
        // Launch, reversing, impact, loss of telemetry or a missed turn
        // must not cause a steering command based on an unreliable heading.
        if !(4.0..=90.0).contains(&speed)
            || (here[0] - q[0]).hypot(here[1] - q[1]) > 12.0
            || (goal[0] - here[0]).hypot(goal[1] - here[1]) < 5.0
            || dx.hypot(dy) < 3.0
        {
            return None;
        }
        // Positive stick is right. Aim down the route from the actual van
        // position, so a parallel but displaced heading also converges.
        let error = (vy * dx - vx * dy).atan2(vx * dx + vy * dy);
        if !error.is_finite() || error.abs() > 0.75 {
            return None;
        }
        Some(if error.abs() < 0.026 {
            0.0
        } else {
            error.signum() * (0.19 + 1.8 * error.abs()).min(0.8)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn road() -> Driver {
        Driver::read("0 0 0\n1000000 0 10\n2000000 0 20\n3000000 0 30", 4_000_000).unwrap()
    }

    #[test]
    fn turns_toward_the_route_and_preserves_all_other_input() {
        for x in [-2.0, 0.0, 2.0] {
            let mut driver = road();
            let original = PadState {
                buttons: 8,
                left_x: 1.,
                right_trigger: 1.,
                right_y: 0.5,
                ..Default::default()
            };
            let mut pad = original;
            driver.adjust(500_000, &mut pad, || Some([x, 5.]));
            assert_eq!(pad, original);
            driver.adjust(650_000, &mut pad, || Some([x, 6.5]));
            if x == 0.0 {
                assert_eq!(pad.left_x, 0.0);
            } else {
                assert!(pad.left_x * x < 0.0);
            }
            assert_eq!(PadState { left_x: 1., ..pad }, original);
            driver.adjust(660_000, &mut pad, || panic!("unexpected extra sample"));
            driver.adjust(820_000, &mut pad, || None);
            let mut fresh = original;
            driver.adjust(830_000, &mut fresh, || unreachable!());
            assert_eq!(fresh, original);
        }
    }

    #[test]
    fn rejects_invalid_points_and_does_not_chase_a_stopped_or_reversed_vehicle() {
        for invalid in [
            "0 0 0\n0 0 1\n1 0 2",
            "0 NaN 0\n1 0 1\n2 0 2",
            "0 0 0\n1 0 1\n2000000 0 2",
        ] {
            assert!(Driver::read(invalid, 4_000_000).is_none());
        }
        for y in [5.0, 3.5] {
            assert!(
                road()
                    .correction((500_000, [0., 5.]), (650_000, [0., y]))
                    .is_none()
            );
        }
    }
}
