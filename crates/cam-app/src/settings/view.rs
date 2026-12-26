//! The dialog: its state, how it is edited, and the frame around the pages.

use std::collections::{BTreeMap, HashSet};

use cam_core::extract::{Aliases, ReadOptions};
use cam_core::patterns::{PatternSet, Rule, RuleKind, path_segments};
use cam_core::scan::DiscoverOptions;
use cam_core::text::CODE_PAGES;
use cam_db::settings::ScanSettings;
use cam_db::{Database, Detail};
use cam_sheet::SheetOptions;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::select::{SearchableVec, SelectEvent, SelectState};
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, IndexPath, Sizable, WindowExt, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    App, AppContext, Context, Div, Entity, EventEmitter, FontWeight, InteractiveElement,
    IntoElement, ParentElement, PathPromptOptions, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window, div, px, transparent_black,
};

use super::rules::RuleRow;
use super::{AppSettings, DateFormat, Effect, OpenWith, Page, ThemeChoice};
use crate::live::{self, Connection};
use crate::ui::Line;

/// Saved settings, emitted by [`SettingsView`].
#[derive(Debug, Clone)]
pub struct SettingsSaved(pub AppSettings);

/// Make a tool sheet of the project selected in the main window with these
/// options (not saved yet), emitted by [`SettingsView`].
#[derive(Debug, Clone)]
pub struct MakeToolSheet(pub SheetOptions);

const AUTOMATIC_LETTERS: &str = "Automatic";

/// How many names of customers and machines are listed at first.
const NAMES_SHOWN: usize = 12;

pub(super) type Picker = Entity<SelectState<SearchableVec<String>>>;

/// What the pages show of the index.
struct IndexPreview {
    paths: Vec<String>,
    /// (project name, stored text).
    samples: Vec<(String, String)>,
    projects: usize,
    /// The values of each detail with their number of projects, the most
    /// frequent first; in [`Detail::ALL`] order.
    values: Vec<Vec<(String, usize)>>,
}

impl IndexPreview {
    fn load(db: &Database) -> Self {
        IndexPreview {
            paths: db.project_paths(5000).unwrap_or_default(),
            samples: db.field_samples(300).unwrap_or_default(),
            projects: db.statistics().unwrap_or_default().total_projects,
            values: Detail::ALL
                .iter()
                .map(|d| most_frequent_first(db.detail_counts(*d).unwrap_or_default()))
                .collect(),
        }
    }
}

fn most_frequent_first(mut values: Vec<(String, usize)>) -> Vec<(String, usize)> {
    values.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    values
}

/// The customers the rules in the dialog find in the indexed paths.
#[derive(Default)]
struct Customers {
    /// The rules they were found with.
    lines: Vec<String>,
    names: Vec<(String, usize)>,
}

impl Customers {
    fn find(lines: Vec<String>, paths: &[String]) -> Self {
        let (patterns, _) = PatternSet::parse(&lines);
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for name in paths.iter().filter_map(|p| patterns.customer_name(p)) {
            *counts.entry(name).or_default() += 1;
        }
        Customers {
            lines,
            names: most_frequent_first(counts.into_iter().collect()),
        }
    }
}

/// A name found in projects, and the one to show for it.
pub(super) struct NameRow {
    pub from: String,
    /// Empty: shown as it is.
    pub to: Entity<InputState>,
    /// It was renamed when the dialog opened, so it is listed even if no
    /// project has it now.
    stored: bool,
    _subscription: Subscription,
}

/// A running CAM system on the Opening page: how to reach it.
pub(super) struct ConnectionField {
    pub connection: Connection,
    pub input: Entity<InputState>,
    /// What "Test connection" found: whether it is well, and the text.
    pub status: Option<(bool, SharedString)>,
}

/// Parts of pages that are folded until they are needed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Fold {
    Scanning,
    Rules(Detail),
    Connection,
    Template,
}

