use super::*;
use contracts::{FEATURES, FeatureScope, PRODUCT};
use regex::Regex;
use shared_serialization_infrastructure::toml_edit;
use shared_text_infrastructure::regex;
use std::ops::Range;
use std::sync::LazyLock;
use toml_edit::{DocumentMut, Table, value};

mod oss;

const PROJECT: &str = "config/project.toml";
pub(super) const APP_MODULES: &str = "product/contracts/kotlin-app-modules.toml";
const SDK_SETUP: &str =
    "kotlin-sdk/design-rules/_cross_cutting/organization/new-project-setup.toml";

pub const NAME_PATTERN: &str = "^_*[A-Za-z][A-Za-z0-9_-]*$";
const RUST_KEYWORDS: &str = "as break const continue crate else enum extern false fn for if impl in \
    let loop match mod move mut pub ref return self Self static struct super trait true type unsafe \
    use where while async await dyn abstract become box do final macro override priv typeof unsized \
    virtual yield try gen";
const KOTLIN_KEYWORDS: &str = "as break class continue do else false for fun if in interface is null \
    object package return super this throw true try typealias typeof val var when while";

pub(super) fn identifier(name: &str, kotlin: bool) -> bool {
    let keywords = if kotlin {
        KOTLIN_KEYWORDS
    } else {
        RUST_KEYWORDS
    };
    !name.trim_matches('_').is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !keywords.split_ascii_whitespace().any(|word| word == name)
}

// Rust filenames become lowercase module identifiers. JSON Schema uses
// ECMAScript regexes, so make the case folding explicit for clients too.
pub fn reserved_names(kotlin: bool) -> &'static Regex {
    static KOTLIN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!("^(?:{})$", KOTLIN_KEYWORDS.replace(' ', "|"))).unwrap()
    });
    static RUST: LazyLock<Regex> = LazyLock::new(|| {
        let mut pattern = String::from("^(?:_*[Ss]elf[-_]*");
        for word in RUST_KEYWORDS
            .split_ascii_whitespace()
            .filter(|word| *word != "Self")
        {
            pattern.push('|');
            for c in word.chars() {
                pattern.extend(['[', c, c.to_ascii_uppercase(), ']']);
            }
        }
        pattern.push_str(")$");
        Regex::new(&pattern).unwrap()
    });
    if kotlin { &KOTLIN } else { &RUST }
}

pub fn valid_name(name: &str, target: &str, module: bool) -> bool {
    static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(NAME_PATTERN).unwrap());
    if !NAME.is_match(name) {
        return false;
    }
    if target.starts_with("kotlin-") || target == "wear-app" {
        // Feature IDs may contain a dash, but a module is a package segment.
        return !reserved_names(true).is_match(name) && (!module || identifier(name, true));
    }
    !(target.starts_with("rust-") || target == "wasm-runtime")
        || !reserved_names(false).is_match(name) && identifier(&pascal(name), false)
}

pub(in crate::query::graph) fn pascal(name: &str) -> String {
    name.split(['-', '_'])
        .filter_map(|part| {
            let mut chars = part.chars();
            Some(format!(
                "{}{}",
                chars.next()?.to_ascii_uppercase(),
                chars.as_str()
            ))
        })
        .collect()
}

pub(super) fn app_module<'a>(rules: &'a Toml, gradle_path: &str) -> Option<&'a Toml> {
    let mut rows = entries(rules.get("feature_modules")?)
        .iter()
        .filter(|r| field(r, "gradle_path") == gradle_path);
    let row = rows.next()?;
    rows.next().is_none().then_some(row)
}

pub(super) fn app_module_eligible(row: &Toml) -> bool {
    row.get("phase").is_none_or(|phase| {
        phase.as_integer() == Some(1) || phase.as_str().is_some_and(|s| s.trim() == "1")
    }) && ["generated", "included_in_settings"].iter().all(|key| {
        row.get(*key)
            .is_none_or(|value| value.as_bool() == Some(true))
    })
}

pub(super) fn active_app_owner(rules: &Toml, module: &str, feature: &str) -> bool {
    let Some(row) = app_module(rules, &format!(":feature:{module}")) else {
        return false;
    };
    let contains = |ids: &Toml| entries(ids).iter().any(|id| id.as_str() == Some(feature));
    app_module_eligible(row)
        && row.get("feature_ids").is_some_and(contains)
        && rules
            .get("feature_ids")
            .and_then(|index| index.get(module))
            .is_none_or(|ids| {
                ids.as_str().map_or_else(
                    || contains(ids),
                    |text| {
                        text.split(|c: char| c.is_whitespace() || c == ',')
                            .any(|id| id.trim_matches(['.', ',', ';', '(', ')']) == feature)
                    },
                )
            })
}

// Only attributes applied to the module can hide or redirect it. In
// particular, doc(cfg(...)) merely describes availability to rustdoc.
fn module_gate(body: &str) -> bool {
    static GATE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:path\s*=|cfg\s*\()").unwrap());
    let mut pending = vec![body];
    while let Some(attr) = pending.pop() {
        let attr = attr.trim_start().trim_start_matches("r#");
        if GATE.is_match(attr) {
            return true;
        }
        if let Some(args) = attr
            .strip_prefix("cfg_attr")
            .and_then(|s| s.trim_start().strip_prefix('('))
        {
            let mut rest = args;
            while let Some(i) = rest.find(['(', '[', '{', ',', ')']) {
                rest = &rest[i..];
                if rest.starts_with(')') {
                    break;
                }
                if let Some(next) = rest.strip_prefix(',') {
                    pending.push(next);
                    rest = next;
                } else if let Some(len) = symbols::group_len(rest) {
                    rest = &rest[len..];
                } else {
                    return true;
                }
            }
        }
    }
    false
}

// Only declarations at the crate or file module's own level can satisfy the
// path. Mask comments and literals before skipping attributes and nested items.
fn module_index(text: &str, component: &str) -> Result<Option<String>> {
    static TOKENS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\bmod\s+(?:r#)?(\w+)\s*([;{])|#\s*!?\s*\[|[;{}()\[\]]").unwrap()
    });

    if !identifier(component, false) {
        return Err(invalid("invalid Rust module identifier"));
    }
    let mut depth = 0usize;
    let mut gated = false;
    let mut found = false;
    let masked = symbols::mask(text, "rust")?;
    for token in TOKENS.captures_iter(&masked) {
        let span = token.get(0).unwrap();
        if depth == 0 && span.as_str().starts_with('#') {
            // A nested macro or array can close before a later cfg_attr argument.
            let attr = &masked[span.end() - 1..];
            let Some(len) = symbols::group_len(attr) else {
                return Ok(None);
            };
            let body = attr[1..len - 1].trim_start().trim_start_matches("r#");
            if module_gate(body) {
                if span.as_str().contains('!') {
                    return Ok(None);
                }
                gated = true;
            }
        }
        if depth == 0 && token.get(1).is_some_and(|name| name.as_str() == component) {
            if found || &token[2] == "{" || gated {
                return Ok(None);
            }
            found = true;
        }
        let end = token[0].as_bytes().last();
        match end {
            Some(b'{' | b'(' | b'[') => depth += 1,
            Some(b'}' | b')' | b']') => depth = depth.saturating_sub(1),
            _ => (),
        }
        if depth == 0 && matches!(end, Some(b';' | b'}')) {
            gated = false;
        }
    }
    let mut content = text.to_owned();
    if !found {
        if !content.is_empty() && !content.ends_with('\n') {
            content.push('\n');
        }
        content.push_str(&format!("pub mod {component};\n"));
    }
    Ok(Some(content))
}

fn bindings(module: &str, layer: &str, artifact: &str, feature: &str) -> Map<String, Value> {
    // The app's feature directory is the module. Its public feature
    // name and each requested artifact name are independent of that path.
    let ty = pascal(artifact);
    let file = artifact.replace('-', "_").to_ascii_lowercase();
    let mut slots = Map::from_iter([
        ("module".into(), json!(module)),
        ("feature".into(), json!(module)),
        ("layer".into(), json!(layer)),
        ("Module".into(), json!(pascal(module))),
    ]);
    if !feature.is_empty() {
        slots.insert("Feature".into(), json!(pascal(feature)));
    }
    for (names, value) in [
        (
            "Artifact Name EntityName Resource Service CallbackName Screen Noun Type",
            ty,
        ),
        (
            "name artifact entity_name dto_name request_name adapter_name callback_name",
            file,
        ),
    ] {
        for key in names.split_ascii_whitespace() {
            slots.insert(key.into(), json!(value));
        }
    }
    slots
}

fn workspace(text: &str, members: &BTreeSet<String>) -> Result<String> {
    let mut doc = text
        .parse::<DocumentMut>()
        .map_err(|_| invalid("invalid Cargo workspace"))?;
    if !doc.contains_key("workspace") {
        doc["workspace"] = toml_edit::Item::Table(Table::new());
    }
    let table = doc["workspace"]
        .as_table_like_mut()
        .ok_or_else(|| invalid("invalid workspace table"))?;
    if !table.contains_key("members") {
        table.insert("members", value(toml_edit::Array::new()));
    }
    let array = table
        .get_mut("members")
        .and_then(toml_edit::Item::as_array_mut)
        .ok_or_else(|| invalid("invalid workspace members"))?;
    for member in members {
        if !array.iter().any(|v| v.as_str() == Some(member)) {
            array.push(member.as_str());
        }
    }
    Ok(doc.to_string())
}

const ANDROID_BUILD: &str = "_cross_target/folder-structures/generated/artefacts.toml";
const SDK_CONVENTIONS: &str = "kotlin-sdk/code-structures/kotlin/build/convention_plugins.toml";
const DEVELOPER: &str = "config/developer.toml";
const CLASSPATH_LOCK: &str = r#"buildscript {
    configurations.classpath { resolutionStrategy.activateDependencyLocking() }
    dependencyLocking { lockMode.set(LockMode.STRICT) }
}
"#;
const GRADLE_SETTINGS: &str = r#"pluginManagement {
    repositories {
        google { content { includeGroupByRegex("com[.]android.*|androidx[.].*|com[.]google[.]testing[.].*") } }
        mavenCentral()
        gradlePluginPortal()
    }
}
dependencyResolutionManagement {
    repositories {
        google()
        mavenCentral()
    }
}
"#;
const LOGIC_SETTINGS: &str = r#"gradle.beforeProject {
    dependencyLocking {
        lockAllConfigurations()
        lockMode.set(LockMode.STRICT)
    }
}
dependencyResolutionManagement {
    versionCatalogs { create("libs") { from(files("../gradle/libs.versions.toml")) } }
}
include(":convention")
"#;
const CONVENTION_BUILD: &str = r#"plugins {
    `kotlin-dsl`
}

repositories {
    google { content { includeGroupByRegex("com[.]android.*|androidx[.].*|com[.]google[.]testing[.].*") } }
    mavenCentral()
    gradlePluginPortal()
}

dependencies {
    // The current Android plugin requires Gradle 9.6 or later.
    val agp = if (GradleVersion.current() >= GradleVersion.version("9.6")) libs.versions.agp else libs.versions.agpCompat
    implementation("com.android.tools.build:gradle:${agp.get()}")
    implementation("org.jetbrains.kotlin:kotlin-gradle-plugin:${libs.versions.kotlin.get()}")
    implementation("org.jetbrains.kotlin:compose-compiler-gradle-plugin:${libs.versions.kotlin.get()}")
}
"#;
const FEATURE_PLUGIN: &str = r#"plugins {
    id("com.android.library")
    id("org.jetbrains.kotlin.plugin.compose")
}

