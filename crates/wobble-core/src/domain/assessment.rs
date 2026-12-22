//! The Assessment rule: the values a Worker's Assessment may take.

/// `AssessmentOption` — case-sensitive, exactly as the vocabulary ships them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub enum AssessmentOption {
    Unassessed,
    Leader,
    Activist,
    Supporter,
    Disengaged,
    Hostile,
}

impl AssessmentOption {
    pub const ALL: [Self; 6] = [
        Self::Unassessed,
        Self::Leader,
        Self::Activist,
        Self::Supporter,
        Self::Disengaged,
        Self::Hostile,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unassessed => "Unassessed",
            Self::Leader => "Leader",
            Self::Activist => "Activist",
            Self::Supporter => "Supporter",
            Self::Disengaged => "Disengaged",
            Self::Hostile => "Hostile",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|option| option.as_str() == value)
    }
}

/// `assessmentOptions` — case-sensitive, exactly as the vocabulary ships them.
pub const ASSESSMENT_OPTIONS: [&str; 6] = [
    AssessmentOption::Unassessed.as_str(),
    AssessmentOption::Leader.as_str(),
    AssessmentOption::Activist.as_str(),
    AssessmentOption::Supporter.as_str(),
    AssessmentOption::Disengaged.as_str(),
    AssessmentOption::Hostile.as_str(),
];
