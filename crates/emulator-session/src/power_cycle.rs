//! Session-owned cold reconstruction after loss of the modeled supply.
use crate::{Session, durable};
use fujimod_emulator_devices::supply::Supply;

/// Rebuild the same checked board with fresh processors and devices. The
/// supplied state belongs to the external power controller and the epoch
/// counters belong to the host timeline, not to the fresh processors.
pub trait ColdBoot<Retained = [u8; 16]> {
    fn build(
        &mut self,
        tick: u64,
        instructions: Vec<u64>,
        retained: Retained,
    ) -> Result<Session, String>;
}

type BuildEpoch = dyn FnMut(u64, Vec<u64>, &[u8]) -> Result<Session, String>;

pub struct PowerCycle {
    supply: String,
    media: durable::Spec,
    logic_inputs: Vec<String>,
    build_epoch: Box<BuildEpoch>,
    retained: Option<durable::Media>,
    ram: Vec<(u64, usize)>,
    switch: Option<(String, String)>,
}
impl PowerCycle {
    pub fn new<Retained>(
        supply: String,
        media: durable::Spec,
        mut builder: Box<dyn ColdBoot<Retained>>,
    ) -> Self
    where
        Retained: for<'a> TryFrom<&'a [u8]> + 'static,
    {
        let build_epoch = move |tick, counts, bytes: &[u8]| {
            let retained = Retained::try_from(bytes)
                .map_err(|_| "power supply state does not match the cold constructor")?;
            builder.build(tick, counts, retained)
        };
        Self {
            supply,
            media,
            logic_inputs: Vec::new(),
            build_epoch: Box::new(build_epoch),
            retained: None,
            ram: Vec::new(),
            switch: None,
        }
    }
    /// Retain declared physical RAM ranges across reconstructed epochs.
    pub fn with_retained_ram(mut self, ranges: Vec<(u64, usize)>) -> Self {
        self.ram = ranges;
        self
    }
    /// Preserve the declared external input levels across loss of power.
    pub fn with_logic_inputs(mut self, inputs: Vec<String>) -> Self {
        self.logic_inputs = inputs;
        self
    }
    /// Name the panel control and the position that closes the power switch.
    pub fn with_switch(mut self, control: String, on: String) -> Self {
        self.switch = Some((control, on));
        self
    }
    pub(crate) fn handles_switch(&self, id: &str) -> bool {
        self.switch
            .as_ref()
            .is_some_and(|(control, _)| control == id)
    }
    pub(crate) fn clear_retained(&mut self) {
        self.retained = None;
    }
}
impl Session {
    pub(crate) fn forward_power_switch(&self, id: &str, position: &str) -> Result<bool, String> {
        if let Some(cycle) = &self.power_cycle
            && let Some((control, on)) = &cycle.switch
            && control == id
        {
            let power = self.resources.power_supply(&cycle.supply)?;
            let mut power = power.lock().map_err(|_| "power supply poisoned")?;
            power.switch(self.board.now(), position == on)?;
            return Ok(self.board.is_powered_off() && power.supply() == Supply::Wake);
        }
        Ok(false)
    }

    /// Install the board-specific cold constructor before the first instruction.
    pub fn configure_power_cycle(&mut self, cycle: PowerCycle) -> Result<(), String> {
        if self.power_cycle.is_some() || !self.board.epoch_is_unexecuted() {
            return Err("power cycle must be configured before execution".into());
        }
        for name in &cycle.logic_inputs {
            self.resources.logic_level(name)?;
            self.resources.wire_users(name)?;
        }
        let power = self.resources.power_supply(&cycle.supply)?;
        if power
            .lock()
            .map_err(|_| "power supply poisoned")?
            .retained()
            .is_none()
        {
            return Err("power supply has no retained state".into());
        }
        self.power_cycle = Some(cycle);
        Ok(())
    }

