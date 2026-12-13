//! The Runnel plugin pdf: reads and edits PDF files. Files from outside pass `guard::open`
//! first (limits, see README); text comes from hayro-interpret, everything else from lopdf.

pub mod arrange;
pub mod assemble;
pub mod attachments;
pub mod extract;
pub mod fill;
pub mod flatten;
pub mod fontfile;
pub mod fonts;
pub mod form;
pub mod guard;
pub mod image;
pub mod info;
pub mod limits;
pub mod merge;
pub mod metadata;
pub mod output;
pub mod pages;
pub mod protect;
pub mod split;
pub mod stamp;
pub mod text;

use runnel_plugin::Plugin;

/// Must match version in pdf.plugin.yaml (a test checks it).
pub const VERSION: &str = "0.1.0-rc.1";

/// The plugin with its actions and transforms; main serves it, the tests call it directly.
pub fn plugin() -> Plugin {
    let mut p = Plugin::new("pdf", VERSION);
    p.action(info::action());
    p.action(extract::action());
    p.transform(extract::transform());
    p.action(attachments::action());
    p.action(form::action());
    p.transform(form::transform());
    p.action(merge::action());
    p.action(split::action());
    p.action(arrange::action());
    p.action(protect::encrypt_action());
    p.action(protect::decrypt_action());
    p.action(metadata::action());
    p.action(stamp::action());
    p.action(fill::action());
    p
}
