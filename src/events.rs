//! Event normalization: Umbriel pushes full-state snapshots; plugins want
//! semantic events. The normalizer diffs consecutive snapshots.

use crate::umbriel::{UmbrielEvent, Window, Workspace};
use std::collections::HashMap;

/// Semantic events derived from snapshot diffs.
///
/// v1 implements only `FocusChanged`; the rest are planned variants for
/// future plugins (empty, swallow, ...) and intentionally unimplemented.
#[derive(Debug, Clone)]
pub enum UmbraEvent {
    /// The compositor-global focused window changed.
    /// `window` is the full window object when it exists in the snapshot
    /// (None when focus moved to nothing, e.g. empty workspace or lock screen).
    FocusChanged { window: Option<Window> },
    // Reserved for future plugins — not emitted yet:
    // WindowOpened { window: Window },
    // WindowClosed { window_id: String },
    // WorkspaceEmptied { workspace_id: String },
}

/// Latest known state, extracted from snapshots. Plugins can query this
/// synchronously instead of hitting the IPC socket again.
#[derive(Debug, Default, Clone)]
pub struct Snapshot {
    pub windows: Vec<Window>,
    pub workspaces: Vec<Workspace>,
}

impl Snapshot {
    pub fn window_by_id(&self, id: &str) -> Option<&Window> {
        self.windows.iter().find(|w| w.id == id)
    }

    /// The compositor-global focused window id: the `focused_window` of the
    /// one workspace with `focused: true`.
    pub fn global_focused_window_id(&self) -> Option<&str> {
        self.workspaces
            .iter()
            .find(|ws| ws.focused)
            .map(|ws| ws.focused_window.as_str())
            .filter(|id| !id.is_empty())
    }
}

#[derive(Default)]
pub struct EventNormalizer {
    snapshot: Snapshot,
    /// Window index of the previous snapshot, for cheap diffing.
    window_index: HashMap<String, ()>,
    last_global_focus: Option<String>,
}

impl EventNormalizer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Current best-known snapshot.
    #[allow(dead_code)]
    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }

    /// Rebuild state without emitting events (used at startup).
    pub fn seed(&mut self, windows: Vec<Window>, workspaces: Vec<Workspace>) {
        self.snapshot = Snapshot {
            windows,
            workspaces,
        };
        self.window_index = self
            .snapshot
            .windows
            .iter()
            .map(|w| (w.id.clone(), ()))
            .collect();
        self.last_global_focus = self
            .snapshot
            .global_focused_window_id()
            .map(|s| s.to_string());
    }

    /// Feed one raw subscription event; returns zero or more semantic events.
    pub fn normalize(&mut self, event: &UmbrielEvent) -> Vec<UmbraEvent> {
        let focus_before = self.last_global_focus.clone();

        match event {
            UmbrielEvent::Windows(windows) => {
                self.snapshot.windows = windows.clone();
                self.window_index = windows.iter().map(|w| (w.id.clone(), ())).collect();
            }
            UmbrielEvent::Workspaces(workspaces) => {
                self.snapshot.workspaces = workspaces.clone();
            }
            UmbrielEvent::Other { .. } => return Vec::new(),
        }

        let focus_after = self
            .snapshot
            .global_focused_window_id()
            .map(|s| s.to_string());

        let mut out = Vec::new();
        if focus_after != focus_before {
            self.last_global_focus = focus_after.clone();
            let window = focus_after
                .as_deref()
                .and_then(|id| self.snapshot.window_by_id(id).cloned());
            out.push(UmbraEvent::FocusChanged { window });
        }
        out
    }
}
