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
