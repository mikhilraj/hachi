#!/usr/bin/env python3
"""Apply the five S-16 target verdicts to the 20 _cross_target design-rules files.

S-16 (stack/_blueprints/DECISIONS.md) names this script as the one migration that
adds browser-extension, desktop, macos-app, watchos-app and wear-app to the
binds/excludes pairs of the twenty rule files and their inner scopes.  The
verdicts are the blueprints' §9 tables: an id either joins a scope's ``binds``
or is written to its ``excludes`` table with a cited reason.

The file is edited as text, never re-serialised, so comments, ordering and
layout survive.  The script is deliberately not idempotent: if any of the five
ids already appears in any of the twenty files it refuses to run, because a
second application cannot know which verdict changed.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
import tomllib
from pathlib import Path

IDS = ("browser-extension", "desktop", "macos-app", "watchos-app", "wear-app")

HERE = Path(__file__).resolve()
STACK = HERE.parent.parent
CONFIG = STACK.parent
DESIGN_RULES = STACK / "_cross_target" / "design-rules"
DECISIONS_FILES = (STACK / "_blueprints" / "DECISIONS.md", CONFIG / "product" / "DECISIONS.md")
ARBITER = STACK / "_blueprints" / "_cross_target.md"
INDEX = DESIGN_RULES / "_cross_target_rules.toml"

# ---------------------------------------------------------------------------
# The one literal verdict table.  Rows are
#   (file relative to design-rules/, inner-scope location or None, bind|exclude, reason)
# and every scope of every file that binds the id is present.  The reasons for
# exclusions are written to the TOML; a bind reason documents why the id joins.
# ---------------------------------------------------------------------------

VERDICTS = {
    "browser-extension": [
        ("_cross_target_rules.toml", None, "bind", "D40, §7.2.1: every registry id joins only through [onboarding]"),
        ("comments/cross-language-comments.toml", None, "bind", "§6.1, §6.2: the typescript element and rendering rows, and _locales message-entry"),
        ("contracts/c-abi-contract.toml", None, "exclude", "§9.2.4: no C host in a browser; web/ consumes the built WASM package, never the C header"),
        ("contracts/error-code-registry.toml", None, "bind", "§9.2.8, D13: the generated ErrorCode union and one message per code in the three locales"),
        ("contracts/model-opacity.toml", None, "bind", "§9.2.2, D17: no provider or model name in any context; no allowlist in the extension"),
        ("contracts/shared-vocabularies.toml", None, "bind", "§9.2.8: the typescript column and its generated projection already exist"),
        ("contracts/uniffi-contract.toml", None, "exclude", "§9.2.3: a browser has no UniFFI host; the WASM seam is separate (L-149)"),
        ("contracts/versioning-compatibility.toml", None, "bind", "§9.2.5: the wire version plus the existing wasm seam; no new seam"),
        ("contracts/wire-contract.toml", None, "bind", "§9.2.1, D3: the third sanctioned client; [clients] permitted gains browser-extension"),
        ("naming/naming-translation.toml", None, "bind", "§9.2.9: the typescript rows already exist; the entry-file exemption is local"),
        ("naming/project-identity.toml", None, "bind", "§9.4, L-01: @{project}/extension, {display_name} in the manifest and the three extension ids"),
        ("observability/observability-correlation.toml", None, "bind", "§9.2.7: one correlation id per operation; the log allow-list; no telemetry"),
        ("organization/contracts-workspace.toml", None, "bind", "§3.1, D2: it consumes the generated contract types through react-web; never a copied DTO"),
        ("organization/cross-workspace-owners.toml", None, "bind", "§5.3: the ban groups' scans reach its code; single_client_path excludes the third client"),
        ("organization/generated-artefacts.toml", None, "bind", "§4.5, D4: it consumes the committed TypeScript types and the built WASM, and adds its own package outputs"),
        ("organization/monorepo-layout.toml", None, "bind", "§2.1, D1: the extension builds with pnpm and Vite, never Gradle"),
        ("principles/principle-matrix.toml", None, "bind", "§9.1: every row P1-P13 in the extension's context model; P5 one ExtensionError union"),
        ("product/features/feature-scope.toml", None, "bind", "§1.1: every feature names a browser-extension owner module in the product lock"),
        ("security/redaction.toml", None, "bind", "§9.2.6: it runs rust-sdk's Redactor through WASM before text leaves the browser"),
        ("security/security-privacy.toml", None, "bind", "§9.2.6: no secret in any context; the token is in storage.session; the pattern scans cover the root"),
        ("organization/monorepo-layout.toml", "android_build", "exclude", "§2.1: it builds with pnpm and Vite, never with the Gradle build"),
        ("organization/cross-workspace-owners.toml", "banned.rust_workspaces", "bind", "§5.3, L-110: no Cargo manifest under the extension; the scan finds nothing"),
        ("organization/cross-workspace-owners.toml", "banned.model_provider", "bind", "§5.3, D17: no model or provider SDK in any context"),
        ("organization/cross-workspace-owners.toml", "banned.any_client", "bind", "§5.3, D15, D30, D34: no ads, push, analytics, crash-reporting or payment SDK"),
        ("organization/cross-workspace-owners.toml", "banned.single_client_path", "exclude", "S-17: browser-extension is the third sanctioned client of the client wire contract, with web/packages/api-client as its one transport and no WebSocket"),
        ("organization/cross-workspace-owners.toml", "banned.android_manifests", "bind", "§5.3, §1.3: no AndroidManifest.xml under the extension; the scan finds nothing"),
        ("contracts/model-opacity.toml", "grep_patterns", "bind", "§9.2.2, D17: no provider or model identifier in the extension; the web/ scan root already covers it"),
        ("security/redaction.toml", "redaction_points", "bind", "§9.2.6: the extension runs redaction point 1 through rust-sdk's Redactor in WASM before text leaves the browser"),
        ("security/security-privacy.toml", "play_policy", "bind", "§9.2.6, §1.3: no Android manifest or Play surface; the scan finds nothing"),
        ("principles/principle-matrix.toml", "principles[0]", "bind", "§9.1: the extension honours this principle in its context model"),
        ("principles/principle-matrix.toml", "principles[1]", "bind", "§9.1: the extension honours this principle in its context model"),
        ("principles/principle-matrix.toml", "principles[2]", "bind", "§9.1: the extension honours this principle in its context model"),
        ("principles/principle-matrix.toml", "principles[3]", "bind", "§9.1: the extension honours this principle in its context model"),
        ("principles/principle-matrix.toml", "principles[4]", "bind", "§9.1: the extension honours this principle in its context model"),
        ("principles/principle-matrix.toml", "principles[5]", "bind", "§9.1: the extension honours this principle in its context model"),
        ("principles/principle-matrix.toml", "principles[6]", "bind", "§9.1: the extension honours this principle in its context model"),
        ("principles/principle-matrix.toml", "principles[7]", "bind", "§9.1: the extension honours this principle in its context model"),
        ("principles/principle-matrix.toml", "principles[8]", "bind", "§9.1: the extension honours this principle in its context model"),
        ("principles/principle-matrix.toml", "principles[9]", "bind", "§9.1: the extension honours this principle in its context model"),
        ("principles/principle-matrix.toml", "principles[10]", "bind", "§9.1: the extension honours this principle in its context model"),
        ("principles/principle-matrix.toml", "principles[11]", "bind", "§9.1: the extension honours this principle in its context model"),
        ("principles/principle-matrix.toml", "principles[12]", "bind", "§9.1: the extension honours this principle in its context model"),
    ],
    "desktop": [
        ("_cross_target_rules.toml", None, "bind", "D40, §7.2.1: every registry id joins only through [onboarding]"),
        ("comments/cross-language-comments.toml", None, "bind", "§6.1, §6.2: the Rust element set and the stakeholder include; no new language"),
        ("contracts/c-abi-contract.toml", None, "bind", "S-18, §9.2.4: the first real C host; statuses, callbacks, the ABI version and the thread rules"),
        ("contracts/error-code-registry.toml", None, "bind", "§9.2.8, D13: codes cross as strings in the C ABI event/error JSON and become the IpcError.code"),
        ("contracts/model-opacity.toml", None, "bind", "§9.2.2, D17: the shell, the IPC and the packaging carry no model or provider word"),
        ("contracts/shared-vocabularies.toml", None, "bind", "§9.2.8, D2: the C ABI's vocabulary arrives through the core's re-export; no desktop-owned spelling"),
        ("contracts/uniffi-contract.toml", None, "exclude", "§9.2.3, §9.2.4: it is a C host; it has no generated bindings and no sdk_api_version() check (S-18)"),
        ("contracts/versioning-compatibility.toml", None, "bind", "§9.2.5, D40: desktop-ipc is a seam like wasm; the c-abi seam already exists"),
        ("contracts/wire-contract.toml", None, "bind", "§9.2.1, D3: it is not a client; it reaches the backend only through the core"),
        ("naming/naming-translation.toml", None, "bind", "§9.2.9: the rust and json cells exist; the IPC payloads follow them"),
        ("naming/project-identity.toml", None, "bind", "§9.4, L-01: the {project}-desktop identifier and the {project}.desktop package identity/AUMID"),
        ("observability/observability-correlation.toml", None, "bind", "§9.2.7: the correlation id is in every command and event; the local log uses the allow-listed fields"),
        ("organization/contracts-workspace.toml", None, "bind", "§3.4, D2: it consumes contract vocabulary across the C ABI and copies none of it into a desktop type"),
        ("organization/cross-workspace-owners.toml", None, "bind", "§5.3, L-07: the file binds; four inner groups bind and android_manifests excludes"),
        ("organization/generated-artefacts.toml", None, "bind", "§4.5, D4: a new [desktop] table and the IPC fixtures; the dist and the binaries are built, not committed"),
        ("organization/monorepo-layout.toml", None, "bind", "§2.1, D1: desktop/ builds with Cargo and Tauri, never Gradle"),
        ("principles/principle-matrix.toml", None, "bind", "§9.1: each principle in the shell's own idiom; P9 has a composition root, P11 the IPC/CorePort contract"),
        ("product/features/feature-scope.toml", None, "bind", "§1.1, D38: the shell exposes the phase-1 features the product's module_ownership gives it"),
        ("security/redaction.toml", None, "bind", "§9.2.6: the shell logs through LogSink and redacts what it logs; it holds no redaction point"),
        ("security/security-privacy.toml", None, "bind", "§9.2.6: the committed-file scans cover desktop/; the Play rules are Android-only"),
        ("organization/monorepo-layout.toml", "android_build", "exclude", "§2.1, D1: desktop/ builds with Cargo and Tauri, never Gradle"),
        ("organization/cross-workspace-owners.toml", "banned.rust_workspaces", "bind", "§5.3, L-110: desktop/ has a Cargo.toml; the Rust workspace bans apply"),
        ("organization/cross-workspace-owners.toml", "banned.model_provider", "bind", "§5.3, D17: no model-provider SDK or call; the core is the only caller"),
        ("organization/cross-workspace-owners.toml", "banned.any_client", "bind", "§5.3, D15, D30, D34: no ads, push, analytics, crash-reporting or payment SDK"),
        ("organization/cross-workspace-owners.toml", "banned.single_client_path", "bind", "§5.3, L-07, S-18: no HTTP, WebSocket or gRPC client; the UI talks to the shell, the shell to the core"),
        ("organization/cross-workspace-owners.toml", "banned.android_manifests", "exclude", "S-18; §1.3: desktop/ has no AndroidManifest.xml"),
        ("contracts/model-opacity.toml", "grep_patterns", "bind", "§9.2.2, D17: the scan covers desktop/; the UI is scanned under react-web"),
        ("security/redaction.toml", "redaction_points", "exclude", "S-18; D16, §9.2.6: the shell logs through LogSink and holds no redaction point"),
        ("security/security-privacy.toml", "play_policy", "exclude", "S-18; §1.3: no Play surface on Windows or Linux"),
        ("principles/principle-matrix.toml", "principles[0]", "bind", "§9.1: the shell honours this principle in its own idiom"),
        ("principles/principle-matrix.toml", "principles[1]", "bind", "§9.1: the shell honours this principle in its own idiom"),
        ("principles/principle-matrix.toml", "principles[2]", "bind", "§9.1: the shell honours this principle in its own idiom"),
        ("principles/principle-matrix.toml", "principles[3]", "bind", "§9.1: the shell honours this principle in its own idiom"),
        ("principles/principle-matrix.toml", "principles[4]", "bind", "§9.1: the shell honours this principle in its own idiom"),
        ("principles/principle-matrix.toml", "principles[5]", "bind", "§9.1: the shell honours this principle in its own idiom"),
        ("principles/principle-matrix.toml", "principles[6]", "bind", "§9.1: the shell honours this principle in its own idiom"),
        ("principles/principle-matrix.toml", "principles[7]", "bind", "§9.1: the shell honours this principle in its own idiom"),
        ("principles/principle-matrix.toml", "principles[8]", "bind", "§9.1: the shell honours this principle in its own idiom"),
        ("principles/principle-matrix.toml", "principles[9]", "bind", "§9.1: the shell honours this principle in its own idiom"),
        ("principles/principle-matrix.toml", "principles[10]", "bind", "§9.1: the shell honours this principle in its own idiom"),
        ("principles/principle-matrix.toml", "principles[11]", "bind", "§9.1: the shell honours this principle in its own idiom"),
        ("principles/principle-matrix.toml", "principles[12]", "bind", "§9.1: the shell honours this principle in its own idiom"),
    ],
    "macos-app": [
        ("_cross_target_rules.toml", None, "bind", "D40, §7.2.1: every registry id joins only through [onboarding]"),
        ("comments/cross-language-comments.toml", None, "bind", "§6.1, §6.2: every hand-written Swift file carries the Swift comment structure"),
        ("contracts/c-abi-contract.toml", None, "exclude", "S-19, §9.2.4, D19, L-77: the app never depends on an sdk/ artefact or the C header; it sees swift-sdk's Swift API only"),
        ("contracts/error-code-registry.toml", None, "bind", "§9.2.8, D13: it renders registry codes and declares no ERR_* constant"),
        ("contracts/model-opacity.toml", None, "bind", "§9.2.2, D17: no provider, model or prompt word may appear in code or copy"),
        ("contracts/shared-vocabularies.toml", None, "bind", "§9.2.8: it imports the kernel types and mirrors none"),
        ("contracts/uniffi-contract.toml", None, "exclude", "S-19, §9.2.3: only ios/swift-sdk/ sees the generated Swift and the C module; the app depends on the {Project}Sdk product"),
        ("contracts/versioning-compatibility.toml", None, "bind", "§9.2.5: it renders APP_UPDATE_REQUIRED and SDK_API_MISMATCH; it hosts no seam"),
        ("contracts/wire-contract.toml", None, "bind", "§9.2.1, D3: it consumes the wire contract through the SDK and speaks none of it"),
        ("naming/naming-translation.toml", None, "bind", "§9.2.9: it uses the Swift naming column"),
        ("naming/project-identity.toml", None, "bind", "§9.4, L-01: {bundle_id}, the module names and the CFBundleName position"),
        ("observability/observability-correlation.toml", None, "bind", "§9.2.7: it logs the allow-list and shows the correlation id as the reference"),
        ("organization/contracts-workspace.toml", None, "bind", "§3.1, D2: it consumes the contract through {Project}Sdk and must not import or copy a contract type"),
        ("organization/cross-workspace-owners.toml", None, "bind", "§5.3: the client bans and the ownership rule reach macos/; two inner scopes exclude it"),
        ("organization/generated-artefacts.toml", None, "bind", "§4.5, D4: it consumes the built XCFramework and generated SDK, and generates nothing"),
        ("organization/monorepo-layout.toml", None, "bind", "§2.1: it adds macos/, one edge and the forbidden-edge prose"),
        ("principles/principle-matrix.toml", None, "bind", "§9.1: every P1-P13 row reaches the app's layers, composition root and comments"),
        ("product/features/feature-scope.toml", None, "bind", "§1.1: it builds only the phase-1 features the product companion names"),
        ("security/redaction.toml", None, "bind", "§9.2.6: it redacts what it logs or exports; it holds no redaction point"),
        ("security/security-privacy.toml", None, "bind", "§9.2.6: the client-secret ban, the encrypted store rule and the two pattern scans reach macos/; play_policy excludes it"),
        ("organization/monorepo-layout.toml", "android_build", "exclude", "§2.1: macos/ builds with SwiftPM and Xcode, never with the Gradle build"),
        ("organization/cross-workspace-owners.toml", "banned.rust_workspaces", "exclude", "S-22; L-110: macos/ has no Cargo.toml; it binds the core through the SwiftPM SDK"),
        ("organization/cross-workspace-owners.toml", "banned.model_provider", "bind", "§5.3, D17: no model-provider SDK or call; the core is the only caller"),
        ("organization/cross-workspace-owners.toml", "banned.any_client", "bind", "§5.3, D15, D30, D34: no ads, push, analytics, crash-reporting or payment SDK in the app"),
        ("organization/cross-workspace-owners.toml", "banned.single_client_path", "bind", "§5.3, L-07: no HTTP, WebSocket or gRPC client; the SDK is the one path"),
        ("organization/cross-workspace-owners.toml", "banned.android_manifests", "exclude", "S-22; L-110: macos/ has no AndroidManifest.xml"),
        ("contracts/model-opacity.toml", "grep_patterns", "bind", "§9.2.2, D17: the provider and model word scan covers macos/"),
        ("security/redaction.toml", "redaction_points", "exclude", "S-22; §9.2.6: the two points are the SDK and the backend; the app redacts what it logs or exports and holds no point"),
        ("security/security-privacy.toml", "play_policy", "exclude", "S-22; §1.3: no Android manifest or Play surface on macOS"),
        ("principles/principle-matrix.toml", "principles[0]", "bind", "§9.1: the app honours this principle in its SwiftUI idiom"),
        ("principles/principle-matrix.toml", "principles[1]", "bind", "§9.1: the app honours this principle in its SwiftUI idiom"),
        ("principles/principle-matrix.toml", "principles[2]", "bind", "§9.1: the app honours this principle in its SwiftUI idiom"),
        ("principles/principle-matrix.toml", "principles[3]", "bind", "§9.1: the app honours this principle in its SwiftUI idiom"),
        ("principles/principle-matrix.toml", "principles[4]", "bind", "§9.1: the app honours this principle in its SwiftUI idiom"),
        ("principles/principle-matrix.toml", "principles[5]", "bind", "§9.1: the app honours this principle in its SwiftUI idiom"),
        ("principles/principle-matrix.toml", "principles[6]", "bind", "§9.1: the app honours this principle in its SwiftUI idiom"),
        ("principles/principle-matrix.toml", "principles[7]", "bind", "§9.1: the app honours this principle in its SwiftUI idiom"),
        ("principles/principle-matrix.toml", "principles[8]", "bind", "§9.1: the app honours this principle in its SwiftUI idiom"),
        ("principles/principle-matrix.toml", "principles[9]", "bind", "§9.1: the app honours this principle in its SwiftUI idiom"),
        ("principles/principle-matrix.toml", "principles[10]", "bind", "§9.1: the app honours this principle in its SwiftUI idiom"),
        ("principles/principle-matrix.toml", "principles[11]", "bind", "§9.1: the app honours this principle in its SwiftUI idiom"),
        ("principles/principle-matrix.toml", "principles[12]", "bind", "§9.1: the app honours this principle in its SwiftUI idiom"),
    ],
    "watchos-app": [
        ("_cross_target_rules.toml", None, "bind", "D40, §7.2.1: every registry id joins only through [onboarding]"),
        ("comments/cross-language-comments.toml", None, "bind", "§6.1, §6.2: the watch's Swift files carry the DocC and file-header blocks"),
        ("contracts/c-abi-contract.toml", None, "exclude", "S-20; §9.2.4, D19: the watch links no sdk/ artefact and no C header"),
        ("contracts/error-code-registry.toml", None, "bind", "§9.2.8, D13: it uses registry codes verbatim for a transport or SDK failure and invents none"),
        ("contracts/model-opacity.toml", None, "bind", "§9.2.2, D17: the watch's code, catalogs and complications carry outcomes only"),
        ("contracts/shared-vocabularies.toml", None, "bind", "§9.2.8: the relay's status, decision and outcome spellings are the wire spellings; the watch declares no second type"),
        ("contracts/uniffi-contract.toml", None, "exclude", "S-20; §9.2.3, D19: no generated Swift, no XCFramework and no .watchOS platform"),
        ("contracts/versioning-compatibility.toml", None, "bind", "§9.2.5: the relay envelope carries RELAY_CONTRACT_VERSION and the additive rule"),
        ("contracts/wire-contract.toml", None, "exclude", "S-20; §9.2.1, D3, L-07: no HTTP or WebSocket client; the phone's SDK is the device-side client and the watch speaks only the relay"),
        ("naming/naming-translation.toml", None, "bind", "§9.2.9: the watch's Swift spellings follow the swift column; the relay's JSON field names are its json spelling"),
        ("naming/project-identity.toml", None, "bind", "§9.4, L-01: the {Project}Watch* identifiers, the two bundle ids and the App Group"),
        ("observability/observability-correlation.toml", None, "bind", "§9.2.7: it logs the phone's correlation id and the allow-list, and ships no telemetry"),
        ("organization/contracts-workspace.toml", None, "exclude", "S-20; §3.1: no Cargo workspace and no contracts/ crate under ios/watchos-app/"),
        ("organization/cross-workspace-owners.toml", None, "bind", "§5.3: the framework and library bans reach the watch's code; single_client_path binds it"),
        ("organization/generated-artefacts.toml", None, "bind", "§4.5, D4: the watch generates nothing; the relay fixture is hand-authored and its parity test is the drift check"),
        ("organization/monorepo-layout.toml", None, "bind", "§2.1, S-20: the watch has its edge, its root under ios/ and its build-time embed"),
        ("principles/principle-matrix.toml", None, "bind", "§9.1: P1-P13 apply in the watch's idiom; each row binds it"),
        ("product/features/feature-scope.toml", None, "bind", "§1.1: every watch surface traces to a product feature"),
        ("security/redaction.toml", None, "bind", "§9.2.6: the watch redacts what it logs and never logs a label or a PII class"),
        ("security/security-privacy.toml", None, "bind", "§9.2.6: no secret, token or PII in the watch; the committed-file scans cover ios/"),
        ("organization/monorepo-layout.toml", "android_build", "exclude", "§2.1, S-20: ios/watchos-app/ builds with SwiftPM and Xcode, never with the Gradle build"),
        ("organization/cross-workspace-owners.toml", "banned.rust_workspaces", "exclude", "S-23; L-110; §3.1: no Cargo.toml under ios/watchos-app/"),
        ("organization/cross-workspace-owners.toml", "banned.model_provider", "bind", "§5.3, D17: no provider SDK or model call in the watch"),
        ("organization/cross-workspace-owners.toml", "banned.any_client", "bind", "§5.3, D15, D30, D34: no ads, push, analytics, crash-reporting or payment-provider SDK in the watch"),
        ("organization/cross-workspace-owners.toml", "banned.single_client_path", "bind", "§5.3, L-07, S-20: no HTTP, WebSocket or gRPC client; the relay is the only transport"),
        ("organization/cross-workspace-owners.toml", "banned.android_manifests", "exclude", "S-23; L-110; §1.3: no AndroidManifest.xml under ios/watchos-app/"),
        ("contracts/model-opacity.toml", "grep_patterns", "bind", "§9.2.2, D17: the provider and model word scan covers the watch's roots"),
        ("security/redaction.toml", "redaction_points", "exclude", "S-23; §9.2.6: the two redaction points are rust-sdk and the backend; the watch holds none"),
        ("security/security-privacy.toml", "play_policy", "exclude", "S-23; §1.3: no Android manifest or Play surface on watchOS"),
        ("principles/principle-matrix.toml", "principles[0]", "bind", "§9.1: the watch honours this principle in its idiom"),
        ("principles/principle-matrix.toml", "principles[1]", "bind", "§9.1: the watch honours this principle in its idiom"),
        ("principles/principle-matrix.toml", "principles[2]", "bind", "§9.1: the watch honours this principle in its idiom"),
        ("principles/principle-matrix.toml", "principles[3]", "bind", "§9.1: the watch honours this principle in its idiom"),
        ("principles/principle-matrix.toml", "principles[4]", "bind", "§9.1: the watch honours this principle in its idiom"),
        ("principles/principle-matrix.toml", "principles[5]", "bind", "§9.1: the watch honours this principle in its idiom"),
        ("principles/principle-matrix.toml", "principles[6]", "bind", "§9.1: the watch honours this principle in its idiom"),
        ("principles/principle-matrix.toml", "principles[7]", "bind", "§9.1: the watch honours this principle in its idiom"),
        ("principles/principle-matrix.toml", "principles[8]", "bind", "§9.1: the watch honours this principle in its idiom"),
        ("principles/principle-matrix.toml", "principles[9]", "bind", "§9.1: the watch honours this principle in its idiom"),
        ("principles/principle-matrix.toml", "principles[10]", "bind", "§9.1: the watch honours this principle in its idiom"),
        ("principles/principle-matrix.toml", "principles[11]", "bind", "§9.1: the watch honours this principle in its idiom"),
        ("principles/principle-matrix.toml", "principles[12]", "bind", "§9.1: the watch honours this principle in its idiom"),
    ],
    "wear-app": [
        ("_cross_target_rules.toml", None, "bind", "D40, §7.2.1: every registry id joins only through [onboarding]"),
        ("comments/cross-language-comments.toml", None, "bind", "§6.1, §6.2: Kotlin comments, the stakeholder block and the 100-column rule; no new language"),
        ("contracts/c-abi-contract.toml", None, "exclude", "S-21; §9.2.4: no C host on the watch; it binds through kotlin-sdk, never the C header"),
        ("contracts/error-code-registry.toml", None, "bind", "§9.2.8, D13: the watch shows registry codes verbatim and mints none"),
        ("contracts/model-opacity.toml", None, "bind", "§9.2.2, D17: no provider or model word in code, resources or logs"),
        ("contracts/shared-vocabularies.toml", None, "bind", "§9.2.8: kernel Money, ids and enums; no second spelling; the Kotlin coverage cell already exists"),
        ("contracts/uniffi-contract.toml", None, "exclude", "§9.2.3: only :sdk:shared:core:infrastructure imports generated types; wear-app sees kotlin-sdk's public API, exactly as kotlin-app does"),
        ("contracts/versioning-compatibility.toml", None, "bind", "§9.2.5: the wire and UniFFI seams are reached through the core; the companion Data Layer adds a seam"),
        ("contracts/wire-contract.toml", None, "bind", "§9.2.1, D3: no path, header or wire type in the watch; it reaches the backend only through kotlin-sdk and rust-sdk"),
        ("naming/naming-translation.toml", None, "bind", "§9.2.9: the Kotlin naming column already exists; the watch adds no language"),
        ("naming/project-identity.toml", None, "bind", "§9.4, L-01: {project}.wear.*, {project_package}.wear and {project}_wear_"),
        ("observability/observability-correlation.toml", None, "bind", "§9.2.7: the log-field allow-list and correlation ids; the release logger forwards to Diagnostics.log"),
        ("organization/contracts-workspace.toml", None, "bind", "§3.1: it adds no Cargo workspace and no contracts/ crate; it consumes the vocabulary through :sdk:kernel"),
        ("organization/cross-workspace-owners.toml", None, "bind", "§5.3: the owner and ban scans reach android/wear/; single_client_path binds and finds no client"),
        ("organization/generated-artefacts.toml", None, "bind", "§4.5, D4: it consumes ErrorCodes.kt, FeatureFlags.kt and the committed bindings; it generates no new Rust artefact"),
        ("organization/monorepo-layout.toml", None, "bind", "§2.1: the root is android/wear/ inside the one Gradle build; the new root and edge join"),
        ("principles/principle-matrix.toml", None, "bind", "§9.1: the matrix applies in the watch idiom; every row binds"),
        ("product/features/feature-scope.toml", None, "bind", "§1.1: every :wear:feature:* module traces to a product feature"),
        ("security/redaction.toml", None, "bind", "§9.2.6: it logs and exports through the SDK and hosts no redaction point"),
        ("security/security-privacy.toml", None, "bind", "§9.2.6: no secret; the snapshot has no PII; play_policy binds"),
        ("organization/monorepo-layout.toml", "android_build", "bind", "§2.1, L-40: android/wear/ is built by the one Gradle build"),
        ("organization/cross-workspace-owners.toml", "banned.rust_workspaces", "exclude", "S-21; L-110; §3.1: android/wear/ has no Cargo manifest; its libraries follow §5.2 and its own blueprint"),
        ("organization/cross-workspace-owners.toml", "banned.model_provider", "bind", "§5.3, S-21: no model-provider SDK or call in the watch; the core is the only caller of the backend"),
        ("organization/cross-workspace-owners.toml", "banned.any_client", "bind", "§5.3, D15, D34: no ads, push, analytics, crash-reporting or payment-provider SDK in the watch"),
        ("organization/cross-workspace-owners.toml", "banned.single_client_path", "bind", "§5.3, L-07: the watch holds no HTTP, WebSocket or gRPC client; it goes through :sdk:runtime"),
        ("organization/cross-workspace-owners.toml", "banned.android_manifests", "bind", "§5.3, §1.3: the watch has AndroidManifest.xml files, and the scan finds no banned permission"),
        ("contracts/model-opacity.toml", "grep_patterns", "bind", "§9.2.2, D17: no provider or model identifier in android/wear/; the android/ scan root already covers it"),
        ("security/redaction.toml", "redaction_points", "exclude", "S-21; §9.2.6: the two redaction points are rust-sdk and the backend; the watch holds none"),
        ("security/security-privacy.toml", "play_policy", "bind", "§9.2.6, §1.3: the Play and Wear quality rules reach every Android target, the watch included"),
        ("principles/principle-matrix.toml", "principles[0]", "bind", "§9.1: the watch honours this principle in its idiom"),
        ("principles/principle-matrix.toml", "principles[1]", "bind", "§9.1: the watch honours this principle in its idiom"),
        ("principles/principle-matrix.toml", "principles[2]", "bind", "§9.1: the watch honours this principle in its idiom"),
        ("principles/principle-matrix.toml", "principles[3]", "bind", "§9.1: the watch honours this principle in its idiom"),
        ("principles/principle-matrix.toml", "principles[4]", "bind", "§9.1: the watch honours this principle in its idiom"),
        ("principles/principle-matrix.toml", "principles[5]", "bind", "§9.1: the watch honours this principle in its idiom"),
        ("principles/principle-matrix.toml", "principles[6]", "bind", "§9.1: the watch honours this principle in its idiom"),
        ("principles/principle-matrix.toml", "principles[7]", "bind", "§9.1: the watch honours this principle in its idiom"),
        ("principles/principle-matrix.toml", "principles[8]", "bind", "§9.1: the watch honours this principle in its idiom"),
        ("principles/principle-matrix.toml", "principles[9]", "bind", "§9.1: the watch honours this principle in its idiom"),
        ("principles/principle-matrix.toml", "principles[10]", "bind", "§9.1: the watch honours this principle in its idiom"),
        ("principles/principle-matrix.toml", "principles[11]", "bind", "§9.1: the watch honours this principle in its idiom"),
        ("principles/principle-matrix.toml", "principles[12]", "bind", "§9.1: the watch honours this principle in its idiom"),
    ],
}

# ---------------------------------------------------------------------------
# Text editing helpers
# ---------------------------------------------------------------------------

HEADER = re.compile(r"^\s*(\[\[?)([A-Za-z0-9_.-]+)(\]\]?)\s*(?:#.*)?\r?\n?$")


def sections(lines):
    """The table sections of a TOML text: (name, index, start, end)."""
    found = []
    counters = {}
    current = None
    for number, line in enumerate(lines):
        match = HEADER.match(line)
        if not match:
            continue
        name = match.group(2)
        is_array = match.group(1) == "[["
        if current is not None:
            current["end"] = number
        if is_array:
            index = counters.get(name, 0)
            counters[name] = index + 1
        else:
            index = None
        current = {"name": name, "index": index, "start": number, "end": len(lines)}
        found.append(current)
    return found


def section_at(found, name, index=None):
    for entry in found:
        if entry["name"] == name and entry["index"] == index:
            return entry
    return None


def scope_tables(obj, trail=()):
    """The same traversal check_config.py:1562 uses."""
    if not isinstance(obj, dict):
        return
    for name, value in obj.items():
        if name == "excludes":
            continue
        here = trail + (name,)
        items = []
        if isinstance(value, dict):
            items.append((".".join(here), value))
        elif isinstance(value, list):
            for index, item in enumerate(value):
                if isinstance(item, dict):
                    items.append(("%s[%d]" % (".".join(here), index), item))
        for location, table in items:
            if "binds" in table or isinstance(table.get("excludes"), dict):
                yield location, table
            yield from scope_tables(table, (location,))


def split_scope(scope):
    match = re.fullmatch(r"([A-Za-z0-9_.-]+)(?:\[(\d+)\])?", scope)
    if not match:
        raise ValueError("not a scope location: %s" % scope)
    return match.group(1), (int(match.group(2)) if match.group(2) is not None else None)


def add_binds(lines, found, scope, ids, relative):
    """Return (line number, replacement lines) edits that append ids to a binds list."""
    name, index = split_scope(scope)
    section = section_at(found, name, index)
    if section is None:
        raise SystemExit("%s: no [%s] table" % (relative, scope))
    for number in range(section["start"] + 1, section["end"]):
        line = lines[number]
        match = re.match(r"^(\s*)binds\s*=\s*\[", line)
        if not match:
            continue
        if "]" in line[match.end():]:
            position = line.rfind("]")
            before, after = line[:position].rstrip(), line[position:]
            separator = "" if before.endswith("[") else ", "
            quoted = ", ".join('"%s"' % target for target in ids)
            return [(number, [before + separator + quoted + after], "replace")]
        closing = None
        for later in range(number + 1, section["end"]):
            if lines[later].lstrip().startswith("]"):
                closing = later
                break
        if closing is None:
            raise SystemExit("%s: [%s] binds has no closing ]" % (relative, scope))
        edits = []
        previous = closing - 1
        while previous > number and not lines[previous].strip():
            previous -= 1
        if previous > number:
            code, marker, comment = lines[previous].partition("#")
            if not code.rstrip().endswith(","):
                if marker:
                    edits.append((previous, [code.rstrip() + ", " + marker + comment], "replace"))
                else:
                    edits.append((previous, [lines[previous].rstrip("\n") + ",\n"], "replace"))
        indent_match = re.match(r"^(\s*)", lines[previous]) if previous > number else None
        indent = indent_match.group(1) if indent_match else "  "
        edits.append((closing, [indent + '"%s",\n' % target for target in ids], "insert"))
        return edits
    raise SystemExit("%s: no binds in [%s]" % (relative, scope))


def add_excludes(lines, found, scope, entries, relative):
    """Return (line number, replacement lines) edits that append id = reason entries."""
    name, index = split_scope(scope)
    section = section_at(found, name, index)
    if section is None:
        raise SystemExit("%s: no [%s] table" % (relative, scope))
    last = section["start"]
    for number in range(section["start"] + 1, section["end"]):
        if re.match(r"^\s*[A-Za-z0-9_.-]+\s*=", lines[number]):
            last = number
    additions = ['%s = %s\n' % (target, json.dumps(reason, ensure_ascii=False))
                 for target, reason in entries]
    return [(last + 1, additions, "insert")]


# ---------------------------------------------------------------------------
# Validation
# ---------------------------------------------------------------------------

LEDGER_CITE = re.compile(r"(?<![A-Za-z0-9])((?:L|S|P)-\d+)(?![0-9])")
LEDGER_ROW = re.compile(r"^\|\s*((?:L|S|P)-\d+)\s*\|.*$", re.M)
DECISION_CITE = re.compile(r"(?<![A-Za-z0-9])D(\d+)(?![0-9])")
SECTION_CITE = re.compile(r"§\s?(\d+(?:\.\d+)*)")
SECTION_HEADING = re.compile(r"^#{2,6}\s+(\d+(?:\.\d+)*)\.?\s", re.M)
DECISION_ROW = re.compile(r"^\| D(\d+) \|", re.M)


def load_known():
    rows = {}
    for path in DECISIONS_FILES:
        text = path.read_text(encoding="utf-8")
        for match in LEDGER_ROW.finditer(text):
            rows[match.group(1)] = match.group(0)
    arbiter = ARBITER.read_text(encoding="utf-8")
    decisions = set(DECISION_ROW.findall(arbiter))
    sections = set(SECTION_HEADING.findall(arbiter))
    return rows, decisions, sections


def load_critical():
    data = tomllib.loads(INDEX.read_text(encoding="utf-8"))
    convention = data.get("scope_convention", {})
    entries = convention.get("safety_critical", [])
    if not isinstance(entries, list):
        raise SystemExit("%s: [scope_convention] safety_critical is not a list" % INDEX)
    return set(entries)


def validate(table, parsed, known, critical):
    rows, decisions, sections = known
    files = {key: value for key, value in parsed.items()}
    if len(files) != 20:
        raise SystemExit("expected 20 design-rules files, found %d" % len(files))
    for target in IDS:
        entries = table.get(target)
        if not entries:
            raise SystemExit("no verdicts for %s" % target)
        seen = set()
        for relative, scope, verdict, reason in entries:
            key = (relative, scope)
            if key in seen:
                raise SystemExit("%s: duplicate verdict for %s %s" % (target, relative, scope or "[metadata]"))
            seen.add(key)
            if relative not in files:
                raise SystemExit("%s: verdict names an unknown file %s" % (target, relative))
            if scope is not None:
                locations = {location for location, _ in
                             scope_tables({k: v for k, v in files[relative].items() if k != "metadata"})}
                if scope not in locations:
                    raise SystemExit("%s: %s has no inner scope %s" % (target, relative, scope))
            if verdict not in ("bind", "exclude"):
                raise SystemExit("%s: %s %s has verdict %r" % (target, relative, scope, verdict))
            if not reason.strip():
                raise SystemExit("%s: %s %s has an empty reason" % (target, relative, scope))
            cited_rows = LEDGER_CITE.findall(reason)
            cited_decisions = DECISION_CITE.findall(reason)
            cited_sections = SECTION_CITE.findall(reason)
            if not (cited_rows or cited_decisions or cited_sections):
                raise SystemExit("%s: %s %s reason cites no row, decision or section: %s"
                                 % (target, relative, scope, reason))
            for row in cited_rows:
                if row not in rows:
                    raise SystemExit("%s: %s cites %s, which the ledgers do not hold"
                                     % (target, relative, row))
            for number in cited_decisions:
                if number not in decisions:
                    raise SystemExit("%s: %s cites D%s, which _cross_target.md does not hold"
                                     % (target, relative, number))
            for number in cited_sections:
                if number not in sections:
                    raise SystemExit("%s: %s cites section %s, which _cross_target.md does not hold"
                                     % (target, relative, number))
        for relative, data in files.items():
            file_entry = [e for e in entries if e[0] == relative and e[1] is None]
            if len(file_entry) != 1:
                raise SystemExit("%s: expected one file-level verdict for %s" % (target, relative))
            verdict = file_entry[0][2]
            scopes = {location for location, _ in
                      scope_tables({k: v for k, v in data.items() if k != "metadata"})}
            inner = {e[1] for e in entries if e[0] == relative and e[1] is not None}
            if verdict == "bind" and scopes != inner:
                missing = sorted(scopes - inner)
                extra = sorted(inner - scopes)
                raise SystemExit("%s: %s scope coverage mismatch (missing %s, extra %s)"
                                 % (target, relative, missing, extra))
            if verdict == "exclude" and inner:
                raise SystemExit("%s: %s excludes the id at file level but has inner verdicts %s"
                                 % (target, relative, sorted(inner)))
    # A safety-critical exclusion must cite a ledger row that names the id and the scope.
    for target, entries in table.items():
        for relative, scope, verdict, reason in entries:
            if verdict != "exclude":
                continue
            rule_id = files[relative]["metadata"]["rule_id"]
            key = rule_id if scope is None else "%s:%s" % (rule_id, scope)
            if key not in critical:
                continue
            naming = [row for row in LEDGER_CITE.findall(reason)
                      if row in rows and target in rows[row] and key in rows[row]]
            if not naming:
                raise SystemExit(
                    "%s: excluding %s from safety-critical %s needs a ledger row naming both"
                    % (target, key, key))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dry-run", action="store_true", help="print the edits and write nothing")
    args = parser.parse_args()

    files = sorted(path for path in DESIGN_RULES.rglob("*.toml"))
    texts = {path: path.read_text(encoding="utf-8") for path in files}
    parsed = {}
    relative_of = {}
    for path, text in texts.items():
        relative = path.relative_to(DESIGN_RULES).as_posix()
        relative_of[path] = relative
        parsed[relative] = tomllib.loads(text)

    for path, text in texts.items():
        for target in IDS:
            if re.search(r"(?<![\w-])%s(?![\w-])" % re.escape(target), text):
                raise SystemExit("%s: %s is already named; refusing to apply a second migration"
                                 % (relative_of[path], target))

    known = load_known()
    critical = load_critical()
    validate(VERDICTS, parsed, known, critical)

    changed = 0
    edited = 0
    for path in files:
        relative = relative_of[path]
        lines = texts[path].splitlines(keepends=True)
        found = sections(lines)
        grouped = {}
        for target in IDS:
            for file_name, scope, verdict, reason in VERDICTS[target]:
                if file_name != relative:
                    continue
                entry = grouped.setdefault((scope, verdict), {"ids": [], "entries": []})
                if verdict == "bind":
                    entry["ids"].append(target)
                else:
                    entry["entries"].append((target, reason))
        edits = []
        for (scope, verdict), entry in grouped.items():
            if verdict == "bind":
                location = "metadata" if scope is None else scope
                edits.extend(add_binds(lines, found, location, entry["ids"], relative))
            else:
                location = "metadata.excludes" if scope is None else scope + ".excludes"
                edits.extend(add_excludes(lines, found, location, entry["entries"], relative))
        for number, replacement, mode in sorted(edits, key=lambda item: item[0], reverse=True):
            if args.dry_run:
                for line in replacement:
                    print("%s:%d: %s" % (relative, number + 1, line.strip()))
            elif mode == "insert":
                lines[number:number] = replacement
            else:
                lines[number:number + 1] = replacement
            changed += 1
        if edits:
            edited += 1
        if not args.dry_run:
            new_text = "".join(lines)
            try:
                tomllib.loads(new_text)
            except tomllib.TOMLDecodeError as error:
                raise SystemExit("%s: edit produced invalid TOML: %s" % (relative, error))
            path.write_text(new_text, encoding="utf-8")

    cells = sum(len(entries) for entries in VERDICTS.values())
    mode = "would make" if args.dry_run else "made"
    print("%s: %d verdict cells, %s %d edits in %d files"
          % (HERE.name, cells, mode, changed, edited))
    return 0


if __name__ == "__main__":
    sys.exit(main())
