# fedora-gpu-manager

Shows each graphics card in your Fedora machine, tells you which driver it needs, and installs it for you.

Inspired by Linux Mint's Driver Manager. Written in Rust with GTK4, with no Python needed.

![GPU Driver Manager](screenshot.png)

## What it does

- Finds **NVIDIA**, **AMD** and **Intel** graphics, and tells built-in graphics from real cards
- Picks the right NVIDIA driver for the card, including the older 580xx, 470xx and 390xx families
- Notices when the wrong NVIDIA driver is installed and offers to switch
- Sets up RPM Fusion if you don't have it
- Builds the driver, checks that it really built, and updates the boot image before telling you to reboot
- Has a **Rebuild** button for when a kernel update breaks the desktop
- Warns you when Secure Boot will keep the NVIDIA driver from loading
- Offers optional video and compute extras for Intel Arc cards
- `fedora-gpu-manager --list` prints it all in a terminal

## Requirements

**Fedora 45.** Other releases are not tested.

## Installing

From [COPR](https://copr.fedorainfracloud.org/coprs/fedster370/fedora-gpu-manager/):

```
sudo dnf copr enable fedster370/fedora-gpu-manager
sudo dnf install fedora-gpu-manager
```

Updates arrive with your normal `dnf upgrade`. If you would rather not add a repository, there is an RPM on the [Releases](https://github.com/rxmccaf/fedora-gpu-manager/releases) page.

Help is built in (the Help page), and there is a man page: `man fedora-gpu-manager`.

## Which card gets which driver

| Cards | Driver | |
|---|---|---|
| NVIDIA GTX 16, RTX 20 and newer | `akmod-nvidia` | |
| NVIDIA GTX 750, GTX 900, GTX 10 | `akmod-nvidia-580xx` | |
| NVIDIA GTX 600, most GTX 700 | `akmod-nvidia-470xx` | X11 only |
| NVIDIA GTX 400, GTX 500 | `akmod-nvidia-390xx` | X11 only |
| NVIDIA GeForce 300 and older | none | uses the built-in nouveau driver |
| AMD | nothing to install | part of Fedora |
| Intel, including Arc | nothing to install | part of Fedora, extras optional |

## What has been tested

Detection is tested with real output from an RTX 5080, an RTX 5080 laptop, an RTX 3050 Ti laptop, a Radeon RX 7800 XT, and built-in AMD and Intel graphics. The driver choice was also checked against NVIDIA's own supported-card lists.

**Testers wanted:** installing on GTX 10 series and older cards, and anything Intel Arc, has not been tried on real hardware. If you have one, please [open an issue](https://github.com/rxmccaf/fedora-gpu-manager/issues) and include the output of `fedora-gpu-manager --list`.

## Building it yourself

```
sudo dnf install rust cargo gcc gtk4-devel libadwaita-devel
git clone https://github.com/rxmccaf/fedora-gpu-manager.git
cd fedora-gpu-manager
cargo build --release
./target/release/fedora-gpu-manager
```

## Not included, on purpose

- The CUDA toolkit and ROCm. People who need those don't need a window to install them.
- Kernel boot options such as `force_probe`. A mistake there can leave you with no display.

## License

GPL-3.0-or-later. See [LICENSE](LICENSE).

## Author

Ray McCaffity