val catalog = extensions.getByType<VersionCatalogsExtension>().named("libs")
val toolchain = catalog.findVersion("jvmToolchain").get().requiredVersion.toInt()
android {
    namespace = "{project_package}" + project.path.replace(':', '.').replace('-', '_')
    compileSdk = catalog.findVersion("compileSdk").get().requiredVersion.toInt()
    defaultConfig.minSdk = catalog.findVersion("minSdk").get().requiredVersion.toInt()
    compileOptions {
        sourceCompatibility = JavaVersion.toVersion(toolchain)
        targetCompatibility = JavaVersion.toVersion(toolchain)
    }
    testOptions.unitTests.isIncludeAndroidResources = true
    buildFeatures.compose = true
}
kotlin {
    jvmToolchain(toolchain)
}
dependencyLocking {
    lockAllConfigurations()
    lockMode.set(LockMode.STRICT)
}
dependencies {
    implementation(catalog.findLibrary("compose-runtime").get())
    testImplementation(catalog.findLibrary("junit4").get())
    testImplementation(catalog.findLibrary("robolectric").get())
}
"#;
// The convention template describes the root plugin but only supplies
// example sources for the plugins applied to individual SDK modules.
const SDK_RESOLVE: &str = r#"package sdk

import com.android.build.gradle.internal.res.Aapt2FromMaven
import org.gradle.api.GradleException
import org.gradle.api.Plugin
import org.gradle.api.Project
import org.gradle.api.artifacts.Configuration
import org.gradle.api.artifacts.FileCollectionDependency
import org.gradle.api.artifacts.VersionCatalogsExtension
import org.gradle.api.artifacts.component.ModuleComponentIdentifier
import org.gradle.api.artifacts.dsl.LockMode
import org.gradle.api.artifacts.result.UnresolvedDependencyResult
import org.gradle.api.services.BuildService
import org.gradle.api.services.BuildServiceParameters
import java.io.File

/** Combine results without accessing another project's model at execution time. */
abstract class ResolveLockedDependenciesSummary : BuildService<BuildServiceParameters.None> {
    private val artifacts = mutableSetOf<File>()
    private var projects = 0
    private var configurations = 0

    /**
     * Returns: A running summary of the project count, configuration count and distinct
     * external artifacts resolved across all projects processed so far.
     */
    @Synchronized
    fun record(count: Int, files: Set<File>): String {
        projects++
        configurations += count
        artifacts.addAll(files)
        return "$projects projects, $configurations configurations, ${artifacts.size} external artifacts"
    }
}

/** Register a local resolver per project and aggregate them at the root. */
class {Project}SdkResolvePlugin : Plugin<Project> {
    override fun apply(project: Project) {
        require(project == project.rootProject)
        val summary = project.gradle.sharedServices.registerIfAbsent(
            "lockedDependenciesSummary", ResolveLockedDependenciesSummary::class.java
        ) {}
        fun register(owner: Project) = owner.run {
            dependencyLocking.lockAllConfigurations()
            dependencyLocking.lockMode.set(LockMode.STRICT)
            // AGP adds its local platform jar lazily when compile tasks are realized.
            // Register the same bucket for lock-only runs so its empty module set is locked.
            pluginManager.withPlugin("com.android.library") {
                configurations.maybeCreate("androidApis").isCanBeConsumed = false
            }
            val aggregate = owner == project
            tasks.register("resolveLockedDependencies") {
                usesService(summary)
                notCompatibleWithConfigurationCache("Resolves the live project model")
                doLast {
                    val files = mutableSetOf<File>()
                    val failures = mutableMapOf<String, Throwable>()
                    fun resolve(name: String, source: () -> Configuration) {
                        try {
                            val configuration = source()
                            val graph = configuration.incoming.resolutionResult
                            graph.allDependencies.filterIsInstance<UnresolvedDependencyResult>()
                                .firstOrNull()?.let { throw it.failure }
                            // Validate the original locks before filtering task-backed local files.
                            val external = if (configuration.allDependencies.any { it is FileCollectionDependency }) {
                                configuration.copyRecursive { it !is FileCollectionDependency }.apply {
                                    resolutionStrategy.deactivateDependencyLocking()
                                    graph.allComponents.map { it.id }.filterIsInstance<ModuleComponentIdentifier>()
                                        .forEach { resolutionStrategy.force("${it.group}:${it.module}:${it.version}") }
                                }
                            } else configuration
                            files.addAll(external.incoming.artifactView {
                                componentFilter { it is ModuleComponentIdentifier }
                            }.files.files)
                        } catch (failure: Exception) {
                            failures[name] = failure
                        }
                    }
                    val local = owner.configurations.filter { it.isCanBeResolved }
                    val scripts = owner.buildscript.configurations.filter { it.isCanBeResolved }
                    local.forEach { resolve(it.name) { it } }
                    scripts.forEach { resolve("buildscript:${it.name}") { it } }
                    var tools = 0
                    if (aggregate) {
                        tools++
                        resolve("aapt2") {
                            val os = System.getProperty("os.name").lowercase()
                            val classifier = when {
                                os.startsWith("mac") -> "osx"
                                os.startsWith("windows") -> "windows"
                                else -> "linux"
                            }
                            val version = Aapt2FromMaven.Companion.DefaultAapt2Version.VERSION
                            owner.configurations.detachedConfiguration(
                                owner.dependencies.create("com.android.tools.build:aapt2:$version:$classifier")
                            )
                        }
                    }
                    if (owner.pluginManager.hasPlugin("com.google.devtools.ksp")) {
                        tools++
                        resolve("ksp") {
                            val libs = owner.extensions.getByType(VersionCatalogsExtension::class.java).named("libs")
                            fun version(name: String) = libs.findVersion(name).get().requiredVersion
                            val ksp = version("ksp")
                            val coordinates = listOf(
                                "com.google.devtools.ksp:symbol-processing-api:$ksp",
                                "com.google.devtools.ksp:symbol-processing-common-deps:$ksp",
                                "com.google.devtools.ksp:symbol-processing-aa-embeddable:$ksp",
                                "org.jetbrains.kotlin:kotlin-stdlib:${version("kotlin")}",
                                "org.jetbrains.kotlinx:kotlinx-coroutines-core-jvm:${version("coroutines")}",
                            )
                            owner.configurations.detachedConfiguration(
                                *coordinates.map { owner.dependencies.create(it) }.toTypedArray()
                            ).apply { isTransitive = false }
                        }
                    }
                    if (failures.isNotEmpty()) {
                        throw GradleException("Failed to resolve ${owner.path}: ${failures.keys}", failures.values.first())
                    }
                    logger.lifecycle("${owner.path}: ${local.size} project, ${scripts.size} buildscript, $tools tool configurations, ${files.size} external artifacts")
                    val total = summary.get().record(local.size + scripts.size + tools, files)
                    if (aggregate) logger.lifecycle("Total: $total")
                }
            }
        }
        val root = register(project)
        project.subprojects.forEach { child ->
            val task = register(child)
            root.configure { dependsOn(task) }
        }
    }
}
"#;

const DEPENDENCY_OWNERS: &str = r#"[exceptions]
libraries = [
    "org.jetbrains.kotlinx:kotlinx-coroutines-core",
    "org.jetbrains.kotlinx:kotlinx-coroutines-android",
]
"#;

fn catalog(facts: &Toml) -> Result<String> {
    let android = facts
        .get("android")
        .ok_or_else(|| invalid("missing Android build facts"))?;
    let tools = android
        .get("toolchain")
        .ok_or_else(|| invalid("missing Android toolchain"))?;
    let mut doc = DocumentMut::new();
    doc["versions"] = toml_edit::Item::Table(Table::new());
    for (name, row, key) in [
        ("kotlin", tools, "kotlin"),
        ("agp", tools, "agp"),
        ("jvmToolchain", tools, "jvm_toolchain"),
        ("jvmTarget", tools, "jvm_target"),
        ("minSdk", android, "min_sdk"),
        ("compileSdk", android, "compile_sdk"),
    ] {
        let version = match row.get(key) {
            Some(Toml::Integer(n)) => n.to_string(),
            Some(Toml::String(s))
                if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit() || b == b'.') =>
            {
                s.clone()
            }
            _ => return Err(invalid("invalid Android toolchain version")),
        };
        doc["versions"][name] = value(version);
    }
    doc["versions"]["agpCompat"] = value("9.1.1");
    doc["versions"]["sdk"] = value("1.0.0");
    doc["versions"]["ksp"] = value("2.3.12");
    doc["versions"]["coroutines"] = value("1.10.2");
    Ok(format!(
        r#"{doc}
[libraries]
compose-runtime = "androidx.compose.runtime:runtime:1.11.4"
coroutines = {{ module = "org.jetbrains.kotlinx:kotlinx-coroutines-core", version.ref = "coroutines" }}
junit-jupiter = "org.junit.jupiter:junit-jupiter:5.13.4"
junit-platform-launcher = "org.junit.platform:junit-platform-launcher:1.13.4"
junit4 = "junit:junit:4.13.2"
robolectric = "org.robolectric:robolectric:4.16"
"#
    ))
}

