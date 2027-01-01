// fedora-gpu-manager
// GTK4 / libadwaita window: shows each graphics card and what it needs.

mod gpu;
mod nvidia_branch;

use gpu::{GpuInfo, NvidiaPlan, System, Vendor};
use libadwaita as adw;
use adw::prelude::*;
use gtk4::glib;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::thread;

const APP_ID: &str = "io.github.rxmccaf.GpuManager";
const APP_NAME: &str = "GPU Driver Manager";
const VERSION: &str = env!("CARGO_PKG_VERSION");

const HELP: &[(&str, &str)] = &[
    ("What this program does",
     "It finds each graphics card, works out which driver it needs, and installs that \
      driver from RPM Fusion if you ask it to. AMD and Intel drivers are already part of Fedora, \
      so those cards usually need nothing."),
    ("After installing an NVIDIA driver",
     "The driver has to be built for your kernel, which can take several minutes. Watch the \
      Log page and wait for \"Done\" before you reboot."),
    ("After a kernel update",
     "Fedora normally rebuilds the NVIDIA driver by itself. If you come back to a low-resolution \
      or blank desktop, use \"Rebuild the driver\" on the card's page. It runs akmods --force and \
      dracut --force for your newest kernel."),
    ("Secure Boot",
     "With Secure Boot on, the NVIDIA driver only loads if its signing key is enrolled. This is done \
      once per machine, in a terminal:\n\n\
      sudo kmodgenca -a\n\
      sudo mokutil --import /etc/pki/akmods/certs/public_key.der\n\n\
      Choose a one-time password, reboot, pick \"Enroll MOK\" on the blue screen, and type that \
      password. If your NVIDIA driver is already running, this is already done."),
    ("Old NVIDIA cards",
     "The 470xx and 390xx drivers only work with X11. Fedora's normal GNOME desktop is \
      Wayland only, so on those cards the built-in nouveau driver is usually the better choice."),
    ("Intel Arc",
     "Arc cards work without installing anything. The optional extras add video encoding, compute \
      (OpenCL) and the intel_gpu_top monitor. Support here is new, and reports from Arc owners \
      are welcome on the project page."),
    ("Undoing it",
     "To go back to the built-in driver, run this in a terminal and reboot:\n\n\
      sudo dnf remove '*nvidia*' --exclude nvidia-gpu-firmware"),
    ("Command line",
     "fedora-gpu-manager --list prints the same information without opening a window. \
      See also: man fedora-gpu-manager"),
];

// ---------------------------------------------------------------------------
// Shared window state
// ---------------------------------------------------------------------------

struct Ui {
    win: adw::ApplicationWindow,
    stack: adw::ViewStack,
    log_page: gtk4::ScrolledWindow,
    log: gtk4::TextBuffer,
    refresh: gtk4::Button,
    spinner: gtk4::Spinner,
    busy: Cell<bool>,
    scanning: Cell<bool>,
    pages: RefCell<Vec<gtk4::Widget>>,
    lspci_file: Option<String>,
}

impl Ui {
    fn log(&self, text: &str) {
        self.log.insert(&mut self.log.end_iter(), text);
        let adj = self.log_page.vadjustment();
        glib::idle_add_local_once(move || adj.set_value(adj.upper()));
    }

    fn set_busy(&self, on: bool) {
        self.busy.set(on);
        self.refresh.set_sensitive(!on);
        self.spinner.set_visible(on);
        self.spinner.set_spinning(on);
    }

    fn message(&self, heading: &str, body: &str) {
        let d = adw::AlertDialog::new(Some(heading), Some(body));
        d.add_response("ok", "OK");
        d.present(Some(&self.win));
    }
}

