//! Complete inventories, including registry entries left by an older plugin version.
//! Declare `runewatt:inventory@0.1.0` in the manifest's `extensions`.

/// Keep only these registered entity IDs. Call only after a complete successful refresh,
/// including every entity the plugin should retain (also offline and diagnostic entities).
/// An empty inventory removes all of the plugin's entities. Other plugins are unaffected.
pub fn reconcile(keep: &[String]) -> crate::Result<()> {
    crate::bindings::runewatt::inventory::inventory::reconcile(keep).map_err(crate::Error::msg)
}
