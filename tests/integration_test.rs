// SPDX-License-Identifier: GPL-3.0-or-later
//! Integration tests for sigmaos-desktop-portal (AAA pattern).

use sigmaos_desktop_portal::{
    config, FileChooserMode, FileChooserRequest, PortalBackend, PortalError, ScreenshotMode,
    ScreenshotRequest,
};

#[test]
fn app_id_requires_dotted_reverse_domain() {
    // Arrange & Act
    let bare = FileChooserRequest::new("writer", "Open", FileChooserMode::OpenFile);
    let dotted = FileChooserRequest::new("org.sigmaos.writer", "Open", FileChooserMode::OpenFile);

    // Assert
    assert!(matches!(bare, Err(PortalError::InvalidAppId(_))));
    assert!(dotted.is_ok());
}

#[test]
fn app_id_is_trimmed_before_validation() {
    // Arrange & Act
    let req = FileChooserRequest::new("  org.sigmaos.app  ", "T", FileChooserMode::SaveFile);

    // Assert
    assert_eq!(req.unwrap().app_id, "org.sigmaos.app");
}

#[test]
fn filters_accumulate_on_request() {
    // Arrange
    let req = FileChooserRequest::new("org.sigmaos.app", "T", FileChooserMode::OpenFile).unwrap();

    // Act
    let req = req.with_filter("*.png").with_filter("*.jpg");

    // Assert
    assert_eq!(req.accept_filters, vec!["*.png", "*.jpg"]);
}

#[test]
fn session_tokens_are_unique_and_track_app() {
    // Arrange
    let mut backend = PortalBackend::new();

    // Act
    let t1 = backend.create_session("org.alpha.app").unwrap();
    let t2 = backend.create_session("org.alpha.app").unwrap();

    // Assert
    assert_ne!(t1, t2);
    assert!(t1.contains("org_alpha_app"));
    assert!(backend.close_session(&t1).is_ok());
    assert!(backend.close_session(&t2).is_ok());
}

#[test]
fn closing_unknown_session_is_session_not_found() {
    // Arrange
    let mut backend = PortalBackend::new();

    // Act
    let err = backend
        .close_session("/org/freedesktop/portal/desktop/request/nope/1")
        .unwrap_err();

    // Assert
    assert!(matches!(err, PortalError::SessionNotFound(_)));
}

#[test]
fn screenshot_region_mode_is_accepted() {
    // Arrange
    let backend = PortalBackend::new();
    let req = ScreenshotRequest {
        app_id: "org.sigmaos.grim".into(),
        mode: ScreenshotMode::Region,
        interactive: true,
    };

    // Act
    let resp = backend
        .handle_screenshot(&req, Some("/tmp/region.png".into()))
        .unwrap();

    // Assert
    assert_eq!(resp.response_code, 0);
    assert_eq!(resp.uris, vec!["file:///tmp/region.png"]);
}

#[test]
fn file_chooser_passes_through_multiple_uris() {
    // Arrange
    let backend = PortalBackend::new();
    let req = FileChooserRequest::new("org.sigmaos.app", "T", FileChooserMode::OpenMultipleFiles)
        .unwrap();

    // Act
    let resp = backend
        .handle_file_chooser(&req, vec!["/a.png".into(), "/b.png".into()])
        .unwrap();

    // Assert
    assert_eq!(resp.response_code, 0);
    assert_eq!(resp.uris.len(), 2);
}

#[test]
fn portals_conf_parses_preferred_backends() {
    // Arrange
    let text = "[preferred]\n\
                org.freedesktop.impl.portal.Screenshot=sigmaos-portal-wlr;sigmaos-portal-hyprland\n\
                default=sigmaos-portal\n";

    // Act
    let prefs =
        config::parse_portals_conf(text, std::path::Path::new("sigmaos-portals.conf")).unwrap();

    // Assert
    assert_eq!(prefs.len(), 1);
    assert_eq!(prefs[0].portal, "org.freedesktop.impl.portal.Screenshot");
    assert_eq!(
        prefs[0].backends,
        vec![
            "sigmaos-portal-wlr".to_string(),
            "sigmaos-portal-hyprland".to_string()
        ]
    );
}

#[test]
fn portals_conf_rejects_lines_outside_preferred_section() {
    // Arrange: a key=value line before [preferred] is ignored, not an error
    let text = "org.freedesktop.impl.portal.Screenshot=backend\n[preferred]\norg.freedesktop.impl.portal.Settings=sigmaos-portal\n";

    // Act
    let prefs = config::parse_portals_conf(text, std::path::Path::new("x.conf")).unwrap();

    // Assert: only the in-section portal is captured
    assert_eq!(prefs.len(), 1);
    assert_eq!(prefs[0].portal, "org.freedesktop.impl.portal.Settings");
}

#[test]
fn portals_conf_rejects_duplicate_portal() {
    // Arrange
    let text = "[preferred]\norg.a.P=x\norg.a.P=y\n";

    // Act
    let err = config::parse_portals_conf(text, std::path::Path::new("x.conf")).unwrap_err();

    // Assert
    assert!(matches!(err, PortalError::ConfigParse(_)));
}

#[test]
fn portal_file_parses_dbus_name_and_interfaces() {
    // Arrange
    let text = "[portal]\nDBusName=org.freedesktop.impl.portal.Screenshot\nInterfaces=org.freedesktop.impl.portal.Screenshot;org.freedesktop.portal.Screenshot\nUseIn=wl;gtk\n";

    // Act
    let f = config::parse_portal_file(text, std::path::Path::new("screenshot.portal")).unwrap();

    // Assert
    assert_eq!(f.dbus_name, "org.freedesktop.impl.portal.Screenshot");
    assert_eq!(f.interfaces.len(), 2);
    assert_eq!(f.use_in, vec!["wl".to_string(), "gtk".to_string()]);
}

#[test]
fn audit_dirs_merges_conf_and_portal_files() {
    // Arrange: build a fake XDG portal config dir
    let root = std::env::temp_dir().join(format!("sigmaos-portal-test-{}", std::process::id()));
    let portals = root.join("portals");
    std::fs::create_dir_all(&portals).unwrap();
    std::fs::write(
        root.join("sigmaos-portals.conf"),
        "[preferred]\norg.freedesktop.impl.portal.Screenshot=sigmaos-shot\n",
    )
    .unwrap();
    std::fs::write(
        portals.join("screenshot.portal"),
        "[portal]\nDBusName=org.freedesktop.impl.portal.Screenshot\nInterfaces=org.freedesktop.impl.portal.Screenshot\n",
    )
    .unwrap();

    // Act
    let audit = config::audit_dirs(std::slice::from_ref(&root));

    // Assert
    assert_eq!(
        audit.backend_for("org.freedesktop.impl.portal.Screenshot"),
        Some("sigmaos-shot")
    );
    assert!(!audit
        .providers("org.freedesktop.impl.portal.Screenshot")
        .is_empty());
    let _ = std::fs::remove_dir_all(&root);
}