/// Runs a script as root and streams its output to the Log page.
fn run_as_root(ui: &Rc<Ui>, title: &str, script: String) {
    if ui.busy.get() {
        ui.message("Something is already running", "Wait for it to finish, then try again.");
        return;
    }
    ui.set_busy(true);
    ui.stack.set_visible_child_name("log");
    ui.log(&format!("▶ {title}\n\n"));

    let (tx, rx) = async_channel::unbounded::<Result<String, bool>>();
    thread::spawn(move || {
        // One pipe for both streams, so messages stay in order.
        let child = Command::new("pkexec")
            .args(["bash", "-c", &format!("exec 2>&1\n{script}")])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn();
        let mut child = match child {
            Ok(c) => c,
            Err(e) => {
                let _ = tx.send_blocking(Ok(format!("Could not run pkexec: {e}\n")));
                let _ = tx.send_blocking(Err(false));
                return;
            }
        };
        if let Some(out) = child.stdout.take() {
            let mut out = BufReader::new(out);
            let mut buf = Vec::new();
            while matches!(out.read_until(b'\n', &mut buf), Ok(n) if n > 0) {
                let _ = tx.send_blocking(Ok(String::from_utf8_lossy(&buf).into_owned()));
                buf.clear();
            }
        }
        let status = child.wait();
        // pkexec returns 126 or 127 when the password box is cancelled.
        if let Ok(Some(126 | 127)) = status.as_ref().map(|s| s.code()) {
            let _ = tx.send_blocking(Ok("Permission was not given, so nothing was changed.\n".into()));
        }
        let _ = tx.send_blocking(Err(status.is_ok_and(|s| s.success())));
    });

    let ui = ui.clone();
    glib::MainContext::default().spawn_local(async move {
        while let Ok(msg) = rx.recv().await {
            match msg {
                Ok(text) => ui.log(&text),
                Err(ok) => {
                    ui.log(if ok { "\n✓ Done.\n\n" } else { "\n✗ That did not work. See the messages above.\n\n" });
                    break;
                }
            }
        }
        ui.set_busy(false);
        rescan(&ui);
    });
}

// ---------------------------------------------------------------------------
// Widget helpers
// ---------------------------------------------------------------------------

fn info_row(title: &str, value: &str) -> adw::ActionRow {
    let row = adw::ActionRow::new();
    row.set_use_markup(false);
    row.set_title(title);
    row.set_subtitle(if value.is_empty() { "—" } else { value });
    row.set_subtitle_selectable(true);
    row
}

fn status_row(title: &str, badge: &str, class: &str) -> adw::ActionRow {
    let row = adw::ActionRow::new();
    row.set_use_markup(false);
    row.set_title(title);
    let l = gtk4::Label::new(Some(badge));
    l.add_css_class(class);
    row.add_suffix(&l);
    row
}

fn group(title: &str, description: Option<&str>) -> adw::PreferencesGroup {
    let g = adw::PreferencesGroup::new();
    g.set_title(&glib::markup_escape_text(title));
    if let Some(d) = description {
        g.set_description(Some(&glib::markup_escape_text(d)));
    }
    g
}

fn page(groups: &[adw::PreferencesGroup]) -> gtk4::ScrolledWindow {
    let vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 24);
    for g in groups {
        vbox.append(g);
    }
    let clamp = adw::Clamp::new();
    clamp.set_maximum_size(700);
    clamp.set_margin_top(16);
    clamp.set_margin_bottom(16);
    clamp.set_margin_start(16);
    clamp.set_margin_end(16);
    clamp.set_child(Some(&vbox));
    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_hscrollbar_policy(gtk4::PolicyType::Never);
    scroll.set_vexpand(true);
    scroll.set_child(Some(&clamp));
    scroll
}

/// A row that runs a script. With `confirm`, it asks first.
fn action_row(ui: &Rc<Ui>, title: &str, subtitle: &str, script: String,
              confirm: Option<&str>) -> adw::ActionRow {
    let row = info_row(title, subtitle);
    row.set_subtitle_selectable(false);
    row.set_activatable(true);
    row.add_suffix(&gtk4::Image::from_icon_name("system-software-install-symbolic"));
    let (ui, title, confirm) = (ui.clone(), title.to_string(), confirm.map(String::from));
    row.connect_activated(move |_| {
        let Some(text) = &confirm else {
            run_as_root(&ui, &title, script.clone());
            return;
        };
        let d = adw::AlertDialog::new(Some("Before you go ahead"), Some(text));
        d.add_response("cancel", "Cancel");
        d.add_response("go", "Install anyway");
        d.set_response_appearance("go", adw::ResponseAppearance::Destructive);
        d.set_default_response(Some("cancel"));
        d.set_close_response("cancel");
        let (ui2, title, script) = (ui.clone(), title.clone(), script.clone());
        d.connect_response(Some("go"), move |_, _| run_as_root(&ui2, &title, script.clone()));
        d.present(Some(&ui.win));
    });
    row
}

fn package_group(title: &str, pkgs: &BTreeMap<String, String>, empty: &str) -> adw::PreferencesGroup {
    let g = group(title, None);
    if pkgs.is_empty() {
        let row = adw::ActionRow::new();
        row.set_title(empty);
        g.add(&row);
    }
    for (name, ver) in pkgs {
        g.add(&info_row(name, ver));
    }
    g
}

