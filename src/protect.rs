//! pdf.encrypt and pdf.decrypt: a password and permissions for a PDF (AES-256, revision 6), or
//! the file without them. The rest of the file stays as it is. Also `rewrite`, which
//! pdf.metadata uses: a checked file changed and written to a new one.

use std::collections::BTreeMap;
use std::sync::Arc;

use lopdf::encryption::crypt_filters::{Aes256CryptFilter, CryptFilter};
use lopdf::{Document, EncryptionState, EncryptionVersion, Permissions};
use runnel_plugin::{Action, Call, Config, Error, OutputField, Reference, category};
use serde::Deserialize;

use crate::assemble;
use crate::guard;
use crate::limits;
use crate::merge::WrittenOutput;
use crate::output;

#[derive(Debug, Clone, Deserialize, Config)]
#[serde(default, rename_all = "camelCase")]
pub struct EncryptConfig {
    /// PDF file, relative to the project folder or absolute
    #[runnel(path, required, example = "out/invoice.pdf")]
    pub path: String,
    /// Password to open the file if it has one already
    #[runnel(format = "runnel-secret")]
    pub password: String,
    /// Password to open the new file; empty: it opens without one, with the permissions below
    #[runnel(format = "runnel-secret")]
    pub user_password: String,
    /// Password that gives all rights, also to change the permissions; must differ from userPassword
    #[runnel(required, format = "runnel-secret")]
    pub owner_password: String,
    /// Whether the file may be printed without the owner password
    #[runnel(default = "true")]
    pub allow_print: bool,
    /// Whether text and images may be copied without the owner password (reading aloud for accessibility is always allowed)
    #[runnel(default = "true")]
    pub allow_copy: bool,
    /// Whether the file may be changed (pages, comments, forms) without the owner password
    #[runnel(default = "true")]
    pub allow_modify: bool,
    /// The new PDF file, relative to the project folder or absolute; may be path to change the file itself
    #[runnel(path, required, example = "out/invoice-protected.pdf")]
    pub output: String,
    /// If output exists: replace it, or fail before anything is written
    #[runnel(values = "replace|fail", default = "fail")]
    pub if_exists: String,
}

