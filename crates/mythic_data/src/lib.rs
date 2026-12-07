//! Named JSON data documents a host supplies (for example a game's `data/*.json`), and the
//! contextual error definition loaders report. Loaders parse the bytes; this crate only
//! names, finds and reports.

use std::fmt;

/// One named JSON document.
#[derive(Clone, Copy, Debug)]
pub struct DataDocument<'a> {
	pub name: &'a str,
	pub bytes: &'a [u8],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefinitionError {
	pub document: String,
	pub message: String,
}

impl fmt::Display for DefinitionError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "{}: {}", self.document, self.message)
	}
}

/// An error about `document`.
pub fn definition_error(document: &str, message: impl Into<String>) -> DefinitionError {
	DefinitionError {
		document: document.to_string(),
		message: message.into(),
	}
}

/// The bytes of the one document called `name`; missing or duplicate documents are errors.
pub fn find_document<'a>(documents: &[DataDocument<'a>], name: &str) -> Result<&'a [u8], DefinitionError> {
	let mut matches = documents.iter().filter(|d| d.name == name);
	let doc = matches.next().ok_or_else(|| definition_error(name, "document missing"))?;
	if matches.next().is_some() {
		return Err(definition_error(name, "document given more than once"));
	}
	Ok(doc.bytes)
}
