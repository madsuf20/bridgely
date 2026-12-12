//! Local-time labels in Indonesian ("14.05", "Senin", "3 Desember 2026"), via the Windows time zone.
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};

const DAYS: [&str; 7] = ["Minggu", "Senin", "Selasa", "Rabu", "Kamis", "Jumat", "Sabtu"];
const MONTHS: [&str; 12] = ["Januari", "Februari", "Maret", "April", "Mei", "Juni", "Juli", "Agustus", "September", "Oktober", "November", "Desember"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Local {
    pub year: u16,
    pub month: u16,
    pub day: u16,
    pub weekday: u16,
    pub hour: u16,
    pub minute: u16,
}

/// Unix milliseconds to local wall-clock time.
pub fn local(ms: u64) -> Local {
    // FILETIME counts 100 ns ticks since 1601-01-01
    let ticks = ms.saturating_mul(10_000) + 116_444_736_000_000_000;
    let ft = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let mut utc = SYSTEMTIME::default();
    let mut st = SYSTEMTIME::default();
    unsafe {
        let _ = FileTimeToSystemTime(&ft, &mut utc);
        if SystemTimeToTzSpecificLocalTime(None, &utc, &mut st).is_err() {
            st = utc;
        }
    }
    Local { year: st.wYear, month: st.wMonth, day: st.wDay, weekday: st.wDayOfWeek, hour: st.wHour, minute: st.wMinute }
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn same_day(a: Local, b: Local) -> bool {
    (a.year, a.month, a.day) == (b.year, b.month, b.day)
}

pub fn clock(ms: u64) -> String {
    let t = local(ms);
    format!("{:02}.{:02}", t.hour, t.minute)
}

/// List label: the time today, the weekday within a week, else the date.
pub fn when(ms: u64) -> String {
    let now = now_ms();
    let (t, n) = (local(ms), local(now));
    if same_day(t, n) {
        clock(ms)
    } else if now.saturating_sub(ms) < 6 * 86_400_000 {
        DAYS[t.weekday as usize % 7].into()
    } else if t.year == n.year {
        format!("{}/{}", t.day, t.month)
    } else {
        format!("{}/{}/{}", t.day, t.month, t.year)
    }
}

/// Separator label in a conversation.
pub fn day(ms: u64) -> String {
    let now = now_ms();
    let (t, n) = (local(ms), local(now));
    if same_day(t, n) {
        "Hari ini".into()
    } else if now.saturating_sub(ms) < 6 * 86_400_000 {
        DAYS[t.weekday as usize % 7].into()
    } else {
        format!("{} {} {}", t.day, MONTHS[(t.month as usize).clamp(1, 12) - 1], t.year)
    }
}

pub fn same_local_day(a: u64, b: u64) -> bool {
    same_day(local(a), local(b))
}

#[cfg(test)]
mod tests {
    #[test]
    fn epoch_converts() {
        // 2026-12-13 00:00 UTC is a Sunday; whatever the zone, the date stays within a day of it
        let t = super::local(1_797_120_000_000);
        assert_eq!(t.year, 2026);
        assert_eq!(t.month, 12);
        assert!((12..=13).contains(&t.day));
        assert_eq!(super::clock(super::now_ms()).len(), 5);
    }
}