// ---------------------------------------------------------------------------
// Pages
// ---------------------------------------------------------------------------

fn gpu_page(ui: &Rc<Ui>, gpu: &GpuInfo, all: &[GpuInfo], sys: &System) -> gtk4::ScrolledWindow {
    let mut groups = Vec::new();

    let status = group(&gpu.name, Some(&gpu::summary(gpu, all, sys)));
    if gpu.vendor == Vendor::Nvidia {
        let b = gpu.branch();
        let plan = gpu::nvidia_plan(gpu, all);
        let secure_boot_note = sys.secure_boot == Some(true) && gpu.driver_in_use != "nvidia";
        match &plan {
            NvidiaPlan::Good => {
                status.add(&status_row("NVIDIA driver", "Running ✓", "success"));
            }
            NvidiaPlan::Install | NvidiaPlan::WrongBranch(_) => {
                let replace = matches!(plan, NvidiaPlan::WrongBranch(_));
                let title = format!("{} the {} NVIDIA driver",
                    if replace { "Switch to" } else { "Install" }, b.label());
                let sub = if sys.nonfree {
                    format!("Installs {}, builds it, and updates the boot image", b.akmod())
                } else {
                    format!("Adds the RPM Fusion repositories, then installs and builds {}", b.akmod())
                };
                let warn = b.x11_only().then_some(
                    "This card's driver only works with X11. Fedora's normal GNOME desktop is \
                     Wayland only, so installing it can leave you without a working desktop.\n\n\
                     Unless you already use an X11 desktop such as Xfce, the built-in nouveau \
                     driver is the safer choice.");
                status.add(&action_row(ui, &title, &sub,
                    gpu::install_nvidia_script(b, !sys.nonfree, replace), warn));
            }
            _ => {}
        }
        if matches!(plan, NvidiaPlan::Good | NvidiaPlan::NotLoaded) {
            status.add(&action_row(ui, "Rebuild the driver",
                "Only needed if the desktop broke after a kernel update (akmods and dracut)",
                gpu::rebuild_script(b), None));
        }
        if secure_boot_note && b.installable() && plan != NvidiaPlan::Passthrough {
            status.add(&status_row("Secure Boot is on: enroll the driver's key (see Help)",
                                   "Needs attention", "warning"));
        }
    } else if gpu.vendor == Vendor::Intel && !gpu.integrated {
        if gpu::has_intel_extras(gpu) {
            status.add(&status_row("Video and compute extras", "Installed ✓", "success"));
        } else {
            status.add(&action_row(ui, "Install video and compute extras (optional)",
                "Video encoding, OpenCL, and the intel_gpu_top monitor",
                gpu::intel_extras_script(sys.nonfree), None));
        }
    }
    groups.push(status);

    let details = group("Details", None);
    for (l, v) in [
        ("Type", gpu.kind()),
        ("Chip", gpu.chip.clone()),
        ("Driver in use", gpu.driver_in_use.clone()),
        ("Drivers that could run it", gpu.driver_modules.clone()),
        ("PCI slot", gpu.slot.clone()),
        ("PCI ID", gpu.pci_id.clone()),
    ] {
        details.add(&info_row(l, &v));
    }
    for (k, v) in &gpu.extra {
        details.add(&info_row(k, v));
    }
    groups.push(details);

    groups.push(package_group("Installed packages", &gpu.installed, "No driver packages installed"));
    if gpu.vendor == Vendor::Nvidia && gpu.branch().installable() {
        groups.push(package_group("Newest available", &gpu.available,
            if sys.nonfree { "Not known yet. Run: sudo dnf makecache" }
            else { "RPM Fusion is not enabled" }));
    }
    page(&groups)
}

