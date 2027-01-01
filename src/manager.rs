//! The app's one window: the list of programs and their launch priorities.
//!
//! Laid out like a Windows 11 Settings page, per the Fluent guidance: Mica
//! backdrop, the WinUI type ramp (Title 28, Body Strong 14, Caption 12), card
//! surfaces on the 4px grid, one accent button for the primary action, and
//! changes that apply as soon as they are made rather than through a Save
//! button.

use crate::elevation;
use crate::exit;
use crate::icons;
use crate::package;
use crate::priority::{CpuPriority, IoPriority, Rule, normalize_image};
use crate::processes::{self, Program};
use crate::store::{self, Store};
use crate::update::{self, Release};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use windows::Win32::Foundation::HWND;
use windows_reactor::*;

const ICON_PNG: &[u8] = include_bytes!("../assets/app.png");
const ICON_ICO: &[u8] = include_bytes!("../assets/app.ico");

// Segoe Fluent Icons.
const GLYPH_APP: &str = "\u{ECAA}";
const GLYPH_SHIELD: &str = "\u{EA18}";
const GLYPH_DELETE: &str = "\u{E74D}";
const GLYPH_REFRESH: &str = "\u{E72C}";
const GLYPH_UPDATE: &str = "\u{E896}";

// Fixed widths, so the column headings line up with every card.
const COMBO_WIDTH: f64 = 168.0;
const ACTION_WIDTH: f64 = 40.0;
const ICON_WIDTH: f64 = 24.0;
const CARD_PADDING: f64 = 16.0;
const CONTENT_MAX_WIDTH: f64 = 1000.0;
const PICKER_WIDTH: f64 = 440.0;
const PICKER_HEIGHT: f64 = 360.0;

const DEFAULT_LABEL: &str = "Windows default";

/// The programs the Rust preset adds. Programs cargo starts (rustc, the
/// linker, build scripts) inherit a below-normal priority from it; rustc is
/// listed too for when it is run directly.
const RUST_TOOLCHAIN: [&str; 2] = ["cargo.exe", "rustc.exe"];

pub struct Manager {
    store: Store,
    elevated: bool,
    rules: Vec<Rule>,
    error: Option<String>,
    new_name: String,
    new_cpu: Option<usize>,
    new_io: Option<usize>,
    name_error: Option<&'static str>,
    confirm_remove: Option<String>,
    name_ref: ElementRef<TextBox>,
    icon_path: Option<String>,
    update: UpdateState,
    /// Program icons by lowercase name, and the names already looked up, so
    /// each is looked up once (Refresh retries the ones not found).
    icons: HashMap<String, EncodedImage>,
    icons_requested: HashSet<String>,
    /// The running-programs dialog, while it is open.
    picker: Option<Picker>,
}

struct Picker {
    /// Measures CPU use; cancelled if the dialog closes first.
    task: ComponentTask,
    /// `None` until CPU use has been measured.
    programs: Option<Vec<Program>>,
    selected: Option<usize>,
}

/// Where the GitHub release check is. The app checks once when it opens;
/// "Check for updates" in the footer checks again. The Store build never
/// checks: the Microsoft Store updates it.
enum UpdateState {
    Idle,
    Checking { manual: bool },
    UpToDate,
    Available(Release),
    Downloading(Release),
}

fn check_for_updates(context: &ComponentContext<Manager>, manual: bool) {
    if package::is_packaged() {
        return;
    }
    _ = context.spawn_background(move |_| Message::Checked {
        manual,
        result: update::check(),
    });
}

#[derive(Clone)]
pub enum Message {
    CheckForUpdates,
    Checked {
        manual: bool,
        result: Result<Option<Release>, String>,
    },
    InstallUpdate,
    Downloaded(Result<PathBuf, String>),
    IconsLoaded(HashMap<String, Vec<u8>>),
    NameChanged(String),
    NewCpuChanged(Option<usize>),
    NewIoChanged(Option<usize>),
    OpenPicker,
    ProgramsLoaded(Vec<Program>),
    ProgramSelected(Option<usize>),
    PickerClosed(ContentDialogResult),
    Add,
    AddRustToolchain,
    CpuChanged(String, Option<usize>),
    IoChanged(String, Option<usize>),
    AskRemove(String),
    RemoveClosed(ContentDialogResult),
    Refresh,
    Elevate,
    DismissError,
    WindowHooked,
}

