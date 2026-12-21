//! WindShell hardware controls. Call from a Windows Runtime MTA worker.
//! Probing never launches a utility or changes device state.
mod mechrevo;

use windows::Devices::{Enumeration::DeviceInformation, Lights::LampArray};
use windows_sys::{core::w, Win32::System::Registry::*};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    Office,
    Balanced,
    Turbo,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Lighting,
    Modes,
    Profile(Profile),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Adapter {
    MechrevoControlCenter3,
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capabilities {
    pub dynamic_lighting: bool,
    pub keyboard: bool,
    pub cooling: bool,
    pub profiles: &'static [Profile],
}

impl Capabilities {
    fn supports(self, command: Command) -> bool {
        match command {
            Command::Lighting => self.keyboard,
            Command::Modes => self.cooling,
            Command::Profile(p) => self.profiles.contains(&p),
        }
    }
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Engine {
    adapter: Option<Adapter>,
    capabilities: Capabilities,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    Unsupported,
    UtilityUnavailable,
}

fn manufacturer() -> Option<String> {
    let mut buffer = [0u16; 256];
    let mut size = std::mem::size_of_val(&buffer) as u32;
    let code = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("HARDWARE\\DESCRIPTION\\System\\BIOS"),
            w!("SystemManufacturer"),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if code != 0 {
        return None;
    }
    let end = buffer.iter().position(|v| *v == 0)?;
    String::from_utf16(&buffer[..end]).ok()
}

fn dynamic_lighting() -> windows::core::Result<bool> {
    let selector = LampArray::GetDeviceSelector()?;
    Ok(DeviceInformation::FindAllAsyncAqsFilter(&selector)?
        .join()?
        .Size()?
        > 0)
}

fn current_adapter() -> Option<Adapter> {
    let vendor = manufacturer()?;
    mechrevo::available(&vendor).then_some(Adapter::MechrevoControlCenter3)
}
impl Engine {
    pub fn detect() -> Self {
        Self::new(current_adapter(), dynamic_lighting().unwrap_or(false))
    }
    fn new(adapter: Option<Adapter>, dynamic_lighting: bool) -> Self {
        let mut capabilities = match adapter {
            Some(Adapter::MechrevoControlCenter3) => mechrevo::CAPABILITIES,
            None => Capabilities::default(),
        };
        capabilities.dynamic_lighting = dynamic_lighting;
        Self {
            adapter,
            capabilities,
        }
    }
    pub fn adapter(self) -> Option<Adapter> {
        self.adapter
    }
    pub fn capabilities(self) -> Capabilities {
        self.capabilities
    }

    /// Revalidate the selected adapter before dispatch. Success means the
    /// utility accepted navigation, not that firmware confirmed a new mode.
    pub fn execute(self, command: Command) -> Result<(), Failure> {
        self.dispatch(command, current_adapter, |adapter, cmd| match adapter {
            Adapter::MechrevoControlCenter3 => mechrevo::open(cmd),
        })
    }
    fn dispatch(
        self,
        command: Command,
        probe: impl FnOnce() -> Option<Adapter>,
        send: impl FnOnce(Adapter, Command) -> bool,
    ) -> Result<(), Failure> {
        let adapter = self.adapter.ok_or(Failure::Unsupported)?;
        if !self.capabilities.supports(command) || probe() != Some(adapter) {
            return Err(Failure::Unsupported);
        }
        send(adapter, command)
            .then_some(())
            .ok_or(Failure::UtilityUnavailable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const CC: Option<Adapter> = Some(Adapter::MechrevoControlCenter3);
    #[test]
    fn manufacturer_and_package_must_match() {
        assert!(mechrevo::matches(" MechRevo ", || true));
        assert!(!mechrevo::matches("MECHREVO", || false));
        for vendor in ["", "ASUS", "MECHREVO-like"] {
            assert!(!mechrevo::matches(vendor, || panic!(
                "unrelated package probe"
            )));
        }
    }
    #[test]
    fn windows_lighting_is_independent() {
        let engine = Engine::new(None, true);
        assert!(engine.capabilities().dynamic_lighting);
        assert_eq!(engine.execute(Command::Lighting), Err(Failure::Unsupported));
        assert!(engine.capabilities().profiles.is_empty());
    }
    #[test]
    fn missing_adapter_never_dispatches() {
        let engine = Engine::new(CC, false);
        assert_eq!(
            engine.dispatch(Command::Modes, || None, |_, _| panic!()),
            Err(Failure::Unsupported)
        );
        assert_eq!(
            engine.dispatch(Command::Lighting, || CC, |_, _| false),
            Err(Failure::UtilityUnavailable)
        );
    }
    #[test]
    fn only_advertised_profiles_are_routed() {
        let mut engine = Engine::new(CC, false);
        for &profile in engine.capabilities().profiles {
            let cmd = Command::Profile(profile);
            assert_eq!(
                engine.dispatch(cmd, || CC, |a, c| Some(a) == CC && c == cmd),
                Ok(())
            );
        }
        engine.capabilities.profiles = &[];
        assert_eq!(
            engine.dispatch(Command::Profile(Profile::Turbo), || CC, |_, _| panic!()),
            Err(Failure::Unsupported)
        );
    }
}
