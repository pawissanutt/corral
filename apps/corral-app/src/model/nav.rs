//! The four places, their pages and overlays shared by every shell.

use std::collections::BTreeMap;

use crate::model::live::{Live, Route, Selection};
use crate::model::settings::editor::Part;
use crate::model::system::View;

mod settings;
pub use settings::{SettingsGroup, SettingsSection};

/// Phone floating action label for the Ask composer.
pub const ASK_LABEL: &str = "Ask";
/// Desktop sidebar prompt for the command palette.
pub const PALETTE_HINT: &str = "Go to…";
/// Compact terminal palette launcher label.
pub const PALETTE_LABEL: &str = "Go to";
/// The sidebar's name in the terminal key line, after its Ctrl+B cap.
pub const SIDEBAR_LABEL: &str = "Sidebar";
/// Global Ask shortcut displayed by shell chrome.
pub const ASK_KEY: &str = "/";
/// Global palette shortcut displayed by shell chrome.
pub const PALETTE_KEY: &str = "Ctrl K";
/// Device identity prefix in the desktop sidebar footer.
pub const THIS_DEVICE: &str = "This device";
/// Command attribution prefix in the desktop sidebar footer.
pub const SIGNS_AS: &str = "Actions sign as";

/// Label of the phone's floating Ask button.
pub const ASK_BUTTON: &str = "Ask";
/// Accessible action name of the phone's floating Ask button.
pub const ASK_BUTTON_LABEL: &str = "Ask (opens the composer)";
/// Accessible label of the phone large-title palette search button.
pub const SEARCH_LABEL: &str = "Search";

/// A page the navigation opens directly: the places' own pages and Settings. Activity and
/// Insight have several pages; every other place has one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Destination {
    /// What waits on the owner, then what is working.
    Home,
    /// Every task, grouped by status.
    Tasks,
    /// Every session, grouped by state.
    Sessions,
    /// Activity › Inbox: what someone brought to the owner's attention, and its outcome.
    Inbox,
    /// Activity › Feed: what changed.
    Feed,
    /// Activity › Timeline.
    Timeline,
    /// Activity › Usage.
    Usage,
    /// Activity › Artifacts: the finder over every task's artifacts.
    Artifacts,
    /// Activity › Host performance: the machine running corrald, host-wide.
    Host,
    /// Insight › Structure: the map of one project's packages, modules, files and definitions.
    Structure,
    /// Insight › Runtime: what starts, runs and builds what.
    Runtime,
    /// Insight › Data: the types the project stores and sends.
    Data,
    /// Insight › Lenses: the project's checked state and sequence diagrams.
    Lenses,
    /// Insight › Documents: the project's owner-curated library of folders and documents.
    Documents,
    /// Insight › Git history: one project's commit graph on a ref, read-only.
    History,
    /// Insight › Files: one project's tree at one exact version, read-only.
    Files,
    /// Settings.
    Settings,
}