// Combo box index 0 is "Windows default"; the rest follow `ALL`.
fn cpu_items() -> Vec<&'static str> {
    std::iter::once(DEFAULT_LABEL)
        .chain(CpuPriority::ALL.iter().map(|p| p.label()))
        .collect()
}

fn io_items() -> Vec<&'static str> {
    std::iter::once(DEFAULT_LABEL)
        .chain(IoPriority::ALL.iter().map(|p| p.label()))
        .collect()
}

fn cpu_from_index(index: Option<usize>) -> Option<CpuPriority> {
    index
        .and_then(|i| i.checked_sub(1))
        .and_then(|i| CpuPriority::ALL.get(i).copied())
}

fn io_from_index(index: Option<usize>) -> Option<IoPriority> {
    index
        .and_then(|i| i.checked_sub(1))
        .and_then(|i| IoPriority::ALL.get(i).copied())
}

fn cpu_index(priority: Option<CpuPriority>) -> usize {
    priority.map_or(0, |p| {
        CpuPriority::ALL.iter().position(|&q| q == p).unwrap() + 1
    })
}

fn io_index(priority: Option<IoPriority>) -> usize {
    priority.map_or(0, |p| {
        IoPriority::ALL.iter().position(|&q| q == p).unwrap() + 1
    })
}

/// The window icon must be a file, so the embedded .ico is written to the
/// temp folder once per start.
fn write_window_icon() -> Option<String> {
    let path = std::env::temp_dir().join("process-priority-manager.ico");
    std::fs::write(&path, ICON_ICO).ok()?;
    path.to_str().map(str::to_string)
}

fn describe(error: &store::Error) -> String {
    if store::is_access_denied(error) {
        "Windows refused the change. Restart the app as administrator and try again.".to_string()
    } else {
        format!("The registry change didn't go through: {}", error.message())
    }
}

impl Manager {
    fn reload(&mut self) {
        match self.store.load() {
            Ok(rules) => self.rules = rules,
            Err(e) => {
                self.error = Some(format!(
                    "Couldn't read the current settings: {}",
                    e.message()
                ))
            }
        }
    }

    fn save(&mut self, rule: &Rule) {
        if let Err(e) = self.store.save(rule) {
            self.error = Some(describe(&e));
        }
        self.reload();
    }

    /// The existing spelling of `image`, if it is already listed. Windows
    /// matches names case-insensitively, so `Cargo.exe` updates `cargo.exe`.
    fn existing_name(&self, image: &str) -> Option<String> {
        self.rules
            .iter()
            .find(|r| r.image.eq_ignore_ascii_case(image))
            .map(|r| r.image.clone())
    }

    fn rule(&self, image: &str) -> Rule {
        self.rules
            .iter()
            .find(|r| r.image == image)
            .cloned()
            .unwrap_or_else(|| Rule {
                image: image.to_string(),
                cpu: None,
                io: None,
            })
    }

    fn add(&mut self) {
        let image = match normalize_image(&self.new_name) {
            Ok(image) => image,
            Err(message) => {
                self.name_error = Some(message);
                _ = self.name_ref.request_focus();
                return;
            }
        };
        let rule = Rule {
            image: self.existing_name(&image).unwrap_or(image),
            cpu: cpu_from_index(self.new_cpu),
            io: io_from_index(self.new_io),
        };
        if rule.is_empty() {
            self.name_error = Some("Choose a CPU or disk priority to set.");
            return;
        }
        self.save(&rule);
        if self.error.is_none() {
            self.new_name.clear();
            self.name_error = None;
            _ = self.name_ref.request_focus();
        }
    }

    fn update_failed(&mut self, message: String) {
        self.error = Some(format!("Couldn't update: {message}"));
        if let UpdateState::Downloading(release) = &self.update {
            self.update = UpdateState::Available(release.clone());
        }
    }

    /// Fills in the name of the program chosen in the dialog, ready to add
    /// with the priorities in the form.
    fn close_picker(&mut self, result: ContentDialogResult) {
        let Some(picker) = self.picker.take() else {
            return;
        };
        picker.task.cancel();
        if result == ContentDialogResult::Primary
            && let Some(programs) = picker.programs
            && let Some(program) = picker.selected.and_then(|i| programs.get(i))
        {
            self.new_name = program.image.clone();
            self.name_error = None;
        }
    }

