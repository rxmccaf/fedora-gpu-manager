// Finding the graphics cards and working out what each one needs.
// Nothing in here touches the screen, so all of it can be tested.

use crate::nvidia_branch::{nvidia_branch, Branch};
use once_cell::sync::Lazy;
use regex::Regex;
use std::collections::{BTreeMap, HashMap};
use std::process::Command;

pub fn run_cmd(cmd: &str) -> String {
    Command::new("bash")
        .args(["-c", cmd])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Vendor { Nvidia, Amd, Intel, Unknown }

impl Vendor {
    fn from_pci_id(id: &str) -> Self {
        match id.split(':').next().unwrap_or("").to_lowercase().as_str() {
            "10de" => Vendor::Nvidia,
            "1002" => Vendor::Amd,
            "8086" => Vendor::Intel,
            _ => Vendor::Unknown,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Vendor::Nvidia => "NVIDIA",
            Vendor::Amd => "AMD",
            Vendor::Intel => "Intel",
            Vendor::Unknown => "Unknown",
        }
    }
}

#[derive(Debug, Clone)]
pub struct GpuInfo {
    pub slot: String,
    /// Friendly name, e.g. "GeForce RTX 5080".
    pub name: String,
    /// Chip name, e.g. "GB203".
    pub chip: String,
    pub pci_id: String,
    pub vendor: Vendor,
    pub integrated: bool,
    pub driver_in_use: String,
    pub driver_modules: String,
    pub installed: BTreeMap<String, String>,
    pub available: BTreeMap<String, String>,
    pub extra: Vec<(String, String)>,
}

impl GpuInfo {
    pub fn device_id(&self) -> &str {
        self.pci_id.split(':').nth(1).unwrap_or("")
    }
    pub fn branch(&self) -> Branch {
        nvidia_branch(self.chip.split_whitespace().next().unwrap_or(""), self.device_id())
    }
    pub fn kind(&self) -> String {
        match (self.vendor, self.integrated) {
            (v, true) => format!("{} integrated graphics", v.label()),
            (Vendor::Unknown, _) => "Graphics device".into(),
            (v, false) => format!("{} graphics card", v.label()),
        }
    }
}

/// AMD graphics built into the processor, by the chip name lspci gives.
fn is_amd_integrated(text: &str, device_id: &str) -> bool {
    static CODENAME: Lazy<Regex> = Lazy::new(|| Regex::new(
        r"(?i)^(Raphael|Granite Ridge|Phoenix|Hawk ?Point|Strix|Krackan|Gorgon|Rembrandt|Mendocino|Renoir|Lucienne|Cezanne|Barcelo|Picasso|Raven|Van ?Gogh|Kaveri|Kabini|Mullins|Carrizo|Stoney|Trinity|Richland|Wrestler|Sumo)"
    ).unwrap());
    static MODEL: Lazy<Regex> = Lazy::new(||
        Regex::new(r"Radeon (6[1-9]0M|7[0-9]0M|8[0-9]0M|80[0-9]0S)\b").unwrap());
    CODENAME.is_match(text)
        || MODEL.is_match(text)
        || matches!(device_id, "164e" | "13c0" | "164c" | "1681" | "15bf" | "15c8" | "1900" | "1901")
}

/// Reads the text `lspci -nnk` prints.
pub fn parse_lspci(raw: &str) -> Vec<GpuInfo> {
    // Classes 0300 VGA, 0302 3D controller, 0380 other display.
    static HEAD: Lazy<Regex> = Lazy::new(|| Regex::new(
        r"^((?:[0-9a-fA-F]{4,8}:)?([0-9a-fA-F]{2}):[0-9a-fA-F]{2}\.[0-7])\s+[^\[]+\[03[0-9a-fA-F]{2}\]:\s+(.*?)\s*\[([0-9a-fA-F]{4}:[0-9a-fA-F]{4})\]"
    ).unwrap());
    static VENDOR_NAME: Lazy<Regex> = Lazy::new(|| Regex::new(
        r"^(NVIDIA Corporation|Advanced Micro Devices, Inc\. \[AMD/ATI\]|Intel Corporation)\s*"
    ).unwrap());
    static BRACKETS: Lazy<Regex> = Lazy::new(||
        Regex::new(r"^(.*?)\s*\[([^\]]+)\]\s*$").unwrap());

    let mut gpus: Vec<GpuInfo> = Vec::new();
    let mut in_gpu = false;

    for line in raw.lines() {
        if line.starts_with(|c: char| c.is_ascii_hexdigit()) {
            in_gpu = false;
            let Some(c) = HEAD.captures(line) else { continue };
            in_gpu = true;
            let pci_id = c[4].to_lowercase();
            let vendor = Vendor::from_pci_id(&pci_id);
            let text = VENDOR_NAME.replace(&c[3], "").trim().to_string();
            let (chip, name) = match BRACKETS.captures(&text) {
                Some(b) => (b[1].to_string(), b[2].to_string()),
                None => (text.clone(), text.clone()),
            };
            let device = pci_id.split(':').nth(1).unwrap_or("").to_string();
            let name = if name.is_empty() || name == "Device" {
                format!("{} device {device}", vendor.label())
            } else {
                name
            };
            // Intel's built-in graphics always sit on bus 00; a card in a slot
            // never does. That also gets laptops right whose built-in graphics
            // are sold under the Arc name.
            let integrated = match vendor {
                Vendor::Intel => &c[2] == "00",
                Vendor::Amd => is_amd_integrated(&text, &device),
                _ => false,
            };
            gpus.push(GpuInfo {
                slot: c[1].to_string(),
                name, chip, pci_id, vendor, integrated,
                driver_in_use: "none".into(),
                driver_modules: "none".into(),
                installed: BTreeMap::new(),
                available: BTreeMap::new(),
                extra: Vec::new(),
            });
        } else if in_gpu {
            let Some(gpu) = gpus.last_mut() else { continue };
            let line = line.trim();
            if let Some(v) = line.strip_prefix("Kernel driver in use:") {
                gpu.driver_in_use = v.trim().into();
            } else if let Some(v) = line.strip_prefix("Kernel modules:") {
                gpu.driver_modules = v.trim().into();
            }
        }
    }
    gpus
}

// ---------------------------------------------------------------------------
// What should be offered for an NVIDIA card
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NvidiaPlan {
    /// Right driver installed and running.
    Good,
    /// Right driver installed, but the card isn't using it.
    NotLoaded,
    /// Nothing installed yet.
    Install,
    /// A driver for a different generation is installed.
    WrongBranch(String),
    /// A driver that didn't come from RPM Fusion. Leave it alone.
    OtherSource,
    /// Two NVIDIA cards that need different drivers: only one can be installed.
    Conflict,
    /// Card is handed to a virtual machine.
    Passthrough,
    /// No driver is packaged for this card any more.
    TooOld,
    Unknown,
}

pub fn nvidia_plan(gpu: &GpuInfo, all: &[GpuInfo]) -> NvidiaPlan {
    let branch = gpu.branch();
    if gpu.driver_in_use == "vfio-pci" {
        return NvidiaPlan::Passthrough;
    }
    match branch {
        Branch::TooOld => return NvidiaPlan::TooOld,
        Branch::Unknown => return NvidiaPlan::Unknown,
        _ => {}
    }
    // "nvidia-driver" is what the other packagers (negativo17, NVIDIA's own
    // repository) call theirs.
    if gpu.installed.contains_key("nvidia-driver") {
        return NvidiaPlan::OtherSource;
    }
    let has_akmod = |p: &String| p.starts_with("akmod-nvidia");
    if gpu.installed.contains_key(&branch.akmod()) {
        return if gpu.driver_in_use == "nvidia" { NvidiaPlan::Good } else { NvidiaPlan::NotLoaded };
    }
    let clash = all.iter().any(|g| {
        g.vendor == Vendor::Nvidia
            && g.driver_in_use != "vfio-pci"
            && g.branch().installable()
            && g.branch() != branch
    });
    if clash {
        return NvidiaPlan::Conflict;
    }
    if let Some(other) = gpu.installed.keys().find(|p| has_akmod(p)) {
        return NvidiaPlan::WrongBranch(other.clone());
    }
    if gpu.driver_in_use == "nvidia" {
        return NvidiaPlan::OtherSource;
    }
    NvidiaPlan::Install
}

// ---------------------------------------------------------------------------
// System questions
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
pub struct System {
    pub free: bool,
    pub nonfree: bool,
    /// None when it can't be told.
    pub secure_boot: Option<bool>,
    pub opengl: Vec<(String, String)>,
}

/// Is `repo` in the output of `dnf repolist --enabled`? Asking dnf beats reading
/// the .repo files: Fedora 45 moved them, and overrides live somewhere else again.
fn repo_listed(repolist: &str, repo: &str) -> bool {
    repolist.lines().any(|l| l.split_whitespace().next() == Some(repo))
}

pub fn parse_glxinfo(raw: &str) -> Vec<(String, String)> {
    static FIELDS: Lazy<Vec<(Regex, &str)>> = Lazy::new(|| {
        [
            (r"(?m)^\s*OpenGL renderer string:\s*(.+)", "Renderer"),
            (r"(?m)^\s*OpenGL version string:\s*(.+)", "OpenGL version"),
            (r"(?m)^\s*OpenGL ES profile version string:\s*(.+)", "OpenGL ES version"),
            (r"(?m)^\s+Version:\s*(\S+)", "Mesa version"),
            (r"(?m)^\s*direct rendering:\s*(\S+)", "Direct rendering"),
            (r"(?m)^\s+Accelerated:\s*(\S+)", "Accelerated"),
            (r"(?m)^\s*(?:Video memory|Dedicated video memory):\s*(.+)", "Video memory"),
        ]
        .into_iter()
        .map(|(p, l)| (Regex::new(p).unwrap(), l))
        .collect()
    });
    FIELDS.iter()
        .filter_map(|(re, label)| {
            let v = re.captures(raw)?[1].trim().to_string();
            (!v.is_empty()).then(|| (label.to_string(), v))
        })
        .collect()
}

/// Vulkan driver details for one particular card.
fn parse_vulkan(raw: &str, pci_id: &str) -> Vec<(String, String)> {
    let (ven, dev) = pci_id.split_once(':').unwrap_or(("", ""));
    let mut block: HashMap<&str, &str> = HashMap::new();
    let mut blocks = Vec::new();
    for line in raw.lines() {
        let line = line.trim();
        if line.starts_with("GPU") && line.ends_with(':') {
            blocks.push(std::mem::take(&mut block));
        } else if let Some((k, v)) = line.split_once('=') {
            block.insert(k.trim(), v.trim());
        }
    }
    blocks.push(block);
    let same = |v: Option<&&str>, want: &str| {
        v.is_some_and(|v| v.trim_start_matches("0x").eq_ignore_ascii_case(want))
    };
    for b in &blocks {
        if same(b.get("vendorID"), ven) && same(b.get("deviceID"), dev) {
            return [("driverName", "Vulkan driver"), ("driverInfo", "Vulkan driver version")]
                .iter()
                .filter_map(|(k, l)| b.get(k).map(|v| (l.to_string(), v.to_string())))
                .collect();
        }
    }
    Vec::new()
}

fn query_installed(names: &[String]) -> BTreeMap<String, String> {
    let out = run_cmd(&format!(
        "rpm -q --qf 'PKG %{{NAME}} %{{VERSION}}-%{{RELEASE}}\\n' {} 2>/dev/null",
        names.join(" ")
    ));
    parse_pkgs(&out)
}

fn query_available(names: &[String]) -> BTreeMap<String, String> {
    if names.is_empty() {
        return BTreeMap::new();
    }
    let out = run_cmd(&format!(
        "dnf -q repoquery --cacheonly --latest-limit=1 --qf 'PKG %{{name}} %{{version}}-%{{release}}\\n' {} 2>/dev/null",
        names.join(" ")
    ));
    parse_pkgs(&out)
}

fn parse_pkgs(out: &str) -> BTreeMap<String, String> {
    out.lines()
        .filter_map(|l| {
            let mut p = l.strip_prefix("PKG ")?.split_whitespace();
            Some((p.next()?.to_string(), p.next()?.to_string()))
        })
        .collect()
}

/// PCI slot the way nvidia-smi writes it.
fn smi_slot(slot: &str) -> String {
    match slot.matches(':').count() {
        1 => format!("00000000:{slot}"),
        _ => {
            let (domain, rest) = slot.split_once(':').unwrap_or(("0", slot));
            format!("{domain:0>8}:{rest}")
        }
    }
}

fn enrich(gpu: &mut GpuInfo, vulkan: &str) {
    let names = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    match gpu.vendor {
        Vendor::Nvidia => {
            let branch = gpu.branch();
            gpu.extra.push(("Driver family".into(),
                            format!("{} · {}", branch.label(), branch.cards())));
            if gpu.driver_in_use == "nvidia" {
                let smi = run_cmd(&format!(
                    "nvidia-smi -i {} --query-gpu=driver_version,vbios_version \
                     --format=csv,noheader 2>/dev/null", smi_slot(&gpu.slot)));
                if let Some((drv, bios)) = smi.lines().next().and_then(|l| l.split_once(',')) {
                    gpu.extra.push(("NVIDIA driver version".into(), drv.trim().into()));
                    gpu.extra.push(("Card BIOS version".into(), bios.trim().into()));
                }
            }
            let mut pk = names(&["nvidia-driver", "nvidia-modprobe", "libva-nvidia-driver"]);
            for b in [Branch::Current, Branch::Legacy580, Branch::Legacy470, Branch::Legacy390] {
                pk.extend(b.packages().split_whitespace().map(String::from));
            }
            gpu.installed = query_installed(&pk);
            if branch.installable() {
                gpu.available = query_available(&[branch.akmod()]);
            }
        }
        Vendor::Amd => {
            gpu.installed = query_installed(&names(&[
                "mesa-dri-drivers", "mesa-vulkan-drivers", "mesa-va-drivers",
                "mesa-va-drivers-freeworld", "amd-gpu-firmware",
            ]));
        }
        Vendor::Intel => {
            gpu.installed = query_installed(&names(&[
                "mesa-dri-drivers", "mesa-vulkan-drivers", "intel-gpu-firmware",
                "intel-media-driver", "libva-intel-media-driver", "libva-intel-driver",
                "intel-compute-runtime", "igt-gpu-tools",
            ]));
        }
        Vendor::Unknown => {}
    }
    gpu.extra.extend(parse_vulkan(vulkan, &gpu.pci_id));
}

/// Looks the whole machine over. `lspci_file` lets testers feed in the output
/// of `lspci -nnk` from another machine.
pub fn scan(lspci_file: Option<&str>) -> (Vec<GpuInfo>, System) {
    let raw = match lspci_file {
        Some(f) => std::fs::read_to_string(f).unwrap_or_default(),
        None => run_cmd("lspci -nnk"),
    };
    let mut gpus = parse_lspci(&raw);
    let vulkan = run_cmd("vulkaninfo --summary 2>/dev/null");
    for g in &mut gpus {
        enrich(g, &vulkan);
    }
    let repos = run_cmd("dnf repolist --enabled 2>/dev/null");
    let sb = run_cmd("mokutil --sb-state 2>/dev/null").to_lowercase();
    let system = System {
        free: repo_listed(&repos, "rpmfusion-free"),
        nonfree: repo_listed(&repos, "rpmfusion-nonfree"),
        secure_boot: if sb.contains("enabled") { Some(true) }
                     else if sb.contains("disabled") { Some(false) }
                     else { None },
        opengl: parse_glxinfo(&run_cmd("glxinfo -B 2>/dev/null")),
    };
    (gpus, system)
}

// ---------------------------------------------------------------------------
// The commands the buttons run (as root, through pkexec)
// ---------------------------------------------------------------------------

pub fn rpmfusion_script() -> String {
    "set -e\n\
     V=$(rpm -E %fedora)\n\
     echo \"Adding RPM Fusion for Fedora $V...\"\n\
     dnf install -y \
https://mirrors.rpmfusion.org/free/fedora/rpmfusion-free-release-$V.noarch.rpm \
https://mirrors.rpmfusion.org/nonfree/fedora/rpmfusion-nonfree-release-$V.noarch.rpm\n\
     dnf config-manager setopt rpmfusion-free.enabled=1 rpmfusion-free-updates.enabled=1 \
rpmfusion-nonfree.enabled=1 rpmfusion-nonfree-updates.enabled=1\n".into()
}

/// Builds the module for the newest installed kernel (the one the next boot
/// uses), checks that it is really there, then refreshes the boot image.
fn build_script(branch: Branch, force: bool) -> String {
    format!(
        "K=$(rpm -q --qf '%{{VERSION}}-%{{RELEASE}}.%{{ARCH}}\\n' kernel-core | sort -V | tail -1)\n\
         echo\n\
         echo \"Building the NVIDIA module for kernel $K. This can take several minutes...\"\n\
         akmods {force}--kernels \"$K\" || true\n\
         M=$(modinfo -k \"$K\" -F version nvidia 2>/dev/null || true)\n\
         case \"$M\" in\n\
         {pat}) ;;\n\
         *) echo \"The NVIDIA module was NOT built for kernel $K (found: ${{M:-nothing}}).\"\n\
            echo \"The build logs are in /var/cache/akmods/. Your current driver is still in use until you reboot.\"\n\
            exit 1 ;;\n\
         esac\n\
         echo \"Updating the boot image...\"\n\
         dracut --force --kver \"$K\"\n\
         echo\n\
         if mokutil --sb-state 2>/dev/null | grep -q enabled && ! grep -q '^nvidia ' /proc/modules; then\n\
         echo \"Secure Boot is on: enroll the driver's key before you reboot (see Help).\"\n\
         fi\n\
         echo \"NVIDIA $M is ready for kernel $K. Reboot to start using it.\"\n",
        force = if force { "--force " } else { "" },
        pat = branch.version_pattern(),
    )
}

pub fn install_nvidia_script(branch: Branch, add_repo: bool, replace: bool) -> String {
    let mut s = if add_repo { rpmfusion_script() } else { "set -e\n".to_string() };
    s.push_str(&format!(
        "dnf install -y --skip-unavailable {}{}\n\
         rpm -q {} >/dev/null || {{ echo \"The driver package was not found in RPM Fusion.\"; exit 1; }}\n",
        if replace { "--allowerasing " } else { "" },
        branch.packages(),
        branch.akmod(),
    ));
    s.push_str(&build_script(branch, false));
    s
}

pub fn rebuild_script(branch: Branch) -> String {
    format!("set -e\n{}", build_script(branch, true))
}

pub fn intel_extras_script(nonfree: bool) -> String {
    // RPM Fusion's build of the video driver supports more formats than the
    // one Fedora can ship, so use it when it is available.
    let media = if nonfree { "intel-media-driver" } else { "libva-intel-media-driver" };
    format!("set -e\ndnf install -y --skip-unavailable --allowerasing {media} \
             intel-compute-runtime igt-gpu-tools\n")
}

pub fn has_intel_extras(gpu: &GpuInfo) -> bool {
    gpu.installed.contains_key("intel-compute-runtime")
        && (gpu.installed.contains_key("intel-media-driver")
            || gpu.installed.contains_key("libva-intel-media-driver"))
}

// ---------------------------------------------------------------------------
// Plain-language summary, shared by the window and `--list`
// ---------------------------------------------------------------------------

pub fn summary(gpu: &GpuInfo, all: &[GpuInfo], sys: &System) -> String {
    let b = gpu.branch();
    match gpu.vendor {
        Vendor::Nvidia => match nvidia_plan(gpu, all) {
            NvidiaPlan::Good => "The right driver is installed and running.".into(),
            NvidiaPlan::NotLoaded => format!(
                "The right driver is installed, but the card isn't using it yet. \
                 Reboot first. If that doesn't help, use Rebuild.{}",
                if sys.secure_boot == Some(true) {
                    " Secure Boot is on, so the driver's key must also be enrolled (see Help)."
                } else { "" }),
            NvidiaPlan::Install => format!(
                "No NVIDIA driver is installed. This card needs the {} driver ({}).",
                b.label(), b.cards()),
            NvidiaPlan::WrongBranch(p) => format!(
                "{p} is installed, but it doesn't support this card. It needs {} ({}).",
                b.akmod(), b.cards()),
            NvidiaPlan::OtherSource =>
                "An NVIDIA driver from somewhere other than RPM Fusion is installed. \
                 It is left alone, because mixing the two breaks things.".into(),
            NvidiaPlan::Conflict =>
                "This machine has NVIDIA cards that need different drivers, and only one \
                 can be installed at a time. Choose and install one by hand.".into(),
            NvidiaPlan::Passthrough =>
                "This card is reserved for a virtual machine (vfio-pci), so it needs no driver here.".into(),
            NvidiaPlan::TooOld =>
                "This card is too old for any NVIDIA driver packaged for Fedora. \
                 The built-in nouveau driver is the one to use.".into(),
            NvidiaPlan::Unknown =>
                "This card wasn't recognised, so no driver is offered.".into(),
        },
        Vendor::Amd => match gpu.driver_in_use.as_str() {
            "amdgpu" | "radeon" => "Nothing to install. The driver is part of Fedora and is running.".into(),
            "vfio-pci" => "This card is reserved for a virtual machine (vfio-pci), so it needs no driver here.".into(),
            _ => "The driver is part of Fedora, but this card isn't using one. \
                  Update Fedora and reboot.".into(),
        },
        Vendor::Intel => match gpu.driver_in_use.as_str() {
            "i915" | "xe" => "Nothing to install. The driver is part of Fedora and is running.".into(),
            "vfio-pci" => "This card is reserved for a virtual machine (vfio-pci), so it needs no driver here.".into(),
            _ => "The driver is part of Fedora, but this card isn't using one. \
                  Update Fedora and reboot. Very new cards may need a newer kernel.".into(),
        },
        Vendor::Unknown => "Not an NVIDIA, AMD or Intel graphics device. Nothing to do here.".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Real output from four machines: two desktops and two laptops.
    const RTX5080_DESKTOP: &str = "\
01:00.0 VGA compatible controller [0300]: NVIDIA Corporation GB203 [GeForce RTX 5080] [10de:2c02] (rev a1)
\tSubsystem: Gigabyte Technology Co., Ltd Device [1458:4176]
\tKernel driver in use: nvidia
\tKernel modules: nouveau, nvidia_drm, nvidia
01:00.1 Audio device [0403]: NVIDIA Corporation GB203 High Definition Audio Controller [10de:22e9] (rev a1)
\tKernel driver in use: snd_hda_intel
16:00.0 VGA compatible controller [0300]: Advanced Micro Devices, Inc. [AMD/ATI] Raphael [Radeon 610M] [1002:164e] (rev cb)
\tSubsystem: Micro-Star International Co., Ltd. [MSI] Device [1462:7e16]
\tKernel driver in use: amdgpu
\tKernel modules: amdgpu
";
    const RX7800: &str = "\
2f:00.0 VGA compatible controller [0300]: Advanced Micro Devices, Inc. [AMD/ATI] Navi 32 [Radeon RX 7700 XT / 7800 XT] [1002:747e] (rev c8)
\tSubsystem: Sapphire Technology Limited Device [1da2:d475]
\tKernel driver in use: amdgpu
\tKernel modules: amdgpu
";
    const RTX5080_LAPTOP: &str = "\
01:00.0 VGA compatible controller [0300]: NVIDIA Corporation GB203M / GN22 [GeForce RTX 5080 Max-Q / Mobile] [10de:2c19] (rev a1)
\tKernel driver in use: nvidia
6a:00.0 VGA compatible controller [0300]: Advanced Micro Devices, Inc. [AMD/ATI] Granite Ridge [Radeon 610M] [1002:13c0] (rev d8)
\tKernel driver in use: amdgpu
";
    const RTX3050_LAPTOP: &str = "\
00:02.0 VGA compatible controller [0300]: Intel Corporation TigerLake-H GT1 [UHD Graphics] [8086:9a60] (rev 01)
\tDeviceName: Onboard - Video
\tKernel driver in use: i915
\tKernel modules: i915, xe
01:00.0 3D controller [0302]: NVIDIA Corporation GA107M [GeForce RTX 3050 Ti Mobile] [10de:25a0] (rev a1)
\tKernel driver in use: nvidia
\tKernel modules: nouveau, nvidia_drm, nvidia
";

    fn one(name: &str, id: &str, slot: &str, drv: &str) -> GpuInfo {
        let raw = format!("{slot} VGA compatible controller [0300]: {name} [{id}] (rev a1)\n\tKernel driver in use: {drv}\n");
        parse_lspci(&raw).remove(0)
    }
    fn nv(name: &str, id: &str, drv: &str, pkgs: &[&str]) -> GpuInfo {
        let mut g = one(&format!("NVIDIA Corporation {name}"), &format!("10de:{id}"), "01:00.0", drv);
        g.installed = pkgs.iter().map(|p| (p.to_string(), "1".into())).collect();
        g
    }

    #[test]
    fn real_machines() {
        let g = parse_lspci(RTX5080_DESKTOP);
        assert_eq!(g.len(), 2, "the card's audio device must not count");
        assert_eq!((g[0].name.as_str(), g[0].chip.as_str()), ("GeForce RTX 5080", "GB203"));
        assert_eq!(g[0].branch(), Branch::Current);
        assert_eq!(g[0].driver_in_use, "nvidia");
        assert!(g[1].integrated && !g[0].integrated);
        assert_eq!(g[1].name, "Radeon 610M");

        let g = parse_lspci(RX7800);
        assert_eq!(g[0].name, "Radeon RX 7700 XT / 7800 XT");
        assert!(!g[0].integrated);

        let g = parse_lspci(RTX5080_LAPTOP);
        assert_eq!(g[0].name, "GeForce RTX 5080 Max-Q / Mobile");
        assert_eq!(g[0].branch(), Branch::Current);
        assert!(g[1].integrated);

        let g = parse_lspci(RTX3050_LAPTOP);
        assert!(g[0].integrated);
        assert_eq!(g[0].name, "UHD Graphics");
        assert_eq!((g[1].vendor, g[1].branch()), (Vendor::Nvidia, Branch::Current));
    }

    #[test]
    fn intel_arc() {
        let b580 = one("Intel Corporation Battlemage G21 [Arc B580]", "8086:e20b", "0b:00.0", "xe");
        assert!(!b580.integrated);
        assert_eq!((b580.name.as_str(), b580.kind().as_str()), ("Arc B580", "Intel graphics card"));
        let a770 = one("Intel Corporation DG2 [Arc A770]", "8086:56a0", "03:00.0", "i915");
        assert!(!a770.integrated);
        // Built into the processor, but sold as "Arc".
        let mtl = one("Intel Corporation Meteor Lake-P [Intel Arc Graphics]", "8086:7d55", "00:02.0", "i915");
        assert!(mtl.integrated);
    }

    #[test]
    fn odd_lspci_lines() {
        let g = parse_lspci("0000:01:00.0 VGA compatible controller [0300]: NVIDIA Corporation Device [10de:3fff] (rev a1)\n");
        assert_eq!(g[0].name, "NVIDIA device 3fff");
        assert_eq!(g[0].branch(), Branch::Current);
        assert_eq!(g[0].driver_in_use, "none");
        assert!(parse_lspci("").is_empty());
        assert_eq!(smi_slot("01:00.0"), "00000000:01:00.0");
        assert_eq!(smi_slot("0000:01:00.0"), "00000000:01:00.0");
    }

    #[test]
    fn plans() {
        let plan = |g: &GpuInfo| nvidia_plan(g, std::slice::from_ref(g));
        assert_eq!(plan(&nv("GB203 [GeForce RTX 5080]", "2c02", "nvidia", &["akmod-nvidia"])), NvidiaPlan::Good);
        assert_eq!(plan(&nv("GP106 [GeForce GTX 1060 6GB]", "1c03", "nouveau", &[])), NvidiaPlan::Install);
        assert_eq!(plan(&nv("GP106 [GeForce GTX 1060 6GB]", "1c03", "nouveau", &["akmod-nvidia"])),
                   NvidiaPlan::WrongBranch("akmod-nvidia".into()));
        assert_eq!(plan(&nv("GP106 [GeForce GTX 1060 6GB]", "1c03", "nouveau", &["akmod-nvidia-580xx"])), NvidiaPlan::NotLoaded);
        assert_eq!(plan(&nv("GB203 [GeForce RTX 5080]", "2c02", "nvidia", &["akmod-nvidia", "nvidia-driver"])), NvidiaPlan::OtherSource);
        assert_eq!(plan(&nv("GB203 [GeForce RTX 5080]", "2c02", "nvidia", &[])), NvidiaPlan::OtherSource);
        assert_eq!(plan(&nv("GB203 [GeForce RTX 5080]", "2c02", "vfio-pci", &[])), NvidiaPlan::Passthrough);
        assert_eq!(plan(&nv("GT218 [GeForce 210]", "0a65", "nouveau", &[])), NvidiaPlan::TooOld);
        assert_eq!(plan(&nv("Device", "1111", "nouveau", &[])), NvidiaPlan::Unknown);
        let pair = [nv("GB203 [GeForce RTX 5080]", "2c02", "nouveau", &[]),
                    nv("GP106 [GeForce GTX 1060 6GB]", "1c03", "nouveau", &[])];
        assert_eq!(nvidia_plan(&pair[0], &pair), NvidiaPlan::Conflict);
    }

    #[test]
    fn repo_list() {
        // Real output from Fedora 45, shortened.
        let out = "repo id                    repo name\n\
                   fedora                     Fedora 45 - x86_64\n\
                   rpmfusion-free             RPM Fusion for Fedora 45 - Free\n\
                   rpmfusion-nonfree-updates  RPM Fusion for Fedora 45 - Nonfree - Updates\n";
        assert!(repo_listed(out, "rpmfusion-free"));
        assert!(!repo_listed(out, "rpmfusion-nonfree"), "a longer name must not count");
        assert!(!repo_listed("", "rpmfusion-free"));
    }

    #[test]
    fn glx_and_vulkan() {
        let glx = "name of display: :0\ndirect rendering: Yes\nExtended renderer info:\n    Vendor: AMD (0x1002)\n    Version: 26.2.4\n    Accelerated: yes\nOpenGL version string: 4.6\n";
        let f = parse_glxinfo(glx);
        assert!(f.contains(&("Mesa version".into(), "26.2.4".into())));
        let vk = "GPU0:\n\tvendorID = 0x10de\n\tdeviceID = 0x2c02\n\tdriverName = NVIDIA\n\tdriverInfo = 620.85.02\n\
                  GPU1:\n\tvendorID = 0x1002\n\tdeviceID = 0x164e\n\tdriverName = radv\n\tdriverInfo = Mesa 26\n";
        assert_eq!(parse_vulkan(vk, "1002:164e")[0].1, "radv");
        assert_eq!(parse_vulkan(vk, "10de:2c02")[1].1, "620.85.02");
        assert!(parse_vulkan(vk, "8086:0001").is_empty());
    }

    #[test]
    fn scripts() {
        let s = install_nvidia_script(Branch::Legacy580, true, false);
        assert!(s.contains("rpmfusion-nonfree-release") && s.contains("akmod-nvidia-580xx "));
        assert!(!s.contains("--allowerasing") && !s.contains("akmods --force"));
        assert!(s.contains("dracut --force"));
        assert!(install_nvidia_script(Branch::Current, false, true).contains("--allowerasing"));
        assert!(rebuild_script(Branch::Current).contains("akmods --force"));
        for s in [s, rebuild_script(Branch::Legacy390), rpmfusion_script(), intel_extras_script(true)] {
            let ok = Command::new("bash").args(["-n", "-c", &s]).status().unwrap().success();
            assert!(ok, "bad shell syntax:\n{s}");
        }
    }
}