    /// Advance the powered-off interval, returning true when a new epoch was
    /// installed. A time limit may stop the interval before the wake deadline.
    pub(crate) fn advance_power_cycle(&mut self, until: Option<u64>) -> Result<bool, String> {
        let mut cycle = self
            .power_cycle
            .take()
            .ok_or("supply off has no cold boot constructor")?;
        let result = (|| {
            if cycle.retained.is_none() {
                cycle.retained = Some(durable::Media::capture(self, &cycle.media)?);
            }
            let power = self.resources.power_supply(&cycle.supply)?;
            let (supply, due) = {
                let state = power.lock().map_err(|_| "power supply poisoned")?;
                (state.supply(), state.next_deadline())
            };
            if supply != Supply::Off && supply != Supply::Wake {
                return Err("board and power supply state disagree".into());
            }
            let scheduled = cycle.switch.as_ref().and_then(|(control, on)| {
                self.contact_driver
                    .as_ref()?
                    .scheduled_power_on(control, on)
                    .map(|at| at.max(self.board.now()))
            });
            let Some(target) = [
                (supply == Supply::Wake).then(|| self.board.now()),
                due,
                until,
                scheduled,
            ]
            .into_iter()
            .flatten()
            .min() else {
                return Ok(false);
            };
            if target < self.board.now() {
                return Err("wake boundary moved backward".into());
            }
            self.board.advance_unpowered(target)?;
            let retained = {
                let mut state = power.lock().map_err(|_| "power supply poisoned")?;
                state.advance(target)?;
                if scheduled == Some(target)
                    && let Some((control, on)) = &cycle.switch
                {
                    let panel = self
                        .controls
                        .as_ref()
                        .ok_or("power switch panel is absent")?;
                    let next_panel = panel.transition(control, on)?;
                    state.switch(target, true)?;
                    self.controls = Some(next_panel);
                    if let Some(driver) = &mut self.contact_driver {
                        driver.complete_power_on(control, on);
                    }
                }
                if state.supply() != Supply::Wake {
                    return Ok(false);
                }
                state
                    .retained()
                    .ok_or("power supply state is unavailable")?
                    .to_vec()
            };
            let counts = self.board.instruction_counts();
            let inputs = cycle
                .logic_inputs
                .iter()
                .map(|name| Ok((name.clone(), self.resources.logic_level(name)?.high())))
                .collect::<Result<Vec<_>, String>>()?;
            let mut next = (cycle.build_epoch)(target, counts.clone(), &retained)?;
            if next.power_cycle.is_some()
                || next.board.now() != target
                || next.board.instruction_counts() != counts
                || !next.board.epoch_is_unexecuted()
            {
                return Err(
                    "cold constructor did not preserve the timeline and fresh processor state"
                        .into(),
                );
            }
            let next_power = next.resources.power_supply(&cycle.supply)?;
            {
                let next_power = next_power.lock().map_err(|_| "power supply poisoned")?;
                if next_power.supply() != Supply::On
                    || next_power.retained() != Some(retained.as_slice())
                {
                    return Err("cold constructor did not retain power-controller state".into());
                }
            }
            // Copy once from the old board to the freshly reconstructed board.
            // The bounded buffer avoids a second full-RAM allocation.
            if !cycle.ram.is_empty() {
                for &(base, size) in &cycle.ram {
                    self.board.validate_backing(base, size)?;
                    next.board.validate_backing(base, size)?;
                }
                let mut buffer = vec![0; 1024 * 1024];
                for &(base, size) in &cycle.ram {
                    let mut offset = 0;
                    while offset < size {
                        let count = buffer.len().min(size - offset);
                        let address = base
                            .checked_add(offset as u64)
                            .ok_or("retained RAM range overflows")?;
                        self.board.inspect_backing(address, &mut buffer[..count])?;
                        next.board.restore_backing(address, &buffer[..count])?;
                        offset += count;
                    }
                }
            }
            cycle
                .retained
                .as_ref()
                .unwrap()
                .apply(&mut next, &cycle.media)?;
            for (name, high) in inputs {
                next.logic_input(&name, high)?;
            }
            if let Some(panel) = &self.controls {
                let mut positions = self.initial_positions.clone();
                if let Some(driver) = &self.contact_driver {
                    positions.extend(driver.persistent_positions(self));
                }
                if let Some((control, _)) = &cycle.switch
                    && let Some(position) = panel.positions().get(control)
                {
                    positions.insert(control.clone(), position.clone());
                }
                next.set_initial_control_positions(positions)?;
                if next.controls.is_none() {
                    next.configure_controls(panel.spec().clone())?;
                }
                if let Some(driver) = &self.contact_driver {
                    driver.reinstall(&mut next)?;
                }
            }
            cycle.retained = None;
            *self = next;
            Ok(true)
        })();
        self.power_cycle = Some(cycle);
        result
    }
}