#[expect(clippy::struct_excessive_bools, reason = "a tick box each")]
pub struct SettingsView {
    page: Page,
    open_folds: HashSet<Fold>,
    preview: IndexPreview,
    /// The values the dialog opened with.
    before: Option<AppSettings>,
    // Folders
    pub(super) roots: Vec<String>,
    pub(super) archives: bool,
    pub(super) folders: bool,
    /// Extensions of other files that are projects.
    pub(super) files: Entity<InputState>,
    pub(super) exclude: Vec<String>,
    pub(super) exclude_input: Entity<InputState>,
    pub(super) max_depth: Entity<InputState>,
    pub(super) threads: Entity<InputState>,
    pub(super) on_startup: bool,
    pub(super) prune: bool,
    pub(super) watch: bool,
    // Project details
    pub(super) detail: Detail,
    /// The tab of programs and tools is shown instead of a detail.
    pub(super) reading: bool,
    pub(super) programs: Entity<InputState>,
    pub(super) tool_words: Entity<InputState>,
    pub(super) code_page: Option<u16>,
    pub(super) letters_picker: Option<Picker>,
    /// The rules of each detail, in [`Detail::ALL`] order.
    rules: Vec<Vec<RuleRow>>,
    pub(super) sample_path: Entity<InputState>,
    pub(super) path_picker: Option<Picker>,
    pub(super) sample_text: Entity<TextareaState>,
    pub(super) text_picker: Option<Picker>,
    customers: Customers,
    /// Machines as the projects name them, before the saved renames.
    machines: Vec<(String, usize)>,
    customer_names: Vec<NameRow>,
    machine_names: Vec<NameRow>,
    pub(super) all_names: bool,
    // Appearance
    pub(super) theme: ThemeChoice,
    pub(super) date_format: DateFormat,
    pub(super) hidden_columns: Vec<String>,
    // Opening projects
    pub(super) open_with: OpenWith,
    pub(super) connections: Vec<ConnectionField>,
    pub(super) program: Entity<InputState>,
    pub(super) arguments: Entity<InputState>,
    pub(super) show_open_project: bool,
    // Tool sheet
    pub(super) sheet: SheetOptions,
    pub(super) sheet_shop: Entity<InputState>,
    pub(super) sheet_title: Entity<InputState>,
    /// What the boxes to sign are for, separated by commas.
    pub(super) sheet_signers: Entity<InputState>,
    pub(super) sheet_template: Entity<InputState>,
    pub(super) sheet_folder: Entity<InputState>,
    /// The browser that prints sheets to PDF, if any.
    pub(super) sheet_browser: Option<std::path::PathBuf>,
    // Machines: what the forms offer, separated by commas
    pub(super) machine_kinds: Entity<InputState>,
    pub(super) setup_modes: Entity<InputState>,
    pub(super) machine_connections: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<SettingsSaved> for SettingsView {}
impl EventEmitter<MakeToolSheet> for SettingsView {}

/// Re-render on every edit.
pub(super) fn watch<T: EventEmitter<InputEvent>>(
    entity: &Entity<T>,
    cx: &mut Context<SettingsView>,
) -> Subscription {
    cx.subscribe(entity, |_, _, _: &InputEvent, cx| cx.notify())
}

/// The words of a list typed into `input`, each once. `.nc` and `*.nc` mean
/// `nc`.
fn words(input: &Entity<InputState>, cx: &App) -> Vec<String> {
    let text = input.read(cx).value().to_string();
    let mut words: Vec<String> = Vec::new();
    for word in text.split(|c: char| c.is_whitespace() || matches!(c, ',' | ';')) {
        let word = word.trim_start_matches(['*', '.']);
        if !word.is_empty() && !words.iter().any(|w| w.eq_ignore_ascii_case(word)) {
            words.push(word.to_string());
        }
    }
    words
}

fn extensions(input: &Entity<InputState>, cx: &App) -> Vec<String> {
    let words = words(input, cx);
    words.iter().map(|w| w.to_lowercase()).collect()
}

pub(super) fn text_input(
    value: String,
    placeholder: &str,
    window: &mut Window,
    cx: &mut Context<SettingsView>,
) -> Entity<InputState> {
    let placeholder = placeholder.to_string();
    cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(placeholder)
            .default_value(value)
    })
}

/// A searchable list of `items`, the one at `selected` chosen; none without
/// items.
fn picker(
    items: Vec<String>,
    selected: usize,
    chosen: fn(&mut SettingsView, &str, &mut Window, &mut Context<SettingsView>),
    subscriptions: &mut Vec<Subscription>,
    window: &mut Window,
    cx: &mut Context<SettingsView>,
) -> Option<Picker> {
    if items.is_empty() {
        return None;
    }
    let selected = Some(IndexPath::new(selected));
    let picker = cx.new(|cx| {
        SelectState::new(SearchableVec::new(items), selected, window, cx).searchable(true)
    });
    subscriptions.push(cx.subscribe_in(
        &picker,
        window,
        move |this, _, event: &SelectEvent<SearchableVec<String>>, window, cx| {
            if let SelectEvent::Confirm(Some(item)) = event {
                chosen(this, item, window, cx);
                cx.notify();
            }
        },
    ));
    Some(picker)
}

/// Machines as the projects name them: the index has the new names of those
/// renamed by `aliases`.
fn machines_found(
    indexed: &[(String, usize)],
    aliases: &[(String, String)],
) -> Vec<(String, usize)> {
    let count = |name: &str| {
        indexed
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map_or(0, |(_, count)| *count)
    };
    let mut found: Vec<(String, usize)> = aliases
        .iter()
        .map(|(from, to)| (from.clone(), count(from) + count(to)))
        .collect();
    for (name, count) in indexed {
        let renamed = |(from, to): &(String, String)| {
            from.eq_ignore_ascii_case(name) || to.eq_ignore_ascii_case(name)
        };
        if !aliases.iter().any(renamed) {
            found.push((name.clone(), *count));
        }
    }
    most_frequent_first(found)
}