impl Destination {
    /// Destinations in navigation order.
    pub const ALL: [Destination; 17] = [
        Self::Home,
        Self::Tasks,
        Self::Sessions,
        Self::Inbox,
        Self::Feed,
        Self::Timeline,
        Self::Usage,
        Self::Artifacts,
        Self::Host,
        Self::Structure,
        Self::Runtime,
        Self::Data,
        Self::Lenses,
        Self::Documents,
        Self::History,
        Self::Files,
        Self::Settings,
    ];
    /// Activity's pages, in the order the sidebar lists them: the owner's Inbox first.
    pub const ACTIVITY: [Destination; 6] = [
        Self::Inbox,
        Self::Feed,
        Self::Timeline,
        Self::Usage,
        Self::Artifacts,
        Self::Host,
    ];
    /// Insight's pages, in the order the sidebar lists them: the System map's four views, then
    /// Documents, Git history and Files.
    pub const INSIGHT: [Destination; 7] = [
        Self::Structure,
        Self::Runtime,
        Self::Data,
        Self::Lenses,
        Self::Documents,
        Self::History,
        Self::Files,
    ];
    /// The display label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Home => "Home",
            Self::Tasks => "Tasks",
            Self::Sessions => "Sessions",
            Self::Inbox => "Inbox",
            Self::Feed => "Feed",
            Self::Timeline => "Timeline",
            Self::Usage => "Usage",
            Self::Artifacts => "Artifacts",
            Self::Host => "Host performance",
            Self::Structure => "Structure",
            Self::Runtime => "Runtime",
            Self::Data => "Data",
            Self::Lenses => "Lenses",
            Self::Documents => "Documents",
            Self::History => "Git history",
            Self::Files => "Files",
            Self::Settings => "Settings",
        }
    }
    /// The storage and identifier slug.
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::Tasks => "tasks",
            Self::Sessions => "sessions",
            Self::Inbox => "inbox",
            Self::Feed => "feed",
            Self::Timeline => "timeline",
            Self::Usage => "usage",
            Self::Artifacts => "artifacts",
            Self::Host => "host",
            Self::Structure => "structure",
            Self::Runtime => "runtime",
            Self::Data => "data",
            Self::Lenses => "lenses",
            Self::Documents => "documents",
            Self::History => "history",
            Self::Files => "files",
            Self::Settings => "settings",
        }
    }
    /// Finds a destination by its slug. The former destinations' slugs open their new homes
    /// (Activity's former System page Insight › Structure), so a stored destination or an old
    /// link still lands somewhere.
    pub fn from_slug(slug: &str) -> Option<Destination> {
        match slug {
            "system" => Some(Self::Structure),
            "now" => Some(Self::Home),
            "plans" | "review" => Some(Self::Tasks),
            "agents" | "builds" => Some(Self::Sessions),
            "changes" | "activity" => Some(Self::Feed),
            _ => Self::ALL.into_iter().find(|item| item.slug() == slug),
        }
    }
    /// The place the page belongs to.
    pub const fn area(self) -> Area {
        match self {
            Self::Home => Area::Home,
            Self::Tasks => Area::Tasks,
            Self::Sessions => Area::Sessions,
            Self::Inbox
            | Self::Feed
            | Self::Timeline
            | Self::Usage
            | Self::Artifacts
            | Self::Host => Area::Activity,
            Self::Structure
            | Self::Runtime
            | Self::Data
            | Self::Lenses
            | Self::Documents
            | Self::History
            | Self::Files => Area::Insight,
            Self::Settings => Area::Settings,
        }
    }
    /// The System map's view an Insight page shows.
    pub const fn system_view(self) -> Option<View> {
        match self {
            Self::Structure => Some(View::Structure),
            Self::Runtime => Some(View::Runtime),
            Self::Data => Some(View::Data),
            Self::Lenses => Some(View::Lenses),
            _ => None,
        }
    }
    /// The Insight page that shows a System map view.
    pub const fn of_view(view: View) -> Destination {
        match view {
            View::Structure => Self::Structure,
            View::Runtime => Self::Runtime,
            View::Data => Self::Data,
            View::Lenses => Self::Lenses,
        }
    }
    /// The phone tab whose stack shows the page; none for Settings, which opens over the tab
    /// in view.
    pub const fn phone_tab(self) -> Option<PhoneTab> {
        match self.area() {
            Area::Home => Some(PhoneTab::Home),
            Area::Tasks => Some(PhoneTab::Tasks),
            Area::Sessions => Some(PhoneTab::Sessions),
            Area::Activity => Some(PhoneTab::Activity),
            Area::Insight => Some(PhoneTab::Insight),
            Area::Settings => None,
        }
    }
}

/// One of the five places, or Settings in its corner: what the sidebar lists at rest and a
/// place key opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Area {
    Home,
    Tasks,
    Sessions,
    /// Inbox, Feed, Timeline, Usage, Artifacts and Host performance.
    Activity,
    /// Structure, Runtime, Data, Lenses, Documents and Git history: one project's analysis.
    Insight,
    Settings,
}

