//! Settings' sections, in three groups by scope: the workspace's engine (one draft of the
//! configuration set, saved together), this device, and who may reach the daemon.

/// A group of Settings sections, by what the sections change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SettingsGroup {
    /// The configuration set corrald runs the workspace by: one draft, one save bar.
    Workspace,
    /// Preferences kept on this device, each saved as it changes.
    Device,
    /// The devices paired with the daemon, and the daemon itself.
    Access,
}

impl SettingsGroup {
    /// The groups in navigation order.
    pub const ALL: [SettingsGroup; 3] = [Self::Workspace, Self::Device, Self::Access];

    /// The heading the navigation shows over the group's sections.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Workspace => "Workspace",
            Self::Device => "This device",
            Self::Access => "Access",
        }
    }

    /// The group's sections, in navigation order.
    pub fn sections(self) -> impl Iterator<Item = SettingsSection> {
        SettingsSection::ALL
            .into_iter()
            .filter(move |section| section.group() == self)
    }
}

/// A section of Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum SettingsSection {
    /// The workspace at a glance: what needs attention, who runs what. Where a device with no
    /// stored section opens.
    #[default]
    Overview,
    /// Who runs what, profiles, capability sets (`[configs.*]`), runtimes (harnesses) and task
    /// routing.
    Agents,
    /// The registered projects.
    Projects,
    /// Scheduled agent runs.
    Automations,
    /// `[extensions.*]`, with corrald's report on each.
    Extensions,
    /// Limits and board defaults, artifacts, and the files of the set as text.
    Advanced,
    /// How the app behaves on this device.
    General,
    /// The palettes, reading theme and phrases on this device.
    Appearance,
    /// Push notifications on this device.
    Notifications,
    /// How this device reaches corrald.
    Connection,
    /// Corral's guides, searched and read on this device.
    Help,
    /// The devices paired with the daemon.
    Devices,
    /// This daemon: its host, listener and workspace.
    Daemon,
}

impl SettingsSection {
    /// Settings sections in navigation order, group by group.
    pub const ALL: [SettingsSection; 13] = [
        Self::Overview,
        Self::Agents,
        Self::Projects,
        Self::Automations,
        Self::Extensions,
        Self::Advanced,
        Self::General,
        Self::Appearance,
        Self::Notifications,
        Self::Connection,
        Self::Help,
        Self::Devices,
        Self::Daemon,
    ];

    /// The display label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Agents => "Agents",
            Self::Projects => "Projects",
            Self::Automations => "Automations",
            Self::Extensions => "Extensions",
            Self::Advanced => "Advanced",
            Self::General => "General",
            Self::Appearance => "Appearance",
            Self::Notifications => "Notifications",
            Self::Connection => "Connection",
            Self::Help => "Help",
            Self::Devices => "Devices",
            Self::Daemon => "This daemon",
        }
    }

    /// The short name the folded sidebar and the terminal's rail show.
    pub const fn short(self) -> &'static str {
        match self {
            Self::Overview => "Ovw",
            Self::Agents => "Agt",
            Self::Projects => "Proj",
            Self::Automations => "Auto",
            Self::Extensions => "Ext",
            Self::Advanced => "Adv",
            Self::General => "Gen",
            Self::Appearance => "Look",
            Self::Notifications => "Notif",
            Self::Connection => "Conn",
            Self::Help => "Help",
            Self::Devices => "Dev",
            Self::Daemon => "Dmn",
        }
    }

    /// The storage, address and identifier slug (`settings-<slug>`).
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Overview => "overview",
            Self::Agents => "agents",
            Self::Projects => "projects",
            Self::Automations => "automations",
            Self::Extensions => "extensions",
            Self::Advanced => "advanced",
            Self::General => "general",
            Self::Appearance => "appearance",
            Self::Notifications => "notifications",
            Self::Connection => "connection",
            Self::Help => "help",
            Self::Devices => "devices",
            Self::Daemon => "daemon",
        }
    }

    /// Finds a section by its slug. The former Configuration's `config` opens Overview, its
    /// landing now, so a stored preference or an old link still lands in the workspace.
    pub fn from_slug(slug: &str) -> Option<SettingsSection> {
        match slug {
            "config" => Some(Self::Overview),
            _ => Self::ALL.into_iter().find(|item| item.slug() == slug),
        }
    }

    /// The group the section belongs to.
    pub const fn group(self) -> SettingsGroup {
        match self {
            Self::Overview
            | Self::Agents
            | Self::Projects
            | Self::Automations
            | Self::Extensions
            | Self::Advanced => SettingsGroup::Workspace,
            Self::General
            | Self::Appearance
            | Self::Notifications
            | Self::Connection
            | Self::Help => SettingsGroup::Device,
            Self::Devices | Self::Daemon => SettingsGroup::Access,
        }
    }

    /// Whether the section edits the configuration set: the Workspace sections share one draft
    /// and its save bar.
    pub const fn is_workspace(self) -> bool {
        matches!(self.group(), SettingsGroup::Workspace)
    }
}
