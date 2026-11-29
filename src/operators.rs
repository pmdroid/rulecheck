//! Shared evaluation of a selected subject. Adapters supply a filter, captures
//! and an assertion over that subject; the engine owns rendering and findings.
use crate::message::Template;
use crate::policy::{Result, Span};

pub struct Hit {
    pub span: Span,
    pub message: Option<String>,
}

impl From<Span> for Hit {
    fn from(span: Span) -> Self {
        Self {
            span,
            message: None,
        }
    }
}

pub struct Check {
    message: Option<Template>,
}

impl Check {
    pub fn new(message: Option<&str>, names: &[&str]) -> Result<Self> {
        Ok(Self {
            message: message
                .map(|text| Template::parse_names(text, names))
                .transpose()?,
        })
    }

    pub fn judge<'a>(
        &self,
        span: Span,
        captures: impl Fn(&str) -> Option<&'a str>,
        assert: impl FnOnce() -> Result<bool>,
    ) -> Result<Option<Hit>> {
        if assert()? {
            return Ok(None);
        }
        Ok(Some(Hit {
            span,
            message: self
                .message
                .as_ref()
                .map(|template| template.render_with(captures)),
        }))
    }
}
