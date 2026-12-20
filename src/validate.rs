use crate::error::{Result, SsgError};
use oxixml_relaxng::RelaxNg;
use roxmltree::{Document, ParsingOptions};

const MAX_XML_SIZE: usize = 10 * 1024 * 1024; // 10 MB
const MAX_NESTING_DEPTH: usize = 64;

pub fn validate_xml_content(xml: &str, schema_rng: &str) -> Result<()> {
    if xml.len() > MAX_XML_SIZE {
        return Err(SsgError::Security(format!(
            "XML input exceeds maximum size of {} bytes",
            MAX_XML_SIZE
        )));
    }

    // Parse with strict options - no DTD, no external entities
    let opts = ParsingOptions {
        allow_dtd: false,
        ..Default::default()
    };

    let doc = Document::parse_with_options(xml, opts)
        .map_err(|e| SsgError::XmlParse(format!("XML parse error: {}", e)))?;

    // Check nesting depth
    check_depth(doc.root_element(), 0)?;

    // Validate against RELAX NG schema
    let schema = RelaxNg::from_xml(schema_rng)
        .map_err(|e| SsgError::SchemaValidation(format!("Schema parse error: {}", e)))?;

    schema.validate(xml).map_err(|errors| {
        let msgs: Vec<String> = errors.iter().map(|e| e.to_string()).collect();
        SsgError::SchemaValidation(msgs.join("; "))
    })?;

    Ok(())
}

fn check_depth(node: roxmltree::Node, depth: usize) -> Result<()> {
    if depth > MAX_NESTING_DEPTH {
        return Err(SsgError::Security(format!(
            "XML nesting exceeds maximum depth of {}",
            MAX_NESTING_DEPTH
        )));
    }
    for child in node.children() {
        if child.is_element() {
            check_depth(child, depth + 1)?;
        }
    }
    Ok(())
}