    /// Looks up, off the UI thread, the icons of listed programs, and those
    /// in the picker, not yet looked up.
    fn request_icons(&mut self, context: &ComponentContext<Self>) {
        let running = self.picker.iter().flat_map(|p| &p.programs).flatten();
        let missing: Vec<String> = self
            .rules
            .iter()
            .map(|r| &r.image)
            .chain(running.map(|p| &p.image))
            .filter(|image| self.icons_requested.insert(image.to_lowercase()))
            .cloned()
            .collect();
        if !missing.is_empty() {
            _ = context.spawn_background(move |_| Message::IconsLoaded(icons::load(missing)));
        }
    }

    /// The program's own icon once it is loaded, a generic one until then or
    /// if its file can't be found.
    fn program_icon(&self, image: &str) -> View {
        match self.icons.get(&image.to_lowercase()) {
            Some(icon) => Image::new()
                .source_data(icon.clone())
                .width(ICON_WIDTH)
                .height(ICON_WIDTH)
                .vertical_alignment(VerticalAlignment::Center)
                .into(),
            None => FontIcon::new()
                .glyph(GLYPH_APP)
                .font_size(20.0)
                .vertical_alignment(VerticalAlignment::Center)
                .into(),
        }
    }

    fn rust_toolchain_listed(&self) -> bool {
        RUST_TOOLCHAIN
            .iter()
            .all(|name| self.existing_name(name).is_some())
    }
}

impl Component for Manager {
    type Message = Message;
    type Input = ();

    fn create(_input: &(), context: &ComponentContext<Self>) -> Self {
        _ = context.run_window(|window| {
            exit::on_close_request(HWND(window.as_raw()));
            Message::WindowHooked
        });
        check_for_updates(context, false);
        let mut manager = Self {
            store: Store::system(),
            elevated: elevation::is_elevated(),
            rules: Vec::new(),
            error: None,
            new_name: String::new(),
            new_cpu: Some(cpu_index(Some(CpuPriority::BelowNormal))),
            new_io: Some(io_index(None)),
            name_error: None,
            confirm_remove: None,
            name_ref: ElementRef::new(),
            icon_path: write_window_icon(),
            update: UpdateState::Idle,
            icons: HashMap::new(),
            icons_requested: HashSet::new(),
            picker: None,
        };
        manager.reload();
        manager.request_icons(context);
        manager
    }