/// Ask the user for a folder or a file and put its path into `input`.
pub(super) fn browse(
    folder: bool,
    input: Entity<InputState>,
    window: &mut Window,
    cx: &mut Context<SettingsView>,
) {
    let picked = cx.prompt_for_paths(PathPromptOptions {
        files: !folder,
        directories: folder,
        multiple: false,
        prompt: Some("Choose".into()),
    });
    cx.spawn_in(window, async move |this, cx| {
        let Ok(Ok(Some(paths))) = picked.await else {
            return;
        };
        let Some(path) = paths.first().map(|p| p.display().to_string()) else {
            return;
        };
        let _ = this.update_in(cx, |_, window, cx| {
            input.update(cx, |i, cx| i.set_value(path, window, cx));
            cx.notify();
        });
    })
    .detach();
}

impl SettingsView {
    #[expect(
        clippy::too_many_lines,
        reason = "a line or two for every setting, and no steps to tell apart"
    )]
    pub fn new(
        current: &AppSettings,
        db: &Database,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        const EXAMPLE: &str = r"D:\Jobs\Customer\Part\part.prz";
        let preview = IndexPreview::load(db);
        let sample = preview.paths.first().cloned();
        let sample_path = text_input(
            sample.unwrap_or_else(|| EXAMPLE.to_string()),
            EXAMPLE,
            window,
            cx,
        );
        let exclude_input = text_input(String::new(), "Name, e.g. *backup*", window, cx);
        let depth = current.scan.discover.max_depth.map(|d| d.to_string());
        let max_depth = text_input(depth.unwrap_or_default(), "no limit", window, cx);
        let threads = match current.scan.threads {
            0 => String::new(),
            n => n.to_string(),
        };
        let threads = text_input(threads, "automatic", window, cx);
        let connections: Vec<ConnectionField> = live::connections(current)
            .into_iter()
            .map(|connection| ConnectionField {
                input: text_input(
                    connection.to.clone(),
                    connection.live.default_connection(),
                    window,
                    cx,
                ),
                connection,
                status: None,
            })
            .collect();
        let program = text_input(
            current.open_program.clone(),
            r"C:\Program Files\SolidCAM2024\SolidCAM.exe",
            window,
            cx,
        );
        let arguments = text_input(current.open_arguments.clone(), "\"{path}\"", window, cx);
        let sheet = &current.tool_sheet;
        let sheet_shop = text_input(sheet.shop.clone(), "Shop name", window, cx);
        let sheet_title = text_input(sheet.title.clone(), "Tool sheet", window, cx);
        let sheet_signers = text_input(sheet.signers.join(", "), "Programmer, Date", window, cx);
        let files = text_input(
            current.scan.discover.files.join(", "),
            "nc, dxf, pdf",
            window,
            cx,
        );
        let programs = text_input(
            current.read.programs.join(", "),
            &ReadOptions::usual_programs().join(", "),
            window,
            cx,
        );
        let tool_words = text_input(
            current.read.tool_words.join(", "),
            "KEGEL, CONE",
            window,
            cx,
        );
        let sheet_template = text_input(sheet.template.clone(), "Built-in template", window, cx);
        let sheet_folder = text_input(
            sheet.folder.clone(),
            &cam_sheet::default_folder().display().to_string(),
            window,
            cx,
        );
        let machine_kinds = text_input(current.plan.kinds.join(", "), "None", window, cx);
        let setup_modes = text_input(current.plan.modes.join(", "), "None", window, cx);
        let machine_connections =
            text_input(current.plan.connections.join(", "), "None", window, cx);
        let first_text = preview
            .samples
            .first()
            .map_or_default(|(_, text)| text.clone());
        let sample_text = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(6)
                .placeholder("Paste text from a project file")
                .default_value(first_text)
        });

        let mut subscriptions: Vec<Subscription> =
            connections.iter().map(|f| watch(&f.input, cx)).collect();
        subscriptions.extend([
            watch(&sample_path, cx),
            watch(&max_depth, cx),
            watch(&threads, cx),
            watch(&program, cx),
            watch(&arguments, cx),
            watch(&sample_text, cx),
            watch(&sheet_shop, cx),
            watch(&sheet_title, cx),
            watch(&sheet_signers, cx),
            watch(&files, cx),
            watch(&programs, cx),
            watch(&tool_words, cx),
            watch(&sheet_template, cx),
            watch(&sheet_folder, cx),
            watch(&machine_kinds, cx),
            watch(&setup_modes, cx),
            watch(&machine_connections, cx),
            cx.subscribe_in(
                &exclude_input,
                window,
                |this, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.add_typed_exclusion(window, cx);
                    }
                },
            ),
        ]);
        let path_picker = picker(
            preview.paths.clone(),
            0,
            |this, path, window, cx| {
                let path = path.to_string();
                this.sample_path
                    .update(cx, |s, cx| s.set_value(path, window, cx));
            },
            &mut subscriptions,
            window,
            cx,
        );
        let text_picker = picker(
            preview.samples.iter().map(|(n, _)| n.clone()).collect(),
            0,
            |this, name, window, cx| {
                let text = this.preview.samples.iter().find(|(n, _)| n == name);
                if let Some(text) = text.map(|(_, text)| text.clone()) {
                    this.sample_text
                        .update(cx, |s, cx| s.set_value(text, window, cx));
                }
            },
            &mut subscriptions,
            window,
            cx,
        );

        let letters_picker = picker(
            std::iter::once(AUTOMATIC_LETTERS)
                .chain(CODE_PAGES.map(|(_, letters)| letters))
                .map(String::from)
                .collect(),
            CODE_PAGES
                .iter()
                .position(|(page, _)| Some(*page) == current.read.code_page)
                .map_or(0, |ix| ix + 1),
            |this, letters, _, _| {
                this.code_page = CODE_PAGES
                    .iter()
                    .find(|(_, l)| *l == letters)
                    .map(|(page, _)| *page);
            },
            &mut subscriptions,
            window,
            cx,
        );

        let machines = machines_found(
            &preview.values[Detail::Machine as usize],
            &current.machine_aliases,
        );
        let mut view = SettingsView {
            page: Page::Folders,
            open_folds: HashSet::new(),
            preview,
            before: None,
            roots: current.root_folders.clone(),
            archives: current.scan.discover.archives,
            folders: current.scan.discover.folders,
            files,
            exclude: current.scan.discover.exclude.clone(),
            exclude_input,
            max_depth,
            threads,
            on_startup: current.scan.on_startup,
            prune: current.scan.prune_missing,
            watch: current.scan.watch,
            detail: Detail::Customer,
            reading: false,
            programs,
            tool_words,
            code_page: current.read.code_page,
            letters_picker,
            rules: Detail::ALL.iter().map(|_| Vec::new()).collect(),
            sample_path,
            path_picker,
            sample_text,
            text_picker,
            customers: Customers::default(),
            machines,
            customer_names: Vec::new(),
            machine_names: Vec::new(),
            all_names: false,
            theme: current.theme,
            date_format: current.date_format,
            hidden_columns: current.hidden_columns.clone(),
            open_with: current.open_with,
            connections,
            program,
            arguments,
            show_open_project: current.show_open_project,
            sheet: current.tool_sheet.clone(),
            sheet_shop,
            sheet_title,
            sheet_signers,
            sheet_template,
            sheet_folder,
            sheet_browser: cam_sheet::browser(),
            machine_kinds,
            setup_modes,
            machine_connections,
            _subscriptions: subscriptions,
        };
        for detail in Detail::ALL {
            let lines = match detail {
                Detail::Customer => Some(&current.customer_patterns),
                _ => current.field_patterns.get(detail.key()),
            };
            for line in lines.into_iter().flatten() {
                view.add_rule(detail, &Rule::from_line(line), window, cx);
            }
        }
        for (detail, aliases) in [
            (Detail::Machine, &current.machine_aliases),
            (Detail::Customer, &current.customer_aliases),
        ] {
            for (from, to) in aliases {
                view.add_name(detail, from, to, window, cx);
            }
        }
        view.unfold_what_is_used(cx);
        view.before = view.values(cx).ok();
        view
    }

    /// Unfold the parts whose settings are not the usual ones: what a shop
    /// has set up is not hidden from it.
    fn unfold_what_is_used(&mut self, cx: &App) {
        let filled = |input: &Entity<InputState>| !input.read(cx).value().trim().is_empty();
        let mut open = HashSet::new();
        if filled(&self.max_depth) || filled(&self.threads) {
            open.insert(Fold::Scanning);
        }
        for detail in Detail::ALL {
            let plain = detail == Detail::Customer && self.is_one_folder(cx);
            if !self.rules(detail).is_empty() && !plain {
                open.insert(Fold::Rules(detail));
            }
        }
        let usual = |f: &ConnectionField| {
            f.input.read(cx).value().trim() == f.connection.live.default_connection()
        };
        if !self.connections.iter().all(usual) {
            open.insert(Fold::Connection);
        }
        if filled(&self.sheet_template) {
            open.insert(Fold::Template);
        }
        self.open_folds = open;
    }

    // ── Editing ────────────────────────────────────────────────────────────

    pub(super) fn rules(&self, detail: Detail) -> &Vec<RuleRow> {
        &self.rules[detail as usize]
    }

    pub(super) fn rules_mut(&mut self, detail: Detail) -> &mut Vec<RuleRow> {
        &mut self.rules[detail as usize]
    }

    /// Whether the customer comes from one folder of the path, or from
    /// nothing yet: all that most shops need.
    pub(super) fn is_one_folder(&self, cx: &App) -> bool {
        let rules = self.rules(Detail::Customer);
        let mut used = rules.iter().filter(|r| !r.is_blank(cx));
        let folder = used.next().is_none_or(|r| {
            matches!(
                r.kind,
                RuleKind::SegmentFromStart | RuleKind::SegmentFromEnd
            )
        });
        folder && used.next().is_none()
    }

    /// Take the customer from part `index` of the sample path. It takes the
    /// place of the folder chosen before; next to other rules it is one more.
    pub fn choose_folder(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let count = path_segments(&self.sample_path.read(cx).value()).len();
        if index >= count {
            return;
        }
        if self.is_one_folder(cx) {
            self.rules_mut(Detail::Customer).clear();
        }
        // Counted from the project, so that it holds when the folders move.
        let rule = Rule::new(RuleKind::SegmentFromEnd, (count - index).to_string());
        self.add_rule(Detail::Customer, &rule, window, cx);
    }

    pub(super) fn names(&self, detail: Detail) -> &Vec<NameRow> {
        match detail {
            Detail::Customer => &self.customer_names,
            _ => &self.machine_names,
        }
    }

    /// The values of `detail` as projects give them, before any renaming,
    /// with their number of projects.
    pub(super) fn found(&self, detail: Detail) -> &[(String, usize)] {
        match detail {
            Detail::Customer => &self.customers.names,
            Detail::Machine => &self.machines,
            _ => &self.preview.values[detail as usize],
        }
    }

    /// How many projects are indexed.
    pub(super) fn projects(&self) -> usize {
        self.preview.projects
    }

    pub(super) fn indexed_paths(&self) -> &[String] {
        &self.preview.paths
    }

    fn add_name(
        &mut self,
        detail: Detail,
        from: &str,
        to: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = text_input(to.to_string(), from, window, cx);
        let row = NameRow {
            from: from.to_string(),
            _subscription: watch(&input, cx),
            to: input,
            stored: !to.is_empty(),
        };
        match detail {
            Detail::Customer => self.customer_names.push(row),
            _ => self.machine_names.push(row),
        }
    }

    /// The names to list, and how many more there are: the most frequent
    /// ones, those renamed, and renamed ones no project has now.
    pub(super) fn listed_names(&self, detail: Detail, cx: &App) -> (Vec<(String, usize)>, usize) {
        let rows = self.names(detail);
        let found = self.found(detail);
        let has_name = |row: &NameRow| !row.to.read(cx).value().trim().is_empty();
        let renamed = |name: &str| {
            rows.iter()
                .any(|r| r.from.eq_ignore_ascii_case(name) && has_name(r))
        };
        let limit = if self.all_names {
            usize::MAX
        } else {
            NAMES_SHOWN
        };
        let (mut listed, mut more) = (Vec::new(), 0);
        for (ix, (name, count)) in found.iter().enumerate() {
            if ix < limit || renamed(name) {
                listed.push((name.clone(), *count));
            } else {
                more += 1;
            }
        }
        for row in rows {
            let known = found.iter().any(|(n, _)| n.eq_ignore_ascii_case(&row.from));
            if !known && (row.stored || has_name(row)) {
                listed.push((row.from.clone(), 0));
            }
        }
        (listed, more)
    }

    /// Bring the names in line with the rules: find the customers again when
    /// a rule changed, and give every listed name its field.
    fn sync_names(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lines = self.lines(Detail::Customer, cx);
        if self.customers.lines != lines {
            self.customers = Customers::find(lines, &self.preview.paths);
        }
        for detail in [Detail::Customer, Detail::Machine] {
            for (name, _) in self.listed_names(detail, cx).0 {
                let known = |r: &NameRow| r.from.eq_ignore_ascii_case(&name);
                if !self.names(detail).iter().any(known) {
                    self.add_name(detail, &name, "", window, cx);
                }
            }
        }
    }

    /// The names that were given another one.
    pub(super) fn aliases(&self, detail: Detail, cx: &App) -> Vec<(String, String)> {
        self.names(detail)
            .iter()
            .map(|row| {
                let to = row.to.read(cx).value().trim().to_string();
                (row.from.trim().to_string(), to)
            })
            .filter(|(from, to)| !to.is_empty() && from != to)
            .collect()
    }

    /// The customer of the project at `path`, by the rules and names in the
    /// dialog.
    pub(super) fn customer_of(&self, path: &str, cx: &App) -> Option<String> {
        let (patterns, _) = PatternSet::parse(&self.lines(Detail::Customer, cx));
        let name = patterns.customer_name(path)?;
        let aliases = Aliases::new(self.aliases(Detail::Customer, cx));
        Some(aliases.apply(&name).to_string())
    }

    pub fn show_page(&mut self, page: Page, cx: &mut Context<Self>) {
        self.page = page;
        cx.notify();
    }

    /// Show how `detail` is found, its rules unfolded: the way in from
    /// "Set up a rule…".
    pub fn show_detail(&mut self, detail: Detail, cx: &mut Context<Self>) {
        self.page = Page::Details;
        self.detail = detail;
        self.reading = false;
        // A customer is chosen by a click on its folder, without rules.
        if detail != Detail::Customer {
            self.open_folds.insert(Fold::Rules(detail));
        }
        cx.notify();
    }

    // ── Values ─────────────────────────────────────────────────────────────

    pub(super) fn lines(&self, detail: Detail, cx: &App) -> Vec<String> {
        self.rules(detail)
            .iter()
            .filter(|row| !row.is_blank(cx))
            .map(|row| row.rule(cx).to_line())
            .collect()
    }

    /// How project files are read, as edited.
    fn read_options(&self, cx: &App) -> ReadOptions {
        let programs = extensions(&self.programs, cx);
        ReadOptions {
            programs: if programs.is_empty() {
                ReadOptions::usual_programs()
            } else {
                programs
            },
            tool_words: words(&self.tool_words, cx),
            code_page: self.code_page,
        }
    }

    /// The settings in the dialog, or why they cannot be saved yet.
    pub fn values(&self, cx: &App) -> Result<AppSettings, String> {
        let number = |input: &Entity<InputState>, what: &str, max: usize| {
            let text = input.read(cx).value();
            let text = text.trim();
            if text.is_empty() {
                return Ok(0);
            }
            text.parse::<usize>()
                .ok()
                .filter(|n| *n <= max)
                .ok_or_else(|| format!("Folders: {what} must be a number from 0 to {max}"))
        };
        let max_depth = number(&self.max_depth, "Levels to search", 100)?;
        let threads = number(&self.threads, "Projects read at once", 64)?;
        for detail in Detail::ALL {
            for (n, row) in self.rules(detail).iter().enumerate() {
                if !row.is_blank(cx)
                    && let Some(problem) = row.rule(cx).problem()
                {
                    let name = super::details::label(detail);
                    return Err(format!("{name}, rule {}: {problem}", n + 1));
                }
            }
        }
        if self.open_with == OpenWith::Program && self.program.read(cx).value().trim().is_empty() {
            return Err("Opening projects: choose the program".to_string());
        }
        let tool_sheet = self.sheet_options(cx);
        if !tool_sheet.template.is_empty() && !std::path::Path::new(&tool_sheet.template).is_file()
        {
            return Err("Tool sheet: the template file does not exist".to_string());
        }
        Ok(AppSettings {
            theme: self.theme,
            date_format: self.date_format,
            hidden_columns: self.hidden_columns.clone(),
            root_folders: self.roots.clone(),
            scan: ScanSettings {
                discover: DiscoverOptions {
                    exclude: self.exclude.clone(),
                    max_depth: (max_depth > 0).then_some(max_depth),
                    archives: self.archives,
                    folders: self.folders,
                    files: extensions(&self.files, cx),
                },
                threads,
                prune_missing: self.prune,
                on_startup: self.on_startup,
                watch: self.watch,
            },
            customer_patterns: self.lines(Detail::Customer, cx),
            field_patterns: Detail::ALL
                .into_iter()
                .filter(|d| *d != Detail::Customer)
                .map(|d| (d.key().to_string(), self.lines(d, cx)))
                .filter(|(_, lines)| !lines.is_empty())
                .collect(),
            read: self.read_options(cx),
            machine_aliases: self.aliases(Detail::Machine, cx),
            customer_aliases: self.aliases(Detail::Customer, cx),
            open_with: self.open_with,
            connections: self
                .connections
                .iter()
                .map(|f| {
                    (
                        f.connection.adapter.id().to_string(),
                        f.input.read(cx).value().trim().to_string(),
                    )
                })
                .collect(),
            open_program: self.program.read(cx).value().trim().to_string(),
            open_arguments: self.arguments.read(cx).value().trim().to_string(),
            tool_sheet,
            plan: self.plan_options(cx),
            show_open_project: self.show_open_project,
        })
    }

    pub fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Ok(settings) = self.values(cx) {
            cx.emit(SettingsSaved(settings));
            window.close_dialog(cx);
        }
    }

    // ── Rendering ──────────────────────────────────────────────────────────

    /// A small note under a control.
    pub(super) fn note(text: impl Into<SharedString>, cx: &App) -> Div {
        crate::ui::note(text, cx)
    }

    /// See [`Line`].
    pub(super) fn line(label: impl Into<SharedString>) -> Line {
        Line::new(label)
    }

    /// A checkbox, with a note under its label.
    pub(super) fn check(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        checked: bool,
        note: Option<&'static str>,
        set: impl Fn(&mut Self, bool) + 'static,
        cx: &mut Context<Self>,
    ) -> Div {
        v_flex()
            .gap_1()
            .child(
                Checkbox::new(id.into())
                    .label(label.into())
                    .checked(checked)
                    .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                        set(this, *checked);
                        cx.notify();
                    })),
            )
            .when_some(note, |d, note| d.child(Self::note(note, cx).pl_6()))
    }

    pub(super) fn is_open(&self, fold: Fold) -> bool {
        self.open_folds.contains(&fold)
    }

    /// The button that unfolds `fold`.
    pub(super) fn fold_button(
        &self,
        fold: Fold,
        label: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> Div {
        let icon = if self.is_open(fold) {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        };
        h_flex().ml(px(-8.)).child(
            Button::new(SharedString::from(format!("fold-{fold:?}")))
                .icon(Icon::new(icon))
                .label(label.into())
                .ghost()
                .small()
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.open_folds.remove(&fold) {
                        this.open_folds.insert(fold);
                    }
                    cx.notify();
                })),
        )
    }

    fn render_nav(&self, new: Option<&AppSettings>, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let (muted, chosen, ring) = (theme.muted_foreground, theme.secondary, theme.ring);
        let systems = live::adapters()
            .map(|(adapter, _)| adapter.name())
            .collect::<Vec<_>>()
            .join(", ");
        let items = Page::ALL.map(|page| {
            let (icon, title, about): (IconName, &str, SharedString) = match page {
                Page::Folders => (
                    IconName::FolderSearch,
                    "Folders",
                    "Where to find projects".into(),
                ),
                Page::Details => (
                    IconName::Tags,
                    "Project details",
                    "Customer, machine, material".into(),
                ),
                Page::Appearance => (
                    IconName::Columns2,
                    "Appearance",
                    "Theme, dates, columns".into(),
                ),
                Page::Opening => (
                    IconName::ExternalLink,
                    "Opening projects",
                    match systems.as_str() {
                        "" => "Which program opens them".into(),
                        systems => format!("{systems} or another program").into(),
                    },
                ),
                Page::ToolSheet => (
                    IconName::ClipboardList,
                    "Tool sheet",
                    "Contents, folder, template".into(),
                ),
                Page::Machines => (
                    IconName::Factory,
                    "Machines",
                    "What their forms offer".into(),
                ),
            };
            let changed = self
                .before
                .as_ref()
                .zip(new)
                .is_some_and(|(before, new)| page.changed(before, new));
            h_flex()
                .id(title)
                .items_start()
                .gap_3()
                .px_3()
                .py_2()
                .rounded_md()
                .cursor_pointer()
                // The first stop of the keyboard, so that the dialog does not
                // open with the focus on a button that removes something.
                .tab_index(0)
                .border_1()
                .border_color(transparent_black())
                .focus_visible(|s| s.border_color(ring))
                .when(self.page == page, |d| d.bg(chosen))
                .hover(|s| s.bg(chosen))
                .child(div().mt_0p5().child(Icon::new(icon).small()))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title))
                        .child(div().text_xs().text_color(muted).child(about)),
                )
                // Changed here and not saved yet.
                .when(changed, |d| {
                    d.child(
                        div()
                            .mt_1p5()
                            .size(px(7.))
                            .flex_none()
                            .rounded_full()
                            .bg(crate::ui::accent()),
                    )
                })
                .on_click(cx.listener(move |this, _, _, cx| this.show_page(page, cx)))
        });
        v_flex()
            .w(px(250.))
            .h_full()
            .flex_none()
            .gap_1()
            .pr_4()
            .border_r_1()
            .border_color(cx.theme().border)
            .children(items)
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.page == Page::Details {
            self.sync_names(window, cx);
        }
        let page = match self.page {
            Page::Folders => self.render_folders(cx).into_any_element(),
            Page::Details => self.render_details(cx).into_any_element(),
            Page::Appearance => self.render_appearance(cx).into_any_element(),
            Page::Opening => self.render_opening(cx).into_any_element(),
            Page::ToolSheet => self.render_sheet(cx).into_any_element(),
            Page::Machines => self.render_machines(cx).into_any_element(),
        };
        let values = self.values(cx);
        let changed = match (&self.before, &values) {
            (Some(before), Ok(new)) => Page::ALL.iter().any(|p| p.changed(before, new)),
            _ => true,
        };
        let status = match (&self.before, &values) {
            (_, Err(problem)) => problem.clone(),
            (Some(before), Ok(new)) if changed => Effect::of(before, new).describe().to_string(),
            _ => String::new(),
        };
        let wrong = values.is_err();
        let nav = self.render_nav(values.as_ref().ok(), cx);
        // As tall as the window allows; what does not fit scrolls.
        let height = (window.viewport_size().height * 0.9 - px(140.)).clamp(px(260.), px(600.));
        v_flex()
            .gap_3()
            .child(
                h_flex().items_start().gap_6().h(height).child(nav).child(
                    div().flex_1().min_w_0().h_full().child(
                        div()
                            .id(SharedString::from(format!("settings-{:?}", self.page)))
                            .size_full()
                            // Room for the focus ring of the controls.
                            .pt_1()
                            .pl_1()
                            .pr_5()
                            .pb_4()
                            .child(page)
                            .overflow_y_scrollbar(),
                    ),
                ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .pt_3()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .text_color(if wrong {
                                cx.theme().danger
                            } else {
                                cx.theme().muted_foreground
                            })
                            .child(status),
                    )
                    .child(
                        Button::new("settings-cancel")
                            .label(if changed { "Cancel" } else { "Close" })
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("settings-save")
                            .label("Save")
                            .primary()
                            .disabled(wrong || !changed)
                            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                    ),
            )
    }
}

