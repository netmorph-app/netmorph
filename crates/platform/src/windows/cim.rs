// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Shared helpers for CIM (WMI): connecting and turning errors into text.

use std::io;

use netmorph_i18n::tr;
use windows::core::HRESULT;
use wmi::{Variant, WMIConnection, WMIError};

/// Namespace of the network CIM classes.
pub(crate) const STANDARD_CIMV2: &str = "ROOT\\StandardCimv2";

/// Namespace of the Win32 classes, such as `Win32_ComputerSystem`.
pub(crate) const CIMV2: &str = "ROOT\\CIMV2";

/// Connects to a CIM namespace.
pub(crate) fn connect(namespace: &str) -> io::Result<WMIConnection> {
    WMIConnection::with_namespace_path(namespace)
        .map_err(|error| context(tr!("cim.connecting-to-cim"), cim_error(error)))
}

/// `WBEM_E_NOT_FOUND`
pub(crate) const WBEM_E_NOT_FOUND: i32 = 0x8004_1002_u32.cast_signed();

/// An I/O error with the text of a CIM error.
pub(crate) fn cim_error(error: WMIError) -> io::Error {
    let WMIError::HResultError { hres } = error else {
        return io::Error::other(error.to_string());
    };
    let text = match hres.cast_unsigned() {
        0x8004_1001 => tr!("cim.generic-failure").to_owned(),
        0x8004_1002 => tr!("common.not-found").to_owned(),
        0x8004_1003 => return io::Error::from(io::ErrorKind::PermissionDenied),
        0x8004_1008 => tr!("cim.invalid-parameter").to_owned(),
        0x8004_100C => tr!("common.not-supported").to_owned(),
        0x8004_1019 => tr!("cim.already-exists").to_owned(),
        // Errors of the Win32 facility carry their own text.
        code if code & 0xFFFF_0000 == 0x8007_0000 => {
            return io::Error::from_raw_os_error((code & 0xFFFF).cast_signed());
        }
        _ => Some(HRESULT(hres).message())
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| tr!("cim.cim-error").to_owned()),
    };
    io::Error::other(format!("{text} ({:#010X})", hres.cast_unsigned()))
}

/// Calls a method of a class or instance, named by `path`, and returns its
/// return value; 0 if it has none. `class` is the class that defines the
/// method.
pub(crate) fn call(
    cim: &WMIConnection,
    class: &str,
    path: &str,
    method: &str,
    arguments: &[(&str, Variant)],
) -> io::Result<u32> {
    let parameters = cim
        .get_object(class)
        .and_then(|class| class.get_method(method))
        .map_err(cim_error)?
        .ok_or_else(|| io::Error::other(tr!("cim.has-no-parameters", class, method)))?
        .spawn_instance()
        .map_err(cim_error)?;
    for (name, value) in arguments {
        parameters
            .put_property(name, value.clone())
            .map_err(cim_error)?;
    }
    let output = cim
        .exec_method(path, method, Some(&parameters))
        .map_err(cim_error)?;
    match output.map(|output| output.get_property("ReturnValue")) {
        Some(Ok(Variant::UI4(code))) => Ok(code),
        Some(Ok(Variant::I4(code))) => Ok(code.cast_unsigned()),
        Some(Err(error)) => Err(cim_error(error)),
        Some(Ok(_)) | None => Ok(0),
    }
}

/// The error with what was being done in front.
pub(crate) fn context(action: &str, error: io::Error) -> io::Error {
    io::Error::new(error.kind(), format!("{action}: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cim_errors_are_explained() {
        let text = |hres: u32| {
            cim_error(WMIError::HResultError {
                hres: hres.cast_signed(),
            })
            .to_string()
        };
        assert_eq!(text(0x8004_1001), "generic failure (0x80041001)");
        assert_eq!(
            cim_error(WMIError::HResultError {
                hres: 0x8004_1003_u32.cast_signed()
            })
            .kind(),
            io::ErrorKind::PermissionDenied
        );
        assert_eq!(
            cim_error(WMIError::HResultError {
                hres: 0x8007_0005_u32.cast_signed()
            })
            .raw_os_error(),
            Some(5)
        );
    }
}