    fn update(&mut self, message: Message, context: &ComponentContext<Self>) {
        match message {
            Message::NameChanged(name) => {
                self.new_name = name;
                self.name_error = None;
            }
            Message::NewCpuChanged(index) => {
                self.new_cpu = index;
                self.name_error = None;
            }
            Message::NewIoChanged(index) => {
                self.new_io = index;
                self.name_error = None;
            }
            Message::OpenPicker => {
                if self.picker.is_none() {
                    self.picker = Some(Picker {
                        task: context
                            .spawn_background(|_| Message::ProgramsLoaded(processes::by_cpu_use())),
                        programs: None,
                        selected: None,
                    });
                }
            }
            Message::ProgramsLoaded(mut programs) => {
                // Programs already listed are changed from their own row.
                programs.retain(|p| self.existing_name(&p.image).is_none());
                if let Some(picker) = &mut self.picker {
                    picker.programs = Some(programs);
                }
            }
            Message::ProgramSelected(index) => {
                if let Some(picker) = &mut self.picker {
                    picker.selected = index;
                }
            }
            Message::PickerClosed(result) => self.close_picker(result),
            Message::Add => self.add(),
            Message::AddRustToolchain => {
                for name in RUST_TOOLCHAIN {
                    let rule = Rule {
                        image: self.existing_name(name).unwrap_or_else(|| name.to_string()),
                        cpu: Some(CpuPriority::BelowNormal),
                        io: Some(IoPriority::Low),
                    };
                    self.save(&rule);
                }
            }
            Message::CpuChanged(image, index) => {
                let Some(index) = index else { return };
                let mut rule = self.rule(&image);
                rule.cpu = cpu_from_index(Some(index));
                self.save(&rule);
            }
            Message::IoChanged(image, index) => {
                let Some(index) = index else { return };
                let mut rule = self.rule(&image);
                rule.io = io_from_index(Some(index));
                self.save(&rule);
            }
            Message::AskRemove(image) => self.confirm_remove = Some(image),
            Message::RemoveClosed(result) => {
                if let Some(image) = self.confirm_remove.take()
                    && result == ContentDialogResult::Primary
                {
                    if let Err(e) = self.store.remove(&image) {
                        self.error = Some(describe(&e));
                    }
                    self.reload();
                }
            }
            Message::Refresh => {
                self.error = None;
                // Look again for programs installed or started since.
                let icons = &self.icons;
                self.icons_requested.retain(|name| icons.contains_key(name));
                self.reload();
            }
            Message::IconsLoaded(loaded) => {
                for (name, png) in loaded {
                    self.icons.insert(name, EncodedImage::new(png));
                }
            }
            Message::Elevate => {
                if elevation::relaunch_elevated() {
                    exit::now(0);
                }
                // Declined at the UAC prompt: stay open, read-only.
            }
            Message::DismissError => self.error = None,
            Message::WindowHooked => {}
            Message::CheckForUpdates if package::is_packaged() => {}
            Message::CheckForUpdates => {
                self.update = UpdateState::Checking { manual: true };
                check_for_updates(context, true);
            }
            Message::Checked { manual, result } => {
                self.update = match result {
                    Ok(Some(release)) => UpdateState::Available(release),
                    Ok(None) if manual => UpdateState::UpToDate,
                    Err(e) if manual => {
                        self.error = Some(format!("Couldn't check for updates: {e}"));
                        UpdateState::Idle
                    }
                    // A failed check at startup stays quiet.
                    _ => UpdateState::Idle,
                };
            }
            Message::InstallUpdate => {
                if let UpdateState::Available(release) = &self.update {
                    let release = release.clone();
                    self.update = UpdateState::Downloading(release.clone());
                    _ = context
                        .spawn_background(move |_| Message::Downloaded(update::download(&release)));
                }
            }
            Message::Downloaded(Ok(msi)) => match update::install(&msi) {
                // The installer replaces the exe, so get out of its way.
                Ok(()) => exit::now(0),
                Err(e) => self.update_failed(format!("Couldn't start the installer: {e}")),
            },
            Message::Downloaded(Err(e)) => self.update_failed(e),
        }
        self.request_icons(context);
    }

    fn view(&self, _input: &(), context: &mut ViewContext<Self>) -> View {
        context.window_title(package::app_name());
        let mut visuals = WindowVisuals::new()
            .backdrop(SystemBackdrop::Mica)
            .client_size(960.0, 720.0);
        if let Some(path) = &self.icon_path {
            visuals = visuals.icon(path.as_str());
        }
        context.window_visuals(visuals);

        let mut sections = vec![KeyedView::new("header", self.header())];
        if let Some(card) = self.update_card(context) {
            sections.push(KeyedView::new("update", card));
        }
        if !self.elevated {
            sections.push(KeyedView::new("elevate", self.elevation_card(context)));
        }
        if let Some(error) = &self.error {
            sections.push(KeyedView::new(
                "error",
                InfoBar::new()
                    .title("Something went wrong")
                    .message(error.as_str())
                    .severity(InfoBarSeverity::Error)
                    .is_open(true)
                    .is_closable(true)
                    .on_closed(context.message(Message::DismissError)),
            ));
        }
        sections.push(KeyedView::new("add", self.add_section(context)));
        sections.push(KeyedView::new("list", self.list_section(context)));
        sections.push(KeyedView::new("footer", footer(&self.update, context)));

        let title_bar = TitleBar::new()
            .title(package::app_name())
            .icon(Icon::image_data(EncodedImage::from_static(ICON_PNG)))
            .grid_row(0);

        let page = ScrollViewer::new().grid_row(1).content(
            Border::new()
                .padding(Thickness::new(36.0, 12.0, 36.0, 36.0))
                .content(
                    StackPanel::new()
                        .spacing(24.0)
                        .max_width(CONTENT_MAX_WIDTH)
                        .keyed_children(sections),
                ),
        );

        Grid::new()
            .rows([GridLength::Auto, GridLength::STAR])
            .children((title_bar, page))
            .into()
    }
}

