//! UniFFI surface shared by the iOS and Android apps.
uniffi::setup_scaffolding!();

/// Version string, used by the app shells to prove the Rust core is linked.
#[uniffi::export]
pub fn core_version() -> String {
    format!("donut-core {}", env!("CARGO_PKG_VERSION"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn version_is_named() {
        assert!(super::core_version().starts_with("donut-core "));
    }
}
