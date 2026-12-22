//! Core domain and HTTP contract integration tests.

mod common;

#[path = "core/abbreviations.rs"]
mod abbreviations;
#[path = "core/answer_depth.rs"]
mod answer_depth;
#[path = "core/attribute_moves.rs"]
mod attribute_moves;
#[path = "core/configuration_preview_edges.rs"]
mod configuration_preview_edges;
#[path = "core/configuration_preview_moves.rs"]
mod configuration_preview_moves;
#[path = "core/contract_responses.rs"]
mod contract_responses;
#[path = "core/contract_vocabulary.rs"]
mod contract_vocabulary;
#[path = "core/dependencies.rs"]
mod dependencies;
#[path = "core/merge_leaf_answer.rs"]
mod merge_leaf_answer;
#[path = "core/move_answer_branch.rs"]
mod move_answer_branch;
#[path = "core/phone_numbers.rs"]
mod phone_numbers;
#[path = "core/remove_attribute.rs"]
mod remove_attribute;
#[path = "core/remove_leaf_answer.rs"]
mod remove_leaf_answer;
#[path = "core/resolve_worker_cardinality.rs"]
mod resolve_worker_cardinality;
#[path = "core/select_mode.rs"]
mod select_mode;
