// Consolidated ownership, borrowing, allocation, slices, Rc/Arc, and Arena integration suite.
#[path = "alloc.rs"]
mod alloc;
#[path = "alloc_contracts.rs"]
mod alloc_contracts;
#[path = "allocator.rs"]
mod allocator;
#[path = "arena.rs"]
mod arena;
#[path = "borrowed_arithmetic.rs"]
mod borrowed_arithmetic;
#[path = "borrowed_records.rs"]
mod borrowed_records;
#[path = "bump_arena.rs"]
mod bump_arena;
#[path = "consuming_update.rs"]
mod consuming_update;
#[path = "copy_cost.rs"]
mod copy_cost;
#[path = "copy_inventory.rs"]
mod copy_inventory;
#[path = "last_use.rs"]
mod last_use;
#[path = "loop_growth.rs"]
mod loop_growth;
#[path = "mutable_slices.rs"]
mod mutable_slices;
#[path = "ownership.rs"]
mod ownership;
#[path = "param_facts.rs"]
mod param_facts;
#[path = "parameter_conventions.rs"]
mod parameter_conventions;
#[path = "pure_scalar_reuse.rs"]
mod pure_scalar_reuse;
#[path = "rc.rs"]
mod rc;
#[path = "reference_operands.rs"]
mod reference_operands;
#[path = "slices.rs"]
mod slices;
#[path = "storage.rs"]
mod storage;
#[path = "types_ownership.rs"]
mod types_ownership;
#[path = "user_drop.rs"]
mod user_drop;
