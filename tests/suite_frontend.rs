// Consolidated frontend integration suite (syntax, editions, control flow, patterns, diagnostics, formatter, fix).
#[path = "alias.rs"]
mod alias;
#[path = "arguments.rs"]
mod arguments;
#[path = "borrow_syntax.rs"]
mod borrow_syntax;
#[path = "canonical_forms.rs"]
mod canonical_forms;
pub(crate) mod common;
#[path = "compound_assignment.rs"]
mod compound_assignment;
#[path = "computations.rs"]
mod computations;
#[path = "const_eval.rs"]
mod const_eval;
#[path = "const_fuzz.rs"]
mod const_fuzz;
#[path = "constants.rs"]
mod constants;
#[path = "control.rs"]
mod control;
#[path = "currying.rs"]
mod currying;
#[path = "diagnostic_kinds.rs"]
mod diagnostic_kinds;
#[path = "diagnostic_v2.rs"]
mod diagnostic_v2;
#[path = "diagnostics.rs"]
mod diagnostics;
#[path = "edition_2027.rs"]
mod edition_2027;
#[path = "edition_2028.rs"]
mod edition_2028;
#[path = "edition_migration.rs"]
mod edition_migration;
#[path = "editions.rs"]
mod editions;
#[path = "explain.rs"]
mod explain;
#[path = "fix.rs"]
mod fix;
#[path = "formatter.rs"]
mod formatter;
#[path = "frontend.rs"]
mod frontend;
#[path = "hints.rs"]
mod hints;
#[path = "if_let.rs"]
mod if_let;
#[path = "inline_attributes.rs"]
mod inline_attributes;
#[path = "local_recursion.rs"]
mod local_recursion;
#[path = "match_exhaustiveness.rs"]
mod match_exhaustiveness;
#[path = "modules.rs"]
mod modules;
#[path = "name_suggestions.rs"]
mod name_suggestions;
#[path = "pattern_matching.rs"]
mod pattern_matching;
#[path = "range_family.rs"]
mod range_family;
#[path = "range_forms.rs"]
mod range_forms;
#[path = "removed_features.rs"]
mod removed_features;
#[path = "string_interpolation.rs"]
mod string_interpolation;
#[path = "tuples.rs"]
mod tuples;
#[path = "typed_holes.rs"]
mod typed_holes;
#[path = "visibility.rs"]
mod visibility;
#[path = "warnings.rs"]
mod warnings;
