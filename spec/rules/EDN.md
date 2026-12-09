# EDN: Manifests and language identity

The rules of this area, one sentence each, with the document that states them and the conformance tests that check them (`tests/conformance/EDN/`). See `spec/README.md` for the format.

| ID | Rule | Doc | Tests | Status |
| --- | --- | --- | --- | --- |
| EDN-001 | A manifest without `edition` MUST be accepted and use edition 2026 (the manifest default), not the latest edition. | - | - | retired |
| EDN-002 | `edition = "2026"` MUST be accepted. | - | - | retired |
| EDN-003 | An unsupported edition MUST be rejected with E0002 and the message MUST list the supported editions. | - | - | retired |
| EDN-004 | An unknown key in `[package]` MUST be rejected with E0002. | [stability.md § バージョンと互換性](../../docs/stability.md#バージョンと互換性) | EDN-004-edition-key-in-package, EDN-004-unknown-key-in-package | active |
| EDN-005 | `tsuzuri new` MUST write the latest edition (`edition = "2027"`) into the manifest. | - | - | retired |
| EDN-006 | The reserved words of edition 2026 MUST NOT be usable as identifiers. | - | - | retired |
| EDN-007 | Input without a manifest MUST use the latest edition. | - | - | retired |
| EDN-008 | The edition MUST be a string: an integer value MUST be rejected with E0002. | - | - | retired |
| EDN-009 | A manifest without `[package]` MUST be rejected. | [stability.md § バージョンと互換性](../../docs/stability.md#バージョンと互換性) | EDN-009-manifest-without-package-must | active |
| EDN-010 | An unsupported edition MUST be rejected with E0002 before the sources are read, so no source diagnostic is reported in the same run. | - | - | retired |
| EDN-011 | `edition = "2028"` MUST be accepted. | - | - | retired |
| EDN-012 | `tsuzuri new` MUST write the latest edition (`edition = "2028"`) into the manifest. | - | - | retired |
| EDN-013 | The reserved words of the language MUST NOT be usable as identifiers. | [language.md § ソースと宣言](../../docs/language.md#ソースと宣言) | EDN-013-reserved-words-must-not | active |