fn system_page(ui: &Rc<Ui>, sys: &System) -> gtk4::ScrolledWindow {
    let repos = group("RPM Fusion", Some(
        "Extra repositories that carry the NVIDIA driver. AMD and Intel cards work without them."));
    for (name, on) in [("rpmfusion-free", sys.free), ("rpmfusion-nonfree", sys.nonfree)] {
        repos.add(&if on { status_row(name, "Enabled ✓", "success") }
                   else { status_row(name, "Not enabled", "warning") });
    }
    if !sys.free || !sys.nonfree {
        repos.add(&action_row(ui, "Set up RPM Fusion", "Adds and enables both repositories",
                              gpu::rpmfusion_script(), None));
    }

    let boot = group("Secure Boot", Some("Matters only for NVIDIA cards. See Help."));
    boot.add(&match sys.secure_boot {
        Some(true) => status_row("Secure Boot", "On", "accent"),
        Some(false) => status_row("Secure Boot", "Off", "dim-label"),
        None => status_row("Secure Boot", "Could not tell", "dim-label"),
    });

    let gl = group("OpenGL", Some("What your desktop is drawing with right now."));
    if sys.opengl.is_empty() {
        gl.add(&info_row("Not available", "To see this, run: sudo dnf install glx-utils"));
    }
    for (k, v) in &sys.opengl {
        gl.add(&info_row(k, v));
    }
    page(&[repos, boot, gl])
}

fn help_page() -> gtk4::ScrolledWindow {
    let mut groups: Vec<_> = HELP.iter().map(|(title, text)| {
        let g = group(title, None);
        let l = gtk4::Label::new(Some(text));
        l.set_wrap(true);
        l.set_xalign(0.0);
        l.set_selectable(true);
        l.set_can_focus(false);
        g.add(&l);
        g
    }).collect();
    groups.push(group("About", Some(&format!(
        "{APP_NAME} {VERSION}, by Ray McCaffity\nhttps://github.com/rxmccaf/fedora-gpu-manager\nGPL-3.0-or-later"))));
    page(&groups)
}

// ---------------------------------------------------------------------------
// Window
// ---------------------------------------------------------------------------

/// Looks the machine over again and rebuilds the pages. The log is kept.
fn rescan(ui: &Rc<Ui>) {
    if ui.scanning.replace(true) {
        return;
    }
    ui.refresh.set_sensitive(false);
    let (tx, rx) = async_channel::bounded(1);
    let file = ui.lspci_file.clone();
    thread::spawn(move || {
        let _ = tx.send_blocking(gpu::scan(file.as_deref()));
    });
    let ui = ui.clone();
    glib::MainContext::default().spawn_local(async move {
        let result = rx.recv().await;
        ui.scanning.set(false);
        ui.refresh.set_sensitive(!ui.busy.get());
        if let Ok((gpus, sys)) = result {
            show_results(&ui, &gpus, &sys);
        }
    });
}

fn show_results(ui: &Rc<Ui>, gpus: &[GpuInfo], sys: &System) {
    let before = ui.stack.visible_child_name().map(|s| s.to_string());
    for w in ui.pages.take() {
        ui.stack.remove(&w);
    }
    let add = |w: gtk4::Widget, id: &str, title: &str, icon: &str| {
        ui.stack.add_titled_with_icon(&w, Some(id), title, icon);
        ui.pages.borrow_mut().push(w);
    };
    if gpus.is_empty() {
        let p = adw::StatusPage::new();
        p.set_icon_name(Some("video-display-symbolic"));
        p.set_title("No graphics card found");
        p.set_description(Some("Is lspci installed? Try: sudo dnf install pciutils"));
        add(p.upcast(), "gpu0", "GPU", "video-display-symbolic");
    }
    for (i, g) in gpus.iter().enumerate() {
        let twins = gpus.iter().filter(|o| o.vendor == g.vendor && o.integrated == g.integrated).count() > 1;
        let mut title = g.vendor.label().to_string();
        if g.integrated { title.push_str(" built-in"); }
        if twins { title.push_str(&format!(" #{}", i + 1)); }
        add(gpu_page(ui, g, gpus, sys).upcast(), &format!("gpu{i}"), &title, "video-display-symbolic");
    }
    add(system_page(ui, sys).upcast(), "system", "System", "computer-symbolic");
    add(ui.log_page.clone().upcast(), "log", "Log", "utilities-terminal-symbolic");
    add(help_page().upcast(), "help", "Help", "help-browser-symbolic");

    let want = before.filter(|n| ui.stack.child_by_name(n).is_some());
    ui.stack.set_visible_child_name(want.as_deref().unwrap_or("gpu0"));
}