impl Manager {
    fn header(&self) -> View {
        StackPanel::new()
            .spacing(4.0)
            .children((
                title("Launch priorities"),
                TextBlock::new()
                    .text(
                        "Windows starts these programs at the CPU and disk priority you choose, \
                         so heavy jobs like compiling don't slow down everything else.",
                    )
                    .text_wrapping(TextWrapping::Wrap)
                    .opacity(0.75),
            ))
            .into()
    }

    /// Offers a newer release from GitHub, while there is one.
    fn update_card(&self, context: &mut ViewContext<Self>) -> Option<View> {
        let (release, downloading) = match &self.update {
            UpdateState::Available(release) => (release, false),
            UpdateState::Downloading(release) => (release, true),
            _ => return None,
        };
        Some(card(
            Grid::new()
                .columns([GridLength::Auto, GridLength::STAR, GridLength::Auto])
                .column_spacing(16.0)
                .children((
                    FontIcon::new()
                        .glyph(GLYPH_UPDATE)
                        .font_size(20.0)
                        .vertical_alignment(VerticalAlignment::Center),
                    StackPanel::new()
                        .spacing(2.0)
                        .vertical_alignment(VerticalAlignment::Center)
                        .grid_column(1)
                        .children((
                            body_strong(&format!("Version {} is available", release.version)),
                            caption(&format!(
                                "You have version {}. The update installs in a moment and \
                                 reopens the app; your priorities are kept.",
                                update::CURRENT_VERSION
                            )),
                        )),
                    Button::new()
                        .style(ButtonStyle::Accent)
                        .vertical_alignment(VerticalAlignment::Center)
                        .is_enabled(!downloading)
                        .on_click(context.message(Message::InstallUpdate))
                        .grid_column(2)
                        .content(if downloading {
                            "Downloading…"
                        } else {
                            "Install update"
                        }),
                )),
        ))
    }

    fn elevation_card(&self, context: &mut ViewContext<Self>) -> View {
        card(
            Grid::new()
                .columns([GridLength::Auto, GridLength::STAR, GridLength::Auto])
                .column_spacing(16.0)
                .children((
                    FontIcon::new()
                        .glyph(GLYPH_SHIELD)
                        .font_size(20.0)
                        .vertical_alignment(VerticalAlignment::Center),
                    StackPanel::new()
                        .spacing(2.0)
                        .vertical_alignment(VerticalAlignment::Center)
                        .grid_column(1)
                        .children((
                            body_strong("Administrator rights needed to make changes"),
                            caption(
                                "You're viewing the current settings. Restart as administrator \
                                 to add, change or remove programs.",
                            ),
                        )),
                    Button::new()
                        .style(ButtonStyle::Accent)
                        .vertical_alignment(VerticalAlignment::Center)
                        .on_click(context.message(Message::Elevate))
                        .grid_column(2)
                        .content("Restart as administrator"),
                )),
        )
    }

    fn add_section(&self, context: &mut ViewContext<Self>) -> View {
        let enabled = self.elevated;
        let mut form: Vec<View> = vec![
            Grid::new()
                .columns([
                    GridLength::STAR,
                    GridLength::Pixel(COMBO_WIDTH),
                    GridLength::Pixel(COMBO_WIDTH),
                    GridLength::Auto,
                ])
                .column_spacing(12.0)
                .children((
                    TextBox::new()
                        .header("Program")
                        .placeholder_text("For example, cargo.exe")
                        .text(self.new_name.clone())
                        .element_ref(&self.name_ref)
                        .is_enabled(enabled)
                        .on_text_changed(context.callback(|value: std::rc::Rc<str>| {
                            Message::NameChanged(value.to_string())
                        })),
                    ComboBox::new()
                        .header("CPU priority")
                        .items_source(cpu_items())
                        .selected_index(self.new_cpu)
                        .is_enabled(enabled)
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .on_selection_changed(context.callback(Message::NewCpuChanged))
                        .grid_column(1),
                    ComboBox::new()
                        .header("Disk priority")
                        .items_source(io_items())
                        .selected_index(self.new_io)
                        .is_enabled(enabled)
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .on_selection_changed(context.callback(Message::NewIoChanged))
                        .grid_column(2),
                    Button::new()
                        .style(ButtonStyle::Accent)
                        .vertical_alignment(VerticalAlignment::Bottom)
                        .min_width(96.0)
                        .is_enabled(enabled && !self.new_name.trim().is_empty())
                        .on_click(context.message(Message::Add))
                        .grid_column(3)
                        .content("Add"),
                ))
                .into(),
        ];
        if let Some(message) = self.name_error {
            form.push(
                TextBlock::new()
                    .text(message)
                    .font_size(12.0)
                    .foreground(ThemeBrush::SystemCritical)
                    .into(),
            );
        }
        form.push(self.picker_button(context));

        // Offered until both programs are listed, whatever their priorities.
        if !self.rust_toolchain_listed() {
            let preset = StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(4.0)
                .children((
                    TextBlock::new()
                        .text("Quick start:")
                        .vertical_alignment(VerticalAlignment::Center)
                        .opacity(0.75),
                    HyperlinkButton::new()
                        .is_enabled(enabled)
                        .on_click(context.message(Message::AddRustToolchain))
                        .content("Run the Rust toolchain at below normal priority"),
                ));
            form.push(preset.into());
        }

        section(
            "Add a program",
            None,
            card(StackPanel::new().spacing(12.0).children(form)),
        )
    }

