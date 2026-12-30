use crate::components::{Components, Responsive};
use crate::error::{Diagnostic, UiError, closest};
use crate::files::{BundleFiles, FileKind, LOCALE_FILE, classify, sha256, text_of};
use crate::json::{self, Reference};
use crate::layouts::{Issue, Layouts};
use crate::manifest::Manifest;
use crate::page::Page;
use crate::text::Strings;
use crate::tokens::{Colors, ColorsFile, Tokens};
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, LazyLock};

/// One complete, checked user interface. Everything is decoded when it is created and nothing
/// changes afterwards, so drawing never touches JSON.
#[derive(Debug)]
pub struct UiSnapshot {
    pub version: semver::Version,
    pub revision: u64,
    /// Identifies the content: two snapshots with the same digest are the same interface.
    pub digest: String,
    pub tokens: Tokens,
    pub components: Components,
    pub layouts: Layouts,
    /// By ID, which is the file name without `.json`.
    pub pages: BTreeMap<String, Page>,
    pub text: Strings,
    /// By path in the bundle.
    assets: HashMap<String, Asset>,
}

#[derive(Debug, Clone)]
struct Asset {
    bytes: Arc<[u8]>,
    /// The path plus the content hash.
    key: Arc<str>,
}

static BUILTIN: LazyLock<Arc<UiSnapshot>> = LazyLock::new(|| {
    let snapshot = UiSnapshot::from_files(&BundleFiles::embedded());
    Arc::new(snapshot.unwrap_or_else(|e| panic!("the embedded bundle is broken:\n{e}")))
});

impl UiSnapshot {
    /// The interface compiled into the program.
    pub fn builtin() -> Arc<Self> {
        BUILTIN.clone()
    }

    pub fn from_files(files: &BundleFiles) -> Result<Self, UiError> {
        Ok(compile(files)?.0)
    }

    /// Path of an icon for `gpui::svg().path(..)`. It contains the content hash, so GPUI's cache
    /// never shows the previous drawing after an update.
    pub fn icon(&self, name: &str) -> Option<Arc<str>> {
        self.find(&format!("icons/{name}.svg")).map(|a| a.key.clone())
    }

    /// Path of a file in `images/`, for the same use.
    pub fn image(&self, name: &str) -> Option<Arc<str>> {
        self.find(&format!("images/{name}")).map(|a| a.key.clone())
    }

    /// Bytes of an asset, for `gpui::AssetSource::load`. Takes plain paths and the ones from
    /// [`Self::icon`]. Icons a bundle leaves out come from the embedded one.
    pub fn asset(&self, path: &str) -> Option<Arc<[u8]>> {
        self.find(path.split('?').next().unwrap_or(path)).map(|a| a.bytes.clone())
    }

    /// Fonts to register before the snapshot is shown.
    pub fn fonts(&self) -> impl Iterator<Item = &Arc<[u8]>> {
        self.assets.iter().filter(|(path, _)| path.starts_with("fonts/")).map(|(_, a)| &a.bytes)
    }

    fn find(&self, path: &str) -> Option<&Asset> {
        // Dereferencing BUILTIN while it is being created would deadlock, but nothing reads assets then.
        self.assets.get(path).or_else(|| BUILTIN.assets.get(path))
    }
}

/// Embedded JSON, which fills in whatever a bundle leaves out.
static DEFAULTS: LazyLock<BTreeMap<String, Arc<[u8]>>> = LazyLock::new(|| BundleFiles::embedded().files);

struct Compiler<'a> {
    files: &'a BundleFiles,
    problems: Vec<Diagnostic>,
    references: Vec<(String, Reference)>,
    capabilities: BTreeSet<String>,
}