fn build_window(app: &adw::Application, lspci_file: Option<String>) {
    if let Some(w) = app.active_window() {
        w.present();
        return;
    }
    let win = adw::ApplicationWindow::new(app);
    win.set_title(Some(APP_NAME));
    win.set_default_size(780, 760);

    let header = adw::HeaderBar::new();
    header.set_title_widget(Some(&adw::WindowTitle::new(APP_NAME, VERSION)));
    let refresh = gtk4::Button::from_icon_name("view-refresh-symbolic");
    refresh.set_tooltip_text(Some("Check again"));
    header.pack_end(&refresh);
    let spinner = gtk4::Spinner::new();
    spinner.set_visible(false);
    header.pack_end(&spinner);

    let log = gtk4::TextBuffer::new(None);
    let view = gtk4::TextView::with_buffer(&log);
    view.set_editable(false);
    view.set_monospace(true);
    view.set_cursor_visible(false);
    view.set_wrap_mode(gtk4::WrapMode::WordChar);
    for f in [gtk4::TextView::set_left_margin, gtk4::TextView::set_right_margin,
              gtk4::TextView::set_top_margin, gtk4::TextView::set_bottom_margin] {
        f(&view, 8);
    }
    let log_page = gtk4::ScrolledWindow::new();
    log_page.set_vexpand(true);
    log_page.set_child(Some(&view));

    let stack = adw::ViewStack::new();
    let wait = adw::StatusPage::new();
    wait.set_icon_name(Some("computer-symbolic"));
    wait.set_title("Looking at your graphics cards…");
    stack.add_named(&wait, Some("wait"));

    let switcher = adw::ViewSwitcherBar::new();
    switcher.set_stack(Some(&stack));
    switcher.set_reveal(true);

    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.add_bottom_bar(&switcher);
    view.set_content(Some(&stack));
    win.set_content(Some(&view));

    let ui = Rc::new(Ui {
        win: win.clone(), stack, log_page, log, refresh, spinner,
        busy: Cell::new(false), scanning: Cell::new(false),
        pages: RefCell::new(vec![wait.upcast()]),
        lspci_file,
    });
    {
        let ui2 = ui.clone();
        ui.refresh.connect_clicked(move |_| rescan(&ui2));
    }
    {
        // Closing in the middle of an install would cut dnf off.
        let ui2 = ui.clone();
        win.connect_close_request(move |_| {
            if ui2.busy.get() {
                ui2.message("Still working", "Stopping now could leave the driver half installed. \
                                              Wait for \"Done\" on the Log page.");
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
    }
    win.present();
    rescan(&ui);
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

fn print_list(file: Option<&str>) {
    let (gpus, sys) = gpu::scan(file);
    if gpus.is_empty() {
        println!("No graphics card found.");
    }
    for g in &gpus {
        println!("{} ({})", g.name, g.kind());
        println!("  Chip:           {}  [{}]  slot {}", g.chip, g.pci_id, g.slot);
        println!("  Driver in use:  {}", g.driver_in_use);
        for (k, v) in &g.extra {
            println!("  {:<15} {v}", format!("{k}:"));
        }
        println!("  {}\n", gpu::summary(g, &gpus, &sys));
    }
    let onoff = |b| if b { "enabled" } else { "not enabled" };
    println!("RPM Fusion:  free {}, nonfree {}", onoff(sys.free), onoff(sys.nonfree));
    println!("Secure Boot: {}", match sys.secure_boot {
        Some(true) => "on", Some(false) => "off", None => "could not tell",
    });
}

fn usage() {
    println!("Usage: fedora-gpu-manager [OPTION]\n\n\
        Shows each graphics card and installs the driver it needs.\n\
        With no option, opens the window.\n\n\
        \x20 -l, --list         print the cards and what they need, then exit\n\
        \x20     --lspci FILE   use saved `lspci -nnk` output instead of this machine's cards\n\
        \x20                    (for testing)\n\
        \x20 -h, --help         show this help\n\
        \x20 -V, --version      show the version");
}

fn main() {
    let (mut list, mut file) = (false, None);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "-l" | "--list" => list = true,
            "-h" | "--help" => return usage(),
            "-V" | "--version" => return println!("fedora-gpu-manager {VERSION}"),
            "--lspci" => match args.next() {
                Some(f) if std::path::Path::new(&f).is_file() => file = Some(f),
                Some(f) => { eprintln!("No such file: {f}"); std::process::exit(2) }
                None => { eprintln!("--lspci needs a file name"); std::process::exit(2) }
            },
            _ => { eprintln!("Unknown option: {a}\nTry: fedora-gpu-manager --help"); std::process::exit(2) }
        }
    }
    if list {
        return print_list(file.as_deref());
    }
    let app = adw::Application::new(Some(APP_ID), Default::default());
    app.connect_activate(move |a| build_window(a, file.clone()));
    app.run_with_args::<&str>(&[]);
}
