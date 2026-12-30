//! Pages described entirely by the bundle, built from a fixed set of nodes.

use crate::layouts::Issue;
use crate::tokens::{ColorToken, RadiusToken, SpacingToken, TextStyleToken, model};
use schemars::JsonSchema;
use serde::Deserialize;
use std::sync::Arc;

const MAX_NODES: usize = 2000;

/// Everything a bundle can make the app do. Commands, file access, credentials, approvals, device
/// removal and security settings are deliberately not here: those stay on fixed Rust screens.
#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(rename_all_fields = "camelCase", deny_unknown_fields)]
#[schemars(extend("x-noun" = "操作", "x-capability" = "action"))]
pub enum UiAction {
    NewThread,
    GoBack,
    ToggleSidebar,
    ToggleDrawer,
    ToggleFind,
    ToggleAppearance,
    SplitPane,
    OpenUsage,
    OpenSettings,
    ReloadThemes,
    CloseSheet,
    OpenSettingsSection { section: SettingsSection },
    /// Opens a page from `pages/`.
    OpenPage {
        #[schemars(extend("format" = "page"))]
        page: Arc<str>,
    },
    /// Opens a `Sheet` of the same page.
    OpenSheet {
        #[schemars(extend("format" = "sheet"))]
        sheet: Arc<str>,
    },
}

