//! The Worker's free-text fields, and the rule a Name must meet.

/// The Worker's free-text fields, which the record panel writes one at a time. The one
/// list of them: request parsing, patch mapping and the shape validators all read it, so
/// a new text field is added here (and in `workerTextFields` in `domain-vocabulary.ts`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub enum WorkerTextField {
    Name,
    Email,
    Phone,
}

impl WorkerTextField {
    /// Every text field, in the order they appear in an update body.
    pub const ALL: [WorkerTextField; 3] = [
        WorkerTextField::Name,
        WorkerTextField::Email,
        WorkerTextField::Phone,
    ];

    /// The wire key of this field.
    pub fn key(self) -> &'static str {
        match self {
            WorkerTextField::Name => "name",
            WorkerTextField::Email => "email",
            WorkerTextField::Phone => "phone",
        }
    }

    /// The field a patch names, or `None` for anything else.
    pub fn from_field(field: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|candidate| candidate.key() == field)
    }
}

/// A Name holds something besides spaces.
pub fn is_worker_name(value: &str) -> bool {
    !value.trim().is_empty()
}