/// Also returns the native features the bundle needs.
pub(crate) fn compile(files: &BundleFiles) -> Result<(UiSnapshot, BTreeSet<String>), UiError> {
    let mut c = Compiler {
        files,
        problems: files.problems(),
        references: Vec::new(),
        capabilities: BTreeSet::new(),
    };
    let colors = c.partial::<ColorsFile>("tokens/colors.json");
    let typography = c.partial("tokens/typography.json");
    let spacing = c.partial("tokens/spacing.json");
    let radius = c.partial("tokens/radius.json");
    let shadows = c.partial("tokens/shadows.json");
    let motion = c.partial("tokens/motion.json");
    let breakpoints = c.partial::<crate::tokens::Breakpoints>("tokens/breakpoints.json");
    let composer = c.responsive("components/composer.json");
    let header = c.responsive("components/header.json");
    let sidebar = c.responsive::<crate::components::SidebarStyle>("components/sidebar.json");
    let menu = c.responsive("components/menu.json");
    let model_picker = c.responsive("components/model-picker.json");
    let controls = c.responsive("components/controls.json");
    let settings = c.responsive("components/settings.json");
    let workspace = c.responsive("components/workspace.json");
    let bottom_nav = c.partial("components/bottom-nav.json");
    let composer_layout = c.whole("layouts/composer.json", Responsive::<crate::layouts::ComposerLayout>::issues);
    let header_layout = c.whole("layouts/header.json", Responsive::<crate::layouts::HeaderLayout>::issues);
    let sidebar_layout = c.whole("layouts/sidebar.json", Responsive::<crate::layouts::SidebarLayout>::issues);
    let menus = c.whole("layouts/menus.json", crate::layouts::MenusLayout::issues);
    let nav_layout = c.whole("layouts/bottom-nav.json", crate::layouts::BottomNavLayout::issues);
    let text = c.partial(LOCALE_FILE);
    let pages = c.pages();

    if let Some(b) = &breakpoints
        && !(b.medium < b.expanded && b.expanded < b.wide)
    {
        c.issue("tokens/breakpoints.json", "/medium", "必須是 medium < expanded < wide");
    }
    for (at, s) in sidebar.iter().flat_map(|s| [("/regular/width", &s.regular), ("/compact/width", &s.compact)]) {
        if !(s.min_width <= s.width && s.width <= s.max_width) {
            c.issue("components/sidebar.json", at, "必須是 minWidth ≤ width ≤ maxWidth");
        }
    }
    c.check_references(&pages);

    let manifest = Manifest::describe(files, &c.capabilities);
    let assets = c.assets();
    let decoded = (|| {
        Some(UiSnapshot {
            version: files.meta.bundle_version.clone(),
            revision: files.meta.revision,
            digest: manifest.digest(),
            tokens: Tokens {
                colors: Colors::from(colors?),
                typography: typography?,
                spacing: spacing?,
                radius: radius?,
                shadows: shadows?,
                motion: motion?,
                breakpoints: breakpoints?,
            },
            components: Components {
                composer: composer?,
                header: header?,
                sidebar: sidebar?,
                menu: menu?,
                model_picker: model_picker?,
                controls: controls?,
                settings: settings?,
                workspace: workspace?,
                bottom_nav: bottom_nav?,
            },
            layouts: Layouts {
                composer: composer_layout?,
                header: header_layout?,
                sidebar: sidebar_layout?,
                menus: menus?,
                bottom_nav: nav_layout?,
            },
            pages,
            text: text?,
            assets,
        })
    })();
    match decoded {
        Some(snapshot) if c.problems.is_empty() => Ok((snapshot, c.capabilities)),
        _ => Err(UiError::Invalid(c.problems)),
    }
}

