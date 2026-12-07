//! xdg-desktop-portal configuration parsing and auditing.
//!
//! Two real on-disk formats are handled:
//!
//! * `*-portals.conf` / `portals.conf` — `[preferred]` section mapping
//!   portal names (`org.freedesktop.impl.portal.X`) to ordered backend
//!   lists (`default=gtk;` style values, `;`-separated).
//! * `portals/*.portal` — `[portal]` section with `DBusName=`,
//!   `Interfaces=`, and `UseIn=` keys describing a portal backend.
//!
//! [`audit_dirs`] merges every `*.conf` under the given config dirs in
//! XDG precedence order (later dirs override earlier ones for the same
//! portal) and reports coverage against [`REQUIRED_PORTALS`].

use crate::PortalError;
use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};

/// Portals that a complete desktop portal installation should provide.
pub const REQUIRED_PORTALS: &[&str] = &[
    "org.freedesktop.impl.portal.AppChooser",
    "org.freedesktop.impl.portal.FileChooser",
    "org.freedesktop.impl.portal.GlobalShortcuts",
    "org.freedesktop.impl.portal.NetworkMonitor",
    "org.freedesktop.impl.portal.Notification",
    "org.freedesktop.impl.portal.OpenURI",
    "org.freedesktop.impl.portal.Print",
    "org.freedesktop.impl.portal.ProxyResolver",
    "org.freedesktop.impl.portal.RemoteDesktop",
    "org.freedesktop.impl.portal.ScreenCast",
    "org.freedesktop.impl.portal.Screenshot",
    "org.freedesktop.impl.portal.Settings",
];

/// One portal's preferred-backend declaration from a `*-portals.conf`.
#[derive(Debug, Clone)]
pub struct PortalPreference {
    /// Full portal name, e.g. `org.freedesktop.impl.portal.Screenshot`.
    pub portal: String,
    /// Ordered backend names (`;`-separated in the file, first = preferred).
    pub backends: Vec<String>,
    /// Config file this preference came from.
    pub source: PathBuf,
}

/// A parsed `portals/*.portal` backend description.
#[derive(Debug, Clone, Default)]
pub struct PortalBackendFile {
    pub dbus_name: String,
    pub interfaces: Vec<String>,
    pub use_in: Vec<String>,
    pub path: PathBuf,
}

/// Result of auditing a set of portal config directories.
#[derive(Debug, Default)]
pub struct PortalAudit {
    /// Merged portal -> (backends, source); later dirs win.
    pub preferences: Vec<PortalPreference>,
    /// Parsed `portals/*.portal` backend files.
    pub backend_files: Vec<PortalBackendFile>,
    /// Required portals with no preference declared anywhere.
    pub missing: Vec<String>,
    /// Non-required portals that were declared.
    pub extra: Vec<String>,
    /// Files that failed to parse (path + reason).
    pub errors: Vec<(PathBuf, String)>,
    /// Portal -> backend D-Bus names whose `Interfaces=` declare it.
    pub provided_by: HashMap<String, Vec<String>>,
}

impl PortalAudit {
    pub fn is_complete(&self) -> bool {
        self.missing.is_empty()
    }

    /// Backend D-Bus names that declare `portal` in their `Interfaces=`.
    pub fn providers(&self, portal: &str) -> &[String] {
        self.provided_by
            .get(portal)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Whether `portal` is either preferred or provided by a backend.
    pub fn is_covered(&self, portal: &str) -> bool {
        self.resolve(portal).is_some() || !self.providers(portal).is_empty()
    }

    /// Resolve the preferred backend for `portal` (first in its list).
    pub fn resolve(&self, portal: &str) -> Option<&PortalPreference> {
        self.preferences.iter().find(|p| p.portal == portal)
    }

    /// Preferred backend name for `portal`, if declared.
    pub fn backend_for(&self, portal: &str) -> Option<&str> {
        self.resolve(portal)
            .and_then(|p| p.backends.first())
            .map(String::as_str)
    }
}

impl fmt::Display for PortalAudit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "portals: {} declared", self.preferences.len())?;
        for p in &self.preferences {
            writeln!(f, "  {} -> {}", p.portal, p.backends.join(";"))?;
        }
        if !self.missing.is_empty() {
            writeln!(f, "missing required portals: {}", self.missing.join(", "))?;
        }
        for (path, err) in &self.errors {
            writeln!(f, "error: {}: {err}", path.display())?;
        }
        Ok(())
    }
}

fn is_portal_name(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        && s.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
}