impl Area {
    /// The five places in navigation order.
    pub const PLACES: [Area; 5] = [
        Self::Home,
        Self::Tasks,
        Self::Sessions,
        Self::Activity,
        Self::Insight,
    ];
    /// The places, then Settings.
    pub const ALL: [Area; 6] = [
        Self::Home,
        Self::Tasks,
        Self::Sessions,
        Self::Activity,
        Self::Insight,
        Self::Settings,
    ];
    /// The display label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Home => "Home",
            Self::Tasks => "Tasks",
            Self::Sessions => "Sessions",
            Self::Activity => "Activity",
            Self::Insight => "Insight",
            Self::Settings => "Settings",
        }
    }
    /// The identifier slug (`nav-<slug>`, `tab-<slug>`).
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::Tasks => "tasks",
            Self::Sessions => "sessions",
            Self::Activity => "activity",
            Self::Insight => "insight",
            Self::Settings => "settings",
        }
    }
    /// The place's keyboard shortcut.
    pub const fn key(self) -> char {
        match self {
            Self::Home => 'h',
            Self::Tasks => 't',
            Self::Sessions => 's',
            Self::Activity => 'a',
            // `m` for the map: the key the former System page had.
            Self::Insight => 'm',
            Self::Settings => ',',
        }
    }
    /// Finds a place by its key. The former destinations' keys that no place or list took
    /// over still open their new homes: `n` (Now) Home, `p` and `r` (Plans, Review) Tasks.
    pub fn from_key(key: char) -> Option<Area> {
        match key {
            'n' => Some(Self::Home),
            'p' | 'r' => Some(Self::Tasks),
            _ => Self::ALL.into_iter().find(|item| item.key() == key),
        }
    }
    /// The page whose count the place's row shows: Home's needs-you count.
    pub const fn counted(self) -> Option<Destination> {
        match self {
            Self::Home => Some(Destination::Home),
            _ => None,
        }
    }
}

/// Every key that opens a place or one of Activity's pages: the places' own (Insight's `m`),
/// the former destinations' (`n p r`), and Usage's and Artifacts' (`u f`).
pub const PLACE_KEYS: [&str; 11] = ["h", "t", "s", "a", ",", "n", "p", "r", "u", "f", "m"];

/// A tab of the task page. The page is the one place tabs stay: the diff needs the width.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TaskTab {
    #[default]
    Overview,
    Changes,
    History,
}

impl TaskTab {
    pub const ALL: [TaskTab; 3] = [Self::Overview, Self::Changes, Self::History];
    pub const fn label(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Changes => "Changes",
            Self::History => "History",
        }
    }
    /// The tab's address segment (`/task/<id>/<slug>`); its test id is `tab-task-<n>`.
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Overview => "overview",
            Self::Changes => "changes",
            Self::History => "history",
        }
    }
    pub fn from_slug(slug: &str) -> Option<TaskTab> {
        Self::ALL.into_iter().find(|tab| tab.slug() == slug)
    }
}

/// A phone navigation tab: one per place. Settings opens from the gear in the head.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PhoneTab {
    Home,
    Tasks,
    Sessions,
    /// The list of Activity's pages.
    Activity,
    /// The list of Insight's pages.
    Insight,
}
impl PhoneTab {
    /// Phone tabs in display order.
    pub const ALL: [PhoneTab; 5] = [
        Self::Home,
        Self::Tasks,
        Self::Sessions,
        Self::Activity,
        Self::Insight,
    ];
    /// The place the tab shows.
    pub const fn area(self) -> Area {
        match self {
            Self::Home => Area::Home,
            Self::Tasks => Area::Tasks,
            Self::Sessions => Area::Sessions,
            Self::Activity => Area::Activity,
            Self::Insight => Area::Insight,
        }
    }
    /// The display label.
    pub const fn label(self) -> &'static str {
        self.area().label()
    }
    /// The identifier slug.
    pub const fn slug(self) -> &'static str {
        self.area().slug()
    }
    /// The tab's destination, if its root is one: Activity's and Insight's roots list their
    /// pages.
    pub const fn destination(self) -> Option<Destination> {
        match self {
            Self::Home => Some(Destination::Home),
            Self::Tasks => Some(Destination::Tasks),
            Self::Sessions => Some(Destination::Sessions),
            Self::Activity | Self::Insight => None,
        }
    }
}

