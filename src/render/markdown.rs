use crate::error::{Result, SsgError};
use pulldown_cmark::{html, Options, Parser};

pub fn render_markdown(input: &str) -> Result<String> {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_FOOTNOTES);
    options.insert(Options::ENABLE_STRIKETHROUGH);

    let parser = Parser::new_ext(input, options);
    let mut output = String::new();
    html::push_html(&mut output, parser);

    if output.is_empty() && !input.trim().is_empty() {
        return Err(SsgError::Markdown("Markdown produced empty output".into()));
    }

    Ok(output)
}
