//! Typed per-config hosted-tool preferences; never a raw TOML response.
use std::path::Path;

use anyhow::{Context, Result, ensure};
use corral_protocol::config::{PiHostedToolsConfig, PiHostedToolsRequest};

#[path = "pi_config_section.rs"]
pub(super) mod section;
use section::Settings;

const SECTION: &str = "hosted_tools";
const WEB_SEARCH: Field = Field {
    name: "web_search",
    providers: &["openai-codex", "openai", "anthropic", "anthropic-api"],
    error: "hosted_tools.web_search must be off or a search provider/model selector",
};
const IMAGE_GEN: Field = Field {
    name: "image_gen",
    providers: &["openai", "openai-codex"],
    error: "hosted_tools.image_gen must be off or an image provider/model selector",
};

struct Field {
    name: &'static str,
    providers: &'static [&'static str],
    error: &'static str,
}

impl Field {
    fn valid(&self, selector: &str) -> bool {
        selector == "off"
            || selector.split_once('/').is_some_and(|(provider, id)| {
                self.providers.contains(&provider) && valid_model_id(provider, id)
            })
    }

    fn read(&self, table: Option<&toml::Table>) -> Result<Option<String>> {
        table
            .and_then(|table| table.get(self.name))
            .map(|item| {
                item.as_str()
                    .filter(|selector| self.valid(selector))
                    .map(str::to_owned)
                    .context(self.error)
            })
            .transpose()
    }
}

/// A non-secret model ID, not a provider-qualified selector, URL or token.
pub(super) fn valid_model_id(provider: &str, id: &str) -> bool {
    provider.len() + 1 + id.len() <= 256
        && id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
        && !["sk-", "sess-", "eyj"].iter().any(|prefix| {
            id.get(..prefix.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
        })
}

pub(crate) fn handle(root: &Path, request: PiHostedToolsRequest) -> Result<PiHostedToolsConfig> {
    let settings = Settings::read(root, &request.config)?;
    let table = settings.section(SECTION)?;
    ensure!(
        table.is_none_or(|table| table
            .keys()
            .all(|key| matches!(key.as_str(), "web_search" | "image_gen"))),
        "hosted_tools contains an unknown field"
    );
    let web_search = WEB_SEARCH.read(table)?;
    let image_gen = IMAGE_GEN.read(table)?;
    let Some(change) = request.change else {
        return Ok(PiHostedToolsConfig {
            revision: settings.revision(),
            web_search,
            image_gen,
        });
    };
    settings.check_revision(&change.revision)?;
    let mut fields = Vec::new();
    for (field, before, after) in [
        (&WEB_SEARCH, web_search, &change.web_search),
        (&IMAGE_GEN, image_gen, &change.image_gen),
    ] {
        ensure!(
            after.as_deref().is_none_or(|value| field.valid(value)),
            "{}",
            field.error
        );
        if &before != after {
            fields.push((field.name, after.as_deref().map(toml_edit::Value::from)));
        }
    }
    let revision = settings.write_fields(&change.revision, SECTION, fields)?;
    Ok(PiHostedToolsConfig {
        revision,
        web_search: change.web_search,
        image_gen: change.image_gen,
    })
}