/// An overlay above the current destination.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Overlay {
    /// The Ask composer.
    Ask,
    /// The command palette.
    Palette,
}
/// The selected appearance preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ThemeChoice {
    /// Follow the system appearance.
    System,
    /// Use the light appearance.
    Light,
    /// Use the dark appearance.
    Dark,
}
impl ThemeChoice {
    /// The display label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }
    /// The storage slug.
    pub const fn slug(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }
    /// Finds an appearance preference by its slug.
    pub fn from_slug(slug: &str) -> Option<ThemeChoice> {
        match slug {
            "system" => Some(Self::System),
            "light" => Some(Self::Light),
            "dark" => Some(Self::Dark),
            _ => None,
        }
    }
}
/// The desktop and terminal sidebar's wide-layout choice. A narrow window or grid always folds
/// the sidebar to its rail whatever the choice, so a choice made wide never crushes a narrow
/// layout; there the toggle opens the labels over the content for the moment instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SidebarPref {
    /// Labels while wide; the user has not chosen.
    #[default]
    Auto,
    /// Labels while wide, by choice.
    Expanded,
    /// The rail even while wide, by choice.
    Collapsed,
}
impl SidebarPref {
    /// The storage slug.
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Expanded => "expanded",
            Self::Collapsed => "collapsed",
        }
    }
    /// Finds a preference by its slug.
    pub fn from_slug(slug: &str) -> Option<SidebarPref> {
        [Self::Auto, Self::Expanded, Self::Collapsed]
            .into_iter()
            .find(|pref| pref.slug() == slug)
    }
    /// Whether the layout gives the sidebar only its rail at this width: always while narrow.
    pub const fn collapsed(self, narrow: bool) -> bool {
        narrow || matches!(self, Self::Collapsed)
    }
    /// The wide choice that flips what shows wide; it stays put for the return to wide when
    /// the toggle is used while narrow.
    pub const fn toggled(self, narrow: bool) -> SidebarPref {
        if narrow {
            self
        } else if self.collapsed(false) {
            Self::Expanded
        } else {
            Self::Collapsed
        }
    }
}
/// The app's presentation form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Form {
    /// Desktop and web presentation.
    Desktop,
    /// Phone presentation.
    Phone,
    /// Terminal presentation.
    Terminal,
}
impl Form {
    /// The initial destination for this form.
    pub const fn home(self) -> Destination {
        Destination::Home
    }
}

