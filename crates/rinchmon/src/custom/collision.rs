//! Why a saved name finds no device though one present has its key: the
//! key is shared with another device, so it tells neither apart.

use std::fmt;

use rinchmon_probe::names::DeviceKey;

/// Which of a device's keys another present device has too.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SharedKey {
    /// A disk's world wide identifier (`wwid=`).
    Wwid,
    /// A disk's serial number and model (`serial=`): identical cheap
    /// sticks can report the same.
    Serial,
    /// An interface's permanent hardware address (`mac=`).
    Address,
    /// Its place on its buses (`dev=`): `mon0` made on `wlp2s0` has
    /// `wlp2s0`'s.
    Place,
}

impl SharedKey {
    /// The kind of `key`, a partition's its disk's; `None` for a key by a
    /// PCI slot or a name, which no two devices share.
    #[must_use]
    pub fn of(key: &DeviceKey) -> Option<Self> {
        match key {
            DeviceKey::Wwid(_) => Some(Self::Wwid),
            DeviceKey::Serial { .. } => Some(Self::Serial),
            DeviceKey::Mac(_) => Some(Self::Address),
            DeviceKey::Dev(_) => Some(Self::Place),
            DeviceKey::Partition { disk, .. } => Self::of(disk),
            DeviceKey::Pci(_) | DeviceKey::Name(_) => None,
        }
    }

    /// What the key is called in a note.
    fn noun(self) -> &'static str {
        match self {
            Self::Wwid => "wwid",
            Self::Serial => "serial",
            Self::Address => "address",
            Self::Place => "place",
        }
    }
}

/// Why a saved name finds no device: a present device has its key, but
/// shares it with another, so the probe tells neither apart by it.
///
/// Made when the set is resolved, never on a sample. Shown as, for
/// example, "shares its place with mon0".
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Collision {
    /// Which key is shared.
    pub key: SharedKey,
    /// The kernel names of the present devices that have it, other than
    /// the one the name last found (`mon0`, when it last found `wlp2s0`).
    /// All of them when the name found none of them before: which one it
    /// means is then not known. Never empty.
    pub with: Box<[String]>,
}

impl fmt::Display for Collision {
    /// "shares its place with mon0", "shares its serial with sdc and sdd",
    /// "shares its address with a, b and c".
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "shares its {} with ", self.key.noun())?;
        let last = self.with.len().saturating_sub(1);
        for (at, name) in self.with.iter().enumerate() {
            match at {
                0 => {}
                _ if at == last => f.write_str(" and ")?,
                _ => f.write_str(", ")?,
            }
            f.write_str(name)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use rinchmon_probe::names::DeviceKey;

    use super::{Collision, SharedKey};

    fn with(key: SharedKey, names: &[&str]) -> String {
        let with = names.iter().map(|name| (*name).to_owned()).collect();
        Collision { key, with }.to_string()
    }

    #[test]
    fn a_collision_names_the_key_and_the_devices_that_share_it() {
        assert_eq!(
            with(SharedKey::Place, &["mon0"]),
            "shares its place with mon0"
        );
        assert_eq!(
            with(SharedKey::Serial, &["sdc", "sdd"]),
            "shares its serial with sdc and sdd"
        );
        assert_eq!(
            with(SharedKey::Address, &["a", "b", "c"]),
            "shares its address with a, b and c"
        );
    }

    #[test]
    fn a_partitions_key_is_shared_as_its_disks() {
        let disk = DeviceKey::Wwid("naa.1".to_owned());
        let part = DeviceKey::Partition {
            disk: Box::new(disk),
            number: 1,
        };
        assert_eq!(SharedKey::of(&part), Some(SharedKey::Wwid));
        assert_eq!(SharedKey::of(&DeviceKey::Name("wg0".to_owned())), None);
    }
}
