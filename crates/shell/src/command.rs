//! Everything the user can ask a window to do.
//!
//! The interface never changes tabs or talks to Servo by itself. It returns commands, and
//! the application carries them out after the frame is finished.

use std::path::PathBuf;

use rustrome_core::internal::InternalPage;
use servo::WebViewId;
use url::Url;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenIn {
    CurrentTab,
    NewTab,
    BackgroundTab,
    NewWindow,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ClearData {
    /// Clear history from this many seconds ago until now. `None` means all of it.
    pub history: Option<Option<i64>>,
    pub cookies: bool,
    pub cache: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Open(Url, OpenIn),
    /// Open what was typed in the omnibox, which counts for more in suggestions.
    OpenTyped(Url, OpenIn),
    OpenPage(InternalPage),
    /// Go back, or to a new tab page if this tab has nothing to go back to.
    LeaveSite,
    /// Ask which browsing data to clear.
    AskToClearData,
    NewTab,
    NewWindow,
    NewIncognitoWindow,
    CloseWindow,
    Quit,

    ActivateTab(WebViewId),
    ActivateIndex(usize),
    ActivateLast,
    NextTab,
    PreviousTab,
    MoveTab(WebViewId, usize),
    TogglePin(WebViewId),
    DuplicateTab(WebViewId),
    CloseTab(WebViewId),
    CloseActiveTab,
    CloseOtherTabs(WebViewId),
    CloseTabsToRight(WebViewId),
    ReopenClosedTab,

    Back,
    Forward,
    Reload,
    ReloadTab(WebViewId),
    Stop,
    Home,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    ToggleFullscreen,
    /// Escape: leave fullscreen, close the find bar or stop loading, whichever applies.
    Dismiss,

    FocusOmnibox,
    Find,
    FindNext,
    FindPrevious,
    CloseFind,

    ToggleBookmark,
    ToggleBookmarksBar,
    BookmarksChanged,
    SettingsChanged,

    ViewSource,
    ToggleConsole,
    Evaluate(String),
    TakeScreenshot,

    Download {
        url: Url,
        name: Option<String>,
        choose_path: bool,
    },
    CancelDownload(u64),
    RetryDownload(u64),
    RemoveDownload(u64),
    ClearDownloads,
    OpenFile(PathBuf),
    ShowInFolder(PathBuf),
    ChooseDownloadDirectory,

    CopyText(String),
    DeleteVisit(i64),
    ClearData(ClearData),
}