/// Navigation state shared across presentation forms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavState {
    /// The current destination.
    pub destination: Destination,
    /// The Activity page last shown, which the Activity place opens again.
    pub activity: Destination,
    /// The Insight page last shown, which the Insight place opens again.
    pub insight: Destination,
    /// The current settings section.
    pub settings: SettingsSection,
    /// The part of the current section that shows, for a section with several (Agents,
    /// Advanced); none for the phone's list of them, or where the section's last part shows.
    pub part: Option<Part>,
    /// The part each section with several showed last, which the section opens at again.
    pub parts: BTreeMap<SettingsSection, Part>,
    /// Counts explicit section-opening intents, including a repeated opening of the same section.
    pub section_opens: u32,
    /// Grows by one (wrapping) on every `go`, `go_settings` included, so a shell can tell a
    /// navigation to the destination it already shows from no change.
    pub goes: u32,
    /// Open overlays in oldest-first order.
    pub overlays: Vec<Overlay>,
    /// Open pages in oldest-first order: a task's page or a session's, on every form.
    pub pages: Vec<Route>,
    /// The tab the task page on top shows.
    pub task_tab: TaskTab,
    /// The live record selected in each domain.
    pub selection: Selection,
}
impl NavState {
    /// Creates navigation state at the form's home destination.
    pub fn new(form: Form) -> NavState {
        NavState {
            destination: form.home(),
            activity: Destination::Feed,
            insight: Destination::Structure,
            settings: SettingsSection::default(),
            part: None,
            parts: BTreeMap::new(),
            section_opens: 0,
            goes: 0,
            overlays: Vec::new(),
            pages: Vec::new(),
            task_tab: TaskTab::default(),
            selection: Selection::default(),
        }
    }
    /// Navigates to a destination and closes the palette.
    pub fn go(&mut self, destination: Destination) {
        self.goes = self.goes.wrapping_add(1);
        self.destination = destination;
        match destination.area() {
            Area::Activity => self.activity = destination,
            Area::Insight => self.insight = destination,
            _ => {}
        }
        self.pages.clear();
        self.close(Overlay::Palette);
    }
    /// The page a place opens: its own, or for Activity and Insight the page last shown there.
    pub const fn page_of(&self, area: Area) -> Destination {
        match area {
            Area::Home => Destination::Home,
            Area::Tasks => Destination::Tasks,
            Area::Sessions => Destination::Sessions,
            Area::Activity => self.activity,
            Area::Insight => self.insight,
            Area::Settings => Destination::Settings,
        }
    }
    /// The page a place key opens ([`PLACE_KEYS`]), from here.
    pub fn key_page(&self, key: char) -> Option<Destination> {
        match key {
            'u' => Some(Destination::Usage),
            'f' => Some(Destination::Artifacts),
            _ => Area::from_key(key).map(|area| self.page_of(area)),
        }
    }
    /// Navigates to a settings section and closes the palette. A section with several parts
    /// shows the one it showed last (the phone lists them first).
    pub fn go_settings(&mut self, section: SettingsSection) {
        self.go_settings_at(section, None);
    }
    /// Navigates to a settings section at one of its parts (none: the part it showed last, or
    /// on the phone the list of its parts) and closes the palette.
    pub fn go_settings_at(&mut self, section: SettingsSection, part: Option<Part>) {
        self.settings = section;
        self.part = part.filter(|part| part.section() == section);
        self.remember_part();
        self.section_opens = self.section_opens.wrapping_add(1);
        self.go(Destination::Settings);
    }
    /// Shows one part of a Workspace section: within the section shown, the part alone changes
    /// (a sub-tab, or the phone's push of it); from anywhere else its section opens at it.
    pub fn show_part(&mut self, part: Part) {
        let section = part.section();
        if self.destination == Destination::Settings
            && self.settings == section
            && self.pages.is_empty()
        {
            self.part = Some(part);
            self.remember_part();
        } else {
            self.go_settings_at(section, Some(part));
        }
    }
    /// The part of the Settings section in view that shows: the one asked for, else the one
    /// the section showed last, else its first; none for a section without parts (Overview, a
    /// device or access section).
    pub fn settings_part(&self) -> Option<Part> {
        let parts = Part::of(self.settings);
        self.part
            .filter(|part| parts.contains(part))
            .or_else(|| self.parts.get(&self.settings).copied())
            .or_else(|| parts.first().copied())
    }
    fn remember_part(&mut self) {
        if let Some(part) = self.part
            && Part::of(self.settings).len() > 1
        {
            self.parts.insert(self.settings, part);
        }
    }
    /// Selects a live record and pushes its page: a session's, or the task's for a task, a
    /// plan (a task with children) and a review candidate (a task in Review) alike.
    pub fn open_live(&mut self, live: Live) {
        self.selection.set(&live);
        let page = live.page();
        self.selection.set(&page);
        if matches!(page, Live::Task(_)) && self.live() != Some(&page) {
            self.task_tab = TaskTab::default();
        }
        self.open_route(Route::Live(page));
    }
    fn open_route(&mut self, route: Route) {
        self.destination = route.owner();
        self.close(Overlay::Palette);
        // A page opened from beside a file replaces the file: Back returns to the page under it.
        if matches!(self.pages.last(), Some(Route::File(_))) {
            self.pages.pop();
        }
        if self.pages.last() != Some(&route) {
            self.pages.push(route);
        }
    }
    /// Opens a project file over the page in view, which stays under it as it is: leaving the
    /// file returns there. A file already open gives way to this one, so Back still returns to
    /// the page it was opened from rather than to another version of the file.
    pub fn open_file(&mut self, target: crate::model::files::FileTarget) {
        self.close(Overlay::Palette);
        if matches!(self.pages.last(), Some(Route::File(_))) {
            self.pages.pop();
        }
        self.pages.push(Route::File(target));
    }
    /// Pushes Files over the page in view (the phone's Open file): Back returns to it.
    pub fn open_files_over(&mut self) {
        self.close(Overlay::Palette);
        if !matches!(self.pages.last(), Some(Route::Files { .. })) {
            let over = self.destination;
            self.pages.push(Route::Files { over });
        }
        self.destination = Destination::Files;
    }
    /// The file open over the page in view.
    pub fn file(&self) -> Option<&crate::model::files::FileTarget> {
        match self.pages.last() {
            Some(Route::File(target)) => Some(target),
            _ => None,
        }
    }
    /// Pops the top page; its owner remains selected when the stack becomes empty. Leaving a
    /// file keeps the destination it was opened over.
    pub fn back(&mut self) -> bool {
        let Some(route) = self.pages.pop() else {
            return false;
        };
        // A file belongs to the page under it: the first page that is not one names the place.
        let under = self
            .pages
            .iter()
            .rev()
            .find(|page| !matches!(page, Route::File(_)));
        if let Some(under) = under {
            self.destination = under.owner();
        } else if let Route::Files { over } = route {
            self.destination = over;
        } else if !matches!(route, Route::File(_)) {
            self.destination = route.owner();
        }
        true
    }
    /// The live record whose page is in view: the top page, or the one a file is open over.
    pub fn live(&self) -> Option<&Live> {
        let mut pages = self.pages.iter().rev();
        match pages.next()? {
            Route::Live(live) => Some(live),
            Route::File(_) => match pages.next()? {
                Route::Live(live) => Some(live),
                Route::File(_) | Route::Files { .. } => None,
            },
            Route::Files { .. } => None,
        }
    }
    /// Opens an overlay or moves it to the newest position.
    pub fn open(&mut self, overlay: Overlay) {
        self.close(overlay);
        self.overlays.push(overlay);
    }
    /// Closes an overlay if open.
    pub fn close(&mut self, overlay: Overlay) {
        self.overlays.retain(|open| *open != overlay);
    }
    /// Closes and returns the newest overlay.
    pub fn close_newest(&mut self) -> Option<Overlay> {
        self.overlays.pop()
    }
    /// Whether the overlay is open.
    pub fn is_open(&self, overlay: Overlay) -> bool {
        self.overlays.contains(&overlay)
    }
    /// Returns the newest open overlay.
    pub fn newest(&self) -> Option<Overlay> {
        self.overlays.last().copied()
    }
    /// Returns the newest open overlay other than `skip`.
    pub fn newest_but(&self, skip: Overlay) -> Option<Overlay> {
        self.overlays
            .iter()
            .rev()
            .copied()
            .find(|&overlay| overlay != skip)
    }
    /// Docked Ask can share the page's keys as long as it does not have focus.
    pub fn blocks_page_keys(&self, ask_beside_unfocused: bool) -> bool {
        self.overlays
            .iter()
            .any(|&overlay| overlay != Overlay::Ask || !ask_beside_unfocused)
    }

