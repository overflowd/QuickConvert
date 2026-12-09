pub fn core_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    #[test]
    fn workspace_links() {
        assert_eq!(env!("CARGO_PKG_VERSION"), "0.1.0");
    }
}
