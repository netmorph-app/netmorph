// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! The program starts without a UAC prompt: its embedded manifest requests the
//! rights of the caller (`asInvoker`).
//! The manifest comes from GPUI (`resources/windows/gpui.manifest.xml` of
//! `gpui-pre`).

#![cfg(windows)]

#[test]
fn manifest_requests_the_rights_of_the_caller() {
    let program = std::fs::read(env!("CARGO_BIN_EXE_netmorph-app")).unwrap();
    let text = String::from_utf8_lossy(&program);
    // The element may carry a namespace prefix such as `asmv3:`.
    let start = text
        .find("requestedExecutionLevel level=")
        .expect("the program has an application manifest");
    let element = &text[start..start + text[start..].find('>').unwrap()];
    assert!(element.contains("asInvoker"), "{element}");
    assert_eq!(text.matches("requestedExecutionLevel level=").count(), 1);
}