    /// Opens the dialog for choosing among the programs running now.
    fn picker_button(&self, context: &mut ViewContext<Self>) -> View {
        let chosen = self.picker.as_ref().is_some_and(|p| p.selected.is_some());
        Button::new()
            .is_enabled(self.elevated)
            .on_click(context.message(Message::OpenPicker))
            .content("Choose a running program")
            .content_dialog(
                ContentDialog::new()
                    .title("Choose a running program")
                    .content(self.picker_content(context))
                    .primary_button_text("Choose")
                    .is_primary_button_enabled(chosen)
                    .default_button(ContentDialogButton::Primary)
                    .close_button_text("Cancel")
                    .is_open(self.picker.is_some())
                    .on_closed(context.callback(Message::PickerClosed)),
            )
    }

    fn picker_content(&self, context: &mut ViewContext<Self>) -> View {
        let programs = self.picker.as_ref().and_then(|p| p.programs.as_ref());
        let body: View = match programs {
            None => StackPanel::new()
                .spacing(12.0)
                .height(PICKER_HEIGHT)
                .children((
                    ProgressRing::new()
                        .is_active(self.picker.is_some())
                        .margin(Thickness::new(0.0, 120.0, 0.0, 0.0))
                        .horizontal_alignment(HorizontalAlignment::Center),
                    TextBlock::new()
                        .text("Measuring CPU use…")
                        .horizontal_alignment(HorizontalAlignment::Center),
                ))
                .into(),
            Some(programs) => ListView::new()
                .selection_mode(ListViewSelectionMode::Single)
                .selected_index(self.picker.as_ref().and_then(|p| p.selected))
                .height(PICKER_HEIGHT)
                .automation_name("Running programs")
                .items(programs.iter().map(|program| self.picker_item(program)))
                .on_selection_changed(context.callback(Message::ProgramSelected))
                .into(),
        };
        StackPanel::new()
            .spacing(12.0)
            .width(PICKER_WIDTH)
            .children((
                caption("The most CPU intensive are first. Programs already added aren't shown."),
                body,
            ))
            .into()
    }

    fn picker_item(&self, program: &Program) -> DataItem {
        let cpu = format!("{:.1}%", program.cpu_percent);
        let processes = match program.processes {
            1 => "1 process".to_string(),
            n => format!("{n} processes"),
        };
        DataItem::new(
            program.image.to_lowercase(),
            format!("{}, {cpu} CPU, {processes}", program.image),
        )
        .content(
            Grid::new()
                .columns([
                    GridLength::Pixel(ICON_WIDTH),
                    GridLength::STAR,
                    GridLength::Auto,
                ])
                .column_spacing(12.0)
                .margin(Thickness::new(0.0, 8.0, 0.0, 8.0))
                .children((
                    self.program_icon(&program.image),
                    StackPanel::new().grid_column(1).children((
                        TextBlock::new()
                            .text(program.image.as_str())
                            .text_trimming(TextTrimming::CharacterEllipsis),
                        caption(&processes),
                    )),
                    TextBlock::new()
                        .text(cpu)
                        .vertical_alignment(VerticalAlignment::Center)
                        .grid_column(2),
                )),
        )
    }