impl Compiler<'_> {
    fn issue(&mut self, file: &str, at: &str, message: impl Into<String>) {
        let bytes = self.files.files.get(file).unwrap_or_else(|| &DEFAULTS[file]);
        let line = text_of(file, bytes).ok().and_then(|text| json::line_at(text, at));
        self.problems.push(Diagnostic::new(file, line, message));
    }

    fn check(&mut self, file: &str, bytes: &[u8], schema: &Value, partial: bool) -> Option<Value> {
        match text_of(file, bytes).and_then(|text| json::check(file, text, schema, partial)) {
            Ok(checked) => {
                self.references.extend(checked.references.into_iter().map(|r| (file.to_owned(), r)));
                self.capabilities.extend(checked.capabilities);
                Some(checked.value)
            }
            Err(problems) => {
                self.problems.extend(problems);
                None
            }
        }
    }

    fn decode<T: DeserializeOwned>(&mut self, file: &str, value: Value) -> Option<T> {
        json::decode(file, value).map_err(|p| self.problems.extend(p)).ok()
    }

    /// The embedded values, and the ones in the bundle that replace them.
    fn layers<T: JsonSchema>(&mut self, file: &str) -> Option<(Value, Value)> {
        let mut defaults: Value = serde_json::from_slice(&DEFAULTS[file]).expect("embedded JSON is valid");
        defaults.as_object_mut()?.remove("$schema");
        let Some(bytes) = self.files.files.get(file).cloned() else {
            return Some((defaults, Value::Object(Default::default())));
        };
        Some((defaults, self.check(file, &bytes, &json::schema_of::<T>(), true)?))
    }

    fn partial<T: DeserializeOwned + JsonSchema>(&mut self, file: &str) -> Option<T> {
        let (mut value, own) = self.layers::<T>(file)?;
        json::merge(&mut value, own);
        self.decode(file, value)
    }

    /// `compact` starts from the finished `regular`, then takes the embedded and the bundle's changes.
    fn responsive<T: DeserializeOwned + JsonSchema>(&mut self, file: &str) -> Option<Responsive<T>> {
        let (mut defaults, mut own) = self.layers::<Responsive<T>>(file)?;
        let take = |layer: &mut Value, key: &str| layer.get_mut(key).map(Value::take).filter(|v| !v.is_null());
        let mut regular = take(&mut defaults, "regular")?;
        if let Some(own) = take(&mut own, "regular") {
            json::merge(&mut regular, own);
        }
        let mut compact = regular.clone();
        for layer in [&mut defaults, &mut own] {
            if let Some(changes) = take(layer, "compact") {
                json::merge(&mut compact, changes);
            }
        }
        Some(Responsive { regular: self.decode(file, regular)?, compact: self.decode(file, compact)? })
    }

    /// A file that is used as it is. Only a missing file is replaced by the embedded one.
    fn whole<T: DeserializeOwned + JsonSchema>(&mut self, file: &str, issues: fn(&T) -> Vec<Issue>) -> Option<T> {
        let bytes = self.files.files.get(file).unwrap_or_else(|| &DEFAULTS[file]).clone();
        let value = self.check(file, &bytes, &json::schema_of::<T>(), false)?;
        let decoded: T = self.decode(file, value)?;
        for (at, message) in issues(&decoded) {
            self.issue(file, &at, message);
        }
        Some(decoded)
    }

    fn pages(&mut self) -> BTreeMap<String, Page> {
        let files = self.files;
        let paths = files.files.keys().filter(|p| matches!(classify(p), Ok(FileKind::Page)));
        paths
            .filter_map(|path| {
                let id = path.strip_prefix("pages/")?.strip_suffix(".json")?;
                Some((id.to_owned(), self.whole(path, Page::issues)?))
            })
            .collect()
    }

    fn check_references(&mut self, pages: &BTreeMap<String, Page>) {
        let files = self.files;
        let in_folder = |folder: &str| -> Vec<&str> {
            files.files.keys().filter_map(|p| p.strip_prefix(folder)?.strip_prefix('/')).collect()
        };
        let icons: Vec<&str> = in_folder("icons").into_iter().filter_map(|n| n.strip_suffix(".svg")).collect();
        let images = in_folder("images");
        // From the files, so a page with errors of its own is not reported as missing too.
        let page_ids: Vec<&str> = in_folder("pages").into_iter().filter_map(|n| n.strip_suffix(".json")).collect();
        for (file, reference) in std::mem::take(&mut self.references) {
            let (label, known) = match reference.kind.as_str() {
                "icon" => ("圖示", icons.clone()),
                "image" => ("圖片", images.clone()),
                "page" => ("頁面", page_ids.clone()),
                _ => {
                    let id = file.trim_start_matches("pages/").trim_end_matches(".json");
                    ("面板", pages.get(id).map(Page::sheets).unwrap_or_default())
                }
            };
            if !known.contains(&reference.name.as_str()) {
                let message = format!("找不到{label}「{}」", reference.name);
                let problem = Diagnostic::new(&file, reference.line, message);
                self.problems.push(problem.suggest(closest(&reference.name, known)));
            }
        }
    }

    fn assets(&self) -> HashMap<String, Asset> {
        let is_asset = |p: &str| matches!(classify(p), Ok(FileKind::Icon | FileKind::Image | FileKind::Font));
        let assets = self.files.files.iter().filter(|(path, _)| is_asset(path));
        assets
            .map(|(path, bytes)| {
                let key = format!("{path}?{}", &sha256(bytes)[..12]).into();
                (path.clone(), Asset { bytes: bytes.clone(), key })
            })
            .collect()
    }
}

