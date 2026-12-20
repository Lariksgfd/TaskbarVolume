pub const WHEEL_DELTA: i32 = 120;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VolumeChange {
    pub percent: u8,
    pub scalar: f32,
    pub unmute: bool,
    pub changed: bool,
}

#[derive(Debug, Default)]
pub struct WheelAccumulator {
    remainder: i32,
    last_target: String,
}

impl WheelAccumulator {
    pub fn new() -> Self {
        Self::default()
    }

    /// Накапливает `delta` от колеса мыши и возвращает число целых щелчков (`WHEEL_DELTA = 120`).
    /// Сбрасывает остаток при смене кнопки или направлении прокрутки.
    pub fn push(&mut self, delta: i32, target_key: &str) -> i32 {
        if delta == 0 {
            return 0;
        }
        if self.last_target != target_key {
            self.remainder = 0;
            self.last_target.clear();
            self.last_target.push_str(target_key);
        } else if self.remainder != 0 && self.remainder.signum() != delta.signum() {
            self.remainder = 0;
        }

        self.remainder += delta;
        let steps = self.remainder / WHEEL_DELTA;
        self.remainder %= WHEEL_DELTA;
        steps
    }

    pub fn reset(&mut self) {
        self.remainder = 0;
        self.last_target.clear();
    }
}

/// Рассчитывает новую громкость и флаг снятия mute.
/// Если громкость растёт с 0% и сессия была в `mute`, возвращает `unmute = true`.
pub fn adjust_volume(
    current_scalar: f32,
    was_muted: bool,
    steps: i32,
    step_percent: u8,
) -> VolumeChange {
    let clamped_scalar = current_scalar.clamp(0.0, 1.0);
    let current_percent = (clamped_scalar * 100.0).round() as i32;
    let step = i32::from(step_percent.clamp(1, 20));
    let new_percent = (current_percent + steps * step).clamp(0, 100) as u8;
    let unmute = was_muted && current_percent == 0 && new_percent > 0;
    let scalar = f32::from(new_percent) / 100.0;
    let changed = new_percent != current_percent as u8 || unmute;

    VolumeChange {
        percent: new_percent,
        scalar,
        unmute,
        changed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_steps_up_and_down_with_clamping() {
        let up = adjust_volume(0.50, false, 1, 2);
        assert_eq!(up.percent, 52);
        assert!((up.scalar - 0.52).abs() < 1e-6);
        assert!(!up.unmute);
        assert!(up.changed);

        let down = adjust_volume(0.01, false, -1, 2);
        assert_eq!(down.percent, 0);
        assert_eq!(down.scalar, 0.0);
        assert!(!down.unmute);
        assert!(down.changed);

        let top = adjust_volume(0.99, false, 1, 5);
        assert_eq!(top.percent, 100);
        assert_eq!(top.scalar, 1.0);
        assert!(top.changed);

        let already_max = adjust_volume(1.0, false, 1, 2);
        assert_eq!(already_max.percent, 100);
        assert!(!already_max.changed);
    }

    #[test]
    fn unmutes_only_when_growing_from_zero() {
        let from_zero_up = adjust_volume(0.0, true, 1, 2);
        assert_eq!(from_zero_up.percent, 2);
        assert!(from_zero_up.unmute);
        assert!(from_zero_up.changed);

        let from_zero_down = adjust_volume(0.0, true, -1, 2);
        assert_eq!(from_zero_down.percent, 0);
        assert!(!from_zero_down.unmute);
        assert!(!from_zero_down.changed);

        let from_nonzero_up = adjust_volume(0.40, true, 1, 2);
        assert_eq!(from_nonzero_up.percent, 42);
        assert!(!from_nonzero_up.unmute);
        assert!(from_nonzero_up.changed);
    }

    #[test]
    fn wheel_accumulator_handles_standard_highres_and_reversals() {
        let mut acc = WheelAccumulator::new();
        assert_eq!(acc.push(120, "app1"), 1);
        assert_eq!(acc.push(-240, "app1"), -2);

        // Высокое разрешение (по 40 за событие)
        assert_eq!(acc.push(40, "app1"), 0);
        assert_eq!(acc.push(40, "app1"), 0);
        assert_eq!(acc.push(40, "app1"), 1);

        // Смена направления сбрасывает остаток
        assert_eq!(acc.push(60, "app1"), 0);
        assert_eq!(acc.push(-60, "app1"), 0);
        assert_eq!(acc.push(-60, "app1"), -1);

        // Смена цели сбрасывает остаток
        assert_eq!(acc.push(60, "app1"), 0);
        assert_eq!(acc.push(60, "app2"), 0);
        assert_eq!(acc.push(60, "app2"), 1);

        acc.reset();
        assert_eq!(acc.push(120, "app2"), 1);
    }
}
