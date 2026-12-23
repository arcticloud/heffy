//! What a brightness request means in numbers, and which screen it is for.
//! The Windows calls are in `win::system`; nothing here touches a screen.

use heffy_client_core::protocol::Brightness;

/// Never darker than this, whatever was asked: a black screen cannot be used.
const DARKEST: i32 = 5;

/// The level to set, in percent, for a screen that is at `now` percent.
pub fn wanted(now: u8, change: Brightness) -> u8 {
    let now = i32::from(now.min(100));
    let level = match change {
        Brightness::Absolute(n) => i32::from(n).max(DARKEST),
        // A screen that is already darker than that stays as it is.
        Brightness::Relative(by) if by < 0 => (now + i32::from(by)).max(DARKEST.min(now)),
        Brightness::Relative(by) => now + i32::from(by),
    };
    level.clamp(0, 100) as u8
}

/// The same for a monitor that counts from `min` to `max` in steps of its
/// own. None when it reports no range.
pub fn wanted_step(now: u32, min: u32, max: u32, change: Brightness) -> Option<u32> {
    if max <= min {
        return None;
    }
    let span = u64::from(max - min);
    let at = u64::from(now.clamp(min, max) - min);
    let percent = ((at * 100 + span / 2) / span) as u8;
    let goal = wanted(percent, change);
    let step = min + ((u64::from(goal) * span + 50) / 100) as u32;
    // A monitor with few steps still moves one for "brighter" and "darker".
    Some(match goal.cmp(&percent) {
        std::cmp::Ordering::Greater => step.max(now + 1).min(max),
        std::cmp::Ordering::Less => step.min(now.saturating_sub(1)).max(min),
        std::cmp::Ordering::Equal => now.clamp(min, max),
    })
}

/// Whether a display device (`\\?\DISPLAY#DEL4080#5&b1&0&UID4353#{…}`, its
/// interface name) is the screen WMI calls `DISPLAY\DEL4080\5&b1&0&UID4353_0`.
pub fn same_screen(interface: &str, instance: &str) -> bool {
    let id = interface.strip_prefix(r"\\?\").unwrap_or(interface);
    let id = id.split("#{").next().unwrap_or(id).replace('#', r"\");
    let instance = match instance.rsplit_once('_') {
        Some((name, n)) if n.bytes().all(|b| b.is_ascii_digit()) => name,
        _ => instance,
    };
    !id.is_empty() && id.eq_ignore_ascii_case(instance)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_exact_level_is_taken_as_said_but_never_black() {
        assert_eq!(wanted(50, Brightness::Absolute(60)), 60);
        assert_eq!(wanted(50, Brightness::Absolute(100)), 100);
        assert_eq!(wanted(50, Brightness::Absolute(3)), 5);
        assert_eq!(wanted(50, Brightness::Absolute(0)), 5);
    }

    #[test]
    fn darker_stops_before_black_and_never_makes_a_dark_screen_brighter() {
        assert_eq!(wanted(50, Brightness::Relative(-10)), 40);
        assert_eq!(wanted(12, Brightness::Relative(-10)), 5);
        assert_eq!(wanted(5, Brightness::Relative(-10)), 5);
        assert_eq!(wanted(3, Brightness::Relative(-10)), 3);
        assert_eq!(wanted(0, Brightness::Relative(-10)), 0);
    }

    #[test]
    fn brighter_stops_at_the_top() {
        assert_eq!(wanted(50, Brightness::Relative(10)), 60);
        assert_eq!(wanted(95, Brightness::Relative(10)), 100);
        assert_eq!(wanted(255, Brightness::Relative(10)), 100);
    }

    #[test]
    fn a_monitor_with_its_own_scale_gets_its_own_steps() {
        assert_eq!(wanted_step(50, 0, 100, Brightness::Relative(10)), Some(60));
        assert_eq!(wanted_step(128, 0, 255, Brightness::Absolute(100)), Some(255));
        assert_eq!(wanted_step(30, 20, 120, Brightness::Relative(10)), Some(40));
        assert_eq!(wanted_step(0, 0, 0, Brightness::Relative(10)), None);
        assert_eq!(wanted_step(0, 100, 0, Brightness::Absolute(50)), None);
    }

    #[test]
    fn a_monitor_with_few_steps_still_moves() {
        // Four steps of 25 percent: ten percent alone would round back.
        assert_eq!(wanted_step(2, 0, 4, Brightness::Relative(10)), Some(3));
        assert_eq!(wanted_step(2, 0, 4, Brightness::Relative(-10)), Some(1));
        assert_eq!(wanted_step(4, 0, 4, Brightness::Relative(10)), Some(4));
        assert_eq!(wanted_step(0, 0, 4, Brightness::Relative(-10)), Some(0));
    }

    #[test]
    fn a_level_outside_the_reported_range_does_not_break_the_sum() {
        assert_eq!(wanted_step(500, 0, 100, Brightness::Relative(-10)), Some(90));
        assert_eq!(wanted_step(0, 10, 110, Brightness::Relative(10)), Some(20));
    }

    #[test]
    fn a_display_device_and_wmi_name_the_same_screen() {
        let interface = r"\\?\DISPLAY#DEL4080#5&b1314db&0&UID4353#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}";
        assert!(same_screen(interface, r"DISPLAY\DEL4080\5&b1314db&0&UID4353_0"));
        assert!(same_screen(interface, r"display\del4080\5&B1314DB&0&uid4353_0"));
        assert!(!same_screen(interface, r"DISPLAY\DEL4080\5&b1314db&0&UID4357_0"));
        assert!(!same_screen("", ""));
        assert!(!same_screen("", "_0"));
    }
}
