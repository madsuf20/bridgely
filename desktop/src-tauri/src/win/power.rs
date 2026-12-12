//! PC battery for the phone's laptop card.
use bridgely_core::proto::DeviceStatus;
use windows::System::Power::{BatteryStatus, PowerManager, PowerSupplyStatus};

pub fn status() -> DeviceStatus {
    let battery = match PowerManager::BatteryStatus() {
        Ok(BatteryStatus::NotPresent) | Err(_) => -1,
        Ok(_) => PowerManager::RemainingChargePercent().unwrap_or(-1),
    };
    let charging = !matches!(PowerManager::PowerSupplyStatus(), Ok(PowerSupplyStatus::NotPresent) | Err(_));
    DeviceStatus { battery, charging }
}