// ── What the smoke script needs ────────────────────────────────────────────

#[cfg(debug_assertions)]
impl SettingsView {
    pub fn place(&self) -> (Page, Detail) {
        (self.page, self.detail)
    }

    /// Type the extensions of other files to look for.
    pub fn type_files(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.files.update(cx, |input, cx| {
            input.set_value(text.to_string(), window, cx);
        });
    }

    /// Type something in the lists of the Machines page, unsaved.
    pub fn type_kinds(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.machine_kinds.update(cx, |input, cx| {
            input.set_value("Router, Lathe", window, cx);
            input.focus(window, cx);
        });
    }

    /// Show how project files are read, `.mpf` files as programs too.
    pub fn show_reading(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.page = Page::Details;
        self.reading = true;
        self.programs
            .update(cx, |p, cx| p.set_value("tap, .NC, *.mpf", window, cx));
        cx.notify();
    }

    /// Take the change of [`show_reading`](Self::show_reading) back.
    pub fn usual_programs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.programs
            .update(cx, |p, cx| p.set_value("", window, cx));
        cx.notify();
    }

    /// What Save would do now; `None` while something is wrong.
    pub fn effect(&self, cx: &App) -> Option<Effect> {
        let new = self.values(cx).ok()?;
        self.before.as_ref().map(|before| Effect::of(before, &new))
    }

    /// Show `from` as `to`.
    pub fn rename(
        &mut self,
        detail: Detail,
        from: &str,
        to: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let row = self.names(detail).iter().find(|r| r.from == from);
        match row.map(|r| r.to.clone()) {
            Some(input) => {
                let to = to.to_string();
                input.update(cx, |i, cx| i.set_value(to, window, cx));
            }
            None => self.add_name(detail, from, to, window, cx),
        }
        cx.notify();
    }

    pub fn set_display(
        &mut self,
        date_format: DateFormat,
        hidden: &[&str],
        cx: &mut Context<Self>,
    ) {
        self.date_format = date_format;
        self.hidden_columns = hidden.iter().map(ToString::to_string).collect();
        cx.notify();
    }

    /// Choose "Another program" (`Some`) or the Windows default (`None`).
    pub fn set_program(
        &mut self,
        program: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match program {
            Some(path) => {
                self.open_with = OpenWith::Program;
                let path = path.to_string();
                self.program
                    .update(cx, |p, cx| p.set_value(path, window, cx));
            }
            None => self.open_with = OpenWith::System,
        }
        cx.notify();
    }

    /// Choose the CAM system and test the connection of each.
    pub fn use_cam_systems(&mut self, cx: &mut Context<Self>) {
        self.open_with = OpenWith::CamSystem;
        for ix in 0..self.connections.len() {
            self.test_connection(ix, cx);
        }
    }

    /// What the connection tests found: the system and the answer, `None`
    /// while one is under way.
    pub fn connection_answers(&self) -> Option<Vec<(&'static str, String)>> {
        self.connections
            .iter()
            .map(|f| {
                let (_, text) = f.status.as_ref()?;
                (text != super::opening::CONNECTING)
                    .then(|| (f.connection.adapter.name(), text.to_string()))
            })
            .collect()
    }

    pub fn set_prune(&mut self, prune: bool, cx: &mut Context<Self>) {
        self.prune = prune;
        cx.notify();
    }

    pub fn sample_segments(&self, cx: &App) -> usize {
        path_segments(&self.sample_path.read(cx).value()).len()
    }

    /// The customer rules, and how many projects they name.
    pub fn customers(&self, cx: &App) -> (Vec<String>, usize) {
        let named = self.found(Detail::Customer).iter().map(|(_, n)| n).sum();
        (self.lines(Detail::Customer, cx), named)
    }
}