    /// Handles a place or Ask key unless an overlay is open.
    pub fn press_key(&mut self, key: char) -> bool {
        if self.blocks_page_keys(false) {
            return false;
        }
        if key == '/' {
            self.open(Overlay::Ask);
            true
        } else if let Some(destination) = self.key_page(key) {
            self.go(destination);
            true
        } else {
            false
        }
    }
}

/// Whether the workspace has the page. An assistant-only workspace has no board: it keeps
/// Home (its landing), Sessions, Activity › Usage and Host performance (the corrald host does
/// not depend on projects) and Settings, and the rest is left out rather than shown unavailable.
pub fn offers(feed: &crate::model::daemon::Feed, destination: Destination) -> bool {
    use crate::model::projects::WorkspaceMode;
    WorkspaceMode::of(feed) != WorkspaceMode::AssistantOnly
        || matches!(
            destination,
            Destination::Home
                | Destination::Sessions
                | Destination::Usage
                | Destination::Host
                | Destination::Settings
        )
}

/// The places the sidebar and the phone's tab bar list, in order.
pub fn places(feed: &crate::model::daemon::Feed) -> Vec<Area> {
    Area::PLACES
        .into_iter()
        .filter(|area| *area == Area::Activity || offers(feed, page_at_rest(*area)))
        .collect()
}

/// A place's pages in this workspace, in order: Activity's and Insight's; none for a place
/// whose row is its page.
pub fn area_pages(feed: &crate::model::daemon::Feed, area: Area) -> Vec<Destination> {
    let pages: &[Destination] = match area {
        Area::Activity => &Destination::ACTIVITY,
        Area::Insight => &Destination::INSIGHT,
        _ => &[],
    };
    pages
        .iter()
        .copied()
        .filter(|page| offers(feed, *page))
        .collect()
}

/// Activity's pages in this workspace, in order.
pub fn activity_pages(feed: &crate::model::daemon::Feed) -> Vec<Destination> {
    area_pages(feed, Area::Activity)
}

/// Every page this workspace has, in navigation order: what the palette lists.
pub fn destinations(feed: &crate::model::daemon::Feed) -> Vec<Destination> {
    Destination::ALL
        .into_iter()
        .filter(|page| offers(feed, *page))
        .collect()
}

/// The phone's tabs in this workspace.
pub fn phone_tabs(feed: &crate::model::daemon::Feed) -> Vec<PhoneTab> {
    let places = places(feed);
    PhoneTab::ALL
        .into_iter()
        .filter(|tab| places.contains(&tab.area()))
        .collect()
}

const fn page_at_rest(area: Area) -> Destination {
    match area {
        Area::Home => Destination::Home,
        Area::Tasks => Destination::Tasks,
        Area::Sessions => Destination::Sessions,
        Area::Activity => Destination::Feed,
        Area::Insight => Destination::Structure,
        Area::Settings => Destination::Settings,
    }
}

#[cfg(test)]
#[path = "nav_tests.rs"]
mod tests;