// The SDK ships the plugin classes and their shared helpers as a multi-file
// example. Only select known filenames. No template path becomes a destination.
fn sdk_class(example: &str, filename: &str, app: &Android, team: &str) -> Result<String> {
    let source = example
        .split("// android/build-logic/convention/src/main/kotlin/sdk/")
        .skip(1)
        .find_map(|chunk| {
            let (path, source) = chunk.split_once('\n')?;
            (path.trim() == filename).then_some(source.trim_end())
        })
        .ok_or_else(|| invalid("missing SDK convention class"))?;
    let mut source = source
        .replace("{Project}", &pascal(&app.name))
        .replace("{project}", &app.name)
        .replace("{project_package}", &app.package)
        .replace("{team}", team);
    if filename == "{Project}SdkFirewallPlugin.kt" {
        // Keep all declarable buckets, including resolvable ones. Exclude
        // only the tool inputs added by the language and Android plugins.
        source = source
            .replace(
                r#"private fun isTest(configuration: String): Boolean =
    configuration.startsWith("test") || configuration.startsWith("androidTest")"#,
                r#"private fun isTest(configuration: String, android: Boolean): Boolean =
    configuration.matches(Regex("test(Api|Implementation|CompileOnly|RuntimeOnly|AnnotationProcessor|CompileClasspath|RuntimeClasspath)")) ||
        (android && configuration.matches(Regex("test(Debug|Release)(Api|Implementation|CompileOnly|RuntimeOnly|AnnotationProcessor|CompileClasspath|RuntimeClasspath)"))) ||
        (android && configuration.matches(Regex("androidTest(Debug|Release)?(Api|Implementation|CompileOnly|RuntimeOnly|AnnotationProcessor|CompileClasspath|RuntimeClasspath)"))) ||
        (android && configuration.matches(Regex("(debug|release)(UnitTest|AndroidTest)(Api|Implementation|CompileOnly|RuntimeOnly|AnnotationProcessor)")))"#,
            )
            .replace("isTest(name)", "isTest(name, android)")
            .replace("isTest(configuration)", "isTest(configuration, android)")
            .replace("(Compile|Runtime)Classpath", "(Compile|Runtime|LintChecks)Classpath")
            .replace("val declared: Provider<List<String>> = provider {", r#"// AGP also creates declarable classpaths. Remember only its own
            // test component edges, by identity, including their inherited copies.
            val testedProjects = mutableMapOf<String, ProjectDependency>()
            listOf("com.android.library", "com.android.application").forEach { plugin ->
                pluginManager.withPlugin(plugin) {
                    extensions.getByType(com.android.build.api.variant.AndroidComponentsExtension::class.java)
                        .onVariants { variant ->
                            variant.nestedComponents.forEach { component ->
                                listOf(component.compileConfiguration, component.runtimeConfiguration)
                                    .filter { ANDROID_TEST_CLASSPATH.matches(it.name) }
                                    .forEach { input ->
                                        input.dependencies.withType(ProjectDependency::class.java)
                                            .firstOrNull { it.path == projectPath }
                                            ?.let { testedProjects[input.name] = it }
                                    }
                            }
                        }
                }
            }
            val declared: Provider<List<String>> = provider {"#)
            .replace("declaredDependencies(target, android.get())", "declaredDependencies(target, android.get(), testedProjects)")
            .replace("declaredDependencies(project: Project, android: Boolean)", "declaredDependencies(project: Project, android: Boolean, testedProjects: Map<String, ProjectDependency>)")
            .replace("when (dependency) {", r#"if (configuration.isCanBeResolved) {
                    // Some AGP versions mark test classpaths declarable. Check every
                    // direct declaration, but count inherited test libraries at their source.
                    if (android && !outgoing && ANDROID_TEST_CLASSPATH.matches(name) &&
                        (dependency is ExternalModuleDependency ||
                            dependency is ProjectDependency && dependency.path in TEST_PROJECTS && dependency.path != project.path) &&
                        dependency !in configuration.dependencies &&
                        configuration.hierarchy.any { isTest(it.name, android) && dependency in it.dependencies }
                    ) return@mapNotNull null
                    if (testedProjects[name] === dependency ||
                        name.endsWith("LintChecksClasspath") && configuration.extendsFrom.any {
                            testedProjects[it.name] === dependency
                        }
                    ) return@mapNotNull null
                    val coordinate = "${dependency.group}:${dependency.name}"
                    val tool = when (name) {
                        "kotlinCompilerClasspath", "kotlinAbiValidationCompatClasspath", "kotlinBuildToolsApiClasspath" ->
                            coordinate == "org.jetbrains.kotlin:kotlin-build-tools-compat" ||
                                coordinate == "org.jetbrains.kotlin:kotlin-build-tools-impl"
                        "kotlinKlibCommonizerClasspath" ->
                            coordinate == "org.jetbrains.kotlin:kotlin-klib-commonizer-embeddable"
                        "kotlinCompilerPluginClasspathMain", "kotlinCompilerPluginClasspathTest" ->
                            coordinate == "org.jetbrains.kotlin:kotlin-scripting-compiler-embeddable"
                        "androidLintTool" -> android && coordinate == "com.android.tools.lint:lint-gradle"
                        "unified-test-platform-gradle-work-action" -> android &&
                            coordinate == "com.android.tools.utp:gradle-work-action"
                        "androidJacocoAnt" -> android && coordinate == "org.jacoco:org.jacoco.ant"
                        "androidJdkImage", "androidApis" -> android && dependency is FileCollectionDependency &&
                            dependency.files.files.singleOrNull()?.let { jar ->
                                val expected = if (name == "androidJdkImage") "core-for-system-modules.jar" else "android.jar"
                                jar.name == expected && project.extensions.getByType(
                                    com.android.build.api.variant.AndroidComponentsExtension::class.java
                                ).sdkComponents.bootClasspath.get().any {
                                    it.asFile.name == "android.jar" && it.asFile.resolveSibling(expected) == jar
                                }
                            } == true
                        else -> android && name == "_internal-unified-test-platform-${dependency.name}" &&
                            dependency.group in setOf("com.android.tools.utp", "com.google.testing.platform")
                    }
                    if (tool) return@mapNotNull null
                }
                when (dependency) {"#)
            .replace("is ProjectDependency ->\n", "is ProjectDependency -> if (android && !configuration.isCanBeDeclared && configuration.isCanBeResolved &&\n                        !outgoing && ANDROID_TEST_CLASSPATH.matches(name) && dependency.path == project.path) null else\n");
    }
    source.push('\n');
    Ok(source)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Bool3 {
    True,
    False,
    Unknown,
}

impl Bool3 {
    fn not(self) -> Self {
        match self {
            Self::True => Self::False,
            Self::False => Self::True,
            Self::Unknown => Self::Unknown,
        }
    }
    fn and(self, other: Self) -> Self {
        match (self, other) {
            (Self::False, _) | (_, Self::False) => Self::False,
            (Self::True, Self::True) => Self::True,
            _ => Self::Unknown,
        }
    }
    fn or(self, other: Self) -> Self {
        match (self, other) {
            (Self::True, _) | (_, Self::True) => Self::True,
            (Self::False, Self::False) => Self::False,
            _ => Self::Unknown,
        }
    }
}

struct BoolParser<'a> {
    text: &'a str,
    pos: usize,
}

impl<'a> BoolParser<'a> {
    fn new(text: &'a str) -> Self {
        Self { text, pos: 0 }
    }
    fn skip(&mut self) {
        while let Some(c) = self.peek() {
            if !c.is_whitespace() {
                break;
            }
            self.pos += c.len_utf8();
        }
    }
    fn peek(&self) -> Option<char> {
        self.text[self.pos..].chars().next()
    }
    fn consume(&mut self, token: &str) -> bool {
        if self.text[self.pos..].starts_with(token) {
            self.pos += token.len();
            true
        } else {
            false
        }
    }
    fn parse(&mut self) -> Bool3 {
        let value = self.parse_or();
        self.skip();
        if self.pos == self.text.len() {
            value
        } else {
            Bool3::Unknown
        }
    }
    fn parse_or(&mut self) -> Bool3 {
        let mut value = self.parse_and();
        loop {
            self.skip();
            if self.consume("||") {
                value = value.or(self.parse_and());
            } else {
                return value;
            }
        }
    }
    fn parse_and(&mut self) -> Bool3 {
        let mut value = self.parse_equality();
        loop {
            self.skip();
            if self.consume("&&") {
                value = value.and(self.parse_equality());
            } else {
                return value;
            }
        }
    }
    fn parse_equality(&mut self) -> Bool3 {
        let mut value = self.parse_unary();
        loop {
            self.skip();
            let equal = self.consume("==");
            if !equal && !self.consume("!=") {
                return value;
            }
            let rhs = self.parse_unary();
            value = if matches!(value, Bool3::Unknown) || matches!(rhs, Bool3::Unknown) {
                Bool3::Unknown
            } else if (value == rhs) == equal {
                Bool3::True
            } else {
                Bool3::False
            };
        }
    }
    fn parse_unary(&mut self) -> Bool3 {
        self.skip();
        if self.consume("!") && !self.consume("=") {
            return self.parse_unary().not();
        }
        if self.consume("(") {
            let value = self.parse_or();
            self.skip();
            self.consume(")");
            return value;
        }
        self.skip();
        let start = self.pos;
        while let Some(c) = self.peek() {
            if c.is_alphanumeric() || c == '_' {
                self.pos += c.len_utf8();
            } else {
                break;
            }
        }
        match &self.text[start..self.pos] {
            "true" => Bool3::True,
            "false" => Bool3::False,
            _ => Bool3::Unknown,
        }
    }
}

fn apply_call_expression(rest: &str, visible: &str) -> Option<Bool3> {
    let mut pos = 0;
    let bytes = rest.as_bytes();
    let vis = visible.as_bytes();
    let skip = |pos: &mut usize| {
        while *pos < vis.len() && vis[*pos].is_ascii_whitespace() {
            *pos += 1;
        }
    };
    skip(&mut pos);
    if bytes.get(pos) == Some(&b'.') {
        pos += 1;
        skip(&mut pos);
    }
    let word = |pos: &mut usize| -> Option<&str> {
        let start = *pos;
        while *pos < bytes.len() && (bytes[*pos].is_ascii_alphanumeric() || bytes[*pos] == b'_') {
            *pos += 1;
        }
        (*pos > start).then(|| &rest[start..*pos])
    };
    if rest[pos..].starts_with("version") {
        let word_end = pos + 7;
        let boundary = bytes
            .get(word_end)
            .is_none_or(|b| !(b.is_ascii_alphanumeric() || *b == b'_'));
        if boundary {
            pos = word_end;
            skip(&mut pos);
            if bytes.get(pos) == Some(&b'(') {
                pos += symbols::group_len(&rest[pos..])?;
            } else if matches!(vis.get(pos), Some(b'"' | b'\'')) {
                let quote = vis[pos];
                pos += 1;
                while pos < vis.len() && vis[pos] != quote {
                    if vis[pos] == b'\\' {
                        pos += 1;
                    }
                    pos += 1;
                }
                if pos < vis.len() {
                    pos += 1;
                }
            } else {
                // An infix version may be a catalog accessor, e.g. libs.versions.sdk.get().
                word(&mut pos)?;
                loop {
                    skip(&mut pos);
                    if bytes.get(pos) == Some(&b'(') {
                        pos += symbols::group_len(&rest[pos..])?;
                    } else if bytes.get(pos) == Some(&b'.') {
                        let dot = pos;
                        pos += 1;
                        skip(&mut pos);
                        if word(&mut pos)? == "apply" {
                            pos = dot;
                            break;
                        }
                    } else {
                        break;
                    }
                }
            }
            skip(&mut pos);
            if bytes.get(pos) == Some(&b'.') {
                pos += 1;
                skip(&mut pos);
            }
        }
    }
    if !rest[pos..].starts_with("apply") {
        return Some(Bool3::True);
    }
    let apply_end = pos + 5;
    if bytes
        .get(apply_end)
        .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
    {
        return Some(Bool3::True);
    }
    pos = apply_end;
    skip(&mut pos);
    let expression = if bytes.get(pos) == Some(&b'(') {
        let len = symbols::group_len(&rest[pos..])?;
        let args = &rest[pos + 1..pos + len - 1];
        let trimmed = args.trim().trim_end_matches(',').trim_end();
        trimmed
            .strip_prefix("apply")
            .filter(|rest| rest.starts_with(|c: char| c.is_whitespace() || c == '='))
            .and_then(|rest| rest.trim_start().strip_prefix('='))
            .map(str::trim_start)
            .unwrap_or(trimmed)
    } else {
        if bytes.get(pos) == Some(&b'{') {
            return Some(Bool3::True);
        }
        let end = rest[pos..]
            .find(['\n', '\r', ';', '}'])
            .map_or(rest.len(), |offset| pos + offset);
        rest[pos..end].trim()
    };
    Some(BoolParser::new(expression).parse())
}

fn applies_plugin(script: &str, id: &str) -> Result<bool> {
    let code = symbols::mask(script, "kotlin")?;
    let visible = symbols::without_comments(script, "kotlin")?;
    let call = Regex::new(&format!(r#"^\s*id\s*\(\s*"{}"\s*\)"#, regex::escape(id))).unwrap();
    Ok(gradle_blocks(&code, "plugins").any(|block| {
        gradle_events(&code[block.clone()])
            .into_iter()
            .any(|event| {
                let GradleEvent::Statement(range) = event else {
                    return false;
                };
                let statement = block.start + range.start..block.start + range.end;
                code[statement.clone()].trim_start().starts_with("id")
                    && call.find(&visible[statement.clone()]).is_some_and(|m| {
                        let end = statement.start + m.end();
                        apply_call_expression(&code[end..], &visible[end..]) == Some(Bool3::True)
                    })
            })
    }))
}

fn normalized_code(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

enum GradleEvent {
    Block { head: String, body: Range<usize> },
    Statement(Range<usize>),
}

fn pending_guard(seg: &str) -> bool {
    let seg = seg.trim();
    if let Some(rest) = seg.strip_prefix("if")
        && !rest.starts_with(|c: char| c.is_alphanumeric() || c == '_')
    {
        let rest = rest.trim_start();
        if rest.starts_with('(')
            && let Some(len) = symbols::group_len(rest)
            && rest[len..].trim().is_empty()
        {
            return true;
        }
    }
    if let Some(rest) = seg.strip_prefix("else")
        && !rest.starts_with(|c: char| c.is_alphanumeric() || c == '_')
    {
        let rest = rest.trim_start();
        return rest.is_empty() || pending_guard(rest);
    }
    for keyword in ["for", "while", "when", "catch"] {
        if let Some(rest) = seg.strip_prefix(keyword)
            && !rest.starts_with(|c: char| c.is_alphanumeric() || c == '_')
        {
            let rest = rest.trim_start();
            if rest.starts_with('(')
                && let Some(len) = symbols::group_len(rest)
                && rest[len..].trim().is_empty()
            {
                return true;
            }
        }
    }
    false
}

fn gradle_events(code: &str) -> Vec<GradleEvent> {
    let bytes = code.as_bytes();
    let mut events = Vec::new();
    let mut segment_start = 0usize;
    let mut i = 0usize;
    let mut paren = 0usize;
    let mut bracket = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'(' => {
                paren += 1;
                i += 1;
            }
            b')' => {
                paren = paren.saturating_sub(1);
                i += 1;
            }
            b'[' => {
                bracket += 1;
                i += 1;
            }
            b']' => {
                bracket = bracket.saturating_sub(1);
                i += 1;
            }
            b'{' if paren == 0 && bracket == 0 => {
                let Some(len) = symbols::group_len(&code[i..]) else {
                    break;
                };
                let raw_head = code[segment_start..i].trim();
                events.push(GradleEvent::Block {
                    head: normalized_code(raw_head),
                    body: i + 1..i + len - 1,
                });
                i += len;
                segment_start = i;
            }
            b'}' if paren == 0 && bracket == 0 => {
                i += 1;
                segment_start = i;
            }
            b';' if paren == 0 && bracket == 0 => {
                let segment = code[segment_start..i].trim();
                if !segment.is_empty() {
                    events.push(GradleEvent::Statement(segment_start..i));
                }
                i += 1;
                segment_start = i;
            }
            b'\n' if paren == 0 && bracket == 0 => {
                let segment = code[segment_start..i].trim();
                let next = code[i + 1..].trim_start();
                let last = segment.chars().last();
                let incomplete = !segment.ends_with(".*")
                    && last.is_some_and(|c| {
                        matches!(
                            c,
                            '.' | ','
                                | '='
                                | '('
                                | '+'
                                | '-'
                                | '*'
                                | '/'
                                | '%'
                                | '&'
                                | '|'
                                | '?'
                                | ':'
                        )
                    });
                let continues = segment.is_empty()
                    || incomplete
                    || pending_guard(segment)
                    || next.starts_with('.')
                    || next.starts_with("?.")
                    || next.starts_with("?:");
                if !continues {
                    events.push(GradleEvent::Statement(segment_start..i));
                    segment_start = i + 1;
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    if segment_start < bytes.len() {
        let segment = code[segment_start..].trim();
        if !segment.is_empty() {
            events.push(GradleEvent::Statement(segment_start..code.len()));
        }
    }
    events
}

// Only direct, unconditional blocks count as evidence. Skip the contents of
// other blocks, including callbacks and conditional branches.
fn gradle_blocks(code: &str, name: &str) -> impl Iterator<Item = Range<usize>> {
    gradle_events(code)
        .into_iter()
        .filter_map(move |event| match event {
            GradleEvent::Block { head, body } if head == name => Some(body),
            _ => None,
        })
}

static DISABLE_LOCK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:(?:deactivateDependencyLocking|unlockAllConfigurations|lockMode\s*\.\s*unset)\s*\(|LockMode\s*\.\s*(?:LENIENT|DEFAULT)\b)").unwrap()
});

// Descend only through unconditional DSL receivers. A reference to
// LockMode.STRICT in another call does not set the property.
fn locking_statements(code: &str, prefix: &str, activated: &mut bool, strict: &mut bool) {
    for event in gradle_events(code) {
        match event {
            GradleEvent::Block { head, body } => {
                let receiver = format!("{prefix}{head}.");
                if matches!(
                    receiver.as_str(),
                    "configurations.classpath."
                        | "configurations.classpath.resolutionStrategy."
                        | "dependencyLocking."
                ) {
                    locking_statements(&code[body], &receiver, activated, strict);
                }
            }
            GradleEvent::Statement(range) => {
                let statement = format!("{prefix}{}", normalized_code(&code[range]));
                *activated |= statement
                    == "configurations.classpath.resolutionStrategy.activateDependencyLocking()";
                if let Some(setter) = statement.strip_prefix("dependencyLocking.lockMode") {
                    *strict = matches!(
                        setter,
                        ".set(LockMode.STRICT)" | ".set(LockMode.STRICT,)" | "=LockMode.STRICT"
                    );
                }
            }
        }
    }
}

fn script_locking(code: &str) -> bool {
    let mut activated = false;
    let mut strict = false;
    // A callback or conditional anywhere in the script can undo a direct
    // activation. Only unconditional buildscript statements prove it.
    if DISABLE_LOCK.is_match(code) {
        return false;
    }
    for body in gradle_blocks(code, "buildscript") {
        locking_statements(&code[body], "", &mut activated, &mut strict);
    }
    activated && strict
}

struct Android {
    name: String,
    package: String,
    source: &'static str,
    rules: Toml,
}

impl Android {
    fn load(compiler: &mut Compiler, target: &str) -> Result<Option<Self>> {
        let config = compiler.optional_metadata(PROJECT)?;
        let project = config.as_ref().and_then(|v| v.get("project"));
        let name = project.map_or("", |v| field(v, "name"));
        let package = project.map_or("", |v| field(v, "kotlin_base_package"));
        let valid_name = identifier(name, true) && identifier(&pascal(name), true);
        let valid_package = package.split('.').all(|part| identifier(part, true));
        if !valid_name {
            compiler.plan.question("project", PROJECT, "project.name");
        }
        if !valid_package {
            compiler
                .plan
                .question("project", PROJECT, "project.kotlin_base_package");
        }
        if !valid_name || !valid_package {
            return Ok(None);
        }
        let (source, rules) = if target == "kotlin-app" {
            (APP_MODULES, compiler.optional_metadata(APP_MODULES)?)
        } else {
            (
                SDK_SETUP,
                compiler
                    .graph
                    .document_at(SDK_SETUP)
                    .is_some()
                    .then(|| compiler.metadata(SDK_SETUP))
                    .transpose()?,
            )
        };
        let Some(rules) = rules else {
            compiler
                .plan
                .question("plugin", source, "Declare the Gradle convention plugins");
            return Ok(None);
        };
        Ok(Some(Self {
            name: name.into(),
            package: package.into(),
            source,
            rules,
        }))
    }

    // Each precompiled script is registered under the ID from the setup
    // rules. Its implementation lives in a separate, user-editable class.
    fn sdk_script(&self, kind: &str) -> Result<(String, String)> {
        if !matches!(
            kind,
            "jvm" | "android" | "publishing" | "firewall" | "resolve"
        ) {
            return Err(invalid("unsupported SDK convention"));
        }
        let class = format!("{{Project}}Sdk{}Plugin", pascal(kind));
        let mut script = format!(
            "apply<sdk.{}>()\n",
            class.replace("{Project}", &pascal(&self.name))
        );
        if matches!(kind, "jvm" | "android") {
            script.push_str(
                r#"val catalog = extensions.getByType<VersionCatalogsExtension>().named("libs")
dependencies.add("implementation", catalog.findLibrary("coroutines").get())
"#,
            );
            if kind == "jvm" {
                script.push_str("dependencies.add(\"testImplementation\", catalog.findLibrary(\"junit-jupiter\").get())\n");
            }
        }
        Ok((script, format!("{class}.kt")))
    }

    fn plugins(&self, gradle_path: &str, kind: &str, plan: &mut ChangePlan) -> Option<Vec<String>> {
        let mut plugins = vec![];
        if self.source == APP_MODULES {
            if let Some(row) = app_module(&self.rules, gradle_path) {
                if !app_module_eligible(row) {
                    plan.warn("out_of_phase", self.source, gradle_path);
                    return None;
                }
                plugins.push(field(row, "plugin"));
            } else {
                plan.question(
                    "plugin",
                    self.source,
                    &format!("Declare one module for {gradle_path}"),
                );
                return None;
            }
        } else {
            let suffix = match kind {
                "kotlin(\"jvm\")" => ".sdk.jvm",
                "com.android.library" => ".sdk.android",
                _ => {
                    plan.question(
                        "plugin",
                        self.source,
                        &format!("Choose a project kind for {gradle_path}"),
                    );
                    return None;
                }
            };
            let ids = self
                .rules
                .get("convention_plugins")
                .and_then(|table| table.get("ids"))
                .map(entries)
                .unwrap_or_default();
            for ending in [suffix, ".sdk.publishing", ".sdk.firewall", ".sdk.resolve"] {
                let id = ids
                    .iter()
                    .filter_map(Toml::as_str)
                    .map(|s| s.split(':').next().unwrap().trim())
                    .find(|id| id.ends_with(ending));
                plugins.push(id.unwrap_or(""));
            }
        }
        let mut ids = Vec::new();
        for pattern in plugins {
            let plugin = pattern.replace("{project}", &self.name);
            if !plugin.split('.').all(|s| {
                !s.is_empty()
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            }) {
                plan.question(
                    "plugin",
                    self.source,
                    &format!("Declare convention plugins for {gradle_path}"),
                );
                return None;
            }
            ids.push(plugin);
        }
        Some(ids)
    }
}

struct LayerFiles {
    dir: String,
    project_kind: String,
    sources: Vec<String>,
    artifacts: Vec<(String, String)>,
}

pub(super) fn swift_target(target: &str) -> bool {
    matches!(
        target,
        "swift-sdk" | "swift-app" | "macos-app" | "watchos-app"
    )
}

fn default_layer(target: &str) -> &'static str {
    match target {
        "kotlin-app" | "wear-app" | "swift-app" | "macos-app" | "watchos-app" => "presentation",
        _ => "domain",
    }
}

fn today() -> Result<String> {
    let elapsed = std::time::SystemTime::UNIX_EPOCH
        .elapsed()
        .map_err(|_| invalid("system clock predates the Unix epoch"))?;
    creation_date(elapsed.as_secs() / 86_400)
}

// UTC calendar date in the shared stakeholder metadata format.
fn creation_date(mut days_since_epoch: u64) -> Result<String> {
    for year in 1970..=9999 {
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let days = if leap { 366 } else { 365 };
        if days_since_epoch >= days {
            days_since_epoch -= days;
            continue;
        }
        let february = if leap { 29 } else { 28 };
        let months = "Jan Feb Mar Apr May Jun Jul Aug Sep Oct Nov Dec".split_whitespace();
        for (month, length) in months.zip([31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]) {
            if days_since_epoch < length {
                let day = days_since_epoch + 1;
                let suffix = match day {
                    1 | 21 | 31 => "st",
                    2 | 22 => "nd",
                    3 | 23 => "rd",
                    _ => "th",
                };
                return Ok(format!("{day}{suffix}-{month}-{year}"));
            }
            days_since_epoch -= length;
        }
    }
    Err(invalid("creation date outside the supported range"))
}

impl Compiler {
    fn layer_files(
        &mut self,
        target: &str,
        args: &Args,
        module: &str,
        layer: &str,
        android: Option<&Android>,
        has_lock: bool,
    ) -> Result<Option<LayerFiles>> {
        let (kind, name, feature) = (
            args.kind.as_deref().unwrap_or_default(),
            args.name.as_deref().unwrap_or_default(),
            args.feature.as_deref().unwrap_or_default(),
        );
        let kotlin = android.is_some() || target == "wear-app";
        let swift = swift_target(target);
        let Some((folder, code)) = self.layout(target, layer)? else {
            if kind != "repo" {
                return Err(invalid("no matching folder and code template for layer"));
            }
            self.plan.issue(
                "missing_layout",
                &format!("{target}/folder-structures"),
                &format!("Choose a template and output path for {target} {module}/{layer}"),
            );
            return Ok(None);
        };
        let layout = self.metadata(&folder)?;
        let template = self.metadata(&code)?;
        let mut sources = vec![folder, code.clone(), REGISTRY.into(), PRODUCT.into()];
        if has_lock {
            sources.push(FEATURES.into());
        }
        let paths = layout
            .get("paths")
            .ok_or_else(|| invalid("missing layout paths"))?;
        let pattern = field(
            paths,
            match target {
                "kotlin-app" | "wear-app" | "swift-app" | "macos-app" => "feature_path",
                "swift-sdk" => "sources_path",
                "watchos-app" => "ui_path",
                _ => "app_path",
            },
        );
        if pattern.is_empty() {
            return Err(invalid("missing layer source path"));
        }
        let artifact = if matches!(kind, "artifact" | "feature") {
            name
        } else {
            module
        };
        let mut slots = bindings(
            module,
            layer,
            artifact,
            if kind == "feature" { name } else { feature },
        );
        if swift || target == "wear-app" {
            let config = self.optional_metadata(PROJECT)?;
            let project = config.as_ref().and_then(|v| v.get("project"));
            sources.push(PROJECT.into());
            if swift {
                let project = project.map_or("", |p| field(p, "name"));
                if !valid_name(project, target, false) {
                    self.plan.question("project", PROJECT, "project.name");
                    return Ok(None);
                }
                slots.insert("Project".into(), json!(pascal(project)));
                slots.insert(
                    "swift_module_prefix".into(),
                    json!(format!("{}Sdk", pascal(project))),
                );
                slots.insert("Feature".into(), json!(pascal(module)));
            } else {
                let package = project.map_or("", |p| field(p, "kotlin_base_package"));
                if !package.split('.').all(|part| identifier(part, true)) {
                    self.plan
                        .question("project", PROJECT, "project.kotlin_base_package");
                    return Ok(None);
                }
                slots.insert(
                    "project_package_path".into(),
                    json!(package.replace('.', "/")),
                );
            }
        } else if let Some(app) = android {
            sources.extend([PROJECT.into(), app.source.into()]);
            slots.insert(
                "project_package_path".into(),
                json!(app.package.replace('.', "/")),
            );
            slots.insert("project_package".into(), json!(app.package));
            slots.insert("project".into(), json!(app.name));
        }
        let mut missing = BTreeSet::new();
        let dir = render::substitute(pattern, &slots, &mut missing)?;
        if (swift
            || matches!(
                target,
                "wear-app" | "typescript-sdk" | "rust-runtime" | "wasm-runtime"
            ))
            && !self
                .roots(target)
                .iter()
                .any(|root| trace::under(&dir, root))
        {
            return Err(invalid("source path outside selected target"));
        }
        let files = layout
            .get("files")
            .ok_or_else(|| invalid("missing layout files"))?;
        let main = if kotlin && field(files, "name_pattern").ends_with(".kt") {
            field(files, "name_pattern")
        } else {
            field(files, "main_file")
        };
        let companion = field(files, "companion_file");
        let mut artifacts = vec![];
        for (index, file) in [main, companion].into_iter().enumerate() {
            if index > 0 && (!kotlin || file.is_empty()) {
                continue;
            }
            // A worked example may depend on sibling declarations. In a new
            // module use its independently buildable scaffold when supplied.
            let mut raw = match template
                .get("template")
                .and_then(|t| t.get("scaffold"))
                .and_then(Toml::as_str)
            {
                Some(text) => text.to_owned(),
                None => render::template(&template, "skeleton", index, &slots)?,
            };
            if target == "watchos-app"
                && let Some(doc) = template
                    .get("documentation")
                    .and_then(|d| d.get("scaffold_doc"))
                    .and_then(Toml::as_str)
            {
                slots.insert("Created_on".into(), json!(today()?));
                let developer = self.optional_metadata(DEVELOPER)?;
                let author = developer
                    .as_ref()
                    .and_then(|doc| doc.get("developer"))
                    .map(|dev| field(dev, "name").trim())
                    .filter(|name| {
                        !name.is_empty()
                            && name
                                .chars()
                                .all(|c| c.is_alphanumeric() || " ._-'’".contains(c))
                    })
                    .unwrap_or("hachi");
                slots.insert("Created_by".into(), json!(author));
                sources.push(DEVELOPER.into());
                raw.insert_str(0, doc);
            }
            let body = render::substitute(&raw, &slots, &mut missing)?;
            let file = render::substitute(file, &slots, &mut missing)?;
            if !missing.is_empty() {
                for slot in missing {
                    self.plan.question("placeholder", &code, &slot);
                }
                return Ok(None);
            }
            let extension = if kotlin {
                ".kt"
            } else if swift {
                ".swift"
            } else if target == "typescript-sdk" {
                ".ts"
            } else {
                ".rs"
            };
            let stem = file
                .strip_suffix(extension)
                .ok_or_else(|| invalid("invalid artifact extension in layout"))?;
            if dir::component_problem(&file).is_some() || !identifier(stem, kotlin) {
                return Err(invalid("invalid artifact identifier in layout"));
            }
            artifacts.push((file, body));
        }

        Ok(Some(LayerFiles {
            dir,
            sources,
            artifacts,
            project_kind: field(paths, "project_kind").into(),
        }))
    }

    fn scaffold_modules(
        &mut self,
        target: &str,
        args: &Args,
        feature: &str,
        scope: &FeatureScope<'_>,
    ) -> Vec<(String, Vec<String>)> {
        let (kind, name) = (
            args.kind.as_deref().unwrap_or_default(),
            args.name.as_deref().unwrap_or_default(),
        );
        let mut modules: Vec<_> = self
            .graph
            .scope
            .modules
            .iter()
            .filter(|m| {
                m.target == target
                    && (kind != "module" || m.name == name)
                    && (feature.is_empty() || m.features.iter().any(|f| f == feature))
            })
            .collect();
        let declared = !modules.is_empty();
        modules.retain(|m| scope.module_eligible(m));
        if modules.is_empty() && declared {
            self.plan.warn(
                "out_of_phase",
                PRODUCT,
                "No matching modules are in the active phase",
            );
            return vec![];
        }
        if matches!(kind, "artifact" | "layer") {
            let owners = scope
                .owners
                .get(feature)
                .and_then(|owners| owners.get(target))
                .map(Vec::as_slice)
                .unwrap_or_default();
            if let [owner] = owners {
                modules.retain(|m| m.name == *owner);
            }
            if modules.len() > 1
                || (!feature.is_empty()
                    && (scope.rows.len() != 1 || owners.len() != 1 || modules.is_empty()))
            {
                self.plan.question(
                    "missing_owner",
                    FEATURES,
                    &format!("Choose one active {target} owner for {name}"),
                );
                return vec![];
            }
        }
        if !feature.is_empty() && modules.is_empty() {
            self.plan.question(
                "missing_binding",
                PRODUCT,
                &format!("Identify a {target} module for {feature}"),
            );
            return vec![];
        }
        if modules.is_empty() || (kind == "feature" && feature.is_empty()) {
            if (target == "rust-backend" && scope.deferred_backend.contains(name))
                || self
                    .graph
                    .scope
                    .modules
                    .iter()
                    .any(|m| m.target == target && m.name == name && !scope.module_eligible(m))
            {
                self.plan.warn(
                    "out_of_phase",
                    PRODUCT,
                    "Requested module is outside the active phase",
                );
                return vec![];
            }
            let layer = default_layer(target);
            return vec![(name.to_owned(), vec![layer.into()])];
        }
        modules
            .into_iter()
            .map(|m| (m.name.clone(), m.layers.clone()))
            .collect()
    }

    fn library_path(&mut self, manifest_path: &str, default: &str) -> Result<Option<String>> {
        let existing = self.existing(manifest_path)?;
        let manifest_doc = existing
            .as_deref()
            .map(|text| parse(text, manifest_path))
            .transpose()?;
        if manifest_doc.as_ref().is_some_and(|doc| {
            doc.get("lib").is_none()
                && doc
                    .get("package")
                    .and_then(|p| p.get("autolib"))
                    .and_then(Toml::as_bool)
                    == Some(false)
        }) {
            self.plan.issue(
                "conflicting_module",
                manifest_path,
                "Declare a library target or enable library discovery",
            );
            return Ok(None);
        }
        let library = manifest_doc
            .as_ref()
            .and_then(|doc| doc.get("lib"))
            .and_then(|lib| lib.get("path"));
        let lib_path = library.map_or(Some(default.to_owned()), |v| {
            v.as_str().and_then(|s| path(s).ok())
        });
        let Some(lib_path) = lib_path.filter(|p| p.ends_with(".rs")) else {
            self.plan.issue(
                "conflicting_module",
                manifest_path,
                "Choose a crate-relative Rust library path",
            );
            return Ok(None);
        };
        Ok(Some(lib_path))
    }

    // Return whether the proposed file still has the generated contents.
    fn seed(&mut self, path: &str, target: &str, text: String, sources: &[String]) -> Result<bool> {
        let old = self.existing(path)?;
        let generated = old.as_ref().is_none_or(|s| s == &text);
        if !generated {
            self.plan
                .warn("existing_file", path, "Preserving existing implementation");
        }
        self.propose(
            path,
            target,
            old.as_deref(),
            old.clone().unwrap_or(text),
            sources.iter().cloned(),
        )?;
        Ok(generated)
    }

    fn build_logic(
        &mut self,
        prefix: &str,
        app: &Android,
        plugins: BTreeMap<String, String>,
    ) -> Result<bool> {
        let logic = format!("{prefix}android/build-logic");
        let logic_settings = format!("{CLASSPATH_LOCK}{LOGIC_SETTINGS}");
        let skeleton = [
            (
                format!("{logic}/settings.gradle.kts"),
                logic_settings.as_str(),
                "include(\":convention\")\n",
            ),
            (
                format!("{logic}/convention/build.gradle.kts"),
                CONVENTION_BUILD,
                "plugins {\n    `kotlin-dsl`\n}\n\nrepositories {\n    gradlePluginPortal()\n    mavenCentral()\n}\n",
            ),
        ];
        let mut shared = Vec::new();
        for (path, text, previous) in skeleton {
            let existing = self.existing(&path)?;
            if existing
                .as_ref()
                .is_some_and(|s| s != text && s != previous)
            {
                self.plan.question(
                    "plugin",
                    &path,
                    &format!(
                        "Include build-logic and register {} in the existing build",
                        plugins.keys().cloned().collect::<Vec<_>>().join(", ")
                    ),
                );
                return Ok(false);
            }
            shared.push((path, text, existing));
        }
        let versions = catalog(&self.metadata(ANDROID_BUILD)?)?;
        let catalog_path = format!("{prefix}android/gradle/libs.versions.toml");
        if !self.seed(&catalog_path, ARBITER, versions, &[ANDROID_BUILD.into()])? {
            self.plan.question(
                "plugin",
                &catalog_path,
                "Reconcile the existing version catalog with the convention dependencies",
            );
        }
        for (path, text, existing) in shared {
            self.propose(
                &path,
                ARBITER,
                existing.as_deref(),
                text.into(),
                [REGISTRY.into()],
            )?;
        }

        // Gradle preserves an existing empty settings classpath during --write-locks,
        // but omits it when creating a new lockfile. Never overwrite resolved entries.
        for dir in [format!("{prefix}android"), logic.clone()] {
            let path = format!("{dir}/settings-gradle.lockfile");
            let old = self.existing(&path)?;
            if old.as_ref().is_some_and(|text| {
                let lines: Vec<_> = text
                    .lines()
                    .filter(|line| !line.is_empty() && !line.starts_with('#'))
                    .collect();
                let invalid = lines.iter().any(|line| {
                    line.split_once('=').is_none_or(|(key, names)| {
                        let valid_key = key == "empty"
                            || (key.split(':').count() == 3
                                && key.split(':').all(|part| {
                                    !part.is_empty() && !part.contains(char::is_whitespace)
                                }));
                        !valid_key
                            || names.contains('=')
                            || names.split(',').any(|name| {
                                name.is_empty() || name.chars().any(char::is_whitespace)
                            })
                    })
                });
                let has_classpath = lines
                    .iter()
                    .filter_map(|line| line.split_once('='))
                    .any(|(_, names)| names.split(',').any(|name| name == "classpath"));
                invalid || !has_classpath
            }) {
                self.plan.question(
                    "plugin",
                    &path,
                    "Reconcile missing settings classpath lock state",
                );
            }
            let lock = old
                .clone()
                .unwrap_or_else(|| "empty=classpath,incomingCatalogForLibs0\n".into());
            self.propose(&path, ARBITER, old.as_deref(), lock, [REGISTRY.into()])?;
        }
        let root = format!("{logic}/convention/src/main/kotlin");
        let mut classes = BTreeSet::new();
        for (id, owner) in plugins {
            let (package, source, script, class) = if owner == "kotlin-app" {
                (
                    "app",
                    APP_MODULES,
                    FEATURE_PLUGIN.replace("{project_package}", &app.package),
                    None,
                )
            } else {
                let kind = id.rsplit('.').next().unwrap();
                let (script, class) = app.sdk_script(kind)?;
                ("sdk", SDK_SETUP, script, Some(class))
            };
            if owner == "kotlin-sdk" && id.ends_with(".sdk.resolve") {
                let path = format!("{prefix}android/build.gradle.kts");
                let build = format!("{CLASSPATH_LOCK}plugins {{\n    id(\"{id}\")\n}}\n");
                if !self.seed(&path, ARBITER, build, &[SDK_SETUP.into()])? {
                    let existing = self.existing(&path)?;
                    let applied = existing
                        .as_deref()
                        .map(|s| applies_plugin(s, &id))
                        .transpose()?
                        .unwrap_or(false);
                    if !applied {
                        self.plan.question(
                            "plugin",
                            &path,
                            &format!("Apply {id} in the root build"),
                        );
                    } else {
                        let locked = existing
                            .as_deref()
                            .map(|s| symbols::mask(s, "kotlin"))
                            .transpose()?
                            .map(|code| script_locking(&code))
                            .unwrap_or(false);
                        if !locked {
                            self.plan.question(
                                "plugin",
                                &path,
                                "Enable strict buildscript classpath locking in the root build",
                            );
                        }
                    }
                }
            }
            let path = format!("{root}/{package}/{id}.gradle.kts");
            let existing = self.existing(&path)?;
            // Upgrade the exact generated placeholder, preserving local scripts.
            let content = if let Some(old) = &existing
                && old != &script
                && old != "plugins {\n    base\n}\n"
            {
                self.plan
                    .warn("existing_file", &path, "Preserving existing implementation");
                old.clone()
            } else {
                if let Some(class) = class {
                    classes.insert("SdkCatalog.kt".to_owned());
                    if id.ends_with(".android") {
                        classes.insert("RobolectricTestHome.kt".to_owned());
                    }
                    if id.ends_with(".firewall") {
                        self.seed(
                            &format!("{prefix}android/sdk/dependency-owners.toml"),
                            &owner,
                            DEPENDENCY_OWNERS.into(),
                            &[SDK_SETUP.into()],
                        )?;
                    }
                    classes.insert(class);
                }
                script
            };
            self.propose(
                &path,
                &owner,
                existing.as_deref(),
                content,
                [REGISTRY.into(), PROJECT.into(), source.into()],
            )?;
        }
        if !classes.is_empty() {
            let templates = self.metadata(SDK_CONVENTIONS)?;
            let example = templates
                .get("examples")
                .map_or("", |e| field(e, "output_example"));
            let developer = self.optional_metadata(DEVELOPER)?;
            let team = developer
                .as_ref()
                .and_then(|d| d.get("developer"))
                .map(|d| field(d, "team"))
                .filter(|s| {
                    !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || " ._-".contains(c))
                })
                .unwrap_or(&app.name);
            for template in classes {
                let file = template.replace("{Project}", &pascal(&app.name));
                let source = if template == "{Project}SdkResolvePlugin.kt" {
                    SDK_RESOLVE.replace("{Project}", &pascal(&app.name))
                } else {
                    sdk_class(example, &template, app, team)?
                };
                self.seed(
                    &format!("{root}/sdk/{file}"),
                    "kotlin-sdk",
                    source,
                    &[SDK_CONVENTIONS.into(), PROJECT.into(), DEVELOPER.into()],
                )?;
            }
        }
        Ok(true)
    }

    // Node ESM resolves TypeScript sources through their emitted .js names.
    fn typescript_barrel(&mut self, dir: &str, file: &str, sources: &[String]) -> Result<()> {
        let barrel = format!("{dir}/index.ts");
        let old = self.existing(&barrel)?;
        let mut content = old.clone().unwrap_or_default();
        let stem = file.trim_end_matches(".ts");
        let export = format!("export * from \"./{stem}.js\";");
        let visible = symbols::without_comments(&content, "typescript")?;
        if !visible.lines().any(|line| line.trim() == export) {
            if !content.is_empty() && !content.ends_with('\n') {
                content.push('\n');
            }
            content.push_str(&export);
            content.push('\n');
        }
        self.propose(
            &barrel,
            "typescript-sdk",
            old.as_deref(),
            content,
            sources.iter().cloned(),
        )
    }

    fn layout(&mut self, target: &str, layer: &str) -> Result<Option<(String, String)>> {
        let prefix = format!("{target}/folder-structures/{layer}/");
        let category = match (target, layer) {
            ("kotlin-app" | "wear-app", _) => "screens",
            ("swift-app" | "macos-app", "presentation") => "ui_models",
            ("watchos-app", "presentation") => "viewmodels",
            ("kotlin-sdk" | "swift-sdk", "domain") => "specifications",
            (_, "domain") => "entities",
            (_, "application") => "dtos",
            ("rust-sdk", "presentation") => "callbacks",
            ("kotlin-sdk", "infrastructure") => "constants",
            (_, "infrastructure") => "adapters",
            (_, "api") => "models",
            _ => "requests",
        };
        let templates = match target {
            "kotlin-app" | "wear-app" => "kotlin/features/_template",
            "kotlin-sdk" => "kotlin/modules/_template",
            "swift-sdk" => "swift/modules/_template",
            "swift-app" | "macos-app" => "swift/features/_template",
            "watchos-app" => "swift/presentation/_template",
            "rust-backend" | "rust-sdk" | "rust-runtime" | "wasm-runtime" => {
                "rust/modules/_template"
            }
            "cpp-backend" | "cpp-sdk" | "cpp-runtime" => "cpp/modules/_template",
            "c-backend" | "c-sdk" | "c-runtime" => "c/modules/_template",
            "goose-backend" | "goose-sdk" | "goose-runtime" => "goose/modules/_template",
            "typescript-sdk" => "typescript/modules/_template",
            // Desktop's [paths].folder describes a fixed shell layout, not a
            // parameterized Cargo module that this generator can register.
            _ => return Ok(None),
        };
        let mut candidates = vec![];
        let graph = self.graph.clone();
        for n in graph
            .graph
            .node_weights()
            .filter(|n| n.kind == Kind::FolderStructure)
        {
            let folder = n.path.strip_prefix("product/overrides/").unwrap_or(&n.path);
            let Some(rel) = folder.strip_prefix(&prefix) else {
                continue;
            };
            let base = format!("{target}/code-structures/{templates}");
            let code = if matches!(target, "rust-runtime" | "wasm-runtime" | "typescript-sdk") {
                // These layouts point at a specific template within the
                // category, relative to the module's layer.
                let layout = self.metadata(&n.path)?;
                let Some(template) = layout
                    .get("files")
                    .and_then(|f| f.get("template"))
                    .and_then(Toml::as_str)
                else {
                    continue;
                };
                format!("{base}/{layer}/{}", path(template)?)
            } else if target == "watchos-app" && layer == "presentation" {
                format!("{base}/{rel}")
            } else {
                format!("{base}/{layer}/{rel}")
            };
            let over = format!("product/overrides/{code}");
            let code = if self.graph.document_at(&over).is_some() {
                over
            } else {
                code
            };
            if self.graph.document_at(&code).is_some() {
                candidates.push((n.id != category, folder == n.path, n.path.clone(), code));
            }
        }
        Ok(candidates
            .into_iter()
            .min()
            .map(|(_, _, folder, code)| (folder, code)))
    }

    pub(super) fn scaffold(mut self, args: &Args) -> Result<Value> {
        if args.kind.as_deref().unwrap_or_default() == "oss" {
            return self.oss(args.license.as_deref().unwrap_or_default());
        }
        let (target, kind, name, feature) = (
            args.target.as_deref().unwrap_or_default(),
            args.kind.as_deref().unwrap_or_default(),
            args.name.as_deref().unwrap_or_default(),
            args.feature.as_deref().unwrap_or_default(),
        );
        let prefix = if args.output_dir.is_some() {
            format!("{}/", path(args.output_dir.as_deref().unwrap_or_default())?)
        } else {
            String::new()
        };
        let scope = match kind {
            "repo" => "repository",
            "workspace" | "target" => "target",
            "layer" => "module",
            s => s,
        };
        let targets = if kind == "repo" {
            self.graph.active_targets().to_vec()
        } else {
            vec![target.into()]
        };
        let lock = self.feature_lock()?;
        // A declared ID passed as the name selects the same feature as an
        // explicit argument. Keep free-form names available for new features.
        let by_name = kind == "feature" && feature.is_empty();
        let mut features = FeatureScope::new(lock.as_ref(), if by_name { name } else { feature });
        let feature = if by_name
            && (features.declares(name)
                || self
                    .graph
                    .scope
                    .modules
                    .iter()
                    .any(|m| m.features.iter().any(|f| f == name)))
        {
            name
        } else {
            if by_name {
                features = FeatureScope::new(lock.as_ref(), "");
            }
            feature
        };
        self.plan.scope = Scope::Scaffold {
            kind: scope.into(),
            target: target.into(),
            name: name.into(),
            feature: (!feature.is_empty()).then(|| feature.into()),
        };
        let graph = self.graph.clone();
        let modules = self.check_modules(
            graph
                .scope
                .modules
                .iter()
                .filter(|m| targets.contains(&m.target) || target == ARBITER),
            feature,
            (kind == "module").then_some(name),
        );
        if let Some(doc) = &lock {
            features.check_decisions(doc, feature, &modules, |code, path, message| {
                self.plan.issue(code, path, message)
            });
        }
        if !self.plan.next_questions.is_empty() {
            return plan::finish(&mut self.plan);
        }
        // Shared contracts have no module of their own. Apply the same
        // phase gate before dispatching to any target, including the arbiter.
        let mut contributors = graph
            .scope
            .modules
            .iter()
            .filter(|m| !feature.is_empty() && m.features.iter().any(|id| id == feature));
        let mut active = contributors.clone().filter(|m| features.module_eligible(m));
        let mut deferred =
            contributors.next().is_some() && !active.clone().any(|m| m.target != "kotlin-app");
        if (deferred || targets.iter().any(|t| t == "kotlin-app"))
            && let Some(text) = self.optional_source(APP_MODULES)?
        {
            let doc = toml_edit::ImDocument::parse(text.as_str()).map_err(|_| {
                HachiError::InvalidManifest(format!("invalid TOML in {APP_MODULES}"))
            })?;
            for row in doc
                .get("feature_modules")
                .into_iter()
                .flat_map(contracts::items)
            {
                let Some(module) = row
                    .get("gradle_path")
                    .and_then(toml_edit::Item::as_str)
                    .and_then(|path| path.strip_prefix(":feature:"))
                else {
                    continue;
                };
                if kind == "module" && module != name
                    || !feature.is_empty()
                        && !active
                            .clone()
                            .any(|m| m.target == "kotlin-app" && m.name == module)
                {
                    continue;
                }
                if doc.get("feature_ids").is_some_and(|index| {
                    trailing_marker(index, &text)
                        || index.get(module).is_some_and(|v| marked(v, &text))
                }) || trailing_marker(row, &text)
                    || row
                        .get("feature_ids")
                        .is_some_and(|list| contracts::marked_selection(list, &text, feature))
                {
                    self.plan.issue(
                        "incomplete_contract",
                        APP_MODULES,
                        &format!("Confirm feature membership for {module}"),
                    );
                }
                for key in [
                    "gradle_path",
                    "plugin",
                    "generated",
                    "phase",
                    "included_in_settings",
                ] {
                    if row.get(key).is_some_and(|v| marked(v, &text)) {
                        self.plan.issue(
                            "incomplete_contract",
                            APP_MODULES,
                            &format!("Confirm {key} for {module}"),
                        );
                    }
                }
            }
            if !self.plan.next_questions.is_empty() {
                return plan::finish(&mut self.plan);
            }
        }
        if deferred
            && active.clone().next().is_some()
            && let Some(rules) = self.optional_metadata(APP_MODULES)?
        {
            deferred = !active.any(|m| active_app_owner(&rules, &m.name, feature));
        }
        if !feature.is_empty() && (!features.eligible(feature) || deferred) {
            self.plan.warn(
                "out_of_phase",
                if features.eligible(feature) {
                    PRODUCT
                } else {
                    FEATURES
                },
                &format!("{feature} is outside the active phase"),
            );
            return plan::finish(&mut self.plan);
        }
        let mut settings = BTreeSet::new();
        let mut plugins = BTreeMap::new();
        let mut android_project = None;
        for t in targets {
            check_cancelled()?;
            let mut members = BTreeSet::new();
            let kotlin = t.starts_with("kotlin-");
            let root = match t.as_str() {
                ARBITER => "contracts".into(),
                "kotlin-sdk" | "kotlin-app" => "android".into(),
                _ => self
                    .roots(&t)
                    .into_iter()
                    .next()
                    .unwrap_or_else(|| t.clone()),
            };
            if t == ARBITER {
                // Artifact consumers own the pin, never the producer workspace.
                let artifact_mode = match self.optional_metadata("contracts.toml")? {
                    Some(pin) => field(&pin, "mode") == "artifact",
                    None => self
                        .repo
                        .dir
                        .is_file(shared_architecture_domain::paths::CONTRACTS_LOCK)?,
                };
                if artifact_mode {
                    continue;
                }
                let folder = "_cross_target/folder-structures/contracts/api_domain.toml";
                let doc = self.metadata(folder)?;
                let krate = doc
                    .get("crate")
                    .ok_or_else(|| invalid("missing crate layout"))?;
                let dir = field(krate, "path");
                let package = field(krate, "package");
                let manifest_path = format!("{prefix}{dir}/{}", field(krate, "manifest_file"));
                let Some(lib_path) =
                    self.library_path(&manifest_path, field(krate, "main_file"))?
                else {
                    continue;
                };
                members.insert(
                    dir.strip_prefix("contracts/")
                        .ok_or_else(|| invalid("invalid contracts layout"))?
                        .into(),
                );
                let sources = [folder.into(), REGISTRY.into()];
                self.seed(&manifest_path, &t, manifest(package), &sources)?;
                self.seed(
                    &format!("{prefix}{dir}/{lib_path}"),
                    &t,
                    format!("//! Shared {name} contracts.\n"),
                    &sources,
                )?;
            } else {
                let modules = self.scaffold_modules(&t, args, feature, &features);
                if modules.is_empty() {
                    continue;
                }
                let android = if kotlin {
                    let Some(android) = Android::load(&mut self, &t)? else {
                        continue;
                    };
                    Some(android)
                } else {
                    None
                };
                for (module, mut layers) in modules {
                    if dir::component_problem(&module).is_some() || !valid_name(&module, &t, true) {
                        self.plan.issue(
                            "feature_scope",
                            PRODUCT,
                            &format!("Choose a valid {t} module name for {module:?}"),
                        );
                        continue;
                    }
                    if !feature.is_empty()
                        && t == "kotlin-app"
                        && let Some(app) = &android
                        && !active_app_owner(&app.rules, &module, feature)
                    {
                        if app_module(&app.rules, &format!(":feature:{module}"))
                            .is_some_and(|row| !app_module_eligible(row))
                        {
                            self.plan.warn("out_of_phase", APP_MODULES, &module);
                        } else {
                            self.plan.issue(
                                "missing_binding",
                                APP_MODULES,
                                &format!("Declare {module} as an owner of {feature}"),
                            );
                        }
                        continue;
                    }
                    if kind == "layer" {
                        layers = vec![name.into()];
                    }
                    if kind == "artifact" {
                        layers.truncate(1);
                    }
                    'layers: for layer in layers {
                        let Some(LayerFiles {
                            dir,
                            sources,
                            artifacts,
                            project_kind,
                        }) = self.layer_files(
                            &t,
                            args,
                            &module,
                            &layer,
                            android.as_ref(),
                            lock.is_some(),
                        )?
                        else {
                            continue;
                        };
                        if swift_target(&t) || t == "typescript-sdk" {
                            for (file, body) in artifacts {
                                self.seed(&format!("{prefix}{dir}/{file}"), &t, body, &sources)?;
                                if t == "typescript-sdk" {
                                    self.typescript_barrel(
                                        &format!("{prefix}{dir}"),
                                        &file,
                                        &sources,
                                    )?;
                                }
                            }
                            continue;
                        }
                        let (project, tail) = dir
                            .split_once("/src/")
                            .ok_or_else(|| invalid("missing source directory"))?;
                        if kotlin || t == "wear-app" {
                            let namespace = tail
                                .split_once("/kotlin/")
                                .ok_or_else(|| invalid("missing Kotlin package"))?
                                .1
                                .replace('/', ".");
                            if !namespace.split('.').all(|part| identifier(part, true)) {
                                return Err(invalid("invalid Kotlin package"));
                            }
                            if let Some(app) = &android {
                                let gradle_path = project
                                    .strip_prefix("android")
                                    .filter(|s| s.starts_with('/'))
                                    .ok_or_else(|| invalid("invalid Android root"))?
                                    .replace('/', ":");
                                let Some(ids) =
                                    app.plugins(&gradle_path, &project_kind, &mut self.plan)
                                else {
                                    continue;
                                };
                                let mut build = String::from("plugins {\n");
                                for id in ids {
                                    if t != "kotlin-sdk" || !id.ends_with(".sdk.resolve") {
                                        build.push_str(&format!("    id(\"{id}\")\n"));
                                    }
                                    plugins.insert(id, t.clone());
                                }
                                build.push_str("}\n");
                                settings.insert(gradle_path);
                                self.seed(
                                    &format!("{prefix}{project}/build.gradle.kts"),
                                    &t,
                                    build,
                                    &sources,
                                )?;
                            }
                            for (file, body) in artifacts {
                                self.seed(
                                    &format!("{prefix}{dir}/{file}"),
                                    &t,
                                    format!("package {namespace}\n\n{body}"),
                                    &sources,
                                )?;
                            }
                        } else {
                            let [(file, body)] = artifacts.as_slice() else {
                                return Err(invalid("expected a single Rust artifact"));
                            };
                            // The runtime layouts use repo-relative app_path,
                            // while older Rust layouts are workspace-relative.
                            let project = if matches!(t.as_str(), "rust-runtime" | "wasm-runtime") {
                                project.strip_prefix(&format!("{root}/")).ok_or_else(|| {
                                    invalid("source path outside selected workspace")
                                })?
                            } else {
                                project
                            };
                            let project_root = format!("{prefix}{root}/{project}");
                            let manifest_path = format!("{project_root}/Cargo.toml");
                            let Some(lib_path) = self.library_path(&manifest_path, "src/lib.rs")?
                            else {
                                continue 'layers;
                            };
                            let mut dest = format!("{project_root}/{lib_path}");
                            let mut parent = dest.rsplit_once('/').unwrap().0.to_owned();
                            let mut indexes = vec![];
                            let mut components =
                                tail.split('/').chain(file.strip_suffix(".rs")).peekable();
                            while let Some(component) = components.next() {
                                let old = self.existing(&dest)?;
                                let Some(content) =
                                    module_index(old.as_deref().unwrap_or_default(), component)?
                                else {
                                    let reason = format!(
                                        "Resolve duplicate, inline, conditional or #[path]-redirected declarations for module {component}"
                                    );
                                    self.plan.issue("conflicting_module", &dest, &reason);
                                    continue 'layers;
                                };
                                indexes.push((dest, old, content));
                                parent.push_str(&format!("/{component}"));
                                // Rust permits both models.rs and models/mod.rs, but
                                // declaring a module with both files present is an error.
                                let flat = format!("{parent}.rs");
                                let nested = format!("{parent}/mod.rs");
                                let scheduled = |path: &str| {
                                    indexes
                                        .iter()
                                        .any(|(index, _, _)| case_fold(index) == case_fold(path))
                                };
                                let flat_exists =
                                    scheduled(&flat) || self.repo.open_file(&flat)?.is_some();
                                let nested_exists =
                                    scheduled(&nested) || self.repo.open_file(&nested)?.is_some();
                                if flat_exists && nested_exists {
                                    self.plan.issue(
                                        "conflicting_module",
                                        &flat,
                                        &format!("Choose between {flat} and {nested}"),
                                    );
                                    continue 'layers;
                                }
                                dest = if flat_exists
                                    || (!nested_exists && components.peek().is_none())
                                {
                                    flat
                                } else {
                                    nested
                                };
                                if scheduled(&dest) {
                                    self.plan.issue(
                                        "conflicting_module",
                                        &dest,
                                        "Choose distinct library and module paths",
                                    );
                                    continue 'layers;
                                }
                            }
                            for (dest, old, content) in indexes {
                                self.propose(&dest, &t, old.as_deref(), content, sources.clone())?;
                            }
                            members.insert(project.into());
                            self.seed(
                                &manifest_path,
                                &t,
                                manifest(&format!("{module}-{layer}")),
                                &sources,
                            )?;
                            self.seed(&dest, &t, body.clone(), &sources)?;
                        }
                    }
                }
                if android.is_some() {
                    android_project = android;
                }
            }
            if !members.is_empty() {
                let dest = format!("{prefix}{root}/Cargo.toml");
                let old = self.existing(&dest)?;
                let content = workspace(
                    old.as_deref().unwrap_or("[workspace]\nresolver = \"2\"\n"),
                    &members,
                )?;
                self.propose(&dest, &t, old.as_deref(), content, [REGISTRY.into()])?;
            }
        }
        if !settings.is_empty()
            && let Some(app) = android_project
        {
            let dest = format!("{prefix}android/settings.gradle.kts");
            let old = self.existing(&dest)?;
            let mut content = old.clone().unwrap_or_default();
            let include = if self.build_logic(&prefix, &app, plugins)? {
                let code = symbols::mask(&content, "kotlin")?;
                let locked = script_locking(&code);
                if old.is_some() && !locked {
                    self.plan.question(
                        "plugin",
                        &dest,
                        "Enable strict buildscript classpath locking in settings",
                    );
                }
                if gradle_blocks(&code, "pluginManagement").next().is_none()
                    && gradle_blocks(&code, "dependencyResolutionManagement")
                        .next()
                        .is_none()
                {
                    let locking = if locked { "" } else { CLASSPATH_LOCK };
                    let at = settings_import_end(&code);
                    let newline = if at > 0 && !content[..at].ends_with('\n') {
                        "\n"
                    } else {
                        ""
                    };
                    content.insert_str(at, &format!("{newline}{GRADLE_SETTINGS}{locking}"));
                }
                Some("includeBuild(\"build-logic\")".to_owned())
            } else {
                None
            };
            let mut active = active_settings_lines(&content)?;
            for line in include
                .into_iter()
                .chain(settings.into_iter().map(|id| format!("include(\"{id}\")")))
            {
                if !active.contains(&line) {
                    if !content.is_empty() && !content.ends_with('\n') {
                        content.push('\n');
                    }
                    content.push_str(&format!("{line}\n"));
                    active.insert(line);
                }
            }
            self.propose(&dest, ARBITER, old.as_deref(), content, [REGISTRY.into()])?;
        }
        plan::finish(&mut self.plan)
    }
}

// Kotlin imports must precede every DSL block. Statement ends exclude
// their newline or semicolon, which should stay with the import.
fn settings_import_end(code: &str) -> usize {
    let mut at = 0;
    for event in gradle_events(code) {
        let GradleEvent::Statement(range) = event else {
            break;
        };
        let statement = code[range.clone()].trim_start();
        if !statement.starts_with("@file:") && statement.split_whitespace().next() != Some("import")
        {
            break;
        }
        at = (range.end + 1).min(code.len());
    }
    at
}

fn active_settings_lines(content: &str) -> Result<BTreeSet<String>> {
    let visible = symbols::without_comments(content, "kotlin")?;
    let code = symbols::settings_code(content)?;
    // Only unconditional top-level calls establish membership. Recover their
    // literal arguments from the offset-preserving, comment-free source.
    static INCLUDE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"^\s*(includeBuild|include)\s*\(\s*("[^"]*")\s*,?\s*\)\s*$"#).unwrap()
    });
    Ok(gradle_events(&code)
        .into_iter()
        .filter_map(|event| {
            let GradleEvent::Statement(statement) = event else {
                return None;
            };
            if !code[statement.clone()].trim_start().starts_with("include") {
                return None;
            }
            let call = INCLUDE.captures(&visible[statement])?;
            Some(format!("{}({})", &call[1], &call[2]))
        })
        .collect())
}

