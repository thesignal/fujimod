//! The external controller that supplies power to a board.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Supply {
    On,
    Off,
    Wake,
}

pub trait PowerSupply: Send {
    fn supply(&self) -> Supply;
    fn next_deadline(&self) -> Option<u64>;
    fn advance(&mut self, at: u64) -> Result<(), String>;
    /// The controller's persistent state, when its retained registers are wired.
    fn retained(&self) -> Option<&[u8]>;
    fn switch(&mut self, _at: u64, _on: bool) -> Result<(), String> {
        Err("power switch is not connected to the supply".into())
    }
}

/// A supply with a guest-controlled hold and a switch wake input.
/// The device that reads the hold calls `drop_supply` at its deadline.
pub struct SwitchSupply(Supply);

impl Default for SwitchSupply {
    fn default() -> Self {
        Self(Supply::On)
    }
}

impl SwitchSupply {
    pub fn drop_supply(&mut self) {
        self.0 = Supply::Off;
    }
}

impl PowerSupply for SwitchSupply {
    fn supply(&self) -> Supply {
        self.0
    }

    fn next_deadline(&self) -> Option<u64> {
        None
    }

    fn advance(&mut self, _at: u64) -> Result<(), String> {
        Ok(())
    }

    fn retained(&self) -> Option<&[u8]> {
        Some(&[])
    }

    fn switch(&mut self, _at: u64, on: bool) -> Result<(), String> {
        if on && self.0 == Supply::Off {
            self.0 = Supply::Wake;
        }
        Ok(())
    }
}
