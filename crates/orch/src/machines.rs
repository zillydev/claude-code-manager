pub use ccm_core::transport::ssh_config::hosts;
use ccm_core::{
    persist::{ConfigDir, ConfigStore},
    transport::ssh::valid_target,
};
pub use ccm_domain::MachineConfig;
use std::{io, path::Path};

fn store(dir: &Path) -> ConfigStore {
    ConfigStore::new(ConfigDir::new(dir).config_json())
}

pub fn list(dir: &Path) -> io::Result<Vec<MachineConfig>> {
    store(dir).machines()
}

fn matches(m: &MachineConfig, key: &str) -> bool {
    m.label.eq_ignore_ascii_case(key) || m.ssh_target.eq_ignore_ascii_case(key)
}

pub fn add(dir: &Path, machine: MachineConfig) -> io::Result<()> {
    if !valid_target(&machine.ssh_target)
        || machine.label.trim().is_empty()
        || machine.label.contains(char::is_control)
        || machine.label.eq_ignore_ascii_case("This Mac")
    {
        return Err(io::Error::other("invalid SSH target or machine label"));
    }
    if machine
        .ccm_path
        .as_deref()
        .is_some_and(|p| p.is_empty() || p.contains(char::is_control))
    {
        return Err(io::Error::other("invalid ccm path"));
    }
    store(dir).update_machines(|machines| {
        if machines
            .iter()
            .any(|m| matches(m, &machine.label) || matches(m, &machine.ssh_target))
        {
            return Err(io::Error::other(
                "machine label or target already configured",
            ));
        }
        machines.push(machine);
        Ok(())
    })
}

pub fn remove(dir: &Path, key: &str) -> io::Result<()> {
    store(dir).update_machines(|machines| {
        let mut indices = machines.iter().enumerate().filter(|(_, m)| matches(m, key));
        let (i, _) = indices
            .next()
            .ok_or_else(|| io::Error::other(format!("unknown machine {key}")))?;
        if indices.next().is_some() {
            return Err(io::Error::other("ambiguous machine label or target"));
        }
        machines.remove(i);
        Ok(())
    })
}