fn manifest(package: &str) -> String {
    format!("[package]\nname = {package:?}\nversion = \"0.1.0\"\nedition = \"2024\"\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stakeholder_dates_use_calendar_days_and_ordinals() {
        for (days, date) in [
            (0, "1st-Jan-1970"),
            (10, "11th-Jan-1970"),
            (21, "22nd-Jan-1970"),
            (22, "23rd-Jan-1970"),
            (364, "31st-Dec-1970"),
            (365, "1st-Jan-1971"),
            (11016, "29th-Feb-2000"),
            (47541, "1st-Mar-2100"),
        ] {
            assert_eq!(creation_date(days).unwrap(), date);
        }
    }

    #[test]
    fn module_declarations_are_scoped_and_visibility_is_preserved() {
        for text in [
            "pub(crate) mod models; // shared within the crate\n",
            "#[doc(hidden)] pub(super) mod models;",
            "#[path = \"legacy.rs\"] mod other; pub mod models;",
            "// #[path = \"legacy.rs\"]\nmod models;",
            "#[doc(hidden)]\npub(in crate::domain) mod\n models /* types */;",
            "mod r#models;",
            "mod other; pub mod models;",
        ] {
            assert_eq!(module_index(text, "models").unwrap().as_deref(), Some(text));
        }
        for text in [
            "mod models {}",
            "#[cfg(test)]\npub(in crate::domain) mod\n models /* types */;",
            "#[r#path = \"legacy.rs\"] pub(crate) mod models;",
            "#[cfg_attr(unix, cfg(test))] pub mod models;",
            "pub mod models;\npub(crate) mod models;\n",
            "#[path = \"legacy.rs\"] pub(crate) mod models;",
            "#[path=\"legacy.rs\"]\n#[doc(hidden)]\npub mod models;",
            "#[cfg_attr(unix, path = \"legacy.rs\")] mod models;",
        ] {
            assert_eq!(module_index(text, "models").unwrap(), None);
        }
        let text = "mod nested { pub mod models; }\n// pub mod models;\nconst LINE: &str = \"pub mod models;\";\n";
        assert_eq!(
            module_index(text, "models").unwrap().unwrap(),
            format!("{text}pub mod models;\n")
        );
        assert!(module_index("", "type").is_err());
    }

    #[test]
    fn scaffold_slots_follow_their_declared_role() {
        let values = bindings("accession", "infrastructure", "reader", "borrow");
        let mut missing = BTreeSet::new();
        let text = render::substitute(
            "{Module}/{Feature}/{Artifact}/{Name}/{Unknown}",
            &values,
            &mut missing,
        )
        .unwrap();
        assert_eq!(text, "Accession/Borrow/Reader/Reader/{Unknown}");
        assert_eq!(missing, BTreeSet::from(["Unknown".into()]));
    }

    #[test]
    fn nested_attribute_arguments_do_not_hide_module_gates() {
        for attr in [
            r#"#![cfg_attr(not(test), doc = concat!["Models"], cfg(test))]"#,
            r#"#[cfg_attr(unix, doc = concat!["Models"], path = "alt.rs")] pub mod models;"#,
        ] {
            assert_eq!(module_index(attr, "models").unwrap(), None);
        }
        let ordinary = r#"#[cfg_attr(unix, doc = concat!["Models"])] pub mod models;"#;
        assert_eq!(
            module_index(ordinary, "models").unwrap().as_deref(),
            Some(ordinary)
        );
    }

    #[test]
    fn doc_cfg_does_not_hide_module_declarations() {
        let text = r#"#[cfg_attr(docsrs, doc(cfg(feature = "loans")))] pub mod models;"#;
        assert_eq!(module_index(text, "models").unwrap().as_deref(), Some(text));
    }

    #[test]
    fn raw_path_does_not_hide_existing_module() {
        let source = r#"pub const PATH: &str = r"C:\";
pub mod models;"#;
        assert_eq!(
            module_index(source, "models").unwrap().as_deref(),
            Some(source)
        );
    }

    #[test]
    fn ownership_prose_accepts_final_punctuation_without_prefix_matches() {
        for phrase in ["LF-02.", "LF-02,", "LF-02;", "LF-01 (LF-02) and LF-03"] {
            let rules = format!(
                "feature_modules=[{{gradle_path=':feature:loans',feature_ids=['LF-02','LF-0']}}]\n\
                 [feature_ids]\nloans='Supports {phrase}'"
            )
            .parse()
            .unwrap();
            assert!(active_app_owner(&rules, "loans", "LF-02"));
            assert!(!active_app_owner(&rules, "loans", "LF-0"));
        }
    }

    #[test]
    fn settings_strings_do_not_absorb_adjacent_includes() {
        let text = "val name = \"Résumé\"\ninclude(\":one\")\nval greeting = \"\"\"café\ninclude(\":hidden\")\n\"\"\"\ninclude(\":two\")\n";
        let actual = active_settings_lines(text).unwrap();
        assert_eq!(
            active_settings_lines(
                r#"includeBuild ( "build-logic" )
            include ( ":one" )"#
            )
            .unwrap(),
            BTreeSet::from([
                r#"includeBuild("build-logic")"#.into(),
                r#"include(":one")"#.into()
            ])
        );
        assert_eq!(
            actual,
            BTreeSet::from(["include(\":one\")".into(), "include(\":two\")".into()])
        );
    }

    #[test]
    fn locking_requires_a_setter_and_no_classpath_deactivation() {
        assert!(script_locking(CLASSPATH_LOCK));
        assert!(!script_locking(
            &CLASSPATH_LOCK.replace("lockMode.set", "println")
        ));
        for statement in [
            r#"configurations.named("classpath") { resolutionStrategy.deactivateDependencyLocking() }"#,
            "dependencyLocking { unlockAllConfigurations() }",
            "this.dependencyLocking.lockMode.set(LockMode.LENIENT)",
            "dependencyLocking { this.lockMode.set(LockMode.DEFAULT) }",
            "if (true) { dependencyLocking { lockMode.set(LockMode.LENIENT) } }",
            "dependencyLocking.apply { if (true) lockMode.set(LockMode.LENIENT) }",
            "with(dependencyLocking) { run { lockMode.set(LockMode . DEFAULT) } }",
            "configurations.all { resolutionStrategy.deactivateDependencyLocking() }",
            r#"configurations.getByName("classpath").resolutionStrategy.deactivateDependencyLocking()"#,
            "if (true) { configurations.classpath { resolutionStrategy.deactivateDependencyLocking() } }",
        ] {
            let code = format!("{CLASSPATH_LOCK}\nbuildscript {{ {statement} }}");
            assert!(
                !script_locking(&symbols::mask(&code, "kotlin").unwrap()),
                "{statement}"
            );
        }
    }
}
