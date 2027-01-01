// Which NVIDIA driver family does a card need?
//
// lspci names the chip ("GP106", "AD104M", ...) and the letters in that name
// give the card's generation, which is what NVIDIA drops support by. That is
// far less fragile than a hand-kept list of device IDs. The rule was checked
// against the supported-card lists NVIDIA ships with 470, 580 and 595.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Branch {
    Current,
    Legacy580,
    Legacy470,
    Legacy390,
    /// Older than Fermi: RPM Fusion no longer packages a driver.
    TooOld,
    /// Not recognised. Never offer to install anything.
    Unknown,
}

impl Branch {
    /// Package name suffix, e.g. "-580xx".
    pub fn suffix(self) -> &'static str {
        match self {
            Branch::Legacy580 => "-580xx",
            Branch::Legacy470 => "-470xx",
            Branch::Legacy390 => "-390xx",
            _ => "",
        }
    }

    pub fn installable(self) -> bool {
        !matches!(self, Branch::TooOld | Branch::Unknown)
    }

    pub fn akmod(self) -> String {
        format!("akmod-nvidia{}", self.suffix())
    }

    pub fn label(self) -> &'static str {
        match self {
            Branch::Current => "current",
            Branch::Legacy580 => "580xx",
            Branch::Legacy470 => "470xx",
            Branch::Legacy390 => "390xx",
            Branch::TooOld => "None available",
            Branch::Unknown => "Unknown",
        }
    }

    pub fn cards(self) -> &'static str {
        match self {
            Branch::Current => "GTX 16 series, RTX 20 series and newer",
            Branch::Legacy580 => "GTX 750, GTX 900 and GTX 10 series",
            Branch::Legacy470 => "most GTX 600 and 700 series",
            Branch::Legacy390 => "GTX 400 and 500 series",
            Branch::TooOld => "GeForce 300 series and older",
            Branch::Unknown => "card not recognised",
        }
    }

    /// 390xx and 470xx only work with X11, not with Wayland.
    pub fn x11_only(self) -> bool {
        matches!(self, Branch::Legacy470 | Branch::Legacy390)
    }

    pub fn packages(self) -> String {
        let s = self.suffix();
        let mut p = format!(
            "akmod-nvidia{s} xorg-x11-drv-nvidia{s} xorg-x11-drv-nvidia{s}-cuda nvidia-settings{s}"
        );
        if self != Branch::Legacy390 {
            p.push_str(&format!(" xorg-x11-drv-nvidia{s}-power"));
        }
        p
    }

    /// Does this module version (e.g. "580.196.07") belong to this family?
    /// Shell `case` pattern used by the install script.
    pub fn version_pattern(self) -> &'static str {
        match self {
            Branch::Legacy580 => "580.*",
            Branch::Legacy470 => "470.*",
            Branch::Legacy390 => "390.*",
            _ => "[0-9]*",
        }
    }
}

/// `chip` is the first word after the vendor in lspci's name ("GP106"),
/// `device_id` the four hex digits after "10de:".
pub fn nvidia_branch(chip: &str, device_id: &str) -> Branch {
    let c = chip.to_uppercase();
    let numbered = |prefix: &str| {
        c.strip_prefix(prefix)
            .is_some_and(|r| r.starts_with(|ch: char| ch.is_ascii_digit()))
    };

    if numbered("GF") {
        return Branch::Legacy390;
    }
    if numbered("GK") {
        return Branch::Legacy470;
    }
    if ["GM", "GP", "GV"].iter().any(|p| numbered(p)) {
        return Branch::Legacy580;
    }
    if ["GT", "G", "NV", "C", "MCP"].iter().any(|p| numbered(p)) {
        return Branch::TooOld;
    }
    // Turing's IDs start at 1E00 and everything since is higher, so a card too
    // new for this machine's lspci database still gets the right answer.
    match u32::from_str_radix(device_id, 16) {
        Ok(id) if id >= 0x1E00 => Branch::Current,
        _ => Branch::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_cards() {
        for (card, chip, id, want) in [
            ("GTX 480", "GF100", "06C0", Branch::Legacy390),
            ("GTX 580", "GF110", "1080", Branch::Legacy390),
            ("GTX 680", "GK104", "1180", Branch::Legacy470),
            ("GTX 780", "GK110", "1004", Branch::Legacy470),
            ("GTX 880M", "GK104M", "1198", Branch::Legacy470),
            ("GTX 750 Ti", "GM107", "1380", Branch::Legacy580),
            ("GTX 970", "GM204", "13C2", Branch::Legacy580),
            ("GTX 1060", "GP106", "1C03", Branch::Legacy580),
            ("GTX 1080", "GP104", "1B80", Branch::Legacy580),
            ("Tesla P4", "GP104GL", "1BB3", Branch::Legacy580),
            ("Tesla V100", "GV100GL", "1DB4", Branch::Legacy580),
            ("Tesla T4", "TU104GL", "1EB8", Branch::Current),
            ("GTX 1660 SUPER", "TU116", "21C4", Branch::Current),
            ("RTX 2080 SUPER", "TU104", "1E81", Branch::Current),
            ("RTX 3050 Ti Mobile", "GA107M", "25A0", Branch::Current),
            ("RTX 4090", "AD102", "2684", Branch::Current),
            ("RTX 4090 Laptop", "GN21-X11", "2717", Branch::Current),
            ("RTX 5080", "GB203", "2C02", Branch::Current),
            ("GeForce 210", "GT218", "0A65", Branch::TooOld),
            ("8800 GT", "G92", "0611", Branch::TooOld),
        ] {
            assert_eq!(nvidia_branch(chip, id), want, "{card}");
        }
    }

    #[test]
    fn unnamed_cards() {
        // lspci prints just "Device" when its database is too old.
        assert_eq!(nvidia_branch("Device", "3FFF"), Branch::Current);
        assert_eq!(nvidia_branch("Device", "1111"), Branch::Unknown);
        assert!(!Branch::Unknown.installable());
        assert!(!Branch::TooOld.installable());
    }

    #[test]
    fn package_names() {
        // Names taken from RPM Fusion's Fedora 45 repository.
        assert_eq!(
            Branch::Legacy580.packages(),
            "akmod-nvidia-580xx xorg-x11-drv-nvidia-580xx xorg-x11-drv-nvidia-580xx-cuda \
             nvidia-settings-580xx xorg-x11-drv-nvidia-580xx-power"
        );
        assert!(!Branch::Legacy390.packages().contains("-power"));
        assert!(Branch::Current.packages().starts_with("akmod-nvidia "));
    }
}