impl Default for EncryptConfig {
    fn default() -> Self {
        EncryptConfig {
            path: String::new(),
            password: String::new(),
            user_password: String::new(),
            owner_password: String::new(),
            allow_print: true,
            allow_copy: true,
            allow_modify: true,
            output: String::new(),
            if_exists: "fail".into(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Config)]
#[serde(default, rename_all = "camelCase")]
pub struct DecryptConfig {
    /// PDF file, relative to the project folder or absolute
    #[runnel(path, required, example = "in/protected.pdf")]
    pub path: String,
    /// Password to open the file; the owner password also removes the permissions. Empty for files that open without one
    #[runnel(format = "runnel-secret")]
    pub password: String,
    /// The new PDF file, relative to the project folder or absolute; may be path to change the file itself
    #[runnel(path, required, example = "out/open.pdf")]
    pub output: String,
    /// If output exists: replace it, or fail before anything is written
    #[runnel(values = "replace|fail", default = "fail")]
    pub if_exists: String,
}

impl Default for DecryptConfig {
    fn default() -> Self {
        DecryptConfig {
            path: String::new(),
            password: String::new(),
            output: String::new(),
            if_exists: "fail".into(),
        }
    }
}

const WRITTEN: &str = "Fails when the file does not exist, is not a PDF, is damaged, needs a password that is missing or wrong, or exceeds a limit, and with ifExists: fail (the default) when output exists. Nothing is written then; messages never contain a password.";

fn outputs(r: Reference) -> Reference {
    r.output(OutputField::new("output.path", "string", "Path of the new file as given in output"))
        .output(OutputField::new("output.pageCount", "integer", "Number of pages of the new file"))
        .limit("Files up to 200 MB, checked like in pdf.info; the rest of the file is kept, written anew through a temporary file in the same folder.")
}

pub fn encrypt_action() -> Action<EncryptConfig> {
    Action::new("pdf.encrypt", "Encrypt PDF", "Protects a PDF with passwords and permissions (AES-256)", encrypt)
        .category(category::FILES)
        .example("type: pdf.encrypt\nwith:\n  path: out/invoice.pdf\n  userPassword: ${secret:PDF_USER}\n  ownerPassword: ${secret:PDF_OWNER}\n  allowCopy: false\n  output: out/invoice-protected.pdf\n")
        .reference(outputs(Reference::new()).errors(&format!("{WRITTEN} Also when ownerPassword is empty or the same as userPassword.")).limit(
            "AES-256 (revision 6, PDF 2.0). Permissions are a request to the viewer: programs that ignore them can print or copy anyway. PDF/A does not allow encryption; the log warns for such a file.",
        ))
}

pub fn decrypt_action() -> Action<DecryptConfig> {
    Action::new("pdf.decrypt", "Decrypt PDF", "Writes a PDF without its password and permissions", decrypt)
        .category(category::FILES)
        .example("type: pdf.decrypt\nwith:\n  path: in/protected.pdf\n  password: ${secret:PDF_PASSWORD}\n  output: out/open.pdf\n")
        .reference(outputs(Reference::new()).errors(&format!("{WRITTEN} A file that is not encrypted is written as it is, with a warning in the log.")))
}

/// Opens the file at path (checked, decrypted), lets `change` edit it, and writes it to output.
/// `change` gets the document and whether the file was encrypted; what it returns comes back.
pub fn rewrite<T: Send + 'static>(
    call: &Call,
    (path, password, out, if_exists): (&str, &str, &str, &str),
    change: impl FnOnce(&mut Document, bool) -> Result<T, String> + Send + 'static,
) -> Result<(WrittenOutput, T), Error> {
    output::check_if_exists(if_exists)?;
    let source = limits::resolve(&call.project_dir, path)?;
    let target = limits::resolve(&call.project_dir, out)?;
    output::check_target(&target, out, if_exists)?;
    let cancel = call.cancel().clone();
    let (name, password) = (path.to_string(), password.to_string());
    let (data, pages, value) = limits::with_stack(move || {
        let bytes = limits::read(&source, &name)?;
        let checked = guard::open(&bytes, &password, &name, &cancel)?;
        let mut doc = checked.doc;
        let value = change(&mut doc, checked.encrypted)?;
        let pages = doc.get_pages().len();
        Ok((assemble::save(&mut doc)?, pages, value))
    })?;
    output::write(&target, out, &data)?;
    let written = WrittenOutput {
        path: out.to_string(),
        page_count: pages,
    };
    Ok((written, value))
}

fn encrypt(call: &Call, c: EncryptConfig) -> Result<WrittenOutput, Error> {
    if c.owner_password.is_empty() {
        return Err("ownerPassword is empty; without it anyone could change the permissions".into());
    }
    if c.owner_password == c.user_password {
        return Err("ownerPassword and userPassword are the same; the permissions would not apply".into());
    }
    let mut permissions = Permissions::COPYABLE_FOR_ACCESSIBILITY;
    if c.allow_print {
        permissions |= Permissions::PRINTABLE | Permissions::PRINTABLE_IN_HIGH_QUALITY;
    }
    if c.allow_copy {
        permissions |= Permissions::COPYABLE;
    }
    if c.allow_modify {
        permissions |=
            Permissions::MODIFIABLE | Permissions::ANNOTABLE | Permissions::FILLABLE | Permissions::ASSEMBLABLE;
    }
    let (user, owner) = (c.user_password.clone(), c.owner_password.clone());
    let name = c.path.clone();
    let (written, pdfa) = rewrite(call, (&c.path, &c.password, &c.output, &c.if_exists), move |doc, _| {
        let pdfa = crate::info::is_pdfa(doc);
        encrypt_document(doc, &user, &owner, permissions).map_err(|e| format!("{name}: {e}"))?;
        Ok(pdfa)
    })?;
    if pdfa {
        call.log.warn(format_args!(
            "{} is PDF/A, which does not allow encryption; {} is no longer PDF/A",
            c.path, c.output
        ));
    }
    Ok(written)
}

fn decrypt(call: &Call, c: DecryptConfig) -> Result<WrittenOutput, Error> {
    let (written, encrypted) = rewrite(call, (&c.path, &c.password, &c.output, &c.if_exists), |_, encrypted| {
        Ok(encrypted)
    })?;
    if !encrypted {
        call.log
            .warn(format_args!("{} is not encrypted; it is written as it is", c.path));
    }
    Ok(written)
}

/// Encrypts a document with AES-256 (revision 6) and a random key.
pub fn encrypt_document(doc: &mut Document, user: &str, owner: &str, permissions: Permissions) -> Result<(), String> {
    let mut key = [0u8; 32];
    getrandom::fill(&mut key).map_err(|_| "cannot get random bytes for the key".to_string())?;
    let filter: Arc<dyn CryptFilter> = Arc::new(Aes256CryptFilter);
    let version = EncryptionVersion::V5 {
        encrypt_metadata: true,
        crypt_filters: BTreeMap::from([(b"StdCF".to_vec(), filter)]),
        file_encryption_key: &key,
        stream_filter: b"StdCF".to_vec(),
        string_filter: b"StdCF".to_vec(),
        owner_password: owner,
        user_password: user,
        permissions,
    };
    let state =
        EncryptionState::try_from(version).map_err(|_| "the passwords cannot be used for encryption".to_string())?;
    doc.encrypt(&state)
        .map_err(|_| "the file cannot be encrypted".to_string())
}
