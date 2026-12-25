// Consolidated type-system, polymorphism, effects, contracts, and capabilities integration suite.
#[path = "anonymous_unions.rs"]
mod anonymous_unions;
#[path = "audit.rs"]
mod audit;
#[path = "capabilities.rs"]
mod capabilities;
pub(crate) mod common;
#[path = "contracts.rs"]
mod contracts;
#[path = "contracts_property.rs"]
mod contracts_property;
#[path = "deriving.rs"]
mod deriving;
#[path = "dyn_dispatch.rs"]
mod dyn_dispatch;
#[path = "effects_alloc.rs"]
mod effects_alloc;
#[path = "effects_alloc_conservative.rs"]
mod effects_alloc_conservative;
#[path = "effects_attributes.rs"]
mod effects_attributes;
#[path = "effects_higher_order.rs"]
mod effects_higher_order;
#[path = "effects_summary.rs"]
mod effects_summary;
#[path = "effects_terminates.rs"]
mod effects_terminates;
#[path = "effects_trap.rs"]
mod effects_trap;
#[path = "generic_records.rs"]
mod generic_records;
#[path = "higher_kinds.rs"]
mod higher_kinds;
#[path = "index_class.rs"]
mod index_class;
#[path = "monoid.rs"]
mod monoid;
#[path = "multi_index.rs"]
mod multi_index;
#[path = "operator_extension.rs"]
mod operator_extension;
#[path = "polymorphism.rs"]
mod polymorphism;
#[path = "prove.rs"]
mod prove;
#[path = "pure_functions.rs"]
mod pure_functions;
#[path = "recursive_types.rs"]
mod recursive_types;
#[path = "refinement_types.rs"]
mod refinement_types;
#[path = "specs.rs"]
mod specs;
#[path = "text_class.rs"]
mod text_class;
#[path = "trusted.rs"]
mod trusted;
#[path = "type_aliases.rs"]
mod type_aliases;
#[path = "union_types.rs"]
mod union_types;
