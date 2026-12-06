use chrono::NaiveDate;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum UpdateProvider {
    Winget,
}

impl UpdateProvider {
    pub const fn label(self) -> &'static str {
        "WinGet"
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UpdateKind {
    Major,
    Minor,
    Patch,
    Other,
    Unknown,
}

impl UpdateKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Major => "Version majeure",
            Self::Minor => "Version mineure",
            Self::Patch => "Correctif",
            Self::Other => "Autre changement",
            Self::Unknown => "Type indéterminé",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UpdateState {
    Available,
    Current,
    Unverifiable,
}

#[derive(Clone, Debug)]
pub enum UpdateAction {
    WingetUpgrade { package_id: String, version: String },
}

#[derive(Clone, Debug)]
pub struct UpdateItem {
    pub name: String,
    pub id: String,
    pub installed_version: String,
    pub available_version: Option<String>,
    pub last_updated: Option<NaiveDate>,
    pub provider: UpdateProvider,
    pub kind: UpdateKind,
    pub state: UpdateState,
    pub detail: Option<String>,
    pub action: Option<UpdateAction>,
}

impl UpdateItem {
    pub fn selection_key(&self) -> String {
        format!("{:?}\u{1f}{}", self.provider, self.id)
    }

    pub fn has_update(&self) -> bool {
        self.state == UpdateState::Available
    }

    pub fn can_update(&self) -> bool {
        self.action.is_some() && self.state == UpdateState::Available
    }

    pub fn is_comparable(&self) -> bool {
        self.state == UpdateState::Current
    }

    pub fn is_unverifiable(&self) -> bool {
        self.state == UpdateState::Unverifiable
    }
}