    fn list_section(&self, context: &mut ViewContext<Self>) -> View {
        let refresh = Button::new()
            .style(ButtonStyle::Subtle)
            .on_click(context.message(Message::Refresh))
            .automation_name("Refresh")
            .content(
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        FontIcon::new().glyph(GLYPH_REFRESH).font_size(16.0),
                        "Refresh",
                    )),
            )
            .tooltip("Read the settings from the registry again");

        let heading = match self.rules.len() {
            0 => "Programs".to_string(),
            1 => "1 program".to_string(),
            n => format!("{n} programs"),
        };

        let body: View = if self.rules.is_empty() {
            card(
                StackPanel::new()
                    .spacing(4.0)
                    .margin(Thickness::new(0.0, 24.0, 0.0, 24.0))
                    .horizontal_alignment(HorizontalAlignment::Center)
                    .children((
                        TextBlock::new()
                            .text("No programs yet")
                            .font_size(20.0)
                            .font_weight(FontWeight::SEMI_BOLD)
                            .horizontal_alignment(HorizontalAlignment::Center),
                        TextBlock::new()
                            .text("Programs you add appear here, with the priority they start at.")
                            .horizontal_alignment(HorizontalAlignment::Center)
                            .opacity(0.75),
                    )),
            )
        } else {
            let rows = self
                .rules
                .iter()
                .map(|rule| KeyedView::new(rule.image.to_lowercase(), self.row(rule, context)));
            StackPanel::new()
                .spacing(4.0)
                .children((
                    column_headings(),
                    StackPanel::new().spacing(4.0).keyed_children(rows),
                ))
                .into()
        };

        section(&heading, Some(refresh), body)
    }

    fn row(&self, rule: &Rule, context: &mut ViewContext<Self>) -> View {
        let enabled = self.elevated;
        let cpu_image = rule.image.clone();
        let io_image = rule.image.clone();
        let remove_image = rule.image.clone();
        let confirming = self.confirm_remove.as_deref() == Some(rule.image.as_str());

        // Icon-only button: a 16px glyph (the WinUI size for icons in
        // buttons) centred in a square. The default button padding (11px a
        // side) would leave too little room and clip the icon.
        let remove = Button::new()
            .style(ButtonStyle::Subtle)
            .width(ACTION_WIDTH)
            .height(ACTION_WIDTH)
            .padding(0.0)
            .horizontal_content_alignment(HorizontalAlignment::Center)
            .vertical_content_alignment(VerticalAlignment::Center)
            .vertical_alignment(VerticalAlignment::Center)
            .is_enabled(enabled)
            .automation_name(format!("Remove {}", rule.image))
            .on_click(context.message(Message::AskRemove(remove_image)))
            .grid_column(4)
            .content(FontIcon::new().glyph(GLYPH_DELETE).font_size(16.0))
            .content_dialog(
                ContentDialog::new()
                    .title(format!("Remove {}?", rule.image))
                    .content(format!(
                        "{} will start at the priority Windows chooses. Any other settings \
                         for it are kept.",
                        rule.image
                    ))
                    .primary_button_text("Remove")
                    .close_button_text("Cancel")
                    .is_open(confirming)
                    .on_closed(context.callback(Message::RemoveClosed)),
            )
            .tooltip("Remove");

        card(
            Grid::new()
                .columns(row_columns())
                .column_spacing(12.0)
                .children((
                    self.program_icon(&rule.image),
                    TextBlock::new()
                        .text(rule.image.as_str())
                        .text_trimming(TextTrimming::CharacterEllipsis)
                        .vertical_alignment(VerticalAlignment::Center)
                        .grid_column(1),
                    ComboBox::new()
                        .items_source(cpu_items())
                        .selected_index(Some(cpu_index(rule.cpu)))
                        .is_enabled(enabled)
                        .automation_name(format!("CPU priority for {}", rule.image))
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .vertical_alignment(VerticalAlignment::Center)
                        .on_selection_changed(
                            context.callback(move |index| {
                                Message::CpuChanged(cpu_image.clone(), index)
                            }),
                        )
                        .grid_column(2),
                    ComboBox::new()
                        .items_source(io_items())
                        .selected_index(Some(io_index(rule.io)))
                        .is_enabled(enabled)
                        .automation_name(format!("Disk priority for {}", rule.image))
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .vertical_alignment(VerticalAlignment::Center)
                        .on_selection_changed(
                            context
                                .callback(move |index| Message::IoChanged(io_image.clone(), index)),
                        )
                        .grid_column(3),
                    remove,
                )),
        )
    }
}

