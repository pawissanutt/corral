//! OpenRPC catalog references for shared serde types. These descriptors are only used
//! by the catalog, never serialized. The named `corral-types` definitions own the shape.
use corral_types::{ArtifactKind as Kind, TaskDifficulty as Difficulty};
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};

macro_rules! shared {
    ($($(#[$attr:meta])* $name:ident: $kind:tt),+ $(,)?) => {$(
        $(#[$attr])*
        pub struct $name;

        $(#[$attr])*
        impl JsonSchema for $name {
            fn schema_name() -> std::borrow::Cow<'static, str> {
                stringify!($name).into()
            }

            fn json_schema(_: &mut SchemaGenerator) -> Schema {
                json_schema!({
                    "type": $kind,
                    "x-rust-type": concat!("corral_types::", stringify!($name)),
                })
            }
        }
    )+};
}

shared! {
    Check: "object",
    ConfigProblem: "object",
    DocumentDetail: "object",
    DocumentTree: "object",
    Coverage: "object",
    Event: "object",
    GateAttempt: "object",
    GateAttemptPage: "object",
    Op: ["string", "object"],
    PendingReviewVerdict: "object",
    ReadStatus: "string",
    ReferenceBasis: "string",
    ReferenceKind: "string",
    RouteDraft: "object",
    RoutingMenuEntry: "object",
    #[cfg(test)]
    Refusal: "object",
    Run: "object",
    SessionStatus: ["string", "object"],
    SourceExcerpt: "object",
    Status: "string",
    SystemAt: "object",
    SystemData: "object",
    SystemLens: "object",
    SystemLenses: "object",
    SystemMap: "object",
    SystemProvider: "object",
    SystemReview: "object",
    SystemRow: "object",
    SystemRuntime: "object",
    Task: "object",
    UsageBy: "string",
    UsageSummary: "object",
}

pub struct WorkerRoutePreview;

impl JsonSchema for WorkerRoutePreview {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "WorkerRoutePreview".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "x-rust-type": "corral_types::WorkerRoutePreview",
            "oneOf": [
                {
                    "type": "object",
                    "required": ["state", "profile", "reason"],
                    "properties": {
                        "state": {"const": "resolved"},
                        "profile": {"type": "string"},
                        "label": {"type": ["string", "null"]},
                        "reason": {"type": "string"}
                    }
                },
                {
                    "type": "object",
                    "required": ["state", "reason"],
                    "properties": {
                        "state": {"const": "blocked"},
                        "reason": {"type": "string"}
                    }
                }
            ]
        })
    }
}

pub struct Artifact;

impl JsonSchema for Artifact {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Artifact".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "object",
            "properties": {
                "kind": {
                    "type": "string",
                    "enum": Kind::ALL.map(Kind::as_str),
                    "x-rust-type": "corral_types::ArtifactKind",
                },
                "description": {"type": ["string", "null"]},
                "featured": {"type": "boolean", "default": false},
                "revision": {"type": ["string", "null"]},
                "revision_project": {"type": ["string", "null"]},
            },
            "required": ["kind"],
            "x-rust-type": "corral_types::Artifact",
        })
    }
}

pub struct InboxItem;

impl JsonSchema for InboxItem {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "InboxItem".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "object",
            "x-rust-type": "corral_types::inbox::InboxItem",
        })
    }
}

pub struct TaskDifficulty;

impl JsonSchema for TaskDifficulty {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "TaskDifficulty".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "enum": Difficulty::ALL.map(Difficulty::as_str),
            "x-rust-type": "corral_types::TaskDifficulty",
        })
    }
}