/// JSON Schemas for editors and agents, by the name each bundle file points to.
pub fn schemas() -> BTreeMap<String, Value> {
    use crate::{components as c, files::BundleMeta, layouts as l, tokens as t};
    fn partial<T: JsonSchema>() -> Value {
        let mut schema = json::schema_of::<T>();
        json::make_partial(&mut schema);
        schema
    }
    let mut out = BTreeMap::from([
        ("bundle", json::schema_of::<BundleMeta>()),
        ("colors", partial::<ColorsFile>()),
        ("typography", partial::<t::Typography>()),
        ("spacing", partial::<t::Spacing>()),
        ("radius", partial::<t::Radius>()),
        ("shadows", partial::<t::Shadows>()),
        ("motion", partial::<t::Motion>()),
        ("breakpoints", partial::<t::Breakpoints>()),
        ("composer.style", partial::<Responsive<c::ComposerStyle>>()),
        ("header.style", partial::<Responsive<c::HeaderStyle>>()),
        ("sidebar.style", partial::<Responsive<c::SidebarStyle>>()),
        ("menu.style", partial::<Responsive<c::MenuStyle>>()),
        ("model-picker.style", partial::<Responsive<c::ModelPickerStyle>>()),
        ("controls.style", partial::<Responsive<c::ControlStyle>>()),
        ("settings.style", partial::<Responsive<c::SettingsStyle>>()),
        ("workspace.style", partial::<Responsive<c::WorkspaceStyle>>()),
        ("bottom-nav.style", partial::<c::BottomNavStyle>()),
        ("composer.layout", json::schema_of::<Responsive<l::ComposerLayout>>()),
        ("header.layout", json::schema_of::<Responsive<l::HeaderLayout>>()),
        ("sidebar.layout", json::schema_of::<Responsive<l::SidebarLayout>>()),
        ("menus.layout", json::schema_of::<l::MenusLayout>()),
        ("bottom-nav.layout", json::schema_of::<l::BottomNavLayout>()),
        ("locales", partial::<Strings>()),
        ("page", json::schema_of::<Page>()),
    ]);
    for schema in out.values_mut() {
        // The files name their schema, which strict editors would otherwise call an unknown field.
        if let Some(properties) = schema["properties"].as_object_mut() {
            properties.insert("$schema".into(), serde_json::json!({ "type": "string" }));
        }
    }
    out.into_iter().map(|(name, schema)| (name.to_owned(), schema)).collect()
}

/// Every native feature this build has, taken from the same types that check the files.
pub(crate) fn all_capabilities() -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for schema in schemas().values() {
        for def in schema["$defs"].as_object().into_iter().flatten().map(|(_, def)| def) {
            let Some(group) = def["x-capability"].as_str() else { continue };
            let options: Vec<&Value> =
                def["oneOf"].as_array().or(def["anyOf"].as_array()).map_or(vec![def], |list| list.iter().collect());
            out.extend(json::variant_names(&options).map(|name| format!("{group}.{name}")));
        }
    }
    out
}