macro_rules! names {
    ($name:ident ($noun:literal, $group:literal) { $($(#[$meta:meta])* $variant:ident $(= $wire:literal)?),* $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, JsonSchema)]
        #[schemars(extend("x-noun" = $noun, "x-capability" = $group))]
        pub enum $name { $($(#[$meta])* $(#[serde(rename = $wire)])? $variant,)* }
    };
}

names!(SettingsSection("設定分頁", "settings") { General, Appearance, Voice, Providers, Devices, Processes });

names!(BoolBinding("資料欄位", "bind") {
    CloseToTray = "settings.closeToTray",
    Notifications = "settings.notificationsEnabled",
    OnlyNotifyWhenNeedsYou = "settings.onlyNotifyWhenNeedsYou",
    CompactCompletedTurns = "settings.compactCompletedTurns",
});

names!(NumberBinding("資料欄位", "bind") {
    SidebarWidth = "layout.sidebarWidth",
    DrawerWidth = "layout.drawerWidth",
});

names!(ChoiceBinding("資料欄位", "bind") {
    Appearance = "settings.appearance",
});

names!(TextBinding("資料欄位", "bind") {
    ThreadSearch = "threads.search",
    ModelSearch = "models.search",
    SettingsSearch = "settings.search",
});

names!(ComponentSlot("元件", "slot") {
    /// Theme cards, including imported themes.
    ThemePicker,
    /// Color dots of the built-in theme.
    SchemePicker,
    ImportThemeButton,
    ConversationTimeline,
    Composer,
    ThreadList,
    ContextCard,
    UsageLimits,
    TokenUsage,
});

names!(Align("對齊方式", "align") { Start, Center, End, Stretch });
names!(Justify("分布方式", "justify") { Start, Center, End, SpaceBetween });
names!(ButtonVariant("按鈕樣式", "button") { Filled, Tonal, Secondary, Text });
names!(ImageFit("圖片縮放方式", "fit") { Contain, Cover });

#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(tag = "type")]
#[schemars(extend("x-noun" = "元件", "x-capability" = "node"))]
pub enum Node {
    Row(ContainerNode),
    Column(ContainerNode),
    /// Children on top of each other.
    Stack(ContainerNode),
    Scroll(ScrollNode),
    /// Fixed space, or all the space left over when `size` is missing.
    Spacer(SpacerNode),
    Divider(DividerNode),
    Text(TextNode),
    Icon(IconNode),
    Image(ImageNode),
    Button(ButtonNode),
    Toggle(ToggleNode),
    Slider(SliderNode),
    Select(SelectNode),
    TextField(TextFieldNode),
    /// A titled group of settings rows.
    Section(SectionNode),
    Card(ContainerNode),
    /// Children separated by lines.
    List(ContainerNode),
    /// Hidden until `OpenSheet` names it.
    Sheet(SheetNode),
    Toolbar(ToolbarNode),
    /// A component written in Rust.
    Slot(SlotNode),
}

fn no_space() -> SpacingToken {
    SpacingToken::None
}

model! {
    pub struct ContainerNode {
        /// Keeps the element's state across updates.
        #[serde(default)]
        #[schemars(extend("format" = "identifier"))]
        pub id: Option<Arc<str>>,
        #[serde(default = "no_space")]
        pub gap: SpacingToken,
        #[serde(default = "no_space")]
        pub padding: SpacingToken,
        #[serde(default)]
        pub align: Option<Align>,
        #[serde(default)]
        pub justify: Option<Justify>,
        #[serde(default)]
        pub wrap: bool,
        /// Takes the space its siblings leave over.
        #[serde(default)]
        pub grow: bool,
        #[serde(default)]
        pub background: Option<ColorToken>,
        #[serde(default)]
        pub radius: Option<RadiusToken>,
        pub children: Vec<Node>,
    }

    pub struct ScrollNode {
        /// Keeps the scroll position across updates.
        #[schemars(extend("format" = "identifier"))]
        pub id: Arc<str>,
        #[serde(default = "no_space")]
        pub gap: SpacingToken,
        #[serde(default = "no_space")]
        pub padding: SpacingToken,
        pub children: Vec<Node>,
    }

    pub struct SpacerNode {
        #[serde(default)]
        pub size: Option<SpacingToken>,
    }

    pub struct DividerNode {}

    pub struct TextNode {
        pub text: Arc<str>,
        #[serde(default)]
        pub style: Option<TextStyleToken>,
        #[serde(default)]
        pub color: Option<ColorToken>,
        /// Longer text ends with an ellipsis.
        #[serde(default)]
        pub max_lines: Option<u8> [1, 100],
    }

    pub struct IconNode {
        #[schemars(extend("format" = "icon"))]
        pub name: Arc<str>,
        #[serde(default)]
        pub size: Option<f32> [8.0, 96.0],
        #[serde(default)]
        pub color: Option<ColorToken>,
    }

    pub struct ImageNode {
        /// A file in `images/`, without the folder.
        #[schemars(extend("format" = "image"))]
        pub name: Arc<str>,
        pub width: f32 [1.0, 2000.0],
        pub height: f32 [1.0, 2000.0],
        #[serde(default)]
        pub fit: Option<ImageFit>,
    }

    pub struct ButtonNode {
        pub label: Arc<str>,
        #[serde(default)]
        #[schemars(extend("format" = "icon"))]
        pub icon: Option<Arc<str>>,
        #[serde(default)]
        pub variant: Option<ButtonVariant>,
        pub action: UiAction,
    }

    pub struct ToggleNode {
        pub label: Arc<str>,
        #[serde(default)]
        pub detail: Option<Arc<str>>,
        pub bind: BoolBinding,
    }

    pub struct SliderNode {
        pub label: Arc<str>,
        pub bind: NumberBinding,
        pub min: f32 [-10000.0, 10000.0],
        pub max: f32 [-10000.0, 10000.0],
        #[serde(default)]
        pub step: Option<f32> [0.001, 1000.0],
    }

    pub struct SelectOption {
        pub value: Arc<str>,
        pub label: Arc<str>,
    }

    pub struct SelectNode {
        pub label: Arc<str>,
        pub bind: ChoiceBinding,
        #[schemars(length(min = 2, max = 50))]
        pub options: Vec<SelectOption>,
        /// Shows the options side by side instead of in a menu.
        #[serde(default)]
        pub segmented: bool,
    }

    pub struct TextFieldNode {
        /// Keeps the text and the cursor across updates.
        #[schemars(extend("format" = "identifier"))]
        pub id: Arc<str>,
        #[serde(default)]
        pub label: Option<Arc<str>>,
        #[serde(default)]
        pub placeholder: Option<Arc<str>>,
        pub bind: TextBinding,
    }

    pub struct SectionNode {
        #[serde(default)]
        pub title: Option<Arc<str>>,
        /// Shown at the end of the title line.
        #[serde(default)]
        pub actions: Vec<Node>,
        pub children: Vec<Node>,
    }

    pub struct SheetNode {
        #[schemars(extend("format" = "identifier"))]
        pub id: Arc<str>,
        pub title: Arc<str>,
        pub children: Vec<Node>,
    }

    pub struct ToolbarNode {
        #[serde(default)]
        pub leading: Vec<Node>,
        #[serde(default)]
        pub trailing: Vec<Node>,
    }

    pub struct SlotNode {
        pub name: ComponentSlot,
    }

    /// A page. Its ID is the file name, so `pages/settings.appearance.json` is `settings.appearance`.
    pub struct Page {
        pub title: Arc<str>,
        pub root: Node,
    }
}

impl ChoiceBinding {
    /// The values the setting accepts.
    pub fn values(self) -> &'static [&'static str] {
        match self {
            Self::Appearance => &["system", "light", "dark"],
        }
    }
}

impl Node {
    fn id(&self) -> Option<&Arc<str>> {
        match self {
            Self::Row(n) | Self::Column(n) | Self::Stack(n) | Self::Card(n) | Self::List(n) => n.id.as_ref(),
            Self::Scroll(n) => Some(&n.id),
            Self::TextField(n) => Some(&n.id),
            Self::Sheet(n) => Some(&n.id),
            _ => None,
        }
    }

    fn children(&self) -> Vec<(&'static str, &[Node])> {
        match self {
            Self::Row(n) | Self::Column(n) | Self::Stack(n) | Self::Card(n) | Self::List(n) => {
                vec![("children", &n.children)]
            }
            Self::Scroll(n) => vec![("children", &n.children)],
            Self::Sheet(n) => vec![("children", &n.children)],
            Self::Section(n) => vec![("actions", &n.actions), ("children", &n.children)],
            Self::Toolbar(n) => vec![("leading", &n.leading), ("trailing", &n.trailing)],
            _ => Vec::new(),
        }
    }
}

#[derive(Default)]
struct Seen {
    ids: Vec<Arc<str>>,
    slots: Vec<ComponentSlot>,
    nodes: usize,
    issues: Vec<Issue>,
}

impl Page {
    /// IDs of the sheets on this page.
    pub(crate) fn sheets(&self) -> Vec<&str> {
        fn collect<'a>(node: &'a Node, out: &mut Vec<&'a str>) {
            if let Node::Sheet(sheet) = node {
                out.push(&sheet.id);
            }
            node.children().iter().flat_map(|(_, list)| *list).for_each(|n| collect(n, out));
        }
        let mut out = Vec::new();
        collect(&self.root, &mut out);
        out
    }

    pub(crate) fn issues(&self) -> Vec<Issue> {
        let mut seen = Seen::default();
        inspect(&self.root, "/root".to_owned(), &mut seen);
        if seen.nodes > MAX_NODES {
            seen.issues.push(("/root".into(), format!("一頁最多 {MAX_NODES} 個元件")));
        }
        seen.issues
    }
}

fn inspect(node: &Node, at: String, seen: &mut Seen) {
    seen.nodes += 1;
    if let Some(id) = node.id() {
        if seen.ids.contains(id) {
            seen.issues.push((format!("{at}/id"), format!("ID「{id}」重複")));
        }
        seen.ids.push(id.clone());
    }
    match node {
        Node::Slider(s) if s.min >= s.max => {
            seen.issues.push((format!("{at}/min"), "min 必須小於 max".into()));
        }
        Node::Select(s) => {
            for (i, option) in s.options.iter().enumerate() {
                if !s.bind.values().contains(&&*option.value) {
                    let known = s.bind.values().join("、");
                    let message = format!("這個設定沒有「{}」，可用 {known}", option.value);
                    seen.issues.push((format!("{at}/options/{i}/value"), message));
                }
            }
        }
        // One GPUI entity cannot be drawn in two places.
        Node::Slot(s) => {
            if seen.slots.contains(&s.name) {
                seen.issues.push((format!("{at}/name"), format!("元件「{:?}」只能出現一次", s.name)));
            }
            seen.slots.push(s.name);
        }
        _ => {}
    }
    for (name, list) in node.children() {
        for (i, child) in list.iter().enumerate() {
            inspect(child, format!("{at}/{name}/{i}"), seen);
        }
    }
}