fn is_backend_name(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Parse one `*-portals.conf` file.
///
/// Expected layout: a single `[preferred]` section with `Portal=backend;`
/// lines. The `default=` key is kept as a preference for `*`-matching
/// fallback but is not itself a portal.
pub fn parse_portals_conf(text: &str, source: &Path) -> Result<Vec<PortalPreference>, PortalError> {
    let mut prefs = Vec::new();
    let mut in_preferred = false;
    let mut seen = std::collections::HashSet::new();

    for (lineno, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') {
            in_preferred = line.trim_end_matches(']') == "[preferred";
            continue;
        }
        if !in_preferred {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            return Err(PortalError::ConfigParse(format!(
                "{}:{}: cannot parse '{line}'",
                source.display(),
                lineno + 1
            )));
        };
        let portal = key.trim();
        let backends: Vec<String> = value
            .split(';')
            .map(str::trim)
            .filter(|b| !b.is_empty())
            .map(str::to_string)
            .collect();
        if portal == "default" {
            // Fallback backend list; not a portal mapping itself.
            continue;
        }
        if !is_portal_name(portal) {
            return Err(PortalError::ConfigParse(format!(
                "{}:{}: bad portal name '{portal}'",
                source.display(),
                lineno + 1
            )));
        }
        if backends.is_empty() || !backends.iter().all(|b| is_backend_name(b)) {
            return Err(PortalError::ConfigParse(format!(
                "{}:{}: bad backend list '{value}'",
                source.display(),
                lineno + 1
            )));
        }
        if !seen.insert(portal.to_string()) {
            return Err(PortalError::ConfigParse(format!(
                "{}:{}: duplicate portal '{portal}'",
                source.display(),
                lineno + 1
            )));
        }
        prefs.push(PortalPreference {
            portal: portal.to_string(),
            backends,
            source: source.to_path_buf(),
        });
    }
    Ok(prefs)
}

/// Parse a `portals/*.portal` backend description file.
pub fn parse_portal_file(text: &str, path: &Path) -> Result<PortalBackendFile, PortalError> {
    let mut f = PortalBackendFile {
        path: path.to_path_buf(),
        ..Default::default()
    };
    let mut in_portal = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            in_portal = line.trim_end_matches(']') == "[portal";
            continue;
        }
        if !in_portal {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "DBusName" => f.dbus_name = value.to_string(),
            "Interfaces" => {
                f.interfaces = value
                    .split(';')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect();
            }
            "UseIn" => {
                f.use_in = value
                    .split(';')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect();
            }
            _ => {}
        }
    }
    Ok(f)
}

/// Audit portal config directories. `dirs` are searched in order; for a
/// portal declared in several files the LAST declaration wins (XDG
/// later-directory precedence). `portals/*.portal` files found under a
/// `<dir>/portals` subdirectory are parsed as backend descriptions.
pub fn audit_dirs(dirs: &[PathBuf]) -> PortalAudit {
    let mut audit = PortalAudit::default();
    let mut merged: HashMap<String, PortalPreference> = HashMap::new();

    for dir in dirs {
        let Ok(rd) = std::fs::read_dir(dir) else {
            continue;
        };
        let mut files: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "conf"))
            .collect();
        files.sort();
        for path in files {
            let Ok(text) = std::fs::read_to_string(&path) else {
                audit.errors.push((path.clone(), "unreadable".into()));
                continue;
            };
            match parse_portals_conf(&text, &path) {
                Ok(prefs) => {
                    for p in prefs {
                        merged.insert(p.portal.clone(), p);
                    }
                }
                Err(e) => audit.errors.push((path, e.to_string())),
            }
        }

        // portals/*.portal backend descriptions
        let portal_dir = dir.join("portals");
        if let Ok(prd) = std::fs::read_dir(&portal_dir) {
            let mut pfiles: Vec<PathBuf> = prd
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "portal"))
                .collect();
            pfiles.sort();
            for path in pfiles {
                match std::fs::read_to_string(&path)
                    .map_err(|e| e.to_string())
                    .and_then(|t| parse_portal_file(&t, &path).map_err(|e| e.to_string()))
                {
                    Ok(f) => {
                        for iface in &f.interfaces {
                            audit
                                .provided_by
                                .entry(iface.clone())
                                .or_default()
                                .push(f.dbus_name.clone());
                        }
                        audit.backend_files.push(f);
                    }
                    Err(e) => audit.errors.push((path, e)),
                }
            }
        }
    }

    audit.preferences = merged.into_values().collect();
    audit.preferences.sort_by(|a, b| a.portal.cmp(&b.portal));
    for p in &audit.preferences {
        if REQUIRED_PORTALS.contains(&p.portal.as_str()) {
            // required
        } else {
            audit.extra.push(p.portal.clone());
        }
    }
    audit.missing = REQUIRED_PORTALS
        .iter()
        .filter(|r| {
            !audit.preferences.iter().any(|p| &p.portal == *r) && audit.providers(r).is_empty()
        })
        .map(|s| s.to_string())
        .collect();
    audit
}