#[cfg(test)]
mod tests {
    use super::{Customers, machines_found};

    /// The index holds the new name of a renamed machine; the list goes by
    /// the name its projects give.
    #[test]
    fn machines_go_by_their_own_names() {
        let indexed = [("Mill 2".to_string(), 3), ("DOOSAN".to_string(), 5)];
        let aliases = [("HAAS 5X", "Mill 2"), ("OKUMA", "Lathe")]
            .map(|(from, to)| (from.to_string(), to.to_string()));
        assert_eq!(
            machines_found(&indexed, &aliases),
            [
                ("DOOSAN".to_string(), 5),
                ("HAAS 5X".to_string(), 3),
                ("OKUMA".to_string(), 0)
            ]
        );
        assert_eq!(
            machines_found(&indexed, &[]),
            [("DOOSAN".to_string(), 5), ("Mill 2".to_string(), 3)]
        );
    }

    #[test]
    fn customers_are_counted_by_the_rules() {
        let paths = [r"D:\Jobs\acme\a.prz", r"D:\Jobs\acme\b.prz", r"D:\a.prz"].map(String::from);
        let found = Customers::find(vec!["after:Jobs".into()], &paths);
        assert_eq!(found.names, [("Acme".to_string(), 2)]);
        assert_eq!(Customers::find(Vec::new(), &paths).names.len(), 0);
    }
}
