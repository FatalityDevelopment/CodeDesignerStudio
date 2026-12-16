//! Codicons as GPUI SVG elements, the way Zed draws its icons. The SVGs are `@vscode/codicons/src/icons/*.svg`
//! (the sources the web build's codicon font is made from), embedded in the binary.
//!
//! GPUI tints an SVG with the SVG element's own text colour, which it does not inherit from its parent, so every
//! icon is given a colour here; callers override it with `.text_color(...)`.

use crate::theme;
use gpui_kit::{Pixels, Styled, Svg, px, svg};

macro_rules! codicons {
    ($($name:ident = $file:literal),* $(,)?) => {
        $(#[allow(dead_code)]
        pub const $name: Glyph = include_bytes!(concat!("../../assets/icons/", $file, ".svg"));)*
    };
}

pub type Glyph = &'static [u8];

codicons! {
    ACCOUNT = "account",
    ADD = "add",
    ARROW_LEFT = "arrow-left",
    ARROW_RIGHT = "arrow-right",
    ARROW_SWAP = "arrow-swap",
    BELL = "bell",
    CHECK = "check",
    CHEVRON_DOWN = "chevron-down",
    CHEVRON_RIGHT = "chevron-right",
    CHEVRON_UP = "chevron-up",
    CHROME_CLOSE = "chrome-close",
    CHROME_MAXIMIZE = "chrome-maximize",
    CHROME_MINIMIZE = "chrome-minimize",
    CHROME_RESTORE = "chrome-restore",
    CIRCLE_FILLED = "circle-filled",
    CLEAR_ALL = "clear-all",
    CLOSE = "close",
    CLOSE_ALL = "close-all",
    COLLAPSE_ALL = "collapse-all",
    DATABASE = "database",
    DEBUG_ALT = "debug-alt",
    DEBUG_CONTINUE = "debug-continue",
    DEBUG_DISCONNECT = "debug-disconnect",
    DEBUG_PAUSE = "debug-pause",
    DEBUG_RESTART = "debug-restart",
    DEBUG_START = "debug-start",
    DEBUG_STEP_INTO = "debug-step-into",
    DEBUG_STEP_OUT = "debug-step-out",
    DEBUG_STEP_OVER = "debug-step-over",
    DEBUG_STACKFRAME = "debug-stackframe",
    DEBUG_STACKFRAME_FOCUSED = "debug-stackframe-active",
    DEBUG_STOP = "debug-stop",
    ELLIPSIS = "ellipsis",
    EYE = "eye",
    EYE_CLOSED = "eye-closed",
    ERROR = "error",
    FILE = "file",
    FILE_BINARY = "file-binary",
    FILE_CODE = "file-code",
    FILES = "files",
    FOLDER = "folder",
    FOLDER_OPENED = "folder-opened",
    GAME = "game",
    DISCARD = "discard",
    REFERENCES = "references",
    DIFF = "diff",
    NOTE = "note",
    ARROW_UP = "arrow-up",
    CLIPPY = "clippy",
    COPY = "copy",
    PLAY = "play",
    BOOK = "book",
    DASHBOARD = "dashboard",
    LAYERS = "layers",
    LIGHTBULB = "lightbulb",
    PULSE = "pulse",
    SYMBOL_EVENT = "symbol-event",
    GRIPPER = "gripper",
    GO_TO_FILE = "go-to-file",
    HOME = "home",
    INFO = "info",
    LAYOUT_PANEL = "layout-panel",
    LAYOUT_PANEL_OFF = "layout-panel-off",
    LAYOUT_SIDEBAR_LEFT = "layout-sidebar-left",
    LAYOUT_SIDEBAR_LEFT_OFF = "layout-sidebar-left-off",
    LAYOUT_SIDEBAR_RIGHT_OFF = "layout-sidebar-right-off",
    NEW_FILE = "new-file",
    NEW_FOLDER = "new-folder",
    OUTPUT = "output",
    REFRESH = "refresh",
    SAVE = "save",
    SEARCH = "search",
    SETTINGS_GEAR = "settings-gear",
    SPLIT_HORIZONTAL = "split-horizontal",
    SYMBOL_MISC = "symbol-misc",
    SYMBOL_VARIABLE = "symbol-variable",
    TAG = "tag",
    TOOLS = "tools",
    TERMINAL = "terminal",
    TRASH = "trash",
    WARNING = "warning",
    KEY = "key",
    GITHUB = "github",
    LAYOUT_SIDEBAR_RIGHT = "layout-sidebar-right",
    COMMENT_DISCUSSION = "comment-discussion",
    COMMENT = "comment",
    SPARKLE = "sparkle",
    HISTORY = "history",
    SEND = "send",
    LOADING = "loading",
    PLUG = "plug",
    HUBOT = "hubot",
    CHECKLIST = "checklist",
    GLOBE = "globe",
    EDIT = "edit",
    CLOUD_DOWNLOAD = "cloud-download",
    CLOUD_UPLOAD = "cloud-upload",
    CHEVRON_LEFT = "chevron-left",
    DEVICE_DESKTOP = "vm",
    SERVER = "server",
    EXTENSIONS = "extensions",
    CHIP = "chip",
    PACKAGE = "package",
    SYMBOL_NAMESPACE = "symbol-namespace",
    SYMBOL_FIELD = "symbol-field",
    DEVICE_CAMERA = "device-camera",
    LINK_EXTERNAL = "link-external",
    GIT_BRANCH = "git-branch",
    SCREEN_NORMAL = "screen-normal",
    QUESTION = "question",
    JSON = "json",
    DEBUG_CONSOLE = "debug-console",
    PASS = "pass",
    RECORD = "record",
    RADIO_TOWER = "radio-tower",
    BROADCAST = "broadcast",
    SERVER_PROCESS = "server-process",
    REPO_FORKED = "repo-forked",
    LIBRARY = "library",
    FOLDER_LIBRARY = "folder-library",
    VERIFIED = "verified",
    PREVIEW = "preview",
    OPEN_PREVIEW = "open-preview",
    MARKDOWN = "markdown",
    FILTER = "filter",
    PASS_FILLED = "pass-filled",
    CIRCLE_SLASH = "circle-slash",
    BEAKER = "beaker",
    WAND = "wand",
    ISSUES = "issues",
    PLAY_CIRCLE = "play-circle",
    BRACKET_ERROR = "bracket-error",
    LIST_TREE = "list-tree",
    CHECK_ALL = "check-all",
    TARGET = "target",
}

/// One codicon at `size` px in the icon foreground colour (`--vscode-icon-foreground`).
pub fn icon(glyph: Glyph, size: Pixels) -> Svg {
    svg()
        .data(glyph)
        .flex_none()
        .size(size)
        .text_color(theme::foreground())
}

pub fn icon16(glyph: Glyph) -> Svg {
    icon(glyph, px(16.))
}