fn row_columns() -> [GridLength; 5] {
    [
        GridLength::Pixel(ICON_WIDTH),
        GridLength::STAR,
        GridLength::Pixel(COMBO_WIDTH),
        GridLength::Pixel(COMBO_WIDTH),
        GridLength::Pixel(ACTION_WIDTH),
    ]
}

/// Captions over the card columns, inset by the card's border and padding so
/// they line up.
fn column_headings() -> View {
    Border::new()
        .padding(Thickness::new(
            CARD_PADDING + 1.0,
            0.0,
            CARD_PADDING + 1.0,
            0.0,
        ))
        .content(
            Grid::new()
                .columns(row_columns())
                .column_spacing(12.0)
                .children((
                    caption("Program").grid_column(1),
                    caption("CPU priority").grid_column(2),
                    caption("Disk priority").grid_column(3),
                )),
        )
        .into()
}

fn footer(update: &UpdateState, context: &mut ViewContext<Manager>) -> View {
    let status = match update {
        UpdateState::Checking { manual: true } => Some("Checking for updates…"),
        UpdateState::UpToDate => Some("You have the latest version."),
        _ => None,
    };
    let mut version_line: Vec<View> = vec![
        caption(&format!("Version {}", update::CURRENT_VERSION))
            .vertical_alignment(VerticalAlignment::Center)
            .into(),
    ];
    match status {
        _ if package::is_packaged() => version_line.push(
            caption("The Microsoft Store keeps Launch Priority Manager up to date.")
                .vertical_alignment(VerticalAlignment::Center)
                .into(),
        ),
        Some(status) => version_line.push(
            caption(status)
                .vertical_alignment(VerticalAlignment::Center)
                .into(),
        ),
        None => version_line.push(
            HyperlinkButton::new()
                .is_enabled(!matches!(update, UpdateState::Downloading(_)))
                .on_click(context.message(Message::CheckForUpdates))
                .content("Check for updates")
                .into(),
        ),
    }

    StackPanel::new()
        .spacing(4.0)
        .children((
            caption(
                "Priorities apply the next time a program starts, to every program with that \
                 file name, wherever it's installed. Programs that are already running keep \
                 their current priority.",
            ),
            caption(&format!(
                r"Stored in HKEY_LOCAL_MACHINE\{}",
                store::IFEO_PATH
            ))
            .is_text_selection_enabled(true),
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .children(version_line),
        ))
        .into()
}

/// A Body Strong heading over a group of cards, with an optional command on
/// the right.
fn section(heading: &str, command: Option<View>, content: impl Into<View>) -> View {
    let mut header: Vec<View> = vec![
        body_strong(heading)
            .vertical_alignment(VerticalAlignment::Center)
            .into(),
    ];
    if let Some(command) = command {
        header.push(Border::new().grid_column(1).content(command).into());
    }
    StackPanel::new()
        .spacing(8.0)
        .children((
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .min_height(32.0)
                .children(header),
            content.into(),
        ))
        .into()
}

/// A Settings-style card: the layer fill and stroke, 4px corners (the WinUI
/// control corner radius) and 16px padding.
fn card(content: impl Into<View>) -> View {
    Border::new()
        .background(ThemeBrush::CardBackground)
        .border_brush(ThemeBrush::CardStroke)
        .border_thickness(1.0)
        .corner_radius(4.0)
        .padding(CARD_PADDING)
        .content(content)
        .into()
}

fn title(text: &str) -> TextBlock {
    TextBlock::new()
        .text(text)
        .font_size(28.0)
        .font_weight(FontWeight::SEMI_BOLD)
}

fn body_strong(text: &str) -> TextBlock {
    TextBlock::new()
        .text(text)
        .font_size(14.0)
        .font_weight(FontWeight::SEMI_BOLD)
        .text_wrapping(TextWrapping::Wrap)
}

fn caption(text: &str) -> TextBlock {
    TextBlock::new()
        .text(text)
        .font_size(12.0)
        .text_wrapping(TextWrapping::Wrap)
        .opacity(0.75)
}
