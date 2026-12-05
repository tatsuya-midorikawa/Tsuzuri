// Consolidated host ABI, FFI, bindgen, language bindings, Objective-C, COM, macOS, and Windows integration suite.
#[path = "abi_nullable.rs"]
mod abi_nullable;
#[path = "anchor.rs"]
mod anchor;
#[path = "bindgen.rs"]
mod bindgen;
#[path = "bindgen_objc.rs"]
mod bindgen_objc;
#[path = "bindgen_winmd.rs"]
mod bindgen_winmd;
#[path = "bindings.rs"]
mod bindings;
#[path = "c_layout.rs"]
mod c_layout;
#[path = "c_layout_by_value.rs"]
mod c_layout_by_value;
#[path = "com_interfaces.rs"]
mod com_interfaces;
#[path = "com_objects.rs"]
mod com_objects;
#[path = "data_symbols.rs"]
mod data_symbols;
#[path = "extern_ref_mut.rs"]
mod extern_ref_mut;
#[path = "extern_view.rs"]
mod extern_view;
#[path = "ffi_extensions.rs"]
mod ffi_extensions;
#[path = "ffi_numeric_buffers.rs"]
mod ffi_numeric_buffers;
#[path = "fnptr.rs"]
mod fnptr;
#[path = "host_abi.rs"]
mod host_abi;
#[path = "host_imports.rs"]
mod host_imports;
#[path = "last_error.rs"]
mod last_error;
#[path = "link_attribute.rs"]
mod link_attribute;
#[path = "macos_bundle.rs"]
mod macos_bundle;
#[path = "macos_min_version.rs"]
mod macos_min_version;
#[path = "macos_signing.rs"]
mod macos_signing;
#[path = "main_thread.rs"]
mod main_thread;
#[path = "main_thread_handles.rs"]
mod main_thread_handles;
#[path = "objc_blocks.rs"]
mod objc_blocks;
#[path = "objc_classes.rs"]
mod objc_classes;
#[path = "objc_exceptions.rs"]
mod objc_exceptions;
#[path = "objc_export_classes.rs"]
mod objc_export_classes;
#[path = "objc_out_params.rs"]
mod objc_out_params;
#[path = "objc_pools.rs"]
mod objc_pools;
#[path = "objc_send.rs"]
mod objc_send;
#[path = "objc_weak.rs"]
mod objc_weak;
#[path = "shared_anchor.rs"]
mod shared_anchor;
#[path = "thread_bound_handles.rs"]
mod thread_bound_handles;
#[path = "weak_import.rs"]
mod weak_import;
#[path = "windows.rs"]
mod windows;
#[path = "winres.rs"]
mod winres;
#[path = "zstring.rs"]
mod zstring;
#[path = "zutf8string.rs"]
mod zutf8string;
