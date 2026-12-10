//! The Runnel plugin pdf: reads and edits PDF files. Files from outside pass `guard::open`
//! first (limits, see README); text comes from hayro-interpret, everything else from lopdf.

pub mod guard;
pub mod info;
pub mod limits;
pub mod text;

use runnel_plugin::Plugin;

/// Must match version in pdf.plugin.yaml (a test checks it).
pub const VERSION: &str = "0.1.0";

/// The plugin with its actions; main serves it, the tests call it directly.
pub fn plugin() -> Plugin {
    let mut p = Plugin::new("pdf", VERSION);
    p.action(info::action());
    p
}
