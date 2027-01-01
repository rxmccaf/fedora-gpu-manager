Name:           fedora-gpu-manager
Version:        1.3.0
Release:        2%{?dist}
Summary:        GPU driver detection and management tool for Fedora

License:        GPL-3.0-or-later
URL:            https://github.com/rxmccaf/fedora-gpu-manager
Source0:        %{url}/archive/v%{version}/%{name}-%{version}.tar.gz
ExclusiveArch:  x86_64

BuildRequires:  cargo
BuildRequires:  rust
BuildRequires:  gtk4-devel
BuildRequires:  libadwaita-devel
BuildRequires:  pkgconf-pkg-config
BuildRequires:  gcc
BuildRequires:  desktop-file-utils

Requires:       pciutils
Requires:       polkit
Requires:       adwaita-icon-theme
Recommends:     glx-utils
Recommends:     mokutil

%description
Shows each graphics card in a Fedora machine, works out which driver it needs,
and installs it from RPM Fusion on request. Handles the current NVIDIA driver
and the older 580xx, 470xx and 390xx families, builds the kernel module, and
updates the boot image. AMD and Intel cards are detected and explained.

%prep
%autosetup -n %{name}-%{version}

%build
cargo build --release --offline

%install
install -Dpm755 target/release/%{name} %{buildroot}%{_bindir}/%{name}
install -Dpm644 io.github.rxmccaf.GpuManager.desktop %{buildroot}%{_datadir}/applications/io.github.rxmccaf.GpuManager.desktop
install -Dpm644 %{name}.1 %{buildroot}%{_mandir}/man1/%{name}.1

%check
cargo test --release --offline
desktop-file-validate %{buildroot}%{_datadir}/applications/io.github.rxmccaf.GpuManager.desktop

%files
%license LICENSE
%doc README.md
%{_bindir}/%{name}
%{_datadir}/applications/io.github.rxmccaf.GpuManager.desktop
%{_mandir}/man1/%{name}.1*

%changelog
* Thu Dec 31 2026 Ray McCaffity <rxmccaf@users.noreply.github.com> - 1.3.0-2
- Ask dnf which repositories are enabled (Fedora 45 moved the .repo files)

* Thu Dec 31 2026 Ray McCaffity <rxmccaf@users.noreply.github.com> - 1.3.0-1
- Update for Fedora 45
- Pick the right NVIDIA driver by card generation, add the 580xx family
- Build and check the module, and run dracut, before asking for a reboot
- Add a rebuild button, Secure Boot warning, help page, man page and --list
- Recognise Intel Arc cards and offer optional extras
- Correct the license tag

* Sat Apr 18 2026 Ray McCaffity <rxmccaf@users.noreply.github.com> - 1.0.1-1
- Initial COPR release with vendored dependencies
